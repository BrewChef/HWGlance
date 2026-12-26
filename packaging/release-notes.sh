#!/bin/sh
# Writes the release page text: how to install, then this version's changes.
set -eu
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
file="hwglance_${version}_amd64.deb"
setup="hwglance-${version}-setup.exe"
dmg="hwglance-${version}.dmg"
cat <<EOF
## Linux: install or update (Ubuntu 24.04 or newer, 64-bit)

1. Close HWGlance if it is running.
2. Download \`$file\` under **Assets** below.
3. Open a terminal in your download folder and run:
   \`\`\`
   sudo apt install ./$file
   \`\`\`
4. Start HWGlance from the menu, under System Tools.

A notice about \`_apt\` and "Permission denied" during the install is harmless.
To uninstall: \`sudo apt remove hwglance\`

## Windows: install or update (Windows 10 or 11, 64-bit)

1. Close HWGlance if it is running.
2. Download \`$setup\` under **Assets** below and run it. It installs for your user only, without administrator rights.
3. The first time, Windows SmartScreen may say the publisher is unknown, because the program is not signed with a paid certificate. Choose **More info**, then **Run anyway**.
4. Start HWGlance from the Start menu.

To uninstall: Settings → Apps → Installed apps → HWGlance → Uninstall.

## Mac: install or update (macOS 11 or newer, Apple Silicon and Intel)

1. Quit HWGlance if it is running.
2. Download \`$dmg\` under **Assets** below, open it and drag HWGlance to **Applications**.
3. Open HWGlance from Applications. The first time, macOS says it cannot check the app, because it is not signed with a paid certificate. Close the message, go to **System Settings → Privacy & Security**, scroll down to **Security** and choose **Open Anyway**. The button is there for about an hour after you tried to open the app.

To uninstall: drag HWGlance from Applications to the Trash.

## Check the download (optional)

\`SHA256SUMS\` under **Assets** lists a SHA-256 checksum for each file. It shows that your copy is complete and identical to the published one.

- Linux: put \`SHA256SUMS\` in the download folder and run \`sha256sum --check --ignore-missing SHA256SUMS\`. Each file you downloaded should say **OK**.
- Windows: in PowerShell, run \`Get-FileHash .\\$setup\` and compare the result with the line for \`$setup\` in \`SHA256SUMS\`.
- Mac: in Terminal, run \`shasum -a 256 $dmg\` in the download folder and compare the result with the line for \`$dmg\`.

## What's new
EOF
# The section for this version, without its heading.
awk -v v="## $version" '$0 == v { on = 1; next } /^## / { on = 0 } on' CHANGELOG.md
