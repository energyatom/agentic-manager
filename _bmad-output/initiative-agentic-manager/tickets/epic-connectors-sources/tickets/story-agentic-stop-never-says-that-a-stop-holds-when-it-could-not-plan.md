---
title: '`agentic stop` never says that a stop holds when it could not be saved'
type: bugfix
ticket: 47
created: '2027-01-01'
status: built
baseline_revision: '06926506a7bb787b7c5defe0617bbd81744742ca'
route: full
route_source: pinned
risk: high
review: quick
review_source: auto
lenses_ran: []
review_loop_iteration: 0
followup_review_recommended: false
context: []
warnings: []
deferred: []
source_seal: 124f8b29733a2edd5a236ab08f72a4d4897ed4a93496efa677d56a40919a109a
---

<intent-contract>

## Intent

**Problem:** With no server running, `agentic stop` ends with "nothing starts on its own until `agentic stop --release`" also when the stop could not be saved (DR-629). A person who trusts that line lets schedules start, and spend, at the next `agentic serve`. It can also say that a run "was not cancelled" when the writer cancelled it (PR 423's review, L2).

**Approach:** That line is printed only for a saved stop. After an unsaved one the last line says what was cancelled, that the stop is not saved, what starts again with the next `agentic serve`, and to run `agentic stop` again. What became of a queued run is read after the project closed, so after the writer's last try.

## Boundaries & Constraints

**Always:** Words only. What is stopped, the exit codes and, byte for byte on each stream, the output of a saved stop stay the same. The one hold is the store's.

**Never:** No change to the store, the server, `agentic serve`'s words, or the files of story 46. No promise about a run that still waits.

## I/O & Edge-Case Matrix

| Scenario | Input / State | Expected Output / Behavior | Error Handling |
|----------|--------------|---------------------------|----------------|
| Unsaved, a run waits | The flag's write fails; a run waits at a gate | The run is cancelled; the last line says 1 running workflow, not saved, the next `agentic serve`, run again | Exit 1 |
| Unsaved, no run | The flag's write fails; nothing is unfinished | The same last line, with zeros | Exit 1 |
| Cancelled by the writer first | The writer cancels a queued run before the command asks | Named once as cancelled, counted; never "was not cancelled" | Exit 1 |
| Cancelled by the writer later | The command's own try fails, the writer's next one works | The same | Exit 1 |
| Not cancelled | No cancel works | "was not cancelled", and that it can start | Exit 1 |
| Saved | A waiting and a queued run; no run | As today, byte for byte | Exit 0 |
| Saved, not readable | The flag is written, its count cannot be read | Says that it is saved, never that it is not | Exit 1, as today |

</intent-contract>

## Code Map

- `crates/am-app/src/run.rs` -- `everything_stopped_words`; its three callers: `ask_the_server` (only when the flag in the database names this request, so saved: right as it is), `stop_opened` with no run (only with exit 0, so saved, but an unsaved stop gets no last line) and at its end (always: the defect). `stop_directly` closes the project after the words.
- `crates/am-store/src/lib.rs`, the writer's loop -- read only: after each answer it tries the owed cancel, and once more as it ends. So a run can be cancelled before the command's own `CancelQueuedRun`, or after it failed.
- `crates/am-app/src/stop_hold.rs` -- `QUEUED_LEFT`, kept as it is.
- `crates/am-app/tests/stop_cli.rs` (`waiting`), `tests/stop_hold_cli.rs` -- the tests.

## Tasks & Acceptance

**Execution:**
- [x] `crates/am-app/tests/stop_cli.rs` -- a run at a gate, saved and unsaved
- [x] `crates/am-app/tests/stop_hold_cli.rs` -- no run, queued runs, the saved output in full
- [x] `crates/am-app/src/run.rs` -- the words, said after the project closed

**Acceptance Criteria:**
- Given no server and a stop flag that cannot be written, when a person runs `agentic stop`, then no output says that nothing starts until a release, the last line says that the stop is not saved and what starts at the next `agentic serve`, and the exit code is 1.
- Given a stop that is saved, when a person runs `agentic stop`, then the output is today's.

## Implementation Notes

- Both phases (tests, then code) were done by this builder itself, not by two subagents as the full route says: here a subagent runs only in the background. The gate between them is the same: no `src/` edit before the red run below.

### Red run

2027-01-01, before any `src/` edit: `cargo nextest run -p am-app --no-fail-fast --test stop_cli --test stop_hold_cli` (long lines are cut with `...`; the summary is from the same command with `--test stop_hold_cli` alone)

```text
        FAIL [   2.471s] ( 5/44) am-app::stop_cli an_unsaved_stop_of_a_waiting_run_never_says_that_it_holds
    thread 'an_unsaved_stop_of_a_waiting_run_never_says_that_it_holds' (87295930) panicked at crates/am-app/tests/stop_cli.rs:1104:9:
      left: "run 01a2d182-... cancelled\nitem 01a2d182-... closed: run cancelled\nagentic: Stopped 1 running workflow and paused 0 schedules; nothing starts on its own until `agentic stop --release` (a run you start yourself runs, only that run)\n"
     right: "run 01a2d182-... cancelled\nitem 01a2d182-... closed: run cancelled\nagentic: Stopped 1 running workflow and cancelled 0 queued runs, but this stop is not saved: ...

    thread 'a_queued_run_that_the_writer_cancelled_is_never_said_to_be_left' (87295927) panicked at crates/am-app/tests/stop_hold_cli.rs:583:9:
    writer first: true
    run r-own cancelled
    agentic: Stopped 0 running workflows and paused 0 schedules; nothing starts on its own until `agentic stop --release` (a run you start yourself runs, only that run)
    agentic: Stop everything could not be persisted (database error: test fault: this commit fails); the runs are still stopped below
    agentic: run r-timed was not cancelled: refused: run r-timed is cancelled, not queued; only a queued run is cancelled this way, and nothing was changed

    thread 'a_stop_with_no_run_says_whether_it_is_saved' (87295932) panicked at crates/am-app/tests/stop_hold_cli.rs:531:5:
    assertion `left == right` failed
      left: "agentic: nothing is running in ...: no run is running, waiting, queued or interrupted\n"

    thread 'an_unsaved_stop_with_no_server_says_whether_queued_runs_can_start' (87295922) panicked at crates/am-app/tests/stop_hold_cli.rs:465:5:
      left: "agentic: Stopped 0 running workflows and paused 0 schedules; nothing starts on its own until `agentic stop --release` (a run you start yourself runs, only that run)\n"

    thread 'a_saved_stop_with_a_queued_run_says_what_it_always_said' (87295929) panicked at crates/am-app/tests/stop_hold_cli.rs:631:5:
    agentic: Stop everything could not be persisted (database error: Invalid column type Text at index: 3, name: paused); the runs are still stopped below

     Summary [   3.378s] 8 tests run: 4 passed, 4 failed, 0 skipped
        FAIL [   2.164s] (2/8) am-app::stop_hold_cli a_saved_stop_with_a_queued_run_says_what_it_always_said
        FAIL [   2.217s] (3/8) am-app::stop_hold_cli an_unsaved_stop_with_no_server_says_whether_queued_runs_can_start
        FAIL [   2.218s] (4/8) am-app::stop_hold_cli a_stop_with_no_run_says_whether_it_is_saved
        FAIL [   2.249s] (5/8) am-app::stop_hold_cli a_queued_run_that_the_writer_cancelled_is_never_said_to_be_left
```

The saved cases of those tests passed their exact comparison with today's output: the last test got past it to its second part.

## Plan Change Log

None.

## Review Triage Log

### 2027-01-01 — Review pass

Quick lens, by the builder over the diff, not by a separate agent. A separate verify-only review (money, Stop everything) follows on the PR.

- verdicts: 3 findings — high 0, medium 0, low 3, false 0, maybe-false 0
- findings:
  - `[low]` `[patch]` With the flag written but not readable back, the command said "could not be persisted" of a stop that is saved — it now says that it is saved; the exit code stays 1.
  - `[low]` `[patch]` A run that the writer cancels between the command's two reads would be named twice — only a run that is no longer unfinished is named from the first list. Not reproducible on demand; the exact comparison in the stop tests would show it.
  - `[low]` `[reject]` With a server running, stdout says that the server "was asked ... to start nothing on its own until `agentic stop --release`" also when the flag is then not written — it says what was asked, the next line on the error output says that the flag is not written, the exit code is 1, and the ticket is about no server. Named in the PR.

## Design Notes

**The three places that print the line.** `ask_the_server` prints it only when the flag in the database carries this request's nonce, so it is right and not touched. The two in `stop_opened` became one, in `stop_directly`, after the project closed.

**"Any run still in the queue".** The ticket says that "queued runs start again". Those that this command cancelled do not, so the line names only the ones still in the queue.

**AD-20** needs no new wording.

## Verification

**Commands:**
- `cargo nextest run -p am-app` -- expected: all pass
- `cargo clippy -p am-app --all-targets -- -D warnings`, `cargo xtask check-deps`, `cargo xtask denylist` -- expected: clean

**Results, 2027-01-01:**
- nextest over am-app: 1,402 of 1,402 passed, 1 skipped.
- clippy on am-app, `check-deps`, `denylist`: clean.
- Files were changed with Edit and Write only, but for `cargo fmt --all` and `plan_gate.py finish` on this plan.

## Finishes

- finished 2027-01-01T13:54:47Z, source 124f8b29733a
