---
title: 'Stop everything finishes its cancels and says when it cannot'
type: bugfix
ticket: '38'
created: '2026-12-29'
status: built
baseline_revision: '900781273fec943e34f9b6fe2309933d5a29f6fb'
route: full
route_source: auto
risk: medium
review: quick
review_source: pinned
context:
  - '{project-root}/AGENTS.md'
  - '{project-root}/docs/owner-standing-rules.md'
source_seal: 11c39dfa802b6aa3ea21325b1295e893c18fefdd8cd8b98f176d17a5562b4482
---

<intent-contract>

## Intent

**Problem:** Story 5.6's review left low findings (DR-494, DR-495): the cancels a stop still owes live in memory only, a failed cancel is retried every second without end (even after a release), the Stop dialog says nothing when an answer throws, the 80% alert's "lower cap" half has no test, and `GET /api/v1/costs` lists every run.

**Approach:** The loop looks once, at its first tick that reads the flag, and a held flag means the waiting runs are owed a cancel. A cancel is tried five times for a run, logged once, and dropped; a release drops what is owed. The dialog catches an answer that throws and says it is not known whether the stop went through. The route lists the newest hundred runs and says how many there are. What a stop leaves alone (queued and interrupted runs) is pinned by tests and not changed.

## Boundaries & Constraints

**Always:** only a person's actor cancels (the writer's check is unchanged); nothing is deleted; the sums of `GET /api/v1/costs` cover every run; UI words for the throw case say that it is not known whether the stop went through.

**Never:** no new dependency; no change to what is stopped, when an alert fires or to any cap; no change to the banner's words or the Stop button's state (DR-507 waits for Sally).

</intent-contract>

## Implementation Notes

### What a stop leaves alone (the answer the ticket asks the plan for)

- **A queued run no paused schedule owns.** While the flag holds the loop starts nothing (`start_queued` is inside `if !self.held`), and the writer refuses to start a queued run that is not a person's. The stop does not cancel it. After the release the loop asks the driver to start it like any queued run. Pinned by `a_queued_run_stays_queued_in_the_stop_and_starts_after_the_release`. No change: a run queued before the stop and not owned by a paused schedule is not the stop's to cancel, and the owner's 4.4 defaults (nothing starts during the hold, the queue goes on at release) say the same.
- **A run a dead server left interrupted.** The stop does not cancel it (it waits for nobody and nothing drives it) and the release does not touch it; `agentic resume` is how it goes on, which the hold allows (4.4 default 2). Pinned by `an_interrupted_run_is_left_as_it_is_by_the_stop_and_the_release`. No change.

No change of behaviour is proposed, so nothing goes to the owner here.

### The restart (DR-494 1)

`ScheduleLoop::read_hold` notes the first time the flag is read successfully. If it is set, `waiting_owed` is set, so the waiting runs are cancelled as the stop's owner (`StopWatch.owner`) through the same path a taken stop uses. A read that fails is not "first": it is tried at the next tick. A run that begins to wait after that first look is a person's own and stays (a run started by hand during the hold is not cancelled by a later tick). One consequence to know: a manual run that waits for a person while the stop holds when the server restarts is cancelled at the restart, as the stop would have cancelled it.

### The limit (DR-494 2)

`cancel_waiting_report` (am-engine, new, pure) returns the runs it could not cancel; `cancel_waiting` keeps its signature and logging for the route. The loop counts failures per run; at `CANCEL_TRIES` (5) it logs once ("gave up") and drops the run from what it owes. A release (the loop's `held` is false) drops everything owed, so nothing is tried after it.

### The dialog (DR-495 1)

`useCommand.send` catches an answer that throws from `api.post` (a body that cannot be read) and shows "It is not known whether Stop everything went through. Look at the top of the page; if it is not stopped, press Stop all again." (release: the same for releasing). The dialog stays open; a second try works.

### The rest (DR-495 2, 3)

- `a_lowered_cap_raises_no_new_alert` lowers the cap after an alert and sees no new one; the plan below shows the mutation of `>=` to `=` failing it.
- `GET /api/v1/costs` carries `runsTotal` and at most `RUNS_LIMIT` (100) newest runs; the sums are over every row. Costs says "The newest N of T runs." when T is more than N.

### Not done: DR-507 (the banner beside a held project)

The banner's words and the button's state are Sally's to give first (ticket, register DR-507). `EXPERIENCE.md` carries neither on `origin/main`; nothing is built for them. Not changing the button on a guess also keeps Stop's meaning (a second stop reaches runs started since) untouched.

### Red run

Before any change under `crates/*/src`. `cargo test -p am-e2e --test rule_11_costs_route --test rule_11_stop_leftovers --test rule_11_budget_alert_notice` (the last passes by design: it pins what already holds, see below):

```
---- the_runs_list_has_a_limit_and_the_sums_cover_every_run stdout ----
thread 'the_runs_list_has_a_limit_and_the_sums_cover_every_run' panicked at crates/am-e2e/tests/trust/rule_11_costs_route.rs:354:5:
assertion `left == right` failed: the newest hundred
  left: 105
 right: 100

test a_cancel_that_fails_is_tried_a_limited_number_of_times ... FAILED
test a_restart_with_the_stop_held_cancels_a_run_that_waits ... FAILED
test a_cancel_that_fails_is_not_tried_after_a_release ... FAILED
test a_restart_without_the_stop_cancels_nothing ... ok
test a_queued_run_stays_queued_in_the_stop_and_starts_after_the_release ... ok
test an_interrupted_run_is_left_as_it_is_by_the_stop_and_the_release ... ok

---- a_cancel_that_fails_is_tried_a_limited_number_of_times stdout ----
thread 'a_cancel_that_fails_is_tried_a_limited_number_of_times' panicked at crates/am-e2e/tests/trust/rule_11_stop_leftovers.rs:171:5:
it was tried
---- a_restart_with_the_stop_held_cancels_a_run_that_waits stdout ----
thread 'a_restart_with_the_stop_held_cancels_a_run_that_waits' panicked at crates/am-e2e/tests/trust/rule_11_stop_leftovers.rs:132:5:
assertion `left == right` failed
  left: "running"
 right: "cancelled"
---- a_cancel_that_fails_is_not_tried_after_a_release stdout ----
thread 'a_cancel_that_fails_is_not_tried_after_a_release' panicked at crates/am-e2e/tests/trust/rule_11_stop_leftovers.rs:199:5:
tried while the stop held
```

Web, `npx vitest run src/stop src/costs` (the two tests were written after the Rust red run was logged and before any non-test change; the hook allows no `web/src` edit, tests included, before a plan holds a red run):

```
 FAIL  src/costs/Costs.test.tsx > the Costs view > says when the runs listed are not every run (DR-495), and says nothing when they are
TestingLibraryElementError: Unable to find an element with the text: The newest 1 of 1,250 runs.
 FAIL  src/stop/StopEverything.test.tsx > Stop everything > an answer that throws says it is not known whether the stop went through, stays open, and a second try works (DR-495)
TestingLibraryElementError: Unable to find role="alert"
Unhandled Rejection: Error: the answer was cut off
 Test Files  2 failed | 2 passed (4)
      Tests  2 failed | 50 passed (52)
```

`rule_11_budget_alert_notice`: `a_lowered_cap_raises_no_new_alert ... ok` and the other six ok. It is the test the ticket says may pass at once; the mutation check below shows `>=` to `=` fails it. The queued and interrupted tests pass at once too: they pin what is, with no change.

### Mutation check (the lowered cap)

With `cap_micro >= ?6` changed to `cap_micro = ?6` in `crates/am-store/src/budget.rs` (reverted at once; the file is not in the diff), `a_lowered_cap_raises_no_new_alert` fails:

```
thread 'a_lowered_cap_raises_no_new_alert' panicked at crates/am-e2e/tests/trust/rule_11_budget_alert_notice.rs:200:5:
assertion `left == right` failed: 90% of the lower cap
  left: 2
 right: 1
```

### After the change

`rule_11_stop_leftovers` (6), `rule_11_costs_route` (7), `rule_11_budget_alert_notice` (7), `rule_11_stop_waiting`, `rule_11_stop_flag`: all pass. `cargo test -p am-engine -p am-server -p am-api`: pass. `cargo clippy ... -D warnings`: clean. `npx vitest run src/stop src/costs` (52) and `npm run typecheck`: pass. `cargo xtask gen-types` rewrote `web/src/api/generated/CostsDto.ts` only.

## Plan Change Log

## Review Triage Log

## Verification

**Commands:**
- `cargo test -p am-e2e --test rule_11_stop_leftovers --test rule_11_budget_alert_notice --test rule_11_costs_route`, `cargo test -p am-engine`, `cargo test -p am-server`
- `npm run typecheck`, `npm test` in `web/`

## Finishes

- finished 2026-12-29T08:16:58Z, source 11c39dfa802b
