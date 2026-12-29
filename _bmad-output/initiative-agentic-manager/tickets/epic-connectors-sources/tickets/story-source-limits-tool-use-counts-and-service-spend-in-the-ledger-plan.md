---
title: 'Source limits, tool use counts and service spend in the ledger'
type: feature
ticket: 2
created: '2026-12-30'
status: in-review
baseline_revision: '6a87f64e8a0e19aa9ef97c947ed383ba1301e52c'
route: full
route_source: auto
risk: high
review: full
review_source: pinned
lenses_ran: []
review_loop_iteration: 0
followup_review_recommended: false
context:
  - '{project-root}/AGENTS.md'
  - '{project-root}/docs/config-schema.md'
  - '{project-root}/docs/deferred-register.md'
warnings: ['Owner stop: no test and no source before every OWNER DECISION below is answered']
deferred: []
---

**State: plan only.** No test, source, migration or config file has been written. The story waits for the owner's answers to decisions 1 to 17 and questions A to G.

<intent-contract>

## Intent

**Problem:** A page load stops at its limits, but it does not say so, and the next load starts again at the first page. A Source's schedule starts nothing. A paid service has a price in the config but no place in the ledger, so its cost would pass every cap unseen. A seat cannot set its own limit on uses of a tool.

**Approach:** The load runner names the limit that stopped it and goes on from there next time. Paid service use is reserved before the call, against every cap it falls under, and settled from what the service reports. It counts on the meter and is shown by Source. A seat's file can set a tool's uses per step. The five gaps left by story 12.1 are closed.

## Boundaries & Constraints

**Always:** limits checked before each request; a reservation committed before a paid call is sent; amounts in i64 micro-units, in USD and the company currency, with the rate snapshot id; the writer computes every amount; every row a load writes stays tainted; at least 1 s between two requests to a host.

**Ask First:** anything that changes an answer to decisions 1 to 17; a new crate; a change to an existing trust test's expectation; going past 4,000 lines of code.

**Never:** a model call, a table read or a prompt in a load; a paid call without a committed reservation; a change to an existing ledger row or to how a model call is reserved or settled; an automatic raise or resume; a setting that shortens the 1 s wait; edits to the architecture, PRD, UX, decision record or deferred register.

## I/O & Edge-Case Matrix

"As decided" marks a row that follows the recommendation and changes with the owner's answer.

| Scenario | Input / State | Expected Output / Behavior | Error Handling |
|----------|--------------|---------------------------|----------------|
| Page budget | 20 pages, `max_items_per_load: 5` | Exactly 5 page requests; "Stopped at the 5-page budget"; 15 pages wait | Load succeeds; no Inbox item |
| Next load | After that stop | Pages 6 to 10 | As above |
| Byte limit | Reached in the middle of the list | Stops, names the byte limit | The cut page is reported as today |
| Daily limit | One load more than `max_loads_per_day` | Not started; reason recorded | Refused in words, or a skipped fire |
| Paid call fits every cap | Reservation passes | Reserved, sent, settled from usage | None expected |
| Paid call would pass a cap | Seat's week nearly spent | Zero calls; Budget ask; load ended (as decided) | Other Sources go on |
| Service reports more than reserved | 12 credits for 10 reserved | 10 settled, 2 as excess, all 12 counted (as decided) | Next reservation refused if it no longer fits |
| Service reports nothing | No usage, or not a whole number from 0 up | Settled at the reservation | None expected |
| No price for the paid service | No matching `services` entry | Refused before any request | Names the entry to add |
| Stop before sending | Reservation written, not marked sent | Released at zero | Load ends as stopped |
| Stop or crash after sending | Marked sent, no answer | Settled at the reservation | Load ends as interrupted |
| Stop while a load or test gets ready | During the parser's self-test | Zero requests, robots.txt included | Refused as stopped |
| Ending cannot be written | Store refuses `Finish` once | Next load of the Source ends the old one, then starts | Logged |
| Two processes, one host | Both ask at once | At least 1 s apart | No lock file, no request |
| Tool limit | 3 uses in the seat's file | Fourth call refused and audited | The step goes on |

</intent-contract>

## What the code does today

Read at `6a87f64`. These facts decide the recommendations.

- `ledger.model_call_id` is `NOT NULL UNIQUE` (migration 0001). A service call has no model call, so it cannot be a row of today's table.
- Every cap's sum finds the seat through `model_calls` and `step_runs` (`LEDGER_FROM`, `crates/am-store/src/budget.rs:553`). A load's step has no seat.
- Assistant spend and probe spend each have their own table and are added to the company week (`budget.rs:626`).
- Model usage above its reservation settles as reported. A probe settles at most at its reservation, with the excess only in the audit (`budget.rs:1779`).
- A Budget ask waits on a running step. Raise once is refused when no step waits (`budget.rs:2347`). A Source refuses a new load while an old one is `running`.
- The `services` prices and `max_spend_per_load` are parsed and classified as widening, but nothing uses them.
- **Found while reading:** `max_uses_per_step` in `tools.yaml` never reaches a run. ToolGate enforces the built-in default only; `set_seat_override` is called only by a test. An owner who lowers the limit there today gets no effect.
- The daily limit counts loads started in the last 24 hours, by anyone.
- No paid connector exists yet. The first are story 12.6 (search, per call) and 12.12 (crawl service, per credit). This story proves the ledger with a fixture connector in the tests.

## OWNER DECISIONS

Every change to the ledger, money or budgets. "All as recommended" is a complete answer.

| # | Decision | Recommendation |
|---|---|---|
| 1 | Where service spend is stored | A new table beside the ledger; the ledger is not touched |
| 2 | Migration 0058 | Additive only, no backfill |
| 3 | Which price applies | `services` entry with the Account's id; none means refused |
| 4 | What is reserved | The most the call can use; rounded up |
| 5 | How it settles | From reported usage; at the reservation when missing |
| 6 | Usage above the reservation | Settle at the reservation; count and show the excess apart |
| 7 | Which caps are checked | Load, owner seat, company; plus workflow and chain in a step |
| 8 | A cap that would be passed | The load ends with a Budget ask |
| 9 | Raise once on an ended load | Lifts the cap; starts nothing |
| 10 | Which schedules pause | The Source's, the seat's paid ones, or all for the company cap |
| 11 | Stop and crash | Same rule as model calls; no ended load keeps an open reservation |
| 12 | Meter and costs screen | Counted everywhere; new "By Source" list |
| 13 | Audit entries | Four new ones, ids and amounts only |
| 14 | Estimates | Leave service spend out for now, and say so |
| 15 | Testing a paid Source | Refused until its own story |
| 16 | Free loads | No ledger row |
| 17 | Paid tools inside a step | Ledger ready now, connected in 12.6 |

### 1. Where service spend is stored

- **What changes:** service spend gets a home in the database.
- **Why:** today's ledger row needs a model call.
- **Options:** (a) A new table `service_spend`, with its own Source, run, step, seat, team, workflow, chain, week and month, added into every cap's sum. (b) Rebuild `ledger` so that `model_call_id` may be empty, and add the columns there. (c) Invent a model call for each service call.
- **Recommendation: (a).** No existing money row is copied or rewritten, and it follows the Assistant's and the probe's tables. (b) matches AD-9's words most closely, but it copies every money row and recreates seven integrity triggers. (c) puts false calls in the journal.
- **Affects:** AD-9 and the ticket say "a ledger entry of kind `service`". With (a) the kind is a column of the new table and of what the API returns, so Winston confirms one sentence (proposal P1).

### 2. Migration 0058

- **What changes:** the schema goes from 57 to 58. One new table, its indexes and its triggers: inserted only as a reservation, terms never change, settles once, never deleted, never below zero.
- **Why:** the new rows need the ledger's guarantees.
- **Options:** (a) additive, no backfill; (b) with a rebuild, only if decision 1 is (b).
- **Recommendation: (a).** The usual copy is taken before the migration. Migrations go forward only, so an older build cannot open the project afterwards.
- **Affects:** `crates/am-store/migrations/0058_service_spend.sql`, and the store tests that name the schema version (a number changes, no check is dropped).

| Column group | Columns |
|---|---|
| Identity | `id`, `kind` (`service`), `source_id` (empty for a tool call), `service_id`, `run_id`, `step_run_id`, `seat`, `team`, `workflow`, `chain_id` |
| Terms | `unit`, `units_reserved`, `micro_usd_per_unit`, `company_micro_per_usd`, `currency`, `rate_snapshot`, `prices_updated`, `week`, `month` |
| Amounts, i64 micro-units | `reserved_micro_usd`, `reserved_micro_company`, `settled_micro_usd`, `settled_micro_company`, `excess_micro_usd`, `excess_micro_company` |
| State | `state` (`reserved`, `settled`), `sent` (`no`, `yes`), `ended_as` (`usage`, `reservation`, `released`), `units_reported`, `created_at`, `settled_at` |

### 3. Which price applies

- **What changes:** the `services` section of `models/prices.yaml` is used for the first time.
- **Why:** nothing links a Source's Account to a service price today.
- **Options:** (a) The `services` entry whose `id` is the Account's id. (b) A new `price:` field on the Account. (c) A price id fixed in each connector.
- **Recommendation: (a).** It needs no new field. A paid Account with no entry is refused before any request, and so is a company currency without a rate, as for models. A service on this Mac costs 0 whatever the file says, as a local model does. The file's sha256 is the rate snapshot id. The warning for a missing `updated:` date also covers a file that prices only services.
- **Affects:** `docs/config-schema.md`; stories 12.6 and 12.12 write their entries this way.

### 4. What is reserved

- **What changes:** a new reservation is made before each paid call.
- **Why:** the most a call can cost must fit before it is sent.
- **Options:** (a) The most units the call can use × the price: page budget × credits per page for a crawl, 1 for a search. (b) A flat amount for each call.
- **Recommendation: (a)**, as AD-39 says. The connector states the units; the writer computes both amounts. USD is exact; the company amount is rounded up to the micro-unit. An amount that does not fit in i64 refuses the call. A retry is a new reservation.
- **Affects:** a new pricing function in `am-domain::money`. The model function does not change.

### 5. How it settles

- **What changes:** the reservation is replaced by the real cost.
- **Why:** the reservation is an upper bound.
- **Options:** (a) From the units the service reports, at the reserved terms; at the reservation when there is no usable number. (b) Always at the reservation.
- **Recommendation: (a)**, as AD-9 says. A part of a unit counts as a whole one. A number that is negative or does not fit counts as missing.
- **Affects:** the week and month stay those of the reservation, also when a job ends in the next week.

### 6. Usage above the reservation

- **What changes:** what the ledger says when a service charges more than was reserved.
- **Why:** the ticket says that settled spend is never above any cap and that the next reservation is refused. The money is spent by then, so no ledger rule can undo it. AD-9's rule for models settles as reported and can pass the cap once.
- **Options:** (a) As models: settle as reported. The cap can be passed by that one excess, and Sofia rewords the ticket. (b) Settle at the reservation, with the excess in the audit only, as a probe. The meter then shows less than the bill. (c) Settle at the reservation, keep the excess in its own columns, and count it in every cap and on the meter.
- **Recommendation: (c).** It keeps the ticket's sentence true, the next reservation meets the real total, and nothing is hidden. One notice names the Source and the excess.
- **Affects:** every cap's sum adds the excess of service rows. Model calls keep their rule.

### 7. Which caps are checked

- **What changes:** service spend counts under the caps, and `max_spend_per_load` starts to work.
- **Why:** AD-9 names the Source or step, seat, workflow and company.
- **Options:** (a) A load is checked against `max_spend_per_load`, the owner seat's run, week and month caps, and the company week. A paid tool call in a step is checked against all the caps a model call meets, chain included. (b) A new scope named `source`.
- **Recommendation: (a).** A load is a run, so `max_spend_per_load` is that run's cap and no list of scopes changes. A load has no workflow and no chain, so those two do not apply. All checks are one writer transaction, and the 80% alert works as for the other caps.
- **Affects:** a scheduled and a manual load share the one `max_spend_per_load`, because the Source file has only one. Without it, the other caps and the page budget are the bounds. A seat's model calls and its Sources share the seat's caps, so a costly load can stop the seat's next step.

### 8. A cap that would be passed

- **What changes:** a load can end at a budget.
- **Why:** a model step waits for the answer. A waiting load would block its Source, and its process may be gone when the answer comes.
- **Options:** (a) The load ends as failed, with a Budget ask in place of the Failure item. Pages already stored stay. (b) The load waits, and its Source with it.
- **Recommendation: (a).** Ending the step and the run, the ask, the breach record and the paused schedules are one transaction, so a crash leaves all of them or none. Nothing is sent to the service.
- **Affects:** a new store command, made by the engine only. A second load that meets the same cap uses the open ask.

### 9. Raise once on an ended load

- **What changes:** Raise once is refused today when no step waits. It needs a rule for a load that has ended.
- **Why:** without one, the ask from decision 8 could only be answered with Leave stopped.
- **Options:** (a) For a seat or company cap, Raise once records the raise for that week or month and starts nothing; the person starts the load again. For `max_spend_per_load` it is refused, and the words point to the Source file, as for a chain cap today. (b) Raise once also starts a new load. (c) Leave stopped only.
- **Recommendation: (a).** One click never spends money by itself. Only a person raises, the amount is typed twice, and the raise must cover the spend plus the stopped call, as today.
- **Affects:** the Budget ask's words in the Inbox. This is a confirmation flow, so each commit that touches it gets a verify-only review.

### 10. Which schedules pause

- **What changes:** a Source's schedule can go `paused:budget`.
- **Why:** AD-9 pauses the affected schedules, and today's rule knows only workflows.
- **Options:** (a) `max_spend_per_load`: that Source's schedule. Seat cap: today's workflows, plus the seat's Sources that use a paid service. Company cap: every schedule, as today. (b) Every Source of the seat, free ones too.
- **Recommendation: (a).** A free Source spends nothing, so a seat's cap need not stop it. A person resumes each schedule.
- **Affects:** it takes effect only with the schedule part (question A).

### 11. Stop and crash

- **What changes:** open service reservations are closed when a load ends early.
- **Why:** an open reservation would count against the caps for ever.
- **Options:** (a) The model rule: `sent = no` is committed with the reservation, and `yes` just before the request. Never sent is released at zero; sent settles from usage if it came, else at the reservation. (b) Always at the reservation.
- **Recommendation: (a).** Every command that ends a load closes its open reservations in the same transaction: finished, stopped, broken off or interrupted. While Stop everything holds, the app reserves nothing; a load a person starts by hand still runs, as today.
- **Affects:** a stop during a crawl job may charge the full reservation. Cancelling the job at the service is story 12.12's.

### 12. Meter and costs screen

- **What changes:** service spend appears wherever spend is shown.
- **Why:** the ticket asks for the meter and for This week by Source.
- **Options:** (a) Count it in the meter, the cap lines, `agentic status`, and the seat, team, week and run totals, with a new "By Source" list (Source, service, units, amount). (b) Only the meter and the new list.
- **Recommendation: (a)**, so that the totals agree with each other. A row's kind is said, so tokens are never shown for a service. The new list also appears under This month, which is the same view.
- **Affects:** additive fields in `CostsDto`, the generated types and `web/src/costs`. Totals do not change until a paid service is used.

### 13. Audit entries

- **What changes:** four new entries: `service_call.reserved`, `.sent`, `.settled` and `.released`. A crash is a `.settled` with `at_reservation`.
- **Why:** each ledger write is audited in its own transaction.
- **Options:** (a) these four; (b) reserved and settled only.
- **Recommendation: (a).** They hold ids, units, amounts, currency and snapshot, and never an address, a query or the service's words.
- **Affects:** the audit log only.

### 14. Estimates

- **What changes:** nothing in the estimator.
- **Why:** it reads the history of model calls, and no paid service has a history yet.
- **Options:** (a) Leave service spend out and say "model calls only" wherever a run has a paid tool. (b) Include it now.
- **Recommendation: (a)**, to be taken up in story 12.6 when the first paid tool exists.
- **Affects:** an estimate could be too low from 12.6 on, if that story forgot it. I would ask Sofia to note it there.

### 15. Testing a paid Source

- **What changes:** what Test does when it would cost money.
- **Why:** AD-39 says a test writes nothing, and a paid call must have a ledger row.
- **Options:** (a) Refuse the test of a paid Source, in words, until story 12.12 settles it. (b) Allow it, with a reservation that has no run.
- **Recommendation: (a).** No paid connector exists before then, so nobody loses anything.
- **Affects:** story 12.12 or 12.13 brings the owner the question.

### 16. Free loads

- **What changes:** nothing for website and drop-folder loads.
- **Why:** they cost time, not money.
- **Options:** (a) No row for a free connector; a row with amount 0 and its units for a service on this Mac. (b) A zero row for every load.
- **Recommendation: (a).** The load's own report has its pages and times.
- **Affects:** a stop at the page, byte or daily limit is not a budget event: no ask, no breach record, no paused schedule.

### 17. Paid tools inside a step

- **What changes:** the writer accepts a reservation from a workflow step as well as from a load.
- **Why:** the ticket says "Source or step", but no paid tool exists.
- **Options:** (a) Build and test the writer for both now, and connect only loads. Story 12.6 connects the search tool, with the pause a model call has. (b) Connect both now, with a fixture tool.
- **Recommendation: (a).** One table and one check, with no unused path in the engine.
- **Affects:** the store tests cover a step's workflow and chain caps now; the end-to-end test comes with 12.6.

## Questions that are not about the ledger

- **A. Size and split.** The estimate is about 3,270 lines of code, and 12.1 went over its own. I recommend three stories, in this order: 12.2 with limits, gaps and tool uses (no ledger change); a new one with service spend (decisions 1 to 17); a new one with the Source's schedule (DR-529, which the register allows). The new ones come before 12.6 and 12.13. Sofia would make the split.
- **B. Going on after a limit (DR-530).** I recommend reading first the pages that were never asked for, then those asked for longest ago, in list order. This comes from the ingest reports, so it needs no new table, survives a crash and follows edits to the list. A page that failed waits its turn like the others. Story 12.7 still brings `crawl_frontier` for links that are discovered.
- **C. 1 s between two processes (DR-534).** I recommend closing it: one small file per host in the app's own data folder, locked during a request, holding the time the last request ended. Its name is the host's sha256, so host names are not readable at a glance, though a known name can be checked against it. If the file cannot be locked or read, no request is made. The other choice is to accept the gap, because two projects reading one host in the same second is rare.
- **D. The daily limit.** I recommend keeping "the last 24 hours", with manual loads counted. A refused manual load is told why; a scheduled one is recorded as a skipped fire with its reason.
- **E. A seat's own limit.** I recommend a new seat field `tool_limits:`, a list of tool id and uses per step. The seat's value wins over `tools.yaml`, which wins over the built-in default. This also makes the `tools.yaml` value work for the first time, so a project that has set one will see it enforced.
- **F. Event triggers on a Source.** The config accepts `event:` there. I recommend schedules only for now, with a plain refusal in `agentic validate`, because a load has no chain and AD-44's loop limits do not cover it.
- **G. A load stopped by a limit.** I recommend that it counts as succeeded, with the words in its report and no Inbox item. It did what the file says.

## Other approvals

- **New dependencies:** none. File locks use the standard library, as the project lock does.
- **Loosened checks:** none. One check gets stricter: `cargo xtask check-deps` will let only the engine name the reserve, sent and settle commands, with a failing-first test. A commit that touches `xtask` gets a verify-only review.
- **Migration:** 0058, as decision 2.
- **Security and permissions:**
  - `tool_limits` is a new config field and must be classified. Raising a limit above the one in force is widening and needs the two-step confirmation. Lowering it is not.
  - The words of the Budget ask change (decision 9).
  - The host files of question C are private to the user, hold only a time, and are never given to a child process.
  - No new host, credential, tool grant or network path.

**For Winston, to propose and not edited here:**

| # | AD | Sentence needed |
|---|---|---|
| P1 | AD-9, AD-35 | Service spend is kept in `service_spend`, with kind `service`, and counts in every scope; excess is counted and shown apart |
| P2 | AD-39 | `max_spend_per_load` is the load run's own cap; a load stopped by a budget ends, and a raise starts nothing |
| P3 | AD-39 | A Source with a list of pages goes on from its ingest reports; the 1 s wait is held across processes by host files in the app's data folder |
| P4 | AD-18 | A Source has schedules only, no event triggers, until a load has a chain |
| P5 | AD-11 | The seat's value lives in `tool_limits`, before `tools.yaml`, before the built-in default |

## How each absorbed gap is closed

| Row | How | Test that fails first |
|---|---|---|
| DR-529 | Source schedules enter the same `triggers` table under `source:<id>`, the name a load run already has. The loop starts a load for them; stop, budget and owner pauses apply | `a_sources_schedule_starts_a_load` |
| DR-530 | Question B | `the_next_load_goes_on_after_the_page_budget` |
| DR-531 | The process keeps the ids of its live loads. Before a load begins, a `running` load of the Source that is not live is ended as interrupted, with its reservations. The project lock means no other process has one | `a_load_whose_ending_failed_does_not_block_the_next` |
| DR-534 | Question C | `two_processes_wait_one_second_for_a_host` |
| DR-538 | The mark is taken when the request arrives, before the self-test, and passed on. It is looked at once more just before the first request, then every 500 ms as today. The terminal and drop-folder loads get the same | `a_stop_while_a_load_gets_ready_sends_nothing`, `a_stop_while_a_test_gets_ready_sends_nothing` |

DR-532 (the `justfile`) stays the owner's and DR-533 (fuzz seeds) stays unassigned. Neither is touched.

## Size

Lines, code and tests apart. The estimates are mine, from the size of the files each part changes.

| Part | Crates | Code | Tests |
|---|---|---|---|
| Limits, gaps, tool uses | am-domain 60, am-config 140, am-store 140, am-engine 260, am-connectors 110, am-app 260 | 970 | 1,700 |
| Service spend | am-domain 110, am-store 780, am-engine 260, am-app 230, am-api and am-server 130, web 120, xtask 60, am-testkit 100 | 1,790 | 2,600 |
| Schedule | am-config 40, am-store 60, am-engine 170, am-app 240 | 510 | 900 |
| **Together** | | **3,270** | **5,200** |

As one story it stays under the 4,000-line stop by about 700 lines, with little room for review fixes.

## Code Map

- `crates/am-store/migrations/0058_service_spend.sql`: the table of decision 2.
- `crates/am-store/src/service_spend.rs` (new): reserve, mark sent, settle, release, close a run's open rows.
- `crates/am-store/src/budget.rs`: the sums, the breach of a load, Raise once on an ended load, paused schedules.
- `crates/am-store/src/sources.rs`, `pages.rs`: ending a load closes its reservations; the order of the next load's pages.
- `crates/am-domain/src/money.rs`, `sources.rs`: price of a service; the paid connector's port, which gives its units before it is called.
- `crates/am-engine/src/web_load.rs`, `sources.rs`: named stops, the early mark, live loads, reserve before call.
- `crates/am-engine/src/scheduler.rs`, `crates/am-app/src/schedules.rs`, `serve_driver.rs`: Source schedules.
- `crates/am-engine/src/toolgate.rs`, `crates/am-app/src/run.rs`: the limits reach the gate.
- `crates/am-connectors/src/fetcher.rs`, with the host files in `crates/am-app`.
- `crates/am-config/src/{entities,kinds,widening}.rs`: `tool_limits`.
- `crates/am-app/src/{prices,budgets,spend,web_sources}.rs`, `crates/am-server/src/costs.rs`, `crates/am-api`, `web/src/costs/`.

## Tests to write first

None is written. Each must be seen to fail for the stated reason, and its output pasted here, before any source changes.

| Test | Ticket's check | Why it fails today |
|---|---|---|
| `connectors_caps_pages.rs`: `a_five_page_budget_makes_five_requests_and_says_so` | 1 | The words are missing; the count already holds |
| same: `the_next_load_goes_on_after_the_page_budget` | 1 | Asks for page 1 again |
| `connectors_caps_spend.rs`: `a_reservation_past_the_seats_week_calls_nothing_and_asks` | 2 | No service reservation exists |
| same: `usage_above_the_reservation_is_counted_and_the_next_is_refused` | 3 | As above; expectation follows decision 6 |
| same: `the_meter_counts_settled_and_reserved_service_spend` | 6 | Meter does not know the spend |
| same: `max_spend_per_load_stops_the_call` | 2 | The limit is not used |
| same: `an_unpriced_service_is_refused_before_any_request` | 2 | No price check |
| same: `a_stop_before_sending_releases_and_after_sending_settles` | – | No reservation exists |
| same: `no_ended_load_keeps_an_open_reservation` (finish, stop, break-off, kill) | – | As above |
| same: `raise_once_on_an_ended_load_starts_nothing` | 2 | Refused: no step waits |
| `connectors_caps_tools.rs`: `the_fourth_web_search_of_a_step_is_refused_and_logged` | 4 | A seat file has no such field |
| same: `the_projects_tool_limit_reaches_the_gate` | 4 | Never passed on |
| `connectors_caps_daily.rs`: `a_load_past_the_daily_limit_is_skipped_with_its_reason` | 5 | Manual words exist; no skipped fire |
| `connectors_caps_stop.rs`: the two tests of DR-538, and that of DR-531 | – | See the gaps table |
| `connectors_caps_pace.rs`: `two_processes_wait_one_second_for_a_host`, `no_host_file_means_no_request` | – | The wait is in memory |
| `connectors_caps_schedule.rs`: `a_sources_schedule_starts_a_load`, `a_budget_breach_pauses_the_sources_schedule` | – | The trigger is not read |
| `widening_tool_limits.rs`: raising asks, lowering does not | – | Field does not exist |

All are in `crates/am-e2e/tests/trust/`. Beside them: store tests for the table's triggers, the upgrade from 57 with every old ledger row unchanged, and a step's workflow and chain caps; a property test that no order of reserve, settle and stop lets accepted reservations pass a cap; a costs-screen test for "By Source"; and the `xtask` rule's own test. `web_search` has no runner in this version, so its test uses the gate's test-only runner.

## Tasks & Acceptance

**Execution** (nothing starts before the owner's answers):

- [ ] Record the owner's answers here; Winston and Sofia make their changes.
- [ ] Limits and gaps: tests, their failing output, then source.
- [ ] Service spend: tests, their failing output, migration, writer, engine, meter and screen.
- [ ] Schedule: tests, their failing output, then source.
- [ ] Full review; verify-only pass for `xtask` and Budget ask commits.

**Acceptance Criteria:**

- Given a 5-page budget over 20 pages, when a load runs, then exactly 5 pages are requested and the report says "Stopped at the 5-page budget".
- Given D1-E1's week nearly spent, when a paid load would pass it, then the service gets no call and a Budget ask is raised.
- Given more usage than reserved, when it settles, then settled spend is above no cap and a reservation that no longer fits is refused.
- Given 3 uses per step, when a step calls `web_search` a fourth time, then ToolGate refuses it and the audit holds the refusal.
- Given the daily limit is reached, when a load is due, then it is skipped with its reason.
- Given open and settled service spend, when the meter is read, then it holds both.
- Given each absorbed register row, then its named test passes.

## Hostile input and taint

- A load still calls no model and reads no table, document or prompt. A paid request is built from the Source file only.
- What a service reports is untrusted. Its usage is read as a whole number and nothing else; an absurd one cannot overflow, lower earlier spend or free a reservation. Its error words stay `UntrustedData` and reach neither the audit nor a refusal's fixed words.
- A page cannot change its load's order, limits or price: those come from the Source file, `prices.yaml` and the app's own reports.
- A redirect still gets its own host check, robots.txt and wait, now across processes.
- Rows stay `taint = 1`; no ledger or limit field carries page content.

## Risks

- **Money read in many places.** A sum that forgets the new table would show too little. One function feeds the caps and the meters, and a test compares the meter, the status command and the costs screen on the same data.
- **A raise with no waiting step** is new behaviour in a confirmation flow. It keeps the person, the retyped amount and the minimum.
- **Ending a load that is still alive** (DR-531) would be worse than the gap. Only this process's own list of live loads decides, under the project lock.
- **Host files** can make one process wait for another's slow request, up to 120 s. A stop still ends the wait.
- **Existing tests may change:** `connectors_web_load.rs` loads twice under a one-page limit, and the store tests name schema 57. Each change to an existing expectation will be listed here with its reason.

## Implementation Notes

None yet: stopped before tests, by the owner's order of 2026-12-29.

## Plan Change Log

- 2026-12-30: first version, for the owner's answers.

## Finishes

None. The plan is not finished.
