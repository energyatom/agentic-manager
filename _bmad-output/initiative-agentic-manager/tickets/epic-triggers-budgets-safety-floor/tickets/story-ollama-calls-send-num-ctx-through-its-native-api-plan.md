---
title: 'Ollama calls send num_ctx through its native API'
type: feature
ticket: '20'
created: '2026-12-04'
status: draft
baseline_revision: '3854dc51f8e1e20424ae0e08532297aa6b5ec49c'
route: full
route_source: auto
risk: medium
review: ''
review_source: ''
lenses_ran: []
review_loop_iteration: 0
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

</frozen-after-approval>

## Open Questions

1. **Order against 3.13 (ticket `after`).** 4.20 lists `after = [2.4, 2.11, 3.13]` and its text takes "the window 3.13's live reload check found Ollama honours", but golden-local cannot pass without 4.20. (a) Sofia REPLAN: drop 3.13 from `after`, take today's live facts as that input, build 4.20 on main first, rebase 3.13 and record golden-local on top (recommended). (b) Merge 3.13 with golden-local recorded as blocked by DR-244, then build 4.20 and have the owner run golden-local here. (c) Fold 4.20 into 3.13 (one story, crosses epics; not recommended).
2. **Crate boundary.** Sending exactly the checked window needs the engine to hand it to the adapter: add `context_window: Option<u32>` to `am_domain::ChatRequest`, set by `am-engine` from `CallWindow.tokens` (about 20 constructor sites get `None`). Epic 4's Notes say this story "touches only am-providers". (a) Add the field (recommended: one source of truth, no race). (b) Adapter re-reads `/api/ps` itself just before the call (am-providers only; a model evicted between check and call is sent a different window).
3. **Reading "a model that is not loaded keeps its own num_ctx" against AD-31's "else 4,096".** (a) Keep 3.10's bare on-demand load (Ollama applies its own `num_ctx`, else its own default: 32,768 on 0.40.19, not 4,096) and send the loaded window read after it; the load-impossible path stays capped at 4,096 and sends that (recommended; golden-local passes cold). (b) Skip the load and send own `num_ctx` else 4,096 (cold `qwen3.5:4b` stays at 4,096, golden-local still fails). AD-31's "Ollama's default of 4,096" is stale for 0.40.19; whether to amend it is the owner's/Sofia's call.
4. **Owner-typed Ollama URL.** A listed Account with provider `ollama` cannot be made by `accounts add` and has no window read (`NotChecked`). (a) 4.20 covers `local-ollama` only; register item for listed `ollama` Accounts (recommended). (b) Include them, extending `LocalWindows` reads to their pinned endpoint (egress scope grows).
5. **Recorded fixtures.** Native `/api/chat` replies must be captured by the owner (a chat call loads the model; the planner made read-only calls only). Recommended: before the red run, the owner runs the three captures in Design Notes and the tester trims them per `fixtures/http/ollama/NOTE.md`.

## Code Map

- `crates/am-providers/src/openai_compat.rs` -- compat adapter; reuse its message mapping, `split_thinking`/`<think>` handling, tool-call assembly, `finish`, raw-stream and output-limit patterns. `OpenAiCompatProvider::ollama` stops being used for runs; keep `lm_studio`/`new` unchanged.
- `crates/am-providers/src/local.rs` -- `context_window` (L503) and `reload_checked` (L621): drop the Ollama lowering in `reload_checked` (Loaded/LoadedOnDemand use the reported window); keep `OLLAMA_SHOW`/`num_ctx_of` for `ollama_maximum`. Add `OLLAMA_CHAT = "/api/chat"`.
- `crates/am-providers/src/common.rs` -- shared renderers and `egress_error`; move any helper both adapters need here.
- `crates/am-providers/src/sse.rs` -- SSE only; the native stream is NDJSON (a line splitter in the new module).
- `crates/am-domain/src/llm.rs` L80 `ChatRequest` -- Q2(a): `context_window: Option<u32>`.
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
- [ ] `docs/deferred-register.md` -- close DR-244 with branch; add Q4 item if chosen.

**Acceptance Criteria:**
- Given `qwen3.5:4b` loaded at 32,768 with no `num_ctx`, when a step's prompt needs 10,000 tokens, then it is sent with `options.num_ctx` 32,768 and the call row records 32,768 (before: overflow Question at 4,096).
- Given the same request on `local-lmstudio`, when it is sent, then its body equals the pre-story compat body byte for byte.
- Given a prompt over the sent window, when the step runs, then it pauses with a Question and no `/api/chat` request exists.
- Given a recorded native reply, when it settles, then the ledger row and step output equal those of the equivalent compat reply.
- Given the owner runs `just golden-local` once after merge, then the result is recorded in the plan.

## Implementation Notes

## Plan Change Log

## Review Triage Log

## Design Notes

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
