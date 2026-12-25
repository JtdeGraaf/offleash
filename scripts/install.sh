#!/usr/bin/env bash
# Installs Offleash to ~/.cargo/bin, also while Claude sessions are using the installed one, and its skill for Claude Code.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/platform.sh

cargo="$(command -v cargo || echo "$HOME/.cargo/bin/cargo")"
program="$HOME/.cargo/bin/$program_file"

"$cargo" build --release --locked --package offleash-window
if [ -f "$program" ]; then
  # A running program can't be overwritten, but it can be renamed. The second name is for when the
  # previous version is still running too.
  mv -f "$program" "$program.old" 2>/dev/null || mv -f "$program" "$program.older"
fi
cp "target/release/$program_file" "$program"
mkdir -p "$HOME/.claude/skills/offleash-pr"
cp skills/offleash-pr/* "$HOME/.claude/skills/offleash-pr/"
echo "Installed $program. Restart Offleash to use it."
