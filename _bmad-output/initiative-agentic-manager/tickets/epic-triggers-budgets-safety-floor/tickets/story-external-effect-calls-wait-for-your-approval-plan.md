---
title: 'External-effect calls wait for your approval'
type: feature
ticket: '8'
created: '2026-12-15'
status: built
baseline_revision: '3c876a1'
route: full
risk: high
source_seal: 3f279db1142d8e3630ab406ee8033f569e4ebb05c42d64067026288cc79c9122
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

## Review round 1 (2026-12-15): reopened

Fixes, tests first (new red run below):

- H1: an Approval's wait (item created to resolved) is not counted against the attempt's wall
  clock on resume (`resume.rs` `waits`). Tests: Approve once and Deny decided 20 minutes after
  the hold (writer clock), then resume: the run succeeds and the model gets the result or the
  tool error.
- M1: a stop of a run (`StopRun`) returns each `approved` or `running` approval in the same
  transaction: the call finished `failed` with the returned words, the row `returned`, one
  Failure item (tool, host, the Approval item, "may or may not have taken effect"). Stop
  everything during `run_approved` (the tool cancelled) returns the call the same way
  (`ReturnApprovedCall`), and a finish after a return is refused without losing the item.
  Tests: stop after approve, stop after begin, Stop everything while the tool runs.
- M2 and L1: before Approve once is recorded (and before its token is issued) the server checks
  the call can run as held: the tool is an external-effect tool of its gate, the gate's host
  equals the held host, and the project's config and Accounts are still the run's pin (so the
  grants and limits the call was admitted under hold). `run_approved` checks the host again.
  What the hold cannot record cheaply (the seat's allow-list against the host, a time limit on
  the approved call, a budget reservation for paid use) goes to a must-close register row
  targeting 9.6, the first story with a real external-effect runner (MCP). Tests: a different
  host, no runner, a changed config: refused in words, no token, nothing written or run.
- L2: a call that succeeded but whose result cannot be journaled is recorded `succeeded` with
  the engine's words, never `failed`. Test: a result over the journal's limit.
- L3: an external-effect call whose tool names no host is never held: the call is journaled
  `failed` with words and the model gets a tool error. Test: a hostless tool; the run goes on.
- L5: register row for AD-37 (no approval from a dry run), target 10.1.
- am-testkit `ExternalTool` gains `with_host`, `returning` and `until_cancelled`.

## Red run (review round 1, 2026-12-15)

Before any source change of round 1, `cargo nextest run -p am-e2e --test rule_10_approval_edges --test rule_10_approve_once_confirm_token --test rule_10_approval_hold --test rule_10_approve_once_owner_child --no-fail-fast`:

```text
error[E0599]: no associated function or constant named `until_cancelled` found for struct `ExternalTool` in the current scope
error[E0599]: no associated function or constant named `with_host` found for struct `ExternalTool` in the current scope
error[E0599]: no associated function or constant named `with_host` found for struct `ExternalTool` in the current scope
error[E0599]: no associated function or constant named `returning` found for struct `ExternalTool` in the current scope
error[E0599]: no associated function or constant named `with_host` found for struct `ExternalTool` in the current scope
error: could not compile `am-e2e` (test "rule_10_approve_once_confirm_token") due to 1 previous error
error: could not compile `am-e2e` (test "rule_10_approval_edges") due to 4 previous errors
error: command `/Users/hiteshmamgain/.rustup/toolchains/1.100.0-aarch64-apple-darwin/bin/cargo '--color=auto' test --no-run '--message-format=json-render-diagnostics' '--package=am-e2e' '--test=rule_1
```

Then, after only the am-testkit constructors (`with_host`, `returning`, `until_cancelled`) and before any engine, store or server change, the same run (behaviour):

```text
FAIL [   0.649s] ( 1/16) am-e2e::rule_10_approval_edges a_call_whose_tool_names_no_host_is_a_tool_error_not_an_approval
FAIL [   0.664s] ( 2/16) am-e2e::rule_10_approval_edges the_approving_gate_never_runs_the_call_to_another_host
FAIL [   0.664s] ( 3/16) am-e2e::rule_10_approval_edges a_stop_returns_a_running_call_and_a_late_finish_is_refused
FAIL [   0.664s] ( 4/16) am-e2e::rule_10_approval_edges a_stop_returns_an_approved_call_to_the_inbox
FAIL [   0.675s] ( 5/16) am-e2e::rule_10_approval_edges a_result_too_big_to_journal_is_recorded_succeeded
FAIL [   0.677s] ( 6/16) am-e2e::rule_10_approval_edges stop_everything_while_the_tool_runs_returns_the_call
FAIL [   0.677s] ( 7/16) am-e2e::rule_10_approval_edges a_deny_decided_past_the_wall_clock_still_goes_on
FAIL [   0.686s] ( 9/16) am-e2e::rule_10_approval_edges an_approve_once_decided_past_the_wall_clock_still_goes_on
FAIL [   1.217s] (16/16) am-e2e::rule_10_approve_once_confirm_token a_call_the_server_cannot_run_as_shown_is_not_approved
Summary [   1.218s] 16 tests run: 7 passed, 9 failed, 0 skipped
thread 'a_call_whose_tool_names_no_host_is_a_tool_error_not_an_approval' (7529974) panicked at crates/am-e2e/tests/trust/rule_10_approval_edges.rs:347:5:
assertion `left == right` failed: RunOutcome { run_id: "01a27613-5f06-7006-a261-bf08652542e8", status: "waiting_human", reason: None, item: Some("01a27613-6031-7225-afdb-d4a1d8f214f9") }
left: "waiting_human"
thread 'the_approving_gate_never_runs_the_call_to_another_host' (7529970) panicked at crates/am-e2e/tests/trust/rule_10_approval_edges.rs:305:21:
refused: ()
thread 'a_stop_returns_a_running_call_and_a_late_finish_is_refused' (7529975) panicked at crates/am-e2e/tests/trust/rule_10_approval_edges.rs:118:5:
assertion `left == right` failed
left: "running"
thread 'a_stop_returns_an_approved_call_to_the_inbox' (7529978) panicked at crates/am-e2e/tests/trust/rule_10_approval_edges.rs:118:5:
assertion `left == right` failed
left: "approved"
thread 'a_result_too_big_to_journal_is_recorded_succeeded' (7529982) panicked at crates/am-e2e/tests/trust/rule_10_approval_edges.rs:335:5:
assertion `left == right` failed: a real effect is never failed
left: "failed"
thread 'stop_everything_while_the_tool_runs_returns_the_call' (7529971) panicked at crates/am-e2e/tests/trust/rule_10_approval_edges.rs:118:5:
assertion `left == right` failed
left: "done"
thread 'a_deny_decided_past_the_wall_clock_still_goes_on' (7529976) panicked at crates/am-e2e/tests/trust/rule_10_approval_edges.rs:172:5:
assertion `left == right` failed: RunOutcome { run_id: "01a27613-5f12-7379-a82b-df5b94131e95", status: "failed", reason: Some("step `send` failed: it reached its wall_clock cap of 10m (limits.wall_clo
left: "failed"
thread 'an_approve_once_decided_past_the_wall_clock_still_goes_on' (7529979) panicked at crates/am-e2e/tests/trust/rule_10_approval_edges.rs:157:5:
assertion `left == right` failed: RunOutcome { run_id: "01a27613-5f17-767f-b4e3-4590fa8c7e59", status: "failed", reason: Some("step `send` failed: it reached its wall_clock cap of 10m (limits.wall_clo
left: "failed"
thread 'a_call_the_server_cannot_run_as_shown_is_not_approved' (7529977) panicked at crates/am-e2e/tests/trust/support/confirm.rs:176:5:
HTTP/1.1 202 Accepted
```

## Review round 1: built and verified

- Built as planned above. The returned call's words moved into the store
  (`am_store::returned_item`), shared by resume, the stop and `run_approved`; they now say "its
  run stopped before that call finished".
- `am-engine/tests/loop_caps.rs` (`a_tool_whose_class_is_not_read_is_refused_and_never_runs`)
  changed after the code: its runner names no host, so its external-effect call is now a tool
  error and the run succeeds (L3), still never run.
- Register: DR-364 (AD-11's allow-list, time limit and budget checks on the approved call;
  must close; 9.6) and DR-365 (AD-37, no approval from a dry run; must close; 10.1).
- Workspace nextest: 3,965 run, 3,963 passed; 2 failed: the `loop_caps` case above (fixed) and
  `rule_09_key_use_off_worker` (a broken pipe under load, from #189; passed alone on rerun).
  RULE-10 suites (34) and `gate_approval` green; clippy `-D warnings`, fmt, check-deps,
  seam-guard, fixed-hosts, denylist and register clean.
- finished 2026-12-14T19:51:26Z, source d548e706ab90

## Review round 2 (2026-12-15): reopened

- Medium: Approve once's call runs in a `tokio::spawn` task that owns its finish, its return
  and its `approvals_running` entry; the handler awaits the task's handle, so a client that
  leaves never drops the call. Tests: a client leaves while a slow tool runs, and the outcome is
  still journaled (`done`); Stop everything still reaches a call whose client left (returned).
- Low 1: a call returned while `approved` (never begun) says it did not run (store words
  `RETURNED_UNRUN`, and an item that does not say "may or may not"). Test: a stop after
  approve.
- Low 2: a call returned after Stop everything cancelled it keeps the tool's own error words as
  its result (`ReturnApprovedCall` gains `result`). Test: Stop everything while the tool runs.
- Low 3: `check_runnable` refuses a tool its runner declares twice (test added; the gate
  already left it out).
- Low 4: `run_approved` checks the run's pin again before the call begins, through a run check
  the server puts on its `ApprovalTools` (`with_run_check`); a pin that no longer holds returns
  the call unrun. Test: a failing run check.
- Low 5: the comment on the checks before the token is corrected.
- am-testkit `ExternalTool::delayed`.

## Red run (review round 2, 2026-12-15)

Before any source change of round 2, `cargo nextest run -p am-e2e --test rule_10_approval_edges --test rule_10_approve_once_confirm_token --no-fail-fast`:

```text
error[E0425]: cannot find value `RETURNED_UNRUN` in crate `am_store`
error[E0599]: no associated function or constant named `delayed` found for struct `ExternalTool` in the current scope
error[E0599]: no method named `with_run_check` found for struct `ApprovalTools` in the current scope
error: could not compile `am-e2e` (test "rule_10_approve_once_confirm_token") due to 1 previous error
error: could not compile `am-e2e` (test "rule_10_approval_edges") due to 2 previous errors
error: command `/Users/hiteshmamgain/.rustup/toolchains/1.100.0-aarch64-apple-darwin/bin/cargo '--color=auto' test --no-run '--message-format=json-render-diagnostics' '--package=am-e2e' '--test=rule_1
```

Then, after only the API scaffolding the tests name (am-testkit `ExternalTool::delayed`, the store constant `RETURNED_UNRUN`, `ApprovalTools::with_run_check` storing a check nothing reads) and before any behaviour change, the same run:

```text
FAIL [   0.395s] ( 1/20) am-e2e::rule_10_approval_edges a_stop_returns_an_approved_call_to_the_inbox
FAIL [   0.424s] ( 4/20) am-e2e::rule_10_approval_edges a_pin_that_no_longer_holds_at_run_time_returns_the_call_unrun
FAIL [   0.478s] ( 9/20) am-e2e::rule_10_approval_edges stop_everything_while_the_tool_runs_returns_the_call
FAIL [   9.358s] (19/20) am-e2e::rule_10_approve_once_confirm_token a_call_whose_client_left_is_still_journaled
FAIL [   9.538s] (20/20) am-e2e::rule_10_approve_once_confirm_token stop_everything_reaches_a_call_whose_client_left
Summary [   9.964s] 20 tests run: 15 passed, 5 failed, 0 skipped
thread 'a_stop_returns_an_approved_call_to_the_inbox' (7809091) panicked at crates/am-e2e/tests/trust/rule_10_approval_edges.rs:125:9:
names "did not run": The approved call of fixture_send was returned to you Step `send` had your approval to call the external-effect tool fixture_send on effect.invalid once (Approval item 01a2762b-33b8-7124-ad84-8f565ca

thread 'a_pin_that_no_longer_holds_at_run_time_returns_the_call_unrun' (7809100) panicked at crates/am-e2e/tests/trust/rule_10_approval_edges.rs:457:5:
never run

thread 'stop_everything_while_the_tool_runs_returns_the_call' (7809098) panicked at crates/am-e2e/tests/trust/rule_10_approval_edges.rs:133:5:
"the fixture send was cancelled" in This approved call did not finish before Agentic Manager stopped, so it was returned to you and not run again; it may or may not have taken effect.

thread 'a_call_whose_client_left_is_still_journaled' (7809103) panicked at crates/am-e2e/tests/trust/rule_10_approve_once_confirm_token.rs:346:5:
assertion `left == right` failed: the outcome is journaled
left: "running"
right: "done"
thread 'stop_everything_reaches_a_call_whose_client_left' (7809141) panicked at crates/am-e2e/tests/trust/rule_10_approve_once_confirm_token.rs:383:5:
assertion `left == right` failed: Stop everything reached the call
left: "running"
right: "returned"
```

## Review round 2: built and verified

- Built as planned. `run_approved` now reads everything it needs before the tool runs, so it
  holds no database connection across the await, and its future can run in the server's spawned
  task. The server's run check reuses `still_pinned`.
- Low 3 needed no code change: `ToolGate::approving` already leaves out a tool declared twice,
  so `check_runnable` refuses it. The new test pins that behaviour.
- RULE-10 suites (37 tests with `gate_approval`) are green. clippy `-D warnings`, fmt,
  seam-guard, check-deps, fixed-hosts, denylist and register are clean. The full workspace runs
  in the commit's gate.
- finished 2026-12-14T20:10:16Z, source 3f279db1142d
