---
title: 'agentic stop cancels running runs'
type: feature
ticket: 11
created: '2026-12-02'
status: built
baseline_revision: 'd6fd0a4a7ce1f410fb6dfbd2ea87ea8f35fc0300'
route: full
route_source: auto
risk: high
review: thorough
review_source: 'owner, 2026-12-02: build on Opus, at most two review rounds (correctness; adversarial money and security)'
lenses_ran: []
review_loop_iteration: 0
followup_review_recommended: false
context:
  - '{project-root}/docs/owner-standing-rules.md'
  - '{project-root}/docs/deferred-register.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/architecture-agentic-manager/architecture-agentic-manager.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-workflow-engine-cli/epic-workflow-engine-cli.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-workflow-engine-cli/tickets/story-cli-owner-gate-plan.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-workflow-engine-cli/tickets/story-retries-rate-limits-and-the-fallback-chain-plan.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-workflow-engine-cli/tickets/story-crash-resume-after-kill-9-plan.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-workflow-engine-cli/tickets/story-context-overflow-pauses-with-a-question-plan.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-workflow-engine-cli/tickets/story-writer-commands-that-change-nothing-say-so-plan.md'
warnings:
  - oversized
  - 'Draft (2026-12-02): the owner answered Q1 and Q2 and changed D2. The architecture is silent on two points that change (AD-28: an item closed without a decision; AD-8: no exit to `cancelled` from `waiting_review` or `waiting_branches`). The plan stays draft until the owner and the architect settle "AD findings" below (R2, R5, R6). No test or code is written before then.'
  - 'Risk raised from the ticket''s medium to high: a new ledger outcome (release), a cross-process stop request, Inbox items closed by a stop.'
deferred: []
---

<intent-contract>

## Intent

**Story:** 3.11, epic 3 entry 11, "agentic stop cancels running runs" (`covers = ["R7"]`, `after = [10]`, ticket risk medium, hitl false). Ticket: "Cancellation flows through one token tree (global, run, step, call); `agentic stop` asks the running server to cancel every running step at its next safe point, aborting an in-flight stream whose call settles by the ledger rule; nothing is deleted; with no server it says nothing is running. Epic 4 adds the schedule pause and the persisted stop flag." Verify: "`agentic stop` during a FakeLlm stream ends it within 1 s; the step ends cancelled at the safe point with its call settled; the run's rows and journal remain; with no server running the command prints that nothing is running and exits 0." Binding: AD-8, AD-9, AD-10, AD-19, AD-20, AD-24, AD-25, AD-28.

**Owner's binding requirements (2026-12-02, verbatim):** "stop must settle or release every open reservation, never re-send a call, leave Inbox items and taint intact, and be resumable or cleanly final."

**Owner answers (2026-12-02, verbatim):** "Approve Q1 (a) and Q2 with conditions. Q1: a graceful stop signal only, never a force-kill; if the process is already dead, mark the run cancelled directly. Q2: release at zero only when the journal proves the call was never sent; if sending is uncertain, settle at the reservation, as in 3.9. Question: when I stop a run that is waiting at a gate, I want the run cancelled and its Inbox item marked "run cancelled" so it can't be approved later. Change the plan to that unless it breaks an AD; if it does, tell me which. Build on Opus, at most two review rounds."

Read together with the earlier requirement: "leave Inbox items intact" now means no item is deleted, edited or decided by a stop. The item a waiting run waits on keeps its kind, title, body, taint and any recorded decision, and gains one closing mark, "run cancelled", so nothing can approve, answer or apply it later. No other item of the run is touched (a Draft, a Failure, an earlier resolved item).

**Problem:** today a cancel ends the step and the run `failed` in two transactions, so a kill between them leaves a run with no running step that `agentic resume` would carry on. `agentic run` and `agentic resume` do not listen for a stop. `agentic stop` (3.8, 3.9) only cancels queued and interrupted runs under the project lock, and it fails while a process holds the project. A run waiting at a gate stays answerable forever, even after the owner has given up on it. No server drives a run yet: `agentic serve` only records Inbox decisions (3.4), and epic 4 story 1 adds server-side runs.

**Approach:**
- **One stop write.** `StopRun` is a writer command for `Actor::Human` only. It runs as one transaction and leaves no reservation open:
  - The call in flight settles from the usage the provider reported, else at its reservation.
  - It is **released at zero only when the journal shows it was never sent**: the call's `sent` mark is still `no` (Q2).
  - Every other open call of the run settles at its reservation.
  - Issued tool calls fail as untrusted.
  - The running or waiting step and the run become `cancelled`.
  - The item the waiting step waits on is closed "run cancelled".
  - No taint, input, prompt part, row, document or tool result changes, and nothing is deleted.
- **The send is journaled.** Each call commits `sent = yes` after its reservation and before `provider.stream` is called (AD-8: the transition commits before the side effect it authorises). A row still at `no` therefore proves nothing was sent. A row at `yes`, or an old row with no mark, is uncertain and settles at the reservation, as in 3.9.
- **The holder listens.** `agentic run` and `agentic resume` install a stop watcher for SIGINT, SIGTERM, SIGHUP and SIGQUIT, the set 3.4's gate already uses. A signal cancels the process's `CancelTree`, and the engine commits `StopRun` at its next safe point. A provider that ignores the cancel is cut off after 500 ms. `agentic gate` keeps its own terminal interrupt.
- **`agentic stop` asks gracefully (Q1).**
  - It sends SIGTERM once, and only to the live lock holder on this Mac, never to `agentic serve`, and only when something is running or waiting.
  - It never sends SIGKILL and never escalates when the holder does not answer.
  - When no live process holds the lock (none, or a dead holder's stale record), it cancels directly under the lock with `StopRun`: interrupted runs, runs waiting at a gate and queued runs (3.8).
  - With nothing to stop, it prints that nothing is running and exits 0.
- **Final, never half.** A stopped run is `cancelled`, a terminal state in AD-8, so neither `agentic resume` nor `continue_run` picks it up and no call is re-sent. Before `StopRun` commits, the run is either running or plain interrupted (3.9).

## Boundaries & Constraints

**Always:**
- **One transaction (AD-8):** the stop's settlements, releases, step, run and item close commit together. There is never a `cancelled` step under a `running` run, and never a `cancelled` run with an open item.
- **No open reservation (owner; AD-9):** after `StopRun`, the run has no call with `settled = 0` and no ledger row in state `reserved`.
- **Release only on proof (owner, Q2):** a call is released only when its `sent` is `no`. A call at `yes`, or one from before 0019 with no mark, settles from usage or at its reservation. The writer refuses a release otherwise, and a trigger backs it.
- **Graceful only (owner, Q1):** SIGTERM only, sent once, never SIGKILL, never escalated. A holder that does not stop within 10 s is named, and the command exits 1 with nothing more done.
- **Never re-send (owner; AD-8):** a call is sent at most once per try. Resume, `continue_run` and every apply path refuse a `cancelled` run, with nothing sent.
- **Inbox (owner):**
  - A stop closes only the item a waiting step waits on, with the mark `run_cancelled`. It sets no decision, note or resolver.
  - A closed item is refused by every resolve, answer and apply path: the store, `agentic gate` and `POST /api/v1/inbox/{id}/resolve`. The refusal is in words, and nothing changes.
  - A decision recorded before the stop stays recorded, is marked `run_cancelled` and is never applied.
- **Taint intact (AD-10):** the stop writes no `taint` column, `step_inputs`, `prompt_parts`, row, history, document or earlier tool result. An item keeps its taint.
- **Actor and audit (AD-24, AD-25):** `StopRun` is refused unless the actor is `Actor::Human`. It is audited as `run.cancelled` (`was`: running, interrupted or waiting; `by`), `step.finished`, `model_call.settled`, `model_call.lost` or `model_call.released`, and `inbox.closed` (item id, kind and `run_cancelled`). The audit holds ids, amounts and counts, never text.
- **1 s (ticket):** from `agentic stop` starting to the step's `finished_at` is under 1 s on FakeLlm, including a provider that ignores the cancel.
- **3.18:** `StopRun` on a run already `cancelled` answers `no change`. It refuses another finished run and an unknown run.
- **Tests first:** FakeLlm, FakeClock and `CrashChild`. The red run is logged before any `src/` change. Build on Opus with at most two review rounds and one squash commit. Stop and report past about 4,000 lines of code.

**Never:**
- No SIGKILL or any force-kill by `agentic stop`. No signal to `agentic serve`, to a process on another Mac, to a pid without the lock, or when nothing is running or waiting.
- No persisted stop flag, no schedule pause, no API stop route and no server-side run (epic 4 stories 1 and 4).
- No auto-resolve: a close carries no decision, and only `Actor::Human` closes, through `StopRun`.
- No Failure item for a stop. No delete. No taint lowered. No item other than the waited-on one is touched.
- No `waiting_review` or `waiting_branches` edge built here (neither state exists in code yet; AD findings below).
- No edit of the ticket, epic, architecture, UX spines or register in this story (REPLAN items).

</intent-contract>

## Owner answers (after approval)

- **Who may make a stop final (2026-12-02, verbatim):** "Only a signal sent by agentic stop ends a run for good and is recorded as my stop. Any other signal, including Ctrl-C, SIGHUP and plain SIGTERM, leaves the run interrupted and resumable, as in 3.9, and prints how to resume or stop it. The stop marker is owner-only, tied to the run and process, and single-use. Tests for each." Applied as recorded in the Review Triage Log (round 1, "Owner answer on who may make a stop final"). It narrows D8 and R12: only a SIGTERM carrying `agentic stop`'s request is final; D4's `interrupt` is no longer a stop.

## AD findings (owner's question: does "cancel a waiting run and close its item" break an AD?)

No AD forbids it. Two ADs are silent where it matters, and both need the architect before any code:

1. **AD-28 is silent on an item closed without a decision.** It reads: "Only `Actor::Human` resolves them, through the API or the CLI (`agentic gate`), using the same command. Resolutions are audited."
   - The close is made by a Human (`StopRun`), but it is not a resolution and does not go through the resolve command. AD-28 has no state for it.
   - The store matches: `inbox_items.status` is `CHECK (status IN ('open', 'resolved'))` (migration 0008).
   - AD-42 says a Review item is "resolved only by `Actor::Human(hat)`", which the close keeps, because it decides nothing.
   - Proposed amendment (R5): "A stop by `Actor::Human` (AD-20) closes the item its run waits on as `run cancelled`, with no decision; a closed item can never be resolved, answered or applied; the close is audited."
2. **AD-8 has no edge to `cancelled` from `waiting_review` or `waiting_branches`.**
   - The diagram has `running --> cancelled: Stop / cancel at safe point` and `waiting_human --> cancelled`, so 3.11's case, a step in `waiting_human` at a gate, an Approval or an overflow Question, is covered. Its edges are `waiting_review --> succeeded | looped_back | failed` and `waiting_branches --> queued | failed | waiting_human` only.
   - Neither state exists in code before 3.14 (fan-in) and 3.16 (review by a seat), so 3.11 builds nothing that crosses this.
   - For the owner's rule to hold there too, AD-8 needs `waiting_review --> cancelled` and `waiting_branches --> cancelled` (R6), and AD-20's "Cancelling a run cancels every branch" then covers the branches.

Checked with no conflict:
- **AD-9:** settlements and Q2's release (R2 adds one sentence for the release).
- **AD-10:** the item's and step's taint are kept, and nothing is converted.
- **AD-16:** a cancelled run is never re-planned.
- **AD-19:** a cancelled waiting run frees its workflow's active slot, and the queued run behind it is also cancelled by the same `agentic stop`.
- **AD-40:** "Cancelling a run cancels every branch" agrees.
- **AD-41:** a payload stays immutable. Pending deliveries do not exist until 3.15, and 3.15 must not re-deliver for a cancelled run (forward note).
- **AD-42:** "a review timeout … never approves" is in the same spirit. An AI review step is a running step, so it is stopped like any other.
- **AD-43:** lineage reads the closed item and cancelled run from the journal.
- **AD-44 and AD-20:** a stop does not cancel runs a run started; Stop everything does, which is epic 4's.

**Outside the ADs:** epic 4's Notes Assumption "Stop everything leaves runs waiting on a human as they are" and epic 4 story 4's description "leave runs waiting on a human as they are" contradict the owner's answer. 3.8's and 3.9's shipped words ("a run that waits on a person stays as it is") change here. Sofia must restate both (R7).

## Decisions this plan takes (engineering, stated; owner may overrule)

| # | Point | Decision | Why |
|---|---|---|---|
| D1 | Resumable or final | **Final**: step and run `cancelled`. Queued later steps stay `queued` under the finished run and never start (3.9 precedent). | AD-8 makes `cancelled` terminal. |
| D2 | **Runs waiting at a gate (owner, replaces the earlier D2)** | `StopRun` moves the waiting step `waiting_human → cancelled` (AD-8 edge) and the run to `cancelled`, and closes the item the step waits on (`inbox_items.closed = 'run_cancelled'`, `closed_at`, `closed_by` the Human), in one transaction. This covers a Review or Approval at a gate (3.3, 3.4) and a 3.10 overflow Question. A resolved but unapplied decision (3.4's Review, 3.10's answer with `context_overflows.applied_at` NULL) is closed the same way and never applied. Other items of the run (Draft, Failure, earlier resolved) are untouched. | The owner's answer. The waited-on item is exactly the one an approval could still move. |
| D3 | The stop's write | `WriteCommand::StopRun { run_id, call: Option<StopCall> }`, with `StopCall { call_id, usage: Option<Usage>, release: bool }`. One transaction, Human only, with the effects listed in Intent. It replaces the engine's `fail(...)` at each cancel point. `agentic stop` also uses it under the lock for interrupted and waiting runs. `CancelInterruptedRun` (3.9) stays and keeps its tests; `stop` no longer calls it. | One command for every stop; it cannot be left half done. |
| D4 | Who the stop is recorded as | `RunPlan.stopped_by: Actor`, set by am-app to `owner()`. `agentic stop`'s direct path passes `owner()`. Audit `by`: `agentic stop` for SIGTERM or the direct path, `interrupt` for SIGINT, SIGHUP, SIGQUIT and gate's terminal interrupt. | AD-24 needs a Human with no default; 3.10 added `RunPlan.windows` the same way. |
| D5 | Safe points | Each of these ends the step cancelled with the stated settlement:<br>• The top of `drive`.<br>• Before the window read and the limiter slot: nothing reserved.<br>• After the reservation commit, before the `sent` mark: release, proven.<br>• After the `sent` mark, before `stream`: settle at the reservation.<br>• During the stream: cancel the call's child token, wait at most `STOP_GRACE` = 500 ms for its outcome, else settle at the reservation and drop the future.<br>• During a retry backoff.<br>• Before each tool admission.<br>An engine write (`table_write`, `write_document`) is never raced. | AD-20's safe points. DR-145 is bounded for runs. |
| D6 | Settlement (Q2 as answered) | Usage reported with the cancelled outcome is priced (AD-9). Otherwise the call settles at the reservation. Release only when `sent = 'no'`. Nothing is estimated from streamed text. | Owner Q2; AD-9. |
| D7 | The `sent` mark | Migration 0019: `model_calls.sent TEXT CHECK (sent IN ('no','yes'))`. The reservation writes `no`, and a new `MarkSent { call_id }` (System engine) sets `yes` once (a trigger refuses any other change). Rows from before 0019 stay NULL, which counts as uncertain. A trigger refuses `status = 'released'` unless `sent = 'no'`. One extra commit per call: the 3.9 and 3.10 tests that hold at a numbered commit shift by one per call (manager-approved list in Implementation Notes). | "The journal proves" needs a journaled fact; AD-8 commits before the effect. |
| D8 | Signals that stop a holder | SIGINT, SIGTERM, SIGHUP and SIGQUIT (3.4's R10 set), installed by `am_app::cli::run` and `resume` at their start. | One meaning across the engine commands. |
| D9 | When `agentic stop` signals | All of these must hold:<br>• `lock_is_held`.<br>• The holder record names this Mac.<br>• The pid is alive.<br>• The record reads the same twice (pid and `started_at`).<br>• No `serving/<pid>` record exists.<br>• The store holds a run that is running, waiting at a gate or queued.<br>The holder may be `agentic run`, `resume`, `gate`, or any other command holding the lock. Every one of them ends gracefully on SIGTERM: run and resume through D8, gate and the key prompts through `terminal.rs`. The signal is `/bin/kill -TERM <pid>` under `cfg(unix)`, sent once; on other platforms the command says "not supported on this platform yet" (AD-47). | Q1 (a) with the owner's conditions; a waiting run can only be closed under the lock. |
| D10 | Waiting, no escalation | After the signal, `agentic stop` polls the read-only store every 25 ms until the holder's running runs are finished, then waits for the lock to be released, 10 s in all. Then it opens the project and runs D11. If the lock is still held, it names the holder ("it was asked to stop; it has not ended; nothing more was done") and exits 1. No second signal, no SIGKILL. | Owner Q1: "never a force-kill". |
| D11 | Direct path (no live holder, or after the holder ended) | Under the lock, as `owner()`: `StopRun` for each interrupted run (dead holder, Q1) and each waiting run; `CancelQueuedRun` for each queued run (3.8). Each prints `run <id> cancelled`, plus `item <id> closed: run cancelled` for a closed item. If nothing was stopped, it prints "agentic: nothing is running in <project>: no run is running, waiting, queued or interrupted" and exits 0. | Owner Q1: "if the process is already dead, mark the run cancelled directly". |
| D12 | `agentic serve` holding the project | Never signalled. Words: "agentic: `agentic serve` (process N) holds <project>; it runs no workflow in this version, so nothing is running there, but run X waits on item Y and cannot be cancelled while the server holds the project: stop the server, then `agentic stop`". Exit 1 if anything waits, queued or interrupted, else 0 with the nothing-running line. | No server-side run until epic 4 story 1; AD-20's API stop is epic 4 story 4's. |
| D13 | Gate and API on a closed item | `agentic gate` does not list a closed item as open. `agentic gate <id>` prints "item <id> was closed: its run was cancelled by `agentic stop`; it cannot be decided" and exits 1. `POST /api/v1/inbox/{id}/resolve` returns 409 `run-cancelled` and writes nothing. `GET` shows `closed: "runCancelled"`. `inbox.updated` carries the id and status only (3.4's condition). | The owner: "so it can't be approved later". |
| D14 | Exit codes | `agentic stop`: 0 when everything targeted ended or nothing was running; 1 when the holder did not end, the holder is on another Mac or is serve with something to stop, or the store refuses; 2 for usage. A stopped `agentic run` or `resume` prints `run <id> cancelled` and "stopped at a safe point (<by>); its rows, journal and Inbox items are kept; nothing is resumed", and exits 1. | Ticket wording; 3.4's gate exits 1 on an interrupt. |
| D15 | Fan-out, hand-offs, review by a seat | Out of scope. Forward notes: 3.14, 3.15 and 3.16 route their stops through `StopRun` once R6 lands. | Not built yet. |
| D16 | Golden | `golden_so_far` is unchanged (no stop in F1's copy). | 3.24's rule. |

## I/O & Edge-Case Matrix

| # | Scenario | Input / State | Expected | Error handling |
|---|---|---|---|---|
| 1 | Ticket verify | `agentic run` child streaming; `agentic stop` | SIGTERM once; step and run `cancelled`; call settled at its reservation (`sent = yes`); `finished_at − t0 < 1 s`; rows and journal kept; `run <id> cancelled`; exit 0 | — |
| 2 | Usage on cancel | Provider returns usage | Priced at that usage | — |
| 3 | Provider ignores cancel | Stream never ends | Cut after 500 ms; settled at the reservation; under 1 s | — |
| 4 | Reserved, `sent = no` | Stop after the reservation commit | Released at 0 in both currencies, `model_call.released`; provider never called | — |
| 5 | `sent = yes`, not streamed | Stop between the mark and `stream` | Settled at the reservation (uncertain); never released | — |
| 6 | Old call, `sent` NULL | Row from before 0019, open | Settled at the reservation (`lost`); release refused | — |
| 7 | Before any reservation | Window read or limiter wait | No call row; `cancelled` | — |
| 8 | Retry backoff | Waiting to retry | No further try; `cancelled` | — |
| 9 | Fallback next | About to switch | No `model.fallback_used`; fallback never called | — |
| 10 | Between steps | Step 2 queued | Run `cancelled`; step 2 stays `queued` | — |
| 11 | Tool in flight | `table_write` running | Commits once; no next model call | — |
| 12 | Issued tool call | `issued` | `failed`, `untrusted` | — |
| 13 | Waiting at a gate (Review/Approval) | Item open, no holder | `StopRun` direct: step `waiting_human → cancelled`, run `cancelled`, item closed `run_cancelled`, audit Human; `agentic gate` approve refused in words; API 409; nothing changes | Refused |
| 14 | Waiting on an overflow Question | Item open | As 13; answer refused; `context_overflows` never applied | Refused |
| 15 | Decision recorded, not applied | Review resolved, or Question answered, unapplied | Run `cancelled`; item keeps its decision, marked `run_cancelled`; apply refused; nothing sent | Refused |
| 16 | Gate holding the lock at a prompt | `agentic gate` child waiting for input | SIGTERM; gate ends writing nothing; then direct path closes the item | — |
| 17 | Stop then resume or gate | After 1 or 13 | Nothing resumed or decided; FakeLlm calls and call rows unchanged | — |
| 18 | Kill during a stop | Holder SIGKILLed (by the test) at each commit from the cancel on | Either running/interrupted with the call open, or `cancelled` with no open reservation and item closed; then `agentic stop` direct cancels without a send; a call at `sent = yes` settles at the reservation | — |
| 19 | Dead holder, stale lock record | Holder killed; record left | No signal (lock not held); direct `StopRun`; run `cancelled` | — |
| 20 | Holder ignores SIGTERM | Child that does not end | One SIGTERM; after 10 s the holder is named; exit 1; the child is still alive; no SIGKILL | Worded |
| 21 | Nothing at all | — | "nothing is running …", exit 0 | — |
| 22 | Holder stopped, queued behind | R1 running, R2 queued | R1 cancelled by the holder; R2 cancelled by the direct path | — |
| 23 | `agentic serve` holds | Serve child, a run waiting | No signal; serve still answers `/api/v1/health`; D12 words; exit 1 | Worded |
| 24 | Other Mac / changed record | Forged lock record | No signal; worded; exit 1 | Worded |
| 25 | Ctrl-C in `agentic run` | SIGINT | As 1 with `by: interrupt`; exit 1 | — |
| 26 | Gate continuing a run | Interrupt mid-stream | Run `cancelled`; gate exit 1 | — |
| 27 | Non-Human `StopRun` | System, Seat, Assistant, Import | Refused; nothing changed | Refused |
| 28 | Finished run | `cancelled` / `failed` | `no change` / refused | Worded |
| 29 | Taint and journal | Tainted attempt or tainted Review item, then stop | Taint columns, `step_inputs`, `prompt_parts`, rows, history, tool results, documents, item kind, title, body and taint byte-identical; audit chain verifies | — |
| 30 | Usage | `agentic stop extra` | Usage line, exit 2 | Usage |

## Code Map

Rechecked against d6fd0a4 (3.10 on main; migration 0018 is the latest; this story adds 0019).

- **`crates/am-store/migrations/0019_stop.sql`** (new): `model_calls.sent` and its triggers (D7); `inbox_items.closed` (`CHECK (closed IN ('run_cancelled'))`), `closed_at` and `closed_by`. Triggers on `inbox_items`:
  - a close is set once, and only on an open item or a resolved one whose run is not finished;
  - a closed item never changes `status`, `decision`, `note` or `resolved_*`;
  - a `context_overflows` row whose item is closed never gets `applied_at`.
  - Additive, with AD-7's pre-migration copy.
- **`crates/am-store/src/stop.rs`** (new): `stop_run`, modelled on `resume.rs::cancel_interrupted` (L272-334) and `interrupted_in` (L244).
- **`crates/am-store/src/ledger.rs`**: add `release` beside `settle` (L185) and `mark_lost` (L271), and have `reserve` write `sent = 'no'`. 0013's triggers already allow a settlement at 0, so they stay unchanged.
- **`crates/am-store/src/lib.rs`**:
  - `WriteCommand` (L600-660): add `StopRun` and `MarkSent`.
  - The exec match (L2006-2052): their arms.
  - The no-change list (L754).
  - Inbox resolve, `answer_question`, `ApplyAnswer` and `apply_resolution`'s store side: refuse a closed item.
  - `InboxItemRow.closed` and the readers.
- **`crates/am-engine/src/run.rs`**:
  - `RunPlan` (L325): add `stopped_by`.
  - New `stop()` helper. Keep `fail` (L3465) for real failures.
  - Cancel arms in `try_chain` (L2774, L2874, L2929-2946, L3029); add `MarkSent` before `call_within`; `call_within` (L2275) gains `STOP_GRACE`.
  - Checks at the top of `drive` (L1432) and before tool admission; the `drive` arm for `Cancelled` (L1459).
  - Update the module doc.
- **`crates/am-engine/src/gate.rs`, `resume.rs`**: refuse a closed item and a cancelled run; `continue_run` checks the token before the apply.
- **`crates/am-app/src/stop_watch.rs`** (new): the watcher (D8) and `ask_holder` (D9, SIGTERM only).
- **`crates/am-app/src/run.rs`**:
  - `stop` (L1768-1860): rewritten per D9-D12.
  - `start` (L1159), `start_queued_after` (L990): the tree's token.
  - `report` (L1239): words.
  - `plan_of`: `stopped_by`.
  - `read_runs` (L1577) is the lock-free read pattern.
- **`crates/am-app/src/{resume.rs, gate.rs}`**: the watcher, the closed-item words (D13), the `cancelled` outcome.
- **`crates/am-app/src/runtime.rs`**: `pid_alive` (L545) becomes `pub(crate)`; `find_runtime`.
- **`am_store::{lock_holder, lock_is_held}`** (`project.rs` L249-265).
- **`crates/am-server/src/inbox.rs`, `crates/am-api`**: `closed` in the DTO; 409 `run-cancelled`. Then regenerate the TS types (`xtask gen-types`).
- **`crates/am-testkit`** (test tooling):
  - `ScriptedTurn::usage_on_cancel`;
  - `ScriptedTurn::ignoring_cancel`;
  - `CrashChild::pid` and `wait_exit`;
  - a child mode that holds the lock and ignores SIGTERM.
- **Do not change:** the 0013, 0015 and 0018 triggers, `CancelQueuedRun`, `CancelInterruptedRun` and their tests, and the resolve route's class.
- **Names the red-run tests compile against** (manager, 2026-12-02; the build may add, not rename):
  - am-store: `WriteCommand::StopRun { run_id: String, call: Option<StopCall> }`; `pub struct StopCall { pub call_id: String, pub usage: Option<am_domain::Usage>, pub release: bool }` (re-exported from `am_store`); `WriteCommand::MarkSent { call_id: String }`; `CallRow.sent: Option<String>` (`"no"`, `"yes"` or `None` for a pre-0019 row) and `CallRow.status` `"released"`; `InboxItemRow.closed: Option<String>` (`"run_cancelled"`), `closed_at: Option<String>`, `closed_by: Option<String>`; `am_store::SCHEMA_VERSION` is 19. Audit actions: `run.cancelled` (args `was`: `running` | `interrupted` | `waiting`, `by`), `step.finished`, `model_call.settled`, `model_call.lost`, `model_call.released`, `inbox.closed` (args `item`, `kind`, `closed: "run_cancelled"`).
  - am-engine: `RunPlan.stopped_by: Actor`; `RunOutcome.status == "cancelled"` for a stopped run; `am_engine::run::STOP_GRACE: Duration` (500 ms).
  - am-api: `InboxItemDto.closed: Option<String>` (JSON `closed`, value `"runCancelled"`); the resolve route answers 409 with error code `run-cancelled`.
  - am-app: `am_app::cli::{run, resume, stop, gate, StopContext}` unchanged in shape; `agentic stop`'s words and exit codes per D10-D14; the stop watcher is installed inside `am_app::cli::run` and `resume`.
  - am-testkit: `ScriptedTurn::usage_on_cancel(self, Usage) -> Self`, `ScriptedTurn::ignoring_cancel(self) -> Self`, `CrashChild::pid(&self) -> u32`, `CrashChild::wait_exit(&mut self, within: Duration) -> Option<std::process::ExitStatus>`, `CrashChild::is_alive(&mut self) -> bool`; they are under `crates/am-testkit/src/`, so they land with the build (phase 2): the red run shows them as missing APIs.

## Tasks & Acceptance

**Execution:**
- [x] Owner answered Q1 and Q2 and changed D2 (2026-12-02).
- [ ] REPLAN before tests: the architect for R2, R3, R5 and R6, and Sofia for R1, R7 and R8, in a documents-only PR. If the owner declines R5, the plan returns to the owner.
- [ ] **Tests first (no `src/` change, am-testkit included; red run logged under `Red run`).**
- [ ] `0019_stop.sql`, `stop.rs`, `ledger.rs`, `lib.rs`: D2, D3, D6, D7.
- [ ] am-engine `run.rs`, `gate.rs`, `resume.rs`: D4, D5.
- [ ] am-app `stop_watch.rs`, `run.rs`, `resume.rs`, `gate.rs`, `cli.rs`, `lib.rs`, `main.rs`: D8-D14.
- [ ] am-server and am-api: D13; `xtask gen-types`.
- [ ] Existing tests:
  - one `stopped_by: owner()` line per `RunPlan` literal (about 25 files);
  - commit-numbered holds shifted by `MarkSent`;
  - 3.8 and 3.9 words for waiting runs.
  - Each edit is listed in Implementation Notes for the manager.
- [ ] Two review rounds on Opus (correctness; adversarial money and security), triage logged; one squash commit.

**Acceptance tests (each written first and seen failing):**

*`crates/am-store/tests/stop_run.rs`*
- S1 `stop_run_settles_the_open_call_and_cancels_the_step_and_the_run_in_one_transaction`
- S2 `stop_run_without_usage_settles_at_the_reservation`
- S3 `stop_run_releases_a_call_the_journal_shows_was_never_sent` (Q2)
- S4 `stop_run_settles_a_call_marked_sent_at_the_reservation_and_never_releases_it` (Q2, uncertain)
- S5 `a_call_from_before_0019_is_uncertain_and_never_released` (Q2, NULL mark)
- S6 `release_is_refused_by_the_writer_and_the_trigger_unless_sent_is_no`
- S7 `the_sent_mark_goes_from_no_to_yes_once_and_never_back`
- S8 `stop_run_leaves_no_open_reservation_in_the_run`
- S9 `stop_run_fails_issued_tool_calls_as_untrusted_and_keeps_finished_results`
- S10 `stop_run_is_refused_for_every_actor_but_a_person`
- S11 `stop_run_on_a_cancelled_run_is_no_change_and_on_another_finished_run_is_refused`
- S12 `a_stopped_run_is_final` (excluded from `interrupted_runs`; its queued step never starts)
- S13 `stop_run_audit_holds_ids_and_amounts_only_and_names_the_person`
- S14 `stop_run_cancels_a_waiting_run_and_closes_its_item_run_cancelled` (D2: step `waiting_human → cancelled`, item closed with `closed_by` Human, audit `inbox.closed`, no reservation open)
- S15 `a_closed_item_can_never_be_resolved_answered_or_applied` (resolve, `answer_question`, `ApplyAnswer`, `apply_resolution`, raw UPDATE via trigger)
- S16 `a_recorded_but_unapplied_decision_is_closed_and_never_applied` (Review and Question)
- S17 `stop_run_touches_no_other_item_of_the_run` (Draft, Failure, earlier resolved)
- S18 `migration_0019_keeps_every_row_and_the_pre_migration_copy`

*`crates/am-engine/tests/stop.rs`*
- E1 `a_stop_mid_stream_cancels_the_step_and_the_run_with_the_call_settled`
- E2 `a_stop_mid_stream_settles_at_the_usage_the_provider_reports`
- E3 `a_provider_that_ignores_the_stop_is_cut_off_within_one_second`
- E4 `a_stop_after_the_reservation_and_before_the_sent_mark_releases_it_and_sends_nothing` (commit probe)
- E5 `a_stop_after_the_sent_mark_settles_at_the_reservation` (commit probe; Q2 uncertain)
- E6 `each_call_is_marked_sent_before_its_stream_starts` (journal order versus `FakeLlm` request time)
- E7 `a_stop_during_a_window_read_or_a_limiter_wait_reserves_nothing`
- E8 `a_stop_during_a_retry_backoff_cancels_without_another_try`
- E9 `a_stop_before_a_fallback_never_switches`
- E10 `a_stop_between_steps_starts_no_next_step`
- E11 `a_stop_during_a_table_write_commits_it_once_and_calls_no_model_after`
- E12 `a_stop_is_recorded_as_the_plans_person`
- E13 `a_stopped_run_is_never_resumed_or_continued`

*`crates/am-e2e/tests/engine/stop_kill_transitions.rs`*
- K1 `a_kill_at_every_commit_of_a_stop_leaves_the_run_resumable_or_final`
- K2 `a_kill_after_the_sent_mark_then_stop_settles_at_the_reservation_not_released` (Q2 uncertain at the outer surface)

*`crates/am-e2e/tests/trust/taint_stop_unchanged.rs`*
- T1 `a_stop_leaves_taint_journal_rows_and_items_as_they_were`
- T2 `a_stop_at_a_gate_keeps_the_items_taint_kind_and_text` (tainted Review item closed; only `closed*` changed)

*`crates/am-e2e/tests/trust/rule_15_inbox_run_cancelled.rs`*
- R1 `a_closed_item_is_refused_over_the_api_with_run_cancelled` (409 `run-cancelled`; nothing written; `GET` shows `closed`; the event has id and status only)

*`crates/am-app/tests/stop_cli.rs`*
- C1 `agentic_stop_during_a_fakellm_stream_ends_it_within_one_second` (ticket verify)
- C2 `with_nothing_holding_the_project_stop_prints_nothing_is_running_and_exits_0`
- C3 `stop_then_resume_sends_no_call`
- C4 `stop_cancels_a_run_waiting_on_an_approval_and_gate_refuses_it_in_words` (row 13)
- C5 `stop_cancels_a_run_waiting_on_an_overflow_question_and_gate_refuses_the_answer` (row 14; recorded LM Studio fixture)
- C6 `stop_closes_an_answered_but_unapplied_question_and_nothing_is_sent` (row 15)
- C7 `stop_asks_a_gate_waiting_at_a_prompt_to_end_then_closes_its_item` (row 16)
- C8 `ctrl_c_in_agentic_run_stops_the_run_at_a_safe_point` (row 25)
- C9 `a_stopped_holder_frees_the_project_and_stop_cancels_the_queued_runs` (row 22)
- C10 `stop_sends_one_sigterm_and_never_escalates` (row 20: the child is alive after exit 1; no SIGKILL)
- C11 `a_dead_holders_run_is_cancelled_directly_under_the_lock` (row 19: no signal sent; nothing sent to the model)
- C12 `stop_never_signals_agentic_serve_and_says_what_waits` (row 23)
- C13 `stop_never_signals_a_holder_on_another_mac_or_a_changed_record` (row 24)
- C14 `stop_never_signals_a_holder_when_nothing_is_running_or_waiting`
- C15 `a_holder_killed_during_its_stop_leaves_a_run_stop_cancels_without_resending` (row 18 at the CLI)

*`crates/am-app/tests/gate_cli.rs`*
- G1 `an_interrupt_while_gate_continues_a_run_cancels_it` (row 26)
- G2 `gate_does_not_list_a_closed_item_and_refuses_it_by_id`

**Acceptance Criteria:**
- Given `agentic run` streaming on FakeLlm, when the owner runs `agentic stop`, then within 1 s the step and run are `cancelled`, the call is settled, rows and journal remain, and stop prints `run <id> cancelled` and exits 0.
- Given no process holding the project and nothing to stop, when the owner runs `agentic stop`, then it prints that nothing is running and exits 0.
- Given any stop, then no reservation stays open. A call is released at zero only when its journaled `sent` mark is `no`, and a call marked sent or with no mark settles at its reservation.
- Given a holder that does not end, then `agentic stop` sends one SIGTERM, never kills it, names it and exits 1. Given a dead holder, then the run is cancelled directly under the lock.
- Given a run waiting at a gate or on a Question, when it is stopped, then the run is `cancelled` and its item is closed "run cancelled", and approving, answering or applying it later through `agentic gate`, the API or the store is refused in words with nothing changed.
- Given a stopped run, then `agentic resume` and `agentic gate` send no call.
- Given a tainted attempt or item, when it is stopped, then no taint, input, prompt part, row, document, tool result or item text changes.
- Given a kill at any point of a stop, then the run is resumable or cleanly final, never half.
- Given a non-Human actor, then `StopRun` writes nothing.
- Given the tree, then `just check` is green.

## Design Notes

**Why a signal, and only SIGTERM.** The process that drives a run holds the project's store lock (AD-32), so only it can journal the stop at a safe point.
- The OS lets only the same user signal it.
- The target is chosen by the lock, never by a name: the lock is held, the record names this Mac and reads the same twice, the pid is alive, and the process is not a recorded `agentic serve`. A reused pid cannot hold the lock.
- SIGTERM is handled gracefully by every command that takes the lock (D8, `terminal.rs`).
- A holder that ignores it is left running and reported (owner Q1). Nothing escalates.

**Why `sent` is journaled.** The owner's condition is a proof from the journal, so the engine commits `sent = yes` before calling the provider (AD-8).
- `no` means the provider was never called, so the call can be released.
- `yes` means the provider may have been called, even with no byte yet. That is uncertain, so the call settles at its reservation, as in 3.9.
- An old row with no mark is treated as `yes`.

**Why closing is not resolving.** A close records no decision, so no approval, return, reject or answer can come from a stop. The item keeps everything it had, and only the close fields change, once. AD-28's Human-only rule holds (the close is a Human's `StopRun`), but AD-28 has no words for it yet (R5).

## Verification

**Commands:**
- `cargo nextest run -p am-store --test stop_run`. Expected: FAILS before the code (red run logged), passes after.
- `cargo nextest run -p am-engine --test stop --test retries --test loop_caps`. Expected: FAIL before, pass after; 3.8's stop tests stay green.
- `cargo nextest run -p am-e2e --test stop_kill_transitions --test taint_stop_unchanged --test rule_15_inbox_run_cancelled --test resume_kill_transitions --test context_overflow`. Expected: the new tests FAIL before and pass after; 3.9 and 3.10 stay green (commit-numbered holds updated).
- `cargo nextest run -p am-app --test stop_cli --test gate_cli --test resume_cli --test run_queue_cli`. Expected: the new tests FAIL before, pass after.
- `cargo xtask check-deps`, `cargo xtask seam-guard`, `cargo xtask gen-types` (no diff after the commit). Expected: green.
- `just check`. Expected: green; `golden_so_far` unchanged.

## Estimate

**Code: about 1,400 lines.**
- am-store: ~430, including 0019's ~70 SQL lines, `StopRun` with the item close, `release`, `MarkSent` and the closed-item refusals.
- am-engine: ~380, covering `stopped_by`, `stop()`, the safe points, `MarkSent`, `STOP_GRACE` and the apply refusals.
- am-app: ~480: watcher and `ask_holder` ~120, `stop` rewrite ~250, words, gate and exit codes ~90, wiring ~20.
- am-server and am-api: ~70.
- docs: ~40.

**Tests: about 4,300 lines.**
- store ~950, engine ~850, e2e ~700, app CLI ~1,450, gate ~150, am-testkit tooling ~200.
- Plus about 30 one-line `RunPlan` edits and the shifted commit-numbered holds in existing 3.9 and 3.10 tests.

Under the ~4,000-line code stop; no split.

## REPLAN items (before tests; not edited here)

- **R1, ticket 11 (Sofia), Q1:** "asks the running server" becomes "asks the process holding the project, with SIGTERM only (never a force-kill), or cancels directly when none is alive". The ticket also gains "a run waiting at a gate is cancelled and its item closed 'run cancelled'".
- **R2, AD-9 (architect), Q2:** "A reservation whose call the journal shows was never sent (`sent = no`, committed before the call) is released at zero; a call marked sent, or with no mark, settles at the reservation."
- **R3, AD-20 (architect), Q1:** "Until the server drives runs (epic 4 story 1), `agentic stop` sends SIGTERM once to the live process holding the project, never a force-kill; with none alive it stops runs directly through the store as the owner."
- **R4, register:** DR-077's MCP half is retargeted to the epic-tools-mcp-search-doctor story that adds MCP calls. DR-145 is narrowed (a run waits at most `STOP_GRACE` after a stop). Forward notes for 3.14, 3.15 and 3.16 (stops through `StopRun`; no re-delivery for a cancelled run).
- **R5, AD-28 (architect):** add the "run cancelled" close (AD findings 1).
- **R6, AD-8 (architect):** add `waiting_review --> cancelled` and `waiting_branches --> cancelled` (AD findings 2), needed before 3.14 and 3.16, not by 3.11's code.
- **R7, epic 4 (Sofia):** restate the Notes Assumption "Stop everything leaves runs waiting on a human as they are" and story 4's "leave runs waiting on a human as they are" to the owner's rule.
- **R8, EXPERIENCE.md (Sally):** "Stop everything" names the waiting runs it cancels; the Inbox shows a closed item as "Run cancelled".

## Questions for the owner

| # | Decision | Options | Recommendation |
|---|---|---|---|
| Q1 | **Answered (a), with conditions** (graceful signal only; dead process: cancel directly). | n/a | Applied in D9-D11. |
| Q2 | **Answered, with conditions** (release only on journal proof; uncertain settles at reservation). | n/a | Applied in D5-D7. |
| Q3 | **New, from the gate answer.** Should R5 (AD-28) and R6 (AD-8) land before 3.11's tests? | (a) Yes, both in one documents-only PR before tests. (b) R5 only now (3.11's code needs it); R6 with 3.14/3.16. | **(b).** Only R5 governs what 3.11 builds. R6 governs states that do not exist yet, but it must land before 3.14. |

## Implementation Notes

### Red run (tester, 2026-12-02)

On `story/3-11` at main `e391de8`, before any `src/` change: no file under any `src/` folder (am-testkit's included) was created or changed. Shared `CARGO_TARGET_DIR`; `cargo fmt --all -- --check`, `cargo xtask denylist` and `cargo xtask check-deps` clean; `am-e2e::trust_targets` green (6/6, the two new trust files listed). 53 new tests, named as the plan names them; test code about 5,100 lines (new files 4,859; edits 260).

- `crates/am-store/tests/stop_run.rs` (1,555 lines): S1–S18.
- `crates/am-engine/tests/stop.rs` (827): E1–E13 (E1 and E3 on real time on a multi-thread runtime, since a 1 s bound means nothing on a paused clock; the rest on tokio's paused clock).
- `crates/am-e2e/tests/engine/stop_kill_transitions.rs` (462): K1, K2 (child re-executed from the test binary with `CrashChild` and `HoldAfterCommit`; K2 kills in process with `support/resume.rs`'s `kill_when`).
- `crates/am-e2e/tests/trust/taint_stop_unchanged.rs` (283): T1, T2.
- `crates/am-e2e/tests/trust/rule_15_inbox_run_cancelled.rs` (187): R1.
- `crates/am-app/tests/stop_cli.rs` (1,545): C1–C15, plus a `child_entry` that holds the project (`run:<wf>:<n>`, `resume:<n>`, `gate`, `hold`, `hold-serve`; the `hold` modes ignore SIGTERM through a tokio signal listener and count each one into `<marker>.sigterm`). Row 30 (`agentic stop extra`, exit 2) is checked inside C2.
- `crates/am-app/tests/gate_cli.rs` (+165): G1, G2.
- `crates/am-e2e/Cargo.toml`: `[[test]]` targets for the three new am-e2e files.

**Existing tests changed (for the manager):**
- `stopped_by` on every full `RunPlan` literal (5; the others use struct update): `crates/am-engine/tests/common/mod.rs` (`plan_of`), `run.rs` (`plan`), `loop_caps.rs` (`plan`), `toolgate.rs` (~L294, an explicit `Actor::Human { person: "owner", hat: "Owner" }`: the file has no `owner()`), `crates/am-e2e/tests/engine/support/mod.rs` (`plan`). Until `RunPlan.stopped_by` exists, every am-engine and am-e2e target that includes those files fails to compile.
- 3.8's words for waiting runs, `crates/am-app/tests/run_queue_cli.rs`: `stop_cancels_a_queued_run` (R1 waiting is now cancelled with its Review closed `run_cancelled`; R2 cancelled; gate sends nothing after), `stop_with_nothing_queued_says_so` (the waiting run is cancelled and its item closed; a second stop prints plan decision D11's nothing-running words), `an_interrupt_cancels_a_queued_run_the_gate_started` (R2 must now end `cancelled`, no longer "failed or cancelled").
- Commit-numbered holds: none to shift. Every existing hold is either counted from a clean run (`resume_kill_transitions.rs`: `1..=commits_of_a_clean_run()`) or a journal predicate (`support/resume.rs` `kill_when`, `resume_review_round2.rs`, `resume_write_document.rs`), so `MarkSent`'s extra commit moves no fixed number.
- `crates/am-app/tests/resume_cli.rs` (3.9's stop of an interrupted run, ~L897) unchanged: its expectations still hold.

Commands and output:

```text
$ cargo nextest run -p am-store --test stop_run
error[E0432]: unresolved import `am_store::StopCall`
error[E0599]: no variant named `StopRun` found for enum `WriteCommand`        (x5)
error[E0599]: no variant named `MarkSent` found for enum `WriteCommand`       (x5)
error[E0609]: no field `sent` on type `CallRow`                               (x10)
error[E0609]: no field `closed` on type `InboxItemRow`                        (x9)
error[E0609]: no field `closed_at` / `closed_by` on type `InboxItemRow`       (x2 each)
error: could not compile `am-store` (test "stop_run") due to 34 previous errors   -- exit 101

$ cargo nextest run -p am-engine --test stop --test run --test loop_caps --test toolgate --test retries
error[E0560]: struct `RunPlan` has no field named `stopped_by`                (x5)
error[E0609]: no field `sent` on type `CallRow` / `&CallRow`                  (x6)
error[E0599]: no method named `usage_on_cancel` found for struct `ScriptedTurn`
error[E0599]: no method named `ignoring_cancel` found for struct `ScriptedTurn`
error[E0432]: unresolved import `am_engine::run::STOP_GRACE`
error: could not compile `am-engine` (test "stop") due to 11 previous errors
error: could not compile `am-engine` (test "run" | "loop_caps" | "toolgate" | "retries") due to 1 previous error   -- exit 101

$ cargo nextest run -p am-e2e --test stop_kill_transitions --test taint_stop_unchanged --test rule_15_inbox_run_cancelled
error[E0599]: no variant named `StopRun` found for enum `WriteCommand`        (x3)
error[E0609]: no field `sent` on type `CallRow` / `&CallRow`                  (x4)
error[E0609]: no field `closed` / `closed_at` / `closed_by` on type `InboxItemRow`
error[E0560]: struct `InboxItemRow` has no field named `closed` / `closed_at` / `closed_by`
error[E0609]: no field `closed` on type `InboxItemDto`
error[E0560]: struct `RunPlan` has no field named `stopped_by`                (x2)
error: could not compile `am-e2e` (test "stop_kill_transitions") due to 6 previous errors
error: could not compile `am-e2e` (test "taint_stop_unchanged") due to 9 previous errors
error: could not compile `am-e2e` (test "rule_15_inbox_run_cancelled") due to 4 previous errors   -- exit 101

$ cargo nextest run -p am-app --test stop_cli --test gate_cli --test run_queue_cli
error[E0599]: no method named `is_alive` found for struct `CrashChild`        (x5)
error[E0599]: no method named `pid` found for struct `CrashChild`
error[E0599]: no method named `wait_exit` found for struct `CrashChild`
error[E0609]: no field `closed` / `closed_at` / `closed_by` on type `InboxItemRow`
error[E0609]: no field `sent` on type `CallRow` / `&CallRow`                  (x3)
error: could not compile `am-app` (test "stop_cli") due to 17 previous errors
error: could not compile `am-app` (test "gate_cli") due to 2 previous errors
error: could not compile `am-app` (test "run_queue_cli") due to 1 previous error   -- exit 101
```

Every error names an item of the Code Map's "Names the red-run tests compile against" list; none is a misuse of an existing API.

**What the tests pin beyond the Code Map (the build matches these or the manager changes the tests):**
- Store: a released call has `status "released"` and `settled = true`, and its ledger row is no longer `reserved`, settled at `Some(0)` in both currencies. The run's other open calls end `lost` at their reservation. `MarkSent` is refused for a person, an unknown call and a released call. A stop of an unknown run is refused in words naming the id. A closed item's resolve or answer is refused in words holding "cancel". A second `MarkSent`, and `StopRun` on a cancelled run, may answer `Ok` (no change) or a refusal, with nothing written. `closed_by` holds "owner"; a closed item keeps `status` `open` or `resolved`. Audit: `run.cancelled` with `was` and `by`; settlements and step finishes matched by "contains" (a combined action name such as `model_call.settled+step.finished` passes); `inbox.closed` with `item`, `kind` (`review`) and `closed: "run_cancelled"`; each stop entry's actor holds `"person":"owner"`; no entry holds the planted canary.
- Engine: E2 expects a cloud call settled at exactly 120 × 3 + 7 × 15 micro-USD (120 input and 7 output tokens at 3 and 15 USD per million tokens). E4 and E5 cancel the token from the commit probe right after the first commit that leaves an open call at `sent = no`, resp. `yes`. E6 wraps the provider to read the store when `stream` is called. E9's try fails with HTTP 400 after the cancel. E11 uses a test-local `RowTool` that cancels inside `prepare`. E13 accepts `Err` or a `cancelled` outcome from `resume_run` and `continue_run`, as long as nothing is sent and the journal is unchanged.
- CLI words (D11 to D14): "nothing is running in" with "no run is running, waiting, queued or interrupted"; `run <id> cancelled`; `item <id> closed: run cancelled`; "it was asked to stop; it has not ended; nothing more was done" with the pid; "item <id> was closed: its run was cancelled by `agentic stop`; it cannot be decided"; "stopped at a safe point" with `interrupt` or `agentic stop`, and "its rows, journal and Inbox items are kept; nothing is resumed"; D12's serve words. The `run.cancelled` audit line holds `agentic stop` or `interrupt`, the `was` word and "owner". C10 waits out the full 10 s.

**Gaps (not covered here):** C12's holder is a test child with a `serving/<pid>` record (written through `am_app::runtime::record_serving`), not a real `agentic serve`, so `/api/v1/health` is not checked. S17's Failure item sits on another run: no command leaves a Failure item on a run that is still unfinished. E2's exact amount assumes the cost function does not round at these tokens.

### Build (coder, 2026-12-02)

On `story/3-11` after the red run. No dependency or dependency feature added (tokio's `signal` and `rt` were already on); SIGTERM goes through `/bin/kill -TERM` once; no SIGKILL anywhere in `src/`.

**What was built:**
- am-store: migration `0019_stop.sql` (`model_calls.sent` with its insert, once and release triggers; `inbox_items.closed`, `closed_at`, `closed_by` with "made unclosed", "close once, whole, decided nothing, run unfinished" and "a closed item never changes"; 0008's `inbox_items_resolved_never_change` dropped and made again with the one exception of its close; an overflow of a closed Question is never applied). `src/stop.rs`: `StopCall`, `StopBy` (`agentic stop`, `interrupt`, `stop`), `stop_run` and `mark_sent`. `ledger::release`. `WriteCommand::{StopRun, StopRunBy, MarkSent}`. `CallRow.sent`, `InboxItemRow.closed*`. `Reader::open_items` leaves closed items out. Resolve, `answer_question`, `ApplyResolution` and `ApplyAnswer` refuse a closed item in words ("… was closed: its run was cancelled by a person's stop …"). The reservation writes `sent = 'no'`.
- am-engine: `RunPlan.stopped_by`, `STOP_GRACE` (500 ms), `StepEnd::Cancelled` / outcome `cancelled`, `Run::stop` (one `StopRunBy` as `stopped_by`), safe points at the top of `drive`, the window read, the limiter wait, after the reservation (release), after `MarkSent` (settle at the reservation), during the stream (`call_within`'s stop arm: the provider gets `STOP_GRACE`, else the call is dropped and settles at its reservation), the retry backoff and before each tool's admission. `src/stop.rs`: `StopAsk` and `asked_through` (a task-local carrying how the stop was asked for into the commit).
- am-app: `src/stop_watch.rs` (the watcher for SIGINT, SIGTERM, SIGHUP, SIGQUIT; `ask_holder`, one SIGTERM, refuses its own pid; non-unix branches say "not supported on this platform yet"); `agentic run` and `resume` install it and drive the run and any queued start with its token (so nothing queued starts after a stop); D14's words; `agentic gate` records its terminal interrupt as `interrupt` and refuses a closed item in D13's words; `stop` rewritten per D9 to D12 (holder chosen by the lock; record read twice; this Mac; live pid; not a `serving/<pid>` record; something running, waiting or queued; then one SIGTERM, a 10 s wait polled every 25 ms, the runs the holder cancelled named, then the direct path). `runtime::pid_alive` is `pub(crate)`.
- am-api / am-server: `InboxItemDto.closed` (`runCancelled`); resolve answers 409 `run-cancelled` before any other check.
- am-testkit: `ScriptedTurn::usage_on_cancel`, `ignoring_cancel`; `CrashChild::pid`, `wait_exit`, `is_alive`.
- docs/deferred-register.md: DR-249 (below).

**Decisions taken in the build (for the manager and the reviewers):**
- B1, `by` reaches the store through a second variant, `WriteCommand::StopRunBy { run_id, call, by }`, because the red-run tests pin `StopRun { run_id, call }` with no `by`. `StopRun` is the direct path (`by: agentic stop`; `was`: `waiting`, else `running` when a call is given, else `interrupted`); `StopRunBy` is the engine's (`was`: `running` unless a step waits). The engine learns `by` from a tokio task-local (`am_engine::stop::asked_through`) that am-app's watcher and gate's interrupt fill before they cancel the token, since `RunPlan` literals in the red-run tests allow no other new field.
- B2, `MarkSent` writes no audit entry of its own (DR-249, owner question). Auditing it adds `model_call.sent` to every call's audit sequence and breaks six am-engine `run.rs` tests (and likely `run_cli.rs`) that pin exact sequences; AD-6 reads "every mutation … commits with its audit entry". Either confirm, or add the entry and update those tests.
- B3, a stop of a run already `cancelled` writes nothing at all (no audit entry), as S11 pins (the audit count is part of its `State`).
- B4, `StopRun` refuses a queued run (D11 cancels those with `CancelQueuedRun`).
- B5, `gen-types`: `cargo xtask` has no `gen-types` task and `web/src/api/generated/` does not exist yet, so nothing was regenerated.

**Existing tests changed:**
- `crates/am-store/tests/question_answer.rs` `schema_is_version_18_and_left_reason_has_window`: `SCHEMA_VERSION` 18 → 19 (migration 0019).
- `crates/am-app/tests/stop_cli.rs` C15: `let mut holder` → `let holder` (clippy `unused_mut` under `-D warnings`; no behaviour change).

**Red-run test defects left as written (an edit to them was refused by the session's permission check, so the manager decides):**
- S9 `stop_run_fails_issued_tool_calls_as_untrusted_and_keeps_finished_results`: (a) it records two tool calls with `call_seq` 1 on one attempt, which 0010's `tool_calls_never_replaced` trigger refuses ("a tool call is never replaced") before any stop; (b) with seq 2, its last line `assert_eq!(step.taint, Tainted, "taint kept")` still fails: nothing in the setup taints the attempt (a tainted tool result raises the attempt's taint only with the next reservation), and the stop writes no taint (plan). Suggested fix: second tool call at seq 2, and a reservation with `taint: Tainted` (settled) before it, asserting the attempt is tainted before the stop.
- S17 `stop_run_touches_no_other_item_of_the_run`: `assert_eq!(r.state(&other), other_before)` compares `State.audit`, the whole store's audit count, which the stop of the first run necessarily raises. Suggested fix: compare with `audit` set equal on both sides.
- E7 `a_stop_during_a_window_read_or_a_limiter_wait_reserves_nothing` (limiter half): R1 and R2 share one store, so `assert_stopped(&p, &r2, …)` finds two `run.cancelled` lines (`audit_lines` reads the whole store). Suggested fix: count `run.cancelled` lines naming the run.
- R1 `a_closed_item_is_refused_over_the_api_with_run_cancelled`: it never starts the server's run watcher (`am_server::watch_runs`, which `rule_15_inbox.rs` starts in every event test), so no `inbox.updated` event comes and `events_until` panics after 10 s. Suggested fix: `let _watch = am_server::watch_runs(&rig.state, Duration::from_millis(50));` after `with_project_writer()`.

- After the first gate run, `continue_run` no longer applies a recorded decision when its token is already cancelled; the stop at the top of the drive closes the item instead.

**Verification (2026-12-02):** `just check` is NOT green, only because of the four red-run defects above. Full `cargo nextest run --no-fail-fast`: 2,444 run, 2,440 passed, 4 failed (S9, S17, E7, R1 as listed), 8 skipped. fmt, clippy `-D warnings`, doctests, check-deps, check-forbid, denylist, runtime-paths, fixed-hosts, seam-guard, register and validate all pass. All 15 CLI tests (C1–C15), G1, G2, the three rewritten 3.8 tests, K1, K2, T1, T2, E1–E6 and E8–E13, and S1–S8 and S10–S16 and S18 pass.
**Size:** about 1,320 lines of production code (new: am-store `stop.rs` and `0019_stop.sql`, am-engine `stop.rs`, am-app `stop_watch.rs`, 629 lines; edits about 690 lines net of 120 removed), 63 lines of am-testkit test tooling, and 2 lines of changes to existing tests.

### Manager decisions applied (2026-12-02)

- **One command (decision 3).** `StopRunBy` dropped: `WriteCommand::StopRun { run_id, call, by: StopBy }` is the only stop command; the Actor comes with `exec` as for every writer command (Human only). `StopBy` gains `Direct` (`agentic stop`'s path through the store, audited `by: "agentic stop"`); the engine's stops use `AgenticStop`, `Interrupt` or `Token`, and `was` is `running` for them unless a step waits. The new 3.11 tests that build `StopRun` (stop_run.rs ×5, rule_15_inbox_run_cancelled.rs, taint_stop_unchanged.rs, stop_kill_transitions.rs) gain `by: StopBy::Direct`; no assertion changed.
- **`model_call.sent` (decision 2, DR-249 closed).** `MarkSent` is audited `model_call.sent` (the call's id, no args) in the same transaction.
- **gen-types (decision 4).** `cargo xtask` has no `gen-types` task and `web/src/api/generated/` does not exist yet; no TS work. `InboxItemDto.closed` reaches the UI types once that task exists.

### Existing tests changed (with reasons; nothing removed, no money, taint or Inbox assertion weakened)

- `crates/am-engine/tests/run.rs`, six tests that pin a call's audit sequence (`one_step_succeeds_and_the_journal_holds_it`, `every_transition_is_committed_before_the_provider_is_called`, `two_steps_run_in_order_each_with_its_own_request`, `a_provider_error_fails_the_step_and_the_run`, `a_cut_off_or_cancelled_turn_fails_the_step`, `a_store_error_after_the_run_was_created_fails_the_run_and_names_it`): `model_call.sent` inserted after each `model_call.reserved`; index-based checks shifted by one; the at-call snapshot now also holds `model_call.sent` and checks it is the engine's.
- `crates/am-store/tests/question_answer.rs`: `SCHEMA_VERSION` 18 → 19 (migration 0019).
- Red-run test defects fixed (manager-approved, Edit tool):
  - S9: the second tool call takes `call_seq` 2 (0010 refuses a replaced tool call); a tainted reservation after the untrusted result taints the attempt before the stop (asserted), so "taint kept" checks a real taint. Rig gains `reserve_with(step, taint)`.
  - S17: the other run's state is compared with its audit count set aside; the audit must have grown by exactly `inbox.closed`, `run.cancelled` and `step.finished`, each naming this run, its steps or the closed item, none the other run.
  - E7: `assert_stopped` counts `run.cancelled` per run id. Also (same test, found once the count was fixed): R1's call is on a local Account, so `assert_at_reservation`'s "reserved above 0" cannot hold; R1 is checked as settled at its reservation in both currencies, `sent = yes`, never released.
  - R1: starts `am_server::watch_runs` as rule_15_inbox's event tests do.
  - C15: `let mut holder` → `let holder` (clippy).

## Plan Change Log

- 2026-12-02 (manager): Q3 decided as (a): R1–R7 land in one documents-only PR before tests (R8 becomes a register item for Sally). No AD forbids the owner's gate rule; AD-8, AD-9, AD-20 and AD-28 gain wording only. Status approved; build on Opus, at most two review rounds (owner).

- 2026-12-02 (owner answers): Q1 and Q2 applied with the owner's conditions (SIGTERM only, no escalation, direct cancel for a dead holder; release only when the journaled `sent` mark is `no`). D2 replaced: a run waiting at a gate is cancelled and its item closed "run cancelled". Migration 0019 added; tests 36 → 53; estimate 950 → 1,400 code and 2,900 → 4,300 test lines. Status stays draft pending R5/R6 (AD findings).

- 2026-12-02 (manager decisions after the build): one `StopRun` with `by`; `model_call.sent` audited (DR-249 closed); four red-run test defects fixed (S9, S17, E7, R1); no gen-types task. Status back to in-progress.

## Review Triage Log

### Round 1 (manager triage, 2026-12-02; two Opus reviews; money, authority and taint held)

**Red run (tests first, before any `src/` change for these fixes):**
- `cargo nextest run -p am-store --test lock_holder` → `error: could not compile am-store (test "lock_holder") due to 7 previous errors`: `error[E0432]: unresolved imports am_store::HolderRole, am_store::mark_holder`; `error[E0609]: no field role on type LockHolder`; `no field stoppable on type LockHolder`.
- `cargo nextest run -p am-engine --test stop --test journal --no-fail-fast` → 20 run, 16 passed, 4 failed: `a_refused_stop_leaves_the_run_unfinished_and_writes_nothing_as_the_system` (stop.rs:879, the run was finished as the System), `a_call_stopped_before_its_first_poll_is_never_polled` (stop.rs:980, the future was polled), `a_stop_just_before_a_question_is_raised_raises_no_item` (outcome `waiting_human`, a Question raised after the stop), `the_spike_marks_each_call_sent_before_it_streams` (journal.rs:147, `sent` = "no").
- `cargo nextest run -p am-app --test stop_cli` → `could not compile am-app (test "stop_cli") due to 6 previous errors`: `cannot find function mark_holder in crate am_store`, `cannot find HolderRole`, `no field role / stoppable on type LockHolder`.

**Findings and actions (all patched, tests first):**

| # | Finding | Action | Test (red first) |
|---|---|---|---|
| R1 | `agentic stop` from a copy (same `project_id`) read the original's lock and signalled it | `runtime::recorded_runtime`: the root is resolved against this Mac's root records (`same_root`, as `open_project`) before any lock is read; a copy or moved folder is refused in words, exit 1 | `stop_cli::stop_from_a_copy_of_the_project_signals_nothing` (macOS) |
| R2 | any live holder was signalled (accounts, another stop, a run before its watcher) | the lock record gains `role` and `stoppable` (`am_store::{HolderRole, mark_holder}`), written by the holder itself once its watcher listens (`Watcher::mark` in run, resume and gate, right after the open); only a `run`/`resume`/`gate` marked stoppable is asked; others are named, exit 1. Gate now has its own watcher and drives continued runs under its token | `lock_holder.rs` (4 tests); `stop_cli::stop_never_signals_a_holder_that_is_not_stoppable`, `agentic_run_marks_its_lock_record_stoppable_as_run` |
| R3 | serve known only from `serving/<pid>` | serve marks its record `serve` right after its open; `agentic stop` also reads the record's role and command | `stop_cli::stop_names_serve_from_its_lock_record_without_a_serving_record` |
| R4 | no re-check before `/bin/kill`; pid 0/1 or > i32; empty Mac name matched an empty host | `stop_watch::signallable` (pid ≤ 1, not an i32, self); Mac name must be read and non-empty; right before the signal: `lock_is_held` again, the record read a last time and compared, and the process's real start (`ps -o lstart=`, C locale, system zone) must not be after the record's `started_at` | `stop_cli::stop_refuses_a_holder_whose_process_started_after_its_record` (macOS), `stop_refuses_a_lock_record_naming_pid_1_or_one_past_i32`, `stop_refuses_when_this_macs_name_cannot_be_read` |
| R5 | signal code compiled for every unix | `listen`, `started_by` and `ask_holder` are `#[cfg(target_os = "macos")]`, with non-macOS branches ("not supported on this platform yet"); off macOS nothing listens, so nothing is marked stoppable or signalled. The CLI tests that need the watcher or the signal are `#[cfg(target_os = "macos")]` (C1, C3, C7, C8, C9, C10 and the new signal tests) | build-checked on macOS; Linux CI runs the rest |
| R6 | a refused `StopRun` was followed by System `FinishStep`/`FinishRun` in separate transactions | `Progress.stopping`: once the stop's `StopRun` is sent, a store error writes nothing more; the run stays unfinished (interrupted) for the direct path | `stop::a_refused_stop_leaves_the_run_unfinished_and_writes_nothing_as_the_system` |
| R7 | the spike executor never marked calls sent | `journal.rs` commits `MarkSent` before `.stream` | `journal::the_spike_marks_each_call_sent_before_it_streams` |
| R8 | the stop arm polled a never-polled call (it could start sending) | `call_within` tracks the first poll; an unpolled call is dropped unpolled and settles at its reservation (it was marked sent) | `stop::a_call_stopped_before_its_first_poll_is_never_polled` |
| R9 | "nothing is running" printed after a stop | `Held::Ended { stopped }` passes to the direct path, which then prints nothing | `stop_cli::stop_never_says_nothing_is_running_after_it_stopped_a_run` (macOS) |
| R10 | `agentic run` exited by its first run only; queued runs it started and that were stopped said nothing; resume's queued starts likewise, and a stop between runs left exit 0 | run: a stopped queued run prints the stopped words and makes the code 1; a stop before the run starts creates nothing and says so; resume: stopped queued runs print the words, and a stop between runs ends 1 in words | `stop_cli::agentic_run_exits_1_when_a_queued_run_it_started_was_stopped`, `agentic_resume_says_a_queued_run_it_started_was_stopped` (macOS) |
| R11 | an item could be raised after a stop | the token is checked at the start of the overflow pause and of the gate pause; a stop there is `StopRun` and no item | `stop::a_stop_just_before_a_question_is_raised_raises_no_item` |
| R12 | gate's terminal reported SIGTERM as an interrupt | `Terminal::interrupt_was_terminate` (default false; `OwnerTerminal` tracks SIGTERM; `RedactingTerminal` forwards); gate records the watcher's or the terminal's cause | `stop_cli::sigterm_while_gate_continues_a_run_is_recorded_as_agentic_stop` (macOS) |
| C11 | a second Ctrl-C does nothing until the safe point | deferred: DR-250 (target 4.4) | — |
| HOLD | who may make a stop final (any SIGTERM or SIGHUP is recorded as the owner's stop) | not changed, waiting for the owner; R2's marks and R4's checks carry the cause (`by`) and the holder's role, so either answer fits | — |


### Owner answer on who may make a stop final (2026-12-02)

**Owner, verbatim:** "Only a signal sent by agentic stop ends a run for good and is recorded as my stop. Any other signal, including Ctrl-C, SIGHUP and plain SIGTERM, leaves the run interrupted and resumable, as in 3.9, and prints how to resume or stop it. The stop marker is owner-only, tied to the run and process, and single-use. Tests for each."

**Red run (tests first):**
- `cargo nextest run -p am-store --test stop_request` → `could not compile am-store (test "stop_request") due to 4 previous errors`: `unresolved imports am_store::StopRequest, am_store::take_stop_request, am_store::write_stop_request`; `no method named stop_request found for struct RuntimeLayout`.
- `cargo nextest run -p am-engine --test stop` → `could not compile am-engine (test "stop")`: `no variant named Interrupted found for enum am_engine::run::RunError`.
- `cargo nextest run -p am-app --test stop_cli` → `could not compile`: `cannot find struct StopRequest in crate am_store`, `cannot find function write_stop_request`, `no method named stop_request found for struct RuntimeLayout`.
- `cargo nextest run -p am-app --test gate_cli --test run_queue_cli` → 56 run, 2 failed: `gate_cli::an_interrupt_while_gate_continues_a_run_leaves_it_interrupted`, `run_queue_cli::an_interrupt_cancels_a_queued_run_the_gate_started` (each ended the run `cancelled`).

**What changed (owner answer):**
- `RuntimeLayout::stop_request(pid)`; `am_store::{StopRequest, write_stop_request, take_stop_request}`. `agentic stop` writes the request right before its one SIGTERM, created new, 0600, never through a link, naming the pid, the holder's lock-record start time, the active run ids and a nonce (a fresh UUIDv7). It removes any request left untaken once it is done waiting (single use).
- The holder's watcher (run, resume, gate), on SIGTERM only, takes the request, renaming it away first (atomic, one taker) and removing it either way. It accepts the request only when it is a regular file, owner-only, owned by the lock file's owner, at most 60 s old, and names this pid, this start time and the run the process drives (`StopAsk::driving`, set by the engine as it drives). Then it asks `agentic stop`; every other case asks `interrupt`.
- The engine answers `interrupt` at its safe point by writing nothing (`StepEnd`/`Ended::Interrupted`, `RunError::Interrupted`). The run stays as a kill leaves it, with reservations handled by 3.9's resume or `agentic stop`. A caller's own token, which no signal names, stays final.
- `agentic run`, `resume` and `gate` print `run <id> interrupted` and "run <id> is kept as it was: `agentic resume` goes on with it, or `agentic stop` cancels it", and exit 1. A queued run left interrupted also makes the code 1.
- The gate follows the same rule: a terminal SIGTERM is left to the watcher's judgement, and any other interrupt is an interrupt (R12 relabelled). The direct path (a dead holder, waiting runs) is unchanged: final, as the owner.
- Not tested: a request owned by another user, because making one needs root. The check compares the request's owner with the lock file's owner.

**Tests (owner answer), red first:**
- `stop_request.rs`, 5 tests: accepted once then gone, reuse refused; another start time (an earlier stop's request) or another run or pid refused; group/other permissions refused; a symlink refused, and writing never follows one; stale (more than 60 s) refused.
- `stop.rs::an_interrupt_leaves_the_run_interrupted_and_writes_nothing`.
- `stop_cli.rs`:
  - `ctrl_c_in_agentic_run_leaves_the_run_interrupted_and_says_how_to_go_on` (C8 rewritten)
  - `sighup_leaves_the_run_interrupted`
  - `a_plain_sigterm_leaves_the_run_interrupted`
  - `a_sigterm_with_a_mismatched_marker_leaves_the_run_interrupted` (pid, start time, run)
  - `agentic_stops_marker_is_accepted_and_used_up`
  - `a_plain_sigterm_while_gate_continues_a_run_leaves_it_interrupted`
- `gate_cli::an_interrupt_while_gate_continues_a_run_leaves_it_interrupted` (G1 rewritten).
- C11 (dead holder, direct path, final) is unchanged and green.

**Existing tests changed (they assumed any signal is final):**
- `stop_cli` C8: now interrupted.
- `gate_cli` G1, and `gate_cli::an_interrupt_while_the_run_goes_on_cancels_it`, renamed `..._stops_it_and_leaves_it_interrupted` (3.4's R10 test, which accepted "failed or cancelled").
- `run_queue_cli::an_interrupt_cancels_a_queued_run_the_gate_started`: R2 is left `running` (interrupted), with the words.
- The gate's interrupt line now reads "interrupted:" without "(Ctrl-C)". No test pinned it.

**Verification (owner answer):** `just check` green: 2,474 passed, 8 skipped.

**Also in round 1:** `StoreError::Locked` and `LegacyLocked` now box their `LockHolder` (clippy `result_large_err` once the record gained its marks); no behaviour change.

**Verification (round 1):** `just check` green: 2,463 passed, 8 skipped (all gates).

**Existing tests changed in round 1:** `stop_cli` C10 and C13 use a stoppable holder (`hold-run`; C13's forged record carries the marks), because an unmarked holder is now never signalled (R2); C1, C3, C7, C8, C9 and C10 are `#[cfg(target_os = "macos")]` (R5); am-store's `holder_record_round_trips` unit test gains the two new fields and a marked round trip. No assertion was weakened.

### Round 2 (security review, manager triage 2026-12-02: nothing important left; nits)

**Red run (tests first):**
- `cargo nextest run -p am-store --test stop_request --test stop_run` → `could not compile`: `variant WriteCommand::StopRun has no field named nonce`; `can't compare bool with Option<_>`, `no method named as_deref / is_none found for type bool` (`take_stop_request` returns the nonce).
- `cargo nextest run -p am-engine --test stop` → first `no field named nonce`, then, with the field in place, `the_driven_run_is_cleared_when_the_drive_returns` FAILED (stop.rs:1120, `driving` still named the run).
- `cargo nextest run -p am-app --test stop_lstart --test stop_cli` → `module stop_watch is private`, `unresolved import am_app::stop_watch::lstart_instant`, `StopRun has no field named nonce`.

| # | Finding | Action | Test |
|---|---|---|---|
| N1 | a forged stop request could not be told from the owner's | `take_stop_request` returns the request's nonce; the watcher records it (`StopAsk::ask_with_nonce`), and `StopRun` gains `nonce`, audited with `run.cancelled` (null for a stop with no request); `agentic stop` prints "agentic: stop request <nonce> sent to process <pid>". Register DR-251 (target 9.6, AD-13 forward note): a same-user stdio MCP child whose cwd is under the runtime folder could forge a request and SIGTERM its parent, so 9.6 must sandbox it or move its working folder | `stop_run::stop_run_records_the_stop_requests_nonce`; `stop_request.rs` (nonce returned); `stop_cli::agentic_stops_marker_is_accepted_and_used_up` (printed nonce = audited nonce) |
| N2 | `driving` stayed set after the drive | `drive_to_outcome` clears it (`stop::done_driving`) on every return | `stop::the_driven_run_is_cleared_when_the_drive_returns` |
| N3 | an ambiguous `lstart` (autumn hour) used the "compatible" (earlier) instant | `stop_watch::lstart_instant` (now public for its test): the later instant of a fold; a time in the spring gap is refused | `stop_lstart.rs` (3 tests: ordinary, autumn fold → later, spring gap → refused) |
| N4 | off macOS, gate left a terminal SIGTERM to a watcher that does not listen | with `!watcher.listening()`, a terminal SIGTERM is an interrupt like any other | not testable on this Mac (macOS always listens); reasoned, Linux CI builds it |
| N5 | an interrupted run's open call settles at its reservation (when resumed or stopped) | no change: it follows the owner's Q2 rule (release only on journal proof; an uncertain send settles at the reservation, as in 3.9) | — |

**Existing tests changed in round 2:** every 3.11 test that builds `StopRun` gains `nonce: None`; `stop_request.rs`'s takes compare the returned nonce (`Some`/`None`) instead of a bool. No assertion weakened.

## Auto Run Result

Status: built (2026-12-02); nothing committed.

- **Built:**
  - `agentic stop` asks the live, stoppable holder on this Mac with one SIGTERM, carrying an owner-only, single-use stop request. Only that request makes a run final (owner answer). Any other signal leaves the run interrupted and resumable, as in 3.9, with words on how to resume or stop it.
  - With no live holder, interrupted and waiting runs are stopped directly as the owner: waiting items are closed "run cancelled", and queued runs are cancelled.
  - Every stop is one Human-only `StopRun` transaction that leaves no reservation open. A call is released at zero only when its journaled `sent` mark is `no`, and nothing is re-sent.
- **Reviews:** round 1 (two Opus reviews) triaged and patched, R1–R12 tests first. C11 is deferred as DR-250, and the owner's "who may make a stop final" answer is applied.
- **Review round 2** (security, nits N1–N5) applied, tests first: the stop request's nonce is printed by `agentic stop` and audited with `run.cancelled`; the driven run is cleared after each drive; an ambiguous `lstart` uses the later instant and a time in the spring gap is refused; off macOS, gate treats a terminal SIGTERM as an interrupt. DR-251 is a forward note for 9.6 (a stdio MCP child could forge a stop request).
- **Verification:** `just check` green, 2,479 passed, 8 skipped.
- **Register:** DR-249 closed; DR-250 and DR-251 added. `gen-types` does not exist yet, so no TypeScript types were generated.
- **Not covered:** a stop request owned by another user (testing it needs root); the Linux CI run of the macOS-gated tests (not run locally).

