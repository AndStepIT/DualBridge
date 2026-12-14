//! HD-haptics по Bluetooth: отчёт 0x32 и подготовка звука.
//!
//! Раскладка (подтверждена исходниками SAxense, egormanga/SAxense, MPL-2.0):
//! ```text
//! [0]   0x32
//! [1]   seq << 4 (tag = 0 в младшем ниббле; сам SAxense seq не увеличивает)
//! [2]   0x91  (пакет pid=0x11, sized)   [3] 0x07 (длина)
//! [4..11] {0xFE, 0, 0, 0, 0, 0xFF, counter}
//! [11]  0x92  (пакет pid=0x12, sized)   [12] 0x40 (длина = 64)
//! [13..77] 64 байта: 32 стереокадра int8 @ 3 кГц
//! ...нули до 138...
//! [138..142] CRC32 (seed 0xA2), little-endian
//! ```

use crate::crc::seal_output;

pub const BT_HAPTICS_0X32_LEN: usize = 142;
pub const HAPTIC_RATE: u32 = 3000;
pub const FRAMES_PER_PACKET: usize = 32;
/// Период пакета: 32 кадра / 3000 Гц ≈ 10.667 мс.
pub const PACKET_PERIOD_US: u64 = 10_667;

/// Базовое 47-байтное состояние (SetStateData) для init-пакета 0x32.
/// Взято из рабочего Windows-инструмента awalol/dualsense-bt-haptics (по логам DSX):
/// flag0=0xFD flag1=0xF7, громкости 0x7F, mic=0xFF, audio_control=0x09, power_save=0x0F,
/// audio_control2=0x0A, valid_flag2=0x07, lightbar_setup=2, brightness=1.
pub fn default_state(rgb: (u8, u8, u8)) -> [u8; 47] {
    let mut s = [0u8; 47];
    s[0] = 0xFD;
    s[1] = 0xF7;
    s[4] = 0x7F;
    s[5] = 0x7F;
    s[6] = 0xFF;
    s[7] = 0x09;
    s[9] = 0x0F;
    s[37] = 0x0A;
    s[38] = 0x07;
    s[41] = 0x02;
    s[42] = 0x01;
    s[44] = rgb.0;
    s[45] = rgb.1;
    s[46] = rgb.2;
    s
}

/// Init-пакет 0x32: один sized-пакет pid=0x10 с состоянием (то же, что в 0x31).
pub fn build_init_0x32(state: &[u8; 47]) -> [u8; BT_HAPTICS_0X32_LEN] {
    let mut r = [0u8; BT_HAPTICS_0X32_LEN];
    r[0] = 0x32;
    r[1] = 0x10;
    r[2] = 0x90; // pid 0x10 | sized
    r[3] = 0x3F; // длина по образцу (63)
    r[4..4 + 47].copy_from_slice(state);
    seal_output(&mut r);
    r
}

pub struct HapticsEncoder {
    seq: u8,
    pkt_counter: u8,
    /// SAxense держит seq=0 всегда и работает; по умолчанию тоже не увеличиваем.
    pub use_seq: bool,
}

impl Default for HapticsEncoder {
    fn default() -> Self {
        Self::new()
    }
}

impl HapticsEncoder {
    pub fn new() -> Self {
        Self { seq: 0, pkt_counter: 0, use_seq: true }
    }

    /// `stereo` — 32 кадра (L,R) int8 = 64 байта.
    pub fn build(&mut self, stereo: &[i8; 64]) -> [u8; BT_HAPTICS_0X32_LEN] {
        let mut r = [0u8; BT_HAPTICS_0X32_LEN];
        r[0] = 0x32;
        r[1] = if self.use_seq { (self.seq & 0x0F) << 4 } else { 0 };
        r[2] = 0x91;
        r[3] = 0x07;
        r[4] = 0xFE;
        // пакет 0x11: data = {0xFE, 0, 0, 0, 0, 0xFF, counter} (по SAxense)
        r[5] = 0x00;
        r[6] = 0x00;
        r[7] = 0x00;
        r[8] = 0x00;
        r[9] = 0xFF;
        r[10] = self.pkt_counter;
        r[11] = 0x92;
        r[12] = 0x40;
        for (i, s) in stereo.iter().enumerate() {
            r[13 + i] = *s as u8;
        }
        seal_output(&mut r);
        self.seq = (self.seq + 1) & 0x0F;
        self.pkt_counter = self.pkt_counter.wrapping_add(1);
        r
    }
}

/// Простейший генератор синуса для тестов: `freq` Гц, амплитуда 0..=127.
pub struct SineGen {
    phase: f32,
    freq: f32,
    amp: f32,
}

impl SineGen {
    pub fn new(freq: f32, amp: f32) -> Self {
        Self { phase: 0.0, freq, amp: amp.clamp(0.0, 127.0) }
    }

    pub fn next_packet(&mut self) -> [i8; 64] {
        let mut out = [0i8; 64];
        let step = 2.0 * std::f32::consts::PI * self.freq / HAPTIC_RATE as f32;
        for i in 0..FRAMES_PER_PACKET {
            let v = (self.phase.sin() * self.amp) as i8;
            out[i * 2] = v;
            out[i * 2 + 1] = v;
            self.phase += step;
            if self.phase > std::f32::consts::TAU {
                self.phase -= std::f32::consts::TAU;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crc::{crc32_with_seed, SEED_OUTPUT};

    #[test]
    fn packet_crc_and_seq() {
        let mut e = HapticsEncoder::new();
        e.use_seq = true;
        let mut g = SineGen::new(80.0, 100.0);
        let a = e.build(&g.next_packet());
        let b = e.build(&g.next_packet());
        assert_eq!(a[0], 0x32);
        assert_eq!(a[1] >> 4, 0);
        assert_eq!(b[1] >> 4, 1);
        let crc = crc32_with_seed(SEED_OUTPUT, &a[..138]);
        assert_eq!(&a[138..], &crc.to_le_bytes());
    }
}
