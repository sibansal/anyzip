<p align="center">
  <img src="packaging/icon.png" alt="AnyZip icon" width="128" height="128">
</p>

<h1 align="center">AnyZip</h1>

<p align="center">
  <a href="https://github.com/sibansal/anyzip/releases"><img src="https://img.shields.io/github/v/release/sibansal/anyzip?include_prereleases" alt="Newest release"></a>
  <img src="https://img.shields.io/badge/platform-macOS%20arm64-black" alt="Platform: macOS arm64">
</p>

A file archiver for macOS, modelled on the 7-Zip File Manager for Windows. The app and its interface are written in Rust. Compression and extraction are done by 7-Zip's own command-line engine (`7zz`, C++), built from the official source and bundled with the app.

![AnyZip showing a folder of files and archives](docs/screenshots/main.png)

## Screenshots

| Add to Archive | Inside an archive |
|---|---|
| ![Add to Archive dialog with compression and encryption settings](docs/screenshots/add.png) | ![Browsing the folders inside a 7z archive](docs/screenshots/inside.png) |

**Two panels**

![Two file panels side by side](docs/screenshots/two.png)

## Install

AnyZip is in beta: the current release is [v0.1.0](https://github.com/sibansal/anyzip/releases/tag/v0.1.0). For Apple silicon Macs with macOS 11 or later:

```sh
curl -fsSL https://raw.githubusercontent.com/sibansal/anyzip/main/scripts/install.sh | ANYZIP_VERSION=0.1.0 bash
```

This downloads that release, checks its SHA-256 checksum and installs `AnyZip.app` into `/Applications`. The app is not notarized, so the installer removes the quarantine attribute that would make macOS block it.

You can also download the `.dmg` from [Releases](https://github.com/sibansal/anyzip/releases). macOS will then block the first launch until you allow it in **System Settings › Privacy & Security**.

## Build

Requirements: macOS, the Xcode Command Line Tools and a recent stable Rust. Developed with Rust 1.101 on Apple silicon.

```sh
./scripts/bundle.sh                    # builds dist/AnyZip.app
WITH_LANGUAGES=1 ./scripts/bundle.sh   # also includes 7-Zip's interface translations
open dist/AnyZip.app
```

The first build clones 7-Zip 26.07 and checks that it is the expected commit. Set `SEVENZIP_SRC` to use an existing checkout.

`WITH_LANGUAGES=1` downloads the official Windows installer from 7-zip.org, verifies its checksum and takes the `Lang` folder from it.

`ARCHS="arm64 x64"` is meant to produce a universal app. It needs both Rust targets installed and has not been tested.

## Release

```sh
./scripts/release.sh 0.2.0     # set the version and build the release files
git commit -am "chore: release 0.2.0"
./scripts/release.sh --publish # build again, then push main and the tag
```

The script runs the tests and writes a `.dmg`, a `.zip` and `SHA256SUMS.txt` to `dist/`. Pushing a `v*` tag starts the [Release workflow](.github/workflows/release.yml), which builds the same files and attaches them to a GitHub release.

For a beta, mark the release as a pre-release on GitHub and check its description, then update the version in the [Install](#install) section. GitHub leaves pre-releases out of "latest", so the installer needs `ANYZIP_VERSION` to find one.

## Develop

```sh
./scripts/build-engine.sh   # once; the tests and debug builds need the engine
cargo run
cargo test
cargo clippy --all-targets
```

| Path | Contents |
| --- | --- |
| `src/engine.rs` | Runs `7zz`: arguments, progress, prompts, listings |
| `src/compress.rs` | Formats, methods, levels and memory estimates |
| `src/ops.rs` | Archive operations |
| `src/fsx.rs` | Copy, move, split, combine, links, comments, quarantine |
| `src/job.rs` | Background jobs with pause, cancel and prompts |
| `src/mac.rs` | Finder and LaunchServices integration |
| `src/ui/` | Window, menus and dialogs |
| `tests/engine.rs` | End-to-end tests against the real engine |

Two environment variables help when testing: `ANYZIP_ENGINE_DIR` points to another engine, and `ANYZIP_DATA_DIR` moves the settings away from `~/Library/Application Support/AnyZip`.

## Features

- **File manager:** one or two panels, four view modes, flat view, browsing inside archives, favorites, folder history, selection by mask or type, drag and drop.
- **Add to archive:** 7z, zip, tar, gzip, bzip2, xz and wim, with level, method, dictionary, word size, solid block, threads, memory limit, volumes, update and path modes, self-extracting archives and encryption.
- **Extract and test:** every format the 7-Zip engine reads, including RAR, with overwrite and path modes and passwords.
- **Edit archives:** add, delete, rename and create items; files opened from an archive can be written back after editing.
- **Tools:** benchmark, checksums and checksum files, split and combine, diff, comments, links, temporary file cleanup.
- **macOS integration:** native menu bar, Finder Quick Actions, default-app associations.

Quick Actions and associations are off until you enable them in **Options** (⌘,). On most Mac keyboards, the function-key shortcuts need the `fn` key.

## Differences from 7-Zip on Windows

| Windows | AnyZip |
| --- | --- |
| Explorer context menu | Finder Quick Actions, with no submenu or icons |
| Recycle Bin | Trash |
| Alternate data streams | Extended attributes |
| Zone.Identifier | Quarantine attribute |
| Self-extracting `.exe` | Self-extracting macOS command-line program |
| Help file | Shortcut summary |

NTFS junctions, WSL links, NT security information, large memory pages and the 32-bit shell extension have no macOS equivalent and are left out.

Dragging files out of an archive is limited to 512 MB. Use Extract for more.

## Distribution

The bundle is signed ad hoc and not notarized, so it is suitable for the Mac that built it. Distributing it needs an Apple Developer ID.

## Third-party licenses

7-Zip is by Igor Pavlov and is licensed mainly under the GNU LGPL, with some parts under BSD licenses and an unRAR restriction on the RAR code. Its license is copied into the app as `7-Zip-License.txt`. AnyZip is not affiliated with or endorsed by the 7-Zip project.
