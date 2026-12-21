---
title: 'Test: changing call_timeouts is not widening'
type: feature
ticket: '46'
created: '2026-12-21'
status: built
baseline_revision: 'e1a147e'
route: full
route_source: auto
risk: low
review: 'none'
review_source: 'pinned'
lenses_ran: []
review_loop_iteration: 0
followup_review_recommended: false
context:
  - '{project-root}/_bmad-output/initiative-agentic-manager/architecture-agentic-manager/architecture-agentic-manager.md'
warnings: []
deferred: []
source_seal: df81dd6bddab8f2ee746a7abe6f5bb4c9d1940fd3bcedc69f541dd2c1b04c39b
---

<intent-contract>

## Intent

**Problem:** `call_timeouts` (the user Accounts file's map of call limits for local Accounts) is classified not-widening only by a doc comment in `user_accounts.rs`; no test names it (register DR-300).

**Approach:** Test-only, in `am-config`: `tests/widening_call_timeouts.rs` drives the user-file writer's classifier (`classify_edit`, the path `accounts_widening` answers) with edits that add, raise and lower `call_timeouts` entries and shows none is widening and each is written with no confirmation; an edit that also changes an Account's `base_url` or `secret_ref` is still `account_moved` / `account_key_state`. No production file changes.

## Boundaries & Constraints

**Always:** Tests only; the classifier, `user_accounts.rs`, every AD and the sample stay as they are.

**Never:** change the classifier. If the test cannot pass on the classifier as it is, stop and report to Sofia (REPLAN).

</intent-contract>

## Tasks

- T1 `tests/widening_call_timeouts.rs`: two tests as above.
- T2 Mutation check (temporary, restored, not committed): make the user-file classifier report a widening when the `call_timeouts` text differs; the first test must fail.
- T3 Register: DR-300 closed with the PR number.

### Red run

This story adds tests for behaviour that already holds, so the tests pass on the classifier as it stands; the red run is the mutation check the ticket asks for (a temporary edit to `crates/am-config/src/writer/guard.rs` that makes a `call_timeouts` change widening, restored afterwards). Run with the mutation in place (guard.rs's user-file branch pushed an `AccountMoved` widening named `call_timeouts` whenever the text after `call_timeouts:` differed), then `git checkout` restored the file:

```text
Summary [   0.013s] 2 tests run: 0 passed, 2 failed, 0 skipped
FAIL am-config::widening_call_timeouts a_base_url_or_key_change_beside_a_timeout_change_is_still_widening
  assertion `left == right` failed: [Widening { kind: AccountMoved, ... subject: "second-desk" ... }, Widening { kind: AccountMoved, ... subject: "call_timeouts", sentence: "MUTATION" }]
  left: 2  right: 1
FAIL am-config::widening_call_timeouts adding_raising_or_lowering_an_entry_is_not_widening
  add one for a reserved local Account: [Widening { kind: AccountMoved, file: "accounts.yaml", subject: "call_timeouts", value: "", sentence: "MUTATION" }]
```

Without the mutation both tests pass (2 passed).

## Finishes

- finished 2026-12-21T04:37:50Z, source df81dd6bddab
