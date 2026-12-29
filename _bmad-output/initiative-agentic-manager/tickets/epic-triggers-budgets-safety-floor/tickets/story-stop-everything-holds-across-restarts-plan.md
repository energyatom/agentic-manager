---
title: 'Stop everything holds across restarts'
type: feature
ticket: '4'
created: '2026-12-13'
status: built
baseline_revision: '236a7d8'
route: full
route_source: auto
risk: high
review: quick
review_source: pinned
context:
  - '{project-root}/AGENTS.md'
  - '{project-root}/docs/owner-standing-rules.md'
source_seal: 407972c4bfef093dbac1298d38101f1889f9e42cf10ebba77f9f3e8cc968203d
---

<intent-contract>

## Intent

**Problem:** Story 3.11 cancels runs and 4.1 holds `agentic serve`'s loop after `agentic stop`, but only in memory: a restart of `agentic serve` fires schedules again (DR-319, must-close before v0.1). Nothing pauses schedules with reason `stop`, there is no persisted flag, no release command, no API stop or release route, and `agentic status` / `agentic schedules list` cannot say that everything is stopped.

**Approach:** One persisted global stop flag in the store (migration 0036: a one-row `global_stop` table, the last set's nonce and paused count, set/released times and actors). Two writer commands, both `Actor::Human` only: `SetGlobalStop` (flag set; every `active` schedule to `paused:stop`; audited `stop.set`) and `ReleaseGlobalStop` (flag cleared; resumes no schedule; each fire that fell due during the hold is skipped and logged `trigger.skipped` reason `stopped`, its next fire moved past now; audited `stop.released`). While the flag holds the writer itself refuses every start that is not a person's: `CreateRun`/`QueueRun` with an origin other than `manual`, and `StartQueuedRun`/`StartQueuedBranchedRun` of a queued run whose origin is not `manual`. The scheduler loop reads the flag every tick (so a restart stays held); `agentic stop` sets it (through the server's stop request, which the loop now persists as the owner, or directly through the store when no server runs); `agentic stop --release` (interactive TTY, no owner child, not while serve holds the project) and `POST /api/v1/stop/release` (a session only; the CLI token is refused, as schedule resume is until 9.6) clear it; `POST /api/v1/stop` stops through the server.

## Boundaries & Constraints

**Always:**
- Only `Actor::Human` sets or clears the flag (writer check; every engine, scheduler or System command is refused and writes nothing). The release is audited with the Human actor.
- The flag never clears on a schedule resume, a manual start, a restart, a `agentic resume` or `agentic gate`.
- Defaults pending owner (ticket, listed exactly): (1) nothing starts on its own while the flag holds (no scheduled, catch-up, triggered or queued hand-off run); (2) `agentic resume` resumes only interrupted runs and starts no queued run; (3) fires due during the hold are skipped and logged at release, not caught up; (4) trigger events of a manual run during the hold are dropped, not queued (no event triggers exist yet: the writer refuses any non-manual start, so story 4.15's triggers inherit it); (5) releasing resumes no schedule; a `paused:stop` schedule resumes one at a time; one resumed during the hold shows active but held.
- Build details pending owner (ticket): a manual run during the hold runs on a fresh token outside the cancelled one, so a later stop reaches it; a manual run queued behind another starts when that run ends (only `manual` queued runs).
- Nothing is deleted; journal, rows, Inbox items stay.

**Ask First:** none open beyond the owner questions in the PR body.

**Never:** no new dependency; no AD/PRD/UX edit; no CLI-token release over the API; no release from piped input; no auto-release.

## I/O & Edge-Case Matrix

| Scenario | Input / State | Expected |
|---|---|---|
| Stop, no server | `agentic stop`, one active schedule, nothing running | flag set; schedule `paused:stop`; "Stopped 0 running workflows and paused 1 schedule" |
| Stop via serve | stop request taken by the loop | loop persists `SetGlobalStop` as the owner with the nonce, cancels every drive; CLI prints "Stopped N running workflow(s) and paused M schedule(s)" |
| Restart held | flag set, `agentic serve` (FakeClock past a fire) | loop held; nothing fires; driver not asked |
| Resume one schedule | flag set, `schedules resume` | that one `active` (shown held), others `paused:stop`, flag set; its due fire skipped `stopped` |
| Manual run in hold | flag set, `agentic run` | runs to its end; flag set after; its hand-off run stays queued |
| Resume in hold | flag set, `agentic resume` | interrupted run resumed; queued run not started |
| Release | TTY `agentic stop --release` | flag cleared, `stop.released` Human; no schedule resumed; missed fires `trigger.skipped` reason `stopped`; next fires after now |
| Release refused | piped stdin; System actor; CLI token route; no flag | refused in words, nothing written |
| API | `POST /api/v1/stop` (token or session) | flag set, schedules paused, drives cancelled |

## Code Map

- `crates/am-store/migrations/0036_global_stop.sql`, `crates/am-store/src/stop_flag.rs` (new), `lib.rs` (commands, choke points, reader)
- `crates/am-engine/src/scheduler.rs` (held from the store, persisted take, `release_stop`, held words in the list)
- `crates/am-app/src/serve_driver.rs` (manual starts in the hold, fresh token), `run.rs` (`agentic stop` words, `--release`, status line, hand-offs), `resume.rs` (no queued start in the hold), `cli.rs` (held words), `main.rs`
- `crates/am-server/src/routes.rs`, `runs.rs` (`POST /api/v1/stop`, `/api/v1/stop/release`), `am-api` DTO
- Tests: `crates/am-e2e/tests/trust/rule_11_stop_flag.rs`, `rule_11_stop_hold_loop.rs`, `rule_11_stop_route.rs`, `crates/am-app/tests/stop_hold_cli.rs`

## Tasks & Acceptance

Ticket verify, every clause; the ones carried by earlier stories (3.11's 1 s stop and gate close, 4.1's loop stop) keep their tests.

</intent-contract>

## Implementation Notes

### Tests written first (2026-12-13)

- `crates/am-e2e/tests/trust/rule_11_stop_flag.rs` (7 tests: set Human-only and pauses active schedules; restart keeps the flag; release Human-only, resumes nothing, second release refused; writer refuses non-manual creates/queues/queued starts in the hold; resume one schedule shows held; restart with the flag starts nothing; release skips the held fire, next fire on time).
- `crates/am-e2e/tests/trust/rule_11_stop_route.rs` (`POST /api/v1/stop` with the CLI token; release refused for the token, allowed for a session, refused when nothing holds).
- `crates/am-e2e/tests/engine/schedule_loop_work.rs`: 4.1's stop-request test now expects the persisted flag (nonce, Human), `paused:stop`, a held restart and the release.
- `crates/am-app/tests/stop_hold_cli.rs` (3 tests: `agentic stop` words and flag, status and list words; release piped/declined/typed/again; manual run in the hold, hand-off queued, resume starts no queued run until the release).

### Red run

2026-12-13 01:25 IST, `cargo nextest run -p am-e2e --test rule_11_stop_flag --test rule_11_stop_route --test schedule_loop_work -p am-app --test stop_hold_cli`: does not compile (expected, before any src/ change): `release_stop` missing (6), `am_app::cli::release` / `ReleaseContext` missing, `am_store::PAUSED_STOP` missing, `StopWatch.owner` missing, `Reader::global_stop` missing (13), `WriteCommand::SetGlobalStop` (3) / `ReleaseGlobalStop` (1) missing, `ScheduleEntry.held` missing (3).

### Implementation (2026-12-13)

- am-store: migration 0036 (`global_stop`, one row while it holds); `stop_flag.rs` with `SetGlobalStop` / `ReleaseGlobalStop` (Human only), `Reader::global_stop`, `PAUSED_STOP`, `HeldFire`; the writer refuses `CreateRun` / `QueueRun` with a non-`manual` origin and `StartQueuedRun` / `StartQueuedBranchedRun` of a non-`manual` queued run while the flag holds (one choke point for every path, including story 4.15's future triggered runs). Schema version 36 (the version asserts in am-store's tests bumped).
- am-engine scheduler: `StopWatch.owner`; the loop reads the flag every tick (an unreadable store holds); a taken stop request is persisted as `SetGlobalStop` with its nonce before `cancel_all` (a failed write holds in memory until restart, 4.1's fallback); a second request is taken while held (stops runs started since); `release_stop[_with]` computes the held fires; `ScheduleEntry.held`; the DR-241 notice names `agentic stop --release`.
- am-domain: `DRIVER_STOPPED` words name the flag and the release.
- am-app: `ServeDriver` refuses scheduled and queued starts from the persisted flag, lets a person's manual start run, and replaces its stop token at each `cancel_all` (so a later stop reaches a run started in the hold); `agentic stop` persists the flag first on the direct path, words "Stopped N running workflow(s) and paused M schedule(s)", still asks `agentic serve` when nothing runs, and says (exit 1) when another holder keeps the store; `agentic stop --release` (`stop_hold.rs`): TTY, owner children, not while serve holds, flag set, the person types `release`; `agentic status` first line and serve's start line while the flag holds; `agentic schedules list` held line; `agentic run` / `gate` start only a person's queued run in the hold; `agentic resume` starts no queued run in the hold.
- am-server / am-api: `POST /api/v1/stop` (CLI class), `POST /api/v1/stop/release` (session only; CLI token refused in words), `StopDto`.
- Tests changed on purpose: 4.1's `schedule_loop_work` stop test (held across restart, release); `rule_15_run_start`'s driver stop test (manual start in the hold runs on a fresh token; scheduled refused); `stop_cli` C14 (a non-serve holder with nothing running: flag not set, exit 1) and the serve words.

## Review Triage Log

Round 1 (Opus reviewer, 2026-12-13; no high):

1. medium, fixed: `POST /api/v1/stop` returned 500 without cancelling runs when the flag write failed; it now cancels first, then answers `stop-not-persisted` in words.
2. medium, fixed: a serve start in flight across a stop (`is_stopped` read before planning) could register on the fresh token and escape the stop; the driver now counts stops under the drives lock and `register` refuses a start that saw an older count.
3. medium (spec gap), not changed: under `agentic serve` a person's queued manual run does not start in the hold (the CLI starts it). Conservative; owner question 6d in the PR, DR-331.
4. low, fixed: the release route's session check failed open on a missing `Authed`; it now requires a session.
5. low, fixed: `agentic stop` against serve exits 1 when the flag was not written (a stop that does not hold across a restart).
6. low, fixed: a scheduled start refused by the writer's hold refusal (stop landing during planning) is mapped to the driver's stopped refusal, so the skip is logged `stopped`.
7, 8. low, logged as DR-330.
9. low (security note), added to DR-251.

Round 2 (Opus reviewer, 2026-12-13, on a2e9700): no finding at medium or above; the five fixes confirmed (no row or key written by a refused start, lock order drives then stop, the nonce overwrite). Lows recorded, not fixed (no third round):

1. When the flag write fails in `POST /api/v1/stop`, the runs are cancelled but the loop is not held, so schedules fire again next tick; the 500 words should say so, or the driver should hold in memory.
2. `agentic stop` against serve reads the flag once a second after the request file is gone; a busy writer can make a persisted stop exit 1 ("not written yet"); poll for the nonce up to the take timeout.
3. A concurrent `POST /api/v1/stop` overwriting the nonce makes the CLI exit 1 on a stop that holds (fails safe).
4. The writer-refusal mapping matches English words; a shared constant or a typed error would keep it.
5. A person's start cut off by a stop that came while it was starting gets the generic stopped words; better words would say to start it again.

Races in findings 1, 2 and 6 have no deterministic test (they need a write failure or a stop between two awaits); the fixes are small and covered by the existing tests staying green.

## Verification

- 2026-12-13: the new tests green (`rule_11_stop_flag` 7, `rule_11_stop_route` 1, `stop_hold_cli` 3, the changed `schedule_loop_work`, `rule_15_run_start` and `stop_cli` tests); `just check` green (3,616 tests, 8 skipped; check-deps, validate); `just golden` green (17). Disk 83 GiB free before the gate.
- Size: code about +1,020 / -75 lines (src and migration), tests about +1,070.

## Finishes

- finished 2026-12-29T09:33:48Z, source 407972c4bfef
