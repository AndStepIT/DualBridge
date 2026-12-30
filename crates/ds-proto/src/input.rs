//! Разбор входного отчёта DualSense (BT 0x31 и USB 0x01).

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TouchPoint {
    pub active: bool,
    pub id: u8,
    pub x: u16,
    pub y: u16,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum BatteryState {
    #[default]
    Discharging,
    Charging,
    Complete,
    AbnormalVoltage,
    AbnormalTemperature,
    ChargingError,
    Unknown(u8),
}

#[derive(Debug, Clone, Copy, Default)]
pub struct InputState {
    pub lx: u8,
    pub ly: u8,
    pub rx: u8,
    pub ry: u8,
    pub l2: u8,
    pub r2: u8,
    pub buttons: [u8; 4],
    pub gyro: [i16; 3],
    pub accel: [i16; 3],
    pub touch: [TouchPoint; 2],
    pub battery_percent: u8,
    pub battery_charging: bool,
    pub battery_state: BatteryState,
    pub usb_power: bool,
}

impl InputState {
    pub fn dpad(&self) -> u8 {
        self.buttons[0] & 0x0F
    }
    pub fn square(&self) -> bool {
        self.buttons[0] & (1 << 4) != 0
    }
    pub fn cross(&self) -> bool {
        self.buttons[0] & (1 << 5) != 0
    }
    pub fn circle(&self) -> bool {
        self.buttons[0] & (1 << 6) != 0
    }
    pub fn triangle(&self) -> bool {
        self.buttons[0] & (1 << 7) != 0
    }
    pub fn l1(&self) -> bool {
        self.buttons[1] & (1 << 0) != 0
    }
    pub fn r1(&self) -> bool {
        self.buttons[1] & (1 << 1) != 0
    }
    pub fn create(&self) -> bool {
        self.buttons[1] & (1 << 4) != 0
    }
    pub fn options(&self) -> bool {
        self.buttons[1] & (1 << 5) != 0
    }
    pub fn l3(&self) -> bool {
        self.buttons[1] & (1 << 6) != 0
    }
    pub fn r3(&self) -> bool {
        self.buttons[1] & (1 << 7) != 0
    }
    pub fn ps(&self) -> bool {
        self.buttons[2] & (1 << 0) != 0
    }
    pub fn touchpad(&self) -> bool {
        self.buttons[2] & (1 << 1) != 0
    }
    pub fn mute(&self) -> bool {
        self.buttons[2] & (1 << 2) != 0
    }
}

fn parse_touch(b: &[u8]) -> TouchPoint {
    let active = (b[0] & 0x80) == 0;
    let id = b[0] & 0x7F;
    let x = (b[1] as u16) | (((b[2] & 0x0F) as u16) << 8);
    let y = ((b[2] >> 4) as u16) | ((b[3] as u16) << 4);
    TouchPoint { active, id, x, y }
}

/// Разбор 63-байтного общего входного блока (со смещения 2 для BT 0x31, или 1 для USB 0x01).
pub fn parse_common(c: &[u8]) -> Option<InputState> {
    if c.len() < 11 {
        return None;
    }
    let mut st = InputState {
        lx: c[0],
        ly: c[1],
        rx: c[2],
        ry: c[3],
        l2: c[4],
        r2: c[5],
        buttons: [c[7], c[8], c[9], c[10]],
        ..Default::default()
    };
    if c.len() >= 27 {
        st.gyro = [
            i16::from_le_bytes([c[15], c[16]]),
            i16::from_le_bytes([c[17], c[18]]),
            i16::from_le_bytes([c[19], c[20]]),
        ];
        st.accel = [
            i16::from_le_bytes([c[21], c[22]]),
            i16::from_le_bytes([c[23], c[24]]),
            i16::from_le_bytes([c[25], c[26]]),
        ];
    }
    if c.len() >= 40 {
        st.touch = [parse_touch(&c[32..36]), parse_touch(&c[36..40])];
    }
    if c.len() >= 53 {
        let bat = c[52];
        let raw_lvl = bat & 0x0F;
        let state = (bat >> 4) & 0x0F;
        st.battery_state = match state {
            0x00 => BatteryState::Discharging,
            0x01 => BatteryState::Charging,
            0x02 => BatteryState::Complete,
            0x0A => BatteryState::AbnormalVoltage,
            0x0B => BatteryState::AbnormalTemperature,
            0x0F => BatteryState::ChargingError,
            other => BatteryState::Unknown(other),
        };
        st.battery_charging = st.battery_state == BatteryState::Charging;
        st.battery_percent = if raw_lvl >= 10 || st.battery_state == BatteryState::Complete {
            100
        } else {
            (raw_lvl * 10 + 5).min(100)
        };
    }
    if c.len() >= 54 {
        // Биты 3..=5: PluggedUsbData, PluggedUsbPower, UsbPowerOnBT
        st.usb_power = (c[53] & 0b0011_1000) != 0;
    }
    Some(st)
}

/// `report` — полный BT-отчёт, включая байт Report ID (0x31).
pub fn parse_0x31(report: &[u8]) -> Option<InputState> {
    if report.len() < 2 + 11 || report[0] != 0x31 {
        return None;
    }
    parse_common(&report[2..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn battery_and_charging_states() {
        let mut r = [0u8; 78];
        r[0] = 0x31;

        // Discharging, level 3 -> 35%
        r[2 + 52] = 0x03;
        let st = parse_0x31(&r).unwrap();
        assert_eq!(st.battery_percent, 35);
        assert!(!st.battery_charging);
        assert_eq!(st.battery_state, BatteryState::Discharging);
        assert!(!st.usb_power);

        // Charging, level 0 -> 5%, charging = true, PluggedUsbData
        r[2 + 52] = 0x10;
        r[2 + 53] = 0x08;
        let st = parse_0x31(&r).unwrap();
        assert_eq!(st.battery_percent, 5);
        assert!(st.battery_charging);
        assert_eq!(st.battery_state, BatteryState::Charging);
        assert!(st.usb_power);

        // Complete -> 100%, charging = false
        r[2 + 52] = 0x20;
        let st = parse_0x31(&r).unwrap();
        assert_eq!(st.battery_percent, 100);
        assert!(!st.battery_charging);
        assert_eq!(st.battery_state, BatteryState::Complete);

        // Charging error
        r[2 + 52] = 0xB0;
        let st = parse_0x31(&r).unwrap();
        assert!(!st.battery_charging);
        assert_eq!(st.battery_state, BatteryState::AbnormalTemperature);
    }
}
