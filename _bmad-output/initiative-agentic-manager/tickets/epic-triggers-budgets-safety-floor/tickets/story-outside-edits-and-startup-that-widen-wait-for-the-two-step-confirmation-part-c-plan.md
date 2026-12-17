---
title: 'Outside edits and startup that widen wait for the two-step confirmation (part c: the run journal path, the hold notice, cleanup delete behind the typed Source id)'
type: feature
ticket: '37'
created: '2026-12-17'
status: built
baseline_revision: '21e6ebd75872108ee7dbf7730554007aff8a0bd8'
route: full
route_source: auto
risk: high
review: ''
review_source: ''
lenses_ran: []
review_loop_iteration: 0
context:
  - '{project-root}/AGENTS.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-triggers-budgets-safety-floor/tickets/story-outside-edits-and-startup-that-widen-wait-for-the-two-step-confirmation-part-b-plan.md'
source_seal: d6f7a8e5248b5b665025dc16f8ce7c0f12a91f936bafa6424c834dff65379cec
---

# Plan: story 4.18c

Part c of ticket 18 (owner, 2026-12-17: PR 217's 13 questions accepted as recommended, including the 4.18c split of question 1, question 4 (the probe), question 7 (the last owner on the writer path) and question 13 (the path in the run journal)). Ticket entry 37 holds this plan (the plan gate joins a branch to one entry; story 18's parts a and b are finished); the branch is `story/4-37`.

PR 217's question 1 lists six items for 4.18c, plus question 13. This part builds three (the journal path, the hold notice, `cleanup: delete`) and proposes the other four as 4.18d (owner question 1 below): three of them send something new off this Mac or spend money and need a design decision this part should not take alone, and the fourth (Sources and capability providers in the record) records Accounts that nothing calls yet.

<intent-contract>

## Intent

**Problem:** 4.18b left: the run journal (`run_accounts`) has no base URL path, so a run's record of where it called is less exact than the approval record (PR 217 Q13); the hold is said only on `agentic serve`'s startup line and in refusal words, never in the Inbox (ticket 18: "the Inbox, banner and Doctor say why"); `cleanup: delete` is refused by the loader for good (PR 211 Q1; owner, 2026-12-17: it lifts behind the typed Source id).

**Approach:** One migration (0052) adds `run_accounts.path` (empty for rows from before) and rebuilds `notices` to accept the kind `config_held`. A run journals each destination's path. `agentic serve`, starting on a held project, raises one `config_held` notice (only while none is open). The loader accepts `cleanup: delete`; an outside edit to it is the `cleanup_delete` widening, held at Reload and startup as before, and the Reload's confirming call is refused unless it carries each such Source's id typed (`typedSourceIds`); no Proposal or other app write's consent covers `cleanup_delete`.

## Boundaries & Constraints

**Always:**
- `run_accounts.path TEXT NOT NULL DEFAULT ''` (append-only triggers unchanged); `RunDestination.path` is the base URL's path as `ApprovedDestination.path` writes it; both inserts and the reader carry it; gate's drift check compares it.
- `notices` rebuilt exactly as 0043 did (row counts checked), kind CHECK plus `config_held`; `am_store::NOTICE_CONFIG_HELD`; `notice::raise` accepts it (System actor only).
- `grant_hold::notice_hold(store, words)`: raises a `config_held` notice with the app's title and body and the hold words as its untrusted detail, unless an open `config_held` notice exists; called by `agentic serve` when it starts held. A person dismisses it as any notice.
- `cleanup: delete` loads. The `cleanup_delete` widening is unchanged (4.17a). `WideningConsent::covers` never covers `cleanup_delete` under the `listed` (Proposal) or typed Account scopes, so an app write that sets it is refused with nothing written. The Reload route's second call (with the token) is refused, the token burned and nothing written, unless `typedSourceIds` holds the id of every `cleanup_delete` widening shown; the first call's words say to type each id.

**Never:** lifting the probe's cloud refusal, 4.32's cloud refusal of drop-folder records, judging the last owner on the writer path, or adding Sources' and capabilities' Accounts to the destination record (4.18d, owner question 1); a terminal confirmation of the hold; a new crate or dependency; department nouns in `crates/` or `web/src`; edits to the AD, PRD or UX spines.

## I/O & Edge-Case Matrix

| Scenario | Input / State | Expected Output / Behavior | Error Handling |
|----------|--------------|---------------------------|----------------|
| Run on an Account with a path | `https://h:443/v1` | `run_accounts.path = "/v1"` | — |
| Version-51 store | rows in `run_accounts`, `notices` | migrate; paths `''`; notices identical | lossy copy rolls back |
| Serve starts held | hold widenings | one open `config_held` notice; a second start adds none | — |
| Hand edit sets `cleanup: delete` | Reload | widening listed; token call without the typed id refused, nothing written; with it, taken in | — |
| Proposal sets `cleanup: delete` | consent `listed` | refused, nothing written | — |

</intent-contract>

## Code Map

- `crates/am-store/migrations/0052_run_path_and_hold_notice.sql`, `src/{lib,notice,tries,migrations}.rs`.
- `crates/am-app/src/{providers,gate,grant_hold,main}.rs`.
- `crates/am-config/src/kinds.rs` (loader), `crates/am-domain/src/widening.rs` (`covers`), `crates/am-server/src/reload.rs` (typed ids).

## Tasks & Acceptance

**Execution:**
- [ ] Tests first (red run below).
- [ ] Store: migration, path, notice kind.
- [ ] App: path, notice, used Accounts.
- [ ] Config, domain and server: `cleanup: delete` behind the typed Source id.

**Acceptance Criteria:**
- Given a hand edit that sets `cleanup: delete`, when a person confirms the Reload without typing the Source id, then nothing is written.
- Given a held project, when `agentic serve` starts, then the Inbox holds one notice saying why.

## Verification

**Commands:**
- `cargo nextest run -p am-store -p am-config -p am-domain -p am-server -p am-app -p am-e2e -p xtask` -- all pass.
- `cargo clippy --workspace --all-targets -- -D warnings`; `cargo fmt --check`.
- The commit gate (`just check`).

## Implementation Notes

### Red run

Run on 2026-12-17 in the worktree (`CARGO_TARGET_DIR=~/cargo-target/s418c`) on the unchanged source of 21e6ebd; only tests, `crates/am-e2e/Cargo.toml`, `tickets.toml` and this plan were edited. One `cargo nextest run` per package (am-store builds every test binary of the package, so `run_journal` did not get to run).

```text
=== store
error: couldn't read `crates/am-store/tests/../migrations/0052_run_path_and_hold_notice.sql`: No such file or directory (os error 2)
error[E0425]: cannot find value `NOTICE_CONFIG_HELD` in crate `am_store`
error[E0609]: no field `path` on type `RunDestination`
error: could not compile `am-store` (test "run_path_hold_notice") due to 3 previous errors
=== domain
        FAIL [   0.012s] (1/1) am-domain::cleanup_delete_consent no_app_write_consent_covers_cleanup_delete
    thread 'no_app_write_consent_covers_cleanup_delete' panicked at crates/am-domain/tests/cleanup_delete_consent.rs:25:5:
=== app
error[E0425]: cannot find function `notice_hold` in module `am_app::grant_hold`
error[E0425]: cannot find value `NOTICE_CONFIG_HELD` in crate `am_store`
error[E0609]: no field `path` on type `&RunDestination`
error: could not compile `am-app` (test "run_destinations") due to 5 previous errors
=== e2e
        FAIL [   0.160s] (12/22) am-e2e::connectors_cleanup validate_accepts_cleanup_delete
    thread 'validate_accepts_cleanup_delete' panicked at crates/am-e2e/tests/trust/connectors_cleanup.rs:223:5:
      left: 1
     right: 0
        FAIL [   0.641s] (21/22) am-e2e::widening_reload_cleanup_delete cleanup_delete_is_confirmed_only_with_the_source_id_typed
    thread 'cleanup_delete_is_confirmed_only_with_the_source_id_typed' panicked at crates/am-e2e/tests/trust/support/grant.rs:334:9:
      left: 422
     right: 202
     Summary [   2.657s] 22 tests run: 20 passed, 2 failed, 0 skipped
```

The Reload test fails at call 1 with 422 because the loader still refuses `cleanup: delete` (the file does not load). `an_unknown_body_field_is_still_refused` passes before the change: it guards the body's strict shape rather than failing first.

### Red run (review round 1 of PR 219)

Run on 2026-12-17 in the worktree (`CARGO_TARGET_DIR=~/cargo-target/s418c`) on the unchanged source of 20bed58; only tests, a unit test in `crates/am-app/src/gate.rs`'s test module and this plan were edited.

```text
=== config
        PASS [   0.080s] (1/2) am-config::cleanup_delete_writes a_proposal_that_sets_cleanup_delete_is_refused
        PASS [   0.112s] (2/2) am-config::cleanup_delete_writes an_import_that_sets_cleanup_delete_is_refused
=== app
error[E0308]: mismatched types
error: could not compile `am-app` (test "run_destinations") due to 4 previous errors
=== e2e
error[E0425]: cannot find function `announce_hold` in module `am_app::grant_hold`
error[E0061]: this method takes 3 arguments but 4 arguments were supplied
error[E0599]: no variant, associated function, or constant named `UntypedSource` found for enum `ReloadRefusalKind` in the current scope
error: could not compile `am-e2e` (test "widening_reload_cleanup_delete") due to 5 previous errors
```

The two am-config tests (the review's Proposal and import gaps) pass before any change: 4.18c's `covers` already refuses both, so they guard it. So does the gate unit test (`a_run_from_before_the_path_is_refused_as_moved_on_an_account_with_a_path`): the fail-closed resume was built in 4.18c and is pinned now. am-app's `mismatched types` are `notice_hold`'s new `Result<(), String>`.

### Red run (verify of ee9f411)

Run on 2026-12-18 in the worktree (`CARGO_TARGET_DIR=~/cargo-target/s418c`) on the unchanged source of ee9f411; only tests and this plan were edited.

```text
=== store
error[E0599]: no variant, associated function, or constant named `CloseHeldNotice` found for enum `WriteCommand` in the current scope
error: could not compile `am-store` (test "run_path_hold_notice") due to 2 previous errors
=== e2e
        FAIL [   1.261s] ( 7/13) am-e2e::widening_reload_cleanup_delete an_approval_of_files_edited_since_leaves_the_notice_open
    assertion `left == right` failed: the approval does not close the notice of a hold that stands
      left: 0
     right: 1
        PASS [   1.268s] ( 8/13) am-e2e::widening_reload_cleanup_delete a_reload_by_the_app_is_refused_and_leaves_the_notice
        PASS [   1.280s] ( 9/13) am-e2e::widening_reload_cleanup_delete a_waiting_migration_keeps_the_notice_open_through_a_reload
        PASS [  11.345s] (13/13) am-e2e::widening_reload_destinations a_reload_whose_take_in_fails_settles_the_notice_by_a_fresh_hold
     Summary [  11.345s] 13 tests run: 12 passed, 1 failed, 0 skipped
```

Way (b) fails first (an approval of the files as looked, edited since, closed the notice of a hold that stands). Way (a) was probed first as "the notice stays open": it failed because after the take-in fails `hold()` says not held (the project's record holds the moved destination; Key use refuses the key until the user file is taken in, story 4.18b), so the hold does not stand there; the test now pins that the notice follows a fresh hold. Way (c) is not reachable: an older file is a load error, so `check()` and `reload()` refuse before any approval ("the config on disk has errors"); the test guards that. The non-Human Reload passes before: the writer refuses it. The store test fails to compile on the new command.

### Build notes

- Store: migration 0052 (`run_accounts.path`, `notices` rebuilt with `config_held`); `RunDestination.path` written by `CreateRun` and `StartQueuedRun` and read by `run_destinations`; `NOTICE_CONFIG_HELD`, accepted by `notice::raise`. 27 schema-version pins in 20 am-store test files moved from 51 to 52 (Edit, one per file).
- App: `providers` journals `endpoint.path()` for a listed Account (empty for a reserved one); `grant_hold::notice_hold`; `agentic serve` calls it when it starts held. Gate's `moved_destination` compares whole rows, so a run journaled before 0052 (path `''`) on an Account whose base URL has a path is refused on resume as moved: fail closed, and the words already say to put the Accounts back or stop the run.
- Config: the loader accepts `cleanup: delete` (the `cleanup_delete` classifier arm, 4.17a, now reachable).
- Domain: `WideningConsent::covers` is false for any write that holds a `cleanup_delete` widening.
- API and server: `ReloadBody.typed_source_ids` (`typedSourceIds`, optional, the body stays `deny_unknown_fields`); call 1's words ask for each id; call 2 without every id is a 422 `typed-source-id-required`, the token burned, nothing written.

### Review round 1 of PR 219 (build notes)

- Item 1: the Reload route takes the token first (403 for one that is not valid, repeating nothing); only then are the typed ids checked (422, the token used up).
- Item 2: `notice::raise` checks for an open `config_held` notice and inserts or refreshes it (title, body, detail) in its one transaction (`notice.refreshed` audit); `grant_set::apply_approve` closes every open `config_held` notice, dismissed by the approving person, in the approval's transaction (a confirmed Reload or first load lifts the hold). `grant_hold::notice_hold` returns `Result<(), String>`.
- Item 3: `ConfigReloader::reload` takes `typed_source_ids`; am-app's reloader refuses with the new `ReloadRefusalKind::UntypedSource` (422 `typed-source-id-required`); `am_server::{untyped_sources, untyped_words}` are shared by the route and the reloader.
- Item 4 (ids repeated in words): unchanged, owner question 2.
- Gaps: `am-config/tests/cleanup_delete_writes.rs` (a Proposal's edit and an import's batch, both refused under an exactly listed consent; they guard 4.18c's `covers`); gate's unit test for a pre-0052 run resumed on an Account with a path; the serve seam is `grant_hold::announce_hold(reloader, store, say)`, which `main.rs` now calls, driven by the e2e test.

### Verify of ee9f411 (build notes)

- MEDIUM: `grant_set::apply_approve` no longer closes the hold notice. The new `WriteCommand::CloseHeldNotice` (a person only; audited `notice.dismissed` per notice) closes the open `config_held` notices. am-app's `Reloader::reload`, once the approval is written, finishes the take-in (`take_in_after_approval`), then `settle_hold_notice` reads a fresh `hold()`: not held closes the notice as dismissed by the confirming person; held (or unreadable) raises or refreshes it through `RaiseNotice`'s one transaction, so a different hold after a close is raised in the same session. A write failure there is not the Reload's (the next start raises it). The trait's `hold` body moved, unchanged, to `Reloader::hold_now`.
- NIT: the Verification run's line about the serve startup's notice call is gone.

### Red run (verify of 27de355)

Run on 2026-12-18 in the worktree (`CARGO_TARGET_DIR=~/cargo-target/s418c`) on the unchanged source of 27de355; only tests and this plan were edited.

```text
=== store
        PASS [   0.324s] (3/4) am-store::run_path_hold_notice an_approval_leaves_the_held_notice_and_only_a_person_closes_it
     Summary [   0.329s] 4 tests run: 4 passed, 0 skipped
=== app
error[E0603]: function `settle_hold_notice` is private
error: could not compile `am-app` (test "run_destinations") due to 1 previous error
```

LOW 2 (every non-Human actor refused `CloseHeldNotice`) passes before: the store's check already refuses each; the loop guards it. LOW 1's test drives the settle step with a reloader whose hold says not held, then held (an edit landing between the check and the close); it needs the step public, and fails to compile first.

### Verify of 27de355 (build notes)

- LOW 1: the store cannot see the files on disk, so the close cannot carry a files hash it could check. Instead, `settle_hold_notice` (now public) reads the hold again after `CloseHeldNotice` is written, and if the project is held then it raises the hold notice with the hold's words. An edit landing between the first check and the close is caught by that second read; an edit after the second read is a hold beginning while the server runs (owner question 4).
- LOW 2: `run_path_hold_notice` loops the refusal over every non-Human actor, as rule_11's `others()`.

### Verification run

- `cargo fmt --all --check`; `cargo clippy --workspace --all-targets -- -D warnings`: clean.
- `cargo nextest run -p am-store -p am-domain -p am-api -p am-server -p am-config -p am-app -p am-e2e --no-fail-fast`: 3,613 run, 3,611 passed; the 2 failures were this story's own migration test (below), then passed (3 of 3).
- `cargo nextest run -p xtask -p am-engine`: 572 passed. `cargo xtask check-deps check-forbid denylist runtime-paths fixed-hosts seam-guard`: each passes.
- Review round 1 of PR 219: fmt and clippy `-D warnings` clean; `cargo nextest run -p am-store -p am-domain -p am-api -p am-server -p am-config -p am-app -p am-e2e -p xtask`: 3,879 passed; the six xtask guards pass. The serve startup call is now driven by a test, through `announce_hold`.
- Verify of ee9f411: fmt and clippy `-D warnings` clean; `cargo nextest run -p am-store -p am-domain -p am-api -p am-server -p am-config -p am-app -p am-e2e -p xtask`: 3,884 run, 3,883 passed; the one failure was `rule_11_no_engine_raise_or_resume::every_writer_command_is_classified` (the new command unclassified), classified, then 4 of 4 passed; the six xtask guards pass.
- Verify of 27de355: fmt clean; clippy `-D warnings` on am-app and am-store clean; `run_destinations` and `run_path_hold_notice` 18 of 18, `widening_reload_cleanup_delete`, `widening_reload_destinations` and `rule_11_no_engine_raise_or_resume` 17 of 17; the commit gate runs the rest.
- Not run: `am-app` with `test-support`, golden-local on a real model, the am-desktop build, a UI check (no UI in this story).

## Plan Change Log

- 2026-12-17: `run_path_hold_notice`'s version-51 setup inserted a `run_accounts` row with no `runs` row; foreign keys are on, so it now inserts the run first. The test's setup was wrong, not the code.
- 2026-12-17: `connectors_cleanup::validate_refuses_cleanup_delete_until_story_4_17` pinned the loader's refusal; it is now `validate_accepts_cleanup_delete` (the owner lifted it).
- 2026-12-18: the take-in test (way a) first expected the notice to stay open; `hold()` says not held after the take-in fails (4.18b's design), so it now pins that the notice follows a fresh hold. Way (c)'s test first probed whether `check()` offers a Reload while a migration waits; it refuses, so the test pins that.
- 2026-12-18: `rule_11_no_engine_raise_or_resume`'s KNOWN list gains `CloseHeldNotice` (a new writer command fails it until classified).

## Review Triage Log

## Owner questions

1. Split again: 4.18d takes (a) lifting the probe's cloud refusal (DR-276, DR-285): the probe reserves nothing in the ledger today, and the only non-run reservation (`ReserveAssistantCall`) checks no seat or workflow scope, so a probe on a paid key needs a ledger command of its own; (b) lifting 4.32's cloud refusal of drop-folder records per Source, which needs a per-Source record of which Accounts may receive its records and a person's confirmation of it (AD-30/AD-31's two-step words would otherwise be bypassed); (c) the last owner on the writer path: an app write declaring an undeclared id is already widening (4.18a: a new document declaration is a write grant), so only the takeover words are missing, and adding them means handing the writer the store's version history on every path; (d) Sources' `account:` and capabilities' Account providers in the destination record: no code calls either Account yet (am-connectors and am-engine never read a Source's `account`; a capability's Account provider is not wired to a call), and a capability provider is a search or browse Account whose destination `accounts::endpoint_of` does not place today, so recording them belongs with the story that first calls them. Recommend: accept 4.18d.
2. The typed Source id rides on the Reload's confirming call (`typedSourceIds`), checked by the server route before the token is taken (the UI dialog that asks for it is epic 5 story 20). A Reload that lists `cleanup_delete` and is confirmed without it is refused and its token used up. Recommend: keep.
3. No Proposal or other app write can set `cleanup: delete` (no consent but the Reload's typed id covers it); it is set only by hand in the Source file and confirmed at Reload. Recommend: keep until epic 5's Source editor asks for the typed id.
4. The hold notice is raised when `agentic serve` starts on a held project, once while it stays open. A hold that begins while the server runs (an outside edit noticed later) raises none until the next start, since the server has no changed-on-disk watcher yet. Recommend: keep; the watcher's story raises it too.

## Finishes

- finished 2026-12-17T12:53:44Z, source 961522afa0dd
- finished 2026-12-17T18:16:50Z, source cc3ce7046dd0
- finished 2026-12-17T19:00:12Z, source f6f0f1a9caa5
- finished 2026-12-17T20:26:51Z, source d6f7a8e5248b
