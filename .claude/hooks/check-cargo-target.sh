#!/bin/sh
# Claude Code PreToolUse hook (owner, 2026-12-03, after the 3.16 test-writing
# subagents' scratch copies): blocks a cargo / cargo-nextest / just / rustc /
# rustdoc command that would build a copy of the workspace (any manifest outside
# the main checkout, a linked worktree included) against the shared
# CARGO_TARGET_DIR. Logic: check_cargo_target.py beside this script (JSON
# payload on stdin; exit 2 blocks, exit 0 allows).
if ! command -v python3 >/dev/null 2>&1; then
    echo "Blocked: python3 is not available, so this command cannot be checked against the shared build cache rule." >&2
    exit 2
fi
exec python3 -I "$(dirname "$0")/check_cargo_target.py"
