#!/usr/bin/env bash
# Prints the release notes of one folder in changelog, such as unreleased or 0.5.0. Stops at a line it can't read.
set -euo pipefail
folder="${1:?Usage: bash scripts/release-notes.sh unreleased|<version>}"
cd "$(dirname "$0")/../changelog"

declare -A notes=([New]="" [Better]="" [Fixed]="")
shopt -s nullglob
for file in "$folder"/*; do
  if [ "$file" = "$folder/README.md" ]; then continue; fi
  found=0
  while IFS= read -r line || [ "$line" != "" ]; do
    line="${line%$'\r'}"
    if [ "$line" = "" ]; then continue; fi
    if [[ "$file" != *.md || ! "$line" =~ ^(New|Better|Fixed):\ ([^ ].*)$ ]]; then
      echo "changelog/$file: every line must be 'New: ...', 'Better: ...' or 'Fixed: ...', in a file that ends in .md." >&2
      exit 1
    fi
    notes[${BASH_REMATCH[1]}]+="- ${BASH_REMATCH[2]}"$'\n'
    found=1
  done < "$file"
  if [ "$found" = 0 ]; then
    echo "changelog/$file is empty." >&2
    exit 1
  fi
done

for kind in New Better Fixed; do
  if [ "${notes[$kind]}" != "" ]; then
    printf '## %s\n\n%s\n' "$kind" "${notes[$kind]}"
  fi
done
