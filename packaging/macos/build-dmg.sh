#!/bin/sh
# Builds HWGlance.app for both kinds of Mac and packs it in target/hwglance-<version>.dmg.
# Runs on a Mac. The app is signed without a certificate, which Apple Silicon needs to run it at all.
set -eu
cd "$(dirname "$0")/../.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
export MACOSX_DEPLOYMENT_TARGET=11.0
rustup target add aarch64-apple-darwin x86_64-apple-darwin
cargo build --release --locked --target aarch64-apple-darwin --target x86_64-apple-darwin

rm -rf target/dmg
app=target/dmg/HWGlance.app/Contents
mkdir -p "$app/MacOS" "$app/Resources"
lipo -create -output "$app/MacOS/hwglance" target/aarch64-apple-darwin/release/hwglance target/x86_64-apple-darwin/release/hwglance
cp packaging/macos/hwglance.icns "$app/Resources/"
sed "s/@VERSION@/$version/" packaging/macos/Info.plist > "$app/Info.plist"
codesign --force --sign - target/dmg/HWGlance.app
codesign --verify --strict target/dmg/HWGlance.app
ln -s /Applications target/dmg/Applications
hdiutil create -volname HWGlance -srcfolder target/dmg -format UDZO -ov "target/hwglance-$version.dmg"
