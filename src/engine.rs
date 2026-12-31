//! Drives the `7zz` console engine: runs it, parses its progress and listing
//! output, and turns its interactive questions into job prompts.

use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

use anyhow::{Context, bail};

use crate::job::{CANCELLED, FileDesc, OverwriteAnswer, Prompt, Reply, Worker};

/// Finds a bundled helper: next to the executable, in the app bundle's
/// Resources, or in the development build directory.
pub fn find_resource(name: &str) -> Option<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(d) = std::env::var_os("ANYZIP_ENGINE_DIR") {
        dirs.push(PathBuf::from(d));
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        dirs.push(dir.join("../Resources"));
        dirs.push(dir.to_path_buf());
    }
    if cfg!(debug_assertions) {
        dirs.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("target/engine"));
    }
    dirs.into_iter().map(|d| d.join(name)).find(|p| p.exists())
}

pub fn engine_path() -> anyhow::Result<PathBuf> {
    static PATH: OnceLock<Option<PathBuf>> = OnceLock::new();
    PATH.get_or_init(|| find_resource("7zz"))
        .clone()
        .context("The 7-Zip engine (7zz) was not found. Run scripts/build-engine.sh.")
}

/// Arguments for one engine invocation.
#[derive(Default, Clone, Debug)]
pub struct Cmd {
    pub args: Vec<OsString>,
    pub cwd: Option<PathBuf>,
}

impl Cmd {
    pub fn new(command: &str) -> Cmd {
        let mut c = Cmd::default();
        c.arg(command);
        c
    }

    pub fn arg(&mut self, a: impl Into<OsString>) -> &mut Self {
        self.args.push(a.into());
        self
    }

    pub fn path_arg(&mut self, prefix: &str, p: &Path) -> &mut Self {
        let mut s = OsString::from(prefix);
        s.push(p);
        self.arg(s)
    }
}

/// A temporary list file of names, passed as `@file` so that names are never
/// taken as switches or wildcards.
pub struct ListFile(PathBuf);

impl ListFile {
    pub fn new(names: &[String]) -> anyhow::Result<ListFile> {
        if let Some(bad) = names.iter().find(|n| n.contains(['\n', '\r'])) {
            bail!("Names with line breaks are not supported: {bad:?}");
        }
        let path = crate::fsx::temp_file("list", "txt")?;
        std::fs::write(&path, names.join("\n") + "\n")?;
        Ok(ListFile(path))
    }

    /// The names as an include switch. It must come before `--`, after which
    /// the engine reads `@file` as a literal name.
    pub fn include(&self) -> OsString {
        let mut s = OsString::from("-i@");
        s.push(&self.0);
        s
    }

    /// The names as positional arguments, for `rn`.
    pub fn positional(&self) -> OsString {
        let mut s = OsString::from("@");
        s.push(&self.0);
        s
    }
}

impl Drop for ListFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// Parse percentages and file names as they arrive.
    Progress,
    /// Keep all standard output.
    Capture,
    /// Keep it and publish it as it arrives, through a pseudo-terminal so the
    /// engine flushes line by line.
    Live,
}

/// A pseudo-terminal pair: (the side to read, the side for the child).
fn open_pty() -> anyhow::Result<(std::fs::File, std::fs::File)> {
    use std::os::fd::FromRawFd;
    let (mut read, mut child) = (0, 0);
    // SAFETY: openpty fills two descriptors; the optional arguments are null.
    let status = unsafe {
        libc::openpty(
            &mut read,
            &mut child,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    anyhow::ensure!(status == 0, "Cannot open a pseudo-terminal");
    // SAFETY: both descriptors are open and owned only here.
    unsafe {
        libc::fcntl(read, libc::F_SETFD, libc::FD_CLOEXEC);
        libc::fcntl(child, libc::F_SETFD, libc::FD_CLOEXEC);
        Ok((
            std::fs::File::from_raw_fd(read),
            std::fs::File::from_raw_fd(child),
        ))
    }
}

#[derive(Default)]
struct Parser {
    pending: String,
    recent: Vec<String>,
    capture: String,
}

const PASSWORD_PROMPT: &str = "Enter password:";
const OVERWRITE_PROMPT: &str = "(Q)uit? ";

/// ` 45% 12 + dir/name` -> (45, Some(12), Some("dir/name"))
pub fn parse_progress(seg: &str) -> Option<(u8, Option<u64>, Option<&str>)> {
    let seg = seg.trim_start();
    let (pct, rest) = seg.split_once('%')?;
    let pct: u8 = pct.parse().ok()?;
    let mut rest = rest.trim_start();
    let mut files = None;
    let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    if digits > 0 {
        files = rest[..digits].parse().ok();
        rest = rest[digits..].trim_start();
    }
    let name = rest.get(2..).filter(|_| rest.len() > 2);
    Some((pct, files, name))
}

/// `2 folders, 3 files, 3000006 bytes (2930 KiB)` -> (3, 3000006)
pub fn parse_totals(line: &str) -> Option<(u64, u64)> {
    let mut files = None;
    let mut bytes = None;
    for part in line.split(", ") {
        let part = part.rsplit(": ").next().unwrap_or(part);
        let mut it = part.split_whitespace();
        let (Some(n), Some(unit)) = (it.next(), it.next()) else {
            continue;
        };
        let Ok(n) = n.parse::<u64>() else { continue };
        match unit {
            "file" | "files" => files = Some(n),
            "bytes" | "byte" => bytes = Some(n),
            _ => {}
        }
    }
    Some((files.unwrap_or(1), bytes?))
}

fn parse_overwrite(recent: &[String]) -> (FileDesc, FileDesc) {
    let start = recent
        .iter()
        .rposition(|l| l.starts_with("Would you like to replace"))
        .unwrap_or(0);
    let mut old = FileDesc::default();
    let mut new = FileDesc::default();
    let mut second = false;
    for line in &recent[start..] {
        if line.starts_with("with the file from archive") {
            second = true;
        }
        let d = if second { &mut new } else { &mut old };
        let t = line.trim_start();
        if let Some(v) = t.strip_prefix("Path:") {
            d.path = v.trim().into();
        } else if let Some(v) = t.strip_prefix("Size:") {
            d.size = v.trim().into();
        } else if let Some(v) = t.strip_prefix("Modified:") {
            d.modified = v.trim().into();
        }
    }
    (old, new)
}

impl Parser {
    fn segment(&mut self, w: &Worker, seg: &str) {
        if seg.trim().is_empty() {
            return;
        }
        if let Some((pct, files, name)) = parse_progress(seg) {
            w.update(|s| {
                s.percent = Some(pct);
                if let Some(f) = files {
                    s.files_done = f;
                }
                if let Some(n) = name {
                    s.current = n.to_string();
                }
            });
            return;
        }
        // `-bb1` log lines: "- name", "+ name", "T name", "U name".
        let mut chars = seg.chars();
        if matches!(chars.next(), Some('-' | '+' | 'T' | 'U' | '.')) && chars.next() == Some(' ') {
            let name = chars.as_str().to_string();
            w.update(|s| s.current = name);
        } else if seg.contains("bytes")
            && (seg.contains("file") || seg.contains("archive"))
            && let Some((files, bytes)) = parse_totals(seg)
        {
            // The first total is the input; later lines describe results.
            w.update(|s| {
                if s.total_bytes == 0 || seg.starts_with("Add new data") {
                    s.total_bytes = bytes;
                    s.total_files = files;
                }
            });
        }
        self.recent.push(seg.to_string());
        if self.recent.len() > 40 {
            self.recent.remove(0);
        }
    }

    fn feed(
        &mut self,
        w: &mut Worker,
        mode: Mode,
        text: &str,
        stdin: &mut Option<std::process::ChildStdin>,
    ) {
        for c in text.chars() {
            if mode != Mode::Progress {
                self.capture.push(c);
                if mode == Mode::Live && c == '\n' {
                    let so_far = self.capture.clone();
                    w.update(|s| s.output = so_far);
                }
            }
            if c == '\n' || c == '\r' || c == '\u{8}' {
                let seg = std::mem::take(&mut self.pending);
                self.segment(w, &seg);
                continue;
            }
            self.pending.push(c);
            if c == ':' && self.pending.ends_with(PASSWORD_PROMPT) {
                self.pending.clear();
                let pw = w.get_password();
                self.answer(w, stdin, pw);
            } else if c == ' ' && self.pending.ends_with(OVERWRITE_PROMPT) {
                self.pending.clear();
                let (existing, new) = parse_overwrite(&self.recent);
                let answer = match w.ask(Prompt::Overwrite { existing, new }) {
                    Some(Reply::Overwrite(a)) => a,
                    _ => OverwriteAnswer::Cancel,
                };
                let key = match answer {
                    OverwriteAnswer::Yes => "y",
                    OverwriteAnswer::YesAll => "a",
                    OverwriteAnswer::No => "n",
                    OverwriteAnswer::NoAll => "s",
                    OverwriteAnswer::AutoRename => "u",
                    OverwriteAnswer::Cancel => "q",
                };
                if answer == OverwriteAnswer::Cancel {
                    w.update(|s| s.cancelled = true);
                }
                self.answer(w, stdin, Some(key.to_string()));
            }
        }
    }

    /// Writes one line to the engine; closes its input if there is no answer.
    fn answer(
        &mut self,
        w: &Worker,
        stdin: &mut Option<std::process::ChildStdin>,
        line: Option<String>,
    ) {
        match (line, stdin.as_mut()) {
            (Some(l), Some(pipe)) => {
                let _ = writeln!(pipe, "{l}").and_then(|()| pipe.flush());
            }
            _ => {
                w.update(|s| s.cancelled = true);
                *stdin = None;
            }
        }
    }
}

/// Runs the engine to completion and returns captured standard output.
pub fn run(w: &mut Worker, cmd: &Cmd, mode: Mode) -> anyhow::Result<String> {
    w.checkpoint()?;
    let engine = engine_path()?;
    let mut command = Command::new(&engine);
    command
        .args(&cmd.args[..1])
        .arg("-sccUTF-8")
        .arg("-bse2")
        .arg(if mode == Mode::Progress {
            "-bsp1"
        } else {
            "-bsp0"
        })
        .args(&cmd.args[1..])
        // Apps launched from Finder have no locale; names would be mangled.
        .env("LC_ALL", "en_US.UTF-8")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(cwd) = &cmd.cwd {
        command.current_dir(cwd);
    }
    let terminal = match mode {
        Mode::Live => {
            let (read, child_side) = open_pty()?;
            command.stdout(Stdio::from(child_side));
            Some(read)
        }
        _ => None,
    };
    let mut child = command.spawn().context("Cannot start the 7-Zip engine")?;
    w.update(|s| s.pid = Some(child.id()));
    // Releases our copy of the terminal so reading ends when the engine exits.
    drop(command);

    let mut stderr = child.stderr.take().context("no stderr")?;
    let errors = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stderr.read_to_end(&mut buf);
        String::from_utf8_lossy(&buf).into_owned()
    });

    let mut stdin = child.stdin.take();
    let mut stdout: Box<dyn Read> = match terminal {
        Some(t) => Box::new(t),
        None => Box::new(child.stdout.take().context("no stdout")?),
    };
    let mut parser = Parser::default();
    let mut buf = [0u8; 8192];
    let mut carry: Vec<u8> = Vec::new();
    loop {
        let n = match stdout.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        carry.extend_from_slice(&buf[..n]);
        // Keep an incomplete UTF-8 sequence for the next read.
        let valid = match std::str::from_utf8(&carry) {
            Ok(_) => carry.len(),
            Err(e) if e.error_len().is_none() => e.valid_up_to(),
            Err(_) => carry.len(),
        };
        let text = String::from_utf8_lossy(&carry[..valid]).into_owned();
        carry.drain(..valid);
        parser.feed(w, mode, &text, &mut stdin);
    }
    let last = std::mem::take(&mut parser.pending);
    parser.segment(w, &last);

    drop(stdin);
    let status = child.wait()?;
    w.update(|s| s.pid = None);
    let errors = errors.join().unwrap_or_default();
    if w.cancelled() {
        bail!(CANCELLED);
    }

    let code = status.code().unwrap_or(-1);
    if code != 0 {
        let message: Vec<&str> = errors
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        let message = if message.is_empty() {
            format!("7-Zip exited with code {code}")
        } else {
            message.join("\n")
        };
        // Exit code 1 means warnings; the operation still completed.
        if code == 1 {
            w.error(message);
        } else {
            for line in message.lines() {
                w.error(line);
            }
            bail!(message);
        }
    }
    Ok(parser.capture)
}

#[derive(Clone, Debug, Default)]
pub struct Item {
    /// Path inside the archive, with `/` separators.
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    pub packed: Option<u64>,
    pub modified: String,
    /// Every property the engine reported, in order.
    pub props: Vec<(String, String)>,
}

impl Item {
    pub fn prop(&self, key: &str) -> &str {
        self.props
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
            .unwrap_or("")
    }

    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Listing {
    pub props: Vec<(String, String)>,
    pub items: Vec<Item>,
}

impl Listing {
    pub fn prop(&self, key: &str) -> &str {
        self.props
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
            .unwrap_or("")
    }

    pub fn kind(&self) -> &str {
        self.prop("Type")
    }

    /// Formats the engine can modify.
    pub fn can_update(&self) -> bool {
        matches!(
            self.kind().to_ascii_lowercase().as_str(),
            "7z" | "zip" | "tar" | "wim" | "gzip" | "bzip2" | "xz"
        ) && self.prop("Multivolume") != "+"
    }
}

/// Parses `l -slt` output.
pub fn parse_listing(text: &str) -> Listing {
    let mut listing = Listing::default();
    let mut in_items = false;
    let mut in_arc = false;
    let mut block: Vec<(String, String)> = Vec::new();
    let flush = |block: &mut Vec<(String, String)>, items: &mut Vec<Item>| {
        if block.is_empty() {
            return;
        }
        let mut item = Item {
            props: std::mem::take(block),
            ..Item::default()
        };
        item.path = item.prop("Path").replace('\\', "/");
        item.is_dir = item.prop("Folder") == "+" || item.prop("Attributes").starts_with('D');
        item.size = item.prop("Size").parse().unwrap_or(0);
        item.packed = item.prop("Packed Size").parse().ok();
        item.modified = item.prop("Modified").to_string();
        if !item.path.is_empty() {
            items.push(item);
        }
    };
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if line == "----------" {
            in_items = true;
        } else if line == "--" && !in_items {
            in_arc = true;
        } else if in_items {
            if line.is_empty() {
                flush(&mut block, &mut listing.items);
            } else if let Some((k, v)) = line.split_once(" = ") {
                block.push((k.to_string(), v.to_string()));
            } else if let Some(k) = line.strip_suffix(" =") {
                block.push((k.to_string(), String::new()));
            }
        } else if in_arc && let Some((k, v)) = line.split_once(" = ") {
            // Nested types (tar.gz, split) repeat keys; the last wins.
            listing.props.retain(|(key, _)| key != k);
            listing.props.push((k.to_string(), v.to_string()));
        }
    }
    flush(&mut block, &mut listing.items);
    // Single-stream formats (gz, bz2, xz) may report no item path.
    if listing.items.is_empty() && in_items {
        let arc = listing.prop("Path").to_string();
        if matches!(
            listing.kind(),
            "gzip" | "bzip2" | "xz" | "lzma" | "Z" | "zstd"
        ) {
            let name = Path::new(&arc)
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            listing.items.push(Item {
                path: name.clone(),
                props: vec![("Path".into(), name)],
                ..Item::default()
            });
        }
    }
    listing
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_lines() {
        assert_eq!(parse_progress("  0%"), Some((0, None, None)));
        assert_eq!(
            parse_progress(" 45% 12 + dir/a b.txt"),
            Some((45, Some(12), Some("dir/a b.txt")))
        );
        assert_eq!(parse_progress("Everything is Ok"), None);
    }

    #[test]
    fn totals() {
        assert_eq!(
            parse_totals("2 folders, 2 files, 3000006 bytes (2930 KiB)"),
            Some((2, 3000006))
        );
        assert_eq!(
            parse_totals("Add new data to archive: 1 file, 6 bytes (1 KiB)"),
            Some((1, 6))
        );
    }

    #[test]
    fn listing() {
        let l = parse_listing(
            "Listing archive: t.7z\n\n--\nPath = t.7z\nType = 7z\n\n----------\n\
             Path = src\nSize = 0\nAttributes = D drwxr-xr-x\n\n\
             Path = src/a = b.txt\nSize = 6\nPacked Size = \nAttributes = A\n",
        );
        assert_eq!(l.kind(), "7z");
        assert_eq!(l.items.len(), 2);
        assert!(l.items[0].is_dir);
        assert_eq!(l.items[1].name(), "a = b.txt");
        assert_eq!(l.items[1].size, 6);
    }
}
