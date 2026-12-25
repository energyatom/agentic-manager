---
title: 'golden-local waits for your gate, and rings when it opens'
type: feature
ticket: '57'
created: '2026-12-26'
status: built
baseline_revision: 'e5dce5cbc4c66afcf7e95e435631b698a887497e'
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
      golden-local says it waits with no time limit, but a person's hand-off review whose workflow sets a `timeout` still passes its due time during the wait, and the late answer is refused.
    evidence: |-
      `in_time` in am-store refuses a person's answer at or past the due time, and the gate looks for overdue reviews only when its session opens. golden-local then says the run did not succeed.
    location: >-
      crates/am-app/src/gate.rs (session, ask_once); crates/am-store/src/review.rs (in_time)
    severity: low
source_seal: 207f43013ce2dd976deab274c94c0b66d8d3bfe4d3e56e62800e3f347126d1a8
---

<intent-contract>

## Intent

**Problem:** golden-local's gate gives up after 10 minutes with nothing typed, then golden-local exits 1 and says the run did not succeed, though the run only waits for a person. The owner lost a run on a real model that way (register DR-451).

**Approach:** Every prompt golden-local shows waits with no time limit, until it is answered or until Ctrl-C, the end of input, a signal or `agentic stop` ends it. The terminal bell rings once each time a gate opens for an item, just before its first prompt, with one line that says golden-local waits and Ctrl-C ends it. A wait that was ended writes nothing, exits 1, and its last line says the run is waiting for the person and names the `agentic gate` command. `agentic gate` on its own keeps its 10-minute limit and its words and does not ring.

</intent-contract>

## Implementation Notes

Oneshot: about 80 lines of code, in `am-app` alone.

- `GateContext` is public and built by the unchanged tests of `gate_cli.rs`, so it gets no field. golden-local hands `gate_by_ref` its own state instead (`gate::Waiting`); a gate that has it asks with no limit and rings, and `agentic gate` never has it.
- The state lives as long as golden-local's answer loop and remembers the items it rang for. A skipped item that the loop asks again is the same open gate, so it does not ring twice; the gate that opens after a return is a new item, so it rings.
- The gate reports the item its wait ended at. golden-local gives the waiting words only when that item is still open and its run is still running, so a run that failed, or was cancelled, keeps today's words.
- The sample's run also raises Draft items, which the same answer loop asks. They have no limit either and ring too: a prompt nobody hears would hold golden-local just the same. Ctrl-C at a Draft names the Review the run waits at when it still waits, and says that the run succeeded when the gate was answered and the run finished; the exit code stays 1, as the ticket sets for Ctrl-C.
- A skipped plain gate keeps today's "did not succeed" ending (story 4.26, review round 1); the ticket changes only a wait that was ended.
- The bell is a constant of `gate.rs`. Model text still goes through `payload_block`, which shows a bell as `\u{0007}`.
- The register row DR-451 is left for Sofia (owner, 2026-12-26: only Sofia edits the register).

### Red run

Before any change under `src/`, 2026-12-26, on the baseline's source (long lines cut):

`CARGO_TARGET_DIR=/Users/hiteshmamgain/cargo-target/s457 cargo nextest run -p am-app --no-fail-fast --test golden_local --test gate_cli`

```
thread 'ctrl_c_at_a_draft_of_a_finished_run_says_the_run_succeeded' (20424014) panicked at crates/am-app/tests/golden_local.rs:2759:5:
thread 'golden_locals_gate_waits_without_a_limit_and_rings_once_per_opened_gate' (20424115) panicked at crates/am-app/tests/golden_local.rs:2557:5:
[Some(600s), Some(600s), Some(600s), Some(600s), Some(600s), Some(600s)]
thread 'the_samples_gate_has_no_limit_on_the_typed_id_either' (20424356) panicked at crates/am-app/tests/golden_local.rs:2557:5:
[Some(600s), Some(600s), Some(600s), Some(600s), Some(600s)]
     Summary [  41.295s] 93 tests run: 87 passed, 6 failed, 0 skipped
        FAIL [   4.356s] (70/93) am-app::golden_local a_failed_run_or_a_skipped_gate_keeps_todays_words
        FAIL [   1.822s] (71/93) am-app::golden_local ending_the_wait_leaves_the_run_waiting_and_names_the_command
        FAIL [   2.597s] (72/93) am-app::golden_local ctrl_c_at_a_draft_of_a_finished_run_says_the_run_succeeded
        FAIL [   3.257s] (76/93) am-app::golden_local ctrl_c_names_the_review_the_run_waits_at
        FAIL [   3.236s] (79/93) am-app::golden_local golden_locals_gate_waits_without_a_limit_and_rings_once_per_opened_gate
        FAIL [   5.603s] (88/93) am-app::golden_local the_samples_gate_has_no_limit_on_the_typed_id_either
error: test run failed
```

A first run of the same command failed five tests (87 passed, 5 failed); one of them for a mistake of its own (it expected no Draft item beside the Review), so the tests were corrected, the Draft cases added, and the run repeated as above.

After the code, two of these tests still failed for mistakes of their own, and were corrected:
- A plain gate's output is not paged, only a held document version is. The page pause got its own test, `a_page_pause_has_no_limit_and_rings_as_the_first_prompt`. It was written after the code, so it has no red run.
- The scripted Ctrl-C at a Draft was taken before the approve was written. That test ends the input instead, and is now `a_wait_ended_at_a_draft_of_a_finished_run_says_the_run_succeeded`.

## Review Triage Log

### 2026-12-26 — Review pass
- verdicts: 3 findings — high 0, medium 0, low 3, false 0, maybe-false 0
- findings:
  - `[low]` `[reject]` The page-pause test has no failing-first run, and the Draft test's red run is under its old name and script — true, and stated under Red run and in the PR body. The red run of every prompt's limit, the bell and the last words was observed before the code; a run made now would not be a red run first.
  - `[low]` `[patch]` Section 4 of the owner's checklist still said that a Review item left open ends golden-local — reworded: golden-local waits, and a skip or Ctrl-C ends with the waiting line.
  - `[low]` `[defer]` A person's hand-off review with a `timeout` in its workflow can pass its due time while golden-local waits; the late answer is then refused — real, and the workflow's own rule, not the prompt's limit. No flow of the sample has one; the reviewer found it only in a fixture project. Named in the PR body for the register.

## Verification

**Commands:**
- `cargo nextest run -p am-app --test golden_local --test gate_cli --test gate_tty` -- expected: all pass, `gate_cli.rs` unchanged
- `just check` (git's pre-commit) -- expected: passes

## Auto Run Result

- Summary: golden-local's prompts have no time limit, the bell rings once per item, and an ended wait says the run is waiting (or succeeded, with an item still open) and names the command. `agentic gate` on its own is unchanged.
- Files: `crates/am-app/src/gate.rs` (the waiting state, the bell, no limit when golden-local asks), `crates/am-app/src/golden_local.rs` (the last words), `crates/am-app/tests/golden_local.rs` (seven tests), `docs/3.13-golden-local-checklist.md` (sections 3 and 4).
- Review: one pass, 3 findings, all low: 1 patched, 1 deferred, 1 rejected (reasons in the triage log). Follow-up review recommended: false (patched: high 0, medium 0, low 1).
- Verification: the three test files of `am-app` above, 100 tests, all passed before the review; after it only the checklist, this plan and one needless borrow in a test changed (the first commit attempt was refused by clippy with `-D warnings`). git's pre-commit runs `just check` on the commit.
- Residual risk: no test waits on a real terminal without a limit; the owner's next golden-local run is that check.

## Finishes

- finished 2026-12-25T20:19:20Z, source 207f43013ce2
