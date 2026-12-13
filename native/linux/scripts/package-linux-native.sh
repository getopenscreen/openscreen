#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
MANIFEST="$ROOT_DIR/native/linux/openscreen-linux/Cargo.toml"
PACKAGING_DIR="$ROOT_DIR/native/linux/packaging"
OUT_DIR="${1:-$ROOT_DIR/native/linux/dist}"
STAGE_DIR="$OUT_DIR/openscreen-linux-native"
TARBALL="$OUT_DIR/openscreen-linux-native-x86_64.tar.gz"

echo "[package-linux-native] Building openscreen-linux (release, pure Rust + GTK4/Libadwaita, zero Electron)..."
TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT_DIR/native/linux/openscreen-linux/target}"
CARGO_TARGET_DIR="$TARGET_DIR" cargo build --release --manifest-path "$MANIFEST"

BIN_PATH="$TARGET_DIR/release/openscreen-linux"
test -x "$BIN_PATH" || { echo "Missing built binary at $BIN_PATH" >&2; exit 1; }

if command -v ldd >/dev/null 2>&1; then
  if ldd "$BIN_PATH" | grep -Eqi 'electron|chromium|libcef|node'; then
    echo "Unexpected Electron/Chromium linkage detected in $BIN_PATH" >&2
    exit 1
  fi
fi

rm -rf "$STAGE_DIR"
mkdir -p \
  "$STAGE_DIR/usr/bin" \
  "$STAGE_DIR/usr/share/applications" \
  "$STAGE_DIR/usr/share/metainfo" \
  "$STAGE_DIR/usr/share/icons/hicolor/scalable/apps"

install -m 0755 "$BIN_PATH" "$STAGE_DIR/usr/bin/openscreen-linux"
install -m 0644 "$PACKAGING_DIR/com.getopenscreen.OpenScreen.desktop" \
  "$STAGE_DIR/usr/share/applications/com.getopenscreen.OpenScreen.desktop"
install -m 0644 "$PACKAGING_DIR/com.getopenscreen.OpenScreen.metainfo.xml" \
  "$STAGE_DIR/usr/share/metainfo/com.getopenscreen.OpenScreen.metainfo.xml"
install -m 0644 "$PACKAGING_DIR/com.getopenscreen.OpenScreen.svg" \
  "$STAGE_DIR/usr/share/icons/hicolor/scalable/apps/com.getopenscreen.OpenScreen.svg"

if command -v desktop-file-validate >/dev/null 2>&1; then
  desktop-file-validate "$STAGE_DIR/usr/share/applications/com.getopenscreen.OpenScreen.desktop"
fi
if command -v appstreamcli >/dev/null 2>&1; then
  appstreamcli validate --no-net --explain \
    "$STAGE_DIR/usr/share/metainfo/com.getopenscreen.OpenScreen.metainfo.xml"
fi

mkdir -p "$OUT_DIR"
tar -C "$OUT_DIR" -czf "$TARBALL" "openscreen-linux-native"
echo "[package-linux-native] Staged bundle and archive at: $TARBALL"
