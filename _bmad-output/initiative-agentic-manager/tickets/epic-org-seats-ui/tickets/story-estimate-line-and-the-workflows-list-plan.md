---
title: 'Estimate line and the Workflows list'
type: feature
ticket: 7
created: '2026-12-29'
status: built
baseline_revision: '900781273fec943e34f9b6fe2309933d5a29f6fb'
route: full
route_source: auto
risk: high
review: quick
review_source: pinned
lenses_ran: ['quick']
review_loop_iteration: 0
followup_review_recommended: false
context: ['{project-root}/AGENTS.md']
warnings: ['oversized']
deferred: []
source_seal: 9d52d41d598b70094c9ea53f05f928bdb49c11c1db3ee1ace3ce0465cc143059
---

<intent-contract>

## Intent

**Problem:** A person starts a run with no idea what it will cost, and the app has no list of workflows: no Run now, no next run, no last result, no place to resume a paused schedule (EXPERIENCE names Workflows for that).

**Approach:** An estimator in am-engine works out a range from a run plan and the ledger's history. The engine stores it with the run in the transaction that starts the run. `GET /api/v1/workflows` gives each workflow's estimate, cap warning and last result. A new Workflows page shows them with the Estimate line and Estimate vs actual components, which epic 6 reuses.

## Boundaries & Constraints

**Always:**
- Money is i64 micro-units in the company currency, summed in i128; prices, rates and rounding come from `am_domain::money::cost`. Each stored estimate names its rate snapshot.
- An estimate is a range with its basis, never one figure and never a modal. No spend at all reads "About ₹0 · no model spend".
- The estimator only reads. It never writes a cap, never blocks a start, and a failed estimate never stops a run.
- History is the workflow's own succeeded, real (not dry-run) runs.
- Working out an estimate calls no provider, reads no key and makes no request.
- Run now is the person's own click or key, sent through the existing run-start command.
- DESIGN.md tokens only; no department vocabulary; generated types only through `cargo xtask gen-types`.

**Never:** no new crate or npm package; no workflow editor, "+ New workflow", Run view, Assistant card or palette (epics 6 and 8); no Estimate accuracy card; no Resume all; no change to a cap, a reservation or what the caps stop; no edit to tickets, UX, architecture or register.

## I/O & Edge-Case Matrix

| Scenario | Input / State | Expected Output / Behavior | Error Handling |
|----------|--------------|---------------------------|----------------|
| First run | fewer than 3 finished real runs | "About €0.03–0.12 · rough, no history" | |
| History | 3 or more | p50–p90 of the last 10 at most, "based on your last N runs" | |
| Same cost each time | 3 equal runs | Still a range around that cost | |
| Dry runs, failed, other workflows | in the ledger | Not counted | |
| Model change | the seat's model edited | The estimate moves within 300 ms, with history too | |
| No spend | every model local, or priced 0 | "About €0 · no model spend" | |
| Cap | top above what a cap leaves | "May stop at the €1 run cap."; the run may still start; the cap file is unchanged | |
| Start | any origin; queued runs when they start | One estimate stored with the run, never changed after | Cannot be worked out: the run starts with none |
| Cannot plan | no price, no rate, broken step | The reason in words; Run now disabled | Config does not load: 409 with the reason |
| Finished run | estimate and actual known | "Estimate €80–120 · Actual €96 · Inside the range", or how much above or below | No estimate: actual only; failed or cancelled: its status, no verdict |
| Run now | click, or ⌘↩ then Return | Started, or queued behind the active run; "started from the app" in the audit and History | Refused: the server's words on the row |
| Pressed twice | double-click, held key, lost answer and retry | One run | |
| Held project | Run now | Refused in words, no run written | |
| Start with no credential | `POST /api/v1/runs` | Refused, nothing written | |
| Paused schedule | `paused:stop` | "Paused by Stop everything" and its own Resume | Refused: the server's words |
| No workflows | empty project | One sentence and one button | |

</intent-contract>

## Code Map

- `crates/am-store`: migration `0056_run_estimates.sql`; new `src/estimates.rs`; `lib.rs` (`WriteCommand::StartEstimated`, `execute`)
- `crates/am-engine`: new `src/estimate.rs`; `run.rs` (`run_on`, `start_queued`)
- `crates/am-api/src/lib.rs`: `EstimateDto`, `CapWarningDto`, `LastRunDto`, `WorkflowDto`
- `crates/am-server`: new `src/workflows.rs`; `state.rs` (`WorkflowSource`), `routes.rs`, `runs.rs` (who may start)
- `crates/am-app`: new `src/workflows.rs`; `serve.rs`
- `web/src/estimate/`, `web/src/pages/WorkflowsPage.tsx`, `web/src/app/{routes,App}.tsx`, `web/src/stop/StopEverything.tsx`

## Tasks & Acceptance

**Execution:**
- [x] tests first: `crates/am-store/tests/run_estimates.rs`, `crates/am-e2e/tests/engine/estimate.rs`, `crates/am-e2e/tests/trust/rule_11_estimate.rs`, `rule_15_run_start.rs`, `route_table.rs`, vitest beside each web module, `web/e2e/workflows.spec.ts`
- [x] am-store: the table, the command, the history and last-run reads
- [x] am-engine: the estimator and the cap warning; stored at start
- [x] am-api, am-server, am-app: the route and its source
- [x] the unit "Run now from the app" below
- [x] web: components, page, ⌘↩, Resume, "Open Workflows"

**Acceptance Criteria:** the ticket's `verify`, item by item.

## Implementation Notes

Decisions (those marked **owner** are listed in the PR for the owner):
1. **owner, security: approved 2026-12-29, with changes.** The ticket wants Run now in the app "through epic 4's run-start command", but story 4.1 refused a browser session there. A signed-in session (cookie, CSRF value, same Origin) may now start a run on `POST /api/v1/runs` alone. The owner's changes: no ⌘R (⌘↩ instead); a held project still refuses; each such start is recorded as started from the app in the audit (`run.started_from_app`) and in Settings › History; a double-click or a retried request starts one run. Budgets, caps, queueing and the refusal without a credential are unchanged. See "Unit: Run now from the app".
2. **owner.** Rough range. Low: one turn a step, its counted prompt, an eighth of its reply budget. High: the expected turns (1 with no tools, up to 3 with tools), the prompt growing by each reply, half the reply budget. Every branch and AI reviewer counts. Loop-backs, returns and retries do not.
3. **owner.** History range: p50–p90 (nearest rank) of the last 10 succeeded real runs, each re-priced from its tokens at today's model, price and rate. Re-pricing is what makes a model change show at once. Narrower than 10% either side of p50, it is widened to that, so it stays a range.
4. **owner.** The cap warning looks at the run cap and at what is left of the workflow's, the company's and the seats' caps, names the tightest one, and never blocks.
5. **owner.** Shown figures round outwards (low down, high up): whole units from 10 up, two decimals under. The verdict compares the actual with the range as shown, with no tolerance.
6. `run_estimates` is a table of its own (insert only), so a run holds a whole estimate or none. `runs.mode` (AD-37) arrives here with only `real` ever written, so history can already leave dry runs out; epic 10 writes `dry_run`.
7. The estimate is stored by a command that wraps the start, in one transaction and one commit: the start's audit entry is unchanged and no run exists without its estimate for a moment.
8. ⌘↩ on the Workflows page goes to Run now, which says its estimate; once more (or Return) starts it, so no key starts spend unseen. ⌘R stays the browser's reload (owner). ⌘4 is left out: a browser keeps it for its own tabs.

### Unit: Run now from the app (owner, 2026-12-29)

Its own change, kept apart for review:
- `am-server/src/runs.rs`: `start` takes a session or the CLI token; anything else is refused as before.
- `am-domain` `RunStartRequest::Manual.from_app` → `am-app/src/serve_driver.rs` → `am-store` `ClaimRunStartKey.from_app`, which writes the audit entry in the transaction that records the key.
- History: `Reader::app_starts` (from the audit log, stored once) → `HistoryDto.starts` → `HistoryPage.tsx`. These rows have no Undo or Restore.
- One run per key: `ClaimRunStartKey` wraps the start (`am_engine::run::StartKey`), so the run, its estimate, its key and the "started from the app" entry commit together or not at all, and a key used twice refuses the second run. The start runs in a task of its own, so a retry finds the key even when the first caller went away. The button ignores a double-click's second click and a held key; the page keeps the key in the tab's `sessionStorage` until an answer names the run, so a retry after a lost answer or a reload sends the same key.
- Tests: `rule_15_run_start.rs`, `HistoryPage.test.tsx`, `WorkflowsPage.test.tsx` ("Run now").

### Red run

2026-12-29, at `9007812` with no file under any `src/` changed.

`cargo nextest run -p am-server --test route_table`:

```
FAIL [   0.011s] (1/4) am-server::route_table the_table_holds_exactly_the_shipped_routes
thread 'the_table_holds_exactly_the_shipped_routes' panicked at crates/am-server/tests/route_table.rs:368:5:
assertion `left == right` failed   (the right side also holds GET /workflows and GET /api/v1/workflows)
Summary [   0.119s] 4 tests run: 3 passed, 1 failed, 0 skipped
```

`cargo nextest run -p am-e2e --test rule_15_run_start`:

```
FAIL [   0.720s] (1/8) am-e2e::rule_15_run_start the_signed_in_window_starts_a_run_as_the_owner_once_per_key
panicked at crates/am-e2e/tests/trust/rule_15_run_start.rs:257:9: HTTP/1.1 403 Forbidden
{"code":"cli-token-required","message":"A run starts over the API only with this launch's CLI token: ..."}
Summary [   0.854s] 8 tests run: 7 passed, 1 failed, 0 skipped
```

`cargo nextest run -p am-store --test run_estimates` and `cargo nextest run -p am-e2e --no-fail-fast --test estimate --test rule_11_estimate` (the API they pin does not exist):

```
error[E0432]: unresolved import `am_store::RunEstimate`
error[E0599]: no variant named `StartEstimated` found for enum `WriteCommand`
error[E0599]: no method named `run_estimate` found for struct `Reader` in the current scope
error[E0599]: no method named `past_runs` found for struct `Reader` in the current scope
error: could not compile `am-store` (test "run_estimates") due to 10 previous errors
error[E0432]: unresolved import `am_engine::estimate`
error[E0432]: unresolved import `am_api::WorkflowDto`
error[E0433]: cannot find `workflows` in `am_app`
error[E0599]: no method named `workflow_source` found for struct `AppStateBuilder` in the current scope
error: could not compile `am-e2e` (test "estimate") due to 4 previous errors
error: could not compile `am-e2e` (test "rule_11_estimate") due to 3 previous errors
```

`npx --no-install playwright test workflows.spec.ts stop.spec.ts` with `AM_E2E_CHANNEL=chrome`, on the web UI and servers built from `9007812`:

```
✘ stop.spec.ts:24:1 › Cmd+. then Return stops the running step, ...   toBeVisible getByText('Stop everything is released. 1 schedule is still paused. Resume it in Workflows.'): element(s) not found
✘ workflows.spec.ts:31:1 › a rough range first, Run now by Cmd+R and Return, ...   waiting for getByRole('link', { name: 'Workflows' })
✘ workflows.spec.ts:80:1 › a schedule paused by Stop everything says so ...   waiting for getByRole('link', { name: 'Workflows' })
3 failed, 6 passed (2.4m)
```

Unit "Run now from the app" (owner, 2026-12-29), before any of its source. `cargo nextest run -p am-e2e --no-fail-fast --test rule_15_run_start`, then again once `starts` was asked of History:

```
error[E0599]: no method named `app_starts` found for struct `am_store::Reader` in the current scope
error[E0559]: variant `RunStartRequest::Manual` has no field named `from_app`
error: could not compile `am-e2e` (test "rule_15_run_start") due to 2 previous errors

error[E0609]: no field `starts` on type `HistoryDto`
error: could not compile `am-e2e` (test "rule_15_run_start") due to 3 previous errors
```

With the route opened and nothing else, the lost-answer test found a second run for one key (the server dropped the request with its connection, before the key was recorded; true of the CLI token's start since 4.1):

```
FAIL [   3.219s] (10/10) am-e2e::rule_15_run_start a_press_whose_answer_is_lost_and_its_retry_start_one_run
panicked at crates/am-e2e/tests/trust/rule_15_run_start.rs:351:5:
assertion `left == right` failed: one run a key   left: 21   right: 11
Summary [   3.220s] 10 tests run: 9 passed, 1 failed, 0 skipped
```

Web, before any file under `web/src` but tests and generated types: `npx --no-install vitest run src/estimate src/pages/WorkflowsPage.test.tsx src/pages/HistoryPage.test.tsx src/stop`:

```
FAIL src/estimate/estimate.test.tsx       Failed to resolve import "./EstimateLine"
FAIL src/pages/WorkflowsPage.test.tsx     Failed to resolve import "./WorkflowsPage"
FAIL src/pages/HistoryPage.test.tsx > shows a run started from the app among them   expected 3, got 2
FAIL src/stop/StopEverything.test.tsx > releases: ... the toast says where they are resumed   Unable to find an element with the text: Stop everything is released. 2 schedules are still paused. Resume them in Workflows.
Test Files 4 failed (4)   Tests 2 failed | 28 passed (30)
```

Fixes of review round 1, tests first. `cargo nextest run --no-fail-fast -p am-e2e --test rule_11_estimate`, `cargo nextest run -p am-store --test run_estimates`, `npx --no-install vitest run src/app/AppSheet.test.tsx src/pages/WorkflowsPage.test.tsx`:

```
FAIL [   2.869s] (1/5) am-e2e::rule_11_estimate a_workflow_whose_account_is_not_allowed_says_so
panicked at crates/am-e2e/tests/trust/rule_11_estimate.rs:248:27: why
Summary [   7.244s] 5 tests run: 4 passed, 1 failed, 0 skipped

error[E0559]: variant `WriteCommand::ClaimRunStartKey` has no field named `start`
error: could not compile `am-store` (test "run_estimates") due to 1 previous error

FAIL src/app/AppSheet.test.tsx > the sheet over the Workflows list > a saved edit reads the estimates again at once, not with the next poll   expected 1 to be greater than 1
FAIL src/pages/WorkflowsPage.test.tsx (8 tests)   Unable to find an accessible element with the role "button" and name "Run now, A"
Tests 9 failed | 14 passed (23)
```

The new store tests of the last run and of a run with no call failed only in that compile error, and the two new page tests (the key after a reload, the words of a first press) only at the button's new name: none was seen failing at its own assertion.

Fixes of review round 2, tests first (`rule_15_run_start`, `run_estimates`, `WorkflowsPage.test.tsx`):

```
FAIL [   4.076s] ( 9/11) am-e2e::rule_15_run_start a_start_that_waits_behind_another_does_not_outlive_a_stop
panicked at crates/am-e2e/tests/trust/rule_15_run_start.rs:403:44: pressed before the stop: Queued { run_id: "01a2c100-5417-716c-8995-a5505f03e1f1" }
Summary [   4.907s] 11 tests run: 10 passed, 1 failed, 0 skipped

FAIL [   3.134s] (9/9) am-store::run_estimates history_is_the_workflows_own_succeeded_real_runs
panicked at crates/am-store/tests/run_estimates.rs:300:5: [PastRun { ..., calls: [PastCall { ..., input_tokens: 70, output_tokens: 512 }, PastCall { ..., input_tokens: 70, output_tokens: 512 }] }, ...]
Summary [   3.135s] 9 tests run: 8 passed, 1 failed, 0 skipped

FAIL WorkflowsPage.test.tsx > a press whose answer was lost is asked again with the same key       expected ... to contain 'Started, and it has ended already.'
FAIL WorkflowsPage.test.tsx > asks with the same key when the browser stores nothing               expected '9011afbb-...' to be '42726434-...'
FAIL WorkflowsPage.test.tsx > a press after a refused one claims no run of the refused press       expected ... to contain 'Started, and it has ended already.'
Tests 3 failed | 11 passed (14)
```

The first commit's gate, after the plan was finished (reopened for this):

```
FAIL [   0.995s] am-e2e::taint_rows_reader_start a_declared_row_that_moves_again_fails_the_step_in_words
FAIL [   0.637s] am-e2e::taint_rows_reader_start a_row_that_moves_again_fails_the_step_in_words
panicked at crates/am-e2e/tests/trust/taint_rows_reader_start.rs:104:5: left: "succeeded"  right: "failed"
Summary [ 347.214s] 3550/5453 tests run: 3548 passed, 2 failed, 8 skipped
```

Then the whole suite, run to its end (four tests, one finding):

```
FAIL xtask::seam_guard (2 tests), seam_guard_config_history, seam_guard_baseline
crates/am-engine/src/estimate.rs:120: names am_domain::CheckedWindow::no_window_checked outside the code that builds requests
Summary [ 537.572s] 5453 tests run: 5449 passed (1 slow), 4 failed, 8 skipped
```

## Plan Change Log

- 2026-12-29, the gate: the estimator read the plan's clock, which the engine reads only once per try of an attempt's start. It takes a fixed moment instead, so a rough range still counts a guidance note that has expired. Plan reopened (`in-review`) for this.

- 2026-12-29: the owner allowed Run now from the signed-in window, with changes (no ⌘R; "started from the app" in the audit and History; one run per key). Decisions 1 and 8, the matrix rows and the unit "Run now from the app" follow it.
- 2026-12-29, review round 1: the key commits with the run (`ClaimRunStartKey` wraps the start), no longer after it.

- 2026-12-29, the whole suite: the estimator built a request only to count it, naming the constructor `seam_guard` keeps to the code that sends requests. It counts the assembled parts (`count::parts_tokens`) and builds no request; the guard is unchanged. Plan reopened a second time for this.

- 2026-12-29, merge of `origin/main` (542d142): one conflict, `web/src/app/App.tsx`, `showSheet`. Both sides kept: a sheet shows over Org and Workflows (this story), and a goal or note sheet stays shut while older files wait (story 5.36). Plan reopened a third time for this.

- 2026-12-29, second merge of `origin/main` (d073778): no text conflict, but `npm run typecheck` failed with `src/stop/StopEverything.tsx(232,19): error TS2304: Cannot find name 'Answer'`: this story had dropped the import, and story 5.38 uses it. Import restored. Plan reopened a fourth time for this.

## Review Triage Log

### 2026-12-29 — Review pass (round 1)
- verdicts: 9 findings — high 0, medium 5, low 4, false 0, maybe-false 0
- findings:
  - `[medium]` `[patch]` a saved model or text edit did not read the estimates again until the 4 s poll — `EditsSnapshot.saves` moves the page. New vitest test, seen failing.
  - `[medium]` `[patch]` the key and its audit entry were written after the run, so a crash between them could start a second run — one transaction now. New store test (failed to compile first).
  - `[medium]` `[patch]` the key was lost when the page was left or reloaded — kept in `sessionStorage`. New vitest test.
  - `[medium]` `[patch]` a workflow on an Account no person allowed showed an estimate that a start would refuse — `RunProviders::Planned` runs the same check. New test in `rule_11_estimate`, seen failing.
  - `[medium]` `[patch]` the last run was the last created, and could be one cancelled while queued — by its end, and only runs that had started. New store test.
  - `[low]` `[patch]` a run with no call and no estimate read "Actual not known" — it cost 0. New store test.
  - `[low]` `[patch]` a first press could be told of an earlier one — see round 2.
  - `[low]` `[patch]` Run now's accessible name did not hold its visible words — "Run now, <name>".
  - `[low]` `[patch]` a run started with no estimate said nothing — a warning in the log; the test now goes through a real start. That behaviour was right already, so the test was not seen failing.

### 2026-12-29 — Review pass (round 2, then verify-only on its fixes)
- verdicts: 4 findings — high 0, medium 1, low 3, false 0, maybe-false 0
- findings:
  - `[medium]` `[patch]` a start waiting behind another one survived Stop everything (older than this story, easier to reach with Run now) — the stop count is read when the start is asked. New test in `rule_15_run_start`, seen failing.
  - `[low]` `[patch]` history counted a call that was never sent — released calls are left out. Store test extended, seen failing.
  - `[low]` `[patch]` the key was lost when the browser refuses only the write — memory is read first. New vitest test, seen failing.
  - `[low]` `[patch]` after a refused press, the next could speak of a run that never was — neutral words. New vitest test, seen failing.
- verify-only: 4 fixed, nothing new.

## Auto Run Result

- **Change:** an estimate for every workflow, stored with each run at its start; the Workflows list with Run now, schedules, Resume, the last run against its estimate and the cap warning; Run now from the signed-in window, recorded as started from the app.
- **Files:** `am-store` (`estimates.rs`, `schedule.rs`, `lib.rs`, migration 0056); `am-engine` (`estimate.rs`, `run.rs`); `am-api` the DTOs; `am-server` (`workflows.rs`, `runs.rs`, `routes.rs`, `state.rs`); `am-app` (`workflows.rs`, `serve_driver.rs`, `providers.rs`, `run.rs`, `budgets.rs`, `config_edit.rs`); `web/src/estimate`, `web/src/pages/{WorkflowsPage,HistoryPage}.tsx`, `web/src/stop`, `web/src/sheet/edits.ts`, `App.tsx`, `routes.tsx`.
- **Review:** round 1 patched 9 (5 medium, 4 low); round 2 patched 4 (1 medium, 3 low); verify-only found nothing. None deferred, none rejected.
- **Follow-up review:** `false`: round 2 was the follow-up pass, and it patched no high.
- **Checked:** see Verification; the full gate runs in the commit.
- **Residual risk:** the rough range is a formula with no history behind it; the owner decides it (decisions 2 to 5).

## Verification

**Commands:**
- `cargo nextest run` on the story's tests (`run_estimates`, `estimate`, `rule_11_estimate`, `rule_15_run_start`, `rule_11_no_engine_raise_or_resume`, `widening_hold_start_paths`, `schedule_fire`) -- green
- `cargo clippy --workspace --exclude am-desktop --all-targets -- -D warnings` -- clean
- `npx vitest run` (642), `npm run typecheck`, `npm run build` in `web/` -- green
- `npx playwright test` with `AM_E2E_CHANNEL=chrome` -- 176 passed. In an earlier run on a busy Mac one test failed once before it reached the Workflows page ("Could not reach the local server" while allowing the project); it then passed 10 times out of 10, and the cause is not known
- `just check`, in the commit -- see the PR

## Finishes

- finished 2026-12-29T09:12:44Z, source 0ca289f768e0
- finished 2026-12-29T09:31:45Z, source 71fbfc1ce003
- finished 2026-12-29T09:34:03Z, source 7e391fada0ee
- finished 2026-12-29T10:00:06Z, source 43c564f6668e
- finished 2026-12-29T10:32:25Z, source 9d52d41d598b
