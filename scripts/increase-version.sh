#!/usr/bin/env bash
# Increases the version in Cargo.toml and Cargo.lock, and prints the new one. The release pipeline uses it.
set -euo pipefail
cd "$(dirname "$0")/.."

current="$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml)"
if [[ ! "$current" =~ ^([0-9]+)\.([0-9]+)\.([0-9]+)$ ]]; then
  echo "The version in Cargo.toml must be three numbers, but it is '$current'." >&2
  exit 1
fi
major="${BASH_REMATCH[1]}" minor="${BASH_REMATCH[2]}" patch="${BASH_REMATCH[3]}"

case "${1:-}" in
  patch) new="$major.$minor.$((patch + 1))" ;;
  minor) new="$major.$((minor + 1)).0" ;;
  major) new="$((major + 1)).0.0" ;;
  *)
    echo "Usage: bash scripts/increase-version.sh patch|minor|major" >&2
    exit 1
    ;;
esac

sed -i "s/^version = \"$current\"$/version = \"$new\"/" Cargo.toml
# In Cargo.lock the version is on the line after the name.
sed -i "/^name = \"offleash-/{n;s/^version = \"$current\"$/version = \"$new\"/}" Cargo.lock
echo "$new"
