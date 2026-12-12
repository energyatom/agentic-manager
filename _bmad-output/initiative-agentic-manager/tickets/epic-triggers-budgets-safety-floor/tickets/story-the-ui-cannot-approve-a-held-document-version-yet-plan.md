---
title: 'The UI cannot approve a held document version yet (with DR-317)'
type: bugfix
ticket: '29'
created: '2026-12-12'
status: built
baseline_revision: '8f72f1e4d263594505752062ea4fa8e404929653'
route: oneshot
route_source: auto
risk: high
review: quick
review_source: pinned
lenses_ran: [quick]
review_loop_iteration: 0
followup_review_recommended: false
context: []
warnings: []
deferred:
  - summary: >-
      Ticket verify (2) and (3) assume the UI route resolves hand-off Review items; it never has (409 not-waiting).
    evidence: |-
      check() in crates/am-server/src/inbox.rs requires the item's step to be waiting_human; a hand-off Review item names the producer, which is waiting_review. Owner question on the PR; widening the UI's resolve rights was not decided in an unattended run.
    location: >-
      crates/am-server/src/inbox.rs check()
    severity: medium
---

<intent-contract>

## Intent

**Problem:** `POST /api/v1/inbox/{id}/resolve` (UI class) can approve a Review item that holds an `awaiting_review` document version (a person-reviewed document hand-off, or one an AI review escalated), making current a version the person was never shown (the UI's `GET /api/v1/inbox/{id}` returns the producing attempt's final message, not the held text). AD-42 *Approving a held version in the UI* and AD-29 *UI reads* (DR-315) say only `agentic gate` approves such an item until story 6.7. Separately (DR-317), in `agentic gate` an empty line at a prompt moves on to the next item instead of re-asking.

**Approach:** In the resolve route's pre-checks (`crates/am-server/src/inbox.rs`, `check`, same read transaction, before any write), refuse `decision: approve` on a Review item whose producer step run holds a held document version, as `422 decision-not-allowed` in AD-14's envelope with words including "approve in the terminal for now"; return, reject, and approve of an item with no held version are unchanged. In `agentic gate` (`crates/am-app/src/gate.rs`), an empty line at a choice or text prompt re-asks the same prompt, once per empty line; the page prompt (Return = next page) and the optional-note prompt (Return = none) keep their stated meaning.

## I/O & Edge-Case Matrix

| Scenario | Input / State | Expected Output / Behavior | Error Handling |
|----------|--------------|---------------------------|----------------|
| Held version, approve via UI route | person-reviewed `document:` hand-off waiting; POST approve | 422 `decision-not-allowed`, words include "approve in the terminal for now"; item open, no verdict, no audit entry, version `awaiting_review` and not current, run/steps/items unchanged | refusal, nothing written |
| Escalated held version, approve via UI | AI review escalated (tainted item), POST approve with `confirmItemId` | same refusal, same nothing-changed checks | refusal |
| Held version, return or reject via UI | POST return with note, or reject | as before this story: 409 `not-waiting` (the route has never resolved a hand-off's Review item, whose producer is `waiting_review`), nothing changed, never the held words | owner question on the PR |
| Output hand-off review, approve via UI | person-reviewed `payload: output` hand-off; POST approve | as before: 409 `not-waiting`, nothing changed, never the held words | owner question on the PR |
| No held version, approve via UI | step gate after a document step (version `unreviewed`); POST approve | 200 applied; version stays current | none |
| `agentic gate` approve of held version | existing CLI path | approves; shown version becomes current (unchanged; regression guard) | none |
| DR-317: empty line(s) then a real answer | gate prompt; type "", "", "a" | prompt shown 3 times; item approved; no other item shown in between | none |
| DR-317: empty line then end of input | two open items; type "" then input ends | prompt re-asked; second item never shown; nothing written | ends as a closed terminal does today |

</intent-contract>

## Implementation Notes

Oneshot: about 60 lines of code in two files (the route's held-version check, a re-ask loop in `Gate::ask`), with tests in `crates/am-e2e/tests/trust/` and `crates/am-app/tests/`.

Decisions (engineering calls inside the ticket, recorded per owner standing rules):
- Held-version test in the route: the item is a Review whose run has a delivery from the item's producer step run with `review = held` naming a document payload, or whose producer step run's own document version is `awaiting_review` (`Reader::document_version_of`, data-free). Both read only ids and states; no new reader of held text (AD-29). Either condition refuses (conservative).
- Envelope code: the existing `decision-not-allowed` (422), so the UI needs no new code; words name `agentic gate <id>` and say nothing was written.
- Order: the held-version refusal comes before `confirm-required`, so a tainted escalated item with `confirmItemId` gets the meaningful refusal.
- DR-317 scope: the re-ask applies to every `ask` whose empty answer had no stated meaning (the decision prompt, the tainted-id prompt, the return-past-limit `y`, `reject` confirmation, the return note, the Question answer, the choice key). The page prompt (empty = next page) and the optional note (empty = none) read through the unchanged one-shot read.

### Red run

2026-12-12, before any `src/` change:

`cargo nextest run --no-fail-fast -p am-e2e --test rule_15_inbox_held_version -p am-app --test gate_cli --test review_gate_display`

```
Summary [7.504s] 61 tests run: 55 passed, 6 failed, 0 skipped
FAIL am-app::gate_cli an_empty_line_at_a_follow_up_prompt_re_asks_it
  gate_cli.rs:3641: left: 1 right: 2 ("Type reject to reject it" ... "Not rejected; nothing was written.")
FAIL am-app::gate_cli an_empty_line_never_moves_on_to_the_next_item
  gate_cli.rs:3613: left: 1 right: 2 ("An empty line decides nothing; nothing was written." then the Failure item is shown)
FAIL am-app::gate_cli an_empty_line_re_asks_the_same_prompt_and_a_real_answer_still_works
  gate_cli.rs:3574: the prompt, then once per empty line: left: 1 right: 3
FAIL am-e2e::rule_15_inbox_held_version approving_a_persons_held_version_from_the_ui_is_refused_and_changes_nothing
  server.rs:141: left: 409 right: 422 {"code":"not-waiting",...}
FAIL am-app::review_gate_display agentic_gate_still_approves_a_held_version_and_makes_it_current
  review_gate_display.rs:637: the prompt, then once more for the empty line: left: 1 right: 2
FAIL am-e2e::rule_15_inbox_held_version approving_an_escalated_held_version_from_the_ui_is_refused_and_changes_nothing
  server.rs:141: left: 409 right: 422 {"code":"not-waiting",...}
```

Finding from the red run: the ticket's premise that the UI route "can approve" a held version does not hold in the code. `check()` requires the item's step to be `waiting_human`, and a hand-off's Review item names the producer, which is `waiting_review`, so the route answers every hand-off Review item (held or output payload, any decision) 409 `not-waiting` and has never resolved one. Making return, reject or an output approve go through would widen what the UI class resolves, which the ticket does not ask for in so many words and which this unattended run may not decide (security/permissions). Conservative choice: the route still refuses them as before; the new refusal puts the held-version approve's "approve in the terminal for now" ahead of `not-waiting`; verify (2) and (3) are pinned as "as before" and the owner question goes in the PR body.

## Plan Change Log

- 2026-12-12, before any `src/` change (red run finding above): matrix rows "Held version, return via UI", "Held version, reject via UI" and "No held version (output payload), approve via UI" were written from the ticket's premise (they go through with 200); the code refuses all three `not-waiting`. Rows restated to "as before" plus a step-gate approve with no held version that does go through. Avoids silently widening the UI's resolve rights. KEEP: the held-version approve refusal and its nothing-changed checks.

## Review Triage Log

### 2026-12-12 — Review pass (round 1, Opus)
- verdicts: 7 findings — high 0, medium 3, low 1, false 1, maybe-false 0 (plus 1 no-defect note)
- findings:
  - `[medium]` `[defer]` Verify (2) not met: UI return/reject on a held item answer `not-waiting` instead of going through — real against the ticket text; the route has never resolved a hand-off Review item. Making it do so widens what the UI class resolves; the caller's run instruction is to take the conservative behaviour and ask the owner, so it is an Owner question on the PR, not decided here.
  - `[medium]` `[defer]` Verify (3) not met for an output hand-off approve (same root cause) — same Owner question; the no-held-version approve that does go through today (a step gate) is tested instead.
  - `[medium]` `[defer]` Narrowing verify items in the plan instead of a REPLAN — same root cause; the run instruction forbids ticket edits and orders conservative behaviour plus an Owner question, so the PR carries it to the owner and Sofia before merge (the PR is not merged).
  - `[low]` `[reject]` The refusal only rewords an existing `not-waiting` refusal — true today; kept as the guard AD-42 names, ahead of any later change that lets the route resolve `waiting_review` items. Stated in the PR body.
  - `[medium]` `[patch]` Refusal text "Return and reject are unchanged" misleads, as the UI cannot return or reject these items — fixed: the words now say `agentic gate <id>` can also return or reject it.
  - `[false]` `[reject]` `just golden` not checked — run after the patch: 17 passed.
  - DR-317 `gate.rs`: no defects found.

### 2026-12-12 — Review pass (round 2, Opus)
- verdicts: 3 findings — high 0, medium 0, low 3, false 0, maybe-false 0
- findings:
  - `[low]` `[patch]` gate.rs module doc still said an empty line gives up on the item — doc corrected (re-ask; page pause and optional note excepted).
  - `[low]` `[patch]` `holds_a_version` fails closed with the held words on a read error — kept failing closed; doc comment now says so.
  - `[low]` `[patch]` comment claimed the held check runs ahead of every check; it runs after the body checks — comment corrected (ahead of confirm and waiting checks).

## Auto Run Result

- Change: the UI-class resolve route refuses `approve` on a Review item holding a document version (`awaiting_review`, or a held hand-off delivery with a document payload; escalated items included) with 422 `decision-not-allowed` and words including "approve in the terminal for now", writing nothing; `agentic gate` re-asks a prompt on an empty line (DR-317), page pause and optional note excepted.
- Files: `crates/am-server/src/inbox.rs` (held check), `crates/am-app/src/gate.rs` (`ask` loop over `ask_once`), `crates/am-e2e/tests/trust/rule_15_inbox_held_version.rs` + `crates/am-e2e/Cargo.toml` (trust test), `crates/am-app/tests/gate_cli.rs` and `review_gate_display.rs` (DR-317 and gate-approve tests).
- Review: 2 rounds (Opus). Round 1 patched one medium (misleading refusal words), deferred three mediums with one root cause to the owner (verify (2)/(3): the route has never resolved a hand-off Review item, see Red run finding), rejected one low and one false. Round 2 patched three lows (docs and comments).
- Follow-up review recommended: false (one medium patched, no high).
- Verification: red run logged; `just check` green; `just golden` 17/17; the three test targets plus rule_15_inbox, review_cli and review_escalation_cli green.
- Residual risk: until the owner answers, the UI cannot return or reject a hand-off Review item or approve an output hand-off's (409 `not-waiting`, as before this story); the new refusal changes words, not reachability, until the route accepts `waiting_review` items.

## Verification

**Commands:**
- `cargo nextest run -p am-e2e --test rule_15_inbox_held_version` -- expected: all pass
- `cargo nextest run -p am-app --test gate_cli` -- expected: all pass
- `just check` -- expected: green
- `just golden` -- expected: green, snapshot unchanged
