#!/bin/sh
# Claude Code PreToolUse hook (owner, 2026-12-03): on a story branch, blocks a
# file-tool edit under crates/*/src/, xtask/src/ or web/src/ until the story's
# plan has a red-run log section. Logic: check_red_run_logged.py beside this
# script (JSON payload on stdin; exit 2 blocks, exit 0 allows).
if ! command -v python3 >/dev/null 2>&1; then
    echo "Blocked: python3 is not available, so this edit cannot be checked against the plan's red-run log." >&2
    exit 2
fi
exec python3 -I "$(dirname "$0")/check_red_run_logged.py"
