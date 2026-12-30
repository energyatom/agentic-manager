---
title: 'Agent card: identity, capabilities, skills, knowledge and links'
type: 'feature'
ticket: '17'
created: '2026-12-30'
status: built
baseline_revision: '571f4c3f8178d234729e8fc99d77bdeb9c21271a'
route: 'full'
route_source: 'auto'
risk: 'high'
review: 'quick'
review_loop_iteration: 0
context:
  - '{project-root}/AGENTS.md'
  - '{project-root}/docs/owner-standing-rules.md'
source_seal: f7413ed6c48c884d4e43b174fdbc6191482f9349d62ea1ecdb88e2e9abc7c601
---

# Plan: story 5.17, the Agent card

<intent-contract>

## Intent

**Problem:** The seat sheet shows the instructions, the model, the tools and the budget. A seat's identity sits behind More, and its capabilities, linked folders, skills, reference files and saved links can only be changed by editing the file.

**Approach:** The sheet becomes the Agent card: ten sections in the ticket's order under a five-group jump row. Every new control sends one more kind of change through story 5.9's access desk, so the config writer alone decides what widens and the one two-step confirmation is used for all of it. A picked reference file and pasted links are written by two new UI-class routes.

## Boundaries & Constraints

**Always:** `is_widening` decides what is confirmed; the consent comes only from `take_widening`. Folder contents are counted by name only, through `GrantRoot` and `WorkspacePath`, never opened. Every name, path, title and URL shown is drawn as text.

**Never:** Relax the classifier, delete a user's file, add a dependency, a migration or a second permission path, name a seat or a source host in `crates/` or `web/src`, or edit the register, the ticket, the architecture or the UX files.

## I/O & Edge-Case Matrix

| # | Scenario | Expected | Test |
|---|----------|----------|------|
| 1 | The read of a seat | every capability in order, on or off, its provider when not built in; a file with no capabilities block has Folder access alone on | `access_desk.rs` |
| 2 | Linked folder, text model, fallback on | CSV text, PDF text layer, PNG and DOCX refused with the reason; nothing leaves this Mac | `access_desk.rs` |
| 3 | Link a folder on a cloud seat | confirmed; one sentence names the folder and the host; without consent nothing is written | `access_desk.rs` |
| 4 | Read & write on; off; unlink | confirmed; plain edit; plain edit that touches no file | `access_desk.rs` |
| 5 | Two folder changes in one list, one an unlink | both applied to the right folder | `access_desk.rs` |
| 6 | Link the home folder, an absolute path, the same path twice | refused in words, nothing written | `access_desk.rs` |
| 7 | Attach a skill that asks for a tool the seat lacks | `skills:` only; the chip is "not granted"; touch panel and grants as before when the seat has a skill already | `access_desk.rs` |
| 8 | Attach a seat's first skill | the classifier's widening (`read_skill_file`), so confirmed | `access_desk.rs` |
| 9 | Save a link; its host is not allowed | shown "not allowed"; Allow host is the existing host change | `access_desk.rs` |
| 10 | Add a reference file | copy in `knowledge/<seat>/`, owner-only; one History entry; the same file again is reused, another of that name is refused; a path as a name is refused | `access_desk.rs` |
| 11 | Remove a reference file | off the list, the copy stays | `access_desk.rs` |
| 12 | Paste links | one `links-<time>.txt` with the http(s) lines; hosts the seat may not reach are named; another seat's Source, no link or a non-link is refused | `access_desk.rs` |
| 13 | The two new routes | UI class, a person as actor, a body over the limit refused | `route_table.rs`, `model_routes.rs` |
| 14 | Role and tint edits | one entry each; a person's seat role is not changed here | `config_edit.rs` |
| 15 | The card | order, jump keys, collapsed sections, pending chip off, popovers | web unit tests, `agent-card.spec.ts` |
| 16 | DR-541 | the new lead; the words above one change; a line that gives nothing more | `AccessSection.test.tsx` |

</intent-contract>

## Code Map

- `crates/am-api/src/lib.rs` -- new `SeatChangeDto` kinds, the card's DTOs, two bodies.
- `crates/am-app/src/access_desk.rs`, `seat_card.rs` (new), `seat_files.rs` (new), `touch.rs`, `config_edit.rs` -- the desk.
- `crates/am-server/src/seat_access.rs`, `routes.rs`, `config_edit.rs` -- the routes.
- `web/src/sheet/{SeatSheet,AccessSection,Section,CapabilityChips,FolderPopover,SkillsSection,KnowledgeSection}.tsx`, `access.ts`, `edits.ts`, `card.css`.
- `web/e2e/agent-card.spec.ts`, `web/e2e/server.ts`.

## Tasks & Acceptance

- [x] Failing tests of the matrix, and the red run below.
- [x] am-api, am-app, am-server.
- [x] The web UI with its unit tests.
- [x] Verification and quick review.

## Design Notes

- **Ten chips.** The ticket says nine; the owner's DR-243 answer (2026-12-01) adds Write documents. The core's list is shown whole.
- **First skill.** AD-38 calls attach and detach ordinary edits. The built classifier counts a first skill as a widening, because it grants `read_skill_file`. The classifier is obeyed and not relaxed: a first skill is confirmed, a later one is not. OWNER DECISION in the PR.
- **Saving a link to a new host** is a widening in the built classifier (`LinkHostAdded`), so it is confirmed; allowing the host is a second, separate one. OWNER DECISION in the PR with the one above.
- **Remove of a reference file** always keeps the copy and says so. "Asks whether to delete the copy" deletes user data, which is the owner's to allow. OWNER DECISION in the PR.
- **Link folder** takes a typed path (`~/…` or project-relative), which `am-config`'s root policy judges; the server has no folder picker.
- **Search provider's host** is the host of the Account's own `base_url`; with none the Account is named. No compiled host is added.
- **Tasks** is a quiet line until epic 6 story 12. New skill and Import skill are story 9.16's.

## Implementation Notes

### Red run

2026-12-30, before any source edit, on `571f4c3` with only the tests written.

`cargo nextest run -p am-server --test route_table`:

```
        FAIL [   0.011s] (2/4) am-server::route_table the_table_holds_exactly_the_shipped_routes
    test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 3 filtered out; finished in 0.00s
    thread 'the_table_holds_exactly_the_shipped_routes' (62436430) panicked at crates/am-server/tests/route_table.rs:429:5:
    assertion `left == right` failed
     Summary [   0.141s] 4 tests run: 3 passed, 1 failed, 0 skipped
```

`cargo nextest run -p am-server --test model_routes --test route_table --test config_edit_routes`:

```
error[E0432]: unresolved imports `am_api::KeptFileDto`, `am_api::PastedLinksDto`, `am_api::SeatCardDto`
  --> crates/am-server/tests/model_routes.rs:41:5
error[E0407]: method `keep_file` is not a member of trait `AccessDesk`
error[E0407]: method `paste_links` is not a member of trait `AccessDesk`
error[E0560]: struct `SeatSheetDto` has no field named `tint`
error[E0560]: struct `SeatAccessDto` has no field named `card`
error: could not compile `am-server` (test "config_edit_routes") due to 1 previous error
error: could not compile `am-server` (test "model_routes") due to 4 previous errors
```

`cargo nextest run -p am-app --test access_desk --test config_edit`:

```
error[E0609]: no field `tint` on type `am_api::SeatSheetDto`
   --> crates/am-app/tests/config_edit.rs:243:37
error: could not compile `am-app` (test "config_edit") due to 1 previous error
error[E0599]: no variant named `LinkFolder` found for enum `SeatChangeDto`
   --> crates/am-app/tests/access_desk.rs:936:20
error[E0599]: no variant named `Skill` found for enum `SeatChangeDto`
error[E0609]: no field `card` on type `SeatAccessDto`
   --> crates/am-app/tests/access_desk.rs:994:34
error[E0599]: no method named `keep_file` found for struct `Arc<(dyn AccessDesk + 'static)>` in the current scope
    --> crates/am-app/tests/access_desk.rs:1312:10
```

The web unit tests lie under `web/src`, which the hook opens only once this section exists. They were written and run red next, before any other file there: see "Web red run".

### Web red run

Before any other file under `web/src` was touched. `npm test -- src/sheet/AccessSection.test.tsx src/sheet/SeatSheet.test.tsx`:

```
 FAIL  src/sheet/AccessSection.test.tsx > the access sections > keeps one choice of provider, and confirms everything by one token
 FAIL  src/sheet/AccessSection.test.tsx > the access sections > lists a change that gives nothing more beside one that does
TestingLibraryElementError: Unable to find an element with the text: /^Taken together, these changes give this seat more than it has now/.
 FAIL  src/sheet/AccessSection.test.tsx > the card > switches a capability off at once, and holds one switched on, drawn off
TestingLibraryElementError: Unable to find role="region" and name "Capabilities"
 FAIL  src/sheet/AccessSection.test.tsx > the card > attaches a skill by S, a filter and Return, and detaches with Delete
TestingLibraryElementError: Unable to find role="region" and name "Skills"
 FAIL  src/sheet/AccessSection.test.tsx > the card > gives every kind of change its own key
AssertionError: expected 6 to be 7 // Object.is equality
 FAIL  src/sheet/SeatSheet.test.tsx > the seat sheet's contents > jumps to a group by its button and by Alt and its number, and focuses its label
TestingLibraryElementError: Unable to find role="navigation" and name "Jump to"
 Test Files  2 failed (2)
      Tests  19 failed | 55 passed (74)
```

DR-541's test of the words above one change passes on the old code: those words were right and had no test. The browser spec `web/e2e/agent-card.spec.ts` needs a build and an environment prefix this session may not use, so CI runs it.

### Red run of the review's fixes

Before the fixes, with their tests written:

```
     × never swaps an open confirmation for another
     × keeps the focus in the panel when the row that had it goes away
     × offers no host to allow when that would open nothing, and says why
     × says what a link still needs
error[E0609]: no field `can_allow` on type `&SeatLinkDto`
    --> crates/am-app/tests/access_desk.rs:1301:46
```

### Red run in CI

The first browser run, on d916674 (804 passed, 8 failed: two tests in each of four browsers):

```
  1) [chromium] › e2e/agent-card.spec.ts:70:1 › the card's sections stand in order, with the chips in the first 600 px
    Expected: < 600
    Received:   741
  2) [chromium] › e2e/agent-card.spec.ts:235:1 › goal, backstory and tint are edits of the seat's file, each with Undo
    waiting for getByRole('treeitem', { name: /^D1-E1,/ }).locator('.avatar').first()
```

The unit test of the layout's fix, before it:

```
     × lists several warnings in one short list the keyboard reaches, and counts them
TestingLibraryElementError: Unable to find an accessible element with the role "group" and name "3 warnings"
```

### Red run of the second CI fixes

CI run 52706145252 on 2f0bd5f, Web UI: 6 failed, 806 passed. In Chromium the tint picked right after an Undo was not saved. The unit test for it, before the fix:

```
× makes a save asked for while the seat is read again on the file as it is now 16ms
AssertionError: expected { seat: 'alpha', field: 'tint', …(2) } to deeply equal { seat: 'alpha', field: 'tint', …(2) }
-   "beforeSha256": "b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2",
+   "beforeSha256": "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1",
Tests  1 failed | 43 passed (44)
```

## Plan Change Log

- After the second CI run: a save waits for a read of the seat that is under way, so an edit right after an Undo is made on the new hash. `seat-access.spec.ts` runs axe from the top of the sheet: adding a tool left the second line of chips half under the header that stays, which axe counts as small targets. `org-edit.spec.ts` waits for the words "Moved Scout" before ⌘Z: it undid as soon as the file changed, which may be before the page has its answer (inferred from one WebKit failure, not proven).

- After the first CI run: the header is one line, the tints stand on Identity's heading line (its note is shorter), "Also receives" is one line that scrolls, and two or more model warnings share a short list that scrolls, with their number beside "Brain". The sample shows three on a Mac without its Account and with no model server. The spec's avatar locator was wrong: cards are drawn beside the tree's items.

- Two desk tests asked for Read & write on a folder inside the project. AD-30 makes such a folder read-only, so the tests were corrected: writing is tried on a folder outside the project, and refused in words inside it.
- Model and Fallback stand side by side in Brain, and Name and Role on one line, to bring the chips within the first 600 px.
- More stays at the end of the card with Description alone; Name moved to Identity.
- The Browser spec's "two lines of chips at most" is loosened to four. EXPERIENCE.md asks for two lines of nine chips; ten named chips with an arrow each are wider than two lines of the sheet. For the UX file's owner to settle.
- Links say whether allowing their host would open them (`can_allow`, `cannot_open`).

## Review Triage Log

Round 1 (quick, a reviewer without the build's context), 16 findings, none a way past the confirmation:

- Fixed: the skill spec read a UI-class route by the command line's token; a second request could replace the open confirmation; focus fell to the page's body in five places; Allow was offered for a link it could not open; the 50-link limit was checked after the loop; hidden names were not counted in a folder; a path given as a reference file's name was looked up; the header kept an old name; the sticky foot could cover the focus; an empty link said nothing; a spec race.
- Left as lows for the register: a half-written copy blocks its name; a retry after a failed audit write has no entry; each arrow key in the tints is a save; Powers does nothing on a person's card.

Round 2 (the fixes alone), no way past the confirmation:

- Fixed: a refusal was cleared by the next request in the queue; the repeat guard dropped a change that was no repeat; the delayed tint save met Undo badly, so the delay was taken out again; the words for a link that cannot be opened; the empty-link message stayed.
- Left as a low: a request that waited in the queue clears another section's open token, so that confirmation is refused and has to be asked again.

## Verification

- `npm run typecheck` clean; `npm test`: 698 passed.
- `cargo nextest run` of am-api, am-config, am-tools, am-app, am-server and am-e2e before the review's fixes: 4034 passed, 6 skipped. am-tools, am-app and am-server run again after them; the commit's own `just check` runs everything.
- `just denylist fixed-hosts runtime-paths seam-guard gen-types-check` and `cargo xtask check-deps`: clean.
- Not verified in a real browser on this Mac: `just web-e2e` could not start, because the browsers installed are revision 1254 and Playwright here needs 1255 (no downloads). CI runs the specs.

## Auto Run Result

Built. Three owner decisions are named in the PR; each is built the cautious way.

## Finishes

- finished 2026-12-30T06:38:56Z, source 20718fef8fc1
- finished 2026-12-30T07:31:44Z, source f534c79e79e4
- finished 2026-12-30T08:47:19Z, source f7413ed6c48c
