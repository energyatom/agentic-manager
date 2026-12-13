---
title: 'Call and step caps have safe defaults that are on'
type: feature
ticket: '31'
created: '2026-12-13'
status: built
baseline_revision: '87f435e'
route: full
route_source: auto
risk: high
review: quick
review_source: pinned
context:
  - '{project-root}/AGENTS.md'
  - '{project-root}/docs/owner-standing-rules.md'
---

<intent-contract>

## Intent

**Problem:** Story 4.2 checks a call cap and a step cap, but no config key sets them, so they are always off (DR-324). Local models cost 0, so no money cap stops a run that keeps calling a model. Separately, a Raise once amount has no upper bound, so a mistyped large amount lifts a cap far past what was meant (DR-327).

**Approach:** Ticket 4.31 (epic 4 `tickets.toml` entry `id = 31`; its `description` and `verify` are the spec), AD-9, AD-15. Built on story 4.15 (branch `story/4-15`, migration 0039), out of table order (4.6 waits on an owner decision).

1. **Two count caps per run, on by default.** The ticket says these caps are counts, not money. A workflow's `caps:` block gains two keys:
   - `max_calls_per_run`: model calls one run may make (every turn, try, fallback, repair and review call of the run, branches included). Default **200**, range 1 to 10,000.
   - `max_steps_per_run`: step attempts one run may start (every step, branch, loop-back, retry and resumed attempt that started). Default **100**, range 1 to 1,000.
   A workflow with no `caps:` block, or a block without these keys, gets the defaults; there is no way to switch them off (no `0`, no `null` meaning "none"). The defaults are proposed here and confirmed by the owner (ticket).
2. **Checked in the writer, like every cap.** `ReserveCall` checks the two counts in its one transaction, before the money scopes and before any row: the run's `model_calls` so far + 1 against `max_calls_per_run`; this attempt's place among the run's started attempts (by `started_at`, then rowid) against `max_steps_per_run`. A breach writes nothing and returns `StoreError::OverCap` with scope `call` or `step` (the scope ids 0033 already allows), key and period the run id, and a new `unit` of `count`. The engine's existing budget pause then holds the step `waiting_human` with one Budget ask naming the scope and the numbers, and pauses the workflow's active schedules (`paused:budget`), as story 4.2 does for money.
   - The ranking by start (not a raw count) means the first N attempts of a run always fit; a later sibling branch never takes an earlier one's place.
   - Story 4.2's money call and step caps (`CallCaps.call`, `.step`) stay as they are, unset (AD-9 keeps them; no key is added for them).
3. **The breach record says its unit.** Migration 0040 (additive): `budget_breaches.unit TEXT NOT NULL DEFAULT 'money' CHECK (unit IN ('money','count'))`. A count breach stores the count so far in `spend_micro`, 1 in `reservation_micro` and the cap in `cap_micro` (the columns are integers; the unit says how to read them), with the company currency of the call.
4. **A count cap is not raised once (conservative; owner question).** A Raise once of a count breach is refused in words, nothing written: raise `caps.max_calls_per_run` or `caps.max_steps_per_run` in the workflow's file (it applies to runs started after the change) or leave the run stopped. `agentic gate` and `raise_once_reach` say the same. (Money call scope stays refused as 4.3 built it.)
5. **DR-327: a Raise once is typed twice.** Every Raise once raises the cap above the one it replaces (4.3 refuses anything at or under it), so every Raise once now carries the amount typed a second time. `Writer::raise_once` and `Reader::check_raise_once` take `retyped: Option<i64>`; missing or different from `raise_to_micro` is refused in words, nothing written. The API's `ResolveBody` gains `retypedRaiseToMicro`; the first call of the two-call exchange is refused (no token issued) unless it matches, and the second passes it to the writer, which checks again.
6. **Widening (AD-15):** `am-config::is_widening` does not exist yet (story 4.17 builds it, after 4.10 and 4.15; this story was taken out of table order). The verify's widening test on seven paths cannot be written against a function and paths that do not exist (Proposal 4.10, import 4.11, Reload/startup 4.18, Assistant epic 8). Built: the field doc comments say raising either key is widening and lowering it or leaving the default is not, for 4.17's exhaustive match; a new register row (must close, target 4.17) holds the test. Owner question.

## Boundaries & Constraints

**Always:** tests first from the ticket's verify, red run logged before any `src/` change; FakeLlm and FakeClock only; only a Human raises a cap; a refusal writes nothing; counts come from journal rows, never from memory.

**Never:** no new dependency; no change to an AD, ticket, PRD or UX spine; no rebuild of a table (0040 adds one column); no department vocabulary in `crates/`; no `is_widening` (4.17); nothing in the Company A sample or fixtures renamed.

## I/O & Edge-Case Matrix

| Scenario | Input / State | Expected |
|----------|--------------|----------|
| Call loop, no cap configured | step whose model asks for a tool every turn, per-attempt limits out of the way | exactly 200 calls made; call 201 refused; step `waiting_human`; one Budget ask naming the call cap and 200; `budget_breaches` scope `call`, unit `count` |
| Step loop, no cap configured | 101 one-call steps | 100 steps run; the 101st's call refused; Budget ask names the step cap and 100 |
| Configured lower | `max_calls_per_run: 5` / `max_steps_per_run: 3` | stops at 5 calls / at the 4th step |
| Configured higher | `max_calls_per_run: 250` | the loop passes 200 and stops at 250 |
| Config parse | no `caps:`; keys set; 0; 10,001; text | defaults; values; refused with range words |
| Schedules | workflow with an active schedule hits a count cap | schedule `paused:budget` |
| Raise once on a count breach | API or store | refused, nothing written |
| Raise once, retype | missing / different / equal | refused, nothing written (API: no token) / refused / raised |
| Golden | `just golden` | unchanged: F1 stays under both defaults |

</intent-contract>

## Code Map

- `crates/am-domain/src/run_caps.rs` (new): `DEFAULT_MAX_CALLS_PER_RUN = 200`, `DEFAULT_MAX_STEPS_PER_RUN = 100`, ranges; `lib.rs` `pub mod run_caps`.
- `crates/am-config/src/entities.rs` `Caps`: `max_calls_per_run: u32`, `max_steps_per_run: u32` (manual `Default` with the defaults); doc comments on widening. `kinds.rs` workflow `caps:` parse: two keys allowed, `f.int` with the ranges.
- `crates/am-store/migrations/0040_count_caps.sql` + `migrations.rs`.
- `crates/am-store/src/budget.rs`: `CapUnit { Money, Count }`; `CapBreach.unit`; `BudgetBreachRow.unit`; `WorkflowCaps.max_calls`/`max_steps` (manual `Default`); `CallCaps.max_calls`/`max_steps` (`none()`: `None`); `Budgets::call_caps` fills them; `check_counts` called from `ReserveCall` before the money check; `pause`/`stop_again` write and audit `unit`; `raise_checks` refuses count and checks the retype; words.
- `crates/am-store/src/lib.rs`: `ReserveCall` calls `check_counts`; `Writer::raise_once(by, item, amount, retyped)`; `Reader::check_raise_once(item, amount, retyped)`; `BudgetAnswer::Raise.retyped`.
- `crates/am-engine/src/run.rs` `budget_pause`: count words (no money sentences).
- `crates/am-app/src/prices.rs` `budgets`: every workflow gets an entry, with its count caps or the defaults. `gate.rs`: count breach names the file and key.
- `crates/am-api/src/lib.rs` `ResolveBody.retyped_raise_to_micro`; `crates/am-server/src/inbox.rs` passes it, refuses it outside `raise_once`.

## Tasks & Acceptance

**Execution:**
- [ ] `crates/am-e2e/tests/trust/rule_11_count_caps.rs` (+ `[[test]]`): the matrix rows on the engine with FakeLlm (call loop, step loop, configured lower and higher, schedule paused, Raise once refused for a count).
- [ ] `crates/am-e2e/tests/trust/rule_11_budget_raise_retyped.rs` (+ `[[test]]`): store and API retype refusals and the matching raise.
- [ ] `crates/am-config/tests/count_caps.rs`: parse defaults, values, range refusals.
- [ ] `crates/am-app/tests/count_caps_budgets.rs`: `ProjectBudgets` gives the defaults with no `caps:`, the configured values otherwise.
- [ ] Older tests: `raise_once` / `check_raise_once` callers gain the retype; API raise bodies gain `retypedRaiseToMicro`; `WorkflowCaps`/`BudgetBreachRow` literals gain the new fields; `SCHEMA_VERSION` pins 39 → 40.
- [ ] Code per the Code Map; `docs/deferred-register.md`: DR-324 and DR-327 closed, a new row for the 4.17 widening test.

**Acceptance Criteria:**
- Given the new tests, when run before any `src/` change, then they fail (red run logged); after, they pass with `just check` and `just golden` green.
- Given no cap configured, when a FakeLlm loop would call forever, then it stops at the default call cap or step cap with a Budget ask naming the scope, and nothing past the cap is called.

## Design Notes

- Why per run: per-attempt limits (8 turns, 20 tool calls, 10 minutes by default; up to 50 turns and 200 tool calls) already bound one attempt; what is unbounded in practice is their product over loop-backs, retries, review returns and branches within a run. A per-run count is the one number that bounds all of them, whatever the price.
- Why in `ReserveCall`: it is the one writer transaction every call goes through (branches, tries, fallbacks, repairs, reviews), so N concurrent branches can never jointly pass a count (AD-9's branch rule).
- Defaults: 200 calls and 100 step attempts. The golden F1 run makes well under 20 calls and 10 steps. A local 9B model at about 10 s a call reaches 200 calls in about half an hour.

## Owner answers to PR 161 (owner, 2026-12-13, relayed by the manager)

Verbatim: "#161: accept 1, 2 and 4. (3) Accept only after confirming no model-reachable tool can write workflow files. If one can, that's must-close now and tell me. (5) Change: every step attempt counts toward the step cap, with or without a model call, unless you show me a reason not to. Renumber the DR row, one review round, merge on all-green."

- 1, 2 and 4: accepted as built.
- Renumbered: main took DR-334 to DR-337 (#160), so the widening row is DR-338.
- 3: confirmed below (*Question 3: model-reachable writes*): no model-reachable path writes a workflow file, anything under `workflows/`, or `company.yaml` today, so DR-338 stays deferred to 4.17.
- 5: built below (*Question 5: every attempt counts*).

### Question 3: model-reachable writes (2026-12-13)

Verdict: none exists in code today. Evidence:
- **Built-in tools.** ToolGate (`crates/am-engine/src/toolgate.rs`) is the only caller of a tool runner. Admission (`decide`, about lines 680-690) runs a read tool on its runner, and of the local-write class only `table_write` and `write_document` (`is_engine_written`, line 85). Both write SQLite rows through store ports, never a file. `write_file`, `workspace_write`, `propose_change`, `remember`, `ask_seat` and `draft_message` are refused by class, and there is no external-effect tool. The shipped gate has no runner at all (`ToolGate::shipped`; `tooling_for` in `crates/am-engine/src/run.rs`; `run()` answers "this ToolGate runs no tool"). The one runner seam, `run_plan_with_tools`, is tests-only, enforced by `cargo xtask seam-guard` (`xtask/src/seam_guard.rs`). Tests: `crates/am-engine/tests/toolgate.rs` `other_local_write_and_external_effect_tools_stay_refused`, extended here with `write_file` and `propose_change`, the two built-ins that could reach a project file (it passed on its first run, because the refusal already existed). Also `toolgate_documents.rs` (`draft_message`, `workspace_write`).
- **Capability expansion.** Capabilities are the only path to built-in tools (`crates/am-domain/src/capability.rs`). Folder access adds `write_file` only for a folder linked `read_write` (`expand`; tests `expansion_adds_write_file_only_for_a_read_write_folder` and `crates/am-config/tests/anatomy.rs`). Even when granted, it is refused by class, as above.
- **Linked folders with write on (planned use; `write_file` never runs today).** am-config judges every linked folder twice, as written and canonicalised with links followed (`crates/am-config/src/kinds.rs` `folder_location`, about lines 1745-1905, and `refused_location`, about lines 1607-1690). It refuses:
  - the project folder and every folder that holds it, at any access;
  - a path in the project that bears a config name;
  - write access anywhere inside the project, or inside any folder holding a `company.yaml` (`project_root_above`);
  - recent projects;
  - a project subfolder holding a config-named entry (a name-only walk that never follows a link).

  Tests in `crates/am-config/tests/folder_roots.rs`: `the_root_the_home_folder_the_project_and_its_parent_are_refused`, `write_access_is_refused_inside_any_folder_holding_company_yaml`, `a_project_subfolder_linked_with_write_access_is_refused`, `a_project_subfolder_is_judged_by_where_it_lands_however_written` and `the_subtree_walk_reads_names_and_never_follows_a_link`. Added here, and passing on their first run: `a_link_into_the_project_is_judged_where_it_lands` (links from home to the project, to `workflows/`, to a project subfolder and to a folder above it, linked `read_write`, are all refused) and `a_case_changed_spelling_of_the_project_is_refused_write_access` (macOS only).
  - Unicode (NFC/NFD) spellings: APFS treats them as the same name. A spelling that lands in the project resolves to it on disk, and `project_root_above` finds its `company.yaml` there, so write access is refused.
  - At run time, `am_tools::write_file` (`crates/am-tools/src/lib.rs`, about lines 346-406) confines every write to its root, follows and checks links, and refuses a dangling link. `am_tools::link_folder` itself does not refuse a project folder; it relies on am-config's check. It is called only by the spike.
- **Seat workspace.** `workspace_write` is refused by class, as above.
- **MCP.** No shipped run starts an MCP server: am-app uses am-mcp only for the `__exec-clean` launcher (`crates/am-app/src/main.rs` line 94, `exec_clean.rs`). `RmcpClient::spawn_stdio` (`crates/am-mcp/src/lib.rs` line 101) is reached only from the spike test `crates/am-e2e/tests/spike/c5_mcp.rs`. A runner's local-write and external-effect tools are refused by class (same test). Planned, not built: once MCP tools run, a stdio MCP server is a process of the owner's, with cwd `.agentic/workspace/mcp/<id>/`. Only its declared class and ToolGate stand between a model and that server's own write tool. This is for the MCP stories to close, not today.
- **Skills.** They add instructions only (AD-38). `read_skill_file` is a read tool, and the shipped gate runs none.
- **Assistant and Proposals.** No Assistant exists in code. `ConfigWriter` refuses a `Seat` or `Assistant` actor before any read or write (`crates/am-config/src/writer.rs` lines 457-464, `refuse_agent`; test `crates/am-config/tests/writer_actor.rs`, which edits `workflows/capped.yaml` and creates `workflows/extra.yaml`). `propose_change` is refused by class.
- **Connectors, drop folders and imports.** `crates/am-connectors/src/lib.rs` is an empty stub. No connector, drop-folder or import code writes project files. Every file write in shipped sources targets the runtime folder, logs, the audit export or the CLI's own output; only `am-config`'s writer writes config.
- **HTTP.** No `/api/v1` route writes a config file (`crates/am-server/src/routes.rs` lines 121-159: runs, schedules, stop, budgets, lineage, inbox). Even where a model could hold a credential, a model has no HTTP tool that runs: `read_url` and `read_website` are read tools on a runner the shipped gate does not have.

### Question 5: every attempt counts (2026-12-13)

- **What counts.** An attempt is a `step_runs` row. It counts once: the first time it leaves `queued` for anything but `cancelled`. That is when it starts (a gate starts as it waits on a person) or when a fan-in begins waiting on its branches. This covers fan-out branches, joins, AI review attempts, loop-backs, returns and retries, each of which is a new row. Repair turns and fallback tries are turns inside one attempt, so they count under the call cap, not as attempts. A row that waits and runs again (a resume, a budget hold, a Raise once, a fan-in re-queued after its join) keeps its one number, so nothing is counted twice. A queued row that is cancelled never began. An attempt the engine fails before it starts (`FailBeforeStart`) stays queued and ends its run, so it does not count; it can never repeat.
- **How.** Migration 0041 adds `step_runs.begun_seq`, the attempt's place among its run's begun attempts (1, 2, ..). A trigger sets it once, as the row first leaves `queued`; a second trigger stops it from ever changing. The migration numbers the attempts already begun, per run, by when they began. The step cap reads this number: N attempts fit.
- **Where it stops.** As before, at each model call (`ReserveCall`). Now also before a gate starts: the engine asks `Reader::step_breach_before_start` for the gate's place, which is its own when it began before (a fan-in) and otherwise the run's begun attempts plus one, against `max_steps`. Past the cap, `PauseForBudget`, given the gate's inputs and taint (`start`), starts it in one transaction, as `PauseStep` would: inputs journaled, taint at rest, `step.started` audited. It then decides the breach again from the attempt's own place, and holds the gate on a Budget ask instead of its Review item. No other breach may hold a queued attempt. No other attempt of the run can begin between the read and the write, because a gate is never a branch and starts only when nothing else of its run is running.
- **Not stranded.** The run waits on the Budget ask like any count breach (owner answer 2): the person leaves it stopped, or raises the key for later runs.
- **Why a fan-in is not held as it begins waiting.** It counts at that moment, but holding it would stop nothing: it waits only on branches, and each branch is held at its own model call. When the fan-in itself runs, it makes a model call, which is checked. No cycle of attempts runs without a model call: loop-backs, returns and retries all start attempts that call a model. So the cap still bounds every run.

Red run (tester, 2026-12-13), before any `src/` change: `cargo nextest run -p am-store --test step_begun_seq -p am-e2e --test rule_11_count_caps --no-fail-fast` gave 13 run, 10 passed, 3 failed:

```text
FAIL am-store::step_begun_seq the_migration_numbers_every_begun_attempt_per_run_in_begin_order   (SCHEMA_VERSION left: 40, right: 41)
FAIL am-store::step_begun_seq an_attempt_is_numbered_once_when_it_first_leaves_queued              (no such column: begun_seq)
FAIL am-e2e::rule_11_count_caps a_gate_past_the_step_cap_waits_on_a_budget_ask_not_a_review        (a Review item was raised past the cap)
```

## Owner questions (as first asked; answered above)

1. Defaults: 200 model calls and 100 step attempts per run, keys `caps.max_calls_per_run` (1 to 10,000) and `caps.max_steps_per_run` (1 to 1,000) in a workflow file, no way to switch them off. Confirm or name other values.
2. A count cap cannot be raised once (built: refused, raise the key for later runs or leave the run stopped). Recommend: keep for v0.1.
3. Widening classification of the two keys waits for 4.17 (no `is_widening` exists); register row added. Recommend: 4.17's table-driven test covers both keys.
4. DR-327: every Raise once is retyped, since every raise is above the cap it replaces. Recommend: keep.

## Implementation Notes

### Red run (tester, 2026-12-13)

Tests written before any `src/` change (none touched):
- New: `crates/am-e2e/tests/trust/rule_11_count_caps.rs`, `crates/am-e2e/tests/trust/rule_11_budget_raise_retyped.rs` (two `[[test]]` entries), `crates/am-config/tests/count_caps.rs`, `crates/am-app/tests/count_caps_budgets.rs`, `crates/am-store/tests/count_unit_migration.rs`; new cases in `crates/am-app/tests/gate_budget_ask.rs` (count keys in the gate) and `crates/am-store/tests/raise_once_reach.rs` (count words).
- Rewritten older tests (API change only): `raise_once` callers gain the retype (`rule_11_budget_ask_resolve.rs`, `support/budget_ask.rs`); the API's raise bodies gain `retypedRaiseToMicro` (`support/confirm.rs`); `no_workflow_caps()` keeps the count defaults (`..WorkflowCaps::default()`); `ResolveBody` literal (`rule_15_inbox.rs`); the `CapBreach` literal of `gate_budget_ask.rs` gains `unit`; `SCHEMA_VERSION` pins 39 → 40 (14 am-store files).

Command (worktree, `CARGO_TARGET_DIR=~/cargo-target/agentic-worktrees`): `cargo nextest run -p am-e2e --test rule_11_count_caps --test rule_11_budget_raise_retyped --test rule_11_budget_ask_resolve --test rule_11_budget_ask_confirm_token --no-fail-fast; cargo nextest run -p am-config --test count_caps; cargo nextest run -p am-app --test count_caps_budgets --test gate_budget_ask; cargo nextest run -p am-store --test count_unit_migration --test raise_once_reach --test chain_breach_migration` -- every target fails to compile, each error a missing API:

```text
error[E0061]: this method takes 3 arguments but 4 arguments were supplied        (raise_once, 12x)
error[E0061]: this method takes 2 arguments but 3 arguments were supplied        (check_raise_once)
error[E0609]: no field `max_calls_per_run` / `max_steps_per_run` on type `Caps`
error[E0609]: no field `max_calls` / `max_steps` on type `WorkflowCaps` / `CallCaps`
error[E0609]: no field `unit` on type `BudgetBreachRow`; E0560 no field `unit` on `CapBreach`
error[E0432]: unresolved import `am_store::CapUnit`, `am_domain::run_caps`
error: could not compile `am-e2e` (test "rule_11_count_caps" | "rule_11_budget_raise_retyped" | "rule_11_budget_ask_resolve")
error: could not compile `am-config` (test "count_caps"); `am-app` (test "count_caps_budgets" | "gate_budget_ask"); `am-store` (test "raise_once_reach")
```

### Implementation (coder, 2026-12-13)

As the Code Map, with these choices:
- `budget::check_counts` runs first in `ReserveCall`, whatever the call costs (also when the money function refuses the cost). A count breach's `workflows` is the run's own, so only its schedules pause.
- `pause` links a breach to an open ask only with the same scope, key, period and unit, so a count breach never joins a money ask.
- `prices::budgets` now gives every workflow an entry (the defaults when it has no `caps:`); `Budgets::call_caps` uses `WorkflowCaps::default()` for a workflow it does not name, so no production path runs without the counts. Only `CallCaps::none` (tests) has none; the spike now uses the defaults too (review).
- The `agentic gate` and `raise_once_reach` words for a count breach name `caps.max_calls_per_run` / `caps.max_steps_per_run` in the workflow's file and say it cannot be raised once.
- Older tests' full `WorkflowCaps` literals gain `..Default::default()` (five files, API change only).
- Size: about 440 lines of product code (src and the migration, comments included) and about 960 lines of tests.

## Review Triage Log

### 2026-12-13 — Review pass (round 1, quick lens, one fresh reviewer; last round: no medium or higher was fixed)
- verdicts: 7 findings — high 0, medium 1, low 6
- findings:
  - `[medium]` `[defer]` The verify's widening line (classification in `is_widening` on seven paths) is not met: the function and most paths do not exist before 4.17. DR-338 (must close, target 4.17); owner question 3.
  - `[low]` `[patch]` A raise at or under the cap with no retype got the retype words. Fixed: the at-or-under check runs first.
  - `[low]` `[patch]` The Failure text of a count breach after an earlier Raise once said "or leave this run stopped" next to "the attempt failed". Fixed: the clause is dropped on that path.
  - `[low]` `[patch]` The step rank's doc overstated its order (same-millisecond starts rank by insert order). Fixed: the doc says so.
  - `[low]` `[patch]` The spike's reservations had no count caps. Fixed: it reserves under the defaults.
  - `[low]` `[patch]` The step cap is checked only at a model call; the docs now say so.
  - `[low]` `[defer]` A large fan-out (more than 100 branches or 200 calls) stops by default with no raise in the run: in the PR as part of owner questions 1 and 2.

### 2026-12-13 — Review pass on the owner answers (one round, as the owner set; one fresh reviewer, code only)
- verdicts: 9 findings — high 1, medium 4, low 4
- findings:
  - `[high]` `[patch]` Four `schema_version()` asserts were still at 40 (`capability_probes.rs` x2, `offered_tools.rs`, `today_slot.rs`). Fixed: 41.
  - `[medium]` `[patch]` A held gate journaled no inputs and kept a clean row taint (AD-10, AD-43). Fixed: `PauseForBudget.start` carries the gate's inputs and taint, journaled as `PauseStep` would. Test: `a_held_gate_journals_its_inputs_and_keeps_their_taint`.
  - `[medium]` `[patch]` The held gate's `step.started` audit entry was dropped. Fixed: pushed before `step.waiting`.
  - `[medium]` `[patch]` A fan-in gate, re-queued after its join, was counted again and then refused by the store. Fixed: its own place is used. Test: `a_fan_in_gate_is_counted_once`.
  - `[medium]` `[patch]` The gate's check was read outside the writer transaction. Fixed: `PauseForBudget` decides the breach again from the attempt's own place in its transaction. The remaining window (reader says under the cap, `PauseStep` raises the Review) cannot happen: a gate is never a branch and starts only when nothing else of its run is running. This is documented on `step_breach_before_start`.
  - `[low]` `[patch]` The backfill missed cancelled fan-ins that had waited on their branches. Fixed: `join_deadline IS NOT NULL` counts.
  - `[low]` `[patch]` The docs said an attempt failed before it started counts, but it stays queued and ends its run. Fixed: the words say so.
  - `[low]` `[patch]` A held gate's ask said "has read untrusted content". Fixed: "This step's input is untrusted."
  - `[low]` `[patch]` Test gaps: the inputs/taint, fan-in and place-lock tests were added. Refusal of a queued hold for other breaches is enforced in `budget::pause` but has no test of its own; deferred as cheap-to-add, not built.

## Auto Run Result

- Built story 4.31: per-run call and step count caps (defaults 200 and 100, always on) checked in the writer; a breach is a Budget ask naming the scope and pauses the workflow's schedules; a count cap is not raised once; every Raise once is typed twice (DR-327). DR-324 and DR-327 closed; DR-338 added for 4.17.
- Review: one round (no medium or higher fixed, so no second round).

## Verification

**Commands:**
- `cd .claude/worktrees/s431 && export CARGO_TARGET_DIR=~/cargo-target/agentic-worktrees && cargo nextest run -p am-e2e -E 'binary(/rule_11_/)'` -- expected: all pass
- `just check` and `just golden` in the worktree -- expected: green
