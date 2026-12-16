#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ -z "${DEVELOPER_DIR:-}" && -d /Applications/Xcode.app/Contents/Developer ]]; then
    export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer
fi
MODE="${1:-run}"
mkdir -p .build dist
APP="$PWD/dist/QuillDock.app"
SOURCES=(mac/JSON.swift mac/Highlight.swift mac/Editor.swift mac/Shortcuts.swift mac/main.swift)
if [[ "$MODE" == --test ]]; then
    APP="$PWD/.build/QuillDockChecks.app"
    SOURCES+=(-D CHECKS mac/Checks.swift)
fi
if [[ "$MODE" != --build && "$MODE" != --test ]]; then
    # End only the development instance, leaving other copies alone.
    pkill -fx "$APP/Contents/MacOS/QuillDock" 2>/dev/null || true
fi
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources/Base.lproj" "$APP/Contents/Resources/en.lproj" "$APP/Contents/Resources/zh-Hans.lproj"
cp mac/Info.plist "$APP/Contents/"
cp mac/InfoPlist.strings "$APP/Contents/Resources/Base.lproj/"
cp mac/InfoPlist.strings "$APP/Contents/Resources/en.lproj/"
cp mac/InfoPlist.strings "$APP/Contents/Resources/zh-Hans.lproj/"
cp LICENSE "$APP/Contents/Resources/"
cp mac/QuillDock.icns "$APP/Contents/Resources/"
compile() {
    xcrun clang -target "$1-apple-macosx13.0" -O2 -std=c17 -Wall -Wextra -c syntax/syntax.c -o ".build/lexer-$1.o"
    xcrun clang -target "$1-apple-macosx13.0" -O2 -std=c17 -Wall -Wextra -c syntax/json.c -o ".build/json-$1.o"
    xcrun clang -target "$1-apple-macosx13.0" -O2 -std=c17 -Wall -Wextra -c syntax/edit.c -o ".build/edit-$1.o"
    xcrun swiftc -import-objc-header mac/Bridge.h ".build/json-$1.o" ".build/lexer-$1.o" ".build/edit-$1.o" -swift-version 5 -O -target "$1-apple-macosx13.0" "${SOURCES[@]}" -o ".build/QuillDock-$1"
}
BIN="$APP/Contents/MacOS/QuillDock"
if [[ "$MODE" == --build ]]; then
    compile arm64
    cp .build/QuillDock-arm64 "$BIN"
else
    compile "$(uname -m)"
    cp ".build/QuillDock-$(uname -m)" "$BIN"
fi
codesign --force --sign - "$APP"
case "$MODE" in
    --build) codesign --verify --strict "$APP" ;;
    run) open -n "$APP" ;;
    --verify) open -n "$APP"; sleep 1; pgrep -x QuillDock ;;
    --test)
        /usr/libexec/PlistBuddy -c "Set :CFBundleIdentifier local.quilldock.checks" "$APP/Contents/Info.plist"
        codesign --force --sign - "$APP"
        export LOGFILE="$PWD/.build/checks.log"
        : > "$LOGFILE"
        open -W -n "$APP" --stdout "$LOGFILE" --stderr "$LOGFILE" --args --self-test "$PWD/.build"
        cat "$LOGFILE"
        grep -q "ALL CHECKS PASSED" "$LOGFILE" ;;
    *) echo "usage: $0 [run|--build|--verify|--test]" >&2; exit 2 ;;
esac
