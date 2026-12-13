#!/bin/sh
# Claude Code PreToolUse hook (story 1.2 build hook, R7; owner, 2026-12-13):
# makes sure an agent's `git commit` reaches git's pre-commit hook
# (.githooks/pre-commit, enabled with `just install-hooks`), which runs
# `just check`. It never builds: only instant checks, refused at once.
# Registered in .claude/settings.json for the Bash and terminal tools with a
# 300 s timeout (a timed-out hook lets the command run; the script refuses on
# its own after 60 s); the logic is check_before_commit.py beside this script
# (JSON payload on stdin; exit 2 blocks, exit 0 allows). Any other exit of
# that script (a syntax error, a crash) blocks too.
if ! command -v python3 >/dev/null 2>&1; then
    echo "Blocked: python3 is not available, so this command cannot be checked for a git commit." >&2
    exit 2
fi
if python3 -I "$(dirname "$0")/check_before_commit.py"; then
    exit 0
fi
exit 2
