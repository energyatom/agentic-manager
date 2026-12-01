---
title: 'Writer commands that change nothing say so'
type: bugfix
ticket: 18
created: '2026-12-01'
status: approved
baseline_revision: '0cbc412'
route: full
route_source: auto
risk: medium
review: quick
review_source: ''
lenses_ran: [quick]
review_loop_iteration: 0
followup_review_recommended: false
context:
  - '{project-root}/_bmad-output/initiative-agentic-manager/architecture-agentic-manager/architecture-agentic-manager.md'
  - '{project-root}/docs/owner-standing-rules.md'
  - '{project-root}/docs/deferred-register.md'
warnings: []
deferred: []
---

<intent-contract>

## Intent

**Problem:** Three writer commands commit and audit outcome `ok` while changing no row: `MarkLost` on a settled or unknown call (its entry says `model_call.lost`, with null amounts), `StartStep` on an unknown step id (`step.started`), and `FinishRun` on an unknown run or a run already finished (`run.finished` naming a status it did not set). The audit log then claims a state that was never written (AD-25).

**Approach:** Decide per command (table below): a repeat that is a safe no-op commits one entry with outcome `no change` whose arguments name only what is true; a call, step or run that does not exist is refused in words, with nothing written. The writer's `execute` carries one `no_change` flag per command, so every handler uses the same outcome word.

## Boundaries & Constraints

**Always:** A no-change command returns `Ok(())` and changes no row (ledger, journal, runs, steps). Its entry keeps the action name, takes outcome `no change`, and its args hold only facts (`was`), never an amount, status or reason it did not set. Refusals start `refused:`, name the id and end `nothing was written`. The audit chain still verifies. 3.9's kill-and-resume tests stay green unchanged.

**Never:** Change any ledger amount, settlement rule, taint rule or Actor check. Change `WriteCommand`'s shape or `Writer::exec`'s signature. Edit an AD or the ticket. Touch commands that already refuse. Delete `StartStep` (about 14 test files use it).

</intent-contract>

## Per-command decision (every `WriteCommand`, plus resolve and row writes)

Idempotency rule used: a command a caller may repeat after a crash or race (engine cleanup, 3.9 resume) answers `no change`; a command naming something that does not exist is a bug in the caller, so it is refused where hiding it would hide a fault.

| Command | Today with nothing to change | Decision | Why |
|---|---|---|---|
| `MarkLost` on a settled or lost call | commits `model_call.lost`, null amounts, outcome `ok` | **`no change`**, args `{was: <status>}`, no amounts, no `left_reason` | 3.9 resume and the engine's best-effort cleanup (`settle_open_calls`) read open calls, then mark; a call settled in between must stay a safe repeat (`resume.rs` uses `?`). Refusing would abort a resume. |
| `MarkLost` on an unknown call id | commits `ok`, null amounts | **refuse in words** | Nothing exists to repeat; a wrong id would silently leave a call open and its reservation unreleased. No caller passes an id it did not read from the journal. |
| `StartStep` on an unknown id | commits `step.started` `ok` | **refuse in words** | A start of nothing is a caller bug; no production caller (test fixtures only), so no idempotency to keep. A known step in a non-`queued` state already refuses (`start_attempt`). |
| `FinishRun` on an unknown run | UPDATE hits 0 rows, commits `run.finished` `ok` | **refuse in words** | As `StartStep`. |
| `FinishRun`, run already finished with the same status | rewrites `finished_at`, audits `ok` | **`no change`**, args `{status, was: status}`, `finished_at` kept | Engine finish after a retry or resume (`run.rs` re-finish tests) must stay safe. |
| `FinishRun`, run finished with a different status | overwrites the status (history rewrite) | **refuse in words** | Not a no-op, a rewrite; AD-8 has no edge out of a final state. Implementer greps engine callers first: if one needs it, drop this row, keep the code path as is and register a new DR. |
| `RecordFire` on an unknown trigger | raw SQLite foreign-key text, nothing committed | **refuse in words** (pre-check) | Already commits nothing; only the wording is fixed. |
| `UpsertTrigger` | always sets every column it audits | unchanged, `ok` | Its args are the values it wrote; true even if identical. |
| `SettleCall`, `SettleAndFinish*`, `SettleAndLoopBack`, `LeftWords`, `FinishStep`, `FinishToolCall`, `StartAttempt`, `ReserveCall`, `PauseStep`, `FailWithItem`, `FailBeforeStart`, `ApplyResolution`, `QueueRun`, `StartQueuedRun`, `CancelQueuedRun`, `RecordResume`, `CancelInterruptedRun`, `CreateRun`, `RecordToolCall`, config intents (`Begin`/`Commit`/`Drop`/`Reconcile`), `Writer::resolve_inbox_item`, row writes | already refuse in words (or a constraint error) and commit nothing on a repeat | unchanged | Read in `execute`, `tries.rs`, `resume.rs`, `ledger::settle`, `config_history`, `rows.rs`; each tested by its own story. |
| `Audit` | caller supplies the outcome | unchanged | The caller's word, not the writer's claim. |

## I/O & Edge-Case Matrix

| Scenario | Input / State | Expected Output / Behavior | Error Handling |
|----------|--------------|---------------------------|----------------|
| MarkLost open call | reserved, unsettled | settles at reservation; `model_call.lost`, outcome `ok`, amounts as today | none |
| MarkLost settled call | settled at 4,950 | `Ok`; ledger and call rows identical; one entry `model_call.lost`, outcome `no change`, args `{was: "settled"}` | none |
| MarkLost lost call (twice) | already `lost` | `Ok`; `no change`, `{was: "lost"}`; `left` ignored, no `left_reason` | none |
| MarkLost unknown id | no such call | `Err` "refused: there is no model call X; nothing was written" | no audit entry |
| StartStep known queued | queued step | `step.started` `ok` as today | none |
| StartStep unknown id | no such step | `Err` "refused: there is no step run X; nothing was written" | no entry, no row |
| FinishRun running run | running | finishes; `run.finished` `ok` | none |
| FinishRun same status again | finished `succeeded`, asked `succeeded` | `Ok`; `no change`; `finished_at` and `updated_at` as before | none |
| FinishRun other status | finished `succeeded`, asked `failed` | `Err` "refused: run X finished `succeeded` already ...; nothing was written" | no entry |
| FinishRun unknown run | no such run | `Err` refused in words | no entry |
| RecordFire unknown trigger | no such trigger | `Err` refused in words | no entry, no fires row |

## Code Map

- `crates/am-store/src/lib.rs` -- `execute` (about 1263-1895): `MarkLost`, `StartStep`, `FinishRun` arms and the closing `outcome` match (1884); `WriteCommand` docs (StartStep says "story 3.18's"); `finish_run` (3254) stays for internal callers; unit tests near 4149-4306 use `MarkLost` and `StartStep`.
- `crates/am-store/src/ledger.rs` -- `mark_lost` (null-amounts branch) and `terms`; the module doc line on `MarkLost`.
- `crates/am-store/src/resume.rs` -- `cancel_interrupted` calls `mark_lost` on open calls only; must keep its entries unchanged.
- `crates/am-store/src/audit.rs` -- `append` takes any outcome string (redacted before the hash); no change expected.
- `crates/am-engine/src/{journal.rs,run.rs,resume.rs,scheduler.rs}` -- callers of `MarkLost`, `FinishRun`, `RecordFire`: read only, to confirm no caller depends on the old results.
- `crates/am-store/tests/{ledger.rs,resume.rs,audit.rs,inbox.rs,rows.rs,run_journal.rs}`, `crates/am-e2e/tests/engine/resume_*.rs`, `crates/am-e2e/tests/trust/rule_16_audit_log.rs` -- existing pins of the old behaviour or of the audit chain.
- `docs/deferred-register.md` -- DR-023, DR-127 rows.

## Tasks & Acceptance

**Execution:**
- [ ] `crates/am-store/tests/no_change.rs` -- NEW, written first and shown red: one test per matrix row, plus a repeat test that `MarkLost` run several times on a settled and on a lost call leaves the ledger total unchanged (owner, 2026-12-01) (result, `audit_log` rows for the target, row snapshots before and after, `verify_audit_chain`) -- the ticket's verify, observed through the log
- [ ] `crates/am-e2e/tests/engine/start_step_test_only.rs` -- NEW, written first: scans non-test `src/` of every crate except am-store for `WriteCommand::StartStep` (follow the existing static-scan helper in am-e2e) -- closes DR-127 honestly
- [ ] `crates/am-store/src/lib.rs` -- `const OUTCOME_NO_CHANGE: &str = "no change"`; `let mut no_change = false` in `execute`; outcome match returns it; `MarkLost`, `StartStep`, `FinishRun` arms per the table; `RecordFire` pre-check; fix the `StartStep` and `MarkLost` doc comments
- [ ] `crates/am-store/src/ledger.rs` -- add `call_state(tx, id) -> Option<(status, settled)>`; `mark_lost` loses its not-open branch (callers check first); update module doc
- [ ] `crates/am-store/tests/ledger.rs` (about 676 and 1222-1240), `tests/resume.rs` (679), `src/lib.rs` unit test (4179) -- keep `Ok` results; flip the pinned null-amounts args to `{was}` and outcome `no change`
- [ ] `docs/deferred-register.md` -- close DR-023 (this story) and DR-127 ("contained: no production caller, scan test"); no other row text changes

**Acceptance Criteria:**
- Given a call settled at its usage, when `MarkLost` runs on it, then the result is `Ok`, the ledger and call rows are unchanged, and the one new entry is `model_call.lost` with outcome `no change` and no amount or `left_reason` argument.
- Given a call already settled or lost, when `MarkLost` repeats on it (twice and more), then the ledger total (reserved, settled and left sums for the run and the company scope) is identical before and after every repeat.
- Given a call that does not exist, when `MarkLost` or `RecordFire` (unknown trigger) runs, then the result is a `refused:` error naming the id and no audit entry is written.
- Given an unknown step id, when `StartStep` runs, then it is refused in words and no entry, row or taint changes; given a queued step it still starts and audits `ok`.
- Given a run finished `succeeded`, when `FinishRun succeeded` repeats, then the run's `finished_at` is unchanged and the entry's outcome is `no change`; when `FinishRun failed` is sent, it is refused and the run stays `succeeded`.
- Given any of the above, then `verify_audit_chain` returns none, and no entry with outcome `ok` names a status, amount or reason the command did not set.
- Given 3.9's kill-and-resume suites, when run unchanged, then they pass.
- Given the scan, when run, then no non-test source outside am-store names `WriteCommand::StartStep`.

## Implementation Notes

### Red run (tester, 2026-12-01)

Files: `crates/am-store/tests/no_change.rs` (12 tests), `crates/am-e2e/tests/engine/start_step_test_only.rs` (1 test, registered in am-e2e's Cargo.toml). `cargo nextest run -p am-store --test no_change`: 8 failed, 4 passed.

Failing (new behaviour):
- `mark_lost_on_a_settled_call_says_no_change`: entry outcome is `ok`, expected `no change`.
- `mark_lost_on_a_lost_call_twice_says_no_change_and_ignores_left`: repeat entry outcome `ok`, expected `no change`.
- `mark_lost_on_an_unknown_call_is_refused`: `exec` returned `Ok`, expected a `refused:` error.
- `start_step_on_an_unknown_step_is_refused`: `exec` returned `Ok`.
- `finish_run_on_an_unknown_run_is_refused`: `exec` returned `Ok`.
- `finish_run_with_another_status_is_refused`: `exec` returned `Ok` (status rewritten).
- `finish_run_with_the_same_status_again_says_no_change`: `runs` row changed (`finished_at`/`updated_at` rewritten).
- `record_fire_on_an_unknown_trigger_is_refused`: error is raw SQLite foreign-key text, not `refused: ... nothing was written`.

Passing today (controls/guards): `mark_lost_on_an_open_call_settles_at_the_reservation`, `start_step_on_a_queued_step_starts_it`, `finish_run_on_a_running_run_finishes_it`, and the owner's `repeating_mark_lost_leaves_the_ledger_total_unchanged` (today's code already leaves the ledger alone; it guards the new code). `start_step_test_only` passes (guard, no source outside am-store names the variant).

### Build (implementer, 2026-12-01)

Changed: `am-store/src/lib.rs` (`OUTCOME_NO_CHANGE`, `no_change` flag, `MarkLost`, `StartStep`, `FinishRun` arms, `RecordFire` pre-check, docs), `ledger.rs` (`call_state`, `mark_lost` without its not-open branch). Engine callers grepped and run: none rewrites a final status, so the FinishRun fallback was not needed. The pinned existing tests named in the plan (ledger, resume, lib unit) pin no null amounts and stay green unchanged; the one test that relied on FinishRun of an unknown run (`audit.rs`, chain written by 1.6 binaries) now uses a free `Audit` entry. DR-023 and DR-127 closed. Green: `cargo nextest run -p am-store` 321 passed; `-p am-engine -p am-e2e -p am-app` 1186 passed.

## Plan Change Log

## Review Triage Log

Quick review (Sonnet, 2026-12-01): no important findings. Nits kept as is: USD-only sums in the repeat test (whole ledger rows are also compared, covering the company currency); the scan misses a `use`-imported `StartStep` (none exists; tightened only if one appears); the audit.rs swap keeps `run.finished`/`run-0` naming. Engine FinishRun with a different status after a run finished elsewhere: not reachable, since only `CancelQueuedRun` (queued, no engine) and `CancelInterruptedRun` (interrupted, no live engine) finish a run outside the engine.

## Auto Run Result

Built on Sonnet; `just check` green; store 321/321, engine+e2e+app 1186 pass. DR-023 and DR-127 closed.

## Design Notes

One flag, not per-entry outcomes: every entry of one command shares a transaction and an outcome, and none of the three commands writes two entries. `StartStep` stays as a test-fixture start path (DR-127): the scan makes that a checked fact instead of a comment.

```text
MarkLost{c}: call_state(c)
  None            -> Err(refused: there is no model call c; nothing was written)
  Some(settled)   -> no_change = true; entry model_call.lost {was: status}
  Some(open)      -> as today
```

## Verification

**Commands:**
- `cargo nextest run -p am-store --test no_change` -- expected: FAILS before the code (red run logged in Implementation Notes), passes after
- `cargo nextest run -p am-store` -- expected: all pass
- `cargo nextest run -p am-engine -p am-e2e` -- expected: pass, including `resume_attempt`, `resume_kill_transitions`, `resume_review_round2`, `start_step_test_only`, `rule_16_audit_log`
- `just check` -- expected: fmt, clippy `-D warnings`, nextest, `agentic validate` green

## Estimate

Code: about 110 lines (lib.rs ~70, ledger.rs ~25, register ~4 lines of text). Tests: about 340 lines (no_change.rs ~260, scan ~50, flips ~30). Well under the 4,000-line code stop.

## Questions for the owner

Ledger and audit touched (MarkLost), so asked, not decided. Callers see no new failure for a settled call.
1. `MarkLost` on an already settled or lost call: commit `no change` (ledger untouched, result `Ok` as today). Recommend yes; refusing would break resume's idempotency.
2. `MarkLost` on an unknown call id: refuse in words (today a silent `ok`). Recommend yes; no caller passes an id it did not read from the journal.

**Owner answers (2026-12-01):** "Approve both MarkLost choices as recommended, plus a test that repeating MarkLost leaves the ledger total unchanged. Build 3.18 on Sonnet." Q1 yes, Q2 yes; the repeat test is added to Tasks and Acceptance.
