---
title: 'Keys never leave the keychain'
type: feature
ticket: 5
created: '2026-11-25'
status: built
baseline_revision: 'a61fbe9'
after: [2, 12, 14]
route: full
route_source: auto
risk: high
review: quick
review_source: pinned
lenses_ran: [correctness, adversarial-security]
review_loop_iteration: 6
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
- 2026-11-29, manager: rebased onto main `a61fbe9` (#52), and the baseline set to it. Register conflict resolved by keeping DR-197/198 from #52 and DR-199..214 from this story.

## Design Notes

### Owner answers (2026-11-25)

**Owner, verbatim:** "Approve 2.5 and 2.4 with the recommended answers. Winston records the Q1 redaction-location note first, in a small docs-only PR. Log Q7 (delete the spike Keychain entry before release) and Q8 (best-effort wiping) in the register. Build 2.5 on Opus now; I'll do its review steps when CI is green. Send me the six curl commands for 2.4 when you're ready for them. Short reports only."

**How the plan takes them:**
- **Q1–Q8:** the recommended answers.
- **Q1:** Winston records in a small docs-only PR that the redaction registry lives in am-domain. It was recorded first, in #52 (`1a3dce6`), before this story's tests started, and #52 merges on its own CI. The manager changed this note from "merges before the tests" to match the owner's "records … first"; the tests do not depend on its text.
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

### API the tests fix

The Code Map's shape, as the tests call it. A choice the Code Map leaves open is marked *(tester, 2026-11-25)*. The shared rig is `crates/am-e2e/tests/trust/support/rule_12.rs` (canaries `KEY_A`, `KEY_C`, `KEY_Q` exactly as the matrix gives them; Accounts `anthropic-canary` and `compat-canary` at `https://models.example/v1`; a recording Keychain double; `agentic accounts` in process on a real `NetEgress` with the scripted seams of `support/egress.rs`).

**am-domain**
- `SecretString::expose_secret(&self) -> &str` replaces `expose`. `SecretString::new(String)` registers its value with `redaction`.
- `SecretStore::exists(&self, account: &str) -> Result<bool, SecretError>`, with no default body (every store and double implements it; it never returns a value).
- `SecretError::Exists` (a unit variant) and `SecretError::Invalid(String)`. `SecretError` keeps `Debug, PartialEq, Eq`.
- The contract (row 24), on every store:
  - `set` on an existing entry answers `Err(SecretError::Exists)` and leaves the value;
  - `exists`, `get`, `set` and `delete` each answer `Invalid(_)` for an id that is empty, all whitespace, or has whitespace at either end (`" a"`, `"a "`, `"a\n"`, `"\t"`) *(tester, 2026-11-25: every call, since the Keychain reads an empty attribute as a wildcard)*;
  - `set` answers `Invalid(_)` for an empty value, and stores nothing;
  - deleting a missing entry is `Ok(())`; no error's `Display` or `Debug` holds a value.
- `EgressError::Keychain(String)` (row 9). Its `Display` holds "Keychain", the Account's id and "nothing was sent", and never "network" in any case *(tester, 2026-11-25: the words are pinned on `to_string()`, not on the variant's field)*.
- `am_domain::redaction` (a public module):
  - `pub const MARKER: &str = "[redacted]";`
  - `pub fn register(value: &str)`: ignored under 8 characters; kept for the process's life (a dropped `SecretString` stays registered);
  - `pub fn redact(text: &str) -> String`: every registered value and every key-shaped token replaced by `MARKER`, longest match first (a registered `Bearer <key>` goes whole);
  - `pub fn holds_secret(text: &str) -> bool`: a known shape or a registered value;
  - `pub fn key_spans(text: &str) -> Vec<std::ops::Range<usize>>`: byte ranges of whole key-shaped tokens, a PEM private-key block from its `-----BEGIN` line through its `-----END … PRIVATE KEY-----` line; empty for DR-012's short forms.
- Four `compile_fail` doctests on `SecretString` (Debug, Display with `.to_string()`, Clone, `serde::Serialize`).

**am-secrets:** `am_secrets::self_test() -> Result<(), SecretError>` (row 25): a fresh canary stored, read back and compared, a second set refused, then deleted, inside am-secrets; off macOS `Err(SecretError::NotSupported)`, and `exists` answers `NotSupported` too. `KeychainStore::with_service("agentic-manager-test")` is the real-Keychain contract's store.

**am-config:** the writer's secret check refuses a registered value as it refuses a key shape, in `apply` (words hold "secret-looking", never the value) and in `ConfigWriter::for_user_accounts(..).create(..)` (the same words). A value under 8 characters, and a value before it is registered, are written.

**am-store:** `audit::append` redacts `target`, `outcome` and every `args` value before `args_text` and the hash; `hash` (`sha256` in `args`) and every other field are kept as given; `verify_jsonl` and `verify_audit_chain` pass on both chains.

**am-engine (row 19, tester, 2026-11-25):** the refusal is checked on both executors. `am_engine::journal::drive_run` (the spike's journaled executor, which stores a failed call's error as the step's output; the plan's Problem cites its `journal.rs` L258-L276) stores an output that names HTTP 401 and shows `[redacted]`. `am_engine::run::run_plan` stores no output for a failed step (`output: None`), so its returned reason is checked instead: it names 401 and shows `[redacted]`. Both are redacted at the source, the provider's error body.

**am-providers:** the error body is redacted whole, then cut at 2,000 bytes. A body of 1,990 `a`s, then `KEY_C`, then more text keeps exactly the 1,990 `a`s and `[redacted]` (2,000 bytes), in both adapters.

**am-app**
- `am_app::logging` (a public module) *(tester, 2026-11-25: the instance API; the plan names only `install_stderr()` and `open_file(layout)`)*:
  - `pub const LOG_FILE: &str = "agentic.log"`, `pub const ROTATE_AT: u64 = 10 * 1024 * 1024`, `pub const KEPT_FILES: usize = 5`;
  - `pub struct Logger`: `Clone` (clones share the sinks), `tracing::Subscriber + Send + Sync + 'static`;
  - `Logger::new(stderr: Box<dyn std::io::Write + Send>) -> Logger`: stderr only, no file;
  - `Logger::open_file(&self, layout: &RuntimeLayout) -> std::io::Result<()>`: creates `layout.logs()` 0700 (or uses the one there) and appends to `agentic.log` (0600);
  - `pub fn panic_line(info: &std::panic::PanicHookInfo<'_>) -> String`: `agentic: internal error: <redacted message> at <file>:<line>`;
  - `pub fn install_panic_hook()`: the hook writes `panic_line` to stderr and logs it as an `error` event to the current subscriber;
  - `pub struct Redacting<W: Write>`: `Redacting::new(inner: W)`, `impl Write`, `into_inner(self) -> W` (writes the last partial line, redacted); line-buffered, so a value split across two writes is matched; dropping it writes the last partial line, redacted *(tester, 2026-11-25: `flush` is not pinned; a `flush` that writes a partial line would let a value split across two `flush`ed writes through, so the build chooses and says which)*;
  - `pub struct RedactingTerminal`: `RedactingTerminal::new(inner: Box<dyn Terminal>)`, `impl Terminal`; `show` redacts, the rest is the inner terminal's.
  - The wiring `main` uses (`install_stderr()`, a free `open_file(layout)` on the installed logger) is the build's; no test calls it.
- Log line *(tester, 2026-11-25)*: one JSON object per line with exactly the keys `at`, `level`, `target`, `message`, `fields`. `at` is 24 characters, UTC, milliseconds, `Z`. `level` is lowercase (`info`, `warn`, `error`). `fields` is an object; a `&str` or `%display` field is its redacted text as a JSON string. `message` is the formatted message, redacted. Info and above go to the file, debug does not; warnings and errors also go to stderr (the line holds the redacted message), info does not.
- Rotation *(tester, 2026-11-25)*: the size counts what `agentic.log` held when it was opened. Past `ROTATE_AT` the file becomes `agentic.1.log`, `agentic.N.log` becomes `agentic.N+1.log`, `agentic.4.log` is dropped, and a new `agentic.log` (0600) starts: at most five files.
- `cli::accounts`, `validate`, `audit`, `status` and `run` redact their stdout, stderr and (for `accounts`) the terminal: a path or an id holding a key shows `[redacted]`.
- `accounts add`: presence by `exists` (before the sentence and after the id prompt), never `get`; one `get` only for AD-15 *Add*'s stored-key check; the re-read before the store is gone, and `Exists` from `set` refuses with err holding `the Keychain entry for '<id>' changed`, `discarded` and `run the command again`, deleting nothing.
- `accounts test`: presence by `exists` (one call); the key is read only by am-net (one `get`). On a Keychain refusal of that read: exit 1, err holds "Keychain" and "nothing was sent", and nothing printed holds "network" in any case, with zero hops. *(Note for the build: `ProviderError::Egress` prints "network refused or failed: …", so the words need a path that does not go through it; how is the build's.)*
- `accounts list`: one `get` per keyed Account, shown as `••••••••` and the last four.

**am-testkit**
- `am_testkit::leak_scan` *(tester, 2026-11-25 for every name below)*:
  - `pub const FRAGMENT: usize = 16;`
  - `pub struct Needle` (no `Debug`, no `Display`): `Needle::new(value: &str)`;
  - `pub enum Form { Raw, Base64, Hex, Percent, Json, Fragment, KeyShape }`, `Debug, Clone, Copy, PartialEq, Eq`; `Form::name(self) -> &'static str` and `Display` give `raw`, `base64` (standard or URL-safe, any of three alignments), `hex` (either case), `percent`, `json`, `fragment`, `key-shape`;
  - `pub struct Finding { pub path: PathBuf, pub offset: u64, pub form: Form }`, `Debug`, `Display` (holds the form's name, never a value);
  - `pub struct Report { pub files: Vec<PathBuf>, pub bytes: u64, pub findings: Vec<Finding> }`, `Debug`; every regular file under the roots is read once (no symlink followed) and listed in `files`;
  - `Scanner::new(needles: Vec<Needle>) -> Scanner` (the needles and the key-shape pass), `Scanner::patterns_only() -> Scanner`;
  - `Scanner::scan_paths(&self, roots: &[PathBuf]) -> std::io::Result<Report>`, `Scanner::scan_bytes(&self, bytes: &[u8]) -> Vec<(u64, Form)>`;
  - a fragment inside a whole match of the same needle is not reported again: `scan_bytes(b"ab" + KEY_C)` is exactly `[(2, Raw)]`; a raw finding's offset is the needle's first byte.
- The `leak-scan` binary: `[[bin]] name = "leak-scan"`, `path = "src/bin/leak_scan.rs"`.
  - Arguments: exactly one of `--needle-stdin` and `--patterns-only`, then one or more folders. Exit 2 for no folder, neither or both modes, an empty needle (after the one trailing newline is trimmed), or a folder that does not exist.
  - Output: one line per finding holding `~/<path under HOME>`, `offset` and the form's name; a summary holding `<N> files` and the finding counts (`1 finding`, `0 findings`). No value or piece of one (no 16-character fragment, base64 or hex of it).
  - Exit 0 when clean, 1 on any finding.
- `justfile`: a `leak-scan` recipe whose body runs `cargo run … -p am-testkit --bin leak-scan …` with the arguments passed through; `check` does not list it.

**xtask:** `cargo xtask check-deps` fails on `expose_secret` in shipped code outside `crates/am-net/src/lib.rs`, `crates/am-secrets/src/lib.rs`, `crates/am-app/src/accounts.rs`, `crates/am-app/src/accounts/change.rs` and `crates/am-testkit/src/**` (its `bin/` included). The definition `fn expose_secret` in `crates/am-domain/src/secrets.rs` is not a finding; a call elsewhere in am-domain is. `build.rs`, a function value (`SecretString::expose_secret`), an alias import and a call split over lines are found; tests, comments and literals are not. A finding holds `<file>:<line>`, `expose_secret` and `AD-17`.

**Supersession done in tests-first (mechanical):**
- `exists` added to the nine test doubles: `support/egress.rs` `CountingKeychain` (not counted: presence is not a read), `rule_09_keyless.rs` `Recording` (recorded as `exists:<id>`), `accounts_change.rs` `Recording` (recorded), `accounts_keyless.rs` `Recording` (recorded), `accounts_cli.rs` `CountingStore` and `BeforeSet` (delegate), `accounts_migrate.rs` `Recording` (counted as a call), `user_accounts.rs` `CountingStore` (counted apart, as `presence`) and `ChangingStore` (delegates).
- `.expose()` renamed `.expose_secret()` in those same files only (they do not compile until the trait has `exists` anyway).
- Counts that change because presence is no longer a `get`:
  - `user_accounts.rs` `accounts_test_reads_the_key_once_inside_the_egress_client`: 2 gets becomes 1 get and 1 `exists`;
  - `user_accounts.rs` (the user-file write that waits, L1013): `gets >= 1` becomes `presence >= 1` and `gets == 0` (the fake egress reads no key); `test_counting` returns the presence count as a fourth value;
  - `accounts_migrate.rs` (the migrated `cloud` tested, L897): `gets == 1` becomes 0, for the same reason;
  - `accounts_keyless.rs` (a keyed add with an empty key, L1229): "all calls are `get:`" becomes "all calls are `exists:`" (row 1).
- `c7_keychain.rs`: the "overwrite keeps one entry" step is removed; `a_second_set_is_refused_and_the_value_kept` and `the_self_test_round_trips_a_fresh_canary` added (macOS); the off-macOS test also checks `exists` and `self_test`.

**Left for the build (src, or green today):**
- am-net's `NoSecrets` double (`crates/am-net/src/lib.rs` L1258, a `src/` test module) needs `exists`.
- Two test call sites still call `.expose()` and compile today: `crates/am-e2e/tests/trust/rule_16_audit_log.rs` L139 and `crates/am-testkit/tests/fakes.rs` L300; they rename with the src rename.
- A test that `set`s a `FakeSecretStore` entry it already holds will meet `Exists` after the build; the tester found none by reading, and the build names any it meets.

### Red run (tester, 2026-11-25)

**Base:** `c5efa3b` (main `39a7c5a` plus this plan). No `src/` line changed except the four `compile_fail` doctests on `SecretString` (doc-comment lines). No real Keychain, no `security` command, no network: the targets that touch the login Keychain or run `security` (the `spike` target's c7 tests on macOS, `am-app/accounts_tty`, and the new `the_keychain_store_keeps_the_port_contract`) were not run by the tester; they run in `just check` on this Mac and on the macOS runner.

**Row 22, the guard, shown red by logged mutation.** Green today: `cargo nextest run -p am-e2e --test rule_12_secret_string` 1 passed; `cargo test --doc -p am-domain` 18 passed (the four `secrets.rs` `compile_fail` blocks at L10, L15, L21, L26 ok).
- Mutation 1 (the plan's): `#[derive(Debug)]` on `SecretString`.
  - `cargo test --doc -p am-domain`: FAILED, 17 passed, 1 failed: `secrets.rs - secrets::SecretString (line 10) - compile fail`, "Test compiled successfully, but it's marked `compile_fail`."
  - `cargo nextest run -p am-e2e --test rule_12_secret_string`: does not compile, E0283 "cannot infer type of the type parameter `Marker` declared on the trait `ProbeDebug`".
- Mutation 2 (every block and probe): `#[derive(Debug, Clone, serde::Serialize)]` and a `Display` impl.
  - Doctests: 4 failed (lines 10, 15, 21, 26), 14 passed.
  - `rule_12_secret_string`: E0283 for `ProbeDebug`, `ProbeDisplay`, `ProbeToString`, `ProbeSerialize` and `ProbeClone`.
- Reverted (the file is byte-for-byte the doc-only version); both green again.

**Red by assertion (compiles today).** `cargo nextest run -p xtask --test check_deps expose_secret`: `expose_secret_outside_the_allowed_files_fails_check_deps` (row 23) FAILED at "the binary's main (spike c7): must fail": the rule does not exist, so `check-deps` passes a shipped `expose_secret` call.

**Red by compile.** Each target checked with `cargo check -p <crate> --test <target>`. Every error is a pinned API gap (no other error):

| Target | Tests | Rows | Compile errors | Red after it compiles, today's behaviour |
|---|---|---|---|---|
| `am-e2e/rule_12_secret_store` (new) | `the_fake_store_keeps_the_port_contract`; macOS `the_keychain_store_keeps_the_port_contract`; off macOS `every_keychain_call_is_not_supported_off_macos` | 24 | `exists` (E0599 ×6), `SecretError::Exists`, `SecretError::Invalid` ×2, `expose_secret` | `set` overwrites; nothing refuses an empty or padded id or an empty value |
| `am-e2e/rule_12_redaction` (new) | `a_registered_secret_is_redacted_in_logs_audit_and_output`; `known_key_shapes_are_redacted_and_short_forms_are_not`; `the_audit_log_stores_no_secret_and_its_chain_verifies`; `a_provider_error_that_echoes_the_key_is_redacted_before_its_cut`; `log_lines_are_json_owner_only_and_rotated`; `a_panic_message_is_redacted`; `a_keychain_refusal_says_nothing_was_sent_and_never_network` | 7–16 | `am_domain::redaction` and `am_app::logging` unresolved; `EgressError::Keychain`; the rig's `exists` and `expose_secret` | no redaction anywhere: the audit stores `KEY_A` and `KEY_C`; error bodies keep the keys and the cut leaves a fragment of `KEY_C`; no log file; a Keychain refusal reads "network refused or failed: network error: keychain error: …" |
| `am-e2e/rule_12_cli` (new) | `adding_listing_and_testing_a_canary_account_reads_the_key_only_where_ad17_allows`; `an_entry_stored_before_the_add_writes_is_never_overwritten`; `a_forced_error_from_accounts_test_shows_no_key`; `cli_text_never_echoes_a_pasted_key` | 1–7, 17 | the rig's `exists` (E0407, E0599) and `expose_secret` | `add` makes three presence `get`s (`held`, `held_now`, the re-read) and `test` one (DR-087); `set` overwrites the entry another process stored; `accounts test` prints `KEY_A` from a 401 body; `add <key>`, `validate`, `audit verify`, `status` and `run` echo the key in their words |
| `am-e2e/rule_12_leak_scan` (new) | `a_canary_account_leaves_no_key_in_logs_journal_audit_or_config`; `a_failed_run_journals_the_refusal_without_the_key`; `the_scanner_finds_a_planted_canary_in_every_form` | 19–21 | `am_testkit::leak_scan` and `am_app::logging` unresolved; the rig's `exists`, `expose_secret` | no scanner, no log file; the journaled run executor (`am_engine::journal`) stores the failed step's output with `KEY_A` from the 401 body, and `run_plan`'s reason holds it too |
| `am-config/writer` (one new test; 23 green at base) | `the_writer_refuses_bytes_holding_a_registered_secret` | 18 | `am_domain::redaction` unresolved (E0433 ×2) | the writer writes a registered value with no shape |
| `am-testkit/leak_scan` (new) | `the_command_reads_the_needle_from_stdin_and_never_prints_it` | 21, 26 | `CARGO_BIN_EXE_leak-scan` not defined | no `leak-scan` binary, no `just leak-scan` recipe |
| `am-e2e/spike` (30 green at base) | c7: `a_second_set_is_refused_and_the_value_kept`, `the_self_test_round_trips_a_fresh_canary` (macOS) | 24, 25 | `expose_secret` ×2, `SecretError::Exists`, `am_secrets::self_test` | the second set overwrites; there is no `self_test` |

Supersession only (green at base, each test count from `HEAD`); every error is `exists` not on the trait (E0407), `exists` not on `FakeSecretStore` (E0599) or `expose_secret` (E0599):

| Target | Tests at base |
|---|---|
| `am-app/accounts_change` | 31 |
| `am-app/accounts_cli` | 60 |
| `am-app/accounts_keyless` | 30 |
| `am-app/accounts_migrate` | 44 |
| `am-app/user_accounts` | 50 |
| `am-e2e/rule_09_callers`, `rule_09_addresses`, `rule_09_redirects`, `rule_09_requests`, `rule_09_audit_store` (through `support/egress.rs`) | 18, 5, 7, 9, 2 |
| `am-e2e/rule_09_keyless` | 4 |
| **Total** | 260 |

With `am-config/writer` (23) and `am-e2e/spike` (30), 313 tests that were green at base do not compile until the build.

**Everything else (green).** `cargo nextest run --no-fail-fast` per group, with explicit `--test` lists, over every target that compiles and does not touch the login Keychain:
- the default members other than am-app, am-config, am-e2e and am-testkit (xtask included): 633 run, 632 passed, 1 failed (the xtask rule test above, red as intended), 2 skipped (ignored);
- `-p am-config --lib` with its 20 other test targets: 309 passed;
- `-p am-app --lib --bins` with its 16 other test targets (`accounts_tty` left out: it runs `security` on a temporary keychain): 212 passed;
- `-p am-testkit --lib --test fakes`: 16 passed;
- `-p am-e2e`, every target but the 11 above (`trust_targets` and `rule_12_secret_string` included): 301 passed.
- `cargo test --doc -p am-domain -p am-store -p am-engine`: all ok (am-domain 18, the four new blocks included).
- `cargo xtask check-deps`, `denylist`, `fixed-hosts`, `seam-guard`, `check-forbid`, `runtime-paths`, `register`: exit 0 (register prints its existing `(assumed)` warnings).
- `cargo fmt --all -- --check`: clean. `cargo clippy -D warnings` is clean on the compiling new targets (`xtask --tests`, `am-e2e --test rule_12_secret_string`); the rest is checked once they compile.

**Not covered in process (for the reviewer):** `main`'s wiring (stderr logging and the panic hook first, the file sink only in `serve`, `run` and `gate`) has no binary-level test; row 15 is checked through the in-process commands with a stderr-only logger. R6 (owner) produces a real log.

**Test lines:** new files 3,108 (`rule_12_redaction` 944, the shared rig `support/rule_12.rs` 552, `rule_12_leak_scan` 545, `rule_12_cli` 485, `am-testkit/tests/leak_scan.rs` 284, `rule_12_secret_store` 213, `rule_12_secret_string` 85); edits to existing tests 371 added and 41 removed (`xtask/tests/check_deps.rs` +127, `am-config/tests/writer.rs` +78, `c7_keychain.rs` +65 −9, the supersessions +101 −32); the four doctests 26 doc-comment lines; `am-e2e/Cargo.toml` +27. About 3,530 in all, over the plan's ~1,985 (range 1,600–2,400): rustfmt's expansion of the assertions and the shared rig. No code was written.

### Manager-approved test fixes, 2026-11-26

- `rule_12_leak_scan::a_canary_account_leaves_no_key_in_logs_journal_audit_or_config`: the first engine run's reply is `anthropic/c4_notes_txt.sse` (`end_turn`), set before the first `run_one`; `c1_count_stream.sse` is cut before its stop, so `run_plan` failed the step as an unfinished turn.
- `am-app/tests/user_accounts.rs::a_record_that_moves_while_the_key_is_read_drops_the_key_unsent`: `ChangingStore`'s trigger moved from `get` to `exists`, the command's presence check that now stands where its read stood (Q4, DR-087); `get` delegates.

### Round 2 test adjustments (implementer, 2026-11-26)

- `crates/am-domain/src/redaction.rs` module docs: the `key_spans` `compile_fail` doctest is now a passing example (manager decision, 2026-11-26: key_spans stays public (shape-only)); the `settled` and `secret_spans` blocks stay `compile_fail`.
- `xtask/tests/check_deps.rs::the_redaction_helpers_are_named_only_in_am_domain`: the allowed tree also holds am-testkit's leak scanner calling `key_spans` (manager decision, 2026-11-26: key_spans stays public (shape-only)); every refused case is unchanged.

### Implementer notes, review rounds 4 and 5 (2026-11-26)

**Round 4 (S1–S7):**
- **S1 call-site rule** (`xtask/src/deps.rs`, `redaction_check_findings`): the checked names are `redact`, `holds_secret`, `holds_secret_whole`, `StreamRedactor`, `looks_like_a_secret`, `Redacting` and `RedactingTerminal`. An `as` alias or a `pub use` of any of them is a finding in every file, allowed ones included. `Redacting` and `RedactingTerminal` are allowed only in the tester's pinned files (`WRITER_SITES`).
- **`DOMAIN_ROOT`, narrowed rather than dropped:** a plain `pub use` (no `as`) of a checked name in `crates/am-domain/src/lib.rs` is still allowed, because round 2's `the_redaction_helpers_are_named_only_in_am_domain` plants `pub use redaction::StreamRedactor;` there as allowed. A plain re-export keeps the name, so every caller still names it and the call-site rule still sees it; an alias there is a finding.
- **S1 config check:** new `am_domain::redaction::holds_secret_whole` (key shapes, or a registered value whole in any of its forms, never a piece); am-config's `has_secret_prefix` calls it. `holds_secret` keeps its 16-byte pieces (round 3's R1 test pins them). The new name is on the call-site list.
- **S2:** `SecretString::derived(prefix: &'static str, key: &SecretString)`; am-net calls it with `"Bearer "` or `""`. `derived_findings` refuses a `::derived` path outside `am-net/src/lib.rs`. The module doc at `secrets.rs:4` says only `new` registers.
- **S3–S5** (`StreamRedactor` rewritten):
  - a block is held line by line from its header to its end line, a line that cannot be PEM body, or 16 KiB;
  - at the 16 KiB clear the current line's last 1 KiB is kept;
  - `settled` was removed (its `compile_fail` doctest still holds);
  - `flush` returns nothing, since complete lines go out on `push`;
  - at the 64 KiB cap a trailing run of key characters, or a `-----BEGIN` in the last 1 KiB, is held back, and a cut inside a complete match moves to its end.
- **Register:** DR-213 (S6), DR-214 (S7), DR-212 reworded.

**Round 5 (T1–T4):**
- **T1:** after a non-body line ends a held block early, the stream keeps a block-tail state until the block's end line or 16 KiB. Each line goes out at once, redacted, with every run of 16 or more base64 characters replaced by `[redacted]`. The lone-header lines carry no such run, so they come out as written.
- **T2:** a `type`, `const` or `static` item (not `const fn`, not the `'static` lifetime) that names a checked name is a finding in every file, at the name's line.
- **T3:** a bare `derived` token is a finding outside `am-net/src/lib.rs`, `am-domain/src/secrets.rs` (the definition) and `am-config/src/migrate.rs` (its locals). A `::derived` path stays a finding everywhere but am-net.
- **T4:** `HeaderFinder` finds, per chunk, the headers whose block has no end line. It records the chunk's last end line once, uses forward-only searches, and passes over a whole block, which `redact` replaces.

**Round 6 (U1–U3):**
- **U1:** in the block-tail state, a line holding a private-key header (`-----BEGIN` then `PRIVATE KEY-----`) ends the tail without being consumed, so the finder holds the new key as a block of its own.
- **U2:** the T2 item scan ends an item at its first `;` outside all brackets. It skips `const` only when the whole token `fn` follows, when it is a const generic parameter (after `<` or `,`), or when it is `*const`; the `'static` lifetime is skipped as before.
- **U3:** the `StreamRedactor` doc and DR-212 say that for 16 KiB after a lone header, long hex hashes, base64 image lines, paths and URL paths, and words of 16 or more letters come out as `[redacted]`. It fails closed, is bounded, and leaves output without a header unchanged.
- **Note (T3):** `mk!(derived)` inside `crates/am-config/src/migrate.rs` is not flagged, because that file is allowed for its `derived` locals; a `::derived` path there still is.

**Round 7 (owner answer (a), 2026-11-29):**
- `agentic accounts add` and `change` build their confirmation sentence first and refuse, in words that say the sentence cannot be shown in full and that you confirm only what you can read whole, when the redaction layer would change it. The refusal comes before any terminal read, prompt or Keychain call, and nothing is written; a normal sentence is shown in full and unchanged.
- `add` checks both sentences it could show (with and without a held key; the held one needs only a user-store read), so the refusal comes before its `exists` call. It checks the one it shows again just before showing it.
- The check is `shown_whole` in `crates/am-app/src/accounts/change.rs`, a file already on check-deps' `REDACTION_CHECK_SITES`; `accounts.rs` calls it there, so no allow-list is widened.
- `RedactingTerminal::new` stays `pub` (the tester's finding: `rule_12_redaction.rs` builds one), and its shipped callers are limited by `WRITER_SITES`.

### Owner record (hitl)

*(Filled in at review from the owner's R8 summary: the date, the build's commit, whether `accounts test` streamed (and its first words), and R7's summary lines. Never the key.)*

### Review triage, round 1 (manager, 2026-11-26)

Two Opus reviews ran on the built diff: correctness (C) and adversarial security (S). The only blocker is the manager's own test-fix slip.

Held up under attack:
- `SecretString` and `Credential` have no Debug, Display, Clone or Serialize.
- The `Redacting` writer did not leak at any split point, with or without a flush between writes.
- The JSON log escapes its fields. A panic is redacted, and a panic inside the logger does not deadlock.
- Audit entries are redacted before hashing, and `verify` still holds.
- `exists` is attribute-only, and `set` is create-only.
- No keyless path reads a key.
- Logs are written only to the runtime folder.
- The `expose_secret` call-site rule catches `r#`, `#[path]`, `include!` and `cfg(test)`.
- The leak scanner never prints a value.
- 3.4, 3.7, 2.10 and `neutralise` are unaffected.

Fixes for round 2, tests first. The tester writes each test and logs it red; then the implementer fixes it. Both run on Opus.
- **B1 (C blocker; the manager's own slip):** moving `ChangingStore`'s trigger to `exists` turned `a_change_committed_while_the_client_reads_the_key_is_never_sent` red. That test goes through am-net, which calls `get`.
  - Fix: give the double a per-test trigger field (`Exists` for the `test` case, `Get` for the am-net case). That keeps am-net's AD-15 re-check after the key read covered.
- **I1 (S1, C7):** the key-shape matcher is quadratic. A 1 MB `s-s-…` error body takes about 18 minutes.
  - Fix: check the prefix first, and precompute token-run lengths so the scan is O(n).
  - `common.rs` cuts to 2,000 bytes plus a 4 KiB margin, then redacts, then cuts to 2,000.
  - Test: a 1 MB hostile body redacts within a fixed time bound.
- **I2 (S2, C5, C6):** a registered value is matched only raw, whole and without overlaps.
  - Fix: redact any run of 16 or more characters that is a substring of a registered value (16-character windows, as the scanner's FRAGMENT rule). Redact each value's JSON-escaped and Debug-escaped forms. Restart the search after each match, so overlapping copies are caught.
  - Tests: prefix and suffix echoes, `\"`, `\\` and `\/` forms, Debug `?field` output, and overlapping copies.
- **I3 (S3, C4):** `redaction::settled` is a public prefix oracle. A probe recovered a 42-character key in 511 calls, without naming `expose_secret`.
  - Fix: hold back the trailing line, or `max_len − 1` characters, whatever its content. Make `settled`, `secret_spans` and `key_spans` `pub(crate)` behind one streaming-redactor type.
  - An xtask rule refuses those names outside am-domain.
  - Test: the oracle is gone (the hold-back does not depend on content), and the xtask rule is red on a planted call.
- **I4 (S4, C3):** some sinks are not wrapped:
  - `agentic gate`'s out, err and terminal;
  - `serve`;
  - `main`'s `fail()` and its direct `println!` and `eprintln!` calls.
  - Fix: wrap them all. Gate's terminal uses the same terminal wrapper as `accounts`, which depends on the owner's terminal-guard answer.
  - Tests: a step output with a canary is redacted in `gate`, and `serve --project <canary>` is redacted.
- **I5 (S5, C2):** the leak scan silently skips a root that is a symlink, then reports "0 findings" and exits 0.
  - Fix: follow the root itself (canonicalise it), print a file count per root, and exit 2 for a root that yields no files.
  - Test: a symlinked root is scanned, or refused with exit 2.
- **N1 (C8):** log rotation:
  - before writing, compare the open file's inode with the path, and reopen if they differ;
  - on a rotate error, reset `size` and stop shifting the files;
  - correct DR-206's "no line is lost" wording.
- **N2 (S nit):** the log folder and file are checked with `symlink_metadata` and opened with `O_NOFOLLOW` (CWE-59).
- **N3 (S nit):** the stderr warning line goes through `escape_hidden`.
- **N4 (S nit, C10):** `MIN_REGISTERED` rises from 8 to 16, so dummy keys such as `lm-studio` are not registered. That also stops the config check refusing them as substrings.
- **N5 (S nit):** audit `args` object keys, and `Actor::Import { source }`, are redacted too.

Deferred:
- **D1 (C9) → register:** `audit export` to stdout goes through `Redacting`. A pre-2.5 entry holding a key shape is therefore changed in the stream, and `audit verify` on that export then reports a break; `--out` writes raw. Target: epic 4's audit export story.
- **D2 (S nit) → register:** PGP private-key blocks are not matched. Target: 2.8.
- **D3 (S note) → register:** epic 9's `register` of MCP env values from a project config needs a floor and a refusal rule, because a hostile project could register its own host name and blank it out of `egress.blocked` audit entries. Target: epic 9's MCP env story.

Owner question, the terminal guard (AD-15 `release_deps`):
- (a) Allow exactly `logging.rs`'s `RedactingTerminal`, with the guard tightened:
  - its only field is `inner: Box<dyn Terminal>`;
  - each input method's body is the matching `self.inner.<same>(..)` call;
  - `new` is `pub(crate)`;
  - a confirmation sentence that redaction would change is refused rather than masked.
  - The security reviewer checked that the wrapper adds no input source.
- (b) Remove the second `impl Terminal`, and redact inside `OwnerTerminal::show` and the test kit's `FakeTerminal` instead. This needs no guard change, but it reworks the tester's pinned API.

### Red run of review round 2 (tester, 2026-11-26)

Written before any round-2 fix, on the built story (uncommitted, local `story/2-5`). No `src/` line changed except doc comments (I3's three `compile_fail` doctests on `crates/am-domain/src/redaction.rs`'s module docs). No real Keychain or `security`: the c7 tests, `the_keychain_store_keeps_the_port_contract` and `am-app/accounts_tty` were left out of every run. On arrival the 22 `rule_12_*` tests (the real-Keychain one left out) were all green.

**Fixed, not red**
- B1: `am-app/tests/user_accounts.rs`. `ChangingStore` takes a `Trigger` (`Exists` or `Get`) and commits the change on the first call of that kind; every other call is the inner store's. `a_record_that_moves_while_the_key_is_read_drops_the_key_unsent` uses `Exists` (`accounts test`'s presence check); `a_change_committed_while_the_client_reads_the_key_is_never_sent` uses `Get` (am-net's own read, AD-15's re-check after it). Both pass (`cargo nextest run -p am-app --test user_accounts`, the two filtered: 2 passed).

**Red, one line per test**
- I1 `rule_12_redaction::a_hostile_megabyte_redacts_within_a_fixed_bound`: `redact` of 1 MiB of `s-` is not done within 5 s (the key-shape matcher's run length is counted from every `s`). Bound: 5 s rather than 2 s, for a loaded CI runner on a debug build; quadratic is minutes.
- I1, extra, for the manager's triage: `rule_12_redaction::a_hostile_megabyte_of_pem_headers_redacts_within_a_fixed_bound`: 1 MiB of `-----BEGIN ` (no line end) is not done within 5 s either. `pem_blocks` looks for `PRIVATE KEY-----` to the end of the line from every header, so this is quadratic too. The error-body path is safe (cut first), but the log sink and the audit log are not.
- I2 `rule_12_redaction::a_registered_value_never_survives_a_partial_escaped_or_overlapping_echo`: "a prefix echo of 20: key #0 is there (a 16-character fragment)". Only a whole raw copy is matched today. The same test also checks the suffix and middle echoes, the JSON (`\"`, `\\`, `\/`) and `{:?}` forms, overlapping copies, a `?field`, `%field` and `{:?}` log line, and a JSON error body.
- I3 `rule_12_stream` (new target): does not compile, because there is no `am_domain::redaction::StreamRedactor`. Its three tests:
  - `the_stream_redactor_holds_back_by_length_never_by_content`;
  - `a_secret_written_a_character_at_a_time_with_flushes_is_redacted`;
  - `a_registered_value_is_redacted_by_the_stream`.
- I3 doctests: `cargo test --doc -p am-domain` fails 3. `redaction (line 33)`, `(line 37)` and `(line 41)` each say "Test compiled successfully, but it's marked `compile_fail`": `settled`, `secret_spans` and `key_spans` are public.
- I3 `xtask/tests/check_deps.rs::the_redaction_helpers_are_named_only_in_am_domain`: "a path call of settled: must fail". The rule does not exist. The allowed tree passes today: am-domain, a `settled` method and field elsewhere, the public API, tests, comments and literals.
- I4 `am-app/tests/gate_cli.rs::gate_shows_a_step_output_holding_a_key_only_redacted`: the Review's payload is shown raw on the terminal ("the payload is shown redacted" fails).
- I4 `am-app/tests/main_redaction.rs::serve_names_a_project_path_holding_a_key_only_redacted` (new file, runs the binary): stderr reads "agentic: cannot open the project …/sk-ant-api03-c25mainA-…/project: …", raw.
- I4 `main_redaction::a_fail_line_of_main_names_a_key_only_redacted`: `spike c3 --tz <canary>` prints "agentic: unknown time zone sk-ant-api03-c25mainA-…" through `fail()`, raw. No other `main` line could be reached with caller text: the usage lines echo nothing, and `owner_side`'s error names no input.
- I5 `am-testkit/tests/leak_scan.rs::a_symlinked_root_is_scanned_and_an_empty_root_is_refused`: `Scanner::scan_paths(&[<symlink to a folder>])` gives `Report { files: [], bytes: 0, findings: [] }`. The command's exit 1 with a count per root, and its exit 2 for an empty root, follow in the same test.
- N1 `rule_12_redaction::a_log_moved_by_another_rotation_is_reopened_at_its_path`: after another process moved `agentic.log` to `agentic.1.log`, the next line went into the moved file ("the live file is made again at its path" fails).
- N1 `rule_12_redaction::a_failed_rotation_keeps_writing_and_shifts_nothing`: with `agentic.4.log` a non-empty folder, every line after the failed rotation is dropped ("line 5 lands in agentic.log" fails). The line that met the failure is not pinned.
- N2 `rule_12_redaction::a_symlinked_log_folder_or_file_is_refused_and_never_followed`: `open_file` accepts a `logs` symlink ("a symlinked logs folder is refused" fails). Today it also chmods the link's target and writes through it.
- N3 `rule_12_redaction::a_stderr_warning_is_one_line_with_no_control_characters`: stderr held 3 lines, with the raw `\u{1b}[31m` and the bell.
- N4 `rule_12_redaction::a_value_under_sixteen_characters_is_never_registered`: `MIN_REGISTERED` is 8, not 16.
- N4 `am-config/tests/writer.rs::a_short_registered_value_is_not_refused_by_the_secret_check`: "Runs on the lm-studio server." is refused as "secret-looking value in 'description'".
- N5 `rule_12_redaction::audit_arg_keys_and_an_import_source_are_redacted`: "the project audit export: key #0 is there (whole)". `args` keys and `Actor::Import { source }` are stored raw.

**API pinned this round** *(tester, 2026-11-26)*
- `am_domain::redaction::StreamRedactor`:
  - methods: `new()`, `Default`, `push(&mut self, &str) -> String`, `flush(&mut self) -> String`, `finish(self) -> String`;
  - each returns redacted text that may go out now;
  - a complete line goes out on `push`;
  - two texts of equal length, line ends and character classes give back equal lengths from each call, whether or not the tail begins a registered value;
  - a registered value or a key shape written one character at a time, with a flush after each, comes out as one `[redacted]`.
- `settled`, `secret_spans` and `key_spans` are not callable outside am-domain. `holds_secret`, `redact`, `register`, `MARKER` and `MIN_REGISTERED` stay public; `MIN_REGISTERED == 16`.
- `redact` (I2) replaces:
  - any run of 16 or more characters that is a piece of a registered value;
  - each value's JSON-escaped forms (with `\/` too) and its `{:?}` form;
  - overlapping copies, leaving no character of them.
- `redact` and `holds_secret` on 1 MiB of `s-` take under 5 s. The error-body path keeps at most 2,000 bytes: the body's start.
- `Logger` (N1–N3):
  - a line after the file was moved goes to `logs/agentic.log` at its path (0600);
  - a failed rotation leaves the later lines in `agentic.log`, and `agentic.1–3.log` and the obstacle as they were;
  - `open_file` returns `Err` for a symlinked `logs` or `agentic.log`, writing nothing through it and changing no mode;
  - a stderr warning is exactly one line, with no control character, and its words stay.
- Audit (N5): `args` object keys and `Actor::Import { source }` are redacted before the hash; both chains verify.
- `leak-scan` (I5):
  - `scan_paths` follows a root that is a symlink to a folder;
  - the command prints, per root, a line holding the root (`~/…`) and its count (`2 files`, `1 file`);
  - it exits 2 for a root that yields no file (also beside another root, through a symlink, or with `--patterns-only`).
- xtask (I3): a finding names `<file>:<line>` (or the file, for the import-then-call form) and the helper's name; am-domain is never a finding.
- Superseded from round 1: `key_spans` is no longer public. `known_key_shapes_are_redacted_and_short_forms_are_not` now checks the whole token through `redact` and the short forms through `holds_secret`.

**For the implementer and the manager**
- am-testkit's scanner calls `am_domain::redaction::key_spans` (`crates/am-testkit/src/leak_scan.rs` L328) for its key-shape pass, so I3's `pub(crate)` and the xtask rule meet it. Neither test pins am-testkit either way. Its key-shape pass needs another public way to find shape offsets, which is the manager's call.
- The PEM-header test above is beyond the triage's list; the manager decides whether round 2 takes it.
- The terminal guard and `RedactingTerminal`'s shape are not tested this round (owner question (a) or (b)). Gate's test reads only what `FakeTerminal` shows, so it holds under either.

**Everything else (green).**
- Command: `cargo nextest run --no-fail-fast` with the filter `not (test(keychain_store_read_delete_with_canary) | test(a_second_set_is_refused_and_the_value_kept) | test(the_self_test_round_trips_a_fresh_canary) | test(the_keychain_store_keeps_the_port_contract) | binary(accounts_tty))`.
- Every default member but am-e2e: 1,420 run, 1,413 passed, 7 failed. Six are this round's red tests above. The seventh is the known terminal-guard red, `xtask::release_deps the_only_terminal_outside_the_test_kit_is_the_owners_real_one` (waits on the owner's (a) or (b)).
- am-e2e, every target but `rule_12_stream` (which does not compile): 393 run, 384 passed, 9 failed, all this round's red tests above.
- `cargo test --doc -p am-domain -p am-store -p am-engine`: only the three I3 doctests fail.
- `cargo xtask` `check-deps`, `check-forbid`, `denylist`, `runtime-paths`, `fixed-hosts`, `seam-guard` and `register`: exit 0.
- `cargo fmt --all -- --check`: clean.
- `cargo clippy -D warnings` is clean on every changed target that compiles (am-e2e `rule_12_redaction`, `trust_targets`; am-app `gate_cli`, `main_redaction`, `user_accounts`; am-config `writer`; am-testkit `leak_scan`; xtask's tests).

**Test lines this round:** about 1,160.
- `rule_12_redaction` +503 (and the round-1 shape test's `key_spans` check rewritten);
- `rule_12_stream` 153 (new) and its `[[test]]` target (+6);
- `main_redaction` 107 (new);
- `check_deps` +126; `leak_scan` +94; `gate_cli` +46; `writer` +44;
- the B1 double (+45 −30);
- the doctests (17 doc-comment lines).

### Review triage, round 2 (manager, 2026-11-26)

A focused Opus re-review found I1, I3's internals, I4, I5, N1, N3, N4 and N5's verification sound. But I2's 16-byte windows turned the public `holds_secret` and `redact` back into the oracle that I3 removed: in-process code can rebuild a key one character at a time without naming `expose_secret`. The probe registered `Bearer <key>`, as `header_value` does, and recovered a 56-character key in 1,890 calls. It also found a timing difference.

Fixes for round 3, tests first, on Opus:
- **R1 (important):**
  - `header_value` no longer registers `Bearer <key>`; the key itself is already registered. This also removes a global write-lock on every request.
  - A `check-deps` call-site allow-list, like the one for `expose_secret`: `redact`, `holds_secret`, `StreamRedactor` and `am_config::looks_like_a_secret` may be called only from the named sink and check files. Any other call site is a finding.
  - The 16-byte window stays, because row 7 requires that no fragment of 16 bytes or more survives. The call-site rule is the control, as it is for `expose_secret`.
- **R2:** `StreamRedactor::push` skips `settled` unless the push contains `\n` or a PEM block is held. The held text is capped at 64 KiB; past the cap it is redacted and sent out, which fails closed. Test: 40,000 eight-byte pushes finish within a fixed bound.
- **R3 (N5):** when two audit `args` keys collide after redaction, the second gets a suffix (`[redacted]#2`). Nothing is dropped.
- **R4 (I5):** when the leak scan has a finding and also an empty root, the exit code is 1.

Deferred:
- **R5 → register:** N2's check-then-open uses `O_CREAT` before the check. A same-user swap can create an empty 0600 file at the symlink's target, or block on a FIFO. This is accepted under AD-13; `O_NOFOLLOW` is barred in am-app by 3.19's guard.
- **R6 → register (2.8):** I2 does not match case variants, percent-encoded forms or double-escaped JSON.

### Red run of review round 3 (tester, 2026-11-26)

These tests were written before any round-3 fix, on the round-2 build (uncommitted, local `story/2-5`). Rules held:
- no `src/` line changed;
- no real Keychain and no `security`: the c7 tests, `the_keychain_store_keeps_the_port_contract` and `am-app/accounts_tty` were filtered out of every run;
- the terminal guard was not touched.

On arrival, every round-1 and round-2 test was green except the known guard red. That covers the 23 `rule_12_*` tests, the five round-2 tests in `rule_12_stream`, `main_redaction`, `gate_cli`, `leak_scan` and `writer`, and the I3 doctests.

**Red, one line per test**
- R1 `rule_12_redaction::a_bearer_header_value_is_not_registered_apart_from_its_key`: fails "`Bearer ` and the key's first 9 characters is no secret".
  - After a real keyed request (am-net on the scripted seams; the hop carried `Bearer <KEY_C>`), `holds_secret("Bearer " + KEY_C[..9])` is true, because `header_value` registered `Bearer <key>`.
  - 9 is the first length that can fail: `Bearer ` is 7 bytes, so with the first 8 key characters the probe is 15 bytes, under the 16-byte piece, and false either way. The test checks 8 to 15.
  - The key itself still has to be found and redacted as a whole or as a 16-byte piece.
- R1 `xtask/tests/check_deps.rs::the_redaction_checks_are_called_only_from_their_sink_and_check_files`: fails "a tool: must fail", because the rule does not exist.
  - The allowed tree passes today.
  - The refused cases:
    - a tool;
    - another am-app file (`run.rs`);
    - `accounts.rs`;
    - an import of `StreamRedactor`;
    - the server;
    - a renamed import;
    - a call through the module;
    - a function value;
    - am-domain beside the definition (`llm.rs`);
    - `build.rs`.
- R2 `rule_12_stream::forty_thousand_small_pushes_finish_within_a_bound_and_hold_at_most_64_kib`: 40,000 eight-byte pushes (one run of key characters, no line end) are not done within 2 s. Each `push` reads the whole held text, and that text grows without a cap.
- R2 `rule_12_stream::a_held_unfinished_pem_block_past_the_cap_goes_out_redacted`: fails "the held block went out redacted". An unfinished block is held back for good: nothing has gone out after 68 KiB of it.
- R3 `rule_12_redaction::audit_arg_keys_that_collide_after_redaction_are_both_kept`: the keys are `["[redacted]", "account"]`. The second `[redacted]` key, and its value, are dropped.
- R4 `am-testkit/tests/leak_scan.rs::a_finding_beside_an_empty_root_exits_one`: the command exits 2 (empty root), although it printed a finding.

**The allow-list R1 pins (grep of `crates/*/src` and `xtask/src`, 2026-11-26).** These are the shipped files that name `redact`, `holds_secret`, `StreamRedactor` or `looks_like_a_secret`:
- the definitions: `crates/am-domain/src/redaction.rs` (`redact`, `holds_secret`, `StreamRedactor`) and `crates/am-config/src/lib.rs` (`looks_like_a_secret`);
- am-app:
  - `crates/am-app/src/logging.rs` (`redact`, `StreamRedactor`);
  - `crates/am-app/src/main.rs` (`redact`);
  - `crates/am-app/src/gate.rs` (`redact`);
  - `crates/am-app/src/key_use.rs` (`looks_like_a_secret`);
  - `crates/am-app/src/accounts/change.rs` (`looks_like_a_secret`);
- `crates/am-config/src/checks.rs` (`holds_secret`);
- am-providers: `crates/am-providers/src/common.rs`, `crates/am-providers/src/anthropic.rs` and `crates/am-providers/src/openai_compat.rs` (`redact`);
- `crates/am-store/src/audit.rs` (`redact`).

A site is allowed by its file. Tests, comments and literals are not shipped. A finding names `<file>:<line>` and the name. am-domain outside `redaction.rs` is not on the list. am-testkit is in neither set, since it calls none of the four today.

**API pinned this round** *(tester, 2026-11-26)*
- `holds_secret("Bearer " + key[..k])` is false for k from 8 to 15 after a keyed request. A 16-byte piece of the key, with or without `Bearer `, is still a secret and still redacted.
- `StreamRedactor`:
  - 40,000 pushes of 8 bytes take under 2 s (a debug build);
  - after every push, what was pushed less what came out is at most 64 KiB;
  - text with no secret comes out unchanged;
  - an unfinished PEM block held past 64 KiB comes out with `[redacted]`, and no line or header of it.
  - What follows the cap, once the block's `-----BEGIN` line is gone, is not pinned. A block over 64 KiB that keeps coming is a residual for the manager to log.
- Audit `args`: keys that collide after redaction are kept as `[redacted]`, `[redacted]#2`, …, each with its own value; both chains verify.
- `leak-scan`: a finding exits 1 even beside an empty root. The empty root is still named with `0 files`, and the finding line is printed.

**Everything else (green).** Run with `cargo nextest run --no-fail-fast` and the same Keychain filter as round 2:
- every default member but am-e2e: 1,422 run, 1,419 passed, 3 failed. Two are this round's red tests (R4 and the R1 xtask test); the third is the known terminal-guard red, `xtask::release_deps the_only_terminal_outside_the_test_kit_is_the_owners_real_one`;
- am-e2e, every target (`rule_12_stream` compiles now): 400 run, 396 passed, 4 failed, all this round's (R1, R2 ×2, R3);
- `cargo test --doc -p am-domain -p am-store -p am-engine`: all ok;
- `cargo xtask` `check-deps`, `check-forbid`, `denylist`, `runtime-paths`, `fixed-hosts`, `seam-guard` and `register`: exit 0;
- `cargo fmt --all -- --check`: clean;
- `cargo clippy -D warnings` on the changed targets (am-e2e `rule_12_redaction` and `rule_12_stream`, am-testkit `leak_scan`, xtask's tests): clean.

**Test lines this round:** about 455.
- `rule_12_redaction` +148;
- `rule_12_stream` +76;
- `leak_scan` +33;
- `check_deps` +198.

### Review triage, round 3 (manager, 2026-11-26)

A focused Opus re-review found R3 and R4 sound. R1 and R2 have gaps. Even with the `Bearer` form gone, a key's public prefix plus `redact` recovered a 73-character key in about 190,000 calls (63 ms). The call-site rule is therefore the only control, and wrappers get around it.

Fixes for round 4, tests first, on Opus:
- **S1 (important): wrappers dodge the call-site rule.**
  - Refuse `as` aliases and `pub use` of the four checks in every file, allowed ones included. This copies 3.4's `resolve_findings`. Drop the `DOMAIN_ROOT` exemption.
  - Add `Redacting`, `Redacting::new` and `RedactingTerminal` to the checked names, allowed only in the files that use them today.
  - The config check (`holds_secret` in am-config's loader, row 18) matches whole registered values only, not 16-byte pieces, so `load_with` gives no piece oracle.
  - Tests:
    - a re-export or alias in an allowed file is a finding;
    - a `Redacting::new(Vec::new())` outside its files is a finding;
    - the config check ignores a 16-byte piece.
- **S2 (important): `SecretString::derived` is unguarded.**
  - It becomes `derived(prefix: &'static str, key: &SecretString)`, so only an existing secret can go in.
  - An xtask rule allows it only in `am-net/src/lib.rs`.
  - Correct the module doc at `secrets.rs:4`.
  - Tests:
    - a `derived` call outside am-net is a finding;
    - a raw string cannot be passed in (compile_fail).
- **S3 (important): the PEM drop is unbounded and may never resume.**
  - A held or dropped block ends at the first complete line that cannot be PEM body: any line that is not base64 alphabet, a `Name: value` header or blank. A size bound (16 KiB) is the backstop.
  - On the clear, keep the text after the last `\n` (bounded), so an end line split across writes is still seen.
  - Tests:
    - a lone `-----BEGIN … PRIVATE KEY-----` followed by normal lines lets the normal lines out (a real body stays redacted);
    - an end line split across the clear is still found.
- **S4 (nit): the cap leaks a token split across it.** At the cap, hold back the trailing run of key characters, or a partial `-----BEGIN`, up to a bound.
  - Test: a key-shaped token split across the cap comes out redacted.
- **S5 (nit): cost while a block is held.** Scan only the new text for the end line.
  - Test: 100,000 eight-byte lines with a block held finish within a bound.

Register:
- **S6:** the sink read-back residual. An allowed sink file can still read its own redacted output back, for example a `Redacting` over a buffer, and so test guesses; the measured cost was about 190,000 calls (63 ms) for a 73-character key. The control is the call-site rule plus code review. Kind: owner question. Target: owner. Must close: no (assumed).
- **S7:** keys of 9 to 15 characters are no longer covered by a registered `Bearer <key>` (N4 sets the floor at 16). Kind: accepted risk. Target: none.

### Red run of review round 4 (tester, 2026-11-26)

Written before any round-4 fix, on the round-3 build (uncommitted, local `story/2-5`). I read the reviewer's probe (`scratchpad/probe/probe.rs`, cases 1–6) and dodge tree (`scratchpad/tree/`) for the exact forms.

Rules held:
- no `src/` line changed except doc comments (S2's five doctests on `SecretString`);
- no real Keychain and no `security`: the c7 tests, `the_keychain_store_keeps_the_port_contract` and `am-app/accounts_tty` were filtered out;
- the terminal guard was not touched.

On arrival every round-1 to round-3 test was green, except the known guard red.

**Red, one line per test**
- S1 `xtask/tests/check_deps.rs::a_re_export_alias_or_writer_of_the_checks_is_a_finding_even_in_an_allowed_file`: fails "a re-export under another name in an allowed file: must fail". `pub use am_domain::redaction::holds_secret as is_clean;` in `am-config/src/lib.rs` passes today. The allowed tree passes today (today's sites with their plain `use` imports, a test, comments, literals). The refused cases:
  - that re-export;
  - `pub use redaction::redact as scrub;` in am-domain's `lib.rs` (the `DOMAIN_ROOT` exemption);
  - a plain `pub use …::redact;` in `am-store/src/audit.rs`;
  - a private `as` alias in `am-config/src/checks.rs`;
  - a `StreamRedactor as Lines` alias in `am-app/src/logging.rs`;
  - `Redacting::new(Vec::new())` read back in `am-app/src/egress.rs`;
  - `RedactingTerminal::new` in `am-app/src/run.rs`;
  - `use crate::logging::Redacting;` in `am-app/src/spike.rs`.
- S1 `am-config/tests/writer.rs::the_config_check_flags_a_whole_registered_value_never_a_piece` (row 18): through `am_config::load_with`, a seat description holding a 16-byte piece of a registered value is a "secret-looking value in 'description'" error. A description holding the whole value is still flagged (that half passes today). Through the writer, a 20-byte piece must be written and the whole value refused.
- S2 `xtask/tests/check_deps.rs::secret_string_derived_is_called_only_in_am_net`: fails "another file of am-app: must fail"; the rule does not exist. The allowed tree passes today:
  - the definition;
  - am-net's `header_value`;
  - the local `derived` in `am-config/src/migrate.rs`;
  - a test, comments and literals.
  The refused cases:
  - `am-app/src/run.rs`;
  - the server;
  - an alias `Key::derived`;
  - a function value;
  - `am-secrets/src/lib.rs`;
  - am-domain beside the definition.
- S2, doctests on `SecretString` (`cargo test --doc -p am-domain`: 2 failed):
  - `secrets.rs (line 54)` (the new signature in use: `derived("Bearer ", &key)`) fails with E0061, "this function takes 1 argument but 2 arguments were supplied";
  - `(line 60)` (`compile_fail`: `derived(String::from(…))`) "compiled successfully".
- S3 `rule_12_stream::a_lone_pem_header_does_not_swallow_the_lines_after_it` (probe case 2): 0 of the 5,000 ordinary lines after `attacker: -----BEGIN RSA PRIVATE KEY-----` came out ("every ordinary line after the header comes out": left 0, right 5000). The held block swallowed them all.
- S3 `rule_12_stream::a_pem_block_past_the_16_kib_bound_ends`: nothing comes out after 17 KiB of an unfinished block and 200 more base64-looking lines ("the stream resumes after the bound" fails).
  - Note (story 4.41, 2026-12-19): by the owner's decision on DR-212 (must close before v0.1; "a PEM block over 16 KiB gets the same base64-redacting tail as PGP"), this test now expects those 200 lines as `[redacted]` and only the log line after them as written: past the bound a PEM block keeps a base64-redacting tail until its end line or 1 MiB. An owner decision, not a weakening.
- S3 `rule_12_stream::an_end_line_split_across_the_clear_is_found_and_streaming_resumes` (probe case 3): the end line split as `-----EN` | `D RSA PRIVATE KEY-----` across the clear is lost, so "after the block: visible" never comes out.
- S4 `rule_12_stream::a_key_shaped_token_split_across_the_cap_comes_out_redacted` (probe case 4): split after 8 characters, a 16-character piece of the `ghp_` token comes out.
- S4 `rule_12_stream::a_pem_header_split_across_the_cap_still_redacts_the_block` (probe case 5): split as `-----BEGIN PR` | `IVATE KEY-----` inside one JSON line, the block's body comes out.
- S5 `rule_12_stream::a_hundred_thousand_short_lines_after_a_block_header_finish_within_a_bound` (probe case 6): 100,000 pushes of `AAAAAAA\n` after a block header are not done within 5 s.

**Green on arrival (guards)**
- `rule_12_stream::a_real_pem_body_stays_redacted_and_the_stream_resumes_after_it`: a block with `Proc-Type`/`DEK-Info` headers, a blank line, 40 body lines and its end line stays redacted. This holds pushed whole and in 7-byte pieces (its end line split across pushes), and the lines after it come out.
- Three of S2's doctests (`compile_fail`): `derived("Bearer ", "<&str>")`, `derived("Bearer ", <String>)` and a non-`'static` prefix. Today they fail on the arity; after the change they fail on the types.

**Superseded (a round-3 test of mine).** `rule_12_stream::a_held_unfinished_pem_block_past_the_cap_goes_out_redacted` pinned "no line of the block" for a block over 64 KiB. S3's 16 KiB bound ends such a block, and the body pushed after the bound may stream out. Each body line now has its own text, and the test pins `[redacted]`, no header, and no line of the first 16 KiB. It stays green.

**Not tested: review only (S1).** A trait impl or a `macro_rules!` wrapper inside an allowed file is not caught by a text rule; this is the reviewer's tree, `am-store/src/audit.rs`'s `Scrub` and `oracle!`. The same holds for an allowed sink reading back its own redacted output, such as the `Redacting` over a `Vec` in `run.rs` (S6). Code review is the control. No test was written that could not fail.

**Not pinned: where the clear falls.** The new design ends a block at 16 KiB, so the cap's clear may no longer be reachable in the probe's case 3. The test keeps the probe's exact pushes and pins only the result: the end line is found or the block ended, the lines after it come out, and the block's start never does.

**Lists pinned (grep of `crates/*/src`, 2026-11-26)**
- `Redacting`: `crates/am-app/src/logging.rs` (definition), `accounts.rs`, `cli.rs`, `gate.rs`, `run.rs` and `main.rs`.
- `RedactingTerminal`: `crates/am-app/src/logging.rs` (definition), `accounts.rs` and `gate.rs`.
- `SecretString::derived`: `crates/am-domain/src/secrets.rs` (definition) and `crates/am-net/src/lib.rs` (`Credential::header_value`). Another item named `derived` (a local, as in `am-config/src/migrate.rs`) is not a finding.

**API pinned this round** *(tester, 2026-11-26)*
- `SecretString::derived(prefix: &'static str, key: &SecretString) -> SecretString`.
- check-deps findings name `<file>:<line>` and the checked name (`holds_secret`, `redact`, `StreamRedactor`, `Redacting`, `RedactingTerminal`, `derived`).
- The config check, through `load_with` and the writer, flags a whole registered value and no 16-byte piece of one.
- `StreamRedactor`:
  - a line that cannot be PEM body ends a held block;
  - `Name: value` headers and a blank line do not end it;
  - a block ends at 16 KiB and streaming resumes;
  - the end line is found across pushes;
  - at the 64 KiB cap a key-shaped token, or a `-----BEGIN` split across it, still comes out redacted;
  - 100,000 short lines after a header take under 5 s.

**Everything else (green).** Run with `cargo nextest run --no-fail-fast` and the same Keychain filter:
- every default member but am-e2e: 1,425 run, 1,421 passed, 4 failed. Three are this round's (S1 ×2, S2); the fourth is the known guard red, `xtask::release_deps the_only_terminal_outside_the_test_kit_is_the_owners_real_one`;
- am-e2e, every target: 407 run, 401 passed, 6 failed, all this round's (S3 ×3, S4 ×2, S5);
- doctests: am-domain fails only the two S2 doctests; am-store and am-engine are ok;
- `cargo xtask` `check-deps`, `check-forbid`, `denylist`, `runtime-paths`, `fixed-hosts`, `seam-guard` and `register`: exit 0;
- fmt: clean;
- clippy `-D warnings` on the changed targets: clean.

**Test lines this round:** about 590.
- `rule_12_stream` +244 (and the R2 test superseded);
- `check_deps` +249;
- `writer` +63;
- the doctests: 33 doc-comment lines.

### Review triage, round 4 (manager, 2026-11-26)

A focused Opus re-review found the round mostly sound.
- **Checked and sound:** S1's alias, glob and macro cases; `holds_secret_whole`; S2's paths; S4's cap; S3's real-block, split-END and lone-header cases; the memory bounds; `flush`.
- **Untouched:** 2.10, 3.7, 3.4 and `neutralise`.

There is one important regression in S3. Fixes for round 5 follow, tests first, on Opus.

- **T1 (important; regression from round 3):** a non-body line inside a held PEM block ends the hold. After that the rest of the body and the END line stream out raw.
  - Ordinary prefixed formats leak the whole body whenever the END line arrives in a later push: `cat -n` numbering, a diff `-`, or a `> ` quote. `redact()` on the same text leaks nothing.
  - Fix: after an early end, until the END line or the 16 KiB bound, send each line out at once with every run of 16 or more base64 characters replaced by `[redacted]`. This keeps the lone-header fix.
  - Test: a 40-line block with each of those three prefixes, pushed in 7-byte pieces, leaks no body line.
- **T2 (nit):** S1 misses renames other than `as`: `type X = Redacting<W>`, `type Y = StreamRedactor`, and `const` or `static X: fn(..) = redact` or `holds_secret`.
  - Fix: flag `type`, `const` and `static` items that name a checked item.
  - Test: each of these in an allowed file is a finding.
- **T3 (nit):** S2 misses `derived` passed as a macro argument (`mk!(derived)`).
  - Fix: match a bare `derived` token too, with am-config's `migrate.rs` locals allowed by file.
  - Test: the macro form is a finding.
- **T4 (nit):** one large push is quadratic. Each lone header followed by a non-body line re-runs `pem_blocks` over the rest of the chunk: 562 KiB took 0.53 s.
  - Fix: find the chunk's last `-----END` once.
  - Test: a 1 MiB push of alternating header and text lines finishes within a bound.
- **T5 (process):** record the narrowed `DOMAIN_ROOT` plain re-export and add the round-4 implementer notes to Implementation Notes.

Register:
- Widen DR-213 with the reviewer's concrete case: `am_app::cli::validate` echoes a guessed path into a caller's writer, so any am-app file can use it as an oracle without naming a checked item.
- Correct DR-212's wording to match T1.

### Red run of review round 5 (tester, 2026-11-26)

Written before any round-5 fix, on the round-4 build (uncommitted, local `story/2-5`). I read the reviewer's r4 probe (`scratchpad/r4probe/main.rs`, cases 1–10) and trees (`tree/`, `tree2/`) for the exact forms.

Rules held:
- no `src/` line changed;
- no real Keychain and no `security`: the c7 tests, `the_keychain_store_keeps_the_port_contract` and `am-app/accounts_tty` were filtered out;
- the terminal guard was not touched.

On arrival every round-1 to round-4 test was green, except the known guard red. That includes `a_lone_pem_header_does_not_swallow_the_lines_after_it` (5,000 lines out), which stays green.

**Red, one line per test**
- T1 `rule_12_stream::a_prefixed_pem_body_never_comes_out`: fails "cat -n: a body line came out".
  - The block (header, 40 base64 body lines, END) is printed three ways: as `cat -n` prints it (`{:>6}\t`), as a diff's removed lines (`-`) and as a `> ` quote.
  - Each is pushed in 7-byte pieces between two log lines, so the END line arrives in a later push than the start.
  - The test stops at its first style. The r4 probe reports the diff and quote styles leaking all 40 lines as well.
  - The test pins:
    - no body line and no `c25pem` piece comes out;
    - no run of 16 or more base64 characters comes out;
    - `[redacted]` is present;
    - the two log lines come out as written.
- T2 `xtask/tests/check_deps.rs::a_type_const_or_static_rename_of_a_check_is_a_finding_in_an_allowed_file`: fails "a type alias of the writer: must fail". The test requires a finding naming file and line for each of these, each in a file allowed to name the item:
  - `pub type Sink<W> = Redacting<W>;` in `am-app/src/logging.rs`;
  - `pub type Lines = StreamRedactor;` in `am-app/src/logging.rs`;
  - `pub const SCRUB: fn(&str) -> String = redact;` in `am-store/src/audit.rs`;
  - `pub static PROBE: fn(&str) -> bool = holds_secret;` in `am-config/src/checks.rs`.
- T3 `xtask/tests/check_deps.rs::derived_handed_to_a_macro_is_a_finding`: fails "the macro form must fail".
  - `macro_rules! mk { ($f:ident) => { am_domain::SecretString::$f("Bearer ", &k) }; }` and `mk!(derived)` in `am-server/src/m.rs` must be a finding at `m.rs:7`.
  - The `derived` local in `am-config/src/migrate.rs` stays allowed.
- T4 `rule_12_stream::a_megabyte_push_of_lone_headers_finishes_within_a_bound` (r4 probe case 8): one 1 MiB push of lone headers, each followed by an `x y` line, is not done within 2 s. Once done, every header must be redacted and every `x y` line must come out.

**Everything else (green).** Run with `cargo nextest run --no-fail-fast` and the same Keychain filter:
- every default member but am-e2e: 1,427 run, 1,424 passed, 3 failed. Two are T2 and T3; the third is the known guard red, `xtask::release_deps the_only_terminal_outside_the_test_kit_is_the_owners_real_one`;
- am-e2e, every target: 409 run, 407 passed, 2 failed (T1, T4);
- `cargo test --doc -p am-domain -p am-store -p am-engine`: all ok (S2's doctests are green on the round-4 build);
- `cargo xtask` `check-deps`, `check-forbid`, `denylist`, `runtime-paths`, `fixed-hosts`, `seam-guard` and `register`: exit 0;
- fmt: clean;
- clippy `-D warnings` on the changed targets: clean.

**Test lines this round:** about 185.
- `rule_12_stream` +108;
- `check_deps` +77.

### Review triage, round 5 (manager, 2026-11-26)

A narrow Opus re-review found most of round 5 sound:
- **T1 holds:** prefixed keys leak nothing. That covers `cat -n`, `-` and `+` diff lines, `> ` quotes, timestamps, `grep -n`, JSON, CRLF and indentation, pushed in pieces of 1, 3, 7, 13 or 64 bytes.
- **T4 holds:** the finder is linear, with 0 mismatches in 326,000 fuzzed queries.
- **xtask:** clean on the real tree.

It also found one important regression.

Fixes for round 6, tests first, on Opus:
- **U1 (important; a regression from round 4):** a real private-key header that arrives while a block tail is active is used up as an ordinary tail line. The tail then expires partway through the new key, and the rest comes out raw: 3, 19 and 35 of 50 body lines at 13, 14 and 15 KiB.
  - Fix: in `tail_lines`, a line that holds a private-key header sets `tail = None` without being consumed, so the finder holds the new block.
  - Test: a lone header, 14 KiB of log lines, then a 50-line key with a short last line, pushed in 7-byte pieces. No body line comes out.
- **U2 (xtask nit):** the T2 item scan ends an item at the first `;` at any nesting depth, and skips `const` too loosely.
  - Fix: end an item at the first `;` outside all brackets. Skip `const` only when the whole token `fn` follows it, when it is a generic parameter, or when it is `*const`.
  - Tests:
    - These are findings in an allowed file: `static S: [fn(&str) -> String; 1] = [redact];`, `type T = ([u8; 2], StreamRedactor);`, `const C: fn(&str) -> String = { let _a = 1; redact };` and `const fnscrub: fn(&str) -> String = redact;`.
    - These are not findings: `fn g<const N: usize>(s: &str) -> String { redact(s) }` in an allowed file, and a `*const u8` parameter.
- **U3 (docs):** DR-212 and the `StreamRedactor` doc say that for 16 KiB after a lone header, long hex hashes, base64 image lines, paths and URL paths, and words of 16 or more letters come out as `[redacted]`. This fails closed, is bounded, and leaves output with no header unchanged.
- **Notes:** `mk!(derived)` inside `am-config/src/migrate.rs` is not flagged, because that file is allowed.

### Red run of review round 6 (tester, 2026-11-26)

Written before any round-6 fix, on the round-5 build (uncommitted, local `story/2-5`). I read the reviewer's r5 probe (`scratchpad/r5rev/main.rs`, cases B and B3) and tree (`r5rev/tree/`) for the exact forms. U3 is documentation only, so it has no test.

Rules held:
- no `src/` line changed;
- no real Keychain and no `security`: the c7 tests, `the_keychain_store_keeps_the_port_contract` and `am-app/accounts_tty` were filtered out;
- the terminal guard was not touched.

On arrival every round-1 to round-5 test was green, except the known guard red.

**Red, one line per test**
- U1 `rule_12_stream::a_real_key_after_a_lone_header_and_log_lines_never_comes_out`: fails "13 KiB: 3 of 50 body lines came out". The input is:
  - a lone header line (`error: unexpected -----BEGIN RSA PRIVATE KEY-----`);
  - 13, 14 and 15 KiB of ordinary log lines;
  - a real 50-line key whose last body line is the short `QUJDc25==`;
  - its END line and one more line;
  - all pushed in 7-byte pieces.

  The test runs 13 KiB first and stops there. The r5 probe reports 19 and 35 lines at 14 and 15 KiB.

  It pins:
  - no body line, no `c25pem` piece and no short last line come out;
  - every log line and the line after the key come out as written.
- U2 `xtask/tests/check_deps.rs::an_item_naming_a_check_after_a_nested_semicolon_or_a_fn_prefixed_name_is_a_finding`: fails "an array of function values: must fail". In `am-app/src/logging.rs` (an allowed file), each of these must be a finding naming file and line:
  - `static S: [fn(&str) -> String; 1] = [redact];`;
  - `type T = ([u8; 2], StreamRedactor);`;
  - `const C: fn(&str) -> String = { let _a = 1; redact };`;
  - `const fnscrub: fn(&str) -> String = redact;`.

  None of the four is a finding today; I checked each with the built `xtask check-deps --root` on a one-file tree. The test's second half is red today too. `pub fn g<const N: usize>(s: &str) -> String { redact(s) }` and `pub fn h(_p: *const u8) -> String { redact("x") }` are each reported today as "a `const` item names redact", and they must pass.

**Everything else (green).** Run with `cargo nextest run --no-fail-fast` and the same Keychain filter:
- every default member but am-e2e: 1,428 run, 1,426 passed, 2 failed. One is U2; the other is the known guard red, `xtask::release_deps the_only_terminal_outside_the_test_kit_is_the_owners_real_one`;
- am-e2e, every target: 410 run, 409 passed, 1 failed (U1);
- doctests (`am-domain`, `am-store`, `am-engine`): all ok;
- `cargo xtask` `check-deps`, `check-forbid`, `denylist`, `runtime-paths`, `fixed-hosts`, `seam-guard` and `register`: exit 0;
- fmt: clean;
- clippy `-D warnings` on the changed targets: clean.

**Test lines this round:** about 130.
- `rule_12_stream` +69;
- `check_deps` +62.

### Owner answer, terminal guard (2026-11-29)

**Owner, verbatim:** "(a) Tightened exception"

The AD-15 `release_deps` guard allows exactly one exception: `crates/am-app/src/logging.rs`'s `RedactingTerminal`, and only on all of these conditions.
- Its only field is `inner: Box<dyn Terminal>`.
- Each input method's body is the matching `self.inner.<same>(..)` call: `interactive`, `read_line`, `read_secret`, `discard_typed_ahead`, `interrupted`. Only `show` may redact before it delegates.
- `new` is `pub(crate)`. Integration tests that need to build one may use a test-kit path instead; if they cannot, `new` stays `pub` with its call sites limited by check-deps' `WRITER_SITES`, and the build records that.
- A confirmation sentence that redaction would change is refused in words, never shown masked. The owner must see exactly what they confirm.

Round 7, tests first, on Opus: the tightened guard and the refusal of a confirmation changed by redaction.

### Red run of review round 7 (tester, 2026-11-29)

Written before any round-7 fix, on the round-6 build (uncommitted, local `story/2-5`), for the owner's answer (a), the tightened exception.

Rules held:
- no `src/` line changed;
- no real Keychain and no `security`: the c7 tests, `the_keychain_store_keeps_the_port_contract` and `am-app/accounts_tty` were filtered out.

On arrival every round-1 to round-6 test was green, except the guard test this round rewrites.

**`new`'s visibility, pinned `pub` (tester, 2026-11-29).** An integration test outside am-app builds the wrapper directly: `crates/am-e2e/tests/trust/rule_12_redaction.rs` L368, `RedactingTerminal::new(Box::new(term.clone()))`, round 1's row-11 check that the terminal redacts what it shows. So `pub(crate)` is not workable. `new` stays `pub`, and its shipped callers are limited by check-deps' `WRITER_SITES`: `RedactingTerminal` is named only in `am-app/src/logging.rs`, `accounts.rs` and `gate.rs`. The test `a_re_export_alias_or_writer_of_the_checks_is_a_finding_even_in_an_allowed_file` pins that, with its case "a RedactingTerminal outside its files". The guard below therefore does not check `new`.

**The guard (`xtask/tests/release_deps.rs`; the guard is test code, so these pass once written)**
- `the_only_terminal_outside_the_test_kit_is_the_owners_real_one` is rewritten.
  - It used to be the known red. It passes now.
  - The shipped tree's `Terminal` implementations outside am-testkit are exactly `RedactingTerminal` in `crates/am-app/src/logging.rs` and `OwnerTerminal` in `crates/am-app/src/terminal.rs` (one per platform there).
  - `terminal_offences` is empty.
- `terminal_offences` now allows the wrapper only on the owner's conditions (`wrapper_offences`):
  - its only field is exactly `inner: Box<dyn Terminal>`;
  - each of `interactive`, `read_line`, `read_secret`, `discard_typed_ahead` and `interrupted` has a body that is exactly `self.inner.<same>(<its own arguments>)` (comments ignored, a trailing `;` allowed);
  - `show` is free to redact before it delegates.
- New `the_redacting_terminal_is_the_one_wrapper_and_only_delegates` (passes): on synthetic trees the shipped shape is clean, and each planted variant is a finding naming `logging.rs` and the field or method:
  - a second field;
  - another field name;
  - another field type (`Box<dyn Terminal + Sync>`);
  - a tuple struct;
  - `interactive` answering `true`;
  - `read_line(None)`;
  - `read_line` answering a scripted `"yes"`;
  - `read_secret` from the environment;
  - `read_secret` with a fallback second read;
  - an empty `discard_typed_ahead`;
  - `interrupted` answering `false`;
  - an `EchoTerminal` `impl Terminal` in `logging.rs`.
  - A `RedactingTerminal` in `am-app/src/gate.rs` or `am-net/src/lib.rs` is a finding too.
- The existing self-check, `the_terminal_guard_finds_a_fake_a_feature_gate_and_another_main`, is unchanged and passes.

**Red, one line per test (the confirmation refusal)**
- `rule_12_cli::an_add_whose_sentence_redaction_would_change_is_refused_never_shown_masked`: fails "add <registered id>: never shown masked". The case is `accounts add c25confirm-kebab-secret-0a1b2c3d` with that id registered (a `SecretString` this process made).
  - Today the sentence is shown masked ("Adding the Account '[redacted]' …"), the id and the key are read, and only afterwards does the writer refuse ("secret-looking value in 'id'").
  - The test pins:
    - never shown masked;
    - nothing read;
    - no Keychain call;
    - exit 1, in words that hold "confirm";
    - the value nowhere;
    - the user file and audit unchanged.
  - A normal add first shows its sentence in full (id, host, no `[redacted]`).
- `rule_12_cli::a_change_whose_sentence_redaction_would_change_is_refused_never_shown_masked`: fails "change listing a registered project path: never shown masked". The case is `accounts change compat-canary --base-url https://models.example/v2`, a same-host path move, which a named Account may make. A project naming the Account sits in `projects/c25confirm-folder-secret-9f8e7d6c`, with that folder name registered.
  - Today the sentence lists the reference as `…/projects/[redacted]`.
  - The test pins the same as for the add.
  - A normal change, on a Mac with no such project, shows its sentence in full.
- Superseded (round 1, `rule_12_cli::cli_text_never_echoes_a_pasted_key`): the registered-id case no longer asks for `[redacted]` on the terminal or the refusal. It asks only for a worded refusal, with the value nowhere, so it does not contradict "never shown masked". It stays green.

**Everything else (green).** Run with `cargo nextest run --no-fail-fast` and the same Keychain filter:
- every default member but am-e2e: 1,429 run, 1,429 passed. The terminal guard is no longer red.
- am-e2e, every target: 412 run, 410 passed, 2 failed (the two refusal tests).
- `cargo test --doc -p am-domain -p am-store -p am-engine`: all ok.
- `cargo xtask` `check-deps`, `check-forbid`, `denylist`, `runtime-paths`, `fixed-hosts`, `seam-guard` and `register`: exit 0.
- fmt: clean.
- clippy `-D warnings` on the changed targets: clean.

**Test lines this round:** about 500.
- `release_deps` +349 −9, the guard's checks included;
- `rule_12_cli` +146, plus the round-1 supersession.

## Auto Run Result

**Status:** built, 2026-11-29. Security story. Planned, tested, built and reviewed on Opus (owner rule, 2026-11-25). The owner approved Q1–Q8 as recommended. AD-17 records Q1 (#52), and DR-197 and DR-198 record Q7 and Q8. The terminal guard is option (a) (owner, 2026-11-29). The owner's review steps (hitl) come next, before the merge.

**Summary.**
- **Redaction:** an always-on registry in `am_domain::redaction` (AD-17 as amended). Every `SecretString::new` registers its value; values of 16 characters or more are registered. Output is redacted for:
  - known key shapes;
  - registered values, as any piece of 16 or more bytes and in their JSON- and Debug-escaped forms;
  - PEM private-key blocks.
- **Linear time:** the key-shape and PEM matchers run in linear time.
- **The `StreamRedactor`:** its hold-back does not depend on content. It holds a key block to its END line, and after an early end it redacts 16-or-more base64 runs. It is bounded at 16 KiB and 64 KiB.
- **Where redaction applies:**
  - CLI out, err and the terminal: `accounts`, `gate`, `run`, `status`, `validate`, `audit`, and `serve`'s and `main`'s own lines;
  - the new JSON log file (0700/0600, rotation, symlink refusal, inode reopen), and the panic hook;
  - audit entries before hashing (args keys and `Import` source included);
  - provider error bodies (cut, redact, cut) and stream error events.
- **Confirmations:** a confirmation sentence that redaction would change is refused rather than shown masked.
- **`SecretStore` contract (Q4):**
  - `exists` reads no key;
  - `set` is create-only;
  - an empty or padded id is refused, and so is an empty value.
  - Four key reads that AD-17 does not allow are gone, which closes DR-087. A Keychain refusal never reads as a network error.
- **`SecretString`:** `expose_secret` (renamed from `expose`). `derived(prefix, &SecretString)` is for am-net's header only. Wiping is best effort (Q8).
- **check-deps rules:**
  - `expose_secret` call sites;
  - redaction-check call sites, refusing `as` and `pub use` aliases and `type`/`const`/`static` renames;
  - the writer types;
  - `derived` only in am-net.
- **AD-15 terminal guard:** allows exactly `RedactingTerminal` in `logging.rs`, whose only field is `inner: Box<dyn Terminal>` and whose input methods only delegate.
- **Leak scan:** `just leak-scan`, from am-testkit, scans for raw, base64, hex, percent, JSON, fragment and key-shape forms, with per-root counts. It exits 1 on a finding and 2 when a root yields no files. `check` does not run it.

**Register:**
- Closed: DR-025 and DR-087.
- Added: DR-199 to DR-214. Among them:
  - DR-212, the stream's PEM limits;
  - DR-213, an owner question: an allowed sink can read back its own output, and code review is the control;
  - DR-214, keys of 9 to 15 characters.

**Size (code and test lines separately):**
- Production code: about 2,260 lines without comments (about 3,080 with comments); about 230 removed.
- In-crate tests: 76 lines.
- Register: 18 lines.
- Tests: about 6,540 lines.
- This is under the 4,000-line stop. The overrun against the plan's estimate is from seven review rounds.

**Tests:** written first, with a red run logged for the build and for each review round (2 to 7). `just check` is fully green: 1,851 passed, 8 skipped. The real-Keychain tests (service `agentic-manager-test`) passed inside it, and no Keychain dialog appeared.

**Review (Opus):**
- Round 1: correctness and adversarial security.
- Rounds 2 to 6: focused re-reviews, each finding less: I1–I5, R1–R4, S1–S5, T1–T4 and U1–U2 fixed.
- Round 7: the owner's option (a) for the guard, plus the refusal of masked confirmations.

**Process notes for the owner:**
- The manager approved one test fix (B1) that missed a shared double. It was caught in review and fixed in round 2.
- The tester ran a temporary file copy in the scratchpad to see per-test red reasons.
- The implementer ran the real-Keychain contract test once outside `just check`, with service `agentic-manager-test`.

**Owner, 2026-11-29:** "I'm deferring 2.5's real-key review steps. Record them in the register as a must-close item, due before the v0.1 gate (4.13): real-key accounts add, list, test and just leak-scan on my Mac. Merge #53 on green on every run." Recorded as DR-215 (target 4.13, must close). The merge waits only on CI.
