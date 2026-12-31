//! The application window: panels, dialogs, jobs, keyboard and drag and drop.

mod add;
mod bench;
mod commands;
mod dialogs;
mod menu;
mod options;
mod panel;
mod progress;
mod toolbar;
mod view;

use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime};

use anyzip::fsx;
use anyzip::i18n::{self, tr};
use anyzip::job::{Job, Output, Reply};
use anyzip::ops::Enclosing;
use anyzip::ops::{self, Extract};
use anyzip::settings::Settings;
use egui::{Context, Key, Modifiers};

use self::commands::Command;
use self::dialogs::{Dialog, MessageDialog};
use self::panel::Panel;
use crate::mac;

/// A file opened from an archive, watched so changes can be written back.
struct Watch {
    file: PathBuf,
    temp: PathBuf,
    archive: PathBuf,
    folder: String,
    password: Option<String>,
    modified: Option<SystemTime>,
    updatable: bool,
    /// Outer archives that must be rewritten too, and their temporary files.
    enclosing: Vec<Enclosing>,
    temps: Vec<Rc<panel::TempDir>>,
}

/// What was asked for on the command line, as by a Finder Quick Action.
pub struct Launch {
    pub action: Option<String>,
    pub paths: Vec<PathBuf>,
}

pub struct App {
    pub settings: Settings,
    pub panels: [Panel; 2],
    pub active: usize,
    pub hovered_panel: usize,
    pub focus_path: Option<usize>,
    pub icons: mac::Icons,
    pub jobs: Vec<progress::Running>,
    dialogs: Vec<Box<dyn Dialog>>,
    menu: Option<menu::MenuBar>,
    watches: Vec<Watch>,
    last_poll: Instant,
    launch: Option<Launch>,
    quit_when_idle: bool,
    typed: (String, Instant),
}

fn modified(p: &std::path::Path) -> Option<SystemTime> {
    p.metadata().and_then(|m| m.modified()).ok()
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, launch: Launch) -> Self {
        let settings = Settings::load();
        if let Err(e) = i18n::load(&settings.language_file) {
            eprintln!("{e}");
        }
        mac::set_wake(cc.egui_ctx.clone());
        let home = dirs::home_dir().unwrap_or_else(|| "/".into());
        let start = |saved: &str| {
            let p = PathBuf::from(saved);
            Panel::new(if p.is_dir() { p } else { home.clone() })
        };
        let mut panels = [
            start(&settings.panel_paths[0]),
            start(&settings.panel_paths[1]),
        ];
        for p in &mut panels {
            p.reload(&settings);
        }
        let menu = menu::MenuBar::install(&cc.egui_ctx, &settings);
        App {
            settings,
            panels,
            active: 0,
            hovered_panel: 0,
            focus_path: None,
            icons: Default::default(),
            jobs: Vec::new(),
            dialogs: Vec::new(),
            menu: Some(menu),
            watches: Vec::new(),
            last_poll: Instant::now(),
            launch: Some(launch),
            quit_when_idle: false,
            typed: (String::new(), Instant::now()),
        }
    }

    pub fn dialog(&mut self, d: impl Dialog + 'static) {
        self.dialogs.push(Box::new(d));
    }

    pub fn rebuild_menu(&mut self, ctx: &Context) {
        self.menu = None;
        self.menu = Some(menu::MenuBar::install(ctx, &self.settings));
    }

    fn watch_file(&mut self, watch: Watch) {
        self.watches.push(watch);
    }

    fn run_launch(&mut self, ctx: &Context) {
        let Some(launch) = self.launch.take() else {
            return;
        };
        let Some(first) = launch.paths.first().cloned() else {
            return;
        };
        let Some(action) = launch.action else {
            return self.go_to(ctx, 0, first);
        };
        if action == "open" {
            return self.go_to(ctx, 0, first);
        }
        let Some(parent) = first.parent() else { return };
        self.panels[0].set_dir(parent.to_path_buf(), &self.settings);
        let wanted: Vec<String> = launch
            .paths
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        let p = &mut self.panels[0];
        p.selected = (0..p.rows.len())
            .filter(|i| wanted.contains(&p.rows[*i].key))
            .collect();
        p.focus = p.selected.first().copied();
        if p.selected.is_empty() {
            return self.show_error(format!("Cannot find {}", first.display()));
        }
        let command = match action.as_str() {
            "extract" => Command::Extract,
            "extract-here" => Command::ExtractHere,
            "extract-to" => Command::ExtractTo,
            "test" => Command::Test,
            "add" => Command::Add,
            "email" => Command::CompressEmail,
            "compress-7z" => Command::Compress("7z", false),
            "compress-7z-email" => Command::Compress("7z", true),
            "compress-zip" => Command::Compress("zip", false),
            "compress-zip-email" => Command::Compress("zip", true),
            "hash-file" => Command::HashFile,
            "hash-test" => Command::HashTest,
            other => {
                let method = other
                    .strip_prefix("hash-")
                    .and_then(|m| ops::HASH_METHODS.iter().find(|x| x.1 == m).map(|x| x.1));
                match method {
                    Some(m) => Command::Hash(m),
                    None => return self.show_error(format!("Unknown action: {other}")),
                }
            }
        };
        self.quit_when_idle = true;
        self.run_command(ctx, command);
    }

    fn periodic(&mut self, ctx: &Context) {
        ctx.request_repaint_after(Duration::from_secs(1));
        if self.last_poll.elapsed() < Duration::from_secs(1) {
            return;
        }
        self.last_poll = Instant::now();
        if self.settings.auto_refresh && self.dialogs.is_empty() {
            for p in &mut self.panels {
                if p.is_stale() {
                    p.reload(&self.settings);
                }
            }
        }
        if !self.dialogs.is_empty() || !self.jobs.is_empty() {
            return;
        }
        let changed = self.watches.iter_mut().find_map(|w| {
            let now = modified(&w.file);
            (now.is_some() && now != w.modified).then(|| {
                w.modified = now;
                (
                    w.file.clone(),
                    w.archive.clone(),
                    w.folder.clone(),
                    w.password.clone(),
                    w.updatable,
                    w.enclosing.clone(),
                    w.temps.clone(),
                )
            })
        });
        let Some((file, archive, folder, password, updatable, enclosing, temps)) = changed else {
            return;
        };
        let name = file
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        if !updatable {
            return self.show_error(tr("Cannot update file\n'{0}'").replace("{0}", &name));
        }
        let question = tr("File '{0}' was modified.\nDo you want to update it in the archive?")
            .replace("\\n", "\n")
            .replace("{0}", &name);
        self.dialog(MessageDialog::confirm(
            "AnyZip",
            question,
            move |app, ctx| {
                let a = archive.clone();
                let temps = temps.clone();
                app.run_job(
                    ctx,
                    tr("Updating"),
                    password,
                    move |w| {
                        ops::add_to_archive(w, &a, &folder, &[file])?;
                        ops::store_in_enclosing(w, &enclosing)?;
                        Ok(Output::default())
                    },
                    move |app, ctx, result| {
                        drop(temps);
                        if let Err(e) = result {
                            app.show_error(e);
                        }
                        for i in 0..2 {
                            if app.panels[i].arc().is_some_and(|x| x.file == archive) {
                                app.refresh_archive(ctx, i);
                                break;
                            }
                        }
                    },
                );
            },
        ));
    }

    fn keyboard(&mut self, ctx: &Context) {
        if !self.dialogs.is_empty()
            || self.jobs.iter().any(|j| j.job.lock().prompt.is_some())
            || ctx.text_edit_focused()
            || egui::Popup::is_any_open(ctx)
        {
            return;
        }
        // Tab switches panels here; it must not also move widget focus.
        if let Some(id) = ctx.memory(|m| m.focused()) {
            ctx.memory_mut(|m| m.surrender_focus(id));
        }
        let events = ctx.input(|i| i.events.clone());
        for event in events {
            match event {
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => self.key(ctx, key, modifiers),
                egui::Event::Copy => {
                    let paths: Vec<String> = self
                        .panel()
                        .targets()
                        .iter()
                        .map(|r| r.key.clone())
                        .collect();
                    ctx.copy_text(paths.join("\n"));
                }
                egui::Event::Paste(text) => self.paste(ctx, &text),
                egui::Event::Text(t) => self.text(ctx, &t),
                _ => {}
            }
        }
    }

    /// Copies the files named on the clipboard into the current folder.
    fn paste(&mut self, ctx: &Context, text: &str) {
        let files: Vec<PathBuf> = text
            .lines()
            .map(|l| PathBuf::from(l.trim()))
            .filter(|p| p.is_absolute() && p.exists())
            .collect();
        if !files.is_empty() {
            let index = self.active;
            self.accept_files(ctx, index, files);
        }
    }

    fn text(&mut self, ctx: &Context, t: &str) {
        match t {
            "+" => self.run_command(ctx, Command::SelectMask),
            "-" => self.run_command(ctx, Command::DeselectMask),
            "*" => self.run_command(ctx, Command::Invert),
            "\\" => self.run_command(ctx, Command::Root),
            " " => {}
            _ => {
                // Type-ahead: jump to the first name starting with the text.
                if self.typed.1.elapsed() > Duration::from_millis(900) {
                    self.typed.0.clear();
                }
                self.typed.0.push_str(&t.to_lowercase());
                self.typed.1 = Instant::now();
                let p = &mut self.panels[self.active];
                if let Some(i) = p
                    .rows
                    .iter()
                    .position(|r| r.name.to_lowercase().starts_with(&self.typed.0))
                {
                    p.focus = Some(i);
                    p.anchor = Some(i);
                    p.selected = [i].into();
                    p.scroll_to_focus = true;
                }
            }
        }
    }

    fn move_focus(&mut self, step: i64, shift: bool) {
        let alternative = self.settings.alternative_selection;
        let p = &mut self.panels[self.active];
        if p.rows.is_empty() {
            return;
        }
        let last = p.rows.len() as i64 - 1;
        let now = p.focus.map(|f| f as i64).unwrap_or(-1);
        let next = now.saturating_add(step).clamp(0, last) as usize;
        p.focus = Some(next);
        if shift {
            let anchor = p.anchor.unwrap_or(next);
            p.selected = (anchor.min(next)..=anchor.max(next)).collect();
        } else {
            p.anchor = Some(next);
            if !alternative {
                p.selected = [next].into();
            }
        }
        p.scroll_to_focus = true;
    }

    fn key(&mut self, ctx: &Context, key: Key, m: Modifiers) {
        use Command as C;
        let index = self.active;
        let digit = [
            Key::Num0,
            Key::Num1,
            Key::Num2,
            Key::Num3,
            Key::Num4,
            Key::Num5,
            Key::Num6,
            Key::Num7,
            Key::Num8,
            Key::Num9,
        ]
        .iter()
        .position(|k| *k == key);
        if let (true, Some(n)) = (m.alt, digit) {
            let c = if m.shift {
                C::AddFavorite(n)
            } else {
                C::OpenFavorite(n)
            };
            return self.run_command(ctx, c);
        }
        match key {
            Key::ArrowDown => self.move_focus(1, m.shift),
            Key::ArrowUp if m.alt => self.same_folder(ctx),
            Key::ArrowUp if !m.command => self.move_focus(-1, m.shift),
            Key::ArrowLeft | Key::ArrowRight if m.alt => self.open_in_other(ctx),
            Key::PageDown if !m.command => self.move_focus(20, m.shift),
            Key::PageUp => self.move_focus(-20, m.shift),
            Key::Home => self.move_focus(i64::MIN / 2, m.shift),
            Key::End => self.move_focus(i64::MAX / 2, m.shift),
            Key::Enter if !m.alt => self.run_command(ctx, C::Open),
            Key::Backspace if m.command && m.shift => self.run_command(ctx, C::DeletePermanently),
            Key::Backspace if m.command => self.run_command(ctx, C::Delete),
            Key::Backspace => self.run_command(ctx, C::Up),
            Key::Delete if m.shift => self.run_command(ctx, C::DeletePermanently),
            Key::Delete => self.run_command(ctx, C::Delete),
            Key::Tab if self.settings.two_panels => self.active = 1 - index,
            Key::Space | Key::Insert => {
                let p = &mut self.panels[index];
                if let Some(f) = p.focus {
                    if !p.selected.remove(&f) {
                        p.selected.insert(f);
                    }
                    if key == Key::Insert {
                        self.move_focus(1, false);
                    }
                }
            }
            Key::A if m.command => self.run_command(ctx, C::SelectAll),
            Key::F1 if m.alt => self.focus_path = Some(0),
            Key::F2 if m.alt => self.focus_path = Some(usize::from(self.settings.two_panels)),
            Key::Escape => self.panels[index].selected.clear(),
            _ => {}
        }
    }

    fn same_folder(&mut self, ctx: &Context) {
        if self.settings.two_panels {
            let dir = self.panel().dir.clone();
            let other = 1 - self.active;
            let was = self.active;
            self.go_to(ctx, other, dir);
            self.active = was;
        }
    }

    fn open_in_other(&mut self, ctx: &Context) {
        let Some(row) = self.panel().focused().filter(|r| r.is_dir && !r.up) else {
            return;
        };
        if self.settings.two_panels && !self.panel().in_archive() {
            let path = PathBuf::from(&row.key);
            let was = self.active;
            self.go_to(ctx, 1 - was, path);
            self.active = was;
        }
    }

    /// Files dropped or pasted onto a panel.
    fn accept_files(&mut self, ctx: &Context, index: usize, files: Vec<PathBuf>) {
        if self.panels[index].in_archive() {
            return self.add_files_to_panel(index, files, false);
        }
        if let [one] = files.as_slice()
            && one.is_file()
            && commands::is_archive_name(&one.to_string_lossy())
        {
            return self.go_to(ctx, index, one.clone());
        }
        let dir = self.panels[index].dir.clone();
        let Some(first) = files.first() else { return };
        let source = first.parent().map(PathBuf::from).unwrap_or_default();
        let names: Vec<String> = files
            .iter()
            .map(|f| match f.strip_prefix(&source) {
                Ok(r) => r.to_string_lossy().into_owned(),
                Err(_) => f.to_string_lossy().into_owned(),
            })
            .collect();
        let base = first
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let pairs: Vec<(PathBuf, PathBuf)> = files
            .iter()
            .filter_map(|f| Some((f.clone(), dir.join(f.file_name()?))))
            .filter(|(a, b)| a != b)
            .collect();
        let text = format!("{}: {}", tr("Files"), files.len());
        let d = MessageDialog::new("AnyZip", text)
            .choice("Add to archive...", move |app, _| {
                let d = add::AddDialog::new(app, source, names, base, false);
                app.dialog(d);
            })
            .choice("Copy here", move |app, ctx| {
                app.run_job(
                    ctx,
                    tr("Copying..."),
                    None,
                    move |w| {
                        fsx::Transfer {
                            worker: w,
                            mode: fsx::OverwriteMode::Ask,
                            moving: false,
                        }
                        .run(&pairs)
                        .map(|()| Output::default())
                    },
                    |app, _, result| {
                        if let Err(e) = result {
                            app.show_error(e);
                        }
                        app.reload_panels();
                    },
                );
            });
        self.dialog(d);
    }

    /// Starts a native drag once rows are dragged past the window edge.
    fn drag_out(&mut self, ctx: &Context, frame: &eframe::Frame) {
        let Some(payload) = egui::DragAndDrop::payload::<view::DragPayload>(ctx) else {
            return;
        };
        let outside = ctx.input(|i| {
            i.pointer.primary_down()
                && i.pointer
                    .latest_pos()
                    .is_none_or(|p| !i.viewport_rect().contains(p))
        });
        if !outside {
            return;
        }
        egui::DragAndDrop::clear_payload(ctx);
        match self.files_for_drag(payload.panel) {
            Ok(files) if !files.is_empty() => {
                let image = drag::Image::Raw(include_bytes!("../../packaging/drag.png").to_vec());
                if let Err(e) = drag::start_drag(
                    frame,
                    drag::DragItem::Files(files),
                    image,
                    |_, _| {},
                    drag::Options::default(),
                ) {
                    self.show_error(e);
                }
            }
            Ok(_) => {}
            Err(e) => self.show_error(e),
        }
    }

    /// Real files for the dragged rows, extracting from an archive if needed.
    fn files_for_drag(&mut self, index: usize) -> anyhow::Result<Vec<PathBuf>> {
        const LIMIT: u64 = 512 << 20;
        let p = &self.panels[index];
        let targets = p.targets();
        let Some(level) = p.arc() else {
            return Ok(targets.iter().map(|r| PathBuf::from(&r.key)).collect());
        };
        let size: u64 = targets.iter().filter_map(|r| r.size).sum();
        anyhow::ensure!(
            size <= LIMIT,
            "{}",
            tr("Too large to drag. Use Extract instead.")
        );
        let temp = fsx::temp_dir()?;
        let extract = Extract {
            dest: temp.clone(),
            items: targets.iter().map(|r| r.key.clone()).collect(),
            prefix: p.sub.clone(),
            overwrite: fsx::OverwriteMode::Overwrite,
            quarantine: self.settings.quarantine,
            ..Default::default()
        };
        let names: Vec<String> = targets.iter().map(|r| r.name.clone()).collect();
        let archive = level.file.clone();
        // The pointer is still down, so this has to finish before returning.
        Job::spawn(
            "drag",
            std::sync::Arc::new(|| {}),
            level.password.clone(),
            move |w| extract.run(w, &archive).map(|()| Output::default()),
        )
        .wait(|_| Reply::Password(None))?;
        Ok(names
            .iter()
            .map(|n| temp.join(n))
            .filter(|f| f.exists())
            .collect())
    }

    fn idle(&self) -> bool {
        self.dialogs.is_empty() && self.jobs.is_empty()
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.run_launch(&ctx);
        let opened = mac::take_opened();
        if let Some(path) = opened.into_iter().next() {
            let index = self.active;
            self.go_to(&ctx, index, path);
        }
        let commands = self.menu.as_ref().map(|m| m.take()).unwrap_or_default();
        for c in commands {
            // Menu commands wait while a dialog is open; quitting does not.
            if self.dialogs.is_empty() || c == Command::Exit {
                self.run_command(&ctx, c);
            }
        }
        self.keyboard(&ctx);
        self.periodic(&ctx);

        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        if !dropped.is_empty() && self.dialogs.is_empty() {
            self.accept_files(&ctx, self.active, dropped);
        }

        toolbar::show(self, ui);
        if self.settings.two_panels {
            let width = ui.available_width();
            egui::Panel::left("panel0")
                .resizable(true)
                .default_size(width / 2.0)
                .size_range(240.0..=(width - 240.0).max(240.0))
                .show(ui, |ui| view::show(self, ui, 0));
            egui::CentralPanel::default().show(ui, |ui| view::show(self, ui, 1));
        } else {
            self.active = 0;
            egui::CentralPanel::default().show(ui, |ui| view::show(self, ui, 0));
        }
        self.drag_out(&ctx, frame);

        // Dialogs opened while another is drawn stack above it.
        let mut dialogs = std::mem::take(&mut self.dialogs);
        dialogs.retain_mut(|d| d.show(self, &ctx));
        dialogs.append(&mut self.dialogs);
        self.dialogs = dialogs;
        self.show_jobs(&ctx);

        if let Some(m) = &mut self.menu {
            m.sync(&self.settings);
        }
        if self.quit_when_idle && self.idle() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn on_exit(&mut self) {
        // Cancel running work so no engine outlives the window. Closing the
        // dialogs stops theirs, such as the benchmark.
        self.dialogs.clear();
        for j in &self.jobs {
            j.job.cancel();
        }
        // Give workers a moment to remove partial archives and temp files.
        let deadline = Instant::now() + std::time::Duration::from_secs(5);
        while self.jobs.iter().any(|j| !j.job.lock().done) && Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        for i in 0..2 {
            self.settings.panel_paths[i] = self.panels[i].dir.to_string_lossy().into_owned();
        }
        if let Err(e) = self.settings.save() {
            eprintln!("Cannot save settings: {e}");
        }
        // Edited copies with unsaved changes are kept for recovery.
        for w in &self.watches {
            if modified(&w.file) == w.modified {
                let _ = std::fs::remove_dir_all(&w.temp);
            }
        }
    }
}
