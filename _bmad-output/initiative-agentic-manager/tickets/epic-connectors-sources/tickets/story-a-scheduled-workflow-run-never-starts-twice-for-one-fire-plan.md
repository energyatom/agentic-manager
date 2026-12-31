---
title: 'A scheduled workflow run never starts twice for one fire'
type: bugfix
ticket: 36
created: '2027-01-01'
status: built
baseline_revision: 'c19ccd7'
route: oneshot
route_source: auto
risk: high
review: quick
review_source: pinned
lenses_ran: []
review_loop_iteration: 0
context: []
source_seal: 3ab4145ac8ee6f205c48f24200f1c2a14575f6aeea854c8c1458ff01a454aaca
---

<intent-contract>

## Intent

**Problem:** The scheduler starts a workflow's run in one write and records its fire in a second one. If the app is killed between the two and that run has ended before the scheduler looks again, the same fire starts a second run and the person can pay twice, within the caps (DR-595, from DR-593 (1)).

**Approach:** As story 29 did for a Source's load: the write that starts the run also records its fire. One fire starts at most one run, however the app ends.

**Limits:** No cap, reservation or ledger rule changes. Runs that a person or an event starts are treated as today.

</intent-contract>

## Implementation Notes

**One write.** A new writer command, `StartForFire`, wraps the run's create (as `ClaimRunStartKey` wraps a person's start with its key) and records the fire in the same transaction: both are written, or neither. It is the scheduler's alone, and refuses with nothing written unless the schedule belongs to that workflow, is `active`, is not past this fire, and the fire was not recorded before. The checks are the ones of a Source's load; both use the same function now.

**Catch-up `all`.** The first run, its fire and the runs queued behind it are one write too. Otherwise a kill after the first would lose the others or start the first again.

**The path.** The loop hands the fire to the run driver, as it already did; `ServeDriver` passes it to `run_plan_as`, which wraps the create. The loop records nothing after a start any more.

### Behaviour that follows

1. **A schedule paused, or paused and resumed, while its run is planned starts nothing for the old fire.** Before, the run started all the same and the fire was recorded over the pause. The fire is skipped as `not_active`, as a Source's is (story 29, decision 2).
2. **A fire that comes round again because the clock was set back starts nothing.** It was recorded before. It is skipped as `not_started`, as a Source's is.
3. **Catch-up `all` and a pause during the first run.** The runs behind the first are queued when it starts, no longer a moment later. A pause or a stop cancels them, as it already did for queued ones; nothing is spent. A stop that could not be saved still keeps them from being queued (story 39): the same hold of the store is asked.
4. **A drive that breaks after its run was written is answered as started**, not as an error: the fire is recorded, so a "skipped" entry for it would be wrong.

`RecordCatchUp` is not sent by the app any more. The command stays, because tests of the stop and the pause use it; removing it is not part of this ticket.

### Red run

On the unchanged source, before any `src/` edit. `cargo nextest run -p am-e2e --test schedule_fire --no-fail-fast`:

```
FAIL [   1.198s] ( 7/13) am-e2e::schedule_fire a_schedule_paused_while_its_run_is_planned_starts_nothing
panicked at crates/am-e2e/tests/engine/schedule_fire.rs:737:9:
2026-12-15T08:00:00Z
FAIL [   1.289s] ( 8/13) am-e2e::schedule_fire a_fire_whose_run_began_before_a_kill_starts_no_second_run
panicked at crates/am-e2e/tests/engine/schedule_fire.rs:659:13:
assertion `left == right` failed: scheduled, succeeded: a second run
  left: [RunRow { id: "01a2ce08-248a-755b-aeac-ec333933f553", workflow: "hello", status: "succeeded", ... }, RunRow { id: "01a2ce08-2415-72d2-a7ff-93cafec121a9", workflow: "hello", status: "succeeded", ... }]
 right: [RunRow { id: "01a2ce08-2415-72d2-a7ff-93cafec121a9", workflow: "hello", status: "succeeded", ... }]
FAIL [   1.436s] (11/13) am-e2e::schedule_fire a_kill_during_catch_up_all_runs_each_missed_fire_once
panicked at crates/am-e2e/tests/engine/schedule_fire.rs:686:5:
assertion `left == right` failed: one run per missed fire: [...]
  left: 3
 right: 2
PASS [   1.814s] (13/13) am-e2e::schedule_fire a_fire_whose_run_never_began_before_a_kill_follows_the_catch_up_rule
Summary [   1.815s] 13 tests run: 10 passed, 3 failed, 0 skipped
```

The test that passes is the catch-up rule, which must stay as it is.

The writer's own tests, `cargo nextest run -p am-store --test start_for_fire --no-fail-fast`, do not compile yet:

```
error[E0432]: unresolved import `am_domain::DroppedFires`
error[E0560]: struct `Fire` has no field named `later`
error[E0599]: no variant named `StartForFire` found for enum `WriteCommand`
error: could not compile `am-store` (test "start_for_fire") due to 6 previous errors
```

## Plan Change Log

- A test added after the code: the unsaved stop (story 39) on the new command, because its first test uses `RecordCatchUp`, which the app does not send any more. It passed at once.
- `rule_11_no_engine_raise_or_resume` refused the first version of the new read of a schedule: it bound `ACTIVE` as a query parameter, which that check takes for a write that resumes one. The read now takes the state and compares it, as the one for a Source does. The check is unchanged; its list of known commands gained `StartForFire`.
- The tests' own run driver (`support/schedule.rs`) starts runs with `run_plan_as` and the fire, as the app does.
- After the first push, tests only: the Linux coverage job failed once in `a_fire_whose_run_began_before_a_kill_starts_no_second_run`, because the test could stop the run before its model call, so the ledger was empty. It now waits until the call is journaled as sent. No source change.

## Review Triage Log

No review ran in this build. A separate verify-only reviewer follows (money).

## Verification

- `am-domain`, `am-store`, `am-engine`, `am-app`, `am-e2e` and `xtask`: 4,719 tests, 4,718 passed; the one that failed is the `rule_11` check above. After the fix, the schedule, stop, trigger and hold tests: 321 of 321 passed.
- clippy with `-D warnings` over the workspace without `am-desktop`: clean, before that last fix. The commit's gate runs it again.

## Finishes

- finished 2026-12-31T21:51:24Z, source 3ab4145ac8ee
