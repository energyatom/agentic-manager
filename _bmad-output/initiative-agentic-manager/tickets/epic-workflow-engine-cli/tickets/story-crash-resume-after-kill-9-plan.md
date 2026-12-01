---
title: 'Crash resume after kill -9'
type: feature
ticket: 9
created: '2026-12-01'
status: built
baseline_revision: '689c1e962273cd13a8d762ecc667604a8f26f158'
route: full
route_source: auto
risk: high
review: thorough
review_source: ''
lenses_ran: [correctness, adversarial-money-security]
review_loop_iteration: 0
followup_review_recommended: false
context:
  - '{project-root}/docs/owner-standing-rules.md'
  - '{project-root}/docs/deferred-register.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/architecture-agentic-manager/architecture-agentic-manager.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-workflow-engine-cli/tickets/story-retries-rate-limits-and-the-fallback-chain-plan.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-workflow-engine-cli/tickets/story-cost-settles-per-call-and-rolls-up-plan.md'
warnings: [oversized]
deferred: []
---

<intent-contract>

## Intent

**Story:** 3.9, epic 3 entry 9, "Crash resume after kill -9" (`covers = ["R5"]`, `after = [8]`, risk high, hitl false). The ticket, AD-8 (resume re-issues only the in-flight call), AD-9 (ledger), AD-16 (pinned snapshot), AD-19 (one active run, the queue), AD-20 (cancellation) and EXPERIENCE.md's "Run resumed after crash" state bind it. **Money is an owner stop:** this plan is a draft. No test or code is written until the owner answers the questions at the end.

**Problem:** A run killed with `kill -9` stays `running` forever (DR-108). Its open model call keeps its reservation open. Its open tool call stays `issued`. A run queued behind it never starts (DR-238). A run left "ready to continue" by an API resolve waits for nothing (DR-147). Every path that meets such a run refuses with "resume arrives with story 3.9" (`ready_to_go_on`, am-server's `not_continuable`, `agentic status`). Today the only resumable driver is the spike's (`am-engine/src/journal.rs`), and it handles only a linear workflow with no tools, gates, retries or prices.

**Approach:** A new engine entry, `resume_run`, takes an interrupted run on a plan built from the snapshot the run pinned. It does four things, as `System(resume)`:
- marks each open model call lost (settled at its reservation; Q1);
- closes each open tool call by its AD-8 rule;
- rebuilds the interrupted attempt's conversation from the journal;
- re-enters the same drive loop, so the in-flight call is re-issued once (Q2) and nothing else is sent twice.

Each resume commits one "Resumed after restart" record that names every lost call and its amount. The attempt that was `running` stays the same attempt, so no row goes back to `queued` and the `step_runs_never_requeued` guard stays as it is. To rebuild a multi-turn attempt, each tool turn's reply and each untrusted tool result must be journaled (Q5). Resume runs only from a new interactive `agentic resume` command (Q3). It then starts the queued runs that the dead process would have started (DR-238).

## Boundaries & Constraints

**Always:**
- **AD-8:**
  - Resume starts from the journal, never from memory.
  - Each transition commits before the effect it authorises.
  - An open call becomes `lost` and its ledger row settles at the reservation, in USD and the company currency (`MarkLost`, story 3.7).
  - Only the lost call is re-issued. A settled call, a committed tool call and a finished step are never sent again.
  - `table_write` replays idempotently by (run, step run, call_seq) through story 3.23's receipt: an `issued` call with a committed row write is rebuilt from the receipt, and one without is written once.
- **No-requeue guard kept (ticket):** a resumed attempt stays the same `running` row. Migration 0010's `step_runs_never_requeued` and `step_runs_requeued_only_unstarted` triggers are not touched. A test shows the guard still refuses, in its own words, a move back to `queued` after a resume. No migration relaxes it, and no architect pass is needed for AD-8's diagram.
- **AD-16 / AD-15:** the plan comes from the run's pinned snapshot and pinned Accounts file, checked as `agentic gate` checks them (`am-app/src/gate.rs` `plan_for`, L693). A changed config or Accounts file holds the run in words naming both hashes; nothing is written.
- **AD-10 / AD-27:**
  - Every input's taint comes from its committed journal row.
  - The rebuilt prompt is re-assembled from the pinned plan at the attempt's journaled `started_at` and compared part by part (slot, kind, label, taint, bytes) with its `prompt_parts`. A mismatch fails the step in words, with no call (DR-159).
  - am-engine authors no `Instruction`; resume adds no `Instruction::authored` caller (Type wall decision, 2026-11-24).
  - A journaled reply or tool result keeps its taint at rest, and an untrusted result reaches the model fenced, as it did the first time.
- **AD-19 (owner Q6 of 3.8):** after resume, each workflow with no active run starts its oldest queued run. The queued run re-checks config and caps at its start, as `next_queued` does.
- **Actors:** every resume write is `Actor::System { component: "resume" }`, audited (AD-24, AD-25). The `run.resumed` audit args hold counts, ids and amounts only, never model text.
- **The owner's five points (2026-12-01).** Details are in Design Notes, "Owner's five points".
  - **P1, the guard:** resume allows no new status move. A resumed attempt stays `running`. From there it moves only by the edges it already had, as `System(engine)`:
    - `running → succeeded`, `failed`, `looped_back` or `waiting_human`;
    - `running → cancelled`, and `waiting_human → cancelled`, through Q6's stop as `Human`.

    Both 0010 guards are byte-for-byte unchanged. Every move into `queued` stays refused: from `running`, `waiting_human`, `succeeded`, `failed`, `cancelled` and `looped_back`, and from `waiting_branches` once started.
  - **P2, money:** an open reservation is settled exactly once, at its reservation (Q1 option 1; with option 2, at zero, also exactly once). `mark_lost` updates only `settled = 0` rows, so a second resume changes nothing. The re-sent call is a new `model_calls` row with its own new reservation. After resume no ledger row is `reserved`.
    - Stated plainly: under Q1 option 1 the lost try and its re-send are two tries, each in the ledger once. You may pay for the provider's work twice (at most one extra call per kill). No single try is ever counted twice.
  - **P3, the Inbox:** items are unique per (step run, kind) (0007/0008) and are never replaced. An item open at the kill is not touched: its run is not interrupted, or its gate is re-entered only through `waiting_human`, which raises no new item. A decision recorded before the kill is applied by the one `ApplyResolution` command, which is one transaction and refuses "a decision applied already". So no decision is applied twice.
  - **P4, taint:**
    - The resumed attempt's taint is its committed `step_runs.taint`, raised by the taint of every journaled reply and tool result (Q5).
    - Reason: an untrusted result committed just before the kill may not yet have raised the row through the next reservation.
    - Every reservation, output, row write and document write after resume carries at least that taint.
  - **P5, `table_write`:** a write committed before the kill (its row write and its tool finish are one transaction) is never repeated: its result is rebuilt from the receipt. A write whose transaction did not commit (`issued`, no receipt) is redone once at the same (step run, call_seq). The store's idempotency key refuses a second row even after a second kill.
- **Tests first:** the red run is logged in this plan before any `src/` change.
- **One squash commit.** The plan is built on Opus (money).

**Never:**
- Re-issue a settled call, re-run a finished tool call or start a finished step again.
- Requeue an attempt.
- Auto-replay an external-effect tool call (v1 has none; AD-8: it would go to the Inbox).
- Resume on a config other than the pinned one.
- Resume from `agentic status`, `stop`, `validate`, `accounts` or `serve` (Q3).
- Store a new copy of a step's input text (AD-43: the inputs stay on their producers).
- Add a test seam that shipped code names: the commit probe is test-only, enforced by `cargo xtask seam-guard`.
- Check money caps (epic 4).
- Change the spike driver (`journal.rs`) or its c2 test.

## I/O & Edge-Case Matrix

| # | Scenario | State at kill | Expected after `agentic resume` | Error handling |
|---|---|---|---|---|
| 1 | Between steps | step k `succeeded`, k+1 `queued`, nothing open | k+1 starts as a fresh attempt; nothing lost; record "Resumed after restart · nothing lost" | — |
| 2 | Before a call | attempt `running`, prompt journaled, no `model_calls` row | prompt re-assembled at `started_at` and verified; turn 1 sent once | mismatch: step fails in words, no call |
| 3 | In flight, no byte yet | call reserved, unsettled | call `lost`, settled at its reservation; re-issued once as a new try of the same turn on the same link | — |
| 4 | Mid-stream | as 3, deltas streamed | as 3; the partial text reached `NullSink` only | — |
| 5 | After a tool turn settled | call settled, reply journaled, tool call `issued` or not yet recorded | conversation rebuilt from replies; the tool call runs once at its journaled `call_seq`; the next turn is sent | — |
| 6 | Mid-`table_write` | tool call `issued`, row write not committed | the row is written once at the same (step run, call_seq) | — |
| 7 | `table_write` committed | row write and tool finish committed (one transaction) | the engine result is rebuilt from the receipt; no second row | — |
| 8 | Other tool `issued` (testkit runner only) | `issued` | finished `failed` "interrupted by a restart"; the model reads that as an untrusted error result | — |
| 9 | Final call settled with the step's finish | one transaction | the step is `succeeded`; the loop goes on | — |
| 10 | Run finish not committed | every step `succeeded`, run `running` | `FinishRun succeeded`; nothing re-sent | — |
| 11 | Step `failed`, run not finished | — | `FinishRun failed`; no call | — |
| 12 | Waiting at an open gate | `waiting_human`, item open | not interrupted: not resumed, no record; the gate still waits | — |
| 13 | Gate resolved, not applied (DR-147) | item resolved, decision unapplied | the decision is applied (`apply_resolution`), then the run is driven | — |
| 14 | Loop-back committed | `looped_back` plus new `queued` attempts | the queued attempts start; the count comes from the journal | — |
| 15 | Iterations cap | 2 of 3 turns settled, turn 3 lost | the re-issued turn 3 is the last; the lost try uses no turn | cap: Failure item as today |
| 16 | Wall clock (Q4) | attempt ran 4 of 10 min before the kill | 6 min left from resume; the down-time does not count | cap: Failure item |
| 17 | Retries (Q4) | a lost retry on link 0, try 2 of 3 | the re-issue is try 3 on link 0; the lost try does not count against `MAX_TRIES` | — |
| 18 | Switched link | lost try on fallback link 1 | re-issued on link 1 (sticky, from the journal) | — |
| 19 | Config changed | pinned hash ≠ files | nothing written; words name both hashes; "put the files back, or `agentic stop`" | exit 1 |
| 20 | Accounts changed | `accounts_sha256` ≠ file | as 19 | exit 1 |
| 21 | Killed twice | second kill during the re-issue | each kill loses at most its own in-flight call; two records | — |
| 22 | Queued behind a dead run (DR-238) | R1 interrupted, R2 `queued` | R1 resumes; when it ends, R2 starts on the config as it is then | R2 refused: stays queued with words |
| 23 | Queued, active run already finished | R1 finished, R2 still `queued` | R2 starts | as 22 |
| 24 | `agentic run W` while W's run is interrupted | — | starts nothing new (AD-19); queues as today and names the interrupted run, "`agentic resume` goes on with it, `agentic stop` cancels it" | — |
| 25 | `agentic stop` on an interrupted run (Q6) | — | open calls lost at reservation; open tool calls `failed`; running steps and run `cancelled`; nothing sent | — |
| 26 | Second process | another process holds the lock | refused naming the holder (existing `Locked`) | exit 1 |
| 27 | Tainted producer | producer committed tainted | the resumed request fences its output; the attempt stays tainted (DR-129) | — |
| 28 | Guard | after any resume | `UPDATE step_runs SET status='queued'` on a started attempt aborts with "an attempt never goes back to queued" | — |
| 30 | P1: every move into `queued` | after an `agentic resume`, a raw `UPDATE` to `queued` from each of `running`, `waiting_human`, `succeeded`, `failed`, `cancelled`, `looped_back`, and a started `waiting_branches` | each aborts with its trigger's words; the row is unchanged | — |
| 31 | P2: resumed twice | lost call L already settled by the first resume | the second resume leaves L's ledger row unchanged; the record lists only newly lost calls | — |
| 32 | P2: totals | after resume | Σ ledger settled = Σ served tries at their terms + Σ lost tries at their reservations; no row `reserved` | — |
| 33 | P3: open gate item | killed while `waiting_human` with its Review open | after resume, exactly one Review item for that attempt, still open | — |
| 34 | P3: gate queued at kill | gate attempt `queued` | after resume, one Review item, raised once | the store refuses a second (unique key) |
| 35 | P3: decision recorded before the kill | approve or return committed, applied or not | applied exactly once; a second apply is refused "applied already" and changes nothing | — |
| 36 | P4: tainted before the kill | attempt tainted (input or tool result), killed mid-turn | resumed reservations, output, row after-images and the document version are tainted; the rebuilt conversation fences the untrusted parts | — |
| 37 | P4: untrusted result journaled, row not yet raised | kill after `FinishToolCall` with an untrusted result, before the next reservation | the resumed carry is tainted from `result_taint` | — |
| 38 | P5: `table_write` committed | receipt present | no new row and no new `row_history`; the result is rebuilt | — |
| 39 | P5: `table_write` not committed, killed twice | `issued`, no receipt | exactly one row after the final resume | — |
| 29 | Old database | version 15 with open calls | migrates to 16; resume of an attempt with no journaled replies and more than one settled turn fails the step in words ("its turns were not journaled by this version"), with no call | — |

</intent-contract>

## Code Map

Line numbers are on `3791ed3`.

- **`crates/am-store`:**
  - `migrations/0016_resume.sql` (new, additive). Three tables, each append-only (no-update, no-delete and never-replaced triggers, as 0009):
    - `turn_replies`: `call_id` UNIQUE, referencing `model_calls`; `step_run_id`; `text`; `tool_calls_json`; `taint`. The assistant message of a settled tool turn.
    - `run_resumes`: `id`, `run_id`, `at`, `lost_usd`, `lost_company`, `currency`.
    - `resume_lost_calls`: `resume_id`, `call_id`.
  - Also in 0016: `tool_calls` gains `result_text` and `result_taint`, set once at finish for an `untrusted` result (trigger). `SCHEMA_VERSION` becomes 16 in `src/migrations.rs`.
  - `src/lib.rs` commands:
    - `SettleCall` (L390) gains `reply: Option<TurnReply>`, committed with the settlement.
    - `FinishToolCall` (L512) gains `result: Option<UntrustedText>`.
    - New `RecordResume { run_id, lost: Vec<String> }`. It sums the lost calls' settled amounts from the ledger, audited `run.resumed`.
    - New `CancelInterruptedRun { run_id }` (Q6): it marks lost, fails the tool calls and cancels, in one transaction, audited.
  - `src/lib.rs` readers:
    - `interrupted_runs()`, next to `unfinished_runs` (L3662): unfinished, not queued, and not just waiting at an open gate.
    - `turn_replies(step_run)`, `resumes(run)`.
    - `ToolCallRow` (L3509) gains the result fields.
  - `src/ledger.rs` `mark_lost` (L256): unchanged.
- **`crates/am-engine`:**
  - `src/resume.rs` (new):
    - `pub async fn resume_run(store, run_id, plan, cancel) -> Result<Resumed, RunError>`: checks, then marks lost, closes tool calls, records the resume, then the drive.
    - `fn rebuild(...)`: the prompt re-assembled at `started_at` and verified, then the replies and tool results in `call_seq` order. Engine results come from `toolgate::engine_result_of` and the receipt.
    - Resume state: the turn number, the sticky link from the last try's `account`/`model`, the tries used on that link, the wall clock left (Q4).
  - `src/run.rs`:
    - `run_step` (L1535) splits into start (today's fresh path) and `turns(…, Resumed)`. The deadline takes the wall clock left (L~1650 comment).
    - `try_chain` (L2263) starts from the resumed link and try count.
    - The tool turn's `SettleCall` carries the reply; `tool_call` (L2057) journals an untrusted result's text.
    - `ready_to_go_on` (L910) and its words name `agentic resume`.
    - `Run` holds one `Reader` (DR-125).
    - Module docs (L120-L123: "Not here: resume").
  - `src/lib.rs`: `pub mod resume`; a test-only `resume_run_probed` / `run_plan_probed` taking a commit probe (named only by tests, seam-guard).
- **`crates/am-app`:**
  - `src/resume.rs` (new): `agentic resume [--project <folder>]`.
    - Interactive terminal only.
    - Opens the project.
    - For each interrupted run: `plan_for` the pinned snapshot (shared with `gate.rs`), `resume_run`, then prints `Resumed after restart · lost N in-flight call(s) (<amount in company currency>)` and `run <id> <status>`.
    - Then `start_queued_after` for every workflow with queued runs and no active run.
    - Exit codes as `agentic run`.
  - `src/gate.rs`: `plan_for` (L693) moves to a shared fn.
  - `src/run.rs`:
    - `status` (L1501) prints each record under its run, and "interrupted — `agentic resume` goes on, `agentic stop` cancels" for an interrupted run; the L1574 line is updated.
    - `stop` (L1594) also cancels interrupted runs (Q6).
    - `start` (L1064) names an interrupted run it queues behind.
  - `src/main.rs`: the `resume` subcommand and its usage line.
- **`crates/am-server`:** `src/envelope.rs` L233 and `src/inbox.rs` L350: the words name `agentic resume`.
- **`crates/am-testkit`:**
  - `ScriptedTurn::hang` (park before any event) and `hang_after(n)` (park after n deltas). Each writes a marker file.
  - `CrashChild` helpers: re-exec the test binary, wait for the marker, `Child::kill` (SIGKILL), restart.
  - `HoldAfterCommit(n)`, the commit probe.
- **`xtask/src/seam_guard.rs`:** the probe entry points are added to the test-only names.
- **Fixtures:** `fixtures/projects/resume/`: one workflow `two-step`:
  - `draft` declares `table:` and calls `table_write` once, then gives its final answer;
  - `check` is a single turn;
  - every model is on `local-lmstudio`, under FakeLlm.
- **Golden:** `crates/am-e2e/tests/golden/golden_so_far.rs` gains a resumed variant (quality plan duty). `fixtures/golden/so-far/snapshot.txt` is unchanged; the variant's own snapshot differs only by the lost call and the record.
- **Docs:** `docs/deferred-register.md` rows (below).

## Tasks & Acceptance

**Execution:**
- [ ] **Before the build:**
  - the owner answers Q1–Q6;
  - the answers are recorded under Design Notes;
  - the plan is committed on `story/3-9`;
  - tests are written from the ACs and the matrix, and the red run is logged here.
- [ ] `crates/am-store/migrations/0016_resume.sql`, `src/lib.rs`, `src/migrations.rs` -- the tables, commands and readers above -- Q5's journal and the resume record.
- [ ] `crates/am-engine/src/resume.rs`, `src/run.rs`, `src/lib.rs` -- `resume_run`, the split `run_step`, the reply journaling, one reader per run, and the probe seam -- AD-8 resume.
- [ ] `crates/am-app/src/resume.rs`, `src/run.rs`, `src/gate.rs`, `src/main.rs` -- `agentic resume`, the status lines, `stop` on interrupted runs, the shared `plan_for` -- the outer surface.
- [ ] `crates/am-server/src/envelope.rs`, `src/inbox.rs` -- the words only.
- [ ] `crates/am-testkit/src/lib.rs`, `xtask/src/seam_guard.rs` -- hang points, the crash child, the probe; the seam rule.
- [ ] Tests (red first):
  - `crates/am-e2e/tests/engine/resume_kill_transitions.rs` (new target);
  - `crates/am-e2e/tests/engine/resume_attempt.rs`;
  - `crates/am-e2e/tests/trust/taint_resume_inputs.rs`;
  - `crates/am-store/tests/resume.rs`, with a version-15 migration fixture;
  - `crates/am-app/tests/resume_cli.rs`;
  - the `golden_so_far` variant.
- [ ] `docs/deferred-register.md` -- close and retarget the rows below, and add new rows at triage.

**Acceptance Criteria:**
- **AC1 (the ticket's verify).** Given the `two-step` fixture run on FakeLlm in a child process re-executed from the test binary, which runs the same engine code `agentic run` runs (as spike c2 does: the shipped `agentic` binary wires no FakeLlm, and seam-guard keeps it that way), when the parent sends SIGKILL (`Child::kill`) after each journal commit N = 1..last (held by the test-only commit probe), mid-stream (`hang_after(1)`), before a call, after a tool turn's settle, and between `table_write`'s `issued` and its row write, and restarts with `resume_run` each time, then:
  - every run ends `succeeded`;
  - `table_rows` holds exactly one row per `table_write`;
  - each kill re-issued at most the one call that was open, and no settled call was re-sent;
  - the `run_resumes` record names each lost call;
  - the ledger's settled totals equal the sum over `model_calls`: each served try priced at its reserved terms, plus each lost call at its reservation, in USD and the company currency.
- **AC2 (outermost surface).** Given `agentic run two-step` in a child process (with `FakeTerminal` and FakeLlm) killed with SIGKILL while `draft`'s second turn streams, when the owner runs `agentic resume --project <folder>` on an interactive terminal:
  - it prints `Resumed after restart · lost 1 in-flight call (<amount>)` and `run <id> succeeded`;
  - `agentic status` shows the same line under the run;
  - the lock left by the dead process is taken over.
- **AC3.** Given any resume, when a test updates a started attempt's status to `queued`, then SQLite aborts with "an attempt never goes back to queued" (the guard is unchanged).
- **AC4 (DR-238).** Given R1 interrupted and R2 queued behind it, when `agentic resume` runs, then R1 resumes and, once it ends, R2 starts on the config as it is then. With the config changed, R2 stays queued with the queued-run words.
- **AC5 (DR-147).** Given a gate resolved through the API and not applied, when `agentic resume` runs, then the decision is applied and the run goes on to its end or its next gate.
- **AC6 (DR-124, DR-136).** Given an attempt with 2 of 3 turns settled and 4 of 10 minutes used, resumed in a new process, then it has one turn and about 6 minutes left (Q4), counted from the journal and not from memory.
- **AC7 (Q6).** Given an interrupted run, when the owner runs `agentic stop --project <folder>`, then the open call settles lost at its reservation, the run is `cancelled`, and nothing is sent.
- **AC9 (P1).** Given a run killed mid-stream and resumed with `agentic resume` (as in AC2), when the test then tries each move into `queued` of matrix row 30 on that project's `state.db`, then each is refused in its trigger's words and the resumed attempt moved only `running → succeeded`.
  - Failing-first test: `resume_cli.rs::guard_refuses_every_move_back_to_queued_after_resume`.
  - Engine twin over all kill points: `resume_kill_transitions.rs::no_attempt_ever_moves_back_to_queued`, which checks the audit's status trail for each attempt.
- **AC10 (P2).** Given kills mid-stream, then again during the re-send, when `agentic resume` has run twice:
  - each lost call settled exactly once at its reservation;
  - each re-send has its own new reservation;
  - Σ settled equals matrix row 32;
  - no ledger row is `reserved`.

  Tests:
  - `resume_cli.rs::a_lost_call_is_settled_once_and_its_resend_reserved_anew`;
  - `resume_kill_transitions.rs::ledger_totals_equal_the_call_list_after_every_kill`;
  - `resume_kill_transitions.rs::no_reservation_is_left_open_after_resume`;
  - `am-store/tests/resume.rs::a_second_mark_lost_changes_nothing`.
- **AC11 (P3).** Given a run killed while its gate waits (and, separately, with its gate `queued`), when `agentic resume` runs and then `agentic status` lists items, then exactly one Review item exists for the gate attempt. Given an approve recorded through the API before the kill, when `agentic resume` runs twice, then the approve is applied once and the second run finds nothing to apply.
  - Tests:
    - `resume_cli.rs::an_open_item_comes_back_once`;
    - `resume_cli.rs::a_queued_gate_raises_one_item`;
    - `resume_cli.rs::a_recorded_decision_is_applied_once`.
- **AC12 (P4).** Given `draft` tainted by a fixture-tainted input and killed after its untrusted tool result was journaled (matrix 37), when `agentic resume` runs, then:
  - the resumed request fences that result;
  - the step's output, its row after-image and every later step reading it are marked tainted.

  Tests: `taint_resume_inputs.rs::a_tainted_step_stays_tainted_after_resume` and `taint_resume_inputs.rs::a_journaled_untrusted_result_taints_the_resumed_carry`.
- **AC13 (P5).** Given a kill right after `table_write`'s transaction committed, and separately a kill between `issued` and the row write repeated twice, when each is resumed via `agentic resume`, then:
  - the committed write is not repeated (one row, one `row_history` image, its result rebuilt);
  - the uncommitted write is done exactly once.

  Tests: `resume_cli.rs::a_committed_table_write_is_not_repeated`, `resume_kill_transitions.rs::an_uncommitted_table_write_is_done_once_across_two_kills`.
- **AC8.** Given `agentic resume` when stdin or stdout is not a terminal, then it refuses in words and opens nothing (the real `agentic` binary, `CARGO_BIN_EXE_agentic`).

## Implementation Notes

### Red run (tester, 2026-12-01)

Tests written from the ACs, the matrix and the owner's Q5 conditions, before any `src/` change (no file under a `src/` folder was created or changed):

- `crates/am-store/tests/resume.rs` (944 lines): replies and results journaled once with their taint, the 1 MiB entry limit (refused in words, never truncated), the record's amounts from the ledger, append-only, `a_second_mark_lost_changes_nothing`, `CancelInterruptedRun`, `interrupted_runs`, version 15 → 16.
- `crates/am-e2e/tests/engine/support/resume.rs` (605, rig: `Brain`, in-process kills by a panicking commit probe or an abort in a hanging call).
- `crates/am-e2e/tests/engine/resume_attempt.rs` (938): matrix rows 1–19, 28, 29, AC3, AC6, prompt mismatch, over-size tool turn.
- `crates/am-e2e/tests/engine/resume_kill_transitions.rs` (490): AC1 over every commit N, AC9 twin, AC10, AC13, row 21 (child process, SIGKILL).
- `crates/am-e2e/tests/trust/taint_resume_inputs.rs` (262): rows 27, 36, 37 (AC12), Q5 (a) thinking and (b) taint at rest.
- `crates/am-app/tests/resume_cli.rs` (1,035): AC2, AC4, AC5, AC7, AC8, AC9, AC10, AC11, AC13, rows 19, 20, 23, 24, 26.
- `crates/am-e2e/tests/golden/golden_so_far.rs` (+193): the resumed variant.
- Rewritten older tests: `reply: None` / `result: None` on every `SettleCall` / `FinishToolCall` literal (am-store ledger, call_tries, audit, prompt_journal, rows; am-engine run; am-e2e cost_ledger; am-app status_spend); `call_tries` no longer pins version 15; `handoff_gate_resolve::continue_refuses_a_step_left_running` and `gate_cli::status_shows_each_items_decision_and_who` expect `agentic resume` words.
- Also: `fixtures/projects/resume/` (`two-step`, validates with 0 errors); `[[test]]` entries in am-e2e's Cargo.toml; `rusqlite` as an am-app dev-dependency (AC9's raw updates).

Tester decisions (standing rules: field names, test structure, limits within the ADs): `am_store::JOURNAL_ENTRY_LIMIT = 1_048_576` bytes per reply or result, over it refused in words naming the limit (the documents' 1 MiB); `agentic resume` takes `RunContext`; `CommitProbe = Arc<dyn Fn(u64) + Send + Sync>` called in the driver's task after every journal commit, row writes included; `Resumed { outcome, resume_id, lost }`; testkit `crash::{CrashChild, HoldAfterCommit, hold_here}` and `ScriptedTurn::hang_after(n, marker)`. Each API is pinned in its file's header.

Commands and output (CARGO_TARGET_DIR shared):

```text
$ cargo nextest run -p am-store --test resume --test ledger --test call_tries --test audit --test prompt_journal --test rows
error[E0432]: unresolved imports `am_store::JOURNAL_ENTRY_LIMIT`, `am_store::TurnReply`, `am_store::UntrustedText`
error[E0559]: variant `WriteCommand::SettleCall` has no field named `reply`
error[E0599]: no variant named `RecordResume` found for enum `WriteCommand`
error[E0599]: no variant named `CancelInterruptedRun` found for enum `WriteCommand`
error[E0599]: no method named `turn_replies` / `resumes` / `interrupted_runs` found for struct `Reader`
error[E0559]: variant `WriteCommand::FinishToolCall` has no field named `result`
error[E0609]: no field `result_text` / `result_taint` on type `ToolCallRow`
error: could not compile `am-store` (test "resume") due to 48 previous errors
error: could not compile `am-store` (test "ledger" | "call_tries" | "audit" | "prompt_journal" | "rows")  -- exit 101

$ cargo nextest run -p am-e2e --test resume_kill_transitions --test resume_attempt --test taint_resume_inputs --test golden_so_far
error[E0432]: unresolved import `am_engine::resume`
error[E0432]: unresolved import `am_engine::run::CommitProbe`
error[E0425]: cannot find function `run_plan_probed` in module `am_engine::run`
error[E0432]: unresolved import `am_testkit::crash`
error[E0425]: cannot find function `resume` in module `am_app::cli`
error[E0425]: cannot find value `JOURNAL_ENTRY_LIMIT` in crate `am_store`
error: could not compile `am-e2e` (test "resume_attempt" | "resume_kill_transitions" | "taint_resume_inputs" | "golden_so_far")  -- exit 101

$ cargo nextest run -p am-app --test resume_cli --test status_spend
error[E0425]: cannot find function `resume` in module `am_app::cli`
error[E0599]: no method named `hang_after` found for struct `ScriptedTurn`
error[E0432]: unresolved import `am_testkit::crash`
error: could not compile `am-app` (test "resume_cli") due to 10 previous errors; (test "status_spend") due to 1  -- exit 101

$ cargo nextest run -p am-engine --test run
error[E0559]: variant `WriteCommand::SettleCall` has no field named `reply`  -- exit 101

$ cargo nextest run -p am-app --test gate_cli status_shows_each_items_decision_and_who
FAIL am-app::gate_cli status_shows_each_items_decision_and_who
panicked at crates/am-app/tests/gate_cli.rs:1629:5 (no "interrupted … agentic resume … agentic stop" line)  -- exit 100

$ cargo nextest run -p am-e2e --test handoff_gate_resolve continue_refuses_a_step_left_running
FAIL am-e2e::handoff_gate_resolve continue_refuses_a_step_left_running
panicked at crates/am-e2e/tests/engine/handoff_gate_resolve.rs:686:13: names `agentic resume`: step `draft` attempt 1 of run … was left running, and going on from there (resume) arrives with story 3.9; nothing was changed  -- exit 100
```

Not done by the tester: `fixtures/projects/resume/` is not yet in the justfile's validate list.

### Build (coder, 2026-12-01)

What was built, by crate:

- **am-store:** migration `0016_resume.sql` (`turn_replies`, `run_resumes`, `resume_lost_calls`, each append-only; `tool_calls.result_text` and `result_taint`, set once with the finish, untrusted and tainted only); `src/resume.rs` (`JOURNAL_ENTRY_LIMIT`, `TurnReply`, `UntrustedText`, `TurnReplyRow`, `ResumeRow`; `RecordResume` as `System(resume)` only; `CancelInterruptedRun` as a person only; `Reader::interrupted_runs`, `turn_replies`, `resumes`, `last_write_of`). `SettleCall.reply` and `FinishToolCall.result` refuse, in words naming 1 MiB (1048576 bytes), an entry over the limit, and refuse a clean reply on a tainted attempt or a clean result. `mark_lost` is unchanged.
- **am-engine:** `src/resume.rs` (`resume_run`, `resume_run_probed`, `Resumed`; the checks, the closing writes as `System(resume)`, the DR-147 apply, then the same drive; `resume_step` rebuilds the running attempt: prompt re-assembled at `started_at` and compared part by part, slot, kind, label, taint, text and bytes; conversation from replies and results; carry raised by their taints; the in-flight turn re-issued as a `retry` on its sticky link with the lost try counting no try; the wall clock left from `last_write_of`). `src/run.rs`: `CommitProbe`, `run_plan_probed`, one `tooling_for` for every entry point, `run_step` split into its start and `turns`, `try_chain` starting from a resumed kind and try count, the tool turn's reply journaled with its settlement (a reply over the limit fails the step in words, its tools not run), an untrusted result journaled with its finish (over the limit: the call and step fail in words), `redo_write` for an issued `table_write` at its own place, one `Reader` per run (DR-125), `ready_to_go_on`'s words name `agentic resume` and `agentic stop`. `toolgate.rs`: `count_uses`, so a resumed attempt's journaled uses still count against a tool's per-step limit.
- **am-app:** `src/resume.rs` (`agentic resume`, interactive only); `cli::resume` wraps it in the redaction layer; `gate.rs`'s check 5 is the shared `pinned_plan` (gate's words unchanged); `run.rs`: `status` prints each record and "interrupted — `agentic resume` goes on, `agentic stop` cancels" (only while no process holds the project's lock), `stop` cancels interrupted runs (Q6), `run` names an interrupted run it queues behind; `main.rs` wires `resume`.
- **am-server:** the `not_continuable` fix words and two comments name `agentic resume`.
- **am-testkit:** `crash::{CrashChild, HoldAfterCommit, hold_here}`, `ScriptedTurn::hang_after`.
- **xtask:** seam-guard names `run_plan_probed`, `resume_run_probed` and `CommitProbe` as test-only, and lets `ToolRunner` stand in the signatures of the test-only entry points and `tooling_for`.
- **justfile:** `fixtures/projects/resume/` added to the `validate` list.
- **Register:** DR-108, DR-124, DR-125, DR-136, DR-147, DR-159 and DR-238 closed; DR-126 retargeted to 3.14, DR-129 to 3.12.

Decisions within the plan (standing rules):

- The commit probe counts every write command of the drive and each `table_write` whose row committed (counted in the driver right after the gate answers, not inside `StoreRowWriter`, whose only public items stay the struct and `new`, check-deps R2). The resume's own writes are counted too.
- The rusqlite dev-dependency of am-app is kept: `cargo xtask check-deps` passes, and the connection is used only to show the 0010 triggers refuse a raw move back to `queued` (AC9), as am-store's own tests do.
- Scope trims (each fails the step in words, with no call and nothing spent): an attempt whose schema repair call was under way, or whose final message waited for its repair; an attempt whose tool result was a file part (never journaled as text); a running gate with no decision; an attempt whose model chain had ended before the kill.
- A record names every call of the run that is `lost` and named by no record yet (the calls this resume marks, and any an earlier resume marked before a kill stopped it short of its record), so each lost call is named once.
- A row a step read at its start (`row_inputs`) is read again at resume; a row that changed since makes the prompt check fail the step in words.

Test edits (none weakens, skips or deletes a test):

- `crates/am-store/tests/resume.rs::version_15_migrates_to_16`: the raw version-15 `INSERT INTO tool_calls` lacked `created_at` (NOT NULL since 0007); added `'2026-11-30T10:00:02.000Z'` (a data slip in a never-run body).
- `crates/am-store/tests/call_tries.rs`: `assert!(SCHEMA_VERSION >= 15)` became `const { assert!(SCHEMA_VERSION >= 15) }` (clippy `assertions_on_constants`).
- `crates/am-e2e/tests/golden/golden_so_far.rs`: `let argv = vec![…]` became an array (clippy `useless_vec`).
- `crates/am-e2e/tests/golden/support/mod.rs::render_journal`: renders each resume record under its run line (`resume of run …: Resumed after restart, …`), which the golden variant asserts ("the record is rendered"); a clean run has none, so `fixtures/golden/so-far/snapshot.txt` is unchanged.

- The fixture workflow `two-step` is now `relay` (`fixtures/projects/resume/workflows/relay.yaml`), and the words in `resume_cli.rs`, `resume_kill_transitions.rs` and `support/resume.rs` follow: `cargo xtask denylist` takes every hyphenated fixture file stem as department vocabulary (AD-23) and `two-step` also stands in existing shipped prose, so it failed `just check`. A one-word id is not collected. The plan's text keeps the old name.
- `xtask/tests/seam_guard.rs::am_engine_names_tool_runner_only_in_toolgate` (story 3.3's test of the old rule) now also lets `ToolRunner` stand in the signatures of `run_plan_probed`, `tooling_for` and `resume_run_probed`, the probe entry points the Code Map adds to the test-only names; it still refuses it anywhere else in am-engine.

- Test correction (manager decision, 2026-12-01; AD-9 as built in 3.8): `support/resume.rs::assert_ledger_reconciles` priced every try that is not lost at the served usage; a try that reports no usage (row 17's 503s) settles at its reservation. The helper now expects a lost try or a try with no usage at its reservation and a served try at its usage, and keeps its property: every row settled once, none left reserved, the totals the sum of each try's one settlement.

### Review triage, round 2 (manager, 2026-12-01)

Two Opus reviews; each item is a round-2 fix, with one failing test first:

- **R1** Q2's "re-send the lost call once" holds per turn: a second lost try of the same turn (another kill) is not re-sent; the step fails in words. The live time a call ran before the kill (reservation to kill) counts against the wall clock; only the dead time is excluded.
- **R2** Resume is tied to a person below the CLI: `am_engine::resume::resume_run` (and `resume_run_probed`) take an `Actor` and refuse any but `Actor::Human`; the record and the re-send's audit name the person; the seam guard fences the non-probed `resume_run` (shipped caller: `crates/am-app/src/resume.rs` only).
- **R3** An `issued` `table_write` left for its redo is closed `failed` when the resumed step fails before the redo (gate, inputs refused, rebuild refusal, prompt mismatch, chain ended); no finished run keeps an issued tool call.
- **R4** Q4 across two resumes: a second resume does not count the first resume's down-time.
- **R5** A step that reads row R (`row_inputs`) and updates R with `table_write` resumes: its inputs are rebuilt from the journaled after-image (`step_inputs.from_row`), not the live row, also when another run changed R while this one was dead; their taint is kept.
- **R6** A rebuilt untrusted tool result keeps the label (and content kind) it had the first time (journaled).
- **R7** The record and "lost N in-flight calls" name only calls lost to the restart (marked by the resume), not calls an earlier store-error cleanup marked lost.
- **R8** Test fixes: `resume_cli::a_lost_call_is_settled_once_and_its_resend_reserved_anew` compares served tries with their usage terms; `assert_ledger_reconciles` no longer accepts a served try with dropped usage at its reservation; `guard_refuses_every_move_back_to_queued_after_resume` reads the status trail and asserts the only moves; an engine test exercises Q4's arithmetic with an advancing clock (R4's).
- **R9** Where a resume goes on (retry, fallback, chain ended) comes from the structured columns (`try_kind`, `left_reason`), never from words in `left_words`; a kill between a switch's `SettleCall` and its `model.fallback_used` audit leaves exactly one entry after resume.
- **R10** `redo_write` respects the attempt's wall clock: an attempt past its cap commits no redone row.
- **R11** The resume line never shows 0 in the company currency while the USD amount is above zero (USD words instead).

### Red run of review round 2 (tester, 2026-12-01)

No file under a `src/` folder was changed. Tests:

- New target `crates/am-e2e/tests/engine/resume_review_round2.rs` (`[[test]] resume_review_round2` in am-e2e's Cargo.toml): R1 `a_second_lost_try_of_the_same_turn_is_not_sent_again`, `the_live_time_of_a_call_before_the_kill_counts_against_the_wall_clock`; R2 `resume_is_refused_to_anyone_but_a_person`, `the_record_and_the_resend_name_the_person`; R3 `an_issued_table_write_is_closed_failed_when_the_resumed_step_fails_first`; R4 (and R8's clock) `a_second_resume_does_not_count_the_first_resumes_down_time`; R5 `rows_read_at_start_are_rebuilt_from_the_journaled_after_image`; R6 `a_rebuilt_tool_result_keeps_its_label_and_kind`; R7 `the_record_names_only_calls_lost_to_the_restart`; R9 `where_a_resume_goes_on_comes_from_the_columns_not_the_words`, `a_switch_killed_before_or_after_its_audit_has_one_fallback_entry`; R10 `a_redone_write_past_the_wall_clock_commits_no_row`; R11 `the_resume_line_never_shows_a_zero_company_amount_for_a_paid_loss` (at `agentic status`).
- R1 with real kills: `resume_kill_transitions.rs::killed_twice_loses_two_calls_and_records_two_resumes` is now `killed_twice_in_one_turn_fails_the_step_in_words` (two SIGKILLs in turn 2: the last resume sends nothing, the run fails in words); `resume_cli.rs::a_lost_call_is_settled_once_and_its_resend_reserved_anew` now expects `run <id> failed` and exit 1 (R1) and prices each served try from its ledger terms and its own usage (R8).
- R2 seam guard: `xtask/tests/seam_guard.rs::shipped_code_resuming_a_run_outside_agentic_resume_fails`.
- R8: `support/resume.rs::assert_ledger_reconciles` (a served try must keep its usage); `resume_cli.rs::guard_refuses_every_move_back_to_queued_after_resume` (status trail `[running, succeeded]`).
- Rig: `support/resume.rs` gains `Brain::retry_after`, `kill_in_call_lingering`, `kill_resume_in_call`; its `resume`/`resume_with` and the kill child pass `owner()` to the R2 signature.
- The wall-clock tests use real time, scaled (as row 16): the store stamps the journal with the system clock, so a `FakeClock` cannot move it. R11's record is written as raw rows (a lost call with a USD amount and no company amount, as a pre-0013 ledger row sums), since today's reservations always carry a company amount.

Commands and output (CARGO_TARGET_DIR shared). First on the current signature (before the R2 switch), then with it:

```text
$ cargo nextest run -p am-e2e --test resume_review_round2 --no-fail-fast      (before the R2 signature)
FAIL a_second_lost_try_of_the_same_turn_is_not_sent_again: left "succeeded", right "failed" (RunOutcome … status "succeeded")
FAIL the_live_time_of_a_call_before_the_kill_counts_against_the_wall_clock: about 1.5 s were left (3 s cap, 1.5 s live before the kill): 3.025671875s
FAIL an_issued_table_write_is_closed_failed_when_the_resumed_step_fails_first: closed, never left issued; left "issued", right "failed"
FAIL a_second_resume_does_not_count_the_first_resumes_down_time: about 2 s were left (3 s cap, about 1 s used over two lives): 15.48775ms
FAIL rows_read_at_start_are_rebuilt_from_the_journaled_after_image: moved false: status "failed", reason "… its prompt's part 3 (`row:entries/…@1`), assembled again from the pinned config at its start, is not the part the journal holds …"
FAIL a_rebuilt_tool_result_keeps_its_label_and_kind: the label it had the first time; left "tool:labelled_read", right "web:labelled.example/page"
FAIL the_record_names_only_calls_lost_to_the_restart: nothing lost to the restart: ["01a230cc-…"]
FAIL where_a_resume_goes_on_comes_from_the_columns_not_the_words: link 0 is not tried again; left 2, right 0
FAIL a_switch_killed_before_or_after_its_audit_has_one_fallback_entry: after audit false: one entry per switch: []; left 0, right 1
FAIL a_redone_write_past_the_wall_clock_commits_no_row: no row past the cap
FAIL the_resume_line_never_shows_a_zero_company_amount_for_a_paid_loss: never 0 in the company currency: Resumed after restart · lost 1 in-flight call (EUR 0)
Summary: 11 tests run: 0 passed, 11 failed

$ cargo nextest run -p am-e2e --test resume_review_round2 --test resume_kill_transitions --test resume_attempt --test taint_resume_inputs --no-fail-fast      (with the R2 signature)
error[E0061]: this function takes 4 arguments but 5 arguments were supplied   (resume_run, 5 sites)
error[E0061]: this function takes 6 arguments but 7 arguments were supplied   (resume_run_probed, 5 sites)
error: could not compile `am-e2e` (test "resume_review_round2" | "resume_kill_transitions" | "resume_attempt" | "taint_resume_inputs")  -- exit 101

$ cargo nextest run -p am-e2e --test resume_kill_transitions killed_twice ledger_totals no_reservation      (before the R2 signature)
FAIL killed_twice_in_one_turn_fails_the_step_in_words: left "succeeded", right "failed"
PASS ledger_totals_equal_the_call_list_after_every_kill, no_reservation_is_left_open_after_resume   (R8's stricter helper holds today)

$ cargo nextest run -p am-app --test resume_cli guard_refuses a_lost_call_is_settled
FAIL a_lost_call_is_settled_once_and_its_resend_reserved_anew: panicked at resume_cli.rs:516 (exit code) left 0, right 1
PASS guard_refuses_every_move_back_to_queued_after_resume   (R8: a test fix; the trail is [running, succeeded] today)

$ cargo nextest run -p xtask --test seam_guard shipped_code_resuming
FAIL shipped_code_resuming_a_run_outside_agentic_resume_fails: the server: must fail:   (no finding today)
```

### Review round 2 fixes (coder, 2026-12-01)

- R1: a turn whose tries were lost to a restart more than once is not sent again; the step fails with a Failure item (`Cap::Resume`). **Not done: the live time of a call before the kill.** The journal holds no time after the call's reservation, so the kill's time is unknown; counting it needs a liveness write during every call (for example a heartbeat stamp every few hundred milliseconds). That is a new journal write on the hot path, with an AD-24/25 audit question, and it changes owner Q4's "to its last journal write". Manager triage, round 2 (2026-12-01): R1 live time rejected. With one re-send per turn, the uncounted live time is at most one per-call limit (180 s) per kill, and counting it needs a liveness write per call that would change owner Q4. The test `the_live_time_of_a_call_before_the_kill_counts_against_the_wall_clock` was removed by that decision; DR-242 (target 4.2) carries it.
- R2: `resume_run` and `resume_run_probed` take `by: Actor` and refuse any actor but `Actor::Human`, with nothing written. The resume first writes `run.resume_asked` as the person. `RecordResume` copies that actor into its `run.resumed` entry (`by`), so its pinned fields are unchanged. The first try of a resumed turn is reserved in the person's name. seam-guard fences `resume_run` to the engine's resume and `crates/am-app/src/resume.rs`.
- R3: every early failure of a resumed attempt (`Run::resume_failed`) closes an issued tool call `failed` before the Failure item.
- R4: each earlier resume's down-time is subtracted. That is the time from the attempt's last write before that resume's `run.resume_asked` to the ask itself (`Reader::resume_asks`, `write_times_of`).
- R5: `row_snapshot` takes `at: Option<i64>`. A resumed attempt's `read_rows` reads the after-image its journaled `row` input names. This is still the one read path.
- R6: `UntrustedText.label` is journaled as the result label (`COALESCE` over `tool:<tool>`), and the rebuild uses it.
- R7: the record names only the calls this resume marks lost.
- R9: the decision comes from the columns. A lost try, or a transient left try with no run-log line, is retried on its link; any other left try switches to the next link (or the step fails). A switch writes its `model.fallback_used` entry on resume only when none was written since the try settled (`Reader::fallbacks_since`). Residual: a kill in the one window between a retry's `LeftWords` and its reservation resumes as a switch.
- R10: `redo_write` checks the deadline first. Past it, the call is closed `failed`, no row is written, and the step hits its wall clock.
- R11: the record line uses USD words when the company amount is 0 and the USD amount is not.
- Test edits for the API changes: `label: None` in three `UntrustedText` literals (`am-store/tests/resume.rs`); `row_snapshot(.., None)` in six calls (`am-store/tests/row_inputs.rs`); `read_rows(.., None)` in four unit tests (`am-engine/src/row_inputs.rs`); in `support/resume.rs`, two identical `if` branches merged into one (clippy `if_same_then_else`, same logic).

## Plan Change Log

## Review Triage Log

### 2026-12-01 — Review pass (correctness and adversarial money/security, Opus)
- verdicts: 16 findings (7 correctness, 9 money/security; several shared) — no blocker. Fixed in round 2, tests first (R1–R11 in Implementation Notes): one re-send per turn (R1); resume takes `Actor::Human` and records the person, seam-guarded (R2); an issued `table_write` closed `failed` on every early failure (R3); down-time across two resumes (R4); row inputs rebuilt from the journaled after-image (R5); a tool result's label kept (R6); the record names only calls the resume lost (R7); test fixes (R8); routing from columns, one `fallback.used` audit (R9); `redo_write` checks the deadline (R10); no "EUR 0" for a paid loss (R11).
- rejected: R1's live time between a call's reservation and a kill — not journaled; bounded to one per-call limit per kill once a turn is re-sent at most once; counting it needs a liveness write per call and would change owner Q4 (DR-242, target 4.2).

## Design Notes

### Decisions within the ADs (planner, under the standing rules)

- **Same attempt, no requeue.** AD-8's diagram has no edge from `running` back to `queued`. A resumed attempt keeps its row and status, and only its in-memory state is rebuilt. This keeps both 0010 triggers, so the ticket's "relax deliberately" branch is not taken and no architect pass is needed.
- **The prompt is rebuilt by re-assembly, not from stored text.** Rebuilding `Instruction` parts from journal text would need a new `Instruction::authored` caller in am-engine (Type wall). Re-assembly from the pinned plan at `started_at`, then a part-by-part comparison with `prompt_parts`, gives the same request or a refusal (DR-159). An attempt's start and its prompt parts commit in one transaction, so no prompt is ever "half assembled" in the journal.
- **The lost try's kind.** 0015's CHECK allows only `first|retry|fallback` and cannot be altered without a table rebuild. The re-issue is a `retry` on the same link and turn. The record and `resume_lost_calls` say which call it replaces, and the run log shows "re-issued after restart".
- **Interrupted, defined.** A run is interrupted when it is unfinished, not `queued`, and one of these holds:
  - a step is `running` and is not a resolved gate;
  - a call is unsettled;
  - a tool call is `issued`;
  - a gate is resolved and not applied;
  - nothing is running or waiting while a step is `queued`.

  A run that only waits at an open gate is not interrupted.
- **Run-log and record words** follow EXPERIENCE.md, currency-neutral (owner, 2026-11-25): "Resumed after restart · lost 1 in-flight call (€0.40)" or "· nothing lost". The amount is the record's company amount, formatted as `agentic status` formats spend.
- **The kill test's hold** is a commit probe on a test-only entry point (as `run_plan_with_tools` is), so the kill lands exactly after a named transition. The hold point writes a marker, and the parent then sends SIGKILL. Kills from outside at random times would be flaky.
- **DR-125 folded in:** one `Reader` per run, held by `Run`, instead of opening one per turn.

### Owner's five points (coordinator, 2026-12-01)

- **P1, holds.** Resume relaxes nothing. AD-8 has no edge back to `queued` from `running` or `waiting_human`, so the design keeps the attempt's own row.
  - The only moves a resumed attempt makes are its existing edges: to `succeeded`, `failed`, `looped_back` or `waiting_human` as `System(engine)`, and to `cancelled` through Q6's `agentic stop` as `Human`.
  - The interrupted state itself is not a status: the row stays `running`. That is why no trigger changes.
- **P2, holds as worded per try; read the caveat.**
  - Q1 option 1: the open reservation is settled once, at its reservation. Q1 option 2: it is settled once, at zero. Either way it is never left open and never settled twice.
  - The re-send is a separate try with its own reservation.
  - If "never charged twice" means you should never pay for the lost call's provider work and for its re-send together, only Q1 option 2 gives that. It under-counts whenever the provider did bill the lost call. The plan does not hide this trade-off: it is Q1.
- **P3, holds.**
  - (step run, kind) is unique, and `inbox_items_never_replaced` refuses a replacement.
  - `ApplyResolution` is one transaction and refuses "applied already".
  - Resume never creates an item for an attempt already `waiting_human`.
- **P4, holds, with one fix this plan adds.** An untrusted tool result taints the attempt only "with the next reservation", so a kill between the result and that reservation would lose the raise. Resume therefore raises the carry from the journaled `result_taint` and reply taint (Q5's columns). Without Q5 option 1 this point cannot hold for that kill window: under option 3 such an attempt fails instead of resuming.
- **P5, holds.** It relies on story 3.23's single transaction (row write, receipt and tool finish together) and its (step run, call_seq) key. Nothing new is needed beyond rebuilding the result from the receipt.

### Register entries

| Id | What this story does | Status after |
|---|---|---|
| DR-108 | Resume (and, with Q6, `stop`) ends the stuck `running` state | closed for 3.9; 3.11 keeps the server path |
| DR-124 | AC6 kills mid-attempt; a new process counts turns from the journal | closed |
| DR-125 | One reader per run | closed |
| DR-126 | Not here: one driver per run means no race; the race needs concurrent branches | retargeted to 3.14 only |
| DR-129 | Resume reads every taint from the journal row (test `taint_resume_inputs`). The proof type in `TrustedInput::from_step_output` is an AD-10 type change for the architect, so it is not built here | stays open, retargeted to 3.12 (sweep, with the architect); must close yes |
| DR-136 | Q4 | closed by the owner's answer |
| DR-147 | AC5 | closed |
| DR-159 | Re-assembly at `started_at`, verified against the journal | closed |
| DR-238 | AC4 | closed |

New rows at triage:
- the "old database, unjournaled multi-turn attempt" refusal (matrix 29; must close no);
- the server or desktop resuming on start once a server hosts runs (target 6.3, which already waits on 3.9);
- any review residuals.

### Size (owner: code and test lines separately; stop at about 4,000 lines of code)

- **Code: about 2,100 to 2,500 lines.**
  - am-store: migration and triggers about 130; commands and readers about 320.
  - am-engine: `resume.rs` about 600; the `run_step` split, reply journaling, reader and probe seam about 350.
  - am-app: `agentic resume` about 300; status, stop and run lines about 180; wiring about 40.
  - am-testkit: about 150. xtask: about 20.
  - Q6 option 2 saves about 120 lines; Q5 option 3 saves about 250.
- **Tests: about 2,600 to 3,000 lines.** This includes about 300 lines for the owner's five points (AC9–AC13).
  - `resume_kill_transitions.rs` about 550; `resume_attempt.rs` about 600; `taint_resume_inputs.rs` about 120.
  - `am-store/tests/resume.rs` about 300; `am-app/tests/resume_cli.rs` about 450; golden variant about 150.
  - Churn (`SettleCall`, `FinishToolCall` literals) about 200.
- Under the stop; no split proposed.

### Tests-first list

- `resume_kill_transitions.rs`:
  - `every_transition_killed_and_resumed_completes_once` (AC1);
  - `mid_stream_kill_reissues_only_the_open_call`;
  - `mid_table_write_kill_writes_the_row_once`;
  - `ledger_totals_equal_the_call_list_after_every_kill`;
  - `killed_twice_loses_two_calls_and_records_two_resumes`.
- `resume_attempt.rs`:
  - matrix rows 2, 5, 7, 8, 10–19, 21 and 29;
  - `guard_still_refuses_a_move_back_to_queued` (AC3);
  - `prompt_mismatch_fails_with_no_call`.
- `taint_resume_inputs.rs`: `a_resumed_attempt_fences_a_tainted_producer`.
- `am-store/tests/resume.rs`:
  - the reply and result are set once;
  - append-only;
  - the record's amounts equal the lost calls' ledger;
  - `cancel_interrupted_run` settles and cancels in one transaction;
  - version 15 migrates to 16.
- `resume_cli.rs`: AC2, AC4, AC5, AC7, AC8, and matrix rows 19, 20, 24 and 26.

## Verification

**Commands:**
- `cargo nextest run -p am-e2e --test resume_kill_transitions --test resume_attempt --test taint_resume_inputs --test golden_so_far` -- expected: all pass.
- `cargo nextest run -p am-store --test resume` -- expected: pass.
- `cargo nextest run -p am-app --test resume_cli --test run_queue_cli --test gate_cli --test status_spend` -- expected: pass.
- `cargo nextest run -p am-e2e --test spike` -- expected: c2 still passes, unchanged.
- `cargo xtask seam-guard && cargo xtask check-deps` -- expected: the probe is named only in tests, and no new crate edge.
- `just check` -- expected: green, with the register check and `golden_so_far` included.

**Manual checks:**
- `docs/deferred-register.md`: the rows above have their new status or target.

## Questions for the owner

Each question has numbered options and the planner's pick. The planner decided none of them.

**Q1 (money). How does a call that was open at the kill settle?**
1. **At its reservation, in USD and the company currency, marked `lost` (AD-8, R5, the ticket).**
2. At zero.
3. Marked lost and left unsettled until you review it.

Either option settles the open reservation exactly once and leaves none open. The re-send always gets its own new reservation (point P2).

Pick 1. The provider may have billed the call, so the reservation is the safe upper bound. AD-8 and the ticket already say so. Option 2 can under-count real spend, and option 3 leaves money open with no owner.

**Q2 (money). Does resume re-send a call that may already have reached the provider?**
1. **Yes, once per resume, as a new try of the same turn on the same model. The lost try's reservation stays settled, so the worst case is one call paid twice.**
2. Only for local (free) calls. A paid call's step fails with a Failure item "interrupted; Re-run step".
3. Never. The step fails with a Failure item.

Pick 1. It is AD-8's rule and the ticket's ("re-issued"). Cloud calls cannot run before 4.18, so today a re-send costs nothing. Epic 4's caps will gate each re-send's reservation.

**Q3 (money, ticket intent). What starts a resume?**
1. **A new `agentic resume --project <folder>` command on an interactive terminal. It resumes every interrupted run in the foreground, then the queued runs. `agentic run` and `agentic gate` only name an interrupted run, and `agentic status` shows it. A server or the desktop app resumes on start once it hosts runs (6.3).**
2. Every engine command (`agentic run`, `agentic gate`) first resumes every interrupted run, then does its own work.
3. Both.

Pick 1. Spending again is your decision, as starting a run is (`agentic run` already requires a terminal for that reason). With option 2, `agentic run W` would queue a second run of W behind the run it just resumed, and `agentic gate` would make you wait on other runs. It reads AD-8's "on start" as "on the next engine start you ask for".

**Q4 (caps). The caps on a resumed attempt.**
1. **Wall clock: the time left is the cap minus the time the attempt ran before the kill (from `started_at` to its last journal write), so down-time does not count. Iterations and tool calls are counted from the journal. A lost try uses no turn and does not count against the 3 tries per model per turn; the re-send is one extra try.**
2. The wall clock runs from `started_at`, down-time included, so an attempt resumed after a long stop fails at once with its cap.
3. The full cap again on resume.

Pick 1. It is fair and bounded: no attempt gets more than its cap of working time. Option 2 punishes a crash, and option 3 lets repeated crashes run without end.

**Q5 (data at rest, ticket intent). Journal each tool turn's reply and each untrusted tool result?**
1. **Yes (migration 0016, append-only). A resumed multi-turn attempt then re-sends only the in-flight call. Tainted text is marked at rest. `table_write`'s arguments hold row values, so those values are stored a second time, inside the journal.**
2. No. An attempt killed after its first turn restarts as a new attempt. Earlier turns are sent again and `table_write` is keyed by the new attempt, so rows are written twice. This fails the ticket's verify.
3. No. Such an attempt fails with a Failure item "interrupted after N turns; Re-run step", and only single-turn attempts resume.

Pick 1. It is the only option that meets "at most the in-flight call re-issued, no duplicate rows". Option 3 is about 250 lines smaller but leaves every tool-using step unresumable.

**Q6 (money, scope with 3.11). Can `agentic stop` cancel an interrupted run instead of resuming it?**
1. **Yes, in 3.9. With no server, `agentic stop` cancels an interrupted run: open calls settle lost at their reservation, open tool calls fail, and the steps and run are `cancelled`. Nothing is sent. 3.11 adds the server path, and its "nothing is running" line then applies only when nothing is queued or interrupted, as 3.8 already did for queued runs.**
2. No. Leave it to 3.11. Until then, the only way out of an interrupted run is to resume it, and so to spend.

Pick 1. It gives you a way to refuse the re-spend, for about 120 lines. It changes the reading of 3.11's no-server sentence, so it needs your word.

## Owner answers (2026-12-01)

Owner, verbatim: "Approve 3.9 with the recommended answers to Q1–Q6. Q5 condition: saved tool turns never include thinking text (DR-221); tool results keep their taint; saved entries are size-limited, with tests. Note that resume needed no requeue relaxation, so close the 3.9 forward note from the 3.6 store slice. Add a register item for epic 4: decide whether a scheduled run may resume itself. Build on Opus."

- Q1–Q6: the recommended answers above (Q1 option 1: the open call settles at its reservation, marked lost; Q2: re-sent once; Q3: only an interactive `agentic resume`; Q4: dead time excluded, a lost try uses no turn; Q5 option 1; Q6: `agentic stop` cancels without re-sending).
- Q5 conditions, each with an acceptance test: (a) a saved tool turn never holds thinking text (DR-221: reasoning stays apart, only `reasoning_chars`); (b) a saved tool result keeps its taint at rest and taints the resumed carry (AD-10); (c) each saved entry is size-limited (a cap named in the plan, with a test that an over-size entry is refused or truncated in words, never silently).
- Forward note closed: the 3.6 store slice's "Note for 3.9: a resume that requeues an attempt must relax that guard" (story-row-store-and-history-plan.md) needs nothing: resume keeps the attempt `running` and adds no status move, so the no-requeue guard is unchanged (tests in point 1).
- Register: DR-241 (owner question, epic 4): whether a scheduled run may resume itself.
- Build on Opus.

## Auto Run Result

- Change: `agentic resume` (interactive, a person only) resumes runs interrupted by a crash or kill -9. The attempt stays `running` (no new status move; the no-requeue guard is unchanged, so the 3.6 forward note needs nothing). Its conversation is rebuilt from the journal: tool turns, results with their taint and label, and row inputs from their after-images; never thinking text; each saved entry 1 MiB at most. The call open at the kill settles once at its reservation, marked lost, and is re-sent once per turn with a fresh reservation. Dead time doesn't count against the wall clock, and a lost try uses no turn. A committed `table_write` is never repeated; an uncommitted one is redone once. Open Inbox items come back once, and recorded decisions are applied once. `agentic stop` cancels an interrupted run without re-sending, and queued runs start after a resume (DR-238).
- Register: closes DR-108, DR-124, DR-125, DR-136, DR-147, DR-159, DR-238; DR-126 → 3.14, DR-129 → 3.12; new DR-241 (scheduled-run resume, owner, 4.1), DR-242 (live time before a kill, 4.2).
- Size: production code about 2,900 lines; tests about 5,000 lines.
- Reviews: two Opus reviews, no blocker; round 2 fixed 11 items tests first, one half-item rejected (DR-242).
- Verification: red runs logged before every src change; `just check` 2,198 passed, 8 skipped. Kill tests use real SIGKILLs of a child process.
- Residual risk: R4 and R10 tests use scaled-down real time with wide margins (the store stamps with the system clock).
