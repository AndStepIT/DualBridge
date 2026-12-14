mod audio_test;

use anyhow::Result;
use clap::{Parser, Subcommand};
use ds_bt::{enumerate, find_dualsense, HidDevice};
use ds_proto::{
    haptics::{HapticsEncoder, SineGen, PACKET_PERIOD_US},
    input::parse_0x31,
    trigger::TriggerEffect,
    OutputState,
};
use std::time::{Duration, Instant};

#[derive(Parser)]
#[command(name = "dsctl", about = "DualSense BT toolkit (этап 1)")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Перечислить HID-устройства Sony
    List,
    /// Прочитать feature 0x05 и принять несколько входных отчётов по BT
    Probe {
        #[arg(long)]
        usb: bool,
    },
    /// Снять HID report descriptor (пытается через IOCTL) и сохранить в файл
    Descriptor {
        #[arg(long)]
        usb: bool,
        out: String,
    },
    /// Прочитать feature-отчёт по id/длине (для эталонов по USB)
    Feature {
        id: u8,
        len: usize,
        #[arg(long)]
        usb: bool,
    },
    /// Список полей отчётов (сверка с эталонным дескриптором)
    Caps {
        #[arg(long)]
        usb: bool,
    },
    /// Цвет лайтбара (0x31 по BT или 0x02 по USB)
    Lightbar {
        r: u8,
        g: u8,
        b: u8,
        #[arg(long)]
        usb: bool,
    },
    /// Эффект на курок: left/right, rigid|pulse|off
    Trigger {
        side: String,
        mode: String,
        #[arg(default_value_t = 2)]
        start: u8,
        #[arg(default_value_t = 200)]
        force: u8,
        #[arg(long)]
        usb: bool,
    },
    /// Тест сквозного WASAPI-потока на виртуальный DualSense (каналы 3-4)
    AudioTest {
        #[arg(default_value_t = 60.0)]
        freq: f32,
        #[arg(default_value_t = 4)]
        secs: u64,
    },
    /// Тест HD-haptics по BT: синус `freq` Гц, `amp` 0..127, `secs` секунд
    Haptics {
        #[arg(default_value_t = 80.0)]
        freq: f32,
        #[arg(default_value_t = 100.0)]
        amp: f32,
        #[arg(default_value_t = 3)]
        secs: u64,
        /// Дополнять отчёт нулями до максимальной длины (OutputReportByteLength)
        #[arg(long)]
        pad: bool,
        /// Не шлём предварительный init (0x32 с состоянием)
        #[arg(long)]
        no_init: bool,
        /// Использовать HidD_SetOutputReport вместо WriteFile
        #[arg(long)]
        ctrl: bool,
    },
}

fn open_bt() -> Result<HidDevice> {
    let info = find_dualsense(true)?;
    println!(
        "BT: in={} out={} feat={}\n  {}",
        info.input_len, info.output_len, info.feature_len, info.path
    );
    HidDevice::open(&info)
}

fn send(dev: &HidDevice, data: &[u8], pad: bool, ctrl: bool) -> Result<()> {
    if ctrl {
        dev.set_output_report(data)
    } else {
        let p = pad.then_some(dev.info.output_len as usize);
        dev.write(data, p).map(|_| ())
    }
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.cmd {
        Cmd::List => {
            for d in enumerate(Some(ds_proto::VID_SONY))? {
                println!(
                    "{:04X}:{:04X} {} usage={:04X}:{:04X} in={} out={} feat={}\n  {}",
                    d.vid,
                    d.pid,
                    if d.is_bt { "BT " } else { "USB" },
                    d.usage_page,
                    d.usage,
                    d.input_len,
                    d.output_len,
                    d.feature_len,
                    d.path
                );
            }
        }
        Cmd::Probe { usb } => {
            let info = find_dualsense(!usb)?;
            println!("{info:#?}");
            let dev = HidDevice::open(&info)?;
            let f = dev.get_feature(ds_proto::FEATURE_CALIBRATION, 41)?;
            println!("feature 0x05 ({} байт): {:02X?}", f.len(), &f[..16.min(f.len())]);
            let mut buf = vec![0u8; info.input_len as usize];
            for _ in 0..5 {
                let n = dev.read(&mut buf)?;
                print!("in[{n}] id=0x{:02X} ", buf[0]);
                if let Some(s) = parse_0x31(&buf[..n]) {
                    println!("{s:?}");
                } else {
                    println!();
                }
            }
        }
        Cmd::Descriptor { usb, out } => {
            let info = find_dualsense(!usb)?;
            let dev = HidDevice::open(&info)?;
            let d = dev.report_descriptor()?;
            println!("{} байт", d.len());
            std::fs::write(&out, &d)?;
        }
        Cmd::Feature { id, len, usb } => {
            let info = find_dualsense(!usb)?;
            let dev = HidDevice::open(&info)?;
            let f = dev.get_feature(id, len)?;
            println!("{:02X?}", f);
        }
        Cmd::Caps { usb } => {
            let info = find_dualsense(!usb)?;
            let mut f = ds_bt::field_caps(&info.path)?;
            f.sort_by_key(|c| (c.kind, c.report_id));
            for c in f {
                println!(
                    "{:7} id=0x{:02X} page=0x{:04X} usage=0x{:04X} bits={} count={}{}",
                    c.kind, c.report_id, c.usage_page, c.usage, c.bit_size, c.count,
                    if c.is_button { " (buttons)" } else { "" }
                );
            }
        }
        Cmd::Lightbar { r, g, b, usb } => {
            let info = find_dualsense(!usb)?;
            let dev = HidDevice::open(&info)?;
            let st = OutputState { lightbar: Some((r, g, b)), ..Default::default() };
            if usb {
                send(&dev, &st.build_0x02(), false, false)?;
            } else {
                dev.get_feature(ds_proto::FEATURE_CALIBRATION, 41)?;
                send(&dev, &st.build_0x31(0), false, false)?;
            }
            println!("отправлено");
        }
        Cmd::Trigger { side, mode, start, force, usb } => {
            let info = find_dualsense(!usb)?;
            let dev = HidDevice::open(&info)?;
            let eff = match mode.as_str() {
                "rigid" => TriggerEffect::Rigid { start, force },
                "pulse" => TriggerEffect::Pulse { start, force, freq: 20 },
                _ => TriggerEffect::Off,
            };
            let mut st = OutputState::default();
            if side == "left" {
                st.left_trigger = Some(eff);
            } else {
                st.right_trigger = Some(eff);
            }
            if usb {
                send(&dev, &st.build_0x02(), false, false)?;
            } else {
                dev.get_feature(ds_proto::FEATURE_CALIBRATION, 41)?;
                send(&dev, &st.build_0x31(0), false, false)?;
            }
            println!("отправлено: {side} {mode}");
        }
        Cmd::AudioTest { freq, secs } => {
            audio_test::run(freq, secs)?;
        }
        Cmd::Haptics { freq, amp, secs, pad, no_init, ctrl } => {
            let dev = open_bt()?;
            dev.get_feature(ds_proto::FEATURE_CALIBRATION, 41)?;
            if !no_init {
                let init = ds_proto::haptics::build_init_0x32(&ds_proto::haptics::default_state((0, 0, 255)));
                send(&dev, &init, pad, ctrl)?;
                println!("init 0x32 отправлен (pad={pad}, ctrl={ctrl})");
                std::thread::sleep(Duration::from_millis(50));
            }

            let mut enc = HapticsEncoder::new();
            let mut gen = SineGen::new(freq, amp);
            let period = Duration::from_micros(PACKET_PERIOD_US);
            let start = Instant::now();
            let mut next = start;
            let mut n = 0u64;
            while start.elapsed() < Duration::from_secs(secs) {
                let pkt = enc.build(&gen.next_packet());
                if let Err(e) = send(&dev, &pkt, pad, ctrl) {
                    println!("ошибка на пакете {n}: {e:#}");
                    return Ok(());
                }
                n += 1;
                next += period;
                // грубый pacing (spin + sleep); высокоточный таймер добавим на этапе 2
                loop {
                    let now = Instant::now();
                    if now >= next {
                        break;
                    }
                    if next - now > Duration::from_millis(2) {
                        std::thread::sleep(Duration::from_millis(1));
                    } else {
                        std::hint::spin_loop();
                    }
                }
            }
            println!("отправлено {n} пакетов 0x32");
        }
    }
    Ok(())
}
