#!/usr/bin/env bash
# Stage the LGPL FFmpeg shared build and the same Whisper server as the desktop
# releases. A clean install must have no dependency on the builder's home.
set -euo pipefail

contents="$1"
sdk="$2"
stt="$3"
bin="$contents/MacOS"
libs="$contents/Frameworks"
mkdir -p "$libs" "$contents/Resources/Licenses"

# Set by package-macos-native.sh when this Mac cannot run the binaries it packages.
cross="${OPENSCREEN_MAC_CROSS:-0}"

if [[ "$cross" == 1 ]]; then
  grep -a 'libavutil license: LGPL version' "$sdk/lib/libavutil.dylib" >/dev/null || {
    echo "Expected the LGPL shared FFmpeg SDK" >&2
    exit 1
  }
  cp "$sdk/COPYING.LGPLv2.1" "$contents/Resources/Licenses/FFmpeg.txt"
else
  "$sdk/bin/ffmpeg" -L 2>&1 | grep -i 'Lesser General Public License' >/dev/null || {
    echo "Expected the LGPL shared FFmpeg SDK" >&2
    exit 1
  }
  "$sdk/bin/ffmpeg" -L > "$contents/Resources/Licenses/FFmpeg.txt" 2>&1
fi
printf '\nBuild source: https://ffmpeg.org/releases/ffmpeg-8.1.2.tar.xz\nBuild instructions: https://github.com/getopenscreen/openscreen/blob/feat/native-openscreen-core/scripts/fetch-ffmpeg-macos.mjs\n' >> "$contents/Resources/Licenses/FFmpeg.txt"
cp "$sdk/bin/ffmpeg" "$bin/ffmpeg"
cp "$sdk/bin/ffprobe" "$bin/ffprobe"

# Keep each install name at the major version referenced by the SDK.
for name in avcodec avdevice avfilter avformat avutil swresample swscale; do
  src="$sdk/lib/lib$name.dylib"
  soname="$(basename "$(otool -D "$src" | sed -n 2p)")"
  cp -L "$src" "$libs/$soname"
  chmod u+w "$libs/$soname"
  install_name_tool -id "@rpath/$soname" "$libs/$soname"
done
for target in "$libs"/*.dylib "$bin/ffmpeg" "$bin/ffprobe" "$bin/OpenScreenApp" "$bin/openscreen-cli" "$bin/openscreen-mcp"; do
  relative="@executable_path/../Frameworks"
  if [[ "$target" == *.dylib ]]; then relative="@loader_path"; fi
  while IFS= read -r dep; do
    if [[ -f "$libs/$(basename "$dep")" ]]; then
      install_name_tool -change "$dep" "$relative/$(basename "$dep")" "$target"
    fi
  done < <(otool -L "$target" | sed -E '1d;s/^[[:space:]]+//;s/ \(compatibility version.*$//')
  if otool -L "$target" | sed 1d | grep -E '[[:space:]]/(Users|opt|usr/local|private|tmp)/' >/dev/null; then
    echo "Unexpected external runtime dependency: $target" >&2
    exit 1
  fi
  codesign --force --sign - "$target"
done

cp "$stt/whisper-stt-server" "$bin/"
for file in "$stt"/lib{ggml*,whisper*,parakeet*}.dylib; do
  if [[ -f "$file" ]]; then cp -L "$file" "$bin/"; fi
done
if [[ -f "$stt/libonnxruntime.dylib" ]]; then
  cp -L "$stt/libonnxruntime.dylib" "$libs/libonnxruntime.dylib"
  chmod u+w "$libs/libonnxruntime.dylib"
  install_name_tool -id "@rpath/libonnxruntime.dylib" "$libs/libonnxruntime.dylib"
  if otool -L "$libs/libonnxruntime.dylib" | sed 1d | grep -E '[[:space:]]/(Users|opt|usr/local|private|tmp)/' >/dev/null; then
    echo "Unexpected external runtime dependency: $libs/libonnxruntime.dylib" >&2
    exit 1
  fi
  codesign --force --sign - "$libs/libonnxruntime.dylib"
fi
if [[ "$cross" == 1 ]]; then
  echo "Run checks skipped: these binaries need an Apple Silicon Mac"
  exit 0
fi
"$bin/ffmpeg" -version >/dev/null
"$bin/ffprobe" -version >/dev/null
# The server has no --help flag. Its model check proves dyld loaded all STT libraries.
usage="$("$bin/whisper-stt-server" --help 2>&1 || true)"
[[ "$usage" == *"OPENSCREEN_WHISPER_MODEL is required"* ]] || { echo "$usage" >&2; exit 1; }
