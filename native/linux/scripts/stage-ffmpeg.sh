#!/usr/bin/env bash
# Stage only the linked sonames and the matching tools from the audited SDK.
set -euo pipefail

sdk="${1:?missing FFmpeg SDK}"
prefix="${2:?missing staging prefix}"
bin="$prefix/bin"
lib="$bin/helper-ffmpeg"
mkdir -p "$lib" "$prefix/share/licenses/ffmpeg"
install -m 0644 "$sdk/LICENSE.txt" "$prefix/share/licenses/ffmpeg/"
for name in avcodec avformat avfilter avutil avdevice swscale swresample; do
  so="$(readlink -f "$sdk/lib/lib$name.so")"
  soname="$(patchelf --print-soname "$so")"
  [[ "$soname" =~ ^lib$name\.so\.[0-9]+$ ]]
  install -m 0755 "$so" "$lib/$soname"
  patchelf --set-rpath '$ORIGIN' "$lib/$soname"
done
install -m 0755 "$sdk/bin/ffmpeg" "$sdk/bin/ffprobe" "$bin/"
for file in openscreen-pipewire-helper ffmpeg ffprobe openscreen-linux openscreen-cli openscreen-mcp; do
  patchelf --set-rpath '$ORIGIN/helper-ffmpeg' "$bin/$file"
  deps="$(env -u LD_LIBRARY_PATH ldd "$bin/$file")"
  if [[ "$deps" == *'not found'* || "$deps" != *'/helper-ffmpeg/libavcodec.so.'* ]]; then
    echo "$file does not resolve its bundled FFmpeg dependencies" >&2
    exit 1
  fi
done
"$bin/ffprobe" -version > /dev/null
# Require a working software fallback, not just an encoder name in a list.
"$bin/ffmpeg" -nostdin -loglevel error -f lavfi -i color=size=320x240 -frames:v 1 -c:v libopenh264 -f null -
