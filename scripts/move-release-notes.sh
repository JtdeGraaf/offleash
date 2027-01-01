#!/usr/bin/env bash
# Moves the notes in changelog/unreleased to the folder of a version. The release pipeline uses it.
set -euo pipefail
version="${1:?Usage: bash scripts/move-release-notes.sh <version>}"
cd "$(dirname "$0")/../changelog"

shopt -s nullglob
for file in unreleased/*; do
  # It has to stay. Git takes a folder without files for a renamed one, and then puts the notes of pull requests that are
  # merged later in the folder of this version.
  if [ "$file" = unreleased/README.md ]; then continue; fi
  mkdir -p "$version"
  git mv "$file" "$version/"
done
