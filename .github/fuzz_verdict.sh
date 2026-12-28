#!/usr/bin/env bash
# Usage: fuzz_verdict.sh <target> <AFL output folder> <outcome of the fuzz step>
# Judges one fuzz-nightly job (story 5.34) and says which of three things
# happened, on stdout and in the job's summary. AFL's log is read from
# `<AFL output folder>.log`.
#   an input was found   AFL saved a crash or a hang,          exit 1
#                        or skipped a seed
#   setup failed         the target did not run to the end     exit 1
#   green                it ran, with AFL's execution count    exit 0
# A finding is named first, whatever else went wrong. Anything unreadable is
# "setup failed", never green.
target="${1:-}"
out="${2:-}"
outcome="${3:-}"
log="$out.log"

say() {
  echo "$1"
  if [ -n "${GITHUB_STEP_SUMMARY:-}" ]; then echo "$1" >> "$GITHUB_STEP_SUMMARY"; fi
}

saved() { # the files AFL saved in its folders of this name (not its README)
  [ -d "$out" ] || { echo 0; return; }
  find "$out" -type f -path "*/$1/*" ! -name README.txt | wc -l | tr -d ' '
}

crashes="$(saved crashes)"
hangs="$(saved hangs)"
execs=""
stats="$out/default/fuzzer_stats"
if [ -f "$stats" ]; then
  execs="$(sed -n 's/^execs_done *: *\([0-9][0-9]*\) *$/\1/p' "$stats")"
fi

if [ "$crashes" != 0 ] || [ "$hangs" != 0 ]; then
  say "$target: an input was found: $crashes crash(es) and $hangs hang(s) after ${execs:-an unknown number of} executions. The inputs are in this run's artifact fuzz-findings-$target."
  exit 1
fi
# AFL skips a seed that runs out of time with a line in its log and no file.
if grep -aEq 'results in a timeout|Skipped [1-9][0-9]* test cases' "$log" 2>/dev/null; then
  say "$target: an input was found: a seed in fuzz/seeds/ ran out of time or crashed. AFL's log in this run's artifact fuzz-findings-$target names it."
  exit 1
fi
if [ "$outcome" != "success" ]; then
  say "$target: setup failed: the fuzz step ended as '${outcome:-unknown}' after ${execs:-0} executions; the log of the first red step says why."
  exit 1
fi
if ! [[ "$execs" =~ ^[0-9]*[1-9][0-9]*$ ]]; then
  say "$target: setup failed: AFL reports no executions, so the target never ran."
  exit 1
fi
if [ ! -s "$log" ]; then
  say "$target: setup failed: AFL's log is missing, so a skipped seed would go unseen."
  exit 1
fi
say "$target: green, $execs executions, no crash and no hang."
