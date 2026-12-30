//! Shared-mode render loopback. Samples stay in memory and COM objects
//! stay on this worker thread.
use super::{audio::BassFilter, impact::Impacts, process_audio, Shared};
use anyhow::{ensure, Context, Result};
use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use windows::core::{Owned, PWSTR};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

struct Converter {
    rate: u32,
    filter: BassFilter,
    impacts: Impacts,
    strength: f32,
    frames: Vec<[f32; 2]>,
}

impl Converter {
    fn new(rate: u32) -> Self {
        Self {
            rate,
            filter: BassFilter::new(rate),
            impacts: Impacts::new(rate),
            strength: 1.,
            frames: Vec::with_capacity(256),
        }
    }

    fn set_strength(&mut self, strength: u8) {
        if strength == 0 && self.strength != 0. {
            self.impacts = Impacts::new(self.rate);
        }
        self.strength = strength as f32 / 100.;
    }

    fn convert(&mut self, input: &[[f32; 2]], discontinuity: bool) -> &[[f32; 2]] {
        self.process(input.iter().copied(), discontinuity);
        &self.frames
    }

    fn process(&mut self, input: impl Iterator<Item = [f32; 2]>, discontinuity: bool) {
        if discontinuity {
            self.filter = BassFilter::new(self.rate);
            self.impacts = Impacts::new(self.rate);
        }
        self.frames.clear();
        for frame in input {
            if self.strength > 0. {
                self.impacts.analyze(frame);
            }
            if let Some(bass) = self.filter.process(frame) {
                let result = if self.strength > 0. {
                    self.impacts.render(bass, self.strength)
                } else {
                    bass
                };
                self.frames.push(result);
            }
        }
    }
}

fn valid_output(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    !name.contains("dualsense") && !name.contains("wireless controller")
}

fn requested(sh: &Shared) -> bool {
    sh.running.load(Ordering::Relaxed)
        && sh.audio_haptics.load(Ordering::Relaxed)
        && sh.bt_connected.load(Ordering::Relaxed)
}

pub(super) fn watch(sh: &Shared) {
    let init = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    if init.is_err() {
        *sh.audio_status.lock().unwrap() = Some(Err(format!("Инициализация COM: {init:?}")));
        return;
    }
    while sh.running.load(Ordering::Relaxed) {
        if !requested(sh) {
            *sh.audio_status.lock().unwrap() = None;
            std::thread::sleep(Duration::from_millis(150));
            continue;
        }
        let target = sh.audio_app.lock().unwrap().clone();
        let mut result = capture(sh, target.as_deref(), true);
        sh.haptics.reset_windows();
        if result.is_err() && requested(sh) && *sh.audio_app.lock().unwrap() == target {
            // Some endpoints cannot use event-driven capture. Retry with a
            // fresh client for the exact same source, never the system mix
            // in place of a selected game.
            result = capture(sh, target.as_deref(), false);
            sh.haptics.reset_windows();
        }
        if let Err(e) = result {
            report(sh, target.as_deref(), Err(format!("{e:#}")));
            std::thread::sleep(Duration::from_secs(1));
        }
    }
    unsafe { CoUninitialize() };
}

/// GetId and PropVariantToStringAlloc return CoTaskMem-owned strings.
unsafe fn take_string(s: PWSTR) -> Result<String> {
    let result = s.to_string();
    CoTaskMemFree(Some(s.0.cast()));
    Ok(result?)
}

fn report(sh: &Shared, target: Option<&Path>, status: Result<String, String>) {
    let current = sh.audio_app.lock().unwrap();
    if current.as_deref() == target {
        *sh.audio_status.lock().unwrap() = Some(status);
    }
}

enum Source {
    Device(IMMDeviceEnumerator, String),
    Game(process_audio::Process),
}

impl Source {
    fn current(&self) -> Result<bool> {
        match self {
            Self::Game(process) => Ok(process.running()),
            Self::Device(devices, id) => unsafe {
                let device = devices.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
                Ok(take_string(device.GetId()?)? == *id)
            },
        }
    }
}

fn default_output() -> Result<(Source, IAudioClient, u32, String)> {
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let dev = devices
            .GetDefaultAudioEndpoint(eRender, eMultimedia)
            .context("Нет устройства воспроизведения Windows")?;
        let id = take_string(dev.GetId()?)?;
        let prop = dev
            .OpenPropertyStore(STGM_READ)?
            .GetValue(&PKEY_Device_FriendlyName)?;
        let name = take_string(PropVariantToStringAlloc(&prop)?)?;
        ensure!(
            valid_output(&name),
            "Выберите колонки или наушники для звука Windows"
        );
        let client: IAudioClient = dev.Activate(CLSCTX_ALL, None)?;
        let mix = client.GetMixFormat()?;
        let rate = (*mix).nSamplesPerSec;
        CoTaskMemFree(Some(mix.cast()));
        ensure!((8000..=768000).contains(&rate), "Неизвестная частота аудио");
        Ok((
            Source::Device(devices, id),
            client,
            rate,
            format!("Выход · {name}"),
        ))
    }
}

fn start_capture(
    client: &IAudioClient,
    rate: u32,
    event: Option<HANDLE>,
) -> Result<IAudioCaptureClient> {
    let stereo = WAVEFORMATEX {
        wFormatTag: 3, // WAVE_FORMAT_IEEE_FLOAT
        nChannels: 2,
        nSamplesPerSec: rate,
        nAvgBytesPerSec: rate * 8,
        nBlockAlign: 8,
        wBitsPerSample: 32,
        cbSize: 0,
    };
    let mut flags = AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM;
    if event.is_some() {
        flags |= AUDCLNT_STREAMFLAGS_EVENTCALLBACK;
    }
    unsafe {
        // Shared event mode requires a zero buffer duration and periodicity.
        client
            .Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                flags,
                if event.is_some() { 0 } else { 500_000 },
                0,
                &stereo,
                None,
            )
            .context("Не удалось открыть звук Windows")?;
        let reader = client.GetService()?;
        if let Some(handle) = event {
            client.SetEventHandle(handle)?;
        }
        client.Start()?;
        Ok(reader)
    }
}

fn capture(sh: &Shared, target: Option<&Path>, events: bool) -> Result<()> {
    // Drop the event after the reader and client, including on early errors.
    let ready = if events {
        Some(unsafe { Owned::new(CreateEventW(None, false, false, None)?) })
    } else {
        None
    };
    let (source, client, rate, name) = match target {
        None => default_output()?,
        Some(path) => {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let Some((process, client)) = process_audio::open(path)? else {
                report(sh, target, Ok(format!("Ожидание звука · {name}")));
                std::thread::sleep(Duration::from_millis(650));
                return Ok(());
            };
            // The virtual process client has no device mix format.
            (
                Source::Game(process),
                client,
                48000,
                format!("Только {name}"),
            )
        }
    };
    unsafe {
        let reader = start_capture(&client, rate, ready.as_deref().copied())?;
        let mut missed_events = 0;
        let mut converter = Converter::new(rate);
        report(sh, target, Ok(name));
        let mut checked = Instant::now();
        let mut last_packet = Instant::now();
        while requested(sh) && sh.audio_app.lock().unwrap().as_deref() == target {
            if checked.elapsed() >= Duration::from_millis(500) {
                if !source.current()? {
                    break;
                }
                checked = Instant::now();
            }
            if reader.GetNextPacketSize()? == 0 {
                if let Some(event) = ready.as_deref().filter(|_| missed_events < 3) {
                    match WaitForSingleObject(*event, 15) {
                        WAIT_OBJECT_0 => missed_events = 0,
                        WAIT_TIMEOUT => {
                            // Quiet streams may not signal. Fall back only
                            // after repeated packets without notifications.
                            if reader.GetNextPacketSize()? != 0 {
                                missed_events += 1;
                            }
                        }
                        _ => return Err(windows::core::Error::from_win32().into()),
                    }
                } else {
                    std::thread::sleep(Duration::from_millis(1));
                }
                continue;
            }
            let mut data = std::ptr::null_mut();
            let (mut count, mut flags) = (0, 0);
            reader.GetBuffer(&mut data, &mut count, &mut flags, None, None)?;
            let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0;
            let gap = flags & AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32 != 0
                || last_packet.elapsed() > Duration::from_millis(60);
            converter.set_strength(sh.impact_strength.load(Ordering::Relaxed));
            // WASAPI can return a null pointer for a silent packet.
            if !silent && !data.is_null() && count != 0 {
                let frames = std::slice::from_raw_parts(data.cast::<[f32; 2]>(), count as usize);
                converter.convert(frames, gap);
            } else {
                converter.process((0..count).map(|_| [0.; 2]), gap);
            }
            reader.ReleaseBuffer(count)?;
            // Serialize publication with set_audio_app: a final in-flight packet
            // from the previous source must never leak across the switch.
            let current = sh.audio_app.lock().unwrap();
            if current.as_deref() != target {
                break;
            }
            if gap {
                sh.haptics.reset_windows();
            }
            sh.haptics.push_windows(&converter.frames);
            last_packet = Instant::now();
        }
        client.Stop()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peak(signal: &[[f32; 2]], gain: f32) -> [i8; 2] {
        let mut peaks = [0; 2];
        for sample in signal {
            for i in 0..2 {
                let v = (sample[i].abs() - 0.003).max(0.) * 2.5 * gain;
                peaks[i] = peaks[i].max((v.tanh() * 127.).round() as i8);
            }
        }
        peaks
    }

    #[test]
    fn first_impact_is_available_in_the_first_capture_block_at_quarter_strength() {
        let mut c = Converter::new(48000);
        c.set_strength(25);
        let input: Vec<_> = (0..480)
            .map(|n| {
                let phase = n as f32 * std::f32::consts::TAU / 48000.;
                [
                    0.024 * (580. * phase).sin() + 0.009 * (2350. * phase).sin(),
                    0.,
                ]
            })
            .collect();
        let first = c.convert(&input, false);
        assert!(
            peak(first, 1.)[0] >= 7,
            "the transient waited for later buffers"
        );
    }

    #[test]
    fn quiet_short_impacts_reach_the_pad_at_normal_gain() {
        for rate in [44100, 48000, 96000] {
            let mut converter = Converter::new(rate);
            let input: Vec<_> = (0..rate / 2)
                .map(|n| {
                    let t = n as f32 / rate as f32 - 0.2;
                    if !(0.0..0.055).contains(&t) {
                        return [0.; 2];
                    }
                    let phase = t * std::f32::consts::TAU;
                    let x = 0.009 * (phase * 680.).sin() + 0.006 * (phase * 2350.).sin();
                    [x * (-60. * t).exp(), 0.]
                })
                .collect();
            let out = converter.convert(&input, false);
            let levels = peak(&out[600..810], 1.);
            assert!(levels[0] >= 22, "quiet impact peak = {levels:?}");
            assert_eq!(levels[1], 0);
            assert_eq!(peak(&out[1100..], 4.), [0, 0]);
        }
    }

    #[test]
    fn disabled_impacts_match_bass_only_and_a_gap_clears_the_hit() {
        let samples: Vec<_> = (0..4800)
            .map(|n| {
                let t = n as f32 * std::f32::consts::TAU / 48000.;
                [0.02 * (720. * t).sin(), 0.015 * (2480. * t).sin()]
            })
            .collect();
        let mut filter = BassFilter::new(48000);
        let old: Vec<_> = samples.iter().filter_map(|&f| filter.process(f)).collect();
        let mut stream = Converter::new(48000);
        stream.set_strength(0);
        assert_eq!(stream.convert(&samples, false), old);
        stream.set_strength(100);
        assert!(peak(stream.convert(&samples[..1200], true), 1.)[0] > 15);
        stream.process((0..2400).map(|_| [0.; 2]), true);
        assert_eq!(peak(&stream.frames, 4.), [0, 0]);
    }

    #[test]
    fn footsteps_cut_through_an_existing_low_hum() {
        let input: Vec<_> = (0..48000)
            .map(|n| {
                let t = n as f32 / 48000.;
                let phase = std::f32::consts::TAU * t;
                let mut x = 0.012 * (phase * 64.).sin();
                let age = t - 0.5;
                if (0.0..0.06).contains(&age) {
                    x += (0.024 * (phase * 580.).sin() + 0.009 * (phase * 2350.).sin())
                        * (-55. * age).exp();
                }
                [x, x]
            })
            .collect();
        let mut converter = Converter::new(48000);
        let out = converter.convert(&input, false);
        let base = peak(&out[600..1500], 1.)[0];
        let hit = peak(&out[1500..1700], 1.)[0];
        assert!(base < 6 && hit > 28, "base {base} pulse {hit}");
        assert_eq!(peak(&out[2050..], 1.)[0], base);
    }

    #[test]
    fn steady_engine_survives_and_sustained_voiced_tones_are_reduced() {
        let mut input = Vec::new();
        for n in 0..48000 {
            let t = n as f32 * std::f32::consts::TAU / 48000.;
            let engine = 0.04 * (70. * t).sin();
            let voice =
                0.06 * (173. * t).sin() + 0.04 * (519. * t).sin() + 0.01 * (2076. * t).sin();
            input.push([engine, voice]);
        }
        let mut old = Converter::new(48000);
        old.set_strength(0);
        let mut new = Converter::new(48000);
        let before = old.convert(&input, false);
        let after = new.convert(&input, false);
        let rms = |v: &[[f32; 2]], i: usize| {
            (v[1500..].iter().map(|f| f[i] * f[i]).sum::<f32>() / 1500.).sqrt()
        };
        let voice = rms(after, 1) / rms(before, 1);
        assert!(voice < 0.72, "voiced tone retained {voice}");
        let engine_only: Vec<_> = input.iter().map(|f| [f[0], f[0]]).collect();
        let before = old.convert(&engine_only, true);
        let after = new.convert(&engine_only, true);
        let engine = rms(after, 0) / rms(before, 0);
        assert!((0.88..1.02).contains(&engine), "engine retained {engine}");
    }

    #[test]
    fn repeated_contacts_are_independent_of_capture_chunk_boundaries() {
        let mut data = vec![[0.; 2]; 48000];
        for start in [4800, 17760, 30720] {
            for n in 0..1700 {
                let t = n as f32 / 48000.;
                let phase = t * std::f32::consts::TAU;
                let x = 0.018 * (phase * 540.).sin() + 0.007 * (phase * 2100.).sin();
                data[start + n][1] = x * (-55. * t).exp();
            }
        }
        let mut stream = Converter::new(48000);
        let out: Vec<_> = data
            .chunks(347)
            .flat_map(|chunk| stream.convert(chunk, false).to_vec())
            .collect();
        let mut other = Converter::new(48000);
        assert_eq!(out, other.convert(&data, false));
        for start in [300, 1110, 1920] {
            let hit = peak(&out[start..start + 250], 1.);
            assert_eq!(hit[0], 0);
            assert!(hit[1] > 28, "missed hit {start}: {hit:?}");
            assert_eq!(peak(&out[start + 350..start + 600], 1.), [0, 0]);
        }
    }

    #[test]
    fn discontinuity_does_not_replay_old_bass() {
        let mut stream = Converter::new(48000);
        let packet = [[0.35, 0.0]; 480];
        let filtered = stream.convert(&packet, false);
        assert_eq!(filtered.len(), 30);
        assert!(filtered.iter().any(|s| s[0] > 0.1));
        let quiet = stream.convert(&[[0., 0.]; 480], true);
        assert!(quiet.iter().all(|s| *s == [0., 0.]));
    }

    #[test]
    fn do_not_listen_back_to_the_controller() {
        assert!(!valid_output("Динамики (DualSense Wireless Controller)"));
        assert!(!valid_output("Speakers (2- Wireless Controller)"));
        assert!(valid_output("Наушники (5- Vault)"));
    }
}
