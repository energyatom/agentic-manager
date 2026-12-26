---
title: 'golden-local ends well when only Drafts wait, and rings only for your gate'
type: feature
ticket: '58'
created: '2026-12-26'
status: built
baseline_revision: 'aa6b8b67cfcc50497b281e535ae0a360bc717691'
route: 'oneshot'
route_source: 'auto'
risk: 'low'
review: 'quick'
review_source: 'pinned'
lenses_ran: ['quick']
review_loop_iteration: 0
followup_review_recommended: false
context: []
warnings: []
deferred:
  - summary: >-
      After a Ctrl-C that came too late to stop the run, the gate says "interrupted: the run of the decision was stopped" although the run succeeded.
    evidence: |-
      The gate prints that line without looking at the run's status. golden-local's last line after it is right (DR-480, fixed here); `agentic gate` on its own prints the same line.
    location: >-
      crates/am-app/src/gate.rs (go_on)
    severity: low
source_seal: f098e217928911554a7d4b9d272556b8256a9c437cf1e5c2ec0e310c09009e4d
---

<intent-contract>

## Intent

**Problem:** After the owner answers F1's gate and the run succeeds, golden-local still asks about each Draft the run left, rings the bell for each, and exits 1 when the owner stops there, although nothing failed (register DR-462).

**Approach:** golden-local never asks about a Draft. When the run succeeded and only Drafts wait it exits 0, prints its checklist and one line for each waiting Draft with the `agentic gate <id> --project <scratch>` command that dismisses it, and writes nothing to them. The bell rings only for an item the run itself waits at. Everything else of story 57 stays, and a succeeded run with anything other than a Draft still open exits 1 with that story's words. `agentic gate` on its own does not change.

</intent-contract>

## Implementation Notes

Oneshot: about 50 lines of code, in `am-app` alone.

- The answer loop never queues a Draft when golden-local asks, so the Drafts open at the gate neither ring nor stand before it.
- Owner, 2026-12-26, on the PR's two open questions: golden-local does not ask about a Failure or Proposal either (they hold no run). When the run succeeded and one is open, it exits 1 and names it. So only items a run waits at are asked, and each rings. This replaces the first build, which asked about them without the bell.
- "Still waits" is read over the whole scratch project, which holds only this golden run and what it started.
- The register row DR-462 is closed already, by Sofia.

### Red run

Before any change under `src/`, 2026-12-26, on the baseline's source (each panic line followed by its `left`/`right`; the rest cut):

`CARGO_TARGET_DIR=~/cargo-target/s458 cargo nextest run -p am-app --no-fail-fast --test golden_local --test gate_cli --test gate_tty`

```
     Summary [  17.858s] 101 tests run: 97 passed, 4 failed, 0 skipped
        FAIL [   1.401s] ( 60/101) am-app::golden_local a_finished_run_with_another_kind_of_item_open_exits_one_and_names_it
        FAIL [   1.590s] ( 65/101) am-app::golden_local a_finished_run_with_only_drafts_open_ends_well_and_names_each
        FAIL [   2.483s] ( 85/101) am-app::golden_local ctrl_c_names_the_review_the_run_waits_at
        FAIL [   1.260s] ( 93/101) am-app::golden_local the_samples_gate_has_no_limit_on_the_typed_id_either
error: test run failed
```

- `a_finished_run_with_another_kind_of_item_open...`: two bells, not one (it rang at the Failure item).
- `a_finished_run_with_only_drafts_open...`: exit 1, not 0.
- `ctrl_c_names_the_review...`: two bells, not one (it asked a Draft after the skipped Review).
- `the_samples_gate...`: four bells, not one.

A first run of the same command failed the same four tests, the first of them for a mistake of its own (its scripted Ctrl-C was taken before the approve was written), so that case ends the input instead, and the run was repeated as above.

### Red run, DR-480

The plan was reopened on 2026-12-26: the owner decided that DR-480 is fixed in this PR. Before the change under `src/` (paths cut):

`CARGO_TARGET_DIR=~/cargo-target/s458 cargo nextest run -p am-app --test golden_local a_gate_error_after`

```
        FAIL [   2.592s] (1/1) am-app::golden_local late_interrupt::a_gate_error_after_a_succeeded_run_does_not_say_the_run_failed
    panicked at crates/am-app/tests/golden_local.rs:3078:9:
    run 01a2b284-90d7-7111-b4f0-926a6252c886 succeeded
    agentic: gate: interrupted: the run of the decision was stopped
    agentic golden-local: the run did not succeed; `agentic status --project ...` shows why, and `agentic gate --project ...` decides anything that waits.
     Summary [   2.593s] 1 test run: 0 passed, 1 failed, 44 skipped
error: test run failed
```

### Red run, a Failure or Proposal is not asked

The plan was reopened again on 2026-12-26 for the owner's answer. Before the change under `src/` (ids, paths and the Review's text cut):

`CARGO_TARGET_DIR=~/cargo-target/s458 cargo nextest run -p am-app --test golden_local a_finished_run_with`

```
        FAIL [   0.683s] (1/2) am-app::golden_local a_finished_run_with_another_kind_of_item_open_exits_one_and_names_it
    panicked at crates/am-app/tests/golden_local.rs:2935:5:
    assertion `left == right` failed:
    Failure item ...
    golden-local waits for your answer with no time limit; Ctrl-C ends it.
    Type d to dismiss it, or s to skip: Dismissed by You (Reviewer).
      left: 2
     right: 1
     Summary [   0.833s] 2 tests run: 1 passed, 1 failed, 43 skipped
error: test run failed
```

## Review Triage Log

### 2026-12-26 — Review pass
- verdicts: 2 findings — high 0, medium 0, low 2, false 0, maybe-false 0
- findings:
  - `[low]` `[defer]` A succeeded run whose gate session ended with an error (a Ctrl-C while the last step finishes, a hand-off not delivered) exits 1 and says the run did not succeed — real, and rare. The exit code 1 reports the gate's own error, which is printed. The wrong last line for the late Ctrl-C is from before this story. Named in the PR body.
  - `[low]` `[patch]` golden-local could print "No Inbox item is open." while Drafts are open (a Budget ask left stopped keeps the run waiting, so the loop asks again) — golden-local no longer prints that line; `agentic gate` still does. No test covers it.

### 2026-12-26 — Verify pass on the DR-480 fix (the first finding above, now fixed)
- verdicts: 5 findings — high 0, medium 0, low 5, false 0, maybe-false 0
- findings:
  - `[low]` `[defer]` After a late Ctrl-C the gate's own line says the run was stopped, although it succeeded — older than this story, and `agentic gate` prints it too.
  - `[low]` `[patch]` The checklist promised exit 1 for any hand-off that was not delivered; a single failed delivery is only logged — reworded.
  - `[low]` `[patch]` The checklist did not say that an open item other than a Draft is named instead — reworded.
  - `[low]` `[reject]` A hand-off run stopped from outside, in a workflow with no gate, leaves no error line above the last line — F1 has a gate; the words about the run are still true.
  - `[low]` `[reject]` When the open items cannot be read right after the run's status was, the old words remain — very unlikely, and older than this fix.
- The new test could also hang if the last step ever made a second model call; now only that step's first call waits.

## Verification

**Commands:**
- `cargo nextest run -p am-app --test golden_local --test gate_cli --test gate_tty` -- expected: all pass, `gate_cli.rs` unchanged
- `just check` (git's pre-commit) -- expected: passes

## Auto Run Result

- Summary: golden-local never asks about a Draft. A succeeded run with only Drafts open exits 0 and names each with the command that dismisses it; any other open item exits 1 and is named. The bell rings only for an item a run waits at. `agentic gate` on its own is unchanged.
- Files: `crates/am-app/src/gate.rs` (only items a run waits at are asked, the bell), `crates/am-app/src/golden_local.rs` (the endings), `crates/am-app/tests/golden_local.rs` (one new test, one rewritten, two changed), `docs/3.13-golden-local-checklist.md` (section 3).
- Review: one pass, 2 findings, both low: 1 patched, 1 deferred. Follow-up review recommended: false (patched: high 0, medium 0, low 1).
- Verification: the three test files above and `gate_budget_ask`, all passed after the review fix; clippy passed on `am-app` before it. git's pre-commit runs `just check` on the commit.
- DR-480 (added on the owner's decision): when an error came although the run succeeded and nothing but Drafts waits, golden-local lists the Drafts, says that the run succeeded and that the error is above, and still exits 1. One new test, `a_gate_error_after_a_succeeded_run_does_not_say_the_run_failed`. It covers the late interrupt without Drafts open, and simulates it without a real signal; the hand-off error has no test. One verify pass: 5 low findings, 2 patched, 1 deferred, 2 rejected.
- Failures and Proposals (owner, 2026-12-26): golden-local no longer asks about them; a succeeded run with one open exits 1 and names it. `a_finished_run_with_another_kind_of_item_open_exits_one_and_names_it` was rewritten for it, with a Failure; no test has a Proposal open. All 107 tests of the four files pass, and clippy on `am-app`. No further review pass was run on this change.
- Residual risk: no test uses a real terminal or model; the owner's next golden-local run is that check.

## Finishes

- finished 2026-12-26T06:30:35Z, source 4b5e87327499
- finished 2026-12-26T13:30:33Z, source 4119e49b7bc9
- finished 2026-12-26T16:04:40Z, source f098e2179289
