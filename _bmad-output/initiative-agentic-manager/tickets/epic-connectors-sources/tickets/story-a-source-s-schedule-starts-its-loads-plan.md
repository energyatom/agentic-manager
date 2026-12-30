---
title: "A Source's schedule starts its loads"
type: feature
ticket: 26
created: '2026-12-30'
status: built
baseline_revision: 0086196ce3b583c834f0a7fbc683f990ffca7c24
route: full
route_source: auto
risk: high
review: quick
review_source: pinned
lenses_ran: [quick]
review_loop_iteration: 2
followup_review_recommended: false
context:
  - '{project-root}/AGENTS.md'
  - '{project-root}/docs/owner-standing-rules.md'
warnings: []
deferred: []
source_seal: c7df2dba11a1797e8fd79908642c563b361b95bb968a2f1109bccc2cd7f0583e
---

<intent-contract>

## Intent

**Problem:** A Source file's `trigger` is read and shown, and starts nothing (DR-529).

**Approach:** The project's schedules given to the scheduler loop include each Source's, as workflow `source:<id>`, trigger 0. The loop, its table, its pauses and its catch-up stay as they are; a start whose workflow is a Source goes to the project's Sources, which start a load as the scheduler.

## Boundaries & Constraints

**Always:**

1. A Source's schedule arrives `paused:owner`; only a person resumes it (AD-18, owner answer 1).
2. A scheduled load does a person's load's checks (the parser's self-test, the held config, the paid service's terms), and Stop everything pressed at any point before the first request starts nothing.
3. The writer starts a scheduled load only while the Source's schedule is `active`, in the same transaction, so a pause (owner, budget, import, config) that lands during the checks starts nothing.
4. Origin `scheduled` or `catch-up`, for the scheduler alone; the caps are the ones every load that is not a person's has.
5. A fire past `max_loads_per_day` is skipped with the reason `daily_limit`, sends no request and raises one notice while it is open.
6. Missed fires start at most one load: catch-up `all` acts as `once` for a Source, and its words say so.
7. An import that brings a Source pauses its active schedule, as it does a workflow's: its diff already promises it.

**Never:** a new dependency, a migration, a ledger or cap change, an `event:` trigger, a load of a Source type that cannot load today, a schedule resumed by the app, Raise once starting a load, a change to which Sources a seat cap pauses (12.25 decision 10).

## I/O & Edge-Case Matrix

| Scenario | Input / State | Expected Output / Behavior | Error Handling |
|----------|--------------|---------------------------|----------------|
| Due | active, on time | one load, origin `scheduled`; the fire recorded | - |
| New or removed | trigger added to, removed from the file | row `paused:owner`; row gone, nothing fires | - |
| Owner's pause, Stop | paused or held at the fire | no request, no run; after a person's resume the next fire loads | Stop: skipped `stopped` |
| Paused or stopped while it gets ready | schedule paused, or Stop pressed, during the checks | no request, no run | `not_active`, `stopped` |
| Budget breach | the load passes `max_spend_per_load` | `paused:budget`, the ask says so; no later fire starts one | - |
| Daily limit | limit reached; on time or missed | skipped, `daily_limit`, no request | notice names the Source and the limit |
| Asleep | three fires missed; `once`, `all`, `skip` | one `catch-up` load; one; none | notice says how many were skipped |
| Load running | a person's load runs at the fire | skipped, `unfinished_run` | notice names the Source |
| Drop folder | a local-repository Source with records | its waiting files are loaded | - |
| Cannot load | a type or output this version cannot load | skipped, `not_started` | one notice |
| Import | brings a Source with an active schedule | `paused:owner`, listed in the answer | - |

</intent-contract>

## Code Map

- `crates/am-app/src/schedules.rs` -- the loop's specs from the config.
- `crates/am-engine/src/scheduler.rs` -- `fire`, `catch_up`, `entry_of`, `schedule_notice`.
- `crates/am-engine/src/sources.rs`, `web_load.rs` -- `begin`: the stop mark, the daily limit, the origin.
- `crates/am-store/src/sources.rs` (`Begin`), `schedule.rs` (`skip_catch_up`, `record_catch_up`), `notice.rs` (words).
- `crates/am-domain/src/run_driver.rs` -- the port the loop starts through.
- `crates/am-app/src/web_sources.rs` -- the project's Sources; `serve.rs` builds them after the driver today.
- `crates/am-app/src/import_apply.rs` -- `pause`.

## Tasks & Acceptance

**Execution:**
- [x] `crates/am-e2e/tests/trust/connectors_schedule.rs`, `connectors_schedule_import.rs`, `tests/engine/schedule_identity.rs` -- the matrix, failing first
- [x] `crates/am-domain/src/run_driver.rs` -- `RunStarted::Skipped` with its reason
- [x] `crates/am-store` -- origins, the active check, the reasons' and a Source's words
- [x] `crates/am-engine` -- `LoadStart`, `NotStarted`, a drop folder's load split into start and finish, one catch-up load
- [x] `crates/am-app` -- Source specs, the driver over runs and Sources, serve's order, the import's pause
- [x] `docs/config-schema.md` -- what a Source's `trigger` does

**Acceptance Criteria:**
- Given the ticket's `verify`, when `connectors_schedule` runs, then every sentence of it has a passing test, two under the names it gives.
- Given a workflow's schedule, when it fires or is missed, then nothing about it changed.

## Implementation Notes

- One session wrote the tests and the code, in place of two subagents (as 12.25 did).
- No paid connector ships, so the breach is proven with a fixture connector started as the driver starts one.
- The ticket does not say whether to narrow 12.25's decision 10 (a seat cap also pauses the seat's free Account-reading Sources). Not changed; reported as a question.

### Red run

2026-12-30, before any source change. `cargo nextest run -p am-e2e --no-fail-fast --test schedule_identity --test connectors_schedule_import`:

```text
        FAIL [   0.128s] (2/8) am-e2e::schedule_identity the_project_config_gives_the_loop_its_sources_schedules
    thread 'the_project_config_gives_the_loop_its_sources_schedules' (60923014) panicked at crates/am-e2e/tests/engine/schedule_identity.rs:286:5:
    assertion `left == right` failed
      left: Valid([])
     right: Valid([ScheduleSpec { workflow: "source:listing", index: 0, cron: "0 8 * * 2", timezone: "UTC", catch_up: Once }, ScheduleSpec { workflow: "source:whole", index: 0, cron: "0 8 * * 2", timezone: "Asia/Kolkata", catch_up: Skip }])
        FAIL [   1.784s] (8/8) am-e2e::connectors_schedule_import an_active_schedule_of_a_replaced_source_is_paused
    thread 'an_active_schedule_of_a_replaced_source_is_paused' (60923015) panicked at crates/am-e2e/tests/trust/connectors_schedule_import.rs:77:5:
     Summary [   1.784s] 8 tests run: 6 passed, 2 failed, 0 skipped
error: test run failed
```

`cargo nextest run -p am-e2e --test connectors_schedule` (the whole file needs the driver that is missing):

```text
error[E0432]: unresolved import `am_app::schedule_driver`
  --> crates/am-e2e/tests/trust/connectors_schedule.rs:33:13
error[E0432]: unresolved import `am_domain::StartSkipped`
  --> crates/am-e2e/tests/trust/connectors_schedule.rs:37:62
error[E0432]: unresolved import `am_engine::sources::LoadStart`
  --> crates/am-e2e/tests/trust/connectors_schedule.rs:40:26
error[E0599]: no variant named `Skipped` found for enum `RunStarted`
   --> crates/am-e2e/tests/trust/connectors_schedule.rs:318:21
error: could not compile `am-e2e` (test "connectors_schedule") due to 4 previous errors
```

Before the fixes of review round 1, `cargo nextest run -p am-e2e --no-fail-fast --test schedule_loop_work`:

```text
        FAIL [   0.742s] ( 2/11) am-e2e::schedule_loop_work a_schedule_paused_while_an_earlier_start_gets_ready_does_not_fire
        FAIL [  27.417s] (11/11) am-e2e::schedule_loop_work a_stop_request_is_taken_while_a_start_gets_ready
    the stop was not taken during the start
     Summary [  27.418s] 11 tests run: 9 passed, 2 failed, 0 skipped
```

Before the fixes of the PR's verify-only review, `cargo nextest run -p am-e2e --no-fail-fast --test connectors_schedule`:

```text
        FAIL [   2.833s] ( 6/14) am-e2e::connectors_schedule a_schedule_never_loads_more_often_a_day_than_its_limit
    panicked at crates/am-e2e/tests/trust/connectors_schedule.rs:426:5:
      left: [("scheduled", "succeeded")]
     right: [("scheduled", "succeeded"), ("scheduled", "succeeded")]
        FAIL [   2.908s] ( 7/14) am-e2e::connectors_schedule a_daily_schedule_with_one_load_a_day_loads_every_day
    assertion `left == right` failed: 2026-03-29T06:00:00Z
      left: [("scheduled", "succeeded")]
     right: [("scheduled", "succeeded"), ("scheduled", "succeeded")]
        FAIL [   9.703s] (13/14) am-e2e::connectors_schedule the_drivers_stop_ends_a_running_load
    8 pages were asked for
     Summary [  13.273s] 14 tests run: 11 passed, 3 failed, 0 skipped
```

## Plan Change Log

- 2026-12-30, review round 1: the loop takes a terminal's stop request while a start gets ready, and reads a schedule's state again before each on-time fire. Both hold for workflows too: a schedule paused earlier in the same tick no longer fires.
- 2026-12-30, constraint 5 made exact: one open notice for the on-time fires past the limit; each wake that skipped missed fires has its own, as for a workflow.

## Review Triage Log

### 2026-12-30 — Review pass

- verdicts: 7 findings — 0 high, 2 medium, 4 low, 1 false, 0 maybe-false
- `[medium]` `[patch]` a terminal's `agentic stop` was not taken while a Source got ready — `ScheduleLoop::start` polls it each `LOOP_TICK`; failing test first
- `[medium]` `[patch]` a schedule paused during an earlier start of the tick still fired — the state is read again before each on-time fire; failing test first
- `[false]` `[reject]` DR-529 is not closed in the register — builders do not edit the register; its closing is listed in the PR
- `[low]` `[defer]` no control in the app resumes a Source's schedule that is `paused:owner` or `paused:budget`, and the toast after a release names Workflows alone — the toast's words are the UX spine's, the Sources' screen is story 13; the docs now say when the command works
- `[low]` `[patch]` the daily limit can have an on-time and a missed-fires notice — the workflows' rule; constraint 5 made exact above
- `[low]` `[reject]` the notice names the setting, not its number — the file it names has it
- `[low]` `[defer]` a refusal's reason is read after the refusal, so a load that ends in between is recorded as `not_started` — nothing is loaded wrongly

### 2026-12-30 — Review pass, round 2 (the fixes, the import's words, the ways to start a load)

- verdicts: 4 findings — 0 high, 2 medium, 2 low, 0 false, 0 maybe-false
- `[medium]` `[patch]` a terminal's stop whose flag cannot be written did not end a Source's start under way — the loop ends it itself; failing test first
- `[medium]` `[patch]` a schedule paused and resumed during an earlier start still ran the dropped fire — its next fire must be unchanged too; failing test first
- `[low]` `[defer]` the import's words say the answer lists every paused schedule, and it lists those paused by a person or this apply — so for workflows since 4.11b; the refusal's words now name Sources
- `[low]` `[defer]` an import that replaces the table or owner seat of a Source it does not bring leaves that Source's schedule active — the reach shown to the person covers workflows alone; put to the owner in the PR

Its failing run, before the fixes: `a_schedule_resumed_while_an_earlier_start_gets_ready_does_not_fire` (left `["source:slow", "wf"]`, right `["source:slow"]`) and `a_stop_that_cannot_be_written_ends_a_sources_start` ("it started"); 13 run, 11 passed, 2 failed.

### 2026-12-30 — The PR's verify-only review

- verdicts: 6 findings — 0 high, 1 medium, 5 low, 0 false, 0 maybe-false
- `[medium]` `[patch]` a daily schedule with a limit of 1 skipped a day's fire when it got ready faster than the day before, and on a 23-hour day — a fire's day is a calendar day in the schedule's zone on the loop's clock, and a load a fire started counts at the time it was due; failing test first. A person's and the drop folder's loads count as before
- `[low]` `[patch]` a stop whose flag cannot be written left a running load going — the driver's stop tells this process's loads too; failing test first
- `[low]` `[defer]` the other four: the register's, by the manager's decision

## Design Notes

A load on wake counts at the missed fire's due time, so it can be followed by the next fire's within 24 hours. Counted at the wake time, a late wake would cost the next day's load.

The active check sits in the writer because the checks before a load take seconds; a state read by the loop at the start of its tick could be old by then.

A drop folder's load is let finish when the project closes, as the folder's own watch does: ended twice between a claim and its commit, a file is failed for good.

## Verification

**Commands:**
- `cargo nextest run -p am-e2e --test connectors_schedule --test connectors_schedule_import --test schedule_identity` -- expected: pass
- the commit's gate (`just check`) -- expected: pass

## Auto Run Result

**Summary:** A Source's schedule is a row of the workflows' own table and loop, and its fires start loads. It arrives paused; the owner's pause, Stop everything and a budget breach hold it, also while a load gets ready.

**Files:** `am-app` (`schedules.rs`, `schedule_driver.rs`, `web_sources.rs`, `serve.rs`, `import_apply.rs`), `am-engine` (`scheduler.rs`, `sources.rs`, `web_load.rs`), `am-store` (`sources.rs`, `schedule.rs`, `notice.rs`), `am-domain` (`run_driver.rs`), `am-server` (`runs.rs`), `docs/config-schema.md`, and the tests.

**Review:** two rounds, 11 findings: 4 medium fixed, each with a failing test first; 6 low (2 fixed or made exact, 4 deferred or rejected as logged); 1 false. No third round: the last fixes are small and each has its test.

**Verification:** the story's tests and those of the scheduler, connectors, rules 1x, import, stop, serve and triggers pass; clippy is clean. The gate runs in the commit.

**Residual risks:** a scheduled load's self-test runs within the loop's tick, so other fires of that tick wait for it; no control in the app resumes a Source's schedule after an owner's or a budget pause until the Sources' screen is built.

## Finishes

- finished 2026-12-30T03:38:38Z, source 525506c633d5
- finished 2026-12-30T04:29:38Z, source c7df2dba11a1
