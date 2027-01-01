---
title: 'A Finder file elsewhere in the runtime folder does not keep the app from starting'
type: bugfix
ticket: 44
created: '2027-01-01'
status: built
baseline_revision: '3e3b4731fe4df5742435796332c820f0b40f93df'
route: full
route_source: pinned
risk: medium
review: quick
review_source: pinned
lenses_ran: [quick]
review_loop_iteration: 0
followup_review_recommended: false
context: []
warnings: []
deferred: []
source_seal: efbf4a341c8a85c8c26ba03b3b1b80d2ced7c8b8b0dfee8f01378b64441f073f
---

<intent-contract>

## Intent

**Problem:** Finder writes a `.DS_Store` into a folder that a person opens. Directly in `drop-archive/` or in the runtime folder itself, such a file (mode 644) makes the next `agentic serve` refuse to start (DR-623). Story 12.37 covers `drop/` only.

**Approach (owner, 2027-01-01, option A):** The start also takes the other users' rights away from a file directly in these two places, only when its name is exactly `.DS_Store`, and by the same narrow rule as in stories 12.33 and 12.37: a regular file, one name, the same owner, the mode changed through the open file that was looked at, then the unchanged check again.

## Boundaries & Constraints

**Always:** After the start nothing in the runtime folder is readable by others. The runtime folder also holds the database and the audit key: a loose mode on anything else there refuses the start and is not repaired.

**Never:** Read, load or delete the file. Repair any other name or place, a link, a folder, or another owner's file. No new dependency, no change to an AD.

## I/O & Edge-Case Matrix

"The two places" are directly in `drop-archive/` and directly in the runtime folder.

| Scenario | Input / State | Expected Output / Behavior | Error Handling |
|----------|--------------|---------------------------|----------------|
| Finder file | loose `.DS_Store` in either place | the start goes on; other users' rights gone, bytes and time the same | none |
| Another name | `state.db`, `audit-target.key`, `.ds_store`, similar names, loose, in either place | refused, mode unchanged | `chmod 600` in words |
| Another place | loose `.DS_Store` in any other folder, or in the app data folder | refused, mode unchanged | `chmod 600` in words |
| Link | `.DS_Store` is a symbolic link or a hard link | refused, the other file's mode unchanged | `rm` / `chmod 600` in words |
| Not a file | `.DS_Store` is a loose folder or a FIFO | refused, mode unchanged | `chmod 700` / `chmod 600` in words |
| Loose parent | the runtime folder or `drop-archive/` is itself loose | refused for the folder, nothing repaired | `chmod 700` in words |
| Another owner, or replaced meanwhile | `.DS_Store` in either place | refused, mode unchanged | in words |

</intent-contract>

## Code Map

- `crates/am-app/src/serving.rs` -- `Drops::holds` decides which file may be repaired; `make_owner_only` and `owner_only_entry` are reused unchanged. Its unit test covers the owner and replacement cases.
- `crates/am-domain/src/runtime.rs` -- `RuntimeLayout::dir`, `drop_archives`, `state_db`, `audit_target_key`; read only.
- `crates/am-e2e/tests/trust/rule_15_permissions.rs` -- the trust tests of the start's check.
- `crates/am-app/tests/serve_project.rs` -- the real server.

## Tasks & Acceptance

**Execution:**
- [x] `crates/am-e2e/tests/trust/rule_15_permissions.rs` -- a test for each matrix row but the last -- written first
- [x] `crates/am-app/tests/serve_project.rs` -- the real server starts with the file in each place -- written first
- [x] `crates/am-app/src/serving.rs` -- `Drops::holds` also accepts exactly `.DS_Store` directly in the two places; the unit test covers them

**Acceptance Criteria:**
- Given a `.DS_Store` of mode 644 in either place, when `agentic serve` starts, then it serves and the file has mode 600 and the same bytes.

## Implementation Notes

- One session wrote the tests and the code, tests first, in place of the workflow's two subagents (as 12.25 and 12.26 did): the change is one condition.
- **No audit entry.** The repair of stories 12.33, 12.34 and 12.37 writes none (the check runs before the server binds), and "the same rule" keeps it so here.
- **Exact name.** The name is compared as the folder lists it, byte for byte, so `.ds_store` is another name also on a disk that ignores letter case.
- **A folder called `.DS_Store` with mode 700** passes the check as any owner-only folder does today. In `drop-archive/` every folder counts as a Source's archive folder (12.34), so a loose file inside one of that name is repaired today already; that is unchanged.

### Red run

On the unchanged source, before any `src/` edit (temporary folder names shortened to `<tmp>`).

1. `cargo nextest run -p am-e2e --test rule_15_permissions --no-fail-fast`:

```
FAIL [   0.133s] (15/33) am-e2e::rule_15_permissions a_loose_finder_file_in_the_archive_or_runtime_folder_is_made_owner_only_and_starts
thread 'a_loose_finder_file_in_the_archive_or_runtime_folder_is_made_owner_only_and_starts' (85505322) panicked at crates/am-e2e/tests/trust/rule_15_permissions.rs:502:62:
called `Result::unwrap()` on an `Err` value: Refusal("agentic serve did not start: <tmp>/rt/drop-archive/.DS_Store can be read by other users (mode 644); run `chmod 600 <tmp>/rt/drop-archive/.DS_Store`, then run agentic serve again")
FAIL [   0.779s] (33/33) am-e2e::rule_15_permissions a_loose_file_with_any_other_name_there_still_refuses_the_start
thread 'a_loose_file_with_any_other_name_there_still_refuses_the_start' (85505321) panicked at crates/am-e2e/tests/trust/rule_15_permissions.rs:56:5:
names the path <tmp>/rt/state.db: agentic serve did not start: <tmp>/rt/.DS_Store can be read by other users (mode 644); run `chmod 600 <tmp>/rt/.DS_Store`, then run agentic serve again
Summary [   0.905s] 33 tests run: 31 passed, 2 failed, 0 skipped
```

2. The real server. `cargo nextest run -p am-e2e -p am-app --test rule_15_permissions --test serve_project --no-fail-fast`:

```
FAIL [   5.204s] (12/64) am-app::serve_project a_finder_file_in_the_archive_or_runtime_folder_does_not_block_the_start
thread 'a_finder_file_in_the_archive_or_runtime_folder_does_not_block_the_start' (85500932) panicked at crates/am-app/tests/serve_project.rs:244:27:
serve never started; output so far: [..., "agentic: agentic serve did not start: <tmp>/home/Library/Application Support/agentic-manager-projects/01a2d100-739c-718e-a0c4-5fa7b2af9dc4/drop-archive/.DS_Store can be read by other users (mode 644); run `chmod 600 ...`, then run agentic serve again"]
Summary [  18.848s] 64 tests run: 60 passed, 4 failed, 0 skipped
```

The fourth failure of run 2 was a mistake in a new test, corrected before run 1: `a_finder_name_that_is_not_one_plain_file_still_refuses_the_start` expected a refusal inside a folder `drop-archive/.DS_Store/` (see the note above). The other new tests pass before the change: they show what must stay refused.

## Plan Change Log

## Review Triage Log

Quick lens, by the builder over the diff, not by a fresh reader: no finding. A separate verify-only review (security) follows on the PR.

## Auto Run Result

- `Drops::holds` (`crates/am-app/src/serving.rs`) also accepts exactly `.DS_Store` directly in `drop-archive/` or the runtime folder. The checks of owner, type and number of names, the way the mode is changed and the second look are unchanged.
- The verification command below: 146 of 146 passed. Every matrix row has a test that ran; the last row's is the unit test in `serving.rs`.
- Residual risk, as in 12.37: the file is opened without `O_NONBLOCK`, so a FIFO put in its place between the look and the open could hang the start (DR-591 (2), closed by the owner).

## Verification

**Commands:**
- `cargo nextest run -p am-e2e -p am-app --test rule_15_permissions --test serve_project --test connectors_cleanup --lib` -- expected: all pass
- the commit's gate (`just check`) -- expected: passes

## Finishes

- finished 2027-01-01T11:28:38Z, source efbf4a341c8a
