#!/usr/bin/env bash
# Tests AnyZip and packages the current version into dist/ as a .dmg, a .zip and
# SHA256SUMS.txt.
#
# Usage:
#   ./scripts/release.sh              # build the version in Cargo.toml
#   ./scripts/release.sh 0.2.0        # set the version first, then build
#   ./scripts/release.sh --publish    # build, then push main and the tag; the
#                                     # Release workflow creates the GitHub release
#
# SIGN_IDENTITY="Developer ID Application: ..." signs with a certificate instead
# of ad hoc.
set -euo pipefail

cd "$(dirname "$0")/.."

die() {
    echo "error: $*" >&2
    exit 1
}

current_version() {
    sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1
}

NEW_VERSION=""
PUBLISH=0
for arg in "$@"; do
    case $arg in
        --publish) PUBLISH=1 ;;
        -*) die "unknown option $arg" ;;
        *) NEW_VERSION=${arg#v} ;;
    esac
done

if [ -n "$NEW_VERSION" ] && [ "$NEW_VERSION" != "$(current_version)" ]; then
    [[ $NEW_VERSION =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.]+)?$ ]] ||
        die "'$NEW_VERSION' is not a version such as 0.2.0"
    [ "$PUBLISH" = 0 ] || die "set the version and commit it before publishing"
    sed -i '' "s/^version = \".*\"/version = \"$NEW_VERSION\"/" Cargo.toml
    cargo update --package anyzip --quiet
    echo "==> Version set to $NEW_VERSION (commit Cargo.toml and Cargo.lock)"
fi

VERSION=$(current_version)
TAG="v$VERSION"
if [ -n "${RELEASE_TAG:-}" ] && [ "$RELEASE_TAG" != "$TAG" ]; then
    die "tag $RELEASE_TAG does not match version $VERSION in Cargo.toml"
fi

if [ "$PUBLISH" = 1 ]; then
    [ "$(git rev-parse --abbrev-ref HEAD)" = main ] || die "publish from the main branch"
    [ -z "$(git status --porcelain)" ] || die "commit your changes first"
    ! git rev-parse -q --verify "refs/tags/$TAG" >/dev/null || die "tag $TAG already exists"
    [ -z "$(git ls-remote --tags origin "refs/tags/$TAG")" ] || die "tag $TAG is already on GitHub"
fi

echo "==> Testing"
./scripts/build-engine.sh
cargo test

echo "==> Building AnyZip.app $VERSION"
ARCHS=arm64 WITH_LANGUAGES=1 ./scripts/bundle.sh
APP=dist/AnyZip.app

IDENTITY=${SIGN_IDENTITY:--}
if [ "$IDENTITY" != - ]; then
    echo "==> Signing with $IDENTITY"
    # Inner programs first; the app's signature covers them.
    for file in "$APP/Contents/Resources/7zz" "$APP/Contents/Resources/7zCon.sfx" "$APP"; do
        codesign --force --options runtime --timestamp --sign "$IDENTITY" "$file"
    done
fi
codesign --verify --deep --strict "$APP"

DMG="AnyZip-$TAG-arm64.dmg"
ZIP="AnyZip-$TAG-arm64.zip"
rm -f dist/*.dmg dist/*.zip dist/SHA256SUMS.txt

STAGING=$(mktemp -d "${TMPDIR:-/tmp}/anyzip-dmg.XXXXXX")
trap 'rm -rf "$STAGING"' EXIT
ditto "$APP" "$STAGING/AnyZip.app"
ln -s /Applications "$STAGING/Applications"

echo "==> Creating $DMG and $ZIP"
hdiutil create -volname AnyZip -srcfolder "$STAGING" -ov -format UDZO "dist/$DMG" >/dev/null
if [ "$IDENTITY" != - ]; then
    codesign --force --timestamp --sign "$IDENTITY" "dist/$DMG"
fi
ditto -c -k --sequesterRsrc --keepParent "$APP" "dist/$ZIP"
(cd dist && shasum -a 256 "$DMG" "$ZIP" >SHA256SUMS.txt)

echo "==> Release files:"
ls -lh "dist/$DMG" "dist/$ZIP" dist/SHA256SUMS.txt

if [ "$PUBLISH" = 1 ]; then
    echo "==> Pushing main and $TAG"
    git tag "$TAG"
    git push origin main "$TAG"
    echo "The Release workflow is now building the GitHub release for $TAG."
fi
