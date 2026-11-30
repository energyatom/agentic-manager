---
title: 'LM Studio and Ollama appear on their own'
type: feature
ticket: 4
created: '2026-11-25'
status: built
baseline_revision: '09f0414'
after: [2, 3, 12, 14]
route: full
route_source: auto
risk: high
review: quick
review_source: pinned
lenses_ran: [correctness, adversarial-security]
review_loop_iteration: 1
followup_review_recommended: false
context:
  - '{project-root}/docs/owner-standing-rules.md'
  - '{project-root}/docs/deferred-register.md'
  - '{project-root}/docs/spike-report.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/architecture-agentic-manager/architecture-agentic-manager.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-accounts-model-routing/epic-accounts-model-routing.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-accounts-model-routing/tickets/story-egress-client-blocks-everything-unlisted-plan.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-accounts-model-routing/tickets/story-openai-and-compatible-accounts-plan.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-accounts-model-routing/tickets/story-keyless-accounts-on-this-mac-plan.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/ux-agentic-manager/EXPERIENCE.md'
warnings:
  - 'Security story (egress to loopback): no test or code is written until the owner answers Q1-Q5.'
  - 'hitl = true: the owner installs and runs LM Studio and Ollama, captures their answers before the tests (Q5) and checks the live result at review.'
  - 'Builds on 2.5 (Keys never leave the keychain). The baseline is set once 2.5 merges.'
deferred: []
---

<intent-contract>

## Intent

**Story:** 2.4, epic 2 entry `id = 4`, "LM Studio and Ollama appear on their own" (`covers = ["R2"]`, `after = [2, 3, 12, 14]`, all four built). R2 (arch AD-31): `local-lmstudio` (127.0.0.1:1234) and `local-ollama` (127.0.0.1:11434) are always resolvable Accounts badged On this Mac; discovery only toggles their health and lists their models with each loaded context window; no other address is probed, and config validates with both servers off.

**Why `hitl = true`:** the ticket's owner step is "confirm on the owner's Mac with both servers running". Fixtures cannot prove what real servers answer. DR-007 records that Ollama's loaded-context field (`/api/ps` `context_length`) was read from its docs and source only, never live: Ollama was not installed for the spike. The LM Studio model-id field is not written down in the spike report either.

**This is a security stop.** The story adds network requests (to loopback) to a command that sends none today (`agentic accounts list`), and opens `agentic accounts test` to the reserved Accounts. The plan is a draft. Nothing is written (tests or code) until the owner answers Q1–Q5 under Design Notes, "Owner questions (security)". The Approach is the planner's recommendation, pending those answers.

**Baseline:** main is `79244c6` (2.10, keyless Accounts, #50). Story 2.5 is planned in parallel and builds first, so the baseline is set to main once 2.5 merges. `79244c6` is not in this checkout, so line numbers below are on `story/2-10` (`f630d1c`), the tree #50 merged. They will move with 2.5 (see "Overlap with 2.5").

**Problem (the code as it stands):**
- **`list` never shows the local Accounts.** `list` (`crates/am-app/src/accounts.rs` L1311-L1441) prints only the user Accounts file. The reserved ids appear only in the empty-list hint (L1320-L1326: "… local-lmstudio and local-ollama are always available"). It shows no health, models or context window.
- **`list` sends nothing.** It is sync and builds no egress client. 2.3's test pins that: `crates/am-app/tests/accounts_cli.rs` L2676, `assert!(kit.egress.requests().is_empty(), "list calls nothing")`.
- **`test` refuses the reserved Accounts.** L1534-L1539: "'{id}' is a local Account with no key; `agentic accounts test` calls the cloud Accounts on this Mac".
- **No discovery code exists.** am-providers holds `anthropic` and `openai_compat` only (`crates/am-providers/src/lib.rs`). The Structural Seed puts "local discovery" there. The only probe in the binary is the spike's `agentic spike local-context` (`crates/am-app/src/main.rs` L619-L644). It prints LM Studio's raw body, unparsed and unescaped.
- **No discovery fixtures.** `fixtures/http/` holds SSE recordings for `anthropic`, `openai` and `openai_compat` only.
- **`test`'s error words keep raw newlines** (DR-194, target 2.8): `printable` (L1696-L1700) escapes control characters but not `\n`. A process on a stopped server's port can therefore add forged `agentic:` lines to the one-line refusal. Opening `test` to the reserved ports widens where that applies (Q4).

**What already holds, and stays:**
- **The reserved endpoints are defined once:** `crates/am-domain/src/net.rs` L97-L118 (`LOCAL_LMSTUDIO`, `LOCAL_OLLAMA`, `reserved_local_account`).
- **am-net's loopback exception** (`crates/am-net/src/lib.rs`):
  - a reserved Account reaches only `127.0.0.1` at its own port, with no DNS lookup (`check_caller` L375, `pinned` L459);
  - its port is refused to every other caller (L483-L494);
  - the app's own ports are refused to every Account (L477-L481);
  - any credential on a reserved request is refused before any Keychain read (`credential_is_callers` L600);
  - a redirect is followed only for GET, at most 3, each re-checked by the same pinned rule (L896-L944).

  `crates/am-e2e/tests/trust/rule_09_callers.rs` proves these (L324, L343, L482, L686).
- **The directory:** `crates/am-app/src/egress.rs` answers the reserved Accounts always, without the key-use check (L139-L163, AD-15: "only AD-31's reserved local Accounts skip it"). `LocalAccountsOnly` (L233-L247) answers nothing else.
- **The adapter:** `OpenAiCompatProvider::lm_studio` and `::ollama` (`crates/am-providers/src/openai_compat.rs` L66-L84) build `http://127.0.0.1:<port>/v1` with no credential.
- **Reserved ids stay reserved:**
  - `add`, `remove` and `change` refuse them (`accounts.rs` L743, L1109; `accounts/change.rs` L170);
  - `add` refuses any Account at port 1234 or 11434 (L691-L716, 2.10);
  - the user file may not hold them (`crates/am-config/src/user_accounts.rs` L179).
- **Validate never probes.** The reserved ids always resolve in a project (`crates/am-config/src/refs.rs` L478, L561), and `agentic validate` builds no egress client.
- **Pricing:** 3.7's `prices.rs` L56 prices a reserved Account as local (0). DR-185 (to 2.6) is untouched.
- **Tests never reach a real server.** Every `agentic accounts` harness passes `FakeEgress` or `NetEgress::with_seams`.

**Approach (recommended; each point names its owner question):**
- **Discovery (Q1, Q4):** a new `am_providers::local` module, over the `EgressClient` port:
  - LM Studio: one `GET http://127.0.0.1:1234/api/v1/models`. It reads each model's id, each loaded instance's `config.context_length` and the model's `max_context_length` (AD-31, spike report).
  - Ollama: `GET http://127.0.0.1:11434/api/tags` (pulled models), then `GET http://127.0.0.1:11434/api/ps` (loaded models and `context_length`, AD-31's running-model endpoint).
  - Every request goes as `Caller::Account` of its reserved id, with no credential, body, query or caller header.
  - Each response is bounded in time and size, and parsed as untrusted text.

  The result is a value type in `am_domain::local`: healthy with its models, or unhealthy with the reason in words. Nothing is stored.
- **`list` (Q2):** the two local rows come first, then today's rows, unchanged.
  - Each local row: badged `On this Mac`, `healthy` or `unhealthy` (the ticket's words), its models, and each loaded context window.
  - Both servers are probed at once, through a client whose directory answers only the reserved Accounts.
  - Blocks are printed, not audited: `list` opens no store, as `test` does (epic 2 Notes, "Blocked calls from `agentic accounts test`").
  - The exit code is 0 whatever the local health.
- **`test` (Q3):** `agentic accounts test local-lmstudio|local-ollama [--model M]` streams one reply through the compatible adapter, with no credential and no Keychain call.
  - Without `--model`, that server's discovery picks its one loaded model, or names the models found.
  - A stopped server reads as 2.10's "local model server … not answering" words.
- **Escaping (Q4):** every value a local port sends is escaped before it reaches the terminal, newlines included. This closes DR-194 for `test` (keyless and reserved alike).
- **Nothing else moves:**
  - am-net's rules;
  - the reserved ids and ports;
  - the key-use check;
  - `prices.rs`;
  - `agentic run` (2.6);
  - capability chips (2.7);
  - setting the window on calls and overflow (3.10);
  - `serve`, `validate`, `status`, `gate`.

## Boundaries & Constraints

**Always:**
- **Only three requests, only on the owner's command.** Discovery sends at most `GET 127.0.0.1:1234/api/v1/models`, `GET 127.0.0.1:11434/api/tags` and `GET 127.0.0.1:11434/api/ps`, from `agentic accounts list` or a reserved `test` without `--model` (Q1, Q2).
- **Through am-net, as the reserved Account.** `Caller::Account { account: local-lmstudio | local-ollama }`, over a directory answering only those two plus the app's own ports (refused). The pinned rule, the own-port rule and the redirect re-check are am-net's, unchanged.
- **Untrusted answers.** Whatever a local port sends is untrusted text:
  - read with a time limit and a size cap;
  - ids accepted only when printable and short;
  - context values only in range;
  - escaped before display;
  - never written to a file, the user store, History, audit, a journal or a prompt (Q4).
- **No Keychain call for a reserved Account** on any path (`list`, `test`, discovery), proven by a store that records every call.
- **`list` exits 0** with both servers up, down or answering oddly. A refusal of the user-file part keeps today's exit code.
- **Tests first:** every test in the Tests-first list is written and seen red, with its failure logged, before any `src/` change. Guards that are green today are named as guards.
- **No network and no real server in tests:** `FakeEgress`, `NetEgress::with_seams` over am-e2e's scripted resolver and transport, and fixtures under `fixtures/http/lmstudio/` and `fixtures/http/ollama/`. No test builds `NetEgress::new` or opens a socket to 1234 or 11434: on the owner's Mac LM Studio may be listening there while `just check` runs.
- **One squash commit.** Stop and report if the code nears about 4,000 lines (owner, 2026-11-24).

**Never:**
- **No other address is probed** (R2):
  - not `[::1]`, `localhost`, another `127/8` address, a LAN address or mDNS;
  - not another port, such as an LM Studio moved to 1235;
  - not an owner-added keyed or keyless loopback Account, or any remote Account.
- **No background discovery** (Q2): no timer, and no probe at `serve` start, in `run`, `validate`, `status`, `gate` or Doctor.
- **No change of server state.** No POST to a local server's load, unload, pull or download endpoints. Discovery never loads a model; only a `test` call can, as any call does.
- **No credential, cookie, body or query on a discovery request.** No `secret_ref`, Keychain entry or user-store record for a reserved Account.
- **No change to:**
  - `crates/am-net`;
  - `crates/am-config`;
  - `crates/am-app/src/key_use.rs`;
  - `crates/am-app/src/prices.rs`;
  - the reserved ids or ports;
  - `agentic run`'s providers (2.6);
  - the capabilities file (2.7);
  - any AD, ticket or register row. Register rows are added at triage only.
- **No reading of LM Studio's own `capabilities` claims** (vision, tool use) as chips: AD-31's chips come from the shipped file (story 2.7).
- **No new crate or dependency.** am-providers already has `serde_json` and tokio's `time`.
- **No department vocabulary, and no download host** (`lmstudio.ai`, `ollama.com`) in `crates/`.

## I/O & Edge-Case Matrix

- **Addresses:** `LMS` is `127.0.0.1:1234`, `OLL` is `127.0.0.1:11434`.
- **Fixtures** (from the owner's capture, Q5) are named after the hitl capture:
  - `lmstudio/models-loaded.json`: two chat models, one loaded at 32768, and one embedding model;
  - `lmstudio/models-none-loaded.json`;
  - `ollama/tags.json` (two models) and `ollama/tags-empty.json`;
  - `ollama/ps-loaded.json` (one model, its `context_length`) and `ollama/ps-empty.json`.
- **"Recording store"** is a `SecretStore` that records every call.
- **"Nothing kept"** means the user file, `user.db`, every runtime folder and the Keychain are byte-identical, and no History, audit or journal entry was written.

| # | Scenario | Input / State | Expected Output / Behavior | Error Handling |
|---|----------|--------------|---------------------------|----------------|
| 1 | Both running (ticket) | `list`. LMS answers `models-loaded`; OLL answers `tags` and `ps-loaded`. The user list holds a keyed cloud Account and a keyless `127.0.0.1:8080` Account | Local rows first. `local-lmstudio  LM Studio  127.0.0.1:1234  On this Mac · healthy`, then one indented line per chat model: its id and `loaded · context 32768` (with its ceiling when given) or `not loaded`; the embedding model counted apart. `local-ollama  Ollama  127.0.0.1:11434  On this Mac · healthy`, each pulled model, the loaded one with `loaded · context <n>`. Then the user's Accounts exactly as today. Exit 0. Nothing kept. | — |
| 2 | Both stopped (ticket) | Both ports refuse the connection | Each local row reads `On this Mac · unhealthy: not answering (connection refused)` and says what to start (LM Studio's server on port 1234; Ollama). User rows as today. Exit 0. | Worded; not an error exit |
| 3 | Validate, both stopped (ticket) | `agentic validate` on a project whose seats name both reserved Accounts | Passes; the command builds no egress client and sends nothing. *(guard, green today)* | — |
| 4 | LM Studio, no model loaded | `models-none-loaded` | `healthy`, and "LM Studio is running, but no model is loaded. Load one in LM Studio, then run `agentic accounts list` again" (EXPERIENCE.md *Local server: no model loaded*, Check again read as the command). Each downloaded model listed `not loaded`. | — |
| 5 | Ollama, nothing loaded or nothing pulled | `tags` with `ps-empty`; `tags-empty` | Each pulled model `not loaded` (Ollama loads a model on its first call). With none pulled: "Ollama is running, but no model is pulled. Run `ollama pull <model>`, then run `agentic accounts list` again"; `/api/ps` is then not sent. | — |
| 6 | Only the two addresses (ticket) | Rows 1, 2, 4 and 5 on a real `NetEgress` over the scripted resolver and transport; the user list as in row 1 plus an `https` compatible Account | Hops only `GET LMS /api/v1/models`, `GET OLL /api/tags` and `GET OLL /api/ps`, and `/api/ps` only after `/api/tags` answered. No other address, port, path, `[::1]`, `localhost` or LAN address; zero DNS lookups; no credential header or body on any hop, and no query that discovery adds (review round 2, V8: am-net follows a same-endpoint GET redirect, at most 3, carrying a query the server's redirect names); the recording store sees no call. | — |
| 7 | Something else answers (Q4) | 404 (an LM Studio without `/api/v1/models`), 401 or 403, 200 with HTML, JSON of another shape | `unhealthy: something answers on 127.0.0.1:1234, but not as LM Studio's model list (HTTP 404)`. For 401 or 403, it adds that the local Accounts send no credential. Nothing of the body is shown. | Worded |
| 8 | Squatter limits (Q4) | A head that never comes; a body that never ends; a body over 1 MiB; 150 models; ids with control characters, newlines or over 200 characters; contexts 0, negative, 10^12 or a string | Given up at 3 s (`not answering within 3 s`). Cut at 1 MiB (`unhealthy: its answer is over 1 MiB`). 100 models shown, then `and 50 more`. Bad ids dropped and counted. Bad contexts read `context not reported`. No raw control character or newline from the server reaches the terminal. Nothing kept. | Worded |
| 9 | The app's own port | A running `agentic serve` records port 1234 | `local-lmstudio … unhealthy: the app's own server is listening on port 1234`. No hop to 1234. The block is printed with the note that `list` opens no store, as `test` does. Ollama is probed as usual. | Refused by am-net, printed |
| 10 | Redirect | LMS answers 302 to `http://127.0.0.1:9999/` or `https://elsewhere.example/` | Refused by am-net's pinned rule; `unhealthy`, naming the block. No hop off LMS. *(am-net's rule, proved for discovery)* | Refused, printed |
| 11 | No user Accounts | An empty user list | The two local rows, then today's "no Accounts on this Mac yet; add one …" sentence. Exit 0. | — |
| 12 | User file unreadable | The user file is not YAML, or the app data dir is not owner-only | The two local rows, then today's refusal in its words, with its exit code. | Worded refusal |
| 13 | Test, reserved (Q3) | `test local-lmstudio --model google/gemma-4-e4b`; LMS streams `openai_compat/c1_count_stream.sse` | One `POST LMS /v1/chat/completions`: no credential header, no lookup, zero store calls, no key-use check. The reply is streamed, then `answered from http://127.0.0.1:1234/v1 (model …); it is a local Account, so no credential was sent`. The same for `local-ollama` at OLL. Runs from any stdin. | — |
| 14 | Test, reserved, server stopped (Q3) | The connection is refused | 2.10's Q1 words: the local model server of `local-lmstudio` at 127.0.0.1:1234 is not answering; start LM Studio's server on this Mac. None of the words key, Keychain, cloud or credential. Exit 1. | Worded refusal |
| 15 | Test, reserved, no `--model` (Q2, Q3) | Exactly one loaded model; none; several; the server stopped | That server's discovery runs first, and nothing else. One loaded: it is used and named. None or several: refused, naming the models found (escaped) and `--model`; no chat call is sent. Stopped: row 14's words. | Worded refusal |
| 16 | Reserved ids stay reserved | `add`, `change` or `remove` of either id; `add` at port 1234 or 11434 | Refused as today. *(guard)* | Worded refusal |
| 17 | No credential on a reserved request | A request for `local-lmstudio` carrying an `AuthRef`, with a canary under that id in the store | Refused before any store call, audited `egress.blocked`. *(guard: `rule_09_callers`; DR-193's word change stays with 2.6)* | Refused, audited |
| 18 | Nothing discovered is kept | Rows 1, 4 and 8 | Nothing kept, and no discovered value appears in any file or store. | — |
| 19 | One-line errors from `test` (Q4, DR-194) | A server answering an error body, an error event or a connection cause holding `\n` and a forged `agentic:` line, for a reserved or a keyless Account | One refusal line, with the `\n` written as `\u{000A}`. Exit 1. | Worded refusal |
| 20 | Unchanged paths | `agentic run`, `serve`, `status`, `gate`; 3.7's pricing | None of them sends a request to 1234 or 11434. A step on a reserved Account still prices local (0). *(existing tests)* | — |

</intent-contract>

## Code Map

Line numbers are on `story/2-10` (`f630d1c`) and move with 2.5.

- **`crates/am-domain`:**
  - `src/local.rs` (new): plain value types, no trait, no IO.
    - `LocalHealth`: `Healthy { models, more, dropped }` or `Unhealthy { why }`.
    - `LocalModel { id, kind, loaded_contexts: Vec<u32>, max_context: Option<u32> }`.

    Epic 5's DTOs (am-api depends on am-domain only) and 3.10's engine can carry them later without a move.
  - `src/lib.rs`: `pub mod local;` and its re-exports.
- **`crates/am-providers`:**
  - `src/local.rs` (new):
    - `discover(egress, account, limits) -> LocalHealth`, by reserved id;
    - the three path constants;
    - `Limits { per_request: 3 s, max_body: 1 MiB, max_models: 100, max_id: 200 }`, with `Default`;
    - a capped chunk read: am-net's `read_all` has no cap below the client's 64 MB;
    - `parse_lm_studio` and `parse_ollama` (pure, over `serde_json::Value`, unknown fields ignored);
    - the words of each unhealthy reason.
  - `src/lib.rs`: `pub mod local;`.
  - `src/openai_compat.rs` L66-L84 `lm_studio()` and `ollama()`: reused, unchanged.
- **`crates/am-app`:**
  - `src/egress.rs` L233-L247:
    - `LocalAccountsOnly` becomes `LocalAccountsOnly { own_ports }`, with `for_this_mac(places)` taking `ProjectDirectory::for_accounts(places).own_ports()`;
    - `own_ports()` is implemented, so the reserved Accounts are refused on an app port before any hop (row 9);
    - the module doc names discovery.
  - `src/accounts.rs`:
    - **dispatch** (L324): `Command::List => list(&ctx, out).await`.
    - **`list`** (L1311-L1441) becomes `async`:
      - it builds one client through `ctx.egress` over `LocalAccountsOnly::for_this_mac`, with a `Blocks` sink;
      - it runs both discoveries with `tokio::join!`;
      - it prints the two local rows (a new `local_rows` formatter: badge, `healthy`/`unhealthy`, model lines, counts, the EXPERIENCE sentences), then the existing body unchanged;
      - the empty-list sentence (L1320-L1326) drops its "(… are always available)" clause, since the rows now show them.
    - **`test`** (L1528-L1694): the reserved refusal (L1534-L1539) is replaced by a reserved branch, before `checked`:
      - no key-use check and no Keychain loop;
      - `--model`, or the one loaded model from `discover` (row 15);
      - `OpenAiCompatProvider::lm_studio` or `::ollama` over a `LocalAccountsOnly::for_this_mac` client, with no `with_auth`;
      - the answered line (L1669) says "it is a local Account, so no credential was sent";
      - the not-answering arm (L1676-L1684) covers reserved Accounts too, naming the server.
    - **`printable`** (L1696-L1700): `\n` is escaped in the error paths only (the error body, the error event, the Q1 cause and the blocks' words). The streamed reply keeps raw newlines (DR-194, row 19).
    - **`USAGE`** (L115) and the module doc (L57-L69): `list` shows the two local Accounts with their health; `test` takes them.
  - `src/main.rs` L619-L644 (`spike local-context`): passes `LocalAccountsOnly::for_this_mac` (or no ports). Its behaviour is otherwise unchanged.
- **`fixtures/http/lmstudio/`, `fixtures/http/ollama/`** (new): the trimmed captures (Q5). Only the fields read, the model ids and the counts; no file path or user name.
- **`crates/am-e2e`:** `tests/trust/rule_09_local_discovery.rs` (new), and its `[[test]]` target in `Cargo.toml` (`trust_targets.rs` requires one).
- **Existing tests that change (supersession, mechanical):**
  - `crates/am-app/tests/accounts_cli.rs` L2676 ("list calls nothing") becomes "list sends only the local discovery GETs". This ticket replaces 2.3's offline `list`.
  - Any test asserting the empty-list sentence's parenthesis, or `list`'s whole output or line count. With `FakeEgress` unrouted, the local rows read `unhealthy` (blocked: no route). Each is named in the red run. Tests that find a row by id are unaffected.
- **Not touched:** `crates/am-net`, `crates/am-config`, `crates/am-app/src/key_use.rs`, `crates/am-app/src/prices.rs`, `crates/am-app/src/run.rs`, `docs/config-schema.md`.

## Tasks & Acceptance

**Execution:**
- [ ] **Before the build:**
  - the owner answers Q1–Q5, recorded verbatim under Design Notes;
  - 2.5 merged, and this plan's baseline set to that main, with line numbers refreshed;
  - the plan committed on `story/2-4`;
  - the owner's capture in hand (Q5(a)), per "What the owner must do (hitl)", step A;
  - any AD or ticket change the answers need (Q1's AD-31 sentence if the owner wants it; Q2(c), Q4(b) or Q4(c) if chosen) made by the architect or Sofia first.
- [ ] **Tests first (no `src/` change):**
  - the trimmed fixtures;
  - the Tests-first list;
  - the `[[test]]` target;
  - the superseded 2.3 assertion.

  Log the red run with each test's failure.
- [ ] **am-domain:** `local.rs` value types.
- [ ] **am-providers:** `local.rs` discovery, parsers, limits and words.
- [ ] **am-app:**
  - `egress.rs` `LocalAccountsOnly::for_this_mac`;
  - `list` (async, local rows);
  - `test`'s reserved branch;
  - `printable` for the error paths (DR-194);
  - usage and module doc;
  - the `main.rs` call site.
- [ ] **Owner check at review** (hitl, step C). The build records the live rows and `ollama --version` in Implementation Notes.
- [ ] **Register (at triage):**
  - close DR-007 (on the owner's live read) and DR-194 (if Q4(a));
  - add the rows under "Deferred".
- [ ] **Size:** one squash commit. If the code nears about 4,000 lines, stop and report.

**Acceptance Criteria:**
- Given each matrix row, when its test runs, then the hops, Keychain calls, files, store, words and exit code match the row.
- Given the ticket's verify:
  - with LM Studio and Ollama running, `agentic accounts list` shows both healthy, badged On this Mac, with their models and loaded context windows (on the captured fixtures in CI; on the owner's Mac at review);
  - with both stopped they show unhealthy and `agentic validate` still passes;
  - a test proves only 127.0.0.1:1234 and :11434 were contacted (row 6, on the wire).
- Given the owner's Mac at review, the live `list` shows both healthy with a loaded context each, both unhealthy once stopped, and `ollama --version` is recorded (DR-007).
- Given the workspace, when `just check` runs, then it is green, with `rule_09_*` and the golden so-far run included. Merge only with both CI jobs green after review triage.

## Plan Change Log

- 2026-11-25, planner: draft for the owner's security stop. No tests or code until Q1–Q5 are answered and 2.5 has merged.
  - Risk stays `medium`, as the ticket says. The manager may run it at `high`, as for 2.10, since it touches egress. The ticket is not edited.
  - Read from `story/2-10` (`f630d1c`), because `79244c6` is not fetched in this checkout.
- 2026-11-25, owner: approved with the recommended answers; builds after 2.5; the curl captures are sent when ready.
- 2026-11-29, owner: no LM Studio, so its fixtures come from the documented API, with a register row for the real capture and review (4.13). Ollama is captured for real with `qwen3.5:4b`. Baseline `119078e` (after 2.5 merged).
- 2026-11-29, manager: rebased onto main `09f0414` (#54), and the baseline set to it.

## Design Notes

### Owner answers (2026-11-25)

**Owner, verbatim:** "Approve 2.5 and 2.4 with the recommended answers. Winston records the Q1 redaction-location note first, in a small docs-only PR. Log Q7 (delete the spike Keychain entry before release) and Q8 (best-effort wiping) in the register. Build 2.5 on Opus now; I'll do its review steps when CI is green. Send me the six curl commands for 2.4 when you're ready for them. Short reports only."

**How the plan takes them:**
- **Q1–Q5:** the recommended answers.
- **Order:** this story builds after 2.5 merges.
- **Fixtures:** the manager sends the owner the six `curl` capture commands when the fixtures are needed, before this story's tests.
- **Model:** a security story (loopback egress), so its tests, build and reviews run on Opus.

### Owner change (2026-11-29)

**Owner, verbatim:** "I don't have LM Studio. Ollama is running with qwen3.5:4b loaded (not llama3.2:3b); use that. Do 2.4 with real Ollama captures now. For LM Studio, use fixtures built from its documented API, and add a register item: real LM Studio capture and review, must close before v0.1 (4.13). Give me the Ollama capture commands as one paste-ready script that saves into ~/AM-local-capture, including any no-model-loaded step with a clear pause. GET requests only, no keys. Short reports only."

**How the plan takes it:**
- **Ollama:** the real captures come from the owner's Ollama with `qwen3.5:4b`, saved in `~/AM-local-capture` by the owner's script (GET requests only, no keys):
  - `GET /api/version`;
  - `GET /api/tags`;
  - `GET /api/ps`, once with the model loaded and once after the owner unloads it at the script's pause.
  `qwen3.5:4b` replaces `llama3.2:3b` everywhere in this plan.
- **Reasoning models:** `qwen3.5:4b` may be a reasoning model, so a `test` answer may come back empty (spike finding 8). The review records what it shows, and an empty answer is not a failure of this story.
- **LM Studio:** the fixtures are built from LM Studio's documented `GET /api/v1/models` response. The spike read it on 2026-11-20; see `docs/spike-report.md`. Each fixture file is marked "built from the documented API, not captured". The owner's LM Studio review steps (step C, LM Studio parts) move to a register row, a real LM Studio capture and review that must close before the v0.1 gate (4.13).
- **Review (step C):** Ollama only.
- **Risk:** set to `high`, as for 2.10, because the story touches loopback egress.

### Owner questions (security)

Each question gives the options, the planner's pick and why. Anything that would change an AD or a ticket, or add a dependency, is marked **owner decision**. The planner decided none of them. Under the picks, no AD, ticket or dependency changes; Q1 flags one AD-31 sentence the architect may want to add.

**Q1. What discovery sends, and where.**
- (a) **Three fixed GET requests, nothing else.**
  - LM Studio: `GET http://127.0.0.1:1234/api/v1/models`.
  - Ollama: `GET http://127.0.0.1:11434/api/tags` (pulled models), then `GET http://127.0.0.1:11434/api/ps` (loaded models and `context_length`). The second is sent only when the first answered.

  Each goes as `Caller::Account` of its reserved id, with no credential, body, query or caller header, through am-net (pinned to 127.0.0.1 and the port, no DNS). The paths are constants in am-providers.
- (b) (a), plus LM Studio's older `GET /api/v0/models` when `/api/v1/models` answers 404, for LM Studio versions before `/api/v1`. One more fixed path.
- (c) The OpenAI-compatible `GET /v1/models` on both servers for the list, and the native endpoints only for the context. More requests, and `/v1/models` carries no context window.
- **Pick: (a).**
  - It is AD-31's two named sources ("LM Studio `GET /api/v1/models` … Ollama via its running-model endpoint"), plus Ollama's own list.
  - `/api/ps` alone shows only loaded models, while the ticket's "lists their models" and EXPERIENCE's "no model is pulled" state need the pulled list.
  - An LM Studio without `/api/v1/models` reads "answers, but not as LM Studio's model list (HTTP 404)".
  - (b) is cheap if the owner's LM Studio turns out older; step C shows it.
- **Flag:** AD-31 names Ollama's running-model endpoint for the context window only. `/api/tags` is a listing on the same address, so the planner reads no AD change. The owner may still ask the architect to name it in AD-31's sentence.

**Q2. When discovery runs.**
- (a) **Only on the owner's command:**
  - each `agentic accounts list` (both servers, at once);
  - `agentic accounts test local-lmstudio|local-ollama` without `--model` (that server only).

  No timer, and no probe at `serve` start or in `run`, `validate`, `status`, `gate` or Doctor in this story. Epic 5's cards (Check again), 3.10 (the window on calls) and 3.26 (the smoke test) call the same function under their own tickets.
- (b) Also at `agentic serve` start and on a timer (for example each minute), to keep a health flag for the UI.
- (c) A separate command (`agentic accounts discover`), with `list` staying offline. **Owner decision:** a ticket change, since the verify names `list`.
- **Pick: (a).**
  - It is what the ticket's verify needs.
  - Nothing polls the owner's ports with no owner action behind it.
  - (b) has no reader before epic 5.
- **Note:** `list` was offline until now. From this story it sends up to three loopback GETs, and 2.3's "list calls nothing" assertion is superseded.

**Q3. `agentic accounts test` on the reserved Accounts.**
- (a) **Allow it:**
  - one streamed chat call through the compatible adapter (`OpenAiCompatProvider::lm_studio` or `::ollama`): `POST http://127.0.0.1:<port>/v1/chat/completions` with the fixed test prompt;
  - no credential, no Keychain call and no key-use check (AD-15: the reserved Accounts skip it);
  - from any stdin, as `test` is today;
  - `--model` optional: Q2's single discovery picks the one loaded model, or names the models found;
  - the not-answering words are 2.10's Q1 words.

  Today's refusal goes.
- (b) Keep refusing it. The reserved Accounts are listed only, and the first call to them is 2.6's run path.
- **Pick: (a).**
  - The ticket's description says "calls go through the compatible adapter and the egress loopback exception".
  - Without it, no command calls them before 2.6.
  - The owner's review step needs a call: Ollama loads a model on its first call.
  - It sends only the fixed prompt to a pinned loopback port.

**Q4. What discovery trusts, and the port-squatter residual.**
- **Facts:**
  - While LM Studio or Ollama is stopped, any process on this Mac (another macOS user's too) can listen on 127.0.0.1:1234 or :11434.
  - It then receives discovery's GETs (no credential, no body) and the prompts of later calls (`test` now, runs from 2.6). It can answer discovery with any model list, or stall.
  - DR-187 already names this residual for the reserved Accounts; this story adds discovery's side of it.
  - DR-194 (raw `\n` in `test`'s error words, target 2.8) lets such a process forge `agentic:` lines.
- (a) **Bound, escape and keep nothing; accept the residual.**
  - **Bounds:** at most 3 s for each whole response, and a 1 MiB body. At most 100 models shown per server, the rest counted. Ids must be printable and at most 200 characters; others are dropped and counted. Context values must be between 1 and 16,777,216; others read "not reported".
  - **Escaping:** every value is escaped before the terminal, as `test` escapes a reply, with newlines escaped in every error path. This closes DR-194 here: about 10 lines, keyless Accounts included.
  - **Nothing kept:** nothing discovered is stored, audited, written to config or put in a prompt.
  - **Odd answers:** an answer that does not parse reads "something answers … but not as LM Studio".
  - **Register:** an accepted-risk row at triage.
- (b) (a), plus a check before each probe and call that the process listening on the port belongs to this macOS user, and optionally that it is LM Studio or Ollama by path.
  - It needs a macOS-only API behind a new port in an OS adapter (AD-47), new code in am-app and an AD-12/AD-31 amendment (**owner decision**).
  - It stops other users' processes only: a same-user squatter passes it (AD-13's same-user rule).
- (c) The owner confirms each reserved Account once before its first call, as for an added Account. **Owner decision:** it is against AD-31 ("always resolvable") and RULE-20's no-touch first run.
- **Pick: (a).** (b) narrows the residual only to other users' processes, at the cost of an OS adapter and an AD change. Offer it for v1.x through the register. Folding DR-194 in is recommended because Q3 opens `test` to exactly the ports a squatter would take. If the owner prefers, DR-194 stays with 2.8 and row 19 moves there.

**Q5. Recorded fixtures from the owner's servers: accuracy, and what goes into a repository that will be published.**
- (a) **Capture before the tests.**
  - The owner saves the three responses from their own LM Studio and Ollama, in the states named in step A. The commands are in "What the owner must do (hitl)".
  - The build trims each file to the fields read, the model ids and the counts, removes anything personal (a file path, a user name), and commits them under `fixtures/http/lmstudio/` and `fixtures/http/ollama/`.
  - The owner checks the committed files at review. The owner may rename the model ids in them; the parser does not care.
- (b) **Hand-write them** from the providers' documentation and the spike's notes, as the spike did (DR-006), and rely on the owner's live check at review.
- **Pick: (a).**
  - DR-007 says Ollama's field was never seen live.
  - The spike report does not name LM Studio's model-id field.
  - A real capture is the cheapest way to make the red tests test the real shape.
  - The cost is about 10 minutes, and the model names the owner downloaded become public with the repository unless renamed.

### Design decisions within the ADs (planner, under the standing rules)

- **Where the code lives:**
  - value types in `am_domain::local` (no trait, no IO);
  - the probe and parsers in `am_providers::local`, the Structural Seed's "local discovery";
  - am-app formats.

  No new port trait: AD-5 lists the ports, and this is a function over `EgressClient`, as the adapters are.
- **The discovery client:** `LocalAccountsOnly` gains the app's own ports. The client built for discovery and a reserved `test` can reach nothing but the two reserved endpoints, and refuses them on an app port before any hop. The spike's call site keeps working.
- **Order and concurrency:**
  - both servers at once (`tokio::join!`);
  - Ollama's two GETs one after the other, the second only when the first answered;
  - the local rows printed before the user-file part, so they show even when that part refuses.
- **Limits:** a struct with defaults (Q4). am-providers tests pass short limits, while am-app uses the defaults, so `AccountsContext` is unchanged. am-app tests reach "not answering" through a refused connection, never a timer.
- **Words:**
  - `healthy` and `unhealthy` literally (the ticket's verify);
  - `On this Mac` (EXPERIENCE.md *Account card*);
  - EXPERIENCE's no-model sentences, with "Check again" read as "run `agentic accounts list` again";
  - the provider column `LM Studio` or `Ollama`;
  - model lines indented under their Account;
  - no download host named (CI denylist).
- **LM Studio entry types:** embedding models are counted apart ("and 1 embedding model, not used for chat"). The type field and its values are confirmed against the capture.
- **Several loaded instances** of one LM Studio model read `loaded twice · contexts 32768 and 8192`.
- **Blocks:** printed, not audited. `list` opens no store, as decided for `test` (epic 2 Notes).
- **Not stored:** discovery is live for each command. No cache, no `--json`.
- **`agentic spike local-context` stays** (out of scope). `list` supersedes it, and 2.8's sweep may retire it (Deferred).
- **DR-193 stays with 2.6.** Setting the reserved stamps to `keyed: false` changes no behaviour: am-net's `credential_is_callers` refuses any credential on a reserved request first, so only the refusal words would differ. It would touch am-net's key path, which 2.5 is changing.
- **Test files:**
  - `crates/am-providers/tests/local_discovery.rs` on `FakeEgress`;
  - `crates/am-app/tests/accounts_local.rs` on 2.10's harness (FakeTerminal, a recording store, am-e2e's `net_rig` through `#[path]`), keeping the large `accounts_cli.rs` untouched but for one assertion;
  - the trust test in am-e2e.

### Conflicts and readings found

1. **AD-31 against the ticket, the list.** AD-31 names Ollama's running-model endpoint for the context; the ticket says "lists their models". `/api/tags` is added on the same address (Q1).
2. **2.3's test "list calls nothing"** (`accounts_cli.rs` L2676) is superseded by this ticket's verify, which needs `list` to probe (Q2).
3. **`test`'s reserved refusal** (L1537) against the ticket's "calls go through the compatible adapter" (Q3).
4. **"Healthy" against EXPERIENCE's amber "no model loaded".** The planner reads a server that answers as healthy, with the no-model sentence beside it (rows 4 and 5). EXPERIENCE calls it "never an error".
5. **The ticket's "and `agentic validate` still passes"** is true today: validate never probes. It stays as a guard (row 3).
6. **The ticket says "Epic 3 sets the window on calls".** AD-31's "set explicitly on the call, and a mismatch warns" is 3.10's. Nothing here sets a window.
7. **DR-187** says the reserved Accounts share the keyless residual; this story adds discovery's side of it (Q4).
8. **The zero-key golden run (12.16, RULE-20)** stands in for LM Studio with a loopback fixture. Nothing here adds a key or an Account, or changes the run path, so it stays green. 12.16 must use seams too, never a real socket on 1234.

### Overlap with 2.5 ("Keys never leave the keychain"), which builds first

- **`crates/am-app/src/accounts.rs`, `list` and `test`.** 2.5 may change how `list` shows a masked key (AD-17 allows "a masked display of at most its last four characters") and how `test` reads a key (DR-087). This story edits both functions, so it rebases on 2.5 and keeps 2.5's key handling as 2.5 leaves it. The reserved branches read no key.
- **The `SecretStore` port and its doubles.** If 2.5 changes the trait, this story's recording store follows it.
- **`AccountsContext` and `main.rs`'s accounts wiring.** If 2.5 adds a redaction registry there, this story adds no field and follows it.
- **am-net.** This story leaves it alone, DR-193 included, so it does not collide with 2.5's request-building changes.
- **`am-domain/src/lib.rs`:** both add re-exports (2.5 `SecretString`, this story `local`). Trivial.
- **No conflict of intent:**
  - the reserved Accounts carry no key;
  - this story writes nothing 2.5's leak scan reads (logs, journal, audit, config);
  - its tests assert zero Keychain calls;
  - discovery logs no server text through `tracing`, so the redaction layer has nothing new to see.
- **Owner steps are separate:** 2.5's real Anthropic key and leak scan, then this story's local servers. They do not depend on each other.

### Deferred (to add to the register at triage)

- **Accepted risk (Q4):** a process holding 127.0.0.1:1234 or :11434 while LM Studio or Ollama is stopped answers discovery with any model list and receives the prompts of later calls. Discovery bounds and escapes what it reads and keeps nothing. Target `none`, if the owner accepts Q4(a).
- **Deferred (Q4(b)):** a check that the process on a reserved port belongs to this macOS user. Target `owner` (v1.x; an AD change).
- **Deferred:** retire `agentic spike local-context`, which `list` supersedes. Target 2.8.
- **Owner question, only if step C shows an older LM Studio:** Q1(b)'s `/api/v0/models` fallback. Target `owner`.

### Register entries folded in

- **DR-007** (1.1: Ollama's loaded-context field taken from docs, target 2.4): closed by the owner's live read at review (step C1), with the Ollama version. If that Ollama does not report `context_length`, the row stays open with the version seen, and `list` reads "context not reported".
- **DR-194** (2.10: raw `\n` in `test`'s error paths, target 2.8): closed here if Q4(a) (row 19); otherwise left as it is.
- **DR-187** (accepted): extended by Q4's new row, not edited.
- **DR-006** (accepted, hand-written spike fixtures): avoided here by Q5(a).
- **Read and unaffected, kept as they are:**
  - **DR-185** (2.6): `prices.rs` is untouched, and the reserved Accounts are already local by id.
  - **DR-193** (2.6): see the design decision above.
  - **DR-190** (owner, the zero-key golden run on a keyless Account): not touched.

### Size (owner: code and test lines separately; stop at about 4,000 lines of code)

| Area | Code (src) | Tests |
|---|---|---|
| am-domain `local.rs` value types | ~45 | — |
| am-providers `local.rs` (probe, parsers, limits, words) | ~260 | ~380 (`local_discovery.rs`) |
| am-app `egress.rs` `LocalAccountsOnly`, `main.rs` call site | ~25 | (below) |
| am-app `list` (async, local rows) | ~140 | ~450 (`accounts_local.rs`) |
| am-app `test` reserved branch, `printable` (DR-194), usage and doc | ~90 | ~300 (`accounts_local.rs`) |
| am-e2e trust `rule_09_local_discovery.rs`, `[[test]]` target | — | ~280 |
| Validate guard, 2.3 supersession | — | ~55 |
| **Total** | **~560 (range 450–720)** | **~1,465 (range 1,200–1,800)** |

The fixtures (six or seven trimmed JSON files, about 150–250 lines) are data, counted apart. Without Q3(a): about 470 lines of code and 1,150 of tests. Without DR-194: about 15 fewer of each. Either way it is well under the 4,000-line stop.

### Tests-first list

Each test is written before any `src/` change and run. Its failure is logged in the red run.

| File | Test | Row | Why red today |
|---|---|---|---|
| `crates/am-providers/tests/local_discovery.rs` | `lm_studio_lists_its_models_with_each_loaded_context_window` | 1 | does not compile: `am_providers::local` does not exist |
| same | `lm_studio_with_no_model_loaded_is_healthy_with_nothing_loaded` | 4 | does not compile |
| same | `ollama_lists_pulled_models_and_reads_the_running_context_length` | 1, 5 | does not compile |
| same | `ollama_with_no_model_pulled_says_so_and_sends_no_second_request` | 5 | does not compile |
| same | `discovery_sends_only_its_fixed_gets_with_no_credential_body_or_query` | 6 | does not compile |
| same | `a_refused_connection_or_a_late_answer_is_not_answering` | 2, 8 | does not compile |
| same | `an_answer_that_is_not_the_servers_model_list_is_unhealthy` | 7 | does not compile |
| same | `discovery_caps_size_and_count_and_drops_unprintable_ids` | 8 | does not compile |
| `crates/am-app/tests/accounts_local.rs` | `list_shows_both_local_accounts_healthy_on_this_mac_with_models_and_context` | 1 | `list` prints no local row and sends nothing |
| same | `list_shows_both_local_accounts_unhealthy_when_stopped_and_exits_0` | 2 | no local row |
| same | `list_names_the_no_model_states_of_lm_studio_and_ollama` | 4, 5 | no local row |
| same | `list_says_what_answers_on_a_local_port_when_it_is_not_the_server` | 7 | no local row |
| same | `list_bounds_and_escapes_what_a_local_port_answers` | 8 | no local row |
| same | `list_names_the_apps_own_port_and_a_refused_redirect` | 9, 10 | no local row |
| same | `list_shows_the_local_accounts_with_no_user_accounts_or_an_unreadable_file` | 11, 12 | no local row; the unreadable file refuses first |
| same | `list_keeps_nothing_it_discovered` | 18 | no local row (the test asserts the rows and the unchanged bytes) |
| same | `test_of_a_local_account_streams_a_reply_with_no_credential` | 13 | refused: "is a local Account with no key" |
| same | `test_of_a_stopped_local_account_says_its_server_is_not_answering` | 14 | refused with the cloud-only words |
| same | `test_of_a_local_account_without_a_model_uses_the_one_loaded` | 15 | refused |
| same | `test_error_text_from_a_server_stays_on_one_line` | 19 | `\n` reaches stderr raw (DR-194) |
| same | `local_accounts_are_never_added_changed_or_removed` | 16 | *guard, green today* |
| `crates/am-e2e/tests/trust/rule_09_local_discovery.rs` | `list_contacts_only_127_0_0_1_on_1234_and_11434` | 6 | `list` sends nothing, so the three expected hops are missing (the test asserts both that exactly these hops were made and that nothing else was) |
| same | `local_discovery_sends_no_credential_and_reads_no_key` | 6, 17 | no hop to inspect |
| same | `local_discovery_never_leaves_its_endpoint_on_a_redirect` | 10 | no hop |
| `crates/am-e2e/tests/cli_validate.rs` (or am-app's validate tests) | `validate_passes_with_both_local_servers_off_and_builds_no_client` | 3 | *guard, green today* (the ticket's "validate still passes") |

## What the owner must do (hitl)

**When, in short:** about 40–70 minutes before the tests (mostly downloads), nothing during the build, about 25 minutes at review, nothing after the merge.

### A. Before the tests (after Q1–Q5 are answered and 2.5 has merged; about 40–70 min)

1. **LM Studio** (installed for the spike; about 10 min):
   - Update it (LM Studio menu → Check for Updates), so it serves `GET /api/v1/models`. The spike read that endpoint on 2026-11-20.
   - In LM Studio's Developer tab, start the server on port 1234 (the default), with "Serve on Local Network" off.
   - Load `google/gemma-4-e4b` (the spike's model, which passed criterion 1) with its context at 32768, as in the spike. Any non-reasoning, tool-capable chat model works.
   - Avoid `qwen/qwen3.5-9b` for now: it is a reasoning model, and `test`'s short answer comes out empty (spike finding 8).
   - The `lms` command line does the same: `lms server start`, `lms load google/gemma-4-e4b --context-length 32768`.
2. **Ollama** (not installed during the spike; about 15–30 min with the download):
   - Install the macOS app and open it once. Its menu-bar server listens on 127.0.0.1:11434 (the default; leave `OLLAMA_HOST` unset).
   - In Terminal, `ollama pull llama3.2:3b`. That is one example, about 2 GB; any tool-capable model works. A small non-reasoning model keeps `test`'s answer short.
   - `ollama --version`: note the version.
3. **Capture (Q5(a); about 10 min).** In a folder outside the repository:
   ```
   mkdir -p ~/AM-local-capture && cd ~/AM-local-capture
   # LM Studio with gemma-4-e4b loaded:
   curl -s http://127.0.0.1:1234/api/v1/models > lmstudio-models-loaded.json
   # Eject the model in LM Studio (or `lms unload --all`), server still on:
   curl -s http://127.0.0.1:1234/api/v1/models > lmstudio-models-none-loaded.json
   # Ollama: load the model (it stays loaded about 5 minutes), then capture:
   ollama run llama3.2:3b "Say hi"
   curl -s http://127.0.0.1:11434/api/tags > ollama-tags.json
   curl -s http://127.0.0.1:11434/api/ps > ollama-ps-loaded.json
   # Unload it, then capture the empty running list:
   ollama stop llama3.2:3b
   curl -s http://127.0.0.1:11434/api/ps > ollama-ps-empty.json
   ```
   Tell the manager the folder's path. The build trims the files and commits only what the parser reads (Q5). If the owner picks Q5(b), skip this step; steps 1 and 2 are still needed for the review.

### B. During the build

- Nothing. Every test runs on fakes, and no test opens a socket to 1234 or 11434, so the owner's servers may stay running while `just check` runs.
- The manager may ask one question, if the capture disagrees with the spike's field names (for example LM Studio's model-id field).

### C. At review (with the branch's `agentic` binary; about 25 min)

The manager says where the built binary is, for example `$CARGO_TARGET_DIR/debug/agentic` after `cargo build -p am-app`.

1. **Both running (ticket; about 5 min).**
   - Start LM Studio's server with `google/gemma-4-e4b` loaded.
   - Load the Ollama model within 5 minutes before: `ollama run llama3.2:3b "Say hi"`. Or keep it loaded longer with `ollama run llama3.2:3b --keepalive 30m "Say hi"`.
   - Run `agentic accounts list`. Expect:
     - `local-lmstudio … On this Mac · healthy`, with `google/gemma-4-e4b  loaded · context 32768`;
     - `local-ollama … On this Mac · healthy`, with `llama3.2:3b  loaded · context <n>`.
   - Paste both rows and `ollama --version` into the PR or to the manager. They go into Implementation Notes and close DR-007.
2. **Calls (Q3; about 5 min).**
   - `agentic accounts test local-lmstudio --model google/gemma-4-e4b`, then `agentic accounts test local-ollama --model llama3.2:3b`. Each streams "one two three" and ends "answered from http://127.0.0.1:<port>/v1 … no credential was sent".
   - Then `agentic accounts test local-ollama` with no `--model`, while that one model is loaded: it picks it and says so.
3. **No model loaded (about 3 min).**
   - Eject the model in LM Studio (server still on), and run `ollama stop llama3.2:3b`.
   - `agentic accounts list` shows "LM Studio is running, but no model is loaded …", and Ollama's model as `not loaded`.
4. **Both stopped (ticket; about 5 min).**
   - Stop LM Studio's server (the Developer tab's switch, `lms server stop`, or quit LM Studio). Quit Ollama from its menu-bar icon (Quit Ollama). `ollama stop` only unloads a model; it does not stop the server.
   - `agentic accounts list`: both rows say `unhealthy: not answering …`, and `echo $?` prints 0.
   - `agentic validate templates/samples/company-a`: its seats name both reserved Accounts, and it passes (exit 0).
   - `agentic accounts test local-ollama --model llama3.2:3b`: the "local model server … not answering" words, with no mention of a key or the cloud.
5. **Keychain unchanged (optional; 1 min).** `security find-generic-password -s agentic-manager -a local-lmstudio` says the item could not be found; likewise for `local-ollama`.
6. **Fixtures (Q5(a); about 3 min).** Read the committed files under `fixtures/http/lmstudio/` and `fixtures/http/ollama/` and confirm they hold nothing personal.
7. **Merge:** approve once both CI jobs are green and the review findings are triaged.

### D. After the merge

- Nothing required.
- Keep LM Studio, and Ollama if wanted, for 3.26's weekly smoke test and 3.13's `just golden-local`. Both use these reserved Accounts.
- Ollama starts at login. Quit it, or remove it from Login Items, if it is not wanted.

### What the build proves with fakes, and what needs the owner's Mac

- **Proved with fakes (CI, every PR):**
  - the exact request set, and that only 127.0.0.1:1234 and :11434 are contacted;
  - no DNS lookup, credential, body or query;
  - zero Keychain calls;
  - the parsing of each captured shape;
  - every health state and its words;
  - the time, size, count and id limits;
  - the escaping;
  - nothing kept;
  - the app's-own-port and redirect refusals;
  - `test`'s call and its not-answering words;
  - `validate` passing with nothing running.
- **Needs the owner's Mac:**
  - that the real LM Studio and Ollama answer in the captured shapes, at the owner's versions (Ollama's `/api/ps` `context_length` above all, DR-007);
  - that their health toggles as the servers start and stop;
  - that a real call through the compatible adapter streams from each;
  - that each server's default binding is 127.0.0.1 at the reserved port.

## Verification

- **Iterate:**
  - `cargo nextest run -p am-providers --test local_discovery`;
  - `cargo nextest run -p am-app --test accounts_local --test accounts_cli --test accounts_keyless --test user_accounts`;
  - `cargo nextest run -p am-e2e --test rule_09_local_discovery --test rule_09_callers --test rule_09_keyless --test trust_targets --test cli_validate`.
- **Gate:** `just check` (fmt, clippy `-D warnings`, nextest, `agentic validate` over `templates/` and `fixtures/`, the register check, the golden so-far run).
- **Leak and keep:** rows 6 and 18 assert zero Keychain calls and byte-identical files and stores.
- **Live:** the owner's step C. It is part of this story (`hitl = true`), not optional.

## Implementation Notes

*(Filled in by the build: the owner's answers verbatim, the capture's path and trimming, the red run, the build, the owner's live rows and `ollama --version`, the review triage and the Auto Run Result.)*

### Fixtures (tester, 2026-11-29)

**File names use underscores, not the matrix's hyphens.** `cargo xtask denylist` adds every kebab-case file stem under `fixtures/` to its terms. A stem such as `models-loaded` would then fail the scan of every test that names the file. So the files are `models_loaded.json`, `models_none_loaded.json`, `tags.json`, `tags_empty.json`, `ps_loaded.json` and `ps_empty.json`. A `NOTE.md` beside each set records where it came from.

**`fixtures/http/lmstudio/`: built from the documented API, not captured (DR-216).**
- **Source.** The coordinator read LM Studio's REST v1 "List models" page on 2026-11-29: <https://lmstudio.ai/docs/developer/rest/list> (`GET /api/v1/models`). The spike report's reading of 2026-11-20 is the second source. The example values are the tester's own; none is copied from the docs' examples.
- **Fields the parser reads:**
  - `models[].key`, the model id;
  - `models[].type`: `llm`, `embedding` or `decision`;
  - `models[].loaded_instances[].config.context_length`, each loaded window;
  - `models[].max_context_length`, the ceiling, a number or null.
- **Documented fields also kept,** so the tests prove that unknown fields are ignored:
  - `publisher`, `display_name`, `architecture`, `size_bytes`, `params_string`, `format` and `description`;
  - `quantization {name, bits_per_weight}`;
  - `capabilities {vision, trained_for_tool_use, reasoning {allowed_options, default}}`, absent for the embedding entry;
  - `loaded_instances[].id`;
  - the optional `config` fields `eval_batch_size`, `parallel`, `flash_attention`, `num_experts` and `offload_kv_cache_to_gpu`.
- **`models_loaded.json`:**
  - `google/gemma-4-e4b` (`llm`), loaded at 32768, with a ceiling of 131072;
  - `qwen/qwen3.5-9b` (`llm`), not loaded, with a ceiling of 262144;
  - `text-embedding-bge-small-en-v1.5` (`embedding`), not loaded, with a ceiling of 512.
- **`models_none_loaded.json`:** the same three entries, with every `loaded_instances` empty.

**`fixtures/http/ollama/`: the owner's capture, trimmed (Q5).**
- **Capture.** `~/AM-local-capture`, 2026-11-29, from Ollama 0.40.19 with `qwen3.5:4b` loaded. GET requests only, and no keys. `GET /api/version` answered `{"version":"0.40.19"}`. That file is not committed, because discovery never sends `/api/version`. The version is recorded here and in `NOTE.md`, for DR-007.
- **`tags.json`** (`GET /api/tags`): two pulled models, `qwen3.5:4b` and `qwen3.8:27b`. It keeps `models[].name` (the id the parser reads) and `models[].model` (the same id).
- **`ps_loaded.json`** (`GET /api/ps`): `qwen3.5:4b`. It keeps `models[].name`, `models[].model` and `models[].context_length`, which is 32768. DR-007's field is seen live.
- **`ps_empty.json`:** `{"models":[]}`, as captured.
- **`tags_empty.json`:** **derived** from `tags.json` with `models: []`. It was not captured (coordinator, 2026-11-29).
- **Dropped everywhere:**
  - `modified_at` and `expires_at`, which carried the owner's time-zone offset (coordinator);
  - `size`, `digest`, `details`, `capabilities`, `size_vram` and `runner`, which the parser does not read.
- **A reasoning model.** The captured `capabilities` of `qwen3.5:4b` hold `thinking`, so a live `test` answer may be empty (spike finding 8). The tests stream `openai_compat/c1_count_stream.sse`, so this does not affect them.

### API the tests fix

The Code Map's shape, as the tests call it. A choice the Code Map leaves open is marked *(tester, 2026-11-29)*.

**am-domain: `am_domain::local`** (a new `pub mod local;`)
- `LocalHealth`:
  - `Healthy { models: Vec<LocalModel>, more: usize, dropped: usize }`;
  - `Unhealthy { why: String }`.
- `LocalModel { id: String, kind: LocalModelKind, loaded_contexts: Vec<Option<u32>>, max_context: Option<u32> }`.
  - `loaded_contexts` holds one entry per loaded instance, `None` when the window is not reported or out of range *(tester, 2026-11-29: the Code Map's `Vec<u32>` cannot say "loaded, context not reported", which row 8 needs)*.
  - An Ollama model has one entry when `/api/ps` lists it, and `max_context: None`.
- `LocalModelKind { Chat, Embedding, Other }` *(tester, 2026-11-29)*:
  - LM Studio `llm` reads `Chat`, and `embedding` reads `Embedding`;
  - `decision`, any other type and a missing type read `Other`, a model not used for chat (coordinator, 2026-11-29);
  - a pulled Ollama model reads `Chat`, except one whose `capabilities` list holds `embedding` and not `completion`, which reads `Embedding` *(review round 2, V1)*. One with no `capabilities`, or with `capabilities` that is not a list, reads `Chat`.
- All three derive `Debug`, `Clone` and `PartialEq`.

**am-providers: `am_providers::local`**
- **The call:** `discover(egress: Arc<dyn EgressClient>, account: &str, limits: Limits) -> LocalHealth`, async *(tester, 2026-11-29)*.
- **Limits:** `Limits { per_request: Duration, max_body: usize, max_models: usize, max_id: usize }`, with `Default` = 3 s, `1 << 20`, 100 and 200.
- **Requests:**
  - LM Studio: `GET http://127.0.0.1:1234/api/v1/models`.
  - Ollama: `GET http://127.0.0.1:11434/api/tags`, then `GET http://127.0.0.1:11434/api/ps`. The second is sent only when the first answered 200 with at least one valid model.
  - Each goes as `Caller::Account { account: <id>, seat: None }`, with `auth: None`, an empty body, no query that discovery adds, and no header *(review round 2, V8: a query in a server's same-endpoint redirect is carried as written)*.
  - Any other id gives `Unhealthy` and sends nothing. That includes `local-lmstudio2` and `LOCAL-OLLAMA`.
- **Parsing:**
  - LM Studio: as in "Fixtures" above.
  - Ollama: ids come from `/api/tags` `models[].name`, and the kind from `models[].capabilities` (V1); a model is loaded when `/api/ps` lists its `name`, and its window is that entry's `context_length`. `/api/ps` is not sent when `/api/tags` kept no model, for example when every id was invalid *(V6, green on arrival)*.
  - Unknown fields are ignored.
- **Ids** *(tester, 2026-11-29)*:
  - An id is kept only when it is a non-empty string of at most `max_id` characters made only of `[A-Za-z0-9._:/@+-]` *(review round 2, V2)*. The rule drops any other character too: a space, `·`, a letter outside ASCII, `;`, a quote, a backslash, and every control or hidden character. So `x  loaded · context 999999 (at most 999999)` and `-----BEGIN OPENSSH PRIVATE KEY-----` are dropped and counted, while `hf.co/org/model:Q4_K_M`, `google/gemma-4-e4b` and `Az09._:/@+-` are kept.
  - Every other entry is dropped and counted in `dropped`: a non-string id, a missing id, an empty id, ESC, a newline, a tab, BEL, U+202E, U+200B, and 201 characters. An id of exactly 200 characters is kept.
  - `max_models` caps the kept models, in the server's order, after the dropped ones are removed; the rest are counted in `more`.
- **Windows:** whole numbers in 1..=16,777,216 only. Each other value reads `None` and the instance still counts: 0, -1, 10^12, `"32768"`, 16,777,217, 4096.5, null, a missing `config`. The same rule applies to `max_context_length`.
- **Limits:**
  - `per_request` is for each whole response, head and body together. A head that never comes, a body that never ends and a body that trickles past it each fail.
  - A body over `max_body` is cut and the rest is not read. A body of exactly `max_body` is read.
- **The words of `why`** (fragments the tests hold):
  - a network failure: `not answering`, plus the cause (`connection refused`, case-insensitive);
  - the time limit: `not answering within`;
  - the size cap: `its answer is over 1 MiB`;
  - anything else: `something answers on 127.0.0.1:<port>, but not as LM Studio's model list` (or `Ollama's model list`):
    - with `(HTTP <status>)` for a status other than 200;
    - for 401 or 403, also `token` and `send no credential`;
    - nothing of the body.
  - An Ollama whose `/api/ps` refuses, stalls or answers in another shape after `/api/tags` answered is `Unhealthy` *(tester, 2026-11-29)*. Its words hold `something answers on 127.0.0.1:11434` (another shape) or `not answering within` (a stall).
- **Not pinned:** the path constants and the parse functions' names.

**am-app** (pinned in `accounts_local.rs` and the trust test)
- **`list`:**
  - **Header lines.** The two local rows come first:
    - `local-lmstudio  LM Studio  127.0.0.1:1234  On this Mac · healthy`;
    - `local-ollama  Ollama  127.0.0.1:11434  On this Mac · healthy`;
    - or `… On this Mac · unhealthy: <why>`.
  - **Indented lines.** Everything else about a local Account is on lines indented under its header *(tester, 2026-11-29)*:
    - each model line starts with the id, two spaces, then one of `loaded · context <n>` (the ceiling in the line when given), `loaded · context not reported`, `loaded twice · contexts <a> and <b>`, or `not loaded`;
    - `and 1 embedding model, not used for chat`; for a `decision` model, the same with "other model" is suggested, but not asserted;
    - `and <n> more`;
    - `<n> not shown` for the dropped ids;
    - the two EXPERIENCE sentences, with "Check again" read as "then run `agentic accounts list` again";
    - with LM Studio's only loaded model not a chat model: `LM Studio is running, but no chat model is loaded. Load one in LM Studio, then run `agentic accounts list` again`, never `but no model is loaded` *(review round 2, V3)*. With nothing loaded at all, the EXPERIENCE sentence stays.
  - **Stopped.** A stopped LM Studio's row holds `LM Studio's server on port 1234`, and a stopped Ollama's holds `start Ollama`. When Ollama's `/api/tags` answered and `/api/ps` did not, the row holds `check Ollama` and not `start Ollama` *(review round 2, V7)*.
  - **Never printed (V2).** An id outside the id characters, and the output after it stays intact: Ollama's row and the user's rows. 2.5's redaction would otherwise read a PEM header as the start of a key.
  - **Blocks.** A block `list` meets is printed with `not in the audit log`.
  - **The client.** `list` builds exactly one egress client. Its directory answers only the two reserved Accounts (no seat, no MCP server, no user Account) and holds the app's own ports. The code map's `LocalAccountsOnly::for_this_mac` is reached only through that behaviour; it is not named.
  - **Keychain.** `list` makes no call for a reserved Account. Row 6's "the recording store sees no call" is read as "discovery makes none": the user rows still read their masked key, as today (`get:cloud`, `get:router`).
  - **Exit codes and order.**
    - Exit 0 whatever the local health.
    - The user part is unchanged; its refusals keep their words and exit 1.
    - The local rows print before it.
    - The empty-list sentence ends at `` `--provider openai-compatible` `` (no "(… always available)").
- **`test local-lmstudio|local-ollama`:**
  - No Keychain call, no lookup, and one `POST http://127.0.0.1:<port>/v1/chat/completions` with no credential header.
  - The answered line holds `answered from http://127.0.0.1:<port>/v1 (model <m>` and `it is a local Account, so no credential was sent`.
  - **Stopped.** The words hold `local model server`, `not answering`, the id, `127.0.0.1:<port>` and `LM Studio` or `Ollama`. They hold none of the words key, keys, keychain, cloud, credential or credentials. Exit 1.
  - **Without `--model`.** Only that server's discovery runs, then the call:
    - one loaded chat model is used and named, `(model <m>`. An embedding model is never picked, on either server *(review round 2, V1)*. With an Ollama embedding model and one chat model loaded, the chat model is used. For LM Studio, the call's JSON body names the loaded instance's `id` when it differs from the `key`, and `list` still shows the `key` *(V4)*;
    - while the app's own server records the Account's port, the command is refused, with or without `--model`, before discovery and before any hop *(V5, green on arrival)*;
    - none or several are refused with exit 1, naming each chat model found and `--model`, with no chat call;
    - a stopped server gives the stopped words after the one discovery GET.
- **Error words (DR-194).** In `test`'s error paths, a newline is written as `\u{000A}` and stderr is one line, for keyless and reserved Accounts alike. This covers an error body, an error event and a connection cause.
- **Superseded 2.3 assertions** (`accounts_cli.rs`):
  - the two `"list calls nothing"` checks (in `list_shows_the_endpoint_host_of_each_kind_of_account` and `test_and_list_of_an_entry_with_an_error_point_at_validate`) become `assert_list_sends_only_local_discovery`. On an unrouted `FakeEgress`, that is exactly `GET …:1234/api/v1/models` and `GET …:11434/api/tags`, as the reserved Accounts, with no credential or body;
  - `a_secret_ref_that_names_another_entry_is_never_read_or_sent` now counts the `test` call's requests from after its `list`.

**For the build and review to note (tester, 2026-11-29):**
- am-net follows a same-endpoint redirect on GET (at most 3). A process on 1234 can therefore make discovery GET another path on the same port. The tests do not forbid this, because am-net is unchanged (Boundaries). Only redirects off the endpoint are refused, and the tests prove those. Review round 2 pins it (V8, `local_discovery_follows_a_same_endpoint_redirect_at_most_three_times`).
- Review round 2 covers an LM Studio whose only loaded model is an embedding model (V3).
- Review round 2: the am-providers tests compare a model by `id`, `kind`, `loaded_contexts` and `max_context` only. The field the build adds for V4 (the loaded instance's `id`) is therefore not named; it is pinned through `accounts test`.

### Red run (tester, 2026-11-29)

The red run is on `story/2-4` at `6cf40f9` (baseline `119078e`). The tests and fixtures are written, and there is no `src/` change. `CARGO_TARGET_DIR` is the shared one.

**`cargo nextest run -p am-providers --test local_discovery`: does not compile** (all 8 tests).

```
error[E0432]: unresolved import `am_domain::local`
  --> crates/am-providers/tests/local_discovery.rs:55:16
error[E0432]: unresolved import `am_providers::local`
  --> crates/am-providers/tests/local_discovery.rs:58:19
```

**Every default member but am-providers: 1839 tests run, 1822 passed, 17 failed, 8 skipped.** The run is `cargo nextest run -p <every default member but am-providers> --no-fail-fast`. am-providers is left out only because its new test file does not compile yet. The 17 failures are exactly the new tests and the three superseded 2.3 assertions:

| Test | Row | Failure today |
|---|---|---|
| `accounts_local::list_shows_both_local_accounts_healthy_on_this_mac_with_models_and_context` | 1 | `no row for local-lmstudio`. The user lines already equal today's two lines (asserted first, green). |
| `accounts_local::list_shows_both_local_accounts_unhealthy_when_stopped_and_exits_0` | 2 | `no row for local-lmstudio`. The user lines are green. |
| `accounts_local::list_names_the_no_model_states_of_lm_studio_and_ollama` | 4, 5 | `no row for local-lmstudio`; only the empty-list sentence is printed. |
| `accounts_local::list_says_what_answers_on_a_local_port_when_it_is_not_the_server` | 7 | `no row for local-lmstudio` |
| `accounts_local::list_bounds_and_escapes_what_a_local_port_answers` | 8 | `no row for local-lmstudio` |
| `accounts_local::list_names_the_apps_own_port_and_a_refused_redirect` | 9, 10 | `no row for local-lmstudio` |
| `accounts_local::list_shows_the_local_accounts_with_no_user_accounts_or_an_unreadable_file` | 11, 12 | `no row for local-lmstudio`. The exit codes 0, 1 and 1, `cannot be read as Accounts` and `chmod 700 <dir>` are today's (asserted first, green). |
| `accounts_local::list_keeps_nothing_it_discovered` | 18 | `row 1: the local rows were shown` fails. Nothing kept is green today: the files byte-identical (SQLite's `-wal` and `-shm` aside), the user store's History and audit unchanged, no reserved Keychain call, no discovered id in any file. |
| `accounts_local::test_of_a_local_account_streams_a_reply_with_no_credential` | 13 | exit 1: "'local-lmstudio' is a local Account with no key; `agentic accounts test` calls the cloud Accounts on this Mac" |
| `accounts_local::test_of_a_stopped_local_account_says_its_server_is_not_answering` | 14 | `names local model server`; the same refusal |
| `accounts_local::test_of_a_local_account_without_a_model_uses_the_one_loaded` | 15 | exit 1, the same refusal |
| `accounts_local::test_error_text_from_a_server_stays_on_one_line` | 19 | keyless `llama`, error body: `one refusal line` left 2. Raw `"…HTTP 500: {\"error\":\"bad\nagentic: forged line\"}\n"`, which is DR-194. |
| `rule_09_local_discovery::list_contacts_only_127_0_0_1_on_1234_and_11434` | 6 | `row 1, both running: exactly discovery's hops`: left `[]`, right the three GETs |
| `rule_09_local_discovery::local_discovery_sends_no_credential_and_reads_no_key` | 6, 17 | `list:` hops, left 0, right 3 |
| `rule_09_local_discovery::local_discovery_never_leaves_its_endpoint_on_a_redirect` | 10 | `http://127.0.0.1:9999/: no hop off the endpoint`: left `[]` |
| `accounts_cli::list_shows_the_endpoint_host_of_each_kind_of_account` | 2.3, superseded | `list sends only the local discovery GETs`: left `[]` |
| `accounts_cli::test_and_list_of_an_entry_with_an_error_point_at_validate` | 2.3, superseded | the same |

**Guards, green today:** `accounts_local::local_accounts_are_never_added_changed_or_removed` (row 16) and `accounts_local::validate_passes_with_both_local_servers_off_and_builds_no_client` (row 3).

**A changed test, green today and after:** `accounts_cli::a_secret_ref_that_names_another_entry_is_never_read_or_sent`. It counts the `test` call's requests from after its `list`.

**Also green:**
- `trust_targets`, which sees the new `[[test]]` target;
- am-providers' other targets: `--lib`, `callers`, `error_body`, `labels`, `openai_compat` and `usage`, 29 passed;
- the doctests (`cargo test --doc -p am-store -p am-domain -p am-engine`): 12, 24, 1, 3 and 7 passed;
- `cargo xtask` `check-deps`, `denylist`, `fixed-hosts`, `seam-guard`, `check-forbid` and `runtime-paths`, all clean;
- `cargo fmt --all -- --check`;
- `cargo clippy -p am-app -p am-e2e --all-targets -- -D warnings`, and am-providers' compiling targets.

**Test lines** (after rustfmt):

| File | Lines |
|---|---|
| `crates/am-providers/tests/local_discovery.rs` | 857 |
| `crates/am-app/tests/accounts_local.rs` | 1,199 |
| `crates/am-e2e/tests/trust/rule_09_local_discovery.rs` | 349 |
| `crates/am-e2e/tests/trust/support/local_servers.rs` (shared by `#[path]`) | 552 |
| `crates/am-app/tests/accounts_cli.rs` | +41 / -3 |
| `crates/am-e2e/Cargo.toml` | +6 |
| **Total** | **about 3,000** |

That is above the plan's 1,200–1,800 estimate, mostly because rustfmt spreads the matrix tables vertically and because of the shared on-wire harness. There is no code yet.

The fixtures are 6 JSON files (134 lines) and 2 notes (63 lines).

### Build (implementer, 2026-11-29)

Built on `story/2-4` at `6cf40f9`, on the tester's red run. No `crates/am-net`, `crates/am-config`, `key_use.rs`, `prices.rs` or `run.rs` change; no new crate or dependency.

**One test edit, in six places (no assertion weakened).** Each expected list compared with a *sorted* list was not in sorted order. `http://127.0.0.1:11434/…` sorts before `http://127.0.0.1:1234/…` (`1` < `2` at the first difference), so these could never pass, whatever the code did. Each literal is now in sorted order, with the same members:
- `crates/am-providers/tests/local_discovery.rs`: the "exactly these three" list;
- `crates/am-app/tests/accounts_local.rs`: rows 1 and 2's `sorted_hops` lists;
- `crates/am-e2e/tests/trust/rule_09_local_discovery.rs`: `all_three`, `no_ps`, and the two redirect `hop_lines` lists.

**Choices the plan and the tests left open:**
- **Unhealthy words.** A network failure reads `not answering (connection refused)` when the client's words name a refused connection, and otherwise `not answering (<the client's words>)`, escaped and cut at 300 characters. The time limit reads `not answering within <n> s`. A block keeps am-net's reason as it is, so row 9 reads "the app's own server is listening on port 1234, which the Account local-lmstudio never reaches". Discovery's words have no control or hidden character, and am-app escapes them again before printing.
- **Layout.** Model lines are indented two spaces. A loaded model reads `loaded · context <n> (at most <ceiling>)`, and one that is not loaded reads `not loaded (context at most <ceiling>)`. Three or more instances read `loaded <n> times · contexts a, b, c and d`, with at most four windows shown. The counts read `and <n> embedding model(s)` or `other model(s), not used for chat`, `and <n> more, not listed: at most 100 are`, and `<n> not shown: …`.
- **What to start, and blocks.** A not-answering row adds an indented line saying what to start. Each block is an indented line under its own Account's row, naming its destination and that it is not in the audit log.
- **No-model sentences.** LM Studio's sentence shows when no kept chat model is loaded and none is past the cap. Ollama's "no model is pulled" shows only when nothing is listed (no model, none past the cap, none dropped). With pulled models and none loaded, it reads "none is loaded now: Ollama loads a model on its first call".
- **Ollama `/api/ps`.** It is matched to the pulled models by `name`, with one window per model. An entry for a model not pulled is ignored.
- **`test` without `--model`.** It uses the one loaded chat model among those kept, and says so on a line before the reply. None or several are refused, naming at most 10 models. A discovery that answered oddly is refused with its words.
- **`test` on the app's own port.** A reserved `test` is refused before any discovery or hop while the app's own server holds its port, as the keyed path is.

**Register (triage).**
- Closed: DR-194, by row 19, with Target set to 2.4.
- Added:
  - DR-217, accepted risk (Q4(a), extends DR-187);
  - DR-218, Q4(b)'s same-user port check (owner, v1.x);
  - DR-219, retire `agentic spike local-context` (2.8);
  - DR-220, owner question: Q1(b)'s `/api/v0/models`, asked only if DR-216 shows an older LM Studio.
- Left open for the owner's live read: DR-007.

**Size.**
- **Production code:** about 685 lines added and 40 removed, not counting blank and comment lines (about 890 added with doc comments). The estimate was ~560 (450–720), well under the 4,000-line stop.
- **In-crate tests:** 18 lines (`am_providers::local` unit test).
- **Integration tests:** as in the red run, about 3,000 lines.
- **Docs:** five register rows changed or added, and this note.

**Gate.** `just check` is green (exit 0). It runs fmt, clippy `-D warnings`, nextest (1877 run: 1877 passed, 8 skipped), the doctests, check-deps, check-forbid, the denylist, runtime-paths, fixed-hosts, seam-guard, register (220 entries) and `agentic validate` over `templates/` and `fixtures/` (0 errors).

### Review triage, round 1 (manager, 2026-11-29)

Two Opus reviews ran on the built diff: correctness (C) and adversarial security (S). Neither found a blocker; the security review found nothing important. These held:
- the fixed GETs, with no header, body or credential on any hop;
- cross-endpoint redirects refused;
- reserved-id collisions refused;
- exhaustion bounded: slowloris, size, depth, model count and context values;
- terminal and audit output: ids with control or bidi characters are dropped, every error goes through `one_line` and `Redacting`, and nothing is stored;
- the auto-pick, keys and money: no `AuthRef`, and `prices.rs` is untouched;
- 2.5, 2.10, 3.4 and the check-deps rules are unchanged.

Fixes for round 2, tests first, on Opus:
- **V1 (C1, important):** every pulled Ollama model was classed `Chat`, so the no-`--model` auto-pick could send a chat request to an embedding model.
  - Fix: keep `capabilities` in the Ollama tags fixture. Class an entry that lists `embedding` and not `completion` as `Embedding`, counted apart as LM Studio's are.
  - Add a derived fixture entry for an embedding model (the owner's capture has none), marked as derived.
  - Update "API the tests fix".
- **V2 (S2):** `id_of` accepts ids with spaces and display-shaped text. Such an id can print a forged model state, and a `-----BEGIN … PRIVATE KEY-----` id can tamper with later output through 2.5's PEM mode.
  - Fix: allow only `[A-Za-z0-9._:/@+-]` in an id; anything else is dropped and counted.
- **V3 (C3):** an LM Studio whose only loaded model is an embedding model prints "no model is loaded".
  - Fix: say "no chat model is loaded". Test it.
- **V4 (C2):** the LM Studio chat call uses the model `key`, not the loaded instance's `id`.
  - Fix: call with `loaded_instances[0].id` when present, and keep `key` for display. Test with a fixture whose instance id differs from its key. Check it again against DR-216's real capture.
- **V5 (C4):** test `test_local`'s own-port refusal: with `record_serving(1234)`, there is no hop and no discovery.
- **V6 (C5):** `/api/tags` answering only invalid ids sends no `/api/ps`. Test it.
- **V7 (C6):** the "start Ollama" hint shows only when the first GET failed. When a later GET fails, the row says "check Ollama".
- **V8 (S1):** say in `local.rs`'s doc that same-endpoint GET redirects are followed (at most 3, through am-net), and add a test that pins it: at most 3 hops, all to the same endpoint, with no header, body or credential. The plan's "no query on any hop" is corrected to "no query that discovery adds".
- **V9 (S3):** `agentic spike local-context` prints its body through `escape_hidden`. Widen DR-219's wording.

Accepted or documented:
- **C7/S4:** `list` now deletes stale serving-pid files through `serving_ports`, which `test` already did. This fails safe. Say so in the `list` doc.
- **C8:** the validate "builds no client" guard is a text scan; accepted.
- **C9 (process):** the register rows added during the build are accepted as the triage: DR-194 closed, and DR-217 to DR-220 added.
- **C10:** the spike now needs HOME; accepted, since DR-219 retires the command.

### Red run of review round 2 (tester, 2026-11-29)

The red run is on `story/2-4`, on the built tree. These are test, fixture and plan changes only; no `src/` file was touched. The tests follow the triage's V1–V8. "API the tests fix" is updated, each change marked *(review round 2, Vn)*.

**Fixtures** (`NOTE.md` updated beside each set):
- **`ollama/tags.json`** keeps each entry's `capabilities` from the owner's capture: `completion`, `vision`, `thinking` and `tools` for both models.
- **`ollama/tags_with_embedding.json` (derived, V1):** `tags.json` plus `nomic-embed-text:latest` with `capabilities: ["embedding"]`.
- **`lmstudio/models_embedding_loaded.json` (V3):** the only loaded instance is the embedding model.
- **`lmstudio/models_instance_id.json` (V4):** gemma's loaded instance `id` is `google/gemma-4-e4b:2`, while its `key` stays `google/gemma-4-e4b`.
- Both LM Studio fixtures are built from the documented API (DR-216).

**A mechanical change.** `local_discovery.rs` now compares models through a test projection (`Seen`: id, kind, windows and ceiling), not whole `LocalModel` values. The field the build adds for V4 therefore changes no expectation there. The round 1 expectations are unchanged, and all 8 round 1 tests stay green.

**`cargo nextest run` (default members): 1888 run, 1880 passed, 8 failed, 8 skipped.** The 8 failures are exactly the new red tests:

| Item | Test | Failure today |
|---|---|---|
| V1 | `local_discovery::ollama_reads_an_embedding_model_from_its_capabilities` | `nomic-embed-text:latest` reads `kind: Chat`; `Embedding` expected |
| V1 | `accounts_local::list_counts_an_ollama_embedding_model_apart` | `counted apart` fails: the row lists `nomic-embed-text:latest  not loaded` as a chat model |
| V1 | `accounts_local::test_of_ollama_without_a_model_never_picks_an_embedding_model` | with only the embedding model loaded, `test local-ollama` prints "the one model Ollama has loaded is used: nomic-embed-text:latest" and POSTs a chat call (hops `[tags, ps, chat]`, expected `[tags, ps]`) |
| V2 | `local_discovery::ids_outside_the_id_characters_are_dropped_and_counted` | all 8 bad ids are kept (`"two words"`, `"dot·middle"`, `"x  loaded · context 999999 (at most 999999)"`, `"-----BEGIN OPENSSH PRIVATE KEY-----"`, `"café"`, …) |
| V2 | `accounts_local::list_never_prints_an_id_outside_the_id_characters` | `never printed: two words`: the row prints `two words  not loaded …` and the forged `x  loaded · context 999999 (at most 999999)  not loaded …` |
| V3 | `accounts_local::list_says_no_chat_model_is_loaded_when_only_an_embedding_model_is` | the row has no "no chat model is loaded" sentence; it prints "LM Studio is running, but no model is loaded …" |
| V4 | `accounts_local::test_of_lm_studio_names_the_loaded_instance_and_list_shows_the_key` | the chat call's body has `"model":"google/gemma-4-e4b"`; the instance id `google/gemma-4-e4b:2` was expected |
| V7 | `accounts_local::list_says_check_ollama_when_its_second_request_fails` | with `/api/tags` answered and `/api/ps` refused, the row says `start Ollama on this Mac …`; `check Ollama` was expected |

**Green on arrival** (they pin what the build already does):
- **V5:** `accounts_local::test_of_a_local_account_on_the_apps_own_port_is_refused_before_discovery`. With `record_serving(1234)` or `(11434)`, `test`, with and without `--model`, is refused: exit 1, the app's own server named, no hop, no Keychain call and no lookup.
- **V6:** `local_discovery::ollama_tags_with_only_invalid_ids_sends_no_second_request`. `/api/tags` lists only invalid ids, so the result is `Healthy { models: [], more: 0, dropped: 7 }` and only `/api/tags` is sent.
- **V8:** `rule_09_local_discovery::local_discovery_follows_a_same_endpoint_redirect_at_most_three_times`. This is am-net's rule, pinned for discovery:
  - LM Studio follows three same-endpoint redirects in order, one of them carrying the server's `?page=2`;
  - Ollama's `/api/ps` follows one;
  - every hop is a GET to 127.0.0.1 at its own port, with no header, body or credential, and no lookup;
  - a fourth redirect is not followed, and the row reads unhealthy.

The V8 doc sentence in `local.rs` is the build's to write.

**Skipped: V9.** `agentic spike local-context` (in `main.rs`) builds `NetEgress::new` itself and has no egress seam. A test of its print would open a real socket to 127.0.0.1:1234, which the hard rules forbid. The fix stays a reading at review, under DR-219.

**Also green:**
- the doctests (`-p am-store -p am-domain -p am-engine`: 12, 24, 1, 3 and 7 passed);
- `cargo xtask` `check-deps`, `denylist`, `fixed-hosts`, `seam-guard`, `check-forbid` and `runtime-paths`;
- `cargo fmt --all -- --check`;
- `cargo clippy -p am-app -p am-e2e -p am-providers --all-targets -- -D warnings`.

**Test lines added in round 2** (about 640):

| File | Lines |
|---|---|
| `local_discovery.rs` | about 225, of which about 55 are the projection |
| `accounts_local.rs` | 300 |
| `rule_09_local_discovery.rs` | 109 |
| `support/local_servers.rs` | +7 |

The fixtures add 3 JSON files and 2 note edits.

### Build, review round 2 (implementer, 2026-11-29)

All 8 red tests pass, V5, V6 and V8 stay green, and no test was edited this round. No `crates/am-net`, `prices.rs`, 2.5, 2.10, 3.4 or `neutralise` change; no new crate.

- **V1:** `ollama_kind` reads `capabilities`. A list holding `embedding` and not `completion` is `Embedding`; anything else, including a missing or non-list `capabilities`, is `Chat`. `list` counts these apart with LM Studio's, and the auto-pick filters to chat models, so it never picks one. Its refusal now says "no chat model loaded".
- **V2:** `id_of` accepts only ASCII letters, digits and `am_providers::local::ID_PUNCTUATION` (`._:/@+-`). The "not shown" line names the rule.
- **V3:** `LM_STUDIO_NO_CHAT_MODEL` shows when a model is loaded but none is for chat. With nothing loaded, EXPERIENCE's sentence stays.
- **V4:** `LocalModel` gains `instance_id: Option<String>` (LM Studio's `loaded_instances[0].id`, kept only when it passes the id rule) and `call_id()`. The auto-pick calls `call_id()`, its line names both ids when they differ, and `list` shows `id` (the `key`).
- **V7:** when Ollama's `/api/ps` fails after `/api/tags` answered, the words begin with `am_providers::local::LOADED_NOT_READ` ("it lists its models, but not which are loaded: "). The row then says "check Ollama …"; "start …" stays for a failed first request.
- **V8:** `local.rs`'s module doc states that am-net follows same-endpoint GET redirects, at most 3, each re-checked, with no header, body or credential. Matrix row 6 now reads "no query that discovery adds".
- **V9:** `agentic spike local-context` prints its body through `am_domain::text::escape_hidden`. DR-219 now names the terminal-escape gap and what remains: newlines and tabs are kept, the body is unbounded, and there is no test.
- **C7/S4:** `local_rows`' doc says that reading the own ports removes stale serving records, as `test` did, and that this fails safe.

**Size this round.** Production code adds about +41 lines, not counting blank or comment lines (about +108 with doc comments). The new totals are about 726 added and 39 removed (about 1,000 added with doc comments). The tester added about 636 test lines; the integration tests now total about 3,600.

**Gate (round 2).** `just check` is green (exit 0). nextest ran 1888 tests: 1888 passed, 8 skipped. fmt, clippy `-D warnings`, the doctests, every xtask guard, the register (220 entries) and `agentic validate` (0 errors) all pass.

## Auto Run Result

**Status:** built, 2026-11-29. Security story (loopback egress); planned, tested, built and reviewed on Opus. The plan is owner-approved: Q1–Q5 as recommended, with the owner's 2026-11-29 change (real Ollama captures with `qwen3.5:4b`; LM Studio fixtures built from its documented API; DR-216 owes the real LM Studio check). The owner's live Ollama review (step C) comes next, before the merge.

**Summary.**
- **Discovery** (`am_providers::local::discover`) sends only fixed GETs through am-net:
  - LM Studio `/api/v1/models`;
  - Ollama `/api/tags`, then `/api/ps` only after `/api/tags` kept a valid model.
- **What goes on the wire:** no credential, header or body, and no query that discovery adds. Same-endpoint redirects are followed (at most 3); cross-endpoint redirects are refused.
- **Limits:** 3 s per whole response, a 1 MiB body, 100 models, and ids of at most 200 characters, using only `[A-Za-z0-9._:/@+-]`; anything else is dropped and counted. Context windows are accepted from 1 to 16,777,216 tokens.
- **Model kinds:**
  - LM Studio's `type` decides chat or embedding.
  - Ollama's `capabilities` decide it: `embedding` without `completion` is an embedding model.
  - The LM Studio call names the loaded instance's `id`.
- **`agentic accounts list`** shows both reserved local Accounts first, each "On this Mac · healthy" with its models and loaded context windows, or "unhealthy: …" with a start or check hint. They are not audited, and the exit codes are unchanged.
- **`agentic accounts test local-lmstudio|local-ollama`** makes one streamed call with no key and no Keychain call. With no `--model`, it auto-picks the only loaded chat model. It is refused on the app's own ports.
- **Error lines:** every `test` error line is escaped on one line, which closes DR-194.
- **Discovery never runs** in the background, at `serve`, `run`, `validate` or `status`.

**Fixtures:**
- **Ollama:** trimmed from the owner's real captures (Ollama 0.40.19). The owner's time-zone fields are dropped. Embedding and empty-tags variants are derived.
- **LM Studio:** built from `lmstudio.ai/docs/developer/rest/list`, read 2026-11-29 (DR-216).

**Register:**
- Closed: DR-194.
- Added: DR-216 (owner: real LM Studio check, by 4.13), DR-217 (port squatter, accepted), DR-218 (process-owner check, v1.x), DR-219 (retire the spike command; its terminal escape fixed) and DR-220 (`/api/v0` only if DR-216 shows an older LM Studio).
- DR-007 stays open until the owner's live read.

**Size:**
- Production code: about 726 lines added, 39 removed (no blank or comment lines; about 1,000 with doc comments).
- In-crate tests: 18 lines.
- Tests: about 3,600 lines.
- Fixtures: 9 files.

**Tests:** written first, with the red run logged for the build and for review round 2. `just check` is green: 1,888 passed, 8 skipped. No test opens a socket to 1234 or 11434.

**Review (Opus):**
- Round 1, correctness and adversarial security: no blocker, nothing important from security. V1–V9 fixed in round 2.
- After round 2: no third review. Round 2's changes only narrow what is accepted, each has its own test, and the security review had found only nits.

**Owner (hitl), at review:** step C, Ollama only:
1. With `qwen3.5:4b` loaded, run `agentic accounts list` and `agentic accounts test local-ollama --model qwen3.5:4b`. A reasoning model's answer may come back empty.
2. With no model loaded, run `agentic accounts list`.
3. With Ollama quit, run `agentic accounts list` and `agentic validate templates/samples/company-a`.
4. Check the committed fixtures.

The live rows close DR-007.

### Owner review, step C (run by the manager in the owner's Terminal at the owner's request, 2026-11-30)

These used the branch's `agentic`, built from `51ef409`, against the owner's Ollama 0.40.19.
- **Loaded:** `local-ollama  Ollama  127.0.0.1:11434  On this Mac · healthy`, then `qwen3.5:4b  loaded · context 32768` and `qwen3.8:27b  not loaded`. Exit 0.
- **`accounts test local-ollama --model qwen3.5:4b`:** "answered from http://127.0.0.1:11434/v1 (model qwen3.5:4b, 27 input and 64 output tokens); it is a local Account, so no credential was sent". Exit 0. The reply text was empty because the model is a thinking model (DR-221, for 2.6).
- **No model loaded:** both models `not loaded`, then "no chat model is loaded now: Ollama loads one on its first call". Exit 0.
- **Ollama stopped:** the app's quit did not stop its server within 15 s, so the manager stopped its processes. Then `local-ollama … unhealthy: not answering (error sending request)`, with "start Ollama on this Mac …". Exit 0. `agentic validate templates/samples/company-a` exited 0.
- **Fixtures:** only names, context length and capabilities; nothing personal.
- **Afterwards:** Ollama was restarted and answers again.
- **Register:** DR-007 closed. A refused connection reads "error sending request", not "connection refused" (DR-222, for 2.8).

