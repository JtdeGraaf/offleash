#!/usr/bin/env bash
# Installs Offleash to ~/.cargo/bin, also while Claude sessions are using the installed one, and its skill for Claude Code.
set -euo pipefail
cd "$(dirname "$0")/.."

cargo="$(command -v cargo || echo "$HOME/.cargo/bin/cargo")"
program="$HOME/.cargo/bin/offleash.exe"

"$cargo" build --release --locked --package offleash-window
if [ -f "$program" ]; then
  # Windows can't overwrite a running program, but it can rename it. The second name is for when the
  # previous version is still running too.
  mv -f "$program" "$program.old" 2>/dev/null || mv -f "$program" "$program.older"
fi
cp target/release/offleash.exe "$program"
mkdir -p "$HOME/.claude/skills/offleash-pr"
cp skills/offleash-pr/SKILL.md "$HOME/.claude/skills/offleash-pr/SKILL.md"
echo "Installed $program. Restart Offleash to use it."
