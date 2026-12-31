//! The native menu bar, laid out like 7-Zip File Manager's.

use std::sync::{Arc, Mutex};

use anyzip::i18n::tr;
use anyzip::ops::HASH_METHODS;
use anyzip::settings::{Settings, TimePrecision, ViewMode};
use muda::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};

use super::commands::Command;
use super::panel::SortKey;

pub struct MenuBar {
    _menu: Menu,
    commands: Vec<Command>,
    checks: Vec<(CheckMenuItem, Command)>,
    favorites: Vec<MenuItem>,
    clicked: Arc<Mutex<Vec<usize>>>,
}

#[derive(Default)]
struct Builder {
    commands: Vec<Command>,
    checks: Vec<(CheckMenuItem, Command)>,
}

impl Builder {
    fn id(&mut self, command: Command) -> String {
        self.commands.push(command);
        (self.commands.len() - 1).to_string()
    }

    fn item(&mut self, menu: &Submenu, label: &str, command: Command, key: &str) -> MenuItem {
        let item = MenuItem::with_id(self.id(command), tr(label), true, key.parse().ok());
        let _ = menu.append(&item);
        item
    }

    fn check(&mut self, menu: &Submenu, label: &str, command: Command, key: &str) {
        let item =
            CheckMenuItem::with_id(self.id(command), tr(label), true, false, key.parse().ok());
        let _ = menu.append(&item);
        self.checks.push((item, command));
    }
}

fn line(menu: &Submenu) {
    let _ = menu.append(&PredefinedMenuItem::separator());
}

fn sub(parent: &Submenu, label: &str) -> Submenu {
    let s = Submenu::new(tr(label), true);
    let _ = parent.append(&s);
    s
}

fn top(menu: &Menu, label: &str) -> Submenu {
    let s = Submenu::new(tr(label), true);
    let _ = menu.append(&s);
    s
}

impl MenuBar {
    pub fn install(ctx: &egui::Context, settings: &Settings) -> MenuBar {
        use Command as C;
        let menu = Menu::new();
        let mut b = Builder::default();

        let app = top(&menu, "AnyZip");
        b.item(&app, "About AnyZip...", C::About, "");
        line(&app);
        b.item(&app, "Options...", C::Options, "CmdOrCtrl+Comma");
        line(&app);
        let _ = app.append(&PredefinedMenuItem::hide(None));
        let _ = app.append(&PredefinedMenuItem::hide_others(None));
        let _ = app.append(&PredefinedMenuItem::show_all(None));
        line(&app);
        b.item(&app, "Quit AnyZip", C::Exit, "CmdOrCtrl+Q");

        let file = top(&menu, "File");
        b.item(&file, "Open", C::Open, "");
        b.item(&file, "Open Inside", C::OpenInside, "CmdOrCtrl+PageDown");
        b.item(&file, "Open Inside *", C::OpenInsideStar, "");
        b.item(&file, "Open Inside #", C::OpenInsideHash, "");
        b.item(&file, "Open Outside", C::OpenOutside, "Shift+Enter");
        b.item(&file, "View", C::View, "F3");
        b.item(&file, "Edit", C::Edit, "F4");
        line(&file);
        b.item(&file, "Rename", C::Rename, "F2");
        b.item(&file, "Copy To...", C::CopyTo, "F5");
        b.item(&file, "Move To...", C::MoveTo, "F6");
        b.item(&file, "Delete", C::Delete, "");
        b.item(&file, "Delete Permanently", C::DeletePermanently, "");
        line(&file);
        b.item(&file, "Split file...", C::Split, "");
        b.item(&file, "Combine files...", C::Combine, "");
        line(&file);
        b.item(&file, "Properties", C::Properties, "Alt+Enter");
        b.item(&file, "Comment...", C::Comment, "CmdOrCtrl+Z");
        let crc = sub(&file, "CRC");
        for (label, method) in HASH_METHODS {
            b.item(&crc, label, C::Hash(method), "");
        }
        line(&crc);
        b.item(&crc, "SHA-256 -> file.sha256", C::HashFile, "");
        b.item(&crc, "Checksum : Test", C::HashTest, "");
        b.item(&file, "Diff", C::Diff, "");
        line(&file);
        b.item(&file, "Create Folder", C::CreateFolder, "F7");
        b.item(&file, "Create File", C::CreateFile, "CmdOrCtrl+N");
        line(&file);
        b.item(&file, "Link...", C::Link, "");
        b.item(&file, "Extended attributes", C::Attributes, "");
        line(&file);
        b.item(&file, "Add to archive...", C::Add, "");
        b.item(&file, "Extract files...", C::Extract, "");
        b.item(&file, "Test archive", C::Test, "");

        let edit = top(&menu, "Edit");
        b.item(&edit, "Select All", C::SelectAll, "");
        b.item(&edit, "Deselect All", C::DeselectAll, "");
        b.item(&edit, "Invert Selection", C::Invert, "");
        b.item(&edit, "Select...", C::SelectMask, "");
        b.item(&edit, "Deselect...", C::DeselectMask, "");
        line(&edit);
        b.item(&edit, "Select by Type", C::SelectType, "");
        b.item(&edit, "Deselect by Type", C::DeselectType, "");

        let view = top(&menu, "View");
        b.check(
            &view,
            "Large Icons",
            C::SetView(ViewMode::LargeIcons),
            "CmdOrCtrl+1",
        );
        b.check(
            &view,
            "Small Icons",
            C::SetView(ViewMode::SmallIcons),
            "CmdOrCtrl+2",
        );
        b.check(&view, "List", C::SetView(ViewMode::List), "CmdOrCtrl+3");
        b.check(
            &view,
            "Details",
            C::SetView(ViewMode::Details),
            "CmdOrCtrl+4",
        );
        line(&view);
        b.item(&view, "Name", C::Sort(SortKey::Name), "CmdOrCtrl+F3");
        b.item(&view, "Type", C::Sort(SortKey::Type), "CmdOrCtrl+F4");
        b.item(
            &view,
            "Date",
            C::Sort(SortKey::Column("Modified")),
            "CmdOrCtrl+F5",
        );
        b.item(
            &view,
            "Size",
            C::Sort(SortKey::Column("Size")),
            "CmdOrCtrl+F6",
        );
        b.item(
            &view,
            "Unsorted",
            C::Sort(SortKey::Unsorted),
            "CmdOrCtrl+F7",
        );
        line(&view);
        b.check(&view, "Flat View", C::Flat, "");
        b.check(&view, "2 Panels", C::TwoPanels, "F9");
        b.check(
            &view,
            "Show Hidden Files",
            C::ShowHidden,
            "CmdOrCtrl+Shift+Period",
        );
        let time = sub(&view, "Time");
        for (label, t) in [
            ("Days", TimePrecision::Day),
            ("Minutes", TimePrecision::Minute),
            ("Seconds", TimePrecision::Second),
            ("Full precision", TimePrecision::Full),
        ] {
            b.check(&time, label, C::Time(t), "");
        }
        line(&time);
        b.check(&time, "UTC", C::Utc, "");
        let toolbars = sub(&view, "Toolbars");
        b.check(&toolbars, "Archive Toolbar", C::ArchiveToolbar, "");
        b.check(&toolbars, "Standard Toolbar", C::StandardToolbar, "");
        line(&toolbars);
        b.check(&toolbars, "Large Buttons", C::LargeButtons, "");
        b.check(&toolbars, "Show Buttons Text", C::ButtonText, "");
        b.item(&view, "Open Root Folder", C::Root, "");
        b.item(&view, "Up One Level", C::Up, "CmdOrCtrl+ArrowUp");
        b.item(&view, "Folders History...", C::History, "Alt+F12");
        b.item(&view, "Refresh", C::Refresh, "CmdOrCtrl+R");
        b.check(&view, "Auto Refresh", C::AutoRefresh, "");

        let fav = top(&menu, "Favorites");
        let add = sub(&fav, "Add folder to Favorites as");
        for n in 0..10 {
            b.item(&add, &format!("Bookmark {n}"), C::AddFavorite(n), "");
        }
        line(&fav);
        let favorites = (0..10)
            .map(|n| b.item(&fav, &format!("Bookmark {n}"), C::OpenFavorite(n), ""))
            .collect();

        let tools = top(&menu, "Tools");
        b.item(&tools, "Options...", C::Options, "");
        line(&tools);
        b.item(&tools, "Benchmark", C::Benchmark, "");
        line(&tools);
        b.item(&tools, "Delete Temporary Files...", C::TempFiles, "");

        let window = top(&menu, "Window");
        let _ = window.append(&PredefinedMenuItem::minimize(None));
        let _ = window.append(&PredefinedMenuItem::fullscreen(None));

        let help = top(&menu, "Help");
        b.item(&help, "Contents...", C::Help, "F1");

        menu.init_for_nsapp();

        let clicked = Arc::new(Mutex::new(Vec::new()));
        let (queue, ctx) = (clicked.clone(), ctx.clone());
        MenuEvent::set_event_handler(Some(Arc::new(move |e: MenuEvent| {
            if let Ok(id) = e.id().0.parse() {
                queue.lock().unwrap_or_else(|e| e.into_inner()).push(id);
                ctx.request_repaint();
            }
        })));
        let mut bar = MenuBar {
            _menu: menu,
            commands: b.commands,
            checks: b.checks,
            favorites,
            clicked,
        };
        bar.sync(settings);
        bar
    }

    pub fn take(&self) -> Vec<Command> {
        std::mem::take(&mut *self.clicked.lock().unwrap_or_else(|e| e.into_inner()))
            .into_iter()
            .filter_map(|i| self.commands.get(i).copied())
            .collect()
    }

    /// Keeps check marks and favorite names in step with the settings.
    pub fn sync(&mut self, s: &Settings) {
        use Command as C;
        for (item, command) in &self.checks {
            let on = match command {
                C::SetView(v) => s.view == *v,
                C::Flat => s.flat,
                C::TwoPanels => s.two_panels,
                C::ShowHidden => s.show_hidden,
                C::Time(t) => s.time_precision == *t,
                C::Utc => s.utc,
                C::ArchiveToolbar => s.archive_toolbar,
                C::StandardToolbar => s.standard_toolbar,
                C::LargeButtons => s.large_buttons,
                C::ButtonText => s.button_text,
                C::AutoRefresh => s.auto_refresh,
                _ => false,
            };
            if item.is_checked() != on {
                item.set_checked(on);
            }
        }
        for (n, item) in self.favorites.iter().enumerate() {
            let path = s.favorites.get(n).map(String::as_str).unwrap_or("");
            let text = if path.is_empty() {
                format!("{} {n}", tr("Bookmark"))
            } else {
                format!("{n}: {path}")
            };
            if item.text() != text {
                item.set_text(text);
            }
            item.set_enabled(!path.is_empty());
        }
    }
}
