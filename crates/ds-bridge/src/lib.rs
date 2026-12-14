pub mod audio;
pub mod win_audio;

use anyhow::Result;
use audio::HapticsPipe;
use ds_bt::{find_dualsense, HidDevice};
use ds_proto::{
    crc::seal_output,
    haptics::{build_init_0x32, default_state, HapticsEncoder, SineGen, PACKET_PERIOD_US},
    input::{parse_0x31, InputState},
    OutputState,
};
use ds_usbvirt::{desc, Handler, Server, Setup};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const BT_OUT_PAD: usize = 547;
const USBIP_EXE: &str = r"C:\Program Files\USBip\usbip.exe";

#[derive(Debug, Clone)]
pub struct BridgeConfig {
    pub listen_addr: String,
    pub gain: f32,
    pub auto_attach: bool,
    pub restore_audio: bool,
}

impl Default for BridgeConfig {
    fn default() -> Self {
        Self {
            listen_addr: "127.0.0.1:3240".into(),
            gain: 2.0,
            auto_attach: true,
            restore_audio: true,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct BridgeSnapshot {
    pub bt_connected: bool,
    pub usb_attached: bool,
    pub input: InputState,
    pub input_packets: u64,
    pub haptic_packets: u64,
    pub level_l: f32,
    pub level_r: f32,
    pub status_text: String,
    pub last_error: Option<String>,
}

struct PadPair {
    out: Mutex<HidDevice>,
    feat: Mutex<HidDevice>,
}

struct Shared {
    pad: Mutex<Option<Arc<PadPair>>>,
    haptics: HapticsPipe,
    seq: AtomicU8,
    latest_input_raw: Mutex<Vec<u8>>,
    latest_input: Mutex<InputState>,
    bt_connected: AtomicBool,
    usb_attached: AtomicBool,
    input_packets: AtomicU64,
    haptic_packets: AtomicU64,
    running: AtomicBool,
    restore_audio: AtomicBool,
    saved_audio_id: Mutex<Option<String>>,
    status_text: Mutex<String>,
    last_error: Mutex<Option<String>>,
    test_haptics_until: Mutex<Option<(Instant, SineGen)>>,
}

impl Shared {
    fn set_status(&self, s: impl Into<String>) {
        *self.status_text.lock().unwrap() = s.into();
    }

    fn set_err(&self, s: impl Into<String>) {
        *self.last_error.lock().unwrap() = Some(s.into());
    }

    fn send_output_common(&self, common: &[u8]) {
        if common.len() < 47 {
            return;
        }
        let pad = self.pad.lock().unwrap().clone();
        let Some(pad) = pad else { return };
        let mut r = [0u8; 78];
        r[0] = 0x31;
        r[1] = (self.seq.fetch_add(1, Ordering::Relaxed) & 0x0F) << 4;
        r[2] = 0x10;
        r[3..50].copy_from_slice(&common[..47]);
        seal_output(&mut r);
        let res = pad.out.lock().unwrap().write(&r, Some(BT_OUT_PAD));
        if let Err(e) = res {
            self.set_err(format!("запись 0x31: {e:#}"));
        }
    }

    fn get_report(&self, s: &Setup) -> Option<Vec<u8>> {
        let ty = (s.value >> 8) as u8;
        let id = (s.value & 0xFF) as u8;
        let len = s.length as usize;
        match ty {
            1 => {
                let v = self.latest_input_raw.lock().unwrap().clone();
                if v.is_empty() {
                    Some(vec![0; len])
                } else {
                    Some(v)
                }
            }
            3 => {
                let pad = self.pad.lock().unwrap().clone();
                if let Some(pad) = pad {
                    match pad.feat.lock().unwrap().get_feature(id, len) {
                        Ok(v) => return Some(v),
                        Err(e) => {
                            self.set_err(format!("feature 0x{id:02X}: {e:#}"));
                        }
                    }
                }
                let mut z = vec![0u8; len];
                if !z.is_empty() {
                    z[0] = id;
                }
                Some(z)
            }
            _ => None,
        }
    }
}

fn audio_class_get(req: u8, value: u16, len: u16) -> Vec<u8> {
    let cs = (value >> 8) as u8;
    let mut v = match (cs, req) {
        (1, _) => vec![0],
        (2, 0x81) => 0x0000i16.to_le_bytes().to_vec(),
        (2, 0x82) => (-0x2400i16).to_le_bytes().to_vec(),
        (2, 0x83) => 0x0000i16.to_le_bytes().to_vec(),
        (2, 0x84) => 0x0100i16.to_le_bytes().to_vec(),
        _ => vec![0; len as usize],
    };
    v.truncate(len as usize);
    v
}

struct BridgeHandler(Arc<Shared>);

impl Handler for BridgeHandler {
    fn control(&self, s: &Setup, data: &[u8]) -> Option<Vec<u8>> {
        match (s.request_type, s.request) {
            (0x21, 0x0A) | (0x21, 0x0B) => Some(Vec::new()),
            (0xA1, 0x02) => Some(vec![0]),
            (0xA1, 0x03) => Some(vec![1]),
            (0xA1, 0x01) => self.0.get_report(s),
            (0x21, 0x09) => {
                let ty = (s.value >> 8) as u8;
                match ty {
                    3 => {
                        let pad = self.0.pad.lock().unwrap().clone();
                        if let Some(pad) = pad {
                            let _ = pad.feat.lock().unwrap().set_feature(data);
                        }
                    }
                    2 => {
                        if data.len() >= 48 && data[0] == 0x02 {
                            self.0.send_output_common(&data[1..48]);
                        }
                    }
                    _ => {}
                }
                Some(Vec::new())
            }
            (0x21, 0x01) | (0x22, 0x01) => Some(Vec::new()),
            (0xA1, r @ 0x81..=0x84) => Some(audio_class_get(r, s.value, s.length)),
            (0xA2, 0x81..=0x84) => Some(vec![0x80, 0xBB, 0x00]),
            _ => None,
        }
    }

    fn out_transfer(&self, ep: u8, iso: bool, data: &[u8]) {
        match (ep, iso) {
            (desc::EP_HID_OUT, false) => {
                if data.len() >= 48 && data[0] == 0x02 {
                    self.0.send_output_common(&data[1..48]);
                }
            }
            (desc::EP_AUDIO_OUT, true) => self.0.haptics.push_usb_audio(data),
            _ => {}
        }
    }

    fn iso_in(&self, _ep: u8, packet_len: usize) -> Vec<u8> {
        vec![0; packet_len.min(192)]
    }

    fn attached(&self) {
        self.0.usb_attached.store(true, Ordering::Relaxed);
        self.0.set_status("Виртуальный USB DualSense подключён");
        if self.0.restore_audio.load(Ordering::Relaxed) {
            let saved = self.0.saved_audio_id.lock().unwrap().clone();
            std::thread::spawn(move || {
                // Даём Windows пару секунд на регистрацию нового аудиоэндпоинта
                std::thread::sleep(Duration::from_millis(2200));
                if let Some(id) = saved {
                    let _ = win_audio::set_default_render_device(&id);
                } else if let Ok((id, _)) = win_audio::find_non_dualsense_render() {
                    let _ = win_audio::set_default_render_device(&id);
                }
            });
        }
    }

    fn detached(&self) {
        self.0.usb_attached.store(false, Ordering::Relaxed);
        self.0.set_status("Виртуальный USB отключён");
    }
}

pub struct BridgeHandle {
    shared: Arc<Shared>,
    listen_addr: String,
}

impl BridgeHandle {
    pub fn snapshot(&self) -> BridgeSnapshot {
        let (level_l, level_r) = self.shared.haptics.levels();
        BridgeSnapshot {
            bt_connected: self.shared.bt_connected.load(Ordering::Relaxed),
            usb_attached: self.shared.usb_attached.load(Ordering::Relaxed),
            input: *self.shared.latest_input.lock().unwrap(),
            input_packets: self.shared.input_packets.load(Ordering::Relaxed),
            haptic_packets: self.shared.haptic_packets.load(Ordering::Relaxed),
            level_l,
            level_r,
            status_text: self.shared.status_text.lock().unwrap().clone(),
            last_error: self.shared.last_error.lock().unwrap().clone(),
        }
    }

    pub fn set_gain(&self, gain: f32) {
        self.shared.haptics.set_gain(gain);
    }

    pub fn set_restore_audio(&self, enabled: bool) {
        self.shared.restore_audio.store(enabled, Ordering::Relaxed);
    }

    pub fn send_output(&self, st: &OutputState) {
        let mut common = [0u8; 47];
        st.fill_common(&mut common);
        self.shared.send_output_common(&common);
    }

    pub fn trigger_test_haptics(&self, freq: f32, amp: f32, secs: f32) {
        let until = Instant::now() + Duration::from_secs_f32(secs);
        *self.shared.test_haptics_until.lock().unwrap() = Some((until, SineGen::new(freq, amp)));
    }

    pub fn attach_usb(&self) -> Result<()> {
        if let Ok((id, name)) = win_audio::get_default_render_device() {
            if !name.contains("DualSense") {
                *self.shared.saved_audio_id.lock().unwrap() = Some(id);
            }
        }
        let host = self
            .listen_addr
            .split(':')
            .next()
            .unwrap_or("127.0.0.1");
        let st = std::process::Command::new(USBIP_EXE)
            .args(["attach", "-r", host, "-b", ds_usbvirt::server::BUSID])
            .status()?;
        if !st.success() {
            anyhow::bail!("usbip attach завершился с кодом {st}");
        }
        Ok(())
    }

    pub fn detach_usb(&self) -> Result<()> {
        for p in 1..=4 {
            let _ = std::process::Command::new(USBIP_EXE)
                .args(["detach", "-p", &p.to_string()])
                .output();
        }
        Ok(())
    }

    pub fn restore_default_audio(&self) -> Result<String> {
        let saved = self.shared.saved_audio_id.lock().unwrap().clone();
        if let Some(id) = saved {
            win_audio::set_default_render_device(&id)?;
            return Ok("Восстановлено исходное аудиоустройство".into());
        }
        let (id, name) = win_audio::find_non_dualsense_render()?;
        win_audio::set_default_render_device(&id)?;
        Ok(format!("Звук переключён на: {name}"))
    }

    pub fn stop(&self) {
        self.shared.running.store(false, Ordering::Relaxed);
        let _ = self.detach_usb();
    }
}

pub fn start_bridge(cfg: BridgeConfig) -> Arc<BridgeHandle> {
    unsafe {
        windows::Win32::Media::timeBeginPeriod(1);
    }

    if let Ok((id, name)) = win_audio::get_default_render_device() {
        if !name.contains("DualSense") {
            let _ = id;
        }
    }

    let shared = Arc::new(Shared {
        pad: Mutex::new(None),
        haptics: HapticsPipe::new(cfg.gain),
        seq: AtomicU8::new(1),
        latest_input_raw: Mutex::new(Vec::new()),
        latest_input: Mutex::new(InputState::default()),
        bt_connected: AtomicBool::new(false),
        usb_attached: AtomicBool::new(false),
        input_packets: AtomicU64::new(0),
        haptic_packets: AtomicU64::new(0),
        running: AtomicBool::new(true),
        restore_audio: AtomicBool::new(cfg.restore_audio),
        saved_audio_id: Mutex::new(None),
        status_text: Mutex::new("Ожидание DualSense по Bluetooth...".into()),
        last_error: Mutex::new(None),
        test_haptics_until: Mutex::new(None),
    });

    if let Ok((id, name)) = win_audio::get_default_render_device() {
        if !name.contains("DualSense") {
            *shared.saved_audio_id.lock().unwrap() = Some(id);
        }
    }

    let server = Server::new(BridgeHandler(shared.clone()));
    let handle = Arc::new(BridgeHandle {
        shared: shared.clone(),
        listen_addr: cfg.listen_addr.clone(),
    });

    // 1. USB/IP сервер
    {
        let server = server.clone();
        let addr = cfg.listen_addr.clone();
        let sh = shared.clone();
        std::thread::spawn(move || {
            if let Err(e) = server.run(&addr) {
                sh.set_err(format!("USB/IP сервер: {e}"));
            }
        });
    }

    // 2. Поток поиска и чтения BT-пада (автопереподключение)
    {
        let sh = shared.clone();
        let srv = server.clone();
        std::thread::spawn(move || {
            while sh.running.load(Ordering::Relaxed) {
                let info = match find_dualsense(true) {
                    Ok(i) => i,
                    Err(_) => {
                        sh.bt_connected.store(false, Ordering::Relaxed);
                        *sh.pad.lock().unwrap() = None;
                        sh.set_status("DualSense по Bluetooth не найден (нажмите PS)");
                        std::thread::sleep(Duration::from_millis(1200));
                        continue;
                    }
                };

                let open_all = (|| -> Result<(HidDevice, HidDevice, HidDevice)> {
                    let reader = HidDevice::open(&info)?;
                    let out = HidDevice::open(&info)?;
                    let feat = HidDevice::open(&info)?;
                    feat.get_feature(ds_proto::FEATURE_CALIBRATION, 41)?;
                    let init = build_init_0x32(&default_state((0, 64, 255)));
                    out.write(&init, Some(BT_OUT_PAD))?;
                    Ok((reader, out, feat))
                })();

                let (reader, out, feat) = match open_all {
                    Ok(v) => v,
                    Err(e) => {
                        sh.set_err(format!("Подключение BT: {e:#}"));
                        std::thread::sleep(Duration::from_millis(1000));
                        continue;
                    }
                };

                *sh.pad.lock().unwrap() = Some(Arc::new(PadPair {
                    out: Mutex::new(out),
                    feat: Mutex::new(feat),
                }));
                sh.bt_connected.store(true, Ordering::Relaxed);
                *sh.last_error.lock().unwrap() = None;
                sh.set_status("BT DualSense подключён");

                let mut buf = vec![0u8; reader.info.input_len as usize];
                while sh.running.load(Ordering::Relaxed) {
                    match reader.read(&mut buf) {
                        Ok(n) if n >= 65 && buf[0] == 0x31 => {
                            let mut usb = [0u8; 64];
                            usb[0] = 0x01;
                            usb[1..64].copy_from_slice(&buf[2..65]);
                            *sh.latest_input_raw.lock().unwrap() = usb.to_vec();
                            if let Some(parsed) = parse_0x31(&buf[..n]) {
                                *sh.latest_input.lock().unwrap() = parsed;
                            }
                            srv.push_input(&usb);
                            sh.input_packets.fetch_add(1, Ordering::Relaxed);
                        }
                        Ok(_) => {}
                        Err(e) => {
                            sh.set_err(format!("BT отключился: {e:#}"));
                            break;
                        }
                    }
                }
                sh.bt_connected.store(false, Ordering::Relaxed);
                *sh.pad.lock().unwrap() = None;
                std::thread::sleep(Duration::from_millis(500));
            }
        });
    }

    // 3. Поток haptics 10.667 мс
    {
        let sh = shared.clone();
        std::thread::spawn(move || {
            let mut enc = HapticsEncoder::new();
            let period = Duration::from_micros(PACKET_PERIOD_US);
            let mut next = Instant::now();
            while sh.running.load(Ordering::Relaxed) {
                let test_pkt = {
                    let mut guard = sh.test_haptics_until.lock().unwrap();
                    if let Some((until, gen)) = guard.as_mut() {
                        if Instant::now() < *until {
                            Some(gen.next_packet())
                        } else {
                            *guard = None;
                            None
                        }
                    } else {
                        None
                    }
                };

                let pkt_data = test_pkt.or_else(|| sh.haptics.pop_packet());
                if let Some(p) = pkt_data {
                    let pad = sh.pad.lock().unwrap().clone();
                    if let Some(pad) = pad {
                        let pkt = enc.build(&p);
                        if let Err(e) = pad.out.lock().unwrap().write(&pkt, Some(BT_OUT_PAD)) {
                            sh.set_err(format!("запись 0x32: {e:#}"));
                        } else {
                            sh.haptic_packets.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                }

                next += period;
                let now = Instant::now();
                if next < now {
                    next = now;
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

    // 4. Авто-attach USB/IP
    if cfg.auto_attach {
        let h = handle.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(700));
            if let Err(e) = h.attach_usb() {
                h.shared.set_err(format!("usbip attach: {e:#}"));
            }
        });
    }

    handle
}
