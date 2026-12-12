---
title: 'Review prompts, their store check, their wording and the stored provider words are tightened'
type: feature
ticket: '28'
created: '2026-12-12'
status: built
baseline_revision: '3d8cc53844e9a254ec527f634409c8b5c11591f6'
route: full
route_source: auto
risk: high
review: 'quick'
review_source: 'pinned'
lenses_ran: [quick]
review_loop_iteration: 0
followup_review_recommended: false
context:
  - '{project-root}/AGENTS.md'
warnings: [oversized]
deferred:
  - summary: >-
      After a DR-293 refusal the old Review item stays open and listed in the Inbox although it can no longer be resolved.
    evidence: |-
      fail_review with item_id ends the hold and fails the run but leaves the item status open, closed NULL, expired_at NULL; Reader::open_items lists it; resolve is refused (hold ended). Closing it needs a new closed value (schema change outside DR-299); owner decision.
    location: >-
      crates/am-store/src/review.rs fail_review
    severity: medium
---

<intent-contract>

## Intent

**Problem:** Six small gaps left by stories 3.16, 4.22, 4.26 and the 2.8 sweep (register DR-293, DR-294, DR-304 check part, DR-313, DR-299 storage part; DR-310 and DR-314 are wording) let a review refusal be dropped on resume, strip a held rows payload's row ids from an AI reviewer's view, let the store accept a mis-ordered, misplaced or altered author/fence line, keep an unreachable invented failure sentence, and store provider words (Ollama's stream error) as plain strings with no untrusted mark.

**Approach:** Fail the gate in words where a shown-input refusal was dropped; show each held row as its own fenced part with its id and version outside the fence and teach the store's review check to accept exactly the held rows; tighten the store's prompt check (author part only on a review, after every branch line, non-empty; fence text exactly AD-27's); remove the unreachable fallback; add one additive migration marking `model_calls.left_words` and Failure item words untrusted at rest and hand them out typed as `UntrustedData`. No fixed prompt wording, Fence line or review instruction changes (DR-310, DR-314 go to the owner).

## Boundaries & Constraints

**Always:** tests first (phase 1 writes them, outside `src/`, sees them fail, logs the red run); AD-10 taint only rises (no mark is ever lowered; the new marks have CHECK/trigger guards); fail closed with words, never drop; the migration is additive and forward-only (ADD COLUMN with defaults, one trigger; the migrator's AD-7 pre-migration copy is the backup); a person reads exactly the same words as before (CLI and `/api/v1` JSON unchanged); one squash commit; generic ids only in tests (AD-23).

**Never:** change `REVIEW_INSTRUCTION`, `FAN_IN_REVIEW_INSTRUCTION`, `review_repair`'s words, `AUTHOR_HEADING`'s words, `FENCE_LINE`'s words, or the 4.21 row line's words; delete or rewrite existing rows (no `UPDATE` of old data in the migration); add a dependency or a config field; touch `am_config::is_widening`; add a new `closed` value or any other schema change outside the two DR-299 columns; edit tickets, epic files, the register or architecture documents.

## I/O & Edge-Case Matrix

| Scenario | Input / State | Expected Output / Behavior | Error Handling |
|----------|--------------|---------------------------|----------------|
| M1 DR-293 resume refusal | a person's Review item raised, killed before its shown record; on resume the shown check refuses (e.g. the producer's `step_output` edge's output is gone) | run `failed`; one Failure item whose words name the refused input; the hold ends `failed`; approving the old Review item is refused; no verdict copies a shown record | gate fails closed with the words; nothing dropped |
| M2 DR-293 escalation | an AI review escalates and the shown check refuses when the escalated item's record is written | same failure end as M1 | same |
| M3 DR-294 rows payload to AI | a reviewed hand-off whose payload is rows (2 rows) | the review request holds the delivery's edge part (its label, listing the row labels) and one `Part::Untrusted` per row, label `row:<table>/<id>@<version>`, `row_shown()` = (id, version); the store accepts; the review and run go on | — |
| M4 DR-294 changed payload | a review `StartAttempt` whose row parts name a row not in the held delivery, carry text, repeat a row or miss one | refused, naming the part; nothing changed | store `Invalid` "refused: …" |
| M5 DR-304 author out of order | a review prompt whose `branch-key:` or `missing:` line follows the `Author's instruction` part | refused | store refusal |
| M6 DR-304 author on non-review | a plain step's prompt holding an `Author's instruction` part | refused | store refusal |
| M7 DR-304 fence text | a prompt whose `Fence line` part's text differs from `am_store::FENCE_TEXT` by any byte (plain step and review) | refused; the exact text is accepted | store refusal |
| M8 DR-304 empty author | an `Author's instruction` part whose text is the heading and nothing else (or blank) | refused | store refusal |
| M9 DR-299 provider words | a `local-ollama` stream error fails the step (no fallback) | raw columns `model_calls.left_words_untrusted = 1` and the Failure item's `inbox_items.body_untrusted = 1`; `CallRow.left_words` is `Some(UntrustedData)`, `InboxItemRow.body` is `ItemBody::Untrusted(UntrustedData)`; the words a person reads (`agentic run`/`status` output, Failure item via `/api/v1` and `agentic gate`) are byte-identical to before | — |
| M10 DR-299 migration | a database at schema 29 with a `left_words` row and open and resolved Inbox items | opens at 30; a pre-migration copy exists; every old row reads marked untrusted (column defaults), no old value changed; lowering either mark by SQL aborts | migration rolls back on error |
| M11 non-Failure item | a new Review or Question item | `body_untrusted = 0`; `ItemBody::Engine` | — |

</intent-contract>

## Code Map

- `crates/am-store/src/lib.rs` -- `check_attempt_prompt` (~3735): the generic part checks; `FENCE_LABEL`/`AUTHOR_LABEL` (~3708); the `SHOWN_PREFIX` carve-out (~3848) that a review's payload rows must join; `StartAttempt` calls `review::check_prompt` (~3584). `InboxItemRow` (~4881) and its row mapping (~4940), `CallRow.left_words` (~4866) and its select (~5409/5436); `create_item_with` INSERT (~4247). `WriteCommand::FailReview` (~914) and its dispatch (~2822).
- `crates/am-store/src/review.rs` -- `check_prompt` (424): accepts Instruction parts, the payload label, `input:` shown parts; add payload rows. `fail_review` (621): refuses once an item exists (`begun`); extend for M1/M2. `waiting` (285), `held_of`, `end_hold`, `fail_gate` (870). Review item INSERT (1347).
- `crates/am-store/src/rows.rs` -- reuse `image_label(conn, seq)` (196) to derive each held row's label from `handoff_rows.seq`.
- `crates/am-store/src/handoff.rs` -- Failure item INSERT (997).
- `crates/am-store/src/tries.rs` -- `set_left`, `call_cut`, `left_words`: writes keep the column default (1).
- `crates/am-store/src/migrations.rs` + `crates/am-store/migrations/` -- add `0030_untrusted_words.sql` to `MIGRATIONS`.
- `crates/am-engine/src/review.rs` -- `drive_review` open-item branch (~209-219: `if let Ok(shown)` drops the refusal); escalation branch (~940-947, same drop); DR-313 fallback (~926-934). `refuse_review` (334) is the words/Failure-item pattern to follow.
- `crates/am-engine/src/run.rs` -- `review_payload` (2637) merges a rows payload into one part; `hand_off_input` (1142) builds the edge part plus one `row` part per row (keep it unchanged). `fail_with_item`/`Cap::Provider` (4807, 5520, 5589) put provider words in the Failure item (no engine change needed for marking: the store marks every Failure item).
- `crates/am-engine/src/review.rs` `review_attempt` (443) -- consumes `review_payload`'s parts.
- `crates/am-app/src/run.rs` -- `FENCE_LINE` (517) and `AUTHOR_HEADING` (521) move to am-store constants (same bytes); `author_instruction` (526) and the review plan (~985) get the empty-author guard. `run.rs:2575` prints `left_words`.
- `crates/am-app/src/gate.rs:712`, `crates/am-server/src/inbox.rs:78`, `crates/am-engine/src/review.rs:930` -- body readers to move to `ItemBody::words()`.
- Tests to model on: `crates/am-e2e/tests/engine/review_shown_inputs.rs` (`an_item_raised_without_its_record_gets_one_on_the_next_drive`, `an_input_edge_with_no_output_fails_the_review_naming_it`: kill + tamper rig), `crates/am-e2e/tests/trust/taint_review.rs` (`a_document_or_rows_payload_always_makes_the_reviewer_tainted`: rows payload rig), `crates/am-engine/tests/ollama_stream_words.rs` (provider words rig), `crates/am-store/tests/prompt_journal.rs` (~1520: fence part rig, uses "fixed line"), `crates/am-store/tests/review_store.rs` / `review_shown.rs` (store review rigs), `crates/am-store/tests/call_tries.rs` (~335-385: migration/user_version rig).

## Tasks & Acceptance

**Execution:**
- [ ] Phase 1 tests (outside `src/`): one test per matrix row M1-M11, in the files named in the Code Map (new engine test files need a `[[test]]` target in `crates/am-e2e/Cargo.toml`); rewrite every existing test that reads `InboxItemRow.body` or `CallRow.left_words` as a string to the new API below; update the `SCHEMA_VERSION == 29` assertions to 30; change `prompt_journal.rs`'s "fixed line" fence text to `am_store::FENCE_TEXT`.
- [ ] `crates/am-store/migrations/0030_untrusted_words.sql` -- `ALTER TABLE model_calls ADD COLUMN left_words_untrusted INTEGER NOT NULL DEFAULT 1 CHECK (left_words_untrusted = 1)`; `ALTER TABLE inbox_items ADD COLUMN body_untrusted INTEGER NOT NULL DEFAULT 1 CHECK (body_untrusted IN (0, 1))`; trigger aborting any update that lowers `body_untrusted`; header comment citing DR-299 (owner, 2026-12-11), AD-7, AD-10. No UPDATE of existing rows: the default marks them.
- [ ] `crates/am-store/src/{lib,review,handoff}.rs` -- every inbox INSERT writes `body_untrusted` = 1 for kind `failure`, 0 otherwise; reads build `ItemBody` from `body_untrusted`; `CallRow.left_words: Option<am_domain::UntrustedData>` labelled `model_call:<call id>`.
- [ ] `crates/am-store/src/lib.rs` -- new pub API: `pub enum ItemBody { Engine(String), Untrusted(UntrustedData) }` with `pub fn words(&self) -> &str` (what a person reads; display only) and `pub fn untrusted(&self) -> Option<&UntrustedData>`; `InboxItemRow.body: ItemBody` (Untrusted label `inbox:<item id>`); `pub fn person_words(d: &UntrustedData) -> &str` (its text; "" for a file part); `pub const FENCE_TEXT` and `pub const AUTHOR_HEADING` holding exactly am-app's current bytes.
- [ ] `crates/am-store/src/lib.rs` `check_attempt_prompt` -- M5 (once an `Author's instruction` part is seen, a following `missing:`/`branch-key:` step line is refused), M6 (an `Author's instruction` part on an attempt with no `review::producer_of` is refused), M7 (a `Fence line` part whose text != `FENCE_TEXT` is refused), M8 (an `Author's instruction` part whose text, after stripping `AUTHOR_HEADING` and following blank lines, is blank, or that does not start with `AUTHOR_HEADING`, is refused); payload-row parts of a review skip the "names a journaled input" check (as `input:` parts do).
- [ ] `crates/am-store/src/review.rs` `check_prompt` -- accept the held delivery's rows: the set of `image_label(seq)` for its `handoff_rows`, each as an `Untrusted` part with no text, each exactly once, all present (M3, M4); any other non-instruction part stays refused.
- [ ] `crates/am-store/src/review.rs` `fail_review` + `WriteCommand::FailReview` -- add `item_id: Option<String>`: with an item, it must be the open Review item of the held delivery with no shown record and no verdict, and no review step started; then the hold ends `failed` and `fail_gate` runs (the item stays as it is; resolve already refuses an item whose hold ended — test it). Without one, unchanged.
- [ ] `crates/am-engine/src/review.rs` -- both `if let Ok(shown)` sites: on `Err((_, why))` fail the gate through a `refuse_review`-style path that sends `FailReview { item_id: Some(..) }` and returns `StepEnd::Failed` with `progress.reason`; DR-313: replace the invented fallback sentence with an `Err(invalid(..))` naming the producer (the store always raises its Failure item with the drop).
- [ ] `crates/am-engine/src/run.rs` `review_payload` -- return all parts (`Vec<Part>`): for a rows payload, the edge part then each row part unchanged (with its `RowShown`); bytes = sum of text bytes; `review_attempt` puts a lone `Trusted` part in the trusted slot, everything else in the fenced slot in order.
- [ ] `crates/am-app/src/run.rs` -- `FENCE_LINE`/`AUTHOR_HEADING` take am-store's constants (am-app still builds the `Instruction`); where the review plan is built, a reviewed step whose `author_instruction` is `None` refuses the plan in words ("… has no instruction to show its reviewer …") instead of planning a review whose instruction points at nothing; unit test in `#[cfg(test)]` (phase 2), since `agentic validate` already refuses an empty `instruction:`.
- [ ] Display readers (`am-app` gate/status, `am-server` inbox, `am-engine` review) -- use `words()` / `person_words`; output bytes unchanged.

**Acceptance Criteria:**
- Given every matrix row, when its test runs, then it passes; and `just check` and `just golden` pass with the golden snapshot unchanged (re-pinned only if it holds a changed byte, with the reason in the PR).
- Given the repo after the change, when `git diff` is read, then the four fixed wordings (review instructions, repair, fence, author heading, 4.21 row line) are byte-identical.

## Implementation Notes

Decisions (manager, conservative per the run's instructions; each also an owner question in the PR):
- DR-293: the gate fails closed with the words (not "keep waiting"). The old Review item cannot get a `closed` value (0019's CHECK allows `run_cancelled` only; a new value is a schema change outside DR-299), so it stays as written and its resolve is refused because its hold ended.
- DR-294: the rows are shown with the 4.21 engine line already used for rows (no new wording). A review journaled before this change with a merged rows part fails closed on resume (`resume` code) because its parts differ.
- DR-304: the store holds the fence text and the author heading as constants (one source; am-app still builds the parts). The empty-author case is unreachable through validated config; the am-app guard refuses rather than changing the review instruction's words.
- DR-299: every Failure item's words and every `left_words` are marked untrusted (over-marking is safe; the engine cannot tell which hold provider text); rows made before 0030 are marked by the column default, nothing rewritten. `RunOutcome.reason` is not stored and stays a `String`.
- DR-310 and DR-314 need wording changes bound by AD-42/AD-27 ("otherwise unchanged"): not done; owner questions. DR-313: the fallback is unreachable (the store raises the Failure item in the same transaction that drops the escalation), so it is removed, not tested.
- DR-314 golden-local: the manager reruns `just golden-local` on qwen3.5:9b after phase 2 and records the result here.

### Red run

Red run (tester, 2026-12-12; phase 1, no `src/` file touched):

Tests written (matrix row → test):
- M1: `crates/am-e2e/tests/engine/review_shown_inputs.rs::a_resumed_review_item_whose_shown_check_refuses_fails_the_gate_in_words`; store half `crates/am-store/tests/review_store.rs::story_4_28_fail_review_with_its_open_item_fails_the_gate`, `story_4_28_fail_review_refuses_an_item_with_its_shown_record`.
- M2: `review_shown_inputs.rs::an_escalation_whose_shown_check_refuses_fails_the_gate_in_words` (a reviewer model drops the earlier output during the second review call; `max_returns: 1`).
- M3: `crates/am-e2e/tests/trust/taint_review.rs::a_rows_payload_is_shown_to_an_ai_reviewer_one_fence_per_row_with_its_id`; store half `review_store.rs::story_4_28_a_review_of_held_rows_shows_each_row_in_its_own_part`.
- M4: `review_store.rs::story_4_28_a_review_start_with_changed_row_parts_is_refused` (row not held, text, repeated, missing).
- M5: `review_store.rs::story_4_28_a_step_line_after_the_authors_instruction_is_refused` (control: `story_4_28_a_well_formed_review_prompt_is_accepted`).
- M6: `crates/am-store/tests/prompt_journal.rs::an_authors_instruction_on_a_plain_step_is_refused`.
- M7: `prompt_journal.rs::a_fence_line_whose_text_is_not_ad27s_is_refused` (plain step) and `review_store.rs::story_4_28_a_review_fence_line_with_other_text_is_refused`; byte pin `prompt_journal.rs::the_fence_text_and_the_author_heading_keep_their_bytes`.
- M8: `review_store.rs::story_4_28_an_empty_or_unheaded_authors_instruction_is_refused`.
- M9: `crates/am-engine/tests/ollama_stream_words.rs::ollama_words_are_stored_and_handed_out_as_untrusted_data`.
- M10: `crates/am-store/tests/call_tries.rs::migration_0030_marks_every_old_word_untrusted_and_changes_no_value`, `a_new_left_try_is_marked_untrusted`.
- M11: `review_store.rs::story_4_28_a_review_item_is_engine_words_and_a_failure_item_untrusted`.
- Rewritten older tests: every `InboxItemRow.body` read → `.body.words()` and every `CallRow.left_words` read → `am_store::person_words` (55 test files in am-store, am-engine, am-app, am-e2e); `SCHEMA_VERSION`/`schema_version()` 29 → 30 (capability_probes, offered_tools, document_hold, review_shown, fanout_store, review_store, handoff_store, question_answer, today_slot); `FailReview { .., item_id: None }` in `review_shown.rs`; `prompt_journal.rs::the_fence_line_ends_the_step_slot` uses `am_store::FENCE_TEXT` (was "fixed line") and its accepted plain-step prompt no longer carries an author's instruction (M6).
- Checked before the red run: with a temporary `words()` shim on `String` (removed), every rewritten target type-checked except the new API, so the red is only the missing API.

Command: `cargo build --tests --keep-going -p am-store -p am-engine -p am-app -p am-e2e --message-format short` (`cargo nextest run -p am-store -p am-engine -p am-app -p am-e2e --no-fail-fast` stops at the first crate's compile errors: `am-store` tests `review_shown`, `inbox_resolve`, `handoff_store`). Exit 101; 57 test targets fail to compile, every error naming the missing API:

```
crates/am-store/tests/review_shown.rs:653:13: error[E0559]: variant `WriteCommand::FailReview` has no field named `item_id`
crates/am-store/tests/prompt_journal.rs:1524:19: error[E0425]: cannot find value `FENCE_TEXT` in crate `am_store`
crates/am-store/tests/prompt_journal.rs:1529:41: error[E0425]: cannot find value `AUTHOR_HEADING` in crate `am_store`
crates/am-store/tests/review_store.rs:3926:23: error[E0433]: cannot find `ItemBody` in `am_store`
crates/am-store/tests/call_tries.rs:271:45: error[E0425]: cannot find value `person_words` in crate `am_store`
crates/am-engine/tests/ollama_stream_words.rs:239:19: error[E0433]: cannot find `ItemBody` in `am_store`
crates/am-e2e/tests/engine/review_shown_inputs.rs:347:60: error[E0599]: no method named `words` found for struct `std::string::String`
crates/am-e2e/tests/trust/taint_review.rs:632:45: error[E0599]: no method named `words` found for struct `std::string::String`
error counts: 248 `words` on String, 30 `person_words`, 7 `FENCE_TEXT`, 5 `AUTHOR_HEADING`, 4 `ItemBody`, 3 `FailReview.item_id`, 3 `untrusted`, 3 `label`/1 `row_shown` on String
```

Targets that compile fail at run time: `cargo nextest run -p am-store --test capability_probes --test offered_tools --test question_answer --test today_slot --no-fail-fast` → FAIL `capability_probes::schema_is_version_26_with_file_probes`, `capability_probes::schema_is_version_25_with_capability_probes`, `offered_tools::schema_is_version_25`, `question_answer::schema_is_version_18_and_left_reason_has_window`, `today_slot::migration_0028_is_the_schema`, each `left: 29, right: 30`.

### Phase 2 (coder, 2026-12-12)

Decisions:
- Added a `### Red run` heading above the tester's red-run paragraph (text unchanged): the repo's tests-first hook looks for a heading.
- `FailReview { item_id: Some }` accepts the held delivery's open, unclosed Review item with no `review_shown` row and no item verdict, and no review step of the producer `queued`/`running`. A finished AI review step and its escalating AI verdict are allowed (M2: the escalated item sits on an attempt that already has both). The `review.refused` audit detail gains `item` only when one is named, so the detail is unchanged for the old path.
- M5 refuses a `missing:`/`branch-key:` step line once an `Author's instruction` part has been seen; M6 refuses an author part on any attempt with no `review::producer_of`; M7 compares the fence part's text to `FENCE_TEXT` byte for byte; M8 needs the text to start with `AUTHOR_HEADING` and have non-blank text after it.
- M3/M4: `review::check_prompt` reads the held delivery's `handoff_rows` and labels each through `rows::image_label`. A `row:` part must be one of those, `Untrusted`, with no text, and appear once. When the prompt is not empty, every held row must be shown (an empty prompt is still the old store-test shape). `check_attempt_prompt` skips the "journaled input" check for a review's `row:` parts, as it already did for `input:` parts.
- `review_payload` now returns `ReviewPayload = (StepInput, Vec<Part>, usize)`, a type alias added for clippy. For rows, bytes are the sum of the edge text and each row's text; the old merged form also counted label headers, so a rows payload now counts a few bytes less toward the 1 MiB bound. `review_attempt` puts a lone `Trusted` part in the trusted slot and fences everything else in order.
- DR-313: the escalation fallback sentence is replaced by `Err(invalid(..))` naming the producer's step and step run.
- am-app: `FENCE_LINE`/`AUTHOR_HEADING` are now `am_store::FENCE_TEXT`/`AUTHOR_HEADING` (same bytes; pinned by `prompt_journal::the_fence_text_and_the_author_heading_keep_their_bytes`). A new `review_author` refuses the plan when the reviewed step's instruction is empty, blank or not found, with the words "… has no instruction to show its reviewer; set its `instruction:`. <not_done>". Unit test: `run::tests::a_reviewed_step_with_no_instruction_refuses_the_plan`.
- Display readers use `ItemBody::words()` / `person_words` (am-server inbox DTO, am-app gate and run log, am-engine escalation reason), so the bytes a person reads are unchanged.
- Test files touched beyond the red run, all mechanical with no assertion weakened:
  - `review_store.rs::migration_0029_…` still asserted `user_version == 29` after opening. The plan's 29→30 sweep had missed it; it now asserts `SCHEMA_VERSION`.
  - clippy `-D warnings` fixes in the rewritten tests: needless `&` before `.body.words()` in `retries.rs`, `loop_caps.rs`, `handoff_gate.rs`, `handoff_loop_back.rs` and `handoff_gate_resolve.rs`, and two type aliases (`RowCase` in `review_store.rs`, `ShownRow` in `taint_review.rs`).
- A local variable was renamed `after_author` (not `authored`): xtask's check-deps flags the token `authored` outside its listed sites.

Files: `crates/am-store/migrations/0030_untrusted_words.sql` (new), `crates/am-store/src/{migrations,lib,review,handoff}.rs`, `crates/am-engine/src/{review,run}.rs`, `crates/am-app/src/{run,gate}.rs`, `crates/am-server/src/inbox.rs`, and the test files named above.

Verification: `cargo nextest run -p am-store -p am-engine -p am-app -p am-server` 1625 passed; `cargo nextest run -p am-e2e` 832 passed; `just check` exit 0; `just golden` 17/17 passed, snapshot unchanged. The four fixed wordings are byte-identical: in am-app's diff the `review_repair` call moved only by re-indentation, and no literal changed. `just golden-local` on qwen3.5:9b was not run (it is the manager's job).

## Plan Change Log

### DR-314 golden-local (manager, 2026-12-12)

Not run. `just golden-local` needs a real terminal and asks the Owner's gate (and any escalated Review item) on it; answering the Owner's gate is the owner's decision, not the manager's, and this was an unattended overnight run. F1's inputs also hold no input-copied "APPROVED" line, so the run would not exercise the case without a new fixture. Left to the owner (PR Owner questions).

## Review Triage Log

### 2026-12-12 — Review pass
- verdicts: 1 findings — high 0, medium 1, low 0, false 0, maybe-false 0
- findings:
  - `[medium]` `[defer]` After a DR-293 refusal (M1, M2) the old Review item stays `open` (not closed, not expired), so `open_items()` and `/api/v1` inbox keep listing a dead item whose approve and return are refused — verified at `crates/am-store/src/review.rs` `fail_review` `Some(item)` and `Reader::open_items`. It fails closed (nothing can be approved), and it is the plan's recorded conservative decision: closing it needs a new `closed` value (0019's CHECK takes only `run_cancelled`), a schema change outside DR-299 that the run's constraints forbid; filtering it out of the Inbox is a behaviour choice for the owner. Deferred as an owner question.

## Design Notes

Payload rows in a review prompt (M3), in order after the step-slot lines: `Untrusted "<delivery label>"` (edge text: "The rows of table … : row:t/<id>@1, row:t/<id>@1"), then `Untrusted "row:t/<id>@1"` (row_shown = (id, 1)), one per row. The store derives the allowed row labels from `handoff_rows` via `image_label`; it never reads row text.

## Verification

**Commands:**
- `cargo nextest run -p am-store -p am-engine -p am-app -p am-server` -- expected: all pass
- `cargo nextest run -p am-e2e` -- expected: all pass (engine and trust directories included)
- `just check` -- expected: green
- `just golden` -- expected: green, snapshot unchanged or re-pinned with reason
- `git diff <baseline> -- crates/am-app/src/run.rs | grep -n "REVIEW_INSTRUCTION\|FAN_IN_REVIEW_INSTRUCTION\|AUTHOR_BELOW\|AUTHOR_ABOVE"` -- expected: no changed literal

## Auto Run Result

- Summary: DR-293 refusals fail the gate in words (both drop sites); DR-294 held rows shown one fenced part each with id/version outside, store check accepts exactly the held rows; DR-304 store check refuses author part on non-review, step line after author, empty/unheaded author, any other fence text; DR-313 invented fallback removed (error instead); DR-299 migration 0030 marks left_words and Failure item words untrusted at rest, read back as `UntrustedData` (`CallRow.left_words`, `ItemBody`), display unchanged; am-app refuses a review plan with no author instruction.
- Files: migration 0030 (new); am-store lib/review/handoff/migrations; am-engine review/run; am-app run/gate; am-server inbox; 62 test files.
- Size: code 391 added / 90 removed (10 src files + migration); tests 1,856 added / 244 removed.
- Review: one quick lens (Opus), 1 finding: medium, deferred as owner question (dead Review item left open after a DR-293 refusal). No patches, so no second round.
- Follow-up review recommended: false (no patched entries).
- Verification: `just check` exit 0; `just golden` 17/17, snapshot unchanged (no re-pin); 1625 + 832 tests passed (phase 2).
- Not done (owner): DR-310 and DR-314 wording (AD-42/AD-27 bound); golden-local rerun (needs the owner's terminal and gate answer).
- Residual risk: a review journaled before this change with a merged rows part fails closed on resume; rows payload bytes count slightly lower toward 1 MiB (no label headers).
