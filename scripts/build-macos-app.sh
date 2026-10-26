#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ "${1:-}" == --help && $# == 1 ]]; then
    echo "Usage: scripts/build-macos-app.sh"
    echo "Build the current local checkout in release mode and install /Applications/SloppyMouse.app."
    echo "Preserve the previous app; never fetch Git changes, run tests, or launch following."
    exit 0
fi
if [[ $# != 0 ]]; then echo "Unexpected arguments. Use --help." >&2; exit 2; fi
source scripts/lib/macos-app.sh
require_macos
mkdir -p .local
# Prevent two installers from replacing each other's candidate or rollback bundle.
lock="$PWD/.local/macos-install.lock"
if ! mkdir "$lock" 2>/dev/null; then
    echo "Another install is active, or a previous install was interrupted. Inspect $lock before removing it." >&2
    exit 1
fi
stage=""
transaction=""
old_moved=false
committed=false
cleanup() {
    local result=$?
    trap - EXIT
    if [[ "$old_moved" == true && "$committed" != true ]]; then
        if [[ ! -e /Applications/SloppyMouse.app ]]; then
            mv "$transaction/Previous.app" /Applications/SloppyMouse.app || \
                echo "Restore the retained app from $transaction/Previous.app" >&2
        else
            echo "Previous app retained at $transaction/Previous.app; replacement needs inspection." >&2
        fi
    fi
    [[ -z "$stage" ]] || rm -rf "$stage"
    # Keep transaction contents on failure or when they contain the previous app.
    [[ -z "$transaction" ]] || rmdir "$transaction" 2>/dev/null || true
    rmdir "$lock" 2>/dev/null || true
    exit "$result"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
stage=$(mktemp -d "$PWD/.local/macos-release.XXXXXX")
build_bundle release "$stage/SloppyMouse.app"
# Stage on the destination filesystem before stopping the installed app.
# No sudo: an unwritable /Applications fails without touching the current app.
transaction=$(mktemp -d /Applications/.sloppymouse-install.XXXXXX)
ditto "$stage/SloppyMouse.app" "$transaction/SloppyMouse.app"
codesign --verify --deep --strict "$transaction/SloppyMouse.app"
if [[ -L /Applications/SloppyMouse.app ]]; then
    echo "Refusing to replace a symlink at /Applications/SloppyMouse.app." >&2
    exit 1
fi
# The dev bundle shares this bundle ID. Target the captured installed PID, not the ID.
for pid in $(pgrep -f '^/Applications/SloppyMouse[.]app/Contents/MacOS/SloppyMouseMenuBar( |$)' || true); do
    osascript -l JavaScript -e '
        ObjC.import("AppKit");
        function run(argv) {
            const app = $.NSRunningApplication.runningApplicationWithProcessIdentifier(Number(argv[0]));
            if (!app || app.isNil()) return;
            const path = ObjC.unwrap(app.executableURL.path);
            if (path !== "/Applications/SloppyMouse.app/Contents/MacOS/SloppyMouseMenuBar") {
                throw new Error("Installed process identity changed; refusing to quit it.");
            }
            if (!app.terminate) throw new Error("The installed app refused a graceful quit request.");
        }
    ' "$pid"
done
for ((attempt=0; attempt<10; attempt++)); do
    if ! pgrep -f '^/Applications/SloppyMouse[.]app/Contents/(MacOS/SloppyMouseMenuBar|Helpers/sloppymouse)( |$)' >/dev/null; then break; fi
    sleep 1
done
if pgrep -f '^/Applications/SloppyMouse[.]app/Contents/(MacOS/SloppyMouseMenuBar|Helpers/sloppymouse)( |$)' >/dev/null; then
    echo "App/helper still running. Installation stopped; no process was force-killed." >&2
    exit 1
fi
if [[ -e /Applications/SloppyMouse.app ]]; then
    mv /Applications/SloppyMouse.app "$transaction/Previous.app"
    old_moved=true
fi
mv "$transaction/SloppyMouse.app" /Applications/SloppyMouse.app
codesign --verify --deep --strict /Applications/SloppyMouse.app
cmp "$stage/SloppyMouse.app/Contents/MacOS/SloppyMouseMenuBar" /Applications/SloppyMouse.app/Contents/MacOS/SloppyMouseMenuBar
cmp "$stage/SloppyMouse.app/Contents/Helpers/sloppymouse" /Applications/SloppyMouse.app/Contents/Helpers/sloppymouse
committed=true
printf 'Installed current local source: /Applications/SloppyMouse.app\n'
if [[ "$old_moved" == true ]]; then printf 'Previous app: %s/Previous.app\n' "$transaction"; fi
printf 'Open explicitly: open /Applications/SloppyMouse.app\nAd-hoc signing may require granting macOS permissions again.\n'
