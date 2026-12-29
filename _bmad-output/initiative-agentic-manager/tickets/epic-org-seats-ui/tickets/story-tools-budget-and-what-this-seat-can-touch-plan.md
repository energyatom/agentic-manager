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
source_seal: 7bb89f0aa21beaaa0202ec6653e34c55fd1716ff77eb88216de27b547d275a4f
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

- Review: round 1 found 9 (1 high, 4 medium, 4 low), round 2 (verify only) found those fixed and 5 more (1 medium, 4 low) in the confirmation's words and the waiting list; all are fixed, each with a test, the ones of round 2 were read in round 3, an independent review, which found 1 medium (reference files missing under What leaves this Mac) and 1 low (a change that gives nothing more had no sentence), both fixed, and 1 low ("Never: email, posts" on a seat that can post), fixed on the owner's word.
- Owner, 2026-12-29: the seven decisions are answered (the PR lists them). The seat's search provider wins over the project's, and any change of it is confirmed: the classifier now also counts a seat's search moved from an Account back to the built-in provider.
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

Round 3 (the plan reopened for it), before its fixes: `cargo nextest run -p am-app -E 'binary(access_desk)'`

```
        FAIL [   2.307s] ( 2/19) am-app::access_desk a_change_that_gives_nothing_more_is_listed_and_marked
    thread 'a_change_that_gives_nothing_more_is_listed_and_marked' (53001159) panicked at crates/am-app/tests/access_desk.rs:739:5:
      left: 1
     right: 7
        FAIL [   2.753s] ( 7/19) am-app::access_desk folder_access_says_the_reference_files_leave_too
    thread 'folder_access_says_the_reference_files_leave_too' (53001145) panicked at crates/am-app/tests/access_desk.rs:718:9:
    []
     Summary [   5.240s] 19 tests run: 17 passed, 2 failed, 0 skipped
```

The owner's answers of 2026-12-29 ("Never" on a seat that can post; any change of a seat's search provider is confirmed), before their fixes: the same command, and `cargo nextest run -p am-config -E 'binary(widening_kinds)'`

```
        FAIL [   2.302s] ( 8/52) am-app::access_desk a_seat_that_can_post_is_not_said_never_to
    thread 'a_seat_that_can_post_is_not_said_never_to' (53058482) panicked at crates/am-app/tests/access_desk.rs:475:5:
    assertion `left == right` failed
      left: ["email", "posts", "files outside the project and its linked folders", "deleting or moving a file in a linked folder"]
     right: ["sending or posting before you approve the call", "files outside the project and its linked folders", "deleting or moving a file in a linked folder"]
        FAIL [   2.728s] (42/52) am-app::access_desk the_seats_search_provider_wins_and_a_change_of_it_is_confirmed
    thread 'the_seats_search_provider_wins_and_a_change_of_it_is_confirmed' (53058605) panicked at crates/am-app/tests/access_desk.rs:516:9:
    assertion `left == right` failed: None
      left: 0
     right: 1
        FAIL [   0.962s] (19/31) am-config::widening_kinds a_seats_search_moved_back_to_the_built_in_provider_is_widening
    thread 'a_seats_search_moved_back_to_the_built_in_provider_is_widening' (53061113) panicked at crates/am-config/tests/widening_kinds.rs:66:28:
    no capability_provider on alpha in []
```

CI on edebabf (run 52534277839), WebKit and Firefox: the drag test sent one `mousemove`, Playwright's default, which starts the drag there and brings no `dragover`; only their CI run shows it, since neither browser is on this Mac. Then the unit test of the drop target, `npm test -- src/sheet/AccessSection.test.tsx`:

```
  1) [webkit] › e2e/seat-access.spec.ts:236:1 › a tool is dragged from the library, and a host is removed at once
     Error: expect(locator).toBeVisible() failed
     Locator: getByRole('dialog', { name: 'Scout seat sheet' }).getByRole('button', { name: 'Review 1 change…' })
  2) [firefox] › e2e/seat-access.spec.ts:236:1 › a tool is dragged from the library, and a host is removed at once
     Error: expect(locator).toBeVisible() failed

 FAIL  src/sheet/AccessSection.test.tsx > the access sections > takes a row dragged from the library, and no other drag
AssertionError: the row enters: expected true to be false // Object.is equality
      Tests  1 failed | 15 passed (16)
```

CI on 5ff6bca (run 52544626043): with ten moves WebKit passes and Firefox still fails, so one move was not the whole cause. The row allows only a copy and the section never asked for one; a browser refuses a drop whose two sides disagree. With that, the review's note on the dialog's lead for a mixed list; `npm test -- src/sheet/AccessSection.test.tsx`:

```
  1) [firefox] › e2e/seat-access.spec.ts:239:1 › a tool is dragged from the library, and a host is removed at once
     Error: expect(locator).toBeVisible() failed

 FAIL  src/sheet/AccessSection.test.tsx > the access sections > keeps one choice of provider, and confirms everything by one token
TestingLibraryElementError: Unable to find an element with the text: Taken together, these changes widen what this seat can touch. They apply together, or not at all.
 FAIL  src/sheet/AccessSection.test.tsx > the access sections > takes a row dragged from the library, and no other drag
AssertionError: dragenter: expected 'move' to be 'copy' // Object.is equality
      Tests  2 failed | 14 passed (16)
```

CI on 9afe205 (run 52571564913), Firefox only: the list of drag events is empty, so no `dragstart` ever came and the `dropEffect` was not the cause. The same list is full in Chrome on this Mac, so the recorder works. The row is a plain `div`, not a button, and nothing in the app stops a press on it: no app fault was found. Playwright's mouse starts no native drag there, so in Firefox only, the browser test sends the drag's own events to the app as a substitute (ef79f04 did so in every browser; the real mouse drag is back for the others). That a hand's drag works in Firefox is not proven:

```
  1) [firefox] › e2e/seat-access.spec.ts:239:1 › a tool is dragged from the library, and a host is removed at once
     Error: the drag: 
     expect(locator).toBeVisible() failed
```

CI on 8f6f70d (run 52588201384): Firefox passes. WebKit drags and drops, but sends other events between the taken `dragover` and the `drop`, which the test's pattern did not allow; it now allows events between them:

```
    Expected pattern: /^dragstart .*dragover \S+ taken, drop \S+ taken/
    Received string:  "dragstart DIV, dragenter SPAN taken, dragover SPAN taken, dragenter SPAN taken, dragenter DIV taken, dragenter SPAN taken, dragenter INPUT taken, dragenter DIV taken, dragenter SPAN taken, dragenter SECTION taken, dragenter H3 taken, drop H3 taken"
```

`npm run build` in `web/` (the browser spec `e2e/seat-access.spec.ts`)

```
e2e/seat-access.spec.ts(18,36): error TS2307: Cannot find module '../src/api/generated/SeatAccessDto' or its corresponding type declarations.
```

## Finishes

- finished 2026-12-29T13:15:05Z, source 920e68d32945
- finished 2026-12-29T14:22:46Z, source 53b0fb031d9b
- finished 2026-12-29T14:27:22Z, source ceac85fd4878
- finished 2026-12-29T16:17:25Z, source 7bb89f0aa21b
- finished 2026-12-29T17:53:38Z, source 7bb89f0aa21b
- finished 2026-12-29T18:15:54Z, source 7bb89f0aa21b
- finished 2026-12-29T19:17:04Z, source 7bb89f0aa21b
