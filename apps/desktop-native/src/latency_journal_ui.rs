use crate::{MINT, MUTED, PAPER, WARN};
use eframe::egui::{self, RichText};
use routerune_desktop_native::{
    latency_journal::{redacted_report, GameTag, Journal, RegionTag, Session, MAX_SESSIONS},
    ping_compare::{Comparison, Verdict},
};

#[derive(Default)]
pub struct JournalUi {
    game: GameTag,
    region: RegionTag,
    saved_current: bool,
    sessions: Vec<Session>,
    loaded: bool,
    notice: String,
    confirm_clear: bool,
    #[cfg(test)]
    test_store: Option<Journal>,
}
impl JournalUi {
    pub fn changed(&mut self) {
        self.saved_current = false;
    }
    pub fn reset_current(&mut self) {
        self.game = GameTag::Private;
        self.region = RegionTag::Private;
        self.saved_current = false;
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
                    !self.saved_current,
                    egui::Button::new(if self.saved_current {
                        "Saved locally"
                    } else {
                        "Save locally"
                    }),
                )
                .clicked()
            {
                match self
                    .session(c)
                    .and_then(|session| self.store()?.save(session))
                {
                    Ok(sessions) => {
                        self.sessions = sessions;
                        self.loaded = true;
                        self.saved_current = true;
                        self.confirm_clear = false;
                        self.notice = "Comparison saved on this device.".into();
                    }
                    Err(e) => {
                        self.loaded = false;
                        self.sessions.clear();
                        self.confirm_clear = false;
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

    pub fn history(&mut self, ui: &mut egui::Ui) {
        ui.collapsing("Saved local comparisons", |ui| {
            ui.label(RichText::new("Optional device-only journal · no account, sync or telemetry. Copy uses your clipboard; share only if you choose.").small().color(MUTED));
            if ui.button(if self.loaded { "Refresh saved history" } else { "Load saved history" }).clicked() {
                match self.store().and_then(|journal| journal.load()) {
                    Ok(sessions) => {
                        self.sessions = sessions;
                        self.loaded = true;
                        self.confirm_clear = false;
                        self.notice = "Local history loaded.".into();
                    }
                    Err(e) => {
                        self.sessions.clear();
                        self.loaded = false;
                        self.confirm_clear = false;
                        self.notice = e;
                    }
                }
            }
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
                            self.confirm_clear = true;
                        }
                    });
                    if self.confirm_clear {
                        ui.label(RichText::new("Delete EVERY saved comparison on this device? This does not alter profiles or the current readings. Copy a report first if you want to keep it.").small().color(WARN));
                        ui.horizontal_wrapped(|ui| {
                            if ui.button("Delete all saved comparisons").clicked() {
                                self.notice = match self.store().and_then(|journal| journal.clear()) {
                                    Ok(()) => {
                                        self.sessions.clear();
                                        self.saved_current = false;
                                        "Local comparisons deleted.".into()
                                    }
                                    Err(e) => {
                                        self.sessions.clear();
                                        self.loaded = false;
                                        e
                                    }
                                };
                                self.confirm_clear = false;
                            }
                            if ui.button("Cancel").clicked() {
                                self.confirm_clear = false;
                            }
                        });
                    }
                    for (i, session) in self.sessions.iter().enumerate() {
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
                            ui.label(RichText::new(format!("{:.1} → {:.1} → {:.1} ms median · {} readings/round", c.direct_before.median_ms, c.tunnel.median_ms, c.direct_after.median_ms, c.direct_before.count)).small().color(MUTED));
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
    }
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
        let frame = click(&ctx, &mut ui, c, &frame, "Save locally", &mut time);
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
}
