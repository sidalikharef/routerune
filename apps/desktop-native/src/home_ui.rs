// SPDX-License-Identifier: Apache-2.0
//! Compact public Connect surface. No provider profile, secret, dry-run,
//! or measurement import belongs here. A real first-party connection is
//! intentionally unavailable until provisioning and game routing exist.
use eframe::egui::{self, Color32, RichText};

const MUTED: Color32 = Color32::from_rgb(155, 171, 190);
const CARD: Color32 = Color32::from_rgb(17, 29, 46);
const BORDER: Color32 = Color32::from_rgb(37, 57, 74);

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub enum Game {
    #[default]
    Cs2,
    League,
}

impl Game {
    fn label(self) -> &'static str {
        match self {
            Self::Cs2 => "Counter-Strike 2",
            Self::League => "League of Legends",
        }
    }
}

pub fn render(ui: &mut egui::Ui, game: &mut Game) {
    ui.add_space(6.0);
    ui.label(
        RichText::new("Optimize your connection")
            .strong()
            .size(19.0),
    );
    ui.label(
        RichText::new("Free, lightweight game routing")
            .color(MUTED)
            .small(),
    );
    ui.add_space(4.0);
    ui.label(RichText::new("GAME").small().color(MUTED).strong());
    egui::ComboBox::from_id_salt("public-game-selector")
        .width(ui.available_width())
        .selected_text(game.label())
        .show_ui(ui, |ui| {
            ui.selectable_value(game, Game::Cs2, Game::Cs2.label());
            ui.selectable_value(game, Game::League, Game::League.label());
        });
    ui.add_space(4.0);
    egui::Frame::new()
        .fill(CARD)
        .stroke(egui::Stroke::new(1.0_f32, BORDER))
        .corner_radius(12)
        .inner_margin(12)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new("●").color(MUTED).size(13.0));
                ui.label(RichText::new("NOT CONNECTED").strong().size(12.0));
            });
            ui.add_space(4.0);
            ui.label(RichText::new("Direct preferred").size(17.0).strong());
            ui.label(
                RichText::new("No RouteRune relay is active.")
                    .small()
                    .color(MUTED),
            );
            ui.separator();
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("GAME PING").small().color(MUTED));
                    ui.label(RichText::new("— ms").size(22.0).strong());
                });
                ui.separator();
                ui.vertical(|ui| {
                    ui.label(RichText::new("ROUTE").small().color(MUTED));
                    ui.label(RichText::new("Default").size(17.0).strong());
                });
            });
        });
    ui.add_space(4.0);
    // Explicitly unavailable rather than taking users through an unrelated
    // full-device VPN, silently choosing a profile, or displaying fake ping.
    ui.add_enabled(
        false,
        egui::Button::new(RichText::new("Connect").size(16.0).strong())
            .min_size(egui::vec2(ui.available_width(), 40.0)),
    )
    .on_disabled_hover_text("First-party relay provisioning is not available yet.");
    ui.label(
        RichText::new("The first-party relay network is not available yet.")
            .small()
            .color(MUTED),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_surface_has_no_operator_fields() {
        let ctx = egui::Context::default();
        let mut game = Game::default();
        let result = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(360.0, 500.0),
                )),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| render(ui, &mut game));
            },
        );
        fn collect(shape: &egui::epaint::Shape, buf: &mut String) {
            match shape {
                egui::epaint::Shape::Text(t) => {
                    buf.push_str(&t.galley.job.text);
                    buf.push('\n');
                }
                egui::epaint::Shape::Vec(children) => {
                    for child in children {
                        collect(child, buf);
                    }
                }
                _ => {}
            }
        }
        let mut labels = String::new();
        for clipped in &result.shapes {
            collect(&clipped.shape, &mut labels);
        }
        for expected in [
            "Counter-Strike 2",
            "NOT CONNECTED",
            "— ms",
            "Connect",
            "not available yet",
        ] {
            assert!(labels.contains(expected), "Missing {expected}: {labels}");
        }
        for forbidden in [
            "WireGuard profiles",
            "private profile",
            "relay TSV",
            "measurement JSON",
            "dry run",
            "Proton",
        ] {
            assert!(
                !labels.contains(forbidden),
                "Unexpected {forbidden}: {labels}"
            );
        }
    }

    #[test]
    fn game_defaults_and_labels_are_stable() {
        assert_eq!(Game::default().label(), "Counter-Strike 2");
        assert_eq!(Game::League.label(), "League of Legends");
    }
}
