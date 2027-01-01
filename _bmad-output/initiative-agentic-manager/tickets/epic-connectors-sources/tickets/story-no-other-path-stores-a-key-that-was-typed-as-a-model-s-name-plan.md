---
title: "No other path stores a key that was typed as a model's name"
type: bugfix
ticket: 49
created: '2027-01-01'
status: built
baseline_revision: '5f9baa890b41883bafab3898f8a057eed46c1a3b'
route: full
route_source: pinned
risk: high
review: quick
review_source: pinned
lenses_ran: [quick]
review_loop_iteration: 0
followup_review_recommended: true
context: []
warnings: []
deferred:
  - summary: >-
      A refused import's preview still shows a key typed as a model's name in its "Accounts named" list.
    evidence: |-
      The trust test no_import_records_a_key_as_a_models_name printed it on the terminal; nothing is stored. Lists::of formats the raw name.
    location: >-
      crates/am-config/src/department.rs, Lists::of
    severity: medium
  - summary: >-
      An import's diff shows a key-shaped model's name that the import takes out of the project's file.
    evidence: |-
      The diff is withheld only when the new content holds a secret-looking value, not when the old one does.
    location: >-
      crates/am-config/src/department.rs, the listed files' diff
    severity: low
source_seal: bf12ed3e5a2ab9f106d3f6aad6886672b102f38ffdccea1a8a3489fb32a71b28
---

<intent-contract>

## Intent

**Problem:** Story 48 refuses a key typed as a model's name in a probe and a test. Every other path still keeps it: a seat's model, the company default, prices, capabilities, an import, a Proposal, a Reload, and the copies of the config files an approval stores (DR-635, DR-653). A short key after a space, `/` or `:` passes the rule too.

**Approach:** The one rule of story 48 also looks for a known beginning after each space, `/` and `:`. `am-config` finds the key-shaped model names of a config file and treats each as a secret-looking value, so every write, export, import and History entry refuses it. An approval refuses a project that holds one. `am-store` puts the marker in place of such a name in every row and audit entry, and refuses a Proposal that carries one. Start and `agentic status` count what is stored already.

## Boundaries & Constraints

**Always:**
- One rule, `am_domain::redaction::key_shaped_model`, on every path.
- No refusal, count, log line or audit entry shows the name. An approval's refusal names the file and the field.
- The count only reads; when it fails, the app starts as before.
- Canary values only in tests.

**Never:**
- No migration; no stored row rewritten or deleted.
- `key_shaped_name` and `redact_base64_runs` do not change.
- No edit of `crates/am-app/src/department.rs` or of the import code (story 5.73 is there).
- No way for a person to say that a refused name is real: that loosens a check and is the owner's (DR-654).

## I/O & Edge-Case Matrix

The canaries: (a) `sk-ant-` and more, (b) a short `sk-` one, (c) 32 letters and digits with no prefix, and (b) after a leading space, a space, `/` and `:`.

| Scenario | Input / State | Expected Output / Behavior | Error Handling |
|----------|--------------|---------------------------|----------------|
| Seat's model in the app | a pick on Model or Fallback with a canary | no file, History, audit or database byte holds it | refused, file and line named |
| Any config write | edit, create, undo, restore of a seat, `company.yaml`, `prices.yaml`, `capabilities.yaml` | as above | as above |
| Import and export | a folder whose seat names a canary | nothing recorded | refused |
| Proposal | one good patch, one with a canary | the whole Proposal refused: no row, no item; the journaled call holds the marker | the tool error, without the name |
| First approval, and Reload | a canary in `prices.yaml`, a seat's file, `company.yaml` | no approved copy, no History entry | `config-invalid`, file and field named |
| Store, past the writer | `ReserveCall`, `ReserveProbeCall`, `RecordProbe`, `PauseForOverflow`, `Audit` with a canary | row and audit entry hold `[redacted]` | none |
| Stored already | three canaries in the tables; one in an approved copy | start and `agentic status` say how many, with the advice; rows unchanged | a failed count says nothing and stops nothing |
| None stored | a clean project | nothing said | none |
| Real names | every name on story 48's list | accepted on every path | none |

</intent-contract>

## Code Map

- `crates/am-domain/src/redaction.rs` -- `key_shaped_model` gets the separators; new `shown_model(name)` gives the name, or the marker.
- `crates/am-domain/src/model_keys.rs` (new) -- `names_a_model(path)`: whether the text at a config path is a model's name (under `model`, `default_model` or `fallback`, and not an `account`). Shared by `am-config` (YAML) and `am-store` (a Proposal's JSON).
- `crates/am-domain/src/routing.rs` -- `display`, the label that reaches Inbox items and run words.
- `crates/am-config/src/key_models.rs` (new) -- the walk over a parsed file; `key_models(files)` for the approval and the count.
- `crates/am-config/src/writer.rs:431` -- `secret_lines_of`, the one check behind every write, export, import, migration and Reload diff; `step_checks` looks at `before` only; `tracked_hash_of`; `set_models`.
- `crates/am-config/src/session.rs` -- `file_changes`: a diff whose old side holds one is not shown.
- `crates/am-config/src/kinds.rs:1067`, `widening.rs` -- words that quote a model's name.
- `crates/am-app/src/grant_hold.rs` -- `View::preview` (first load and Reload), `outside_edits`, `created_baseline`: the two callers of an approval.
- `crates/am-store/src/lib.rs` `execute` -- the one executor: a command with a key-shaped model's name is run with the marker in its place.
- `crates/am-store/src/proposal.rs` -- `parse_proposal_args`, `raise`, `repropose`.
- `crates/am-engine/src/resume.rs` `link_of` -- compares a stored name with a configured one.
- `crates/am-app/src/stored_keys.rs` (new), `serve.rs`, `run.rs` `status` -- the count and its line.

## Tasks & Acceptance

**Execution:**
- [x] `crates/am-domain/tests/key_shaped_model.rs` -- the separators.
- [x] `crates/am-config/tests/key_models.rs` -- every write path, every field, the real names.
- [x] `crates/am-store/tests/key_models.rs` -- each command, the Proposal, the journaled call, the count.
- [x] `crates/am-app/tests/support/key_names.rs`, `model_desk.rs`, `serve_project.rs` -- the seat's model in the app; the probe and test with separators; start and status.
- [x] `crates/am-e2e/tests/trust/rule_12_model_name_keys.rs` -- first approval, Reload, import, a Proposal of a run, and the raw bytes of the database.
- [x] The source files of the Code Map.

**Acceptance Criteria:**
- Given any canary, when it is given as a model's name on any path, then it is refused or the marker is stored, and no byte of it is on disk outside the file the person wrote.
- Given a project that holds one already, when the app starts, then it says how many and what to do, and runs as before.
- Given any real name on the list, when it is used on any path, then it is accepted.

## Implementation Notes

### Red run

2027-01-01, before any `src/` edit.

`cargo nextest run -p am-app -E 'test(a_key_) + test(a_start_and_status_count)'`:

```text
    thread 'a_key_picked_as_a_seats_model_is_not_written' panicked at crates/am-app/tests/model_desk.rs:1341:39:
    the plan: SetModelPlan { diff: "... +  model: sk-Q7zcanary9\n ...", words: "Sets the model of the seat scout to local-lmstudio › sk-Q7zcanary9.", widenings: [] }

    thread 'a_key_named_as_the_model_of_a_test_is_not_sent_and_not_stored' panicked at crates/am-app/tests/model_desk.rs:1322:13:
    assertion `left == right` failed: calls, probes and the key's places
      left: (2, 1, ["state.db-wal", "the audit export"])
     right: (0, 0, [])

     Summary [  42.202s] 41 tests run: 32 passed, 9 failed, 1365 skipped
        FAIL [   0.525s] ( 4/41) am-app::accounts_errors a_key_typed_as_the_model_of_a_test_is_refused_before_it_is_sent
        FAIL [   4.685s] (19/41) am-app::accounts_probe a_key_typed_as_the_model_opens_no_project
        FAIL [   7.727s] (30/41) am-app::accounts_probe a_key_typed_as_the_model_is_not_sent_and_not_stored
        FAIL [   5.649s] (32/41) am-app::serve_project a_key_named_as_the_model_of_a_test_is_refused_by_the_route
        FAIL [   6.801s] (34/41) am-app::serve_project a_start_and_status_count_the_keys_an_approved_copy_holds
        FAIL [   9.757s] (36/41) am-app::model_desk a_key_picked_as_a_seats_model_is_not_written
        FAIL [  13.421s] (37/41) am-app::model_desk a_key_named_as_the_model_of_a_cloud_test_reserves_nothing
        FAIL [  19.486s] (38/41) am-app::model_desk a_key_named_as_the_model_of_a_test_is_not_sent_and_not_stored
        FAIL [  37.707s] (41/41) am-app::probe_cloud a_key_typed_as_the_model_of_a_cloud_account_reserves_nothing
error: test run failed
```

`cargo nextest run -p am-e2e --test rule_12_model_name_keys`, with the one call of the new `stored_keys` module left out so that it builds (with it: `error[E0433]: cannot find stored_keys in am_app`):

```text
    thread 'a_seats_proposal_with_a_key_as_a_models_name_leaves_no_byte' panicked at crates/am-e2e/tests/trust/rule_12_model_name_keys.rs:280:9:
    assertion failed: proposal::proposals(&p.store, &outcome.run_id).is_empty()

    thread 'an_approved_projects_run_stores_the_marker' panicked at crates/am-e2e/tests/trust/rule_12_model_name_keys.rs:206:5:
    assertion `left == right` failed
      left: "sk-Q7zcanary9"
     right: "[redacted]"

     Summary [   5.176s] 6 tests run: 0 passed, 6 failed, 0 skipped
        FAIL [   2.210s] (1/6) am-e2e::rule_12_model_name_keys no_approval_takes_in_a_key_as_a_models_name
        FAIL [   2.217s] (2/6) am-e2e::rule_12_model_name_keys a_seats_proposal_with_a_key_as_a_models_name_leaves_no_byte
        FAIL [   2.520s] (3/6) am-e2e::rule_12_model_name_keys an_approved_projects_run_stores_the_marker
        FAIL [   2.523s] (4/6) am-e2e::rule_12_model_name_keys a_mended_project_reloads_and_copies_the_name_nowhere
        FAIL [   2.878s] (5/6) am-e2e::rule_12_model_name_keys names_stored_before_are_counted_and_left_as_they_are
        FAIL [   5.175s] (6/6) am-e2e::rule_12_model_name_keys no_import_records_a_key_as_a_models_name
error: test run failed
```

Test 5 failed there on its own planted row (a wrong column value, mended in the test before the code), not on the missing count.

`cargo nextest run -p am-config --test writer_tracked_hash`:

```text
    thread 'a_write_beside_a_key_shaped_models_name_names_no_approved_set' panicked at crates/am-config/tests/writer_tracked_hash.rs:110:5:
    assertion `left == right` failed
      left: [true, true]
     right: [true, false]
     Summary [   0.244s] 2 tests run: 1 passed, 1 failed, 0 skipped
```

The tests that name a new function do not build yet:

```text
error[E0425]: cannot find function `key_models` in crate `am_config`
   --> crates/am-config/tests/key_models.rs:223:24
error[E0609]: no field `before_secret` on type `am_config::FileChange`
   --> crates/am-config/tests/key_models.rs:323:24
error: could not compile `am-config` (test "key_models") due to 3 previous errors

error[E0599]: no method named `key_shaped_models` found for struct `Reader` in the current scope
   --> crates/am-store/tests/key_models.rs:214:28
error[E0599]: no method named `approved_file_copies` found for struct `Reader` in the current scope
   --> crates/am-store/tests/key_models.rs:452:29
error: could not compile `am-store` (test "key_models") due to 4 previous errors

error[E0432]: unresolved import `am_domain::redaction::shown_model`
 --> crates/am-domain/tests/key_shaped_model.rs:7:71
error: could not compile `am-domain` (test "key_shaped_model") due to 1 previous error
```

**Security review, 2027-01-02**, before any further `src/` edit. `cargo nextest run` of the six new or extended tests:

```text
    thread 'no_words_about_a_model_show_a_key_shaped_name' panicked at crates/am-domain/tests/routing.rs:642:17:
    ["LM Studio does not list sk-ant-api03-Q7zcanary-0123456789-w9Kx. Load it in LM Studio, or choose another model for Eta."]

    thread 'the_pickers_words_do_not_show_a_key_shaped_name' panicked at crates/am-app/tests/model_desk.rs:672:13:
    ["LM Studio does not list sk-Q7zcanary9. Load it in LM Studio, or choose another model for Scout."]

    thread 'a_key_as_a_fields_name_under_a_model_is_found_and_not_shown' panicked at crates/am-config/tests/key_models.rs:313:13:
    assertion `left == right` failed: sk-ant-api03-Q7zcanary-0123456789-w9Kx: []

    thread 'no_approval_takes_in_a_key_as_a_fields_name_under_a_model' panicked at crates/am-e2e/tests/trust/rule_12_model_name_keys.rs:326:5:
    {"code":"config-invalid","message":"Refused: the config on disk has errors, so nothing was taken in: ... seats/alpha.md:9: unknown key 'sk-Q7zcanary9' in model ..."}

    thread 'a_key_as_a_field_under_a_model_is_refused' panicked at crates/am-store/tests/key_models.rs:380:56:
    refused: ProposalArgs { patches: [ConfigPatch { file: "seats/b.md", ops: [Remove { path: ["model", "sk-Q7zcanary9"] }] }], ... }

        PASS [   6.196s] (2/2) am-e2e::rule_12_model_name_keys a_runs_notes_show_the_marker_on_the_terminal_and_in_the_log_file
```

The first runs of the picker's test and of the run's failed on their own first canary (a whole key, whose project does not load); both leave it out now. The run's test then passed before the fix: a run plans with no discovery (`routing::facts(.., None)`) and `thinks` is never known there, so none of the three texts comes up in a run today. The note that does (a fallback left out) already showed the marker. The test stays as the guard for the terminal and the log file.

### Notes

**What a project approved earlier with such a name sees**, until the person removes it by hand:
- Start and `agentic status` say how many names are stored and advise replacing the key at its provider.
- Its runs go on. New rows and audit entries hold `[redacted]` for the model.
- A change in the app of the file that holds the name is refused, naming the line.
- A change in the app of another file is written, but is not added to the approved set, as the whole set would be copied with the name in it. If that change widens anything, the project waits for a Reload.
- The next Reload is refused, naming the file and field, until the name is gone. The Reload after that is taken in; its diff is not shown and its History entry keeps no earlier content, so the name is not copied again.

**Real names the rule refuses (DR-654)**, kept refused, as the ticket says:
- `name@sha256:<hex>`: an image or model digest, 64 hexadecimal characters.
- A cloud endpoint's number of 16 or more digits (19 is usual).
- A person's own name for a tuned or local model with 16 or more letters and digits in a row, a digit among them, and no dash, dot, `_`, `:` or `/` between.
- A name that begins `sk-` or `hf_` after a `/`, `:` or space.
The way round is an alias on the server. A way to say "this is a real name" would loosen a check and is the owner's.

**Not counted:** the History's own copies of a file. The ticket counts the tables and the approved copies; a name in History was approved or written too, so it is in an approved copy except after a write that no approval followed.

**Built in one session**, tests first, with no implementation subagent; one review subagent.

## Plan Change Log

- A failed count is said ("the stored model names could not be checked for keys"), where the matrix says nothing is said. The ticket asks only that it never stops the start; a silent failure would read as "none".
- Words that quote a configured model's name show the marker too: prices, providers, the local window, file refusals, `accounts chips`, the Account page's default model, the seat card's file reason.
- The pickers (the seat's model, the company default) still get the configured name, because the page has to match its own value.

## Review Triage Log

### 2027-01-01 — Review pass
- verdicts: 12 findings — high 1, medium 5, low 5, false 0, maybe-false 1
- findings:
  - `[high]` `[patch]` A Reload never succeeds once the file that held the name is deleted — shown by a new test ("the file would not change"); the entry now holds a note for the old content.
  - `[low]` `[reject]` The mended entry reads as a create — its Undo is refused, which is safe, and its diff says the content is withheld; a better reason needs a new History field.
  - `[medium]` `[patch]` A malformed `propose_change` call is journaled with the key — every word of a refused call is looked at now; tested in three shapes.
  - `[medium]` `[patch]` A key as a map key or a step of the path is not seen — both count as names now; tested.
  - `[medium]` `[patch]` A name that begins another leaves its tail — the longest goes first; tested.
  - `[low]` `[patch]` A bare `sk-` takes letters out of other words — parts of 4 characters or fewer stay; tested.
  - `[medium]` `[patch]` A server's words may hold the key without its space, or cut — the parts are hidden, and Ollama's words are left out for such a name.
  - `[medium]` `[defer]` A refused import's "Accounts named" list shows the name — confirmed by the trust test; it is shown, not stored. The fix is in the import code, which this story may not edit.
  - `[low]` `[defer]` An import's diff shows a name the import takes out — same file, same reason.
  - `[low]` `[reject]` A failed count is said — kept, see the change log.
  - `[low]` `[reject]` The Proposal check looks at every file, not only the four kinds — a check by file name could be passed by an odd path; it costs a refusal only for key-shaped text under a field called `model` in another file.
  - `[maybe-false]` `[patch]` `accounts chips`, the seat card and the Account page show a configured name — the rule does not clearly cover them; they show the marker now.

### 2027-01-02 — Separate security review
- verdicts: 4 findings — medium 1, low 3
- findings:
  - `[medium]` `[patch]` Three texts of `resolve_seat` hold the raw name — they show the marker, and no `ollama pull` command is given for such a name. The leak was in the picker's words. In a run the texts do not come up today (see the red run), so nothing of them reached the log file or the terminal; a test guards both.
  - `[low]` `[patch]` A Proposal's `remove` with a key in its path is not checked — its path is checked as a `set`'s is.
  - `[low]` `[patch]` A key typed as a field's name under a model is not found, and the unknown-key error shows it — it is found, its place reads `model.[redacted]`, and the error shows the marker.
  - `[low]` `[patch]` `resume.rs` falls back to the raw stored name — it uses the marker. No test: the line before it has already required the next link, so the link itself is always there.

## Design Notes

- `am-store` may not depend on `am-config`, so the place rule (`names_a_model`) is in `am-domain` and each crate walks its own format.
- `execute` is the only way a command reaches the tables, so the marker is put there once, not at each insert.
- A name is not registered as a secret: the config check's matcher would then refuse unrelated files.
- Two links of one Account that both have key-shaped names have the same stored name, so a resume takes the first.

## Auto Run Result

**Done:** a key typed as a model's name is refused by every config write, by an approval (first load, Reload, a made project) and by a Proposal as a whole; the store writes `[redacted]` for one that gets past; start and `agentic status` count what is stored already.

**Files:** the Code Map, and `am-domain/src/llm.rs`, `am-providers/src/local.rs`, `am-engine/src/run.rs`, `window.rs`, `am-app/src/prices.rs`, `providers.rs`, `seat_card.rs`, `accounts/card.rs`, `accounts/probe.rs` for the words.

**Review:** 7 patched (high 1, medium 4, low 1, maybe-false 1), 2 deferred, 3 rejected with the reasons above.

**Follow-up review:** yes. A high finding was patched in the Reload's History entry; the separate verify-only security reviewer should look at `outside_edits` and at the journaled call's masking.

**Verification:** whole workspace before the review's patches: 6,140 run, 6,139 passed, 1 failed (the import's list, above). After them: the new tests and all of am-domain, 160 passed; clippy `-D warnings` clean. `just check` runs in the commit's hook. After the security review's patches: 1,251 tests of the touched parts passed; clippy clean.

**Residual risks:** the two deferred import displays; History copies are not counted; the pickers show a configured name.

## Verification

**Commands:**
- `cargo nextest run -p am-domain -p am-config -p am-store -p am-app -p am-e2e` with the filters of the new tests -- all pass.
- `just check` in the commit's hook -- passes.

## Finishes

- finished 2027-01-01T18:44:44Z, source 64a17ec9ed40
- finished 2027-01-01T19:21:55Z, source bf12ed3e5a2a
