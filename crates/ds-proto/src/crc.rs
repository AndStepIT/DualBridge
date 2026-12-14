//! CRC32 для BT-отчётов DualSense.
//!
//! IEEE CRC32; перед данными подмешивается один «заголовочный» байт HID-транзакции:
//! `0xA2` для output (host → device), `0xA1` для input, `0xA3` для feature (get).
//! CRC хранится little-endian в последних 4 байтах отчёта.

pub const SEED_OUTPUT: u8 = 0xA2;
pub const SEED_INPUT: u8 = 0xA1;
pub const SEED_FEATURE: u8 = 0xA3;

pub fn crc32_with_seed(seed: u8, data: &[u8]) -> u32 {
    let mut h = crc32fast::Hasher::new();
    h.update(&[seed]);
    h.update(data);
    h.finalize()
}

/// Записывает CRC в последние 4 байта `report` (CRC считается по остальным байтам).
pub fn seal_output(report: &mut [u8]) {
    let n = report.len();
    assert!(n > 4);
    let crc = crc32_with_seed(SEED_OUTPUT, &report[..n - 4]);
    report[n - 4..].copy_from_slice(&crc.to_le_bytes());
}

/// Проверяет CRC входного BT-отчёта.
pub fn check_input(report: &[u8]) -> bool {
    let n = report.len();
    if n <= 4 {
        return false;
    }
    let expect = crc32_with_seed(SEED_INPUT, &report[..n - 4]);
    report[n - 4..] == expect.to_le_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_output() {
        let mut r = vec![0x31, 0x10, 0x10, 1, 2, 3, 0, 0, 0, 0];
        seal_output(&mut r);
        let n = r.len();
        let crc = crc32_with_seed(SEED_OUTPUT, &r[..n - 4]);
        assert_eq!(&r[n - 4..], &crc.to_le_bytes());
    }

    #[test]
    fn known_crc32() {
        // CRC32("123456789") == 0xCBF43926 (без seed — проверяем реализацию)
        assert_eq!(crc32fast::hash(b"123456789"), 0xCBF4_3926);
    }
}
