//! DPI settings and validation domain model for PAW3950 Max (MS_5).

pub use crate::protocol::constants::{
    DPI_HIGH_STEP, DPI_MAX, DPI_MIN, DPI_SLIDER_MAX, DPI_SPLIT, DPI_STEP,
};

/// Validate and clamp DPI to piecewise step boundaries:
/// - 50..=30000 in steps of 50
/// - 30100..=42000 in steps of 100
pub fn clamp_dpi(dpi: u32) -> u32 {
    let clamped = dpi.clamp(DPI_MIN, DPI_MAX);
    if clamped <= DPI_SPLIT {
        let rem = clamped % DPI_STEP;
        if rem >= DPI_STEP / 2 {
            (clamped + (DPI_STEP - rem)).min(DPI_SPLIT)
        } else {
            (clamped - rem).max(DPI_MIN)
        }
    } else if clamped < DPI_SPLIT + DPI_HIGH_STEP / 2 {
        DPI_SPLIT
    } else {
        let over = clamped - DPI_SPLIT;
        let rounded = ((over + DPI_HIGH_STEP / 2) / DPI_HIGH_STEP) * DPI_HIGH_STEP;
        (DPI_SPLIT + rounded).clamp(DPI_SPLIT + DPI_HIGH_STEP, DPI_MAX)
    }
}

/// Map DPI (50..=42000) to linear slider position (1..=720) matching AttackShark.exe.
pub fn dpi_to_slider(dpi: u32) -> u32 {
    let clamped = clamp_dpi(dpi);
    if clamped <= DPI_SPLIT {
        (clamped / DPI_STEP).clamp(1, 600)
    } else {
        (600 + (clamped - DPI_SPLIT) / DPI_HIGH_STEP).clamp(601, DPI_SLIDER_MAX)
    }
}

/// Map slider position (1..=720) to DPI (50..=42000) matching AttackShark.exe.
pub fn slider_to_dpi(pos: u32) -> u32 {
    let p = pos.clamp(1, DPI_SLIDER_MAX);
    if p <= 600 {
        p * DPI_STEP
    } else {
        DPI_SPLIT + (p - 600) * DPI_HIGH_STEP
    }
}
