---
title: 'A loaded file is archived readable by its owner only'
type: bugfix
ticket: 34
created: '2026-12-31'
status: built
baseline_revision: '9de58ca89a12e40f673e8697cb5bfbcc8298f764'
route: oneshot
route_source: auto
risk: medium
review: quick
review_source: pinned
lenses_ran: [quick]
review_loop_iteration: 0
context: []
source_seal: 2bd677a3140b170998c1aa63d0366d0e573a901670e817bbcec00a88262c489c
---

<frozen-after-approval reason="human-owned intent — do not modify unless human renegotiates">

## Intent

**Problem:** A file of mode 644 that is loaded while the app runs is moved to `drop-archive/<source>/` with its mode as it was, so the next `agentic serve` refuses to start (DR-590). Archiving is the default cleanup, so this is the normal path. Files archived before this story, and a crash in the middle of the move, have the same effect.

**Approach:** The load takes the rights of the group and of others away from the file before it archives it, through an open file checked to be the very file it loaded, after the check of its stamp. The start repairs files that already lie in `drop-archive/<source>/` by the same narrow rule as story 33 (a regular file directly in that folder, one name, the same owner), and finishes a move that a crash cut in half, so that one whole copy is left. The check at the start is not loosened: links, folders with a wrong mode, hard links the app did not make and files of another owner are refused as today. A file's bytes, name and modification time stay.

</frozen-after-approval>

## Implementation Notes

Oneshot: under 100 lines of code expected, in `am-connectors` (the load and the half-finished move), `am-app` (the start) and one path in `am-domain`.

### Decisions

- **When the load changes the mode.** Just before the first rename, after the check of the full stamp (ctime included). The file is opened and the open file must match the same stamp and have one name; the mode is then changed through it. If that fails, nothing was moved yet: the file stays in the drop folder as it was, and the load's Notice says why.
- **Only rights are taken away.** The new mode is the old one `& 0o700`: 644 becomes 600, 444 becomes 400, 755 becomes 700. A file that is owner-only already is not touched.
- **Only for `archive`.** `keep` leaves the person's file as it is and `delete` removes it. What either leaves in the drop folder is repaired by the start (story 33).
- **Files archived before.** The start repairs them by story 33's own code, which now knows two folders in place of one. No second rule and no migration.
- **A move cut in half.** A crash between the hard link and the removal leaves the hidden `.loaded-<sha256>` in the drop folder and a second name for the same file. The start removes the hidden name only when it is a regular file of the runtime folder's owner with exactly two names, and the other name lies directly in the same Source's archive or drop folder. The bytes stay under that other name. With any other second name nothing is removed and the check judges the file as before. The start holds the project's lock, so no load is moving files meanwhile.

### Red run

Both runs were on the unchanged source, before any `src/` edit (temporary folder names shortened to `<tmp>`).

1. `cargo nextest run -p am-e2e --test rule_15_permissions --test connectors_cleanup --no-fail-fast`:

```
FAIL [   1.676s] ( 2/49) am-e2e::connectors_cleanup a_file_put_back_is_owner_only
thread 'a_file_put_back_is_owner_only' (69186804) panicked at crates/am-e2e/tests/trust/connectors_cleanup.rs:846:5:
assertion `left == right` failed
  left: 420
 right: 384
FAIL [   2.221s] ( 7/49) am-e2e::connectors_cleanup a_file_whose_mode_cannot_be_changed_stays_with_a_notice
thread 'a_file_whose_mode_cannot_be_changed_stays_with_a_notice' (69186816) panicked at crates/am-e2e/tests/trust/connectors_cleanup.rs:881:5:
file: locked.txt
why: the file could not be moved (Operation not permitted (os error 1))
FAIL [   0.065s] (21/49) am-e2e::rule_15_permissions a_loose_file_in_an_archive_folder_is_made_owner_only_and_starts
thread 'a_loose_file_in_an_archive_folder_is_made_owner_only_and_starts' (69187399) panicked at crates/am-e2e/tests/trust/rule_15_permissions.rs:417:54:
called `Result::unwrap()` on an `Err` value: Refusal("agentic serve did not start: <tmp>/rt/drop-archive/source-1/read-only.txt can be read by other users (mode 444); run `chmod 600 <tmp>/rt/drop-archive/source-1/read-only.txt`, then run agentic serve again")
FAIL [   0.062s] (35/49) am-e2e::rule_15_permissions a_move_cut_in_half_leaves_one_owner_only_copy
thread 'a_move_cut_in_half_leaves_one_owner_only_copy' (69187443) panicked at crates/am-e2e/tests/trust/rule_15_permissions.rs:470:62:
called `Result::unwrap()` on an `Err` value: Refusal("agentic serve did not start: <tmp>/rt/drop-archive/source-1/copied.txt can be read by other users (mode 644); run `chmod 600 <tmp>/rt/drop-archive/source-1/copied.txt`, then run agentic serve again")
FAIL [   1.391s] (43/49) am-e2e::connectors_cleanup an_archived_file_is_readable_by_its_owner_only
thread 'an_archived_file_is_readable_by_its_owner_only' (69187194) panicked at crates/am-e2e/tests/trust/connectors_cleanup.rs:783:9:
assertion `left == right` failed: copied.txt was 644
  left: 420
 right: 384
Summary [   3.672s] 49 tests run: 44 passed, 5 failed, 0 skipped
```

2. The real server. `cargo nextest run -p am-app --test serve_project a_copied_file`:

```
FAIL [   4.212s] (2/2) am-app::serve_project a_copied_file_loaded_while_serving_does_not_block_the_next_start
thread 'a_copied_file_loaded_while_serving_does_not_block_the_next_start' (69187274) panicked at crates/am-app/tests/serve_project.rs:240:27:
serve never started; output so far: ["agentic: project <tmp>/projects/p: database at version 58", "agentic: agentic serve did not start: <tmp>/home/Library/Application Support/agentic-manager-projects/01a2c9da-84ac-74c7-8316-0691163140d2/drop-archive/drops/copied.png can be read by other users (mode 644); run `chmod 600 ...`, then run agentic serve again"]
Summary [   4.213s] 2 tests run: 1 passed, 1 failed, 20 skipped
```

The other new tests passed before the change. They show what must stay: a kept file's mode, a file swapped in after the load, links and a loose archive folder refused, a hard link the app did not make, and a hidden file that is the only copy. In story 33's `a_loose_file_beside_a_drop_folder_still_refuses_the_start` the row `drop-archive/source-1` became `drop-archive` and `drop-archive/source-1/inner`: the ticket's repair covers files directly in the archive folder.

After the review (see the log), a test for its second finding was run before that fix:

```
FAIL [   0.055s] (1/3) am-e2e::rule_15_permissions a_move_cut_in_half_is_left_in_a_loose_or_linked_folder
thread 'a_move_cut_in_half_is_left_in_a_loose_or_linked_folder' (69195622) panicked at crates/am-e2e/tests/trust/rule_15_permissions.rs:544:9:
Summary [   0.448s] 3 tests run: 2 passed, 1 failed, 48 skipped
```

## Review Triage Log

Quick review, 2026-12-31, one reviewer. It found no fault in the main path.

- medium, patched: the start removed a hidden name before it had checked the folders' modes, so in a folder that others can write to, another user could have removed the other name meanwhile. Checked in the code: real. Now nothing is removed unless the runtime folder, both holding folders and the Source's folders are owner-only folders and not links. Test added and seen failing.
- low, patched: one hidden name that cannot be removed kept the others of that Source from being looked at. Each is now tried by itself.
- low, not changed: a hidden name that cannot be removed is not reported. The check still refuses a loose file and names it; an owner-only one is no risk, its bytes are whole, and the Source's status lists the hidden name as a leftover already.
- low, patched: no test held the rule on the owner and the one on linked folders. Both have one now.
- low, not changed: when the rename fails after the mode was changed, the file stays in the drop folder owner-only, and the Notice names the rename only. It blocks nothing.

## Verification

**Commands** (each with its own `export CARGO_TARGET_DIR=~/cargo-target/s1234`):
- `cargo nextest run -p am-e2e --test rule_15_permissions --test connectors_cleanup` -- expected: passes
- `cargo nextest run -p am-app --test serve_project` -- expected: passes
- `cargo nextest run -p am-app --lib serving` -- expected: passes
- `just check`, by the commit -- expected: passes

## Finishes

- finished 2026-12-31T02:13:44Z, source 2bd677a3140b
