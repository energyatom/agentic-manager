# CI on documents-only pull requests

A pull request whose changed files are all under `docs/` or `_bmad-output/` skips the
`macOS arm64 (just check)` job (PR #206). The `changes` job decides this with
`.github/docs_only.sh`, which diffs with `--no-renames` and runs macOS on any doubt.
The Linux jobs and `cargo xtask register` still run on every pull request.

The required check "macOS arm64 (just check)" is expected to report success when its
job is skipped by `if`. This page was added by a documents-only pull request to confirm
that: if the check waits, switch to the step-level skip pattern the coverage job uses.
