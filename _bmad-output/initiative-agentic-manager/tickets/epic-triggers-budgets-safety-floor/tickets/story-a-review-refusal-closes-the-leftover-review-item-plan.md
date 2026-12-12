---
title: 'A review refusal closes the leftover Review item, and the repair turn names the author''s instruction'
type: feature
ticket: '30'
created: '2026-12-13'
status: done
baseline_revision: '31b5241'
route: full
route_source: auto
risk: high
review: quick
review_source: pinned
lenses_ran: []
review_loop_iteration: 2
followup_review_recommended: false
context:
  - '{project-root}/AGENTS.md'
  - '{project-root}/docs/owner-standing-rules.md'
warnings: []
deferred: []
---

<intent-contract>

## Intent

Story 4.30 (tickets.toml entry 30, the spec): after a DR-293 refusal the leftover
Review item can be closed by a new closed value, by a person only; the AI-review
repair turn says nothing is "below" when it stands in an earlier message.

## Boundaries & Constraints

- Closing is Human-only (AD-28; ticket: "no engine path resolves it", "no engine
  command or non-Human caller can set the value"). So the refusal itself does NOT
  close the item: a person closes it (`agentic gate` `d`, or the Inbox route's
  `dismiss`). Raised as owner question 1.
- The migration is additive (new columns and triggers on `inbox_items`; no table
  rebuild, no data copy). 0019's `closed` column has a CHECK that SQLite cannot
  widen without a rebuild, so the value lives in its own column and every reader
  sees it as `closed = review_refused`.
- A close decides nothing: status, decision, note, resolver, taint, title and body
  stay. The run stays as 4.28 left it.
- Repair parts keep their types (Instruction / AssistantText); first message and
  fence line unchanged.
- No dependency, no AD/PRD/UX change, nothing based on story/4-4.

</intent-contract>

## I/O & Edge-Case Matrix

| # | Input / state | Expected |
|---|---|---|
| 1 | Resume refusal (M1) leftover, person dismisses | closed `review_refused`, at/by set, status open, no decision, words unchanged, not in open items, run failed |
| 2 | Escalation refusal (M2) leftover | same as 1 |
| 3 | Leftover, approve/return/reject | refused with the words of today, nothing written |
| 4 | Closed leftover, any decision again | refused: closed, review refused |
| 5 | Review item still waiting, dismiss | refused, nothing written |
| 6 | Raw SQL: other value, wrong item, change after close | aborts |
| 7 | Leftover with a timeout, past due | not expired; `expire_overdue` does not fail |
| 8 | Schema-35 store | opens at 36 behind the pre-migration copy, rows kept, new columns NULL |
| 9 | `agentic gate` on a leftover | shows title and body, offers only close or skip |
| 10 | Inbox route dismiss on a leftover | 200, `closed: reviewRefused` |
| 11 | Review repair turn | no "below"; names the first message; types kept |
| 12 | Store: review repair with old wording / new wording | refused / accepted |

## Code Map

- `am-store`: migration `0036_review_refused_close.sql`; `review.rs` (leftover
  predicate, `overdue_reviews`, repair wording check); `lib.rs` (`ITEM_COLUMNS`,
  `open_items`, `resolve_item`, `closed_words`, `check_repair`).
- `am-app`: `gate.rs` (leftover display and close; closed words), `run.rs`
  (`review_repair`).
- `am-server`: `inbox.rs` (dismiss a leftover, `closed` word), `envelope.rs`.
- `am-api`: doc comment of `closed`.

Size estimate: about 220 code lines, about 450 test lines. Built: about 290 code lines
(migration included), about 720 test lines.

## Tasks & Acceptance

- [x] Acceptance tests (matrix), run red, red run logged below
- [x] Implementation
- [x] `just check`, `just golden`

## Implementation Notes

### Red run (2026-12-13, before any change to shipped code)

The only edit under `src/` was a test added to `am-server/src/inbox.rs`'s `mod tests`.
`cargo nextest run --no-fail-fast` with:

- `-p am-store --test review_store`: does not compile, `no method named
  review_refused_leftover found for struct Reader` (3 errors).
- `-p am-store --test review_refused_migration`: 1 failed
  (`SCHEMA_VERSION` is 35, not 36).
- `-p am-app --test review_instruction_cli --test gate_review_inputs`: 21 run,
  15 passed, 6 failed (the gate test on the leftover; the repair still says
  "below": `a_{single_step,fan_in}_reviews_repair_says_nothing_is_below`,
  `..._hold_the_supported_sentences`, `..._never_offer_branch`).
- `-p am-server story_4_30`: 1 failed: `{"code":"decision-not-allowed",
  "message":"A Review item takes approve, return, reject, not `dismiss`."}`.

### Built

- The close is Human-only through the existing `resolve_inbox_item` (a `dismiss`
  of a leftover), so no `WriteCommand` and no engine path can make it; the
  database triggers also refuse a close by no person or on any other item.
- Also fixed on the way: a leftover on a person review with a `timeout` was still
  listed overdue once past due, and expiring it was refused, which failed
  `agentic gate` and `resume`. `overdue_reviews` now lists held hand-offs only.
- Added after the implementation (not part of the red run): the leftover close at
  the end of 4.28's two real engine refusals (`review_shown_inputs`).
- Existing tests changed: the schema version pins (35 to 36); the e2e rig's review
  instruction (it is sent again as the repair, which the store now checks);
  `review_fence_replay`'s pinned repair words.
- `just golden` unchanged: nothing re-pinned.

## Review Triage Log

### Round 1 (one fresh Sonnet reviewer on 60161c9; no high)

- Medium, fixed: `agentic status` printed a closed leftover as `open`.
  `item_line` now prints `closed (review refused)` or `closed (run
  cancelled)`; asserted in `gate_review_inputs.rs`.
- Low, recorded: `inbox.rs` answers a Budget answer on a closed Review item
  with `run-cancelled` whatever closed it; the wording is wrong for a
  review refusal, and nothing is changed by the request.
- Low, recorded: the server's watcher compares an item's `status` only, so
  a close sends no `inbox.updated` event; the web page is still the spike.

### Round 2 (one fresh Sonnet reviewer; the last)

- Nothing at medium or above.

## Verification

- `just check`
- `just golden`

## Auto Run Result

PR #153, not merged. `just check`: 3615 passed, 8 skipped. `just golden`:
17 of 17. golden-local not run. Story and review fix: 60161c9, 8618e5a.
The owner questions are in the PR body. `story/4-4` also adds a migration
numbered 0036: whichever merges second renumbers to 0037 and moves the
schema version pins.

Owner, 2026-12-13, both questions accepted as recommended: only a person closes
the leftover item; a tainted leftover is closed without typing its id.

After 4.4 merged (main 98d40a3), main was merged into this branch: this
story's migration is `0037_review_refused_close.sql` (4.4 took 0036), so the
schema is 37 and the matrix's row 8 reads "schema 36 opens at 37". No code
changed beyond the renumber and the version pins.
