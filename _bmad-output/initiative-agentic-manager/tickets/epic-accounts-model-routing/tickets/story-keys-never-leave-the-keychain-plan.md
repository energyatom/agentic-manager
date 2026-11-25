---
title: 'Keys never leave the keychain'
type: feature
ticket: 5
created: '2026-11-25'
status: approved
baseline_revision: '79244c6'
after: [2, 12, 14]
route: full
route_source: auto
risk: high
review: quick
review_source: pinned
lenses_ran: []
review_loop_iteration: 0
followup_review_recommended: false
context:
  - '{project-root}/docs/owner-standing-rules.md'
  - '{project-root}/docs/deferred-register.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/architecture-agentic-manager/architecture-agentic-manager.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-accounts-model-routing/epic-accounts-model-routing.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-accounts-model-routing/tickets/story-add-an-anthropic-account-from-the-cli-and-call-it-plan.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-accounts-model-routing/tickets/story-accounts-belong-to-this-mac-plan.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-accounts-model-routing/tickets/story-keyless-accounts-on-this-mac-plan.md'
warnings:
  - 'Security story (secrets, redaction, leak scan): no test or code is written until the owner answers Q1-Q8.'
  - 'hitl = true: the story is not done until the owner has added the real Anthropic key, streamed one reply with `agentic accounts test`, and run the leak scan over their own folders (section "What the owner must do (hitl)").'
  - 'This clone has not fetched main 79244c6; line numbers below are on story/2-10 (f630d1c), which #50 squashed into 79244c6. The build fetches main and re-checks every line reference before the red run.'
deferred: []
---

<intent-contract>

## Intent

**Story:** 2.5, epic 2 entry `id = 5`, "Keys never leave the keychain" (`covers = ["R6"]`, `after = [2, 12, 14]`, all three built; `risk = "high"`, `hitl = true`). Epic R6 (parent constraint Secrets; prd RULE-12; arch AD-17): keys live only in the OS keychain behind `SecretStore`; `SecretString` cannot be printed or serialised and is materialised only in the components AD-17 names (an Account key only in am-net request building); a redaction layer masks registered secrets and known key patterns in logs and audit. Threshold: the canary leak scan over logs, journal, audit and config finds zero keys.

**Why `hitl = true`:** final review F7a (owner delegated, 2026-11-18, epic 2 Notes) moved the owner's first real key here from story 2.1, "so a real key first meets the redaction layer and the leak scan". The ticket's owner step: add the real Anthropic key with `agentic accounts add`, run `agentic accounts test` once, then run the leak scan over the owner's own logs and journal. Its verify ends: "the owner's record shows the owner's real key streamed a reply and the leak scan over the owner's logs and journal found it nowhere." No fake can stand in for that record. It also closes DR-067 ("No live Anthropic call and no add against the real login Keychain have run").

**This is a security stop.** The plan is a draft. Nothing is written (tests or code) until the owner answers Q1–Q8 under Design Notes, "Owner questions (security)". The Approach below is the planner's recommendation, pending those answers.

**Problem (the code as it stands, on `story/2-10`):**
- **No redaction layer exists.** Nothing in the workspace replaces a secret anywhere.
  - `audit::append` (`crates/am-store/src/audit.rs` L103-L153) stores `target`, `outcome` and `args` exactly as the caller gives them, for the project chain and the user chain (`crates/am-store/src/user.rs` L256-L296 calls the same function). DR-025 targets this story.
  - A provider's error body is kept, up to 2,000 bytes, in `ProviderError::Http` (`crates/am-providers/src/common.rs` L159-L171). A server that echoes the key puts it in `accounts test`'s stderr and, through `e.to_string()`, in the run journal (`crates/am-engine/src/journal.rs` L258-L276). The 2,000-byte cut can also leave half a key.
- **No logs exist.** The workspace emits `tracing` events (`crates/am-app/src/egress.rs` L204, L228; `crates/am-server/src/routes.rs` L191-L230; `crates/am-engine/src/scheduler.rs` L280), but no subscriber is installed and nothing writes `<runtime folder>/logs/` (`RuntimeLayout::logs`, `crates/am-domain/src/runtime.rs` L268). The Stack row "Logging" (tracing JSON to `.agentic/logs/` with rotation; redaction layer always on) is unbuilt, and no other ticket builds it.
- **Account keys are read outside AD-17's list.** AD-17 (amended 2026-11-24) lets the Account commands read a stored key back "only for AD-15 *Add*'s stored-key check and for a masked display of at most its last four characters". Today:
  - `accounts add` reads the key only to learn whether an entry exists: `crates/am-app/src/accounts.rs` L782-L788 (`held`), L845 (`held_now`) and L951 (the re-read before the store).
  - `accounts test` reads it once more in am-app, only for presence, before am-net reads it again to send it (L1571-L1584; DR-087, accepted 2026-11-22, before AD-17's per-component list).
- **Nothing enforces where a `SecretString` is opened.** `SecretString::expose` (`crates/am-domain/src/secrets.rs` L12-L14) is `pub`; any crate can call it. The spike's `agentic spike c7` opens a Keychain value in `crates/am-app/src/main.rs` L590-L617.
- **The store can overwrite.** `KeychainStore::set` (`crates/am-secrets/src/lib.rs` L62-L66) and `FakeSecretStore::set` (`crates/am-testkit/src/lib.rs` L653-L659) replace an existing entry. AD-17 says an entry is otherwise never overwritten, and AD-32 says the backup key is created "by a set on the missing entry that never replaces". The app's own paths check first, so nothing overwrites today, but the port does not promise it, and no port contract is written down or tested on both stores.
- **A Keychain refusal reads as a network error.** am-net maps a `SecretError` to `EgressError::Network` (`crates/am-net/src/lib.rs` L826), so a "Deny" in the macOS dialog prints "network refused or failed: network error: keychain error: …".
- **No leak scan exists.** No tool or test scans the app data dir, the runtime folder and the project folder for a canary.

**What already holds, and stays:**
- `SecretString` has no `Debug`, `Display`, `Clone` or serde impls (`secrets.rs` L4-L5), and its `Drop` overwrites its buffer (L17-L24).
- Keys are referenced by `AuthRef` (id only) everywhere but am-net; am-net reads the key after every check, keeps it a `SecretString` until the transport builds a sensitive header (`lib.rs` L172-L193, L1107-L1116), and refuses caller-set credential headers.
- The config writer refuses a file holding a key-shaped value (`crates/am-config/src/checks.rs` L195-L240, `has_secret_prefix`; owner decision c, 2026-11-20; DR-012).
- The Keychain store, read and delete already run on the macOS CI runner and on this Mac in `just check` (`crates/am-e2e/tests/spike/c7_keychain.rs`, service `agentic-manager`, unique `spike-test-canary-*` accounts). The Linux job builds the store and gets "not supported on this platform yet".
- AD-13's own secrets (session ids, CSRF values, CLI token, pairing code) are proven absent from logs, URLs and files by `rule_15_secrets.rs`; they are not `SecretString`s and follow AD-13.

**Approach (recommended; each point names its owner question):**
- **One redaction layer, always on (Q1, Q2).**
  - `am_domain::redaction`: the known key shapes (the one rule `has_secret_prefix` applies today, moved so config checks and redaction share it) and a process-wide registry of secret values.
  - Every `SecretString::new` registers its value (8 characters or more). `register` serves secrets that are not `SecretString`s (AD-26's MCP environment values and AD-45's search secret, in their epics).
  - `redact(text)` replaces every registered value and every key-shaped token with `[redacted]`.
- **Where it is applied (Q2):**
  - the log sink (file and stderr), every field before it is encoded;
  - `audit::append`, for both chains, on `target`, `outcome` and every string in `args`, before the hash (closes DR-025);
  - provider error bodies, before the 2,000-byte cut;
  - every CLI command's stdout, stderr and terminal text, and panic messages;
  - the config writer's secret check, which also refuses a registered value.

  The journal stores model text as produced; its only key path, error text, is redacted at the source, and the leak scan proves the journal clean.
- **Log files (Q3):** a hand-written `tracing` subscriber in am-app writes JSON lines to `<runtime folder>/logs/agentic.log` (0600 in a 0700 folder), rotated at 10 MiB with five files kept. `serve`, `run` and `gate` install it once a project opens. Warnings also go to stderr. With no project open, only stderr is used (the app data dir holds no logs, AD-32). No new crate.
- **The store's contract (Q4):**
  - a new `SecretStore::exists`, which never reads a value (on the Keychain, an attribute-only search), replaces every presence read in `add` and `test`;
  - `set` is create-only: an existing entry is refused with `SecretError::Exists` and left as it is;
  - an empty or padded account id, and an empty value, are refused by every store.

  One contract test suite runs against `FakeSecretStore` on every platform and against `KeychainStore` on macOS.
- **Where a key is opened (no owner question; AD-17 as written):**
  - `SecretString::expose` is renamed `expose_secret`, so a text scan can tell it from AD-13's `CliToken::expose` and `PairingCode::expose`;
  - `cargo xtask check-deps` gains a call-site rule naming the files AD-17 allows;
  - `spike c7`'s round trip moves into `am_secrets::self_test`;
  - a Keychain refusal becomes a worded `EgressError::Keychain` that says nothing was sent.
- **`SecretString` cannot be printed, serialised or cloned:** `compile_fail` doctests in am-domain (run by `just doctest`), and a negative-impl check in a `rule_12` trust test (no new crate). Both are green today, so the red run shows them by mutation (Conflicts 2).
- **The leak scan (Q5):**
  - a scanner in am-testkit searches files for a needle in its raw, base64, hex, percent-encoded and JSON-escaped forms and as any 16-character fragment, plus every key-shaped value. It reports path, offset and form, never the value.
  - **CI:** `rule_12_leak_scan.rs` drives the Account commands and an engine run on canaries, then scans the temporary app data dir, runtime folder and project folder.
  - **The owner:** `just leak-scan` runs the same scanner over their real folders, the key arriving only through a pipe from macOS's `security` tool.
- **The owner's step (Q6, Q7):** at review, on the final story-branch build, before the merge (section "What the owner must do (hitl)").

## Boundaries & Constraints

**Always:**
- **AD-17's materialisation list, exactly:**
  - an Account key is opened only in am-net request building, in am-secrets (stores and returns it without using it), and in AD-15's Account commands (the typed key's trim, *Add*'s stored-key check, the masked last four);
  - the redaction layer holds registered values only to replace them.
- **Redaction is never off.** No setting, flag or environment variable disables it, and no sink writes text that has not passed `redact`.
- **AD-15's Account command rules are unchanged:** real terminal, typed id, hidden prompt, `user.lock`, History and records. Only the presence reads change, from `get` to `exists`.
- **The audit chain still verifies:** redaction happens before the hash, so `agentic audit verify` recomputes from the stored, redacted text. No existing entry is rewritten.
- **Tests first:** every test in the Tests-first list is written and seen red, with its failure logged, before any `src/` change. Guards that are green today are named as guards, and the compile-time guard is also shown red by a logged mutation.
- **No network, no real model and no real key in tests:** FakeSecretStore, recording stores, FakeEgress, FakeLlm and am-e2e's egress rig. The only real-Keychain tests use the service `agentic-manager-test`, account names made from the process id, the time and a counter, and a guard that deletes each entry, even on a panic.
- **One squash commit.** Stop and report if the code nears about 4,000 lines (owner, 2026-11-24).

**Never:**
- **No key in a test file, fixture, log, prompt, History, audit, config, commit or the owner's record.** Canary values only. The owner's real key never appears in chat, on a command line, in an environment variable or in a file.
- **No new crate or dependency** (Q3(b) and Q8(b) would add one; neither is recommended).
- **No change to** AD-13's own secret types, the egress rules, the key-use check, `migrate`'s records or any AD, ticket or register row in this story's tests or code. Sofia and the architect make those after the owner's answers.
- **No scan of exports** (epic 4 story 11 extends the scan to them, as the ticket says).
- **No `agentic` command that reads a key to scan for it** (Q5(c)).
- **No department vocabulary in `crates/`.**

## I/O & Edge-Case Matrix

Canaries (test-only, never real):
- `KEY_A` is key-shaped: `sk-ant-api03-c25canaryA-0123456789abcdefABCDEF`.
- `KEY_C` has no known shape, so only its registration redacts it: `c25plainC-7f3a9e1b2c4d5e6f708192a3b4c5d6e7`.
- `KEY_Q` is `KEY_C` with a `"` and a `\` inside.

Accounts:
- `anthropic-canary` (anthropic, `KEY_A`);
- `compat-canary` (openai-compatible at `https://models.example/v1`, `KEY_C`).

"Nowhere" means: no file under the temporary app data dir, runtime folder or project folder, and no stdout, stderr or terminal text, holds the canary in any form the scanner knows (row 21).

| # | Scenario | Input / State | Expected Output / Behavior | Error Handling |
|---|----------|--------------|---------------------------|----------------|
| 1 | Add, new key | Terminal; `accounts add anthropic-canary --provider anthropic`; id typed; `KEY_A` at the hidden prompt | Added as today. The recording store sees `exists` (never `get`) for presence and exactly one `set`. `KEY_A` is nowhere. | — |
| 2 | Add, registered-only key | Row 1 for `compat-canary` with `KEY_C` | As row 1. `KEY_C` is nowhere, and is redacted wherever text shows it (row 11). | — |
| 3 | Add, entry already held | The store holds `anthropic-canary`; no confirmation for it on this Mac | Presence by `exists`. The stored key is typed once; exactly one `get` (AD-15 *Add*'s stored-key check). No `set`. *(guard on the flow; red on the call counts)* | Mismatch: refused as today |
| 4 | Add, entry appears before the store | Another process stores the id after the prompt | `set` answers `Exists`; the add is refused ("entry changed"); the typed key is discarded; the entry is unchanged; nothing written | Worded refusal |
| 5 | List | Rows 1–2 done | Masked as today (dots and the last four). One `get` per keyed Account, for the masked display. The full canary is nowhere. *(guard)* | — |
| 6 | Test, success | `accounts test anthropic-canary` over the egress rig with a recorded reply | Presence by `exists`. Exactly one `get`, in am-net. `KEY_A` is only in the hop's `x-api-key` credential and nowhere else. Closes DR-087. | — |
| 7 | Test, forced error | The server answers 401 with a body holding `KEY_A` and `KEY_Q` | stderr names the HTTP status and shows `[redacted]` for each. No 16-character fragment of either key is in any output. Exit 1; nothing written. | Worded refusal |
| 8 | Error at the cut | A 401 body of 1,990 bytes, then `KEY_C` (across the 2,000-byte cut) | Redacted before the cut: the kept text holds no fragment of `KEY_C` | — |
| 9 | Keychain refuses | The store answers an error (stands in for Deny, a locked Keychain, or a store failure) on am-net's read | The call fails before any hop. The words say the Keychain did not give the key for the Account and that nothing was sent. Never "network". Zero hops. | Worded refusal |
| 10 | Key shapes | Unregistered `sk-ant-api03-…`, `sk-proj-…` (20+), `ghp_…`, `github_pat_…`, `xoxb-…`, `hf_…`, `AKIA…`, `AIza…` and a PEM private-key block, in a log field, an audit outcome and an error body | Each whole token (and the PEM block) is replaced by `[redacted]`. DR-012's short forms (`sk-short`, `hf_`, `hf_abc`) are left as they are. | — |
| 11 | Registered-only | `KEY_C` and `KEY_Q` in a log message, a log field, an audit target and stderr | Replaced, including inside JSON (each field is redacted before it is encoded). A value under 8 characters is not registered. | — |
| 12 | Audit, both chains | A project `WriteCommand::Audit` and `UserStore::append_audit` whose target, outcome and an `args` value hold `KEY_A` and `KEY_C` | Stored `[redacted]`. `agentic audit export` then `audit verify` passes. Closes DR-025. | — |
| 13 | Log file | A project opened with the sink installed; `tracing::warn!` with `KEY_A`, `KEY_C` and `KEY_Q` in its message and fields | One valid JSON line per event (`at`, `level`, `target`, `message`, `fields`) in `<runtime>/logs/agentic.log`, each canary `[redacted]`. File 0600, folder 0700. The warning also on stderr, redacted. | — |
| 14 | Rotation | Events past 10 MiB | Rolled to `agentic.1.log` … `agentic.4.log`, at most five files kept, every file redacted | — |
| 15 | No project | `accounts`, `validate` or `audit` (no project open) | No log file is created anywhere. Warnings go to stderr only, redacted. | — |
| 16 | Panic | A panic whose message holds `KEY_C` | stderr (and the log, when open) shows `[redacted]` | — |
| 17 | CLI text | A refusal or output that would echo a pasted key (for example `accounts add sk-ant-api03-…` as the id, or `status` printing a step output holding `KEY_C`) | `[redacted]` on stdout, stderr and the terminal | — |
| 18 | Config writer | A user-file write whose new bytes hold a registered value (for example `KEY_C` also given as `--name`) | Refused as a secret-looking value; nothing written. *(Q1)* | Worded refusal |
| 19 | Engine run, real adapter | An engine run whose step uses `AnthropicProvider` on the real `NetEgress` (rig seams; FakeSecretStore with `KEY_A`; a recorded reply), then the same step answered 401 with `KEY_A` in the body | Success: the journal, audit and log hold no key. Failure: the journaled step output names the refusal and shows `[redacted]`. | — |
| 20 | CI leak scan | After rows 1–19's flows, plus `change` and `remove`, in temporary folders | Zero findings for `KEY_A`, `KEY_C` and `KEY_Q`, in every form, and zero unexpected key shapes. The scan saw at least one log, journal (`state.db`, `-wal`), audit (`user.db`) and config file (project files, the user Accounts file, its History; arch Open Questions (7)). | Test fails naming path, offset and form |
| 21 | Scanner positive control | `KEY_C` planted as raw text, in a SQLite row, as base64 (std and URL-safe, three alignments), hex, percent-encoded, JSON-escaped, and as a lone 16-character fragment | Each is found and named by path, offset and form; the value is never printed | — |
| 22 | `SecretString` at compile time | `format!("{:?}")`, `format!("{}")`, `.to_string()`, a `serde::Serialize` bound, `.clone()` | None compiles. *(guard, green today; red by logged mutation)* | Compile error |
| 23 | Call sites | `expose_secret` in a shipped file outside the allowed list | `cargo xtask check-deps` fails naming file and line; the shipped tree passes | Check fails |
| 24 | Store contract | FakeSecretStore (every platform); KeychainStore on macOS under `agentic-manager-test` | missing gives `None`; a set then get round trip (Unicode included); `exists` true or false without reading; a set on an existing entry gives `Exists` with the value unchanged; deleting a missing entry is `Ok`; delete then get gives `None`; ids are isolated; an empty or padded id and an empty value are refused; no error's text holds the value. Off macOS every Keychain call answers `NotSupported`. | Typed `SecretError` |
| 25 | Spike c7 | `am_secrets::self_test()` on macOS | Store, read, refuse-overwrite and delete of a fresh canary, compared inside am-secrets; `agentic spike c7` prints PASS through it. am-app opens no Keychain value. | — |
| 26 | Owner (hitl) | The owner's real Anthropic key, real Keychain, real folders | `accounts add` stores it with no Keychain dialog; `accounts test` streams a reply; the owner's scan finds the key nowhere. Recorded in Implementation Notes; closes DR-067. | — |

</intent-contract>

## Code Map

- **`crates/am-domain`:**
  - `src/secrets.rs`:
    - L12-L14: rename `expose` to `expose_secret`;
    - L8-L10: `new` registers the value with `redaction`;
    - L17-L24: `Drop` adds `std::hint::black_box` after the overwrite (Q8);
    - L26-L32: `SecretError` gains `Exists` and `Invalid(String)`;
    - L34-L39: `SecretStore` gains `exists`, and the module docs state the contract (row 24);
    - the `compile_fail` doctests (row 22).
  - `src/redaction.rs` (new):
    - the known key shapes, moved from `crates/am-config/src/checks.rs` L183-L240 and unchanged in what they match (DR-012);
    - `key_spans`;
    - the registry: `register`, a minimum of 8 characters, longest first, de-duplicated;
    - `redact`, `holds_secret` and the marker `[redacted]`.
  - `src/net.rs` L197-L204: `EgressError` gains `Keychain(String)` (row 9).
  - `src/lib.rs` L100: re-exports.
- **`crates/am-secrets/src/lib.rs`:**
  - `exists` by `CredentialStoreApi::search` with service and user, attributes only. The apple store's `search` sets `load_attributes(true)` and never `load_data` (`apple-native-keyring-store-1.0.2/src/keychain.rs` L254-L289).
  - Create-only `set`: `exists`, then set, otherwise `Exists`.
  - Id and value checks.
  - `self_test()`, which takes c7's round trip from `crates/am-app/src/main.rs` L590-L617.
  - The non-macOS branch (L74-L88) answers `NotSupported` for `exists` too.
- **`crates/am-config/src/checks.rs`:**
  - L195-L240: `has_secret_prefix` delegates to `am_domain::redaction::holds_secret`, which covers the known shapes and registered values;
  - `token_char` and `run_len` (L183-L192) move to am-domain;
  - `walk_secrets` and `text_secrets` are unchanged in shape;
  - `looks_like_a_secret` (`src/lib.rs` L957-L963) keeps its name.
- **`crates/am-store/src/audit.rs`:** L103-L153 `append`: `redact` on `target`, `outcome` and every string value in `args` before `args_text` and the hash. This is the one function both chains use (`user.rs` L256-L296; `lib.rs` L1655-L1663).
- **`crates/am-providers/src/common.rs`:** L159-L171: `redact` the whole body, then cut at 2,000 bytes (row 8).
- **`crates/am-net/src/lib.rs`:**
  - L187-L192 and L1110: `expose_secret`;
  - L822-L827: a `SecretError` becomes `EgressError::Keychain` with the Account named (row 9).
- **`crates/am-app`:**
  - `src/logging.rs` (new):
    - the `tracing::Subscriber` (after `crates/am-e2e/tests/trust/rule_15_secrets.rs` L27-L84): JSON lines, redaction of every field, rotation, modes 0600 and 0700, warnings to stderr;
    - `install_stderr()` and `open_file(layout)`;
    - the panic hook;
    - `Redacting<W: Write>`, line-buffered;
    - `RedactingTerminal` over `am_domain::Terminal`.
  - `src/main.rs`:
    - install stderr logging and the panic hook first;
    - the file sink after `open` in `serve` (L251ff), `run` (L88) and `gate` (L99);
    - `c7` (L590) calls `am_secrets::self_test()`.
  - `src/accounts.rs`:
    - L280 `accounts` wraps `out`, `err` and `ctx.terminal`;
    - L782-L788, L845 and L951: `exists` replaces the presence `get`s;
    - L951-L971: the store relies on `Exists` (row 4);
    - L877, L899-L904 and L1379: `expose_secret`;
    - L1571-L1584: `exists` replaces the presence `get` (DR-087).
  - `src/accounts/change.rs` L377-L380: `expose_secret`.
  - `src/cli.rs` L89 `validate`, L180 `audit`, and `src/run.rs` L824 `run`: wrap `out` and `err`.
- **`crates/am-testkit`:**
  - `src/lib.rs` L626-L666: `FakeSecretStore` gets `exists`, a create-only `set` and the id and value checks;
  - `src/leak_scan.rs` (new): the scanner;
  - `src/bin/leak_scan.rs` (new, single file, `#![forbid(unsafe_code)]`, DR-008): `--needle-stdin`, `--patterns-only`, folders. It prints counts and findings (`~`-relative path, offset, form), never a value. Exit 0 when clean, 1 on findings, 2 on usage.
  - `Cargo.toml`: `base64` and `hex` (workspace crates).
- **`xtask/src/deps.rs`:** a call-site rule beside `call_site_findings` (L238ff), with `ALLOWED_EXPOSE` listing:
  - `crates/am-net/src/lib.rs`;
  - `crates/am-secrets/src/lib.rs`;
  - `crates/am-app/src/accounts.rs`;
  - `crates/am-app/src/accounts/change.rs`;
  - `crates/am-testkit/src/**`.

  Tests (`crates/*/tests/`) are exempt. Later stories add themselves when they build AD-17's other components: the am-store key module (9.10), am-services (AD-45), and am-server's two handlers (5.5).
- **`justfile`:** a `leak-scan` recipe (`cargo run -q -p am-testkit --bin leak-scan -- "$@"`, stdin passed through).
- **`crates/am-e2e`:** the new `tests/trust/rule_12_*.rs` files and their `[[test]]` targets in `Cargo.toml` (`trust_targets.rs` requires one per file).
- **Existing tests that change (supersession, mechanical):**
  - `crates/am-e2e/tests/spike/c7_keychain.rs` L29-L37: "overwrite keeps one entry" becomes "a second set is refused, value unchanged".
  - The ten test `SecretStore` doubles (`accounts_change.rs` L258, `accounts_cli.rs` L1483 and L1718, `accounts_keyless.rs` L301, `accounts_migrate.rs` L425, `user_accounts.rs` L190 and L1275, `rule_09_keyless.rs` L110, `trust/support/egress.rs` L442, am-net's `NoSecrets` at `src/lib.rs` L1258) gain `exists`.
  - Tests that count `get` on `add` or `test` count `exists` for presence; the build names each one in the red run.
  - About fifteen test call sites rename to `expose_secret`. The `rule_15_*` files' `.expose()` calls are AD-13 types and stay.

## Tasks & Acceptance

**Execution:**
- [ ] **Before the build:**
  - the owner answers Q1–Q8, recorded verbatim under Design Notes;
  - if Q1(a): the architect notes in the Structural Seed that redaction's matcher and registry live in am-domain (the AD-17 rule is unchanged);
  - if Q3(b) or Q8(b): the architect writes the Stack rows and the licence check first;
  - fetch main `79244c6`, set the branch `story/2-5` from it, re-check every line reference, and commit the plan there.
- [ ] **Tests first (no `src/` change):** the Tests-first list, the `[[test]]` targets and the supersession edits that only add `exists` to test doubles. Log the red run with each test's failure, and the logged mutation for row 22.
- [ ] **am-domain:** `redaction`, `SecretString` (rename, registration, `black_box`), `SecretStore::exists`, `SecretError` and `EgressError::Keychain`.
- [ ] **am-secrets, am-testkit fakes:** the contract and `self_test`.
- [ ] **am-config:** the shared shapes and registered values in the secret check.
- [ ] **am-store, am-providers, am-net:** audit redaction, the error body, and the Keychain error.
- [ ] **am-app:** `logging`, the main wiring, the CLI wrappers, the presence reads, and c7.
- [ ] **xtask:** the call-site rule.
- [ ] **am-testkit scanner, `just leak-scan`.**
- [ ] **Review and triage, then both CI jobs green.**
- [ ] **Owner hitl step** (section below); the coordinator records the owner's summary in Implementation Notes.
- [ ] **Register (at triage):** close DR-025, DR-067 and DR-087; add the rows under "Deferred".
- [ ] **Size:** one squash commit. If the code nears about 4,000 lines, stop and report.

**Acceptance Criteria:**
- Given each matrix row, when its test runs, then the stores' calls, files, hops, audit entries, log lines and words match the row.
- Given the ticket's verify:
  - the `rule_12` trust tests fail before and pass after (the compile-time row by logged mutation);
  - a canary key added as an Account is in no log, audit entry, journal table or config file (row 20);
  - a forced error that embeds it is redacted (rows 7, 8, 19);
  - printing or serialising a `SecretString` fails to compile (row 22);
  - the Keychain store, read and delete pass on the macOS runner, and the port contract tests pass in the Linux job (row 24);
  - the owner's record shows the real key streamed a reply and the scan found it nowhere (row 26).
- Given the workspace, when `just check` runs, then it is green: the `rule_12_*` files, the golden so-far run and the register check included. Merge only with both CI jobs green after review triage and the owner's record.

## What the owner must do (hitl)

**In short:** answer the questions now. Nothing during the build. About 30 minutes at review, on your own Terminal, with your real Anthropic key and your real Keychain. Nothing is required after the merge. The coordinator never types, sees or stores your key. Every step that touches the key is yours alone.

**Install nothing new.** You need the Rust toolchain and `just` you already use, Apple's built-in `security` tool, Terminal (or iTerm), and your Anthropic key in your password manager. The key must be valid and have a little credit.

### Before the tests (plan approval), about 20–40 minutes

1. **Read** this plan and answer Q1–Q8 (Design Notes). Approving "with the recommended answers" is enough.
2. **No real key or Keychain is needed yet.** The tests and the build use canary values and fake stores only.

### During the build, nothing to do (be aware of one thing)

- `just check` already stores, reads and deletes a canary in your login Keychain on every run (the spike's c7 test). This story adds a few more of these, under the separate service `agentic-manager-test`, with throwaway names.
  - No dialog is expected: the test binary reads only what it created a moment before.
  - If a Keychain dialog does appear during the build, click **Deny** and tell the coordinator. It means a test reached an entry it did not create, which is a bug.
  - If your login Keychain is locked, those tests fail with a Keychain error. Unlock it (log in again) and re-run.

### At review: after review triage and green CI on both jobs, before the merge, about 25–35 minutes

Use the binary built from the final story branch, and do not rebuild between steps R2 and R4. A rebuild makes macOS ask again, which is expected but noisier.

| Step | What you do | Real key or Keychain? | Time |
|---|---|---|---|
| R1 | Build: `cargo build -p am-app --bin agentic`. The binary is `~/Library/Caches/agentic-manager/target/debug/agentic` (below, `agentic`). Stop any `agentic serve` you have running. | No | ~2 min |
| R2 | `agentic accounts add anthropic --provider anthropic`. Read the sentence: calls go to `https://api.anthropic.com`, and the key is kept only in this Mac's Keychain. Type `anthropic` to confirm. Paste your key at the hidden prompt (nothing is shown) and press Return. **Expected:** added, and no Keychain dialog (the binary creates the entry). Then clear the clipboard: `pbcopy < /dev/null`. | **Yes**: real key, real Keychain | ~3 min |
| R3 | `agentic accounts list`. **Expected:** `anthropic` shown with dots and the last four characters only, and no dialog. | Yes (the masked read) | ~1 min |
| R4 | `agentic accounts test anthropic` (default model `claude-opus-5-5`, at most 64 output tokens, about $0.002; or add `--model claude-haiku-5-5`, about $0.0001). **Expected:** a reply streams ("one", "two", "three"), and the endpoint is named. If a macOS dialog asks whether `agentic` may use the `agentic-manager` item, the binary changed since R2: enter your login password and click **Allow**, not Always Allow. | **Yes**: real key, real call, under one US cent | ~3 min |
| R5 (optional) | The Deny check. Run `touch crates/am-app/src/main.rs && cargo build -p am-app --bin agentic`, then `agentic accounts test anthropic`. A dialog appears: click **Deny**. **Expected:** a refusal that names the Keychain and says nothing was sent, with exit 1 and no network words. Run it once more and click **Allow** to see it stream again. | Yes (Keychain dialog) | ~5 min |
| R6 (optional) | To make sure a real log file exists to scan: `agentic serve --project <one of your projects> --no-browser` for a minute, then Ctrl-C. In this version `serve` does not use the key; this only produces `logs/agentic.log`. | No | ~2 min |
| R7 | The leak scan, run from the repository folder: `security find-generic-password -s agentic-manager -a anthropic -w \| just leak-scan --needle-stdin "$HOME/Library/Application Support/agentic-manager" "$HOME/Library/Application Support/agentic-manager-projects" <your project folders…>`. macOS asks whether `security` may use the item: enter your login password and click **Allow**. Never click Always Allow, which would let `security` read it silently from then on. The key travels only through the pipe: never on the command line, in your shell history, the environment or a file. **Expected:** a summary such as `N files, X MB read; needle (from stdin): 0 findings; key shapes: 0 findings`. Fallback with no dialog: `just leak-scan --patterns-only <same folders>` (Q5(b)). | **Yes**: Keychain read by `security`, the scan reads your files locally | ~3–6 min |
| R8 | Paste to the coordinator only R4's outcome (did the reply stream: yes or no, and its first words) and R7's summary lines. Never the key, and never a screenshot of a password dialog. The coordinator writes the owner record into Implementation Notes and closes DR-067; then the squash merge. | No | ~2 min |

**What the scan reads and prints:** it only reads (it never writes, moves or deletes anything), and nothing leaves this Mac. It prints counts and, for any finding, a `~`-relative path, a byte offset and the form found (for example `base64`), never the value. With a finding, stop: do not merge, and tell the coordinator the path and form.

**Why your "logs and journal" cannot hold the key yet, and what the scan still proves:** in this version the real key is used only by `accounts test`, which opens no project store and writes no log file. `agentic run` has no provider until 2.6 and refuses cloud Accounts until 4.18. So R7 proves the key is in none of the app's files (the user Accounts file, the user store and its History and audit, every runtime folder's journal and logs, your project config), and R4 shows the terminal never printed it. The first real-key run comes later. Its scan is a register row (Deferred).

### After the merge, nothing required

- **Optional (Q7):** the spike's older copy of the same key, under the Keychain entry `spike-anthropic`, stays unless you delete it: `security delete-generic-password -s agentic-manager -a spike-anthropic` (about 1 minute; the live spike tests then skip in words).
- **Optional:** confirm no test entries were left: `security find-generic-password -s agentic-manager-test` should answer "could not be found" (about 1 minute).
- **Expect** one Keychain dialog after each rebuild of `agentic`, the first time a build reads the key. "Always Allow" adds only that build. The signed app's behaviour is checked in epic 11 (AD-17).

### What the build proves with fakes, and what needs you

- **Fakes and canaries prove** everything in rows 1–25: every sink redacts, the store contract holds (FakeSecretStore on Linux and macOS, the real Keychain on the macOS runner under `agentic-manager-test`), a key is opened only where AD-17 says, the journal, audit, logs and config hold no canary after the Account commands and a real-adapter engine run, and the scanner finds a planted canary in every form.
- **Only you can prove** (row 26):
  - that a real Anthropic key is accepted and streams a reply through the real egress client;
  - how your Keychain's dialogs behave for this dev binary (Allow and Deny);
  - that your real key is absent from your real folders.

## Plan Change Log

- 2026-11-25, planner: draft for the owner's security stop. No tests or code until Q1–Q8 are answered. Line numbers are on `story/2-10` (`f630d1c`); the build re-checks them on main `79244c6`.
- 2026-11-25, owner: approved with the recommended answers. Q1 is recorded by Winston's docs-only PR first; Q7 and Q8 go in the register.

## Design Notes

### Owner answers (2026-11-25)

**Owner, verbatim:** "Approve 2.5 and 2.4 with the recommended answers. Winston records the Q1 redaction-location note first, in a small docs-only PR. Log Q7 (delete the spike Keychain entry before release) and Q8 (best-effort wiping) in the register. Build 2.5 on Opus now; I'll do its review steps when CI is green. Send me the six curl commands for 2.4 when you're ready for them. Short reports only."

**How the plan takes them:**
- **Q1–Q8:** the recommended answers.
- **Q1:** Winston records in a small docs-only PR that the redaction registry lives in am-domain. That PR merges before this story's tests start.
- **Q7 and Q8:** logged in the register by the same PR.
  - Q7: the spike's `spike-anthropic` Keychain entry is deleted before release (4.13, must close).
  - Q8: best-effort wiping is accepted.
- **Model:** a security story, so its tests, build and reviews run on Opus.
- **Review:** the owner does the review steps once CI is green, before the merge.

### Owner questions (security)

Each question gives the options, the planner's pick and why. Anything that changes an AD, a ticket or the Stack, or adds a dependency, is marked **owner decision**. The planner decided none of them.

**Q1. Where the redaction layer lives, and how a secret gets registered.**
- (a) **In am-domain, always on by construction.**
  - `am_domain::redaction` holds the key-shape matcher (moved from am-config, so config checks and redaction share one rule) and a process-wide registry.
  - Every `SecretString::new` registers its value (8 characters or more). `register(&str)` serves secrets that are not `SecretString`s (AD-26's MCP env values, AD-45).
  - Every sink calls `redact`. am-store and am-providers reach it within AD-4's existing edges (both depend on am-domain), and no constructor changes.
  - The config writer's secret check also refuses a registered value (row 18).
  - **Costs:**
    - a mutable process-wide registry inside the "pure" domain crate;
    - a copy of each secret held for the process's life (AD-17 allows it: the layer "holds registered values only to replace them");
    - the Structural Seed's comment lists "redaction" under `am-secrets/`. **Owner decision:** the architect notes the placement. The AD-17 rule itself is unchanged.
- (b) **A `Redactor` port** in am-domain, implemented in am-secrets, built once by am-app and passed to every sink, with no default:
  - `Store::open` (58 call sites);
  - `NetEgress::new`, and each provider adapter;
  - the log sink and the CLI writers;
  - later am-mcp and am-services.

  This fits AD-4 and the Seed literally. It changes about 60 constructors and their tests. A sink built in a test with a patterns-only stub would hide a missing registration.
- (c) **Patterns only, no registry.** No state, but most OpenAI-compatible keys have no known shape, so they would not be redacted. This is against AD-17's "registered secret values".
- **Pick: (a).** It is the only option where a sink cannot be built without the registry. It needs no constructor churn, and AD-26 and AD-45 get `register` with no new edge. The registry's copies are the cost AD-17 already accepts.

**Q2. What the layer is applied to.** Fixed in every option:
- logs (file and stderr);
- the audit log (both chains, every field, before the hash; closes DR-025);
- CLI stdout, stderr and terminal text, and panic messages;
- provider error bodies at the source (before the 2,000-byte cut).

The open part is the run journal:
- (a) **Sources only.** Error text that can carry a key is redacted where it enters: provider and egress errors now, MCP results in epic 9 under AD-26. Model output, prompts, rows and documents are stored as produced (AD-8). The leak scan proves the journal clean.
- (b) (a), plus the store writer redacts **registered values** (exact matches, no shapes) in every free-text column it writes: step output, prompt parts, Inbox bodies, rows, document versions. This is defence in depth and matches AD-26's wording ("redacted in journal"). It adds about 120 lines across every content path and its taint-at-rest tests.
- (c) (b), plus key shapes everywhere. This alters model content that merely looks like a key (a document that explains key formats, say).
- **Pick: (a).** A model never sees a key, because keys never enter prompts (am-net adds them below the adapter), so the only journal path is error text, and that is closed at its source. (b) stays open for epic 9, when MCP servers can echo registered values. Flag for Sofia: epic 9's MCP stories apply `redact` before journaling (register row).

**Q3. Log files.** No ticket builds the Stack's "tracing JSON to `.agentic/logs/` with rotation"; this story's "redaction layer for tracing" and "leak scan over logs" need it.
- (a) **Build it now, hand-written, no new crate:**
  - a `tracing::Subscriber` in am-app (as `rule_15_secrets.rs` already does in a test), writing JSON lines to `<runtime folder>/logs/agentic.log`;
  - 0600 files in a 0700 folder;
  - rotation at 10 MiB, five files kept;
  - every field redacted before it is encoded;
  - installed by `serve`, `run` and `gate` once a project opens, with warnings also to stderr;
  - no project, no file.

  About 260 lines.
- (b) The same on `tracing-subscriber` and `tracing-appender`. **Owner decision:** two new dependencies (not in the Stack or the lockfile), with the architect's Stack rows and licence and audit check.
- (c) No log files yet: the layer redacts stderr only, and a later story (Sofia names it) builds the files. Every later "the canary is absent from logs" check (9.10, 12.x, 5.x) stays empty until then.
- **Pick: (a).** It builds the Stack row with what is linked, keeps the redaction inside our own formatter, and gives every later leak scan a real log to read.

**Q4. The `SecretStore` contract.**
- (i) **A new port method `exists(account) -> Result<bool>`** that never reads the value. On the Keychain it is an attribute-only search; no dialog is expected, verified on the macOS runner and at R2-R4. It replaces the presence `get`s in `accounts add` (three) and `accounts test` (one; DR-087). AD-17 lets the Account commands read a stored key only for the stored-key check and the masked display, so those reads are outside its list.
- (ii) **`set` becomes create-only:**
  - an existing entry is refused with `SecretError::Exists` and left as it is (AD-17: "otherwise never overwritten"; AD-32: the backup key is "a set on the missing entry that never replaces");
  - `change`'s delete-then-set keeps working;
  - the spike's c7 check "overwrite keeps one entry" is superseded.
- (iii) **Every store refuses** an empty or padded account id (the Keychain treats an empty attribute as a wildcard) and an empty value.
- **Options:** (a) all three; (b) (i) only; (c) none: the contract tests pin today's behaviour, overwrite included.
- **Pick: (a).** It makes the port say what AD-17 and AD-32 already require, and removes four key reads that served only to learn presence.
- **Residual (to accept):** on the Keychain, create-only is a check then a set. Another process of the same user can slip in between, which AD-13's same-user rule accepts.

**Q5. The owner's leak scan: how it gets the key.**
- (a) **`security find-generic-password -s agentic-manager -a anthropic -w | just leak-scan --needle-stdin <folders>`.**
  - Apple's `security` reads the entry after macOS asks for the login password: click Allow, never Always Allow.
  - The key passes only through a pipe, never through argv, the environment, a file or shell history.
  - The scanner is test tooling in am-testkit, not part of the app, so no app component reads the key and AD-17 is unchanged.
  - It searches the exact value and its base64, hex, percent-encoded and JSON-escaped forms, and any 16-character fragment, and runs the key-shape pass in the same run.
- (b) **Patterns only:** no key read and no dialog. It finds any Anthropic-shaped value of 15 or more characters, but not a fragment that has lost its `sk-ant-` prefix.
- (c) **An `agentic` command reads the key from the Keychain and scans.** This adds a place where an Account key is opened. **Owner decision:** an AD-17 change. Not recommended.
- **Pick: (a).** It is the only option that looks for the real key itself, fragments included, without the app learning a new way to read keys. (b) is the fallback if you prefer no dialog.

**Q6. When the real-key step happens, and on which model.**
- **When:**
  - (a) At review, on the final story-branch build, after review triage and green CI, before the squash merge. The owner's record lands in this story's one commit and closes DR-067 there.
  - (b) After the merge, with a documents-only follow-up PR for the record.
- **Model:** the default `claude-opus-5-5` (at most 64 output tokens, about $0.002) or `--model claude-haiku-5-5` (about $0.0001). Either way it is your own key's spend, under one US cent.
- **Account id:** `anthropic`, the id the Company A sample's seats name (AD-17).
- **Pick: (a), with the default model.** The record belongs with the story that the ticket says it verifies, and the default model exercises the default path.

**Q7. The spike's `spike-anthropic` Keychain entry** (your real Anthropic key since 2026-11-20, docs/spike-report.md). It is read only by the live spike tests (`just spike-live`, test code). `agentic spike c1` and `c4` left the binary in 2.2.
- (a) Keep it. Nothing in this story reads it, and it is still in the Keychain, the one place a key may be.
- (b) Delete it after R4 (`security delete-generic-password -s agentic-manager -a spike-anthropic`), so the key sits under one entry. The live spike tests then skip in words.
- **Pick: (a).** It is not this story's to delete, and deleting is yours to choose at any time. Offer Sofia its removal together with the spike's live tests (register row).

**Q8. Memory hygiene of `SecretString`.**
- **Today:** `Drop` overwrites the buffer, which the optimiser may remove as a dead store. Copies outside `SecretString` are never wiped: reqwest's header value, terminal read buffers, and (Q1(a)) the registry.
- (a) Add `std::hint::black_box` after the overwrite (best effort, no new crate) and record the copies as a residual.
- (b) Use the `zeroize` crate in am-domain. It is in the lockfile already, but am-domain may depend only on std, serde, thiserror, jiff and uuid. **Owner decision:** an AD-4 change and a Stack row.
- (c) Leave it as it is.
- **Pick: (a).** AD-17 asks that a key never be printed, stored or sent elsewhere, not that memory be wiped. (b) buys a stronger wipe of one copy out of several.

### Design decisions within the ADs (planner, under the standing rules)

- **`expose` is renamed `expose_secret`.** AD-13's `CliToken::expose` and `PairingCode::expose` keep their names, so the call-site rule's text scan (like 3.3's and 3.6's rules in `xtask/src/deps.rs`) can tell them apart.
- **The allowed files are AD-17's list as built today.** AD-17's other components add themselves when their stories build them: the key module (9.10), am-services (AD-45) and am-server's two handlers (5.5). `crates/*/tests/` is exempt. The live spike tests read `spike-anthropic` from test code.
- **`spike c7` keeps working** through `am_secrets::self_test`. It compares a canary it wrote itself inside am-secrets, so am-app opens no Keychain value.
- **The marker is `[redacted]`.** A value is registered only at 8 characters or more, the same floor DR-012 sets for key shapes. Matches are replaced longest first, and the whole token is replaced, never only its prefix.
- **Log line shape:** one JSON object per line, with `at` (UTC RFC 3339, milliseconds, `Z`), `level`, `target`, `message` and `fields`. Info and above go to the file; warnings and above to stderr. No setting changes redaction.
- **CLI text:**
  - every `cli::*` entry wraps `out`, `err` and the terminal once, so the tests exercise what the owner sees;
  - writers are line-buffered, so a secret split across two writes is still matched;
  - the panic hook prints `agentic: internal error: <redacted message> at <file>:<line>`.
- **`EgressError::Keychain`** carries the store's words, never a value. am-net names the Account, and `accounts test` and runs say "nothing was sent".
- **The scanner:**
  - fragments are 16 characters;
  - base64 is searched at three alignments, standard and URL-safe; hex in both cases; also percent-encoded, JSON-escaped and raw;
  - a trailing newline from stdin is trimmed;
  - paths are printed relative to `~`;
  - it lives in `am-testkit` (dev-only, never in the `agentic` graph) with a `just leak-scan` recipe, not in xtask, so that xtask does not take on am-testkit's dependency graph.
- **The real Keychain contract test** uses `KeychainStore::with_service("agentic-manager-test")` (its doc already names this use), unique account names, and a `Drop` guard that deletes each entry.
- **Exports are out of scope.** `agentic audit export` exists, but the ticket gives exports to epic 4 (4.11 secret-scans team exports). The audit export is built from the audit table, which row 12 redacts.

### Conflicts and readings found

1. **Baseline not fetched.** `79244c6` is not in this clone. Line numbers are on `story/2-10` (`f630d1c`), which #50 squashed; the build re-checks them on main.
2. **"Fail before" cannot hold for the compile-time item.** `SecretString` has had no `Debug`, `Display`, `Clone` or serde since 1.x. Row 22 is a guard, shown red by a logged mutation (a temporary `#[derive(Debug)]`), as 1.1's mutation table did. Every other `rule_12` file is red today.
3. **"Logs" do not exist yet** (Q3). The ticket's leak scan over logs needs the Stack's log files, which no ticket names.
4. **"Journal table"** is reached through the engine with the real Anthropic adapter, not through `agentic run`. The run path wires no provider until 2.6, and refuses cloud Accounts until 4.18.
5. **The owner's "logs and journal"** cannot have met the real key in this version (hitl section), so R7 proves its absence across all of the app's folders. The first real-key run's scan is a register row.
6. **The Structural Seed places redaction in `am-secrets/`;** Q1(a) places its matcher and registry in am-domain (owner decision).
7. **Presence reads in `add` and `test`** fall outside AD-17's per-component list (amended 2026-11-24, after DR-087 was accepted). This story removes them (Q4).
8. **AD-17 lists "exports" in CI's scan;** the ticket gives them to epic 4. The ticket's scope is followed.
9. **AD-26 expects registered MCP env values redacted "in journal".** Under Q2(a) this happens at the source, in epic 9's MCP stories (register row).
10. **`agentic spike c7` is in the release binary** and opened a Keychain value in am-app. It moves into am-secrets.
11. **The ticket's "keyring's macOS Keychain store":** the `keyring` facade is not linked (AD-17: `keyring-core` and `apple-native-keyring-store`). Wording only.
12. **Arch Open Questions item (7)** ("Story 2.5 scans the user Accounts file and user store with the canary") is covered by row 20.

### Deferred (to add to the register at triage)

- **Residual (Q8):** copies of a key outside `SecretString` (reqwest's header value, terminal read buffers, the registry) are not wiped. Target `none`, accepted if the owner accepts Q8(a).
- **Residual (Q4):** the Keychain's create-only `set` is a check then a set, so a same-user race remains (AD-13). Target `none`.
- **Residual:** the layer redacts a key only by registration or known shape. A key split or encoded inside a log line (base64, say) is not redacted; only the scanner looks for encoded forms (AD-11's own note: canary matching is defeated by encoding). Target `none`.
- **Deferred (Q2):** epic 9's MCP stories apply `redact` to MCP results and stderr before journaling, as AD-26 expects. Target: Sofia names the epic 9 story.
- **Deferred:** repeat the owner's leak scan after the first real-key run. The run path sends a cloud key from 4.18 (2.6 refuses before it). Target: `unassigned` (Sofia names 4.18's or 2.6's owner step).
- **Owner question (Q7):** remove `spike-anthropic` together with the live spike tests. Target `owner`.
- **Deferred, optional:** register AD-13's CLI token and session secrets with the layer too (AD-13 does not ask for it). Target `none` unless the owner wants it.

### Register entries folded in

- **DR-025** (1.7: free-text audit fields, no leak-scan layer; Target 2.5): closed by row 12.
- **DR-067** (2.1: no live Anthropic call or real-Keychain add; Target 2.5): closed by the owner record (row 26).
- **DR-087** (2.12: `accounts test`'s presence read; accepted risk): closed by row 6. Since 2026-11-24 it falls outside AD-17's list.
- **Unassigned secrets rows, read and not taken:**
  - **DR-081** (the existence-only Keychain comparison): narrowed, since a key stored by another process before the write is now refused by `Exists` instead of being found by a re-read. "Replaced while a prompt waits" is unchanged, so it stays `unassigned`.
  - **DR-091** (the window between the last stamp check and the send): about which endpoint gets a key, not about a leak. Unchanged.
- **Read and unaffected:**
  - **DR-012:** the shapes are reused unchanged for redaction.
  - **DR-062 and DR-074:** `accounts test` and a missing key are still not audited.
  - **DR-083:** 2.11 runs its own real OpenAI key through the same `just leak-scan`.
  - **DR-188:** keyless Accounts make no Keychain call; `exists` is not called on keyless paths.

### Size (owner: code and test lines separately; stop at about 4,000 lines of code)

| Area | Code | Tests |
|---|---|---|
| am-domain `redaction` (shapes moved), `SecretString`, port, errors | ~270 | ~100 (doctests, unit) |
| am-secrets contract and `self_test`; am-testkit fakes | ~135 | ~240 (`rule_12_secret_store.rs`) |
| am-config delegation; am-store audit; am-providers; am-net | ~50 | ~60 (writer refusal) |
| am-app `logging` (subscriber, rotation, panic hook, redacting writer and terminal), wiring, presence reads, c7 | ~390 | ~730 (`rule_12_redaction.rs`, `rule_12_cli.rs`) |
| am-testkit scanner and `leak-scan` bin (test tooling, in no binary); `just` recipe | ~320 | ~570 (`rule_12_leak_scan.rs`, scanner unit tests) |
| xtask call-site rule | ~70 | ~100 |
| `rule_12_secret_string.rs` | — | ~60 |
| Supersession (test doubles' `exists`, call counts, rename, c7) | — | ~125 |
| **Total** | **~1,235 (range 1,000–1,550)** | **~1,985 (range 1,600–2,400)** |

About 320 lines of the code is test tooling (am-testkit). Q3(b) would cut am-app by about 180 lines and add two crates. Q2(b) adds about 120 lines of code and 200 of tests. Every option stays well under the 4,000-line stop.

### Tests-first list

Each test is written before any `src/` change and run. Its failure is logged in the red run.

| File | Test | Row | Why red today |
|---|---|---|---|
| `crates/am-e2e/tests/trust/rule_12_secret_string.rs` | `a_secret_string_cannot_be_printed_serialised_or_cloned` (negative-impl checks for `Debug`, `Display`, `Serialize`, `Clone`) | 22 | *guard, green today*; red by a logged mutation (`#[derive(Debug)]` on `SecretString` stops the file compiling) |
| `crates/am-domain/src/secrets.rs` (doctests) | four `compile_fail` blocks | 22 | *guard*; the same mutation makes `just doctest` fail |
| `crates/am-e2e/tests/trust/rule_12_secret_store.rs` | `the_fake_store_keeps_the_port_contract` | 24 | does not compile: `exists` and `SecretError::Exists` do not exist; `set` overwrites |
| same, macOS | `the_keychain_store_keeps_the_port_contract` | 24 | does not compile (`exists`) |
| same, not macOS | `every_keychain_call_is_not_supported_off_macos` | 24 | does not compile (`exists`) |
| `crates/am-e2e/tests/trust/rule_12_redaction.rs` | `a_registered_secret_is_redacted_in_logs_audit_and_output` | 11, 13 | does not compile: no `am_domain::redaction`, no `am_app::logging` |
| same | `known_key_shapes_are_redacted_and_short_forms_are_not` | 10 | does not compile |
| same | `the_audit_log_stores_no_secret_and_its_chain_verifies` | 12 | does not compile (registration); the store keeps the canary today |
| same | `a_provider_error_that_echoes_the_key_is_redacted_before_its_cut` | 7, 8 | compiles today (FakeEgress plus the adapters); the body holds `KEY_A` and a fragment of `KEY_C` |
| same | `log_lines_are_json_owner_only_and_rotated` | 13, 14, 15 | does not compile (`am_app::logging`) |
| same | `a_panic_message_is_redacted` | 16 | does not compile (the hook) |
| same | `a_keychain_refusal_says_nothing_was_sent_and_never_network` | 9 | today the error reads "network error: keychain error: …" |
| `crates/am-e2e/tests/trust/rule_12_cli.rs` | `adding_listing_and_testing_a_canary_account_reads_the_key_only_where_ad17_allows` | 1, 2, 3, 5, 6 | the recording store sees presence `get`s in `add` (three) and `test` (one) |
| same | `an_entry_stored_before_the_add_writes_is_never_overwritten` | 4 | does not compile (`Exists`); today a store without the re-read would overwrite |
| same | `a_forced_error_from_accounts_test_shows_no_key` | 7 | stderr holds `KEY_A` today |
| same | `cli_text_never_echoes_a_pasted_key` | 17 | output passes through no redaction today |
| `crates/am-e2e/tests/trust/rule_12_leak_scan.rs` | `a_canary_account_leaves_no_key_in_logs_journal_audit_or_config` | 19, 20 | does not compile: no scanner, no log sink |
| same | `a_failed_run_journals_the_refusal_without_the_key` | 19 | the journaled step output holds `KEY_A` today |
| same | `the_scanner_finds_a_planted_canary_in_every_form` | 21 | does not compile (`am_testkit::leak_scan`) |
| `crates/am-config/tests/writer.rs` | `the_writer_refuses_bytes_holding_a_registered_secret` | 18 | does not compile (`register`); writes today |
| `crates/am-testkit/tests/leak_scan.rs` | `the_command_reads_the_needle_from_stdin_and_never_prints_it` | 21, 26 | the `leak-scan` binary does not exist |
| `xtask/tests/` (beside the 3.3 and 3.6 call-site tests) | `expose_secret_outside_the_allowed_files_fails_check_deps` | 23 | the rule does not exist |
| `crates/am-e2e/tests/spike/c7_keychain.rs` (macOS) | `a_second_set_is_refused_and_the_value_kept` (supersedes the overwrite step) | 24, 25 | today the second set overwrites |

## Verification

- **Iterate:**
  - `cargo nextest run -p am-e2e --test rule_12_secret_store --test rule_12_redaction --test rule_12_cli --test rule_12_leak_scan --test rule_12_secret_string --test trust_targets`;
  - `cargo test --doc -p am-domain`;
  - `cargo nextest run -p am-config -p am-store -p am-providers -p am-net -p am-secrets -p am-testkit`;
  - `cargo nextest run -p am-app` (the supersessions);
  - `cargo nextest run -p am-e2e spike::c7`;
  - `cargo xtask check-deps`.
- **Gate:** `just check` (fmt, clippy `-D warnings`, nextest, doctests, check-deps with the new rule, the other repo checks, the register check, `agentic validate` over `templates/` and `fixtures/`, the golden so-far run). The Linux job runs the FakeSecretStore half of the contract and the "not supported" case.
- **Leak:** rows 20 and 21 are the CI scan. Its positive control makes sure an empty scan is never taken for a pass.
- **Owner (hitl):** R1–R8 at review, before the merge. The record goes in Implementation Notes.

## Implementation Notes

*(Filled in by the build: the owner's answers verbatim, the red run (with row 22's logged mutation), the build, the review triage, the owner record and the Auto Run Result.)*

### Owner record (hitl)

*(Filled in at review from the owner's R8 summary: the date, the build's commit, whether `accounts test` streamed (and its first words), and R7's summary lines. Never the key.)*
