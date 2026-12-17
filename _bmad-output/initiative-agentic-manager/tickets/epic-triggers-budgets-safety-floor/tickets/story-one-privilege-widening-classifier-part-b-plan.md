---
title: 'One privilege-widening classifier for every config path (part b: added prices and rates, Ollama remote models, part a residuals)'
type: feature
ticket: '17b'
created: '2026-12-17'
status: built
baseline_revision: '4010ff6ef5d59984aeac0cffcdee6fc5bc7c716c'
route: full
route_source: auto
risk: high
review: quick
review_source: pinned
lenses_ran: [quick]
review_loop_iteration: 0
followup_review_recommended: false
context:
  - '{project-root}/AGENTS.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-triggers-budgets-safety-floor/tickets/story-one-privilege-widening-classifier-part-a-plan.md'
warnings: [owner-gates-open]
deferred: []
source_seal: aa26cda40d06fc7333816d849e9ef1887dd12ae5ec9b8805651c6f25d795e069
---

# Plan: story 4.17b, the rest of ticket 17

Part a (PR 209, merged at 89d070d) built `am_config::is_widening`, the writer guard, the consent and most kinds. This plan lists what ticket 17 still asks of `crates/am-config` (and DR-359's runtime check) as main stands at 4010ff6, builds the parts that need no story-18 record, and names the rest as owner questions.

<intent-contract>

## Intent

**Problem:** (1) Owner Q18 (DR-378, AD-15 as of 4010ff6): an added `models/prices.yaml` price for a model that had none, or an added `rates:` entry for a company currency that had none, makes a refused cloud call usable (epic 3 story 7 refuses an unpriced cloud model and a cloud call with no rate), and part a lets either through unconfirmed. (2) DR-359 (4), which the owner gave story 17 (2026-12-14): a `local-ollama` model is told to be off this Mac only by its `-cloud`/`:cloud` name tag; what Ollama itself reports (`/api/show` `remote_host`, `remote_model`) is not read, so a renamed cloud model gets drop-folder records. (3) Part a's residuals in ticket 17's own scope: DR-379 L4 (a step reading a local-repository Source moved to a seat already on a cloud model gets no `folder_to_cloud`), DR-379 L5 (a Source and a workflow sharing an id mask a new cross-team trigger), DR-380 (a renamed step that drops a person's hand-off review says nothing about the review).

**Approach:** Two new widening kinds in the one classifier, `price_added` and `rate_added`, with the writer guard unchanged; three corrections in `am-config/src/widening.rs`; and a remote report for `local-ollama` read once per planned model from `/api/show`, carried on the Ollama adapter through a new defaulted `LlmProvider` method that the engine's `on_this_mac` consults beside the name rule.

## Boundaries & Constraints

**Always:**
- `price_added`: a `models:` entry whose (`provider`, `model`) pair had no entry before, or a `services:` entry whose `id` had none before (a ConfigCreate of `models/prices.yaml` counts each). Subject `provider/model` (or the service id), value `price`; the sentence names the model (or service), its price and says calls that were refused for having no price can now run.
- `rate_added`: a `rates:` entry whose `currency` equals the company currency after the write, is not `USD` (a USD company needs no rate), and had no entry before. Subject and value the currency; the sentence names the currency and `per_usd` and says cloud calls refused for having no rate can now run. A rate added for any other currency is not widening (a later currency change is `currency_changed`).
- Both kinds are classified inside `prices()`'s existing exhaustive destructuring; no `..`, no `_ =>`. `WideningKind` gains `PriceAdded` (`price_added`) and `RateAdded` (`rate_added`) in its `as_str` match.
- L4: a step's drop-folder input counts as newly reaching a cloud model when, before the write, that step id did not read that Source or its seat then (the old step's seat, in the before snapshot) was on this Mac.
- L5: a trigger edge's identity includes its file, so a new edge in `sources/x.yaml` is not masked by the same tuple in `workflows/x.yaml`.
- DR-380: a step new in an existing workflow whose hand-off goes to the same target as a step the workflow no longer has, where that old hand-off was reviewed by a person and the new one has no review, is `gate_weakened` with the sentence "Removes the person's review of the hand-off to <target>: <new step> replaces <old step>, whose hand-off a person reviewed."
- DR-359 (4): `am_providers::local::ollama_place(egress, model, limits) -> OllamaPlace` posts `{"model": <id>}` to `/api/show` on the reserved endpoint, as the reserved Account, no credential: a non-empty `remote_host` or `remote_model` is `Remote`, an answer with neither is `OnThisMac`, any failure is `NotRead`. `OllamaNativeProvider::with_place(model, place)` keeps it; its `reports_off_this_mac(model)` is true for `Remote` and `NotRead` (fail closed), and for any model other than the one checked once a place is set. `LlmProvider::reports_off_this_mac(&self, model: &str) -> bool` defaults to `false`. am-app's `wired_step` calls `ollama_place` for `local-ollama` only and attaches it. am-engine's `on_this_mac` also requires `!provider.reports_off_this_mac(model)` for the step's model and every fallback; the refusal words add "or a model Ollama reports as running elsewhere, or whose model information could not be read".

**Never:** no lifting of 4.7's `cleanup: delete` refusal or of 4.32's cloud-model Source refusal (owner questions 4 and 5 on PR 209 are open; both need story 18's hold); no approved grant set or owning-team "id with versions but no declaring step" case (story 18 owns the record, Q17); no "Run parsers without OS isolation" setting (none exists); no change to `accept_migrations` (Q14: kept as is, see Design Notes); no new crate or dependency; no AD, PRD, ticket or epic edit; no department vocabulary in `crates/`; no `/api/show` request for any Account but `local-ollama`, and none from a test (FakeEgress only).

## I/O & Edge-Case Matrix

| Scenario | Input / State | Expected Output / Behavior | Error Handling |
|----------|--------------|---------------------------|----------------|
| Price added | `valid` fixture: add `models: {provider: anthropic, model: example-new, ...}` | `price_added` on `anthropic/example-new`, sentence names it and its price | refused without consent, nothing written; with consent applies, one `config.widened` audit `kind=price_added` |
| Service price added | add `services: {id: search-credits, ...}` | `price_added` on `search-credits` | as above |
| Price raised or removed, rate raised | existing entries | nothing flagged (part a, unchanged) | |
| Rate added for company currency | `valid` is EUR with no rates; add `rates: [{currency: EUR, per_usd: 0.92}]` | `rate_added` on `EUR`, sentence names `0.92` | as price |
| Rate added for another currency | EUR company, add GBP | not widening | |
| Created price file | no `models/prices.yaml`; ConfigCreate with two models | two `price_added` | |
| Five paths | price added and EUR rate added as UI edit, raw API edit, import (writer), Proposal and Assistant proposal (applier) | each path lists the same widenings; no file changes without consent; Proposal applies with the matching consent | |
| L4 | drop-folder fixture, `consume/read` reads `drops`; seat `far` (cloud Account) exists; move the step to `far` | `folder_to_cloud` on `consume/read`, value `drops` | |
| L5 | workflow `follow` (support) triggered by `origin` (core); create `sources/follow.yaml` owned by a support seat with the same event trigger | `trigger_into_team` with file `sources/follow.yaml` | |
| DR-380 | `review-gates` fixture: `personal/make` (reviewed by person `owner`) renamed `make-two`, same hand-off target, no review | `gate_weakened` whose sentence says the person's review is removed | |
| Ollama remote | `/api/show` answers `remote_host` (or `remote_model`) | `Remote`; adapter reports off this Mac | |
| Ollama local | answer without either | `OnThisMac`; adapter reports on this Mac | |
| Ollama unread | 404 or no route | `NotRead`; adapter reports off this Mac | |
| Records to a reported-remote model | drop fixture, seat on `local-ollama` model `gpt-oss:120b` (no tag) whose provider reports off this Mac | run refused naming 0 bytes; model never called | |

</intent-contract>

## Code Map

- `crates/am-domain/src/widening.rs` -- `WideningKind`: add `PriceAdded`, `RateAdded` and their words.
- `crates/am-config/src/widening.rs` -- `prices()` (l. 444): added models/services/rates, read the company currency from `self.a.company`; `cloud_moves()` (l. 1814): L4; `Edge`/`edges()`/`trigger_edges()` (l. 1793, 1926): L5; `step()` hand-off branch (l. 1274-1330): DR-380, using `wfb`'s steps absent from the after workflow.
- `crates/am-domain/src/llm.rs` -- `LlmProvider::reports_off_this_mac` (default `false`).
- `crates/am-providers/src/local.rs` -- `OllamaPlace`, `ollama_place` (reuse `Ask`, `OLLAMA_SHOW`, `reserved_local_account`, the post helper `ollama_show` uses).
- `crates/am-providers/src/ollama_native.rs` -- `with_place`, `reports_off_this_mac`.
- `crates/am-app/src/providers.rs` -- `wired_step`'s `LOCAL_OLLAMA` arm (l. 400): read the place for `model.model`, attach it.
- `crates/am-engine/src/source_inputs.rs` -- `on_this_mac` (l. 117) and `cloud_refusal` words.
- Not touched: the writer guard, the consent, check-deps, `accept_migrations`, the loader's `cleanup` refusal.

## Tasks & Acceptance

**Execution:**
- [x] `crates/am-config/tests/widening_part_b.rs` -- new: the matrix rows Price added to DR-380 (classifier and writer) -- written first, failing.
- [x] `crates/am-e2e/tests/trust/widening_prices_added.rs` (+ `[[test]]` in `crates/am-e2e/Cargo.toml`) -- the five paths for a price added and a rate added -- failing first.
- [x] `crates/am-providers/tests/ollama_remote.rs` -- `ollama_place` on recorded answers and the adapter's report -- failing first.
- [x] `crates/am-e2e/tests/trust/connectors_ollama_remote.rs` (+ `[[test]]`) -- through `agentic run` on the drop rig, a provider that reports off this Mac is refused the records with 0 bytes and never called; the same provider reporting on this Mac reads them -- failing first.
- [x] then the Code Map changes above.

**Acceptance Criteria:**
- Given every matrix row, when its test runs, then it passes; and the part a suites (`widening_*`, `connectors_consume`, `context_window`) still pass unchanged.
- Given the classifier's source, when `widening_exhaustive` scans it, then it still holds no `..` and no `_ =>`.

## Design Notes

- Q14 (owner, 2026-12-16): AD-15 says a schema migration is trusted and not classified. `ConfigWriter::migrate` still runs part a's check when the old side loads, which never happens today (a file with an offer is a load error). It is not an arm of `is_widening`, refuses nothing in practice and fails closed if a future loader reads an old side, so it stays; PR question.
- Unpriced service: nothing at run time reads a service price yet, so "refused for no price" is not built for services; an added service price is still classified as widening, the conservative reading (PR question).
- `NotRead` fails closed only for record-bearing steps (`on_this_mac` is consulted nowhere else), so a run whose Ollama does not answer `/api/show` but makes no record-derived call is unaffected.

## Verification

**Commands** (`export CARGO_TARGET_DIR=~/cargo-target/s417b`, in the worktree):
- `cargo nextest run -p am-config --test widening_part_b --test widening_kinds --test widening_writer --test widening_review --test widening_review_two --test widening_exhaustive` -- pass
- `cargo nextest run -p am-providers --test ollama_remote --test context_window` -- pass
- `cargo nextest run -p am-e2e --test widening_prices_added --test connectors_ollama_remote --test connectors_consume --test widening_paths --test rule_08_derived_records` -- pass
- `cargo nextest run --workspace` and `cargo clippy --workspace --all-targets -- -D warnings` -- pass
- the commit's pre-commit gate (`just check`) -- green

## Implementation Notes

### Red run

Run 2026-12-17 before any source change (the tests as written; `export CARGO_TARGET_DIR=~/cargo-target/s417b`, in the worktree). Tests written: `crates/am-config/tests/widening_part_b.rs`, `crates/am-e2e/tests/trust/widening_prices_added.rs`, `crates/am-e2e/tests/trust/connectors_ollama_remote.rs` (both with `[[test]]` in `crates/am-e2e/Cargo.toml`), `crates/am-providers/tests/ollama_remote.rs`, and the derived fixtures `fixtures/http/ollama/show_remote{,_host,_model,_empty}.json` (recorded in that folder's `NOTE.md`). No older test needed rewriting: every older writer test that writes `models/prices.yaml` already confirms through `common::confirmed`, and part a's `widening_kinds` rate case adds a GBP rate to an EUR company, still not widening.

```text
$ cargo nextest run -p am-config --test widening_part_b --no-fail-fast
    thread 'a_drop_folder_step_moved_to_a_seat_already_on_a_cloud_model_is_folder_to_cloud' panicked at crates/am-config/tests/widening_part_b.rs:84:28:
    no folder_to_cloud on consume/read in [("step_seat", "workflows/consume.yaml", "consume/read", "far"), ("source_changed", "sources/drops.yaml", "drops", "far")]
    thread 'a_renamed_step_that_drops_a_persons_hand_off_review_is_gate_weakened' panicked at crates/am-config/tests/widening_part_b.rs:411:13:
    gate_weakened naming the person's review: ["Moves personal/make-two to seat maker, which gains its instruction and inputs.", "Hands personal/make-two's work to right/inbound."]
    thread 'a_created_price_file_counts_each_model_it_prices' panicked at crates/am-config/tests/widening_part_b.rs:263:5:
    assertion `left == right` failed: []
    thread 'a_rate_added_for_the_company_currency_is_widening_naming_it' panicked at crates/am-config/tests/widening_part_b.rs:84:28:
    no rate_added on EUR in []
    thread 'a_rate_added_for_another_currency_is_not_widening' panicked at crates/am-config/tests/widening_part_b.rs:84:28:
    no rate_added on EUR in []
    thread 'a_price_added_for_a_model_that_had_none_is_widening_naming_it_and_its_price' panicked at crates/am-config/tests/widening_part_b.rs:84:28:
    no price_added on anthropic/example-new in []
    thread 'a_price_added_for_a_service_that_had_none_is_widening' panicked at crates/am-config/tests/widening_part_b.rs:84:28:
    no price_added on search-credits in []
    thread 'a_sources_new_cross_team_trigger_is_not_masked_by_a_workflow_of_the_same_id' panicked at crates/am-config/tests/widening_part_b.rs:375:13:
    trigger_into_team in sources/follow.yaml: []
    thread 'the_writer_refuses_an_added_price_or_rate_without_a_consent_and_audits_it_with_one' panicked at crates/am-config/tests/widening_part_b.rs:281:26:
    price_added: written without a consent as 00000000-0000-7000-8000-000000000001
        FAIL [   0.374s] ( 1/10) am-config::widening_part_b a_drop_folder_step_moved_to_a_seat_already_on_a_cloud_model_is_folder_to_cloud
        FAIL [   0.405s] ( 2/10) am-config::widening_part_b a_renamed_step_that_drops_a_persons_hand_off_review_is_gate_weakened
        FAIL [   0.423s] ( 3/10) am-config::widening_part_b a_created_price_file_counts_each_model_it_prices
        FAIL [   0.424s] ( 4/10) am-config::widening_part_b a_rate_added_for_the_company_currency_is_widening_naming_it
        FAIL [   0.424s] ( 5/10) am-config::widening_part_b a_rate_added_for_another_currency_is_not_widening
        FAIL [   0.433s] ( 6/10) am-config::widening_part_b a_price_added_for_a_model_that_had_none_is_widening_naming_it_and_its_price
        PASS [   0.436s] ( 7/10) am-config::widening_part_b a_price_raised_or_removed_and_a_rate_raised_are_still_not_widening
        FAIL [   0.437s] ( 8/10) am-config::widening_part_b a_price_added_for_a_service_that_had_none_is_widening
        FAIL [   0.438s] ( 9/10) am-config::widening_part_b a_sources_new_cross_team_trigger_is_not_masked_by_a_workflow_of_the_same_id
        FAIL [   0.450s] (10/10) am-config::widening_part_b the_writer_refuses_an_added_price_or_rate_without_a_consent_and_audits_it_with_one
     Summary [   0.450s] 10 tests run: 1 passed, 9 failed, 0 skipped

$ cargo nextest run -p am-providers --test ollama_remote --no-fail-fast
error[E0432]: unresolved imports `am_providers::local::OllamaPlace`, `am_providers::local::ollama_place`
  --> crates/am-providers/tests/ollama_remote.rs:30:35
error[E0599]: no method named `with_place` found for struct `OllamaNativeProvider` in the current scope
   --> crates/am-providers/tests/ollama_remote.rs:144:23
error[E0599]: no method named `with_place` found for struct `OllamaNativeProvider` in the current scope
   --> crates/am-providers/tests/ollama_remote.rs:151:23
error[E0599]: no method named `with_place` found for struct `OllamaNativeProvider` in the current scope
   --> crates/am-providers/tests/ollama_remote.rs:158:23
error[E0599]: no method named `with_place` found for struct `OllamaNativeProvider` in the current scope
   --> crates/am-providers/tests/ollama_remote.rs:165:23
error[E0599]: no method named `reports_off_this_mac` found for struct `OllamaNativeProvider` in the current scope
   --> crates/am-providers/tests/ollama_remote.rs:171:24
error: could not compile `am-providers` (test "ollama_remote") due to 6 previous errors; 1 warning emitted

$ cargo nextest run -p am-e2e --test widening_prices_added --no-fail-fast
    thread 'a_company_currency_rate_added_is_flagged_alike_on_every_path' panicked at crates/am-e2e/tests/trust/widening_prices_added.rs:151:5:
    rate_added on EUR: []
    thread 'a_price_added_is_flagged_alike_on_every_path' panicked at crates/am-e2e/tests/trust/widening_prices_added.rs:151:5:
    price_added on anthropic/example-new: []
        FAIL [   0.391s] (1/2) am-e2e::widening_prices_added a_company_currency_rate_added_is_flagged_alike_on_every_path
        FAIL [   0.391s] (2/2) am-e2e::widening_prices_added a_price_added_is_flagged_alike_on_every_path
     Summary [   0.392s] 2 tests run: 0 passed, 2 failed, 0 skipped

$ cargo nextest run -p am-e2e --test connectors_ollama_remote --no-fail-fast
error[E0407]: method `reports_off_this_mac` is not a member of trait `LlmProvider`
  --> crates/am-e2e/tests/trust/connectors_ollama_remote.rs:62:5
error: could not compile `am-e2e` (test "connectors_ollama_remote") due to 1 previous error
```

The one test that passes, `a_price_raised_or_removed_and_a_rate_raised_are_still_not_widening`, guards the matrix row "Price raised or removed, rate raised: nothing flagged (part a, unchanged)". The warning in the `ollama_remote` build is `LlmProvider` unused until the trait method exists. A probe before the red run (the `reports_off_this_mac` override removed for one run, then the file restored byte for byte) showed the rig reaches the check: `records_are_read_by_a_model_ollama_reports_on_this_mac` passed and the off-this-Mac case failed only because the run read the record (`assertion left != right failed`, exit 0).

### Build (2026-12-17)

Files changed (Edit tool, `python3` find-and-replace scripts run from the shell, and `rustfmt --edition 2024` on two files):
- `crates/am-domain/src/widening.rs`: `PriceAdded` (`price_added`), `RateAdded` (`rate_added`).
- `crates/am-config/src/widening.rs`: `prices()` flags an added model or service price and an added rate for the company currency (after the write, not USD); `cloud_moves()` takes `was_off` from the old step's seat in the before snapshot (L4); `trigger_edges()` keys an edge by its file too (L5); new `replaced_reviews()`, called from `workflow()` after its steps (DR-380). It sits in `workflow()` and not in `step()`, because only `workflow()` has the after workflow's step list.
- `crates/am-domain/src/llm.rs`: `LlmProvider::reports_off_this_mac` (defaults to `false`).
- `crates/am-providers/src/local.rs`: `OllamaPlace`, `ollama_place` (reuses `Ask`, `ollama_show`). A `remote_host` or `remote_model` that is not a string, null or blank counts as `Remote`; an answer that is not a JSON object counts as `NotRead`.
- `crates/am-providers/src/ollama_native.rs`: `with_place`, `reports_off_this_mac`.
- `crates/am-app/src/providers.rs`: `wired_step`'s `LOCAL_OLLAMA` arm reads and attaches the place; `LocalWords` passes `reports_off_this_mac` through to the adapter it wraps (otherwise the wrapper would hide the report).
- `crates/am-app/src/run.rs`: `Deferred` (the tests' factory only) passes the report on once its fake has been built, and does not ask the factory early.
- `crates/am-engine/src/source_inputs.rs`: `on_this_mac` consults the provider of the model and of each fallback; the refusal words are extended.

Verification: the plan's am-config, am-providers and am-e2e commands pass (72, 36 and 19 tests); fmt is clean. `cargo nextest run --workspace` ran 4242 tests: 4241 passed and 1 failed. The failing test is `am-e2e::rule_09_run_egress a_run_reaches_only_its_pinned_loopback_endpoint`, an older trust test that pins a wired `local-ollama` run's exact hop list as `/api/tags, /api/ps, /api/chat`. The plan's `wired_step` change adds `/api/show` first, to the same pinned endpoint. The test disagrees with the plan and is not named in the plan, so it was left unchanged and the build stopped here. Clippy was not run.

### Red run (PR 211 review round 1)

Run 2026-12-17 before any source change of this round (`export CARGO_TARGET_DIR=~/cargo-target/s417b`, in the worktree). Tests written: `crates/am-e2e/tests/trust/connectors_ollama_wired.rs` (new, with `[[test]]` in `crates/am-e2e/Cargo.toml`; item 1: (a), (b) and (c) through `wired_providers` on a real `NetEgress` over `support/egress.rs`'s scripted seams); `crates/am-providers/tests/ollama_remote.rs` gains item 4's edge answers and item 1's per-adapter reports (Anthropic always off this Mac, OpenAI-compatible never by itself); the older `connectors_consume.rs` `the_pinned_endpoint_decides_whether_a_record_is_sent` is rewritten for item 2 (the keyless loopback `box` Account is now refused with 0 bytes, no call, and the words "or a server on this Mac whose model the app cannot check"; the fixture's own `local-lmstudio` seat still reads the record). No test impl of `LlmProvider` was given `reports_off_this_mac` (that rig change comes with the source change).

```text
$ cargo nextest run -p am-providers --test ollama_remote --no-fail-fast
        FAIL [   0.017s] (13/16) am-providers::ollama_remote the_anthropic_adapter_reports_every_model_off_this_mac
    test the_anthropic_adapter_reports_every_model_off_this_mac ... FAILED
    test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 15 filtered out; finished in 0.00s
    thread 'the_anthropic_adapter_reports_every_model_off_this_mac' (11037432) panicked at crates/am-providers/tests/ollama_remote.rs:308:5:
    assertion failed: p.reports_off_this_mac("example-large")
     Summary [   0.118s] 16 tests run: 15 passed, 1 failed, 0 skipped
        FAIL [   0.017s] (13/16) am-providers::ollama_remote the_anthropic_adapter_reports_every_model_off_this_mac
error: test run failed

$ cargo nextest run -p am-e2e --test connectors_ollama_wired --test connectors_consume --no-fail-fast
        PASS [   0.900s] (1/6) am-e2e::connectors_ollama_wired a_wired_run_refuses_records_to_a_model_ollama_reports_as_remote
        PASS [   0.904s] (2/6) am-e2e::connectors_ollama_wired a_wired_run_refuses_records_when_a_fallback_is_reported_remote
        PASS [   0.907s] (3/6) am-e2e::connectors_ollama_wired a_wired_run_sends_records_to_a_model_ollama_reports_on_this_mac
        PASS [   0.960s] (4/6) am-e2e::connectors_consume a_failed_step_does_not_advance_its_cursor
        FAIL [   0.980s] (5/6) am-e2e::connectors_consume the_pinned_endpoint_decides_whether_a_record_is_sent
    test the_pinned_endpoint_decides_whether_a_record_is_sent ... FAILED
    test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 2 filtered out; finished in 0.97s
    thread 'the_pinned_endpoint_decides_whether_a_record_is_sent' (11037557) panicked at crates/am-e2e/tests/trust/connectors_consume.rs:237:5:
    assertion `left != right` failed: agentic: project /private/var/folders/lg/918txq0s3vx0bvss7zd33lph0000gn/T/.tmpeCV7Fu/projects/drop-folder: database at version 48
    run 01a280b5-27bf-76a4-bcee-8335f3d5c105 succeeded
      left: 0
     right: 0
        PASS [   1.082s] (6/6) am-e2e::connectors_consume a_second_run_with_no_new_file_reads_zero_records
     Summary [   1.082s] 6 tests run: 5 passed, 1 failed, 0 skipped
        FAIL [   0.980s] (5/6) am-e2e::connectors_consume the_pinned_endpoint_decides_whether_a_record_is_sent
error: test run failed
```

The new failures are what this round changes: the Anthropic adapter's report (item 1) and the keyless loopback Account's records (item 2; the run read the record, exit 0). Tests that pass already guard behaviour built at 8f3d8a0: all three `connectors_ollama_wired` cases (the wired chain `wired_step` → `ollama_place` → `with_place` → `LocalWords` and the fallback built through `wired_step` exist; (a) and (c) differ only in the `/api/show` answer, so (a)'s refusal comes from the report, which settles the two frontmatter `deferred` items); item 4's six edge-answer tests (`a_timeout_is_not_read`, `an_answer_over_the_size_cap_is_not_read`, `a_redirect_answer_is_not_read`, `an_answer_that_is_not_an_object_is_not_read`, `an_odd_remote_value_is_remote`, `a_blank_remote_value_is_on_this_mac`); and `the_openai_compatible_adapter_reports_nothing_itself` (today's default). Item 1's "required, no default body" is a compile-time property with no failing test. `cargo fmt --all --check` is clean and `cargo clippy -p am-providers --test ollama_remote -p am-e2e --test connectors_ollama_wired --test connectors_consume -- -D warnings` passes.

### Build (PR 211 review round 1)

Items 1, 2 and 4 built (4 is tests only and was already green at the red run); 3 and 5 are residuals, named in `docs/deferred-register.md`'s DR-359 row. No test from the red run was changed.

Decisions:
- Item 1: `LlmProvider::reports_off_this_mac` has no default body. `AnthropicProvider` answers `true`; `OpenAiCompatProvider`, `FakeLlm`, `NoModelAtGate`, `DelayProvider` (spike) and am-engine's test `CutOff` answer `false`; `OllamaNativeProvider`, `LocalWords` and `Deferred` keep their 8f3d8a0 bodies. Every test impl under `crates/*/tests` (35) gained an explicit method: those that wrap one provider (`self.inner` / `self.llm` with `capabilities(model)` delegated) delegate; the rest, including the routers that pick among several fakes (`golden_local` `Model`, `Producer`, golden `Router`), answer `false`.
- Item 2: a new `Unchecked` wrapper in `crates/am-app/src/run.rs` passes every call through and answers `reports_off_this_mac` `true`; `at_place` wraps the provider of every `Place::Listed` link (the step's own, after it is built in any of the three provider modes, and `fallback_link`'s), and leaves `Place::Reserved` unchanged. It is placed in run.rs and not in `wired_step`, so the tests' fixed providers get it too (`connectors_consume` runs on them). The refusal words in `am-engine/src/source_inputs.rs` now read "(a cloud Account, a local server's cloud model, a model Ollama reports as running elsewhere or whose model information could not be read, or a server on this Mac whose model the app cannot check)".
- `docs/deferred-register.md` DR-359: the row's text names what 4.17b built for (4), owner question 12, and residuals 3 and 5; status and target columns unchanged.

Files changed and how:
- Edit tool: `crates/am-domain/src/llm.rs`, `crates/am-providers/tests/ollama_remote.rs` (header comment only: "default false" became "required"), `docs/deferred-register.md`, this plan.
- `python3` find-and-replace run from the shell: `crates/am-providers/src/anthropic.rs`, `crates/am-providers/src/openai_compat.rs`, `crates/am-testkit/src/lib.rs`, `crates/am-app/src/spike.rs`, `crates/am-engine/src/run.rs`, `crates/am-app/src/run.rs` (method on `NoModelAtGate`, `Unchecked`, `at_place`, its two calls), `crates/am-engine/src/source_inputs.rs`.
- A `python3 -I` script (written with the Write tool to the scratchpad, then run) inserted the method into every test impl in `crates/am-app/tests`, `crates/am-e2e/tests` and `crates/am-engine/tests` (files listed by `git diff --stat`). A first attempt that wrote and ran the script in one shell command was refused by the commit hook ("the hook cannot tell whether this command makes a git commit"); the script was then written with Write and run alone.
- `cargo fmt --all`.

Lines (this round's build, not the red run's tests): code +77 / -8 in `crates/*/src`; test rigs +105 (35 impls) and 1 comment line.

Verification (2026-12-17, `CARGO_TARGET_DIR=~/cargo-target/s417b`, after the last source change): `cargo fmt --all --check` clean; `cargo clippy --workspace --all-targets -- -D warnings` exit 0; `cargo nextest run --workspace --no-fail-fast` 4253 passed, 8 skipped (including `ollama_remote` 16/16, `connectors_ollama_wired` 3/3, `connectors_consume`, `connectors_ollama_remote`, `rule_08_derived_records`, `rule_09_run_egress`).

## Plan Change Log

- 2026-12-17 (coordinator, after phase 2): the plan said no older test needed rewriting, but `crates/am-e2e/tests/trust/rule_09_run_egress.rs` (`a_run_reaches_only_its_pinned_loopback_endpoint`) pins a wired `local-ollama` run's exact request list. The plan's own DR-359 (4) read adds one `POST /api/show` first, to the same pinned endpoint (127.0.0.1:11434, no credential). The expected list now starts with `OLLAMA_SHOW`; the test's assertions that every hop goes to the pinned endpoint with no other host and no credential are unchanged. KEEP: the synchronous report on the adapter (no lazy read).
- 2026-12-17, PR 211 review round 1 (coordinator; reopened at 8f3d8a0). The round's spec, tests first:
  1. (medium) `LlmProvider::reports_off_this_mac` becomes **required** (no default body) in `crates/am-domain/src/llm.rs`, so every impl decides: `OllamaNativeProvider` as now; `OpenAiCompatProvider` `false` (the reserved LM Studio server and keyless loopback servers; item 2 decides those in am-app); `AnthropicProvider` `true` (always a cloud endpoint); `FakeLlm` `false`; am-app's `LocalWords` and `Deferred` pass through; `NoModelAtGate` `false` (no call); `DelayProvider` (spike) and am-engine's `CutOff` delegate or `false`; every test impl in `crates/*/tests` adds an explicit method (rig only, `false` or delegating). New test `crates/am-e2e/tests/trust/connectors_ollama_wired.rs` (+ `[[test]]`): the drop rig (`support/drop.rs`) run through `am_app::cli::wired_providers` over a real `am_net::NetEgress` on `support/egress.rs`'s scripted resolver and transport (as `rule_09_run_egress.rs`'s `Wire`): (a) the seat on `local-ollama` with the untagged model and `/api/show` answering `ollama/show_remote.json`: the run is refused naming 0 bytes and no `/api/chat` hop is made; (b) the seat's model on this Mac (`local-lmstudio` with a loaded model, as its fixtures allow) with a `fallback:` on `local-ollama` whose `/api/show` answers remote: refused the same way, no chat hop to either server; (c) a control where `/api/show` answers with neither field and the records reach the call.
  2. (medium) A keyless `openai-compatible` Account at `http://127.0.0.1:<port>` (`Place::Listed` with a loopback endpoint, `prices.rs`) counts as off this Mac for drop-folder records and anything made from them: no owner confirmation of what such a server forwards to exists, so `crates/am-app/src/run.rs` (the step's link and `fallback_link`) wraps the provider of every `Place::Listed` link so `reports_off_this_mac` is `true`; the reserved `local-lmstudio` and `local-ollama` are unchanged. Refusal words add "or a server on this Mac whose model the app cannot check". Calls without records are unaffected. Test first: in `crates/am-e2e/tests/trust/connectors_consume.rs`, `the_pinned_endpoint_decides_whether_a_record_is_sent`'s `box` case (keyless loopback) now expects the refusal, 0 bytes, no call (an older test rewritten to the new rule), and the reserved Account case (`local-lmstudio`, the fixture's own seat) still reads the records. Owner question 12.
  3. (low) Re-reading `/api/show` just before the first record-bearing call: **residual**, not built (a model swapped to a cloud one between plan and call is read at the next run's plan); in the PR body and DR-359's row.
  4. (low) `crates/am-providers/tests/ollama_remote.rs` adds: a timeout (an egress client that answers `EgressError` for a timeout), an answer over the size cap, a 3xx answer, a body `[]`, `remote_host` `true` and `{}` (both `Remote`), a whitespace-only `remote_host` (`OnThisMac`). Each `NotRead` except as named.
  5. (low) Sequential per-link reads: **residual**, not built (each read is bounded by `Limits::default().per_request`, as the window read already is per link); in the PR body and DR-359's row.
  `docs/deferred-register.md` DR-359 row text names what 4.17b built and items 2, 3 and 5 (docs line only).
- 2026-12-17, PR 211 review round 2 (coordinator; reopened at 067adb8; three lows, no source change):
  1. DR-359's row and the PR body add a residual of (4): a process on `127.0.0.1:1234` is trusted as the reserved `local-lmstudio` Account by its port alone (`OpenAiCompatProvider` reports nothing), so a proxy there that forwards to a cloud model gets drop-folder records. Owner question 13.
  2. `connectors_consume.rs`'s `the_pinned_endpoint_decides_whether_a_record_is_sent` is renamed `records_reach_only_a_checked_model_on_this_mac` and adds: the keyless loopback Account (`box`) on a step with no Source input runs, is called once, and its ledger row is local and priced 0. This asserts behaviour already built (no red run; no new behaviour).
  3. The PR body's Lines section covers the whole story against main, code and tests apart.

## Review Triage Log

### 2026-12-17 — Review pass
- verdicts: 6 findings — high 0, medium 1, low 2, false 1, maybe-false 2
- findings:
  - `[false]` `[reject]` Verification not recorded after the rule_09 edit — the review ran while the workspace run (fmt, clippy `-D warnings`, `cargo nextest run --workspace`) was in flight; its result is recorded under Auto Run Result, and the gate runs again at commit.
  - `[low]` `[reject]` `/api/show` is read once per step and per fallback, not once per model — real, but each read is one loopback request to the reserved endpoint the window read already calls per step; a per-run cache would add state to `wired_step` for no safety gain. The comment's "once per planned model" stands for one read per planned link.
  - `[maybe-false]` `[defer]` No end-to-end test drives `wired_step` → `ollama_place` → `with_place` → `LocalWords` pass-through with `/api/show` answering `remote_host` — if a later change dropped the pass-through, records would reach a renamed cloud model unflagged (medium, unverified); settled by a wired drop-folder run on a fake transport (rule_09's `Wire` plus the drop rig).
  - `[maybe-false]` `[defer]` A fallback reported off this Mac is untested, and the tests-only `Deferred` answers `false` for an untried fallback — production builds every fallback through `wired_step`, so the adapter carries its place; settled by the same wired test with a local primary and a reported-remote fallback (medium, unverified).
  - `[low]` `[patch]` The added service price's sentence claimed uses "refused for having no price can now run", which nothing builds — reworded to "…, which had none: its use is now counted at that price." (the test asserts only the id).
  - `[medium]` `[reject]` rule_09's expected hop list was changed after the red run — the change is the plan's own DR-359 (4) request on the same pinned endpoint, recorded in the Plan Change Log; called out in the PR body, no code change.

- 2026-12-17, PR 211 review round 1 (coordinator): items 1, 2 and 4 built tests first; items 3 (no re-read of `/api/show` before the first record-bearing call) and 5 (sequential per-link reads, each bounded by the per-request limit) kept as residuals in DR-359. The frontmatter's two deferred items are settled by `connectors_ollama_wired` (a: remote report through `wired_step`; b: remote fallback). Verification: fmt clean, clippy -D warnings exit 0, nextest workspace 4253 passed, 8 skipped.
- 2026-12-17, PR 211 review round 2 (coordinator): three lows, all patched without a source change (Plan Change Log). Verification: `cargo nextest run -p am-e2e --test connectors_consume` 3 passed; `cargo fmt --all --check` clean; `cargo clippy -p am-e2e --all-targets -- -D warnings` exit 0; the commit gate runs `just check`.

## Owner questions (built the conservative way; recommendation each)

1. **`cleanup: delete` stays refused** (ticket 17 says this story lifts it; PR 209 Q4 open): lifting it before story 18 holds Reload and startup would let a hand edit permanently delete dropped files unconfirmed. *Recommend: 4.18 lifts it with the typed Source id.*
2. **4.32's cloud-model drop-folder refusal stays** (PR 209 Q5 open): a per-Source confirmation needs story 18's record. *Recommend: 4.18.*
3. **Owning team of a document id no step declares any more** needs the approved grant set's last-owner record (Q17 moved it to 4.18). *Recommend: 4.18.*
4. **"Run parsers without OS isolation"** does not exist as a setting (4.16 built no override), so there is nothing to classify. *Recommend: the story that adds the setting classifies it; Sofia names that story.*
5. **The Local search engine list** has no config field yet (AD-45, epic 12). *Recommend: the same rule.*
6. **`accept_migrations`** keeps part a's never-firing check (Design Notes). *Recommend: keep.*
7. **An added service price** is `price_added` (Design Notes). *Recommend: keep.*
8. **`/api/show` not read** counts as off this Mac for drop-folder records. *Recommend: keep.*
9. **DR-301** (an Undo of an Account remove does not restore its `call_timeouts`): triaged "record it, change no guard"; unchanged. *Recommend: close as won't-fix in v1 (the UI Undo of a remove arrives with 5.5).*
10. **DR-359 (1) to (3)** stay open: the read tools and table-output Sources they guard are not built. *Recommend: keep the row open for 4.9 and table-output Sources.*
11. **Ticket 17's verify line** "a patch adding a model or a rate ... not widening" is refined by Q18 here; Sofia owes the verify text. *Recommend: Sofia amends it.*
12. **(PR 211 round 1) A keyless loopback Account** (`openai-compatible` at `http://127.0.0.1:<port>`, not a reserved one) gets no drop-folder records, nor anything made from them, since the app cannot tell what such a server forwards to and no owner confirmation for it exists. *Recommend: keep until an owner confirmation per Account exists (with story 18's destinations or the Account card, 5.5).*
13. **(PR 211 round 2) The reserved `local-lmstudio` Account is trusted by its port** (`127.0.0.1:1234`): any process there that forwards to a cloud model gets drop-folder records; LM Studio has no `/api/show`-like report the app reads. *Recommend: keep as a DR-359 residual for v1; the owner's confirmation per Account (question 12's mechanism) should cover the reserved LM Studio Account too, or the app reads LM Studio's own model listing if it ever says where a model runs.*

## Auto Run Result

- **Summary:** `price_added` and `rate_added` (owner Q18) in the one classifier; L4, L5 and DR-380 corrections; `local-ollama` models that `/api/show` reports as remote (or that it does not answer for) are off this Mac for drop-folder records (DR-359 (4)).
- **Files:** `crates/am-domain/src/widening.rs` (two kinds), `crates/am-domain/src/llm.rs` (`reports_off_this_mac`), `crates/am-config/src/widening.rs` (prices, cloud moves, trigger edges, replaced reviews), `crates/am-providers/src/local.rs` (`OllamaPlace`, `ollama_place`), `crates/am-providers/src/ollama_native.rs` (`with_place`), `crates/am-app/src/providers.rs` (wired read, `LocalWords` pass-through), `crates/am-app/src/run.rs` (tests-only `Deferred` pass-through), `crates/am-engine/src/source_inputs.rs` (`on_this_mac`, words); the tests listed under Red run; `rule_09_run_egress.rs` hop list (Plan Change Log); a clippy fix in `ollama_remote.rs` (unit-variant patterns, `sed`).
- **Review:** 6 findings; 1 low patched (service-price sentence); 2 maybe-false deferred (no wired end-to-end test of the report chain, no fallback test; frontmatter `deferred`); 3 rejected (Review Triage Log).
- **Follow-up review recommended:** false (patched: high 0, medium 0, low 1).
- **Verification (2026-12-17, `CARGO_TARGET_DIR=~/cargo-target/s417b`), after the last change:** `cargo fmt --all --check` clean; `cargo clippy --workspace --all-targets -- -D warnings` exit 0; `cargo nextest run --workspace` 4242 passed, 8 skipped.
- **Residual risks:** the deferred wired-chain test; one `/api/show` request per planned `local-ollama` link; owner questions 1 to 11.

## Finishes

- finished 2026-12-16T20:57:16Z, source 2267752e32ba
- finished 2026-12-16T21:25:12Z, source aa26cda40d06
- finished 2026-12-16T21:38:27Z, source aa26cda40d06
