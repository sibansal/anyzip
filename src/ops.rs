//! The operations behind the commands. Each function runs on a job thread.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, bail};

use crate::compress;
use crate::engine::{self, Cmd, ListFile, Mode};
use crate::fsx::{self, OverwriteMode, Quarantine, Transfer};
use crate::job::{CANCELLED, Output, Worker};

pub const HASH_METHODS: &[(&str, &str)] = &[
    ("CRC-32", "CRC32"),
    ("CRC-64", "CRC64"),
    ("XXH64", "XXH64"),
    ("MD5", "MD5"),
    ("SHA-1", "SHA1"),
    ("SHA-256", "SHA256"),
    ("SHA-384", "SHA384"),
    ("SHA-512", "SHA512"),
    ("SHA3-256", "SHA3-256"),
    ("BLAKE2sp", "BLAKE2sp"),
    ("*", "*"),
];

/// Lists an archive, asking for a password as often as needed.
/// `kind` forces a parser: `""`, `"*"`, `"#"` or a format name.
pub fn list(w: &mut Worker, archive: &Path, kind: &str) -> anyhow::Result<Output> {
    loop {
        let mut c = Cmd::new("l");
        c.arg("-slt");
        if !kind.is_empty() {
            c.arg(format!("-t{kind}"));
        }
        c.arg("--").arg(archive.as_os_str());
        match engine::run(w, &c, Mode::Capture) {
            Ok(text) => {
                return Ok(Output {
                    text,
                    password: None,
                });
            }
            Err(e) => {
                let msg = e.to_string();
                let wrong = msg.contains("Wrong password") || msg.contains("encrypted archive");
                // Set when one was known or has just been typed.
                if wrong && w.password.is_some() {
                    // Forget it and let the next round prompt again.
                    w.password = None;
                    w.update(|s| s.errors.clear());
                    continue;
                }
                if wrong {
                    bail!(
                        "Cannot open encrypted archive '{}'. Wrong password?",
                        archive.display()
                    );
                }
                return Err(e);
            }
        }
    }
}

pub fn test(w: &mut Worker, archives: &[PathBuf], items: &[String]) -> anyhow::Result<Output> {
    for archive in archives {
        let list = (!items.is_empty())
            .then(|| ListFile::new(items))
            .transpose()?;
        let mut c = Cmd::new("t");
        c.arg("-bb1").arg("-spd");
        if let Some(l) = &list {
            c.arg(l.include());
        }
        c.arg("--").arg(archive.as_os_str());
        engine::run(w, &c, Mode::Progress)?;
    }
    Ok(Output {
        text: "There are no errors".into(),
        password: None,
    })
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ExtractPaths {
    #[default]
    Full,
    None,
    Absolute,
}

#[derive(Clone, Debug, Default)]
pub struct Extract {
    pub dest: PathBuf,
    pub paths: ExtractPaths,
    pub overwrite: OverwriteMode,
    pub eliminate_dup: bool,
    /// Items to extract; empty means everything.
    pub items: Vec<String>,
    /// Folder inside the archive that maps to `dest`.
    pub prefix: String,
    pub kind: String,
    pub quarantine: Quarantine,
    /// Memory limit for unpacking, in GB.
    pub memory_limit_gb: Option<u32>,
}

impl Extract {
    fn command(&self, archive: &Path, out: &Path, list: Option<&ListFile>) -> Cmd {
        let mut c = Cmd::new(if self.paths == ExtractPaths::None {
            "e"
        } else {
            "x"
        });
        c.arg("-bb1").path_arg("-o", out);
        if let Some(s) = self.overwrite.switch() {
            c.arg(s);
        }
        if self.paths == ExtractPaths::Absolute {
            c.arg("-spf");
        }
        if self.eliminate_dup && self.prefix.is_empty() {
            // In a staging folder the engine cannot see the real folder name;
            // `staged` applies the same rule there.
            c.arg("-spe");
        }
        if !self.kind.is_empty() {
            c.arg(format!("-t{}", self.kind));
        }
        if let Some(gb) = self.memory_limit_gb {
            c.arg(format!("-smemx{gb}g"));
        }
        c.arg("-spd");
        if let Some(l) = list {
            c.arg(l.include());
        }
        c.arg("--").arg(archive.as_os_str());
        c
    }

    pub fn run(&self, w: &mut Worker, archive: &Path) -> anyhow::Result<()> {
        fs::create_dir_all(&self.dest)
            .with_context(|| format!("Cannot create folder '{}'", self.dest.display()))?;
        let list = (!self.items.is_empty())
            .then(|| ListFile::new(&self.items))
            .transpose()?;
        let mark = (self.quarantine != Quarantine::No)
            .then(|| xattr::get(archive, fsx::QUARANTINE).ok().flatten())
            .flatten();
        // The engine always writes paths from the archive root, and cannot
        // report what it wrote. When a prefix must be removed or files must be
        // marked, extract into a staging folder and merge from there.
        let strip = !self.prefix.is_empty() && self.paths == ExtractPaths::Full;
        if !strip && mark.is_none() {
            engine::run(
                w,
                &self.command(archive, &self.dest, list.as_ref()),
                Mode::Progress,
            )?;
            return Ok(());
        }
        if self.paths == ExtractPaths::Absolute {
            engine::run(
                w,
                &self.command(archive, &self.dest, list.as_ref()),
                Mode::Progress,
            )?;
            return Ok(());
        }
        let stage = fsx::temp_dir_in(&self.dest)?;
        let result = self.staged(w, archive, &stage, list.as_ref(), mark.as_deref());
        let _ = fs::remove_dir_all(&stage);
        result
    }

    fn staged(
        &self,
        w: &mut Worker,
        archive: &Path,
        stage: &Path,
        list: Option<&ListFile>,
        mark: Option<&[u8]>,
    ) -> anyhow::Result<()> {
        engine::run(w, &self.command(archive, stage, list), Mode::Progress)?;
        if let Some(mark) = mark {
            fsx::spread_quarantine(mark, stage, self.quarantine);
        }
        let mut root = stage.to_path_buf();
        if self.paths == ExtractPaths::Full && !self.prefix.is_empty() {
            root = stage.join(&self.prefix);
            // A symlink in the archive must not redirect the merge.
            if !fs::canonicalize(&root)?.starts_with(fs::canonicalize(stage)?) {
                bail!("Unsafe path inside archive: {}", self.prefix);
            }
        }
        if self.eliminate_dup && self.prefix.is_empty() {
            let entries: Vec<_> = fs::read_dir(&root)?.flatten().collect();
            if let [only] = entries.as_slice()
                && Some(only.file_name().as_os_str()) == self.dest.file_name()
                && only.file_type()?.is_dir()
            {
                root = only.path();
            }
        }
        let moves: Vec<(PathBuf, PathBuf)> = fs::read_dir(&root)?
            .flatten()
            .map(|e| (e.path(), self.dest.join(e.file_name())))
            .collect();
        Transfer {
            worker: w,
            mode: self.overwrite,
            moving: true,
        }
        .run(&moves)
    }
}

pub struct Compress {
    pub options: compress::Options,
    pub archive: PathBuf,
    pub cwd: PathBuf,
    /// Names relative to `cwd`, or absolute paths.
    pub names: Vec<String>,
    pub working_dir: Option<PathBuf>,
}

impl Compress {
    pub fn run(&self, w: &mut Worker) -> anyhow::Result<()> {
        let list = ListFile::new(&self.names)?;
        let mut c = self
            .options
            .command(&self.archive, &self.cwd, list.include());
        if let Some(d) = &self.working_dir {
            let mut s = std::ffi::OsString::from("-w");
            s.push(d);
            c.args.insert(1, s);
        }
        let out = self.options.output_path(&self.archive);
        let existed = out.exists();
        if !self.options.password.is_empty() {
            w.password = Some(self.options.password.clone());
        }
        w.update(|s| s.output_file = Some(out.clone()));
        let result = engine::run(w, &c, Mode::Progress);
        if let Err(e) = &result {
            // Do not leave a partial new archive behind.
            if !existed && e.to_string() == CANCELLED {
                let _ = fs::remove_file(&out);
            }
        }
        result?;
        if self.options.sfx && out.is_file() {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&out, fs::Permissions::from_mode(0o755))?;
        }
        Ok(())
    }
}

/// Stages `sources` under `folder` using links, so they can be added to that
/// folder inside an archive.
pub fn add_to_archive(
    w: &mut Worker,
    archive: &Path,
    folder: &str,
    sources: &[PathBuf],
) -> anyhow::Result<()> {
    // Without this the engine would quietly create a new archive.
    if !archive.is_file() {
        bail!("Cannot find archive '{}'", archive.display());
    }
    let encryption = encryption_switches(w, archive)?;
    let stage = fsx::temp_dir()?;
    let result = (|| {
        let inner = stage.join(folder);
        fs::create_dir_all(&inner)?;
        let mut names = Vec::new();
        for source in sources {
            let name = source.file_name().context("no file name")?;
            std::os::unix::fs::symlink(source, inner.join(name))?;
            names.push(Path::new(folder).join(name).to_string_lossy().into_owned());
        }
        let list = ListFile::new(&names)?;
        let mut c = Cmd::new("a");
        c.cwd = Some(stage.clone());
        c.arg("-bb1").arg("-spd");
        c.args.extend(encryption);
        c.arg(list.include()).arg("--").arg(archive.as_os_str());
        engine::run(w, &c, Mode::Progress).map(|_| ())
    })();
    let _ = fs::remove_dir_all(&stage);
    result
}

/// Switches that keep new entries as protected as the ones already there. The
/// engine would otherwise store them unencrypted, and it accepts any password
/// for new entries, so the password is checked against an old one first.
fn encryption_switches(w: &mut Worker, archive: &Path) -> anyhow::Result<Vec<OsString>> {
    let listing = engine::parse_listing(&list(w, archive, "")?.text);
    let protected = listing
        .items
        .iter()
        .find(|i| !i.is_dir && i.prop("Encrypted") == "+");
    // Listing only asks for a password when the names are encrypted too.
    if protected.is_none() && w.password.is_none() {
        return Ok(Vec::new());
    }
    if let Some(item) = protected {
        loop {
            if w.get_password().is_none() {
                bail!(CANCELLED);
            }
            match test(
                w,
                &[archive.to_path_buf()],
                std::slice::from_ref(&item.path),
            ) {
                Ok(_) => break,
                Err(e) if e.to_string().to_lowercase().contains("password") => {
                    w.password = None;
                    w.update(|s| s.errors.clear());
                }
                Err(e) => return Err(e),
            }
        }
    }
    w.update(|s| (s.total_bytes, s.percent) = (0, None));
    let mut switches = vec![OsString::from("-p")];
    let method = protected.map(|i| i.prop("Method")).unwrap_or_default();
    if listing.kind() == "zip" {
        for bits in ["128", "192", "256"] {
            if method.contains(&format!("AES-{bits}")) {
                switches.push(format!("-mem=AES{bits}").into());
            }
        }
    }
    Ok(switches)
}

/// An archive that was opened from inside another one.
#[derive(Clone, Debug)]
pub struct Enclosing {
    /// The outer archive, its folder holding the inner one, and its password.
    pub archive: PathBuf,
    pub folder: String,
    pub password: Option<String>,
    /// The temporary copy of the inner archive.
    pub file: PathBuf,
}

/// Writes a changed inner archive back into each archive around it, innermost
/// first. Without this the change would stay in the temporary copy.
pub fn store_in_enclosing(w: &mut Worker, chain: &[Enclosing]) -> anyhow::Result<()> {
    for link in chain {
        w.password = link.password.clone();
        add_to_archive(
            w,
            &link.archive,
            &link.folder,
            std::slice::from_ref(&link.file),
        )?;
    }
    Ok(())
}

/// Creates an empty folder or file inside an archive.
pub fn create_in_archive(
    w: &mut Worker,
    archive: &Path,
    folder: &str,
    name: &str,
    is_dir: bool,
) -> anyhow::Result<()> {
    let stage = fsx::temp_dir()?;
    let item = stage.join(name);
    let result = (|| {
        if is_dir {
            fs::create_dir(&item)?;
        } else {
            fs::File::create_new(&item)?;
        }
        add_to_archive(w, archive, folder, std::slice::from_ref(&item))
    })();
    let _ = fs::remove_dir_all(&stage);
    result
}

pub fn delete_in_archive(w: &mut Worker, archive: &Path, items: &[String]) -> anyhow::Result<()> {
    let list = ListFile::new(items)?;
    let mut c = Cmd::new("d");
    c.arg("-spd")
        .arg(list.include())
        .arg("--")
        .arg(archive.as_os_str());
    engine::run(w, &c, Mode::Progress).map(|_| ())
}

/// Renames entries; each pair is (old path, new path).
pub fn rename_in_archive(
    w: &mut Worker,
    archive: &Path,
    pairs: &[(String, String)],
) -> anyhow::Result<()> {
    let names: Vec<String> = pairs
        .iter()
        .flat_map(|(a, b)| [a.clone(), b.clone()])
        .collect();
    let list = ListFile::new(&names)?;
    let mut c = Cmd::new("rn");
    c.arg("-spd")
        .arg(archive.as_os_str())
        .arg(list.positional());
    engine::run(w, &c, Mode::Progress).map(|_| ())
}

/// Checksums of files on disk (`h`) or of items inside `archive` (`t`).
pub fn checksum(
    w: &mut Worker,
    method: &str,
    archive: Option<&Path>,
    cwd: &Path,
    names: &[String],
) -> anyhow::Result<Output> {
    let list = (!names.is_empty())
        .then(|| ListFile::new(names))
        .transpose()?;
    let mut c = Cmd::new(if archive.is_some() { "t" } else { "h" });
    c.cwd = Some(cwd.to_path_buf());
    c.arg(format!("-scrc{method}")).arg("-spd");
    if let Some(l) = &list {
        c.arg(l.include());
    }
    c.arg("--");
    if let Some(a) = archive {
        c.arg(a.as_os_str());
    }
    let text = engine::run(w, &c, Mode::Capture)?;
    Ok(Output {
        text: checksum_report(&text),
        password: None,
    })
}

/// Drops the engine banner and scan lines from checksum output.
pub fn checksum_report(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let start = lines
        .iter()
        .position(|l| {
            l.starts_with("--------") || l.starts_with("Folders:") || l.starts_with("Files:")
        })
        .map(|i| {
            if lines[i].starts_with("--------") {
                i.saturating_sub(1)
            } else {
                i
            }
        })
        .unwrap_or(0);
    lines[start..]
        .iter()
        .filter(|l| !l.starts_with("Everything is Ok"))
        .copied()
        .collect::<Vec<_>>()
        .join("\n")
        .trim_end()
        .to_string()
}

/// Writes `output` in the `sha256sum` layout through the engine's hash format.
pub fn write_hash_file(
    w: &mut Worker,
    method: &str,
    cwd: &Path,
    names: &[String],
    output: &Path,
) -> anyhow::Result<()> {
    let list = ListFile::new(names)?;
    let mut c = Cmd::new("a");
    c.cwd = Some(cwd.to_path_buf());
    c.arg("-thash")
        .arg(format!("-scrc{method}"))
        .arg("-spd")
        .arg(list.include())
        .arg("--")
        .arg(output.as_os_str());
    engine::run(w, &c, Mode::Progress).map(|_| ())
}

pub fn test_hash_file(w: &mut Worker, file: &Path) -> anyhow::Result<Output> {
    let mut c = Cmd::new("t");
    c.cwd = file.parent().map(Path::to_path_buf);
    c.arg("-thash").arg("-bb1").arg("--").arg(file.as_os_str());
    engine::run(w, &c, Mode::Progress)?;
    Ok(Output {
        text: "There are no errors".into(),
        password: None,
    })
}

#[derive(Clone, Copy, Debug, Default)]
pub struct BenchRow {
    /// speed KiB/s, CPU usage %, rating per usage MIPS, rating MIPS
    pub compress: [u64; 4],
    pub decompress: [u64; 4],
}

#[derive(Clone, Debug, Default)]
pub struct BenchReport {
    pub rows: Vec<(u32, BenchRow)>,
    pub average: Option<BenchRow>,
    /// usage, rating per usage, rating
    pub total: Option<[u64; 3]>,
}

pub fn parse_bench(text: &str) -> BenchReport {
    let mut report = BenchReport::default();
    let numbers = |s: &str| -> Vec<u64> {
        s.split_whitespace()
            .filter_map(|x| x.parse().ok())
            .collect()
    };
    for line in text.lines() {
        let Some((head, rest)) = line.split_once(':') else {
            continue;
        };
        if head == "Tot" {
            if let [u, r, t] = numbers(rest)[..] {
                report.total = Some([u, r, t]);
            }
            continue;
        }
        let Some((left, right)) = rest.split_once('|') else {
            continue;
        };
        let (left, right) = (numbers(left), numbers(right));
        let (Ok(compress), Ok(decompress)) = (left.try_into(), right.try_into()) else {
            continue;
        };
        let row = BenchRow {
            compress,
            decompress,
        };
        if head == "Avr" {
            report.average = Some(row);
        } else if let Ok(dict) = head.trim().parse() {
            report.rows.push((dict, row));
        }
    }
    report
}

/// Benchmark with a live report: `progress` receives the output so far.
pub fn benchmark(
    w: &mut Worker,
    dict_log: u32,
    threads: u32,
    passes: u32,
) -> anyhow::Result<Output> {
    let mut c = Cmd::new("b");
    c.arg(passes.to_string())
        .arg(format!("-md{dict_log}"))
        .arg(format!("-mmt{threads}"));
    let text = engine::run(w, &c, Mode::Live)?;
    Ok(Output {
        text,
        password: None,
    })
}

pub fn delete_files(w: &mut Worker, paths: &[PathBuf], to_trash: bool) -> anyhow::Result<()> {
    w.update(|s| s.total_files = paths.len() as u64);
    for (i, p) in paths.iter().enumerate() {
        w.checkpoint()?;
        w.update(|s| {
            s.current = p.display().to_string();
            s.files_done = i as u64;
            s.percent = Some((i * 100 / paths.len()) as u8);
        });
        let result = if to_trash {
            trash::delete(p).map_err(anyhow::Error::from)
        } else if p.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            fs::remove_dir_all(p).map_err(anyhow::Error::from)
        } else {
            fs::remove_file(p).map_err(anyhow::Error::from)
        };
        if let Err(e) = result {
            w.error(format!("{}: {e}", p.display()));
        }
    }
    Ok(())
}
