use crate::{CARD, MINT, MUTED, WARN};
use eframe::egui::{self, RichText};
use routerune_desktop_native::{Action, Plan};

pub(crate) fn render(ui: &mut egui::Ui, plan: &Plan) -> bool {
    egui::Frame::new().fill(CARD).corner_radius(10).inner_margin(10).show(ui, |ui| {
        ui.label(RichText::new("DRY RUN ONLY").strong().color(MINT));
        let action = match plan.action() {
            Action::Connect => "Connect plan",
            Action::Disconnect => "Disconnect plan",
        };
        ui.label(RichText::new(format!("{action} · {} planned steps", plan.steps().len())).strong().size(16.0));
        ui.label(RichText::new("No steps executed. Not connected. No route, handshake or performance verified.").small().color(WARN));
        ui.collapsing("Review planned operation categories", |ui| {
            for (index, step) in plan.steps().iter().enumerate() {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(format!("{:02}", index + 1)).small().strong().color(MUTED));
                    ui.label(step.label());
                });
            }
            ui.label(RichText::new("These are ordered intentions, not observed actions or executable instructions.").small().color(MUTED));
        });
        let copy = ui.button("Copy redacted dry-run plan").clicked();
        ui.label(RichText::new("Copy excludes local IDs, interface names, addresses and configuration values. Nothing is sent.").small().color(MUTED));
        copy
    }).inner
}

#[cfg(test)]
mod tests {
    use super::*;
    use routerune_desktop_native::parse_plan;

    fn fixture(action: Action) -> Plan {
        let steps: &[&str] = match action {
            Action::Connect => &[
                "ReserveOwnedIdentity",
                "CreateNamespace",
                "CreateWireGuardLink",
                "MoveLinkIntoNamespace",
                "ConfigureWireGuard",
                "BringLoopbackUp",
                "ConfigureAddresses",
                "ConfigureMtu",
                "BringLinkUp",
                "InstallNamespaceRoutes",
                "VerifyNamespaceIsolation",
                "MarkReady",
            ],
            Action::Disconnect => &[
                "AssertOwnedIdentity",
                "StopOwnedProcesses",
                "DeleteOwnedLink",
                "DeleteOwnedNamespace",
                "ReleaseOwnership",
            ],
        };
        let json = serde_json::json!({"version":1,"action":action.name(),"status":"planned","connected":false,"changes_applied":false,"namespace":"rr-private123","interface":"rrwgprivate123","steps":steps});
        parse_plan(json.to_string().as_bytes(), action).unwrap()
    }
    fn pos(frame: &egui::FullOutput, wanted: &str) -> Option<egui::Pos2> {
        fn find(shape: &egui::Shape, wanted: &str) -> Option<egui::Pos2> {
            match shape {
                egui::Shape::Text(t) if t.galley.text() == wanted => {
                    Some(t.pos + t.galley.rect.center().to_vec2())
                }
                egui::Shape::Vec(items) => items.iter().find_map(|s| find(s, wanted)),
                _ => None,
            }
        }
        frame.shapes.iter().find_map(|s| find(&s.shape, wanted))
    }
    #[test]
    fn actual_preview_renders_only_planned_categories_and_copies_redacted_contract() {
        for (action, expected_count) in [(Action::Connect, 12), (Action::Disconnect, 5)] {
            for width in [260.0, 340.0, 390.0] {
                let ctx = egui::Context::default();
                let plan = fixture(action);
                let mut t = 0.0;
                let mut draw = |events| {
                    t += 0.3;
                    ctx.run(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(width, 1000.0),
                            )),
                            time: Some(t),
                            events,
                            ..Default::default()
                        },
                        |c| {
                            egui::CentralPanel::default().show(c, |ui| {
                                if render(ui, &plan) {
                                    c.copy_text(plan.redacted_json().unwrap());
                                }
                            });
                        },
                    )
                };
                let _ = draw(vec![]);
                let f = draw(vec![]);
                assert!(pos(&f, "DRY RUN ONLY").is_some());
                assert!(pos(&f,"No steps executed. Not connected. No route, handshake or performance verified.").is_some());
                let at = pos(&f, "Review planned operation categories").unwrap();
                let event = |pos, pressed| egui::Event::PointerButton {
                    pos,
                    pressed,
                    button: egui::PointerButton::Primary,
                    modifiers: egui::Modifiers::NONE,
                };
                let _ = draw(vec![egui::Event::PointerMoved(at), event(at, true)]);
                let _ = draw(vec![event(at, false)]);
                let f = draw(vec![]);
                let positions: Vec<_> = plan
                    .steps()
                    .iter()
                    .map(|step| pos(&f, step.label()).unwrap())
                    .collect();
                assert_eq!(positions.len(), expected_count);
                assert!(positions.windows(2).all(|p| p[0].y < p[1].y));
                assert!(positions.iter().all(|p| p.x > 0.0 && p.x < width));
                assert!(pos(&f, "rr-private123").is_none() && pos(&f, "rrwgprivate123").is_none());
                let at = pos(&f, "Copy redacted dry-run plan").unwrap();
                let _ = draw(vec![egui::Event::PointerMoved(at), event(at, true)]);
                let output = draw(vec![event(at, false)]);
                let raw = output
                    .platform_output
                    .commands
                    .iter()
                    .find_map(|cmd| match cmd {
                        egui::OutputCommand::CopyText(text) => Some(text),
                        _ => None,
                    })
                    .unwrap();
                assert!(
                    !raw.contains("private123")
                        && !raw.contains("namespace\":")
                        && !raw.contains("interface\":")
                );
                let value: serde_json::Value = serde_json::from_str(raw).unwrap();
                assert_eq!(value["connected"], false);
                assert_eq!(value["changes_applied"], false);
                assert_eq!(
                    value["planned_steps"].as_array().unwrap().len(),
                    expected_count
                );
            }
        }
    }
}
