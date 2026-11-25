#!/bin/bash
# Shared packaging only. Callers own installation and launch policy.
require_macos() {
    if [[ "$(uname -s)" != Darwin ]]; then
        echo "The menu-bar app requires macOS." >&2
        exit 1
    fi
}

build_bundle() {
    local configuration="$1" app="$2" rust_profile bin
    if [[ "$configuration" == release ]]; then
        cargo build --locked --release
        rust_profile=release
    else
        cargo build --locked
        rust_profile=debug
    fi
    swift build --package-path macos -c "$configuration"
    bin=$(swift build --package-path macos -c "$configuration" --show-bin-path)
    mkdir -p "$app/Contents/"{MacOS,Helpers,Resources}
    cp "$bin/SloppyMouseMenuBar" "$app/Contents/MacOS/"
    cp "target/$rust_profile/sloppymouse" "$app/Contents/Helpers/"
    cp macos/Info.plist "$app/Contents/"
    cp macos/Resources/AppIcon.icns "$app/Contents/Resources/"
    cp docs/*.md "$app/Contents/Resources/"
    # Local ad-hoc signing; no credentials or distribution service.
    codesign --force --sign - "$app/Contents/Helpers/sloppymouse"
    codesign --force --sign - "$app"
    codesign --verify --deep --strict "$app"
}
