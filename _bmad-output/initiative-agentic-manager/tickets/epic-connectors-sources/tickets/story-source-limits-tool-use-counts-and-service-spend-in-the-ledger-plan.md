---
title: 'Source limits, gaps of 12.1 and tool uses per seat (part 1 of 3)'
type: feature
ticket: 2
created: '2026-12-30'
status: built
baseline_revision: '7d803f9'
route: full
route_source: auto
risk: high
review: quick
review_source: pinned
lenses_ran: ['quick']
review_loop_iteration: 0
followup_review_recommended: true
context:
  - '{project-root}/AGENTS.md'
  - '{project-root}/docs/config-schema.md'
  - '{project-root}/docs/owner-standing-rules.md'
warnings: []
deferred: ['service spend in the ledger: its own story', 'a schedule on a Source (DR-529): its own story']
source_seal: 651a559cde9219526de26eb520beab196cdc16e15e82782094f6fb1dcabdd750
---

<intent-contract>

## Intent

**Problem:** A page load stops at its limits, but it does not say so, and the next load starts again at the first page. A seat cannot set its own limit on uses of a tool, and the project's own limit in `tools.yaml` never reaches a run. Story 12.1 left four gaps in the load runner.

**Approach:** The load runner names the limit that stopped it and goes on from there next time. A seat's file can set a tool's uses per step, and that value and the project's reach ToolGate. The gaps DR-530, DR-531, DR-534 and DR-538 are closed.

## Boundaries & Constraints

**Always:** limits checked before each request; every row a load writes stays tainted; at least 1 s between two requests to a host, whichever process makes them; raising a tool's limit goes through the two-step confirmation.

**Ask First:** a new crate; a change to the ledger, a budget or a migration; a changed expectation of an existing trust test; going past 4,000 lines of code.

**Never:** a model call, a table read or a prompt in a load; a change to money or to the ledger; a setting that shortens the 1 s wait; edits to the architecture, PRD, UX, decision record, tickets or deferred register.

## I/O & Edge-Case Matrix

| Scenario | Input / State | Expected Output / Behavior | Error Handling |
|----------|--------------|---------------------------|----------------|
| Page budget | 20 pages, `max_items_per_load: 5` | Exactly 5 page requests; "Stopped at the 5-page budget"; 15 pages wait | Load succeeds; no Inbox item |
| Next load | After that stop | Pages 6 to 10 | As above |
| Byte limit | Reached in the middle of the list | Stops, names the byte limit | The cut page is reported as today |
| Every page read | No limit reached | The next load reads them all, in list order | None expected |
| Daily limit | One load more than `max_loads_per_day` | Not started | Refused in words |
| Stop while a load or test gets ready | During the checks before the first request | Zero requests, robots.txt included | Refused as stopped |
| Ending never written | A `running` load that no part of the app runs | The next load of the Source ends it, then starts | Logged |
| A load that does run | Same Source | The second is refused, as today | None expected |
| Two processes, one host | One right after or beside the other | At least 1 s apart | Host file not usable: no request |
| Seat's tool limit | 3 uses in the seat's file | The fourth call is refused and audited | As any refused call |
| Project's tool limit | Set in `tools.yaml`, none on the seat | Reaches the gate | As above |
| Limit raised, or taken out where the next one is higher | An edit on any path | Two-step confirmation | Nothing written without it |
| Event trigger on a Source | `trigger: { event: … }` | `agentic validate` refuses it in words | Names `schedule:` |

</intent-contract>

## Owner's answers (2026-12-30, relayed by the manager)

The first version of this plan (commit `211da06`) held 17 decisions on the ledger and seven questions, A to G. The owner answered:

- **A:** split in three. This story is part 1: limits, gaps and tool uses, with no ledger change.
- **Decisions 1 to 17:** all as recommended. They belong to the service-spend story that Sofia makes; the text to build from is in this file at commit `211da06`.
- **The Source's schedule (DR-529)** is a story of its own that Sofia makes; same place.
- **B** next load: pages never asked for first, then those asked for longest ago, from the ingest reports, no new table.
- **C** 1 s between processes: one lock file per host in the app's data folder.
- **D** the daily limit stays "the last 24 hours", manual loads counted.
- **E** a new seat field `tool_limits`. It wins over `tools.yaml`, which wins over the built-in default. Raising it is widening.
- **F** no event triggers on Sources; a plain refusal in `agentic validate`.
- **G** a load stopped by a limit counts as succeeded.

## Design

### Limits and going on (DR-530; B, D, G)

- The store gives, for a Source, the last time each page is in an ingest report. The engine asks first for pages with none, in list order, then for the others, oldest first. A load that read everything therefore keeps the list's order.
- A test still reads the first page of the list.
- The stop is named only when a page is left: "Stopped at the 5-page budget" or "Stopped at the 1000-byte budget". It is in the load's step output, in `agentic sources load` and `status`, and in the API's last load as `stopped`.

### Stop mark (DR-538)

- A `StopMark` is taken when a request arrives and is a required argument of every load and test. A stop after it refuses the start, and is looked at once more before the first request, then every 500 ms.
- In the terminal the self-test runs before the project is opened. The mark is therefore read from the project's database, read only, before the self-test.
- A drop-folder load looks before each file. The files after a stop stay where they are, and the load ends failed with those words.

### A load that nobody runs (DR-531)

- `Begun` holds a guard that keeps the run's id in a list of this process while it lives. Before a load begins, a `running` load of the Source whose id is not in the list is ended as interrupted. The project's lock means that no other process has one.

### 1 s across processes (DR-534; C)

- am-connectors gets a port for the host's turn. am-app implements it with `<app data>/host-pace/<sha256 of the host>`, owner-only, locked with the standard library during the request and never during a wait, holding the time the last request ended. A crash frees the lock. After a wait the file is locked and read again.
- A time in the future, or one that cannot be understood, means the full wait, once: it is written over. A file that cannot be opened, locked or written means no request, and that is not kept as an answer of the host's robots.txt.
- The wait inside a process stays as it is; the longer of the two counts.

### Tool uses (DR-546; E)

- `tool_limits` is a list of `{ id, max_uses_per_step }`, the shape `tools.yaml` has. Built-in tools only, 0 to 10,000.
- am-config works out the limit in force for each seat. The plan of a run carries it and ToolGate gets it, on a resume too.
- Widening compares the limit in force for the seat before and after, for each tool the seat's file changed. Taking a limit out counts when the next one is higher.

### Event triggers on a Source (F)

- The loader reports an error. One existing test, `a_sources_new_cross_team_trigger_is_not_masked_by_a_workflow_of_the_same_id` in `crates/am-config/tests/widening_part_b.rs`, creates such a Source. It now expects the refusal, because the case it covered can no longer exist.

## Tests to write first

| Test | Why it fails today |
|---|---|
| `connectors_caps_pages.rs`: page budget says so; next load goes on; byte budget is named; the app's list and `status` say it | No words; asks for page 1 again |
| `connectors_caps_stop.rs`: a stop while a load, a test or a drop-folder load gets ready sends or loads nothing; a load nobody runs does not block | The mark is taken late; the second load is refused |
| `connectors_caps_pace.rs`: two processes wait 1 s for a host; no host file means no request | The wait is in memory |
| `connectors_caps_tools.rs`: the seat's limit refuses the next call and is audited; the project's reaches the gate; the seat's wins | No such field; never passed on |
| `widening_tool_limits.rs` (am-config): raising, taking out and lowering | No such field |
| am-config `sources.rs`: an event trigger on a Source is refused | Accepted |

`web_search` has no runner in this version, so ToolGate refuses it before it counts. The tests use `write_document`, which runs.

## Tasks & Acceptance

- [x] Tests, their failing output pasted below, then source.
- [x] am-config: `tool_limits`, its widening, the limit in force, the event refusal.
- [x] am-store: when a page was last asked for; ending one load that nobody runs.
- [x] am-engine: named stops, order, mark, guard, limits in the plan.
- [x] am-connectors and am-app: the host's turn, its files, the early mark, the words.
- [x] am-api: `stopped` (that type is not generated for the web). `docs/config-schema.md`.

**Acceptance Criteria:**

- Given a 5-page budget over 20 pages, when a load runs, then exactly 5 pages are requested and the report says "Stopped at the 5-page budget"; when the next load runs, then it asks for pages 6 to 10.
- Given a seat's limit on a tool, when a step calls it once more, then ToolGate refuses the call and the audit holds the refusal.
- Given a limit in `tools.yaml` and none on the seat, when a run starts, then that limit holds.
- Given a raised `tool_limits` value, when it is written on any path, then the two-step confirmation is asked for.
- Given Stop everything pressed while a load or a test gets ready, then no request is made.
- Given a load whose ending was never written, when the Source is loaded again, then the old one is ended and the new one runs.
- Given two processes and one host, then their requests are at least 1 s apart.

## Size

Estimated at about 970 lines of code and 1,700 lines of tests.

## Risks

- **Ending a load that is alive** would be worse than the gap. The id is in the list before the run is written, and leaves it only when the load is over.
- **Host files** can make one process wait for another's slow request, up to 120 s. A stop still ends the wait. The files are not cleaned up; each is a few bytes.
- **`tools.yaml` starts to work:** a project that set `max_uses_per_step` there will see it enforced for the first time.

## Implementation Notes

### Red run

Run on 2026-12-30, before any file under a `src/` folder changed.

`cargo nextest run --no-fail-fast -p am-e2e --test connectors_caps_pages --test connectors_caps_stop --test connectors_caps_pace --test connectors_caps_tools`

```
     Summary [  10.846s] 15 tests run: 1 passed, 14 failed, 0 skipped
        FAIL [   3.427s] ( 1/15) am-e2e::connectors_caps_tools the_call_past_the_seats_limit_is_refused_and_audited
        FAIL [   3.562s] ( 2/15) am-e2e::connectors_caps_stop a_stop_while_a_load_gets_ready_sends_nothing
        FAIL [   4.277s] ( 3/15) am-e2e::connectors_caps_tools the_projects_tool_limit_reaches_the_gate
        FAIL [   4.669s] ( 4/15) am-e2e::connectors_caps_pace no_host_file_means_no_request
        FAIL [   4.674s] ( 5/15) am-e2e::connectors_caps_stop a_stop_while_a_test_gets_ready_sends_nothing
        FAIL [   4.710s] ( 6/15) am-e2e::connectors_caps_pace a_host_file_is_private_and_names_no_host
        FAIL [   4.876s] ( 7/15) am-e2e::connectors_caps_pages the_byte_budget_is_named
        FAIL [   1.819s] ( 8/15) am-e2e::connectors_caps_tools the_seats_limit_wins_over_the_projects
        FAIL [   5.265s] ( 9/15) am-e2e::connectors_caps_stop a_load_whose_ending_failed_does_not_block_the_next
        FAIL [   5.828s] (10/15) am-e2e::connectors_caps_pages a_failed_page_waits_its_turn_and_a_new_page_comes_first
        FAIL [   5.852s] (11/15) am-e2e::connectors_caps_pace a_process_right_after_another_waits_one_second_for_a_host
        FAIL [   6.474s] (12/15) am-e2e::connectors_caps_pace two_processes_wait_one_second_for_a_host
        FAIL [   7.776s] (13/15) am-e2e::connectors_caps_pages the_next_load_goes_on_after_the_page_budget
        FAIL [   8.636s] (14/15) am-e2e::connectors_caps_pages a_five_page_budget_makes_five_requests_and_says_so
error: test run failed
```

The one that passes, `a_load_within_its_budgets_names_none_and_a_test_reads_the_first_page`, guards what must not change.

`cargo nextest run --no-fail-fast -p am-config --test widening_tool_limits --test sources`

```
     Summary [   0.742s] 18 tests run: 12 passed, 6 failed, 0 skipped
        FAIL [   0.703s] (12/18) am-config::widening_tool_limits a_limit_that_cannot_hold_is_an_error_at_its_line
        FAIL [   0.709s] (14/18) am-config::widening_tool_limits a_new_seat_that_may_do_more_than_the_project_says_is_widening
        FAIL [   0.735s] (15/18) am-config::widening_tool_limits a_limit_raised_or_taken_out_is_widening_and_lowered_is_not
        FAIL [   0.712s] (16/18) am-config::widening_tool_limits a_raise_of_the_projects_limit_is_said_once
        FAIL [   0.740s] (17/18) am-config::sources an_event_trigger_on_a_source_is_refused
        FAIL [   0.709s] (18/18) am-config::widening_tool_limits a_seats_first_limit_is_judged_against_the_projects_and_the_default
error: test run failed
```

The 12 that pass are the older tests of `sources.rs`.

`cargo nextest run --no-fail-fast -p am-e2e --test connectors_caps_stop_terminal` (the mark does not exist yet, so it does not compile)

```
error[E0061]: this function takes 4 arguments but 5 arguments were supplied
   --> crates/am-e2e/tests/trust/connectors_caps_stop_terminal.rs:167:15
error[E0061]: this function takes 4 arguments but 5 arguments were supplied
   --> crates/am-e2e/tests/trust/connectors_caps_stop_terminal.rs:185:17
error: could not compile `am-e2e` (test "connectors_caps_stop_terminal") due to 6 previous errors
```

### Green run

`cargo nextest run` over every `connectors_*` trust test, `fetcher`, `widening_paths` and the unit tests of `host_pace`, after the review fixes:

```
     Summary [  33.951s] 122 tests run: 122 passed, 44 skipped
```

am-app, am-config, am-store, am-connectors, am-engine, am-server, am-api and xtask in full after the review fixes: 3611 run, 3610 passed. The one that failed, `sandbox_self_test a_signed_helper_passes_the_self_test_and_extracts` ("ended by signal 9"), is the registered flake DR-496. Its file run alone nine times passed eight times; the other time `a_stale_canary_is_removed_by_the_next_self_test` failed.

am-config, am-store, am-connectors, am-domain and am-engine ran in full before the review: 1905 run, 1904 passed. The one that failed, the new `one_left_load_is_ended_by_its_id`, expected a command that changes nothing to be accepted; the writer refuses one, so the test now expects that. `cargo clippy --workspace --all-targets --exclude am-desktop -- -D warnings` is clean. The commit's own `just check` runs everything.

### Notes

- `/verify` was not run: a hook refused its first command. The owner's standing answer is to commit without it.
- The API's last load has `stopped` for page loads. A load of files names each file it left in its lines, as before.

## Review Triage Log

### 2026-12-30 — Review pass
- verdicts: 10 findings — high 0, medium 2, low 8, false 0, maybe-false 0
- findings:
  - `[medium]` `[patch]` A host's file stays locked during a wait of up to a day (`rate_per_host`), so another process hangs — true; the lock is now held for the request alone and the file read again after the wait. New test `a_long_wait_does_not_hold_up_another_process`.
  - `[low]` `[patch]` No fairness between processes at the host file — true while the lock was held through waits; with it free then, every wait of one is an opening for the other.
  - `[low]` `[reject]` A wall clock that steps forward between two processes' requests shortens the wait — true, but it needs a clock change within the same second; no clock that std offers is shared by processes and steady.
  - `[low]` `[patch]` A failed write of a request's end is dropped without a word — now logged; the time it was sent stands.
  - `[low]` `[defer]` Pages that never left because the host file was unusable count as asked for, so they come after the others next time — true; they are still asked for later, and the report says why they failed.
  - `[medium]` `[patch]` An early mark that cannot be read was replaced by a later one, so a stop could be missed — now the load or test is refused. New test `a_mark_that_cannot_be_read_refuses_the_load`.
  - `[low]` `[patch]` The early mark was read away from a terminal and for `list` and `status` — now for `load` and `test` in an interactive terminal only; same test.
  - `[low]` `[patch]` A stop counted files already loaded, or failed for good, as left and failed the load — now only files a later load would take; `connectors_caps_stop_terminal.rs` covers it.
  - `[low]` `[patch]` The doc of `stopped` promised a budget for file loads — the doc now says pages only.
  - `[low]` `[defer]` `agentic stop` cannot reach a terminal load or test once it holds the project — true and older than this story; `docs/config-schema.md` now says "pressed in the app".

A follow-up review is recommended: two medium findings were patched, and the new wait at the host file (lock let go, read again) has had no second reader. The story also changes what the two-step confirmation covers.

## Plan Change Log

- 2026-12-30: first version, for the owner's answers (`211da06`).
- 2026-12-30: reopened and cut to part 1 after the owner's answers.
- 2026-12-30: the host's file is locked for the request alone, not for the wait, after the review.

## Finishes

- finished 2026-12-29T23:18:40Z, source 651a559cde92
