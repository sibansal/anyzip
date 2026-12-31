//! The "Add to Archive" dialog and its Options window.

use std::path::PathBuf;

use anyzip::compress::{
    FORMATS, LEVEL_NAMES, Options, PathMode, Solid, UpdateMode, format, size_label,
};
use anyzip::i18n::tr;
use anyzip::job::Output;
use anyzip::ops::Compress;
use anyzip::settings::{self, WorkFolder};
use egui::{Context, Ui};

use super::App;
use super::dialogs::{Dialog, MessageDialog, combo, modal, ok_cancel, volume_field};

pub struct AddDialog {
    dir: PathBuf,
    names: Vec<String>,
    has_dir: bool,
    archive: String,
    o: Options,
    password_again: String,
    show_password: bool,
    email: bool,
    more: bool,
    cpus: u32,
}

impl AddDialog {
    pub fn new(app: &App, dir: PathBuf, names: Vec<String>, base: String, email: bool) -> Self {
        let has_dir = names.iter().any(|n| dir.join(n).is_dir());
        let mut o = Options::new(&app.settings.last_format);
        o.level = app.settings.last_level;
        // Single-file formats are not offered for folders or several files.
        if format(&o.format).single && (has_dir || names.len() != 1) {
            o.format = "7z".into();
        }
        fix_level(&mut o);
        let ext = format(&o.format).ext;
        AddDialog {
            archive: format!("{base}.{ext}"),
            dir,
            names,
            has_dir,
            o,
            password_again: String::new(),
            show_password: false,
            email,
            more: false,
            cpus: std::thread::available_parallelism()
                .map(|n| n.get() as u32)
                .unwrap_or(4),
        }
    }

    fn set_extension(&mut self) {
        let fmt = format(&self.o.format);
        let ext = if self.o.sfx && fmt.sfx {
            "sfx"
        } else {
            fmt.ext
        };
        let known = |e: &str| e == "sfx" || FORMATS.iter().any(|f| f.ext == e);
        let stem = match self.archive.rsplit_once('.') {
            Some((s, e)) if known(e) => s.to_string(),
            _ => self.archive.clone(),
        };
        // A self-extracting archive is a program; `.sfx` marks it.
        self.archive = format!("{stem}.{ext}");
    }

    fn target(&self) -> PathBuf {
        let p = super::view::expand_home(&self.archive);
        if p.is_absolute() { p } else { self.dir.join(p) }
    }

    fn left(&mut self, ui: &mut Ui) {
        let cpus = self.cpus;
        egui::Grid::new("add_left")
            .num_columns(2)
            .spacing([12.0, 6.0])
            .show(ui, |ui| {
                ui.label(tr("Archive format:"));
                let before = self.o.format.clone();
                egui::ComboBox::from_id_salt("format")
                    .selected_text(&before)
                    .show_ui(ui, |ui| {
                        for f in FORMATS {
                            if f.single && (self.has_dir || self.names.len() != 1) {
                                continue;
                            }
                            ui.selectable_value(&mut self.o.format, f.name.to_string(), f.name);
                        }
                    });
                if before != self.o.format {
                    let password = std::mem::take(&mut self.o.password);
                    self.o = Options {
                        password,
                        level: self.o.level,
                        update: self.o.update,
                        path_mode: self.o.path_mode,
                        delete_after: self.o.delete_after,
                        ..Options::new(&self.o.format)
                    };
                    fix_level(&mut self.o);
                    self.set_extension();
                }
                ui.end_row();
                let fmt = format(&self.o.format);

                ui.label(tr("Compression level:"));
                let level_name = |l: u32| {
                    let name = LEVEL_NAMES
                        .iter()
                        .find(|x| x.0 == l)
                        .map(|x| x.1)
                        .unwrap_or("");
                    format!("{l} - {}", tr(name))
                };
                let level = self.o.level;
                egui::ComboBox::from_id_salt("level")
                    .selected_text(level_name(level))
                    .show_ui(ui, |ui| {
                        for l in fmt.levels {
                            ui.selectable_value(&mut self.o.level, *l, level_name(*l));
                        }
                    });
                if level != self.o.level {
                    // Level-dependent choices go back to automatic.
                    self.o.dict = None;
                    self.o.word = None;
                }
                ui.end_row();

                let stored = self.o.level == 0 && fmt.name != "tar";
                ui.label(tr("Compression method:"));
                ui.add_enabled_ui(!fmt.methods.is_empty() && !stored, |ui| {
                    let auto = fmt.methods.first().copied().unwrap_or("");
                    let text = self
                        .o
                        .method
                        .clone()
                        .unwrap_or_else(|| format!("*  {auto}"));
                    let before = self.o.method.clone();
                    egui::ComboBox::from_id_salt("method")
                        .selected_text(if stored { String::new() } else { text })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.o.method, None, format!("*  {auto}"));
                            for m in fmt.methods {
                                ui.selectable_value(&mut self.o.method, Some(m.to_string()), *m);
                            }
                        });
                    if before != self.o.method {
                        self.o.dict = None;
                        self.o.word = None;
                    }
                });
                ui.end_row();

                ui.label(tr("Dictionary size:"));
                let choices = self.o.dict_choices();
                let auto = self.o.default_dict().map(size_label);
                auto_combo(
                    ui,
                    "dict",
                    !stored && choices.len() > 1,
                    &mut self.o.dict,
                    auto,
                    &choices,
                    size_label,
                );
                ui.end_row();

                ui.label(tr("Word size:"));
                let choices = self.o.word_choices();
                let auto = self.o.default_word().map(|w| w.to_string());
                auto_combo(
                    ui,
                    "word",
                    !stored && !choices.is_empty(),
                    &mut self.o.word,
                    auto,
                    &choices,
                    |w| w.to_string(),
                );
                ui.end_row();

                ui.label(tr("Solid Block size:"));
                ui.add_enabled_ui(fmt.solid && !stored, |ui| {
                    let label = |s: Solid| match s {
                        Solid::Auto => format!("*  {}", size_label(self.o.default_solid_block())),
                        Solid::Off => tr("Non-solid"),
                        Solid::Block(n) => size_label(1 << n),
                        Solid::Full => tr("Solid"),
                    };
                    let mut choices = vec![Solid::Auto];
                    if fmt.name == "7z" {
                        choices.push(Solid::Off);
                    }
                    choices.extend((20..=36).map(Solid::Block));
                    if fmt.name == "7z" {
                        choices.push(Solid::Full);
                    }
                    let labels: Vec<String> = choices.iter().map(|c| label(*c)).collect();
                    let selected = if fmt.solid {
                        label(self.o.solid)
                    } else {
                        String::new()
                    };
                    egui::ComboBox::from_id_salt("solid")
                        .selected_text(selected)
                        .show_ui(ui, |ui| {
                            for (c, l) in choices.iter().zip(labels) {
                                ui.selectable_value(&mut self.o.solid, *c, l);
                            }
                        });
                });
                ui.end_row();

                ui.label(tr("Number of CPU threads:"));
                let choices: Vec<u32> = (1..=self.o.max_threads(cpus)).collect();
                ui.horizontal(|ui| {
                    let auto = self.o.default_threads(cpus).to_string();
                    auto_combo(
                        ui,
                        "threads",
                        fmt.threads && choices.len() > 1,
                        &mut self.o.threads,
                        Some(auto),
                        &choices,
                        |t| t.to_string(),
                    );
                    ui.weak(format!("/ {cpus}"));
                });
                ui.end_row();

                let (compress, decompress) = self.o.memory_usage(cpus);
                ui.label(tr("Memory usage for Compressing:"));
                ui.horizontal(|ui| {
                    ui.label(format!("{} MB", compress >> 20));
                    ui.add_enabled_ui(fmt.mem_use, |ui| {
                        let selected = self.o.mem_limit.clone().unwrap_or_else(|| "* 80%".into());
                        egui::ComboBox::from_id_salt("mem")
                            .width(70.0)
                            .selected_text(selected)
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut self.o.mem_limit, None, "* 80%");
                                for m in ["10%", "25%", "50%", "70%", "90%", "100%"]
                                    .into_iter()
                                    .chain(["1g", "2g", "4g", "8g", "16g"])
                                {
                                    let v = Some(m.to_string());
                                    ui.selectable_value(&mut self.o.mem_limit, v, m);
                                }
                            });
                    });
                });
                ui.end_row();

                ui.label(tr("Memory usage for Decompressing:"));
                ui.label(format!("{} MB", decompress >> 20));
                ui.end_row();

                ui.label(tr("Split to volumes, bytes:"));
                volume_field(ui, &mut self.o.volumes);
                ui.end_row();

                ui.label(tr("Parameters:"));
                ui.add(egui::TextEdit::singleline(&mut self.o.parameters).desired_width(200.0));
                ui.end_row();

                ui.label("");
                if ui.button(tr("Options")).clicked() {
                    self.more = !self.more;
                }
                ui.end_row();
            });
    }

    fn right(&mut self, ui: &mut Ui) {
        let fmt = format(&self.o.format);
        ui.label(tr("Update mode:"));
        combo(ui, "update", &mut self.o.update, &UpdateMode::ALL);
        ui.label(tr("Path mode:"));
        combo(ui, "paths", &mut self.o.path_mode, &PathMode::ALL);
        ui.group(|ui| {
            ui.set_width(ui.available_width());
            ui.strong(tr("Options"));
            let sfx = fmt.sfx && self.o.volumes.is_empty();
            let box_ = egui::Checkbox::new(&mut self.o.sfx, tr("Create SFX archive"));
            if ui.add_enabled(sfx, box_).changed() {
                self.set_extension();
            }
            ui.checkbox(&mut self.o.shared, tr("Compress shared files"));
            ui.checkbox(
                &mut self.o.delete_after,
                tr("Delete files after compression"),
            );
        });
        ui.add_enabled_ui(fmt.encrypt, |ui| {
            ui.group(|ui| {
                ui.set_width(ui.available_width());
                ui.strong(tr("Encryption"));
                let show = self.show_password;
                let field = |ui: &mut Ui, v: &mut String| {
                    ui.add(
                        egui::TextEdit::singleline(v)
                            .password(!show)
                            .desired_width(f32::INFINITY),
                    );
                };
                ui.label(tr("Enter password:"));
                field(ui, &mut self.o.password);
                if !show {
                    ui.label(tr("Reenter password:"));
                    field(ui, &mut self.password_again);
                }
                ui.checkbox(&mut self.show_password, tr("Show Password"));
                ui.horizontal(|ui| {
                    ui.label(tr("Encryption method:"));
                    if fmt.name == "zip" {
                        if self.o.encryption.is_empty() {
                            self.o.encryption = "ZipCrypto".into();
                        }
                        egui::ComboBox::from_id_salt("enc")
                            .selected_text(&self.o.encryption)
                            .show_ui(ui, |ui| {
                                for m in ["ZipCrypto", "AES-256"] {
                                    let v = m.to_string();
                                    ui.selectable_value(&mut self.o.encryption, v, m);
                                }
                            });
                    } else {
                        ui.label(if fmt.encrypt { "AES-256" } else { "" });
                    }
                });
                if fmt.encrypt_names {
                    ui.checkbox(&mut self.o.encrypt_names, tr("Encrypt file names"));
                }
            });
        });
    }

    fn more_options(&mut self, ui: &mut Ui) {
        let fmt = format(&self.o.format).name;
        ui.separator();
        ui.columns(2, |c| {
            c[0].strong(tr("Links"));
            let links = matches!(fmt, "7z" | "tar" | "wim" | "zip");
            c[0].add_enabled(
                links,
                egui::Checkbox::new(&mut self.o.symlinks, tr("Store symbolic links")),
            );
            c[0].add_enabled(
                matches!(fmt, "tar" | "wim"),
                egui::Checkbox::new(&mut self.o.hardlinks, tr("Store hard links")),
            );
            c[0].checkbox(
                &mut self.o.set_arc_mtime,
                tr("Set archive time to latest file time"),
            );
            c[0].checkbox(
                &mut self.o.preserve_atime,
                tr("Do not change source files last access time"),
            );
            c[1].strong(tr("Time"));
            if matches!(fmt, "zip" | "tar") {
                c[1].horizontal(|ui| {
                    ui.label(tr("Timestamp precision:"));
                    let choices: &[u32] = if fmt == "zip" { &[0, 1, 3] } else { &[0, 1] };
                    let name = |p: u32| match p {
                        0 => "100 ns (Windows)",
                        1 => "1 sec (Unix)",
                        _ => "2 sec (DOS)",
                    };
                    let selected = self.o.time_precision.map(name).unwrap_or("*");
                    egui::ComboBox::from_id_salt("precision")
                        .selected_text(selected)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.o.time_precision, None, "*");
                            for p in choices {
                                ui.selectable_value(&mut self.o.time_precision, Some(*p), name(*p));
                            }
                        });
                });
            }
            for (label, value, default) in [
                ("Store modification time", &mut self.o.mtime, true),
                ("Store creation time", &mut self.o.ctime, false),
                ("Store last access time", &mut self.o.atime, false),
            ] {
                let mut on = value.unwrap_or(default);
                let enabled = matches!(fmt, "7z" | "zip" | "wim" | "tar");
                if c[1]
                    .add_enabled(enabled, egui::Checkbox::new(&mut on, tr(label)))
                    .changed()
                {
                    *value = Some(on);
                }
            }
        });
    }

    fn accept(&mut self, app: &mut App, ctx: &Context) -> bool {
        let fail = |app: &mut App, m: String| {
            app.show_error(tr(&m));
            true
        };
        if !format(&self.o.format).encrypt {
            self.o.password.clear();
        } else if !self.show_password && self.o.password != self.password_again {
            return fail(app, "Passwords do not match".into());
        }
        if let Err(e) = self.o.validate(self.names.len(), self.has_dir) {
            return fail(app, e);
        }
        let archive = self.target();
        if archive.file_name().is_none() {
            return fail(app, "Specify the archive name".into());
        }
        app.settings.last_format = self.o.format.clone();
        app.settings.last_level = self.o.level;
        settings::remember(
            &mut app.settings.archive_history,
            &archive.to_string_lossy(),
        );
        app.save_settings();

        let out = self.o.output_path(&archive);
        let start = {
            let (o, dir, names) = (self.o.clone(), self.dir.clone(), self.names.clone());
            let (archive, email) = (archive.clone(), self.email);
            move |app: &mut App, ctx: &Context| {
                app.start_compress(ctx, o, archive, dir, names, email)
            }
        };
        // Adding to an existing archive is normal; say what will happen.
        if out.exists() && self.o.update == UpdateMode::Add {
            let text = format!(
                "{}\n{}",
                tr("File {0} is already exist").replace("{0}", &out.display().to_string()),
                tr("Add files to the existing archive?")
            );
            app.dialog(MessageDialog::confirm(tr("Add to Archive"), text, start));
        } else {
            start(app, ctx);
        }
        false
    }
}

fn fix_level(o: &mut Options) {
    let levels = format(&o.format).levels;
    if !levels.contains(&o.level) {
        o.level = if levels.contains(&5) { 5 } else { levels[0] };
    }
}

fn auto_combo<T: PartialEq + Copy>(
    ui: &mut Ui,
    id: &str,
    enabled: bool,
    value: &mut Option<T>,
    auto: Option<String>,
    choices: &[T],
    label: impl Fn(T) -> String,
) {
    ui.add_enabled_ui(enabled, |ui| {
        let auto = auto.map(|a| format!("*  {a}")).unwrap_or_default();
        let selected = value.map(&label).unwrap_or_else(|| auto.clone());
        egui::ComboBox::from_id_salt(id)
            .selected_text(selected)
            .show_ui(ui, |ui| {
                ui.selectable_value(value, None, auto);
                for c in choices {
                    ui.selectable_value(value, Some(*c), label(*c));
                }
            });
    });
}

impl Dialog for AddDialog {
    fn show(&mut self, app: &mut App, ctx: &Context) -> bool {
        let mut accepted = false;
        let history = app.settings.archive_history.clone();
        let keep = modal(ctx, &tr("Add to Archive"), 720.0, |ui| {
            ui.label(format!("{}  {}", tr("Archive:"), self.dir.display()));
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.archive)
                        .desired_width(ui.available_width() - 64.0),
                );
                ui.menu_button("▾", |ui| {
                    for h in &history {
                        if ui.button(h).clicked() {
                            self.archive.clone_from(h);
                            ui.close();
                        }
                    }
                });
                if ui.button("…").clicked() {
                    let dialog = rfd::FileDialog::new()
                        .set_directory(&self.dir)
                        .set_file_name(&self.archive);
                    if let Some(p) = dialog.save_file() {
                        self.archive = p.to_string_lossy().into_owned();
                    }
                }
            });
            ui.add_space(6.0);
            egui::ScrollArea::vertical()
                .max_height(520.0)
                .show(ui, |ui| {
                    ui.horizontal_top(|ui| {
                        ui.vertical(|ui| {
                            ui.set_width(400.0);
                            self.left(ui);
                        });
                        ui.separator();
                        ui.vertical(|ui| {
                            ui.set_width(290.0);
                            self.right(ui);
                        });
                    });
                    if self.more {
                        self.more_options(ui);
                    }
                });
            let (ok, cancel) = ok_cancel(ui, "OK");
            accepted = ok;
            !cancel
        });
        if accepted {
            return self.accept(app, ctx);
        }
        keep
    }
}

impl App {
    pub fn start_compress(
        &mut self,
        ctx: &Context,
        options: Options,
        archive: PathBuf,
        dir: PathBuf,
        names: Vec<String>,
        email: bool,
    ) {
        let working_dir = match self.settings.work_folder {
            WorkFolder::SystemTemp => Some(std::env::temp_dir()),
            WorkFolder::Current => None,
            WorkFolder::Specified => {
                Some(PathBuf::from(&self.settings.work_path)).filter(|p| p.is_dir())
            }
        };
        // "Removable drives only": fixed disks keep the temp file beside the archive.
        let removable = archive.starts_with("/Volumes");
        let working_dir = working_dir.filter(|_| !self.settings.work_removable_only || removable);
        let out = options.output_path(&archive);
        let job = Compress {
            options,
            archive,
            cwd: dir,
            names,
            working_dir,
        };
        self.run_job(
            ctx,
            tr("Compressing"),
            None,
            move |w| job.run(w).map(|()| Output::default()),
            move |app, _, result| {
                let ok = result.is_ok();
                if let Err(e) = result {
                    app.show_error(e);
                }
                app.reload_panels();
                if ok {
                    let index = app.active;
                    app.panels[index].focus_key(&out.to_string_lossy());
                    if email {
                        let r = std::process::Command::new("/usr/bin/open")
                            .args(["-a", "Mail"])
                            .arg(&out)
                            .status();
                        if !r.is_ok_and(|s| s.success()) {
                            app.show_error("Cannot open Mail");
                        }
                    }
                }
            },
        );
    }
}
