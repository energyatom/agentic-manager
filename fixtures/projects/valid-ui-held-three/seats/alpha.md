---
schema_version: 2
name: Alpha
role: Researcher
team: core
description: Reads pages on three hosts.
model:
  account: local-lmstudio
  model: example-local
capabilities:
  folder_access:
    on: false
allowed_hosts:
  - one.example.org
  - two.example.org
  - three.example.org
---
Read the pages and list what changed.
