#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd)"
OUT_DIR="${REPO_ROOT}/release/macos-native"
SKIP_RUST=0
VERSION=3.0.0-rc.6
SIGN_IDENTITY="${MAC_CSC_NAME:-}"
DO_NOTARIZE=0

while [[ $# -gt 0 ]]; do
  case "$1" in
    --version)
      VERSION="${2:?--version requires a version}"
      shift 2
      ;;
    --out-dir)
      OUT_DIR="$2"
      shift 2
      ;;
    --skip-rust)
      SKIP_RUST=1
      shift
      ;;
    --sign-identity)
      SIGN_IDENTITY="${2:?--sign-identity requires a signing identity}"
      shift 2
      ;;
    --notarize)
      DO_NOTARIZE=1
      shift
      ;;
    *)
      echo "Unknown option: $1" >&2
      exit 1
      ;;
  esac
done

if [[ ! "$VERSION" =~ ^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(-rc\.([1-9][0-9]*))?$ ]]; then
  echo "Expected X.Y.Z or X.Y.Z-rc.N, got $VERSION" >&2
  exit 1
fi
# Keep Apple's numeric marketing version separate from the complete candidate label.
SHORT_VERSION="${VERSION%%-*}"
BUILD_NUMBER="${BASH_REMATCH[5]:-1}"

mkdir -p "${OUT_DIR}"
OUT_DIR="$(cd "${OUT_DIR}" && pwd)"

export MAC_FFMPEG_DIR="${MAC_FFMPEG_DIR:-$REPO_ROOT/crates/thirdparty/ffmpeg-n8.1.2-macos64-lgpl-shared}"
# OPENSCREEN_MAC_ARCH=arm64 on an Intel Mac builds the Apple Silicon package there.
# Nothing it produces can run on that Mac, so run checks are left to an arm64 one.
HOST_ARCH="$(uname -m)"
ARCH="${OPENSCREEN_MAC_ARCH:-$HOST_ARCH}"
export OPENSCREEN_MAC_CROSS=0
CARGO_TARGET_ARGS=()
SWIFT_ARCH_ARGS=()
export OPENSCREEN_CARGO_RELEASE_DIR="${REPO_ROOT}/crates/target/release"
if [[ "$ARCH" != "$HOST_ARCH" ]]; then
  if [[ "$ARCH" != arm64 ]]; then echo "Only arm64 can be cross-built, got $ARCH" >&2; exit 1; fi
  OPENSCREEN_MAC_CROSS=1
  CARGO_TARGET_ARGS=(--target aarch64-apple-darwin)
  SWIFT_ARCH_ARGS=(--arch arm64)
  OPENSCREEN_CARGO_RELEASE_DIR="${REPO_ROOT}/crates/target/aarch64-apple-darwin/release"
fi
if [[ "$ARCH" == x86_64 ]]; then ARCH=x64; fi
STT_DIR="${OPENSCREEN_STT_DIR:-$REPO_ROOT/electron/native/bin/darwin-$ARCH}"
if [[ "${SKIP_RUST}" -eq 0 ]]; then
  cargo build --locked --release ${CARGO_TARGET_ARGS[@]+"${CARGO_TARGET_ARGS[@]}"} -p openscreen-cli --features compositor-bridge --manifest-path "${REPO_ROOT}/crates/Cargo.toml"
  echo "==> Building the shared editor static library (release)"
  cargo rustc --locked --release ${CARGO_TARGET_ARGS[@]+"${CARGO_TARGET_ARGS[@]}"} -p openscreen-win --lib --features compositor-bridge --crate-type staticlib --manifest-path "${REPO_ROOT}/crates/Cargo.toml"
fi

EDITOR_LIB="${OPENSCREEN_CARGO_RELEASE_DIR}/libopenscreen_win.a"
if [[ ! -f "${EDITOR_LIB}" ]]; then
  echo "Error: missing static library (${EDITOR_LIB})" >&2
  exit 1
fi

echo "==> Building OpenScreenApp (release)"
swift build -c release ${SWIFT_ARCH_ARGS[@]+"${SWIFT_ARCH_ARGS[@]}"} --package-path "${REPO_ROOT}/native/macos/OpenScreenApp"
BIN_DIR="$(swift build -c release ${SWIFT_ARCH_ARGS[@]+"${SWIFT_ARCH_ARGS[@]}"} --package-path "${REPO_ROOT}/native/macos/OpenScreenApp" --show-bin-path)"
BIN_PATH="${BIN_DIR}/OpenScreenApp"

if [[ ! -x "${BIN_PATH}" ]]; then
  echo "Error: missing release binary ${BIN_PATH}" >&2
  exit 1
fi

APP_BUNDLE="${OUT_DIR}/OpenScreen.app"
CONTENTS_DIR="${APP_BUNDLE}/Contents"
MACOS_DIR="${CONTENTS_DIR}/MacOS"
RESOURCES_DIR="${CONTENTS_DIR}/Resources"

rm -rf "${APP_BUNDLE}"
mkdir -p "${MACOS_DIR}" "${RESOURCES_DIR}"

cp "${BIN_PATH}" "${MACOS_DIR}/OpenScreenApp"
chmod +x "${MACOS_DIR}/OpenScreenApp"

cp "$OPENSCREEN_CARGO_RELEASE_DIR/openscreen-cli" "$OPENSCREEN_CARGO_RELEASE_DIR/openscreen-mcp" "$MACOS_DIR/"
bash "$SCRIPT_DIR/stage-native-runtime.sh" "$CONTENTS_DIR" "$MAC_FFMPEG_DIR" "$STT_DIR"

# The app and both CLI entry points resolve these shared render assets
# relative to Contents/MacOS. Preserve font licence files in the package.
for assets in wallpapers fonts cursors sounds mediapipe; do
  cp -R "${REPO_ROOT}/public/$assets" "${RESOURCES_DIR}/$assets"
done
cp -R "${REPO_ROOT}/src/i18n/locales" "${RESOURCES_DIR}/locales"
for catalog in "${REPO_ROOT}"/src/i18n/locales/*/timeline.json; do
  cmp "$catalog" "${RESOURCES_DIR}/locales/$(basename "$(dirname "$catalog")")/timeline.json"
done

# Brand logo & menu-bar tray icons matching v2.5.0
cp "${REPO_ROOT}/src/assets/openscreen-mark.png" "${RESOURCES_DIR}/openscreen-mark.png"
for icon in trayTemplate.png trayTemplate@2x.png rec-button.png openscreen.png; do
  if [[ -f "${REPO_ROOT}/public/${icon}" ]]; then
    cp "${REPO_ROOT}/public/${icon}" "${RESOURCES_DIR}/${icon}"
  fi
done

if [[ -f "${REPO_ROOT}/icons/icons/mac/icon.icns" ]]; then
  cp "${REPO_ROOT}/icons/icons/mac/icon.icns" "${RESOURCES_DIR}/AppIcon.icns"
elif [[ -f "${REPO_ROOT}/icons/icons/png/1024x1024.png" ]] && command -v iconutil >/dev/null 2>&1; then
  ICONSET_DIR="${OUT_DIR}/AppIcon.iconset"
  rm -rf "${ICONSET_DIR}"
  mkdir -p "${ICONSET_DIR}"
  sips -z 16 16     "${REPO_ROOT}/icons/icons/png/1024x1024.png" --out "${ICONSET_DIR}/icon_16x16.png" >/dev/null
  sips -z 32 32     "${REPO_ROOT}/icons/icons/png/1024x1024.png" --out "${ICONSET_DIR}/icon_16x16@2x.png" >/dev/null
  sips -z 128 128   "${REPO_ROOT}/icons/icons/png/1024x1024.png" --out "${ICONSET_DIR}/icon_128x128.png" >/dev/null
  sips -z 256 256   "${REPO_ROOT}/icons/icons/png/1024x1024.png" --out "${ICONSET_DIR}/icon_256x256.png" >/dev/null
  sips -z 512 512   "${REPO_ROOT}/icons/icons/png/1024x1024.png" --out "${ICONSET_DIR}/icon_512x512.png" >/dev/null
  iconutil -c icns "${ICONSET_DIR}" -o "${RESOURCES_DIR}/AppIcon.icns"
  rm -rf "${ICONSET_DIR}"
fi

printf 'APPL????' > "${CONTENTS_DIR}/PkgInfo"

# Record the active macOS SDK / Xcode build metadata just like Xcode-built .app bundles so
# macOS 26+ (Tahoe) recognizes native SDK 26 linkage while LSMinimumSystemVersion stays 13.0.
MACOS_SDK_VERSION="$(xcrun --sdk macosx --show-sdk-version 2>/dev/null || true)"
MACOS_SDK_BUILD="$(xcrun --sdk macosx --show-sdk-build-version 2>/dev/null || true)"
XCODE_BUILD="$(xcodebuild -version 2>/dev/null | awk '/^Build version / { print $3; exit }' || true)"

DT_SDK_PLIST_ENTRIES=""
if [[ -n "${MACOS_SDK_VERSION}" ]]; then
  DT_SDK_PLIST_ENTRIES+="  <key>DTPlatformName</key>
  <string>macosx</string>
  <key>DTPlatformVersion</key>
  <string>${MACOS_SDK_VERSION}</string>
  <key>DTSDKName</key>
  <string>macosx${MACOS_SDK_VERSION}</string>
"
fi
if [[ -n "${MACOS_SDK_BUILD}" ]]; then
  DT_SDK_PLIST_ENTRIES+="  <key>DTSDKBuild</key>
  <string>${MACOS_SDK_BUILD}</string>
"
fi
if [[ -n "${XCODE_BUILD}" ]]; then
  DT_SDK_PLIST_ENTRIES+="  <key>DTXcodeBuild</key>
  <string>${XCODE_BUILD}</string>
"
fi

cat > "${CONTENTS_DIR}/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>en</string>
  <key>CFBundleDisplayName</key>
  <string>OpenScreen</string>
  <key>CFBundleExecutable</key>
  <string>OpenScreenApp</string>
  <key>CFBundleIconFile</key>
  <string>AppIcon</string>
  <key>CFBundleIdentifier</key>
  <string>com.getopenscreen.OpenScreen</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>OpenScreen</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>$VERSION</string>
  <key>CFBundleVersion</key>
  <string>$BUILD_NUMBER</string>
  <key>OpenScreenVersion</key>
  <string>$VERSION</string>
  <key>LSMinimumSystemVersion</key>
  <string>13.0</string>
${DT_SDK_PLIST_ENTRIES}  <key>CFBundleDocumentTypes</key>
  <array>
    <dict>
      <key>CFBundleTypeName</key>
      <string>OpenScreen Project</string>
      <key>CFBundleTypeIconFile</key>
      <string>AppIcon</string>
      <key>CFBundleTypeRole</key>
      <string>Editor</string>
      <key>LSHandlerRank</key>
      <string>Owner</string>
      <key>LSItemContentTypes</key>
      <array>
        <string>com.getopenscreen.project</string>
      </array>
      <key>CFBundleTypeExtensions</key>
      <array>
        <string>openscreen</string>
      </array>
    </dict>
  </array>
  <key>UTExportedTypeDeclarations</key>
  <array>
    <dict>
      <key>UTTypeIdentifier</key>
      <string>com.getopenscreen.project</string>
      <key>UTTypeDescription</key>
      <string>OpenScreen Project</string>
      <key>UTTypeConformsTo</key>
      <array>
        <string>public.json</string>
        <string>public.data</string>
      </array>
      <key>UTTypeTagSpecification</key>
      <dict>
        <key>public.filename-extension</key>
        <array>
          <string>openscreen</string>
        </array>
        <key>public.mime-type</key>
        <array>
          <string>application/x-openscreen+json</string>
        </array>
      </dict>
    </dict>
  </array>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>NSAudioCaptureUsageDescription</key>
  <string>OpenScreen needs audio capture permission to record system audio.</string>
  <key>NSCameraUsageDescription</key>
  <string>OpenScreen captures your camera for picture-in-picture recordings.</string>
  <key>NSCameraUseContinuityCameraDeviceType</key>
  <true/>
  <key>NSMicrophoneUsageDescription</key>
  <string>OpenScreen records your microphone for narration and voiceovers.</string>
  <key>NSScreenCaptureUsageDescription</key>
  <string>OpenScreen captures screens and windows using ScreenCaptureKit.</string>
</dict>
</plist>
PLIST

echo "==> Verifying that every binary is ${ARCH}"
LIPO_ARCH="${ARCH/x64/x86_64}"
while IFS= read -r -d '' binary; do
  if file -b "$binary" | grep -q Mach-O && ! lipo "$binary" -verify_arch "$LIPO_ARCH"; then
    echo "Error: $binary is not built for $LIPO_ARCH" >&2
    exit 1
  fi
done < <(find "$CONTENTS_DIR" -type f -print0)

echo "==> Verifying static linkage of the Rust editor"
if otool -L "${MACOS_DIR}/OpenScreenApp" | grep -qE "openscreen_(win|core|app)"; then
  echo "Error: OpenScreenApp dynamically links the Rust editor" >&2
  exit 1
fi

ENTITLEMENTS="${REPO_ROOT}/macos.entitlements"
ZIP_PATH="${OUT_DIR}/OpenScreen-macOS-${ARCH}-${VERSION}.zip"
DMG_STAGE="${OUT_DIR}/dmg-staging"
DMG_PATH="${OUT_DIR}/OpenScreen-macOS-native.dmg"

if [[ -n "${SIGN_IDENTITY}" ]]; then
  echo "==> Developer ID signing OpenScreen.app (inside-out, hardened runtime)"
  # Sign nested dylibs/so first (both Frameworks/ and Contents/MacOS/, e.g. libwhisper/libggml
  # which may be 0644 instead of +111), then helper executables, then the outer .app bundle.
  for lib_dir in "${CONTENTS_DIR}/Frameworks" "${MACOS_DIR}"; do
    if [[ -d "${lib_dir}" ]]; then
      find "${lib_dir}" -type f \( -name "*.dylib" -o -name "*.so" \) -print0 | while IFS= read -r -d '' lib; do
        codesign --force --options runtime --timestamp --sign "${SIGN_IDENTITY}" "${lib}"
      done
    fi
  done
  find "${MACOS_DIR}" -type f -perm +111 ! -name "OpenScreenApp" ! -name "*.dylib" ! -name "*.so" -print0 | while IFS= read -r -d '' helper; do
    codesign --force --options runtime --timestamp --entitlements "${ENTITLEMENTS}" --sign "${SIGN_IDENTITY}" "${helper}"
  done
  codesign --force --options runtime --timestamp --entitlements "${ENTITLEMENTS}" --sign "${SIGN_IDENTITY}" "${APP_BUNDLE}"
  codesign --verify --deep --strict --verbose=2 "${APP_BUNDLE}"
else
  echo "==> Ad-hoc signing OpenScreen.app"
  codesign --force --deep --sign - "${APP_BUNDLE}"
  codesign --verify --deep --strict "${APP_BUNDLE}"
fi

plutil -lint "${CONTENTS_DIR}/Info.plist"
if [[ "$OPENSCREEN_MAC_CROSS" == 0 && "$("${MACOS_DIR}/OpenScreenApp" --version)" != "$VERSION" ]]; then
  echo "Error: packaged app did not report $VERSION" >&2
  exit 1
fi

rm -f "${ZIP_PATH}" "${ZIP_PATH}.sha256"
echo "==> Creating self-updater archive at ${ZIP_PATH}"
ditto -c -k --sequesterRsrc --keepParent "${APP_BUNDLE}" "${ZIP_PATH}"

if [[ "${DO_NOTARIZE}" -eq 1 && -n "${SIGN_IDENTITY}" ]]; then
  echo "==> Notarizing OpenScreen.app via notarytool"
  xcrun notarytool submit "${ZIP_PATH}" \
    --apple-id "${APPLE_ID:?APPLE_ID required for notarization}" \
    --team-id "${APPLE_TEAM_ID:?APPLE_TEAM_ID required for notarization}" \
    --password "${APPLE_APP_SPECIFIC_PASSWORD:?APPLE_APP_SPECIFIC_PASSWORD required for notarization}" \
    --wait
  echo "==> Stapling notarization ticket to OpenScreen.app"
  xcrun stapler staple "${APP_BUNDLE}"
  xcrun stapler validate "${APP_BUNDLE}"
  # Re-create the update ZIP from the stapled .app so self-updated installs include the ticket.
  rm -f "${ZIP_PATH}"
  ditto -c -k --sequesterRsrc --keepParent "${APP_BUNDLE}" "${ZIP_PATH}"
fi

rm -rf "${DMG_STAGE}" "${DMG_PATH}" "${DMG_PATH}.sha256"
mkdir -p "${DMG_STAGE}"
cp -R "${APP_BUNDLE}" "${DMG_STAGE}/"
ln -s /Applications "${DMG_STAGE}/Applications"

echo "==> Creating DMG at ${DMG_PATH}"
hdiutil create -volname "OpenScreen" -srcfolder "${DMG_STAGE}" -ov -format UDZO "${DMG_PATH}" >/dev/null
rm -rf "${DMG_STAGE}"

if [[ -n "${SIGN_IDENTITY}" ]]; then
  echo "==> Signing DMG with Developer ID"
  codesign --force --timestamp --sign "${SIGN_IDENTITY}" "${DMG_PATH}"
fi

if [[ "${DO_NOTARIZE}" -eq 1 && -n "${SIGN_IDENTITY}" ]]; then
  echo "==> Notarizing and stapling DMG"
  xcrun notarytool submit "${DMG_PATH}" \
    --apple-id "${APPLE_ID}" \
    --team-id "${APPLE_TEAM_ID}" \
    --password "${APPLE_APP_SPECIFIC_PASSWORD}" \
    --wait
  xcrun stapler staple "${DMG_PATH}"
  xcrun stapler validate "${DMG_PATH}"
  spctl -a -vv -t exec "${APP_BUNDLE}"
  spctl -a -vv -t install "${DMG_PATH}"
fi

(
  cd "${OUT_DIR}"
  shasum -a 256 "$(basename "${DMG_PATH}")" > "$(basename "${DMG_PATH}").sha256"
  shasum -a 256 "$(basename "${ZIP_PATH}")" > "$(basename "${ZIP_PATH}").sha256"
)

echo "==> Packaged successfully:"
ls -lh "${APP_BUNDLE}/Contents/MacOS/OpenScreenApp" "${DMG_PATH}" "${ZIP_PATH}"
