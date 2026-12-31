use crate::{CARD, MINT, MUTED, PAPER, WARN};
use eframe::egui::{self, RichText};
use routerune_desktop_native::ping_compare::{self, Stats, Verdict};

#[derive(Default)]
pub struct PingUi {
    region: String,
    before: String,
    tunnel: String,
    after: String,
    comparable: bool,
    disconnected: bool,
}

fn round(ui: &mut egui::Ui, label: &str, raw: &mut String) -> bool {
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(label).strong().color(PAPER));
        if let Ok(stats) = ping_compare::stats(raw) {
            ui.label(
                RichText::new(format!(
                    "{} samples · median {:.1} ms",
                    stats.count, stats.median_ms
                ))
                .color(MINT)
                .small(),
            );
        } else if !raw.trim().is_empty() {
            ui.label(
                RichText::new("10–60 valid readings needed")
                    .small()
                    .color(WARN),
            );
        }
    });
    ui.add(
        egui::TextEdit::multiline(raw)
            .desired_rows(2)
            .desired_width(ui.available_width())
            .char_limit(2048)
            .hint_text("Measured ms, separated by spaces"),
    )
    .changed()
}

fn metric(ui: &mut egui::Ui, title: &str, value: Stats) {
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(title).strong());
        ui.label(RichText::new(format!("{:.1} ms median", value.median_ms)).color(PAPER));
        ui.label(
            RichText::new(format!("p95 {} ms", value.p95_ms))
                .small()
                .color(MUTED),
        );
    });
}

impl PingUi {
    pub fn render(&mut self, ui: &mut egui::Ui) {
        ui.label(
            RichText::new("Compare actual in-game samples")
                .strong()
                .size(16.0),
        );
        ui.label(RichText::new("Direct → tunnel → direct. Manual entry only; no game traffic is generated or inspected.").small().color(MUTED));
        ui.collapsing("How to measure safely", |ui| {
            ui.hyperlink_to("Riot connectivity guidance (VPNs may cause issues)", "https://support.riotgames.com/en-us/league-of-legends/connectivity/basic-connections-troubleshooting-guide");
            ui.label("For LoL, use a supported Windows/macOS client. Ctrl+F shows ping. Riot recommends avoiding VPNs. If you independently choose an authorized comparison, use non-ranked custom sessions and never switch routes during a match.");
            ui.label("Record 10–60 readings at the same interval (e.g. every 5s). Keep the same game, region, mode and count. Real server instances may differ.");
        });
        ui.label(RichText::new("GAME & REGION").small().strong().color(MUTED));
        if ui
            .add(
                egui::TextEdit::singleline(&mut self.region)
                    .hint_text("e.g. LoL EUW")
                    .desired_width(ui.available_width())
                    .char_limit(64),
            )
            .changed()
        {
            self.comparable = false;
        }

        for (label, raw) in [
            ("1 · Direct before", &mut self.before),
            ("2 · Tunnel", &mut self.tunnel),
            ("3 · Direct after", &mut self.after),
        ] {
            if round(ui, label, raw) {
                self.comparable = false;
            }
        }
        let rounds_ready = !self.region.trim().is_empty()
            && [&self.before, &self.tunnel, &self.after]
                .iter()
                .all(|raw| ping_compare::stats(raw).is_ok());
        ui.add_enabled_ui(rounds_ready, |ui| {
            ui.checkbox(
                &mut self.comparable,
                "Same game, region, mode, interval and similar network conditions.",
            );
        });
        ui.checkbox(
            &mut self.disconnected,
            "Tunnel caused a disconnect or connection problem.",
        );

        if self.disconnected {
            ui.label(
                RichText::new("Stop tunnel testing and keep direct if the connection fails.")
                    .strong()
                    .color(WARN),
            );
        }

        if rounds_ready {
            match ping_compare::compare(
                &self.before,
                &self.tunnel,
                &self.after,
                self.comparable,
                self.disconnected,
            ) {
                Ok(c) => {
                    egui::Frame::new()
                        .fill(CARD)
                        .inner_margin(12)
                        .corner_radius(10)
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            let (title, color, message) = match c.verdict {
                                Verdict::LowerInThisSample => (
                                    "Lower in this sample",
                                    MINT,
                                    "Repeat before drawing conclusions.",
                                ),
                                Verdict::NoClearGain => {
                                    ("No clear improvement", MUTED, "Keep direct.")
                                }
                                Verdict::UnstableBaseline => (
                                    "Direct baseline changed",
                                    WARN,
                                    "Repeat the comparison before interpreting the difference.",
                                ),
                                Verdict::ConnectionProblem => {
                                    ("Connection problem", WARN, "Stop testing and keep direct.")
                                }
                            };
                            ui.label(RichText::new(title).strong().size(16.0).color(color));
                            ui.label(RichText::new(message).small().color(MUTED));
                            ui.separator();
                            metric(ui, "Direct before", c.direct_before);
                            metric(ui, "Tunnel", c.tunnel);
                            metric(ui, "Direct after", c.direct_after);
                            // Do not advertise an apparent gain when the underlying
                            // comparison is unstable or a disconnect was reported.
                            if matches!(
                                c.verdict,
                                Verdict::LowerInThisSample | Verdict::NoClearGain
                            ) {
                                ui.label(
                                    RichText::new(format!(
                                        "Lower direct median − tunnel median: {:+.1} ms",
                                        c.conservative_gain_ms
                                    ))
                                    .small()
                                    .color(MUTED),
                                );
                            }
                        });
                }
                Err(e) => {
                    ui.label(RichText::new(e).small().color(WARN));
                }
            }
        } else {
            ui.label(
                RichText::new(
                    "Complete the game/region and all three measurement rounds to compare.",
                )
                .small()
                .color(MUTED),
            );
        }

        ui.label(RichText::new("Observations stay in memory. This is not a route recommendation, packet-loss estimate or guaranteed performance gain.").small().color(MUTED));
        if ui.button("Clear comparison").clicked() {
            *self = Self::default();
        }
    }
}
