//! Минимальный USB/IP-сервер (протокол 1.1.1) для одного виртуального full-speed устройства.
//!
//! Клиент — драйвер `usbip-win2` (`usbip attach -r 127.0.0.1 -b 1-1`).
//! Стандартные запросы EP0 (дескрипторы, SET_CONFIGURATION, SET_INTERFACE) обрабатываются здесь,
//! class/vendor — делегируются в [`Handler`].

use crate::desc;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet, VecDeque};
use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const USBIP_VERSION: u16 = 0x0111;
const OP_REQ_DEVLIST: u16 = 0x8005;
const OP_REP_DEVLIST: u16 = 0x0005;
const OP_REQ_IMPORT: u16 = 0x8003;
const OP_REP_IMPORT: u16 = 0x0003;
const CMD_SUBMIT: u32 = 1;
const CMD_UNLINK: u32 = 2;
const RET_SUBMIT: u32 = 3;
const RET_UNLINK: u32 = 4;
const EPIPE: i32 = -32;
const ECONNRESET: i32 = -104;

pub const BUSID: &str = "1-1";

#[derive(Debug, Clone, Copy)]
pub struct Setup {
    pub request_type: u8,
    pub request: u8,
    pub value: u16,
    pub index: u16,
    pub length: u16,
}

impl Setup {
    fn parse(b: [u8; 8]) -> Self {
        Self {
            request_type: b[0],
            request: b[1],
            value: u16::from_le_bytes([b[2], b[3]]),
            index: u16::from_le_bytes([b[4], b[5]]),
            length: u16::from_le_bytes([b[6], b[7]]),
        }
    }
    pub fn is_in(&self) -> bool {
        self.request_type & 0x80 != 0
    }
    /// 0 = standard, 1 = class, 2 = vendor
    pub fn kind(&self) -> u8 {
        (self.request_type >> 5) & 3
    }
    /// 0 = device, 1 = interface, 2 = endpoint
    pub fn recipient(&self) -> u8 {
        self.request_type & 0x1F
    }
}

/// Логика устройства.
pub trait Handler: Send + Sync + 'static {
    /// class/vendor запрос EP0 (для IN — вернуть данные, `None` = STALL).
    fn control(&self, s: &Setup, data_out: &[u8]) -> Option<Vec<u8>>;
    /// OUT-передача на не-control endpoint (для iso — все пакеты подряд).
    fn out_transfer(&self, ep: u8, iso: bool, data: &[u8]);
    /// Данные для iso IN пакета (микрофон). По умолчанию тишина.
    fn iso_in(&self, _ep: u8, packet_len: usize) -> Vec<u8> {
        vec![0; packet_len]
    }
    fn interface_changed(&self, _interface: u8, _alt: u8) {}
    fn attached(&self) {}
    fn detached(&self) {}
}

struct PendingIn {
    seq: u32,
    buf_len: u32,
}

struct Delayed {
    due: Instant,
    seq: u32,
    bytes: Vec<u8>,
}
impl PartialEq for Delayed {
    fn eq(&self, o: &Self) -> bool {
        self.due == o.due && self.seq == o.seq
    }
}
impl Eq for Delayed {}
impl PartialOrd for Delayed {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Delayed {
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        (self.due, self.seq).cmp(&(o.due, o.seq))
    }
}

#[derive(Default)]
struct State {
    pending_in: VecDeque<PendingIn>,
    latest: Option<Vec<u8>>,
    next_deadline: HashMap<u8, Instant>,
    delayed_seqs: HashSet<u32>,
    cancelled: HashSet<u32>,
    alt: [u8; 4],
    configured: bool,
}

struct Conn {
    stream: Mutex<TcpStream>,
    state: Mutex<State>,
    sched: Sender<Delayed>,
}

impl Conn {
    fn send(&self, bytes: &[u8]) -> io::Result<()> {
        let mut s = self.stream.lock().unwrap();
        s.write_all(bytes)
    }
}

pub struct Server<H: Handler> {
    handler: Arc<H>,
    conn: Mutex<Option<Arc<Conn>>>,
    trace: bool,
}

fn rd_u32(r: &mut impl Read) -> io::Result<u32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b)?;
    Ok(u32::from_be_bytes(b))
}

fn put_u32(v: &mut Vec<u8>, x: u32) {
    v.extend_from_slice(&x.to_be_bytes());
}

fn device_struct() -> Vec<u8> {
    let mut v = Vec::with_capacity(312);
    let mut path = format!("/sys/devices/ds-virt/{BUSID}").into_bytes();
    path.resize(256, 0);
    v.extend_from_slice(&path);
    let mut bus = BUSID.as_bytes().to_vec();
    bus.resize(32, 0);
    v.extend_from_slice(&bus);
    put_u32(&mut v, 1); // busnum
    put_u32(&mut v, 2); // devnum
    put_u32(&mut v, 3); // speed: USB_SPEED_HIGH
    v.extend_from_slice(&desc::VID.to_be_bytes());
    v.extend_from_slice(&desc::PID.to_be_bytes());
    v.extend_from_slice(&u16::from_le_bytes([desc::DEVICE[12], desc::DEVICE[13]]).to_be_bytes()); // bcdDevice
    v.push(desc::DEVICE[4]); // class
    v.push(desc::DEVICE[5]);
    v.push(desc::DEVICE[6]);
    v.push(1); // bConfigurationValue
    v.push(1); // bNumConfigurations
    v.push(4); // bNumInterfaces
    debug_assert_eq!(v.len(), 312);
    v
}

fn iface_structs() -> Vec<u8> {
    // (class, subclass, protocol, pad) ×4
    vec![1, 1, 0, 0, 1, 2, 0, 0, 1, 2, 0, 0, 3, 0, 0, 0]
}

struct Iso {
    offset: u32,
    length: u32,
}

impl<H: Handler> Server<H> {
    pub fn new(handler: H) -> Arc<Self> {
        Arc::new(Self {
            handler: Arc::new(handler),
            conn: Mutex::new(None),
            trace: std::env::var_os("DS_USBIP_TRACE").is_some(),
        })
    }

    pub fn handler(&self) -> &Arc<H> {
        &self.handler
    }

    fn log(&self, s: impl FnOnce() -> String) {
        if self.trace {
            eprintln!("[usbip] {}", s());
        }
    }

    /// Блокирующий accept-цикл.
    pub fn run(self: &Arc<Self>, addr: &str) -> io::Result<()> {
        let l = TcpListener::bind(addr)?;
        eprintln!("[usbip] слушаю {addr}, busid {BUSID}");
        for s in l.incoming() {
            match s {
                Ok(s) => {
                    let _ = s.set_nodelay(true);
                    if let Err(e) = self.serve(s) {
                        self.log(|| format!("соединение закрыто: {e}"));
                    }
                    *self.conn.lock().unwrap() = None;
                    self.handler.detached();
                }
                Err(e) => eprintln!("[usbip] accept: {e}"),
            }
        }
        Ok(())
    }

    /// Отдать входной отчёт хосту (HID interrupt IN `ep`, например 0x84).
    pub fn push_input(&self, data: &[u8]) {
        let conn = match self.conn.lock().unwrap().clone() {
            Some(c) => c,
            None => return,
        };
        let mut st = conn.state.lock().unwrap();
        if let Some(p) = st.pending_in.pop_front() {
            drop(st);
            let n = data.len().min(p.buf_len as usize);
            let msg = ret_submit(p.seq, 0, n as u32, 0, 0xFFFF_FFFF, 0, &data[..n], &[]);
            let _ = conn.send(&msg);
        } else {
            st.latest = Some(data.to_vec());
        }
    }

    pub fn is_attached(&self) -> bool {
        self.conn.lock().unwrap().is_some()
    }

    /// Close our own import, regardless of which port the driver assigned.
    pub fn disconnect(&self) -> io::Result<()> {
        if let Some(conn) = self.conn.lock().unwrap().clone() {
            conn.stream.lock().unwrap().shutdown(std::net::Shutdown::Both)?;
        }
        Ok(())
    }

    fn serve(self: &Arc<Self>, mut s: TcpStream) -> io::Result<()> {
        // --- OP-фаза ---
        loop {
            let mut h = [0u8; 8];
            s.read_exact(&mut h)?;
            let code = u16::from_be_bytes([h[2], h[3]]);
            match code {
                OP_REQ_DEVLIST => {
                    let mut r = Vec::new();
                    r.extend_from_slice(&USBIP_VERSION.to_be_bytes());
                    r.extend_from_slice(&OP_REP_DEVLIST.to_be_bytes());
                    put_u32(&mut r, 0);
                    put_u32(&mut r, 1);
                    r.extend(device_struct());
                    r.extend(iface_structs());
                    s.write_all(&r)?;
                    self.log(|| "devlist".into());
                }
                OP_REQ_IMPORT => {
                    let mut busid = [0u8; 32];
                    s.read_exact(&mut busid)?;
                    let mut r = Vec::new();
                    r.extend_from_slice(&USBIP_VERSION.to_be_bytes());
                    r.extend_from_slice(&OP_REP_IMPORT.to_be_bytes());
                    put_u32(&mut r, 0);
                    r.extend(device_struct());
                    s.write_all(&r)?;
                    self.log(|| "import ok → URB-фаза".into());
                    break;
                }
                other => {
                    self.log(|| format!("неизвестная операция 0x{other:04X}"));
                    return Ok(());
                }
            }
        }

        // --- URB-фаза ---
        let (tx, rx) = mpsc::channel::<Delayed>();
        let conn = Arc::new(Conn {
            stream: Mutex::new(s.try_clone()?),
            state: Mutex::new(State::default()),
            sched: tx,
        });
        *self.conn.lock().unwrap() = Some(conn.clone());
        self.handler.attached();

        let sconn = Arc::downgrade(&conn);
        std::thread::spawn(move || scheduler(sconn, rx));

        loop {
            let command = rd_u32(&mut s)?;
            let seq = rd_u32(&mut s)?;
            let devid = rd_u32(&mut s)?;
            let dir = rd_u32(&mut s)?;
            let ep = rd_u32(&mut s)?;
            let mut rest = [0u8; 28];
            s.read_exact(&mut rest)?;
            let _ = devid;
            match command {
                CMD_SUBMIT => {
                    let flags = u32::from_be_bytes(rest[0..4].try_into().unwrap());
                    let buf_len = u32::from_be_bytes(rest[4..8].try_into().unwrap());
                    let start_frame = u32::from_be_bytes(rest[8..12].try_into().unwrap());
                    let npk = u32::from_be_bytes(rest[12..16].try_into().unwrap());
                    let interval = u32::from_be_bytes(rest[16..20].try_into().unwrap());
                    let setup: [u8; 8] = rest[20..28].try_into().unwrap();
                    let _ = flags;
                    let mut data = vec![0u8; if dir == 0 { buf_len as usize } else { 0 }];
                    if dir == 0 && buf_len > 0 {
                        s.read_exact(&mut data)?;
                    }
                    let is_iso = npk != 0xFFFF_FFFF && npk > 0;
                    let mut isos = Vec::new();
                    if is_iso {
                        for _ in 0..npk {
                            let offset = rd_u32(&mut s)?;
                            let length = rd_u32(&mut s)?;
                            let _actual = rd_u32(&mut s)?;
                            let _status = rd_u32(&mut s)?;
                            isos.push(Iso { offset, length });
                        }
                    }
                    self.on_submit(&conn, seq, dir, ep, buf_len, start_frame, npk, interval, setup, data, isos)?;
                }
                CMD_UNLINK => {
                    let target = u32::from_be_bytes(rest[0..4].try_into().unwrap());
                    let mut st = conn.state.lock().unwrap();
                    let mut status = 0;
                    if let Some(pos) = st.pending_in.iter().position(|p| p.seq == target) {
                        st.pending_in.remove(pos);
                        status = ECONNRESET;
                    } else if st.delayed_seqs.contains(&target) {
                        st.cancelled.insert(target);
                        status = ECONNRESET;
                    }
                    drop(st);
                    let mut m = Vec::new();
                    put_u32(&mut m, RET_UNLINK);
                    put_u32(&mut m, seq);
                    put_u32(&mut m, 0);
                    put_u32(&mut m, 0);
                    put_u32(&mut m, 0);
                    put_u32(&mut m, status as u32);
                    m.extend_from_slice(&[0u8; 24]);
                    conn.send(&m)?;
                    self.log(|| format!("unlink seq={target} → {status}"));
                }
                other => {
                    self.log(|| format!("неизвестная URB-команда {other}"));
                    return Ok(());
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn on_submit(
        &self,
        conn: &Arc<Conn>,
        seq: u32,
        dir: u32,
        ep: u32,
        buf_len: u32,
        start_frame: u32,
        npk: u32,
        interval: u32,
        setup: [u8; 8],
        data: Vec<u8>,
        isos: Vec<Iso>,
    ) -> io::Result<()> {
        if ep == 0 {
            let st = Setup::parse(setup);
            let (status, out) = match self.control(conn, &st, &data) {
                Some(d) => (0, d),
                None => (EPIPE, Vec::new()),
            };
            let out = if st.is_in() { out[..out.len().min(st.length as usize)].to_vec() } else { Vec::new() };
            let actual = if st.is_in() { out.len() as u32 } else { data.len() as u32 };
            self.log(|| {
                format!(
                    "ctrl {:02X} {:02X} v={:04X} i={:04X} l={} → status={} data={}",
                    st.request_type, st.request, st.value, st.index, st.length, status, out.len()
                )
            });
            return conn.send(&ret_submit(seq, status, actual, 0, 0xFFFF_FFFF, 0, &out, &[]));
        }

        let addr = ep as u8 | if dir == 1 { 0x80 } else { 0 };
        let is_iso = npk != 0xFFFF_FFFF && npk > 0;

        if is_iso {
            // Каждый iso-пакет = 1 мс. Завершаем URB «по расписанию» (эмуляция реального времени).
            let now = Instant::now();
            let due = {
                let mut st = conn.state.lock().unwrap();
                let base = st.next_deadline.get(&addr).copied().filter(|t| *t > now).unwrap_or(now);
                let due = base + Duration::from_millis(npk as u64);
                st.next_deadline.insert(addr, due);
                st.delayed_seqs.insert(seq);
                due
            };
            self.log(|| format!("iso ep=0x{addr:02X} npk={npk} interval={interval} len={buf_len}"));
            let msg = if dir == 0 {
                self.handler.out_transfer(addr, true, &data);
                let descs: Vec<(u32, u32, u32)> = isos.iter().map(|i| (i.offset, i.length, i.length)).collect();
                ret_submit(seq, 0, buf_len, start_frame, npk, 0, &[], &descs)
            } else {
                let mut payload = Vec::new();
                let mut descs = Vec::new();
                for i in &isos {
                    let p = self.handler.iso_in(addr, i.length as usize);
                    descs.push((i.offset, i.length, p.len() as u32));
                    payload.extend_from_slice(&p);
                }
                ret_submit(seq, 0, payload.len() as u32, start_frame, npk, 0, &payload, &descs)
            };
            let _ = conn.sched.send(Delayed { due, seq, bytes: msg });
            return Ok(());
        }

        if dir == 0 {
            self.handler.out_transfer(addr, false, &data);
            return conn.send(&ret_submit(seq, 0, buf_len, 0, 0xFFFF_FFFF, 0, &[], &[]));
        }

        // interrupt/bulk IN: ответить сразу, если есть свежий отчёт, иначе ждать push_input
        let mut st = conn.state.lock().unwrap();
        if let Some(d) = st.latest.take() {
            drop(st);
            let n = d.len().min(buf_len as usize);
            conn.send(&ret_submit(seq, 0, n as u32, 0, 0xFFFF_FFFF, 0, &d[..n], &[]))
        } else {
            st.pending_in.push_back(PendingIn { seq, buf_len });
            Ok(())
        }
    }

    fn control(&self, conn: &Arc<Conn>, s: &Setup, data: &[u8]) -> Option<Vec<u8>> {
        if s.kind() == 0 {
            match (s.request_type, s.request) {
                (0x80, 0x06) => {
                    let ty = (s.value >> 8) as u8;
                    let idx = (s.value & 0xFF) as u8;
                    return match ty {
                        1 => Some(desc::DEVICE.to_vec()),
                        2 => Some(desc::CONFIG.to_vec()),
                        3 => match idx {
                            0 => Some(vec![4, 3, 0x09, 0x04]),
                            1 => Some(desc::string_descriptor(desc::STR_MANUFACTURER)),
                            2 => Some(desc::string_descriptor(desc::STR_PRODUCT)),
                            _ => None,
                        },
                        _ => None, // device_qualifier / other_speed → STALL
                    };
                }
                (0x81, 0x06) => {
                    let ty = (s.value >> 8) as u8;
                    return match ty {
                        0x22 if s.index == desc::IF_HID as u16 => Some(desc::HID_REPORT.to_vec()),
                        0x21 if s.index == desc::IF_HID as u16 => {
                            let p = desc::CONFIG.windows(2).position(|w| w == [0x09, 0x21])?;
                            Some(desc::CONFIG[p..p + 9].to_vec())
                        }
                        _ => None,
                    };
                }
                (0x00, 0x09) => {
                    conn.state.lock().unwrap().configured = s.value == 1;
                    return Some(Vec::new());
                }
                (0x80, 0x08) => return Some(vec![1]),
                (0x80, 0x00) => return Some(vec![0, 0]),
                (0x81, 0x00) | (0x82, 0x00) => return Some(vec![0, 0]),
                (0x01, 0x0B) => {
                    let i = (s.index & 0xFF) as u8;
                    let alt = (s.value & 0xFF) as u8;
                    if (i as usize) < 4 {
                        conn.state.lock().unwrap().alt[i as usize] = alt;
                    }
                    self.log(|| format!("SET_INTERFACE if={i} alt={alt}"));
                    self.handler.interface_changed(i, alt);
                    return Some(Vec::new());
                }
                (0x81, 0x0A) => {
                    let i = (s.index & 0xFF) as usize;
                    let alt = if i < 4 { conn.state.lock().unwrap().alt[i] } else { 0 };
                    return Some(vec![alt]);
                }
                (0x00, 0x01) | (0x00, 0x03) | (0x01, 0x01) | (0x01, 0x03) | (0x02, 0x01) | (0x02, 0x03) => {
                    return Some(Vec::new());
                }
                _ => {}
            }
        }
        self.handler.control(s, data)
    }
}

#[allow(clippy::too_many_arguments)]
fn ret_submit(
    seq: u32,
    status: i32,
    actual: u32,
    start_frame: u32,
    npk: u32,
    errors: u32,
    data: &[u8],
    isos: &[(u32, u32, u32)],
) -> Vec<u8> {
    let mut m = Vec::with_capacity(48 + data.len() + isos.len() * 16);
    put_u32(&mut m, RET_SUBMIT);
    put_u32(&mut m, seq);
    put_u32(&mut m, 0);
    put_u32(&mut m, 0);
    put_u32(&mut m, 0);
    put_u32(&mut m, status as u32);
    put_u32(&mut m, actual);
    put_u32(&mut m, start_frame);
    put_u32(&mut m, npk);
    put_u32(&mut m, errors);
    m.extend_from_slice(&[0u8; 8]);
    m.extend_from_slice(data);
    for (off, len, act) in isos {
        put_u32(&mut m, *off);
        put_u32(&mut m, *len);
        put_u32(&mut m, *act);
        put_u32(&mut m, 0);
    }
    m
}

/// Поток, завершающий iso-URB в нужный момент (имитация реального времени шины).
fn scheduler(conn: std::sync::Weak<Conn>, rx: mpsc::Receiver<Delayed>) {
    let mut heap: BinaryHeap<Reverse<Delayed>> = BinaryHeap::new();
    loop {
        let timeout = match heap.peek() {
            Some(Reverse(d)) => d.due.saturating_duration_since(Instant::now()),
            None => Duration::from_millis(500),
        };
        match rx.recv_timeout(timeout) {
            Ok(d) => heap.push(Reverse(d)),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        let now = Instant::now();
        while let Some(Reverse(top)) = heap.peek() {
            if top.due > now {
                break;
            }
            let Reverse(d) = heap.pop().unwrap();
            let Some(conn) = conn.upgrade() else { return };
            let skip = {
                let mut st = conn.state.lock().unwrap();
                st.delayed_seqs.remove(&d.seq);
                st.cancelled.remove(&d.seq)
            };
            if !skip && conn.send(&d.bytes).is_err() {
                return;
            }
        }
    }
}
