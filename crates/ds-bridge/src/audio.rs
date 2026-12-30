//! Native USB haptics and optional Windows bass → stereo 3 kHz Bluetooth packets.

use ds_proto::haptics::HAPTIC_RATE;
use std::collections::VecDeque;
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

const DECIM: usize = 16; // 48000 / 3000
const NATIVE_HOLD: Duration = Duration::from_millis(1200);
const MAX_WINDOWS_SAMPLES: usize = 64 * 2;
const MAX_NATIVE_SAMPLES: usize = 64 * 3;
const STALE: Duration = Duration::from_millis(40);
const WINDOWS_HOLD: Duration = Duration::from_millis(100);

/// Remove DC/subsonics, then low-pass twice *before* downsampling. Keep the
/// fractional phase across WASAPI buffers (44.1 kHz is not a multiple of 3 kHz).
pub(crate) struct BassFilter {
    rate: u32,
    phase: u32,
    high: f32,
    low: f32,
    dc: [f32; 2],
    lp1: [f32; 2],
    lp2: [f32; 2],
}

impl BassFilter {
    pub fn new(rate: u32) -> Self {
        let alpha = |hz: f32| 1.0 - (-std::f32::consts::TAU * hz / rate as f32).exp();
        Self {
            rate,
            phase: 0,
            high: alpha(28.),
            low: alpha(210.),
            dc: [0.; 2],
            lp1: [0.; 2],
            lp2: [0.; 2],
        }
    }

    pub fn process(&mut self, frame: [f32; 2]) -> Option<[f32; 2]> {
        for (i, sample) in frame.into_iter().enumerate() {
            let x = if sample.is_finite() {
                sample.clamp(-1., 1.)
            } else {
                0.
            };
            self.dc[i] += self.high * (x - self.dc[i]);
            self.lp1[i] += self.low * (x - self.dc[i] - self.lp1[i]);
            self.lp2[i] += self.low * (self.lp1[i] - self.lp2[i]);
        }
        self.phase += HAPTIC_RATE;
        if self.phase < self.rate {
            return None;
        }
        self.phase -= self.rate;
        Some(self.lp2)
    }
}

pub struct HapticsPipe {
    inner: Mutex<Inner>,
    ready: Condvar,
}

struct Inner {
    acc_l: i32,
    acc_r: i32,
    n: usize,
    /// чередующиеся L,R int8 @ 3 кГц
    queue: VecDeque<i8>,
    last_active: Instant,
    windows: VecDeque<i8>,
    last_windows: Instant,
    last_buffer: Instant,
    audio_haptics: bool,
    gain: f32,
    rumble: [u8; 2],
    last_rumble: Instant,
    last_mix: Instant,
    peak_l: f32,
    peak_r: f32,
}

impl HapticsPipe {
    pub fn new(gain: f32) -> Self {
        let idle = Instant::now() - Duration::from_secs(60);
        Self {
            ready: Condvar::new(),
            inner: Mutex::new(Inner {
                acc_l: 0,
                acc_r: 0,
                n: 0,
                queue: VecDeque::with_capacity(MAX_NATIVE_SAMPLES * 2),
                last_active: idle,
                windows: VecDeque::with_capacity(MAX_WINDOWS_SAMPLES * 2),
                last_windows: idle,
                last_buffer: idle,
                audio_haptics: false,
                gain,
                rumble: [0; 2],
                last_rumble: idle,
                last_mix: idle,
                peak_l: 0.0,
                peak_r: 0.0,
            }),
        }
    }

    pub fn set_gain(&self, g: f32) {
        self.inner.lock().unwrap().gain = g;
    }

    pub fn set_audio_haptics(&self, enabled: bool) {
        let mut g = self.inner.lock().unwrap();
        g.audio_haptics = enabled;
        g.reset_windows();
    }

    pub(crate) fn reset_windows(&self) {
        self.inner.lock().unwrap().reset_windows();
    }

    pub fn native_active(&self) -> bool {
        self.inner.lock().unwrap().last_active.elapsed() < NATIVE_HOLD
    }

    pub(crate) fn push_windows(&self, frames: &[[f32; 2]]) {
        let mut g = self.inner.lock().unwrap();
        if !g.audio_haptics || frames.is_empty() {
            return;
        }
        if g.last_buffer.elapsed() > STALE {
            g.reset_windows();
        }
        // Never start a new effect behind silence from the idle source.
        if g.last_windows.elapsed() >= WINDOWS_HOLD {
            g.windows.clear();
        }
        g.last_buffer = Instant::now();
        let mut active = false;
        for &frame in frames {
            for x in frame {
                // Gate very quiet noise and compress loud bass without hard clipping.
                let v = (x.abs() - 0.003).max(0.) * x.signum() * g.gain * 2.5;
                let sample = (v.tanh() * 127.).round() as i8;
                active |= sample != 0;
                g.windows.push_back(sample);
            }
        }
        if active {
            g.last_windows = g.last_buffer;
        }
        let excess = g.windows.len().saturating_sub(MAX_WINDOWS_SAMPLES);
        g.windows.drain(..excess);
        if active {
            self.ready.notify_one();
        }
    }

    // Measure what actually reached the pad. The Windows queue keeps
    // draining during game rumble, so metering it directly is misleading.
    pub(crate) fn note_packet(&self, packet: &[i8; 64], mixed: bool) {
        let mut g = self.inner.lock().unwrap();
        if mixed {
            g.last_mix = Instant::now();
        }
        for lr in packet.as_chunks::<2>().0 {
            g.peak_l = g.peak_l.max((lr[0] as f32).abs() / 127.).min(1.);
            g.peak_r = g.peak_r.max((lr[1] as f32).abs() / 127.).min(1.);
        }
    }

    pub(crate) fn note_rumble(&self, lr: [u8; 2]) {
        let mut g = self.inner.lock().unwrap();
        if lr != [0; 2] {
            if g.rumble == [0; 2] {
                g.peak_l = 0.;
                g.peak_r = 0.;
            }
            g.peak_l = g.peak_l.max(f32::from(lr[0]) / 255.);
            g.peak_r = g.peak_r.max(f32::from(lr[1]) / 255.);
            g.last_rumble = Instant::now();
        }
        g.rumble = lr;
    }

    pub(crate) fn game_rumble(&self) -> bool {
        let g = self.inner.lock().unwrap();
        g.rumble != [0; 2] || g.last_rumble.elapsed() < Duration::from_millis(300)
    }

    pub(crate) fn mixed(&self) -> bool {
        self.inner.lock().unwrap().last_mix.elapsed() < Duration::from_millis(250)
    }

    pub fn levels(&self) -> (f32, f32) {
        let mut g = self.inner.lock().unwrap();
        let res = (
            g.peak_l.max(f32::from(g.rumble[0]) / 255.),
            g.peak_r.max(f32::from(g.rumble[1]) / 255.),
        );
        g.peak_l *= 0.85;
        g.peak_r *= 0.85;
        res
    }

    /// `data` — кадры по 8 байт: ch1,ch2 (динамик), ch3,ch4 (haptics), s16le.
    pub fn push_usb_audio(&self, data: &[u8]) {
        let mut g = self.inner.lock().unwrap();
        let mut active = false;
        for f in data.chunks_exact(8) {
            let l = i16::from_le_bytes([f[4], f[5]]) as i32;
            let r = i16::from_le_bytes([f[6], f[7]]) as i32;
            g.acc_l += l;
            g.acc_r += r;
            g.n += 1;
            if g.n == DECIM {
                // Round symmetrically. An arithmetic shift turns even -1 into
                // a full negative step and can falsely suppress loopback.
                let scale = g.gain / (DECIM * 256) as f32;
                let sample = |sum: i32| (sum as f32 * scale).round().clamp(-128., 127.) as i8;
                let l8 = sample(g.acc_l);
                let r8 = sample(g.acc_r);
                active |= l8 != 0 || r8 != 0;
                g.queue.push_back(l8);
                g.queue.push_back(r8);
                g.acc_l = 0;
                g.acc_r = 0;
                g.n = 0;
            }
        }
        if active {
            g.last_active = Instant::now();
        }
        // Native samples stay in their original order and at their original rate.
        let excess = g.queue.len().saturating_sub(MAX_NATIVE_SAMPLES);
        g.queue.drain(..excess);
        if g.queue.len() >= 64 && g.last_active.elapsed() < NATIVE_HOLD {
            self.ready.notify_one();
        }
    }

    /// Only the idle writer may be woken early. During continuous playback
    /// the device still gets exactly one packet per 32 stereo frames.
    pub(crate) fn wait_idle(&self, timeout: Duration) {
        let _wait = self
            .ready
            .wait_timeout_while(self.inner.lock().unwrap(), timeout, |g| {
                let native = g.last_active.elapsed() < NATIVE_HOLD;
                let windows_ready = !native
                    && g.audio_haptics
                    && g.last_windows.elapsed() < WINDOWS_HOLD
                    && !g.windows.is_empty();
                !(windows_ready || (native && g.queue.len() >= 64))
            })
            .unwrap();
    }

    /// Забирает один пакет (32 стереокадра = 64 байта); `None`, если данных нет и была тишина.
    pub fn pop_packet(&self) -> Option<[i8; 64]> {
        let packet = self.next_packet().0?;
        self.note_packet(&packet, false);
        Some(packet)
    }

    /// Drain both clocks even while a test or the native source takes priority.
    /// The second return value controls the pad's rumble/audio mode.
    pub(crate) fn next_packet(&self) -> (Option<[i8; 64]>, bool) {
        let mut g = self.inner.lock().unwrap();
        let native = (g.queue.len() >= 64).then(|| take_packet(&mut g.queue));
        if !g.windows.is_empty() && g.last_buffer.elapsed() > STALE {
            g.reset_windows();
        }
        let emulate = g.audio_haptics
            && g.last_active.elapsed() >= NATIVE_HOLD
            && g.last_windows.elapsed() < WINDOWS_HOLD;
        let result = if emulate {
            Some(take_packet(&mut g.windows))
        } else {
            g.windows.clear();
            native.or_else(|| {
                (g.last_active.elapsed() < Duration::from_millis(300)).then_some([0; 64])
            })
        };
        (result, emulate)
    }
}

impl Inner {
    fn reset_windows(&mut self) {
        self.windows.clear();
        self.last_windows = Instant::now() - Duration::from_secs(1);
    }
}

fn take_packet(queue: &mut VecDeque<i8>) -> [i8; 64] {
    let mut packet = [0; 64];
    let frames = queue.len() / 2;
    // A 10 ms render period gives 30 frames, while the pad needs 32.
    // Bridge small shortfalls with stereo interpolation instead of a
    // silent packet followed by a full period of additional latency.
    if (28..32).contains(&frames) {
        for (i, lr) in packet.chunks_exact_mut(2).enumerate() {
            let pos = i * (frames - 1);
            let a = pos / 31;
            let b = (a + 1).min(frames - 1);
            let f = (pos % 31) as f32 / 31.;
            for (ch, sample) in lr.iter_mut().enumerate() {
                let left = queue[2 * a + ch] as f32;
                let right = queue[2 * b + ch] as f32;
                *sample = (left + f * (right - left)).round() as i8;
            }
        }
        queue.clear();
        return packet;
    }
    for (out, sample) in packet.iter_mut().zip(queue.drain(..queue.len().min(64))) {
        *out = sample;
    }
    packet
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_ten_ms_block_reaches_the_very_next_packet() {
        let pipe = HapticsPipe::new(1.);
        pipe.set_audio_haptics(true);
        pipe.push_windows(&[[0.; 2]; 60]);
        pipe.push_windows(&[[0.15, -0.07]; 30]);
        let pcm = pipe.pop_packet().unwrap();
        assert!(
            pcm[0] > 30 && pcm[1] < -15,
            "queued silence delayed the onset"
        );
        assert_eq!(&pcm[..2], &pcm[62..]);
        assert_eq!(pipe.pop_packet(), Some([0; 64]));
    }

    #[test]
    fn short_blocks_keep_stereo_endpoints_and_polarity() {
        for frames in 28..32 {
            let mut queue = (0..frames)
                .flat_map(|i| [4 * i, -4 * i])
                .collect::<VecDeque<i8>>();
            let packet = take_packet(&mut queue);
            assert!(queue.is_empty());
            assert_eq!(packet[0], 0);
            assert_eq!(packet[62], 4 * (frames - 1));
            for (i, lr) in packet.chunks_exact(2).enumerate() {
                assert_eq!(lr[0], -lr[1]);
                if i > 0 {
                    assert!((3..=4).contains(&(lr[0] - packet[2 * i - 2])));
                }
            }
        }
    }

    #[test]
    fn native_partial_packet_is_never_stretched() {
        let pipe = HapticsPipe::new(1.);
        pipe.push_usb_audio(&[0, 0, 0, 0, 0, 32, 0, 0].repeat(480));
        assert_eq!(pipe.pop_packet(), Some([0; 64]));
        pipe.push_usb_audio(&[0, 0, 0, 0, 0, 0, 0, 24].repeat(32));
        let packet = pipe.pop_packet().unwrap();
        assert_eq!(&packet[..60], &[32, 0].repeat(30));
        assert_eq!(&packet[60..], &[0, 24, 0, 24]);
    }

    #[test]
    fn continuous_ten_ms_blocks_have_no_periodic_silent_gaps() {
        // Express both clocks in 3 kHz frames. The capture side supplies
        // 30 frames every 10 ms and the writer consumes 32 every 10.67 ms.
        let pipe = HapticsPipe::new(1.);
        pipe.set_audio_haptics(true);
        let mut capture = 0;
        for send in (0..3000).step_by(32) {
            while capture <= send {
                pipe.push_windows(&[[0.08, -0.08]; 30]);
                capture += 30;
            }
            let packet = pipe.pop_packet().unwrap();
            assert!(packet.chunks_exact(2).all(|lr| lr[0] > 0 && lr[1] < 0));
        }
    }

    #[test]
    fn a_stalled_writer_cannot_leave_six_packets_of_old_audio_queued() {
        let pipe = HapticsPipe::new(1.);
        pipe.set_audio_haptics(true);
        let mut blocks = [[0.08, 0.]; 32 * 6];
        blocks[32 * 4..].fill([0., 0.08]);
        pipe.push_windows(&blocks);
        let pcm = pipe.pop_packet().unwrap();
        assert_eq!(pcm[0], 0);
        assert!(pcm[1] > 0);
    }

    #[test]
    fn meters_show_game_pulses_instead_of_discarded_engine_audio() {
        let pipe = HapticsPipe::new(1.0);
        pipe.set_audio_haptics(true);
        pipe.push_windows(&[[0.95, 0.95]; 32]);
        let (pcm, emulate) = pipe.next_packet();
        assert!(emulate && pcm.unwrap()[0] > 100);
        assert_eq!(pipe.levels(), (0., 0.));
        pipe.note_rumble([51, 102]);
        assert!(pipe.game_rumble());
        assert_eq!(pipe.levels(), (0.2, 0.4));
        assert_eq!(pipe.levels(), (0.2, 0.4));
        pipe.note_rumble([0, 0]);
        assert!(pipe.game_rumble()); // a short pulse is visible for a UI refresh
        pipe.inner.lock().unwrap().last_rumble -= Duration::from_secs(1);
        assert!(!pipe.game_rumble());
        pipe.note_packet(&[127; 64], false);
        assert_eq!(pipe.levels(), (1., 1.));
    }

    #[test]
    fn late_capture_never_replays_previous_input() {
        let pipe = HapticsPipe::new(1.0);
        pipe.set_audio_haptics(true);
        pipe.push_windows(&[[0.8, 0.1]; 64]);
        pipe.inner.lock().unwrap().last_buffer -= Duration::from_secs(1);
        assert!(pipe.pop_packet().is_none());
    }

    #[test]
    fn after_native_pause_only_live_windows_audio_returns() {
        let pipe = HapticsPipe::new(1.0);
        pipe.set_audio_haptics(true);
        pipe.push_usb_audio(&[0, 0, 0, 0, 0, 32, 0, 0].repeat(512));
        pipe.push_windows(&[[0.9, 0.]; 32]);
        assert_eq!(pipe.pop_packet().unwrap()[0], 32);
        pipe.inner.lock().unwrap().last_active -= Duration::from_secs(2);
        pipe.push_windows(&[[0., 0.2]; 32]);
        let p = pipe.pop_packet().unwrap();
        assert_eq!(p[0], 0);
        assert!(p[1] > 0);
    }

    #[test]
    fn silence_and_subthreshold_noise_do_not_start_a_stream() {
        let pipe = HapticsPipe::new(1.0);
        pipe.set_audio_haptics(true);
        pipe.push_windows(&[[0.001, -0.001]; 64]);
        assert!(pipe.pop_packet().is_none());
        pipe.push_usb_audio(&[0, 0, 0, 0, 0xff, 0xff, 0, 0].repeat(512));
        assert!(!pipe.native_active());
        assert_eq!(pipe.pop_packet().unwrap(), [0; 64]);
    }

    #[test]
    fn windows_audio_is_opt_in_and_stops_immediately() {
        let pipe = HapticsPipe::new(1.0);
        pipe.push_windows(&[[0.25, 0.0]; 32]);
        assert!(pipe.pop_packet().is_none());
        pipe.set_audio_haptics(true);
        pipe.push_windows(&[[0.25, 0.0]; 64]);
        let packet = pipe.pop_packet().unwrap();
        assert!(packet[0] > 0);
        assert_eq!(packet[1], 0);
        assert!(pipe.levels().0 > 0.0);
        pipe.set_audio_haptics(false);
        assert!(pipe.pop_packet().is_none());
    }

    #[test]
    fn native_haptics_preempt_audio_but_silent_usb_does_not() {
        let pipe = HapticsPipe::new(1.0);
        pipe.set_audio_haptics(true);
        pipe.push_usb_audio(&[0; 8 * 512]);
        pipe.push_windows(&[[0.0, 0.2]; 32]);
        assert!(pipe.pop_packet().unwrap()[1] > 0);
        pipe.push_windows(&[[0.2, 0.0]; 64]);
        pipe.push_usb_audio(&[0, 0, 0, 0, 0, 32, 0, 0].repeat(512));
        let packet = pipe.pop_packet().unwrap();
        assert_eq!(&packet[..2], &[32, 0]);
        assert_eq!(pipe.pop_packet().unwrap(), [0; 64]);
    }

    #[test]
    fn bass_is_stereo_and_resampling_keeps_time_across_chunks() {
        for rate in [44100, 48000, 96000] {
            let mut filter = BassFilter::new(rate);
            let mut samples = Vec::new();
            for i in 0..rate / 5 {
                let t = i as f32 * std::f32::consts::TAU / rate as f32;
                if let Some(frame) = filter.process([(t * 75.).sin(), (t * 4000.).sin()]) {
                    samples.push(frame);
                }
            }
            assert_eq!(samples.len(), 600);
            let peak = |ch: usize| {
                samples[300..]
                    .iter()
                    .map(|s| s[ch].abs())
                    .fold(0., f32::max)
            };
            assert!(peak(0) > 0.65);
            assert!(peak(1) < 0.01);
        }
    }

    #[test]
    fn decimates_16_to_1() {
        let p = HapticsPipe::new(1.0);
        // 32 кадра: ch3 = 0x4000 (→ 0x40 после >>8), ch4 = -0x4000
        let mut buf = Vec::new();
        for _ in 0..(16 * 32) {
            buf.extend_from_slice(&[0, 0, 0, 0]);
            buf.extend_from_slice(&0x4000i16.to_le_bytes());
            buf.extend_from_slice(&(-0x4000i16).to_le_bytes());
        }
        p.push_usb_audio(&buf);
        let pk = p.pop_packet().unwrap();
        assert_eq!(pk[0], 0x40);
        assert_eq!(pk[1], -0x40);
        assert_eq!(pk[62], 0x40);
    }
}
