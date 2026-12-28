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
install -m 0644 \
  "$ROOT_DIR/public/mediapipe/selfie_segmentation/pp_humansegv2_lite_320x192.onnx" \
  "$ROOT_DIR/public/mediapipe/selfie_segmentation/selfie_segmentation_landscape.onnx" \
  "$STAGE_DIR/usr/share/openscreen/public/mediapipe/selfie_segmentation/"
cp -R "$ROOT_DIR/public/"{wallpapers,cursors,sounds,fonts} "$STAGE_DIR/usr/share/openscreen/public/"
cp -R "$ROOT_DIR/src/i18n/locales" "$STAGE_DIR/usr/share/openscreen/"
test -r "$STAGE_DIR/usr/share/openscreen/public/mediapipe/selfie_segmentation/pp_humansegv2_lite_320x192.onnx"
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
for icon_size in 16x16 24x24 32x32 48x48 64x64 128x128 256x256 512x512 1024x1024; do
  install -D -m 0644 "$ROOT_DIR/icons/icons/png/${icon_size}.png" \
    "$STAGE_DIR/usr/share/icons/hicolor/${icon_size}/apps/com.getopenscreen.OpenScreen.png"
done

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

# Build native Debian package (.deb) with exact GTK4/Libadwaita/Vulkan/PipeWire dependencies.
if command -v dpkg-deb >/dev/null 2>&1; then
  DEB_ARCH="$(dpkg --print-architecture 2>/dev/null || echo amd64)"
  DEB_VERSION="${VERSION//-/\~}"
  DEB_NAME="OpenScreen-Linux-${VERSION}-${DEB_ARCH}.deb"
  DEB_ROOT="$OUT_DIR/deb-staging"
  rm -rf "$DEB_ROOT"
  mkdir -p \
    "$DEB_ROOT/DEBIAN" \
    "$DEB_ROOT/opt/OpenScreen" \
    "$DEB_ROOT/usr/bin" \
    "$DEB_ROOT/usr/share/applications" \
    "$DEB_ROOT/usr/share/metainfo"

  cp -a "$STAGE_DIR/usr" "$DEB_ROOT/opt/OpenScreen/"
  printf 'deb\n' > "$DEB_ROOT/opt/OpenScreen/usr/share/openscreen/package-type"
  ln -sf /opt/OpenScreen/usr/bin/openscreen-linux "$DEB_ROOT/usr/bin/openscreen"
  ln -sf /opt/OpenScreen/usr/bin/openscreen-cli "$DEB_ROOT/usr/bin/openscreen-cli"
  ln -sf /opt/OpenScreen/usr/bin/openscreen-mcp "$DEB_ROOT/usr/bin/openscreen-mcp"
  sed 's|^Exec=openscreen-linux|Exec=/usr/bin/openscreen|' \
    "$PACKAGING_DIR/com.getopenscreen.OpenScreen.desktop" \
    > "$DEB_ROOT/usr/share/applications/com.getopenscreen.OpenScreen.desktop"
  install -m 0644 "$PACKAGING_DIR/com.getopenscreen.OpenScreen.metainfo.xml" \
    "$DEB_ROOT/usr/share/metainfo/com.getopenscreen.OpenScreen.metainfo.xml"
  for icon_size in 16x16 24x24 32x32 48x48 64x64 128x128 256x256 512x512 1024x1024; do
    install -D -m 0644 "$ROOT_DIR/icons/icons/png/${icon_size}.png" \
      "$DEB_ROOT/usr/share/icons/hicolor/${icon_size}/apps/com.getopenscreen.OpenScreen.png"
  done

  INSTALLED_KB="$(du -sk "$DEB_ROOT/opt" | awk '{print $1}')"
  cat > "$DEB_ROOT/DEBIAN/control" <<CONTROL
Package: openscreen
Version: ${DEB_VERSION}
Section: video
Priority: optional
Architecture: ${DEB_ARCH}
Installed-Size: ${INSTALLED_KB}
Maintainer: Etienne Lescot <etiennelescot@gmail.com>
Homepage: https://github.com/getopenscreen/openscreen
Depends: libgtk-4-1, libadwaita-1-0, libvulkan1, mesa-vulkan-drivers, libgomp1, libpulse0, libasound2t64 | libasound2, xdg-desktop-portal, xdg-utils, libsecret-1-0
Description: Free open-source screen recorder and native video editor
 OpenScreen records screens, windows, webcams, audio, and editable cursor
 telemetry, and edits/exports hardware-accelerated videos natively.
CONTROL
  chmod 0644 "$DEB_ROOT/DEBIAN/control"
  dpkg-deb --build --root-owner-group "$DEB_ROOT" "$OUT_DIR/$DEB_NAME"
  dpkg-deb --info "$OUT_DIR/$DEB_NAME" >/dev/null
  rm -rf "$DEB_ROOT"
  (
    cd "$OUT_DIR"
    sha256sum "$DEB_NAME" > "$DEB_NAME.sha256"
    sha256sum -c "$DEB_NAME.sha256"
  )
  echo "[package-linux-native] Built Debian package at $OUT_DIR/$DEB_NAME"
fi

# Build native AppImage (self-updating via atomic $APPIMAGE swap) when appimagetool is available.
APPIMAGETOOL_BIN="${APPIMAGETOOL:-$(command -v appimagetool || true)}"
if [[ -n "$APPIMAGETOOL_BIN" && -x "$APPIMAGETOOL_BIN" ]]; then
  APPIMAGE_ARCH="$(uname -m)"
  APPIMAGE_NAME="OpenScreen-Linux-${VERSION}-${APPIMAGE_ARCH}.AppImage"
  APPDIR="$OUT_DIR/OpenScreen.AppDir"
  rm -rf "$APPDIR"
  mkdir -p "$APPDIR"
  cp -a "$STAGE_DIR/usr" "$APPDIR/"
  install -m 0644 "$PACKAGING_DIR/com.getopenscreen.OpenScreen.desktop" \
    "$APPDIR/com.getopenscreen.OpenScreen.desktop"
  install -m 0644 "$ROOT_DIR/icons/icons/png/512x512.png" \
    "$APPDIR/com.getopenscreen.OpenScreen.png"
  ln -sf com.getopenscreen.OpenScreen.png "$APPDIR/.DirIcon"
  cat > "$APPDIR/AppRun" <<'APPRUN'
#!/usr/bin/env bash
set -euo pipefail
HERE="$(dirname "$(readlink -f "$0")")"
export PATH="$HERE/usr/bin:$PATH"
export XDG_DATA_DIRS="$HERE/usr/share:${XDG_DATA_DIRS:-/usr/local/share:/usr/share}"
exec "$HERE/usr/bin/openscreen-linux" "$@"
APPRUN
  chmod 0755 "$APPDIR/AppRun"
  ARCH="$APPIMAGE_ARCH" APPIMAGE_EXTRACT_AND_RUN=1 "$APPIMAGETOOL_BIN" --no-appstream "$APPDIR" "$OUT_DIR/$APPIMAGE_NAME"
  chmod 0755 "$OUT_DIR/$APPIMAGE_NAME"
  rm -rf "$APPDIR"
  (
    cd "$OUT_DIR"
    sha256sum "$APPIMAGE_NAME" > "$APPIMAGE_NAME.sha256"
    sha256sum -c "$APPIMAGE_NAME.sha256"
  )
  echo "[package-linux-native] Built AppImage at $OUT_DIR/$APPIMAGE_NAME"
fi

echo "[package-linux-native] Staged bundle and archives at $OUT_DIR/$TARBALL"
