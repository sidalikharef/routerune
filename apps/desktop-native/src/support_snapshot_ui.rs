use crate::{relay_ui::RelayUi, tunnel_ui::TunnelUi, MINT, MUTED, WARN};
use eframe::egui::{self, RichText};
use routerune_desktop_native::support_snapshot::{self, Sections};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

#[derive(Default)]
pub(crate) struct SupportUi {
    sections: Sections,
    notice: String,
    failed: bool,
}
impl SupportUi {
    pub fn render(&mut self, ui: &mut egui::Ui, tunnel: &TunnelUi, relay: &RelayUi) {
        self.render_with_clock(ui, tunnel, relay, Instant::now, || {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs())
        });
    }
    pub(crate) fn render_with_clock(
        &mut self,
        ui: &mut egui::Ui,
        tunnel: &TunnelUi,
        relay: &RelayUi,
        local_clock: impl Fn() -> Instant,
        unix_clock: impl Fn() -> u64,
    ) {
        ui.collapsing("Local support snapshot", |ui| {
            ui.label(RichText::new("Choose what to include. Copy generates a fresh JSON report from local observed information only. No scan, journal access or automatic upload. Review before sharing.").small().color(MUTED));
            let mut changed = ui.checkbox(&mut self.sections.build, "Build identity").changed();
            changed |= ui.checkbox(&mut self.sections.connection, "Connection readiness & activity").changed();
            changed |= ui.checkbox(&mut self.sections.evidence, "Anonymous route evidence (optional)").changed();
            if changed { self.notice.clear(); }
            if self.sections.evidence {
                ui.label(RichText::new("Includes anonymized score/eligibility components from supplied measurements; expired evidence falls back to direct. No targets, relay identifiers or raw observations.").small().color(MUTED));
            }
            if ui.add_enabled(self.sections.any(), egui::Button::new("Copy support snapshot")).clicked() {
                let now = local_clock();
                let (diagnostics, readiness) = tunnel.support_context_at(now);
                // Evaluate on explicit click, without modifying a pinned plan,
                // cached assessment, selection or triggering a probe.
                let assessment = self.sections.evidence.then(|| relay.support_assessment_at(unix_clock())).flatten();
                match support_snapshot::snapshot(self.sections, diagnostics, readiness, now, assessment.as_ref()) {
                    Ok(json) => {
                        ui.ctx().copy_text(json);
                        self.failed = false;
                        self.notice = "Redacted snapshot copied. Nothing was sent.".into();
                    }
                    Err(error) => { self.failed = true; self.notice = error.into(); }
                }
            }
            if !self.notice.is_empty() {
                ui.label(RichText::new(&self.notice).small().color(if self.failed { WARN } else { MINT }));
            }
        });
    }
}
