#!/bin/sh
# Builds the 7-Zip console engine and self-extractor stub from official source
# into target/engine. Set ARCHS="arm64 x64" for a universal build, and
# SEVENZIP_SRC to use an existing source checkout.
set -eu

VERSION=26.07
COMMIT=c1cca6e5e2f62b5db537c5ab7c2d918e6718cc9b
ROOT=$(cd "$(dirname "$0")/.." && pwd)
OUT="$ROOT/target/engine"
SRC=${SEVENZIP_SRC:-"$ROOT/target/7zip-src"}
HOST=$(uname -m | sed 's/x86_64/x64/')
ARCHS=${ARCHS:-$HOST}
JOBS=$(sysctl -n hw.ncpu)

if [ ! -d "$SRC/CPP" ]; then
    git clone --depth 1 --branch "$VERSION" https://github.com/ip7z/7zip.git "$SRC"
fi
if [ -d "$SRC/.git" ]; then
    actual=$(git -C "$SRC" rev-parse HEAD)
    if [ "$actual" != "$COMMIT" ]; then
        echo "error: expected 7-Zip $VERSION at $COMMIT, found $actual" >&2
        exit 1
    fi
fi

mkdir -p "$OUT"
engines=""
stubs=""
for arch in $ARCHS; do
    (cd "$SRC/CPP/7zip/Bundles/Alone2" && make -j "$JOBS" -f "../../cmpl_mac_$arch.mak" >/dev/null)
    engines="$engines $SRC/CPP/7zip/Bundles/Alone2/b/m_$arch/7zz"
    (cd "$SRC/CPP/7zip/Bundles/SFXCon" && make -j "$JOBS" -f "../../cmpl_mac_$arch.mak" >/dev/null)
    stubs="$stubs $SRC/CPP/7zip/Bundles/SFXCon/b/m_$arch/7zCon"
done
# shellcheck disable=SC2086
lipo -create $engines -output "$OUT/7zz"
# shellcheck disable=SC2086
lipo -create $stubs -output "$OUT/7zCon.sfx"
cp "$SRC/DOC/License.txt" "$OUT/7-Zip-License.txt"
echo "Engine built in $OUT"
