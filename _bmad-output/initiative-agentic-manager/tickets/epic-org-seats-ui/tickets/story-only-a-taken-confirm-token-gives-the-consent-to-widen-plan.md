---
title: 'Only a taken confirm token gives the consent to widen'
type: refactor
ticket: '44'
created: '2026-12-30'
status: built
baseline_revision: 'd0271eeacae6ecbce5d1b9f4aae405db3c386a8e'
route: oneshot
route_source: auto
risk: high
review: quick
review_source: pinned
lenses_ran: ['quick']
review_loop_iteration: 0
followup_review_recommended: false
context: ['{project-root}/AGENTS.md', '{project-root}/docs/owner-standing-rules.md']
warnings: []
deferred: []
source_seal: 1f7e1467fcb28d7a36390983ec0b79a556c9f09e6150b1f8f63196aa3978baa7
---

<intent-contract>

## Intent

**Problem:** Four route files of am-server take a confirm token, get a yes or no, and then build the `WideningConsent` themselves. `cargo xtask check-deps` can only list the files that may do so, so nothing proves that the token was taken first (DR-527).

**Approach:** The confirm registry's take gives the consent, for the list of widenings the token was issued for, or nothing. `confirm.rs` becomes the one place in am-server that may build a consent, and the four route files leave the check's list. What a person sees, the routes, their answers, and the token's life, single use and binding stay as they are.

</intent-contract>

## Implementation Notes

Oneshot: about 100 lines of source in am-server and xtask, no new dependency, no hook file.

- The registry keeps the widening list itself beside the token. `issue_widening(req, widenings, now)` holds it, and `take_widening(token, req, widenings, now)` answers `Option<WideningConsent>`, built from the held list and only when the caller's list, found again on call 2, is equal to it, order included (as the fingerprint was). A caller cannot take a token for one list and get a consent for another.
- The four routes no longer put a fingerprint of the list in the token's `decision`; the registry compares the list. The import route keeps its plan's own fingerprint, which binds the files.
- The two kinds of token are not exchanged: a token issued by `issue` never gives a consent, and one issued by `issue_widening` is no yes to `take`. Each try uses the token up. Accounts, Inbox decisions, runs, Reload and config update keep `issue` and `take`.
- The registry is private to am-server and tests come before any `src/` change, so `crates/am-server/tests/confirm_consent.rs` compiles `confirm.rs` and `secret.rs` as its own modules. Their few unit tests run in that binary once more.

### Red run

2026-12-30, before any source change (compiler notes cut, nothing else).

`cargo nextest run -p xtask --test check_deps_widening --no-fail-fast`

```
        FAIL [   0.602s] (1/3) xtask::check_deps_widening the_allowed_sites_pass
    thread 'the_allowed_sites_pass' (56891650) panicked at xtask/tests/check_deps_widening.rs:77:5:
    crates/am-server/src/confirm.rs:2: builds a WideningConsent with listed; the person's confirmation of a widening write is made only where it is taken: `listed` by the API's Proposal routes after the confirm token bound to that list is taken, `typed_account_ids` by the CLI Account commands after the typed id (AD-15, DR-375)
    check-deps: FAILED with 1 finding(s)
        FAIL [   0.818s] (2/3) xtask::check_deps_widening a_consent_built_in_a_route_is_a_finding
    thread 'a_consent_built_in_a_route_is_a_finding' (56891645) panicked at xtask/tests/check_deps_widening.rs:100:5:
    no finding for ["crates/am-server/src/proposal.rs", "crates/am-server/src/import.rs", "crates/am-server/src/models.rs", "crates/am-server/src/seat_access.rs"]
     Summary [   1.000s] 3 tests run: 1 passed, 2 failed, 0 skipped
error: test run failed
```

`cargo nextest run -p am-server --test confirm_consent`

```
error[E0599]: no method named `take_widening` found for struct `confirm::Registry` in the current scope
   --> crates/am-server/tests/confirm_consent.rs:144:18
error[E0599]: no method named `take_widening` found for struct `confirm::Registry` in the current scope
   --> crates/am-server/tests/confirm_consent.rs:171:18
error[E0599]: no method named `take_widening` found for struct `confirm::Registry` in the current scope
   --> crates/am-server/tests/confirm_consent.rs:224:18
error: could not compile `am-server` (test "confirm_consent") due to 13 previous errors
```

## Plan Change Log

## Review Triage Log

### 2026-12-30 — Review pass
- verdicts: 4 findings — high 0, medium 0, low 4, false 0, maybe-false 0
- findings:
  - `[low]` `[patch]` `proposal.rs`, `ProposalApplier::apply`: the comment said this module mints the consent — reworded.
  - `[low]` `[patch]` `am-app/src/import_apply.rs`, module comment: "the consent the route minted" — reworded.
  - `[low]` `[patch]` `am-domain/src/widening.rs`, `fingerprint`: the comment said an apply's token is bound to it — it now names Reload's token and an import's plan, which still are.
  - `[low]` `[patch]` `check_deps_widening.rs`, a fixture's comment: "the consent the route made" — reworded.

The reviewer read the changed files against the main checkout, with no diff file: a hook had refused the command that prints the diff (see below).

## Verification

**Commands:**
- `cargo nextest run -p xtask -p am-server --no-fail-fast` -- 428 passed, the route tests unchanged
- `cargo nextest run -p am-e2e -E 'binary(/widening_/)' --no-fail-fast` -- 121 passed, the trust tests unchanged
- `cargo xtask check-deps` -- passes with the short list

These ran before the review's comment fixes; the commit's gate runs everything again.

The ticket's search for `WideningConsent::listed` in shipped files was not run as a text search: a hook refused the command (it took the name for a git transport address), and no other command was used in its place. `check-deps` reads every shipped file for that call and passes with only the two files allowed.

## Auto Run Result

- Change: taking a widening's confirm token gives the consent for the list the token was issued for; only `confirm.rs` in am-server may build one. DR-527 is closed.
- Files: `crates/am-server/src/{confirm,proposal,import,models,seat_access}.rs`; `xtask/src/deps.rs` (the list and its message); comments in `crates/am-domain/src/widening.rs` and `crates/am-app/src/import_apply.rs`; tests `crates/am-server/tests/confirm_consent.rs` and `xtask/tests/check_deps_widening.rs`; `docs/deferred-register.md`.
- Review: 4 low findings, all comments, all patched; none deferred or rejected. No follow-up review recommended by this workflow; the owner's rule asks for a verify-only pass, since an xtask check and a confirmation flow changed.
- Residual: the check goes by file, so inside `confirm.rs` itself the order (take, then consent) rests on its code and `confirm_consent.rs`.

## Finishes

- finished 2026-12-29T20:44:13Z, source 1f7e1467fcb2
