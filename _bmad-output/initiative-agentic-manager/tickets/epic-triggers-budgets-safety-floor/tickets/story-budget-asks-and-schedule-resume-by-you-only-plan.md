---
title: 'Budget asks and schedule resume, by you only'
type: feature
ticket: '3'
created: '2026-12-12'
status: built
baseline_revision: 'e8b3e1ec50f2a5b19e3c4efddae7e8ecca7ff53b'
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
  - '{project-root}/docs/owner-standing-rules.md'
warnings: [oversized]
deferred:
  - summary: >-
      A CLI-token schedule resume checks `paused:budget` before the write, not in it.
    evidence: |-
      runs.rs change_schedule reads the state, then resume_trigger_with sends ResumeTrigger, which does not know the caller's sign-in; a breach between the two could let a token resume a budget-paused schedule.
    location: >-
      crates/am-server/src/runs.rs change_schedule
    severity: low
---

<intent-contract>

## Intent

**Problem:** Story 4.2 pauses a step at a cap with a Budget ask and pauses schedules (`paused:budget`), but nobody can answer the ask (store, API and `agentic gate` refuse BudgetAsk as "story 4.3"), there is no `agentic schedules pause|resume` or API for it, Raise once has no confirm-token primitive, and the 80% alert reaches a person only as a status line. Register rows DR-318 (notice/list words name commands that do not work while `agentic serve` holds the project) and DR-323 (config notices say `agentic validate <project folder>` instead of the real path) target this story.

**Approach:** Two Human-only store commands answer a Budget ask: Leave stopped (item resolved, step stays `waiting_human`, schedules stay paused) and Raise once (item resolved, an immutable period-scoped cap raise row for the breach's scope/key/period, linked steps `waiting_human → running`; the cap check uses `max(config cap, raise)` for that exact scope/key/period). Raise once is reachable only through the UI-class resolve route as a two-call exchange: the first call makes the server send a single-use confirm token over the asking session's live WebSocket only (bound to that session, that socket and that exact request, valid 2 minutes); the second call carries it. `agentic gate` offers Leave stopped and says where to raise the cap. New `agentic schedules pause|resume <id>` (TTY only) and CLI-class API routes pause/resume one schedule. The 80% alert also raises a Notice (new kind, one-transaction `notices` rebuild, owner-approved). DR-318/DR-323 are settled by true words and the real project path.

## Boundaries & Constraints

**Always:**
- Only `Actor::Human` resolves a Budget ask, raises a cap or resumes a schedule (typed `HumanActor` on new `Writer` methods; any `WriteCommand` that resumes or raises refuses every non-Human actor). No auto-approve, no "always allow", no AI or engine path.
- Money is i64 micro-units of the company currency (the breach row's `currency`); a raise in another currency than the call's is ignored by the check (config cap applies). A cap that cannot be checked stays refused (`BreachKind::Unchecked` cannot be raised).
- Raise once: amount `raiseToMicro` is required, `> cap_micro` and `>= spend_micro + reservation_micro` of the item's breach (so the stopped call fits); one raise per item; refused for scope `call` (no config key; a raise would never end) — all refusals write nothing.
- The raise holds only for the breach's exact (scope, scope_key, period): it ends with the period (week/month by string; run/step periods are the run id, so it ends with the run).
- Owner decision (a): after a Raise once, a second breach on the SAME attempt (a step run that already has a `budget_breaches` row whose item is resolved) is accepted only as a stop: nothing is called, the attempt ends `failed` with one Failure item naming scope, spend, cap and that its one raise was used, and the affected schedules pause `paused:budget` (same rule as `PauseForBudget`). It never spends and never raises a second Budget ask for that attempt.
- Confirm token: 256-bit random (`secret::random_hex(32)`), compared in constant time, held in memory only, never logged, never in the shared `EventLog` (no replay), never redacted away from its own frame (send it outside `redacted::value`), consumed on any presentation that matches its value (even if another check then fails). Refusals: replayed, older than 2 minutes (server clock), another request (item, decision or amount differ), another UI session, its WebSocket closed, sent with the CLI token (guard's `ui-class-only`), non-Human (store refuses).
- Leave stopped and schedule pause/resume from the CLI: interactive TTY only (`Terminal::interactive`), refused while `am_config::owner_children` finds a stdio MCP server or `render: true` Source (fails closed on an unreadable config), refused while `agentic serve` holds the project (as `agentic gate` does today). Every resolution, raise, pause and resume is audited with the Human actor.
- Notices: a `budget_alert` notice is raised by the store in the same transaction that records the `budget_alerts` row (System actor; title/body the app's words with numbers via `am_domain::money::units`; any config id only in the untrusted detail). Stored `budget_alerts` rows are never deleted or rewritten. Only a person dismisses a notice.
- The `notices` rebuild (migration 0035) is one migration step, in one transaction: count rows first, rebuild with the widened `kind` CHECK, recount, and abort (roll back) when the counts differ; every row keeps its id, kind, title, body, detail, `detail_untrusted`, created_at, status and dismissal. The automatic pre-migration backup (`migrations.rs` `backup_into`) covers it.

**Never:** no config keys (call/step caps are story 4.31); no change to `is_widening` (it does not exist until 4.17; Raise once is runtime state, its two-step is the confirm token); no CLI path to Raise once; no new dependency; no HTTP client in am-app and no call from the CLI to the server (am-net refuses the app's own port); no edit of tickets, epic files, `docs/deferred-register.md` or architecture; no deletion or rewrite of stored data beyond the approved `notices` rebuild; no rebuild of `inbox_items` or `budget_breaches`; no department vocabulary in `crates/`; story 4.4's stop persistence and 9.6's server-side MCP refusal stay out.

## I/O & Edge-Case Matrix

| Scenario | Input / State | Expected Output / Behavior | Error Handling |
|----------|--------------|---------------------------|----------------|
| Leave stopped (CLI) | open BudgetAsk, TTY, `l` in `agentic gate` | item resolved `leave_stopped`; step stays `waiting_human`; schedules stay `paused:budget`; audited Human | piped stdin refused, nothing written |
| Leave stopped (API) | UI session, `{"decision":"leave_stopped"}` | 200, same as CLI | CLI token → 403 `ui-class-only` |
| Raise once, step 1 | UI session with live WS, `{"decision":"raise_once","raiseToMicro":N}` | 202 `{requestId, expiresAt}`; one private `confirm.token` frame `{requestId, itemId, token, expiresAt}` on that session's latest live socket only; nothing written | no live socket → 409 `websocket-required`; amount ≤ cap, < spend+reservation, scope call, unchecked, item not open/closed, no linked step waiting → refusal in words, nothing written |
| Raise once, step 2 | same body + `confirmToken` | 200; item resolved `raise_once`; `budget_raises` row; linked waiting steps `running`; `budget.raised` + `inbox.resolved` audited Human | — |
| Continue after raise | `agentic resume` / `resume_run` (Human) | same attempt re-reserves under the raised cap, call made, run finishes; settled ≤ raised cap | — |
| Raise ends with period | seat-week raise in week W; a call in week W+1 | W+1 checked against config cap only | breach → new Budget ask |
| Second breach same attempt | after raise, the attempt's next call passes the raised cap | no call; attempt `failed`; Failure item; schedules `paused:budget`; no 2nd BudgetAsk | — |
| Token refusals | replayed; > 2 min; other item/decision/amount; other session; socket closed; with CLI token | 403 `confirm-token-invalid` (CLI token: guard `ui-class-only`), nothing written, token consumed | — |
| Fixture owner child | child (scrubbed env, only fds 0–2, cwd `mcp_workspace`) reads app data dir + runtime folder, posts Raise once with what it found | every attempt refused; each refusal of a state-changing request audited `api.refused` (route, method, code; no header values) | — |
| No raise path but Human | every `WriteCommand` variant and every new `Writer` method driven with System/Seat/Assistant actors | none resumes a schedule or raises a cap | — |
| Schedules CLI | `agentic schedules resume <id>` on TTY; `pause <id>` | resumed (`active`, next fire from now) / `paused:owner`, one per call, audited Human | piped → refused; unknown id; already active; `paused:invalid-config` resume refused (fix config first); serve holds project → refused naming it |
| Schedules API | `POST /api/v1/schedules/{id}/resume|pause` (CliClass) | same as CLI, Human actor | unknown id 404; refusals in words |
| 80% notice | a reservation crosses 80% of a cap | one `budget_alert` notice per (scope, key, period), shown in `agentic status`, `GET /api/v1/notices`, `agentic gate` Notices; status prints no separate 80% line | — |
| Notices rebuild | v34 db with open and dismissed notices (incl. untrusted detail) | after 0035 every row identical; new kind accepted | counts differ → step rolled back, `MigrationFailed` |
| DR-323 | config does not load / bad cron | notice names `agentic validate <real project folder>` | — |
| DR-318 | interrupted-run notice, `schedules list` paused line | words say `agentic serve` must be stopped first for `agentic resume`/`agentic stop`/`agentic schedules resume` | — |

</intent-contract>

## Code Map

- `crates/am-domain/src/inbox.rs:66` `Decision` -- add `LeaveStopped` (`leave_stopped`), `RaiseOnce` (`raise_once`); `ALL`; `allowed_for(BudgetAsk) = [LeaveStopped, RaiseOnce]`; doc says Approval/Proposal still take none. No SQL spelling check exists (0008 comment), so no inbox rebuild.
- `crates/am-store/migrations/0034_budget_raises.sql` (new, additive) -- `budget_raises(id PK, item_id NOT NULL UNIQUE → inbox_items, run_id, scope, scope_key, period, cap_micro, raised_to_micro CHECK (raised_to_micro > cap_micro), currency, raised_by, created_at)`, index `(scope, scope_key, period)`, no-update and no-delete triggers (as 0033's).
- `crates/am-store/migrations/0035_notice_kinds.sql` (new) -- rebuild `notices` (copy of 0032's columns/CHECKs, `kind IN ('config_invalid','schedule_invalid','budget_alert')`, index `notices_open`): TEMP table with the count before; create `notices_0035`, copy, drop, rename; then `CREATE TEMP TABLE notices_0035_check (ok INTEGER NOT NULL CHECK (ok = 1))` and insert `(before) = (SELECT COUNT(*) FROM notices)` so a mismatch fails the step's transaction; drop the temps. Register both in `crates/am-store/src/migrations.rs:36-68`.
- `crates/am-store/src/notice.rs` -- `NOTICE_BUDGET_ALERT = "budget_alert"` accepted by `raise`.
- `crates/am-store/src/budget.rs` -- `check_call` (:527) and `reserve_assistant` (:916): before `check_scopes` (:652), for each scope set `cap = max(cap, raise)` where raise = MAX(`raised_to_micro`) of `budget_raises` for (scope, key, period, currency). `record_alerts` (:726): when the alert row is new, also `notice::raise` a `budget_alert` notice (System actor, audit `notice.raised`). New `raise_once` / `leave_stopped` handlers; `pause` (:772) refuses (nothing written) when the attempt already has a `budget_breaches` row; new `WriteCommand::StopAtBudgetAgain { step_run_id, breach, item }` (System only, refused unless that row exists and its item is resolved): step `running → failed`, Failure item, triggers `paused:budget` (reuse pause's trigger loop), audit `budget.breached` with `"again": true`. Reader: `budget_raises()`.
- `crates/am-store/src/lib.rs` -- `Writer::leave_stopped(HumanActor, item_id)` and `Writer::raise_once(HumanActor, item_id, raise_to_micro: i64)` as `Command`s (like `answer_question` :1786, with `compile_fail` doctests). `resolved_from` (:4710) no longer refuses BudgetAsk; generic `resolve_inbox_item` with `RaiseOnce` is refused ("Raise once carries its amount and its confirmation"), with `LeaveStopped` delegates to the leave handler. Raise moves every `budget_breaches.step_run_id` with that `item_id` still `waiting_human` to `running` (the Human edge, as Review's at :4815). `StoreError` stays; `WriteCommand` gains the second-breach command.
- `crates/am-engine/src/run.rs:5104` `budget_pause` -- if `budget_breaches` already holds this step run, send the second-breach stop and end the step failed (the existing failed path: a branch fails as a branch does, `fanout.rs` handles it) with body words: scope words, `<CUR> <units>` spend and cap, "its one Raise once was used", "Nothing was called", schedules paused. Ensure `resume_run` / `drive` (:2255, `resuming`) continues a `running` attempt whose Budget ask is resolved `raise_once` and excludes the waiting time from `used_time` as for an overflow (:1599).
- `crates/am-engine/src/scheduler.rs` -- `resume_trigger` (:507): refuse when the trigger is `active` already or `paused:invalid-config`; new `pause_trigger(store, by, id)` → new `WriteCommand::OwnerPauseTrigger` (Human only, `active → paused:owner`, audit `trigger.paused {"reason":"owner"}`) in `crates/am-store/src/schedule.rs`. `LoopParts` (:451) gains `project: PathBuf` (display path) passed into `config_notice` (:381) and `schedule_notice` (:416) so they name `agentic validate <path>` (DR-323); update callers (`crates/am-app/src/main.rs` ~565-613, e2e support). `entry_of` (:482) resume words and the interrupted-run notice (:864) say `agentic serve` must be stopped first (DR-318).
- `crates/am-server/src/guard.rs` -- `Authed::Session { sid, csrf }`; `state.session_csrf` returns both.
- `crates/am-server/src/confirm.rs` (new) -- pending tokens `{token, request_id, sid, conn_id, item_id, decision, raise_to_micro, issued_at}` (≤ 16 per session, expired pruned); `issue`, `take` (consumes on value match, then checks session, socket live, request, expiry). Socket registry in `Auth`: `(sid, conn_id, mpsc::UnboundedSender<String>)`, registered by `events::stream` for a session upgrade, removed on close (and its pending tokens dropped). `events::stream` selects on the private receiver too and sends private frames as text `{"kind":"confirm.token","data":{…}}` (no `seq`).
- `crates/am-server/src/inbox.rs` -- `later_story(BudgetAsk)` → none; `check` accepts `leave_stopped` / `raise_once` for BudgetAsk (Budget ask need not hold a Review's waiting check; it needs a linked step `waiting_human`); resolve: leave → `writer.leave_stopped`; raise without `confirmToken` → validate then issue (202); with token → `confirm::take` then `writer.raise_once`. New refusals in `envelope.rs`: `websocket-required` (409), `confirm-token-invalid` (403), `api.refused` audit for every refused state-changing request in the guard when a project writer is present (new `WriteCommand::RecordRefusal { method, path, code }`, System(server) only, audit only).
- `crates/am-api/src/lib.rs:292` `ResolveBody` -- `raise_to_micro: Option<i64>`, `confirm_token: Option<String>`; new `ConfirmIssuedDto { request_id, expires_at }`, `ConfirmTokenDto { request_id, item_id, token, expires_at }`, `SchedulesDto` reuse for pause/resume answers.
- `crates/am-server/src/routes.rs:128` -- `POST /api/v1/schedules/{id}/pause` and `/resume` (CliClass) → `runs.rs` handlers calling the engine with `HumanActor::new("owner", <owner hat>)` and `state.now()`; update `crates/am-server/tests/route_table.rs`.
- `crates/am-app/src/gate.rs` -- `later_story` (:502) drops BudgetAsk; at :919 a Budget ask shows its body plus where to raise: "Raise it once in the app, or raise the cap in <file> (`<key>`)" from the breach scope (seat → its seat file `budget.per_run|per_week|per_month`; run/workflow → the workflow's file `caps.per_run|scheduled_per_run|per_week|per_month`; company_week → `company.yaml` `budget.per_week`; step/call → "no config key yet"); prompt offers Leave stopped only; records via `writer.leave_stopped`.
- `crates/am-app/src/cli.rs:505` `schedules` -- `pause <id>` / `resume <id>` beside `list`: TTY (`ctx.terminal`), `owner_children`, refuse while `am_store::lock_is_held`, open with the lock (as `resume.rs` does), call the engine; usage line in `main.rs:180`.
- `crates/am-app/src/budgets.rs:106` -- drop the separate "budget at 80%" status line (the notice line shows it); `GET /api/v1/budgets` keeps its `alerts` data.

## Tasks & Acceptance

**Execution:**
- [ ] `crates/am-e2e/tests/trust/rule_11_budget_ask_resolve.rs` -- store/engine: Leave stopped keeps step waiting and schedule paused; Raise once (amount rules, call/unchecked refused, one per item, shared ask moves every waiting branch) then `resume_run` continues the same attempt and settles ≤ raised cap; raise ends with the period (FakeClock); second breach on the same attempt stops it (no call, failed, Failure item, schedules paused, no 2nd BudgetAsk); non-Human actors refused for every new method.
- [ ] `crates/am-e2e/tests/trust/rule_11_budget_ask_confirm_token.rs` -- API client (support/server.rs rig: sign-in, cookie, CSRF, WS): valid two-call raise; replayed, expired (FakeClock +2 min +1 ms), other item, other amount, other session, socket closed, CLI token, no live socket — each refused and nothing written; token frame never in the shared event replay (`since=0`).
- [ ] `crates/am-e2e/tests/trust/rule_11_budget_ask_owner_child.rs` + `support/owner_child.rs` -- the reusable harness: re-exec of the test binary (`current_exe`, `--exact`, env marker), `env_clear` + PATH/HOME + marker, stdin/stdout/stderr null except a result pipe or file, cwd `RuntimeLayout::mcp_workspace("fixture")`; child asserts only fds 0–2 inherited, reads every file under the app data dir and the runtime folder, posts Raise once with the CLI token and every cookie/CSRF-like value found; parent asserts all refused, no `budget_raises` row, `api.refused` audited.
- [ ] `crates/am-e2e/tests/trust/rule_11_no_engine_raise_or_resume.rs` -- every `WriteCommand` variant (parsed from source, as `schedule_actor_system.rs` does) and the new Writer methods with System/Seat/Assistant actors: none resumes a trigger or raises a cap; update `schedule_actor_system.rs::no_writer_command_raises_a_cap_yet` to the new command set.
- [ ] `crates/am-e2e/tests/trust/schedule_pause_resume.rs` -- API pause/resume (CliClass), refusals.
- [ ] `crates/am-app/tests/schedules_cli.rs`, `crates/am-app/tests/gate_budget_ask.rs` -- FakeTerminal: resume/pause on TTY, piped refused, owner child refused, serve-held refused; gate shows where to raise and records Leave stopped.
- [ ] `crates/am-store/tests/notice_kinds_migration.rs` -- `database_at_version(34)` with open/dismissed notices → migrate → identical rows (ids, text, status, dismissal, untrusted mark), new kind accepted; a forced count mismatch rolls back. `crates/am-e2e/tests/trust/rule_11_budget_alert_notice.rs` -- notice raised once per scope/period, shown in status, `/api/v1/notices`, gate Notices.
- [ ] Older tests rewritten: `SCHEMA_VERSION` pins 33 → 35; `schedule_notice.rs`/`schedule_fire.rs` words (DR-318, DR-323 path); `rule_11_budget_status.rs` 80% line → notice line; route table; `LoopParts` literals gain `project`; `[[test]]` entries in `crates/am-e2e/Cargo.toml`.
- [ ] Code per the Code Map.

**Acceptance Criteria:**
- Given the new tests, when run before any `src/` change, then they fail (red run logged); after, they pass with `just check` and `just golden` green.
- Given any path in the codebase, when a cap is raised or a schedule resumed, then the actor is `Actor::Human` and the change is audited with it.

## Implementation Notes

### Tests written first (tester, 2026-12-12)

New files (no `src/` touched): `crates/am-e2e/tests/trust/{rule_11_budget_ask_resolve, rule_11_budget_ask_confirm_token, rule_11_budget_ask_owner_child, rule_11_no_engine_raise_or_resume, rule_11_budget_alert_notice, schedule_pause_resume}.rs`, supports `trust/support/{budget_ask, confirm, owner_child}.rs` (each header pins the API), `crates/am-app/tests/{schedules_cli, gate_budget_ask}.rs`, `crates/am-store/tests/notice_kinds_migration.rs`. Rewritten: SCHEMA_VERSION pins 33 → 35 (10 am-store files); `engine/support/schedule.rs` + `schedule_fire.rs` `LoopParts { project }` (rig: `PROJECT_FOLDER`); `schedule_notice.rs` (DR-323: `agentic validate <real folder>`, no `<project folder>`); `schedule_interrupted.rs` and `schedule_fire.rs` (DR-318: "agentic serve" … "stopped first"; `e.resume` contains the command rather than equals it); `rule_11_budget_status.rs` (no 80% line, one `agentic: notice <id>: …80%…` line); `schedule_actor_system.rs::no_writer_command_raises_a_cap` (new command set); `am-server/tests/route_table.rs` (two CLI-class POST schedule routes); six `[[test]]` entries in `crates/am-e2e/Cargo.toml`.

Test-API choices the coder follows (beyond the Code Map): `am_app::cli::SchedulesContext { places, identity, terminal, clock }` + `schedules_with(args, ctx, out, err) -> i32` (old `schedules` stays for `list`); `Reader::budget_raises()` → `BudgetRaiseRow { id, item_id, run_id, scope: CapScope, scope_key, period, cap_micro, raised_to_micro, currency, raised_by, created_at }`; `api.refused` args `{method, route, code}`; resume/list words contain "agentic serve" and "stopped first"; gate shows "Raise it once in the app" + file + key, and `l` = Leave stopped; 0035 SQL contains `DROP TABLE notices;` (the count-mismatch test injects a lost row before it); the 80% notice's title contains "80%", title/body name "seat week", the period and `EUR <units>` amounts, never the seat/workflow id (detail only).

### Red run

`cd /Users/hiteshmamgain/Developer/agentic-manager && export CARGO_TARGET_DIR=~/cargo-target/agentic-manager && cargo nextest run -p am-e2e -E 'binary(/rule_11_budget/) | binary(/rule_11_no_engine/) | binary(/schedule_/)' --no-fail-fast` — does not compile, every error a missing API:

```
error[E0432]: unresolved import `am_store::BudgetRaiseRow`            --> tests/trust/support/budget_ask.rs:47
error[E0599]: no method named `raise_once` found for struct `am_store::Writer`
error[E0599]: no method named `leave_stopped` found for struct `am_store::Writer`
error[E0599]: no method named `budget_raises` found for struct `am_store::Reader`
error[E0599]: no variant ... named `LeaveStopped` / `RaiseOnce` found for enum `am_domain::Decision`
error[E0599]: no variant named `StopAtBudgetAgain` / `OwnerPauseTrigger` / `RecordRefusal` found for enum `WriteCommand`
error[E0425]: cannot find function `pause_trigger` in module `am_engine::scheduler`
error[E0425]: cannot find type `ConfirmIssuedDto` / `ConfirmTokenDto` in crate `am_api`
error[E0425]: cannot find value `NOTICE_BUDGET_ALERT` in crate `am_store`
error[E0560]: struct `LoopParts` has no field named `project`        --> tests/engine/support/schedule.rs:181, schedule_fire.rs:86
error: could not compile `am-e2e` (test "rule_11_budget_ask_resolve") due to 35 previous errors
error: could not compile `am-e2e` (test "rule_11_budget_ask_confirm_token" | "rule_11_budget_ask_owner_child" | "rule_11_no_engine_raise_or_resume" | "rule_11_budget_alert_notice" | "schedule_actor_system" | "schedule_notice" | "schedule_fire" | "schedule_words" | "schedule_identity" | "schedule_loop_work" ...)
```

The targets that compile, run alone (`cargo nextest run -p am-e2e --test schedule_pause_resume --test rule_11_budget_status --test trust_targets --no-fail-fast`): 14 run, 10 passed, 4 failed —

```
FAIL schedule_pause_resume the_cli_token_resumes_and_pauses_one_schedule_as_the_person   (left == right: HTTP/1.1 404 Not Found)
FAIL schedule_pause_resume a_session_resumes_a_schedule_paused_at_its_budget            (HTTP/1.1 404 Not Found)
FAIL schedule_pause_resume the_schedule_routes_refuse_in_words_and_write_nothing         (names the config to fix first: {"code":"not-found",...})
FAIL rule_11_budget_status status_prints_each_cap_and_each_alert_from_the_ledger          (rule_11_budget_status.rs:207: the "agentic: budget at 80%" line is still printed)
```

`cargo nextest run -p am-app --test schedules_cli --test gate_budget_ask`: does not compile — `E0432 unresolved imports am_app::cli::SchedulesContext, am_app::cli::schedules_with`; `E0599 no variant LeaveStopped for am_domain::Decision`; `E0599 no method budget_raises for Reader`.

`cargo nextest run -p am-store --test notice_kinds_migration`: does not compile — `E0425 cannot find value NOTICE_BUDGET_ALERT in crate am_store`. The SCHEMA_VERSION pins (`cargo nextest run -p am-store --test document_hold --test offered_tools --test call_tries --test fanout_store --test capability_probes --test handoff_store --test question_answer --test review_shown --test today_slot --test review_store`): 199 run, 12 failed (`schema_is_version_*`, `migration_00{27,28,29,30}_*`: 33 ≠ 35).

`cargo nextest run -p am-server --test route_table`: 4 run, 1 failed — `the_table_holds_exactly_the_shipped_routes` (route_table.rs:201, the two schedule routes are missing).

### Implementation (coder, 2026-12-12)

**Decisions**
- Raise once is stored in a new append-only table, `budget_raises` (0034). `check_scopes` takes `max(cap, MAX(raised_to_micro))` for each non-call scope, key, period and currency, so a raise holds for the whole scope and period (owner Q3).
- Whether a breach could not be checked is read from the `budget.breached` audit args (`unchecked`), because `budget_breaches` has no such column. A breach that could not be checked is never raised.
- A Raise once must be:
  - greater than the cap;
  - at least the largest `spend + reservation` across the item's breaches, so it admits the stopped call (owner Q2; there is no upper bound);
  - refused on the call scope only (until 4.31); a step-scope raise is allowed and ends with its run (review round 1 correction of this note).
- A second breach after a raise goes through `WriteCommand::StopAtBudgetAgain` (System only):
  - The attempt fails and a Failure item is created ("stopped again ..."). No second Budget ask is made (owner Q1).
  - `budget.breached` is audited with `again: true`, targeting the first breach id. No second breach row is written.
  - Triggers are paused again. A branch's second breach also gets a Failure item.
- `WriteCommand::OwnerPauseTrigger` (Human only) moves a trigger from `active` to `paused:owner` and audits `trigger.paused {"reason":"owner"}`. The SQL uses the literal `'active'`, so the source scan still sees one resume writer.
- am-engine `scheduler` gains `pause_trigger` / `resume_trigger` plus `*_with(reader, writer, ...)` variants, because am-server holds a Reader and Writer, not a Store. The module never names `Actor::Human`; the writer alone refuses other actors (schedule_actor_system scan).
- The confirm-token registry (`am-server/src/confirm.rs`) lives in `Shared`, not `Auth`:
  - It is keyed by session id and WebSocket connection, and holds at most 16 pending tokens per session.
  - A token is 32 random bytes in hex, compared in constant time, valid for 120 s and single use.
  - It is consumed on any presentation that matches its value; leave_stopped with a token burns it.
  - The private frame is `{"kind":"confirm.token","data":...}`. It has no seq, is sent only to the asking socket, and is never logged (its Debug output is redacted).
- `api.refused` is audited only for the guard's refusals (Origin, class, CLI token, session, CSRF) on declared state-changing routes. A handler's refusal (bad body, closed item) is not audited, so it still writes nothing, as rule_12/rule_15 expect.
- The 80% alert now raises a `budget_alert` notice (0035 rebuilds `notices` with the third kind, checking the row count). The `agentic status` "budget at 80%" line is removed (owner Q7); the API `alerts` field is kept.
- `agentic gate` on a Budget ask:
  - shows the ask, then "Raise it once in the app, or raise the cap in <file> (`<key>`)" for its breach scope;
  - offers `l` (Leave stopped through `Writer::leave_stopped`) and `s` only.
- `agentic schedules pause|resume <id>` (`SchedulesContext`, `schedules_with`) checks, in order: the terminal, then owner children, then that the project is not held by serve ("`agentic serve` must be stopped first"), then opens the project and calls the engine.
- The pause and resume routes on the server (CliClass) skip the TTY and stdio MCP checks (owner Q6).
- `LoopParts.project` feeds `agentic validate <path>` into the config and schedule notices (DR-323). The resume words and the interrupted-run words say serve must be stopped first (DR-318).

**Files**
- am-domain: `inbox.rs`.
- am-api: `lib.rs`.
- am-store:
  - `budget.rs`, `lib.rs`, `migrations.rs`, `notice.rs`, `schedule.rs`;
  - migrations `0034_budget_raises.sql` and `0035_notice_kinds.sql`.
- am-engine: `run.rs`, `resume.rs`, `gate.rs`, `scheduler.rs`.
- am-server:
  - new: `confirm.rs`;
  - changed: `envelope.rs`, `state.rs`, `guard.rs`, `events.rs`, `routes.rs`, `inbox.rs`, `runs.rs`, `lib.rs`.
- am-app: `cli.rs`, `gate.rs`, `budgets.rs`, `main.rs`.
- Older tests adjusted:
  - `am-store/tests/inbox_resolve.rs`: Decision::ALL now has 7 variants, and BudgetAsk now allows two decisions.
  - `am-e2e/tests/trust/rule_15_inbox.rs`: new ResolveBody fields.
  - `rule_15_inbox_question.rs` and `rule_15_inbox_fan_in.rs`: their `unchanged` helper ignores `api.refused` rows, which the guard now audits.
  - `am-store/tests/notice_kinds_migration.rs`: one `#[allow(clippy::type_complexity)]`.

**Surprises and open test disagreements** (these 4 tests were left failing and were not changed)
1. `rule_11_budget_ask_resolve.rs:110` expects the *run* row to be `waiting_human`. The run row stays `running` while a step waits (run.rs; fanout_join.rs:332 expects `running`). The step is `waiting_human`, as the plan says.
2. `am-app/tests/schedules_cli.rs::refusals_in_words_change_nothing` calls `with_schedule` three times on the same `hello#0`. `SyncTrigger` keeps one row per workflow and index (4.1), so the 2nd and 3rd ids never exist ("there is no trigger"). With distinct indices it passes; that was checked on a scratch edit, which was then reverted.
3. `rule_11_budget_ask_owner_child.rs:105` expects the child's env keys to be exactly HOME, PATH and the marker. macOS adds `__CF_USER_TEXT_ENCODING` to every exec'd process even after `env_clear`. With that key ignored the test passes (checked on a scratch edit, then reverted).
4. Story 4.1's `schedule_identity::an_unparsable_cron_pauses_its_row_invalid_config_and_only_a_person_resumes_it`:
   - It resumes a `paused:invalid-config` row once the config is valid again.
   - The plan (owner Q5) refuses that resume, and 4.1 keeps the row `paused:invalid-config` after a fix (no auto-resume). Together they leave a fixed schedule that nothing can resume.
   - This needs an owner or REPLAN decision. Options: the loop moves a fixed row to `paused:owner`, or a resume is allowed once the stored cron is valid.

### Manager fixes after phase 2 (2026-12-12)
- `rule_11_budget_ask_resolve`: the run row is expected `running` while its step waits (run.rs's design; `fanout_join.rs` expects it); the step's `waiting_human` assertion is unchanged.
- `schedules_cli::refusals_in_words_change_nothing`: each synced schedule takes its own index (one trigger row per workflow and index, story 4.1), so the 2nd and 3rd ids exist.
- `rule_11_budget_ask_owner_child`: macOS adds `__CF_USER_TEXT_ENCODING` to every launched process even after `env_clear` (no path or secret); it is ignored, and both key lists are sorted.
- Owner Q5 dropped (plan correction to binding merged behaviour): story 4.1's `schedule_identity` test resumes a `paused:invalid-config` schedule after a fix, and the loop never resumes one itself, so refusing that resume would leave a fixed schedule paused forever. The refusal is removed from `resume_trigger_with`; the two new refusal cases for it are removed from `schedules_cli.rs` and `schedule_pause_resume.rs`. A still-invalid config re-pauses the schedule at the loop's next tick.
- `api.refused` is audited for the guard's own refusals only (the coder's narrowing): the fixture child's attempts (CLI token on a UI route, no session) are all guard refusals and are audited.

## Plan Change Log
- 2026-12-12 (manager): owner question (5) withdrawn; resuming a `paused:invalid-config` schedule is allowed as story 4.1 built it (see Manager fixes after phase 2).

## Review Triage Log

### 2026-12-12 — Review pass (round 1, quick lens, Opus)
- verdicts: 7 findings — high 0, medium 5, low 2, false 0, maybe-false 0
- findings:
  - `[medium]` `[patch]` The CLI token (readable by any program running as the owner) could resume a `paused:budget` schedule over `POST /api/v1/schedules/{id}/resume`, recorded as the person. Fixed: a CLI-token resume of a `paused:budget` schedule is refused 409 in words, nothing written; a session still resumes it (new test). A CLI-token resume of `paused:owner` stays allowed because the ticket makes resume CLI class and a red-run test binds it (owner question).
  - `[medium]` `[patch]` A confirm token presented on a request the guard refuses (CLI token, no session, bad CSRF/Origin) was not consumed. Fixed: the guard reads a refused resolve request's body (64 KiB bound) and burns its `confirmToken`; the no-session branch burns too; the CLI-token test asserts the token is dead afterwards.
  - `[medium]` `[patch]` `resolve_budget` answered 500 after a committed decision when the read-back failed (S6). Fixed: 200 with the item as read before, `applied: false`.
  - `[medium]` `[patch]` DR-323 notices named the raw `--project` argument. Fixed: the loop gets the canonical `root`.
  - `[medium]` `[patch]` The meters (status, `GET /api/v1/budgets`) ignored a Raise once. Fixed: `budget_lines` takes the same `raised_cap` max; a test asserts the raised cap shows.
  - `[low]` `[patch]` The Implementation Notes said a step-scope raise is refused; the code refuses only the call scope (as the intent says). Fixed: the note.
  - `[low]` `[reject]` Raise once does not run the Review path's pin check. Moving attempts to `running` spends nothing; the run goes on only through `agentic resume`, which checks the pin before any call.

### 2026-12-12 — Review pass (round 2, quick lens, Opus; last round)
- verdicts: 6 findings — high 0, medium 2, low 4, false 0, maybe-false 0
- findings:
  - `[low]` `[patch]` A `confirmToken` in a body that fails `ResolveBody` parsing was not burned. Fixed: the raw JSON's `confirmToken` is burned before `bad_request`.
  - `[low]` `[reject]` A refused body over 64 KiB burns nothing. The request is refused either way and the token only works for its own session on its own live socket within 2 minutes; parsing an unbounded body in the guard adds risk for no gain.
  - `[low]` `[patch]` The CLI-token `paused:budget` refusal named `agentic schedules resume`, which refuses while `agentic serve` holds the project (DR-318), and overstated the rule. Fixed: the words.
  - `[low]` `[defer]` The `paused:budget` check of a CLI-token resume reads before the write, so a narrow race (a breach between the read and the write) could let it through. Carrying the caller's sign-in into `ResumeTrigger` adds a parameter for a window not shown reachable in use.
  - `[medium]` `[patch]` Every Host/Origin refusal became an `api.refused` transaction, so any web page could flood the audit log. Fixed: Host/Origin refusals are logged with tracing only; the authentication refusals (CLI token, session, CSRF, class) are still audited.
  - `[medium]` `[patch]` A shared Budget ask's minimum raise admitted only one waiting branch's call, so the others hit the second-breach stop. Fixed: the minimum is the largest breach spend plus the sum of the waiting breaches' reservations; refusal words say so; one assertion added.

## Design Notes

- Raise once amount: EXPERIENCE.md's "Raise to ₹X once…" means the person names the new cap; the plan requires it to admit the stopped call and to exceed the cap (conservative; never a default amount).
- A raise is keyed by the breach's (scope, key, period), so any later call in that scope and period sees it (for run/step scopes only that run). The 80% alert row is unique per (scope, key, period), so no second alert of the raised cap is recorded (owner question).
- Second breach after a raise fails the attempt because `inbox_items` is UNIQUE(step_run_id, kind) and `budget_breaches.step_run_id` is UNIQUE; a second ask would need a rebuild the owner did not approve.
- The CLI cannot reach the server (am-net refuses the app's own port; no HTTP client in am-app), so CLI decisions keep `agentic gate`'s rule (serve must be stopped) and DR-318 is settled by words.
- Owner questions (PR body; conservative behaviour built): (1) second breach after Raise once fails the attempt rather than asking again; (2) Raise once amount must admit the stopped call, no upper bound; (3) raise holds for the whole scope/period (all runs in that week/month), not one call; (4) Raise once on the call scope refused until 4.31; (5) resuming a `paused:invalid-config` schedule refused; (6) the CLI-token pause/resume routes do not check TTY or stdio MCP (9.6 adds the latter); (7) 80% status line removed in favour of the notice, API `alerts` kept; (8) no second 80% alert after a raise in the same period.

## Verification

**Commands:**
- `cd /Users/hiteshmamgain/Developer/agentic-manager && export CARGO_TARGET_DIR=~/cargo-target/agentic-manager && cargo nextest run -p am-e2e -E 'binary(/rule_11_budget/) | binary(/rule_11_no_engine/) | binary(/schedule_/)'` -- expected: all pass
- `cd /Users/hiteshmamgain/Developer/agentic-manager && export CARGO_TARGET_DIR=~/cargo-target/agentic-manager && cargo nextest run -p am-app --test schedules_cli --test gate_budget_ask && cargo nextest run -p am-store --test notice_kinds_migration` -- expected: all pass
- `cd /Users/hiteshmamgain/Developer/agentic-manager && export CARGO_TARGET_DIR=~/cargo-target/agentic-manager && just check` -- expected: green
- `cd /Users/hiteshmamgain/Developer/agentic-manager && export CARGO_TARGET_DIR=~/cargo-target/agentic-manager && just golden` -- expected: green

## Auto Run Result

- Built story 4.3. Two Human-only answers to a Budget ask. Leave stopped leaves the step waiting and the schedules paused. Raise once is a period-scoped raise in the new `budget_raises` table (migration 0034); the cap check and the meters use `max(config cap, raise)`. Raise once runs only through the UI-class two-call exchange, whose confirm token is sent only on the asking session's live WebSocket (new `crates/am-server/src/confirm.rs`). A second breach after a raise fails the attempt and spends nothing (`StopAtBudgetAgain`).
- New commands and routes: `agentic schedules pause|resume <id>` (TTY only, with the owner-child and serve-held refusals) and `POST /api/v1/schedules/{id}/pause|resume`. `agentic gate` offers Leave stopped and says where to raise a cap.
- 80% alerts: each alert raises a `budget_alert` notice. Migration 0035 rebuilds `notices` in one transaction and aborts if the row count changes.
- Register rows: DR-318 (settled by words) and DR-323 (settled with the real path).
- Refused state-changing requests are audited as `api.refused`; Host and Origin refusals are logged only.
- Files: am-domain `inbox.rs`; am-store `budget.rs`, `lib.rs`, `notice.rs`, `schedule.rs`, `migrations.rs`, migrations 0034 and 0035; am-engine `run.rs`, `resume.rs`, `gate.rs`, `scheduler.rs`; am-server `confirm.rs` (new), `guard.rs`, `inbox.rs`, `events.rs`, `envelope.rs`, `routes.rs`, `runs.rs`, `state.rs`, `lib.rs`; am-api DTOs; am-app `cli.rs`, `gate.rs`, `budgets.rs`, `main.rs`; tests as listed in the Red run and the Tasks.
- Review round 1: 5 medium and 1 low patched, 1 low rejected.
- Review round 2 (the last): 2 medium and 2 low patched, 1 low rejected, 1 low deferred (the CLI-token `paused:budget` check sits outside the write).
- Size: about 2,140 code lines (src and migrations, including about 60 unit-test lines in `confirm.rs`). Tests add about 3,850 lines.
- Verification: `just check` (3,596 passed after round 1, rerun after round 2) and `just golden` (17/17) are green.
- followup_review_recommended: false. The owner's two-round limit is reached, and round 2 patched no high.
- Residual risks: owner questions (1)-(4) and (6)-(8) in the Design Notes are open, plus a CLI-token resume of a `paused:owner` schedule (allowed by the ticket's CLI class until 9.6).

## CI fix (Linux), 2026-12-12

- Linux CI failed `rule_11_budget_ask_owner_child` because the child's descriptors were `[0, 1, 2, 3, 142]`. There were two causes:
  - (1) **A real leak in the harness's spawn.** A descriptor the test process inherited without close-on-exec (from the CI runner or a jobserver) passed on to the child. Rust's own descriptors are close-on-exec, so this only shows up with an inherited one.
  - (2) **A test artefact.** `open_fds` dropped the *highest* number as the listing's own descriptor. That holds on macOS, but on Linux the listing (`/proc/self/fd`) takes the lowest free number (3).
- **Red run on macOS:** `/bin/sh -c 'exec 7</dev/null; exec cargo nextest run -p am-e2e --test rule_11_budget_ask_owner_child'` failed with `left: [0, 1, 2, 3]`, `right: [0, 1, 2]` (fd 7 had been inherited).
- **Fix 1:** `run_child` now starts the child through `/bin/bash -c`. Bash closes every descriptor above 2 that it holds, then runs `exec /usr/bin/env -i PATH HOME <marker> <test binary> …`. It is bash and not `/bin/sh` because dash takes only one-digit descriptors in a redirection.
- **Fix 2:** `open_fds` excludes the listing's own descriptor by number, found by opening and closing a probe first.
- **Result:** the same command with inherited fds 7, 9 and 142 now passes, and so does the plain run. No assertion changed: the child must still see exactly 0, 1 and 2, and exactly PATH, HOME and the marker.
- **For epic 9 (product code):** `am-mcp`'s stdio spawn has the same property: a non-close-on-exec descriptor the app inherited would reach an MCP server.

## CI fix 2: product launcher (owner ruling, 2026-12-12)

- **Ruling:** treat fd 142 as a real leak and fix it in product code. Every owner child must start with descriptors 0 to 2 only, on Linux and macOS, and any other platform must refuse in words. The only exclusion a test may make is the listing's own descriptor. The repro must stay as a permanent test.
- **Plan:**
  - `am-mcp` gets `EXEC_CLEAN`, a `Launcher` and `stdio_command`. A stdio server is started as `<launcher> __exec-clean <command> <args>`, and `spawn_stdio` uses that command.
  - `am-app` gets `exec_clean`, which runs in `agentic`'s `main` before the async runtime starts. It lists `/proc/self/fd` on Linux or `/dev/fd` on macOS and closes every descriptor above 2 with nix's safe `close` (`term` feature only, no new feature or dependency). It then lists again: anything above 2 other than its own listing (3) is a refusal, and the program is not started. Only then does it `exec` the program.
  - The constraints rule out the owner's other suggestions. Unsafe code is forbidden, so there is no `close_range`. nix does not wrap `POSIX_SPAWN_CLOEXEC_DEFAULT` in the allowed features. Getting the soft limit would need nix's `resource` feature, which the Stack does not allow. So the fallback when the listing cannot be read is to refuse, not to loop up to the limit.
  - The owner-child harness (am-e2e) starts its child through the same `stdio_command` and `am_app::exec_clean::run`, with the test binary as the launcher. The bash step is removed.
- **Permanent repro:** `crates/am-app/tests/exec_clean_cli.rs` opens a pseudo-terminal pair in the test process. `openpty` descriptors are not close-on-exec, so they are inherited like the CI runner's fd 142. The test then runs the real `agentic` through `am_mcp::stdio_command` on `/bin/ls <fd dir>`. It must list exactly 0, 1, 2 and the listing's own 3.

### Red run (CI fix 2, 2026-12-12)

- The tests were written first. They are `crates/am-app/tests/exec_clean_cli.rs` (the planted-pty repro and a launcher-without-a-program test), and the owner-child harness and the c5 spike now start their child through `am_mcp::stdio_command` and `am_app::exec_clean::run`.
- `cargo nextest run -p am-app --test exec_clean_cli` fails to compile:
  - `E0425` cannot find value `EXEC_CLEAN` in `am_mcp`;
  - `E0432` unresolved imports `am_mcp::Launcher` and `am_mcp::stdio_command`;
  - `E0560` `StdioSpec` has no field `launcher`.
- The product binary does the same: `bash -c 'exec 7</dev/null; agentic __exec-clean /bin/ls /dev/fd'` prints the usage line and exits 2. No launcher exists, so nothing closes fd 7.
- **Behavioural red (stub launcher, 2026-12-12).** The am-mcp API and the `agentic` dispatch exist, and `close_inherited_descriptors` is a no-op stub. In this run `a_descriptor_the_app_inherited_never_reaches_a_stdio_server` fails:
  ```
  planted [3, 4]
  left: [0, 1, 2, 3, 4, 5, 6]
  right: [0, 1, 2, 3]
  ```
  The planted pty pair reaches `ls`, and so does another descriptor that is not close-on-exec, which the test process inherited from its runner.
- **The test was reworked after the first behavioural red.** macOS `ls` opens two descriptors of its own (fts opens `.` and then the folder), so the child is now the test binary itself. It lists with one descriptor, which is excluded by number with a probe, as in the owner-child harness, and the test asserts exactly `[0, 1, 2]`.
- **Red again** (stub, same run): `left: [0, 1, 2, 3, 4]` (the planted pair is 3 and 4), `right: [0, 1, 2]`.
- **Green** after `close_inherited_descriptors` was implemented: 2/2.
- **Rule 11 under extra inherited fds:** `bash -c 'exec 7</dev/null 142</dev/null; exec cargo nextest run -p am-e2e --test rule_11_budget_ask_owner_child'` passes. Its child now goes through `am_app::exec_clean`, not bash.

### Review (CI fix 2, one fresh Opus pass, 2026-12-12)

- **High:** none.
- **Medium 1 (deferred to epic 9, owner note).** With the launcher, a missing server command surfaces as an rmcp handshake failure, and the launcher's worded refusal goes to the null stderr. Piping stderr without draining it could hang a server, so this waits for epic 9's MCP wiring. No product caller of `spawn_stdio` exists yet; only the live spike uses it.
- **Medium 2 (fixed).** The c5 live spike used a test binary as its launcher, and libtest writes to stdout, which is the JSON-RPC pipe. The spike now uses the built `agentic` binary next to `deps/`, and skips with a reason when it is missing.
- **Low 3 (fixed).** The check now requires exactly `[3]`, plus a `/dev/null` probe that gets 3 back, which proves 3 was the listing's. An empty listing is a refusal.
- **Low 4 (fixed).** `Launcher::this_program` documents that only `agentic` may use it.
- **Low 5 (fixed).** The harness comment notes that the test launcher runs inside libtest.
- **Low 6:** no change; the control assertion already guards against `openpty` ever being close-on-exec.
- **Guard amended (owner question).** Story 3.19's guard `serve_job_control_constraints` refuses any `nix::unistd` item in am-app and am-server. It now lets through exactly the call `nix::unistd::close(`, which is the only safe way to close a descriptor by number under `forbid(unsafe_code)`. The owner's verbatim 3.19 constraints still hold: no `process` feature, and no process or signal function. Every other `nix::unistd` item is still refused. Owner: confirm this exception, or name another place for the close.

## CI fix 3: coverage runtime's environment key (2026-12-12)

- **The failure.** On one Linux coverage-gate run, rule 11's child had the env keys `AM_TEST_OWNER_CHILD`, `HOME`, `PATH` and `__LLVM_PROFILE_RT_INIT_ONCE`.
- **Where the extra key comes from.** LLVM's profile runtime sets it inside the instrumented process. The symbol table shows this: `libprofiler_builtins`' `InstrProfilingFile.o` holds the string and imports `setenv`, in `__llvm_profile_initialize_file`.
- **It is not inherited.** With `__LLVM_PROFILE_RT_INIT_ONCE=from-parent` set in the parent, the test still sees only the three keys, so the spawn's scrub drops it.
- **The change.** The assertion now leaves out exactly that one name, the same way it leaves out macOS's `__CF_USER_TEXT_ENCODING`. Nothing else is loosened. `cargo llvm-cov` is not installed locally.

## Owner answers on PR 145 (2026-12-12)

- **Accepted:** all eight answers, and the `nix::unistd::close` guard exception. Q2 (retype the amount) and Q7 (80% of a raised cap) are register follow-ups and are not built here.
- **Q5 (changed here).** The API refuses every resume made with the CLI token until story 9.6. That covers `paused:owner` too: the refusal is in words, nothing is written, and a terminal Human `agentic schedules resume` and a session's resume still work. The owner decided that the test which resumed `paused:owner` with the CLI token now expects the refusal: `schedule_pause_resume`, test `a_session_resumes_and_the_cli_token_pauses_one_schedule_as_the_person`.
- **Q3 (changed here).** Every place a person is asked to Raise once now says how far the raise reaches:
  - a week or month cap is lifted for all runs of that seat or workflow (or the whole company) until the end of the period's last day, which is named;
  - a run or step cap is lifted for this run only.
  - The words come from one source, `am_store::raise_once_reach`, and are shown in the API confirm step (`ConfirmIssuedDto.words`) and in `agentic gate`'s Budget ask.
- **Q8 (finding only).** The log line for a refused Host or Origin request is **not** rate-limited. `crates/am-server/src/guard.rs`, `record_refusal`, logs one `tracing::info!` line for each refused state-changing request, with no limiter. Per the owner, nothing is built here.

### Red run (owner answers, 2026-12-12)

- `cargo nextest run -p am-store --test raise_once_reach` fails to compile: `E0432` / `E0425`, there is no `am_store::raise_once_reach`.
- `cargo nextest run -p am-e2e --test rule_11_budget_ask_confirm_token` fails to compile: `E0609` (×7), `ConfirmIssuedDto` has no field `words`.
- `schedule_pause_resume a_session_resumes_and_the_cli_token_pauses_one_schedule_as_the_person` FAILs: the CLI token's resume of `paused:owner` answered `HTTP/1.1 200 OK`.
- `gate_budget_ask the_gate_says_where_to_raise_each_scope` FAILs: `Run names "this run only"`.

### Implementation (owner answers, 2026-12-12)

- **Q5:**
  - `am-server` `change_schedule` now refuses every resume made with the CLI token before any write. An unknown id is still a 404. The words name story 9.6, the app, and `agentic schedules resume` on a terminal.
  - The deferred `[low]` race from review round 2 (the `paused:budget` check reading before the write) **is gone**: no CLI-token resume path is left, because the refusal does not depend on the schedule's state.
- **Q3:**
  - `am_store::raise_once_reach` is the single source of the words.
  - `ConfirmIssuedDto` gains `words`, filled by the resolve route from the item's breach.
  - `agentic gate` adds the same sentence under "Raise it once in the app".
- **Green:** `raise_once_reach` 3/3, and `rule_11_budget_ask_confirm_token`, `schedule_pause_resume` and `gate_budget_ask` all pass (22/22 together).
