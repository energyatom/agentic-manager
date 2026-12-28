---
title: 'Live cost meter and Stop everything'
type: feature
ticket: 6
created: '2026-12-28'
status: built
baseline_revision: 'f4b561adae53920b7c48a269197212e4e1cced09'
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
source_seal: 9e531fbfc1967907c176e2249a632ebc8cee5456ce6d776fbed57cfcb408f9e5
---

<intent-contract>

## Intent

**Problem:** The caps, the ledger, Stop everything and its release exist in the API and the CLI, but the app shows no spend, has no stop control and cannot release a stop (DR-332).

**Approach:** The toolbar gets a cost meter and a Stop everything button. Both read the store through `/api/v1`: the meter from `budgets`, the popover from a new `GET stop`. Models & Costs gets a Costs section from a new `GET costs`, whose sums are the ones `agentic status` prints. A banner on every page offers Resume schedules and Release while the stop holds.

## Boundaries & Constraints

**Always:**
- Money is i64 micro-units in the company currency from the config. The meter shows settled plus reserved spend, never a projection.
- Stop, resume and release go through the existing routes, whose handlers write as `Actor::Human`. Each needs a person's own click or key.
- One sum: the meter uses the writer's cap sums; the costs view and `agentic status` share one summing function.
- The popover names only what the API then stops.
- The page keeps working when a new read fails: no meter figure, never a wrong one.
- DESIGN.md tokens only; no department vocabulary; generated types only through `cargo xtask gen-types`.

**Never:** no new crate or npm package, no Inbox or Workflows page (epic 6, 5.7), no estimate accuracy (5.7), no Resume all, no change to a cap or to who may release, no edit to tickets, UX, architecture or register.

## I/O & Edge-Case Matrix

| Scenario | Input / State | Expected Output / Behavior | Error Handling |
|----------|--------------|---------------------------|----------------|
| Rest | 128 of 600 | "₹128 of ₹600 this week", no live region | Read fails: the meter says "Spend not known" |
| No company cap | no `budget.per_week` | "₹128 this week", no percent | |
| Running | a run spends | "… · running"; the text changes at most once a second | |
| 80% | spend ≥ 80% of the cap in force | Amber, "· 80%" (the real floor percent), announced once | |
| At budget | spend ≥ cap, or an open company-week Budget ask this week | "Stopped at budget · ₹600 of ₹600"; announced once; the click shows the ask | |
| Raised cap | the period's cap raised, spend passes 80% of the new cap | A second alert and notice (DR-328); never two for one cap | |
| Costs | seats, teams, weeks, runs | Equal to `agentic status`; local calls 0 with tokens and time | An amount that is not known shows "-" |
| Currency | en-IN page, 120000 INR | ₹1,20,000; the toggle shows USD | Company currency USD: no toggle |
| Stop | ⌘. then Return | Running runs cancelled, waiting runs cancelled and their Inbox items closed, schedules paused, banner on every page | Fails: popover stays, says what did stop |
| Esc | popover open | Nothing stops | |
| Resume one | two paused | Only that one becomes active | Refused: the server's words on its row |
| Release | session | Banner goes; each `paused:stop` schedule stays paused and still resumes on its own | Fails: "It could not be released, so everything is still stopped." |
| Offline | the browser says offline | "Offline" pill; cloud seats "Waiting for network"; local seats unchanged | |

</intent-contract>

## Code Map

- `crates/am-server/src/{stop,runs,routes}.rs` -- the stop handlers, `budgets`, the route table; new `costs.rs`
- `crates/am-store/src/{budget,stop,lib}.rs` -- `sums`, `record_alerts`, `waits`, `Reader::spend`; new `costs.rs`, migration `0055`
- `crates/am-app/src/spend.rs` -- the private `Sum` that moves to am-store
- `crates/am-api/src/lib.rs` -- DTOs
- `crates/am-e2e/src/bin/agentic-e2e.rs` -- an answer may wait, so a call can be in flight
- `web/src/app/{App,Shell}.tsx`, `web/src/pages/AccountsPage.tsx`, `web/src/pages/OrgRoute.tsx`, `web/src/org/live.ts`; new `web/src/costs/`, `web/src/stop/`

## Tasks & Acceptance

**Execution:**
- [x] tests first: `route_table.rs`, `rule_11_stop_route.rs`, `rule_11_budget_status.rs`, `rule_11_budget_alert_notice.rs`, a new `rule_11_costs_route.rs`, vitest beside each web module, `web/e2e/cost-meter.spec.ts`, `web/e2e/stop.spec.ts`
- [x] am-store: spend sums, company week, open company ask, waiting runs, alert per cap (0055)
- [x] am-api and am-server: `GET stop`, `GET costs`, `budgets` with the company week; the stop cancels waiting runs
- [x] web: meter, popover and ⌘., banner, resume, release, Costs, Offline

**Acceptance Criteria:** the ticket's `verify`, item by item, in the two Playwright specs.

## Implementation Notes

Decisions:
1. **The server's stop cancels waiting runs.** A run waiting on a person is not driven, so `POST stop` left it waiting, while AD-8, AD-28 and the owner (2026-12-02, DR-248) say it is cancelled and its item closed, as `agentic stop` does with no server. The handler now writes the same `StopRun` for each. Named in the PR for the owner. Queued runs keep today's behaviour.
2. DR-248 has no drawn words. The popover's sentence adds "cancels 1 run that waits for you; its Inbox item closes as run cancelled".
3. The Inbox and Workflows pages do not exist yet. At budget the meter opens Costs, where the ask's words stand. After a release the toast offers "Resume schedules…" in place of "Open Workflows".
4. DR-328: `budget_alerts` is unique per scope, key, period and cap. A new alert needs a cap above every one alerted before, so a lowered cap never alerts twice.
5. The company week holds model checks and the Assistant too, which `agentic status`'s spend section does not. Costs shows that difference on its own line.
6. Offline is `navigator.onLine`: no host is probed (no telemetry host).
7. One builder wrote the tests and the code; the red run below came first.
8. A driven run that begins to wait for a person just as the stop lands is left waiting by the engine. The server, and the loop that takes `agentic stop`, cancel it once it is no longer driven. A waiting run that cannot be cancelled answers 500 `stop-incomplete`.
9. A failed step stays "Failed" while offline. The released toast stays until dismissed. The runs table shows the newest 100. `GET stop` and `GET budgets` are polled every 4 s, because a stop made in a terminal sends no event.
10. Left out of Costs: the Estimate accuracy card (5.7) and a run-caps line (not in the budgets read).
11. The meter announces through `aria-live="polite"` without `role="status"`: eight existing browser tests expect one status region on a page.
12. `costs.rs` joins `REDACTION_CHECK_SITES` (xtask), as the check asks of a route file that reads the store; it answers through `redacted::json`.
13. The popover also names approved actions that run now and the queued runs that the pause of their schedules cancels (review round 2).

Tests that were not seen failing first: `alert_per_cap_migration.rs` (written after the migration), the late-waiting test in `rule_11_stop_waiting.rs` (written after decision 8's code) and the Stop all colour check in `stop.spec.ts` (written with its fix, after the blue button was seen in a picture).

Matrix audit (each row has a test):

| Row | Test |
|---|---|
| Rest, Running, 80%, At budget, No company cap, failed read | `meter.test.ts`; `cost-meter.spec.ts` test 1; `rule_11_costs_route` company week and ask |
| Raised cap | `rule_11_budget_alert_notice` eighty percent of a raised cap; `alert_per_cap_migration` |
| Costs, Currency | `rule_11_costs_route`; `Costs.test.tsx`; `cost-meter.spec.ts` test 2 |
| Stop, Esc, Resume one, Release | `rule_11_stop_waiting`; `StopEverything.test.tsx`; `stop.spec.ts` |
| Offline | `network.test.ts`; `cost-meter.spec.ts` test 3 |

### Red run

2026-12-28, at `f4b561a` with no file under any `src/` changed.

`cargo nextest run -p am-server --test route_table`:

```
FAIL [   0.031s] (2/4) am-server::route_table the_table_holds_exactly_the_shipped_routes
thread 'the_table_holds_exactly_the_shipped_routes' panicked at crates/am-server/tests/route_table.rs:358:5:
assertion `left == right` failed   (the right side also holds GET /api/v1/costs and GET /api/v1/stop)
Summary [   0.342s] 4 tests run: 3 passed, 1 failed, 0 skipped
```

`cargo nextest run -p am-e2e --test rule_11_budget_alert_notice` (DR-328):

```
FAIL [   0.642s] (3/6) am-e2e::rule_11_budget_alert_notice eighty_percent_of_a_raised_cap_raises_its_own_notice_once
panicked at crates/am-e2e/tests/trust/rule_11_budget_alert_notice.rs:158:5:
assertion `left == right` failed: 80% of the raised cap
  left: 1
 right: 2
Summary [   0.691s] 6 tests run: 5 passed, 1 failed, 0 skipped
```

`cargo nextest run -p am-e2e --no-fail-fast --test rule_11_costs_route --test rule_11_stop_waiting` (the API they pin does not exist):

```
error[E0432]: unresolved import `am_api::StopStateDto`
error[E0432]: unresolved imports `am_api::CostsDto`, `am_api::SpendDto`
error[E0609]: no field `waiting_runs` on type `StopDto`
error[E0609]: no field `company_week` on type `BudgetsDto`
error[E0609]: no field `company_ask` on type `BudgetsDto`
error: could not compile `am-e2e` (test "rule_11_stop_waiting") due to 2 previous errors
error: could not compile `am-e2e` (test "rule_11_costs_route") due to 5 previous errors
```

`npx playwright test cost-meter stop.spec` with `AM_E2E_CHANNEL=chrome`, on the web UI and servers built from `f4b561a` (the second test first failed on its own fixture, which had no local model list; the line here is from the rerun after that was added):

```
✘ cost-meter.spec.ts:48:1 › the meter ticks at most once a second, ...   toHaveText getByTestId('cost-meter'): element(s) not found
✘ cost-meter.spec.ts:88:1 › the Costs view equals `agentic status`, ...  toContainText getByTestId('cost-meter'): element(s) not found
✘ cost-meter.spec.ts:130:1 › offline: a pill beside the meter, ...       getByText('Offline', { exact: true }): element(s) not found
✘ stop.spec.ts:24:1 › Cmd+. then Return stops the running step, ...      toHaveText getByTestId('cost-meter'): element(s) not found
✘ stop.spec.ts:94:1 › a stop made in the terminal shows in the app ...   getByRole('region', { name: 'Everything is stopped' }): element(s) not found
```

`npx vitest run src/costs src/stop src/org/network.test.ts` (written after the runs above, because the edit hook takes a file under `web/src` only once a red run is logged; still before any source):

```
FAIL src/costs/meter.test.ts          Cannot find module './meter'
FAIL src/costs/Costs.test.tsx         Failed to resolve import "./Costs"
FAIL src/org/network.test.ts          Cannot find module './network'
FAIL src/stop/StopEverything.test.tsx Failed to resolve import "./StopEverything"
Test Files  4 failed (4)
```

## Plan Change Log

## Review Triage Log

### 2026-12-28 — Review pass (round 1)
- verdicts: 13 findings — high 0, medium 8, low 5, false 0, maybe-false 0
- findings:
  - `[medium]` `[patch]` an older, overtaken company ask hides the one that stands — the cap filter ran after `LIMIT 1`; it is now in the query. New test in `rule_11_costs_route`, seen failing.
  - `[medium]` `[patch]` Cancel, Keep stopped and Esc close a dialog whose command is on its way — they now wait for its answer. Two new vitest tests, seen failing.
  - `[low]` `[patch]` a failed release always says "still stopped" — it says so only when that was read. New vitest test, seen failing.
  - `[medium]` `[patch]` the popover names old counts after a failed read — `stopRead` says whether the last read succeeded; if not, no count is claimed. New vitest tests, seen failing.
  - `[medium]` `[patch]` one failed read stops the meter, and nothing refreshes it at rest — a failed read keeps `running`, and the 4 s poll reads the budgets too (also at a new week). New vitest tests, seen failing.
  - `[medium]` `[patch]` `stop-not-persisted` left out the waiting runs it cancelled — both answers became one that names them. No test: no seam makes that write fail.
  - `[medium]` `[patch]` `agentic stop` against a running server left waiting runs — both paths now share `am_engine::scheduler::cancel_waiting`. New test in `rule_11_stop_waiting`, seen failing. Goes with decision 1 to the owner.
  - `[medium]` `[patch]` the late cancel gave up after 10 s — it now waits until each run is let go, and tries a failed cancel again for 5 s. The existing late-waiting test covers the normal path only.
  - `[low]` `[patch]` 80% of a raised cap was not announced after a stop — any change to amber is announced. Amber to amber under a new cap stays silent: it is no change of state. New vitest case, seen failing.
  - `[medium]` `[patch]` workflow caps were not shown — a "Workflow caps" table, only when there is one. New vitest test, seen failing.
  - `[low]` `[patch]` the meter stood at the toolbar's right — it follows the company's name, as DESIGN.md says.
  - `[low]` `[patch]` the running ring and the figure's colour were missing — both tokens are applied.
  - `[low]` `[patch]` Costs read everything again each second of a run — unchanged budgets stay the same object, so it reads again only when a figure moved. The unlimited `runs` list is left: a local read, and the view shows 100.

### 2026-12-28 — Review pass (round 2, then verify-only on its fixes)
- verdicts: 8 findings — high 0, medium 7, low 1, false 0, maybe-false 0
- findings:
  - `[medium]` `[patch]` the Budget ask says to run `agentic gate`, which is refused while the server runs — it now says to stop `agentic serve` first. Vitest case, seen failing.
  - `[medium]` `[patch]` the open Costs view went stale when no budget moved (every free run; from round 1's last fix) — it also reads every 4 s. New vitest test, seen failing.
  - `[medium]` `[patch]` a failed Costs read was never tried again — same fix, same test.
  - `[medium]` `[patch]` 80% was announced again for the same cap — `Announcer` keeps the highest cap whose 80% was passed in the week. New vitest cases, seen failing.
  - `[medium]` `[patch]` Cmd+. during a release opened a popover that the release's answer closed — a dialog closes only itself. New vitest test, seen failing.
  - `[low]` `[patch]` Done and Esc closed Resume schedules while a resume was on its way — they wait for its answer. New vitest test, seen failing.
  - `[medium]` `[patch]` the popover left out approved actions that run now and the queued runs a pause cancels — `approvedCalls` and `queuedRuns`; the count and the cancel share `schedule::queued_of`. New Rust test (failed to compile first: no such field) and vitest case, seen failing. No test drives a non-zero `approvedCalls` through the server.
  - `[medium]` `[patch]` `agentic stop` against a server dropped a failed first cancel of the waiting runs — tried again each tick. No test: no seam makes that write or read fail.
- verify-only: 5 fixed; 3 followed up:
  - an ask that stops the company below 80% used up the 80% announcement — the spend itself decides now. New vitest case, seen failing.
  - the first cancel was still dropped when the store could not be read twice — it stays owed until one read succeeds or the stop is released. No test, same reason.
  - an answer that throws left a dialog that could not be closed — `finally` in both commands. No test.

## Auto Run Result

- **Change:** the cost meter, Stop everything with its popover, banner, Resume schedules and Release, and the Costs section of Models & Costs; `GET costs` and `GET stop`; one 80% alert per raised cap (migration 0055); a stop cancels the runs that wait for a person.
- **Files:** `am-store` (`costs.rs`, `budget.rs`, `stop.rs`, `stop_flag.rs`, `schedule.rs`, migration 0055) reads and rules; `am-server` (`costs.rs`, `stop.rs`, `routes.rs`) the routes; `am-engine/scheduler.rs` the waiting runs of a terminal stop; `am-api` the DTOs; `am-app/spend.rs` uses the shared sums; `xtask/deps.rs` one check entry; `web/src/costs`, `web/src/stop`, `web/src/org/network.ts`, `App.tsx`, `Shell.tsx`, `routes.tsx` the app.
- **Review:** round 1 patched 13 (8 medium, 5 low); round 2 patched 8 (7 medium, 1 low); verify-only led to 3 follow-ups. None deferred, none rejected.
- **Follow-up review:** `false`: round 2 was the follow-up pass, and it patched no high.
- **Checked:** 4,008 Rust tests of the six touched crates, 596 vitest tests, clippy and the type check green; the full browser suite and `just check` are named in the PR.
- **Residual risk:** the retries of a failed cancel have no test; the three verify-only follow-ups were not reviewed again.

## Verification

**Commands:**
- `cargo nextest run -p am-store -p am-server -p am-app -p am-e2e` -- green
- `npm test`, `npm run build` in `web/` -- green
- `npx playwright test` with `AM_E2E_CHANNEL=chrome` -- green
- `just check`, in the commit -- green

## Finishes

- finished 2026-12-28T08:23:35Z, source 9e531fbfc196
