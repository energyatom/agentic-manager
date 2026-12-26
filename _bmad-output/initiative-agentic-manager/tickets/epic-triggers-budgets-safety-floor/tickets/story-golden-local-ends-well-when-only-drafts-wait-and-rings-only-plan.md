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
      When the gate session itself ends with an error although the run succeeded, golden-local exits 1 and says that the run did not succeed, and lists no Draft.
    evidence: |-
      A Ctrl-C that arrives while the last step finishes, or a hand-off that is not delivered, sets the gate's exit code to 1 for a run that is recorded as succeeded. The gate prints its own error first; only golden-local's last line is wrong.
    location: >-
      crates/am-app/src/gate.rs (go_on); crates/am-app/src/golden_local.rs (still_waits)
    severity: low
source_seal: 4b5e873274991fb02120881d414aa1c7d2ba03815d78a36f711d853b4aa0da11
---

<intent-contract>

## Intent

**Problem:** After the owner answers F1's gate and the run succeeds, golden-local still asks about each Draft the run left, rings the bell for each, and exits 1 when the owner stops there, although nothing failed (register DR-462).

**Approach:** golden-local never asks about a Draft. When the run succeeded and only Drafts wait it exits 0, prints its checklist and one line for each waiting Draft with the `agentic gate <id> --project <scratch>` command that dismisses it, and writes nothing to them. The bell rings only for an item the run itself waits at. Everything else of story 57 stays, and a succeeded run with anything other than a Draft still open exits 1 with that story's words. `agentic gate` on its own does not change.

</intent-contract>

## Implementation Notes

Oneshot: about 50 lines of code, in `am-app` alone.

- The answer loop never queues a Draft when golden-local asks, so the Drafts open at the gate neither ring nor stand before it. Items the run waits at are asked first, then a Failure or Proposal.
- A Failure or Proposal holds no run. golden-local still asks about it, as story 57 does, but without the bell: the ticket rings only for an item the run waits at. The line that says there is no time limit is still shown.
- A succeeded run with a Failure or Proposal left open exits 1 also when the owner skipped it. Until now only an ended wait did; a skip exited 0. The ticket says exit 1 "when anything other than a Draft still waits".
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

## Review Triage Log

### 2026-12-26 — Review pass
- verdicts: 2 findings — high 0, medium 0, low 2, false 0, maybe-false 0
- findings:
  - `[low]` `[defer]` A succeeded run whose gate session ended with an error (a Ctrl-C while the last step finishes, a hand-off not delivered) exits 1 and says the run did not succeed — real, and rare. The exit code 1 reports the gate's own error, which is printed. The wrong last line for the late Ctrl-C is from before this story. Named in the PR body.
  - `[low]` `[patch]` golden-local could print "No Inbox item is open." while Drafts are open (a Budget ask left stopped keeps the run waiting, so the loop asks again) — golden-local no longer prints that line; `agentic gate` still does. No test covers it.

## Verification

**Commands:**
- `cargo nextest run -p am-app --test golden_local --test gate_cli --test gate_tty` -- expected: all pass, `gate_cli.rs` unchanged
- `just check` (git's pre-commit) -- expected: passes

## Auto Run Result

- Summary: golden-local never asks about a Draft. A succeeded run with only Drafts open exits 0 and names each with the command that dismisses it; any other open item exits 1 and is named. The bell rings only for an item a run waits at. `agentic gate` on its own is unchanged.
- Files: `crates/am-app/src/gate.rs` (Drafts left out, held items first, the bell), `crates/am-app/src/golden_local.rs` (the endings), `crates/am-app/tests/golden_local.rs` (one new test, one rewritten, two changed), `docs/3.13-golden-local-checklist.md` (section 3).
- Review: one pass, 2 findings, both low: 1 patched, 1 deferred. Follow-up review recommended: false (patched: high 0, medium 0, low 1).
- Verification: the three test files above and `gate_budget_ask`, all passed after the review fix; clippy passed on `am-app` before it. git's pre-commit runs `just check` on the commit.
- Residual risk: no test uses a real terminal or model; the owner's next golden-local run is that check.

## Finishes

- finished 2026-12-26T06:30:35Z, source 4b5e87327499
