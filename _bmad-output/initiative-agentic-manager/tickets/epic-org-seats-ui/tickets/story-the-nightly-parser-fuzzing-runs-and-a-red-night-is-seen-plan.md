---
title: 'The nightly parser fuzzing runs, and a red night is seen'
type: bugfix
ticket: 34
created: '2026-12-27'
status: built
baseline_revision: 'e740f47d560ba7e2e0226753bcf664fd6ce76310'
route: oneshot
route_source: auto
risk: medium
review: quick
review_source: pinned
lenses_ran: [quick]
review_loop_iteration: 0
followup_review_recommended: false
context:
  - '{project-root}/AGENTS.md'
warnings: []
deferred: []
source_seal: be73665fc8c9569bf3b2daee82a59df8ae49117dd089d11a372e13f61128fa90
---

<intent-contract>

## Intent

**Problem:** `fuzz-nightly` has failed in its cargo-afl setup step on all 14 runs since 2026-12-14, so no parser has been fuzzed in CI (DR-487), and nobody saw it, because nothing watches scheduled jobs (DR-488).

**Approach:** The setup step rebuilds the AFL++ runtime with `--force`, the faults that would follow it are fixed in the workflow, and each job is judged by a script that reads AFL's own execution count and says which of three things happened: setup failed, an input was found, or green with the executions. Every pull request gets a check, `fuzz-status`, that is red, naming the run, when the newest finished `fuzz-nightly` run on main failed, is missing or is older than 48 hours. No target, seed, limit or time is removed or loosened, and a parser fault stops the story.

</intent-contract>

## Implementation Notes

Oneshot: about 100 lines of workflow and script, plus tests; no file under any `src/`.

### Decisions

- **`--force`, not a dropped line.** `cargo install` only warns when its own runtime build fails. With the second line dropped, a missing runtime would show one step later, in the build of the targets. `cargo afl config --build --force` builds it in plain sight and panics when it cannot, so the job stops in the setup step. The cost is one more runtime build (under a minute).
- **Faults expected after the setup step, fixed before the first run:**
  - `actions/upload-artifact` refuses a path with a colon, and every AFL file is named `id:000000,...`: the findings would have been lost. They are packed into one tar file first.
  - `AFL_I_DONT_CARE_ABOUT_MISSING_CRASHES` silenced AFL's check of the kernel's `core_pattern`. On a runner that pipes cores to a handler, a crash can then be read as a timeout. The job now sets `core_pattern` to `core` and drops the variable, so AFL itself refuses to start if that did not work. This is stricter, not looser.
  - AFL++ skips a crashing seed with a warning when another seed is good. `AFL_CRASHING_SEEDS_AS_NEW_CRASH` makes it a saved crash.
- **The rules are two scripts in `.github/`** (as `docs_only.sh` is), tested from am-e2e with no network. `fuzz_status.sh` uses `jq`, which is on the runners and on macOS 15 and later. Anything it cannot read is red.
- **A job where AFL ended with an error, wrote no stats or did zero executions is "setup failed"**, with the reason. A finding is named first, whatever else happened.
- **`fuzz-status` is a workflow file of its own**, so a red one does not turn the `ci` run red. The age is counted from the run's `created_at`, so a re-run of an old run is not fresh. A cancelled newest run is red too: it fuzzed nothing to the end.

### What only CI can prove

That `--force` works on the runner, that the targets build and run under AFL, that `core_pattern` can be set, that the packed findings upload, and that the job's token may read the run list. The manager dispatches `fuzz-nightly` on this branch before the merge and on main after it.

### Red run

Before any change to a workflow or script. `CARGO_TARGET_DIR=~/cargo-target/s534 cargo nextest run -p am-e2e --test rule_14_fuzz_nightly --no-fail-fast`:

```
        FAIL [   0.009s] ( 1/21) am-e2e::rule_14_fuzz_nightly afl_is_not_told_to_overlook_crashes
        FAIL [   0.009s] (18/21) am-e2e::rule_14_fuzz_nightly the_status_job_alone_reads_actions_and_writes_nothing
        FAIL [   0.009s] (19/21) am-e2e::rule_14_fuzz_nightly the_setup_step_builds_the_runtime_again_only_by_force
        FAIL [   0.009s] (20/21) am-e2e::rule_14_fuzz_nightly the_status_check_runs_on_every_pull_request
        FAIL [   0.012s] (21/21) am-e2e::rule_14_fuzz_nightly the_readme_beside_the_crashes_is_not_a_finding
        FAIL [   0.015s] (16/21) am-e2e::rule_14_fuzz_nightly the_newest_run_is_found_in_any_order
        FAIL [   0.016s] ( 2/21) am-e2e::rule_14_fuzz_nightly every_job_ends_in_a_verdict_and_keeps_its_findings
        FAIL [   0.016s] ( 3/21) am-e2e::rule_14_fuzz_nightly neither_workflow_names_a_secret_and_every_action_is_pinned
        FAIL [   0.016s] ( 4/21) am-e2e::rule_14_fuzz_nightly a_green_run_older_than_48_hours_is_red_and_named
        FAIL [   0.016s] ( 5/21) am-e2e::rule_14_fuzz_nightly an_answer_that_cannot_be_read_is_red
        FAIL [   0.016s] ( 6/21) am-e2e::rule_14_fuzz_nightly a_run_in_progress_is_passed_over
        FAIL [   0.016s] ( 7/21) am-e2e::rule_14_fuzz_nightly a_newest_run_that_did_not_succeed_is_red_and_named
        FAIL [   0.017s] ( 8/21) am-e2e::rule_14_fuzz_nightly a_job_that_never_reached_the_fuzzer_is_red
        FAIL [   0.017s] ( 9/21) am-e2e::rule_14_fuzz_nightly no_finished_run_on_main_is_red
        FAIL [   0.017s] (10/21) am-e2e::rule_14_fuzz_nightly a_job_that_ran_and_found_nothing_is_green_with_its_executions
        FAIL [   0.017s] (11/21) am-e2e::rule_14_fuzz_nightly one_crash_or_one_hang_is_red_and_counted
        FAIL [   0.021s] (12/21) am-e2e::rule_14_fuzz_nightly a_fresh_green_night_is_green_and_named
        FAIL [   0.022s] (13/21) am-e2e::rule_14_fuzz_nightly a_job_with_no_executions_is_red
        FAIL [   0.022s] (14/21) am-e2e::rule_14_fuzz_nightly a_fuzzer_that_stopped_with_an_error_is_red_whatever_it_counted
        PASS [   0.008s] (15/21) am-e2e::rule_14_fuzz_nightly the_nightly_token_is_read_only
        PASS [   0.009s] (17/21) am-e2e::rule_14_fuzz_nightly the_pins_time_and_limits_are_unchanged
     Summary [   0.029s] 21 tests run: 2 passed, 19 failed, 0 skipped
```

The setup test on today's workflow: `left: ["cargo afl config --build"]  right: ["cargo afl config --build --force"]`. The scripts and `fuzz-status.yml` do not exist yet ("No such file or directory"). The two that pass hold what must not change.

### Red run, review round 1

New and tightened tests, before the fixes:

```
        FAIL [   0.009s] ( 7/25) am-e2e::rule_14_fuzz_nightly the_fuzz_step_makes_its_folder_and_keeps_afls_log
        FAIL [   0.020s] ( 2/25) am-e2e::rule_14_fuzz_nightly every_job_ends_in_a_verdict_and_keeps_its_findings
        FAIL [   0.037s] ( 6/25) am-e2e::rule_14_fuzz_nightly a_missing_time_is_red
        FAIL [   0.042s] ( 9/25) am-e2e::rule_14_fuzz_nightly a_green_job_needs_afls_log
        FAIL [   0.043s] (11/25) am-e2e::rule_14_fuzz_nightly a_seed_that_afl_skipped_is_a_finding
     Summary [   0.110s] 25 tests run: 20 passed, 5 failed, 0 skipped
```

## Review Triage Log

### 2026-12-27 — Review pass (round 1)
- verdicts: 6 findings — high 0, medium 3, low 3, false 0, maybe-false 0
- findings:
  - `[medium]` `[patch]` AFL does not create the parent `out/`, so every job would have stopped before fuzzing — confirmed in AFL++'s `setup_dirs_fds` (a plain `mkdir`, fatal on anything but EEXIST); `mkdir -p out`, with a test.
  - `[medium]` `[patch]` a seed that hangs is skipped with a warning and no file, and the job could be green — confirmed in `perform_dry_run`; the step keeps AFL's log and the verdict reads a skipped seed as a finding; no log is not green.
  - `[low]` `[patch]` `fuzz_status.sh` without a time counted from 0 and read an old green run as green — the default is gone; red, with a test.
  - `[low]` `[reject]` a re-run of a failed newest run is passed over while it runs — true for the minutes the re-run takes; the ticket says "newest finished run", and the re-run's own result then decides.
  - `[medium]` `[patch]` findings were not packed when a job was cancelled or ran out of time — pack and upload now follow the verdict's outcome, not `failure()`.
  - `[low]` `[patch]` the core_pattern test accepted any mention, and only two AFL variables were banned — the test now holds the exact command and the exact list of AFL variables.

### 2026-12-27 — Review pass (round 2, fresh reviewer)
- verdicts: 1 findings — high 0, medium 0, low 1, false 0, maybe-false 0
- findings:
  - `[low]` `[patch]` two tests would pass if `|| true` swallowed a script's exit code — both now match to the end of the line, and `fuzz-status.yml` may hold no `if:`. No workflow or script changed.

## Auto Run Result

- **Change:** the nightly fuzzing gets past its setup, each job is judged on AFL's own execution count, and every pull request shows a red, missing or stale night on main.
- **Files:** `.github/workflows/fuzz-nightly.yml` (setup, core dumps, AFL's log, verdict, packed findings); `.github/fuzz_verdict.sh` (one job's rule); `.github/workflows/fuzz-status.yml` and `.github/fuzz_status.sh` (the pull request check and its rule); `crates/am-e2e/tests/trust/rule_14_fuzz_nightly.rs` and its target in `crates/am-e2e/Cargo.toml`.
- **Review:** 7 findings in two rounds; 6 patched (3 medium, 3 low), 1 low rejected (a re-run is passed over while it runs), 0 deferred.
- **Follow-up review:** not recommended; round 2 found nothing in the workflows or scripts.
- **Verification:** the story's tests, `rule_14_fuzz_targets` and `trust_targets` pass; the fuzz targets type-check with the locked graph; both workflow files parse as YAML; `fuzz_status.sh` on today's real run list is red and names run 52085635048.
- **Residual risk:** no fuzz run has happened yet. Only the dispatch on this branch can prove the steps after the setup, and it may find a parser fault, which stops the story.

## Verification

**Commands:**
- `cargo nextest run -p am-e2e --test rule_14_fuzz_nightly --test rule_14_fuzz_targets --test trust_targets` -- expected: all pass
- `cargo check --manifest-path fuzz/Cargo.toml --locked --offline` -- expected: the targets type-check against today's am-extract

**Manual checks (if no CLI):**
- `fuzz-nightly` dispatched on `story/5-34`: five green jobs, each summary with its executions above zero. After the merge, the same on main, then `fuzz-status` is green on the next pull request.

## Finishes

- finished 2026-12-27T17:31:47Z, source be73665fc8c9
