//! Tools > Options, with 7-Zip's tabs.

use std::collections::BTreeSet;

use anyzip::fsx::Quarantine;
use anyzip::i18n::{self, tr};
use anyzip::settings::{Settings, WorkFolder};
use egui::{Context, Ui};

use super::App;
use super::dialogs::{Dialog, combo, modal, path_field};
use crate::mac;

/// Finder Quick Actions: (title, action).
pub const MENU_ITEMS: &[(&str, &str)] = &[
    ("Open archive", "open"),
    ("Extract files...", "extract"),
    ("Extract Here", "extract-here"),
    ("Extract to folder", "extract-to"),
    ("Test archive", "test"),
    ("Add to archive...", "add"),
    ("Compress and email...", "email"),
    ("Compress to 7z", "compress-7z"),
    ("Compress to 7z and email", "compress-7z-email"),
    ("Compress to zip", "compress-zip"),
    ("Compress to zip and email", "compress-zip-email"),
    ("CRC-32", "hash-CRC32"),
    ("SHA-256", "hash-SHA256"),
    ("All checksums", "hash-*"),
    ("SHA-256 to file.sha256", "hash-file"),
    ("Checksum Test", "hash-test"),
];

const ASSOCIATIONS: &[&str] = &[
    "7z", "zip", "rar", "tar", "gz", "bz2", "xz", "zst", "tgz", "tbz2", "txz", "cab", "iso", "wim",
    "arj", "lzh", "cpio", "rpm", "deb", "xar", "dmg", "001",
];

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    System,
    Finder,
    Folders,
    Editor,
    Settings,
    Language,
}

pub struct OptionsDialog {
    draft: Settings,
    tab: Tab,
    menu: BTreeSet<String>,
    associate: BTreeSet<&'static str>,
    handlers: Vec<(&'static str, String)>,
}

fn handlers() -> Vec<(&'static str, String)> {
    ASSOCIATIONS
        .iter()
        .map(|e| (*e, mac::default_handler(e).unwrap_or_default()))
        .collect()
}

impl OptionsDialog {
    pub fn new(app: &App) -> Self {
        let installed = mac::installed_services();
        let menu = MENU_ITEMS
            .iter()
            .filter(|(title, _)| installed.iter().any(|i| i == title))
            .map(|(_, a)| a.to_string())
            .collect();
        OptionsDialog {
            draft: app.settings.clone(),
            tab: Tab::Settings,
            menu,
            associate: BTreeSet::new(),
            handlers: handlers(),
        }
    }

    fn system(&mut self, ui: &mut Ui) {
        ui.label(tr("Associate AnyZip with:"));
        ui.horizontal(|ui| {
            if ui.button(tr("Select All")).clicked() {
                self.associate.extend(ASSOCIATIONS);
            }
            if ui.button(tr("Deselect All")).clicked() {
                self.associate.clear();
            }
        });
        egui::ScrollArea::vertical()
            .max_height(300.0)
            .show(ui, |ui| {
                egui::Grid::new("assoc")
                    .num_columns(2)
                    .striped(true)
                    .show(ui, |ui| {
                        for (ext, handler) in &self.handlers {
                            let ours = handler.eq_ignore_ascii_case(mac::BUNDLE_ID);
                            let mut on = ours || self.associate.contains(ext);
                            if ui
                                .add_enabled(!ours, egui::Checkbox::new(&mut on, *ext))
                                .changed()
                            {
                                if on {
                                    self.associate.insert(ext);
                                } else {
                                    self.associate.remove(ext);
                                }
                            }
                            ui.weak(handler);
                            ui.end_row();
                        }
                    });
            });
        if mac::bundle_path().is_none() {
            ui.weak(tr("Associations need the packaged AnyZip.app."));
        }
        ui.weak(tr(
            "To stop using AnyZip for a type, choose another app in Finder > Get Info.",
        ));
    }

    fn finder(&mut self, ui: &mut Ui) {
        ui.label(tr("Finder Quick Actions (Services menu):"));
        ui.horizontal(|ui| {
            if ui.button(tr("Select All")).clicked() {
                self.menu = MENU_ITEMS.iter().map(|x| x.1.to_string()).collect();
            }
            if ui.button(tr("Deselect All")).clicked() {
                self.menu.clear();
            }
        });
        egui::ScrollArea::vertical()
            .max_height(240.0)
            .show(ui, |ui| {
                for (title, action) in MENU_ITEMS {
                    let mut on = self.menu.contains(*action);
                    if ui.checkbox(&mut on, tr(title)).changed() {
                        if on {
                            self.menu.insert(action.to_string());
                        } else {
                            self.menu.remove(*action);
                        }
                    }
                }
            });
        ui.separator();
        ui.checkbox(
            &mut self.draft.eliminate_dup,
            tr("Eliminate duplication of root folder"),
        );
        ui.horizontal(|ui| {
            ui.label(tr("Propagate quarantine mark:"));
            let choices = [
                (Quarantine::No, "No"),
                (Quarantine::All, "Yes"),
                (Quarantine::Office, "For Office files"),
            ];
            combo(ui, "quarantine", &mut self.draft.quarantine, &choices);
        });
    }

    fn folders(&mut self, ui: &mut Ui) {
        ui.label(tr("Working folder"));
        let w = &mut self.draft.work_folder;
        ui.radio_value(w, WorkFolder::SystemTemp, tr("System temp folder"));
        ui.radio_value(w, WorkFolder::Current, tr("Current"));
        ui.radio_value(w, WorkFolder::Specified, tr("Specified:"));
        ui.add_enabled_ui(*w == WorkFolder::Specified, |ui| {
            path_field(ui, "work", &mut self.draft.work_path, &[], true);
        });
        ui.checkbox(
            &mut self.draft.work_removable_only,
            tr("Use for removable drives only"),
        );
    }

    fn editor(&mut self, ui: &mut Ui) {
        for (label, value) in [
            ("View:", &mut self.draft.viewer),
            ("Editor:", &mut self.draft.editor),
            ("Diff:", &mut self.draft.diff),
        ] {
            ui.label(tr(label));
            path_field(ui, label, value, &[], false);
        }
        ui.weak(tr("Leave empty for TextEdit and FileMerge (opendiff)."));
    }

    fn settings_tab(&mut self, ui: &mut Ui) {
        let d = &mut self.draft;
        ui.checkbox(&mut d.show_dots, tr("Show \"..\" item"));
        ui.checkbox(&mut d.real_icons, tr("Show real file icons"));
        ui.checkbox(&mut d.full_row_select, tr("Full row select"));
        ui.checkbox(&mut d.grid_lines, tr("Show grid lines"));
        ui.checkbox(&mut d.single_click, tr("Single-click to open an item"));
        ui.checkbox(
            &mut d.alternative_selection,
            tr("Alternative selection mode"),
        );
        ui.checkbox(&mut d.show_system_menu, tr("Show system menu"));
        ui.separator();
        ui.label(tr(
            "Maximum amount of RAM memory usage allowed to unpack archives:",
        ));
        ui.horizontal(|ui| {
            ui.checkbox(&mut d.memory_limit_enabled, "");
            ui.add_enabled(
                d.memory_limit_enabled,
                egui::DragValue::new(&mut d.memory_limit_gb).range(1..=1024),
            );
            ui.label("GB");
        });
    }

    fn language(&mut self, ui: &mut Ui) {
        ui.label(tr("Language:"));
        let bundled = anyzip::engine::find_resource("Lang");
        let mut languages: Vec<std::path::PathBuf> = bundled
            .iter()
            .flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten())
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "txt"))
            .collect();
        languages.sort();
        let current = if self.draft.language_file.is_empty() {
            "English".to_string()
        } else {
            self.draft.language_file.clone()
        };
        egui::ComboBox::from_id_salt("lang")
            .width(360.0)
            .selected_text(current)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut self.draft.language_file, String::new(), "English");
                for p in &languages {
                    let name = p.file_stem().unwrap_or_default().to_string_lossy();
                    let value = p.to_string_lossy().into_owned();
                    ui.selectable_value(&mut self.draft.language_file, value, name);
                }
            });
        if ui.button(tr("Choose a 7-Zip language file...")).clicked() {
            let dialog = rfd::FileDialog::new().add_filter("7-Zip language", &["txt"]);
            if let Some(p) = dialog.pick_file() {
                self.draft.language_file = p.to_string_lossy().into_owned();
            }
        }
        ui.weak(tr(
            "Language files come from 7-Zip's Lang folder. en.ttt must be beside the chosen file.",
        ));
    }

    fn apply(&mut self, app: &mut App, ctx: &Context) {
        if let Err(e) = i18n::load(&self.draft.language_file) {
            app.show_error(e);
            self.draft.language_file.clear();
        }
        let language_changed = app.settings.language_file != self.draft.language_file;
        let installed = mac::installed_services();
        let wanted: Vec<(&str, &str)> = MENU_ITEMS
            .iter()
            .copied()
            .filter(|(_, a)| self.menu.contains(*a))
            .collect();
        let same = wanted.len() == installed.len()
            && wanted.iter().all(|(t, _)| installed.iter().any(|i| i == t));
        // Reinstall only on change, so Finder is not disturbed needlessly.
        if !same && let Err(e) = mac::install_services(&wanted) {
            app.show_error(e);
        }
        for ext in std::mem::take(&mut self.associate) {
            if let Err(e) = mac::set_default_handler(ext, mac::BUNDLE_ID) {
                app.show_error(e);
                break;
            }
        }
        self.handlers = handlers();
        app.settings = self.draft.clone();
        app.save_settings();
        app.reload_panels();
        if language_changed {
            app.rebuild_menu(ctx);
        }
    }
}

impl Dialog for OptionsDialog {
    fn show(&mut self, app: &mut App, ctx: &Context) -> bool {
        let mut ok = false;
        let mut apply = false;
        let keep = modal(ctx, &tr("Options"), 560.0, |ui| {
            ui.horizontal(|ui| {
                for (tab, label) in [
                    (Tab::System, "System"),
                    (Tab::Finder, "AnyZip"),
                    (Tab::Folders, "Folders"),
                    (Tab::Editor, "Editor"),
                    (Tab::Settings, "Settings"),
                    (Tab::Language, "Language"),
                ] {
                    ui.selectable_value(&mut self.tab, tab, tr(label));
                }
            });
            ui.separator();
            ui.allocate_ui(egui::vec2(560.0, 400.0), |ui| {
                ui.set_min_height(380.0);
                ui.vertical(|ui| match self.tab {
                    Tab::System => self.system(ui),
                    Tab::Finder => self.finder(ui),
                    Tab::Folders => self.folders(ui),
                    Tab::Editor => self.editor(ui),
                    Tab::Settings => self.settings_tab(ui),
                    Tab::Language => self.language(ui),
                });
            });
            ui.separator();
            ui.horizontal(|ui| {
                ok = ui.button(tr("OK")).clicked();
                let cancel = ui.button(tr("Cancel")).clicked();
                apply = ui.button(tr("Apply")).clicked();
                !cancel
            })
            .inner
        });
        if ok || apply {
            self.apply(app, ctx);
        }
        keep && !ok
    }
}
