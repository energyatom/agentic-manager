---
title: 'Models take files: native file parts, file chips and Test this model probes them'
type: feature
ticket: 9
created: '2026-12-04'
status: built
baseline_revision: '6921cf3fd01b9b62e23a4a0e8e9d77d075eaf785'
route: full
route_source: auto
risk: high
review: quick
review_source: pinned
lenses_ran: [quick, security-opus]
review_loop_iteration: 0
followup_review_recommended: false
context:
  - '{project-root}/AGENTS.md'
  - '{project-root}/docs/owner-standing-rules.md'
  - '{project-root}/docs/deferred-register.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-accounts-model-routing/tickets/story-capability-chips-and-test-this-model-plan.md'
warnings:
  - oversized
deferred:
  - summary: >-
      request_max_bytes is held to raw file bytes while providers count the base64-encoded request (DR-287).
    evidence: |-
      check_files sums f.bytes.len(); adapters send base64 (about 4/3 larger), so about 100 MB passes the shipped 128 MB Anthropic limit. No run or probe reaches a cloud model before 4.18.
    location: >-
      crates/am-domain/src/llm.rs check_files
    severity: medium
---

<intent-contract>

## Intent

**Problem:** Story 2.9 (epic 2 entry 9, R7; AD-5, AD-30, AD-31). File parts exist in `am_domain` and the three adapters, but which file types a model reads is hard-coded per adapter (Anthropic always PDF and images; compatible and Ollama native only through a `with_vision` flag no app path sets), the shipped capabilities file carries no file flags, size limits or token estimates, the OpenAI cloud adapter cannot send a PDF or office file (no Responses API), and no chip or probe says whether a model really reads a file type.

**Approach:** Ship `reads_pdf`, `reads_images`, `reads_office`, `reads_audio`, size limits and per-type token estimates per model in `templates/capabilities.yaml` (merged under `models/capabilities.yaml`); hand each adapter the merged per-model file facts, so a part the facts exclude, or one over a size limit, is refused with `ProviderError::Unsupported` before any byte; add the OpenAI Responses API path for file parts on an `openai` Account; add four file chips ("Reads PDF", "Reads images", "Reads office files", "Reads audio"); and extend `agentic accounts probe` with one synthetic fixture call per claimed file chip, stored per chip, marking it tested only when the answer names the fixture's known word.

## Boundaries & Constraints

**Always:**
- Tests first: acceptance tests written outside `src/`, run, seen failing, logged under `### Red run` in Implementation Notes before any `src/` change.
- Every file part is `UntrustedData` (`UntrustedData::file`), probe fixtures included. No adapter converts a file: a type the model's facts exclude, a type the adapter's API does not take natively, or a file over a limit is refused with worded `ProviderError::Unsupported` and zero bytes sent (`check_file_parts` runs before the body is built, and a test with a recording egress shows zero requests).
- Plain text parts (`FileKind::Text`) stay as today: rendered as fenced untrusted text, readable by every model.
- Facts per model: the project's `models/capabilities.yaml` field over the shipped field, field by field (as `am_config::merged_capability` does). A model absent from both files keeps the adapter's provider default (Anthropic: PDF and images; compatible and Ollama native: no file type but text). A model present with a flag false is refused for that type.
- A file chip reads tested only from the latest stored file probe for that exact Account, model and chip, passed, at the Account's current destination (2.7's rule). An override in `models/capabilities.yaml` reads known (`○ known (models/capabilities.yaml)`), never tested.
- A file probe judges only whether the reply names the fixture's known word (case-insensitive substring); no model text is stored or printed; `why` words are the app's own (or the adapter's own `Unsupported` words).
- The probe still refuses every cloud (keyed) Account before any Keychain read (2.7, until epic 4 story 18), so no fixture reaches a cloud model in this story. No user file is sent by the probe: fixtures are the app's own synthetic files.
- Usage from a call with a file part settles in the ledger under its step like any call (no change to the ledger; proven by a test).
- Every store mutation is a typed `WriteCommand` with `Actor` (`runtime::owner()`), committed with its audit entry.
- New config fields are documented as not privilege-widening for epic 4 story 17's exhaustive match, with a register row (classification proposed, decided by 4.17).

**Never:**
- No per-format reader, OCR, text extraction, page counting, image decoding or any silent conversion of a file (AD-30). No new crate or dependency.
- No file part sent by the compatible adapter except images (JPEG, PNG, WebP) to a model whose facts say `reads_images`; no file part sent by Ollama native except those images.
- No probe of a cloud Account, no ledger entry for a probe, no change to the folder-access grant, the cloud two-step folder-link confirmation (epic 12) or `am_domain::routing` warnings.
- No audio fixture: a claimed `reads_audio` is not probed (owner question on the fixture's licence, register row); no reintroduction of the compatible adapter for `local-ollama`; no change to an AD, ticket or the UX spines.

## I/O & Edge-Case Matrix

| Scenario | Input / State | Expected Output / Behavior | Error Handling |
|----------|--------------|---------------------------|----------------|
| Anthropic PDF | facts `reads_pdf: true`, request with one PDF part | body has one `document` block, `source.type` base64, `media_type` `application/pdf`, `data` = the file's base64 | — |
| Anthropic PNG | facts `reads_images: true`, PNG part | one `image` block, `image/png`, the file's base64 | — |
| Anthropic excluded | facts `reads_pdf: false` (override), PDF part | `Unsupported`, worded, zero requests | — |
| OpenAI xlsx | `openai` Account, facts `reads_office: true`, xlsx part | request to `{base}/responses` with an `input_file` (`filename`, `file_data` `data:<xlsx type>;base64,…`); no `/chat/completions` request | — |
| OpenAI PNG | same Account, `reads_images: true`, PNG part | `/responses` request with an `input_image` whose `image_url` is a `data:image/png;base64,…` URL | — |
| OpenAI stream | Responses SSE: text deltas, a function call, `response.completed` with usage | `ChatOutcome` text, one tool call, `Usage{input,output}`, `EndTurn`/`ToolUse`; `incomplete` max tokens → `MaxTokens` | `response.failed` / `error` → `Protocol` (redacted words) |
| OpenAI no file | `openai` Account, request without a non-text file part | `/chat/completions` as today (unchanged) | — |
| Compatible vision | LM Studio, facts `reads_images: true`, PNG part | `image_url` with `data:image/png;base64,…` URL | — |
| Compatible PDF | LM Studio, PDF part (even with an override `reads_pdf: true`) | `Unsupported`, zero requests reach the fixture server | — |
| Compatible text-only | model whose facts say `reads_images: false` (or unlisted), PNG part | `Unsupported`, zero requests | — |
| Too large | facts `file_max_bytes: 10`, a 20-byte PDF (or the sum over `request_max_bytes`, or an image over `image_max_bytes`) | `Unsupported` naming the size and limit, zero requests | — |
| Shipped facts | `shipped_capabilities()` | Anthropic models: PDF and images true, office and audio false, limits and estimates set; OpenAI models: PDF, images, office true; LM Studio and Ollama models: all four false | — |
| Override known | `models/capabilities.yaml` sets `reads_office: true` for a model | its Reads office files chip reads `○ known (models/capabilities.yaml)` | — |
| Token estimate | estimate (pdf 2 pages; image 1000×750 px; text 4,000 chars) | `2×pdf_page_tokens`; `ceil(750000/image_pixels_per_token)`; `ceil(4000/text_chars_per_token)` | a missing estimate → `None` |
| File probe pass | claimed chip; the reply names the known word | file probe row `passed`; chip `✓ tested <date>` for that Account, model and chip only | — |
| File probe miss | reply without the word | row `failed`, why "the reply did not name the word in the file"; chip stays known; printed `Reads PDF failed: …` | exit 1 |
| File probe refused | adapter refuses the fixture (e.g. LM Studio claimed `reads_pdf`) | row `failed` with the adapter's `Unsupported` words; zero bytes of it sent | exit 1 |
| File probe HTTP 4xx | server refuses (not 408/429) | row `failed`, "the server refused the file (HTTP n)" | exit 1 |
| Not judged | network error, 408/429, window refused on any call | nothing stored (no tool, schema or file row) | exit 1, worded as 2.7 |
| Audio claimed | override `reads_audio: true` | line `Reads audio not probed: …`, no row, chip stays known | no effect on exit code |
| No file claim | shipped `gpt-oss-20b` | exactly 2.7's two calls, unchanged output and exit codes | — |
| PDF call usage | engine run, step input a PDF `FilePart`, FakeLlm usage 1,234 in / 56 out on a priced link | the ledger row of that step's call settles at those tokens' price | — |

</intent-contract>

## Code Map

- `crates/am-domain/src/llm.rs` -- `ModelCapabilities` (L254-275 area) stays. Add `FileLimits { file_max_bytes, image_max_bytes, request_max_bytes: Option<u64> }`, `FileEstimate { pdf_page_tokens, image_pixels_per_token, text_chars_per_token: Option<u64> }` with `fn tokens(&self, measure: FileMeasure) -> Option<u64>` (`FileMeasure::{PdfPages(u64), ImagePixels{width,height}, TextChars(u64)}`, ceiling division; pure, used by epic 12 story 22, DR-180), `FileInputs { reads: ModelCapabilities, limits: FileLimits, estimate: FileEstimate }`, and `ProviderError::too_large(file_name, media_type, model, bytes, limit)` (an `Unsupported` with size words ending "Nothing was sent."). Add a shared `pub fn check_files(request, reads: ModelCapabilities, limits: &FileLimits, native: impl Fn(FileKind, &str) -> bool) -> Result<(), ProviderError>` (flags, adapter-native types, each limit, request sum over non-text file bytes). Re-export from `lib.rs` L87.
- `crates/am-domain/src/chips.rs` -- new `FileChip {Pdf, Images, Office, Audio}` (labels "Reads PDF", "Reads images", "Reads office files", "Reads audio"; `as_str` `pdf|images|office|audio` and `parse`), `FileFacts { reads_pdf, reads_images, reads_office, reads_audio: Option<Fact<bool>> }`, `FileProbeFact { chip, passed, date, destination }`, and `pub fn file_chips(facts: &FileFacts, probes: &[FileProbeFact], destination: &str) -> Vec<Chip>` (four chips, in FileChip order; tested only from a passed probe for that chip at `destination`; else known yes/no; else not known). Extend `ChipKind` with `File(FileChip)` and its label; `Chip::words` treats it as a bool chip. `chips()` (2.7) unchanged.
- `crates/am-config/src/entities.rs` L119-147 `ModelCapability` -- add `file_max_bytes`, `image_max_bytes`, `request_max_bytes`, `pdf_max_pages`, `pdf_page_tokens`, `image_pixels_per_token`, `text_chars_per_token: Option<u64>`, each with the not-widening doc line (as `structured_output`).
- `crates/am-config/src/kinds.rs` L880-945 `capabilities()` -- allow and parse the seven (`m.int`, 1..=10^12 for bytes, 1..=10^6 otherwise).
- `crates/am-config/src/lib.rs` L228-296 -- add `MergedFileInputs { reads_pdf.., reads_audio: Option<Fact<bool>>, limits: FileLimits, estimate: FileEstimate, pdf_max_pages: Option<u64> }` with `file_facts() -> FileFacts` and `inputs() -> FileInputs` (an unset flag is false there), `pub fn merged_file_inputs(provider, model, project) -> Option<MergedFileInputs>` (same `pick` merge) and `pub fn file_inputs(provider, project) -> BTreeMap<String, FileInputs>` (every model either file names for that provider). `MergedCapability` untouched.
- `templates/capabilities.yaml` -- add per model: Anthropic three (`reads_pdf: true`, `reads_images: true`, `reads_office: false`, `reads_audio: false`, `request_max_bytes: 134217728`, `image_max_bytes: 10485760`, `pdf_max_pages: 100`, `pdf_page_tokens: 3000`, `image_pixels_per_token: 750`, `text_chars_per_token: 4`); OpenAI six (`reads_pdf/images/office: true`, `reads_audio: false`, `file_max_bytes: 52428800`, `request_max_bytes: 52428800`, `pdf_page_tokens: 3000`, `image_pixels_per_token: 750`, `text_chars_per_token: 4`); `gpt-oss-20b` and `qwen2.5:7b-instruct` all four `false`, `text_chars_per_token: 4`. No YAML comment (2.7 C2). The facts' provenance goes in a register row, as DR-280.
- `crates/am-providers/src/anthropic.rs` L131-415 -- add `file_inputs: BTreeMap<String, FileInputs>` and `with_file_inputs(map)`; `capabilities(model)` = the map's entry, else the provider default; `check_file_parts` via `am_domain::check_files` (native: PDF, the four image types, text). Body mapping unchanged.
- `crates/am-providers/src/openai_compat.rs` -- same `file_inputs`/`with_file_inputs`; `with_vision` stays as the default for unlisted models (spike, tests); native: images (JPEG/PNG/WebP) only, plus text. Add `with_responses_api(bool)`: when set and the request carries a non-text file part, `check_file_parts` takes Responses-native types (PDF, office, images, audio `wav|mp3`), and `stream` posts to `{base_url}/responses` through the new module; otherwise unchanged.
- `crates/am-providers/src/openai_responses.rs` (new, `mod` in `lib.rs`) -- `pub fn request_body(req) -> Result<Value, ProviderError>`: `model`, `instructions` (system joined), `input` (user messages with `input_text` / `input_file {filename, file_data}` / `input_image {image_url, detail:"auto"}` / `input_audio {input_audio:{data, format}}`; assistant text as `{"role":"assistant","content":[{"type":"output_text","text"}]}`; tool calls as `function_call {call_id,name,arguments}`; results as `function_call_output {call_id, output}` with `render_untrusted_text`/`render_engine_result`), `tools` (`{type:function,name,description,parameters}`), `max_output_tokens`, `stream: true`, `store: false`. Stream parse over `drive_sse`: `response.output_text.delta` → text; `response.reasoning_text.delta`/`response.reasoning_summary_text.delta` → `ReasoningDelta`; `response.output_item.done` item `function_call` → one `ToolCall`; `response.refusal.delta` → `Refusal`; `response.completed`/`response.incomplete` → usage (`input_tokens`, `output_tokens`, both or none) and stop (`incomplete_details.reason` `max_output_tokens` → `MaxTokens`, `content_filter` → `Refusal`); `response.failed`/`error` → `Protocol` with `redaction::redact` words. Same `Caller::Account`, auth and `send_cancellable` as the chat path.
- `crates/am-providers/src/ollama_native.rs` L445-469 -- `file_inputs`/`with_file_inputs`, `check_files` (images JPEG/PNG/WebP + text); `with_vision` stays as the unlisted default.
- `crates/am-engine/src/probe.rs` -- add `pub async fn file_probe(provider, model, limit, prompt: &Instruction, file: UntrustedData, word: &str, unchecked: CheckedWindow, windows) -> Result<Part, ProviderError>`: one call, user message `[Instruction(prompt), Untrusted(file)]`; `Unsupported` → `Part::Failed(its message)`; HTTP 4xx except 408/429 → `Failed("the server refused the file (HTTP n)")`; other errors → `Err`; thinking words as `thinking_words`; pass when `reply.text` contains `word` ignoring ASCII case; else `Failed("the reply did not name the word in the file")`. `probe()` unchanged.
- `crates/am-store/migrations/0026_file_probes.sql` (new) + `src/migrations.rs` L60 list -- `capability_file_probes(id TEXT PK, account_id, model, destination, chip TEXT CHECK IN ('pdf','images','office','audio'), passed INTEGER CHECK IN (0,1), why TEXT NULL, probed_at)`, index `(account_id, model, chip, probed_at)`, no-update and no-delete triggers. Schema version 26: the older `schema_is_version_*` tests (six from 2.7 plus `capability_probes`) assert 26.
- `crates/am-store/src/lib.rs` L964-975 `RecordProbe` (+ handler L1204, src test L2752) and `src/probes.rs` -- add `files: Vec<FileProbe { chip: String, passed: bool, why: Option<String> }>` written in the same transaction with the same `probed_at`; audit args gain `<chip>` = `passed|failed` per file row. `Reader::latest_file_probes() -> Vec<FileProbeRow>` (latest per Account, model, chip).
- `crates/am-app/src/providers.rs` L270-310, L316-430 -- add `pub fn file_inputs_policy(provider, project) -> FilePolicy { inputs, responses: provider == "openai" }` with `apply_compat`, `apply_anthropic`, `apply_ollama`; apply in `wired_step` (LM Studio `lmstudio`, Ollama native `ollama`, listed by `account.provider`).
- `crates/am-app/src/accounts.rs` L1818-1840 (`test`, shipped facts only, as its output-limit policy) and `test_local` L2180 -- apply the same policy. `probe_prompts()` L1655 stays; add `file_prompt() -> Instruction` ("The attached file shows one word. Reply with that word only.").
- `crates/am-app/src/accounts/probe.rs` -- apply the file policy to the three adapters (project facts); after 2.7's two calls, for each claimed chip in `pdf, images, office` order call `file_probe` with its fixture; `audio` claimed prints `Reads audio not probed: no audio fixture ships yet (register DR-<n>); its chip stays known`. Any `Err` → nothing stored (2.7's `not_judged`). Store via `RecordProbe { .., files }`; print one line per chip (`Reads PDF passed` / `Reads PDF failed: <why>.`); exit 0 only when every judged part passed; summary lines name the chips. `chips` prints, after 2.7's four, the four `file_chips` lines (facts from `merged_file_inputs`, probes from `latest_file_probes` when schema ≥ 26).
- `crates/am-app/src/accounts/probe_files.rs` (new) -- the fixtures as `include_bytes!` from `templates/probe-files/` with their media types and words: `known-word.pdf` (`application/pdf`, word `MARIGOLD`), `known-word.png` (`image/png`, `LANTERN`), `known-word.xlsx` (spreadsheetml type, `HARBOUR`); label `probe:<file name>`.
- `templates/probe-files/` (new) -- hand-built synthetic fixtures, each well under 4 KB: a one-page PDF 1.4 with an uncompressed content stream drawing the word in Helvetica; a PNG (8-bit greyscale, black block letters drawn from a 5×7 bitmap font, scaled, zlib via Python's stdlib); an xlsx zip with STORED entries and the word as an inline string in A1. Generated once with a short Python stdlib script run from the scratchpad (not committed); committed as binaries.
- `crates/am-e2e/tests/trust/support/local_servers.rs` -- reuse `LocalWire::on_each`; a helper that reads a request body for assertions if missing.
- `docs/deferred-register.md` -- new rows (Design Notes).

## Tasks & Acceptance

**Execution:**
- [ ] `crates/am-domain/tests/file_inputs.rs` -- tests first: `check_files` (flags, native filter, each limit, request sum, text always passes, worded `Unsupported` / `too_large`), `FileEstimate::tokens` rows, `file_chips` marks (known shipped / project, not known, tested only for that chip + destination, latest wins, another chip untouched).
- [ ] `crates/am-config/tests/capabilities_file_inputs.rs` -- tests first: the seven fields parse and range-check; `shipped_capabilities()` file facts per the matrix and still no finding; `merged_file_inputs` override `reads_office: true` reads `Known::Project`; `file_inputs(provider, …)` map.
- [ ] `crates/am-providers/tests/file_parts.rs` -- tests first on `am_testkit::FakeEgress` and recorded fixtures (`fixtures/http/openai_responses/*.sse`, new, read with `am_testkit::recorded`): every adapter matrix row, including zero requests on each refusal and the Responses stream parse; update `ollama_native.rs` / spike tests only if an API they use changes (it should not).
- [ ] `crates/am-engine/tests/probe.rs` (append) -- `file_probe`: pass (lowercase word in prose), miss, `Unsupported` → failed with its words and no stream call, HTTP 400 failed, 429 and network → `Err`, thinking cut; the request's second part is `Part::Untrusted` holding the file.
- [ ] `crates/am-engine/tests/file_part_ledger.rs` -- a step whose input is a PDF `FilePart` on a priced link with `ok_usage`: its call's ledger row settles once at that usage's price (common helpers `priced`, `ok_usage`, `journal().entry_of`, `assert_settled_once`).
- [ ] `crates/am-store/tests/capability_probes.rs` (extend) and the schema-version tests -- `RecordProbe` with `files` writes them and the audit args in one transaction; append-only; `latest_file_probes` per chip; version 26.
- [ ] `crates/am-app/tests/accounts_probe_files.rs` -- tests first through `am_app::cli::accounts` on `LocalWire`: an LM Studio model with an override `reads_images: true` gets a third call carrying an `image_url` data URL of the PNG fixture and, answering `lantern`, `chips` shows `Reads images ✓ tested 2026-12-04` for that pair only; a reply without the word stores failed and the chip stays known (exit 1); an override `reads_pdf: true` on LM Studio → `Reads PDF failed:` with the refusal words, no third request carries the PDF; `reads_audio: true` prints not probed and stores no audio row; a network failure on the file call stores nothing; `chips` shows the four file chips (shipped `○ known`, override `models/capabilities.yaml`, unlisted `not known`); a run step on LM Studio with `reads_images: true` is not covered here (engine and adapter tests cover it).
- [ ] Log the red run, then implement the Code Map: domain → config → template file → providers → engine → store → app → fixtures → register rows.

**Acceptance Criteria:**
- Given an Anthropic Account with shipped facts, when a request carries a PDF and a PNG, then its body holds one `document` block (`application/pdf`, the file's base64) and one `image` block (`image/png`).
- Given an `openai` Account, when a request carries an xlsx and a PNG, then one request goes to `/v1/responses` with an `input_file` and an `input_image`, and none to `/chat/completions`.
- Given LM Studio, when a PDF part, or a PNG for a model whose facts do not say it reads images, is sent, then the call returns `Unsupported` in words and zero requests reach the server; a PNG to a model whose facts say `reads_images` goes as a base64 data URL.
- Given `agentic accounts probe` on a model that claims a file chip, when the reply names the fixture's word, then that chip reads tested for that Account and model only; when it does not, the chip stays known and the reason is printed in words.
- Given `models/capabilities.yaml` sets `reads_office: true`, when `agentic accounts chips` runs, then the Reads office files chip reads known from that file.
- Given a run step with a PDF input on a priced link, when the call reports its usage, then the ledger settles that usage under its step.
- `just check` passes.

## Implementation Notes

### Red run

2026-12-04, tester, before any `src/` change. Tests written (each new file pins its API in its doc comment, Code Map names): `crates/am-domain/tests/file_inputs.rs` (22), `crates/am-config/tests/capabilities_file_inputs.rs` (9), `crates/am-providers/tests/file_parts.rs` (24, on `FakeEgress` with new recordings `fixtures/http/openai_responses/{text,tool_call,reasoning,incomplete_max_tokens,incomplete_content_filter,refusal,failed,error}.sse`, written by hand in the Responses stream format), `crates/am-engine/tests/probe.rs` (7 `file_probe` tests appended), `crates/am-engine/tests/file_part_ledger.rs` (1; `tests/common` gains `Scripted::reading`, a scripted provider whose model reads the given file types), `crates/am-store/tests/capability_probes.rs` (5 new; its `RecordProbe` helper gains `files: Vec::new()` and its `schema_is_version_25_with_capability_probes` now asserts 26), `crates/am-app/tests/accounts_probe_files.rs` (8, reading the fixtures from `templates/probe-files/` at run time). The six older schema-version asserts (`offered_tools`, `fanout_store`, `document_hold`, `question_answer`, `review_store`, `handoff_store`) now say 26.

```
$ cargo nextest run -p am-domain --test file_inputs
error[E0432]: unresolved imports `am_domain::chips::FileChip`, `am_domain::chips::FileFacts`, `am_domain::chips::FileProbeFact`, `am_domain::chips::file_chips`
error[E0432]: unresolved imports `am_domain::FileEstimate`, `am_domain::FileInputs`, `am_domain::FileLimits`, `am_domain::FileMeasure`, `am_domain::check_files`
error[E0599]: no variant, associated function, or constant named `too_large` found for enum `ProviderError` in the current scope
error[E0599]: no variant, associated function, or constant named `File` found for enum `ChipKind` in the current scope
$ cargo nextest run -p am-config --test capabilities_file_inputs
error[E0432]: unresolved imports `am_config::file_inputs`, `am_config::merged_file_inputs`
error[E0432]: unresolved import `am_domain::chips::FileFacts`
error[E0609]: no field `file_max_bytes` on type `&ModelCapability`
$ cargo nextest run -p am-providers --test file_parts
error[E0432]: unresolved imports `am_domain::FileEstimate`, `am_domain::FileInputs`, `am_domain::FileLimits`
error[E0433]: cannot find `openai_responses` in `am_providers`
error[E0599]: no method named `with_file_inputs` found for struct `AnthropicProvider` in the current scope
error[E0599]: no method named `with_file_inputs` found for struct `OllamaNativeProvider` in the current scope
$ cargo nextest run -p am-engine --test probe --test file_part_ledger
error[E0432]: unresolved import `am_engine::probe::file_probe`
$ cargo nextest run -p am-engine --test file_part_ledger
PASS am-engine::file_part_ledger a_pdf_call_settles_its_usage_under_its_step
    (expected: the row pins that the ledger does not change for file parts)
$ cargo nextest run -p am-store --test capability_probes
error[E0432]: unresolved imports `am_store::FileProbe`, `am_store::FileProbeRow`
error[E0559]: variant `WriteCommand::RecordProbe` has no field named `files`
error[E0599]: no method named `latest_file_probes` found for struct `Reader` in the current scope
$ cargo nextest run -p am-store --test offered_tools --test fanout_store --test document_hold --test question_answer --test review_store --test handoff_store -E 'test(schema_is_version)'
FAIL am-store::handoff_store schema_is_version_21   assertion `left == right` failed  left: 25  right: 26
FAIL am-store::review_store schema_is_version_22    left: 25  right: 26
FAIL am-store::fanout_store schema_is_version_20    left: 25  right: 26
FAIL am-store::document_hold schema_is_version_23   left: 25  right: 26
FAIL am-store::offered_tools schema_is_version_25   left: 25  right: 26
FAIL am-store::question_answer schema_is_version_18_and_left_reason_has_window   left: 25  right: 26
$ cargo nextest run -p am-app --test accounts_probe_files
error[E0432]: unresolved import `am_store::FileProbeRow`
error[E0599]: no method named `latest_file_probes` found for struct `Reader` in the current scope
```

Notes for the build: the engine's `file_probe` is pinned to call `provider.check_file_parts` before `stream` (a refused fixture makes no stream call); `ToolCall.id` from a Responses `function_call` is its `call_id`; the CLI's file probe line on a miss is `Reads images failed: the reply did not name the word in the file.`; `chips` prints exactly eight lines per block (2.7's four, then the four file chips).

### Build

2026-12-04, coder (after the red run above). Not committed. **Status: blocked on two items (B1, B2); everything else is built and green.**

**Decisions:**
- D1 `check_files` (am-domain) checks, per non-text file part in order: the facts flag and the adapter's `native(kind, media_type)` (one worded `unsupported`), then `file_max_bytes`, `image_max_bytes` (images only), then the running sum against `request_max_bytes` (worded with the sum and the limit). Text parts are skipped entirely. `FileEstimate::tokens` uses `div_ceil`; a zero divisor reads `None`.
- D2 Adapters: a model in the `with_file_inputs` map uses its entry; an unlisted model keeps the provider default (Anthropic PDF and images; compatible and Ollama native: images only under `with_vision`, else text only). Native types: Anthropic PDF plus JPEG/PNG/GIF/WebP; compatible Chat Completions and Ollama `/api/chat` JPEG/PNG/WebP; Responses PDF, office, JPEG/PNG/GIF/WebP, audio `wav`/`mp3`. Body builders now read the facts (`capabilities(model).reads_images`) instead of `vision`.
- D3 The Responses path is taken only when `with_responses_api(true)` and the request carries a non-text file part; it runs `check_file_parts` (with Responses-native types) before building the body, uses the same Account, auth, seat and `send_cancellable`, and has no output-limit retry or raw-stream tap (neither applies to Responses). Tool calls are emitted at the end, as the chat path does; a cancel drops them.
- D4 `FilePolicy`/`file_inputs_policy(provider, project)` in `am-app/src/providers.rs`; applied in `wired_step` (LM Studio `lmstudio`, Ollama `ollama`, listed Accounts by `account.provider`), in `test` and `test_local` (shipped facts only) and in `accounts probe` (project facts).
- D5 Probe: after 2.7's two calls, each claimed chip (merged fact `true`) in pdf, images, office order gets one `file_probe` with its fixture; any `Err` on any call stores nothing (2.7's `not_judged`). A file row's `why` is its printed line (`Reads PDF failed: <words>.`; a trailing period of the adapter's words is not doubled). The summary line names the chips: all passed reads 2.7's words with the file chips added; otherwise it names the chips that stay known, then those that read tested. With no file claim the output is 2.7's, unchanged.
- D6 Fixtures generated once by a stdlib Python script in the scratchpad (not committed): `known-word.pdf` 583 B (PDF 1.4, uncompressed stream, Helvetica), `known-word.png` 237 B (8-bit greyscale, 5x7 block letters scaled 6x), `known-word.xlsx` 2,263 B (STORED zip entries, inline string in A1).
- D7 Register rows DR-281 to DR-286 (DR-286 is D9 below).

**Changes to tests outside the red run, or fixes to red-run tests (none weakened):**
- D8 `crates/am-providers/tests/file_parts.rs` `ollama_native_follows_the_facts`: its first (passing) request now carries `CheckedWindow::engine_checked(4096)`. Without it the native adapter refuses every `local-ollama` call with no checked window (story 4.20), so the test could never pass; every assertion is unchanged.
- D9 `crates/am-config/src/checks.rs` `is_secret_key`: a key ending `_per_token` no longer matches by its name. The plan's field names `text_chars_per_token` and `image_pixels_per_token` end `_token`, so the shipped file failed with "secret-looking value" (and the red-run range test expects exactly one finding for a text value). A key-shaped or registered-secret value under such a key is still flagged. Security-adjacent: recorded as owner question DR-286.
- D10 `crates/am-config/tests/capabilities_output_limit.rs`: its assert that OpenAI models have `reads_pdf: None` in the shipped file now asserts `Some(true)`, the plan's "Shipped facts" row.
- D11 `crates/am-app/tests/accounts_probe.rs` (2.7) `chips_reads_known_from_the_shipped_list`: the exact block of `gpt-oss-20b` now lists the four file chips after 2.7's four, per the red-run note "`chips` prints exactly eight lines per block".

**Blocked (need the owner or the manager):**
- B1 `accounts_probe_files::chips_show_the_four_file_chips` fails at its `anthropic › claude-haiku-5-5` assertions: it expects `Reads PDF ○ known (shipped model list)` for the Account id `anthropic`, which is not on the test's Mac (no Accounts file), so its provider is unknown and, as for 2.7's Tools chip in the same block, the facts read `not known`. Nothing in the plan says an unlisted Account id stands for the provider of that name; the test disagrees with the plan's merge (keyed by the Account's provider), so it was left failing and reported. Options: (a) the test adds an `anthropic` Account to the temporary HOME (a test fix), or (b) the chips read an unlisted Account id that names a provider as that provider (new behaviour, a plan change; it would also change 2.7's chips).
- B2 `just denylist` (and `xtask::denylist current_repo_passes`) fail with 17 findings: the scan derives every kebab-case file stem under `templates/` as department vocabulary, so the plan's fixture names (`templates/probe-files/known-word.*`) make `known-word` a denied term in `crates/` (the `include_bytes!` paths in `probe_files.rs` and the red-run tests in am-engine and am-app). A narrow exclusion of `templates/probe-files/` from the harvest in `xtask/src/denylist.rs` was tried and refused by the session's permission check (a change to a CI guard), so it was not made. Options: (a) the owner approves that exclusion, or (b) a plan change renames the fixtures to a stem without a hyphen (the red-run tests name the files, so they change too).

**Files touched:** am-domain `src/llm.rs`, `src/lib.rs`, `src/chips.rs`; am-config `src/entities.rs`, `src/kinds.rs`, `src/lib.rs`, `src/checks.rs`, `tests/capabilities_output_limit.rs`; `templates/capabilities.yaml`; am-providers `src/anthropic.rs`, `src/openai_compat.rs`, `src/openai_responses.rs` (new), `src/ollama_native.rs`, `src/lib.rs`, `tests/file_parts.rs` (D8); am-engine `src/probe.rs`; am-store `migrations/0026_file_probes.sql` (new), `src/migrations.rs`, `src/lib.rs`, `src/probes.rs`; am-app `src/providers.rs`, `src/accounts.rs`, `src/accounts/probe.rs`, `src/accounts/probe_files.rs` (new), `tests/accounts_probe.rs` (D11); `templates/probe-files/known-word.{pdf,png,xlsx}` (new); `docs/deferred-register.md` (DR-281 to DR-286).

**Size:** code (src, migration, shipped YAML) about +1,490 / -113 lines, including `templates/capabilities.yaml` +94; tests changed by the build +14 / -2 (the red run's own test lines are not counted here); register +6 rows.

**Verification:** `cargo fmt --all -- --check` and `cargo clippy --all-targets -- -D warnings` pass. `cargo nextest run --no-fail-fast`: 3,118 run, 3,116 passed, 2 failed (B1 and B2's `xtask::denylist current_repo_passes`). Every other red-run test passes: am-domain `file_inputs` 22/22, am-config `capabilities_file_inputs` 9/9, am-providers `file_parts` 24/24, am-engine `probe` (file_probe 7) and `file_part_ledger`, am-store `capability_probes` and the six schema-version tests, am-app `accounts_probe_files` 7/8. `just doctest`, `check-deps`, `check-forbid`, `runtime-paths`, `fixed-hosts`, `seam-guard`, `register` (286 entries) and `validate` pass; `just denylist` fails (B2). So `just check` is red on B1 and B2 only.

## Plan Change Log

- **C1 (coordinator, 2026-12-04; test bug, resolves B1):** `chips_show_the_four_file_chips` assumed the Account id `anthropic` reads as the Anthropic provider, but no such Account is on the test's Mac; its block now asserts `Reads PDF not known` and `Tools not known`, as 2.7 reads it. The shipped Anthropic file facts stay pinned in `capabilities_file_inputs`. No behaviour change.
- **C2 (coordinator, 2026-12-04; resolves B2):** the probe fixtures are `templates/probe-files/word.{pdf,png,xlsx}` (a stem with no hyphen), so the denylist harvest does not take the stem as vocabulary; `xtask/` is unchanged. The red-run tests that named `known-word.*` now name `word.*`.
- **C3 (coordinator, 2026-12-04; replaces D9):** the build's change to `is_secret_key` (a key ending `_per_token` not matched by its name) is reverted: the config secret check is unchanged. The two estimate keys are renamed `image_token_pixels` (pixels in one image token) and `text_token_chars` (characters in one text token) in `ModelCapability`, `FileEstimate`, the shipped file and the tests; DR-286 is withdrawn before merge (its id is not reused) and DR-282 names the new keys.

## Review Triage Log

### 2026-12-04 — Review pass (round 1; lenses: quick and security, both on Opus)
- verdicts: 3 findings — high 0, medium 2, low 1, false 0, maybe-false 0 (the security lens reported "no finding" on Q1 egress, Q2 refusal before bytes, Q3 no conversion, Q4 untrusted, Q5 store and audit, and Q7)
- findings:
  - `[medium]` `[patch]` (quick) `openai_responses::request_body` sends function tools without `strict`, and the Responses API defaults a function tool to strict, so a tool with an optional property would get HTTP 400 only when a file part routes the call to `/responses` — now sends `"strict": false`, as the chat path behaves; `file_parts.rs` asserts it.
  - `[low]` `[reject]` (quick) `file_probe` drops the window check's warnings for the file calls, which `probe()` returns and the CLI prints — only met on `local-ollama` with a hand-set file claim and a lowered budget; the thinking-cut words already name the budget actually sent, and the fix adds return surface to a test-pinned API.
  - `[medium]` `[patch]` (security Q6) The new limit fields' doc comments and DR-282 say a limit "only narrows" what is sent, but a project override replaces the shipped value either way (and can turn a shipped `reads_*: false` to true), so 4.17 would classify them on a false reason — the comments and DR-282 now say an override can loosen a shipped limit or flag and add no host, tool, spend ceiling or file grant; the classification stays proposed for 4.17.

### 2026-12-04 — Review pass (round 2, final; lenses: quick and security, both on Opus)
- verdicts: 5 findings — high 0, medium 2, low 3, false 0, maybe-false 0 (the security lens reported "no finding" on Q1 to Q6; its Q2 and Q7 observations are the latent items in DR-287 and DR-288)
- findings:
  - `[medium]` `[patch]` (quick) `am_config::file_inputs` put a model whose files set no `reads_*` flag (say, an entry that only sets a window) in the adapter map with every flag false, so an Anthropic model lost its PDF and image default while its chips read not known — such a model is now left out of the map and keeps the provider default, as the Boundaries say.
  - `[low]` `[patch]` (quick) A file chip read tested from a passed probe even after the owner set that flag false, though the adapter then refuses the type — `file_chips` no longer reads tested while the facts say false (a probe with no fact still reads tested, as the red-run test pins and 2.7 does).
  - `[medium]` `[defer]` (quick; security Q2 observation) `request_max_bytes` is held to raw bytes while providers count the base64 request, so about 100 MB passes the shipped 128 MB Anthropic limit and is refused after upload; text parts and provider-default models have no byte limit — a patch to the encoded size was tried and reverted because it changes the red-run tests' pinned sums; no run or probe reaches a cloud model before 4.18. DR-287, target 12.22.
  - `[low]` `[patch]` (quick) The `capability.probed` audit entry said `passed: true` when Tools and Structured output passed but a file chip failed — `passed` now also needs every file row to pass; the per-chip args are unchanged.
  - `[low]` `[patch]` (quick) `templates/probe-files/word.pdf` declared `/Length 40` for a 39-byte stream — now 39 (same digit count, so the xref offsets hold; checked).
  - Security lens Q7 (latent, not a finding of this diff): once 4.18 opens cloud runs, a linked-folder file part could reach a cloud model through the adapters, which do not enforce the folder-link two-step — DR-288 (4.18 refuses a cloud call holding a file part until epic 12's check lands).

## Design Notes

**Decisions under the standing rules (planner, 2026-12-04):**
- *Unlisted models keep the provider default.* AD-31's "shipped defaults follow the providers" is the adapter default; the capabilities files narrow or widen per model. A compatible or Ollama model the files do not list reads text only, so a local image goes only to a model the owner (or the shipped file) says reads images.
- *Responses only for file parts.* AD-31: "the OpenAI cloud adapter uses the Responses API for file parts"; calls without a non-text file part keep Chat Completions (ticket 11's output-limit handling unchanged). Responses sends `max_output_tokens` and `store: false` (nothing kept at OpenAI beyond the call).
- *Ollama native images.* Since 4.20 `local-ollama` uses `/api/chat`, whose message `images` field is Ollama's native image input (already built); it follows the same facts rule. The compatible adapter is not brought back for Ollama.
- *Probe reach.* A PDF or office probe cannot pass on this Mac's servers (they take images only) and cloud Accounts stay refused until 4.18, so the PDF pass is proven on the engine and store paths with a fake provider and at the CLI with images; the CLI proves a refused PDF probe. Probe fixtures are app-owned synthetic files, not files from a linked folder, so the folder-link two-step does not apply to them; register row for 4.18 to recheck when cloud probes open.
- *No page or pixel counting.* Estimates are a pure function of a measure the caller supplies; nothing here reads a PDF or decodes an image (AD-30). `pdf_max_pages` is shipped and parsed but not enforced (enforcing needs a page count: register row, target 12.22).
- *Audio.* A spoken-word WAV needs speech synthesis; macOS system voices' licence forbids redistributing their output and no MIT-compatible voice is in the stack, so no audio fixture ships (owner question, register row). Reversible: add the fixture and one table row.
- *Not judged ≠ failed (2.7).* Any network, 408/429 or window error on any of the probe's calls stores nothing.

**DR rows to add (next free ids from DR-281):** (1) audio fixture: owner question on a licence-clean spoken-word WAV (target owner, must close no); (2) the seven new `ModelCapability` fields and the `reads_*` flags documented as not widening, classification proposed for 4.17 (target 4.17); (3) shipped file facts, limits and estimates from AD-31's provider documentation, not live-checked (accepted, target none); (4) `pdf_max_pages` not enforced, and the per-type estimate not yet used for reservations (target 12.22); (5) cloud file probes open with 4.18: recheck that only app fixtures reach a cloud model and price the probe (target 4.18).

## Verification

**Commands:**
- `cargo nextest run -p am-domain -p am-config -p am-providers -p am-engine -p am-store -p am-app -E 'test(file) | test(probe) | test(chips) | test(capabilit) | test(schema_is_version)'` -- expected: all pass
- `just check` -- expected: green (fmt, clippy -D warnings, nextest, validate, register check)

## Auto Run Result

- **Summary:** per-model file facts (`reads_pdf`, `reads_images`, `reads_office`, `reads_audio`, three byte limits, `pdf_max_pages`, per-type token estimates) shipped in `templates/capabilities.yaml` and merged under `models/capabilities.yaml`; every adapter takes them (`with_file_inputs`) and refuses an excluded, non-native or oversized file part with a worded `Unsupported` before any byte (`am_domain::check_files`); the OpenAI cloud adapter sends file parts through the Responses API (`openai_responses.rs`, `store: false`, `strict: false`); four file chips; `agentic accounts probe` sends one synthetic fixture (PDF, PNG, xlsx under `templates/probe-files/`) per claimed chip and stores the result per chip (migration 0026, append-only), tested only when the reply names the known word; a file-part call's usage settles in the ledger under its step.
- **Files:** am-domain (`llm.rs` limits, estimates, `check_files`; `chips.rs` file chips), am-config (seven fields, `merged_file_inputs`, `file_inputs`), am-providers (four adapters, new `openai_responses.rs`), am-engine (`file_probe`), am-store (0026, `RecordProbe.files`, `latest_file_probes`), am-app (`FilePolicy` in runs, `test`, `test_local`, `probe`; `probe_files.rs`), `templates/`, `docs/deferred-register.md` (DR-281 to DR-285, DR-287, DR-288; DR-286 withdrawn before merge).
- **Review (two rounds, quick and security on Opus):** round 1, 3 findings: 2 medium patched (Responses `strict: false`; the "only narrows" rationale corrected in the doc comments and DR-282), 1 low rejected. Round 2, 5 findings: 1 medium and 3 low patched, 1 medium deferred (DR-287); the security lens found no breach on egress, refusal before bytes, no conversion, untrusted content, append-only audited writes or weakened checks.
- **Follow-up review recommended:** false. Two rounds is the cap the coordinator set; round 2 patched no high.
- **Verification:** `just check` (fmt, clippy -D warnings, nextest, validate, denylist, register check): green after the round 2 patches (3,118 tests passed, 8 skipped; exit 0).
- **Size:** code +1,623 / -112 (src, migrations, shipped YAML; fixtures are binary); tests +3,315 / -15 (test files and recorded fixtures).
- **Residual risks:** DR-281 (no audio fixture; owner question on a licence-clean spoken-word WAV), DR-282 (classification for 4.17), DR-283 (shipped facts from documentation), DR-287 (raw versus encoded request limit), DR-288 (cloud file parts before epic 12's two-step).

