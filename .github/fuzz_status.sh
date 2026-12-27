#!/usr/bin/env bash
# Usage: fuzz_status.sh <run list> <now, in epoch seconds>
# The rule behind the `fuzz-status` check (story 5.34, DR-488). The run list
# is GitHub's answer for fuzz-nightly.yml's runs, as a JSON file. The newest
# finished run on main decides: green (exit 0) only when it succeeded and was
# created at most 48 hours ago; red (exit 1), naming the run, otherwise, and
# red when there is no such run or the list cannot be read. Says so on stdout
# and in the job's summary.
said="$(jq -r --argjson now "${2:-}" '
  [.workflow_runs[] | select(.head_branch == "main" and .status == "completed")]
  | if length == 0 then
      "red: there is no finished fuzz-nightly run on main."
    else
      max_by(.created_at | fromdateiso8601)
      | "fuzz-nightly run \(.id) on main (\(.created_at), \(.html_url))" as $run
      | if .conclusion != "success" then
          "red: \($run) ended as \(.conclusion)."
        elif $now - (.created_at | fromdateiso8601) > 48 * 3600 then
          "red: \($run) passed, but it is older than 48 hours: the nightly schedule may have stopped."
        else
          "green: \($run) passed."
        end
    end
' "${1:-}" 2>/dev/null)" || said=""
said="${said:-red: the list of fuzz-nightly runs could not be read.}"

echo "$said"
if [ -n "${GITHUB_STEP_SUMMARY:-}" ]; then echo "$said" >> "$GITHUB_STEP_SUMMARY"; fi
[[ "$said" == "green: "* ]]
