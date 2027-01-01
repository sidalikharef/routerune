//! Local platform setup guidance only. Navigation is a session-local UI
//! preference, not proof that a prerequisite is installed or confirmed.
use crate::{CARD, MINT, MUTED, PAPER, WARN};
use eframe::egui::{self, RichText};
use routerune_desktop_native::tunnel_status::ConnectReadiness;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Platform {
    Linux,
    Windows,
}
impl Platform {
    pub(crate) fn current() -> Self {
        if cfg!(target_os = "windows") {
            Self::Windows
        } else {
            Self::Linux
        }
    }
    fn title(self) -> &'static str {
        match self {
            Self::Linux => "Linux · NetworkManager",
            Self::Windows => "Windows · WireGuard",
        }
    }
    fn docs(self) -> (&'static str, &'static str) {
        match self {
            Self::Linux => ("Detailed Linux setup", "https://github.com/sidalikharef/routerune/tree/develop/apps/desktop-native#fedora-first-connection-proton-or-your-own-relay"),
            Self::Windows => ("Detailed Windows setup", "https://github.com/sidalikharef/routerune/tree/develop/apps/desktop-native#windows-first-connection"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Step {
    #[default]
    Prerequisites,
    Prepare,
    Review,
}
impl Step {
    fn heading(self) -> &'static str {
        match self {
            Self::Prerequisites => "1 of 3 · Prerequisites",
            Self::Prepare => "2 of 3 · Prepare your profile",
            Self::Review => "3 of 3 · Review local inspection",
        }
    }
}

#[derive(Default)]
pub(crate) struct SetupGuide {
    step: Step,
}
impl SetupGuide {
    /// Returns true only on the explicit request to scroll back to the
    /// existing profile controls; never invokes a scan or any OS action.
    pub(crate) fn render(
        &mut self,
        ui: &mut egui::Ui,
        platform: Platform,
        readiness: ConnectReadiness,
    ) -> bool {
        let mut return_to_controls = false;
        egui::Frame::new().fill(CARD).corner_radius(8).inner_margin(9).show(ui, |ui| {
            ui.label(RichText::new(platform.title()).small().color(MINT).strong());
            ui.label(RichText::new(self.step.heading()).strong().color(PAPER));
            ui.label(RichText::new("Manual guide, not an installation or completed checklist. No hosted relays or accounts are provided.").small().color(MUTED));
            match (platform, self.step) {
                (Platform::Linux, Step::Prerequisites) => {
                    ui.label("Use your local Linux desktop with NetworkManager and WireGuard support.");
                    ui.label("Have your own authorized WireGuard configuration. Keep its private key in your local file.");
                    ui.label("Optional only: curl is required for the separately authorized bound IPv4 HTTPS check. Connect itself does not require that check.");
                }
                (Platform::Windows, Step::Prerequisites) => {
                    ui.label("Use the official signed WireGuard for Windows client, installed separately by you or your administrator.");
                    ui.hyperlink_to("Official WireGuard downloads", "https://www.wireguard.com/install/");
                    ui.label("Have your own authorized WireGuard configuration. Keep its private key local; do not enable dangerous script execution.");
                }
                (Platform::Linux, Step::Prepare) => {
                    ui.label("Import your authorized WireGuard configuration using NetworkManager.");
                    ui.label("Use a dedicated profile and disable autoconnect. Stop other active VPNs in system settings before continuing.");
                    ui.label(RichText::new("Do this on your local desktop, not via a remote session or during a match. Profile import may enable a VPN.").small().color(WARN));
                }
                (Platform::Windows, Step::Prepare) => {
                    ui.label("Have your owner or administrator prepare a dedicated rr- WireGuard tunnel service with manual startup; follow the detailed setup instructions and keep config permissions restricted.");
                    ui.label("Stop other active or transitioning WireGuard services in the official client before continuing.");
                    ui.label(RichText::new("The official service setup may briefly activate your tunnel. Do this on your local desktop, not remotely or during a match.").small().color(WARN));
                }
                (_, Step::Review) => {
                    ui.label("Return to the existing profile controls. Refresh the local inspection yourself if needed, choose the eligible profile and explicitly confirm routing scope.");
                    ui.label(RichText::new("Observed next step").small().strong().color(PAPER));
                    ui.label(RichText::new(readiness.guidance()).small().color(if readiness.enabled() { MINT } else { WARN }));
                    ui.label(RichText::new("The personal profile can affect all device traffic. Readiness is not OS authorization, activation, game-only routing or proof of lower ping.").small().color(MUTED));
                    if ui.button("Return to profile controls").clicked() { return_to_controls = true; }
                }
            }
            let (label,url)=platform.docs();
            ui.hyperlink_to(label,url);
            ui.horizontal_wrapped(|ui| {
                if ui.add_enabled(self.step != Step::Prerequisites,egui::Button::new("Back")).clicked() {
                    self.step = match self.step { Step::Review=>Step::Prepare, _=>Step::Prerequisites };
                }
                if ui.add_enabled(self.step != Step::Review,egui::Button::new("Next")).clicked() {
                    self.step=match self.step { Step::Prerequisites=>Step::Prepare, _=>Step::Review };
                }
            });
        });
        return_to_controls
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn text_pos(frame: &egui::FullOutput, wanted: &str) -> Option<egui::Pos2> {
        fn find(s: &egui::Shape, wanted: &str) -> Option<egui::Pos2> {
            match s {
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
    fn actual_guide_navigation_for_both_platforms_never_claims_install_or_activation() {
        for platform in [Platform::Linux, Platform::Windows] {
            for width in [260.0, 340.0, 390.0] {
                let ctx = egui::Context::default();
                let mut guide = SetupGuide::default();
                let mut time = 0.0;
                let mut draw = |guide: &mut SetupGuide, events| {
                    time += 0.3;
                    let mut jump = false;
                    let f = ctx.run(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(width, 750.0),
                            )),
                            time: Some(time),
                            events,
                            ..Default::default()
                        },
                        |c| {
                            egui::CentralPanel::default().show(c, |ui| {
                                jump = guide.render(
                                    ui,
                                    platform,
                                    ConnectReadiness::InspectionUnavailable,
                                )
                            });
                        },
                    );
                    (f, jump)
                };
                let _ = draw(&mut guide, vec![]);
                let (f, _) = draw(&mut guide, vec![]);
                assert!(text_pos(&f, platform.title()).is_some());
                assert!(text_pos(&f, platform.docs().0).is_some());
                assert!(text_pos(&f,match platform{
                    Platform::Linux=>"Use your local Linux desktop with NetworkManager and WireGuard support.",
                    Platform::Windows=>"Use the official signed WireGuard for Windows client, installed separately by you or your administrator.",
                }).is_some());
                let mut click = |guide: &mut SetupGuide, f: &egui::FullOutput, label: &str| {
                    let pos = text_pos(f, label)
                        .unwrap_or_else(|| panic!("Missing setup control {label}"));
                    assert!(pos.x > 0.0 && pos.x < width);
                    let event = |pressed| egui::Event::PointerButton {
                        pos,
                        pressed,
                        button: egui::PointerButton::Primary,
                        modifiers: egui::Modifiers::NONE,
                    };
                    let _ = draw(guide, vec![egui::Event::PointerMoved(pos), event(true)]);
                    let (_, jump) = draw(guide, vec![event(false)]);
                    let (f, second) = draw(guide, vec![]);
                    (f, jump || second)
                };
                let (f, jump) = click(&mut guide, &f, "Next");
                assert_eq!(guide.step, Step::Prepare);
                assert!(!jump);
                let (f, jump) = click(&mut guide, &f, "Back");
                assert_eq!(guide.step, Step::Prerequisites);
                assert!(!jump);
                let (f, _) = click(&mut guide, &f, "Next");
                let (f, jump) = click(&mut guide, &f, "Next");
                assert_eq!(guide.step, Step::Review);
                assert!(!jump);
                assert!(text_pos(&f, ConnectReadiness::InspectionUnavailable.guidance()).is_some());
                let (_, jump) = click(&mut guide, &f, "Return to profile controls");
                assert!(jump);
                assert_eq!(guide.step, Step::Review);
            }
        }
    }
}
