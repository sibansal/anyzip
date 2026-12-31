#!/usr/bin/env bash
# AnyZip installer for macOS on Apple silicon.
#
#   curl -fsSL https://raw.githubusercontent.com/sibansal/anyzip/main/scripts/install.sh | bash
#
# Optional environment variables:
#   ANYZIP_VERSION=0.1.0     install that release instead of the latest
#   ANYZIP_INSTALL_DIR=...   install somewhere other than /Applications
#   ANYZIP_LOCAL_DMG=...     install from a disk image you already have
set -euo pipefail

REPO="sibansal/anyzip"
TEMP_DIR=""
MOUNT_DIR=""

die() {
    echo "Error: $*" >&2
    exit 1
}

cleanup() {
    if [ -n "$MOUNT_DIR" ]; then
        hdiutil detach "$MOUNT_DIR" -quiet >/dev/null 2>&1 || true
    fi
    [ -z "$TEMP_DIR" ] || rm -rf "$TEMP_DIR"
}

# Downloads the release's disk image and checks it against its checksum.
download() {
    local api="https://api.github.com/repos/$REPO/releases" json url name expected actual
    if [ -n "${ANYZIP_VERSION:-}" ]; then
        json=$(curl -fsSL "$api/tags/v${ANYZIP_VERSION#v}") ||
            die "release v${ANYZIP_VERSION#v} was not found"
    else
        json=$(curl -fsSL "$api/latest") || die "no release was found at github.com/$REPO"
    fi
    url=$(printf '%s\n' "$json" |
        sed -n 's/.*"browser_download_url": *"\([^"]*-arm64\.dmg\)".*/\1/p' | head -1)
    [ -n "$url" ] || die "the release has no Apple silicon disk image"
    name=${url##*/}

    echo "==> Downloading $name"
    curl -fL --progress-bar "$url" -o "$TEMP_DIR/AnyZip.dmg"
    curl -fsSL "${url%/*}/SHA256SUMS.txt" -o "$TEMP_DIR/SHA256SUMS.txt" ||
        die "the release has no checksum file"
    expected=$(awk -v name="$name" '$2 == name { print $1 }' "$TEMP_DIR/SHA256SUMS.txt")
    actual=$(shasum -a 256 "$TEMP_DIR/AnyZip.dmg" | awk '{ print $1 }')
    [ -n "$expected" ] && [ "$expected" = "$actual" ] || die "checksum mismatch for $name"
}

# Everything runs from here, so a partly downloaded script does nothing.
main() {
    [ "$(uname -s)" = Darwin ] || die "AnyZip runs only on macOS"
    # A shell under Rosetta reports x86_64, so ask the hardware.
    [ "$(sysctl -n hw.optional.arm64 2>/dev/null)" = 1 ] ||
        die "this release is for Apple silicon; on an Intel Mac, build from source"

    local install_dir=${ANYZIP_INSTALL_DIR:-/Applications}
    local target="$install_dir/AnyZip.app"
    [ -w "$install_dir" ] || die "cannot write to $install_dir; set ANYZIP_INSTALL_DIR"
    # Quitting it here could cut off a running compression.
    if pgrep -f "$target/Contents/MacOS/anyzip" >/dev/null 2>&1; then
        die "AnyZip is running; quit it and run the installer again"
    fi

    TEMP_DIR=$(mktemp -d "${TMPDIR:-/tmp}/anyzip-install.XXXXXX")
    trap cleanup EXIT

    if [ -n "${ANYZIP_LOCAL_DMG:-}" ]; then
        cp "$ANYZIP_LOCAL_DMG" "$TEMP_DIR/AnyZip.dmg"
    else
        download
    fi

    MOUNT_DIR="$TEMP_DIR/mount"
    mkdir "$MOUNT_DIR"
    hdiutil attach "$TEMP_DIR/AnyZip.dmg" -nobrowse -readonly -mountpoint "$MOUNT_DIR" -quiet
    local source="$MOUNT_DIR/AnyZip.app"
    [ -d "$source" ] || die "AnyZip.app is not in the disk image"
    codesign --verify --deep --strict "$source" || die "the app's signature is broken"

    echo "==> Installing to $target"
    # Copy completely before replacing an existing installation.
    local staged="$install_dir/.AnyZip.app.new"
    rm -rf "$staged"
    ditto "$source" "$staged"
    # The app is not notarized, so Gatekeeper would block a quarantined copy.
    xattr -dr com.apple.quarantine "$staged" 2>/dev/null || true
    rm -rf "$target"
    mv "$staged" "$target"

    echo "AnyZip is installed. Open it with: open \"$target\""
}

main "$@"
