---
title: 'Catch-up after sleep'
type: feature
ticket: '5'
created: '2026-12-13'
status: built
baseline_revision: '83c8d8f'
route: full
route_source: auto
risk: medium
review: quick
review_source: pinned
context:
  - '{project-root}/AGENTS.md'
  - '{project-root}/docs/owner-standing-rules.md'
source_seal: 407972c4bfef093dbac1298d38101f1889f9e42cf10ebba77f9f3e8cc968203d
---

<intent-contract>

## Intent

**Problem:** The loop of story 4.1 already decides `once` / `skip` / `all` from the persisted next fire, but a catch-up run records origin `scheduled`, `all` starts one run and skips the rest as duplicates (the workflow has an unfinished run), the skip log does not name the missed fires, and DST behaviour is not tested.

**Approach:** A fire that is not on time is a catch-up. `RunStartRequest::CatchUp` makes the driver start it with origin `catch-up` (writer: refused, like a scheduled create, while the workflow has any unfinished run). Then one writer command, `RecordCatchUp`, records that fire and, for `all`, queues one `catch-up` run per further missed fire behind it, in order, in the same transaction (nothing queued when the schedule is no longer active or Stop holds). `fires.run_id` (migration 0038) names each catch-up run's schedule; pausing or removing a schedule (owner, stop, budget, invalid-config) cancels its still queued catch-up runs. No new dependency.

## Boundaries & Constraints

**Always:** catch-up comes from the persisted `next_fire`; a paused trigger never catches up (resume computes the next fire from now); an unfinished run of the workflow skips every missed fire (AD-19, DR-239); a catch-up run takes the scheduled caps.

**Conservative choices (owner questions in the PR body):** `all` runs at most the newest `MAX_CATCH_UP_RUNS` (10) missed fires, the older ones skipped and logged (`catch_up_limit`); a paused schedule's queued catch-up runs are cancelled; `once` and `all` do not queue behind an unfinished run.

**Never:** no AD, ticket, PRD or UX edit; no new dependency or version change; no resume of any run; no catch-up of a stopped or budget-paused time.

## I/O & Edge-Case Matrix

| Scenario | Expected |
|---|---|
| `once`, 26 h jump across one fire | one run, origin `catch-up`, `System(scheduler)` |
| `once`, three fires missed | one run for the latest; the log names the missed range and count |
| `skip` | no run; audit `catch_up_skip`; the log line names the missed fire |
| `all`, daily missed twice | two runs in order: one running, one queued, then both done |
| `all`, workflow has an unfinished run | nothing; each missed fire skipped |
| `all`, 26 missed | newest 10; 16 skipped `catch_up_limit` |
| paused stop or budget | nothing, at wake and after release/resume |
| pause while catch-ups queued | the queued ones cancelled |
| restart | same catch-up, once |
| DST (New York), Kolkata | croner's documented semantics |

## Code Map

- `crates/am-engine/src/scheduler.rs` (missed fires, limit, catch-up start, logs)
- `crates/am-domain/src/run_driver.rs`, `crates/am-app/src/serve_driver.rs`, `crates/am-engine/src/run.rs` (origin)
- `crates/am-store/migrations/0038_catch_up_runs.sql`, `src/schedule.rs`, `src/lib.rs`, `src/budget.rs`, `src/stop_flag.rs`
- Tests: `crates/am-e2e/tests/engine/schedule_catch_up.rs`, `schedule_fire.rs`

</intent-contract>

## Implementation Notes

### Tests written first (2026-12-13)

- `tests/engine/schedule_catch_up.rs` (13 tests, the matrix above).
- `tests/engine/schedule_fire.rs`: `the_serve_driver_records_a_missed_fire_as_a_catch_up_run`.
- `tests/engine/support/schedule.rs`: the fake driver takes `CatchUp`.

### Red run

2026-12-13 08:42 IST, `cargo nextest run -p am-e2e --test schedule_catch_up --test schedule_fire`, before any `src/` change: does not compile. `am_engine::scheduler::MAX_CATCH_UP_RUNS` unresolved, no variant `RunStartRequest::CatchUp` (and one test-side missing trait import, added).

### Implementation (2026-12-13)

- am-engine: `MAX_CATCH_UP_RUNS`, the missed fires logged (count, first, last), the catch-up start and `RecordCatchUp`.
- am-domain / am-app: `RunStartRequest::CatchUp`; the driver starts it with origin `catch-up`.
- am-store: migration 0038 (`fires.run_id`); `RecordCatchUp` (System only); `catch-up` refused like `scheduled` while the workflow has an unfinished run; every schedule pause and removal cancels that schedule's queued catch-up runs.
- croner note: the DST behaviour tested.

## Review Triage Log

Round 1 (one reviewer, 2026-12-13; no high or medium):

1. low, not changed: a crash between the catch-up run's start and `RecordCatchUp` leaves the fire due. With the run still unfinished it is skipped (no second run; the other `all` fires are lost); if `agentic resume` ends it before `serve` restarts, it is caught up again. The on-time path (`RecordFire`) has had the same window since 4.1.
2. low, not changed: the missed-fire walk is bounded at 10,000 (from the spike), so after more than that many missed times (a minutely schedule, over about 7 days) the fires named and counted are the oldest 10,000. The next fire is still right and nothing runs twice.
3. low, fixed (test first, red 2026-12-13 08:49 IST): `agentic stop` with no server did not name the queued catch-up runs its schedule pause cancels and could say nothing was running.

## Owner answers to PR 158 (2026-12-13)

Verbatim: "#158 (4.5): accept all three. (1) Cap 10 confirmed; the schedule wording says it, and when the cap skips runs, raise a Notice (\"N missed; ran the newest 10; skipped M\"). (2) Accept. (3) Accept; skipped fires show in a Notice or agentic status, never only in a log. Merge on all-green after these."

- (1) The `all` words are "if the Mac was asleep, run the newest 10 missed times on wake". A catch-up that leaves fires unrun raises a `fire_skipped` notice "N missed; ran the newest 10; skipped M"; past the 10,000 counted it says "At least N missed" and the ten that run are still the newest (walked forward from just before now).
- (2) Kept.
- (3) Every catch-up path that skips a fire raises that notice in the same transaction: unfinished run, Stop holding (loop and release), refused start, paused after the first start, the limit, `once` over several missed fires and catch-up `skip`. Queued catch-up runs cancelled by a pause show as cancelled runs in `agentic status`.

Migration 0038 (not yet merged) also rebuilds `notices` for the new kind, rows counted as in 0035.

Red run: 2026-12-13 14:47 IST, before any `src/` change: `schedule_catch_up` did not compile (`NOTICE_CATCH_UP_SKIPPED`, `MissedFires`, `RecordCatchUp.missed` missing) and both `catch_up_notice_migration` tests failed.
- (3, on-time fires) "Fires skipped because the workflow is busy" also covers fires skipped on time. They, and on-time fires skipped by Stop everything or a refused start, raise one `fire_skipped` notice per workflow and reason while it is open, so a frequent schedule does not fill the list.

Further red runs: 2026-12-13 14:59 IST, `just_past_the_walks_bound_ten_fires_still_run` got 3 fires, not 10. 15:08 IST, the three `on_time_fire` notice tests failed before the store change.

## Finishes

- finished 2026-12-29T09:33:49Z, source 407972c4bfef
