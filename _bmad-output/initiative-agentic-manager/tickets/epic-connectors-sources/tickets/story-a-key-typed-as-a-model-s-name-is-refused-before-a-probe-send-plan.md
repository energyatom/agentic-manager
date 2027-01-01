---
title: "A key typed as a model's name is refused before a probe sends or stores it"
type: bugfix
ticket: 48
created: '2027-01-01'
status: built
baseline_revision: '3e3b4731fe4df5742435796332c820f0b40f93df'
route: full
route_source: pinned
risk: high
review: quick
review_source: auto
lenses_ran: [quick]
review_loop_iteration: 0
followup_review_recommended: false
context: []
warnings: []
deferred: []
source_seal: 1a16463cef513abeefb13582108819f8f8ad884badf6075845da6429de39bdba
---

<intent-contract>

## Intent

**Problem:** `agentic accounts probe` and the test-model route take any text as the model and store it as it is in the project database (DR-634), so a key typed there stands outside the Keychain and the app cannot take it out again. A passed probe or test also shows it (DR-642).

**Approach:** A new function in `am_domain::redaction` holds the owner's rule for a key-shaped model's name. A probe, a test in the app and `accounts test --model` refuse such a name before anything is opened, sent or stored, without repeating it.

## Boundaries & Constraints

**Always:**
- The rule (owner, 2027-01-01, option B): the name begins with a known key prefix, or holds a known key shape, whole or masked, or holds, in a part between slashes, a run of 16 or more letters, digits, `+` or `=` with at least one digit in it.
- The same refusal for local and cloud Accounts. It says that the name looks like a key and why, that nothing was sent or stored, and that a key belongs on the Account card.
- Every real model's name on the ticket's list, and every one in the repository's data, passes.

**Never:**
- No change to `key_shaped_name` or `redact_base64_runs`.
- No config writer, no store command, no migration, no row that exists already, no run: those are story 49.
- No real key, no Keychain, no network in a test.

## I/O & Edge-Case Matrix

The canaries: (a) `sk-ant-` and more, (b) a short `sk-` one, (c) 32 letters and digits with no prefix.

| Scenario | Input / State | Expected Output / Behavior | Error Handling |
|----------|--------------|---------------------------|----------------|
| Probe, this Mac | `accounts probe local-lmstudio <canary>`, a server that answers 400, or passes | exit 1, no request, no new row; no canary in any file (database, WAL, log), the audit export or the output | the refusal |
| Test in the app, this Mac | the desk's test, and the route over HTTP, with a canary | as above; the route answers 409 `test-refused` | the refusal |
| Probe and test, cloud | an approved Account, `prices.yaml` lists the canary | as above, and no reservation and no Keychain read | the refusal |
| `accounts test` | `--model <canary>`, local and cloud | no request, no Keychain read, the canary not printed | the refusal |
| Real name | every name on the list | probed as before | none |
| Edges | 15 and 16 characters with a digit; 16 letters with none | passes; refused; passes | the refusal |

</intent-contract>

## Code Map

- `crates/am-domain/src/redaction.rs:182` -- `key_shaped_name`; the new function goes beside it and shares `has_prefix`, `key_spans` and `masked_spans`. `xtask/src/deps.rs:527` keeps those two inside am-domain, so callers use the new function only.
- `crates/am-app/src/accounts/probe.rs:270` -- `target`, the first step of both `probe` and `probe_open`, before the project is opened.
- `crates/am-app/src/model_desk.rs` -- `Desk::test`: `test_cost` runs before `probe_open`, and its words for a model with no price show the name, so the check comes first here too.
- `crates/am-app/src/accounts.rs` -- `test`, called before `test_local`; a model that discovery picks is not typed and is not checked. `Stop::without_key_as_model` stays: its rule is wider (16 letters with no digit).
- `crates/am-app/tests/accounts_errors.rs` -- three tests send a key-shaped name and check that the answer hides it. Such a name is now refused before it is sent.

## Tasks & Acceptance

**Execution:**
- [x] `fixtures/model-names/real.txt`, `crates/am-domain/tests/key_shaped_model.rs` -- the table of the rule: real names, canaries, edges.
- [x] `crates/am-app/tests/accounts_probe.rs`, `probe_cloud.rs`, `model_desk.rs`, with `support/key_names.rs` -- the probe and the desk, for this Mac and cloud.
- [x] `crates/am-app/tests/serve_project.rs` -- the route over HTTP, with the log and the audit export of a real server.
- [x] `crates/am-app/tests/accounts_errors.rs`, `accounts_ollama.rs` -- a key-shaped name is refused; a name that only the wider rule hides keeps those tests' point.
- [x] `crates/am-domain/src/redaction.rs` -- `key_shaped_model`.
- [x] `crates/am-app/src/accounts.rs`, `accounts/probe.rs`, `model_desk.rs` -- the refusal, at the three inputs.

**Acceptance Criteria:**
- Given any canary, when a person probes or tests it on either path, then it is refused and no byte of it is on disk or in the output.
- Given any real name on the list, when it is probed, then the two calls are sent and the result is stored.
- Given the tests of `key_shaped_name`, when they run, then they pass unchanged.

## Implementation Notes

### Red run

On the unchanged source, before any `src/` edit (long lines cut, canaries shown by their letter in the ticket):

```
FAIL [   0.729s] ( 2/16) am-app::accounts_errors a_key_typed_as_the_model_of_a_test_is_refused_before_it_is_sent
looks like a key: agentic: the Account 'co' has no key in Keychain on this Mac, so nothing was sent. ...
FAIL [   1.141s] ( 4/16) am-app::accounts_errors a_key_in_the_place_of_an_id_a_model_or_a_url_is_never_repeated
["probe", "co", ...]: agentic: the Account 'co' is not probed: a person has not approved where it sends ...
FAIL [   2.331s] ( 8/16) am-app::model_desk a_key_named_as_the_model_of_a_test_is_not_sent_and_not_stored
assertion `left == right` failed: calls, probes and the key's places
  left: (2, 1, ["state.db-wal"])
 right: (0, 0, [])
FAIL [   2.676s] (10/16) am-app::accounts_probe a_key_typed_as_the_model_opens_no_project
FAIL [   2.672s] (11/16) am-app::model_desk a_key_named_as_the_model_of_a_cloud_test_reserves_nothing
FAIL [   3.263s] (13/16) am-app::accounts_probe a_key_typed_as_the_model_is_not_sent_and_not_stored
assertion `left == right` failed
  left: [(a, 2, 2, ["state.db"]), (a, 2, 2, ["state.db"]), (b, 2, 3, ["state.db", "the audit export"]), (b, 2, 3, ["state.db", "the audit export"]), (c, 2, 4, ["state.db", "the audit export"]), (c, 2, 4, ["state.db", "the audit export"])]
 right: [(a, 0, 1, []), (a, 0, 1, []), (b, 0, 1, []), (b, 0, 1, []), (c, 0, 1, []), (c, 0, 1, [])]
FAIL [   4.744s] (14/16) am-app::serve_project a_key_named_as_the_model_of_a_test_is_refused_by_the_route
looks like a key: HTTP/1.1 409 Conflict ... {"code":"test-refused","message":"This model cannot be tested: models/prices.yaml has no price for it; ...
FAIL [   9.034s] (16/16) am-app::probe_cloud a_key_typed_as_the_model_of_a_cloud_account_reserves_nothing
assertion `left == right` failed
  left: [(a, 0, 0, 0, 0, []), (a, 0, 0, 0, 0, []), (b, 1, 2, 2, 1, ["state.db"]), (b, 1, 2, 2, 1, ["state.db"]), (c, 1, 2, 2, 1, ["state.db"]), (c, 1, 2, 2, 1, ["state.db"])]
 right: [(a, 0, 0, 0, 0, []), (a, 0, 0, 0, 0, []), (b, 0, 0, 0, 0, []), (b, 0, 0, 0, 0, []), (c, 0, 0, 0, 0, []), (c, 0, 0, 0, 0, [])]
Summary [   9.646s] 16 tests run: 8 passed, 8 failed, 101 skipped
```

The rule's table does not compile yet:

```
error[E0432]: unresolved import `am_domain::redaction::key_shaped_model`
 --> crates/am-domain/tests/key_shaped_model.rs:7:28
error: could not compile `am-domain` (test "key_shaped_model") due to 1 previous error
```

`every_real_models_name_is_still_probed` passes before and after: it guards against a rule that refuses too much.

### Notes

- Built in one session, not by implementation subagents: the source change is three call sites and one function.
- Existing tests that changed, because the behaviour did: in `accounts_errors.rs` and `accounts_ollama.rs`, key-shaped names that used to be hidden in an answer are now refused before a call. Each of those inputs is still tested, for the refusal. What hides a name is now tested with runs of letters with no digit, which only the wider rule takes for a key.
- A project's approval keeps a copy of `models/prices.yaml` in the database, so a key written into that file stands there before any test. That is a config file's path, not a probe's (story 49). The two cloud tests therefore look at what the probe or test itself wrote.

## Plan Change Log

## Review Triage Log

### 2027-01-01, one quick review with no context: 0 high, 0 medium, 3 low

- Low, patched: the refusal said "letters and digits" though `+` and `=` count, and named only a terminal though the app uses it too. Both are in the words now.
- Low, patched: three names with a control character were no longer tried with a key prefix. They are in the refusal's test.
- Low, patched: `o1`, `o3` and `o4-mini` were not in the list of real names.
- Note, for the owner: a short prefixed key with something before it (a space, `vendor/`) passes, as the rule says "begins with". In the Design Notes.

## Design Notes

What the rule misses, by the owner's choice: a key with no known prefix that has fewer than 16 characters, has no digit, or is broken by dashes (or `_`, `.`, `:`) into shorter pieces. A known prefix with something before it, a space or a quote say, is found only when the rest is a whole key shape or a long run. A person's own name for a model with such a run and a digit in it is refused, and the refusal says why.

## Verification

**Commands:**
- `cargo nextest run -p am-domain -p am-app -p am-server --no-fail-fast` -- expected: all pass. Result: 1669 run, 1669 passed, 1 skipped
- `just check`, in git's pre-commit -- expected: passes; the commit exists only if it did

## Auto Run Result

A key typed as a model's name is refused by `accounts probe`, `accounts test --model` and the test-model route, before anything is opened, sent or stored, and is not repeated. Every real name on the list is still probed. Rows that hold such a name already, the config writers and runs are story 49.

## Finishes

- finished 2027-01-01T11:50:14Z, source 1a16463cef51
