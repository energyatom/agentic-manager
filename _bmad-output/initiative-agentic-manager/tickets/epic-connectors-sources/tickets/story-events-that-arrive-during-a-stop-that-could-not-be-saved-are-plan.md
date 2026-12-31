---
title: 'Events that arrive during a stop that could not be saved are dropped'
type: bugfix
ticket: 39
created: '2026-12-31'
status: built
baseline_revision: '3946629ed7f1c42484fd4bd062a3959b0a5f6b30'
route: oneshot
route_source: pinned
risk: high
review: quick
review_source: pinned
lenses_ran: [quick]
review_loop_iteration: 0
followup_review_recommended: false
context: []
warnings: []
deferred: []
source_seal: f61ae1da74b1070fdee01f1a45b55f1058efc8c9ca074cc82340866bf99bee81
---

<intent-contract>

## Intent

**Problem:** Under a saved Stop everything, an event that would start a workflow is dropped, with an audit entry and a notice (AD-20). While a stop that could not be saved holds, the event is queued, because `fire` in `crates/am-store/src/chains.rs` reads only the saved flag. Its run starts after the restart and can spend (DR-611).

**Approach (owner, 2026-12-31):** Such an event is dropped as under a saved stop, with the same audit entry and the same notice. The hold is the one of story 12.32. A saved stop works as before. A run that was queued before the stop is treated as under a saved stop. Runs that a person starts are treated as today. Nothing is started later in place of a dropped event.

</intent-contract>

## Implementation Notes

**How the store learns of the hold.** No second mechanism: `UnsavedStop` moves from am-engine to am-store (am-engine still exports it), and each opened store has one. `agentic serve` uses its store's hold where it made its own before, so the scheduler, the run driver, the Sources, the drop folders, the app and the writer all ask the same one. Only one process can have a project's writer (AD-7), so no other process can commit an event past it. It goes when the store closes, which is the restart.

**No gap.** The writer thread itself sets the hold when a person's Stop everything fails to commit, before it takes its next command. An event that commits before that is one from before the stop; one that commits after is dropped. The callers still set it too, as before.

**What was queued before the stop.** A saved stop cancels the queued runs of every active trigger (`schedule::drop_queued`). After an unsaved one the writer does the same in a transaction of its own, by the same choice of runs. A person's queued run and a hand-off's stay, as under a saved stop. The stop is answered first, so that this never delays the end of what is running; if the cancel cannot be written either, it is tried again after each later command.

**What the owner sees.** The notice has the title of a saved stop's, so there is still one per workflow and reason. Its text adds that the stop is in force now, but could not be saved and will not hold after a restart. The audit entry is `trigger.event_dropped` with the reason `stopped`; a cancelled run's `run.finished` has the reason `stopped`, because no schedule was paused.

**Chains (AD-44).** The drop comes before the depth and cycle checks, as under a saved stop, and writes no chain row. Those checks are unchanged. Events are decided only in the transaction that commits them and are kept nowhere, so nothing can replay one.

### Red run

On the unchanged source, before any `src/` edit. `cargo nextest run -p am-e2e --test trigger_chain_refusals --test rule_11_stop_unsaved --no-fail-fast`:

```
PASS [   0.747s] ( 1/11) am-e2e::rule_11_stop_unsaved a_saved_stop_and_its_release_work_as_before
FAIL [   0.822s] ( 2/11) am-e2e::rule_11_stop_unsaved an_event_after_a_stop_that_could_not_be_saved_queues_nothing
panicked at crates/am-e2e/tests/trust/rule_11_stop_unsaved.rs:193:5:
the event queued a run: [RunRow { id: "01a2cd29-822b-77ae-a94e-68563714acee", workflow: "wf-next", status: "queued", ... }]
FAIL [   0.971s] ( 5/11) am-e2e::trigger_chain_refusals an_event_during_a_stop_that_was_not_saved_is_dropped_and_never_starts_a_run
panicked at crates/am-e2e/tests/engine/trigger_chain_refusals.rs:468:5:
nothing starts or queues: [RunRow { id: "01a2cd29-829d-735d-a58f-4dfa7f59dc29", workflow: "wf-b", status: "queued", ... }]
FAIL [   0.974s] ( 6/11) am-e2e::trigger_chain_refusals a_run_an_event_queued_before_a_stop_that_was_not_saved_is_cancelled
panicked at crates/am-e2e/tests/engine/trigger_chain_refusals.rs:539:5:
assertion `left == right` failed
  left: "queued"
 right: "cancelled"
PASS [   1.141s] (11/11) am-e2e::trigger_chain_refusals while_stop_holds_an_event_is_dropped_and_only_a_persons_resume_lets_a_new_event_start_a_run
Summary [   1.141s] 11 tests run: 8 passed, 3 failed, 0 skipped
```

The eight that pass include the saved stop's drop and the depth, cycle and merge rules.

## Plan Change Log

None.

## Review Triage Log

Quick lens, by the builder over the diff. A separate verify-only review (money) follows on the PR.

- Low, left: if nothing at all can be written from the stop until the restart, a run that was queued before the stop stays queued and starts after it. No event can queue one in that time, because that is a write too.
- Low, left: an open notice from an earlier saved stop has the same title, so an event dropped under an unsaved stop raises no second one; each is in the audit log.
- Found, not changed: a catch-up of several missed fires that is being recorded just as an unsaved stop lands still queues its later runs (`goes_on` in `crates/am-store/src/schedule.rs` asks the saved flag alone). They start after the restart. It is not an event, so it is outside this ticket.

## Verification

- `cargo nextest run -p am-store -p am-engine -p am-server -p am-app -p am-e2e`: 4,389 of 4,390 passed. The one that failed, `connectors_watch the_scheduler_and_the_watch_let_go_together` (12.30), imitated a restart with a second loop on the store that was still open. The hold is the store's now, so the test closes the project and opens it again, as a restart does; its assertions are unchanged.
- `cargo clippy` on am-store, am-engine, am-app and am-e2e, all targets, `-D warnings`: clean. `xtask check-deps`: clean.
- No Cargo.toml, licence, API type or migration changes. The full gate runs in the commit.

## Finishes
- finished 2026-12-31T17:46:09Z, source f61ae1da74b1
