---
title: 'A file copied into a drop folder never keeps the app from starting'
type: bugfix
ticket: 33
created: '2026-12-31'
status: built
baseline_revision: 'd184de7a8ce310fc2afbd50a388ad21e99bb2cb2'
route: oneshot
route_source: auto
risk: medium
review: quick
review_source: pinned
lenses_ran: [quick]
review_loop_iteration: 0
context: []
source_seal: 49fcab25fea30b39431cf0b8a53bb0a0ec83570a9ce45ca6b00f187bcfcdb704
---

<frozen-after-approval reason="human-owned intent — do not modify unless human renegotiates">

## Intent

**Problem:** A copied file is usually readable by other users (mode 644). When one lies in a drop folder, the next `agentic serve` refuses to start and asks for a `chmod` (`owner_only_entry` in `crates/am-app/src/serving.rs`; DR-587). Dropping a file is the normal use of that folder, so a person meets this without doing anything wrong.

**Approach:** At the start, the app itself makes the person's own files in a drop folder readable by the owner only, and then starts. The check is not loosened: nothing in the runtime folder stays readable by others after the start, and every other place, a symbolic link, a folder with the wrong mode, a file of another owner and a file whose mode cannot be changed are refused in words as today. The content of a file, its name and its time are not changed. If this cannot be done without loosening the check, the story stops and asks the owner.

</frozen-after-approval>

## Implementation Notes

Oneshot: about 60 lines of code in one file (`serving.rs`). The ticket is entry 33 of this epic's `tickets.toml`, which was still in PR 381 when this was built.

### Decisions

- **Which files.** A regular file directly in `drop/<source>/`. Drop folders do not take subfolders (`not_an_item` in `crates/am-connectors/src/local_repository.rs`: "only files directly in the drop folder are loaded"), so a loose file in a folder inside one is refused as today, and so is one directly in `drop/`.
- **Whose files.** The file's owner must be the owner of the runtime folder. A loose file of another owner is refused as today. An owner-only file of another owner passes as today (DR-121, story 11.17).
- **Hard links.** A file with a second name is refused as today: its mode belongs to the other name too, which can lie outside the runtime folder. A load never takes such a file either.
- **How.** The file is opened and must be the very file that was looked at (device, inode, one name, owner). The mode is then changed through the open file, so no other file's mode changes when a link is put in its place meanwhile. Rights are only taken away: 644 becomes 600, 444 becomes 400.
- **The check stays the judge.** After the change the entry is looked at again by its path and goes through the same check as every other entry.

### Red run

Both runs were on the unchanged source, before any `src/` edit (temporary folder names shortened to `<tmp>`).

1. `cargo nextest run -p am-e2e --test rule_15_permissions --no-fail-fast`:

```
FAIL [   0.150s] (11/19) am-e2e::rule_15_permissions a_loose_file_in_a_drop_folder_is_made_owner_only_and_starts
thread 'a_loose_file_in_a_drop_folder_is_made_owner_only_and_starts' (68302807) panicked at crates/am-e2e/tests/trust/rule_15_permissions.rs:276:54:
called `Result::unwrap()` on an `Err` value: Refusal("agentic serve did not start: <tmp>/rt/drop/source-1/.hidden can be read by other users (mode 644); run `chmod 600 <tmp>/rt/drop/source-1/.hidden`, then run agentic serve again")
FAIL [   0.174s] (13/19) am-e2e::rule_15_permissions a_file_whose_mode_cannot_be_changed_still_refuses_the_start
thread 'a_file_whose_mode_cannot_be_changed_still_refuses_the_start' (68302796) panicked at crates/am-e2e/tests/trust/rule_15_permissions.rs:378:5:
agentic serve did not start: <tmp>/rt/drop/source-1/locked.txt can be read by other users (mode 644); run `chmod 600 <tmp>/rt/drop/source-1/locked.txt`, then run agentic serve again
Summary [   0.253s] 19 tests run: 17 passed, 2 failed, 0 skipped
```

2. The real server. `cargo nextest run -p am-app --test serve_project a_copied_file`:

```
FAIL [   2.569s] (1/1) am-app::serve_project a_copied_file_in_a_drop_folder_is_made_owner_only_and_loaded
thread 'a_copied_file_in_a_drop_folder_is_made_owner_only_and_loaded' (68303200) panicked at crates/am-app/tests/serve_project.rs:240:27:
serve never started; output so far: [..., "agentic: agentic serve did not start: <tmp>/home/Library/Application Support/agentic-manager-projects/01a2c952-8521-76b1-928e-b1d253ca8bce/drop/kept/copied.png can be read by other users (mode 644); run `chmod 600 ...`, then run agentic serve again"]
Summary [   2.570s] 1 test run: 0 passed, 1 failed, 20 skipped
```

The other four new tests in `rule_15_permissions.rs` passed before the change. They show what must stay refused: a loose file anywhere else, a loose drop folder, a symbolic link and a hard link.

### Found, not changed

1. **A copied file that was loaded while the app ran still stops the next start, from the archive.** With the default cleanup (`archive`) the load moves the file to `drop-archive/<source>/` with its mode as it was (`cleanup` in `crates/am-connectors/src/local_repository.rs`), so a 644 copy is refused there at the next start. The ticket covers files in a drop folder at the start and says that every other place is refused as today, so this is not changed here. The likely fix keeps the check as it is: the load takes the other users' rights away before it archives the file. It needs a story, in `am-connectors`.
2. A crash in the middle of that move leaves one file with two names, which a start refuses if the file is loose. The same fix covers it.
3. A loose file directly in `drop/` (for example the `.DS_Store` that Finder may write when a person opens that folder) is refused as today.

## Review Triage Log

Quick review, 2026-12-31, one reviewer. It found no way in which a loose mode that was refused before now passes.

- medium, for the manager: a loose file archived by a load stops the next start (Found 1). Checked in the code: real, and outside the ticket's limits.
- low, for the manager: a crash during the archive move leaves two names (Found 2). Checked in the code.
- low, patched: the comment on `make_owner_only` said that a link is never followed. The open follows it; the check of the open file then refuses. The words are corrected. Only a process of the same user can swap the file, because the folders are 0700 (as DR-210).
- low, patched: the comment at the call in `serve.rs` did not say that the call changes modes.

## Verification

**Commands** (each with its own `export CARGO_TARGET_DIR=~/cargo-target/s1233`):
- `cargo nextest run -p am-e2e --test rule_15_permissions` -- expected: passes
- `cargo nextest run -p am-app --test serve_project` -- expected: passes
- `cargo nextest run -p am-app --lib serving` -- expected: passes
- `just check`, by the commit -- expected: passes

## Finishes

- finished 2026-12-30T23:41:49Z, source 49fcab25fea3
