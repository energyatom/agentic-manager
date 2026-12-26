# Agentic Manager task runner. `just check` is the gate: fmt, clippy
# -D warnings, nextest and the offline repo checks (AD-4 dependency direction,
# every crate forbids unsafe, AD-23 vocabulary denylist, AD-32 runtime paths,
# AD-12 fixed hosts and the egress seam guard), am-store's doctests
# (the `compile_fail` proof that a write needs an Actor, story 1.6) and `agentic validate`
# over the valid fixture projects (story 1.4; story 3.3 adds hand-offs/) and
# templates/ (story 1.5). Story 3.24: `test` runs am-e2e's `golden_so_far`.
# Story 3.25: `register` checks docs/deferred-register.md (normal mode).
# Story 4.16: `sandbox` signs the extract helper and runs the self-test (macOS).
# DR-372: `hook-tests` runs the hook tests (.claude/hooks/test_*.py).
# DR-383: `gate-start`, first, and `gate-stamp`, last, stamp the tested tree
# for the ref gate.
# `just supply-chain` runs the licence, bans and sources policy (cargo-deny)
# and cargo-audit.

# Build output stays outside the synced project folder; share it across worktrees.
export CARGO_TARGET_DIR := env_var_or_default("CARGO_TARGET_DIR", env_var("HOME") + "/Library/Caches/agentic-manager/target")

default: check

# The story gate: format, lints, every offline test and the repo checks.
check: gate-start fmt-check clippy test doctest check-deps check-forbid denylist runtime-paths fixed-hosts seam-guard register validate sandbox hook-tests gen-types-check web-check gate-stamp

# Story 5.1 (AD-14): the generated TypeScript types match am-api (drift fails).
gen-types-check:
    cargo xtask gen-types --check

# Story 5.1: install the UI's packages exactly as the lock file says (no
# install scripts run).
web-install:
    PATH="/usr/local/bin:/opt/homebrew/bin:$PATH"; cd web && npm ci --ignore-scripts

# Story 5.1: build the UI into web/dist, which the binary embeds. Run it
# before building `agentic` for anything but tests.
web-build: web-install
    PATH="/usr/local/bin:/opt/homebrew/bin:$PATH"; cd web && npm run build

# Story 5.1: the UI's checks that need no browser: TypeScript, the vitest
# suites (token contrast included) and the npm licence check. Playwright runs
# in CI's web job (`just web-e2e` runs it by hand).
web-check: web-install
    PATH="/usr/local/bin:/opt/homebrew/bin:$PATH"; cd web && npm run typecheck && npm test && npm run licences

# Story 5.1: Playwright over the built UI and a real `agentic serve`
# (needs `just web-build`, `cargo build -p am-app --bin agentic` and the
# browsers installed with `npx playwright install`).
web-e2e:
    PATH="/usr/local/bin:/opt/homebrew/bin:$PATH"; cd web && npm run e2e

fmt-check:
    cargo fmt --all -- --check

fmt:
    cargo fmt --all

# Default members: every crate but am-desktop (built only in E11 and CI).
clippy:
    cargo clippy --all-targets -- -D warnings

test:
    cargo nextest run

# nextest runs no doctests; am-store's include the `compile_fail` proof that
# `Writer::exec` needs an Actor (AD-24, story 1.6) and that only a
# `HumanActor` resolves an Inbox item, never a `WriteCommand` (stories 3.3,
# 3.4); am-domain's, that nothing converts into or out of a TrustedInput
# (AD-10, story 3.3) and that an EngineResult has one constructor (story
# 3.6); am-engine's, that a StepPlan's write fields are read like any other
# (story 3.6). Story 3.22 removed the tripwires on a row-input type and slot.
doctest:
    cargo test --doc -p am-store -p am-domain -p am-engine

# AD-4: crate edges follow the Design Paradigm matrix (cargo metadata, offline);
# story 3.3 (AD-10): only am-engine calls TrustedInput's two constructors.
check-deps:
    cargo xtask check-deps

# Every crate inherits the workspace lints and forbids unsafe code.
check-forbid:
    cargo xtask check-forbid

# AD-23: no department vocabulary in crates/ or web/src.
denylist:
    cargo xtask denylist

# AD-32 (story 1.13): no Rust string literal under crates/ spells a runtime
# path (`.agentic` at its start or after `/`) outside am_domain::RuntimeLayout.
runtime-paths:
    cargo xtask runtime-paths

# AD-12 (story 2.2): every fixed host in shipped source (crates/*/src, tests
# left out) is on the scan's one named list, with its reason: no telemetry.
fixed-hosts:
    cargo xtask fixed-hosts

# Story 2.2, decision 7: shipped code never names am-net's test-only
# constructor NetEgress::with_seams; story 3.2: nor am-server's test-only
# fixture route (router_with_fixture, FixtureRoute); story 3.3: nor
# am-engine's tool seam (run_plan_with_tools).
seam-guard:
    cargo xtask seam-guard

# Story 3.25: docs/deferred-register.md against the ticket tree; every entry
# still marked (assumed) is a warning by id. The release mode (`--release
# --gate <epic>.<id>`) is run by the release gates, stories 4.13 and 11.8.
register:
    cargo xtask register

# AD-16, AD-33: `agentic validate --template` on every valid fixture project
# and every shipped template (the Blank department, the role templates and
# the sample company; each must exit 0; story 3.6: the sample and the
# rows-documents fixture with their one fan-out warning each; story 3.7: the
# costs fixture; story 3.9: the resume fixture; story 3.15: the cross-teams
# fixture; story 3.16: the review-gates fixture): reference files are checked against
# each folder's runtime-seed/, and a `project_id` is refused (story 1.13). The
# broken fixtures are asserted by the am-config and cli_validate tests instead.
validate:
    #!/usr/bin/env bash
    set -euo pipefail
    cargo build -q -p am-app --bin agentic
    for project in fixtures/projects/valid*/ fixtures/projects/anatomy/ fixtures/projects/one-step/ fixtures/projects/hand-offs/ fixtures/projects/prompt-parts/ fixtures/projects/rows-documents/ fixtures/projects/costs/ fixtures/projects/thinking-local/ fixtures/projects/smoke-local/ fixtures/projects/review-local/ fixtures/projects/resume/ fixtures/projects/cross-teams/ fixtures/projects/review-gates/ fixtures/projects/scheduled/ fixtures/projects/drop-folder/ fixtures/projects/import-outside/ templates/departments/*/ templates/roles/*/ templates/samples/*/; do
        "$CARGO_TARGET_DIR/debug/agentic" validate --template "$project"
    done

# Story 4.16 (AD-13, AD-47): on macOS, build `agentic` and its extract
# helper, sign the helper into the App Sandbox (`xtask sign-helpers`, ad
# hoc) and run the sandbox self-test against a scratch home, which must pass.
# The tests sign their own copies; this proves the build folder's helper.
# Elsewhere the App Sandbox is not supported yet and this says so.
sandbox:
    #!/usr/bin/env bash
    set -euo pipefail
    if [ "$(uname -s)" != "Darwin" ]; then
        echo "sandbox: skipped; the App Sandbox is macOS only (not supported on this platform yet)"
        exit 0
    fi
    cargo build -q -p am-app --bin agentic --bin agentic-extract
    cargo xtask sign-helpers
    home="$(mktemp -d)"
    trap 'rm -rf "$home"' EXIT
    HOME="$home" "$CARGO_TARGET_DIR/debug/agentic" doctor --sandbox

# DR-372 (owner, 2026-12-16): the tests of the Claude Code and git hooks
# (.claude/hooks/test_*.py; python3 and git only, never cargo), in the gate
# and in both CI jobs. An agent cannot run edited hook tests itself (the
# commit hook refuses an edited script that names git and commit), so they
# run here. Each test makes scratch repos with git, so git's own variables
# (a hook's GIT_DIR, GIT_INDEX_FILE, ...) are dropped first. No python3 fails.
# Owner decision 2 (2026-12-17): python3 is /usr/bin/python3 and the tests
# (and the git and python3 they start) run with the system dirs as PATH.
hook-tests:
    #!/usr/bin/env bash
    set -euo pipefail
    export PATH=/usr/bin:/bin:/usr/sbin:/sbin
    if [ ! -x /usr/bin/python3 ]; then
        echo "hook-tests: /usr/bin/python3 is missing, so the hook tests cannot run" >&2
        exit 1
    fi
    for v in $(env | sed -n -E 's/^(GIT_[A-Za-z0-9_]*)=.*/\1/p'); do
        unset "$v"
    done
    for t in .claude/hooks/test_*.py; do
        echo "hook-tests: $t"
        /usr/bin/python3 -I "$t"
    done

# DR-383: the gate's first and last steps, for git's reference-transaction
# hook (.githooks/reference-transaction). `gate-start` records the tree about
# to be tested (the working tree, as `git add -A` would stage it);
# `gate-stamp`, after every other check is green, stamps it for this branch,
# tip and `git commit` process if it is unchanged, so that commit may put it
# on the branch (single use, 10 minutes). Outside a plain git commit's own
# pre-commit (CI, a run by hand) both write nothing. Both run main's
# committed gate, with /usr/bin/python3 and the system dirs as PATH (owner
# decision 2, 2026-12-17). Review of 2834cc9: the gate is the pinned main's
# (.git/am-ref-gate/main, as the hook loads it); with no pin (or a pin without
# the gate) local main's while local main is on origin/main, refused while it
# is off it, else origin/main's, else (no local main or no gate anywhere yet,
# as in CI) the worktree's. DEVELOPER_DIR, SDKROOT and TOOLCHAINS, which steer
# the xcode-select shims, are dropped. The two recipes are the same but for
# their last word.
gate-start:
    #!/bin/sh
    set -eu
    PATH=/usr/bin:/bin:/usr/sbin:/sbin
    export PATH
    unset DEVELOPER_DIR SDKROOT TOOLCHAINS
    rel=.claude/hooks/ref_gate.py
    has() { /usr/bin/git cat-file -e "$1:$rel" 2>/dev/null; }
    common=$(/usr/bin/git rev-parse --path-format=absolute --git-common-dir)
    pin=$(/bin/cat "$common/am-ref-gate/main" 2>/dev/null || true)
    if [ -n "$pin" ] && has "$pin"; then
        base=$pin
    elif /usr/bin/git rev-parse -q --verify "refs/heads/main^{commit}" >/dev/null; then
        if /usr/bin/git rev-parse -q --verify "refs/remotes/origin/main^{commit}" >/dev/null &&
            ! /usr/bin/git merge-base --is-ancestor refs/heads/main refs/remotes/origin/main; then
            echo "gate-start: local main is off origin/main and there is no pin (am-ref-gate/main), so the gate's step is refused (DR-383)" >&2
            exit 1
        fi
        if has refs/heads/main; then base=refs/heads/main; elif has refs/remotes/origin/main; then base=refs/remotes/origin/main; else base=""; fi
    elif has refs/remotes/origin/main; then
        base=refs/remotes/origin/main
    else
        base=""
    fi
    if [ -n "$base" ]; then code=$(/usr/bin/git cat-file blob "$base:$rel"); else code=$(/bin/cat "$rel"); fi
    exec /usr/bin/python3 -I -c "$code" start

gate-stamp:
    #!/bin/sh
    set -eu
    PATH=/usr/bin:/bin:/usr/sbin:/sbin
    export PATH
    unset DEVELOPER_DIR SDKROOT TOOLCHAINS
    rel=.claude/hooks/ref_gate.py
    has() { /usr/bin/git cat-file -e "$1:$rel" 2>/dev/null; }
    common=$(/usr/bin/git rev-parse --path-format=absolute --git-common-dir)
    pin=$(/bin/cat "$common/am-ref-gate/main" 2>/dev/null || true)
    if [ -n "$pin" ] && has "$pin"; then
        base=$pin
    elif /usr/bin/git rev-parse -q --verify "refs/heads/main^{commit}" >/dev/null; then
        if /usr/bin/git rev-parse -q --verify "refs/remotes/origin/main^{commit}" >/dev/null &&
            ! /usr/bin/git merge-base --is-ancestor refs/heads/main refs/remotes/origin/main; then
            echo "gate-stamp: local main is off origin/main and there is no pin (am-ref-gate/main), so the gate's step is refused (DR-383)" >&2
            exit 1
        fi
        if has refs/heads/main; then base=refs/heads/main; elif has refs/remotes/origin/main; then base=refs/remotes/origin/main; else base=""; fi
    elif has refs/remotes/origin/main; then
        base=refs/remotes/origin/main
    else
        base=""
    fi
    if [ -n "$base" ]; then code=$(/usr/bin/git cat-file blob "$base:$rel"); else code=$(/bin/cat "$rel"); fi
    exec /usr/bin/python3 -I -c "$code" stamp

# Sign the built extract helper into the App Sandbox (macOS, ad hoc).
sign-helpers:
    cargo xtask sign-helpers

# AD-3 licence allow-list plus bans and sources on both graphs (macOS: whole
# workspace; Linux: without am-desktop), then cargo-audit (fetches the advisory
# database; vulnerabilities fail, unmaintained warnings do not). Story 4.6:
# the same licence, bans, sources and audit checks over fuzz/, its own crate
# outside the workspace with its own Cargo.lock. Last, xtask's
# cargo-deny tests (the GPL probe), ignored in `just check`.
supply-chain:
    cargo deny --locked --target aarch64-apple-darwin --workspace check --hide-inclusion-graph licenses bans sources
    cargo deny --locked --target x86_64-unknown-linux-gnu --workspace --exclude am-desktop check --hide-inclusion-graph licenses bans sources
    cargo audit
    cargo deny --config deny.toml --manifest-path fuzz/Cargo.toml --locked --target aarch64-apple-darwin check --hide-inclusion-graph licenses bans sources
    cargo deny --config deny.toml --manifest-path fuzz/Cargo.toml --locked --target x86_64-unknown-linux-gnu check --hide-inclusion-graph licenses bans sources
    cargo audit --file fuzz/Cargo.lock
    cargo nextest run -p xtask --run-ignored only

# Enable the tracked git hooks (.githooks/pre-commit runs `just check`) in this
# clone. Since the owner's 2026-12-13 rule this pre-commit hook is the only
# gate: the Claude Code hook never builds, and refuses an agent's commit when
# core.hooksPath does not resolve to this repository's .githooks.
install-hooks:
    git config core.hooksPath .githooks

# Story 3.26: the weekly local smoke test, run by the owner in a real terminal
# against Ollama or LM Studio on this Mac (a tool-capable model, qwen3.5:4b by
# default); never run by `check` or in CI. It builds `agentic`, makes or reuses
# the smoke project outside the repository, runs the fixture workflow and asks
# the gate on this terminal. Checklist: the run succeeded, its output was
# schema-valid after at most one repair, one table_write row with history, the
# Keychain gained no entry, the audit shows egress only to 127.0.0.1. Then
# append a dated line to docs/smoke-log.md. See that file for the rest.
smoke-local:
    cargo build -q -p am-app --bin agentic --bin agentic-extract
    if [ "$(uname -s)" = "Darwin" ]; then cargo xtask sign-helpers; fi
    "$CARGO_TARGET_DIR/debug/agentic" smoke-local

# Story 3.13: the golden run alone: the sample's real F1 on FakeLlm, its
# snapshot and its three variants (`just check` runs it too, with every test).
# Story 4.13: and the sample's whole weekly chain into F1, with its loop.
golden:
    cargo nextest run -p am-e2e --test golden_so_far --test golden_chain

# Story 3.13: the owner's golden run of the sample's F1 on a real local model
# (Ollama, qwen3.5:4b by default), in a scratch copy of the sample made
# outside the repository; the sample is never edited. Run by the owner in a
# real terminal; never by `check` or in CI. See
# docs/3.13-golden-local-checklist.md for its variables and checklist.
# Story 4.21: the scratch copy's table is seeded with the labelled test rows
# of fixtures/golden-local/rows.json (tainted, Import), never the sample.
# Story 4.13: the run leaves the owner-only record of this commit that the
# release gate below reads.
golden-local:
    cargo build -q -p am-app --bin agentic --bin agentic-extract
    if [ "$(uname -s)" = "Darwin" ]; then cargo xtask sign-helpers; fi
    "$CARGO_TARGET_DIR/debug/agentic" golden-local templates/samples/company-a f1 --seed-rows fixtures/golden-local/rows.json --record

# Story 4.13 (AD-33): whether HEAD may be tagged v0.1.0, run by the owner. It
# runs the gate, every trust and engine test file by directory and the
# register's release mode, and reads the record of the owner's own run on a
# real model; it takes no option. See docs/owner-checks/4-13-v0-1-release.md.
release-check:
    cargo xtask release-check

# Story 3.13 (DR-112): line coverage of the tests, the gate CI's Linux job
# applies (80% of the lines of am-engine and am-store). Needs cargo-llvm-cov
# 0.9.2 and the llvm-tools-preview component; not part of `check`.
coverage:
    cargo llvm-cov nextest --workspace --exclude am-desktop --ignore-filename-regex '(crates/am-(api|app|config|connectors|desktop|domain|e2e|extract|glob|mcp|net|providers|render|secrets|server|services|testkit|tools)/|xtask/|/tests/)' --fail-under-lines 80

# Story 2.5 (owner Q5, AD-17): the canary leak scan over real folders, never
# run by `check`. The value comes only through stdin, for example
# `security find-generic-password -s agentic-manager -a anthropic -w | just
# leak-scan --needle-stdin <folders...>`, or `just leak-scan --patterns-only
# <folders...>` for key shapes alone. Both also find masked key fragments
# (`sk-ab****yz`; story 4.49), counted apart. It only reads, and prints paths
# (relative to ~), offsets and forms, never a value. Exit 0 clean, 1 on a
# finding, 2 on bad usage.
[positional-arguments]
leak-scan *ARGS:
    cargo run -q -p am-testkit --bin leak-scan -- "$@"

# The spike's offline criteria tests (C1-C7).
spike:
    cargo nextest run -p am-e2e spike

# Live spike runs on this Mac (Anthropic key in the Keychain, LM Studio,
# Node.js, AM_SPIKE_DOCS_DIR); each test skips, in words, when its input is absent.
spike-live:
    AM_LIVE=1 cargo nextest run -p am-e2e spike --run-ignored only --no-capture

build:
    cargo build

# The desktop shell (CI and E11 only): lint it and build the ad-hoc-signed .app.
desktop:
    cargo clippy -p am-desktop --all-targets -- -D warnings
    cd crates/am-desktop && npx -y @tauri-apps/cli@2.12.5 build --debug --bundles app
