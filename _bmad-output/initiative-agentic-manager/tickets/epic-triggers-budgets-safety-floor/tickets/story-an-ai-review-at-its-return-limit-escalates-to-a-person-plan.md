---
title: 'An AI review at its return limit escalates to a person'
type: feature
ticket: '26'
created: '2026-12-09'
status: built
baseline_revision: 'd0305e1'
route: full
route_source: manager
risk: high
review: 'none'
review_source: 'pinned'
lenses_ran: []
review_loop_iteration: 0
followup_review_recommended: true
context:
  - '{project-root}/_bmad-output/initiative-agentic-manager/architecture-agentic-manager/architecture-agentic-manager.md'
warnings: []
deferred: []
---

<intent-contract>

## Intent

**Problem:** An AI reviewer that returns a hand-off past its `max_returns` fails the run ("The review of step report returned it too often"), even when its returns were for a fault in the author's inputs (golden-local all-qwen3.5:9b run 01a259be).

**Approach:** AD-42 *Escalation to a person* (amended 2026-12-09, PR #124): the AI return past the limit is journaled as the AI's verdict and raises, in the same transaction, one Human-only Review item on the held delivery and version (the person-reviewer path of epic 3 story 16, reused: `review_delivery`, the gate-only reader, `ApplyResolution`). The person's approve, return or reject is a second verdict on the same producing attempt, so a forward migration relaxes `review_verdicts`' one-verdict-per-attempt rule for this case only. Both review instructions gain the owner's sentence.

## Boundaries & Constraints

**Always:** only a judgement of return (an unclear reply after its repair included) escalates; provider failure, overflow, timeout, missing grant and the 1 MiB bound still fail the gate. Only `Actor::Human` resolves the item (3.4's resolve and its apply, unchanged). The item is tainted; every AI note is shown fenced and escaped as untrusted data. The person's return note is a Human `gate_note` (TrustedInput), not counted against `max_returns`; later drafts of that hand-off go to the person, never to the AI, in this run. Each verdict is its own row, the person's with `Actor::Human`.

**Never:** a config field or `is_widening` change; an AI verdict that resolves the item or releases the hand-off after escalation; a second read path to a held version; department vocabulary in `crates/`; a new crate or dependency; a planning-document edit.

## I/O & Edge-Case Matrix

| Scenario | State | Expected |
|---|---|---|
| AI returns max+1 times | max 2, 3 returns | 3rd return journaled (return_no 3), delivery still held, producer `waiting_review`, one tainted Review item on it, no Failure item, run waits |
| unclear past max | max 0, unclear after repair | as above (verdict `unclear`) |
| person approves | escalated item | second verdict (Human), delivery approved, producer succeeded, version current, hand-off delivered |
| person returns | escalated item | second verdict `return` (Human), producer looped back with a `gate_note`, not counted; next draft held and sent to a Review item for the person, no `.review` step run |
| person rejects | escalated item | Failure item, run failed |
| failure kinds | provider failure, timeout, overflow, reach, size | gate fails with a Failure item as before |
| forged resolver | Seat or System in `resolved_by` | `ApplyResolution` refused, nothing written |
| AI after escalation | `StartReview` on a later attempt, an AI verdict row | refused by the writer and by a trigger |
| AI pin, no escalation | `RaiseReviewItem` on an AI gate | refused (writer and trigger) |

</intent-contract>

## Code Map

- `crates/am-store/migrations/0029_review_escalation.sql` -- rebuild `review_verdicts` (column UNIQUEs on the producer and the delivery become one-AI and one-person partial indexes plus a trigger allowing the person's after an AI return past the limit); triggers: no AI verdict after escalation, no Review item on an AI pin before it.
- `crates/am-store/src/review.rs` -- `commit` escalates with a Review item; `start`/`raise_item`/`apply_person` know the escalated gate; `Reader::{review_escalated, escalation_notes}`.
- `crates/am-engine/src/review.rs`, `gate.rs`, `run.rs` -- the escalation item's words; later drafts to the person; no past-max Failure on an escalated item's return; a review note is read from the AI verdict.
- `crates/am-app/src/run.rs` (instructions), `gate.rs` (notes display, no past-max warning when escalated), `golden_local.rs` (waits at a Review item).
- `crates/am-api/src/lib.rs`, `crates/am-server/src/inbox.rs` -- the item detail carries the AI notes.
- `docs/3.13-golden-local-checklist.md`, `fixtures/golden/f1/snapshot.txt` (instruction bytes only).

## Tasks & Acceptance

**Execution:**
- [ ] tests first (store, engine, trust, am-app, am-server), red run logged below
- [ ] migration 0029 and the store
- [ ] engine
- [ ] am-app, am-api, am-server, docs
- [ ] golden snapshot re-pin (instruction bytes)

**Acceptance Criteria:**
- Given the ticket's verify (1) to (8), when `just check` and `just golden` run, then both pass.

## Design Notes

- Escalated is derived, not stored: a gate is escalated in a run when an AI return or unclear verdict of it has `return_no > max_returns` (the store's `review_escalated`). No new column on `inbox_items`; an escalation item is a hand-off Review item whose pinned review is not a person's.
- The escalation is one transaction (`CommitReview` with a Review item instead of a Failure item), so a kill leaves either the AI review still running or the item open.
- The person's return on an escalated item records `return_no` as the person's own count on that gate (1, 2, ...); it is not compared with `max_returns`.
- The escalation item is always tainted: it shows AI reviewer text, which is untrusted data whatever the review's own taint.

## Implementation Notes

### Red run

2026-12-09, on baseline d0305e1 with only test files changed (no src edit):

- `cargo nextest run -p am-store` (the eight files with SCHEMA_VERSION pins): 152 run, 9 failed — every `schema_is_version_*` / `migration_00NN_is_the_schema` pin now expects 29 (the schema is 28). `review_store` does not compile: `Reader::review_escalated` and `Reader::escalation_notes` do not exist.
- `cargo nextest run -p am-e2e --test review_escalation --test review_gate`: 27 run, 5 failed — the all-9B replay (`the_all_9b_case_escalates_and_a_persons_approve_completes_the_run`: the run fails at the third return instead of waiting), the person's return and reject variants, `returns_past_max_returns_escalate_to_one_review_item` and `an_unclear_verdict_past_max_returns_escalates_and_never_approves`. The provider-failure and timeout-at-the-limit cases pass (they pin behaviour that must not change).
- `review_escalation_human_only` (trust) does not compile: no `review_escalated`, `escalation_notes`, `InboxItemDetailDto::review_notes`.
- `cargo nextest run -p am-app --test review_escalation_cli --test review_instruction_cli --test golden_local`: 42 run, 5 failed — both `*_hold_the_inputs_fault_sentence` (the sentence is absent), both `review_escalation_cli` tests (the run fails, no Review item), and `an_escalated_review_waits_for_the_owner_and_says_how_to_answer_it` (golden-local exits 1 with "the run did not succeed").

### Built

- Store: migration 0029 rebuilds `review_verdicts` (same columns and CHECKs; the column UNIQUE on `producer_step_run_id` and `delivery_id` becomes four partial unique indexes: one AI verdict and one item verdict per attempt and per delivery), recreates its five triggers and index word for word, drops and recreates 0022's `step_inputs_review_note_edge` word for word around the rename, and adds three triggers: a second verdict on an attempt only from the Review item its AI verdict escalated to; no AI verdict on an escalated gate; no hand-off Review item on an AI gate before it escalated. `CommitReview` past `max_returns` takes a Review item (not a Failure item), keeps the hold, raises the item tainted, audits `review.escalated`; `StartReview`/`CommitReview` refused once escalated; `RaiseReviewItem` allowed on an AI gate only once escalated (tainted floor); `apply_person` on an escalated gate numbers the person's returns on their own, never past max, and a reject names the person. Reader: `review_escalated`, `escalation_notes` (`EscalationNote`).
- Engine: `commit_review` escalates (Review item in engine words, no reviewer note in them; the item's shown record written; run waits); `drive_review` sends every later draft of an escalated gate to the person; `gate::apply_resolution` passes no `past_max` on an escalated gate; `run.rs` reads a review note only from an AI verdict.
- am-app: the sentence appended to both review instructions; `agentic gate` shows each AI note in its own untrusted fence with its return number and attempt (escaped, paged), says how often the AI returned it, and gives no past-the-limit warning on an escalated item; golden-local treats an open Review item as waiting (asks it), and ends a run waiting there with "the run is waiting for your Review item <id>; answer it with `agentic gate --project <root>`" and exit 0; checklist line and docs/3.13-golden-local-checklist.md updated.
- API/server: `InboxItemDetailDto.reviewNotes` (`ReviewNoteDto`), filled from `escalation_notes`.
- Golden snapshot re-pinned: only report.review's instruction (804 → 916 bytes) in 4 lines.
- Tests changed after the red run: `review_escalation_human_only` forged-resolver test restructured (the raw reset to `open` is refused by 0008's triggers, so each forgery gets its own project); `review_escalation_cli` checks the warning's prompt words, not "past its max_returns" (the item body says it); golden-local escalation test feeds 200 skip lines (golden-local re-asks up to its limit); existing tests updated for the new behaviour: `document_hold` (0029 rebuilds review_verdicts; "return past max" case removed), `review_human_only` H9 (unclear past max 0 now escalates).
- Also updated for the new behaviour after the full run: `review_round2` item 4 and `structured_output` (an unclear past `max_returns` 0 escalates instead of failing).
- web/src does not exist (web/ has no Inbox UI), so nothing to show there.

### Review round 1 red run

2026-12-09, on 26ddd78 with only test files changed (no src edit):

- Item 1 (escalated item has no due time; manager default): `review_store::escalation_the_item_has_no_due_time_and_never_expires` fails (the escalated item is listed overdue); `review_escalation::the_ai_reviews_timeout_never_bounds_the_persons_escalated_item` fails (past 10 minutes the drive expires the item and fails the run). `a_plain_person_items_timeout_still_expires_it` passes (pins today's behaviour).
- Item 2 (golden-local waiting words only for an escalated item): `golden_local::a_skipped_plain_gate_still_says_the_run_did_not_succeed` fails (exit 0 and the waiting words on F1's plain `approve` gate).
- Item 3: `review_store::escalation_a_raw_ai_verdict_on_a_later_attempt_is_refused_by_its_trigger` passes on the current schema and matches the trigger's own words; mutation check: with `review_verdicts_no_ai_after_escalation` deleted from 0029 it fails (migration restored after).
- Item 4: `review_store::escalation_an_unshown_escalating_return_fails_and_makes_no_review_item` passes (pins that the store makes no Review item and fails the gate). The engine path is not reachable from an engine test: the engine records the review's shown record from the same producing attempt it commits, and the record never changes, so a mismatch needs a forged record mid-run; the engine fix (re-read the item before waiting) is guarded by the store test.

### Review round 1 fixes

1. An escalated item has no due time: `in_time` ignores the timeout on an AI pin, `overdue_reviews` lists only person-pin items, `expire` refuses an escalated item, and the gate-only reader's due check applies only to a person pin. The engine's lazy expiry follows (it reads `overdue_reviews`). A plain person reviewer's item keeps its timeout.
2. golden-local prints the waiting words and exits 0 only when the open Review item is on a gate whose AI review escalated (`review_escalated`); any other open item keeps "the run did not succeed", exit 1.
3. Store test for the `review_verdicts_no_ai_after_escalation` trigger's own words; the mutation check fails it.
4. `commit_review` re-reads the escalation item after the commit; when the store failed the gate instead (unshown inputs), the step ends Failed naming the store's Failure item, never Waiting on an item that does not exist.

`just check` exit 0 and `just golden` 17/17 after the fixes.

## Plan Change Log

## Review Triage Log

## Verification

**Commands:**
- `just check` -- expected: green
- `just golden` -- expected: green

`just check` exit 0 and `just golden` 17/17 green on 2026-12-09.
