#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

VERSION="${1:-}"
if [[ -z "$VERSION" ]]; then
    VERSION="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' mac/Info.plist)"
fi
VERSION="${VERSION#v}"

APP="$PWD/dist/QuillDock.app"
if [[ ! -d "$APP" ]]; then
    ./script/build_and_run.sh --build
fi

STAGING="$PWD/.build/dmg-staging"
DMG="$PWD/dist/QuillDock-${VERSION}-macOS-universal.dmg"

rm -rf "$STAGING" "$DMG"
mkdir -p "$STAGING"
ditto "$APP" "$STAGING/QuillDock.app"
ln -s /Applications "$STAGING/Applications"

hdiutil create \
    -volname "QuillDock ${VERSION}" \
    -srcfolder "$STAGING" \
    -ov \
    -format UDZO \
    "$DMG"

rm -rf "$STAGING"
echo "Created $DMG"
