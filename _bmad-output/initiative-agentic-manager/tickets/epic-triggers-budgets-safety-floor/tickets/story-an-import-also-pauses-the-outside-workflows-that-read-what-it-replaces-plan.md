---
title: 'An import also pauses the outside workflows that read the tables, schemas and Sources it replaces or run seats of the teams it merges'
type: feature
ticket: '40'
created: '2026-12-19'
status: built
baseline_revision: '22d257e'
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
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-triggers-budgets-safety-floor/tickets/story-an-import-also-pauses-the-triggers-of-outside-workflows-plan.md'
warnings: []
deferred: []
source_seal: 5e1e6b6dd3c0bdf872a86427e3a523a39fc65ff3884ebcacf494aa6da96448ab
---

# Plan: story 4.40, what else an import traces to outside workflows (entry 40)

The owner's answer to PR 220's question 4 (2026-12-18): "Q4 is a follow-up story, not must-close". PR 220's question 4 recommended tracing replaced table, schema, Source and dashboard files, and teams merged into `company.yaml`, to the outside seats and workflows that use them. Entry 40 exists so the ticket tool and the plan gate find this plan (branch `story/4-40`; ids 36 to 39 are taken on main and by PR 223).

<intent-contract>

## Intent

Story 4.38 pauses, at import apply, every active schedule and event trigger of each outside workflow that hands off to an imported workflow or runs an imported seat, a seat attaching an imported skill, or a seat using a replaced MCP server. After this story the same pause (as the person, `paused:owner`, resumed only by a person) also takes each outside workflow that:

- has a step that writes an imported table (`table:`; a rows hand-off carries the step's own table), validates its output against an imported schema (`output_schema:`), or reads an imported Source (`inputs: source:<id>`);
- runs a seat (step, branch or review, as 4.38) whose team owns or is granted an imported table, in the project's file or the imported one;
- runs a seat of a team the import merges into `company.yaml` with other settings, or is itself a workflow of that team;
- hands off to any of those, by 4.38's fixpoint.

A dashboard has no schedule or trigger, so nothing is paused for it; the dashboards the import brings, and outside dashboards with a card whose query names the `v_<table>` view of an imported table, are listed with why (`ImportPlan.dashboards_shown`), in the diff and in the words, and the fingerprint covers that list.

## Boundaries & Constraints

Always:
- The trace is computed from the configs `plan_import` already loads: the project as it is before the apply and the overlay after it. No new storage, no store change, no migration.
- "Imported" table, schema, Source and dashboard is every such file the plan lists, changed or not (as 4.38). A merged team is one whose entry in the overlay's `company.yaml` differs from the project's (an unchanged entry brings nothing; a new one has no outside seat, since a seat of an undeclared team fails validation).
- A table's readers are the teams that own it or are granted it in either version (the conservative union); a seat's capabilities are not consulted, because switching Tables on later goes through the widening confirmation, which does not pause anything.
- When the overlay's config cannot be read as a whole (no snapshot), the trace cannot be computed and the plan holds an error, so `can_apply` is false and the apply refuses on its existing path.
- Only `active` rows are paused, as the person, by 4.38's `pause_listed`.

Never:
- Pause a workflow outside the traced set, edit an outside workflow, resume anything, or pause a Source's own loads (none is scheduled by the scheduler yet; PR question).
- Change the UI, the API shapes, the store schema, an AD or the justfile.

## I/O & Edge-Case Matrix

| Case | Import | Expected |
|---|---|---|
| Table writer | `tables/tally.yaml` | `kept` (step writes `tally`, team `keep` owns it) paused |
| Granted team | same | `sided` (seat `sider`, team `side` granted `tally`) paused |
| Dashboard shows table | same | `board` listed, nothing paused for it |
| Schema | `schemas/shape.json` | `shaped` paused |
| Source | `sources/inbox.yaml` | `fed` paused |
| Merged team | `company.yaml` renaming team `side` | `sided` paused |
| Same team | `company.yaml` with `side` unchanged | nothing |
| Dashboard | `dashboards/board.yaml` | nothing paused, `board` listed |
| 4.38's import | `landing` + `brought` | 4.38's five, no dashboard |
| No snapshot | overlay unreadable as a whole | an error in the plan |

## Estimate

About 200 lines of code (am-config trace, plan field, fingerprint 140; am-app words and diff section 30) and about 400 lines of tests. Fixture +110. No migration.

## Code Map

```text
am_config::department::ShownDashboard { dashboard: String, why: String }
ImportPlan.dashboards_shown: Vec<ShownDashboard>              // sorted by dashboard
ImportPlan::fingerprint: adds "d\0<dashboard>\0<why>" lines when not empty
department.rs: fn traced(before, after: Option<&ConfigSnapshot>, listed) -> Result<Traced, String>
    Traced { seats: seat -> words (tables' teams, merged teams), workflows: workflow -> words
             (steps writing tables, schemas, Sources; workflows of merged teams), dashboards }
outside_reach keeps its signature; outside_reach_from(uses, imported, reached_seats, direct)
am_app::import_apply::words names the dashboards; department::print_plan gains a section
```

## Tasks & Acceptance

1. Tests first (red run below): am-config `tests/import_traced.rs`, trust `widening_import_traced.rs`, fixture `import-outside` extended (teams `keep` and `side`, seats `keeper` and `sider`, table `tally`, schema `shape`, Source `inbox`, dashboard `board`, workflows `kept`, `sided`, `shaped`, `fed`).
2. am-config: the trace, the plan field, the fingerprint, the hold error.
3. am-app: the words and the diff section.

## Verification

Targeted nextest of the new and touched targets, clippy `-D warnings`, fmt; the commit gate runs `just check`.

</intent-contract>

## Implementation Notes

### Red run

Before any source change, `CARGO_TARGET_DIR=~/cargo-target/sq11t cargo nextest run --no-fail-fast -p am-config --test import_traced --test import_outside -p am-e2e --test widening_import_traced` printed (one line per distinct error):

```text
error[E0609]: no field `dashboards_shown` on type `&ImportPlan`
error[E0609]: no field `dashboards_shown` on type `ImportPlan`
error: could not compile `am-config` (test "import_traced") due to 5 previous errors
```

The trust test, which compiles against today's API (`cargo nextest run --no-fail-fast -p am-config --test import_outside -p am-e2e --test widening_import_traced --test widening_import_outside`), fails on behaviour; the extended fixture keeps 4.38's eleven tests green:

```text
        FAIL [   1.240s] ( 9/12) am-e2e::widening_import_traced the_apply_pauses_the_outside_workflows_that_read_the_replaced_table_schema_and_source
    thread 'the_apply_pauses_the_outside_workflows_that_read_the_replaced_table_schema_and_source' (2802201) panicked at crates/am-e2e/tests/trust/widening_import_traced.rs:135:9:
    the words name fed: Applying this import writes 3 file(s) into the project exactly as imported and copies 0 seed file(s) into this Mac's runtime folder; it removes nothing. Every active schedule and event trigger of a workflow it brings is paused until you resume it, before anything is written: if the apply is then refused, they stay paused. The answer lists every paused schedule and event trigger of the workflows named here, including any paused before this apply.
     Summary [   1.612s] 12 tests run: 11 passed, 1 failed, 0 skipped
```

### What was built

- am-config `department.rs`: `ShownDashboard`, `ImportPlan.dashboards_shown`; private `Brought`, `Traced`, `traced` (the trace above, refused with no overlay snapshot) and `shows` (a card names `v_<table>` as a whole word, any case, a hyphen also read as an underscore); `outside_reach` keeps its signature and calls `outside_reach_from`, which takes the traced workflows as starting points after the seat and hand-off reasons; the traced seats join 4.38's reached seats (4.38's words win for a seat both reach); a refused trace is an error `Finding` on `company.yaml`, so `can_apply` is false and `planned` refuses (`Invalid`); the fingerprint adds one `d` line per dashboard (none when empty). Unit tests `trace_tests`.
- am-app: `words` names the dashboards after the outside workflows; `print_plan` gains the dashboards section (untrusted, as every diff section). The pause itself is 4.38's, unchanged: the traced workflows are in `outside_paused`.
- Tests: `am-config/tests/import_traced.rs` (7), trust `widening_import_traced.rs` (1), `trace_tests` (2). Green: those, 4.38's `import_outside` and `widening_import_outside`, `department_import`, `department_export`, `import_apply`, am-app lib (85 tests); clippy `--all-targets -D warnings` on am-config, am-app, am-e2e; fmt; `cargo xtask denylist`, `register`.

## Plan Change Log

- 2026-12-19: after the red run, the trust test's dashboard checks were tightened (`"board"` is inside the word "dashboard", so it proved nothing): the words must hold `show a table it brings: board;` and the diff `board: its card count shows the imported table tally`. The red run's failure was earlier (the words name no outside workflow), so it is unchanged.
- 2026-12-19: `trace_tests` (two unit tests in `department.rs`) were written with the code: the hold path has no input that reaches it through `plan_import` (an overlay without a snapshot also carries other errors), so it is tested on `traced` directly.
- The fixture's new folders are not in `just validate`'s list (a justfile change is refused by the ref gate for builders, as on PR 220); `import_traced.rs` and 4.38's `the_fixture_project_loads_with_no_error` load it and check it has no error.

## Review Triage Log

## Finishes

- finished 2026-12-18T22:57:28Z, source 5e1e6b6dd3c0
