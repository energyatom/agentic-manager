---
title: 'Seats save documents with write_document'
type: feature
ticket: 20
created: '2026-12-01'
status: built
baseline_revision: 'abb2bad'
after: [18, 21]
route: full
route_source: auto
risk: high
review: thorough
review_source: 'owner, 2026-12-01: plan on Opus; two Opus reviews, correctness and adversarial security'
lenses_ran: [correctness, adversarial-security]
review_loop_iteration: 2
followup_review_recommended: false
context:
  - '{project-root}/docs/owner-standing-rules.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/architecture-agentic-manager/architecture-agentic-manager.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-workflow-engine-cli/epic-workflow-engine-cli.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-workflow-engine-cli/tickets/story-table-write-through-toolgate-plan.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-workflow-engine-cli/tickets/story-document-versions-and-draft-items-plan.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-workflow-engine-cli/tickets/story-crash-resume-after-kill-9-plan.md'
warnings:
  - 'Q3 changed by the owner later on 2026-12-01 (PR #68 held): write_document is granted only by the new Write documents capability (AD-46), not by tools:. Sections Boundaries, Decisions D10, matrix rows 1, 12, 29-33, Code Map, Tasks, Verification and Estimate are revised for it.'
  - 'Plans to the owner''s instruction of 2026-12-01, which answers the ticket''s `unknown` against the ticket''s own text and AD-10/AD-11/AD-29 as written: the REPLAN items below (ticket and AD restatements) must land, owner-approved, before any src/ change.'
deferred: []
---

<intent-contract>

## Intent

**Owner's instruction (2026-12-01, verbatim):** "Plan 3.20 on Opus and stop for my approval before tests: write_document must go through ToolGate only, carry the step's taint onto the document version, raise a Draft that only a person can dismiss, and return an engine-built result like table_write."

**Problem:** `write_document` is a built-in local-write tool (AD-11) that the role templates, the Company A sample (five steps) and stories 3.13 and 4.9 call, but no story builds it: ToolGate refuses it by class (story 3.23, `toolgate.rs` `decide`), so a document step can version only its final message (story 3.21). The ticket also left open (its `unknown`; arch Open Questions 2026-11-24 (2)) whether a successful call's result taints its step; if it did, story 3.13's golden F1 baseline would be tainted from `produce` on, and its tainted-row variant would no longer differ from the baseline.

**Approach:** Build `write_document` exactly as `table_write` was built in 3.23:
- am-tools' `WriteDocument` (a `DocumentTool`) builds the spec from the step's declared document and checks a call's arguments (the document id, then story 3.21's document check on the Markdown);
- ToolGate is the only path: it admits the call (grant, class, the step's `document:`, the call's `document` naming it), writes through a new `DocumentWriter` port (am-domain; implemented by am-engine over a new store command), and builds the success result itself as an `EngineResult` from engine values only (the declared document id, the call's sequence and a fixed status word; never the Markdown, an argument or model text), which does not taint and never clears taint; every error result stays `UntrustedData` and taints;
- the store keeps the validated Markdown once, on the call's committed record (`document_writes`, keyed by step run and call sequence, AD-8); the step's finishing transaction (3.21's `SettleAndFinishDocumentStep`) makes the attempt's one version from its last successful write by call sequence (the writer chooses it, not the engine), or from the final message when there was none; the version references that record, copies nothing, and carries the attempt's taint as committed at the finish; its one Draft item is 3.21's, dismissed only by a person;
- a kill -9 resumes from the writer's committed record (3.9's rule for `table_write`, extended).

The Company A sample declares `document:` on its five calling steps and `table: table-t1` on f1 `produce`. The grant comes only from AD-46's new **Write documents** capability (`write_documents`, off by default, Built-in only; owner, 2026-12-01, Q3 as changed): its one row in am-domain's fixed capability table expands to `write_document`, so the existing generic `tools:` path no longer grants it, and every sample seat and role template that lists the tool switches the capability on.

## Boundaries & Constraints

**Always:**
- **One tool path (AD-11):** every `write_document` call goes through `ToolGate::admit`, then the journal (`RecordToolCall` `issued`), then `ToolGate::run`. Nothing else writes a document draft for a seat.
- **One caller of the port:** `DocumentWriter::record_document` (the port method) is called only in `crates/am-engine/src/toolgate.rs`; the store command `apply_document_write` is named in shipped code only in `crates/am-store/src/` and `crates/am-engine/src/document_writer.rs`; `EngineResult::document_written` is called only in `toolgate.rs`; the Markdown readers stand only in am-store and `crates/am-app/src/gate.rs`; enforced by `cargo xtask check-deps` (whole files, aliases and globs refused, as 3.23).
- **Offered only where it may write (AD-29, AD-46):** a step is offered `write_document` only when it declares `document:` and its seat's `grants` hold `write_document`; the spec's `document` property is an enum of that one id.
- **One permission path (AD-46, owner Q3 as changed 2026-12-01):** `write_document` enters a seat's `grants` only through the capability expansion (`capability::expand`) of Write documents (`write_documents`), never by naming it in `tools:`. With the capability off (the default) the tool is absent and a call is refused and audited; a seat that names it in `tools:` with the capability off fails `agentic validate` ("tool 'write_document' needs the write_documents capability, which is off", kinds.rs's existing capability-tool error); with it on, naming it in `tools:` is allowed and adds nothing. Switching it on is widening, classified by 4.17's `is_widening` like every capability switch.
- **The binding, in every step, tainted or clean (AD-29, AD-10 (b)):** a call writes only the step's declared document. A call whose `document` is text naming another id, a call from a step that declares none, and a call from a seat not granted the tool are refused by ToolGate and audited `toolgate.refused` with the call's taint, worded from config ids only; the step fails (3.3's rule, as for `table_write`). The store checks the document again against the attempt's journaled `writes_document`.
- **Document check inside the call (AD-29):** one pure check in am-domain (not empty after trimming, no NUL, at most 1 MiB), used by the tool, the engine and the writer; a failing call is an `UntrustedData` error result in words naming the rule, never quoting the text, and writes nothing.
- **Results (owner, 2026-12-01; AD-10 as it must be amended):** a successful call's result is an `EngineResult` labelled `tool:write_document` whose text holds only the declared document id (a config id from the plan), the call's sequence (an engine number) and fixed words in code. It does not taint and never clears taint. Every error result, and every refusal the model is shown, stays `UntrustedData` and taints from the next call.
- **Rebuilt, never parsed (AD-8, AD-10):** a resume rebuilds the result from the store's data-free receipt of the write (`document_write_receipt`), never from journal text, tool output or the Markdown.
- **Idempotency (AD-8 as amended):** a write is keyed by (step run, call sequence); a key that holds this write again (same tool call id, actor, document) writes nothing and answers the first write; anything else at the key is refused.
- **The version (AD-29, AD-35, AD-43; 3.21):** made only in the step's finishing transaction; one per succeeded attempt; it holds no text and references exactly one journal text (the call's record, or the attempt's output when it made no successful call); the step's output stays its final message; the version's taint is the attempt's committed taint at the finish (store-enforced by 0012's trigger), never the write's taint at call time.
- **Draft (owner Q8 of 3.6; 3.21):** one Draft per version, words the engine's, never blocking the run, dismissed only through 3.4's Human-only resolve path.
- **Writer commands with an explicit Actor (AD-6, AD-24):** the write is committed as the attempt's own `Actor::Seat`; the store refuses any other.
- **Audit (AD-25):** `document.written` holds ids, the call sequence, the byte count and the taint; never the Markdown and no hash of it. `document.versioned` gains its source (`call` with the call sequence, or `output`).
- **State machine (AD-8):** no new state or edge.
- **Tests first:** FakeLlm and FakeClock only; the red run logged before any `src/` change; one squash commit on Opus; stop and report if the code passes about 4,000 lines.

**Never:**
- No second tool path; no grant outside the seat's `grants`; no grant of `write_document` from `tools:`, a template, a role or `document:` alone; no `ToolRunner` in shipped code.
- No Markdown, argument, document text, hash of either or model-chosen string in an `EngineResult`, an audit entry, a refusal or a Draft's words.
- No engine read of a write's Markdown: the writer alone selects the version's source.
- No change to `draft_message`, `propose_change`, `workspace_write`, `write_file`, `remember` or `ask_seat`: they stay refused by class (3.23) or untouched; `EngineResult` grows by exactly one constructor.
- No change to 3.9's journal entry limit (1 MiB) or its owner condition (c) (see Questions, Q2).
- No document input, `document:` hand-off delivery or lineage walk (3.15, 3.17); no fan-out document step (3.14); no rendering (epic 6).
- No department vocabulary in `crates/`; the sample's ids appear only in `templates/` and `fixtures/`.
- No edit of the ticket, the epic, the architecture or the register in this story (REPLAN items below).

</intent-contract>

## Decisions this plan takes (engineering, stated; owner may overrule)

| # | Point | Decision | Why |
|---|---|---|---|
| D1 | What the `EngineResult` holds | The declared document id, the call sequence, and fixed words: "Saved this attempt's draft of document `<id>` (call `<seq>`). When the step succeeds, its last saved draft becomes the document's next version." No version number, no byte count. | The version number does not exist at call time (it is given at the finish, and another run may take it first, 3.21's `StaleVersion`), so stating one would be false. The owner's list was "document id, version or call sequence"; the call sequence is the engine's own and true. A byte count is allowed by AD-10 ("counts of what that write held") but is model-controlled length; the smallest set is chosen. |
| D2 | Version taint: at call time or at the finish | **At the finish.** A clean write followed, in the same attempt, by anything that taints the attempt (an untrusted tool result, an error result) gives a version with taint 1, even with no later write. | AD-29 already says "the version carries the step run's taint as committed at the finish", and 0012's trigger enforces `step_runs.taint <= version.taint`. Taint is per attempt and only rises (AD-10). After taint the model chose to keep, not overwrite, that draft, and chose the moment to finish: a decision made under attacker influence. Marking it clean would let a tainted attempt publish a "clean" artefact. Cost: a false positive only. |
| D3 | Where the Markdown lives | Once, on the write's committed record: new table `document_writes` (tool_call_id, step_run_id, call_seq, document_id, markdown, bytes, taint, created_at), append-only. The version gets a nullable `source_call_seq` naming it (NULL: the attempt's output, 3.21). | AD-29: "references ... the committed record of that one call (step run, call sequence), and copies neither"; "a resume takes the call's text from its record under AD-8's key". The model's arguments also sit in 3.9's `turn_replies.tool_calls_json`, as every tool call's do (`table_write` data included), so this follows 3.23's precedent; the version itself copies nothing. Flagged for the architect (REPLAN R6), not the owner. |
| D4 | Who picks the version's source | The writer, in `SettleAndFinishDocumentStep`'s transaction: the attempt's `document_writes` row with the highest call sequence, else the output with 3.21's check. The engine only asks the data-free `has_document_write(step_run)` to know whether to skip its own check of the final message. | The engine never reads a write's Markdown, so nothing it sends a model can hold it; resume needs no state. |
| D5 | Refusals at the gate | As `table_write` (3.23 R6): only a `document` that is text naming another id is refused at admission (step fails); a missing `document`, a non-string, a missing or non-string `markdown`, or arguments that are no JSON object go to the tool, which words them as an untrusted error result. | Same rule, same tests, same words shape; a model typo is not a security event. |
| D6 | Migration 0017 | Additive, plus one `DROP TRIGGER` and `CREATE TRIGGER` of `tool_calls_engine_result_needs_its_write` (0010) to admit `write_document` with its `document_writes` record and label `tool:write_document`. | The old trigger forbids every engine result but `table_write`; no data is rewritten (AD-7 forward-only holds). First trigger replacement in the series: reviewers check the new body is a strict superset for `table_write`. |
| D7 | ToolGate wiring | A builder, `ToolGate::with_documents(writer, tool)`, keeps `shipped` and `over` signatures; a gate with no document writer refuses `write_document` in words. `StepTools` gains `document: Option<String>`. | 13 constructor sites and 8 `StepTools` literals; the builder touches only the shipped plan and the new tests. |
| D8 | The tool's `markdown` value | The JSON-decoded string, checked and stored as that same value. A repeated key in the arguments is not refused. | Unlike `table_write`'s raw `data` text, the checked value and the stored value are one Rust `String`, so a repeated key cannot split them. |
| D10 | Templates under the capability grant (owner Q3 as changed; AD-46 as amended) | Every sample seat and role template that lists `write_document` (sample d1-head, d2-head, d1-e1, d1-e2, d1-e3; roles Head, Coordinator, Analyst, Writer, Specialist, Researcher) adds `write_documents: { on: true }` and keeps `write_document` in `tools:`, as the samples keep `web_search` beside Web search; `fixtures/projects/valid/seats/beta.md` the same. The capability is Built-in only, so no `provider`. | No seat gains or loses the tool (the architect's choice of a new capability over Tables or Folder access); the listing stays legal and readable, and validate errors on any seat that keeps the listing without the switch. |
| D9 | The document check's home | Moved to am-domain (`am_domain::documents::document_fault`), returning a fault kind; am-store's `markdown_refusal` keeps its 3.21 words over it; the tool words it as "the call's `markdown`". | am-tools depends only on am-domain; one check, three callers (AD-29: "the final-message version's document check"). |

## I/O & Edge-Case Matrix

| # | Scenario | Input / State | Expected Output / Behavior | Error Handling |
|---|----------|--------------|---------------------------|----------------|
| 1 | Offered | Step declares `document: D`; its seat has Write documents on | The request offers `write_document` (schema: `document` enum `[D]`, `markdown` string, both required). A step with no `document:`, or a seat with Write documents off, is offered none. With `table: T` too, both tools are offered | — |
| 2 | Write, clean step | FakeLlm: `write_document {document: D, markdown: M}` | Call journaled `issued`, then `succeeded`, result kind `engine`, label `tool:write_document`, in the record's transaction; one `document_writes` row (call seq, D, M, bytes, taint 0); `document.written` audited with no M; the model's next request holds `Part::EngineResult` (D, the call seq, fixed words); the attempt stays clean | — |
| 3 | Finish after a write | Row 2, then a final message F | One version of D: `source_call_seq` = the call's, `bytes` = len(M), taint 0; `document_versions` and the Draft hold no text; M stored once (in `document_writes`); step output = F; one Draft whose `agentic gate` text shows M | — |
| 4 | Two writes | M1 then M2 in one attempt | One version, source = call 2, text M2 | — |
| 5 | Empty final message after a write | Row 2, then F = "" | The attempt succeeds; output ""; version from the call | — |
| 6 | Valid final message after a write | Row 2, then F a valid document | Version from the call (M), not F; output F | — |
| 7 | No call | Document step, no `write_document` call | 3.21 unchanged: version from F with 3.21's check and words | 3.21's Failure item |
| 8 | Bad Markdown | M empty, whitespace only, or holding NUL (`\u0000`) | Error result in words naming the rule, never quoting M; call `failed`, `untrusted`; no record, no version from it; the attempt tainted from its next call | Tool error, step goes on |
| 9 | Over 1 MiB (see Q2) | M of 1 MiB + 1 byte | The tool turn's journaled reply passes 3.9's 1 MiB entry limit, so the step fails in 3.9's words before any tool runs: no record, no version. The tool's own 1 MiB check (unit-tested through `prepare` and ToolGate) stays the backstop | Step fails (Q2) |
| 10 | Another document id | `document: E` (E ≠ D), clean and tainted | ToolGate refuses; call `refused`; `toolgate.refused` audited (Seat actor, taint 0 or 1), words name D only, never E; the step fails; nothing written | Refused |
| 11 | No document declared | A granted seat's step without `document:` calls it | Refused "step `<key>` declares no document, so it writes none"; audited; it was never offered | Refused |
| 12 | Not granted | Seat with Write documents off (the default), whether or not its `tools:` names `write_document` | Never offered; a call refused "not granted" and audited, clean and tainted | Refused |
| 13 | Malformed arguments | No `document`; `document` not a string; no `markdown`; `markdown` not a string; not a JSON object | Admitted; the tool's error result in words from config ids only; untrusted; nothing written | Tool error |
| 14 | Tainted step writes | An untrusted plan input, then a write | Result is still an `EngineResult`; the attempt stays tainted; record taint 1; version taint 1; Draft taint 1 | — |
| 15 | Clean write, tainted later (D2) | Clean write M; then an untrusted tool result (or an error result); no further write; finish | Version source = M's call, taint 1; Draft taint 1 | — |
| 16 | Attempt fails after a write | Write, then the step fails (iteration cap) | No version, no Draft; the record stays, naming the failed attempt | — |
| 17 | Next attempt (loop-back) | A later step loops back to D's step once; attempt 2 writes M2 | Version 1 from attempt 1, version 2 from attempt 2 (call of attempt 2) | — |
| 18 | Idempotent key (engine half) | The port's `record_document` twice with one key and one write | One record; both answers equal; the same key with another tool call id, actor or document is refused, nothing written | — |
| 19 | Store backstop | Command from a non-Seat or another seat; attempt not `running`; the call at the key not an `issued` `write_document` with this id; a document other than the attempt's `writes_document`; Markdown failing the check; raw SQL insert of a mismatched document; update or delete of a record | Each refused in words, nothing written; triggers abort the raw forms | Refused |
| 20 | Version source integrity | `SettleAndFinishDocumentStep` for an attempt with writes | The writer picks the highest call seq; a raw insert whose `source_call_seq` names no record of this step run and document, or not its newest, is aborted by trigger | Refused |
| 21 | Kill -9 between `issued` and the record | 3.9's hold inside the write | Resume leaves the call issued and writes it once at its place from the journaled reply's arguments; one record; one version holding M | — |
| 22 | Kill -9 after the record, before the finish | Hold after the record's commit | Resume rebuilds the `EngineResult` from `document_write_receipt` (equal to the original), re-sends the in-flight turn once; exactly one version holding M | — |
| 23 | Two kills mid write | As 21, killed twice | One record, one version | — |
| 24 | Engine values only (canaries) | Canaries in M, in an unknown argument key, in the `document` value of an admitted call's sibling key, in the provider's tool-call id | No canary in the `EngineResult` text or label, its journal row, the receipt, the rebuilt result, any audit entry or any later request part other than the model's own replayed `Part::ToolCall`; the result text equals the result for a canary-free call at the same sequence | — |
| 25 | Only ToolGate (check-deps) | Planted files: `record_document` called outside `toolgate.rs`; `EngineResult::document_written` outside it; `apply_document_write` outside am-store and `document_writer.rs`; a Markdown reader outside am-store and `am-app/src/gate.rs`; `use … DocumentWriter as W`; `use am_domain::documents::*`; split lines and spacing | `cargo xtask check-deps` fails naming file and line for each; the shipped tree passes | CI fails |
| 26 | Draft is Human-only | A Draft from a write-sourced version | `Actor::System`, `Seat`, `Assistant` resolves refused, nothing changed; a Human dismiss resolves it | Refused |
| 27 | Other local-write tools | `draft_message`, `workspace_write` granted | Still refused by class (3.23 row 10, minus `write_document`) | Refused |
| 28 | Use limit | Sixth call in one attempt (manifest limit 5) | Refused by the limit, audited, step fails (3.3's rule) | Refused |
| 29 | Sample (and Write documents on) | `templates/samples/company-a` with `document:` on f1 `produce` (`document-a`), `consolidate` (`d1-opinion`), `report` (`report-r1`), f2-d1 `summarise` (`d1-summary`), f3-folder `gather` (`d1-folder-digest`), and `table: table-t1` on f1 `produce`, and `write_documents: { on: true }` on every sample seat and role template that lists `write_document` (D10) | `agentic validate` over `templates/` passes; d1-head and d2-head (whose steps call it) hold `write_document` in their grants; no seat's grant set changes from today's; with only the existing f2-update fan-out warning; the golden so-far copy's drift test passes with its `workflow.yaml` updated to match and its removed-keys list unchanged; `snapshot.txt` moved by hand (three versions and three Drafts appear; the run still `succeeded`; no taint) | — |
| 30 | `tools:` alone grants nothing | Seat lists `write_document` in `tools:`, `write_documents` absent or `on: false` | `agentic validate` errors on the `tools:` line ("tool 'write_document' needs the write_documents capability, which is off"; fix names `write_documents: { on: true }`); the loaded seat's `grants` never hold `write_document` | Validate error |
| 31 | Capability on, not listed | `write_documents: { on: true }`, `tools:` without it | `grants` hold `write_document`; a document step is offered it | — |
| 32 | Capability table | am-domain `Capability::all()` | Ten capabilities, unique ids; `write_documents` off by default and Built-in only (`provider_kind` `None`); `capability_of_tool("write_document") == Some(WriteDocuments)`; the legacy `documents` key still maps to `folder_access` only; `draft_message` and `propose_change` stay of no capability and granted by `tools:` | — |
| 33 | A provider for it | `write_documents: { on: true, provider: <account-id> }` | Validate error, as for every Built-in-only capability | Validate error |

## Code Map

- **`crates/am-domain`:**
  - `src/capability.rs` (owner Q3 as changed; AD-46): `Capability::WriteDocuments`; a `TABLE` row (`id: "write_documents"`, `grants: &["write_document"]`, `default_on: false`, `provider: None`) placed after Tables in AD-46's order; module and enum docs say ten; `capability_of_tool` then returns `Some(WriteDocuments)`, so am-config's generic `tools:` branch for tools of no capability (`crates/am-config/src/kinds.rs` L2134-L2181, the `None => grants.insert` arm at L2162) no longer grants `write_document`; the existing `Some(cap) if !on.contains(&cap)` arm (L2165) rejects the listing while the switch is off. That arm and the `None` arm stay for `draft_message` and `propose_change`; only the comment at L2134-L2136 changes. No `write_document` special case exists in code today to remove.
  - `src/documents.rs` (new): `document_fault(&str) -> Option<DocumentFault>` (Empty, Nul, TooLarge{bytes}) and `DOCUMENT_MAX_BYTES`; `DocumentWrite { tool_call_id, step_run_id, call_seq, document_id, markdown, taint }` (Debug shows byte length only); `DocumentWritten { document_id, call_seq }`; `DocumentWriteError::{Refused, Failed}`; `PreparedDocument { markdown }`; port `DocumentWriter::record_document(&self, Actor, DocumentWrite)`; trait `DocumentTool { spec(&self, document_id) -> ToolSpec; prepare(&self, args_json, document_id) -> Result<PreparedDocument, String> }`. Doctests pin the names.
  - `src/content.rs` L388-L450: `EngineResult::document_written(&DocumentWritten)` with label `tool:write_document`; the label becomes per constructor; module docs name the second constructor; `compile_fail` doctests unchanged.
  - `src/lib.rs`: `pub mod documents`.
- **`crates/am-tools`:** `src/write_document.rs` (new): `WriteDocument` implements `DocumentTool` (spec from the id; argument checks; words from the id and the rule, never the model's text); `src/lib.rs` module line.
- **`crates/am-store`:**
  - `migrations/0017_document_writes.sql` (new): `document_writes` with append-only, never-replaced and document-equals-`writes_document` triggers; `document_versions.source_call_seq` (nullable) with its insert trigger (names a record of this step run and document, the newest); the replaced `tool_calls_engine_result_needs_its_write`.
  - `src/documents.rs`: `apply_document_write` (the command, its replay rule, its checks, the call's `succeeded`/`engine` finish, `document.written`); `settle_and_finish` picks the source (L192-L281); `DocumentVersionRecord.source_call_seq`; readers `document_write_receipt` (data-free), `has_document_write`, and the Markdown reader `document_version_text(version_id)`; `markdown_refusal` over am-domain's check.
  - `src/lib.rs`: `Writer::apply_document_write`, `Command::Document`, `StoreError::DocumentRefused`; `SCHEMA_VERSION` 17.
- **`crates/am-engine`:**
  - `src/document_writer.rs` (new): `StoreDocumentWriter` implements `DocumentWriter` over `apply_document_write`, answering from the receipt (as `row_writer.rs`).
  - `src/toolgate.rs`: `WRITE_DOCUMENT`; `with_documents`; `StepTools.document`; `offered` adds the spec; `decide` opens the class for `write_document` and checks `document_binding`; `Permit` carries the document id; `run` → `fn write_document_call` (the one port call; builds the result); `engine_result_of` dispatches by the call's tool (new `document_result_of`); `is_engine_written(tool)`.
  - `src/run.rs`: `RunPlan.document_tool`; `run_plan`/`run_plan_with_tools` build `StoreDocumentWriter` and call `with_documents`; `step_tools` passes `document`; `run_admitted` treats `write_document` as `table_write` (not raced; `commits.committed()`); `version` (L3143-L3237) skips the final-message check when `has_document_write`; module docs.
  - `src/resume.rs` L224, L273, L465-L486: `is_engine_written` instead of `== TABLE_WRITE`; the rebuild through `engine_result_of`.
- **`crates/am-app`:** `src/routing.rs` L30-L42 `shown` gains `WriteDocuments => "Write documents"` (exhaustive match); `src/run.rs` L752-L768 hands `WriteDocument` in; `src/gate.rs` L675-L712 `draft_text` shows `document_version_text`, not the step output.
- **`xtask/src/deps.rs`:** constants and rules for `record_document`, `document_written`, `apply_document_write`, the Markdown readers, `DocumentWriter` alias, `documents` glob; doc lines; planted-file tests.
- **`templates/samples/company-a/workflows/{f1,f2-d1,f3-folder}.yaml`:** the six declarations. **`templates/samples/company-a/seats/{d1-head,d2-head,d1-e1,d1-e2,d1-e3}.md`** and **`templates/roles/{head,coordinator,analyst,writer,specialist,researcher}/seats/*.md`:** `write_documents: { on: true }` under `capabilities:` (D10). **`fixtures/projects/valid/seats/beta.md`:** the same. **`fixtures/golden/so-far/{workflow.yaml,snapshot.txt}`:** the same lines and the moved expectations.
- **Docs:** `docs/config-schema.md` (the `document:` key now enables `write_document`; the `tools` row L195 drops `write_document` from the tools of no capability; the seat example L173 adds the capability; the Capabilities table gains Write documents).
- **Existing tests that change (supersession):** `crates/am-engine/tests/toolgate.rs` L636-L653 (drops `write_document` from the refused-by-class list); `crates/am-e2e/tests/trust/capabilities_tables_grant.rs` L193-L202 (the "local-write tool this version does not run" case uses `draft_message`); `StepTools` and `RunPlan` literals gain `document` / `document_tool`; `DocumentVersionRecord` users gain `source_call_seq`; `crates/am-domain/src/capability.rs` unit tests (nine → ten ids; `capability_of_tool("write_document")` is `Some(WriteDocuments)`, was `None`, L286); `crates/am-config/tests/anatomy.rs` L61-L72 (beta's grants hold `write_document` because its fixture switches the capability on; the comment "a built-in tool of no capability, listed in tools:, is granted as is" moves to a `draft_message` case) and L87 (`capabilities.len()` 10); `crates/am-config/tests/templates.rs` L153-L171 `ROLES` (add `WriteDocuments` to Head, Coordinator, Analyst, Researcher, Writer, Specialist).

## Tasks & Acceptance

**Execution:**
- [ ] **Before tests:** the owner approves this plan; the REPLAN items R1 to R5 land (architect's AD amendment, then Sofia's ticket restatement) in a documents-only PR; baseline reset to main after it.
- [ ] **Tests first (no `src/` change), on Opus; red run logged in Implementation Notes:**
  - `crates/am-tools/tests/write_document.rs` -- rows 1 (spec), 8, 9 (tool-level), 13, D8.
  - `crates/am-store/tests/document_writes.rs` -- rows 18, 19, 20, the source choice of 3 to 6, the audit entries without Markdown, `document_write_receipt` holding no text.
  - `crates/am-engine/tests/toolgate_documents.rs` -- rows 1, 10, 11, 12, 18 (port), 24 (unit), 27, 28; the refusal words name config ids only.
  - `crates/am-e2e/tests/engine/documents_write_document.rs` -- the ticket's verify: rows 2 to 7, 9 (step-level), 16, 17, 29's run half.
  - `crates/am-e2e/tests/trust/taint_tool_result_write_document.rs` -- rows 2 (clean stays clean), 8 (error taints), 14, 15, 24.
  - `crates/am-e2e/tests/trust/taint_documents_write_at_finish.rs` -- rows 14 and 15 at rest (version and Draft taint), 26.
  - `crates/am-e2e/tests/engine/resume_write_document.rs` -- rows 21, 22, 23 with 3.9's `CrashChild` and `HoldAfterCommit`.
  - `xtask` planted-file tests -- row 25.
  - `crates/am-config/tests/capabilities_write_documents.rs` -- rows 30, 31, 33; row 29's seat half (each sample seat and role template that lists the tool has the switch on; d1-head's and d2-head's grants hold it; no seat's grant set changes).
  - `crates/am-e2e/tests/trust/capabilities_write_documents.rs` -- row 12 end to end from a project whose seat names `write_document` in `tools:` with the switch off: refused by validate, and, with a plan built from a seat without the switch, never offered and a call refused and audited (clean and tainted).
  - am-domain unit tests -- row 32.
  - the supersession edits above; the sample and golden-copy edits (row 29).
- [ ] **am-domain:** `capability.rs` (Write documents row); `documents.rs`, `EngineResult::document_written`.
- [ ] **am-config:** comment only in `kinds.rs` (the grant path is the capability table's); no new field, so nothing new for 4.17's `is_widening` beyond the capability switch it already classifies.
- [ ] **am-tools:** `write_document.rs`.
- [ ] **am-store:** 0017; `apply_document_write`; source choice; readers.
- [ ] **am-engine:** `document_writer.rs`; ToolGate; run; resume.
- [ ] **am-app:** `routing.rs` shown name; tool hand-in; Draft text.
- [ ] **xtask:** the rules.
- [ ] **Templates, fixtures, docs:** the six declarations; the Write documents switch on eleven template seats and one fixture seat (D10); `config-schema.md`.
- [ ] **Reviews:** two Opus reviews (correctness; adversarial security), triage logged; one squash commit.

**Acceptance Criteria:**
- Given a step declaring `document: D` whose script calls `write_document` and finishes, when it runs on FakeLlm, then one version of D references the call's record (no second copy of M in `document_versions` or `step_runs`), one Draft shows M, and the step's output equals the final message.
- Given a clean step, when it writes, then the next request holds an `EngineResult` with only D, the call sequence and fixed words, the attempt stays clean and the version's taint is 0; given a tainted step, then the version's and Draft's taint is 1; given a clean write followed by any taint in the attempt, then the version's taint is 1.
- Given canaries in the Markdown, an unknown argument, the tool-call id and an admitted call's arguments text, when the call succeeds, then no canary appears in the result, its journal row, its receipt, its rebuild or any audit entry.
- Given another document id, no declared document, or no grant, when called (clean and tainted), then ToolGate refuses and audits it and nothing is written; given a step without `document:`, then the tool is never offered.
- Given a seat with Write documents off, when a document step runs, then `write_document` is never offered and a call is refused and audited; given a seat that names `write_document` in `tools:` with the capability off, then `agentic validate` rejects it and its grants never hold the tool; given the sample and role templates, then every seat that lists the tool has the capability on.
- Given empty, whitespace-only or NUL-bearing Markdown, then an untrusted error result and nothing written; given Markdown over 1 MiB, then as the owner answers Q2.
- Given a kill -9 after the call and before the finish, when resumed, then exactly one version holds that call's Markdown.
- Given a Draft from a write-sourced version, then only `Actor::Human` dismisses it.
- Given the planted files, then `cargo xtask check-deps` fails each; given the tree, then `just check` is green, `agentic validate` over `templates/` and the golden so-far test included.

## Design Notes

**Why the result may be an engine result (security argument for the reviewers).** The result's three values are the plan's declared document id (config, `is_config_id`-checked by 3.21), the call sequence the engine assigned, and words in code. None is derived from the arguments, the Markdown or anything a provider returned; the provider's call id travels beside the part (`Part::EngineResult.call_id`), never inside it (DR-176 already records that that id is model-chosen). So nothing attacker-influenced enters a clean context through the result. The Markdown itself only re-enters the same attempt as the model's own replayed `Part::ToolCall` (its own words, as for `table_write`), and leaves the attempt only through the version, which carries the attempt's taint at finish and is read by later steps only through paths that treat a document as `UntrustedData` (AD-10: no document read yields a `TrustedInput`). The step's output, the one text that can become a `TrustedInput`, stays the final message (AD-36).

**Rebuild.** `document_write_receipt(step_run, call_seq) -> Option<{tool_call_id, document_id, call_seq}>` holds no Markdown; `engine_result_of` dispatches on the journaled tool and rebuilds with `EngineResult::document_written`, so the resume equals the original by construction (row 22).

**Interim widening (accepted 2026-11-24, owner Q3 of 3.6):** adding `document:` or switching Write documents on takes effect at Reload or startup without the two-step confirmation until 4.17's `is_widening`, which classifies every capability switched on (epic 4 story 17's ticket already lists "a capability switched on"). Nothing new is accepted here.

**Size.** Code about 1,760 lines; tests about 2,800 (Estimate).

## Verification

**Commands:**
- `cargo nextest run -p am-tools -p am-store -p am-engine -p am-e2e -E 'test(write_document) | test(document_writes) | test(toolgate_documents)'` -- expected: FAILS before the code (red run logged), passes after.
- `cargo nextest run -p am-e2e --test resume_write_document` -- expected: passes after; 3.9's `resume_*` suites unchanged and green.
- `cargo nextest run -p am-domain -p am-config -p am-e2e -E 'test(capabilit) | test(templates) | test(anatomy)'` -- expected: FAILS before the capability row (red run logged), passes after.
- `cargo xtask check-deps` -- expected: shipped tree passes; planted files fail.
- `cargo run -p am-app --bin agentic -- validate templates/samples/company-a` -- expected: 0 errors, 1 warning (f2-update).
- `just check` -- expected: fmt, clippy `-D warnings`, nextest, `agentic validate` over `templates/` and `fixtures/` green; golden so-far green.

## Estimate

Code: about 1,760 lines (am-domain ~245 incl. the capability row ~15, am-tools ~180, am-store ~520 incl. 0017's ~130 SQL lines, am-engine ~430, am-config ~5 (comment), am-app ~42, xtask ~240, templates/fixtures/docs ~100 incl. the Write documents switch on twelve seat files ~36 and `config-schema.md` ~6). Tests: about 2,800 lines (am-tools ~200, am-store ~500, am-engine ~350, e2e engine ~650, trust ~450 + capabilities_write_documents ~110, resume ~300, xtask ~120, am-config capabilities_write_documents ~90, supersession ~45 incl. capability.rs, anatomy.rs and templates.rs). The Q3 change adds about 60 code and 200 test lines. Well under the ~4,000-line code stop.

## REPLAN items (once the owner approves; not edited here)

Owner-level: an AD amendment is needed. AD-10 itself says extending the `EngineResult` "is an owner decision recorded in this AD before that tool's story".

- **R1 — AD-10 (architect):** the Binds line ("ToolGate and its `EngineResult` construction" stays; trust tests add `taint_tool_result_write_document.rs`); the Rule's "plus a fourth, narrow kind that only answers a successful `table_write`"; "The successful result of the built-in `table_write` (the only such tool in v1)"; "Every other local-write tool's success result (`remember`, `propose_change`, `draft_message`, `write_file`, `workspace_write`, `write_document`; ...) stays `UntrustedData`" (drop `write_document`); "the `EngineResult` stays `table_write`-only"; the value list (add: the declared document id and the call sequence; "for `write_document`, never the Markdown"); *Enforcement* "its one constructor is called only in `toolgate.rs`" (two constructors, both only there); the trust-test sentence (canaries in a `write_document` call's Markdown and arguments).
- **R2 — AD-11:** "A successful `table_write` call's result is the `EngineResult` ToolGate builds itself" (name `write_document` too).
- **R3 — AD-29:** "because the tool's own success result is `UntrustedData` (AD-10), an attempt that called it is tainted from that result on and its version is marked tainted" → its success result is an `EngineResult` (AD-10) that leaves the attempt's taint as it was; the version carries the attempt's taint committed at the finish (unchanged sentence before it); add the `DocumentWriter` port and its call-site rules (as AD-21 records `RowWriter`).
- **R4 — Deferred row** "Extending the `EngineResult` to another local-write tool (...)": drop `write_document`, note the owner's 2026-12-01 decision. **Open Questions 2026-11-24 (2):** mark resolved (owner, 2026-12-01, verbatim), extend the `EngineResult`; the "Resolved 2026-11-24" bullets (1) and (3) stay as history with a pointer.
- **R5 — Ticket 20 (Sofia), description:** "Its success result stays UntrustedData (owner, 2026-11-24: 'Other local-write tools keep tainting for now.'; no EngineResult), so the step is tainted from that result on and the version is marked tainted at rest (arch AD-10 (c))." → the owner's 2026-12-01 rule (engine-built result of engine values only, never the Markdown; no taint from it; error results untrusted; version taint = the attempt's at finish). If Q2 is answered as recommended: "A call's Markdown passes story 21's document check (...) inside the call, and a failing call is an error result that writes nothing" gains "a tool turn whose journaled reply passes story 9's 1 MiB entry limit fails the step in story 9's words and writes nothing". **Verify:** "empty, whitespace-only, NUL-bearing and over-1-MiB Markdown each come back as an error result and write nothing" (over 1 MiB per Q2); "the call's result enters the next request as UntrustedData (not an EngineResult), the step run is tainted from then on, and the version carries taint = 1" → an `EngineResult` with engine values only (canary-checked), a clean step stays clean with version taint 0, a tainted step's version taint 1, a clean write later tainted in the attempt gives taint 1, an error result taints. **`unknown`:** resolved (owner, 2026-12-01). **Epic 3 Notes:** the open-question bullet (line 127) resolved with the owner's words; Sofia greps stories 3.13 and 4.9 for "tainted golden baseline" or "write_document result taints" wording.
- **R6 — Architect confirmation (not owner):** D3's reading of "the committed record of that one call" (a `document_writes` record holding the validated Markdown, while 3.9's `turn_replies` also holds the model's arguments, as for `table_write`); AD-35's ownership table lists `document_writes` as database state; if Q3 is answered as recommended, AD-46 records that the capability-less built-ins (`write_document`, `draft_message`, `propose_change`) are granted by naming them in a seat's `tools:`.

## Questions for the owner

| # | Decision | Options | Recommendation |
|---|---|---|---|
| 1 | Order of the AD amendment | (a) Winston amends AD-10/AD-11/AD-29, the Deferred row and Open Question (2) in a documents-only PR, then Sofia restates ticket 20, both before the red run (as 3.6 Q4); (b) amend after the build | **(a).** AD-10 makes extending the `EngineResult` an owner decision recorded in the AD before the tool's story, and the tests must be written against the amended text. |
| 2 | Markdown over 1 MiB versus story 3.9's 1 MiB journal entry limit (owner condition (c)) | (a) keep 3.9's limit: such a tool turn cannot be journaled, so the step fails in 3.9's words before the tool runs, writing nothing; the tool's 1 MiB check stays a backstop; the verify's over-1-MiB case is restated (R5); (b) raise the journal limit for tool-turn replies (reopens 3.9's condition; JSON escaping makes no fixed bound safe) | **(a).** Nothing is written either way; only the outcome word differs (a failed step, not an error result). The effective ceiling for a write is slightly under 1 MiB of Markdown (its JSON escaping counts). |
| 3 | How a seat gets the `write_document` grant | (a) keep what is built: a capability-less built-in named in the seat's `tools:` is granted (am-config `kinds.rs` L2145-L2180; the sample and role templates already list it), and AD-46 records it; adding one is widening for 4.17; (b) map `write_document` to a capability (AD-46 table change, e.g. Files or a new one); (c) let `document:` alone grant it | **(a).** No new path is added by this story, AD-29 says "whose seat has the tool grant", and AGENTS.md's "capabilities are the only way" would otherwise be contradicted by code shipped since epic 1; the architect states the rule in AD-46 (R6). |

Decided in the plan, not asked: the result's values (D1), the version's taint at the finish (D2, already AD-29's text), where the Markdown lives (D3), refusal handling (D5), the migration's trigger replacement (D6).

**Owner answers (2026-12-01), verbatim:** "Approve 3.20 with the recommended answers to Q1–Q3. Q1: the AD-10, AD-11 and AD-29 amendments and the ticket rewording merge first in a documents-only PR. Q2: keep the 1 MiB limit, with a failure message that names the limit. Q3: write_document must be listed in the seat's tools:, and adding it is widening in 4.17. Build on Opus, at most two review rounds."

- Q1 (a): REPLAN items R1–R6 land in a documents-only PR merged before the red run.
- Q2 (a), plus condition: the failure of an over-1-MiB write names the limit (1 MiB) in its words; a test asserts it.
- Q3 (a), **superseded the same day**: granted only when listed in the seat's `tools:`; AD-46 records it; adding it is widening in 4.17.

**Owner's changed Q3 answer (2026-12-01), verbatim:** "Leave AGENTS.md as is, and hold #68. I'm changing my Q3 answer: write_document is granted through the capability system (AD-46), not through tools:, so there is still only one permission path. Winston picks an existing capability or adds a new one; turning it on is widening in 4.17. Update #68's AD-46 and ticket 20 wording to match."

- Q3 (b), as changed: the grant is the new Write documents capability (`write_documents`; one AD-46 expansion row to `write_document`, local-write; off by default; Built-in only), chosen by the architect over Tables (would add `table_read`/`table_write` to Head, Writer, Specialist, Researcher, Coordinator and D1-E1 to D1-E3) and Folder access (on by default: every seat would get it). Naming `write_document` in `tools:` grants nothing; validate rejects it while the capability is off. Switching it on is widening in 4.17. `draft_message` and `propose_change` unchanged.
- Review: two Opus reviews (correctness, adversarial security), at most two rounds.

**REPLAN applied (2026-12-01, PR #68, documents only):** R1–R6 done by Sofia and the architect. AD-46 amended again on 2026-12-01 for the owner's changed Q3 (PR #68 held): `write_document` is granted only by the Write documents capability through AD-46's one fixed expansion table, never by naming it in `tools:`; switching it on is widening, classified by `am_config::is_widening` (4.17); `draft_message` and `propose_change` are left as they were. Ticket 20's description and verify and epic 3's Notes restated to match. AGENTS.md left as is (owner).

## Implementation Notes

### Test API the tests pin (tester, 2026-12-01)

From the Code Map, made concrete; each file's module docs repeat its part.

- am-domain `documents`: `DOCUMENT_MAX_BYTES`; `DocumentFault::{Empty, Nul, TooLarge { bytes: usize }}` (PartialEq, Debug); `document_fault(&str) -> Option<DocumentFault>`; `DocumentWrite { tool_call_id, step_run_id, call_seq: i64, document_id, markdown, taint }` (Clone; `Debug` without the Markdown); `DocumentWritten { document_id: String, call_seq: i64 }` (Clone, PartialEq, Debug); `DocumentWriteError::{Refused(String), Failed(String)}` (Clone, Debug); `PreparedDocument { markdown: String }`; `trait DocumentWriter { fn record_document(&self, Actor, DocumentWrite) -> Result<DocumentWritten, DocumentWriteError> }`; `trait DocumentTool { fn spec(&self, document_id: &str) -> ToolSpec; fn prepare(&self, arguments_json: &str, document_id: &str) -> Result<PreparedDocument, String> }`; `EngineResult::document_written(&DocumentWritten)`, label `tool:write_document`.
- am-tools: `am_tools::write_document::WriteDocument::new()`; refusal words contain `empty` / `NUL` / `1 MiB` and `markdown`, and name the declared id for malformed arguments.
- am-store: `Writer::apply_document_write(Actor, DocumentWrite) -> Result<(), StoreError>`; `Reader::document_write_receipt(step_run_id, call_seq) -> Result<Option<DocumentWriteReceipt { tool_call_id, document_id, call_seq }>>` (PartialEq, Debug); `Reader::has_document_write(step_run_id) -> Result<bool>`; `Reader::document_version_text(version_id) -> Result<Option<String>>`; `DocumentVersionRecord.source_call_seq: Option<i64>`; `document_writes` columns `tool_call_id, step_run_id, call_seq, document_id, markdown, bytes, taint, created_at`; `SCHEMA_VERSION == 17`; `document.written` args `call_seq`, `bytes`, `taint`; `document.versioned` names its source (`call`, `call_seq`).
- am-engine: `ToolGate::with_documents(self, Arc<dyn DocumentWriter>, Arc<dyn DocumentTool>) -> ToolGate`; `StepTools.document: Option<String>`; `RunPlan.document_tool: Option<Arc<dyn DocumentTool>>`; `am_engine::document_writer::StoreDocumentWriter::new(&Store)`; `engine_result_of` unchanged in signature, dispatching on the journaled tool.
- xtask: each document finding names the file, the line, the token and `AD-29` (`AD-10` for `EngineResult::document_written`, as 3.6's rule words it).

### Red run (tester, 2026-12-01)

On `story/3-20` at `9f0acfb` (the PR #68 replan), no `src/` change. 67 new tests in 12 new files plus one in `gate_cli.rs`; 6 existing files changed (supersession). Shared `CARGO_TARGET_DIR`; `cargo fmt --check`, `cargo xtask denylist`, `cargo xtask check-deps` and clippy `-D warnings` on every target that compiles are clean.

**Cannot compile until the build (48 tests: red).** The only errors are the missing APIs above (unresolved `am_domain::documents`, `am_tools::write_document`, `am_engine::document_writer`; no `EngineResult::document_written`, `RunPlan.document_tool`, `Writer::apply_document_write`, `Reader::{document_write_receipt, has_document_write, document_version_text}`, `DocumentVersionRecord.source_call_seq`):
- `crates/am-tools/tests/write_document.rs` (8): rows 1, 2, 8, 9 (tool), 10 (tool), 13, D8, no port name in the module.
- `crates/am-domain/tests/documents_write.rs` (3): D9 check, D1 result, Debug without Markdown.
- `crates/am-store/tests/document_writes.rs` (11): 0017 schema, record + call finish + audit, idempotency (18), writer backstop (19, 14 cases), raw-form triggers, source choice (3, 4, 5, 6, 7), taint at the finish (14, 15), version-source trigger (20), failed attempt (16).
- `crates/am-engine/tests/toolgate_documents.rs` (7): offered (1), refusals clean and tainted with config-id words (10, 11, 12), D5 admission, run through the port and engine values (2, 14, 24), errors untrusted, D7 and other local-write tools (27), store port idempotency and rebuild (18).
- `crates/am-e2e/tests/engine/documents_write_document.rs` (9): the verify rows 2 to 7, 8, 9 (step fails naming 1 MiB), 16 + 28 (sixth call refused), 17 (loop-back), 1 (offered).
- `crates/am-e2e/tests/engine/resume_write_document.rs` (3): rows 21, 22, 23.
- `crates/am-e2e/tests/trust/taint_tool_result_write_document.rs` (5): rows 24 (canaries), 2, 8, 14, 15.
- `crates/am-e2e/tests/trust/taint_documents_write_at_finish.rs` (2): rows 14, 15 at rest, 26.

**Compile, fail at run time (17 red: 14 new, 3 superseded existing):**
- `crates/am-domain/tests/capability_write_documents.rs`: `ten_capabilities_with_unique_ids` (9 ids, want 10), `write_documents_grants_write_document_off_by_default_builtin_only` ("the Write documents capability exists").
- `crates/am-config/tests/capabilities_write_documents.rs`: `naming_it_in_tools_with_the_capability_off_is_an_error` ("absent: an error naming the tool: []"), `the_capability_on_grants_it_whether_tools_names_it_or_not` and `every_template_seat_that_lists_write_document_has_the_capability_on` (no capability), `every_template_step_that_calls_write_document_declares_its_document` (the sample's first calling step declares no document).
- `crates/am-config/tests/anatomy.rs` (supersession): `a_seat_with_no_capabilities_gets_folder_access_only` (9, want 10), `valid_fixture_grants_are_the_table_expansion` (no capability; goes green only with D10's `beta.md` switch).
- `crates/am-config/tests/templates.rs` (supersession): `every_role_template_validates_with_its_fields` ("head: Write documents on exactly for the roles that list write_document").
- `crates/am-e2e/tests/trust/capabilities_write_documents.rs`: `tools_alone_grants_nothing_and_validate_says_so` (no error today), `capability_on_offers_it_whether_tools_names_it_or_not` (the unknown `write_documents` key fails the run before its run line).
- `crates/am-app/tests/gate_cli.rs`: `a_write_document_draft_shows_the_calls_markdown_and_is_dismissed_by_a_person` (`agentic run` exits 1 on the unknown capability).
- `xtask/tests/check_deps_documents.rs`: 5 of 6 (every planted form passes today: "must fail").

**Green today (7: 5 new guards, 2 superseded existing):** am-domain `the_legacy_key_and_the_capability_less_tools_are_unchanged`; am-config `a_capability_less_built_in_listed_in_tools_is_granted_as_is`; e2e `capability_off_means_absent_and_refused_on_agentic_run` and `capability_off_refuses_a_tainted_call_too` (an ungranted call is refused "not granted" before its class today too); xtask `the_allowed_document_sites_pass`; and the two superseded tests, am-engine `other_local_write_and_external_effect_tools_stay_refused` (now `draft_message`, `workspace_write`) and e2e `capabilities_tables_grant::every_tool_request_goes_through_toolgate` (now `draft_message`).

### Gaps and notes for the build (tester, 2026-12-01)

- **Row 32 lives in `crates/am-domain/tests/capability_write_documents.rs`, not `capability.rs`'s unit tests** (the tester changes no `src/`). The implementer must still update the `src/capability.rs` unit tests (`nine_capabilities_with_unique_ids`; the `capability_of_tool("write_document") == None` line), or they fail.
- **Mechanical literal edits left to the build:** `StepTools` literals gain `document` (e.g. `crates/am-engine/tests/toolgate.rs` `facts`), `RunPlan` literals gain `document_tool` (`tests/engine/support/mod.rs` `plan`, `toolgate.rs`), `DocumentVersionRecord` literals gain `source_call_seq`. The new e2e files set `document_tool` by struct update over `support::plan`, so the shared rig compiles today.
- **Row 29's run half** (the golden so-far `workflow.yaml` and `snapshot.txt`) and D10's template and `fixtures/projects/valid/seats/beta.md` switches are the build's (fixture and template edits); `anatomy.rs`'s beta assertion is red until then.
- **Resume harness:** the plan names 3.9's `CrashChild`/`HoldAfterCommit`; `resume_write_document.rs` uses 3.9's in-process `kill_when` (the same commit probe, a panic right after the held commit), plus a local `kill_resume_when` for the second kill. Same journal state as a kill -9 at that commit; no child process needed.
- **Draft text (verify "one Draft item showing that Markdown"):** no test file for it is in the Tasks list; added to `crates/am-app/tests/gate_cli.rs` (it holds `agentic gate`'s rig).
- **Verification command:** `-E 'test(write_document) | test(document_writes) | test(toolgate_documents)'` matches test names, and most of these tests' names do not hold those words; use `binary(...)` filters, e.g. `-E 'binary(write_document) | binary(document_writes) | binary(toolgate_documents) | binary(documents_write_document) | binary(taint_tool_result_write_document) | binary(taint_documents_write_at_finish)'`.
- **No plan/AD conflict found.** The Questions table's Q3 recommendation and R6's "if Q3 is answered as recommended" sentence describe the superseded `tools:` grant; the owner's changed Q3, the amended AD-46 and ticket 20 win, and the tests follow them.

### Build (implementer, 2026-12-01)

**What changed** (code about +1,300 / -106 lines incl. 0017's SQL and xtask; build-side test edits +52 / -19; templates, fixtures and docs +66 / -14):

- am-domain: `capability.rs` gains Write documents (`write_documents`, after Tables, off, Built-in only, grants `write_document`); unit tests nine → ten ids, `capability_of_tool("write_document") == Some(WriteDocuments)`, four new unit tests (9 in all). New `documents.rs` (`DOCUMENT_MAX_BYTES`, `DocumentFault`, `document_fault`, `DocumentWrite` with a Markdown-free `Debug`, `DocumentWritten`, `DocumentWriteError`, `PreparedDocument`, ports `DocumentWriter` and `DocumentTool`). `content.rs`: `EngineResult::document_written` (label `tool:write_document`, D1's fixed words); the label is per constructor.
- am-tools: `write_document.rs` (`WriteDocument`: the spec's `document` enum of the one id; argument checks worded from the id; the D9 check worded for `markdown`, naming `1 MiB`).
- am-store: migration 0017 (`document_writes`, append-only, never replaced, answers its own issued `write_document` call, writes the journaled document, at least the attempt's taint; `document_versions.source_call_seq` with its newest-write trigger, NULL only when the attempt made no write; `tool_calls_engine_result_needs_its_write` replaced by a strict superset for `table_write`); `Writer::apply_document_write` (`Command::Document`), its replay rule (same tool call id, seat, document and text) and checks; `StoreError::DocumentRefused` for a failing Markdown; `settle_and_finish` picks the newest record (D4), skips 3.21's output check then, and audits `document.versioned` with `source` and `call_seq`; readers `document_write_receipt`, `has_document_write`, `document_version_text`; `markdown_refusal` over am-domain's check; `SCHEMA_VERSION` 17.
- am-engine: `document_writer.rs` (`StoreDocumentWriter`, answering from the receipt); ToolGate: `WRITE_DOCUMENT`, `is_engine_written`, `with_documents`, `StepTools.document`, offered spec, `document_binding`, `Permit.document`, `fn write_document_call` (the one port call; the result from the declared id and the call's own sequence), `engine_result_of` dispatching on the journaled tool; run: `RunPlan.document_tool`, the gate wired with the document writer when a tool is handed in, `step_tools` passes the document, `run_admitted` treats both engine-written tools alike, `version` skips the final-message check after a write (`has_document_write`); resume: `is_engine_written` for the issued-call rule and the rebuild.
- am-config: comment in `kinds.rs` only (no new field). No `is_widening` exists yet (4.17), so nothing to classify here.
- am-app: `routing.rs` `WriteDocuments => "Write documents"`; `run.rs` hands in `WriteDocument`; `gate.rs` `draft_text` shows `document_version_text` of the Draft's version.
- xtask `deps.rs`: `document_findings` (port method once in `fn write_document_call`, the store command once in the implementation's `fn record_document`, `EngineResult::document_written` only in ToolGate, the Markdown reader only in am-store and `am-app/src/gate.rs`, no `DocumentWriter` alias, no `am_domain::documents::*` glob, `StoreDocumentWriter`'s public items); `public_items` generalised.
- Templates and fixtures (D10, row 29): `write_documents` on for the eleven template seats and `fixtures/projects/valid/seats/beta.md`; the six declarations in f1, f2-d1 and f3-folder; the golden copy's `workflow.yaml` the same; `snapshot.txt` moved by hand (three offers, three clean Drafts, ids after produce's Draft move by one). `docs/config-schema.md` updated.
- Build-side test edits (supersession, not in the tester's list): `RunPlan` literals gain `document_tool` (am-engine tests, `support::plan` with `WriteDocument`), `toolgate.rs` `facts` and the unit-test `StepTools` gain `document`, `am-store/tests/documents.rs`'s version literal gains `source_call_seq`; `am-store/tests/resume.rs` pins `SCHEMA_VERSION >= 16` and the migrated version as `SCHEMA_VERSION` (3.9's precedent); `am-config/tests/validate.rs` moves beta's secret line 21 → 23 (two new lines); golden `support/mod.rs`'s planted seat change picks the first kept step and seat whose planted copy still loads (produce's `table: table-t1` takes only a d2 seat).

**Green run:** `cargo nextest run` (workspace): 2,281 of 2,284 pass, 8 skipped; every new test binary passes except the three tests below. `cargo xtask check-deps`, `denylist`, `check-forbid`, `runtime-paths`, `fixed-hosts`, `seam-guard`, `register`, the doctests, `fmt --check` and `validate` over fixtures and templates (company-a: 0 errors, the f2-update warning) are green; clippy is clean but for one tester file.

**Tests that are wrong (left as written, `just check` red until they are fixed):**
1. `am-config::capabilities_write_documents::naming_it_in_tools_with_the_capability_off_is_an_error`, "off" case: the expected line is found with `l.contains("write_document")`, which first matches the `  write_documents:` capability key (line 7), not the `tools:` listing (line 10) where row 30 puts the error (and where it is).
2. `am-engine::toolgate_documents::write_document_is_offered_only_with_the_grant_and_a_declared_document`: expects `table_write` offered by a gate built `ToolGate::shipped(NoRows, None, …)`, which has no row tool, so no `table_write` spec exists (3.6: no row tool, never offered, refused at admission).
3. `am-engine::toolgate_documents::malformed_arguments_are_admitted_for_the_tool_to_word`: admits seven `write_document` calls in one step run, past the manifest's 5 uses per step that row 28 (and the e2e sixth-call test) require; and `without_a_document_writer_…` line 479 fails clippy `redundant_pattern_matching` (`!matches!(…, Ok(_))`).

### Test corrections (manager-approved, 2026-12-01)

1. `am-config/tests/capabilities_write_documents.rs`: the error's expected line is the `tools:` entry, located exactly with `l.trim() == "- write_document"` (it matched the `write_documents:` key before).
2. `am-engine/tests/toolgate_documents.rs` `gate()`: built with a test-local row tool (`RowSpec`, a spec only; am-engine has no am-tools dependency), so the offered test still proves `table_write` and `write_document` are each offered only where declared.
3. Same file, `malformed_arguments_are_admitted_for_the_tool_to_word`: its seven calls alternate between two step-run places (4 and 3), so the 5-per-step cap stays and each place is within it.
4. Same file, line 479: `bare.run(permit, cancel()).await.is_err()` for clippy's `redundant_pattern_matching`.

After these, `just check` is green: nextest 2,284 of 2,284 pass (8 skipped), with clippy, fmt, the doctests, every xtask check and validate green.

## Review Triage Log

### Round 1 (correctness and adversarial security reviews; manager triage, 2026-12-01)

Fixed:
- **R1 (correctness, important): migration over 3.21 data.** New test `a_3_21_version_survives_migration_0017` (am-store `document_writes.rs`): a version-16 database with a 3.21 version and its Draft opens at 17 with the row unchanged, `source_call_seq` NULL, `document_version_text` giving the old output, and the Draft still showing it. Green on first run: 0017 was already additive, so this test guards against a regression.
- **R2 (both reviewers, taint defence in depth).** `settle_and_finish` now gives a record-sourced version (and its Draft and `document.versioned`) the attempt's committed taint at the finish raised by the record's own taint. 0017's `document_versions_name_their_newest_write` also requires `record.taint <= version.taint`; 0017 is unreleased, so it is edited in place. Test `the_version_takes_at_least_its_records_taint` was red at the version's taint (Clean, expected Tainted), then red at the raw insert (`Ok(1)`), then green.
- **R3 (correctness test gap).** New e2e test `a_failed_save_after_a_good_one_keeps_the_good_one`: `save(M1)` then `save("")` in one attempt; the second call is an untrusted error result, `source_call_seq == Some(1)`, and the version's text is M1. Green on first run: no behaviour change was needed, it closes a coverage gap.

Kept without change:
- **Security nit 2:** the final message is checked "only then" (when the attempt saved no draft), as ticket 20 states.
- **Nit 3:** Markdown stored per attempt is bounded by the 5-per-step cap (about 5 MiB); accepted.
- **Nit 4:** zero-width characters count as non-empty, as in 3.21's check per the ticket; not changed here.

After round 1: `just check` green, nextest 2,287 of 2,287 (8 skipped).

## Auto Run Result

Built on Opus (2026-12-01). Two Opus reviews (correctness, adversarial security): no important security findings; round-2 fixes R1–R3 landed tests first. `just check` green: 2,287 tests pass, 8 skipped. Code about 1,300 lines, tests about 4,400.
