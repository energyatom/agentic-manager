---
title: 'A run queued before an unsaved stop does not start after the restart'
type: bugfix
ticket: 42
created: '2027-01-01'
status: built
baseline_revision: 'fe16010'
route: oneshot
route_source: auto
risk: high
review: quick
review_source: pinned
lenses_ran: []
review_loop_iteration: 0
context: []
source_seal: d32c949e890be3f0285a1591401352c3b551e89125439da6a82f431fa2ca10a4
---

<intent-contract>

## Intent

**Problem:** A person's Stop everything also cancels the runs that wait in the queue. When the stop could not be saved, that cancel often fails too, and the writer tries it again only after a later command. With no later command the run is still queued at the restart, starts, and can spend (DR-621).

**Approach:** While the cancel is owed, it is tried again at a fixed interval, and once more when the writer ends, before it closes the database. Until it is done, the words about this stop also say that runs already in the queue can start after a restart, and a server that ends with it still owed says so in its log and on its error output.

**Limits:** Only the runs that a saved stop would cancel, by the same command and with the same audit entries. A run that a person queued after the stop is left alone. No file beside the database, nothing new asked at the next start.

</intent-contract>

## Implementation Notes

- `UnsavedStop` (am-store) also holds whether the cancel is owed (`owes_cancel`). Only the writer sets and clears it: set with the hold, before the failed stop is answered; cleared when the cancel is committed, or when a later stop is saved (that one cancels the same runs).
- The writer tries the cancel after each command, as before, when it is asked to (`Writer::cancel_owed_runs`), and after its last command, before the connection closes.
- The scheduler's loop asks every 5 seconds of its own clock, so FakeClock drives it. am-store has no clock of its own.
- The sentence is added only while the cancel is owed: the answer to Stop all, the refused or partial release, the log, `agentic status`, `agentic stop` and the app's banner. The app's state has a new field, `queuedCancelOwed`; it is true only while there is such a run, so that the banner follows the run's own update.
- EXPERIENCE.md fixes no words for a stop that could not be saved, so no change of Sally's is needed.
- `agentic stop` with no server opens the store itself, so it says the same once it closed it.
- Left as they are: the refusals of other actions during the hold (Approve once, the paid test, an event's notice). DR-616 (2) to (5) are not this story.
- Cannot be covered (the ticket says so): a server that is killed first, or whose database can never be written.

### Red run

2027-01-01, before any `src/` edit: `cargo nextest run -p am-e2e -p am-app --no-fail-fast -E 'test(unsaved_stop) | test(the_words_say_that_queued_runs)'`

```text
thread 'a_run_queued_before_an_unsaved_stop_does_not_start_after_the_restart' panicked at crates/am-e2e/tests/engine/trigger_chain_refusals.rs:672:5:
assertion `left == right` failed: the run queued before the stop started after the restart
  left: ["cancel_all", "queued:wf-b", "queued:wf-c"]
 right: ["cancel_all", "queued:wf-c"]

thread 'the_cancel_an_unsaved_stop_owes_is_tried_again_while_the_server_runs' panicked at crates/am-e2e/tests/engine/trigger_chain_refusals.rs:695:5:
event am_engine::scheduler message=agentic stop: the stop flag could not be written (database error: test fault: this commit fails); this server starts nothing until it restarts
event am_engine::scheduler message=agentic stop: every run this server drives is stopped at its next safe point, and nothing starts on its own until this server restarts

thread 'the_words_say_that_queued_runs_can_start_until_they_are_cancelled' panicked at crates/am-e2e/tests/trust/rule_11_stop_unsaved.rs:254:5:
assertion `left == right` failed
  left: Null
 right: false

thread 'an_unsaved_stop_with_no_server_says_whether_queued_runs_can_start' panicked at crates/am-app/tests/stop_hold_cli.rs:452:5:
agentic: Stop everything could not be persisted (database error: test fault: this commit fails); the runs are still stopped below
agentic: run 01a2cf43-532f-7269-aa5c-322f2197c1bf was not cancelled: database error: test fault: this commit fails

thread 'a_server_cancels_the_queued_runs_of_an_unsaved_stop_or_says_that_they_can_start' panicked at crates/am-app/tests/serve_project.rs:1325:5:
{"code":"stop-not-persisted","message":"Everything is stopped (0 running workflows). This stop is in force now, but it could not be saved, so it will not hold after a restart. Until then nothing starts on its own; no schedule was paused.", ...}

     Summary [   3.469s] 10 tests run: 5 passed, 5 failed, 3192 skipped
        FAIL am-e2e::rule_11_stop_unsaved the_words_say_that_queued_runs_can_start_until_they_are_cancelled
        FAIL am-e2e::trigger_chain_refusals the_cancel_an_unsaved_stop_owes_is_tried_again_while_the_server_runs
        FAIL am-app::stop_hold_cli an_unsaved_stop_with_no_server_says_whether_queued_runs_can_start
        FAIL am-e2e::trigger_chain_refusals a_run_queued_before_an_unsaved_stop_does_not_start_after_the_restart
        FAIL am-app::serve_project a_server_cancels_the_queued_runs_of_an_unsaved_stop_or_says_that_they_can_start
```

The five that pass are older tests whose names match the filter.

The app's banner, `npm test -- src/stop/StopEverything.test.tsx`:

```text
 FAIL  src/stop/StopEverything.test.tsx > A stop that could not be saved > says that queued runs can start after a restart only until they are cancelled
Expected: "Runs already in the queue can start after a restart until they are cancelled; the server keeps trying."
Received: "Everything is stopped. This stop is in force now, but it could not be saved, so it will not hold after a restart. Nothing starts on its own until the server restarts; Release cannot end it. A run you start yourself still runs."
      Tests  1 failed | 26 passed (27)
```

Two test fixtures were corrected after the red run; no assertion was weakened:

- `support/inbox.rs` gave its server a hold of its own. It now gets the store's, as `agentic serve` does.
- `serve_project.rs` wrote the queued run's origin as `catch_up`, not `catch-up`, so no stop would have cancelled it. It now approves the project's grants and asserts, just before the stop, that the run is one a stop cancels. In this form it was not run on the old source, which has none of the words it asks for.

## Plan Change Log

None.

## Review Triage Log

Quick lens, by the builder over the diff. A separate verify-only review (Stop everything, money) follows on the PR.

- Fixed while building: `queuedCancelOwed` is true only while such a run is in the queue. Otherwise the banner could keep the sentence after the cancel, because with no run there is no update that makes the app read the state again.
- Low, as the ticket allows: a stop's answer can name the queued runs although the first try, just after it, cancels them. The sentence says "until they are cancelled", so it is true then too.
- Low, older, not changed: `agentic stop` with no server still prints "nothing starts on its own until `agentic stop --release`" on its output after it said on its error output that the stop could not be persisted (`run.rs`, `stop_opened`).
- Low: if the writer's thread itself has died, no cancel is owed by anyone, so the new words are not said.

## Verification

- `cargo nextest run -p am-e2e -p am-app -p am-store -p am-engine -p am-server`: 4,422 of 4,422 passed, 6 skipped.
- `cargo clippy --all-targets -- -D warnings`: clean. `xtask check-deps` and `xtask denylist`: clean.
- Web: 730 of 730 tests passed, typecheck clean. `gen-types` changed only `StopStateDto.ts`.
- No Cargo.toml, licence, package or migration changes. The full gate runs in the commit.

## Finishes
- finished 2027-01-01T03:36:09Z, source d32c949e890b
