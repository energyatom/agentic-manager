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
