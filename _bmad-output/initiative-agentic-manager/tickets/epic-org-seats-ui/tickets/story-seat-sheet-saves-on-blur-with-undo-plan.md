---
title: 'Seat sheet saves on blur with Undo'
type: feature
ticket: 3
created: '2026-12-24'
status: built
baseline_revision: 'cbf4b38ff736cfa88ff13b54981b31894154560c'
after: [2, '1.8', '1.9']
route: full
route_source: auto
risk: high
review: ''
review_source: ''
lenses_ran: []
review_loop_iteration: 0
followup_review_recommended: false
context:
  - '{project-root}/AGENTS.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/ux-agentic-manager/DESIGN.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/ux-agentic-manager/EXPERIENCE.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/ux-agentic-manager/mockups/key-seat-sheet.html'
  - '{project-root}/_bmad-output/initiative-agentic-manager/ux-agentic-manager/mockups/key-states-keyboard.html'
  - '{project-root}/_bmad-output/initiative-agentic-manager/ux-agentic-manager/mockups/key-models-doctor-history.html'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-org-seats-ui/epic-org-seats-ui.md'
warnings:
  - oversized
  - 'The ticket is not hitl, but it changes what the owner sees: the PR stays unmerged with an owner-check note.'
  - 'Playwright WebKit, Firefox and Edge are not run on the builder''s Mac; they run in CI only.'
deferred: []
source_seal: 74ee300174d37adb52697259f3742b2804e3bd34287a811c8fa8fde6d53bac04
---

<intent-contract>

## Intent

**Problem:** The seat sheet does not exist (Return on a seat only sets `#seat=<id>`), nothing in the UI writes config, History has no screen, and an outside edit to a seat file is invisible until a run.

**Approach:** A side sheet over the Org chart whose fields save on blur or Return through one UI-class `config/edit` command (the config writer, History, an Undo toast, ⌘Z / ⇧⌘Z through server-held undo and redo stacks), Settings › History with Undo and Restore, and a toolbar banner for an outside edit (Reload, Show diff, unsaved edits kept as a conflict) or an invalid file (its file:line fix).

## Boundaries & Constraints

**Always:** Every write is the config writer's `apply_with_audit` as `Actor::Human` (owner) from a UI-class handler; the edit carries the file's sha256 the sheet was read at, so a file that changed since is refused as `config-changed`, never overwritten. Tokens only for colour and size; system font; no new dependency; UI talks only over `/api/v1` and the one socket; `web/src/api/generated` comes from `cargo xtask gen-types`. A widening is never made here: the editable fields (instructions, goal, backstory, description, name) widen nothing, and Undo/Restore that would widen are refused by the writer.

**Never:** Capabilities, model, tools, budget, skills (stories 4 to 10, 18); hats, CEO goal and guidance notes (not built, so "Also receives" lists only what exists); a new route for the sheet page itself beyond `/settings/history` (the sheet is `#seat=<id>` on the Org route); the CLI token reaching any write; a silent reload.

## I/O & Edge-Case Matrix

| Scenario | Input / State | Expected Output / Behavior | Error Handling |
|----------|--------------|---------------------------|----------------|
| Edit on blur | change Instructions, blur | file bytes change, History entry `You`, toast "Changed Instructions. Undo" for 6 s | none |
| Edit by Return | single-line field, Return | same as blur; multi-line: ⌘/Ctrl+Return | none |
| Unchanged | blur with the same text | nothing sent | none |
| ⌘Z / ⇧⌘Z | focus not in a field | last edit undone / redone (old bytes back, a new `undo` entry) | nothing to undo: said in words |
| Undo after outside edit | file changed on disk since | refused, `changed since this entry` | words, nothing written |
| Outside edit | seat file changed on disk | banner "seats/x.md changed outside the app." Reload · Show diff; writes by the app refused until Reload | edit refused 409, text kept as conflict |
| Reload | banner Reload | taken in (200) or the two-step confirmation (202) | refusal words |
| Invalid file | outside edit breaks a file | banner with each `file:line: message` and its fix | none |
| History | Settings › History | newest first, `You`/actor, diff, Undo on a file's latest entry, Restore on older | refusals in words |
| Esc | sheet open | closes, focus returns to the seat card | none |

</intent-contract>

## Code Map

- `crates/am-config/src/writer.rs` -- `ConfigWriter::apply_with_audit`, `undo`, `restore`; `account_edit.rs::outside_changes`; `session.rs::file_changes`. Read only.
- `crates/am-server/src/{import.rs,reload.rs,routes.rs,state.rs}` -- the applier-trait pattern, UI-class handlers and the builder this story copies.
- `crates/am-app/src/{import_apply.rs,org.rs,main.rs}` -- how an applier opens its writer over the store's History; main.rs wires it.
- `web/src/{app/App.tsx,app/Shell.tsx,app/routes.tsx,pages/OrgPage.tsx,confirm/confirm.ts}` -- shell, route table, the chart's `open`, the reload calls.

## Tasks & Acceptance

**Execution:**
- [ ] `crates/am-api/src/lib.rs` -- SeatSheetDto, ConfigEditBody, EditedDto, HistoryEntryDto, HistoryDto, UndoBody, RestoreBody, UndoneDto, OutsideDto -- the wire shapes (ts-rs exported)
- [ ] `crates/am-server/src/config_edit.rs`, `routes.rs`, `state.rs`, `lib.rs` -- `ConfigEditor` trait, six routes, `/settings/history` page route
- [ ] `crates/am-app/src/config_edit.rs`, `main.rs`, `lib.rs` -- the editor over the project's writer and History, undo/redo stacks, outside state
- [ ] `web/src/sheet/*`, `web/src/pages/HistoryPage.tsx`, `web/src/app/ConfigBanner.tsx`, `App.tsx`, `routes.tsx`, `Shell.tsx`, `OrgPage.tsx`, css -- the screens
- [ ] tests first: `crates/am-app/tests/config_edit.rs`, `crates/am-server/tests/config_edit_routes.rs`, `crates/am-server/tests/route_table.rs`, vitest suites, `web/e2e/seat-sheet.spec.ts`

**Acceptance Criteria:**
- Given the `valid` project, when Instructions is edited and blurred, then `seats/alpha.md` holds the new body, History has one `edit` entry by `You`, and ⌘Z brings the old bytes back.
- Given the seat file is edited outside the app, when the app next looks, then the banner appears; Show diff shows the change; Reload takes it in; an invalid edit shows file:line and its fix.
- Given the sheet is open, when Esc is pressed, then it closes and focus is on the seat card.

## Implementation Notes

### Red run

Written and run before any file under `crates/*/src`, `xtask/src` or `web/src` changed (the only edits so far: this plan, `crates/am-app/tests/config_edit.rs`, `crates/am-server/tests/config_edit_routes.rs`, `crates/am-server/tests/route_table.rs`, `web/e2e/seat-sheet.spec.ts`, `web/e2e/server.ts` (the `sheet-seats` project), `web/e2e/shell.spec.ts` (Settings is no longer disabled)). Hook refusal met once, on the first write of `web/src/sheet/edits.test.ts`: "Blocked: tests first (owner rule): the plan _bmad-output/initiative-agentic-manager/tickets/epic-org-seats-ui/tickets/story-seat-sheet-saves-on-blur-with-undo-plan.md has no red-run log section yet. Write the failing tests, run them, and log the red run under a heading such as '### Red run' before editing web/src/sheet/edits.test.ts." Cleared by running the Rust tests first and logging them here, not worked around.

`CARGO_TARGET_DIR=~/cargo-target/s53 cargo nextest run -p am-app --test config_edit`:

```
error[E0432]: unresolved import `am_app::config_edit`
  --> crates/am-app/tests/config_edit.rs:12:13
12 | use am_app::config_edit::editor;
   |             ^^^^^^^^^^^ could not find `config_edit` in `am_app`
error[E0432]: unresolved imports `am_server::ConfigEditor`, `am_server::EditRefusalKind`
  --> crates/am-app/tests/config_edit.rs:15:17
error: could not compile `am-app` (test "config_edit") due to 2 previous errors
```

`cargo nextest run -p am-server --test config_edit_routes --test route_table`:

```
error[E0432]: unresolved imports `am_api::EditedDto`, `am_api::HistoryDto`, `am_api::HistoryEntryDto`, `am_api::OutsideDto`, `am_api::SeatSheetDto`, `am_api::UndoneDto`
  --> crates/am-server/tests/config_edit_routes.rs:13:5
error[E0432]: unresolved imports `am_server::ConfigEditor`, `am_server::EditRefusal`, `am_server::EditRefusalKind`
  --> crates/am-server/tests/config_edit_routes.rs:17:15
error: could not compile `am-server` (test "config_edit_routes") due to 2 previous errors; 1 warning emitted
```

`cd web && npx vitest run` (after `npm ci` from the existing lockfile; the web tests were written after the Rust red run above was logged, which is what the hook asked for; no file under `web/src` other than the test files and the older `App.test.tsx` rewrites had changed):

```
 FAIL  src/app/ConfigBanner.test.tsx [ src/app/ConfigBanner.test.tsx ]
Error: Failed to resolve import "./ConfigBanner" from "src/app/ConfigBanner.test.tsx". Does the file exist?
 FAIL  src/pages/HistoryPage.test.tsx / src/sheet/SeatSheet.test.tsx / src/sheet/UndoToast.test.tsx / src/sheet/edits.test.ts
Error: Failed to resolve import "../sheet/edits" (or "./edits"). Does the file exist?
 FAIL  src/app/App.test.tsx > the app shell > asks for the pairing code when there is no launch code, then signs in
AssertionError: expected [ '/api/v1/budgets', …(4) ] to deeply equal [ '/api/v1/budgets', …(5) ]
 FAIL  src/app/App.test.tsx > the app shell > draws each page that is not built yet as visibly disabled ...
TypeError: Cannot read properties of null (reading 'textContent')   (Settings is not a link yet)
 FAIL  src/app/AppSheet.test.tsx > the sheet in the app > opens over the Org route for #seat=<id> and Esc closes it ...
TestingLibraryElementError: Unable to find role="dialog" and name "Alpha seat sheet"
 FAIL  src/app/AppSheet.test.tsx > the banner in the app > shows when the server says a file changed outside ...
TestingLibraryElementError: Unable to find role="region" and name "Config changed on disk"
 FAIL  src/app/AppSheet.test.tsx > Settings › History > is a link in the sidebar and a route that lists History
 FAIL  src/confirm/reloadOutside.test.ts > the banner's Reload > (4 tests)
TypeError: reloadOutside is not a function
 Test Files  8 failed | 12 passed (20)
      Tests  13 failed | 137 passed (150)
```

Second hook refusal met: `Blocked: this command sets PATH, which makes git run a program or read other config, so the hook cannot tell whether it commits. Command refused.` (a `PATH=... npx vitest run` command); re-run without setting PATH, not worked around.

`web/e2e/seat-sheet.spec.ts`: not run before the build: claimed, never observed.

## Plan Change Log

## Review Triage Log

Round 1 (self-review of the whole diff; no medium or higher finding, so no round 2):
- Paths and fields: a seat id is checked as a plain file name and `field` is a fixed list; nothing else reaches the writer (ok).
- Writes: all four are UI class and the handler supplies the owner; the writer still refuses an agent, a secret-looking value and any widening (an undo or restore that widens is refused in words) (ok).
- Text: every string from the files (diff, instructions, conflict text) is drawn as text; the diffs sit in the untrusted well (ok).
- Low, kept: `outside()` reads the whole History (with bytes) every 4 s; fine at this size, note for a later story if History grows.
- Low, kept: a conflict's text is dropped after Reload (it stays visible in Show diff until then).
- Deviations for the owner: D5 polling, D6 Memory notes and More, D7 shortcuts, and "You" instead of "You (Owner)" in History.
- Found by running it: the e2e project needed `folder_access` off on its seats, else the first-load hold made every Reload a two-step confirmation; opening a project writes its own `company.yaml` entry, so tests count only the seat file's entries.

## Verification Results

- `cd web && npx vitest run`: 20 files, 197 tests pass. `npx tsc --noEmit`: clean.
- `cargo nextest run -p am-api -p am-server -p am-app -p am-config -p xtask`: 1896 pass, 3 skipped. `cargo clippy --workspace --all-targets -- -D warnings`: clean.
- `AM_E2E_CHANNEL=chrome npx playwright test` (all 35 specs, built UI and a real `agentic serve`): pass, including axe in light and dark.
- `just gen-types-check check-deps check-forbid denylist runtime-paths fixed-hosts seam-guard register validate`: pass.

## Design Notes

- D1 The sheet reads `GET /api/v1/seats/{id}` (CLI class read): name, role, team, goal, backstory, description, instructions, file, sha256, what it also receives, owned drop sources. A drop folder's counts come from the existing `/api/v1/sources/{id}/status`.
- D2 One write route, `POST /api/v1/config/edit {seat, field, value, beforeSha256}` (UI class). Fields: `instructions` (the Markdown body), `goal`, `backstory`, `description`, `name`; an empty optional value removes the key.
- D3 Undo and redo are server stacks (memory, per run of the server): an edit/restore pushes its entry and clears redo; `POST /config/undo {}` pops and writes the `undo` entry, `POST /config/redo {}` undoes that undo entry. `undo {entryId}` and `restore {entryId}` are History's buttons.
- D4 Actor words: the owner's own hat reads "You"; any other actor reads as `Actor::describe`.
- D5 Outside edits: no server push exists, so the page asks `GET /api/v1/config/outside` every 4 s and when the window regains focus. `changed` names each file and carries a diff since the app's last write (untrusted text); `invalid` lists each error with its file, line and fix.
- D6 Sheet honesty: the schema has no memory notes and no temperature / token / output-schema fields (those belong to workflow steps), so Memory notes says in one sentence that none exist yet and More holds Goal, Backstory and Description. Reported to the owner.
- D7 ⌘Z / ⇧⌘Z act only when focus is not in a text field (a field keeps its own text undo).

## Verification

**Commands:**
- `cd web && npx vitest run` -- all pass
- `cargo nextest run -p am-app --test config_edit -p am-server --test config_edit_routes --test route_table` -- pass
- `cd web && npx playwright test e2e/seat-sheet.spec.ts` (installed Chrome, AM_E2E_CHANNEL=chrome) -- pass

**Manual checks (if no CLI):**
- Owner check in the PR body.

## Finishes

- finished 2026-12-23T20:23:34Z, source 74ee300174d3
