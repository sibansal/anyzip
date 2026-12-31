//! The smaller dialogs.

use std::path::PathBuf;

use anyzip::fsx::{self, LinkKind, OverwriteMode};
use anyzip::i18n::tr;
use anyzip::job::Output;
use anyzip::ops::{Extract, ExtractPaths};
use anyzip::settings;
use egui::{Context, Ui};

use super::App;
use super::panel::{COLUMNS, group_digits, show_time};

pub trait Dialog {
    /// Draws the dialog. Returning false closes it.
    fn show(&mut self, app: &mut App, ctx: &Context) -> bool;
}

/// A modal frame with a heading. Escape returns false.
pub fn modal(ctx: &Context, title: &str, width: f32, body: impl FnOnce(&mut Ui) -> bool) -> bool {
    let response = egui::Modal::new(egui::Id::unique(("dialog", title))).show(ctx, |ui| {
        ui.set_width(width);
        ui.heading(title);
        ui.separator();
        body(ui)
    });
    let escape = ctx.input(|i| i.key_pressed(egui::Key::Escape)) && response.is_top_modal;
    response.inner && !escape
}

/// OK and Cancel; Enter accepts. Returns (ok, cancel).
pub fn ok_cancel(ui: &mut Ui, ok_label: &str) -> (bool, bool) {
    ui.separator();
    let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
    ui.horizontal(|ui| {
        let ok = ui.button(tr(ok_label)).clicked();
        let cancel = ui.button(tr("Cancel")).clicked();
        (ok || (enter && !cancel), cancel)
    })
    .inner
}

/// A text field with history and an optional folder or file chooser.
pub fn path_field(ui: &mut Ui, id: &str, value: &mut String, history: &[String], folder: bool) {
    ui.horizontal(|ui| {
        ui.add(egui::TextEdit::singleline(value).desired_width(ui.available_width() - 64.0));
        ui.menu_button("▾", |ui| {
            ui.push_id(id, |ui| {
                for h in history {
                    if ui.button(h).clicked() {
                        value.clone_from(h);
                        ui.close();
                    }
                }
            });
        });
        if ui.button("…").clicked() {
            let dialog = rfd::FileDialog::new();
            let picked = if folder {
                dialog.pick_folder()
            } else {
                dialog.pick_file()
            };
            if let Some(p) = picked {
                *value = p.to_string_lossy().into_owned();
            }
        }
    });
}

type Choice = Box<dyn FnOnce(&mut App, &Context)>;

/// A message, optionally with buttons that act.
pub struct MessageDialog {
    title: String,
    text: String,
    mono: bool,
    choices: Vec<(String, Choice)>,
}

impl MessageDialog {
    pub fn new(title: impl Into<String>, text: impl Into<String>) -> Self {
        MessageDialog {
            title: title.into(),
            text: text.into(),
            mono: false,
            choices: Vec::new(),
        }
    }

    pub fn mono(title: impl Into<String>, text: impl Into<String>) -> Self {
        MessageDialog {
            mono: true,
            ..Self::new(title, text)
        }
    }

    pub fn choice(mut self, label: &str, f: impl FnOnce(&mut App, &Context) + 'static) -> Self {
        self.choices.push((tr(label), Box::new(f)));
        self
    }

    pub fn confirm(
        title: impl Into<String>,
        text: impl Into<String>,
        yes: impl FnOnce(&mut App, &Context) + 'static,
    ) -> Self {
        Self::new(title, text).choice("Yes", yes)
    }
}

impl Dialog for MessageDialog {
    fn show(&mut self, app: &mut App, ctx: &Context) -> bool {
        let mut picked = None;
        let width = if self.mono { 640.0 } else { 420.0 };
        let keep = modal(ctx, &self.title, width, |ui| {
            egui::ScrollArea::both().max_height(380.0).show(ui, |ui| {
                if self.mono {
                    ui.add(egui::Label::new(egui::RichText::new(&self.text).monospace()).extend());
                } else {
                    ui.label(&self.text);
                }
            });
            ui.separator();
            ui.horizontal(|ui| {
                for (i, (label, _)) in self.choices.iter().enumerate() {
                    if ui.button(label).clicked() {
                        picked = Some(i);
                    }
                }
                if self.mono && ui.button(tr("Copy")).clicked() {
                    ui.ctx().copy_text(self.text.clone());
                }
                let close = if self.choices.is_empty() {
                    "OK"
                } else {
                    "Cancel"
                };
                let enter =
                    self.choices.is_empty() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                !(ui.button(tr(close)).clicked() || enter)
            })
            .inner
        });
        if let Some(i) = picked {
            let (_, f) = self.choices.remove(i);
            f(app, ctx);
            return false;
        }
        keep
    }
}

type Submit = Box<dyn FnOnce(&mut App, &Context, String)>;

/// One line of input: rename, create, copy to, select by mask, comment.
pub struct InputDialog {
    title: String,
    label: String,
    value: String,
    pub info: String,
    pub history: Vec<String>,
    pub browse_folder: bool,
    pub multiline: bool,
    submit: Option<Submit>,
    focused: bool,
}

impl InputDialog {
    pub fn new(
        title: impl Into<String>,
        label: impl Into<String>,
        value: String,
        submit: impl FnOnce(&mut App, &Context, String) + 'static,
    ) -> Self {
        InputDialog {
            title: title.into(),
            label: label.into(),
            value,
            info: String::new(),
            history: Vec::new(),
            browse_folder: false,
            multiline: false,
            submit: Some(Box::new(submit)),
            focused: false,
        }
    }
}

impl Dialog for InputDialog {
    fn show(&mut self, app: &mut App, ctx: &Context) -> bool {
        let mut accepted = false;
        let keep = modal(ctx, &self.title, 440.0, |ui| {
            ui.label(&self.label);
            if self.browse_folder {
                path_field(ui, "input", &mut self.value, &self.history, true);
            } else {
                let edit = if self.multiline {
                    egui::TextEdit::multiline(&mut self.value)
                } else {
                    egui::TextEdit::singleline(&mut self.value)
                };
                let response = ui.add(edit.desired_width(f32::INFINITY));
                if !self.focused {
                    response.request_focus();
                    self.focused = true;
                }
            }
            if !self.info.is_empty() {
                ui.label(&self.info);
            }
            if self.multiline {
                // Enter adds a line here.
                ui.separator();
                return ui
                    .horizontal(|ui| {
                        accepted = ui.button(tr("OK")).clicked();
                        !ui.button(tr("Cancel")).clicked()
                    })
                    .inner;
            }
            let (ok, cancel) = ok_cancel(ui, "OK");
            accepted = ok;
            !cancel
        });
        if accepted {
            if let Some(f) = self.submit.take() {
                f(app, ctx, std::mem::take(&mut self.value));
            }
            return false;
        }
        keep
    }
}

pub struct ExtractDialog {
    archives: Vec<PathBuf>,
    dest: String,
    name_enabled: bool,
    name: String,
    paths: ExtractPaths,
    overwrite: OverwriteMode,
    eliminate_dup: bool,
    pub password: String,
    show_password: bool,
    pub items: Vec<String>,
    pub prefix: String,
}

impl ExtractDialog {
    pub fn new(app: &App, archives: Vec<PathBuf>, dir: PathBuf, name: String) -> Self {
        let mut dest = dir.to_string_lossy().into_owned();
        if !dest.ends_with('/') {
            dest.push('/');
        }
        ExtractDialog {
            archives,
            dest,
            name_enabled: !name.is_empty(),
            name,
            paths: ExtractPaths::Full,
            overwrite: OverwriteMode::Ask,
            eliminate_dup: app.settings.eliminate_dup,
            password: String::new(),
            show_password: false,
            items: Vec::new(),
            prefix: String::new(),
        }
    }

    fn start(&mut self, app: &mut App, ctx: &Context) {
        settings::remember(&mut app.settings.extract_history, &self.dest);
        app.save_settings();
        let mut dest = super::view::expand_home(&self.dest);
        if dest.is_relative() {
            dest = app.panel().dir.join(dest);
        }
        if self.name_enabled && !self.name.is_empty() {
            dest.push(&self.name);
        }
        let base = Extract {
            dest,
            paths: self.paths,
            overwrite: self.overwrite,
            eliminate_dup: self.eliminate_dup,
            items: self.items.clone(),
            prefix: self.prefix.clone(),
            kind: String::new(),
            quarantine: app.settings.quarantine,
            memory_limit_gb: app
                .settings
                .memory_limit_enabled
                .then_some(app.settings.memory_limit_gb),
        };
        let archives = std::mem::take(&mut self.archives);
        let password = (!self.password.is_empty()).then(|| self.password.clone());
        app.run_job(
            ctx,
            tr("Extracting"),
            password.clone(),
            move |w| {
                for a in &archives {
                    base.run(w, a)?;
                    w.password = password.clone();
                }
                Ok(Output::default())
            },
            |app, _, result| {
                if let Err(e) = result {
                    app.show_error(e);
                }
                app.reload_panels();
            },
        );
    }
}

impl Dialog for ExtractDialog {
    fn show(&mut self, app: &mut App, ctx: &Context) -> bool {
        let mut accepted = false;
        let history = app.settings.extract_history.clone();
        let title = match self.archives.as_slice() {
            [one] => format!(
                "{} : {}",
                tr("Extract"),
                one.file_name().unwrap_or_default().to_string_lossy()
            ),
            _ => tr("Extract"),
        };
        let keep = modal(ctx, &title, 560.0, |ui| {
            ui.label(tr("Extract to:"));
            path_field(ui, "extract", &mut self.dest, &history, true);
            ui.horizontal(|ui| {
                ui.checkbox(&mut self.name_enabled, "");
                ui.add_enabled(
                    self.name_enabled,
                    egui::TextEdit::singleline(&mut self.name).desired_width(240.0),
                );
            });
            ui.columns(2, |c| {
                c[0].label(tr("Path mode:"));
                let paths = [
                    (ExtractPaths::Full, "Full pathnames"),
                    (ExtractPaths::None, "No pathnames"),
                    (ExtractPaths::Absolute, "Absolute pathnames"),
                ];
                combo(&mut c[0], "path_mode", &mut self.paths, &paths);
                c[0].checkbox(
                    &mut self.eliminate_dup,
                    tr("Eliminate duplication of root folder"),
                );
                c[0].label(tr("Overwrite mode:"));
                use OverwriteMode as O;
                let modes = [
                    (O::Ask, "Ask before overwrite"),
                    (O::Overwrite, "Overwrite without prompt"),
                    (O::Skip, "Skip existing files"),
                    (O::Rename, "Auto rename"),
                    (O::RenameExisting, "Auto rename existing files"),
                ];
                combo(&mut c[0], "overwrite", &mut self.overwrite, &modes);
                c[1].group(|ui| {
                    ui.label(tr("Password"));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.password)
                            .password(!self.show_password)
                            .desired_width(f32::INFINITY),
                    );
                    ui.checkbox(&mut self.show_password, tr("Show Password"));
                });
            });
            let (ok, cancel) = ok_cancel(ui, "OK");
            accepted = ok;
            !cancel
        });
        if accepted && !self.dest.is_empty() {
            self.start(app, ctx);
            return false;
        }
        keep
    }
}

pub fn combo<T: PartialEq + Copy>(ui: &mut Ui, id: &str, value: &mut T, options: &[(T, &str)]) {
    let current = options
        .iter()
        .find(|(v, _)| v == value)
        .map(|(_, l)| tr(l))
        .unwrap_or_default();
    egui::ComboBox::from_id_salt(id)
        .width(220.0)
        .selected_text(current)
        .show_ui(ui, |ui| {
            for (v, label) in options {
                ui.selectable_value(value, *v, tr(label));
            }
        });
}

pub struct SplitDialog {
    file: PathBuf,
    dest: String,
    volume: String,
}

impl SplitDialog {
    pub fn new(app: &App, file: PathBuf) -> Self {
        SplitDialog {
            file,
            dest: app.panels[app.other_index()]
                .disk_dir()
                .to_string_lossy()
                .into_owned(),
            volume: fsx::VOLUME_PRESETS[0].into(),
        }
    }
}

impl Dialog for SplitDialog {
    fn show(&mut self, app: &mut App, ctx: &Context) -> bool {
        let mut accepted = false;
        let history = app.settings.copy_history.clone();
        let title = format!(
            "{} {}",
            tr("Split File"),
            self.file.file_name().unwrap_or_default().to_string_lossy()
        );
        let keep = modal(ctx, &title, 440.0, |ui| {
            ui.label(tr("Split to:"));
            path_field(ui, "split", &mut self.dest, &history, true);
            ui.label(tr("Split to volumes, bytes:"));
            volume_field(ui, &mut self.volume);
            let (ok, cancel) = ok_cancel(ui, "OK");
            accepted = ok;
            !cancel
        });
        if accepted {
            let Some(sizes) = fsx::parse_volumes(&self.volume) else {
                app.show_error(tr("Incorrect volume size"));
                return true;
            };
            let size = self.file.metadata().map(|m| m.len()).unwrap_or(0);
            if sizes[0] >= size {
                app.show_error(tr("Volume size must be smaller than size of original file"));
                return true;
            }
            let (file, dest) = (self.file.clone(), super::view::expand_home(&self.dest));
            let parts = size.div_ceil(sizes[0]);
            if sizes.len() == 1 && parts >= 100 {
                let question = tr("Are you sure you want to split file into {0} volumes?")
                    .replace("{0}", &parts.to_string());
                app.dialog(MessageDialog::confirm(
                    tr("Confirm Splitting"),
                    question,
                    move |app, ctx| split(app, ctx, file, dest, sizes),
                ));
            } else {
                split(app, ctx, file, dest, sizes);
            }
            return false;
        }
        keep
    }
}

fn split(app: &mut App, ctx: &Context, file: PathBuf, dest: PathBuf, sizes: Vec<u64>) {
    app.run_job(
        ctx,
        tr("Splitting..."),
        None,
        move |w| fsx::split(w, &file, &dest, &sizes).map(|()| Output::default()),
        |app, _, result| {
            if let Err(e) = result {
                app.show_error(e);
            }
            app.reload_panels();
        },
    );
}

pub fn volume_field(ui: &mut Ui, value: &mut String) {
    ui.horizontal(|ui| {
        ui.add(egui::TextEdit::singleline(value).desired_width(180.0));
        ui.menu_button("▾", |ui| {
            for preset in fsx::VOLUME_PRESETS {
                if ui.button(*preset).clicked() {
                    *value = (*preset).to_string();
                    ui.close();
                }
            }
        });
    });
}

pub fn combine(app: &mut App, file: PathBuf) {
    let parts = match fsx::find_parts(&file) {
        Ok(p) => p,
        Err(e) => return app.show_error(e),
    };
    let dest = app.panels[app.other_index()]
        .disk_dir()
        .to_string_lossy()
        .into_owned();
    let mut d = InputDialog::new(
        tr("Combine Files"),
        tr("Combine to:"),
        dest,
        move |app, ctx, to| {
            let to = super::view::expand_home(&to);
            app.run_job(
                ctx,
                tr("Combining..."),
                None,
                move |w| fsx::combine(w, &file, &to).map(|_| Output::default()),
                |app, _, result| {
                    if let Err(e) = result {
                        app.show_error(e);
                    }
                    app.reload_panels();
                },
            );
        },
    );
    d.browse_folder = true;
    d.info = parts
        .iter()
        .take(6)
        .filter_map(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("\n");
    app.dialog(d);
}

pub struct LinkDialog {
    from: String,
    to: String,
    kind: LinkKind,
}

impl LinkDialog {
    pub fn new(app: &App) -> Self {
        let other = app.panels[app.other_index()].disk_dir().to_path_buf();
        let target = app.panel().focused().filter(|r| !r.up);
        let to = target.map(|r| r.key.clone()).unwrap_or_default();
        let from = target
            .map(|r| other.join(&r.name).to_string_lossy().into_owned())
            .unwrap_or_default();
        LinkDialog {
            from,
            to,
            kind: LinkKind::Symbolic,
        }
    }
}

impl Dialog for LinkDialog {
    fn show(&mut self, app: &mut App, ctx: &Context) -> bool {
        let mut accepted = false;
        let keep = modal(ctx, &tr("Link"), 520.0, |ui| {
            ui.label(tr("Link from:"));
            path_field(ui, "from", &mut self.from, &[], false);
            ui.label(tr("Link to:"));
            path_field(ui, "to", &mut self.to, &[], false);
            if let Ok(current) = std::fs::read_link(&self.from) {
                ui.weak(current.to_string_lossy());
            }
            ui.group(|ui| {
                ui.label(tr("Link Type"));
                ui.radio_value(&mut self.kind, LinkKind::Hard, tr("Hard Link"));
                ui.radio_value(&mut self.kind, LinkKind::Symbolic, tr("Symbolic Link"));
            });
            let (ok, cancel) = ok_cancel(ui, "Link");
            accepted = ok;
            !cancel
        });
        if accepted {
            let r = fsx::make_link(self.kind, self.from.as_ref(), self.to.as_ref());
            app.reload_panels();
            match r {
                Ok(()) => return false,
                Err(e) => app.show_error(e),
            }
        }
        keep
    }
}

pub fn properties(app: &mut App) {
    let p = app.panel();
    let targets = p.targets();
    let mut text = String::new();
    let mut line = |k: &str, v: &str| {
        if !v.is_empty() {
            text.push_str(&format!("{:<18} {v}\n", tr(k)));
        }
    };
    if let [r] = targets.as_slice() {
        line("Name", &r.name);
        line("Path", &r.key);
        if r.is_dir && !p.in_archive() {
            let (files, bytes) = fsx::measure(r.key.as_ref());
            line("Files", &group_digits(files));
            line("Size", &group_digits(bytes));
        } else {
            line("Size", &r.size.map(group_digits).unwrap_or_default());
        }
        line(
            "Packed Size",
            &r.packed.map(group_digits).unwrap_or_default(),
        );
        line("Modified", &show_time(&r.modified, &app.settings));
        for (column, _) in COLUMNS {
            let v = r.prop(column);
            match *column {
                "Created" | "Accessed" => line(column, &show_time(v, &app.settings)),
                _ => line(column, v),
            }
        }
        if !p.in_archive()
            && let Ok(to) = std::fs::read_link(&r.key)
        {
            line("Symbolic Link", &to.to_string_lossy());
        }
    } else if !targets.is_empty() {
        let size: u64 = targets.iter().filter_map(|r| r.size).sum();
        line(
            "Files",
            &targets.iter().filter(|r| !r.is_dir).count().to_string(),
        );
        line(
            "Folders",
            &targets.iter().filter(|r| r.is_dir).count().to_string(),
        );
        line("Size", &group_digits(size));
    }
    // The archive's own properties, as 7-Zip lists them.
    if let Some(a) = p.arc() {
        text.push_str("\n----\n");
        for (k, v) in &a.listing.props {
            if !v.is_empty() {
                text.push_str(&format!("{:<18} {v}\n", tr(k)));
            }
        }
    }
    if text.is_empty() {
        return;
    }
    app.dialog(MessageDialog::mono(tr("Properties"), text));
}

/// Comments live in `descript.ion`; archive comments are read only.
pub fn comment(app: &mut App) {
    let Some(row) = app.panel().focused().filter(|r| !r.up).cloned() else {
        return;
    };
    if app.panel().in_archive() {
        let text = row.prop("Comment").to_string();
        return app.dialog(MessageDialog::new(tr("Comment"), text));
    }
    let path = PathBuf::from(&row.key);
    let (Some(dir), Some(name)) = (
        path.parent().map(PathBuf::from),
        path.file_name().map(|n| n.to_string_lossy().into_owned()),
    ) else {
        return;
    };
    let current = fsx::read_comments(&dir).remove(&name).unwrap_or_default();
    let title = format!("{} : {name}", tr("Comment"));
    let mut d = InputDialog::new(title, tr("Comment:"), current, move |app, _, text| {
        if let Err(e) = fsx::write_comment(&dir, &name, &text) {
            app.show_error(e);
        }
        app.reload_panels();
    });
    d.multiline = true;
    app.dialog(d);
}

pub fn diff(app: &mut App) {
    if app.panel().in_archive() {
        return;
    }
    let mut files = app.target_paths();
    // One file in each panel also works.
    if files.len() == 1 && app.settings.two_panels {
        let other = &app.panels[app.other_index()];
        if !other.in_archive() {
            files.extend(other.targets().first().map(|r| PathBuf::from(&r.key)));
        }
    }
    let [a, b] = files.as_slice() else {
        return app.show_error(tr("Select two files to compare"));
    };
    let tool = if app.settings.diff.is_empty() {
        "/usr/bin/opendiff".to_string()
    } else {
        app.settings.diff.clone()
    };
    let result = if tool.ends_with(".app") {
        std::process::Command::new("/usr/bin/open")
            .args(["-n", "-a", &tool, "--args"])
            .arg(a)
            .arg(b)
            .spawn()
    } else {
        std::process::Command::new(&tool).arg(a).arg(b).spawn()
    };
    if let Err(e) = result {
        app.show_error(format!("{tool}: {e}"));
    }
}

/// Extended attributes, the Mac counterpart of alternate streams.
pub struct AttributesDialog {
    path: PathBuf,
    items: Vec<(String, Vec<u8>)>,
}

pub fn attributes(app: &mut App) {
    if app.panel().in_archive() {
        return;
    }
    if let Some(path) = app.target_paths().into_iter().next() {
        let items = fsx::attributes(&path);
        app.dialog(AttributesDialog { path, items });
    }
}

impl Dialog for AttributesDialog {
    fn show(&mut self, app: &mut App, ctx: &Context) -> bool {
        let mut delete = None;
        let mut save = None;
        let title = format!(
            "{} : {}",
            tr("Extended attributes"),
            self.path.file_name().unwrap_or_default().to_string_lossy()
        );
        let keep = modal(ctx, &title, 600.0, |ui| {
            if self.items.is_empty() {
                ui.label(tr("This file has no extended attributes."));
            }
            egui::Grid::new("xattr")
                .striped(true)
                .num_columns(5)
                .show(ui, |ui| {
                    for (i, (name, value)) in self.items.iter().enumerate() {
                        ui.label(name);
                        ui.label(group_digits(value.len() as u64));
                        let text = String::from_utf8_lossy(&value[..value.len().min(40)]);
                        ui.add(
                            egui::Label::new(text.replace(|c: char| c.is_control(), "·"))
                                .truncate(),
                        );
                        if ui.button(tr("Save...")).clicked() {
                            save = Some(i);
                        }
                        if ui.button(tr("Delete")).clicked() {
                            delete = Some(i);
                        }
                        ui.end_row();
                    }
                });
            ui.separator();
            !ui.button(tr("Close")).clicked()
        });
        if let Some(i) = save {
            let (name, value) = &self.items[i];
            if let Some(to) = rfd::FileDialog::new().set_file_name(name).save_file()
                && let Err(e) = std::fs::write(to, value)
            {
                app.show_error(e);
            }
        }
        if let Some(i) = delete {
            if let Err(e) = xattr::remove(&self.path, &self.items[i].0) {
                app.show_error(e);
            }
            self.items = fsx::attributes(&self.path);
        }
        keep
    }
}

struct HistoryDialog {
    items: Vec<String>,
}

pub fn history(app: &mut App) {
    let items = app.settings.folder_history.clone();
    app.dialog(HistoryDialog { items });
}

impl Dialog for HistoryDialog {
    fn show(&mut self, app: &mut App, ctx: &Context) -> bool {
        let mut picked = None;
        let mut clear = false;
        let keep = modal(ctx, &tr("Folders History"), 560.0, |ui| {
            egui::ScrollArea::vertical()
                .max_height(360.0)
                .show(ui, |ui| {
                    for item in &self.items {
                        if ui.selectable_label(false, item).clicked() {
                            picked = Some(item.clone());
                        }
                    }
                });
            ui.separator();
            ui.horizontal(|ui| {
                clear = ui.button(tr("Delete")).clicked();
                !ui.button(tr("Close")).clicked()
            })
            .inner
        });
        if clear {
            self.items.clear();
            app.settings.folder_history.clear();
            app.save_settings();
        }
        if let Some(p) = picked {
            let index = app.active;
            app.go_to(ctx, index, PathBuf::from(p));
            return false;
        }
        keep
    }
}

/// Leftover working folders of this app in the temporary directory.
pub struct TempFilesDialog {
    items: Vec<(PathBuf, u64, u64)>,
}

impl TempFilesDialog {
    pub fn new() -> Self {
        let mut items: Vec<(PathBuf, u64, u64)> = std::fs::read_dir(std::env::temp_dir())
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with(fsx::TEMP_PREFIX)
            })
            .map(|e| {
                let (files, bytes) = fsx::measure(&e.path());
                (e.path(), files, bytes)
            })
            .collect();
        items.sort();
        TempFilesDialog { items }
    }
}

impl Dialog for TempFilesDialog {
    fn show(&mut self, app: &mut App, ctx: &Context) -> bool {
        let mut delete = None;
        let mut refresh = false;
        let keep = modal(ctx, &tr("Delete Temporary Files..."), 640.0, |ui| {
            ui.weak(std::env::temp_dir().to_string_lossy());
            if self.items.is_empty() {
                ui.label(tr("There are no temporary files."));
            }
            egui::ScrollArea::vertical()
                .max_height(360.0)
                .show(ui, |ui| {
                    for (path, files, bytes) in &self.items {
                        ui.horizontal(|ui| {
                            if ui.button(tr("Delete")).clicked() {
                                delete = Some(path.clone());
                            }
                            ui.label(path.file_name().unwrap_or_default().to_string_lossy());
                            ui.weak(format!("{files} / {}", group_digits(*bytes)));
                        });
                    }
                });
            ui.separator();
            ui.horizontal(|ui| {
                refresh = ui.button(tr("Refresh")).clicked();
                !ui.button(tr("Close")).clicked()
            })
            .inner
        });
        if let Some(path) = delete {
            let r = if path.is_dir() {
                std::fs::remove_dir_all(&path)
            } else {
                std::fs::remove_file(&path)
            };
            if let Err(e) = r {
                app.show_error(e);
            }
            refresh = true;
        }
        if refresh {
            *self = TempFilesDialog::new();
        }
        keep
    }
}

pub fn help() -> MessageDialog {
    MessageDialog::mono(
        tr("Contents..."),
        "Enter            Open                 Backspace      Up one level\n\
         Shift+Enter      Open outside         Cmd+PageDown   Open inside\n\
         F2  Rename       F3  View             F4  Edit\n\
         F5  Copy to      F6  Move to          F7  Create folder\n\
         F9  Two panels   Tab  Switch panel    Cmd+R  Refresh\n\
         Delete or Cmd+Backspace  Trash        Shift+Delete   Delete permanently\n\
         +  Select...     -  Deselect...       *  Invert selection\n\
         Space            Toggle selection     Cmd+A          Select all\n\
         Cmd+C            Copy paths           Cmd+V          Copy files here\n\
         Option+Up        Same folder in other panel\n\
         Option+Left/Right  Open folder in other panel\n\
         Option+0..9      Open bookmark        Option+Shift+0..9  Set bookmark\n\
         Option+F1/F2     Edit panel address   Option+F12     Folders history\n\
         \n\
         Drag between panels copies; hold Cmd to move.\n\
         Drag out of the window to drop files in Finder.\n\
         \n\
         On Mac keyboards, hold Fn for the F keys unless they are set to\n\
         act as standard function keys in System Settings.",
    )
}

/// The app's icon, name, version and where it comes from.
#[derive(Default)]
pub struct AboutDialog {
    icon: Option<egui::TextureHandle>,
}

impl Dialog for AboutDialog {
    fn show(&mut self, _app: &mut App, ctx: &Context) -> bool {
        if self.icon.is_none() {
            let bytes = include_bytes!("../../packaging/icon.png");
            self.icon = crate::mac::decode_png(bytes).map(|image| {
                // Mipmaps keep the large image smooth when drawn small.
                let options = egui::TextureOptions {
                    mipmap_mode: Some(egui::TextureFilter::Linear),
                    ..egui::TextureOptions::LINEAR
                };
                ctx.load_texture("about-icon", image, options)
            });
        }
        // The menu label ends in dots; a title should not.
        let title = tr("About AnyZip...");
        modal(ctx, title.trim_end_matches('.'), 420.0, |ui| {
            ui.vertical_centered(|ui| {
                if let Some(icon) = &self.icon {
                    ui.add(egui::Image::new(icon).fit_to_exact_size(egui::vec2(96.0, 96.0)));
                }
                ui.heading(format!("AnyZip {}", env!("CARGO_PKG_VERSION")));
                ui.label("A file manager and archiver for macOS.");
                let repository = env!("CARGO_PKG_REPOSITORY");
                ui.hyperlink_to(repository.trim_start_matches("https://"), repository);
            });
            ui.separator();
            ui.label(
                "Compression engine: 7-Zip 26.07, Copyright (c) 1999-2026 Igor Pavlov, \
                 GNU LGPL with unRAR license restriction. See 7-Zip-License.txt in the app.",
            );
            ui.hyperlink_to("www.7-zip.org", "https://www.7-zip.org");
            ui.separator();
            let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
            !(ui.button(tr("OK")).clicked() || enter)
        })
    }
}
