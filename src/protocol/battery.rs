//! Battery and wireless sleep status decoding (Input Report `0x03`).
//!
//! Verified against both USBPcap captures and the official `X3.exe` / `hiddriver_1.dll`:
//! `03 10 40 <awake_flag> <level>`
//! - `buf[0] = 0x03`: status input report ID
//! - `buf[1] = 0x10`, `buf[2] = 0x40`: battery/sleep status opcode (`0x4010` LE;
//!   `0x50` is a config ACK and `0xFF` is a NACK/error)
//! - `buf[3]`: `0x00` when the mouse is asleep, non-zero (`0x01`) when awake
//! - `buf[4]`: discrete charge level `1..=10`, representing `10%..=100%` in 10% steps
//!
//! Attack Shark X3 Max (PAW3950 Max / MS_5) emits `03 4E 40 <awake_flag> <percentage>`
//! where `buf[4]` is a direct percentage `1..=100` (1% granularity).

use crate::protocol::constants::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BatteryStatus {
    /// Discrete charge level (`1..=10`).
    pub level: u8,
    /// Battery percentage (`1..=100`).
    pub percentage: u8,
    /// True when the wireless mouse reports sleep state (`buf[3] == 0x00`).
    pub is_sleeping: bool,
}

impl BatteryStatus {
    /// Parse a 5-byte status input report (`03 10 40 <awake> <level>` on X3,
    /// or `03 <kind> 40 <awake> <pct>` such as `03 4E 40 ...` on X3 Max).
    ///
    /// Ignores non-battery status frames such as configuration ACKs (`03 10 50 00 <id>`)
    /// and out-of-range values (`0` or `> 100`), matching the official Windows driver.
    pub fn parse(buf: &[u8]) -> Option<Self> {
        if buf.len() < 5 {
            return None;
        }
        if buf[0] != STATUS_REPORT_ID || buf[2] != STATUS_SUBKIND_BATTERY {
            return None;
        }

        let raw = buf[4];
        let (level, percentage) = if buf[1] == STATUS_KIND_BATTERY {
            if !(1..=10).contains(&raw) {
                return None;
            }
            (raw, raw * 10)
        } else {
            if !(1..=100).contains(&raw) {
                return None;
            }
            (((raw + 9) / 10).clamp(1, 10), raw)
        };

        Some(Self {
            level,
            percentage,
            is_sleeping: buf[3] == 0x00,
        })
    }
}
