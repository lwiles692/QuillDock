#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ -z "${DEVELOPER_DIR:-}" && -d /Applications/Xcode.app/Contents/Developer ]]; then
    export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer
fi
VERSION="$(tr -d '[:space:]' < VERSION)"
MODE="${1:-run}"
mkdir -p .build dist
APP="$PWD/dist/QuillDock.app"
SOURCES=(
    mac/Theme.swift
    mac/LayoutCache.swift
    mac/FindBarView.swift
    mac/HotkeyManager.swift
    mac/UpdateManager.swift
    mac/EditorView.swift
    mac/EditorTextInput.swift
    mac/EditorAccessibility.swift
    mac/PanelController.swift
    mac/AppDelegate.swift
    mac/main.swift
)
if [[ "$MODE" == --test ]]; then
    APP="$PWD/.build/QuillDockChecks.app"
    SOURCES+=(-D CHECKS mac/Checks.swift)
    SWIFT_OPT_FLAGS=(-Onone)
else
    SWIFT_OPT_FLAGS=(-O -whole-module-optimization)
fi
if [[ "$MODE" != --build && "$MODE" != --test ]]; then
    pkill -fx "$APP/Contents/MacOS/QuillDock" 2>/dev/null || true
fi

mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources/Base.lproj" "$APP/Contents/Resources/en.lproj" "$APP/Contents/Resources/zh-Hans.lproj"
cp mac/Info.plist "$APP/Contents/"
/usr/libexec/PlistBuddy -c "Set :CFBundleShortVersionString ${VERSION}" "$APP/Contents/Info.plist"
if [[ "$MODE" == --test ]]; then
    /usr/libexec/PlistBuddy -c "Set :CFBundleIdentifier local.quilldock.checks" "$APP/Contents/Info.plist"
fi
cp mac/InfoPlist.strings "$APP/Contents/Resources/Base.lproj/"
cp mac/InfoPlist.strings "$APP/Contents/Resources/en.lproj/"
cp mac/InfoPlist.strings "$APP/Contents/Resources/zh-Hans.lproj/"
cp LICENSE "$APP/Contents/Resources/"
cp mac/QuillDock.icns "$APP/Contents/Resources/"

TARGET_ARCH="arm64"
RUST_TARGET="aarch64-apple-darwin"
if [[ "$MODE" != --build ]]; then
    TARGET_ARCH="$(uname -m)"
    if [[ "$TARGET_ARCH" == "x86_64" ]]; then
        RUST_TARGET="x86_64-apple-darwin"
    fi
fi

FFI_LIB="target/${RUST_TARGET}/release/libquill_ffi.a"
NEED_FFI_BUILD=1
if [[ -f "$FFI_LIB" ]]; then
    if [[ "${REUSE_FFI:-0}" == "1" ]]; then
        NEED_FFI_BUILD=0
    elif [[ "$MODE" == --test ]] && [[ -z "$(find Cargo.toml Cargo.lock core ffi -newer "$FFI_LIB" -print -quit 2>/dev/null)" ]]; then
        NEED_FFI_BUILD=0
    fi
fi
if [[ "$NEED_FFI_BUILD" -eq 1 ]]; then
    MACOSX_DEPLOYMENT_TARGET=13.0 cargo build --release -p quill-ffi --target "$RUST_TARGET"
else
    echo "Reusing up-to-date ${FFI_LIB}"
fi

OUT_BIN=".build/QuillDock-${TARGET_ARCH}"
if [[ "$MODE" == --test ]]; then
    OUT_BIN=".build/QuillDockChecks-${TARGET_ARCH}"
fi

mkdir -p .build/module-cache
xcrun swiftc \
    -module-cache-path .build/module-cache \
    -import-objc-header mac/Bridge.h \
    "$FFI_LIB" \
    -framework AppKit \
    -framework CoreText \
    -framework CoreGraphics \
    -framework Carbon \
    -swift-version 5 \
    "${SWIFT_OPT_FLAGS[@]}" \
    -target "${TARGET_ARCH}-apple-macosx13.0" \
    "${SOURCES[@]}" \
    -o "$OUT_BIN"

BIN="$APP/Contents/MacOS/QuillDock"
cp "$OUT_BIN" "$BIN"
if [[ "$MODE" != --test ]]; then
    strip -x "$BIN" 2>/dev/null || true
fi
codesign --force --sign - "$APP"

case "$MODE" in
    --build)
        codesign --verify --strict "$APP"
        ls -lh "$BIN"
        ;;
    run) open -n "$APP" ;;
    --verify) open -n "$APP"; sleep 1; pgrep -x QuillDock ;;
    --test)
        export LOGFILE="$PWD/.build/checks.log"
        : > "$LOGFILE"
        open -W -n "$APP" --stdout "$LOGFILE" --stderr "$LOGFILE" --args --self-test "$PWD/.build"
        cat "$LOGFILE"
        grep -q "ALL CHECKS PASSED" "$LOGFILE"
        ;;
    *) echo "usage: $0 [run|--build|--verify|--test]" >&2; exit 2 ;;
esac
