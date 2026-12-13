//! Report 0x04: Sensor settings and DPI stage table for Attack Shark X3 Max (MS_5 / PAW3950 Max).

use crate::protocol::checksum::apply_checksum;
use crate::protocol::constants::*;
use anyhow::{bail, Result};

/// Convert human DPI to MS_5 wire `(raw, dpi_double_flag)`:
/// - `50..=30000` (step 50): `raw = dpi / 50 - 1`, `double_flag = false`
/// - `30100..=42000` (step 100): `raw = dpi / 100 - 1`, `double_flag = true`
pub fn dpi_to_raw_ms5(dpi: u32) -> Result<(u16, bool)> {
    if !(DPI_MIN..=DPI_MAX).contains(&dpi) {
        bail!("DPI {} outside valid range {}..{}", dpi, DPI_MIN, DPI_MAX);
    }
    if dpi <= DPI_SPLIT {
        if dpi % DPI_STEP != 0 {
            bail!("DPI {} must be a multiple of {}", dpi, DPI_STEP);
        }
        Ok((((dpi / DPI_STEP) - 1) as u16, false))
    } else {
        if dpi % DPI_HIGH_STEP != 0 {
            bail!("DPI above {} ({}) must be a multiple of {}", DPI_SPLIT, dpi, DPI_HIGH_STEP);
        }
        Ok((((dpi / DPI_HIGH_STEP) - 1) as u16, true))
    }
}

/// Convert human DPI to wire raw value.
pub fn dpi_to_raw(dpi: u32) -> Result<u16> {
    dpi_to_raw_ms5(dpi).map(|(raw, _)| raw)
}

/// Convert MS_5 wire raw value and `dpi_double_flag` back to human DPI.
pub fn raw_to_dpi_ms5(raw: u16, is_double: bool) -> u32 {
    if is_double {
        ((raw as u32) + 1) * DPI_HIGH_STEP
    } else {
        ((raw as u32) + 1) * DPI_STEP
    }
}

/// Convert low-range wire raw value to human DPI: `dpi = (raw + 1) * 50`.
pub fn raw_to_dpi(raw: u16) -> u32 {
    raw_to_dpi_ms5(raw, false)
}

pub fn default_dpi_stages() -> Vec<u32> {
    vec![800, 1600, 2400, 3200, 5000, 26000, 32000, 42000]
}

pub fn default_stage_colors() -> Vec<[u8; 3]> {
    vec![
        [255, 0, 0],     // Red
        [0, 255, 0],     // Green
        [0, 0, 255],     // Blue
        [255, 255, 0],   // Yellow
        [0, 255, 255],   // Cyan
        [255, 0, 255],   // Magenta
        [255, 64, 0],    // Orange
        [255, 255, 255], // White
    ]
}

/// Sensor and DPI configuration payload
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SensorConfig {
    pub dpi_stages: Vec<u32>,
    pub active_stage: usize,
    pub lod: LiftOffDistance,
    pub ripple_control: bool,
    pub angle_snap: bool,
    pub motion_sync: bool,
    pub colors: Vec<[u8; 3]>,
    pub enabled_mask: Option<u8>,
}

impl Default for SensorConfig {
    fn default() -> Self {
        Self {
            dpi_stages: default_dpi_stages(),
            active_stage: 0, // 800 DPI default
            lod: LiftOffDistance::TwoMm,
            ripple_control: false,
            angle_snap: false,
            motion_sync: false,
            colors: default_stage_colors(),
            enabled_mask: Some(0x3F), // 6 active stages by default (bits 0..5)
        }
    }
}

impl SensorConfig {
    /// Ensure all 8 DPI slots, colors, enabled mask, and active stage are valid,
    /// preserving backwards compatibility with older 6-stage config files.
    pub fn normalize(&mut self) {
        let defaults = default_dpi_stages();
        for i in self.dpi_stages.len()..DPI_SLOTS {
            self.dpi_stages.push(defaults[i]);
        }
        self.dpi_stages.truncate(DPI_SLOTS);
        for d in &mut self.dpi_stages {
            *d = crate::dpi::clamp_dpi(*d);
        }

        let def_colors = default_stage_colors();
        for i in self.colors.len()..DPI_SLOTS {
            self.colors.push(def_colors[i]);
        }
        self.colors.truncate(DPI_SLOTS);

        let mask = self.enabled_mask.unwrap_or(0x3F);
        let mask = if mask == 0 { 0x01 } else { mask };
        self.enabled_mask = Some(mask);

        if self.active_stage >= DPI_SLOTS {
            self.active_stage = 0;
        }
        if (mask & (1 << self.active_stage)) == 0 {
            if let Some(first_enabled) = (0..DPI_SLOTS).find(|&i| (mask & (1 << i)) != 0) {
                self.active_stage = first_enabled;
            }
        }
    }

    pub fn is_stage_enabled(&self, index: usize) -> bool {
        if index >= DPI_SLOTS {
            return false;
        }
        let mask = self.enabled_mask.unwrap_or(0x3F);
        (mask & (1 << index)) != 0
    }

    pub fn set_stage_enabled(&mut self, index: usize, enabled: bool) {
        if index >= DPI_SLOTS {
            return;
        }
        let mut mask = self.enabled_mask.unwrap_or(0x3F);
        if enabled {
            mask |= 1 << index;
        } else {
            let next = mask & !(1 << index);
            // Keep at least one stage enabled
            if next == 0 {
                return;
            }
            mask = next;
            if self.active_stage == index {
                if let Some(first_enabled) = (0..DPI_SLOTS).find(|&i| (mask & (1 << i)) != 0) {
                    self.active_stage = first_enabled;
                }
            }
        }
        self.enabled_mask = Some(mask);
    }

    pub fn reset_dpi_defaults(&mut self) {
        self.dpi_stages = default_dpi_stages();
        self.colors = default_stage_colors();
        self.enabled_mask = Some(0x3F);
        self.active_stage = 0;
    }
}

/// Build 56-byte Report 0x04 packet using MS_5 (Attack Shark X3 Max) layout
pub fn build_sensor_report(config: &SensorConfig) -> Result<[u8; LEN_REPORT_SENSOR]> {
    let mut buf = [0u8; LEN_REPORT_SENSOR];
    buf[0] = REPORT_SENSOR;
    buf[1] = LEN_REPORT_SENSOR as u8;
    buf[2] = PROFILE_INDEX;

    // Byte 3: (lod << 4) | ripple_control  (lod: 0=1mm, 1=2mm, 2=0.7mm)
    buf[3] = ((config.lod as u8) << 4) | (if config.ripple_control { 1 } else { 0 });
    // Byte 4: (angle_snap << 4) | motion_sync
    buf[4] = (if config.angle_snap { 1 << 4 } else { 0 })
        | (if config.motion_sync { 1 } else { 0 });
    // Byte 5: Enabled DPI stage mask (bits 0..7)
    let mask = config.enabled_mask.unwrap_or_else(|| {
        let count = config.dpi_stages.len().min(DPI_SLOTS);
        if count >= DPI_SLOTS {
            0xFF
        } else {
            ((1 << count) - 1) as u8
        }
    });
    buf[5] = mask;

    // Byte 6: dpi_double_flag bitmask (bit i = 1 if stage i DPI > 30000)
    // Byte 7: 0x00
    let mut double_mask: u8 = 0;
    for (i, &dpi) in config.dpi_stages.iter().take(DPI_SLOTS).enumerate() {
        let (raw, is_double) = dpi_to_raw_ms5(dpi)?;
        if is_double {
            double_mask |= 1 << i;
        }
        buf[8 + i] = (raw & 0xFF) as u8;
        buf[16 + i] = ((raw >> 8) & 0xFF) as u8;
    }
    buf[6] = double_mask;
    buf[7] = 0x00;

    // Byte 24: Active stage (1-based on the wire)
    let stage_count = config.dpi_stages.len().clamp(1, DPI_SLOTS);
    buf[24] = ((config.active_stage % stage_count) + 1) as u8;

    // Bytes 25..49: 8 x RGB indicator colors
    for (i, rgb) in config.colors.iter().take(DPI_SLOTS).enumerate() {
        buf[25 + i * 3] = rgb[0];
        buf[26 + i * 3] = rgb[1];
        buf[27 + i * 3] = rgb[2];
    }

    // Byte 49: Constant 0x01 in all observed traffic
    buf[49] = 0x01;

    // Bytes 50..52: 16-bit BE checksum
    apply_checksum(&mut buf, CHECK_OFFSET_SENSOR);

    Ok(buf)
}
