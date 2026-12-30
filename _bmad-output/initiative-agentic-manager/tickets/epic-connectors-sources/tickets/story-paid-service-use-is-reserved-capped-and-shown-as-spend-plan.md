---
title: 'Paid service use is reserved, capped and shown as spend'
type: feature
ticket: 25
created: '2026-12-30'
status: built
baseline_revision: f00ef53cd5d4e503640f9de04c20e62d23399d96
route: full
route_source: auto
risk: high
review: quick
review_source: pinned
lenses_ran: [quick]
review_loop_iteration: 0
followup_review_recommended: false
context:
  - '{project-root}/AGENTS.md'
  - '{project-root}/docs/owner-standing-rules.md'
warnings: [oversized]
deferred: []
source_seal: 7daf862299d01361d875ab96d06c72387e092e843a701d5b686c3239ab76d13e
---

<intent-contract>

## Intent

**Problem:** A Source may read through a paid service (a crawl service's credits), and nothing reserves, caps or shows what that costs. AD-9 and AD-39 ask for the reservation before the call, checked against every cap a model call meets.

**Approach:** One new table, `service_spend`, beside the ledger, summed into every cap and meter. A load reserves the most a page can cost before it asks for it, marks it sent, and settles from what the service reports. No paid connector ships yet (12.3 onwards), so the load is proven with a fixture connector.

## Boundaries & Constraints

**Always:** the owner's 17 decisions (approved 2026-12-30, "all as recommended"):

1. New table `service_spend`; the ledger is untouched.
2. Migration 0058, additive, no backfill. A row is inserted only as a reservation, its terms never change, it settles once, is never deleted and holds nothing below zero.
3. The price is the `services` entry of `models/prices.yaml` with the Account's id. No entry, or no rate for the company currency: refused before any request. A service on this Mac costs 0. The missing-`updated:` warning also covers a file that prices only services.
4. Reserved: the most units the call can use times the price; USD exact, the company amount rounded up; an amount that does not fit is refused.
5. Settled from the reported units at the reservation's terms; a part of a unit counts whole; a missing, negative or non-fitting report settles at the reservation. Week and month stay the reservation's.
6. Usage above the reservation settles at the reservation; the excess stands in its own columns, counts in every cap and meter, and raises one notice.
7. A load: `max_spend_per_load`, the owner seat's run, week and month caps, the company week. A step: every cap a model call meets. One writer transaction; the 80% alert works.
8. A cap that would be passed ends the load `failed` with a Budget ask in place of the Failure item, in one transaction with the breach and the paused schedules. Stored pages stay. A second load at the same cap uses the open ask.
9. Raise once on an ended load: a week or month cap is lifted for that period and nothing starts; `max_spend_per_load` is refused and points to the Source's file. A person only, typed twice, covering the spend plus the stopped call.
10. Paused at a breach: `max_spend_per_load`: that Source's schedule; a seat cap: its workflows and its paid Sources; the company cap: every schedule.
11. `sent = no` with the reservation, `yes` just before the request. Never sent: released at 0. Sent: usage if it came, else the reservation. Whatever ends a load closes its open reservations in the same transaction. While Stop everything holds the app reserves nothing; a person's load runs.
12. Counted in the meter, cap lines, `agentic status` and the seat, team, week and run totals, with a new list by Source. A service is never shown with tokens.
13. Audit `service_call.reserved`, `.sent`, `.settled`, `.released`: ids, units, amounts, currency and snapshot only.
14. Estimates leave service spend out and say "model calls only" for a run with a paid tool, until 12.6.
15. A test of a paid Source is refused in plain words until 12.12.
16. A free connector writes no row; a service on this Mac writes one with amount 0 and its units.
17. The writer takes reservations from a workflow step too; only loads are connected now.

Money is i64 micro-units with a rate-snapshot id. Reported usage is untrusted: only a whole number of units is taken from it.

**Never:** change the ledger, an AD, a ticket or the register; add a dependency; let a crate other than the store and the engine name the reserve, sent or settle commands; count a page, byte or daily limit as a budget event.

## I/O & Edge-Case Matrix

| Scenario | Input / State | Expected | Test |
|---|---|---|---|
| Seat week would be passed | reservation over what is left | no request; load `failed` with one Budget ask, no Failure item; schedules paused | `a_reservation_past_the_seats_week_calls_nothing_and_asks` |
| Second load, same cap | ask still open | no second ask | same |
| Reported above reserved | 2 reserved, 5 reported | settled at 2, excess 3 apart, one notice; the next reservation refused | `usage_above_the_reservation_is_counted_and_the_next_is_refused` |
| Usage missing or unreadable | none, negative, too large | settled at the reservation | `missing_usage_settles_at_the_reservation`, money tests |
| Load cap | `max_spend_per_load` | asks; Raise once refused, names the file | `max_spend_per_load_stops_the_call` |
| No price or no rate | Account without a `services` entry | refused, zero requests, no run | `an_unpriced_service_is_refused_before_any_request` |
| Local service | loopback Account | row with units, amount 0 | `a_service_on_this_mac_costs_nothing_and_a_free_page_has_no_row` |
| Stop | before sending / while sent | released at 0 / settled at the reservation | `a_stop_before_sending_releases_and_after_sending_settles` |
| Load ends any way | finish, stop, break-off, kill | no open reservation | `no_ended_load_keeps_an_open_reservation` |
| Raise once | ended load, week cap | cap lifted once, nothing starts | `raise_once_on_an_ended_load_starts_nothing` |
| Test of a paid Source | `account:` set | refused in plain words, zero requests | `a_test_of_a_paid_source_is_refused` |
| Meters | settled + reserved | budgets, status and costs agree | `the_meter_counts_settled_and_reserved_service_spend` |
| Audit | canary in every free text | ids, units, amounts, currency, snapshot only | `the_audit_holds_ids_and_amounts_only` |
| Workflow step | workflow and chain caps | refused past either | `am-e2e/tests/trust/rule_11_service_spend.rs` |
| Upgrade 57 to 58 | old ledger rows | unchanged; table empty | `am-store/tests/service_spend_migration.rs` |
| Any order of reserve, settle, stop | seeded | spend never past a cap but by reported excess; none open after the end | `rule_11_service_spend.rs` |
| Another crate names the commands | xtask check-deps | fails, with file and line | `xtask/tests/check_deps.rs` |

</intent-contract>

## Code Map

- `crates/am-domain/src/money.rs`, `sources.rs` -- the service's cost; the units a page may use and used.
- `crates/am-store/migrations/0058_service_spend.sql`, `src/service_spend.rs` -- the table and its commands (`ServiceCommand`).
- `crates/am-store/src/budget.rs`, `costs.rs`, `sources.rs`, `estimates.rs`, `lib.rs` -- caps, raises, sums, the end of a load.
- `crates/am-engine/src/service_spend.rs`, `web_load.rs` -- the paid call of a load.
- `crates/am-app/src/web_sources.rs`, `prices.rs`, `spend.rs`, `gate.rs`, `workflows.rs` -- the price, the caps, the words.
- `crates/am-api`, `crates/am-server/src/costs.rs`, `web/src/costs`, `web/src/estimate` -- the list by Source; "model calls only".
- `xtask/src/deps.rs` -- the call-site rule.

## Tasks & Acceptance

- [x] Tests first, seen to fail (below).
- [x] Domain, store, engine, app, API, web, xtask, `docs/config-schema.md`.
- [x] Store tests that name the schema version: 57 to 58, the number only.

**Acceptance Criteria:** the matrix, and the ticket's `verify`.

## Implementation Notes

- The builder wrote the tests and the code in one session, tests first, in place of the workflow's two subagents: the design was settled over the store's budget code and a hand-off would have lost it. The review is by a fresh reader.

### Red run

2026-12-30, before any source change. `cargo nextest run --no-fail-fast -p am-config -p xtask -E …`:

```
        FAIL [   0.011s] (1/2) am-config::prices a_price_file_without_a_date_warns
    thread 'a_price_file_without_a_date_warns' (59693687) panicked at crates/am-config/tests/prices.rs:282:5:
    assertion `left == right` failed: []
      left: 0
     right: 1
        FAIL [   0.323s] (2/2) xtask::check_deps a_paid_calls_commands_are_named_only_by_the_store_and_the_engine
    thread 'a_paid_calls_commands_are_named_only_by_the_store_and_the_engine' (59693686) panicked at xtask/tests/check_deps.rs:4395:9:
    crates/am-app/src/web_sources.rs must fail
     Summary [   0.324s] 2 tests run: 0 passed, 2 failed, 981 skipped
```

`cargo nextest run --no-fail-fast -p am-store --test service_spend_migration` (its first run failed on a column my fixture row left out; this is the run after that was put right):

```
        FAIL [   0.305s] (1/1) am-store::service_spend_migration migration_0058_leaves_the_ledger_as_it_was
    thread 'migration_0058_leaves_the_ledger_as_it_was' (59715524) panicked at crates/am-store/tests/service_spend_migration.rs:46:5:
    assertion `left == right` failed
      left: 57
     right: 58
     Summary [   0.306s] 1 test run: 0 passed, 1 failed, 0 skipped
```

`cargo nextest run -p am-domain --test service_cost`:

```
error[E0432]: unresolved imports `am_domain::money::ServicePrice`, `am_domain::money::reported_units`, `am_domain::money::service_cost`
 --> crates/am-domain/tests/service_cost.rs:4:49
error: could not compile `am-domain` (test "service_cost") due to 1 previous error
```

`cargo check --keep-going -p am-e2e --test connectors_caps_spend --test rule_11_service_spend --test rule_11_costs_route --test rule_11_estimate` (each kind of error once):

```
error[E0432]: unresolved imports `am_store::NewServiceCall`, `am_store::ServiceCommand`
  --> crates/am-e2e/tests/trust/rule_11_service_spend.rs:13:38
error[E0425]: cannot find function `uses_a_paid_tool` in module `am_app::workflows`
   --> crates/am-e2e/tests/trust/rule_11_estimate.rs:199:28
error[E0432]: unresolved import `am_app::web_sources::paid_service`
  --> crates/am-e2e/tests/trust/connectors_caps_spend.rs:26:43
error[E0432]: unresolved import `am_engine::web_load::PaidService`
  --> crates/am-e2e/tests/trust/connectors_caps_spend.rs:34:18
error[E0407]: method `most_units` is not a member of trait `PageConnector`
   --> crates/am-e2e/tests/trust/connectors_caps_spend.rs:99:5
error[E0609]: no field `sources` on type `&PeriodCostsDto`
   --> crates/am-e2e/tests/trust/rule_11_costs_route.rs:395:27
error: could not compile `am-e2e` (test "rule_11_service_spend") due to 4 previous errors
error: could not compile `am-e2e` (test "rule_11_estimate") due to 1 previous error
error: could not compile `am-e2e` (test "connectors_caps_spend") due to 18 previous errors
error: could not compile `am-e2e` (test "rule_11_costs_route") due to 9 previous errors
```

The repo's hook refuses every edit under `web/src`, tests included, until this section exists, so the web tests were written after the runs above and run before any other change under `web/src`. `npm --prefix <worktree>/web test -- src/costs src/estimate src/pages/WorkflowsPage.test.tsx`:

```
 FAIL  src/estimate/estimate.test.tsx > the range > says it leaves a paid tool's cost out (story 12.25)
AssertionError: expected 'rough, no history' to be 'rough, no history; model calls only' // Object.is equality
 FAIL  src/costs/Costs.test.tsx > the Costs view > lists what paid services cost by Source, in units, with no tokens (story 12.25)
TestingLibraryElementError: Unable to find an accessible element with the role "table" and name "By Source, this week"
 Test Files  2 failed | 3 passed (5)
      Tests  2 failed | 55 passed (57)
```

`npm --prefix <worktree>/web run typecheck`: 11 errors, all the new fields the types lack, such as:

```
src/costs/Costs.test.tsx(26,3): error TS2353: Object literal may only specify known properties, and 'serviceCalls' does not exist in type 'SpendDto'.
src/pages/WorkflowsPage.test.tsx(24,86): error TS2353: Object literal may only specify known properties, and 'modelCallsOnly' does not exist in type 'EstimateDto'.
```

Second commit (the verify-only review of #366), before its source changes. `cargo nextest run -p am-e2e -p am-config --no-fail-fast -E …`:

```
        FAIL [   0.060s] (1/3) am-config::prices a_service_price_finer_than_a_micro_usd_is_an_error
    thread 'a_service_price_finer_than_a_micro_usd_is_an_error' (60414039) panicked at crates/am-config/tests/prices.rs:223:9:
    assertion `left == right` failed: 0.0000014: []
      left: 0
     right: 1
        FAIL [   0.368s] (2/3) am-e2e::rule_11_service_spend no_reservation_outlives_a_run_that_is_finished_stopped_or_cancelled
    thread 'no_reservation_outlives_a_run_that_is_finished_stopped_or_cancelled' (60414038) panicked at crates/am-e2e/tests/trust/rule_11_service_spend.rs:366:9:
    assertion `left == right` failed: finish
      left: Row { state: "reserved", sent: "no", ended_as: None, settled: None, excess: 0, reported: None }
     right: Row { state: "settled", sent: "no", ended_as: Some("released"), settled: Some(0), excess: 0, reported: None }
        FAIL [   0.687s] (3/3) am-e2e::connectors_caps_spend a_reservation_past_the_seats_week_calls_nothing_and_asks
    thread 'a_reservation_past_the_seats_week_calls_nothing_and_asks' (60414040) panicked at crates/am-e2e/tests/trust/connectors_caps_spend.rs:328:9:
     Summary [   0.688s] 3 tests run: 0 passed, 3 failed, 2404 skipped
```

## Plan Change Log

- The matrix's last column names where three tests ended up (file or full name); no expectation changed.

## Review Triage Log

Round 1 (quick, a fresh reader, by inspection). Each patch had a failing check first, except the two wordings and the ask's count.

| # | Finding | Severity | Route |
|---|---|---|---|
| 1 | A service priced twice took the first entry silently | medium | patch: an error, as for models |
| 2 | `agentic gate` said "its step keeps waiting" for a load that had ended | low | patch: words |
| 3 | The confirmation for an added service price said only that use is counted | low | patch: words |
| 4 | The touch panel also finds a price by provider name, a load only by the Account's id | low | defer (it fails safe) |
| 5 | A seat cap's breach pauses its Sources on a free local service too | low | defer to 12.26 (no Source schedule exists) |
| 6 | The ask pointed to the report for pages the report lacks | low | patch: counted apart |
| 7 | A paid Source whose connector names no cost was asked without a reservation | low | patch: the load ends before any request |
| 8 | The limit on one use covered reports, not reservations | low | patch |
| 9 | A workflow step's open reservation has no closer | low | defer to 12.6, which connects steps |

Round 2 (the same way, a second fresh reader; the last round).

| # | Finding | Severity | Route |
|---|---|---|---|
| 1 | Reported units had no limit where the price is 0, so a report could break the Costs route | medium | patch, seen failing first |
| 2 | A price above 0 that rounds to 0 made a paid service free | medium | patch: an error, seen failing first |
| 3 | A later load that uses an open ask leaves its failed pages out of the Inbox (they are in its report, unless that line could not be written) | low | defer |
| 4 | Once spend is over a cap, a use that costs nothing is refused too | low | defer: the check is older than this story; an owner question |
| 5 | The engine's test of a page refuses a local service too, with "costs money"; `test_is_free` gives those words for a broken Accounts file | low | defer to 12.12 |
| 6 | An excess that takes a cap past 80% raises the alert only at the next reservation | low | defer |
| 7 | Stopping a workflow run closes no service reservation (round 1, 9) | low | defer to 12.6 |
| 8 | The ask's words about failed pages have no test | low | defer |

The manager's verify-only review of #366 (its second commit).

| # | Finding | Severity | Route |
|---|---|---|---|
| 1 | A service price finer than a micro-USD was rounded to the nearest, so 0.0000014 was reserved about 29% too low | medium | patch: refused in plain words (the manager's decision), seen failing first |
| 2 | Finishing, stopping or cancelling a run through the writer left its open service uses reserved | low | patch, seen failing first. The commands that end a run by failing one of its steps still do not close them: they belong to workflow steps, which reserve nothing until 12.6 |
| 3 | The ask said a cap of 0 allows free pages, untrue once spend is over the cap | low | patch: words |
| 4 | The ask said only paid Sources pause | low | patch: words |
| 5 | `Service` stood in the known commands with no note | low | patch: the note |

## Design Notes

- A load's step holds no seat, so the caller passes the owner seat; a workflow step's seat comes from the journal, never from the caller.
- `max_spend_per_load` is the run cap of the pseudo-workflow `source:<id>`, the name a load run already has, so the meter, the breach and the paused schedule all read it with no new scope.
- A load's seat-per-run cap cannot be raised once: the load has ended, so nothing would be lifted. The words point to the seat's file, as for `max_spend_per_load`.
- A seat with `on_breach: stop` still gets the Budget ask on a load (decision 8 names no exception).

## Auto Run Result

Built 2026-12-30. The 17 decisions are built as approved; decision 10 pauses one kind of Source more than it names (round 1, finding 5). About 1,730 lines of code and 1,960 of tests. Two review rounds: 17 findings, 8 patched (one finding was made twice), the rest deferred as low.

- The whole Rust suite before the review: 5,728 run, 2 failed, both of them this story's new tests with a wrong expectation (a month, an error's words); put right and passed.
- After the last patch: am-config and the RULE-11 and connector trust files, 959 passed; clippy clean. Web: 668 passed, typecheck clean; nothing under `web/` changed since.
- The commit's gate runs the whole suite again.
- Second commit: the five findings of the verify-only review above, and nothing else.

## Verification

**Commands:**
- `cargo nextest run -p am-domain -p am-config -p am-store -p am-engine -p am-app -p am-server -p am-e2e -p xtask` -- all pass
- `npm test`, `npm run typecheck` in `web/` -- all pass
- the commit's gate (`just check`)

## Finishes

- finished 2026-12-30T01:22:17Z, source 4c78af6b159a
- finished 2026-12-30T01:47:51Z, source 7daf862299d0
