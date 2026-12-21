#!/usr/bin/env bash
# Install an independently verified QA ZIP on a dedicated Mac. Never reset other bundle IDs.
set -euo pipefail

usage() {
  echo "Usage: bash qa-clean-install.sh ZIP SHA256 [--check | --reset-microphone | --reset-tcc]" >&2
  exit 2
}
[[ "$(uname -s)" == Darwin && $# -ge 2 && $# -le 3 ]] || usage
archive=$1
expected=$(printf '%s' "$2" | tr '[:upper:]' '[:lower:]')
mode=${3:-install}
case "$mode" in
  install|--check|--reset-microphone|--reset-tcc) ;;
  *) usage ;;
esac
[[ -f "$archive" && "$expected" =~ ^[0-9a-f]{64}$ ]] || usage
[[ "$(shasum -a 256 "$archive" | awk '{print $1}')" == "$expected" ]] || {
  echo "Unexpected archive SHA-256" >&2
  exit 1
}
bundle=com.getopenscreen.OpenScreen
target=/Applications/OpenScreen.app
stage=$(mktemp -d /private/tmp/openscreen-install.XXXXXXXX)
trap '[[ "$stage" == /private/tmp/openscreen-install.???????? ]] && rm -rf -- "$stage"' EXIT
ditto -x -k "$archive" "$stage"
verify_identity() {
  [[ -d "$1" && ! -L "$1" && -x "$1/Contents/MacOS/OpenScreenApp" ]] || return 1
  [[ "$(/usr/libexec/PlistBuddy -c 'Print CFBundleIdentifier' "$1/Contents/Info.plist")" == "$bundle" ]]
}
verify_identity "$stage/OpenScreen.app"
codesign --verify --deep --strict "$stage/OpenScreen.app"
if [[ -e "$target" || -L "$target" ]]; then
  verify_identity "$target" || { echo "Refusing unexpected install path" >&2; exit 1; }
fi
if [[ "$mode" == --check ]]; then
  echo "Verified archive, bundle identity and signature. No installation or TCC changes."
  exit 0
fi
if pgrep -ix OpenScreenApp >/dev/null; then
  echo "Quit OpenScreen before replacing the app." >&2
  exit 1
fi
[[ -w /Applications ]] || { echo "Cannot write to /Applications" >&2; exit 1; }
if [[ -d "$target" ]]; then
  backup=$(mktemp -d "$HOME/openscreen-qa-backup.XXXXXXXX")
  ditto -c -k --keepParent "$target" "$backup/previous.zip"
  unzip -tq "$backup/previous.zip"
  echo "Previous app archived at $backup/previous.zip"
  mv "$target" "$stage/previous.inactive"
fi
if ! mv "$stage/OpenScreen.app" "$target" || ! codesign --verify --deep --strict "$target"; then
  if [[ -d "$target" ]]; then mv "$target" "$stage/failed.inactive"; fi
  if [[ -d "$stage/previous.inactive" ]]; then mv "$stage/previous.inactive" "$target"; fi
  exit 1
fi
shasum -a 256 "$target/Contents/MacOS/OpenScreenApp"
if [[ "$mode" == --reset-microphone ]]; then
  tccutil reset Microphone "$bundle"
elif [[ "$mode" == --reset-tcc ]]; then
  for service in Microphone Camera ScreenCapture Accessibility; do
    tccutil reset "$service" "$bundle"
  done
fi
