use crate::{MINT, MUTED, PAPER, WARN};
use eframe::egui::{self, RichText};
use routerune_desktop_native::{
    latency_journal::{
        portable_json, redacted_report, ClearReview, DeleteReview, GameTag, Journal,
        PortableReview, RegionTag, Session, MAX_SESSIONS, PORTABLE_MAX_BYTES,
    },
    ping_compare::{Comparison, Stats, Verdict},
};

#[derive(Default)]
pub struct JournalUi {
    game: GameTag,
    region: RegionTag,
    saved_current: Option<Session>,
    sessions: Vec<Session>,
    loaded: bool,
    notice: String,
    confirm_clear: Option<ClearReview>,
    delete_review: Option<DeleteReview>,
    filter_game: Option<GameTag>,
    filter_region: Option<RegionTag>,
    paired_review: PairedReview,
    portable_text: String,
    portable_review: Option<PortableReview>,
    portable_confirmed: bool,
    portable_notice: String,
    #[cfg(test)]
    test_store: Option<Journal>,
}
impl JournalUi {
    #[cfg(all(test, not(feature = "tray")))]
    pub(crate) fn fixture_loaded(&self) -> bool {
        self.loaded
    }
    #[cfg(test)]
    pub(crate) fn fixture_mark_saved(&mut self) {
        self.saved_current = Some(
            Session::now(
                crate::latency_journal_ui::tests::sample_comparison(),
                GameTag::Private,
                RegionTag::Private,
            )
            .unwrap(),
        );
    }
    pub(crate) fn current_review_state(&self) -> (GameTag, RegionTag, Option<Session>) {
        (self.game, self.region, self.saved_current)
    }

    #[cfg(test)]
    pub(crate) fn fixture_history_for_current_clear(&mut self) {
        self.fixture_mark_saved();
        self.sessions = vec![self.saved_current.unwrap()];
        self.loaded = true;
        self.portable_text = "Synthetic pending portable journal paste".into();
    }

    #[cfg(test)]
    pub(crate) fn fixture_history_state(&self) -> (&[Session], &str) {
        (&self.sessions, &self.portable_text)
    }

    pub(crate) fn current_saved(&self) -> bool {
        self.saved_current.is_some()
    }
    pub(crate) fn has_pending_paste(&self) -> bool {
        !self.portable_text.trim().is_empty()
    }
    pub(crate) fn discard_pending_paste(&mut self) {
        self.portable_text.clear();
        self.invalidate_portable_review();
        self.portable_notice.clear();
    }
    pub fn changed(&mut self) {
        self.saved_current = None;
    }
    pub fn reset_current(&mut self) {
        self.game = GameTag::Private;
        self.region = RegionTag::Private;
        self.saved_current = None;
    }
    fn store(&self) -> Result<Journal, String> {
        #[cfg(test)]
        if let Some(store) = &self.test_store {
            return Ok(store.clone());
        }
        Journal::local()
    }
    fn session(&self, c: Comparison) -> Result<Session, String> {
        Session::now(c, self.game, self.region)
    }
    fn copy(ui: &egui::Ui, sessions: &[Session]) -> Result<(), String> {
        let report = redacted_report(sessions)?;
        ui.ctx().copy_text(report);
        Ok(())
    }
    pub fn current(&mut self, ui: &mut egui::Ui, c: Comparison) {
        ui.add_space(2.0);
        ui.label(
            RichText::new("KEEP A COMPARISON")
                .small()
                .strong()
                .color(MUTED),
        );
        ui.label(RichText::new("Optional coarse tags for repeated tests. The original game/region text and raw readings are never saved or copied.").small().color(MUTED));
        let old = (self.game, self.region);
        ui.label("Game tag");
        egui::ComboBox::from_id_salt("journal-game")
            .selected_text(self.game.label())
            .width((ui.available_width() - 20.0).max(80.0))
            .show_ui(ui, |ui| {
                for tag in GameTag::ALL {
                    ui.selectable_value(&mut self.game, tag, tag.label());
                }
            });
        ui.label("Region tag");
        egui::ComboBox::from_id_salt("journal-region")
            .selected_text(self.region.label())
            .width((ui.available_width() - 20.0).max(80.0))
            .show_ui(ui, |ui| {
                for tag in RegionTag::ALL {
                    ui.selectable_value(&mut self.region, tag, tag.label());
                }
            });
        if old != (self.game, self.region) {
            self.changed();
        }
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    !self.current_saved(),
                    egui::Button::new(if self.current_saved() {
                        "Saved locally"
                    } else {
                        "Save locally"
                    }),
                )
                .clicked()
            {
                match self.session(c).and_then(|session| {
                    self.store()?
                        .save(session)
                        .map(|sessions| (session, sessions))
                }) {
                    Ok((session, sessions)) => {
                        self.paired_review.clear();
                        self.sessions = sessions;
                        self.loaded = true;
                        self.saved_current = Some(session);
                        self.confirm_clear = None;
                        self.delete_review = None;
                        self.invalidate_portable_review();
                        self.notice = "Comparison saved on this device.".into();
                    }
                    Err(e) => {
                        self.paired_review.clear();
                        self.loaded = false;
                        self.sessions.clear();
                        self.confirm_clear = None;
                        self.delete_review = None;
                        self.invalidate_portable_review();
                        self.notice = e;
                    }
                }
            }
            if ui.button("Copy redacted report").clicked() {
                self.notice = match self
                    .session(c)
                    .and_then(|session| Self::copy(ui, &[session]))
                {
                    Ok(()) => "Redacted report copied to your clipboard.".into(),
                    Err(e) => e,
                };
            }
        });
    }

    fn reconcile_saved_current(&mut self) {
        if self
            .saved_current
            .is_some_and(|session| !self.sessions.contains(&session))
        {
            self.saved_current = None;
        }
    }
    fn review_entry_deletion(&mut self, index: usize) {
        self.confirm_clear = None;
        self.delete_review = None;
        match self
            .store()
            .and_then(|journal| journal.review_delete(&self.sessions, index))
        {
            Ok(review) => self.delete_review = Some(review),
            Err(error) => {
                self.notice = error;
                self.loaded = false;
                self.sessions.clear();
                self.paired_review.clear();
                self.invalidate_portable_review();
            }
        }
    }
    fn confirm_entry_deletion(&mut self) {
        let Some(review) = self.delete_review.take() else {
            return;
        };
        self.paired_review.clear();
        let result = self
            .store()
            .and_then(|journal| journal.delete_reviewed(review));
        self.invalidate_portable_review();
        match result {
            Ok(sessions) => {
                self.sessions = sessions;
                self.loaded = true;
                self.reconcile_saved_current();
                self.notice = "Selected saved comparison removed. Other entries and current readings retained.".into();
            }
            Err(error) => {
                self.sessions.clear();
                self.loaded = false;
                self.notice = error;
            }
        }
    }
    fn review_clear_all(&mut self) {
        self.delete_review = None;
        self.confirm_clear = None;
        match self
            .store()
            .and_then(|journal| journal.review_clear(&self.sessions))
        {
            Ok(review) => self.confirm_clear = Some(review),
            Err(error) => {
                self.notice = error;
                self.loaded = false;
                self.sessions.clear();
                self.paired_review.clear();
                self.invalidate_portable_review();
            }
        }
    }
    fn confirm_clear_all(&mut self) {
        let Some(review) = self.confirm_clear.take() else {
            return;
        };
        self.paired_review.clear();
        let result = self
            .store()
            .and_then(|journal| journal.clear_reviewed(review));
        self.delete_review = None;
        self.invalidate_portable_review();
        self.notice = match result {
            Ok(()) => {
                self.sessions.clear();
                self.saved_current = None;
                "Local comparisons deleted.".into()
            }
            Err(error) => {
                self.sessions.clear();
                self.loaded = false;
                error
            }
        };
    }
    fn invalidate_portable_review(&mut self) {
        if self.portable_review.take().is_some() {
            self.portable_notice = "Review cleared; review the portable comparisons again.".into();
        }
        self.portable_confirmed = false;
    }
    fn portable(&mut self, ui: &mut egui::Ui) {
        ui.collapsing("Portable journal backup / restore", |ui| {
            ui.label(RichText::new("Copy validated aggregates and optional coarse tags with UTC minute timestamps; paste them on another device to review an append-only restore. No raw readings, game text, addresses or profile identifiers are included.").small().color(MUTED));
            if ui.button("Copy portable journal JSON").clicked() {
                self.portable_notice = match self.store().and_then(|journal| journal.load()).and_then(|sessions| portable_json(&sessions)) {
                    Ok(text) => {
                        ui.ctx().copy_text(text);
                        "Portable journal JSON copied to clipboard.".into()
                    }
                    Err(error) => error,
                };
            }
            ui.label("Paste portable journal JSON");
            let changed = egui::ScrollArea::vertical().id_salt("portable-json-paste")
                .max_height(110.0).auto_shrink([false, true]).show(ui, |ui| {
                    ui.add(egui::TextEdit::multiline(&mut self.portable_text)
                        .desired_rows(3)
                        .desired_width(ui.available_width())
                        .char_limit(PORTABLE_MAX_BYTES)
                        .hint_text("Paste a copied RouteRune portable journal")).changed()
                }).inner;
            if changed {
                self.invalidate_portable_review();
                self.portable_notice.clear();
            }
            ui.label(RichText::new("Maximum 32 KiB and 30 comparisons. Review does not save anything. Identical minute/aggregate/tag records are skipped.").small().color(MUTED));
            if ui.add_enabled(!self.portable_text.trim().is_empty(), egui::Button::new("Review portable JSON")).clicked() {
                self.invalidate_portable_review();
                match self.store().and_then(|journal| journal.review_portable(&self.portable_text)) {
                    Ok(review) => {
                        self.portable_review = Some(review);
                        self.portable_notice = "Portable comparisons reviewed; no data changed.".into();
                    }
                    Err(error) => self.portable_notice = error,
                }
            }
            if let Some(review) = &self.portable_review {
                ui.label(RichText::new(format!("{} existing · {} new · {} duplicates skipped", review.existing_count(), review.new_count(), review.skipped_count())).strong().color(PAPER));
                ui.label(format!("{} / {MAX_SESSIONS} comparisons after merge", review.total_after()));
                if review.new_count() == 0 {
                    ui.label("All pasted records already exist; nothing to merge.");
                } else {
                    ui.label(RichText::new("Imported aggregates are manual observations, not proof of comparable paths or historical performance improvements. No existing records will be removed.").small().color(MUTED));
                    ui.collapsing("Preview new comparisons", |ui| {
                        egui::ScrollArea::vertical().id_salt("portable-preview").max_height(180.0).show(ui, |ui| {
                            for session in review.additions() {
                                if let Ok(summary) = session.summary() {
                                    ui.label(RichText::new(summary).small());
                                    ui.separator();
                                }
                            }
                        });
                    });
                    ui.checkbox(&mut self.portable_confirmed, "These are my authorized manual observations; append the new comparisons.");
                    if ui.add_enabled(self.portable_confirmed, egui::Button::new("Merge portable journal")).clicked() {
                        self.paired_review.clear();
                        let merged = self.store().and_then(|journal| journal.merge_portable(review));
                        self.delete_review = None;
                        self.confirm_clear = None;
                        self.invalidate_portable_review();
                        match merged {
                            Ok(sessions) => {
                                self.sessions = sessions;
                                self.loaded = true;
                                self.reconcile_saved_current();
                                self.confirm_clear = None;
                                self.portable_text.clear();
                                self.portable_notice = "Portable comparisons appended. Existing entries retained.".into();
                            }
                            Err(error) => self.portable_notice = error,
                        }
                    }
                }
            }
            if !self.portable_text.is_empty() && ui.button("Clear portable paste").clicked() {
                self.portable_text.clear();
                self.invalidate_portable_review();
                self.portable_notice.clear();
            }
            if !self.portable_notice.is_empty() {
                ui.label(RichText::new(&self.portable_notice).small().color(MUTED));
            }
        });
    }

    fn filters(&mut self, ui: &mut egui::Ui) {
        let old = (self.filter_game, self.filter_region);
        ui.label(
            RichText::new("FILTER SAVED SESSIONS")
                .small()
                .strong()
                .color(MUTED),
        );
        ui.label("Filter game tag");
        egui::ComboBox::from_id_salt("journal-filter-game")
            .selected_text(self.filter_game.map(GameTag::label).unwrap_or("All games"))
            .width((ui.available_width() - 20.0).max(80.0))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut self.filter_game, None, "All games");
                for tag in GameTag::ALL {
                    ui.selectable_value(&mut self.filter_game, Some(tag), tag.label());
                }
            });
        ui.label("Filter region tag");
        egui::ComboBox::from_id_salt("journal-filter-region")
            .selected_text(
                self.filter_region
                    .map(RegionTag::label)
                    .unwrap_or("All regions"),
            )
            .width((ui.available_width() - 20.0).max(80.0))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut self.filter_region, None, "All regions");
                for tag in RegionTag::ALL {
                    ui.selectable_value(&mut self.filter_region, Some(tag), tag.label());
                }
            });
        if ui
            .add_enabled(
                self.filter_game.is_some() || self.filter_region.is_some(),
                egui::Button::new("Reset filters"),
            )
            .clicked()
        {
            self.filter_game = None;
            self.filter_region = None;
        }
        if old != (self.filter_game, self.filter_region) {
            self.paired_review.clear();
            self.delete_review = None;
            self.confirm_clear = None;
        }
    }
    fn visible_sessions(&self) -> Vec<(usize, Session)> {
        self.sessions
            .iter()
            .copied()
            .enumerate()
            .filter(|(_, session)| {
                self.filter_game.is_none_or(|tag| session.game == tag)
                    && self.filter_region.is_none_or(|tag| session.region == tag)
            })
            .collect()
    }
    pub fn history(&mut self, ui: &mut egui::Ui) -> egui::Response {
        let history = ui.collapsing("Saved local comparisons", |ui| {
            ui.label(RichText::new("Optional device-only journal · no account, sync or telemetry. Copy uses your clipboard; share only if you choose.").small().color(MUTED));
            if ui.button(if self.loaded { "Refresh saved history" } else { "Load saved history" }).clicked() {
                self.paired_review.clear();
                self.delete_review = None;
                match self.store().and_then(|journal| journal.load()) {
                    Ok(sessions) => {
                        self.sessions = sessions;
                        self.loaded = true;
                        self.reconcile_saved_current();
                        self.confirm_clear = None;
                        self.notice = "Local history loaded.".into();
                    }
                    Err(e) => {
                        self.sessions.clear();
                        self.loaded = false;
                        self.confirm_clear = None;
                        self.notice = e;
                    }
                }
                self.invalidate_portable_review();
            }
            self.portable(ui);
            if self.loaded {
                ui.label(RichText::new(format!("{} / {MAX_SESSIONS} saved comparisons", self.sessions.len())).strong().color(PAPER));
                if self.sessions.is_empty() {
                    ui.label(RichText::new("No local comparisons yet. Complete a confirmed three-round comparison, then choose Save locally.").small().color(MUTED));
                } else {
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("Copy all redacted reports").clicked() {
                            self.notice = match Self::copy(ui, &self.sessions) {
                                Ok(()) => "Redacted journal copied to clipboard.".into(),
                                Err(e) => e,
                            };
                        }
                        if ui.button("Clear saved history").clicked() {
                            self.review_clear_all();
                        }
                    });
                    if let Some(review) = &self.confirm_clear {
                        ui.label(RichText::new(format!("Delete ALL {} reviewed saved comparisons on this device? This does not alter the current readings. Copy a report first if you want to keep them.", review.count())).small().color(WARN));
                        ui.horizontal_wrapped(|ui| {
                            if ui.button("Delete all saved comparisons").clicked() {
                                self.confirm_clear_all();
                            }
                            if ui.button("Cancel").clicked() {
                                self.confirm_clear = None;
                            }
                        });
                    }
                    self.filters(ui);
                    let visible = self.visible_sessions();
                    ui.label(RichText::new(format!("Showing {} of {} saved comparisons", visible.len(), self.sessions.len())).strong().color(PAPER));
                    ui.label(RichText::new("New local saves first; restored records are appended. Each chart compares only its own three rounds. Tags do not prove matching conditions across dates; no historical performance trend is inferred.").small().color(MUTED));
                    if visible.is_empty() {
                        ui.label("No saved comparisons match these filters.");
                    } else if visible.len() < self.sessions.len() && ui.button("Copy visible redacted reports").clicked() {
                        let matching: Vec<_> = visible.iter().map(|(_, session)| *session).collect();
                        self.notice = match Self::copy(ui, &matching) {
                            Ok(()) => "Filtered redacted reports copied to clipboard.".into(),
                            Err(e) => e,
                        };
                    }
                    self.paired_review.render(ui, &visible);
                    for (rank, (i, session)) in visible.iter().enumerate() {
                        if !self.loaded || self.sessions.get(*i) != Some(session) { break; }
                        // The journal validates each record before making it
                        // visible; nevertheless fail closed if state changes.
                        let Ok(c) = session.comparison() else { continue; };
                        let date = session.date().unwrap_or_else(|| "Unknown date".into());
                        let verdict = match c.verdict {
                            Verdict::LowerInThisSample => ("Lower in sample", MINT),
                            Verdict::NoClearGain => ("No clear gain", MUTED),
                            Verdict::UnstableBaseline => ("Baseline changed", WARN),
                            Verdict::ConnectionProblem => ("Connection problem", WARN),
                        };
                        ui.push_id(i, |ui| {
                            ui.separator();
                            ui.label(RichText::new(date).strong().color(PAPER));
                            ui.label(RichText::new(format!("{} · {}", session.game.label(), session.region.label())).small().color(MUTED));
                            ui.label(RichText::new(verdict.0).strong().color(verdict.1));
                            ui.label(RichText::new(format!("Median ms: before {:.1}, tunnel {:.1}, after {:.1} · {} readings/round", c.direct_before.median_ms, c.tunnel.median_ms, c.direct_after.median_ms, c.direct_before.count)).small().color(MUTED));
                            egui::CollapsingHeader::new("Three-round chart")
                                .default_open(rank == 0)
                                .show(ui, |ui| session_chart(ui, c));
                            if ui.button(format!("Remove entry #{}", i + 1)).clicked() {
                                self.review_entry_deletion(*i);
                            }
                            if self.delete_review.as_ref().is_some_and(|review| review.index() == *i && review.session() == *session) {
                                ui.label(RichText::new("Delete only this saved comparison? Other entries, raw draft and profiles are unchanged.").small().color(WARN));
                                ui.horizontal_wrapped(|ui| {
                                    if ui.button("Confirm delete this entry").clicked() {
                                        self.confirm_entry_deletion();
                                    }
                                    if ui.button("Cancel entry deletion").clicked() {
                                        self.delete_review = None;
                                    }
                                });
                            }
                            ui.collapsing("Details and report", |ui| {
                                if let Ok(summary) = session.summary() {
                                    ui.label(RichText::new(summary).small());
                                }
                                if ui.button("Copy redacted report").clicked() {
                                    self.notice = match Self::copy(ui, &[*session]) {
                                        Ok(()) => "Redacted report copied to clipboard.".into(),
                                        Err(e) => e,
                                    };
                                }
                            });
                        });
                    }
                }
            }
        });
        if !self.notice.is_empty() {
            ui.label(RichText::new(&self.notice).small().color(MUTED));
        }
        history.header_response
    }
}

type SavedRun = (usize, Session);

fn pair_eligible(a: SavedRun, b: SavedRun) -> bool {
    // Unspecified or generic "Other" tags cannot even narrow a pair to
    // the same named game/region. Exact duplicate records are not evidence
    // of a repeat test. All conditions remain user-entered and unverified.
    if a.0 == b.0
        || a.1 == b.1
        || matches!(a.1.game, GameTag::Private | GameTag::Other)
        || matches!(a.1.region, RegionTag::Private | RegionTag::Other)
        || a.1.game != b.1.game
        || a.1.region != b.1.region
        || a.1.date().is_none()
        || b.1.date().is_none()
    {
        return false;
    }
    match (a.1.comparison(), b.1.comparison()) {
        (Ok(first), Ok(second)) => first.direct_before.count == second.direct_before.count,
        _ => false,
    }
}

#[derive(Default)]
struct PairedReview {
    first: Option<SavedRun>,
    second: Option<SavedRun>,
}

impl PairedReview {
    fn clear(&mut self) {
        self.first = None;
        self.second = None;
    }

    fn revalidate(&mut self, visible: &[SavedRun]) {
        if self.first.is_some_and(|first| {
            !visible.contains(&first) || !visible.iter().any(|other| pair_eligible(first, *other))
        }) {
            self.clear();
        } else if self.second.is_some_and(|second| {
            !visible.contains(&second)
                || !self.first.is_some_and(|first| pair_eligible(first, second))
        }) {
            self.second = None;
        }
    }

    fn render(&mut self, ui: &mut egui::Ui, visible: &[SavedRun]) {
        self.revalidate(visible);
        ui.collapsing("Review two saved runs", |ui| {
            ui.label(RichText::new("Inspect two distinct saved records with the same specified game and region tags and equal sample counts. Tags do not verify matching server, mode, route or network conditions.").small().color(MUTED));
            let first_candidates: Vec<_> = visible.iter().copied()
                .filter(|first| visible.iter().any(|second| pair_eligible(*first, *second)))
                .collect();
            if first_candidates.is_empty() {
                ui.label("No two distinct records match the specified tags and sample count.");
                return;
            }
            ui.label(RichText::new("Select run A").strong().color(PAPER));
            egui::ScrollArea::vertical().id_salt("pair-first-options").max_height(92.0)
                .auto_shrink([false, true]).show(ui, |ui| {
                    for run in first_candidates {
                        let label = format!("A #{} · {}", run.0 + 1, run.1.date().unwrap_or_default());
                        if ui.selectable_label(self.first == Some(run), label).clicked() && self.first != Some(run) {
                            self.first = Some(run);
                            self.second = None;
                        }
                    }
                });
            if let Some(first) = self.first {
                ui.label(RichText::new("Select run B").strong().color(PAPER));
                egui::ScrollArea::vertical().id_salt("pair-second-options").max_height(92.0)
                    .auto_shrink([false, true]).show(ui, |ui| {
                        for run in visible.iter().copied().filter(|run| pair_eligible(first, *run)) {
                            let label = format!("B #{} · {}", run.0 + 1, run.1.date().unwrap_or_default());
                            if ui.selectable_label(self.second == Some(run), label).clicked() {
                                self.second = Some(run);
                            }
                        }
                    });
                if ui.button("Clear paired review").clicked() {
                    self.clear();
                }
            }
            if let (Some(first), Some(second)) = (self.first, self.second) {
                if pair_eligible(first, second) {
                    // The individual comparisons retain their own verdict.
                    // Only the chart scale is shared, never a cross-run score.
                    if let (Ok(a), Ok(b)) = (first.1.comparison(), second.1.comparison()) {
                        pair_charts(ui, first, a, second, b);
                    }
                }
            }
        });
    }
}

fn pair_charts(ui: &mut egui::Ui, a: SavedRun, first: Comparison, b: SavedRun, second: Comparison) {
    let scale = chart_scale(first).max(chart_scale(second));
    ui.label(
        RichText::new(format!("Shared chart scale · 0–{scale} ms"))
            .strong()
            .color(PAPER),
    );
    ui.label(RichText::new("Two independent manual observations. No cross-run delta, trend, ranking or route recommendation.").small().color(WARN));
    for (name, run, c) in [("RUN A", a, first), ("RUN B", b, second)] {
        ui.separator();
        ui.label(
            RichText::new(format!("{name} · #{}", run.0 + 1))
                .strong()
                .color(PAPER),
        );
        ui.label(run.1.date().unwrap_or_default());
        ui.label(
            RichText::new(format!("{} · {}", run.1.game.label(), run.1.region.label()))
                .small()
                .color(MUTED),
        );
        let (label, color) = match c.verdict {
            Verdict::LowerInThisSample => ("Lower in sample", MINT),
            Verdict::NoClearGain => ("No clear gain", MUTED),
            Verdict::UnstableBaseline => ("Baseline changed", WARN),
            Verdict::ConnectionProblem => ("Connection problem", WARN),
        };
        ui.label(
            RichText::new(format!("This run: {label}"))
                .strong()
                .color(color),
        );
        for (label, stats) in [
            ("Direct before", c.direct_before),
            ("Tunnel", c.tunnel),
            ("Direct after", c.direct_after),
        ] {
            chart_round(ui, label, stats, scale);
        }
    }
}

/// One session's bars share the same zero-based scale: maximum observed p95.
/// No cross-session scale or trend is inferred from optional coarse tags.
fn chart_scale(c: Comparison) -> u32 {
    c.direct_before
        .p95_ms
        .max(c.tunnel.p95_ms)
        .max(c.direct_after.p95_ms)
        .max(1)
}
pub(crate) fn session_chart(ui: &mut egui::Ui, c: Comparison) {
    let max = chart_scale(c);
    ui.label(
        RichText::new(format!("Latency · 0–{max} ms (this session only)"))
            .small()
            .strong()
            .color(PAPER),
    );
    ui.label(
        RichText::new(
            "Median = typical reading. P95 = 95th percentile; higher values can reveal spikes.",
        )
        .small()
        .color(MUTED),
    );
    for (label, stats) in [
        ("Direct before", c.direct_before),
        ("Tunnel", c.tunnel),
        ("Direct after", c.direct_after),
    ] {
        chart_round(ui, label, stats, max);
    }
    ui.label(
        RichText::new("Manual observations, not an automated network benchmark.")
            .small()
            .color(MUTED),
    );
}
fn chart_round(ui: &mut egui::Ui, label: &str, stats: Stats, max: u32) {
    ui.add_space(3.0);
    ui.label(
        RichText::new(format!("{label} · {} readings", stats.count))
            .strong()
            .color(PAPER),
    );
    // Exact numerical labels remain readable without color or hover.
    ui.label(
        RichText::new(format!("Median {:.1} ms", stats.median_ms))
            .small()
            .color(PAPER),
    );
    chart_bar(ui, stats.median_ms, max, MINT);
    ui.label(
        RichText::new(format!("P95 {} ms", stats.p95_ms))
            .small()
            .color(PAPER),
    );
    chart_bar(ui, f64::from(stats.p95_ms), max, MUTED);
}

// Decorative bars (not progress controls): labels above expose the actual
// values independently of color and the chart always begins at zero.
fn chart_bar(ui: &mut egui::Ui, value: f64, max: u32, color: egui::Color32) {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width().max(1.0), 6.0),
        egui::Sense::hover(),
    );
    ui.painter().rect_filled(rect, 1.0, crate::CARD);
    let fraction = (value / f64::from(max)).clamp(0.0, 1.0) as f32;
    let bar =
        egui::Rect::from_min_size(rect.min, egui::vec2(rect.width() * fraction, rect.height()));
    ui.painter().rect_filled(bar, 1.0, color);
}

#[cfg(test)]
mod tests {
    use super::*;
    use routerune_desktop_native::ping_compare::compare;
    use std::{
        fs,
        time::{SystemTime, UNIX_EPOCH},
    };

    fn draw(
        ctx: &egui::Context,
        journal: &mut JournalUi,
        c: Comparison,
        time: f64,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(390.0, 1200.0),
                )),
                time: Some(time),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    journal.current(ui, c);
                    journal.history(ui);
                });
            },
        )
    }

    fn find_text(frame: &egui::FullOutput, wanted: &str) -> Option<egui::Pos2> {
        fn find(shape: &egui::Shape, wanted: &str) -> Option<egui::Pos2> {
            match shape {
                egui::Shape::Text(text) if text.galley.text() == wanted => {
                    Some(text.pos + text.galley.rect.center().to_vec2())
                }
                egui::Shape::Vec(items) => items.iter().find_map(|s| find(s, wanted)),
                _ => None,
            }
        }
        frame.shapes.iter().find_map(|s| find(&s.shape, wanted))
    }

    fn click(
        ctx: &egui::Context,
        journal: &mut JournalUi,
        c: Comparison,
        frame: &egui::FullOutput,
        label: &str,
        time: &mut f64,
    ) -> egui::FullOutput {
        let pos =
            find_text(frame, label).unwrap_or_else(|| panic!("Missing rendered control: {label}"));
        *time += 0.025;
        let _ = draw(
            ctx,
            journal,
            c,
            *time,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        *time += 0.025;
        let _ = draw(
            ctx,
            journal,
            c,
            *time,
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        *time += 0.3;
        draw(ctx, journal, c, *time, vec![])
    }

    #[test]
    fn native_copy_emits_only_the_redacted_report() {
        let values = "70 70 70 70 70 70 70 70 70 70";
        let c = compare(values, values, values, true, false).unwrap();
        let journal = JournalUi::default();
        let session = journal.session(c).unwrap();
        let ctx = egui::Context::default();
        let frame = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| JournalUi::copy(ui, &[session]).unwrap());
        });
        let expected = redacted_report(&[session]).unwrap();
        assert!(frame.platform_output.commands.iter().any(
            |command| matches!(command, egui::OutputCommand::CopyText(text) if text == &expected)
        ));
    }

    #[test]
    fn native_opt_in_save_and_confirmed_clear_from_rendered_controls() {
        let root = std::env::temp_dir().join(format!(
            "routerune-native-journal-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        let store = Journal::from_data_root(root).unwrap();
        let mut ui = JournalUi {
            test_store: Some(store.clone()),
            ..Default::default()
        };
        let samples = "70 70 70 70 70 70 70 70 70 70";
        let c = compare(samples, samples, samples, true, false).unwrap();
        let ctx = egui::Context::default();
        let mut time = 0.1;
        let _ = draw(&ctx, &mut ui, c, 0.0, vec![]);
        let frame = draw(&ctx, &mut ui, c, time, vec![]);
        assert!(find_text(&frame, "Save locally").is_some());
        assert!(store.load().unwrap().is_empty(), "rendering must not save");
        assert!(!ui.current_saved());
        let frame = click(&ctx, &mut ui, c, &frame, "Save locally", &mut time);
        assert!(ui.current_saved());
        assert!(!ui.has_pending_paste());
        ui.portable_text = "partial unsaved portable paste".into();
        assert!(ui.has_pending_paste());
        ui.discard_pending_paste();
        assert!(!ui.has_pending_paste());
        assert_eq!(store.load().unwrap().len(), 1);
        assert_eq!(store.load().unwrap().len(), 1);
        assert!(
            find_text(&frame, "Saved locally").is_some(),
            "{:?}",
            ui.notice
        );
        let frame = click(
            &ctx,
            &mut ui,
            c,
            &frame,
            "Saved local comparisons",
            &mut time,
        );
        let frame = click(&ctx, &mut ui, c, &frame, "Clear saved history", &mut time);
        assert_eq!(store.load().unwrap().len(), 1, "confirmation is required");
        let added = Session::now(
            sample_comparison(),
            GameTag::Valorant,
            RegionTag::AsiaPacific,
        )
        .unwrap();
        store.save(added).unwrap();
        let frame = click(
            &ctx,
            &mut ui,
            c,
            &frame,
            "Delete all saved comparisons",
            &mut time,
        );
        assert_eq!(
            store.load().unwrap().len(),
            2,
            "stale clear cannot delete new entries"
        );
        assert!(!ui.loaded && ui.notice.contains("changed"));
        let frame = click(&ctx, &mut ui, c, &frame, "Load saved history", &mut time);
        let frame = click(&ctx, &mut ui, c, &frame, "Clear saved history", &mut time);
        let frame = click(
            &ctx,
            &mut ui,
            c,
            &frame,
            "Delete all saved comparisons",
            &mut time,
        );
        assert!(store.load().unwrap().is_empty());
        assert!(find_text(&frame, "Local comparisons deleted.").is_some());
    }
    pub(super) fn sample_comparison() -> Comparison {
        compare(
            "80 80 80 80 80 80 80 80 80 120",
            "60 60 60 60 60 60 60 60 60 100",
            "82 82 82 82 82 82 82 82 82 130",
            true,
            false,
        )
        .unwrap()
    }
    #[test]
    fn three_round_chart_uses_actual_values_and_one_zero_based_scale() {
        let comparison = sample_comparison();
        assert_eq!(chart_scale(comparison), 130);
        for width in [320.0, 390.0] {
            let ctx = egui::Context::default();
            let frame = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 700.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| session_chart(ui, comparison));
                },
            );
            for label in [
                "Latency · 0–130 ms (this session only)",
                "Direct before · 10 readings",
                "Median 80.0 ms",
                "P95 120 ms",
                "Tunnel · 10 readings",
                "Median 60.0 ms",
                "P95 100 ms",
                "Direct after · 10 readings",
                "Median 82.0 ms",
                "P95 130 ms",
            ] {
                assert!(
                    find_text(&frame, label).is_some(),
                    "missing {label} at {width}"
                );
            }
            let bars: Vec<_> = frame
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Rect(r)
                        if r.rect.height() == 6.0 && (r.fill == MINT || r.fill == MUTED) =>
                    {
                        Some(r.rect.width())
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(bars.len(), 6);
            assert!((bars[0] / bars[5] - 80.0 / 130.0).abs() < 0.001);
            assert!((bars[3] / bars[5] - 100.0 / 130.0).abs() < 0.001);
        }
    }
    fn paired_fixture() -> Vec<Session> {
        let first = sample_comparison();
        let second = compare(
            "90 90 90 90 90 90 90 90 90 160",
            "65 65 65 65 65 65 65 65 65 140",
            "91 91 91 91 91 91 91 91 91 170",
            true,
            true,
        )
        .unwrap();
        vec![
            Session::now(first, GameTag::CounterStrike2, RegionTag::EuropeWest).unwrap(),
            Session::now(second, GameTag::CounterStrike2, RegionTag::EuropeWest).unwrap(),
            Session::now(second, GameTag::LeagueOfLegends, RegionTag::EuropeWest).unwrap(),
            Session::now(second, GameTag::CounterStrike2, RegionTag::AsiaPacific).unwrap(),
            Session::now(second, GameTag::Private, RegionTag::EuropeWest).unwrap(),
            Session::now(second, GameTag::CounterStrike2, RegionTag::Other).unwrap(),
        ]
    }

    #[test]
    fn pair_requires_distinct_valid_records_matching_named_tags_and_counts() {
        let sessions = paired_fixture();
        let a = (0, sessions[0]);
        let b = (1, sessions[1]);
        assert!(pair_eligible(a, b));
        assert!(pair_eligible(b, a));
        assert!(!pair_eligible(a, a));
        assert!(!pair_eligible(a, (7, sessions[0])), "exact duplicate row");
        for (i, session) in sessions.iter().copied().enumerate().skip(2) {
            assert!(!pair_eligible(a, (i, session)));
        }
        let eleven = "90 90 90 90 90 90 90 90 90 90 90";
        let wrong_count = Session::now(
            compare(eleven, eleven, eleven, true, false).unwrap(),
            GameTag::CounterStrike2,
            RegionTag::EuropeWest,
        )
        .unwrap();
        assert!(!pair_eligible(a, (9, wrong_count)));
        let x = Session::now(sample_comparison(), GameTag::Other, RegionTag::EuropeWest).unwrap();
        let y = Session::now(
            sessions[1].comparison().unwrap(),
            GameTag::Other,
            RegionTag::EuropeWest,
        )
        .unwrap();
        assert!(!pair_eligible((0, x), (1, y)));
        let x = Session::now(
            sample_comparison(),
            GameTag::CounterStrike2,
            RegionTag::Private,
        )
        .unwrap();
        let y = Session::now(
            sessions[1].comparison().unwrap(),
            GameTag::CounterStrike2,
            RegionTag::Private,
        )
        .unwrap();
        assert!(!pair_eligible((0, x), (1, y)));
        let mut pair = PairedReview {
            first: Some(a),
            second: Some(b),
        };
        pair.revalidate(&[b]);
        assert!(pair.first.is_none() && pair.second.is_none());
        pair.first = Some(a);
        pair.second = Some(b);
        pair.revalidate(&[(0, sessions[1]), b]);
        assert!(
            pair.first.is_none() && pair.second.is_none(),
            "changed exact indexed record invalidates review"
        );
    }

    #[test]
    fn shared_pair_chart_uses_exact_bars_without_cross_run_verdict() {
        let sessions = paired_fixture();
        let a = (0, sessions[0]);
        let b = (1, sessions[1]);
        let first = a.1.comparison().unwrap();
        let second = b.1.comparison().unwrap();
        for width in [320.0, 390.0] {
            let ctx = egui::Context::default();
            let frame = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 1500.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default()
                        .show(ctx, |ui| pair_charts(ui, a, first, b, second));
                },
            );
            for label in [
                "Shared chart scale · 0–170 ms",
                "RUN A · #1",
                "RUN B · #2",
                "This run: Lower in sample",
                "This run: Connection problem",
                "Median 80.0 ms",
                "P95 120 ms",
                "Median 65.0 ms",
                "P95 170 ms",
                "Direct before · 10 readings",
                "Tunnel · 10 readings",
                "Direct after · 10 readings",
            ] {
                assert!(
                    find_text(&frame, label).is_some(),
                    "missing {label} at {width}"
                );
            }
            let bars: Vec<_> = frame
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Rect(r)
                        if r.rect.height() == 6.0 && (r.fill == MINT || r.fill == MUTED) =>
                    {
                        Some(r.rect.width())
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(bars.len(), 12);
            assert!((bars[0] / bars[11] - 80.0 / 170.0).abs() < 0.001);
            assert!((bars[8] / bars[11] - 65.0 / 170.0).abs() < 0.001);
            assert!(!frame
                .platform_output
                .commands
                .iter()
                .any(|command| matches!(command, egui::OutputCommand::CopyText(_))));
        }
    }

    #[test]
    fn actual_compact_pair_controls_require_two_explicit_clicks_and_clear_without_side_effects() {
        let sessions = paired_fixture();
        let visible: Vec<_> = sessions.iter().copied().enumerate().collect();
        for size in [egui::vec2(320.0, 430.0), egui::vec2(390.0, 560.0)] {
            let ctx = egui::Context::default();
            ctx.style_mut(|style| style.animation_time = 0.0);
            let mut review = PairedReview::default();
            let draw = |review: &mut PairedReview, events| {
                ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            egui::ScrollArea::vertical().show(ui, |ui| review.render(ui, &visible));
                        });
                    },
                )
            };
            let click = |review: &mut PairedReview, frame: &egui::FullOutput, label: &str| {
                let pos = find_text(frame, label).unwrap_or_else(|| panic!("Missing {label}"));
                assert!(
                    pos.x > 0.0 && pos.x < size.x && pos.y > 0.0 && pos.y < size.y,
                    "{label} {pos:?}"
                );
                for pressed in [true, false] {
                    let _ = draw(
                        review,
                        vec![
                            egui::Event::PointerMoved(pos),
                            egui::Event::PointerButton {
                                pos,
                                button: egui::PointerButton::Primary,
                                pressed,
                                modifiers: egui::Modifiers::NONE,
                            },
                        ],
                    );
                }
                draw(review, vec![])
            };
            let _ = draw(&mut review, vec![]);
            let frame = draw(&mut review, vec![]);
            let frame = click(&mut review, &frame, "Review two saved runs");
            assert!(review.first.is_none());
            let label_a = format!("A #1 · {}", sessions[0].date().unwrap());
            let label_b = format!("B #2 · {}", sessions[1].date().unwrap());
            assert!(
                find_text(&frame, &format!("A #3 · {}", sessions[2].date().unwrap())).is_none()
            );
            let frame = click(&mut review, &frame, &label_a);
            assert_eq!(review.first, Some((0, sessions[0])));
            assert!(review.second.is_none());
            assert!(find_text(&frame, "Shared chart scale · 0–170 ms").is_none());
            let frame = click(&mut review, &frame, &label_b);
            assert_eq!(review.second, Some((1, sessions[1])));
            assert!(find_text(&frame, "Shared chart scale · 0–170 ms").is_some());
            assert!(!frame
                .platform_output
                .commands
                .iter()
                .any(|command| matches!(command, egui::OutputCommand::CopyText(_))));
            let _ = click(&mut review, &frame, "Clear paired review");
            assert!(review.first.is_none() && review.second.is_none());
            assert_eq!(
                visible,
                sessions.iter().copied().enumerate().collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn paired_selection_invalidates_on_actual_refresh_filter_save_and_delete() {
        let root = std::env::temp_dir().join(format!(
            "routerune-paired-review-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        let store = Journal::from_data_root(root).unwrap();
        let fixtures = paired_fixture();
        store.save(fixtures[0]).unwrap();
        let saved = store.save(fixtures[1]).unwrap();
        let mut model = JournalUi {
            test_store: Some(store.clone()),
            sessions: saved.clone(),
            loaded: true,
            ..Default::default()
        };
        let set_pair = |model: &mut JournalUi, offset: usize| {
            model.paired_review.first = Some((offset, model.sessions[offset]));
            model.paired_review.second = Some((offset + 1, model.sessions[offset + 1]));
            assert!(pair_eligible(
                model.paired_review.first.unwrap(),
                model.paired_review.second.unwrap()
            ));
        };
        set_pair(&mut model, 0);
        let c = sample_comparison();
        let ctx = egui::Context::default();
        let mut time = 0.1;
        let _ = draw(&ctx, &mut model, c, 0.0, vec![]);
        let frame = draw(&ctx, &mut model, c, time, vec![]);
        let frame = click(
            &ctx,
            &mut model,
            c,
            &frame,
            "Saved local comparisons",
            &mut time,
        );
        let frame = click(
            &ctx,
            &mut model,
            c,
            &frame,
            "Refresh saved history",
            &mut time,
        );
        assert!(model.paired_review.first.is_none());
        assert_eq!(store.load().unwrap(), saved);
        set_pair(&mut model, 0);
        let frame = click(&ctx, &mut model, c, &frame, "All games", &mut time);
        let frame = click(&ctx, &mut model, c, &frame, "Counter-Strike 2", &mut time);
        assert!(
            model.paired_review.first.is_none(),
            "filter change even if pair still visible"
        );
        assert_eq!(store.load().unwrap(), saved);
        set_pair(&mut model, 0);
        let _ = click(&ctx, &mut model, c, &frame, "Save locally", &mut time);
        assert!(model.paired_review.first.is_none());
        assert_eq!(store.load().unwrap()[1..], saved);
        set_pair(&mut model, 1);
        model.review_entry_deletion(0);
        model.confirm_entry_deletion();
        assert!(model.paired_review.first.is_none() && model.paired_review.second.is_none());
        assert_eq!(
            store.load().unwrap(),
            saved,
            "unrelated mutation retains both saved runs"
        );
    }

    #[test]
    fn actual_journal_filters_match_coarse_tags_and_preserve_stored_sessions() {
        let c = sample_comparison();
        let sessions = vec![
            Session::now(c, GameTag::CounterStrike2, RegionTag::EuropeWest).unwrap(),
            Session::now(c, GameTag::CounterStrike2, RegionTag::AsiaPacific).unwrap(),
            Session::now(c, GameTag::LeagueOfLegends, RegionTag::EuropeWest).unwrap(),
        ];
        let mut ui = JournalUi {
            sessions: sessions.clone(),
            loaded: true,
            ..Default::default()
        };
        let ctx = egui::Context::default();
        let mut time = 0.1;
        let _ = draw(&ctx, &mut ui, c, 0.0, vec![]);
        let frame = draw(&ctx, &mut ui, c, time, vec![]);
        let frame = click(
            &ctx,
            &mut ui,
            c,
            &frame,
            "Saved local comparisons",
            &mut time,
        );
        assert!(find_text(&frame, "Showing 3 of 3 saved comparisons").is_some());
        let frame = click(&ctx, &mut ui, c, &frame, "All games", &mut time);
        let frame = click(&ctx, &mut ui, c, &frame, "Counter-Strike 2", &mut time);
        assert_eq!(ui.filter_game, Some(GameTag::CounterStrike2));
        assert_eq!(ui.visible_sessions().len(), 2);
        assert!(find_text(&frame, "Showing 2 of 3 saved comparisons").is_some());
        let frame = click(&ctx, &mut ui, c, &frame, "All regions", &mut time);
        let frame = click(&ctx, &mut ui, c, &frame, "Europe West", &mut time);
        assert_eq!(ui.filter_region, Some(RegionTag::EuropeWest));
        assert_eq!(ui.visible_sessions(), vec![(0, sessions[0])]);
        assert!(find_text(&frame, "Showing 1 of 3 saved comparisons").is_some());
        let frame = click(
            &ctx,
            &mut ui,
            c,
            &frame,
            "Copy visible redacted reports",
            &mut time,
        );
        assert_eq!(ui.notice, "Filtered redacted reports copied to clipboard.");
        assert!(find_text(&frame, "Filtered redacted reports copied to clipboard.").is_some());
        assert_eq!(ui.sessions, sessions);
        ui.filter_region = Some(RegionTag::NorthAmerica);
        time += 0.3;
        let frame = draw(&ctx, &mut ui, c, time, vec![]);
        assert!(find_text(&frame, "No saved comparisons match these filters.").is_some());
        assert!(find_text(&frame, "Copy visible redacted reports").is_none());
        let frame = click(&ctx, &mut ui, c, &frame, "Reset filters", &mut time);
        assert_eq!(ui.filter_game, None);
        assert_eq!(ui.filter_region, None);
        assert!(find_text(&frame, "Showing 3 of 3 saved comparisons").is_some());
        assert_eq!(ui.sessions, sessions);
    }
    #[test]
    fn actual_portable_clipboard_paste_review_and_confirmed_merge() {
        let root = std::env::temp_dir().join(format!(
            "routerune-native-portable-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        let store = Journal::from_data_root(root).unwrap();
        let first =
            Session::now(sample_comparison(), GameTag::Private, RegionTag::Private).unwrap();
        let samples = "70 70 70 70 70 70 70 70 70 70";
        let other = Session::now(
            compare(samples, samples, samples, true, false).unwrap(),
            GameTag::CounterStrike2,
            RegionTag::EuropeWest,
        )
        .unwrap();
        store.save(first).unwrap();
        let mut model = JournalUi {
            test_store: Some(store.clone()),
            ..Default::default()
        };
        let ctx = egui::Context::default();
        let mut time = 0.0;
        let draw_portable = |ctx: &egui::Context, model: &mut JournalUi, time: f64, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(390.0, 1200.0),
                    )),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| model.portable(ui));
                },
            )
        };
        let click_portable =
            |model: &mut JournalUi, frame: &egui::FullOutput, label: &str, time: &mut f64| {
                let pos = find_text(frame, label)
                    .unwrap_or_else(|| panic!("Missing rendered portable control: {label}"));
                let button = |pressed| egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                };
                *time += 0.025;
                let _ = draw_portable(
                    &ctx,
                    model,
                    *time,
                    vec![egui::Event::PointerMoved(pos), button(true)],
                );
                *time += 0.025;
                let released = draw_portable(&ctx, model, *time, vec![button(false)]);
                *time += 0.3;
                let settled = draw_portable(&ctx, model, *time, vec![]);
                (settled, released)
            };
        let _ = draw_portable(&ctx, &mut model, time, vec![]);
        time += 0.3;
        let frame = draw_portable(&ctx, &mut model, time, vec![]);
        let (frame, _) = click_portable(
            &mut model,
            &frame,
            "Portable journal backup / restore",
            &mut time,
        );
        let (frame, copied) =
            click_portable(&mut model, &frame, "Copy portable journal JSON", &mut time);
        let expected = portable_json(&[first]).unwrap();
        assert!(copied.platform_output.commands.iter().any(
            |command| matches!(command, egui::OutputCommand::CopyText(text) if text == &expected)
        ));
        let pasted = portable_json(&[first, other, other]).unwrap();
        let _ = click_portable(
            &mut model,
            &frame,
            "Paste a copied RouteRune portable journal",
            &mut time,
        );
        time += 0.3;
        let frame = draw_portable(
            &ctx,
            &mut model,
            time,
            vec![egui::Event::Paste(pasted.clone())],
        );
        assert_eq!(model.portable_text, pasted);
        let (frame, _) = click_portable(&mut model, &frame, "Review portable JSON", &mut time);
        assert!(find_text(&frame, "1 existing · 1 new · 2 duplicates skipped").is_some());
        assert_eq!(store.load().unwrap(), vec![first]);
        let (frame, _) = click_portable(&mut model, &frame, "Merge portable journal", &mut time);
        assert_eq!(store.load().unwrap(), vec![first], "confirmation required");
        let (frame, _) = click_portable(&mut model, &frame, "Preview new comparisons", &mut time);
        assert!(find_text(&frame, &other.summary().unwrap()).is_some());
        let (frame, _) = click_portable(
            &mut model,
            &frame,
            "These are my authorized manual observations; append the new comparisons.",
            &mut time,
        );
        assert!(model.portable_confirmed);
        let (frame, _) = click_portable(&mut model, &frame, "Merge portable journal", &mut time);
        assert!(find_text(
            &frame,
            "Portable comparisons appended. Existing entries retained."
        )
        .is_some());
        let merged = store.load().unwrap();
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0], first);
        assert_eq!(merged[1].comparison().unwrap(), other.comparison().unwrap());
        assert_eq!(merged[1].game, other.game);
        assert_eq!(merged[1].region, other.region);
        assert_eq!(merged[1].date(), other.date());
        assert!(
            model.portable_text.is_empty()
                && model.portable_review.is_none()
                && !model.portable_confirmed
        );
    }
    #[test]
    fn actual_entry_delete_confirm_cancel_stale_and_current_marker_preserve_other_records() {
        let root = std::env::temp_dir().join(format!(
            "routerune-native-entry-deletion-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        let store = Journal::from_data_root(root).unwrap();
        let old = Session::now(
            sample_comparison(),
            GameTag::CounterStrike2,
            RegionTag::EuropeWest,
        )
        .unwrap();
        store.save(old).unwrap();
        let c = sample_comparison();
        let mut model = JournalUi {
            test_store: Some(store.clone()),
            ..Default::default()
        };
        let ctx = egui::Context::default();
        let mut time = 0.1;
        let _ = draw(&ctx, &mut model, c, 0.0, vec![]);
        let f = draw(&ctx, &mut model, c, time, vec![]);
        let f = click(&ctx, &mut model, c, &f, "Save locally", &mut time);
        let current = store.load().unwrap()[0];
        assert_ne!(old, current);
        assert!(model.current_saved());
        let f = click(
            &ctx,
            &mut model,
            c,
            &f,
            "Saved local comparisons",
            &mut time,
        );
        let f = click(&ctx, &mut model, c, &f, "Remove entry #2", &mut time);
        assert_eq!(
            store.load().unwrap(),
            vec![current, old],
            "review cannot delete"
        );
        let f = click(&ctx, &mut model, c, &f, "Cancel entry deletion", &mut time);
        assert_eq!(store.load().unwrap(), vec![current, old]);
        assert!(model.delete_review.is_none());
        let f = click(&ctx, &mut model, c, &f, "Remove entry #2", &mut time);
        let added = Session::now(c, GameTag::Valorant, RegionTag::AsiaPacific).unwrap();
        store.save(added).unwrap();
        let f = click(
            &ctx,
            &mut model,
            c,
            &f,
            "Confirm delete this entry",
            &mut time,
        );
        assert_eq!(
            store.load().unwrap(),
            vec![added, current, old],
            "stale confirmation cannot delete any row"
        );
        assert!(!model.loaded && model.notice.contains("changed") && model.delete_review.is_none());
        let _ = click(&ctx, &mut model, c, &f, "Load saved history", &mut time);
        model.filter_game = Some(GameTag::CounterStrike2);
        time += 0.3;
        let f = draw(&ctx, &mut model, c, time, vec![]);
        assert!(find_text(&f, "Remove entry #3").is_some());
        assert!(
            find_text(&f, "Remove entry #1").is_none()
                && find_text(&f, "Remove entry #2").is_none()
        );
        let f = click(&ctx, &mut model, c, &f, "Remove entry #3", &mut time);
        let f = click(&ctx, &mut model, c, &f, "Reset filters", &mut time);
        assert!(
            model.delete_review.is_none() && store.load().unwrap() == vec![added, current, old]
        );
        let f = click(&ctx, &mut model, c, &f, "Remove entry #3", &mut time);
        let f = click(
            &ctx,
            &mut model,
            c,
            &f,
            "Confirm delete this entry",
            &mut time,
        );
        assert_eq!(store.load().unwrap(), vec![added, current]);
        assert!(
            model.current_saved(),
            "unrelated deletion keeps current saved marker"
        );
        let f = click(&ctx, &mut model, c, &f, "Remove entry #2", &mut time);
        let f = click(
            &ctx,
            &mut model,
            c,
            &f,
            "Confirm delete this entry",
            &mut time,
        );
        assert_eq!(store.load().unwrap(), vec![added]);
        assert!(
            !model.current_saved(),
            "deleting exact current summary permits user to save draft again"
        );
        assert!(find_text(&f, "Save locally").is_some());
    }
}
