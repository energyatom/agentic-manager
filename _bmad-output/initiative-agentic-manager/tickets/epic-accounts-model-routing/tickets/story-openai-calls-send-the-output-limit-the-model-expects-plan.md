---
title: 'OpenAI calls send the output limit the model expects'
type: feature
ticket: 11
created: '2026-12-01'
status: built
baseline_revision: '5c7bda023eba6cd874ce2fb7e821e2fd062ea3c4'
after: [3, 5, 6, 12, 14]
route: full
route_source: auto
risk: low
review: quick
review_source: pinned
lenses_ran: [quick]
review_loop_iteration: 0
followup_review_recommended: false
context:
  - '{project-root}/AGENTS.md'
  - '{project-root}/docs/deferred-register.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-accounts-model-routing/epic-accounts-model-routing.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-accounts-model-routing/tickets/story-seat-model-fallback-and-recommended-model-plan.md'
warnings: []
deferred: []
---

<intent-contract>

## Intent

**Problem:** The OpenAI-chat adapter always sends `max_tokens`. Newer OpenAI cloud models (reasoning `o`-series, `gpt-5` family; assumption) refuse it and want `max_completion_tokens`, so a seat or `accounts test` on such a model fails with an HTTP 400.

**Approach:** Add a shipped `templates/capabilities.yaml` with an optional per-model `output_limit_field`, merged under `models/capabilities.yaml`. An `openai` Account's adapter sends the field the facts name (default `max_tokens`); on an HTTP 400 naming the field as unsupported it retries once with the other field. Compatible and local endpoints keep `max_tokens` unless their capabilities say otherwise.

## Boundaries & Constraints

**Always:** Only the output-limit key of the request body changes; the retried body is byte-identical to the first except for that key. The retry is inside one `LlmProvider::stream` call: one reservation, one ledger entry, usage from the answering stream only (the refused request streamed nothing and has no usage). Error text stays redacted (`send_cancellable`). All traffic through `EgressClient` to the Account's pinned endpoint.

**Never:** Retry on any status other than 400, on a 400 that does not name `max_tokens` or `max_completion_tokens`, or more than once. No retry for `openai-compatible`, `local-lmstudio` or `local-ollama` Accounts. No new network host, key, or setting that is not a capabilities field. Do not redo story 6's reasoning read-apart, empty-answer failure or `accounts test` token limit. No department vocabulary in `crates/`. No live call in tests.

## I/O & Edge-Case Matrix

| Scenario | Input / State | Expected Output / Behavior | Error Handling |
|---|---|---|---|
| Marked model | `openai` Account, model the capabilities mark `max_completion_tokens` | One request, body has `max_completion_tokens: N`, no `max_tokens` | none |
| Unmarked model | `openai`, model not in the facts | Body has `max_tokens` | none |
| Refusal retried | `openai`, unmarked model; server answers 400 naming `max_tokens` unsupported | Second request with `max_completion_tokens` (rest identical); stream succeeds | none |
| Reverse refusal | `openai`, marked model; 400 naming `max_completion_tokens` | Second request with `max_tokens` | none |
| Second refusal | Retry also 400 | The second error returned (redacted), no third request | `ProviderError::Http` |
| Other 400 / 401 / 429 / 5xx | any | Returned unchanged, one request | as today |
| Compatible endpoint | `openai-compatible` or local, no capability | `max_tokens`; a 400 naming it is not retried | as today |
| Compatible, marked | project `models/capabilities.yaml` sets `output_limit_field` for its provider and model | that field is sent, no retry | as today |
| `accounts test` | `openai` Account, marked model | request body has `max_completion_tokens` with story 6's limit, not `max_tokens`; the printed result line unchanged | as today |
| Bad value | `output_limit_field: foo` in a project file | validate finding naming the allowed values | finding |

</intent-contract>

## Code Map

- `crates/am-providers/src/openai_compat.rs` -- `request_body` (the `"max_tokens"` line), `stream`; add the field choice and the one retry here. Do not touch SSE parsing, reasoning split or tool-call assembly.
- `crates/am-providers/src/common.rs` -- `send_cancellable` returns `ProviderError::Http { status, body }` (redacted, <=2,000 bytes); the retry reads that, no change.
- `crates/am-domain/src/llm.rs` -- add `OutputLimitField { MaxTokens, MaxCompletionTokens }` (`as_str`, `other`, `parse`) beside `ModelCapabilities`; no signature change to `LlmProvider` or `ChatRequest`.
- `crates/am-config/src/entities.rs` (`ModelCapability`), `kinds.rs` (`CAPABILITIES_KEYS` ~70, `capabilities` ~805) -- add `output_limit_field: Option<String>`-like field, validated to the two values. `canon.rs` reads `CAPABILITIES_KEYS` for key order; keep it in step.
- `crates/am-config/src/lib.rs` -- `parse_prices` (~203) is the model: add `parse_capabilities(text)` and `shipped_capabilities()` (`include_str!("../../../templates/capabilities.yaml")`, as `role_templates.rs` does).
- `templates/capabilities.yaml` -- new shipped defaults (Structural Seed lists it; only `prices.yaml` exists). Output-limit facts only in this story; other flags stay as the project file's. `agentic validate` runs over `templates/`, so it must parse.
- `crates/am-app/src/providers.rs` (`wired_step`, `Place::Listed`, ~213) and `crates/am-app/src/accounts.rs` (`test`, ~1765-1780) -- build the adapter with the facts for that Account's provider. Share one helper (`output_limit_policy(provider, project_caps)`) so both paths agree. Merge: project `models/capabilities.yaml` wins over shipped, field by field (as `crates/am-app/src/routing.rs` ~105 does for tools/context).
- `crates/am-domain/src/routing.rs` -- `ModelFact`: not changed (the output-limit field is not a routing fact).
- `crates/am-testkit/src/lib.rs` -- `FakeEgress::respond_if(url, body_part, resp)` and `requests()` serve the 400-then-200 pair: 400 for body containing `"max_tokens"` (quoted), 200 for `"max_completion_tokens"`. No testkit change expected.
- `fixtures/http/openai_compat/` -- add `openai_refusal_max_tokens.json` and `openai_refusal_max_completion_tokens.json` (hand-written error bodies in OpenAI's shape, no key, no network); reuse an existing `.sse` for the success.
- `docs/deferred-register.md` -- new row (see tasks). Do not edit architecture or tickets.
- Not touched: `am-config::is_widening` does not exist yet (story 4.17 builds it). Classification, for 4.17 to carry: `output_limit_field` is NOT widening (it names a request key for a model the config already lets the seat call; no new host, tool, spend ceiling or file access). Record it in the Implementation Notes and in the field's doc comment so 4.17's exhaustive match has the answer.

## Tasks & Acceptance

**Execution (tests first, see them fail, log the red run before any `src/` change):**
- [ ] `crates/am-providers/tests/output_limit.rs` -- failing tests: marked model carries `max_completion_tokens` and not `max_tokens`; unmarked carries `max_tokens`; 400-naming-`max_tokens` retried once, identical except the key, succeeds, outcome and usage from the second stream; reverse refusal; second 400 gives `Http` and exactly two requests; 400 not naming a field, 401, 429, 500: one request; compatible and local adapters: `max_tokens`, no retry; compatible marked by capabilities sends that field.
- [ ] `crates/am-app/tests/accounts_output_limit.rs` -- `agentic accounts test` (as `accounts_cli.rs` drives it, FakeEgress, FakeSecretStore canary key) on an `openai` Account with a marked model: the recorded request has `max_completion_tokens`, no `max_tokens`, and the same limit story 6 sets; the unmarked model sends `max_tokens`; the retry path through `accounts test` prints the normal answered line. (No `agentic run` test on an `openai` Account: story 2.6's `NoKeyInRuns` refuses every keyed Account in runs until 4.18, so a run never reaches this adapter on `openai` yet; the adapter tests own the run path.)
- [ ] `crates/am-config/tests/` (or the `kinds.rs` unit tests) -- `output_limit_field` parses, rejects other values with a finding, canonical write keeps it; `templates/capabilities.yaml` parses clean; project entry overrides shipped.
- [ ] `crates/am-domain/src/llm.rs` -- `OutputLimitField`.
- [ ] `crates/am-config/src/{entities,kinds,canon,lib}.rs`, `templates/capabilities.yaml`, `docs/config-schema.md` (field row) -- field, parser, shipped file and loader.
- [ ] `crates/am-providers/src/openai_compat.rs` -- `with_output_limit(field_for_model, retry)`; `request_body` writes the chosen key; `stream` retries once on a qualifying 400.
- [ ] `crates/am-app/src/{providers,accounts}.rs` -- one helper; both call sites use it; retry on only when the Account's provider is `openai`.
- [ ] `docs/deferred-register.md` -- add a row at the next free DR id at commit time (DR-233 or later; another PR may take it): the owner runs `agentic accounts test` once against a real OpenAI Account with a `max_completion_tokens` model after story 5's redaction layer and leak scan, runs `just leak-scan`, records the result; deferred, target 4.13, must-close yes, open (same shape as DR-215).
- [ ] Implementation Notes -- the marked-model list, its source, and the AD-15 classification.

**Acceptance Criteria:**
- Given an `openai` adapter built with the shipped facts and a model marked `max_completion_tokens`, when `stream` is called, then the request body FakeEgress saw has `max_completion_tokens` and no `max_tokens`.
- Given the same adapter and an unmarked model whose first answer is a 400 naming `max_tokens`, when `stream` is called once, then FakeEgress saw exactly two requests, equal but for that key, and the one outcome carries the second answer's text and usage.
- Given an `openai-compatible` or local Account, when a request is sent, then it carries `max_tokens`, and a 400 is not retried.
- Given `agentic accounts test` on an `openai` Account for a marked model, then its request carries `max_completion_tokens`.
- Given a project `models/capabilities.yaml` entry with `output_limit_field`, then it overrides the shipped one, and a bad value is a validate finding.
- Given every story 6 test (reasoning apart, empty answer, test limit), they pass unchanged.

## Implementation Notes

### Red run (tester, 2026-12-01)

Command: `CARGO_TARGET_DIR=/Users/hiteshmamgain/cargo-target/agentic-manager cargo nextest run -p am-providers output_limit`, then the same for `-p am-config capabilities_` and `-p am-app --test accounts_output_limit`. All three fail to compile on the missing API (no `src/` change yet):

- am-providers (`tests/output_limit.rs`, 14 tests): `error[E0432]: unresolved import am_domain::OutputLimitField`; `error[E0599]: no method named with_output_limit found for struct OpenAiCompatProvider` (9 sites).
- am-config (`tests/capabilities_output_limit.rs`, 6 tests): `unresolved imports am_config::parse_capabilities, am_config::shipped_capabilities`; `unresolved import am_domain::OutputLimitField`; `no field output_limit_field on type ModelCapability`.
- am-app (`tests/accounts_output_limit.rs`, 7 tests): `unresolved import am_app::providers::output_limit_policy`; `unresolved imports am_config::parse_capabilities, shipped_capabilities`; `unresolved import am_domain::OutputLimitField`.

API the tests pin (implementer follows it, or changes the tests with a note): `am_domain::OutputLimitField { MaxTokens, MaxCompletionTokens }` with `as_str`, `other`, `parse(&str) -> Option<Self>`; `OpenAiCompatProvider::with_output_limit(BTreeMap<String, OutputLimitField>, retry: bool)` (models not in the map send `max_tokens`; no call means no retry); `am_config::{parse_capabilities(&str) -> (Capabilities, Vec<Finding>), shipped_capabilities() -> Capabilities}`; `ModelCapability::output_limit_field: Option<OutputLimitField>`; `am_app::providers::output_limit_policy(provider, &Capabilities) -> OutputLimitPolicy { pub retry, field_for(model) }`. The shipped file must mark `openai` / `gpt-5-mini` as `max_completion_tokens` and hold output-limit facts only. The `accounts_output_limit.rs` add step runs without opening a project; if `accounts add` needs one, open one as `accounts_cli.rs` does (not yet seen green).

### Implementation (coder, 2026-12-01)

- Marked models, shipped in `templates/capabilities.yaml`: `openai` `o1`, `o3`, `o4-mini`, `gpt-5`, `gpt-5-mini`, `gpt-5-nano` (`max_completion_tokens`). Source: OpenAI's chat completions API reference, read 2026-12-01 ("max_tokens is deprecated in favor of max_completion_tokens, and is not compatible with o-series models"). The file carries no comments because a comment in a capabilities file is a validate warning; this note holds the source.
- AD-15 classification for story 4.17: `output_limit_field` is NOT widening (also in the field's doc comment).
- `accounts test` opens no project, so it uses the shipped facts only; a run passes the snapshot's capabilities. `xtask/tests/register.rs` computes the entry count from the file, so it needed no edit; the new row is DR-233.

## Plan Change Log

## Review Triage Log

### 2026-12-01 — Review pass
- verdicts: 9 findings — high 0, medium 0, low 5, false 2, maybe-false 0 (2 plan-text findings rejected as plan edits)
- findings:
  - `[low]` `[reject]` `accounts test` builds the policy from the shipped facts only, so a project `models/capabilities.yaml` override does not reach it — by design: `accounts test` is user-level and opens no project (Implementation Notes); the `openai` retry still corrects a missed model with one extra request.
  - `[false]` `[reject]` `wired_step` passes the Account id for the policy on one branch — that branch is `Place::Reserved`, whose ids are the fixed `local-lmstudio`/`local-ollama`; `Place::Listed` passes `account.provider` (providers.rs:261), so a user Account named `openai` gets its provider's policy.
  - `[low]` `[reject]` the key choice is computed in `request_body` and again in `stream` — both read the same map with the same default; no caller diverges today, and folding them adds a parameter.
  - `[false]` `[reject]` the retry body built with `.ok()` hides an error — the first body built from the same request already succeeded, so the retry body cannot fail differently.
  - `[low]` `[reject]` a 400 that only mentions the key (for example a minimum value) is retried once — the plan's Design Notes accept the textual test; the retry is bounded to one and returns the second error.
  - `[low]` `[reject]` `#[allow(clippy::too_many_arguments)]` on `wired_step` — cosmetic; a context struct is a refactor for the 2.8 sweep.
  - `[low]` `[reject]` the shipped file has no source comment as the Design Notes say — a comment is a validate warning and the test requires zero findings; source and date are in the Implementation Notes.
  - `[reject]` Design Notes say the list uses ids the prices file names; only `gpt-5-mini` is there, the other five come from OpenAI's reference wording and third-party docs (plan text; not edited).
  - `[reject]` Task checkboxes unticked (plan text; not edited).

## Design Notes

- Why the facts live in the capabilities files: epic R1/R4 and AD-35 already make them the one place for per-model facts, "shipped file overridden by `models/capabilities.yaml`". No new file or setting.
- Default for an unknown model on `openai` is `max_tokens` (what works for chat models today), so a new marked model costs one refused request until the shipped list is updated; the retry hides that. Exact model ids, no prefix matching, keeps the list honest and small.
- The refusal test is textual: status 400 and the redacted body contains `max_tokens` or `max_completion_tokens`, naming the one that was sent. A 400 for another reason is returned as today.
- The retry never reaches the fallback wrapper (`fallback.rs` sees one `stream` call). DR-231/232 (3.8) are unaffected.
- Retry scope (manager, 2026-12-01): the ticket settles it: the retry is for an `openai` Account; "compatible endpoints keep `max_tokens` unless their capabilities say otherwise", so a compatible endpoint changes field only through capabilities, never by retry.
- Marked models (manager, 2026-12-01, checked against OpenAI's API reference wording, "deprecated in favor of `max_completion_tokens`, and is not compatible with o-series models", and third-party docs listing o1/o3/o4 and gpt-5+ as needing it): the shipped file marks the `o1`, `o3`, `o4-mini` and `gpt-5` family ids the prices file already names (exact ids only); its source comment says so with the date. The retry covers any id the list misses.
- Example, marked model body: `{"model":"<id>","messages":[...],"max_completion_tokens":256,"stream":true,"stream_options":{"include_usage":true}}`.

## Verification

**Commands:**
- `cargo nextest run -p am-providers output_limit` -- expected: red before `src/`, green after
- `cargo nextest run -p am-app accounts_output_limit` -- expected: green
- `cargo nextest run -p am-config capabilities` -- expected: green
- `cargo nextest run -p am-providers -p am-app` -- expected: story 2.3, 2.6 and 2.10 tests unchanged and green
- `cargo xtask check-deps` -- expected: no new crate edge
- `just check` -- expected: fmt, clippy `-D warnings`, nextest, `agentic validate` over `templates/` and `fixtures/` all pass

**Manual checks:**
- Owner's real-key run is not part of acceptance; it is the new deferred-register row (target 4.13).

**Size estimate:** code about 230 lines (adapter 70, am-domain 25, am-config 60, am-app 40, shipped file 25, register/docs 10); tests about 420 lines (providers 200, am-app 150, am-config 70) plus 2 small fixtures. Well under the ~4,000-line code stop.

## Auto Run Result

- Change: for an `openai` Account the OpenAI-compatible adapter sends the output-limit key the model needs (`max_completion_tokens` for the models `templates/capabilities.yaml` marks: o1, o3, o4-mini, gpt-5, gpt-5-mini, gpt-5-nano), overridable per project in `models/capabilities.yaml` (`output_limit_field`), and retries once with the other key on a 400 naming the key sent; compatible and local endpoints keep `max_tokens` unless their capabilities say otherwise, with no retry. `accounts test` uses the shipped facts.
- Files: `am-domain` `OutputLimitField`; `am-config` field, parser, `parse_capabilities`, `shipped_capabilities`; `am-providers` `with_output_limit` and the retry; `am-app` `output_limit_policy` for runs and `accounts test`; `templates/capabilities.yaml`; `docs/config-schema.md`; DR-233 (owner's real-key check, by 4.13); tests in `am-providers`, `am-config`, `am-app` and two refusal fixtures.
- Size: production code about 200 lines, tests about 890 lines.
- Review (quick, Sonnet per the owner's model rule): 9 findings, none patched, none deferred; all rejected with reasons above.
- Follow-up review recommended: false (nothing patched).
- Verification: red run logged before any `src/` change; `just check` 1,994 passed, 8 skipped (after the manager's `cargo clean -p xtask` for stale xtask artifacts left by a worktree build).
- Residual risk: the marked-model list is from docs, not a live call (DR-233 closes it).
