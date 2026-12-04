---
title: 'Ollama calls send num_ctx through its native API'
type: feature
ticket: '20'
created: '2026-12-04'
status: built
baseline_revision: '3854dc51f8e1e20424ae0e08532297aa6b5ec49c'
route: full
route_source: auto
risk: medium
review: 'thorough'
review_source: ''
lenses_ran: [blind-hunter, edge-case-hunter, verification-gap, intent-alignment]
review_loop_iteration: 2
context:
  - '{project-root}/_bmad-output/initiative-agentic-manager/architecture-agentic-manager/architecture-agentic-manager.md'
  - '{project-root}/fixtures/http/ollama/NOTE.md'
---

<frozen-after-approval reason="human-owned intent — do not modify unless human renegotiates">

## Intent

**Problem:** Calls to `local-ollama` go through Ollama's OpenAI-compatible endpoint, which sends no `num_ctx`, so 3.10 checks every Ollama prompt against the smaller of the loaded window and the model's own `num_ctx` (else 4,096). A model without `num_ctx` (the golden-local model `qwen3.5:4b`, live today: no `num_ctx` in `/api/show`, loaded at 32,768 on Ollama 0.40.19, runner `mlx`) is checked at 4,096 even though it runs at 32,768, so F1's prompts pause with an overflow Question (DR-244).

**Approach:** Calls to the reserved `local-ollama` Account go through a new native `/api/chat` adapter in `am-providers` that sends `options.num_ctx` equal to the window the engine checked the prompt against; the 3.10 reload lowering for loaded Ollama models is lifted, so the check uses the window that is sent. LM Studio and every other compatible endpoint keep the compatible adapter.

## Boundaries & Constraints

**Always:** only 127.0.0.1:11434 is contacted, as `Caller::Account` with no credential, through `EgressClient` (same loopback exception and redaction as 2.4); the window journaled on the call row equals the `num_ctx` sent; Ollama native types stay private to `am-providers` (never in am-domain or a port signature); a prompt over the sent window still pauses with a Question, nothing cut; no Account or key needed (RULE-20); tests on recorded fixtures with `FakeEgress`, no network, no real model.

**Never:** a `num_ctx` on an OpenAI-compatible request; a sent `num_ctx` different from the checked window; a window above 4,096 that no server reported as loaded; a new host, port or egress rule; a new dependency; editing AD-31, the ticket or the register to fit the code.

## I/O & Edge-Case Matrix

| Scenario | Input / State | Expected Output / Behavior | Error Handling |
|---|---|---|---|
| Loaded, no num_ctx | `/api/ps` 32,768; `/api/show` no `num_ctx` | checked and sent at 32,768, source Loaded, no lowering warning | none |
| Not loaded | `/api/ps` empty; bare load; ps then 32,768 | LoadedOnDemand 32,768, sent 32,768 | load fails → today's capped path, sent = capped value |
| Over the window | prompt + reply budget > sent window | overflow Question, no `/api/chat` request | as 3.10 |
| LM Studio | same step on `local-lmstudio` | compat body unchanged, no `num_ctx` | none |
| Native reply | NDJSON content, thinking, tool call, `prompt_eval_count`/`eval_count` | same `ChatOutcome` and ledger settle as a compat reply | odd stream → raw-stream sink (3.26) |
| No window known | request with no window (e.g. `accounts test`) | native call with no `num_ctx` | none |

## Owner decisions (2026-12-04, final; epic 4 Notes, AD-31 as amended)

- D1 (Q1): 4.20 builds before 3.13; today's live facts (Ollama 0.40.19 loaded `qwen3.5:4b`, no `num_ctx` in `/api/show`, at 32,768, runner `mlx`) replace 3.13's reload check as input.
- D2 (Q2): `am_domain::ChatRequest.context_window` is set only by am-engine from the checked window; a test proves a provider cannot raise, lower or fill it, and the Ollama adapter copies it into `options.num_ctx` unchanged.
- D3 (Q3): 3.10's load on demand stays; a loaded model is sent its loaded window (`/api/ps`); the call sends the window the model actually loaded at.
- D4 (addition; Q1 and Q2 of the second round, owner 2026-12-04): an unloaded model is sent the default window, 32,768 unless the Accounts file's top-level `local_windows` map sets another for that built-in local id, capped by the model's maximum from `/api/show`, never the full maximum by default. The map accepts only built-in local Account ids as keys and a number of tokens as each value, refuses any other key, and its number is capped at the model's maximum; AD-17 is unchanged; in v1 only `local-ollama`'s value has an effect (a `local-lmstudio` key is accepted). For `local-ollama` only, the load request sends `options.num_ctx` set to that window, and the call sends the window Ollama reports after loading (`/api/ps`).
- D5 (AD-31 Q1): when `/api/show` gives no maximum, 4,096 is sent, only with 3.10's half-window reply budget (2,048); a test shows a prompt of about 1,400 tokens fits at that fallback and is sent.
- D6 (AD-31 Q2): the `local_windows` map is a new Accounts-file field, classified for `am-config::is_widening` (AD-15) as not widening (4.17 builds `is_widening`; until then the field's doc records it, as `output_limit_field`'s does; owner, 2026-12-04).
- D7 (Q4): only `local-ollama` uses the native API; LM Studio and every compatible call are unchanged byte for byte; owner-added Ollama Accounts are DR-274.
- D8 (Q5): the three native replies were captured live by the manager on 2026-12-04 and are recorded in `fixtures/http/ollama/` (NOTE.md).
- D9: DR-244 closes with this story.
- D10 (owner, 2026-12-04, before merge): once am-engine sets the window it cannot be cleared or changed by a provider, and a `local-ollama` call with no `num_ctx` is refused rather than sent.
- D11 (owner, 2026-12-04, before merge): `local_windows` accepts only `local-ollama`; validate refuses `local-lmstudio` with a message that its window is set in LM Studio itself.

</frozen-after-approval>

## Code Map

- `crates/am-providers/src/openai_compat.rs` -- compat adapter; reuse its message mapping, `split_thinking`/`<think>` handling, tool-call assembly, `finish`, raw-stream and output-limit patterns. `OpenAiCompatProvider::ollama` stops being used for runs; keep `lm_studio`/`new` unchanged.
- `crates/am-providers/src/local.rs` -- `context_window` (L503) and `reload_checked` (L621): drop the Ollama lowering (Loaded/LoadedOnDemand use the reported window); for an unloaded Ollama model read `ollama_maximum` first, load with `options.num_ctx` = D4's window (D5's 4,096 when no maximum, source `Default`, so the reply budget halves), and on an impossible load use D4's window as source `Provider`. New `context_window_at(…, local_window: Option<u32>, …)`; `context_window` keeps its signature (32,768 default). Add `OLLAMA_CHAT = "/api/chat"`, `DEFAULT_LOCAL_WINDOW = 32_768`.
- `crates/am-providers/src/common.rs` -- shared renderers and `egress_error`; move any helper both adapters need here.
- `crates/am-providers/src/sse.rs` -- SSE only; the native stream is NDJSON (a line splitter in the new module).
- `crates/am-domain/src/llm.rs` L80 `ChatRequest` -- `context_window: Option<CheckedWindow>` (Design Notes); every other constructor site writes `None`.
- `crates/am-config/src/kinds.rs` `accounts` (L496), `ACCOUNTS_KEYS` (L62); `user_accounts.rs` `UserAccounts`, `SCHEMA_FIELDS` -- parse and check `local_windows`; `docs/config-schema.md` documents it.
- `crates/am-app/src/run.rs` L951 and `providers.rs` `RunProviders::windows`/`LocalWindows` -- hand the pinned Accounts file's `local_windows` to the window read.
- `xtask/src/seam_guard.rs` `SEAMS` -- `engine_checked` named only in am-domain's `llm.rs` and am-engine's `run.rs`.
- `crates/am-engine/src/run.rs` L3727-3815 -- window check; after `checked` is set, `request.context_window = Some(tokens)`.
- `crates/am-app/src/providers.rs` `wired_step` L306-307 -- `LOCAL_OLLAMA` builds the native adapter; `crates/am-app/src/accounts.rs` L2156-2160 and `smoke.rs` -- same for test/smoke.
- `crates/am-providers/tests/context_window.rs` L840-895 -- two tests pin the lowering; they change to the lifted rule.
- `fixtures/http/ollama/` -- existing compat SSE and ps/show fixtures; new native NDJSON beside them.
- Do not touch: `am-net` (host/port check already covers 127.0.0.1:11434), LM Studio paths, `xtask/src/fixed_hosts.rs`.

## Tasks & Acceptance

**Execution:**
- [ ] `fixtures/http/ollama/chat_native_*.ndjson` + `NOTE.md` -- owner-captured replies (plain, thinking + tool call, cut at `num_predict`), trimmed -- recorded evidence.
- [ ] `crates/am-providers/tests/ollama_native.rs` -- new, failing first: request is `POST /api/chat` with `options.num_ctx` = request window and `options.num_predict` = reply budget, no `num_ctx` key when window is `None`; NDJSON content, thinking, tool calls, counts map to the same `ChatOutcome` as the compat fixture; untrusted fencing and file-part refusal as compat; only 127.0.0.1:11434, no credential.
- [ ] `crates/am-providers/tests/context_window.rs` -- replace the two lowering tests: loaded 32,768 with no or larger `num_ctx` → 32,768, no warning; on-demand load keeps the loaded window.
- [ ] `crates/am-engine/tests/context_window.rs` -- the checked window reaches the provider's request; over-window still pauses with a Question and sends nothing.
- [ ] `crates/am-app/tests/run_providers.rs` (or new `ollama_native_wiring.rs`) -- a run on `local-ollama` hits `/api/chat` with `num_ctx` equal to the journaled window; the same step on `local-lmstudio` sends the unchanged compat body; ledger settles from native counts.
- [ ] `crates/am-e2e/tests/trust/rule_09_run_egress.rs` -- extend: a native Ollama run contacts only 127.0.0.1:11434.
- [ ] Red run logged, then `crates/am-providers/src/ollama_native.rs` -- `OllamaNativeProvider` (`LlmProvider`): body, NDJSON stream, outcome; `with_seat`, `with_raw_stream`.
- [ ] `crates/am-providers/src/local.rs`, `lib.rs` -- lift lowering, `OLLAMA_CHAT`, export.
- [ ] `crates/am-domain/src/llm.rs`, `crates/am-engine/src/run.rs` + constructor sites -- Q2.
- [ ] `crates/am-app/src/{providers,accounts,smoke}.rs` -- wire native adapter for `local-ollama`.
- [ ] `crates/am-config/tests/user_accounts.rs` -- `local_windows` accepted for built-in ids, any other key and a non-number value refused.
- [ ] `xtask/tests/seam_guard.rs` -- `engine_checked` outside its homes fails.
- [ ] Existing tests that replay Ollama's compatible SSE through the wired path (am-app, am-e2e) move to `/api/chat` and the native fixtures.
- [ ] `docs/deferred-register.md` -- close DR-244.

**Acceptance Criteria:**
- Given `qwen3.5:4b` loaded at 32,768 with no `num_ctx`, when a step's prompt needs 10,000 tokens, then it is sent with `options.num_ctx` 32,768 and the call row records 32,768 (before: overflow Question at 4,096).
- Given the same request on `local-lmstudio`, when it is sent, then its body equals the pre-story compat body byte for byte.
- Given a prompt over the sent window, when the step runs, then it pauses with a Question and no `/api/chat` request exists.
- Given a recorded native reply, when it settles, then the ledger row and step output equal those of the equivalent compat reply.
- Given the owner runs `just golden-local` once after merge, then the result is recorded in the plan.

## Implementation Notes

### Red run

2026-12-04, before any `src/` change (tests and fixtures only; shared `CARGO_TARGET_DIR`):

- `cargo nextest run -p am-providers --test ollama_native --test context_window` -- compile errors naming the missing API: `unresolved import am_domain::CheckedWindow`, `unresolved import am_providers::OllamaNativeProvider`, `unresolved import am_providers::local::OLLAMA_CHAT`, `unresolved imports am_providers::local::DEFAULT_LOCAL_WINDOW, am_providers::local::context_window_at`, `struct ChatRequest has no field named context_window`.
- `cargo nextest run -p am-config --test user_accounts -E 'test(local_windows)'` -- `error[E0599]: no method named local_window found for struct UserAccounts` (7x).
- `cargo nextest run -p am-engine --test context_window` -- `error[E0433]: cannot find CheckedWindow in am_domain`; `error[E0609]: no field context_window on type ChatRequest`.
- `cargo nextest run -p am-app --test run_providers --no-fail-fast` -- 14 run: 7 passed, 7 failed: `a_reserved_local_account_runs_through_am_net` (run_providers.rs:518, the request went to `/v1/chat/completions`), `a_cold_ollama_model_loads_and_runs_at_the_local_window` (:1340), `a_seat_with_no_model_runs_on_the_company_default`, `runs_leave_a_cloud_fallback_out_until_4_18`, `a_fallback_not_on_this_mac_is_left_out_with_its_real_reason`, `a_stopped_local_server_retries_then_switches_then_fails`; `an_lm_studio_call_sends_no_window` passes before and after (D7: unchanged), once its own `"options"` check stopped matching `stream_options`.
- `cargo nextest run -p am-e2e --test rule_09_run_egress --no-fail-fast` -- 3 run: 1 passed, 2 failed: `a_run_reaches_only_its_pinned_loopback_endpoint` (:377, hops still `/api/show` and `/v1/chat/completions`), `a_run_never_calls_the_keychain` (:473).
- `cargo nextest run -p xtask --test seam_guard` -- 16 of 23 run before the stop at the first failure: 15 passed, 1 failed: `a_checked_window_made_outside_the_engine_fails` (seam_guard.rs:1143, the guard does not know `engine_checked`).

### Red run (round 2: owner's changes before merge, 2026-12-04)

Owner, verbatim: "once am-engine sets the window it can't be cleared or changed by a provider, and a local-ollama call with no num_ctx is refused rather than sent." and "local_windows accepts only local-ollama; validate refuses local-lmstudio with a message that its window is set in LM Studio itself." Tests written first, before any `src/` change of this round:

- `cargo nextest run -p am-providers --test ollama_native` -- compile errors naming the missing API: `error[E0599]: no associated function or constant named not_checked found for struct CheckedWindow`; `error[E0277]: can't compare u32 with Option<_>`; `error[E0308]: mismatched types`.
- `cargo nextest run -p am-config --test user_accounts --no-fail-fast` -- 32 run: 31 passed, 1 failed: `local_windows_refuses_local_lmstudio_whose_window_is_set_in_lm_studio`.
- `cargo nextest run -p xtask --test seam_guard --no-fail-fast` -- 24 run: 23 passed, 1 failed: `a_provider_that_clears_or_makes_a_window_fails`.
- `cargo nextest run -p am-app --test accounts_local --no-fail-fast` -- 30 run: 26 passed, 4 failed: `test_of_local_ollama_sends_its_checked_window_or_nothing`, `test_of_a_stopped_local_account_says_its_server_is_not_answering`, `test_cut_while_thinking_says_so`, `test_of_a_thinking_model_shows_only_its_answer` (the test call sends no window and reads none).

Design (round 2): `ChatRequest.context_window` is a `CheckedWindow` (no `Option`), its inner value private, read with `tokens() -> Option<u32>`; its two makers are seam-guarded: `engine_checked` only in am-domain's `llm.rs` and am-engine's `run.rs` and `window.rs`; `no_window_checked` only in am-domain's `llm.rs`, `crates/am-engine/src/`, and am-app's `accounts.rs` and `spike.rs` (the request builders), so no provider can clear, raise, lower or replace one. The native adapter refuses a request with no window (`ProviderError::Protocol`, nothing sent). `agentic accounts test local-ollama` therefore asks am-engine's new `window::checked_request` (the same read, budget halving and count as a run) and sends that window, or refuses in words with no `/api/chat` request. `local_windows` takes only `local-ollama`; `local-lmstudio` is an Error saying its window is set in LM Studio itself.

### After the red run

- Implemented in the order of Tasks; `src/` changes only after the Red run entry above.
- Existing tests that replayed Ollama's compatible SSE through the wired path (am-app `accounts_local`, `run_thinking`, `smoke_local`, `gate_cli`; am-e2e `taint_reasoning_kept_apart`, `rule_09_local_discovery` support) were moved to `/api/chat`, replaying the same captures re-written as NDJSON by the new `am_testkit::ollama_native_from_sse` (derived; NOTE.md). `gate_cli::an_ollama_prompt_past_its_reload_window_is_never_sent` pinned 3.10's lowering, which this story lifts; it is restated as `an_ollama_prompt_past_4096_is_sent_at_its_loaded_window`.
- `redact` is named only at the sites `xtask/src/deps.rs` lists, so the native adapter's stream error words go through a new `common::stream_error_words` (the list is unchanged).
- `accounts test local-ollama` now says "answered from http://127.0.0.1:11434/api".
- Size: code (`src/`) +1,037 / -145 lines; tests +1,663 / -162 lines (after review round 1).

## Plan Change Log

- 2026-12-04 (coder): owner answers D1-D9 written into the frozen block. D4 supersedes the Never clause "a window above 4,096 that no server reported as loaded" and the matrix's "Not loaded" row for `local-ollama`; the rest of the frozen text stands. Two new questions (Open Questions 1-2) found while reading am-config and 3.10's D16; no src change yet.
- 2026-12-04 (coder): the owner answered both (Q1 (b): a separate `local_windows` map, AD-17 unchanged; Q2 (a): the `local-ollama` load sends `num_ctx`); AD-31 amended on main (#93). D4 and D6 restated; Open Questions removed; status in-progress.

## Review Triage Log

## Design Notes

- D2 enforcement (coder's call, standing rules: field names and test structure): `ChatRequest.context_window: Option<CheckedWindow>`; `am_domain::CheckedWindow` has a private `u32` and one constructor `CheckedWindow::engine_checked(tokens)` plus a `tokens()` getter, no arithmetic. `xtask seam-guard` gains a seam: `engine_checked` may be named only in `crates/am-domain/src/llm.rs` and `crates/am-engine/src/run.rs`, so no shipped adapter can make, raise or lower one; an adapter test shows the body's `num_ctx` equals `tokens()` for every value and is absent for `None`. Other constructor sites write `context_window: None`.
- Output limit: `local-ollama`'s native adapter sends the reply budget as `options.num_predict`, its only key, so `output_limit_policy` (a `models/capabilities.yaml` `output_limit_field`) no longer applies to `local-ollama`; LM Studio and listed Accounts keep it (review round 1, F14).
- Tests on the native path that need thinking, tag leaks or cut replies replay the compatible captures re-written as NDJSON (`am_testkit::ollama_native_from_sse`, derived; `fixtures/http/ollama/NOTE.md`); the three live `chat_native_*` captures pin the format itself.
- D6: `is_widening` is built by 4.17 (not yet); as for `output_limit_field`, the field's doc says "Not privilege-widening (AD-15; for story 4.17's exhaustive match)", with the owner's 2026-12-04 decision.

- Window rule after 4.20 (Q3(a)): Loaded/LoadedOnDemand → reported window, sent as is (so Ollama never reloads to a different size, whatever the `mlx` runner does with `num_ctx`); Provider/Capabilities/Default → capped value, sent. Reply budget halving for capped sources unchanged.
- `think`: not sent; `message.thinking` read when present and the `<think>` splitter still runs on content (captures will show which the runner emits).
- Native request: `{"model","messages","tools","stream":true,"options":{"num_ctx","num_predict"}}`; tool results as `role:"tool"` with `tool_name`; images as `images` base64 (vision models only, as compat). Missing tool-call ids get engine-made ids as compat does.
- Captures (owner, Q5), e.g.: `curl -s 127.0.0.1:11434/api/chat -d '{"model":"qwen3.5:4b","stream":true,"options":{"num_ctx":32768,"num_predict":256},"messages":[{"role":"user","content":"Say OK."}]}'`; a second with a `tools` entry and a prompt that calls it; a third with `num_predict` 8.
- Estimate: code ~600 lines (adapter ~450, local.rs net -40, domain/engine/constructors ~30, app wiring ~40, register); tests ~800 lines plus 3-4 fixtures.

## Verification

**Commands:**
- `cargo nextest run -p am-providers --test ollama_native --test context_window` -- expected: red before src, green after.
- `cargo nextest run -p am-engine --test context_window` and `-p am-app --test run_providers` -- expected: pass.
- `cargo nextest run -p am-e2e --test trust` -- expected: pass.
- `just check` -- expected: pass.

**Manual checks (if no CLI):**
- Owner: `just golden-local` on `qwen3.5:4b`; `ollama ps` CONTEXT unchanged by the run; result recorded here.

## Code Review

### 2026-12-04 (round 1: blind-hunter, edge-case-hunter, verification-gap, intent-alignment; Opus)

**Code review complete.** 0 `decision-needed`, 16 `patch`, 0 `defer`, 15 rejected.

- [x] [Review][Patch] F1 Tool calls without an id get `call_<n>` ids, so each result finds its call and `tool_name` [crates/am-providers/src/ollama_native.rs `on_line`]
- [x] [Review][Patch] F2 A failed `/api/show` on a cold model is named in the warning ("could not be read … local_windows was not used"), apart from "reports no maximum" [crates/am-providers/src/local.rs `unknown_maximum_loaded`]
- [x] [Review][Patch] F3 Native cancel (hanging stream, tool call dropped) and cut-stream tests [crates/am-providers/tests/ollama_native.rs]
- [x] [Review][Patch] F4 Redaction of native error text: an error line echoing a key; the RULE-12 error-body test covers the native adapter [ollama_native.rs, crates/am-e2e/tests/trust/rule_12_redaction.rs]
- [x] [Review][Patch] F5 Impossible load with a `local_windows` value [crates/am-providers/tests/context_window.rs]
- [x] [Review][Patch] F6 Wired over-window run on `local-ollama`: Question, no `/api/chat` request [crates/am-app/tests/run_providers.rs]
- [x] [Review][Patch] F7 Wired cold load where Ollama reports another window than asked: the call sends the reported one [run_providers.rs]
- [x] [Review][Patch] F8 Wired native reply settles the call (13/105) and its ledger entry [run_providers.rs]
- [x] [Review][Patch] F9 Stale doc on `ollama_loaded_window_is_source_one` [context_window.rs]
- [x] [Review][Patch] F10 `WindowSource::Provider` words and docs name both servers' capped window [crates/am-domain/src/local.rs]
- [x] [Review][Patch] F11 Displaced `FakeEgress::requests` doc [crates/am-testkit/src/lib.rs]
- [x] [Review][Patch] F12 `OpenAiCompatProvider::ollama` removed, so nothing can route `local-ollama` back to `/v1` [crates/am-providers/src/openai_compat.rs]
- [x] [Review][Patch] F13 `docs/config-schema.md`: `local_windows` applies only to a load the app makes; 4,096 fallback named
- [x] [Review][Patch] F14 Output-limit policy no longer applies to `local-ollama` (Design Notes)
- [x] [Review][Patch] F15 LM Studio body pinned as a literal [ollama_native.rs `lm_studios_body_is_pinned`]
- [x] [Review][Patch] F16 Derived NDJSON replays recorded in `fixtures/http/ollama/NOTE.md`

Rejected:
- R1/R2 cut stream or non-JSON line accepted as `Other`: low; the engine fails such a turn in words, as for the compatible adapter (now pinned by F3's test).
- R4 non-object stored arguments sent as `{}`: low; arguments come from our own parsed calls.
- R5/R12 no-maximum path ignores the declared window: owner, 2026-12-04: no maximum sends 4,096.
- R6 loaded model with no in-range window worded as not loaded: low; the reason names it.
- R16 16,777,216 written in two crates: low; a cross-crate tie needs new public API.
- R19 a provider could clear its own copy of the window: outside the owner's property (raise, lower, fill); the wired test proves wire `num_ctx` equals the journaled window.
- R26 no-maximum sends what Ollama reports, not a literal 4,096: false; owner Q2 "calls send the window Ollama reports after loading" (it is loaded at 4,096).
- R28 `is_widening` as prose: owner accepted the doc comment (2026-12-04).
- R31 `local_windows` whole numbers only: "a number of tokens".

### 2026-12-04 (round 2, the last: the owner's two changes only; blind-hunter, edge-case-hunter, verification-gap, intent-alignment; Opus)

**Code review complete.** 0 `decision-needed`, 9 `patch`, 0 `defer`, 8 rejected.

- [x] [Review][Patch] `window::checked_request` returns the window's warning (capped window, lowered reply budget); `accounts test` prints it [crates/am-engine/src/window.rs, crates/am-app/src/accounts.rs]
- [x] [Review][Patch] One count rule for a run and a test call (`window::needs`, used by `run.rs`) [crates/am-engine/src/window.rs, run.rs]
- [x] [Review][Patch] A server that answered is no longer worded "not answering" (nor told to start): `local.rs` tells discovery's answered failures apart, and `test_local` matches only the exact not-answering read [crates/am-providers/src/local.rs, crates/am-app/src/accounts.rs]
- [x] [Review][Patch] `no_window_checked` homes narrowed to am-engine's `run.rs`, `review.rs`, `journal.rs` (not the whole crate) [xtask/src/seam_guard.rs]
- [x] [Review][Patch] Seam test: another engine module clearing a window, and `engine_checked` outside its homes, both fail [xtask/tests/seam_guard.rs]
- [x] [Review][Patch] The adapter's refusal names its own Account [crates/am-providers/src/ollama_native.rs]
- [x] [Review][Patch] Direct tests of `checked_request`: read window kept, capped halved with its warning, over the window, refused, not checked [crates/am-engine/tests/context_window.rs]
- [x] [Review][Patch] `accounts test local-ollama` on an unloaded model loads and sends at this Mac's `local_windows` value; the answered-500 case pins its words and hops [crates/am-app/tests/accounts_local.rs]
- [x] [Review][Patch] `agentic validate` refuses `local-lmstudio` at file:line with the LM Studio words and a fix [crates/am-app/tests/user_accounts.rs]; config-schema says a call with no window is refused

Rejected:
- The window field is `pub` and `CheckedWindow` is `Copy`: a provider holds only the request it was handed, and both makers are seam-guarded, so it can only copy its own window (no clear, raise, lower or replace); no compile-fail harness without a new dependency.
- `NO_WINDOW` refusal classed as a stream error in a run: not reachable there (a wired run reads every reserved local link's window; `local-ollama` is never `NotChecked`).
- `accounts test` uses no declared window: it has no project; the comment now says so.
- Accounts-file findings not printed by `accounts test`: `agentic validate` reports them (test above).
- The test call reads the model list twice (discovery, then the window read): correct, cheap, rare.
- `FIXED_WORDS` gains `window` and `studio`: needed so the owner's refusal words are not masked; neither is a key shape.
- No user doc for `accounts test` beyond config-schema: the command's own words say what happened.
- A refusal string match in `test_local`: now an exact prefix built from the same constant.
