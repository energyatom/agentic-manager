---
title: "A seat's cap pauses only its paid Sources"
type: bugfix
ticket: 28
created: '2026-12-31'
status: built
baseline_revision: '641e52210df21348b2069d948e7c6a7705f1ca10'
route: oneshot
route_source: auto
risk: high
review_loop_iteration: 0
context: []
source_seal: 4ccbcc16a611c0d4843a079e0e4550dc5c866770fb66ae86b1e0693a151ac429
---

<frozen-after-approval reason="human-owned intent — do not modify unless human renegotiates">

## Intent

**Problem:** When a seat's cap is passed, the app pauses the schedules of all the seat's Sources that read through an Account, also those on a free service (DR-554). The owner's decision 10 of story 25 names the paid ones only.

**Approach:** The seat's list of what its cap pauses takes only its paid Sources: those whose service costs money by the price list. A service on this Mac costs 0 and is free. A Source whose price cannot be decided counts as paid. The seat's workflows, and everything under the company cap, pause as before. The Budget ask says so. No cap, reservation or ledger rule changes.

</frozen-after-approval>

## Implementation Notes

Oneshot: under 150 lines of code expected, in `am-app` (the decision), `am-store` (what a refused free load pauses) and `am-engine` (the ask's words).

### Decisions

- **One decision of a service's price.** What a load reserves with and whether its Source is paid come from the same function, so the two cannot differ. It is paid unless that function gives a price of 0.
- **What counts as undecided, so paid:** an error in this Mac's Accounts file, an Account it does not have, an Account that is no crawl service, no `services` entry, no rate for the company currency. Also every case where the Accounts file was not read.
- **A service elsewhere that the price list prices at 0 is free.** The ticket says "costs money by the price list".
- **A free load refused at the seat's cap keeps its schedule.** Until DR-559 is answered, a load that costs nothing is refused once spend is over the cap, and the writer added the refused load's own Source to what it paused. The ticket's note says that the schedule stays active. So the writer leaves it out when the load reserved nothing. A load that reserves money always pauses its own Source, whatever the list says.
- **The ask of a step.** A seat's cap met by a workflow step pauses the same Sources, but its ask named workflows only. For a seat's cap both asks now use the same words.

### Red run

2026-12-31, on the unchanged source, before any `src/` edit. `cargo nextest run -p am-e2e --test connectors_caps_spend --no-fail-fast`:

```
FAIL [   2.653s] ( 4/19) am-e2e::connectors_caps_spend a_reservation_past_the_seats_week_calls_nothing_and_asks
thread 'a_reservation_past_the_seats_week_calls_nothing_and_asks' (69756680) panicked at crates/am-e2e/tests/trust/connectors_caps_spend.rs:331:9:
The active schedules of the seat's workflows, and of its Sources that cost money or whose price cannot be decided, are paused (budget): The load of Source `paid` stopped before its next paid page: [...] The active schedules of the seat's workflows, and of its Sources that read through an Account, free ones too, are paused (budget) until you resume them. [...]
FAIL [   3.347s] (10/19) am-e2e::connectors_caps_spend a_free_load_refused_at_the_seats_cap_keeps_its_schedule
thread 'a_free_load_refused_at_the_seats_cap_keeps_its_schedule' (69756681) panicked at crates/am-e2e/tests/trust/connectors_caps_spend.rs:409:9:
assertion `left == right` failed: source:here
  left: "paused:budget"
 right: "active"
FAIL [   3.364s] (11/19) am-e2e::connectors_caps_spend a_seats_cap_pauses_only_its_paid_sources
thread 'a_seats_cap_pauses_only_its_paid_sources' (69756697) panicked at crates/am-e2e/tests/trust/connectors_caps_spend.rs:409:9:
assertion `left == right` failed: source:here
  left: "paused:budget"
 right: "active"
FAIL [   3.446s] (12/19) am-e2e::connectors_caps_spend a_seats_cap_met_by_a_step_pauses_only_its_paid_sources
thread 'a_seats_cap_met_by_a_step_pauses_only_its_paid_sources' (69756691) panicked at crates/am-e2e/tests/trust/connectors_caps_spend.rs:409:9:
assertion `left == right` failed: source:here
  left: "paused:budget"
 right: "active"
Summary [   5.158s] 19 tests run: 15 passed, 4 failed, 0 skipped
```

`the_companys_cap_pauses_every_schedule`, now with paid, undecided and free Sources, passed before the change: it shows what must stay.

`a_source_whose_price_cannot_be_decided_is_paused` was added after the change, with the tests' shared steps moved into helpers; it was not run on the unchanged source.

## Review Triage Log

None yet: the ticket asks for a separate verify-only review pass before merge.

## Verification

**Commands** (each with its own `export CARGO_TARGET_DIR=~/cargo-target/s1228`):
- `cargo nextest run -p am-e2e --test connectors_caps_spend --test connectors_schedule --test rule_11_service_spend --test rule_11_budget_breach` -- expected: passes
- `cargo nextest run -p am-app --lib prices` -- expected: passes
- `just check`, by the commit -- expected: passes

## Finishes

- finished 2026-12-31T07:08:42Z, source 4ccbcc16a611
