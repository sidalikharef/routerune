//! Session-only explicit CLI helper selection for the optional dry-run planner.
use crate::{MINT, MUTED, PAPER, WARN};
use eframe::egui::{self, RichText};
use routerune_desktop_native::helper_review::{self, HelperReview};
use std::{ffi::OsString, path::Path};

pub(crate) struct HelperUi {
    draft: String,
    reviewed: Option<HelperReview>,
    notice: String,
    failed: bool,
}

impl HelperUi {
    pub(crate) fn new(environment: Option<OsString>) -> Self {
        let mut notice = String::new();
        let draft = match environment {
            None => String::new(),
            Some(value) => match value.into_string() {
                Ok(path) if path.len() <= 4096 => path,
                _ => {
                    notice = "Configured helper path could not be represented; choose an absolute local path.".into();
                    String::new()
                }
            },
        };
        Self {
            draft,
            reviewed: None,
            notice,
            failed: false,
        }
    }

    pub(crate) fn reviewed(&self) -> Option<&HelperReview> {
        self.reviewed
            .as_ref()
            .filter(|review| review.requested_path() == Path::new(&self.draft))
    }

    pub(crate) fn confirm(&mut self) {
        self.reviewed = None;
        match HelperReview::review(Path::new(&self.draft)) {
            Ok(review) => {
                self.reviewed = Some(review);
                self.failed = false;
                self.notice = "Trusted helper path reviewed (metadata only; no execution or signature check).".into();
            }
            Err(error) => {
                self.failed = true;
                self.notice = error.message().into();
            }
        }
    }

    pub(crate) fn invalidate_changed(&mut self) {
        self.reviewed = None;
        self.failed = true;
        self.notice =
            "Reviewed helper metadata or path changed. Review again before previewing.".into();
    }

    pub(crate) fn render(&mut self, ui: &mut egui::Ui, busy: bool) -> bool {
        self.render_with_lookup(ui, busy, || std::env::var_os("PATH"))
    }

    fn render_with_lookup(
        &mut self,
        ui: &mut egui::Ui,
        busy: bool,
        lookup: impl FnOnce() -> Option<OsString>,
    ) -> bool {
        let mut changed = false;
        ui.label(
            RichText::new(if self.reviewed().is_some() {
                "Local dry-run helper reviewed"
            } else {
                "CLI helper not reviewed · not bundled in native preview"
            })
            .small()
            .strong()
            .color(if self.reviewed().is_some() {
                MINT
            } else {
                WARN
            }),
        );
        ui.collapsing("Trusted local dry-run helper",|ui|{
            ui.label(RichText::new("The desktop preview does not include the separate routerune CLI. Personal VPN Connect does not need it.").small().color(MUTED));
            ui.hyperlink_to("Build the default CLI from trusted source","https://github.com/sidalikharef/routerune#start-rust-cli");
            ui.label("Absolute local executable path");
            if ui.add(egui::TextEdit::singleline(&mut self.draft).id(egui::Id::new("trusted-dry-run-helper-path")).desired_width(ui.available_width())
                .char_limit(4096).hint_text("/path/to/routerune")).changed() {
                self.reviewed=None;
                self.notice.clear();
                self.failed=false;
                changed=true;
            }
            if ui.add_enabled(!busy,egui::Button::new("Find routerune on PATH")).clicked() {
                self.reviewed=None;
                self.failed=false;
                changed=true;
                match helper_review::find_on_path(lookup().as_deref()) {
                    Ok(path) => match path.into_os_string().into_string() {
                        Ok(path) => {
                            self.draft=path;
                            self.notice="Local candidate found. Review and trust the path explicitly before previewing.".into();
                        }
                        Err(_) => {
                            self.failed=true;
                            self.notice="Candidate path could not be represented. Choose an absolute local path.".into();
                        }
                    },
                    Err(error) => { self.failed=true; self.notice=error.message().into(); }
                }
            }
            ui.label(RichText::new("Only select a CLI executable you built or obtained from a trusted source. Metadata review is not proof of authenticity or safe execution.").small().color(MUTED));
            if ui.add_enabled(!busy && !self.draft.is_empty(),egui::Button::new("Review and trust helper path")).clicked() {
                self.confirm();
                changed=true;
            }
            if self.reviewed.is_some() && ui.button("Clear reviewed helper").clicked() {
                self.reviewed=None;
                self.failed=false;
                self.notice="Local helper review cleared. No program was launched.".into();
                changed=true;
            }
        });
        if !self.notice.is_empty() {
            ui.label(RichText::new(&self.notice).small().color(if self.failed {
                WARN
            } else {
                PAPER
            }));
        }
        changed
    }

    #[cfg(all(test, not(feature = "tray"), target_os = "linux"))]
    pub(crate) fn fixture_review(&mut self, path: &Path) {
        self.draft = path.to_str().unwrap().into();
        self.confirm();
        assert!(self.reviewed.is_some());
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::{
        cell::Cell,
        fs,
        os::unix::fs::PermissionsExt,
        path::PathBuf,
        time::{SystemTime, UNIX_EPOCH},
    };

    #[test]
    fn actual_compact_helper_setup_requires_explicit_lookup_and_review() {
        let root = std::env::temp_dir().join(format!(
            "routerune-helper-ui-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        let candidate = root.join("routerune");
        fs::write(&candidate, b"synthetic metadata only; never executed").unwrap();
        fs::set_permissions(&candidate, fs::Permissions::from_mode(0o700)).unwrap();
        for size in [egui::vec2(340.0, 430.0) / 1.3, egui::vec2(390.0, 560.0)] {
            let ctx = egui::Context::default();
            ctx.style_mut(|style| style.animation_time = 0.0);
            let calls = Cell::new(0);
            let mut model = HelperUi::new(Some(candidate.clone().into_os_string()));
            assert!(model.reviewed().is_none(), "env path is just a draft");
            let draw = |model: &mut HelperUi, events| {
                ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            egui::ScrollArea::vertical().show(ui, |ui| {
                                model.render_with_lookup(ui, false, || {
                                    calls.set(calls.get() + 1);
                                    Some(std::env::join_paths([&root]).unwrap())
                                });
                            });
                        });
                    },
                )
            };
            fn position(
                frame: &egui::FullOutput,
                label: &str,
                size: egui::Vec2,
            ) -> Option<egui::Pos2> {
                frame.shapes.iter().find_map(|shape| match &shape.shape {
                    egui::Shape::Text(t) if t.galley.text() == label => {
                        let p = t.pos + t.galley.rect.center().to_vec2();
                        (shape.clip_rect.contains(p)
                            && p.x > 0.0
                            && p.x < size.x
                            && p.y > 0.0
                            && p.y < size.y)
                            .then_some(p)
                    }
                    _ => None,
                })
            }
            let reach = |model: &mut HelperUi, label: &str| {
                let mut frame = draw(model, vec![]);
                for delta in std::iter::repeat_n(-80.0, 8).chain(std::iter::repeat_n(80.0, 10)) {
                    if position(&frame, label, size).is_some() {
                        return frame;
                    }
                    let _ = draw(
                        model,
                        vec![
                            egui::Event::PointerMoved(egui::pos2(size.x / 2.0, size.y * 0.7)),
                            egui::Event::MouseWheel {
                                unit: egui::MouseWheelUnit::Point,
                                delta: egui::vec2(0.0, delta),
                                modifiers: egui::Modifiers::NONE,
                            },
                        ],
                    );
                    for _ in 0..10 {
                        frame = draw(model, vec![]);
                    }
                }
                assert!(
                    position(&frame, label, size).is_some(),
                    "unreachable {label} at {size:?}"
                );
                frame
            };
            let click = |model: &mut HelperUi, label: &str| {
                let f = reach(model, label);
                let pos = position(&f, label, size).unwrap();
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
            let _ = draw(&mut model, vec![]);
            assert_eq!(calls.get(), 0);
            let _ = click(&mut model, "Trusted local dry-run helper");
            assert_eq!(calls.get(), 0, "opening help must not search");
            let _ = click(&mut model, "Find routerune on PATH");
            assert_eq!(calls.get(), 1);
            assert!(model.reviewed().is_none(), "lookup only sets draft");
            assert_eq!(model.draft, candidate.to_str().unwrap());
            let _ = click(&mut model, "Review and trust helper path");
            assert!(model.reviewed().is_some());
            assert_eq!(calls.get(), 1);
            let _ = click(&mut model, "Clear reviewed helper");
            assert!(model.reviewed().is_none());
            assert_eq!(calls.get(), 1);
            let _ = click(&mut model, "Review and trust helper path");
            assert!(model.reviewed().is_some());
            // The actual text editor invalidates review on a keyboard edit.
            let _ = reach(&mut model, "Absolute local executable path");
            ctx.memory_mut(|memory| {
                memory.request_focus(egui::Id::new("trusted-dry-run-helper-path"))
            });
            let _ = draw(
                &mut model,
                vec![egui::Event::Key {
                    key: egui::Key::A,
                    physical_key: Some(egui::Key::A),
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::COMMAND,
                }],
            );
            let _ = draw(
                &mut model,
                vec![egui::Event::Text("unreviewed-relative".into())],
            );
            assert_eq!(model.draft, "unreviewed-relative");
            assert!(model.reviewed().is_none());
            assert_eq!(calls.get(), 1);
        }
    }
}
