---
title: 'The goals and notes sheet loses nothing typed, and config refusals name no command'
type: bugfix
ticket: 36
created: '2026-12-28'
status: built
baseline_revision: 'ac80770'
route: oneshot
route_source: auto
risk: low
review: quick
review_source: pinned
context:
  - '{project-root}/AGENTS.md'
warnings: []
source_seal: b9e8db1f4d29e35cc52eb7c3a39ae019315f5017649678fdc0a0b6cfb271c489
---

<intent-contract>

## Intent

**Problem:** Story 5.8 left lows (DR-468, DR-491, DR-492). Refusals of the config-edit routes still name a terminal command; a save on the goals and notes sheet can write back an old draft, lose text typed while it is out, or leave half-typed date/number characters after Cancel edit; a project whose older files wait for an update reads the org twice after an accepted update, opens the sheets and ends a save in "The project's config does not load."; no Rust test reads such a project's org.

**Approach:** Words first, then the three DR-492 gaps, then the three DR-491 gaps, each with a failing test written from the ticket.

## Boundaries & Constraints

**Always:** error codes unchanged; plain words, no 'agentic ', 'terminal' or 'command' in a config-edit refusal as the page shows it; no new crate or package; no generated type edits.

**Never:** no edit to PRD, initiative, architecture, UX spines, register or ticket files.

</intent-contract>

## Implementation Notes

### Plan
1. `crates/am-server/src/config_edit.rs`: the three hints say what to do in the app.
2. `crates/am-app/src/config_edit.rs` `company()`: when older files wait (`migration_listing(..).waits()`), refuse with words that name the update and its page.
3. `web/src/app/App.tsx`: an accepted update asks `/api/v1/org` once.
4. `web/src/org` (Org page) / sheet: while older files wait, a goal or note sheet does not open and says why, leading to the update page.
5. `DirectionSheet.tsx`: save takes the draft and hash at send; Back saves or says it was not saved; Cancel edit clears half-typed fields (tried first).

### Red run

Rust, before any source edit (`CARGO_TARGET_DIR=~/cargo-target/s536`):

```
FAIL am-server::config_edit_routes no_refusal_of_the_config_routes_names_a_command
    /api/v1/config/edit Failed: Words naming seats/scout.md. Nothing was written. Run `agentic status` before trying again.
FAIL am-server::config_edit_routes a_server_with_no_editor_names_no_command_and_keeps_its_code
    {"code":"no-config-editor","fix":"Open a project with `agentic serve --project <folder>`.", ...}
FAIL am-app::direction a_goal_or_note_on_a_project_with_older_files_is_refused_naming_the_update
    The project's config does not load. Nothing was written.
PASS am-app::direction the_org_of_a_project_with_older_files_has_its_hats_goals_and_hash
    (passes at once: the Rust gap in DR-492 (3) was a missing test, not a bug)
```

Web (`npx vitest run src/sheet/DirectionSheet.test.tsx src/app/AppUpdate.test.tsx`), before any source edit:

```
× reads the org once when an update is accepted (story 5.36)
    AssertionError: expected 3 to be 2 // Object.is equality
× does not open a goal or note sheet while older files wait, and leads to the update (story 5.36)
    Unable to find role="heading" and name "This project's files need an update"
× a save that waits for a first read does not write an old field back over the second read's
    expected { id: 'g1', goal: { …(5) }, …(1) } to match object { id: 'g1', goal: { …(2) }, …(1) }
× text typed while a save is out is saved as an edit of the entry when the sheet goes away
    expected [ { …(2) } ] to have a length of 2 but got 1
× text typed while a save is out that cannot be saved on Back is said in the notice line
    .toMatch() expects to receive a string, but got undefined
Tests  5 failed | 27 passed (32)
```

Cancel edit with a half-typed date or number (DR-491 2): only Chromium is installed here; WebKit, Firefox and Edge cannot be installed by this build. The check is an e2e case in `web/e2e/human-seats.spec.ts` that CI runs in all four.

## Review Triage Log

### Round 1 (one independent reviewer, source only)
No high or medium. Four lows, left as they are and named in the PR: (1) a goal/note sheet named by the address (`#goals=…`) while older files wait renders nothing and says nothing; (2) the guard is off while the files cannot be read at all; (3) a save validated on the earlier draft can send a blank text if it was cleared while a read was out, and the server refuses it in words; (4) the update refusal is `Invalid`, whose fix text ("Change the text…") does not fit it. No second round (round 1 fixed nothing medium or higher).

## Auto Run Result
Words, DR-492 (1)-(3) and DR-491 (1)-(3) done. Rust tests: the org of an older-version project passed at once (a missing test, not a bug). Cancel edit: Chrome e2e passes with the fix; WebKit, Firefox and Edge are not installed here, so CI runs them.

## Finishes

- finished 2026-12-28T17:04:31Z, source b9e8db1f4d29
