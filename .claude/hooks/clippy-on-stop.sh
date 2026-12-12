#!/bin/bash
# Stop and SubagentStop hook: run clippy when Rust files have uncommitted changes, and send
# the warnings back to the agent (exit 2) so it fixes them before it finishes.
# Reads the hook payload on stdin.
export PATH="$HOME/.cargo/bin:$PATH"

# Already continuing because of this hook: let the agent stop, so it cannot loop forever
# (for example a read-only agent that cannot fix what clippy reports).
if [ "$(jq -r '.stop_hook_active // false')" = "true" ]; then
  exit 0
fi

cd "${CLAUDE_PROJECT_DIR:-$(dirname "$0")/../..}" || exit 0

# Nothing to check unless a Rust file is modified, staged or untracked.
if [ -z "$(git status --porcelain -- '*.rs' 2>/dev/null)" ]; then
  exit 0
fi

if output=$(cargo clippy --all-targets --quiet -- -D warnings 2>&1); then
  exit 0
fi

{
  echo "cargo clippy --all-targets -- -D warnings failed."
  echo "If you can edit files, fix these before finishing; otherwise report them."
  echo
  echo "$output" | tail -n 80
} >&2
exit 2
