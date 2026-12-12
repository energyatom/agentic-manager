---
title: 'Schedules and manual starts fire runs'
type: feature
ticket: '1'
created: '2026-12-12'
status: built
baseline_revision: '3d8cc53844e9a254ec527f634409c8b5c11591f6'
route: full
route_source: auto
risk: high
review: quick
review_source: pinned
lenses_ran: [quick]
review_loop_iteration: 0
followup_review_recommended: false
context:
  - '{project-root}/AGENTS.md'
warnings: [oversized, multiple-goals]
deferred: []
---

<intent-contract>

## Intent

**Problem:** Nothing drives runs while `agentic serve` holds a project: the spike scheduler (`am-engine/src/scheduler.rs`) is used only by `agentic spike c3`; workflow `schedule:` triggers never fire; there is no API run start; fan-in deadlines (DR-252), overdue person-review timeouts (DR-264) and queued hand-off runs (DR-261, DR-262) wait for a person's `agentic resume`.

**Approach:** Ticket 4.1 (epic 4 tickets.toml entry `id = 1`, read its `description` and `verify` in full; they are the spec) plus the owner's answers of 2026-12-12 (epic 4 Notes; arch AD-8, AD-18, AD-19, AD-20 as amended). `agentic serve` runs a scheduler loop (logic in am-engine, task held by am-server) that syncs `schedule:` triggers from config into the triggers table, fires due ones through a run-driving port `RunDriver` (am-domain trait, implemented in am-app, held by am-server), and each tick also expires overdue reviews, evaluates due fan-in deadlines of runs nobody drives, delivers pending hand-offs and starts queued runs. Adds `agentic schedules list`, a read-only schedules API route and a CLI-class Human run-start API route with an idempotency key.

## Boundaries & Constraints

**Always:**
- Tests first: every acceptance test below is written outside `src/`, run and seen failing, red run logged, before any `src/` change.
- All time through the `Clock` port (FakeClock in tests; tests call the loop's `tick()` directly, never sleep). Where the store's writer clock decides (join deadline, review due), tests also set `am_store::testing::set_writer_clock`.
- Trigger identity = workflow id + index in that workflow's `triggers:` list. New trigger row starts `paused:owner`. Changed cron/zone/catch-up updates the row in place, keeps its state, recomputes `next_fire`. A trigger index that no longer exists in a loaded workflow: row removed. Workflow whose cron fails to compute, or no valid snapshot at all: row `paused:invalid-config`, never fires; it stays paused when the config becomes valid again (resume only by a Human command).
- A scheduled fire starts a run with origin `scheduled` and `Actor::System{component:"scheduler"}`. Skip when the workflow has any unfinished run (active or queued), decided inside the writer transaction that would create the run (no read-then-write race); a skip writes an audited `trigger.skipped` entry (naming the trigger and the blocking run) and a log line.
- If the blocking run is interrupted (unfinished, not queued, not waiting on a person, and not driven by this server), the skip also raises one Inbox Failure item (kind proposed, owner to confirm) naming the schedule (words), the interrupted run, `agentic resume` to resume it and `agentic stop` to stop it, saying `agentic stop` stops everything and is undone by its release command (story 4). At most one per (trigger, interrupted run), enforced by the store (unique key), later skips for the same run: log/audit only. The item attaches to the run's latest step run; if the run has no step run, log only and say so in Implementation Notes. Resolving it (Dismiss/whatever Failure allows) moves no step and resumes nothing.
- `Actor::System` may start a run (scheduled, queued, hand-off) but every writer/engine path that resolves an Inbox item, resumes a run, resumes a trigger, or raises a cap refuses it with nothing written. The new `ResumeTrigger{trigger_id}` writer command is Human-only (sets `active`, next fire computed from now; no catch-up of the paused time), audited.
- The run-start route is `RouteClass::CliClass` (CLI token; owner answer 5), `Actor::Human` owner, origin `manual`, body names the workflow and an idempotency key; the same key twice → one run, second reply names the same run; queues behind an active run (story 3.8 semantics). It never touches any stop state.
- The loop never resumes an interrupted run (AD-8, owner DR-241). DR-252: a waiting fan-in whose run this server does not drive and whose persisted `join_deadline` has passed is decided by the same `decide`/commit_join rules the driving process uses, with deadline passed, through System(engine) store commands; the loop records the join outcome only; any work after it (the fan-in step's call) waits for a person's `agentic resume`. DR-264: `am_engine::review::expire_overdue` each tick. DR-261/262: `am_engine::handoff::deliver_pending` then, per workflow with queued runs and no active run, start its oldest queued run through the driver.
- Stop: no persisted global flag exists (story 4 adds it); nothing here creates, clears or reads one. To keep RULE-11 reaching server-driven runs: `agentic stop` against a `Serve` holder writes the existing stop request (no signal); the loop takes it (polled at most every 1 s), cancels every run it drives through the cancellation tree, and from then until the server restarts starts nothing (no fire, no queued or hand-off start, no deadline action); the CLI reports it in words. Fires due during that hold are skipped (advanced, audited), never caught up.
- Cron words hand-written, company timezone (trigger `timezone:` when set), with the catch-up phrase for once/skip/all (`if the Mac was asleep, run once on wake` / `…, skip what was missed` / `…, run every missed time on wake`); any other shape → the raw cron text, never guessed. Shapes: every minute, every n minutes, hourly at :mm, daily, chosen weekdays (lists and ranges), a day of the month, a month and day.

**Never:** new dependency (`cargo tree` unchanged apart from workspace crates already present; croner/jiff/jiff-croner are already in am-engine); a config field or `is_widening` change; network or a real model or a key in tests; department vocabulary in `crates/` (fixtures use `fixtures/` or test-local temp projects); auto-resume of any run or schedule; catching up fires during a stop hold; `cargo clean` or building a copy of the workspace against the shared target; hand-editing generated web types (none exist yet: no `gen-types`; am-api DTOs are plain serde); `agentic run` routing through the server (stays in-process; owner question).

## I/O & Edge-Case Matrix

| Scenario | Input / State | Expected Output / Behavior | Error Handling |
|---|---|---|---|
| New trigger | workflow `0 8 * * 2`, once, first load | row `paused:owner`; list shows paused + `agentic schedules resume <id>`, words `Every Tuesday at 08:00 · if the Mac was asleep, run once on wake`, next fire | — |
| Fire | after Human `ResumeTrigger`, clock to Tue 08:00, `tick()` | exactly one run, origin `scheduled`, started_by System scheduler; `last_fired`/`next_fire` persisted, survive store reopen + new loop | — |
| Duplicate fire | run still active at next due time | no run; `trigger.skipped` audit + log line | — |
| Interrupted | previous run killed mid-step | no run, no resume; skip logged; one Failure item naming schedule, run, `agentic resume`, `agentic stop`; second skip → no 2nd item; run stays interrupted until Human resume | — |
| Edit / remove / invalid | cron edited; trigger removed; cron unparsable or workflow broken | row updated keeping state; row removed; `paused:invalid-config`, never fires | — |
| System actor | System tries resolve item, resume run, resume trigger, raise cap | refused, nothing written (cap: assert no such command exists yet if so; record) | refusal words |
| API start | POST run start with CLI token, key K, twice; another run active | one run, origin manual, queued behind active; second reply same run id | no CLI token (UI session or none) → refused, nothing written |
| Schedules route | GET schedules | same entries and words as CLI list | — |
| DR-252 | fan-in waiting, process ended, clock past deadline | loop commits join outcome at deadline, no `agentic resume` | — |
| DR-264 | person review overdue, no process | loop expires item at timeout (Failure item as today) | — |
| DR-261/262 | queued hand-off run; sender ended, or sender waits on person | loop starts the queued run | — |
| Stop request | `agentic stop` while serve drives a run | run cancelled at safe point; loop starts nothing until restart | — |
| Words table | every shape × once/skip/all, non-UTC zone | exact words; unsupported → raw cron | — |

</intent-contract>

## Code Map

- `crates/am-engine/src/scheduler.rs` -- spike: `next_after`, `due` (pure; reuse), `CatchUp`, `Scheduler{clock,writer,db,trigger_ids}`, `tick`, `run` (30 s cap, wall-clock jump log). Rework into the loop: triggers listed from the DB, not in-memory ids. Keep `agentic spike c3` (`am-app/src/main.rs:~729`) and `tests/spike/c3_scheduler.rs` green.
- `crates/am-domain/src/clock.rs:4` `Clock`; `am-domain` has `BoxFuture` (used in llm.rs) for an async port. New `RunDriver` port here (start scheduled / manual-with-key / oldest queued for a workflow; the run ids it currently drives; its own error type). Never let croner/jiff-croner types into am-domain.
- `crates/am-domain/src/actor.rs:13` `Actor{Human,Seat,Assistant,Import,System}`; `HumanActor` naming is fenced by `xtask/src/deps.rs:~204` `RESOLVE_SITES`; if the run-start route must be listed there, add it as one named site and record why.
- `crates/am-config/src/entities.rs:343,353` `Workflow.triggers: Vec<Trigger>`, `Trigger::Schedule{cron, timezone: Option, catch_up}`, `Trigger::Event` (ignore here); `Company.timezone` (:20). `am_config::load*` (lib.rs:434) → `Loaded{findings, snapshot: Option}`.
- `crates/am-store/migrations/0001_initial.sql:42` `triggers(id,cron,tz,catch_up,state,next_fire,last_fired)`, `fires(...)`. New `0030_*.sql`: workflow id + trigger index (unique), interrupted-notice key (trigger, run) unique, run-start idempotency key (unique) → run id. Register in `crates/am-store/src/migrations.rs:35` `MIGRATIONS`.
- `crates/am-store/src/lib.rs` -- `WriteCommand` (enum ~:327; audit match ~:1083; apply match ~:2000), `UpsertTrigger` (:1009/:2849), `RecordFire` (:1012/:2856), `TriggerRow` (:1392), `Reader::trigger` (:5685), `QueueRun` (:686) → `tries::queue_run` (tries.rs:215), `tries::no_active_run` (:134), `Reader::queued_runs/active_run/run_origin` (:5198/:5208/:5239), `NewInboxItem` (:1371; `inbox_items.step_run_id`/`run_id` NOT NULL), `resolve_item` (:4351; Human-only), `resume.rs` `interrupted_runs` (:341) and `WAITS` (:244). Add: list triggers, sync/remove/pause-invalid, `ResumeTrigger` (Human only), skip record, notice command, idempotent run-start key, scheduled create refusing on any unfinished run.
- `crates/am-engine/src/run.rs` -- `run_plan(store, started_by, origin, plan, cancel)` (:764), `start_queued` (:992), `RunError` (:569). `handoff.rs:17` `deliver_pending`. `review.rs:93` `expire_overdue(store, now)`. `fanout.rs` `decide` (:133), `commit_join` (:718), `engine_only` (:85); store `fanout.rs` `join_of` (:329). `resume.rs:192` refuses non-Human (keep).
- `crates/am-app/src/run.rs` -- `start` (:1727, interactive; mirror its plan building without the TTY check for the driver), `plan_of` (:689), `start_queued_after` (:1617), `next_queued` (:1655), `drive_hand_offs` (:1515), `system_clock` (:503), `stop`/`ask_the_holder` (:2658/:2709; a `Serve` holder is never signalled today), `stop_directly` (:2943), `status` (:2494). `am-app/src/resume.rs` (order of expire → deliver → resume → queued). `runtime::owner()` (runtime.rs:67).
- `crates/am-app/src/main.rs` -- hand-rolled argv `match` (:94–172), usage (:~176), `serve` (:438; holds the project lock as `HolderRole::Serve`, builds `AppState`, `am_server::watch_runs`, `am_server::serve(listener,state,stop)`). Add `schedules list` arm; wire the loop and driver into serve.
- `crates/am-store/src/stop_request.rs` `write_stop_request` (:79) / `take_stop_request` (:118); `project.rs` `HolderRole` (:57), `read_holder` (:363).
- `crates/am-server/src/state.rs:66` `AppState`/`Shared` + builder (add the driver); `routes.rs:116` `shipped()`, `Route::read/change`, `RouteClass{Page,Exchange,UiClass,CliClass}` (:34); `runs.rs` (add start); new schedules read route; `guard.rs`. `am-api/src/lib.rs` DTOs (plain serde).
- Tests: rig `crates/am-e2e/tests/engine/support/mod.rs` (+ `support/{fanout,handoff,resume,review}.rs`); copy `fanout_join.rs`, `handoff_cross_workflow.rs`, `resume_kill_transitions.rs`; server tests `tests/trust/support/server.rs`, `rule_15_*`; register each `[[test]]` in `crates/am-e2e/Cargo.toml`. `am-testkit` `FakeClock::at/.set/.advance` (lib.rs:893), FakeLlm.

## Tasks & Acceptance

**Execution:**
- [ ] `crates/am-e2e/tests/engine/schedule_{fire,identity,interrupted,loop_work}.rs`, `crates/am-e2e/tests/engine/schedule_words.rs` (or a table test in am-engine `tests/`), `crates/am-e2e/tests/trust/schedule_actor_system.rs`, `crates/am-e2e/tests/trust/rule_15_run_start.rs`, `crates/am-e2e/tests/trust/schedule_route.rs`, `Cargo.toml` registration -- ticket verify (1)–(9) and every matrix row, written first, red run logged -- tests-first gate.
- [ ] `crates/am-store/migrations/0030_schedules.sql`, `crates/am-store/src/{migrations.rs,lib.rs,schedule.rs}` -- trigger identity, list, sync, `ResumeTrigger`, skip, notice, idempotency key, scheduled create check -- one writer check per decision.
- [ ] `crates/am-domain/src/{run_driver.rs,lib.rs}` -- `RunDriver` port.
- [ ] `crates/am-engine/src/{scheduler.rs,schedule_words.rs}` -- loop `tick()` (sync, fires, skip/notice, expire reviews, due joins, deliver + start queued, stop hold) and words.
- [ ] `crates/am-engine/src/fanout.rs` -- System(engine) evaluation of a due join for an undriven run, reusing `decide`/`commit_join` rules.
- [ ] `crates/am-app/src/{serve_driver.rs,schedules.rs,run.rs,main.rs,cli.rs}` -- driver impl, `agentic schedules list`, serve wiring, `agentic stop` against a Serve holder.
- [ ] `crates/am-server/src/{state.rs,routes.rs,runs.rs,schedules.rs,lib.rs}`, `crates/am-api/src/lib.rs` -- loop task, run-start route (CliClass, key), schedules read route.

**Acceptance Criteria:**
- Given the ticket's verify items (1)–(10), when the new tests and `just check` run, then all pass on FakeClock with no network, no key and no new dependency.
- Given `agentic schedules list` and `GET` schedules route on the same project, then both show identical entries and words.
- Given `just golden`, then it passes unchanged.

## Implementation Notes

### Red run (tester, 2026-12-12)

Tests written first, no `src/` touched (~2,860 test lines). Files: `crates/am-e2e/tests/engine/support/schedule.rs` (rig: `FakeDriver`, the test `RunDriver`, which drives `run_plan_probed`/`start_queued` on its own thread; `Config`; log capture), `engine/schedule_{fire,identity,interrupted,loop_work,words}.rs`, `trust/{schedule_actor_system,schedule_route,rule_15_run_start}.rs`, all registered in `crates/am-e2e/Cargo.toml`. New fixture `fixtures/projects/scheduled/` (one-step copy with `0 8 * * 2`, once; `agentic validate --template` passes; not yet in the justfile `validate` list). Older tests rewritten: `crates/am-server/tests/route_table.rs` `expected()` gains `POST /api/v1/runs` (CliClass, changes state) and `GET /api/v1/schedules` (CliClass, read); `trust/rule_15_runs.rs` `the_run_routes_only_read` no longer expects 405 for `POST /api/v1/runs`.

API the tests pin (build exactly these; full list in the rig's doc block):
- am-domain: `RunDriver { start(RunStartRequest) -> BoxFuture<Result<RunStarted, RunDriverError>>; start_queued(String) -> BoxFuture<Result<Option<String>, RunDriverError>>; driving() -> Vec<String>; cancel_all() }`; `RunStartRequest::{Scheduled{workflow, trigger_id}, Manual{workflow, key, by: Actor}}`; `RunStarted::{Started{run_id}, Queued{run_id}, Busy{blocking_run}}`; `RunDriverError(pub String)`. `start` resolves once the run row is committed or refused.
- am-engine `scheduler`: `ScheduleSpec{workflow, index: u32, cron, timezone, catch_up}`, `ScheduleConfig::{Valid(Vec<ScheduleSpec>), Invalid}` (Clone, PartialEq, Debug), `ConfigSource = Arc<dyn Fn() -> ScheduleConfig + Send + Sync>`, `StopWatch{layout, pid, started_at}`, `LoopParts{clock, store: Arc<Store>, driver, config, stop: Option<StopWatch>}`, `ScheduleLoop::new`, `async tick() -> Result<(), ScheduleError>`, `held()`, `ScheduleEntry{id, workflow, index, cron, timezone, catch_up, words, state, next_fire, last_fired, resume}`, `list(&Reader)`, `resume_trigger(&Store, Actor, &str, Timestamp)`; `schedule_words::describe(cron, CatchUp) -> String`; `run::RunError::Busy{workflow, blocking_run}`.
- am-store: `WriteCommand::ResumeTrigger{trigger_id, next_fire}` (Human only), `WriteCommand::ScheduleNotice{trigger_id, run_id, item}` (unique per pair), `CreateRun{origin: "scheduled"}` refused naming the blocking run while any unfinished run exists; audit `trigger.skipped` (target trigger id, args name the blocking run).
- am-app: `schedules::{schedule_config(&Path), config_source(PathBuf)}`, `serve_driver::ServeDriver::new(RunContext, PathBuf, Arc<Store>) -> Arc<ServeDriver>`, `cli::schedules(args, places, out, err)` (`list --project <root>`).
- am-server/am-api: `AppStateBuilder::run_driver`, `POST /api/v1/runs` body `RunStartBody{workflow, idempotencyKey}` → `RunStartDto{runId, status}` (a session or no credential refused, 401/403), `GET /api/v1/schedules` → `Vec<ScheduleDto>` (camelCase).
- Words pinned: `Every minute`, `Every 15 minutes`, `Every hour at :05`, `Every day at 08:00`, `Every Tuesday at 08:00`, `Every Monday to Friday at 09:30`, `Every Monday, Wednesday and Friday at 17:00`, `Every month on day 1 at 06:00`, `Every year on 25 December at 07:00`, each `· <catch-up phrase>`; anything else raw.
- Recorded: no cap-raising writer command exists yet; `schedule_actor_system::no_writer_command_raises_a_cap_yet` guards it. The `agentic stop` CLI path against a Serve holder is not driven end to end here (needs a live holder process); the loop's side is (`schedule_loop_work`, stop test).

Command: `cd /Users/hiteshmamgain/Developer/agentic-manager && cargo nextest run -p am-e2e -E 'test(/schedule|run_start/)'` → build fails (each of the 8 targets fails the same way when built alone with `cargo test -p am-e2e --no-run --test <name>`):

```
error[E0432]: unresolved imports `am_domain::RunDriver`, `am_domain::RunDriverError`, `am_domain::RunStartRequest`, `am_domain::RunStarted`
error[E0432]: unresolved imports `am_engine::scheduler::ConfigSource`, `am_engine::scheduler::LoopParts`, `am_engine::scheduler::ScheduleConfig`, `am_engine::scheduler::ScheduleEntry`, `am_engine::scheduler::ScheduleLoop`, `am_engine::scheduler::ScheduleSpec`, `am_engine::scheduler::StopWatch`
error[E0425]: cannot find function `list` in module `am_engine::scheduler`
error[E0425]: cannot find function `resume_trigger` in module `am_engine::scheduler`
error[E0432]: unresolved import `am_engine::schedule_words`                       (schedule_words)
error[E0433]: cannot find `serve_driver` in `am_app`; cannot find `schedules` in `am_app`   (schedule_fire, schedule_identity, rule_15_run_start)
error[E0425]: cannot find function `schedules` in module `am_app::cli`           (schedule_fire, schedule_route)
error[E0432]: unresolved import `am_api::ScheduleDto` / `am_api::RunStartDto`   (schedule_route, rule_15_run_start)
error: could not compile `am-e2e` (test "schedule_loop_work") due to 5 previous errors
```

Command: `cargo nextest run -p am-server --test route_table` → 3 passed, 1 failed: `the_table_holds_exactly_the_shipped_routes` (`left == right` failed: the table lacks `("GET", "/api/v1/schedules")` and `("POST", "/api/v1/runs")`).

### Build (dev, 2026-12-12)

Built as planned: migration 0030 (`triggers.workflow`/`trigger_index`, `schedule_notices`, `run_start_keys`); am-store `schedule.rs` (commands `SyncTrigger`, `PauseTrigger`, `RemoveTrigger`, `ResumeTrigger` (Human only), `SkipFire`, `ScheduleNotice` (System only, one per pair), `ClaimRunStartKey` (Human only, key sha256 in audit); `StoreError::WorkflowBusy`; readers `schedules`, `schedule_notice`, `run_start_key`, `due_joins`), `Store::handle()` (a second handle on the one writer, for serve's loop and driver), `take_serve_stop_request`; am-domain `run_driver.rs`; am-engine scheduler loop, `list`, `resume_trigger`, `schedule_words`, `RunError::Busy`, `run_plan_as` (pre-chosen run id), `fanout::decide_due_joins` (DR-252); am-app `schedules.rs`, `serve_driver.rs`, `run::planned_on` (checks 5-9 shared by `next_queued` and the driver), `cli::schedules` (list) and `cli::schedules_resume`, `main.rs` serve wiring and `agentic schedules`; am-api DTOs; am-server `run_driver` builder, `POST /api/v1/runs`, `GET /api/v1/schedules` (handlers in `runs.rs`, already a redaction site), `run_schedules`. The fixture joins the justfile `validate` list.

Decisions:
- A scheduled start never queues: `run_on` skips its queue branch for origin `scheduled` and the writer's `CreateRun` refuses it while any run of the workflow is unfinished (blocking run: a non-queued one first).
- Catch-up `skip` that leaves the missed times unfired is audited `trigger.skipped` (reason `catch_up_skip`); a fire during the stop hold `stopped`; a driver refusal `not_started`.
- The ServeDriver's stop is in memory (`cancel_all` asks `agentic stop` on the shared StopAsk, cancels every drive token, starts nothing more). Runs it spawned may still hold a store handle at serve exit; the loop is aborted and awaited before the project drops, the state's driver released with the writer.
- `schedules resume` is interactive-only and opens the project (refused while serve holds it; resume needs no live server).
- The API's refusal words are fixed (envelope rule); the driver's words go to the log.

Test fixes (setup only, expectations unchanged):
- `engine/schedule_fire.rs`: added `use am_domain::RunDriver;` (the test calls `driver.driving()`/`cancel_all()` on the rig's FakeDriver, a trait method not in scope).
- `trust/rule_15_run_start.rs` `agentic_run_records_origin_manual_and_queues_behind_the_active_run`: the shared `Ran::run_line` asserts exactly three words, but `agentic run` prints `run <id> queued behind run <id>` (story 3.8); the test now reads the first three words of that line itself.
- Nine `am-store` schema tests bump `SCHEMA_VERSION`/migrated `user_version` 29 -> 30 for 0030, as every migration story did.

Conflicts (four), ruled on by the plan owner on 2026-12-12 and resolved (see the Plan Change Log):
1. DR-252 under Continue: the test is split. In (a), quorum 2 of 3 was met by committed branches and the process died before committing the join. At the deadline the loop commits Meet: the fan-in is `queued`, the third branch is `cancelled_at_join`, no fan-in call is made, the run stays unfinished and the driver is not asked. The setup uses the existing `kill_when` rig. In (b), every branch is unfinished past the deadline, so the loop commits `decide`'s Fail "timed out" (the run fails and one Failure item is raised).
2. DR-264: the item assertion now checks today's expiry semantics: `expired_at` set at the timeout and the item not resolved. The run failed, one Failure item and the `timed_out` verdict were already asserted and are unchanged.
3. `route_table`: a state-changing route whose path also has a read GET route (only `POST /api/v1/runs`) is left to the read route's rules, and the test asserts it is the only such route. Every other state-changing route still answers 405 to GET and HEAD.
4. `agentic stop` against a Serve holder: built (`run::ask_the_server`). It runs the same holder and start-time rechecks, writes the stop request without a signal, then waits up to 3 s for the loop to take it. Its words say the server was asked to stop the runs it drives and start nothing until it restarts. If the request was taken, it exits 0 unless a run the server does not drive is left. If the request was not taken, it is left in place and the exit is 1. `stop_cli.rs` C12's words are rewritten, and the new test `stop_writes_the_request_for_agentic_serve_and_sends_no_signal` is added.

- Manager (review round 1): an interrupted run with no step run gets no DR-241 Inbox notice (inbox_items needs a step run); its skip is logged and audited only (`notice` → `has_started_step` → warn). Owner question.

Review fixes (2026-12-12):
- ServeDriver stop: every drive's token is now a child of one server-wide token. `cancel_all` sets the stop under the drives lock and cancels that token. A start checks the stop under the same lock when it registers its drive, so a start that was still planning when the stop came writes nothing. A drive is removed from the driving list when it ends.
- Idempotency key: it is recorded (`ClaimRunStartKey`) only after its run row exists, and the command refuses a run that does not exist. A refused start therefore leaves no key and no audit entry. A key that started a run of one workflow is refused for another workflow, with nothing written. `Reader::run_start_key` now returns the run and its workflow.
- `POST /api/v1/runs` refusals: a stopped server answers 409 `server-stopped`; any other refusal answers 422 with the driver's reason, passed through redaction.
- `ask_the_server`: when the server took the request, runs still unfinished are named "not yet ended (still stopping, or not driven by the server)" and the exit is 0. It exits 1 only while the request has not been taken.
- Schedule words: a weekday named twice (7 maps to Sunday, like 0) or a range from a day to itself falls back to the raw cron. The rows `0-7`, `1,3,1` and `0,7` are added to the words tests.
- Loop: each phase runs whatever the others did. A phase's error is logged once while it repeats, and the tick returns the first error. A row whose next fire cannot be read is skipped with a warning. Sync runs only when the config differs from the last config synced. am-app's config source loads the project again only when a file's path, size or modification time changed.
- A queued run that fails to start is warned about once per (run, reason).
- `agentic schedules resume` is removed (it is story 3's); `schedules list` still names the resume command.
- The D12 doc comment is back above `what_waits`.
- `rule_15_run_start` now asserts the Human actor on the run's own `run.queued`/`run.created` entry. Two driver tests are added: the driver's own stop path, and a refused start that leaves no key plus a key reused for another workflow.

Review fixes, round 2 (2026-12-12):
- Idempotency key rule: one shared check, `am_store::valid_start_key` (1 to 200 characters, no control character), used by the store's claim and by the driver before anything is planned or driven. A bad key starts nothing and writes nothing.
- Manual starts were already one at a time: the driver's async mutex is held from the key lookup through the drive to the claim, so one key gives one run.
- `POST /api/v1/runs` answers the run's actual status: `queued`, `running`, or how it ended.
- A start refused because the server was stopped is now told apart in code: `am_domain::RunDriverError::stopped()` / `is_stopped()`. The loop audits such a skipped fire as `stopped`, and the API answers it as `server-stopped`.
- Schedule words: a day that month never has (29 February is allowed) and a `*/n` minute step that does not divide 60 fall back to the raw cron. The unit test now passes 5-field crons, and these rows are added to the e2e words test.
- Config fingerprint: it checks only the files and folders the loader reads (new `am_config::config_entries()`). The loop calls the config source through `spawn_blocking`, after it has taken any stop request.
- The `stop_cli` module doc now states the current exit rule.

### Q8 addendum (owner, 2026-12-12; ticket verify (11), PR 140): a notice when an invalid config pauses schedules

Owner decision: option (b), a separate store for notices not tied to a run. Scope (tests first, red run logged below before any `src/` change):
- Store: additive migration `0032_notices.sql` (after 0031; no rebuild of `inbox_items`, no existing row touched). A `notices` table: id (UUIDv7), kind (`config_invalid` for now), title, body words, untrusted-marked detail (the config loader's finding text, stored as untrusted data at rest, AD-10, using 4.28's untrusted-words mechanism and `ItemBody`/`person_words` helpers; never an Instruction), created_at, status open/dismissed, dismissed_by/at. Writer commands: `RaiseNotice` (System or engine only) and `DismissNotice` (`Actor::Human` only; any other actor refused with nothing written; a dismissed notice is never dismissed again), both audited. Reader: open notices, newest first. No resolve route, no CLI action (AD-28 pins "one Inbox item entity": recorded as an owner question in the PR).
- Trigger: `ScheduleConfig::Invalid` carries the loader's problems (file and message per finding; a failure to load at all is one problem naming the project). Mechanical updates to existing tests that construct `Invalid` are allowed. The loop raises one notice per pause event: a sync that moves at least one trigger row into `paused:invalid-config`. Later ticks with the config still invalid raise nothing (no row changes); no rows at all means no pause and no notice. The fail-closed rule is unchanged: rows stay paused after the config is valid again.
- Words: the title says the schedules are paused because the project's config does not load. The body names how many schedules were paused, which file failed (the untrusted detail shows the finding), how to see the full problem (`agentic validate <project>`), that paused schedules stay paused after the fix until a person resumes each one, and that `agentic schedules list` shows them. Only commands that exist are named (DR-318 is the follow-up for the rest).
- Surface (read only): `GET /api/v1/notices` (CliClass, read; open notices; the untrusted detail goes through redaction and is marked untrusted in the DTO), a read-only "Notices" section in the `agentic gate` listing of open items, and an `agentic status` line per open notice. No new action anywhere.
- Tests (new files under `crates/am-e2e/tests/`, registered): the pause event raises exactly one notice, with the words and the untrusted-marked detail; a second invalid tick raises none; valid then invalid again with rows already paused raises none; System dismiss refused, Human dismiss works once, audited; the route and `agentic status` show the notice; nothing in a notice reaches an `Instruction` (type-level: the detail is `UntrustedData`).
- Size: stop and report if the PR's code passes about 4,000 lines.

#### Red run (Q8) (tester, 2026-12-12)

Tests written first, no `src/` touched (~480 test lines). New: `crates/am-e2e/tests/engine/schedule_notice.rs` (pause event raises one notice with words and untrusted detail; later invalid ticks, valid-then-invalid with rows paused, and no rows raise none; dismiss Human-only and once, System/engine/Seat/Assistant refused, nothing written; raise System-only, Human/Seat/Assistant refused), `crates/am-e2e/tests/trust/schedule_notice_surface.rs` (route lists open notices, `detailUntrusted: true`, canary redacted, 405 for POST/PUT/DELETE, no token refused, dismissed not listed; `agentic status` line with no run; `agentic gate` read-only `Notices` section, nothing written), both registered in `crates/am-e2e/Cargo.toml`. Mechanical updates: rig `support/schedule.rs` (`invalid(file, message)` helper, doc block), `schedule_identity.rs` (`Invalid(problems)`; the am-app source's problem names `workflows/hello.yaml` and the finding), `am-server/tests/route_table.rs` `expected()` gains `GET /api/v1/notices` (CliClass, read).

API pinned (also in each new file's doc block):
- am-engine `scheduler`: `ScheduleConfig::Invalid(Vec<ConfigProblem>)`, `ConfigProblem{file, message}` (Debug, Clone, PartialEq, Eq); the loop raises as `System(scheduler)`.
- am-store: `NewNotice{id (UUIDv7), kind ("config_invalid"), title, body: String, detail: am_domain::UntrustedData}`, `WriteCommand::RaiseNotice{notice}` (System only; audit `notice.raised`, target the id), `WriteCommand::DismissNotice{notice_id}` (Human only, once; audit `notice.dismissed`), `NoticeRow{id, kind, title, body, detail: UntrustedData labelled "notice:<id>", created_at, status "open"|"dismissed", dismissed_by: Option<String> (Actor JSON), dismissed_at}`, `Reader::open_notices()` (newest first), `Reader::notice(id)`; read for a person with `person_words`.
- Words: title contains "schedules", "paused", "config", "does not load"; body contains "2 schedules" (the count), "agentic validate", "agentic schedules list", "stay paused", "resume", never "schedules resume" nor the finding; the detail holds the file and the finding.
- am-api `NoticeDto{id, kind, title, body, detail, detail_untrusted: bool, created_at}` (camelCase); `GET /api/v1/notices` CliClass read.
- Note for the implementer: `agentic gate`'s check 3 refuses a project whose config has an error, so its Notices section is tested with the config valid again (the notice still open); while the config is broken only `agentic status` and the route reach the person.

Command: `cd /Users/hiteshmamgain/Developer/agentic-manager && cargo test -p am-e2e --no-run --test <schedule_notice|schedule_notice_surface|schedule_identity>` → each fails to build:

```
schedule_notice:  error[E0432]: unresolved import `am_engine::scheduler::ConfigProblem`
                  error[E0432]: unresolved imports `am_store::NewNotice`, `am_store::NoticeRow`
                  error[E0599]: no method named `notice` / `open_notices` found for struct `am_store::Reader`
                  error[E0599]: no variant named `DismissNotice` / `RaiseNotice` found for enum `WriteCommand`
                  error[E0618]: expected function, found `ScheduleConfig`
schedule_notice_surface: error[E0432]: unresolved import `am_api::NoticeDto` (+ the same store/engine errors)
schedule_identity: error[E0532]: expected tuple struct or tuple variant, found unit variant `ScheduleConfig::Invalid`
```

Every other target that includes the rig (`schedule_*`, `rule_15_run_start`) fails the same way on `ConfigProblem` until it exists. `cargo nextest run -p am-server --test route_table` → 3 passed, 1 failed: `the_table_holds_exactly_the_shipped_routes` (right side has `("GET", "/api/v1/notices")`).

#### Build (Q8) (dev, 2026-12-12)

Built as pinned, no test changed: migration `0032_notices.sql` (one new `notices` table; `kind` checked `config_invalid`; `detail_untrusted` always 1; status/dismissed columns checked together); am-store `notice.rs` (`NewNotice`, `NoticeRow`, `NOTICE_CONFIG_INVALID`, `RaiseNotice` System only, `DismissNotice` Human only and only while open, `Reader::open_notices`/`notice`; the detail handed out as `UntrustedData` labelled `notice:<id>`, 4.28's `person_words` to read it); am-engine `ConfigProblem`, `ScheduleConfig::Invalid(Vec<ConfigProblem>)`, `config_notice` and the raise in `sync_config`; am-app `schedule_config` (error findings, or one problem naming the project root when the load fails), an `agentic status` line per open notice (`agentic: notice <id>: <title>`, before the runs, also with none), `agentic gate`'s read-only Notices section; am-api `NoticeDto`; am-server `GET /api/v1/notices` (handler in `runs.rs`, already a redaction site). Schema pins 31 → 32 in ten am-store test files.

Decisions:
- The notice is raised only by `ScheduleConfig::Invalid` (the config does not load). A row paused because its cron cannot be computed in an otherwise valid config raises none: the title says the config does not load, which would be untrue there; it stays log-only as before.
- Review fix: the pause event is one System-only writer command, `PauseWithNotice{trigger_ids, notice}`. It pauses every newly invalid row and raises its one notice in the same transaction. Either all the rows are paused with their notice, or nothing is written and the next tick tries again, so the count is never short and the notice is never lost. `RaiseNotice` stays as its own command, as the tests pin it.
- The body names the failing files (project-relative paths from the loader) and the commands that exist; the finding text goes only into the detail. `agentic validate <project folder>` is named with a placeholder: the loop does not know the root.
- The gate shows its Notices section only when listing all items (no item id given) and only when a notice is open; the detail is redacted and shown behind the payload prefix with hidden characters escaped. The gate's check order is unchanged (owner): with a config error, check 3 refuses before the section; the route and `agentic status` reach the person then.
- The route redacts every string (through `redacted::json`); `detailUntrusted` is always `true`.

Verification: `cargo nextest run -p am-e2e -E 'binary(/schedule|run_start/) | test(/schedule|run_start/)'` 57/57; `route_table` 4/4; `just check` green (3487 passed); `just golden` 17/17; `cargo xtask check-deps` green; no new dependency. Size of this delta: code +396/−15 (incl. migration), tests +533/−25; PR code now about 3,130 lines.

### Owner answers (2) and (4) on PR 138 (2026-12-12)
- (2) A schedule paused because its timing cannot be worked out, in a config that otherwise loads, raises its own notice (kind `schedule_invalid`, naming the workflow and trigger index and the problem; the cron and zone only in the untrusted detail), paused and raised in one System-only `PauseWithNotice`, one notice per pause event. Migration 0032 (unmerged, in this PR) allows the new kind.
- (4) `agentic gate`'s refusal on a config with an error also points to `agentic status`.

#### Red run (2)/(4) (manager, 2026-12-12)
`cargo nextest run -p am-e2e -p am-app -E 'test(a_schedule_whose_timing_cannot_be_worked_out_gets_its_own_notice) | test(an_owner_child_moves_decisions_to_the_app)' --no-fail-fast` → 0 passed, 2 failed:
- `am-e2e::schedule_notice a_schedule_whose_timing_cannot_be_worked_out_gets_its_own_notice` panicked at schedule_notice.rs:303 (no notice raised for the cron-invalid pause).
- `am-app::gate_cli an_owner_child_moves_decisions_to_the_app` panicked at gate_cli.rs:1128: "a tools.yaml with an error: … run `agentic validate …` to see each error with its fix" (no `agentic status`).

## Plan Change Log

- 2026-12-12, plan owner rulings, applied by dev. Each change below realigns a test to the plan:
  - `schedule_loop_work::under_continue_...` is split into `under_continue_a_met_quorum_is_committed_by_the_loop_and_the_fan_in_waits_for_a_person` and `under_continue_with_every_branch_unfinished_the_loop_commits_the_timed_out_failure`. Reason: the plan says the loop uses the same `decide` rules, and story 3.14 D6 gives Fail "timed out".
  - `schedule_loop_work::an_overdue_person_review_...`: the item assertion now checks `expired_at`. Reason: the plan says "Failure item as today", and today's expiry sets `expired_at` and leaves the status alone.
  - `am-server/tests/route_table.rs::no_state_changing_route_accepts_get_or_head`: a change route that shares its path with a read route is left to the read route's rules. Reason: the pinned table has `POST` and `GET /api/v1/runs` on one path.
  - `am-app/tests/stop_cli.rs` C12 now expects the new words, and one new test checks that the request is written with no signal. Reason: the plan's Always section requires `agentic stop` against a Serve holder to write the stop request.

## Review Triage Log

### 2026-12-12 — Review pass (round 1, Opus quick lens)
- verdicts: 14 findings — high 0, medium 8, low 5, false 0, maybe-false 1
- findings:
  - `[medium]` `[patch]` API start can begin after a stop is taken (serve_driver manual/drive/cancel_all race) — drives derive from one server token; stopped re-checked where a drive registers; ServeDriver stop-path test added.
  - `[medium]` `[patch]` A refused start after ClaimRunStartKey leaves the key row and audit; a retry returns a never-created run — key recorded only with a created/queued run; refusal-after-claim test.
  - `[medium]` `[patch]` Run-start refusal after a stop reports a config/Accounts reason — driver's reason carried into the reply.
  - `[low]` `[patch]` `ask_the_server` calls still-stopping driven runs "not driven" after a fixed 1 s, exit 1 — neutral words.
  - `[medium]` `[defer]` DR-241 notice and list hint name `agentic resume` / `agentic stop` / `agentic schedules resume`, which do not reach an interrupted run or a trigger while serve holds the project; `schedules list` shows nothing before serve first ticks — the wording is the ticket's (owner answer 3); acting on a person's stop request as Human from the loop is an actor decision for the owner; listed under Owner questions.
  - `[medium]` `[patch]` `agentic schedules resume` CLI built though the ticket gives it to story 3 — CLI subcommand removed; writer command kept.
  - `[medium]` `[patch]` Weekday words guess for `0-7`, `1,3,1`, `0,7` — repeated days and degenerate ranges fall back to raw cron; table rows added.
  - `[medium]` `[patch]` Whole-project config loaded every 1 s; one transient invalid read pauses every schedule (plan rule) — reload only on change; the invalid-config rule itself kept per plan and raised as an owner question.
  - `[medium]` `[patch]` One `?` error in sync/fire skips DR-264/252/261/262 work for that tick — phases isolated, errors logged.
  - `[low]` `[patch]` Doc comment of `what_waits` displaced onto `SERVE_TAKES` — moved back.
  - `[low]` `[patch]` Implementation Notes lacked the "run with no step run is logged only" statement — added by the manager.
  - `[maybe-false]` `[patch]` Test gaps: ServeDriver stop path unexercised; run-start audit check reads the key-claim entry — test added and assertion pointed at the run's own creation entry.
  - `[medium]` `[patch]` Reused idempotency key with another workflow returns the other run — refused, nothing written.
  - `[low]` `[patch]` `drives` grows unbounded; failing queued run re-planned with a warn each second — finished drives removed; warn once per (run, reason).


### 2026-12-12 — Review pass (round 2, Opus quick lens; final round)
- verdicts: 8 findings — high 0, medium 5, low 3, false 0, maybe-false 0
- findings:
  - `[medium]` `[patch]` Bad idempotency key checked only after the run is driven; concurrent same-key starts could both run — key validated before planning; manual starts serialised across lookup, drive and claim; bad-key test.
  - `[low]` `[patch]` Known key reports `running` for an ended run — actual state reported.
  - `[medium]` `[patch]` Impossible month/day dates get words; unit test passed a 4-field cron — impossible dates fall back to raw cron; test fixed.
  - `[medium]` `[patch]` `*/n` with n not dividing the field's span reads as a fixed interval — falls back to raw cron.
  - `[low]` `[patch]` stop_cli module doc states the old exit rule — updated.
  - `[medium]` `[defer]` DR-241 notice and list name commands that cannot act while serve holds the project (`agentic resume`, `agentic stop` for an undriven run, `agentic schedules resume` which story 3 builds) — wording pinned by the ticket and owner answer 3; owner question in the PR.
  - `[medium]` `[patch]` Config fingerprint walks the whole project root each 1 s tick inside the async tick — limited to config files, off the async worker.
  - `[low]` `[patch]` Stopped driver's scheduled refusal audited `not_started`, not `stopped` — recorded as `stopped`.

### 2026-12-12 — Review pass (Q8 delta, Opus quick lens; one round)
- verdicts: 1 finding — high 0, medium 1, low 0, false 0, maybe-false 0
- findings:
  - `[medium]` `[patch]` Pause and RaiseNotice in separate writer commands: a partial failure undercounts the notice, and a failed raise loses it — pause and raise now happen in one System-only writer transaction.

## Design Notes

- Owner answers 1–5 (2026-12-12) are binding; where the ticket says "default pending owner" or "to be confirmed", build the conservative reading above and list it under Owner questions in the PR body: Failure as the notice kind; one notice per run per schedule; the in-memory stop hold until restart (persisted flag is story 4); `agentic run` stays in-process while serve holds the lock (it cannot open the project then); a DR-252 deadline commits only the join outcome and the fan-in's work waits for `agentic resume`; resume of a trigger computes next fire from now.
- Size: planner estimate 1,900–2,500 code lines, 2,200–2,800 test lines. If code nears 3,500 lines, stop, keep what is green, and report a 4.1b split (DR-252/264/261/262 loop work) instead of continuing.

## Verification

**Commands:**
- `cd /Users/hiteshmamgain/Developer/agentic-manager && cargo nextest run -p am-e2e -E 'test(/schedule|run_start/)'` -- expected: all pass
- `cd /Users/hiteshmamgain/Developer/agentic-manager && cargo xtask check-deps` -- expected: pass
- `cd /Users/hiteshmamgain/Developer/agentic-manager && just check` -- expected: pass
- `cd /Users/hiteshmamgain/Developer/agentic-manager && just golden` -- expected: pass
- `cd /Users/hiteshmamgain/Developer/agentic-manager && git diff --stat origin/main -- Cargo.lock` -- expected: no new external crate

## Auto Run Result

- Summary: `agentic serve` drives a scheduler loop (am-engine `scheduler`, task in am-server, `RunDriver` port in am-domain implemented by am-app `serve_driver`). Workflow `schedule:` triggers sync into the triggers table (workflow id + index, migration 0030); new ones start `paused:owner`; due fires start runs with origin `scheduled` as `Actor::System`, or are skipped (audited `trigger.skipped`) while the workflow has an unfinished run; an interrupted blocking run raises one Failure notice per (trigger, run). Each tick also expires overdue person reviews (DR-264), commits due fan-in joins of runs nobody drives (DR-252), delivers hand-offs and starts queued runs (DR-261/262). `agentic schedules list` and `GET /api/v1/schedules` read triggers back in words; `POST /api/v1/runs` is a CLI-class Human run start with an idempotency key; `agentic stop` against serve writes a stop request the loop takes (cancel driven runs, start nothing until restart).
- Review: round 1 — 14 findings, 13 patched (7 medium), 1 deferred (owner question: remedies named in the notice while serve holds the project); round 2 — 8 findings, 7 patched (4 medium), 1 deferred (same item). No third round (standing rule).
- Verification: `just check` green (fmt, clippy -D warnings, nextest, validate); `just golden` 17/17; check-deps green; Cargo.lock unchanged.
- Size: code +2,698/−50 (incl. migration and justfile line), tests +3,299/−31.
- Residual risks: notice/list remedies cannot act while serve holds the project; a whole-config invalid load pauses every schedule until resumed one by one; stop hold is in-memory until restart (story 4 persists).

- Q8 (owner, 2026-12-12, option b): a separate notices store (migration 0032), raised as System when a sync pauses rows for invalid config (pause plus notice in one writer transaction), dismissed only by a person; shown read-only via GET /api/v1/notices, `agentic status` and `agentic gate`. Delta: code +419/-17, tests +541/-25; one review round, 1 medium fixed.
