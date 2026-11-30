---
schema_version: 2
name: Alpha
role: Writer
team: core
description: Answers on a local thinking model.
model:
  account: local-ollama
  model: qwen3.5:4b
fallback:
  - account: local-lmstudio
    model: gpt-oss-20b
  - account: anthropic
    model: claude-haiku-5-5
---
Answer in as few words as the question needs.
