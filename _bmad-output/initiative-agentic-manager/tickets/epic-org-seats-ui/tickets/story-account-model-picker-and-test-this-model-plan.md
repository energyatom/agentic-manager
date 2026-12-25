---
title: 'Account › Model picker and Test this model'
type: feature
ticket: '4'
created: '2026-12-25'
status: built
baseline_revision: 'abb3eb1879e1bcb2a10f27cb67686221ba4ec5f5'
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
deferred:
  - summary: >-
      Undo of a pick that took a seat off a cloud Account is refused, because Undo has no confirmation for a change that widens.
    evidence: |-
      `Editor::undo` calls the writer without a consent; naming the Account again widens (AD-15). The words say to choose the model again. Whether Undo gets its own confirmation is the owner's question (PR body).
    location: >-
      crates/am-app/src/config_edit.rs, not_put_back
    severity: medium
  - summary: >-
      The sheet changes only the first fallback and cannot insert one, so a removed first fallback of two is not put back from the sheet.
    evidence: |-
      `model_edit` sets or removes `fallback[0]`; the ticket names one Fallback slot.
    location: >-
      crates/am-app/src/config_edit.rs, model_edit
    severity: low
source_seal: ece72e77fe9715d5e9b2e0388de446c6f24033c9c5a1861debf0c55429553c51
---

<intent-contract>

## Intent

**Problem:** The seat sheet (5.3) shows no model. A person can choose a seat's model only by editing its file, and can test one only with `agentic accounts probe`.

**Approach:** The seat sheet gets a Brain section: Model and Fallback use one grouped picker (local Accounts first, type to filter) with chips, price, the role's Recommended pill and warnings in words; Test this model says its cost, runs epic 2's probe and turns chips ✓ only when it passed. Three API routes wrap epic 2's resolution and probe and the config writer; `Add Account…` opens 5.5a's dialog unchanged.

## Boundaries & Constraints

**Always:**
- A pick that widens (AD-15: a cloud Account the seat did not name) is applied only with a single-use confirm token bound to the seat, the slot, the choice, the file hash and the widening list; the writer decides what widens. Any other pick applies at once, in History as You, with Undo.
- Writes carry the hash the seat was read at; a file changed since is refused and never overwritten.
- A chip reads tested only from a stored passed probe of that Account and model at its destination now. A failed or unjudged probe leaves chips as they were.
- A cloud test uses the existing probe path only: held check, recorded destination, price, rate, and one ledger reservation per call. No cloud file part is sent (DR-288).
- No paid model is pre-selected, no Account is required, and every local path works with an empty Keychain (RULE-20).
- `agentic accounts probe` and `chips` keep their words, order, exit codes and refusals.
- Rows are never disabled. Reads and writes are UI class.
- DESIGN.md tokens as CSS variables only; axe clean in light and dark through `web/e2e/axe.ts`'s `axeFor` (never raw AxeBuilder); keyboard only works; browser tests wait for a visible or enabled state before they click or tab.
- Working rules: every cargo command is prefixed `export CARGO_TARGET_DIR=~/cargo-target/s54;`; changes only with Edit/Write (generated types by `cargo xtask gen-types`, formatting by `cargo fmt`); never set `PATH`, run `cargo clean`, download a file or browser, use a real key or the Keychain, or run golden-local. A hook refusal is recorded with its exact text and not worked around. One identical rerun after a test failure is allowed and logged.

**Never:**
- Touch `web/src/accounts/*`, `crates/am-app/src/accounts/{card,add,remove,key_check}.rs` or `crates/am-server/src/accounts.rs` (5.21 works there); reuse them as they are.
- Record an Account's destination from the sheet, or add a way round Reload's confirmation.
- Add a crate or npm package, a migration, a new spending path, or a guessed fact (an Anthropic context window, DR-279; a recommended local model, DR-295).
- Commit, push or run `just check`.

## I/O & Edge-Case Matrix

| Scenario | Input / State | Expected Output / Behavior | Error Handling |
|----------|--------------|---------------------------|----------------|
| Local first | LM Studio, Ollama, a keyless loopback Account `zed`, a cloud Account `abc` | Groups in the order LM Studio, Ollama, `zed`, `abc`; local ones `onThisMac` | A server not answering: its group stays, no rows, words say so |
| Known facts | A model only the shipped list knows | Its chips read `known`, source "Known from the shipped model list"; it is a row of each Account of its provider | - |
| Loaded context | LM Studio reports a loaded window of 32768 | Chip `Context 32,768 (loaded)`, source names LM Studio | Not loaded: the known window, or no Context chip |
| Tool warning | The seat uses a capability; a local model whose tools fact is false, or not tested ✓ here | The row has a warning in words; it can still be picked | - |
| Unpriced cloud (DR-181) | Cloud model with no price | "No price known" and a warning that runs refuse it until `models/prices.yaml` has a price; still selectable | - |
| Company default | Seat with no model; company default set | `current` is the default, `source` `company-default`; nothing is written | No default either: `current` null and resolution's warning |
| Human seat | Role Human seat | `human: true`, no groups; the sheet has no Brain section | - |
| Pick local | Model slot, a local row | 200, file changed, History entry by You, Undo gives the old bytes | Stale hash or outside change: 409 `config-changed`, nothing written |
| Pick cloud | Account the seat did not name | 202 with the writer's sentence; file unchanged; call 2 with the token applies | No live socket: 409 `websocket-required`. Token reused, or for another choice, seat, slot or hash: 403 `confirm-token-invalid`, nothing written |
| Fallback | Fallback slot; a list of two | A pick replaces the first and keeps the rest; `choice: null` removes the first | `choice: null` on the model slot: 400 |
| Unrecorded destination | The seat's Account has no recorded destination | `review` holds the words; the sheet offers the existing Reload confirmation | - |
| Test passes | Both calls pass; the claimed image chip's fixture passes | `passed`, one line a part; Tools, Structured output and Reads images `tested` with the date, for that pair only | - |
| Test fails | The model answers in prose | `passed: false`, sentence "Tool call failed: the model answered in prose. …"; chips stay `known` | - |
| Not judged | Server down | Refused in the probe's words; nothing stored | 409 `test-refused` |
| Cost shown | `cost` in the body is not the cost now | Nothing sent | 409 `cost-changed` |
| Second test | A test is running | Nothing sent | 409 `test-running` |
| Text-only model | A local model with no file claims | `files` "Files: text only"; no file chip | - |

</intent-contract>

## Code Map

- `crates/am-domain/src/routing.rs` -- `model_list`, `resolve_seat`, `recommended`, `cost_of`, `Cost::words`: the policy. Local Accounts now sort among the cloud ones; rows come only from seats, default and prices
- `crates/am-domain/src/chips.rs` -- `chips`, `file_chips`, `Known`, `Mark`
- `crates/am-app/src/routing.rs` -- `facts` (reads only the project's capabilities file: DR-278), `seat_input`, `provider_of`, `keyless_loopback`
- `crates/am-config/src/lib.rs` -- `shipped_capabilities`, `merged_capability`, `merged_file_inputs`
- `crates/am-app/src/accounts/probe.rs` -- the CLI probe: pre-open checks, `cloud_ledger`, `Ledgered`, `chips`, `destination`; `accounts.rs` `probe_prompts`, `LOCAL_TEST_TOKENS`
- `crates/am-app/src/accounts/card.rs` -- `local_cards`: how `local::discover` is called over `LocalAccountsOnly` (read only)
- `crates/am-app/src/config_edit.rs` -- 5.3's `Editor`: outside-change check, undo and redo stacks, `refusal_of`, labels
- `crates/am-config/src/writer.rs`, `writer/guard.rs` -- `preview_edit`, `classify_edit`, `apply_with_audit`, `apply_with_audit_confirmed`
- `crates/am-app/src/providers.rs` -- `callable`, `NotCallable`, `not_callable_words`; `run.rs` `PinnedAccounts`
- `crates/am-server/src/{reload,config_edit,state,routes}.rs` -- two-call token flow, `EditRefusal`, builder, route table; `crates/am-server/tests/{route_table,config_edit_routes}.rs`
- `xtask/src/deps.rs` -- `CONSENT_SITES`: files that may build `WideningConsent::listed`; `xtask/tests/check_deps_widening.rs`
- `crates/am-e2e/src/bin/agentic-e2e.rs` and `web/e2e/server.ts` -- the browser tests' server and its answers file
- `web/src/sheet/{SeatSheet.tsx,edits.ts}` -- save queue, `sha`; `web/src/confirm/{confirm.ts,WideningDialog.tsx}`; `web/src/accounts/AddDialog.tsx`; `web/src/app/App.tsx` -- holds the `TokenWaiter` and `reload()`
- Test patterns: `crates/am-app/tests/{config_edit,accounts_probe,accounts_card}.rs` with `crates/am-e2e/tests/trust/support/local_servers.rs`; `web/src/sheet/SeatSheet.test.tsx`; `web/e2e/seat-sheet.spec.ts`

## Tasks & Acceptance

**Execution:**
- [x] `crates/am-app/tests/model_desk.rs`, `crates/am-server/tests/model_routes.rs`, `route_table.rs`, `crates/am-domain/tests/model_list.rs`, `xtask/tests/check_deps_widening.rs`, `web/e2e/model-picker.spec.ts`, `web/e2e/server.ts` -- the failing tests, every matrix row -- tests first
- [x] `crates/am-domain/src/{routing,chips}.rs`, `crates/am-app/src/routing.rs` -- local Accounts first; shipped facts merged under the project's (DR-278); known models of an Account's provider as rows; row warnings; a `Known` source for a local server's own list
- [x] `crates/am-api/src/lib.rs` -- the DTOs below; then `cargo xtask gen-types`
- [x] `crates/am-app/src/accounts/probe.rs`, `crates/am-engine/src/probe.rs` -- split the probe into checks and a core over an open store that returns a result; the CLI prints it as before; the counted input tokens of the two calls, for the cost
- [x] `crates/am-app/src/config_edit.rs` -- the `Editor` applies a model edit (with an optional consent) onto its undo stack
- [x] `crates/am-app/src/model_desk.rs`, `serve.rs` -- the desk, and its wiring
- [x] `crates/am-server/src/models.rs`, `state.rs`, `routes.rs`, `lib.rs`; `xtask/src/deps.rs` -- port, routes, and `models.rs` as a site that builds the consent after its token is taken
- [x] `crates/am-e2e/src/bin/agentic-e2e.rs` -- answers by request body and content type (Design Notes)
- [x] `web/src/sheet/{models.ts,ModelSection.tsx,ModelPicker.tsx,models.css}` with `*.test.tsx` written before each; `SeatSheet.tsx`, `App.tsx` -- the Brain section

**Acceptance Criteria:**
- Given a seat that uses a capability, when a person picks a local model without tested tool calls, then the row shows the warning in words, the pick is saved, and Undo puts the old bytes back.
- Given a passing probe, when Test this model is pressed, then the chips turn ✓ with the date for that Account and model only; given a failing one, they stay ○ and the failure sentence shows; a fixture vision model's Reads images chip turns ✓ only after its image probe passed.
- Given a seat with no model, when its sheet opens, then the company default is filled in and named as such.
- Given a cloud Account the seat did not name, when it is picked, then the file changes only after the confirmation dialog, and Keep current access changes nothing.
- Given the open picker, when axe runs in light and dark, then it finds no violation; and with the keyboard alone a person opens it, filters, picks with Return and closes with Escape while the sheet stays open.
- Given an instruction edit and a pick one after the other, then neither meets a false "changed on disk" refusal.
- Given `Add Account…`, when an Account is added, then the picker reads its list again without the sheet closing.

## Implementation Notes

### Red run

2026-12-25, tester, before any change under a `src/` folder. Each cargo command had `export CARGO_TARGET_DIR=~/cargo-target/s54;` before it. Output shortened to the failing names and first failure lines.

`cargo nextest run --no-fail-fast -p am-domain --test model_list --test routing -p xtask --test check_deps_widening -p am-server --test route_table`

```text
FAIL am-domain::model_list a_known_model_is_a_row_of_each_account_of_its_provider
    panicked at crates/am-domain/tests/model_list.rs:96:5:
    assertion `left == right` failed
      left: []
FAIL am-domain::model_list accounts_on_this_mac_come_before_cloud_ones
    panicked at crates/am-domain/tests/model_list.rs:72:5:
    assertion `left == right` failed
      left: ["local-lmstudio", "local-ollama", "abc", "abd", "yak", "zed"]
     right: ["local-lmstudio", "local-ollama", "yak", "zed", "abc", "abd"]
FAIL am-domain::routing the_model_list_groups_by_account_with_local_first
    panicked at crates/am-domain/tests/routing.rs:642:5:
    assertion `left == right` failed: every Account on this Mac before every cloud one (story 5.4)
      left: ["local-lmstudio", "local-ollama", "aaa-cloud", "anthropic", "bench"]
     right: ["local-lmstudio", "local-ollama", "bench", "aaa-cloud", "anthropic"]
FAIL xtask::check_deps_widening the_allowed_sites_pass
    panicked at xtask/tests/check_deps_widening.rs:81:5:
    crates/am-server/src/models.rs:2: builds a WideningConsent with listed; ...
    check-deps: FAILED with 1 finding(s)
FAIL am-server::route_table the_table_holds_exactly_the_shipped_routes
    panicked at crates/am-server/tests/route_table.rs:313:5:
    assertion `left == right` failed
    (left lacks GET /api/v1/seats/{id}/models, POST /api/v1/seats/{id}/model, POST /api/v1/seats/{id}/test-model)
Summary 14 tests run: 9 passed, 5 failed, 0 skipped
```

`cargo nextest run -p am-app --test model_desk` (26 tests)

```text
error[E0432]: unresolved imports `am_api::ModelGroupDto`, `am_api::ModelPickerDto`, `am_api::ModelRefDto`, `am_api::ModelRowDto`
  --> crates/am-app/tests/model_desk.rs:17:14
error[E0432]: unresolved import `am_app::model_desk`
  --> crates/am-app/tests/model_desk.rs:20:13
error[E0432]: unresolved imports `am_server::ModelDesk`, `am_server::ModelSlot`, `am_server::SetModelAsk`, `am_server::TestModelAsk`, `am_server::TestRefusalKind`
  --> crates/am-app/tests/model_desk.rs:27:36
error[E0425]: cannot find function `open` in module `config_edit`
error[E0603]: struct `Editor` is private
error: could not compile `am-app` (test "model_desk") due to 5 previous errors
```

`cargo nextest run -p am-server --test model_routes` (13 tests)

```text
error[E0432]: unresolved imports `am_api::FallbackDto`, `am_api::ModelChipDto`, `am_api::ModelGroupDto`, `am_api::ModelPickerDto`, `am_api::ModelRefDto`, `am_api::ModelRowDto`, `am_api::ModelSetDto`, `am_api::ModelTestedDto`
  --> crates/am-server/tests/model_routes.rs:21:16
error[E0432]: unresolved imports `am_server::ModelDesk`, `am_server::ModelSlot`, `am_server::SetModelAsk`, `am_server::SetModelPlan`, `am_server::TestModelAsk`, `am_server::TestRefusal`, `am_server::TestRefusalKind`
  --> crates/am-server/tests/model_routes.rs:27:45
error: could not compile `am-server` (test "model_routes") due to 2 previous errors
```

In `web/`, after `npm run build` and the two binaries' builds: `AM_E2E_CHANNEL=chrome npx playwright test model-picker --timeout 15000`

```text
✘ 12 of 12 [local-chrome] › e2e/model-picker.spec.ts
1) a seat with no model shows the company default, and the picker its models with their facts
    Error: expect(locator).toContainText(expected) failed
    Locator: getByRole('dialog', { name: 'Scout seat sheet' }).getByRole('region', { name: 'Brain' }).getByRole('button', { name: /^Model: / })
    Error: element(s) not found
2) to 11): the same missing Brain section, or a button in it
12) a human seat › has no Brain section
    Error: page.waitForResponse: Test timeout of 15000ms exceeded. (nothing asks /api/v1/seats/boss/models)
12 failed
```

Green already, as guards: `model_list::a_local_server_lists_only_what_it_has`, `check_deps_widening::a_consent_built_elsewhere_is_a_finding`. `accounts` and `seat-sheet` specs still pass on the changed `web/e2e/server.ts` (22 passed).

Later the same day, builder: `web/src/sheet/ModelSection.test.tsx` was written before the web part and run before any of `models.ts`, `ModelPicker.tsx` or `ModelSection.tsx` existed (the Rust side and the generated types did exist by then). It failed on the missing module, so its single tests were never seen failing one by one; it is one test file for the three web files, not one each. In `web/`: `npx vitest run src/sheet/ModelSection.test.tsx`

```text
Error: Failed to resolve import "./ModelSection" from "src/sheet/ModelSection.test.tsx". Does the file exist?
  Plugin: vite:import-analysis
 Test Files  1 failed (1)
      Tests  no tests
```

### Rust checks

2026-12-25, builder. `cargo nextest run --no-fail-fast` on the seven crates: 3381 run, 3380 passed, 1 failed, 8 skipped, no rerun. The scans, `gen-types --check`, clippy and fmt are clean.

```text
FAIL am-app::model_desk an_untested_local_model_warns_a_seat_that_uses_tools
    panicked at crates/am-app/tests/model_desk.rs:535:5:
    assertion failed: !struggles(row(&plain, LMSTUDIO, LOADED))
```

Open: the test's seat `plain` is meant to use no capability, but its file does not name `folder_access`, which is on by default (AD-46), so it does use one and is warned. Neither the test nor the code was changed to make it pass. Settled by the launching agent the same day: the fixture was wrong, not the code. `plain` now switches Folder access off, so it is what the test's comment says; no assertion changed.

### Hook refusals

2026-12-25, builder. One read-only Bash call, a `sed` by address pattern on this plan with reads of `crates/am-config/src/lib.rs`, `crates/am-app/src/accounts/probe.rs` and `crates/am-store/src`, was refused:

```text
PreToolUse:Bash hook error: [command hook 1]: Blocked: the hook cannot tell whether this command makes a git commit: it runs the script /## Tasks & Acceptance/,$p, which the hook cannot find. Run git commit yourself, in plain form and alone, and run a script only when it is the main checkout's committed copy or names no git commit. Command refused.
```

The builder stopped and reported. The launching agent answered that the coordinator had passed on the owner's standing answer for hook misreads: repeat the same reads with the Read tool or as plain separate read-only commands, no new reads under that answer, and note it. The same four reads were then made that way.

2026-12-25, reviewer of pass 1. One read-only Bash call, greps with a `sed` by address pattern over the diff, was refused with the same words, naming the script `/^30[5-9]/,/^42/p`. It was not run again; some of its reads were made as separate plain `grep`, `sed -n` with line numbers and `cat` commands, which the owner's standing answer covers.

2026-12-25, launching agent, merging `origin/main`. Its first edits of the two conflicted source files were refused because this plan was still finished:

```text
PreToolUse:Edit hook error: [command hook 3]: Blocked: story 5.4 has no open plan in tickets/epic-org-seats-ui/tickets; write and approve the plan, then log the red run, before any src/ edit.
```

The plan was reopened (`status: in-review`), as AGENTS.md says to, and the same edits were made.

## Plan Change Log

- 2026-12-25, merge of `origin/main` (story 5.25, #283; docs, #280). Conflicts in `crates/am-app/src/config_edit.rs` and `serve.rs`. Kept both: 5.25's editor also names this Mac's Accounts file as changed outside, and the model desk shares that same one editor (`open_on_this_mac`), so a pick and a text edit still share Undo. The other files merged by git. The whole Verification list was run again on the merged source: nextest 3390 passed, 8 skipped; scans, clippy and fmt clean; 266 web unit tests; Playwright on Chrome, 35 passed. Nothing broke, so no new test or red run was needed.

## Review Triage Log

### 2026-12-25 — Review pass 1 (quick)
- verdicts: 7 findings — high 0, medium 3, low 4, false 0, maybe-false 0
- findings:
  - `[medium]` `[patch]` Undo of a pick that took a seat off a cloud Account is refused and then blocks every older Undo — true: naming the Account again widens, and the refused entry stayed on the stack. Patched: the refusal stays (no confirmation exists for an undo; adding one is the owner's question), the entry leaves the stack, and the words say to choose the model again on the sheet. Redo likewise.
  - `[medium]` `[patch]` A failed re-test turns ✓ back to ○ while the result says the chips stay as before — true. Epic 2's rule is that the latest probe decides (`am-domain/src/chips.rs`), so the chip is right and the sentence was wrong; the sheet's words changed. The contract's "a failed probe leaves chips as they were" holds for chips never tested.
  - `[low]` `[patch]` "May struggle with tool calls" stays on the seat after its model passed — true for a model known as `tools: false`. Patched in the desk only; `agentic run` keeps its warning.
  - `[low]` `[patch]` Two file chips share a React key — true, React logged it. Keyed by the chip's words.
  - `[low]` `[patch]` Starting a test from the keyboard drops the focus — the button was disabled while focused. It is now `aria-disabled` while the test runs.
  - `[medium]` `[patch]` A failed re-read is silent once the section has loaded — true: old facts stayed with no word. Its words and Try again now show above them.
  - `[low]` `[patch]` The test route does not check the account and model — true; it now shares the pick's check.

### 2026-12-25 — Review pass 2 (quick; mandatory, pass 1 patched mediums)
- verdicts: 6 findings — high 0, medium 1, low 5, false 0, maybe-false 0
- findings:
  - `[medium]` `[patch]` A second pick made while the first is finishing is dropped without a word — true, for as long as the re-read takes. Patched: the re-read no longer holds the next pick back, a pick during a save is refused in words, and a pick back to the old model is not skipped while the list is stale.
  - `[low]` `[patch]` A failed test shows its failure line twice — true. The sheet leaves out the lines its sentence repeats.
  - `[low]` `[patch]` The refused-Undo words cannot restore a removed first fallback when there were two — true. A fallback has its own words now, which say it replaces the first one there. The sheet still cannot insert a fallback: named in the PR body.
  - `[low]` `[patch]` A refused Undo drops older edits of the same file without saying so — true; said now, with where to find them.
  - `[low]` `[patch]` Refused picks carry advice written for text fields — true; a pick has its own.
  - `[low]` `[patch]` The list's height is a literal `50vh` — true; it is a multiple of a token now.

## Design Notes

**API** (camelCase JSON, am-api with ts-rs; every read and change UI class):

```text
GET  /api/v1/seats/{id}/models      -> 200 ModelPickerDto | 404 seat-not-found
POST /api/v1/seats/{id}/model       SetModelBody  -> 200 ModelSetDto | 202 ConfirmIssuedDto (preview.widenings)
POST /api/v1/seats/{id}/test-model  TestModelBody -> 200 ModelTestedDto | 409 test-refused, cost-changed, test-running

ModelPickerDto { seat, seatName, role, human, beforeSha256, current: ModelRowDto|null, currentLabel: string|null,
                 source: "seat"|"company-default"|null, fallback: FallbackDto[], warnings[], notes[],
                 review: string|null, groups: ModelGroupDto[] }
FallbackDto    { account, model, label }
ModelGroupDto  { account, label, onThisMac, words: string|null, typed, rows: ModelRowDto[] }
ModelRowDto    { account, model, recommended: string|null, cost, chips: ModelChipDto[], files: string|null,
                 warnings[], testCost: string|null, testBlocked: string|null }
ModelChipDto   { kind, words, mark: "known"|"tested", source }
ModelRefDto    { account, model }
SetModelBody   { slot: "model"|"fallback", choice: ModelRefDto|null, beforeSha256, confirmToken? }
ModelSetDto    { edited: EditedDto, review: string|null }
TestModelBody  { account, model, cost }
ModelTestedDto { passed, lines[], sentence, notes[] }
```

**Ports.** `am_server::ModelDesk` (builder `.model_desk(Arc<dyn ModelDesk>)`): `models(&self, seat: &str) -> BoxFuture<Result<Option<ModelPickerDto>, String>>`; `plan_set(&self, ask: &SetModelAsk) -> Result<SetModelPlan, EditRefusal>`, writing nothing; `set(&self, by: Actor, ask: SetModelAsk, consent: Option<WideningConsent>) -> Result<ModelSetDto, EditRefusal>`; `test(&self, by: Actor, ask: TestModelAsk) -> BoxFuture<Result<ModelTestedDto, TestRefusal>>`. `SetModelAsk { seat, slot: ModelSlot::{Model,Fallback}, choice: Option<ModelRefDto>, before_sha256 }`, `SetModelPlan { diff, words, widenings: Vec<Widening> }`, `TestModelAsk { seat, account, model, cost }`, `TestRefusal { kind: TestRefusalKind::{Refused,CostChanged,Running}, words }`. Only a Human actor sets or tests.

`am_app::model_desk::{desk, ModelDeskParts}` with `ModelDeskParts { places, root: PathBuf, store: Arc<Store>, secrets: Arc<dyn SecretStore>, egress: <type of CardParts.egress>, editor: Arc<config_edit::Editor> }`; `config_edit::open(root, store) -> Arc<Editor>`, and `editor()` returns the same as `Arc<dyn ConfigEditor>`.

**Chips.** Only facts that hold are drawn (a "no" or an unknown is not a chip). Sources: "Known from the shipped model list", "Known from models/capabilities.yaml", "Known from LM Studio's own list", "Tested on this Mac, 12 Nov 2026". A server's own word that a model reads images is not a file chip: the adapter would refuse the file. Cost is the row's own text.

**Cost of a test.** Local: "Free (local)". Cloud: the most the two calls can cost, from the same price, rate, counted input and output limit as the reservation, rounded up to 0.01: "Up to 0.04 EUR". It is a bound, not an estimate (epic: never a single-number estimate). No price or rate: `testBlocked` says why. The body repeats the words shown, so nobody pays a price they did not see.

**Typed model.** An OpenAI-compatible Account may have no known model. Its group has `typed: true`, and the picker then offers `Use "<filter text>"` there. The server takes 1 to 200 characters with no control character.

**After a cloud pick.** Runs refuse an Account whose destination is not recorded, and only Reload records it. `review` carries those words and the button "Review where its calls go…", which calls App's existing Reload confirmation. Whether the sheet's own confirmation should record the destination is the owner's question (PR body).

**"A new seat pre-fills the company default".** The add-seat popover is a later story; here a seat with no model shows the default, filled in and named.

**Test server answers.** An answer is `{status, body, type?}` or a list of `{has?, status, body, type?}`: the first whose `has` is in the request's body (or that has none) answers. `type` defaults to `application/json`. Seed project `model-seats` in `web/e2e/server.ts`: `sheet-seats` with a company default on `local-lmstudio`, Scout using one capability, and `models/capabilities.yaml` naming one vision model.

**Size.** Code about 1,900 lines, tests about 1,700.

## Auto Run Result

**Summary.** The seat sheet has a Brain section: one grouped Account › Model picker for Model and Fallback, and Test this model over the existing probe. Three UI-class routes wrap resolution, the config writer (with AD-15's two-call confirmation for a pick that widens) and the probe.

**Files.** `am-domain` routing and chips: list order, known rows, warnings. `am-app`: `model_desk.rs` (picker, pick, test), `accounts/probe.rs` split so the CLI and the sheet share it, `config_edit.rs` (a pick shares Undo), `routing.rs` (DR-278), `serve.rs` wiring. `am-api`: the DTOs. `am-server`: `models.rs` and its wiring. `xtask/src/deps.rs`: `models.rs` in `CONSENT_SITES` (needs the owner's yes). `web/src/sheet`: `models.ts`, `ModelPicker.tsx`, `ModelSection.tsx`, `models.css`; `SeatSheet.tsx` and `App.tsx` host them. Test server: `agentic-e2e.rs`, `web/e2e/server.ts`.

**Review.** Two quick passes, 13 findings: 13 patched (4 medium, 9 low), none rejected, two limits deferred. Follow-up review: not recommended; the second pass patched one medium and no high.

**Verification, on the final source.** nextest on the seven crates: 3388 passed, 8 skipped. The scans and `gen-types --check`, clippy and fmt: clean. Web: typecheck, 266 unit tests, licences and build pass. Playwright `model-picker seat-sheet accounts` on Chrome: 34 passed. No test was rerun after a failure without a change.

**Size.** Code about 2,950 lines and 84 generated; tests about 3,170 (the plan guessed 1,900 and 1,700).

**Residual risks.** Firefox and WebKit were not run here; CI runs them. A refusal while a local server is down uses the probe's words, which name a command-line command. A refused redo may drop later redo entries of the same file without saying so.

## Verification

**Commands** (each with `export CARGO_TARGET_DIR=~/cargo-target/s54;`):
- `cargo nextest run -p am-domain -p am-engine -p am-api -p am-app -p am-server -p am-e2e -p xtask` -- all pass
- `cargo xtask check-deps`, `check-forbid`, `denylist`, `fixed-hosts`, `seam-guard`, `runtime-paths`, `gen-types --check` -- clean
- `cargo clippy --all-targets -- -D warnings` and `cargo fmt --all -- --check` -- clean
- in `web/`: `npm run typecheck`, `npm test`, `npm run licences` -- pass
- `npm run build`, then `cargo build -p am-app --bin agentic` and `cargo build -p am-e2e --bin agentic-e2e --features e2e-server`, then `AM_E2E_CHANNEL=chrome npx playwright test model-picker seat-sheet accounts` -- pass

## Finishes

- finished 2026-12-25T10:45:05Z, source 7ac125b1a295
- finished 2026-12-25T12:49:26Z, source ece72e77fe97
