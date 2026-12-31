//! End-to-end tests against the real engine.
//! Run `scripts/build-engine.sh` first.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyzip::compress::{Options, UpdateMode};
use anyzip::engine::{Listing, parse_listing};
use anyzip::fsx::{self, OverwriteMode, Quarantine};
use anyzip::job::{Job, Output, OverwriteAnswer, Prompt, Reply, Worker};
use anyzip::ops::{self, Compress, Extract};

fn run(
    password: Option<&str>,
    f: impl FnOnce(&mut Worker) -> anyhow::Result<Output> + Send + 'static,
) -> anyhow::Result<Output> {
    Job::spawn("test", Arc::new(|| {}), password.map(String::from), f).wait(|p| match p {
        Prompt::Password => Reply::Password(None),
        Prompt::Overwrite { .. } => Reply::Overwrite(OverwriteAnswer::AutoRename),
    })
}

fn unit(r: anyhow::Result<()>) -> anyhow::Result<Output> {
    r.map(|()| Output::default())
}

fn sample() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("in");
    fs::create_dir_all(root.join("src/sub")).unwrap();
    fs::write(root.join("src/a.txt"), "hello\n").unwrap();
    fs::write(root.join("src/sub/b ü [x].txt"), "data".repeat(5000)).unwrap();
    fs::write(root.join("src/-switch"), "dash").unwrap();
    (tmp, root)
}

fn make(root: &Path, archive: &Path, options: Options) {
    let job = Compress {
        options,
        archive: archive.to_path_buf(),
        cwd: root.to_path_buf(),
        names: vec!["src".into()],
        working_dir: None,
    };
    run(None, move |w| unit(job.run(w))).unwrap();
}

fn list(archive: &Path, password: Option<&str>) -> anyhow::Result<Listing> {
    let a = archive.to_path_buf();
    run(password, move |w| ops::list(w, &a, "")).map(|o| parse_listing(&o.text))
}

fn extract(archive: &Path, spec: Extract, password: Option<&str>) -> anyhow::Result<()> {
    let a = archive.to_path_buf();
    run(password, move |w| unit(spec.run(w, &a))).map(|_| ())
}

fn names(l: &Listing) -> Vec<String> {
    let mut v: Vec<String> = l.items.iter().map(|i| i.path.clone()).collect();
    v.sort();
    v
}

#[test]
fn round_trip_every_folder_format() {
    let (tmp, root) = sample();
    for format in ["7z", "zip", "tar", "wim"] {
        let archive = tmp.path().join(format!("t.{format}"));
        make(&root, &archive, Options::new(format));
        let l = list(&archive, None).unwrap();
        assert!(
            names(&l).contains(&"src/sub/b ü [x].txt".to_string()),
            "{format}: {l:?}"
        );
        let out = tmp.path().join(format!("out-{format}"));
        extract(
            &archive,
            Extract {
                dest: out.clone(),
                ..Default::default()
            },
            None,
        )
        .unwrap();
        assert_eq!(fs::read_to_string(out.join("src/-switch")).unwrap(), "dash");
    }
}

#[test]
fn single_file_formats() {
    let (tmp, root) = sample();
    for format in ["gzip", "bzip2", "xz"] {
        let archive = tmp.path().join(format!("a.txt.{format}"));
        let job = Compress {
            options: Options::new(format),
            archive: archive.clone(),
            cwd: root.join("src"),
            names: vec!["a.txt".into()],
            working_dir: None,
        };
        run(None, move |w| unit(job.run(w))).unwrap();
        assert_eq!(list(&archive, None).unwrap().items.len(), 1, "{format}");
    }
}

#[test]
fn every_7z_method_and_option() {
    let (tmp, root) = sample();
    for (i, method) in [
        "LZMA2",
        "LZMA",
        "PPMd",
        "BZip2",
        "Deflate",
        "Deflate64",
        "Copy",
    ]
    .iter()
    .enumerate()
    {
        let mut o = Options::new("7z");
        o.method = Some(method.to_string());
        o.dict = o
            .dict_choices()
            .first()
            .copied()
            .filter(|_| *method != "Copy");
        o.word = o.word_choices().first().copied();
        o.threads = Some(2);
        o.mem_limit = Some("50%".into());
        o.solid = anyzip::compress::Solid::Block(24);
        o.symlinks = true;
        o.mtime = Some(true);
        o.ctime = Some(true);
        o.set_arc_mtime = true;
        let archive = tmp.path().join(format!("{i}.7z"));
        make(&root, &archive, o);
        assert!(!list(&archive, None).unwrap().items.is_empty(), "{method}");
    }
}

#[test]
fn encryption_and_passwords() {
    let (tmp, root) = sample();
    for (format, names_hidden) in [("7z", true), ("zip", false)] {
        let archive = tmp.path().join(format!("e.{format}"));
        let mut o = Options::new(format);
        o.password = "p w$".into();
        o.encrypt_names = names_hidden;
        o.encryption = "AES-256".into();
        make(&root, &archive, o);
        if names_hidden {
            assert!(list(&archive, None).is_err());
        }
        assert!(list(&archive, Some("p w$")).is_ok());
        let out = tmp.path().join(format!("out-{format}"));
        let spec = Extract {
            dest: out.clone(),
            ..Default::default()
        };
        assert!(extract(&archive, spec.clone(), Some("wrong")).is_err());
        let spec = Extract {
            overwrite: OverwriteMode::Overwrite,
            ..spec
        };
        extract(&archive, spec, Some("p w$")).unwrap();
        assert_eq!(
            fs::read_to_string(out.join("src/a.txt")).unwrap(),
            "hello\n"
        );
    }
}

#[test]
fn overwrite_prompt_and_partial_extract() {
    let (tmp, root) = sample();
    let archive = tmp.path().join("t.7z");
    make(&root, &archive, Options::new("7z"));
    let out = tmp.path().join("out");
    let spec = Extract {
        dest: out.clone(),
        items: vec!["src/a.txt".into()],
        prefix: "src".into(),
        ..Default::default()
    };
    extract(&archive, spec.clone(), None).unwrap();
    // The second run asks; the test answers "auto rename".
    extract(&archive, spec, None).unwrap();
    assert!(out.join("a.txt").is_file() && out.join("a_1.txt").is_file());
    assert!(!out.join("src").exists());

    // The same through the engine's own prompt.
    let full = Extract {
        dest: out.clone(),
        ..Default::default()
    };
    extract(&archive, full.clone(), None).unwrap();
    extract(&archive, full, None).unwrap();
    assert!(out.join("src/a_1.txt").is_file());
}

#[test]
fn eliminate_duplicate_root_and_quarantine() {
    let (tmp, root) = sample();
    let archive = tmp.path().join("src.7z");
    make(&root, &archive, Options::new("7z"));
    xattr::set(&archive, fsx::QUARANTINE, b"0081;0;test;").unwrap();
    let out = tmp.path().join("src");
    let spec = Extract {
        dest: out.clone(),
        eliminate_dup: true,
        quarantine: Quarantine::All,
        ..Default::default()
    };
    extract(&archive, spec, None).unwrap();
    assert!(out.join("a.txt").is_file());
    assert!(
        xattr::get(out.join("a.txt"), fsx::QUARANTINE)
            .unwrap()
            .is_some()
    );
    // No staging folder is left behind.
    assert!(fs::read_dir(&out).unwrap().all(|e| {
        !e.unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(fsx::TEMP_PREFIX)
    }));
}

#[test]
fn modify_archive() {
    let (tmp, root) = sample();
    let archive = tmp.path().join("t.7z");
    make(&root, &archive, Options::new("7z"));
    let extra = tmp.path().join("new file.txt");
    fs::write(&extra, "new").unwrap();

    let (a, e) = (archive.clone(), extra.clone());
    run(None, move |w| {
        unit(ops::add_to_archive(w, &a, "src/sub", &[e]))
    })
    .unwrap();
    assert!(names(&list(&archive, None).unwrap()).contains(&"src/sub/new file.txt".into()));

    let a = archive.clone();
    run(None, move |w| {
        unit(ops::create_in_archive(w, &a, "src", "made", true))
    })
    .unwrap();
    assert!(names(&list(&archive, None).unwrap()).contains(&"src/made".into()));

    let a = archive.clone();
    let pair = ("src/sub".to_string(), "src/renamed".to_string());
    run(None, move |w| unit(ops::rename_in_archive(w, &a, &[pair]))).unwrap();
    let n = names(&list(&archive, None).unwrap());
    assert!(n.contains(&"src/renamed/new file.txt".into()), "{n:?}");

    let a = archive.clone();
    run(None, move |w| {
        unit(ops::delete_in_archive(w, &a, &["src/renamed".into()]))
    })
    .unwrap();
    let n = names(&list(&archive, None).unwrap());
    assert!(!n.iter().any(|p| p.starts_with("src/renamed")), "{n:?}");
}

#[test]
fn update_modes() {
    let (tmp, root) = sample();
    let archive = tmp.path().join("t.7z");
    make(&root, &archive, Options::new("7z"));
    fs::remove_file(root.join("src/a.txt")).unwrap();
    fs::write(root.join("src/c.txt"), "c").unwrap();
    let mut o = Options::new("7z");
    o.update = UpdateMode::Fresh;
    make(&root, &archive, o.clone());
    let n = names(&list(&archive, None).unwrap());
    assert!(
        n.contains(&"src/a.txt".into()) && !n.contains(&"src/c.txt".into()),
        "{n:?}"
    );
    o.update = UpdateMode::Sync;
    make(&root, &archive, o);
    let n = names(&list(&archive, None).unwrap());
    assert!(
        !n.contains(&"src/a.txt".into()) && n.contains(&"src/c.txt".into()),
        "{n:?}"
    );
}

#[test]
fn volumes_sfx_and_split() {
    let (tmp, root) = sample();
    let mut o = Options::new("7z");
    o.volumes = "100b".into();
    o.level = 0;
    let archive = tmp.path().join("v.7z");
    make(&root, &archive, o.clone());
    let first = o.output_path(&archive);
    assert!(first.is_file());
    assert!(!list(&first, None).unwrap().items.is_empty());

    let mut o = Options::new("7z");
    o.sfx = true;
    let sfx = tmp.path().join("self");
    make(&root, &sfx, o);
    let out = tmp.path().join("sfx-out");
    let status = std::process::Command::new(&sfx)
        .arg("x")
        .arg(format!("-o{}", out.display()))
        .output()
        .unwrap();
    assert!(status.status.success(), "{status:?}");
    assert!(out.join("src/a.txt").is_file());

    let file = root.join("src/sub/b ü [x].txt");
    let parts = tmp.path().join("parts");
    let (f, p) = (file.clone(), parts.clone());
    run(None, move |w| unit(fsx::split(w, &f, &p, &[7000]))).unwrap();
    let combined = tmp.path().join("combined");
    let (p, c) = (parts.join("b ü [x].txt.001"), combined.clone());
    run(None, move |w| unit(fsx::combine(w, &p, &c).map(|_| ()))).unwrap();
    assert_eq!(
        fs::read(combined.join("b ü [x].txt")).unwrap(),
        fs::read(file).unwrap()
    );
}

#[test]
fn checksums_test_and_benchmark() {
    let (tmp, root) = sample();
    let r = root.clone();
    let out = run(None, move |w| {
        ops::checksum(w, "SHA256", None, &r, &["src/a.txt".into()])
    })
    .unwrap();
    assert!(
        out.text
            .contains("5891b5b522d5df086d0ff0b110fbd9d21bb4fc7163af34d08286a2e846f6be03"),
        "{}",
        out.text
    );

    let hash = tmp.path().join("a.sha256");
    let (r, h) = (root.join("src"), hash.clone());
    run(None, move |w| {
        unit(ops::write_hash_file(w, "SHA256", &r, &["a.txt".into()], &h))
    })
    .unwrap();
    fs::copy(root.join("src/a.txt"), tmp.path().join("a.txt")).unwrap();
    let h = hash.clone();
    run(None, move |w| ops::test_hash_file(w, &h)).unwrap();

    let archive = tmp.path().join("t.7z");
    make(&root, &archive, Options::new("7z"));
    let a = archive.clone();
    run(None, move |w| ops::test(w, &[a], &[])).unwrap();

    let job = Job::spawn("bench", Arc::new(|| {}), None, |w| {
        ops::benchmark(w, 18, 2, 1)
    });
    let out = job.wait(|_| Reply::Password(None)).unwrap();
    // The same rows were published while it ran.
    assert!(!ops::parse_bench(&job.lock().output).rows.is_empty());
    let report = ops::parse_bench(&out.text);
    assert!(
        !report.rows.is_empty() && report.total.is_some(),
        "{}",
        out.text
    );
}

#[test]
fn copy_and_move_with_conflicts() {
    let (tmp, root) = sample();
    let dest = tmp.path().join("dest");
    fs::create_dir_all(dest.join("src")).unwrap();
    fs::write(dest.join("src/a.txt"), "old").unwrap();
    let pairs = vec![(root.join("src"), dest.join("src"))];
    run(None, move |w| {
        let mut t = fsx::Transfer {
            worker: w,
            mode: OverwriteMode::Ask,
            moving: false,
        };
        unit(t.run(&pairs))
    })
    .unwrap();
    assert_eq!(fs::read_to_string(dest.join("src/a.txt")).unwrap(), "old");
    assert_eq!(
        fs::read_to_string(dest.join("src/a_1.txt")).unwrap(),
        "hello\n"
    );

    // Copying a folder into itself is refused.
    let pairs = vec![(root.join("src"), root.join("src/sub/src"))];
    let result = run(None, move |w| {
        let mut t = fsx::Transfer {
            worker: w,
            mode: OverwriteMode::Ask,
            moving: false,
        };
        unit(t.run(&pairs))
    });
    assert!(result.is_err());
}

#[test]
fn cancel_leaves_no_partial_archive() {
    let tmp = tempfile::tempdir().unwrap();
    // Incompressible enough to still be running when cancelled.
    let mut x = 0x2545_f491_4f6c_dd1du64;
    let data: Vec<u8> = (0..64 << 20)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x as u8
        })
        .collect();
    fs::write(tmp.path().join("big.bin"), data).unwrap();
    let archive = tmp.path().join("big.7z");
    let compress = Compress {
        options: Options::new("7z"),
        archive: archive.clone(),
        cwd: tmp.path().to_path_buf(),
        names: vec!["big.bin".into()],
        working_dir: None,
    };
    let job = Job::spawn("cancel", Arc::new(|| {}), None, move |w| {
        unit(compress.run(w))
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !archive.exists() {
        assert!(
            std::time::Instant::now() < deadline,
            "engine never started writing"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    job.cancel();
    assert!(job.wait(|_| Reply::Password(None)).is_err());
    assert!(!archive.exists());
}

#[test]
fn additions_to_encrypted_archives_stay_encrypted() {
    for (format, encrypt_names) in [("7z", false), ("7z", true), ("zip", false)] {
        let (tmp, root) = sample();
        let archive = tmp.path().join(format!("e.{format}"));
        let mut options = Options::new(format);
        options.password = "secret".into();
        options.encrypt_names = encrypt_names;
        if format == "zip" {
            options.encryption = "AES-256".into();
        }
        make(&root, &archive, options);
        // Replaces an existing file, as saving an edited one does.
        let edited = tmp.path().join("a.txt");
        fs::write(&edited, "edited\n").unwrap();

        // The first answer is wrong and must not be used for the new entry.
        let (a, e) = (archive.clone(), edited.clone());
        let mut answers = ["wrong", "secret"].into_iter();
        Job::spawn("add", Arc::new(|| {}), None, move |w| {
            unit(ops::add_to_archive(w, &a, "src", &[e]))
        })
        .wait(move |_| Reply::Password(answers.next().map(String::from)))
        .unwrap();

        let l = list(&archive, Some("secret")).unwrap();
        for item in l.items.iter().filter(|i| !i.is_dir) {
            assert_eq!(item.prop("Encrypted"), "+", "{format}: {}", item.path);
            if format == "zip" {
                assert!(item.prop("Method").contains("AES-256"), "{item:?}");
            }
        }
        assert_eq!(list(&archive, None).is_err(), encrypt_names);
        let out = tmp.path().join("out");
        let spec = Extract {
            dest: out.clone(),
            ..Default::default()
        };
        extract(&archive, spec, Some("secret")).unwrap();
        assert_eq!(
            fs::read_to_string(out.join("src/a.txt")).unwrap(),
            "edited\n"
        );

        // Cancelling the password prompt leaves the archive alone.
        let before = fs::read(&archive).unwrap();
        let a = archive.clone();
        assert!(
            run(None, move |w| unit(ops::add_to_archive(
                w,
                &a,
                "",
                &[edited]
            )))
            .is_err()
        );
        assert_eq!(fs::read(&archive).unwrap(), before);
    }
}

#[test]
fn changes_reach_the_outer_archives() {
    let (tmp, root) = sample();
    // outer.zip > deep/middle.7z > inner.zip > src/...
    let inner = tmp.path().join("inner.zip");
    make(&root, &inner, Options::new("zip"));
    let middle = tmp.path().join("middle.7z");
    let outer = tmp.path().join("outer.zip");
    let (m, i) = (middle.clone(), inner.clone());
    make(&root, &middle, Options::new("7z"));
    run(None, move |w| unit(ops::add_to_archive(w, &m, "", &[i]))).unwrap();
    make(&root, &outer, Options::new("zip"));
    let (o, m) = (outer.clone(), middle.clone());
    run(None, move |w| {
        unit(ops::add_to_archive(w, &o, "deep", &[m]))
    })
    .unwrap();

    let new = tmp.path().join("new.txt");
    fs::write(&new, "new").unwrap();
    let chain = vec![
        ops::Enclosing {
            archive: middle.clone(),
            folder: String::new(),
            password: None,
            file: inner.clone(),
        },
        ops::Enclosing {
            archive: outer.clone(),
            folder: "deep".into(),
            password: None,
            file: middle.clone(),
        },
    ];
    let a = inner.clone();
    run(None, move |w| {
        ops::add_to_archive(w, &a, "src", &[new])?;
        unit(ops::store_in_enclosing(w, &chain))
    })
    .unwrap();

    // Read back from the outermost archive only.
    let take = |archive: &Path, item: &str, dir: &str| {
        let out = tmp.path().join(dir);
        let spec = Extract {
            dest: out.clone(),
            items: vec![item.into()],
            ..Default::default()
        };
        extract(archive, spec, None).unwrap();
        out.join(item)
    };
    let m = take(&outer, "deep/middle.7z", "x1");
    let i = take(&m, "inner.zip", "x2");
    assert_eq!(
        fs::read_to_string(take(&i, "src/new.txt", "x3")).unwrap(),
        "new"
    );

    // A vanished archive is an error, not a new archive.
    let gone = tmp.path().join("gone.7z");
    let g = gone.clone();
    let source = root.join("src/a.txt");
    assert!(
        run(None, move |w| unit(ops::add_to_archive(
            w,
            &g,
            "",
            &[source]
        )))
        .is_err()
    );
    assert!(!gone.exists());
}
