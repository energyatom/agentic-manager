---
title: 'Approve once and a paid Account probe wait for the restart after a stop that could not be saved'
type: bugfix
ticket: 40
created: '2026-12-31'
status: built
baseline_revision: '556520a11d78960cdae99729c2dbce159e4c5b56'
route: oneshot
route_source: pinned
risk: high
review: quick
review_source: pinned
lenses_ran: [quick]
review_loop_iteration: 0
followup_review_recommended: false
context: []
warnings: []
deferred: []
source_seal: 9acdefa8b53b81b37272a041258aefa18b3178c759d118524cd21c9fc9f6dd12
---

<intent-contract>

## Intent

**Problem:** After a saved Stop everything, approving an external-effect call in the Inbox and the paid probe of an Account are refused. After a stop that could not be saved they are not (DR-605): both ask the saved flag alone.

**Approach (owner, 2026-12-31):** Both also ask the one hold of story 12.32 (`UnsavedStop` in `crates/am-engine/src/scheduler.rs`), and are refused until `agentic serve` restarts. The words say that a restart ends it, never a release. Deny still works. After a saved stop the answers are as before. A run, a load or a test of a model on this Mac that a person starts is treated as today.

</intent-contract>

## Implementation Notes

No second mechanism: the hold made in `serve.rs` is given to the model desk too, and the Inbox reads it from the app's state, where 12.32 put it.

- **Approve once** (`am-server/src/inbox.rs`). The hold is asked at both steps, before the token is given and before the approval is recorded, and once more as the approved call is about to begin. A call stopped there is given back unrun, as a changed config does today. For the app's Stop all (`stop.rs`, `cancel_all`) that third check closes the gap between the recorded approval and the call: the call is in the list of running calls before the check, and the stop sets the hold before it cancels that list, so the call meets one or the other. It does not for an `agentic stop` that the server takes (`take_stop` in `scheduler.rs`): that sets the hold too, but cancels only the driver's runs, so an approved call already past the check runs on. Left as it is: the shipped app has no external-effect tool. It is registered as must-close before the first one (story 9.6, with DR-588).
- **Each way to start a paid probe.**
  - "Test this model" in the app (`model_desk.rs`): in the server's process, so it reads the shared hold.
  - `agentic accounts probe` (`accounts/probe.rs`): another process. Before it opens the project it asks the running server, as `agentic status` does (`unsaved_hold`).
- **When the server does not answer** the command goes on to open the project, which is refused while that server holds it ("already open on this Mac"). So nothing is read, reserved or sent. When the server is gone its hold is gone with it, and the probe works.
- **A stop that lands during a probe.** Each call is reserved before it is sent. With a saved stop the writer refuses the reservation; the hold is asked at the same place, so the next call is neither reserved nor sent. It is asked again once the call is reserved: the reservation may have waited behind a stop whose write failed. That call is not sent, and its reservation is settled at zero, because nothing was spent.

### Other places that ask the saved flag and not the hold

None of them is an external effect or a spend that is left open by this story.

| Place | Why it is left |
|---|---|
| `am-store/src/approval.rs` (`approve_once`, `begin`), `budget.rs` (`ReserveProbeCall`) | The writer sees only the database. Their callers ask the hold with this story. |
| `am-store/src/chains.rs` (event triggers) | Story 12.39 (DR-611). |
| `am-store/src/schedule.rs` (catch-up), `lib.rs`, `service_spend.rs`, `sources.rs` (`refuse_unless_a_persons`) | Writer backstops. The scheduler, the run driver, the Sources and the drop folders ask the hold first (12.32). |
| `am-engine/src/scheduler.rs` (`list`) | Display only: the list of schedules does not mark them as held under an unsaved stop. |
| `am-engine/src/sources.rs` (`refused_because`), `am-app/src/web_sources.rs` | The words of a refusal the writer already made; they may name `--release` when an unsaved stop lands in the middle of a start. |
| `am-app/src/resume.rs`, `run.rs` (`next_queued`) | Commands that hold the project's lock, so no server with a hold can be there. |
| `am-app/src/run.rs` (stop, status), `stop_hold.rs`, `serve.rs`, `am-server/src/stop.rs` | The stop, its release and its status themselves. |

Found beside them, asking neither: `agentic accounts test <id>` makes one paid call on a cloud Account with no stop check at all, saved or not. It opens no project by design. Not changed; for the owner and Sofia.

### Red run

All on the unchanged source, before any `src/` edit.

1. `cargo nextest run -p am-app -p am-e2e --test rule_10_approve_once_confirm_token --test probe_cloud --test serve_project --no-fail-fast -E 'test(a_paid_test_in_the_app) + test(/unsaved/) + test(/saved/) + test(stop_lands) + test(holds) + test(has_the_project_open)'` (HTTP headers and ids cut):

```
FAIL [   0.609s] ( 1/11) am-e2e::rule_10_approve_once_confirm_token a_stop_that_could_not_be_saved_holds_approve_once_until_a_restart
assertion `left == right` failed: HTTP/1.1 202 Accepted
{"expiresAt":"2026-11-23T10:02:00.000Z",...,"words":"Approve once runs fixture_send on effect.invalid once, with exactly the 87 bytes of arguments shown."}
  left: 202
 right: 409
FAIL [   0.611s] ( 2/11) am-e2e::rule_10_approve_once_confirm_token an_approval_that_is_not_written_while_the_stop_lands_names_the_stop
{"code":"internal","message":"The server could not answer this request."}
  left: 500
 right: 409
FAIL [   0.618s] ( 4/11) am-e2e::rule_10_approve_once_confirm_token an_approved_call_does_not_begin_once_an_unsaved_stop_holds
assertion `left == right` failed: {"applied":true,"item":{...,"decision":"approve_once",...}}
FAIL [   0.618s] ( 5/11) am-e2e::rule_10_approve_once_confirm_token a_token_given_before_a_stop_that_could_not_be_saved_approves_nothing
{"applied":true,"item":{...,"decision":"approve_once",...,"status":"resolved",...}}
  left: 200
 right: 409
FAIL [   0.759s] ( 7/11) am-app::probe_cloud a_cloud_probe_is_refused_while_the_server_holds_an_unsaved_stop
`in force now`: agentic: cannot open the project .../projects/unsaved: the project is already open on this Mac (pid 59355 on Test Mac, ...); close it there first. Nothing was sent and nothing was stored
FAIL [   2.552s] ( 9/11) am-app::serve_project a_paid_test_in_the_app_is_refused_after_a_stop_that_was_not_saved
{"code":"test-refused","message":"The Account 'router' is not probed: this project has not been confirmed on this Mac yet, ... No key was read, nothing was sent and nothing was stored."}
Summary [  14.876s] 11 tests run: 5 passed, 6 failed, 40 skipped
```

The five that pass are the saved stop's answers, the server that has the project open, and story 12.32's two.

2. In process, on the field this story adds. `cargo nextest run -p am-app --test model_desk --no-fail-fast`:

```
error[E0560]: struct `ModelDeskParts` has no field named `unsaved`
   --> crates/am-app/tests/model_desk.rs:141:9
error[E0560]: struct `ModelDeskParts` has no field named `unsaved`
    --> crates/am-app/tests/model_desk.rs:1365:13
error: could not compile `am-app` (test "model_desk") due to 2 previous errors
```

A first run failed twice on the tests' own setup, corrected before the run above: a second call held in one workflow is queued, and an Account off this Mac always has a key. The real-server test therefore uses a canary key in a fake store; its project is not approved, which refuses a test before the Keychain is asked.

### Red run (review of PR 403, L2)

On the source of 64f0582, before the fix. `cargo nextest run -p am-app --test model_desk --no-fail-fast -E 'test(reserved_behind)'`:

```
FAIL [   5.633s] (1/1) am-app::model_desk a_call_reserved_behind_a_stop_that_fails_is_not_sent
thread 'a_call_reserved_behind_a_stop_that_fails_is_not_sent' panicked at crates/am-app/tests/model_desk.rs:1528:5:
nothing is sent
Summary [   5.636s] 1 test run: 0 passed, 1 failed, 33 skipped
```

The stop's write really fails there: another connection holds the database past the store's 5 s wait, with the reservation queued behind the stop.

## Plan Change Log

- Reopened for the verify-only review of PR 403 (64f0582). L2: the hold is asked again after a probe's call is reserved and before it is sent. L1: the words on an approved call and the hold corrected, no code change.

## Review Triage Log

Quick lens, by the builder over the diff. A separate verify-only review (money) follows on the PR.

- Low, left: a probe's call already sent when an unsaved stop lands is not cancelled; its next call is not made. A saved stop does the same today.
- Low, left: when the stop lands between the recorded approval and the call, the answer is 200 with `applied: false`, and the Failure item says that the call did not run. It does not name the stop, as for a changed config today.
- Verify-only review of PR 403, L2, fixed: a probe's call reserved behind a stop whose write fails is not sent. What is left: the hold is set by the stop's own thread just after its write is refused, so a reservation that commits before that thread runs could still send one call.
- Verify-only review of PR 403, L1, words only: see Approve once above.
- Checked, nothing to do: the check of a new key asks only for the provider's list of models, which costs nothing.

## Verification

- The six test files of this story: 87 passed (`rule_10_approve_once_confirm_token`, `rule_10_approve_once_owner_child`, `rule_11_stop_unsaved`, `probe_cloud`, `serve_project`, `model_desk`).
- `cargo nextest run -p am-server -p am-app -p am-engine -p am-store`: 2581 passed, 1 skipped.
- `cargo clippy -p am-server -p am-app -p am-e2e --all-targets -- -D warnings`: clean. `xtask check-deps`: clean.
- After the review fix: `model_desk`, `probe_cloud` and `rule_10_approve_once_confirm_token`, 61 passed; clippy on am-server and am-app clean.
- No Cargo.toml, licence, API type or migration changes. The full gate runs in the commit.

## Finishes

- finished 2026-12-31T16:49:26Z, source a2a1c02d69a6
- finished 2026-12-31T17:11:37Z, source 9acdefa8b53b
