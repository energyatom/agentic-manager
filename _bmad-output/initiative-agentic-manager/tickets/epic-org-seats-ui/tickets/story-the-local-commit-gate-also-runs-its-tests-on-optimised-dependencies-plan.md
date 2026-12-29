---
title: 'The local commit gate also runs its tests on optimised dependencies'
type: chore
ticket: 41
created: '2026-12-29'
status: built
baseline_revision: '542d142'
route: oneshot
route_source: auto
risk: medium
review: quick
review_source: pinned
context:
  - '{project-root}/AGENTS.md'
warnings: []
deferred: []
source_seal: 407972c4bfef093dbac1298d38101f1889f9e42cf10ebba77f9f3e8cc968203d
---

<intent-contract>

## Intent

**Problem:** Story 5.39 (PR 333) compiles the dependencies at `opt-level = 2` in the macOS CI job only, through `.github/ci-cargo.toml` appended to the runner's cargo config. Its test run took 15 min 20 s against 18 min 51 s to 20 min 58 s before. The local commit gate does not get that gain, and the setting would stand in two places if it were copied.

**Approach:** Put the same two lines in the workspace `Cargo.toml` (profile lines only) and take out `.github/ci-cargo.toml`, its `ci.yml` step and the cache key that story 39 added. Story 39's test holds the setting in `Cargo.toml` instead. Measure the Linux jobs too and report the numbers.

</intent-contract>

## Implementation Notes

- `Cargo.toml`: one block, `[profile.dev.package."*"]` with `opt-level = 2`, next to the existing `pdf_oxide` and `zlib-rs` blocks (`opt-level = 3`, a named package wins over `"*"`). No line under `[workspace.dependencies]`, no version, no feature, no `Cargo.lock` change. Our crates keep the dev profile; debug assertions and overflow checks stay on; release builds do not change. `fuzz/` is its own workspace and is not touched.
- `.github/ci-cargo.toml` is deleted. In `ci.yml` only the step "Optimise the dependencies" and the `key:` line of the macOS cache step go.
- **The macOS cache still gets a new key when the profile changes.** `Swatinem/rust-cache` already builds its key from the manifests (`Cargo.toml` files), `Cargo.lock`, the toolchain and cargo's config files, so an edit of the profile in the workspace `Cargo.toml` changes the key. The extra `hashFiles('.github/ci-cargo.toml')` is no longer needed and goes. The first run on the new key starts cold; that is reported apart.
- `xtask/tests/ci_macos_speed.rs`: the two tests that held `ci-cargo.toml` and the step are replaced by tests that read the workspace `Cargo.toml` (the `"*"` block holds `opt-level = 2` and nothing else; `pdf_oxide` and `zlib-rs` stay at 3), that `.github/ci-cargo.toml` is gone, and that the macOS job writes nothing to cargo's config and has a plain cache step. The check-list and variables tests stay.
- Not touched: the justfile, hooks, any gate file, any dependency line, `Cargo.lock`, any action or pinned SHA, runners.

### Measured before (Linux jobs, no change to them yet; from `gh run view`)

| Run | Linux portability | its test run | Linux coverage | its test run | cache |
|---|---|---|---|---|---|
| 52476684383 (main) | 25 min 36 s | 841 s (5343 tests) | 36 min 21 s | 1363 s (5343) | portability full match, 740 MB; coverage restored from an older key, 661 MB |
| 52482035181 (main) | 33 min 31 s | not read | skipped (7 s) | | |
| 52336889192 (main) | 38 min 44 s | not read | skipped (9 s) | | |

The Linux jobs run `df -h /` once, after freeing space: 111 GB free of 145 GB in run 52476684383. No step prints the disk after the build, and this story may not add one (`ci.yml` edits are limited to taking out story 39's step), so the effect on disk is read from the cache size, the `No space left` lines and the job's result. One run is a sample; the numbers after are in the pull request.

### Red run

Before any change to `Cargo.toml`, the workflow or the old file. `CARGO_TARGET_DIR=~/cargo-target/s541 cargo nextest run -p xtask --test ci_macos_speed --no-fail-fast`:

```
        FAIL [   0.012s] (1/4) xtask::ci_macos_speed the_setting_is_not_laid_over_cargo_s_config_by_the_macos_job
    assertion failed: !root.join(".github/ci-cargo.toml").exists()
        FAIL [   0.016s] (2/4) xtask::ci_macos_speed the_workspace_profile_optimises_the_dependencies_and_sets_nothing_else
    Cargo.toml has no [profile.dev.package."*"]
        PASS [   0.018s] (3/4) xtask::ci_macos_speed the_workflows_own_variables_change_no_check
        PASS [   0.021s] (4/4) xtask::ci_macos_speed the_macos_job_still_runs_every_check
     Summary [0.023s] 4 tests run: 2 passed, 2 failed, 0 skipped
```

## Plan Change Log

## Review Triage Log

### 2026-12-29 — Review pass (round 1, read-only subagent)
- verdicts: 4 findings — high 0, medium 1, low 3
- `[medium]` `[defer]` the setting now reaches the Linux jobs and `cargo llvm-cov nextest`, so build time and target size may grow: this is the story's purpose and is measured in the pull request from the CI runs; a worse result stops for the manager.
- `[low]` `[reject]` `profile()` needs a bare `[table]` header line — a different header fails loudly, never passes wrongly.
- `[low]` `[reject]` nothing pins `[profile.release]` — release is not changed by this story.
- `[low]` `[reject]` the test no longer orders a step before `cargo fetch` — there is no step now.
- Not checked by the reviewer: the rust-cache key claim (about 85% sure); the first CI run shows it ("full match: false" on a changed `Cargo.toml`).

## Verification

**Commands:**
- `cargo nextest run -p xtask --test ci_macos_speed` -- expected: green
- `just check` (the commit gate) -- expected: green
- the pull request's CI runs: macOS, Linux jobs (portability, coverage) before and after, with disk and time

## Finishes
- finished 2026-12-29T09:36:49Z, source 407972c4bfef
