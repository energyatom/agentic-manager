---
title: 'The start never removes the last copy of a loaded file'
type: bugfix
ticket: 35
created: '2026-12-31'
status: built
baseline_revision: 'ae93a37548796eca17d4487f180cafac1357634a'
route: oneshot
route_source: auto
risk: medium
review: verify-only
review_source: pinned
review_loop_iteration: 0
context: []
source_seal: 29cb387fb1b545b586f9bb214b1bb4ca34ff93d17ac12ef701f665c258d6fb88
---

<frozen-after-approval reason="human-owned intent — do not modify unless human renegotiates">

## Intent

**Problem:** At the start, the app finishes a move that a crash cut in half: it finds the file's other name in the Source's archive or drop folder and then removes the hidden `.loaded-<sha256>` name. If the same user deletes the other name between the two steps, the last copy is removed (DR-597, from DR-594 point 2).

**Approach:** Immediately before the removal the start looks again, at both names. It removes the hidden one only if both are still the same file and that file still has its two names; otherwise the hidden name stays. What the start repairs and what it refuses stay as they are.

</frozen-after-approval>

## Implementation Notes

Oneshot, in `finish_moves` in `crates/am-connectors/src/local_repository.rs` only. The check at the start in `am-app` is not touched.

### Decisions

- **What is checked again.** First the hidden name, then, as the last call before the removal, the other name. Each must be a regular file with the same device and inode as before, and exactly two names. The owner's rule is at least two names. Story 12.34 finishes a move only for exactly two, and that stays: a file that gained a third name meanwhile is kept, which is the safe side.
- **How small the moment is.** Between the look at the other name and the removal there is no other file call, only a comparison: the two system calls follow each other directly (not timed). Before this story the start also closed the folder's listing in between, and relied on a count of names that it had read before it went through the folders. The moment is not zero: a deletion that lands exactly between those two calls still loses the file.
- **No way that leaves none was found.** No system call says "remove this name only if the file has another one".
  - Renaming the hidden name onto the other one does nothing when both are the same file (POSIX), and would replace a different file put there meanwhile.
  - The rename that never replaces a file is refused while the other name exists, so the normal case would still need a removal.
  - Moving the hidden name elsewhere loses nothing, but leaves the file with two names. The check then still refuses a loose one, and the archive holds the file twice. That changes what the start repairs, which the ticket rules out.
- **The test's way in.** `finish_moves_after(owner, found)` is `finish_moves` with a call to `found` between the two steps, hidden from the docs. `finish_moves` passes one that does nothing. It takes no decision from the caller, and needs no new feature or dependency.

### Red run

1. On the unchanged source, before any `src/` edit. `cargo nextest run -p am-e2e --test connectors_cleanup the_last_copy`:

```
error[E0599]: no method named `finish_moves_after` found for struct `LocalRepository` in the current scope
   --> crates/am-e2e/tests/trust/connectors_cleanup.rs:910:71
error: could not compile `am-e2e` (test "connectors_cleanup") due to 1 previous error
```

2. With the call to `found` added and nothing else changed, so the removal still behaved as before. The same command:

```
FAIL [   0.786s] (1/1) am-e2e::connectors_cleanup the_last_copy_is_kept_when_the_other_name_goes_during_the_start
thread 'the_last_copy_is_kept_when_the_other_name_goes_during_the_start' (71353725) panicked at crates/am-e2e/tests/trust/connectors_cleanup.rs:919:13:
assertion `left == right` failed: deleted, archived true
  left: false
 right: true
Summary [   0.792s] 1 test run: 0 passed, 1 failed, 26 skipped
```

The hidden name was gone and with it the last copy. The test's rows with both names in place show what must stay.

## Verification

**Commands** (each with its own `export CARGO_TARGET_DIR=~/cargo-target/s1235`):
- `cargo nextest run -p am-e2e --test connectors_cleanup --test rule_15_permissions --test connectors_watch` -- expected: passes
- `just check`, by the commit -- expected: passes

## Finishes

- finished 2026-12-31T09:03:08Z, source 29cb387fb1b5
