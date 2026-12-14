#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
cargo build --release --locked
target="${CARGO_TARGET_DIR:-target}/release"
stage=$(mktemp -d)
app="$stage/Yomu.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp -X macos/Info.plist "$app/Contents/"
cp -X assets/Yomu.icns "$app/Contents/Resources/"
cp -X "$target/yomu" "$app/Contents/MacOS/"
codesign --force --sign - "$app"
codesign --verify "$app"
ditto --norsrc --noextattr "$app" "$target/Yomu.app"
app="$target/Yomu.app"
codesign --verify "$app"
printf '%s\n' "$app"
