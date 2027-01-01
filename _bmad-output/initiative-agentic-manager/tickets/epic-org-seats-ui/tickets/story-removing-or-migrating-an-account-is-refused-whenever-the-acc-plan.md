---
title: 'Removing or migrating an Account is refused whenever the Accounts file changed since its question (5.77)'
type: bugfix
ticket: 77
created: '2027-01-02'
status: built
baseline_revision: '05f9679f7b2a2c6a387e42b39854305e5a36167d'
route: full
route_source: pinned
risk: high
review: quick
review_source: pinned
lenses_ran: [quick]
review_loop_iteration: 0
followup_review_recommended: false
context:
  - '{project-root}/AGENTS.md'
  - '{project-root}/crates/am-app/src/accounts/remove.rs'
  - '{project-root}/crates/am-app/src/accounts/migrate.rs'
  - '{project-root}/crates/am-app/src/user.rs'
  - '{project-root}/crates/am-app/tests/support/account_desk.rs'
warnings: [oversized]
deferred: []
source_seal: 34560dcc20ac87f7677bb814714824d7a7470dc4170bae9b154199e4ad18440c
---

<intent-contract>

## Intent

**Problem:** AD-15 refuses a removal and a migration when the user Accounts file differs on the fresh read under `user.lock`. The code lets the app's own later save of another Account through, and a rollback does not read again under the lock at all (DR-656; owner, option A).

**Approach:** The look under the lock compares the file's bytes with those the confirmation was bound to, in `remove` and in `migrate`. The rollback takes the lock for a fresh read, as AD-15 asks.

## Boundaries & Constraints

**Always:** Everything refused today stays refused, in today's words. The confirmation stays bound to the whole file. A migration's own writes under its one lock do not refuse its next one. What was started and cut off can still be finished. `user.lock` is never held while the project's writer is waited for.

**Never:** Source changes outside `remove.rs` and `migrate.rs`; a change to `change_card`, `replace_key` or `Standing::still`; an AD edit; a changed assertion in an existing test; a real key; a sleep that decides a test's outcome.

## I/O & Edge-Case Matrix

"Other save" is another Account saved by the app, with its History entry, after the command's first look and before it gets `user.lock`.

| Scenario | Input / State | Expected Output / Behavior | Error Handling |
|----------|--------------|---------------------------|----------------|
| REMOVE | confirmed removal; other save | refused as changed, to start again; file, records and keychain as the other save left them; chain verifies | started again, it succeeds |
| REMOVE_STARTED | the same, for a removal cut off after its start | the same; the start stays recorded once | started again, it is finished |
| REMOVE_LEFT | the same, when the Account has already left the file (the finish sentence) | the same; no end recorded | started again, the end is recorded |
| MIGRATE | confirmed first migration of two new Accounts; other save | refused as changed; also no backup, project files and project History unchanged | started again, both are added in one go |
| MIGRATE_CUT | the same, for a migration cut off after its first Account | the same | started again, the first is present and the second is added |
| ROLLBACK | confirmed rollback; other save | refused as changed; old file still absent | started again, it is restored byte for byte |

</intent-contract>

## The trace (made before any source change; read in the code)

**What `migrate` does, in order.** Plan again without a lock and compare the binding, which holds the whole file's hash. Get the project's writer. Take `user.lock`, which settles a write that a crash cut off (that changes records, never the file's bytes). `still_as_shown` reads everything again. Then one user-store transaction for each new Account, all under this one lock. Release the lock. Write the backup and its manifest and check their hashes. Last, one `ConfigMigration` renames in the project and removes the old file.

**A refusal by the look under the lock** comes before the first write of this call, so it undoes nothing and needs no rollback. In each case the person chooses *Migrate…* again and gets new sentences.

- *First migration.* On disk: the other save, the old file, no backup, no record of this migration. Started again, an Account the other save added under the same id counts as present, or is a clash that a new id solves.
- *Started again after one that added only some.* The Accounts added earlier are in the file with their records, and the old file is still there. The refusal leaves exactly that. Started again they count as present. A renamed one is recognised by its `account_listed` record or the manifest, when the same new id is given again.
- *Own writes.* The look runs once, before the loop. Each step of the loop reads the file afresh under the same lock for its own edit. A stricter look therefore cannot refuse the migration's own next write.

**The rollback.** `roll_back` plans twice without `user.lock`, compares the binding, and re-creates the old file through the project's writer. It writes nothing on this Mac's side. The gap is confirmed: between that comparison and the restore, another process can move an Account of the old file to another destination, which `restorable` exists to refuse, or save another Account. AD-15 (3) names the rollback among the calls that anything different under `user.lock` refuses. The fix is in `migrate.rs` alone: take the lock, plan and compare again, release it, then restore. A refusal leaves the old file absent, its backup whole and this Mac's list as the other save left it; *Put the old file back…* is offered as before. If the other save moved one of its Accounts elsewhere, the plan says so, as it does today. AD-15 (1) forbids holding `user.lock` while waiting for the project's writer, so the lock goes before the restore, as it does in a migration.

Taking the lock has the effects every other Account command has: it waits at most 10 s, then refuses in words; it settles a cut-off write, which the answer must tell (DR-460); and it creates a missing user store, marked `recovered` because backups exist.

**The removal.** Its look under the lock comes before the start record, the key's deletion and the file's write. A removal cut off after its start keeps its start record and the Account; the refusal changes neither, and the next one finishes it. When the Account has left the file, `finish_left` compares no bytes today, though its sentence is bound to them: the same gap. The same check goes there, before it records the end. When another process's lock has finished the removal meanwhile, nothing is left to write, and the true report of today stays.

**Result.** No refusal leaves something that a person cannot finish or undo, and nothing outside the two files is needed. No owner decision.

## Code Map

- `crates/am-app/src/accounts/remove.rs` -- `Whole::still` (called in `remove` after `planned` under the lock): replace `Standing::still` by equal `standing.file.sha256`; `id` is then unused there. `planned` under the lock already refuses an outside change and a file with a problem. `Planned::Finish` and `finish_left`: carry the hash of the sentence's read and compare it in the branch that records the end, after the `gone_file` check and before `exists`; words: `changed(id)`.
- `crates/am-app/src/accounts/migrate.rs` -- `still_as_shown`: the loop over `then.entries` becomes one comparison of `sha256`, and refuses a file with a `problem` too (an unreadable file has no hash, as no file has). Same words. `roll_back`: see the trace; `card::lock`, `card::settled` and `card::telling` as in `move_accounts`; `migrate` wraps it in `telling`. Update the module comment on the rollback.
- `crates/am-app/src/accounts/add.rs` -- `Reads::still`, the pattern of story 5.72. Read only.
- `crates/am-app/src/user.rs` -- `Locked::take` settles; `Standing::still` loses its last user (story 5.76 removes it). Read only.
- `crates/am-app/tests/accounts_remove.rs` -- `Env::writer` holds `user.lock` until dropped; `cut`, `accepted_hand_edit`, `crashes` (runs a command on its own thread), `Env::state`, `Kit::calls`.
- `crates/am-app/tests/accounts_migrate.rs` -- `Env::user_writer`, `setup(false, false)`, `migrated_without_clash`, `State::of`; `a_change_on_the_user_list_since_the_sentence_refuses` shows how another process's add is written. `fail_writer_at(<user dir>, AfterRename)` cuts a migration off after its first Account.

## Tasks & Acceptance

**Execution:**
- [x] `crates/am-app/tests/support/user_lock_wait.rs` -- the forced order, see Design Notes -- shared by both test files
- [x] `crates/am-app/tests/accounts_remove.rs` -- REMOVE, REMOVE_STARTED, REMOVE_LEFT
- [x] `crates/am-app/tests/accounts_migrate.rs` -- MIGRATE, MIGRATE_CUT, ROLLBACK
- [x] `crates/am-app/src/accounts/remove.rs` -- compare the bytes in both looks under the lock
- [x] `crates/am-app/src/accounts/migrate.rs` -- compare the bytes; the rollback reads again under the lock

**Acceptance Criteria:**
- Given any row of the matrix, when the command is refused, then no key was read, stored or deleted by it and no canary is in its words.
- Given the existing tests of both files, when the change is in, then they pass with their assertions unchanged.

## Implementation Notes

### Red run

2027-01-02, before any source change. One new test for each row of the matrix; all six fail, the 63 older tests of both files pass. Long lines are cut with `…`, paths with `<tmp>`.

```
$ export CARGO_TARGET_DIR=~/cargo-target/s577; cargo nextest run --manifest-path /Users/hiteshmamgain/Developer/agentic-manager/.claude/worktrees/s577/Cargo.toml -p am-app --test accounts_remove --test accounts_migrate --no-fail-fast

FAIL am-app::accounts_migrate another_account_saved_before_the_lock_refuses_the_migrate
    panicked at crates/am-app/tests/accounts_migrate.rs:2064:5:
    assertion `left != right` failed: agentic: Moved the Accounts of <tmp>/projects/p to this Mac's Accounts (…): added cloud (carried over), spare …
      left: 0
     right: 0
FAIL am-app::accounts_migrate another_account_saved_before_the_lock_refuses_a_cut_off_migrate
    panicked at crates/am-app/tests/accounts_migrate.rs:2064:5:
    assertion `left != right` failed: agentic: Moved the Accounts of <tmp>/projects/p to this Mac's Accounts (…): added spare (unconfirmed). …
      left: 0
     right: 0
FAIL am-app::accounts_migrate another_account_saved_before_the_lock_refuses_the_rollback
    panicked at crates/am-app/tests/support/user_lock_wait.rs:77:13:
    the command ended without waiting for user.lock
FAIL am-app::accounts_remove another_account_saved_before_the_lock_refuses_a_removal
    panicked at crates/am-app/tests/accounts_remove.rs:1376:5:
    assertion `left == right` failed: agentic: Removed the Account 'cloud' from this Mac's Accounts. Its key was deleted from this Mac's Keychain. …
      left: 0
     right: 1
FAIL am-app::accounts_remove another_account_saved_before_the_lock_refuses_a_started_removal
    panicked at crates/am-app/tests/accounts_remove.rs:1376:5:
    assertion `left == right` failed: agentic: Removed the Account 'cloud' from this Mac's Accounts. Its key was deleted from this Mac's Keychain. …
      left: 0
     right: 1
FAIL am-app::accounts_remove another_account_saved_before_the_lock_refuses_the_end_of_a_removal
    panicked at crates/am-app/tests/accounts_remove.rs:1376:5:
    assertion `left == right` failed: agentic: The removal of the Account 'cloud' is finished: it was no longer in accounts.yaml. …
      left: 0
     right: 1

Summary [  22.527s] 69 tests run: 63 passed, 6 failed, 0 skipped
error: test run failed
```

From the review, before its fix: a rollback that settles a cut-off write said that this Mac's Accounts are unchanged. The same run has the three migrate tests above, now with every project file compared; they pass.

```
$ export CARGO_TARGET_DIR=~/cargo-target/s577; cargo nextest run --manifest-path /Users/hiteshmamgain/Developer/agentic-manager/.claude/worktrees/s577/Cargo.toml -p am-app --test accounts_migrate --no-fail-fast another_account_saved_before_the_lock a_rollback_that_settles

FAIL am-app::accounts_migrate a_rollback_that_settles_a_cut_off_write_does_not_say_unchanged
    panicked at crates/am-app/tests/accounts_migrate.rs:2198:5:
    agentic: Put models/accounts.yaml back in <tmp>/projects/p from … This Mac's Accounts are unchanged. It also completed the interrupted write of accounts.yaml (History entry …). …

Summary [   1.184s] 4 tests run: 3 passed, 1 failed, 45 skipped
error: test run failed
```

The helper finds the waiting command by the lock file's inode alone: on macOS `/dev/fd` reports another device number than the file's own.

## Plan Change Log

## Review Triage Log

### 2027-01-02 — Review pass
- verdicts: 2 findings — high 0, medium 0, low 2, false 0, maybe-false 0
- findings:
  - `[low]` `[patch]` `roll_back`: when the lock settled a cut-off write, the answer said that this Mac's Accounts are unchanged and then told of a completed write — real, `card::settled` followed that sentence. The sentence is left out in that case; a failing test came first (second block of the red run).
  - `[low]` `[patch]` `accounts_migrate.rs`, `refused_by_another_save`: `State` holds no other project file, so "project files unchanged" was not proved — real gap in the test, not in the code. Every project file is now compared, path and bytes.

## Design Notes

**The forced order.** No hook in the source is needed. The test takes `user.lock` first, as another process that saves would, and starts the command on its own thread. The first look takes no lock, so it passes. The command then opens `user.lock` and waits. The test sees that moment because its own process has a second open file with the lock file's inode, in `/dev/fd`. Only then does it save the other Account and release the lock. The command therefore always looks before the save and gets the lock after it. The helper polls for that moment, but the poll decides nothing: it ends when the command waits, or, with a clear failure, when the command ended without waiting (today's rollback) or after a generous bound.

**Words.** The ticket keeps today's words, so a removal refused by another Account's save still says that what this Mac holds of the Account, or what names it, changed.

## Verification

**Commands:**
- `CARGO_TARGET_DIR=~/cargo-target/s577 cargo nextest run -p am-app --test accounts_remove --test accounts_migrate --test accounts_card --test user_accounts` -- expected: all pass
- The new tests with `--stress-count 50` -- expected: 50 of 50
- `just check` -- run by git's pre-commit on the commit

## Auto Run Result

- **Change:** a removal, the end of a removal, a migration and a rollback are refused when the bytes of the user Accounts file changed between their first look and `user.lock`. The rollback now takes that lock for a fresh read and releases it before the restore.
- **Files:** `remove.rs` and `migrate.rs` (the checks); `accounts_remove.rs` and `accounts_migrate.rs` (seven new tests, no old assertion changed); `support/user_lock_wait.rs` (the forced order).
- **Review:** two low findings, both patched; none deferred or rejected. Follow-up review recommended: false (patched: 2 low). The separate security review of this story still follows.
- **Verified:** the four Accounts test files, 198 of 198; the seven new tests, 50 of 50 rounds. Before the two review patches: `am-server` `accounts_api` 40 of 40, `am-e2e` `widening_hold_legacy_accounts` 4 of 4, clippy on `am-app` clean.
- **Left as it is:** between the release of `user.lock` and the restore, another save can still come; AD-15 (1) forbids holding the lock while the project's writer is waited for. Checked by reading only, with no new test: an unreadable Accounts file under a migration's lock, and a removal that another process finished meanwhile. `Standing::still` has no caller in these two files now; story 5.76 removes it.

## Finishes

- finished 2027-01-01T20:04:38Z, source 34560dcc20ac
