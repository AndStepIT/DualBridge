//! Протокол DualSense поверх Bluetooth (чистая логика, без I/O).
//!
//! Раскладки основаны на `hid-playstation` (Linux) и открытых реверсах.
//! Всё, что помечено `VERIFY`, нужно подтвердить на реальном железе.

pub mod crc;
pub mod haptics;
pub mod input;
pub mod output;
pub mod trigger;

pub use output::{OutputState, BT_OUTPUT_0X31_LEN};

pub const VID_SONY: u16 = 0x054C;
pub const PID_DUALSENSE: u16 = 0x0CE6;
pub const PID_DUALSENSE_EDGE: u16 = 0x0DF2;

/// Feature-report, чтение которого переводит BT-пад в полный режим (0x31).
pub const FEATURE_CALIBRATION: u8 = 0x05;
/// Версия прошивки / железа.
pub const FEATURE_FIRMWARE_INFO: u8 = 0x20;
/// MAC / pairing info.
pub const FEATURE_PAIRING_INFO: u8 = 0x09;
