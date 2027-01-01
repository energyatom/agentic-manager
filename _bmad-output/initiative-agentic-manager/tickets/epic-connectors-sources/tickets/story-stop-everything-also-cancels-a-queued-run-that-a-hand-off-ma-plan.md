---
title: 'Stop everything also cancels a queued run that a hand-off made'
type: bugfix
ticket: 46
created: '2027-01-01'
status: built
baseline_revision: '3e3b4731fe4df5742435796332c820f0b40f93df'
route: full
route_source: pinned
risk: high
review: quick
review_source: auto
lenses_ran: []
review_loop_iteration: 0
followup_review_recommended: false
context: []
warnings: []
deferred: []
source_seal: b1107d7ef35493de972ee37bc81c2f52b0836e17f61bbb342a38f44ab0440f4c
---

<intent-contract>

## Intent

**Problem:** Stop everything cancels the queued runs of schedules and triggers, but a run that a hand-off made stays in the queue. It starts by itself, and can spend, after the release, or after the restart that ends a stop that could not be saved (DR-628).

**Approach:** The owner's answer of 2027-01-01 (option A): Stop everything cancels those runs too, after a saved and after an unsaved stop (AD-20), by the same command and with the same audit entry as the others. The app's count of the queued runs, and its words, include them. A person restarts that work.

## Boundaries & Constraints

**Always:** The cancel is the person's, in the stop's own transaction when the stop is saved, and in the writer's owed cancel (story 42) when it is not: tried again every 5 seconds and when the writer ends. One `run.finished` entry for each run, as for the others, with the reason `stopped` and the delivery's id. There is one hold, the store's.

**Never:** A run that a person queued is not touched. Nothing is delivered again; the delivery and its payload stay as they are. No change to caps, the ledger, `deliver`, or `am-app/src/run.rs` (story 47's).

## I/O & Edge-Case Matrix

| Scenario | Input / State | Expected Output / Behavior | Error Handling |
|----------|--------------|---------------------------|----------------|
| Saved stop | A hand-off's run waits behind a run of its workflow | Cancelled with the stop, one entry by the person; not started after the release | The stop and its cancels commit together |
| Unsaved stop | The flag and the cancel cannot be written | The app counts the run and says that it can start after a restart; cancelled within 5 s once writes work, or when the writer ends; not started after the restart | Tried again until it is done |
| No schedule at all | Only that run is queued | Counted as 1; the dialog says "Cancels 1 queued run" | None |
| A person's queued run | Queued beside it | Stays, and starts after the release | None |
| The delivery | `delivered`, names the run | Unchanged; no second run | None |

</intent-contract>

## Code Map

- `crates/am-store/src/handoff.rs` -- makes the queued run (`deliver`); gets the list of the queued ones and their cancel.
- `crates/am-store/src/stop_flag.rs` -- `set` (saved), `cancel_queued` (unsaved) and the reader's count.
- `crates/am-server/src/stop.rs` -- `queuedRuns` and `queuedCancelOwed` of `GET /api/v1/stop`.
- `crates/am-api/src/lib.rs` -- what `StopStateDto` says it counts.
- `crates/am-engine/src/scheduler.rs` -- asks for the owed cancel every 5 s; no change needed.
- `web/src/stop/StopEverything.tsx` -- `willStop`, which names queued runs only beside a schedule.

## Tasks & Acceptance

**Execution:**
- [x] `crates/am-e2e/tests/engine/schedule_loop_work.rs` -- a real hand-off's run through the server's loop: saved stop and release, unsaved stop with the 5 s retry, unsaved stop and restart
- [x] `crates/am-e2e/tests/trust/rule_11_stop_unsaved.rs` -- over HTTP: the count with no schedule, the words while the cancel is owed, and what a saved stop does
- [x] `crates/am-e2e/tests/trust/rule_11_stop_leftovers.rs` -- the pin of story 38 of epic 5, its words narrowed
- [x] `web/src/stop/StopEverything.test.tsx` -- the dialog's words
- [x] `crates/am-store/src/{handoff,stop_flag}.rs` -- the cancel and the count
- [x] `crates/am-server/src/stop.rs`, `crates/am-api/src/lib.rs`, generated type -- the count's name and documentation
- [x] `web/src/stop/StopEverything.tsx` -- queued runs named by themselves

**Acceptance Criteria:**
- Given a hand-off's run that waits behind another one, when a person stops everything and later releases it, then the run is cancelled with its audit entry and never starts, and a run that a person queued starts.
- Given the same with a stop that cannot be saved, when writes work again, then the run is cancelled, and after a restart it does not start.

## Implementation Notes

- Both phases (tests, then code) were done by this builder itself, not by two subagents as the full route says: here a subagent runs only in the background. The gate between them is the same: no `src/` edit before the red run below.
- The saved and the unsaved stop call the same function, `handoff::cancel_queued`, and the reader's count uses the same list, so what is counted is what is cancelled. The reader's count is renamed `queued_that_a_stop_cancels`.
- The entry names the delivery where a schedule's run names its trigger. The saved stop gives a schedule's run the reason `schedule_paused`; here no schedule is paused, so it is `stopped` after both kinds of stop.
- The dialog said the queued runs only in brackets after the schedules. With no schedule it would have said "Nothing is running now", so they are a part of their own now. EXPERIENCE.md fixes no words for them.
- The scheduler needed no change: its 5-second retry asks the writer, which now cancels these runs too. `run.rs` was not touched.
- Files were changed with Edit and Write only, but for `cargo fmt`, `cargo xtask gen-types` (only `StopStateDto.ts` changed), and, untracked, `npm ci --ignore-scripts --offline` (`node_modules`, from the local cache) and cargo builds; and `plan_gate.py finish` on this plan.

### Red run

2027-01-01, before any `src/` edit: `cargo nextest run -p am-e2e --no-fail-fast --test schedule_loop_work --test rule_11_stop_unsaved --test rule_11_stop_leftovers` (the step rows are shortened here)

```text
thread 'the_words_count_a_hand_offs_run_until_it_is_cancelled' panicked at crates/am-e2e/tests/trust/rule_11_stop_unsaved.rs:387:5:
{"code":"stop-not-persisted","message":"Everything is stopped (0 running workflows). This stop is in force now, but it could not be saved, so it will not hold after a restart. Until then nothing starts on its own; no schedule was paused.", ...}

thread 'a_queued_run_that_a_hand_off_made_is_counted_and_cancelled' panicked at crates/am-e2e/tests/trust/rule_11_stop_unsaved.rs:363:5:
assertion `left == right` failed
  left: (Number(0), Number(0))
 right: (Number(0), Number(1))

thread 'a_queued_hand_off_run_is_cancelled_by_a_stop_and_does_not_start_after_the_release' panicked at crates/am-e2e/tests/engine/schedule_loop_work.rs:1090:5:
the hand-off's run started after the release: [ StepRow { step_key: "take", attempt: 1, status: "succeeded", ... } ]

thread 'a_hand_off_run_queued_before_an_unsaved_stop_does_not_start_after_the_restart' panicked at crates/am-e2e/tests/engine/schedule_loop_work.rs:1141:5:
the hand-off's run started after the restart: [ StepRow { step_key: "take", attempt: 1, status: "succeeded", ... } ]

thread 'the_cancel_of_a_hand_off_run_is_owed_by_an_unsaved_stop_until_writes_work' panicked at crates/am-e2e/tests/engine/schedule_loop_work.rs:1108:5:
its cancel is not owed

     Summary [   9.905s] 30 tests run: 25 passed, 5 failed, 0 skipped
        FAIL [   3.407s] ( 1/30) am-e2e::rule_11_stop_unsaved the_words_count_a_hand_offs_run_until_it_is_cancelled
        FAIL [   3.569s] ( 3/30) am-e2e::rule_11_stop_unsaved a_queued_run_that_a_hand_off_made_is_counted_and_cancelled
        FAIL [   3.087s] (20/30) am-e2e::schedule_loop_work a_queued_hand_off_run_is_cancelled_by_a_stop_and_does_not_start_after_the_release
        FAIL [   4.487s] (23/30) am-e2e::schedule_loop_work a_hand_off_run_queued_before_an_unsaved_stop_does_not_start_after_the_restart
        FAIL [   4.053s] (25/30) am-e2e::schedule_loop_work the_cancel_of_a_hand_off_run_is_owed_by_an_unsaved_stop_until_writes_work
```

The dialog's words, `npm test -- src/stop/StopEverything.test.tsx`, before any source edit:

```text
 FAIL  src/stop/StopEverything.test.tsx > what will stop, in words > names an approved action that runs now, and the queued runs it cancels, with a schedule or without (DR-628)
Expected: "Cancels 3 queued runs and pauses 2 schedules. Nothing is deleted; you resume each schedule yourself."
Received: "Pauses 2 schedules (their 3 queued runs are cancelled). Nothing is deleted; you resume each schedule yourself."
      Tests  1 failed | 26 passed (27)
```

## Plan Change Log

None.

## Review Triage Log

### 2027-01-01 — Review pass

Quick lens, by the builder over the diff, not by a separate agent. A separate verify-only review (money, Stop everything) follows on the PR.

- verdicts: 3 findings — high 0, medium 0, low 3, false 0, maybe-false 0
- findings:
  - `[low]` `[reject]` A delivery still pending when the stop lands, or sent by a run that a person starts during the hold, queues a run that can start after the release — outside the ticket, which speaks of a queued run, and partly pinned by `stop_hold_cli.rs`; named in the PR for the owner.
  - `[low]` `[reject]` While the cancel is owed, its retry also takes a hand-off's run queued since the stop — the same person's stop still holds then.
  - `[low]` `[reject]` `agentic stop` with no server and a stop that cannot be saved reads the queue and cancels each run itself, while the writer's own cancel may come first; it could then say that a run was not cancelled which was — older, for schedules' runs too, and in `run.rs`, which is story 47's.

## Design Notes

**The tests that pin today's behaviour (story 38 of epic 5).** One: `rule_11_stop_leftovers.rs`, `a_queued_run_stays_queued_in_the_stop_and_starts_after_the_release`. Its words say "a queued run no paused schedule owns", but the run it queues has the origin `scheduled`, not `handoff`. So its assertions stay as they are; its words, and the module's, are narrowed to leave out a hand-off's run, and the new tests in `schedule_loop_work.rs` say what happens to that one. `StopEverything.test.tsx` pinned the dialog's words for queued runs; two assertions changed with them. No other test pins a hand-off's queued run through a stop.

**Hand-offs that are not yet a queued run when the stop lands.** The ticket and the owner's answer speak of a queued run. A delivery still `pending` at the stop, or one that a run sends after it (a person may start a run during the hold), is delivered and can start after the release, as today; `a_manual_run_in_the_hold_runs_only_that_run_and_leaves_the_flag_set` (`stop_hold_cli.rs`) pins the second. Named in the PR, not changed.

**While the cancel is owed** it takes every hand-off's run that is in the queue when it is tried, so also one queued since the stop.

## Verification

**Commands:**
- `cargo nextest run -p am-store -p am-engine -p am-server -p am-app -p am-e2e` -- expected: all pass
- `cargo clippy --all-targets -- -D warnings`, `cargo xtask check-deps`, `cargo xtask denylist`, `cargo xtask gen-types --check` -- expected: clean
- `npm test`, `npm run typecheck` in `web/` -- expected: pass

**Results, 2027-01-01:**
- nextest over the five crates: 4,453 of 4,453 passed, 6 skipped.
- clippy, `check-deps`, `denylist`: clean. `gen-types` was run; `gen-types --check` runs in the commit's gate.
- Web: 730 of 730 passed; typecheck clean.
- No change to Cargo.toml, licences, packages or migrations.

## Finishes

- finished 2027-01-01T11:58:42Z, source b1107d7ef354
