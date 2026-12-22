#!/bin/sh
# Builds the Debian/Ubuntu package into target/.
set -eu
cd "$(dirname "$0")/.."
cargo build --release --locked
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
arch=$(dpkg --print-architecture)
d=$(mktemp -d)
install -Dm755 target/release/hwglance "$d/usr/bin/hwglance"
install -Dm644 packaging/hwglance.desktop "$d/usr/share/applications/hwglance.desktop"
install -Dm644 icon.svg "$d/usr/share/icons/hicolor/scalable/apps/hwglance.svg"
for s in 16 24 32 48 64 128; do
  install -Dm644 "packaging/icons/$s.png" "$d/usr/share/icons/hicolor/${s}x$s/apps/hwglance.png"
done
install -Dm644 packaging/io.github.brewchef.hwglance.policy "$d/usr/share/polkit-1/actions/io.github.brewchef.hwglance.policy"
install -Dm644 LICENSE "$d/usr/share/doc/hwglance/copyright"
mkdir "$d/DEBIAN"
# maskinblikk was the name up to 0.3.0
cat > "$d/DEBIAN/control" <<EOF
Package: hwglance
Version: $version
Architecture: $arch
Maintainer: BrewChef <30447284+BrewChef@users.noreply.github.com>
Homepage: https://github.com/BrewChef/hwglance
Section: utils
Priority: optional
Conflicts: maskinblikk
Replaces: maskinblikk
Recommends: pkexec
Depends: libc6 (>= 2.39), libgcc-s1, libgl1, libegl1, libx11-6, libx11-xcb1, libxcursor1, libxi6, libxkbcommon0, libxkbcommon-x11-0, libwayland-client0, libwayland-egl1
Description: A tidy overview of your hardware, with live sensors
 Shows processor, motherboard, memory, graphics, disks, network and sensors.
EOF
chmod 755 "$d"
dpkg-deb --root-owner-group -b "$d" "target/hwglance_${version}_$arch.deb"
