//! The pad selects either compatible rumble or audio. For simultaneous
//! playback, render the game's two motor intensities into the stereo PCM.
//! Without a live audio source, forward the original game reports directly.
use ds_proto::haptics::HAPTIC_RATE;
use std::time::{Duration, Instant};

const QUIET: Duration = Duration::from_millis(70);
const FADE: Duration = Duration::from_millis(100);
const MOTOR_FLAGS: u8 = 0x03; // compatible vibration and haptics select
const IMPROVED: u8 = 0x04; // valid_flag2, compatible vibration v2

#[derive(Default)]
struct Mixer {
    peak: [u8; 2],
    phase: [f32; 2],
    level: [f32; 2],
}

impl Mixer {
    // A start and stop can both arrive during one 10.67 ms audio period.
    fn observe(&mut self, motors: [u8; 2]) {
        for (peak, value) in self.peak.iter_mut().zip(motors) {
            *peak = (*peak).max(value);
        }
    }

    fn render(&mut self, pcm: &mut [i8; 64], motors: [u8; 2], strength: u8) -> bool {
        self.observe(motors);
        let target = std::mem::take(&mut self.peak)
            .map(|v| ((v as f32 / 255.).sqrt() * (strength as f32 / 100.)).min(1.));
        if target == [0.; 2] && self.level == [0.; 2] {
            return false;
        }
        // Fast attack, slower decay. Leave room for the original stereo
        // signal even at maximum rumble. Low motor left, high motor right.
        for pair in pcm.chunks_exact_mut(2) {
            let mut wave = [0.; 2];
            for (i, base, span) in [(0, 56., 25.), (1, 120., 52.)] {
                let level = &mut self.level[i];
                let speed = if target[i] > *level { 0.23 } else { 0.023 };
                *level += (target[i] - *level) * speed;
                if *level < 0.001 {
                    *level = 0.;
                }
                let phase = &mut self.phase[i];
                *phase += std::f32::consts::TAU * (base + span * *level) / HAPTIC_RATE as f32;
                if *phase >= std::f32::consts::TAU {
                    *phase -= std::f32::consts::TAU;
                }
                wave[i] = phase.sin() * *level;
            }
            for i in 0..2 {
                let envelope = 0.86 * self.level[i] + 0.14 * self.level[1 - i];
                let game = 0.86 * wave[i] + 0.14 * wave[1 - i];
                let sum = pair[i] as f32 * (1. - 0.58 * envelope) + 104. * game;
                // Soft knee only where the two signals would otherwise clip.
                let limited = if envelope > 0. && sum.abs() > 108. {
                    sum.signum() * (108. + 19. * ((sum.abs() - 108.) / 19.).tanh())
                } else {
                    sum
                };
                pair[i] = limited.round() as i8;
            }
        }
        true
    }
}

#[derive(Default)]
pub(super) struct Motors {
    streaming: bool,
    flags: [u8; 2],
    rumble: [u8; 2],
    released: Option<Instant>,
    mixer: Option<Mixer>,
    mixed: bool,
}

impl Motors {
    pub fn output(&mut self, mut common: [u8; 47]) -> [u8; 47] {
        let flags = [common[0] & MOTOR_FLAGS, common[38] & IMPROVED];
        // An update only to lights or triggers carries no new motor values.
        // An empty state, on the other hand, is also used to stop rumble.
        if flags == [0, 0] && common != [0; 47] {
            return common;
        }
        let rumble = [common[3], common[2]];
        if rumble != [0; 2] {
            self.released = None;
            if let Some(mixer) = &mut self.mixer {
                mixer.observe(rumble);
            } else {
                self.streaming = false;
            }
        } else if self.rumble != [0; 2] {
            self.released = Some(Instant::now());
        }
        self.rumble = rumble;
        self.flags = flags;
        if self.streaming {
            common[0] &= !MOTOR_FLAGS;
            common[38] &= !IMPROVED;
            common[2..4].fill(0);
        }
        common
    }

    pub fn rumble(&self) -> [u8; 2] {
        self.rumble
    }

    pub fn mixed(&self) -> bool {
        self.mixed
    }

    // Only reapply the current motor command when leaving PCM, never
    // old triggers, power levels, LEDs or a pulse that has already stopped.
    fn select(&mut self, streaming: bool) -> Option<[u8; 47]> {
        if self.streaming == streaming {
            return None;
        }
        self.streaming = streaming;
        if self.flags == [0; 2] {
            return None;
        }
        let mut common = [0; 47];
        if !streaming {
            common[0] = self.flags[0];
            common[38] = self.flags[1];
            common[2] = self.rumble[1];
            common[3] = self.rumble[0];
        }
        Some(common)
    }

    // Called with the output lock held after both audio queues were drained.
    // Strength zero selects the direct, game-priority mode.
    pub fn route(
        &mut self,
        packet: &mut Option<[i8; 64]>,
        generated: bool,
        strength: u8,
        now: Instant,
    ) -> Option<[u8; 47]> {
        self.mixed = false;
        if generated && strength != 0 {
            let mixer = self.mixer.get_or_insert_with(Mixer::default);
            if let Some(pcm) = packet {
                self.mixed = mixer.render(pcm, self.rumble, strength);
            }
            return self.select(true);
        }
        self.mixer = None;
        if !generated {
            return self.select(false);
        }
        if self.rumble != [0; 2] {
            *packet = None;
            return self.select(false);
        }
        if let Some(released) = self.released {
            let elapsed = now.saturating_duration_since(released);
            if elapsed < QUIET {
                *packet = None;
                return self.select(false);
            }
            if elapsed < QUIET + FADE {
                let gain = (elapsed - QUIET).as_secs_f32() / FADE.as_secs_f32();
                if let Some(pcm) = packet {
                    for sample in pcm {
                        *sample = (f32::from(*sample) * gain).round() as i8;
                    }
                }
            } else {
                self.released = None;
            }
        }
        self.select(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::HapticsPipe;
    use ds_proto::haptics::{HapticsEncoder, PACKET_PERIOD_US};

    #[test]
    fn mixed_signal_contains_both_engine_and_game_frequencies() {
        let mut state = Motors::default();
        let mut game = [0; 47];
        game[0] = 3;
        game[3] = 255;
        assert_eq!(state.output(game), game);
        let mut data = Vec::new();
        let tau = std::f32::consts::TAU;
        for n in 0..96 {
            let mut input = [0; 64];
            for (j, lr) in input.chunks_exact_mut(2).enumerate() {
                let time = (32 * n + j) as f32 / HAPTIC_RATE as f32;
                lr.fill((74. * (tau * 42. * time).sin()) as i8);
            }
            let mut pcm = Some(input);
            state.route(&mut pcm, true, 100, Instant::now());
            assert!(state.mixed());
            data.extend(pcm.unwrap().into_iter().step_by(2).map(f32::from));
        }
        let magnitude = |hz: f32| {
            let (mut x, mut y) = (0., 0.);
            for (n, v) in data[72..].iter().enumerate() {
                let phase = tau * hz * n as f32 / HAPTIC_RATE as f32;
                x += v * phase.cos();
                y += v * phase.sin();
            }
            2. * x.hypot(y) / HAPTIC_RATE as f32
        };
        assert!(magnitude(42.) > 29., "lost engine");
        assert!(magnitude(81.) > 72., "lost game rumble");
        assert!(data.iter().all(|v| v.abs() < 127.));
    }

    #[test]
    fn leaving_mix_restores_only_live_motor_values_and_never_touches_native_audio() {
        let mut state = Motors::default();
        let mut pcm = Some([70; 64]);
        state.route(&mut pcm, true, 100, Instant::now());
        let mut game = [0; 47];
        game[0] = 0xff;
        game[38] = 7;
        game[2..4].copy_from_slice(&[80, 120]);
        game[10..32].fill(42);
        game[36] = 0x54;
        let mut expected = game;
        expected[0] &= !3;
        expected[38] &= !4;
        expected[2..4].fill(0);
        assert_eq!(state.output(game), expected);
        let mut direct = [0; 47];
        direct[0] = 3;
        direct[38] = 4;
        direct[2..4].copy_from_slice(&[80, 120]);
        assert_eq!(state.route(&mut pcm, true, 0, Instant::now()), Some(direct));
        assert!(pcm.is_none());
        assert_eq!(state.output(game), game);
        let mut native = Some([-90; 64]);
        assert_eq!(state.route(&mut native, false, 100, Instant::now()), None);
        assert_eq!(native, Some([-90; 64]));
        assert!(!state.mixed());
        let mut pcm = Some([70; 64]);
        assert_eq!(
            state.route(&mut pcm, true, 100, Instant::now()),
            Some([0; 47])
        );
        state.output([0; 47]);
        assert_eq!(state.route(&mut None, false, 0, Instant::now()), None);
        assert_eq!(state.rumble(), [0; 2]);
    }

    #[test]
    fn simultaneous_mix_keeps_engine_and_a_very_short_game_pulse() {
        let mut state = Motors::default();
        let mut pcm = Some([37; 64]);
        state.route(&mut pcm, true, 100, Instant::now());
        let mut game = [0; 47];
        game[0] = 0x0e;
        game[38] = 4;
        game[2] = 50;
        game[3] = 80;
        game[10..32].fill(42);
        game[36] = 0x63;
        let active = state.output(game);
        assert_eq!(&active[10..37], &game[10..37]);
        game[2..4].fill(0);
        state.output(game);
        state.route(&mut pcm, true, 100, Instant::now());
        let mixed = pcm.expect("a bump must not mute the engine");
        assert!(mixed.iter().any(|&v| v > 50));
        assert!(mixed.iter().any(|&v| v < 24));
    }

    #[test]
    fn a_train_of_bumps_over_continuous_bass_does_not_leak_or_replay_pcm() {
        let pipe = HapticsPipe::new(1.);
        pipe.set_audio_haptics(true);
        let mut state = Motors::default();
        let mut encoder = HapticsEncoder::new();
        let tick = Duration::from_micros(PACKET_PERIOD_US);
        let next = |frame, state: &mut Motors, now| {
            pipe.push_windows(&[frame; 32]);
            let (mut pcm, generated) = pipe.next_packet();
            assert!(generated);
            state.route(&mut pcm, generated, 0, now);
            pcm
        };
        let engine = next([0.8, 0.], &mut state, Instant::now()).unwrap();
        assert!(engine[0] > 100);
        encoder.build(&engine);
        let mut report = [0; 47];
        report[0] = 0x0f;
        report[10..32].fill(0x21);
        for strength in [1, 21, 64, 255, 7, 42, 3] {
            report[3] = strength;
            assert_eq!(state.output(report), report);
            assert_eq!(state.rumble(), [strength, 0]);
            assert!(next([0.8, 0.], &mut state, Instant::now()).is_none());
            report[3] = 0;
            assert_eq!(state.output(report), report);
            let end = state.released.unwrap();
            for n in 1..=4 {
                assert!(next([0.8, 0.], &mut state, end + n * tick).is_none());
            }
        }
        let after = state.released.unwrap() + QUIET + FADE;
        let live = next([0., -0.8], &mut state, after).unwrap();
        let packet = encoder.build(&live);
        assert_eq!(packet[10], 1);
        assert_eq!(packet[13], 0);
        assert!((packet[14] as i8) < -100);
    }

    #[test]
    fn a_road_pulse_keeps_the_entire_game_report_even_between_pcm_ticks() {
        for (f0, f2) in [(3, 0), (2, 4), (1, 0), (0, 4), (3, 4)] {
            let mut state = Motors::default();
            state.select(true);
            let mut game = [0; 47];
            game[0] = 0xfc | f0;
            game[1] = 0x54;
            game[2] = 19;
            game[3] = 157;
            game[10..21].fill(0x21);
            game[21..32].fill(0x26);
            game[36] = 0x53;
            game[38] = 3 | f2;
            game[44..47].copy_from_slice(&[0x32, 0x46, 0x6a]);
            assert_eq!(state.output(game), game);
            game[2..4].fill(0);
            assert_eq!(state.output(game), game);
        }
    }

    #[test]
    fn rumble_preempts_an_engine_and_resumes_only_live_audio_after_the_last_bump() {
        let mut state = Motors::default();
        let mut engine = Some([120; 64]);
        assert_eq!(state.route(&mut engine, true, 0, Instant::now()), None);
        let mut road = [0; 47];
        road[0] = 2;
        road[38] = 4;
        road[3] = 43;
        assert_eq!(state.output(road), road);
        let mut triggers = [0; 47];
        triggers[0] = 12;
        triggers[10..32].fill(22);
        assert_eq!(state.output(triggers), triggers);
        assert_eq!(state.route(&mut engine, true, 0, Instant::now()), None);
        assert!(engine.is_none());

        // Stop in the gap between bumps, followed by repeated idle reports.
        let mut stop = road;
        stop[3] = 0;
        assert_eq!(state.output(stop), stop);
        let first = state.released.unwrap();
        let mut gap = Some([110; 64]);
        assert_eq!(state.route(&mut gap, true, 0, first + QUIET / 2), None);
        assert!(gap.is_none());
        assert_eq!(state.output(road), road);
        assert_eq!(state.output(stop), stop);
        let end = state.released.unwrap();
        assert_eq!(state.output(stop), stop);
        let mut live = Some([-80; 64]);
        assert_eq!(
            state.route(&mut live, true, 0, end + QUIET + FADE / 2),
            Some([0; 47])
        );
        assert_eq!(live, Some([-40; 64]));
        let mut full = Some([60; 64]);
        assert_eq!(state.route(&mut full, true, 0, end + QUIET + FADE), None);
        assert_eq!(full, Some([60; 64]));
        assert_eq!(state.route(&mut None, false, 0, Instant::now()), Some(stop));
    }

    #[test]
    fn enabling_or_disabling_audio_during_rumble_never_rewrites_game_state() {
        let mut state = Motors::default();
        let mut game = [0; 47];
        game[0] = 3;
        game[2] = 1;
        assert_eq!(state.output(game), game);
        let mut pcm = Some([80; 64]);
        assert_eq!(state.route(&mut pcm, true, 0, Instant::now()), None);
        assert!(pcm.is_none());
        assert_eq!(state.route(&mut None, false, 0, Instant::now()), None);
        assert_eq!(state.output([0; 47]), [0; 47]);
        let mut native = Some([-49; 64]);
        assert_eq!(state.route(&mut native, false, 0, Instant::now()), None);
        assert_eq!(native, Some([-49; 64]));
        assert_eq!(state.rumble(), [0; 2]);
    }

    #[test]
    fn idle_motor_commands_never_cancel_audio_or_change_adaptive_triggers() {
        let mut state = Motors::default();
        state.select(true);
        let mut game = [0; 47];
        game[0] = 0xff;
        game[1] = 0x54;
        game[10..32].fill(7);
        game[36] = 0x42;
        game[38] = 7;
        game[44..47].fill(150);
        let mut expected = game;
        expected[0] = 0xfc;
        expected[38] = 3;
        assert_eq!(state.output(game), expected);
        let mut pcm = Some([64; 64]);
        assert_eq!(state.route(&mut pcm, true, 0, Instant::now()), None);
        assert_eq!(pcm, Some([64; 64]));
        let mut restore = [0; 47];
        restore[0] = 3;
        restore[38] = 4;
        assert_eq!(state.select(false), Some(restore));
    }
}
