---
title: "`agentic stop` says that a load in a terminal is still running"
type: bugfix
ticket: 31
created: '2026-12-31'
status: built
baseline_revision: 07b202b6bc2a6c78fe1cfaad0cd5c05e108a9ece
route: full
route_source: auto
risk: high
review: quick
review_source: pinned
lenses_ran: [quick]
review_loop_iteration: 0
context:
  - '{project-root}/AGENTS.md'
  - '{project-root}/docs/owner-standing-rules.md'
source_seal: 86c48cb1c0b77dd792a49a01055b56edb4f5cd184fc04c92718f3147cf16b0de
---

<frozen-after-approval reason="human-owned intent — do not modify unless human renegotiates">

## Intent

**Problem:** While `agentic sources load` or `agentic sources test` holds the project in a terminal, `agentic stop` says that nothing is running. It looks for workflow runs only. The load goes on and can spend up to its caps (DR-550).

**Approach:** The load or test writes to its lock record what it is and which Source it reads. `agentic stop` names it. **Both parts of the ticket are built**, because stopping is small: the load is asked the way a run is (one stop request, one SIGTERM), and ends through the check that Stop everything already uses. Whenever it is not known to have ended, `agentic stop` says that it is still running, was not stopped, and how to stop it with Ctrl-C.

## Boundaries & Constraints

**Always:**

1. `agentic stop` never says that nothing is running while a load or a test holds the project.
2. Only a load or test that listens for the stop is signalled, once, after every check a run's holder passes (record read twice, this Mac, live, start time, lock still held). SIGTERM only.
3. Only `agentic stop`'s own request (owner-only, single-use, for this process and start time) is a stop. Ctrl-C and any other signal end the process as they do today.
4. A stop that arrives while the load gets ready means no request is made (DR-538).
5. Any other holder, and a project with nothing running, get today's words.
6. macOS only (AD-47); elsewhere the load is named and said to go on.

**Never:** a second signal or a SIGKILL; a change to the ledger, the caps or how a stopped load settles; a new dependency or migration; an edit to `scheduler.rs`, `drop_watch.rs`, `serve.rs` or their tests (PR 380).

## I/O & Edge-Case Matrix

| Scenario | Input / State | Expected Output / Behavior | Error Handling |
|----------|--------------|---------------------------|----------------|
| Load runs | its second page asked for | "stopped the load of Source `x`"; first page stays, no further request; Stop everything holds; exit 0 | - |
| Test runs | its page asked for | the same, "the test of Source `x`" | - |
| Not ready, or not macOS | the record is not marked as listening | still running, not stopped, Ctrl-C; no signal; exit 1 | - |
| Before its mark | only the command line tells | the same words, with the command line | - |
| Does not end | asked, holds on after 10 s | still running, not stopped, Ctrl-C; one signal; exit 1 | - |
| No load | another command holds the project | today's words; no signal; exit 1 | - |
| Ctrl-C, plain `kill` | sent to the load | the process ends; then "nothing is running"; the next load runs | the cut load is ended by the next one |

</frozen-after-approval>

## Code Map

- `crates/am-app/src/run.rs` -- `stop`, `ask_the_holder` (its first branch says "nothing is running"), `stop_directly` (says it again after a holder ended).
- `crates/am-app/src/stop_watch.rs` -- the signals; macOS code sits here.
- `crates/am-app/src/sources.rs` -- `open_by_owner`, shared by `load` and `test`; `mark_or_now`.
- `crates/am-store/src/project.rs` -- `LockHolder`, `mark_holder`. `stop_request.rs` -- `take_serve_stop_request` takes a request whatever runs it names.
- `crates/am-engine/src/sources.rs` -- `stop_loads` (12.26) ends every load and test of this process; reuse, do not change.

## Tasks & Acceptance

**Execution:**
- [x] `crates/am-e2e/tests/trust/connectors_stop_other_terminal.rs` -- the matrix, failing first
- [x] `crates/am-store/src/project.rs` -- the record's `source` line and the mark of a load or test
- [x] `crates/am-app/src/stop_watch.rs`, `sources.rs` -- listen for the stop, mark the record
- [x] `crates/am-app/src/run.rs` -- the words, and the ask
- [x] `docs/config-schema.md` -- the same in words
- [x] `crates/am-engine/src/web_load.rs` -- the stop checked before every page (review 7)

**Acceptance Criteria:**
- Given the ticket's `verify`, when `connectors_stop_other_terminal` runs, then each of its sentences has a passing test.
- Given a run, resume, gate or serve that holds the project, when `agentic stop` runs, then nothing about it changed (`stop_cli`, `stop_hold_cli`).

## Implementation Notes

- One session wrote the tests and the code, in place of two subagents (as 12.25 and 12.26 did).
- What Ctrl-C does to a load, checked in the code: nothing listens for it, so the process ends at once. Pages stored stay. The run is left `running`, and `end_interrupted_loads` ends it, and settles what it had reserved, before the next load.
- "Settles or releases its reservation" is not new here: the stop goes through `StopMark::stopped`, as Stop everything does, and `connectors_caps_spend` (`a_stop_before_sending_releases_and_after_sending_settles`) covers it.

### Red run

2026-12-31, before any source change. `cargo nextest run -p am-e2e --no-fail-fast --test connectors_stop_other_terminal`:

```text
        FAIL [   0.797s] (2/7) am-e2e::connectors_stop_other_terminal a_load_that_does_not_end_is_said_to_go_on
        FAIL [   0.800s] (3/7) am-e2e::connectors_stop_other_terminal a_load_that_is_not_ready_is_named_and_never_signalled
    thread 'a_load_that_is_not_ready_is_named_and_never_signalled' (67934597) panicked at crates/am-e2e/tests/trust/connectors_stop_other_terminal.rs:249:5:
        FAIL [   1.864s] (5/7) am-e2e::connectors_stop_other_terminal a_test_in_another_terminal_is_stopped_and_named
        FAIL [   2.876s] (6/7) am-e2e::connectors_stop_other_terminal a_load_in_another_terminal_is_stopped_and_named
    thread 'a_load_in_another_terminal_is_stopped_and_named' (67934601) panicked at crates/am-e2e/tests/trust/connectors_stop_other_terminal.rs:275:5:
    assertion `left == right` failed: agentic: nothing is running in <project>: no run is running, waiting, queued or interrupted
    agentic: Stop everything was not set: another process holds <project> (nothing of it was running, so it was not asked to stop), and the stop flag is written only through the project's store. Run `agentic stop` again once it has ended
      left: 1
     right: 0
     Summary [  13.444s] 7 tests run: 3 passed, 4 failed, 0 skipped
error: test run failed
```

(`<project>` stands for a temporary folder's path. The three that pass hold what must not change: another holder's words, Ctrl-C and a plain `kill`, and the child's own entry.)

`cargo nextest run -p am-store --test lock_holder`:

```text
error[E0432]: unresolved import `am_store::mark_source_holder`
  --> crates/am-store/tests/lock_holder.rs:23:55
error[E0599]: no variant, associated function, or constant named `Load` found for enum `HolderRole` in the current scope
error[E0609]: no field `source` on type `LockHolder`
error: could not compile `am-store` (test "lock_holder") due to 5 previous errors
```

Before the fixes of review round 1, `cargo nextest run -p am-e2e --no-fail-fast --test connectors_stop_other_terminal --test connectors_caps_spend`:

```text
        FAIL [   0.579s] (1/2) am-e2e::connectors_caps_spend a_stop_during_a_free_page_asks_for_no_other
    assertion `left == right` failed: Ok(PageOutcome { status: "succeeded", .. })
      left: 3
     right: 1
        FAIL [   3.020s] (2/2) am-e2e::connectors_stop_other_terminal a_kill_ends_a_load_that_is_slow_to_stop
      left: Some(0)
     right: Some(143)
        FAIL [   4.012s] (24/27) am-e2e::connectors_stop_other_terminal a_load_in_another_terminal_is_stopped_and_named
    the request's nonce
        FAIL [   5.969s] (25/27) am-e2e::connectors_stop_other_terminal a_load_of_files_ends_after_the_file_it_reads
    `the load of Source `drops` had finished` in: agentic: stop request 01a2c93e-af0e-7049-9c6d-8b2dcf176870 sent to process 5425
    agentic: stopped the load of Source `drops` (process 5425); what it had stored stays
```

(The first two are from a second run of those two tests alone, after a mistake in each test was put right.)

## Plan Change Log

## Review Triage Log

Round 1, 2026-12-31, quick lens, nine findings:

| # | Finding | Verdict |
|---|---------|---------|
| 1 | A load on its last file or page can end `succeeded` and is reported as stopped | patch: "had finished before the stop reached it", from the Source's load runs; test |
| 2 | After a stop was taken, a plain SIGTERM is swallowed (against Always 3) | patch: it ends the process; test |
| 3 | When the listener is dropped, tokio's handler stays, so a SIGTERM before the exit is ignored | patch: it listens until the process ends; no guard to drop any more |
| 4 | The request's nonce is not audited | patch: `agentic stop` sets Stop everything with it; test |
| 5 | The "not ready" words changed for other holders (against Always 5) | patch: the words of before |
| 6 | A lock record that cannot be read is no longer "nothing is running"; not said here | kept (Always 1: it may be a load); Design Notes and a test |
| 7 | A free page could be asked for after the stop, before the look every 500 ms | patch: `load_pages` checks before every request; test |
| 8 | No test of a drop folder's load, nor of a stop while a load gets ready | patch: both added |
| 9 | `exit(143)` against the comment in `main.rs` | patch: the comment |

## Design Notes

The mark that a later stop is compared with is taken before the process says that it listens. Taken after, a stop between the two would be missed.

`exit(143)` on a SIGTERM that is no stop request: once a process listens for SIGTERM, the system no longer ends it, and 143 is what a shell reports for one it did end. It cuts the load as Ctrl-C does.

Two `agentic stop` at the same moment: the second one's request replaces the first one's, so the load can get two signals and one request, and the second signal then cuts it. What it stored stays, and the next load ends the cut one and settles it.

A lock record that cannot be read may be a load's. `agentic stop` then says that a process holds the project and that its record cannot be read, not that nothing is running. This is the one change for a holder that is not known to be a load.

A test has no run, so one that was just ending when the stop came is said to be stopped. It stores nothing either way.

## Verification

**Commands:**
- `cargo nextest run -p am-e2e --test connectors_stop_other_terminal --test connectors_caps_stop --test connectors_caps_stop_terminal --test connectors_caps_spend` -- expected: all pass
- `cargo nextest run -p am-app --test stop_cli --test stop_hold_cli` -- expected: all pass
- `cargo nextest run -p am-store --test lock_holder` -- expected: all pass

## Finishes

- finished 2026-12-30T23:21:21Z, source 86c48cb1c0b7
