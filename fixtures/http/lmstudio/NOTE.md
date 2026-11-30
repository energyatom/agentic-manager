# LM Studio fixtures (story 2.4)

**These files were built from the documented API, not captured (DR-216).**

The tester built them on 2026-11-29 from LM Studio's documented REST v1
`GET /api/v1/models` response, as the coordinator read it from LM Studio's
developer docs that day (REST API v1, "List models"), and from what
`docs/spike-report.md` recorded on 2026-11-20. The owner has no LM Studio.
DR-216 still owes a real capture and the owner's review, and must close
before the v0.1 gate (4.13). The example values are the tester's own; none
is copied from the docs' examples.

The fields the parser reads:

- `models[].key`: the model id;
- `models[].type`: `llm`, `embedding` or `decision`;
- `models[].loaded_instances[].config.context_length`: each loaded
  instance's context window;
- `models[].max_context_length`: the model's ceiling (it may be null).

The other documented fields are kept, so the tests prove that unknown
fields are ignored.

- `models_loaded.json`: two `llm` entries and one `embedding` entry.
  - `google/gemma-4-e4b` is loaded at 32768, with a ceiling of 131072.
  - `qwen/qwen3.5-9b` is not loaded, with a ceiling of 262144.
  - `text-embedding-bge-small-en-v1.5` is not loaded, with a ceiling of 512.
- `models_none_loaded.json`: the same three entries, with every
  `loaded_instances` empty.

Added in review round 2 (tester, 2026-11-29), from the same documented
schema and also not captured (DR-216):

- `models_embedding_loaded.json` (V3): the same three entries, where the
  only loaded instance is the embedding model's
  (`text-embedding-bge-small-en-v1.5`, context 512). No `llm` is loaded.
- `models_instance_id.json` (V4): `models_loaded.json`, except that
  `google/gemma-4-e4b`'s loaded instance has the `id`
  `google/gemma-4-e4b:2`, which differs from its `key`. A chat call names
  the loaded instance's `id`; `list` shows the `key`. Check it again
  against DR-216's real capture.
