---
title: 'External-effect calls wait for your approval'
type: feature
ticket: '8'
created: '2026-12-15'
status: built
baseline_revision: '3c876a1'
route: full
risk: high
source_seal: 3b8c4bf543165714dcfd077efcd9d681faff4a198559938b8b945a29b6d905d2
---

# Plan: story 4.8, external-effect calls wait for your approval

Ticket: epic-triggers-budgets-safety-floor `tickets.toml` id 8 (covers R9). Binding: AD-8
(external-effect calls are never auto-replayed; they return to the Inbox), AD-10 (a tainted
step's external-effect calls become Approval items; tool results are untrusted), AD-11
(ToolGate reads the class from the manifest; MCP defaults to external-effect; v1 registers no
send tool), AD-13 (owner-uid children; CLI token is CLI class only), AD-15 (each external-effect
Approve once needs the confirm token issued over the asking UI session's live WebSocket; no
auto-approve or always-allow), AD-20 (Stop everything holds), AD-24 (every mutation has an
Actor), AD-25 (audit holds hashes and ids, never the arguments), AD-28 (one Inbox item entity;
only `Actor::Human` resolves). RULE-10. UX: EXPERIENCE.md "Approval payload" (tool, host, the
exact arguments, size, the first record; Approve once or Deny; no always allow). Owner answers:
none touch approvals (`docs/owner-answers-2026-12-14.md` checked). DR-139 (ToolGate refuses
every class but Read on the engine path) targets this story and is closed by it; no other
register row names 4.8.

## Estimate

Production code about 2,000 lines (am-store 700 with the migration, am-engine 550, am-server
290, am-app 140, am-domain 70, am-api 30, am-testkit 100, xtask 30); tests about 1,600. Under
the 3,500 line stop, so it is built as one story.

## Shape

- **Manifest and class (am-domain, am-engine `toolgate.rs`).** A tool's manifest gains `host`
  (the host an external-effect call reaches, `None` for a local one). ToolGate admits an
  external-effect call of its runner's tool after every other check (seat, grant, known tool,
  per-step limit) and marks its permit `needs_approval`; `ToolGate::run` refuses such a permit
  (it never runs before an approval). The built-in table stays without an external-effect
  tool; `propose_change` stays local-write (it is not run in this version: only its manifest).
- **Hold (am-engine `run.rs`, am-store).** The drive turns a held permit into
  `WriteCommand::HoldExternalCall` (System(engine) only): in one transaction the step
  `running -> waiting_human`, one `tool_approvals` row `held` (tool, host, the call's arguments
  byte for byte, their size, the first record, their sha256, the model's call id, the call
  sequence and tool call id it will run as, the step's wall-clock limit) and one Approval item
  in the engine's words; audited `approval.held` with ids, size and the arguments' sha256 only.
  A fan-out branch and an AI review step never wait for a person (as for an overflow): their
  external-effect call fails the step in words, nothing run. Inbox items are one per (attempt,
  kind) (0007's UNIQUE), so an attempt asks one approval: a second external-effect call in the
  same attempt fails the step with a Failure item, nothing run (Question 2).
- **Decisions (am-domain, am-store).** `Decision::ApproveOnce` (`approve_once`) and
  `Decision::Deny` (`deny`), the two an Approval takes. `Writer::approve_once(HumanActor, item)`
  and `Writer::deny(HumanActor, item)` (a person by type). Approve once: item resolved
  `approve_once`, the row `approved`, the step `waiting_human -> running` (AD-8's Human edge).
  Deny: item resolved `deny`, the row `denied`, the call journaled at its place and finished
  `failed` with the engine's untrusted words ("You denied this call ... it was not run"), the
  step `running`. `resolve_inbox_item` routes `deny` to Deny and refuses `approve_once` (it
  needs the app's confirmation). Both refused while Stop everything holds (nothing written).
- **Approve once runs the stored payload (am-engine `approval.rs`, am-server).** Approve once is
  UI class with story 4.3's WebSocket-bound confirm token: the first call (no token) checks and
  issues a token on the asking session's live socket only (202, nothing written); the second
  call takes it (bound to session, socket, item and decision; 2 minutes; single use), records
  the person's approval and then runs the call through ToolGate in the server
  (`am_engine::approval::run_approved`): `BeginApprovedCall` (System(engine): `approved ->
  running`, the call journaled `issued`; refused once the run ended or while Stop everything
  holds) commits before the tool runs; the runner gets the stored arguments, byte-identical; the
  result is journaled untrusted with `FinishApprovedCall` (`running -> done`). The step then goes
  on with `agentic resume`, as after any decision made over the API (the server runs no model
  step, AD-8). The CLI token, a missing token and an owner-uid child are refused (guard
  `ui-class-only`, `confirm-required`, `confirm-token-invalid`). Deny is answered over the API
  (UI class) and in `agentic gate`. Stop everything cancels an approved call in flight.
- **Restart (am-engine `resume.rs`).** A call `approved` or `running` when its process ended is
  never run again: `agentic resume` returns it (`ReturnApprovedCall`, one transaction: the row
  `returned`, the call finished `failed` "returned to you; not run again", the step and run
  failed with one Failure item that shows tool, host, the exact arguments, size and first
  record, and says it may or may not have taken effect). A pending (`held`) Approval stays open.
  No path re-runs it (Question 1, Question 3).
- **`agentic gate` (am-app).** An Approval is shown with tool, host, size, the first record and
  the exact arguments (fenced, escaped, paged) and "Approve it in the app"; the prompt offers
  `deny` (typed) and skip; `a` is answered with where to approve. Deny is recorded as You
  (Owner); the run goes on with `agentic resume`.
- **API (am-api, am-server).** `GET /api/v1/inbox/{id}` of an Approval carries `approval`:
  `{tool, host, argumentsJson, sizeBytes, firstRecord, status}`.
- **Test tool (am-testkit).** `ExternalTool` (`fixture_send`, host `effect.invalid`,
  external-effect): records each run's arguments in memory and, optionally, in a file (so a
  killed process's effect shows), and can park before the effect (a marker) for the kill -9
  test. The binary has no tool; the only external-effect tool is this test one.
- **Guards (xtask `seam_guard.rs`).** `approve_once` is named only in am-store and the server's
  Inbox route; `approval_tools_with` (the server's test-only runner seam) only at its
  definition, and `ToolRunner` may stand in its signature.

## Tests first

`crates/am-e2e/tests/trust/rule_10_approval_hold.rs`, `rule_10_approve_once_confirm_token.rs`,
`rule_10_approve_once_owner_child.rs`, `rule_10_restart_returns_to_inbox.rs`,
`rule_10_builtin_manifests.rs`, support `trust/support/approval.rs`;
`crates/am-app/tests/gate_approval.rs`. Rewritten: `SCHEMA_VERSION` pins 44 -> 45 (16 am-store
test files), the ToolManifest literals gain `host: None` (5 test files), am-server's route-table
check unchanged (no new route).

## Questions for the PR (built conservatively)

1. Restart: a call approved but not finished when its process ended (approved, or running) comes
   back as a Failure item showing the payload, and its step and run fail; it is never re-run and
   cannot be approved again, because an attempt holds one Approval item (0007's UNIQUE
   (step_run_id, kind)). Recommendation: keep; a re-ask would need an `inbox_items` rebuild.
2. A second external-effect call in one attempt fails the step (one Approval per attempt, as a
   Budget ask's second breach). Recommendation: keep for v0.1.
3. The return happens when `agentic resume` meets the call (the run shows as interrupted until
   then), not at `serve` start. Recommendation: keep; the Inbox UI story may add it at start.
4. Approve once runs the call inside the server that approved it; the model step then goes on
   only with `agentic resume`. Recommendation: keep until the server drives runs on.
5. A fan-out branch or an AI review step that calls an external-effect tool fails (they never
   wait for a person). Recommendation: keep.
6. Arguments holding a value shaped like a secret (one the redaction layer hides) cannot be shown
   exactly, so Approve once is refused for them (Deny still works). Recommendation: keep.

## Red run

2026-12-15, before any source change, `CARGO_TARGET_DIR=~/cargo-target/agentic-worktrees`:

```text
$ cargo test -p am-e2e --test rule_10_approval_hold --test rule_10_restart_returns_to_inbox \
    --test rule_10_approve_once_confirm_token --test rule_10_approve_once_owner_child --no-run
error[E0425]: cannot find function `approval_tools_with` in module `am_engine::run`
error[E0432]: unresolved import `am_engine::approval`
error[E0432]: unresolved import `am_engine::run::approval_tools_with`
error[E0432]: unresolved import `am_store::ToolApprovalRow`
error[E0432]: unresolved import `am_testkit::ExternalTool`
error[E0599]: no method named `approval_tools` found for struct `AppStateBuilder` in the current scope
error[E0599]: no method named `approve_once` found for struct `am_store::Writer` in the current scope
error[E0599]: no method named `tool_approval` found for struct `am_store::Reader` in the current scope
error[E0599]: no variant, associated function, or constant named `ApproveOnce` found for enum `am_domain::Decision` in the current scope
error[E0599]: no variant, associated function, or constant named `Deny` found for enum `am_domain::Decision` in the current scope
error[E0609]: no field `approval` on type `InboxItemDetailDto`
error: could not compile `am-e2e` (test "rule_10_approval_hold") due to 17 previous errors
error: could not compile `am-e2e` (test "rule_10_approve_once_confirm_token") due to 11 previous errors
error: could not compile `am-e2e` (test "rule_10_approve_once_owner_child") due to 7 previous errors
error: could not compile `am-e2e` (test "rule_10_restart_returns_to_inbox") due to 8 previous errors

$ cargo test -p am-app --test gate_approval --no-run
error[E0432]: unresolved import `am_store::HeldCall`
error[E0599]: no method named `tool_approval` found for struct `Reader` in the current scope
error[E0599]: no variant named `HoldExternalCall` found for enum `WriteCommand`
error[E0599]: no variant, associated function, or constant named `Deny` found for enum `am_domain::Decision` in the current scope
error: could not compile `am-app` (test "gate_approval") due to 5 previous errors
```

## Built as (differences from the shape above, after the red run)

- The host comes from the runner (`ToolRunner::host`, default `None`), not a new manifest field,
  so no ToolManifest literal changed; the built-in check sits in `rule_10_approval_hold.rs`
  (no separate `rule_10_builtin_manifests.rs`).
- Deny goes through the store's existing Human-only `resolve_inbox_item` (no `Writer::deny`).
  Deny is not refused while Stop everything holds (it runs nothing); Approve once is.
- The returned call's Failure item names the tool, its host and the Approval item (whose
  payload holds the exact arguments), not the arguments themselves: an item's words are the
  engine's. Test adjusted after the red run: `rule_10_restart_returns_to_inbox.rs`'s `came_back`
  looks for the Approval item id instead of an argument value.
- `rule_10_approval_hold.rs`'s Stop everything test makes its second hold in another workflow
  (one active run per workflow), changed after the red run.
- `crates/am-store/tests/inbox_resolve.rs` (row 24) updated: Approval now takes `approve_once`
  and `deny`.
- The Approval route code lives in `crates/am-server/src/inbox.rs` (check-deps allows the
  Human-only resolve and store-reading routes only there); `approval.rs` holds only the
  in-flight cancel registry. `xtask/src/fixed_hosts.rs` lists the test tool's `effect.invalid`.
- Approve once is refused when the stored arguments hold a value the redaction layer would hide
  (they could not be shown exactly): conservative, Question 6. Its test,
  `arguments_the_app_cannot_show_exactly_are_not_approved` in
  `rule_10_approve_once_confirm_token.rs`, was written after the code (no red run).
- Test lists updated for the new names: `rule_11_no_engine_raise_or_resume.rs` classifies the
  four new System commands; `xtask/tests/seam_guard.rs` admits `fn approval_tools_with` as a
  fourth `ToolRunner` signature in `run.rs`.

## Verification

Workspace nextest: 3,953 run, 3,951 passed, 2 failed (the two test lists above, then fixed and
rerun green); the RULE-10 suite (rule_10_*, 21 tests), `gate_approval` (3), clippy
`-D warnings`, fmt, check-deps, seam-guard, fixed-hosts, denylist and register clean.

## Finishes

- finished 2026-12-14T19:13:33Z, source 3b8c4bf54316
