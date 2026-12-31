---
title: 'A Stop all in the app that could not be saved says and does the same thing'
type: bugfix
ticket: 32
created: '2026-12-31'
status: built
baseline_revision: '943543830ed703d2f3f100fbcf8b2d9f1f78bf1c'
route: oneshot
route_source: auto
risk: high
review: quick
review_source: pinned
lenses_ran: [quick]
review_loop_iteration: 0
context: []
source_seal: 5e8ef9a68436780707aa74073a0051b0944f45c9f5f0561cdadbeefbdfcc7ac0
---

<frozen-after-approval reason="human-owned intent — do not modify unless human renegotiates">

## Intent

**Problem:** When Stop all in the app cannot be saved, it ends what is running, but neither the scheduler nor the drop folders hold after it (DR-586). After an unsaved stop, a later stop that is saved and then released answers "released" while the scheduler and the drop folders still hold, and neither the app nor `agentic status` shows it. The log names `agentic stop --release` for a hold that it cannot end (DR-589).

**Approach (owner, 2026-12-31):** An unsaved Stop all in the app holds the scheduler and the drop folders until the server restarts, by the same shared hold as `agentic stop` (`UnsavedStop` in `crates/am-engine/src/scheduler.rs`). The app says plainly that the stop is in force now, could not be saved and will not hold after a restart, and that its release cannot end it. The app, its release and `agentic status` say when such a hold is there and that a restart ends it. A saved stop and its release work as before; a load or a run a person starts is treated as today.

</frozen-after-approval>

## Implementation Notes

One `UnsavedStop` per server, made in `serve.rs` and given to the scheduler loop, the drop folders' watch, the run driver, the Sources and the app's state.

- **The route** (`am-server/src/stop.rs`) sets the hold when the write fails, before it tells what runs to stop. A failed read after a write that went through is not an unsaved stop.
- **A stop that lands in the middle of a tick.** `agentic stop` is taken by the loop itself, between its steps. The app's stop comes from another task, so the loop reads the hold live before each start. The run driver and the Sources read it after they took their stop mark, so a start in progress sees either the mark or the hold.
- **`GET /api/v1/stop`** gains `heldUntilRestart`. `held` stays the saved flag, which is what the release clears.
- **`agentic status`** asks the server that holds the project, over loopback with its CLI token, because only that process knows of the hold.

### Red run

All on the unchanged source, before any `src/` edit.

1. The real server. `cargo nextest run -p am-app --test serve_project -E 'test(a_stop_all_in_the_app)'`. After the unsaved Stop all, the dropped file is loaded (2 loads, not 1) and the schedule's due fire tries to start its run (`not_started`, because the test lets no run be written; `stopped` is what a hold gives):

```
FAIL [   7.395s] (1/1) am-app::serve_project a_stop_all_in_the_app_that_could_not_be_saved_holds_until_a_restart
thread 'a_stop_all_in_the_app_that_could_not_be_saved_holds_until_a_restart' (71183252) panicked at crates/am-app/tests/serve_project.rs:1169:5:
assertion `left == right` failed: the loads, and whether the stop held the schedule: [... "action":"trigger.skipped" ... "reason":"not_started" ...]
  left: (2, false)
 right: (1, true)
Summary [   7.395s] 1 test run: 0 passed, 1 failed, 22 skipped
```

A first run, with the check of the words before the check of what starts, failed on the words:

```
FAIL [   3.922s] (1/2) am-app::serve_project a_stop_all_in_the_app_that_could_not_be_saved_holds_until_a_restart
`in force now` in: {"code":"stop-not-persisted","message":"The running workflows were stopped (0 running workflows), but Stop everything could not be written, so it does not hold across a restart and schedules were not paused.","fix":"Try again, or run `agentic stop` with `agentic serve` stopped."}
```

2. The route and the log. `cargo nextest run -p am-e2e --test rule_11_stop_unsaved --test schedule_loop_work --no-fail-fast`:

```
FAIL [   0.503s] ( 1/17) am-e2e::rule_11_stop_unsaved a_saved_stop_and_its_release_work_as_before
  left: (Bool(false), Null)
 right: (Bool(false), Bool(false))
FAIL [   0.506s] ( 2/17) am-e2e::rule_11_stop_unsaved a_stop_that_could_not_be_saved_says_so_and_no_release_ends_it
`in force now` in: The running workflows were stopped (0 running workflows), but Stop everything could not be written, so it does not hold across a restart and schedules were not paused.
FAIL [   0.403s] (13/17) am-e2e::schedule_loop_work the_log_of_a_stop_that_cannot_be_written_names_no_release
  left: ["event am_engine::scheduler message=agentic stop: every run this server drives is stopped at its next safe point, and nothing starts on its own until `agentic stop --release`"]
 right: []
Summary [   1.594s] 17 tests run: 14 passed, 3 failed, 0 skipped
```

3. In process, on the API this story adds. `cargo nextest run -p am-e2e --test schedule_fire --test connectors_schedule --no-fail-fast`:

```
error[E0624]: method `hold` is private
   --> crates/am-e2e/tests/engine/schedule_fire.rs:376:22
error[E0599]: no method named `holding` found for struct `ScheduleLoop` in the current scope
   --> crates/am-e2e/tests/engine/schedule_fire.rs:406:66
error[E0599]: no associated function or constant named `holding` found for struct `ServeDriver` in the current scope
   --> crates/am-e2e/tests/engine/schedule_fire.rs:447:53
error[E0599]: no method named `holding` found for struct `ProjectSources` in the current scope
   --> crates/am-e2e/tests/trust/connectors_schedule.rs:323:33
error: could not compile `am-e2e` (test "schedule_fire") due to 4 previous errors
error: could not compile `am-e2e` (test "connectors_schedule") due to 2 previous errors
```

4. The app's page, once the runs above were logged. `npm test -- src/stop/StopEverything.test.tsx src/pages/WorkflowsPage.test.tsx src/costs/CostMeter.test.tsx`. The first `WorkflowsPage` test is an old one that failed only because its property has a new name:

```
× says it is in force now, will not hold after a restart, and that Release cannot end it
× with a saved stop too, says that it takes a release and a restart
× a release of the saved stop does not say released alone, and the banner stays
× a refused release does not say that nothing is stopped any more
× the other words name the restart too
× while Stop everything holds, an active one promises no next run
× nor while a stop that could not be saved holds (story 12.32)
Tests  7 failed | 37 passed (44)
```

### What was built

- **The hold.** `UnsavedStop::hold` is public; `ScheduleLoop::holding`, `ServeDriver::holding` and `ProjectSources::holding` take the shared one. Nothing clears it.
- **The app's stop.** The route sets the hold in the task that failed to write, so a page that goes away does not lose it. The answer is still `stop-not-persisted` (500), with the owner's words; its fix names a restart and says that the app's release cannot end the stop.
- **A saved stop beside it.** Its answer, `agentic stop` and the log add that an earlier stop holds until a restart. The release then answers `held: true` and "still holds"; with nothing saved it is refused, and the refusal names the restart.
- **Refused starts.** `RunDriverError::stopped_until_restart` names no release; `is_stopped` covers both refusals.
- **The page.** The banner, the release dialog, its toast, the resume dialog and the Workflows list say what ends the hold. There is no Release button while only the unsaved stop holds.

### Found, not changed

- The Inbox's approve of an external-effect call (`am-server/src/inbox.rs`) and the paid probe of an Account (`am-app/src/accounts/probe.rs`) ask only the saved flag, so an unsaved stop does not refuse them. A person starts both, and the ticket leaves those as they are today.
- `agentic schedules list` marks a schedule as held only for the saved flag; `agentic status` says the rest.

## Review Triage Log

Quick lens, by the builder. A separate verify-only review follows on the PR.

- medium, patched: a schedule's start in progress while an unsaved stop landed was refused in the words that name `--release`, because `ServeDriver::start` rewrote every refusal that holds "Stop everything holds". It now leaves a refusal that is already a stop's. The fix was typed before its test, while a test build was going; that build took the test and the old driver, and failed:

```
FAIL [   1.633s] (2997/3845) am-e2e::schedule_fire the_serve_driver_refuses_a_schedules_start_under_a_stop_that_was_not_saved
Stop everything holds (`agentic stop`): no run starts on its own until `agentic stop --release`. No run was started
Summary [ 538.268s] 3845 tests run: 3844 passed (2 slow), 1 failed, 6 skipped
```

## Verification

- `cargo nextest run` over am-app, am-e2e, am-server, am-engine, am-domain and am-api: 3,844 of 3,845 passed; the one failure is the finding above.
- With the fix, the six test files of this story: 76 passed.
- `npm test`: 729 passed; `npm run typecheck`: clean.
- `just check` runs in the commit gate.

## Finishes

- finished 2026-12-31T09:09:27Z, source 5e8ef9a68436
