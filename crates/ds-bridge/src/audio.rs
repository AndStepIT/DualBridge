//! Преобразование аудио 48 кГц 4ch s16le (USB DualSense) → haptics 3 кГц stereo int8 (BT).

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::Instant;

const DECIM: usize = 16; // 48000 / 3000

pub struct HapticsPipe {
    inner: Mutex<Inner>,
}

struct Inner {
    acc_l: i32,
    acc_r: i32,
    n: usize,
    /// чередующиеся L,R int8 @ 3 кГц
    queue: VecDeque<i8>,
    last_active: Instant,
    gain: f32,
    peak_l: f32,
    peak_r: f32,
}

impl HapticsPipe {
    pub fn new(gain: f32) -> Self {
        Self {
            inner: Mutex::new(Inner {
                acc_l: 0,
                acc_r: 0,
                n: 0,
                queue: VecDeque::with_capacity(4096),
                last_active: Instant::now() - std::time::Duration::from_secs(60),
                gain,
                peak_l: 0.0,
                peak_r: 0.0,
            }),
        }
    }

    pub fn set_gain(&self, g: f32) {
        self.inner.lock().unwrap().gain = g;
    }

    pub fn levels(&self) -> (f32, f32) {
        let mut g = self.inner.lock().unwrap();
        let res = (g.peak_l, g.peak_r);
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
                let gain = g.gain;
                let l8 = (((g.acc_l / DECIM as i32) >> 8) as f32 * gain).clamp(-128.0, 127.0) as i8;
                let r8 = (((g.acc_r / DECIM as i32) >> 8) as f32 * gain).clamp(-128.0, 127.0) as i8;
                if l8 != 0 || r8 != 0 {
                    active = true;
                }
                g.peak_l = g.peak_l.max((l8 as f32).abs() / 127.0);
                g.peak_r = g.peak_r.max((r8 as f32).abs() / 127.0);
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
        // ограничиваем задержку: не более ~6 пакетов (192 кадра) в очереди
        let max = 64 * 6;
        while g.queue.len() > max {
            g.queue.pop_front();
        }
    }

    /// Забирает один пакет (32 стереокадра = 64 байта); `None`, если данных нет и была тишина.
    pub fn pop_packet(&self) -> Option<[i8; 64]> {
        let mut g = self.inner.lock().unwrap();
        let recently_active = g.last_active.elapsed().as_millis() < 300;
        if g.queue.len() >= 64 {
            let mut p = [0i8; 64];
            for s in p.iter_mut() {
                *s = g.queue.pop_front().unwrap();
            }
            return Some(p);
        }
        if recently_active {
            // нехватка данных при активном потоке — отдаём тишину, чтобы не терять тайминг
            return Some([0i8; 64]);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
