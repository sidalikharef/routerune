use crate::{MINT, MUTED, PAPER};
use eframe::egui::{self, Color32, RichText};
use routerune_desktop_native::ping_compare::ObservationSequence;

const DIRECT: Color32 = Color32::from_rgb(158, 176, 197);
const AFTER: Color32 = Color32::from_rgb(183, 203, 244);

fn point(rect: egui::Rect, index: usize, count: usize, value: u32, maximum: u32) -> egui::Pos2 {
    egui::pos2(
        egui::lerp(rect.x_range(), index as f32 / (count - 1) as f32),
        egui::lerp(rect.y_range(), 1.0 - value as f32 / maximum as f32),
    )
}
fn plot(ui: &mut egui::Ui, values: &[u32], maximum: u32, color: Color32) {
    let width = ui.available_width().max(10.0);
    let (outer, _) = ui.allocate_exact_size(egui::vec2(width, 87.0), egui::Sense::hover());
    // Keep actual marker radius inside the allocated chart at all bounds.
    let axis = outer.shrink(4.0);
    let painter = ui.painter_at(outer);
    let grid = egui::Stroke::new(1.0_f32, MUTED.gamma_multiply(0.45));
    painter.line_segment([axis.left_bottom(), axis.right_bottom()], grid);
    painter.line_segment([axis.left_top(), axis.left_bottom()], grid);
    painter.line_segment([axis.left_top(), axis.right_top()], grid);
    for (index, value) in values.iter().enumerate() {
        painter.circle_filled(
            point(axis, index, values.len(), *value, maximum),
            2.5,
            color,
        );
    }
    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new(format!("Index 0–{} · RTT 0–{maximum} ms", values.len() - 1))
                .small()
                .color(MUTED),
        );
    });
}
pub(crate) fn observation_chart(ui: &mut egui::Ui, rounds: [&str; 3], comparable: bool) {
    // The same bounded parser validates all rounds and preserves order before
    // drawing; no cached plot can survive editing or revoking confirmation.
    let Ok(sequence) = ObservationSequence::from_confirmed(rounds, comparable) else {
        return;
    };
    ui.collapsing("Current observation sequence", |ui| {
        ui.label(RichText::new("Three separate rounds · identical axis units. Each dot is an entered RTT. Entry index starts at 0; it is not elapsed time. The points are not simultaneous and do not measure packet loss or jitter.").small().color(MUTED));
        let max = sequence.scale_max_ms();
        ui.label(RichText::new(format!("Shared RTT scale: 0–{max} ms")).strong().color(PAPER));
        for ((label, color), values) in [("Direct before", DIRECT), ("Tunnel", MINT), ("Direct after", AFTER)].into_iter().zip(sequence.rounds()) {
            let low = values.iter().min().expect("validated nonempty");
            let high = values.iter().max().expect("validated nonempty");
            ui.label(RichText::new(format!("{label} · {} observations", values.len())).strong().color(PAPER));
            ui.label(RichText::new(format!("Observed range: {low}–{high} ms")).small().color(MUTED));
            plot(ui, values, max, color);
            ui.push_id(label, |ui| {
                ui.collapsing(format!("Exact readings · {label}"), |ui| {
                    ui.label(RichText::new("Entry index : RTT in ms").small().color(MUTED));
                    for (row, chunk) in values.chunks(5).enumerate() {
                        ui.horizontal_wrapped(|ui| {
                            for (col, value) in chunk.iter().enumerate() {
                                ui.label(format!("{}: {value}", row * 5 + col));
                            }
                        });
                    }
                });
            });
        }
        ui.label(RichText::new("Current manual entries only. Never added to saved history or redacted reports.").small().color(MUTED));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    type Draw<'a> = dyn FnMut([&str; 3], bool, Vec<egui::Event>) -> egui::FullOutput + 'a;

    fn text_pos(frame: &egui::FullOutput, wanted: &str) -> Option<egui::Pos2> {
        fn find(shape: &egui::Shape, wanted: &str) -> Option<egui::Pos2> {
            match shape {
                egui::Shape::Text(t) if t.galley.text() == wanted => {
                    Some(t.pos + t.galley.rect.center().to_vec2())
                }
                egui::Shape::Vec(items) => items.iter().find_map(|item| find(item, wanted)),
                _ => None,
            }
        }
        frame.shapes.iter().find_map(|s| find(&s.shape, wanted))
    }

    fn circles(frame: &egui::FullOutput, color: Color32) -> Vec<egui::Pos2> {
        fn collect(shape: &egui::Shape, color: Color32, output: &mut Vec<egui::Pos2>) {
            match shape {
                egui::Shape::Circle(c) if c.fill == color && c.radius == 2.5 => {
                    output.push(c.center)
                }
                egui::Shape::Vec(items) => {
                    for item in items {
                        collect(item, color, output);
                    }
                }
                _ => {}
            }
        }
        let mut points = Vec::new();
        for shape in &frame.shapes {
            collect(&shape.shape, color, &mut points);
        }
        points
    }

    #[test]
    fn actual_three_plots_keep_order_shared_scale_and_clear_when_confirmation_revoked() {
        let rounds = [
            "10 20 10 50 10000 60 70 80 90 100",
            "1 2 3 4 5 6 7 8 9 10",
            "100 90 80 70 60 50 40 30 20 10",
        ];
        for width in [260.0, 340.0, 390.0] {
            let ctx = egui::Context::default();
            let mut time = 0.0;
            let mut draw = |values: [&str; 3], comparable: bool, events: Vec<egui::Event>| {
                time += 0.3;
                ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(width, 1700.0),
                        )),
                        time: Some(time),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default()
                            .show(ctx, |ui| observation_chart(ui, values, comparable));
                    },
                )
            };
            let _ = draw(rounds, true, vec![]);
            let frame = draw(rounds, true, vec![]);
            let click = |draw: &mut Draw<'_>, frame: &egui::FullOutput, label: &str| {
                let pos = text_pos(frame, label).unwrap_or_else(|| panic!("Missing {label}"));
                let button = |pressed| egui::Event::PointerButton {
                    pos,
                    pressed,
                    button: egui::PointerButton::Primary,
                    modifiers: egui::Modifiers::NONE,
                };
                let _ = draw(
                    rounds,
                    true,
                    vec![egui::Event::PointerMoved(pos), button(true)],
                );
                let _ = draw(rounds, true, vec![button(false)]);
                draw(rounds, true, vec![])
            };
            let frame = click(&mut draw, &frame, "Current observation sequence");
            assert!(text_pos(&frame, "Shared RTT scale: 0–10000 ms").is_some());
            let a = circles(&frame, DIRECT);
            let b = circles(&frame, MINT);
            let c = circles(&frame, AFTER);
            assert_eq!([a.len(), b.len(), c.len()], [10; 3]);
            for points in [&a, &b, &c] {
                assert!(points.windows(2).all(|p| p[0].x < p[1].x));
                assert!(points
                    .iter()
                    .all(|p| p.x > 0.0 && p.x < width && p.y > 0.0 && p.y < 1700.0));
                assert!((points.first().unwrap().x - a[0].x).abs() < 0.01);
                assert!((points.last().unwrap().x - a[9].x).abs() < 0.01);
            }
            // Same input difference (10 -> 20) maps to same vertical delta
            // regardless of round. A 10000-ms spike remains a full-scale point.
            let dy_before = a[0].y - a[1].y;
            let dy_after = c[9].y - c[8].y;
            assert!((dy_before - dy_after).abs() < 0.001);
            assert!(a[4].y < a[0].y - 70.0);
            assert!(b[0].y - b[9].y < 0.1);
            let frame = click(&mut draw, &frame, "Exact readings · Direct before");
            assert!(text_pos(&frame, "4: 10000").is_some());
            assert!(text_pos(&frame, "0: 10").is_some());
            let invalidated = draw(rounds, false, vec![]);
            assert!(text_pos(&invalidated, "Current observation sequence").is_none());
            assert!(
                circles(&invalidated, DIRECT).is_empty() && circles(&invalidated, MINT).is_empty()
            );
            let invalid = draw([rounds[0], "1 2 3", rounds[2]], true, vec![]);
            assert!(text_pos(&invalid, "Current observation sequence").is_none());
        }
    }
}
