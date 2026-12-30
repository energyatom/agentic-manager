---
title: 'A Stop everything that could not be saved also holds the drop folder'
type: bugfix
ticket: 30
created: '2026-12-31'
status: built
baseline_revision: '097053e1b33047961770fc147e31d62c87885675'
route: oneshot
route_source: auto
risk: high
review: quick
review_source: pinned
lenses_ran: [quick]
review_loop_iteration: 0
context: []
source_seal: c7358cf1a4a0814a679ef818b467fc846888b8d3fa10653867918e64939032a3
---

<frozen-after-approval reason="human-owned intent — do not modify unless human renegotiates">

## Intent

**Problem:** When `agentic serve` takes a Stop everything and cannot write its flag to the store, the scheduler still holds, in memory, until the server restarts (`take_stop` in `crates/am-engine/src/scheduler.rs`). The drop folder's watch asks only the store for the stop, so files that wait there start a load at once (DR-579, from DR-566 (4)).

**Approach:** The watch reads the scheduler's own in-memory hold beside the store's flag, one shared value and never a copy, so that both hold and both let go together. A load a person starts is treated as today, and a stop that was saved works as before. This plan lists everything else that `agentic serve` starts by itself and shows that each one sees the unsaved stop. The person is still told that the stop was not saved.

</frozen-after-approval>

## Implementation Notes

Oneshot: about 40 lines of code in three files (`scheduler.rs`, `drop_watch.rs`, `serve.rs`).

### What `agentic serve` starts by itself

Every caller in `crates/*/src` that starts a run or a load, and every task the server spawns, was looked at (2026-12-31, at the baseline).

| Started by | What | How it sees an unsaved stop |
|---|---|---|
| the scheduler loop | due and missed fires of workflows and Sources | `held`, set by `take_stop` and kept by `read_hold`; the fire is skipped as `stopped` |
| the scheduler loop | a Source's start that is still in its checks when the stop lands | `start` ends it (`load && unpersisted`); a workflow's start is refused by the driver's stop count |
| the scheduler loop | queued runs (hand-offs, event triggers, catch-ups), overdue reviews, due fan-in joins, pending hand-offs | the whole block runs only when not `held`. A run that ends only queues what follows it; nothing but this loop starts a queued run in the server |
| the drop folders' watch | loads of waiting files | **it did not; this story** |
| loads and runs that are under way | their next file, page or step | `cancel_all`: `stop_loads` for the loads, the drives' tokens for the runs |

The rest starts no run and no load. The run watcher (`watch_runs`), the sandbox self-test, the pairing-code reader and the Ctrl-C reader only look or print. `cancel_late_waiting` only cancels. `end_interrupted_loads` only ends what the last process left. The loop's config sync also runs in the hold, and writes only schedule rows and notices. A person starts everything else (a run, a load, a test, an Inbox answer).

What shows it: the tests cover a due fire of a workflow, a Source's start in its checks (story 12.26), a queued run, a pending hand-off and the drop folders. Missed fires, event triggers' queued runs, overdue reviews and due joins were checked by reading only: the first asks `held` in `catch_up`, the others sit in the same `if !self.held` block as the tested ones.

### Red run

Both runs were on the unchanged source, before any `src/` edit.

1. The real server (`crates/am-app/tests/serve_project.rs`), which needs no new API. `cargo nextest run -p am-app --test serve_project a_stop_that_could_not_be_saved`:

```
FAIL [   8.579s] (1/1) am-app::serve_project a_stop_that_could_not_be_saved_holds_the_drop_folders_until_a_restart
thread 'a_stop_that_could_not_be_saved_holds_the_drop_folders_until_a_restart' (67394494) panicked at crates/am-app/tests/serve_project.rs:1016:5:
assertion `left == right` failed: a load started by itself after the stop
  left: 2
 right: 1
Summary [   8.583s] 1 test run: 0 passed, 1 failed, 19 skipped
```

2. In process, on the API this story adds. `cargo nextest run -p am-e2e --test connectors_watch --test schedule_loop_work --no-fail-fast`:

```
error[E0432]: unresolved import `am_engine::scheduler::UnsavedStop`
  --> crates/am-e2e/tests/trust/connectors_watch.rs:42:64
error[E0560]: struct `WatchParts` has no field named `unsaved_stop`
  --> crates/am-e2e/tests/trust/connectors_watch.rs:93:9
error[E0599]: no method named `unsaved_stop` found for reference `&ScheduleLoop` in the current scope
   --> crates/am-e2e/tests/trust/connectors_watch.rs:435:15
error[E0599]: no method named `unsaved_stop` found for struct `ScheduleLoop` in the current scope
   --> crates/am-e2e/tests/engine/schedule_loop_work.rs:658:15
error: could not compile `am-e2e` (test "connectors_watch") due to 4 previous errors
```

3. With the new type in `scheduler.rs` and `drop_watch.rs`, and before the watch asked it, the three tests of the unsaved stop failed on what they check:

```
FAIL [   2.734s] (13/25) am-e2e::connectors_watch a_stop_that_could_not_be_saved_holds_the_watch_too
assertion `left == right` failed: the waiting files were loaded
FAIL [   2.784s] (14/25) am-e2e::connectors_watch the_scheduler_and_the_watch_let_go_together
assertion `left == right` failed: the watch let go alone
FAIL [   6.023s] (1/1) am-e2e::connectors_watch a_load_ended_by_a_stop_that_could_not_be_saved_is_not_started_again
assertion `left == right` failed: the rest started a load at once
```

The last one first passed here with 300 files, because one look at them took longer than the test waited. With 80 files and a longer wait it fails without the fix.

`a_saved_stop_holds_the_watch_until_its_release` and `a_stop_that_cannot_be_written_holds_all_the_loop_starts` passed before the fix. They show what must not change. The second was seen to fail on a trial change that let the loop's queued work run in the hold; the trial is not committed.

### What was built

- `UnsavedStop` in `scheduler.rs`: the loop's own `unpersisted` flag, now shared. Only the loop can set it and nothing clears it, so it lasts as long as the loop, as before. The watch holds the same value, so neither can let go alone.
- The watch asks it after it takes its `StopMark`. The loop sets it before it tells the loads to stop. So a stop that lands during a look is seen either by the hold or by the mark.
- A person's load does not ask it.
- What the person is told is unchanged: `agentic stop` exits 1 and says that the flag is not written and that the server holds until it restarts. The server test checks this on macOS. Those words are now also true of the drop folders.

### Found, not changed

1. **Stop all in the app (`POST /api/v1/stop`) whose flag cannot be written holds nothing.** It does not go through `take_stop`: it ends the runs and loads under way and answers `stop-not-persisted`, but neither the scheduler nor the watch holds after it (`crates/am-server/src/stop.rs:59-91`). The ticket is about the stop the scheduler holds, so this is outside it. Its answer says that the stop "does not hold across a restart", which reads as if it held until one. Making it hold needs a decision: the hold would last until a restart, and the app's release could not end it. For the owner.
2. **After an unsaved stop, a later stop that is saved and then released leaves the scheduler held until a restart, and now the drop folders with it**, as the ticket asks (they let go together). The release answers "released", and `agentic status` and the app read only the store, so neither shows the hold. The log line after the unsaved stop also still names `agentic stop --release`. The scheduler did all this before the story. Part of the same owner question.
3. **An approved external call under way is cancelled by the app's Stop all only.** `agentic stop` against a running server goes through `ScheduleDriver::cancel_all`, which does not reach it, saved or not. By reading only; v1 has no send tools.
4. **A file in a drop folder that other users can read (mode 644, what a copy usually has) keeps `agentic serve` from starting again** (`owner_only_at_start` in `crates/am-app/src/serving.rs`). Met while writing the server test; it says how to fix it. No row in the register was found.

## Review Triage Log

Quick review, 2026-12-31, one reviewer. It found no other automatic start that misses the unsaved stop, and no broken rule.

- medium, patched: the queued run in `a_stop_that_cannot_be_written_holds_all_the_loop_starts` belonged to a workflow with an unfinished run, so it would have stayed queued with no hold. It now belongs to an idle workflow.
- low, patched: the plan said that the tests prove the whole table, and its list of what else the server spawns was not complete. Both are corrected above.
- medium, for the owner: the app's Stop all that cannot be saved holds nothing, and its words suggest otherwise (Found 1).
- medium, for the owner: nothing shows the hold after a later release (Found 2). Not new for the scheduler; the ticket asks for the same of the watch.
- low, not changed: the two log lines after an unsaved stop contradict each other. They are older than this story (Found 2).
- low, not changed: `agentic stop` does not cancel an approved external call (Found 3). Older than this story.

## Verification

**Commands** (each with its own `export CARGO_TARGET_DIR=~/cargo-target/s1230`):
- `cargo nextest run -p am-app --test serve_project a_stop_that_could_not_be_saved` -- expected: passes
- `cargo nextest run -p am-e2e --test connectors_watch --test connectors_schedule` -- expected: passes
- `cargo nextest run -p am-e2e -E 'test(stop)'` -- expected: passes
- `just check`, by the commit -- expected: passes

## Finishes

- finished 2026-12-30T22:33:36Z, source c7358cf1a4a0
