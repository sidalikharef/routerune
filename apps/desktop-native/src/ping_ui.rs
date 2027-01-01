use crate::{
    comparison_csv_ui::CsvImportUi,
    guided_capture_ui::GuidedUi,
    latency_journal_ui::{session_chart, JournalUi},
    observation_chart_ui::observation_chart,
    CARD, MINT, MUTED, PAPER, WARN,
};
use eframe::egui::{self, RichText};
use routerune_desktop_native::{
    latency_journal::{GameTag, RegionTag, Session},
    ping_compare::{self, RoundIssue, RoundQuality, Stats, Verdict},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum CompareJump {
    Top,
    Entry,
    Review,
    History,
}

fn jump_to(response: &egui::Response) {
    response.request_focus();
    response.scroll_to_me_animation(Some(egui::Align::TOP), egui::style::ScrollAnimation::none());
}

/// Temporary exact review of only the current comparison. The separate
/// capture/import drafts and saved journal are deliberately outside its scope.
struct ClearCurrentReview {
    region: String,
    rounds: [String; 3],
    comparable: bool,
    disconnected: bool,
    quality: RoundQuality,
    capture_applied: bool,
    journal: (GameTag, RegionTag, Option<Session>),
}

impl ClearCurrentReview {
    fn from_current(current: &PingUi) -> Self {
        Self {
            region: current.region.clone(),
            rounds: [
                current.before.clone(),
                current.tunnel.clone(),
                current.after.clone(),
            ],
            comparable: current.comparable,
            disconnected: current.disconnected,
            quality: current.quality,
            capture_applied: current.capture_applied,
            journal: current.journal.current_review_state(),
        }
    }

    fn matches(&self, current: &PingUi) -> bool {
        self.region == current.region
            && self.rounds[0] == current.before
            && self.rounds[1] == current.tunnel
            && self.rounds[2] == current.after
            && self.comparable == current.comparable
            && self.disconnected == current.disconnected
            && self.quality == current.quality
            && self.capture_applied == current.capture_applied
            && self.journal == current.journal.current_review_state()
    }
}

#[derive(Default)]
pub struct PingUi {
    region: String,
    before: String,
    tunnel: String,
    after: String,
    comparable: bool,
    disconnected: bool,
    quality: RoundQuality,
    journal: JournalUi,
    guided: GuidedUi,
    csv_import: CsvImportUi,
    capture_applied: bool,
    jump: Option<CompareJump>,
    clear_review: Option<ClearCurrentReview>,
    clear_review_invalidated: bool,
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
                || self.quality.blocked()
                || [&self.region, &self.before, &self.tunnel, &self.after]
                    .iter()
                    .any(|value| !value.trim().is_empty()));
        current
            || self.guided.has_unsaved_readings()
            || self.csv_import.has_pending_paste()
            || self.journal.has_pending_paste()
    }
    fn has_clearable_current(&self) -> bool {
        self.comparable
            || self.disconnected
            || self.quality.blocked()
            || self.capture_applied
            || [&self.region, &self.before, &self.tunnel, &self.after]
                .iter()
                .any(|value| !value.is_empty())
            || self.journal.current_review_state() != (GameTag::Private, RegionTag::Private, None)
    }

    fn clear_current(&mut self) {
        self.region.clear();
        self.before.clear();
        self.tunnel.clear();
        self.after.clear();
        self.comparable = false;
        self.disconnected = false;
        self.quality = RoundQuality::default();
        self.capture_applied = false;
        self.journal.reset_current();
        self.guided.invalidate_replace();
        self.csv_import.invalidate_replace();
        self.clear_review = None;
        self.clear_review_invalidated = false;
    }

    pub(crate) fn discard_session_work(&mut self) {
        // The application quit dialog has already explicitly authorized
        // discarding all temporary work; do not stack the current-only prompt.
        self.clear_current();
        self.journal.discard_pending_paste();
        self.guided.reset_draft();
        self.csv_import.discard_paste();
    }

    fn clear_current_controls(&mut self, ui: &mut egui::Ui) {
        if self
            .clear_review
            .as_ref()
            .is_some_and(|review| !review.matches(self))
        {
            self.clear_review = None;
            self.clear_review_invalidated = true;
        }
        if self.clear_review.is_some() {
            ui.label(RichText::new("Clear the current comparison? Entered readings, label and flags will be lost. Saved journal comparisons and separate capture/CSV drafts stay unchanged.").small().color(WARN));
            ui.horizontal_wrapped(|ui| {
                if ui.button("Keep current readings").clicked() {
                    self.clear_review = None;
                    self.clear_review_invalidated = false;
                }
                if ui.button("Discard current readings").clicked() {
                    // Revalidate the exact reviewed current draft immediately
                    // before clearing; no earlier confirmation is reusable.
                    if let Some(review) = self.clear_review.take() {
                        if review.matches(self) {
                            self.clear_current();
                        } else {
                            self.clear_review_invalidated = true;
                        }
                    }
                }
            });
        } else {
            if self.clear_review_invalidated {
                ui.label(
                    RichText::new("Current comparison changed. Review it again before clearing.")
                        .small()
                        .color(WARN),
                );
            }
            if ui
                .add_enabled(
                    self.has_clearable_current(),
                    egui::Button::new("Clear current comparison"),
                )
                .clicked()
            {
                self.clear_review = Some(ClearCurrentReview::from_current(self));
                self.clear_review_invalidated = false;
                ui.ctx().request_repaint();
            }
        }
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
    #[cfg(all(test, not(feature = "tray")))]
    pub(crate) fn fixture_navigation_draft(&mut self, flagged: bool) {
        self.region = "Synthetic navigation comparison".into();
        self.before = ["80"; 10].join(" ");
        self.tunnel = ["60"; 10].join(" ");
        self.after = ["82"; 10].join(" ");
        self.disconnected = true;
        self.comparable = !flagged;
        if flagged {
            self.quality.mark(1, RoundIssue::Interrupted);
        }
    }
    #[cfg(all(test, not(feature = "tray"), target_os = "linux"))]
    pub(crate) fn fixture_gallery_comparison(&mut self) {
        self.fixture_navigation_draft(true);
        self.region = "Synthetic demo only - no live measurements".into();
        self.tunnel = ["110"; 10].join(" ");
    }

    #[cfg(all(test, not(feature = "tray")))]
    pub(crate) fn fixture_navigation_state(&self) -> (bool, bool, bool, bool) {
        (
            self.comparable,
            self.disconnected,
            self.quality.blocked(),
            self.journal.fixture_loaded(),
        )
    }
    fn apply_capture(&mut self, [before, tunnel, after]: [String; 3]) {
        self.before = before;
        self.tunnel = tunnel;
        self.after = after;
        // Capturing values never constitutes authorization or comparability.
        // Existing connection-problem and round-quality flags remain
        // conservative until the user explicitly rechecks or clears them.
        self.comparable = false;
        self.journal.reset_current();
        self.guided.invalidate_replace();
        self.csv_import.invalidate_replace();
        self.capture_applied = true;
    }
    /// Sticky workspace navigation only. Never opens history or changes
    /// draft contents, comparison consent, or connection state.
    pub(crate) fn navigation_menu(&mut self, ui: &mut egui::Ui) {
        let options = [
            (CompareJump::Entry, egui::Key::Num4, "Entry · Alt+4"),
            (CompareJump::Review, egui::Key::Num5, "Review · Alt+5"),
            (
                CompareJump::History,
                egui::Key::Num6,
                "Saved comparisons · Alt+6",
            ),
            (CompareJump::Top, egui::Key::Num7, "Return to top · Alt+7"),
        ];
        for (target, key, _) in options {
            if ui.input_mut(|input| input.consume_key(egui::Modifiers::ALT, key)) {
                self.jump = Some(target);
            }
        }
        ui.menu_button("Jump", |ui| {
            ui.label(RichText::new("Compare sections").strong());
            for (target, _, label) in options {
                if ui.button(label).clicked() {
                    self.jump = Some(target);
                    ui.close_menu();
                }
            }
        })
        .response
        .on_hover_text("Jump to a Compare section · Alt+4/5/6/7");
    }
    pub fn render(&mut self, ui: &mut egui::Ui) {
        let target = self.jump.take();
        let top = ui.add(
            egui::Label::new(
                RichText::new("Compare actual in-game samples")
                    .strong()
                    .size(16.0),
            )
            .sense(egui::Sense::focusable_noninteractive()),
        );
        if target == Some(CompareJump::Top) {
            jump_to(&top);
        }
        ui.label(RichText::new("Direct, then tunnel, then direct. Manual entry only; no game traffic is generated or inspected.").small().color(MUTED));
        ui.collapsing("How to measure safely", |ui| {
            ui.hyperlink_to("Riot connectivity guidance (VPNs may cause issues)", "https://support.riotgames.com/en-us/league-of-legends/connectivity/basic-connections-troubleshooting-guide");
            ui.label("For LoL, use a supported Windows/macOS client. Ctrl+F shows ping. Riot recommends avoiding VPNs. If you independently choose an authorized comparison, use non-ranked custom sessions and never switch routes during a match.");
            ui.label("Record 10–60 readings at the same interval (e.g. every 5s). Keep the same game, region, mode and count. Real server instances may differ.");
        });
        let entry = ui.add(
            egui::Label::new(RichText::new("GAME & REGION").small().strong().color(MUTED))
                .sense(egui::Sense::focusable_noninteractive()),
        );
        if target == Some(CompareJump::Entry) {
            jump_to(&entry);
        }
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
        let measurements_ready = !self.region.trim().is_empty() && equal_counts;
        if individually_ready && !equal_counts {
            ui.label(
                RichText::new("Use the same number of samples in every round before confirming.")
                    .small()
                    .color(WARN),
            );
        }
        let review = ui.add(
            egui::Label::new(
                RichText::new("REVIEW COMPARISON")
                    .small()
                    .strong()
                    .color(MUTED),
            )
            .sense(egui::Sense::focusable_noninteractive()),
        );
        if target == Some(CompareJump::Review) {
            jump_to(&review);
        }
        let names = ["Direct before", "Tunnel", "Direct after"];
        ui.collapsing("Round quality checklist", |ui| {
            ui.label(RichText::new("Before confirming, review the same game, region, mode, sample count, interval and similar network conditions. Flag a round that was interrupted or taken under changed conditions. An unmarked round is not proof of comparable conditions.").small().color(MUTED));
            for (index, (name, current)) in names.into_iter().zip(self.quality.issues()).enumerate() {
                let mut next = current;
                egui::ComboBox::from_id_salt(("manual-round-quality", index))
                    .width((ui.available_width() - 22.0).max(80.0))
                    .selected_text(format!("{name}: {}", current.label()))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut next, RoundIssue::Interrupted, "Interrupted / incomplete");
                        ui.selectable_value(&mut next, RoundIssue::ConditionsChanged, "Conditions changed");
                        if current != RoundIssue::Unmarked {
                            ui.selectable_value(&mut next, RoundIssue::Unmarked, "Clear flag after recheck");
                        }
                    });
                if self.quality.mark(index, next) {
                    self.comparable = false;
                    self.journal.changed();
                    self.guided.invalidate_replace();
                    self.csv_import.invalidate_replace();
                }
            }
            ui.label(RichText::new("Replace or recheck flagged readings before clearing their flags. Editing or importing readings never clears flags automatically.").small().color(MUTED));
        });
        let quality_blocked = self.quality.blocked();
        if quality_blocked {
            // A marked round is never eligible even if an old confirmation
            // somehow survives a prior frame or draft mutation.
            self.comparable = false;
            ui.label(
                RichText::new("Comparison paused: review flagged rounds.")
                    .strong()
                    .color(WARN),
            );
            for (name, issue) in names.into_iter().zip(self.quality.issues()) {
                if issue != RoundIssue::Unmarked {
                    ui.label(
                        RichText::new(format!("{name}: {}", issue.label()))
                            .small()
                            .color(WARN),
                    );
                }
            }
        }
        let rounds_ready = measurements_ready && !quality_blocked;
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
            .on_hover_text(
                "Clearing a reported problem requires confirming comparable conditions again.",
            )
            .changed()
        {
            self.journal.changed();
            if !self.disconnected {
                // A previously acknowledged failure may only become a
                // no-fault comparison with newly reviewed conditions. Adding
                // the failure still immediately preserves the truthful
                // problem result when the original consent is valid.
                self.comparable = false;
                self.guided.invalidate_replace();
                self.csv_import.invalidate_replace();
                self.capture_applied = false;
                ui.ctx().request_repaint();
            }
        }

        if self.disconnected {
            ui.label(
                RichText::new("Stop tunnel testing and keep direct if the connection fails.")
                    .strong()
                    .color(WARN),
            );
        }

        if rounds_ready {
            match self.quality.compare(
                [&self.before, &self.tunnel, &self.after],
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
                                        "Lower direct median - tunnel median: {:+.1} ms",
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
        } else if !quality_blocked {
            ui.label(
                RichText::new(
                    "Complete the game/region and all three measurement rounds to compare.",
                )
                .small()
                .color(MUTED),
            );
        }

        ui.label(RichText::new("Raw observations stay in memory. Saving is optional and keeps validated aggregates only. This is not a route recommendation, packet-loss estimate or guaranteed performance gain.").small().color(MUTED));
        self.clear_current_controls(ui);
        let history = self.journal.history(ui);
        if target == Some(CompareJump::History) {
            jump_to(&history);
        }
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
    #[test]
    fn actual_round_quality_controls_pause_comparison_and_require_new_confirmation() {
        for width in [260.0, 340.0, 390.0] {
            let ctx = egui::Context::default();
            let samples = ["80"; 10].join(" ");
            let mut model = PingUi {
                region: "synthetic comparison".into(),
                before: samples.clone(),
                tunnel: ["60"; 10].join(" "),
                after: samples.clone(),
                comparable: true,
                disconnected: true,
                ..Default::default()
            };
            let mut time = 0.0;
            let mut draw = |model: &mut PingUi, events: Vec<egui::Event>| {
                time += 0.3;
                ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(width, 2200.0),
                        )),
                        time: Some(time),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| model.render(ui));
                    },
                )
            };
            fn find(f: &egui::FullOutput, label: &str) -> Option<egui::Pos2> {
                fn shape(s: &egui::Shape, label: &str) -> Option<egui::Pos2> {
                    match s {
                        egui::Shape::Text(t) if t.galley.text() == label => {
                            Some(t.pos + t.galley.rect.center().to_vec2())
                        }
                        egui::Shape::Vec(items) => items.iter().find_map(|s| shape(s, label)),
                        _ => None,
                    }
                }
                f.shapes.iter().find_map(|s| shape(&s.shape, label))
            }
            let _ = draw(&mut model, vec![]);
            let f = draw(&mut model, vec![]);
            assert!(find(&f, "Save locally").is_some());
            let mut click = |model: &mut PingUi, f: &egui::FullOutput, label: &str| {
                let pos = find(f, label).unwrap_or_else(|| panic!("Missing {label}"));
                assert!(
                    pos.x > 0.0 && pos.x < width,
                    "{label} outside width {width}: {pos:?}"
                );

                let event = |pressed| egui::Event::PointerButton {
                    pos,
                    pressed,
                    button: egui::PointerButton::Primary,
                    modifiers: egui::Modifiers::NONE,
                };
                let _ = draw(model, vec![egui::Event::PointerMoved(pos), event(true)]);
                let _ = draw(model, vec![event(false)]);
                draw(model, vec![])
            };
            let f = click(&mut model, &f, "Round quality checklist");
            let f = click(&mut model, &f, "Tunnel: Not marked");
            let f = click(&mut model, &f, "Interrupted / incomplete");
            assert!(model.quality.blocked() && !model.comparable && model.disconnected);
            assert_eq!(model.quality.issues()[1], RoundIssue::Interrupted);
            assert!(find(&f, "Comparison paused: review flagged rounds.").is_some());
            assert!(find(
                &f,
                "Stop tunnel testing and keep direct if the connection fails."
            )
            .is_some());
            assert!(
                find(&f, "Save locally").is_none()
                    && find(&f, "Current observation sequence").is_none()
                    && find(&f, "Copy redacted report").is_none()
            );
            let f = click(&mut model, &f, "Direct after: Not marked");
            let f = click(&mut model, &f, "Conditions changed");
            assert_eq!(model.quality.issues()[2], RoundIssue::ConditionsChanged);
            // Applying guided/CSV readings must not silently clear flags/caution.
            model.apply_capture([samples.clone(), ["65"; 10].join(" "), samples.clone()]);
            assert!(model.quality.blocked() && !model.comparable && model.disconnected);
            let f = click(&mut model, &f, "Tunnel: Interrupted / incomplete");
            let f = click(&mut model, &f, "Clear flag after recheck");
            assert!(model.quality.blocked() && !model.comparable);
            assert!(find(&f, "Save locally").is_none());
            let f = click(&mut model, &f, "Direct after: Conditions changed");
            let f = click(&mut model, &f, "Clear flag after recheck");
            assert!(!model.quality.blocked() && !model.comparable);
            assert!(find(&f, "Save locally").is_none());
            let f = click(
                &mut model,
                &f,
                "Same game, region, mode, interval and similar network conditions.",
            );
            assert!(model.comparable && model.disconnected);
            assert!(find(&f, "Connection problem").is_some() && find(&f, "Save locally").is_some());
            let f = click(&mut model, &f, "Direct before: Not marked");
            let f = click(&mut model, &f, "Conditions changed");
            assert!(model.quality.blocked() && model.has_unsaved_work());
            let f = click(&mut model, &f, "Clear current comparison");
            assert!(model.quality.blocked() && model.has_unsaved_work());
            let _ = click(&mut model, &f, "Discard current readings");
            assert!(!model.quality.blocked() && !model.has_unsaved_work());
        }
    }

    #[test]
    fn clearing_a_reported_connection_fault_requires_new_comparability_consent() {
        for width in [260.0, 340.0, 390.0] {
            let ctx = egui::Context::default();
            let before = ["80"; 10].join(" ");
            let tunneled = ["60"; 10].join(" ");
            let after = ["82"; 10].join(" ");
            let mut model = PingUi {
                region: "Synthetic consent fixture".into(),
                before: before.clone(),
                tunnel: tunneled.clone(),
                after: after.clone(),
                comparable: true,
                capture_applied: true,
                ..Default::default()
            };
            let mut time = 0.0;
            let mut draw = |model: &mut PingUi, events: Vec<egui::Event>| {
                time += 0.3;
                ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(width, 2200.0),
                        )),
                        time: Some(time),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| model.render(ui));
                    },
                )
            };
            fn find(f: &egui::FullOutput, label: &str) -> Option<egui::Pos2> {
                fn shape(s: &egui::Shape, label: &str) -> Option<egui::Pos2> {
                    match s {
                        egui::Shape::Text(t) if t.galley.text() == label => {
                            Some(t.pos + t.galley.rect.center().to_vec2())
                        }
                        egui::Shape::Vec(items) => items.iter().find_map(|s| shape(s, label)),
                        _ => None,
                    }
                }
                f.shapes.iter().find_map(|s| shape(&s.shape, label))
            }
            let _ = draw(&mut model, vec![]);
            let frame = draw(&mut model, vec![]);
            assert!(find(&frame, "Lower in this sample").is_some());
            assert!(find(&frame, "Save locally").is_some());
            let mut click = |model: &mut PingUi, f: &egui::FullOutput, label: &str| {
                let pos = find(f, label).unwrap_or_else(|| panic!("Missing {label}"));
                assert!(pos.x > 0.0 && pos.x < width);
                let event = |pressed| egui::Event::PointerButton {
                    pos,
                    pressed,
                    button: egui::PointerButton::Primary,
                    modifiers: egui::Modifiers::NONE,
                };
                let _ = draw(model, vec![egui::Event::PointerMoved(pos), event(true)]);
                let _ = draw(model, vec![event(false)]);
                draw(model, vec![])
            };
            let fault = "Tunnel caused a disconnect or connection problem.";
            let frame = click(&mut model, &frame, fault);
            assert!(model.comparable && model.disconnected);
            assert!(find(&frame, "Connection problem").is_some());
            assert!(find(&frame, "Save locally").is_some());
            assert!(find(&frame, "Lower in this sample").is_none());

            // Represent an already saved problem report without touching disk.
            model.journal.fixture_mark_saved();
            assert!(model.journal.current_saved());
            let frame = click(&mut model, &frame, fault);
            assert!(!model.comparable && !model.disconnected);
            assert!(!model.capture_applied);
            assert!(!model.journal.current_saved());
            assert!(model.has_unsaved_work());
            for hidden in [
                "Connection problem",
                "Lower in this sample",
                "Three-round chart",
                "Current observation sequence",
                "Save locally",
                "Copy redacted report",
            ] {
                assert!(find(&frame, hidden).is_none(), "stale result: {hidden}");
            }
            assert!(find(&frame, "Confirm the rounds use the same game, region, mode and similar network conditions.").is_some());
            assert_eq!(
                (&model.before, &model.tunnel, &model.after),
                (&before, &tunneled, &after)
            );
            let frame = click(
                &mut model,
                &frame,
                "Same game, region, mode, interval and similar network conditions.",
            );
            assert!(model.comparable && !model.disconnected);
            assert!(find(&frame, "Lower in this sample").is_some());
            assert!(find(&frame, "Save locally").is_some());
            assert!(find(&frame, "Connection problem").is_none());
            assert_eq!(
                (&model.before, &model.tunnel, &model.after),
                (&before, &tunneled, &after)
            );
        }
    }

    #[test]
    fn current_clear_requires_exact_review_cancel_and_stale_edits_preserve_separate_work() {
        for width in [260.0, 340.0, 390.0] {
            let ctx = egui::Context::default();
            let before = ["80"; 10].join(" ");
            let tunneled = ["110"; 10].join(" ");
            let after = ["82"; 10].join(" ");
            let mut model = PingUi {
                region: "Synthetic current clear fixture".into(),
                before: before.clone(),
                tunnel: tunneled.clone(),
                after: after.clone(),
                disconnected: true,
                ..Default::default()
            };
            model.quality.mark(1, RoundIssue::Interrupted);
            model.guided.fixture_current_clear_draft();
            model.csv_import.fixture_current_clear_draft();
            model.journal.fixture_history_for_current_clear();
            let (saved_history, pending_journal_paste) = model.journal.fixture_history_state();
            let saved_history = saved_history.to_vec();
            let pending_journal_paste = pending_journal_paste.to_owned();
            let (reading_counts, pending_reading, _) = model.guided.fixture_current_clear_state();
            let pending_reading = pending_reading.to_owned();
            let (csv, _, _, _) = model.csv_import.fixture_current_clear_state();
            let csv = csv.to_owned();
            let mut time = 0.0;
            let mut draw = |model: &mut PingUi, events: Vec<egui::Event>| {
                time += 0.3;
                ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(width, 2200.0),
                        )),
                        time: Some(time),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| model.render(ui));
                    },
                )
            };
            fn find(f: &egui::FullOutput, label: &str) -> Option<egui::Pos2> {
                fn shape(s: &egui::Shape, label: &str) -> Option<egui::Pos2> {
                    match s {
                        egui::Shape::Text(t) if t.galley.text() == label => {
                            Some(t.pos + t.galley.rect.center().to_vec2())
                        }
                        egui::Shape::Vec(items) => items.iter().find_map(|s| shape(s, label)),
                        _ => None,
                    }
                }
                f.shapes.iter().find_map(|s| shape(&s.shape, label))
            }
            fn pointer(at: egui::Pos2, pressed: bool) -> egui::Event {
                egui::Event::PointerButton {
                    pos: at,
                    pressed,
                    button: egui::PointerButton::Primary,
                    modifiers: egui::Modifiers::NONE,
                }
            }
            let _ = draw(&mut model, vec![]);
            let frame = draw(&mut model, vec![]);
            let clear = "Clear current comparison";
            let discard = "Discard current readings";
            let keep = "Keep current readings";
            let click =
                |draw: &mut dyn FnMut(&mut PingUi, Vec<egui::Event>) -> egui::FullOutput,
                 model: &mut PingUi,
                 frame: &egui::FullOutput,
                 label: &str| {
                    let at = find(frame, label).unwrap_or_else(|| panic!("Missing {label}"));
                    assert!(at.x > 0.0 && at.x < width);
                    let _ = draw(
                        model,
                        vec![egui::Event::PointerMoved(at), pointer(at, true)],
                    );
                    let _ = draw(model, vec![pointer(at, false)]);
                    draw(model, vec![])
                };
            let unchanged = |model: &PingUi| {
                assert_eq!(
                    (&model.before, &model.tunnel, &model.after),
                    (&before, &tunneled, &after)
                );
                assert!(model.quality.blocked() && model.disconnected);
                assert_eq!(
                    model.journal.fixture_history_state(),
                    (saved_history.as_slice(), pending_journal_paste.as_str())
                );
            };
            let frame = click(&mut draw, &mut model, &frame, clear);
            assert!(model.clear_review.is_some());
            unchanged(&model);
            let frame = click(&mut draw, &mut model, &frame, keep);
            assert!(model.clear_review.is_none());
            unchanged(&model);
            let frame = click(&mut draw, &mut model, &frame, clear);
            assert!(model.clear_review.is_some());
            let current_label = model.region.clone();
            let at = find(&frame, &current_label).unwrap();
            let _ = draw(
                &mut model,
                vec![egui::Event::PointerMoved(at), pointer(at, true)],
            );
            let _ = draw(&mut model, vec![pointer(at, false)]);
            let frame = draw(&mut model, vec![egui::Event::Text("x".into())]);
            assert_ne!(
                model.region, current_label,
                "actual entry edit must change label"
            );
            assert!(model.clear_review.is_none() && model.clear_review_invalidated);
            assert!(find(&frame, discard).is_none());
            assert!(find(
                &frame,
                "Current comparison changed. Review it again before clearing."
            )
            .is_some());
            unchanged(&model);

            let frame = click(&mut draw, &mut model, &frame, clear);
            assert!(model.clear_review.as_ref().unwrap().matches(&model));
            let _ = click(&mut draw, &mut model, &frame, discard);
            assert!(!model.has_clearable_current());
            assert!(!model.quality.blocked() && !model.disconnected && !model.comparable);
            assert!(
                model.before.is_empty()
                    && model.tunnel.is_empty()
                    && model.after.is_empty()
                    && model.region.is_empty()
            );
            assert!(!model.journal.current_saved());
            assert_eq!(
                model.journal.fixture_history_state(),
                (saved_history.as_slice(), pending_journal_paste.as_str())
            );
            assert_eq!(
                model.guided.fixture_current_clear_state(),
                (reading_counts, pending_reading.as_str(), false)
            );
            assert_eq!(
                model.csv_import.fixture_current_clear_state(),
                (csv.as_str(), true, true, false)
            );
            assert!(
                model.has_unsaved_work(),
                "separate drafts are still pending"
            );
        }
    }

    #[test]
    fn incomplete_flagged_round_remains_obvious_and_discard_clears_only_current_draft() {
        let mut model = PingUi::default();
        model.quality.mark(0, RoundIssue::Interrupted);
        assert!(model.has_unsaved_work());
        let text = painted(&mut model);
        assert!(text.contains("Comparison paused: review flagged rounds."));
        assert!(text.contains("Direct before: Interrupted / incomplete"));
        assert!(!text.contains("Save locally") && !text.contains("Current observation sequence"));
        model.discard_session_work();
        assert!(!model.has_unsaved_work() && !model.quality.blocked());
    }
}
