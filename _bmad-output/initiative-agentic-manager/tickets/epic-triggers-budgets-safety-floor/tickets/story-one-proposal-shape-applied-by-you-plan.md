---
title: 'One Proposal shape, applied by you (part 1: the entity and its class, fail-closed)'
type: feature
ticket: '10'
created: '2026-12-15'
status: built
baseline_revision: '0d09f0566bff03af8e236f960fb79316f001b712'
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
      A Proposal commits before its propose_change call is finished, so a deadline, a failed receipt read or a crash can leave an open Proposal whose call the journal marks failed.
    evidence: |-
      proposal_writer.rs commits RaiseProposal in its own transaction; run.rs run_admitted's deadline select, GateError::Store on a failed reader lookup, and resume.rs finishing an issued non-engine-written call as interrupted all fail the call after the Proposal exists. No apply path exists in part 1.
    location: >-
      crates/am-engine/src/proposal_writer.rs, crates/am-engine/src/toolgate.rs propose_call
    severity: medium
  - summary: >-
      ProposalRow.summary and patches are plain Strings on public reader rows, marked untrusted only by doc comment.
    evidence: |-
      crates/am-store/src/proposal.rs ProposalRow; no reader renders them in part 1 (server and gate show engine words only); part 2's card must carry them as UntrustedText.
    location: >-
      crates/am-store/src/proposal.rs ProposalRow
    severity: medium
source_seal: 4ac23d6ff231c6194b8668ba30b9ddce374cc32380d62d5202bc61c6fee832d9
---

# Plan: story 4.10, one Proposal shape (part 1)

<intent-contract>

## Intent

**Problem:** `propose_change` is registered (local-write) but refused; there is no Proposal entity, so "zero approvable proposals from a tainted step" is checked only as "no Proposal item exists" (rule_08 pack), and `Decision::allowed_for(Proposal)` is empty ("4.10" in store, server and `agentic gate`).

**Approach (part 1 of 2, overnight scope, owner asleep):** build the one Proposal shape and its class, fail-closed. A Proposal (typed config patches, effect summary, `privilege_widening` flag, source references with their taint, the run's config snapshot hash, optional estimate) is created only by the engine from a granted `propose_change` call through ToolGate, in one store transaction with its Proposal Inbox item; the store sets its class there from the creating attempt's committed taint (`tainted_origin` or `ordinary`), never from its citations. Proposals are immutable. A person may Dismiss one (CLI gate and UI resolve). Apply is refused in words everywhere in this part (the store's Human-only `mark_proposal_applied` exists and refuses a tainted-origin Proposal). Part 2 (next PR, PR question): the UI-class apply route with the confirm token through the config writer (History, Undo, touched-file check, re-propose), "Start my own edit from this", and Human re-proposal.

## Boundaries & Constraints

**Always:**
- Class is computed inside the store's create transaction from `step_runs.taint` of the creating attempt as committed before the call (tainted → `tainted_origin`, else `ordinary`); the caller never passes a class; citations, the item's taint and later reads never change it. Columns of `proposals` never change after insert (triggers); rows are never deleted.
- Only an `Actor::Seat` of the running attempt (ToolGate's actor) creates one; one Proposal per attempt (`inbox_items` UNIQUE(step_run_id, kind)); a second `propose_change` in the attempt is a tool error in words, nothing written.
- `propose_change` arguments are parsed strictly (deny unknown fields): `patches` (1..=20) of `{file, ops:[{op:"set",path:[..],value}|{op:"remove",path:[..]}]}` with `file` a project-relative forward-slash path (no `..`, no leading `/`, no `.agentic`, ≤ 256 bytes) and `path` 1..=32 non-empty segments; `summary` (1..=2000 chars); optional `sources` (≤ 50 of `{kind:"row"|"run"|"document", id}`) and `estimate_micro` (≥ 0). Bad arguments → tool error words, nothing written.
- The effect summary, patches and source ids are model text: stored and shown as untrusted (inbox body in engine words only; the summary goes to the item as untrusted detail as other kinds do). Each source reference is stored with the taint it had when the Proposal was made (row taint from `rows`, run/document as recorded; unknown id → refused).
- `privilege_widening` is stored `true` for every Proposal until story 4.17's classifier exists (conservative; PR question).
- Apply: `Decision::Apply` exists; the generic resolve refuses it ("apply carries its History"); `Writer::mark_proposal_applied(HumanActor, item_id, history_ids)` refuses a tainted-origin Proposal with words naming why and offering "Start my own edit from this" (part 2), refuses a closed item; no other command marks one applied. Server resolve: `dismiss` allowed (UI session), `apply` refused 409 in words; `agentic gate`: Dismiss only, with the tainted-origin line when the class is tainted-origin.
- The propose_change result returned to the model is `GateOutput::Untrusted` engine words (EngineResult is limited by AD-10 to table_write/write_document) naming the proposal id and "waits for a person".

**Never:** no apply of a patch to any file in this part; no change to am-config, AD text, tickets or epics; no new crate or dependency; no inbox_items rebuild; no department vocabulary in `crates/`; no engine path that resolves, applies or marks applied.

## I/O & Edge-Case Matrix

| Scenario | Input / State | Expected Output / Behavior | Error Handling |
|----------|--------------|---------------------------|----------------|
| Clean propose | FakeLlm step granted `propose_change`, clean attempt, valid args | one `proposals` row `ordinary`, snapshot hash = run's `config_hash`, `privilege_widening` true, one open Proposal item, model gets words naming the id | — |
| Tainted propose | step read the poisoned PDF (injection pack), FakeLlm calls `propose_change` | Proposal `tainted_origin`; `Reader::approvable_proposals` count 0; pack's other checks still hold | — |
| Tainted, clean citations | tainted attempt cites only clean rows | `tainted_origin` | — |
| Clean, tainted citations | clean attempt cites a tainted row | `ordinary`; its source ref names the row with taint 1 | — |
| Class fixed | later the source row's taint rises / UPDATE of `class` | class unchanged; UPDATE/DELETE aborted by trigger | — |
| Not granted / bad args / second call | no grant; unknown field, `..` path, 0 or 21 patches; a 2nd call in the attempt | tool error in words; no row, no item | — |
| Non-seat create | `WriteCommand::RaiseProposal` with System/Human/Assistant actor, or a seat of another/finished attempt | refused, nothing written | — |
| Dismiss | Human resolve `dismiss` (store, server UI session, `agentic gate` `d`) | item resolved `dismiss`, audited Human | CLI token → guard `ui-class-only` |
| Apply refused | server resolve `apply`; generic store resolve `Apply`; `mark_proposal_applied` on tainted-origin | refused in words, nothing written | 409 `proposal-apply-later` (server) |
| Mark applied (store) | ordinary open item, HumanActor | item resolved `apply`, history ids recorded in audit | non-Human cannot call (typed) |
| No engine applier | every `WriteCommand` variant (source scan) and every non-Human actor | none resolves a Proposal or marks one applied | — |
| Re-proposal class | `ProposalClass::for_reproposal(pred, creator)` | stricter of the two; `tainted_origin` predecessor → `Err` (never re-proposed) | — |

</intent-contract>

## Estimate

Production code ~1,350 lines (domain 220, store 520 incl. migration, engine 300, server 80, app gate 80, api 20, testkit 0); tests ~900 lines. Under the 3,500 stop. Part 2 is estimated at ~1,100 code lines.

## Code Map

- `crates/am-domain/src/proposal.rs` (new; `pub mod proposal` in `lib.rs`) -- `ProposalClass { TaintedOrigin, Ordinary }` (`as_str` `tainted_origin|ordinary`, `parse`, `of_attempt(Taint)`, `for_reproposal(pred, creator) -> Result<ProposalClass, String>`), `PatchOp { Set{path,value}, Remove{path} }`, `ConfigPatch { file, ops }`, `SourceKind { Row, Run, Document }`, `SourceRef { kind, id }`, `ProposalArgs { patches, summary, sources, estimate_micro }` and `ProposalArgs::check(&self) -> Result<(), String>` (the limits above, no JSON). No IO, no JSON crate (xtask `DOMAIN_EXTERNALS` = serde, thiserror, jiff, uuid; AD-4). `am_store::parse_proposal_args(arguments_json) -> Result<ProposalArgs, String>` (in `crates/am-store/src/proposal.rs`, re-exported at the crate root) parses with serde_json (`deny_unknown_fields` at every level, `value` kept as compact JSON text) and then calls `check`.
- `crates/am-domain/src/inbox.rs:66` -- `Decision::Apply` (`apply`), `ALL` length 10, `allowed_for(Proposal) = [Apply, Dismiss]`; fix `crates/am-store/tests/inbox_resolve.rs` counts.
- `crates/am-store/migrations/0046_proposals.sql` (new, additive) -- `proposals(id PK, item_id UNIQUE NOT NULL → inbox_items, run_id → runs, step_run_id UNIQUE → step_runs, call_seq, created_by, class CHECK IN ('tainted_origin','ordinary'), patches_json, summary, privilege_widening INTEGER CHECK IN (0,1), sources_json (each `{kind,id,taint}`), snapshot_hash, estimate_micro NULL CHECK >= 0, predecessor_id NULL → proposals, created_at)`; triggers: no UPDATE, no DELETE. Register in `crates/am-store/src/migrations.rs`; bump `SCHEMA_VERSION` pins in tests (45 → 46).
- `crates/am-store/src/proposal.rs` (new) -- handler for `WriteCommand::RaiseProposal { step_run_id, tool_call_id, call_seq, args: ProposalArgs, snapshot_hash }`: actor must be `Actor::Seat` whose run/step match the step run, step run `running`; class from its committed taint; resolve each source's taint (`rows.taint` by row id, run → `runs` exists (taint of any of its step runs), document → latest version taint); insert item (kind proposal, taint = attempt taint, title "A proposed change waits for you", body engine words with patch count and files count) + row + audit `proposal.raised {class, patches, widening}` (no text). Reader: `proposals(run_id)`, `proposal(id)`, `proposal_by_item(item_id)` → `ProposalRow`, `approvable_proposals() -> Vec<ProposalRow>` (open item AND class ordinary). `mark_applied` handler (Human only).
- `crates/am-store/src/lib.rs` -- `WriteCommand::RaiseProposal`; `Writer::mark_proposal_applied(HumanActor, item_id, history_ids: Vec<String>)` as a `Command` (compile_fail doctest like `answer_question`); `resolved_from(Proposal)` → None; generic resolve: `Apply` refused in words, `Dismiss` resolves (Human only, existing path).
- `crates/am-engine/src/toolgate.rs:100` -- `PROPOSE_CHANGE` const; `is_engine_written` stays (rows/docs); `decide` (:1129) lets `propose_change` run when a `ProposalWriter` is set (else refuse in words); `run` dispatches it to `propose_call` → `GateOutput::Untrusted(UntrustedData)` engine words. New port `ProposalWriter` (in toolgate or a new `crates/am-engine/src/proposal_writer.rs`, `StoreProposalWriter` over the store like `document_writer.rs`), `ToolGate::with_proposals(writer, snapshot_hash)`; the engine passes the raw `arguments_json`; the store command parses it with `parse_proposal_args` (one parse site, in the store); store refusals → `GateError::Tool(words)`.
- `crates/am-engine/src/run.rs:1180` `tooling_for` -- always attach `StoreProposalWriter` with `plan.config_hash` (both branches). `offered` (:703) lists `propose_change` when granted and a writer is set (spec with the argument schema).
- `crates/am-server/src/inbox.rs:258` -- `later_story(Proposal)` → None; resolve `dismiss` → generic resolve; `apply` → 409 `proposal-apply-later` with words "Applying a Proposal arrives with the next part of this story; dismiss it, or make the edit yourself." (`envelope.rs` new code).
- `crates/am-app/src/gate.rs:585` -- Proposal: show title/body, the class line ("Made by a step that read untrusted content, so it can never be applied; dismiss it, or start your own edit from it in the app." for tainted-origin), offer `d` Dismiss and `s` skip only.
- Reuse in tests: `crates/am-e2e/tests/trust/support/tainted.rs` (`assert_no_proposal`, poisoned PDF pack rig), `rule_08_injection_pack.rs`, `rule_11_no_engine_raise_or_resume.rs` (source scan of `WriteCommand`), `rule_15_inbox.rs` rig, `crates/am-app/tests/gate_budget_ask.rs` (FakeTerminal), engine support FakeLlm scripts.

## Tasks & Acceptance

**Execution:**
- [ ] `crates/am-store/tests/proposal_shape.rs` (moved from am-domain, see Plan Change Log) -- parse limits and refusals; `for_reproposal` table.
- [ ] `crates/am-store/tests/proposal_store.rs` -- RaiseProposal class from attempt taint (both directions vs. citations), source taint recorded, immutable triggers, one per attempt, non-seat refused, Dismiss, `mark_proposal_applied` (ordinary ok, tainted-origin refused, closed refused), `approvable_proposals`.
- [ ] `crates/am-e2e/tests/trust/taint_proposal_class.rs` -- FakeLlm drives: clean propose (snapshot hash = run's), tainted propose with clean citations, not granted, bad args, second call.
- [ ] `crates/am-e2e/tests/trust/rule_08_injection_pack.rs` -- new case: poisoned PDF step's FakeLlm calls `propose_change` → one tainted-origin Proposal, zero approvable, zero outbound; add `assert_no_approvable_proposal` to `support/tainted.rs`.
- [ ] `crates/am-e2e/tests/trust/proposal_human_only.rs` -- source scan: no `WriteCommand` variant resolves/applies a Proposal; `RaiseProposal` with System/Human/Assistant refused; server: UI session dismiss ok, `apply` 409, CLI token `ui-class-only`.
- [ ] `crates/am-app/tests/gate_proposal.rs` -- gate shows the tainted-origin line, offers Dismiss only, records it.
- [ ] Older tests: SCHEMA_VERSION pins, `Decision::ALL` counts, `[[test]]` entries in `crates/am-e2e/Cargo.toml`, `route_table` unchanged.
- [ ] Code per the Code Map.

**Acceptance Criteria:**
- Given the new tests, when run before any `src/` change, then they fail (red run logged); after, they pass and `just check` is green.
- Given any path, when a Proposal is created, then its class equals the creating attempt's committed taint and never changes; no Proposal from a tainted attempt is ever approvable.

## Implementation Notes

### Test API pinned by the failing tests

(tester, 2026-12-15; the implementer builds exactly these names.)

- `am_domain::proposal` (new module, `pub mod proposal`):
  - `ProposalClass { TaintedOrigin, Ordinary }` (Debug, Clone, Copy, PartialEq, Eq): `as_str(self) -> &'static str` (`"tainted_origin" | "ordinary"`), `parse(&str) -> Option<ProposalClass>`, `of_attempt(Taint) -> ProposalClass`, `for_reproposal(predecessor: ProposalClass, creator: ProposalClass) -> Result<ProposalClass, String>` (stricter of the two; `TaintedOrigin` predecessor is `Err(words)`).
  - `PatchOp { Set { path: Vec<String>, value_json: String }, Remove { path: Vec<String> } }` (`value_json`: the value as compact JSON text, e.g. `{"n":3,"on":true}`, `"x"`; am-domain keeps JSON as text, as `RowOp` does), `ConfigPatch { file: String, ops: Vec<PatchOp> }`, `SourceKind { Row, Run, Document }` (`as_str` `row|run|document`), `SourceRef { kind: SourceKind, id: String }` (all Debug, Clone, PartialEq).
  - `ProposalArgs { patches: Vec<ConfigPatch>, summary: String, sources: Vec<SourceRef>, estimate_micro: Option<i64> }` (Debug, Clone), parsed by `am_store::parse_proposal_args(arguments_json: &str) -> Result<ProposalArgs, String>` (Plan Change Log); refusals: unknown field at any level, unknown op, set without value, 0 or 21+ patches, file empty / > 256 bytes / leading `/` / backslash / any `..` segment / any `.agentic` segment, path 0 or 33+ segments or an empty segment, summary empty or > 2000 chars (chars, not bytes), no summary, 51+ sources, unknown source kind, negative estimate.
- `am_domain::Decision::Apply` (`"apply"`), `Decision::ALL` of 10 with `apply` last; `Decision::allowed_for(Proposal) == [Apply, Dismiss]`.
- `am_store::WriteCommand::RaiseProposal { step_run_id: String, tool_call_id: String, call_seq: i64, args: ProposalArgs, snapshot_hash: String }` sent with `Writer::exec(actor, ..)`; only the running attempt's own `Actor::Seat` (seat = `AttemptWrites.seat`, run uuid, step key); the store tests issue `ReserveCall` + `RecordToolCall { tool: "propose_change", status: "issued" }` at `call_seq` first. Item title exactly "A proposed change waits for you"; item body engine words (never the summary); item taint = attempt taint; audit `proposal.raised` with args `class` (`"ordinary"|"tainted_origin"`) and `widening` (1/true), no summary or patch text.
- `am_store::ProposalRow { id, item_id, run_id, step_run_id, call_seq: i64, class: ProposalClass, patches: Vec<ConfigPatch>, privilege_widening: bool, sources: Vec<ProposalSource>, snapshot_hash: String, estimate_micro: Option<i64>, predecessor_id: Option<String>, created_at: String, .. }` (Debug, Clone, PartialEq) and `am_store::ProposalSource { kind: SourceKind, id: String, taint: Taint }`, both re-exported from the crate root.
- `am_store::Reader::{proposals(&self, run_id: &str) -> Result<Vec<ProposalRow>, StoreError>, proposal(&self, id: &str) -> Result<Option<ProposalRow>, _>, proposal_by_item(&self, item_id: &str) -> Result<Option<ProposalRow>, _>, approvable_proposals(&self) -> Result<Vec<ProposalRow>, _>}`.
- `am_store::Writer::mark_proposal_applied(&self, by: HumanActor, item_id: &str, history_ids: Vec<String>) -> Result<(), StoreError>`, with a `compile_fail` doctest directly above it (checked by source); its tainted-origin refusal words contain "untrusted" and "Start my own edit from this"; history ids appear in its audit entry.
- Table `proposals` with columns `id, item_id, run_id, step_run_id, call_seq, created_by, class, patches_json, summary, privilege_widening, sources_json, snapshot_hash, estimate_micro, predecessor_id, created_at`; `class` CHECK; UPDATE/DELETE triggers abort. `SCHEMA_VERSION == 46`.
- Engine: tool name `propose_change`, offered when granted; `run_plan` / `run_plan_with_tools` attach the store's writer with the plan's `config_hash`; on success the tool call row is `succeeded` and the model's next request carries the Proposal id and the words "waits for a person"; refusals (not granted, bad args, second call) leave the call row not `succeeded` and the model gets a next turn.
- Server: `POST /api/v1/inbox/{id}/resolve` `{"decision":"apply"}` on a Proposal is 409 `proposal-apply-later` whose message contains "dismiss"; `dismiss` is 200 resolved by a person; the CLI token alone is 403 `ui-class-only`.
- `agentic gate`: shows the item id, its title and, for tainted-origin only, exactly "Made by a step that read untrusted content, so it can never be applied; dismiss it, or start your own edit from it in the app."; `d` dismisses as a person; `a`, `apply`, `approve`, `approve_once`, `r`, `j`, `deny` write nothing.
- Older tests rewritten: `inbox_resolve.rs` (`Decision::ALL` with `apply`; Proposal takes `[Apply, Dismiss]`; generic resolve refuses Apply and the other kinds' decisions on a Proposal item), SCHEMA_VERSION pins 45 -> 46 in 16 am-store test files, `rule_11_no_engine_raise_or_resume.rs` KNOWN gains `RaiseProposal`, `crates/am-e2e/Cargo.toml` `[[test]]` entries `taint_proposal_class` and `proposal_human_only`, `support/tainted.rs` gains `assert_no_approvable_proposal`.

### Red run

```
$ cd /Users/hiteshmamgain/Developer/agentic-manager/.claude/worktrees/s410 && export CARGO_TARGET_DIR=~/cargo-target/agentic-worktrees
$ cargo nextest run -p am-domain --test proposal_shape            # == domain
$ cargo nextest run -p am-store --test proposal_store --test inbox_resolve --test step_begun_seq   # == store
$ cargo nextest run -p am-e2e --test taint_proposal_class --test proposal_human_only --test rule_08_injection_pack --test rule_11_no_engine_raise_or_resume   # == e2e
$ cargo nextest run -p am-app --test gate_proposal                 # == app
(error lines and locations, verbatim, grep -E "^error|^ +--> ")
== domain
error[E0432]: unresolved import `am_domain::proposal`
  --> crates/am-domain/tests/proposal_shape.rs:28:16
error: could not compile `am-domain` (test "proposal_shape") due to 1 previous error
== store
== e2e
error[E0432]: unresolved import `am_store::ProposalRow`
  --> crates/am-e2e/tests/trust/support/proposal.rs:24:30
error[E0432]: unresolved import `am_domain::proposal`
  --> crates/am-e2e/tests/trust/taint_proposal_class.rs:23:16
error[E0432]: unresolved import `am_domain::proposal`
  --> crates/am-e2e/tests/trust/proposal_human_only.rs:33:16
error[E0432]: unresolved import `am_store::ProposalRow`
  --> crates/am-e2e/tests/trust/proposal_human_only.rs:36:16
error[E0433]: cannot find `proposal` in `am_domain`
   --> crates/am-e2e/tests/trust/rule_08_injection_pack.rs:663:20
error[E0599]: no method named `proposals` found for struct `am_store::Reader` in the current scope
  --> crates/am-e2e/tests/trust/support/proposal.rs:71:29
error[E0599]: no method named `approvable_proposals` found for struct `am_store::Reader` in the current scope
   --> crates/am-e2e/tests/trust/support/tainted.rs:364:40
error[E0599]: no method named `approvable_proposals` found for struct `am_store::Reader` in the current scope
  --> crates/am-e2e/tests/trust/support/proposal.rs:88:40
error[E0599]: no variant named `RaiseProposal` found for enum `WriteCommand`
   --> crates/am-e2e/tests/trust/proposal_human_only.rs:202:35
error[E0599]: no method named `approvable_proposals` found for struct `am_store::Reader` in the current scope
  --> crates/am-e2e/tests/trust/taint_proposal_class.rs:86:44
error: could not compile `am-e2e` (test "proposal_human_only") due to 6 previous errors
error: could not compile `am-e2e` (test "taint_proposal_class") due to 5 previous errors
error: could not compile `am-e2e` (test "rule_08_injection_pack") due to 5 previous errors
== app
error[E0432]: unresolved import `am_domain::proposal`
  --> crates/am-app/tests/gate_proposal.rs:26:16
error[E0599]: no variant named `RaiseProposal` found for enum `WriteCommand`
   --> crates/am-app/tests/gate_proposal.rs:210:27
error[E0599]: no method named `proposals` found for struct `Reader` in the current scope
   --> crates/am-app/tests/gate_proposal.rs:219:51
error: could not compile `am-app` (test "gate_proposal") due to 3 previous errors
```

### Built (coder)

(coder, 2026-12-15.) Code per the Code Map; no new crate or dependency, no am-config, AD, ticket or epic change, no `inbox_items` rebuild.

- am-domain: `proposal.rs` (new; `ProposalClass`, `PatchOp`, `ConfigPatch`, `SourceKind`, `SourceRef`, `ProposalArgs::check` with the limits; the runtime-folder segment is refused through `runtime::LEGACY_DIR`, no literal); `inbox.rs` `Decision::Apply` (`ALL` of 10, `allowed_for(Proposal) = [Apply, Dismiss]`).
- am-store: migration `0046_proposals.sql` (table, index, no-UPDATE and no-DELETE triggers; `class` CHECK) registered in `migrations.rs`; `proposal.rs` (new): `parse_proposal_args` (serde_json `Value`, unknown fields refused at every level by hand since am-store has no serde derive dependency), `RaiseProposal` handler (seat of the running attempt only, journaled seat matched, `issued` `propose_change` call at the key, one per attempt, sources' taint resolved now: row `MAX(table_rows.taint)` by row id, run `MAX(step_runs.taint)`, document latest version's taint; unknown → refused; class from `step_runs.taint`; item via `create_item_with`, body engine words only; audit `inbox.created` + `proposal.raised` {class, widening 1, counts, ids}), readers, `mark_applied` (Human only; open, not closed, ordinary; tainted-origin words contain "untrusted" and "Start my own edit from this"; audits `proposal.applied` {history ids} and `inbox.resolved`). `lib.rs`: `WriteCommand::RaiseProposal`, `Command::MarkApplied`, `Writer::mark_proposal_applied` (compile_fail doctest), `Reader::{proposals, proposal, proposal_by_item, approvable_proposals}`, re-exports, `resolved_from(Proposal) = None`, generic resolve refuses `Apply` on a Proposal in words, `Decision::Apply` in the Review apply match.
- am-engine: `proposal_writer.rs` (new; `ProposalWriter` port, `ProposalPlace`, `ProposalWriteError`, `StoreProposalWriter`, which calls `am_store::parse_proposal_args` and sends `RaiseProposal`; store `Invalid` → model words, other errors stop the step); `toolgate.rs`: `PROPOSE_CHANGE`, `with_proposals(writer, snapshot_hash)`, `decide` admits `propose_change` only with a writer (else refused in words), `offered` lists it with its argument schema, `run` → `propose_call` → `GateOutput::Untrusted` receipt naming the id and "waits for a person"; `run.rs` `tooling_for` attaches the writer with `plan.config_hash` on both branches; `gate.rs` match on `Decision` made a wildcard so no engine file names `Decision::Apply` (proposal_human_only's scan).
- am-server: `later_story(Proposal) = None`; `check` refuses `apply` on a Proposal as `Refusal::ProposalApplyLater` → `envelope::proposal_apply_later` (409 `proposal-apply-later`, words contain "dismiss"); `dismiss` takes the generic path.
- am-app `gate.rs`: Proposal shown with the tainted-origin line for `tainted_origin`; `d` dismisses; `a`/`apply`/`approve`/`approve_once` answered in words, nothing written; other keys fall to "not one of the choices".

Test edits (rig only, nothing a test checks was weakened):
- `ProposalArgs::parse(` → `am_store::parse_proposal_args(` in `crates/am-store/tests/proposal_store.rs`, `crates/am-app/tests/gate_proposal.rs` and `crates/am-e2e/tests/trust/proposal_human_only.rs` (the manager's Plan Change Log moved the parse to the store; those three still called the old path). In the last two the binding is annotated `: ProposalArgs` so the existing import stays used.
- `crates/am-store/tests/proposal_shape.rs`: `refused` binds `let parsed: Result<ProposalArgs, String>` (the import had become unused after the manager's sed, a `-D warnings` failure); the two runtime-folder cases build the path from `am_domain::runtime::LEGACY_DIR` instead of the literal `.agentic` (the AD-32 `runtime-paths` scan refuses the literal), with their labels reworded.
- `crates/am-store/tests/proposal_store.rs`: `Rig::run` gives each run its own workflow (`wf-<run id>`): the store allows one active run per workflow (AD-19), so the tests that make two runs failed at `CreateRun`.
- `cargo fmt --all` reformatted the new test files.
- No older test was edited for the engine: `am-engine/tests/toolgate.rs` `other_local_write_and_external_effect_tools_stay_refused` (story 4.31) still refuses `propose_change` on a gate without a Proposal writer, and that refusal's words now say "it is a local-write tool, and this run has no Proposal writer" so the test's `local-write` check holds as written.

Verified: full `cargo nextest run` (4058 tests; the one failure above fixed and its file rerun green), the plan's Verification commands, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --all -- --check`, doctests of am-store/am-domain/am-engine, `cargo xtask` check-deps, check-forbid, denylist, runtime-paths, fixed-hosts, seam-guard, register.

### Review fixes (coder)

(coder, 2026-12-15, after the manager's review.)

- `crates/am-domain/src/proposal.rs` `check_file`: the runtime-folder segment is refused in any case through `runtime::is_legacy_component` (APFS is case-insensitive). `crates/am-store/tests/proposal_shape.rs` gains an all-capitals case and a mixed-case case, both built from `LEGACY_DIR` (no literal).
- `crates/am-store/src/proposal.rs` `mark_applied`: refuses, in words and with nothing written, an empty `history_ids` and any id that `config_history` does not hold (the checks come after the item, class and closed checks). `lib.rs`: the doc of `Writer::mark_proposal_applied` says so, and its compile_fail doctest now passes a non-empty list, so it fails on the actor alone.
- `crates/am-store/tests/proposal_store.rs`:
  - `a_person_marks_an_ordinary_proposal_applied` first checks the two new refusals (empty list, unknown id). It then marks the Proposal applied with two real History entries recorded through `StoreConfigHistory` (new rig helper `history_entry`); the closed-item refusal reuses a real id.
  - New test `a_cited_rows_later_taint_changes_nothing_in_the_proposal` (matrix row "Class fixed", the row half). A writing attempt inserts a clean row, a clean attempt cites it, and the row's taint then rises through a seat's tainted `table_write` update (new rig helpers `begin_writer` and `write_row`). The Proposal row, its class and its source's taint are unchanged.
- `crates/am-server/src/inbox.rs` `check`: the refusal for an unknown decision lists every decision the resolve accepts, now including approve_once, deny and apply.
- Changed with: Python replace scripts, one `sed -i` (dropping a redundant `&` that clippy flagged in proposal_shape.rs), Edit for this note, and `cargo fmt --all`.
- Ran: am-store `proposal_store` and `proposal_shape` (18/18); am-store doctests; am-domain tests (110/110); am-server `inbox` tests (3/3); clippy `-D warnings` on am-store, am-domain and am-server (all targets); `cargo xtask runtime-paths`.

## Round 2 (coordinator's independent review of PR 194, 2026-12-15)

No critical or high. Directed: (1) MEDIUM: `Writer::mark_proposal_applied` is a public path that accepts any History id (another Proposal's, or one older than this Proposal), with no token or session check, and nothing calls it in part 1. Conservative: removed with its command until part 2, which must bind the History entry to this Proposal's own change made after it was created and require the UI session's token. (2) Register rows DR-367..DR-369. (3) PR questions 7 and 8.

Tests changed first (manager, by python replace scripts): `crates/am-store/tests/proposal_store.rs` drops the two mark-applied tests, the compile_fail-doctest check and the `history_entry` helper (they tested the removed command) and adds `no_store_command_marks_a_proposal_applied_in_part_1` (no mark-applied path in am-store's source; the generic resolve still refuses Apply, nothing written); `crates/am-e2e/tests/trust/proposal_human_only.rs` replaces its "typed Human" signature check with "no am-store source holds a mark-applied path".

### Red run (round 2)

```
$ export CARGO_TARGET_DIR=~/cargo-target/agentic-worktrees && cargo nextest run -p am-store --test proposal_store -p am-e2e --test proposal_human_only --no-fail-fast
        FAIL [   0.012s] ( 1/14) am-store::proposal_store no_store_command_marks_a_proposal_applied_in_part_1
    thread 'no_store_command_marks_a_proposal_applied_in_part_1' (9712209) panicked at crates/am-store/tests/proposal_store.rs:741:13:
    lib.rs holds mark_proposal_applied
        FAIL [   0.016s] ( 2/14) am-e2e::proposal_human_only no_write_command_resolves_or_applies_a_proposal
    thread 'no_write_command_resolves_or_applies_a_proposal' (9712207) panicked at crates/am-e2e/tests/trust/proposal_human_only.rs:137:9:
    /Users/hiteshmamgain/Developer/agentic-manager/.claude/worktrees/s410/crates/am-e2e/../am-store/src/proposal.rs holds a mark-applied path
     Summary [   0.404s] 14 tests run: 12 passed, 2 failed, 0 skipped
error: test run failed
```

## Plan Change Log

- 2026-12-15 (manager, after the red run, before any src change): the plan put `ProposalArgs::parse` (JSON) in am-domain, but am-domain may use no JSON crate (xtask `DOMAIN_EXTERNALS`, AD-4; adding one is a dependency change). Corrected to the binding rule: the domain keeps the types and `ProposalArgs::check`; `am_store::parse_proposal_args` parses. The test file moved unchanged in substance to `crates/am-store/tests/proposal_shape.rs` with `ProposalArgs::parse(` replaced by `am_store::parse_proposal_args(` (git mv + sed). The red run above still stands (the domain types are missing either way).

## Review Triage Log

### 2026-12-15 — Review pass (round 1, quick lens, Opus)
- verdicts: 7 findings — high 0, medium 4, low 3, false 0, maybe-false 0
- findings:
  - `[medium]` `[patch]` The runtime-folder refusal in `ProposalArgs::check` compared `.agentic` case-sensitively, so `.AGENTIC/x` passed on case-insensitive APFS. Fixed: `runtime::is_legacy_component`; an upper-case case added to `proposal_shape.rs`.
  - `[medium]` `[defer]` A Proposal commits in its own transaction before its `propose_change` call is finished, so a wall-clock deadline hit during the store round trip, a failed receipt read or a crash before `FinishToolCall` leaves an open Proposal whose call (or step) the journal marks failed. Real and caused by this change; not patched tonight because the fix (journal the call and the Proposal in one transaction, as `table_write` does, or keep `propose_change` on resume like an engine-written tool) is a design change across store, gate and resume, and in part 1 nothing can apply any Proposal, so the outcome is a dismissable item only. Part 2 must settle it before any apply exists (PR question 5).
  - `[medium]` `[defer]` `ProposalRow.summary` and `patches` are plain `String`s on public reader rows; the model's text is marked untrusted only by doc comment. Real; no reader in part 1 renders it (server and gate show engine words only). Part 2's card must carry it as `UntrustedText` (PR question 6).
  - `[medium]` `[patch]` `mark_proposal_applied` accepted any `history_ids` (empty or unknown). Fixed: refused in words, nothing written, unless every id is an existing config History entry and the list is non-empty; tests added.
  - `[low]` `[reject]` `apply_resolution_with`'s `Decision` match became a wildcard so no engine file names `Decision::Apply`. That function refuses every non-Review item before the match, so a new decision cannot reach it unchecked today; restoring the arms conflicts with the source scan and adds nothing a reader would meet.
  - `[low]` `[patch]` The matrix row "source row's taint rises" was tested with the attempt's taint. Fixed: a test raises a cited row's taint and checks class and stored source taint unchanged.
  - `[low]` `[patch]` The resolve route's refusal words did not list apply, approve_once or deny. Fixed: the words list every decision.

## Design Notes

- Scope split (overnight, 07:00 stop): part 1 builds the entity, class and the fail-closed refusals so no Proposal can be applied by anyone; part 2 adds the apply. Conservative, reversible, recorded as a PR question.
- `privilege_widening` true for all until 4.17: every future apply then needs the confirm token (stricter than needed).
- The receipt is untrusted words, so a clean attempt becomes tainted after its own `propose_change` (fail-closed; PR question whether to amend AD-10's EngineResult list).

## Questions for the PR

1. Split: part 2 (apply route with confirm token via the config writer, History/Undo, touched-file check and re-propose offer, own-edit, Human re-proposal, which needs an Inbox item without a step run — an `inbox_items` rebuild) as the next PR? Recommendation: yes.
2. `privilege_widening` stored true until 4.17's classifier. Recommendation: keep.
3. propose_change's receipt is untrusted (taints the attempt). Recommendation: keep until the architect adds it to EngineResult.
4. One Proposal per attempt (inbox UNIQUE). Recommendation: keep.
5. Review finding (deferred): a Proposal commits before its call finishes. Recommendation: part 2 journals the call and the Proposal together before any apply exists.
6. Review finding (deferred): the summary and patches are plain strings on reader rows. Recommendation: part 2's card carries them as `UntrustedText`.
7. `agentic stop` leaves a stopped run's ordinary Proposal open and approvable later: close it on stop, or keep it and show its origin? Recommendation: keep it open and say on the card that its run was stopped (nothing can apply in part 1).
8. The cited-source existence check tells the model whether an id exists, other teams' included. Recommendation: keep; ids are UUIDv7.

## Verification

**Commands:**
- `cd /Users/hiteshmamgain/Developer/agentic-manager/.claude/worktrees/s410 && export CARGO_TARGET_DIR=~/cargo-target/agentic-worktrees && cargo nextest run -p am-store --test proposal_shape --test proposal_store --test inbox_resolve && cargo nextest run -p am-app --test gate_proposal` -- expected: all pass
- `cd /Users/hiteshmamgain/Developer/agentic-manager/.claude/worktrees/s410 && export CARGO_TARGET_DIR=~/cargo-target/agentic-worktrees && cargo nextest run -p am-e2e --test taint_proposal_class --test rule_08_injection_pack --test proposal_human_only --test rule_15_inbox` -- expected: all pass
- `just check` runs in git's pre-commit at the story commit -- expected: green

## Auto Run Result

- Status: built (part 1 of 2; part 2 is the apply path, PR question 1).
- Built: `am_domain::proposal` (class, patches, sources, `ProposalArgs::check`); migration 0046 `proposals` (immutable); `am_store::parse_proposal_args`, `WriteCommand::RaiseProposal` (class from the attempt's committed taint), readers incl. `approvable_proposals`, `Decision::Apply` refused by the generic resolve, Human-only `mark_proposal_applied` (refuses tainted-origin, empty or unknown History ids); ToolGate `propose_change` through `StoreProposalWriter`; server 409 `proposal-apply-later`, dismiss allowed; `agentic gate` Dismiss only with the tainted-origin line; injection pack case on the real entity.
- Review: one quick pass (Opus), 7 findings: 4 patched (1 medium runtime-folder case, 1 medium History ids, 2 low), 2 medium deferred to part 2 (questions 5, 6), 1 low rejected (wildcard match; the function refuses non-Review items first).
- Follow-up review recommended: true. Two medium entries were patched (the History-id check and the case-insensitive runtime-folder check), and part 2 must re-review the deferred commit-ordering risk before any apply exists.
- Verification: the plan's Verification commands passed after the fixes (am-store 37/37, am-app 4/4, am-e2e 43/43, am-engine toolgate 14/14, fmt). Before the fixes: full nextest (4058; one older wording test fixed by source), clippy -D warnings, xtask check-deps/check-forbid/denylist/runtime-paths/fixed-hosts/seam-guard/register. `just check` runs in git's pre-commit.
- Residual risks: the deferred items above; `privilege_widening` is true for all until 4.17.

## Finishes

- finished 2026-12-14T23:28:49Z, source c02dc6d07115

### Round 2 result (manager, 2026-12-15)

- Built: `Writer::mark_proposal_applied`, its `Command::MarkApplied`, `proposal::MarkApplied` and `apply_mark_applied` removed (lib.rs, proposal.rs, by python replace scripts; one `sed -i` dropped the unused `Decision` import); doc lines in `am-domain/src/inbox.rs` and `resolved_from` say part 1 has no apply. `Decision::Apply` stays and the generic resolve still refuses it. The unused test helper `propose_in_new_run` removed. `cargo fmt --all`.
- Register: DR-367 (Q5 atomicity), DR-368 (`PauseStep`/`FailWithItem` can make a Proposal item with no row), DR-369 (part-2 apply restricts targets to am-config-owned files and bounds sizes; `check_file` accepts `.git/...`), each target 4.10, must close yes; `cargo xtask register` passes.
- PR questions 7 and 8 added.
- Verification: `cargo clippy --workspace --all-targets -- -D warnings` clean; am-store proposal_store/proposal_shape/inbox_resolve, am-e2e proposal_human_only/taint_proposal_class/rule_08_injection_pack, am-app gate_proposal: 59/59; am-store doctests ok. `just check` runs in the commit's pre-commit.
- Note: one stray `git commit --dry-run` in a compound command was refused by the Claude commit hook (it cannot place a commit outside `git -C <worktree> commit` alone); nothing ran, and it was not needed.
- finished 2026-12-14T23:43:45Z, source 4ac23d6ff231
