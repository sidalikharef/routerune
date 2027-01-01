use eframe::egui::{self, Color32, RichText};
use routerune_desktop_native::relay_workspace::{
    self as local, MeasurementRound, ReviewRow, SessionGuard, SessionPin,
};
use routerune_desktop_native::Action;
use routerune_route_directory::{
    Assessment, DecisionReason, Directory, EvidenceRejection, Region, Relay, ScoreBreakdown,
    Selection,
};
use std::{
    collections::HashMap,
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
const MUTED: Color32 = Color32::from_rgb(155, 171, 190);
#[derive(Clone, PartialEq, Eq)]
enum Choice {
    Direct,
    Manual,
    Relay(String),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlanReadiness {
    InvalidGame,
    UnauthorizedRelay,
    DirectOnly,
    InvalidHelperId,
    ConfigUnreviewed,
    Ready,
}
impl PlanReadiness {
    pub(crate) fn allows_preview(self, action: Action) -> bool {
        match action {
            Action::Connect => self == Self::Ready,
            // Disconnect is an offline intention preview. It never reads a
            // profile config and must not require a reviewed connect config.
            Action::Disconnect => matches!(self, Self::ConfigUnreviewed | Self::Ready),
        }
    }
    fn allows_pin(self) -> bool {
        matches!(self, Self::DirectOnly | Self::Ready)
    }
    fn guidance(self) -> &'static str {
        match self {
            Self::InvalidGame => "Choose a valid lowercase game ID.",
            Self::UnauthorizedRelay => "Select an explicitly authorized relay for this game.",
            Self::DirectOnly => "Direct plan can be pinned. No helper preview is needed.",
            Self::InvalidHelperId => "Enter a valid helper ID (1–10 lowercase letters or digits).",
            Self::ConfigUnreviewed => "Choose and explicitly review the matching local configuration. On Linux, disconnect preview needs only the valid helper ID.",
            Self::Ready => "Ready to pin this plan. Linux dry-run also requires an explicitly reviewed trusted helper executable; contents and connectivity are not verified.",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PinOutcome {
    Pinned,
    ConfigUnavailable,
    Blocked,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum GamePreset {
    Cs2,
    League,
    Custom,
}
struct StagedMeasurement {
    // Exact in-memory review binding only. No path, target or relay data is
    // copied into diagnostics/reports, or written to disk by this review.
    path: String,
    game: String,
    region: Option<Region>,
    authorized: Vec<Relay>,
    round: MeasurementRound,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ManifestCounts {
    total: usize,
    visible: usize,
    approved: usize,
    hidden_approved: usize,
}
pub struct RelayUi {
    game_preset: GamePreset,
    custom_game: String,
    region: Option<Region>,
    choice: Choice,
    manifest_path: String,
    rows: Vec<ReviewRow>,
    manifest_search: String,
    manifest_region: Option<Region>,
    manifest_list_epoch: u64,
    manifest_summary: Option<String>,
    confirm_revoke: bool,
    directories: HashMap<String, Directory>,
    measurements_path: String,
    measurements_consent: bool,
    staged_measurement: Option<StagedMeasurement>,
    round: Option<MeasurementRound>,
    assessment: Option<Assessment>,
    session: SessionGuard,
    notice: String,
    config_confirmed: bool,
}
impl Default for RelayUi {
    fn default() -> Self {
        Self {
            game_preset: GamePreset::Cs2,
            custom_game: String::new(),
            region: None,
            choice: Choice::Direct,
            manifest_path: String::new(),
            rows: Vec::new(),
            manifest_search: String::new(),
            manifest_region: None,
            manifest_list_epoch: 0,
            manifest_summary: None,
            confirm_revoke: false,
            directories: HashMap::new(),
            measurements_path: String::new(),
            measurements_consent: false,
            staged_measurement: None,
            round: None,
            assessment: None,
            session: SessionGuard::default(),
            notice: String::new(),
            config_confirmed: false,
        }
    }
}
impl RelayUi {
    fn game(&self) -> String {
        match self.game_preset {
            GamePreset::Cs2 => "cs2".into(),
            GamePreset::League => "league-of-legends".into(),
            GamePreset::Custom => self.custom_game.clone(),
        }
    }
    fn clear_choice(&mut self, helper_id: &mut String, config: &mut String) {
        self.choice = Choice::Direct;
        helper_id.clear();
        config.clear();
        self.config_confirmed = false;
    }
    fn choose(&mut self, choice: Choice, helper_id: &mut String, config: &mut String) {
        if self.choice == choice {
            return;
        }
        helper_id.clear();
        config.clear();
        self.config_confirmed = false;
        if let Choice::Relay(id) = &choice {
            if routerune_desktop_native::valid_relay_id(id) {
                *helper_id = id.clone();
            }
        }
        self.choice = choice;
    }
    fn reset_manifest_filters(&mut self) {
        self.manifest_search.clear();
        self.manifest_region = None;
        self.manifest_list_epoch = self.manifest_list_epoch.wrapping_add(1);
    }

    fn clear_draft_approvals(&mut self) {
        for row in &mut self.rows {
            row.approved = false;
        }
    }

    fn visible_manifest_rows(&self) -> Vec<usize> {
        let query = self.manifest_search.trim().to_ascii_lowercase();
        self.rows
            .iter()
            .enumerate()
            .filter(|(_, row)| {
                self.manifest_region
                    .is_none_or(|region| row.relay.region == region)
                    && (query.is_empty()
                        || row.relay.id.contains(&query)
                        || row.relay.provider.contains(&query)
                        || row.relay.profile.contains(&query)
                        || local::region_name(row.relay.region)
                            .to_ascii_lowercase()
                            .contains(&query))
            })
            .map(|(index, _)| index)
            .collect()
    }

    fn manifest_counts(&self) -> ManifestCounts {
        let visible = self.visible_manifest_rows();
        let approved = self.rows.iter().filter(|row| row.approved).count();
        let visible_approved = visible
            .iter()
            .filter(|&&index| self.rows[index].approved)
            .count();
        ManifestCounts {
            total: self.rows.len(),
            visible: visible.len(),
            approved,
            hidden_approved: approved - visible_approved,
        }
    }

    fn render_manifest_review(
        &mut self,
        ui: &mut egui::Ui,
        authorization_locked: bool,
        helper_id: &mut String,
        config: &mut String,
    ) -> bool {
        let game = self.game();
        let mut imported = false;
        ui.label("Syntax validity is not authorization. Review exact metadata; approve only relays with provider permission and independently verified local profiles.");
        ui.label("Search staged relays (local)");
        let search = ui.add(
            egui::TextEdit::singleline(&mut self.manifest_search)
                .desired_width(ui.available_width())
                .char_limit(64)
                .hint_text("Relay ID / provider / profile"),
        );
        let old_region = self.manifest_region;
        ui.label("Filter staged region");
        egui::ComboBox::from_id_salt("review-manifest-region")
            .width((ui.available_width() - 20.0).max(70.0))
            .selected_text(
                self.manifest_region
                    .map(local::region_name)
                    .unwrap_or("All staged regions"),
            )
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut self.manifest_region, None, "All staged regions");
                for region in local::REGIONS {
                    ui.selectable_value(
                        &mut self.manifest_region,
                        Some(region),
                        local::region_name(region),
                    );
                }
            });
        if search.changed() || old_region != self.manifest_region {
            self.manifest_list_epoch = self.manifest_list_epoch.wrapping_add(1);
        }
        if ui
            .add_enabled(
                !self.manifest_search.is_empty() || self.manifest_region.is_some(),
                egui::Button::new("Show all staged rows"),
            )
            .clicked()
        {
            self.reset_manifest_filters();
        }
        let visible = self.visible_manifest_rows();
        if visible.is_empty() {
            ui.label("No staged rows match these filters.");
        } else {
            egui::ScrollArea::vertical()
                .id_salt(("bounded-manifest-review", self.manifest_list_epoch))
                .max_height(180.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    for index in visible {
                        let row = &mut self.rows[index];
                        // Stable row identity survives filter changes.
                        ui.push_id(("manifest-row", index), |ui| {
                            ui.group(|ui| {
                                ui.label(
                                    RichText::new(format!(
                                        "{} · {} · {}",
                                        row.relay.id,
                                        row.relay.provider,
                                        local::region_name(row.relay.region)
                                    ))
                                    .strong(),
                                );
                                ui.label(format!(
                                    "Private probe: {} · Profile: {}",
                                    row.relay.probe, row.relay.profile
                                ));
                                ui.checkbox(
                                    &mut row.approved,
                                    format!(
                                        "I authorize {} for {game} and verified its local profile",
                                        row.relay.id
                                    ),
                                );
                            });
                        });
                    }
                });
        }
        // Summary and the final import decision are outside the scrolling
        // list: a filter never changes consent or conceals the total import.
        let counts = self.manifest_counts();
        ui.label(
            RichText::new(format!(
                "Showing {} of {} staged rows",
                counts.visible, counts.total
            ))
            .strong()
            .color(crate::PAPER),
        );
        ui.label(
            RichText::new(format!(
                "{} approved total · {} outside filter",
                counts.approved, counts.hidden_approved
            ))
            .strong()
            .color(if counts.hidden_approved > 0 {
                crate::WARN
            } else {
                crate::PAPER
            }),
        );
        if counts.hidden_approved > 0 {
            ui.label(RichText::new("Show all staged rows to review approvals outside the current filter before importing.").small().color(crate::WARN));
        }
        if ui
            .add_enabled(
                counts.approved > 0,
                egui::Button::new("Clear draft approvals"),
            )
            .clicked()
        {
            self.clear_draft_approvals();
            self.notice =
                "Draft approvals cleared. Existing imported authorization and plan unchanged."
                    .into();
        }
        ui.label(
            RichText::new("Clearing draft approvals does not revoke imported authorization.")
                .small()
                .color(MUTED),
        );
        let replacement_locked = self.replacement_locked(authorization_locked);
        if replacement_locked {
            ui.label(RichText::new("Refresh local status (within 60 seconds) and resolve active, busy or uncertain tunnel state before replacing existing authorization. Staging is review-only.").small().color(MUTED));
        }
        let counts = self.manifest_counts();
        if ui
            .add_enabled(
                local::game_id_valid(&game)
                    && !replacement_locked
                    && counts.approved > 0
                    && counts.hidden_approved == 0,
                egui::Button::new("Import reviewed relays"),
            )
            .clicked()
        {
            imported = self.import_staged(authorization_locked, helper_id, config);
        }
        imported
    }
    fn stage_result(&mut self, result: Result<Vec<ReviewRow>, String>) {
        // A file review is never an authorization change. A failed review
        // discards only the staged rows, not existing imports or plans.
        self.rows.clear();
        self.reset_manifest_filters();
        self.confirm_revoke = false;
        match result {
            Ok(mut rows) => {
                for row in &mut rows {
                    row.approved = false;
                }
                self.manifest_summary = Some(local::manifest_summary(&rows));
                self.rows = rows;
                self.notice =
                    "Review the staged metadata; previous authorizations and plan are unchanged."
                        .into();
            }
            Err(error) => {
                self.manifest_summary = Some(error);
                self.notice =
                    "No staged rows. Previous authorizations and plan are unchanged.".into();
            }
        }
    }
    fn replacement_locked(&self, authorization_locked: bool) -> bool {
        authorization_locked
            && (self.directories.contains_key(&self.game()) || self.choice != Choice::Direct)
    }
    fn import_staged(
        &mut self,
        authorization_locked: bool,
        helper_id: &mut String,
        config: &mut String,
    ) -> bool {
        if self.session.active().is_some() || self.replacement_locked(authorization_locked) {
            self.notice = "End the pinned plan and resolve active, busy or uncertain tunnel status before replacing authorization.".into();
            return false;
        }
        if self.manifest_counts().hidden_approved > 0 {
            self.notice = "Show all staged rows to review hidden approvals before importing. Existing authorization and plan retained.".into();
            return false;
        }
        let game = self.game();
        match local::import_reviewed(&self.rows, &game) {
            Ok(dir) => {
                let count = dir.relays_for(&game).count();
                self.directories.insert(game, dir);
                self.clear_choice(helper_id, config);
                self.round = None;
                self.assessment = None;
                self.invalidate_measurement_review();
                self.confirm_revoke = false;
                self.notice = format!("Imported {count} explicitly reviewed relay(s) for this game. No route applied; other games unchanged.");
                true
            }
            Err(error) => {
                self.notice = format!("{error} Existing authorization and plan retained.");
                false
            }
        }
    }
    fn revoke_current(
        &mut self,
        authorization_locked: bool,
        helper_id: &mut String,
        config: &mut String,
    ) -> bool {
        if !self.confirm_revoke || authorization_locked || self.session.active().is_some() {
            self.confirm_revoke = false;
            return false;
        }
        self.confirm_revoke = false;
        if self.directories.remove(&self.game()).is_none() {
            return false;
        }
        self.clear_choice(helper_id, config);
        self.round = None;
        self.assessment = None;
        self.invalidate_measurement_review();
        for row in &mut self.rows {
            row.approved = false;
        }
        self.notice =
            "Authorization removed for this game only. No system profile or route changed.".into();
        true
    }
    fn invalidate_measurement_review(&mut self) {
        self.measurements_consent = false;
        self.staged_measurement = None;
    }

    fn authorized_snapshot(&self, game: &str) -> Option<Vec<Relay>> {
        self.directories
            .get(game)
            .map(|directory| directory.relays_for(game).cloned().collect())
    }

    fn stage_measurement(&mut self, locked: bool) {
        if locked
            || self.session.active().is_some()
            || self.measurements_path.is_empty()
            || !self.measurements_consent
        {
            return;
        }
        let game = self.game();
        let Some(authorized) = self.authorized_snapshot(&game) else {
            return;
        };
        if authorized.is_empty() || !local::game_id_valid(&game) {
            return;
        }
        self.staged_measurement = None;
        let result = local::read_local_file(Path::new(&self.measurements_path))
            .and_then(|text| local::parse_round(&text, &game, self.measurements_consent));
        match result {
            Ok(round) => {
                self.staged_measurement = Some(StagedMeasurement {
                    path: self.measurements_path.clone(),
                    game,
                    region: self.region,
                    authorized,
                    round,
                });
                self.notice = "Measurement staged for review. Current imported evidence and plan are unchanged.".into();
            }
            Err(error) => {
                self.invalidate_measurement_review();
                self.notice = format!("{error} Current imported evidence and plan retained.");
            }
        }
    }

    fn stage_matches(&self, stage: &StagedMeasurement) -> bool {
        self.measurements_consent
            && self.measurements_path == stage.path
            && self.game() == stage.game
            && self.region == stage.region
            && self.authorized_snapshot(&stage.game).as_ref() == Some(&stage.authorized)
    }

    fn staged_assessment_at(&self, now: u64) -> Option<Assessment> {
        let stage = self.staged_measurement.as_ref()?;
        if !self.stage_matches(stage) {
            return None;
        }
        self.directories
            .get(&stage.game)
            .map(|dir| stage.round.assess(dir, now, stage.region))
    }

    fn use_staged_measurement(&mut self, locked: bool, now: u64) -> bool {
        if locked || self.session.active().is_some() {
            return false;
        }
        // Re-evaluate at the explicit action. Never copy a staged assessment
        // into the current result unless its review binding and comparable
        // baseline still hold at the current clock.
        let Some(assessment) = self.staged_assessment_at(now) else {
            self.invalidate_measurement_review();
            self.notice = "Measurement review changed. Review the current file again; prior evidence retained.".into();
            return false;
        };
        if assessment.baseline.is_err() {
            self.invalidate_measurement_review();
            self.recompute_at(now);
            self.notice = "Reviewed baseline is no longer eligible. Prior evidence retained and re-evaluated; review fresh observations.".into();
            return false;
        }
        if let Some(stage) = self.staged_measurement.take() {
            self.round = Some(stage.round);
            self.assessment = Some(assessment);
            self.measurements_consent = false;
            self.notice =
                "Reviewed evidence imported. Existing route selection and plan unchanged.".into();
            true
        } else {
            false
        }
    }

    fn clear_imported_measurement(&mut self, locked: bool) {
        if locked || self.session.active().is_some() {
            return;
        }
        self.round = None;
        self.assessment = None;
        self.invalidate_measurement_review();
        self.notice =
            "Imported evidence and staged review cleared. Existing plan unchanged.".into();
    }

    fn render_measurements(&mut self, ui: &mut egui::Ui, locked: bool, clock: &impl Fn() -> u64) {
        ui.collapsing("Local measurement evidence", |ui| {
            ui.label("Import actual authorized same-target RTT results only; no probes run here. Region preference only breaks ties in the measurement policy.");
            if let Some(round) = &self.round {
                ui.label(RichText::new("CURRENT IMPORTED EVIDENCE").strong().color(crate::MINT));
                ui.label(RichText::new(format!("Reported target: {}", round.target_label())).small().color(MUTED));
                ui.label(RichText::new("Current evidence remains separate from a new file draft; it is re-evaluated for freshness.").small().color(MUTED));
                if ui.button("Re-evaluate freshness").clicked() {
                    self.recompute_at(clock());
                }
                if ui.button("Clear imported evidence and review").clicked() {
                    self.clear_imported_measurement(locked);
                }
                ui.separator();
            } else {
                ui.label(RichText::new("No currently imported measurement evidence.").small().color(MUTED));
            }
            ui.label("New local evidence file");
            if ui.add(egui::TextEdit::singleline(&mut self.measurements_path)
                .desired_width(ui.available_width()).hint_text("Authorized measurement JSON path")).changed() {
                self.invalidate_measurement_review();
            }
            if ui.checkbox(&mut self.measurements_consent, "These are actual authorized target measurements for this file.").changed()
                && !self.measurements_consent {
                self.staged_measurement = None;
            }
            let can_stage = !locked && self.measurements_consent && !self.measurements_path.is_empty()
                && self.authorized_snapshot(&self.game()).is_some_and(|rows| !rows.is_empty());
            if ui.add_enabled(can_stage, egui::Button::new("Review measurement file")).clicked() {
                self.stage_measurement(locked);
            }
            // Defensive revalidation also covers a source/authorization change
            // made outside the ordinary text, game or region controls.
            if self.staged_measurement.as_ref().is_some_and(|stage| !self.stage_matches(stage)) {
                self.invalidate_measurement_review();
            }
            if let Some(stage) = &self.staged_measurement {
                ui.separator();
                ui.label(RichText::new("STAGED REVIEW · NOT IMPORTED").strong().color(crate::WARN));
                ui.label(RichText::new(format!("Reviewed target: {}", stage.round.target_label())).small().color(MUTED));
                ui.label(format!("{} supplied candidate observation(s)", stage.round.candidate_count()));
                if let Some(assessment) = self.staged_assessment_at(clock()) {
                    ui.label(RichText::new("Staged baseline eligibility").strong());
                    evidence_result(ui, assessment.baseline);
                    ui.label(format!("{} of {} approved candidates eligible now",
                        assessment.candidates.iter().filter(|candidate| candidate.result.is_ok()).count(),
                        assessment.candidates.len()));
                    ui.label(RichText::new("Only the current imported evidence affects the recommendation. Review does not change a route or plan.").small().color(MUTED));
                    if ui.add_enabled(!locked && assessment.baseline.is_ok(), egui::Button::new("Use reviewed evidence")).clicked() {
                        self.use_staged_measurement(locked, clock());
                    }
                }
                if ui.button("Discard staged evidence").clicked() {
                    self.invalidate_measurement_review();
                    self.notice = "Staged review discarded. Current imported evidence and plan unchanged.".into();
                }
            }
            if !can_stage && !self.measurements_path.is_empty() && !self.directories.contains_key(&self.game()) {
                ui.label(RichText::new("Review and authorize relay metadata for this game before importing measurement evidence.").small().color(MUTED));
            }
        });
    }

    pub(crate) fn support_assessment_at(&self, now: u64) -> Option<Assessment> {
        let game = self.game();
        match (&self.round, self.directories.get(&game)) {
            (Some(round), Some(dir)) => Some(round.assess(dir, now, self.region)),
            _ => None,
        }
    }
    fn recompute_at(&mut self, now: u64) {
        self.assessment = self.support_assessment_at(now);
    }
    fn copy_redacted_evidence_at(&mut self, ui: &egui::Ui, now: u64) {
        // Re-evaluate at the explicit copy action, not from a stale frame.
        self.recompute_at(now);
        self.notice = match self.assessment.as_ref() {
            Some(current) => {
                match routerune_desktop_native::route_report::redacted_route_report(current) {
                    Ok(report) => {
                        ui.ctx().copy_text(report);
                        "Redacted evidence JSON copied. No private identifiers included; no routes changed."
                            .into()
                    }
                    Err(error) => error,
                }
            }
            None => "No current measurement evidence to copy.".into(),
        };
        ui.ctx().request_repaint();
    }
    #[cfg(all(test, not(feature = "tray"), target_os = "linux"))]
    pub(crate) fn fixture_manual_preview_choice(&mut self) {
        self.choice = Choice::Manual;
        self.config_confirmed = true;
    }
    pub(crate) fn plan_readiness(&self, helper_id: &str, config: &str) -> PlanReadiness {
        let game = self.game();
        if !local::game_id_valid(&game) {
            return PlanReadiness::InvalidGame;
        }
        if let Choice::Relay(id) = &self.choice {
            if !self
                .directories
                .get(&game)
                .is_some_and(|directory| directory.relays_for(&game).any(|relay| &relay.id == id))
            {
                return PlanReadiness::UnauthorizedRelay;
            }
        }
        if self.choice == Choice::Direct {
            return PlanReadiness::DirectOnly;
        }
        if !routerune_desktop_native::valid_relay_id(helper_id) {
            return PlanReadiness::InvalidHelperId;
        }
        if config.is_empty() || !self.config_confirmed {
            return PlanReadiness::ConfigUnreviewed;
        }
        PlanReadiness::Ready
    }

    fn pin_reviewed(&mut self, helper_id: &str, config: &str, busy: bool) -> PinOutcome {
        let readiness = self.plan_readiness(helper_id, config);
        if busy || self.session.active().is_some() || !readiness.allows_pin() {
            return PinOutcome::Blocked;
        }
        // Check the already reviewed path only on the explicit pin action.
        // No file contents, queries, probes or background filesystem checks.
        if readiness == PlanReadiness::Ready && !Path::new(config).is_file() {
            self.config_confirmed = false;
            self.notice = "Reviewed configuration is no longer available as a regular file. Review it again before pinning.".into();
            return PinOutcome::ConfigUnavailable;
        }
        let relay = match &self.choice {
            Choice::Relay(id) => Some(id.clone()),
            Choice::Manual => Some("manual operator profile".into()),
            Choice::Direct => None,
        };
        let pin = SessionPin {
            game: self.game(),
            region: self.region,
            relay,
            helper_id: if readiness == PlanReadiness::DirectOnly {
                String::new()
            } else {
                helper_id.to_owned()
            },
            profile_path: if readiness == PlanReadiness::DirectOnly {
                String::new()
            } else {
                config.to_owned()
            },
        };
        if self.session.pin(pin).is_ok() {
            self.notice =
                "Selection pinned for this planned session. No network route applied.".into();
            PinOutcome::Pinned
        } else {
            PinOutcome::Blocked
        }
    }

    fn render_plan_review(
        &mut self,
        ui: &mut egui::Ui,
        helper_id: &str,
        config: &str,
        busy: bool,
    ) -> bool {
        let mut invalidated = false;
        ui.group(|ui| {
            if let Some(pin) = self.session.active() {
                ui.label(RichText::new("PINNED PLAN · NO ROUTE APPLIED").strong().color(crate::MINT));
                ui.label(format!("Game: {}", pin.game));
                ui.label(format!("Preferred region: {}", pin.region.map(local::region_name).unwrap_or("Any region")));
                match pin.relay.as_deref() {
                    None => { ui.label("Selection: Direct / no route applied"); }
                    Some("manual operator profile") => { ui.label("Selection: Manual local profile (unmeasured)"); }
                    Some(relay) => {
                        ui.label(format!("Selection: Authorized relay {relay}"));
                        if let Some(record) = self.directories.get(&pin.game)
                            .and_then(|directory| directory.relays_for(&pin.game).find(|record| record.id == relay)) {
                            ui.label(format!("Selected relay region: {}", local::region_name(record.region)));
                        }
                    }
                }
                if pin.relay.is_some() {
                    ui.label(format!("Pinned helper ID: {}", pin.helper_id));
                    ui.label("Matching configuration association pinned; contents not verified.");
                } else {
                    ui.label("No helper or configuration required for Direct.");
                }
                ui.label(RichText::new("The selection is frozen until you end this local pin. It is not a connected tunnel.").small().color(MUTED));
                if ui.add_enabled(!busy, egui::Button::new("End pinned session")).clicked() {
                    self.session.unpin();
                    self.notice = "Pin released. No routing changes were made.".into();
                }
            } else {
                let readiness = self.plan_readiness(helper_id, config);
                ui.label(RichText::new("PLAN REVIEW · OFFLINE ONLY").strong().color(crate::MINT));
                if local::game_id_valid(&self.game()) {
                    ui.label(format!("Game: {}", self.game()));
                } else {
                    ui.label("Game: invalid or missing");
                }
                ui.label(format!("Preferred region: {}", self.region.map(local::region_name).unwrap_or("Any region")));
                match &self.choice {
                    Choice::Direct => { ui.label("Selection: Direct / no route applied"); }
                    Choice::Manual => { ui.label("Selection: Manual local profile (unmeasured)"); }
                    Choice::Relay(id) => {
                        ui.label(format!("Selection: Relay candidate {id}"));
                        let game = self.game();
                        if let Some(record) = self.directories.get(&game)
                            .and_then(|directory| directory.relays_for(&game).find(|record| &record.id == id)) {
                            ui.label(format!("Selected relay region: {}", local::region_name(record.region)));
                        }
                    }
                }
                ui.label(RichText::new("Region preference filters manual relay choices and breaks equal measured scores; it does not prove the route or override evidence.").small().color(MUTED));
                let guidance = if busy { "Wait for the current dry-run request to finish." } else { readiness.guidance() };
                ui.label(RichText::new(guidance).strong().color(if readiness.allows_pin() && !busy { crate::MINT } else { crate::WARN }));
                if ui.add_enabled(readiness.allows_pin() && !busy, egui::Button::new("Pin planned session")).clicked() {
                    invalidated = self.pin_reviewed(helper_id, config, busy) == PinOutcome::ConfigUnavailable;
                }
            }
        });
        invalidated
    }
    pub fn render(
        &mut self,
        ui: &mut egui::Ui,
        helper_id: &mut String,
        config: &mut String,
        busy: bool,
        authorization_locked: bool,
    ) -> bool {
        self.render_with_clock(
            ui,
            helper_id,
            config,
            busy,
            authorization_locked,
            unix_seconds,
        )
    }
    fn render_with_clock(
        &mut self,
        ui: &mut egui::Ui,
        helper_id: &mut String,
        config: &mut String,
        busy: bool,
        authorization_locked: bool,
        clock: impl Fn() -> u64,
    ) -> bool {
        let mut changed = false;
        let locked = busy || self.session.active().is_some();
        if locked || authorization_locked {
            self.confirm_revoke = false;
        } else if self.directories.contains_key(&self.game()) {
            ui.ctx().request_repaint_after(Duration::from_secs(1));
        }
        // A local clock tick is enough to invalidate evidence. It must never
        // change an existing plan, profile, pin or active connection.
        if self.round.is_some() {
            self.recompute_at(clock());
            ui.ctx().request_repaint_after(Duration::from_secs(1));
        }
        if self.staged_measurement.is_some() {
            ui.ctx().request_repaint_after(Duration::from_secs(1));
        }
        ui.add_enabled_ui(!locked,|ui|{
    let old_game=self.game();
    ui.vertical(|ui|{
      ui.label("Game");
      egui::ComboBox::from_id_salt("game-selection").width((ui.available_width()-20.0).max(70.0)).selected_text(match self.game_preset {GamePreset::Cs2=>"CS2",GamePreset::League=>"League of Legends",GamePreset::Custom=>"Custom game"}).show_ui(ui,|ui|{
       ui.selectable_value(&mut self.game_preset,GamePreset::Cs2,"CS2");ui.selectable_value(&mut self.game_preset,GamePreset::League,"League of Legends");ui.selectable_value(&mut self.game_preset,GamePreset::Custom,"Custom game");
      });
      let old_region=self.region;
      ui.label("Preferred region");
      egui::ComboBox::from_id_salt("region-selection").width((ui.available_width()-20.0).max(70.0)).selected_text(self.region.map(local::region_name).unwrap_or("Any region")).show_ui(ui,|ui|{
       ui.selectable_value(&mut self.region,None,"Any region");
       for r in local::REGIONS{ui.selectable_value(&mut self.region,Some(r),local::region_name(r));}
      });
      if old_region!=self.region{self.clear_choice(helper_id,config);self.invalidate_measurement_review();self.recompute_at(clock());changed=true;}
    });
    if self.game_preset==GamePreset::Custom{ui.add(egui::TextEdit::singleline(&mut self.custom_game).desired_width(ui.available_width()).hint_text("Custom game ID (lowercase)"));}
    let game=self.game();
    if old_game!=game {self.clear_choice(helper_id,config);self.round=None;self.assessment=None;self.invalidate_measurement_review();self.confirm_revoke=false;self.clear_draft_approvals();self.reset_manifest_filters();changed=true;}
    if !local::game_id_valid(&game){ui.label(RichText::new("Use a lowercase game ID.").small().color(MUTED));}
    ui.collapsing("Local configuration help",|ui|{
      ui.label("Proton VPN Free: personal testing only. Export your own authorized configuration; no endpoints or credentials are bundled.");
      ui.hyperlink_to("Proton official WireGuard instructions","https://protonvpn.com/support/wireguard-configurations");
      ui.label("RouteRune relay: self-host later on infrastructure you control; no RouteRune account is needed.");
      ui.hyperlink_to("Self-host RouteRune relay documentation","https://github.com/sidalikharef/routerune/tree/main/docs/relay-deployment");
      ui.label(RichText::new("Keep private keys in your local configuration file; never paste them in issues or relay lists.").small().color(MUTED));
    });
    ui.collapsing("Import local relay list",|ui|{
      if ui.add(egui::TextEdit::singleline(&mut self.manifest_path).desired_width(ui.available_width()).hint_text("Authorized relay TSV path")).changed() {
        self.rows.clear(); self.reset_manifest_filters(); self.manifest_summary=None; self.confirm_revoke=false;
      }
      if ui.button("Load for review").clicked(){
       let result=local::read_local_file(Path::new(&self.manifest_path)).and_then(|text|local::stage_manifest(&text));
       self.stage_result(result);
      }
      if let Some(summary)=&self.manifest_summary {
        ui.label(RichText::new(summary).small().color(MUTED));
        if ui.button("Copy redacted validation summary").clicked() {
          ui.ctx().copy_text(summary.clone());
        }
      }
      let imported = self.directories.get(&game).map(|d| d.relays_for(&game).count()).unwrap_or(0);
      ui.label(format!("{imported} currently authorized relay(s) for this game"));
      if !self.rows.is_empty() {
        changed |= self.render_manifest_review(ui,authorization_locked,helper_id,config);
      }
      if imported>0 {
        if authorization_locked {
          ui.label(RichText::new("Local revocation requires a recent nonconflicting idle inspection (within 60 seconds). Refresh connection status or finish recovery first.").small().color(MUTED));
        }
        if ui.add_enabled(!authorization_locked,egui::Button::new("Remove local authorization for this game")).clicked() {
          self.confirm_revoke=true;
        }
        if self.confirm_revoke {
          ui.label("Remove only this game's imported relay authorization and related unpinned plan? No system profile or route will change.");
          if ui.button("Confirm local revocation").clicked() {
            changed |= self.revoke_current(authorization_locked,helper_id,config);
          }
          if ui.button("Cancel revocation").clicked() { self.confirm_revoke=false; }
        }
      }
    });
    let relays:Vec<_>=self.directories.get(&game).map(|d|d.relays_for(&game).filter(|r|self.region.is_none_or(|region|r.region==region)).cloned().collect()).unwrap_or_default();
    let old=self.choice.clone();let mut choice=old.clone();
    let label=match &old{Choice::Direct=>"Direct / no route applied".into(),Choice::Manual=>"Manual local profile (unmeasured)".into(),Choice::Relay(id)=>id.clone()};
    egui::ComboBox::from_id_salt("relay-choice").width((ui.available_width()-20.0).max(70.0)).selected_text(label).show_ui(ui,|ui|{
     ui.selectable_value(&mut choice,Choice::Direct,"Direct / no route applied");
     ui.selectable_value(&mut choice,Choice::Manual,"Manual local profile (unmeasured)");
     for r in relays{ui.selectable_value(&mut choice,Choice::Relay(r.id.clone()),format!("{} · {}",r.id,local::region_name(r.region)));}
    });
    if choice!=old{self.choose(choice,helper_id,config);changed=true;}
    self.render_measurements(ui,locked,&clock);
    if self.choice!=Choice::Direct{
      if let Choice::Relay(id)=&self.choice{if let Some(r)=self.directories.get(&game).and_then(|d|d.relays_for(&game).find(|r|&r.id==id)){ui.label(format!("Selected local profile: {}",r.profile));}}
      ui.label("Local helper instance ID (1–10 lowercase letters or digits)");
      if ui.add(egui::TextEdit::singleline(helper_id).desired_width(ui.available_width())).changed(){changed=true;self.config_confirmed=false;}
      ui.label("Private WireGuard config path (local only)");
      if ui.add(egui::TextEdit::singleline(config).desired_width(ui.available_width()).hint_text("/path/to/private-profile.conf")).changed(){self.config_confirmed=false;changed=true;}
      if ui.add_enabled(!config.is_empty(),egui::Button::new("Use this matching local configuration")).clicked(){changed=true;self.config_confirmed=Path::new(config.as_str()).is_file();self.notice=if self.config_confirmed{"Local config path selected; contents not copied or logged.".into()}else{"Choose an existing regular local configuration file.".into()};}
    }
  });
        if let Some(assessment) = &self.assessment {
            let decision = &assessment.decision;
            let reason = match decision.reason {
                DecisionReason::NoComparableDirectBaseline => "No comparable direct baseline",
                DecisionReason::NoEligibleRelay => "No eligible measured relay",
                DecisionReason::NoSignificantImprovement => "No significant measured improvement",
                DecisionReason::Improved => "Measured improvement",
            };
            let chosen = match &decision.selection {
                Selection::Relay(r) => Choice::Relay(r.id.clone()),
                Selection::Direct => Choice::Direct,
            };
            ui.group(|ui| {
                ui.label(RichText::new(reason).strong());
                match &decision.selection {
                    Selection::Direct => {
                        ui.label("Recommendation: Direct / no route applied");
                    }
                    Selection::Relay(r) => {
                        ui.label(format!("Recommendation: {} · {}", r.id, local::region_name(r.region)));
                    }
                }
                if let (Some(a), Some(b)) = (decision.direct_score_us, decision.selected_score_us) {
                    ui.label(RichText::new(format!("Policy score: direct {:.1} → selected {:.1} ms-equivalent (not ping)", a as f64 / 1000.0, b as f64 / 1000.0)).small().color(MUTED));
                }
                ui.label(RichText::new("Evidence expires after 5 minutes. At least 5 ms-equivalent improvement required; preference only breaks equal relay scores.").small().color(MUTED));
                ui.collapsing("Evidence breakdown", |ui| {
                    ui.label("Direct baseline");
                    evidence_result(ui, assessment.baseline);
                    if assessment.candidates.is_empty() {
                        ui.label("No approved relays for this game.");
                    }
                    for candidate in &assessment.candidates {
                        ui.separator();
                        ui.label(format!("{} · {}", candidate.relay_id, local::region_name(candidate.region)));
                        evidence_result(ui, candidate.result);
                    }
                });
                if self.choice != chosen {
                    ui.label(RichText::new("Your existing plan is unchanged. Review the current evidence before changing it.").small().color(MUTED));
                }
            });
            let label = match &decision.selection {
                Selection::Relay(r) => format!("Use measured recommendation: {}", r.id),
                Selection::Direct => "Keep direct / no route applied".into(),
            };
            if ui.add_enabled(!locked, egui::Button::new(label)).clicked() {
                // Revalidate on explicit choice as well as on display.
                self.recompute_at(clock());
                let current = self
                    .assessment
                    .as_ref()
                    .map(|a| match &a.decision.selection {
                        Selection::Relay(r) => Choice::Relay(r.id.clone()),
                        Selection::Direct => Choice::Direct,
                    });
                if current.as_ref() == Some(&chosen) {
                    self.choose(chosen, helper_id, config);
                    changed = true;
                } else {
                    self.notice = "Measurement recommendation changed or expired. Review it before selection.".into();
                }
            }
            if ui.button("Copy redacted evidence report").clicked() {
                self.copy_redacted_evidence_at(ui, clock());
            }
        } else {
            ui.label(
                RichText::new(
                    "No measured routes • direct/default until comparable data is provided.",
                )
                .small()
                .color(MUTED),
            );
        }
        changed |= self.render_plan_review(ui, helper_id, config, busy);
        if !self.notice.is_empty() {
            ui.label(RichText::new(&self.notice).small().color(MUTED));
        }
        changed
    }
}

fn unix_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|x| x.as_secs())
        .unwrap_or(0)
}

fn evidence_result(ui: &mut egui::Ui, result: Result<ScoreBreakdown, EvidenceRejection>) {
    match result {
        Ok(s) => {
            ui.label(format!(
                "Eligible evidence · {:.1} ms-equivalent",
                s.total_us as f64 / 1000.0
            ));
            ui.label(
                RichText::new(format!(
                    "Median {:.1} ms + jitter penalty {:.1} + loss penalty {:.1} ({:.2}% loss)",
                    s.median_us as f64 / 1000.0,
                    s.jitter_penalty_us as f64 / 1000.0,
                    s.loss_penalty_us as f64 / 1000.0,
                    s.loss_basis_points as f64 / 100.0
                ))
                .small()
                .color(MUTED),
            );
        }
        Err(reason) => {
            use EvidenceRejection::*;
            let label = match reason {
                InvalidTargetOrBaselinePath => "Invalid target or baseline is not direct",
                TargetMismatch => "Target, protocol or measurement method differs",
                NotAuthorizedTargetRtt => "Not an authorized target RTT measurement",
                FutureTimestamp => "Sample timestamp is in the future",
                Expired => "Evidence expired (older than 5 minutes)",
                InvalidSample => "Invalid or insufficient sample counts or RTT",
                MissingMeasurement => "No measurement for this approved relay",
                DuplicateMeasurement => "Duplicate measurements for this relay",
                RoundSkew => "Sample is over 60 seconds apart from baseline",
                ExcessiveLoss => "Candidate loss exceeds 25%",
                BaselineUnavailable => "Comparable direct baseline required",
                TooManyCandidates => "Measurement round exceeds 64 candidates",
            };
            ui.label(RichText::new(label).small().color(MUTED));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> RelayUi {
        let mut rows =
            local::stage_manifest("relay-a\toperator\tparis\t10.1.2.3:19090\tprofile-a").unwrap();
        rows[0].approved = true;
        let directory = local::import_reviewed(&rows, "cs2").unwrap();
        let target = serde_json::json!({"game":"cs2","endpoint":"198.51.100.7:27015","protocol":"udp","method_id":"fixture"});
        let baseline = serde_json::json!({"path":{"type":"direct"},"target":target,"kind":"authorized_target_rtt","sampled_at_unix_s":1000,"sent":10,"received":10,"median_us":80000,"jitter_us":0});
        let candidate = serde_json::json!({"path":{"type":"relay","id":"relay-a"},"target":target,"kind":"authorized_target_rtt","sampled_at_unix_s":1000,"sent":10,"received":10,"median_us":20000,"jitter_us":0});
        let round = serde_json::json!({"version":1,"target":target,"baseline":baseline,"candidates":[candidate]});
        let mut ui = RelayUi::default();
        ui.directories.insert("cs2".into(), directory);
        ui.measurements_consent = true;
        ui.round = Some(local::parse_round(&round.to_string(), "cs2", true).unwrap());
        ui
    }
    fn frame(
        ctx: &egui::Context,
        model: &mut RelayUi,
        helper: &mut String,
        config: &mut String,
        now: u64,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        frame_with_lock(ctx, model, helper, config, now, events, false)
    }
    fn frame_with_lock(
        ctx: &egui::Context,
        model: &mut RelayUi,
        helper: &mut String,
        config: &mut String,
        now: u64,
        events: Vec<egui::Event>,
        authorization_locked: bool,
    ) -> egui::FullOutput {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(700.0, 1000.0),
                )),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    model.render_with_clock(
                        ui,
                        helper,
                        config,
                        false,
                        authorization_locked,
                        || now,
                    );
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
                egui::Shape::Vec(items) => items.iter().find_map(|shape| find(shape, wanted)),
                _ => None,
            }
        }
        frame
            .shapes
            .iter()
            .find_map(|shape| find(&shape.shape, wanted))
    }
    fn measurement_fixture(sampled_at: u64, direct: u32, relay: u32, method: &str) -> String {
        let target = serde_json::json!({"game":"cs2","endpoint":"198.51.100.7:27015","protocol":"udp","method_id":method});
        let baseline = serde_json::json!({"path":{"type":"direct"},"target":target,"kind":"authorized_target_rtt","sampled_at_unix_s":sampled_at,"sent":10,"received":10,"median_us":direct,"jitter_us":0});
        let candidate = serde_json::json!({"path":{"type":"relay","id":"relay-a"},"target":target,"kind":"authorized_target_rtt","sampled_at_unix_s":sampled_at,"sent":10,"received":10,"median_us":relay,"jitter_us":0});
        serde_json::json!({"version":1,"target":target,"baseline":baseline,"candidates":[candidate]}).to_string()
    }

    struct EvidenceFixture {
        root: std::path::PathBuf,
        path: std::path::PathBuf,
    }
    impl EvidenceFixture {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!(
                "routerune-evidence-review-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            std::fs::create_dir(&root).unwrap();
            let path = root.join("synthetic-measurements.json");
            Self { root, path }
        }
        fn write(&self, text: &str) {
            std::fs::write(&self.path, text).unwrap();
        }
        fn bind(&self, model: &mut RelayUi) {
            model.measurements_path = self.path.to_string_lossy().into_owned();
            model.measurements_consent = true;
        }
    }
    impl Drop for EvidenceFixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn draft_review_is_transactional_and_uses_only_exact_staged_snapshot() {
        let file = EvidenceFixture::new();
        let mut model = fixture();
        model.choice = Choice::Relay("relay-a".into());
        model.config_confirmed = true;
        model.recompute_at(1020);
        let old = model.assessment.clone();
        file.bind(&mut model);
        file.write("malformed synthetic fixture");
        model.stage_measurement(false);
        assert!(model.staged_measurement.is_none() && !model.measurements_consent);
        assert_eq!(model.assessment, old);
        assert!(model
            .notice
            .contains("Current imported evidence and plan retained"));
        assert!(!model
            .notice
            .contains(&file.path.to_string_lossy().to_string()));
        file.bind(&mut model);
        file.write(&measurement_fixture(1000, 110_000, 45_000, "fixture-new"));
        model.stage_measurement(false);
        assert!(model.staged_measurement.is_some());
        assert_eq!(model.support_assessment_at(1020), old);
        assert_eq!(
            model
                .staged_assessment_at(1020)
                .unwrap()
                .baseline
                .unwrap()
                .median_us,
            110_000
        );
        file.write("changed outside the app, not the reviewed snapshot");
        assert!(model.use_staged_measurement(false, 1020));
        assert!(model.staged_measurement.is_none() && !model.measurements_consent);
        let imported = model.assessment.as_ref().unwrap();
        assert_eq!(imported.baseline.unwrap().median_us, 110_000);
        assert_eq!(imported.decision.selected_score_us, Some(45_000));
        assert!(model.choice == Choice::Relay("relay-a".into()) && model.config_confirmed);
        assert!(model
            .round
            .as_ref()
            .unwrap()
            .target_label()
            .contains("fixture-new"));
    }

    #[test]
    fn staged_expiry_source_and_authorization_changes_and_pin_fail_closed() {
        let file = EvidenceFixture::new();
        let mut model = fixture();
        file.bind(&mut model);
        file.write(&measurement_fixture(900, 110_000, 45_000, "older-fixture"));
        model.stage_measurement(false);
        assert!(model.staged_assessment_at(1200).unwrap().baseline.is_ok());
        assert_eq!(
            model.staged_assessment_at(1201).unwrap().baseline,
            Err(EvidenceRejection::Expired)
        );
        assert!(!model.use_staged_measurement(false, 1201));
        assert!(!model.measurements_consent && model.staged_measurement.is_none());
        assert_eq!(
            model
                .assessment
                .as_ref()
                .unwrap()
                .baseline
                .unwrap()
                .median_us,
            80_000
        );
        assert_eq!(
            model.assessment.as_ref().unwrap().decision.reason,
            DecisionReason::Improved
        );

        file.bind(&mut model);
        file.write(&measurement_fixture(1200, 110_000, 45_000, "new-fixture"));
        model.stage_measurement(false);
        model.measurements_path = "different-private-fixture".into();
        assert!(model.staged_assessment_at(1201).is_none());
        assert!(!model.use_staged_measurement(false, 1201));
        assert!(model.staged_measurement.is_none() && !model.measurements_consent);
        file.bind(&mut model);
        model.stage_measurement(false);
        model.region = Some(Region::London);
        assert!(model.staged_assessment_at(1201).is_none());
        assert!(!model.use_staged_measurement(false, 1201));

        file.bind(&mut model);
        model.stage_measurement(false);
        let pin = SessionPin {
            game: "cs2".into(),
            region: model.region,
            relay: None,
            helper_id: String::new(),
            profile_path: String::new(),
        };
        model.session.pin(pin.clone()).unwrap();
        assert!(!model.use_staged_measurement(false, 1201));
        model.clear_imported_measurement(false);
        assert_eq!(model.session.active(), Some(&pin));
        assert!(model.round.is_some() && model.staged_measurement.is_some());
        model.session.unpin();

        let mut rows =
            local::stage_manifest("different	operator	paris	10.3.4.5:19090	other-profile").unwrap();
        rows[0].approved = true;
        model
            .directories
            .insert("cs2".into(), local::import_reviewed(&rows, "cs2").unwrap());
        assert!(model.staged_assessment_at(1201).is_none());
        assert!(!model.use_staged_measurement(false, 1201));
        assert!(model.round.is_some());
        model.clear_imported_measurement(false);
        assert!(
            model.round.is_none()
                && model.assessment.is_none()
                && model.staged_measurement.is_none()
        );
    }

    #[test]
    fn actual_measurement_review_clicks_preserve_old_evidence_and_consume_consent() {
        let file = EvidenceFixture::new();
        file.write(&measurement_fixture(1000, 110_000, 45_000, "ui-fixture"));
        let ctx = egui::Context::default();
        ctx.style_mut(|style| style.animation_time = 0.0);
        let mut model = fixture();
        model.recompute_at(1020);
        file.bind(&mut model);
        let mut helper = String::new();
        let mut config = String::new();
        let mut draw = |model: &mut RelayUi, events| {
            frame(&ctx, model, &mut helper, &mut config, 1020, events)
        };
        let mut click = |model: &mut RelayUi, f: &egui::FullOutput, label: &str| {
            let pos = find_text(f, label).unwrap_or_else(|| panic!("Missing {label}"));
            for pressed in [true, false] {
                let _ = draw(
                    model,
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
            draw(model, vec![])
        };
        let f = frame(
            &ctx,
            &mut model,
            &mut String::new(),
            &mut String::new(),
            1020,
            vec![],
        );
        let f = click(&mut model, &f, "Local measurement evidence");
        let f = click(&mut model, &f, "Review measurement file");
        assert!(find_text(&f, "STAGED REVIEW · NOT IMPORTED").is_some());
        assert!(find_text(&f, "CURRENT IMPORTED EVIDENCE").is_some());
        assert_eq!(
            model
                .assessment
                .as_ref()
                .unwrap()
                .baseline
                .unwrap()
                .median_us,
            80_000
        );
        let f = click(&mut model, &f, "Use reviewed evidence");
        assert!(model.staged_measurement.is_none() && !model.measurements_consent);
        assert_eq!(
            model
                .assessment
                .as_ref()
                .unwrap()
                .baseline
                .unwrap()
                .median_us,
            110_000
        );
        assert!(find_text(
            &f,
            "Reviewed evidence imported. Existing route selection and plan unchanged."
        )
        .is_some());
        let f = click(&mut model, &f, "Clear imported evidence and review");
        assert!(model.round.is_none() && model.assessment.is_none());
        assert!(find_text(&f, "No currently imported measurement evidence.").is_some());
        assert!(model.choice == Choice::Direct);
    }

    #[test]
    fn shared_plan_readiness_matches_pin_and_both_dry_run_actions() {
        let mut ui = fixture();
        let helper = "qa";
        let config = "synthetic.conf";
        let cases = [
            (PlanReadiness::InvalidGame, false, false, false),
            (PlanReadiness::UnauthorizedRelay, false, false, false),
            (PlanReadiness::DirectOnly, true, false, false),
            (PlanReadiness::InvalidHelperId, false, false, false),
            (PlanReadiness::ConfigUnreviewed, false, false, true),
            (PlanReadiness::Ready, true, true, true),
        ];
        for (readiness, pin, connect, disconnect) in cases {
            assert_eq!(readiness.allows_pin(), pin);
            assert_eq!(readiness.allows_preview(Action::Connect), connect);
            assert_eq!(readiness.allows_preview(Action::Disconnect), disconnect);
        }
        assert_eq!(ui.plan_readiness("", ""), PlanReadiness::DirectOnly);
        ui.game_preset = GamePreset::Custom;
        ui.custom_game = "INVALID GAME".into();
        ui.choice = Choice::Manual;
        ui.config_confirmed = true;
        assert_eq!(
            ui.plan_readiness(helper, config),
            PlanReadiness::InvalidGame
        );
        ui.game_preset = GamePreset::Cs2;
        ui.choice = Choice::Relay("unapproved".into());
        assert_eq!(
            ui.plan_readiness(helper, config),
            PlanReadiness::UnauthorizedRelay
        );
        ui.choice = Choice::Relay("relay-a".into());
        ui.region = Some(Region::Marseille);
        assert_eq!(
            ui.plan_readiness("bad-id", config),
            PlanReadiness::InvalidHelperId
        );
        ui.config_confirmed = false;
        assert_eq!(
            ui.plan_readiness(helper, config),
            PlanReadiness::ConfigUnreviewed
        );
        ui.config_confirmed = true;
        assert_eq!(
            ui.plan_readiness(helper, ""),
            PlanReadiness::ConfigUnreviewed
        );
        // Region is a preference, not a filter on a measured approved choice.
        assert_eq!(ui.plan_readiness(helper, config), PlanReadiness::Ready);
        assert_eq!(ui.pin_reviewed(helper, config, true), PinOutcome::Blocked);
        assert!(ui.session.active().is_none());
        ui.game_preset = GamePreset::League;
        assert_eq!(
            ui.plan_readiness(helper, config),
            PlanReadiness::UnauthorizedRelay
        );
    }

    #[test]
    fn compact_plan_review_pointer_pin_rechecks_file_and_preserves_exact_readback() {
        struct Harness {
            ctx: egui::Context,
            model: RelayUi,
            helper: String,
            config: String,
            size: egui::Vec2,
        }
        impl Harness {
            fn frame(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
                self.ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, self.size)),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            egui::ScrollArea::vertical().show(ui, |ui| {
                                self.model.render_with_clock(
                                    ui,
                                    &mut self.helper,
                                    &mut self.config,
                                    false,
                                    true,
                                    || 1000,
                                );
                            });
                        });
                    },
                )
            }
            fn visible(&self, frame: &egui::FullOutput, label: &str) -> Option<egui::Pos2> {
                let pos = find_text(frame, label)?;
                frame
                    .shapes
                    .iter()
                    .any(|shape| {
                        shape.clip_rect.contains(pos)
                            && match &shape.shape {
                                egui::Shape::Text(t) => {
                                    t.galley.text() == label
                                        && (t.pos + t.galley.rect.center().to_vec2()) == pos
                                }
                                _ => false,
                            }
                    })
                    .then_some(pos)
                    .filter(|p| p.x > 0.0 && p.x < self.size.x && p.y > 0.0 && p.y < self.size.y)
            }
            fn reach(&mut self, label: &str) -> egui::FullOutput {
                let mut frame = self.frame(vec![]);
                for delta in std::iter::repeat_n(-100.0, 10).chain(std::iter::repeat_n(100.0, 16)) {
                    if self.visible(&frame, label).is_some() {
                        return frame;
                    }
                    let pos = egui::pos2(self.size.x * 0.5, self.size.y * 0.75);
                    let _ = self.frame(vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::MouseWheel {
                            unit: egui::MouseWheelUnit::Point,
                            delta: egui::vec2(0.0, delta),
                            modifiers: egui::Modifiers::NONE,
                        },
                    ]);
                    for _ in 0..10 {
                        frame = self.frame(vec![]);
                    }
                }
                assert!(
                    self.visible(&frame, label).is_some(),
                    "unreachable {label} at {:?}",
                    self.size
                );
                frame
            }
            fn click(&mut self, label: &str) -> egui::FullOutput {
                let frame = self.reach(label);
                let pos = self.visible(&frame, label).unwrap();
                for pressed in [true, false] {
                    let _ = self.frame(vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ]);
                }
                self.frame(vec![])
            }
        }
        let root = std::env::temp_dir().join(format!(
            "routerune-pin-fixture-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        let path = root.join("fixture.conf");
        for size in [egui::vec2(340.0, 430.0) / 1.3, egui::vec2(390.0, 560.0)] {
            let ctx = egui::Context::default();
            ctx.style_mut(|style| style.animation_time = 0.0);
            let mut h = Harness {
                ctx,
                model: RelayUi::default(),
                helper: String::new(),
                config: String::new(),
                size,
            };
            h.model.game_preset = GamePreset::League;
            h.model.region = Some(Region::Amsterdam);
            let _ = h.frame(vec![]);
            let f = h.frame(vec![]);
            assert!(h.visible(&f, "League of Legends").is_some());
            assert!(h.visible(&f, "Amsterdam").is_some());
            let _ = h.click("Pin planned session");
            let pin = h.model.session.active().unwrap();
            assert_eq!(pin.game, "league-of-legends");
            assert_eq!(pin.region, Some(Region::Amsterdam));
            assert!(pin.relay.is_none() && pin.profile_path.is_empty());
            let f = h.reach("PINNED PLAN · NO ROUTE APPLIED");
            assert!(find_text(&f, "Preferred region: Amsterdam").is_some());
            let _ = h.click("End pinned session");
            assert!(h.model.session.active().is_none());

            h.model.choose(Choice::Manual, &mut h.helper, &mut h.config);
            h.helper = "qa".into();
            std::fs::write(
                &path,
                b"synthetic contents intentionally not a WireGuard configuration",
            )
            .unwrap();
            h.config = path.to_string_lossy().into_owned();
            let _ = h.click("Use this matching local configuration");
            assert_eq!(
                h.model.plan_readiness(&h.helper, &h.config),
                PlanReadiness::Ready
            );
            std::fs::remove_file(&path).unwrap();
            let _ = h.click("Pin planned session");
            assert!(h.model.session.active().is_none());
            assert!(!h.model.config_confirmed);
            assert!(h.model.notice.contains("no longer available"));
            std::fs::write(&path, b"synthetic non-config contents").unwrap();
            let _ = h.click("Use this matching local configuration");
            let _ = h.click("Pin planned session");
            let pin = h.model.session.active().unwrap();
            assert_eq!(pin.game, "league-of-legends");
            assert_eq!(pin.helper_id, "qa");
            assert_eq!(pin.profile_path, h.config);
            let f = h.reach("Pinned helper ID: qa");
            assert!(find_text(&f, "Selection: Manual local profile (unmeasured)").is_some());
            let _ = h.click("End pinned session");
            assert!(h.model.session.active().is_none());
        }
    }

    #[test]
    fn visible_recommendation_expires_without_interaction_and_preserves_pinned_plan() {
        let ctx = egui::Context::default();
        let mut ui = fixture();
        let mut helper = String::from("qa");
        let mut config = String::from("fixture.conf");
        ui.choice = Choice::Relay("relay-a".into());
        ui.config_confirmed = true;
        let pin = SessionPin {
            game: "cs2".into(),
            region: None,
            relay: Some("relay-a".into()),
            helper_id: helper.clone(),
            profile_path: config.clone(),
        };
        ui.session.pin(pin.clone()).unwrap();
        let _ = frame(&ctx, &mut ui, &mut helper, &mut config, 1300, vec![]);
        let fresh = frame(&ctx, &mut ui, &mut helper, &mut config, 1300, vec![]);
        assert!(find_text(&fresh, "Measured improvement").is_some());
        let expired = frame(&ctx, &mut ui, &mut helper, &mut config, 1301, vec![]);
        assert!(find_text(&expired, "No comparable direct baseline").is_some());
        assert!(find_text(&expired, "Recommendation: Direct / no route applied").is_some());
        assert!(find_text(&expired, "Selection: Authorized relay relay-a").is_some());
        assert!(find_text(&expired, "Selected relay region: Paris").is_some());
        assert!(find_text(&expired, "Preferred region: Any region").is_some());
        assert!(ui.choice == Choice::Relay("relay-a".into()));
        assert_eq!(ui.session.active(), Some(&pin));
        assert_eq!(helper, "qa");
        assert_eq!(config, "fixture.conf");
        assert!(ui.config_confirmed);
    }
    #[test]
    fn actual_evidence_disclosure_shows_scores_then_expired_reasons() {
        let ctx = egui::Context::default();
        let mut model = fixture();
        let mut helper = String::new();
        let mut config = String::new();
        let _ = frame(&ctx, &mut model, &mut helper, &mut config, 1300, vec![]);
        let initial = frame(&ctx, &mut model, &mut helper, &mut config, 1300, vec![]);
        let pos = find_text(&initial, "Evidence breakdown").expect("report disclosure");
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let _ = frame(
            &ctx,
            &mut model,
            &mut helper,
            &mut config,
            1300,
            vec![egui::Event::PointerMoved(pos), button(true)],
        );
        let _ = frame(
            &ctx,
            &mut model,
            &mut helper,
            &mut config,
            1300,
            vec![button(false)],
        );
        // Egui's disclosure animation proceeds with rendered frames.
        let mut fresh = frame(&ctx, &mut model, &mut helper, &mut config, 1300, vec![]);
        for _ in 0..30 {
            fresh = frame(&ctx, &mut model, &mut helper, &mut config, 1300, vec![]);
        }
        assert!(find_text(&fresh, "Eligible evidence · 80.0 ms-equivalent").is_some());
        assert!(find_text(&fresh, "Eligible evidence · 20.0 ms-equivalent").is_some());
        assert!(find_text(
            &fresh,
            "Median 20.0 ms + jitter penalty 0.0 + loss penalty 0.0 (0.00% loss)"
        )
        .is_some());
        let expired = frame(&ctx, &mut model, &mut helper, &mut config, 1301, vec![]);
        assert!(find_text(&expired, "Evidence expired (older than 5 minutes)").is_some());
        assert!(find_text(&expired, "Comparable direct baseline required").is_some());
    }
    #[test]
    fn explicit_direct_fallback_updates_only_unpinned_plan() {
        let ctx = egui::Context::default();
        let mut ui = fixture();
        let mut helper = String::from("qa");
        let mut config = String::from("fixture.conf");
        ui.choice = Choice::Relay("relay-a".into());
        ui.config_confirmed = true;
        let _ = frame(&ctx, &mut ui, &mut helper, &mut config, 1301, vec![]);
        let f = frame(&ctx, &mut ui, &mut helper, &mut config, 1301, vec![]);
        let pos = find_text(&f, "Keep direct / no route applied").expect("explicit direct button");
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let _ = frame(
            &ctx,
            &mut ui,
            &mut helper,
            &mut config,
            1301,
            vec![egui::Event::PointerMoved(pos), button(true)],
        );
        let _ = frame(
            &ctx,
            &mut ui,
            &mut helper,
            &mut config,
            1301,
            vec![button(false)],
        );
        assert!(ui.choice == Choice::Direct);
        assert!(helper.is_empty() && config.is_empty());
        assert!(!ui.config_confirmed);
    }
    fn another_directory() -> Directory {
        let mut rows =
            local::stage_manifest("other\toperator\tmarseille\t10.2.3.4:19090\tother-profile")
                .unwrap();
        rows[0].approved = true;
        local::import_reviewed(&rows, "league-of-legends").unwrap()
    }
    #[test]
    fn malformed_review_and_failed_import_keep_prior_plan_and_authorization() {
        let mut ui = fixture();
        ui.directories
            .insert("league-of-legends".into(), another_directory());
        ui.choice = Choice::Relay("relay-a".into());
        ui.config_confirmed = true;
        ui.recompute_at(1020);
        let mut helper = "qa".to_owned();
        let mut config = "fixture.conf".to_owned();
        ui.stage_result(local::stage_manifest("bad-private-fixture"));
        assert!(ui.rows.is_empty());
        assert_eq!(ui.manifest_summary.as_deref(), Some("Manifest rejected at line 1: Invalid tab-separated row, row length or entry count."));
        assert!(!ui.import_staged(false, &mut helper, &mut config));
        assert_eq!(ui.directories.len(), 2);
        assert!(ui.choice == Choice::Relay("relay-a".into()));
        assert!(ui.round.is_some() && ui.assessment.is_some() && ui.config_confirmed);
        assert_eq!(helper, "qa");
        assert_eq!(config, "fixture.conf");
        let rows =
            local::stage_manifest("new\toperator\tparis\t10.3.4.5:19090\tnew-profile").unwrap();
        ui.stage_result(Ok(rows));
        assert!(!ui.rows[0].approved);
        assert!(!ui.import_staged(false, &mut helper, &mut config));
        ui.rows[0].approved = true;
        assert!(
            !ui.import_staged(true, &mut helper, &mut config),
            "uncertain state cannot replace existing authorization"
        );
        assert!(ui.choice == Choice::Relay("relay-a".into()));
        assert!(ui.import_staged(false, &mut helper, &mut config));
        assert_eq!(ui.directories.len(), 2);
        assert_eq!(
            ui.directories["cs2"].relays_for("cs2").next().unwrap().id,
            "new"
        );
        assert_eq!(
            ui.directories["league-of-legends"]
                .relays_for("league-of-legends")
                .count(),
            1
        );
        assert!(ui.choice == Choice::Direct);
        assert!(ui.round.is_none() && ui.assessment.is_none());
        assert!(helper.is_empty() && config.is_empty());
    }
    #[test]
    fn fresh_offline_import_is_explicit_and_never_replaces_an_existing_plan() {
        let mut ui = RelayUi::default();
        let mut helper = String::new();
        let mut config = String::new();
        ui.stage_result(local::stage_manifest(
            "new\toperator\tparis\t10.3.4.5:19090\tnew-profile",
        ));
        assert!(!ui.import_staged(true, &mut helper, &mut config));
        assert!(ui.directories.is_empty());
        ui.rows[0].approved = true;
        assert!(ui.import_staged(true, &mut helper, &mut config));
        assert_eq!(ui.directories.len(), 1);
        assert!(ui.choice == Choice::Direct && helper.is_empty() && config.is_empty());
        assert!(!ui.import_staged(true, &mut helper, &mut config));
    }
    #[test]
    fn revocation_never_changes_pinned_or_uncertain_plan() {
        let mut ui = fixture();
        ui.choice = Choice::Relay("relay-a".into());
        let mut helper = "qa".to_owned();
        let mut config = "fixture.conf".to_owned();
        ui.confirm_revoke = true;
        assert!(!ui.revoke_current(true, &mut helper, &mut config));
        let pin = SessionPin {
            game: "cs2".into(),
            region: None,
            relay: Some("relay-a".into()),
            helper_id: helper.clone(),
            profile_path: config.clone(),
        };
        ui.session.pin(pin.clone()).unwrap();
        ui.confirm_revoke = true;
        assert!(!ui.revoke_current(false, &mut helper, &mut config));
        assert_eq!(ui.session.active(), Some(&pin));
        assert_eq!(ui.directories.len(), 1);
        assert_eq!(helper, "qa");
        assert_eq!(config, "fixture.conf");
        assert!(ui.choice == Choice::Relay("relay-a".into()) && ui.round.is_some());
    }
    #[test]
    fn bounded_manifest_filter_counts_and_hidden_approval_import_guard() {
        let mut model = fixture();
        let mut helper = "qa".to_owned();
        let mut config = "fixture.conf".to_owned();
        model.choice = Choice::Relay("relay-a".into());
        model.config_confirmed = true;
        model.recompute_at(1020);
        let before = model.assessment.clone();
        let text = (0..64)
            .map(|i| {
                format!(
                    "relay{i}\toperator\t{}\t10.2.0.{}:19090\tprofile{i}",
                    if i % 2 == 0 { "paris" } else { "marseille" },
                    i + 1
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        // The source parser accepts the bounded 64 rows; the view never
        // automatically approves metadata or changes the authorized directory.
        model.stage_result(local::stage_manifest(&text));
        assert_eq!(model.rows.len(), 64);
        assert_eq!(
            model.manifest_counts(),
            ManifestCounts {
                total: 64,
                visible: 64,
                approved: 0,
                hidden_approved: 0
            }
        );
        for index in [0, 1, 63] {
            model.rows[index].approved = true;
        }
        model.manifest_search = " RELAY1 ".into();
        assert_eq!(
            model.manifest_counts(),
            ManifestCounts {
                total: 64,
                visible: 11,
                approved: 3,
                hidden_approved: 2
            }
        );
        assert!(!model.import_staged(false, &mut helper, &mut config));
        assert!(model.notice.contains("hidden approvals"));
        assert!(model.choice == Choice::Relay("relay-a".into()) && model.config_confirmed);
        assert_eq!(model.assessment, before);
        assert_eq!(
            model.directories["cs2"]
                .relays_for("cs2")
                .next()
                .unwrap()
                .id,
            "relay-a"
        );
        model.reset_manifest_filters();
        model.manifest_region = Some(Region::Paris);
        assert_eq!(
            model.manifest_counts(),
            ManifestCounts {
                total: 64,
                visible: 32,
                approved: 3,
                hidden_approved: 2
            }
        );
        model.clear_draft_approvals();
        assert_eq!(model.manifest_counts().approved, 0);
        assert_eq!(model.assessment, before);
        assert!(model.choice == Choice::Relay("relay-a".into()) && model.config_confirmed);
        model.stage_result(local::stage_manifest(
            "new\toperator\tparis\t10.2.3.4:19090\tnew-profile",
        ));
        assert_eq!(
            model.manifest_counts(),
            ManifestCounts {
                total: 1,
                visible: 1,
                approved: 0,
                hidden_approved: 0
            }
        );
        assert!(model.manifest_region.is_none() && model.manifest_search.is_empty());
    }

    #[test]
    fn actual_compact_manifest_filter_preserves_checkbox_approvals_and_clear_is_draft_only() {
        struct Harness {
            ctx: egui::Context,
            model: RelayUi,
            helper: String,
            config: String,
            size: egui::Vec2,
        }
        impl Harness {
            fn frame(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
                self.ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, self.size)),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            egui::ScrollArea::vertical().show(ui, |ui| {
                                self.model.render_manifest_review(
                                    ui,
                                    false,
                                    &mut self.helper,
                                    &mut self.config,
                                );
                            });
                        });
                    },
                )
            }
            fn visible(&self, frame: &egui::FullOutput, label: &str) -> Option<egui::Pos2> {
                let pos = find_text(frame, label)?;
                frame
                    .shapes
                    .iter()
                    .any(|shape| {
                        shape.clip_rect.contains(pos)
                            && match &shape.shape {
                                egui::Shape::Text(t) => {
                                    t.galley.text() == label
                                        && (t.pos + t.galley.rect.center().to_vec2()) == pos
                                }
                                _ => false,
                            }
                    })
                    .then_some(pos)
                    .filter(|p| p.x > 0.0 && p.x < self.size.x && p.y > 0.0 && p.y < self.size.y)
            }
            fn reach(&mut self, label: &str) -> egui::FullOutput {
                let mut f = self.frame(vec![]);
                for delta in std::iter::repeat_n(-95.0, 10).chain(std::iter::repeat_n(95.0, 15)) {
                    if self.visible(&f, label).is_some() {
                        return f;
                    }
                    // Scroll outer controls along the right edge, outside the
                    // inner list's row content.
                    let pos = egui::pos2(self.size.x - 8.0, self.size.y * 0.72);
                    let _ = self.frame(vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::MouseWheel {
                            unit: egui::MouseWheelUnit::Point,
                            delta: egui::vec2(0.0, delta),
                            modifiers: egui::Modifiers::NONE,
                        },
                    ]);
                    for _ in 0..10 {
                        f = self.frame(vec![]);
                    }
                }
                assert!(
                    self.visible(&f, label).is_some(),
                    "unreachable {label} {:?}",
                    self.size
                );
                f
            }
            fn click(&mut self, label: &str) -> egui::FullOutput {
                let f = self.reach(label);
                let pos = self.visible(&f, label).unwrap();
                for pressed in [true, false] {
                    let _ = self.frame(vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ]);
                }
                self.frame(vec![])
            }
            fn search(&mut self, text: &str) {
                let label = if self.model.manifest_search.is_empty() {
                    "Relay ID / provider / profile".into()
                } else {
                    self.model.manifest_search.clone()
                };
                let _ = self.click(&label);
                let _ = self.frame(vec![egui::Event::Key {
                    key: egui::Key::A,
                    physical_key: Some(egui::Key::A),
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::COMMAND,
                }]);
                let _ = self.frame(vec![egui::Event::Text(text.into())]);
                assert_eq!(self.model.manifest_search, text);
            }
        }
        for size in [egui::vec2(340.0, 430.0) / 1.3, egui::vec2(390.0, 560.0)] {
            let ctx = egui::Context::default();
            ctx.style_mut(|style| style.animation_time = 0.0);
            let mut model = fixture();
            model.stage_result(local::stage_manifest(
                "one\toperator\tparis\t10.2.1.1:19090\tprofile-one\ntwo\toperator\tmarseille\t10.2.1.2:19090\tprofile-two\nthree\toperator\tparis\t10.2.1.3:19090\tprofile-three"
            ));
            model.choice = Choice::Relay("relay-a".into());
            model.config_confirmed = true;
            let mut h = Harness {
                ctx,
                model,
                helper: "qa".into(),
                config: "fixture.conf".into(),
                size,
            };
            let _ = h.frame(vec![]);
            h.search("one");
            let _ = h.click("I authorize one for cs2 and verified its local profile");
            assert!(h.model.rows[0].approved);
            h.search("two");
            assert_eq!(h.model.manifest_counts().hidden_approved, 1);
            let _ = h.click("I authorize two for cs2 and verified its local profile");
            assert!(h.model.rows[0].approved && h.model.rows[1].approved);
            let f = h.reach("2 approved total · 1 outside filter");
            assert!(h
                .visible(&f, "2 approved total · 1 outside filter")
                .is_some());
            let _ = h.click("Show all staged rows");
            assert_eq!(h.model.manifest_counts().hidden_approved, 0);
            let _ = h.click("All staged regions");
            let _ = h.click("Marseille");
            assert_eq!(h.model.manifest_region, Some(Region::Marseille));
            assert_eq!(h.model.manifest_counts().hidden_approved, 1);
            let _ = h.click("Import reviewed relays");
            assert_eq!(
                h.model.directories["cs2"]
                    .relays_for("cs2")
                    .next()
                    .unwrap()
                    .id,
                "relay-a"
            );
            assert_eq!(h.model.manifest_counts().approved, 2);
            let _ = h.click("Clear draft approvals");
            assert!(h.model.rows.iter().all(|row| !row.approved));
            assert_eq!(
                h.model.directories["cs2"]
                    .relays_for("cs2")
                    .next()
                    .unwrap()
                    .id,
                "relay-a"
            );
            assert!(h.model.choice == Choice::Relay("relay-a".into()) && h.model.config_confirmed);
            assert_eq!(h.helper, "qa");
            assert_eq!(h.config, "fixture.conf");
        }
    }

    #[test]
    fn actual_native_review_copy_and_confirmed_per_game_revocation() {
        struct Harness {
            ctx: egui::Context,
            ui: RelayUi,
            helper: String,
            config: String,
            locked: bool,
        }
        impl Harness {
            fn frame(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
                frame_with_lock(
                    &self.ctx,
                    &mut self.ui,
                    &mut self.helper,
                    &mut self.config,
                    1020,
                    events,
                    self.locked,
                )
            }
            fn click(&mut self, frame: &egui::FullOutput, label: &str) -> egui::FullOutput {
                let pos =
                    find_text(frame, label).unwrap_or_else(|| panic!("Missing control {label}"));
                let button = |pressed| egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                };
                self.frame(vec![egui::Event::PointerMoved(pos), button(true)]);
                self.frame(vec![button(false)])
            }
        }
        let mut h = Harness {
            ctx: egui::Context::default(),
            ui: fixture(),
            helper: "qa".into(),
            config: "fixture.conf".into(),
            locked: false,
        };
        h.ui.choice = Choice::Relay("relay-a".into());
        h.ui.directories
            .insert("league-of-legends".into(), another_directory());
        h.ui.stage_result(local::stage_manifest(
            "private-id\tprivate-provider\tparis\t10.3.4.5:19090\tprivate-profile",
        ));
        h.frame(vec![]);
        let f = h.frame(vec![]);
        h.click(&f, "Import local relay list");
        let mut f = h.frame(vec![]);
        for _ in 0..30 {
            f = h.frame(vec![]);
        }
        let copied = h.click(&f, "Copy redacted validation summary");
        let expected = h.ui.manifest_summary.as_ref().unwrap();
        assert!(copied.platform_output.commands.iter().any(
            |command| matches!(command, egui::OutputCommand::CopyText(text) if text == expected)
        ));
        assert!(!expected.contains("private-") && !expected.contains("10.3.4.5"));
        // Exercise the actual review button against a nonexistent fixture path.
        h.ui.manifest_path = std::env::temp_dir()
            .join(format!(
                "routerune-nonexistent-review-{}",
                std::process::id()
            ))
            .to_string_lossy()
            .into_owned();
        let f = h.frame(vec![]);
        h.click(&f, "Load for review");
        assert!(h.ui.rows.is_empty());
        assert_eq!(
            h.ui.manifest_summary.as_deref(),
            Some("Could not open the selected local file.")
        );
        assert!(h.ui.directories.contains_key("cs2"));
        assert!(h.ui.choice == Choice::Relay("relay-a".into()));
        assert!(h.ui.round.is_some());
        assert_eq!(h.helper, "qa");
        assert_eq!(h.config, "fixture.conf");
        let f = h.frame(vec![]);
        h.click(&f, "Remove local authorization for this game");
        assert!(h.ui.directories.contains_key("cs2"));
        assert!(h.ui.confirm_revoke);
        h.locked = true;
        let f = h.frame(vec![]);
        assert!(find_text(&f, "Confirm local revocation").is_none());
        assert!(!h.ui.confirm_revoke);
        assert!(h.ui.directories.contains_key("cs2"));
        h.locked = false;
        let f = h.frame(vec![]);
        h.click(&f, "Remove local authorization for this game");
        let f = h.frame(vec![]);
        h.click(&f, "Confirm local revocation");
        assert!(!h.ui.directories.contains_key("cs2"));
        assert!(h.ui.directories.contains_key("league-of-legends"));
        assert!(h.ui.choice == Choice::Direct);
        assert!(h.ui.round.is_none());
        assert!(h.helper.is_empty() && h.config.is_empty());
        assert!(h.ui.rows.iter().all(|row| !row.approved));
    }
    #[test]
    fn actual_copy_rechecks_clock_at_click_and_does_not_change_pinned_plan() {
        use std::cell::Cell;
        let ctx = egui::Context::default();
        let mut model = fixture();
        let mut helper = "qa".to_owned();
        let mut config = "fixture.conf".to_owned();
        model.choice = Choice::Relay("relay-a".into());
        model.config_confirmed = true;
        let pin = SessionPin {
            game: "cs2".into(),
            region: None,
            relay: Some("relay-a".into()),
            helper_id: helper.clone(),
            profile_path: config.clone(),
        };
        model.session.pin(pin.clone()).unwrap();
        let _ = frame(&ctx, &mut model, &mut helper, &mut config, 1300, vec![]);
        let f = frame(&ctx, &mut model, &mut helper, &mut config, 1300, vec![]);
        assert!(find_text(&f, "Measured improvement").is_some());
        let pos = find_text(&f, "Copy redacted evidence report").unwrap();
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let _ = frame(
            &ctx,
            &mut model,
            &mut helper,
            &mut config,
            1300,
            vec![egui::Event::PointerMoved(pos), button(true)],
        );
        // Render can still see a fresh round, but the exact click crosses its
        // expiry. The clipboard must hold the newly evaluated direct fallback.
        let clock_calls = Cell::new(0);
        let released = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(700.0, 1000.0),
                )),
                events: vec![button(false)],
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    model.render_with_clock(ui, &mut helper, &mut config, false, false, || {
                        let calls = clock_calls.get();
                        clock_calls.set(calls + 1);
                        if calls == 0 {
                            1300
                        } else {
                            1301
                        }
                    });
                });
            },
        );
        assert!(clock_calls.get() >= 2);
        let copied = released
            .platform_output
            .commands
            .iter()
            .find_map(|command| match command {
                egui::OutputCommand::CopyText(text) => Some(text),
                _ => None,
            })
            .expect("explicit clipboard output");
        let report: serde_json::Value = serde_json::from_str(copied).unwrap();
        assert_eq!(report["decision"]["recommendation"], "direct");
        assert_eq!(
            report["baseline"]["supplied_sample_age"]["status"],
            "expired"
        );
        for private in [
            "relay-a",
            "profile-a",
            "198.51.100.7",
            "fixture.conf",
            "cs2",
        ] {
            assert!(
                !copied.contains(private),
                "copied private metadata {private}"
            );
        }
        assert_eq!(model.session.active(), Some(&pin));
        assert!(model.choice == Choice::Relay("relay-a".into()) && model.config_confirmed);
        assert_eq!(helper, "qa");
        assert_eq!(config, "fixture.conf");
    }
    #[test]
    fn support_snapshot_click_rechecks_expired_evidence_without_mutating_plan() {
        use crate::{support_snapshot_ui::SupportUi, tunnel_ui::TunnelUi};
        use std::time::Instant;
        let ctx = egui::Context::default();
        let mut model = fixture();
        model.choice = Choice::Relay("relay-a".into());
        model.config_confirmed = true;
        let pin = SessionPin {
            game: "cs2".into(),
            region: None,
            relay: Some("relay-a".into()),
            helper_id: "qa".into(),
            profile_path: "fixture.conf".into(),
        };
        model.session.pin(pin.clone()).unwrap();
        model.recompute_at(1300);
        let tunnel = TunnelUi::default();
        let mut support = SupportUi::default();
        let now = Instant::now();
        let mut time = 0.0;
        let mut draw = |support: &mut SupportUi, unix: u64, events| {
            time += 0.3;
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(390.0, 560.0),
                    )),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |c| {
                    egui::CentralPanel::default().show(c, |ui| {
                        support.render_with_clock(ui, &tunnel, &model, || now, || unix)
                    });
                },
            )
        };
        let mut click = |support: &mut SupportUi, f: &egui::FullOutput, label: &str, at: u64| {
            let pos = find_text(f, label).expect("rendered support control");
            let event = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            let _ = draw(
                support,
                1300,
                vec![egui::Event::PointerMoved(pos), event(true)],
            );
            let released = draw(support, at, vec![event(false)]);
            (draw(support, at, vec![]), released)
        };
        // Use a separate context frame for initial layout prior to interaction.
        let init = |support: &mut SupportUi| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(390.0, 560.0),
                    )),
                    ..Default::default()
                },
                |c| {
                    egui::CentralPanel::default().show(c, |ui| {
                        support.render_with_clock(ui, &tunnel, &model, || now, || 1300)
                    });
                },
            )
        };
        let _ = init(&mut support);
        let f = init(&mut support);
        let (f, _) = click(&mut support, &f, "Local support snapshot", 1300);
        let (f, released) = click(&mut support, &f, "Copy support snapshot", 1300);
        let extract = |output: egui::FullOutput| {
            output
                .platform_output
                .commands
                .into_iter()
                .find_map(|cmd| match cmd {
                    egui::OutputCommand::CopyText(text) => Some(text),
                    _ => None,
                })
                .expect("actual copy output")
        };
        let default: serde_json::Value = serde_json::from_str(&extract(released)).unwrap();
        assert!(default.get("build").is_some() && default.get("connection").is_some());
        assert!(default.get("route_evidence").is_none());
        let (f, _) = click(&mut support, &f, "Build identity", 1300);
        let (f, _) = click(&mut support, &f, "Connection readiness & activity", 1300);
        let (f, disabled) = click(&mut support, &f, "Copy support snapshot", 1300);
        assert!(disabled
            .platform_output
            .commands
            .iter()
            .all(|cmd| !matches!(cmd, egui::OutputCommand::CopyText(_))));
        let (f, _) = click(
            &mut support,
            &f,
            "Anonymous route evidence (optional)",
            1300,
        );
        let (_, released) = click(&mut support, &f, "Copy support snapshot", 1301);
        let raw = extract(released);
        let json: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert!(json.get("build").is_none() && json.get("connection").is_none());
        assert_eq!(
            json["route_evidence"]["report"]["decision"]["recommendation"],
            "direct"
        );
        assert_eq!(
            json["route_evidence"]["report"]["baseline"]["supplied_sample_age"]["status"],
            "expired"
        );
        for private in [
            "relay-a",
            "profile-a",
            "198.51.100.7",
            "10.1.2.3",
            "fixture.conf",
            "cs2",
            "operator",
        ] {
            assert!(!raw.contains(private), "leaked private metadata {private}");
        }
        assert_eq!(model.session.active(), Some(&pin));
        assert!(model.choice == Choice::Relay("relay-a".into()) && model.config_confirmed);
        assert!(matches!(
            model.assessment.as_ref().unwrap().decision.selection,
            Selection::Relay(_)
        ));
    }
}
