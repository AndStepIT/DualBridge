use anyhow::{anyhow, Result};
use std::time::{Duration, Instant};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
use windows::Win32::System::Com::*;

pub fn run(freq: f32, secs: u64) -> Result<()> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let col = enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        let count = col.GetCount()?;
        let mut target: Option<(IMMDevice, String)> = None;
        for i in 0..count {
            let dev = col.Item(i)?;
            let store = dev.OpenPropertyStore(STGM_READ)?;
            let pv = store.GetValue(&PKEY_Device_FriendlyName)?;
            let name = PropVariantToStringAlloc(&pv)?.to_string()?;
            if name.contains("DualSense") {
                target = Some((dev, name));
                break;
            }
        }
        let (dev, name) = target.ok_or_else(|| anyhow!("WASAPI endpoint DualSense не найден"))?;
        println!("WASAPI endpoint: {name}");

        let client: IAudioClient = dev.Activate(CLSCTX_ALL, None)?;
        let mix_ptr = client.GetMixFormat()?;
        let mix = *mix_ptr;
        let ch = { mix.nChannels } as usize;
        let rate = { mix.nSamplesPerSec };
        let bits = { mix.wBitsPerSample };
        let tag = { mix.wFormatTag };
        println!(
            "MixFormat: {} Hz, {} ch, {} bit, tag=0x{:04X}",
            rate, ch, bits, tag
        );

        let buf_100ns = 500_000i64; // 50 ms
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            0,
            buf_100ns,
            0,
            mix_ptr,
            None,
        )?;
        let buf_frames = client.GetBufferSize()?;
        let render: IAudioRenderClient = client.GetService()?;
        client.Start()?;

        let start = Instant::now();
        let mut phase = 0.0f32;
        let step = std::f32::consts::TAU * freq / rate as f32;

        while start.elapsed() < Duration::from_secs(secs) {
            let pad = client.GetCurrentPadding()?;
            let avail = buf_frames.saturating_sub(pad);
            if avail > 0 {
                let ptr = render.GetBuffer(avail)?;
                let floats = std::slice::from_raw_parts_mut(ptr as *mut f32, avail as usize * ch);
                for frame in floats.chunks_exact_mut(ch) {
                    let s = phase.sin() * 0.8;
                    phase = (phase + step) % std::f32::consts::TAU;
                    for sample in frame.iter_mut() {
                        *sample = 0.0;
                    }
                    if ch >= 4 {
                        frame[2] = s;
                        frame[3] = s;
                    } else {
                        // Если Windows открыла в 2ch — выведем для диагностики
                        frame[0] = s;
                        if ch > 1 {
                            frame[1] = s;
                        }
                    }
                }
                render.ReleaseBuffer(avail, 0)?;
            }
            std::thread::sleep(Duration::from_millis(5));
        }

        client.Stop()?;
        CoTaskMemFree(Some(mix_ptr as _));
        println!("WASAPI тест завершён");
    }
    Ok(())
}
