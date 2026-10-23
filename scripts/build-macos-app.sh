#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ "$(uname -s)" != Darwin ]]; then
    echo "The menu-bar app requires macOS." >&2
    exit 1
fi
output="$PWD/.local/SloppyMouse.app"
if [[ -e "$output" ]]; then
    echo "Move the existing .local/SloppyMouse.app aside before rebuilding." >&2
    exit 1
fi
cargo build --locked --release
swift build --package-path macos -c release
bin=$(swift build --package-path macos -c release --show-bin-path)
mkdir -p .local
stage=$(mktemp -d "$PWD/.local/menu-bar-build.XXXXXX")
trap 'rm -rf "$stage"' EXIT
app="$stage/SloppyMouse.app"
mkdir -p "$app/Contents/"{MacOS,Helpers,Resources}
cp "$bin/SloppyMouseMenuBar" "$app/Contents/MacOS/"
cp target/release/sloppymouse "$app/Contents/Helpers/"
cp macos/Info.plist "$app/Contents/"
cp docs/*.md "$app/Contents/Resources/"
# Local ad-hoc signatures only; no developer credentials or distribution service.
codesign --force --sign - "$app/Contents/Helpers/sloppymouse"
codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"
mv "$app" "$output"
printf 'Built %s\nOpen it explicitly; following starts disabled.\n' "$output"
