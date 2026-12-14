//! Выходной BT-отчёт 0x31 (78 байт).
//!
//! `[0]=0x31 [1]=seq<<4 [2]=0x10 (tag) [3..50]=common(47) [50..74]=reserved [74..78]=CRC32`

use crate::crc::seal_output;
use crate::trigger::TriggerEffect;

pub const BT_OUTPUT_0X31_LEN: usize = 78;
pub const USB_OUTPUT_0X02_LEN: usize = 48;
const COMMON_OFF: usize = 3;

// valid_flag0
const F0_COMPAT_VIBRATION: u8 = 1 << 0;
const F0_HAPTICS_SELECT: u8 = 1 << 1;
const F0_RIGHT_TRIGGER: u8 = 1 << 2;
const F0_LEFT_TRIGGER: u8 = 1 << 3;
const F0_HEADPHONE_VOL: u8 = 1 << 4;
const F0_SPEAKER_VOL: u8 = 1 << 5;
const F0_MIC_VOL: u8 = 1 << 6;
const F0_AUDIO_CONTROL: u8 = 1 << 7;
// valid_flag1
const F1_LIGHTBAR: u8 = 1 << 2;
const F1_PLAYER_LEDS: u8 = 1 << 4;
const F1_POWER_SAVE: u8 = 1 << 1;
// valid_flag2
const F2_LIGHTBAR_SETUP: u8 = 1 << 1;
const F2_COMPAT_VIBRATION2: u8 = 1 << 2;

/// Желаемое состояние выходов пада.
#[derive(Debug, Clone)]
pub struct OutputState {
    pub rumble_left: u8,
    pub rumble_right: u8,
    pub lightbar: Option<(u8, u8, u8)>,
    pub player_leds: Option<u8>,
    pub left_trigger: Option<TriggerEffect>,
    pub right_trigger: Option<TriggerEffect>,
    /// Включить режим HD-haptics (фильтр, отключение reduce-motor-power),
    /// необходим перед потоком 0x32.
    pub haptics_mode: bool,
    pub speaker_volume: Option<u8>,
    pub headphone_volume: Option<u8>,
}

impl Default for OutputState {
    fn default() -> Self {
        Self {
            rumble_left: 0,
            rumble_right: 0,
            lightbar: None,
            player_leds: None,
            left_trigger: None,
            right_trigger: None,
            haptics_mode: false,
            speaker_volume: None,
            headphone_volume: None,
        }
    }
}

impl OutputState {
    /// Заполняет 47-байтный блок common (одинаковый для USB 0x02 и BT 0x31).
    pub fn fill_common(&self, c: &mut [u8]) {
        let mut f0 = 0u8;
        let mut f1 = 0u8;
        let mut f2 = 0u8;

        if self.haptics_mode {
            f0 |= F0_HAPTICS_SELECT | F0_COMPAT_VIBRATION;
            f2 |= F2_COMPAT_VIBRATION2;
            c[36] = 0;
        } else {
            f0 |= F0_COMPAT_VIBRATION;
            f2 |= F2_COMPAT_VIBRATION2;
        }
        c[2] = self.rumble_right;
        c[3] = self.rumble_left;

        if let Some(v) = self.headphone_volume {
            f0 |= F0_HEADPHONE_VOL;
            c[4] = v;
        }
        if let Some(v) = self.speaker_volume {
            f0 |= F0_SPEAKER_VOL;
            c[5] = v;
        }
        let _ = (F0_MIC_VOL, F0_AUDIO_CONTROL, F1_POWER_SAVE);

        if let Some(t) = self.right_trigger {
            f0 |= F0_RIGHT_TRIGGER;
            c[10..21].copy_from_slice(&t.encode());
        }
        if let Some(t) = self.left_trigger {
            f0 |= F0_LEFT_TRIGGER;
            c[21..32].copy_from_slice(&t.encode());
        }
        if let Some((rr, g, b)) = self.lightbar {
            f1 |= F1_LIGHTBAR;
            f2 |= F2_LIGHTBAR_SETUP;
            c[41] = 0x02;
            c[44] = rr;
            c[45] = g;
            c[46] = b;
        }
        if let Some(p) = self.player_leds {
            f1 |= F1_PLAYER_LEDS;
            c[43] = p;
        }
        c[0] = f0;
        c[1] = f1;
        c[38] = f2;
    }

    /// Собирает 48-байтный USB-отчёт 0x02.
    pub fn build_0x02(&self) -> [u8; USB_OUTPUT_0X02_LEN] {
        let mut r = [0u8; USB_OUTPUT_0X02_LEN];
        r[0] = 0x02;
        self.fill_common(&mut r[1..48]);
        r
    }

    /// Собирает 78-байтный отчёт 0x31 с CRC.
    pub fn build_0x31(&self, seq: u8) -> [u8; BT_OUTPUT_0X31_LEN] {
        let mut r = [0u8; BT_OUTPUT_0X31_LEN];
        r[0] = 0x31;
        r[1] = (seq & 0x0F) << 4;
        r[2] = 0x10;
        self.fill_common(&mut r[COMMON_OFF..COMMON_OFF + 47]);
        seal_output(&mut r);
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crc::{crc32_with_seed, SEED_OUTPUT};

    #[test]
    fn report_shape_and_crc() {
        let st = OutputState {
            lightbar: Some((10, 20, 30)),
            ..Default::default()
        };
        let r = st.build_0x31(3);
        assert_eq!(r.len(), 78);
        assert_eq!(r[0], 0x31);
        assert_eq!(r[1], 0x30);
        assert_eq!(r[2], 0x10);
        assert_eq!(&r[3 + 44..3 + 47], &[10, 20, 30]);
        let crc = crc32_with_seed(SEED_OUTPUT, &r[..74]);
        assert_eq!(&r[74..], &crc.to_le_bytes());
    }
}
