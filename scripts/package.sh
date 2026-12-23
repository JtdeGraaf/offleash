#!/usr/bin/env bash
# Builds Offleash and puts it in dist/, in a zip with everything an install needs. See docs/install.md.
set -euo pipefail
cd "$(dirname "$0")/.."

cargo="$(command -v cargo || echo "$HOME/.cargo/bin/cargo")"
version="$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml)"
name="offleash-$version-windows-x64"
folder="dist/$name"

"$cargo" build --release --locked --package offleash-window
rm -rf "$folder" "$folder.zip"
mkdir -p "$folder/skills"
cp target/release/offleash.exe "$folder/"
cp docs/install.md "$folder/INSTALL.md"
cp -r skills/offleash-pr "$folder/skills/"
# The hooks of this repository, for the folder that the guide installs to.
sed 's|\.cargo/bin/offleash\.exe|.offleash/offleash.exe|g' .claude/settings.json | python -c '
import json, sys
print(json.dumps({"hooks": json.load(sys.stdin)["hooks"]}, indent=2))' > "$folder/hooks.json"
powershell -NoProfile -Command "Compress-Archive -Path '$folder' -DestinationPath '$folder.zip'"
echo "Packed $folder.zip"
