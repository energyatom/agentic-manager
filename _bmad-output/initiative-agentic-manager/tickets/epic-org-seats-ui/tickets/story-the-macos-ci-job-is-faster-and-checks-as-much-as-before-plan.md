---
title: 'The macOS CI job is faster, and checks as much as before'
type: chore
ticket: 39
created: '2026-12-29'
status: built
baseline_revision: '069b729b0e116ea39f7c0984e27b6b933670561c'
route: oneshot
route_source: auto
risk: medium
review: quick
review_source: pinned
lenses_ran: [quick]
review_loop_iteration: 0
followup_review_recommended: false
context:
  - '{project-root}/AGENTS.md'
warnings: []
deferred: []
source_seal: a678ca85fff6884e80eb1003df7963bd7c8ec03de834279e3577baaad3b45b0f
---

<intent-contract>

## Intent

**Problem:** Every code pull request waits 45 to 54 minutes for the required job `macOS arm64 (just check)` (DR-481).

**Approach:** Measure where the time goes, then fix the largest cost that `.github/` can fix, one change at a time, each with its own measured run. No check or test is dropped, skipped, retried into green or moved; required job names stay; `just check` stays the command. The justfile, the hooks, the manifests, the actions and the runner are the owner's: what needs them is a proposal in the pull request.

</intent-contract>

## Implementation Notes

Oneshot: about 25 lines of workflow and config, plus one test file; no file under any `src/`.

### Measured before

Four green runs, from `gh run view` and the job logs (sums of the four hook-test files are by hand from the log lines).

| Run | Whole job | Cache restored | `just check` | clippy | test build | test run | hook tests |
|---|---|---|---|---|---|---|---|
| 52261708665 (PR, attempt 2) | 45 min 01 s | older key | 2475 s | 69 s | 458 s | 1219 s (5337 tests) | 585 s |
| 52310395222 (main) | 48 min 34 s | older key | 2697 s | 104 s | 667 s | 1258 s (5337) | 495 s |
| 52320389547 (PR, attempt 2) | 44 min 30 s | older key | 2470 s | 95 s | 652 s | 1134 s (5365) | 455 s |
| 52336889192 (main) | 45 min 08 s | older key | 2510 s | 112 s | 635 s | 1131 s (5365) | 507 s |

Around `just check` each run spends about 3 to 4 minutes: cache restore 27 to 36 s, cache save 37 to 51 s, desktop lint 30 to 61 s, the rest small. The macOS cache is 1.1 to 1.3 GB.

What that shows:

- **The cache works.** "full match: false" comes from a changed manifest or lock file, which gives a new key; the older cache is restored and only the changed dependencies are rebuilt. In run 52336889192 the workspace's own crates take nearly all of the test build. No eviction of a macOS cache was seen in these runs, but the 14 caches took 10.56 GB on 2026-12-29 and GitHub's usual limit is 10 GB, so evictions are to be expected.
- **The largest single cost is running the tests** (42 to 45% of the job). In the store's tests it is processor time: two am-store test files (77 tests, 3 at once) on this Mac used 108 s of user time in a 128 s run. The dev profile compiles every dependency at `opt-level = 0`, and SQLite is one of them. With SQLite alone optimised, the same 77 tests used 46 s of user time. The Mac was busy with other work, so the wall times are not used as evidence. That the other 5288 tests gain in the same way is a guess, which the CI runs settle.

### Decisions

- **Change 1: optimise the dependencies in the macOS job (`opt-level = 2`).** Cargo has no environment variable for a per-package profile, and `Cargo.toml` is the owner's, so the job appends `.github/ci-cargo.toml` to the runner's own cargo config before cargo runs. It covers every crate that is not a workspace member, macros and build scripts included. Our crates keep the dev profile, debug assertions and overflow checks stay on everywhere, and the `opt-level = 3` lines for `pdf_oxide` and `zlib-rs` stand, because a named package wins over `"*"`. The product ships with optimised dependencies, so the tests move closer to it.
- **The file's hash is in the cache key.** An exact key match is never saved again, so with the old key main would keep a cache of unoptimised dependencies and rebuild them until a manifest or the lock file next changed. The price: the first run on a new key (this pull request's first, main's first after the merge, and the first after any edit of the file) starts with no cache. Cold and warm runs are therefore reported apart.
- **One test relies on slowness, and still works.** `an_oversized_patch_is_refused_before_it_is_merged` (am-store) sees a wrong merge by its 2 s bound. The same 50,000 merges take 32 s in this Mac's own optimised `sqlite3`, so the bound still catches it.
- **A local gate differs from CI in this one setting.** The same two lines in `Cargo.toml` would speed up the local gate too; that is a proposal to the owner.

### Refused by a hook

- `check-before-commit.sh` refused a `perl` one-liner that summed test times from downloaded logs. The manager said no to any other tool for it, so timings are read with plain `grep`.
- `check-cargo-target.sh` refused `cargo nextest run --config 'profile.dev.package."*".opt-level=2'`. It was not tried another way; the whole-dependency setting is measured on CI only.

### Red run

Before any change to the workflow. `CARGO_TARGET_DIR=~/cargo-target/s539 cargo nextest run -p xtask --test ci_macos_speed --no-fail-fast`:

```
        PASS [   0.169s] (1/3) xtask::ci_macos_speed the_macos_job_still_runs_every_check
        FAIL [   0.171s] (2/3) xtask::ci_macos_speed the_macos_job_lays_the_profile_first_and_keys_its_cache_by_it
    the macOS job has no `cat .github/ci-cargo.toml >>`
        FAIL [   0.179s] (3/3) xtask::ci_macos_speed the_ci_profile_optimises_the_dependencies_and_sets_nothing_else
    .github/ci-cargo.toml: No such file or directory (os error 2)
     Summary [   0.188s] 3 tests run: 1 passed, 2 failed, 0 skipped
```

The one that passes holds the job's list of checks, which must not change.

### Red run, change 2 (only main saves the Rust caches)

Before the workflow changed again. Same command:

```
        FAIL [   0.009s] (4/5) xtask::ci_macos_speed only_main_saves_the_rust_caches
    a cache step that saves on pull requests: ["- uses: Swatinem/rust-cache@d1527c8f67ef9af357290475d4af4b0fab8f12e0 # v2.9.3", "with:", "cache-on-failure: true", "key: ${{ hashFiles('.github/ci-cargo.toml') }}"]
        FAIL [   0.009s] (5/5) xtask::ci_macos_speed the_macos_job_lays_the_profile_first_and_keys_its_cache_by_it
     Summary [   0.012s] 5 tests run: 3 passed, 2 failed, 0 skipped
```

**Taken out again before it was committed (review round 2), and left as a proposal.** The case for it: the 14 caches take 10.56 GB, 4.46 GB of it copies saved by pull requests 325 and 329, against GitHub's usual limit of 10 GB. The case against it is stronger today. No cache has been evicted: all 14 were still listed at 19:50 UTC on 2026-12-28. And without its own copies a pull request that changes `Cargo.lock` or a manifest rebuilds on every push, every pull request starts cold after the merge until a macOS run on main finishes (two recent ones, 52303749482 and 52347874461, were cancelled for want of a runner), and coverage starts from a stale cache whenever main skipped that job. The saving would be the save step, 37 to 51 s, and only on runs without an exact match. Its test went out with it.

### Red run, the runner has no `~/.cargo` yet

The first CI run (52372043079) failed in the new step after 21 s: `/Users/runner/.cargo/config.toml: No such file or directory`. The step now makes the folder first. The test before that fix, same command:

```
        FAIL [   0.008s] (4/4) xtask::ci_macos_speed the_macos_job_lays_the_profile_first_and_keys_its_cache_by_it
    assertion `left == right` failed: only the profile is written to cargo's config, in a folder that exists
     Summary [   0.011s] 4 tests run: 3 passed, 1 failed, 0 skipped
```

## Plan Change Log

## Review Triage Log

### 2026-12-29 — Review pass (round 1)
- verdicts: 12 findings — high 0, medium 1, low 11, false 0, maybe-false 0
- findings:
  - `[low]` `[patch]` the first run on a new key is cold and the plan did not say so — recorded under Decisions; cold and warm runs are reported apart.
  - `[low]` `[patch]` the plan did not mention that the caches are at the 10 GB limit — recorded with the measured size.
  - `[low]` `[patch]` "rebuild on every run" was too strong — reworded in the plan and the test's comment.
  - `[low]` `[patch]` the test file's header said most of the job's time was unoptimised dependencies — the test run is 42 to 45%; reworded.
  - `[low]` `[patch]` `ci-cargo.toml` claimed the same of all tests from 77 of them — reworded to the store's tests; the rest is named a guess.
  - `[low]` `[patch]` `"*"` also covers macros and build scripts — said in both places.
  - `[low]` `[reject]` "45 to 54 minutes" is not in DR-481's row on main — the 54 is run 52320364059 (53 min 50 s), in the ticket and in the row on Sofia's branch.
  - `[medium]` `[patch]` the check list left out two of the job's checks and the upload's paths — all are held now.
  - `[low]` `[patch]` other ways to swallow a failure, and the workflow's own variables, were not held — `||`, `set +e`, `; true`, `CARGO_PROFILE` are refused and the variables are a fixed list.
  - `[low]` `[patch]` a second write to cargo's config would pass — only one is allowed.
  - `[low]` `[patch]` the key was not tied to the cache step — the whole step is compared.
  - `[low]` `[patch]` nothing shows that the setting took effect — the CI runs' timings show it; reported in the pull request.

### 2026-12-29 — Review pass (round 2)
- verdicts: 11 findings — high 0, medium 3, low 8, false 0, maybe-false 0
- findings:
  - `[medium]` `[patch]` with change 2, a pull request that changes the macOS key is cold on every push — change 2 taken out.
  - `[medium]` `[patch]` with change 2, every pull request is cold after the merge until main's macOS job finishes, and that job is often cancelled — change 2 taken out.
  - `[medium]` `[patch]` with change 2, coverage pull requests rebuild from main's stale cache — change 2 taken out.
  - `[low]` `[patch]` the save step is saved only without an exact match — said in the proposal.
  - `[low]` `[patch]` not every code pull request adds copies, and docs ones can — the proposal names the measured copies.
  - `[low]` `[patch]` "past GitHub's 10 GB" was stated as fact in two comments — both are gone.
  - `[low]` `[reject]` "the store's tests" generalises from two files — true of those two; the CI timings are the evidence that counts.
  - `[low]` `[patch]` a job or step variable such as RUSTFLAGS was not refused — `env:`, `GITHUB_ENV` and `export` are.
  - `[low]` `[patch]` more ways to swallow a failure — `set +`, `; :`, `exit 0`, `shell:` and a workflow `defaults:` are refused.
  - `[low]` `[patch]` a write to `~/.cargo/config` was not counted — every line that names `.cargo` is.
  - `[low]` `[reject]` the change 2 test read only `ci.yml` — the test is gone.

## Verification

**Commands:**
- `cargo nextest run -p xtask` -- expected: every test that reads `ci.yml` passes, the older ones unchanged
- `just check` (the commit gate) -- expected: green
- at least three green macOS runs after the change -- expected: a shorter job with no fewer tests than main

## Auto Run Result

- **Change:** the macOS CI job compiles its dependencies at `opt-level = 2`; the profile's hash is in its cache key.
- **Files:** `.github/ci-cargo.toml` (the profile), `.github/workflows/ci.yml` (one step, one cache key), `xtask/tests/ci_macos_speed.rs` (four tests).
- **Review:** two rounds; 20 of 23 findings fixed, 3 rejected with their reason above, none deferred. No follow-up review is recommended.
- **Verification:** the commit gate, and the pull request's CI runs. The times after the change are in the pull request (333), because they exist only once this commit has run there.
- **Residual risk:** the gain on CI is not proven by anything in this file. A slower or equal result means the change is taken out.

## Finishes

- finished 2026-12-28T19:58:58Z, source a678ca85fff6
