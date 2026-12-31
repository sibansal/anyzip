//! File system operations: copy, move, split, combine, links, comments,
//! extended attributes and temporary files.

use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Context, bail};

use crate::job::{CANCELLED, FileDesc, OverwriteAnswer, Prompt, Reply, Worker};

pub const TEMP_PREFIX: &str = "anyzip-";
pub const QUARANTINE: &str = "com.apple.quarantine";

fn unique() -> String {
    static N: AtomicU64 = AtomicU64::new(0);
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!(
        "{}-{t:x}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    )
}

/// Creates a private temporary directory.
pub fn temp_dir() -> anyhow::Result<PathBuf> {
    temp_dir_in(&std::env::temp_dir())
}

pub fn temp_dir_in(parent: &Path) -> anyhow::Result<PathBuf> {
    use std::os::unix::fs::DirBuilderExt;
    let dir = parent.join(format!("{TEMP_PREFIX}{}", unique()));
    fs::DirBuilder::new().mode(0o700).create(&dir)?;
    Ok(dir)
}

pub fn temp_file(stem: &str, ext: &str) -> anyhow::Result<PathBuf> {
    Ok(std::env::temp_dir().join(format!("{TEMP_PREFIX}{stem}-{}.{ext}", unique())))
}

/// `name.ext` -> `name_1.ext`, the first that does not exist.
pub fn free_name(path: &Path) -> PathBuf {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = path
        .extension()
        .map(|s| format!(".{}", s.to_string_lossy()))
        .unwrap_or_default();
    (1u32..)
        .map(|i| path.with_file_name(format!("{stem}_{i}{ext}")))
        .find(|p| p.symlink_metadata().is_err())
        .expect("an unused name")
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum OverwriteMode {
    #[default]
    Ask,
    Overwrite,
    Skip,
    Rename,
    RenameExisting,
}

impl OverwriteMode {
    pub fn switch(self) -> Option<&'static str> {
        match self {
            OverwriteMode::Ask => None,
            OverwriteMode::Overwrite => Some("-aoa"),
            OverwriteMode::Skip => Some("-aos"),
            OverwriteMode::Rename => Some("-aou"),
            OverwriteMode::RenameExisting => Some("-aot"),
        }
    }
}

fn describe(path: &Path) -> FileDesc {
    let meta = path.symlink_metadata().ok();
    FileDesc {
        path: path.display().to_string(),
        size: meta
            .as_ref()
            .map(|m| format!("{} bytes", m.len()))
            .unwrap_or_default(),
        modified: meta
            .and_then(|m| m.modified().ok())
            .map(|t| {
                chrono::DateTime::<chrono::Local>::from(t)
                    .format("%Y-%m-%d %H:%M:%S")
                    .to_string()
            })
            .unwrap_or_default(),
    }
}

/// Recursively counts files and bytes without following symlinks.
pub fn measure(path: &Path) -> (u64, u64) {
    match path.symlink_metadata() {
        Ok(m) if m.is_dir() => fs::read_dir(path)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| measure(&e.path()))
            .fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1)),
        Ok(m) => (1, m.len()),
        Err(_) => (0, 0),
    }
}

/// Copies or moves trees, asking before replacing files.
pub struct Transfer<'a> {
    pub worker: &'a Worker,
    pub mode: OverwriteMode,
    pub moving: bool,
}

impl Transfer<'_> {
    pub fn run(&mut self, sources: &[(PathBuf, PathBuf)]) -> anyhow::Result<()> {
        let (files, bytes) = sources
            .iter()
            .map(|(s, _)| measure(s))
            .fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
        self.worker.update(|s| {
            s.total_files = files;
            s.total_bytes = bytes;
            s.processed = Some(0);
        });
        for (from, to) in sources {
            if let (Ok(a), Ok(b)) = (fs::canonicalize(from), fs::canonicalize(to))
                && a == b
            {
                bail!("Cannot copy onto itself: {}", from.display());
            }
            let parent = to.parent().context("no destination folder")?;
            fs::create_dir_all(parent)?;
            if from.is_dir()
                && !from.is_symlink()
                && fs::canonicalize(parent)?.starts_with(fs::canonicalize(from)?)
            {
                bail!("Cannot copy a folder into itself: {}", from.display());
            }
            self.one(from, to)?;
        }
        Ok(())
    }

    fn done(&self, bytes: u64, files: u64) {
        self.worker.update(|s| {
            s.files_done += files;
            let p = s.processed.unwrap_or(0) + bytes;
            s.processed = Some(p);
            if let Some(v) = (p * 100).checked_div(s.total_bytes) {
                s.percent = Some(v.min(100) as u8);
            }
        });
    }

    /// Decides where a file goes when the destination exists.
    fn resolve(&mut self, from: &Path, to: &Path) -> anyhow::Result<Option<PathBuf>> {
        if to.symlink_metadata().is_err() {
            return Ok(Some(to.to_path_buf()));
        }
        let answer = match self.mode {
            OverwriteMode::Ask => match self.worker.ask(Prompt::Overwrite {
                existing: describe(to),
                new: describe(from),
            }) {
                Some(Reply::Overwrite(a)) => a,
                _ => OverwriteAnswer::Cancel,
            },
            OverwriteMode::Overwrite => OverwriteAnswer::Yes,
            OverwriteMode::Skip => OverwriteAnswer::No,
            OverwriteMode::Rename => return Ok(Some(free_name(to))),
            OverwriteMode::RenameExisting => {
                fs::rename(to, free_name(to))?;
                return Ok(Some(to.to_path_buf()));
            }
        };
        Ok(match answer {
            OverwriteAnswer::Yes => Some(to.to_path_buf()),
            OverwriteAnswer::YesAll => {
                self.mode = OverwriteMode::Overwrite;
                Some(to.to_path_buf())
            }
            OverwriteAnswer::No => None,
            OverwriteAnswer::NoAll => {
                self.mode = OverwriteMode::Skip;
                None
            }
            OverwriteAnswer::AutoRename => {
                self.mode = OverwriteMode::Rename;
                Some(free_name(to))
            }
            OverwriteAnswer::Cancel => bail!(CANCELLED),
        })
    }

    fn one(&mut self, from: &Path, to: &Path) -> anyhow::Result<()> {
        self.worker.checkpoint()?;
        self.worker
            .update(|s| s.current = from.display().to_string());
        let meta = from
            .symlink_metadata()
            .with_context(|| format!("Cannot read {}", from.display()))?;
        if meta.is_dir() {
            // Never merge through a symlink that sits where a folder should go.
            let existing = to.symlink_metadata().ok();
            let to = match existing {
                Some(m) if !m.is_dir() => free_name(to),
                _ => to.to_path_buf(),
            };
            if self.moving && to.symlink_metadata().is_err() && fs::rename(from, &to).is_ok() {
                let (files, bytes) = measure(&to);
                self.done(bytes, files);
                return Ok(());
            }
            fs::create_dir_all(&to)?;
            for entry in fs::read_dir(from)? {
                let entry = entry?;
                self.one(&entry.path(), &to.join(entry.file_name()))?;
            }
            let _ = fs::set_permissions(&to, meta.permissions());
            if self.moving {
                // Stays in place if some files were skipped.
                let _ = fs::remove_dir(from);
            }
            return Ok(());
        }
        let Some(to) = self.resolve(from, to)? else {
            self.done(meta.len(), 1);
            return Ok(());
        };
        if to.is_dir() && !to.is_symlink() {
            bail!("A folder is in the way: {}", to.display());
        }
        if self.moving && fs::rename(from, &to).is_ok() {
            self.done(meta.len(), 1);
            return Ok(());
        }
        if meta.is_symlink() {
            let target = fs::read_link(from)?;
            let _ = fs::remove_file(&to);
            std::os::unix::fs::symlink(target, &to)?;
            self.done(meta.len(), 1);
        } else {
            if to.is_symlink() {
                fs::remove_file(&to)?;
            }
            // fs::copy keeps permissions and extended attributes on macOS.
            fs::copy(from, &to).with_context(|| format!("Cannot copy to {}", to.display()))?;
            self.done(meta.len(), 1);
        }
        if self.moving {
            fs::remove_file(from)?;
        }
        Ok(())
    }
}

/// Parses `10M`, `700M - CD`, `1g`, `65536b` or a plain byte count.
pub fn parse_size(s: &str) -> Option<u64> {
    let s = s.trim().to_ascii_lowercase();
    let digits: String = s.chars().take_while(char::is_ascii_digit).collect();
    let n: u64 = digits.parse().ok()?;
    let shift = match s[digits.len()..].trim_start().chars().next() {
        None | Some('b') | Some('-') => 0,
        Some('k') => 10,
        Some('m') => 20,
        Some('g') => 30,
        Some('t') => 40,
        _ => return None,
    };
    n.checked_mul(1 << shift).filter(|v| *v > 0)
}

/// Volume sizes separated by spaces; a ` - CD` style label is ignored.
pub fn parse_volumes(s: &str) -> Option<Vec<u64>> {
    let s = s.split(" - ").next().unwrap_or(s);
    let v: Option<Vec<u64>> = s.split_whitespace().map(parse_size).collect();
    v.filter(|v| !v.is_empty())
}

pub const VOLUME_PRESETS: &[&str] = &[
    "10M",
    "100M",
    "1000M",
    "650M - CD",
    "700M - CD",
    "4092M - FAT",
    "4480M - DVD",
    "8128M - DVD DL",
    "23040M - BD",
];

/// Splits a file into `name.001`, `name.002`, ... The last size repeats.
pub fn split(w: &Worker, file: &Path, out_dir: &Path, sizes: &[u64]) -> anyhow::Result<()> {
    let total = file.metadata()?.len();
    let name = file
        .file_name()
        .context("no file name")?
        .to_string_lossy()
        .into_owned();
    w.update(|s| {
        s.total_bytes = total;
        s.total_files = 1;
        s.processed = Some(0);
    });
    let mut input = fs::File::open(file)?;
    let mut buf = vec![0u8; 1 << 20];
    let mut done = 0u64;
    let mut index = 0usize;
    fs::create_dir_all(out_dir)?;
    while done < total {
        let size = sizes[index.min(sizes.len() - 1)];
        index += 1;
        let part = out_dir.join(format!("{name}.{index:03}"));
        let mut out = fs::File::create_new(&part)
            .with_context(|| format!("Cannot create {}", part.display()))?;
        w.update(|s| s.current = part.display().to_string());
        let mut left = size.min(total - done);
        while left > 0 {
            w.checkpoint()?;
            let n = input.read(&mut buf[..left.min(1 << 20) as usize])?;
            if n == 0 {
                bail!("Unexpected end of file");
            }
            out.write_all(&buf[..n])?;
            left -= n as u64;
            done += n as u64;
            w.update(|s| {
                s.processed = Some(done);
                s.percent = Some((done * 100 / total) as u8);
            });
        }
    }
    Ok(())
}

/// Lists `name.001`, `name.002`, ... starting from the first part.
pub fn find_parts(first: &Path) -> anyhow::Result<Vec<PathBuf>> {
    let name = first
        .file_name()
        .context("no file name")?
        .to_string_lossy()
        .into_owned();
    let Some(base) = name.strip_suffix(".001") else {
        bail!("Select only first part of split file");
    };
    let parts: Vec<PathBuf> = (1u32..)
        .map(|i| first.with_file_name(format!("{base}.{i:03}")))
        .take_while(|p| p.is_file())
        .collect();
    if parts.len() < 2 {
        bail!("Cannot find more than one part of split file");
    }
    Ok(parts)
}

pub fn combine(w: &Worker, first: &Path, out_dir: &Path) -> anyhow::Result<PathBuf> {
    let parts = find_parts(first)?;
    let name = first.file_stem().context("no file name")?;
    fs::create_dir_all(out_dir)?;
    let target = out_dir.join(name);
    let mut out = fs::File::create_new(&target)
        .with_context(|| format!("Cannot create {}", target.display()))?;
    let total: u64 = parts
        .iter()
        .filter_map(|p| p.metadata().ok())
        .map(|m| m.len())
        .sum();
    w.update(|s| {
        s.total_bytes = total;
        s.total_files = parts.len() as u64;
        s.processed = Some(0);
    });
    let mut buf = vec![0u8; 1 << 20];
    let mut done = 0;
    let result = (|| -> anyhow::Result<()> {
        for part in &parts {
            w.update(|s| s.current = part.display().to_string());
            let mut input = fs::File::open(part)?;
            loop {
                w.checkpoint()?;
                let n = input.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                out.write_all(&buf[..n])?;
                done += n as u64;
                w.update(|s| {
                    s.processed = Some(done);
                    s.percent = Some((done * 100 / total.max(1)) as u8);
                });
            }
            w.update(|s| s.files_done += 1);
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&target);
    }
    result.map(|()| target)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LinkKind {
    Hard,
    Symbolic,
}

/// Creates a link at `from` that points to `to`.
pub fn make_link(kind: LinkKind, from: &Path, to: &Path) -> anyhow::Result<()> {
    match kind {
        LinkKind::Hard => fs::hard_link(to, from)?,
        LinkKind::Symbolic => std::os::unix::fs::symlink(to, from)?,
    }
    Ok(())
}

/// 7-Zip File Manager keeps file comments in `descript.ion` in each folder.
pub fn read_comments(dir: &Path) -> BTreeMap<String, String> {
    let text = fs::read_to_string(dir.join("descript.ion")).unwrap_or_default();
    text.trim_start_matches('\u{feff}')
        .lines()
        .filter_map(|line| {
            let (name, comment) = if let Some(rest) = line.strip_prefix('"') {
                rest.split_once("\" ")?
            } else {
                line.split_once(' ')?
            };
            Some((name.to_string(), comment.replace('\u{4}', "\n")))
        })
        .collect()
}

pub fn write_comment(dir: &Path, name: &str, comment: &str) -> anyhow::Result<()> {
    let mut all = read_comments(dir);
    if comment.is_empty() {
        all.remove(name);
    } else {
        all.insert(name.to_string(), comment.to_string());
    }
    let path = dir.join("descript.ion");
    if all.is_empty() {
        let _ = fs::remove_file(path);
        return Ok(());
    }
    let text: String = all
        .iter()
        .map(|(n, c)| {
            let c = c.replace("\r\n", "\u{4}").replace('\n', "\u{4}");
            if n.contains(' ') {
                format!("\"{n}\" {c}\n")
            } else {
                format!("{n} {c}\n")
            }
        })
        .collect();
    fs::write(path, text)?;
    Ok(())
}

/// Extended attributes: the macOS counterpart of NTFS alternate streams.
pub fn attributes(path: &Path) -> Vec<(String, Vec<u8>)> {
    xattr::list(path)
        .map(|names| {
            names
                .map(|n| {
                    let value = xattr::get(path, &n).ok().flatten().unwrap_or_default();
                    (n.to_string_lossy().into_owned(), value)
                })
                .collect()
        })
        .unwrap_or_default()
}

const OFFICE_EXTENSIONS: &[&str] = &[
    "doc", "docx", "docm", "dot", "dotx", "dotm", "xls", "xlsx", "xlsm", "xlt", "xltx", "xltm",
    "ppt", "pptx", "pptm", "pps", "ppsx", "pot", "potx", "rtf",
];

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, serde::Serialize, serde::Deserialize)]
pub enum Quarantine {
    No,
    #[default]
    All,
    Office,
}

/// Gives extracted files the quarantine mark of their archive, so Gatekeeper
/// still checks files that came from a downloaded archive.
pub fn spread_quarantine(value: &[u8], path: &Path, policy: Quarantine) {
    let Ok(meta) = path.symlink_metadata() else {
        return;
    };
    if meta.is_symlink() {
        return;
    }
    if meta.is_dir() {
        for e in fs::read_dir(path).into_iter().flatten().flatten() {
            spread_quarantine(value, &e.path(), policy);
        }
        return;
    }
    let office = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .is_some_and(|e| OFFICE_EXTENSIONS.contains(&e.as_str()));
    if policy == Quarantine::All || (policy == Quarantine::Office && office) {
        let _ = xattr::set(path, QUARANTINE, value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        assert_eq!(parse_size("10M"), Some(10 << 20));
        assert_eq!(parse_size("700M - CD"), Some(700 << 20));
        assert_eq!(parse_size("5"), Some(5));
        assert_eq!(parse_size("x"), None);
        assert_eq!(parse_volumes("1k 2k"), Some(vec![1024, 2048]));
    }

    #[test]
    fn comments_round_trip() {
        let dir = temp_dir().unwrap();
        write_comment(&dir, "a b.txt", "line1\nline2").unwrap();
        write_comment(&dir, "c", "x").unwrap();
        assert_eq!(read_comments(&dir)["a b.txt"], "line1\nline2");
        write_comment(&dir, "c", "").unwrap();
        assert_eq!(read_comments(&dir).len(), 1);
        fs::remove_dir_all(dir).unwrap();
    }
}
