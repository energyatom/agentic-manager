---
title: 'A Finder file in the drop folder does not keep the app from starting'
type: bugfix
ticket: 37
created: '2027-01-01'
status: built
baseline_revision: '60ab9c7fdb9d52cf36fba30add7c8f5a9b693149'
route: oneshot
route_source: auto
risk: medium
review: quick
review_source: pinned
lenses_ran: [quick]
review_loop_iteration: 0
context: []
source_seal: fe1978e2f980bc731f3b4fc29510701a6a0e39a1c5352edb02f67de5d9a1ba38
---

<intent-contract>

## Intent

**Problem:** A loose file directly in `drop/`, such as the `.DS_Store` that Finder writes when a person opens the folder, makes the next `agentic serve` refuse to start (DR-596). The message gives the `chmod`, but Finder can write the file again.

**Approach (approved by the owner, 2026-12-31):** The start also takes the other users' rights away from a file directly in `drop/`, whatever its name, by the same narrow rule as for the Sources' folders (story 12.33: a regular file, one name, the same owner). The check itself stays: after the start nothing in the runtime folder is readable by others. The file is never read, loaded or deleted. Links, hard links, folders with a wrong mode and files of another owner are refused as today.

</intent-contract>

## Implementation Notes

- **One rule, one more place.** Only the question "where does the file lie" changes (`Drops::holds` in `crates/am-app/src/serving.rs`): directly in `drop/`, beside directly in `drop/<source>/` and `drop-archive/<source>/`. What kind of file it must be, how its mode is changed (through the open file, which must be the one that was looked at) and the second look by the unchanged check are 12.33's code, used as it is.
- **Not the archive's parent.** A loose file directly in `drop-archive/`, in the runtime folder itself or anywhere else is refused as today; the owner's answer names `drop/` only.
- **"Never read".** The start opens the file to change its mode, as 12.33 does, and reads none of its bytes. A load looks only inside `drop/<source>/`.
- `a_loose_file_beside_a_drop_folder_still_refuses_the_start` had `drop` in its list of refused places. That row is what this story changes, so it moves to the new test; `records`, `one/drop` and the app data dir's own `drop` are added to the refused places.

### Red run

On the unchanged source, before any `src/` edit (temporary folder names shortened to `<tmp>`).

1. `cargo nextest run -p am-e2e --test rule_15_permissions --no-fail-fast`:

```
FAIL [   0.709s] (25/27) am-e2e::rule_15_permissions a_loose_file_directly_in_drop_is_made_owner_only_and_starts
thread 'a_loose_file_directly_in_drop_is_made_owner_only_and_starts' (77470578) panicked at crates/am-e2e/tests/trust/rule_15_permissions.rs:414:54:
called `Result::unwrap()` on an `Err` value: Refusal("agentic serve did not start: <tmp>/rt/drop/.DS_Store can be read by other users (mode 644); run `chmod 600 <tmp>/rt/drop/.DS_Store`, then run agentic serve again")
Summary [   0.800s] 27 tests run: 26 passed, 1 failed, 0 skipped
```

2. The real server. `cargo nextest run -p am-app --test serve_project a_finder_file`:

```
FAIL [   2.468s] (1/1) am-app::serve_project a_finder_file_directly_in_drop_does_not_block_the_start_and_is_never_loaded
thread 'a_finder_file_directly_in_drop_does_not_block_the_start_and_is_never_loaded' (77470936) panicked at crates/am-app/tests/serve_project.rs:244:27:
serve never started; output so far: [..., "agentic: agentic serve did not start: <tmp>/home/Library/Application Support/agentic-manager-projects/01a2cdb6-4786-77da-93b3-acd702661aca/drop/.DS_Store can be read by other users (mode 644); run `chmod 600 ...`, then run agentic serve again"]
Summary [   2.469s] 1 test run: 0 passed, 1 failed, 25 skipped
```

`links_and_loose_folders_directly_in_drop_still_refuse_the_start` passed before the change: it shows what must stay refused.

### Found, not changed

Finder can also write a `.DS_Store` directly in `drop-archive/` or in the runtime folder itself, when a person opens those. Such a file still makes the next start refuse, with the `chmod` in words. The owner's answer covers `drop/` only, so this stays as it is.

## Review Triage Log

Quick lens, by the builder over the diff: no finding. A separate verify-only review (security) follows on the PR.

## Verification

- `cargo nextest run -p am-e2e -p am-app --test rule_15_permissions --test connectors_cleanup --test serve_project --test sample_drop_seed --lib`: 153 of 153 passed.
- A file of another owner cannot be made in a test, so the unit test in `serving.rs` gives the runtime folder another owner, as 12.33's does; it now covers `drop/` too.
- No Cargo.toml, licence, API type or migration changes. The full gate runs in the commit.

## Finishes

- finished 2026-12-31T20:08:25Z, source fe1978e2f980
