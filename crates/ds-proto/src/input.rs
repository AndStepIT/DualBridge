//! Разбор входного BT-отчёта 0x31 (минимально).

#[derive(Debug, Clone, Copy, Default)]
pub struct InputState {
    pub lx: u8,
    pub ly: u8,
    pub rx: u8,
    pub ry: u8,
    pub l2: u8,
    pub r2: u8,
    pub buttons: [u8; 4],
}

/// `report` — полный отчёт, включая байт Report ID (0x31).
pub fn parse_0x31(report: &[u8]) -> Option<InputState> {
    if report.len() < 2 + 11 || report[0] != 0x31 {
        return None;
    }
    let c = &report[2..]; // common начинается со 2-го байта
    Some(InputState {
        lx: c[0],
        ly: c[1],
        rx: c[2],
        ry: c[3],
        l2: c[4],
        r2: c[5],
        buttons: [c[7], c[8], c[9], c[10]],
    })
}
