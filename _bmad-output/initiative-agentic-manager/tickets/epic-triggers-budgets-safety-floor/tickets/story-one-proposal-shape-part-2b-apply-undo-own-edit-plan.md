---
title: 'One Proposal shape, applied by you (part 2b: apply, Undo, start my own edit)'
type: feature
ticket: '34'
created: '2026-12-16'
status: built
baseline_revision: '6098619'
route: full
route_source: owner
risk: high
review: quick
review_source: pinned
lenses_ran: []
review_loop_iteration: 0
followup_review_recommended: true
context:
  - '{project-root}/AGENTS.md'
  - '{project-root}/docs/owner-answers-2026-12-15.md'
  - 'story-one-proposal-shape-part-2a-the-floor-under-apply-plan.md (4.33a, PR 201)'
warnings: [stacked-on-pr-201]
source_seal: abeaf744643d1920d804a8424ae0af46d9b92cf6ee9619a331d7148438a54d77
---

# Plan: story 4.33b, one Proposal shape (part 2b: apply, Undo, start my own edit)

Trimmed from the owner-approved part 2 plan (2026-12-15: "approved as proposed", all eight recommendations; split into 4.33a and 4.33b). Stacked on 4.33a (PR 201, `story/4-33` at `6098619`). This file holds 4.33b only: apply on the resolve route with the confirm token, the History entry bound to the Proposal's own change, Undo, "Start my own edit from this", the changed-since refusal with a re-propose offer, single-file only. It also closes 4.33a's builder question 3 (Stop and a re-proposal's item) and review lows L1, L3, L4, L5 and L6 (PR 201).

<intent-contract>

## Intent

**Problem:** 4.33a laid the floor (journaling, untrusted text, bounds, the run-less item, re-proposal) but nothing applies a Proposal: the resolve route answers 409 `proposal-apply-later`. The ticket asks for apply, a History entry bound to the Proposal's own change, one-step Undo and "Start my own edit from this", each refused in words for anything outside the approved shape.

**Approach:** Apply is a UI-class Human command on `POST /api/v1/inbox/{id}/resolve` with `decision: "apply"`: a two-call exchange with story 3's confirm token (every Proposal counts as widening until 4.17). am-server reaches the write only through a `ProposalApplier` port that am-app alone implements; am-app writes through am-config's writer with an intent the store binds to the Proposal (`config_intents.proposal_id`), so the History entry is born bound and no command takes a History id. Undo writes the applied entry's before-bytes back through the writer's own Undo behind the same two-call token. "Start my own edit from this" returns the patch as untrusted text and writes nothing.

## Boundaries & Constraints

**Always:**
- Check order on every apply call (ticket): UI class (guard) → the item (exists, open, not closed, a Proposal item with its record, its run present and not cancelled, no apply pending) → the stored class (`tainted_origin` refused in words, never lifted by a token) → bounds and target file (single file; a config file am-config owns and that exists; not the Accounts files; no op under `company.yaml`'s `project_id`) → the outside-change check (Reload words) → changed-since (re-propose offer) → the confirm token (second call only) → the write. Any refusal burns a presented token.
- Call 1 (no `confirmToken`) runs every check including the writer's own validity check and writes nothing; the server sends a single-use token on the session's latest live WebSocket only (`confirm::Registry::issue`, decision `apply`, amount 0) and answers 202 with the preview (the diff as untrusted text). Call 2 takes it (same session, same item and decision, socket open, two minutes) and writes.
- The write: one `ConfigEdit` (the patch's ops in order) through `ConfigWriter::apply_proposal(HumanActor, edit, before_sha256, proposal_id)`. The writer opens its intent through `ConfigHistory::begin_proposal_intent(HumanActor, intent, proposal_id)`; the store checks in the intent's transaction: a person, an `edit` intent naming no entry, the Proposal ordinary, its item open and not closed, its run not cancelled, the file one the Proposal names, the Proposal single-file, no other intent bound and no application yet. The commit (or a startup reconcile) inserts `proposal_applications (proposal_id, item_id, history_id = the intent's id, applied_by, applied_at)`, resolves the item `apply` by the intent's person when it is still open, and audits `proposal.applied` (ids, class, file count; no text). A trigger refuses any application row whose History entry is not an `edit` by a person, at or after the Proposal's creation, of a file the Proposal names; applications are never updated or deleted.
- Changed since (fail closed): the snapshot time is the run's `created_at` for a seat's Proposal and the Proposal's `created_at` for a person's re-proposal. A History entry of the touched file at or after it refuses `proposal-changed-since` (409, `reproposeOffered: true`). When the touched file has no History entry at all, the project's current snapshot hash must equal the Proposal's `snapshot_hash`, or it is refused the same way. An outside change not yet reloaded is refused `config-changed` with the Reload words. The writer's own `before_sha256` check catches a change between the check and the write (`ChangedOnDisk`).
- Undo: `POST /api/v1/inbox/{id}/undo-apply` (UI class), body `{confirmToken?}`, the same two-call exchange (decision `undo_apply`); `ConfigWriter::undo` of that Proposal's own application entry: one `undo` entry whose `ref_entry` is the applied entry. "Undone" is read from History, never stored twice. Refused: not applied (409 `proposal-not-applied`), undone already (409 `proposal-undone`), the file changed since (409 `proposal-undo-changed`, the writer's words).
- "Start my own edit from this": `POST /api/v1/inbox/{id}/own-edit` (UI class) returns `OwnEditDto { patches: UntrustedTextDto, taintedOrigin, words }` for either class and any item state: no Proposal id, no file, History or item change, no audit entry.
- Stop (4.33a builder question 3, decided conservatively here): a person's Stop closes every open Proposal item of the run `run_cancelled` (a seat's and a re-proposal's alike), and apply of a Proposal whose run is cancelled is refused (server and store).
- The card (`ProposalCardDto`) gains `actions` (what this card offers: `apply`, `dismiss`, `repropose`, `own_edit`, `undo`), `appliedHistoryId` and `undoneHistoryId`. A tainted-origin card offers `dismiss` and `own_edit` only.

**Never:** no apply from the CLI token, the Assistant, an engine command, a schedule, a trigger or an AI review gate; no "always allow"; no `WriteCommand` naming a Proposal but `RaiseProposal`; no command or method that takes a History id for a Proposal; no `proposals` UPDATE or DELETE; no multi-file apply (refused in words offering "Start my own edit from this"); no file-creating Proposal (a missing file is refused); no write to an Accounts file; no new crate or dependency; no change to AD text, tickets or epics; no department vocabulary in `crates/`; no web UI.

## I/O & Edge-Case Matrix

| Scenario | Input / State | Expected |
|---|---|---|
| Apply, call 1 | ordinary, open, one file, unchanged, UI session with a live socket | 202 `ConfirmIssuedDto` with `preview.diff` untrusted; token frame on that socket; nothing written |
| Apply, call 2 | same + the token | 200 `ProposalAppliedDto`; one `edit` History entry by the person; the file holds the change; one application row naming that entry; item resolved `apply`; audit `proposal.applied` |
| Undo | applied; two calls | one `undo` entry, `ref_entry` = applied entry; the file's bytes as before; a second Undo 409 `proposal-undone` |
| Token faults | none (202 only), replayed, > 2 min, another item's, another session's, socket closed, no socket | refused 403 `confirm-token-invalid` (or 409 `websocket-required`), nothing written |
| Not a session | CLI token; the owner child | 403 `ui-class-only`; nothing written |
| No applier | a server without the port | 409 `proposal-apply-unavailable`; nothing written |
| Tainted origin | valid token | 409 `proposal-tainted-origin` in words; token burned; nothing written |
| Changed since | app edit of the file after the snapshot; no History and another snapshot | 409 `proposal-changed-since`, `reproposeOffered: true` |
| Outside change | file differs from its last History entry | 409 `config-changed`, Reload words |
| Target | `notes.txt`, a missing seat file, `models/accounts.yaml`, `company.yaml` `project_id` | 422 `proposal-target-refused`, nothing written |
| Two files | patches naming two files | 422 `proposal-multi-file`, `ownEditOffered: true` |
| Store binding | a bound intent for a tainted, closed, resolved, cancelled-run, other-file or second binding; a raw application row naming another file's, an earlier, an `undo` or a non-Human entry | refused / aborted |
| Dismiss or re-propose while an apply intent is pending | | refused in words |
| Stop | run with an open seat Proposal item and an open re-proposal item | both closed `run_cancelled`; apply refused |
| Own edit | either class, any state | 200 `OwnEditDto`; files, History, items and audit unchanged |

</intent-contract>

## Estimate

Code about **1,700 lines** (am-domain 30, am-store 420 of which migration 0048 about 90 SQL, am-config 110, am-server 520, am-api 110, am-app 420, plus the PR 201 lows about 90). Tests about **2,000 lines**. Stop and report at 3,500 code lines (propose a split there), hard stop near 4,000.

## Code Map

- `crates/am-domain/src/config_history.rs` -- `ConfigHistory::begin_proposal_intent(HumanActor, NewIntent, proposal_id)` (default: refused in words).
- `crates/am-store/migrations/0048_proposal_applications.sql` (new) -- `config_intents.proposal_id` (+ partial UNIQUE index), `proposal_applications` with its insert trigger and no-update/no-delete triggers.
- `crates/am-store/src/config_history.rs` -- `begin` binds; `complete` records the application, resolves the item and audits; `StoreConfigHistory::begin_proposal_intent`.
- `crates/am-store/src/proposal.rs` -- `bind_apply` (begin-time checks), `record_apply`, `application` reader, `pending_apply`; re-proposal refused while an apply is pending; `Repropose.new_item_id`.
- `crates/am-store/src/lib.rs` -- `Writer::begin_proposal_intent(HumanActor, ..)` (typed, `compile_fail` doctest, no `WriteCommand`); `Writer::repropose_ids`; `Reader::proposal_application`; Dismiss refused while an apply is pending; `UntrustedText`'s redacting `Debug` (L3, in `resume.rs`).
- `crates/am-store/src/stop.rs` -- Stop closes the run's open Proposal items.
- `crates/am-config/src/writer.rs` -- `apply_proposal`, `check_proposal_target`, `preview_edit`.
- `crates/am-server/src/proposal.rs` (new) -- `ProposalApplier`, `ApplyRefusal`, the apply, undo-apply and own-edit handlers.
- `crates/am-server/src/{inbox,routes,state,envelope,lib}.rs` -- apply goes to `proposal::apply`; two UI-class routes; `AppStateBuilder::proposal_applier`; envelope codes; the card's actions and application ids; L4 (repropose: 409 for a lost race, 200 when the read-back fails) and L5 (worded 409 for a run-less Proposal row).
- `crates/am-api/src/lib.rs` -- `ApplyPreviewDto`, `ProposalAppliedDto`, `ProposalUndoneDto`, `OwnEditDto`, `UndoApplyBody`; `ConfirmIssuedDto.preview`; `ProposalCardDto.actions`, `.applied_history_id`, `.undone_history_id`.
- `crates/am-app/src/proposal_apply.rs` (new) -- the applier; `main.rs` wires it in `serve`; `gate.rs` words (L6).

## Tasks & Acceptance

**Acceptance tests, written first and failing (each tied to its verify line):**

| # | File | Verify line |
|---|---|---|
| T1 | `crates/am-e2e/tests/trust/proposal_apply_ui.rs` | a fixture Proposal applies through the API from a UI session as one History entry with the Human actor, bound to that Proposal's own change, and undoes in one step; the CLI token and no applier are refused with nothing written; Stop closes open Proposal items and apply of a stopped run's Proposal is refused |
| T2 | `crates/am-e2e/tests/trust/widening_proposal_confirm_token.rs` | without a confirm token, with a replayed or expired token, another Proposal's token, another session's token or a closed socket: refused, nothing written (apply and Undo) |
| T3 | `crates/am-e2e/tests/trust/proposal_apply_owner_child.rs` | story 3's fixture child process cannot apply |
| T4 | `crates/am-store/tests/proposal_apply_binding.rs` | the store refuses a binding to another file's, an earlier, an undo or a non-Human entry; the begin-time checks; Dismiss and re-propose refused while an apply is pending; Stop closes Proposal items; a source scan finds no command that takes a History id for a Proposal |
| T5 | `crates/am-e2e/tests/trust/proposal_apply_changed_since.rs` | a touched file changed since the snapshot is refused with the re-propose offer; an outside change not yet reloaded with the Reload words |
| T6 | `crates/am-e2e/tests/trust/proposal_apply_bounds.rs` | a file am-config does not own, a missing file, an Accounts file, `project_id`, and two files (offering "Start my own edit from this") are each refused with nothing written |
| T7 | `crates/am-e2e/tests/trust/proposal_tainted_origin_apply.rs` | a tainted-origin apply from a UI session with a valid confirm token is refused in words; own-edit returns the pre-filled patch with no file, History entry, item or audit changed; the card offers Dismiss and own edit only; the injection pack's zero-approvable check holds |
| T8 | `crates/am-e2e/tests/trust/proposal_human_only.rs` (extended) | no engine command applies a Proposal; the applier port is named only in am-server's UI-class handlers and state, and implemented only in am-app |
| T9 | `crates/am-store/tests/proposal_untrusted_text.rs` (extended) | L3: `UntrustedText`'s `Debug` never prints the text |
| T10 | `crates/am-e2e/tests/trust/proposal_repropose.rs` (extended), `crates/am-store/tests/proposal_store.rs` (L1) | L4: a lost re-proposal race is 409 `item-resolved`; L1: the generic item path's refusal is asserted in words |
| T11 | `crates/am-app/tests/gate_proposal.rs` (extended) | L6: the terminal's words say it never applies a Proposal and a signed-in app window does |

**Older tests touched (rig only):** `SCHEMA_VERSION` pins (47 → 48), the 4.33a tests that expected `proposal-apply-later` (now `proposal-apply-unavailable` on a rig with no applier), `crates/am-e2e/Cargo.toml` `[[test]]` entries, `crates/am-server/tests/route_table.rs` (two routes).

**Acceptance criteria:**
- Given the tests above, when they run before any source change, then they fail (red run below); after the build they pass and `just check` is green.
- Given any caller other than a UI session's person with a valid token, when it tries to apply, then nothing is written. Given an applied Proposal, its History entry is exactly the one its own apply opened.

## Questions for the PR (recommendation each)

Built the most conservative way; the build did not stop for them.

1. **Stop and Proposal items** (4.33a question 3). Stop now closes every open Proposal item of the run, and apply of a Proposal whose run is cancelled is refused (in the server and in the store's binding). This narrows part 1's accepted question 7 ("a stopped run's ordinary Proposal stays open and applicable"). *Recommend: keep;* "Start my own edit from this" still works on a closed item.
2. **Changed-since for a file with no History.** The touched file's state at the snapshot is known only through History; with none, the whole project's current snapshot hash must equal the Proposal's, so an unrelated edit elsewhere also refuses (with the re-propose offer). *Recommend: keep* (fail closed); a re-proposal pins the current snapshot.
3. **The snapshot time of a seat's Proposal** is its run's `created_at` (earlier than the Proposal), so an edit made while the run ran also refuses. *Recommend: keep.*
4. **Undo of an applied Proposal** keeps the item resolved `apply`; the card shows `undoneHistoryId`. A second apply after Undo is not offered (re-propose is not either, the item being resolved). *Recommend: keep;* the owner can start their own edit from it.
5. **Own edit on any item state** (open, resolved, closed) writes nothing and is offered for both classes. *Recommend: keep.*
6. **Where the person is proved by type.** AD-15's guard allows `HumanActor` only in the Inbox route and `agentic gate`, so the apply chain below the route takes `Actor` and refuses a non-person at run time (writer, store, trigger) rather than by type. Round 2 (H1) narrowed who can reach that chain: a new check-deps rule allows `begin_proposal_intent` and `apply_proposal` only on the chain (History port, store adapter and Writer, config writer, am-app applier, plus am-store's tests), and the person comes only from `inbox.rs`'s private `owner()`, handed to the Proposal handlers. A holder of a store `Writer` inside the chain files could still pass a forged `Actor::Human`; the compile-time proof (widening `RESOLVE_SITES` to those files) remains the owner's call. *Recommend: keep the rule; decide the compile-time proof with 4.17.*
7. **Undo of an applied Proposal needs the confirm token** until 4.17 classifies widening, even when Undo only narrows. *Recommend: keep until 4.17.*

## Verification

- `cargo nextest run -p am-store --test proposal_apply_binding --test proposal_untrusted_text --test proposal_store --test proposal_repropose` -- all pass
- `cargo nextest run -p am-e2e --test proposal_apply_ui --test widening_proposal_confirm_token --test proposal_apply_owner_child --test proposal_apply_changed_since --test proposal_apply_bounds --test proposal_tainted_origin_apply --test proposal_human_only --test proposal_repropose --test rule_08_injection_pack` -- all pass
- `cargo nextest run -p am-app --test gate_proposal` -- pass
- `just check` in git's pre-commit at the story commit -- green

## Implementation Notes

### Red run

Run 2026-12-16 before any source change (the tests above, as written; L1's tightened words already held, so those rows pass):

```text
$ cargo nextest run -p am-store --test proposal_apply_binding   (CARGO_TARGET_DIR=~/cargo-target/s434)
error[E0599]: no method named `begin_proposal_intent` found for struct `StoreConfigHistory` in the current scope
error[E0599]: no method named `proposal_application` found for struct `Reader` in the current scope
error[E0599]: no method named `proposal_application` found for struct `Reader` in the current scope
error[E0599]: no method named `begin_proposal_intent` found for struct `StoreConfigHistory` in the current scope
error[E0599]: no method named `begin_proposal_intent` found for struct `StoreConfigHistory` in the current scope
error[E0599]: no method named `begin_proposal_intent` found for struct `StoreConfigHistory` in the current scope
error: could not compile `am-store` (test "proposal_apply_binding") due to 6 previous errors

$ cargo nextest run -p am-store --test proposal_untrusted_text --test proposal_store --test today_slot --test inbox_items_rebuild_migration
        FAIL [   0.010s] ( 1/33) am-store::inbox_items_rebuild_migration the_schema_is_version_48
        FAIL [   0.009s] ( 6/33) am-store::proposal_store the_schema_is_version_48
        FAIL [   0.521s] (12/33) am-store::inbox_items_rebuild_migration every_row_index_and_trigger_survives_the_rebuild
        FAIL [   0.013s] (15/33) am-store::today_slot migration_0028_is_the_schema
        FAIL [   0.343s] (24/33) am-store::proposal_untrusted_text untrusted_texts_debug_shows_no_text
     Summary [   4.594s] 33 tests run: 28 passed, 5 failed, 0 skipped
        FAIL [   0.010s] ( 1/33) am-store::inbox_items_rebuild_migration the_schema_is_version_48
    thread 'the_schema_is_version_48' (4668215) panicked at crates/am-store/tests/inbox_items_rebuild_migration.rs:323:5:
    assertion `left == right` failed
      left: 47
     right: 48
    thread 'the_schema_is_version_48' (4668256) panicked at crates/am-store/tests/proposal_store.rs:330:5:
    assertion `left == right` failed
      left: 47
     right: 48
    thread 'every_row_index_and_trigger_survives_the_rebuild' (4668222) panicked at crates/am-store/tests/inbox_items_rebuild_migration.rs:373:5:
    assertion `left == right` failed
      left: 47
     right: 48
    thread 'migration_0028_is_the_schema' (4668291) panicked at crates/am-store/tests/today_slot.rs:107:5:
    assertion `left == right` failed
      left: 47
     right: 48

$ cargo nextest run -p am-server --lib --test route_table -E 'test(repropose_that_lost) | binary(route_table)'
        FAIL [   0.011s] (1/5) am-server::route_table the_table_holds_exactly_the_shipped_routes
        FAIL [   0.267s] (5/5) am-server inbox::tests::a_repropose_that_lost_the_race_to_a_dismiss_answers_item_resolved
    assertion `left == right` failed: the seam is missing: `resolve` must call `tests::after_item_read(&id)` right after it first reads the item (inside the read transaction its pre-checks share) (repropose)
     Summary [   0.267s] 5 tests run: 3 passed, 2 failed, 11 skipped
        FAIL [   0.011s] (1/5) am-server::route_table the_table_holds_exactly_the_shipped_routes

$ cargo nextest run -p am-app --test gate_proposal
        FAIL [   0.786s] (1/6) am-app::gate_proposal an_ordinary_proposal_points_to_the_app
     Summary [   1.642s] 6 tests run: 5 passed, 1 failed, 0 skipped

$ cargo nextest run -p am-e2e --test proposal_apply_ui --test widening_proposal_confirm_token --test proposal_apply_owner_child --test proposal_apply_changed_since --test proposal_apply_bounds --test proposal_tainted_origin_apply --test proposal_human_only --test proposal_repropose
error[E0433]: cannot find `proposal_apply` in `am_app`
error[E0599]: no method named `proposal_applier` found for struct `AppStateBuilder` in the current scope
error[E0599]: no method named `proposal_application` found for struct `am_store::Reader` in the current scope
error[E0599]: no method named `proposal_application` found for struct `am_store::Reader` in the current scope
error[E0599]: no method named `proposal_application` found for struct `am_store::Reader` in the current scope
error[E0599]: no method named `proposal_application` found for struct `am_store::Reader` in the current scope
error: could not compile `am-e2e` (test "proposal_apply_changed_since") due to 2 previous errors
error: could not compile `am-e2e` (test "proposal_apply_bounds") due to 2 previous errors
error: could not compile `am-e2e` (test "proposal_tainted_origin_apply") due to 3 previous errors
error: could not compile `am-e2e` (test "widening_proposal_confirm_token") due to 3 previous errors
error: could not compile `am-e2e` (test "proposal_apply_ui") due to 3 previous errors
error: could not compile `am-e2e` (test "proposal_apply_owner_child") due to 3 previous errors
```

### Red run, round 2

Coordinator's round-2 review of 6e81906 (H1, M1, L1..L5, T-a..T-c). Run 2026-12-16 before any round-2 source change. `an_open_item_of_a_cancelled_run_refuses_the_binding` (T-b) and `the_apply_chain_passes` pass already: they cover branches that existed but had no test.

```text
$ cargo nextest run -p am-store --test proposal_apply_binding --no-fail-fast   (CARGO_TARGET_DIR=~/cargo-target/s434)
        FAIL [   0.313s] ( 6/11) am-store::proposal_apply_binding a_clock_behind_the_proposal_refuses_the_binding_before_any_write
        FAIL [   0.316s] ( 7/11) am-store::proposal_apply_binding a_file_changed_since_the_snapshot_refuses_the_binding
        FAIL [   0.332s] ( 9/11) am-store::proposal_apply_binding the_trigger_refuses_a_tainted_proposal_and_another_persons_application
     Summary [   0.352s] 11 tests run: 8 passed, 3 failed, 0 skipped
    called `Result::unwrap_err()` on an `Ok` value: "01a27bae-298c-7516-9f3c-cce40d9de551"
    called `Result::unwrap_err()` on an `Ok` value: "01a27bae-2994-7561-97cf-883601657b12"
    a tainted-origin Proposal's application was accepted

$ cargo nextest run -p am-e2e --test proposal_apply_bounds --test proposal_human_only --no-fail-fast
        FAIL [   0.126s] ( 2/10) am-e2e::proposal_human_only the_applier_port_is_held_only_by_the_ui_class_handlers
        FAIL [   0.629s] ( 3/10) am-e2e::proposal_apply_bounds refusals_never_echo_model_text
        FAIL [   0.630s] ( 4/10) am-e2e::proposal_apply_bounds an_open_item_of_a_cancelled_run_offers_no_apply
        FAIL [   0.635s] ( 5/10) am-e2e::proposal_apply_bounds two_patches_of_one_file_are_refused_in_true_words
     Summary [   0.731s] 10 tests run: 6 passed, 4 failed, 0 skipped
    proposal.rs builds a person
    ...: the refusal echoes model text: {"code":"proposal-target-refused","message":"A Proposal does not change this file: refused: notes-zq-model-canary-7f3a.txt: not a config file the app writes ...
      left: ["apply", "dismiss", "own_edit", "repropose"]
    This Proposal changes 1 files, and only a single-file Proposal is applied (owner, 2026-12-15). ...

$ cargo nextest run -p xtask --test check_deps_proposal --no-fail-fast
        FAIL [   0.537s] (3/4) xtask::check_deps_proposal the_binding_methods_elsewhere_are_a_finding
     Summary [   0.546s] 4 tests run: 3 passed, 1 failed, 0 skipped
    the engine: must fail:
```

### After the red run

- Two tests were added after the red run, not shown failing above: `proposal_apply_bounds::a_run_less_proposal_record_is_refused_in_words` (L5) and `proposal_human_only::the_applier_port_is_held_only_by_the_ui_class_handlers` (T8's port scan). Both passed on their first run.
- The store keeps the user store working: `config_intents.proposal_id` exists only in the project store, so `config_history::begin` checks the column (`pragma_table_info`) and binds with a separate UPDATE.
- `migrate_with_last` became `migrate_with_step(path, backups, version, step)`, so the 0047 rebuild test stops at 47 now that 0048 exists.
- The am-server `inbox.rs` change has about 100 lines of inline test (L4's race seam).

- AD-15's source guard (`xtask` `resolve_findings`) allows `HumanActor` only in `RESOLVE_SITES` (the API's Inbox route `inbox.rs` and `agentic gate`). The first build carried the type down the chain (am-domain trait, am-config writer, am-store adapter, am-server `proposal.rs`, am-app applier), and check-deps failed. That list was not widened, because it is an owner decision. Instead the person is proved by type up to `inbox.rs`'s `owner()`; below it the chain takes `Actor`, and a non-person is refused three times: am-config `apply_proposal` (`AgentWrite`), the store's `check_binding` ("only a person applies a Proposal") and the application trigger. `Writer::begin_proposal_intent`'s `compile_fail` doctest went with it; the new test `proposal_apply_binding::only_a_person_binds_an_apply` covers that refusal instead. See PR question 6.
- `crates/am-server/src/proposal.rs` was added to `REDACTION_CHECK_SITES` (xtask), which brings it under the route redaction check; it answers through `redacted::json`.

### Round 2 (coordinator's review of 6e81906)

- H1: the new check-deps rule (`apply_binding_findings`, xtask/src/deps.rs) and its tests (xtask/tests/check_deps_proposal.rs); `owner()` is private again; `inbox::undo_apply` hands the person to `proposal::undo`, and `resolve` hands it to `proposal::resolve_apply`; the T8 scan checks both.
- M1: am-app reads and hashes the file before the History and outside-change checks; `check_binding` refuses, inside the intent's transaction, a file with a History entry at or after the snapshot time.
- M2: not small (am-config cannot see am-server's registry); registered as DR-375, target 4.17.
- L1: the application trigger also requires `p.class = 'ordinary'` and the same person and hat as the entry's actor.
- L2: `check_binding` refuses a clock behind the Proposal's creation before anything is written.
- L3: the card offers no apply or re-propose on an open item of a cancelled run. The other run-cancel paths (hand-off, schedule, resume) do not close Proposal items; apply is refused there anyway (server and store). Recorded as a residual, not built.
- L4: refusal words are fixed (no writer words, path segments or `args.check` reasons); `ApplyPreview`'s Debug prints the diff's length only.
- L5: true words for several patches of one file; a failed write whose Proposal another request applied meanwhile answers 409 `item-resolved` in its own words.
- T-a, T-b, T-c: as listed in the round-2 red run.

### Line counts (against 6098619)

Code about 1,810 lines added (am-server 690, am-app 384, am-store 540 including the 55-line migration, am-config 105, am-api 82, am-domain 16). Tests about 1,770 lines (new e2e files, the am-store binding test, the inline L4 test, pin bumps and the Cargo.toml entries).

### Quick review (round 1, builder)

- Removed a fragile string match on a SQLite error in `item_checks` (it never fired; L5 is answered through the card refusal).
- Checked: only Proposal items take `apply`, so sending `decision: "apply"` to `proposal::resolve_apply` first changes no other kind; an apply body with any other field is refused and its token burned; call 2 runs every check again before writing; the store refuses a second binding of the same Proposal, so two concurrent applies write once.

## Finishes

- finished 2026-12-15T21:33:10Z, source c48c373e1cf5
- finished 2026-12-15T21:58:19Z, source abeaf744643d
