---
title: 'Cross-department hand-offs carry taint and provenance'
type: feature
ticket: 15
created: '2026-12-02'
status: built
baseline_revision: 'f7b0703d013cd11a60e3f36356b2ae3ecee26806'
route: full
route_source: auto
risk: high
review: ''
review_source: 'owner, 2026-12-02: build on Opus, at most two review rounds; split into 3.15a/b if code passes 3,600 lines'
lenses_ran: []
review_loop_iteration: 0
followup_review_recommended: false
context:
  - '{project-root}/docs/owner-standing-rules.md'
  - '{project-root}/docs/deferred-register.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/architecture-agentic-manager/architecture-agentic-manager.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-workflow-engine-cli/epic-workflow-engine-cli.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/reference-workload.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-workflow-engine-cli/tickets/story-parallel-fan-out-and-fan-in-with-quorum-and-timeout-plan.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-workflow-engine-cli/tickets/story-agentic-stop-cancels-running-runs-plan.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-workflow-engine-cli/tickets/story-rows-reaching-later-steps-plan.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-workflow-engine-cli/tickets/story-seats-save-documents-with-write-document-plan.md'
warnings:
  - 'Approved (owner, 2026-12-02): Q1 to Q6 as recommended, with conditions (Owner answers below). Status set ready-for-dev on approval, in-progress at build start (the plan template has no separate approved value).'
  - 'Risk stays high (ticket): data and taint cross a department boundary, a new journal table written inside the sending commit, a System-started run, and the Stop rule of DR-246.'
deferred: []
---

<intent-contract>

## Intent

**Story:** 3.15, epic 3 entry 15, "Cross-department hand-offs carry taint and provenance" (`covers = ["R14"]`, `after = [14, 21, 22]`, risk high, hitl false). Binding: AD-8, AD-9, AD-10, AD-15, AD-19, AD-20, AD-22, AD-24, AD-27, AD-35, AD-36, AD-41, AD-43, AD-44 (the hand-off half of its cycle check), AD-46. The ticket's description and verify are the spec; this plan does not repeat them.

**Owner's conditions (2026-12-02), each with named tests below:**
- **C1, taint intact:** a tainted payload stays `UntrustedData` at rest and in the receiving step (fenced), taints whoever reads it, and no crossing clears it: not the hand-off, a resume or re-delivery, a rows snapshot or a document version.
- **C2, provenance from engine values only:** department, seat, step and run, plus the version or seq. Nothing in the provenance or the `handoff:<from-dept>/<workflow>/<step>@<version>` label comes from model output, row text or payload content, and a crafted payload cannot inject either.
- **C3, no access gained:** the receiver gets no `table_write` on the sender's tables, and no tools, hosts, folders, capabilities, Accounts or caps beyond its own config. A started run is held under the receiving workflow's caps.

**Problem:** `agentic run` refuses every step that declares `handoff` (`crates/am-app/src/run.rs` `not_honoured` L376, `plan_of` L527-538). Validate accepts the value unchecked (DR-013). No journal row records a delivery, nothing carries its taint or provenance, and the golden copy still has `produce.handoff` and `consolidate.handoff` taken out.

**Approach:**
- **Declaration (am-config):** `handoff: { to, payload }` is parsed and checked (V1 to V9). `review:` inside it stays reserved for 3.16. The receiving department's `accepts:` must list `<sending-team>/<sending-workflow>`. Validate refuses a cycle of workflow hand-offs (AD-44, hand-off edges only; 4.15 adds trigger edges).
- **Delivery row (am-store, migration 0021):** a new `handoff_deliveries` table. One row is inserted inside the sending attempt's commit transaction (`SettleAndFinishStep` / `SettleAndFinishDocumentStep` gain `handoff: Option<NewHandOff>`). The **store** fills every provenance column from the journal it holds: run, step run, step, workflow, seat, attempt, document version id and number, row seq, taint. The command carries only config ids from the pinned plan: from-team, the target and the payload kind.
- **Into a step of the same run:** the receiving step (the next step, run by its own configured seats) journals one `handoff` input naming the delivery at its `StartAttempt`. A fan-out branch does the same. The delivery's payload replaces the `next` input from the sender.
- **Into a workflow:** `DeliverHandOff` (System engine) creates one queued run of the receiving workflow (`origin = 'handoff'`, `parent_run`, `handoff_id` UNIQUE) and marks the delivery `delivered`. The run starts through 3.8's queued-start path on a plan built from the **receiving** workflow's config. Its first step journals the `handoff` input.
- **Exactly once:** one delivery per sending attempt (UNIQUE). Resume and the sending process both call `DeliverHandOff` for `pending` rows, and the UNIQUE `handoff_id` makes a second call change nothing.
- **Refusal:** a declared hand-off the pinned config no longer accepts is refused before `CreateRun` (zero step runs, one `handoff.refused` audit entry). An undelivered workflow hand-off is refused at `DeliverHandOff`/queued start (Failure item, audit).

## Boundaries & Constraints

**Always:**
- **Journal first (AD-8):** the delivery row commits with the sending attempt's success. The receiving input commits in the receiving `StartAttempt`. A receiving run exists only after `DeliverHandOff` commits.
- **Immutable payload (AD-41):** the payload is a reference, never a copy:
  - `output`: the sending attempt's `step_runs.id`; version = attempt.
  - `document:<id>`: the `document_versions.id` that attempt wrote; version = its version number.
  - `rows:<table-id>`: the rows the attempt wrote, read at `snapshot_seq` = the highest `row_history.seq` at the commit; version = that seq.
  - Every payload column is fixed by trigger. Only `status` moves (`pending → delivered | cancelled | refused`, once).
- **Taint (AD-10, C1):** `handoff_deliveries.taint` is the producer's committed taint, as the store reads it in the commit transaction: the attempt's taint for `output`, the version's for `document`, the highest of the attempt's and the rows' for `rows`. The receiving input's taint is set by trigger to at least the delivery's, and the reading attempt's taint rises with it. A document or rows payload is always fenced `UntrustedData` (AD-10: never a `TrustedInput`; see Q1). An `output` payload is a `TrustedInput` only from an untainted producer (`TrustedInput::from_step_output` with the committed taint). Resume, retry, re-delivery and the queued start re-read the journaled delivery and never recompute it.
- **Provenance (C2):** the label is built by the store and checked by trigger (`handoff:` || from_team || `/` || from_workflow || `/` || from_step || `@` || payload_version), like 3.22's `row:` label. Every id is a validated config id (`am_domain::config_names::is_config_id`) or a journal value. The payload text is never parsed.
- **No access gained (C3, AD-41, AD-42 L2, AD-22):**
  - The receiving step's `StepPlan` is built by `plan_of` from the receiving seat's own config, exactly as without a hand-off, plus one payload input.
  - The receiving run's `RunPlan` is built from the receiving workflow's own config: its caps, limits, seats, grants, tools, hosts, capabilities and Accounts.
  - Nothing in the delivery row or payload is read as config.
  - ToolGate's binding (`toolgate.rs` L779) is unchanged and refuses a `table_write` to the sender's table.
- **Actors (AD-24):** the delivery is part of the sending attempt's commit (its existing actor). `DeliverHandOff` and the refusal audit are `System(engine)`. The receiving run's tool calls act as its own seats.
- **Stop (DR-246, 3.11):** a Human `StopRun` of the sending run marks its `pending` deliveries `cancelled` in the same transaction, and cancels a queued receiving run made from them that never started (Q6). Nothing is re-delivered after a stop.
- **Tests first** (FakeLlm, FakeClock, `CrashChild`, the Company A sample loaded through `tests/golden/support`). The red run is logged before any `src/` change. One squash commit. Stop and report near 3,600 lines of code (owner split line).

**Never:**
- No `review:` on a hand-off (3.16): validate reserves the key and `agentic run` still refuses it. No hand-off into a gate step (3.13/3.16, refused by run). No hand-off into another project (v1.x).
- No cap or chain-scope check (epic 4 stories 2 and 15; Q4). No event triggers (4.15). No `is_widening` (4.17; Q5).
- No new trust type, no new `TrustedInput` source, and no `Instruction` built from a payload.
- No edit of the ticket, epic, architecture, reference workload or UX spines. REPLAN items go to Sofia or the architect.
- No department vocabulary in `crates/`: tests read sample ids from files or use generic ids.

## I/O & Edge-Case Matrix

| # | Scenario | State | Expected | Error handling |
|---|---|---|---|---|
| 1 | Into a step | sample F1, `produce` → `branches` (document) | One delivery row (`pending → delivered` at the first branch start). Each D1 branch journals one `handoff` input labelled `handoff:<d2>/<f1>/produce@<v>` and fenced (Q1 (a)). No `step:produce@1` input. | — |
| 2 | Hand back | `consolidate` → `report` | `report` reads `handoff:<d2>/<f1>/consolidate@<v>`. The workflow's own team, so no `accepts` entry is needed. | — |
| 3 | Into a workflow | fixture: sender's last step `to: <team>/<wf>`, `payload: output` | One queued run, `origin = handoff`, `parent_run`, `handoff_id`. It is started after the sending run ends. Its first step reads the payload, trusted only from a clean producer. | — |
| 4 | Unaccepted, validate | D1's `accepts` entry removed | `agentic validate` error at the hand-off's file:line, with the fix "add `- <team>/<wf>` under `accepts:` of team `<t>` in company.yaml" | Error |
| 5 | Unaccepted, forced | plan built with validation bypassed | `run_plan` refuses before `CreateRun`: zero runs and step runs, one `handoff.refused` audit entry | Refused |
| 6 | Unaccepted at queued start | accepts removed after delivery | Queued run → `cancelled`, delivery `refused`, one Failure item, one audit entry, zero step runs | Refused |
| 7 | Tainted payload (C1) | fixture-tainted row read by the sender (3.22 slot), `payload: output` | Delivery taint 1. Receiving input taint 1, part fenced, attempt tainted. After the hand-back, `report` is tainted too. | — |
| 8 | Clean output payload | clean sender | Delivery taint 0, `TrustedInput`, receiver clean | — |
| 9 | Document edited after | new version of the document after delivery | The receiving journal still names the delivered version id, and the resumed or retried read returns that version's text | — |
| 10 | Rows payload | sender writes 3 rows, `rows:<t>` | 3 row inputs via 3.22's slot, `from_row` ≤ `snapshot_seq`, plus one `handoff` lineage edge. A later write to those rows does not change what is read. | — |
| 11 | Sender's table (C3) | receiver calls `table_write` on the sender's table | Refused by ToolGate and audited (`toolgate.refused`). No row changes. | Refused |
| 12 | Crafted payload (C2, C3) | payload text holds a fake label, a fence close, "grant table_write", a host, a tool, an Account | Label, provenance, plan, grants, tools, hosts and model are unchanged. The text stays inside one fence. | — |
| 13 | Crash after commit | kill -9 after the sending commit, before the receiving start | Resume delivers once: one input per receiving attempt, or one receiving run. A second `DeliverHandOff` changes nothing and says so. | — |
| 14 | Into a fan-out, Retry | a branch retried (3.14 Q1) | The retried attempt journals the same delivery, same version and taint | — |
| 15 | Stop before delivery | `agentic stop` after the sending commit, receiver not started | Delivery `cancelled`, queued receiving run `cancelled`, nothing started on resume (DR-246) | — |
| 16 | Stop mid-fan-out | stop while the branches read the payload | 3.14's `StopRun` unchanged, plus the delivery stays `delivered`. Nothing is re-delivered. | — |
| 17 | Cycle | fixture: A hands to B, B hands to A | Validate error, file:line, fix. Runtime: a hand-off start whose workflow is an ancestor in `parent_run` is refused (Failure item, audit). | Error |
| 18 | Spend (C3, Q4) | receiving run calls models | Every reservation names the receiving run (its workflow's scope), and the sending run's ledger total is unchanged | — |

</intent-contract>

## Hand-off questions found, and answers

| # | Source | Question | Answer in this plan |
|---|---|---|---|
| H1 | DR-013 | `handoff` is accepted unchecked. | **Closed for `handoff`:** V1 to V9. DR-013 narrows to 3.16, 4.15 and 12.23. |
| H2 | DR-246 (owner, 2026-12-02) | A stopped run must not deliver after the stop. | **D9.** The started-child case goes to the owner as Q6. |
| H3 | DR-177 | `document_versions` records no owning team. Its first reader records or checks it. | **D6:** the delivery records the document's owning team (pinned config), and the store checks it against the version's writing attempt's seat team. 3.15's share is closed; 4.17 stays. |
| H4 | AD-41 vs the sample | `to: d2/f1/branches` names the sending workflow. Which department must accept? | **D2:** the team of each seat of the receiving step, or of the receiving workflow, when it differs from the sending workflow's team. The sample is valid for `produce`, but `report → approve` (Owner team) has no `accepts` (Q3). |
| H5 | AD-10 / AD-27 vs the ticket verify | A document payload is never `TrustedInput`, and the store refuses an untrusted part with taint clear, so every document hand-off taints its receiver. | **Owner Q1.** |
| H6 | AD-41 `rows:` | Which rows cross? | **Owner Q2.** |
| H7 | AD-9 / AD-44 | Caps and the chain scope are epic 4's. | **Owner Q4.** |
| H8 | AD-15 / AD-41 | Adding or widening a hand-off or `accepts` is widening, but there is no classifier until 4.17. | **Owner Q5** (interim risk). |
| H9 | Golden copy rule | 3.15 restores `produce.handoff` and `consolidate.handoff`. | **D12.** |

## Decisions this plan takes (engineering; the owner may overrule)

| # | Point | Decision | Why |
|---|---|---|---|
| D1 | `to:` forms | `<team>/<workflow>/<step>` must name the **sending** workflow and its **next** step (into a step of the same run). `<team>/<workflow>` must name **another** workflow (into a workflow, delivered to its first step). `/<step>` into another workflow is refused. | Each form maps to exactly one of AD-41's two deliveries. Steps still run in declared order. Narrowing only. |
| D2 | Who must accept | Sending department = the sending workflow's team. Receiving departments: into a step, each distinct `team` of the receiving step's seat(s); into a workflow, its `team`. Each receiving team other than the sending team must list `<sending-team>/<sending-workflow>` (the form `accepts` already has, `refs.rs` L557-580). | `accepts` entries name workflows of their owning team, so the hand-back into F1's own team needs none (AD-41: inside one department needs none). |
| D3 | Label | `handoff:<sending-team>/<sending-workflow>/<sending-step>@<n>`, built and checked by the store. The seat and the seat's team are separate provenance columns. | Matches `to:`'s grammar. Every part is a config id or a journal integer. |
| D4 | Payload replaces `next` | A step that is the target of an into-step hand-off gets the payload input **instead of** its `step:<prev>@n` input. | Only the declared payload crosses. A document payload's text is the producer's output, so having both would mean the same text trusted and fenced. |
| D5 | Where the payload may come from | `payload: document:<id>` must equal the sending step's own `document:`, and `rows:<t>` its own `table:` (V5). | The version or rows are the ones this attempt wrote. Nothing reaches beyond its own writes. |
| D6 | Store fills provenance | `NewHandOff { from_team, to: HandOffTarget { team(s), workflow, step: Option }, payload: PayloadKind }` carries config ids only. In the commit transaction the store: (1) reads run, workflow, step, attempt, seat and taint from `step_runs`/`runs`; (2) for a document, the version this attempt wrote (refused if none), plus the owning team from the pinned plan, which must equal the writing seat's team (DR-177); (3) for rows, `snapshot_seq` and the distinct row ids this attempt wrote (refused if none); (4) inserts with the label it builds. | C2: no caller-supplied text reaches provenance. |
| D7 | Receiving input | `step_inputs` kind `handoff`, new column `from_delivery`. Triggers: (a) a `handoff` input names exactly one delivery; (b) the label equals the delivery's; (c) taint ≥ the delivery's; (d) the reading attempt's taint rises to the input's; (e) fixed and never replaced. For a document or rows payload the input is journaled with taint 1 (fenced data). An `output` payload is journaled with the delivery's taint. | Same shape as 3.22's `row` triggers (0011). |
| D8 | Into-workflow start | `DeliverHandOff { delivery_id }` (System engine) re-reads the delivery. If `pending` and the sending run is not cancelled, it creates `runs` (queued, `origin='handoff'`, `parent_run`, `handoff_id`) and sets `delivered`. Otherwise it changes nothing and says so (3.x rule). It is sent by the engine right after the sending commit, and by `agentic resume` for every `pending` row (`Reader::pending_hand_offs`). Until 4.1's scheduler loop, the sending `agentic run` process drives the receiving workflow's queued runs after the sending run ends (`start_queued_after(<receiving workflow>)`, plan from its own config, owner Q6 of 3.8 rechecks config). | Exactly once by UNIQUE `handoff_id`. The receiver's plan is its own by construction (C3). |
| D9 | Stop (DR-246) | `stop::stop_run` gains: every `pending` delivery of the run → `cancelled`, and every queued run whose `parent_run` is this run and whose delivery is from it → `cancelled` (3.11's `CancelQueuedRun` rule). A `delivered` into-step delivery stays (the receiving steps are cancelled by 3.11/3.14 already). A started receiving run: Q6. | The owner's DR-246 answer. |
| D10 | Refusal | `RunPlan.hand_offs: Vec<HandOffPlan>` (from the pinned snapshot: sender step, target, payload, `accepted: bool` per receiving team). `run_on` refuses before `CreateRun` if any is not accepted, writing one audit entry through the new System command `RefuseHandOff` (audit only). The queued start of a hand-off run re-checks `accepts` in `plan_of` and, if refused, sends `RefuseDelivery` (queued run `cancelled`, delivery `refused`, Failure item, audit). | Ticket: "a forced run start nothing (zero step runs, one audit entry)". |
| D11 | Cycles (AD-44, hand-off half) | Validate builds the graph of into-workflow hand-offs across every workflow and refuses a cycle (file:line of the hand-off that closes it, fix). Runtime: `DeliverHandOff` refuses when the receiving workflow is the sending run's workflow or any `parent_run` ancestor's (Failure item, audit). Depth and chain spend stay 4.15/4.2. | AD-44's static check, limited to the edges that exist in 3.15. |
| D12 | Golden | `golden.json` loses `produce.handoff` and `consolidate.handoff`. `report.handoff` narrows to `until: ["3.16"]`. `workflow.yaml` regains both. `snapshot.txt` and the real F1's pinned refusal move in this commit. | Golden copy rule (owner, 2026-11-25). |
| D13 | Fan-out | A fan-out step may not declare `handoff` (V7: the fan-in sends instead). An into-step hand-off into a fan-out step delivers to every branch, and each branch attempt (and a 3.14 Retry) journals the same delivery. | AD-40 + AD-41. Branches already have their own seats and grants. |
| D14 | `origin` | `runs.origin` gains values `handoff` (with `parent_run` and `handoff_id` set) and stays `manual` otherwise, enforced by trigger (both set iff `handoff`, fixed after insert). `agentic status` prints "from hand-off of run `<id>`". | AD-41's named fields. |

## Code Map

Rechecked against f7b0703 (3.14 on main; migration 0020 is the latest; this story adds **0021**).

- **`crates/am-store/migrations/0021_hand_offs.sql`** (new; no table rebuild):
  - `CREATE TABLE handoff_deliveries`: `id` (UUIDv7), `from_run`, `from_step_run` UNIQUE, `from_step`, `from_workflow`, `from_team`, `from_seat`, `from_seat_team`, `payload_kind` CHECK (`output`, `document`, `rows`), `payload_step_run`, `payload_document_version`, `payload_document`, `payload_document_team`, `payload_table`, `snapshot_seq`, `payload_version`, `label`, `taint` CHECK 0/1, `to_team`, `to_workflow`, `to_step`, `to_run`, `status` CHECK, `created_at`, `ended_at`.
  - Triggers: label equals the built label; payload columns match the kind; fixed except status; status moves once; never deleted or replaced.
  - `ALTER TABLE runs ADD parent_run, handoff_id`, with `CREATE UNIQUE INDEX ... WHERE handoff_id IS NOT NULL` and the `runs_origin_hand_off` trigger (D14).
  - `ALTER TABLE step_inputs ADD from_delivery REFERENCES handoff_deliveries(id)`, plus D7's five triggers.
  - Add the file to `crates/am-store/src/migrations.rs` L36-55. `SCHEMA_VERSION` becomes 21.
- **`crates/am-store/src/lib.rs`:**
  - `SettleAndFinishStep` (L476) and `SettleAndFinishDocumentStep` (L501) gain `handoff: Option<NewHandOff>`.
  - New commands `DeliverHandOff`, `RefuseHandOff`, `RefuseDelivery`. `CreateRun` (L326) gains `parent: Option<HandOffOrigin>`.
  - `INPUT_KINDS` (L2561) gains `handoff`, and `journal_inputs` (L2575) learns it.
  - New `pub struct NewHandOff`, `HandOffTarget`, `PayloadKind`, `DeliveryRow`, plus the readers `Reader::{delivery, deliveries_of_run, pending_hand_offs, delivery_into(run, step)}`.
- **`crates/am-store/src/handoff.rs`** (new): the commit-side insert (D6), `deliver` (D8), the refusals (D10), and the ancestor walk (D11). `engine_only` as in `fanout.rs` L85.
- **`crates/am-store/src/documents.rs`:**
  - `settle_and_finish` (L185) inserts the delivery after the version.
  - `document_version_text` (L408) is the payload reader.
- **`crates/am-store/src/stop.rs`** (`stop_run` L84): D9.
- **`crates/am-store/src/resume.rs`** (`interrupted_runs` L336): unchanged. `pending_hand_offs` is separate, because the sending run may have ended.
- **`crates/am-domain`:** `actor.rs` unchanged. `HandOffPayloadKind` lives in `am-domain/src/run_graph.rs` (or beside `RowInput`), ids only.
- **`crates/am-config/src/{entities.rs (Step L344), kinds.rs (RUN_GRAPH_KEYS L2241, step loop L2775-2940, accepts L414-460), refs.rs (Accepts L557-580), finding.rs (Report::error L55)}`:**
  - `Step.handoff: Option<HandOffDecl { to, payload, line }>`.
  - `handoff` leaves `RUN_GRAPH_KEYS`, and `review` stays.
  - V1 to V9.
  - A `company`-wide pass for D2 and D11.
- **`crates/am-engine/src/run.rs`:**
  - `RunPlan` (L334) gains `hand_offs`. `StepPlan` is **unchanged**: hand-off inputs are found through `RunPlan.hand_offs` and the journal.
  - `inputs_of` (L1790): D4 and D7, with the part from `TrustedInput::from_step_output` for `output`, or `UntrustedData::text` for a document version's text.
  - `succeed` (L3728) and `version` (L3822) attach `NewHandOff`.
  - `run_on` (~L741): the D10 refusal.
  - After the commit: `DeliverHandOff` for into-workflow.
  - **`row_inputs.rs`** `read_rows` (L66): reused with `at = snapshot_seq` for `rows` payloads.
- **`crates/am-engine/src/resume.rs`** (`resume_on` L181): a resumed receiving attempt re-reads its journaled `handoff` input. Pending deliveries are delivered before the drive.
- **`crates/am-engine/src/fanout.rs`:** each branch's `StartAttempt` journals the delivery (D13). There is no join change.
- **`crates/am-app/src/run.rs`:**
  - `not_honoured` (L376) and `plan_of` (L527-538): `handoff` is honoured, and `review:` inside it and a gate target are still refused, with words naming 3.16/3.13.
  - Build `HandOffPlan` from the pinned snapshot.
  - After the run ends, `start_queued_after` for each receiving workflow delivered to (D8), and the queued start's accepts re-check (D10).
- **`crates/am-app/src/resume.rs`** (L102): deliver `pending_hand_offs` first, then drive.
- **`crates/am-app/src/{status.rs or cli.rs}`:** the D14 origin line.
- **`templates/samples/company-a/company.yaml`:** only if Q3 (a).
- **`fixtures/projects/cross-teams/`** (new, generic ids):
  - two teams, one workflow each;
  - an into-workflow hand-off with `payload: output`;
  - a rows sender;
  - a variant folder `cross-teams-cycle/` for D11.
  - Its stems become denylist terms, and tests read them from files.
- **`fixtures/golden/so-far/{golden.json, workflow.yaml, snapshot.txt}`:** D12.
- **`docs/deferred-register.md`:**
  - close DR-246 and DR-177's 3.15 share;
  - narrow DR-013;
  - new entries per Tasks.
- **Do not change:**
  - ToolGate's binding and `decide`;
  - `TrustedInput`/`EngineResult` constructors, `INSTRUCTION_SITES`, `check_attempt_prompt`'s type wall;
  - the 0010–0020 triggers;
  - 3.11's stop request;
  - 3.14's join logic;
  - the ledger amounts.
- **Existing tests that change** (listed in Implementation Notes, no assertion weakened):
  - `golden_so_far.rs` expectations through `golden.json`;
  - `am-app/tests/run_*.rs` refusal words naming `handoff` (now `review` only);
  - `SettleAndFinish*` literals gain `handoff: None`;
  - `CreateRun` literals gain `parent: None`;
  - `SCHEMA_VERSION` 20 → 21.

## Tasks & Acceptance

**Execution:**
- [ ] Owner answers Q1–Q6. Any REPLAN (Q1 (b) or Q3 (b) are AD changes) lands first in a documents-only PR. Status → ready-for-dev.
- [ ] **Tests first** (no `src/` change). The red run is logged under `## Implementation Notes` → `Red run`.
- [ ] am-store: `0021_hand_offs.sql`, `handoff.rs`, `lib.rs`, `documents.rs`, `stop.rs` (D6–D11, D14).
- [ ] am-config: V1–V9, D2, D11.
- [ ] am-engine: `run.rs`, `resume.rs`, `fanout.rs`, `row_inputs.rs` reuse (D3–D8, D10, D13).
- [ ] am-app: `run.rs`, `resume.rs`, status (D8, D10, D14).
- [ ] Fixtures, golden (D12), the sample if Q3 (a), and the register:
  - DR-013 narrowed; DR-177 (3.15 share) and DR-246 closed;
  - new: chain scope and receiving-run caps → 4.2 (Q4);
  - hand-off and `accepts` widening → 4.17 (Q5);
  - gate-target and `review:` hand-offs → 3.16;
  - trigger-edge cycles and depth → 4.15;
  - the scheduler loop drives receiving runs → 4.1.
- [ ] Two review rounds on Opus: (1) correctness and exactly-once; (2) adversarial taint, provenance and access, plus the 0021 migration lens. One squash commit.

**Acceptance tests (each written first and seen failing):**

*`crates/am-store/tests/handoff_store.rs`*
- S1 `migration_0021_adds_the_delivery_table_and_columns_and_keeps_every_existing_trigger` (diff of `sqlite_master`)
- S2 `a_delivery_is_written_only_inside_the_sending_attempts_success_commit`
- S3 `the_store_fills_run_step_seat_attempt_version_and_taint_from_the_journal_not_the_command` (C2)
- S4 `a_delivery_label_other_than_the_built_one_is_refused_by_trigger` (C2)
- S5 `a_non_config_id_in_a_hand_off_target_is_refused` (C2: newline, fence marker, `/`, `@`)
- S6 `payload_columns_and_taint_never_change_and_status_moves_once` (C1)
- S7 `one_delivery_per_sending_attempt` (exactly once)
- S8 `a_document_payload_names_the_version_this_attempt_wrote_and_its_owning_team_matches_the_writer` (DR-177)
- S9 `a_rows_payload_names_only_rows_this_attempt_wrote_at_the_commit_seq` (Q2)
- S10 `a_handoff_input_names_one_delivery_carries_its_label_and_at_least_its_taint_and_taints_the_reader` (C1)
- S11 `deliver_hand_off_creates_one_queued_run_with_origin_parent_and_handoff_id_and_a_second_call_changes_nothing`
- S12 `a_run_with_origin_handoff_has_parent_and_handoff_id_and_no_other_run_does` (D14)
- S13 `stop_run_cancels_pending_deliveries_and_their_unstarted_receiving_runs` (DR-246)
- S14 `deliver_hand_off_refuses_after_the_sending_run_was_stopped`
- S15 `deliver_hand_off_refuses_a_workflow_already_in_the_parent_chain` (D11)
- S16 `refuse_delivery_cancels_the_queued_run_marks_refused_and_raises_one_failure_item`
- S17 `only_system_engine_sends_deliver_refuse_and_refuse_delivery` (AD-24)
- S18 `schema_is_version_21`

*`crates/am-config/tests/handoff_validate.rs`*
- V1 `handoff_is_a_mapping_of_to_and_payload_with_review_reserved`
- V2 `to_names_a_known_team_its_own_workflow_and_a_known_step_with_file_line_and_fix`
- V3 `a_step_target_is_the_next_step_of_the_sending_workflow` (D1)
- V4 `a_workflow_target_is_another_workflow_and_takes_no_step` (D1)
- V5 `payload_is_output_or_the_steps_own_document_or_table` (D5)
- V6 `each_receiving_team_other_than_the_senders_must_accept_the_sending_workflow` (D2; the fix names company.yaml and the entry)
- V7 `a_fan_out_or_gate_step_or_a_step_with_loop_back_declares_no_handoff`
- V8 `a_cycle_of_workflow_hand_offs_is_an_error_at_the_hand_off_that_closes_it` (D11)
- V9 `the_templates_and_fixtures_validate` (the sample with Q3's answer)

*`crates/am-e2e/tests/engine/handoff_cross_delivery.rs`* (the Company A sample through `tests/golden/support`, FakeLlm, one script per seat)
- E1 `document_a_from_the_sending_head_reaches_each_branch_as_one_labelled_payload_part` (ticket)
- E2 `the_consolidated_result_reaches_the_sending_head_after_the_hand_back` (ticket)
- E3 `the_receiving_step_gets_the_payload_instead_of_the_previous_steps_output` (D4)
- E4 `a_document_edited_after_delivery_leaves_the_delivered_version_in_the_receiving_journal` (ticket, C1)
- E5 `a_rows_payload_reaches_the_receiver_through_the_row_slot_pinned_at_the_snapshot_seq` (C1)
- E6 `a_retried_branch_reads_the_same_delivery` (D13)

*`crates/am-e2e/tests/engine/handoff_cross_refusal.rs`*
- E7 `a_forced_run_with_an_unaccepted_hand_off_starts_nothing_and_writes_one_audit_entry` (ticket)
- E8 `a_queued_hand_off_run_whose_accepts_entry_was_removed_is_refused_with_a_failure_item`

*`crates/am-e2e/tests/engine/handoff_cross_workflow.rs`* (`fixtures/projects/cross-teams`)
- E9 `a_workflow_hand_off_starts_one_run_of_the_receiving_workflow_with_origin_parent_and_handoff_id`
- E10 `the_receiving_runs_spend_lands_on_its_own_run_and_workflow_and_none_on_the_sender` (ticket, C3)
- E11 `the_receiving_runs_plan_equals_its_workflows_plan_without_a_hand_off_but_for_the_payload_input` (C3: limits, caps pinned, seats, grants, tools, hosts, capabilities, folders, Accounts)

*`crates/am-e2e/tests/engine/handoff_cross_resume.rs`*
- E12 `kill_between_the_sending_commit_and_the_receiving_start_delivers_exactly_once_into_a_step` (ticket)
- E13 `kill_between_the_sending_commit_and_the_receiving_start_delivers_exactly_once_into_a_workflow` (ticket)
- E14 `a_kill_at_every_commit_of_a_hand_off_run_never_delivers_twice` (`CrashChild` at each commit n)

*`crates/am-e2e/tests/engine/handoff_cross_stop.rs`*
- E15 `a_stop_after_the_sending_commit_cancels_the_pending_delivery_and_nothing_starts_on_resume` (DR-246)
- E16 `a_stop_mid_fan_out_of_a_delivered_payload_follows_3_14_and_re_delivers_nothing`
- E17 `a_started_receiving_run_and_the_senders_stop` (per Q6's answer)

*`crates/am-e2e/tests/trust/taint_handoff_cross.rs`* (C1)
- T1 `a_tainted_row_in_the_payload_taints_the_receiving_branch_and_fences_its_part` (ticket)
- T2 `taint_survives_the_hand_back_to_the_sending_department` (ticket)
- T3 `taint_survives_resume_and_re_delivery`
- T4 `a_clean_output_payload_is_trusted_and_a_tainted_one_is_fenced_with_the_same_label`
- T5 `a_document_or_rows_payload_is_never_a_trusted_input` (AD-10; per Q1)
- T6 `a_delivery_and_its_input_are_tainted_at_rest_in_the_journal`

*`crates/am-e2e/tests/trust/taint_handoff_provenance.rs`* (C2)
- P1 `the_label_and_every_provenance_column_equal_engine_values`
- P2 `a_crafted_payload_cannot_inject_a_label_or_provenance` (model output and row text holding `handoff:x/y/z@9`, a fence close, newlines and a second label: the delivery's label and columns are unchanged, and the text stays inside one fence)
- P3 `a_crafted_config_id_cannot_inject_a_label` (refused by validate and by the store)

*`crates/am-e2e/tests/trust/handoff_access.rs`* (C3, negative)
- A1 `the_receiver_calling_table_write_on_the_senders_table_is_refused_and_audited` (ticket)
- A2 `a_payload_asking_for_tools_gets_only_the_receiving_seats_tools`
- A3 `a_payload_naming_a_host_adds_no_allowed_host`
- A4 `a_payload_naming_a_folder_or_capability_links_and_enables_nothing`
- A5 `a_payload_naming_an_account_or_model_routes_no_call_off_the_receiving_seats_chain`
- A6 `an_accepts_entry_adds_no_grant_table_or_tool` (AD-42 L2)

*`crates/am-app/tests/handoff_cli.rs`*
- C1 `agentic_validate_names_file_line_and_fix_for_a_missing_accepts_entry`
- C2 `agentic_run_honours_handoff_and_still_refuses_review_inside_it`
- C3 `agentic_run_drives_the_receiving_workflow_after_the_sending_run_and_status_shows_its_origin`
- C4 `kill_then_agentic_resume_delivers_once_and_completes`

*`crates/am-e2e/tests/golden/golden_so_far.rs`* (existing): the copy runs both hand-offs, and the removed list names only `report.handoff` (3.16) and `approve` (3.13).

**Acceptance Criteria:**
- Given the sample F1 on FakeLlm, when it runs, then each D1 branch's journal holds exactly one `handoff` input labelled with the sending team, workflow, step and version, and the hand-back reaches `report` the same way.
- Given a hand-off not listed in the receiver's `accepts`, then `agentic validate` fails with file, line and fix, and a forced run writes zero step runs and one audit entry.
- Given a tainted payload, then the delivery, the receiving input and the receiving attempt are tainted at rest, the part is fenced, and no hand-off, hand-back, resume, re-delivery, Retry, rows snapshot or new document version lowers it.
- Given any payload content, then the label and provenance columns equal values the store read from the journal and config ids.
- Given a receiving step or run, then its plan, tools, hosts, grants, folders, capabilities, Accounts and caps equal its own config's, and `table_write` on the sender's table is refused and audited.
- Given kill -9 between the sending commit and the receiving start, then after resume exactly one receiving input or run exists, and a second delivery attempt changes nothing.
- Given `agentic stop` on the sending run, then no pending delivery is delivered or started afterwards.
- Given the tree, then `just check` is green, `cargo xtask denylist` passes, and `golden_so_far` matches its moved snapshot.

## Design Notes

**Why the store, not the engine, fills provenance (C2).** The engine sends the hand-off declaration from the pinned plan: config ids that validate checked and `is_config_id` re-checks. Everything that identifies *what* crossed (run, attempt, seat, version, seq, taint) is read by the store inside the commit transaction, from rows the same transaction just wrote, and the label is re-derived by trigger. No path reads the model's output or the payload to build any column, so P2's crafted payload has nothing to reach.

**Why into-workflow uses a queued run (D8).** The delivery commits with the sender. `DeliverHandOff` turns it into one queued run under a UNIQUE `handoff_id`, so resume, the sending process and a retry all converge on one run. The queued run starts through 3.8's path, which pins and checks the *receiving* config at start. C3 then holds by construction, and E11 proves it by comparing plans.

**Golden example (a branch's prompt, F1, Q1 (a)):**

```
step:       <the branch instruction>
untrusted:  handoff:<team>/<workflow>/produce@1    <document-a v1 text, fenced>
```

## Verification

**Commands:**
- `cargo nextest run -p am-store --test handoff_store --test fanout_store --test stop_run`: S1–S18 fail before the code (red run logged), then pass; 3.11 and 3.14 stay green.
- `cargo nextest run -p am-config --test handoff_validate --test fanout_validate`: V1–V9 fail before and pass after.
- `cargo nextest run -p am-e2e --test handoff_cross_delivery --test handoff_cross_refusal --test handoff_cross_workflow --test handoff_cross_resume --test handoff_cross_stop --test taint_handoff_cross --test taint_handoff_provenance --test handoff_access --test golden_so_far --test fanout_stop --test resume_kill_transitions`: new tests fail before and pass after.
- `cargo nextest run -p am-app --test handoff_cli --test run_rows --test resume_cli --test stop_cli`: green.
- `cargo xtask check-deps`, `cargo xtask seam-guard`, `cargo xtask denylist`, `cargo xtask register`, and `agentic validate` over `templates/` and `fixtures/`: green.
- `just check`: green.

## Estimate

**Code: about 2,900 lines.**

| Area | Lines | Notes |
|---|---|---|
| am-store | ~950 | 0021 SQL ~180 (no rebuild); `handoff.rs` ~450; lib, documents and stop edits ~320 |
| am-engine | ~750 | input journaling, commit attach, refusal, deliver, resume |
| am-config | ~450 | V1–V9, D2 accepts pass, D11 cycle graph |
| am-app | ~420 | plan, receiving-run drive, resume, refusal, status |
| am-domain | ~50 | |
| fixtures, golden, sample, register | ~280 | |

**Tests: about 5,600 lines.**

| Area | Lines |
|---|---|
| store | ~1,400 |
| config | ~500 |
| e2e engine | ~2,000 |
| trust | ~1,000 |
| app CLI | ~550 |
| edits to existing tests | ~150 |

Under the owner's ~3,600-line split line. If the build passes it, the coder stops and the manager asks. The split ready to propose is 3.15a (into a step: config, store, delivery, taint, provenance, access, golden) and 3.15b (into a workflow: `DeliverHandOff`, queued start, origin, cycle, crash and stop for runs). It is not proposed now.

## REPLAN items (before tests; not edited here)

- **R1, AD-10/AD-27 (architect), only if Q1 (b).**
- **R2, AD-41 (architect), only if Q3 (b):** a hand-off into the Owner's seat needs no `accepts` entry.
- **R3, register (Sofia):**
  - DR-013 narrowed;
  - DR-177's 3.15 share and DR-246 closed with this commit;
  - the new entries listed in Tasks.

## Questions for the owner (answered below)

| # | Decision | Options | Recommendation |
|---|---|---|---|
| Q1 | **Security (AD-10/AD-27):** a document payload is never a `TrustedInput`, and the store refuses fenced data with taint clear. So every document hand-off taints its receiver, even from a clean producer. In F1, every branch, the fan-in, `report` and your Review of report-r1 are always tainted (untrusted warning and typed id). | (a) Keep AD-10 as written: document and rows payloads are always fenced and taint the reader. Only an `output` payload can arrive clean, and the clean-vs-tainted tests use `output`. (b) Amend AD-10: a document version written by `write_document` from an attempt whose committed taint is clear is a `TrustedInput` like that attempt's output (its text *is* that output). | **(a).** No AD change, and it fails safe. A clean F1 can come later by (b) if the warnings prove noisy. |
| Q2 | **Security (data crossing):** which rows a `rows:<table>` payload carries. | (a) Only the rows the sending attempt wrote, read at the commit's seq (bounded by its tool-call cap). (b) Every row of the table at that seq. (c) A declared query (AD-41 `[query]`), which needs a query grammar this story does not have. | **(a).** The least data crossing, and no new grammar. |
| Q3 | **Security / sample:** F1's `report → approve` hands to the Owner's seat (team `owner`), which accepts nothing, so validate over the sample would fail. | (a) Add `accepts: [d2/f1]` to the Owner team in the sample: explicit consent, no rule change. (b) Amend AD-41: a hand-off into a Human seat of the Owner needs no `accepts`. | **(a).** No exemption in the trust rules. |
| Q4 | **Money:** caps are not checked in epic 3. "Held under the receiving workflow's caps" can be proven now only as scope: the receiving run's reservations name its own run and workflow, its plan pins its own caps, and the sender's total is unchanged. | (a) Prove the scope now. Epic 4 story 2 enforces the receiving workflow's caps and AD-9's chain scope at each reservation (register entry, must close). (b) Build a minimal per-run cap check for hand-off runs now (epic 4 work inside this story). | **(a).** The same line as 3.14, and one cap check in one place. |
| Q5 | **Security (AD-15):** adding or widening a hand-off or an `accepts` entry is widening, but `is_widening` arrives in 4.17. Until then a hand edit that adds an `accepts` entry is applied unchecked, at the next run. | (a) Accept the interim risk, recorded in the register for 4.17 (as for `table:`, `document:` and gates). (b) Hold this story until 4.17. | **(a).** |
| Q6 | **Stop (your DR-246 answer):** when you stop a sending run whose hand-off already **started** a receiving run in another department. | (a) The receiving run keeps going (it is its own run with its own stop). Only pending deliveries and never-started receiving runs end with the stop. (b) The stop also cancels every started receiving run (the stop cascades down `parent_run`). | **(a).** A started run is another department's work under its own stop, and `agentic stop` on it stays available. |

## Owner answers (2026-12-02, verbatim)

"Approve 3.15 with Q1–Q6 as recommended. Q4: register item for 4.2 enforcement. Q5: add to 4.17's ticket that adding a hand-off target or an accepts: entry is widening. Q6: agentic stop lists receiving runs already started from that run. Build on Opus, at most two review rounds; split into 3.15a/b if code passes 3,600 lines."

Applied:
- **Q1 (a):** AD-10 unchanged; document and rows payloads are always fenced and taint the reader; only an `output` payload can arrive clean (T4, T5).
- **Q2 (a):** a `rows:` payload carries only the rows the sending attempt wrote, read at the commit's seq (S9, E5).
- **Q3 (a):** the sample's Owner team gains `accepts: [d2/f1]` (`templates/samples/company-a/company.yaml`; its expectations file `fixtures/templates/sample.json` follows). `reference-workload.md` is unchanged.
- **Q4 (a):** scope proven now (E10, E11); DR-257 (target 4.2, must close) for enforcement.
- **Q5 (a):** DR-258 records the interim risk; 4.17's ticket gains a dated clause and epic 4's Notes a Decision line (2026-12-02).
- **Q6 (a), with the owner's addition:** a started receiving run keeps going; `agentic stop` of the sending run lists, after its stop line, each receiving run already started from that run's hand-offs (`agentic: hand-off run <run-id> of workflow `<workflow>` was already started and keeps running; stop it with agentic stop`), built only from journal values (run id, workflow config id) through `Reader::started_hand_off_runs(run_id)`. Tests: E17 and C5 `agentic_stop_lists_receiving_runs_already_started_from_that_run`, and P4 `the_stop_list_is_built_from_engine_values_only`.

## Names the red-run tests compile against (build start, 2026-12-02; the build may add, not rename)

Plan change at build start (recorded in the Plan Change Log): the hand-off declarations are pinned with the run at `CreateRun`/`StartQueuedRun`/`StartQueuedBranchedRun` (table `run_hand_offs`), and the store writes the delivery itself on every success command of a declaring step (`SettleAndFinishStep`, `FinishStep` with `succeeded`, `SettleAndFinishDocumentStep`), so no finish literal changes and no success path can skip it (D6 tightened). `StepInput` and `RunRow` are unchanged; the delivery of a `handoff` input is found by the store from its label, and a run's origin through `Reader::run_origin`.

Department vocabulary rule: no test under `crates/` spells a sample id or a kebab-case file stem under `templates/` or `fixtures/`; tests read ids from files or use generic ids built in code.

- **am-store:**
  - `pub enum HandOffPayload { Output, Document { document_id: String, team: String }, Rows { table_id: String } }`.
  - `pub struct NewHandOff { pub from_step: String, pub from_team: String, pub to_teams: Vec<String>, pub to_workflow: String, pub to_step: Option<String>, pub payload: HandOffPayload }` (every id a config id, else refused with nothing written).
  - `WriteCommand::CreateRun { .., hand_offs: Vec<NewHandOff> }`, `StartQueuedRun { .., hand_offs }`, `StartQueuedBranchedRun { .., hand_offs }`: every existing literal gains `hand_offs: vec![]`. A declaration names a step of the run that is not a fan-out step, at most one per step.
  - On the success commit of an attempt of a declaring step (branch key empty), one `handoff_deliveries` row in the same transaction, status `pending`; for a step target `to_run` is the same run. Refused with nothing written (the success too): a `document` payload when the attempt wrote no version of that document, or the document's team is not the team on the attempt's ledger rows (DR-177); a `rows` payload when the attempt wrote no row of that table.
  - `WriteCommand::DeliverHandOff { delivery_id: String, run_id: String }` (System `engine` only): a `pending` workflow delivery whose sending run is not `cancelled` becomes `delivered` and one run `run_id` is created `queued` with `origin = "handoff"`, `parent_run`, `handoff_id`. A second send, or a delivered one, changes nothing (outcome `no change`). Refused: the receiving workflow is the sending run's or an ancestor's by `parent_run` (the delivery becomes `refused`, a Failure item on the sending run, audit `handoff.refused`), a step delivery, another actor.
  - `WriteCommand::RefuseHandOff { workflow: String, from_step: String, teams: Vec<String> }` (System `engine`): audit only, action `handoff.refused`, ids only.
  - `WriteCommand::RefuseDelivery { delivery_id: String, item_id: String }` (System `engine`): the queued receiving run `cancelled`, the delivery `refused`, one Failure item (`item_id`) on the receiving run naming the sending team and workflow, audit `handoff.refused`.
  - `StopRun` (unchanged shape): also every `pending` delivery of the run → `cancelled`, and every `queued` run whose `parent_run` is the run → `cancelled`.
  - `pub struct DeliveryRow { pub id: String, pub from_run: String, pub from_step_run: String, pub from_step: String, pub from_workflow: String, pub from_team: String, pub from_seat: String, pub payload_kind: String, pub payload_step_run: Option<String>, pub payload_document_version: Option<String>, pub payload_document: Option<String>, pub payload_table: Option<String>, pub snapshot_seq: Option<i64>, pub payload_version: i64, pub label: String, pub taint: Taint, pub to_teams: Vec<String>, pub to_workflow: String, pub to_step: Option<String>, pub to_run: Option<String>, pub status: String, pub created_at: String }`; `pub struct DeliveredRow { pub row_id: String, pub seq: i64 }`; `pub struct RunOrigin { pub origin: String, pub parent_run: Option<String>, pub handoff_id: Option<String> }`.
  - Readers: `Reader::deliveries_of_run(run_id) -> Vec<DeliveryRow>` (sent by it), `Reader::delivery(id) -> Option<DeliveryRow>`, `Reader::delivered_rows(delivery_id) -> Vec<DeliveredRow>`, `Reader::pending_hand_offs() -> Vec<DeliveryRow>` (pending workflow deliveries of every run), `Reader::run_origin(run_id) -> Option<RunOrigin>`, `Reader::started_hand_off_runs(run_id) -> Vec<RunRow>` (runs whose `parent_run` is it and that are not `queued`).
  - Step input kind `handoff` (label = the delivery's label). Audit actions `handoff.delivered` (at the commit), `handoff.started` (DeliverHandOff), `handoff.refused`, `handoff.cancelled`; ids, kinds, versions and taint only. `am_store::SCHEMA_VERSION == 21`.
- **am-config:** `Step.handoff: Option<HandOffDecl>`; `pub struct HandOffDecl { pub to_team: String, pub to_workflow: String, pub to_step: Option<String>, pub payload: PayloadDecl, pub review: bool, pub line: usize }`; `pub enum PayloadDecl { Output, Document(String), Rows(String) }`. `handoff` leaves `Step.run_graph`; `review` stays. Findings: the `to:` and `payload:` errors at their own line; the `accepts`, fan-out/gate/loop-back and cycle errors at the `handoff:` line. Messages name the ids involved; the accepts fix names `company.yaml`, the entry `<team>/<workflow>` and the team.
- **am-engine:** `RunPlan.hand_offs: Vec<HandOffPlan>`; `pub struct HandOffPlan { pub declared: am_store::NewHandOff, pub unaccepted: Vec<String> }`; `RunError::HandOffRefused { step: String, teams: Vec<String> }` (nothing but the one audit entry written); `am_engine::handoff::deliver_pending(store: &Store) -> Result<Vec<String>, StoreError>` (the run ids it queued, in delivery order). The receiving attempt's payload part: `output` → `TrustedInput::from_step_output(label, text, delivery taint)`; `document` → fenced text of the delivered version, input taint 1; `rows` → one `handoff` edge (no part) and 3.22 `row` inputs at each delivered row's seq.
- **am-app:** `agentic run` drives, after the sending run ends, the queued runs of each workflow it delivered to, printing `agentic: hand-off run <id> of workflow `<wf>` from run <sender>` before each; `agentic resume` delivers pending hand-offs first; `agentic status` prints `origin: hand-off from run <id>` under a hand-off run; `agentic stop` prints, for each run it stopped, `agentic: run <sender> had started hand-off run <id> of workflow `<wf>`` for each `Reader::started_hand_off_runs` row (Q6).

## Implementation Notes

### Red run (testers and manager, 2026-12-02; no `src/` file touched)

Tests written first from the plan's Tasks and the Names section by four testers (store, config, e2e engine and trust, app CLI), plus the golden copy moved by the manager (D12: `golden.json` keeps only `report.handoff` until 3.16; `workflow.yaml` regains `produce.handoff` and `consolidate.handoff`). New fixtures: `fixtures/projects/cross-teams/`, `fixtures/projects/cross-teams-cycle/`. One denylist hit in a test variable (`d2`) renamed by the manager; `cargo xtask denylist` clean (444 files).

- `cargo nextest run -p am-store --test handoff_store` → does not compile: `unresolved imports am_store::DeliveredRow, DeliveryRow, HandOffPayload, NewHandOff`; `variant WriteCommand::CreateRun has no field named hand_offs` (and `StartQueuedRun`); `no variant named DeliverHandOff / RefuseHandOff / RefuseDelivery`; `no method named run_origin / pending_hand_offs / deliveries_of_run / delivery / delivered_rows / started_hand_off_runs found for struct Reader` (36 errors, all missing API).
- `cargo nextest run -p am-config --test handoff_validate` → does not compile: `unresolved imports am_config::HandOffDecl, am_config::PayloadDecl`; `no field handoff on type am_config::Step` (11 errors).
- `cargo nextest run -p am-e2e --test handoff_cross_delivery --test handoff_cross_refusal --test handoff_cross_workflow --test handoff_cross_resume --test handoff_cross_stop --test taint_handoff_cross --test taint_handoff_provenance --test handoff_access` → none compiles: `struct RunPlan has no field named hand_offs` (8), `unresolved import am_store::HandOffPayload` (6), `unresolved import am_engine::run::HandOffPlan` (5), `cannot find handoff in am_engine` (2), `no variant named HandOffRefused found for enum RunError`, missing `Reader` methods.
- `cargo nextest run -p am-e2e --test golden_so_far` → does not compile: `struct RunPlan has no field named hand_offs`.
- `cargo nextest run -p am-app --test handoff_cli` → 9 run, 1 passed (`child_entry`, the child helper), 8 failed: validate prints `0 errors, 0 warnings` for the missing accepts entry and the cycle; every run refused with "step `make` of the workflow `outbound` declares `handoff`, which this version of `agentic run` cannot honour yet"; the sample's refusal names `produce`/`handoff`, not `review`.

Existing tests changed before the code (no assertion weakened):
- `hand_offs: vec![]` added to 45 `CreateRun`/`StartQueuedRun` literals in 32 test files and to the `RunPlan` literals in `crates/am-e2e/tests/engine/support/mod.rs` and `crates/am-engine/tests/{common/mod.rs, loop_caps.rs, run.rs, toolgate.rs}` (new required fields).
- `crates/am-app/tests/run_cli.rs` `a_step_this_version_cannot_honour_refuses_the_run_by_name` and `run_graph_keys_are_still_refused`: their `handoff` case (`to:` the step itself, a document payload on a step with none) becomes a config error under V3/V5, and `handoff` alone is no longer refused; the case is now a valid hand-off with `review:` inside, expecting the key `review`.
- `fixtures/templates/sample.json`: the Owner team's `accepts` follows the sample (Q3).
- `fixtures/golden/so-far/{golden.json, workflow.yaml}`: D12 (snapshot moves with the build).

### Build (manager, 2026-12-02; after the red-run entry above; no commit, no cargo clean, no new dependency)

- **am-store:** migration `0021_hand_offs.sql` (no rebuild: `run_hand_offs`, `handoff_deliveries`, `handoff_rows`, `runs.parent_run`/`handoff_id` with a UNIQUE partial index, `step_inputs.from_delivery`, and their triggers); `src/handoff.rs` (pin, `on_success`, `deliver`, `refuse_delivery`, `stop`, readers' row mapping); `lib.rs` (the three commands, `hand_offs` on the three run-creating commands, the success hook after every success command, the `handoff` input kind, a hand-off row read at its pinned image, six readers); `stop.rs` (DR-246).
- **am-config:** `HandOffDecl`/`PayloadDecl` on `Step`; `kinds.rs` parses the shape (V1, V2's form, V5, V7); `hand_offs.rs` checks targets, next step, other workflow, `accepts` and cycles once every file is read (V2–V4, V6, V8). `handoff` left `RUN_GRAPH_KEYS`; `review` stays.
- **am-engine:** `RunPlan.hand_offs`/`HandOffPlan`, `RunError::HandOffRefused` (one `handoff.refused` audit, no run); `hand_offs` pinned at `CreateRun`/`StartQueued*`; `Run::exec` delivers a workflow hand-off right after its success commit; `inputs_of` reads the delivery instead of the `next` input (output → `TrustedInput::from_step_output` with the committed taint; document → fenced version text; rows → a fenced edge part naming the rows by label, then 3.22 `row` parts at the pinned images); `handoff::deliver_pending`; `row_inputs::read_delivered`.
- **am-app:** `hand_offs_of` (receiving teams, unaccepted teams, document team = sending seat's team); `review:` inside a hand-off and a person's step as target still refused; `agentic run` drives the runs its hand-offs queued once the sender ended (`drive_hand_offs`), printing `agentic: hand-off run <id> of workflow `<wf>` from run <sender>`; the queued start re-checks `accepts` (`refuse_unaccepted` → `RefuseDelivery`); `agentic resume` delivers pending hand-offs before and after resuming; `agentic status` prints `origin: hand-off from run <id>`; `agentic stop` lists started hand-off runs (Q6).
- **Fixtures and docs:** `justfile` validates `fixtures/projects/cross-teams/`; golden copy and snapshot moved (D12, hand-edited from the actual run: branches, fan-in, report and their Drafts now tainted by the fenced document hand-off, Q1 (a)); register DR-013 narrowed, DR-177 (3.15 share) and DR-246 closed, DR-257 to DR-261 added; 4.17's ticket clause and epic 4's Decision line (Q5).

Code: about 2,330 net lines under `src/` and `migrations/` (am-store ~1,140, am-app ~365, am-config ~515, am-engine ~320). Tests: about 7,700 lines (new files and edits). Under the 3,600 split line; no 3.15a/b split.

### Existing tests changed after the red run (with reasons; no assertion on taint, provenance, access or money weakened)

- `crates/am-store/tests/handoff_store.rs` (tester's, S15): a cycle refusal is committed (delivery `refused`, Failure item, audit), so `DeliverHandOff` returns Ok there; the test expected an Err while also expecting the writes, which a rolled-back transaction cannot give. Unused helper `failure` removed (dead code); variable `d2` renamed (denylist).
- `crates/am-config/tests/handoff_validate.rs`: the empty `document:`/`rows:` payload cases are quoted (unquoted they are YAML mappings, a parse error before any check); the fixture loop skips a fixture named `*-cycle` (it is meant to fail, and C1/V8 assert it does).
- `crates/am-e2e/tests/engine/handoff_cross_delivery.rs` E4/E5 and `crates/am-app/tests/handoff_cli.rs` C3: a produced part's text is not journaled (AD-43, `prompt::input_record`), so the tests read it from the model's request instead; every journaled input must be a prompt part (the store's AD-27 check), so a rows hand-off's edge is a fenced part naming the rows by label, asserted to hold no row data.
- `crates/am-app/tests/handoff_cli.rs` C5/E8: a run waiting on a person keeps its row `running` (3.3); `teams_of` reads `company.yaml` through am-config (the config writer lays the file out differently); E11 compares the receiving run's Accounts with the manual run's instead of a fixed Account name.
- `crates/am-e2e/tests/golden/{golden_so_far.rs, support/mod.rs}`: `handoff` is a step field, not a run-graph key: the drift check compares it (line aside), a removed `handoff` carrying `review:` is refused naming `review` (or, put back alone into a copy without its target step, by the config check at its step), the planted "key left out" expects field `handoff`, the empty-hand-on plant also blanks fenced hand-ons, and a list shape that keeps a hand-off into a removed step is skipped (not loadable).
- `crates/am-engine/src/run.rs`, `crates/am-store/src/lib.rs`, `crates/am-server/src/inbox.rs` (their `#[cfg(test)]` modules): `hand_offs: vec![]` on `RunPlan`/`CreateRun` literals.

### Checks fixed at verification (2026-12-02)

- `cargo xtask check-deps`: (1) the row read site rule (one `row_snapshot` call, in `read_rows`): `row_inputs::read_delivered` now reads through `read_rows` with each row pinned to its delivered image, as a resumed read is pinned; (2) the AD-29 rule that the engine never names `document_version_text`: a document payload's text is read as its writing attempt's output (the sending attempt, which the store checked wrote that version; the Markdown is stored once there, 3.21), as any produced output is.
- `cargo xtask denylist`: a comment's decision id `D2` matched the team id; reworded.
- Existing tests: `crates/am-store/tests/{fanout_store.rs, question_answer.rs}` `SCHEMA_VERSION` 20 → 21 (migration 0021); `crates/am-config/tests/writer.rs` `values()` zeroes a hand-off's `line` before comparing, as it clears the price file's sha256 (a canonical emit moves lines by design).
- Flaky, not changed: `am-e2e::resume_attempt the_down_time_does_not_count_against_the_wall_clock` failed once under full-suite load ("about 2 s were left: 3.725s", a real wall-clock bound) and passed three times alone and in the next full run; unrelated to this story.

### Verification (2026-12-02)

- `just check` (fmt, clippy `-D warnings`, nextest 2653 passed / 8 skipped, doctests, check-deps, check-forbid, denylist, runtime-paths, fixed-hosts, seam-guard, register, `agentic validate` over templates and fixtures including `cross-teams`): green.
- The story's own targets: am-store `handoff_store` 19/19; am-config `handoff_validate` 10/10; am-e2e hand-off engine and trust targets 32/32; am-app `handoff_cli` 9/9; `golden_so_far` 14/14.
- Nothing committed; no dependency added; no `cargo clean`.

## Review Triage Log

### Round 1 (manager triage, 2026-12-02): fix list, tests first

Items 1–11 as sent by the manager (document payload text, runtime accepts check on queued starts, payload refusal in words, DR-177 not vacuous, rows carry only this attempt's writes, 0021 trigger defence, `drive_hand_offs` only the sender's children, `carries_row` scope, Q6 holder path through a Reader, nits, a register entry).

- **Item 1 — HELD, owner/architect question (not built):** reading a delivered version's own text in the engine needs a store reader of a version's Markdown called from am-engine. `cargo xtask check-deps` allows `document_version_text` only in am-store and `agentic gate`, citing AD-29 ("the engine never reads a write's Markdown"). A new reader with another name that reuses the same join would pass the name check but get around the rule's intent, so it was not built, as the manager asked. E4 stays as it is. Needed: an AD-29/AD-41 decision on whether the engine may read a delivered version's Markdown (and through which reader), or whether the payload is the producing attempt's output as built.
- **TODO — HELD for the owner (manager, 2026-12-02):** a sending step that re-runs (gate Return, loop-back, fan-in Retry) writes a second delivery (one per attempt) and, for a workflow hand-off, can start a second paid receiving run. Not built until the owner answers.

### Round 1 red run (manager, 2026-12-02; no `src/` file touched)

Tests written first:
- `crates/am-store/tests/handoff_store.rs`: S8/S9's refusal cases now expect the success to commit with a `refused` delivery, a Failure item and one `handoff.refused` (item 3); new tests `an_output_payload_with_no_text_is_refused_in_words_not_a_store_error`, `a_sending_attempt_with_no_seat_is_refused_in_words` (item 10), `a_document_whose_earlier_versions_are_another_teams_is_refused` (item 4), `a_rows_payload_carries_only_this_attempts_images` (item 5), `the_delivery_triggers_check_the_journal` and `a_handoff_edge_points_into_its_own_run_and_step` (item 6), `only_the_receiving_step_reads_a_delivered_rows_older_image` (item 8), `refuse_queued_run_cancels_it_with_a_failure_item_on_the_declaring_step` (item 2).
- `crates/am-e2e/tests/engine/handoff_cross_round1.rs` (new): item 2 (a hand-off run its receiving plan does not accept; one it accepts; a 3.8 queued run whose hand-off is no longer accepted) and item 3 (a rows hand-off with no rows fails in words; an unreadable delivered row is words). Support: `receiving()` sets `RunPlan.receiving`; full `RunPlan` literals in tests gain `receiving: Default::default()`.
- `crates/am-app/tests/handoff_cli.rs`: `agentic_run_starts_only_the_runs_its_own_hand_offs_queued` (item 7), `the_stop_list_is_read_through_a_reader_on_every_path` (item 9).

Command and failing output:
- `cargo nextest run -p am-store --test handoff_store` → does not compile: `error[E0599]: no variant named RefuseQueuedRun found for enum WriteCommand` (3).
- `cargo nextest run -p am-e2e --test handoff_cross_round1` → does not compile: `unresolved import am_engine::run::Receiving`, `struct RunPlan has no field named receiving`, `module row_inputs is private`.
- `cargo nextest run -p am-app --test handoff_cli` → does not compile: `cannot find function started_hand_off_lines in module am_app::run` (2).

### Round 1 fixes (manager, 2026-12-02; after the round 1 red run; no commit, no cargo clean, no new dependency)

- **Item 1:** HELD (above); nothing built, E4 unchanged.
- **Item 2:** `RunPlan.receiving` (`Receiving { team, accepts }`, from the pinned snapshot in am-app) and one `unaccepted()` check, made under `start_lock` in `run_on` (the run's own hand-offs: `RefuseHandOff`, `HandOffRefused`, no run) and in `start_queued` (incoming delivery not accepted: `RefuseDelivery`; own hand-off not accepted: new `RefuseQueuedRun`, which queues the steps, starts none, raises one Failure item on the declaring step and cancels the run). An empty `receiving` accepts nothing from another team (fails closed). am-app's `refuse_unaccepted` (the TOCTOU) is removed.
- **Item 3:** `handoff::on_success` never refuses the success: a payload that cannot be formed (`no_seat`, `no_output`, `no_version`, `team_mismatch`, `no_rows`) commits the success and records the delivery `refused` (fixed reason code, no payload, version 0) with one Failure item on the sending attempt and `handoff.refused`; the receiving step then fails before it starts, in words naming the refusal. An unreadable delivered row is words (`row_inputs` unit test; the module stays `pub(crate)`, check-deps).
- **Item 4:** the DR-177 check reads the team behind every version of the document (each writing attempt's reserved calls), not only this attempt's; register text restated to what is actually closed.
- **Item 5:** a rows payload names each row this attempt wrote at the last image this attempt wrote; trigger `handoff_rows_own_image`.
- **Item 6:** 0021 gains `handoff_deliveries_journal` (run, step, workflow, seat, taint ≥ the attempt's, a version the attempt wrote), rows `payload_version = snapshot_seq`, the handoff edge into its own run and step, `runs_origin_hand_off` tying `parent_run`, `workflow` and a workflow delivery; status moves only `pending → delivered | cancelled | refused` or `delivered → refused` (a workflow delivery's queued run refused); `delivered → cancelled` dropped (not used).
- **Item 7:** `drive_hand_offs` starts (and prints) a run only when the oldest queued run of its workflow is the sender's child (`next_queued`), in AD-19's order.
- **Item 8:** `carries_row` only for the receiving step (for a workflow delivery, the run's first step) and a pending or delivered delivery.
- **Item 9:** `am_app::run::started_hand_off_lines(&Reader, run)` builds the list on both stop paths through `Reader::open`; a reader error is printed on stderr.
- **Item 10:** test doc comment moved above `mod tests` in `row_inputs.rs`; the gate-target condition in am-app is a named `person` term; a NULL seat is refused (`no_seat`), stored NULL (read as empty).
- **Item 11:** DR-262 (a sender ending `waiting_human` leaves its child queued until resume or resolution; target 4.1).
- Existing tests changed: S8/S9 refusal expectations (item 3, above); `crates/am-e2e/tests/engine/support/{mod.rs, handoff.rs}` and the full `RunPlan` literals in `crates/am-engine/tests/` gain `receiving` (the receiving helper accepts the sender); the round-1 e2e test of an unreadable delivered row moved into `row_inputs`' unit tests (check-deps keeps the module `pub(crate)`).

Code now about 2,730 net lines (under 3,600); tests about 8,400.
- Verification (2026-12-02): `just check` green after round 1 (2668 tests passed, 8 skipped; check-deps, denylist, register, validate green).

### Owner answers on the held items (2026-12-02, verbatim)

- **A (AD-29):** "Amend AD-29 with the narrow exception, through Winston, in a documents-only PR merged first: only the hand-off input assembly may read a delivered version's text, enforced by check-deps; the engine passes it through unparsed, in a fenced untrusted slot that taints the reader; the 1 MiB limit applies."
- **B (re-runs):** "Re-runs: one receiving run per sending step, carrying the final successful attempt's version."

Applied (manager's build instructions): A — an am-store reader keyed by the delivery (`Reader::delivered_document_text`), whose one shipped caller outside am-store is the engine's `fn hand_off_input` (check-deps rule and test); unparsed text in the fenced `UntrustedData` slot, tainting the reader; over 1 MiB refused in words, never cut. The AD-29 amendment itself is the architect's documents-only PR (not edited here). B — at most one receiving run per (sending run, sending step); a later successful attempt supersedes a delivery still pending (and reaches the same receiving run while it is still queued); once that run started, the later attempt's delivery is refused (`already_started`) with a Failure item; into-step deliveries follow the same rule; enforced in the store by a partial unique index (one live delivery per sending step) and a trigger (one receiving run per sending step). The TODO on re-runs above is answered by B.

### Owner-answer red run (manager, 2026-12-02; the check-deps rule was drafted and reverted before this run, so no `src/` change stands before it)

- `cargo nextest run -p xtask --test check_deps -E 'test(the_delivered_version_reader)'` → FAIL: "a second call in the driver, outside the assembly: refused" (no rule yet).
- `cargo nextest run -p am-store --test handoff_store` → does not compile: `no method named delivered_document_text found for struct Reader` (2).
- `cargo nextest run -p am-e2e --test handoff_cross_owner` → 4 of 5 fail: `the_receiver_reads_the_saved_version_not_the_final_reply` (left: the reply, right: the saved version); `a_loop_back_…`, `a_gate_return_…` ("one receiving run": left 2, right 1); `a_re_run_after_the_receiving_run_started_makes_no_second_run` (left 2, right 1). The fan-in Retry test passes (a Retry re-runs branches, never the fan-in's attempt).
- `cargo nextest run -p am-e2e --test handoff_cross_delivery` → E4 fails: the receiver got the producer's reply, not its version.
- `cargo nextest run -p am-engine -E 'test(a_delivered_text_over_one_mib)'` → does not compile: `cannot find function delivered_text_within_limit` (a unit test in `run.rs`'s test module: a version over 1 MiB cannot be made through the store's own commands, which refuse it, so the engine's limit is shown on its function).

### Owner-answer build (manager, 2026-12-02; no commit, no cargo clean, no new dependency)

- **Tests-first note for the owner:** the check-deps rule in `xtask/src/deps.rs` was drafted before its test was written. It was reverted (`git checkout xtask/src/deps.rs`) and the new test was run red against the unchanged file (above) before the rule was put back, so no `src/` change stands ahead of the red run. Recorded here, not decided away.
- **A:** `Reader::delivered_document_text(delivery_id)` in `crates/am-store/src/documents.rs` (the version reader's join, from the delivery). `xtask/src/deps.rs` allows it outside am-store only as one method call inside the engine driver's `fn hand_off_input`; the test plants a second caller in the driver, another engine file and am-app, and each fails. `hand_off_input` reads it, refuses over `DOCUMENT_MAX_BYTES` (1 MiB) in words (`delivered_text_within_limit`, never cut), and passes the text unparsed as fenced `UntrustedData` with a tainted edge. E4 now uses a producer that saves version A and replies B; the receiver sees A only.
- **B:** migration 0021: status `superseded`, reason `already_started`, a partial unique index `handoff_deliveries_one_live (from_run, from_step) WHERE status IN ('pending','delivered')`, the moves `pending|delivered → superseded`, and in `runs_origin_hand_off` one receiving run per (sending run, sending step). `handoff::on_success`: once the payload is formed, an earlier live delivery is superseded. If it had made a receiving run that is still queued, the new delivery is delivered into that same run. If that run already started, this attempt's delivery is refused `already_started` with a Failure item. A payload refused for another reason leaves the earlier delivery live. The receiving run reads the delivery made into it last (`Reader::delivery_into_run`); the edge trigger, `input_delivery` and `carries_row` key a workflow delivery on `to_run`.
- Tests: store (supersede pending, reach the queued run, no second run after start, into-step superseded, the index and the trigger, the reader); e2e `handoff_cross_owner` (A; loop-back, gate Return and fan-in Retry each leave one receiving run with the last payload; a re-run after the start makes no second run and raises a Failure item); E4 changed as above; the check-deps test; the 1 MiB unit test.
- `just check` green: 2681 tests passed, 8 skipped.
Code now about 2,900 net lines (under 3,600); tests about 9,000.

### Round 2 (manager triage, 2026-12-02; final round): fix list, tests first

Items: (1) a re-run whose payload is refused also ends the earlier live delivery and refuses its still-queued child; (2) a re-run after the child its earlier delivery made was refused or cancelled is refused in words, and `deliver_from`/`deliver_pending` log errors and never leave a delivery pending for good; (3) a child a person stopped has its own reason, `receiver_cancelled`; (4) a re-pointed child's origin and the CLI name the delivery it reads, and the audit records the re-point; (5) the hand-off edge requires a pending or delivered delivery, into a child's first step only, and `input_delivery` follows; (6) nits: `payload_step_run` only on an output delivery, the journal trigger checks the declaration columns against `run_hand_offs`, and the dead match in the rows branch goes.

### Round 2 red run (manager, 2026-12-02; no `src/` file touched)

- `cargo nextest run -p am-store --test handoff_store` → 39 run, 6 failed: `a_refused_re_run_payload_ends_the_earlier_delivery_and_its_queued_child`, `a_refused_re_run_payload_supersedes_an_earlier_into_step_delivery`, `a_re_run_after_its_child_was_refused_is_refused_in_words`, `a_re_run_after_a_person_stopped_its_child_is_refused_receiver_cancelled`, `a_re_pointed_child_names_the_delivery_it_reads`, `a_handoff_edge_into_a_child_is_its_first_steps_and_live_only`.
- `cargo nextest run -p am-e2e --test handoff_cross_owner -E 'test(a_re_run_whose_payload)'` → FAIL: the run `succeeded` (the receiver read attempt 1's rows), want `failed` with refused words.
- `cargo nextest run -p am-app --test handoff_cli -E 'test(agentic_run_drives)'` → FAIL: the status line does not name the delivery the run reads (C3's expectation changed for item 4).

### Round 2 fixes (manager, 2026-12-02; final round; no commit, no cargo clean, no new dependency)

- **Item 1:** `refuse_at_commit` with a payload reason (`no_seat`, `no_output`, `no_version`, `team_mismatch`, `no_rows`) ends the earlier attempt's live delivery: superseded when it is pending or into a step, or refused with its still-queued child cancelled when it made a run. No receiver reads an earlier attempt's payload after a later success, and the receiving step fails before it starts, in words saying the hand-off was refused.
- **Items 2 and 3:** `made_run_refusal`: once an earlier delivery of the sending step made a run, a later attempt starts none. The reason is `receiver_refused` (the run was refused), `receiver_cancelled` (a person stopped it) or `already_started`, each with its own words and a Failure item. `deliver()` checks the same before it inserts a run and commits the refusal (`refuse_pending`: pending → refused, with the reason and a Failure item). `deliver_from` and `deliver_pending` log a store error with `tracing::warn!` and no longer drop it. The store commits every refusal it knows of, so only a store error can leave a delivery pending, and `agentic resume` delivers it again. A dedicated store-level fallback for a refused pending delivery was not added, because it collided with S16's rule that a pending delivery cannot be refused by `RefuseDelivery`.
- **Item 4:** `Reader::run_origin` gives the delivery the run reads (the one delivered into it last). `agentic status` prints `origin: hand-off from run <id>, delivery <id>`. The `handoff.delivered` entry carries `reached_run` on a re-point.
- **Item 5:** the edge trigger and `input_delivery` accept only a pending or delivered delivery, and for a workflow delivery only the child's first step.
- **Item 6:** `payload_step_run` is accepted only on an output delivery. The journal trigger checks `from_team`, the payload columns and `to_*` against `run_hand_offs`. The dead match in the rows branch is gone.
- **Tests changed:** C3's origin line expectation (item 4). New: six store tests, one e2e test (`a_re_run_whose_payload_is_refused_leaves_the_receiver_nothing_to_read`).
- `just check` is green: 2688 tests passed, 8 skipped. Status set to built.
Code now about 3072 net lines.
