---
title: 'v0.1 release gate'
type: feature
ticket: '13'
created: '2026-12-27'
status: built
baseline_revision: '55aa2a7b7836dcb248e98e186c5927e02a830273'
route: 'full'
route_source: 'auto'
risk: 'high'
review: 'quick'
review_source: 'pinned'
lenses_ran: ['quick']
review_loop_iteration: 0
followup_review_recommended: false
context: []
warnings: []
deferred: []
source_seal: 5a2e392509dbcfd6f37c7bcb0c7874039676f7325851ed0c95626a3c9d30600d
---

<intent-contract>

## Intent

**Problem:** Nothing decides mechanically whether a commit may be tagged v0.1.0, golden-local leaves no record of what it proved, and the golden run does not yet cover the schedule, the drop-folder input and the trigger chain.

**Approach:** `just golden-local` leaves an owner-only record named by the commit; `just release-check` checks the tree, the full gate, every trust and engine test file by directory, the register's release mode and that record, names every failure and prints the next command. A closing golden test runs the sample's whole chain on fakes.

## Boundaries & Constraints

**Always:** release-check runs every check even after one failed; it reads the test directories, never a list; every check compares with HEAD of the repository it runs in; the record holds only sha, clean, template, workflow, model, run id, result and repairs per step.

**Never:** release-check never runs golden-local, calls a model, opens the Keychain, uses the network itself, makes or pushes a tag, edits the register or takes any option. No agent runs golden-local. No workflow file, dependency, planning document or register edit. No test writes to the real `~/Library`. No department vocabulary in `crates/`.

## I/O & Edge-Case Matrix

| Scenario | Input / State | Expected Output / Behavior | Error Handling |
|----------|--------------|---------------------------|----------------|
| All good | clean HEAD = origin/main, checks green, good record | exit 0, HEAD and record sha on one line, the two tag commands | none |
| Untracked files | `.claude/worktrees/x` | still passes | none |
| Tree | changed tracked file; HEAD off origin/main | exit 1, each named | next: `git switch main`, `git pull --ff-only` |
| No record | no `<HEAD>.json` | exit 1; the newest other record's sha shown | next: golden-local step |
| Bad record | other sha, not clean, other template or workflow, other model, not a pass, 2 repairs on a step, no steps, mode not 600, a link, extra or missing field, not JSON | exit 1, each reason named, both shas shown | same |
| Suites | failing test in a file of `tests/trust/` or `tests/engine/`, listed as a target or not | exit 1, directory and file named | none |
| Gate or register | `just check` fails; `(assumed)` row; open must-close row due by 4.13 | exit 1, each row named | none |
| Several | all of the above at once | all named, exit 1 | none |
| Any argument | `--skip`, `--root x` | exit 2, nothing run | usage |
| Tree changes during the checks | HEAD or a tracked file differs at the end | exit 1, named | none |
| golden-local pass | run succeeded, only Drafts open | record, mode 600, folder 700, result `pass` | record not written: said, exit 1 |
| golden-local ends otherwise | failed, waiting, interrupted | result `fail`, replaces an older record of that commit | exit code unchanged |
| Tracked files or HEAD differ | at the start or the end of the run | `clean: false`, and said at the start | none |

</intent-contract>

## Code Map

- `crates/am-app/src/golden_local.rs` -- the command; two exits with code 0, only one is a pass
- `crates/am-domain/src/runtime.rs` -- `AppDataLayout`, every path in the app data dir
- `crates/am-app/src/runtime.rs` -- `ensure_private_dir`, `replace_file` (0600, rename)
- `xtask/src/main.rs`, `xtask/src/register.rs` -- tasks, flags, `Failure`, the release mode
- `crates/am-e2e/tests/golden/`, `tests/engine/support/{schedule,trigger}.rs` -- rigs for the chain test
- `crates/am-e2e/tests/trust/support/server.rs` -- rig for the pairing route test

## Tasks & Acceptance

**Execution:**
- [x] `xtask/tests/release_check.rs` -- matrix rows 1-10 on a temporary git repository, with stand-in `just` and `cargo` on PATH; one test with the real cargo on a tiny crate
- [x] `crates/am-app/tests/golden_local.rs` -- matrix rows 11-13, field set, canaries
- [x] `crates/am-e2e/tests/golden/golden_chain.rs` -- the chain and the loop variant
- [x] `crates/am-e2e/tests/trust/rule_15_pairing_routes.rs` -- no route issues a pairing code (DR-168)
- [x] `crates/am-app/src/golden_record.rs`, `golden_local.rs`, `main.rs`, `am-domain/src/runtime.rs` -- the record
- [x] `xtask/src/release_check.rs`, `main.rs`, `justfile` -- the gate
- [x] `Cargo.toml`, `Cargo.lock`, `fuzz/Cargo.lock` -- version 0.1.0
- [x] `docs/release-notes/v0.1.0.md`, `docs/rollback.md`, `docs/owner-checks/4-13-v0-1-release.md`

**Acceptance Criteria:**
- Given the sample on fakes, when Monday's fire is due, then the scheduled run, the run its completion starts and F1 succeed at chain depths the snapshot shows, with their caps, through the Owner's gate.
- Given the overlay's loop, when the chain comes back to a workflow in it, then one Failure item is open and no extra run exists.
- Given the shipped docs, then the release note states the five limits of the ticket and the owner-check gives the six commands in order.

## Design Notes

- **Options:** the root is the git repository of the working folder, so the gate needs no `--root` and has no test-only switch. The tests replace programs on PATH, never a check.
- **Recording is asked for:** `golden-local --record`, passed by the `just` recipe alone. The record names its template and workflow, and release-check takes only the sample's F1 (owner, 2026-12-27, on PR #309).
- **Repairs per step:** summed over a step's attempts (branch and review steps apart). AD-36 already allows an attempt only one repair, so counting per attempt could never refuse.
- **origin/main** is the local ref the owner's `git pull --ff-only` just updated; asking the server could open the Keychain through git's credential helper.
- **Reviewer model:** when it differs, `model` names both, which the gate refuses.
- **Drop folder:** a load into a table does not exist before epic 12 (`am-engine/src/sources.rs`). The chain test loads the shipped CSV with a labelled stand-in through the store's import command (tainted), and asserts that the real load still refuses, so it breaks when epic 12 ships.

## Red run

2026-12-27, before any source change (`CARGO_TARGET_DIR=~/cargo-target/s413`).

`cargo nextest run -p xtask --test release_check --no-fail-fast`:

```text
FAIL [   0.009s] (14/19) xtask::release_check the_release_note_and_the_rollback_note_say_what_the_ticket_asks
FAIL [   0.009s] (15/19) xtask::release_check the_gate_starts_only_what_it_should
FAIL [   0.009s] (16/19) xtask::release_check the_workspace_version_is_0_1_0
FAIL [   0.009s] (17/19) xtask::release_check the_owner_check_gives_the_commands_in_order
FAIL [   0.010s] (18/19) xtask::release_check the_recipe_runs_the_task_alone
FAIL [   0.320s] ( 1/19) xtask::release_check a_missing_program_is_a_failure
FAIL [   0.324s] ( 2/19) xtask::release_check a_record_with_a_field_missing_or_no_json_is_refused
FAIL [   0.324s] ( 3/19) xtask::release_check a_changed_tracked_file_and_a_head_off_origin_main_are_refused
FAIL [   0.324s] ( 4/19) xtask::release_check a_failing_gate_or_directory_is_named
FAIL [   0.324s] ( 5/19) xtask::release_check a_record_others_can_read_or_a_link_is_refused
FAIL [   0.324s] ( 6/19) xtask::release_check a_good_commit_passes_and_the_tag_commands_come_next
FAIL [   0.325s] ( 7/19) xtask::release_check several_failures_are_all_named
FAIL [   0.326s] ( 8/19) xtask::release_check a_tree_that_changes_while_the_checks_run_is_refused
FAIL [   0.327s] ( 9/19) xtask::release_check a_record_that_does_not_prove_head_is_refused_with_its_reason
FAIL [   0.328s] (10/19) xtask::release_check a_failing_test_in_an_added_file_fails_the_real_run
FAIL [   0.328s] (11/19) xtask::release_check a_test_file_listed_nowhere_is_named_and_an_empty_directory_refused
FAIL [   0.329s] (12/19) xtask::release_check assumed_and_due_register_rows_are_named
FAIL [   0.330s] (13/19) xtask::release_check a_commit_with_no_record_is_refused_and_an_older_records_sha_is_shown
PASS [   0.667s] (19/19) xtask::release_check any_argument_is_refused_and_nothing_runs
Summary [   0.668s] 19 tests run: 1 passed, 18 failed, 0 skipped
```

`cargo nextest run -p am-e2e --test rule_golden_local --test rule_15_pairing_routes --no-fail-fast`:

```text
FAIL [   0.012s] ( 5/12) am-e2e::rule_golden_local the_command_and_the_recipes_exist
PASS [   0.482s] (12/12) am-e2e::rule_15_pairing_routes no_route_issues_or_shows_a_pairing_code
Summary [   0.482s] 12 tests run: 11 passed, 1 failed, 0 skipped
```

`cargo check -p am-app --tests` (the record tests do not compile yet):

```text
error[E0560]: struct `GoldenContext` has no field named `source`
error: could not compile `am-app` (test "golden_local_template_origin") due to 1 previous error
```

`cargo nextest run -p am-e2e --test golden_chain`, before its fixtures existed:

```text
FAIL [   0.017s] (1/2) am-e2e::golden_chain golden_chain
FAIL [   0.017s] (2/2) am-e2e::golden_chain the_loop_variant_ends_with_one_failure_and_no_extra_run
Summary [   0.018s] 2 tests run: 0 passed, 2 failed, 0 skipped
```

Two were green without a source change, as they prove what is already built: the pairing sweep (a copy, DR-168) and, once its fixtures were written by hand, the chain. `any_argument_...` was green only because the task did not exist; it now also asks for the task's own words.

The copied pairing sweep was seen to bite with a throwaway change of `am-server` (health issued a code), reverted at once:

```text
FAIL [   0.176s] (1/1) am-e2e::rule_15_pairing_routes no_route_issues_or_shows_a_pairing_code
Summary [   0.180s] 1 test run: 0 passed, 1 failed, 0 skipped
```

The owner's changes on PR #309, before their source change (`cargo nextest run -p xtask -p am-app --test release_check --test golden_local --no-fail-fast`; the first failures printed):

```text
FAIL [   2.085s] (12/84) am-app::golden_local a_pass_leaves_an_owner_only_record_of_the_commit
FAIL [   1.559s] (56/84) xtask::release_check a_good_commit_passes_and_the_tag_commands_come_next
FAIL [   1.165s] (60/84) xtask::release_check a_record_that_does_not_prove_head_is_refused_with_its_reason
FAIL [   0.986s] (66/84) xtask::release_check an_untracked_source_file_is_a_warning
FAIL [   0.012s] (71/84) xtask::release_check the_shell_and_the_ui_carry_the_workspace_version
FAIL [   1.445s] (75/84) xtask::release_check a_second_change_while_the_checks_run_is_named_too
```

`the_recipe_runs_the_workflow_the_gate_asks_for` is not among them: it only ties the recipe to the example record.

## Implementation Notes

- The builder wrote the gate and the record itself; one subagent wrote the golden chain (tests and fixtures only). The workflow's two implementation subagents were not used.
- A record is written for every run that was made, `fail` too, so a later failure replaces an earlier pass of the same commit.
- `just check` already runs the injection pack: its `test` recipe is `cargo nextest run` with no filter, `rule_08_injection_pack` is a listed target of a default member, and `trust_targets.rs` fails when a trust file has no target or the recipe gets a filter.
- `f2-d1` is offered no table tool, so on a real model its seat could not read the rows it is told to summarise. The snapshot shows it as it is; for Sofia, not changed here.
- DR-168's row is not edited here (the dispatch forbids register edits), though the ticket says this PR closes it. Until it is closed, release-check refuses.
- `crates/am-desktop/tauri.conf.json`, `web/package.json` and the project's own two entries in `web/package-lock.json` say 0.1.0 (owner, on PR #309: the version string only).

## Plan Change Log

- 2026-12-27, owner's answers on PR #309, relayed by the coordinator: (1) repairs stay counted over all attempts of a step; (2) release-check accepts only a record of workflow `f1` of `templates/samples/company-a`, so the record carries `template` and `workflow`; (3) the version strings of the shell and the UI follow the workspace. DR-168 is closed by Sofia's docs PR after the merge.

## Review Triage Log

### 2026-12-27 — Review pass (round 1)

11 findings: high 1, medium 4, low 6; 8 patched, 3 rejected.

| Finding | Verdict | Route |
| --- | --- | --- |
| A run that went on past a failed branch was a pass | high | patch: `unfinished()`; test seen failing under a mutation |
| An older pass outlives a later run that left no record | medium | patch: removed as a new run starts; test seen failing under a mutation |
| The record is read once, before the long checks | medium | patch: read again at the end; test seen failing first |
| An `#[ignore]`d trust or engine test passes unseen | medium | patch: `no_trust_or_engine_test_is_ignored` (none exists today) |
| nextest variables can loosen the runs | medium | patch: `NEXTEST_*` removed; test seen failing first |
| A second change while the checks run is not named | low | patch; test seen failing first |
| Untracked source files are not mentioned | low | patch: a warning, as the ticket says untracked files do not fail it; test seen failing first |
| Release note: "nothing passes a review gate without you" | low | patch: false for an AI review |
| The sha is the checkout's, not the binary's | low | reject: the recipe builds just before; doc comment corrected |
| `--record` works for any shipped workflow | low | rejected then; fixed after the owner's answer on PR #309: the record names both and release-check takes only the sample's F1 |
| An existing records folder keeps its mode | low | reject: the file is 600, and every app folder behaves so |

### 2026-12-27 — Review pass (round 2, fresh reviewer)

5 findings: high 1, medium 1, low 3; all patched.

| Finding | Verdict | Route |
| --- | --- | --- |
| A review still unclear after its repair could be in a pass | high | patch: `unfinished()` reads the verdicts and failed repaired attempts; test seen failing first |
| Rollback note: a widening Undo or Restore is refused, not asked about | medium | patch |
| Owner check: order of the printed lines | low | patch |
| Next command for a file with no target would pass | low | patch: `just check`; test seen failing first |
| Files marked assume-unchanged or skip-worktree count as clean | low | patch in release-check; test seen failing first |

### 2026-12-27 — Verify-only pass (fresh reviewer: the round-2 fixes and the owner's changes on PR #309)

3 findings, all low: a stale comment on `RECORD_OPTION` (patched); a hidden file's finding did not say how to clear it (patched); the record's own `clean` does not look for hidden files, so a file flagged, changed for the run, restored and unflagged is missed (accepted: it takes a deliberate flag and its undoing, and release-check looks itself).

## Auto Run Result

`just release-check` decides whether HEAD may be tagged v0.1.0, `just golden-local` leaves the record it reads, and `just golden` runs the sample's weekly chain and its loop. Version 0.1.0; release, rollback and owner-check notes written.

- Verification: the whole suite after round 1's review started (5172 passed, 8 skipped, all repo checks clean); after both rounds the touched targets (100 passed) and clippy; then the commit gate.
- Not done: release-check was not run on this repository, and golden-local was not run (the owner's).
- Open: DR-168 has to be closed in the register before the final golden-local run, or release-check refuses.
- Follow-up review recommended: no.

## Verification

**Commands:**
- `cargo nextest run -p xtask -p am-app -p am-domain -p am-e2e` -- expected: all pass
- `just golden` -- expected: both targets pass
- `just check` (git's pre-commit) -- expected: green

## Finishes

- finished 2026-12-26T21:17:22Z, source 13df9c256a3d
- finished 2026-12-26T21:48:02Z, source 5a2e392509db
