#!/usr/bin/env bash
# Usage: docs_only.sh <event> <base commit>
# Prints `macos=false` only for a pull_request whose changed files (base..HEAD)
# are a non-empty list and ALL under docs/ or _bmad-output/. Every other case
# (push, any other event, an empty list, an unusable base, any git failure)
# prints `macos=true`: the macOS job runs unless this says otherwise. Always
# exits 0.
event="${1:-}"
base="${2:-}"

if [ "$event" != "pull_request" ] || [ -z "$base" ]; then
  echo "macos=true"; exit 0
fi
if ! files="$(git diff --no-renames --name-only "$base" HEAD 2>/dev/null)"; then
  echo "macos=true"; exit 0
fi
if [ -z "$files" ]; then
  echo "macos=true"; exit 0
fi
if printf '%s\n' "$files" | grep -qv -e '^docs/' -e '^_bmad-output/'; then
  echo "macos=true"
else
  echo "macos=false"
fi
exit 0
