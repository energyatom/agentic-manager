---
title: 'Confirm move writes its audit entry before it re-points the project'
type: bugfix
ticket: '42'
created: '2026-12-29'
status: built
baseline_revision: 'eac95339b419db179fa4c03757f62cc27fe6c354'
route: full
route_source: auto
risk: medium
review: quick
review_source: pinned
context:
  - '{project-root}/AGENTS.md'
  - '{project-root}/docs/owner-standing-rules.md'
source_seal: 5ddcdbebc120bc1bb4efd130a7ae65ba32b1cabc0d1394db523a7e3305facd37
---

<intent-contract>

## Intent

**Problem:** (DR-512) With an old runtime folder in the project, or an unfinished move out of it, Confirm move re-points the root record before its audit entry is written, because the store that takes the entry is made by the move, and the move ran after the root record. A failure in between leaves a re-pointed project and no entry.

**Approach:** The move is two parts already: copy the old folder's files into the runtime folder, then take the old folder out of the project. For Confirm move the copy comes first and only makes the store; the audit entry goes into it; then the root record, the index, and the old folder's move out. The move journal names the decision, so that the next start can tell an entry that stands from one that does not.

## Boundaries & Constraints

**Always:** before the entry is committed, the root record, the index, the marker, `company.yaml` and the old folder are byte-identical; one entry by the owner for the decision; the old folder is kept, never deleted; the store that holds the entry is never copied over.

**Never:** no change to Open here anyway with an old folder (story 19's accepted order), to an ordinary open that moves an old folder out, or to Treat as new and Keep (refused while an old folder is there); no change to AD-32; no new dependency.

</intent-contract>

## Implementation Notes

### The order, and what is on disk after a stop at each step

Confirm move with an old folder or an unfinished move:

| # | Step | On disk after a stop here | The next start |
|---|------|---------------------------|----------------|
| 1 | `legacy::fill`: copy the old folder's files into the runtime folder; the journal says `copied` and names the decision (a new UUID) and the folder it is for | Runtime folder: a store that is nobody's yet. Old folder, record, index, marker, `company.yaml`: as before | Asks again. A move copies the old folder again over the abandoned store (its `-wal` and `-shm` go first) |
| 2 | Open and migrate the store | The same | The same |
| 3 | **`project.moved` by the owner, with the decision's UUID in its args** | The entry stands; the record still names the old root | Finds the entry the journal names and does steps 4 and 5 from it, before it looks at the folder. No question, no second entry |
| 4 | Root record, then index | Record names the new folder; the journal still says `copied` | The record is the same; step 5 |
| 5 | `legacy::settle`: the journal says `moving`, with the kept folder's name and no decision | The store is the project's for good | An ordinary unfinished move: goes on from the journal, as before this story |
| 6 | The old folder leaves the project | Kept folder in the runtime folder | As before |
| 7 | `project.legacy_moved`, journal `done`, marker | | As before |

- **A move that had passed its copy before the decision** (journal `moving` or `id-written`): the store is already there, so step 1 only adds the decision to the journal.
- **The commit point is the audit entry itself**, not a journal phase written after it, so there is no gap between the two in which a start would ask twice.
- **The entry decides also when another folder is opened first.** Every start finishes what an entry decided (record, index, journal) before it classifies the folder. So the folder the project left, once its disk is back, is a copy of the project; it does not open as the project and copy its old store over the entry.
- **A decision with no entry leaves nothing behind that counts**: when the first disk is back, the project there moves its own old folder out and its store is filled from that one. What stays is the backup taken before the abandoned store was migrated, in `backups/pre-migration/`; no open reads it.

### The ticket's stop rule

"If Confirm move can only be done by moving the old folder, or changing anything else the decision causes, before its entry, the story stops." It can be done without: step 1 reads the old folder and writes only inside the project's own runtime folder. That is the "opens and migrates the store" AD-32 puts before the entry. AD-32's exception is neither used nor widened.

### With another Mac's marker too

Confirm move followed by Open here anyway on the same folder is carried out in one go, and it takes the audited order: both entries, then the record. Story 19's accepted order is for Open here anyway alone.

### Code

- `am-store::legacy`: `Decision`, `DECISION_ARG`, `fill`, `decided`, `settle`; the journal has an optional `decision` line; `move_legacy` shares the copy with `fill`.
- `am-app::runtime`: `audit_first` holds for a confirmed move with an old folder; `settle_moves` before the check of root and id; two stop points for tests.
- The audit entry is still the typed `WriteCommand::Audit` with the owner as its actor.

### Red run

Before any change under `crates/*/src`. `cargo nextest run -p am-app --test confirm_move_legacy --no-fail-fast`, with the tests of a stop before the entry and of no fault:

```
        FAIL [   0.892s] (3/6) am-app::confirm_move_legacy a_fault_before_the_entry_changes_nothing_with_an_old_folder
    thread 'a_fault_before_the_entry_changes_nothing_with_an_old_folder' (50514957) panicked at crates/am-app/tests/confirm_move_legacy.rs:272:5:
    assertion `left == right` failed: Whole: the root record was re-pointed before its audit entry
      left: "/private/var/folders/lg/918txq0s3vx0bvss7zd33lph0000gn/T/.tmpugaeci/b"
     right: "/private/var/folders/lg/918txq0s3vx0bvss7zd33lph0000gn/T/.tmpugaeci/a"

        FAIL [   0.910s] (5/6) am-app::confirm_move_legacy a_fault_before_the_entry_changes_nothing_with_a_move_stopped_after_its_copy
    assertion `left == right` failed: Copied: the root record was re-pointed before its audit entry
      left: "/private/var/folders/lg/918txq0s3vx0bvss7zd33lph0000gn/T/.tmpCr66a5/b"
     right: "/private/var/folders/lg/918txq0s3vx0bvss7zd33lph0000gn/T/.tmpCr66a5/a"

        FAIL [   0.854s] (2/6) am-app::confirm_move_legacy a_fault_before_the_entry_changes_nothing_with_a_move_stopped_after_its_rename
    assertion `left == right` failed: Gone: the root record was re-pointed before its audit entry
      left: "/private/var/folders/lg/918txq0s3vx0bvss7zd33lph0000gn/T/.tmpVcRGqf/b"
     right: "/private/var/folders/lg/918txq0s3vx0bvss7zd33lph0000gn/T/.tmpVcRGqf/a"

        PASS [   2.343s] (6/6) am-app::confirm_move_legacy confirm_move_opens_the_project_with_its_old_state_and_one_entry
     Summary [   2.344s] 6 tests run: 1 passed, 5 failed, 0 skipped
        FAIL [   0.855s] (1/6) am-app::confirm_move_legacy with_another_macs_marker_too_nothing_changes_before_the_entry
        FAIL [   0.892s] (4/6) am-app::confirm_move_legacy a_decision_that_stopped_before_its_entry_leaves_the_recorded_project_its_own_state
```

The fault point before the entry is not reached today, so the decision goes through. The one that passes pins the result without a fault, which was right already.

Then the tests of a stop after the entry were added; they name two stop points and a store API that do not exist yet:

```
error[E0599]: no variant, associated function, or constant named `AfterDecisionAudit` found for enum `am_app::runtime::testing::FailPoint` in the current scope
   --> crates/am-app/tests/confirm_move_legacy.rs:371:29
error: could not compile `am-app` (test "confirm_move_legacy") due to 2 previous errors

error[E0432]: unresolved imports `am_store::legacy::DECISION_ARG`, `am_store::legacy::Decision`
  --> crates/am-store/tests/legacy.rs:20:30
error[E0425]: cannot find function `fill` in module `legacy`
   --> crates/am-store/tests/legacy.rs:325:13
error: could not compile `am-store` (test "legacy") due to 10 previous errors
```

"Return and Esc in the confirmation change nothing" holds already and is pinned by story 19's `web/src/decision/decision.test.tsx` and `web/e2e/decisions.spec.ts`; this story does not touch `web/`.

## Plan Change Log

- After the first green run: `entry_stands` looks for the `args` column, not for this version's schema number. After an app update the number would have hidden an entry that stands, and the store would have been copied over.
- Review round 1: `fill` names the decision before it copies and returns the old folder's lock, which `move_filled` holds to the end; a new copy first removes every file the last one brought; `discard_abandoned` drops a copy that names a decision with no entry when the recorded folder has no old folder; an old folder of `b` is kept beside the one kept from `a`; `settle_moves` fails only for the project being opened.

## Review Triage Log

### Round 1 (one read-only reviewer): no high, 2 medium, 4 low, 2 that were there before

The tests for the findings were added first and failed (`cargo nextest run -p am-app --test confirm_move_legacy`, 15 run, 7 failed; three of the seven are earlier tests whose count of kept folders was raised from 1 to 2 for the last row but two below):

```
a_file_only_the_abandoned_folder_had_does_not_stay_in_the_project: assertion failed: !in_store.exists()
an_abandoned_decision_does_not_block_a_folder_without_an_old_one: not opened: the move journal in ... says the old runtime folder .../a/.agentic is still being copied, but it is gone; put it back and open the project again
a_decision_that_cannot_be_finished_blocks_no_other_project: not opened: the folder project ... was moved to cannot be read from .../legacy-move.journal
a_second_old_folder_is_kept_beside_the_first: it opens (the open was held)
```

| Finding | Severity | Result |
|---|---|---|
| An abandoned decision leaves files only the other folder had in the project's runtime folder | medium | Fixed |
| The old folder's lock is let go between the copy and the move out | medium | Fixed within one start. After a stop once the entry stands, the lock is free until the next start, as after any stopped move; what an older binary writes then is in the kept folder, not in the store |
| One project's unfinished decision can keep every other project closed | low | Fixed |
| An abandoned copy can keep a project without an old folder closed | low | Fixed for the recorded folder. A third folder without an old one is still told to put it back |
| Tests missing: the command line flag, another project's broken journal, a stop in the copy | low | Added |
| DR-512 not closed in the diff | low | The register is the product owner's; reported for closing |
| There before: with `a`'s folder kept already, a different old folder in `b` was copied over the kept one | medium | Fixed: it is kept under its own name |
| There before: Confirm move without an old folder, stopped between entry and record, asks again and writes a second entry | low | Not changed: story 19's behaviour, outside this ticket |

### Round 2 (the same reviewer): no high, 2 medium, 3 low

Tests first again (`cargo nextest run -p am-store --test legacy`, 17 run, 2 failed):

```
an_ordinary_copy_of_another_folder_is_set_aside: assertion `left == right` failed: []  left: 0  right: 1
an_old_folder_changed_after_the_entry_still_moves_out_by_copy: Err(LegacyUnverified { dir: ".../p/.agentic", file: "knowledge/seat-one/guide.md" })
```

| Finding | Severity | Result |
|---|---|---|
| Under a cloud root, an old folder that changed after the stop could never leave, and the project stayed closed | medium | Fixed: the copy is checked against the folder as it is, not against the journal's manifest |
| A new copy could delete the finished copy of a folder whose disk is gone for good | medium | Fixed: such a copy is set aside under a kept name |
| The decision was named one write after the journal began | low | Fixed |
| A project folder renamed after a copy cut short keeps the partial copy beside the full one | low | Accepted: nothing is lost |
| Claims: what an abandoned decision leaves; the test of a stop in the copy; `projects forget` | low | Corrected above and here: the test now stops in phase `copying`; Confirm move then `projects forget` is covered at the store level only (`a_store_that_holds_the_entry_is_never_filled_again`) |

### Verify-only pass

Round 2's findings 1, 2, 3 and 5 are closed; no new medium or higher.

## Verification

The four test files below: 89 run, 89 passed; `open_decisions` and `runtime_open` are not edited.

**Commands:**
- `cargo nextest run -p am-store --test legacy`
- `cargo nextest run -p am-app --test confirm_move_legacy --test open_decisions --test runtime_open`
- the commit's `just check`

## Finishes

- finished 2026-12-29T11:22:57Z, source 5ddcdbebc120
