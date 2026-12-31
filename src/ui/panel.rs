//! What one panel shows: a folder on disk or a folder inside an archive.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::os::macos::fs::MetadataExt as MacMetadata;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::SystemTime;

use anyzip::engine::Listing;
use anyzip::fsx;
use anyzip::ops::Enclosing;
use anyzip::settings::{Settings, TimePrecision};
use chrono::{DateTime, Local, NaiveDateTime, TimeZone, Utc};

/// One opened archive. Nested archives stack on top of each other.
pub struct ArcLevel {
    pub file: PathBuf,
    pub name: String,
    pub listing: Rc<Listing>,
    pub kind: String,
    pub password: Option<String>,
    /// Temporary folder holding `file`, for an archive inside an archive.
    pub temp: Option<Rc<TempDir>>,
    /// Folder of this archive's entry inside the enclosing archive.
    pub outer_sub: String,
}

/// Removed once nothing needs it: neither an open panel nor a pending edit.
pub struct TempDir(pub PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[derive(Clone, Debug)]
pub struct Row {
    pub name: String,
    /// Full path on disk, or path inside the archive.
    pub key: String,
    pub is_dir: bool,
    /// The ".." entry.
    pub up: bool,
    pub size: Option<u64>,
    pub packed: Option<u64>,
    /// Sortable `YYYY-MM-DD HH:MM:SS.fffffff` in local time.
    pub modified: String,
    pub props: Vec<(&'static str, String)>,
}

impl Row {
    pub fn prop(&self, key: &str) -> &str {
        self.props
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v.as_str())
            .unwrap_or("")
    }

    pub fn extension(&self) -> String {
        if self.is_dir {
            return String::new();
        }
        self.name
            .rsplit_once('.')
            .map(|x| x.1.to_lowercase())
            .unwrap_or_default()
    }
}

/// Columns after Name, in 7-Zip's order. The bool marks right alignment.
pub const COLUMNS: &[(&str, bool)] = &[
    ("Size", true),
    ("Packed Size", true),
    ("Modified", false),
    ("Created", false),
    ("Accessed", false),
    ("Attributes", false),
    ("Encrypted", false),
    ("Comment", false),
    ("CRC", false),
    ("Method", false),
    ("Block", true),
    ("Folders", true),
    ("Files", true),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SortKey {
    Name,
    Type,
    Unsorted,
    Column(&'static str),
}

pub struct Panel {
    pub dir: PathBuf,
    pub arcs: Vec<ArcLevel>,
    pub sub: String,
    pub rows: Vec<Row>,
    pub selected: BTreeSet<usize>,
    pub focus: Option<usize>,
    pub anchor: Option<usize>,
    pub sort: SortKey,
    pub ascending: bool,
    pub path_text: String,
    pub error: Option<String>,
    pub scroll_to_focus: bool,
    dir_stamp: Option<SystemTime>,
}

fn stamp(t: std::io::Result<SystemTime>) -> String {
    t.map(|t| {
        DateTime::<Local>::from(t)
            .format("%Y-%m-%d %H:%M:%S%.9f")
            .to_string()
    })
    .unwrap_or_default()
}

/// Formats a stored time with the chosen precision and time zone.
pub fn show_time(s: &str, settings: &Settings) -> String {
    let len = match settings.time_precision {
        TimePrecision::Day => 10,
        TimePrecision::Minute => 16,
        TimePrecision::Second => 19,
        TimePrecision::Full => 27,
    };
    let text = if settings.utc {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S%.f")
            .ok()
            .and_then(|n| Local.from_local_datetime(&n).earliest())
            .map(|d| {
                d.with_timezone(&Utc)
                    .format("%Y-%m-%d %H:%M:%S%.9f")
                    .to_string()
            })
    } else {
        None
    };
    let text = text.as_deref().unwrap_or(s);
    let mut out = text.get(..len.min(text.len())).unwrap_or(text).to_string();
    if settings.utc && !out.is_empty() {
        out.push('Z');
    }
    out
}

/// `1234567` -> `1 234 567`, as 7-Zip shows sizes.
pub fn group_digits(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push('\u{2009}');
        }
        out.push(c);
    }
    out
}

fn mode_string(mode: u32, is_dir: bool, is_link: bool) -> String {
    let mut s = String::from(if is_link {
        "l"
    } else if is_dir {
        "d"
    } else {
        "-"
    });
    for shift in [6, 3, 0] {
        let bits = mode >> shift;
        s.push(if bits & 4 != 0 { 'r' } else { '-' });
        s.push(if bits & 2 != 0 { 'w' } else { '-' });
        s.push(if bits & 1 != 0 { 'x' } else { '-' });
    }
    s
}

fn disk_row(path: &Path, name: String, comments: &BTreeMap<String, String>) -> Option<Row> {
    let link = path.symlink_metadata().ok()?;
    let meta = path.metadata().unwrap_or_else(|_| link.clone());
    let is_dir = meta.is_dir();
    let mut props = vec![
        ("Created", stamp(meta.created())),
        ("Accessed", stamp(meta.accessed())),
        (
            "Attributes",
            mode_string(meta.mode(), is_dir, link.is_symlink()),
        ),
    ];
    let leaf = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if let Some(c) = comments.get(&leaf) {
        props.push(("Comment", c.replace('\n', " ")));
    }
    Some(Row {
        key: path.to_string_lossy().into_owned(),
        name,
        is_dir,
        up: false,
        size: (!is_dir).then_some(meta.len()),
        packed: (!is_dir).then(|| meta.st_blocks() * 512),
        modified: stamp(meta.modified()),
        props,
    })
}

fn hidden(name: &std::ffi::OsStr) -> bool {
    name.to_string_lossy().starts_with('.')
}

fn read_dir(dir: &Path, flat: bool, settings: &Settings) -> std::io::Result<Vec<Row>> {
    let mut rows = Vec::new();
    let mut pending = vec![(dir.to_path_buf(), String::new())];
    while let Some((d, prefix)) = pending.pop() {
        let entries = match fs::read_dir(&d) {
            Ok(e) => e,
            Err(e) if prefix.is_empty() => return Err(e),
            Err(_) => continue,
        };
        let comments = fsx::read_comments(&d);
        for entry in entries.flatten() {
            if !settings.show_hidden && hidden(&entry.file_name()) {
                continue;
            }
            let name = format!("{prefix}{}", entry.file_name().to_string_lossy());
            let path = entry.path();
            let Some(row) = disk_row(&path, name, &comments) else {
                continue;
            };
            if flat && entry.file_type().is_ok_and(|t| t.is_dir()) {
                pending.push((path, format!("{}/", row.name)));
            }
            rows.push(row);
        }
        // Flat view of a whole disk would never finish.
        if rows.len() > 200_000 {
            break;
        }
    }
    Ok(rows)
}

/// Rows of the archive folder `sub`, with implied folders and folder totals.
fn archive_rows(listing: &Listing, sub: &str, flat: bool) -> Vec<Row> {
    #[derive(Default)]
    struct Node {
        row: Option<usize>,
        size: u64,
        packed: u64,
        files: u64,
        folders: u64,
        is_dir: bool,
    }
    let prefix = if sub.is_empty() {
        String::new()
    } else {
        format!("{sub}/")
    };
    let mut nodes: BTreeMap<String, Node> = BTreeMap::new();
    for (i, item) in listing.items.iter().enumerate() {
        let Some(rest) = item.path.strip_prefix(&prefix) else {
            continue;
        };
        if rest.is_empty() {
            continue;
        }
        if flat {
            let n = nodes.entry(rest.to_string()).or_default();
            n.row = Some(i);
            n.is_dir = item.is_dir;
            n.size = item.size;
            n.packed = item.packed.unwrap_or(0);
            continue;
        }
        let (first, deeper) = match rest.split_once('/') {
            Some((a, b)) => (a, Some(b)),
            None => (rest, None),
        };
        let n = nodes.entry(first.to_string()).or_default();
        match deeper {
            None => {
                n.row = Some(i);
                n.is_dir |= item.is_dir;
                if !item.is_dir {
                    n.size += item.size;
                    n.packed += item.packed.unwrap_or(0);
                }
            }
            Some(_) => {
                n.is_dir = true;
                n.size += item.size;
                n.packed += item.packed.unwrap_or(0);
                if item.is_dir {
                    n.folders += 1;
                } else {
                    n.files += 1;
                }
            }
        }
    }
    nodes
        .into_iter()
        .map(|(name, n)| {
            let item = n.row.map(|i| &listing.items[i]);
            let get = |k: &str| item.map(|i| i.prop(k).to_string()).unwrap_or_default();
            let mut props = Vec::new();
            for key in [
                "Created",
                "Accessed",
                "Attributes",
                "Encrypted",
                "Comment",
                "CRC",
                "Method",
                "Block",
            ] {
                let v = get(key);
                if !v.is_empty() {
                    props.push((key, v));
                }
            }
            if n.is_dir && !flat {
                props.push(("Folders", n.folders.to_string()));
                props.push(("Files", n.files.to_string()));
            }
            Row {
                key: format!("{prefix}{name}"),
                name,
                is_dir: n.is_dir,
                up: false,
                size: Some(n.size),
                packed: Some(n.packed),
                modified: item.map(|i| i.modified.clone()).unwrap_or_default(),
                props,
            }
        })
        .collect()
}

impl Panel {
    pub fn new(dir: PathBuf) -> Panel {
        Panel {
            dir,
            arcs: Vec::new(),
            sub: String::new(),
            rows: Vec::new(),
            selected: BTreeSet::new(),
            focus: None,
            anchor: None,
            sort: SortKey::Name,
            ascending: true,
            path_text: String::new(),
            error: None,
            scroll_to_focus: false,
            dir_stamp: None,
        }
    }

    pub fn arc(&self) -> Option<&ArcLevel> {
        self.arcs.last()
    }

    pub fn in_archive(&self) -> bool {
        !self.arcs.is_empty()
    }

    /// True when a change can be saved through every level of nesting.
    pub fn can_update(&self) -> bool {
        self.arcs.iter().all(|a| a.listing.can_update())
    }

    /// Where a change to the innermost archive must also be written.
    pub fn enclosing(&self) -> Vec<Enclosing> {
        self.arcs
            .windows(2)
            .rev()
            .map(|pair| Enclosing {
                archive: pair[0].file.clone(),
                folder: pair[1].outer_sub.clone(),
                password: pair[0].password.clone(),
                file: pair[1].file.clone(),
            })
            .collect()
    }

    /// Keeps the temporary archives alive while a change is being saved.
    pub fn temps(&self) -> Vec<Rc<TempDir>> {
        self.arcs.iter().filter_map(|a| a.temp.clone()).collect()
    }

    /// The path shown in the address bar.
    pub fn location(&self) -> String {
        match self.arcs.first() {
            None => {
                let mut s = self.dir.to_string_lossy().into_owned();
                if !s.ends_with('/') {
                    s.push('/');
                }
                s
            }
            Some(first) => {
                let mut s = format!("{}/", self.dir.join(&first.name).display());
                for level in &self.arcs[1..] {
                    if !level.outer_sub.is_empty() {
                        s.push_str(&level.outer_sub);
                        s.push('/');
                    }
                    s.push_str(&level.name);
                    s.push('/');
                }
                if !self.sub.is_empty() {
                    s.push_str(&self.sub);
                    s.push('/');
                }
                s
            }
        }
    }

    /// The nearest real folder, for defaults such as "Extract to".
    pub fn disk_dir(&self) -> &Path {
        &self.dir
    }

    pub fn reload(&mut self, settings: &Settings) {
        let focused = self
            .focus
            .and_then(|i| self.rows.get(i))
            .map(|r| r.key.clone());
        let selected: BTreeSet<String> = self
            .selected
            .iter()
            .filter_map(|i| self.rows.get(*i))
            .map(|r| r.key.clone())
            .collect();
        self.error = None;
        let mut rows = match self.arcs.last() {
            Some(a) => archive_rows(&a.listing, &self.sub, settings.flat),
            None => {
                // Fall back to the closest folder that still exists.
                while !self.dir.is_dir() && self.dir.pop() {}
                self.dir_stamp = self.dir.metadata().and_then(|m| m.modified()).ok();
                match read_dir(&self.dir, settings.flat, settings) {
                    Ok(r) => r,
                    Err(e) => {
                        self.error = Some(format!("Cannot read folder: {e}"));
                        Vec::new()
                    }
                }
            }
        };
        sort_rows(&mut rows, self.sort, self.ascending);
        if settings.show_dots && (self.in_archive() || self.dir.parent().is_some()) {
            rows.insert(
                0,
                Row {
                    name: "..".into(),
                    key: String::new(),
                    is_dir: true,
                    up: true,
                    size: None,
                    packed: None,
                    modified: String::new(),
                    props: Vec::new(),
                },
            );
        }
        self.rows = rows;
        self.selected = (0..self.rows.len())
            .filter(|i| selected.contains(&self.rows[*i].key))
            .collect();
        self.focus = focused
            .and_then(|k| self.rows.iter().position(|r| r.key == k))
            .or_else(|| (!self.rows.is_empty()).then_some(0));
        self.anchor = self.focus;
        self.path_text = self.location();
    }

    /// True when the folder on disk changed since it was read.
    pub fn is_stale(&self) -> bool {
        !self.in_archive() && self.dir.metadata().and_then(|m| m.modified()).ok() != self.dir_stamp
    }

    pub fn focus_key(&mut self, key: &str) {
        if let Some(i) = self.rows.iter().position(|r| r.key == key) {
            self.focus = Some(i);
            self.anchor = Some(i);
            self.selected = [i].into();
            self.scroll_to_focus = true;
        }
    }

    pub fn clear_selection(&mut self) {
        self.selected.clear();
        self.focus = None;
        self.anchor = None;
    }

    /// Goes to a folder on disk, leaving any open archive.
    pub fn set_dir(&mut self, dir: PathBuf, settings: &Settings) {
        self.arcs.clear();
        self.sub.clear();
        self.dir = dir;
        self.clear_selection();
        self.rows.clear();
        self.reload(settings);
        self.scroll_to_focus = true;
    }

    pub fn push_archive(&mut self, level: ArcLevel, settings: &Settings) {
        self.arcs.push(level);
        self.sub.clear();
        self.clear_selection();
        self.rows.clear();
        self.reload(settings);
        self.scroll_to_focus = true;
    }

    pub fn set_sub(&mut self, sub: String, settings: &Settings) {
        self.sub = sub;
        self.clear_selection();
        self.rows.clear();
        self.reload(settings);
        self.scroll_to_focus = true;
    }

    pub fn up(&mut self, settings: &Settings) {
        let child;
        if !self.arcs.is_empty() {
            if self.sub.is_empty() {
                let level = self.arcs.pop().expect("an open archive");
                child = if self.arcs.is_empty() {
                    self.dir.join(&level.name).to_string_lossy().into_owned()
                } else if level.outer_sub.is_empty() {
                    level.name.clone()
                } else {
                    format!("{}/{}", level.outer_sub, level.name)
                };
                self.sub = level.outer_sub.clone();
            } else {
                child = self.sub.clone();
                self.sub = self
                    .sub
                    .rsplit_once('/')
                    .map(|x| x.0.to_string())
                    .unwrap_or_default();
            }
        } else {
            child = self.dir.to_string_lossy().into_owned();
            if !self.dir.pop() {
                return;
            }
        }
        self.clear_selection();
        self.rows.clear();
        self.reload(settings);
        self.focus_key(&child);
    }

    /// The selected rows, or the focused one when nothing is selected.
    pub fn targets(&self) -> Vec<&Row> {
        let pick: Vec<&Row> = self
            .selected
            .iter()
            .filter_map(|i| self.rows.get(*i))
            .filter(|r| !r.up)
            .collect();
        if !pick.is_empty() {
            return pick;
        }
        self.focused().filter(|r| !r.up).into_iter().collect()
    }

    pub fn focused(&self) -> Option<&Row> {
        self.focus.and_then(|i| self.rows.get(i))
    }

    pub fn resort(&mut self, key: SortKey, settings: &Settings) {
        if self.sort == key {
            self.ascending = !self.ascending;
        } else {
            self.sort = key;
            // Sizes and dates start with the largest, as in 7-Zip.
            self.ascending = !matches!(key, SortKey::Column("Size" | "Packed Size" | "Modified"));
        }
        self.reload(settings);
    }
}

pub fn sort_rows(rows: &mut [Row], key: SortKey, ascending: bool) {
    if key == SortKey::Unsorted {
        return;
    }
    rows.sort_by_cached_key(|r| r.name.to_lowercase());
    if !ascending && key == SortKey::Name {
        rows.reverse();
    }
    rows.sort_by(|a, b| {
        let order = match key {
            SortKey::Name | SortKey::Unsorted => std::cmp::Ordering::Equal,
            SortKey::Type => a.extension().cmp(&b.extension()),
            SortKey::Column("Size") => a.size.cmp(&b.size),
            SortKey::Column("Packed Size") => a.packed.cmp(&b.packed),
            SortKey::Column("Modified") => a.modified.cmp(&b.modified),
            SortKey::Column(c @ ("Folders" | "Files" | "Block")) => a
                .prop(c)
                .parse::<u64>()
                .ok()
                .cmp(&b.prop(c).parse::<u64>().ok()),
            SortKey::Column(c) => a.prop(c).cmp(b.prop(c)),
        };
        let order = if ascending { order } else { order.reverse() };
        // Folders always come first.
        b.is_dir.cmp(&a.is_dir).then(order)
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyzip::engine::parse_listing;

    #[test]
    fn archive_folders_are_implied_and_totalled() {
        let l = parse_listing(
            "--\nType = zip\n\n----------\nPath = a/b/c.txt\nSize = 5\nPacked Size = 3\n\n\
             Path = a/d.txt\nSize = 2\nPacked Size = 2\n",
        );
        let root = archive_rows(&l, "", false);
        assert_eq!(root.len(), 1);
        assert!(root[0].is_dir);
        assert_eq!(root[0].size, Some(7));
        let a = archive_rows(&l, "a", false);
        assert_eq!(a.len(), 2);
        assert_eq!(a[0].key, "a/b");
        assert_eq!(archive_rows(&l, "", true).len(), 2);
    }

    #[test]
    fn rows_from_real_files_format_their_times() {
        let dir = fsx::temp_dir().unwrap();
        fs::write(dir.join("a"), "x").unwrap();
        let settings = Settings {
            time_precision: TimePrecision::Full,
            utc: true,
            ..Settings::default()
        };
        let rows = read_dir(&dir, false, &settings).unwrap();
        assert_eq!(rows.len(), 1);
        // Date, time and seven fraction digits, then the UTC mark.
        assert_eq!(show_time(&rows[0].modified, &settings).len(), 28);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn digits() {
        assert_eq!(group_digits(1234567), "1\u{2009}234\u{2009}567");
    }
}
