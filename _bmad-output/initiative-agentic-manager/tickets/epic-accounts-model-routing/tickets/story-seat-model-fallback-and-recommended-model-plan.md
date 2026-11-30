---
title: 'Seat model, fallback and Recommended model'
type: feature
ticket: 6
created: '2026-11-30'
status: built
baseline_revision: '16dbc74'
after: [4, '1.5', 12, 14]
route: full
route_source: auto
risk: high
review: full
review_source: pinned
context:
  - '{project-root}/AGENTS.md'
  - '{project-root}/docs/owner-standing-rules.md'
  - '{project-root}/docs/deferred-register.md'
  - '{project-root}/docs/spike-report.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/architecture-agentic-manager/architecture-agentic-manager.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-accounts-model-routing/epic-accounts-model-routing.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-accounts-model-routing/tickets/story-lm-studio-and-ollama-appear-on-their-own-plan.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-accounts-model-routing/tickets/story-keyless-accounts-on-this-mac-plan.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/ux-agentic-manager/EXPERIENCE.md'
warnings:
  - 'Security and money story: it wires model providers into `agentic run` (egress, keys, Accounts, the 3.7 ledger). No test or code is written until the owner answers Q1-Q6.'
  - 'Q4 (company default model) and Q5(b) need an AD or ticket change first; Q4(a) needs the architect''s docs-only amendment before the tests.'
  - 'Owner requirements 2026-11-30: close DR-221 (thinking models give a usable answer, reasoning kept apart); the live review runs on qwen3.5:4b on the owner''s Ollama 0.40.19. LM Studio stays fixture-only (DR-216).'
  - 'The ticket says risk medium and hitl false; the owner made this a security stop with a live review, so the plan runs at risk high with owner steps (see Conflicts 2).'
deferred: []
---

<intent-contract>

## Intent

**Story:** 2.6, epic 2 entry `id = 6`, "Seat model, fallback and Recommended model" (`covers = ["R3"]`, `after = [4, "1.5", 12, 14]`, all four built). R3 (arch AD-19, AD-31; D3): resolving a seat returns Account › Model and its fallback from one list grouped by Account with local Accounts first, pre-filled with the company default model, with the role's Recommended model from existing Accounts and worded warnings for missing capabilities that never refuse; an error, timeout or refusal switches the call to the fallback and the switch is audited.

The ticket also carries three owner decisions and one hand-off:
- **DR-086** (owner, 2026-11-22, verbatim: "The blocking database work in the async send path: deferral to 2.6 accepted."): the Key-use check in `NetEgress::send` runs off the async worker and reads an Account's confirmation records by Account id with one indexed query, its answers unchanged.
- **No paid-key run before epic 4 story 18** (owner, 2026-11-22): until 4.18 ships, `agentic run` refuses, in words and before any Keychain read, a step whose Account is a cloud Account (any Account but the reserved local ones and a keyless loopback Account), naming the story that lifts the refusal; local runs are not affected.
- **Epic 3's agent loop calls the wrapper; epic 5 renders the picker from the resolution.**
- **Hand-off to 3.26:** `just smoke-local` relies on this story wiring the resolved Account › Model into the `agentic` binary's run path, so that a step whose seat resolves to a reserved local Account calls it.

**Owner requirements (2026-11-30):**
1. **Close DR-221.** Thinking (reasoning) models must return a usable answer. On the owner's Ollama, `qwen3.5:4b` (capabilities `completion`, `vision`, `thinking`, `tools`) answered `agentic accounts test` with 64 output tokens and an empty reply: its whole budget went on reasoning deltas, which the providers never read (spike finding 8). This plan says how runs and `accounts test` get a usable answer, and how reasoning text is kept apart from the answer (Q3).
2. **The live review uses `qwen3.5:4b`** on the owner's Ollama (0.40.19, running). LM Studio stays fixture-only (DR-216).

**This is a security and money stop.** The story makes `agentic run` (and `agentic gate`'s continuation) send model calls through `am-net`, decides which Accounts a run may call before 4.18, touches the Key-use check that guards every key, adds a user-store migration, and sits next to the 3.7 ledger (the fallback switch and DR-179). The plan is a draft. Nothing is written until the owner answers Q1–Q6 under Design Notes, "Owner questions (security and money)". The approach below is the planner's recommendation, pending those answers.

**Baseline:** main is `f19cbdc` (2.4 squash-merged, #55). It is not fetched in this checkout. `story/2-4` at `b4e9f51` has the identical tree (GitHub's tree sha for `f19cbdc` and `git rev-parse b4e9f51^{tree}` are both `3ad46aa`), so every line number below is on that tree.

**Problem (the code as it stands):**
- **No provider in the binary (DR-107).** `crates/am-app/src/run.rs` L136 `unwired_providers()` refuses every model ("no model provider is wired into `agentic run` yet"); `main.rs` L207-L213 (`run`) and L232-L238 (`gate`) pass it. Tests pass `FakeLlm` through `RunContext.providers`.
- **No resolution, no fallback, no Recommended model.** `plan_of` (run.rs L418-L571) takes `seat.model` as written and refuses a seat with none (L519-L524). `seat.fallback` is parsed (`am-config/src/entities.rs` L181) and never read by any run path. No `FallbackProvider` exists anywhere. Role templates ship ordered model lists (`templates/roles/*/seats/*.md`: `local-lmstudio › gpt-oss-20b`, then `local-ollama › qwen2.5:7b-instruct`), but nothing in the binary can read them.
- **No company default model.** `company.yaml` (Structural Seed: "project_id, company, timezone, currency, week start, teams, org tree, hats, goals, guidance notes") and `am_config::Company` (entities.rs L13-L29) hold none, though the ticket's verify says "a seat with no model gets the company default" (Q4).
- **Reasoning is dropped (DR-221).** `openai_compat.rs` L351-L357 reads only `delta.content` ("`reasoning_content` is never read"); `anthropic.rs` L280 ignores `thinking_delta`. The engine's `failure_of` (am-engine `run.rs` L368-L387) lets an `EndTurn` with empty text and no tool call succeed, so a run on a thinking model can finish "succeeded" with an empty output. `accounts test` sends `max_output_tokens: 64` (accounts.rs L1729) to every Account, local ones included.
- **The Key-use check blocks the worker (DR-086).** `NetEgress::send` (am-net L721-L858) calls the directory synchronously: `check_caller` (L378) and `account_stamp` (L777-L854). `ProjectDirectory` (am-app `egress.rs` L120-L134) runs `key_use::check` for each answer: two readers (`user::reader`, `Standing::read`), two full audit scans (`records` L209 and `listed_after` L231, each through `config_note_args`, am-store `audit.rs` L358, which walks every row via `each_row` L236), and `wait_for_lock` (key_use.rs L201), which `thread::sleep`s up to `LOCK_WAIT` = 10 s. The user store has no index on `audit_log` (`migrations/user/0001_user.sql`).
- **No run pin of the Accounts file (DR-092).** AD-16 and AD-15 *Key use*: "A run pins the user file's hash beside its project snapshot, checks it when it starts and journals each Account's destination". `runs` holds `config_hash` only (migration 0006).
- **Pricing reads `base_url` on any provider (DR-185).** `prices.rs` `on_this_mac` (L49-L61) treats any Account whose `base_url` is loopback as local, whatever its provider, while `accounts::endpoint_of` (accounts.rs L467) refuses a `base_url` on `anthropic` and `openai`. Providers are not built yet, so nothing yet ties a call to the endpoint that was priced. Anthropic's `message_delta` input count overwrites `message_start`'s (anthropic.rs L307-L309).
- **Reserved local stamp says keyed (DR-193).** `ProjectDirectory::account_stamp` answers the reserved Accounts with `keyed: true` (egress.rs L148-L157); `LocalAccountsOnly` takes the port's default, also `keyed: true`.
- **Provider requests carry no seat.** Both adapters send `Caller::Account { seat: None }` (openai_compat.rs L408-L411; anthropic likewise), while AD-12 says each request carries its seat and Account.

**What already holds, and stays:**
- am-net's pinned rules for Accounts, the reserved loopback exception and the app's own ports (AD-12, AD-48), the redirect re-check, and `credential_is_callers` (am-net L603), which refuses any credential on a reserved-Account request before any Keychain read.
- AD-15 *Key use* as story 12, 2.10 and 2.14 built it: every answer for a user Account passes `key_use::check`; its refusals and words are unchanged by this story.
- 2.4's discovery (`am_providers::local`): only on `accounts list` and `test` without `--model` (2.4's owner Q2(a); Q6 here keeps it).
- 3.7's ledger: each call is reserved at its step's price before it is sent and settled from its usage (AD-9). Every Account a run may call in this story is priced 0 (on this Mac).
- Accepted risks DR-187 and DR-217: a process squatting on a stopped local server's port receives the prompts of calls to it ("runs from 2.6" is already in DR-217's words).

## Boundaries & Constraints

**Always:**
- **Warn, never refuse, in resolution.** Resolving a seat never fails: every gap is a worded warning (EXPERIENCE.md's wording where it has a line; Voice and Tone otherwise). Refusals belong to `agentic run` (a run that cannot be built) and to the egress client.
- **No paid key in a run.** Until 4.18, a run calls only a reserved local Account or a keyless loopback Account. Any other Account, a keyed loopback one included, is refused in `plan_of` before any run row, provider, Keychain read or request, naming 4.18 (Q2). The run's egress client holds a `SecretStore` that refuses every read (Q2(a)).
- **One reserved call, one serving model.** A run in this story calls only the seat's own (or the company default) model. The fallback chain enters the engine in 3.8, each attempt its own reservation at the serving model's price (Q1, DR-179).
- **Reasoning never becomes the answer.** Reasoning deltas reach only a separate stream event. They are never the outcome's text or a tool call, and never written to the journal, a prompt part, a step output, a document, an audit entry, a log or a hand-off; the outcome carries only their length (Q3).
- **Everything through am-net.** Providers are the existing adapters over `NetEgress` with `ProjectDirectory`; no new HTTP client; the run's requests carry `Caller::Account { account, seat: Some(seat) }`.
- **Built on what was priced (DR-185).** Each step's provider is built once, at plan time, on the `AccountEndpoint` that `endpoint_of` gave for the bytes the run pinned, and never re-reads `base_url`.
- **Pin and journal (DR-092).** The run pins the user Accounts file's sha256 beside `config_hash`, checks Key use for each keyless Account at start, and journals each Account's destination (provider, scheme, host, port, key state) in the run's creating transaction.
- **Key use off the worker, same answers (DR-086).** Every directory call in `NetEgress::send` runs on tokio's blocking pool; the confirmation records are read by one indexed statement; every story 12, 2.10, 2.13 and 2.14 test passes unchanged.
- **Tests never touch the network or a real model:** FakeEgress replays, FakeLlm, FakeSecretStore, scripted resolver and transport. No test opens a socket to 1234 or 11434.
- **No department vocabulary in `crates/`** (CI denylist). Role templates stay in `templates/roles/`; the binary embeds their bytes (Q-free decision, Design Notes).
- **macOS-only code:** none added (AD-47); the Linux job builds and tests everything here.

**Ask first (owner):** Q1–Q6 below; any AD, ticket or dependency change; anything the build finds that changes what a run sends, what is kept, or what costs money.

**Never:**
- Read a key, or call the Keychain, from `agentic run` or `agentic gate`.
- Switch a call to a fallback inside one reserved call (Q1(a)).
- Switch on `Unsupported` (a file part the model cannot read), on a cancel, or on a reply cut at `max_tokens`.
- Send a new request field to any local server (Q3(a)), or probe any address but the two reserved ones.
- Write reasoning text anywhere.
- Add a dependency (none is needed: `tokio::task::spawn_blocking` and `include_str!` are already available).
- Edit the PRD, the architecture, the UX spines, the ticket or another story's plan.

## I/O & Edge-Case Matrix

- **Fixtures** (Q-independent names; the Ollama ones from the owner's step-A capture, trimmed):
  - `ollama/chat_thinking.sse`: `qwen3.5:4b`, thinking on, `max_tokens` 2048: reasoning deltas, then the answer, `finish_reason: stop`, usage.
  - `ollama/chat_thinking_cut.sse`: the same prompt at `max_tokens` 64: reasoning deltas only, `finish_reason: length`, usage 64 out (what 2.4's review saw).
  - `ollama/chat_thinking_tool.sse`: thinking, then one tool call (the run loop's tool turn).
  - `anthropic/thinking_text.sse`: **derived** (no live cloud capture): `c1_count_stream.sse` with a `thinking` block (`thinking_delta`s and a `signature_delta`) before the text block, and a `message_delta` whose `input_tokens` is smaller than `message_start`'s.
  - `openai_compat/reasoning.sse` (2.3, kept) and a **derived** `openai_compat/reasoning_canary.sse` whose reasoning holds the canary `REASONING-CANARY-7f3a`.
  - `fixtures/projects/thinking-local/` (new): seat `alpha` (Writer) on `local-ollama › qwen3.5:4b`, fallbacks `local-lmstudio › gpt-oss-20b` and `anthropic › claude-haiku-5-5`; seat `beta` on `anthropic › claude-haiku-5-5`; seat `gamma` with no `model:`; `company.yaml` with `default_model: local-ollama › qwen3.5:4b` (only under Q4(a)); workflows `hello` (one step on `alpha`), `cut` (the same with `max_tokens: 64`), `cloud` (one step on `beta`), `nomodel` (one step on `gamma`).
  - `fixtures/accounts/keyless.yaml` (2.10's, if present; else new): one keyless `openai-compatible` Account at `http://127.0.0.1:8080/v1`; a keyed loopback one; a keyed `https` one.
- **"Recording store"** is a `SecretStore` that records every call. **"No run row"** means `runs` and `ledger` are unchanged.
- **"Nowhere at rest"** means a byte scan of the runtime folder (store, WAL, logs), the user store and the CLI's stdout finds no match.

| # | Scenario | Input / State | Expected Output / Behavior | Error Handling |
|---|----------|--------------|---------------------------|----------------|
| **Resolution** | | | | |
| 1 | Company A sample (ticket verify) | The sample snapshot; `fixtures/accounts/sample.yaml`; discovery facts from 2.4's fixtures (LM Studio `models_loaded`, Ollama `tags` + `ps_loaded`) | Each of the nine AI seats resolves to its Account › Model (`LM Studio › gpt-oss-20b` etc.), its ordered fallback, `Recommended for <role>: …` and its warnings, e.g. "LM Studio does not list gpt-oss-20b. Load it in LM Studio, or choose another model for D1-E1." Never an error. The Owner (Human seat) resolves to no model, no warning. | Never refuses |
| 2 | Seat with no model, company default set (ticket verify; Q4(a)) | `gamma` with no `model:`; `default_model: local-ollama › qwen3.5:4b` | Model = the default, source "company default"; note "Gamma has no model of its own, so it uses the company default model, Ollama › qwen3.5:4b." | — |
| 3 | Seat with no model, no default | No `default_model` | No model; warning "Gamma has no model and the company has no default model; choose one for it." | Never refuses (a run on it is refused, row 30) |
| 4 | Account not on this Mac | A seat's fallback names `openai`; the user file lacks it | Warning "D1-E3's fallback names the Account openai, which is not on this Mac. Add that Account on this Mac: `agentic accounts add openai`." (AD-17's validate words) | Never refuses |
| 5 | Recommended model | Role Researcher; preferences `local-lmstudio › gpt-oss-20b`, `local-ollama › qwen2.5:7b-instruct` | With facts: the first preference whose server lists the model; with none listed, the first whose Account exists, marked "not on this Mac yet". Without facts: the first whose Account exists. A role with no template (a custom `role:`): none, no warning. | — |
| 6 | Tools warning (EXPERIENCE Voice and Tone) | A seat with tool grants (Web search, Browse & read pages) on a model whose facts say no tools (Ollama `capabilities` without `tools`; LM Studio `trained_for_tool_use: false`; or `models/capabilities.yaml` `tools: false`) | "May struggle with tool calls — D1-E2 uses Web search and Browse & read pages." The row stays selectable. Unknown (no fact): no warning (2.7 adds the shipped file). | Never refuses |
| 7 | Thinking model note | Facts say the model thinks (Ollama `thinking`; LM Studio `capabilities.reasoning`) | Note "qwen3.5:4b thinks before it answers; its thinking is kept apart from the answer and counts toward each step's output limit (max_tokens)." | — |
| 8 | Local server stopped (EXPERIENCE *Local model offline*, price omitted) | Facts: LM Studio unhealthy | "LM Studio is not running. D1-E2 will use its fallback, Ollama › qwen2.5:7b-instruct." With no fallback: "LM Studio is not running. Start it, or choose another model for D1-E2." | — |
| 9 | One grouped list, local first (ticket) | Rows 1's inputs plus a keyless Account and `models/prices.yaml` | Groups: `local-lmstudio`, `local-ollama`, then this Mac's Accounts by id. Each lists its models (discovery for the reserved two; the models seats and the default name, and the price file's models of its provider, for the others), each with known chips (tools, context, cost) and "Free (local)" or its price, and `Recommended for <role>` marks. | — |
| **The fallback wrapper (built and tested here; wired into runs by 3.8, Q1)** | | | | |
| 10 | Error switches (ticket verify) | Links: FakeLlm `fail(Http 500)`, then FakeLlm `text("ok")` | The second link is called with the same request, its `model` set to the fallback's; the outcome is the second's; one audit event `model.fallback_used` (actor `System(engine)`, target the seat, args `from_account`, `from_model`, `to_account`, `to_model`, `reason: error`, `words`: redacted, one line, ≤300 chars). | — |
| 11 | Timeout switches | Link 1 `hang()`; wrapper per-call limit 50 ms | Link 1's future is dropped (its body aborts); link 2 answers; `reason: timeout`. Without a limit set, a network idle timeout arrives as an error (row 10). | — |
| 12 | Refusal switches | Link 1 ends with `StopReason::Refusal` (Anthropic `refusal`, compatible `content_filter`) | Switch, `reason: refusal`. | — |
| 13 | Every link fails | Three failing links | The last error is returned; two audit events (one per switch), none for the last failure. | Last error |
| 14 | Never on `Unsupported` | Link 1 returns `Unsupported` (a PDF to a text model) | Returned as is; link 2 never called; no audit; no byte sent to either. | Worded refusal |
| 15 | Never on cancel or cut | Link 1 `Cancelled`; link 1 `MaxTokens` | Returned as is; no switch, no audit. | — |
| 16 | The audit entry holds no content | Link 1's error body holds a registered canary key and a prompt fragment | Entry has `[redacted]`, no prompt, reply or reasoning text. In am-app, the project sink writes it to the audit log (`agentic audit` shows it); the sink refuses any other action. | — |
| **`agentic run` providers** | | | | |
| 17 | Reserved local Account (3.26's hand-off) | `hello` on `alpha` (`local-ollama › qwen3.5:4b`); FakeEgress replays `ollama/chat_thinking.sse` | The binary's own factory (over a FakeEgress maker) builds `OpenAiCompatProvider::ollama` at plan time; one `POST http://127.0.0.1:11434/v1/chat/completions` carrying `Caller::Account { local-ollama, seat: alpha }`; run `succeeded`; step output = the answer only; ledger settles 0 with the reported tokens; recording store sees no call. | — |
| 18 | Keyless loopback Account | `alpha` on the keyless Account at `127.0.0.1:8080` | Key use checked at plan time; the run row pins the Accounts file's sha256 and journals `openai-compatible http 127.0.0.1 8080 key none`; the request carries no credential; recording store sees no call. | — |
| 19 | Cloud Account refused (ticket; Q2) | `cloud` on `beta` (`anthropic`), and variants on `openai`, an `https` compatible Account, a keyed loopback Account | "step `only` runs on the cloud Account `anthropic` (model claude-haiku-5-5): `agentic run` does not call cloud Accounts until epic 4 story 18 ("Outside edits and startup that widen wait for the two-step confirmation") ships, so no key was read and nothing was sent. Choose a local model for the seat (local-lmstudio, local-ollama or a keyless Account on this Mac) to run it now. No run was started." Exit 1; no run row; zero requests; recording store sees no call. | Refused in words |
| 20 | Cloud Account not on this Mac | `beta` on `anthropic`, which the user file lacks | 3.7's words ("not one of this Mac's Accounts … add the Account …"), before any Keychain read. | Refused |
| 21 | Keyless Account unconfirmed or moved outside the app | User file edited by hand | Key use's words (e.g. "not confirmed on this Mac …; confirm it with `agentic accounts change <id>`"); no run row. | Refused |
| 22 | Account moved between plan and call (DR-185) | After the plan, `accounts change` moves the keyless Account to port 8081 (confirmed) | The call goes to the plan-time URL (8080); egress refuses it (the confirmed endpoint is 8081) and audits the block naming the seat; the step fails in words; zero hops to either port. | Step fails |
| 23 | Locality by endpoint (DR-185) | An `anthropic` Account with `base_url: http://127.0.0.1:9000` (hand-written) | Not priced local: `endpoint_of`'s refusal words, before any row (today it is priced 0). | Refused |
| 24 | Fallbacks not used by runs yet (Q1(a)) | `alpha`'s fallbacks include `anthropic` | The run calls only `alpha`'s model; a note "Alpha's fallbacks (LM Studio › gpt-oss-20b, Anthropic › claude-haiku-5-5) are not used by `agentic run` until epic 3 story 8"; zero requests to any fallback. | — |
| 25 | Local server stopped | Connection refused on 11434 | The step fails in 2.10's words: "the local model server of the Account 'local-ollama' at 127.0.0.1:11434 is not answering …"; no switch. | Step fails |
| 26 | Company default used by a run (Q4(a)) | `nomodel` on `gamma` | Runs on the default; the note of row 2 is printed. | — |
| 27 | Seat with no model, no default | `nomodel`, no `default_model` | Today's refusal, unchanged. | Refused |
| 28 | Gate continuation | A run waits at a gate; the owner approves | `agentic gate`'s continuation uses the same factory; a destination that differs from the run's journaled one refuses before any request ("the Account … moved since the run started; nothing was sent"). | Refused |
| 29 | Seat on blocked calls | Row 22's block | The `egress.blocked` audit entry names `seat: alpha` and `account`. | — |
| **Thinking models (DR-221, Q3)** | | | | |
| 30 | Answer after thinking, in a run | Row 17 | Step output = "one\ntwo\nthree" (the capture's answer); `ChatOutcome.reasoning_chars` > 0; the reasoning text is nowhere at rest (row 33). | — |
| 31 | Cut off while thinking | `cut` (`max_tokens: 64`); `ollama/chat_thinking_cut.sse` | Step `failed`: "the reply was cut off at the step's output limit of 64 tokens (max_tokens) while the model was still thinking; nothing of its answer arrived. Raise `max_tokens` on this step, or choose a model that does not think first." Never an empty success. | Step fails |
| 32 | Empty answer | `EndTurn`, empty text, no tool call; with and without reasoning | Fails: "the model thought (N characters) and gave no answer" / "the model ended its turn with no answer". | Step fails |
| 33 | Reasoning kept apart at rest | Run on `reasoning_canary.sse` | The canary is in no prompt part, step output, document, audit entry, log, ledger row or stdout; the step output holds the answer. | — |
| 34 | Thinking and a tool call | `ollama/chat_thinking_tool.sse` | The tool call is assembled as before; reasoning reaches neither its arguments nor the text. | — |
| 35 | `accounts test` on a local thinking model | `test local-ollama --model qwen3.5:4b`; replay `chat_thinking.sse` | Request `max_tokens` 2048 (a local Account: free); stdout streams only the answer; then "agentic: the model thought first (N characters), kept apart from its reply and not shown; add `--show-thinking` to see it"; the usual "answered from … no credential was sent" line; exit 0. | — |
| 36 | `--show-thinking` | Same, with the flag | stdout unchanged (answer only); stderr holds "thinking (kept apart, not part of the reply):" then the reasoning, each hidden character as `\u{XXXX}`. | — |
| 37 | `accounts test` cut while thinking | Replay `chat_thinking_cut.sse` | "the model `qwen3.5:4b` used its whole output limit of 2048 tokens thinking, so no answer arrived …" (with the limit the request carried); exit 1; nothing else printed as a reply. | Refused in words |
| 38 | Cloud test keeps 64 | `test anthropic`; `anthropic/thinking_text.sse` | Request `max_tokens` 64; the thinking block is read apart (row 35's note); the reply is the text block only. | — |
| 39 | Keyless loopback test gets 2048 | `test` of the keyless Account | Request `max_tokens` 2048. | — |
| **Anthropic usage (DR-185)** | | | | |
| 40 | Larger input count kept | `anthropic/thinking_text.sse` (`message_start` 120, `message_delta` 90) | Usage input 120. | — |
| **Key use off the worker (DR-086, ticket verify, written first)** | | | | |
| 41 | Does not block the runtime | Current-thread runtime; a test holds `user.lock`; the user file's hash ≠ its latest History (a write in flight); `NetEgress::send` for a keyless Account; a ticker task on the same runtime | The ticker keeps advancing (≥ 10 ticks of 10 ms while `send` waits); when the lock is released after 300 ms, `send` re-checks and answers exactly as today. | — |
| 42 | Through an index | A v3 user store with 500 audit rows | `EXPLAIN QUERY PLAN` of the confirmation-record statement names `audit_log_by_target_action` and has no `SCAN audit_log` line. | — |
| 43 | Same answers | Story 12, 2.10, 2.13, 2.14 key-use tests; a differential test (old scan vs new statement) over a generated log: a note with no head, a note after a row with another `at`, a `config.recorded` head with a kind it does not carry, an `account_listed` after a confirmation, records of another id | Identical results; every existing test green unchanged. | — |
| 44 | A v2 store | A user store at version 2 (no index), opened only by readers | Answers through story 12's scan; no reader migrates. | — |
| 45 | The migration (Q5(a)) | The next `accounts add|change|remove|migrate` on a v2 store | v2 → v3 under `user.lock`, with AD-7's pre-migration backup in `<app data dir>/backups/pre-migration/` and a `store.migrated` audit entry. | Migration error names the backup |
| **DR-193** | | | | |
| 46 | Reserved stamp is truthful | `account_stamp("local-ollama")` from both directories | `keyed: false`. A request for a reserved Account that carries a credential reference is still refused first by `credential_is_callers` (words unchanged), before any Keychain read. | Refused |
| **The binary's own factory (supersedes "no model provider is wired")** | | | | |
| 47 | In process, the binary's factory | `run_cli`: the production factory over a FakeEgress maker on `one-step` (`local-lmstudio`) | One request to `127.0.0.1:1234` through the fake; no Keychain call. A cloud-Account fixture: row 19's words. | — |
| 48 | On a real terminal (gate_tty, macOS) | `hand-offs` copy whose gate step's continuation seat is moved to `anthropic` | Approve is refused before anything is written (row 19's words, not "no model provider is wired"); the item stays open; no socket opened. | Refused |

</intent-contract>

## Code Map

Line numbers are on `b4e9f51` (tree of `f19cbdc`).

- **`crates/am-domain`:**
  - `src/llm.rs`:
    - `StreamEvent::ReasoningDelta(String)` (new variant; L131-L137).
    - `ChatOutcome.reasoning_chars: u64` (L156-L164): the only trace of reasoning that leaves an adapter.
    - `StopReason::Refusal` (L147-L154).
  - `src/routing.rs` (new, pure, no IO): `ModelChoice { account, model }`; `Source { Seat, CompanyDefault }`; facts in (`AccountFact`, the reserved Accounts' `LocalHealth`, per-model `ModelFact { tools, thinks, context }`, role preferences, company default, prices); `resolve_seat(..) -> SeatRoute { model, fallback, recommended, warnings, notes }`; `model_list(..) -> Vec<AccountGroup>`; every warning's words. am-server (epic 5) and am-engine (3.8, 3.10) can read it without am-config (AD-4).
  - `src/local.rs` (L25-L38): `LocalModel` gains `tools: Option<bool>`, `thinks: Option<bool>`, `vision: Option<bool>`.
  - `src/lib.rs`: `pub mod routing;`.
- **`crates/am-providers`:**
  - `src/openai_compat.rs`: `on_data` (L302-L376) sends `delta.reasoning_content` and `delta.reasoning` strings as `ReasoningDelta` and counts them; `finish_reason: content_filter` → `Refusal`; `with_seat(seat)` puts the seat on `Caller::Account`; module doc (L5-L8) restated.
  - `src/anthropic.rs`: `thinking_delta` → `ReasoningDelta` (L267-L283); `redacted_thinking` and `signature_delta` ignored; `stop_reason: refusal` → `Refusal` (L316-L323); `message_delta`'s input count kept only when larger (L307-L309, DR-185); `with_seat`.
  - `src/local.rs`: Ollama `capabilities` (`tools`, `thinking`, `vision`) and LM Studio `capabilities` (`trained_for_tool_use`, `reasoning`, `vision`) into the new `LocalModel` fields (beside `ollama_kind`, L341).
  - `src/fallback.rs` (new): `FallbackProvider` over `Vec<FallbackLink { account, model, provider }>`, an `Arc<dyn AuditSink>`, the actor and the seat; `with_per_call_limit(Duration)`; the switch rules (Q1).
  - `src/lib.rs`: `pub mod fallback;`.
- **`crates/am-net/src/lib.rs`:** `checked_addr` (L691) and every `account_stamp` call in `send` (L777-L854) run through `tokio::task::spawn_blocking` on a clone of the `Arc<dyn EgressDirectory>` (L232); the port is unchanged.
- **`crates/am-store`:**
  - `migrations/user/0003_audit_indexes.sql` (new, Q5(a)): `CREATE INDEX audit_log_by_target_action ON audit_log (target, action, seq)` and `CREATE INDEX audit_log_by_action ON audit_log (action, seq)`.
  - `src/audit.rs`: `config_note_args` (L358) keeps its contract; on a v3 store it is one statement over the index, its head check by primary key and `audit_log_by_action`; on a v2 store it keeps today's scan. A `#[doc(hidden)]` test hook returns the statement for `EXPLAIN QUERY PLAN`.
  - `migrations/0014_run_accounts.sql` (new, DR-092): `runs.accounts_sha256 TEXT`; `run_accounts (run_id, account_id, provider, scheme, host, port, key_state, PRIMARY KEY (run_id, account_id))` with no-update and no-delete triggers.
  - `src/lib.rs`: `WriteCommand::CreateRun` (L276-L282) gains `accounts_sha256: Option<String>` and `destinations: Vec<RunDestination>`, written in the same transaction and named in `run.created`'s audit args; a reader `run_destinations(run_id)`.
- **`crates/am-engine/src/run.rs`:**
  - `RunPlan` (L261-L277) gains `accounts_sha256` and `destinations`, passed to `CreateRun`.
  - `failure_of` (L368-L387): the empty-answer, cut-while-thinking and refusal words (rows 31, 32, 12's `Refusal`).
  - `call_within` (L1781-L1812): the synthetic cancelled outcome gets `reasoning_chars: 0`.
- **`crates/am-config`:**
  - (Q4(a) only) `company.yaml` `default_model: {account, model}`: `Company.default_model: Option<ModelRef>` (entities.rs L13-L29), parsed and validated in `kinds.rs` (an id not on this Mac warns, as a seat's does), written in canonical key order.
  - `src/role_templates.rs` (new): the eight role seat files embedded with `include_str!` from `templates/roles/*/seats/*.md`, parsed by the existing seat loader, giving `role → [ModelRef]` (template `model` then `fallback`, in order).
- **`crates/am-app`:**
  - `src/routing.rs` (new): builds `am_domain::routing` facts from the snapshot, this Mac's `LoadedAccounts`, optional discovery results, `models/capabilities.yaml` and `role_templates`; `resolve(..) -> Vec<SeatRoute>`.
  - `src/run.rs`:
    - `Providers` becomes a factory the run builds after the project opens (it needs the project's writer for the audit sink): `RunContext.providers: ProvidersFactory` where `ProvidersFactory = Arc<dyn Fn(&RunWiring) -> Providers>`; `RunWiring` holds the project root, places and the store writer; `Providers` maps `(seat, ModelRef, &PlannedAccount)` to a provider or words.
    - `wired_providers(egress_maker)` (replaces `unwired_providers`): reserved → `OpenAiCompatProvider::lm_studio|ollama(egress).with_seat(seat)`; keyless loopback → `OpenAiCompatProvider::new(egress, id, endpoint.call_base()).with_seat(seat)` on the plan-time endpoint; anything else → row 19's words. Its `NetEgress` takes `ProjectDirectory`, the `NoKeyInRuns` store (Q2(a)) and `StoreAuditSink`.
    - `plan_of` (L418-L571): resolves each step's seat (company default, Q4); refuses cloud Accounts first (Q2); reads the Accounts file once, hashes it, and builds each provider on the endpoint it priced (DR-185); checks Key use for each keyless Account against that hash (DR-092); collects destinations; prints each seat's notes.
  - `src/prices.rs`: `on_this_mac` (L49-L61) decides by `accounts::endpoint_of(provider, base_url).loopback` (DR-185); refusal words for a bad endpoint.
  - `src/gate.rs`: the continuation builds the same factory and compares destinations with the run's journaled ones (row 28).
  - `src/egress.rs`: `account_stamp` answers reserved Accounts `keyed: false` (L148-L157); `LocalAccountsOnly` overrides `account_stamp` the same way (DR-193); `FallbackAuditSink` (writes `model.fallback_used` only).
  - `src/key_use.rs`: `records` and `listed_after` (L209, L231) become one indexed read on one reader; `Standing` reuses that reader (two readers → one).
  - `src/accounts.rs`: `test_call` (L1716-L1758) takes the limit (2048 on a reserved or keyless loopback Account, 64 otherwise), shows `ReasoningDelta`s only with `--show-thinking` (stderr, escaped), prints the thought-first note and the cut-while-thinking refusal; `parse` (L189) and `USAGE` (L136) gain `--show-thinking`.
  - `src/main.rs`: `run` (L197-L215) and `gate` (L222-L240) pass `wired_providers` over a `NetEgress` maker.
- **Fixtures:** `fixtures/http/ollama/chat_thinking*.sse` (+ `NOTE.md` lines), `fixtures/http/anthropic/thinking_text.sse` (derived), `fixtures/http/openai_compat/reasoning_canary.sse` (derived), `fixtures/projects/thinking-local/`.
- **Tests:** see the Tests-first list.

## Tasks & Acceptance

**Execution:**
- [ ] **Before the build:**
  - the owner answers Q1–Q6, recorded verbatim under Design Notes;
  - under Q4(a), the architect's docs-only amendment merged first (Structural Seed `company.yaml` line, AD-17 *References*, AD-15 widening list), and Sofia's note on 4.17 (classify `default_model`); under Q4(b) or Q5(b), Sofia's restatement of the verify;
  - the baseline refreshed to main if it moved past `f19cbdc`;
  - the owner's step-A capture in hand ("What the owner must do", A).
- [ ] **Tests first (no `src/` change):** the trimmed and derived fixtures, the fixture project, every test in the Tests-first list, the new `[[test]]` targets, and the superseded assertions. Log the red run (command and each test's failure) here before any `src/` change.
- [ ] **am-domain:** `ReasoningDelta`, `reasoning_chars`, `Refusal`; `routing.rs`; `LocalModel` facts.
- [ ] **am-providers:** reasoning and refusal in both adapters; Anthropic input count; discovery facts; `fallback.rs`; `with_seat`.
- [ ] **am-net:** directory calls on the blocking pool.
- [ ] **am-store:** user migration 0003 and the indexed read; project migration 0014, `CreateRun`'s pin and destinations, the reader.
- [ ] **am-engine:** pin pass-through; failure words.
- [ ] **am-config:** `role_templates`; `default_model` (Q4(a)).
- [ ] **am-app:** `routing.rs`; `wired_providers`, `NoKeyInRuns`, `plan_of`, `prices.rs`, `gate.rs`, `main.rs`; `egress.rs` (DR-193, `FallbackAuditSink`); `key_use.rs`; `accounts test`.
- [ ] **Register:** close DR-086, DR-092, DR-107, DR-185, DR-193, DR-221 with the commit; move DR-205 to 4.18; add this plan's new rows (Design Notes, Deferred).
- [ ] **Verify:** "Verification" below; then the owner's review (C).

**Acceptance Criteria:**
- Given each Company A sample seat, when it is resolved, then it returns Account › Model, its fallback, the Recommended model and any warning in EXPERIENCE.md's wording, never a refusal (rows 1–9).
- Given a seat with no model, when it is resolved, then it gets the company default (row 2; Q4).
- Given a FakeLlm error on the first link, when the wrapper streams, then it calls the fallback and the switch is in the audit log (rows 10, 16).
- Given the user store's lock held, when `NetEgress::send` runs the Key-use check, then another task on the same runtime keeps progressing, the confirmation records are read through the index, and the answers match story 12's tests (rows 41–44).
- Given a step on a cloud Account, when `agentic run` plans it, then it is refused in words naming epic 4 story 18 before any Keychain read (row 19).
- Given a step on a reserved local Account, when `agentic run` runs it, then the binary's factory calls that Account through am-net (row 17; 3.26's hand-off).
- Given a thinking model, when `accounts test` or a run calls it, then the answer is usable and the reasoning is kept apart (rows 30–39; DR-221).

## Plan Change Log

- 2026-11-30, planner: draft for the owner's security and money stop. No tests or code until Q1–Q6 are answered.
  - Read from `story/2-4` (`b4e9f51`), whose tree equals `f19cbdc`'s (`3ad46aa`), because `f19cbdc` is not fetched in this checkout.
  - Risk `high` and owner steps, as the owner asked on 2026-11-30, though the ticket says `medium` and `hitl = false` (Conflicts 2). The ticket is not edited.
- 2026-11-30, owner: approved with the recommended answers, plus: thinking tokens are output for cost; Q2's words name 4.18; Q4's AD goes in first, with 4.17 widening; Q5's backup test and register row; 2.6 builds before 2.11.

## Design Notes

### Owner answers (2026-11-30)

**Owner, verbatim:** "Approve the 2.6 plan with the recommended answers, plus: thinking tokens count as output for cost. Q2: the refusal names 4.18 clearly. Q4: Winston's AD change goes in first, and changing default_model to another Account is widening in 4.17. Q5: a test proves the backup opens with every Account; the register records the one-way point. Build 2.6 before 2.11; Sofia adjusts 2.11's ticket. Run the three Ollama captures yourself and show me the files. Build on Opus. Short reports only."

**How the plan takes it:**
- **Q1–Q6:** the recommended answers.
- **Thinking tokens:** they count as output tokens for cost. A test pins that a thinking model's usage, reasoning included, settles as output in 3.7's ledger.
- **Q2:** the refusal names "epic 4 story 18" (4.18) clearly. A test pins the words.
- **Q4:**
  - Winston's AD change (`default_model` in `company.yaml`) merges in a docs-only PR before this story's tests.
  - The same replan adds to 4.17: changing `default_model` to another Account is widening.
- **Q5:**
  - A test proves the user-store backup taken before the v2→v3 migration opens with every Account.
  - A register row records the one-way point: after the migration, older builds refuse this Mac's keyed calls.
- **Order:** 2.6 builds before 2.11. Sofia adjusts 2.11's ticket in the same replan.
- **Captures (step A):** run by the manager in the owner's Terminal, at the owner's request. The files are shown to the owner.
- **Model:** Opus.

### Owner questions (security and money)

Each question gives the options, the planner's pick and why. **Owner decision** marks anything that changes an AD, a ticket or a dependency. The planner decided none of these.

**Q1. The fallback switch and runs (money: AD-9, AD-19, DR-179).**
- (a) **Build the wrapper here; runs call only the seat's own model until 3.8.**
  - `am_providers::fallback::FallbackProvider` with the switch rules below and its audit entry, tested on FakeLlm (rows 10–16). am-app's `FallbackAuditSink` writes the entry to the project's audit log; a test drives it on a real project store.
  - `agentic run` calls only the seat's model (or the company default) and says, in one note per seat, that its fallbacks are not used by runs until epic 3 story 8 (row 24).
  - 3.8 ("Retries, rate limits and the fallback chain", already `after` 2.6) wires the chain into the engine, each attempt its own reservation at the serving model's price (DR-179) with the run-log line.
- (b) Wire it into `agentic run` now, inside one reserved call, limited to links priced 0 (reserved local and keyless loopback Accounts); cloud links skipped with a note.
- (c) Wire every link now. Not allowed: a cloud fallback would send a paid call before 4.18.
- **Pick: (a).**
  - One reserved call stays served by the model it was reserved for, which is what the ledger records (AD-9). Under (b), the `model_calls` row cannot say which model served, the failed link's partial usage is lost, and the wrapper's time limit would race the step's wall-clock deadline, which 3.8 owns.
  - 3.26's smoke test needs only the seat's model.
  - In this story nothing a run can call costs money, so (a) loses nothing paid and keeps DR-179 with 3.8.
- **The switch rules (part of this question):**
  - Switch on a provider error (network refused or failed, an HTTP error, a stream error event), on the wrapper's own per-call time limit when one is set, and on a model refusal (`StopReason::Refusal`, new: Anthropic `refusal`, compatible `content_filter`).
  - Never on `Unsupported`: a file part the model cannot read. No byte was sent, and a switch would send the file to a model the owner did not pick for that file (AD-30, AD-31).
  - Never on a cancel (the owner's stop or the step's deadline), and never on a reply cut at `max_tokens`.
  - Each switch writes one entry, `model.fallback_used`: actor `System(engine)`, target the seat, args `from_account`, `from_model`, `to_account`, `to_model`, `reason` (`error`, `timeout` or `refusal`) and `words` (the error's words, redacted, one line, at most 300 characters). Never the prompt, the reply or the reasoning (AD-25).

**Q2. The refusal of cloud Accounts in runs until 4.18 (security, money; ticket).**
- (a) **In `plan_of`, first, plus a run that cannot read a key.**
  - Before any run row, provider, Keychain read or request, a step whose resolved model is on any Account but a reserved local one or a keyless loopback one (`openai-compatible` at `http://127.0.0.1:<port>`, confirmed `key: none`) is refused in row 19's words, naming 4.18. A keyed loopback Account counts as cloud, as the ticket says ("any Account but the reserved local ones and a keyless loopback Account").
  - The run's `NetEgress` gets `NoKeyInRuns`, a `SecretStore` whose every call refuses ("a run reads no key before epic 4 story 18"), so no later bug in a run path can reach the Keychain.
  - `agentic gate`'s continuation is built the same way.
- (b) (a) without `NoKeyInRuns`: the real Keychain store is passed and never asked.
- (c) Refuse at call time, in the egress client: a run row and a reservation would exist before the refusal.
- **Pick: (a).** The ticket asks for "before any Keychain read"; (a) proves it twice (a refusal before anything, and a store that cannot answer), which a recording-store test checks (row 19). 4.18 replaces `NoKeyInRuns` with the Keychain when it lifts the refusal.

**Q3. Thinking models (DR-221): what is sent, and what is kept.**
- (a) **Read it, keep it apart, send nothing new.**
  - Reasoning deltas (`delta.reasoning_content`, `delta.reasoning`, Anthropic `thinking_delta`) go to their own stream event, `ReasoningDelta`. They are never the answer, a tool call, the journal, a log, an audit entry, a later prompt or a hand-off. The outcome carries only their length.
  - `accounts test` on a reserved local or keyless loopback Account (on this Mac, free) allows 2,048 output tokens instead of 64, so a thinking model finishes thinking and answers. Cloud tests keep 64 (paid; 2.11 owns OpenAI's field).
  - `test` prints "the model thought first (N characters), kept apart from its reply and not shown", and with `--show-thinking` prints the thinking on stderr under its own label, escaped.
  - Runs keep the model's own default (thinking on) and fail the step in words when no answer arrives (cut off while thinking, or an empty answer), never an empty success (rows 31, 32).
- (b) (a), and also ask the server to switch thinking off where it documents a switch: Ollama's `reasoning_effort: "none"` on `/v1/chat/completions` (to be confirmed by one more step-A capture), in `test` only, or in runs too. LM Studio gets none: its switch is unverified (DR-216).
- (c) A seat setting `thinking: on|off`. **Owner decision:** a new config field, so the Structural Seed, AD-15's classifier (4.17) and the ticket change first.
- (d) (a), and keep the reasoning text in the journal beside its call (a store migration, marked with the step's taint), for a run drill-down later.
- **Pick: (a).**
  - It works on both servers whatever their switches, and sends no new field to any server: no request shape that is unverified on the owner's Ollama, or untested on LM Studio.
  - It is the behaviour runs will use, so `test` checks what runs do.
  - It costs nothing (local), and it keeps no new data. Nothing a tainted step thinks is written anywhere, so nothing can launder (AD-10).
  - `--show-thinking` gives the owner the check that the reasoning is kept apart.
  - (b) is a small follow-up if the owner wants faster answers. (d) belongs with the drill-down's story.

**Q4. The company default model (owner decision: AD change; ticket verify).**
- **Finding:** no config field holds it. `company.yaml` (Structural Seed) and `am_config::Company` have none, yet the verify says "a seat with no model gets the company default", and EXPERIENCE.md and the PRD (FR-8, D3) say it pre-fills new seats.
- (a) **Add `default_model: {account, model}` to `company.yaml`.**
  - The architect first amends the Structural Seed's `company.yaml` line, AD-17 *References* (one more line that names an Account) and AD-15's widening list (naming an Account through the default is the same project-level widening as a seat's `model`; moving it from a local to a cloud Account while a seat that uses it links folders is the folder widening). Sofia adds the field to 4.17's classification.
  - A seat with no `model:` resolves to it and runs on it (Q2 still applies). `agentic validate` warns when it names an Account not on this Mac. No template sets it; the wizard (epic 5) will.
- (b) No field in this story: the resolver takes the default as an input, and tests meet the verify there; the binary has none, so a seat with no model stays refused by `agentic run`; epic 5 adds the field with the AD changes. Sofia restates the verify ("in the resolver").
- (c) A per-Mac default beside the Accounts file. It is not a company setting, and contradicts the PRD.
- **Pick: (a).** It makes the verify true in the binary at about 170 lines. Until 4.17, a hand edit of it is unchecked, as for every other widening field (the interim risk the owner accepted for those), and Q2 keeps cloud Accounts out of runs until 4.18 either way.

**Q5. The user store's index (irreversible; DR-086, ticket verify).**
- (a) **A forward-only user-store migration (v2 → v3) adds two indexes.**
  - `audit_log (target, action, seq)` and `audit_log (action, seq)`. The confirmation read becomes one indexed statement.
  - AD-7's pre-migration backup is taken; it applies at the next user-store write (`accounts add|change|remove|migrate`), never from a reader. A reader on a v2 store keeps story 12's scan.
  - Afterwards an older `agentic` build refuses this Mac's keyed calls in words naming the newer binary (AD-7); there is no way back to v2 but the backup.
- (b) No migration: keep the scan and move it off the worker only. The verify's "through an index" is unmet; Sofia restates it.
- (c) A side index file. That is a second store; no.
- **Pick: (a).** It is the ticket's verify, the change is additive (indexes only, no row touched), AD-7's backup covers it, and the hash-chained audit log is unchanged.

**Q6. Discovery in `agentic run` (changes 2.4's owner answer Q2(a)).**
- (a) **No.** Discovery stays on `accounts list` and `test` without `--model`. `agentic run` resolves from config and this Mac's Accounts only; its notes say nothing about server health; a stopped server fails the step in 2.10's words (row 25). 3.10 (the loaded context window on calls) adds run-time discovery under its own ticket.
- (b) Yes: before a run starts, each reserved Account its steps use gets discovery's fixed GETs (at most three), and the notes name a stopped server, an unpulled model or a model without tools or with thinking.
- **Pick: (a).** It keeps 2.4's answer, adds no request to `run`, and 3.10 needs the same facts and is their home.

### Design decisions within the ADs (planner, under the standing rules)

- **Where resolution lives.** The policy is pure, in `am_domain::routing`, so epic 5 (am-server, which may not depend on am-config) and the engine (3.8, 3.10) can read it. am-app gathers the facts. No new crate edge (`cargo xtask check-deps`).
- **Role templates reach the binary by `include_str!`** from `templates/roles/*/seats/*.md` into `am_config::role_templates`, parsed by the seat loader. The files stay the one source (initiative Notes: "epic 1 story 5 ships the role templates' preferred-model lists as data and epic 2 story 6 builds the resolution, so the answer changes data only"); AD-15 already speaks of role templates "shipped inside the signed app". A role matches by the template seat's `role:`. The preference list is the template's `model`, then its `fallback`, in order. A test proves the embedded list equals what `agentic validate --template` reads from the folder.
- **"Existing Accounts" for Recommended:** reserved Accounts always exist (AD-31); other Accounts exist when this Mac's file lists them. With discovery facts, a preference whose server lists the model wins; without, the first existing one, marked "not on this Mac yet" when facts say it is not served.
- **Capability facts before 2.7.** 2.7 ships the default capabilities file. Here, facts come only from `models/capabilities.yaml` and discovery. A model with no fact gets no tools warning, never a false one; 2.7 widens it.
- **Warning words.** EXPERIENCE.md's where it has a line: "May struggle with tool calls — …", "LM Studio is not running. D1-E2 will use its fallback, …" (its price, "about ₹12 per run", needs the estimator and is left out), "Recommended for <role>: …". Others follow Voice and Tone (rows 2–8).
- **Display names.** Reserved Accounts read "LM Studio" and "Ollama"; others their file `name`, or the id.
- **`agentic run` notes.** Before the run starts, each step's seat prints its notes and warnings as `agentic: seat <id>: …` lines on stdout, beside the existing `agentic: project …` lines.
- **The empty answer fails.** An `EndTurn` with empty text and no tool call fails the step in words, with or without reasoning (row 32). An empty output was never a useful success; this closes DR-221's "runs would get an empty final message".
- **The wrapper's time limit** is optional (`with_per_call_limit`), off unless set; 3.8 sets it from the step's limits. Without it, a timeout arrives as the egress client's idle-limit error (an Account call has no head limit, `am-net` L156-L159), which switches as an error.
- **A switch after partial output.** The failed link's deltas and usage have already reached the sink; the outcome is the serving link's. In this story no consumer streams through the wrapper; 3.8 decides what its run log shows (Deferred).
- **The seat on provider requests.** Run providers carry `seat: Some(seat)`, so a blocked call's audit entry names it (AD-12; row 29). `accounts test` keeps `seat: None`.
- **The pin's hash.** The run reads the Accounts file's bytes once; pricing, endpoints and the pin all come from those bytes, and each keyless Account's Key-use check must report the same hash, or the run is refused ("this Mac's Accounts file changed while the run was planned; run it again").
- **Gate continuation and the pin.** A continued run's rebuilt destinations must equal the journaled ones (row 28). Crash resume is 3.9's, which reads the same rows.
- **`accounts test` budget.** 2,048 output tokens for a reserved local or keyless loopback Account (on this Mac, free; a non-thinking model still stops after its answer), 64 for every other Account.
- **DR-193.** The reserved Accounts' stamp says `keyed: false`, which is true. `credential_is_callers` still refuses a credential on them first, so their refusal words stay different from a keyless Account's; two layers are kept on purpose, and DR-193's "may" is read as optional for the words.

### Conflicts and readings found

1. **`f19cbdc` is not fetched here.** Read from `story/2-4` (`b4e9f51`), whose tree is identical (`3ad46aa`, checked on GitHub). Line numbers are on that tree.
2. **Ticket risk and hitl.** The ticket says `risk = "medium"`, `hitl = false`; the owner made this a security stop with a live review on 2026-11-30. The plan runs at `high` with owner steps. `bmad-build-auto` takes `hitl = false` stories, so the manager runs this one with `bmad-build`. The ticket is not edited.
3. **Build order and 2.11.** `tickets.toml` lists 2.11 before 2.6, and 2.11 is not built. 2.6's `after` does not name 11, so it may build first. 2.11's "`accounts test` asks for enough output tokens that a reasoning model can answer" overlaps DR-221: after this story, local and keyless tests get 2,048 tokens and read reasoning apart; 2.11 keeps OpenAI cloud's output-limit field and cloud reasoning models. Sofia may restate 2.11; this plan does not.
4. **The wrapper and the ledger.** The ticket's "a FallbackProvider wrapper switches a call" and DR-179 ("3.8 reserves and settles at the serving model's price, each retry its own ledger entry") meet in Q1.
5. **No company default field** (Q4).
6. **No runtime path to role templates.** Embedded (Design decisions); flagged here in case the owner wants another source.
7. **No shipped capabilities file yet** (2.7). Warnings use overrides and discovery only.
8. **Superseded tests:**
   - `run_cli.rs` `the_binarys_own_provider_factory_wires_no_provider` (L1257): row 47.
   - `gate_tty.rs` `on_a_terminal_approve_is_refused_while_no_provider_is_wired` (L435): with providers wired, approving on `hand-offs` would open a real socket to 127.0.0.1:1234. Its fixture copy moves the continuation seat to `anthropic`, so approve is refused before anything is written (row 48).
   - `rule_12_cli.rs` (L465-L470) builds a `RunContext` with `unwired_providers()`: it takes the production factory over a FakeEgress maker.
   - `openai_compat.rs` `reasoning_deltas_stay_out_of_the_answer_text` (L465): it asserted the thinking appears in no event; now it is only in `ReasoningDelta` events, never in text deltas or the outcome.
9. **EXPERIENCE's offline line carries a price** that needs the estimator; left out (Design decisions).
10. **AD-19's run-log line** for a switch arrives with 3.8 (the epic's assumption: "its run-log line arrives with epic 3's run log, its audit entry here").
11. **AD-12 "each request carries its seat and Account"**: the adapters send `seat: None` today; runs now send it (row 29).

### Register entries folded in

| Id | What this story does | Status after |
|---|---|---|
| DR-086 | Directory calls on the blocking pool; one indexed read on one reader (Q5) | closed |
| DR-092 | `runs.accounts_sha256`, `run_accounts`, the start check and the gate comparison | closed |
| DR-107 | `wired_providers` in `agentic run` and `agentic gate` | closed |
| DR-185 | Locality by `endpoint_of`; providers built on the priced endpoint; Anthropic keeps the larger input count | closed |
| DR-193 | Reserved stamp `keyed: false`; the earlier refusal kept (Design decisions) | closed |
| DR-221 | Reasoning read apart; usable `test` answers; runs fail in words without an answer (Q3) | closed |
| DR-205 | **Moves to 4.18.** No run reads a key before 4.18 (Q2), so a run's Keychain-refusal words can neither arise nor be tested end to end until the story that first sends a key in a run | open, target 4.18 |
| DR-179 | Unchanged: 3.8's, under Q1(a) | open, 3.8 |
| DR-187, DR-217 | Accepted risks; DR-217 already names runs from 2.6 | accepted |

### Deferred (to add to the register at triage)

- Anthropic thinking blocks (with their signatures) are not sent back in a later turn of a tool loop; cloud runs start with 4.18, which checks whether the API needs them. Target 4.18.
- LM Studio's reasoning stream and its `capabilities.reasoning` and `trained_for_tool_use` fields are read from docs-built fixtures only; add to DR-216's real capture (4.13).
- Reasoning text is kept nowhere; showing it in the run drill-down, if wanted, is an owner decision for that UI story (Q3(d)). Target owner.
- Run-time discovery for notes and the context window: 3.10 (Q6(a)).
- A switch after partial streamed output: what the run log shows. Target 3.8.
- Under Q4(a): 4.17 classifies `company.yaml` `default_model`. Target 4.17.
- Under Q3(a): Ollama's thinking switch (`reasoning_effort: "none"`), if the owner later wants faster answers. Target owner.

### Size (owner: code and test lines separately; stop at about 4,000 lines of code)

| Area | Code (src) | Tests |
|---|---|---|
| am-domain `routing.rs` (resolver, grouped list, words) | ~320 | ~350 |
| am-domain `llm.rs`, `local.rs` additions | ~40 | — |
| am-providers reasoning and refusal (both adapters), Anthropic input count, `with_seat` | ~85 | ~230 |
| am-providers `local.rs` capability facts | ~50 | ~90 |
| am-providers `fallback.rs` | ~180 | ~320 |
| am-net directory off the worker | ~70 | ~150 |
| am-store user 0003 and the indexed read (v2 scan kept) | ~140 | ~220 |
| am-store project 0014, `CreateRun` pin and destinations, reader | ~110 | ~120 |
| am-engine pin pass-through, failure words | ~60 | ~160 |
| am-config `role_templates`, `default_model` (Q4(a)) | ~170 | ~200 |
| am-app `routing.rs` | ~200 | ~300 |
| am-app run providers, `NoKeyInRuns`, `plan_of`, `prices.rs`, `gate.rs`, `main.rs` | ~300 | ~450 |
| am-app `accounts test` thinking | ~110 | ~220 |
| am-app `FallbackAuditSink`, `key_use.rs`, DR-193 | ~70 | ~100 |
| Superseded tests | — | ~80 |
| **Total** | **~1,905 (range 1,500–2,500)** | **~2,990 (range 2,400–3,600)** |

Fixtures (three trimmed Ollama captures, two derived SSE files, one project, notes) are data, counted apart, about 250–400 lines. Under Q4(b): about 170 fewer lines of code and 150 of tests. Q3(b) adds about 30 and 60; Q6(b) about 60 and 120. The estimate is under half the 4,000-line stop, so no split is proposed. If the owner wants a smaller first step anyway, the one clean seam is DR-086 alone (am-net, the user-store index, `key_use.rs`: about 280 lines of code and 400 of tests), which shares nothing with the rest; splitting is the owner's call (a ticket change).

### Tests-first list

Each test is written before any `src/` change and run; its failure is logged in the red run.

| File | Test | Row | Why red today |
|---|---|---|---|
| `crates/am-domain/tests/routing.rs` | `a_seat_resolves_to_its_model_fallback_and_recommended_model` | 1, 5 | does not compile: `am_domain::routing` does not exist |
| same | `a_seat_with_no_model_gets_the_company_default` | 2, 3 | does not compile |
| same | `warnings_name_the_gap_and_never_refuse` | 4, 6, 8 | does not compile |
| same | `a_thinking_model_is_noted` | 7 | does not compile |
| same | `the_model_list_groups_by_account_with_local_first` | 9 | does not compile |
| `crates/am-providers/tests/fallback.rs` | `an_error_switches_to_the_fallback_and_is_audited` | 10 | does not compile: `am_providers::fallback` |
| same | `a_timeout_or_a_refusal_switches` | 11, 12 | does not compile |
| same | `when_every_link_fails_the_last_error_returns` | 13 | does not compile |
| same | `unsupported_cancel_and_cut_never_switch` | 14, 15 | does not compile |
| same | `the_audit_entry_holds_no_content` | 16 | does not compile |
| `crates/am-providers/tests/openai_compat.rs` | `reasoning_deltas_are_their_own_events_never_the_answer` (supersedes L465) | 30, 34 | no `ReasoningDelta` variant |
| same | `content_filter_is_a_refusal` | 12 | no `Refusal` |
| same | `a_run_request_carries_its_seat` | 29 | no `with_seat` |
| `crates/am-providers/tests/usage.rs` | `anthropic_keeps_the_larger_input_count` | 40 | `message_delta`'s 90 overwrites 120 |
| same | `anthropic_thinking_is_read_apart` | 38 | thinking ignored; no event |
| `crates/am-providers/tests/local_discovery.rs` | `discovery_reads_tools_thinking_and_vision` | 6, 7 | fields do not exist |
| `crates/am-store/tests/user_store.rs` | `confirmation_records_are_read_through_an_index` | 42 | no index; plan shows `SCAN audit_log` |
| same | `the_indexed_read_matches_the_scan` | 43 | no indexed read |
| same | `a_v2_store_is_read_by_the_scan` | 44 | *guard, green today* |
| same | `the_next_write_migrates_to_v3_with_a_backup` | 45 | no migration 0003 |
| `crates/am-store/tests/run_journal.rs` | `a_run_pins_the_accounts_hash_and_its_destinations` | 18 | `CreateRun` has no such fields |
| `crates/am-engine/tests/run.rs` | `a_reply_cut_while_thinking_fails_in_words` | 31 | words lack "while the model was still thinking" |
| same | `an_empty_answer_fails_the_step` | 32 | succeeds with empty output |
| `crates/am-config/tests/templates.rs` | `the_embedded_role_preferences_match_the_template_folder` | 5 | `role_templates` does not exist |
| `crates/am-config/tests/validate.rs` (Q4(a)) | `company_default_model_is_read_and_warns_when_not_on_this_mac` | 2, 4 | unknown key `default_model` |
| `crates/am-app/tests/routing_sample.rs` | `each_company_a_seat_resolves_with_its_warnings` | 1 | `am_app::routing` does not exist |
| `crates/am-app/tests/run_providers.rs` | `a_reserved_local_account_runs_through_am_net` | 17, 47 | `unwired_providers` refuses |
| same | `a_keyless_account_runs_pinned_and_journaled` | 18 | refuses |
| same | `a_cloud_account_is_refused_before_any_keychain_read` | 19, 20 | the words are "no model provider is wired" |
| same | `a_keyless_account_not_confirmed_is_refused` | 21 | refuses with other words |
| same | `a_call_goes_only_to_the_endpoint_it_was_priced_on` | 22, 29 | refuses |
| same | `locality_is_decided_by_the_endpoint` | 23 | priced 0 today |
| same | `runs_call_only_the_seats_own_model` | 24 | refuses |
| same | `a_stopped_local_server_fails_the_step_in_words` | 25 | refuses |
| same | `a_seat_with_no_model_runs_on_the_company_default` (Q4(a)) | 26 | refused: no model |
| same | `a_gate_continuation_refuses_a_moved_destination` | 28 | `gate` wires no provider |
| `crates/am-app/tests/run_thinking.rs` | `a_thinking_model_answers_and_its_reasoning_is_nowhere` | 30, 33 | refuses (no provider) |
| `crates/am-app/tests/accounts_local.rs` | `test_of_a_thinking_model_shows_only_its_answer` | 35, 39 | empty reply at 64 tokens |
| same | `show_thinking_prints_the_thinking_apart_on_stderr` | 36 | unknown flag |
| same | `test_cut_while_thinking_says_so` | 37 | prints an empty reply and exits 0 |
| `crates/am-app/tests/accounts_cli.rs` | `a_cloud_test_keeps_64_tokens` | 38 | *guard, green today* |
| `crates/am-app/tests/fallback_audit.rs` | `a_switch_is_in_the_projects_audit_log` | 10, 16 | does not compile |
| `crates/am-app/tests/run_cli.rs` | `the_binarys_own_factory_calls_a_local_account_through_am_net` (supersedes L1257) | 47 | refuses: "no model provider is wired" |
| `crates/am-app/tests/gate_tty.rs` | `on_a_terminal_approve_on_a_cloud_seat_is_refused_before_anything_is_written` (supersedes L435; macOS) | 48 | words are "no model provider is wired" |
| `crates/am-e2e/tests/trust/rule_09_key_use_off_worker.rs` | `key_use_does_not_block_the_runtime_while_the_lock_is_held` | 41 | the ticker stalls while `send` sleeps |
| same | `key_use_answers_are_unchanged` | 43 | *guard over the new path* (red only through the compile of the new hook) |
| `crates/am-e2e/tests/trust/rule_09_run_egress.rs` | `a_run_reaches_only_its_pinned_loopback_endpoint` | 17, 18, 22 | refuses before any hop |
| same | `a_run_never_calls_the_keychain` | 19 | refuses with other words; no `NoKeyInRuns` |
| same | `reserved_stamps_say_keyless_and_credentials_stay_refused` | 46 | stamp says `keyed: true` |
| `crates/am-e2e/tests/trust/taint_reasoning_kept_apart.rs` | `reasoning_is_nowhere_at_rest_or_in_a_later_prompt` | 33 | refuses (no provider) |

New `[[test]]` targets in `crates/am-e2e/Cargo.toml` for the three trust files (`trust_targets_listed` checks them).

### API the tests fix

The Code Map's shape, as the tests call it. A choice the Code Map leaves open, or a narrow change to it, is marked *(tester, 2026-11-30)* with its reason. Words are pinned as the matrix gives them; a fragment is pinned where the matrix ends in "…".

**am-domain: `am_domain::llm`**
- `StreamEvent::ReasoningDelta(String)`: a reasoning delta, as it arrived. It is never a `TextDelta`, never part of a `ToolCall`'s arguments, and never in `ChatOutcome.text`.
- `ChatOutcome.reasoning_chars: u64`: the reasoning's length in characters (`chars().count()` of every `ReasoningDelta` together) *(tester, 2026-11-30: characters, not bytes, so the words "thought (N characters)" count what a person reads; the captures are ASCII, so both agree on them: 1,369, 229 and 266)*. 0 when the model sent none, and on the synthetic cancelled outcome.
- `StopReason::Refusal`: Anthropic `stop_reason: refusal`; compatible `finish_reason: content_filter`.
- Usage is what the provider reports: a thinking model's `completion_tokens` (Ollama) or `output_tokens` (Anthropic) includes its thinking, and the adapters subtract nothing, so thinking settles as output tokens in 3.7's ledger (owner, 2026-11-30).

**am-domain: `am_domain::local`**
- `LocalModel` gains `tools: Option<bool>`, `thinks: Option<bool>`, `vision: Option<bool>`. `None`: the server said nothing about it.
  - Ollama: from `models[].capabilities` (`tools`, `thinking`, `vision`). With a `capabilities` list, a capability not in it reads `Some(false)`; with no list, every one reads `None` *(tester, 2026-11-30)*.
  - LM Studio: `capabilities.trained_for_tool_use` → `tools`, `capabilities.reasoning` → `thinks`, `capabilities.vision` → `vision`, each `Some(value)` only when it is a JSON boolean *(tester, 2026-11-30)*.

**am-domain: `am_domain::routing`** (new, pure) *(tester, 2026-11-30: the Code Map names the functions; the fields below are the tests' choice)*
- `ModelChoice { account: String, model: String }` (Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash), `ModelChoice::new(account: &str, model: &str)`.
- `Source { Seat, CompanyDefault }`.
- `AccountFact { id: String, provider: String, name: Option<String> }`: one of this Mac's Accounts (the reserved two are implied and never listed).
- `ModelFact { tools: Option<bool>, thinks: Option<bool>, context: Option<u32> }` (Default, Copy).
- `PriceFact { provider: String, model: String, input_micro_usd_per_mtok: i64, output_micro_usd_per_mtok: i64 }`.
- `RouteFacts` (Default): `accounts: Vec<AccountFact>`; `local: BTreeMap<String, LocalHealth>` (discovery's answer by reserved Account id; empty: no facts, as in `agentic run`, Q6); `models: BTreeMap<ModelChoice, ModelFact>` (`models/capabilities.yaml`; it wins over discovery); `roles: BTreeMap<String, Vec<ModelChoice>>` (role → preferences, in order); `default_model: Option<ModelChoice>`; `prices: Vec<PriceFact>`.
- `SeatInput { id: String, name: String, role: String, human: bool, model: Option<ModelChoice>, fallback: Vec<ModelChoice>, uses: Vec<String> }`. `uses` holds the shown names of the capabilities its tool grants use, in order (`Web search`, `Browse & read pages`); am-app fills it.
- `resolve_seat(seat: &SeatInput, facts: &RouteFacts) -> SeatRoute`. Never fails.
- `SeatRoute { model: Option<ModelChoice>, source: Option<Source>, fallback: Vec<ModelChoice>, recommended: Option<Recommended>, warnings: Vec<String>, notes: Vec<String> }`. A Human seat (`human: true`) resolves to `model: None`, `source: None`, no Recommended, no warning and no note.
- `Recommended { role: String, choice: ModelChoice, on_this_mac: bool }` and `Recommended::words(&self, facts: &RouteFacts) -> String`: `Recommended for Researcher: LM Studio › gpt-oss-20b`, with ` (not on this Mac yet)` appended when `on_this_mac` is false.
- `display(choice: &ModelChoice, facts: &RouteFacts) -> String`: `LM Studio › gpt-oss-20b`, `Ollama › qwen3.5:4b`; any other Account by its `name`, else its id (`Anthropic › claude-haiku-5-5`, `openai › gpt-5-mini`).
- `model_list(seats: &[SeatInput], facts: &RouteFacts) -> Vec<AccountGroup>`; `AccountGroup { account: String, label: String, local: bool, models: Vec<ModelRow> }`; `ModelRow { model: String, fact: ModelFact, cost: Cost, recommended_for: Vec<String> }`; `Cost { Local, Priced { input_micro_usd_per_mtok: i64, output_micro_usd_per_mtok: i64 }, Unpriced }`. `Cost::words(&self)` gives `Free (local)` for `Local`.
- **Words** (each a whole warning or note; `<Name>` is the seat's `name`):
  - not listed (row 1): `LM Studio does not list gpt-oss-20b. Load it in LM Studio, or choose another model for <Name>.`; Ollama: `Ollama does not list <model>.` (prefix pinned).
  - company default (row 2, a note): `<Name> has no model of its own, so it uses the company default model, Ollama › qwen3.5:4b.`
  - no model, no default (row 3, a warning): `<Name> has no model and the company has no default model; choose one for it.`
  - Account not on this Mac (row 4, a warning): `<Name>'s fallback names the Account openai, which is not on this Mac. Add that Account on this Mac: `agentic accounts add openai`.`; for the seat's own model, `<Name>'s model names the Account …` with the same tail *(tester, 2026-11-30)*.
  - tools (row 6, a warning): `May struggle with tool calls — <Name> uses Web search and Browse & read pages.` Three or more read `A, B and C`.
  - thinking (row 7, a note): `qwen3.5:4b thinks before it answers; its thinking is kept apart from the answer and counts toward each step's output limit (max_tokens).`
  - server stopped (row 8, a warning): `LM Studio is not running. <Name> will use its fallback, Ollama › qwen2.5:7b-instruct.`; with no fallback: `LM Studio is not running. Start it, or choose another model for <Name>.`
  - Warnings and notes never refuse: `resolve_seat` has no error type.

**am-config**
- `Company.default_model: Option<ModelRef>`, from `company.yaml` `default_model: {account, model}`. `agentic validate` warns, on its line, `the Account '<id>' is not on this Mac` with the fix `add that Account on this Mac: `agentic accounts add <id>``, as for a seat (`refs.rs` `missing_account`).
- `am_config::role_templates::preferences() -> BTreeMap<String, Vec<ModelRef>>`: role (the template seat's `role:`, e.g. `Researcher`) → its `model` then its `fallback`, in order. The Human seat's role maps to an empty list *(tester, 2026-11-30)*.

**am-providers**
- `OpenAiCompatProvider::with_seat(self, seat: &str) -> Self` and `AnthropicProvider::with_seat(self, seat: &str) -> Self`: every request then carries `Caller::Account { account, seat: Some(seat) }`. Without it, `seat: None`, as today.
- `am_providers::fallback` (new):
  - `FallbackLink { account: String, model: String, provider: Arc<dyn LlmProvider> }`.
  - `FallbackProvider::new(links: Vec<FallbackLink>, audit: Arc<dyn AuditSink>, actor: Actor, seat: &str) -> FallbackProvider`, `.with_per_call_limit(limit: Duration) -> FallbackProvider`; it is an `LlmProvider` whose `account_id()` is the first link's Account.
  - Each link is called with the request as given, its `model` set to the link's `model`.
  - `FALLBACK_USED: &str = "model.fallback_used"`. Each switch records one `AuditEvent`: `actor` the one given, `action` `model.fallback_used`, `target` the seat, `outcome` `switched` *(tester, 2026-11-30)*, `hash: None`, `args` exactly `from_account`, `from_model`, `to_account`, `to_model`, `reason` (`error`, `timeout` or `refusal`) and `words` (redacted with `am_domain::redaction::redact`, one line, at most 300 characters).

**am-net**: no API change; `NetEgress::send` answers exactly as today, off the async worker.

**am-store**
- User migration `0003_audit_indexes.sql`: `USER_SCHEMA_VERSION` becomes 3; indexes `audit_log_by_target_action (target, action, seq)` and `audit_log_by_action (action, seq)`.
- `#[doc(hidden)] pub const am_store::user::CONFIG_NOTES_SQL: &str`: the one statement the confirmation-record read prepares on a v3 store; its parameters are `?1` the action and `?2` the target *(tester, 2026-11-30)*.
- `#[doc(hidden)] UserReader::config_note_args_by_scan(&self, action: &str, target: &str) -> Result<Vec<ConfigNote>, StoreError>`: story 12's scan, kept for a v2 store and for the differential test *(tester, 2026-11-30)*. `UserReader::config_note_args` keeps its signature and answers.
- The v2 → v3 step runs at the next `UserStore::locked` (a reader never migrates), with the pre-migration copy `user-<UTC timestamp>-v2.db` in `AppDataLayout::backups_pre_migration()` (the existing `MigrationSet` naming) and a `store.migrated` audit entry in the user store.
- `RunDestination { account_id: String, provider: String, scheme: String, host: String, port: u16, key_state: String }` (Debug, Clone, PartialEq, Eq); `key_state` is `none` or `stored`.
- `WriteCommand::CreateRun` gains `accounts_sha256: Option<String>` and `destinations: Vec<RunDestination>`, written in the creating transaction; the `run.created` audit entry's args gain `accounts_sha256` when it is set.
- `RunRow.accounts_sha256: Option<String>`; `Reader::run_destinations(&self, run_id: &str) -> Result<Vec<RunDestination>, StoreError>`, ordered by `account_id`.
- `run_accounts` refuses `UPDATE` and `DELETE` (triggers).

**am-engine**
- `RunPlan` gains `accounts_sha256: Option<String>` and `destinations: Vec<am_store::RunDestination>`, passed to `CreateRun`.
- Failure words (the run's reason and the Failure item):
  - cut while thinking (row 31): `the reply was cut off at the step's output limit of 64 tokens (max_tokens) while the model was still thinking; nothing of its answer arrived. Raise `max_tokens` on this step, or choose a model that does not think first.` Read when the stop is `MaxTokens`, the text is empty, no tool call came and `reasoning_chars` > 0; otherwise today's `MaxTokens` words.
  - empty answer (row 32): `the model thought (<N> characters) and gave no answer` with reasoning; `the model ended its turn with no answer` without.

**am-app**
- `am_app::run` (re-exported by `am_app::cli`) *(tester, 2026-11-30: the Code Map's shape, with the egress maker's signature fixed and an adapter for the tests' fixed providers)*:
  - `Providers` keeps today's type, `Arc<dyn Fn(&ModelRef) -> Result<Arc<dyn LlmProvider>, String> + Send + Sync>`.
  - `ProvidersFactory = Arc<dyn Fn(&RunWiring) -> …>` (the per-run map and `RunWiring` are not pinned); `RunContext.providers` and `GateContext.providers` are `ProvidersFactory`.
  - `fixed(providers: Providers) -> ProvidersFactory`: the tests' fakes, by Account › Model, whatever the seat and endpoint. A run on it is planned as today (no Q2 refusal, no pin, no destinations): it is a test seam, and only the binary's factory is the production path.
  - `RunEgress = Arc<dyn Fn(Arc<dyn EgressDirectory>, Arc<dyn SecretStore>, Arc<dyn AuditSink>) -> Arc<dyn EgressClient> + Send + Sync>`; `wired_providers(egress: RunEgress) -> ProvidersFactory`. The binary passes `NetEgress::new`; the tests pass a FakeEgress or a `NetEgress::with_seams` on a fake transport. The `SecretStore` it is handed is `NoKeyInRuns`.
  - `unwired_providers` is removed.
  - `NoKeyInRuns`: every `SecretStore` method answers `Err(SecretError::Store(…))` whose words hold `a run reads no key before epic 4 story 18`.
  - The Q2 refusal (row 19), exactly, before `. No run was started`: ``step `only` runs on the cloud Account `anthropic` (model claude-haiku-5-5): `agentic run` does not call cloud Accounts until epic 4 story 18 ("Outside edits and startup that widen wait for the two-step confirmation") ships, so no key was read and nothing was sent. Choose a local model for the seat (local-lmstudio, local-ollama or a keyless Account on this Mac) to run it now``.
  - Notes: one stdout line per note or warning before the run starts, `agentic: seat <seat id>: <words>`. Row 24's note: ``Alpha's fallbacks (LM Studio › gpt-oss-20b, Anthropic › claude-haiku-5-5) are not used by `agentic run` until epic 3 story 8``.
  - A stopped local server (row 25): the step's reason holds `the local model server of the Account 'local-ollama' at 127.0.0.1:11434 is not answering`.
  - The pin's refusal when the file changed while planning: `this Mac's Accounts file changed while the run was planned; run it again`.
  - Gate (row 28): a moved destination refuses before any request with words holding `moved since the run started; nothing was sent`.
- `am_app::routing::resolve(snapshot: &ConfigSnapshot, accounts: &LoadedAccounts, discovery: Option<&BTreeMap<String, LocalHealth>>) -> BTreeMap<String, SeatRoute>`, by seat id *(tester, 2026-11-30)*.
- `am_app::egress::FallbackAuditSink::new(writer: am_store::Writer)`: an `AuditSink` that writes `model.fallback_used` events to the project's audit log and drops (with a log warning) every other action.
- `agentic accounts test`:
  - the limit: `max_tokens` 2048 for a reserved local or keyless loopback Account, 64 for any other;
  - after a reply with reasoning: `agentic: the model thought first (<N> characters), kept apart from its reply and not shown; add `--show-thinking` to see it` (stdout);
  - `--show-thinking`: stderr gets `thinking (kept apart, not part of the reply):` and then the reasoning, each hidden or control character but `\n` written `\u{XXXX}` (uppercase hex, at least four digits); stdout is unchanged;
  - cut while thinking (row 37): ``the model `qwen3.5:4b` used its whole output limit of 2048 tokens thinking, so no answer arrived`` (fragment), exit 1.

**Pinned while writing the tests** *(tester, 2026-11-30)*:
- `AccountFact` also has `local: bool`, true for a keyless loopback Account: its models cost `Cost::Local` and its group has `local: true`. Row 9 needs it, since `AccountFact` carries no endpoint.
- Derives: `SeatInput` (Debug, Clone); `SeatRoute`, `Recommended`, `AccountGroup`, `ModelRow` (Debug, Clone, PartialEq); `Cost` (Debug, Clone, PartialEq, Eq).
- `Recommended::words` needs no facts for a reserved Account (`words(&RouteFacts::default())` gives `LM Studio › …`).
- `model_list`:
  - a reserved group lists discovery's models only, each with its `ModelFact` from discovery (Ollama's loaded `qwen3.5:4b`: tools and thinks `Some(true)`, context `Some(32768)`);
  - another Account's group lists the models that seats and the company default name on it, plus the price file's models of its provider; one with no price is `Cost::Unpriced`; an Account with neither has an empty list;
  - `recommended_for` holds each role whose Recommended choice is that row; the order inside a group is not pinned.
- Row 8: with LM Studio stopped, no "does not list" warning is given. With no discovery facts, nothing about health or listing is said.
- `am_app::routing::resolve` returns an entry for every seat, the Human seat included.
- The fallback entry's `words` name the failure without the provider's response body: for an HTTP error, its status (`HTTP 401`), never the body's text (AD-25: never a body). Row 16's "no prompt, reply or reasoning text" cannot hold if a server echoes the prompt in its body.
- A run on the binary's factory pins `accounts_sha256` whenever this Mac's Accounts file exists, a reserved-local run included; the reserved Account's destination is asserted as `http 127.0.0.1 11434 none` (its `provider` value is not pinned), a keyless one's `provider` as `openai-compatible`.
- Order in `plan_of`: this Mac's Accounts (3.7's "not one of this Mac's Accounts", row 20) and `endpoint_of` (row 23) refuse before the Q2 cloud refusal.
- Row 22's `egress.blocked` names `seat: alpha`, `account` and `port: 8080`; row 28's refusal names the Account id; row 24's note comes before the `run <id>` line.
- Row 21's words are `am_app::key_use::check(..).unwrap_err().words(id)`, computed by the test.
- `store.migrated` (row 45): target `schema version 3`, outcome holding `from version 2 to 3` and the backup's `-v2.db` name (the existing migration report words).

**Mechanical edits the build makes to existing tests (no assertion changes)** *(tester, 2026-11-30)*: the struct literals of `ChatOutcome` (`reasoning_chars: 0`), `RunPlan` (`accounts_sha256: None, destinations: Vec::new()`), `WriteCommand::CreateRun` (the same two) and `Company`, and every `RunContext`/`GateContext` `providers: x` that becomes `providers: fixed(x)`, in test files this red run does not touch: `gate_cli.rs`, `run_prompt.rs`, `run_rows.rs`, `status_spend.rs`, `crates/am-e2e/tests/{golden,engine}/support/mod.rs`, `taint_documents_untrusted_markdown.rs` and the literal sites `cargo check --tests` names. Exhaustive `match`es on `StreamEvent`/`StopReason` in those files take the new variants by name. Left to the build so that those suites stay compiled and green in this red run.

## What the owner must do (hitl)

**When, in short:** about 15 minutes before the tests, nothing during the build, about 25 minutes at review, nothing after the merge.

### A. Before the tests (after Q1–Q6 are answered; about 15 min)

Ollama 0.40.19 is running with `qwen3.5:4b` pulled. These requests go to 127.0.0.1:11434 only and carry no key.

```
mkdir -p ~/AM-thinking-capture && cd ~/AM-thinking-capture
ollama --version > ollama-version.txt
ollama run qwen3.5:4b "Say hi" > /dev/null   # loads the model
P='Count from one to three in words, one word per line, and nothing else.'
# 1. Thinking on, room to finish (what runs and the new test do):
curl -sN http://127.0.0.1:11434/v1/chat/completions -H 'content-type: application/json' \
  -d "{\"model\":\"qwen3.5:4b\",\"messages\":[{\"role\":\"user\",\"content\":\"$P\"}],\"max_tokens\":2048,\"stream\":true,\"stream_options\":{\"include_usage\":true}}" \
  > ollama-chat-thinking.sse
# 2. The same at 64 tokens (what 2.4's review saw):
curl -sN http://127.0.0.1:11434/v1/chat/completions -H 'content-type: application/json' \
  -d "{\"model\":\"qwen3.5:4b\",\"messages\":[{\"role\":\"user\",\"content\":\"$P\"}],\"max_tokens\":64,\"stream\":true,\"stream_options\":{\"include_usage\":true}}" \
  > ollama-chat-thinking-cut.sse
# 3. One tool call with thinking on:
curl -sN http://127.0.0.1:11434/v1/chat/completions -H 'content-type: application/json' \
  -d '{"model":"qwen3.5:4b","messages":[{"role":"user","content":"Look up the word otter with the lookup_word tool."}],"tools":[{"type":"function","function":{"name":"lookup_word","description":"Look up a word.","parameters":{"type":"object","properties":{"word":{"type":"string"}},"required":["word"]}}}],"max_tokens":2048,"stream":true,"stream_options":{"include_usage":true}}' \
  > ollama-chat-thinking-tool.sse
```

- Only under Q3(b): a fourth capture, request 1 with `"reasoning_effort":"none"` added, saved as `ollama-chat-no-thinking.sse`.
- Tell the manager the folder's path. The tester trims each file (the `id` and `created` values, nothing the parser reads) and records it in `fixtures/http/ollama/NOTE.md`. Check that file 1 ends with the answer and file 2 holds only reasoning; if a field name differs from `reasoning` or `reasoning_content`, the manager says so before the tests.

### B. During the build

- Nothing. Every test runs on fakes; no test opens a socket to 1234 or 11434, so Ollama may stay running while `just check` runs.
- Under Q4(a), the architect's docs-only PR (Structural Seed, AD-17, AD-15) merges before the tests; the owner approves it as usual.

### C. At review (with the branch's `agentic` binary; about 25 min)

Ollama running with `qwen3.5:4b` (run `ollama run qwen3.5:4b "Say hi"` first so it is loaded). Use Terminal: `agentic run` needs a real terminal.

1. **A thinking model's usable answer (DR-221):**
   ```
   agentic accounts test local-ollama --model qwen3.5:4b
   ```
   **Expect:** the reply lines are the answer only (for example `one`, `two`, `three`), then `agentic: the model thought first (N characters), kept apart from its reply and not shown; …`, then `agentic: the Account 'local-ollama' answered from http://127.0.0.1:11434/v1 (model qwen3.5:4b, … output tokens); it is a local Account, so no credential was sent`. Exit 0. It may take a few seconds while the model thinks.
2. **Reasoning kept apart:**
   ```
   agentic accounts test local-ollama --model qwen3.5:4b --show-thinking 2> thinking.txt
   cat thinking.txt
   ```
   **Expect:** the terminal shows the same answer only; `thinking.txt` holds `thinking (kept apart, not part of the reply):` and the model's thinking. None of the thinking's sentences is in the reply.
3. **A run on the thinking model:** copy the review project and run it.
   ```
   cp -R <repo>/fixtures/projects/thinking-local ~/AM-review-2-6 && cd ~/AM-review-2-6
   agentic run hello
   agentic status
   ```
   **Expect:** `agentic: seat alpha: …` notes (its fallbacks are not used by `agentic run` until epic 3 story 8), then `run <id> succeeded`. `status` shows the step succeeded, with tokens and 0 spent (local). To read the step's output, read-only:
   ```
   sqlite3 -readonly ~/Library/Application\ Support/agentic-manager-projects/$(grep project_id company.yaml | awk '{print $2}')/state.db "select output from step_runs"
   ```
   It holds the answer only, with no thinking text.
4. **No empty success:** `agentic run cut` (the same step at `max_tokens: 64`). **Expect:** `run <id> failed` and `… cut off at the step's output limit of 64 tokens (max_tokens) while the model was still thinking; nothing of its answer arrived …`.
5. **No paid key:** `agentic run cloud`. **Expect:** refused before any run, naming epic 4 story 18 (or, if `anthropic` is not on this Mac, that it is not one of this Mac's Accounts). No Keychain dialog appears, and `agentic status` lists no new run.
6. **Company default (Q4(a) only):** `agentic run nomodel`. **Expect:** the note that `gamma` uses the company default model, Ollama › qwen3.5:4b, then `run <id> succeeded`.
7. Record the six results (pass or fail, one line each) for the manager.

Note under Q5(a): the review does not run `accounts add`, `change`, `remove` or `migrate`, so this Mac's user store stays at v2 until one of them runs. After that, an older `agentic` build refuses this Mac's keyed calls in words; AD-7's backup is in `~/Library/Application Support/agentic-manager/backups/pre-migration/`.

### D. After the merge

- Nothing. 3.26's weekly smoke test is the next real-model run.

### What the build proves with fakes, and what needs the owner's Mac

- **Fakes prove:** resolution and its words; the wrapper's switches and audit entry; the cloud refusal before any Keychain read; that runs reach only the pinned loopback endpoint; the pin and destinations; the indexed, non-blocking Key-use check with unchanged answers; that reasoning is nowhere at rest.
- **The owner's Mac proves:** that `qwen3.5:4b` on Ollama 0.40.19 really streams its thinking in the field the fixture holds, that a usable answer arrives within 2,048 tokens, that `--show-thinking` shows it apart, and that a real run succeeds with the answer as its output.

## Verification

**Commands:**
- `cargo nextest run -p am-domain routing` -- expected: routing tests pass.
- `cargo nextest run -p am-providers fallback openai_compat usage local_discovery` -- expected: pass.
- `cargo nextest run -p am-store user_store run_journal` -- expected: pass.
- `cargo nextest run -p am-engine run` -- expected: pass.
- `cargo nextest run -p am-config templates validate` -- expected: pass.
- `cargo nextest run -p am-app routing_sample run_providers run_thinking accounts_local accounts_cli fallback_audit run_cli gate_tty user_accounts` -- expected: pass (gate_tty's terminal test runs on macOS only).
- `cargo nextest run -p am-e2e --test rule_09_key_use_off_worker --test rule_09_run_egress --test taint_reasoning_kept_apart --test trust_targets` -- expected: pass; every existing `rule_09_*`, `rule_12_*` and `taint_*` target still passes.
- `cargo xtask check-deps` -- expected: am-domain stays pure; am-providers names no am-store or am-config.
- `just check` -- expected: green (fmt, clippy `-D warnings`, nextest, `agentic validate` over `templates/` and `fixtures/`, the denylist, the register check).
- CI: both jobs green (Linux builds and tests everything; nothing macOS-only is added).

**Manual checks:** the owner's review, step C.

## Implementation Notes

### Notes for the tester and implementer (planner, 2026-11-30)

- **Fixtures:** trim the captures to the fields the adapter reads (`choices[].delta.content`, `.reasoning` or `.reasoning_content`, `.tool_calls`, `choices[].finish_reason`, `usage`) plus `model`; keep the reasoning text as captured (it is synthetic model output on a fixed prompt). Mark the two derived files "derived" in their notes.
- **The non-blocking test (row 41)** holds `user.lock` through am-store's own lock call and releases it from a `std::thread` after 300 ms; `LOCK_WAIT` stays 10 s. Use a current-thread runtime so a blocked worker would stall the ticker.
- **The index test (row 42)** asserts on `EXPLAIN QUERY PLAN` lines: one names `audit_log_by_target_action`; none reads `SCAN audit_log`.
- **No socket in tests:** the production factory is always built over a FakeEgress maker in tests; `gate_tty` (a real binary on a pseudo-terminal) uses a cloud-seat fixture so nothing is sent.
- **The denylist:** `include_str!` paths name `templates/roles/<role>/…`; role names are generic product nouns, not department vocabulary. Run the denylist scan before the first commit.
- **Exhaustive matches** on `StreamEvent` and `StopReason` in other crates (the engine, am-testkit's FakeLlm, am-app's `Forward` sink) take the new variants by name; no wildcard arm is added.

### Red run (tester, 2026-11-30)

On `story/2-6` at `5136dcb` (main `16dbc74` plus the approved plan), shared `CARGO_TARGET_DIR`. Only tests, fixtures, `crates/am-e2e/Cargo.toml` (three `[[test]]` targets) and this plan changed; no `src/` file was touched.

**Fixtures:**
- `fixtures/http/ollama/chat_thinking.sse`, `chat_thinking_cut.sse` and `chat_thinking_tool.sse`: the owner's three captures (Ollama 0.40.19, `qwen3.5:4b`), trimmed as `NOTE.md` records. Their reasoning is 1,369, 229 and 266 characters. Usage is 27/412, 27/64 and 277/95.
- **Derived:** `anthropic/thinking_text.sse` (thinking block with `signature_delta`, input 120 then 90, output 57, 74 characters of thinking) and `openai_compat/reasoning_canary.sse` (`REASONING-CANARY-7f3a` under both `reasoning_content` and `reasoning`, 120 characters; answer "The answer is 4.").
- `fixtures/projects/thinking-local/`: as the matrix describes. It fails `agentic validate` today only on `unknown key 'default_model' in company.yaml`; without that key it validates with 0 errors and 0 warnings.

**`cargo build --tests --keep-going` (default members): 19 test targets do not compile.** Every error names the missing 2.6 API. No error is a typo or a type error of the tests:

| Target | First error |
|---|---|
| `am-domain --test routing` | `E0432 unresolved import am_domain::routing`; `LocalModel` has no field `tools`/`thinks`/`vision` |
| `am-providers --test fallback` | `E0432 unresolved import am_providers::fallback` |
| `am-providers --test openai_compat` | `E0599` no variant `StreamEvent::ReasoningDelta`, `StopReason::Refusal`, method `with_seat`; `E0609` no field `reasoning_chars` |
| `am-providers --test usage` | `E0599` no variant `ReasoningDelta`; no field `reasoning_chars` |
| `am-providers --test local_discovery` | `E0609` no field `tools` on `&LocalModel` |
| `am-store --test user_store` | `E0425` cannot find `am_store::user::CONFIG_NOTES_SQL`; no method `config_note_args_by_scan` |
| `am-store --test run_journal` | `E0432 unresolved import am_store::RunDestination`; `CreateRun` has no field `accounts_sha256`/`destinations`; no `RunRow.accounts_sha256`, no `Reader::run_destinations` |
| `am-engine --test run` | `E0560` `RunPlan` has no field `accounts_sha256`; `ChatOutcome` has no field `reasoning_chars`; no variant `ReasoningDelta` |
| `am-config --test templates` | `E0433` cannot find `role_templates` in `am_config` |
| `am-config --test validate` | `E0609` no field `default_model` on `&Company` |
| `am-app --test routing_sample` | `E0432 unresolved import am_domain::routing`; `E0433` cannot find `routing` in `am_app` |
| `am-app --test fallback_audit` | `E0432 unresolved import am_app::egress::FallbackAuditSink` |
| `am-app --test run_providers` | `E0432 unresolved import am_app::cli::RunEgress` (and `wired_providers`, `run_destinations`, `accounts_sha256`) |
| `am-app --test run_thinking` | `E0432 unresolved import am_app::cli::wired_providers` |
| `am-app --test run_cli` | `E0432 unresolved imports am_app::cli::RunEgress, fixed, wired_providers`; no field `reasoning_chars` |
| `am-app --test gate_tty` | `E0425` cannot find function `fixed` in `am_app::cli` |
| `am-e2e --test rule_09_run_egress` | `E0432 unresolved import am_app::cli::RunEgress` |
| `am-e2e --test rule_12_cli` | `E0425` cannot find function `wired_providers` in `am_app::cli` |
| `am-e2e --test taint_reasoning_kept_apart` | `E0432 unresolved import am_app::cli::wired_providers` |

The tests these targets hold, with their rows:
- `routing`: `a_seat_resolves_to_its_model_fallback_and_recommended_model` (1, 5), `a_seat_with_no_model_gets_the_company_default` (2, 3), `warnings_name_the_gap_and_never_refuse` (4, 6, 8), `a_thinking_model_is_noted` (7), `the_model_list_groups_by_account_with_local_first` (9).
- `fallback`: rows 10–16, the five tests of the Tests-first list.
- `openai_compat`: `reasoning_deltas_are_their_own_events_never_the_answer` (30, 34; supersedes 2.3's `reasoning_deltas_stay_out_of_the_answer_text`), `a_reply_cut_while_thinking_has_no_answer_text` (31), `content_filter_is_a_refusal` (12), `a_run_request_carries_its_seat` (29).
- `usage`: `anthropic_keeps_the_larger_input_count` (40), `anthropic_thinking_is_read_apart` (38), and the owner's `a_thinking_models_usage_counts_its_thinking_as_output` (Ollama 27/412 and 27/64: nothing subtracted).
- `local_discovery`: `discovery_reads_tools_thinking_and_vision` (6, 7).
- `user_store`: `confirmation_records_are_read_through_an_index` (42), `the_indexed_read_matches_the_scan` (43), `a_v2_store_is_read_by_the_scan` (44, guard), `the_next_write_migrates_to_v3_with_a_backup` (45), and the owner's Q5 `the_pre_migration_backup_opens_with_every_account`.
  - A temporary stand-in for the two missing names, since removed, showed the runtime red: rows 42 and 45 and Q5 fail by behaviour (`user_version` 2, no backup taken), and rows 43 and 44 pass.
- `run_journal`: `a_run_pins_the_accounts_hash_and_its_destinations` (18).
- `run` (am-engine): `a_reply_cut_while_thinking_fails_in_words` (31), `an_empty_answer_fails_the_step` (32), and the owner's `a_thinking_models_usage_settles_as_output_tokens` (a priced step at 1 and 10 USD per million tokens with usage 27/412 settles 4,147 micro-USD; the call row holds output 412).
- `templates`: `the_embedded_role_preferences_match_the_template_folder` (5). `validate`: `company_default_model_is_read_and_warns_when_not_on_this_mac` (2, 4).
- `routing_sample`: `each_company_a_seat_resolves_with_its_warnings` (1, and 4 with an Anthropic-only Accounts file). It reads every id and name from the sample, so it names none.
- `fallback_audit`: `a_switch_is_in_the_projects_audit_log` (10, 16).
- `run_providers`, rows 17–28 and 47:
  - `a_reserved_local_account_runs_through_am_net`, `a_keyless_account_runs_pinned_and_journaled`;
  - `a_cloud_account_is_refused_before_any_keychain_read` (Q2's words naming epic 4 story 18; `openai`, https and keyed-loopback variants; row 20);
  - `a_keyless_account_not_confirmed_is_refused`, `a_call_goes_only_to_the_endpoint_it_was_priced_on`, `locality_is_decided_by_the_endpoint`, `runs_call_only_the_seats_own_model`;
  - `a_stopped_local_server_fails_the_step_in_words`, `a_seat_with_no_model_runs_on_the_company_default` (26, 27), `a_gate_continuation_refuses_a_moved_destination`.
- `run_thinking`: `a_thinking_model_answers_and_its_reasoning_is_nowhere` (30, 33, and the owner's thinking as output: the call holds 27/412, settled 0 locally), `a_reply_cut_while_thinking_fails_the_run_in_words` (31).
- `run_cli`: `the_binarys_own_factory_calls_a_local_account_through_am_net` (47) supersedes `the_binarys_own_provider_factory_wires_no_provider`; the file's providers are wrapped in `fixed(..)`.
- `gate_tty`: `on_a_terminal_approve_on_a_cloud_seat_is_refused_before_anything_is_written` (48, macOS) supersedes `on_a_terminal_approve_is_refused_while_no_provider_is_wired`. Its seat moves to `anthropic`, so the real binary is refused before any call.
- `rule_12_cli`: `unwired_providers()` becomes `wired_providers(..)` over a FakeEgress maker; the intent is unchanged.
- `rule_09_run_egress`: `a_run_reaches_only_its_pinned_loopback_endpoint` (17, 18, 22), `a_run_never_calls_the_keychain` (19), `reserved_stamps_say_keyless_and_credentials_stay_refused` (46).
- `taint_reasoning_kept_apart`: `reasoning_is_nowhere_at_rest_or_in_a_later_prompt` (33).

No superseded test can open a socket: every factory in a test is built over a FakeEgress, or over `NetEgress::with_seams` on a fake transport. `gate_tty`'s real binary stops at the cloud refusal before it calls anything.

**`cargo nextest run` on every other target of the default members (148 test targets, `--lib --bins`): 1,755 run, 1,749 passed, 6 failed, 8 skipped.** The 6 failures are exactly the new red tests that compile today:

| Test | Row | Failure today |
|---|---|---|
| `accounts_local::test_of_a_thinking_model_shows_only_its_answer` | 35, 39 | the request body has `"max_tokens":64`; 2048 expected |
| `accounts_local::show_thinking_prints_the_thinking_apart_on_stderr` | 36 | exit 2 and the usage: `--show-thinking` is an unknown option |
| `accounts_local::test_cut_while_thinking_says_so` | 37 | exit 0, with "answered from … (model qwen3.5:4b, 27 input and 64 output tokens)" as a success |
| `accounts_cli::a_cloud_test_keeps_64_tokens` | 38 | `"max_tokens":64` and the text-block-only reply are green; only the thought-first note (74 characters) is missing |
| `rule_09_key_use_off_worker::key_use_does_not_block_the_runtime_while_the_lock_is_held` | 41 | "the ticker advanced 0 times in the 330.18ms send waited" |
| `rule_09_key_use_off_worker::the_pre_migration_backup_opens_with_every_account_on_this_mac` | Q5 (owner) | "the next accounts write migrates the user store to v3", left 2, right 3 |

**Guards, green today:** `rule_09_key_use_off_worker::key_use_answers_are_unchanged` (row 43: `send` passes exactly when `key_use::check` passes, with its words, on the current store, a v2 store, after an outside edit and after a restore); `trust_targets` (sees the three new targets).

**Also green:**
- doctests (`cargo test --doc`, default members; am-domain 12 and the rest);
- `cargo xtask` `check-deps`, `denylist` (338 files clean), `fixed-hosts`, `seam-guard`, `register`, `check-forbid` and `runtime-paths`;
- `cargo fmt --all -- --check`;
- `cargo clippy -D warnings` on the compiling touched targets (`am-app --test accounts_local --test accounts_cli`, `am-e2e --test rule_09_key_use_off_worker`).

**Left to the build (mechanical, no assertion change):** see "Mechanical edits the build makes to existing tests" under "API the tests fix". Those suites stay compiled and green in this run.

**Test lines** (after rustfmt):

| File | Lines |
|---|---|
| `crates/am-domain/tests/routing.rs` | 724 |
| `crates/am-providers/tests/fallback.rs` | 521 |
| `crates/am-providers/tests/openai_compat.rs` | +185 / −8 |
| `crates/am-providers/tests/usage.rs` | +102 / −1 |
| `crates/am-providers/tests/local_discovery.rs` | +84 |
| `crates/am-store/tests/user_store.rs` | +532 |
| `crates/am-store/tests/run_journal.rs` | +112 / −1 |
| `crates/am-engine/tests/run.rs` | +278 / −1 |
| `crates/am-config/tests/templates.rs` | +49 |
| `crates/am-config/tests/validate.rs` | +71 |
| `crates/am-app/tests/routing_sample.rs` | 326 |
| `crates/am-app/tests/fallback_audit.rs` | 171 |
| `crates/am-app/tests/run_providers.rs` | 1,106 |
| `crates/am-app/tests/run_thinking.rs` | 257 |
| `crates/am-app/tests/accounts_local.rs` | +216 |
| `crates/am-app/tests/accounts_cli.rs` | +49 |
| `crates/am-app/tests/run_cli.rs` | +121 / −18 |
| `crates/am-app/tests/gate_tty.rs` | +65 / −9 |
| `crates/am-e2e/tests/trust/rule_09_key_use_off_worker.rs` | 492 |
| `crates/am-e2e/tests/trust/rule_09_run_egress.rs` | 539 |
| `crates/am-e2e/tests/trust/taint_reasoning_kept_apart.rs` | 175 |
| `crates/am-e2e/tests/trust/rule_12_cli.rs` | +9 / −1 |
| `crates/am-e2e/Cargo.toml` | +20 |
| **Total** | **about 6,190 added, 39 removed** |

That is above the plan's 2,400–3,600 estimate. The causes are the owner's three additions, rustfmt spreading the word tables, and the self-contained run harnesses in `run_providers.rs` and the trust files. The code estimate is unchanged. Fixtures are about 1,000 lines of data, mostly the 628-line capture.

### Build

(implementer)

### Review triage

(manager)

## Auto Run Result

(manager)

### Review triage, round 1 (manager, 2026-11-30)

Two Opus reviews ran on the built diff: correctness (C) and adversarial security and money (S). Neither found a blocker. The reviewers checked these and found them holding:
- No run reads a key or calls a cloud Account before 4.18, through `plan_of`, gate continuation, `default_model`, edited keyless Accounts or reserved Accounts.
- Thinking tokens settle as output.
- Reasoning reaches only `ReasoningDelta`.
- The migrations, with the backup taken first.
- `CONFIG_NOTES_SQL` returns the same rows as the scan.
- The run pin and the gate's moved check.
- `spawn_blocking`.
- 2.4, 2.5, 2.10, 3.4, 3.6, 3.7 and the golden run.

Fixes for round 2, tests first, on Opus:
- **W1 (C1, important):** the empty-answer failure also fires on the last turn of a tool loop. A table step whose model goes quiet after `table_write` would fail. Exempt a turn that follows a tool call in the same step, as document steps already are. Test: an empty final turn after `table_write` succeeds.
- **W2 (C2 and S3, important):** a `ProviderError::Protocol` message is server text, and it reaches the `model.fallback_used` audit words. Fix: write only "the provider's stream reported an error". Test: a canary in a stream error never reaches the audit.
- **W3 (C3, C4 and S5):** three fixes in how thinking is shown.
  - With `--show-thinking`, the cut-while-thinking refusal says the thinking was shown.
  - Read the first reasoning field present, so text is not counted twice when a server sends it under two field names.
  - Indent shown thinking lines (`  | `) so they can't pass as the app's own `agentic:` lines.
  - Tests for each.
- **W4 (S4 and C5):** `key_use::check` in `plan_of` runs through `spawn_blocking`. Test, if the existing off-worker test pattern can reach it.
- **W5 (C7):** widen DR-223. An older build refuses to open the v3 user store at all (`UserTooNew`), not only keyed calls.
- **W6 (C8 and C9), tests:**
  - a whitespace-only answer fails;
  - the document-step exemption;
  - upgrading a v13 project store with an existing run to 0014 leaves `accounts_sha256` NULL and the destinations empty, and a gate continuation on that run skips the moved check;
  - row 47 asserts the step output is "The answer is 4." and that the reasoning text is absent.

Deferred to the register (target 3.8, must close):
- **S1:** a fallback switch re-sends the request, file parts and tainted parts included, to the next link with no per-link folder-access or cloud check. 3.8 adds a per-link check, or refuses to switch when the request holds a `File` part.
- **S2:** the wrapper returns only the final link's usage, so a failed or refused link's usage is lost. 3.8 returns per-attempt outcomes or drives the links itself, so each attempt is its own reservation (DR-179).

Accepted:
- **C6:** a human seat is matched by the literal role name, and every seat's defaults include Folder access, so its tools warning is defensible.

### Red run of review round 2 (tester, 2026-11-30)

The run is on the built tree (`story/2-6`, uncommitted). Only test files changed in this round; no `src/` file was touched. W5 is docs only, so it has no test.

**`cargo nextest run` (default members): 1,954 run, 1,948 passed, 6 failed, 8 skipped.** Round 1 ended at 1,944; this round adds 10 tests. The 6 failures are exactly the new red tests:

| Item | Test | Failure today |
|---|---|---|
| W1 | `am-app::run_rows::an_empty_turn_after_table_write_succeeds_with_its_row` | exit 1: "step `collect` failed: the model ended its turn with no answer" (the turn after `table_write` is empty) |
| W2 | `am-providers::fallback::a_stream_error_message_never_reaches_the_audit_words` | `words` is "unexpected provider stream: model crashed while reading … server-text-canary-4f2a"; expected exactly "the provider's stream reported an error". The test checks FakeLlm `Protocol` and also the compatible adapter reading an `error` event from a FakeEgress stream. |
| W3 | `am-app::accounts_local::show_thinking_cut_refusal_does_not_say_not_shown` | with `--show-thinking`, the refusal says "(it thought 229 characters, kept apart and not shown)" |
| W3 | `am-providers::openai_compat::a_delta_with_both_reasoning_fields_is_read_once` | left `["Two plus two.", "Two plus two."]`, right one event (counted twice) |
| W3 | `am-app::accounts_local::shown_thinking_is_indented_so_no_line_passes_as_the_apps` | a stderr line starts `agentic: forged line` (thinking is written raw, with no `  | ` indent) |
| W4 | `am-e2e::rule_09_key_use_off_worker::plan_of_key_use_does_not_block_the_runtime_while_the_lock_is_held` | "the ticker advanced 0 times in the 505ms the lock was held while `agentic run` planned" |

**W4 reaches `plan_of`.** The test drives `am_app::cli::run` on a current-thread runtime with a ticker. A writer thread holds `user.lock` for 600 ms with a write in flight. The project has a step on the keyless `lab`.
- The only `key_use::check` the run makes outside am-net is `providers.rs`'s `wired_step`, called from `plan_of`. The run ends "this Mac's Accounts file changed while the run was planned", which shows that it waited in that check.
- The test accepts either ending: exit 0, or that refusal. Ticks are counted only while the lock is held, from 100 ms after it was taken.

**Green on arrival** (guards on what the build already does):
- **W6, whitespace:** `am-engine::run::a_whitespace_only_answer_fails_with_the_no_answer_words`. `"  \n"` fails with "the model ended its turn with no answer", and there is no output.
- **W6, document:** `am-app::run_rows::an_empty_document_answer_gets_the_document_failure_item`. An empty final message on `summarise` fails with 3.21's "its final message is empty or only whitespace, so it is no document". The run gets one Failure item and no version, and never 2.6's words.
- **W6, v13 store:** `am-store::run_journal::a_v13_store_with_a_run_upgrades_with_no_pin`. A `database_at_version(13)` store holding a running run migrates to 14 after a backup. The run reads `accounts_sha256` NULL and has no destinations; `store.migrated` "from version 13 to 14" is written, and the chain verifies.
- **W6, gate on an old run:** `am-app::run_providers::a_gate_continuation_on_a_run_from_before_the_pin_skips_the_moved_check`.
  - The waiting run is made on `fixed(..)`, which pins and journals nothing. That is the same shape a migrated pre-0014 run reads as.
  - am-app has no SQLite handle of its own, so it cannot rewrite a store to version 13. The am-store test above covers the upgrade itself.
  - After the keyless Account moves to 8081, approving does not say "moved since the run started". It calls `127.0.0.1:8081`, and the run succeeds.
- **W6, row 47:** `run_cli::the_binarys_own_factory_calls_a_local_account_through_am_net` now also asserts that the step output is "The answer is 4.", and that none of `reasoning.sse`'s four reasoning pieces is in the output or in what the command printed.

**Also green:** `cargo fmt --all -- --check`; `cargo xtask` `denylist`, `seam-guard` and `fixed-hosts`; and `cargo clippy -D warnings` on every touched target.

**Test lines added in this round:** about 700.

| File | Lines |
|---|---|
| `rule_09_key_use_off_worker.rs` | about 190 |
| `run_providers.rs` | about 105 |
| `accounts_local.rs` | +94 |
| `fallback.rs` | about 80 |
| `run_rows.rs` | +70 |
| `run_journal.rs` | +51 |
| `openai_compat.rs` | +46 |
| `run.rs` (am-engine) | +35 |
| `run_cli.rs` | +18 |

## Auto Run Result

**Status:** built, 2026-11-30. Security and money story; planned, tested, built and reviewed on Opus. The owner approved the plan: Q1–Q6 as recommended, thinking tokens count as output, Q2's words name 4.18, Q4's AD change landed first (#56), Q5 gets a backup test and the DR-223 row, and 2.6 builds before 2.11. Next comes the owner's live review (step C) on `qwen3.5:4b`, before the merge.

**Summary.**
- **Seat resolution** (`am_domain::routing`):
  - each seat resolves to Account › Model, or else the company `default_model`;
  - fallback chains, Recommended and EXPERIENCE's warnings;
  - role templates embedded.
- **Fallback:** `FallbackProvider` switches on an error, a timeout or a refusal, never on `Unsupported`, a cancel or `MaxTokens`. Its audit entry is `model.fallback_used`, in fixed words with no server text. `agentic run` calls only the seat's own model until 3.8.
- **Wiring:** `agentic run` and the gate are wired through `wired_providers` over am-net. A run's client holds `NoKeyInRuns`. Any step on an Account that needs a key is refused when the run is planned, in words naming epic 4 story 18. Each step's provider is built on the endpoint it was priced on, with the Accounts file's hash pinned and destinations journaled. The gate refuses a moved destination.
- **Thinking models (DR-221):**
  - reasoning deltas go into `ReasoningDelta`, never into the answer, journal, logs, audit or later prompts;
  - thinking tokens settle as output;
  - local `accounts test` gets 2,048 tokens and `--show-thinking` (on stderr, indented and escaped);
  - an empty answer fails in words. That doesn't apply after a tool call, or on document steps, which keep 3.21's Failure item.
- **Anthropic** keeps the larger of its two input counts.
- **Key use:** the Key-use check runs off the async worker, both in am-net and at plan time.
- **Migrations:**
  - user store v2→v3 adds audit indexes, with AD-7's backup first. This is one-way (DR-223).
  - project 0014 adds the run's Accounts pin and an append-only `run_accounts` table.
- **Reserved local Accounts** are stamped `keyed: false` (DR-193).

**Register:**
- Closed: DR-086, DR-092, DR-107, DR-185, DR-193 and DR-221.
- DR-205 moves to 4.18.
- Added: DR-224 to DR-230, plus DR-231 and DR-232 for 3.8 (must close): the per-link folder check, and per-attempt usage.

**Size:**
- Production code: about 2,440 lines added, 263 removed.
- Tests: about 6,900 lines.
- Fixtures: the owner's three thinking captures, trimmed.

**Tests:** written first, with red runs logged for the build and for round 2. `just check` is green: 1,954 passed, 8 skipped. No test opens a socket to 1234 or 11434.

**Review (Opus):**
- Round 1, correctness and adversarial security/money: no blocker. W1–W6 fixed.
- No round 3: round 2's fixes are targeted and tested, and the security review found nothing important open today.

### Live review and the leaked `</think>` fix (manager, 2026-12-01)

Step C on the owner's Ollama (qwen3.5:4b): steps 3–6 matched (step 5 gave the "not one of this Mac's Accounts" alternative; the 4.18 wording is added to DR-215 for a live check). Steps 1–2 did not: the reply was `one two three`, a literal `</think>`, then `one two three`. Raw curl showed Ollama itself leaks this in about 1 of 5 replies; the capture is `fixtures/http/ollama/chat_thinking_tag_leak.sse`.

Owner decision (2026-12-01): fix in 2.6 before the merge, tests first. Only when thinking is on (the stream carried reasoning) and the content holds `</think>`: the text before the first tag is thinking (kept out of the answer, the journal output and later prompts, still counted as output tokens); fail in words if nothing is left. OpenAI-compatible (and so Ollama) adapter only.

- Red run: 8 new tests (5 in `am-providers` `openai_compat`, 2 in `am-app` `run_thinking`, 2 in `accounts_local`; one is the thinking-off guard): 7 failed, the guard passed, before any src change.
- Fix: `openai_compat.rs` holds content after reasoning until the first `</think>` or the end of the stream; `accounts.rs` `after_reply` refuses an all-thinking reply in words (the engine's existing "thought … and gave no answer" covers runs). All 22 thinking tests pass. A side effect: a thinking model's answer reaches the event sink when the tag arrives or at the end of the stream, not word by word.
- Review (Opus, one pass): no blocker. Accepted as is: a thinking model's answer no longer streams word by word (the owner's "kept out of the answer" needs the hold); held text at a `length` stop or a cancel becomes text, but those turns already fail the run; content before any reasoning streams before a later tag (rare). Fixed: a doubled `//!` in the module docs.
- `just check`: 1,963 passed, 8 skipped.

### Ten live reruns and later-tag cleanup (manager, 2026-12-01)

Ten live reruns each of steps 1 and 2 on the first fix: 19 of 20 clean; step 2 run 6 ended its answer with a second, stray `</think>`, which the first-tag-only rule left in. Owner decision (2026-12-01): for thinking-enabled replies in the OpenAI-compatible (and so Ollama) adapter, also remove any further stray `</think>` and treat any `<think>…</think>` block in the answer as thinking; removed text still counts as output tokens; an empty answer after cleaning fails in words.

- Fixture: `fixtures/http/ollama/chat_thinking_tag_leak_twice.sse`, rebuilt from run 6's printed output (its raw stream was not kept; see the fixture note).
- Red run: 5 new or changed tests failed before the src change (run 6 in the adapter, `accounts test` and a run; the `<think>` block case; the split-tag test, now expecting later tags removed).
- Fix: once reasoning is seen, content is held to the end of the stream and cleaned (`split_thinking`). All 28 thinking tests pass.
- Review (Opus): no blocker. Fixed tests first (`think_tags_are_read_in_order`, red before the change): the tags are read left to right, so only a `</think>` before any `<think>` marks leaked thinking (a stray tag after a block no longer swallows the answer), thinking keeps its order, and an unclosed `<think>` runs to the end as thinking; the start is trimmed only when the held text starts the reply. Accepted: the run-6 fixture is rebuilt from printed output (its count is the adapter's own, 705 against the live 706).
