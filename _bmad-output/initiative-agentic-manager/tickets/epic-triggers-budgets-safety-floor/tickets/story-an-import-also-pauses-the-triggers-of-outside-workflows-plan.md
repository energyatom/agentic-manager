---
title: 'An import also pauses the triggers of outside workflows that run what it brings'
type: feature
ticket: '38'
created: '2026-12-17'
status: built
baseline_revision: '89d3597'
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
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-triggers-budgets-safety-floor/tickets/story-department-export-and-import-as-a-diff-part-b-plan.md'
warnings: []
deferred: []
source_seal: 2dd8f5d92a588d717ce30da68326b766b591de8c636258354e74035faa3da1b4
---

# Plan: story 4.38, the outside workflows an import also pauses (entry 38)

The owner's answer to PR 218's question 11 (2026-12-17): "a small story that also pauses active triggers of workflows whose hand-offs or fan-outs target an imported workflow, or that use an imported seat; must close before v0.1". Entry 38 exists so the ticket tool and the plan gate find this plan (branch `story/4-38`).

<intent-contract>

## Intent

Story 4.11b pauses, at import apply, every active schedule and event trigger of each workflow the import brings. A workflow outside the import still runs the imported content unattended when its own active trigger starts it and it reaches imported content. After this story the apply also pauses, as the person (`paused:owner`, resumed only by a person's command), every active schedule and event trigger of each outside workflow that:

- hands off to an imported workflow, directly or through a chain of hand-offs between outside workflows (A to B to imported C pauses A and B);
- runs an imported seat in one of its steps: a step's `seat:`, a fan-out step's `seats:` (a branch), or a hand-off's `review:` seat.

The plan names each such workflow and why, so the person reads the list before confirming: in the diff (a new section) and in the confirmation words (the workflow ids). The plan's fingerprint covers the list, so the confirm token is bound to what the person was shown.

## Boundaries & Constraints

Always:
- "Imported" is what 4.11b uses: every workflow file and every seat file the plan lists (`plan.files`), changed or not (PR 218 Q6).
- The reach is read from the project's config as it is before the apply (outside workflows are not written by the import). It is a fixpoint over the hand-off edges, so a cycle ends (a cycle is a validate error, so a project with one never reaches apply; the function is tested on a cyclic graph anyway).
- Only `active` rows are paused, through `am_engine::scheduler::pause_trigger` with the person as actor, as 4.11b does. A paused row stays as it is.
- The fingerprint changes only when the list is not empty, so an import with nothing outside to pause keeps 4.11b's fingerprint.

Never:
- Pause a workflow outside that set. In particular an outside workflow whose event trigger fires when an imported workflow completes is not paused: running it runs none of the imported content (the imported workflow's own triggers are paused by 4.11b). PR question.
- Change the UI, the API shapes, the store schema or any config file.

## I/O & Edge-Case Matrix

| Case | Project (one team) | Expected after apply |
|---|---|---|
| Direct hand-off | `passer` hands off to imported `landing` | `passer` paused, why names `landing` |
| Chain | `starter` hands off to `passer` | `starter` paused, why names `passer` |
| Fan-out branch | `fanned` fans out over `worker` and imported `brought` | `fanned` paused |
| Single step | `soloist` runs `brought` | `soloist` paused |
| Review seat | `reviewed`'s hand-off reviewed by `brought` | `reviewed` paused |
| Event after imported | `trailer` starts when `landing` completes | stays active |
| Untouched | `loner`, own seat, schedule | stays active |
| Cycle | graph with x to y to x, y to imported | ends; x and y listed |
| No outside | an import nothing outside reaches | no section, fingerprint as 4.11b |

## Estimate

About 200 lines of code (am-config reach and plan field 130, am-app pause, words and diff section 50) and about 450 lines of tests. No migration.

## Code Map

```text
am_config::department::OutsidePause { workflow: String, why: String }
ImportPlan.outside_paused: Vec<OutsidePause>               // sorted by workflow
am_config::department::outside_reach(
    uses: &BTreeMap<String, WorkflowUses>, imported_workflows: &BTreeSet<String>,
    imported_seats: &BTreeSet<String>) -> Vec<OutsidePause>
am_config::department::WorkflowUses { hand_offs: Vec<(String, String)>, seats: Vec<(String, String, SeatUse)> }
am_config::department::SeatUse { Step, Branch, Review }
ImportPlan::fingerprint: adds "o\0<workflow>\0<why>" lines when the list is not empty
am_app::import_apply: pause() pauses the imported and the outside workflows' active rows;
    words() names the outside workflows; print_plan gains the section
```

## Tasks & Acceptance

1. Tests first (red run below): am-config `import_outside.rs` (the reach on a cyclic graph, the plan's list on a written project, the fingerprint); trust `widening_import_outside.rs` (the apply pauses exactly those rows; the words and diff name them).
2. am-config: the reach, the plan field, the fingerprint.
3. am-app: the pause set, the words, the diff section.

## Questions for the PR (recommendation each)

Listed in the PR body.

## Verification

Targeted nextest of the new and touched test targets (am-config, am-app, the import trust tests), clippy `-D warnings`, fmt; the commit gate runs `just check`.

</intent-contract>

## Implementation Notes

### Red run

Before any source change, `CARGO_TARGET_DIR=~/cargo-target/sq11 cargo nextest run --no-fail-fast -p am-config --test import_outside -p am-e2e --test widening_import_outside` printed (one line per distinct error):

```text
error[E0432]: unresolved imports `am_config::department::OutsidePause`, `am_config::department::SeatUse`, `am_config::department::WorkflowUses`, `am_config::department::outside_reach`
error[E0609]: no field `outside_paused` on type `&ImportPlan`
error[E0609]: no field `outside_paused` on type `ImportPlan`
error: could not compile `am-config` (test "import_outside") due to 8 previous errors
```

The trust test alone (`cargo nextest run --no-fail-fast -p am-e2e --test widening_import_outside`), which compiles against today's API, fails on behaviour: the fixture project loads, the import records and call 1 answers, but the words name no outside workflow:

```text
        FAIL [   0.452s] (1/1) am-e2e::widening_import_outside the_apply_pauses_the_outside_workflows_that_reach_the_import_and_names_them_first
    thread 'the_apply_pauses_the_outside_workflows_that_reach_the_import_and_names_them_first' panicked at crates/am-e2e/tests/trust/widening_import_outside.rs:134:9:
    the words name wf-a: Applying this import writes 2 file(s) into the project exactly as imported and copies 0 seed file(s) into this Mac's runtime folder; it removes nothing. Every active schedule and event trigger of a workflow it brings is paused until you resume it, before anything is written: if the apply is then refused, they stay paused.
     Summary [   0.455s] 1 test run: 0 passed, 1 failed, 0 skipped
```

### Red run (PR 220 round 1)

The round 1 tests, before the fixes (the fixture gained a skill `checklist`, an MCP server `ledger` in `tools.yaml`, seats `skilled` and `tooled` and workflows `practiced` and `plugged`). `cargo nextest run --no-fail-fast -p am-config --test import_outside` and `-p am-app --lib reach_tests`:

```text
error[E0308]: mismatched types
error: could not compile `am-config` (test "import_outside") due to 2 previous errors
error[E0432]: unresolved import `super::grown`
error: could not compile `am-app` (lib test) due to 1 previous error
```

`cargo nextest run --no-fail-fast -p am-e2e --test widening_import_outside` (the server is `http` on 127.0.0.1: with a stdio one, `agentic import` refuses to read, as the owner-child rule says):

```text
        FAIL [   0.421s] (1/2) am-e2e::widening_import_outside an_imported_skill_pauses_the_workflow_whose_seat_attaches_it
    thread 'an_imported_skill_pauses_the_workflow_whose_seat_attaches_it' panicked at crates/am-e2e/tests/trust/widening_import_outside.rs:216:5:
    Applying this import writes 1 file(s) into the project exactly as imported and copies 0 seed file(s) into this Mac's runtime folder; it removes nothing. It brings instructions written outside this project: read them before applying. Every active schedule and event trigger of a workflow it brings is paused until you resume it, before anything is written: if the apply is then refused, they stay paused.
     Summary [   0.723s] 2 tests run: 1 passed, 1 failed, 0 skipped
```

### Red run (PR 220 round 2)

L3's test before the fix, `cargo nextest run --no-fail-fast -p am-e2e --test widening_import_outside`:

```text
        FAIL [   0.700s] (2/3) am-e2e::widening_import_outside an_apply_after_a_refused_one_lists_the_triggers_the_refused_one_paused
    thread 'an_apply_after_a_refused_one_lists_the_triggers_the_refused_one_paused' panicked at crates/am-e2e/tests/trust/widening_import_outside.rs:225:9:
    listed though paused by the refused attempt: []
     Summary [   0.820s] 3 tests run: 2 passed, 1 failed, 0 skipped
```

L1 has no test that can fail first: the window is between two calls of one function, and there is no hook to add a file or a trigger inside it.

### Red run (PR 220 verify-only check)

`cargo nextest run --no-fail-fast -p am-app --lib pause_tests` and `-p am-e2e --test widening_import_outside`, before the fixes:

```text
error[E0432]: unresolved import `super::pause_listed`
error: could not compile `am-app` (lib test) due to 1 previous error
        FAIL [   0.577s] (1/3) am-e2e::widening_import_outside the_apply_pauses_the_outside_workflows_that_reach_the_import_and_names_them_first
    thread 'the_apply_pauses_the_outside_workflows_that_reach_the_import_and_names_them_first' panicked at crates/am-e2e/tests/trust/widening_import_outside.rs:155:5:
    Applying this import writes 2 file(s) into the project exactly as imported and copies 0 seed file(s) into this Mac's runtime folder; it removes nothing. Every active schedule and event trigger of a workflow it brings is paused until you resume it, before anything is written: if the apply is then refused, they stay paused. The same goes for every active schedule and event trigger of 5 workflow(s) outside the import that run what it brings: fanned, passer, reviewed, soloist, starter; the diff says why for each.
     Summary [   0.777s] 3 tests run: 2 passed, 1 failed, 0 skipped
```

### What was built

- am-config `department.rs`: `OutsidePause`, `SeatUse`, `WorkflowUses::of`, `outside_reach` (a fixpoint over hand-off edges from the outside workflows); `ImportPlan.outside_paused`, computed in `plan_import` from the project's workflows as they are, with imported = every workflow and seat file the plan lists; the fingerprint adds one `o` line per entry (none when empty).
- am-app `import_apply.rs`: `pause` also takes the outside workflows' active rows; `words` names their ids (the project's own) and points to the diff for why. `department.rs` `print_plan`: a new section listing each with why (untrusted, as every diff section).
- Fixture `fixtures/projects/import-outside` (loaded with no error by `import_outside.rs`; not in `just validate`'s list, see the change log); tests `am-config/tests/import_outside.rs` and trust `widening_import_outside.rs`.
- Green: the new and touched targets (150 tests), clippy `-D warnings` on am-config, am-app and am-e2e, `cargo xtask denylist` and `register`.

## Plan Change Log

- 2026-12-17: the "no outside workflow" case first imported seat C, which workflow C runs, so the plan rightly named C, B and A and the test failed. The fixture gained `seat-spare`, which no workflow runs, and the case imports it. The test was wrong, not the code.
- 2026-12-17: `cargo xtask denylist` takes every hyphenated file stem under `fixtures/` as department vocabulary, so the fixture's first ids (`wf-a`, `seat-a` and the like, also used by unrelated tests in `crates/`) failed it. The fixture's seats and workflows were renamed to plain words with no hyphen (`worker`, `holder`, `brought`, `spare`; `starter`, `passer`, `landing`, `fanned`, `soloist`, `reviewed`, `trailer`, `loner`), as the `hand-offs` fixture does; the old files were removed with `rm` and the new ones written. The red run above was printed with the old ids.
- 2026-12-17: the first commit passed `just check` but the reference-transaction hook refused it: "ref gate: refused refs/heads/story/4-38 -> 9c925b2471e4: its justfile recipe validate differs from main's." The fixture's line in `just validate` was taken out (the justfile is as on main); the fixture is still loaded and checked for errors by `import_outside.rs`. Adding it to the recipe is left to a change the ref gate lets through.

## Review Triage Log

PR 220 round 1 (read-only review): no defect at medium or higher in the code; one medium scope gap and lows. Fixed in one commit:

1. **Imported skills (medium, scope).** A seat outside the import that attaches a skill the import brings (any file under `skills/<id>/`) is now a reached seat, so every workflow that runs it is paused and named, with the seat and the skill in its reason. `outside_reach` now takes `reached_seats: seat -> what it is, in words` in place of the imported seat set; `reached_seats` in `plan_import` builds it. Tests: `a_workflow_whose_seat_attaches_an_imported_skill_is_named` (am-config) and the trust test `an_imported_skill_pauses_the_workflow_whose_seat_attaches_it`.
2. **Reach re-checked after the pause (TOCTOU).** Right after `pause`, the applier plans again from the stored bytes. A workflow in the new reach that was not in the confirmed list refuses the apply (`Changed`), and nothing is written. The words say that the triggers the apply paused stay paused, and that applying again reads the new list. A refusal from that second plan also says the pauses stay. `grown` is unit-tested (`reach_tests`); the race itself has no hook to inject it.
3. **MCP servers.** An MCP server the import *adds* cannot reach an outside seat through a dangling `server/tool` reference: a seat naming a tool of a server `tools.yaml` does not declare is an `unknown tool` error (refs.rs, `RefKind::Tool`), so such a project does not load and never reaches apply. A server the import *replaces with other settings* does reach the outside seats that use its tools, so those seats are reached seats too (reason names the tool and the server). Test: `a_workflow_whose_seat_uses_a_replaced_mcp_server_is_named_and_an_added_one_names_none`. The fixture's server is `http` on 127.0.0.1, because with a stdio one `agentic import` refuses to read (owner-child rule).
PR 220 round 2 (read-only review): no medium or higher; lows, fixed in one commit:

- **L1, the window before the write.** The writer's lock is inside `ConfigWriter::apply_import` (am-config), and running a store pause there would need a new callback port from am-config into the store, a new abstraction. Instead the window is narrowed: the applier pauses (1), plans again and refuses on growth, pauses again with the new plan right before the write (2: a trigger added to a listed workflow since the first sweep), writes, then plans against the project as written and pauses once more (3: any trigger of a workflow that reaches the import as written, including a workflow or seat file that appeared just before the write). Residual: a trigger whose fire time falls inside the few milliseconds between sweep 2 and sweep 3 can start one run on the new content; a workflow that came to reach the import only between the re-check and the write is paused by sweep 3 but was not in the list the person confirmed (the response lists its trigger ids). No test can fail first here: there is no hook inside the window.
- **L3, listed triggers.** `pause` now returns every trigger of the listed workflows that is `paused:owner` once it ran, so an apply after a refused one lists the triggers the refused attempt paused. Trust test `an_apply_after_a_refused_one_lists_the_triggers_the_refused_one_paused` (red run above).
- **L2, other files not traced (owner question, not built).** Replaced table, schema, Source and dashboard files, and teams merged into `company.yaml`, are not traced to outside seats or workflows that read them. Recommendation: trace them in a follow-up story, and until then say in the confirm words that these are not traced.

PR 220 verify-only check of 5239eff: no medium or higher; two lows, fixed in one commit:

- **A trigger that leaves `active` before its pause.** The write's own config sync can pause a trigger between the read and `pause_trigger`, which then refuses it as not active, and the apply was refused after the files were written. `pause_listed` (the pause, as a free function over the rows read) now reads the row again on that refusal: `paused:owner` counts as paused and is listed; any other state still refuses. Unit tests `pause_tests`.
- **What `pausedSchedules` holds.** The smaller change was taken: the field's doc (am-api) and the confirm words now say the list holds every paused schedule and event trigger of the named workflows, including any paused before this apply (by an earlier attempt, by the owner, or new and not resumed yet). Tying each entry to an audit entry of this import would need the import id in the pause's audit note, a store change. Tested in the trust test's words.

4. **Follow-up: `ask_seat`.** When `ask_seat` gets its runtime, a step that asks an imported (or reached) seat must be added to `WorkflowUses` as a seat it runs. Recorded on `outside_reach`'s doc and in the PR body; not built here.

## Finishes
- finished 2026-12-17T17:42:47Z, source 5aecb9b13fd4
- finished 2026-12-17T18:34:35Z, source 857ad35a4805
- finished 2026-12-17T19:14:52Z, source a2f0b77e3c07
- finished 2026-12-17T19:57:00Z, source 2dd8f5d92a58
