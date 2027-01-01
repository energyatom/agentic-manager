---
title: "Above a cap only a free use on this Mac goes through"
type: feature
ticket: 38
created: '2027-01-01'
status: built
baseline_revision: '3837d68e664edd8587e5a773f956c0f0e088bc00'
route: oneshot
route_source: auto
risk: high
review_loop_iteration: 0
context: []
source_seal: 14a943144e8b18310b0129a5e9568b6601b714744a92389ecd4a9abfd3af544e
---

<frozen-after-approval reason="human-owned intent — do not modify unless human renegotiates">

## Intent

**Problem:** Once spend is over a cap, the app refuses every further use, also one that costs nothing, so a seat on a free local model stops as well (DR-559). A schedule whose fires are refused again and again raises a new Budget ask for each fire once the first was answered 'Leave stopped' (DR-601 (1)).

**Approach:** Owner, 2026-12-31, option B (AD-9 as amended): above a cap a use goes through only if its price is known to be 0 and it runs on this Mac. Everything else is refused as before. Repeated refused fires at the same cap share one Budget ask, also after 'Leave stopped', until another cap, a new period or a changed cap. The ask says that the schedule stays active and will be refused again, where that is so.

</frozen-after-approval>

## Implementation Notes

Oneshot, in `am-store` (the check and the shared ask) and `am-engine` (what runs on this Mac, and the words).

### Decisions

- **What runs on this Mac.** For a model, the rule that already decides whether a drop folder's records may reach it: a price that is local (a loopback endpoint), a model name that is not a cloud model's, and a provider that does not report the model off this Mac. It is decided for each try, so a paid fallback of a free model is refused. For a service, its Account's endpoint is on this Mac.
- **The store fails closed.** `CallCaps.on_this_mac` is false unless the engine sets it, and the store still asks for a local price and a reservation of 0. The Assistant's calls and the Account probe never set it.
- **What stays refused although it costs 0.** A model of a listed Account on a loopback address, because the app cannot check which model that server runs (`Unchecked` in `crates/am-app/src/run.rs`), and an Ollama model whose place is remote or could not be read. The ticket refuses a use whose place cannot be decided.
- **Which caps let a free use through.** Run, seat (run, week, month), workflow (week, month), company week and chain. A single call's and a step's cap hold (AD-9), and so does `max_spend_per_load` (a load limit). A cap that cannot be checked refuses, as before.
- **One ask for a schedule's refused loads.** An open ask is joined as before. If there is none, a load that no person started joins the latest ask at that cap when it was answered 'Leave stopped' and the cap's amount and currency are the same. Each refused load still has its breach row and audit entries.
- **A person's own load or run asks anew.** After 'Leave stopped' a person who starts it again gets an ask, or could not raise the cap once. Owner, 2027-01-01: "A load or run a person starts may ask again after Leave stopped; automatic fires still don't ask again until a new period or a changed cap." So an ask at the same cap that ended with no answer (a person stopped their run) does not hide an earlier 'Leave stopped' from a fire.
- **A workflow's scheduled runs share an ask too,** for the week, month and company caps. A run's own cap, a seat's cap per run and a chain's cap have a new period with each run, and a raise holds for that run only, so each has its own ask as before.

### Red run

2027-01-01, before any source change: `cargo nextest run -p am-e2e --test rule_11_free_use_above_cap --test connectors_caps_spend --test trigger_chain_budget --no-fail-fast`. The 26 that pass are guards and earlier tests.

```
panicked at crates/am-e2e/tests/trust/connectors_caps_spend.rs:331:9:
Once spend is over the cap, only a use that costs nothing and runs on this Mac goes on.: The load of Source `paid` stopped before its next paid page: ... A cap of 0 refuses a paid page; a free one is refused only once spend is over the cap. ...
panicked at crates/am-e2e/tests/trust/connectors_caps_spend.rs:514:13:
assertion `left == right` failed
  left: ("failed", 0)
 right: ("succeeded", 1)
panicked at crates/am-e2e/tests/trust/rule_11_free_use_above_cap.rs:126:9:
assertion `left == right` failed: seat week: RunOutcome { ..., status: "waiting_human", ... }
  left: "waiting_human"
 right: "succeeded"
panicked at crates/am-e2e/tests/trust/rule_11_free_use_above_cap.rs:177:9:
assertion `left == right` failed: run
  left: ("waiting_human", 0)
 right: ("succeeded", 1)
panicked at crates/am-e2e/tests/trust/rule_11_free_use_above_cap.rs:473:17:
assertion `left == right` failed: ServicePrice { micro_usd_per_unit: 0, local: true }: Err(OverCap(CapBreach { scope: SeatWeek, scope_key: "seat-a", period: "2026-11-23", spend_micro: 100000, reservation_micro: 0, cap_micro: 50000, ... }))
  left: false
 right: true
panicked at crates/am-e2e/tests/trust/rule_11_free_use_above_cap.rs:549:9:
assertion `left == right` failed
  left: "01a2cdb6-7afd-7479-8a50-b0c6cf71bd3a"
 right: "01a2cdb6-7af7-7114-94f1-f21693edab4b"
panicked at crates/am-e2e/tests/engine/trigger_chain_budget.rs:171:5:
  left: "running"
 right: "succeeded"

     Summary [   4.374s] 39 tests run: 26 passed, 13 failed, 0 skipped
        FAIL [   1.818s] ( 3/39) am-e2e::connectors_caps_spend a_reservation_past_the_seats_week_calls_nothing_and_asks
        FAIL [   2.506s] ( 9/39) am-e2e::connectors_caps_spend a_cloud_service_priced_at_0_is_refused_and_its_fires_share_one_ask
        FAIL [   0.614s] (13/39) am-e2e::rule_11_free_use_above_cap a_loads_own_limit_is_asked_about_once_for_each_source
        FAIL [   1.712s] (20/39) am-e2e::connectors_caps_spend over_a_cap_a_load_through_a_service_on_this_mac_goes_on
        FAIL [   0.520s] (23/39) am-e2e::rule_11_free_use_above_cap a_workflows_refused_fires_share_one_ask_after_leave_stopped
        FAIL [   0.453s] (27/39) am-e2e::rule_11_free_use_above_cap over_a_cap_a_free_models_paid_fallback_is_refused
        FAIL [   0.411s] (28/39) am-e2e::rule_11_free_use_above_cap over_a_cap_a_model_that_costs_0_but_is_not_known_to_be_here_is_refused
        FAIL [   0.427s] (29/39) am-e2e::rule_11_free_use_above_cap over_a_cap_a_model_on_this_mac_goes_on_and_a_paid_one_does_not
        FAIL [   0.428s] (30/39) am-e2e::rule_11_free_use_above_cap over_a_runs_own_cap_a_model_on_this_mac_goes_on
        FAIL [   0.405s] (34/39) am-e2e::rule_11_free_use_above_cap the_refused_loads_of_a_schedule_share_one_ask_also_after_leave_stopped
        FAIL [   0.421s] (35/39) am-e2e::rule_11_free_use_above_cap the_call_count_holds_for_a_free_use_over_a_cap
        FAIL [   0.412s] (36/39) am-e2e::rule_11_free_use_above_cap uses_at_the_same_moment_never_let_a_paid_one_through
        FAIL [   0.543s] (37/39) am-e2e::trigger_chain_budget over_the_chains_cap_a_model_on_this_mac_goes_on
error: test run failed
```

Second red run, 2027-01-01, after the owner's answer on a person's own run and before its source change: `cargo nextest run -p am-e2e --test rule_11_free_use_above_cap --no-fail-fast`. The test then also had a second case, a person's run that still waits; it was taken out after the change, because a workflow has one run at a time and no fire starts then.

```
    thread 'a_persons_unanswered_ask_does_not_let_a_fire_ask_again' (84826164) panicked at crates/am-e2e/tests/trust/rule_11_free_use_above_cap.rs:672:9:
    assertion `left == right` failed: the person's run stopped: true
      left: "01a2d0a2-61e9-7356-849c-752aefc80245"
     right: "01a2d0a2-61be-773c-8087-69be15f9890f"
     Summary [   1.765s] 17 tests run: 16 passed, 1 failed, 0 skipped
        FAIL [   0.515s] ( 9/17) am-e2e::rule_11_free_use_above_cap a_persons_unanswered_ask_does_not_let_a_fire_ask_again
error: test run failed
```

### Earlier tests changed

- `connectors_caps_spend.rs`, `over_the_seats_cap`: the seat's model was a free one on this Mac, which now goes on above the cap. It is now a model that a local server forwards (`-cloud`), so the step is still refused and the same schedules are checked.
- `rule_11_budget_breach.rs`, `a_breach_within_the_cap_names_no_overshoot`: it looked for "over the cap", which the new sentence holds. It now looks for "Spend is already", the start of the overshoot sentence, and pins the new sentence.

## Review Triage Log

None yet: the ticket asks for a separate verify-only review pass before merge.

## Verification

**Commands** (each with its own `export CARGO_TARGET_DIR=~/cargo-target/s1238`):
- `cargo nextest run -p am-e2e --test rule_11_free_use_above_cap --test connectors_caps_spend --test trigger_chain_budget` -- expected: passes
- `just check`, by the commit -- expected: passes

## Finishes

- finished 2026-12-31T20:28:55Z, source e885b0d56c62
- finished 2027-01-01T09:44:54Z, source 14a943144e8b
