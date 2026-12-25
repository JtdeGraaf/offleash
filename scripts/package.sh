#!/usr/bin/env bash
# Builds Offleash and packs it in dist/ with everything an install needs. See docs/install.md.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/platform.sh

cargo="$(command -v cargo || echo "$HOME/.cargo/bin/cargo")"
version="$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml)"
name="offleash-$version-$platform-x64"
folder="dist/$name"

"$cargo" build --release --locked --package offleash-window
rm -rf "$folder" "$folder.zip" "$folder.tar.gz"
mkdir -p "$folder/skills"
cp "target/release/$program_file" docs/install.md "$folder/"
mv "$folder/install.md" "$folder/INSTALL.md"
cp -r skills/offleash-pr "$folder/skills/"
cp LICENSE NOTICE "$folder/"
# The hooks of this repository, for the folder that the guide installs to.
{
  echo "{"
  sed -n '/^  "hooks": {$/,$p' .claude/settings.json | sed 's|\.cargo/bin/offleash|.offleash/offleash|g'
} > "$folder/hooks.json"

if [ "$platform" = windows ]; then
  powershell -NoProfile -Command "Compress-Archive -Path '$folder' -DestinationPath '$folder.zip'"
else
  cp crates/offleash-window/assets/linux/offleash.desktop crates/offleash-window/assets/icon/offleash.svg "$folder/"
  tar -czf "$folder.tar.gz" -C dist "$name"
fi
echo "Packed $folder"
