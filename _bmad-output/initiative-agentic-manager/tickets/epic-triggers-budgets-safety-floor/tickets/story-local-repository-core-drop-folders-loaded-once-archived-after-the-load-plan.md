---
title: 'Local Repository core: drop folders loaded once, archived after the load'
type: feature
ticket: '7'
created: '2026-12-14'
status: built
baseline_revision: 'fa798db'
route: full
source_seal: eb044a0eeb68d5a04d51461644459a0f19cda58d6e8b1d381c2bacc82c390320
---

# Plan: story 4.7 (4.7a), Local Repository core

Ticket: epic-triggers-budgets-safety-floor `tickets.toml` id 7 (split 2026-12-14; 4.32 is
the consume-and-watch half and is not built here). Binding: AD-39 (load run, pipeline,
cleanup), AD-30 (drop folders, file records, the text extractor), AD-32 (`drop-archive/`),
AD-15 (`cleanup: delete` is widening), AD-10 (records are untrusted), AD-13 (the extract
child, 4.16's `checked_for`). Owner answers: `docs/owner-answers-2026-12-14.md`.
Stacked on the DR-350/DR-351 branch (`story/4-6-extract-fixes`, PR 183).

## Shape

- am-domain `sources.rs`: `CleanupPolicy` (archive default, delete, keep), `SourceSpec`,
  `LoadLimits`, the `Connector` port (acquire, read, keep a copy, cleanup), the
  `FileExtract` port (so am-engine never names the extractor), the `SourceState` port
  (claim lookup); `RuntimeLayout::drop`, `drop_archive`, `records_of`.
- am-store `0043_local_repository.sql`: `runs.kind` (`workflow` | `load`) and
  `runs.source_id`; `processed_files` (the claim, PK source + sha256, `claims` 1..2);
  `source_records` (taint fixed at 1, never updated or deleted); `source_items`; the
  `notices.kind` CHECK widened with `load_cleanup_failed`. `WriteCommand::Load(..)`:
  end interrupted loads, begin, claim, commit (record + item + claim state in one
  transaction), fail, finish (Failure item when a file failed), cleanup notice.
- am-connectors `local_repository.rs`: top-level regular files only (no symlink, no
  hard link, no dotfile, nothing modified in the last 2 s or changing while hashed),
  streamed sha256, content-addressed owner-only copy under `records/<source-id>/`,
  cleanup only of the very file that was hashed (device, inode, size and time checked),
  archive into `drop-archive/<source-id>/` (never inside the drop folder).
- am-engine `sources.rs`: `run_load` (begin → acquire → per file: limits, claim, read,
  extract, commit, cleanup → finish), `end_interrupted_loads`.
- am-config: `cleanup` on `sources/<id>.yaml` (local-repository only); `delete` is
  refused by the loader, naming story 4.17, until 4.17's classifier ships.
- am-app: `agentic sources load <id>` (interactive terminal, the owner's command),
  the `FileExtract` adapter built per load from
  `isolated_command(..).checked_for(<drop folder>)`.

## Tests first

`crates/am-e2e/tests/trust/connectors_cleanup.rs`, `connectors_incremental.rs`,
`connectors_pdf_warnings.rs`, `sandbox_load_isolated.rs`, on the fixture project
`fixtures/projects/drop-folder`.

## Red run

(recorded below before any `src/` change)

2026-12-14, before any `src/` change: `cargo nextest run -p am-e2e --test
connectors_cleanup --test connectors_incremental --test connectors_pdf_warnings
--test sandbox_load_isolated` fails to compile, as expected: no `am_app::sources`,
`am_engine::sources`, `am_connectors::LocalRepository`, `WriteCommand::Load`,
`LoadCommand`, `SourceRecordRow`, `Reader::{source_records, processed_files,
load_runs}`, `RuntimeLayout::{drop, drop_archive, records_of}`,
`am_domain::{CleanupPolicy, SourceSpec, LoadLimits}`, `IsolatedCommand::for_tests`,
`am_app::extract::file_extract` or `am_store::testing::fail_load_commit_of`
(4 targets, 48 errors).

## Owner answers to PR 184 (2026-12-14): shape

- Q1: under `archive`, a copy of loaded content is archived too; under `delete` it is left.
- Q2 (must-close before v0.1, built here): the extract child writes one byte (0x06) once it has read its whole input and begins on the file. A child that ends with no output at all (killed at start, heap limit not set, exit before reading) is `Refusal::NotStarted`: retryable, worded as not the file's fault. A death after the mark or after any output stays `ChildFailed` (the file's).
- Q6: a commit records the cleanup policy in force; an owed cleanup re-run uses the less destructive of that and the current one, so a switch to `delete` never reaches a file loaded before it.
- Q3, Q7: 4.32's ticket gets the default drop folder per seat or workflow and the `.loaded-<sha256>` leftovers listing (documents only).
- rule_14_heap_cap flake: registered; cause investigated.

## Red run (owner answers)

`cargo nextest run -p am-e2e --test connectors_cleanup --test connectors_incremental --test sandbox_load_isolated --test rule_14_heap_cap --test rule_14_extract_caps`:
connectors_cleanup and rule_14_heap_cap fail to compile (`LoadCommand::Commit` has no `cleanup`; no `Refusal::NotStarted`); `under_archive_a_copy_of_loaded_content_is_archived_too` and `a_parser_killed_before_it_began_is_retried_and_one_killed_after_is_not` fail; 31 others pass.

## Red run (review of the owner-answer round)

New tests: `a_child_stopped_before_it_began_is_not_blamed_on_the_file`, `the_real_child_writes_its_mark_before_its_answer` (rule_14_extract_caps; fails to compile: `child::VERSION` is private) and `a_same_name_redrop_is_archived_and_a_kept_file_stays` (connectors_cleanup; fails: the re-dropped file stays). Hang and watchdog cases that began on the file now write the mark.

## Red run (final review round)

`a_child_refusal_before_the_mark_is_not_blamed_on_the_file` (rule_14_extract_caps), `every_identical_redrop_is_archived` and `a_kept_file_replaced_by_a_redrop_is_a_copy` (connectors_cleanup) fail; the child unit test `the_mark_comes_only_after_the_whole_input` passes (a guard on the order).

## Red run (owner answers to Q-A..Q-D, 2026-12-14)

`a_parser_that_fails_to_start_three_times_is_not_retried_again` (sandbox_load_isolated: no `load_parser_not_started` notice after the third start failure) and `a_copy_whose_archive_move_fails_raises_a_notice` (connectors_cleanup: no `load_duplicate_left` notice) fail before any `src/` change.

Review of this change (one round, over 100 lines), red first: the re-drop step added to `a_parser_that_fails_to_start_three_times_is_not_retried_again` (the same content dropped again as a new file is skipped for good) and `a_parser_that_cannot_be_spawned_is_never_counted` (a spawn failure counts towards the cap) fail.

## Red run (final review round 2 of the cap, 2026-12-14)

Before any `src/` change: `two_files_with_the_same_bytes_are_each_held_after_three_tries` failed (10 parser starts, not 6: two files with one content reset each other's hold) and `a_helper_the_launcher_cannot_start_is_not_launched` (am-app `extract_cli`, through the real `agentic __exec-clean`) failed (`NotStarted { launched: true }` for the launcher's exit 127). `a_moved_back_file_stays_held_and_a_copy_gets_its_own_tries` and `a_file_with_an_mtime_past_the_store_range_is_held_and_skipped_cleanly` passed before the change: the earlier hold already kept a moved file, and APFS keeps mtimes in the i64 nanosecond range, so finding 5 cannot be reached on macOS (the one `FileStamp::mtime_key` is used on both sides anyway). `the_helper_never_exits_with_the_launchers_codes` guards the code split.

## Red run (owner's verify check, finding 3 wording, 2026-12-14)

`a_parser_that_fails_to_start_three_times_is_not_retried_again` fails on the new assertions: the title and body named "parser failed to start 3 times", and the body said a move out and back does not change the hold (false through another disk) and that the file stays in the drop folder (false once the content loads from another file). The tests-only changes pass before and after: the unmarked refusal is `NotStarted { launched: false }`, and `a_parser_that_cannot_be_spawned_is_never_counted` is restored.

## Finishes

- finished 2026-12-24T18:56:56Z, source eb044a0eeb68
