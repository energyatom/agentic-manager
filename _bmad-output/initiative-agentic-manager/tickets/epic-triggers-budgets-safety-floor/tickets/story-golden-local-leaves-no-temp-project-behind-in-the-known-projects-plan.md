---
title: 'golden-local leaves no temp project behind in the known projects'
type: bugfix
ticket: '51'
created: '2026-12-24'
status: built
baseline_revision: 'ea0638bad37965f544d70f0d97abe9dd44cc769f'
route: 'oneshot'
route_source: 'auto'
risk: 'low'
review: 'none'
review_source: 'pinned'
lenses_ran: []
review_loop_iteration: 0
followup_review_recommended: false
context: []
warnings: []
deferred: []
source_seal: 1917a53f1c4888425c3ae789c3b6c186fa52de3c72629ac1a4c68ecdd623a53c
---

<intent-contract>

## Intent

**Problem:** Each golden-local run records its scratch copy among the projects this Mac knows, and nothing takes it off, so the Account commands list dozens of dead temp paths (register DR-419).

**Approach:** golden-local takes its own scratch project off the known projects when it finishes (success, failure, Ctrl-C) and leaves the run's journal where the printed commands read it. The Account commands (`add`, `change`, `remove`, `migrate`) give the known projects that no longer exist as one count and still name every other project they could not reach. `remove` still refuses without `--force` while any project could not be checked.

</intent-contract>

## Implementation Notes

Oneshot: about 100 lines of code, in `am-app` alone.

**How a project is unregistered while its journal stays (AD-32).** The known projects are the runtime folders' root records (`<runtime folder>/root`), with the base's root index as their cache. Unregistering removes the scratch project's index line and its root record, under the base's lock, in the one module that writes both (`am-app::runtime`), and touches nothing else in the runtime folder.
- AD-32 already has a runtime folder that holds a `state.db` and no root record: a backup restored on another Mac. An open there records the root (`Class::SecondMac`), and `find_runtime` (`status`, `lineage`, `audit`) finds the folder by the `project_id` in `company.yaml` alone. So the printed commands keep working, and no AD changes.
- The index line goes first, the record last: a crash between the two leaves the record, which is authoritative, and the next open rebuilds the index from it. The other order would leave an index line with no readable record, which an open refuses.
- Rejected: a second runtime base for scratch projects (the printed `agentic status --project` would not find the journal); a "temporary" mark in the record that the scan skips (a project served from there later could enable a child that runs as the owner, unseen by the Account commands' check).
- Consequence: `agentic gate --project <scratch>` run later opens the project, so this Mac knows it again until its folder is gone. From then on it is in the count.

**Gone or not reached (AD-32).** A recorded root is gone only when its volume is mounted and its file id is absent, so `ProjectIdentity::locate` decides. An unmounted volume, a folder that moved, a folder with no `company.yaml` and an identity tool that fails are all still named. The words are built once per command, before its prompts: the lookup is one tool call per missing project and must not run under `user.lock`. The recheck under the lock compares the projects themselves, never the words, so a count that stays equal hides no change.

**Ctrl-C.** The run and the gate already answer signals (story 3.11) and return. Between them (the copy, seeding, the baseline) the default action would end the process with the project recorded, so golden-local listens for the same four signals from before the copy is made, on macOS as `stop_watch` does, and starts nothing further once one came.

`tickets.py find` fails on this epic (two plans carry ticket 18), so the entry was read from `tickets.toml` directly.

### Red run

Before any change under `src/`, 2026-12-24, on the baseline's source:

`CARGO_TARGET_DIR=/Users/hiteshmamgain/cargo-target/s451 cargo nextest run -p am-app --no-fail-fast --test golden_local --test accounts_gone_projects --test accounts_remove --test accounts_change --test accounts_migrate --test user_accounts`

```
FAIL [   1.199s] ( 48/202) am-app::accounts_gone_projects one_gone_project_alone_still_refuses_a_remove
thread 'one_gone_project_alone_still_refuses_a_remove' (5539645) panicked at crates/am-app/tests/accounts_gone_projects.rs:206:5:
agentic: these projects this Mac knows could not be reached, and each might name the Account 'cloud': /private/var/folders/lg/918txq0s3vx0bvss7zd33lph0000gn/T/.tmp65MWiV/projects/dead-0. No Account was removed; make them reachable and run the command again, or run `agentic accounts remove cloud --force` to remove it without checking them
FAIL [   5.759s] ( 92/202) am-app::accounts_migrate a_renamed_entry_shows_and_records_the_references_to_its_new_id
thread 'a_renamed_entry_shows_and_records_the_references_to_its_new_id' (5539833) panicked at crates/am-app/tests/accounts_migrate.rs:2283:5:
FAIL [   1.570s] (140/202) am-app::golden_local ctrl_c::leaves_no_scratch_project_known_whenever_it_comes
thread 'ctrl_c::leaves_no_scratch_project_known_whenever_it_comes' (5540463) panicked at crates/am-app/tests/golden_local.rs:2602:13:
FAIL [   2.020s] (148/202) am-app::golden_local no_ending_leaves_the_scratch_project_known
thread 'no_ending_leaves_the_scratch_project_known' (5540506) panicked at crates/am-app/tests/golden_local.rs:2376:9:
assertion `left == right` failed: succeeds: the known projects
FAIL [   1.877s] (157/202) am-app::golden_local the_printed_gate_command_still_decides_what_waits
thread 'the_printed_gate_command_still_decides_what_waits' (5540575) panicked at crates/am-app/tests/golden_local.rs:2402:5:
FAIL [  18.989s] (201/202) am-app::accounts_gone_projects gone_projects_are_a_count_and_an_unmounted_one_is_named
thread 'gone_projects_are_a_count_and_an_unmounted_one_is_named' (5539642) panicked at crates/am-app/tests/accounts_gone_projects.rs:149:9:
Summary [  27.740s] 202 tests run: 196 passed, 6 failed, 1 skipped
```

Two tests of `accounts_gone_projects` guard what must not change and passed already: a project the identity tools cannot place is named, and another project gone behind the same count refuses the remove.

The Ctrl-C test failed again once unregistering was in and the signal listener was not: its "in the run" case was correct except for one expectation of mine (an interrupted run stays `running` in the journal, resumable, story 3.11), which was corrected; its "before the run" case then failed on a scratch project still known (`golden_local.rs:2602`), and passes with the listener.

### Red run, extension of 2026-12-24

Before any source change for the extension below, on the merge of `origin/main` (story 4.53):

`CARGO_TARGET_DIR=/Users/hiteshmamgain/cargo-target/s451 cargo nextest run -p am-app --no-fail-fast --test golden_local --test accounts_gone_projects --test accounts_migrate --test accounts_orphans`

```
FAIL [   1.277s] ( 1/97) am-app::accounts_gone_projects one_gone_project_alone_still_refuses_a_remove
thread 'one_gone_project_alone_still_refuses_a_remove' (6258493) panicked at crates/am-app/tests/accounts_gone_projects.rs:207:5:
FAIL [   6.517s] (49/97) am-app::accounts_migrate a_renamed_entry_shows_and_records_the_references_to_its_new_id
thread 'a_renamed_entry_shows_and_records_the_references_to_its_new_id' (6258602) panicked at crates/am-app/tests/accounts_migrate.rs:2326:5:
FAIL [   0.883s] (64/97) am-app::golden_local a_panic_leaves_no_scratch_project_known
thread 'a_panic_leaves_no_scratch_project_known' (6259034) panicked at crates/am-app/tests/golden_local.rs:2436:5:
FAIL [   2.690s] (80/97) am-app::accounts_orphans many_projects_that_cannot_be_checked_are_a_count_and_two_names
thread 'many_projects_that_cannot_be_checked_are_a_count_and_two_names' (6259006) panicked at crates/am-app/tests/accounts_orphans.rs:531:5:
FAIL [  16.126s] (96/97) am-app::accounts_gone_projects gone_projects_are_a_count_and_an_unmounted_one_is_named
thread 'gone_projects_are_a_count_and_an_unmounted_one_is_named' (6258494) panicked at crates/am-app/tests/accounts_gone_projects.rs:150:5:
Summary [  18.251s] 97 tests run: 92 passed, 5 failed, 0 skipped
```

`CARGO_TARGET_DIR=/Users/hiteshmamgain/cargo-target/s451 cargo nextest run -p am-app --test projects_forget`

```
error[E0432]: unresolved imports `am_app::cli::ProjectsContext`, `am_app::cli::projects`
  --> crates/am-app/tests/projects_forget.rs:15:36
error: could not compile `am-app` (test "projects_forget") due to 1 previous error
```

### Red run, review lows of 2026-12-24

Before any source change for the four lows below, on b297211:

`CARGO_TARGET_DIR=/Users/hiteshmamgain/cargo-target/s451 cargo nextest run -p am-app --no-fail-fast --test projects_forget --test accounts_remove`

```
FAIL [   2.272s] (16/29) am-app::projects_forget a_project_whose_record_cannot_be_looked_up_is_named
thread 'a_project_whose_record_cannot_be_looked_up_is_named' (6792896) panicked at crates/am-app/tests/projects_forget.rs:378:9:
FAIL [   5.008s] (18/29) am-app::projects_forget a_folder_that_comes_back_meanwhile_is_kept
thread 'a_folder_that_comes_back_meanwhile_is_kept' (6792808) panicked at crates/am-app/tests/projects_forget.rs:531:5:
FAIL [   4.532s] (19/29) am-app::projects_forget a_removal_that_fails_is_not_recorded_as_done
thread 'a_removal_that_fails_is_not_recorded_as_done' (6792907) panicked at crates/am-app/tests/projects_forget.rs:349:5:
  left: ["ok", "failed"]
 right: ["started", "failed"]
FAIL [   3.833s] (22/29) am-app::projects_forget without_a_typed_yes_nothing_changes
thread 'without_a_typed_yes_nothing_changes' (6793052) panicked at crates/am-app/tests/projects_forget.rs:414:9:
assertion `left == right` failed: typed ahead: Taking these projects, whose folders no longer exist, ...
FAIL [   8.088s] (23/29) am-app::accounts_remove without_the_id_and_yes_nothing_happens
thread 'without_the_id_and_yes_nothing_happens' (6792788) panicked at crates/am-app/tests/accounts_remove.rs:651:5:
not refused: [
    "yes typed ahead [\"remove\", \"cloud\"]: exit 0",
    "yes typed ahead [\"remove\", \"cloud\", \"--keep-key\"]: exit 0",
FAIL [   5.755s] (24/29) am-app::projects_forget ctrl_c_between_removals_stops_there
thread 'ctrl_c_between_removals_stops_there' (6792962) panicked at crates/am-app/tests/projects_forget.rs:321:5:
FAIL [  43.253s] (29/29) am-app::projects_forget forgets_every_gone_project_and_deletes_no_data
thread 'forgets_every_gone_project_and_deletes_no_data' (6793000) panicked at crates/am-app/tests/projects_forget.rs:272:9:
Summary [  47.899s] 29 tests run: 22 passed, 7 failed, 0 skipped
```

## Extension (owner, 2026-12-24)

Asked for through the coordinator while PR 264 was open: the 23 stale records already on the owner's Mac fill the Account messages and made `accounts remove` refuse until `--force`.

- **`agentic projects forget [--project <id|path>]`** (new; neither the architecture nor the register names a command for this, only a review note of 2026-11-22, L5, suggests one). Interactive terminal and a typed `yes`; it takes known projects whose folders no longer exist off the list by `runtime::unregister`, and deletes no runtime data. The lookup is made again under the base lock, right before each record goes, so a folder that came back meanwhile is kept. Each one is recorded in this Mac's audit chain as the owner's (`project.forgotten`, the id only: AD-25 keeps paths out of the arguments), `started` before its record goes and `ok` after (Review Triage Log, low 4).
- **Lists.** More than two projects not reached are a count and the first two paths, those that may come back first, in `add`, `change`, `remove`, `migrate` and `list`. The projects that *name* an Account are still listed in full: the owner decides on them (AD-15 *Change*).
- **Story 4.53 met.** Its orphan check named every runtime folder with no readable root record. One with neither a record nor an index line is off the list (AD-15 *Orphaned entries* speaks of the projects of the root index), so it is passed over; a damaged record keeps its index line and is still named.
- **Review lows.** `migrate` builds its words from the scan its recheck compares; golden-local unregisters from a drop guard too, so a panic leaves nothing known; a test comment claimed a case that was not there.

## Plan Change Log

- The golden-local tests went into the existing `golden_local.rs`, not a file of their own.
- The listener is `stop_watch::Watcher`, dropped just before the run installs its own (two would both answer a second Ctrl-C). A Ctrl-C in the instant between two listeners is not lost to the default action, but is not acted on either: it has to be pressed again.

## Review Triage Log

Review of b297211: nothing medium or higher, four lows, all fixed.

1. A `yes` typed ahead answered `projects forget`'s prompt, and `accounts remove`'s second one: both now discard what was typed ahead first.
2. `forget` names every project it took off the list in its result; its sentence, which names two, says that the Account commands no longer check them.
3. `off_the_list` took a permission error for "gone": only a record that is truly not there, with an index that could be read (or is not there either), counts as off the list.
4. A Ctrl-C after `yes`, or between two removals, stops there. The audit has two entries per project: `started` before its record goes, then `ok`, or `failed`. AD-25 wants the entry in the same transaction as the change, which a file cannot join; AD-32's take-over commits its entry first and only then applies its effect. `started` keeps that order, so no removal goes unrecorded, and `ok` is written only once the project is off the list, so a crash in between leaves `started` alone.

## Verification

**Commands** (with `CARGO_TARGET_DIR=~/cargo-target/s451`):
- `cargo nextest run -p am-app --test golden_local --test accounts_gone_projects --test accounts_remove --test accounts_change --test accounts_migrate --test user_accounts --test runtime_open` -- expected: all pass
- `just check` (git's pre-commit runs it) -- expected: green

## Auto Run Result

Status: done

golden-local takes its scratch project off the known projects however it ends; `add`, `change`, `remove` and `migrate` count the known projects that are gone and name the rest. Source: `runtime.rs` (`unregister`), `golden_local.rs`, `user.rs` (`unreachable_words`), `accounts.rs` and its `change`, `remove`, `migrate`. Tests: `golden_local.rs`, `accounts_gone_projects.rs` (new), `support/not_mounted.rs` (new), and the fixtures of the four Account test files whose missing project is now on an unmounted volume.

Review: none here; the orchestrator runs independent reviews.

Extension (2026-12-24): `projects.rs` (new, `agentic projects forget`), `runtime.rs` (`unregister` asks under the lock, `off_the_list`), `user.rs` (`not_reached`, `part_gone`), `accounts/orphans.rs`, `golden_local.rs` (drop guard), `main.rs`, `cli.rs`, `lib.rs`; tests `projects_forget.rs` (new) and changes in `accounts_gone_projects.rs`, `accounts_orphans.rs`, `accounts_migrate.rs`, `golden_local.rs`. Verified: those test files with `accounts_remove`, `accounts_change`, `user_accounts` and `runtime_open`, 256 passed, 0 failed, 1 skipped; clippy and `cargo fmt --check` clean.

Review lows (2026-12-24): `projects.rs`, `runtime.rs` (`off_the_list`, `unregister`), `accounts/remove.rs`; tests `projects_forget.rs`, `accounts_remove.rs`. Verified: the Account, golden-local, runtime-open and `projects_forget` test files with all of xtask, 713 passed, 0 failed, 3 skipped; clippy and `cargo fmt --check` clean.

Verified before the extension: the command above, 234 passed, 0 failed, 1 skipped (Mac); clippy `-D warnings` on `am-app` and `cargo fmt --check` clean. `just check` runs in the commit. golden-local itself was not run.

Residual risk: SIGKILL or a power cut during golden-local still leaves its scratch project known, and from then on it is only counted once its folder is gone. The lookup of a missing folder runs one system tool per missing project before the prompt; its time on the owner's Mac was not measured.

## Finishes

- finished 2026-12-24T08:40:19Z, source 122146b83328
- finished 2026-12-24T12:05:09Z, source fdc6191e1f7e
- finished 2026-12-24T12:12:59Z, source 82f3f1e18041
- finished 2026-12-24T12:21:53Z, source 9904e3624d87
- finished 2026-12-24T12:45:22Z, source 1917a53f1c48
