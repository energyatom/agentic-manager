---
title: 'First-run wizard: company and Accounts, local models made easy'
type: feature
ticket: '16'
created: '2026-12-26'
status: built
baseline_revision: '65be8dd279f39675174434ccad8b67da85dca0cf'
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
  - '{project-root}/crates/am-app/src/serve.rs'
  - '{project-root}/crates/am-app/src/runtime.rs'
  - '{project-root}/crates/am-server/src/state.rs'
  - '{project-root}/crates/am-server/src/guard.rs'
  - '{project-root}/crates/am-server/src/routes.rs'
  - '{project-root}/web/src/app/App.tsx'
  - '{project-root}/web/src/pages/AccountsPage.tsx'
  - '{project-root}/web/e2e/server.ts'
  - '{project-root}/_bmad-output/initiative-agentic-manager/ux-agentic-manager/DESIGN.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/ux-agentic-manager/mockups/key-first-run.html'
warnings:
  - oversized
deferred: []
source_seal: 2a610be333ea1e72ba9e81fa26aea349456e2a591236dacb2115cb9177654ca9
---

<intent-contract>

## Intent

**Problem:** `agentic serve` on an empty folder refuses and exits, so a new owner cannot start a company without writing YAML by hand, and nothing leads them to a working model.

**Approach:** Serve such a folder in the pre-open state (AD-32) and open a wizard there. Step 1 creates `company.yaml` through `ConfigCreate` and opens the project in the same process, keeping the session. Step 2 leads to one working model, zero-key first. The ticket (epic 5, id 16: description and verify) is the spec; steps 3 and 4 are story 12's.

## Boundaries & Constraints

**Always:**
- Pre-open: no store, writer, run, schedule, trigger, Source load, MCP server or child. Sign-in, the CLI token and the run file are as usual. After the guard's own checks (Host, Origin, route, class, session) every route answers 409 `project_not_open`, except the pages, `session`, `pair`, the events WebSocket, `open` (AD-32: `--no-browser` waits for `agentic open`), `status` and the two wizard reads/creates below.
- The marker and the pre-open lock (`RuntimeBase::pre_open_lock`) are taken under the base lock before serving and released on a clean stop; the lock is held until the store's own lock is. No runtime folder exists before step 1.
- am-server reaches create and open only through `Arc<dyn ProjectOpener>`, implemented in am-app.
- Create runs in AD-32's order under the base lock; only `Actor::Human` over a UI-class route. The index is written only after the create commits.
- Every widening, Account and key rule stays as built; the wizard reuses the Accounts routes and `AddDialog` unchanged.
- No key required, no provider pre-selected, no locale, currency or timezone hard-coded as a default: an unknown one is left empty for the owner to choose.
- UI: DESIGN tokens only, keyboard-only path, axe clean in light and dark, reduced motion.

**Never:**
- No edit under `web/src/accounts/`, `crates/am-app/src/accounts*`, the architecture, UX, tickets or register.
- No new dependency, no new egress host (LM Studio's and Ollama's pages open in the owner's browser, never through am-net), no CLI command that creates `company.yaml`.
- No decision actions (Open here anyway, Confirm move, Keep state, Treat as new): story 19. Every other open refusal still exits 1 as today.
- No text in the wizard or on the refusal page containing `terminal`, `command` or `agentic `.

## I/O & Edge-Case Matrix

| Scenario | Input / State | Expected Output / Behavior | Error Handling |
|----------|--------------|---------------------------|----------------|
| EMPTY_FOLDER | `serve` on an empty folder | Stays up; `status` = `not-open`, step 1; marker written; no folder with a project id under the runtime base | Project routes 409 `project_not_open` |
| CREATE | Name, timezone, currency | Folder holds only `company.yaml` (UUIDv7 id) and `.agentic-open`; one History entry, one owner audit entry for the create, grant set version 1; `status` = `open`, step 2; same session answers `/api/v1/org` | — |
| RESTART | Stop and serve again after step 1 | Not held; `status` step 2 from the store | — |
| APPEARED | `company.yaml` written after the wizard opened | Refused in words, file byte-identical, no runtime folder, no index entry | 409 `company-exists` |
| CONFIG_NO_COMPANY | `seats/` but no `company.yaml` | `not-open`, no step, refusal words, no action | Create refused |
| SECOND_SERVE | Second `serve` on the same folder | Exits 1 naming the first process | Also when `company.yaml` appeared meanwhile |
| OTHER_MAC | Another Mac's marker | Step 1 shows; create refused naming that Mac; its marker untouched | 409 `open-elsewhere` |
| FAULT | Failure after the store opens, before the create commits | No runtime folder, no index entry, wizard still on step 1 and a retry works | 500 with words |
| CRASHED_CREATE | Runtime folder recording this root, with no completed History and no `company.yaml` | Reused: same id | One with completed History is refused, never reused or removed |
| BAD_INPUT | Empty name, unknown timezone or currency | Refused in words, nothing written | 422 `invalid` |
| LOCALE | `de_DE` + Europe/Berlin; `en_US` + America/New_York | EUR; USD, each with its timezone | Unknown region: empty |
| LOCAL_READY | LM Studio or Ollama fixture with a model, empty keychain | Card shown, Continue enabled, built-in list shown, no key field visible | — |
| NO_SERVER | No local server, no Account | "No model server found on this Mac." and "Get a free local model app, or add a key."; Continue disabled; Get LM Studio and Get Ollama with hosts shown | — |
| DETECT_AGAIN | Pressed, then a model is loaded (at once or later) | Moves on by itself | — |
| NO_MODEL | Server running, none loaded | No-model sentence and Check again, which picks up a loaded model | Continue disabled |
| REFUSED_KEY | Provider refuses the key | "That key was refused by Anthropic. Check it and try again."; nothing stored | — |
| COMPATIBLE_URL | OpenAI-compatible URL | Host shown before Add; its models listed after | — |

</intent-contract>

## Code Map

- `crates/am-app/src/serve.rs` -- the server's life; its project part moves into one function used at start and at hand-over
- `crates/am-app/src/runtime.rs` -- `open_project`, base lock, root records, index, marker, `testing::FailPoint`
- `crates/am-config/src/writer.rs` -- `ConfigCreate`, `ConfigWriter::create`, `reconcile`, `fail_at`
- `crates/am-store/src/grant_set.rs` -- `follow` already writes version 1 for a `create` of `company.yaml`: reuse, do not add a second path
- `crates/am-store/src/stop_flag.rs` -- pattern for a person-only writer command and its read
- `crates/am-server/src/{state,guard,routes,envelope,org}.rs` -- shared state, the one guard, the route table
- `crates/am-e2e/src/bin/agentic-e2e.rs`, `crates/am-app/src/main.rs` -- the two builders of `ServeParts`
- `web/src/app/App.tsx` -- sign-in, then the org; the wizard is decided between them
- `web/src/accounts/AddDialog.tsx`, `calls.ts`, `accounts.css` -- reused as they are

## Tasks & Acceptance

**Execution** (tests in Phase 1 use exactly these names):
- [x] `crates/am-store` -- migration `0054_wizard_steps.sql` (`step` 1..4 primary key, `done_by`, `done_at`; never deleted), `WriteCommand::CompleteWizardStep { step: u8 }` (person only; idempotent; needs the step before; audit `wizard.step_completed`), `Reader::wizard_steps() -> Vec<u8>` -- progress lives in the store
- [x] `crates/am-config` -- `new_company(&NewCompany { project_id, name, timezone, currency }) -> Result<Vec<u8>, String>`: valid, safely quoted, grants nothing -- only am-config writes config
- [x] `crates/am-app/src/locale.rs` -- `SystemLocale { identifier: Option<String>, timezone: Option<String> }`, `system()` (macOS: `/usr/bin/defaults read -g AppleLocale`, 10 s limit; elsewhere no identifier), `currency_of(identifier: &str) -> Option<&'static str>` by region (honours `@currency=`) -- AD-47 adapter
- [x] `crates/am-app/src/runtime.rs` -- `pre_open(places, identity, root) -> Result<PreOpen, Refusal>` (lock and marker), `PreOpen::create(&NewCompanyInput) -> Result<Opened, CreateRefusal>`, `FailPoint::BeforeCompanyCreate`; `open_project` refuses while another process holds the folder's pre-open lock
- [x] `crates/am-api` -- `ProjectStatusDto { project: "open"|"not-open"|"none", folder, refusal, step }`, `WizardDto { step, companyFile, timezone, currency, builtIn: [{ name, provider, state: "ready"|"starting" }] }`, `CreateCompanyBody { name, timezone, currency }`, `WizardStepBody { step }`; `cargo xtask gen-types`
- [x] `crates/am-server/src/wizard.rs` -- port `ProjectOpener` (`status`, `wizard`, `create(&AppState, Actor, CreateCompanyBody)`, `complete(Actor, u8)`), builder setters `project_opener` and `pre_open`, `AppState::open_project(AppStateBuilder)` that installs a project's parts into the running state and publishes `project.updated`; routes `GET /api/v1/status` (CLI class), `GET /api/v1/wizard`, `POST /api/v1/wizard/company`, `POST /api/v1/wizard/complete` (UI class) -- AD-32 names status and the wizard; these are their paths
- [x] `crates/am-app/src/{serve,opener}.rs` -- pre-open serving, the hand-over (store lock role, owner-only check, serve port, desks, schedule loop, watches, sandbox self-test) and one ordered shutdown for both ways in; `ServeParts.locale: fn() -> SystemLocale`
- [x] `crates/am-e2e/src/bin/agentic-e2e.rs` -- `AGENTIC_E2E_LOCALE`, `AGENTIC_E2E_TIMEZONE`
- [x] `web/src/wizard/` -- `Wizard.tsx`, `CompanyStep.tsx`, `ModelsStep.tsx`, `wizard.css`; `App.tsx` asks `status` after sign-in and shows the wizard, the refusal page, or today's shell
- [x] tests -- `am-store/tests/wizard_steps.rs`, `am-config/tests/new_company.rs`, `am-server/tests/pre_open.rs` (and `route_table.rs`), `am-app/tests/{locale,wizard_create,serve_wizard}.rs`, the rewritten `serve_project.rs` empty-folder test, `web/e2e/wizard.spec.ts` with project `empty` in `server.ts`; vitest files under `web/src` in Phase 2

**Acceptance Criteria:**
- Given an empty folder and recorded fixtures, when the owner completes steps 1 and 2 with the keyboard alone, and again with the mouse, then the empty Org view opens signed in.
- Given either step, when the page reloads and the owner signs in again, then the same step shows.
- Given both steps in light and dark, when axe runs, then it finds nothing.
- Given step 2 in every state, when its visible text is read, then it holds none of `terminal`, `command`, `agentic `.
- Given any CLI command on an empty folder, when it runs, then no `company.yaml` exists afterwards.
- Given a created file with a grant, when am-config classifies the `ConfigCreate`, then it is widening; given `new_company`'s, then it is not.

## Implementation Notes

### Red run (tester, 2026-12-26; no file under any `src/` changed)

Run from the worktree root, each with `CARGO_TARGET_DIR=~/cargo-target/s516`.

**1. Test files that name the missing API do not compile** (`wizard_steps`, `new_company`, `pre_open`, `locale`, `wizard_create`):

`cargo build --keep-going --message-format short -p am-store -p am-config -p am-server -p am-app --test wizard_steps --test new_company --test pre_open --test route_table --test locale --test wizard_create --test serve_wizard --test serve_project --bins`

```text
crates/am-store/tests/wizard_steps.rs:44:33: error[E0599]: no variant named `CompleteWizardStep` found for enum `WriteCommand`: variant not found in `WriteCommand`
crates/am-store/tests/wizard_steps.rs:49:29: error[E0599]: no method named `wizard_steps` found for struct `Reader` in the current scope: method not found in `Reader`
error: could not compile `am-store` (test "wizard_steps") due to 2 previous errors
crates/am-config/tests/new_company.rs:20:45: error[E0432]: unresolved imports `am_config::NewCompany`, `am_config::new_company`: no `NewCompany` in the root, no `new_company` in the root
error: could not compile `am-config` (test "new_company") due to 3 previous errors
crates/am-server/tests/pre_open.rs:33:14: error[E0432]: unresolved imports `am_api::CreateCompanyBody`, `am_api::ProjectStatusDto`, `am_api::WizardDto`: no `CreateCompanyBody` in the root, no `ProjectStatusDto` in the root, no `WizardDto` in the root
crates/am-server/tests/pre_open.rs:36:49: error[E0432]: unresolved imports `am_server::CreateRefusal`, `am_server::CreateRefusalKind`, `am_server::ProjectOpener`: no `CreateRefusal` in the root, no `CreateRefusalKind` in the root, no `ProjectOpener` in the root
error: could not compile `am-server` (test "pre_open") due to 2 previous errors
crates/am-app/tests/locale.rs:17:13: error[E0432]: unresolved import `am_app::locale`: could not find `locale` in `am_app`
error: could not compile `am-app` (test "locale") due to 1 previous error
crates/am-app/tests/wizard_create.rs:30:5: error[E0432]: unresolved imports `am_app::runtime::CreateRefusal`, `am_app::runtime::CreateRefusalKind`, `am_app::runtime::NewCompanyInput`, `am_app::runtime::PreOpen`, `am_app::runtime::pre_open`: no `CreateRefusal` in `runtime`, no `CreateRefusalKind` in `runtime`, no `NewCompanyInput` in `runtime`, no `PreOpen` in `runtime`, no `pre_open` in `runtime`
crates/am-app/tests/wizard_create.rs:436:29: error[E0599]: no variant, associated function, or constant named `BeforeCompanyCreate` found for enum `am_app::runtime::testing::FailPoint` in the current scope: variant, associated function, or constant not found in `am_app::runtime::testing::FailPoint`
error: could not compile `am-app` (test "wizard_create") due to 6 previous errors
```

**2. Test files that compile fail on behaviour:**

`cargo nextest run -p am-server -p am-app --test route_table --test serve_wizard --test serve_project --no-fail-fast`

```text
Summary [   7.845s] 31 tests run: 20 passed, 11 failed, 0 skipped
FAIL am-app::serve_project an_empty_folder_is_served_for_the_wizard_and_no_project_is_created
FAIL am-app::serve_wizard a_company_that_appeared_is_refused_and_kept
FAIL am-app::serve_wizard a_folder_with_config_but_no_company_shows_a_refusal_and_no_step
FAIL am-app::serve_wizard a_folder_marked_open_on_another_mac_shows_step_one_and_refuses_the_create
FAIL am-server::route_table the_table_holds_exactly_the_shipped_routes
FAIL am-app::serve_wizard a_second_serve_of_a_held_folder_exits_naming_the_first
FAIL am-app::serve_wizard an_empty_folder_is_served_with_the_wizard_at_step_one
FAIL am-app::serve_wizard bad_input_is_unprocessable_and_nothing_is_written
FAIL am-app::serve_wizard the_company_is_made_in_the_same_session_and_a_restart_goes_on_from_it
FAIL am-app::serve_wizard no_command_makes_a_company_in_an_empty_folder
FAIL am-app::serve_wizard a_project_made_by_hand_is_open_with_no_step

thread 'an_empty_folder_is_served_with_the_wizard_at_step_one' panicked at crates/am-app/tests/serve_wizard.rs:167:17:
serve never served; its output: ["agentic: cannot open the project …/projects/a: the folder holds no project yet; create one with the first-run wizard (opening the app in your browser), not from the command line"]
thread 'a_project_made_by_hand_is_open_with_no_step' panicked at crates/am-app/tests/serve_wizard.rs:303:9:
assertion `left == right` failed: {"code":"not-found","message":"There is nothing at this address."}
  left: 404
 right: 200
thread 'the_table_holds_exactly_the_shipped_routes' panicked at crates/am-server/tests/route_table.rs:328:5:
assertion `left == right` failed   (missing: GET /api/v1/status, GET /api/v1/wizard, POST /api/v1/wizard/company, POST /api/v1/wizard/complete)
```

`no_command_makes_a_company_in_an_empty_folder` fails only at its last part (serving the folder); its command loop passes already, as a guard.

**3. Browser tests:** `cargo build -p am-e2e --bin agentic-e2e --features e2e-server`, then `cd web && AM_E2E_CHANNEL=chrome npx playwright test wizard`

```text
19 failed   (all 19 tests of e2e/wizard.spec.ts: the server never starts, so no later assertion was reached)
Error: agentic serve exited (1):
agentic: cannot open the project …/project: the folder holds no project yet; create one with the first-run wizard (opening the app in your browser), not from the command line
agentic: cannot open the project …/project: the folder holds config files but no company.yaml, so it is not a project the app can open      (project `seats-only`)
```

**4. Added after phase 1, before any `src/` change:** `a_create_cut_short_after_the_file_is_finished_by_the_next_open` in `wizard_create.rs`. `cargo nextest run -p am-app --test wizard_create`:

```text
error[E0432]: unresolved imports `am_app::runtime::CreateRefusal`, `am_app::runtime::CreateRefusalKind`, `am_app::runtime::NewCompanyInput`, `am_app::runtime::PreOpen`, `am_app::runtime::pre_open`
error: could not compile `am-app` (test "wizard_create") due to 6 previous errors
```

**Test corrected during phase 2 (2026-12-26):** `creating_a_company_that_carries_a_grant_is_widening` expected the widening's `subject` to be the Account. The shipped classifier, pinned by `widening_kinds.rs`, gives `subject` = the file and `value` = the Account. The test now asserts both; the classifier is unchanged. The file had not compiled in the red run, so this assertion had never run.

**Two more tests changed (2026-12-26), after the implementation:**
- `a_create_cut_short_after_the_file_is_finished_by_the_next_open` (this story's) expected `config.created` by the owner. A create the next open finishes is audited `config.reconciled` by the config writer (AD-16, `config_history.rs`). It now expects that entry and the owner's `config.intent_opened`; the shipped audit is unchanged.
- `web/src/styles/contrast.test.ts` (older) refuses any `https://` in the page's source. The ticket and EXPERIENCE ask for the two download links, so it now allows those two exact addresses, once each, in `ModelsStep.tsx` alone. Flagged in the PR.

### Red run, reopened for the owner's answer on PR 294 (2026-12-26; tests changed, no `src/` change yet)

The owner: Local search must not show "Ready" before it is built. It is omitted until story 12.18, which is simpler than a new state. The step's sentence "everything else is built in and free" goes too, since it still promised search.

`cargo nextest run -p am-app --test serve_wizard an_empty_folder_is_served_with_the_wizard_at_step_one`:

```text
FAIL [   1.574s] (1/1) am-app::serve_wizard an_empty_folder_is_served_with_the_wizard_at_step_one
panicked at crates/am-app/tests/serve_wizard.rs:355:13:
web search: {"builtIn":[{"name":"Web search","provider":"Local search (SearXNG) · free, no key","state":"ready"}, …
Summary [   1.577s] 1 test run: 0 passed, 1 failed, 9 skipped
```

`AM_E2E_CHANNEL=chrome npx playwright test wizard -g "LM Studio with a model is enough"`:

```text
✘ e2e/wizard.spec.ts:261:1 › LM Studio with a model is enough: its card, the built-in list and no key field
Error: expect(locator).not.toContainText(expected) failed
Expected pattern: not /web search|local search|searxng|everything else/i
1 failed
```

After the review the browser check moved into the spec's shared `plainWords`, so every step 2 state is checked, a cloud Account's included.

### Red run, reopened for the owner's second answer on PR 294 (2026-12-26; tests changed, no `src/` change yet)

The owner: show only built-ins that work today; keep Folder access only if `list_files` and `read_file` on linked folders already work end to end; if nothing is left, hide the list and its heading.

Checked: they do not. `am_tools::FolderAccess` has both functions, but its only caller outside tests is the spike (`am-app/src/spike.rs`). A shipped run's gate has no `ToolRunner` and runs only `table_write`, `write_document` and `propose_change`; only tests implement one, and `seam-guard` keeps shipped code from naming `run_plan_with_tools`. Epic 12 story 22 builds the tool. So the list is empty.

`cargo nextest run -p am-app --test serve_wizard an_empty_folder_is_served_with_the_wizard_at_step_one`:

```text
panicked at crates/am-app/tests/serve_wizard.rs:341:5:
assertion `left == right` failed
  left: Array [Object {"name": String("Browse & read pages"), …}, Object {"name": String("Folder access"), …}]
 right: Array []
Summary [   1.952s] 1 test run: 0 passed, 1 failed, 9 skipped
```

`npx vitest run src/wizard`:

```text
FAIL  src/wizard/wizard.test.tsx > step 2 > shows no built-in list and no heading for it when nothing is built in
AssertionError: expected <h2 id="wizard-built-in" …(1)></h2> to be null
Tests  1 failed | 24 passed (25)
```

`AM_E2E_CHANNEL=chrome npx playwright test wizard`: 7 failed, 12 passed. Six say `Error: the page says "browse"`; the seventh ("Detect again moves on by itself when a model is loaded later") failed with `element(s) not found`, not because of the list.

That seventh failure is step 1's create not answering within 5 s on a busy Mac. It came again after the change, 1 time in 8 at a load of about 83. With the wait in `toModels` at 20 s, as this file's other slow waits have, it passed 10 of 10 at a load of 30 to 84: slow, not stuck. Every wait for a create in the file now uses that limit (`created`).

### Red run, reopened for the merge of main and story 5.24's health route (2026-12-26; tests changed, the switch not made)

The owner approved merging `origin/main` (`e0ed94d`) here and making the wizard ask a keyless Account's server through `GET /api/v1/accounts/{id}/health`. On main such a card is listed as `checking` until then, so without the switch the wizard never calls it ready.

`npx vitest run src/wizard`:

```text
× says every state in its own words, never the card's: no text /^Nobody confirmed where its calls go\./
× counts a keyless server only once it answered that it is ready: expected +0 to be 1
× asks a stopped keyless server again, and says so meanwhile: no text "It is not answering. Start it, then Check again."
× moves on by itself after Detect again once a keyless server answers: expected [] to deeply equal [ { …(2) } ]
× is not held up by a slow keyless server when another model works: no text "Checking…"
Tests  5 failed | 24 passed (29)
```

`AM_E2E_CHANNEL=chrome npx playwright test wizard -g "OpenAI-compatible URL"`, on the merged code before the switch:

```text
✘ shows its host before Add and its models after: expect(locator).toBeEnabled() failed. Received: disabled
✘ whose server is stopped is not ready; Continue waits until it answers
  Expected substring: "It is not answering. Start it, then Check again."
  Received string:    "benchOn this MacIt could not be checked."
2 failed
```

After the review of the switch, for a health answer cut off mid-body (B2 below), before its fix:

```text
× goes on looking after a health answer that was cut off: no text "It could not be checked."
Unhandled Rejection: SyntaxError: Expected property name or '}' in JSON at position 1
Tests  1 failed | 30 passed (31)
```

After the fix: vitest 471 of 471; `cargo nextest run -p am-app -p am-server -p am-store -p am-api` 2,045 of 2,045; Playwright wizard 20 of 20. The whole Playwright suite ran just before that fix: 121 of 122, one test of `migrate-accounts.spec.ts` failing with ENOTEMPTY as `server.ts` deleted its scratch folder without waiting for the server to exit (main does the same). That file passed 9 of 9 on repeat.

## Plan Change Log

- 2026-12-26 (owner, PR 294): `origin/main` merged. Two files conflicted. `crates/am-app/src/serve.rs`: story 5.5b's parts of the Accounts' desk (project id, store, writer, what follows a migrate) moved into `Host::project_reads`, so a project the wizard opens has them too. `web/e2e/server.ts`: both sides' seeds kept. Migration 0054 is still free: main ends at 0053.
- 2026-12-26 (owner, PR 294): step 2 asks each `checking` card's server through the health route, at each look, and counts it only once it answers `ready`. A slow one holds up no other card of that look, but the next look waits for its answer; what it last said stays while it is asked again, except `ready`.

- 2026-12-26 (owner, PR 294): step 2 lists only built-ins that work today. None of those the list was drawn with does, so `builtIn` is empty and the list and its heading are hidden. This replaces "built-in list shown" in the LOCAL_READY row and wherever else this plan says the list is shown.

## Review Triage Log

### 2026-12-26 — Review pass (round 1)
- verdicts: 4 findings — high 0, medium 3, low 1, false 0, maybe-false 0
- findings:
  - `[medium]` `[patch]` `currency_of` ignores macOS's region override — `en_US@rg=inzzzz` pre-filled USD for a Mac set to India. A well-formed `rg=` now wins over the tag's region; `@currency=` still wins over both.
  - `[medium]` `[patch]` an unknown currency (`ZZZ`) was accepted, against the BAD_INPUT row — `PreOpen::create` refuses a code outside `locale.rs`'s table, with nothing written; `WizardDto.currencies` carries that table, and the select is built from it.
  - `[medium]` `[patch]` the wizard could show `agentic ` when the server is gone or the session is over (`errorWords`) — `web/src/wizard/words.ts` gives the wizard's own sentences. The Add dialog itself (`web/src/accounts/`, not this story's to edit) still uses `errorWords`: flagged in the PR.
  - `[low]` `[patch]` the note under timezone and currency was wrong when only one is known — it now says which one the Mac does not give.

Seen failing first (round 1 fixes):

```text
am-app::locale a_chosen_region_wins_over_the_tags_own: en_US@rg=inzzzz  left: Some("USD")  right: Some("INR")
am-app::serve_wizard bad_input_is_unprocessable_and_nothing_is_written: left: 200  right: 422
Summary: 29 tests run: 25 passed, 4 failed
vitest wizard.test.tsx: 11 failed | 13 passed (24)
```

### 2026-12-26 — Review pass (round 2)
- verdicts: 6 findings — high 0, medium 3, low 3, false 0, maybe-false 0
- findings:
  - `[medium]` `[patch]` a create that crashed while the store was being created could never be retried — a database below version 4 has no `config_history`; it now counts as an unfinished create.
  - `[medium]` `[patch]` an open project whose wizard steps cannot be read was shown as `not-open`, locking the owner out — it is now `open` with no step, and the failure is logged.
  - `[low]` `[patch]` `complete` recorded steps 3 and 4, which this app does not have — a step above the last one is refused.
  - `[medium]` `[patch]` `open_project_unchanged` ignored the pre-open lock (AD-32) — it now refuses, naming the holder.
  - `[low]` `[patch]` a create could succeed and still say nothing was kept (missing marker) — the marker is settled before the write.
  - `[low]` `[reject]` step 2 has no Back button, though the mock draws one — step 1 cannot be run again once the company exists, and there is no route that changes it; adding one is new surface. A deviation for the owner, in the PR.

Seen failing first (round 2 fixes; the half-made store stopped at version 0, so version 3 was not seen failing on its own):

```text
wizard_create a_crashed_create_with_a_half_made_store_is_finished_with_the_same_id: at version 0: … no such table: config_history
wizard_create a_folder_this_mac_marked_meanwhile_is_created_in: … the folder's marker is missing. Nothing was kept; try again.
wizard_create a_held_folder_of_a_known_project_is_not_opened_by_a_command: opened while another holds the folder
serve_wizard an_open_project_whose_steps_cannot_be_read_is_open_with_no_step: left: String("not-open")  right: "open"
serve_wizard the_company_is_made_in_the_same_session_and_a_restart_goes_on_from_it: left: 200  right: 422
Summary: 27 tests run: 22 passed, 5 failed
```

### 2026-12-26 — Verify-only review of the PR 294 change
- verdicts: 2 findings — high 0, medium 0, low 2, false 0, maybe-false 0
- findings:
  - `[low]` `[patch]` only one of the step's three sentences was checked — the check moved into `plainWords`, and the cloud Account test calls it.
  - `[low]` `[patch]` an older note in this plan sat under the new red-run heading — moved above it.

### 2026-12-26 — Verify-only review of the hidden built-in list
- verdicts: 7 findings — high 0, medium 0, low 7, false 0, maybe-false 0. The reviewer checked Folder access on its own and agreed: no shipped run can call it.
- findings:
  - `[low]` `[patch]` the longer wait covered one of seven creates in the browser spec — all use `created` now.
  - `[low]` `[patch]` no test covered a "Ready" row, its name or its provider — the vitest case checks both states' whole text.
  - `[low]` `[patch]` three passages of this plan and a comment in `opener.rs` claimed too much or were out of date — reworded (three findings).
  - `[low]` `[patch]` the UX texts the hidden list departs from were not named — named in the Design Note and the PR.
  - `[low]` `[reject]` `WizardDto`'s doc does not say the list may be empty — optional; the comment where the list is made says it.

### 2026-12-26 — Verify-only review of the merge and the health route

A fresh read-only reviewer: nothing medium or higher, seven low.

- A1, not changed: `card.rs`'s comment says `project_writer` is only for a process that starts, and the wizard's hand-over now calls it too, before the project takes requests. Safe, but the wording is out of date; that file is not this story's.
- A2, not changed: no test asks the desk of a project the wizard opened for a migrate. Both ways of opening share `Host::build`.
- B1, accepted: a server that never answers delays the next look by up to 3 s. Said in the change log.
- B2, fixed, test first: a health answer cut off mid-body ended the looking. It now counts as "could not be checked".
- B3, accepted: a ready keyless server is asked again after another Account is added, and Continue is off until it answers.
- B4, partly: a test now shows that an answer a newer look replaced is dropped. The other guards are untested.
- B5, fixed: two passages of this plan were out of date.

## Design Notes

- **Built-in list (owner, 2026-12-26, PR 294).** Only what a run can use today is listed, against the ticket's verify ("shows Local search as ready"), `EXPERIENCE.md` (the "Wizard: built in, no key needed" row and the first-run flow) and `mockups/key-first-run.html`, which still draw the full list. Local search, Browse & read pages, Crawl and Folder access are all epic 12's, so the list is empty and hidden. `WizardDto.builtIn` and the page's list stay, for each of those stories to add its line with its real status.
- **Card words.** Some server words on a card name the CLI, so the wizard shows its own sentence for each state, never `words`.
- **Failure after the file is placed.** When `company.yaml` stands with our id but History did not commit, the runtime folder is kept: the next open reconciles the intent and its baseline (AD-16). Only a folder with no completed History and no placed file is removed.
- **Interrupted create.** `PreOpen::create` sets `testing::writer_fail_point(&root)` on its writer, as `open_project_unchanged` does. When `open_project`'s reconcile completes a person's `create` of `company.yaml` and the store holds no wizard step, it completes step 1 as that entry's actor, so the wizard resumes at step 2.
- **Reuse is proven, not assumed.** A runtime folder recording this root is taken up again (or removed after a failure) only when its store is absent or holds no completed History entry. Otherwise the create is refused naming that folder, and nothing in it changes.
- **One wiring, two ways in.** The project part of `serve` (desks, driver, loop, reloader, sources, watches) becomes one function that fills an `AppStateBuilder` and starts the tasks, and one struct that owns what runs, with one ordered shutdown (today's order: watcher, drop watch, schedule loop, state handles, egress, serve port, then `Opened`). The normal start builds with it; the hand-over passes it to `AppState::open_project`. The struct lives in a slot `serve` empties at shutdown, whichever way it was filled. A hand-over that fails after the create leaves a good project on disk: say so in words and ask the owner to quit and open the app again.
- **The opener holds store handles**, so it is released with the other project parts at shutdown.
- **Status is read fresh.** Before the open, `status` reads the folder each time, so a `company.yaml` or `seats/` that appears is shown as its refusal, worded for a page (no CLI words).
- **Events.** Nothing is published before the open, so the log's `seq` starts when the store opens (AD-32). Another tab on the wizard reads `status` again on `project.updated`.
- **Step 2 polling.** `ModelsStep` reads the Accounts every 4 s only while no card is `ready` and no dialog is open, and stops at unmount. Detect again arms moving on; a model found by the timer alone only enables Continue. An Account works when its card's state is `ready`. A `checking` card (a keyless server the person added) is asked through its health route at each look, and the next look waits for those answers.
- **Opening the download pages.** Plain links with `target="_blank" rel="noopener noreferrer"`, styled as buttons, hosts written beside them.
- **Compatible URL.** `AddDialog` takes no provider, so both optional rows open the same dialog with nothing chosen.

## Auto Run Result

- **Built:** `agentic serve` on a folder with no company stays up in the pre-open state and shows the wizard. Step 1 creates `company.yaml` through `ConfigCreate` and opens the project in the same process and session; step 2 leads to one working model, one on this Mac first, no key needed.
- **Files:** am-store (migration 0054, `wizard.rs`), am-config (`new_company.rs`), am-api (status and wizard types), am-server (`wizard.rs`, the pre-open guard, `open_project`), am-app (`locale.rs`, `opener.rs`, `runtime/pre_open.rs`, `serve.rs`), am-e2e (region settings of the test server), `web/src/wizard/`, `App.tsx`, one width token.
- **Review:** two rounds, 10 findings: 9 patched (6 medium, 3 low), 0 deferred, 1 rejected (no Back button on step 2; reason in the log). Round 2 patched no `high`, so no further round is recommended.
- **Verified before the first commit** (the reopenings' runs are under their Red run headings)**:** Playwright, all 106; vitest 24 of 24 in `web/src/wizard`; the Rust tests of every file the review fixes touched; clippy clean before the round 2 fixes. The commit gate (`just check`) runs the whole set.
- **Residual risks:** Once a model is ready the looking stops, so a server that stops later still shows Ready. The Add Account dialog's own errors can still name `agentic serve`; its files belong to another story. On a very busy Mac the browser tests' 5 s waits can still run out.

## Verification

**Builder rules** (the launch brief's, for whoever works from this plan):
- Work only in the worktree `/Users/hiteshmamgain/Developer/agentic-manager/.claude/worktrees/s516`, with absolute paths. Prefix every cargo and just command with `CARGO_TARGET_DIR=~/cargo-target/s516`; no other build dir, no `cargo clean`, no copy of the workspace.
- Change files only with the Edit and Write tools (`cargo fmt` and `cargo xtask gen-types` are the exceptions; report each use). Reading with sed, awk, grep, head or cat is fine. Do not commit, push, or launch subagents.
- No real key, no Keychain, no golden-local, no network, no download, no browser install, no change to `package.json` or any lock file.
- When a hook refuses a command, record its exact text and do not work around it. Allowed without asking: drop an output redirect, split a chained command into the same plain steps, repeat a misread read with the Read tool. Anything else: stop and report.
- Another builder owns `web/src/accounts/` and `crates/am-app/src/accounts*`: read them, never edit them.
- Stop and report near 4,000 lines of code (tests counted apart). Report code and test lines apart, and every way files were changed.

**Commands** (each with `CARGO_TARGET_DIR=~/cargo-target/s516`):
- `cargo nextest run -p am-store -p am-config -p am-server -p am-app` -- expected: all pass
- `cargo nextest run -p am-e2e -p xtask` -- expected: all pass
- `cargo clippy --workspace --all-targets -- -D warnings` -- expected: clean
- `cd web && npm test && npm run build` -- expected: pass
- `cd web && AM_E2E_CHANNEL=chrome npx playwright test wizard shell accounts org` -- expected: pass
- `just check` through git's pre-commit at the commit -- expected: pass

## Finishes

- finished 2026-12-26T00:38:14Z, source 8e4a37a842c0
- finished 2026-12-26T05:29:40Z, source 31ef3fae066a
- finished 2026-12-26T13:42:18Z, source 6dc804c2e15d
- finished 2026-12-26T16:21:08Z, source 2a610be333ea
