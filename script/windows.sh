#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p dist .build
: "${ZIG:=zig}"
if [[ -n "${QUILL_RES_FILE:-}" ]]; then
  cp "$QUILL_RES_FILE" .build/quill.res
elif command -v x86_64-w64-mingw32-windres >/dev/null 2>&1; then
  (cd windows && x86_64-w64-mingw32-windres -O res quill.rc ../.build/quill.res)
else
  (cd windows && "$ZIG" rc /fo ../.build/quill.res quill.rc)
fi
for arch in "${@:-x86_64}"; do
  case "$arch" in
    x86_64) suffix=x64 ;;
    aarch64) suffix=arm64 ;;
    *) echo "Use x86_64 or aarch64" >&2; exit 1 ;;
  esac
  "$ZIG" cc -target "$arch-windows-gnu" -Os -s -municode -Wl,--subsystem,windows -Wall -Wextra -Werror \
    windows/main.c windows/highlight.c syntax/syntax.c syntax/json.c syntax/edit.c .build/quill.res -o "dist/QuillDock-$suffix.exe" \
    -luser32 -lgdi32 -lshell32 -l"advapi32" -ldwmapi
done
