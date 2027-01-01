use crate::{MINT, MUTED, WARN};
use eframe::egui::{self, RichText};
use routerune_desktop_native::comparison_csv::{self, ReviewedCsv, HEADER, MAX_BYTES};

#[derive(Default)]
pub(crate) struct CsvImportUi {
    raw: String,
    reviewed: Option<ReviewedCsv>,
    authorized: bool,
    replace: bool,
    notice: String,
}

impl CsvImportUi {
    #[cfg(test)]
    pub(crate) fn fixture_current_clear_draft(&mut self) {
        self.raw = format!("{HEADER}\n{}", ["80,90,82"; 10].join("\n"));
        self.reviewed = Some(comparison_csv::review(&self.raw).unwrap());
        self.authorized = true;
        self.replace = true;
    }

    #[cfg(test)]
    pub(crate) fn fixture_current_clear_state(&self) -> (&str, bool, bool, bool) {
        (
            &self.raw,
            self.reviewed.is_some(),
            self.authorized,
            self.replace,
        )
    }

    pub(crate) fn has_pending_paste(&self) -> bool {
        !self.raw.trim().is_empty()
    }
    pub(crate) fn discard_paste(&mut self) {
        self.raw.clear();
        self.invalidate_review();
    }
    pub fn invalidate_replace(&mut self) {
        self.replace = false;
    }

    fn invalidate_review(&mut self) {
        self.reviewed = None;
        self.authorized = false;
        self.replace = false;
        self.notice.clear();
    }

    pub fn render(&mut self, ui: &mut egui::Ui, existing_draft: bool) -> Option<[String; 3]> {
        let mut result = None;
        ui.collapsing("Spreadsheet comparison import", |ui| {
            ui.label(RichText::new("Copy the blank CSV template into a spreadsheet, fill 10–60 complete rows with your own observed integer RTTs (1–10000 ms), then paste plain comma-separated CSV here. No metadata, formulas, quotes, tabs or blank rows. Nothing is collected, saved or exported automatically.").small().color(MUTED));
            ui.label(RichText::new(HEADER).small().monospace());
            if ui.button("Copy blank CSV template").clicked() {
                ui.ctx().copy_text(comparison_csv::blank_template());
                self.notice = "Blank template copied; no readings exported.".into();
            }
            let changed = egui::ScrollArea::vertical().id_salt("manual-csv-paste").max_height(116.0)
                .show(ui, |ui| ui.add(egui::TextEdit::multiline(&mut self.raw)
                    .id(egui::Id::new("comparison-csv-entry"))
                    .desired_rows(3).desired_width(ui.available_width())
                    // One sentinel beyond the byte cap prevents a truncated oversized
                    // paste from silently becoming a valid prefix.
                    .char_limit(MAX_BYTES + 1).hint_text("Paste completed CSV here")).changed()).inner;
            if changed { self.invalidate_review(); }
            if ui.add_enabled(!self.raw.is_empty(), egui::Button::new("Review spreadsheet CSV")).clicked() {
                self.invalidate_review();
                match comparison_csv::review(&self.raw) {
                    Ok(reviewed) => {
                        self.reviewed = Some(reviewed);
                        self.notice = "Reviewed only; current comparison unchanged.".into();
                    }
                    Err(error) => self.notice = error.into(),
                }
            }
            if let Some(reviewed) = &self.reviewed {
                for (label, stats) in ["Direct before", "Tunnel", "Direct after"].into_iter().zip(reviewed.stats) {
                    ui.label(RichText::new(format!("{label}: {} samples · median {:.1} ms · p95 {} ms", stats.count, stats.median_ms, stats.p95_ms)).small().color(MINT));
                }
                ui.checkbox(&mut self.authorized, "These are my authorized, manually observed readings.");
                if existing_draft {
                    ui.label(RichText::new("Import replaces the three current rounds but keeps the game/region label, connection-problem caution and saved journal. Confirm comparable conditions again afterward.").small().color(WARN));
                    ui.checkbox(&mut self.replace, "Replace current comparison with reviewed CSV.");
                }
                if ui.add_enabled(self.authorized && (!existing_draft || self.replace), egui::Button::new("Use reviewed CSV")).clicked() {
                    result = self.reviewed.take().map(|r| r.rounds);
                    self.raw.clear();
                    self.invalidate_review();
                }
            }
            if !self.raw.is_empty() && ui.button("Clear CSV paste").clicked() {
                self.raw.clear();
                self.invalidate_review();
            }
            if !self.notice.is_empty() {
                ui.label(RichText::new(&self.notice).small().color(MUTED));
            }
        });
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    type Output = (egui::FullOutput, Option<[String; 3]>);
    struct Harness {
        model: CsvImportUi,
        ctx: egui::Context,
        time: f64,
    }
    fn find(output: &egui::FullOutput, wanted: &str) -> Option<egui::Pos2> {
        fn shape_find(shape: &egui::Shape, wanted: &str) -> Option<egui::Pos2> {
            match shape {
                egui::Shape::Text(t) if t.galley.text() == wanted => {
                    Some(t.pos + t.galley.rect.center().to_vec2())
                }
                egui::Shape::Vec(items) => items.iter().find_map(|item| shape_find(item, wanted)),
                _ => None,
            }
        }
        output
            .shapes
            .iter()
            .find_map(|s| shape_find(&s.shape, wanted))
    }
    impl Harness {
        fn new() -> Self {
            Self {
                model: CsvImportUi::default(),
                ctx: egui::Context::default(),
                time: 0.0,
            }
        }
        fn draw(&mut self, events: Vec<egui::Event>) -> Output {
            self.time += 0.3;
            let mut result = None;
            let output = self.ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(390.0, 1200.0),
                    )),
                    time: Some(self.time),
                    events,
                    ..Default::default()
                },
                |c| {
                    egui::CentralPanel::default()
                        .show(c, |ui| result = self.model.render(ui, true));
                },
            );
            (output, result)
        }
        fn click(
            &mut self,
            frame: &egui::FullOutput,
            label: &str,
        ) -> (
            egui::FullOutput,
            Option<[String; 3]>,
            Vec<egui::OutputCommand>,
        ) {
            let pos = find(frame, label).unwrap_or_else(|| panic!("missing control: {label}"));
            let event = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            self.draw(vec![egui::Event::PointerMoved(pos), event(true)]);
            let (released, result) = self.draw(vec![event(false)]);
            let (settled, second) = self.draw(vec![]);
            (
                settled,
                result.or(second),
                released.platform_output.commands,
            )
        }
        fn open(&mut self) -> egui::FullOutput {
            self.draw(vec![]);
            let (f, _) = self.draw(vec![]);
            self.click(&f, "Spreadsheet comparison import").0
        }
    }
    #[test]
    fn actual_clipboard_paste_requires_review_authorization_and_current_replacement() {
        let mut h = Harness::new();
        let f = h.open();
        let (f, _, commands) = h.click(&f, "Copy blank CSV template");
        assert!(commands.contains(&egui::OutputCommand::CopyText(
            comparison_csv::blank_template()
        )));
        let _ = h.click(&f, "Paste completed CSV here");
        let valid = format!("{HEADER}\n{}", "80,60,82\n".repeat(10));
        let (f, _) = h.draw(vec![egui::Event::Paste(valid.clone())]);
        assert_eq!(h.model.raw, valid);
        let (f, result, _) = h.click(&f, "Review spreadsheet CSV");
        assert!(result.is_none());
        assert!(h.model.reviewed.is_some());
        let (f, result, _) = h.click(&f, "Use reviewed CSV");
        assert!(result.is_none());
        let (f, _, _) = h.click(&f, "These are my authorized, manually observed readings.");
        let (f, result, _) = h.click(&f, "Use reviewed CSV");
        assert!(result.is_none());
        let _ = h.click(&f, "Replace current comparison with reviewed CSV.");
        h.model.invalidate_replace();
        let (f, _) = h.draw(vec![]);
        let (f, result, _) = h.click(&f, "Use reviewed CSV");
        assert!(result.is_none());
        let (f, _, _) = h.click(&f, "Replace current comparison with reviewed CSV.");
        let (_, result, _) = h.click(&f, "Use reviewed CSV");
        let [a, b, c] = result.unwrap();
        assert_eq!(a, ["80"; 10].join(" "));
        assert_eq!(b, ["60"; 10].join(" "));
        assert_eq!(c, ["82"; 10].join(" "));
        assert!(h.model.raw.is_empty() && h.model.reviewed.is_none());
    }

    #[test]
    fn oversized_clipboard_prefix_never_becomes_valid_and_edit_invalidates_review() {
        let mut h = Harness::new();
        let _ = h.open();
        h.ctx
            .memory_mut(|m| m.request_focus(egui::Id::new("comparison-csv-entry")));
        let valid = format!("{HEADER}\n{}", "80,60,82\n".repeat(10));
        let (f, _) = h.draw(vec![egui::Event::Paste(valid)]);
        let (f, _, _) = h.click(&f, "Review spreadsheet CSV");
        let (f, _, _) = h.click(&f, "These are my authorized, manually observed readings.");
        let _ = h.click(&f, "Replace current comparison with reviewed CSV.");
        assert!(h.model.authorized && h.model.replace);
        h.ctx
            .memory_mut(|m| m.request_focus(egui::Id::new("comparison-csv-entry")));
        let (f, _) = h.draw(vec![egui::Event::Text("x".into())]);
        assert!(!h.model.authorized && !h.model.replace && h.model.reviewed.is_none());
        // Clear via actual button and re-paste an oversized string.
        let _ = h.click(&f, "Clear CSV paste");
        assert!(!h.model.authorized && !h.model.replace && h.model.reviewed.is_none());
        h.ctx
            .memory_mut(|m| m.request_focus(egui::Id::new("comparison-csv-entry")));
        let oversized = format!(
            "{HEADER}\n{}{}",
            "80,60,82\n".repeat(10),
            "x".repeat(MAX_BYTES + 100)
        );
        let (f, _) = h.draw(vec![egui::Event::Paste(oversized)]);
        assert!(h.model.raw.len() > MAX_BYTES);
        let (_, result, _) = h.click(&f, "Review spreadsheet CSV");
        assert!(result.is_none() && h.model.reviewed.is_none());
        assert_eq!(h.model.notice, "CSV exceeds the 2 KiB limit.");
    }
    #[test]
    fn pending_paste_counts_even_if_invalid_and_explicit_discard_removes_only_draft() {
        let mut ui = CsvImportUi::default();
        assert!(!ui.has_pending_paste());
        ui.raw = "invalid partial CSV".into();
        assert!(ui.has_pending_paste());
        ui.discard_paste();
        assert!(!ui.has_pending_paste() && ui.reviewed.is_none());
    }
}
