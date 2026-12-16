---
title: 'One Proposal shape, applied by you (part 2a: the floor under apply)'
type: feature
ticket: '33'
created: '2026-12-16'
status: built
baseline_revision: '041fdde'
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
  - 'story-one-proposal-shape-applied-by-you-plan.md (part 1, PR 194)'
warnings: []
source_seal: efe8fab8683a91d73f94da43a46c1d204af7096ef46a7aa961e56e20f9e5a7e6
---

# Plan: story 4.33a, one Proposal shape (part 2a: the floor under apply)

Trimmed from the owner-approved part 2 plan (2026-12-15: "approved as proposed", all eight recommendations, split into 4.33a and 4.33b). This file holds 4.33a only: DR-367 journaling, `UntrustedText` (both MUST-FIX), size bounds at creation, DR-368, the `inbox_items` and `proposals` rebuild (migration 0047), the Rust reader's refusal of a run-less Proposal row (owner's addition to question 8), Human re-proposal with its class rule, and the card DTO. No apply path: apply keeps answering 409 `proposal-apply-later`. Apply, Undo, "Start my own edit from this", the History binding (`proposal_applications`, `config_intents.proposal_id`) and the changed-since check are 4.33b (ticket 34, migration 0048).

<intent-contract>

## Intent

**Problem:** Part 1 made the Proposal (immutable, class fixed by its creator, Dismiss only). Two review findings must close before anything can apply one: the Proposal commits in a transaction of its own before its `propose_change` call is finished (DR-367, PR 195 question 22), and the summary and patches are plain `String`s on public reader rows (PR 195 question 23). A Human re-proposal needs an Inbox item with no step run, which `inbox_items` (`run_id`, `step_run_id` NOT NULL, `UNIQUE (step_run_id, kind)`) cannot hold without a rebuild.

**Approach:** (1) `RaiseProposal` finishes its own `propose_change` call in the same transaction, and every reader row and DTO carries the model's words as untrusted text. (2) Size bounds on `ProposalArgs::check` hold at creation. (3) One migration rebuilds `inbox_items` and `proposals` under the owner's rules (one transaction, row counts before and after for both tables and every table that refers to them, abort on mismatch, survival test). (4) A Human re-proposal is a new Proposal whose class is `for_reproposal(predecessor, ordinary)`, so it is never lower, and a tainted-origin predecessor is refused; the predecessor item resolves `repropose`.

## Boundaries & Constraints

**Always:**
- DR-367: `RaiseProposal` takes the engine-minted `proposal_id` and its `receipt` words. In one transaction it inserts the Proposal and its item and finishes the `propose_change` call `succeeded` (`result_kind 'untrusted'`, the receipt as its text, `result_taint 1`, label `tool:propose_change`), audited `tool_call.finished` beside `proposal.raised`. A refusal rolls everything back and leaves the call `issued` for the engine to finish `failed`. The engine never races `propose_change` against the step deadline (`is_store_finished`) and issues no `FinishToolCall` for it after success. Resume keeps an issued `propose_change` of a running attempt issued, to be run once at its place (as `table_write`). `is_engine_written` (the `EngineResult` kind, AD-10) is unchanged.
- UntrustedText: `ProposalRow.summary: UntrustedText` (label `proposal:<id>:summary`, taint `Tainted`). `ProposalRow.patches: UntrustedPatches`, a newtype with no `Display`, no `Deref`, no public field and a `Debug` that prints counts only. `.text() -> UntrustedText` (label `proposal:<id>:patches`) gives canonical JSON for display; `.edit_ops()` is the one accessor to typed patches, and an xtask call-site rule allows it only in `crates/am-store/src/` and `crates/am-app/src/proposal_apply.rs` (4.33b's applier). API: `UntrustedTextDto { text, label, untrusted: true }` on `ProposalCardDto.summary` and `.patches`; the item detail carries the card. Inbox item bodies stay engine words.
- Bounds (DR-369, creation half): `ProposalArgs::check` refuses more than 50 ops in a patch, 200 ops in all, a `value_json` over 64 KiB, all patches over 256 KiB, a path segment over 256 bytes and a file path component starting with `.`; a tool error in words, nothing written. Apply checks again in 4.33b.
- DR-368: kind `proposal` is refused on every item path but `RaiseProposal` and the re-proposal (`create_item_with` refuses it; the Proposal module has its own insert). `Reader::proposal_card(item_id)` refuses a Proposal item without its `proposals` row, and the API detail and `agentic gate` read the card through it.
- Rebuild (0047): `inbox_items.run_id` and `step_run_id` nullable, with table CHECKs `step_run_id IS NOT NULL OR kind = 'proposal'`, `run_id IS NOT NULL OR kind = 'proposal'`, `run_id IS NOT NULL OR step_run_id IS NULL`; `UNIQUE (step_run_id, kind)` kept (NULLs distinct); `proposals.run_id`, `step_run_id` (UNIQUE) and `call_seq` nullable with `(step_run_id IS NULL) = (call_seq IS NULL)`. Column order, every column CHECK and REFERENCES kept. One step, one transaction (the migrator's), row counts of both tables and of every referring table checked after the copy (`CHECK (ok = 1)`), every index and trigger recreated by its latest text, and the six foreign triggers that name the tables dropped before and recreated after.
- The Rust reader refuses a run-less row (an item or a Proposal with `run_id` NULL) in words until epic 8. `InboxItemRow.step_run_id: Option<String>`.
- Re-proposal: `POST /api/v1/inbox/{id}/repropose` (UiClass) runs `Writer::repropose(HumanActor, item_id, snapshot_hash)`, a typed Human-only command (a `compile_fail` doctest; no `WriteCommand`). In one transaction: a new Proposal (same patches, summary and sources; each source's taint the higher of the stored and the current; class `ProposalClass::for_reproposal(pred, Ordinary)`; `predecessor_id`; `created_by` the person; `run_id` the predecessor's; no step run or call; `snapshot_hash` from `PinCheck::current_snapshot`), its item (taint never lower than the predecessor item's; no step run), and the predecessor item resolved `repropose`. Refused with nothing written: a tainted-origin predecessor (409 `proposal-tainted-origin`), an item that is not an open, unclosed Proposal item, a Proposal item without its row, no readable config (409 `config-changed`). The generic resolve refuses `repropose`, as it refuses `apply`.

**Never:** no apply path; no `proposals` UPDATE or DELETE (triggers stay); no new crate or dependency; no change to AD text, tickets or epics; no department vocabulary in `crates/`; no web UI; no file-creating Proposals; multi-file Proposals deferred (4.33b refuses them at apply); no engine, CLI-token, schedule or trigger path to a re-proposal.

## I/O & Edge-Case Matrix

| Scenario | Input / State | Expected |
|---|---|---|
| DR-367 fail point | `testing` fail point after the Proposal insert | Proposal, item and the call's finish all rolled back; the engine finishes the call `failed` |
| DR-367 deadline | the raise outlasts the step's wall clock | both (Proposal and `succeeded` call) or neither, never an open Proposal behind a failed call |
| DR-367 resume | kill after `issued`, resume | exactly one Proposal, call `succeeded` |
| Untrusted text | any reader row, card or detail | summary and patches as `UntrustedText` / `{untrusted: true}`; `edit_ops` outside its two places is an xtask finding |
| Bounds | 51 ops, 201 ops, 64 KiB + 1 value, > 256 KiB, 257-byte segment, `.git/config` | tool error in words, nothing written |
| DR-368 | `PauseStep` or `FailWithItem` with kind `proposal`; an orphan Proposal item | refused, nothing written; card refused |
| Rebuild | v46 database, every kind and state, every referring table | every row equal, ids and statuses kept, FK check clean, indexes and triggers same text, triggers fire; run-less Proposal items accepted, run-less Review refused |
| Count mismatch | copy drops a row (or a referring row) | step fails `CHECK constraint failed`, rolled back; through the migrator `MigrationFailed` naming the backup |
| Run-less row | a Proposal or item with `run_id` NULL | the reader refuses it in words |
| Re-propose | ordinary predecessor, UI session | new ordinary Proposal, `predecessor_id`, no step run; predecessor item `repropose` |
| Re-propose tainted | tainted-origin predecessor | 409 `proposal-tainted-origin`, nothing written |
| Re-propose by token | CLI token | 403 `ui-class-only` |
| Apply | any | still 409 `proposal-apply-later` |

</intent-contract>

## Estimate

Code (owner rule: code and tests counted apart): about **1,550 lines** (am-domain 90, am-store 800 of which migration 0047 about 330 SQL, am-engine 120, am-server 170, am-api 70, am-app 60, xtask 50, plus about 100 lines of mechanical `Option` changes for `InboxItemRow.step_run_id`). Tests about **1,600 lines**. Stop and report at 3,500 code lines.

**Actual, at the story commit:**
- Code: **1,489 lines added**. That is 1,122 in `src` plus 367 in migration 0047; 145 lines were removed.
- Tests: **2,655 lines added**. That is 2,232 in new files plus 423 in changed ones; 110 lines were removed.
- The tests ran past the estimate for three reasons: the shared rig, the v46 seed for the rebuild, and the `Option` changes in about 40 older test files.

**Touched beyond the Code Map:**
- `crates/am-store/src/review.rs` `resolvable`: a run-less item is refused in words, so it does not make a column-type error.
- `crates/am-server/tests/route_table.rs`: the new route.
- `crates/am-e2e/tests/trust/review_human_only.rs`: it now seeds its Proposal through `RaiseProposal`, because DR-368 refuses `PauseStep`.
- `crates/am-store/tests/{review_store,document_hold}.rs`: the root-page checks leave out the rebuilt `inbox_items`.
- `crates/am-store/tests/inbox_resolve.rs`: a Proposal item is seeded raw.

## Code Map

- `crates/am-domain/src/proposal.rs` -- the five size limits and the dot-component refusal in `check`.
- `crates/am-domain/src/inbox.rs` -- `Decision::Repropose`; `allowed_for(Proposal) = [Apply, Dismiss, Repropose]`; `ALL` of 11.
- `crates/am-store/migrations/0047_proposal_items.sql` (new) -- the rebuild; registered in `migrations.rs`.
- `crates/am-store/src/proposal.rs` -- `raise` finishes the call; `UntrustedPatches`; `ProposalRow` with `UntrustedText` and the `Option` columns; `repropose`; `card`; the run-less refusal; test fail points.
- `crates/am-store/src/lib.rs` -- `RaiseProposal { proposal_id, receipt, .. }`; `Writer::repropose` (Human-only, `compile_fail` doctest); `create_item_with` refuses kind `proposal`; the generic resolve refuses `repropose`; `InboxItemRow.step_run_id: Option<String>` and the run-less refusal; `Reader::proposal_card`; `testing` hooks.
- `crates/am-store/src/{review,overflow,sources,stop,fanout,budget,approval,lineage,resume}.rs` -- mechanical `Option` handling.
- `crates/am-engine/src/toolgate.rs` -- `is_store_finished`; `propose_call` mints the id and the receipt; schema bounds.
- `crates/am-engine/src/proposal_writer.rs` -- `raise(.., proposal_id, receipt)`; no read-back.
- `crates/am-engine/src/run.rs`, `resume.rs` -- the no-race branch and no `FinishToolCall` for a store-finished success; resume keeps an issued `propose_change` issued.
- `crates/am-server/src/inbox.rs`, `routes.rs`, `envelope.rs` -- the card on the detail; `repropose` route and handler; the generic resolve refuses `repropose`.
- `crates/am-api/src/lib.rs` -- `UntrustedTextDto`, `ProposalSourceDto`, `ProposalCardDto`, `ReproposedDto`; `InboxItemDto.step_run_id: Option<String>`; `InboxItemDetailDto.proposal`.
- `crates/am-app/src/gate.rs` -- the card through `proposal_card`; a step-run-less item shown; an ordinary Proposal points to the app.
- `xtask/src/deps.rs` -- the `edit_ops` call-site rule.

## Tasks & Acceptance

**Acceptance tests, written first and failing (each tied to its verify line):**

| # | File | Verify line |
|---|---|---|
| T1 | `crates/am-e2e/tests/trust/proposal_journal_atomic.rs` | MUST-FIX (a), DR-367: fail point, deadline during the call, kill and resume |
| T2 | `crates/am-store/tests/proposal_untrusted_text.rs` (+ `compile_fail` doctests on `UntrustedPatches`), `xtask/tests/check_deps_proposal.rs` | MUST-FIX (b): rows carry `UntrustedText`; no `Display`/`Deref`; xtask refuses `edit_ops` elsewhere |
| T7 | `crates/am-store/tests/proposal_bounds.rs`, `crates/am-e2e/tests/trust/proposal_bounds.rs` | bounds: each a tool error with nothing written |
| T9 | `crates/am-store/tests/proposal_repropose.rs`, `crates/am-e2e/tests/trust/proposal_repropose.rs` | re-proposal: new Proposal never lower, predecessor `repropose`, tainted-origin refused, CLI token and engine cannot |
| T10 | `crates/am-store/tests/inbox_items_rebuild_migration.rs` | rebuild survival, count mismatch (also through the migrator), run-less reader refusal |
| T11 | `crates/am-e2e/tests/trust/proposal_human_only.rs` (extended) | no engine command applies or re-proposes a Proposal; apply still refused |
| T12 | `crates/am-e2e/tests/trust/proposal_card_sources.rs` | the card names tainted cited rows with their taint; class from the creator; DTO JSON untrusted; an orphan item refused |
| T13 | `crates/am-store/tests/proposal_store.rs` (extended) | DR-368: `PauseStep` and `FailWithItem` with kind `proposal` refused; card refuses an orphan |
| T14 | `crates/am-app/tests/gate_proposal.rs` (extended) | the gate shows a step-run-less item; an ordinary Proposal points to the app; still Dismiss only |

**Older tests touched (rig only):** `SCHEMA_VERSION` pins (46 → 47), `Decision::ALL` counts, `RaiseProposal`'s two new fields and `ProposalRow`'s field types in part 1's tests, `InboxItemRow.step_run_id` as `Option` in test rigs, `crates/am-e2e/Cargo.toml` `[[test]]` entries.

**Acceptance criteria:**
- Given the tests above, when they run before any source change, then they fail (red run below); after the build they pass and `just check` is green.

## Questions for the PR (recommendation each)

Each one was built the most conservative way. The build did not stop for them.

1. **Re-proposal's snapshot.** A re-proposal is pinned to the snapshot hash `PinCheck` gives now, not to its predecessor's. No pin check, or a config that cannot be used, is refused `config-changed`. *Recommend: keep.* 4.33b's changed-since check compares against this hash.
2. **A cited source that is gone by the re-proposal** is stored as tainted (never lower), and the re-proposal is not refused. *Recommend: keep.* Refusing would block a re-proposal for ever once one cited row is deleted.
3. **Stop and a re-proposal's item.** A person's Stop closes the items its run's steps wait on. That is a join through `step_run_id`, so it does not close a re-proposal's item, which has no step run. Part 1's Proposal items are not closed by Stop either. *Recommend: leave as is for 4.33a, and let 4.33b decide whether Stop closes open Proposal items, since apply needs a run pin.*
4. **Orphan Proposal item** (DR-368: a `proposal` item without its record):
   - The card refuses it: the API answers 409 `proposal-record-missing`, and `agentic gate` shows it without a card.
   - A plain Dismiss still works in both. *Recommend: keep.* Dismissing it changes no config.
5. **The generic resolve with `repropose`** answers 422 `decision-not-allowed` and names the re-proposal route. Apply keeps its 409 `proposal-apply-later`. *Recommend: keep.*
6. **Run-less rows** (owner, question 8) fail closed. A run-less item or Proposal makes any reader that lists it fail in words. The Inbox list is one of those readers, so it would fail until the row is removed. Nothing in this version writes one. *Recommend: keep until epic 8 teaches the readers.*
7. **A store failure during the raise** (not a refusal) stops the step: the call is finished `failed` with nothing committed (the DR-367 fail-point test). This is the existing `GateError::Store` path. *Recommend: keep.*

## Verification

- `cargo nextest run -p am-store --test inbox_items_rebuild_migration --test proposal_untrusted_text --test proposal_bounds --test proposal_repropose --test proposal_store` -- all pass
- `cargo nextest run -p am-e2e --test proposal_journal_atomic --test proposal_bounds --test proposal_repropose --test proposal_human_only --test proposal_card_sources --test taint_proposal_class --test rule_08_injection_pack` -- all pass
- `cargo nextest run -p am-app --test gate_proposal && cargo nextest run -p xtask --test check_deps_proposal` -- pass
- `just check` in git's pre-commit at the story commit -- green

## Implementation Notes

### Red run

Run 2026-12-16 on the worktree at `041fdde` plus the tests only (no source changed), `CARGO_TARGET_DIR=~/cargo-target/s433`. Distinct lines, in order:

```text
$ cargo nextest run -p am-store --test inbox_items_rebuild_migration --test proposal_untrusted_text --test proposal_bounds --test proposal_repropose --no-fail-fast
error: couldn't read `crates/am-store/tests/../migrations/0047_proposal_items.sql`: No such file or directory (os error 2)
error[E0425]: cannot find function `migrate_with_last` in module `am_store::testing`
error[E0425]: cannot find function `fail_proposal_after_insert` in module `am_store::testing`
error[E0432]: unresolved imports `am_domain::proposal::MAX_OPS`, `am_domain::proposal::MAX_OPS_PER_PATCH`, `am_domain::proposal::MAX_PATCHES_BYTES`, `am_domain::proposal::MAX_SEGMENT_BYTES`, `am_domain::proposal::MAX_VALUE_BYTES`
error[E0559]: variant `WriteCommand::RaiseProposal` has no field named `proposal_id`
error[E0559]: variant `WriteCommand::RaiseProposal` has no field named `receipt`
error[E0614]: type `i64` cannot be dereferenced
error[E0599]: no variant, associated function, or constant named `Repropose` found for enum `Decision` in the current scope
error[E0308]: mismatched types
error[E0599]: no method named `proposal_card` found for struct `Reader` in the current scope
error[E0599]: no method named `repropose` found for struct `Writer` in the current scope
error[E0277]: can't compare `String` with `Option<_>`
error[E0277]: can't compare `std::string::String` with `Option<_>`
error[E0599]: no method named `text` found for struct `Vec<ConfigPatch>` in the current scope
error: could not compile `am-store` (test "proposal_bounds") due to 3 previous errors
error[E0277]: can't compare `i64` with `Option<_>`
error[E0609]: no field `text` on type `std::string::String`
error[E0599]: no method named `edit_ops` found for struct `Vec<ConfigPatch>` in the current scope
error[E0599]: no method named `file_count` found for struct `Vec<ConfigPatch>` in the current scope
error: could not compile `am-store` (test "inbox_items_rebuild_migration") due to 6 previous errors
error: could not compile `am-store` (test "proposal_untrusted_text") due to 12 previous errors
error: could not compile `am-store` (test "proposal_repropose") due to 26 previous errors
error: command `/Users/hiteshmamgain/.rustup/toolchains/1.100.0-aarch64-apple-darwin/bin/cargo '--color=auto' test --no-run '--message-format=json-render-diagnostics' '--package=am-store' '--test=inbox_items_rebuild_migration' '--test=proposal_untrusted_text' '--test=proposal_bounds' '--test=proposal_repropose'` exited with code 101

$ cargo nextest run -p am-e2e --test proposal_journal_atomic --test proposal_bounds --test proposal_repropose --test proposal_card_sources --test proposal_human_only --test taint_proposal_class --no-fail-fast
error[E0425]: cannot find function `fail_proposal_after_insert` in module `am_store::testing`
error[E0425]: cannot find function `delay_proposal_raise` in module `am_store::testing`
error[E0277]: can't compare `std::string::String` with `Option<_>`
error[E0599]: no method named `edit_ops` found for struct `Vec<ConfigPatch>` in the current scope
error[E0599]: no method named `as_deref` found for struct `std::string::String` in the current scope
error[E0599]: no variant, associated function, or constant named `Repropose` found for enum `am_domain::Decision` in the current scope
error[E0599]: no method named `expect` found for struct `std::string::String` in the current scope
error[E0559]: variant `WriteCommand::RaiseProposal` has no field named `proposal_id`
error[E0559]: variant `WriteCommand::RaiseProposal` has no field named `receipt`
error[E0308]: mismatched types
error[E0277]: can't compare `i64` with `Option<i64>`
error: could not compile `am-e2e` (test "taint_proposal_class") due to 1 previous error
error: could not compile `am-e2e` (test "proposal_repropose") due to 5 previous errors
error: could not compile `am-e2e` (test "proposal_human_only") due to 3 previous errors
error: could not compile `am-e2e` (test "proposal_journal_atomic") due to 7 previous errors
error: command `/Users/hiteshmamgain/.rustup/toolchains/1.100.0-aarch64-apple-darwin/bin/cargo '--color=auto' test --no-run '--message-format=json-render-diagnostics' '--package=am-e2e' '--test=proposal_journal_atomic' '--test=proposal_bounds' '--test=proposal_repropose' '--test=proposal_card_sources' '--test=proposal_human_only' '--test=taint_proposal_class'` exited with code 101

$ cargo nextest run -p am-app --test gate_proposal --no-fail-fast
error[E0559]: variant `WriteCommand::RaiseProposal` has no field named `proposal_id`
error[E0559]: variant `WriteCommand::RaiseProposal` has no field named `receipt`
error[E0599]: no method named `repropose` found for struct `Writer` in the current scope
error[E0277]: can't compare `String` with `Option<_>`
error: could not compile `am-app` (test "gate_proposal") due to 4 previous errors
error: command `/Users/hiteshmamgain/.rustup/toolchains/1.100.0-aarch64-apple-darwin/bin/cargo '--color=auto' test --no-run '--message-format=json-render-diagnostics' '--package=am-app' '--test=gate_proposal'` exited with code 101

$ cargo nextest run -p xtask --test check_deps_proposal --no-fail-fast
        PASS [   0.584s] (1/2) xtask::check_deps_proposal the_allowed_sites_pass
        FAIL [   0.584s] (2/2) xtask::check_deps_proposal edit_ops_elsewhere_is_a_finding
    thread 'edit_ops_elsewhere_is_a_finding' (4142887) panicked at xtask/tests/check_deps_proposal.rs:94:9:
     Summary [   0.588s] 2 tests run: 1 passed, 1 failed, 0 skipped
error: test run failed
```

## Finishes

- finished 2026-12-15T20:35:57Z, source efe8fab8683a
