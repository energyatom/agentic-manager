---
title: 'Tools, budget and what this seat can touch'
type: feature
ticket: '9'
created: '2026-12-29'
status: built
baseline_revision: 'd419d6953c615f5867dd1ddeaa986567371ce18e'
route: full
route_source: auto
risk: high
review: quick
review_source: pinned
lenses_ran: []
review_loop_iteration: 2
followup_review_recommended: false
context: ['{project-root}/AGENTS.md', '{project-root}/docs/owner-standing-rules.md']
warnings: []
deferred: []
source_seal: 920e68d32945e24cf870fdf6e263cc120b6bd1c0616bdaee38111f6ccf776d4f
---

<intent-contract>

## Intent

**Problem:** The seat sheet shows words and a model, but not what the seat may do. A person cannot see or change its tools, hosts and caps there, and cannot see what leaves this Mac.

**Approach:** One read, `GET /api/v1/seats/{id}/access`, gives the sheet its tool chips, its library, its budget and the core's own computation of what the seat can touch. One write, `POST /api/v1/seats/{id}/access`, takes a list of changes as one config edit: written at once when nothing widens, else through the two-step confirmation with one single-use token for the whole list and one History entry.

## Boundaries & Constraints

**Always:**
- The config writer's classifier decides what widens; the route builds the consent only after its token is taken, and the token is bound to the seat, every change in order, the file's hash and the full widening list.
- Every change is a UI-class call by the person. Lowering a cap and removing a tool are plain edits with Undo.
- The panel is computed by the core from the seat's expanded grants, the tool manifests, the egress directory and the Accounts' endpoints, and never by the page.
- A dialog lists one effect sentence per change; a widening no change accounts for is listed in the classifier's own words, so nothing is confirmed unseen.
- A capability is the only way to a built-in tool (AD-46): picking Read website switches Browse on, and the row names every tool that comes with it.

**Never:**
- No new permission path, no auto-approval, no key read, no network call, no tool named in `tools:` that needs a capability that is off.
- No Sources group (epic 12 story 14), no Capabilities chip row or Folder access editor (story 17), no MCP server set-up (epic 9 story 5).

## I/O & Edge-Case Matrix

| Row | Given | Then |
|---|---|---|
| Chips | a seat with Browse on and two allowed hosts | Read website, Read URL and arXiv under Readers with both hosts; other tools under Built-in; `<server>/<tool>` under Connectors |
| Library | what the seat does not have | one row per capability, named tool and MCP tool, each with its class, effect sentence and, on a paid provider, its price |
| Price | a `services` price for the Account or its provider, unit `search` | "≈ <price> per search" in the company currency, in the row and in the effect sentence; none known is said in words |
| Batch | three capabilities on | one plan, three effect sentences, one token, one History entry |
| No token | a change that widens | 202, nothing written; a wrong or used token is 403 `confirm-token-invalid` |
| Narrowing | a lower cap, a removed tool, a removed host | written at once, one History entry, Undo |
| Undo that widens | Undo of a removed tool | refused in words that say to add it again |
| Touch | every Company A seat | equal to the ToolGate's grants, the directory's hosts and the Accounts' endpoints; D1-E1's folder leaves for api.anthropic.com, D1-E2's nowhere |
| Unknown Account | a cloud Account that is not on this Mac | its provider's compiled host when its id is a provider's, else the Account named; still "leaves this Mac" |
| Budget | `scheduled_per_run`, `on_breach` | both parse, are classified and reach the reservation and the breach |
| Source input | `limits.max_records` | a fresh attempt reads at most that many records; the cursor leaves the rest for the next run |

</intent-contract>

## Code Map

- `crates/am-config/src/{entities,kinds,widening}.rs`: `Budget.scheduled_per_run`, `Budget.on_breach`, `StepLimits.max_records`, each parsed and classified.
- `crates/am-store/src/{budget,lib}.rs`: the seat's scheduled cap; `StopAtBudget`, the stop with no Budget ask.
- `crates/am-engine/src/{run,source_inputs}.rs`: the stop on breach; the record limit.
- `crates/am-app/src/{touch,access_desk,config_edit,prices,serve}.rs`: the panel, the desk, the edit.
- `crates/am-server/src/{seat_access,routes,state,lib}.rs`: the two routes.
- `crates/am-api/src/lib.rs`: the DTOs; `web/src/api/generated/` from `cargo xtask gen-types`.
- `xtask/src/deps.rs`: the new route file is a consent site.
- `web/src/sheet/{AccessSection,access}.tsx?`, `access.css`: the sections.

## Tasks & Acceptance

- [x] Failing tests first, with their output below
- [x] Config fields, parsed and classified
- [x] The scheduled seat cap, On breach: Stop, and `max_records`
- [x] The touch computation, equal for every Company A seat
- [x] The desk, the routes and the consent site
- [x] Tools & connectors, the library, Budget and the panel in the sheet, keyboard first, axe clean in light and dark
- [x] `docs/config-schema.md`

## Design Notes

- Picks wait on the sheet as pending chips, drawn off with an amber dot, until "Review N changes…"; that is what makes the batch one confirmation.
- Money behaviour the ticket names but does not define (the owner decides, at the top of the PR): a seat's `scheduled_per_run` applies to every run a person did not start, as the lower of it and `per_run`, the workflow caps' rule; `on_breach: stop` covers the seat's own caps only and fails the step with a Failure item; `stop` to `ask` is classified as widening.

- Review: round 1 found 9 (1 high, 4 medium, 4 low), round 2 (verify only) found those fixed and 5 more (1 medium, 4 low) in the confirmation's words and the waiting list; all are fixed, each with a test, the ones of round 2 not reviewed again.
- What the panel cannot know it says: a model server on this Mac, and a connector program, may pass calls on.

### Red run

2026-12-29, before any source change (compiler notes cut, nothing else).

`cargo nextest run -p am-config --test seat_budget_keys`

```
error[E0432]: unresolved import `am_config::OnBreach`
  --> crates/am-config/tests/seat_budget_keys.rs:14:51
error[E0609]: no field `scheduled_per_run` on type `Budget`
  --> crates/am-config/tests/seat_budget_keys.rs:77:23
error[E0609]: no field `on_breach` on type `Budget`
  --> crates/am-config/tests/seat_budget_keys.rs:78:23
error[E0609]: no field `max_records` on type `StepLimits`
   --> crates/am-config/tests/seat_budget_keys.rs:132:50
error: could not compile `am-config` (test "seat_budget_keys") due to 7 previous errors
```

`cargo nextest run -p am-server --test model_routes`

```
error[E0432]: unresolved imports `am_api::SeatAccessDto`, `am_api::SeatBudgetDto`, `am_api::SeatTouchDto`, `am_api::SendDto`
  --> crates/am-server/tests/model_routes.rs:30:60
error[E0432]: unresolved imports `am_server::AccessDesk`, `am_server::SetAccessAsk`, `am_server::SetAccessPlan`
  --> crates/am-server/tests/model_routes.rs:36:5
error: could not compile `am-server` (test "model_routes") due to 2 previous errors
```

`cargo nextest run -p am-app --test access_desk`

```
error[E0432]: unresolved imports `am_api::LibraryRowDto`, `am_api::SeatAccessDto`, `am_api::SeatChangeDto`, `am_api::ToolChipDto`
  --> crates/am-app/tests/access_desk.rs:16:14
error[E0432]: unresolved import `am_app::access_desk`
  --> crates/am-app/tests/access_desk.rs:17:13
error[E0432]: unresolved imports `am_server::AccessDesk`, `am_server::SetAccessAsk`
  --> crates/am-app/tests/access_desk.rs:25:17
error: could not compile `am-app` (test "access_desk") due to 3 previous errors
```

`cargo nextest run -p am-e2e --test rule_11_seat_breach_stops --test rule_08_drop_folder`

```
error[E0560]: struct `SeatCaps` has no field named `scheduled_per_run`
  --> crates/am-e2e/tests/trust/rule_11_seat_breach_stops.rs:51:9
error[E0560]: struct `SeatCaps` has no field named `stop_on_breach`
  --> crates/am-e2e/tests/trust/rule_11_seat_breach_stops.rs:84:9
error[E0599]: no variant named `StopAtBudget` found for enum `WriteCommand`
   --> crates/am-e2e/tests/trust/rule_11_seat_breach_stops.rs:177:67
error: could not compile `am-e2e` (test "rule_11_seat_breach_stops") due to 5 previous errors
error[E0560]: struct `SourceInputs` has no field named `max_records`
  --> crates/am-e2e/tests/trust/rule_08_drop_folder.rs:69:13
error: could not compile `am-e2e` (test "rule_08_drop_folder") due to 2 previous errors
```

`cargo nextest run -p xtask --test check_deps_widening`

```
        FAIL [   0.350s] (1/2) xtask::check_deps_widening the_allowed_sites_pass
    thread 'the_allowed_sites_pass' (51333131) panicked at xtask/tests/check_deps_widening.rs:86:5:
    crates/am-server/src/seat_access.rs:2: builds a WideningConsent with listed; [...]
     Summary [   0.501s] 2 tests run: 1 passed, 1 failed, 0 skipped
error: test run failed
```

`npm run build` in `web/` (the browser spec `e2e/seat-access.spec.ts`)

```
e2e/seat-access.spec.ts(18,36): error TS2307: Cannot find module '../src/api/generated/SeatAccessDto' or its corresponding type declarations.
```

## Finishes

- finished 2026-12-29T13:15:05Z, source 920e68d32945
