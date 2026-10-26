#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
launch=false
case "${1:-}" in
    --help)
        echo "Usage: scripts/dev-macos-app.sh [--open]"
        echo "Build a debug app in .local/dev/SloppyMouse.app without installing it."
        echo "--open explicitly launches it; quit the installed app first. No watch mode."
        exit 0 ;;
    --open) launch=true ;;
    '') ;;
    *) echo "Unexpected argument. Use --help." >&2; exit 2 ;;
esac
if [[ $# -gt 1 ]]; then echo "Unexpected arguments. Use --help." >&2; exit 2; fi
source scripts/lib/macos-app.sh
require_macos
mkdir -p .local/dev
lock="$PWD/.local/macos-dev.lock"
if ! mkdir "$lock" 2>/dev/null; then echo "Another dev build is active; inspect $lock if interrupted." >&2; exit 1; fi
stage=""
cleanup() {
    local result=$?
    trap - EXIT
    [[ -z "$stage" ]] || rm -rf "$stage"
    rmdir "$lock" 2>/dev/null || true
    exit "$result"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
stage=$(mktemp -d "$PWD/.local/dev/build.XXXXXX")
build_bundle debug "$stage/SloppyMouse.app"
# Do not replace a development bundle while any copy with that bundle ID runs.
if pgrep -x SloppyMouseMenuBar >/dev/null; then
    echo "Quit sloppyMouse before replacing/opening the dev bundle. Built candidate retained below." >&2
    echo "$stage/SloppyMouse.app" >&2
    stage=""
    exit 1
fi
if [[ -e .local/dev/SloppyMouse.app || -L .local/dev/SloppyMouse.app ]]; then
    backup=$(mktemp -d "$PWD/.local/dev/previous.XXXXXX")
    mv .local/dev/SloppyMouse.app "$backup/SloppyMouse.app"
    printf 'Previous dev app: %s/SloppyMouse.app\n' "$backup"
fi
mv "$stage/SloppyMouse.app" .local/dev/SloppyMouse.app
printf 'Debug app: %s/.local/dev/SloppyMouse.app\n' "$PWD"
printf 'Dev uses the same preferences and saved pairs; it is not an isolated user profile.\n'
if [[ "$launch" == true ]]; then open "$PWD/.local/dev/SloppyMouse.app"; fi
