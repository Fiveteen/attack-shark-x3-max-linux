//! Right column: Collapsible accordion panels below DPI settings matching the original Windows driver.
//! Includes Polling Rate, Mouse Attribute, Power Management, Lift Of Distance,
//! Key Response Time, Ripple Control, Angle Snap, and Motion Sync.

use eframe::egui::{self, Color32, Stroke, Vec2};
use crate::gui::theme::*;
use crate::protocol::{
    constants::{LiftOffDistance, PollingRate},
    power::PowerConfig,
    sensor::SensorConfig,
};

pub struct PerfPanel {
    pub expanded_polling: bool,
    pub expanded_attribute: bool,
    pub expanded_power: bool,
    pub expanded_lod: bool,
    pub expanded_debounce: bool,
    pub expanded_ripple: bool,
    pub expanded_angle_snap: bool,
    pub expanded_motion_sync: bool,
}

impl Default for PerfPanel {
    fn default() -> Self {
        Self {
            expanded_polling: false,
            expanded_attribute: false,
            expanded_power: false,
            expanded_lod: false,
            expanded_debounce: false,
            expanded_ripple: false,
            expanded_angle_snap: false,
            expanded_motion_sync: false,
        }
    }
}

impl PerfPanel {
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        sensor: &mut SensorConfig,
        power: &mut PowerConfig,
        polling_rate: &mut PollingRate,
        pending_apply: &mut bool,
    ) {
        ui.spacing_mut().item_spacing = Vec2::new(0.0, 4.0);

        // 1. Polling Rate Settings
        collapsible_section_header(ui, "Polling Rate Settings", &mut self.expanded_polling);
        if self.expanded_polling {
            egui::Frame::none()
                .fill(COLOR_PANEL_BG)
                .inner_margin(8.0)
                .rounding(4.0)
                .stroke(Stroke::new(1.0_f32, COLOR_BORDER))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        for &rate in &[
                            PollingRate::Hz125,
                            PollingRate::Hz250,
                            PollingRate::Hz500,
                            PollingRate::Hz1000,
                        ] {
                            let is_selected = *polling_rate == rate;
                            let btn = ui.add_sized(
                                Vec2::new(56.0, 22.0),
                                egui::Button::new(
                                    egui::RichText::new(format!("{}Hz", rate as u16))
                                        .color(if is_selected { Color32::WHITE } else { COLOR_TEXT_SECONDARY })
                                        .size(11.0),
                                )
                                .fill(if is_selected { COLOR_ACCENT_RED } else { COLOR_CARD_BG }),
                            );
                            if btn.clicked() {
                                *polling_rate = rate;
                                *pending_apply = true;
                            }
                        }
                    });
                });
        }

        // 2. Mouse Attribute
        collapsible_section_header(ui, "Mouse Attribute", &mut self.expanded_attribute);
        if self.expanded_attribute {
            egui::Frame::none()
                .fill(COLOR_PANEL_BG)
                .inner_margin(8.0)
                .rounding(4.0)
                .stroke(Stroke::new(1.0_f32, COLOR_BORDER))
                .show(ui, |ui| {
                    ui.label(
                        egui::RichText::new("Attack Shark X3 Max (MS_5)")
                            .color(COLOR_TEXT_PRIMARY)
                            .size(11.5)
                            .strong(),
                    );
                    ui.label(
                        egui::RichText::new("PAW3950 Max Optical Sensor (42,000 DPI, 750 IPS, 50G)")
                            .color(COLOR_TEXT_SECONDARY)
                            .size(11.0),
                    );
                });
        }

        // 3. Power Management
        collapsible_section_header(ui, "Power Management", &mut self.expanded_power);
        if self.expanded_power {
            egui::Frame::none()
                .fill(COLOR_PANEL_BG)
                .inner_margin(8.0)
                .rounding(4.0)
                .stroke(Stroke::new(1.0_f32, COLOR_BORDER))
                .show(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);

                        // Sleep Time: 0.5 ..= 30.0 min (0.5 min step, wire raw 1..=60)
                        let mut sleep_min = power.sleep_minutes.clamp(0.5, 30.0);
                        ui.label(
                            egui::RichText::new(format!("Sleep Time: {:.1} min", sleep_min))
                                .color(COLOR_TEXT_PRIMARY)
                                .size(11.5),
                        );
                        let sleep_resp = ui.add(
                            egui::Slider::new(&mut sleep_min, 0.5..=30.0)
                                .step_by(0.5)
                                .fixed_decimals(1)
                                .suffix(" min"),
                        );
                        if sleep_resp.changed() {
                            power.sleep_minutes = (sleep_min * 2.0).round() / 2.0;
                        }
                        if slider_committed(&sleep_resp) {
                            *pending_apply = true;
                        }

                        ui.add_space(2.0);

                        // Deep Sleep Time: 1 ..= 60 min (1 min step)
                        let mut deep_sleep_min = power.deep_sleep_minutes.clamp(1, 60);
                        ui.label(
                            egui::RichText::new(format!("Deep Sleep Time: {} min", deep_sleep_min))
                                .color(COLOR_TEXT_PRIMARY)
                                .size(11.5),
                        );
                        let deep_resp = ui.add(
                            egui::Slider::new(&mut deep_sleep_min, 1..=60).suffix(" min"),
                        );
                        if deep_resp.changed() {
                            power.deep_sleep_minutes = deep_sleep_min;
                        }
                        if slider_committed(&deep_resp) {
                            *pending_apply = true;
                        }
                    });
                });
        }

        // 4. Lift Of Distance (0.7 mm, 1 mm, 2 mm for PAW3950 Max)
        collapsible_section_header(ui, "Lift Of Distance", &mut self.expanded_lod);
        if self.expanded_lod {
            egui::Frame::none()
                .fill(COLOR_PANEL_BG)
                .inner_margin(8.0)
                .rounding(4.0)
                .stroke(Stroke::new(1.0_f32, COLOR_BORDER))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if ui.radio(sensor.lod == LiftOffDistance::ZeroSevenMm, "0.7 mm").clicked() {
                            sensor.lod = LiftOffDistance::ZeroSevenMm;
                            *pending_apply = true;
                        }
                        if ui.radio(sensor.lod == LiftOffDistance::OneMm, "1 mm").clicked() {
                            sensor.lod = LiftOffDistance::OneMm;
                            *pending_apply = true;
                        }
                        if ui.radio(sensor.lod == LiftOffDistance::TwoMm, "2 mm").clicked() {
                            sensor.lod = LiftOffDistance::TwoMm;
                            *pending_apply = true;
                        }
                    });
                });
        }

        // 5. Key Response Time
        collapsible_section_header(ui, "Key Response Time", &mut self.expanded_debounce);
        if self.expanded_debounce {
            egui::Frame::none()
                .fill(COLOR_PANEL_BG)
                .inner_margin(8.0)
                .rounding(4.0)
                .stroke(Stroke::new(1.0_f32, COLOR_BORDER))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("Debounce:").size(11.5));
                        let mut val = power.key_debounce_ms.clamp(2, 50) as f64;
                        let resp = ui.add(
                            egui::Slider::new(&mut val, 2.0..=50.0)
                                .step_by(2.0)
                                .suffix(" ms"),
                        );
                        if resp.changed() {
                            power.key_debounce_ms = ((val / 2.0).round() as u8 * 2).clamp(2, 50);
                        }
                        if slider_committed(&resp) {
                            *pending_apply = true;
                        }
                    });
                });
        }

        // 6. Ripple Control
        collapsible_section_header(ui, "Ripple Control", &mut self.expanded_ripple);
        if self.expanded_ripple {
            egui::Frame::none()
                .fill(COLOR_PANEL_BG)
                .inner_margin(8.0)
                .rounding(4.0)
                .stroke(Stroke::new(1.0_f32, COLOR_BORDER))
                .show(ui, |ui| {
                    if ui.checkbox(&mut sensor.ripple_control, "Enable Ripple Control").changed() {
                        *pending_apply = true;
                    }
                });
        }

        // 7. Angle Snap
        collapsible_section_header(ui, "Angle Snap", &mut self.expanded_angle_snap);
        if self.expanded_angle_snap {
            egui::Frame::none()
                .fill(COLOR_PANEL_BG)
                .inner_margin(8.0)
                .rounding(4.0)
                .stroke(Stroke::new(1.0_f32, COLOR_BORDER))
                .show(ui, |ui| {
                    if ui.checkbox(&mut sensor.angle_snap, "Enable Angle Snap").changed() {
                        *pending_apply = true;
                    }
                });
        }

        // 8. Motion Sync
        collapsible_section_header(ui, "Motion Sync", &mut self.expanded_motion_sync);
        if self.expanded_motion_sync {
            egui::Frame::none()
                .fill(COLOR_PANEL_BG)
                .inner_margin(8.0)
                .rounding(4.0)
                .stroke(Stroke::new(1.0_f32, COLOR_BORDER))
                .show(ui, |ui| {
                    if ui.checkbox(&mut sensor.motion_sync, "Enable Motion Sync").changed() {
                        *pending_apply = true;
                    }
                });
        }
    }
}

/// Apply slider edits only after dragging ends (or immediately on non-drag edits such as
/// clicking the track, keyboard stepping, or typing a number), avoiding repeated 2.4G bursts.
fn slider_committed(resp: &egui::Response) -> bool {
    resp.drag_stopped() || (resp.changed() && !resp.dragged())
}
