---
title: 'The yanked serde and pin-project-lite versions are replaced (story 5.40)'
type: chore
ticket: '40'
created: '2026-12-29'
status: built
baseline_revision: '900781273fec943e34f9b6fe2309933d5a29f6fb'
route: oneshot
route_source: auto
risk: medium
review: quick
review_source: pinned
lenses_ran: [quick]
review_loop_iteration: 0
followup_review_recommended: false
context: []
warnings: []
deferred: []
source_seal: 813a03ee3ffcad27fbf5be0e5522b7bb3591ba6526b83a39a45c98d73036208c
---

<intent-contract>

## Intent

**Problem:** `Cargo.lock` and `fuzz/Cargo.lock` hold versions yanked from crates.io: pin-project-lite 0.2.18, and serde, serde_core and serde_derive 1.0.229.

**Approach:** Move those four crates to 0.2.19 and 1.0.230 in both lock files, and the serde version number in the workspace `Cargo.toml` to `=1.0.230`. No other crate moves and no other manifest line changes. field-offset moves only if its replacement is a plain patch.

</intent-contract>

## Implementation Notes

Oneshot: version numbers in two lock files and one manifest line, plus one test.

### Owner answers (2026-12-29, relayed by the manager)

The plan was first stopped as `blocked`, because pin-project-lite 0.2.19 has new `unsafe` and a behaviour change. Reopened (`in-progress`) on these answers:

1. pin-project-lite 0.2.19 is accepted: it is a soundness fix and our crates do not use the macro.
2. field-offset 0.3.6: bump only if the replacement is a plain patch, otherwise leave it and report. chrono is only registered (DR-516, a row Sofia adds; it is not on this branch).
3. The serde half is in this pull request, with the one version number in `Cargo.toml`, and `fuzz/Cargo.lock` is bumped too.

### pin-project-lite 0.2.18 to 0.2.19: accepted by the owner

Yanked by the maintainer (taiki-e) on 2026-12-02, two minutes after 0.2.19 was published. crates.io holds no yank message; the changelog says "yanked due to a bug fixed in 0.2.19". The main bug: the macro accepted `project_replace` together with `PinnedDrop`, which can break Rust's pinning drop guarantee.

Read: the upstream git diff between the commits crates.io records for the two releases (1c2b2512 to 0b63b659). Those are the commits the release runs started from; the archives name the version-bump commits after them (281af7d8 and 84b4841c). Same licence, same trusted publisher, no `build.rs`, no proc-macro, no runtime dependency, no network, file or process access. New `unsafe`: empty marker impls of a hidden trait. Four macro forms that compiled before are now compile errors. By a single-line text search, the dependencies found using the tightened forms (rmcp, tokio, tracing, futures-util, hyper-util) use none of the rejected ones.

### serde 1.0.229 to 1.0.230: a plain patch

Yanked by the maintainer (dtolnay) on 2026-12-08, 26 minutes after 1.0.230 was published. No yank message, and the release notes do not say why. The likely reason, given by a user in serde issue 3141 and not confirmed by the maintainer there, is issue 3088, "Version-locked crates break the fallback resolver": serde and serde_core declared Rust 1.56 while serde_derive declared 1.71. 1.0.230 sets all three to 1.71.

Read: the upstream git diff v1.0.229 to v1.0.230. It removes support code for compilers older than 1.71, rewrites some format strings, and stops `serde_derive` from putting `#[automatically_derived]` on the inherent impls of remote derives (our code has none). The two existing `build.rs` files lose checks for old compilers and rewrite one `match` as `let ... else`; they do nothing new. The nightly-only `never_type` feature line goes too; no manifest here turns on serde's `unstable` feature. No new dependency, `build.rs`, proc-macro crate, `unsafe`, or network, file or process access. Same licence and publisher.

### field-offset 0.3.6: left as it is

Not a plain patch, so not bumped. 0.3.8 is the only release after it that is not yanked. Its commit message gives the fault: since 0.3.2 safe code could store a reference that outlives what it points to. The fix makes code that relied on the old conversions stop compiling. Between 0.3.6 and 0.3.8, `apply` also came to panic on a misaligned field, `unapply_ptr` wraps where debug builds panicked, and the crate now declares Rust 1.87. Read: commit messages and the diff of its pull request 32, not the whole difference. It is only in `Cargo.lock`, not in the fuzz one.

### What the reading did not cover

The reviewer compared the old and new published sources of the four bumped crates, unpacked in the cargo registry cache, with the upstream diffs: `src/` and `build.rs` match, and the rest is packaging. Not covered: the published archives of field-offset, and anything in the four crates that did not change between the two versions.

### Audit before the change

`cargo audit --file <lock>`, exit 0 on both. `Cargo.lock`, the yanked part of the output:

```text
Crate:     field-offset
Version:   0.3.6
Warning:   yanked

Crate:     pin-project-lite
Version:   0.2.18
Warning:   yanked

Crate:     serde
Version:   1.0.229
Warning:   yanked

Crate:     serde_core
Version:   1.0.229
Warning:   yanked

Crate:     serde_derive
Version:   1.0.229
Warning:   yanked

warning: 9 allowed warnings found
```

`fuzz/Cargo.lock` names the same crates without field-offset, "5 allowed warnings found". The other warnings, unchanged by this story: chrono 0.4.45, proc-macro-error 1.0.4 and ttf-parser 0.25.1 (unmaintained), glib 0.18.5 (unsound).

### Red run

Before any lock file or `Cargo.toml` changed: `cargo nextest run -p xtask --test supply_chain`, exit 100.

```text
    Starting 3 tests across 1 binary (2 tests skipped)
        PASS [   0.008s] (1/3) xtask::supply_chain deny_toml_allows_the_ten_licences_and_only_the_notify_cc0_exception
        PASS [   0.011s] (2/3) xtask::supply_chain notify_licence_exception_is_pinned_at_8_2_2_and_recorded
        FAIL [   0.010s] (3/3) xtask::supply_chain lock_files_do_not_hold_the_yanked_versions_story_5_40_replaced
    thread 'lock_files_do_not_hold_the_yanked_versions_story_5_40_replaced' (47949583) panicked at xtask/tests/supply_chain.rs:165:5:
    yanked versions: ["Cargo.lock: pin-project-lite 0.2.18", "Cargo.lock: serde 1.0.229", "Cargo.lock: serde_core 1.0.229", "Cargo.lock: serde_derive 1.0.229", "fuzz/Cargo.lock: pin-project-lite 0.2.18", "fuzz/Cargo.lock: serde 1.0.229", "fuzz/Cargo.lock: serde_core 1.0.229", "fuzz/Cargo.lock: serde_derive 1.0.229"]
     Summary [   0.012s] 3 tests run: 2 passed, 1 failed, 2 skipped
```

### The change

`cargo update -p pin-project-lite --precise 0.2.19`, then the `Cargo.toml` line, then `cargo update -p serde --precise 1.0.230`, each `cargo update` run once per lock file with `--manifest-path`. Cargo moved serde_core and serde_derive with serde. In each lock file four crates changed, version and checksum only; none was added or removed. The checksums of 0.2.19 and 1.0.230 equal those the crates.io API gives.

### Green run and supply-chain checks

- `cargo nextest run -p xtask --test supply_chain --run-ignored all`: 5 passed, among them the two cargo-deny tests that `just check` skips.
- `cargo audit` on `Cargo.lock`: exit 0, "5 allowed warnings found" (chrono, proc-macro-error, ttf-parser, glib, field-offset). On `fuzz/Cargo.lock`: exit 0, "1 allowed warning found" (ttf-parser). None is new.
- The four cargo-deny runs of `just supply-chain`: "bans ok, licenses ok, sources ok" each. They were run one by one with `--manifest-path`, not through the recipe.

## Review Triage Log

### 2026-12-29 — Review pass

- verdicts: 8 findings — high 0, medium 0, low 8, false 0, maybe-false 0
- findings:
  - `[low]` `[reject]` DR-497 is not updated — true, but the register is Sofia's file and the manager's order keeps it out of this change; the pull request says the row is still to be updated.
  - `[low]` `[reject]` DR-516 is not on this branch — a plan edit; the plan now says so.
  - `[low]` `[reject]` the pin-project-lite commits read are not the ones in the archives — a plan edit; both pairs are now named.
  - `[low]` `[reject]` "only lose lines" is not exact for serde's `build.rs` — a plan edit; reworded.
  - `[low]` `[reject]` the serde summary leaves out the `never_type` line — a plan edit; added.
  - `[low]` `[reject]` the "not covered" section was out of date — a plan edit; the reviewer's comparison is now recorded.
  - `[low]` `[patch]` the new test's message for a missing crate said the opposite of what happened — reworded.
  - `[low]` `[patch]` the test's comment made `cargo audit` sound like a gate, but a yank is only a warning there — reworded.
- A hook refused one of the reviewer's commands (a `python3 -c` one), and it stopped there. It did not verify the pin-project-lite release tags, serde issue 3088's text, or the field-offset commit messages. The builder had read the field-offset messages before.

## Auto Run Result

Status: built. The four yanked crates are replaced in both lock files; field-offset is left for the owner.

- Files changed: `Cargo.toml` (serde's version number), `Cargo.lock` and `fuzz/Cargo.lock` (four crates each), `xtask/tests/supply_chain.rs` (one test), this plan.
- Review: 2 low findings patched, 6 rejected as above, none deferred. Follow-up review recommended: false.
- Not run by hand: `cargo fmt --check` (typed without this worktree's target dir, so a hook refused it; the pre-commit gate runs it) and `/verify` (it asked for an upgrade and telemetry; answered no).
- Still open: `fuzz-nightly` on the branch (dispatched by the manager), DR-497 (Sofia), field-offset 0.3.6.

## Verification

**Commands:**
- `cargo nextest run -p xtask --test supply_chain` -- expected: passes
- `cargo audit`, and `cargo audit --file fuzz/Cargo.lock` -- expected: the four bumped crates are no longer named, nothing new is
- `cargo deny ... check licenses bans sources`, the four runs of `just supply-chain` -- expected: ok
- `just check` in the commit's pre-commit hook -- expected: passes
- `fuzz-nightly` dispatched on the branch by the manager -- expected: all five targets green

## Finishes

- finished 2026-12-29T08:19:56Z, source 813a03ee3ffc
