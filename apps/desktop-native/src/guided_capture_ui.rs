use crate::{MINT, MUTED, PAPER, WARN};
use eframe::egui::{self, RichText};
use routerune_desktop_native::manual_capture::{Capture, Cue, Phase};
use std::time::{Duration, Instant};

pub struct GuidedUi {
    capture: Capture,
    target: usize,
    cue_seconds: Option<u64>,
    reading: String,
    notice: String,
    confirm_discard: bool,
    confirm_replace: bool,
}
impl Default for GuidedUi {
    fn default() -> Self {
        Self {
            capture: Capture::default(),
            target: 10,
            cue_seconds: None,
            reading: String::new(),
            notice: String::new(),
            confirm_discard: false,
            confirm_replace: false,
        }
    }
}
impl GuidedUi {
    #[cfg(test)]
    pub(crate) fn fixture_current_clear_draft(&mut self) {
        self.capture.start(10, None).unwrap();
        self.capture.log("81", Instant::now()).unwrap();
        self.reading = "82".into();
        self.confirm_replace = true;
    }

    #[cfg(test)]
    pub(crate) fn fixture_current_clear_state(&self) -> ([usize; 3], &str, bool) {
        (self.capture.counts(), &self.reading, self.confirm_replace)
    }

    pub fn invalidate_replace(&mut self) {
        self.confirm_replace = false;
    }
    pub(crate) fn has_unsaved_readings(&self) -> bool {
        !self.reading.trim().is_empty() || self.capture.counts().iter().any(|&n| n > 0)
    }
    pub(crate) fn reset_draft(&mut self) {
        self.capture.reset();
        self.reading.clear();
        self.notice.clear();
        self.confirm_discard = false;
        self.confirm_replace = false;
    }
    pub fn render(&mut self, ui: &mut egui::Ui, existing_draft: bool) -> Option<[String; 3]> {
        self.render_at(ui, existing_draft, Instant::now())
    }
    fn render_at(
        &mut self,
        ui: &mut egui::Ui,
        existing_draft: bool,
        now: Instant,
    ) -> Option<[String; 3]> {
        let mut result = None;
        ui.collapsing("Guided manual capture", |ui| {
            ui.label(RichText::new("A separate temporary draft. Enter observed readings yourself; this never starts or stops a tunnel, runs a probe, or samples a game.").small().color(MUTED));
            let phase = self.capture.phase();
            ui.label(RichText::new(phase.label()).size(16.0).strong().color(PAPER));
            ui.label(phase.instruction());
            if phase == Phase::Setup {
                ui.label("Readings in EACH round");
                ui.add(egui::DragValue::new(&mut self.target).range(10..=60).speed(1));
                ui.label("Optional local interval cue");
                egui::ComboBox::from_id_salt("capture-cue")
                    .selected_text(self.cue_seconds.map(|x| format!("{x} seconds")).unwrap_or("No cue".into()))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.cue_seconds, None, "No cue");
                        for seconds in [3, 5, 10, 15, 30, 60] {
                            ui.selectable_value(&mut self.cue_seconds, Some(seconds), format!("{seconds} seconds"));
                        }
                    });
                if ui.button("Start capture draft").clicked() {
                    self.notice = match self.capture.start(self.target, self.cue_seconds) {
                        Ok(()) => String::new(),
                        Err(e) => e.into(),
                    };
                }
            } else {
                for (label, count) in ["Direct before", "Tunnel", "Direct after"].into_iter().zip(self.capture.counts()) {
                    ui.label(RichText::new(format!("{label}: {count} / {} readings", self.capture.target())).small().color(PAPER));
                }
                if phase == Phase::Review {
                    ui.label("All three rounds have equal counts. Use the captured readings to fill the normal comparison, then confirm comparable conditions yourself.");
                    if existing_draft {
                        ui.label(RichText::new("The existing pasted/entered readings will be replaced; your saved journal and game/region label are unchanged.").small().color(WARN));
                        ui.checkbox(&mut self.confirm_replace, "Replace the existing comparison readings");
                    }
                    if ui.add_enabled(!existing_draft || self.confirm_replace, egui::Button::new("Use captured readings")).clicked() {
                        result = self.capture.reviewed_rounds();
                        if result.is_some() {
                            self.reset_draft();
                        }
                    }
                } else {
                    let full = self.capture.current().len() == self.capture.target();
                    ui.separator();
                    match self.capture.cue(now) {
                        Cue::Off => {}
                        Cue::Stopped => {
                            if ui.add_enabled(!full, egui::Button::new("Start local interval cue")).clicked() {
                                self.capture.start_cue(now);
                            }
                        }
                        Cue::Waiting(seconds) => {
                            ui.label(RichText::new(format!("Next cue in {seconds}s")).color(MUTED));
                            if ui.button("Stop cue").clicked() { self.capture.stop_cue(); }
                            ui.ctx().request_repaint_after(Duration::from_millis(250));
                        }
                        Cue::Due => {
                            ui.label(RichText::new("Cue due · log your own observation").color(MINT).strong());
                            if ui.button("Stop cue").clicked() { self.capture.stop_cue(); }
                        }
                    }
                    ui.label("One observed RTT in ms (1–10000)");
                    let response = ui.add_enabled(!full, egui::TextEdit::singleline(&mut self.reading)
                        .char_limit(8).hint_text("Type measured ms, then Enter").desired_width(ui.available_width()));
                    let enter = response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let clicked = ui.add_enabled(!full, egui::Button::new("Add reading")).clicked();
                    if !full && (enter || clicked) {
                        match self.capture.log(&self.reading, now) {
                            Ok(()) => {
                                self.reading.clear();
                                self.notice.clear();
                                if self.capture.current().len() < self.capture.target() {
                                    response.request_focus();
                                }
                            }
                            Err(e) => {
                                self.notice = e.into();
                                response.request_focus();
                            }
                        }
                    }
                    if let Some(last) = self.capture.current().last() {
                        ui.label(RichText::new(format!("Last reading: {last} ms")).small().color(PAPER));
                    }
                    if ui.add_enabled(!self.capture.current().is_empty(), egui::Button::new("Undo last reading")).clicked() {
                        self.capture.undo();
                        self.notice.clear();
                    }
                    let next = match phase {
                        Phase::DirectBefore => "Finish direct before > tunnel",
                        Phase::Tunnel => "Finish tunnel > direct after",
                        Phase::DirectAfter => "Finish direct after > review",
                        _ => unreachable!("active capture round"),
                    };
                    if ui.add_enabled(self.capture.current().len() == self.capture.target(), egui::Button::new(next)).clicked() {
                        self.notice = match self.capture.advance() {
                            Ok(()) => { self.reading.clear(); String::new() }
                            Err(e) => e.into(),
                        };
                    }
                }
                if result.is_none() {
                    if ui.button("Discard capture draft").clicked() {
                        self.confirm_discard = true;
                    }
                    if self.confirm_discard {
                        ui.label(RichText::new("Discard all temporary captured readings? Your current comparison and saved journal will not change.").small().color(WARN));
                        ui.horizontal_wrapped(|ui| {
                            if ui.button("Discard captured readings").clicked() { self.reset_draft(); }
                            if ui.button("Keep draft").clicked() { self.confirm_discard = false; }
                        });
                    }
                }
            }
            if !self.notice.is_empty() {
                ui.label(RichText::new(&self.notice).small().color(WARN));
            }
        });
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    type Output = (egui::FullOutput, Option<[String; 3]>);
    fn frame(
        ctx: &egui::Context,
        model: &mut GuidedUi,
        existing: bool,
        now: Instant,
        time: f64,
        events: Vec<egui::Event>,
    ) -> Output {
        let mut result = None;
        let output = ctx.run(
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
                    result = model.render_at(ui, existing, now);
                });
            },
        );
        (output, result)
    }
    fn find(frame: &egui::FullOutput, wanted: &str) -> Option<egui::Pos2> {
        frame
            .shapes
            .iter()
            .find_map(|s| shape_find(&s.shape, wanted))
    }
    fn shape_find(shape: &egui::Shape, wanted: &str) -> Option<egui::Pos2> {
        match shape {
            egui::Shape::Text(t) if t.galley.text() == wanted => {
                Some(t.pos + t.galley.rect.center().to_vec2())
            }
            egui::Shape::Vec(items) => items.iter().find_map(|item| shape_find(item, wanted)),
            _ => None,
        }
    }
    struct Harness {
        ctx: egui::Context,
        model: GuidedUi,
        now: Instant,
        time: f64,
        existing: bool,
    }
    impl Harness {
        fn new(existing: bool) -> Self {
            Self {
                ctx: egui::Context::default(),
                model: GuidedUi::default(),
                now: Instant::now(),
                time: 0.0,
                existing,
            }
        }
        fn draw(&mut self, events: Vec<egui::Event>) -> Output {
            self.time += 0.3;
            frame(
                &self.ctx,
                &mut self.model,
                self.existing,
                self.now,
                self.time,
                events,
            )
        }
        fn click(&mut self, frame: &egui::FullOutput, label: &str) -> Output {
            let pos =
                find(frame, label).unwrap_or_else(|| panic!("missing rendered control: {label}"));
            let event = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            self.draw(vec![egui::Event::PointerMoved(pos), event(true)]);
            let (_, result) = self.draw(vec![event(false)]);
            let (output, second) = self.draw(vec![]);
            (output, result.or(second))
        }
        fn open(&mut self) -> egui::FullOutput {
            self.draw(vec![]);
            let (f, _) = self.draw(vec![]);
            self.click(&f, "Guided manual capture").0
        }
    }
    #[test]
    fn rendered_capture_accepts_keyboard_observation_and_never_creates_timer_samples() {
        let mut h = Harness::new(false);
        h.model.cue_seconds = Some(5);
        let f = h.open();
        let (f, _) = h.click(&f, "Start capture draft");
        assert_eq!(h.model.capture.phase(), Phase::DirectBefore);
        let (f, _) = h.click(&f, "Start local interval cue");
        assert!(find(&f, "Next cue in 5s").is_some());
        h.now += Duration::from_secs(12);
        let (f, _) = h.draw(vec![]);
        assert!(find(&f, "Cue due · log your own observation").is_some());
        assert_eq!(h.model.capture.counts(), [0, 0, 0]);
        let (f, _) = h.click(&f, "Add reading");
        assert!(find(&f, "Use numeric ping values from 1 to 10000 ms.").is_some());
        let (_, _) = h.click(&f, "Type measured ms, then Enter");
        let _ = h.draw(vec![egui::Event::Text("72".into())]);
        let enter = egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: Some(egui::Key::Enter),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let (f, _) = h.draw(vec![enter]);
        assert_eq!(h.model.capture.current(), &[72]);
        assert!(find(&f, "Last reading: 72 ms").is_some());
        let (f, _) = h.click(&f, "Undo last reading");
        assert_eq!(h.model.capture.counts(), [0, 0, 0]);
        let (f, _) = h.click(&f, "Finish direct before > tunnel");
        assert_eq!(h.model.capture.phase(), Phase::DirectBefore);
        let (f, _) = h.click(&f, "Discard capture draft");
        assert!(find(&f, "Discard captured readings").is_some());
        let (f, _) = h.click(&f, "Keep draft");
        assert_eq!(h.model.capture.phase(), Phase::DirectBefore);
        let (f, _) = h.click(&f, "Discard capture draft");
        let (_, result) = h.click(&f, "Discard captured readings");
        assert!(result.is_none());
        assert_eq!(h.model.capture.phase(), Phase::Setup);
    }
    #[test]
    fn actual_phase_buttons_require_complete_rounds_and_explicit_draft_replacement() {
        let mut h = Harness::new(true);
        let f = h.open();
        let _ = h.click(&f, "Start capture draft");
        for (phase, next, value) in [
            (Phase::DirectBefore, "Finish direct before > tunnel", "80"),
            (Phase::Tunnel, "Finish tunnel > direct after", "60"),
            (Phase::DirectAfter, "Finish direct after > review", "82"),
        ] {
            assert_eq!(h.model.capture.phase(), phase);
            // Core tests cover each typed validation; render the real next action.
            for _ in 0..10 {
                h.model.capture.log(value, h.now).unwrap();
            }
            let (f, _) = h.draw(vec![]);
            let _ = h.click(&f, next);
        }
        assert_eq!(h.model.capture.phase(), Phase::Review);
        let (f, _) = h.draw(vec![]);
        let (f, result) = h.click(&f, "Use captured readings");
        assert!(result.is_none());
        let _ = h.click(&f, "Replace the existing comparison readings");
        h.model.invalidate_replace(); // Current paste was edited independently.
        let (f, _) = h.draw(vec![]);
        let (f, result) = h.click(&f, "Use captured readings");
        assert!(result.is_none());
        let (f, _) = h.click(&f, "Replace the existing comparison readings");
        let (_, result) = h.click(&f, "Use captured readings");
        let [a, b, c] = result.unwrap();
        assert_eq!(a, ["80"; 10].join(" "));
        assert_eq!(b, ["60"; 10].join(" "));
        assert_eq!(c, ["82"; 10].join(" "));
        assert_eq!(h.model.capture.phase(), Phase::Setup);
    }
    #[test]
    fn empty_guided_setup_is_not_unsaved_work_but_readings_are() {
        let mut ui = GuidedUi::default();
        assert!(!ui.has_unsaved_readings());
        ui.capture.start(10, None).unwrap();
        assert!(!ui.has_unsaved_readings());
        ui.reading = "73".into();
        assert!(ui.has_unsaved_readings());
        ui.reading.clear();
        ui.capture.log("73", Instant::now()).unwrap();
        assert!(ui.has_unsaved_readings());
        ui.reset_draft();
        assert!(!ui.has_unsaved_readings());
    }
}
