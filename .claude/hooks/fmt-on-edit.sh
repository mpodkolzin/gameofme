#!/bin/bash
# PostToolUse hook for Edit and Write: format the workspace after a Rust file changes.
# Reads the hook payload on stdin. Never blocks: a file that does not parse yet is left alone.
export PATH="$HOME/.cargo/bin:$PATH"

file=$(jq -r '.tool_response.filePath // .tool_input.file_path // empty')
case "$file" in
  *.rs) ;;
  *) exit 0 ;;
esac

cd "${CLAUDE_PROJECT_DIR:-$(dirname "$0")/../..}" || exit 0
cargo fmt --all 2>/dev/null
exit 0
