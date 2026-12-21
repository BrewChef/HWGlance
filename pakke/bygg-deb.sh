#!/bin/sh
# Bygger installasjonspakken for Debian/Ubuntu. Legger den i target/.
set -eu
cd "$(dirname "$0")/.."
cargo build --release --locked
v=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
d=$(mktemp -d)
install -Dm755 target/release/maskinblikk "$d/usr/bin/maskinblikk"
install -Dm644 pakke/maskinblikk.desktop "$d/usr/share/applications/maskinblikk.desktop"
install -Dm644 ikon.svg "$d/usr/share/icons/hicolor/scalable/apps/maskinblikk.svg"
for s in 16 24 32 48 64 128; do
  install -Dm644 "pakke/ikoner/$s.png" "$d/usr/share/icons/hicolor/${s}x$s/apps/maskinblikk.png"
done
install -Dm644 LICENSE "$d/usr/share/doc/maskinblikk/copyright"
mkdir "$d/DEBIAN"
cat > "$d/DEBIAN/control" <<SLUTT
Package: maskinblikk
Version: $v
Architecture: $(dpkg --print-architecture)
Maintainer: BrewChef <30447284+BrewChef@users.noreply.github.com>
Homepage: https://github.com/BrewChef/maskinblikk
Section: utils
Priority: optional
Depends: libc6 (>= 2.39), libgcc-s1, libgl1, libegl1, libx11-6, libx11-xcb1, libxcursor1, libxi6, libxkbcommon0, libxkbcommon-x11-0, libwayland-client0, libwayland-egl1
Description: Ryddig oversikt over maskinvaren
 Viser prosessor, hovedkort, minne, grafikk, disker, nettverk og sensorer.
SLUTT
chmod 755 "$d"
dpkg-deb --root-owner-group -b "$d" "target/maskinblikk_${v}_$(dpkg --print-architecture).deb"
