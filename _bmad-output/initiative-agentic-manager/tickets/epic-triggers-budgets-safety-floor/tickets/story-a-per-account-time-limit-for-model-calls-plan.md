---
title: 'A per-Account time limit for model calls'
type: feature
ticket: '25'
created: '2026-12-08'
status: built
baseline_revision: '7aa5597'
route: full
route_source: auto
risk: medium
review: 'none'
review_source: 'pinned'
lenses_ran: []
review_loop_iteration: 0
followup_review_recommended: true
context:
  - '{project-root}/_bmad-output/initiative-agentic-manager/architecture-agentic-manager/architecture-agentic-manager.md'
warnings: [oversized]
deferred: []
---

<intent-contract>

## Intent

**Problem:** Every model call is cut at one fixed 180 s (`PER_CALL_LIMIT`, am-engine), so a slow local model fails a step that would have finished (runs `01a25170-…` and the 2026-12-08 `local-ollama` `qwen3.5:4b` branch call).

**Approach:** Per AD-19 *Per-call limit* and AD-31 *Call time limits* (amended 2026-12-07): the user Accounts file takes a top-level `call_timeouts` map for local Accounts (default 10 minutes, 30 s to 60 min); cloud Accounts keep 180 s; the step's wall clock (or a review's `timeout`) still applies; the timeout words name the limit and its length; am-net's Account idle limit is raised to the call limit for a local Account.

## Boundaries & Constraints

**Always:** A local Account is `local-lmstudio`, `local-ollama`, or a listed keyless `openai-compatible` Account at `http://127.0.0.1:<port>`. A keyed loopback Account is not local. The limit comes from the Accounts file the run pinned. A tie goes to the step's own limit. A fallback uses its own Account's limit. Words never echo an unknown key. Not widening.

**Never:** a provider adapter reading or setting a timeout; a change to Test this model or calls outside a step; a lower or removed idle limit anywhere; an idle limit raised for a non-loopback target; a change to the sample, an AD or a ticket; a new dependency.

## I/O & Edge-Case Matrix

| Scenario | Input / State | Expected | Error handling |
|----------|---------------|----------|----------------|
| Local default | no `call_timeouts`, step wall clock 30m | call ends at 10 minutes | words "timed out at this Account's call limit of 10 minutes" |
| Cloud | any | ends at 180 s | "... call limit of 3 minutes" |
| Entry | `local-ollama: 20m`, wall 30m | ends at 20 minutes | words name 20 minutes |
| Range | `30s`, `60m` | accepted | `29s`, `61m`, `0`, bare number, word: refused naming "30 seconds to 60 minutes" |
| Keys | cloud, keyed loopback, unlisted id | refused at the line | unlisted id not echoed; `accounts:` entry for a reserved id still refused |
| Both defaults | wall 10m, local | ends at the wall clock | words name the wall clock (limits.wall_clock, 10m); no switch |
| Shorter step | wall 5m, limit 20m | ends at 5m | names the wall clock |
| Review | review `timeout` shorter than the limit | ends at the review timeout | names the review's timeout |
| Fallback | local times out, cloud fallback hangs | cloud ends at 180 s | each named with its own limit |
| Idle | local, silent 6 min, limit 10m | not cut by am-net | cloud silent 300 s still cut |
| Pinning | file edited mid-run | that run keeps its limit; the next uses the new | |
| Account edits | remove, add a key, move off loopback | entry dropped in the same edit and History entry | |

</intent-contract>

## Code Map

- `crates/am-config/src/kinds.rs` -- `ACCOUNTS_KEYS`, `local_windows` (pattern for the new `call_timeouts` loader).
- `crates/am-config/src/user_accounts.rs` -- `UserAccounts`, `hide_text` word lists, module doc (not-widening record).
- `crates/am-config/src/account_edit.rs` -- `accounts_file`, `remove_account_edit`, `change_account_edit` (drop the entry in the same edit).
- `crates/am-domain/src/net.rs` -- `EgressDirectory` (new `account_idle_limit`, default `None`).
- `crates/am-net/src/lib.rs` -- `capped` / `CappedBody` idle limit; raise only for an Account on 127.0.0.1.
- `crates/am-engine/src/run.rs` -- `PER_CALL_LIMIT`, `call_within`, `try_chain` timeout arms, `RunPlan`.
- `crates/am-engine/src/review.rs` -- "its time ran out" words.
- `crates/am-store/src/lib.rs`, `tries.rs` -- one new command `CallCut` (audit words, and a run-log line for a wall-clock cut); trigger `model_calls_left_once` (0015) allows a first `left_words` on an open call.
- `crates/am-app/src/run.rs`, `gate.rs`, `providers.rs`, `egress.rs` -- `PinnedAccounts`, `RunWiring`, `ProjectDirectory`, `plan_of`.
- Not changed: am-providers, `am_engine::probe`, `LocalAccountsOnly`, the sample, migrations.

## Tasks & Acceptance

**Execution:**
- [x] tests (outside `src/`) for every matrix row; rewrite the two older "timed out" assertions (`am-engine/tests/fallback_chain.rs`, `am-app/tests/run_fallback_cli.rs`) -- red run first
- [x] am-config: loader, `call_limit(s)`, edits, classification note
- [x] am-store: `CallCut`
- [x] am-engine: `RunPlan.call_limits`, words, audit
- [x] am-domain + am-net: idle raise
- [x] am-app: pinned limits into the plan and the run's directory
- [x] `docs/deferred-register.md`: row for 4.17 to classify `call_timeouts`

**Acceptance Criteria:**
- Given the ticket's verify (1) to (10), when `just check` and `just golden` run, then both pass.

## Design Notes

- The limits travel as `RunPlan.call_limits` (Account id to limit), looked up by the link's `account`, as the window is. A field on `ModelLink` and `StepPlan` would have meant about 100 test literal edits for the same behaviour. An id not in the map gets 180 s (the safe side).
- am-net learns the idle limit from its one `EgressDirectory`, so no request or adapter carries it. It is `max(300 s, limit)` and only for a 127.0.0.1 target.
- `am_config::is_widening` does not exist until 4.17. As with `local_windows`, the classification is recorded in the module doc and the deferred register; the tests prove no confirmation or refusal meets a `call_timeouts` change. No second classifier is added.
- Audit: `model_call.settled` holds no words and `model.fallback_used` exists only on a switch, so every call a limit ends also writes `model_call.cut_off` with the engine's words.
- Run log: a call-limit cut has its 3.8 left line. A wall-clock cut had none (and a branch raises no item of its own), so `CallCut` writes that line.
- Wall-clock words keep the engine's existing form (`10m (limits.wall_clock)`); the call-limit words follow the ticket's example (`20 minutes`).
- The fan-in's join `timeout` words ("timed out") are not a call limit and are unchanged.
- bmad-build-auto's full route asks for two blocking subagents. This harness only starts background agents, so this session did both phases itself, keeping the gate (red run logged before any `src/` change). Review is `none`: the manager dispatches it.

## Implementation Notes

### Red run

2026-12-08, before any `src/` change (`git status` showed test files, `am-e2e/Cargo.toml` and this plan only). Each target fails to compile on the missing API:

```text
cargo test --no-run -p am-config --test call_timeouts
  error[E0432]: unresolved import `am_config::LOCAL_CALL_LIMIT`
  error[E0599]: no method named `call_limit` found for struct `UserAccounts`   (x10)
  error[E0599]: no method named `call_limits` found for struct `UserAccounts`  (x3)
  could not compile `am-config` (test "call_timeouts") due to 14 previous errors
cargo test --no-run -p am-engine --test call_limit
  error[E0560]: struct `RunPlan` has no field named `call_limits`              (x2)
cargo test --no-run -p am-app --test call_limit_cli
  error[E0560]: struct `RunPlan` has no field named `call_limits`
  error[E0599]: no method named `account_idle_limit` found for `Arc<dyn EgressDirectory>` (x3)
cargo test --no-run -p am-e2e --test call_limit_review
  error[E0560]: struct `RunPlan` has no field named `call_limits`              (x2)
cargo test --no-run -p am-e2e --test rule_09_requests
  error[E0407]: method `account_idle_limit` is not a member of trait `EgressDirectory`
cargo test -p am-app --test run_fallback_cli a_timeout_switches
  error[E0560]: struct `RunPlan` has no field named `call_limits`
```

Rewritten older assertions (the bare "timed out" words): `am-engine/tests/fallback_chain.rs` row 5 and `am-app/tests/run_fallback_cli.rs` AC 1 (its `hello` step now allows 30m, since a local Account's 10 minutes ties with the default wall clock).

### Built

- Implemented as the Code Map lists; no migration, no dependency, no change to am-providers or the sample.
- One test of this story was corrected after its first green attempt, setup only: the fan-out branch wall-clock case used 10 minutes, but `support/fanout.rs`'s join times out at 60 s, so the branch's wall clock is now 45 s there.
- Effective ceiling of an F1 branch step on default settings: 10 minutes per branch attempt (the step's `wall_clock`, which wins the tie with a local Account's limit), inside the join's 30m `timeout`. A local Account runs one call at a time and each branch's clock runs while it queues.

### Not covered, for the manager

- `am_config::is_widening` does not exist until 4.17: verify (8) is shown as no confirmation and no refusal, plus DR-298.
- An Undo of an Account remove or key change is refused by the existing writer guard, so "an Undo of it restores both" cannot happen today.
- The fan-in join's own "timed out" words are unchanged: the join's `timeout` is not a model call's limit. A branch ended by its limit names it in its run-log line and audit entry.

## Plan Change Log

## Review Triage Log

## Verification

**Commands:**
- `just check` -- expected: green
- `just golden` -- expected: green

## Auto Run Result

- **Summary:** each model call of a step attempt ends at its Account's limit (local: `call_timeouts`, default 10 minutes; cloud: 180 s) or at the step's own limit, whichever is first; the words name which. am-net waits at least that long on a silent reply from 127.0.0.1.
- **Review:** none in this run (pinned); the manager dispatches it.
- **Follow-up review recommended:** true. Unreviewed: the egress idle limit, the new writer command and the Accounts-file edits.
- **Verification:** `just check` exit 0 (nextest 3,334 passed, 8 skipped); `just golden` exit 0 (17 passed). `/verify`: build PASS, lint PASS, tests TOO_BROAD (378 test files selected, over its 300 limit).
- **Residual risks:** those under "Not covered, for the manager".
