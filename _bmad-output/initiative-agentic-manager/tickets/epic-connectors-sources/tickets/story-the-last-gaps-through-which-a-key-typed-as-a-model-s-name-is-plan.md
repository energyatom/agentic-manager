---
title: "The last gaps through which a key typed as a model's name is stored or shown"
type: bugfix
ticket: 67
created: '2027-01-02'
status: built
baseline_revision: '74f4c141053b086053a0e7cf5f2e96fd7b71d6b2'
route: full
route_source: pinned
risk: high
review: quick
review_source: pinned
lenses_ran: [quick]
review_loop_iteration: 0
followup_review_recommended: true
context: []
warnings: []
deferred: []
source_seal: b7830b6fc42d265070b066851a2618b48dbfb1e5f79f054739e6384f08a03e02
---

<intent-contract>

## Intent

**Problem:** Story 49 left five gaps (DR-660). On main, its last commit already closed (1) a Proposal that removes a key-shaped field under `model`, (2) the audit words a resume takes from an old overflow row, and (3) a key typed as a field's name. Still open: (4) the answers that feed the model pickers carry the raw key-shaped name in their `model` values, and (5) a resume takes the first of two models of one Account that are both stored as the marker, so it can go on with a model the run was not on.

**Approach:** Guard (1) to (3) with the tests they lack. For (4) every picker answer gives the marker, and a pick of the marker is refused. For (5) a resume that cannot tell which model the last try was on sends nothing, fails the step and asks the person in the Inbox.

## Boundaries & Constraints

**Always:** the one rule (`key_shaped_model`) and the one marker (`shown_model`, `MARKER`); canary values only; the writer's own refusal of a raw key-shaped name stays as it is; a run whose link can be told goes on as before.

**Never:** no migration, no stored row rewritten or deleted, no new stored field, no change to what is charged, no change of an API type or of `web/src`, no new words on the page; nothing in `run.rs`, `serve.rs`, `am-store/src/lib.rs` or `department.rs` (stories 65 and 66).

## I/O & Edge-Case Matrix

| Scenario | Input / State | Expected Output / Behavior | Error Handling |
|----------|--------------|---------------------------|----------------|
| Remove a real entry | Proposal that removes `fallback`, `models/0`, `model/model` | Accepted | None |
| Old overflow row | `context_overflows.model` holds a canary, answer Use fallback, resume | The new audit entry holds the marker | None |
| Picker of a key-shaped model | A seat's model and fallback, the company default, a price hold a canary | The whole JSON holds no canary; `current.model` is the marker; one marker row per Account | None |
| New seat's roles, org page, Account card | The company default or a seat's model holds a canary | The marker | None |
| A pick of the marker | Model, fallback or a new seat with `[redacted]` | Refused in the words for a key; no file changes | `Invalid` |
| A test of the marker | `[redacted]` | Refused; nothing is sent or stored | `Refused` |
| Two hidden models, one Account | Killed in a call, then resumed | Step and run fail, no model is called, the Inbox says why | Words without a name |
| The same, older rows | The rows hold the raw names | Goes on with the same model | None |
| The same, two Accounts | | Goes on with the same model | None |
| One hidden model | | Goes on with it | None |
| Overflow answered after such a call | The overflow's link index is stored | Goes on with the link after it | None |

</intent-contract>

## Code Map

- `crates/am-app/src/model_desk.rs` -- the picker's rows, current and fallback; "Test this model"
- `crates/am-app/src/config_edit.rs` -- `model_edit`, where both the plan and the write of a pick begin
- `crates/am-app/src/org_desk.rs`, `org.rs` -- the new-seat dialog's roles and its pick; the org's seats
- `crates/am-app/src/accounts.rs`, `accounts/card.rs` -- the words for a key; the card's list of models
- `crates/am-engine/src/resume.rs` -- `link_of`, `rebuild`, `resume_step`
- `web/src/sheet/ModelPicker.tsx`, `ModelSection.tsx` -- read only: they compare Account and model of two answers

## Tasks & Acceptance

**Execution:**
- [x] `crates/am-store/tests/key_models.rs` -- a Proposal that removes a real entry is accepted -- guard of (1)
- [x] `crates/am-e2e/tests/engine/resume_question_answer.rs` -- an old overflow row; an overflow after a hidden call -- (2), (5)
- [x] `crates/am-e2e/tests/engine/resume_attempt.rs` -- the resume rows of the matrix -- (5)
- [x] `crates/am-app/tests/model_desk.rs`, `org_desk.rs`, `org_source.rs`, `accounts_card.rs` -- the picker rows of the matrix -- (4)
- [x] `crates/am-app/src/{model_desk,config_edit,org_desk,org,accounts}.rs`, `accounts/card.rs` -- the marker out, the marker refused -- (4)
- [x] `crates/am-engine/src/resume.rs` -- a link that cannot be told fails the step -- (5)

**Acceptance Criteria:**
- Given a seat whose file holds a key as its model, when another field of its card is saved or the shown model is chosen again, then the model in the file is unchanged.

## Implementation Notes

### State of the five points on main (74f4c14)

- (1) closed: `am-store/src/model_names.rs` reads the path of every op, a remove too, and masks the journaled call.
- (2) closed: `resume.rs` uses `shown_model` for the overflow row's name, and the store's audit command masks its arguments.
- (3) closed: `am-config/src/key_models.rs` walks the keys of a map; its tests and the trust test exist.
- (4) and (5) open.

### Red run

2027-01-02, tests only, no source changed (long JSON cut to `…`):

```text
        FAIL [   3.019s] ( 69/189) am-app::accounts_card the_default_model_and_the_prices_day_show_for_the_open_project
      left: ["example-large", "sk-Q7zcanary9"]
     right: ["[redacted]", "example-large"]
        FAIL [   2.902s] (114/189) am-app::model_desk the_picker_does_not_show_a_key_shaped_name
    {"seat":"scout",…,"current":{"account":"local-lmstudio","model":"sk-Q7zcanary9",…
        FAIL [   0.178s] (130/189) am-app::org_source the_org_does_not_show_a_key_shaped_model
      left: Some("sk-Q7zcanary9")
     right: Some("[redacted]")
        FAIL [   3.023s] (149/189) am-e2e::resume_attempt a_resume_does_not_guess_between_two_hidden_models_of_an_account
    assertion `left == right` failed: neither model is called
      left: (2, 0)
     right: (0, 0)
     Summary [  56.954s] 189 tests run: 182 passed, 7 failed, 0 skipped
```

The last one is gap (5) itself: the run was on the fallback, and the resume called link 0 twice. The other three of the seven failed first on their own setup (a project whose company file holds such a default does not open; a file that holds a key refuses every save), so they were changed and run again, still with no source changed:

```text
        FAIL [   1.824s] (1/3) am-app::model_desk the_marker_is_not_picked_or_tested
    called `Result::unwrap_err()` on an `Ok` value: SetModelPlan { diff: "…+  model: \"[redacted]\"\n…
        FAIL [   2.233s] (2/3) am-app::model_desk hidden_names_of_an_account_are_one_row
    …"rows":[{"account":"box","model":"Q7z4canary8Kd02w9KxTm31PbV5canar",…
        FAIL [   2.320s] (3/3) am-app::org_desk a_key_shaped_default_is_not_shown_and_the_marker_is_not_picked
    {"roles":[{"id":"head","name":"Head",…,"model":"sk-Q7zcanary9","modelFrom":"company default"},…
     Summary [   2.321s] 3 tests run: 0 passed, 3 failed, 59 skipped
```

Passed at once, as guards of what story 49 closed or of what must stay: the Proposal that removes a real entry (1), the overflow with an old row (2), the resumes that can tell the model, and the save of the card.

After the review the tests were made sharper, and failed on the first build:

```text
        FAIL [   0.983s] (28/75) am-app::model_desk hidden_names_of_an_account_are_one_row
        FAIL [   0.637s] (44/75) am-e2e::resume_attempt a_resume_goes_on_when_the_hidden_model_can_be_told
      left: "failed"
     right: "succeeded"
        FAIL [   0.626s] (47/75) am-e2e::resume_attempt a_resume_stays_on_the_first_of_two_hidden_models
      left: (0, "failed")
     right: (0, "succeeded")
        FAIL [   1.252s] (71/75) am-e2e::resume_question_answer an_answered_overflow_of_a_hidden_model_goes_on_with_the_next_link
     Summary [  10.079s] 75 tests run: 71 passed, 4 failed, 0 skipped
```

### Built

- `resume.rs`: `links_of_calls` gives each try's link, or the words when it cannot be told; `Rebuilt.at` carries them to `resume_step`, which fails the step before any tool or model call, unless an answered overflow holds the link.
- `model_desk.rs`, `org_desk.rs`, `org.rs`, `accounts/card.rs`: the answers give the marker. The last two are not pickers; they are one line each and showed the same name on the page.
- `accounts.rs` `hidden_model`, used by a pick, a test and a new seat.
- `web/src/sheet/ModelSection.test.tsx`: a test only. The page shows a hidden model as the current one, and choosing it again sends nothing.
- Built in the builder's own session, with no implementation subagent (a deviation from step 3, as in story 49).
- 211 tests of the changed and neighbouring files pass; clippy is clean on the four crates.

### For Sofia, not built (other files)

- `crates/am-app/src/lineage.rs:157` prints a stored model's name without `shown_model`: a row older than story 49 shows the name in `agentic lineage`.
- `crates/am-config/src/node.rs` `plain_message`: YAML's "duplicate mapping key" can name a short key.

## Plan Change Log

- 2027-01-02, review: the first build failed every resume with two hidden models on one Account. The journal has each try's kind, so most can be told. The matrix row "Two hidden models, one Account" now holds only where the tries' order does not tell the link; "a run whose link can be told goes on as before" wins. Known-bad state avoided: a run that never left its first model fails after a restart. Kept: the marker on every answer, the refusal of the marker, the failure before any call. The code was changed in place, not reverted and built again (a deviation from step 4).

## Review Triage Log

### 2027-01-02 — Review pass
- verdicts: 7 findings — high 0, medium 3, low 3, false 1, maybe-false 0
- findings:
  - `[medium]` `[bad_plan]` two hidden names on one Account always fail, also when the run never left link 0 — real: `try_kind` is journaled for each try. Fixed: `links_of_calls` follows the tries; tests for link 0, and for the one switch of a chain of two.
  - `[medium]` `[bad_plan]` a kill in the fallback call after an answered overflow fails though the overflow's row has the link — real, same cause. Fixed: the overflow's count of calls and link go into the same walk; the test now dies in that call too.
  - `[medium]` `[patch]` the one hidden row can show another hidden model's facts and still read as the current one — real. Fixed: the seat's own model is the row that stays; the test compares the row with `current`.
  - `[low]` `[reject]` choosing a hidden company default again sends the marker and shows the refusal — real and safe: a seat on the default has always sent that pick, because it names the model in the seat. No file changes, and the words say what to do. The Design Notes now say so.
  - `[low]` `[patch]` the test of a save does not say which result it expects — fixed: the writer refuses it, and the test asserts that.
  - `[low]` `[patch]` the raw bytes of the database are not read for point (2) — fixed: read after the one row that the test wrote is taken out.
  - `[false]` `[reject]` the diff touches `web/src` — a test only; the limit is on the page's code, and no page code changes.

## Design Notes

**(4) How the page shows the value in use.** It compares Account and model of `current` and of each fallback with the rows. Both sides are now the marker, so the row still reads as the current one, and choosing the seat's own model again is no change and sends nothing. (A seat on the company default has always sent that pick, to name the model itself; with a hidden default it is refused and nothing changes.) The label has read `… › [redacted]` since story 49. So no page change and no new words are needed, and nothing goes to Sally. An opaque id was not needed: a key-shaped name can never be picked (the writer refuses it), so the page needs no way to send it back.

Two hidden names of one Account would be two rows with one id, so an Account gets one such row. A marker that is sent back (as the fallback, for another seat, from a new-seat dialog) is refused in the words already used for a key; written, it would be a model's name that no server knows.

A name listed by a local server itself that is key-shaped is shown as the marker too. It could not be picked since story 49.

**(5) What a resume does.** A stored name fits a link when it is the link's name or its marker. If links with different names fit, the order of the tries narrows them: an attempt starts on link 0, a retry stays on its link, a fallback goes to a later one. So a chain of two can be told, except on a later turn after the switch, because a request that holds a file goes back to link 0 and the journal does not say so. A chain of three or more cannot be told after a switch when a skipped link, which leaves no row, could explain it. When the resume cannot tell, it does what it does for every journal it cannot rebuild: nothing is sent, the step and the run fail, and the Inbox names the step and says why. The person starts the run again. An overflow that was answered Use fallback has its link's index stored, so that case can be told and goes on. Different names of two Accounts can be told by the Account.

The link's index stored with each call would let the rest go on too. That is a new stored field, so it is not built (the ticket's limit).

## Auto Run Result

- Points (1) to (3) were closed by story 49 and now have the guards they lacked; (4) and (5) are built.
- Review: two findings with one cause fixed after a change of the plan, three patched (one medium, two low), two rejected (reasons in the log). Nothing deferred.
- Follow-up review recommended: true. The risk to look at: `links_of_calls` and `reachable` in `resume.rs` decide which model a resumed run calls, and were written after the review. The separate verify-only security review covers it.
- Residual: some runs with hidden names cannot be told and fail with an Inbox item (Design Notes).

## Verification

**Commands:**
- `cargo nextest run -p am-store --test key_models` -- expected: pass
- `cargo nextest run -p am-e2e --test resume_attempt --test resume_question_answer --test resume_review_round2` -- expected: pass
- `cargo nextest run -p am-app --test model_desk --test org_desk --test org_source` -- expected: pass
- `just check` -- expected: pass (git's pre-commit runs it)

## Finishes

- finished 2027-01-01T22:42:14Z, source b7830b6fc42d
