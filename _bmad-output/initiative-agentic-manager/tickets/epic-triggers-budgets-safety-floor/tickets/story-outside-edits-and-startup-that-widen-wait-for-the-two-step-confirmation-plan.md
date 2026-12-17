---
title: 'Outside edits and startup that widen wait for the two-step confirmation (part a: the approved grant set and the hold)'
type: feature
ticket: '18'
created: '2026-12-17'
status: built
baseline_revision: '2b0743edfe06c8026140d981c3ea95cdfeb6c719'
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
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-triggers-budgets-safety-floor/tickets/story-one-privilege-widening-classifier-part-b-plan.md'
warnings: [oversized, owner-gates-open, split-proposed]
deferred: []
source_seal: 2df116eba9987e0d59d20396df52706f1af84755b96ffbca7f15524afa20c34b
---

# Plan: story 4.18a, the approved grant set and the hold

Stacked on PR 211 (story 4.17b, head 2b0743e), which holds the classifier. Story 4.17 built `am_config::is_widening(before, after, file, patch)` and the writer guard on every write path; nothing yet compares what is on disk at a start with what a person approved, so a hand edit (or a first open on this Mac) widens silently (DR-037, DR-038, DR-072, DR-106, DR-133, DR-263, DR-377). This plan builds that hold. The Account-destination record and the lifting of epic 2 story 6's cloud refusal, and the open owner questions 1 to 3 of PR 211, are proposed as part b (see Owner questions).

<intent-contract>

## Intent

**Problem:** A Reload or a startup load never runs the classifier, and the store keeps no record of what a person approved, so an outside edit that widens (a host, a capability, a removed `gate:`, a moved owning team) and a project opened on this Mac for the first time start runs, schedule fires, event-triggered runs and Source loads with no confirmation (AD-16 "Outside edits cannot widen silently").

**Approach:** The project store keeps the approved grant set as a versioned, hashed, append-only record of the config files a person approved (a superset of every field `is_widening` classifies). Every start path compares the snapshot it is about to use with that record through `is_widening` (none: against the empty grant set) and refuses while anything widens. A UI-class `POST /api/v1/config/reload` takes outside changes in: one call when nothing widens; otherwise the two-step confirmation with a confirm token bound to the widening list and the files' hash.

## Boundaries & Constraints

**Always:**
- Record: `approved_grant_sets` (version 1, 2, ...; approved_at; actor JSON; reason `create` | `first_load` | `reload` | `apply`; hash) and `approved_grant_files` (version, path, bytes), append-only by triggers. Hash = sha256 over the sorted paths, each as path, NUL, 8-byte big-endian length, bytes. The reader recomputes it and refuses a set whose hash does not match (fail closed: held).
- Who writes it: `Writer::approve_grant_set(by: HumanActor, GrantApproval)` (a typed command, not a `WriteCommand`; the store refuses any actor but a person again), one transaction with the Reload's `outside_edit` History entries, one `config.widened` audit note per confirmed widening and `config.grants_approved` (version, reason, hash, file count; never content). And, inside `config_history::complete` (commit and reconcile) of the project store only: when a set exists and the entry is not `outside_edit`, and the set's bytes for the file hash to the intent's `before_sha256` (absent and empty `before` count as equal), a new version with that file replaced (empty `after`: removed), reason `apply`; when no set exists and the entry is a `create` of `company.yaml`, version 1 holding only that file, reason `create`. Nothing else writes it: an apply never creates the first set, a `project_id` write (an `edit` of `company.yaml` with no set) writes none.
- The hold: `am_app::grant_hold::check(store, root, snapshot, not_done)` runs `am_config::held_widenings(root, approved files or None, snapshot)` (none: `is_widening(empty_grants, snapshot)`; else `is_widening(load_exact(approved), snapshot)`; a set that does not load is `Unclassified`). Any widening, or any read error, refuses with words naming each widening sentence and "Review it in the app (Reload) before anything runs". Called after the snapshot is built in `run::planned_on` (serve's manual, scheduled, catch-up, queued and triggered starts), `run::start` (`agentic run`), `sources::load` (`agentic sources load`) and before each drop-folder load in `drop_watch` (its own snapshot). Manual starts are held too (unlike the stop flag).
- Reload route (UI class, session only): call 1 scans the tracked files, loads them exactly, refuses a config with errors, a `project_id` that differs from the open project's (`IdentityChange`), and nothing pending (the set's hash equals the files' hash and no outside change); with no widening it applies at once (200); otherwise 202 with `ConfirmIssuedDto { preview: ApplyPreviewDto { diff, words, widenings } }` and the token on the asking session's live socket only (none: 409 `websocket-required`). Call 2 with the token re-scans; the token's decision is `reload#<files hash>#<fingerprint>`, so a file changed between the calls refuses (403 `confirm-token-invalid`). It writes, in one store transaction, an `outside_edit` History entry for each file `am_config::outside_changes` names, the notes and the new set (reason `reload`, or `first_load` when none existed).
- `GET /api/v1/config/hold` (CLI class, read): `ConfigHoldDto { held, firstLoad, widenings: [UntrustedTextDto], changedFiles, words }`. `agentic serve` says the hold at startup beside the stop line; `agentic run` and `agentic sources load` say it in their refusal.
- `golden-local`'s scratch copy is the app's own create from the template the owner named at the terminal: it writes version 1 (reason `create`) after the copy and the model edits, before the run (owner question 2).
- Tests that drive runs on fixture copies confirm the first load once as the owner, in their own support code, through the same typed store command (the store's only door).

**Never:** a `WriteCommand`, engine, CLI-token, Proposal, import or Assistant path that writes the set; a CLI confirmation (`agentic run` and the CLI token are refused); a second classifier (only `is_widening`); lifting `callable_before_4_18`, `cleanup: delete` or the cloud refusal of drop-folder records (part b); a new notice kind (the notices table's CHECK needs a rebuild: owner question 4); AD or ticket edits; a new crate or dependency; department nouns in `crates/`.

## I/O & Edge-Case Matrix

| Scenario | Input / State | Expected Output / Behavior | Error Handling |
|----------|--------------|---------------------------|----------------|
| Widening hand edit | set v1; child process adds a host and a capability to a seat file | manual (API), scheduled and CLI starts refused, 0 runs; GET hold lists both | refusal words name each widening |
| CLI token / child | the child posts the reload route with every token it finds | every attempt refused (403/401); set unchanged | nothing written |
| Two-step | session + live socket: call 1, then call 2 with token | 202 then 200; set v2 `reload`; one `config.widened` per widening; starts run | replayed / expired / other session: 403 |
| Changed between calls | call 1, a second edit, call 2 | 403 `confirm-token-invalid`; set unchanged | burn the token |
| Non-widening edit | goal changed in an app-written seat file | call 1 applies (200), `outside_edit` entry, set v2; run starts | — |
| Startup / CLI | same widening edit with no server | `agentic run` exits refused, 0 runs | — |
| First load | Company A copied into an empty runtime folder | held: every grant listed; after confirm, starts are not held | — |
| Id-less copy | no `project_id`; first open mints it | still held; no set written by the mint | — |
| Create baseline | `ConfigCreate` of `company.yaml` in a blank folder | set v1 `create`; a later consented seat create follows (v2 `apply`) | not held |
| Gate / team | `gate:` removed; gate step to a model seat; table `team`; declaring seat's `team` | held at Reload and at startup | — |
| Tampered record | a set row's hash does not match | held (`Unclassified`) | — |
| App write over a held edit | outside widening in file A, then an app edit of A | set keeps A's approved bytes; still held | — |
| MCP cwd | the owner-child fixture spawned through `am_mcp::stdio_command` | reports `<runtime>/workspace/mcp/<id>` | — |

</intent-contract>

## Code Map

- `crates/am-store/migrations/0049_approved_grant_sets.sql` -- new: the two tables, append-only triggers.
- `crates/am-store/src/grant_set.rs` -- new: `GrantApproval`, `GrantReason`, `ApprovedGrantSet`, `hash_files`, `apply_approve` (typed command), `follow` (called from `config_history::complete`), `Reader::approved_grant_set`.
- `crates/am-store/src/lib.rs` -- `Command::ApproveGrantSet`, `Writer::approve_grant_set(HumanActor, GrantApproval)`, dispatch; re-exports.
- `crates/am-store/src/config_history.rs` -- `complete` calls `grant_set::follow` (project store only: the table exists).
- `crates/am-config/src/lib.rs` (+ `widening.rs`) -- `pub fn grant_files(root)` (session `scan`), `pub fn snapshot_of_files(root, files)`, `pub fn held_widenings(root, approved, current)`.
- `crates/am-app/src/grant_hold.rs` -- new: `check`, `hold_words`; `ConfigReloader` impl (`reloader(places, root, store, project_id)`).
- `crates/am-app/src/run.rs` -- `planned_on`, `start`: the check after `snapshot_of`.
- `crates/am-app/src/sources.rs`, `drop_watch.rs` -- the check before a load.
- `crates/am-app/src/golden_local.rs` -- version 1 for its scratch copy.
- `crates/am-app/src/main.rs` -- serve: `.config_reloader(..)`, the startup hold line.
- `crates/am-server/src/reload.rs` -- new: `ConfigReloader` trait, `ReloadPreview`, `ReloadRefusal`, the two routes; `routes.rs`, `state.rs`, `lib.rs`, `envelope.rs` wiring.
- `crates/am-api/src/lib.rs` -- `ReloadBody`, `ConfigReloadedDto`, `ConfigHoldDto`.
- Reuse, do not change: `is_widening`, `WideningConsent`, `fingerprint`, `confirm::Registry`, `outside_changes`, the stop-flag checks, `ConfigSession` (tests only).

## Tasks & Acceptance

**Execution:**
- [ ] Tests first (red run logged): `crates/am-store/tests/grant_set.rs`, `crates/am-config/tests/held_widenings.rs`, `crates/am-e2e/tests/trust/widening_reload_{hold,first_load,gate,mcp_cwd}.rs`, `widening_first_open_id_less.rs`; owner-child `ChildPlan.edit`.
- [ ] Store migration, module and typed command; `complete` follow-on.
- [ ] am-config functions; am-app hold module and call sites; reloader; golden-local baseline.
- [ ] am-server routes, am-api DTOs, serve wiring and startup line.
- [ ] Existing tests that start runs on fixture copies: confirm the first load in their support code.

**Acceptance Criteria:**
- Given an approved set and a widening outside edit, when any start path runs, then zero runs or loads start and the words name each widening.
- Given the CLI token or a session without the token, when the reload route is called, then nothing is written; only call 2 with the token bound to the shown list and hash writes the new version.
- Given no approved set, when the project is first loaded, then it is held until the confirmation, except after a `ConfigCreate` of `company.yaml`.

## Design Notes

Whole files, not a field digest: `is_widening` needs both snapshots, so the record keeps the approved bytes (config files hold no secrets, AD-35, and History keeps the same bytes); the hash makes it a versioned, checkable record. The follow-on keeps the set in step with every confirmed app write without a second classifier; the `before_sha256` match stops an app write from laundering an outside edit of the same file into it.

Review round 1 of PR 213: the follow-on also needs the intent's `tracked_before_sha256` (the set's hash formula over every tracked file as the writer read them before the write) to be the set's own hash, because the writer's guard judges a write against the files on disk, which equal the approved set only then; an outside edit of another file (a narrowing one included) otherwise lets an app write launder a widening into the set.

**Residual (review round 1, finding 6):** the record is a plain sha256, not a keyed hash. Any process running as the owner that can write `state.db` (or the project's runtime folder) can append a version whose hash matches its files, and the hold then trusts it. This is AD-13's same-user threat model: a process with the owner's file access is not defended against at this layer (it could equally edit the store's other records); the append-only triggers and the hash check stop accidental damage and an edit of an existing version, not a deliberate same-user writer.

## Verification

**Commands:**
- `cargo nextest run -p am-store -p am-config -p am-app -p am-server -p am-e2e` -- expected: all pass.
- `cargo clippy --workspace --all-targets -- -D warnings`; `cargo fmt --check` -- clean.
- The commit gate (`just check`) on commit.

## Implementation Notes

### Red run

Run 2026-12-17 before any source change (`export CARGO_TARGET_DIR=~/cargo-target/s418`, in the worktree). Tests written: `crates/am-store/tests/grant_set.rs`, `crates/am-config/tests/held_widenings.rs`, `crates/am-e2e/tests/trust/widening_reload_{hold,first_load,gate,mcp_cwd}.rs`, `widening_first_open_id_less.rs` (each with `[[test]]` in `crates/am-e2e/Cargo.toml`), the shared rig `crates/am-e2e/tests/trust/support/grant.rs` (it pins the API: store command, am-config functions, `am_app::grant_hold::{check, reloader, HOLD_FIX}`, `AppStateBuilder::config_reloader`, `POST /api/v1/config/reload`, `GET /api/v1/config/hold`, `ReloadBody`, `ConfigReloadedDto`, `ConfigHoldDto`), and `ChildPlan.edit` (`ChildEdit { file, from, to }`, serde default) in `support/owner_child.rs` with `edit: None` added to its three older users. Older tests that start runs on fixture copies are left for the build phase (they will need the first-load confirmation in their support code).

```text
$ cargo nextest run -p am-store --test grant_set --no-fail-fast
error[E0432]: unresolved imports `am_store::ApprovedGrantSet`, `am_store::GrantApproval`, `am_store::GrantReason`, `am_store::hash_files`
  --> crates/am-store/tests/grant_set.rs:55:5
error[E0599]: no method named `approved_grant_set` found for struct `Reader` in the current scope
   --> crates/am-store/tests/grant_set.rs:128:29
error[E0599]: no method named `approve_grant_set` found for struct `Writer` in the current scope
   --> crates/am-store/tests/grant_set.rs:236:10
error: could not compile `am-store` (test "grant_set") due to 13 previous errors

$ cargo nextest run -p am-config --test held_widenings --no-fail-fast
error[E0432]: unresolved imports `am_config::grant_files`, `am_config::held_widenings`, `am_config::snapshot_of_files`
  --> crates/am-config/tests/held_widenings.rs:32:17
error: could not compile `am-config` (test "held_widenings") due to 1 previous error

$ cargo nextest run -p am-e2e --test widening_reload_hold --no-fail-fast
error[E0432]: unresolved import `am_api::ConfigHoldDto`
  --> crates/am-e2e/tests/trust/support/grant.rs:55:14
error[E0432]: unresolved imports `am_store::ApprovedGrantSet`, `am_store::GrantApproval`, `am_store::GrantReason`
  --> crates/am-e2e/tests/trust/support/grant.rs:62:16
error[E0432]: unresolved import `am_api::ConfigReloadedDto`
  --> crates/am-e2e/tests/trust/widening_reload_hold.rs:40:5
error[E0433]: cannot find `grant_hold` in `am_app`
   --> crates/am-e2e/tests/trust/support/grant.rs:254:28
error[E0425]: cannot find function `grant_files` in crate `am_config`
   --> crates/am-e2e/tests/trust/support/grant.rs:107:35
error[E0425]: cannot find function `snapshot_of_files` in crate `am_config`
   --> crates/am-e2e/tests/trust/support/grant.rs:405:16
error[E0599]: no method named `config_reloader` found for struct `AppStateBuilder` in the current scope
   --> crates/am-e2e/tests/trust/support/grant.rs:261:10
error[E0599]: no method named `approve_grant_set` found for struct `Writer` in the current scope
   --> crates/am-e2e/tests/trust/support/grant.rs:103:10
error[E0599]: no method named `approved_grant_set` found for struct `Reader` in the current scope
   --> crates/am-e2e/tests/trust/support/grant.rs:122:31
error: could not compile `am-e2e` (test "widening_reload_hold") due to 12 previous errors

$ cargo nextest run -p am-e2e --test widening_reload_first_load --no-fail-fast
(the same support errors, plus)
error[E0432]: unresolved import `am_config::held_widenings`
  --> crates/am-e2e/tests/trust/widening_reload_first_load.rs:42:45
error[E0433]: cannot find `grant_hold` in `am_app`
   --> crates/am-e2e/tests/trust/widening_reload_first_load.rs:156:13
error: could not compile `am-e2e` (test "widening_reload_first_load") due to 13 previous errors

$ cargo nextest run -p am-e2e --test widening_reload_gate --no-fail-fast
(the same support errors)
error: could not compile `am-e2e` (test "widening_reload_gate") due to 11 previous errors

$ cargo nextest run -p am-e2e --test widening_first_open_id_less --no-fail-fast
(the same support errors)
error: could not compile `am-e2e` (test "widening_first_open_id_less") due to 11 previous errors

$ cargo nextest run -p am-e2e --test widening_reload_mcp_cwd --test proposal_apply_owner_child --test rule_10_approve_once_owner_child --test rule_11_budget_ask_owner_child --no-fail-fast
        PASS [   0.476s] (1/4) am-e2e::widening_reload_mcp_cwd a_stdio_child_works_in_the_runtime_folders_mcp_workspace
        PASS (3 older owner-child tests, after `edit: None`)
     Summary [   1.033s] 4 tests run: 4 passed, 0 skipped
```

Every compile error names only an API the plan adds. `widening_reload_mcp_cwd` passes already: it guards behaviour built earlier (the stdio spawn's cwd is `RuntimeLayout::mcp_workspace`), as the matrix row asks. The hand edits used (host and capability on `scheduled`'s seat, a removed `gate:`, a gate moved to `maker`, `others`' team, a declaring seat's team) were checked to load clean and classify as expected with a temporary probe test (`crates/am-config/tests/zz_probe_418.rs`, existing APIs only, run once and deleted).

### Build

Built 2026-12-17 (coder), in two passes: the first left four open items; the manager's decisions on them (below) were built in the second.

**Files, per crate** (code = `crates/*/src` and migrations):
- am-store: new `migrations/0049_approved_grant_sets.sql`, `src/grant_set.rs`; `src/migrations.rs` (0049 in the list, schema 49), `src/lib.rs` (`mod grant_set`, re-exports, `Command::ApproveGrantSet`, `Writer::approve_grant_set(by: Actor, ..)`; any actor but `Actor::Human` refused before anything is written), `src/config_history.rs` (`complete` calls `grant_set::follow`). Tests: 18 files pin the schema at 49 (was 48); `tests/grant_set.rs` gains `an_approval_by_anyone_but_a_person_is_refused_and_writes_nothing` (System, Seat, Import: no version, file row, audit entry or History).
- am-config: `src/lib.rs` (`grant_files`, `snapshot_of_files`, `widened_note`, re-exports `held_widenings`, `FileChange`, `file_changes`), `src/widening.rs` (`held_widenings`), `src/session.rs` (`FileChange`, `file_changes`: a per-file diff, a secret-looking value replaced by the writer's note), `src/writer.rs` and `src/writer/guard.rs` (the guard's `config.widened` note made `pub(crate)` and re-used).
- am-api: `ReloadBody`, `ConfigReloadedDto`, `ConfigHoldDto`.
- am-server: new `src/reload.rs` (the `ConfigReloader` port, its `reload(by: Actor, ..)` handed `Actor::Human` owner by the route, `ReloadPreview`, `ReloadRefusal{,Kind}`, `POST /api/v1/config/reload`, `GET /api/v1/config/hold`); `routes.rs`, `state.rs` (`AppStateBuilder::config_reloader`, released with the project writer), `lib.rs`. Test: `tests/route_table.rs` lists the two routes.
- am-app: new `src/grant_hold.rs` (`HOLD_FIX`, `hold_words`, `check`, `reloader`, `baseline_created`, `created_baseline`; the actor is `runtime::owner()`, an `Actor::Human`); `src/run.rs` (`held_snapshot_of`, used by `planned_on` and `start`), `src/sources.rs`, `src/drop_watch.rs` (the check before each load, on the watch's own snapshot), `src/golden_local.rs` and `src/smoke.rs` (version 1, reason `create`, for the project the command just made, before the run; smoke-local only when this run made it, `prepare_project` now says so), `src/main.rs` (serve: the reloader and the startup hold line), `src/lib.rs`. No shipped file outside the two command handlers names `HumanActor`.
- Test support (first-load confirmation as the owner through `Writer::approve_grant_set`, only when no set exists): new `crates/am-app/tests/support/first_load.rs` (a `run` wrapper that confirms only when `agentic run` would open the project: well-formed arguments, an interactive terminal, a folder with no enabled or unreadable owner-run program; 24 am-app test files import it in place of `am_app::cli::run`) and its copy `crates/am-e2e/tests/trust/support/first_load.rs` (5 e2e files); `engine/support/mod.rs` (`Cli::open_confirmed`; `Cli::run` confirms a copy never opened on this Mac, so a test that called `open_once` first stays held, as the new tests need); `golden/support/mod.rs` (`run_flow` likewise); `trust/support/drop.rs` (`Env::confirmed`, `Env::confirmed_with_home`, `Env::owner_confirms_files`; 12 older files call the constructors, `Env::new` stays unconfirmed for the new test); 6 older files call `open_confirmed` in place of `open_once`; `engine/cost_ledger.rs` confirms after it puts a version-12 database back by hand.
- Older tests adapted in setup only (decisions 3, 4): `am-app/tests/handoff_cli.rs` (the owner approves the current files after the hand edit and the app's edit, before the resume; comment says why), `am-e2e/tests/trust/connectors_consume.rs` (`env.owner_confirms_files()` after each hand edit of the seat's Account and the new workflow; comment says why). Expected outcomes unchanged.
- Red-run files touched (type adaptation and lint only, no assertion changed): `trust/widening_reload_first_load.rs` lost a duplicated `#[allow(dead_code)]` on `mod extract` (clippy `duplicated attribute`); `am-store/tests/grant_set.rs` and `trust/support/grant.rs` `person()` now return `Actor` (`HumanActor::new(..).into()`) and their API doc comments say `Actor`; `Actor::from(person())` became `person()` in `grant_set.rs` and `trust/widening_reload_hold.rs` (clippy `useless_conversion`).

**How files were changed:** Write and Edit tools; python heredocs (run inline in Bash) for `am-store/src/migrations.rs`, `am-store/src/grant_set.rs`, `am-store/src/lib.rs`, `am-config/src/lib.rs`, `am-config/src/writer/guard.rs`, `am-server/src/{lib,routes,state}.rs`; `sed -i` for the schema pins (18 am-store test files), the `Env::new()`/`Env::with_home(` swaps (12 e2e files), the `open_once` to `open_confirmed` swaps (6 files), the `load_in` line of both first-load helpers (since replaced by Edit) and the `Actor::from(person())` removals; `cp` for the e2e copy of the first-load helper; `cargo fmt`.

**Decisions:**
- The hold is checked right after the snapshot is built. When an outside change also waits, the refusal gives the hold's words, then the outside change's (older tests keep their words; the new ones see the hold).
- A token presented on call 2 whose files are now refused (nothing pending, changed, invalid) answers 403 `confirm-token-invalid`, the token burnt (the replay case of `the_two_step_reload...`).
- Reload refuses a config whose changed files hold a secret-looking value (422 `config-invalid`, the file named), as the writer does.
- A set that cannot be read (hash mismatch) holds every start; the reloader then lists every grant, reason `reload`.
- History ids in `ConfigReloadedDto` are the latest `outside_edit` entry of each file taken in.

**Lines** (`git diff --numstat 2b0743e` plus untracked): code +1511 / -16; tests +2756 / -136 (of which the red run's new files 2136 with the added refusal test, the two first-load helpers 259); other +22 (am-e2e `Cargo.toml`, red run).

**Verification (second pass):** `cargo fmt --check` clean; `cargo clippy --workspace --all-targets -- -D warnings` clean; doctests (am-store 16, the removed `compile_fail` doctest stood for the old `HumanActor` signature; am-domain, am-engine) pass; `cargo xtask check-deps` passes; `check-forbid`, `denylist`, `runtime-paths`, `fixed-hosts`, `seam-guard`, `register` (warnings only) pass; `just validate` passes; `cargo nextest run --workspace`: 4284 run, 4284 passed, 8 skipped (am-store `grant_set` 9, am-config `held_widenings` 6, the five e2e files 16, `human_actor_is_built_only_in_its_two_sites` unchanged and passing).

**Manager's decisions on the first pass's open items (2026-12-17):**
1. *`HumanActor` sites (AD-15's two-site rule, xtask `RESOLVE_SITES`, trust test H11).* No site added. `Writer::approve_grant_set` takes `by: Actor`, as `Writer::begin_proposal_intent` does, and the store refuses any actor but `Actor::Human` before anything is written (the `follow` in `complete` keeps the intent's actor). The Reload route, the reloader and the create baselines pass an `Actor::Human` owner and never name `HumanActor`. Red-run call sites adapted by type only (`HumanActor::new(..).into()`); a store test was added for System, Seat and Import refusals writing nothing.
2. *smoke-local:* its newly made project gets the same version-1 `create` baseline as golden-local (added to owner question 2).
3. *Narrowing hand edit plus an app write* (`handoff_cli`): the hold stays (fail closed). The test's setup has the owner confirm the current files after the hand edit, standing for the owner's Reload; its expected outcome is unchanged.
4. *A hand edit of a seat's Account* (`connectors_consume`): the test's setup has the owner confirm each hand edit before the run, so it still checks each Account's own refusal; expectations unchanged.

Two hook refusals during the first pass (recorded, not worked around by another command of the same kind): running a scratch Python script that edited test imports, and an `xargs sh` count; the edits were then made with the Edit tool and `sed -i`.

### Red run (PR 213 review round 1)

Run 2026-12-17 (tester) before any source change, `export CARGO_TARGET_DIR=~/cargo-target/s418`, in the worktree. New test files only (Write/Edit tools, then `rustfmt --edition 2024` on four of them); `crates/am-e2e/Cargo.toml` gains three `[[test]]` entries. No `src/` file touched. `cargo clippy -D warnings` on the new targets that compile is clean.

- Finding 1: `crates/am-store/tests/grant_set_follow_tracked.rs` (pins `am_domain::NewIntent.tracked_before_sha256: Option<String>` = `am_store::hash_files` over every tracked file as the writer read them before the write; with a set the follow-on runs only when it is `Some(<set hash>)`; `None` never follows; the create baseline is unchanged) and `crates/am-e2e/tests/trust/widening_follow_masked.rs` (review-gates plus a person's seat `signer` gating `signoff`; approve v1; `signoff.yaml` removed by hand; the config writer gives `signer` a model; `signoff.yaml` put back; expected held naming "Gives seat signer, a person's seat at signoff/sign's human gate, a model").
- Finding 2: `crates/am-app/tests/grant_hold_pinned.rs` (hand-offs, seat `second` widened and confirmed, `gated` waits; the owner narrows and confirms v2; the widening put back, so the files equal the run's pin): `agentic resume` with a recorded approve, `agentic gate` approve, and `serving::pin_check(..).current_snapshot()` must each refuse in the hold's words.
- Finding 3: `crates/am-app/tests/golden_local_template_origin.rs` (a sample copy outside the repo; a `templates` symlink in another folder pointing outside; a path spelled from the repo's `templates/` that climbs out with `..`): refused, words naming `templates/`, no approved set, no run, no model call. smoke-local needs none: its fixture is the compiled-in `fixtures/projects/smoke-local`.
- Finding 4: `xtask/tests/seam_guard_grant_set.rs` (a `SEAMS` entry for `approve_grant_set`, homes `crates/am-store/src/` and `crates/am-app/src/grant_hold.rs`).
- Finding 5: `crates/am-e2e/tests/trust/widening_hold_config_error.rs` (pins `held: true` and words naming the error, both from `ConfigReloader::hold()`, which serve's startup line reads, and `GET /api/v1/config/hold`).
- Finding 7: `crates/am-e2e/tests/trust/widening_hold_start_paths.rs` (coverage; all pass already).

```text
$ cargo nextest run -p am-store --test grant_set_follow_tracked --no-fail-fast
error[E0560]: struct `NewIntent` has no field named `tracked_before_sha256`
   --> crates/am-store/tests/grant_set_follow_tracked.rs:111:9
error: could not compile `am-store` (test "grant_set_follow_tracked") due to 1 previous error

$ cargo nextest run -p xtask --test seam_guard_grant_set --no-fail-fast
        FAIL (1/1) xtask::seam_guard_grant_set shipped_code_naming_approve_grant_set_outside_the_store_and_the_hold_fails
    panicked at xtask/tests/seam_guard_grant_set.rs:59:9:
    the run path: must fail:
     Summary 1 test run: 0 passed, 1 failed, 0 skipped

$ cargo nextest run -p am-app --test grant_hold_pinned --test golden_local_template_origin --no-fail-fast
        FAIL am-app::grant_hold_pinned the_servers_pin_check_is_held
    panicked at crates/am-app/tests/grant_hold_pinned.rs:352:25:
    the pin check passes a held project: "9c3f36db0daa1c6fa7cc4a7d4d93d289cf30f3631530eab4c462eb259c686b60"
        FAIL am-app::grant_hold_pinned agentic_gate_approve_is_held_and_writes_nothing
    panicked at crates/am-app/tests/grant_hold_pinned.rs:271:5:
    assertion `left != right` failed: ... run 01a28173-2a0f-7259-be87-c3618aac2d8d succeeded
        FAIL am-app::grant_hold_pinned agentic_resume_is_held_by_a_widening_the_latest_approval_took_away
    panicked at crates/am-app/tests/grant_hold_pinned.rs:271:5:
    assertion `left != right` failed: ... Resumed after restart · nothing lost
    run 01a28173-2a0b-70dc-bf6f-b58690835387 succeeded
        FAIL am-app::golden_local_template_origin a_template_outside_the_repository_is_refused
    panicked at crates/am-app/tests/golden_local_template_origin.rs:150:13:
    a template outside the repository's templates/ and fixtures/ was approved as made: agentic golden-local: scratch project: ...
        FAIL am-app::golden_local_template_origin a_linked_templates_folder_outside_the_repository_is_refused
    (the same panic)
        FAIL am-app::golden_local_template_origin a_path_climbing_out_of_the_repositorys_templates_is_refused
    (the same panic)
     Summary 6 tests run: 0 passed, 6 failed, 0 skipped
(line numbers before rustfmt; the files were formatted afterwards)

$ cargo nextest run -p am-e2e --test widening_follow_masked --test widening_hold_config_error --test widening_hold_start_paths --no-fail-fast
        FAIL am-e2e::widening_hold_config_error a_config_with_errors_is_held_at_the_hold_route_and_the_startup_line
    panicked at crates/am-e2e/tests/trust/widening_hold_config_error.rs:62:5:
    the startup line says held while the config has errors: ConfigHoldDto { held: false, first_load: false, widenings: [], changed_files: ["workflows/hello.yaml"], words: "The project's config has errors, so nothing runs until they are fixed:\nworkflows/hello.yaml:11: unknown seat 'nobody'..." }
        PASS am-e2e::widening_hold_start_paths a_catch_up_start_is_held
        PASS am-e2e::widening_hold_start_paths a_persons_queued_run_is_held
        PASS am-e2e::widening_hold_start_paths an_event_triggered_queued_run_is_held
        PASS am-e2e::widening_hold_start_paths a_sources_load_is_held
        FAIL am-e2e::widening_follow_masked a_narrowing_hand_edit_never_lets_an_app_write_launder_a_gate_widening
    panicked at crates/am-e2e/tests/trust/widening_follow_masked.rs:109:10:
    a model at a person's gate that no person approved must hold the start (approved set version 2, reason Apply): ()
        PASS am-e2e::widening_hold_start_paths agentic_resume_starts_no_queued_run_while_held
     Summary 7 tests run: 5 passed, 2 failed, 0 skipped
```

Already passing (finding 7, coverage): catch-up, a person's queued run, an event-triggered queued run, `agentic resume`'s queued start, `agentic sources load`. A hand-off's queued run has no test of its own: the store refuses a `handoff` row without its sending run and delivery, and it starts through the same `ServeDriver::start_queued` as the two above. For the fix of finding 1, the existing `NewIntent` literals (am-store, am-app, am-e2e tests and the four src sites) gain the field; `am-store/tests/grant_set.rs`'s follow tests then need `tracked_before_sha256: Some(<set hash>)` where they expect a follow.

### Build (PR 213 review round 1)

Built 2026-12-17 (coder), in the worktree, `CARGO_TARGET_DIR=~/cargo-target/s418`.

**Files, per crate:**
- am-domain: `src/config_history.rs`: `NewIntent.tracked_before_sha256: Option<String>` (finding 1).
- am-config: `src/lib.rs`: `hash_grant_files` (the set's formula, written out here because am-config does not depend on am-store; `cargo xtask check-deps` passes); `src/writer.rs`: `tracked_hash`/`tracked_hash_of`, every intent the project writer makes carries the hash of `scan()` (a create: the very `now` map its guard judged; an edit, Undo, Restore, migration step or removal: a scan right before the intent is built; user mode: `None`); `src/session.rs`: the outside-edit intent carries `None`.
- am-store: `migrations/0049_approved_grant_sets.sql`: `ALTER TABLE config_intents ADD COLUMN tracked_before_sha256 TEXT` (NULL or 64 chars; project store only, 0049 is this story's own unmerged migration, schema stays 49); `src/config_history.rs`: `begin` checks the field is sha256 hex and stores it where the column exists (as 4.33b's `proposal_id`), `summary` and `Reader::config_intents` read it; `complete` passes it to `follow`; `src/grant_set.rs`: `follow(.., tracked_before, ..)` writes a version only when it equals the set's hash (None or another: the set is unchanged); the create baseline is unchanged.
- am-app: `src/serving.rs`: `current_snapshot` takes the store's `Reader` and runs the hold after the snapshot (hold's words first, then an outside change's, as `run::held_snapshot_of`); `ProjectPin` keeps a `Mutex<Reader>` (fails closed when it cannot open); `src/gate.rs`: Retry and `pinned_plan` pass a reader (finding 2); `src/grant_hold.rs`: `check_reader`/`check_approved` beside `check`; `hold()` says `held: true` for a config with errors (finding 5); outside-edit intent `None`; `src/golden_local.rs`: `shipped_template` (the template's canonical path strictly under the canonical `templates/` or `fixtures/` of the repository at `CARGO_MANIFEST_DIR/../..`), checked before anything is checked, made, approved, run or sent (finding 3); `src/main.rs`: the startup hold line no longer says "until a person confirms the project's config" (it now also says a config error): "agentic: held: nothing starts on its own or by hand: <words>".
- xtask: `src/seam_guard.rs`: `SEAMS` entry `approve_grant_set`, homes `crates/am-store/src/`, `crates/am-app/src/grant_hold.rs` (finding 4). No shipped call outside them existed (golden_local.rs and smoke.rs already went through `grant_hold::baseline_created`), so nothing was rerouted.
- Plan: Design Notes record the follow-on's tracked-files condition and the residual (finding 6).
- Tests: `am-store/tests/grant_set.rs` (helper `intent` gains `tracked_before_sha256: None`; new helper `over_set` sets it to the latest set's hash; used at every commit that expects a follow, and at the before-mismatch commit so it still checks the before-bytes rule alone); `tracked_before_sha256: None` added to the `NewIntent` literals of am-store `config_history.rs` (3), `user_store.rs` (2), `accounts_migrate.rs` (2), `proposal_apply_binding.rs`, am-app `accounts_cli.rs`, `serve_project.rs`, `accounts_migrate.rs` (3), am-e2e `trust/rule_09_key_use_off_worker.rs`; new `am-app/tests/grant_hash_formula.rs` (`am_config::hash_grant_files` equals `am_store::hash_files`).
- Older tests adapted in setup only (expected outcomes unchanged): `am-app/tests/golden_local.rs` `golden_locals_own_gate_goes_on_on_the_pinned_accounts_file` wrote its template into a temp folder, which finding 3 now refuses; it uses the shipped `fixtures/projects/hand-offs` instead, whose `gated` workflow is the same draft, person's review gate, publish (golden-local sets every model seat to the local model); `am-app/tests/gate_cli.rs` `tainted_waiting` and `the_servers_pin_check_is_agentic_gates_check_5` confirm the copy's first load (`first_load::confirm_first_load`) before opening it, since `agentic gate`'s check 5 and the pin check are now held (finding 2), as `agentic run`'s wrapper does elsewhere. No red-run test file was changed.

**How files were changed:** Edit tool for every existing file; Write tool for `crates/am-app/tests/grant_hash_formula.rs`; `cargo fmt` (it reformatted `crates/am-app/src/gate.rs` and `crates/am-app/tests/gate_cli.rs`). No sed, python, cp or rm. No hook refused a command.

**Decisions:**
- The tracked hash of an edit is a scan taken right before the intent, not the guard's own scan: a same-user process that changes another file in the instant between the two could make them differ; this sits inside the residual below.
- `restore_legacy_accounts` (no project check by design) carries the scan hash like any write, so it follows exactly as before when the files are the approved set.
- golden-local's origin check compares strictly below `templates/` or `fixtures/` (the folders themselves are refused) and needs the build's repository to exist on disk; a binary run away from its checkout refuses every template (golden-local is a developer command).

**Lines** (code = `crates/*/src`, `xtask/src`, migrations; tests = tests folders):
- This round (vs 493cfef, plus new files): code +239 / -23; tests, this build +80 / -30 (tracked +50 / -30, `grant_hash_formula.rs` 30); tests, the round's red run +1322 (seven new files) and `crates/am-e2e/Cargo.toml` +13.
- Whole story (vs 2b0743edfe06c8026140d981c3ea95cdfeb6c719, plus untracked): code +1742 / -31; tests +4151 / -159 (tracked +2799 / -159, untracked new files 1352); other: `crates/am-e2e/Cargo.toml` +35, this plan.

**Verification:** `cargo fmt --check` clean; `cargo clippy --workspace --all-targets -- -D warnings` clean; `cargo nextest run --workspace` (xtask included): 4303 run, 4303 passed, 8 skipped (the seven red-run files all pass); `cargo xtask check-deps`, `seam-guard`, `denylist`, `check-forbid`, `runtime-paths`, `fixed-hosts` pass. A first full run had 3 failures (the two gate_cli setups above), fixed as described and rerun green.

### Red run (PR 213 review round 2)

Written 2026-12-17 (tester), in the worktree on head 63975ac, `CARGO_TARGET_DIR=~/cargo-target/s418`. No `src/` file changed. Six lows:

- **L1** `crates/am-config/tests/writer_tracked_hash.rs`: pins a test-only hook `ConfigWriter::after_classify(&self, hook: Option<Arc<dyn Fn() + Send + Sync>>)` (beside `fail_at`), run once right after the guard classified a write, before its intent is built. The hook saves `seats/beta.md` outside; the intent's `tracked_before_sha256` (recorded by a wrapping fake `ConfigHistory`) must equal `hash_grant_files` of the files as the guard classified them. Red: does not compile (the hook does not exist).
- **L2** `xtask/tests/seam_guard_baseline.rs`: `SEAMS` entries `baseline_created` and `created_baseline`, homes `crates/am-app/src/grant_hold.rs`, `golden_local.rs`, `smoke.rs`; tests allowed; the real tree passes (passes now).
- **L3/L6** `crates/am-config/tests/create_from_template_links.rs`: `am_config::create_project_from_template` (the one copy both golden-local and smoke-local use) refuses a template holding a symbolic link (a linked file inside or outside the template, a linked top-level file, a linked folder) with words naming the link's path and "link"; nothing made, no temp folder left; a template with no link still copies (passes now). Tested at the am-config level in temp folders because a linked template under the repository's `templates/` or `fixtures/` cannot be made without writing into the repository. L6: `smoke.rs`'s `read_fixture` reads `fixtures/projects/smoke-local` from disk at `CARGO_MANIFEST_DIR/../../` (a path compiled in, the files read at run time, not compiled in), and copies it through the same `create_project_from_template`, so this test covers it.
- **L4** `xtask/tests/seam_guard_config_history.rs`: `SEAMS` entries `begin_intent`, `begin_proposal_intent`, `commit_entry`, homes `crates/am-config/src/`, `crates/am-store/src/`, `crates/am-testkit/src/`, `crates/am-domain/src/config_history.rs` (the port); tests allowed. Current src callers outside am-config, am-store, am-testkit: only the port's declaration in `crates/am-domain/src/config_history.rs`; am-app src names none, so nothing needs rerouting. The real tree passes (passes now).
- **L5** `crates/am-e2e/tests/trust/widening_hold_waiting.rs` (registered in `crates/am-e2e/Cargo.toml`): the reloader's `hold()` and `GET /api/v1/config/hold`. (a) A waiting migration (`workflows/hello.yaml` stepped back to `schema_version: 1`) already says held: an older file is a load error ("the file waits for its migration"), so review round 1's config-error hold covers it; the test passes now and stays as a regression test. (b) A non-widening outside change of an app-written file (`seats/alpha.md`'s description, written by the app, then changed by hand) must say held, words naming the file and Reload: red.

Commands (each with `export CARGO_TARGET_DIR=/Users/hiteshmamgain/cargo-target/s418`):

```
$ cargo nextest run -p am-config --test create_from_template_links --test writer_tracked_hash --no-fail-fast
error[E0599]: no method named `after_classify` found for struct `ConfigWriter` in the current scope
  --> crates/am-config/tests/writer_tracked_hash.rs:94:7
   |
94 |     w.after_classify(Some(Arc::new(move || {
   |       ^^^^^^^^^^^^^^ method not found in `ConfigWriter`
error: could not compile `am-config` (test "writer_tracked_hash") due to 1 previous error

$ cargo nextest run -p am-config --test create_from_template_links --no-fail-fast
        FAIL am-config::create_from_template_links a_template_holding_a_linked_folder_is_refused_and_nothing_is_made
    panicked at crates/am-config/tests/create_from_template_links.rs:98:5:
    names skills: /var/folders/lg/918txq0s3vx0bvss7zd33lph0000gn/T/.tmpDxJnEZ: Is a directory (os error 21)
        PASS am-config::create_from_template_links a_template_with_no_link_still_copies
        FAIL am-config::create_from_template_links a_template_holding_a_linked_file_is_refused_and_nothing_is_made
    panicked at crates/am-config/tests/create_from_template_links.rs:77:23:
    a seat linked inside the template: a template holding a link is copied
     Summary 3 tests run: 1 passed, 2 failed, 0 skipped

$ cargo nextest run -p xtask --test seam_guard_baseline --test seam_guard_config_history --no-fail-fast
        PASS xtask::seam_guard_baseline the_hold_golden_local_smoke_and_tests_may_name_the_create_baselines
        FAIL xtask::seam_guard_baseline shipped_code_naming_a_create_baseline_outside_its_homes_fails
    panicked at xtask/tests/seam_guard_baseline.rs:75:13:
    baseline_created, the run path: must fail:
        FAIL xtask::seam_guard_config_history shipped_code_naming_an_intent_step_outside_its_homes_fails
    panicked at xtask/tests/seam_guard_config_history.rs:97:13:
    begin_intent, the grant hold: must fail:
        PASS xtask::seam_guard_config_history the_writer_the_store_the_fake_the_port_and_tests_may_name_the_intent_steps
        PASS xtask::seam_guard_baseline the_repository_names_the_create_baselines_only_in_their_homes
        PASS xtask::seam_guard_config_history the_repository_names_the_intent_steps_only_in_their_homes
     Summary 6 tests run: 4 passed, 2 failed, 0 skipped

$ cargo nextest run -p am-e2e --test widening_hold_waiting --no-fail-fast
        FAIL am-e2e::widening_hold_waiting a_non_widening_outside_change_waiting_for_reload_is_held
    panicked at crates/am-e2e/tests/trust/widening_hold_waiting.rs:99:5:
    the startup line says held while an outside change waits for Reload: ConfigHoldDto { held: false, first_load: false, widenings: [], changed_files: ["seats/alpha.md"], words: "Nothing is held: the config on disk grants nothing beyond what a person approved on this Mac." }
        PASS am-e2e::widening_hold_waiting a_waiting_migration_is_held_at_the_hold_route_and_the_startup_line
     Summary 2 tests run: 1 passed, 1 failed, 0 skipped
```

### Build (PR 213 review round 2)

Built 2026-12-17 (coder), in the worktree, `CARGO_TARGET_DIR=~/cargo-target/s418`.

- **L1** am-config `src/writer/guard.rs`: `guard` scans once, classifies that map, runs the test hook, and returns its notes with `tracked_hash_of` that same map. `src/writer.rs`: `write_step` and `write_step_bound` take `tracked: Option<String>` and put it in the intent as given (no rescan); `step_with` and `apply_proposal` pass the guard's hash; `create_with` already hashed its classified `now` and now runs the hook after classifying; `apply_migration` hashes the classified `disk` map with each earlier step applied (each rename step, then the removal, through `remove_step`'s new `tracked` argument); `assign_identity` (never classified) and `accept_offers` steps pass a scan taken right before the step, as before; `restore_legacy_accounts` (never classified) is unchanged. New test-only `ConfigWriter::after_classify(&self, Option<Arc<dyn Fn() + Send + Sync>>)` under `#[cfg(feature = "test-support")]`, beside `fail_at`.
- **L2, L4** xtask `src/seam_guard.rs`: five `SEAMS` entries (`baseline_created`, `created_baseline` homed in am-app's `grant_hold.rs`, `golden_local.rs`, `smoke.rs`; `begin_intent`, `begin_proposal_intent`, `commit_entry` homed in `crates/am-config/src/`, `crates/am-store/src/`, `crates/am-testkit/src/`, `crates/am-domain/src/config_history.rs`), module doc extended. No shipped caller needed rerouting.
- **L3/L6** am-config `src/writer.rs`: `create_project_from_template` first walks the template without following links (`first_link`, sorted) and refuses any symbolic link, file or folder, naming its relative path, before making anything; `copy_tree` also refuses a link it meets. am-app `src/golden_local.rs`: `shipped_template` returns the canonical path it checked, and `check_template`, `make_scratch` and `seed_test_rows` use that path.
- **L5** am-app `src/grant_hold.rs` `hold()`: a waiting migration (`am_config::migration_offers`, after the untrusted-record case) says held, naming each file and its versions; a non-widening outside change waiting for Reload says held, naming the files and Reload; with widenings too, the outside sentence follows the hold's words.

**How files were changed:** Edit tool only; no sed, python, cp or rm; `cargo fmt --check` clean without reformatting. No hook refused a command.

**Verification:** the five red-run targets: 12 run, 12 passed; `cargo fmt --check` clean; `cargo clippy --workspace --all-targets -- -D warnings` clean; `cargo nextest run --workspace`: 4315 run, 4315 passed, 8 skipped; `cargo xtask check-deps`, `seam-guard`, `denylist`, `check-forbid`, `runtime-paths`, `fixed-hosts` pass.

## Plan Change Log

- 2026-12-17 (build, manager's decision 1): the store command's signature changed from `Writer::approve_grant_set(by: HumanActor, ..)` to `Writer::approve_grant_set(by: Actor, ..)`, following `Writer::begin_proposal_intent`'s precedent, because AD-15's two-site rule (only `inbox.rs` and `gate.rs` name `HumanActor`, enforced by `cargo xtask check-deps` and trust test H11) forbids the Reload route, the reloader and the create baselines from naming it. The store refuses any actor but `Actor::Human`, writing nothing. Also built: smoke-local's `create` baseline (decision 2).

## Review Triage Log

## Owner questions (built the conservative way; recommendation each)

1. **Split.** This part builds the record, the hold on every start path, the Reload confirmation and the first-load hold. Not built, proposed as 4.18b: the per-project Account destination record and its hold (DR-093, DR-100, DR-066), lifting `callable_before_4_18` (paid-key runs; DR-224, DR-276, DR-285, DR-288, DR-236, DR-205's end-to-end check), lifting `cleanup: delete` and 4.32's cloud refusal of drop-folder records (PR 211 questions 1, 2), the last owner of an undeclared document id (PR 211 question 3), and a user Accounts file Reload. *Recommend: approve 4.18b; until then every cloud Account stays refused.*
2. **golden-local and smoke-local** each write version 1 (reason `create`) for the scratch project the command itself just made (the app's create, the owner at the terminal). *Recommend: keep; the alternative leaves both held with no UI to confirm.*
3. **No UI to confirm.** Only a UI-class session with a live socket confirms; v0.1 ships no page for it, so a project the owner opens from files stays held until epic 5's dialog (5.9). *Recommend: a small UI story before the v0.1 gate (13), or move 5.9's confirmation earlier.*
4. **Inbox notice.** The hold is said in the refusal words, `agentic serve`'s startup line and `GET /api/v1/config/hold`; a notice kind needs the notices table rebuilt. *Recommend: add the kind with 4.18b's migration.*

## Auto Run Result

## Finishes

- finished 2026-12-17T00:17:00Z, source 86c1a5e49961
- finished 2026-12-17T01:04:00Z, source a669c62c7c29
- finished 2026-12-17T01:31:15Z, source 2df116eba998
