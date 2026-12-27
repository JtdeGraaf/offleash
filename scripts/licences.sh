#!/usr/bin/env bash
# Prints the licences of everything that is built into Offleash. Most of them ask for that.
set -euo pipefail
cd "$(dirname "$0")/.."

cargo="$(command -v cargo || echo "$HOME/.cargo/bin/cargo")"
sources=("${CARGO_HOME:-$HOME/.cargo}"/registry/src/*/)

declare -A packages_with texts
while IFS='|' read -r package licence; do
  # Such as `serde v1.0.230 (proc-macro)`. The crates of Offleash itself have a folder there.
  read -r name version kind <<< "$package"
  [[ "$kind" == *[/\\]* ]] && continue
  echo "$name ${version#v}: ${licence:-see its own licence below}"
  for source in "${sources[@]}"; do
    while IFS= read -r file; do
      hash="$(tr -d '\r' < "$file" | sha256sum | cut -c 1-64)"
      packages_with[$hash]+="$name ${version#v}, "
      texts[$hash]="$file"
    done < <(find "$source$name-${version#v}" -maxdepth 2 -type f \
      \( -iname 'licen[sc]e*' -o -iname 'copying*' -o -iname 'notice*' \) 2> /dev/null | sort)
  done
done < <("$cargo" tree --package offleash-window --edges normal --prefix none --locked --format '{p}|{l}' \
  | sed 's/ (\*)$//' | sort -u)

# The same text is there once, for all packages that have it.
for hash in $(printf '%s\n' "${!texts[@]}" | sort); do
  printf '\n%s\n%s\n%s\n\n' "$(printf '=%.0s' {1..80})" "${packages_with[$hash]%, }" "$(printf '=%.0s' {1..80})"
  tr -d '\r' < "${texts[$hash]}"
done
