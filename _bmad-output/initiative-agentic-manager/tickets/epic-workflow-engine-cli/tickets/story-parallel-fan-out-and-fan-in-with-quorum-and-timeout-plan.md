---
title: 'Parallel fan-out and fan-in with quorum and timeout'
type: feature
ticket: 14
created: '2026-12-02'
status: built
baseline_revision: 'e0b66e0d18c0c409cb0f2b8ddb8cd7644ef97413'
route: full
route_source: auto
risk: high
review: ''
review_source: 'owner, 2026-12-02: build on Opus, at most two review rounds; split into 3.14a/3.14b if code passes 3,600 lines'
lenses_ran: []
review_loop_iteration: 0
followup_review_recommended: false
context:
  - '{project-root}/docs/owner-standing-rules.md'
  - '{project-root}/docs/deferred-register.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/architecture-agentic-manager/architecture-agentic-manager.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-workflow-engine-cli/epic-workflow-engine-cli.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/reference-workload.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-workflow-engine-cli/tickets/story-agentic-stop-cancels-running-runs-plan.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-workflow-engine-cli/tickets/story-crash-resume-after-kill-9-plan.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-workflow-engine-cli/tickets/story-context-overflow-pauses-with-a-question-plan.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-workflow-engine-cli/tickets/story-table-write-through-toolgate-plan.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-workflow-engine-cli/tickets/story-row-store-and-history-plan.md'
warnings:
  - oversized
  - 'Approved (owner, 2026-12-02): Q1 to Q3 as recommended, with conditions (Owner answers below); REPLAN R1 to R4 merged as #75 (e0b66e0).'
  - 'Risk stays high (ticket): a step_runs table rebuild (DR-001), two guard relaxations (DR-002, Retry), concurrent branches under one run, money settled by a System join cancel.'
deferred: []
---

<intent-contract>

## Intent

**Story:** 3.14, epic 3 entry 14, "Parallel fan-out and fan-in with quorum and timeout" (`covers = ["R13"]`, `after = [11]`, risk high, hitl false). Binding: AD-8, AD-9, AD-10, AD-19, AD-20, AD-21, AD-24, AD-27, AD-28, AD-36, AD-40, AD-43. The ticket's description and verify (tickets.toml entry 14, restated 2026-11-24) are the spec; this plan does not repeat them.

**Owner's explicit coverage (2026-12-02):** (1) register DR-001 and every entry targeted at 3.14; (2) the open fan-out questions in epic 3's Notes, the ticket, the register and AD-40..AD-44; (3) `table:` on fan-out steps; (4) stop and resume with branches running, under 3.11's rules and AD-8's `waiting_branches --> cancelled`.

**Problem:** a workflow step can only run on one seat. `agentic run` refuses every run-graph key and, since 3.6, refuses a fan-out step that would write a table, so the Company A sample's f2-update cannot run, F1 cannot run past `produce`, and the golden copy has `branches` and `consolidate.join` taken out. The store cannot hold branch rows: `step_runs` is keyed `UNIQUE (run_id, step_key, attempt)` and its `step_runs_never_replaced` trigger keys an attempt the same way (DR-001).

**Approach:**
- **Branch rows (DR-001).** Migration 0020 rebuilds `step_runs` with `branch_key TEXT NOT NULL DEFAULT ''` (`''` = not a branch) and `UNIQUE (run_id, step_key, branch_key, attempt)`, re-creates every trigger on the table, and redefines `step_runs_never_replaced` on the four-part key. It is its own migration and gets its own review lens (owner, 2026-11-24).
- **Run graph.** `CreateRun` inserts one queued row per branch, in declared order. Before the first branch starts, `BeginFanOut` moves the fan-in `queued → waiting_branches` with a persisted `join_deadline`. Branches run concurrently, at most `max_parallel` at once, each with its own child token, its own attempt, its own seat's grants and its own reservations, and each call waits on its Account's limiter.
- **The join.** It is re-evaluated from committed branch rows after each branch commit and at the deadline. One writer command commits each outcome and re-checks the join inside its transaction:
  - `MeetJoin`: the fan-in goes back to `queued`, and unfinished branches end `cancelled` with reason `cancelled_at_join`.
  - `EndJoin`: the run fails (fail, continue), or a Question is raised (ask).
- **Ask.** The Question offers Continue with the finished branches, Retry the failed branches, or Fail the run. Only a person answers it, through `agentic gate` or the API.
- **Fan-in prompt.** Each finished branch output is labelled `branch:<seat-id>` in declared order. It is a `TrustedInput` only from a clean branch; otherwise it goes in the fence. Missing branches are listed by label and reason (Q3).
- **Stop, interrupt, resume.**
  - Stop goes through 3.11's one `StopRun`, now carrying one `StopCall` per branch call in flight.
  - An interrupt writes nothing.
  - Resume re-enters each unfinished branch independently.
- **`table:` on fan-out.** It is allowed: each branch writes under 3.23's rules unchanged. 3.6's warning and run refusal are removed, and f2-update declares `table: table-t1`.

## Boundaries & Constraints

**Always:**
- **Journal first (AD-8):** every fan-out transition commits before the effect it authorises: rows before branches start, `BeginFanOut` before the first branch, the join outcome before the fan-in starts or the run ends. Join state is read from committed rows, never held in memory.
- **One writer check (AD-40, AD-9):**
  - Each branch call's reservation is one `ReserveCall` transaction naming its branch attempt, which carries its own step scope, seat, team and branch key. The ledger row carries the run, team and week; the workflow comes through the run.
  - No cap is checked: that is epic 4 story 2's test.
- **Stop (3.11, owner 2026-12-02; DR-245):** a stop is one Human-only `StopRun` transaction:
  - every running branch and a `waiting_branches` or `waiting_human` fan-in become `cancelled`;
  - every open call is released at zero only when its `sent` mark is `no`, and otherwise settles from reported usage or at its reservation;
  - nothing is re-sent;
  - an open or answered-but-unapplied fan-in Question is closed `run_cancelled`;
  - queued branches stay queued under the cancelled run;
  - only `agentic stop`'s marked request is final. Any other signal writes nothing at any branch's safe point and leaves the run interrupted and resumable.
- **Resume (3.9, AD-40):**
  - each unfinished branch resumes from its own last commit;
  - a `succeeded` branch is never re-run;
  - at most each branch's in-flight call is re-issued;
  - the join is recomputed from the journal, including a deadline that passed while no process ran;
  - ledger totals equal the call list.
- **Taint (AD-10):**
  - a branch's taint is its own;
  - a fan-in is tainted if any branch output it receives is tainted;
  - a tainted branch writes only the declared table;
  - rows carry taint at rest and on readers unchanged;
  - nothing lowers taint.
- **Actors (AD-24):**
  - a branch's tool calls act as `Actor::Seat { seat: <branch seat>, run, step }`;
  - join commits are `System(engine)`;
  - a fan-in Question is answered only by `Actor::Human`;
  - `StopRun` is Human only.
- **Guards relaxed only deliberately:**
  - DR-001: the key and the never-replaced trigger;
  - DR-002: writes may be set on `waiting_human → running` for a fan-in that never started;
  - Q1: Retry's edge.
  - All of them are in migration 0020 alone, each with a named store test and its own review lens. Every other 0007/0010/0012/0015/0019 guard is re-created byte-for-byte.
- **Tests first:** FakeLlm, FakeClock (paused tokio time), `CrashChild` and the Company A sample. The red run is logged before any `src/` change. Build on Opus with at most two review rounds and one squash commit. Stop and report near about 4,000 lines of code.

**Never:**
- No fan-out over a folder (`over_folder`, `routes`, `files`: epic 12 story 23), no hand-off (`handoff`: 3.15), no review by a seat (`review`: 3.16). `agentic run` still refuses those keys.
- No cap check, no Budget ask, no scheduler-loop timer (epic 4); no dynamic fan-out (v1.x).
- No document on a fan-out step: validate's refusal stays, and only the reference to 3.14 in its words changes.
- No new content type, no new `TrustedInput` source, no `Instruction` authored in am-engine.
- No edit of the ticket, epic, architecture, reference workload or UX spines; REPLAN items go to Sofia or the architect.
- No SIGKILL. No change to 3.11's stop request or its rules.

## I/O & Edge-Case Matrix

N = branches, S = succeeded, F = failed (after its fallback chain), U = queued or running, need = N (`all`) or `quorum`.

| # | Scenario | State | Expected | Error handling |
|---|---|---|---|---|
| 1 | All met | F1 copy, 3 branches succeed | Fan-in starts only after the third branch commits. Its journal prompt holds `branch:d1-e1`, `branch:d1-e2`, `branch:d1-e3` in declared order. | — |
| 2 | Quorum met | quorum 2, D1-E3 hangs | `MeetJoin` after two branches. D1-E3 ends `cancelled`/`cancelled_at_join` at its safe point, with its call settled by the rule (Q2). The fan-in lists `branch:d1-e3` missing, "cancelled at quorum". | — |
| 3 | Timeout, fail | all hang past `timeout` | `EndJoin`: unfinished branches `cancelled_at_join`, fan-in `waiting_branches → failed`, run failed, one Failure item naming the missing branches ("timed out") | — |
| 4 | Timeout, continue | S < need at the deadline | As 3 | — |
| 5 | Timeout, ask | all hang | Unfinished branches `cancelled_at_join`. Fan-in `waiting_branches → waiting_human` with one Question naming them and offering `continue_with_finished`, `retry_branches` and `fail_run`. | — |
| 6 | Branch fails, fail | D1-E2 fails | Run failed at once; others `cancelled_at_join`; Failure item names `branch:d1-e2` | — |
| 7 | Branch fails, continue | quorum 2, D1-E2 fails, two succeed | Join met at quorum; D1-E2 listed missing, "failed" | — |
| 8 | Continue, quorum unreachable | S + U < need | As 6 (fail), worded "the quorum can no longer be met" | — |
| 9 | Branch fails, ask | D1-E2 fails while others run | Wait until U = 0 (the timeout still applies), then the Question | — |
| 10 | Answer Continue | Question resolved by a person | Fan-in `waiting_human → running`, journaling its start, inputs, prompt and writes (DR-002). It reads only the succeeded branches, with the rest listed missing. | — |
| 11 | Answer Retry | Question resolved | New queued attempts (attempt + 1) of only the failed or cancelled branches. Fan-in `waiting_human → waiting_branches` with a new deadline (Q1). Succeeded branches are never re-run. | — |
| 12 | Retry fails again | Retried branch fails | No second Question on that fan-in attempt: the policy acts as `fail`, with a Failure item | — |
| 13 | Answer Fail | Question resolved | Fan-in and run failed | — |
| 14 | Non-person answer | System, Seat, Assistant, Import | Refused; nothing changes | Refused |
| 15 | No fan-in | f2-update's last step | The run waits for every branch. It succeeds only if all branches succeeded; otherwise it fails with one Failure item naming the failed branches. No branch is cancelled for another's failure. | — |
| 16 | `max_parallel` | 4 seats, `max_parallel: 2` | At most two branches `running` at once; the others start as permits free | — |
| 17 | One Account | 3 branches, local Account, concurrency 1 | Calls never overlap on that Account | — |
| 18 | Different Accounts | 3 branches, 3 Accounts | Calls overlap in time under FakeClock | — |
| 19 | Branch table write | f2-update, four branches, `table: table-t1` | Each `table_write` lands. Its after-image names its own branch step run, seat and `call_seq` (from 1 per branch), and the result is `EngineResult`. | — |
| 20 | Repeat in a branch | Same `call_seq` repeated | Writes once (idempotency key = branch step run + call_seq) | — |
| 21 | Row conflict | Two branches update one row at version v | One lands; the other gets the stale-version error as `UntrustedData` (taints that branch); the row gains one version | — |
| 22 | Other table | A branch calls `table_write` on another table | Refused and audited | Refused |
| 23 | Validate table | `table:` on a fan-out step with a seat outside the table's team, or with Tables off | `agentic validate` error with file, line and fix | Error |
| 24 | Tainted branch | D1-E2 reads untrusted content | D1-E2 tainted; its rows tainted at rest; its output fenced in the fan-in; fan-in tainted. D1-E1 and D1-E3 stay clean. | — |
| 25 | Stop mid-fan-out | `agentic stop`, 3 branches streaming | One `StopRun` within 1 s: every branch `cancelled`, each call settled or released by the rule, fan-in `waiting_branches → cancelled`, run cancelled | — |
| 26 | Stop at a fan-in Question | Question open or answered-unapplied | Run cancelled; item closed `run_cancelled`; `agentic gate` and the API refuse it in words | Refused |
| 27 | Stop with queued branches | `max_parallel: 1` | Queued branches stay queued under the cancelled run and never start | — |
| 28 | Interrupt | SIGINT, SIGHUP or plain SIGTERM | No branch writes at its safe point; run interrupted; `agentic resume` completes it | — |
| 29 | Kill at every commit | kill -9 at each commit n of a 3-branch run | Resume completes. No succeeded branch re-runs. Each branch re-issues at most one call. Ledger totals equal the call list. | — |
| 30 | Deadline passed while dead | Resume after the deadline | Join evaluated at once by its timeout policy | — |
| 31 | Kill after `MeetJoin` | Fan-in queued, branch rows `cancelled_at_join` | Resume starts the fan-in; never resumes a cancelled branch | — |
| 32 | Join race | A branch commits `succeeded` between the evaluation and `MeetJoin` | The writer re-checks: that branch is never cancelled, and the join decision stands from committed rows | — |
| 33 | Validate run-graph keys | Bad `seats`, `join`, `max_parallel` | Errors with file, line and fix (I/O in Tasks V1–V5) | Error |

</intent-contract>

## Fan-out questions found, and answers

| # | Source | Question | Answer in this plan |
|---|---|---|---|
| A1 | Register DR-001; epic Notes (Open question, no-requeue REPLAN) | Branch rows clash with `step_runs_never_replaced` and migration 0007's `UNIQUE (run_id, step_key, attempt)`. | **Resolved: D1.** Migration 0020 rebuilds `step_runs` with `branch_key` in the key and redefines the trigger. Its own migration, with its own review lens, as the owner ordered. Closes DR-001. |
| A2 | DR-002; same Note | `step_runs_writes_set_at_start` allows writes only on `queued → running`, so AD-8's `waiting_branches → waiting_human → running` cannot set seat, table or document. | **Resolved: D7.** 0020 also allows the move `waiting_human → running` for an attempt with no `started_at`, seat, table or document: a fan-in that never started, answered Continue. 0012's document trigger gets the same exception. Closes DR-002. |
| A3 | DR-003 | `looped_back → queued` is read as a new attempt row, never a same-row move. | **Kept.** A Retry is also a new attempt row (attempt + 1, same `branch_key`). Closes DR-003 (reading kept). |
| A4 | Epic Notes (Open question, 2026-11-24 re-slice) | f2-update's fan-out is the last step with no fan-in: when does the run end, and what does one failed branch do? | **Settled within AD-40: D10.** An implicit join of every branch with no timeout. The run succeeds only if every branch succeeded; otherwise it fails with one Failure item. No branch is cancelled for another's failure, so each share's writes finish. `workflow_completed` (4.15) fires only on success. |
| A5 | Ticket and epic Notes (Resolved 2026-11-24) | Which declaration lets a fan-out branch write its table? | `table:` on the fan-out step (D11). |
| A6 | AD-40/AD-8 vs the ticket's `ask` Retry | AD-8 has no edge back from `waiting_human` for a fan-in Retry. | **Owner Q1** (AD change). |
| A7 | AD-20/AD-9 | A quorum or timeout cancels branches "and they settle per AD-9", but AD-9's release-at-zero sentence is written for a Human stop. | **Owner Q2** (money). |
| A8 | AD-27/AD-10 | Missing branches are "listed by label and reason", but no content type is named for engine-chosen words. | **Owner Q3** (trust type wall). |
| A9 | DR-163 | `Actor::Seat` has no attempt id, so concurrent attempts of one step cannot be told apart. | **Resolved: D12.** Concurrent attempts of one step exist only as branches, and each branch's seat is its `branch_key` (seats in a fan-out are distinct by validate). `Seat { seat, run, step }` plus the row's `step_run_id` names the attempt. Proven by F28. Closes DR-163. |
| A10 | DR-126 | The loop-back maximum and the caps are checked before the write, not in the writer transaction; a race needs concurrent branches. | **Resolved for 3.14: D13.** Every counted quantity (iterations, tool calls, loop-backs) is per attempt, and each attempt has exactly one driver future. A fan-out step may not declare `loop_back` (validate). The join decision itself is re-checked inside the writer (row 32). F29 proves no counter is shared across branches. DR-126 is closed for branches; per-branch `max_returns` by a reviewer is 3.16's (AD-36), noted on DR-126 and retargeted to 3.16. |
| A11 | DR-245 | A stop with branches running or a fan-in waiting must go through 3.11's one `StopRun`. | **Resolved: D14.** Closes DR-245. |
| A12 | DR-013 | The run-graph keys are accepted unchecked. | **3.14's share** (`seats`, `join`, `max_parallel`) is checked in V1–V5. DR-013's target narrows to 3.15, 3.16 and 4.15 (and 12.23 for `over_folder`/`routes`/`files`: R3 asks Sofia). |
| A13 | Golden copy rule (epic Notes, 2026-11-25) | 3.14 restores `branches` and `consolidate.join`. | `golden.json` loses both entries, `workflow.yaml` gains them, and both expected results move in this commit (D16). |

## Decisions this plan takes (engineering; the owner may overrule)

| # | Point | Decision | Why |
|---|---|---|---|
| D1 | Branch key (DR-001) | **Migration 0020:** rebuild `step_runs` with `branch_key TEXT NOT NULL DEFAULT ''` and a CHECK (`''` or a config id); `UNIQUE (run_id, step_key, branch_key, attempt)`. Re-create every trigger on `step_runs` from 0007, 0010, 0011, 0012, 0015 and 0019 verbatim, except `step_runs_never_replaced`, which keys on the four parts. `step_runs_identity_fixed` adds `branch_key`. Foreign keys checked before commit, with AD-7's pre-migration copy, as 0007 did. S1 compares `sqlite_master` trigger SQL before and after, so only the listed changes differ. | `NULL` would make the UNIQUE key useless in SQLite; `''` keeps every old row valid. A rebuild is the only way to change a UNIQUE key. |
| D2 | When branch rows exist | `CreateRun.steps` becomes `Vec<NewStep { key, branch_key }>`, one queued row per branch in declared order (seq shared by the step). | Resume and stop read them from the journal from the start (AD-8). |
| D3 | Fan-in wait and deadline | `BeginFanOut { fan_in }` (System engine), committed before the first branch starts: fan-in `queued → waiting_branches`, with `join_deadline = now + timeout` (new column, set only on entering `waiting_branches`, refused otherwise). With no fan-in, nothing is written. | AD-40: the deadline is persisted. The timeout runs from the fan-out's start. |
| D4 | Who waits for the deadline | Until epic 4 story 1, the driving process sleeps until the persisted deadline (tokio time, FakeClock in tests). After a kill, resume reads the deadline. A new register entry for 4.1 moves the deadline into the scheduler loop (AD-18). | No scheduler loop drives runs yet (AD-20 interim). |
| D5 | Join outcomes | `MeetJoin { fan_in, cancel: Vec<BranchCancel { step_run_id, call: Option<StopCall> }> }` and `EndJoin { fan_in, outcome: Fail { item } \| Ask { item }, cancel }`. Each re-reads the branch rows in its transaction and refuses (no change) if the join no longer decides that way. A branch that committed `succeeded` meanwhile is never cancelled. Cancelled branches end `cancelled` with `ended_reason = 'cancelled_at_join'` (new column, CHECK one value, set once with the move). Their open calls follow Q2; their issued tool calls fail untrusted. | AD-40: join state is derived from committed rows, and the decision is checked in the writer (DR-126's lesson). |
| D6 | Policies | The order on each evaluation is: (1) S ≥ need → met; (2) F ≥ 1 and `fail` → fail; (3) S + U < need → `continue`: fail, `ask`: wait for U = 0, then ask; (4) deadline passed → cancel U, then `fail`/`continue`: fail, `ask`: ask. The default `on_branch_failure` is `fail`; `continue` needs `wait: quorum` (validate). | AD-40 with the ticket's verify; one deterministic table (matrix 1–9). |
| D7 | Continue (DR-002) | The answer (Human) moves the fan-in `waiting_human → running` (AD-8 "Human resolves", as 3.4 and 3.10 do). The engine then sends `StartAttempt` for that never-started running attempt, journaling inputs, prompt and writes. 0020's writes and document triggers accept `waiting_human → running` or `running → running` only while `started_at` is NULL and the writes are NULL. Store test S12. | The relaxation DR-002 names, deliberate and narrow. |
| D8 | Retry (owner Q1, with the owner's condition) | Through story 3.4's Human-only path: a person answers the fan-in Question `retry_branches` (`answer_question`, `Actor::Human` only; `agentic gate` or the API). The answer records the choice and leaves the fan-in `waiting_human` (unapplied). When it is pressed, the engine's apply (`continue_run`, as 3.4) re-checks **config** (the run's pinned snapshot must equal the project's, AD-16; otherwise `ConfigChanged`, nothing written, the answer stays unapplied) and **caps**: one Retry per fan-in attempt (the store refuses a second), each retried branch's step limits from the pinned plan, and the run's workflow caps from the pinned snapshot (no money cap is checked in epic 3; epic 4 story 2's cap check runs at each retried branch's reservations, as at every call: register entry). It then commits `RetryBranches` as `System(engine)`: attempt + 1 of each `failed` or `cancelled_at_join` branch (queued, same `branch_key`) and the fan-in `waiting_human → waiting_branches` with a new deadline, in one transaction (AD-8 as amended by #75). A later failure acts as `fail` (row 12). | Owner Q1 and its condition; AD-8 as amended. |
| D9 | Fan-in Question | Kind `question`; choices `continue_with_finished`, `retry_branches`, `fail_run` (0020 re-creates `inbox_items_choices_made` with these three added to 3.10's two). New `QuestionChoice` variants; the body names each missing branch by label and reason. Answered through 3.10's `answer_question` path (Human only); applied by `gate::apply_answer` for fan-in choices. | One Question shape; 3.10's checks reused. |
| D10 | Fan-out with no fan-in (A4) | An implicit join of every branch with no deadline: the run ends when U = 0, `succeeded` only if every branch succeeded, else `failed` with one Failure item naming the failed branches. No cancellation. | Within AD-40; keeps each share's writes; 4.15's `only_if: succeeded` stays meaningful. |
| D11 | `table:` on fan-out | Allowed. Each branch's `StartAttempt` journals `seat = <branch seat>` and `writes_table = <declared table>`. ToolGate gets the branch seat's grants and team (`step_tools` per branch). 3.23's row writer, idempotency (branch step run, call_seq), stale-version refusal, `EngineResult`, untrusted errors and taint rules are unchanged. Validate refuses `table:` on a fan-out step when any seat is outside the table's team or lacks the Tables grant, with file, line and fix. A seat that holds `table_write` on a fan-out step with no `table:` is no longer a warning: `table_write` is simply not offered, as on a one-seat step. `am_config::fan_out_table_refusal`, `fan_out_table_words` and run.rs's row-40 check are removed. `templates/samples/company-a/workflows/f2-update.yaml` gains `table: table-t1`. | The ticket; AD-21 and AD-10 unchanged. |
| D12 | DR-163 | Closed by proof, no `Actor` change (A9). | — |
| D13 | DR-126 | Closed for branches by proof and F29; retargeted to 3.16 for per-branch reviewer returns (A10). | — |
| D14 | Stop with branches (DR-245) | `StopRun.call: Option<StopCall>` becomes `calls: Vec<StopCall>`: the engine cancels every branch token, collects each branch's in-flight call state within `STOP_GRACE` (in parallel, so still under 1 s), and commits one `StopRun`. In `stop.rs` the status list gains `waiting_branches` (AD-8 as amended). The item-close query gains a fan-in Question that is open, or answered and unapplied (fan-in `running`, `started_at` NULL). `waits()` and `interrupted_runs` treat `waiting_branches` as not waiting on a person. An interrupt: every branch returns `Interrupted` and nothing is written. The 3.11 tests change only `call: None` → `calls: vec![]`. | 3.11's owner rules, applied per branch. |
| D15 | Driver shape | `Run::drive` keeps "the journal decides". A fan-out step runs as one coordinator future that drives its branch futures concurrently (`futures-util`'s `FuturesUnordered`, already pinned in the workspace; am-engine adds it as a workspace dependency, a Stack crate, no new dependency) under a `tokio::sync::Semaphore(max_parallel)`. Each branch future is today's `run_step`/`resume_step` with a `BranchPlan` (its `StepPlan` for one seat) and a child token, and owns its own `Progress`. `latest()` keys on (step, branch). The run's one `Mutex<Reader>` is never held across an await (as today). Tool calls act as the branch seat. | No `'static` spawn needed; one task, deterministic under FakeClock. |
| D16 | Golden | `fixtures/golden/so-far/golden.json` drops `consolidate.join` and the `branches` step. `workflow.yaml` regains them. `snapshot.txt` and the real F1's pinned refusal (now only the `handoff` keys) move in this commit. The drift test stays green. | The owner's golden-copy rule. |
| D17 | Lineage (AD-43) | The fan-in's `StartAttempt` journals one `branch_output` input per finished branch (`from_step_run` = the branch attempt, label `branch:<seat>`, its taint) and one `branch_missing` input per missing branch (its latest attempt, label, reason). A branch journals the shared `step_output` input from the previous step. | Lineage is computed from `step_inputs` (3.17). |
| D18 | Plan types (changed at build start, Plan Change Log) | am-config `Step` gains `join: Option<Join>` and `max_parallel: u32`. am-engine `StepPlan` is **unchanged** (110 literals); `RunPlan` gains `fan_outs: Vec<FanOutPlan>` (about 17 literals, built by helpers), one per fan-out step: its key, one `StepPlan` per branch (that seat's model chain, price, grants, team and system parts; `seat` = the branch key), `max_parallel` and `join: Option<JoinPlan>` (with Q3's missing notes). The fan-out key stays in `RunPlan.steps` in order (its entry is the first branch's plan; the engine reads `fan_outs` for that key). am-app refuses a branch seat with no model or price before any row. | AD-4: am-engine reads no config; least churn. |

## Code Map

Rechecked against 0f23d79 (3.11 on main; migration 0019 is the latest; this story adds 0020).

- **`crates/am-store/migrations/0020_fan_out.sql`** (new; D1, D3, D5, D7, D8, D9):
  - the `step_runs` rebuild, with `branch_key`, `join_deadline` and `ended_reason`;
  - every `step_runs` trigger re-created, copied from 0007 L30, 0010 L161-213, 0011 (the `step_inputs_row_taints_reader` UPDATE target stays valid), 0012 L72-95, 0019;
  - the redefined `step_runs_never_replaced`;
  - the relaxed `step_runs_writes_set_at_start` and `step_runs_document_set_at_start` (D7);
  - the Retry edge trigger (Q1), allowing `waiting_human → waiting_branches` only for a never-started attempt;
  - `join_deadline` set only on entering `waiting_branches`;
  - `inbox_items_choices_made` re-created with the three new ids.
- **`crates/am-store/src/lib.rs`:**
  - `WriteCommand` (L296-760): `CreateRun.steps` → `Vec<NewStep>`; new `BeginFanOut`, `MeetJoin`, `EndJoin`; `StopRun.call` → `calls`.
  - `exec` match arms.
  - The no-change list (L754 region).
  - `StepRow` (L3769) gains `branch_key`, `join_deadline`, `ended_reason`.
  - `LedgerRow` (L4024) gains read-only `step_run_id`, `branch_key`, `seat`, `workflow` (joined).
  - `StartAttempt` accepts D7's never-started running fan-in.
- **`crates/am-store/src/stop.rs`** (`stop_run` L84-292, `waits` L294): D14.
- **`crates/am-store/src/overflow.rs`** (answer path L277-292): fan-in choices (D7, D8, D9).
- **`crates/am-store/src/resume.rs`** (`interrupted_runs` L336): `waiting_branches` counts as interrupted when no person is awaited.
- **`crates/am-store/src/ledger.rs`:** unchanged (no money semantics change; scopes are read by joins).
- **`crates/am-domain/src/inbox.rs`:** `StepStatus::WaitingBranches` (L159), `QuestionChoice` (L123) gains three variants.
- **`crates/am-config/src/{entities.rs (Step L343-405), kinds.rs (RUN_GRAPH_KEYS L2240, declared_seats L2259, document_checks L2451, L2584-2680), writes.rs (remove L17-49), refs.rs (L108)}`:**
  - `join` and `max_parallel` parsed and checked (V1–V6);
  - `seats` is no longer a run-graph key that `agentic run` refuses;
  - `join` and `max_parallel` move out of `run_graph` (as 3.3 did for `loop_back`);
  - `over_folder`, `routes`, `files`, `handoff` and `review` stay.
- **`crates/am-engine/src/run.rs`:**
  - `StepPlan` (L243), `latest` (L1272), `drive` (L1495), `inputs_of` (L1625), `run_on` and `CreateRun` (L728);
  - new `fanout.rs` holding the coordinator, the join evaluator (a pure function over rows plus the deadline, unit-tested), the deadline wait, `BranchCancel` collection, and fan-in inputs and missing notes;
  - `stop()` gathers per-branch `StopCall`s (D14);
  - the `Ended` and `StepEnd` mapping for waiting at a fan-in Question.
- **`crates/am-engine/src/resume.rs`** (L240-330): open calls of every branch marked lost (unchanged rule); the `Running` branch rows resumed concurrently through the coordinator; leftover running branches after `MeetJoin`/`EndJoin` cancelled at join, never resumed (row 31).
- **`crates/am-engine/src/gate.rs`** (`apply_answer` L183): fan-in choices.
- **`crates/am-engine/src/stop.rs`:** `asked_through` unchanged; the driven run stays one run id.
- **`crates/am-engine/Cargo.toml`:** `futures-util.workspace = true` (D15; pinned `=0.3.34` in the workspace).
- **`crates/am-app/src/run.rs`:**
  - `not_honoured` (L374): `seats`, `join` and `max_parallel` honoured;
  - remove the row-40 loop (L525-533);
  - the `step.seat` requirement (L556) becomes "a seat, or `seats:`";
  - build the `BranchPlan`s and the `JoinPlan`;
  - build Q3's `missing_notes` with `Instruction::authored` (run.rs is an `INSTRUCTION_SITES` file).
- **`crates/am-app/src/gate.rs`** (L64, L1105): fan-in choices, words; no more "(3.10, 3.14)".
- **`crates/am-server/src/inbox.rs`, `crates/am-api`:** the three choice ids in the DTO; no route change.
- **`templates/samples/company-a/workflows/f2-update.yaml`:** `table: table-t1`.
- **`fixtures/golden/so-far/{golden.json, workflow.yaml, snapshot.txt, scripts/*.json}`:** D16.
- **`crates/am-testkit`:** `ScriptedTurn::hang` (never answers until cancelled), a per-seat script router for FakeLlm, and a FakeLlm request-time log (start and end) for the overlap assertions. These are test tooling and land with the build (phase 2); the red run shows them as missing APIs.
- **`docs/deferred-register.md`:** close DR-001, 002, 003, 163 and 245; DR-126 closed for branches and retargeted to 3.16; DR-013 narrowed; new entries per Tasks.
- **Do not change:**
  - the 0013/0015/0019 money triggers, `ledger.rs` amounts, 3.11's stop request (`stop_request.rs`, `stop_watch.rs`), `CancelInterruptedRun` and `CancelQueuedRun`;
  - `TrustedInput`/`EngineResult` constructors;
  - `INSTRUCTION_SITES`;
  - the one-seat path's behaviour, which 3.3 to 3.11 tests pin.
- **Existing tests that change** (each listed in Implementation Notes; no assertion weakened):
  - `crates/am-app/tests/run_rows.rs` L416-535 (row 40 → C1);
  - `crates/am-config/tests/step_writes.rs` L23-430 (fan-out warning → V6/V7);
  - `crates/am-app/tests/user_accounts.rs` L1204-1208 (sample warning gone);
  - `crates/am-app/tests/gate_cli.rs` L548, L1395-1421 (3.14 words);
  - `crates/am-app/tests/resume_cli.rs` L391-453 (`waiting_branches` now resumable when no person waits);
  - `crates/am-store/tests/rows.rs` L3142-3345 (guards re-run against 0020, unchanged expectations except the documented relaxations);
  - 3.11's `StopRun` literals (`call` → `calls`);
  - `SCHEMA_VERSION` 19 → 20;
  - the golden snapshot and pinned refusal.

## Tasks & Acceptance

**Execution:**
- [ ] Owner answers Q1–Q3. REPLAN R1–R4 land in one documents-only PR (`--no-verify` in its worktree). Status moves to ready-for-dev.
- [ ] **Tests first** (no `src/` change, am-testkit included). The red run is logged under `## Implementation Notes` → `Red run`.
- [ ] `0020_fan_out.sql`, `lib.rs`, `stop.rs`, `overflow.rs`, `resume.rs` (am-store): D1–D3, D5, D7–D9, D14.
- [ ] am-domain: `StepStatus::WaitingBranches`, `QuestionChoice` variants.
- [ ] am-config: V1–V6, D11, D18; remove `writes.rs`'s refusal.
- [ ] am-engine: `fanout.rs`, `run.rs`, `resume.rs`, `gate.rs`, `Cargo.toml` (D4–D6, D8, D10, D14, D15, D17).
- [ ] am-app: `run.rs`, `gate.rs` (D11, D18, Q3); am-server/am-api choice ids.
- [ ] Templates and golden fixtures (D11, D16); register edits (A1–A12) and the new entries:
  - deadline timer → 4.1 (D4);
  - one Retry per fan-in attempt (D8), owner may widen;
  - 12.23 builds the folder fan-out on `BeginFanOut`/`MeetJoin`.
- [ ] Two review rounds on Opus: (1) correctness and concurrency; (2) adversarial money, taint and authority, plus the migration 0020 lens (owner, 2026-11-24: its own review). Triage is logged. One squash commit.

**Acceptance tests (each written first and seen failing):**

*`crates/am-store/tests/fanout_store.rs`*
- S1 `migration_0020_keeps_every_step_run_and_re_creates_every_trigger_but_the_listed_ones`
- S2 `branch_rows_of_one_step_coexist_and_one_branch_attempt_is_never_replaced` (DR-001: insert, `INSERT OR REPLACE` by id, rowid and the four-part key)
- S3 `a_step_with_no_branch_keeps_its_three_part_identity`
- S4 `a_branch_key_is_a_config_id_set_at_insert_and_never_changed`
- S5 `create_run_inserts_one_queued_row_per_branch_in_declared_order`
- S6 `begin_fan_out_moves_the_fan_in_to_waiting_branches_with_its_deadline_once`
- S7 `meet_join_is_refused_unless_the_committed_branch_rows_meet_it`
- S8 `meet_join_requeues_the_fan_in_and_cancels_unfinished_branches_at_join_in_one_transaction`
- S9 `a_join_cancel_releases_only_a_call_whose_sent_mark_is_no_and_settles_every_other_at_its_reservation` (Q2)
- S10 `a_branch_that_succeeded_before_the_join_committed_is_never_cancelled`
- S11 `end_join_fails_the_fan_in_and_the_run_with_one_failure_item_naming_the_missing_branches`
- S12 `end_join_ask_raises_one_question_offering_continue_retry_and_fail`
- S13 `a_continue_answer_lets_only_a_never_started_fan_in_journal_its_writes` (DR-002; a started attempt refused)
- S14 `a_retry_answer_queues_only_the_failed_and_cancelled_branches_and_waits_again_with_a_new_deadline` (Q1)
- S15 `no_attempt_goes_back_to_waiting_branches_but_a_never_started_fan_in_on_retry`
- S16 `a_fail_answer_fails_the_fan_in_and_the_run`
- S17 `a_fan_in_question_is_answered_only_by_a_person`
- S18 `stop_run_cancels_every_running_branch_and_the_waiting_fan_in_and_settles_each_call_by_the_rule` (DR-245)
- S19 `stop_run_closes_an_open_or_answered_unapplied_fan_in_question_run_cancelled`
- S20 `a_branch_reservation_names_its_own_step_scope_and_the_shared_run_seat_workflow_and_company_scopes`
- S21 `interrupted_runs_holds_a_run_waiting_for_branches_and_not_one_waiting_on_its_fan_in_question`
- S22 `schema_is_version_20`

*`crates/am-config/tests/fanout_validate.rs`*
- V1 `seats_are_two_to_eight_distinct_known_seats_each_with_a_model`
- V2 `max_parallel_is_one_to_eight_and_defaults_to_four`
- V3 `join_from_wait_quorum_timeout_and_on_branch_failure_are_checked_with_file_line_and_fix` (from = the preceding fan-out step; `quorum` 1..=N, required with `wait: quorum`; timeout over 0 and at most 24 h, default 30 min; `continue` needs a quorum; default `fail`)
- V4 `a_fan_out_step_is_followed_by_its_fan_in_or_is_the_last_step`
- V5 `a_fan_out_step_declares_no_seat_loop_back_gate_max_returns_or_document`
- V6 `table_on_a_fan_out_step_is_refused_when_a_seat_is_outside_its_team_or_has_tables_off`
- V7 `the_templates_validate_with_no_fan_out_table_warning`

*`crates/am-e2e/tests/engine/fanout_join.rs`* (Company A sample, FakeLlm, one script per seat)
- F1 `the_fan_in_starts_after_all_three_branches_and_reads_them_labelled_in_declared_order`
- F2 `with_quorum_two_a_hung_branch_ends_cancelled_at_join_with_its_call_settled`
- F3 `all_branches_hung_the_timeout_fails_the_run_under_fail_naming_the_missing_branches`
- F4 `all_branches_hung_the_timeout_raises_a_question_under_ask_naming_the_missing_branches`
- F5 `a_quorum_that_can_no_longer_be_met_fails_the_run_under_continue`

*`crates/am-e2e/tests/engine/fanout_branch_failure.rs`*
- F6 `a_branch_failing_after_its_fallback_fails_the_run_under_fail`
- F7 `a_branch_failing_continues_at_quorum_under_continue_and_is_named_missing`
- F8 `a_branch_failing_raises_a_question_under_ask_once_no_branch_runs`
- F9 `retry_re_runs_only_the_failed_branch_and_never_a_succeeded_one`
- F10 `continue_runs_the_fan_in_with_the_finished_branches_and_names_the_missing`
- F11 `fail_fails_the_run`
- F12 `a_retried_branch_failing_again_fails_the_run_with_no_second_question`

*`crates/am-e2e/tests/engine/fanout_reservations.rs`*
- F13 `each_branch_call_writes_one_reservation_against_its_step_scope_and_the_shared_scopes_in_one_writer_transaction`

*`crates/am-e2e/tests/engine/fanout_stop.rs`*
- F14 `a_stop_mid_fan_out_ends_every_branch_within_one_second_at_a_safe_point` (one `StopRun`, every call settled or released by the rule, fan-in `cancelled`)
- F15 `a_stop_before_a_branch_marks_its_call_sent_releases_it_and_sends_nothing`
- F16 `an_interrupt_mid_fan_out_writes_nothing_and_resume_completes_the_run`
- F17 `a_stop_with_queued_branches_starts_none_of_them`

*`crates/am-e2e/tests/engine/fanout_resume_kill.rs`*
- F18 `a_kill_at_every_commit_of_a_fan_out_run_resumes_to_completion_without_re_running_a_finished_branch` (≤ one re-issue per branch; ledger totals equal the call list)
- F19 `a_deadline_that_passed_while_no_process_ran_applies_the_timeout_policy_on_resume`
- F20 `a_kill_after_the_join_met_never_resumes_a_branch_cancelled_at_join`

*`crates/am-e2e/tests/engine/fanout_parallel.rs`*
- F21 `branch_calls_on_different_accounts_overlap_in_time`
- F22 `three_branches_on_one_account_respect_its_concurrency_limit`
- F23 `max_parallel_bounds_the_branches_running_at_once`

*`crates/am-e2e/tests/engine/fanout_table_write.rs`* (f2-update, four branches)
- F24 `each_branch_writes_table_t1_through_toolgate_naming_its_own_step_run_seat_and_call_sequence`
- F25 `a_call_repeated_within_one_branch_writes_once`
- F26 `two_branches_updating_one_row_at_one_version_one_lands_and_the_other_gets_a_stale_version_as_untrusted`
- F27 `a_branch_naming_another_table_is_refused_and_audited`
- F28 `concurrent_branch_writes_are_told_apart_by_seat_and_step_run` (DR-163)
- F29 `no_cap_counter_is_shared_between_branches` (DR-126)
- F30 `a_fan_out_with_no_fan_in_ends_when_every_branch_finished_and_succeeds_only_if_all_did` (D10)

*`crates/am-e2e/tests/engine/fanout_lineage.rs`*
- F31 `the_fan_in_journals_one_branch_output_edge_per_finished_branch_and_one_missing_edge_per_missing_branch`

*`crates/am-e2e/tests/trust/taint_fanout.rs`*
- T1 `a_tainted_branch_output_is_fenced_and_taints_the_fan_in_while_clean_branches_stay_clean`
- T2 `a_tainted_branch_writes_only_the_declared_table_and_its_rows_are_tainted_at_rest`
- T3 `the_missing_branch_list_carries_no_branch_or_model_text` (Q3: ids and fixed words only)
- T4 `a_branch_id_cannot_inject_other_text` (Q3 owner condition)

*`crates/am-e2e/tests/trust/rule_15_inbox_fan_in.rs`*
- R1 `a_fan_in_question_is_answered_over_the_api_only_by_a_person_and_refused_once_closed`

*`crates/am-app/tests/fanout_cli.rs`*
- C1 `agentic_run_of_f2_update_is_no_longer_refused_and_validate_prints_no_fan_out_warning`
- C2 `agentic_gate_answers_a_fan_in_question_continue_and_the_run_goes_on`
- C3 `agentic_gate_retry_re_runs_only_the_failed_branch`
- C4 `agentic_stop_mid_fan_out_cancels_every_branch_within_one_second` (macOS-gated, as 3.11's signal tests)
- C5 `kill_mid_fan_out_then_agentic_resume_completes`

*`crates/am-e2e/tests/golden/golden_so_far.rs`* (existing, updated in this commit): the copy runs `branches` and the fan-in, and the real F1's refusal names only `handoff`.

**Acceptance Criteria:**
- Given F1's copy on FakeLlm, when it runs, then D1-Head's fan-in starts only after D1-E1, D1-E2 and D1-E3 committed, and its journaled prompt holds `branch:d1-e1`, `branch:d1-e2` and `branch:d1-e3` in that order.
- Given a quorum, a timeout or a branch failure, then the run follows `on_branch_failure` exactly as matrix rows 2–13. Every branch cancelled at the join is `cancelled_at_join`, with its call settled or released by the owner's rule.
- Given a fan-in Question, then only a person answers it, through `agentic gate` or the API, and Retry re-runs only the branches that did not succeed.
- Given any branch call, then exactly one reservation row is written in one writer transaction, naming its own branch step scope and the shared run, seat, workflow and company scopes.
- Given `agentic stop` mid-fan-out, then within 1 s every branch and the fan-in are `cancelled` in one Human `StopRun` with no reservation open. Given any other signal, then nothing is written and `agentic resume` completes the run.
- Given kill -9 at any commit of a fan-out run, then resume completes it, never re-runs a succeeded branch, re-issues at most each branch's in-flight call, and the ledger totals equal the call list.
- Given f2-update, then its four branches each write `table-t1` through ToolGate under 3.23's rules, a row conflict leaves exactly one new version, and `agentic validate` over `templates/` prints no fan-out table warning.
- Given a tainted branch, then only that branch, its rows and the fan-in are tainted.
- Given the tree, then `just check` is green and `golden_so_far` matches its moved snapshot.

## Design Notes

**Why rebuild `step_runs` (D1) rather than encode the branch elsewhere.**
- A synthetic step key (`update#d2-e1`) would break every reader that matches plan keys.
- Numbering branches as attempts would break loop-back and return counting (AD-36).
- `branch_key` is AD-8's own word.
- 0007 already rebuilt this table the same way, under AD-7's copy and a foreign-key check.
- The risk is a trigger lost in the rebuild. S1 diffs `sqlite_master` so that cannot pass silently.

**The join is decided twice, on purpose.** The coordinator evaluates from a read to decide what to cancel and to collect `StopCall`s within `STOP_GRACE`. The writer then re-evaluates from committed rows in the transaction and refuses a decision the rows no longer support. A branch that won the race keeps its success (row 32). This is the "one writer check" AD-40 asks for, and the DR-126 lesson applied where branches do share state.

**Stop and join cancel share one shape.** Each branch future, on its token, returns at its safe point either nothing (no call open), `StopCall { release: true }` (reserved, `sent = no`), or `StopCall { usage }` (sent; usage if reported within `STOP_GRACE`). `StopRun` (Human) and `MeetJoin`/`EndJoin` (System) consume the same list, so Q2 decides whether the System path may release.

**Golden example (fan-in prompt, clean D1-E1 and D1-E3, D1-E2 failed, Continue):**

```
step:       <D1-Head's consolidate instruction>
step:       branch:d1-e2 gave no output: failed            (Q3 (a): am-app's Instruction)
trusted:    branch:d1-e1   <D1-E1's output>
trusted:    branch:d1-e3   <D1-E3's output>
```

## Verification

**Commands:**
- `cargo nextest run -p am-store --test fanout_store --test rows --test stop_run`. Expected: S1–S22 FAIL before the code (red run logged), then pass; 3.6 and 3.11 guards stay green.
- `cargo nextest run -p am-config --test fanout_validate --test step_writes`. Expected: V1–V7 fail before and pass after.
- `cargo nextest run -p am-e2e --test fanout_join --test fanout_branch_failure --test fanout_reservations --test fanout_stop --test fanout_resume_kill --test fanout_parallel --test fanout_table_write --test fanout_lineage --test taint_fanout --test rule_15_inbox_fan_in --test resume_kill_transitions --test stop_kill_transitions --test golden_so_far`. Expected: the new tests fail before and pass after; 3.9 and 3.11 stay green.
- `cargo nextest run -p am-app --test fanout_cli --test run_rows --test gate_cli --test resume_cli --test stop_cli --test user_accounts`. Expected: green.
- `cargo xtask check-deps`, `cargo xtask seam-guard`, `cargo xtask register`, `agentic validate` over `templates/`. Expected: green, with no fan-out warning.
- `just check`. Expected: green.

## Estimate

**Code: about 3,100 lines.**

| Area | Lines | Notes |
|---|---|---|
| am-store | ~1,000 | 0020 SQL ~260, mostly re-created triggers; commands, readers and stop ~740 |
| am-engine | ~1,150 | `fanout.rs` ~600, run/resume/gate/stop edits ~550 |
| am-config | ~350 | |
| am-app | ~330 | |
| am-domain | ~60 | |
| am-server/am-api | ~40 | |
| templates, golden fixtures and docs | ~170 | |

**Tests: about 6,200 lines.**

| Area | Lines |
|---|---|
| store | ~1,500 |
| config | ~450 |
| e2e engine | ~2,600 |
| trust | ~450 |
| app CLI | ~800 |
| am-testkit tooling | ~250 |
| edits to existing tests | ~150 |

Under the ~4,000-line code stop, but closer than 3.11. If the build's code passes about 3,600 lines, the coder stops and reports, and the manager asks the owner. The split ready to propose is 3.14a (store, run graph, all/quorum/timeout with `fail`/`continue`, stop, resume, `table:`) and 3.14b (`ask`: Question, Continue, Retry, the Q1 edge and the D7 relaxation). It is not proposed now.

## REPLAN items (before tests; not edited here)

- **R1, AD-8 (architect), if Q1 (a):** add `waiting_human --> waiting_branches: fan-in Retry by a person (AD-40), for an attempt that never started`.
- **R2, AD-9 / AD-20 (architect), if Q2 (a):** the release sentence also covers a branch cancelled at a join: "a branch call cancelled by a quorum or timeout settles by the same rule: released at zero only when the journal shows it was never sent, else from usage or at the reservation".
- **R3, register and tickets (Sofia):**
  - DR-013's target narrows to 3.15, 3.16 and 4.15, with `over_folder`, `routes` and `files` assigned to 12.23;
  - DR-126 is retargeted to 3.16 for per-branch reviewer returns;
  - epic 3's Open questions A4 and the no-requeue Note are marked resolved by this plan;
  - epic 4 story 15 is noted with D10 (`workflow_completed:f2-update` fires only on success).
- **R4, AD-27 (architect), if Q3 (a):** "missing branches are listed as `Instruction` parts built by am-app from config ids and fixed words, in the step slot after the step instruction". The store lets `step` repeat for instruction parts only.

## Questions for the owner

| # | Decision | Options | Recommendation |
|---|---|---|---|
| Q1 | **AD change (Inbox authority):** where a fan-in goes when a person answers Retry. AD-8 has no edge back from `waiting_human`. | (a) Amend AD-8 with `waiting_human → waiting_branches` for a never-started fan-in, taken only by a person's Retry, inserting new attempts of only the failed or cancelled branches; one Retry per fan-in attempt (D8). (b) A Retry ends the fan-in attempt and starts a new fan-in attempt (needs its own terminal edge, also an AD change, and splits the fan-in's lineage). (c) Drop Retry from v1 (a ticket change: the Question offers only Continue and Fail). | **(a).** Smallest change, keeps the ticket, never re-runs a succeeded branch, bounded. |
| Q2 | **Money:** a branch cancelled by a quorum or timeout (a System cancel, not your stop): may its reservation be released at zero? | (a) The same rule as your stop: released at zero only when the journal shows `sent = no`, else from usage or at the reservation. (b) Always settle at the reservation (never release on a join cancel). | **(a).** The same journal proof, one rule for every cancel, and no money charged for a call that was never sent. AD-20 already says such branches "settle per AD-9". |
| Q3 | **Trust (AD-10 type wall):** the fan-in prompt must list missing branches "by label and reason". The words are chosen at run time from facts the engine reads, but the engine authors no `Instruction` and has no other trusted type for them. | (a) am-app builds, from config, one fixed `Instruction` per seat and reason ("branch:<seat-id> gave no output: timed out / failed / cancelled at quorum"). The engine only selects which to place, in the step slot after the instruction. Nothing from a model or a branch enters them. (b) A new engine-built content kind, like `EngineResult` (an AD-10 change and a new type). (c) Put the list in the untrusted fence (it would taint every fan-in with a missing branch, blocking its external effects for no reason). | **(a).** No new type, no taint laundering (the words are config ids and code words only, proven by T3), and AD-27's wording is met. |

## Owner answers (2026-12-02, verbatim)

"Approve 3.14 with Q1–Q3 as recommended. Q1: Retry uses the 3.4 Human-only path and re-checks config and caps when pressed. Q2: release at zero only when the journal proves the call wasn't sent; otherwise settle at the reservation. Q3: missing-branch lines are built only from validated config ids and fixed wording, with a test that a branch id can't inject other text. Build on Opus, at most two review rounds; split into 3.14a/3.14b if code passes 3,600 lines."

Applied:
- **Q1** → D8 as restated: the answer goes through 3.4's Human-only resolve path; the engine's apply re-checks config and caps when Retry is pressed, then moves the fan-in. Assumption (recorded for the owner): "caps" in epic 3 means the one-Retry bound, the retried branches' step limits and the workflow caps as pinned; no money cap is enforced before epic 4 story 2, which checks at each retried branch's reservation like every call.
- **Q2** → D5 and D14: a branch cancelled at a join is released at zero only when its `sent` mark is `no`; otherwise it settles from usage the provider reported within `STOP_GRACE`, else at its reservation (AD-9 as amended). Tests S9, F2, F15.
- **Q3** → missing-branch lines are `Instruction` parts built only in `crates/am-app/src/run.rs` by `am_app::run::missing_branch_line(seat_id, reason)`, which returns `None` unless `seat_id` is a validated config id (`am_domain::config_names::is_config_id`) and otherwise is exactly `"branch:<seat_id> gave no output: <reason words>"` with reason words `timed out`, `failed` or `cancelled at quorum`. Validate refuses a `seats:` entry that is not a config id. Tests T3 (no branch or model text in the lines) and T4 `a_branch_id_cannot_inject_other_text` (a crafted id with a newline, a fence marker or instruction text is refused by validate and by `missing_branch_line`, and the journaled line equals the fixed template byte for byte).

## Names the red-run tests compile against (build start, 2026-12-02; the build may add, not rename)

Department vocabulary rule (AGENTS.md, `cargo xtask denylist`): no test under `crates/` spells a sample id or any kebab-case file stem under `templates/` or `fixtures/` (seat, document, table or workflow ids such as the Company A ones). Tests read ids from the sample's files (as `crates/am-e2e/tests/golden/` does) or use their own generic ids built in code; a new fixture's file stems become denylist terms too.

- **am-domain:** `StepStatus::WaitingBranches` (`"waiting_branches"`, in `ALL`); `QuestionChoice::{ContinueWithFinished, RetryBranches, FailRun}` (`"continue_with_finished"`, `"retry_branches"`, `"fail_run"`, in `ALL`).
- **am-store:**
  - `pub struct NewBranch { pub step_key: String, pub branch_key: String }`; `WriteCommand::CreateRun { .., branches: Vec<NewBranch> }`: a step key with branches gets one queued row per branch (same `seq`, declared order) and no row with an empty branch key; every existing literal gains `branches: vec![]`.
  - `WriteCommand::BeginFanOut { fan_in_step_run_id: String, deadline: String }` (UTC RFC 3339 ms `Z`).
  - `pub struct BranchCancel { pub step_run_id: String, pub call: Option<StopCall> }`.
  - `WriteCommand::MeetJoin { fan_in_step_run_id: String, cancel: Vec<BranchCancel> }`.
  - `pub enum JoinEnd { Fail { item: NewInboxItem }, Ask { item: NewInboxItem } }`; `WriteCommand::EndJoin { fan_in_step_run_id: String, outcome: JoinEnd, cancel: Vec<BranchCancel> }` (an Ask item is a `question` with the three choices).
  - `WriteCommand::RetryBranches { fan_in_step_run_id: String, item_id: String, deadline: String }`.
  - `WriteCommand::StopRun { run_id, calls: Vec<StopCall>, by, nonce }` (was `call: Option<StopCall>`; `None` → `vec![]`, `Some(c)` → `vec![c]`).
  - `StepRow` gains `branch_key: Option<String>` (`None` for a step with no branch), `join_deadline: Option<String>`, `ended_reason: Option<String>` (`"cancelled_at_join"`).
  - `LedgerRow` gains `step_run_id: String`, `branch_key: Option<String>`, `seat: Option<String>`, `workflow: String` (read by joins).
  - `StepInput.kind` values `"branch_output"` and `"branch_missing"`; `am_store::SCHEMA_VERSION == 20`.
  - Audit actions: `fan_out.begun`, `join.met`, `join.ended` (`outcome`: `failed` | `asked`), `branch.cancelled_at_join`, `join.retried`; ids, counts and amounts only.
- **am-config:** `Step.join: Option<Join>`, `Step.max_parallel: u32` (4 when absent); `pub struct Join { pub from: String, pub wait: JoinWait, pub quorum: Option<u32>, pub timeout: std::time::Duration, pub on_branch_failure: BranchFailure }`; `pub enum JoinWait { All, Quorum }`; `pub enum BranchFailure { Fail, Continue, Ask }`; `fan_out_table_refusal` and `fan_out_table_words` removed; `Step.run_graph` no longer lists `seats`, `join` or `max_parallel`.
- **am-engine:** `RunPlan.fan_outs: Vec<FanOutPlan>`; `pub struct FanOutPlan { pub step: String, pub branches: Vec<StepPlan>, pub max_parallel: u32, pub join: Option<JoinPlan> }`; `pub struct JoinPlan { pub fan_in: String, pub wait: JoinWait, pub need: u32, pub timeout: Duration, pub on_branch_failure: BranchFailure, pub missing_notes: Vec<MissingNote> }`; `pub struct MissingNote { pub seat: String, pub reason: MissingReason, pub text: Instruction }`; `pub enum MissingReason { TimedOut, Failed, CancelledAtQuorum }`; `am_engine::run::{JoinWait, BranchFailure}` (the engine's own, mapped by am-app); `RunOutcome.status` `"waiting_human"` for a fan-in Question; `"cancelled"` for a stop.
- **am-app:** `am_app::run::missing_branch_line(seat_id: &str, reason: am_engine::run::MissingReason) -> Option<String>`; `agentic gate` lists a fan-in Question and takes the three choices by their ids.
- **am-testkit:** no new API is expected (`ScriptedTurn::hang`, `delay`, `hanging` exist); a test needing call times wraps its provider in test support.

## Implementation Notes

### Red run (tester, 2026-12-02; no `src/` file touched, am-testkit included)

**Tests written (new):**
- `crates/am-store/tests/fanout_store.rs`: S1 to S22.
- `crates/am-config/tests/fanout_validate.rs`: V1 to V7.
- `crates/am-e2e/tests/engine/support/fanout.rs`: the shared rig (generic ids, one FakeLlm per seat, `Timed` provider for call spans).
- `crates/am-e2e/tests/engine/fanout_join.rs`: F1 to F5 (the docs label F1 as F01, because the denylist reads `F1` as Company A vocabulary).
- `crates/am-e2e/tests/engine/fanout_branch_failure.rs`: F6 to F12, plus a D8 test (Retry pressed on a changed config is `ConfigChanged` and stays unapplied).
- `crates/am-e2e/tests/engine/fanout_reservations.rs`: F13.
- `crates/am-e2e/tests/engine/fanout_stop.rs`: F14 to F17.
- `crates/am-e2e/tests/engine/fanout_resume_kill.rs`: F18 to F20.
- `crates/am-e2e/tests/engine/fanout_parallel.rs`: F21 to F23.
- `crates/am-e2e/tests/engine/fanout_table_write.rs`: F24 to F30.
- `crates/am-e2e/tests/engine/fanout_lineage.rs`: F31.
- `crates/am-e2e/tests/trust/taint_fanout.rs`: T1 to T4.
- `crates/am-e2e/tests/trust/rule_15_inbox_fan_in.rs`: R1.
- `crates/am-app/tests/fanout_cli.rs`: C1 to C5 (C4 is macOS only; the CLI rig writes its own `fanned` project).

**Older tests rewritten:**
- Every `WriteCommand::CreateRun` literal in tests gains `branches: vec![]` (41 literals).
- Every `StopRun` literal changes `call` to `calls`: `None` becomes `vec![]`, and `Some(c)` becomes `….into_iter().collect()`.
- Every full `RunPlan` literal gains `fan_outs: vec![]` (5 literals; the others spread `..plan(..)`).
- `question_answer.rs`: `SCHEMA_VERSION == 20` and `QuestionChoice::ALL.len() == 5`.
- `stop_run.rs`: `SCHEMA_VERSION >= 19`.
- `rows.rs` `only_a_queued_attempt_waits_for_branches`: each attempt is started first. The Q1 Retry edge lets a never-started `waiting_human` attempt pass, and S15 pins that case, so every move tested here is still refused.
- `run_rows.rs`: row 40 becomes `a_fan_out_step_that_declares_its_table_runs_each_branch_writing_as_its_seat`, with a new `run_routed` helper that routes one FakeLlm per model.
- `step_writes.rs`: the row-40 warnings become no-finding checks plus a V6 refusal. The sample test becomes "declares its table, no finding". The R8 test drops the removed `fan_out_table_refusal`. A `copier` seat is added.
- `templates.rs`: the sample is back to "no findings".
- `cli_validate.rs`: no warning on the sample.
- `user_accounts.rs`: `0 errors, 0 warnings`.
- `gate_cli.rs`: the words name no story and still say "does not run it".
- `run_cli.rs`: `seats` and `join` leave the "cannot honour" lists.
- `golden/support/mod.rs`: `step_fields` names and compares `join` and `max_parallel`, and a removed `join` or `max_parallel` key resets them.
- `resume_cli.rs` needs no change: its raw insert gets the default `branch_key` of `''`.

**Non-test files the tests need (none under `src/`):**
- `crates/am-e2e/Cargo.toml` registers the 10 new targets.
- The am-e2e tokio dev-dependency gains `test-util`, which the paused-time join tests need. This follows the `xtask/tests/paused_time.rs` rule; it adds no crate.
- `fixtures/projects/rows-documents/workflows/spread.yaml` now has two seats and `table: entries` (V1 makes a one-seat fan-out an error).
- New fixture `fixtures/projects/rows-documents/seats/copier.md`.

**Left to the build (Code Map D11, D16):**
- `templates/samples/company-a/workflows/f2-update.yaml` gains `table: table-t1`.
- The golden fixtures (`golden.json`, `workflow.yaml`, `snapshot.txt`, `scripts/*.json`) restore `branches` and `consolidate.join`, and `snapshot.txt` is moved by hand.

**Assumptions the tests pin (the build may add, not rename):**
- A fan-in's Fail answer is applied through 3.10's `ApplyAnswer { words: Some(..) }`.
- `agentic gate` takes a fan-in choice by its id, typed after `answer`.
- Missing-branch lines are found as `PromptSlot::Step` instruction parts whose text holds "gave no output".
- A branch's `StepPlan.key` is the fan-out key and its `seat` is the branch key.

**Commands and failing output** (`cargo xtask denylist` is clean: 429 files):

```
$ cargo nextest run -p am-store --test fanout_store --test rows --test stop_run
error[E0432]: unresolved imports `am_store::BranchCancel`, `am_store::JoinEnd`, `am_store::NewBranch`
  --> crates/am-store/tests/fanout_store.rs:51:20
error[E0559]: variant `WriteCommand::StopRun` has no field named `calls`
error[E0559]: variant `WriteCommand::CreateRun` has no field named `branches`
error[E0599]: no variant, associated function, or constant named `ContinueWithFinished` found for enum `QuestionChoice`
error[E0609]: no field `branch_key` on type `&&StepRow`
error: could not compile `am-store` (test "stop_run") due to 7 previous errors
error: could not compile `am-store` (test "fanout_store") due to 60 previous errors
error: could not compile `am-store` (test "rows") due to 1 previous error

$ cargo nextest run -p am-config --test fanout_validate --test step_writes
error[E0432]: unresolved imports `am_config::BranchFailure`, `am_config::Join`, `am_config::JoinWait`
error[E0609]: no field `max_parallel` on type `am_config::Step`
error[E0609]: no field `join` on type `am_config::Step`
error: could not compile `am-config` (test "fanout_validate") due to 11 previous errors

$ cargo nextest run -p am-config --test step_writes --test templates --no-fail-fast
FAIL am-config::step_writes a_fan_out_step_that_writes_a_table_gets_no_warning_and_keeps_its_table
  panicked at crates/am-config/tests/step_writes.rs:316:5: [Finding { file: "workflows/flow.yaml", line: 5,
  severity: Warning, message: "step 'spread' is a fan-out step that would write a table; ... until story 3.14 ..." }]
FAIL am-config::step_writes an_empty_over_folder_gets_one_fan_out_decision
FAIL am-config::step_writes the_sample_f2_update_declares_its_table_and_loads_with_no_finding
FAIL am-config::templates sample_* (8 tests): panicked at crates/am-config/tests/templates.rs:66:5 (the sample's 3.14 warning)
Summary 27 tests run: 16 passed, 11 failed

$ cargo nextest run -p am-e2e --test fanout_join --test fanout_branch_failure --test fanout_reservations --test fanout_stop --test fanout_resume_kill --test fanout_parallel --test fanout_table_write --test fanout_lineage --test taint_fanout --test rule_15_inbox_fan_in --test resume_kill_transitions --test stop_kill_transitions --test golden_so_far
error[E0432]: unresolved imports `am_engine::run::BranchFailure`, `am_engine::run::FanOutPlan`, `am_engine::run::JoinPlan`, `am_engine::run::JoinWait`, `am_engine::run::MissingNote`, `am_engine::run::MissingReason`
error[E0560]: struct `RunPlan` has no field named `fan_outs`
error[E0425]: cannot find function `missing_branch_line` in module `am_app::run`
error[E0609]: no field `ended_reason` on type `StepRow`
error[E0609]: no field `join_deadline` on type `StepRow`
error[E0609]: no field `step_run_id` on type `&LedgerRow`
error[E0609]: no field `join` on type `am_config::Step`
error: could not compile `am-e2e` (test "fanout_join") due to 14 previous errors
error: could not compile `am-e2e` (test "fanout_branch_failure") due to 19 previous errors
error: could not compile `am-e2e` (test "fanout_reservations" 13, "fanout_stop" 9, "fanout_resume_kill" 13, "fanout_parallel" 7,
  "fanout_table_write" 8, "fanout_lineage" 8, "taint_fanout" 11, "rule_15_inbox_fan_in" 11, "golden_so_far" 6,
  "stop_kill_transitions" 2, "resume_kill_transitions" 1)

$ cargo nextest run -p am-app --test fanout_cli --test run_rows --test gate_cli --test resume_cli --test stop_cli --test user_accounts
error[E0559]: variant `WriteCommand::CreateRun` has no field named `branches`
error[E0609]: no field `branch_key` on type `&&StepRow`
error[E0599]: no variant, associated function, or constant named `ContinueWithFinished` found for enum `QuestionChoice`
error: could not compile `am-app` (test "fanout_cli") due to 4 previous errors
error: could not compile `am-app` (test "run_rows" 1, "gate_cli" 5, "stop_cli" 1)

$ cargo nextest run -p am-e2e --test cli_validate --no-fail-fast
FAIL am-e2e::cli_validate the_sample_validates_with_no_fan_out_warning   (cli_validate.rs:287: the update step declares no table yet)
FAIL am-e2e::cli_validate sample_company_template_exits_zero             (workflows/f2-update.yaml:14: warning: ... until story 3.14 ...)
FAIL am-e2e::cli_validate every_template_folder_exits_zero
Summary 17 tests run: 14 passed, 3 failed
```

`cargo build --workspace --tests --keep-going`: every error is a missing 3.14 name pinned above. There are no others.

### Build (coder, 2026-12-02)

On `story/3-14` after the red run. No new dependency (`futures-util` is a workspace-pinned crate now named by am-engine); tokio's `test-util` is turned on for am-e2e's tests only (already in the graph). No SIGKILL, no cargo clean, no workspace copy.

- **am-domain:** `StepStatus::WaitingBranches`; `QuestionChoice::{ContinueWithFinished, RetryBranches, FailRun}`.
- **Migration 0020** (`crates/am-store/migrations/0020_fan_out.sql`): `step_runs` rebuilt with `branch_key`, `join_deadline` and `ended_reason`, keyed `(run_id, step_key, branch_key, attempt)`. Rows are copied aside and the table re-made under its own name, because SQLite's rename fails while triggers on other tables (0011, 0012, 0017) name `step_runs`. Only the six listed triggers change, three guards are new (the Retry edge, the deadline set on entering `waiting_branches`, the branch key fixed), and every other trigger is re-created byte for byte (S1, also checked against a real version-19 database).
- **am-store:** `src/fanout.rs` (`CreateRun` branch rows, `BeginFanOut`, `MeetJoin`, `EndJoin`, `RetryBranches`, each re-checking the join from committed rows); `StopRun.calls`; fan-in answers through 3.10's Human-only answer path; `StepRow` and `LedgerRow` fields as pinned.
- **am-config:** `seats`, `join` and `max_parallel` checked (V1–V6); `table:` on a fan-out step checked per seat; 3.6's warning and refusal removed. `templates/samples/company-a/workflows/f2-update.yaml` declares `table: table-t1`.
- **am-engine:** `src/fanout.rs` (one coordinator in the run's task; a child token per branch; a semaphore of `max_parallel`; the join decision a pure, unit-tested function in D6's order; branch resume; one `StopRun` per stop; an interrupt writes nothing; labelled branch inputs and the fixed missing-branch lines after the instruction); `run.rs`, `resume.rs`, `gate.rs`, `prompt.rs`.
- **am-app:** branch and join plans, `missing_branch_line`, `agentic gate` takes the fan-in choices by id. **am-server:** Continue and Retry are checked like an approve before they are recorded.
- **Golden:** `golden.json` drops `consolidate.join` and the `branches` step; `workflow.yaml` regains them; the three branch seats have one scripted turn each; `snapshot.txt` moved (taken from a real run and read through).
- **Register:** DR-001, 002, 003, 163 and 245 closed (commit pending). New: DR-252 (deadline timer → 4.1), DR-253 (one Retry per fan-in attempt), DR-254 (folder fan-out → 12.23), DR-255 (a branch that overflows its context window fails instead of asking; owner to confirm).

**Decisions taken in the build:**
- B1: two store commands the plan does not name: `StartQueuedBranchedRun` (existing tests pin `StartQueuedRun`'s shape) and `EndFanOut` (the one Failure item of a fan-out with no fan-in, on a failed branch, D10).
- B2: a sent branch call cut by a join with no usage reported is marked `lost` at its reservation (same amount as a settlement at the reservation; keeps F20's kill-resume ledger check true). A release still needs `sent = no`, enforced in the writer (`stop::settle_cancelled_call`) and by 0019's trigger (owner Q2).
- B3: a Retry's new deadline counts from the later of the run's clock and the time the person answered.
- B4: a branch cancelled at the join reads "timed out" when the fan-in asked its Question first, otherwise "cancelled at quorum".

### Manager fixes to red-run test rigs (2026-12-02; no assertion on money, taint or Inbox authority weakened)

The build left 9 tests failing on rig defects (the coder did not edit them, as instructed):
- F5, F6, F14, F15, F16: every branch model was a FakeLlm on the testkit's one Account `fake` with a local price, so AD-19's one-call-at-a-time limit for a local Account (matrix row 17) ran them in series and a hanging branch held the only slot. `support/fanout.rs::branch` now plays a provider on `fake` under an Account of its own (`fake-<seat>`, wrapper `OwnAccount`); a test that shares an Account on purpose names it (F22 keeps `local-shared` and still proves the limit).
- S15, S21 (`fanout_store.rs`): the rig created every run on workflow `wf`, so 3.8's one-active-run rule (AD-19) refused the second. The rig now names the first run's workflow `wf` and each later one `wf-<n>`.
- S20: the rig's `started()` settles one call on `first`, so the run's ledger holds three rows. The test now asserts three rows, exactly two on branches (one per branch call), and counts `model_call.reserved` entries naming the two branch calls.
- R1 (`rule_15_inbox_fan_in.rs`): its second asked run shared the first's workflow and was queued (AD-19). `asked()` now takes a workflow id per run.

### Existing tests changed (with reasons)

- 41 `CreateRun` literals gain `branches: vec![]` (new field); 7 `StopRun` literals move `call` → `calls` (D14); 5 full `RunPlan` literals gain `fan_outs: vec![]` (D18); one-line edits in about 40 files across am-store, am-engine, am-app and am-e2e tests.
- `am-store/tests/question_answer.rs`: `SCHEMA_VERSION` 19 → 20; `QuestionChoice::ALL` 2 → 5 (the fan-in choices). `am-store/tests/stop_run.rs`: `SCHEMA_VERSION == 19` → `>= 19`.
- `am-store/tests/rows.rs`: the "waits for branches only from queued" test starts each attempt before its move, because 0020 allows `waiting_human → waiting_branches` for a never-started fan-in (owner Q1, AD-8 as amended); every move of a started attempt is still refused.
- 3.6's fan-out warning and run refusal, reversed by the ticket (D11): `am-app/tests/run_rows.rs` (row 40 now runs each branch writing as its seat), `am-config/tests/step_writes.rs`, `am-config/tests/templates.rs`, `am-e2e/tests/cli_validate.rs`, `am-app/tests/user_accounts.rs` (the sample now has 0 warnings).
- `am-app/tests/gate_cli.rs`: the words no longer name a story; `am-app/tests/run_cli.rs`: `seats` and `join` leave the refused-keys lists.
- `am-e2e/tests/golden/support/mod.rs`: the drift check compares `join` and `max_parallel`; golden fixtures moved (D16).
- `fixtures/projects/rows-documents/workflows/spread.yaml` gains a second seat (`seats/copier.md`, new) and `table: entries`: a one-seat fan-out is now a config error (V1).
- Lint only: a type alias in `fanout_store.rs`, a `filter_map` in `fanout_cli.rs`.

### Verification (2026-12-02)

`just check` green: 2,555 passed, 8 skipped (fmt, clippy `-D warnings`, nextest, doctests, check-deps, check-forbid, denylist, runtime-paths, fixed-hosts, seam-guard, register, `agentic validate` over templates and fixtures: the sample 0 errors, 0 warnings).

**Size:** production code and migrations +3,595 / −491 lines (about 3,100 net; about 190 of the inserted lines are re-indentation in am-app). That is just under the owner's 3,600-line split rule, so no split. Tests: 6,390 new lines plus +313 / −274 in existing tests.

## Plan Change Log

- 2026-12-02 (build start, manager): owner answers applied (D8 restated for Q1's condition; Q2 and Q3 conditions recorded; T4 added). D18 changed: the fan-out plan lives on `RunPlan.fan_outs`, not on `StepPlan`, to avoid editing 110 `StepPlan` literals; nothing in the intent contract changes. API names pinned for the red run. Status in-progress; baseline e0b66e0 (the branch's start after #75 and #76).

## Review Triage Log

### Round 1 (manager triage, 2026-12-02): fix list, tests first

Each item gets a failing test first (red run logged below under "Round 1 red run" before any `src/` change), then the fix. No commit, no cargo clean, no new dependency; `just check` stays green. Net production code is about 3,100 lines before this round: if it passes 3,600 net, stop and report (owner's split rule).

1. **The writer re-checks the join (D5, AD-40).** Persist `need` and `on_branch_failure` on the fan-in at `BeginFanOut`, set once (new columns, 0020, set-once trigger). `MeetJoin`: refuse when succeeded < need. `EndJoin`: refuse a timeout outcome while now < `join_deadline`; refuse Fail unless the persisted policy and the committed counts support it (fail: F >= 1 or deadline passed; continue: S + U < need or deadline passed); Ask likewise only under `ask`. `StartAttempt` of a fan-in: refuse unless the fan-in was requeued by `MeetJoin` or is a never-started fan-in under a resolved, unclosed Human `continue_with_finished`. Tests: meet under `wait: all` with one failed branch (refused); `EndJoin` when the quorum is already met (refused); a timeout `EndJoin` before the deadline (refused); a fan-in `StartAttempt` that did not come through `MeetJoin` or a Continue (refused).
2. **Retry re-checks config and caps right before the `RetryBranches` exec (Q1).** On refusal nothing changes (the answer stays unapplied). Test: the config (pinned snapshot) or the caps change after the answer, then a resume applies: refused, nothing written, the answer still unapplied.
3. **Engine error paths never drop calls (Q2).** `crates/am-engine/src/fanout.rs` ~L616-625: on any branch error, cancel every branch token, drain the futures and commit their `StopCall`s (released only on proof `sent = no`, else settled at the reservation or from reported usage) before returning the error. ~L516-526: a refused `commit_join` must not discard the collected calls: re-decide, or commit them with a stop-shaped settle. Test: when one branch errs, an unsent sibling's reservation is released at zero in that drain, not charged later on resume.
4. **Reasons come from what is persisted (Q3 selection).** `ended_reason` gains `cancelled_at_quorum` and `timed_out` (with `cancelled_at_join` kept as the join-cancel marker family as the build chooses; the CHECK lists every value); `MissingReason` is mapped from the persisted `ended_reason` (failed branch → `failed`). The Failure item lists branches cancelled by a `fail` decision or a no-longer-possible quorum as "cancelled". Tests for both, including after a Retry.
5. **Lineage (AD-43).** A `branch_output`/`branch_missing` input must name the latest attempt of its `branch_key`, one input per branch, and the fan-in's `StartAttempt` must cover every branch of the fan-out (store-enforced). Tests: an input naming an older attempt, a duplicate, or a missing branch is refused.
6. **No silent fallback to another seat's plan.** `plan_of` returns an error for an unknown seat; `fan_state` matches the set of branch keys, not the count; the store refuses `writes.seat != branch_key` on a branch row. Tests for each (the store one at the store; the engine ones through a plan whose branch rows and plan seats differ).
7. **`retry` and `apply_fail`** call `run_open_for` (refused on a finished or cancelled run). Test: apply after the run was stopped writes nothing.
8. **Tighten 0020's relaxed-writes triggers:** require `OLD.status = 'running'` and a resolved, unclosed `continue_with_finished` Question on that step. Store test: the relaxed write is refused without that Question, with a closed one, and with another choice.
9. **Migration 0020 keeps original rowids** (`SELECT rowid AS old_rowid` and re-insert with it). S1 also compares rowids, plus a row with seat, writes and a `document_versions` row pointing at it.
10. **Nits.** `inbox_items_choices_made` refuses a Question mixing fan-in and overflow choices (test). `cancel_branches` audits a lost call as lost, not as `settled_call` (test on the audit args).
11. **Register.** A DR names that branch reservations get their run, seat, workflow and company scope cap check at 4.2 (AD-40 "one writer check"); add one if none does.

**HOLD for the owner (not built):** TODO: Continue with zero succeeded branches. Manager recommends refusing it. Wait for the owner's answer before building anything for it.


### Round 1 manager decisions on the red run (2026-12-02)

- **F6 vs item 4:** item 4 orders the Failure item to name branches a `fail` decision cancelled as "cancelled", so F6's one assertion that the item does not name `branch:seat-one` is changed to assert it names it as `branch:seat-one (cancelled)` and never as failed. This is item text, not money, taint or Inbox authority; the run still fails with one Failure item.
- **Where the reason lives:** accepted as the tester wrote it: `ended_reason` keeps `cancelled_at_join` for every join-cancelled branch (AD-40, AD-8 and six tests pin it); the finer reason goes in a new `step_runs.cancel_reason` (`cancelled_at_quorum`, `timed_out`, `cancelled`), set once with the cancel, and `MissingReason` maps from it. This meets item 4's intent (reasons from what is persisted) without changing AD-40's recorded word.
- **Item 3:** accepted as tested (no await sits between `ReserveCall` and `MarkSent`, so an unsent sibling cannot be observed at a branch error; the tests prove every sibling call is settled or released with nothing left `reserved` when the drive returns). The release-on-proof path stays covered by F15 and S9.
- **Item 2 caps:** in epic 3 the caps re-checked at Retry are the one-Retry bound (S14) and the pinned config hash; no money cap exists before 4.2.

### Round 1 red run (tester, 2026-12-02; no `src/` file or migration touched)

**Tests written (new), by item:**
- Item 1, `crates/am-store/tests/fanout_store.rs`: `begin_fan_out_persists_the_join_need_and_policy_once`, `meet_join_is_refused_while_fewer_branches_succeeded_than_the_persisted_need`, `end_join_is_refused_when_the_committed_rows_already_meet_the_join`, `a_timeout_end_join_before_the_persisted_deadline_is_refused`, `end_join_is_refused_unless_the_persisted_policy_gives_its_outcome`, `a_fan_in_starts_only_after_its_join_was_met_or_a_person_answered_continue`.
- Item 2, store: `a_retry_pressed_on_a_snapshot_other_than_the_pinned_one_is_refused_and_stays_unapplied`. The "caps" re-check has no other cap to change in epic 3 (D8's recorded assumption): the one-Retry bound is already store-enforced (S14).
- Item 3, `crates/am-e2e/tests/engine/fanout_resume_kill.rs`: `a_branch_error_settles_every_sibling_call_before_the_error_returns` (L616-625 path) and `a_refused_join_commit_never_drops_the_calls_it_collected` (L516-526 path). The error is a trigger planted by the test-only commit probe. A sibling cannot be caught reserved and unsent at a branch error (there is no await between `ReserveCall` and `MarkSent`), so the siblings have sent their calls; the tests assert every sibling call is settled and no reservation is left `reserved` when the drive returns.
- Item 4, store: `a_join_cancel_records_whether_it_cut_the_branch_at_the_quorum_at_the_timeout_or_on_a_failure` (including after a Retry). Engine, `fanout_branch_failure.rs`: `a_failed_join_names_each_branch_it_cancelled_as_cancelled_in_its_failure_item` and `after_a_retry_a_branch_cut_at_the_quorum_is_named_cancelled_at_quorum`.
- Item 5, store: `a_fan_in_start_names_the_latest_attempt_of_every_branch_once`.
- Item 6, store: `a_branch_attempt_journals_only_its_own_seat_as_its_writes_seat`. Engine, `fanout_branch_failure.rs`: `a_plan_whose_branch_seats_differ_from_the_journal_is_refused_with_nothing_written`. A second engine test (a plan with no fan-out entry) passed before any fix (the drive already errs with nothing written), so it was dropped. `plan_of`'s fallback has no route from the public API once rows and plan seats are matched as a set.
- Item 7, store: `retry_and_fail_are_never_applied_on_a_run_that_has_finished` (the run is ended by a raw update; a stop closes the Question, which already refuses both).
- Item 8, store: `a_never_started_attempt_journals_its_writes_from_running_only_under_an_unclosed_continue`.
- Item 9, store: `migration_0020_keeps_each_step_run_s_rowid_its_writes_and_its_document_version` (a version-19 table with rowids 7, 41 and 99; S1 is unchanged).
- Item 10, store: `a_question_never_mixes_fan_in_and_overflow_choices`, `a_join_audits_a_cut_call_as_lost_and_never_as_settled`.

**Names the tests pin (the build may add, not rename):**
- `am_store::OnBranchFailure::{Fail, Continue, Ask}` with `as_str()` = `fail` | `continue` | `ask`.
- `WriteCommand::BeginFanOut { .., need: u32, on_branch_failure: OnBranchFailure }`, persisted set-once as `step_runs.join_need` (INTEGER) and `step_runs.join_on_branch_failure` (TEXT). `need` 0 or above the branch count is refused.
- `WriteCommand::RetryBranches { .., config_hash: String }`: refused unless it equals the run's pinned hash.
- `StepRow.cancel_reason: Option<String>`: `cancelled_at_quorum` (MeetJoin), `timed_out` (EndJoin at or after the deadline), `cancelled` (EndJoin before it: a branch failure under `fail`, or a quorum that can no longer be met); `None` for a failed or stopped branch. **Deviation from item 4's wording:** `ended_reason` stays `cancelled_at_join` for every join cancel, because AD-40 records join-cancelled branches as `cancelled_at_join`, AD-8's Retry names them so, and S8, S10, S11, S12, F6 and F20 assert it. The reason lives in the new field instead.
- Failure item words: `branch:<seat> (cancelled)` for a branch the failing join cut (the engine's existing `branch:<seat> (<why>)` form).

**Existing tests changed (setup only, no assertion changed):**
- `fanout_store.rs` rig: `DEADLINE` is now a past time (`2026-12-01T10:30:00.000Z`), because the writer re-checks timeouts (item 1). New `FUTURE`, `started_with`, `begin_with`, `fan_in_inputs` and `start_fan_in`. `begin`/`started` persist need 1 and `fail`. `asked()` persists need 3 and `ask`. `retry()` passes `HASH`.
- S6 and S17 literals gain the new fields. S12 starts under `ask` (`started_with(DEADLINE, 1, Ask)`). S13's Continue start passes one lineage edge per branch (item 5).
- With these rig changes and the new fields stubbed, a temporary copy of the file (deleted afterwards) ran every existing S-test green against today's store.

**Conflict for the manager:** F6 (`a_branch_failing_after_its_fallback_fails_the_run_under_fail`, `fanout_branch_failure.rs`) asserts that the Failure item does *not* contain `branch:seat-one`. Item 4 (and its new test above) lists that branch as `branch:seat-one (cancelled)`. Both cannot pass. The fix needs that one F6 assertion changed, with a reason. The tester did not change it.

**Commands and failing output** (`cargo xtask denylist`: 432 files clean):

```
$ cargo nextest run -p am-store --test fanout_store
error[E0432]: unresolved import `am_store::OnBranchFailure`
error[E0559]: variant `WriteCommand::BeginFanOut` has no field named `need`               (x2)
error[E0559]: variant `WriteCommand::BeginFanOut` has no field named `on_branch_failure`  (x2)
error[E0559]: variant `WriteCommand::RetryBranches` has no field named `config_hash`      (x3)
error[E0609]: no field `cancel_reason` on type `&StepRow`
error: could not compile `am-store` (test "fanout_store") due to 9 previous errors
```

Behaviour behind the compile errors (a temporary copy with the new fields stubbed, run once and deleted; first failure line of each new test):

```
begin_fan_out_persists_the_join_need_and_policy_once                 a need of 0: refused, but it was written
meet_join_is_refused_while_fewer_branches_succeeded_than_the_persisted_need
                                                                     two of the three branches the join waits for: refused, but it was written
end_join_is_refused_when_the_committed_rows_already_meet_the_join    Continue: a Fail on a met quorum: refused, but it was written
a_timeout_end_join_before_the_persisted_deadline_is_refused          Fail: a timeout before the deadline: refused, but it was written
end_join_is_refused_unless_the_persisted_policy_gives_its_outcome    an Ask under fail: refused, but it was written
a_fan_in_starts_only_after_its_join_was_met_or_a_person_answered_continue
                                                                     a fan-in that no join requeued: refused, but it was written
a_retry_pressed_on_a_snapshot_other_than_the_pinned_one_is_refused_and_stays_unapplied
                                                                     a Retry on a changed snapshot: refused, but it was written
a_join_cancel_records_whether_it_cut_the_branch_...                  left: None, right: Some("cancelled_at_quorum")
a_fan_in_start_names_the_latest_attempt_of_every_branch_once         an edge from an older attempt: refused, but it was written
a_branch_attempt_journals_only_its_own_seat_as_its_writes_seat       branch seat-one started as "seat-two": refused, but it was written
retry_and_fail_are_never_applied_on_a_run_that_has_finished          a Retry on a finished run: refused, but it was written
a_never_started_attempt_journals_its_writes_from_running_only_under_an_unclosed_continue
                                                                     no Question: must abort, changed 1 row(s)
migration_0020_keeps_each_step_run_s_rowid_its_writes_and_its_document_version
                                                                     every step run keeps its rowid and its writes: left {"g1": (4, ..), "g2": (5, ..), "g3": (6, ..)}, right {"g1": (7, ..), "g2": (41, ..), "g3": (99, ..)}
a_question_never_mixes_fan_in_and_overflow_choices                   ["split_input","retry_branches"]: must abort, changed 1 row(s)
a_join_audits_a_cut_call_as_lost_and_never_as_settled                a lost call is not audited as settled: {"failed_tool_calls":0,"lost_calls":1,"settled_call":"<the cut call>"}
(the 22 existing S-tests: all passed with the rig changes)
```

```
$ cargo nextest run -p am-e2e --test fanout_branch_failure --test fanout_resume_kill --no-fail-fast
FAIL fanout_branch_failure a_failed_join_names_each_branch_it_cancelled_as_cancelled_in_its_failure_item
  fanout_branch_failure.rs:427: seat-one is named cancelled: The fan-in `gather` of step `spread` cannot start: failed. Missing: branch:seat-two (failed). So the run failed.
FAIL fanout_branch_failure a_plan_whose_branch_seats_differ_from_the_journal_is_refused_with_nothing_written
  fanout_branch_failure.rs:538: nothing written: left [.., ("spread", 2, "queued"), ("gather", 1, "waiting_branches")], right [.., ("gather", 1, "waiting_human")]
FAIL fanout_branch_failure after_a_retry_a_branch_cut_at_the_quorum_is_named_cancelled_at_quorum
  fanout_branch_failure.rs:510: left ["branch:seat-three gave no output: timed out"], right ["branch:seat-three gave no output: cancelled at quorum"]
FAIL fanout_resume_kill a_branch_error_settles_every_sibling_call_before_the_error_returns
  fanout_resume_kill.rs:419: seat-one: call <id> left open: CallRow { .. settled: false .. }
FAIL fanout_resume_kill a_refused_join_commit_never_drops_the_calls_it_collected
  fanout_resume_kill.rs:419: seat-three: call <id> left open: CallRow { .. settled: false .. }
Summary 16 tests run: 11 passed, 5 failed (the 11 existing tests of both targets pass)
```

Clippy `-D warnings` is clean on both e2e targets and on the store file (checked through the stubbed copy). Item 11 (register) has no test. Nothing was built for the HOLD item.

### Round 1 fixes (coder, 2026-12-02; no commit, no cargo clean, no new dependency, nothing built for the HOLD item)

1. **The writer re-checks the join.** 0020 adds `join_need` (INTEGER, ≥ 1) and `join_on_branch_failure` (`fail` | `continue` | `ask`), set once by `BeginFanOut`'s `queued → waiting_branches` (new trigger `step_runs_join_set_once`; `step_runs_inserted_without_join` now also refuses them on insert). `am_store::OnBranchFailure` (`as_str()`); `BeginFanOut { need, on_branch_failure }` refuses a need of 0 or above the branch count. `MeetJoin` refuses S < need. `EndJoin` reads the persisted join, S/F/U from the committed rows, the deadline against the writer's clock and whether this attempt asked: refused when S ≥ need; Fail only under `fail`/`continue` when the rows end it (`fail`: F ≥ 1; `continue`: S + U < need) or the deadline passed; Ask only under `ask`, not asked yet, when U = 0 with S < need or the deadline passed; after a Retry `ask` acts as `fail`. `StartAttempt` of a fan-in (any step whose previous step has branch rows) is refused while `queued` with no deadline (never requeued by `MeetJoin`); the Continue path keeps `fanout::continued`. Files: `crates/am-store/migrations/0020_fan_out.sql`, `crates/am-store/src/{fanout.rs,lib.rs}`, `crates/am-engine/src/fanout.rs` (passes `need` and the policy).
2. **Retry re-checks config.** `RetryBranches { config_hash }` is refused unless it equals the run's pinned hash; the engine passes `plan.config_hash` (its own `continue_run` check also stands). Refused: nothing written, the answer stays unapplied. Caps: the one-Retry bound stays store-enforced (S14); no money cap before 4.2 (manager decision). Files: `crates/am-store/src/{fanout.rs,lib.rs}`, `crates/am-engine/src/fanout.rs`.
3. **Engine error paths never drop calls.** On a branch error the coordinator cancels every branch token, drains every branch future to its safe point and commits each returned call (`SettleCall`: from reported usage, else at its reservation) before returning the error; a refused join commit with collected calls settles them the same way before returning. New `Run::settle_dropped` (best effort; an interrupt writes nothing). **Decision:** these error paths never release at zero (a release stays with a join or a stop, which check `sent = no` in the writer); a call that could be released settles at its reservation instead, the conservative side of owner Q2. File: `crates/am-engine/src/fanout.rs`.
4. **Reasons from what is persisted.** New `step_runs.cancel_reason` (`cancelled_at_quorum` | `timed_out` | `cancelled`, set once with `ended_reason`, guarded by the extended `step_runs_ended_reason_once`); `StepRow.cancel_reason`. `MeetJoin` writes `cancelled_at_quorum`; `EndJoin` writes `cancelled` when the committed rows alone end the join, else `timed_out` (**decision:** decided from the rows and the persisted policy, not from the clock, so the reason matches the engine's own words). `ended_reason` stays `cancelled_at_join` (manager decision). `fanout::missing_reason` maps from the persisted row (failed → `Failed`, `timed_out` → `TimedOut`, `cancelled_at_quorum` → `CancelledAtQuorum`, anything else → no line, so the fan-in start is refused rather than mislabelled; `cancelled` never reaches a fan-in that starts). The Failure item and Question name a branch this join cuts "timed out" at the deadline, else "cancelled", and an earlier end from its `cancel_reason`. Files: 0020, `crates/am-store/src/{fanout.rs,lib.rs}`, `crates/am-engine/src/{fanout.rs,run.rs}`.
5. **Lineage.** `fanout::check_start`: a fan-in's `branch_output`/`branch_missing` inputs must each name the latest attempt of a branch of its fan-out, once, and cover every branch. File: `crates/am-store/src/fanout.rs`.
6. **No fallback to another seat's plan.** `Run::plan_of` returns `Result` and refuses a branch whose seat the plan lacks (callers in `run.rs`, `resume.rs` use `?`); `fan_state` compares the set of branch keys with the plan's seats; the store refuses a branch `StartAttempt` whose seat is not its `branch_key` (a blank seat included). Files: `crates/am-engine/src/{run.rs,resume.rs,fanout.rs}`, `crates/am-store/src/fanout.rs`.
7. **`retry` and `apply_fail` call `run_open_for`.** File: `crates/am-store/src/fanout.rs`.
8. **Tightened relaxed triggers.** `step_runs_writes_set_at_start` and `step_runs_document_set_at_start` allow the never-started write only from `OLD.status = 'running'` with a resolved, unclosed `continue_with_finished` Question on that step resolved by a person (`json_extract(resolved_by, '$.kind') = 'human'`). File: 0020.
9. **Rowids kept.** 0020 copies `rowid AS old_rowid` aside and re-inserts with it. File: 0020.
10. **Nits.** `inbox_items_choices_made` refuses a Question mixing `split_input`/`use_fallback` with any fan-in choice. `branch.cancelled_at_join` audits `settled_call` only for a call actually settled from usage or released (a lost one is counted in `lost_calls` only) and adds `reason`. Files: 0020, `crates/am-store/src/fanout.rs`.
11. **Register.** No entry named it: new **DR-256** (target 4.2): the cap check at the branch step, run, seat, workflow and company scopes inside each branch reservation's one writer transaction, with a concurrent-branch test. File: `docs/deferred-register.md`.

**HOLD (Continue with zero succeeded branches):** not built.

**Existing tests changed:** only the one F6 assertion the manager decisions name (`crates/am-e2e/tests/engine/fanout_branch_failure.rs`, `a_branch_failing_after_its_fallback_fails_the_run_under_fail`): "the body does not name `branch:seat-one`" became "names `branch:seat-one (cancelled)` and never `branch:seat-one (failed)`" (item 4). No other test edited, weakened, skipped or deleted.

**Verification:** `cargo nextest run -p am-store --test fanout_store`: 37 passed. The ten fan-out e2e targets: 42 passed. `just check` green: **2,575 passed, 8 skipped** (2,555 before plus the 20 round-1 tests); fmt, clippy `-D warnings`, doctests, check-deps, check-forbid, denylist, runtime-paths, fixed-hosts, seam-guard, register (256 entries), `agentic validate` 0 errors 0 warnings.

**Size:** production code and migrations `git diff --numstat e0b66e0`: +3,927 / −491, **3,436 net** (about 3,104 before this round, so +332). Under the 3,600 split line.

### Owner answers after round 1 (2026-12-02, verbatim)

1. HOLD item, Continue with no branch succeeded: "Refuse Continue when no branch succeeded; the message names Retry and Stop as the options." Built below, in the writer.
2. DR-255: "Accept DR-255 as built, keep it open." No code change; DR-255 stays open.
3. Q1 caps reading: "Accept the Q1 caps reading, and extend DR-240 so 4.2's budget tests cover Retry and fan-out branches." DR-240 extended (and DR-256's branch-scope check named there too).

**Red run (manager, 2026-12-02, before any `src/` change for answer 1):**

```
$ cargo nextest run -p am-store --test fanout_store continue_is_refused
thread 'continue_is_refused_when_no_branch_succeeded_and_names_retry_and_stop' panicked at crates/am-store/tests/fanout_store.rs:3045:10:
Continue with no branch succeeded is refused: ()
Summary 1 test run: 0 passed, 1 failed, 37 skipped
```

**Built (manager, 2026-12-02):** `crates/am-store/src/overflow.rs` refuses a `continue_with_finished` answer when no latest branch attempt succeeded, in words naming Retry and `agentic stop`, with nothing written (new `fanout::succeeded_branches`). Test `fanout_store.rs::continue_is_refused_when_no_branch_succeeded_and_names_retry_and_stop` (red above, now green). Register: DR-240 extended with the owner's words (Retry and fan-out branch tries in 4.2's budget tests, referencing DR-256); DR-255 records the owner's acceptance and stays open (target `unassigned`).

**Verification:** `just check` green: 2,576 passed, 8 skipped. Net production code +3,950 / −491 = 3,459 lines (under 3,600). Tests: 7,751 lines in new files plus +313 / −274 in existing ones.

### Round 2 (manager triage, 2026-12-02; final round): fix list, tests first

Each item gets a failing test first (red run logged below under "Round 2 red run" before any `src/` or migration change), then the fix. No commit, no cargo clean, no new dependency; `just check` stays green. Net production code is 3,459 before this round: the owner's split rule stops it at 3,600 net. If a fix would pass that, stop before it and list the items left.

1. **One clock for the join deadline.** The writer computes the deadline from its own clock: `BeginFanOut { timeout_ms }` sets deadline = writer now + timeout; `RetryBranches { timeout_ms }` sets deadline = max(the answer's `resolved_at`, writer now) + timeout (the `deadline: String` fields are replaced by `timeout_ms`). The engine sleeps until the time left before the stored deadline (read back from the fan-in row), instead of arming from `join.timeout` at `Instant::now()`. Tests: an e2e test where a Retry is followed by the retried branch timing out and the run ends cleanly; an engine or e2e (or store) test showing the writer refuses an early timeout `EndJoin` (writer clock before the stored deadline, or an equivalent).
2. **"Deadline not reached yet" is not a refusal.** When the writer refuses a timeout outcome because the deadline has not passed, the engine sleeps the time left and decides again; it never gives up after three yields. Test: the engine's clock reaches the deadline before the writer's; the run still ends by its timeout policy.
3. **`settle_dropped` releases on proof.** When `StopCall.release` is set it sends a release (the writer re-checks `sent = 'no'`, owner Q2: release at zero only on proof); a failed settle or release is written to the run log, never dropped with `let _`. Test: an unsent dropped call is released at zero.
4. **The failing branch's own call** settles from its reported usage when the usage is known; otherwise unchanged (resume charges the reservation). If that needs more than about 60 lines, record it as a register entry instead and say so.
5. **Retry re-reads the project's config hash** just before `RetryBranches`, not the hash loaded with the plan. Test: the project's config changes between plan load and the Retry apply; the Retry is refused, nothing changes.
6. **`RetryBranches` and `BeginFanOut` refuse a deadline earlier than the writer's now** (with item 1, a timeout of 0 or a resolved time that makes the deadline already past is refused). Store tests.

### Round 2 red run (tester, 2026-12-02; no `src/` file or migration touched)

**Tests written (new), by item:**
- Item 1, `crates/am-store/tests/fanout_store.rs`: `the_writer_sets_each_join_deadline_from_its_own_clock_and_the_timeout` (`BeginFanOut { timeout_ms }` persists writer now + timeout; `RetryBranches { timeout_ms }` persists max(the answer's `resolved_at`, writer now) + timeout). `crates/am-e2e/tests/engine/fanout_branch_failure.rs`: `after_a_retry_the_retried_branch_timing_out_ends_the_run_cleanly` (ask, Retry, the retried attempt hangs past a 300 ms join timeout: run failed, attempt 2 `cancelled_at_join`, one Question, one Failure item naming `branch:seat-two` "timed out", nothing open). The writer refusing an early timeout `EndJoin` is the existing `a_timeout_end_join_before_the_persisted_deadline_is_refused`, now on a 24 h timeout (rig edit below).
- Item 2, `crates/am-e2e/tests/engine/fanout_join.rs`: `the_engine_reaching_the_deadline_before_the_writer_waits_and_ends_the_run_by_its_policy` (the run's clock a day ahead of the wall clock, tokio paused, join timeout 300 ms, `fail`: the run ends `failed` by its policy, every branch `cancelled_at_join`, one Failure item naming each branch "timed out", nothing open).
- Item 3, `crates/am-e2e/tests/engine/fanout_stop.rs`: `an_unsent_call_dropped_on_an_error_path_is_released_at_zero`. As F15, the probe stops the run after `seat-two`'s reservation and before its sent mark, and it plants a fault that refuses the stop's commit, so the drive returns the store's error. `seat-two`'s call (`sent = no`) must then be `released` at 0, not left open. **Note for the manager:** today `settle_dropped` cannot be handed a `release: true` call through the public API, because there is no await between `ReserveCall` and `MarkSent` (round 1's finding). The one reachable error path that drops an unsent call is a refused `StopRun`: `stop_branches` returns its error with the calls. To pass, that error path must hand its calls to the release-on-proof settle. This goes a little beyond item 3's wording.
- Item 4, `crates/am-e2e/tests/engine/fanout_resume_kill.rs`: `a_failing_branch_s_own_call_settles_from_its_reported_usage`. Round 1's fault refuses `seat-two`'s finish after its model reported `USAGE`. Its call must be settled from that usage: tokens (1,000 in, 100 out), ledger `settled` at 4,500 micro-USD. Today it is marked `lost` at the reservation. The test is simple, so it is written.
- Item 5, `crates/am-app/tests/fanout_cli.rs`: `a_retry_applied_after_the_project_config_changed_is_refused_and_nothing_changes`. `agentic gate` answers `retry_branches`. The first provider the gate builds (after `pinned_plan`'s pin check, before any Retry call; asserted by the call counts at that moment) rewrites `seats/lead.md`. Then: no branch is retried, no model is called again, the fan-in is still `waiting_human`, and the answer stays unapplied.
- Item 6, `fanout_store.rs`: `a_join_deadline_that_is_not_after_the_writer_s_now_is_refused`. `BeginFanOut` and `RetryBranches` with `timeout_ms: 0` are refused with nothing changed, and the refused Retry stays unapplied. With a 24 h timeout, the Retry is then taken.

**Names the tests pin:** `WriteCommand::BeginFanOut { fan_in_step_run_id, timeout_ms: u64, need, on_branch_failure }` and `WriteCommand::RetryBranches { fan_in_step_run_id, item_id, timeout_ms: u64, config_hash }`. The `deadline: String` fields are gone.

**Existing tests edited (setup only, no assertion changed), all in `crates/am-store/tests/fanout_store.rs`:**
- Rig: `begin`, `begin_with`, `started_with` and `retry` take `timeout_ms: u64`, not a deadline string. Why: item 1 replaces the field.
- New constants `PASSED_MS` (5 ms; `begin_with` then sleeps 20 ms so the writer's deadline has passed) and `OPEN_MS` (24 h). They stand in for the round-1 rig's passed `DEADLINE` and future `FUTURE`/`LATER`.
- Every call site changed accordingly: `DEADLINE` → `PASSED_MS`; `FUTURE`/`LATER` → `OPEN_MS`.
- The three command literals (S6's actor loop, S17's actor loop, item 2's snapshot test) changed `deadline: …` → `timeout_ms: …`.
- `FUTURE` was removed (now unused). `DEADLINE` and `LATER` stay only for S6's and S14's assertions and S6's raw `UPDATE` guards.
- Check: in a temporary copy of the file (`deadline` computed in the test as now + `timeout_ms`; run once, clippy `-D warnings` clean, deleted), 37 of the 40 store tests passed. The three that failed:
  - item 6's test: `BeginFanOut with a timeout of 0: refused, but it was written`;
  - S6 and S14 (the conflict below).

**Conflict for the manager (two assertions):**
- S6 (`begin_fan_out_moves_the_fan_in_to_waiting_branches_with_its_deadline_once`) asserts `join_deadline == Some(DEADLINE)`.
- S14 (`a_retry_answer_queues_…_with_a_new_deadline`) asserts `join_deadline == Some(LATER)`.
- Once the writer computes the deadline, no caller can choose a fixed time, so both fail after the fix: `left: Some("<writer now + timeout>")`, `right: Some("2026-12-01T10:30:00.000Z")` / `Some("2026-12-02T11:30:00.000Z")`.
- I did not change them. Suggested replacement: assert a deadline is set (S6) and that it changed (S14). The exact value is now pinned by item 1's new store test.

**Risk for the coder (no test edited for it):**
- The existing paused-time timeout tests run on `FakeClock` (2026-11-24) and tokio's paused clock: F3, F4 and F19 (`TIMEOUT` = 60 s), plus `asking`'s 10 s branches.
- Today they pass only because the engine-written deadline lies in the wall clock's past.
- With a writer-clock deadline (wall clock + 60 s), they will wait for real time unless the writer's clock and the engine's agree. The new round-2 e2e tests use a 300 ms join timeout so they finish either way.

**Commands and failing output** (`cargo xtask denylist`: 432 files clean; clippy `-D warnings` clean on the four e2e targets and `fanout_cli`; rustfmt applied):

```
$ cargo nextest run -p am-store --test fanout_store
error[E0559]: variant `WriteCommand::BeginFanOut` has no field named `timeout_ms`      (fanout_store.rs:419, 1145)
error[E0559]: variant `WriteCommand::RetryBranches` has no field named `timeout_ms`    (fanout_store.rs:656, 1925, 2513)
error: could not compile `am-store` (test "fanout_store") due to 5 previous errors

$ cargo nextest run -p am-e2e --test fanout_branch_failure --test fanout_join --test fanout_stop --test fanout_resume_kill --no-fail-fast
FAIL fanout_branch_failure after_a_retry_the_retried_branch_timing_out_ends_the_run_cleanly
  fanout_branch_failure.rs:599: the run goes on after the Retry and ends by its timeout: Stopped { .., status: "failed",
  source: Invalid("refused: the join of `gather` (`on_branch_failure: fail`; 2 succeeded, 0 failed, 1 unfinished of 3 needed; deadline ahead) does not end that way now; nothing was changed") }
FAIL fanout_join the_engine_reaching_the_deadline_before_the_writer_waits_and_ends_the_run_by_its_policy
  fanout_join.rs:394: the run ends by its timeout policy, not on the writer's refusal: Stopped { .., status: "failed",
  source: Invalid("refused: the join of `gather` (`on_branch_failure: fail`; 0 succeeded, 0 failed, 3 unfinished of 3 needed; deadline ahead) does not end that way now; nothing was changed") }
FAIL fanout_resume_kill a_failing_branch_s_own_call_settles_from_its_reported_usage
  fanout_resume_kill.rs:540: settled from the usage its provider reported: left: (None, None), right: (Some(1000), Some(100))   (the call is `lost`)
FAIL fanout_stop an_unsent_call_dropped_on_an_error_path_is_released_at_zero
  fanout_stop.rs:392: the unsent call is not left open: [CallRow { status: "issued", settled: false, sent: Some("no"), .. }]
Summary 29 tests run: 25 passed, 4 failed (the 25 existing tests of the four targets pass)

$ cargo nextest run -p am-app --test fanout_cli a_retry_applied_after
FAIL fanout_cli a_retry_applied_after_the_project_config_changed_is_refused_and_nothing_changes
  fanout_cli.rs:723: no branch is retried: left: 2, right: 1   (the change-before-Retry assertion above it passed)
```

### Round 2 manager decisions on the red run (2026-12-02)

- **S6 and S14:** once the writer sets the deadline from its own clock (item 1), no caller can name it, so S6's `join_deadline == Some(DEADLINE)` becomes "a deadline is set, after the writer's start time" and S14's `== Some(LATER)` becomes "the Retry set a new deadline, later than the first". The exact value is pinned by item 1's store test. Not a money, taint or Inbox-authority assertion.
- **Item 3's route:** the reachable unsent-dropped call is a refused `StopRun` whose calls `stop_branches` returns with the error; those calls also go to the release-on-proof settle (the writer re-checks `sent = 'no'`). This is the owner's Q2 rule applied on one more error path, not a new rule.
- **Clocks in F3, F4, F19:** when the writer sets the deadline from the wall clock, the engine must sleep the time left before the stored deadline as read on the same clock the writer used, so paused-time tests stay fast; the coder keeps those tests' assertions and setup unchanged unless a setup edit is the only way, and lists it.

### Round 2 fixes (coder, 2026-12-02; nothing committed, no cargo clean, no new dependency)

1. **One clock for the join deadline.** `BeginFanOut { timeout_ms }` and `RetryBranches { timeout_ms }` replace the `deadline: String` fields; the writer sets the deadline itself: writer now + timeout, and for a Retry max(the answer's `resolved_at`, writer now) + timeout (`fanout::deadline_after`, which replaces `check_time`). New `am_store::now()`, the writer's clock (`now_ts` reads it): the wall clock, or under `test-support` only a test's clock (`am_store::testing::set_writer_clock`). The engine passes the timeout, reads the deadline back from the fan-in row, and measures the time left on `am_store::now()`; it no longer reads `plan.clock` or the answer's time for the join (the engine-side `later` helper is kept `#[cfg(test)]` for its unit test). Files: `crates/am-store/src/{lib.rs,fanout.rs}`, `crates/am-engine/src/fanout.rs`.
2. **"Deadline not reached yet" is not a refusal.** The deadline passes on the writer's clock. Tokio's clock wakes the loop at the time left; while the writer's clock has not reached the stored deadline, `until_passed` goes on waiting in real-time steps of at most 20 ms (`spawn_blocking`, so paused test time does not run on and trip the per-call limit). It never gives up, and the timeout is decided only once the writer will take it. **Decision:** the round-1 refusal retry (`refusals < 3`) stays, for join decisions the rows no longer support; a timeout decision no longer reaches it. File: `crates/am-engine/src/fanout.rs`.
3. **`settle_dropped` releases on proof.** New `WriteCommand::SettleDroppedCall { run_id, call: StopCall }` (engine only). It settles the call the way a stop does (`stop::settle_cancelled_call`): released at zero when `release` is set and the writer sees `sent = 'no'`, else settled from usage or at the reservation, with the same audit entries. `settle_dropped` sends it for each call and writes a failed settle to the run log (`tracing::warn!`) instead of dropping it with `let _`. A refused `StopRun` now hands its calls to `settle_dropped` before returning the error (manager decision: item 3's route). Files: `crates/am-store/src/lib.rs`, `crates/am-engine/src/fanout.rs`.
4. **The failing branch's own call** (about 19 lines, so built rather than registered). `Run::exec`: when a branch's `SettleAndFinishStep` with reported usage is refused, its call goes through `settle_dropped` and settles from that usage before the error returns. Only that command is covered; a branch's document or loop-back finish is not (no fan-out branch uses them today). File: `crates/am-engine/src/run.rs`.
5. **Retry re-reads the project's config.** After the answer is recorded and before the run goes on, `agentic gate` reads the project's current snapshot again for a `retry_branches` answer. If its hash is not the run's pin, the Retry is refused: the answer stays recorded and unapplied, and nothing else changes. File: `crates/am-app/src/gate.rs`.
6. **A deadline not after the writer's now is refused.** `deadline_after` refuses any deadline at or before the writer's now (a timeout of 0, or a time that cannot be represented), with nothing written. File: `crates/am-store/src/fanout.rs`.

**Existing tests changed (with reasons):**
- `crates/am-store/tests/fanout_store.rs`, S6: `join_deadline == Some(DEADLINE)` became "a deadline is set, after the writer's start time".
- Same file, S14: `== Some(LATER)` became "a new deadline, later than the first".
- Both follow the manager decisions. The unused `DEADLINE` constant was removed and its doc line reworded (clippy `-D warnings`).
- Setup only, the only way (manager decision "Clocks in F3, F4, F19"), no assertion changed:
  - F3 and F4 (`fanout_join.rs`) install a writer clock that follows tokio's paused clock, entering the test's runtime so the store's writer thread reads the same paused time.
  - F19 (`fanout_resume_kill.rs`) sets the writer's clock two hours ahead before the resume, so the deadline the writer set has passed while no process ran.
  - Without these edits, F3, F4 and F19 cannot reach the writer's 60 s wall-clock deadline in paused time: F3 and F4 would wait 60 s of real time, and F19 would re-issue calls before the deadline.
- No other test was edited, weakened, skipped or deleted.

**Left for the manager:** `fanout_branch_failure::after_a_retry_a_branch_cut_at_the_quorum_is_named_cancelled_at_quorum` (round 1, item 4; 60 s join timeout on paused time) passes, but it now waits about 60 s of real time for the writer's clock (nextest marks it SLOW; the limit is 300 s). The same setup lines as F3 would make it fast. I did not make that edit, because it is outside the setup edits allowed this round.

**Verification:**
- `just check` green: **2,583 passed, 8 skipped** (2,576 before, plus the 7 round-2 tests), 1 slow (the test above). Also green: fmt, clippy `-D warnings`, the denylist and the other xtask guards, and `agentic validate` (0 errors, 0 warnings).
- A second full run, started by the repo's command hook, failed once on `am-e2e::resume_attempt::the_down_time_does_not_count_against_the_wall_clock`: "about 2 s were left: 1.08 s". It is a wall-clock timing test that no fan-out code touches. It passed when run alone (11.2 s). Treat it as load-flaky and re-run it.

**Size:** production code and migrations, `git diff --numstat e0b66e0` over `/src/` and `migrations/`: +4,049 / −493, **3,556 net** (+97 this round). Under the 3,600 split line.

### Round 2 manager close (2026-12-02)

- Setup-only edit: `fanout_branch_failure.rs::after_a_retry_a_branch_cut_at_the_quorum_is_named_cancelled_at_quorum` (round 1) installs the writer clock that follows tokio's paused clock, as F3 does, so it no longer waits about 60 s of real time (it ran SLOW after item 1). No assertion changed.
- `resume_attempt::the_down_time_does_not_count_against_the_wall_clock` failed once under a concurrent `just check` (wall-clock timing, no fan-out code) and passed alone: load-flaky, recorded for the 3.12 sweep.
- `just check` green: 2,583 passed, 8 skipped. Net production code 3,556 (+4,049 / −493), under the owner's 3,600 split line: no split.
