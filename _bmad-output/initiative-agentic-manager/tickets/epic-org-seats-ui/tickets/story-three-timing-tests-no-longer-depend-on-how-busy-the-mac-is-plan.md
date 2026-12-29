---
title: "Three timing tests no longer depend on how busy the Mac is"
type: bugfix
ticket: 45
created: '2026-12-29'
status: built
baseline_revision: '80add5c'
route: oneshot
route_source: auto
risk: low
review: quick
review_source: pinned
lenses_ran: []
review_loop_iteration: 0
followup_review_recommended: false
context:
  - '{project-root}/AGENTS.md'
warnings: []
deferred: []
source_seal: c99060f111eada388a072c3cfb6cd4e90acb0d00d76a3b37abb4575fdc890060
---

<intent-contract>

## Intent

**Problem:** Three tests fail now and then under the load of a full test run and pass alone (DR-536, DR-537, DR-521): `a_deadline_during_the_raise_leaves_both_or_neither`, `a_confirmation_lost_while_the_key_is_checked_stops_the_replacement` and `session_burst_of_saves_raises_one_event`.

**Approach:** Each test waits for an event or drives a clock of its own, in place of a real deadline. What each proves stays the same. No retry, skip or dropped check; test code only (no change under `crates/*/src`).

</intent-contract>

## Implementation Notes

Oneshot, risk low: test code only; no write path, grant or key use changes.

### Causes

1. **DR-536, the test.** The step's cap was a real 700 ms. The engine takes the cap's deadline from tokio's clock right after the step starts, and refuses a tool call once it has passed ("Nothing starts once the deadline has passed", `run.rs` `run_tool`). Under the load of a full run, the model's turn and the journaling of the call before the raise can take longer than 700 ms, so the call is never journaled and the raise the test is about never starts: `calls.len()` is 0, not 1. The raise itself is never raced against the deadline (`run_admitted`, `is_store_finished`), so that is the test's whole race.
2. **DR-537, the test, not shown to be the app.** The test polled the transport's list of hops every 10 ms for at most 10 s of real time, then panicked "the provider is asked about the key". The wait is for one event, the request to the provider. It is now the transport's own notice of that request (`ScriptedTransport::arrival`, test support), awaited with 120 s as the last resort only. The failure itself was not reproduced here (see Tried).
3. **DR-521, not traced.** The three saves of the burst are `std::fs::write` (truncate, then write) 50 ms apart; the watcher settles a file 300 ms after its last event and announces each distinct content once. Content already pending is never announced again, so a second event needs a settle to read the file between a save's truncate and its write, which a stall of this thread of over 250 ms between two saves can bring about on a slow runner. That is the one way found, not shown to be the cause of the failure in the coverage job. The saves now follow each other with no sleep, so the burst takes microseconds.

### Red run

Before any change: the old test (1) with its real deadline made short (1 ms in place of 700 ms, the effect of a slow journal) fails the way the flake does:

```
        FAIL [   1.110s] (1/1) am-e2e::proposal_journal_atomic a_deadline_during_the_raise_leaves_both_or_neither
    thread 'a_deadline_during_the_raise_leaves_both_or_neither' panicked at crates/am-e2e/tests/trust/proposal_journal_atomic.rs:137:5:
    assertion `left == right` failed: []
      left: 0
     right: 1
```

The same old test, unchanged (700 ms), passes alone, 25 of 25 with `--stress-count 25 --retries 0` while 20 `yes` processes kept the 14 cores busy: it needs a full test run's load to fail. `session_burst_of_saves_raises_one_event` passed 30 of 30 with 16 `yes` processes running. Neither (2) nor (3) could be forced here.

### Tried

- (2) and (3): repeated runs under CPU load on macOS (above). Neither failed; the failures were seen on a loaded Linux job and in a full run. The causes of (2) and (3) are therefore not found; DR-537 and DR-521 stay open.
- (1), the engine's fault? No: `gate.run` runs a raise at once on the writer and gives back a finished future, so `run_admitted` never has the raise in flight when it looks at the deadline. The trial of the ticket (the engine races the raise against the deadline: `if false && is_store_finished(name)` in `run_admitted`) left the new test green and the old one would have stayed green too: the journal is the same (the call is finished `succeeded` by the Proposal's own commit and the later `failed` finish is not taken), and the run's reason reads alike ("the call in flight was cancelled", from the next turn's deadline check). The trial was not kept (`git checkout` of `run.rs`). What the test does catch: a cap that passes before the call is journaled (the red run above), and a raise that does not commit whole with its call.

### After the change

Test code only (`git diff --stat` shows nothing under `crates/*/src`), on macOS with `--retries 0`:

- (1) now pauses tokio's clock (`start_paused`, cap 600 s) and moves it past the cap in the engine's commit probe right after the call is journaled `issued`: it asserts the clock moved, the call and Proposal committed together and the call `succeeded`. Alone, `--stress-count 50`: 50 of 50.
- (2) waits for `ScriptedTransport::arrival` (test support): 50 of 50 alone.
- (3) saves three times without a sleep: 50 of 50 alone.
- All three together, `--stress-count 20`, while 18 `yes` processes kept the 14 cores busy: 20 of 20.

## Plan Change Log

## Review Triage Log

## Verification

**Commands:**
- `cargo nextest run -p am-e2e --test proposal_journal_atomic --test widening_account_key_replace` and `cargo nextest run -p am-config --test session` -- expected: all pass
- each of the three with `--stress-count 50 --retries 0`, alone, and `--stress-count 20` while the rest of the suite runs
- on trial, the engine races the raise against the deadline (`run_admitted`): the new test does NOT fail (see Tried: `ToolGate::run` does the raise at once, `toolgate.rs:1010-1012`); the change was not kept. OWNER DECISION (low): accept or amend the ticket's criterion.
- gaps against the ticket: the load for "20 in a row while the rest of the suite runs" was 18 `yes` processes, not the suite itself; no old-test loop count for (2); the sibling `a_change_while_the_key_is_checked_stops_it` was switched to the same `arrival` wait (same assertions; 20 of 20 alone; no mutation trial, by reasoning: only the wait changed).

## Finishes

- finished 2026-12-29T18:34:21Z, source c99060f111ea
- finished 2026-12-29T19:05:56Z, source c99060f111ea
