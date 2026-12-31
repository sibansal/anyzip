//! The Add/Extract/Test and Copy/Move/Delete/Info buttons, with their own
//! drawn icons.

use anyzip::i18n::tr;
use egui::{Color32, Pos2, Rect, Sense, Shape, Stroke, Ui, pos2, vec2};

use super::App;
use super::commands::Command;

#[derive(Clone, Copy)]
enum Glyph {
    Add,
    Extract,
    Test,
    Copy,
    Move,
    Delete,
    Info,
}

fn draw(ui: &Ui, rect: Rect, glyph: Glyph) {
    let p = ui.painter();
    let at = |x: f32, y: f32| -> Pos2 {
        pos2(
            rect.left() + x * rect.width(),
            rect.top() + y * rect.height(),
        )
    };
    let w = rect.width() * 0.11;
    let line = |points: Vec<Pos2>, color: Color32| {
        p.add(Shape::line(points, Stroke::new(w, color)));
    };
    let ink = ui.visuals().text_color();
    match glyph {
        Glyph::Add => {
            let c = Color32::from_rgb(46, 160, 67);
            line(vec![at(0.5, 0.15), at(0.5, 0.85)], c);
            line(vec![at(0.15, 0.5), at(0.85, 0.5)], c);
        }
        Glyph::Extract => {
            let c = Color32::from_rgb(47, 129, 247);
            line(vec![at(0.5, 0.1), at(0.5, 0.62)], c);
            line(vec![at(0.28, 0.42), at(0.5, 0.64), at(0.72, 0.42)], c);
            line(
                vec![
                    at(0.15, 0.62),
                    at(0.15, 0.85),
                    at(0.85, 0.85),
                    at(0.85, 0.62),
                ],
                c,
            );
        }
        Glyph::Test => line(
            vec![at(0.14, 0.52), at(0.4, 0.78), at(0.86, 0.22)],
            Color32::from_rgb(137, 87, 229),
        ),
        Glyph::Copy => {
            for (x, y) in [(0.15, 0.12), (0.38, 0.35)] {
                p.rect_stroke(
                    Rect::from_min_max(at(x, y), at(x + 0.47, y + 0.53)),
                    2.0,
                    Stroke::new(w * 0.8, ink),
                    egui::StrokeKind::Middle,
                );
            }
        }
        Glyph::Move => {
            let c = Color32::from_rgb(219, 109, 40);
            line(vec![at(0.1, 0.5), at(0.85, 0.5)], c);
            line(vec![at(0.6, 0.25), at(0.87, 0.5), at(0.6, 0.75)], c);
        }
        Glyph::Delete => {
            let c = Color32::from_rgb(218, 54, 51);
            line(vec![at(0.2, 0.2), at(0.8, 0.8)], c);
            line(vec![at(0.8, 0.2), at(0.2, 0.8)], c);
        }
        Glyph::Info => {
            p.circle_stroke(
                rect.center(),
                rect.width() * 0.42,
                Stroke::new(w * 0.8, ink),
            );
            line(vec![at(0.5, 0.46), at(0.5, 0.74)], ink);
            p.circle_filled(at(0.5, 0.29), w * 0.7, ink);
        }
    }
}

fn button(ui: &mut Ui, app: &App, glyph: Glyph, label: &str) -> bool {
    let large = app.settings.large_buttons;
    let icon = if large { 32.0 } else { 18.0 };
    let text = app.settings.button_text;
    let size = vec2(
        if text { 58.0 } else { icon + 14.0 },
        icon + if text { 24.0 } else { 10.0 },
    );
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    if response.hovered() {
        let v = ui.visuals();
        ui.painter()
            .rect_filled(rect, 4.0, v.widgets.hovered.weak_bg_fill);
    }
    let area = Rect::from_center_size(
        pos2(rect.center().x, rect.top() + 4.0 + icon / 2.0),
        vec2(icon, icon),
    );
    draw(ui, area, glyph);
    if text {
        ui.painter().text(
            pos2(rect.center().x, rect.bottom() - 3.0),
            egui::Align2::CENTER_BOTTOM,
            tr(label),
            egui::FontId::proportional(12.0),
            ui.visuals().text_color(),
        );
    }
    response.on_hover_text(tr(label)).clicked()
}

pub fn show(app: &mut App, ui: &mut Ui) {
    if !app.settings.archive_toolbar && !app.settings.standard_toolbar {
        return;
    }
    let mut command = None;
    egui::Panel::top("toolbar").show(ui, |ui| {
        ui.horizontal(|ui| {
            if app.settings.archive_toolbar {
                for (glyph, label, c) in [
                    (Glyph::Add, "Add", Command::Add),
                    (Glyph::Extract, "Extract", Command::Extract),
                    (Glyph::Test, "Test", Command::Test),
                ] {
                    if button(ui, app, glyph, label) {
                        command = Some(c);
                    }
                }
            }
            if app.settings.archive_toolbar && app.settings.standard_toolbar {
                ui.separator();
            }
            if app.settings.standard_toolbar {
                for (glyph, label, c) in [
                    (Glyph::Copy, "Copy", Command::CopyTo),
                    (Glyph::Move, "Move", Command::MoveTo),
                    (Glyph::Delete, "Delete", Command::Delete),
                    (Glyph::Info, "Info", Command::Properties),
                ] {
                    if button(ui, app, glyph, label) {
                        command = Some(c);
                    }
                }
            }
        });
    });
    if let Some(c) = command {
        app.run_command(ui.ctx(), c);
    }
}
