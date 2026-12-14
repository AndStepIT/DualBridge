mod audio;

use anyhow::{anyhow, Result};
use audio::HapticsPipe;
use clap::Parser;
use ds_bt::{find_dualsense, HidDevice};
use ds_proto::{
    crc::seal_output,
    haptics::{build_init_0x32, default_state, HapticsEncoder, PACKET_PERIOD_US},
};
use ds_usbvirt::{desc, Handler, Server, Setup};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Parser)]
#[command(name = "dsbridge", about = "DualSense BT → виртуальный USB DualSense (USB/IP)")]
struct Args {
    /// Адрес USB/IP-сервера
    #[arg(long, default_value = "127.0.0.1:3240")]
    listen: String,
    /// Автоматически выполнить `usbip attach` после старта
    #[arg(long)]
    attach: bool,
    /// Усиление haptics
    #[arg(long, default_value_t = 2.0)]
    gain: f32,
}

const BT_OUT_PAD: usize = 547;

struct Bridge {
    pad_out: Mutex<HidDevice>,
    pad_feat: Mutex<HidDevice>,
    haptics: HapticsPipe,
    seq: AtomicU8,
    latest_input: Mutex<Vec<u8>>,
}

impl Bridge {
    /// `common` — 47 байт состояния (то же, что в USB-отчёте 0x02 после ID).
    fn send_output_state(&self, common: &[u8]) {
        if common.len() < 47 {
            return;
        }
        let mut r = [0u8; 78];
        r[0] = 0x31;
        r[1] = (self.seq.fetch_add(1, Ordering::Relaxed) & 0x0F) << 4;
        r[2] = 0x10;
        r[3..50].copy_from_slice(&common[..47]);
        seal_output(&mut r);
        if let Err(e) = self.pad_out.lock().unwrap().write(&r, Some(BT_OUT_PAD)) {
            eprintln!("[bridge] запись 0x31: {e:#}");
        }
    }

    fn get_report(&self, s: &Setup) -> Option<Vec<u8>> {
        let ty = (s.value >> 8) as u8;
        let id = (s.value & 0xFF) as u8;
        let len = s.length as usize;
        match ty {
            1 => {
                let v = self.latest_input.lock().unwrap().clone();
                if v.is_empty() {
                    Some(vec![0; len])
                } else {
                    Some(v)
                }
            }
            3 => match self.pad_feat.lock().unwrap().get_feature(id, len) {
                Ok(v) => Some(v),
                Err(e) => {
                    eprintln!("[bridge] feature 0x{id:02X}: {e:#}");
                    let mut z = vec![0u8; len];
                    if !z.is_empty() {
                        z[0] = id;
                    }
                    Some(z)
                }
            },
            _ => None,
        }
    }
}

fn audio_class_get(req: u8, value: u16, len: u16) -> Vec<u8> {
    let cs = (value >> 8) as u8;
    let mut v = match (cs, req) {
        (1, _) => vec![0],                                         // mute = off
        (2, 0x81) => 0x0000i16.to_le_bytes().to_vec(),             // CUR
        (2, 0x82) => (-0x2400i16).to_le_bytes().to_vec(),          // MIN
        (2, 0x83) => 0x0000i16.to_le_bytes().to_vec(),             // MAX
        (2, 0x84) => 0x0100i16.to_le_bytes().to_vec(),             // RES
        _ => vec![0; len as usize],
    };
    v.truncate(len as usize);
    v
}

impl Handler for Bridge {
    fn control(&self, s: &Setup, data: &[u8]) -> Option<Vec<u8>> {
        match (s.request_type, s.request) {
            // --- HID class ---
            (0x21, 0x0A) | (0x21, 0x0B) => Some(Vec::new()), // SET_IDLE / SET_PROTOCOL
            (0xA1, 0x02) => Some(vec![0]),                   // GET_IDLE
            (0xA1, 0x03) => Some(vec![1]),                   // GET_PROTOCOL
            (0xA1, 0x01) => self.get_report(s),
            (0x21, 0x09) => {
                let ty = (s.value >> 8) as u8;
                match ty {
                    3 => {
                        let _ = self.pad_feat.lock().unwrap().set_feature(data);
                    }
                    2 => {
                        if data.len() >= 48 && data[0] == 0x02 {
                            self.send_output_state(&data[1..48]);
                        }
                    }
                    _ => {}
                }
                Some(Vec::new())
            }
            // --- Audio class ---
            (0x21, 0x01) | (0x22, 0x01) => Some(Vec::new()), // SET_CUR
            (0xA1, r @ 0x81..=0x84) => Some(audio_class_get(r, s.value, s.length)),
            (0xA2, r @ 0x81..=0x84) => {
                // sampling frequency control: 48000 Гц (3 байта)
                let _ = r;
                Some(vec![0x80, 0xBB, 0x00])
            }
            _ => None,
        }
    }

    fn out_transfer(&self, ep: u8, iso: bool, data: &[u8]) {
        match (ep, iso) {
            (desc::EP_HID_OUT, false) => {
                if data.len() >= 48 && data[0] == 0x02 {
                    self.send_output_state(&data[1..48]);
                }
            }
            (desc::EP_AUDIO_OUT, true) => self.haptics.push_usb_audio(data),
            _ => {}
        }
    }

    fn iso_in(&self, _ep: u8, packet_len: usize) -> Vec<u8> {
        vec![0; packet_len.min(192)]
    }

    fn interface_changed(&self, interface: u8, alt: u8) {
        eprintln!("[bridge] interface {interface} → alt {alt}");
    }

    fn attached(&self) {
        eprintln!("[bridge] хост подключился к виртуальному DualSense");
    }

    fn detached(&self) {
        eprintln!("[bridge] хост отключился");
    }
}

fn main() -> Result<()> {
    let args = Args::parse();
    unsafe {
        windows::Win32::Media::timeBeginPeriod(1);
    }

    let info = find_dualsense(true).map_err(|e| anyhow!("{e}. Отключите USB-кабель и включите пад кнопкой PS."))?;
    println!("BT-пад: {}", info.path);
    let reader = HidDevice::open(&info)?;
    let pad_out = HidDevice::open(&info)?;
    let pad_feat = HidDevice::open(&info)?;

    // перевод в полный режим (0x31) и init
    pad_feat.get_feature(ds_proto::FEATURE_CALIBRATION, 41)?;
    let init = build_init_0x32(&default_state((0, 0, 64)));
    pad_out.write(&init, Some(BT_OUT_PAD))?;

    let bridge = Arc::new_cyclic(|_| ()); // placeholder, чтобы не путаться с типами
    let _ = bridge;
    let handler = Bridge {
        pad_out: Mutex::new(pad_out),
        pad_feat: Mutex::new(pad_feat),
        haptics: HapticsPipe::new(args.gain),
        seq: AtomicU8::new(1),
        latest_input: Mutex::new(Vec::new()),
    };
    let server = Server::new(handler);

    // --- чтение входных отчётов пада → USB-отчёт 0x01 ---
    {
        let server = server.clone();
        std::thread::spawn(move || {
            let mut buf = vec![0u8; reader.info.input_len as usize];
            let mut n_reports = 0u64;
            loop {
                match reader.read(&mut buf) {
                    Ok(n) if n >= 65 && buf[0] == 0x31 => {
                        let mut usb = [0u8; 64];
                        usb[0] = 0x01;
                        usb[1..64].copy_from_slice(&buf[2..65]);
                        *server.handler().latest_input.lock().unwrap() = usb.to_vec();
                        server.push_input(&usb);
                        n_reports += 1;
                        if n_reports % 1000 == 0 {
                            eprintln!("[bridge] входных отчётов: {n_reports}");
                        }
                    }
                    Ok(_) => {}
                    Err(e) => {
                        eprintln!("[bridge] чтение пада: {e:#}");
                        std::thread::sleep(Duration::from_millis(500));
                    }
                }
            }
        });
    }

    // --- haptics: каждые 10.667 мс отправляем пакет 0x32 ---
    {
        let server = server.clone();
        std::thread::spawn(move || {
            let mut enc = HapticsEncoder::new();
            let period = Duration::from_micros(PACKET_PERIOD_US);
            let mut next = Instant::now();
            loop {
                if let Some(p) = server.handler().haptics.pop_packet() {
                    let pkt = enc.build(&p);
                    if let Err(e) = server.handler().pad_out.lock().unwrap().write(&pkt, Some(BT_OUT_PAD)) {
                        eprintln!("[bridge] запись 0x32: {e:#}");
                    }
                }
                next += period;
                let now = Instant::now();
                if next < now {
                    next = now; // отстали — не накапливаем долг
                }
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
        });
    }

    if args.attach {
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_millis(800));
            let exe = r"C:\Program Files\USBip\usbip.exe";
            match std::process::Command::new(exe).args(["attach", "-r", "127.0.0.1", "-b", ds_usbvirt::server::BUSID]).status() {
                Ok(s) => eprintln!("[bridge] usbip attach: {s}"),
                Err(e) => eprintln!("[bridge] usbip attach не запустился: {e}"),
            }
        });
    }

    server.run(&args.listen)?;
    Ok(())
}
