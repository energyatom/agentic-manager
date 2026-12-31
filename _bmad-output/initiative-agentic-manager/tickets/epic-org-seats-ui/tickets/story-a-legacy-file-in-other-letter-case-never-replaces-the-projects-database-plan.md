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
source_seal: cb4d31c731c4f1fd9ccd42377df9fed9ebb70239746e37c02be168a4b8936e9e
---

<frozen-after-approval reason="human-owned intent — do not modify unless human renegotiates">

## Intent

**Problem:** (DR-599, data loss) The move of a legacy folder compares names letter by letter, but the usual Mac disk takes `STATE.DB` and `state.db` for one name. So a legacy `STATE.DB` is not known as the database and can be copied over `state.db`; `.GITIGNORE`, the lock and the side files are not known either.

**Approach:** Compare these names as the disk does, by story 47's rule for the reserved names, and never copy a legacy file over a file that is already in the runtime folder. The legacy folder is kept whole, and a move with the usual names gives the same result as before.

</frozen-after-approval>

## Implementation Notes

Oneshot, one source file: `crates/am-store/src/legacy.rs`. The ticket is the approved intent; no open question.

### Every comparison of a name in `legacy.rs`

| Where | Before | Now, with other letters |
|---|---|---|
| `skipped` (lock, `.gitignore`, `-wal`, `-shm`) | exact | known in any letters: not copied, kept with the old folder |
| `unstable` (`-shm`) | exact | known in any letters |
| `Journal::had_database` | exact | known in any letters |
| `copy_into_runtime`, the test for the database | exact | `state.db` when it is there, else the one file with that name in other letters, is read by `VACUUM INTO` into `state.db`. Another beside `state.db` is not copied, only kept. Two and no `state.db`: refused in words, the app does not choose |
| `copy_into_runtime`, every other file | copied over what is there | a name that is taken on the disk refuses the move in words; the disk itself answers (`symlink_metadata`, then `create_new`), so any rule it has for names holds |
| `reserved` (root record, journal, audit key, kept folders) | lower case (story 47) | the same shared helper, `folded` |
| `remove_copied` | removes the store and the manifest's files | the same; the journal's first manifest is now empty, so a file that no copy made is not removed as if one had |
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

### Limits, accepted

- On a disk that keeps names apart, a `STATE.DB` whose write-ahead log is spelled `state.db-wal` is read without it, as SQLite does. The log stays in the kept folder.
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

## Verification

**Commands:**
- `cargo nextest run -p am-store --test legacy` -- expected: all pass
- `cargo nextest run -p am-app --test runtime_open --test confirm_move_legacy --test open_decisions` -- expected: all pass (97 of 97 with the line above)
- the commit's `just check` -- expected: green

## Finishes

- finished 2026-12-31T10:18:15Z, source cb4d31c731c4
