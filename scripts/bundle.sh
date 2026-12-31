#!/bin/sh
# Packages dist/AnyZip.app. ARCHS="arm64 x64" makes a universal app.
# WITH_LANGUAGES=1 adds 7-Zip's language files from the official installer.
set -eu

ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT"
HOST=$(uname -m | sed 's/x86_64/x64/')
ARCHS=${ARCHS:-$HOST}
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
APP="$ROOT/dist/AnyZip.app"

ARCHS="$ARCHS" ./scripts/build-engine.sh

binaries=""
for arch in $ARCHS; do
    case $arch in
        arm64) target=aarch64-apple-darwin ;;
        x64) target=x86_64-apple-darwin ;;
        *) echo "error: unknown arch $arch" >&2; exit 1 ;;
    esac
    cargo build --release --target "$target"
    binaries="$binaries target/$target/release/anyzip"
done

rm -rf "$ROOT/dist/AnyZip.app"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
# shellcheck disable=SC2086
lipo -create $binaries -output "$APP/Contents/MacOS/anyzip"
cp target/engine/7zz target/engine/7zCon.sfx target/engine/7-Zip-License.txt "$APP/Contents/Resources/"
sed "s/@VERSION@/$VERSION/g" packaging/Info.plist > "$APP/Contents/Info.plist"

ICONSET=$(mktemp -d)/AnyZip.iconset
mkdir -p "$ICONSET"
for size in 16 32 128 256 512; do
    sips -z $size $size packaging/icon.png --out "$ICONSET/icon_${size}x$size.png" >/dev/null
    double=$((size * 2))
    sips -z $double $double packaging/icon.png --out "$ICONSET/icon_${size}x$size@2x.png" >/dev/null
done
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/AnyZip.icns"

if [ "${WITH_LANGUAGES:-0}" = 1 ]; then
    cache="$ROOT/target/languages"
    if [ ! -f "$cache/Lang/en.ttt" ]; then
        mkdir -p "$cache"
        curl -fsSL -o "$cache/installer.exe" https://www.7-zip.org/a/7z2607-x64.exe
        echo "8e060d5a418d7f546bfe731676c8eccf7955f529f17b15a33bf4059200c37e49  $cache/installer.exe" |
            shasum -a 256 -c - >/dev/null
        target/engine/7zz x -y "-o$cache" "$cache/installer.exe" 'Lang/*' >/dev/null
    fi
    cp -R "$cache/Lang" "$APP/Contents/Resources/Lang"
fi

# Ad-hoc signature, enough to run locally. Distribution needs a Developer ID.
codesign --force --sign - "$APP/Contents/Resources/7zz"
codesign --force --sign - "$APP"
echo "Built $APP"
