---
title: 'Retries, rate limits and the fallback chain'
type: feature
ticket: 8
created: '2026-12-01'
status: built
baseline_revision: '64196d82152cf44c97597922597f5a9bd69e0699'
route: full
route_source: auto
risk: high
review: thorough
review_source: owner-rule-money-security
lenses_ran: [correctness, adversarial-money-security]
review_loop_iteration: 0
followup_review_recommended: false
context:
  - '{project-root}/docs/owner-standing-rules.md'
  - '{project-root}/docs/deferred-register.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/architecture-agentic-manager/architecture-agentic-manager.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/ux-agentic-manager/EXPERIENCE.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-workflow-engine-cli/tickets/story-cost-settles-per-call-and-rolls-up-plan.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-accounts-model-routing/tickets/story-seat-model-fallback-and-recommended-model-plan.md'
warnings: [oversized]
deferred: []
---

<intent-contract>

## Intent

**Problem:** A run calls only the seat's own model, once. A passing network blip or a 429 fails the step. Two runs on one local server each act as if they own it. A provider error fails the step with no Failure item, and its raw text reaches the step's reason (DR-110, DR-131). The 2.6 fallback wrapper exists, but no run uses it. It also reports only the last link's usage (DR-232) and re-sends file parts to every link unchecked (DR-231).

**Approach:** The engine drives each turn through the seat's chain of links (its model, then its fallbacks) itself.
- Before each try:
  - the turn waits on its Account's limiter (a concurrency limit and a token bucket);
  - the Account's circuit breaker is checked;
  - the call is reserved at that link's own price (DR-179).
- Each try is its own `model_calls` row and ledger entry, settled from that try's usage.
- A transient error retries on the same link with jittered backoff, up to a maximum.
- An error, a per-call timeout or a refusal switches to the next link. The switch is written as a run-log line and as a `model.fallback_used` audit entry.
- When the last link fails, the step fails with a Failure item that names the next action.
- One registry of limiters and breakers is shared by every run in a process.
- A manual start while the same workflow has an active run queues behind it.

## Boundaries & Constraints

**Always:**
- AD-8:
  - every try is reserved before its request is sent;
  - every try settles exactly once (from usage, or at the reservation without usage);
  - a failed try is never re-settled.
- AD-9:
  - each try is priced at the link that served it;
  - money stays i64 micro-units in both currencies with the run's rate snapshot.
- AD-19:
  - only transient classes retry;
  - one limiter and one breaker per Account per process;
  - every switch goes to the run log and the audit log.
- AD-20: a cancel (Stop, or the step's wall clock) never retries or switches.
- AD-10:
  - the attempt's taint is carried onto every try and every link;
  - a switch never clears taint.
- AD-25: switch words, Failure words and step reasons are the engine's own. They never contain a response body, a prompt, a reply or reasoning (DR-131).
- Story 2.6's rules stay:
  - never switch on `Unsupported` or on a reply cut at `max_tokens`;
  - no run reads a key (`NoKeyInRuns`);
  - every link passes the same plan-time checks as the seat's own model (Q4).
- 2.11's one output-limit retry stays inside one adapter `stream` call. It is not a 3.8 retry and gets no ledger entry of its own: the refused 400 cost nothing.
- Tests use FakeLlm faults and paused tokio time. They make no network call and use no real model.

**Never:**
- A retry or a switch after a cancel.
- A reservation held while a turn waits on a limiter or a backoff (Q3).
- A switch while the request holds a `File` part (Q5).
- A cloud link in a run before 4.18 (Q4).
- New config fields for limits, retries or breakers (Deferred).
- Limits shared across processes (AD-19, v1.x).
- Scheduled or triggered starts: no story before epic 7 starts one. Skipping a duplicate scheduled fire belongs to that story.
- Crash resume of a queued run: 3.9.
- MCP call timeouts: DR-077's MCP half stays with 3.11.

## I/O & Edge-Case Matrix

| # | Scenario | Input / State | Expected | Error handling |
|---|---|---|---|---|
| 1 | Transient, then success | link 0 answers 503, 503, then OK | 3 tries on link 0. Backoff waits stay within the bounds below. 3 ledger entries: the two failures at the reservation (no usage), the success from its usage. | none |
| 2 | Transient past the maximum | link 0 answers 503 on every try; there is no fallback | 3 tries (Q2). The step fails with a Failure item: "the model answered HTTP 503 three times… Re-run step, or add a fallback". | Failure item, run `failed` |
| 3 | Non-transient error | link 0 answers 401 or 400, or the egress is `Blocked` | One try, no retry. Switch to link 1 when there is one. | Failure item when no link is left |
| 4 | 429 with Retry-After | `retry-after: 7` | The next try waits at least 7 s, capped at 60 s and never past the wall clock. The Account's bucket is paused for every run. | as row 2 at the maximum |
| 5 | Per-call timeout | link 0 hangs past the per-call limit | The try is cancelled and settles at its reservation. Switch with no retry. Run-log line: "<from> timed out; used fallback <to>." | none |
| 6 | Refusal | link 0 stops with `Refusal` | Switch. The refusal's usage settles its own entry. | none |
| 7 | The fallback also fails | links 0 and 1 both fail | Both switches are logged. Failure item: what happened, which fallback was tried, what was spent, and the next action. | run `failed` |
| 8 | Step wall clock | the deadline passes during a try or a backoff | Cancelled, `Cap::WallClock` Failure item as today. No retry and no switch. | |
| 9 | Stop | the run token is cancelled mid-try | Settles once, no retry, no switch. | |
| 10 | Breaker open | 5 transient failures in a row on Account A, from any runs | The next turn on A skips link 0 with no reservation and no ledger row. Switch reason: "breaker open". It half-opens after 30 s with one probe. | Failure item when no link is left |
| 11 | Two runs, one local Account | runs R1 and R2 in one process, both on `local-ollama` (concurrency 1) | R2's call starts only after R1's call ends. No reservation is held while R2 waits. Both runs succeed. | |
| 12 | Shared breaker | R1 trips A's breaker | R2 sees it open (row 10). | |
| 13 | Second manual start | workflow W is `running` (including waiting at a gate) | The second start creates run R2 `queued` (Q6), prints `run <R2> queued behind run <R1>` and exits 0. R2 starts when R1 ends. | |
| 14 | File part | the request holds a `File` part and link 0 errs | No switch (Q5). Failure item naming the file rule. Each link's `check_file_parts` runs before its reservation. | |
| 15 | Sticky link | turn 2 switched to link 1 | Turns 3 and later in this attempt start on link 1. A new attempt (loop-back) starts at link 0. | |
| 16 | Iterations cap | 3 tries in one turn | They count as one turn against `limits.iterations`. | |
| 17 | No double settle | every row above | Each `model_calls` row has exactly one settlement, and the ledger reconciles. | |
| 18 | Provider error words | 500 with a body holding a canary | The canary is not in the step reason, Failure item, audit or `agentic status` (DR-131). | |

</intent-contract>

## Code Map

Line numbers are on `5167200`.

- **`crates/am-domain/src/llm.rs`:**
  - `ProviderError` (L216-L230): `Http` gains `retry_after_ms: Option<u64>`.
  - New `Network(String)`: connect, reset, idle-limit and stream-cut errors. These are transient.
  - `Egress(String)` keeps the refusals: blocked, keychain, missing secret, too large. These are not transient.
  - `ProviderError::class() -> ErrorClass { Transient, Permanent }`: the one place the classes are listed.
- **`crates/am-providers/src/common.rs`:**
  - `send_cancellable` (L155-L189): maps `EgressError::Network` to `Network` and the other refusals to `Egress`; reads `retry-after` as seconds or as an HTTP date, capped.
  - `drive_sse` (L212): a body error becomes `Network`.
- **`crates/am-providers/src/fallback.rs`:** runs no longer use it. Its switch rules and its `model.fallback_used` entry move unchanged into am-engine, because am-engine may not depend on am-providers. The file is deleted and its tests move to am-engine (Q1(a)).
- **`crates/am-engine/src/limits.rs` (new):** `ExecLimits`, the per-process registry keyed by Account id.
  - A `tokio::sync::Semaphore` gives the concurrency limit.
  - A token bucket counts requests and can be paused by a `Retry-After`.
  - A breaker is closed, open or half-open.
  - A per-workflow active-run map serves the queue.
  - The constants are in Design Notes. A `Jitter` port is drawn from `uuid` v4 bytes, which am-engine already depends on; tests pin it.
- **`crates/am-engine/src/run.rs`:**
  - `StepPlan` (L193-L248) gains `fallbacks: Vec<ModelLink { account, model, display, provider, price }>`. The step's own `model`, `provider` and `price` stay as link 0, with a new `display`.
  - `RunPlan` (L261) gains `limits: Arc<ExecLimits>`.
  - The turn loop (L1503-L1810) calls a new `try_chain`, which does the limiter wait, the breaker check, the file check, then reserve, `call_within`, classify, then settle and retry or switch.
  - `call_within` (L1815-L1847) gains the per-call limit.
  - `reservation` (L2007-L2048) takes the serving link.
  - `failure_of` (L374-L416) keeps its stop-reason words. Provider errors become `Cap::Provider { tried, words, next }`, a Failure item (DR-110).
  - `Cap` (L2383) gains it.
  - The iteration cap counts turns, not rows (L1516, L1738).
  - The module docs (L95-L118) are updated.
  - Queue: `run_on` checks the active-run map and the journal before `CreateRun`. A run's end starts the oldest queued run of its workflow.
- **`crates/am-engine/src/gate.rs`:** `continue_run` takes the same `ExecLimits` and starts the next queued run when it ends.
- **`crates/am-store`:**
  - `migrations/0015_call_tries.sql` (new, additive). `model_calls` gains `account`, `model`, `turn`, `try_kind` (`first|retry|fallback`), `left_reason` (`transient|error|timeout|refusal|breaker`, NULL while serving) and `left_words`. `runs.status` accepts `queued`. Migration triggers: these are set only at reserve, plus once at settle for `left_*`.
  - `src/lib.rs`:
    - `ReserveCall` (L357) gains `account`, `model`, `turn` and `try_kind`;
    - `SettleCall` and `MarkLost` gain an optional `left: Option<Left>`;
    - new `QueueRun` and `StartQueuedRun` commands, audited;
    - `CallRow` and `calls_for_step` (L3561) carry the new columns;
    - a reader `queued_runs(workflow)`.
  - `src/migrations.rs`: `SCHEMA_VERSION` becomes 15.
- **`crates/am-app`:**
  - `src/run.rs`:
    - `plan_of` (L537-L600) resolves `route.fallback` into links, each through `locality`, `callable_before_4_18` (a cloud link is left out with a note, Q4), `price_at` and `wired_step` or `fixed`. Destinations include every link.
    - `fallback_note` (L674-L700) is replaced by the "left out until 4.18" note.
    - `RunContext` holds one `Arc<ExecLimits>`.
    - `status`: `step_line` (L1035) prints each try's run-log line under its attempt; `run_line` (L1017) shows `queued` and what the run waits behind.
  - `src/providers.rs`: `wired_step` (L199) is used per link. The module docs (L18-L20) are updated.
  - `src/gate.rs`: the same links and limits. A destinations check covers the fallback Accounts.
- **am-testkit:**
  - `ScriptedTurn::fault` gains HTTP status, `Retry-After` and `Network` faults, plus a per-try script.
  - A `FakeJitter`.
- **Docs:** `docs/crate-notes/` needs nothing. The run-log and Failure wording is recorded in this plan only.
- **Existing tests that change (mechanical):**
  - about 70 `StepPlan` literals (`fallbacks: vec![]`, `display`);
  - about 45 `ReserveCall` literals;
  - every `ProviderError::Http` match (`retry_after_ms`);
  - `fallback.rs`'s tests move;
  - `run_cli.rs`'s "not used until 3.8" note test is superseded;
  - `fixtures/golden/so-far/snapshot.txt`, only if its call lines show the new columns.

## Tasks & Acceptance

**Execution:**
- [ ] **Before tests:** the owner answers Q1–Q7. The answers are recorded under Design Notes. Opus builds this story (money rule).
- [ ] **Tests first (no `src/` change):** the Tests-first list, the testkit faults and the superseded literals. Log the red run.
- [ ] `crates/am-domain/src/llm.rs` -- error classes and `retry_after_ms` -- one classification for retries and switches.
- [ ] `crates/am-providers/src/common.rs` -- `Network` vs `Egress` mapping, `Retry-After` -- so the engine can tell transient from refused.
- [ ] `crates/am-store/migrations/0015_call_tries.sql`, `src/lib.rs`, `src/migrations.rs` -- try columns, `left_*`, queued runs -- the journal says which model served each try and why it was left.
- [ ] `crates/am-engine/src/limits.rs` -- registry, bucket, breaker, jitter, queue map -- AD-19's one registry.
- [ ] `crates/am-engine/src/run.rs`, `src/gate.rs` -- `try_chain`, per-call limit, `Cap::Provider`, turn-based iteration count, queue -- the chain under AD-8 and AD-9.
- [ ] `crates/am-providers/src/fallback.rs` -- deleted; rules and tests moved to am-engine -- one driver (Q1).
- [ ] `crates/am-app/src/run.rs`, `src/providers.rs`, `src/gate.rs` -- links, notes, shared limits, status lines -- the CLI surface.
- [ ] **Register (`docs/deferred-register.md`):**
  - close DR-110, DR-131, DR-179, DR-228, DR-231 and DR-232 with the PR;
  - set DR-077's target to 3.11 (the MCP half) with the Account half recorded as closed here;
  - add the Deferred rows below.
- [ ] **Size:** one squash commit. Stop and report if the code nears about 4,000 lines.

**Acceptance Criteria** (outermost surface: `agentic run` and `agentic status` through am-app's `fixed` FakeLlm providers, and engine tests where the CLI cannot reach):
- Given a one-step fixture whose seat has a fallback, and FakeLlm scripting link 0 to time out, when `agentic run` runs, then the run succeeds on link 1. `agentic status` shows the line "<link 0 display> timed out; used fallback <link 1 display>." under the attempt. The audit holds one `model.fallback_used` entry. The ledger holds two entries, each at its own link's price.
- Given link 0 scripted 503, 503, then OK, when the run runs, then it succeeds after 3 tries on link 0. The backoff waits are within the jitter bounds on paused time. There are 3 settled entries.
- Given link 0 scripted 503 forever and no fallback, when the run runs, then it fails after 3 tries. `agentic status` and the Inbox show one Failure item naming the next action, and no provider body text.
- Given link 0 answering 400, when the run runs, then there is exactly one try on link 0 before the switch.
- Given both links failing, when the run runs, then the step fails with a Failure item naming what was tried and spent, and the next action.
- Given two runs in one process on one `local-ollama` Account, when they run concurrently, then their calls never overlap. Each run's ledger has no reservation made while it waited. A breaker tripped by one run is open for the other.
- Given workflow W waiting at a gate, when `agentic run W` is started again, then it prints `run <id> queued behind run <id>` and exits 0. When the first run's gate is approved and that run ends, the queued run runs.
- Given any matrix row, when its test ends, then every `model_calls` row has exactly one settlement and the ledger totals reconcile ("no call settles twice").
- Given the workspace, when `just check` runs, then it is green, `golden_so_far` included. Merge only with both CI jobs green after review triage.

## Implementation Notes

### Red run (tester, 2026-12-01)

Tests written first, outside every `src/` folder (no stub, no skeleton). The testkit faults the Code Map puts in am-testkit's `src/` are not added: the tests' own rig, `crates/am-engine/tests/common/mod.rs` (a scripted provider with HTTP, `Retry-After`, network, blocked, protocol, refusal and hang acts, call spans on tokio's clock, a per-call probe, pinned `Jitter`s), serves am-engine and, through `#[path]`, `run_fallback_cli.rs`.

New files: `am-engine/tests/{retries.rs, fallback_chain.rs, rate_limits.rs, run_queue.rs, common/mod.rs}`, `am-store/tests/call_tries.rs`, `am-app/tests/{run_fallback_cli.rs, run_queue_cli.rs}`. Rewritten: `am-app/tests/run_providers.rs` rows 17, 24 and 25 (destinations include the local fallback; the 4.18 note replaces "not used until epic 3 story 8"; a stopped server retries 3 times, switches, retries 3 times, then a Failure item). Moved and deleted: `am-providers/tests/fallback.rs` (its tests are in `fallback_chain.rs`) and `am-app/tests/fallback_audit.rs` (its audit-log and chain checks are in `run_fallback_cli.rs`). Mechanical churn in about 35 test files: `StepPlan` (`display`, `fallbacks`), `RunPlan`/`RunContext`/`GateContext` (`limits`), `ReserveCall` (`account`, `model`, `turn`, `try_kind`), `SettleCall`/`MarkLost` (`left`), `ProviderError::Http` (`retry_after_ms`, or `..` in patterns). `crates/am-app/Cargo.toml` dev-deps gain tokio's `test-util` (paused time; `xtask/tests/paused_time.rs`).

API the tests pin beyond the Code Map: `Jitter::below(ceiling) -> Duration`; `ExecLimits::new()` / `ExecLimits::with_jitter(..)` returning `Arc<ExecLimits>`; `ModelLink.price: CallPrice`; `start_queued(store, plan, cancel) -> Result<Option<RunOutcome>, RunError>` (am-app calls it with a plan built from the config at that moment; the queued run pins it then); `RunOutcome.status == "queued"`; `CallRow` try columns as `Option`s (NULL before 0015); `left_words` holds the run-log line ("Link Zero failed (HTTP 503); retried in 1 s (try 2 of 3).", "<from> timed out; used fallback <to>."); `WriteCommand::{QueueRun, StartQueuedRun, CancelQueuedRun}` audited `run.queued`, `run.started`, `run.cancelled`; `Reader::queued_runs(workflow)`; `am_app::cli::{StopContext, stop}` (`agentic stop --project`).

Owner Q2's "step and run caps": the caps that exist now are the attempt's `iterations`, `tool_calls` and `wall_clock`; the run-level money caps are epic 4's. The tests read it as: every try takes the step's wall clock and is a ledger entry with its budget week and team (what epic 4's caps read), and no try or fallback starts once the wall clock or the iterations cap is reached (`every_try_counts_against_the_caps_and_none_starts_past_one`, `wall_clock_during_backoff_fails_with_its_cap`, `no_try_or_fallback_starts_past_the_iterations_cap`). Retries within one turn still count as one turn (row 16).

Commands (each with `CARGO_TARGET_DIR=/Users/hiteshmamgain/Developer/am-wt-3-8/target`), all exit 101 at compile, naming the missing API:

```text
$ cargo nextest run -p am-engine --test retries --test fallback_chain --test rate_limits --test run_queue
error[E0432]: unresolved import `am_engine::limits`            --> crates/am-engine/tests/common/mod.rs:41:16
error[E0432]: unresolved import `am_engine::run::ModelLink`    --> crates/am-engine/tests/common/mod.rs:42:39
error[E0432]: unresolved import `am_engine::run::start_queued` --> crates/am-engine/tests/run_queue.rs:23:69
error[E0432]: unresolved import `am_domain::ErrorClass`        --> crates/am-engine/tests/retries.rs:20:17
error[E0432]: unresolved imports `am_store::LeftReason`, `am_store::TryKind` --> crates/am-engine/tests/fallback_chain.rs:33:16
error: could not compile `am-engine` (test "retries") due to 4 previous errors
  (also "fallback_chain" 3, "rate_limits" 3, "run_queue" 4)

$ cargo nextest run -p am-store --test call_tries
error[E0432]: unresolved imports `am_store::Left`, `am_store::LeftReason`, `am_store::TryKind` --> crates/am-store/tests/call_tries.rs:38:42
error[E0559]: variant `WriteCommand::ReserveCall` has no field named `account` --> crates/am-store/tests/call_tries.rs:143:13
error[E0599]: no variant named `QueueRun` / `StartQueuedRun` / `CancelQueuedRun` found for enum `WriteCommand`
error[E0599]: no method named `queued_runs` found for struct `Reader`
error[E0609]: no field `left_reason` / `try_kind` / `left_words` / `account` / `turn` / `model` on type `CallRow`
error: could not compile `am-store` (test "call_tries") due to 39 previous errors

$ cargo nextest run -p am-app --test run_fallback_cli --test run_queue_cli --test run_providers
error[E0432]: unresolved imports `am_app::cli::StopContext`, `am_app::cli::stop` --> crates/am-app/tests/run_queue_cli.rs:35:44
error[E0432]: unresolved import `am_engine::limits`          --> crates/am-app/tests/run_fallback_cli.rs:37:16
error[E0432]: unresolved import `am_engine::run::ModelLink`  --> crates/am-app/tests/../../am-engine/tests/common/mod.rs:42:39
error[E0433]: cannot find `limits` in `am_engine`            --> crates/am-app/tests/run_providers.rs:89:17
error[E0560]: struct `RunContext` has no field named `limits`; struct `GateContext` has no field named `limits`
error: could not compile `am-app` (test "run_fallback_cli") due to 3 previous errors
  (also "run_queue_cli" 4, "run_providers" 3)
```

The engine and app files stop at name resolution, so their bodies have not been type-checked yet; the coder fixes any slip there against this plan, never by weakening an assertion.

### Build (coder, 2026-12-01)

Implemented per the Code Map and the owner answers; stopped at `just check` because 11 earlier tests pin behaviour this plan replaces (below). No new dependency, no new feature. Production code about +2,400 / -250 lines (including `limits.rs` 280, `tries.rs` 220, migration 0015 40, and `fallback.rs` -226); test edits about +10 lines.

Decisions within the plan (standing rules):
- Link 0's Account and its locality come from the step's provider and price (`CallPrice::local`): concurrency 1 and no bucket for a link priced local.
- A link not callable before 4.18 (cloud, or not on this Mac) is left out with the 4.18 note (Wired runs); with the tests' fixed providers a fallback's fake is asked for only when the link is first tried (the golden run's "asked only for primaries" stays true).
- The last failing try settles with its `left` (`... ; no fallback was left.`) in its own command, then `FailWithItem` (no settle) writes the Failure item.
- The breaker counts transient failures; an answered call (a reply, a refusal, a non-transient HTTP error) closes it; a per-call timeout re-opens a probing breaker. An `Egress` refusal tells the breaker nothing.
- A repair turn's retry or fallback is another try of the same turn: the store refuses a second repair only on another turn (`check_repair` keys on `turn`).
- `TryKind` and `LeftReason` are `Clone`, not `Copy` (the red-run tests `.clone()` them; clippy's `clone_on_copy`).
- `agentic stop --project` cancels the project's queued runs only (AD-20's flag and running runs stay with their story); it is wired in `main.rs`.
- The register: DR-110, 131, 179, 228, 231, 232 closed (PR added at merge); DR-077 retargeted 3.11; DR-235 to DR-239 added (the two epic-specific targets are `unassigned`, as the plan names no story id).
- Story 2.6's `FallbackAuditSink` (am-app egress.rs) is removed with the wrapper.

Test edits (typing slips and one test-vs-test conflict; no assertion weakened):
- `am-engine/tests/fallback_chain.rs` `provider_body_canary_reaches_no_words`: the second `plan(` called the shadowed local `plan`; now `common::plan(`.
- `am-engine/tests/run_queue.rs` (2 places): `journal(..).audit_lines(..)` borrowed a dropped temporary; bound to `j` first.
- `am-engine/tests/rate_limits.rs` `a_cloud_account_takes_more_than_one_call_at_a_time`: `price` used after a move; `price.clone()`.
- `am-store/tests/ledger.rs` `a_reservation_journals_both_amounts_and_its_terms`: its exact `model_call.reserved` args gained `account`, `model`, `turn`, `try_kind`, which `call_tries.rs` requires in the same entry.
- `src/` unit tests (not red-run files): new literal fields; `run.rs`'s store-error test now uses a 400 and refuses `FailWithItem`.

Tests that pin replaced behaviour (not edited; owner or tester to decide):
- 500 tried once / one ledger entry ("no retry in this story"): `am-engine::run a_provider_error_fails_the_step_and_the_run`, `am-app::run_cli a_provider_failure_fails_the_run_and_prints_the_reason`, `am-e2e::cost_ledger a_failed_call_settles_at_its_reservation` (row 1, 2).
- Provider text in the reason or step output: `am-engine::loop_caps a_provider_error_on_the_repair_fails_the_step_and_settles_its_reservation` ("the stream broke"), `am-e2e::rule_12_leak_scan a_failed_run_journals_the_refusal_without_the_key` (redacted 401 body in the step output) (DR-131, row 18).
- Two active runs of one workflow (now queued, Q6, row 13): `am-e2e::rule_15_inbox` (3 tests), `am-e2e::handoff_gate_resolve continue_refuses_a_step_left_running`, `am-app::gate_cli status_shows_each_items_decision_and_who`, `an_interrupt_ends_the_command_before_the_next_item`.

`cargo nextest run`: 2051 tests run: 2040 passed, 11 failed (the 11 above), 8 skipped. fmt, clippy `-D warnings`, doctests, check-deps, check-forbid, denylist, runtime-paths, fixed-hosts, seam-guard, register and validate pass.

### Rewritten older tests (tester, 2026-12-01)

The 11 tests the Build note lists, rewritten to this plan; no `src/` change, no assertion dropped without a stronger one in its place.

- `am-engine::run a_provider_error_fails_the_step_and_the_run`: 500 becomes a non-transient 400 (one try, no fallback). The reason names "400" and not the body (DR-131); the audit gains `model_call.settled`, `step.finished`, `inbox.created` (DR-110 Failure item, `outcome.item` set) and holds no body. Still proves: a provider error fails the step and the run, settles at its reservation, and the next step never runs.
- `am-app::run_cli a_provider_failure_fails_the_run_and_prints_the_reason`: the same 400 through `agentic run`; the printed reason names 400 and not the body; the audit sequence includes the Failure item. Still proves: exit 1, `run <id> failed`, one settled call with no usage, project closed.
- `am-e2e::cost_ledger a_failed_call_settles_at_its_reservation`: the original block uses a 400 (one entry at its reservation); a new block scripts 500 three times and asserts 3 tries, 3 `model_calls` rows, 3 ledger entries each settled once at its own reservation (Q1, Q2).
- `am-engine::loop_caps a_provider_error_on_the_repair_…`: the reason must hold the engine's words ("the model call failed", "its stream reported an error"); one Failure item; the provider text "the stream broke" is in none of reason, item title or body. Still proves: no third call, repair reservation settled at its reservation.
- `am-e2e::rule_12_leak_scan a_failed_run_journals_the_refusal_without_the_key` (trust): the workflow driver's reason now names "HTTP 401" with no provider body at all (stronger than `[redacted]`); the log names "HTTP 401" with no body. Every key check (reason, step output, journal, log, canary scan of every file) is unchanged; the journaled executor's `[redacted]` step output is unchanged.
- `am-e2e::rule_15_inbox` (trust) `the_inbox_reads_with_the_cli_token_or_a_session`, `a_tainted_approve_over_the_api_needs_the_item_id`, `concurrent_resolves_over_http_record_one_decision_every_round`: each run that must wait while another of `wf` is active is started on its own workflow (`named("wf-2"|"wf-{n}", …)`). Every RULE-15 assertion (Human-only resolve, typed confirm id, one decision per race over 200 rounds) is unchanged.
- `am-e2e::handoff_gate_resolve continue_refuses_a_step_left_running`: the "finished run" check runs on workflow `wf-one`, since the first run is still active. Still proves: a step left running, a finished run and an unknown run are not continued.
- `am-app::gate_cli status_shows_each_items_decision_and_who`, `an_interrupt_ends_the_command_before_the_next_item`: the test's project copy gains `workflows/gated-again.yaml` (a copy of `gated`); the run that must be active alongside another starts on it. Every status, decision, note-canary and interrupt assertion is unchanged.

Checked: `am-store/tests/ledger.rs`'s exact `model_call.reserved` args gaining `account`, `model`, `turn`, `try_kind` matches the plan (Code Map: `ReserveCall` gains those four; `call_tries.rs` reads them in that entry; snake_case like the other args; no secret or prompt text).

`just check`: `Summary [71.453s] 2051 tests run: 2051 passed, 8 skipped`; exit 0.

### Review triage, round 2 (manager, 2026-12-01)

Two Opus reviews; round-2 fixes, each with a failing test first. The iterations-cap question (owner Q2 vs matrix row 16) waits on the owner and has no test.

- R1 Queue order: a new start never overtakes a queued run (the oldest queued run starts first, after its re-check; the new one queues behind it); the writer refuses `CreateRun`/`StartQueuedRun` while the workflow has an unfinished non-queued run; `CancelQueuedRun` needs `Actor::Human`.
- R2 DR-231 across turns: a later turn whose request holds a `File` part is never sent to a fallback link reached in an earlier turn.
- R3 Breaker probe: a probe whose write fails or whose future is dropped does not skip the Account for ever; a stale answer that is not the probe neither closes an open breaker nor clears the probe flag.
- R4 Cancel before classifying: a Stop answered with a non-transient error writes no switch and fails as a stop, not a provider-cap Failure item.
- R5 No time to retry: switch to the fallback at once, or fail at once with none; no idle wait to the deadline.
- R6 Failure item trail: a failure on a sticky fallback in a later turn names every link tried in the attempt.
- R7 A queued run started by `agentic gate` (`queued_after`) is cancelled by Ctrl-C, like `go_on`.
- R8 Q4: a fallback failing a plan-time check other than cloud is left out with a note giving its real reason, in Wired and Fixed modes.
- R9 The run log claims a retry only when it was sent.
- R10 AD-36: the store refuses a second repair reservation on the first repair's turn unless it is a retry or fallback.
- R11 Restore the two dropped cases of `a_store_error_after_a_failed_step_keeps_the_steps_reason`.
- R12 Q6 re-check through the real path: a cap changed while queued applies; an outside edit refuses the start and leaves the run queued.
- R13 A breaker skip takes no rate-limit token or concurrency slot.
- R14 An unpriced own model is refused, never reserved as free.

### Red run of review round 2 (tester, 2026-12-01)

Tests only, outside every `src/` folder. The rig gains `Act::FailOnCancel` (`am-engine/tests/common/mod.rs`: waits for the cancel, then fails with an error act's error).

Tests per item:
- R1: `am-engine/tests/run_queue.rs` `a_new_start_never_overtakes_a_queued_run`; `am-store/tests/call_tries.rs` `the_writer_refuses_a_second_active_run_of_a_workflow`, `the_writer_starts_no_queued_run_beside_an_active_one`, `only_a_person_cancels_a_queued_run`; `am-app/tests/run_queue_cli.rs` `an_outside_edit_keeps_the_queued_run_queued_and_it_keeps_its_place` (its second half).
- R2: `fallback_chain.rs` `a_later_turn_with_a_file_is_never_sent_to_the_fallback` (a tool whose result is a file part).
- R3: `rate_limits.rs` `a_dropped_probe_does_not_skip_the_account_for_ever`, `a_stale_answer_does_not_close_an_open_breaker`. A probe whose reservation write fails needs the private `run_on` exec seam (a `src/` unit test); the dropped-future case covers the same leak.
- R4: `retries.rs` `a_stop_answered_with_an_error_is_a_stop_not_a_switch` (with and without a fallback).
- R5: `retries.rs` `no_time_to_retry_switches_to_the_fallback_at_once`, `no_time_to_retry_and_no_fallback_fails_at_once`.
- R6: `fallback_chain.rs` `a_later_turn_failure_names_every_link_of_the_attempt`.
- R7: `run_queue_cli.rs` `an_interrupt_cancels_a_queued_run_the_gate_started`.
- R8: `run_fallback_cli.rs` `a_fallback_on_an_unknown_account_is_left_out_with_its_reason` (Fixed); `run_providers.rs` `a_fallback_not_on_this_mac_is_left_out_with_its_real_reason` (Wired).
- R9: `retries.rs` `a_stop_during_the_backoff_claims_no_retry`; `rate_limits.rs` `a_retry_the_breaker_stopped_is_not_claimed`.
- R10: `am-store/tests/prompt_journal.rs` `a_second_repair_on_the_repair_turn_is_refused_unless_a_retry_or_fallback`.
- R11: not written here. The test is a `src/` unit test (`am-engine/src/run.rs`, `run_refusing` over the private `run_on`), which the tester may not edit. For the coder: restore both cases on a `fail()` path that still uses `SettleAndFinishStep` then `FinishRun` (a reply cut at `max_tokens`, as `failure_of` words it), refusing `SettleAndFinishStep`, and the first `FinishRun`.
- R12: `run_queue_cli.rs` `a_cap_changed_while_queued_applies_when_the_run_starts` and the first half of `an_outside_edit_keeps_the_queued_run_queued_and_it_keeps_its_place`. Both halves of R12 pass already (regression cover through `next_queued` and `plan_of`).
- R13: `rate_limits.rs` `a_breaker_skip_takes_no_token_or_slot`.
- R14: `run_queue.rs` `an_unpriced_own_model_is_refused_on_every_start` (a new start, a continuation, a queued start). It passes: every public entry runs `check_prices` first, so `links_of`'s `unwrap_or_else(CallPrice::local)` is reachable only from a `src/` unit test; the coder makes `reservation` refuse a `None` price again, as 3.7 did.

Existing tests the fixes will contradict (for the coder; no assertion weakened here): `retries.rs` `wall_clock_during_backoff_fails_with_its_cap` (expects no switch when the 2 s backoff cannot fit; R5 switches at once) and `retry_after_never_waits_past_the_wall_clock` (expects the wall-clock words after waiting 20 s; R5 fails at once); `call_tries.rs` `queued_is_accepted_only_from_queue_run` (starts a queued run while `active` is running; R1's writer refuses it).

Commands (each with `CARGO_TARGET_DIR=/Users/hiteshmamgain/Developer/am-wt-3-8/target`):

```text
$ cargo nextest run -p am-engine --test retries --test fallback_chain --test rate_limits --test run_queue --no-fail-fast
Summary 55 tests run: 44 passed, 11 failed
FAIL fallback_chain a_later_turn_with_a_file_is_never_sent_to_the_fallback
  no request holding a file part reaches the fallback (calls [1]): RunOutcome { .., status: "succeeded" }
FAIL fallback_chain a_later_turn_failure_names_every_link_of_the_attempt
  names every link tried: Step `work` failed, so the run failed: Link One failed (HTTP 400). No fallback was tried. ...
FAIL rate_limits a_dropped_probe_does_not_skip_the_account_for_ever   the Account is not skipped for ever  left: 0 right: 1
FAIL rate_limits a_stale_answer_does_not_close_an_open_breaker        the breaker is still open at 11 s  left: 1 right: 0
FAIL rate_limits a_retry_the_breaker_stopped_is_not_claimed
  no retry was sent, so none is claimed: Link Zero failed (HTTP 503); retried in 0 s (try 3 of 3).
FAIL rate_limits a_breaker_skip_takes_no_token_or_slot                a skip waits for no token: 4s
FAIL retries a_stop_answered_with_an_error_is_a_stop_not_a_switch     retries.rs:527 `fallback`: a model.fallback_used entry was written after the Stop
FAIL retries a_stop_during_the_backoff_claims_no_retry
  no retry was sent, so none is claimed: Link Zero failed (HTTP 503); retried in 1 s (try 2 of 3).
FAIL retries no_time_to_retry_and_no_fallback_fails_at_once           fails at once, no idle wait to the deadline: 10s
FAIL retries no_time_to_retry_switches_to_the_fallback_at_once
  left: "failed" right: "succeeded" (reason: it reached its wall_clock cap of 10s)
FAIL run_queue a_new_start_never_overtakes_a_queued_run
  the new start queues behind the older queued run: RunOutcome { .., status: "waiting_human" }  left: "running" right: "queued"
PASS run_queue an_unpriced_own_model_is_refused_on_every_start (R14, see above)

$ cargo nextest run -p am-store --test call_tries --test prompt_journal --no-fail-fast
FAIL call_tries the_writer_refuses_a_second_active_run_of_a_workflow  a second unfinished run of the workflow is refused
FAIL call_tries the_writer_starts_no_queued_run_beside_an_active_one  a queued run does not start while run <id> is active
FAIL call_tries only_a_person_cancels_a_queued_run                    only a person cancels a queued run
FAIL prompt_journal a_second_repair_on_the_repair_turn_is_refused_unless_a_retry_or_fallback
  a second repair on the repair turn: ()

$ cargo nextest run -p am-app --test run_queue_cli --test run_fallback_cli --test run_providers --no-fail-fast
Summary 26 tests run: 22 passed, 4 failed
FAIL run_fallback_cli a_fallback_on_an_unknown_account_is_left_out_with_its_reason
  a note names the left-out fallback (never silent): (no line names nowhere-acct)
FAIL run_providers a_fallback_not_on_this_mac_is_left_out_with_its_real_reason
  the note gives the real reason: agentic: seat alpha: Alpha's fallback anthropic › claude-haiku-5-5 is left out of this run: `agentic run` calls no cloud Account until epic 4 story 18 ...
FAIL run_queue_cli an_interrupt_cancels_a_queued_run_the_gate_started
  the interrupt stops the queued run; without it its call never ends: Elapsed(())
FAIL run_queue_cli an_outside_edit_keeps_the_queued_run_queued_and_it_keeps_its_place
  the oldest queued run starts first: ... run <R3> waiting_human  left: "queued" right: "running"
PASS run_queue_cli a_cap_changed_while_queued_applies_when_the_run_starts (R12, see above)
```

`cargo clippy -p am-engine -p am-store -p am-app --tests -- -D warnings`: clean.

### Review round 2 fixes (coder, 2026-12-01)

R1 to R14 fixed as triaged (the iterations-cap count unchanged; it waits on the owner). About +400 lines of production code, +150 lines of `src/` unit tests.
- R1: `run_on` queues when the workflow has an active or a queued run; the writer refuses `CreateRun` and `StartQueuedRun` beside an unfinished non-queued run; `CancelQueuedRun` needs `Actor::Human`; `agentic run` starts the oldest queued run first and names what the new start waits behind.
- R2: a request with a file part goes back to link 0. R3/R13: the breaker is checked before the limiter; `admits` gives a `Pass` whose probe is freed when dropped, and only the probe's answer closes or re-opens an open breaker. R4: after a Stop nothing is classified or switched. R5: a retry that cannot fit before the wall clock leaves the link at once. R6: the Failure item's trail spans the attempt. R7: `agentic gate` polls Ctrl-C while a queued run it started works. R8: a fallback failing any plan-time check is left out with that check's words (both modes). R9: a failed try settles with its reason and no words; its line is written by the new `WriteCommand::LeftWords` once the retry is sent or not (the 0015 trigger lets the words come once after settlement). R10: a first try of a second repair on the repair turn is refused. R11: both dropped cases restored (on a reply cut at `max_tokens`). R14: `links_of` refuses an unpriced own model.
- New `src/` unit test: `a_probe_whose_reservation_fails_frees_the_probe`; `take_the_next_version` names a workflow per run (R1).

Test edits (allowed by the coordinator): `retries.rs` `wall_clock_during_backoff_fails_with_its_cap` (now: switches to the fallback at 1 s, inside the wall clock) and `retry_after_never_waits_past_the_wall_clock` (now: fails at once with "no time was left", no idle wait); `call_tries.rs` `queued_is_accepted_only_from_queue_run` (the start is refused beside the active run, then taken once it finished).

Still failing, conflicting with the triage (not edited): R1's writer refusal of a second active run breaks 27 `am-store` tests (`rows`, `row_inputs`, `documents`, `run_journal`, `ledger`, `inbox_resolve`, which create several unfinished runs of one workflow), `am-app::gate_cli approving_a_tainted_review_needs_its_id_typed` and `am-e2e` `rule_15_runs runs_lists_the_run_and_run_by_id_holds_its_steps`, `rule_15_events a_store_unreadable_for_a_while_does_not_republish_unchanged_rows`. R8's notes in Fixed mode add two lines (`D1-Head`'s and `D2-Head`'s cloud fallbacks not on this Mac) to `fixtures/golden/so-far/snapshot.txt`, which is edited by hand: the 4 `golden_so_far` tests fail until it is. nextest: 2073 tests run: 2039 passed, 34 failed, 8 skipped.

### Round 2 test updates for Q6 and R8 (coder, 2026-12-01; cleared by the coordinator)

Q6 (one active run per workflow; the writer refuses a second): each change keeps the test's own subject and assertions.
- `am-store/tests/{rows,row_inputs,documents,ledger}.rs` rig helpers (`new_run` / `run`): a run made while `wf` has an active run is a run of its own workflow (`wf-<id>`); the first stays `wf` (ledger's spend test still reads `wf`). Covers 6 `documents`, 10 `row_inputs`, 6 `rows` and 2 `ledger` tests.
- `am-store/tests/inbox_resolve.rs` `a_gate_note_input_needs_a_human_return`: the other run is of `wf-other`.
- `am-store/tests/run_journal.rs` `runs_are_listed_newest_first_with_hash_and_times`: `second` finishes before `third` is created (statuses now running, succeeded, succeeded); `a_run_pins_the_accounts_hash_and_its_destinations`: `run-pinned` finishes before `run-plain` is created.
- `am-app/tests/gate_cli.rs` `approving_a_tainted_review_needs_its_id_typed`: the second tainted waiting run is in a second project copy; its approval and the resolved-entry count (still 2 in all) follow it.
- `am-e2e/tests/trust/support/server.rs` gains `create_run_of(workflow, steps)`; `rule_15_runs runs_lists_the_run_and_run_by_id_holds_its_steps` (protects: `/runs` lists both runs and `/runs/{id}` the steps, for session and CLI token) makes `older` a run of `wf-older`, keeping `run` on `wf-test`; `rule_15_events a_store_unreadable_for_a_while_does_not_republish_unchanged_rows` (protects: no republish burst after an unreadable store) makes its second running run `wf-other`.
- `am-engine/src/run.rs` unit test helper `take_the_next_version`: each run its own workflow.

R8: `fixtures/golden/so-far/snapshot.txt` gains exactly two lines before `copy: out run <id-1> succeeded`: the notes for D2-Head's fallback `openai › gpt-5-mini` and D1-Head's fallback `anthropic › claude-sonnet-5-5`, each "is left out of this run" because the Account "is not one of this Mac's Accounts". No other line changes.

## Plan Change Log

- 2026-12-01, planner: draft for the owner's money and security stop. No tests or code until Q1–Q7 are answered. The ticket's `risk = "high"` and `hitl = false` are kept. This is a money story, so the manager runs it with the owner's approval of this plan first.

## Review Triage Log

### 2026-12-01 — Review pass (round 1: correctness and adversarial money/security, Opus)
- verdicts: 22 findings (12 correctness, 10 money/security) — no blocker. Owner question: iterations cap counts tries or turns (both reviewers) — asked; owner answered "turns only" (see Owner answers).
- patched in round 2, tests first (items R1–R14 in Implementation Notes): queue overtaken or stuck and one active run per workflow in the writer, Human-only cancel (R1); file part never sent to a fallback in a later turn (R2, DR-231); breaker probe freed on drop or failed reservation, stale answer ignored (R3, R13); no switch after a Stop (R4); no idle wait when no time to retry (R5); attempt-wide failure trail (R6); Ctrl-C cancels a gate-started queued run (R7); left-out fallback notes give the real reason (R8); no claimed retry that was not sent (R9); one repair per turn in the store (R10); restored dropped unit-test cases (R11); unpriced own model refused (R14); Q6 re-check through the real path (R12, already correct).
- rejected: egress refusal settled at its full reservation (over-records, the safe direction; no byte sent is rare and visible as a refused call).

## Design Notes

### Design decisions within the ADs (planner, under the standing rules)

- **Transient classes:**
  - transient: HTTP 408, 425, 429, 500, 502, 503, 504 and 529, and `Network` (connect refused, reset, idle limit, a body cut mid-stream);
  - not transient (switch only): any other HTTP status, `Egress` refusals (blocked, keychain, missing secret, too large), `Protocol` (a stream error event) and `Refusal`;
  - neither retried nor switched: `Unsupported`, `MaxTokens`, `Cancelled`.
  - A per-call timeout switches without a retry (Q2).
- **Constants (code, not config; Deferred):**
  - Backoff is full jitter: `rand(0, min(30 s, 1 s × 2^n))`.
  - `Retry-After` is honoured up to 60 s.
  - The per-call limit is the smaller of 180 s and the time left on the wall clock.
  - The breaker opens after 5 transient failures in a row on an Account, stays open 30 s, then half-opens for one probe.
  - Concurrency is 1 for a reserved local Account or a keyless loopback Account (AD-40: "three branches on one local server queue there"), and 4 for any other Account.
  - The token bucket allows 60 requests a minute with a burst of 10, and none for local Accounts.
- **Sticky link:** once a turn switches, later turns of the same attempt start on the serving link. A new attempt starts at link 0. The money effect is covered by Q1, since each try is priced at its own link.
- **DR-228 (partial output before a switch):** runs stream to `NullSink`, so a failed link's partial text reaches nothing. The failed try's usage settles its own entry (Q1). The run log shows only the switch line. Closed here.
- **Run-log wording** is EXPERIENCE.md's "Fallback used" line: "Claude Haiku timed out; used fallback qwen3-14b."
  - The verb is the switch reason: "timed out", "failed (HTTP 503)", "could not be reached", "refused", or "was skipped (too many recent failures)".
  - Names come from the link's `display`, which `am_domain::routing::display` builds.
  - "Retried" lines read "<display> failed (HTTP 503); retried in 2 s (try 2 of 3)."
- **Failure item words** follow EXPERIENCE.md's "Step failed" line: what happened, what fallback was tried, what was spent (settled plus reserved for the step), and a next action by class:
  - "Start LM Studio, then Re-run step";
  - "Check the Account in Accounts";
  - "Re-run step later";
  - "Choose another fallback".
- **DR-077:** the per-call limit is the Account head timeout. The MCP half stays 3.11's.
- **Iteration cap:** it counts distinct `turn` values, so retries and switches never use up turns.

### Deferred (to add to the register at triage)

- Per-Account settings for concurrency, bucket, retries and breaker (a Structural Seed change plus 4.17 classification). Target: owner.
- The local→cloud switch rule for tainted steps and folder data, when 4.18 lifts the cloud refusal (Q4). Target 4.18; must close yes.
- The per-link AD-30/AD-31 folder-access and cloud-confirmation check that replaces Q5's refusal. Target: epic 12's file-parts story; must close yes.
- The queued run's resume after kill -9. Target 3.9.
- Skipping and logging a duplicate scheduled fire (AD-19). Target: the epic 7 schedules story that first starts runs.

### Register entries folded in

| Id | What this story does | Status after |
|---|---|---|
| DR-077 | Account calls get a per-call limit (the MCP half is retargeted to 3.11) | open, 3.11 |
| DR-110 | Every provider failure ends in a Failure item naming the next action | closed |
| DR-131 | Engine words only; no body text in the reason, item, audit or status | closed |
| DR-179 | Each try is reserved and settled at its serving link's price | closed |
| DR-228 | Run log shows the switch line only (Design decisions) | closed |
| DR-231 | No switch with a `File` part, plus `check_file_parts` per link (Q5) | closed (the follow-up row goes to epic 12) |
| DR-232 | The engine drives the links; each try is its own entry (Q1) | closed |

### Size (owner: code and test lines separately; stop at about 4,000 lines of code)

- **Code: about 2,000 to 2,500 lines.**
  - am-domain: about 80.
  - am-providers: mapping and `Retry-After` about 80, minus `fallback.rs` (−226).
  - am-store: migration 0015 with triggers about 100; commands, readers and audit about 300.
  - am-engine: `limits.rs` about 380; `try_chain`, the per-call limit, `Cap::Provider` and words about 550; the queue about 200.
  - am-app: links and notes about 220; status lines and queued about 180; wiring about 60.
  - testkit faults and jitter: about 120.
- **Tests: about 2,400 to 3,000 lines.**
  - New: `am-engine/tests/retries.rs` about 450; `rate_limits.rs` about 400; `fallback_chain.rs` about 500 (including the moved 2.6 tests); `run_queue.rs` about 300.
  - `am-store/tests/call_tries.rs` about 300, with a version-14 migration fixture.
  - `am-app/tests/run_fallback_cli.rs` about 350.
  - Churn: about 400 lines across about 50 files.
- Under the stop. No split is proposed. Q6 (b) saves about 250 lines of code; Q1 (b) adds about 150.

### Tests-first list

- `retries.rs`: `transient_503_retries_to_the_maximum_with_jittered_backoff`, `non_transient_400_does_not_retry`, `retry_after_is_honoured_and_capped`, `blocked_egress_never_retries`, `cancel_never_retries`, `wall_clock_during_backoff_fails_with_its_cap`.
- `fallback_chain.rs`: `timeout_switches_with_the_run_log_line`, `refusal_switches_and_its_usage_settles`, `failing_fallback_fails_with_a_failure_item_naming_the_next_action`, `each_try_is_priced_at_its_serving_link`, `file_part_refuses_the_switch`, `sticky_link_within_an_attempt`, `retries_do_not_use_up_iterations`, `no_call_settles_twice`, `provider_body_canary_reaches_no_words`.
- `rate_limits.rs`: `two_runs_share_one_local_accounts_concurrency`, `no_reservation_while_waiting`, `breaker_opens_for_every_run_and_half_opens`, `breaker_skip_writes_no_ledger_row`.
- `run_queue.rs`: `second_manual_start_queues_behind_the_active_run`, `queued_run_starts_when_the_gate_run_ends`.
- `call_tries.rs` (store): the new columns are fixed after reserve; `left_*` is set once; version 14 migrates to 15 with old rows NULL; `queued` is accepted only from `QueueRun`.
- `run_fallback_cli.rs`: the first, third and seventh ACs through `agentic run` and `agentic status`; a cloud fallback link is left out with the 4.18 note.

## Verification

**Commands:**
- `cargo nextest run -p am-engine --test retries --test fallback_chain --test rate_limits --test run_queue` -- expected: all pass.
- `cargo nextest run -p am-store --test call_tries` -- expected: pass.
- `cargo nextest run -p am-app --test run_fallback_cli --test run_cli --test gate_tty` -- expected: pass.
- `cargo xtask check-deps` -- expected: am-engine gains no am-providers edge.
- `just check` -- expected: green, `golden_so_far` and the register check included.

**Manual checks:**
- `docs/deferred-register.md`: the seven rows have their new status or target, and the Deferred rows are added.

## Questions for the owner

Each question has numbered options and the planner's pick. The planner decided none of them.

**Q1 (money). One ledger entry per try?**
1. **Every try (first, retry, fallback) is its own `model_calls` row and reservation at the serving link's price, settled from its own usage, or at the reservation without usage. The engine drives the links itself, and 2.6's `FallbackProvider` is retired from runs.**
2. Keep `FallbackProvider` and have it report per-try outcomes through a callback; the engine reserves at the most expensive link's price.
3. One entry per turn, priced at the most expensive link.

Pick 1. It is what DR-179 and DR-232 ask for. The ledger shows what each model really cost, and a failed try's usage is never lost. Options 2 and 3 over-reserve and blur which model was paid.

**Q2 (money). Retry caps.**
1. **Transient errors only. At most 2 retries (3 tries) per link per turn. Backoff starts at 1 s, doubles to a 30 s cap, with full jitter. `Retry-After` is honoured up to 60 s. Nothing runs past the step's wall clock. A timeout switches and is not retried.**
2. The same with 4 retries.
3. No retries on paid links until epic 4's caps exist.

Pick 1. It is the common default, bounded per turn, and the wall clock caps the total. Cloud links cannot run before 4.18 anyway (Q4).

**Q3 (money). Waiting and budgets.**
1. **A turn waits on its limiter, backoff and breaker before it reserves. Waiting holds no money but counts against the step's wall clock. A link skipped by an open breaker writes no ledger row.**
2. Reserve first, then wait. The meter shows queued calls, and epic 4's caps would stop them early.

Pick 1. Money is held only for a call about to be sent, and a skipped link costs nothing.

**Q4 (security). Fallback links before 4.18, and local→cloud.**
1. **Every link passes the seat model's plan-time checks: a reserved local or keyless loopback Account, Key use against the pin, and destinations journaled. A cloud fallback link is left out with a seat note naming 4.18, and the run still starts. 4.18 decides whether a local seat may switch to cloud with tainted or folder data (a new register row).**
2. Refuse the whole run when any link is cloud.
3. Allow cloud links now. Not possible: no key before 4.18.

Pick 1. The owner's local setup keeps working, and nothing leaves the Mac before 4.18.

**Q5 (security, DR-231). File parts and switching.**
1. **Never switch while the request holds a `File` part; the step fails with a Failure item. Each link's `check_file_parts` runs before its reservation. Epic 12 replaces this with the per-link AD-30/AD-31 check.**
2. Build the per-link folder and cloud-confirmation check now. The confirmation does not exist until epic 12.

Pick 1. It is safe and small, and no run builds a file part before epic 12.

**Q6 (ticket intent). What "a second manual start queues" means.**
1. **A journaled queue: the second start writes a `queued` run (it pins its snapshot when it starts), prints that it is queued, and exits 0. The process that ends the active run starts the oldest queued one. `agentic status` shows it. Resume of a queued run is 3.9's.**
2. An in-memory queue in one process only (for `serve` later). A second `agentic run` after the first stopped at a gate would start at once, against AD-19.
3. Refuse the second start in words. This does not meet the verify.

Pick 1. It meets AD-19 across CLI processes (the first run exits at its gate) and keeps runs as journal rows (AD-8). It costs about 250 lines more than option 2.

**Q7 (AD reading). What "tool failure" switches on (AD-19, the epic's AI-fallback constraint).**
1. **Only provider-level failures: a tool call the adapter cannot parse arrives as an error and switches. A tool that runs and errs stays an untrusted result the model reads (3.6), and a ToolGate refusal still fails the step.**
2. Also switch when the model names a tool ToolGate does not know.

Pick 1. It changes no 3.6 behaviour. Option 2 would let a hallucinated tool name spend a second model's money.

## Owner answers (2026-12-01)

Owner, verbatim: "Approve 3.8 with the recommended answers to Q1–Q7, plus: Q2: every try counts against the step and run caps, and no try or fallback starts once a cap is reached, with a test. Q6: a queued run re-checks config and caps when it actually starts, shows as queued in agentic status, and agentic stop can cancel it, with tests. Build on Opus."

- Q1–Q7: the recommended answers above.
- Q2 addition: every try (first, retry, fallback) counts against the step and run caps; no try or fallback starts once a cap is reached. Acceptance test required.
- Q6 addition: a queued run re-checks config and caps when it actually starts (not when queued); `agentic status` shows it as queued; `agentic stop` cancels it. Acceptance tests required.
- Build on Opus (money and security story).
- Q2 clarified (owner, 2026-12-01, verbatim): "Q2: turns only. The iterations cap counts turns, not tries. "Every try counts" applies to the money caps (step and run budgets) and the step's wall-clock limit: every try reserves against them, and no try or fallback starts once one is reached. Keep or add tests for exactly that. Record that this clarifies my earlier Q2 wording." This clarifies the earlier Q2 addition: matrix row 16 stands (retries and switches use no iteration). Tests: `every_try_counts_against_the_caps_and_none_starts_past_one` (every try reserved, wall clock stops further tries and the fallback), `no_try_or_fallback_starts_past_the_iterations_cap` (turns). Step and run money budgets are epic 4's (4.2); DR-240 makes 4.2 test that every try reserves against them and none starts once one is reached.

## Auto Run Result

- Change: retries (transient errors only, 3 tries per model per turn, backoff 1 s doubling to 30 s with jitter, Retry-After up to 60 s, never past the wall clock), per-Account rate limits and a circuit breaker waited before reserving, and an engine-driven fallback chain (2.6's wrapper retired from runs); every try is its own reservation and ledger entry at the serving model's price; a second manual start of a workflow queues, re-checks config and caps when it starts, shows as queued in `agentic status`, and `agentic stop` cancels it; one active run per workflow in the writer.
- Closes DR-110, DR-131, DR-179, DR-228, DR-231, DR-232 (DR-077 half). New: DR-235..DR-240.
- Size: production code about 2,800 lines; tests about 4,000 lines (new files plus edits).
- Reviews: two Opus reviews, no blocker; round 2 fixed 14 items tests first; owner answered the iterations-cap question (turns only).
- Verification: red runs logged before every src change (build and round 2); `just check` 2,073 passed, 8 skipped.
- Residual risk: the queue check across processes relies on the project lock plus the writer refusal; a run left `running` after a crash queues later starts until 3.9 (DR-238).
