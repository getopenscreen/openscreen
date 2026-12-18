#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
MANIFEST="$ROOT_DIR/native/linux/openscreen-linux/Cargo.toml"
PACKAGING_DIR="$ROOT_DIR/native/linux/packaging"
OUT_DIR="${1:-$ROOT_DIR/native/linux/dist}"
STAGE_DIR="$OUT_DIR/openscreen-linux-native"
HELPER_MANIFEST="$ROOT_DIR/electron/native/pipewire-capture/Cargo.toml"
VERSION="$(sed -n 's/^version = "\([^"]*\)".*/\1/p' "$MANIFEST" | head -n1)"
test -n "$VERSION"
TARBALL="openscreen-linux-native-$VERSION-$(uname -m).tar.gz"

echo "[package-linux-native] Building openscreen-linux (release, pure Rust + GTK4/Libadwaita, zero Electron)..."
TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT_DIR/native/linux/openscreen-linux/target}"
export CARGO_TARGET_DIR="$TARGET_DIR"
# Use the same pinned LGPL FFmpeg for capture and the editor. Ubuntu's
# libavcodec omits libopenh264, which leaves machines without VAAPI unable
# to record even though FFmpeg is installed.
export FFMPEG_DIR="$ROOT_DIR/crates/thirdparty/ffmpeg-linux64-lgpl-shared"
if [[ ! -x "$FFMPEG_DIR/bin/ffmpeg" ]]; then
  node "$ROOT_DIR/scripts/fetch-ffmpeg.mjs" --sdk-only
fi
cargo build --locked --release --manifest-path "$MANIFEST"

BIN_PATH="$TARGET_DIR/release/openscreen-linux"
test -x "$BIN_PATH" || { echo "Missing built binary at $BIN_PATH" >&2; exit 1; }
test "$(LD_LIBRARY_PATH="$FFMPEG_DIR/lib" "$BIN_PATH" --version)" = "OpenScreen $VERSION"
grep -Fq "release type=\"development\" version=\"$VERSION\"" "$PACKAGING_DIR/com.getopenscreen.OpenScreen.metainfo.xml"

cargo build --locked --release --manifest-path "$HELPER_MANIFEST"
# GTK and the workspace use different lockfiles. The core library also
# produces an un-hashed rlib, so sharing a target directory across these
# manifests can leave Cargo linking the wrong serde and anyhow after a rebuild.
CLI_TARGET="$TARGET_DIR/cli"
cargo build --locked --release --target-dir "$CLI_TARGET" --manifest-path "$ROOT_DIR/crates/Cargo.toml" -p openscreen-cli --features compositor-bridge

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
HELPER="$STAGE_DIR/usr/bin/openscreen-pipewire-helper"
install -m 0755 "$TARGET_DIR/release/openscreen-pipewire-helper" "$HELPER"
install -m 0755 "$CLI_TARGET/release/openscreen-cli" "$CLI_TARGET/release/openscreen-mcp" "$STAGE_DIR/usr/bin/"
bash "$ROOT_DIR/native/linux/scripts/stage-ffmpeg.sh" "$FFMPEG_DIR" "$STAGE_DIR/usr"
# stage-whisper-stt.sh verifies that the helper matches the checked-out
# sources. Its sidecars carry an origin-relative RUNPATH.
RUNTIMES="$ROOT_DIR/electron/native/bin/linux-x64"
if [[ ! -x "$RUNTIMES/whisper-stt-server" || ! -r "$RUNTIMES/libonnxruntime.so" ]]; then
  echo "Stage the Linux Whisper helper and run node scripts/fetch-onnxruntime.mjs first." >&2
  exit 1
fi
install -m 0755 "$RUNTIMES/whisper-stt-server" "$RUNTIMES/libonnxruntime.so" "$STAGE_DIR/usr/bin/"
cp -a "$RUNTIMES"/lib{ggml*,whisper,parakeet,gomp}.so* "$STAGE_DIR/usr/bin/"
(
  cd "$STAGE_DIR/usr/bin"
  unset LD_LIBRARY_PATH
  test "$(./openscreen-linux --version)" = "OpenScreen $VERSION"
  probe="$(timeout 10s ./whisper-stt-server --model /nonexistent/openscreen-stt-probe 2>&1 || true)"
  if [[ "$probe" != *'[whisper-stt] boot:'* ]]; then
    echo "The staged speech recognition helper failed to start: $probe" >&2
    exit 1
  fi
)
mkdir -p "$STAGE_DIR/usr/share/openscreen/public/mediapipe/selfie_segmentation"
install -m 0644 "$ROOT_DIR/public/mediapipe/selfie_segmentation/selfie_segmentation_landscape.onnx" \
  "$STAGE_DIR/usr/share/openscreen/public/mediapipe/selfie_segmentation/"
cp -R "$ROOT_DIR/public/"{wallpapers,cursors,sounds,fonts} "$STAGE_DIR/usr/share/openscreen/public/"
cp -R "$ROOT_DIR/src/i18n/locales" "$STAGE_DIR/usr/share/openscreen/"
test -r "$STAGE_DIR/usr/share/openscreen/public/wallpapers/wallpaper9.jpg"
test -r "$STAGE_DIR/usr/share/openscreen/public/wallpapers/wallpaper11.jpg"
test -r "$STAGE_DIR/usr/share/openscreen/public/cursors/default/arrow.png"
test -r "$STAGE_DIR/usr/share/openscreen/public/sounds/click-down.wav"
test -r "$STAGE_DIR/usr/share/openscreen/public/sounds/click-up.wav"
test -r "$STAGE_DIR/usr/share/openscreen/public/fonts/Inter-Regular.ttf"
test -d "$STAGE_DIR/usr/share/openscreen/locales/en"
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
(
  cd "$OUT_DIR"
  tar --owner=0 --group=0 --numeric-owner -czf "$TARBALL" openscreen-linux-native
  sha256sum "$TARBALL" > "$TARBALL.sha256"
  sha256sum -c "$TARBALL.sha256"
)
echo "[package-linux-native] Staged bundle and archive at $OUT_DIR/$TARBALL"
