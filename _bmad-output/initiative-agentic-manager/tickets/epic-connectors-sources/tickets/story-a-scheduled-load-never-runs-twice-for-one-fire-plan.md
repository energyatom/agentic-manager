---
title: 'A scheduled load never runs twice for one fire'
type: bugfix
ticket: 29
created: '2026-12-31'
status: built
baseline_revision: '46ff8679345b7f74a5a4995f5980ba1bf7f88e66'
route: oneshot
route_source: auto
risk: high
review: quick
review_source: pinned
lenses_ran: [quick]
review_loop_iteration: 0
context: []
source_seal: b7a1cd32496e2cf88b999d117716fcbb7b9c65bd0ba9cd201323d09664c71add
---

<frozen-after-approval reason="human-owned intent — do not modify unless human renegotiates">

## Intent

**Problem:** The scheduler starts a Source's load in one write and records its fire in a second one (`fire` and `catch_up` in `crates/am-engine/src/scheduler.rs`). When the app ends between the two, the fire is still due after the restart and the same load starts again (DR-578, from DR-566 (1)). With a paid Source the person can pay twice.

**Approach:** One write. The transaction that starts a scheduled load also records its fire, moves the schedule on to the next fire and, for missed fires, raises their notice. The writer also refuses a load for a fire that is not due any more or was recorded before. So one fire starts at most one load, however the app ends. A fire whose load never began writes nothing and follows the catch-up rule. No cap, reservation or ledger rule changes.

</frozen-after-approval>

## Implementation Notes

Oneshot: about 100 lines of code in the store, the engine, the port's `Fire` and the app's schedule driver.

### Why one write, and not only a refusal

A refusal alone needs the restarted scheduler to find the earlier load, tell "started already" from "could not start", and then record the fire after the fact. It would also raise a wrong notice for missed fires. With one write there is no state in between. The refusal is kept as well, as the writer's own check.

### Red run

On the unchanged source, before any `src/` edit. `cargo nextest run -p am-e2e --test connectors_schedule --no-fail-fast`:

```
FAIL [   1.880s] ( 5/19) am-e2e::connectors_schedule a_paid_load_cut_off_by_a_kill_is_not_started_again
thread 'a_paid_load_cut_off_by_a_kill_is_not_started_again' (68670830) panicked at crates/am-e2e/tests/trust/connectors_schedule.rs:930:9:
assertion `left == right` failed: 2026-12-15T09:00:00Z
  left: [("scheduled", "failed"), ("catch-up", "succeeded")]
 right: [("scheduled", "failed")]
FAIL [   2.968s] (15/19) am-e2e::connectors_schedule one_fire_starts_at_most_one_load_of_any_source
thread 'one_fire_starts_at_most_one_load_of_any_source' (68670934) panicked at crates/am-e2e/tests/trust/connectors_schedule.rs:1032:5:
assertion `left == right` failed: [("scheduled", "failed"), ("scheduled", "succeeded")]
  left: 2
 right: 1
FAIL [   1.879s] ( 4/19) am-e2e::connectors_schedule fires_after_a_kill_keep_to_the_daily_limit
thread 'fires_after_a_kill_keep_to_the_daily_limit' (68670820) panicked at crates/am-e2e/tests/trust/connectors_schedule.rs:1062:5:
["daily_limit"]
FAIL [   0.714s] ( 8/19) am-e2e::connectors_schedule the_writer_starts_no_second_load_for_a_fire
thread 'the_writer_starts_no_second_load_for_a_fire' (68670952) panicked at crates/am-e2e/tests/trust/connectors_schedule.rs:1108:13:
called `Result::unwrap_err()` on an `Ok` value: "01a2c980-cd0f-75eb-899c-01265f26c4dc"
Summary [  13.148s] 19 tests run: 15 passed, 4 failed, 0 skipped
```

`a_fire_whose_load_never_began_is_not_lost` passed before the fix: it shows what must not change.

### Red run after the review

The review's first two findings, before their fix. `cargo nextest run -p am-e2e --test connectors_schedule a_resume_while`:

```
FAIL [   0.620s] (1/1) am-e2e::connectors_schedule a_resume_while_a_load_gets_ready_keeps_its_own_next_fire
thread 'a_resume_while_a_load_gets_ready_keeps_its_own_next_fire' (68681853) panicked at crates/am-e2e/tests/trust/connectors_schedule.rs:1192:9:
assertion `left == right` failed: 2026-12-15T08:00:01Z
  left: ["not_started"]
 right: ["not_active"]
Summary [   0.621s] 1 test run: 0 passed, 1 failed, 20 skipped
```

### What was built

- `Fire` (the port's) carries the schedule's next fire and, for a catch-up, all the missed fires. `LoadStart::Schedule` and `LoadCommand::BeginScheduled` hold that `Fire`; whether it is a catch-up is read from it, not said twice. `MissedFires` moved from `am-store` to `am-domain`, which `am-store` re-exports.
- `take_fire` in `crates/am-store/src/schedule.rs` runs inside `BeginScheduled`'s transaction. It refuses unless the schedule is active, the fire is due and it was never recorded. It then writes the `fires` row, the next fire, `trigger.fired` and the notice of the missed fires, through the same code as before.
- The loop no longer records a Source's fire. It still records a workflow's.
- A refused start records nothing, and the loop skips the fire with its reason, as before.

The tests changed with the new API after the red run: how a `Fire` and a `LoadStart` are built, and nothing they expect. `the_writer_starts_no_second_load_for_a_fire` gained two refusals, and `a_refused_load_records_no_fire` is new. The first commit was refused by clippy for one assertion in the tests; its wording changed, not what it checks, just before the plan was reopened for it.

### Decided here

1. **At most once, not exactly once.** A load that was cut off is not started again for its fire. Its run is `failed` and its report says "interrupted"; the Source loads again at its next fire or when a person starts it. The ticket asks for this.
2. **A schedule paused and resumed while a load gets ready starts nothing for the old fire.** The resume gives it a new next fire, so the old one is not due any more. Before, the load started. The fire is skipped as `not_active`, as one paused meanwhile is, and the next fire that the resume set stays: a skip used to write the tick's older one over it, which could start a load for a time inside the pause (`next_after_skip`). That last part holds for a workflow's skipped fire too.

### A workflow's scheduled run

It has the same two writes, so the same gap, but a narrower one. Its start is refused while the workflow has any unfinished run (`no_unfinished_run`), and a run cut off by a kill stays unfinished. So after the restart the fire is skipped as `unfinished_run` and no second run starts. A second run for the same fire starts only when the first one ended before the scheduler looks again: a person runs `agentic resume` to its end, or stops it, before `agentic serve` starts; or the run ended in the moment before the kill. By reading only. Reported to the manager, not built here, as the ticket says.

## Review Triage Log

Quick review, 2026-12-31, one reviewer, by inspection. It found no path on which one fire starts two loads. A hook refused its command to find the ticket, so it compared the change with this plan's Intent and not with the ticket's `verify`.

- medium, patched: a schedule paused and resumed while a load gets ready was skipped as `not_started`, with a notice that the load could not be started. It is `not_active` now, with no such notice.
- medium, patched: that skip wrote the tick's next fire over the one that the resume set, so a load could start for a time inside the pause. The resume's stays now.
- low, patched: the comments said that the writer checks that a fire's time has come. It checks that the schedule is not past it; the loop's clock decides when a fire is due. The comments say so now.
- low, not changed: when the clock was set back and a recorded fire comes round again, it is skipped as `not_started`, and the notice sends the person to the log, which gives the real reason. Rare, and the money rule holds.

## Verification

**Commands** (each with its own `export CARGO_TARGET_DIR=~/cargo-target/s1229`):
- `cargo nextest run -p am-e2e --test connectors_schedule` -- expected: passes
- `cargo nextest run -p am-e2e --test connectors_schedule_import --test connectors_watch --test connectors_caps_spend --test schedule_fire --test schedule_catch_up --test schedule_loop_work` -- expected: passes
- `just check`, by the commit -- expected: passes

## Finishes

- finished 2026-12-31T00:42:37Z, source b7a1cd32496e
- finished 2026-12-31T00:44:53Z, source b7a1cd32496e
