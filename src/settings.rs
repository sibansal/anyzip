//! Preferences, stored as JSON in Application Support.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::fsx::Quarantine;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum ViewMode {
    LargeIcons,
    SmallIcons,
    List,
    #[default]
    Details,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum TimePrecision {
    Day,
    #[default]
    Minute,
    Second,
    Full,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum WorkFolder {
    #[default]
    SystemTemp,
    Current,
    Specified,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    // Settings page
    pub show_dots: bool,
    pub real_icons: bool,
    pub full_row_select: bool,
    pub grid_lines: bool,
    pub single_click: bool,
    pub alternative_selection: bool,
    pub show_system_menu: bool,
    pub show_hidden: bool,
    pub memory_limit_enabled: bool,
    pub memory_limit_gb: u32,
    // Finder integration page
    pub menu_items: Vec<String>,
    pub eliminate_dup: bool,
    pub quarantine: Quarantine,
    // Folders page
    pub work_folder: WorkFolder,
    pub work_path: String,
    pub work_removable_only: bool,
    // Editor page
    pub viewer: String,
    pub editor: String,
    pub diff: String,
    // Language page
    pub language_file: String,
    // View state
    pub view: ViewMode,
    pub flat: bool,
    pub two_panels: bool,
    pub auto_refresh: bool,
    pub archive_toolbar: bool,
    pub standard_toolbar: bool,
    pub large_buttons: bool,
    pub button_text: bool,
    pub time_precision: TimePrecision,
    pub utc: bool,
    pub hidden_columns: Vec<String>,
    pub panel_paths: [String; 2],
    // Histories
    pub favorites: Vec<String>,
    pub folder_history: Vec<String>,
    pub archive_history: Vec<String>,
    pub extract_history: Vec<String>,
    pub copy_history: Vec<String>,
    pub last_format: String,
    pub last_level: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            show_dots: false,
            real_icons: true,
            full_row_select: true,
            grid_lines: false,
            single_click: false,
            alternative_selection: false,
            show_system_menu: true,
            show_hidden: false,
            memory_limit_enabled: false,
            memory_limit_gb: 4,
            menu_items: Vec::new(),
            eliminate_dup: true,
            quarantine: Quarantine::All,
            work_folder: WorkFolder::SystemTemp,
            work_path: String::new(),
            work_removable_only: true,
            viewer: String::new(),
            editor: String::new(),
            diff: String::new(),
            language_file: String::new(),
            view: ViewMode::Details,
            flat: false,
            two_panels: false,
            auto_refresh: true,
            archive_toolbar: true,
            standard_toolbar: true,
            large_buttons: true,
            button_text: true,
            time_precision: TimePrecision::Minute,
            utc: false,
            hidden_columns: ["Accessed", "Created", "CRC", "Method", "Block", "Encrypted"]
                .map(String::from)
                .into(),
            panel_paths: Default::default(),
            favorites: vec![String::new(); 10],
            folder_history: Vec::new(),
            archive_history: Vec::new(),
            extract_history: Vec::new(),
            copy_history: Vec::new(),
            last_format: "7z".into(),
            last_level: 5,
        }
    }
}

pub fn data_dir() -> PathBuf {
    std::env::var_os("ANYZIP_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            dirs::data_dir()
                .unwrap_or_else(std::env::temp_dir)
                .join("AnyZip")
        })
}

fn file() -> PathBuf {
    data_dir().join("settings.json")
}

impl Settings {
    pub fn load() -> Settings {
        let mut s: Settings = std::fs::read(file())
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        s.favorites.resize(10, String::new());
        s
    }

    pub fn save(&self) -> anyhow::Result<()> {
        std::fs::create_dir_all(data_dir())?;
        let tmp = file().with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(tmp, file())?;
        Ok(())
    }
}

/// Puts `value` at the front of a most-recent list.
pub fn remember(list: &mut Vec<String>, value: &str) {
    if value.is_empty() {
        return;
    }
    list.retain(|v| v != value);
    list.insert(0, value.to_string());
    list.truncate(20);
}
