#!/bin/sh
# Writes the release page text: how to install, then this version's changes.
set -eu
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
file="hwglance_${version}_amd64.deb"
cat <<EOF
## Install or update (Ubuntu 24.04 or newer, 64-bit)

1. Close HWGlance if it is running.
2. Download \`$file\` under **Assets** below.
3. Open a terminal in your download folder and run:
   \`\`\`
   sudo apt install ./$file
   \`\`\`
4. Start HWGlance from the menu, under System Tools.

A notice about \`_apt\` and "Permission denied" during the install is harmless.
To uninstall: \`sudo apt remove hwglance\`

## What's new
EOF
# The section for this version, without its heading.
awk -v v="## $version" '$0 == v { on = 1; next } /^## / { on = 0 } on' CHANGELOG.md
