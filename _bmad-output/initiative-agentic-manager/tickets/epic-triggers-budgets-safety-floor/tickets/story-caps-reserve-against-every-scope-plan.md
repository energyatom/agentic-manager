---
title: 'Caps reserve against every scope'
type: feature
ticket: '2'
created: '2026-12-12'
status: built
baseline_revision: '65b95c2347811dfb5ebbcd812901a47de2dab049'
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
      New caps are parsed through the f64 Fields::micros helper.
    evidence: |-
      Pre-existing helper (fields.rs:263) used by every cap; exact up to ~9e9 units.
    location: >-
      crates/am-config/src/fields.rs:263
    severity: low
  - summary: >-
      Usage above a reservation settles as reported and can pass a cap (owner question 3).
    evidence: |-
      SettleCall and settle_assistant price reported usage; the plan forbids clamping.
    severity: medium
  - summary: >-
      Per-run meters of unfinished runs show current-config caps, not the run's pinned caps.
    evidence: |-
      am-app budgets.rs project_budgets reads current config; the writer checks RunMoney.budgets from the pinned snapshot.
    location: >-
      crates/am-app/src/budgets.rs
    severity: medium
  - summary: >-
      Account test and probe calls make no reservation, so they are never capped.
    evidence: |-
      crates/am-engine/src/probe.rs:248 and crates/am-app/src/accounts.rs:1927 call the provider directly (pre-existing).
    severity: medium
---

<intent-contract>

## Intent

**Problem:** Every model call reserves in the ledger (epic 3), but no cap is checked: a run, a seat, a workflow, the company (and N concurrent fan-out branches between them) can spend past any cap. RULE-11: settled spend never exceeds a cap.

**Approach:** The writer's `ReserveCall` transaction checks the call's reservation (company currency) against every enclosing scope (call, step, run (manual or the lower scheduled cap by the run's origin), seat per run/week/month, workflow week/month, company week); on a breach it writes nothing and the engine pauses the step (`waiting_human`) with one Budget ask naming scope, spend and cap and pauses the affected schedules `paused:budget`; an 80% alert is recorded once per scope and period; an Assistant spend command (no seat, no run) is checked against call and company week; `agentic status` and `GET /api/v1/budgets` show settled + reserved against each cap.

## Boundaries & Constraints

**Always:**
- Money is i64 micro-units of the company currency (`rate.currency`) with the rate snapshot; never floats; never a hard-coded currency.
- Spend in a scope = Σ over its ledger rows of `settled_micro_company` when `state='settled'`, else `reserved_micro_company`. Breach iff spend + this reservation > cap (equal is allowed; a 0-cost local call passes at cap).
- Fail closed: a capped scope holding a row with no company amount or another currency cannot be checked → the call is refused like a breach (`BreachKind::Unchecked`), nothing written.
- The check runs inside the one writer transaction of `ReserveCall` (branches and every try/fallback go through it), before any row is inserted. A refused reservation writes nothing.
- Origin `manual` uses the workflow's `per_run`; every other origin (scheduled, catch-up, triggered, handoff, anything else) uses the lower of `scheduled_per_run` and `per_run` (whichever are set).
- A missing cap (no key) is no cap at that scope. Call and step scopes have no config key in this story: `CallCaps.call`/`.step` exist and are checked by the writer, but am-app fills them `None` (owner question).
- Only `Actor::System`/engine writes breaches, alerts and budget pauses; nothing here raises a cap, resolves a Budget ask or resumes a schedule (story 4.3).
- Every new config field's doc comment says raising it is privilege-widening for story 4.17's classifier (`is_widening` does not exist yet).

**Never:** no new dependency; no float money; no edit of tickets, epic files, `docs/deferred-register.md` or architecture; no data deleted or rewritten (migration 0033 is additive only); no department vocabulary in `crates/` or `web/src`; no chain scope (`max_chain_spend` is story 4.15); no Budget-ask resolution, Raise once or schedule resume (4.3); no clamping of a settlement (usage above a reservation settles as reported, owner question).

## I/O & Edge-Case Matrix

| Scenario | Input / State | Expected Output / Behavior | Error Handling |
|----------|--------------|---------------------------|----------------|
| Under every cap | caps set, spend+R ≤ each | reserved as before; call made | none |
| Exactly at cap | spend+R = cap | reserved | none |
| Each scope breach (9 scopes) | spend+R > that scope's cap | `StoreError::OverCap(CapBreach{scope,…})`; no `model_calls`/`ledger` row | engine pauses step `waiting_human` + one BudgetAsk; FakeLlm gets no request |
| Scheduled vs manual | same spend, scheduled cap < spend+R ≤ manual cap | scheduled run pauses; manual run continues | — |
| Schedule pause | workflow with an `active` trigger breaches run/step/call/workflow scope | that trigger `paused:budget`, audited `trigger.paused` reason budget; `paused:owner` triggers untouched | — |
| Seat / company breach | seat scope / company week | triggers of every workflow using the seat / all active triggers → `paused:budget` | — |
| 80% alert | spend+R ≥ 80% of a cap (not call scope) | one `budget_alerts` row per (scope, key, period); never repeated in that period; a new week gives a new one | — |
| Uncheckable | capped scope has a row in another currency or NULL company amount | refused, `BreachKind::Unchecked` | engine pauses as a breach |
| Branches | 3 branches each reserving 40% of the run cap | third reservation refused; only its branch `waiting_human`; one BudgetAsk for the run (a second breaching branch links via `budget_breaches`, no 2nd item); other two finish; run waits; settled ≤ cap | 50 seeded interleavings, never jointly past a shared scope |
| Tries/fallback (DR-240) | retry or fallback try would pass step/run cap | that try is not made; step pauses; no further try | — |
| Review call (DR-265) | reviewer seat or sending run/workflow cap | checked like any call of the review step's seat | review step pauses `waiting_human` |
| Hand-off run (DR-257) | run with origin handoff | its own workflow's caps, lower (scheduled) run cap | — |
| Assistant | `ReserveAssistantCall` | counts toward company week; refused past call cap or company week, nothing written | `OverCap`, no Inbox item |
| Status/API | caps + ledger | `agentic status` cap lines; `GET /api/v1/budgets` same numbers | config unreadable → status prints a line saying so, API refuses in words |

</intent-contract>

## Code Map

- `crates/am-config/src/entities.rs:334` `Budget` (seat: `per_run`, `per_week`) -- add `per_month`. `Company` -- add `budget: Option<CompanyBudget { per_week: Option<i64> }>`. `Caps` (workflow) unchanged.
- `crates/am-config/src/kinds.rs:2367` seat budget parse (`b.allow`, `b.micros`) -- add `per_month`; company.yaml parse (find where `max_chain_depth` is read) -- add `budget: { per_week }`; allowed keys lists (`kinds.rs:111` area) as needed.
- `templates/samples/company-a/company.yaml` -- add `budget:\n  per_week: 600` and drop "waits for a company caps setting" from its description (DR-014). If the golden snapshot changes, re-pin deliberately and say why in Implementation Notes.
- `crates/am-domain/src/week.rs` -- add `pub fn budget_month(at: Timestamp, tz: &TimeZone) -> String` (`YYYY-MM`, company time). `crates/am-domain/src/money.rs` -- add `pub fn units(micro: i64) -> String` (spend.rs's `amount` rule: up to six decimals, trimmed, `0`); `crates/am-app/src/spend.rs:130` may reuse it.
- `crates/am-store/migrations/0033_budgets.sql` (new) -- `ALTER TABLE ledger ADD COLUMN month TEXT` + trigger forbidding a change of `month`; indexes `ledger(week)`, `ledger(month)`; tables `budget_breaches` (id, run_id, step_run_id UNIQUE, item_id → inbox_items, scope, scope_key, period, spend_micro, reservation_micro, cap_micro, currency, created_at), `budget_alerts` (id, scope, scope_key, period, spend_micro, cap_micro, currency, run_id NULL, created_at, UNIQUE(scope, scope_key, period)), `assistant_spend` (the ledger's money/terms columns, week, month, state reserved|settled, input/output tokens, created_at, settled_at; no-delete and settles-once triggers, as 0013's). Register in `crates/am-store/src/migrations.rs`.
- `crates/am-store/src/budget.rs` (new) -- public types and the check, used by the writer and the reader alike (one SQL, AD-9 "meters and caps from the same numbers"):
  - `pub enum CapScope { Call, Step, Run, SeatRun, SeatWeek, SeatMonth, WorkflowWeek, WorkflowMonth, CompanyWeek }` with `as_str()` = `call|step|run|seat_run|seat_week|seat_month|workflow_week|workflow_month|company_week` and `words()` ("call", "step", "run", "seat per run", "seat week", "seat month", "workflow week", "workflow month", "company week").
  - `pub struct CallCaps { pub month: String, pub call, step, run, scheduled_run, seat_run, seat_week, seat_month, workflow_week, workflow_month, company_week: Option<i64>, pub seat_workflows: Vec<String> }` + `CallCaps::none(month)`.
  - `pub enum BreachKind { Over, Unchecked(String) }`; `pub struct CapBreach { pub scope: CapScope, pub scope_key: String, pub period: String, pub spend_micro: i64, pub reservation_micro: i64, pub cap_micro: i64, pub currency: String, pub kind: BreachKind, pub workflows: Vec<String> /* whose schedules pause; empty = all for company */ }`.
  - Keys: step → `<run>/<step_key>[/<branch>]` period run id (all attempts of that step/branch); run → run id/run id; seat_run → seat/run id; seat_week|month → seat/week|month; workflow_week|month → workflow/week|month; company_week → ""/week; call → ""/"". Seat from `step_runs.seat` (via `model_calls`), workflow and origin from `runs`; never from the caller. Ledger rows with NULL `month` (pre-0033) count toward a month whose span overlaps their `week` (week start within 6 days before the month's first day or inside the month): over-counting is the safe side.
  - `pub struct Budgets { pub company_week: Option<i64>, pub workflows: BTreeMap<String, WorkflowCaps{per_run, scheduled_per_run, per_week, per_month}>, pub seats: BTreeMap<String, SeatCaps{per_run, per_week, per_month, workflows: Vec<String>}> }` (Default = no caps); `Budgets::call_caps(&self, workflow, seat, month) -> CallCaps`.
  - `pub struct BudgetLine { scope: CapScope, key, period, currency, settled_micro, reserved_micro, cap_micro }`; `pub struct BudgetAlert { scope, key, period, spend_micro, cap_micro, currency, created_at }`.
  - `Reader::budget_lines(&Budgets, currency, week, month) -> Vec<BudgetLine>` (company week, each capped workflow week/month, each capped seat week/month, and for each unfinished run its run cap (by origin) and its seats' per-run caps); `Reader::budget_alerts()`; `Reader::budget_breaches(run_id)`.
- `crates/am-store/src/lib.rs:447` `WriteCommand::ReserveCall` -- add `caps: CallCaps`; handler at `lib.rs:2192`: compute the money (`am_domain::money::cost`) first, check every capped scope, on breach return `StoreError::OverCap(Box<CapBreach>)` (new variant, message "refused: … would pass its … cap …; nothing was written"); else insert as now with `month`, then record 80% alerts (`budget.alerted` audit). `crates/am-store/src/ledger.rs` `Reservation`/`reserve` gain `month`.
  - New `WriteCommand::PauseForBudget { step_run_id, breach: CapBreach, item: NewInboxItem }`: step `running → waiting_human` (AD-8 edge); if an open BudgetAsk of the same run already holds a breach with the same (scope, scope_key, period), link this step to that item in `budget_breaches` and create no item; else create the item (kind `BudgetAsk`) and the breach row; pause every `active` trigger of the breach's workflows (all for company_week) to `paused:budget`, audited `trigger.paused` `{"reason":"budget"}`. Follow `overflow::pause` (`crates/am-store/src/overflow.rs:113`).
  - New `ReserveAssistantCall { call_id, price, rate, counted_input_tokens, max_output_tokens, week, month, call_cap: Option<i64>, company_week: Option<i64> }` and `SettleAssistantCall { call_id, usage: Option<Usage> }` on `assistant_spend` (missing usage settles at the reservation); company-week spend = ledger + assistant_spend of that week.
- `crates/am-store/src/fanout.rs` `unfinished` (and `join_of` counts) -- a branch `waiting_human` (only a budget pause puts a branch there) counts as unfinished, and a join may cancel it.
- `crates/am-store/src/schedule.rs` -- add const `PAUSED_BUDGET = "paused:budget"`; the loop fires only `active` (unchanged).
- `crates/am-engine/src/run.rs:338` `RunMoney` -- add `pub budgets: am_store::Budgets` (re-export the budget types from am-engine). `run.rs:3893` `reservation()` -- pass `caps: self.plan.money.budgets.call_caps(&self.plan.workflow, &step.seat, budget_month(clock.now(), tz))`. `run.rs:4150` the reserve `exec` in `try_chain`: on `Err(StoreError::OverCap(b))` close any pending try, drop the slot, `pass.record(Answer::Cancelled)`-equivalent, and return `Tried::Ended(self.budget_pause(step,row,&b,&turn,progress)?)`: a stop first (no item after a stop); build the BudgetAsk (title `Step <key> stopped at its budget`; body names `<scope words> cap`, `<CUR> <units(cap)>`, `<CUR> <units(spend)>` already settled or reserved, the reservation, "Nothing was called", and that its schedules are paused (budget)); `PauseForBudget`; `StepEnd::Waiting`. Branches and review steps pause the same way (no special case).
- `crates/am-engine/src/journal.rs:210` spike -- `caps: CallCaps::none(month)`.
- `crates/am-engine/src/fanout.rs:640` -- a branch's `StepEnd::Waiting` is no error: the branch stays `waiting_human`; counts at `fanout.rs:470` treat a `WaitingHuman` branch as unfinished but never start it; when no future runs and the decision is Wait and every unfinished branch waits, return `StepEnd::Waiting` (the scheduler's due-join, DR-252, decides at the deadline).
- `crates/am-app/src/prices.rs:175` `run_money` -- fill `budgets` from the snapshot: company `budget.per_week`, every workflow's `caps`, every seat's `budget` plus the workflows that use the seat (step `seat`, fan-out `seats`, hand-off `review.seat`). `crates/am-app/src/spike.rs:84` -- `Budgets::default()`.
- `crates/am-app/src/run.rs:2552` `status` -- after the spend section, load the project config read-only (as `run` does) and print one line per `budget_lines` entry and per alert (format below); a config that does not load prints `agentic: caps: cannot read the project's config: <why>` and exit stays 0.
- `crates/am-server/src/routes.rs:128` -- add `Route::read("/api/v1/budgets", CliClass, runs::budgets)`; `crates/am-server/src/state.rs` -- `AppStateBuilder::budget_source(Arc<dyn BudgetSource>)` where `pub trait BudgetSource: Send + Sync { fn budgets(&self) -> Result<(Budgets, String /*currency*/, String /*week*/, String /*month*/), String>; }` (am-app implements it over the project's current config and the clock; without one the route refuses in words). `crates/am-api/src/lib.rs` -- `BudgetsDto { caps: Vec<BudgetLineDto>, alerts: Vec<BudgetAlertDto> }` (camelCase: scope, key, period, currency, settledMicro, reservedMicro, capMicro; alerts: scope, key, period, currency, spendMicro, capMicro, createdAt), ts-rs; run `cargo xtask gen-types` (never hand-edit `web/src/api/generated/`). Wire in am-app's serve where `run_driver` is set.

## Tasks & Acceptance

**Execution:**
- [ ] `crates/am-e2e/tests/trust/rule_11_budget_scopes.rs` -- store-level, one test per scope: breach refused naming scope, spend, cap, nothing written; equal-to-cap passes; uncheckable refused; origin picks manual vs lower cap.
- [ ] `crates/am-e2e/tests/trust/rule_11_budget_property.rs` -- seeded PRNG (no new crate), ≥ 40 FakeLlm runs with random caps at every scope and random usage ≤ each reservation: after each, settled per scope ≤ its cap.
- [ ] `crates/am-e2e/tests/trust/rule_11_budget_breach.rs` -- engine: breaching call not made (FakeLlm request count), BudgetAsk names scope/spend/cap, active schedule `paused:budget`, scheduled run stops at its lower cap while manual continues, 80% alert once per scope and period.
- [ ] `crates/am-e2e/tests/trust/rule_11_budget_assistant.rs` -- Assistant spend counts toward company week and is refused past it (and past a call cap), nothing written.
- [ ] `crates/am-e2e/tests/trust/rule_11_budget_branches.rs` -- 3 branches × 40% of run cap on the Company A F1 fan-out shape (3 seats, quorum 3, ask) with the fan-out rig; plus 50 seeded interleavings under FakeClock (tokio paused time, random FakeLlm delays): no shared scope ever jointly passed.
- [ ] `crates/am-e2e/tests/trust/rule_11_budget_tries.rs` -- DR-240 retries, fallbacks and a person's branch Retry; DR-265 review call; DR-257 hand-off run's own workflow caps.
- [ ] `crates/am-e2e/tests/trust/rule_11_budget_status.rs` -- `agentic status` cap lines and `GET /api/v1/budgets` agree with the ledger.
- [ ] `crates/am-e2e/Cargo.toml` -- one `[[test]]` per new trust file (`trust_targets_listed`).
- [ ] `crates/am-config/tests/` -- seat `per_month` and company `budget.per_week` parse; unknown key refused.
- [ ] Code per the Code Map.

**Acceptance Criteria:**
- Given the RULE-11 suite above, when run before the code, then it fails (red run logged); after, it passes with `just check` and `just golden` green.
- Given any scope's cap, when a run's calls settle, then settled spend at that scope never exceeds it (usage ≤ reservation).
- Given caps and ledger rows, when `agentic status` runs, then it prints, per cap: `agentic: cap <scope words>[ <key>] <period>: <CUR> <units(settled+reserved)> of <units(cap)> (settled <units> + reserved <units>)`; per alert: `agentic: budget at 80%: <scope words>[ <key>] <period>: <CUR> <units(spend)> of <units(cap)>`.

## Implementation Notes

### Red run (tester, 2026-12-12)

Tests written before any `src/` change (none was touched):
- New: `crates/am-e2e/tests/trust/rule_11_budget_{scopes,property,breach,assistant,branches,tries,status}.rs`, rigs `crates/am-e2e/tests/trust/support/budget.rs` (store rig; its header pins the test-facing API) and `support/budget_run.rs` (engine helpers), seven `[[test]]` entries in `crates/am-e2e/Cargo.toml`, `crates/am-config/tests/budgets.rs`.
- Rewritten older tests (API change only): every `WriteCommand::ReserveCall { .. }` literal outside `src/` gains `caps: am_store::CallCaps::none("2026-11".to_string())` (am-store tests, am-app `gate_cli`/`status_spend`, am-e2e `rule_16_audit_log`, `taint_at_rest`, `rule_15_inbox`, `support/route_redaction.rs`, `cost_ledger`, `handoff_gate_resolve`); every `RunMoney { .. }` literal gains `budgets: Default::default()` (am-engine tests, am-e2e `support/{mod,resume,lineage}.rs`, `cost_ledger`, `rule_12_leak_scan`, `taint_trusted_input_sources`).
- API names the tests pin beyond the Code Map (tester's choice): `CallCaps::none(String)`; `Budgets::call_caps(&self, &str, &str, String)`; `Reader::budget_lines(&Budgets, &str, &str, &str)`; `Reader::budget_breaches(&str) -> Vec<BudgetBreachRow>` (fields as the table's columns); `CapBreach`, `BudgetLine`, `BudgetAlert`, `CapScope` derive `Debug, Clone, PartialEq` (`CapScope` also `Copy, Eq`); all types re-exported from `am_store`; `am_api::{BudgetsDto, BudgetLineDto, BudgetAlertDto}` derive `Deserialize` with `scope` as `CapScope::as_str()`.

Command:
`cd /Users/hiteshmamgain/Developer/agentic-manager && export CARGO_TARGET_DIR=~/cargo-target/agentic-manager && cargo nextest run -p am-e2e -E 'binary(/rule_11_budget/)'` -- exit 101, does not compile:

```text
error[E0560]: struct `RunMoney` has no field named `budgets`
   --> crates/am-e2e/tests/engine/support/mod.rs:231:9
error[E0432]: unresolved import `am_store::CallCaps`
  --> crates/am-e2e/tests/trust/support/budget.rs:56:20
error[E0432]: unresolved imports `am_store::Budgets`, `am_store::SeatCaps`, `am_store::WorkflowCaps`
  --> crates/am-e2e/tests/trust/support/budget_run.rs:17:16
error[E0425]: cannot find type `CapBreach` in crate `am_store`
error[E0559]: variant `WriteCommand::ReserveCall` has no field named `caps`
error[E0599]: no variant, associated function, or constant named `OverCap` found for enum `StoreError`
error[E0599]: no method named `budget_alerts` / `budget_breaches` found for struct `am_store::Reader`
error[E0599]: no variant named `ReserveAssistantCall` / `SettleAssistantCall` found for enum `WriteCommand`
error[E0432]: unresolved import `am_api::BudgetsDto`, `am_domain::money::units`, `am_domain::week::budget_month`, `am_server::BudgetSource`
error: could not compile `am-e2e` (test "rule_11_budget_scopes" | "rule_11_budget_property" | "rule_11_budget_breach" | "rule_11_budget_assistant" | "rule_11_budget_branches" | "rule_11_budget_tries" | "rule_11_budget_status")
```

`cargo nextest run -p am-config --test budgets` -- does not compile: `error[E0609]: no field 'per_month' on type 'Budget'` (budgets.rs:24, 35), `no field 'budget' on type '&Company'` (budgets.rs:62, 70). `cargo test --no-run -p am-store --tests` / `-p am-engine --tests` / `-p am-app --tests` fail only on `CallCaps`, `ReserveCall.caps` and `RunMoney.budgets`.

### Implementation (coder, 2026-12-12)

Files touched (src): `am-domain` `week.rs` (`budget_month`), `money.rs` (`units`); `am-config` `entities.rs` (`Budget::per_month`, `Company::budget`, `CompanyBudget`; doc comments say raising is widening for 4.17), `kinds.rs` (parse, `budget` in `COMPANY_KEYS` after `max_chain_depth`); `am-store` `migrations/0033_budgets.sql` (new), `migrations.rs`, `budget.rs` (new), `ledger.rs` (`month`), `lib.rs` (`OverCap`, `ReserveCall.caps`, `PauseForBudget`, `ReserveAssistantCall`, `SettleAssistantCall`, `run_open_to` sibling exception), `fanout.rs` (waiting branch unfinished, join may cancel it); `am-engine` `run.rs` (`RunMoney.budgets`, re-exports, `reservation` caps, `try_chain` breach, `budget_pause`), `fanout.rs` (waiting branch), `journal.rs`; `am-app` `prices.rs` (`budgets()`), `budgets.rs` (new: `ProjectBudgets`, status lines), `run.rs` (status cap section), `main.rs` (wiring), `spike.rs`; `am-server` `state.rs` (`BudgetSource`), `routes.rs`, `runs.rs`, `lib.rs`; `am-api` DTOs; `templates/samples/company-a/company.yaml` (`budget: per_week: 600`, description trimmed).

Decisions:
- `PAUSED_BUDGET` lives in `am_store::budget` (re-exported), not `schedule.rs`.
- Check order: call, step, run, seat_run, seat_week, seat_month, workflow_week, workflow_month, company_week; first breach refuses. A seat cap on an attempt that journaled no seat is refused `Unchecked` (fail closed).
- The breach's workflows for a seat scope are the seat's workflows plus the run's own.
- 80% alert: `(spend+R)*5 >= cap*4` and `spend+R > 0` (a 0-of-0 cap records no alert); call scope never alerts. Assistant spend can alert the company week (run_id NULL).
- `model_call.reserved`'s audit args are unchanged (no `month`): `ledger.rs` test pins them exactly.
- On a breach the retry's pending run-log line is closed as "not tried again: a cap stopped it"; the "retried" words are now written after a successful reservation (was before it).
- A budget-paused sibling branch does not block other branches' starts (`run_open_to` skips a `waiting_human` branch of the same seq holding a `budget_breaches` row); `waiting_fan_in` lets a join end with such a branch (and cancel it).
- `#[allow(clippy::large_enum_variant)]` on `WriteCommand` (caps make `ReserveCall` large; commands cross the channel boxed).
- No ts-rs / `xtask gen-types` exists yet in this repo (am-api says ts-rs comes with the UI epics), so none was run.
- Status: "cannot read the config" line goes to stderr; alert lines list every recorded alert (as the route does).

Test edits outside the red run (mechanical): ten am-store schema tests bump `SCHEMA_VERSION` 32 -> 33 for 0033, as every migration story did. In red-run tests, two lint-only fixes so clippy -D warnings passes: `rule_11_budget_property.rs` `% 4 == 0` -> `is_multiple_of(4)`; `rule_11_budget_scopes.rs` `#[allow(clippy::too_many_arguments)]` on `assert_breach`. No assertion changed.

Other test edits: `am-server/tests/route_table.rs` gains the `GET /api/v1/budgets` row (the table is pinned exactly); `rule_11_budget_branches.rs` says "golden flow's fan-out shape" / `fan_shape` instead of `F1` / `f1_shape` (the AD-23 denylist scan refused `f1`); `golden/golden_so_far.rs`'s `seed_tainted_row` seeds in the company currency (INR) instead of the support plan's EUR: with the sample's new company week cap, the seed's EUR rows made every later call `Unchecked` (fail closed, as designed). The golden snapshot did not change; `just golden` green.

Surprise: `am-store::user_first_open_race::the_project_store_check_is_not_fooled_by_a_first_migration` failed once in a loaded full run and passed 3/3 alone (timing, ~10 s; untouched by this story).

Tests that disagree with the plan / binding schema (left failing, not edited):
1. `rule_11_budget_branches::the_third_branch_at_forty_percent_each_waits_alone_with_one_budget_ask` asserts the fan-in `gather` stays `queued`; story 3.14's D3 commits `BeginFanOut` (fan-in `waiting_branches`) before any branch starts, and the plan keeps it waiting for DR-252's due join. Everything else in the test passes up to that line. Suggested fix: assert `waiting_branches` (or "not started").
2. `rule_11_budget_scopes::the_run_cap_follows_the_origin` creates a store run with origin `handoff` and no delivery; 0021's trigger refuses it ("a run started by a hand-off names its sending run and its delivery"). The engine-level hand-off cases in `rule_11_budget_tries` pass. Suggested fix: drop `handoff` from that store-level loop.

Owner questions (conservative behaviour built): as Design Notes (1)-(7); plus (8) a 0-cost call at a cap of 0 records no 80% alert.

## Plan Change Log

## Review Triage Log

### 2026-12-12 — Review pass (round 1, quick lens, Opus)
- verdicts: 11 findings — high 0, medium 3, low 5, false 2, maybe-false 1
- findings:
  - `[low]` `[defer]` New caps are parsed through `Fields::micros` (f64): the helper predates this story and every existing cap uses it; it is exact for amounts up to about 9e9 units. An integer or decimal parser is a config change (story 4.17 or a sweep).
  - `[medium]` `[defer]` Usage above a reservation settles as reported, so that excess can pass a cap. This is owner question (3) and the plan says not to clamp; `SettleCall` already audits `over_reservation`. Left for the owner.
  - `[medium]` `[patch]` `budget_lines` drops `unchecked`, so the meter shows headroom where the writer refuses. Fixed: an `unchecked` count on `BudgetLine` and the DTO, and the status line names it.
  - `[medium]` `[defer]` Per-run meters of unfinished runs read the current config, while the check uses the run's pinned snapshot. The meter can show a cap other than the one enforced; enforcement is unaffected. The fix needs the pinned snapshot in the status and API reader.
  - `[low]` `[patch]` The budgets route loads config on the async executor. Fixed: the load runs off the executor.
  - `[medium]` `[patch]` `waiting_fan_in` dropped `run_open_to`'s `unapplied_decision` check. Fixed: the check is kept.
  - `[maybe-false]` `[patch]` A branch's `Waiting` is accepted for any cause. The overflow path already fails a branch (`run.rs` `overflow`: `if self.branch … fail`), so no other cause is known. A guard now requires a `budget_breaches` row and errors otherwise.
  - `[false]` `[reject]` Seat-scope breaches miss schedules. A seat reaches a step only through `seat`, a fan-out's `seats`, or a hand-off review's `seat`, and gate steps use `seat`; all three are collected.
  - `[low]` `[reject]` No 80% alert when one call jumps past the cap. The breach raises a Budget ask naming scope, spend and cap; adding an alert path to a refused transaction adds complexity for a case the ask already covers.
  - `[low]` `[patch]` `settle_assistant` turned token counts that do not fit i64 into NULL. Fixed: it now refuses with nothing written.
  - `[low]` `[patch]` `SettleAssistantCall` had no actor guard. Fixed: only `Actor::System`.

### 2026-12-12 — Review pass (round 2, quick lens, Opus; last round)
- verdicts: 6 findings — high 0, medium 2, low 3, false 0, maybe-false 0, plus 1 pre-existing
- findings:
  - `[medium]` `[patch]` The engine's branch-wait guard used `?`, so a read error skipped the drain of the other branches. Fixed: the guard folds into the error arm, which drains and settles before returning.
  - `[medium]` `[patch]` The store's `waiting_fan_in` exempted any `waiting_human` branch. Fixed: only a branch with a `budget_breaches` row is exempt, as in `run_open_to`.
  - `[low]` `[patch]` A non-cap reservation error left the pending try's run-log line open. Fixed: `close_pending` runs before the error returns.
  - `[low]` `[patch]` `budget_breaches` had no no-delete trigger. Fixed: `budget_breaches_no_delete` added in 0033 (not yet released).
  - `[low]` `[patch]` The `check_cancels` wording was out of date. Fixed: it now names a branch waiting at its budget.
  - `[medium]` `[defer]` Account test and probe calls reserve nothing and are never capped. This predates the story and is outside the reserve path; for the owner and the docs PR.

## Design Notes

- One check, two callers: the writer's refusal and the meter read the same `budget.rs` sums, so they cannot disagree (AD-9).
- Two transactions on a breach (refused `ReserveCall`, then `PauseForBudget`) keep "nothing written on refusal" exact; a kill between them leaves the step `running` with no call, and a person's resume re-reserves and breaches again.
- The 80% alert is its own record, not an Inbox item: `inbox_items` is unique per (step run, kind) and needs a run, while an alert may come from Assistant spend.
- Owner questions (PR body; most conservative behaviour built): (1) call/step cap keys; (2) a handoff run takes the lower (scheduled) cap; (3) usage above a reservation is recorded as reported, so a cap can be passed by that excess; (4) 80% alert as a record vs an Inbox item kind; (5) a branch cancelled at its join keeps its Budget ask open (4.3); (6) a second breach on an attempt after 4.3's Raise once meets `inbox_items` UNIQUE(step_run, kind); (7) chain scope left to 4.15 (DR-257 partly).

## Verification

**Commands:**
- `cd /Users/hiteshmamgain/Developer/agentic-manager && export CARGO_TARGET_DIR=~/cargo-target/agentic-manager && cargo nextest run -p am-e2e -E 'binary(/rule_11_budget/)'` -- expected: all pass
- `cd /Users/hiteshmamgain/Developer/agentic-manager && export CARGO_TARGET_DIR=~/cargo-target/agentic-manager && just check` -- expected: green
- `cd /Users/hiteshmamgain/Developer/agentic-manager && export CARGO_TARGET_DIR=~/cargo-target/agentic-manager && just golden` -- expected: green

### Manager fixes after phase 2 (2026-12-12)
- `rule_11_budget_branches`: the fan-in is expected in `waiting_branches`, not `queued`, because story 3.14's `BeginFanOut` commits that state before any branch starts. The money assertions are unchanged.
- `rule_11_budget_scopes::the_run_cap_follows_the_origin`: `handoff` is dropped from the store-level loop, because migration 0021 refuses a hand-off run that has no sending run. The engine-level hand-off cap tests in `rule_11_budget_tries` cover that origin.

## Auto Run Result

- Built story 4.2: the writer checks each `ReserveCall` against every cap scope, a breach pauses the step with a Budget ask and pauses schedules (`paused:budget`), 80% alerts are recorded, Assistant spend is reserved and settled, and caps show in `agentic status` and `GET /api/v1/budgets`.
- Review: round 1 patched 3 medium and 3 low, deferred 3 and rejected 2. Round 2 patched 2 medium and 3 low, and deferred 1 (pre-existing probe spend).
- Verification: the RULE-11 suite (49 tests), `just check` and `just golden` are green after merging origin/main (b399e5e).
- followup_review_recommended: false. Round 2 patched no high, and the owner's two-round limit is reached.

## Owner answers of 2026-12-12 on PR 142 (follow-up commit)

- (3) settle as reported; (4) 80% alert as a Notice: assess size; (5) label "branch cancelled"; (8) one cap-0 sentence; (1), (2), (6), (7): no code.

### Red run (owner answers, 2026-12-12)

- Before any `src/` change: `cargo nextest run -p am-e2e --test rule_11_budget_breach --test rule_11_budget_branches`: 14 run, 11 passed, 3 failed as intended:
  - `usage_above_its_reservation_settles_and_the_next_call_is_refused_naming_the_overshoot`: the next call is already refused (second model never called, ledger settled at 0.3 as reported), but the body lacks "EUR 0.15 over the cap" and the cap-0 sentence.
  - `a_breach_within_the_cap_names_no_overshoot`: lacks the cap-0 sentence.
  - `a_budget_ask_of_a_branch_cancelled_at_its_join_says_branch_cancelled`: the branch ends `cancelled_at_join` with its ask open, titled "Step spread stopped at its budget" (no label).

### Owner-answer changes

- (3) Already true in the code: usage above a reservation settles as reported and the next reservation is refused at once (now tested). Added: the Budget ask body says "Spend is already <CUR> <amount> over the cap." when settled-or-reserved spend is past the cap (micro-units through `am_domain::money::units`).
- (8) The Budget ask body adds "A cap of 0 refuses paid calls and allows free ones."
- (5) The item reader adds " (branch cancelled)" to a Budget ask's title when its step run ended `cancelled_at_join`. The stored words do not change (0008 fixes them), and no behaviour changes. A shared ask (several branches linked through `budget_breaches`) is labelled by the step run it was raised on.
- (4) Deferred, not built: 0032's `notices.kind` CHECK allows only `config_invalid` and `schedule_invalid`. A new kind needs a rebuild of the notices table in SQLite (copying its rows), which is not an additive migration, and `notice::raise` holds its own kind allow-list. That is more than "a new kind and a raise call". The coordinator tracks a follow-up. Migration stays 0033.
- No code review: the delta is under 150 lines of code.
- Verification: `just check` (3,547 passed) and `just golden` (17/17) are green; origin/main has not moved (b399e5e).
