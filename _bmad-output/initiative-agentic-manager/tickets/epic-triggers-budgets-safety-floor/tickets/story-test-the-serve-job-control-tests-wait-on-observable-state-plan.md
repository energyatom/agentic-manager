---
title: 'Test: the serve job-control tests wait on observable state (DR-410)'
type: feature
ticket: '47'
created: '2026-12-21'
status: built
baseline_revision: 'e3b5735'
route: full
route_source: auto
risk: low
review: 'none'
review_source: 'pinned'
lenses_ran: []
review_loop_iteration: 0
followup_review_recommended: false
context:
  - '{project-root}/_bmad-output/initiative-agentic-manager/architecture-agentic-manager/architecture-agentic-manager.md'
warnings: []
deferred: []
source_seal: df81dd6bddab8f2ee746a7abe6f5bb4c9d1940fd3bcedc69f541dd2c1b04c39b
---

<intent-contract>

## Intent

**Problem:** `crates/am-app/tests/serve_job_control.rs` fails on macOS CI on nearly every run and passes on a rerun (DR-410, runs 50671976842, 50715704432, 50717239563, 50731248726). Two tests are hit: `after_ctrl_z_and_bg_serve_keeps_answering_and_issues_no_code_until_fg` (the panic at line 739, `answered`) and `in_the_background_no_route_signal_typed_line_or_file_issues_a_pairing_code` (line 758, `swept`). The panic is always the same: the test's raw HTTP client (`http`) gives a request 3 s to answer, and the read times out (`no answer within 3 s (Resource temporarily unavailable (os error 35))`). In every failing log serve was running, not stopped: `assert_not_stopped` ran first and passed, and the terminal shows the shell and serve healthy (`Stopped(SIGTSTP)`, `bg`, the typed lines read by the shell). So it is not DR-373's SIGTTIN race (that one shows a `T` state); a request answered late on a loaded 3-core runner (the whole am-app suite runs beside it) reads as "serve did not answer". A 3 s answer limit is a speed assertion; what the tests mean is that serve answers and is not stopped.

**Approach:** Test-only, in the one test file: the HTTP helper waits for the answer on a generous deadline (30 s, `ANSWER_WAIT`) instead of 3 s. A serve that is really stopped or hung still fails (after the deadline, with the shell's job report as now); nothing any test asserts changes; no retry is added. The failure text now says how long it waited. No product file changes. If serve proves to stall for more than the generous deadline in CI, that is a real stall in serve and the story stops and reports it (it is not fixed here).

## Boundaries & Constraints

**Always:** the one test file; the documented product residual in serve (a stop between the reader's foreground check and its read) stays.

**Never:** weaken an assertion, add a retry that hides a failure, change a product file.

</intent-contract>

## Tasks

- [ ] Replace the 3 s limit in `http` with `ANSWER_WAIT` (30 s) for connect, write and read; name the wait in the failure texts.
- [ ] Under load (16 busy processes), run the two tests 20 times with `--retries 0` before and after; run the whole file.
- [ ] Close DR-410 in `docs/deferred-register.md` (PR number after the PR exists).

## Red run

What failed, from the macOS CI logs (the failing first attempt of each run; copied verbatim). On this Mac it does not reproduce: before the fix the two tests passed 20 of 20 repeats with 16 busy processes, and 8 of 8 with 40 busy processes and the whole am-app suite running beside them. The CI log is therefore the red.

```
run 50731248726, attempt 1:
thread 'job_control::after_ctrl_z_and_bg_serve_keeps_answering_and_issues_no_code_until_fg' (73292) panicked at crates/am-app/tests/serve_job_control.rs:739:21:
GET /api/v1/runs with the CLI token after bg: serve did not answer (GET /api/v1/runs: no answer within 3 s (Resource temporarily unavailable (os error 35))); terminal:

run 50717239563, attempt 1:
thread 'job_control::after_ctrl_z_and_bg_serve_keeps_answering_and_issues_no_code_until_fg' (102068) panicked at crates/am-app/tests/serve_job_control.rs:739:21:
GET /api/v1/runs with the CLI token after bg: serve did not answer (GET /api/v1/runs: no answer within 3 s (Resource temporarily unavailable (os error 35))); terminal:

run 50715704432 (push to main), attempt 1:
        FAIL [  15.472s] ( 729/4587) am-app::serve_job_control job_control::after_ctrl_z_and_bg_serve_keeps_answering_and_issues_no_code_until_fg
thread 'job_control::after_ctrl_z_and_bg_serve_keeps_answering_and_issues_no_code_until_fg' (80276) panicked at crates/am-app/tests/serve_job_control.rs:739:21:
GET /api/v1/health with the CLI token after bg: serve did not answer (GET /api/v1/health: no answer within 3 s (Resource temporarily unavailable (os error 35))); terminal:

run 50671976842, attempt 1:
thread 'job_control::after_ctrl_z_and_bg_serve_keeps_answering_and_issues_no_code_until_fg' (80494) panicked at crates/am-app/tests/serve_job_control.rs:739:21:
GET /api/v1/runs with the CLI token after bg: serve did not answer (GET /api/v1/runs: no answer within 3 s (Resource temporarily unavailable (os error 35))); terminal:
thread 'job_control::in_the_background_no_route_signal_typed_line_or_file_issues_a_pairing_code' (81284) panicked at crates/am-app/tests/serve_job_control.rs:758:21:
GET /api/v1/runs with a session: serve did not answer (GET /api/v1/runs: no answer within 3 s (Resource temporarily unavailable (os error 35))); terminal:
```

## Finishes

- finished 2026-12-21T06:57:44Z, source df81dd6bddab
