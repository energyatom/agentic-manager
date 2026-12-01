# Weekly local smoke test

`just smoke-local` runs the built `agentic` binary against a real local model
server (story 3.26). Tests never touch a real model; this is the one place the
shipped binary meets one. Run it in a real terminal, never in CI.

## Before

- Ollama running with a tool-capable model (the fixture's default is
  `local-ollama` / `qwen3.5:4b`), or LM Studio with one loaded.
- Nothing else is needed: no key, no account.

## Run

```text
just smoke-local
```

It makes the smoke project on the first run at
`~/Library/Application Support/agentic-manager-smoke/project/` (from
`fixtures/projects/smoke-local/`) and reuses it after; it never overwrites or
deletes it. Answer the gate on the terminal.

## Checklist

- The run succeeded.
- Its output was schema-valid after at most one repair.
- One `table_write` row with its history (`agentic status --project <folder>`).
- The Keychain gained no entry from this command.
- The audit shows egress only to 127.0.0.1.

## Keychain entry

Once story 9.10 lands, the first writer open of the smoke project creates the
entry `backup-key:0193a4b2-7c3e-7a10-8f5d-6b2e9c41d0a7` (service
`agentic-manager`). To remove it:

```text
security delete-generic-password -s agentic-manager -a backup-key:0193a4b2-7c3e-7a10-8f5d-6b2e9c41d0a7
```

The next run then makes a new one.

## Raw stream (developer only, DR-234)

`AGENTIC_SMOKE_RAW_STREAM=1 just smoke-local` saves the raw response of an
odd local reply (a stray `<think>` or `</think>`, the answer repeated, or an
empty answer). It is honoured only by `smoke-local`, for the smoke project's
reserved local Accounts, and is off by default. Each file is under the smoke
project's runtime folder in `raw-streams/`, owner-only (0600), named
`<run>-<step>-<n>.raw.untrusted`, with a first line that is a JSON header
marking it untrusted. It holds response bytes only, is never read back by the
app, and is for the owner to read. A thinking-tag fix is made only after a file
confirms a leak.

## Log

One line per run: date, server, model, result, notes.

| Date | Server | Model | Result | Notes |
|------|--------|-------|--------|-------|
| 2026-12-01 | Ollama (127.0.0.1:11434) | qwen3.5:4b | pass | First run on story 3.26 (run 01a2300b-9db4): step, gate approved on the terminal, one `table_write` row with history; audit shows no egress beyond 127.0.0.1; no Keychain entry (9.10 not built). Before it, a stale run held at its gate made the next start queue as designed; approving it started the queued run, which succeeded. |
