//! Draws a panel: address bar, the four view modes and the status bar.

use std::path::PathBuf;

use anyzip::i18n::tr;
use anyzip::settings::ViewMode;
use egui::{Align, Layout, Sense, Ui};
use egui_extras::{Column, TableBuilder};

use super::App;
use super::commands::Command;
use super::panel::{COLUMNS, Row, SortKey, group_digits, show_time};

/// Rows being dragged between panels.
#[derive(Clone)]
pub struct DragPayload {
    pub panel: usize,
}

#[derive(Default)]
struct Events {
    clicked: Option<(usize, egui::Modifiers)>,
    opened: Option<usize>,
    secondary: Option<usize>,
    drag_started: Option<usize>,
    header: Option<SortKey>,
    toggle_column: Option<&'static str>,
    command: Option<Command>,
    background: bool,
}

fn cell_text(row: &Row, column: &str, settings: &anyzip::settings::Settings) -> String {
    match column {
        "Size" => row.size.map(group_digits).unwrap_or_default(),
        "Packed Size" => row.packed.map(group_digits).unwrap_or_default(),
        "Modified" => show_time(&row.modified, settings),
        "Created" | "Accessed" => show_time(row.prop(column), settings),
        _ => row.prop(column).to_string(),
    }
}

pub fn show(app: &mut App, ui: &mut Ui, index: usize) {
    let mut events = Events::default();
    address_bar(app, ui, index, &mut events);
    status_bar(app, ui, index);
    let response = egui::CentralPanel::default()
        .frame(egui::Frame::NONE)
        .show(ui, |ui| {
            if let Some(e) = &app.panels[index].error {
                ui.colored_label(ui.visuals().error_fg_color, e);
            }
            match app.settings.view {
                // Wide columns scroll instead of widening the panel.
                ViewMode::Details => {
                    egui::ScrollArea::horizontal()
                        .id_salt(("wide", index))
                        .auto_shrink(false)
                        .show(ui, |ui| details(app, ui, index, &mut events));
                }
                mode => icons(app, ui, index, mode, &mut events),
            }
        })
        .response;

    // Dropping rows from the other panel copies them here.
    if let Some(payload) = response.dnd_release_payload::<DragPayload>()
        && payload.panel != index
    {
        let moving = ui.input(|i| i.modifiers.command);
        app.active = payload.panel;
        app.run_command(ui.ctx(), Command::DropOnOtherPanel(moving));
    }
    let pointer_inside = ui.input(|i| {
        i.pointer
            .interact_pos()
            .is_some_and(|p| response.rect.contains(p))
    });
    if pointer_inside {
        app.hovered_panel = index;
        if ui.input(|i| i.pointer.any_pressed()) {
            app.active = index;
        }
    }
    apply(app, ui, index, events);
}

fn address_bar(app: &mut App, ui: &mut Ui, index: usize, events: &mut Events) {
    egui::Panel::top(("address", index)).show(ui, |ui| {
        ui.horizontal(|ui| {
            if ui.button("⬆").on_hover_text(tr("Up One Level")).clicked() {
                app.active = index;
                events.command = Some(Command::Up);
            }
            let history = app.settings.folder_history.clone();
            ui.menu_button("▾", |ui| {
                if ui.button(tr("Computer")).clicked() {
                    app.go_to(ui.ctx(), index, PathBuf::from("/"));
                }
                for (label, dir) in [
                    ("Home", dirs::home_dir()),
                    ("Desktop", dirs::desktop_dir()),
                    ("Documents", dirs::document_dir()),
                    ("Downloads", dirs::download_dir()),
                    ("Volumes", Some(PathBuf::from("/Volumes"))),
                ] {
                    if let Some(dir) = dir
                        && ui.button(tr(label)).clicked()
                    {
                        app.go_to(ui.ctx(), index, dir);
                    }
                }
                if !history.is_empty() {
                    ui.separator();
                    for path in history.iter().take(12) {
                        if ui.button(path).clicked() {
                            app.go_to(ui.ctx(), index, PathBuf::from(path));
                        }
                    }
                }
            });
            let id = egui::Id::unique(("path", index));
            if app.focus_path == Some(index) {
                ui.memory_mut(|m| m.request_focus(id));
                app.focus_path = None;
            }
            let edit = ui.add(
                egui::TextEdit::singleline(&mut app.panels[index].path_text)
                    .id(id)
                    .desired_width(f32::INFINITY),
            );
            if edit.gained_focus() {
                app.active = index;
            }
            if edit.lost_focus() {
                if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    let text = app.panels[index].path_text.clone();
                    app.go_to(ui.ctx(), index, expand_home(&text));
                } else {
                    app.panels[index].path_text = app.panels[index].location();
                }
            }
        });
    });
}

pub fn expand_home(text: &str) -> PathBuf {
    match (text.strip_prefix('~'), dirs::home_dir()) {
        (Some(rest), Some(home)) => home.join(rest.trim_start_matches('/')),
        _ => PathBuf::from(text),
    }
}

fn status_bar(app: &mut App, ui: &mut Ui, index: usize) {
    egui::Panel::bottom(("status", index)).show(ui, |ui| {
        let p = &app.panels[index];
        let items = p.rows.iter().filter(|r| !r.up).count();
        let selected: Vec<&Row> = p.selected.iter().filter_map(|i| p.rows.get(*i)).collect();
        let total: u64 = selected.iter().filter_map(|r| r.size).sum();
        ui.horizontal(|ui| {
            ui.label(format!(
                "{} / {} {}",
                selected.len(),
                items,
                tr("object(s) selected")
            ));
            ui.separator();
            ui.label(group_digits(total));
            if let Some(r) = p.focused().filter(|r| !r.up) {
                ui.separator();
                ui.label(r.size.map(group_digits).unwrap_or_default());
                ui.label(show_time(&r.modified, &app.settings));
            }
            if let Some(a) = p.arc() {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(format!("{}  {}", a.kind, a.listing.prop("Method")));
                });
            }
        });
    });
}

fn icon(app: &mut App, ui: &mut Ui, index: usize, row: usize, size: f32) {
    let p = &app.panels[index];
    let r = &p.rows[row];
    let real = (!p.in_archive() && !r.up).then(|| PathBuf::from(&r.key));
    let (name, is_dir) = (r.name.clone(), r.is_dir);
    let texture = app
        .settings
        .real_icons
        .then(|| app.icons.get(ui.ctx(), &name, is_dir, real.as_deref()))
        .flatten();
    match texture {
        Some(t) => {
            ui.add(egui::Image::new(&t).fit_to_exact_size(egui::vec2(size, size)));
        }
        None => {
            ui.label(egui::RichText::new(if is_dir { "🗀" } else { "🗋" }).size(size * 0.8));
        }
    }
}

fn register(events: &mut Events, row: usize, response: &egui::Response, single: bool) {
    let modifiers = response.ctx.input(|i| i.modifiers);
    if response.clicked() {
        events.clicked = Some((row, modifiers));
        if single && !modifiers.command && !modifiers.shift {
            events.opened = Some(row);
        }
    }
    if response.double_clicked() {
        events.opened = Some(row);
    }
    if response.secondary_clicked() {
        events.secondary = Some(row);
    }
    if response.drag_started() {
        events.drag_started = Some(row);
    }
}

fn details(app: &mut App, ui: &mut Ui, index: usize, events: &mut Events) {
    let panel = &app.panels[index];
    // Only columns that have data and are not switched off.
    let columns: Vec<(&'static str, bool)> = COLUMNS
        .iter()
        .copied()
        .filter(|(c, _)| !app.settings.hidden_columns.iter().any(|h| h == c))
        .filter(|(c, _)| match *c {
            "Size" | "Modified" => true,
            "Packed Size" => panel.rows.iter().any(|r| r.packed.is_some()),
            _ => panel.rows.iter().any(|r| !r.prop(c).is_empty()),
        })
        .collect();
    let rows = panel.rows.len();
    let sort = panel.sort;
    let ascending = panel.ascending;
    let scroll = panel.scroll_to_focus.then_some(panel.focus).flatten();
    let grid = app.settings.grid_lines;
    let full_row = app.settings.full_row_select;
    let hidden = app.settings.hidden_columns.clone();

    let available = ui.available_height();
    let mut table = TableBuilder::new(ui)
        .id_salt(("table", index, columns.len()))
        .striped(!grid)
        .sense(Sense::click_and_drag())
        .cell_layout(Layout::left_to_right(Align::Center))
        .min_scrolled_height(0.0)
        .max_scroll_height(available)
        .auto_shrink(false)
        .column(
            Column::initial(280.0)
                .at_least(120.0)
                .clip(true)
                .resizable(true),
        );
    for (c, _) in &columns {
        let width = match *c {
            "Modified" | "Created" | "Accessed" => 130.0,
            "Comment" | "Method" => 140.0,
            _ => 90.0,
        };
        table = table.column(
            Column::initial(width)
                .at_least(40.0)
                .clip(true)
                .resizable(true),
        );
    }
    if let Some(row) = scroll {
        table = table.scroll_to_row(row, None);
        app.panels[index].scroll_to_focus = false;
    }

    let header = |ui: &mut Ui, title: &str, key: SortKey, events: &mut Events| {
        let arrow = if sort != key {
            ""
        } else if ascending {
            " ⏶"
        } else {
            " ⏷"
        };
        let button = ui.add(
            egui::Button::new(egui::RichText::new(format!("{}{arrow}", tr(title))).strong())
                .frame(false),
        );
        if button.clicked() {
            events.header = Some(key);
        }
        button.context_menu(|ui| {
            for (c, _) in COLUMNS {
                let mut on = !hidden.iter().any(|h| h == c);
                if ui.checkbox(&mut on, tr(c)).changed() {
                    events.toggle_column = Some(c);
                }
            }
        });
    };

    table
        .header(20.0, |mut h| {
            h.col(|ui| header(ui, "Name", SortKey::Name, events));
            for (c, _) in &columns {
                h.col(|ui| header(ui, c, SortKey::Column(c), events));
            }
        })
        .body(|body| {
            body.rows(20.0, rows, |mut tr_| {
                let i = tr_.index();
                if full_row {
                    tr_.set_selected(app.panels[index].selected.contains(&i));
                }
                tr_.set_overline(app.active == index && app.panels[index].focus == Some(i));
                let (_, name_response) = tr_.col(|ui| {
                    if !full_row && app.panels[index].selected.contains(&i) {
                        ui.painter().rect_filled(
                            ui.max_rect(),
                            0.0,
                            ui.visuals().selection.bg_fill,
                        );
                    }
                    icon(app, ui, index, i, 16.0);
                    ui.add(egui::Label::new(&app.panels[index].rows[i].name).selectable(false));
                    grid_line(ui, grid);
                });
                for (c, right) in &columns {
                    tr_.col(|ui| {
                        let text = cell_text(&app.panels[index].rows[i], c, &app.settings);
                        let layout = if *right {
                            Layout::right_to_left(Align::Center)
                        } else {
                            Layout::left_to_right(Align::Center)
                        };
                        ui.with_layout(layout, |ui| {
                            ui.add(egui::Label::new(text).selectable(false));
                        });
                        grid_line(ui, grid);
                    });
                }
                let response = if full_row {
                    tr_.response()
                } else {
                    name_response
                };
                register(events, i, &response, app.settings.single_click);
                context_menu(app, index, &response, events);
            });
        });
    if ui.input(|i| i.pointer.secondary_clicked()) && events.secondary.is_none() {
        events.background = true;
    }
}

fn grid_line(ui: &Ui, grid: bool) {
    if grid {
        let r = ui.max_rect();
        let stroke = ui.visuals().widgets.noninteractive.bg_stroke;
        ui.painter().hline(r.x_range(), r.bottom(), stroke);
        ui.painter().vline(r.right(), r.y_range(), stroke);
    }
}

fn icons(app: &mut App, ui: &mut Ui, index: usize, mode: ViewMode, events: &mut Events) {
    let count = app.panels[index].rows.len();
    let (cell, icon_size) = match mode {
        ViewMode::LargeIcons => (egui::vec2(96.0, 84.0), 48.0),
        _ => (egui::vec2(230.0, 20.0), 16.0),
    };
    let area = ui.available_size();
    // List view fills columns top to bottom; the icon views fill rows.
    let column_major = mode == ViewMode::List;
    let per_row = ((area.x / cell.x) as usize).max(1);
    let per_column = ((area.y / cell.y) as usize).max(1);
    let scroll = app.panels[index]
        .scroll_to_focus
        .then_some(app.panels[index].focus)
        .flatten();
    app.panels[index].scroll_to_focus = false;

    let draw = |app: &mut App, ui: &mut Ui, i: usize, events: &mut Events| {
        let (rect, response) = ui.allocate_exact_size(cell, Sense::click_and_drag());
        let p = &app.panels[index];
        if p.selected.contains(&i) {
            ui.painter()
                .rect_filled(rect, 3.0, ui.visuals().selection.bg_fill);
        }
        if app.active == index && p.focus == Some(i) {
            ui.painter().rect_stroke(
                rect,
                3.0,
                ui.visuals().selection.stroke,
                egui::StrokeKind::Inside,
            );
        }
        let name = p.rows[i].name.clone();
        let layout = if mode == ViewMode::LargeIcons {
            Layout::top_down(Align::Center)
        } else {
            Layout::left_to_right(Align::Center)
        };
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(layout));
        icon(app, &mut child, index, i, icon_size);
        child.add(egui::Label::new(name.clone()).truncate().selectable(false));
        if scroll == Some(i) {
            ui.scroll_to_rect(rect, None);
        }
        let response = response.on_hover_text(name);
        register(events, i, &response, app.settings.single_click);
        context_menu(app, index, &response, events);
    };
    egui::ScrollArea::both()
        .id_salt(("icons", index))
        .auto_shrink(false)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(2.0, 2.0);
            if column_major {
                ui.horizontal_top(|ui| {
                    for start in (0..count).step_by(per_column) {
                        ui.vertical(|ui| {
                            for i in start..(start + per_column).min(count) {
                                draw(app, ui, i, events);
                            }
                        });
                    }
                });
            } else {
                for start in (0..count).step_by(per_row) {
                    ui.horizontal(|ui| {
                        for i in start..(start + per_row).min(count) {
                            draw(app, ui, i, events);
                        }
                    });
                }
            }
        });
    if ui.input(|i| i.pointer.secondary_clicked()) && events.secondary.is_none() {
        events.background = true;
    }
}

fn context_menu(app: &mut App, index: usize, response: &egui::Response, events: &mut Events) {
    response.context_menu(|ui| {
        if let Some(c) = super::commands::context_menu(app, ui, index) {
            events.command = Some(c);
        }
    });
}

fn apply(app: &mut App, ui: &mut Ui, index: usize, events: Events) {
    let alternative = app.settings.alternative_selection;
    if let Some(column) = events.toggle_column {
        let hidden = &mut app.settings.hidden_columns;
        match hidden.iter().position(|h| h == column) {
            Some(i) => {
                hidden.remove(i);
            }
            None => hidden.push(column.to_string()),
        }
        app.save_settings();
    }
    if let Some(key) = events.header {
        app.panels[index].resort(key, &app.settings);
    }
    if let Some((row, m)) = events.clicked {
        app.active = index;
        let p = &mut app.panels[index];
        if m.shift {
            let anchor = p.anchor.unwrap_or(row);
            p.selected = (anchor.min(row)..=anchor.max(row)).collect();
        } else if m.command {
            if !p.selected.remove(&row) {
                p.selected.insert(row);
            }
            p.anchor = Some(row);
        } else {
            if !alternative {
                p.selected = [row].into();
            }
            p.anchor = Some(row);
        }
        p.focus = Some(row);
    }
    if let Some(row) = events.secondary {
        app.active = index;
        let p = &mut app.panels[index];
        p.focus = Some(row);
        if alternative {
            if !p.selected.remove(&row) {
                p.selected.insert(row);
            }
        } else if !p.selected.contains(&row) {
            p.selected = [row].into();
        }
    }
    if let Some(row) = events.drag_started {
        app.active = index;
        let p = &mut app.panels[index];
        if !p.selected.contains(&row) {
            p.selected = [row].into();
            p.focus = Some(row);
        }
        egui::DragAndDrop::set_payload(ui.ctx(), DragPayload { panel: index });
    }
    if let Some(row) = events.opened {
        app.active = index;
        app.panels[index].focus = Some(row);
        app.run_command(ui.ctx(), Command::Open);
    }
    if let Some(c) = events.command {
        app.active = index;
        app.run_command(ui.ctx(), c);
    }
}
