//! Дескрипторы, снятые с настоящего DualSense (`captures/usb`), VID 054C PID 0CE6.
//!
//! * `DEVICE`   — device descriptor (18 байт), full-speed.
//! * `CONFIG`   — полный configuration descriptor (227 байт): AudioControl (IF0),
//!   AudioStreaming OUT 4ch/16bit/48k (IF1, EP 0x01 iso), AudioStreaming IN 2ch (IF2, EP 0x82 iso), HID (IF3, EP 0x84/0x03).
//! * `HID_REPORT` — report descriptor (289 байт): реконструирован и сверен с `HidP_GetCaps` настоящего пада.

pub const DEVICE: &[u8] = include_bytes!("../assets/device.bin");
pub const CONFIG: &[u8] = include_bytes!("../assets/config.bin");
pub const HID_REPORT: &[u8] = include_bytes!("../assets/hid_report.bin");

pub const VID: u16 = 0x054C;
pub const PID: u16 = 0x0CE6;

pub const STR_MANUFACTURER: &str = "Sony Interactive Entertainment";
pub const STR_PRODUCT: &str = "DualSense Wireless Controller";

pub const EP_AUDIO_OUT: u8 = 0x01;
pub const EP_AUDIO_IN: u8 = 0x82;
pub const EP_HID_OUT: u8 = 0x03;
pub const EP_HID_IN: u8 = 0x84;

pub const IF_AUDIO_CONTROL: u8 = 0;
pub const IF_AUDIO_OUT: u8 = 1;
pub const IF_AUDIO_IN: u8 = 2;
pub const IF_HID: u8 = 3;

/// Строковый дескриптор (UTF-16LE).
pub fn string_descriptor(s: &str) -> Vec<u8> {
    let units: Vec<u16> = s.encode_utf16().collect();
    let mut v = Vec::with_capacity(2 + units.len() * 2);
    v.push((2 + units.len() * 2) as u8);
    v.push(3);
    for u in units {
        v.extend_from_slice(&u.to_le_bytes());
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_match_capture() {
        assert_eq!(DEVICE.len(), 18);
        assert_eq!(CONFIG.len(), 227);
        assert_eq!(HID_REPORT.len(), 289);
        // wTotalLength в заголовке конфигурации
        assert_eq!(u16::from_le_bytes([CONFIG[2], CONFIG[3]]) as usize, CONFIG.len());
        // wDescriptorLength HID-дескриптора (из снятого configuration descriptor)
        let hid = CONFIG.windows(2).position(|w| w == [0x09, 0x21]).unwrap();
        let wlen = u16::from_le_bytes([CONFIG[hid + 7], CONFIG[hid + 8]]) as usize;
        assert_eq!(wlen, HID_REPORT.len());
    }
}
