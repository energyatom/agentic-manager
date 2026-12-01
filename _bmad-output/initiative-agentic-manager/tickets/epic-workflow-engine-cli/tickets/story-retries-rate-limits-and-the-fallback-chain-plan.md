---
title: 'Retries, rate limits and the fallback chain'
type: feature
ticket: 8
created: '2026-12-01'
status: ready-for-dev
baseline_revision: '5167200169f1e492215660e1169243751957cae5'
route: full
route_source: auto
risk: high
review: ''
review_source: ''
lenses_ran: []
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

## Plan Change Log

- 2026-12-01, planner: draft for the owner's money and security stop. No tests or code until Q1–Q7 are answered. The ticket's `risk = "high"` and `hitl = false` are kept. This is a money story, so the manager runs it with the owner's approval of this plan first.

## Review Triage Log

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
