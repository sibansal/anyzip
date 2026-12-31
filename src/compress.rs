//! "Add to Archive" options. Choices, defaults and memory estimates follow
//! 7-Zip's CompressDialog.cpp.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::engine::Cmd;

pub const MB: u64 = 1 << 20;
pub const LEVEL_NAMES: [(u32, &str); 6] = [
    (0, "Store"),
    (1, "Fastest"),
    (3, "Fast"),
    (5, "Normal"),
    (7, "Maximum"),
    (9, "Ultra"),
];

pub struct Format {
    pub name: &'static str,
    pub ext: &'static str,
    pub levels: &'static [u32],
    pub methods: &'static [&'static str],
    pub solid: bool,
    pub threads: bool,
    pub encrypt: bool,
    pub encrypt_names: bool,
    pub mem_use: bool,
    pub sfx: bool,
    /// Holds a single file only.
    pub single: bool,
}

const ALL: &[u32] = &[0, 1, 3, 5, 7, 9];
const NONE: Format = Format {
    name: "",
    ext: "",
    levels: ALL,
    methods: &[],
    solid: false,
    threads: false,
    encrypt: false,
    encrypt_names: false,
    mem_use: false,
    sfx: false,
    single: false,
};

pub static FORMATS: &[Format] = &[
    Format {
        name: "7z",
        ext: "7z",
        methods: &[
            "LZMA2",
            "LZMA",
            "PPMd",
            "BZip2",
            "Deflate",
            "Deflate64",
            "Copy",
        ],
        solid: true,
        threads: true,
        encrypt: true,
        encrypt_names: true,
        mem_use: true,
        sfx: true,
        ..NONE
    },
    Format {
        name: "bzip2",
        ext: "bz2",
        levels: &[1, 3, 5, 7, 9],
        methods: &["BZip2"],
        threads: true,
        mem_use: true,
        single: true,
        ..NONE
    },
    Format {
        name: "gzip",
        ext: "gz",
        levels: &[1, 5, 7, 9],
        methods: &["Deflate"],
        mem_use: true,
        single: true,
        ..NONE
    },
    Format {
        name: "tar",
        ext: "tar",
        levels: &[0],
        methods: &["GNU", "POSIX"],
        ..NONE
    },
    Format {
        name: "wim",
        ext: "wim",
        levels: &[0],
        ..NONE
    },
    Format {
        name: "xz",
        ext: "xz",
        levels: &[1, 3, 5, 7, 9],
        methods: &["LZMA2"],
        solid: true,
        threads: true,
        mem_use: true,
        single: true,
        ..NONE
    },
    Format {
        name: "zip",
        ext: "zip",
        methods: &["Deflate", "Deflate64", "BZip2", "LZMA", "PPMd"],
        threads: true,
        encrypt: true,
        mem_use: true,
        ..NONE
    },
];

pub fn format(name: &str) -> &'static Format {
    FORMATS
        .iter()
        .find(|f| f.name == name)
        .unwrap_or(&FORMATS[0])
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum UpdateMode {
    #[default]
    Add,
    Update,
    Fresh,
    Sync,
}

impl UpdateMode {
    pub const ALL: [(UpdateMode, &'static str); 4] = [
        (UpdateMode::Add, "Add and replace files"),
        (UpdateMode::Update, "Update and add files"),
        (UpdateMode::Fresh, "Freshen existing files"),
        (UpdateMode::Sync, "Synchronize files"),
    ];
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum PathMode {
    #[default]
    Relative,
    Full,
    Absolute,
}

impl PathMode {
    pub const ALL: [(PathMode, &'static str); 3] = [
        (PathMode::Relative, "Relative pathnames"),
        (PathMode::Full, "Full pathnames"),
        (PathMode::Absolute, "Absolute pathnames"),
    ];
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Solid {
    #[default]
    Auto,
    Off,
    /// Block of 2^n bytes.
    Block(u32),
    Full,
}

/// `None` means "let the engine choose".
#[derive(Clone, Debug, Default)]
pub struct Options {
    pub format: String,
    pub level: u32,
    pub method: Option<String>,
    pub dict: Option<u64>,
    pub word: Option<u32>,
    pub solid: Solid,
    pub threads: Option<u32>,
    /// Memory limit such as `80%` or `4g`.
    pub mem_limit: Option<String>,
    pub volumes: String,
    pub parameters: String,
    pub update: UpdateMode,
    pub path_mode: PathMode,
    pub sfx: bool,
    pub shared: bool,
    pub delete_after: bool,
    pub password: String,
    pub encryption: String,
    pub encrypt_names: bool,
    pub symlinks: bool,
    pub hardlinks: bool,
    /// Timestamp precision; `None` is the format default.
    pub time_precision: Option<u32>,
    pub mtime: Option<bool>,
    pub ctime: Option<bool>,
    pub atime: Option<bool>,
    pub set_arc_mtime: bool,
    pub preserve_atime: bool,
}

impl Options {
    pub fn new(format_name: &str) -> Options {
        Options {
            format: format_name.to_string(),
            level: 5,
            ..Options::default()
        }
    }

    pub fn method_or_default(&self) -> &str {
        match &self.method {
            Some(m) => m,
            None => format(&self.format).methods.first().copied().unwrap_or(""),
        }
    }

    pub fn default_dict(&self) -> Option<u64> {
        let l = self.level;
        Some(match self.method_or_default() {
            "LZMA" | "LZMA2" => {
                if l <= 4 {
                    1 << (l * 2 + 16)
                } else if l <= 8 {
                    1 << (l + 20)
                } else {
                    1 << 28
                }
            }
            "PPMd" if self.format == "7z" => {
                if l >= 9 {
                    192 * MB
                } else if l >= 7 {
                    64 * MB
                } else if l >= 5 {
                    16 * MB
                } else {
                    4 * MB
                }
            }
            "PPMd" => MB << l.min(8),
            "Deflate" => 32 << 10,
            "Deflate64" => 64 << 10,
            "BZip2" => {
                if l >= 5 {
                    900_000
                } else if l >= 3 {
                    500_000
                } else {
                    100_000
                }
            }
            _ => return None,
        })
    }

    pub fn dict_choices(&self) -> Vec<u64> {
        let mut v = Vec::new();
        match self.method_or_default() {
            "LZMA" | "LZMA2" => {
                v.extend([64 << 10, 256 << 10, MB]);
                // 2, 3, 4, 6, 8, 12 ... MB up to the 3840 MB limit.
                for i in 40u32..=62 {
                    let d = ((2 + (i & 1) as u64) << (i / 2)).min(15 << 28);
                    v.push(d);
                }
            }
            "PPMd" if self.format == "7z" => v.extend((16..=30).map(|i| 1u64 << i)),
            "PPMd" => v.extend((20..=28).map(|i| 1u64 << i)),
            "BZip2" => v.extend((1..=9).map(|i| i * 100_000)),
            "Deflate" => v.push(32 << 10),
            "Deflate64" => v.push(64 << 10),
            _ => {}
        }
        v.dedup();
        v
    }

    pub fn default_word(&self) -> Option<u32> {
        let l = self.level;
        Some(match self.method_or_default() {
            "LZMA" | "LZMA2" => {
                if l < 7 {
                    32
                } else {
                    64
                }
            }
            "Deflate" | "Deflate64" => {
                if l >= 9 {
                    128
                } else if l >= 7 {
                    64
                } else {
                    32
                }
            }
            "PPMd" if self.format == "7z" => {
                if l >= 9 {
                    32
                } else if l >= 7 {
                    16
                } else if l >= 5 {
                    6
                } else {
                    4
                }
            }
            "PPMd" => l + 3,
            _ => return None,
        })
    }

    pub fn word_choices(&self) -> Vec<u32> {
        match self.method_or_default() {
            m @ ("LZMA" | "LZMA2" | "Deflate" | "Deflate64") => {
                let top = match m {
                    "Deflate" => 258,
                    "Deflate64" => 257,
                    _ => 273,
                };
                (4u32..16)
                    .map(|i| {
                        let o = (2 + (i & 1)) << (i / 2);
                        if o > 256 { top } else { o }
                    })
                    .collect()
            }
            "PPMd" if self.format == "7z" => {
                vec![2, 3, 4, 5, 6, 7, 8, 10, 12, 14, 16, 20, 24, 28, 32]
            }
            "PPMd" => (2..=16).collect(),
            _ => Vec::new(),
        }
    }

    fn chunk_size(dict: u64) -> u64 {
        (dict << 2).clamp(1 << 20, 1 << 28).max(dict)
    }

    pub fn default_solid_block(&self) -> u64 {
        let dict = self.dict.or_else(|| self.default_dict()).unwrap_or(1 << 25);
        let cs = Self::chunk_size(dict);
        if self.format != "7z" {
            return cs;
        }
        let (size, max) = if self.method_or_default() == "LZMA2" {
            (cs << 6, 1u64 << 34)
        } else {
            (dict << 7, 1 << 32)
        };
        size.clamp(1 << 24, max)
    }

    fn max_method_threads(&self) -> u32 {
        match (self.format.as_str(), self.method_or_default()) {
            ("zip", _) => 128,
            ("xz", _) | (_, "LZMA2") => 512,
            (_, "LZMA") => 2,
            (_, "BZip2") => 64,
            _ => 1,
        }
    }

    pub fn default_threads(&self, cpus: u32) -> u32 {
        cpus.min(self.max_method_threads())
    }

    pub fn max_threads(&self, cpus: u32) -> u32 {
        (cpus * 2).min(self.max_method_threads())
    }

    /// (memory to compress, memory to decompress) in bytes.
    pub fn memory_usage(&self, cpus: u32) -> (u64, u64) {
        if self.level == 0 {
            return (MB, MB);
        }
        let fmt = format(&self.format);
        let level = self.level;
        let threads = self.threads.unwrap_or_else(|| self.default_threads(cpus)) as u64;
        let dict = self.dict.or_else(|| self.default_dict()).unwrap_or(0);
        let mut size = 0;
        if fmt.name == "7z" && level >= 9 {
            size += (12 << 20) * 2 + (5 << 20);
        }
        let method = self.method_or_default();
        let mut zip_threads = 1;
        if fmt.name == "zip" {
            let sub = if method == "LZMA" && threads > 1 && level >= 5 {
                2
            } else {
                1
            };
            zip_threads = threads / sub;
            if zip_threads > 1 {
                size += zip_threads * (8 << 23);
            } else {
                zip_threads = 1;
            }
        }
        match method {
            "LZMA" | "LZMA2" => {
                let dict = dict.min(15 << 28);
                let mut hs = (dict as u32).wrapping_sub(1);
                for s in [1, 2, 4, 8] {
                    hs |= hs >> s;
                }
                hs >>= 1;
                if hs >= 1 << 24 {
                    hs >>= 1;
                }
                hs |= (1 << 16) - 1;
                if level < 5 {
                    hs |= (256 << 10) - 1;
                }
                let mut one = (hs as u64 + 1) * 4 + dict * 4 + 2 * MB;
                if level >= 5 {
                    one += dict * 4;
                }
                let mut per_block = 1;
                if threads > 1 && level >= 5 {
                    one += 6 * MB;
                    per_block = 2;
                }
                let mut blocks = (threads / per_block).max(1);
                let mut chunk = 0;
                if method != "LZMA" && blocks != 1 {
                    chunk = Self::chunk_size(dict);
                    if fmt.name == "xz" {
                        match self.solid {
                            Solid::Full => {
                                blocks = 1;
                                chunk = 0;
                            }
                            Solid::Block(n) => chunk = 1 << n,
                            _ => {}
                        }
                    }
                }
                if chunk == 0 {
                    let mut block = dict + (1 << 16) + if per_block > 1 { MB } else { 0 };
                    block += block >> if block < (1 << 30) { 1 } else { 2 };
                    block = block.min(u32::MAX as u64 - (1 << 16) + 1);
                    size += blocks * (one + block);
                } else {
                    size += blocks * (one + chunk);
                    let packed = blocks + blocks / 8 + 1;
                    let extra = [1u64 << 26, 1 << 24, 1 << 22]
                        .iter()
                        .filter(|t| chunk < **t);
                    size += (packed + extra.count() as u64) * chunk;
                }
                (size, dict + 2 * MB)
            }
            "PPMd" if fmt.name == "zip" => (size + (dict + 2 * MB) * threads, dict + 2 * MB),
            "PPMd" => (size + dict + 2 * MB, dict + 2 * MB),
            "Deflate" | "Deflate64" => (size + (4 << 20) * zip_threads, 2 * MB),
            "BZip2" => (size + 10 * MB * threads, 7 * MB),
            _ => (MB, MB),
        }
    }

    /// Checks the combination before running.
    pub fn validate(&self, num_inputs: usize, has_dir: bool) -> Result<(), String> {
        let fmt = format(&self.format);
        if fmt.single && (num_inputs != 1 || has_dir) {
            return Err(format!("{} can store a single file only", fmt.name));
        }
        if !self.volumes.trim().is_empty() && crate::fsx::parse_volumes(&self.volumes).is_none() {
            return Err("Incorrect volume size".into());
        }
        if self.password.contains(['\n', '\r']) {
            return Err("Passwords cannot contain line breaks".into());
        }
        if self.format == "zip"
            && self.password.chars().count() > 99
            && self.encryption == "AES-256"
        {
            return Err("Password is too long".into());
        }
        Ok(())
    }

    /// Builds the engine command that adds `names` (relative to `cwd`).
    /// The caller supplies the password on the engine's prompt.
    pub fn command(&self, archive: &Path, cwd: &Path, list_arg: std::ffi::OsString) -> Cmd {
        let fmt = format(&self.format);
        let update = !matches!(self.update, UpdateMode::Add);
        let mut c = Cmd::new(if update { "u" } else { "a" });
        c.cwd = Some(cwd.to_path_buf());
        c.arg(format!("-t{}", fmt.name)).arg("-bb1");
        match self.update {
            UpdateMode::Add | UpdateMode::Update => {}
            UpdateMode::Fresh => {
                c.arg("-up1q1r0x1y2z1w2");
            }
            UpdateMode::Sync => {
                c.arg("-up1q0r2x1y2z1w2");
            }
        }
        if fmt.levels.len() > 1 {
            c.arg(format!("-mx={}", self.level));
        }
        // The method and its parameters are one value: `PPMd:mem=64m:o=8`.
        let method = self.method_or_default();
        let ppmd = method == "PPMd";
        let mut params = Vec::new();
        // Deflate has a fixed dictionary that the engine will not accept.
        if let Some(d) = self.dict.filter(|_| !method.starts_with("Deflate")) {
            params.push(format!("{}={d}b", if ppmd { "mem" } else { "d" }));
        }
        if let Some(w) = self.word {
            params.push(format!("{}={w}", if ppmd { "o" } else { "fb" }));
        }
        match fmt.name {
            "7z" | "zip" if self.method.is_some() || !params.is_empty() => {
                let key = if fmt.name == "7z" { "0" } else { "m" };
                let spec = std::iter::once(method.to_string())
                    .chain(params)
                    .collect::<Vec<_>>()
                    .join(":");
                c.arg(format!("-m{key}={spec}"));
            }
            "tar" => {
                if let Some(m) = &self.method {
                    c.arg(format!("-mm={m}"));
                }
            }
            "gzip" | "bzip2" | "xz" => {
                for p in params {
                    c.arg(format!("-m{p}"));
                }
            }
            _ => {}
        }
        if fmt.solid {
            match self.solid {
                Solid::Auto => {}
                Solid::Off => {
                    c.arg("-ms=off");
                }
                Solid::Full => {
                    c.arg("-ms=on");
                }
                Solid::Block(n) => {
                    c.arg(format!("-ms={}b", 1u64 << n));
                }
            }
        }
        if let (true, Some(t)) = (fmt.threads, self.threads) {
            c.arg(format!("-mmt={t}"));
        }
        if let (true, Some(m)) = (fmt.mem_use, &self.mem_limit) {
            // "80%" is written p80; absolute sizes pass through.
            let value = match m.strip_suffix('%') {
                Some(p) => format!("p{p}"),
                None => m.clone(),
            };
            c.arg(format!("-mmemuse={value}"));
        }
        if let Some(sizes) = crate::fsx::parse_volumes(&self.volumes) {
            for s in sizes {
                c.arg(format!("-v{s}b"));
            }
        }
        if fmt.sfx
            && self.sfx
            && let Some(module) = crate::engine::find_resource("7zCon.sfx")
        {
            c.path_arg("-sfx", &module);
        }
        if self.shared {
            c.arg("-ssw");
        }
        if self.delete_after {
            c.arg("-sdel");
        }
        if fmt.encrypt && !self.password.is_empty() {
            c.arg("-p");
            if fmt.name == "zip" && !self.encryption.is_empty() {
                c.arg(format!("-mem={}", self.encryption.replace('-', "")));
            }
            if fmt.encrypt_names && self.encrypt_names {
                c.arg("-mhe=on");
            }
        }
        if self.symlinks {
            c.arg("-snl");
        }
        if self.hardlinks {
            c.arg("-snh");
        }
        if let Some(p) = self
            .time_precision
            .filter(|_| matches!(fmt.name, "zip" | "tar"))
        {
            c.arg(format!("-mtp={p}"));
        }
        let on = |b: bool| if b { "on" } else { "off" };
        if let Some(v) = self.mtime {
            c.arg(format!("-mtm={}", on(v)));
        }
        if let Some(v) = self.ctime {
            c.arg(format!("-mtc={}", on(v)));
        }
        if let Some(v) = self.atime {
            c.arg(format!("-mta={}", on(v)));
        }
        if self.set_arc_mtime {
            c.arg("-stl");
        }
        if self.preserve_atime {
            c.arg("-ssp");
        }
        match self.path_mode {
            PathMode::Relative => {}
            PathMode::Full => {
                c.arg("-spf2");
            }
            PathMode::Absolute => {
                c.arg("-spf");
            }
        }
        for p in self.parameters.split_whitespace() {
            // Accept both "x=9" and "-mx=9" forms.
            c.arg(if p.starts_with('-') {
                p.to_string()
            } else {
                format!("-m{p}")
            });
        }
        c.arg("-spd")
            .arg(list_arg)
            .arg("--")
            .arg(archive.as_os_str());
        c
    }

    /// The file the engine actually creates for `archive`.
    pub fn output_path(&self, archive: &Path) -> PathBuf {
        if crate::fsx::parse_volumes(&self.volumes).is_some() {
            let mut s = archive.as_os_str().to_owned();
            s.push(".001");
            s.into()
        } else {
            archive.to_path_buf()
        }
    }
}

/// `8 MB`, `64 KB`, `4 GB`, or bytes.
pub fn size_label(v: u64) -> String {
    for (shift, unit) in [(30, "GB"), (20, "MB"), (10, "KB")] {
        let u = 1u64 << shift;
        if v >= u && v.is_multiple_of(u) {
            return format!("{} {unit}", v / u);
        }
    }
    if v >= MB {
        format!("{} MB", v / MB)
    } else {
        format!("{v} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_7zip() {
        let mut o = Options::new("7z");
        assert_eq!(o.default_dict(), Some(32 * MB));
        assert_eq!(o.default_word(), Some(32));
        o.level = 9;
        assert_eq!(o.default_dict(), Some(256 * MB));
        assert_eq!(o.default_word(), Some(64));
        assert_eq!(*o.word_choices().last().unwrap(), 273);
        assert_eq!(*o.dict_choices().last().unwrap(), 15 << 28);
    }

    #[test]
    fn single_file_formats_reject_folders() {
        assert!(Options::new("gzip").validate(1, true).is_err());
        assert!(Options::new("gzip").validate(1, false).is_ok());
        assert!(Options::new("7z").validate(5, true).is_ok());
    }
}
