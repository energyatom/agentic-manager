---
title: 'Refactor sweep'
type: chore
ticket: '12'
created: '2026-12-20'
status: built
baseline_revision: 'ba34eab'
route: full
route_source: auto
risk: low
review: quick
review_source: pinned
context:
  - '{project-root}/AGENTS.md'
  - '{project-root}/docs/owner-standing-rules.md'
source_seal: 258dce89d7a58971d8c0ea2c1ccb31976a404b3e43f7d77233f70261fd8145a9
---

<intent-contract>

## Intent

**Problem:** Ticket 4.12 is cleanup only: no new behaviour, no migration, no public API change, no config field. Every story in its `after` list is on main (4.1 to 4.11, 4.14 to 4.20, 4.27 to 4.34 incl. 4.14 and 4.27), so nothing is skipped for a missing dependency.

**Approach:** Scoped from the register's open rows and the epic's plans. Almost every open row is a behaviour change, a feature, or touches a security rule (taint, redaction, widening, secrets, sandbox, egress); those are NOT done and are named in the PR body as questions. What is mechanical and verified:

1. `am-engine/src/schema.rs` had a private `one_line` identical to `prompt::one_line` (same crate, same body); it now calls `crate::prompt::one_line`.
2. `am-app/tests/review_cli.rs`: `ReviewLines.review` was never read (`#[allow(dead_code)]`); the field and its allow are gone.
3. Two stale comments about story 4.7 ("builds it for each Extractor", "Nothing here extracts yet") in `am-app/src/extract.rs` and `am-app/src/main.rs`; 4.7 is merged and `main.rs` and `drop_watch.rs` build each Extractor through `isolated_command`.

**Not done (question in the PR body):** the architect's read-only Validate pass of the spine against the built code (ticket verify) needs Winston (`bmad-architecture`); this builder did not run it, so no drift rows were added. Other `one_line` helpers (six copies) differ in escaping and caps and sit on untrusted-text paths: left alone.

## Boundaries & Constraints

**Always:** behaviour-preserving; the existing suites are the net. **Never:** touch `crates/am-domain/src/redaction.rs` or `crates/am-e2e/tests/trust/rule_12_stream.rs` (PR 229); no AD, ticket, config or migration change; no new crate.

</intent-contract>

## Tasks & Acceptance

- [ ] `crates/am-engine/tests/sweep_one_line.rs`: pins `prompt::one_line`'s words (passes before and after) and a source guard that `schema.rs` has no `fn one_line` (red now).
- [ ] The three items above.

## Red run

A sweep has no new behaviour, so only the guard is red; the characterisation test passes before and after (stated plainly). Command: `cargo nextest run -p am-engine --test sweep_one_line --no-fail-fast`, before any `src/` change:

```
        PASS [   0.015s] (1/2) am-engine::sweep_one_line one_line_writes_hidden_characters_and_flattens_newlines_and_tabs
        FAIL [   0.016s] (2/2) am-engine::sweep_one_line schema_rs_has_no_one_line_of_its_own
    test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 1 filtered out; finished in 0.00s
     Summary [0.017s] 2 tests run: 1 passed, 1 failed, 0 skipped
error: test run failed
```

## Finishes

- finished 2026-12-20T13:58:08Z, source 258dce89d7a5
