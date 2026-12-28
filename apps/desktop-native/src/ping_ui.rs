use eframe::egui::{self, RichText};
use routerune_desktop_native::ping_compare::{self, Verdict};
#[derive(Default)]
pub struct PingUi {
    region: String,
    before: String,
    tunnel: String,
    after: String,
    comparable: bool,
    disconnected: bool,
}
impl PingUi {
    pub fn render(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("League of Legends / CS2: direct → tunnel → direct").strong());
        ui.label("Manual in-game samples only. This does not contact game servers, inspect the client or bypass anti-cheat.");
        ui.hyperlink_to("Riot connectivity guidance (VPNs may cause issues)","https://support.riotgames.com/en-us/league-of-legends/connectivity/basic-connections-troubleshooting-guide");
        ui.label("For LoL use a supported Windows/macOS client. Ctrl+F shows ping. Riot recommends avoiding VPNs; if you choose an authorized comparison, use non-ranked custom sessions, never switch routes during a match.");
        ui.horizontal_wrapped(|ui| {
            ui.label("Game & region");
            if ui
                .add(
                    egui::TextEdit::singleline(&mut self.region)
                        .hint_text("e.g. LoL EUW")
                        .char_limit(64),
                )
                .changed()
            {
                self.comparable = false;
            }
        });
        ui.label("Record 10–60 ping readings at the same interval (e.g. every 5s). Use the same count and server region/mode in each of three rounds; actual server instances may differ.");
        for (label, raw) in [
            ("1. Direct before", &mut self.before),
            ("2. Tunnel", &mut self.tunnel),
            ("3. Direct after", &mut self.after),
        ] {
            ui.label(label);
            if ui
                .add(
                    egui::TextEdit::multiline(raw)
                        .desired_rows(2)
                        .char_limit(2048)
                        .hint_text("Enter measured ms, separated by spaces"),
                )
                .changed()
            {
                self.comparable = false;
            }
        }
        ui.checkbox(
            &mut self.comparable,
            "Same game, region, mode, sampling interval and similar network conditions.",
        );
        ui.checkbox(
            &mut self.disconnected,
            "Tunnel caused a disconnect or connection problem.",
        );
        if self.disconnected {
            ui.label(
                RichText::new("Stop tunnel testing and keep direct if the connection fails.")
                    .strong(),
            );
        }
        if self.region.trim().is_empty() {
            ui.label("Enter the game and region first.");
            return;
        }
        match ping_compare::compare(
            &self.before,
            &self.tunnel,
            &self.after,
            self.comparable,
            self.disconnected,
        ) {
            Ok(c) => {
                ui.label(format!(
                    "Direct before: {:.1} ms median · {} ms p95",
                    c.direct_before.median_ms, c.direct_before.p95_ms
                ));
                ui.label(format!(
                    "Tunnel: {:.1} ms median · {} ms p95",
                    c.tunnel.median_ms, c.tunnel.p95_ms
                ));
                ui.label(format!(
                    "Direct after: {:.1} ms median · {} ms p95",
                    c.direct_after.median_ms, c.direct_after.p95_ms
                ));
                ui.label(format!(
                    "Conservative median difference: {:+.1} ms saved",
                    c.conservative_gain_ms
                ));
                ui.label(RichText::new(match c.verdict{Verdict::LowerInThisSample=>"Lower in these user-entered samples; repeat before drawing conclusions.",Verdict::NoClearGain=>"No clear improvement. Keep direct.",Verdict::UnstableBaseline=>"Baseline changed materially. Repeat the comparison.",Verdict::ConnectionProblem=>"Connection problem reported. Stop tunnel testing and keep direct."}).strong());
            }
            Err(e) => {
                ui.label(RichText::new(e).small());
            }
        }
        ui.label(RichText::new("Observations stay in memory; no automatic route selection, packet-loss estimate or guarantee.").small());
        if ui.button("Clear comparison").clicked() {
            *self = Self::default();
        }
    }
}
