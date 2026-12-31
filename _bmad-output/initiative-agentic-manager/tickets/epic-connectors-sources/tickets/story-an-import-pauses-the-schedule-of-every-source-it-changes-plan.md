---
title: 'An import pauses the schedule of every Source it changes'
type: bugfix
ticket: 27
created: '2026-12-31'
status: built
baseline_revision: '641e522'
route: oneshot
route_source: auto
risk: high
review: quick
review_source: pinned
lenses_ran: []
review_loop_iteration: 0
context: []
source_seal: 9ba8632b30578782a1fb034ef7e2a1f3140d6b6d14948e1b1cb31327e55f4cc0
---

## Intent

**Problem:** An import that replaces the owner seat or the table of a Source it does not bring leaves that Source's schedule active and does not name it (DR-564). The Source goes on loading by itself with a seat or a table somebody else wrote.

**Approach:** The plan adds each such Source to `outside_paused`. The person reads it, with the reason, before confirming; the apply pauses its active schedule as the person (`paused:owner`), and only a person resumes it.

## Boundaries & Constraints

**Always:** the import only gets tighter; the pause, the fingerprint and the second look during the apply are the ones outside workflows have.

**Never:** a change to what is widening, a new dependency, a migration, a schedule resumed by the app, a pause of anything but the schedules of the Sources named.

## Decisions

- **Which Sources.** One the import does not bring, whose file has a `trigger`, and whose `owner_seat` is a seat the import lists or whose output table is a table the import lists. As for workflows since story 4.38, a listed file counts even when its bytes are the same.
- **Only a Source with a schedule.** The ticket asks that a Source that gains a schedule between the plan and the apply makes the apply ask again. The fingerprint covers `outside_paused`, so leaving out a Source without a schedule gives exactly that. A Source whose schedule is paused already is named too: the config does not hold the state, and workflows are named the same way.
- **Its name.** In the list it is `source:<id>`, the workflow its schedule goes by, so the apply's pause needs no second path. In the words and the diff it has its own sentence and section, by its own id.
- **Not widened to the seat's skills, MCP servers or team.** A load calls no model and reads no skill (AD-38, AD-39), and the ticket names the seat and the table alone.

## Code Map

- `crates/am-config/src/department.rs` -- `plan_import`: the Sources added to `outside_paused`
- `crates/am-app/src/import_apply.rs` -- the words before the confirmation, the refusal when the list grew
- `crates/am-app/src/department.rs` -- the diff's section
- `crates/am-api/src/lib.rs` -- the comment of `paused_schedules`
- `crates/am-config/tests/import_sources.rs`, `crates/am-e2e/tests/trust/connectors_schedule_import_outside.rs` -- the tests, failing first

## Implementation Notes

### Red run

2026-12-31, on the unchanged source (641e522), before any `src/` edit.

`cargo nextest run -p am-config --test import_sources --no-fail-fast`:

```text
        FAIL [   0.782s] (1/6) am-config::import_sources a_source_reached_both_ways_is_named_once_with_both_reasons
        FAIL [   0.788s] (2/6) am-config::import_sources a_replaced_table_names_the_outside_source_that_loads_into_it
    assertion `left == right` failed
      left: []
     right: [("source:stored", "it loads into the imported table tally")]
        FAIL [   0.792s] (3/6) am-config::import_sources a_replaced_owner_seat_names_the_outside_source_with_a_schedule
    assertion `left == right` failed
      left: []
     right: [("source:owned", "its owner seat is the imported seat spare")]
        PASS [   0.792s] (4/6) am-config::import_sources an_import_that_touches_neither_names_no_source
        PASS [   0.794s] (5/6) am-config::import_sources a_source_the_import_brings_is_not_an_outside_one
        FAIL [   0.841s] (6/6) am-config::import_sources a_source_that_gains_a_schedule_makes_another_plan
    assertion `left == right` failed
      left: []
     right: ["source:idle", "source:owned"]
     Summary [   0.846s] 6 tests run: 2 passed, 4 failed, 0 skipped
```

`cargo nextest run -p am-e2e --test connectors_schedule_import_outside --no-fail-fast` (the first two fail at the words, which name no Source):

```text
        FAIL [   1.293s] (1/4) am-e2e::connectors_schedule_import_outside a_replaced_table_pauses_the_outside_sources_schedule_and_names_it_first
        FAIL [   1.294s] (2/4) am-e2e::connectors_schedule_import_outside a_replaced_owner_seat_pauses_the_outside_sources_schedule_and_names_it_first
        PASS [   1.368s] (3/4) am-e2e::connectors_schedule_import_outside an_import_that_touches_neither_names_no_source_and_pauses_none
        FAIL [   1.384s] (4/4) am-e2e::connectors_schedule_import_outside a_source_that_gains_a_schedule_after_the_plan_makes_the_apply_ask_again
    assertion `left == right` failed: HTTP/1.1 200 OK
      left: 200
     right: 403
     Summary [   1.384s] 4 tests run: 1 passed, 3 failed, 0 skipped
```

The three that passed show what must stay: an import that touches neither names and pauses nothing, and a Source the import brings is not named as an outside one.

One unit test came with the code, not before it: `a_source_reached_after_the_confirm_is_found_and_named_as_one` in `import_apply.rs`. It holds how the refusal during an apply names a Source.

## Review

The builder read the diff; no separate reviewer ran in the build. The ticket asks for a verify-only pass by a separate reviewer on the PR, because the confirmation shows something new.

**Known limit:** the window between the sweep before the write and the write itself is the one story 4.38 recorded for workflows; the third sweep, after the write, covers Sources too.

## Verification

**Commands** (each with its own `export CARGO_TARGET_DIR=~/cargo-target/s1227`):
- `cargo clippy -p am-config -p am-app -p am-api -p am-e2e --all-targets -- -D warnings` -- clean
- `cargo nextest run -p am-config -p am-app -p am-e2e`, narrowed to the import, department and Source schedule tests -- 117 run, 117 passed
- `just check`, by the commit -- expected: passes

## Finishes

- finished 2026-12-31T07:12:02Z, source 9ba8632b3057
