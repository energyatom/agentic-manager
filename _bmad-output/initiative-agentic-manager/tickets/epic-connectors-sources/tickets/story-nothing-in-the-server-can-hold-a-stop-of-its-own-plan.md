---
title: 'Nothing in the server can hold a stop of its own'
type: refactor
ticket: 41
created: '2027-01-01'
status: built
baseline_revision: 'd6fa819'
route: oneshot
route_source: auto
risk: medium
review: quick
review_source: pinned
lenses_ran: []
review_loop_iteration: 0
context: []
source_seal: 7fa81d7fe5abb60e49beabaee75ffc13d40a9bb0c52b27c8deaf8acb89d97d45
---

<intent-contract>

## Intent

**Problem:** A stop that could not be saved is held by one object, `UnsavedStop`, which belongs to the project's store. `ServeDriver::new` makes a private one, and a driver built with it would go on starting work during such a stop (DR-613). Only tests use it.

**Approach:** Remove `ServeDriver::new`; its tests give the driver their store's hold. Tests through the wiring of `agentic serve` set the hold through the project's writer alone and find every part holding.

**Limits:** Nothing that is held today is let go, and no behaviour of the shipped app changes.

</intent-contract>

## Implementation Notes

Each part of `agentic serve` that asks the hold. `Host::build` reads the store's hold once (`o.store.unsaved_stop()`) and gives every part a clone of it:

| Part | How it gets the store's hold | Shown by |
| --- | --- | --- |
| Scheduler | `ScheduleLoop::holding` (its own default is the store's too) | `serve_project.rs`, new test over `Host::attach` |
| Run driver | `ServeDriver::holding`, now the only constructor | the same test |
| Sources | `ProjectSources::holding` | the same test |
| Drop folders | `serve_watch`, from the scheduler (`Host::start`) | `serve_project.rs`, new test of a running server |
| The app's state (Stop all, its release, the state shown, a run's words) | `AppStateBuilder::unsaved_stop`, also when the wizard opens the project (`AppState::open_project`) | the same test |
| Approve once | the app's state | `serve_project.rs`, story 12.39's test |
| The model test | `ModelDeskParts::unsaved` | `serve_project.rs`, story 12.39's test |
| The writer, which drops events | it is the store's own | stories 12.39 and 12.42 |

- The test of the scheduler, the run driver and the Sources calls `Host::attach`, which `serve` calls too, through `serve::testing::attach` (feature `test-support`, never in the binary). The scheduler's hold keeps a due fire from the other two, so no request to a running server can show theirs. The test takes only the scheduler's hold away, after it was checked, and then each of the other two must refuse its own due fire.
- A guard fails when `am-app` or `am-server` code makes a hold anywhere new. Three places are left, and named in it: the probe command in a terminal (no server; it asks the running one), `ProjectSources::new` (`serve` replaces it with `holding`) and the app's state before a project is open. The ticket removes `ServeDriver::new` only, so they stay.
- The callers in `am-e2e` give their store's hold; no assertion is changed.

### Red run

2027-01-01, before any `src/` edit: `cargo nextest run -p am-app --test serve_project --no-fail-fast -E 'test(a_hold_the_writer_sets) | test(no_part_of_the_server)'`

```text
        FAIL [   0.047s] (1/3) am-app::serve_project no_part_of_the_server_makes_a_hold_of_its_own
    thread 'no_part_of_the_server_makes_a_hold_of_its_own' (82896750) panicked at crates/am-app/tests/serve_project.rs:1726:5:
    assertion `left == right` failed
      left: ["am-app/src/accounts/probe.rs", "am-app/src/serve_driver.rs", "am-app/src/web_sources.rs", "am-server/src/state.rs"]
     right: ["am-app/src/accounts/probe.rs", "am-app/src/web_sources.rs", "am-server/src/state.rs"]
        PASS [   0.835s] (2/3) am-app::serve_project a_hold_the_writer_sets_refuses_approve_once_and_a_paid_test
        PASS [   4.896s] (3/3) am-app::serve_project a_hold_the_writer_sets_holds_the_drop_folders_and_the_apps_state
     Summary [   4.896s] 3 tests run: 2 passed, 1 failed, 26 skipped
```

The wiring is right today, so the wiring tests pass; they are shown to fail on trial changes below.

### Trial changes

Each was made in `Host::build`, run and taken back; none is committed. `cargo nextest run -p am-app --no-fail-fast -E 'test(a_hold_the_writer_sets) | test(no_part_of_the_server)'`. Without a trial: 4 of 4 passed.

1. The run driver gets `UnsavedStop::default()`:

```text
        FAIL am-app::serve_project no_part_of_the_server_makes_a_hold_of_its_own
        FAIL am-app::serve_project a_hold_the_writer_sets_holds_the_scheduler_the_runs_and_the_sources
    assertion `left == right` failed: the scheduler, the run driver and the Sources
      left: (true, ["not_started"], ["stopped"])
     right: (true, ["stopped"], ["stopped"])
     Summary [   4.953s] 4 tests run: 2 passed, 2 failed, 1383 skipped
```

2. The Sources keep the hold of `ProjectSources::new` (no `holding`):

```text
        FAIL am-app::serve_project a_hold_the_writer_sets_holds_the_scheduler_the_runs_and_the_sources
    assertion `left == right` failed: the scheduler, the run driver and the Sources
      left: (true, ["stopped"], ["not_started"])
     right: (true, ["stopped"], ["stopped"])
     Summary [   5.274s] 4 tests run: 3 passed, 1 failed, 1383 skipped
```

3. The scheduler, and with it the drop folders, gets `UnsavedStop::default()`, and the app's state keeps its default:

```text
        FAIL am-app::serve_project no_part_of_the_server_makes_a_hold_of_its_own
        FAIL am-app::serve_project a_hold_the_writer_sets_holds_the_scheduler_the_runs_and_the_sources
      left: (false, ["stopped"], ["stopped"])
     right: (true, ["stopped"], ["stopped"])
        FAIL am-app::serve_project a_hold_the_writer_sets_refuses_approve_once_and_a_paid_test
      left: (422, false, true)
     right: (409, true, true)
        FAIL am-app::serve_project a_hold_the_writer_sets_holds_the_drop_folders_and_the_apps_state
    assertion `left == right` failed: whether the drop folders hold, and the app's state
      left: (false, false)
     right: (true, true)
     Summary [   5.292s] 4 tests run: 0 passed, 4 failed, 1383 skipped
```

## Plan Change Log

None.

## Review Triage Log

Quick lens, by the builder over the diff. A separate verify-only review follows on the PR.

- Fixed: the test over `Host::attach` was first a unit test in `serve.rs`. Three repo guards refuse what it needs under `src/`: `human_actor_is_built_only_in_its_two_sites`, `am_app_sources_never_name_the_test_kit` (this one stopped the first commit) and `the_only_terminal_outside_the_test_kit_is_the_owners_real_one`. It is now in `tests/serve_project.rs`, with the same assertions, and no guard is changed. The trials above were run again after the move.
- Low, not changed: `ProjectSources::new` still starts with a hold of its own until `holding` replaces it. Trial 2 shows that forgetting `holding` fails the test.
- Low: no trial gave the drop folders alone a hold of their own. In trial 3 they had the scheduler's private one and did not hold.

## Verification

- `cargo nextest run -p am-app -p am-e2e -p xtask`: 3,526 of 3,527 passed, 8 skipped. The one failure is `concurrent_resolves_over_http_record_one_decision_every_round` (`rule_15_inbox.rs`, not changed here): in round 80 of 200 one request got no answer (status 0) and the other a 409. Run again by itself it passed once. The cause was not looked for; the test is not in the deferred register, and DR-526 is a lost request too.
- `cargo clippy -p am-app -p am-e2e --all-targets -- -D warnings`: clean.
- No Cargo.toml, licence, package, migration or web changes. The full gate runs in the commit.

## Finishes

- finished 2027-01-01T07:54:44Z, source b9cc62076fb7
- finished 2027-01-01T08:24:06Z, source 7fa81d7fe5ab
