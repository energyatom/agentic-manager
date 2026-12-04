---
title: 'Capability chips and Test this model'
type: feature
ticket: 7
created: '2026-12-04'
status: built
baseline_revision: '02222e52b83d8da4608602d630b91ca308343a03'
route: full
route_source: auto
risk: high
review: quick
review_source: pinned
lenses_ran: [quick, security-opus]
review_loop_iteration: 0
followup_review_recommended: true
context:
  - '{project-root}/AGENTS.md'
  - '{project-root}/docs/owner-standing-rules.md'
  - '{project-root}/docs/deferred-register.md'
warnings:
  - oversized
deferred: []
---

<intent-contract>

## Intent

**Problem:** Story 2.7 (epic 2 entry 7, R4; AD-31, AD-35; EXPERIENCE.md "Capability chip", "Test this model"). The shipped `templates/capabilities.yaml` holds only output-limit facts, nothing turns capabilities into the four chips (Tools, Structured output, Context, Cost), and no probe exists, so no chip can ever honestly read tested.

**Approach:** Ship model facts in `templates/capabilities.yaml` (plus a new `structured_output` field), merge a project's `models/capabilities.yaml` over it field by field, and compute chips (pure, am-domain) marked known with their source. `agentic accounts probe <account> <model> [--project <folder>]` runs one tool call and one schema output (am-engine), stores the result in the project database keyed by Account and model (AD-35: "capability probe results" are project state), and only a passing probe marks Tools and Structured output tested with the date. `agentic accounts chips [--project <folder>]` prints every configured model's chips.

## Boundaries & Constraints

**Always:**
- Tests first: acceptance tests written outside `src/`, run, seen failing, and logged under `### Red run` in Implementation Notes before any `src/` change.
- A chip reads tested only from a stored probe row for that exact Account id and model whose recorded destination equals the Account's current destination, and only when that probe passed both calls. Otherwise known (with its source) or not known.
- Probe results never hold model text: stored `why` words are the app's own, or `am_engine::schema::words` findings (schema-derived, never the message). The probe prints no model output.
- Every store mutation is a typed `WriteCommand` with an explicit `Actor` (`runtime::owner()`), committed with its audit entry (`capability.probed`, target `<account> › <model>`, args `passed`, `tool_call`, `schema_output`; no content).
- Calls go only through existing paths: reserved Accounts as `test_local` builds them (LM Studio compat adapter; `local-ollama` native adapter with the window from `am_engine::window::checked_request`); keyless loopback Accounts through `key_use::check` (via `checked`), the own-port refusal and the compat adapter, as `test` does. Nothing new reaches `am-net`.
- `structured_output` is documented as not privilege-widening (for 4.17's exhaustive match), like `output_limit_field`.

**Never:**
- No probe of a cloud (keyed) Account: refused in words before any Keychain read, as `agentic run` refuses until epic 4 story 18 (owner decision "No paid-key run before epic 4 story 18", 2026-11-22). Recorded as DR, target 4.18.
- No ledger entry, no price shown up front (epic 5 story 4), no file-type chips or fixture-file probes (story 2.9), no discovery in `chips`, no change to `am_domain::routing` warnings (DR, target 5.4).
- No reintroduction of the old compat Ollama adapter; no new crate; no change to an AD, ticket or the UX spines.

## I/O & Edge-Case Matrix

| Scenario | Input / State | Expected Output / Behavior | Error Handling |
|----------|--------------|---------------------------|----------------|
| Known from shipped | project names `local-lmstudio › gpt-oss-20b`, no override, no probe | `chips` shows Tools, Structured output, Context `○ known (shipped model list)`; Cost `Free (local)` | exit 0 |
| Override | `models/capabilities.yaml` sets `tools: false` / `context_window` for that model | those chips change value and read `○ known (models/capabilities.yaml)`; unset fields keep the shipped value | exit 0 |
| Not in any file | model absent from both files | Tools, Structured output, Context `not known` | exit 0 |
| Probe passes | server answers a `report_total` tool call with schema-valid args, then a schema-valid JSON reply | one row stored; prints both passed; `chips` shows Tools and Structured output `✓ tested <YYYY-MM-DD>` for that Account and model only | exit 0 |
| Other Account/model | same model under another Account, or other model on same Account | unchanged (known) | — |
| Prose answer | reply text, no tool call | row stored `passed = false`; prints "Tool call failed: the model answered in prose." and that its chips stay known | exit 1 |
| Schema miss | second reply not JSON / not matching | stored failed with schema words; chips known | exit 1 |
| Later failure | a pass, then a failed probe | chips back to known (latest row wins) | exit 1 |
| Account changed | pass, then `accounts change` moves its address | chips known (destination differs) | — |
| Server down / egress block / protocol error | no answer to judge | nothing stored; worded refusal like `test` | exit 1 |
| HTTP 4xx from server | e.g. model has no tool support | stored failed: "the server refused the tool call (HTTP 400)"; body never stored | exit 1 |
| Cloud Account | keyed `anthropic`/`openai`/remote compat | refused before Keychain read, nothing sent or stored | exit 1 |
| Thinking cut | output limit spent thinking, no answer | stored failed with the thinking words (no thinking text) | exit 1 |
| Unknown Account / bad usage | — | as `test`'s refusals / usage exit 2 | — |

</intent-contract>

## Code Map

- `templates/capabilities.yaml` -- shipped facts (`include_str!` by `am_config::shipped_capabilities`). Add `tools`, `structured_output`, `context_window` for: lmstudio gpt-oss-20b (131072), ollama qwen2.5:7b-instruct (32768), openai gpt-5/gpt-5-mini/gpt-5-nano (400000), o1/o3/o4-mini (200000), anthropic claude-opus-5-5/claude-sonnet-5-5/claude-haiku-5-5 (tools and structured_output only; context left unset, not known). Keep existing `output_limit_field` lines. A header comment says these are known, not tested.
- `crates/am-config/src/entities.rs` L119-136 `ModelCapability` -- add `structured_output: Option<bool>` with the not-widening doc line.
- `crates/am-config/src/kinds.rs` L880-945 `capabilities()` -- allow and parse `structured_output`.
- `crates/am-config/src/lib.rs` L214-229 -- add `pub fn merged_capability(provider, model, project: &Capabilities) -> Option<MergedCapability>` (each field: project value else shipped, with which file supplied it). `output_limit_policy` in am-app keeps its own merge.
- `crates/am-domain/src/chips.rs` (new, pure; `pub mod chips` in lib.rs) -- `ChipKind {Tools, StructuredOutput, Context, Cost}`, `Known {Shipped, Project, Prices, Local}`, `Mark {NotKnown, Known(Known), Tested{date}}`, `Chip {kind, value words, mark}`, `ProbeFact {passed, date, destination}`, `fn chips(facts, cost: routing::Cost, probe: Option<&ProbeFact>, destination: &str) -> Vec<Chip>`, and `Chip::words()` for the CLI (`Tools ✓ tested 2026-12-04`, `Context 131,072 ○ known (shipped model list)`). Cost chip uses `routing::Cost::words()` and is never tested.
- `crates/am-engine/src/probe.rs` (new; `pub mod probe`) -- `pub async fn probe(provider: &dyn LlmProvider, model: &str, limit: u32, window: CheckedWindow?) -> Result<ProbeOutcome, ProviderError>`: call 1 offers one `ToolSpec report_total {total: integer}` and asks for it; passes when a tool call is named `report_total` and its arguments validate against that schema (`schema::compile/check`). Call 2 sends no tools and asks for only a JSON object matching a fixed schema; passes when `schema::check` passes. `ProbeOutcome {tool_call: Part, schema_output: Part}` where `Part = Passed | Failed(words)`; Http 4xx → Failed("the server refused …(HTTP n)"); other `ProviderError` → `Err`. Thinking-cut and empty answer words mirror `accounts::after_reply`. Request building may need a hook for the checked window per call (a closure returning the request), since `local-ollama` requests come from `checked_request`.
- `crates/am-store/migrations/0025_capability_probes.sql` (new) + `src/migrations.rs` L59 list -- table `capability_probes(id TEXT PK uuidv7, account_id, model, destination, tool_call TEXT CHECK IN('passed','failed'), schema_output same, passed INTEGER CHECK IN(0,1), why TEXT NULL, probed_at TEXT)`, index on `(account_id, model, probed_at)`, no-update and no-delete triggers.
- `crates/am-store/src/lib.rs` L316 `WriteCommand` (+ handler near L1192 `Audit`) -- `RecordProbe {account_id, model, destination, tool_call_passed, schema_output_passed, why}`; `probed_at` from the writer's `now_ts()` (tests set `set_writer_clock`). `Reader::latest_probes() -> Vec<ProbeRow>` (latest per Account and model).
- `crates/am-app/src/accounts.rs` -- `parse` L193 (+ `USAGE` L136): verbs `probe <account> <model> [--project <folder>]` and `chips [--project <folder>]` (`--project` default: current dir, as `run` does; other verbs still refuse `--project`). Extract from `test_local` L2125-2240 a helper that builds the reserved Account's provider and checked request so probe and test share it; reuse `checked`, own-port refusal and adapter building from `test` L1686-1835 for keyless loopback. Put probe/chips wiring in a new `src/accounts/probe.rs` (beside `change.rs`, `migrate.rs`).
- `crates/am-app/src/routing.rs` L65 `provider_of` -- make `pub(crate)`; the capabilities provider of an Account (reserved → `lmstudio`/`ollama`).
- `crates/am-app/src/runtime.rs` L686 `open_project` (as `stop_directly`, run.rs L2815) for the probe write; `recorded_runtime` + `am_store::Reader::open(layout.state_db())` for `chips` (reads only; no runtime folder → no probes); `run.rs` L1307 `snapshot_of` / `cli::project_load_options` for the snapshot.
- `crates/am-e2e/tests/trust/support/local_servers.rs` L187 `LocalWire` -- add a per-URL answer queue (`on_each(url, Vec<Answer>)`) so two chat calls get two answers.
- `docs/deferred-register.md` -- new rows (see Design Notes).

## Tasks & Acceptance

**Execution:**
- [ ] `crates/am-config/tests/capabilities_chips.rs` -- tests first: `structured_output` parses; `shipped_capabilities()` has the listed facts; `merged_capability` takes project fields over shipped field by field with the source named.
- [ ] `crates/am-domain/tests/chips.rs` -- tests first: chip marks for every I/O row (shipped, override, not known, tested only on pass + same destination, latest wins, cost never tested).
- [ ] `crates/am-engine/tests/probe.rs` -- tests first with `am_testkit::FakeLlm`: pass; prose; wrong tool; bad args; non-JSON; schema miss; HTTP 400; network error → `Err`; thinking cut; exactly two requests, the first offering one tool, the second none.
- [ ] `crates/am-store/tests/capability_probes.rs` -- tests first: `RecordProbe` writes row + audit in one transaction; rows cannot be updated or deleted; `latest_probes` returns the latest per pair.
- [ ] `crates/am-app/tests/accounts_probe.rs` -- tests first, through `am_app::cli::accounts` on `LocalWire` with a copied project fixture: probe pass on `local-lmstudio` then `chips` shows tested for that pair only; prose answer; server down stores nothing; `local-ollama` via `/api/chat`; keyless loopback goes through Key use; cloud Account refused with no Keychain call and no hop; `chips` with an override; usage errors.
- [ ] Log the red run, then implement the Code Map in order: config → domain → engine → store → app → template file → register rows.
- [ ] `docs/deferred-register.md` -- add the DR rows below; no existing row changes.

**Acceptance Criteria:**
- Given a project whose seat names a model in the shipped file, when `agentic accounts chips` runs, then its chips read known from the shipped list, and after `models/capabilities.yaml` overrides a field that chip's value and source change.
- Given a local server scripted to pass, when `agentic accounts probe <account> <model>` runs, then it exits 0, one probe row and one `capability.probed` audit entry exist, and `chips` shows Tools and Structured output tested with today's date for that Account and model only.
- Given a server that answers in prose, when the probe runs, then it exits 1, says "Tool call failed: the model answered in prose" and that the chips stay known, and `chips` shows them known.
- Given a cloud Account, when the probe runs, then it exits 1 in words naming epic 4 story 18, with no Keychain call, no request and no row.
- `just check` passes.

## Implementation Notes

### Red run

2026-12-04, tester, before any `src/` change. Tests written: `crates/am-config/tests/capabilities_chips.rs` (9), `crates/am-domain/tests/chips.rs` (8), `crates/am-engine/tests/probe.rs` (10), `crates/am-store/tests/capability_probes.rs` (7), `crates/am-app/tests/accounts_probe.rs` (15); `local_servers.rs` gains `LocalWire::on_each` (per-URL answer queue); the six older `SCHEMA_VERSION == 24` asserts (`offered_tools`, `fanout_store`, `document_hold`, `question_answer`, `review_store`, `handoff_store`) now say 25. Each new file pins its API in its doc comment.

```
$ cargo nextest run -p am-domain --test chips
error[E0432]: unresolved import `am_domain::chips`
  --> crates/am-domain/tests/chips.rs:48:16
$ cargo nextest run -p am-config --test capabilities_chips
error[E0432]: unresolved imports `am_config::MergedCapability`, `am_config::merged_capability`
error[E0432]: unresolved import `am_domain::chips`
error[E0609]: no field `structured_output` on type `ModelCapability`
$ cargo nextest run -p am-engine --test probe
error[E0432]: unresolved import `am_engine::probe`
  --> crates/am-engine/tests/probe.rs:53:16
$ cargo nextest run -p am-store --test capability_probes
error[E0432]: unresolved import `am_store::ProbeRow`
error[E0599]: no variant named `RecordProbe` found for enum `WriteCommand`
error[E0599]: no method named `latest_probes` found for struct `Reader` in the current scope
$ cargo nextest run -p am-store --test offered_tools --test fanout_store --test document_hold --test question_answer --test review_store --test handoff_store -E 'test(schema_is_version)'
FAIL am-store::offered_tools schema_is_version_25   assertion `left == right` failed  left: 24  right: 25
FAIL am-store::document_hold schema_is_version_23   left: 24  right: 25
FAIL am-store::review_store schema_is_version_22    left: 24  right: 25
FAIL am-store::handoff_store schema_is_version_21   left: 24  right: 25
$ cargo nextest run -p am-app --test accounts_probe
error[E0432]: unresolved import `am_store::ProbeRow`
error[E0599]: no method named `latest_probes` found for struct `Reader` in the current scope
```

`cargo nextest run -p am-app --test accounts_local` still passes (31/31) with the `LocalWire` change.

### Build

2026-12-04, coder (after the red run above; plan changes C1-C5).

**Decisions:**
- `am_config::merged_capability` reads the shipped file each call (small, compiled in); `MergedCapability::facts()` hands the chips `am_domain::chips::ModelFacts`. `output_limit_policy` keeps its own merge, as planned.
- A chip reads tested only when the latest row for that exact Account and model passed both parts and its `destination` equals the Account's now. Destinations: `lmstudio http://127.0.0.1:1234/v1`, `ollama http://127.0.0.1:11434/api`, and `<provider> <base_url>` for a listed Account (`accounts::probe::destination`, used by `probe` and `chips`). A passing probe marks a model with no file fact tested too (the domain test pins it); Context and Cost never read tested.
- `probe` refuses a listed Account that is not keyless loopback (`routing::keyless_loopback`) before Key use or any Keychain call, naming epic 4 story 18 (DR-276). Then it runs Key use for a keyless Account, opens the project as `agentic stop` does (`runtime::open_project`, `NoQuestion`), loads the snapshot (`run::snapshot_of`), refuses the app's own ports, and builds the adapter `test` uses: LM Studio compatible; `local-ollama` native with `LocalWindows` from the project's `models/capabilities.yaml` and this Mac's `local_windows`, checked by am-engine before each call; a keyless Account through the compatible adapter with the project's output-limit policy. Output limit 2,048 (`LOCAL_TEST_TOKENS`).
- `am_engine::probe` makes both calls, always. An HTTP 4xx is a failed part in the app's words (the body is never kept); any other provider error, or a refused window, is `Err`, and nothing is stored. A thinking cut names the output limit and no thinking text. A wrong tool is "called another tool than report_total". Argument and reply findings are `schema::words`.
- The stored `why` is the failed parts' printed lines, for example "Tool call failed: the model answered in prose." `probe` exits 1 on a failed probe and says the chips stay known.
- `chips` lists each seat's model and fallback and the company default, deduplicated, in seat order. It reads probes only through `runtime::recorded_runtime`, and only from a database at schema 25 or later; it creates no runtime folder and sends nothing. Cost comes from `am_domain::routing::cost_of`, now `pub`, over `routing::facts`.
- `routing::provider_of` became `pub(crate)`. The plan's extraction of a shared helper from `test_local` was not done: `probe` builds the same adapters inline, and `test`'s flow is left untouched.
- `structured_output` is documented as not widening (DR-277).

**Files touched (code):** `templates/capabilities.yaml`; `crates/am-config/src/{entities,kinds,lib}.rs`; `crates/am-domain/src/{chips.rs (new),lib.rs,routing.rs}`; `crates/am-engine/src/{probe.rs (new),lib.rs}`; `crates/am-store/migrations/0025_capability_probes.sql` (new), `crates/am-store/src/{probes.rs (new),lib.rs,migrations.rs}`; `crates/am-app/src/{accounts.rs,accounts/probe.rs (new),routing.rs}`. **Docs:** `docs/deferred-register.md` gains DR-276 to DR-280.
**Tests touched after the red run:** `crates/am-engine/tests/probe.rs` (C1), `crates/am-config/tests/capabilities_chips.rs` (C2), `crates/am-config/tests/capabilities_output_limit.rs` (C3), `crates/am-store/tests/capability_probes.rs` (C4), `crates/am-app/tests/accounts_probe.rs` (C5 and a clippy borrow fix).

**Size:** code about 1,110 lines added (233 changed in tracked files, plus 877 in new files) and 7 removed. Tests about 2,150 lines (2,082 in the five new files, plus 69 changed in tracked files, 21 removed; this includes the `LocalWire::on_each` harness).

**Verified:** `cargo nextest run` on `am-domain --test chips` (8), `am-config --test capabilities_chips --test capabilities_output_limit`, `am-engine --test probe` (10), `am-store --test capability_probes` (7) and the six schema-version tests, and `am-app --test accounts_probe` (15): all pass. `just check` is green (fmt, clippy, 3042 tests passed with 8 skipped, validate, register check), after C6 fixed two xtask seam-guard findings.

## Plan Change Log

- **C1 (coordinator, 2026-12-04; AD-10 binding):** am-engine authors no `Instruction` (xtask `INSTRUCTION_SITES` is am-app only, with its own tests), so the pinned `am_engine::probe::probe` takes the caller's prompts: `probe(provider, model, limit, prompts: &ProbePrompts { tool_call, schema_output }, windows)`. The fixed prompt text is authored in `crates/am-app/src/accounts.rs` (`probe_prompts()`, an existing site); `crates/am-engine/tests/probe.rs` builds its own prompts and now also checks that each call carries the caller's prompt first. xtask's site list is unchanged.
- **C2 (coordinator, 2026-12-04):** `templates/capabilities.yaml` carries no YAML comment (every comment is a loader warning, and the shipped file must parse with no finding). `shipped_file_says_known_not_tested` became `shipped_facts_read_known_from_the_shipped_list`: no comment in the file, and the chips of a shipped model say "known (shipped model list)", never tested. The facts' provenance is DR-280.
- **C3 (coordinator, 2026-12-04):** story 11's `capabilities_shipped_file_parses_clean_with_output_limit_facts_only` asserted an OpenAI-only file with no other facts, which this plan supersedes; renamed `capabilities_shipped_file_parses_clean_and_keeps_its_output_limit_facts`: still no finding, and exactly the six OpenAI models keep `max_completion_tokens`.
- **C4 (coordinator, 2026-12-04; test bug):** `record_probe_writes_the_row_and_its_audit_entry` set the stepping writer clock before `Store::open`, which reads it once per migration (25), so the row landed at 10:25; the clock is now set after `rig()` and the `10:0` assertion is kept.
- **C5 (build, 2026-12-04; test bug, same intent):** `a_passing_probe_marks_that_pair_tested` counted `"function"` to see one tool, but the compatible API writes it twice per tool (`"type":"function"` and `"function":{…}`); it now counts `"type":"function"`.
- **C6 (build, 2026-12-04; seam-guard, as C1):** xtask seam-guard lets only the listed request builders name `CheckedWindow::no_window_checked` (owner, 2026-12-04), and am-engine's `probe.rs` is not one of them. So `ProbePrompts` also carries `unchecked: CheckedWindow`, which the caller's builder (`accounts::probe_prompts`, a listed home) sets; the probe's requests start from it, and `windows` (am-engine's check) replaces it for `local-ollama`. The guard is unchanged. `crates/am-engine/tests/probe.rs`'s helper sets the field.
- **C7 (review patches, 2026-12-04):**
  - am-engine's probe judges each call against the reply budget of the request actually sent, which the window check may halve.
  - It returns the window warnings on `ProbeOutcome::warnings`, and am-app prints them as `test` does.
  - An HTTP 408 or 429 is `Err` (not judged, nothing stored); any other 4xx stays a failed part.
  - Tool-call arguments that are not JSON read "the arguments of report_total are not JSON".
  - am-app refuses cloud, Key use and own-port cases before `open_project`.
  - It builds the egress client after the project opens, with a sink that keeps the blocks for the words and writes them through `StoreAuditSink` to the project's audit log.
  - The block words are printed on every path after the client is built, the network branch included.
  - The `model` from argv is printed through `one_line`.
  - `chips` shows the probe date in the system time zone; storage stays UTC. `accounts_probe`'s `DATE` (written at 10:00Z) is not changed: it is the same day in every zone from UTC-10 to UTC+13.

## Review Triage Log

### 2026-12-04 — Review pass (round 1; lenses: quick on Sonnet, security on Opus per owner rule)
- verdicts: 12 findings — high 0, medium 5, low 7, false 0, maybe-false 0 (the Opus lens also reported "no finding" on Q1 egress/Keychain, Q2 model text, Q4 append-only and audited writes, and widening)
- findings:
  - `[medium]` `[patch]` (quick) Thinking-cut words name the caller's 2,048 limit though `checked_request` can halve a capped `local-ollama` budget, and the window warning is dropped — judge with the sent request's `max_output_tokens` and print the warning as `test_local` does.
  - `[medium]` `[patch]` (quick, security Q5) `open_project` runs before the own-port refusals, so a refused probe can leave a runtime folder, marker and lock — every refusal moves before the open.
  - `[medium]` `[patch]` (quick) HTTP 408 and 429 were stored as failed probes, though the model was never judged ("Not judged ≠ failed") — they become `Err`, nothing stored.
  - `[low]` `[patch]` (quick) `chips` shows the UTC date of `probed_at` — shown in the system's local zone, stored in UTC.
  - `[low]` `[reject]` (quick) Build notes say "seat order" but `chips` walks seats by id — the fix edits this build's plan notes only; the order is deterministic.
  - `[low]` `[reject]` (quick) The shared `test_local` helper was not extracted and the paths differ (project capabilities and policy in probe, an always-on own-port check) — recorded in Build notes; the differences are the more correct choice for a project-scoped probe, and the refactor would add churn to `test` for no user-visible gain.
  - `[low]` `[patch]` (quick) Non-JSON tool arguments are worded "its final message is not JSON" — now "the arguments of report_total are not JSON".
  - `[low]` `[patch]` (security Q2) The argv `model` is printed raw on the success and failure lines — escaped with `one_line`; owner input, stored as typed.
  - `[low]` `[reject]` (security Q3) A destination omits key state, so a hand-edit keyless→keyed at the same URL still reads tested — display-only; such an Account is then refused by probe and by `run` before 4.18, and the key-state flip is widening (4.17).
  - `[low]` `[reject]` (security Q3) Ties at the same millisecond fall back to UUIDv7 text order, and a clock stepping back could reorder — a probe takes seconds and runs from one owner's CLI; not met in everyday use.
  - `[medium]` `[patch]` (security Q5) Egress events go only to the in-memory `Blocks` sink though `probe` opens the project store, and the network branch does not print them — the client is built after the open with the store audit sink `run` uses, and blocks are printed on every refusal path.
  - `[medium]` `[patch]` (security Q5, open order) Same root cause as the quick lens's open-before-refusal row — grouped with it; fixed by the same reorder.

## Design Notes

**Decisions under the standing rules (planner, 2026-12-04):**
- *Where results live:* the project database, per AD-35's table ("capability probe results"). So `probe` and `chips` take `--project` (default: current folder), unlike the other `accounts` verbs. `probe` opens the project like `agentic stop` does and is refused in words while another process holds the project.
- *What "tested" covers:* the probe tests a tool call and a schema output, so only Tools and Structured output can read tested. Context and Cost stay known; marking them tested would claim something no probe checked (PRD never-do list). Both chips flip only when both calls pass (R4: "only after the probe passes"); a partial pass stores a failed probe whose words name the failing part.
- *Stale results:* each row records the Account's destination (`<provider> <base_url>`); a later address change leaves the chips known. The latest row for a pair wins, so a later failure turns tested back to known.
- *Not judged ≠ failed:* a network, egress or stream error means nothing was tested, so nothing is stored. An HTTP 4xx is the server refusing the request, so it is a failed probe (body never kept).
- *Cloud refused (money):* the probe would spend outside the ledger (AD-9 reserves every engine call). Following the owner's 2026-11-22 run decision, probe calls only on-this-Mac Accounts until 4.18; reversible by deleting one refusal. Reported to the owner.
- *No discovery in `chips`:* it reads files and the store only; the loaded window as a chip is epic 5 story 4's picker.

**Probe prompts (fixed, authored `Instruction`s):** call 1: "Add 2 and 3, then report the total by calling the tool report_total. Do not answer in text." Tool schema `{"type":"object","properties":{"total":{"type":"integer"}},"required":["total"],"additionalProperties":false}`. Call 2: "Reply with only a JSON object, with no other text, that matches this JSON schema: <schema>. Use the colour blue and the count 3." Schema `{"type":"object","properties":{"colour":{"type":"string"},"count":{"type":"integer"}},"required":["colour","count"],"additionalProperties":false}`. Only structure is judged, never the arithmetic.

**DR rows to add:** (1) probe refuses cloud Accounts until 4.18 lifts it (target 4.18, must close no); (2) `structured_output` classified not widening (target 4.17); (3) routing warnings read project overrides and discovery but not the shipped file (target 5.4); (4) shipped Anthropic context windows left not known (target 5.4); (5) shipped facts are from provider documentation and model cards, read at planning, not captured from live servers (target none, accepted).

## Verification

**Commands:**
- `cargo nextest run -p am-config -p am-domain -p am-engine -p am-store -p am-app -E 'test(probe) | test(chips) | test(capabilit)'` -- expected: all pass
- `just check` -- expected: green (fmt, clippy -D warnings, nextest, validate, register check)

## Auto Run Result

- **Summary:** shipped model facts in `templates/capabilities.yaml` (with the new `structured_output` field) merged under a project's `models/capabilities.yaml`; the four chips computed in `am_domain::chips`, marked known with their source or tested only from the latest passing probe for that Account and model at its current destination; `am_engine::probe` (one tool call, one schema output, prompts authored in am-app); an append-only `capability_probes` table (migration 0025) written by `WriteCommand::RecordProbe` with its `capability.probed` audit entry; `agentic accounts probe <account> <model> [--project]` and `agentic accounts chips [--project]`. Cloud (keyed) Accounts are refused before any Keychain read until 4.18.
- **Files:** config (`entities.rs`, `kinds.rs`, `lib.rs`), domain (`chips.rs` new, `routing.rs` `cost_of` pub), engine (`probe.rs` new), store (`0025_capability_probes.sql`, `probes.rs`, `lib.rs`, `migrations.rs`), app (`accounts.rs`, `accounts/probe.rs` new, `routing.rs`), `templates/capabilities.yaml`, `docs/deferred-register.md` (DR-276 to DR-280); tests as listed in Build.
- **Review (one round, quick on Sonnet plus the security lens on Opus):** 12 findings. 7 patched (5 medium, 2 low), 5 low rejected with reasons in the triage log, none deferred. The Opus lens found no egress, Keychain, credential, model-text or append-only breach.
- **Follow-up review recommended:** true. Patched counts: high 0, medium 5, low 2; two or more patched mediums on a first pass recommend one. The unverified risk is that the round-1 patches to the probe's egress wiring (the store audit sink, and the refusals moved before the project open) had no second review; tests and `just check` cover them. The owner allows a second round.
- **Verification:** `just check` green after the patches (fmt, clippy -D warnings, nextest, validate, register check).
- **Size:** code +1,201 / -7 lines; tests +2,153 / -21; docs and plan +217.
- **Residual risks:** the shipped facts come from documentation (DR-280); the `accounts_probe` date test assumes a zone between UTC-10 and UTC+13.
