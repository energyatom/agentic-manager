---
title: 'Add, move and remove seats and teams'
type: 'feature'
ticket: '10'
created: '2026-12-30'
status: built
baseline_revision: '7d803f93b99a8cc60614fed8a0aea4ece15459b2'
route: 'full'
route_source: 'auto'
risk: 'high'
review: 'quick'
review_loop_iteration: 0
context:
  - '{project-root}/AGENTS.md'
  - '{project-root}/docs/owner-standing-rules.md'
source_seal: db2d1c7f7f20911fd5d147e13a505ec74986eba87add4ba0249f4119ffc1f37d
---

# Plan: story 5.10, add, move and remove seats and teams

<intent-contract>

## Intent

**Problem:** The org chart only shows. A seat or a team is added, moved or removed by editing files by hand, and the writer refuses to undo a create.

**Approach:** One UI-class route takes one typed change (create, duplicate, move or remove a seat; add or remove a team), writes it as one config edit through the config writer, and asks for the two-step confirmation when it widens. Undo and redo use the same confirmation. The chart gets the add-seat popover, a card menu, drag and keys.

**Owner answers (2026-12-30, DR-545, binding):** Q1 the app may delete `seats/<id>.md` for Remove and for Undo of Create or Duplicate, only when the person does it, only if the file is unchanged since, its content kept in History. Q2 an Undo that widens opens the two-step confirmation. Q3 a move to another team, Duplicate, and Create with a picked cloud Account need the confirmation; Create from a shipped role template on the default model needs none.

## Boundaries & Constraints

**Always:** Deletion is one writer command with an explicit `Actor`, a person's, committed with its audit entry (`config.removed`); it names `seats/<id>.md` and nothing else. A change that leaves the project with a new error is refused and writes nothing. The consent comes only from `take_widening`. Names and diffs are untrusted text.

**Never:** Delete any other file, delete over an outside change, preselect a model of a cloud Account (RULE-20), loosen the `CONSENT_SITES` check, add a dependency, or edit the register, ticket, architecture or UX files.

## I/O & Edge-Case Matrix

| # | Scenario | Expected | Test |
|---|----------|----------|------|
| 1 | Create from a role, default model | file holds the role's instructions, goal, backstory, capabilities, tools, budget; no `model`; no confirmation | `org_desk.rs`, e2e |
| 2 | Create with a cloud Account picked | the plan widens; refused without the consent | `org_desk.rs` |
| 3 | Same name twice | the second id gets `-2`; no file is replaced | `org_desk.rs` |
| 4 | Duplicate | always confirmed, also when it widens nothing | `org_desk.rs`, `model_routes.rs` |
| 5 | Move in the team; to another team | written at once; confirmed. A Head keeps its team. Under itself or its own reports: refused | `org_desk.rs` |
| 6 | Remove, unused, unchanged | file gone, History keeps the bytes, audit `config.removed` | `seat_removal.rs`, `org_desk.rs` |
| 7 | Remove when the file changed, by an agent, of another file, of a secret-holding file | refused, file as it was | `seat_removal.rs` |
| 8 | Remove a seat a step, seat or hat names | the dialog asks first and lists the uses; the write is refused until they are gone | `org_desk.rs`, e2e |
| 9 | Undo of a create; of a removal | file deleted if unchanged; file back byte for byte, confirmed when it widens | `seat_removal.rs`, `org_desk.rs` |
| 10 | Crash before or after the unlink | reconcile drops or completes the entry | `seat_removal.rs` |
| 11 | Undo or redo that widens, over the route | 202 with the sentences; call 2 writes; a used or other token is 403 | `model_routes.rs` |
| 12 | Team added; empty team removed; team with seats | one edit of `company.yaml`; refused with the count | `org_desk.rs`, e2e |
| 13 | N, name, ↓, Return; the same by mouse; drag and ⌥↓; ⌘Z | as the ticket's verify line | `org-edit.spec.ts` |

</intent-contract>

## Code Map

- `crates/am-config/src/writer/seats.rs` (new) -- new seat, copy, removal, and the two sides of Undo that place or delete a seat file.
- `crates/am-config/src/writer.rs`, `writer/guard.rs` -- Undo routes to them; reconcile reads an empty `after` as "file absent".
- `crates/am-store/src/config_history.rs` -- a seat's removal is audited `config.removed`.
- `crates/am-app/src/org_desk.rs` (new), `config_edit.rs`, `model_desk.rs` -- the desk; the Undo plan; a role's models.
- `crates/am-server/src/{org_change.rs (new), two_step.rs (new), config_edit.rs, routes.rs, state.rs}` -- the routes and the shared two-step call.
- `crates/am-api/src/lib.rs` -- DTOs, then `cargo xtask gen-types`.
- `web/src/org/{AddSeat,CardMenu,OrgEditor}.tsx`, `org/change.ts`, `pages/OrgPage.tsx`, `sheet/edits.ts`, `pages/HistoryPage.tsx`, `app/App.tsx`.

## Tasks & Acceptance

- [x] Failing tests of the matrix, and the red run below.
- [x] am-config, am-store, am-api, am-app, am-server.
- [x] The web UI with its unit tests.
- [x] Verification and quick review, two rounds.

## Design Notes

- **Remove of a used seat.** "Each change is one config edit" and the writer refuses an edit that adds an error, so a seat that a step names cannot go alone. The dialog asks first, names each use, and offers Remove only when there is none.
- **Under whom.** Moving under a seat takes that seat's team, except a Head, who keeps the team it heads. ⌥↓ puts a seat under the one to its left (or right when it is first); ⌥↑ puts it under its manager's manager.
- **Model.** The popover shows the company default, else the template's own local model. What it shows is what is written. A Recommended model is only marked in the picker; nothing of a cloud Account is preselected (RULE-20).
- **Coordinator.** Create writes the seat file only, as one edit; the template's learning workflow is not added.
- **Redo of an undone create** needs the confirmation: the bytes come from History, not from the shipped template.

## Implementation Notes

### Red run

2026-12-30, before any source edit, on `7d803f9` with only the tests written.

`cargo nextest run -p am-store --test config_history`:

```
        FAIL [   0.752s] ( 5/15) am-store::config_history config_history_audits_a_seat_removal_as_config_removed
    thread 'config_history_audits_a_seat_removal_as_config_removed' (57951369) panicked at crates/am-store/tests/config_history.rs:529:5:
    assertion `left == right` failed
      left: String("config.migrated")
     right: "config.removed"
     Summary [   1.076s] 15 tests run: 14 passed, 1 failed, 0 skipped
```

`cargo nextest run -p am-config --test seat_removal`:

```
error[E0599]: no method named `check_undo` found for struct `ConfigWriter` in the current scope
   --> crates/am-config/tests/seat_removal.rs:222:34
error[E0599]: no method named `remove_seat` found for struct `ConfigWriter` in the current scope
   --> crates/am-config/tests/seat_removal.rs:251:10
error[E0599]: no method named `check_new_seat` found for struct `ConfigWriter` in the current scope
   --> crates/am-config/tests/seat_removal.rs:267:27
error: could not compile `am-config` (test "seat_removal") due to 21 previous errors
```

`cargo nextest run -p am-server --test model_routes --test route_table --test config_edit_routes`:

```
error[E0432]: unresolved imports `am_server::OrgDesk`, `am_server::OrgPlan`, `am_server::UndoPlan`
error[E0407]: method `plan_undo` is not a member of trait `ConfigEditor`
error: could not compile `am-server` (test "model_routes") due to 5 previous errors
error: could not compile `am-server` (test "config_edit_routes") due to 3 previous errors
```

`cargo nextest run -p am-app --test org_desk --test model_desk --test access_desk`:

```
error[E0432]: unresolved import `am_app::org_desk`
error: could not compile `am-app` (test "org_desk") due to 3 previous errors
error[E0599]: no method named `plan_undo` found for struct `Arc<Editor>` in the current scope
error: could not compile `am-app` (test "access_desk") due to 2 previous errors
error: could not compile `am-app` (test "model_desk") due to 2 previous errors
```

`npx vitest run src/sheet/edits.test.ts src/org/moves.test.ts`:

```
 FAIL  src/org/moves.test.ts [ src/org/moves.test.ts ]
Error: Cannot find module './moves' imported from web/src/org/moves.test.ts
 FAIL  src/sheet/edits.test.ts > the edit session > an undo that widens waits for the person, and is done with the token
 FAIL  src/sheet/edits.test.ts > the edit session > keeping current access ends it with nothing sent or said
      Tests  2 failed | 11 passed (13)
```

`AM_E2E_CHANNEL=chrome npx playwright test org-edit` (the installed Chrome; this Mac has no browser of the pinned Playwright):

```
  ✘  1 [local-chrome] › e2e/org-edit.spec.ts:55:1 › three keystrokes after N make a Researcher with all the role brings, no confirmation, and ⌘Z takes it back (6.2s)
    Locator: getByRole('dialog', { name: 'Add a seat under Lead' }).getByRole('textbox', { name: 'Name' })
    Error: element(s) not found
  7 failed
```

### Tests corrected after the red run

Three tests were wrong about their own fixtures, not about the behaviour; no expectation was loosened.

- `org_desk.rs`: a seat that says nothing of folder access has it by default, so a copy or an undone removal of it widens. Plain and Deep now switch it off.
- `model_desk.rs`: the undo test lost its older edit of the same seat when it was rewritten; it is back.
- `org-edit.spec.ts`: the sheet keeps Name under More; a right-click lands near a card's top, because the middle of an open team is one of its seats.

### Red run of the verify-only review's fixes (second commit)

```
        FAIL [   1.280s] ( 8/33) am-app::org_desk a_seat_an_import_brought_has_no_undo
    panicked at crates/am-app/tests/org_desk.rs:557:5:
    HistoryEntryDto { ..., seq: 4, who: "You", file: "seats/brought.md", kind: "undo", ... }
        FAIL [   0.479s] (15/33) am-config::seat_removal a_file_left_aside_by_a_crash_is_put_back
    panicked at crates/am-config/tests/seat_removal.rs:171:55:
    called `Result::unwrap()` on an `Err` value: Os { code: 2, kind: NotFound, message: "No such file or directory" }
        FAIL [   0.574s] (20/33) am-config::seat_removal a_save_after_the_last_check_is_put_back
    panicked at crates/am-config/tests/seat_removal.rs:149:10:
    called `Result::unwrap_err()` on an `Ok` value: HistoryEntry { ..., file: "seats/spare.md", kind: Removal, ... }
     Summary [   2.901s] 33 tests run: 30 passed, 3 failed, 0 skipped
```

The test-only hook `before_removal` was added to the writer before this run, so that the test can save in that gap. No red could be shown for L3 (`a_move_of_a_path_is_refused`): a path was already refused in the same words, only after the file was read. Nor for L4: the three axe checks passed at once.

### Red run of the put-back fix (third commit)

`cargo nextest run -p am-config --test seat_removal`, with only the test and its hook `before_put_back` added:

```
        FAIL [   1.052s] (14/16) am-config::seat_removal a_put_back_without_hard_links_never_replaces_a_file
    thread 'a_put_back_without_hard_links_never_replaces_a_file' (60795172) panicked at crates/am-config/tests/seat_removal.rs:188:13:
    assertion `left == right` failed: the newer save stands
      left: "---\nschema_version: 2\nname: Spare\n[...]---\nMy own words.\n"
     right: "---\nschema_version: 2\nname: Spare\n[...]---\nNewer words.\n"
     Summary [   1.226s] 16 tests run: 15 passed, 1 failed, 0 skipped
```

### Red run of the copy's removal (fourth commit)

`cargo nextest run -p am-config --test seat_removal`, with only the tests changed and the report's field `left_aside` added, always empty:

```
        FAIL [   0.808s] ( 4/16) am-config::seat_removal a_file_left_aside_by_a_crash_is_put_back
    thread 'a_file_left_aside_by_a_crash_is_put_back' (61339388) panicked at crates/am-config/tests/seat_removal.rs:219:5:
    assertion `left == right` failed: []
      left: 0
     right: 1
        FAIL [   0.894s] ( 6/16) am-config::seat_removal a_put_back_without_hard_links_writes_nothing_and_names_the_file_aside
    thread 'a_put_back_without_hard_links_writes_nothing_and_names_the_file_aside' (61339403) panicked at crates/am-config/tests/seat_removal.rs:187:9:
    assertion `left == right` failed: refused: seats/spare.md changed on disk outside the app; Reload (or undo that change) first, then try again
      left: Some("---\nschema_version: 2\nname: Spare\n[...]---\nMy own words.\n")
     right: None
     Summary [   1.391s] 16 tests run: 14 passed, 2 failed, 0 skipped
```

The put-back test expects another outcome than in the third commit when nothing was saved in between: the file stays aside instead of going back, as decided. The check in `serve_project.rs` was written after the fix and has no red.

## Plan Change Log

- 2026-12-30: the UI's files are `web/src/org/{OrgDialogs,useOrgEditor}.tsx` and `org/moves.ts`, not the four the Code Map names.
- 2026-12-30: a move or copy that widens lists the widenings' own sentences only; the plain sentence is there when nothing widens (it said the same thing twice).
- 2026-12-30: keys pressed in the add-seat popover before the roles were read (↑, ↓, Return) are kept, so three quick keystrokes make the right seat.

## Review Triage Log

Round 1 (2026-12-30, one context-free reviewer; no high):

| # | Severity | Finding | Decision |
|---|---|---|---|
| 1 | medium | Undo also deleted seats an import brought | fixed: the Undo of a create needs an entry this session wrote; Remove takes the others. So a seat added before a restart is removed, not undone (named in the PR) |
| 2 | medium | a used seat is refused, not asked and then removed | kept (Design Notes); a question in the PR |
| 3 | low | an Undo that sets `cleanup: delete` asked for a yes it could not use | fixed: refused, leading to Reload |
| 4 | low | a widening Undo kept back stays the next one | kept: Q2 asks for the dialog, and skipping it unseen would undo another edit than the one asked; named in the PR |
| 5 | low | the dialog said "widens" of a copy that widens nothing; the popover promised no confirmation with a picked model | fixed |
| 6 | low | removing a Head left seats without a manager unsaid | fixed: the dialog says it |
| 7 | low | a removed team's id was used again | fixed |
| 8 | low | an unconfirmed undo did not name the planned entry | fixed for undo; a redo stack is cleared by any edit, and the writer still judges the redo |
| 9 | low | the template's own model is shown whether or not its server runs | kept: it is local; the seat sheet and the picker say the state; named in the PR |
| 10 | low | no trust test | added `widening_org_change.rs` |

The tests for 1, 3 and 7 failed before the fixes.

Round 2 (2026-12-30, the same reviewer, the fixes only): two low findings, both fixed. The Undo's guard refuses when History cannot be read; an earlier team id is also found in a `{ id: … }` form and before a comment.

Verify-only review of abf4a09 (the coordinator's; no high, no medium, five low):

| # | Finding | Decision |
|---|---|---|
| L1 | a save between a removal's last read and the unlink was lost | fixed: the file is taken aside, compared, then deleted or put back; one a crash left aside is put back at the next start. A program that still holds the file open and writes after the comparison is not seen |
| L2 | after a restart, the Undo of the Undo of a removal deleted the seat | fixed: refused like the Undo of a create |
| L3 | a move read the file its raw id names before checking the id | fixed |
| L4 | no axe check of the card's menu, Move to… and Remove | added |
| L5 | a Coordinator is created without `learning.yaml` | to Sofia |

Verify-only review of f26c2c2 (the coordinator's; three low). On a volume without hard links, putting a file back could replace one saved in between: fixed, the file is copied into one made new (`create_new`), and stays aside when the name is taken. One gap is left there: a program that writes into the new file in place during the copy itself. To the register: a crash between the hard link and the removal of the name aside; the crash tests' fail point.

Verify-only review of 48cb05b (the coordinator's; one medium, lows). The copy could leave a truncated file under the seat's name: the copy is gone, a file goes back by a hard link alone, or stays aside whole and is named, with what to do (decided by the coordinator). A put-back that fails is no longer dropped in silence: the refusal says it, or the lines printed when the project is opened. To the register: the folder is not synced after a put-back.

## Verification

- `cargo nextest run -p am-config -p am-store -p am-app -p am-server`, `cargo xtask check-deps`, `cargo xtask gen-types` (no diff)
- `npm test`, `npm run build`, `npx playwright test org-edit org seat-sheet seat-access --project chromium`
- `just check` in the pre-commit gate

## Finishes

- finished 2026-12-29T23:27:29Z, source 0daf1d38477e
- finished 2026-12-29T23:59:13Z, source 12e9e76e8901
- finished 2026-12-30T03:06:44Z, source 1d4d3621fdea
- finished 2026-12-30T03:34:32Z, source db2d1c7f7f20
