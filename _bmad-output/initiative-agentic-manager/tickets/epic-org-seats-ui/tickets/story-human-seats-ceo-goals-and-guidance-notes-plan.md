---
title: 'Human seats, CEO goals and guidance notes'
type: feature
ticket: 8
created: '2026-12-28'
status: built
baseline_revision: '287bbf1f4dec8f170650298f00c0df3597e9bf44'
route: full
route_source: auto
risk: medium
review: quick
review_source: pinned
lenses_ran: [quick]
review_loop_iteration: 0
followup_review_recommended: false
context: ['{project-root}/AGENTS.md']
warnings: ['oversized']
deferred: []
source_seal: b7e92a935cad332941039370d90a144d1dd98cdecc923c4bf5de19a591272ef8
---

<intent-contract>

## Intent

**Problem:** The owner is drawn as one card that does nothing, and has no way to give the seats a CEO goal or a guidance note. The engine already has both prompt slots (AD-27), but no config fills them.

**Approach:** `company.yaml` holds `goals:` and `guidance:` (AD-35). One shared function decides which of them reach a seat, and both the run's prompt and the seat sheet's "Also receives" use it. The chart draws one card per hat, with a live fact that opens its editor. Edits go through the existing config editor, so Undo and History come with them.

## Boundaries & Constraints

**Always:**
- Every write is `ConfigWriter`'s, by `Actor::Human`, through a UI-class route. It carries `beforeSha256` of `company.yaml` and is refused when that file changed outside the app, exactly as a seat edit is.
- New config fields are destructured in `widening.rs` and are not widening: they are words that grant nothing, as a seat's own goal is.
- Expiry reads an injected clock and the company time zone. Tests use FakeClock.
- Goal and note text is drawn as plain text. CSS uses DESIGN.md tokens only. No department vocabulary in `crates/` or `web/src`.
- `web/src/api/generated` changes only through `cargo xtask gen-types`.
- Shared files that PR #322 also edits (`App.tsx`, `routes.tsx`, `config_edit.rs`, `edits.ts`) get the smallest edit that works.

**Never:** no engine change, no new crate or npm package, no Inbox or Proposals page, no team sheet, no hat editing, no schema_version bump, no edit to tickets, UX or architecture.

## I/O & Edge-Case Matrix

| Scenario | Input / State | Expected Output / Behavior | Error Handling |
|----------|--------------|---------------------------|----------------|
| Company goal | goal with no team | Reaches every AI seat, never a human seat | |
| Team goal or note | `team: T` | Reaches AI seats of T, of teams under T by `parent`, and seats whose reporting chain passes through T; no others | Unknown team: load error at its line |
| Seat note | `seat: S` | Reaches S and the seats that report up to S | Unknown seat: load error |
| Note scope | both or neither of `team`, `seat` | Not loaded | Load error at its line, with a fix |
| 30-day note | saved with `expiresInDays: 30` | `expires` is the company's today + 30; shows "30 days left" | Days outside 1..=3650: `config-invalid`, nothing written |
| Expiry | clock at the start of the `expires` day, company zone | Gone from the org read, Also receives and the prompt; the file and History still hold it | |
| Goal end | clock after the last moment of the `ends` day | Gone from the org read, Also receives and the prompts of runs planned later | A date that is not a real YYYY-MM-DD: load error |
| Edit, remove | known id | One History entry "You"; Undo gives the old bytes back | Unknown id: not found, nothing written |
| Changed outside | `company.yaml` edited by hand, or an old hash | | `config-changed`; typed text stays in the sheet |
| Empty text | "" or blank | | `config-invalid`, nothing written |
| No hats declared | `hats:` absent | One human card as today, no chip; Return opens the seat sheet | |
| Hats declared | n hats | n cards side by side, all shown while teams are collapsed | |

</intent-contract>

## Code Map

- `crates/am-config/src/{kinds,entities,refs,snapshot,widening}.rs` -- loader and allow-list (`COMPANY_KEYS`), types, references, `empty_grants`, classifier.
- `crates/am-app/src/run.rs` `prompt_of` -- slots; `StepPrompt::with_ceo_goal(id, Instruction)`, `with_guidance(id, Instruction, Option<Timestamp>)`; `plan_of` has the run's clock.
- `crates/am-app/src/{org,config_edit}.rs` -- org read; `Editor` (`editable`, `edited`, `seat`).
- `crates/am-server/src/{config_edit,routes}.rs`, `crates/am-api/src/lib.rs` -- `ConfigEditor` trait, handlers, route table, DTOs.
- `web/src/org/{chart,geometry}.ts`, `web/src/pages/{OrgPage,OrgRoute}.tsx`, `web/src/sheet/SeatSheet.tsx`, `web/src/org/testOrg.ts`.
- `crates/am-app/tests/{run_prompt,org_source,config_edit}.rs`, `crates/am-server/tests/{config_edit_routes,app_shell,pre_open,route_table}.rs`, `web/e2e/org.spec.ts` -- patterns to follow and literals to update.

## Tasks & Acceptance

**Execution:**
- [x] `crates/am-config/src/direction.rs` (new) + loader, types, refs, widening -- the two lists and who they reach.
- [x] `crates/am-api`, `crates/am-server` -- DTOs, two routes, trait methods, generated types.
- [x] `crates/am-app` `org.rs`, `config_edit.rs`, `run.rs` -- clocked org read, two edits, Also receives, prompt slots.
- [x] `web/src/org`, `web/src/pages`, `web/src/sheet/SeatSheet.tsx` -- hat cards, note strip and pill, two sheets.
- [x] Tests: `crates/am-config/tests/direction.rs`, `crates/am-app/tests/direction.rs`, additions in `crates/am-server/tests/config_edit_routes.rs`, `web/e2e/human-seats.spec.ts`; vitest files under `web/src` come after the red run.

**Acceptance Criteria:**
- Given Company A, when a CEO goal and a 30-day note on a team are set in the page, then the CEO card and the team's box show them, each seat of that team lists both under Also receives, and a seat of the other team lists the goal only.
- Given that project and FakeClock, when a run is made with FakeLlm, then the step's journal holds `CEO goal:<id>` and `Guidance:<id>` parts with their texts; when the clock passes the expiry, then the org read and the next run's prompt hold no note and History still shows it.
- Given Company A collapsed, then CEO, Vision Creator and Reviewer each show one card with You, a hat chip and a live fact, and a card's accessible name holds "you, Reviewer".
- Given only a keyboard, when the owner opens a hat card with Return, fills the sheet, saves, and presses Esc, then focus is back on that card.
- Given light and dark, then the chart with a goal and note and both open sheets are axe clean; under reduced motion nothing new animates.

## Implementation Notes

### Red run

2026-12-28, tests only, nothing under any `src/` changed. Rust commands ran from the worktree and Playwright from `web/`, each with `export CARGO_TARGET_DIR=~/cargo-target/s58`. The blocks are excerpts: "Compiling" lines, repeats of the same error and Playwright's code frames are left out.

`cargo nextest run --no-fail-fast -p am-config --test direction --test widening_exhaustive`

```
error[E0599]: no method named `goals_for` found for reference `&ConfigSnapshot` in the current scope
  --> crates/am-config/tests/direction.rs:78:26
error[E0599]: no method named `guidance_for` found for reference `&ConfigSnapshot` in the current scope
  --> crates/am-config/tests/direction.rs:87:26
error[E0609]: no field `goals` on type `&Company`
   --> crates/am-config/tests/direction.rs:106:28
error[E0609]: no field `guidance` on type `&Company`
   --> crates/am-config/tests/direction.rs:120:16
error[E0599]: no method named `expires_at` found for struct `ConfigSnapshot` in the current scope
   --> crates/am-config/tests/direction.rs:315:18
error[E0599]: no method named `active_guidance` found for struct `ConfigSnapshot` in the current scope
   --> crates/am-config/tests/direction.rs:318:11
error[E0599]: no method named `days_left` found for struct `ConfigSnapshot` in the current scope
   --> crates/am-config/tests/direction.rs:341:18
error[E0599]: no method named `active_goals` found for struct `ConfigSnapshot` in the current scope
   --> crates/am-config/tests/direction.rs:359:11
error: could not compile `am-config` (test "direction") due to 28 previous errors
```

`cargo nextest run --no-fail-fast -p am-config --test widening_exhaustive`

```
        FAIL [   0.009s] (4/4) am-config::widening_exhaustive the_classifier_destructures_goals_and_guidance
    thread 'the_classifier_destructures_goals_and_guidance' (38073820) panicked at crates/am-config/tests/widening_exhaustive.rs:86:9:
    widening.rs does not destructure `Goal {`
     Summary [   0.012s] 4 tests run: 3 passed, 1 failed, 0 skipped
error: test run failed
```

`cargo nextest run --no-fail-fast -p am-server --test route_table` (left lacks, and right holds, `POST /api/v1/config/goal` and `POST /api/v1/config/guidance`)

```
        FAIL [   0.010s] (1/4) am-server::route_table the_table_holds_exactly_the_shipped_routes
    thread 'the_table_holds_exactly_the_shipped_routes' (38078449) panicked at crates/am-server/tests/route_table.rs:350:5:
    assertion `left == right` failed
     Summary [   0.096s] 4 tests run: 3 passed, 1 failed, 0 skipped
error: test run failed
```

`cargo nextest run --no-fail-fast -p am-server --test config_edit_routes --test app_shell --test pre_open`

```
error[E0432]: unresolved imports `am_api::GoalEditBody`, `am_api::GuidanceEditBody`
  --> crates/am-server/tests/config_edit_routes.rs:13:16
error[E0432]: unresolved imports `am_api::GoalDto`, `am_api::GuidanceDto`, `am_api::HatDto`
 --> crates/am-server/tests/app_shell.rs:9:14
error[E0407]: method `set_goal` is not a member of trait `ConfigEditor`
   --> crates/am-server/tests/config_edit_routes.rs:109:5
error[E0407]: method `set_guidance` is not a member of trait `ConfigEditor`
   --> crates/am-server/tests/config_edit_routes.rs:127:5
error[E0560]: struct `OrgDto` has no field named `hats`
  --> crates/am-server/tests/pre_open.rs:89:13
error[E0560]: struct `OrgDto` has no field named `company_sha256`
  --> crates/am-server/tests/pre_open.rs:92:13
error: could not compile `am-server` (test "app_shell") due to 5 previous errors
error: could not compile `am-server` (test "config_edit_routes") due to 3 previous errors
error: could not compile `am-server` (test "pre_open") due to 4 previous errors
```

`cargo nextest run --no-fail-fast -p am-app --test direction`

```
error[E0432]: unresolved imports `am_api::GoalEditBody`, `am_api::GoalValueDto`, `am_api::GuidanceEditBody`, `am_api::GuidanceValueDto`
  --> crates/am-app/tests/direction.rs:16:16
error[E0432]: unresolved import `am_app::config_edit::editor_at`
  --> crates/am-app/tests/direction.rs:19:5
error[E0599]: no associated function or constant named `with_clock` found for struct `ProjectOrg` in the current scope
   --> crates/am-app/tests/direction.rs:100:30
error[E0609]: no field `company_sha256` on type `OrgDto`
   --> crates/am-app/tests/direction.rs:168:44
error[E0599]: no method named `set_goal` found for struct `Arc<(dyn ConfigEditor + 'static)>` in the current scope
   --> crates/am-app/tests/direction.rs:176:17
error[E0599]: no method named `set_guidance` found for struct `Arc<(dyn ConfigEditor + 'static)>` in the current scope
   --> crates/am-app/tests/direction.rs:198:17
error[E0609]: no field `hats` on type `OrgDto`
   --> crates/am-app/tests/direction.rs:242:10
error: could not compile `am-app` (test "direction") due to 45 previous errors
```

`AM_E2E_CHANNEL=chrome npx playwright test human-seats org` (against the app as it is today; the passing no-hats test and three older org tests describe what must stay)

```
  1) [local-chrome] › e2e/human-seats.spec.ts:88:3 › Company A › collapsed, each hat is one card side by side with You, its chip and a live fact 
    Error: expect(locator).toBeVisible() failed
    Locator: locator('[data-card-id="seat:owner"]').getByText('CEO', { exact: true })
    Error: element(s) not found
  2) [local-chrome] › e2e/human-seats.spec.ts:115:3 › Company A › the arrows walk the hats as siblings, and Down from any of them goes to the first one's teams 
    Error: locator.focus: Test timeout of 60000ms exceeded.
      - waiting for getByRole('tree', { name: 'Org chart' }).getByRole('treeitem', { name: /^\w+, Human seat, you, CEO(,|$)/ })
  6) [local-chrome] › e2e/human-seats.spec.ts:208:3 › Company A › the Reviewer and Developer cards count the open Inbox items, and say their page is not built yet 
    Error: expect(locator).toContainText(expected) failed
    Locator: locator('[data-card-id="seat:owner/hat:reviewer"]')
    Expected substring: "2 to review"
    Error: element(s) not found
  14) [local-chrome] › e2e/human-seats.spec.ts:388:3 › a hat of the project's own › has a chip and no fact, and Return opens the seat sheet 
    Error: expect(locator).toHaveCount(expected) failed
    Expected: 2
    Received: 1
  15) [local-chrome] › e2e/org.spec.ts:33:3 › Company A › toggles one team and all teams by mouse, and says each seat in words 
    Error: expect(locator).toHaveCount(expected) failed
    Expected: 4
    Received: 1
  17 failed
    [local-chrome] › e2e/human-seats.spec.ts:88:3 › Company A › collapsed, each hat is one card side by side with You, its chip and a live fact 
    [local-chrome] › e2e/human-seats.spec.ts:115:3 › Company A › the arrows walk the hats as siblings, and Down from any of them goes to the first one's teams 
    [local-chrome] › e2e/human-seats.spec.ts:129:3 › Company A › a goal and a 30-day note on a team show on the CEO card, the team and each seat below 
    [local-chrome] › e2e/human-seats.spec.ts:171:3 › Company A › the toast's Undo and ⌘Z give company.yaml its old bytes back and the card its old fact 
    [local-chrome] › e2e/human-seats.spec.ts:188:3 › Company A › two goals are counted, and one is changed and removed from the sheet 
    [local-chrome] › e2e/human-seats.spec.ts:208:3 › Company A › the Reviewer and Developer cards count the open Inbox items, and say their page is not built yet 
    [local-chrome] › e2e/human-seats.spec.ts:244:3 › Company A › with the keyboard alone: Return opens the sheet, Save saves, and Esc goes back to the card 
    [local-chrome] › e2e/human-seats.spec.ts:277:3 › Company A › Esc saves a complete entry and closes, and an untouched sheet writes nothing 
    [local-chrome] › e2e/human-seats.spec.ts:290:3 › Company A › a company.yaml changed outside the app refuses the save and keeps the typed text in the sheet 
    [local-chrome] › e2e/human-seats.spec.ts:319:3 › Company A › both sheets lead to the owner's own seat sheet 
    [local-chrome] › e2e/human-seats.spec.ts:335:3 › Company A › goal and note text is drawn as the plain text it is 
    [local-chrome] › e2e/human-seats.spec.ts:345:3 › Company A › the chart with a goal and a note and both sheets are axe clean in light and dark 
    [local-chrome] › e2e/human-seats.spec.ts:366:3 › Company A › under reduced motion nothing new moves 
    [local-chrome] › e2e/human-seats.spec.ts:388:3 › a hat of the project's own › has a chip and no fact, and Return opens the seat sheet 
    [local-chrome] › e2e/org.spec.ts:33:3 › Company A › toggles one team and all teams by mouse, and says each seat in words 
    [local-chrome] › e2e/org.spec.ts:60:3 › Company A › the team toggle is a target of at least 24x24, the model gives way to an ellipsis before the account, and the Owner card fits its content 
    [local-chrome] › e2e/org.spec.ts:122:3 › Company A › toggles with Space and Shift+Mod+E and is walked with the arrows 
  4 passed (13.0m)
```

### Red run: a hat names its seat

2026-12-28, after the owner's answer (Design Notes, decision 11). Tests only, nothing under any `src/` changed since commit 47e3433. Excerpts, as above.

`cargo nextest run --no-fail-fast -p am-config --test direction`

```
error[E0599]: no method named `hat_seat` found for reference `&ConfigSnapshot` in the current scope
   --> crates/am-config/tests/direction.rs:470:35
error[E0609]: no field `seat` on type `Hat`
   --> crates/am-config/tests/direction.rs:483:36
error: could not compile `am-config` (test "direction") due to 3 previous errors
```

`cargo nextest run --no-fail-fast -p am-app --test direction`

```
error[E0609]: no field `seat` on type `&HatDto`
   --> crates/am-app/tests/direction.rs:244:53
error: could not compile `am-app` (test "direction") due to 1 previous error
```

`npx playwright test human-seats -g "two people"`: the project is refused, because `seat` is not a key a hat may have; the page says "The teams cannot be shown".

```
  ✘  1 [local-chrome] › e2e/human-seats.spec.ts:406:3 › two people › each hat shows on the seat that wears it, and on no other (7.6s)
    Error: expect(locator).toBeVisible() failed
    Locator: locator('[data-slot=\'company-name\']')
  1 failed
```

Later the same day the ticket text for this change (PR #324) arrived. It differs from what was then built in one case: with several Human seats, a hat that names no seat is on no card. The sample and the `valid` fixture also name the seat. The tests were changed first and run against that first version:

`cargo nextest run --no-fail-fast --status-level fail -p am-config -p am-app --test direction`

```
        FAIL [   0.102s] (14/45) am-config::direction a_hat_is_worn_by_the_seat_it_names_and_with_several_people_else_by_nobody
      left: [("ceo", Some("boss")), ("chair", Some("deputy")), ("scribe", Some("boss"))]
     right: [("ceo", Some("boss")), ("chair", Some("deputy")), ("scribe", None)]
        FAIL [   0.027s] (31/45) am-config::direction every_hat_of_the_sample_and_of_the_valid_fixture_names_its_seat
      left: None
     right: Some("owner")
        FAIL [   0.022s] (35/45) am-config::direction with_several_people_a_hat_that_names_no_seat_is_a_warning_at_its_line
    nobody: hat 'scribe' does not say which Human seat wears it; it shows on 'boss'
        FAIL [   0.847s] (38/45) am-app::direction the_org_names_the_hats_and_the_hash_of_the_company_file
     Summary [   3.691s] 45 tests run: 41 passed, 4 failed, 0 skipped
```

### Red run: the merge of main

2026-12-28, with both sides of `App.tsx` kept as they were. The shell read the org again after the last old file was put right (story 5.33), but the page went on showing the first one, because this story kept its own copy. The case was added to story 5.33's test first.

`npx vitest run src/app`

```
Expected: "Example Co 2"
Received: "Example Co"
 ❯ src/app/AppUpdate.test.tsx:113:99
 Test Files  1 failed | 3 passed (4)
      Tests  1 failed | 39 passed (40)
```

### How to work in this worktree

- Work only in this worktree. One plain Bash command at a time: `cd <abs worktree> && export CARGO_TARGET_DIR=~/cargo-target/s58 && cargo …`, with that export on every cargo command, `cargo fmt` included. Never `cargo clean`, `just check`, `git commit`, `git push`, `git stash` or `git checkout`.
- Change files only with the Edit and Write tools; `cargo fmt` and `cargo xtask gen-types` are the exceptions. No `sed`, Python or shell to write files.
- When a hook refuses a command, do not find another route: record its exact text and report it. Reading the same thing with the Read tool, or splitting one command into plain steps, is allowed. Git arguments that contain `::` are refused.
- Browser tests need `npm run build` in `web/`, then `cargo build -p am-app`, then `AM_E2E_CHANNEL=chrome npx playwright test …`. Never download a browser; install nothing.
- No subagents. If the production code nears 4,000 lines, stop and report.

## Plan Change Log

- 2026-12-28, after the red run and before any source change: added design decisions 7 to 10 for points the test writer found unsettled, and the working rules above. The intent contract is unchanged.
- 2026-12-28, after the PR was opened: the owner answered its open question, "yes, a hat names its seat". The plan was reopened, decision 11 and its red run were added, and pass 1's rejected low on this point is now done. The matrix row "Hats declared" now reads: each Human seat has one card for each hat it wears.
- 2026-12-28, merge of `origin/main` (45d239d, with stories 5.33 and 5.34 and the ticket text of decision 11): reopened to resolve conflicts in `crates/am-app/src/org.rs`, `web/e2e/server.ts` and `web/src/app/App.tsx`. Both sides read the org again, in two places: the page has one org, held by `App`, and one counter that keeps an older answer from replacing a newer one.

## Review Triage Log

### 2026-12-28 — Review pass 1
- verdicts: 5 findings — high 0, medium 2, low 3, false 0, maybe-false 0 (four from the quick lens; the fifth is the builder's own, from reading the diff)
- findings:
  - `[medium]` `[patch]` After a hash refusal caused by the app's own change (a second window) the goal or note sheet keeps the old hash, so Save, Esc and Close stay refused — true: the hash moved only on open, on an edits revision or on the sheet's own save. Fix: the org is read again after a `config-changed` refusal.
  - `[low]` `[patch]` A draft that differs only by outer spaces or a number's form is sent, answered `no-change`, and holds the sheet open — true: `same()` compared the raw strings while `send()` trims them. Fix: drafts are compared as they would be sent.
  - `[low]` `[reject]` Editing a note's text sends its days again, so one opened before the company's midnight and saved after ends a day later, and a hand-written expiry over 3650 days away must be shortened first — true but rare, and a full fix adds a "keep the expiry" field to the API. Named in the PR.
  - `[low]` `[reject]` Every Human seat shows all the hats — true and on purpose: `company.yaml` does not say who wears a hat, and the app calls every Human seat "You". Company A has one. Whether a hat should name its seat is a config question for the owner; named in the PR.
  - `[medium]` `[patch]` A goal or note that ends while the page is open stays on the chart until the next config change — true: the org was read again only then. Fix: it is also read when the window is looked at again.

### 2026-12-28 — Review pass 2
- verdicts: 4 findings — high 0, medium 3, low 1, false 0, maybe-false 0
- findings:
  - `[medium]` `[patch]` After pass 1's hash fix, an entry edited here and changed in another window is written back whole, old untouched fields included — true: `read()` kept the whole draft on the new hash. Fix: only the fields changed here are carried over.
  - `[medium]` `[patch]` Leaving while a save is out sends a refused save again unasked — true: `settle()` ignored the awaited result. Fix: it stops when that save was refused and nothing was typed since.
  - `[medium]` `[patch]` Leaving by Back with a half-typed number or date saves it as empty, dropping an expiry or end day — true: only `save()` checked for an unreadable field. Fix: the state is kept while typing, and the notice line says it was not saved.
  - `[low]` `[patch]` A `config-changed` refusal advises a Reload that is not offered when another window made the change — true. Fix: these two routes give advice that is right in both cases.

## Design Notes

**Config** (`company.yaml`, after `hats`; ids are `g1`, `n1`, … and shown in capitals):

```yaml
goals:
  - {id: g1, text: "…", team: x, target: 40, period: quarter, ends: 2027-03-31}   # only id and text required
guidance:
  - {id: n1, text: "…", team: x, expires: 2027-01-27}   # team or seat, exactly one
```

`target` is a plain decimal (up to 12 digits and 6 decimals, not negative), kept as its text in the snapshot (`Option<String>`), never a float. `period` is week, month, quarter or year. List order is age: the last one is the newest. New ids are one past the highest number in use, expired ones included.

**am-config API** (methods on `ConfigSnapshot`, owned results): `Company.goals: Vec<Goal>`, `Company.guidance: Vec<Guidance>`; `Goal {id, text, team, target, period, ends}`, `Guidance {id, text, team, seat, expires}`, dates as `Option<jiff::civil::Date>`; `goals_for(&self, seat: &str, now: Timestamp) -> Vec<Goal>`, `guidance_for(&self, seat: &str) -> Vec<Guidance>` (expired ones included: the engine drops them by its own clock), `active_goals(now)`, `active_guidance(now)`, `expires_at(&Guidance) -> Option<Timestamp>`, `days_left(&Guidance, now) -> Option<i64>`.

**API DTOs** (camelCase): `OrgDto` gains `hats: [HatDto{id,name}]`, `goals: [GoalDto{id,label,text,team,target,period,ends}]`, `guidance: [GuidanceDto{id,label,text,team,seat,daysLeft}]`, `companySha256`; labels are "Goal G1" and "Note N1"; active ones only. `POST /api/v1/config/goal` takes `GoalEditBody{id: string|null, goal: {text,team,target,period,ends}|null, beforeSha256}`, `POST /api/v1/config/guidance` takes `GuidanceEditBody{id, note: {text,team,seat,expiresInDays}|null, beforeSha256}`: no id adds, an id replaces, a null value removes. Both answer `EditedDto` with that label. Rust: `GoalValueDto`, `GuidanceValueDto`; trait methods `set_goal(&self, by: Actor, body: GoalEditBody)` and `set_guidance(&self, by: Actor, body: GuidanceEditBody)`, both `-> Result<EditedDto, EditRefusal>`.

**am-app API:** `config_edit::editor_at(root, store, clock: Arc<dyn Clock>)` beside `editor`; `ProjectOrg::with_clock(root, clock)` beside `new`. Also-receives kinds are `ceo-goal` ("CEO goal G1") and `guidance` ("Guidance N1 (20 days left)"), after goal and backstory. The goal's prompt body is its text, then "Target: 40 this quarter." and "Ends: 2027-03-31." when set.

**Chart:** the first hat's node keeps the id `seat:<id>` and its children; the others are `seat:<id>/hat:<hat id>`, drawn beside it and siblings to the arrow keys; Down from any of them goes to the first one's children. Name: "Owner, Human seat, you, CEO, Goal G1 · this quarter: <text>". Facts: CEO as above, "2 goals", or "No goal yet"; Vision Creator "1 guidance note" or "No guidance notes"; Reviewer counts open `review` Inbox items ("2 to review", "Nothing to review yet"); Developer counts open `proposal` items ("1 proposal waiting", "No proposals waiting"); any other hat has none and opens the seat sheet. A team box shows the newest active note on that team as "◇ text · 30 days left"; an expanded team shows the pill "◇ Note N1 · 30 days left"; the team's accessible name ends with the note.

**Decisions:** (1) The mockup shows one "CEO · 4 hats" card; the ticket and spine say one card per hat, so they win. (2) The Inbox and Proposals pages do not exist, so Reviewer and Developer say in the hint line that the page opens here once it is built. (3) `expires` is the first day without the note; `ends` is the goal's last day. A run already going keeps the goals it was planned with. (4) Both sheets have a Save button, because a new entry has no field to blur; Esc saves a complete entry and closes, and a refusal keeps the sheet open with the text. Each sheet also links to the owner's seat sheet, which Return on those cards no longer opens. (5) `org.spec.ts` asserted one Owner card; those lines change to the hat cards on purpose. (6) A browser test cannot move the server's clock, so expiry is proved in Rust with FakeClock. (7) A seat with no `reports_to` reports to its team's Head, if the team has one and it is another seat; the walk up the chain stops at a seat already visited. Add a test for both. (8) A note on a human seat reaches the seats that report up to it, never that seat. (9) Two goals, or two notes, with one id are a load error, as two hats are; add a test. (10) A target with no period reads "Target: 40."; add a test. (11) Owner, 2026-12-28: a hat names its seat. An item of `hats:` takes an optional `seat: <seat id>`. An unknown seat, or one that is not a Human seat, is a load error at its line. A hat with no `seat:` (an assumption of the ticket, not yet confirmed by the owner) is worn by the project's only Human seat; where there are several it is on no card, with a warning that asks for `seat:`, so existing projects still load. With no Human seat nobody wears it. Every hat of Company A and of the `valid` fixture names its seat; `valid` had no Human seat, so it gains one, `owner`. `ConfigSnapshot::hat_seat` decides this once; `HatDto.seat` carries the wearer (or null) and the chart draws a hat only on that seat. A Human seat that wears none keeps its one plain card. The key grants nothing: not widening.

**Sheets:** each lists the active entries with "Edit" and "Remove" buttons that name the entry ("Edit Goal G2"), above one form. Accessible names the browser tests use: dialog names holding "goal" or "guidance"; fields "Goal", "Note", "Period", "For", "Days …"; a "Save" button; refusals in a `role="alert"`. Editing a note keeps its expiry: the days field starts at the days left, and an untouched save writes nothing. A failed Remove or a lost connection also says so in the alert.

## Verification

**Commands** (each with `export CARGO_TARGET_DIR=~/cargo-target/s58`, from the worktree):
- `cargo nextest run -p am-config -p am-api -p am-server -p am-app` -- expected: all pass
- `cargo clippy --workspace --all-targets -- -D warnings`, `cargo xtask denylist`, `cargo xtask check-deps`, `cargo nextest run -p xtask` -- expected: clean
- in `web/`: `npx tsc --noEmit`, `npx vitest run` -- expected: clean
- in `web/`, with `AM_E2E_CHANNEL=chrome`: `npx playwright test human-seats org seat-sheet` -- expected: all pass
- `just check` runs once, in the commit.

## Auto Run Result

**Summary:** `company.yaml` takes `goals:` and `guidance:`. One rule in `am-config` decides who each one reaches; the run's prompt, the seat sheet and the chart use it. The chart shows one card per hat with a live fact, a note strip on a team's box and a pill on an expanded team. Two sheets add, change and remove goals and notes as config edits with Undo and History.

**Files:**
- `crates/am-config/src`: `direction.rs` (reach, expiry, days), `kinds.rs`, `entities.rs`, `snapshot.rs`, `lib.rs` (loader and types), `widening.rs` (classified as not widening), `node.rs` (a number such as `.inf` is refused with its key named).
- `crates/am-api/src/lib.rs`, `crates/am-server/src/{config_edit,routes}.rs`: DTOs and the two UI-class routes.
- `crates/am-app/src`: `org.rs` (clocked read), `config_edit.rs` (the edits, Also receives), `run.rs` (prompt slots), `gate.rs` (a run going on again keeps its goals, decision 3; not in the task list).
- `web/src`: `org/{hats,chart,geometry}.ts`, `org/org.css`, `pages/{OrgPage,OrgRoute}.tsx`, `sheet/{DirectionSheet,SeatSheet}.tsx`, `sheet/sheet.css`, `app/App.tsx`, and the generated types.
- Tests: `direction.rs` in `am-config` and `am-app`, `human-seats.spec.ts`, `hats.test.ts`, `DirectionSheet.test.tsx`, and cases in existing files.

**Review:** pass 1 had 5 findings: 3 patched (2 medium, 1 low), 2 low rejected with their reasons in the log. Pass 2 had 4 findings, all patched (3 medium, 1 low). The four were then checked against the code and hold. Nothing deferred. Follow-up review: not recommended; the last pass patched nothing high.

**Verification** (2026-12-28): nextest on `am-config`, `am-api`, `am-server`, `am-app` and `xtask` 2305 passed before the review 2 fixes, and `am-server`, the only crate they changed, 101 passed after them. After all fixes: clippy, `cargo fmt --check` and the denylist clean; `tsc` clean and vitest 518 passed; the full Playwright suite in Chrome 148 passed.

**A hat names its seat** (2026-12-28, after the owner's answer; decision 11): `crates/am-config/src/{hats,kinds,entities,refs,lib,widening}.rs`, `HatDto.seat` in `am-api` and `am-app/src/org.rs`, `web/src/org/chart.ts`, the generated types, Company A's `company.yaml`, and the `valid` fixture, which gains the seat `owner`. The whole workspace ran: 5236 of 5242 passed. The six failures were assertions on the fixture's seats and the org route's JSON, and a sample name in a test that the denylist refuses; after the fix the 134 tests of those files passed. `tsc` clean, vitest 519 passed, and the three browser tests on hats passed in Chrome.

**Merge of main** (45d239d): three files conflicted, `crates/am-app/src/org.rs`, `web/e2e/server.ts` and `web/src/app/App.tsx`. `org_at` keeps story 5.33's reading of older files and passes this story's clock and hash through it. `App` holds the one org and `readOrgOf` is the one way to read it again. After it: clippy and `tsc` clean, vitest 542 passed, and 134 Rust tests of the files both stories touch passed. The full Playwright suite in Chrome passed, 156 of 156, once the test server `agentic-e2e` was rebuilt. A first run had 9 failures: eight came from that old binary, and the ninth (`org.spec.ts`, the 1 Hz pulse) then passed 12 of 12 repeats.

**Residual risks:**
- A page left in view past the company's midnight shows an ended goal or note until the window is looked at again or the config changes. Prompts and server reads are right at once.
- Editing a note opened before midnight and saved after it moves its expiry a day later; a hand-written expiry over 3650 days away must be shortened before its text can be changed.
- Text typed while a save is out is lost without a notice if the page is left by Back before the answer comes.
- The half-typed number and date case is proved in the unit-test DOM with the browser's flag set by hand, not in a real browser.
- What a hat without `seat:` means (decision 11) is an assumption the owner has not yet confirmed.

## Finishes

- finished 2026-12-27T23:24:08Z, source d78064255667
- finished 2026-12-28T04:09:54Z, source 741cb49d5394
- finished 2026-12-28T05:08:44Z, source b7e92a935cad
