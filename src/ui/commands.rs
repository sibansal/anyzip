//! Every command of the menus, toolbar, context menu and keyboard.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use anyzip::engine::{self, Listing};
use anyzip::fsx::{self, OverwriteMode, Transfer};
use anyzip::i18n::tr;
use anyzip::job::Output;
use anyzip::ops::{self, Extract};
use anyzip::settings::{self, TimePrecision, ViewMode};
use egui::{Context, Ui};

use super::add::AddDialog;
use super::bench::BenchDialog;
use super::dialogs::{self, ExtractDialog, InputDialog, MessageDialog};
use super::options::OptionsDialog;
use super::panel::{ArcLevel, Panel, Row, SortKey, TempDir};
use super::{App, Watch, modified};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Command {
    Open,
    OpenInside,
    OpenInsideStar,
    OpenInsideHash,
    OpenOutside,
    View,
    Edit,
    Rename,
    CopyTo,
    MoveTo,
    Delete,
    DeletePermanently,
    Split,
    Combine,
    Properties,
    Comment,
    Hash(&'static str),
    HashFile,
    HashTest,
    Diff,
    CreateFolder,
    CreateFile,
    Link,
    Attributes,
    Exit,
    SelectAll,
    DeselectAll,
    Invert,
    SelectMask,
    DeselectMask,
    SelectType,
    DeselectType,
    SetView(ViewMode),
    Sort(SortKey),
    Flat,
    TwoPanels,
    Time(TimePrecision),
    Utc,
    ArchiveToolbar,
    StandardToolbar,
    LargeButtons,
    ButtonText,
    ShowHidden,
    Root,
    Up,
    History,
    Refresh,
    AutoRefresh,
    AddFavorite(usize),
    OpenFavorite(usize),
    Options,
    Benchmark,
    TempFiles,
    Help,
    About,
    Add,
    Extract,
    Test,
    ExtractHere,
    ExtractTo,
    Compress(&'static str, bool),
    CompressEmail,
    DropOnOtherPanel(bool),
}

/// Opens archives by type rather than launching them.
const ARCHIVE_EXTENSIONS: &[&str] = &[
    "7z", "zip", "rar", "tar", "gz", "tgz", "bz2", "tbz", "tbz2", "xz", "txz", "zst", "tzst",
    "lzma", "z", "cab", "iso", "wim", "swm", "esd", "arj", "lzh", "lha", "cpio", "rpm", "deb",
    "xar", "chm", "msi", "nsis", "udf", "vhd", "vhdx", "vmdk", "vdi", "qcow2", "squashfs",
    "cramfs", "apfs", "hfs", "ext", "fat", "ntfs", "001",
];

pub fn is_archive_name(name: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|x| ARCHIVE_EXTENSIONS.contains(&x.1.to_ascii_lowercase().as_str()))
}

/// The name without archive extensions, for "Extract to folder".
pub fn folder_name_for(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    for suffix in [
        ".tar.gz", ".tar.bz2", ".tar.xz", ".tar.zst", ".7z.001", ".zip.001",
    ] {
        if lower.ends_with(suffix) && name.len() > suffix.len() {
            return name[..name.len() - suffix.len()].to_string();
        }
    }
    match name.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem.to_string(),
        _ => format!("{name}~"),
    }
}

/// `*` and `?` matching without case, as in "Select...".
pub fn mask_matches(mask: &str, name: &str) -> bool {
    let m: Vec<char> = mask.to_lowercase().chars().collect();
    let n: Vec<char> = name.to_lowercase().chars().collect();
    let (mut i, mut j, mut star) = (0, 0, None);
    while j < n.len() {
        if i < m.len() && (m[i] == '?' || m[i] == n[j]) {
            i += 1;
            j += 1;
        } else if i < m.len() && m[i] == '*' {
            star = Some((i, j));
            i += 1;
        } else if let Some((si, sj)) = star {
            i = si + 1;
            j = sj + 1;
            star = Some((si, sj + 1));
        } else {
            return false;
        }
    }
    m[i..].iter().all(|c| *c == '*')
}

fn open_with(app_path: &str, file: &Path) -> anyhow::Result<()> {
    let mut c = std::process::Command::new("/usr/bin/open");
    if !app_path.is_empty() {
        c.arg("-a").arg(app_path);
    }
    let status = c.arg(file).status()?;
    anyhow::ensure!(status.success(), "Cannot open {}", file.display());
    Ok(())
}

/// Entries of the right-click menu, like 7-Zip's shell menu plus File.
pub fn context_menu(app: &App, ui: &mut Ui, index: usize) -> Option<Command> {
    let p = &app.panels[index];
    let targets = p.targets();
    let mut picked = None;
    let mut item = |ui: &mut Ui, label: String, c: Command| {
        if ui.button(label).clicked() {
            picked = Some(c);
            ui.close();
        }
    };
    let archive = !p.in_archive()
        && !targets.is_empty()
        && targets
            .iter()
            .all(|r| !r.is_dir && is_archive_name(&r.name));
    item(ui, tr("Open"), Command::Open);
    item(ui, tr("Open Outside"), Command::OpenOutside);
    if targets.first().is_some_and(|r| !r.is_dir) {
        item(ui, tr("View"), Command::View);
        item(ui, tr("Edit"), Command::Edit);
    }
    if targets.first().is_some_and(|r| !r.is_dir) {
        item(ui, tr("Open archive"), Command::OpenInside);
        ui.menu_button(tr("Open archive as"), |ui| {
            item(ui, "*".into(), Command::OpenInsideStar);
            item(ui, "#".into(), Command::OpenInsideHash);
        });
    }
    ui.separator();
    if !p.in_archive() {
        if archive {
            item(ui, tr("Extract files..."), Command::Extract);
            item(ui, tr("Extract Here"), Command::ExtractHere);
            let folder = targets
                .first()
                .map(|r| folder_name_for(&r.name))
                .filter(|_| targets.len() == 1)
                .unwrap_or_else(|| "*".into());
            item(
                ui,
                tr("Extract to {0}").replace("{0}", &format!("\"{folder}/\"")),
                Command::ExtractTo,
            );
            item(ui, tr("Test archive"), Command::Test);
            ui.separator();
        }
        if !targets.is_empty() {
            let base = app.default_archive_name(index);
            item(ui, tr("Add to archive..."), Command::Add);
            item(ui, tr("Compress and email..."), Command::CompressEmail);
            for ext in ["7z", "zip"] {
                let name = format!("\"{base}.{ext}\"");
                let fmt = if ext == "7z" { "7z" } else { "zip" };
                item(
                    ui,
                    tr("Add to {0}").replace("{0}", &name),
                    Command::Compress(fmt, false),
                );
                item(
                    ui,
                    tr("Compress to {0} and email").replace("{0}", &name),
                    Command::Compress(fmt, true),
                );
            }
            ui.separator();
        }
    } else {
        item(ui, tr("Add files..."), Command::Add);
        item(ui, tr("Create File"), Command::CreateFile);
        item(ui, tr("Extract files..."), Command::Extract);
        item(ui, tr("Test archive"), Command::Test);
        ui.separator();
    }
    ui.menu_button("CRC SHA", |ui| {
        for (label, method) in ops::HASH_METHODS {
            item(ui, (*label).into(), Command::Hash(method));
        }
        if !p.in_archive() {
            ui.separator();
            item(ui, "SHA-256 -> file.sha256".into(), Command::HashFile);
            item(ui, tr("Checksum : Test"), Command::HashTest);
        }
    });
    ui.separator();
    item(ui, tr("Copy To..."), Command::CopyTo);
    item(ui, tr("Move To..."), Command::MoveTo);
    item(ui, tr("Rename"), Command::Rename);
    item(ui, tr("Delete"), Command::Delete);
    item(ui, tr("Create Folder"), Command::CreateFolder);
    item(ui, tr("Properties"), Command::Properties);
    if app.settings.show_system_menu && !p.in_archive() && !targets.is_empty() {
        ui.separator();
        if ui.button(tr("Show in Finder")).clicked() {
            let _ = std::process::Command::new("/usr/bin/open")
                .arg("-R")
                .arg(&targets[0].key)
                .status();
            ui.close();
        }
    }
    picked
}

impl App {
    pub fn panel(&self) -> &Panel {
        &self.panels[self.active]
    }

    pub fn other_index(&self) -> usize {
        if self.settings.two_panels {
            1 - self.active
        } else {
            self.active
        }
    }

    pub fn show_error(&mut self, message: impl std::fmt::Display) {
        let message = message.to_string();
        if message != anyzip::job::CANCELLED {
            self.dialog(MessageDialog::new("AnyZip", message));
        }
    }

    fn report(&mut self, result: anyhow::Result<()>) {
        if let Err(e) = result {
            self.show_error(e);
        }
    }

    pub fn save_settings(&mut self) {
        if let Err(e) = self.settings.save() {
            self.show_error(format!("Cannot save settings: {e}"));
        }
    }

    pub fn reload_panels(&mut self) {
        for p in &mut self.panels {
            p.reload(&self.settings);
        }
    }

    /// Re-reads open archives after they were modified.
    pub fn refresh_archive(&mut self, ctx: &Context, index: usize) {
        let Some(level) = self.panels[index].arcs.last() else {
            self.reload_panels();
            return;
        };
        let (file, password) = (level.file.clone(), level.password.clone());
        let kind = level.kind.clone();
        let f = file.clone();
        self.quiet_job(
            ctx,
            tr("Opening..."),
            password,
            move |w| ops::list(w, &f, ""),
            move |app, _ctx, result| match result {
                Ok(out) => {
                    let mut listing = engine::parse_listing(&out.text);
                    if listing.kind().is_empty() {
                        listing.props.push(("Type".into(), kind));
                    }
                    let listing = Rc::new(listing);
                    for p in &mut app.panels {
                        for a in p.arcs.iter_mut().filter(|a| a.file == file) {
                            a.listing = listing.clone();
                            a.password = out.password.clone();
                        }
                    }
                    app.reload_panels();
                }
                Err(e) => app.show_error(e),
            },
        );
    }

    /// Opens a folder, or an archive file, in a panel.
    pub fn go_to(&mut self, ctx: &Context, index: usize, path: PathBuf) {
        self.active = index;
        if path.is_dir() {
            let dir = std::fs::canonicalize(&path).unwrap_or(path);
            settings::remember(&mut self.settings.folder_history, &dir.to_string_lossy());
            self.panels[index].set_dir(dir, &self.settings);
        } else if path.is_file() {
            self.open_archive(ctx, index, path, "");
        } else {
            self.show_error(format!("Cannot find {}", path.display()));
            self.panels[index].path_text = self.panels[index].location();
        }
    }

    /// Opens an archive file on disk.
    pub fn open_archive(&mut self, ctx: &Context, index: usize, path: PathBuf, kind: &str) {
        let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            return;
        };
        let dir = path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| "/".into());
        self.list_into_panel(
            ctx,
            index,
            path,
            name,
            kind,
            None,
            None,
            String::new(),
            Some(dir),
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn list_into_panel(
        &mut self,
        ctx: &Context,
        index: usize,
        file: PathBuf,
        name: String,
        kind: &str,
        password: Option<String>,
        temp: Option<Rc<TempDir>>,
        outer_sub: String,
        dir: Option<PathBuf>,
    ) {
        let (f, k) = (file.clone(), kind.to_string());
        self.quiet_job(
            ctx,
            tr("Opening..."),
            password,
            move |w| ops::list(w, &f, &k),
            move |app, _ctx, result| {
                let out = match result {
                    Ok(o) => o,
                    Err(e) => {
                        app.show_error(e);
                        return;
                    }
                };
                let listing: Listing = engine::parse_listing(&out.text);
                if let Some(d) = dir {
                    app.panels[index].set_dir(d, &app.settings);
                    settings::remember(
                        &mut app.settings.folder_history,
                        &app.panels[index].dir.to_string_lossy(),
                    );
                }
                let level = ArcLevel {
                    file,
                    name,
                    kind: listing.kind().to_string(),
                    listing: Rc::new(listing),
                    password: out.password,
                    temp,
                    outer_sub,
                };
                app.panels[index].push_archive(level, &app.settings);
            },
        );
    }

    /// Saves asking again for an archive whose password was just accepted.
    pub fn remember_password(&mut self, archive: &Path, password: Option<String>) {
        let Some(password) = password else { return };
        for p in &mut self.panels {
            for a in p.arcs.iter_mut().filter(|a| a.file == archive) {
                a.password = Some(password.clone());
            }
        }
    }

    /// Extracts one archive item to a new temporary folder.
    fn extract_temp(
        &mut self,
        ctx: &Context,
        index: usize,
        key: String,
        then: impl FnOnce(&mut App, &Context, PathBuf, PathBuf) + 'static,
    ) {
        let Some(level) = self.panels[index].arc() else {
            return;
        };
        let (archive, password) = (level.file.clone(), level.password.clone());
        let temp = match fsx::temp_dir() {
            Ok(t) => t,
            Err(e) => return self.show_error(e),
        };
        let name = key.rsplit('/').next().unwrap_or(&key).to_string();
        let extract = Extract {
            dest: temp.clone(),
            paths: ops::ExtractPaths::None,
            overwrite: OverwriteMode::Overwrite,
            items: vec![key],
            quarantine: self.settings.quarantine,
            ..Default::default()
        };
        let file = temp.join(&name);
        let opened = archive.clone();
        self.quiet_job(
            ctx,
            tr("Extracting"),
            password,
            move |w| extract.run(w, &archive).map(|()| Output::default()),
            move |app, ctx, result| {
                match result {
                    Ok(out) => app.remember_password(&opened, out.password),
                    Err(e) => {
                        let _ = std::fs::remove_dir_all(&temp);
                        return app.show_error(e);
                    }
                }
                if !file.exists() {
                    let _ = std::fs::remove_dir_all(&temp);
                    return app.show_error(format!("Cannot extract {name}"));
                }
                then(app, ctx, temp, file);
            },
        );
    }

    /// Opens the focused item as an archive; `kind` selects the parser.
    fn open_inside(&mut self, ctx: &Context, kind: &'static str) {
        let index = self.active;
        let Some(row) = self
            .panel()
            .focused()
            .filter(|r| !r.up && !r.is_dir)
            .cloned()
        else {
            return;
        };
        if !self.panel().in_archive() {
            return self.open_archive(ctx, index, PathBuf::from(row.key), kind);
        }
        let outer = self.panel().sub.clone();
        let password = self.panel().arc().and_then(|a| a.password.clone());
        self.extract_temp(ctx, index, row.key.clone(), move |app, ctx, temp, file| {
            let name = file.file_name().map(|n| n.to_string_lossy().into_owned());
            let name = name.unwrap_or(row.name);
            app.list_into_panel(
                ctx,
                index,
                file,
                name,
                kind,
                password,
                Some(Rc::new(TempDir(temp))),
                outer,
                None,
            );
        });
    }

    fn open_item(&mut self, ctx: &Context) {
        let index = self.active;
        let Some(row) = self.panel().focused().cloned() else {
            return;
        };
        if row.up {
            return self.panels[index].up(&self.settings);
        }
        let shift = ctx.input(|i| i.modifiers.shift);
        if row.is_dir {
            if self.panel().in_archive() {
                self.panels[index].set_sub(row.key, &self.settings);
            } else if shift || row.name.to_ascii_lowercase().ends_with(".app") {
                self.report(open_with("", Path::new(&row.key)));
            } else {
                self.go_to(ctx, index, PathBuf::from(row.key));
            }
        } else if !shift && is_archive_name(&row.name) {
            self.open_inside(ctx, "");
        } else {
            self.open_outside(ctx, String::new());
        }
    }

    /// Opens the focused file with an application. Files inside archives are
    /// extracted first and watched for changes.
    fn open_outside(&mut self, ctx: &Context, app_path: String) {
        let index = self.active;
        let Some(row) = self.panel().focused().filter(|r| !r.up).cloned() else {
            return;
        };
        if !self.panel().in_archive() {
            let r = open_with(&app_path, Path::new(&row.key));
            return self.report(r);
        }
        if row.is_dir {
            return;
        }
        let Some(level) = self.panel().arc() else {
            return;
        };
        let archive = level.file.clone();
        let updatable = self.panel().can_update();
        let (enclosing, temps) = (self.panel().enclosing(), self.panel().temps());
        let folder = row
            .key
            .rsplit_once('/')
            .map(|x| x.0.to_string())
            .unwrap_or_default();
        self.extract_temp(ctx, index, row.key, move |app, _ctx, temp, file| {
            let r = open_with(&app_path, &file);
            if r.is_ok() {
                // Read now: extracting may have asked for the password.
                let password = app.panels[index]
                    .arcs
                    .iter()
                    .find(|a| a.file == archive)
                    .and_then(|a| a.password.clone());
                app.watch_file(Watch {
                    modified: modified(&file),
                    file,
                    temp,
                    archive,
                    folder,
                    password,
                    updatable,
                    enclosing,
                    temps,
                });
            }
            app.report(r);
        });
    }

    /// Full paths of the selected items on disk.
    pub fn target_paths(&self) -> Vec<PathBuf> {
        if self.panel().in_archive() {
            return Vec::new();
        }
        self.panel()
            .targets()
            .iter()
            .map(|r| PathBuf::from(&r.key))
            .collect()
    }

    fn target_names(&self) -> Vec<String> {
        self.panel()
            .targets()
            .iter()
            .map(|r| r.key.clone())
            .collect()
    }

    /// Names of the selected items relative to the panel's folder.
    pub fn relative_targets(&self) -> Vec<String> {
        self.panel()
            .targets()
            .iter()
            .map(|r| r.name.clone())
            .collect()
    }

    pub fn default_archive_name(&self, index: usize) -> String {
        let p = &self.panels[index];
        let targets = p.targets();
        match targets.as_slice() {
            [one] => {
                let leaf = one.name.rsplit('/').next().unwrap_or(&one.name);
                match leaf.rsplit_once('.') {
                    Some((stem, _)) if !one.is_dir && !stem.is_empty() => stem.to_string(),
                    _ => leaf.to_string(),
                }
            }
            _ => p
                .dir
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Archive".into()),
        }
    }

    /// Archive files the Extract and Test commands act on.
    fn selected_archives(&self) -> Vec<PathBuf> {
        self.target_paths()
            .into_iter()
            .filter(|p| p.is_file())
            .collect()
    }

    fn extract_command(&mut self, ctx: &Context, command: Command) {
        if let Some(level) = self.panel().arc() {
            // Inside an archive the toolbar extracts the selection.
            let archive = level.file.clone();
            let password = level.password.clone();
            let items = if self.panel().selected.is_empty() {
                Vec::new()
            } else {
                self.target_names()
            };
            let prefix = self.panel().sub.clone();
            let dest = self.panel().disk_dir().to_path_buf();
            let name = folder_name_for(&level.name);
            let mut d = ExtractDialog::new(self, vec![archive], dest, name);
            d.items = if items.is_empty() && !prefix.is_empty() {
                vec![prefix.clone()]
            } else {
                items
            };
            d.prefix = prefix;
            if let Some(p) = password {
                d.password = p;
            }
            return self.dialog(d);
        }
        let archives = self.selected_archives();
        if archives.is_empty() {
            return self.show_error(tr("You must select one or more files"));
        }
        let dir = self.panel().dir.clone();
        match command {
            Command::ExtractHere | Command::ExtractTo => {
                let to = command == Command::ExtractTo;
                self.extract_now(ctx, archives, dir, to);
            }
            _ => {
                let name = if archives.len() == 1 {
                    folder_name_for(
                        &archives[0]
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy(),
                    )
                } else {
                    String::new()
                };
                let d = ExtractDialog::new(self, archives, dir, name);
                self.dialog(d);
            }
        }
    }

    /// "Extract Here" and "Extract to folder": no dialog.
    pub fn extract_now(
        &mut self,
        ctx: &Context,
        archives: Vec<PathBuf>,
        dir: PathBuf,
        own_folder: bool,
    ) {
        let base = Extract {
            eliminate_dup: own_folder && self.settings.eliminate_dup,
            quarantine: self.settings.quarantine,
            memory_limit_gb: self
                .settings
                .memory_limit_enabled
                .then_some(self.settings.memory_limit_gb),
            ..Default::default()
        };
        self.run_job(
            ctx,
            tr("Extracting"),
            None,
            move |w| {
                for a in &archives {
                    let name = a.file_name().unwrap_or_default().to_string_lossy();
                    let dest = if own_folder {
                        dir.join(folder_name_for(&name))
                    } else {
                        dir.clone()
                    };
                    Extract {
                        dest,
                        ..base.clone()
                    }
                    .run(w, a)?;
                    // Each archive may have its own password.
                    w.password = None;
                }
                Ok(Output::default())
            },
            |app, _, result| {
                app.report(result.map(drop));
                app.reload_panels();
            },
        );
    }

    fn test_command(&mut self, ctx: &Context) {
        let (archives, items, password) = match self.panel().arc() {
            Some(level) => (
                vec![level.file.clone()],
                if self.panel().selected.is_empty() {
                    Vec::new()
                } else {
                    self.target_names()
                },
                level.password.clone(),
            ),
            None => (self.selected_archives(), Vec::new(), None),
        };
        if archives.is_empty() {
            return self.show_error(tr("You must select one or more files"));
        }
        self.run_job(
            ctx,
            tr("Testing"),
            password,
            move |w| ops::test(w, &archives, &items),
            |app, _, result| match result {
                Ok(o) => app.dialog(MessageDialog::new(tr("Testing"), tr(&o.text))),
                Err(e) => app.show_error(e),
            },
        );
    }

    pub fn hash(&mut self, ctx: &Context, method: &'static str) {
        let names = if self.panel().in_archive() {
            self.target_names()
        } else {
            self.relative_targets()
        };
        if names.is_empty() {
            return;
        }
        let archive = self.panel().arc().map(|a| a.file.clone());
        let password = self.panel().arc().and_then(|a| a.password.clone());
        let cwd = self.panel().dir.clone();
        self.run_job(
            ctx,
            tr("Checksum calculating..."),
            password,
            move |w| ops::checksum(w, method, archive.as_deref(), &cwd, &names),
            |app, _, result| match result {
                Ok(o) => app.dialog(MessageDialog::mono(tr("Checksum information"), o.text)),
                Err(e) => app.show_error(e),
            },
        );
    }

    fn delete_command(&mut self, permanent: bool) {
        let index = self.active;
        let targets: Vec<Row> = self.panel().targets().into_iter().cloned().collect();
        let Some(first) = targets.first() else { return };
        let (title, question) = if targets.len() > 1 {
            (
                "Confirm Multiple File Delete",
                tr("Are you sure you want to delete these {0} items?")
                    .replace("{0}", &targets.len().to_string()),
            )
        } else if first.is_dir {
            (
                "Confirm Folder Delete",
                tr("Are you sure you want to delete the folder '{0}' and all its contents?")
                    .replace("{0}", &first.name),
            )
        } else {
            (
                "Confirm File Delete",
                tr("Are you sure you want to delete '{0}'?").replace("{0}", &first.name),
            )
        };
        let in_archive = self
            .panel()
            .arc()
            .map(|a| (a.file.clone(), a.password.clone()));
        if in_archive.is_some() && !self.panel().can_update() {
            return self.show_error(tr("Update operations are not supported for this archive."));
        }
        let question = match (&in_archive, permanent) {
            (None, false) => format!("{question}\n{}", tr("Items will be moved to the Trash.")),
            _ => format!("{question}\n{}", tr("This cannot be undone.")),
        };
        let keys: Vec<String> = targets.into_iter().map(|r| r.key).collect();
        let (enclosing, temps) = (self.panel().enclosing(), self.panel().temps());
        self.dialog(MessageDialog::confirm(
            tr(title),
            question,
            move |app, ctx| match in_archive {
                Some((archive, password)) => app.run_job(
                    ctx,
                    tr("Deleting..."),
                    password,
                    move |w| {
                        ops::delete_in_archive(w, &archive, &keys)?;
                        ops::store_in_enclosing(w, &enclosing)?;
                        Ok(Output::default())
                    },
                    move |app, ctx, result| {
                        drop(temps);
                        app.report(result.map(drop));
                        app.refresh_archive(ctx, index);
                    },
                ),
                None => app.run_job(
                    ctx,
                    tr("Deleting..."),
                    None,
                    move |w| {
                        let paths: Vec<PathBuf> = keys.iter().map(PathBuf::from).collect();
                        ops::delete_files(w, &paths, !permanent).map(|()| Output::default())
                    },
                    |app, _, result| {
                        app.report(result.map(drop));
                        app.reload_panels();
                    },
                ),
            },
        ));
    }

    fn rename_command(&mut self) {
        let index = self.active;
        let Some(row) = self.panel().focused().filter(|r| !r.up).cloned() else {
            return;
        };
        let old = row.name.rsplit('/').next().unwrap_or(&row.name).to_string();
        let archive = self
            .panel()
            .arc()
            .map(|a| (a.file.clone(), a.password.clone()));
        if self.panel().in_archive() && !self.panel().can_update() {
            return self.show_error(tr("Update operations are not supported for this archive."));
        }
        let title = tr("Rename");
        let (enclosing, temps) = (self.panel().enclosing(), self.panel().temps());
        self.dialog(InputDialog::new(
            title,
            tr("Name:"),
            old.clone(),
            move |app, ctx, new| {
                if new == old || new.is_empty() {
                    return;
                }
                if new.contains('/') || new == "." || new == ".." {
                    return app.show_error(tr("Error Renaming File or Folder"));
                }
                match archive {
                    Some((file, password)) => {
                        let to = match row.key.rsplit_once('/') {
                            Some((folder, _)) => format!("{folder}/{new}"),
                            None => new,
                        };
                        let pair = (row.key, to);
                        app.run_job(
                            ctx,
                            tr("Renaming..."),
                            password,
                            move |w| {
                                ops::rename_in_archive(w, &file, &[pair])?;
                                ops::store_in_enclosing(w, &enclosing)?;
                                Ok(Output::default())
                            },
                            move |app, ctx, result| {
                                drop(temps);
                                app.report(result.map(drop));
                                app.refresh_archive(ctx, index);
                            },
                        );
                    }
                    None => {
                        let from = PathBuf::from(&row.key);
                        let to = from.with_file_name(&new);
                        // A change of letter case alone names the same file.
                        if to.exists() && new.to_lowercase() != old.to_lowercase() {
                            return app
                                .show_error(tr("File {0} is already exist").replace("{0}", &new));
                        }
                        let r = std::fs::rename(&from, &to);
                        app.report(r.map_err(anyhow::Error::from));
                        app.reload_panels();
                        app.panels[index].focus_key(&to.to_string_lossy());
                    }
                }
            },
        ));
    }

    fn create_command(&mut self, is_dir: bool) {
        let index = self.active;
        let archive = self
            .panel()
            .arc()
            .map(|a| (a.file.clone(), a.password.clone()));
        if self.panel().in_archive() && !self.panel().can_update() {
            return self.show_error(tr("Update operations are not supported for this archive."));
        }
        let (title, label, default) = if is_dir {
            ("Create Folder", "Folder name:", "New Folder")
        } else {
            ("Create File", "File Name:", "New File")
        };
        let (enclosing, temps) = (self.panel().enclosing(), self.panel().temps());
        self.dialog(InputDialog::new(
            tr(title),
            tr(label),
            tr(default),
            move |app, ctx, name| {
                if name.is_empty() || name == "." || name == ".." {
                    return;
                }
                match archive {
                    Some((file, password)) => {
                        if name.contains('/') {
                            return app.show_error(tr("Error Creating Folder"));
                        }
                        let folder = app.panels[index].sub.clone();
                        app.run_job(
                            ctx,
                            tr(title),
                            password,
                            move |w| {
                                ops::create_in_archive(w, &file, &folder, &name, is_dir)?;
                                ops::store_in_enclosing(w, &enclosing)?;
                                Ok(Output::default())
                            },
                            move |app, ctx, result| {
                                drop(temps);
                                app.report(result.map(drop));
                                app.refresh_archive(ctx, index);
                            },
                        );
                    }
                    None => {
                        let path = app.panels[index].dir.join(&name);
                        let r = if is_dir {
                            std::fs::create_dir_all(&path)
                        } else {
                            std::fs::File::create_new(&path).map(drop)
                        };
                        app.report(r.map_err(anyhow::Error::from));
                        app.reload_panels();
                        app.panels[index].focus_key(&path.to_string_lossy());
                    }
                }
            },
        ));
    }

    /// Copy To / Move To: asks for the destination first.
    fn copy_command(&mut self, moving: bool) {
        if self.panel().targets().is_empty() {
            return;
        }
        if moving && self.panel().in_archive() && !self.panel().can_update() {
            return self.show_error(tr("Operation is not supported."));
        }
        let other = &self.panels[self.other_index()];
        let default = other.location();
        let title = tr(if moving { "Move" } else { "Copy" });
        let label = tr(if moving { "Move to:" } else { "Copy to:" });
        let info: Vec<String> = self
            .panel()
            .targets()
            .iter()
            .take(8)
            .map(|r| r.name.clone())
            .collect();
        let mut d = InputDialog::new(title, label, default, move |app, ctx, dest| {
            app.transfer(ctx, dest, moving);
        });
        d.info = info.join("\n");
        d.history = self.settings.copy_history.clone();
        d.browse_folder = true;
        self.dialog(d);
    }

    /// Copies or moves the active panel's selection to `dest`, which is a
    /// folder on disk or inside the archive open in the other panel.
    fn transfer(&mut self, ctx: &Context, dest: String, moving: bool) {
        let index = self.active;
        let other = self.other_index();
        let into_archive = other != index
            && self.panels[other].in_archive()
            && dest == self.panels[other].location();
        settings::remember(&mut self.settings.copy_history, &dest);
        let dest_path = super::view::expand_home(&dest);
        let targets: Vec<Row> = self.panel().targets().into_iter().cloned().collect();

        if into_archive {
            if !self.panels[other].can_update() {
                return self
                    .show_error(tr("Update operations are not supported for this archive."));
            }
            if self.panel().in_archive() {
                return self.show_error(tr("Operation is not supported."));
            }
            let sources: Vec<PathBuf> = targets.iter().map(|r| PathBuf::from(&r.key)).collect();
            return self.add_files_to_panel(other, sources, moving);
        }

        let dest_path = if dest_path.is_absolute() {
            dest_path
        } else {
            self.panel().dir.join(dest_path)
        };
        if let Some(level) = self.panel().arc() {
            let (archive, password) = (level.file.clone(), level.password.clone());
            let extract = Extract {
                dest: dest_path,
                items: targets.iter().map(|r| r.key.clone()).collect(),
                prefix: self.panel().sub.clone(),
                quarantine: self.settings.quarantine,
                ..Default::default()
            };
            let items = extract.items.clone();
            let (enclosing, temps) = (self.panel().enclosing(), self.panel().temps());
            return self.run_job(
                ctx,
                tr(if moving { "Moving..." } else { "Copying..." }),
                password,
                move |w| {
                    extract.run(w, &archive)?;
                    // Delete from the archive only after a clean extraction.
                    if moving && w.lock().errors.is_empty() {
                        ops::delete_in_archive(w, &archive, &items)?;
                        ops::store_in_enclosing(w, &enclosing)?;
                    }
                    Ok(Output::default())
                },
                move |app, ctx, result| {
                    drop(temps);
                    app.report(result.map(drop));
                    app.reload_panels();
                    if moving {
                        app.refresh_archive(ctx, index);
                    }
                },
            );
        }

        // A single item may be given a new name.
        let single = targets.len() == 1 && !dest.ends_with('/') && !dest_path.is_dir();
        let pairs: Vec<(PathBuf, PathBuf)> = targets
            .iter()
            .map(|r| {
                let from = PathBuf::from(&r.key);
                let to = if single {
                    dest_path.clone()
                } else {
                    dest_path.join(from.file_name().unwrap_or_default())
                };
                (from, to)
            })
            .collect();
        self.run_job(
            ctx,
            tr(if moving { "Moving..." } else { "Copying..." }),
            None,
            move |w| {
                Transfer {
                    worker: w,
                    mode: OverwriteMode::Ask,
                    moving,
                }
                .run(&pairs)
                .map(|()| Output::default())
            },
            |app, _, result| {
                app.report(result.map(drop));
                app.reload_panels();
            },
        );
    }

    /// Adds files on disk to the folder shown by an archive panel.
    pub fn add_files_to_panel(&mut self, index: usize, sources: Vec<PathBuf>, moving: bool) {
        let Some(level) = self.panels[index].arc() else {
            return;
        };
        if !self.panels[index].can_update() {
            return self.show_error(tr("Update operations are not supported for this archive."));
        }
        let (archive, password) = (level.file.clone(), level.password.clone());
        let folder = self.panels[index].sub.clone();
        let enclosing = self.panels[index].enclosing();
        let temps = self.panels[index].temps();
        let question = tr("Are you sure you want to copy files to archive");
        let saved = archive.clone();
        self.dialog(MessageDialog::confirm(
            tr("Confirm File Copy"),
            format!("{question} ({})?", sources.len()),
            move |app, ctx| {
                app.run_job(
                    ctx,
                    tr("Adding"),
                    password,
                    move |w| {
                        ops::add_to_archive(w, &archive, &folder, &sources)?;
                        let password = w.password.clone();
                        ops::store_in_enclosing(w, &enclosing)?;
                        w.password = password;
                        if moving && w.lock().errors.is_empty() {
                            ops::delete_files(w, &sources, true)?;
                        }
                        Ok(Output::default())
                    },
                    move |app, ctx, result| {
                        drop(temps);
                        match result {
                            Ok(out) => app.remember_password(&saved, out.password),
                            Err(e) => app.show_error(e),
                        }
                        app.refresh_archive(ctx, index);
                    },
                );
            },
        ));
    }

    fn select_where(&mut self, on: bool, matches: impl Fn(&Row) -> bool) {
        let p = &mut self.panels[self.active];
        for (i, row) in p.rows.iter().enumerate() {
            if !row.up && matches(row) {
                if on {
                    p.selected.insert(i);
                } else {
                    p.selected.remove(&i);
                }
            }
        }
    }

    fn select_by_type(&mut self, on: bool) {
        let Some(f) = self.panel().focused().cloned() else {
            return;
        };
        self.select_where(on, |r| {
            r.is_dir == f.is_dir && r.extension() == f.extension()
        });
    }

    fn compress_now(&mut self, ctx: &Context, format: &str, email: bool) {
        let names = self.relative_targets();
        if names.is_empty() || self.panel().in_archive() {
            return;
        }
        let dir = self.panel().dir.clone();
        let base = self.default_archive_name(self.active);
        let mut archive = dir.join(format!("{base}.{format}"));
        if archive.exists() {
            archive = fsx::free_name(&archive);
        }
        let options = anyzip::compress::Options::new(format);
        self.start_compress(ctx, options, archive, dir, names, email);
    }

    pub fn run_command(&mut self, ctx: &Context, command: Command) {
        use Command as C;
        let index = self.active;
        match command {
            C::Open => self.open_item(ctx),
            C::OpenInside => self.open_inside(ctx, ""),
            C::OpenInsideStar => self.open_inside(ctx, "*"),
            C::OpenInsideHash => self.open_inside(ctx, "#"),
            C::OpenOutside => self.open_outside(ctx, String::new()),
            C::View => {
                let viewer = if self.settings.viewer.is_empty() {
                    "TextEdit".into()
                } else {
                    self.settings.viewer.clone()
                };
                self.open_outside(ctx, viewer);
            }
            C::Edit => {
                let editor = if self.settings.editor.is_empty() {
                    "TextEdit".into()
                } else {
                    self.settings.editor.clone()
                };
                self.open_outside(ctx, editor);
            }
            C::Rename => self.rename_command(),
            C::CopyTo => self.copy_command(false),
            C::MoveTo => self.copy_command(true),
            C::Delete => self.delete_command(false),
            C::DeletePermanently => self.delete_command(true),
            C::Split => match self.selected_archives().as_slice() {
                [file] => {
                    let d = dialogs::SplitDialog::new(self, file.clone());
                    self.dialog(d);
                }
                _ => self.show_error(tr("You must select one file")),
            },
            C::Combine => match self.selected_archives().as_slice() {
                [file] => dialogs::combine(self, file.clone()),
                _ => self.show_error(tr("Select only first part of split file")),
            },
            C::Properties => dialogs::properties(self),
            C::Comment => dialogs::comment(self),
            C::Hash(m) => self.hash(ctx, m),
            C::HashFile => {
                let names = self.relative_targets();
                if names.is_empty() || self.panel().in_archive() {
                    return;
                }
                let dir = self.panel().dir.clone();
                let output = dir.join(format!("{}.sha256", self.default_archive_name(index)));
                if output.exists() {
                    return self.show_error(
                        tr("File {0} is already exist").replace("{0}", &output.to_string_lossy()),
                    );
                }
                self.run_job(
                    ctx,
                    tr("Checksum calculating..."),
                    None,
                    move |w| {
                        ops::write_hash_file(w, "SHA256", &dir, &names, &output)
                            .map(|()| Output::default())
                    },
                    |app, _, result| {
                        app.report(result.map(drop));
                        app.reload_panels();
                    },
                );
            }
            C::HashTest => {
                let Some(file) = self.selected_archives().into_iter().next() else {
                    return;
                };
                self.run_job(
                    ctx,
                    tr("Testing"),
                    None,
                    move |w| ops::test_hash_file(w, &file),
                    |app, _, result| match result {
                        Ok(o) => app.dialog(MessageDialog::new(tr("Testing"), tr(&o.text))),
                        Err(e) => app.show_error(e),
                    },
                );
            }
            C::Diff => dialogs::diff(self),
            C::CreateFolder => self.create_command(true),
            C::CreateFile => self.create_command(false),
            C::Link => {
                if !self.panel().in_archive() {
                    let d = dialogs::LinkDialog::new(self);
                    self.dialog(d);
                }
            }
            C::Attributes => dialogs::attributes(self),
            C::Exit => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            C::SelectAll => self.select_where(true, |_| true),
            C::DeselectAll => self.panels[index].selected.clear(),
            C::Invert => {
                let p = &mut self.panels[index];
                for (i, r) in p.rows.iter().enumerate() {
                    if !r.up && !p.selected.remove(&i) {
                        p.selected.insert(i);
                    }
                }
            }
            C::SelectMask | C::DeselectMask => {
                let on = command == C::SelectMask;
                let title = tr(if on { "Select" } else { "Deselect" });
                self.dialog(InputDialog::new(
                    title,
                    tr("Mask:"),
                    "*".into(),
                    move |app, _, mask| {
                        app.select_where(on, |r| mask_matches(&mask, &r.name));
                    },
                ));
            }
            C::SelectType => self.select_by_type(true),
            C::DeselectType => self.select_by_type(false),
            C::SetView(v) => {
                self.settings.view = v;
                self.save_settings();
            }
            C::Sort(key) => self.panels[index].resort(key, &self.settings),
            C::Flat => {
                self.settings.flat = !self.settings.flat;
                self.reload_panels();
                self.save_settings();
            }
            C::TwoPanels => {
                self.settings.two_panels = !self.settings.two_panels;
                if !self.settings.two_panels {
                    self.panels.swap(0, self.active);
                    self.active = 0;
                }
                self.save_settings();
            }
            C::Time(t) => {
                self.settings.time_precision = t;
                self.save_settings();
            }
            C::Utc => {
                self.settings.utc = !self.settings.utc;
                self.save_settings();
            }
            C::ArchiveToolbar => {
                self.settings.archive_toolbar ^= true;
                self.save_settings();
            }
            C::StandardToolbar => {
                self.settings.standard_toolbar ^= true;
                self.save_settings();
            }
            C::LargeButtons => {
                self.settings.large_buttons ^= true;
                self.save_settings();
            }
            C::ButtonText => {
                self.settings.button_text ^= true;
                self.save_settings();
            }
            C::ShowHidden => {
                self.settings.show_hidden ^= true;
                self.reload_panels();
                self.save_settings();
            }
            C::Root => self.go_to(ctx, index, PathBuf::from("/")),
            C::Up => self.panels[index].up(&self.settings),
            C::History => dialogs::history(self),
            C::Refresh => {
                if self.panel().in_archive() {
                    self.refresh_archive(ctx, index);
                } else {
                    self.reload_panels();
                }
            }
            C::AutoRefresh => {
                self.settings.auto_refresh ^= true;
                self.save_settings();
            }
            C::AddFavorite(n) => {
                let dir = self.panel().dir.to_string_lossy().into_owned();
                if let Some(slot) = self.settings.favorites.get_mut(n) {
                    *slot = dir;
                }
                self.save_settings();
            }
            C::OpenFavorite(n) => {
                if let Some(path) = self.settings.favorites.get(n).filter(|p| !p.is_empty()) {
                    let path = PathBuf::from(path);
                    self.go_to(ctx, index, path);
                }
            }
            C::Options => {
                let d = OptionsDialog::new(self);
                self.dialog(d);
            }
            C::Benchmark => self.dialog(BenchDialog::new()),
            C::TempFiles => {
                let d = dialogs::TempFilesDialog::new();
                self.dialog(d);
            }
            C::Help => self.dialog(dialogs::help()),
            C::About => self.dialog(dialogs::AboutDialog::default()),
            C::Add => {
                // Inside an archive, Add picks files to put into it.
                if self.panel().in_archive() {
                    if let Some(files) = rfd::FileDialog::new().pick_files() {
                        self.add_files_to_panel(index, files, false);
                    }
                    return;
                }
                let names = self.relative_targets();
                if names.is_empty() {
                    return self.show_error(tr("You must select one or more files"));
                }
                let dir = self.panel().dir.clone();
                let base = self.default_archive_name(index);
                let d = AddDialog::new(self, dir, names, base, false);
                self.dialog(d);
            }
            C::CompressEmail => {
                let names = self.relative_targets();
                if names.is_empty() || self.panel().in_archive() {
                    return;
                }
                let dir = self.panel().dir.clone();
                let base = self.default_archive_name(index);
                let d = AddDialog::new(self, dir, names, base, true);
                self.dialog(d);
            }
            C::Compress(format, email) => self.compress_now(ctx, format, email),
            C::Extract | C::ExtractHere | C::ExtractTo => self.extract_command(ctx, command),
            C::Test => self.test_command(ctx),
            C::DropOnOtherPanel(moving) => {
                let other = self.other_index();
                if other != index && !self.panel().targets().is_empty() {
                    let dest = self.panels[other].location();
                    self.transfer(ctx, dest, moving);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks() {
        assert!(mask_matches("*.TXT", "a.txt"));
        assert!(mask_matches("a?c*", "abcdef"));
        assert!(!mask_matches("*.txt", "a.txt.bak"));
    }

    #[test]
    fn extract_folder_names() {
        assert_eq!(folder_name_for("a.tar.gz"), "a");
        assert_eq!(folder_name_for("b.7z"), "b");
        assert_eq!(folder_name_for("noext"), "noext~");
    }
}
