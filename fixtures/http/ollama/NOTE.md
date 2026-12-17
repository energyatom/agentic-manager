# Ollama fixtures (story 2.4)

The owner captured these on 2026-11-29 from their own Ollama 0.40.19
(`GET /api/version` answered `{"version":"0.40.19"}`), with `qwen3.5:4b`
loaded. The capture used GET requests only and sent no key. The tester
trimmed each file to the fields the parser reads (plan Q5) and the model
ids. The owner may rename the ids at review; the parser does not depend
on them.

- `tags.json`, from `GET /api/tags`: two pulled models, `qwen3.5:4b` and
  `qwen3.8:27b`. It keeps `models[].name` (the id the parser reads),
  `models[].model` (the same id, kept as captured) and
  `models[].capabilities`, as captured: `completion`, `vision`, `thinking`
  and `tools` for both (review round 2, V1). An entry that lists `embedding`
  and not `completion` is an embedding model, counted apart and never
  picked for chat.
- `tags_with_embedding.json`: **derived**, not captured. It is `tags.json`
  plus one embedding model, `nomic-embed-text:latest`, with `capabilities:
  ["embedding"]` (review round 2, V1). The owner's capture holds no
  embedding model.
- `ps_loaded.json`, from `GET /api/ps` with `qwen3.5:4b` loaded. It keeps
  `models[].name`, `models[].model` and `models[].context_length` (32768,
  the loaded context window; DR-007's field, seen live).
- `ps_empty.json`, from `GET /api/ps` after the model was unloaded:
  `{"models":[]}`, as captured.
- `tags_empty.json`, nothing pulled: **derived** from `tags.json` with
  `models: []`. It was not captured.

Every other captured field is dropped:

- in `/api/tags`: `modified_at`, `size`, `digest` and `details`;
- in `/api/ps`: `size`, `digest`, `details`, `expires_at`, `size_vram` and
  `runner`.

`modified_at` and `expires_at` carried the owner's time-zone offset. The
version answer is recorded here and not committed, because discovery never
sends `GET /api/version` (plan Q1).

`qwen3.5:4b`'s captured `capabilities` hold `thinking`, so it is a reasoning
model. A live `agentic accounts test local-ollama` answer may come back
empty (spike finding 8).

## Thinking captures (story 2.6)

The owner captured these on 2026-11-30 from the same Ollama 0.40.19
(`ollama --version`: "ollama version is 0.40.19") with `qwen3.5:4b`,
through `POST http://127.0.0.1:11434/v1/chat/completions` with
`"stream":true` and `"stream_options":{"include_usage":true}` (plan step
A). No key was sent. The prompt of the first two was "Count from one to
three in words, one word per line, and nothing else." Ollama streams the
model's thinking in each delta's `reasoning` field.

- `chat_thinking.sse`: `max_tokens` 2048. 1,369 characters of
  reasoning, then the answer `one\ntwo\nthree`, `finish_reason: stop`,
  usage 27 prompt and 412 completion tokens (the completion count
  includes the thinking).
- `chat_thinking_cut.sse`: the same prompt at `max_tokens` 64. 229
  characters of reasoning and no answer (every `content` is empty),
  `finish_reason: length`, usage 27 prompt and 64 completion tokens.
- `chat_thinking_tool.sse`: "Look up the word otter with the lookup_word
  tool." with one `lookup_word` tool, `max_tokens` 2048. 266 characters
  of reasoning, then one tool call `lookup_word {"word":"otter"}` (id
  `call_4uttu4j7`, as captured), `finish_reason: tool_calls`, usage 277
  prompt and 95 completion tokens.

The tester trimmed each event to what the parser reads, plus the model
id: `id` (renamed `chatcmpl-fixture-ollama-thinking…`), `object`,
`created` (set to 1795000000), `model`, `choices` as captured (each
`delta` with its `role`, `content`, `reasoning` and `tool_calls`, and
`finish_reason`), and `usage`'s `prompt_tokens`, `completion_tokens` and
`total_tokens`. Dropped from every event: `system_fingerprint`
(`fp_ollama`); from the usage event: `prompt_tokens_details` and
`timings` (prompt and generation timings). The reasoning text is kept
as captured: synthetic model output on a fixed prompt. Each event is
re-serialised as compact JSON on one `data:` line, events separated by
a blank line, ending with `data: [DONE]`, as captured.

`chat_thinking_tag_leak.sse` (story 2.6 review, 2026-12-01): the owner's
live capture of the same prompt at `max_tokens` 4096 with
`stream_options.include_usage`, the one of five raw curl requests in which
Ollama leaked: 788 characters of `reasoning`, then `content`
`one\ntwo\nthree\n`, a literal `</think>`, a blank line and the answer
`one\ntwo\nthree`, `finish_reason: stop`, usage 27 prompt and 235
completion tokens. Trimmed as the files above (id renamed
`chatcmpl-fixture-ollama-thinking-tag-leak`).

`chat_thinking_tag_leak_twice.sse` (story 2.6 review, 2026-12-01): run 6
of the owner's ten live `accounts test --show-thinking` reruns, in which
qwen3.5:4b sent a second, stray `</think>` after its answer. The raw
stream was not kept, so the file is rebuilt from that run's printed
output: the `reasoning` is its stderr thinking (692 characters; the run counted 706 with the
leaked 13, one whitespace character is lost in the printout; split into
words), then `content` `One\nTwo\nThree`, `</think>`, a blank line, the
answer `One\nTwo\nThree\n` and a second `</think>`; `finish_reason: stop`,
usage 27 prompt and 223 completion tokens as printed.

## Model info (story 3.10)

**Derived, not captured** (tester, 2026-12-01), from Ollama's documented
"Show model information" response (`POST /api/show` with `{"model": …}`;
`parameters` text and `model_info` keyed by `general.architecture`), for
the context-window chain's second source. The owner's Ollama 0.40.19 was
not asked; a real capture is owed with DR-216's. The architecture word
`qwen35` and the values are the tester's own.

- `show_model_info.json`: `model_info["qwen35.context_length"]` 262144, and
  a `parameters` text with no `num_ctx`.
- `show_num_ctx.json`: the same, with `num_ctx 8192` in `parameters` (the
  size Ollama loads the model at; it wins over `model_info`).
- `show_no_context.json`: no `<arch>.context_length` and no `num_ctx`.
- `show_num_ctx_32k.json`, `show_num_ctx_128k.json` (review round 2, owner
  2026-12-02; derived by the implementer): `show_num_ctx.json` with
  `num_ctx` 32768 and 131072, the window Ollama would reload a loaded model
  at, so a reported window of that size is checked as it is.

## Load on demand (story 3.10, owner second round)

**Derived, not captured** (tester, 2026-12-01), from Ollama's api.md
"Generate a completion" → "Load a model" (`POST /api/generate` with only
`{"model": …}`: "If an empty prompt is provided, the model will be loaded
into memory").

- `generate_load.json`: the documented answer (`response` empty, `done`
  true), plus `done_reason: "load"` as the chat variant documents.
- `generate_not_found.json`: an error body for a model that is not pulled
  (status 404 in the tests); the docs give no body here, so its shape is
  the tester's guess.
- `ps_loaded_large.json`: `ps_loaded.json` with `context_length` 131072
  (the CLI test's fallback, loaded already).

## Native chat captures (story 4.20)

The manager captured these live on 2026-12-04 (the owner's answer to the
4.20 plan's Q5) from the owner's Ollama 0.40.19 with `qwen3.5:4b` (runner
`mlx`), through `POST http://127.0.0.1:11434/api/chat` with
`"stream":true` and `"options":{"num_ctx":32768,…}`. No key was sent. The
body is NDJSON: one JSON object a line, the last with `"done":true`.
Ollama streams the model's thinking in `message.thinking`, apart from
`message.content`.

- `chat_native_plain.ndjson`: "Say OK." 383 characters of thinking, then
  the answer `OK`; `done_reason: stop`, `prompt_eval_count` 13 and
  `eval_count` 105 (the output count includes the thinking).
- `chat_native_thinking_tool_call.ndjson`: one `add` tool (two numbers) and
  a prompt to add 2 and 3 with it. 141 characters of thinking, then one
  line holding the whole tool call (`id` `call_qab197a9`,
  `function.index` 0, `name` `add`, `arguments` the JSON object
  `{"a":2,"b":3}`, not a string), no answer; `done_reason: stop` (not a
  tool-call reason), `prompt_eval_count` 287 and `eval_count` 78.
- `chat_native_cut_num_predict.ndjson`: a counting prompt at
  `num_predict` 8, with no thinking: the answer `One, Two, Three, Four,`
  cut off; `done_reason: length`, `prompt_eval_count` 21 and `eval_count` 8.

The implementer trimmed each line to what the parser reads, plus the model
id: `model`, `message` as captured (`role`, `content`, `thinking`,
`tool_calls`), `done`, `done_reason`, `prompt_eval_count` and
`eval_count`. Dropped from every line: `created_at`; from the last line:
`total_duration`, `load_duration`, `prompt_eval_duration`,
`eval_duration` and `prompt_eval_cached_count`. Each line is re-serialised
as compact JSON, in the captured order; the text is kept as captured
(synthetic model output on fixed prompts).

The other tests of `local-ollama`'s native path (am-app, am-e2e and the
smoke tests) replay the compatible captures above (`chat_thinking*.sse` and
the hand-written streams in the tests) re-written as native NDJSON by
`am_testkit::ollama_native_from_sse`: **derived**, not captured. Only the
three `chat_native_*` files are Ollama's own native output.

## Where a model runs (story 4.17b, DR-359 (4))

**Derived, not captured** (tester, 2026-12-17), from Ollama's "Show model
information" answer for a cloud model, which names where the model really
runs in `remote_model` and `remote_host`. No Ollama was asked; a real
capture of a cloud model's `/api/show` is owed with DR-216's. The values
are the tester's own.

- `show_remote.json`: both `remote_model` (`gpt-oss:120b`) and
  `remote_host` (`https://ollama.com:443`).
- `show_remote_host.json`: `remote_host` only.
- `show_remote_model.json`: `remote_model` only.
- `show_remote_empty.json`: both present and empty (no remote report).

`show_model_info.json` above has neither: a model on this Mac.
