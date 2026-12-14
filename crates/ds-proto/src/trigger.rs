//! Эффекты адаптивных курков (11 байт на курок).
//!
//! Режимы по pydualsense / community: 0x00 off, 0x01 rigid, 0x02 pulse, 0x26 pulse-AB и т.д.
//! `VERIFY`: параметры подбираются эмпирически.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TriggerEffect {
    Off,
    /// Жёсткое сопротивление от `start` (0..=9 зона) с силой `force` (0..=255).
    Rigid { start: u8, force: u8 },
    /// Пульсация (щелчки): позиция, сила, частота.
    Pulse { start: u8, force: u8, freq: u8 },
    /// Сырой 11-байтный блок.
    Raw([u8; 11]),
}

impl TriggerEffect {
    pub fn encode(self) -> [u8; 11] {
        let mut b = [0u8; 11];
        match self {
            TriggerEffect::Off => {}
            TriggerEffect::Rigid { start, force } => {
                b[0] = 0x01;
                b[1] = start;
                b[2] = force;
            }
            TriggerEffect::Pulse { start, force, freq } => {
                b[0] = 0x02;
                b[1] = start;
                b[2] = force;
                b[3] = freq;
            }
            TriggerEffect::Raw(r) => return r,
        }
        b
    }
}
