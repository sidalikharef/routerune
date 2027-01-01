use crate::{
    comparison_csv_ui::CsvImportUi,
    guided_capture_ui::GuidedUi,
    latency_journal_ui::{session_chart, JournalUi},
    observation_chart_ui::observation_chart,
    CARD, MINT, MUTED, PAPER, WARN,
};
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
    journal: JournalUi,
    guided: GuidedUi,
    csv_import: CsvImportUi,
    capture_applied: bool,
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
            if let Err(error) = ping_compare::stats(raw) {
                ui.label(RichText::new(error).small().color(WARN));
            }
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
    pub(crate) fn has_unsaved_work(&self) -> bool {
        let current = !self.journal.current_saved()
            && (self.disconnected
                || [&self.region, &self.before, &self.tunnel, &self.after]
                    .iter()
                    .any(|value| !value.trim().is_empty()));
        current
            || self.guided.has_unsaved_readings()
            || self.csv_import.has_pending_paste()
            || self.journal.has_pending_paste()
    }
    pub(crate) fn discard_session_work(&mut self) {
        self.region.clear();
        self.before.clear();
        self.tunnel.clear();
        self.after.clear();
        self.comparable = false;
        self.disconnected = false;
        self.capture_applied = false;
        self.journal.reset_current();
        self.journal.discard_pending_paste();
        self.guided.reset_draft();
        self.csv_import.discard_paste();
    }

    #[cfg(all(test, not(feature = "tray")))]
    pub(crate) fn fixture_draft(&mut self, label: &str) {
        self.region = label.to_owned();
        self.before = "71 72 73".into();
    }
    #[cfg(all(test, not(feature = "tray")))]
    pub(crate) fn fixture_draft_values(&self) -> (&str, &str) {
        (&self.region, &self.before)
    }
    fn apply_capture(&mut self, [before, tunnel, after]: [String; 3]) {
        self.before = before;
        self.tunnel = tunnel;
        self.after = after;
        // Capturing values never constitutes authorization or comparability.
        // The existing connection-problem flag remains conservative.
        self.comparable = false;
        self.journal.reset_current();
        self.guided.invalidate_replace();
        self.csv_import.invalidate_replace();
        self.capture_applied = true;
    }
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
            self.journal.changed();
            self.capture_applied = false;
        }

        let existing_draft = [&self.before, &self.tunnel, &self.after]
            .iter()
            .any(|r| !r.trim().is_empty());
        if let Some(rounds) = self.guided.render(ui, existing_draft) {
            self.apply_capture(rounds);
        }
        let existing_draft = [&self.before, &self.tunnel, &self.after]
            .iter()
            .any(|r| !r.trim().is_empty());
        if let Some(rounds) = self.csv_import.render(ui, existing_draft) {
            self.apply_capture(rounds);
        }
        if self.capture_applied {
            ui.label(RichText::new("Readings copied below. Review comparable conditions and any connection problem before saving.").small().color(MINT));
        }

        for (label, raw) in [
            ("1 · Direct before", &mut self.before),
            ("2 · Tunnel", &mut self.tunnel),
            ("3 · Direct after", &mut self.after),
        ] {
            if round(ui, label, raw) {
                self.comparable = false;
                self.journal.changed();
                self.guided.invalidate_replace();
                self.csv_import.invalidate_replace();
                self.capture_applied = false;
            }
        }
        let counts = [&self.before, &self.tunnel, &self.after]
            .map(|raw| ping_compare::stats(raw).map(|stats| stats.count));
        let individually_ready = counts.iter().all(Result::is_ok);
        let equal_counts = individually_ready && counts[0] == counts[1] && counts[1] == counts[2];
        let rounds_ready = !self.region.trim().is_empty() && equal_counts;
        if individually_ready && !equal_counts {
            ui.label(
                RichText::new("Use the same number of samples in every round before confirming.")
                    .small()
                    .color(WARN),
            );
        }
        ui.add_enabled_ui(rounds_ready, |ui| {
            if ui
                .checkbox(
                    &mut self.comparable,
                    "Same game, region, mode, interval and similar network conditions.",
                )
                .changed()
            {
                self.journal.changed();
            }
        });
        if ui
            .checkbox(
                &mut self.disconnected,
                "Tunnel caused a disconnect or connection problem.",
            )
            .changed()
        {
            self.journal.changed();
        }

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
                            ui.collapsing("Three-round chart", |ui| session_chart(ui, c));
                            observation_chart(
                                ui,
                                [&self.before, &self.tunnel, &self.after],
                                self.comparable,
                            );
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
                    self.journal.current(ui, c);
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

        ui.label(RichText::new("Raw observations stay in memory. Saving is optional and keeps validated aggregates only. This is not a route recommendation, packet-loss estimate or guaranteed performance gain.").small().color(MUTED));
        if ui.button("Clear current comparison").clicked() {
            self.region.clear();
            self.before.clear();
            self.tunnel.clear();
            self.after.clear();
            self.comparable = false;
            self.disconnected = false;
            self.journal.reset_current();
            self.guided.invalidate_replace();
            self.csv_import.invalidate_replace();
            self.capture_applied = false;
        }
        self.journal.history(ui);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn painted(ui: &mut PingUi) -> String {
        let context = egui::Context::default();
        let run = |context: &egui::Context, ui: &mut PingUi| {
            context.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(390.0, 1600.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |frame| ui.render(frame));
                },
            )
        };
        let _ = run(&context, ui);
        let frame = run(&context, ui);
        fn collect(shape: &egui::Shape, text: &mut String) {
            match shape {
                egui::Shape::Text(t) => {
                    text.push_str(t.galley.text());
                    text.push('\n');
                }
                egui::Shape::Vec(items) => {
                    for item in items {
                        collect(item, text);
                    }
                }
                _ => {}
            }
        }
        let mut text = String::new();
        for item in frame.shapes {
            collect(&item.shape, &mut text);
        }
        text
    }

    #[test]
    fn only_confirmed_complete_comparison_exposes_save_and_redacted_copy() {
        let mut ui = PingUi::default();
        assert!(!painted(&mut ui).contains("Save locally"));
        let samples = "70 70 70 70 70 70 70 70 70 70";
        ui.region = "Local free text, never retained".into();
        ui.before = samples.into();
        ui.tunnel = samples.into();
        ui.after = samples.into();
        let text = painted(&mut ui);
        assert!(!text.contains("Save locally"));
        assert!(!text.contains("Copy redacted report"));
        assert!(!text.contains("Current observation sequence"));
        ui.comparable = true;
        let text = painted(&mut ui);
        assert!(text.contains("Save locally"), "{text}");
        assert!(text.contains("Copy redacted report"), "{text}");
        assert!(text.contains("Current observation sequence"), "{text}");
        assert!(text.contains("Not specified"));
        ui.disconnected = true;
        let text = painted(&mut ui);
        assert!(text.contains("Connection problem"));
        assert!(!text.contains("Lower direct median"), "{text}");
    }
    #[test]
    fn unequal_counts_fail_before_consent_and_capture_never_inherits_old_confirmation() {
        let values = ["80"; 10].join(" ");
        let mut ui = PingUi {
            region: "local existing label".into(),
            before: values.clone(),
            tunnel: ["60"; 11].join(" "),
            after: values.clone(),
            comparable: true,
            disconnected: true,
            ..Default::default()
        };
        let frame = painted(&mut ui);
        assert!(frame.contains("Use the same number of samples in every round before confirming."));
        assert!(!frame.contains("Save locally"));
        ui.apply_capture([values.clone(), ["60"; 10].join(" "), values]);
        assert_eq!(ui.region, "local existing label");
        assert!(ui.disconnected);
        assert!(!ui.comparable);
        let frame = painted(&mut ui);
        assert!(frame.contains("Readings copied below."));
        assert!(!frame.contains("Save locally"));
        ui.comparable = true;
        let frame = painted(&mut ui);
        assert!(frame.contains("Save locally"));
        assert!(frame.contains("Connection problem"));
        assert!(!frame.contains("Lower direct median"));
    }
    #[test]
    fn dirty_work_only_tracks_actual_manual_entries_and_saved_summary() {
        let mut ui = PingUi::default();
        assert!(!ui.has_unsaved_work());
        ui.region = " ".into();
        assert!(!ui.has_unsaved_work());
        ui.before = "71 72".into();
        assert!(ui.has_unsaved_work());
        // The actual save transition is separately exercised by JournalUi;
        // a proven saved summary alone does not block quitting.
        ui.journal.fixture_mark_saved();
        assert!(!ui.has_unsaved_work());
        ui.journal.changed();
        assert!(ui.has_unsaved_work());
        ui.discard_session_work();
        assert!(!ui.has_unsaved_work());
        ui.disconnected = true;
        assert!(ui.has_unsaved_work());
        ui.discard_session_work();
        assert!(!ui.has_unsaved_work());
    }
}
