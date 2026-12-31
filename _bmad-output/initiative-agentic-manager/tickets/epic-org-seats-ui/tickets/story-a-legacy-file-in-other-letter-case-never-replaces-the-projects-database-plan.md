---
title: 'A legacy file in other letter case never replaces the project''s database'
type: bugfix
ticket: '54'
created: '2026-12-31'
status: built
baseline_revision: '1ba9f797ce08dcfe7458e92b2a837f1bbd565c6b'
route: oneshot
route_source: auto
risk: high
context:
  - '{project-root}/AGENTS.md'
  - '{project-root}/docs/owner-standing-rules.md'
source_seal: d423739624d1f2740ab59d3874c99691266618a0733ab957502e397ed0807039
---

<frozen-after-approval reason="human-owned intent — do not modify unless human renegotiates">

## Intent

**Problem:** (DR-599, data loss) The move of a legacy folder compares names letter by letter, but the usual Mac disk takes `STATE.DB` and `state.db` for one name. So a legacy `STATE.DB` is not known as the database and can be copied over `state.db`; `.GITIGNORE`, the lock and the side files are not known either.

**Approach:** Compare these names as the disk does, by story 47's rule for the reserved names, and never copy a legacy file over a file that is already in the runtime folder. The legacy folder is kept whole, and a move with the usual names gives the same result as before.

</frozen-after-approval>

## Implementation Notes

Oneshot, in `crates/am-store/src/legacy.rs`, and since round 2 of the review a few lines in `crates/am-app/src/runtime.rs`. The ticket is the approved intent; no open question.

### Every comparison of a name in `legacy.rs`

| Where | Before | Now, with other letters |
|---|---|---|
| `skipped` (lock, `.gitignore`, `-wal`, `-shm`, and now `-journal`) | exact | known in any letters: not copied, kept with the old folder |
| `unstable` (`-shm`) | exact | known in any letters |
| `Journal::had_database` | exact | known in any letters |
| `copy_into_runtime`, the test for the database | exact | `state.db` when it is there, else the one file with that name in other letters, is read by `VACUUM INTO` into `state.db`. Another beside `state.db` is not copied, only kept. Two and no `state.db`: refused in words, the app does not choose |
| `copy_into_runtime`, every other file | copied over what is there | a name that is taken on the disk refuses the move in words; the disk itself answers (`symlink_metadata`, then `create_new`), so any rule it has for names holds |
| `reserved` (root record, journal, audit key, kept folders) | lower case (story 47) | the same shared helper, `folded` |
| `remove_copied` | removes the store always, and the manifest's files | removes the store only when the manifest lists a database in any letters, and only files that were copied; the journal's first manifest is empty, and it is emptied again after each removal (`clear_copies`) |
| `refuse_unread` (the database's log and journal) | not looked at | a log with rows under a name SQLite does not look for on this disk, or a journal it still has to roll back, in any letters, refuses the move in words |
| `plainly_copied`, `.DS_Store` | copied | exact name, not copied, so one in both folders does not stop the move |
| `set_aside` | the manifest's names | the store first, under its own name: the manifest may call it `STATE.DB` |
| `move_out`, the copy into the kept folder | each file checked right after it is written | checked again once all are written, before the old folder is removed: two names that are one on the kept folder's disk refuse the move |
| `move_out`, files that appeared since the manifest | exact | unchanged: both lists are read from the same folder, so they spell a name alike |
| `free_name`, `take_lock`, `lock_if_there`, `remove_if_there` | the disk answers | unchanged |
| `j.source` against the old folder's path (`discard_abandoned`, `copy`, `move_filled`) | exact path | unchanged: a path in other letters counts as another folder, whose finished copy is set aside and never deleted |
| the journal's own keys and phases, `decided` | the app's own words | unchanged, no file names |

### Decisions

- **`folded`:** upper case, then lower case. Story 47's lower case alone knows the Kelvin sign as a k but not the long s (`ſtate.db`), which a Mac's disk also takes for an s.
- **A `STATE.DB` alone is the database on every disk**, so the rows come along on Linux too.
- **Refused before anything is written:** the check for taken names runs before the new manifest goes into the journal, so a second try does not take the runtime folder's own file for a copy.

- **A store the move did not write is never removed (review, M1):** it is refused naming both (AD-32), also while the journal is unfinished. A copy that fails in the middle is cleared at once and taken off the journal's list, so what the person puts at those names is theirs.
- **One store is this move's although no copy made it:** an old folder without a database is filled for a decision, the app opens a new store, and the decision gets no entry. None was there at the copy, so the next try does not refuse it; it is set aside in a kept folder, where it was deleted before.

### Limits, accepted

- After a crash during the copy, or after it and before the move went on, the journal still lists what was copied: the store and every other file. A person who then puts a file of their own by hand at one of those names, `state.db` included, loses it at the next try, as before this story. A refusal in words leaves no such list.
- Two ordinary files that differ only in letters, moved from a disk that keeps them apart to one that does not, now refuse the move until one is renamed; before, one silently replaced the other. No test has two such disks: the two halves are tested with a file that is there already, and with a hard link in the kept folder.

### Red run

Before any change under `src/`, on a Mac's usual disk. `cargo nextest run -p am-store --test legacy --no-fail-fast`:

```
        FAIL [   0.932s] ( 7/25) am-store::legacy a_file_already_in_the_runtime_folder_is_never_copied_over
    thread 'a_file_already_in_the_runtime_folder_is_never_copied_over' (72024715) panicked at crates/am-store/tests/legacy.rs:351:60:
    called `Result::unwrap_err()` on an `Ok` value: LegacyMoved { .. had_database: true }
        FAIL [   1.091s] (10/25) am-store::legacy a_database_in_other_letters_becomes_the_store
    thread 'a_database_in_other_letters_becomes_the_store' (72024719) panicked at crates/am-store/tests/legacy.rs:276:9:
    STATE.DB
        FAIL [   1.179s] (11/25) am-store::legacy a_database_in_other_letters_is_set_aside_with_its_copy
    thread 'a_database_in_other_letters_is_set_aside_with_its_copy' (72024724) panicked at crates/am-store/tests/legacy.rs:377:5:
    assertion failed: names(&aside).contains(&"state.db".to_string())
        FAIL [   0.166s] (13/25) am-store::legacy the_lock_and_the_side_files_in_other_letters_stay_behind
    thread 'the_lock_and_the_side_files_in_other_letters_stay_behind' (72024769) panicked at crates/am-store/tests/legacy.rs:305:9:
    .GITIGNORE: [".GITIGNORE", "knowledge", "legacy-move.journal", "legacy-agentic-2026-12-31"]
        FAIL [   0.917s] (23/25) am-store::legacy the_old_folder_stays_when_two_of_its_files_are_one_in_the_kept_folder
    thread 'the_old_folder_stays_when_two_of_its_files_are_one_in_the_kept_folder' (72024770) panicked at crates/am-store/tests/legacy.rs:397:55:
    called `Result::unwrap_err()` on an `Ok` value: LegacyMoved { .. had_database: true }
     Summary [   2.673s] 25 tests run: 20 passed, 5 failed, 0 skipped
error: test run failed
```

None of the five depends on the disk: by the code they fail on Linux too, where `STATE.DB` was copied as an ordinary file and `state.db` was never made. The sixth new test, `beside_the_database_its_name_in_other_letters_is_kept_and_not_copied`, needs a disk that keeps the names apart; it returns early on a usual Mac and runs in the Linux CI job. Its red run was not seen.

### Red run: the verify-only review's findings

Before the fixes, on a Mac's usual disk. `cargo nextest run -p am-store --test legacy --no-fail-fast`:

```
        FAIL [   1.212s] ( 7/31) am-store::legacy a_database_cut_short_in_a_write_is_refused
    called `Result::unwrap_err()` on an `Ok` value: LegacyMoved { .. had_database: true }
        FAIL [   1.154s] (16/31) am-store::legacy a_store_made_after_a_fill_without_a_database_is_set_aside
    assertion failed: f.layout.legacy_copy(&today(), 1).join("state.db").is_file()
        FAIL [   0.392s] (17/31) am-store::legacy the_lock_and_the_side_files_in_other_letters_stay_behind
    state.db-journal: ["state.db-journal", "knowledge", "legacy-move.journal", "legacy-agentic-2026-12-31"]
        FAIL [   1.793s] (18/31) am-store::legacy a_refused_move_forgets_the_copies_it_removed
    legacy.rs:421:51: called `Result::unwrap()` on an `Err` value: Os { code: 2, kind: NotFound }  (the live state.db is gone)
        FAIL [   0.839s] (22/31) am-store::legacy the_finders_file_does_not_stop_the_move
    Invalid("../rt/knowledge/.DS_Store is already there, ..")
        FAIL [   1.836s] (25/31) am-store::legacy a_store_put_back_after_a_refused_move_is_not_removed
    legacy.rs:386:9: ../rt/knowledge/seat-one/guide.md is already there, ..  (refused for the guide, after the store was removed)
     Summary [   3.217s] 31 tests run: 25 passed, 6 failed, 0 skipped
error: test run failed
```

`a_log_that_is_not_the_databases_own_name_is_refused` (M3) passed because this disk takes each of its pairs for one name, the ligature `ﬆ` too, and passes them over. Its red run was not seen; it runs in the Linux CI job. A temporary case-sensitive disk image for it was refused by the commit hook and not made.

## Review Triage Log

Verify-only review of 06e278fc (relayed by the manager):

| Finding | Result |
|---|---|
| M1: a live `state.db` put back after a refused move was deleted at the next open | Fixed, see the decisions |
| M2: `state.db-journal` was copied beside the new store | Fixed: kept behind; one still to be rolled back refuses the move |
| M3: a log in other letters was passed over in silence | Fixed: refused in words |
| L1: the refusal inside the copy did not name both old files; `.DS_Store` | Fixed. The two-name words have no test: they need two different disks |
| L2: `remove_copied` used its own rule | Fixed: `plainly_copied` |
| L3, L4 | Registered by the manager |

Round 2, of dabbe146 (relayed by the manager; a third, narrow check of R1 to R3 follows):

| Finding | Result |
|---|---|
| R1, medium: a person who keeps the runtime store, as the refusal offers, could never open the project again | Fixed: with the old folder gone, a journal that lists nothing and a `state.db` there, nothing of a move exists (`nothing_moved`), so the project opens. The journal goes last, once the store is open and the id written: an open that stops on the way asks nothing new |
| R2, low: a file where the old folder has a folder was found only in the middle of the copy, and stopped the clean-up | Fixed: refused before the copy, and "not a directory" counts as "not there" for a removal |
| R3, low: the words offered a rename to a taken name, and the older app for a journal it would not find | Fixed |

### Red run: round 2

Before the fixes. `cargo nextest run -p am-store -p am-app --test legacy --test runtime_open --no-fail-fast`:

```
        FAIL [   1.420s] (28/66) am-app::runtime_open after_a_refused_move_the_runtime_store_can_be_kept
    runtime_open.rs:747:35: Refusal("the move journal in .. says the old runtime folder ../projects/a/.agentic is still being copied, but it is gone; put it back and open the project again")
        FAIL [   1.090s] (41/66) am-store::legacy a_file_where_the_old_folder_has_a_folder_refuses_the_move_whole
    legacy.rs:452:9: cannot create ../rt/knowledge: File exists (os error 17)
     Summary [   6.716s] 66 tests run: 64 passed, 2 failed, 0 skipped
error: test run failed
```

## Verification

**Commands:**
- `cargo nextest run -p am-store --test legacy` -- expected: all pass
- `cargo nextest run -p am-app --test runtime_open --test confirm_move_legacy --test open_decisions` -- expected: all pass (109 of 109 with the line above and xtask's `runtime_paths`)
- the commit's `just check` -- expected: green

## Finishes

- finished 2026-12-31T10:18:15Z, source cb4d31c731c4
- finished 2026-12-31T10:44:17Z, source ca46c42ef4f0
- finished 2026-12-31T11:18:01Z, source d423739624d1
