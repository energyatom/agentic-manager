---
title: 'Parser child runs inside the macOS App Sandbox'
type: feature
ticket: '16'
created: '2026-12-14'
status: built
baseline_revision: '87fafc1'
route: full
route_source: auto
risk: high
review: full
review_source: pinned
context:
  - '{project-root}/AGENTS.md'
  - '{project-root}/docs/owner-standing-rules.md'
source_seal: 407972c4bfef093dbac1298d38101f1889f9e42cf10ebba77f9f3e8cc968203d
---

# Story 4.16: the parser child runs inside the macOS App Sandbox (plan)

Branch `story/4-16`, stacked on `feat/heap-cap` (PR 173, itself on
`feat/extract-binary`, PR 172; both unmerged). Security story; the owner is
asleep, so every open point below is built the most conservative way and
asked in the PR.

## Intent

AD-13 (amended 2026-12-13): the extract helper is am-app's own
`agentic-extract` binary, signed with its own entitlements file holding only
`com.apple.security.app-sandbox`, so the kernel denies it the app data dir,
every project folder, the keychain and the network. A sandbox self-test (at
server start and in `agentic doctor --sandbox`) launches the helper on a
canary file in the app data dir and requires the open to fail; otherwise
extraction fails closed with the Doctor sentence "Text fallback and imports
are paused: the parser could not be isolated on this Mac." AD-47: off macOS
the self-test reports "not supported on this platform yet" and the helper
runs unsandboxed in debug and test builds only.

The ticket text (written before the owner's 2026-12-13 decision) says the
helper is "a copy of the `agentic` binary". The architecture already says
otherwise; this story signs the built `agentic-extract` binary and does not
edit the ticket (question 1 for Sofia).

## Facts checked on this Mac before design (2026-12-14, macOS 27.2.1)

With a small C probe, ad hoc signed (`codesign --force --sign - --options
runtime --identifier <id> --entitlements <app-sandbox only>`):

1. **An unbundled sandboxed tool needs an embedded Info.plist.** Without a
   `__TEXT,__info_plist` section the signed tool dies at launch with
   SIGTRAP (exit 133) before `main`, hardened runtime or not. With the
   section (`-Wl,-sectcreate,__TEXT,__info_plist,<file>`, CFBundleIdentifier
   equal to the signing identifier) it runs, and its container is
   `~/Library/Containers/<identifier>`.
2. Signed and embedded: opening a file under `~/Library/Application
   Support/...`, under `$TMPDIR` or in the repository fails with EPERM (os
   error 1); the unsigned control opens the same files. A TCP connect and a
   UDP send to 127.0.0.1 fail with EPERM; the control connects and sends.
3. It works with an empty environment and a working folder it cannot read.
4. **The sandbox lets the helper read its own folder and everything under
   it** (a file in a subfolder of the helper's folder opened; the parent
   folder was denied). So a helper installed in a folder that holds the app
   data dir (say `agentic` copied into `$HOME`) is sandboxed but not
   isolated: the self-test catches that, because the canary is readable.
5. A rebuilt binary (another cdhash) signed with the same identifier reuses
   the container without a prompt or failure.

## Design

- **Signing (xtask, AD-13 binds `xtask` helper signing):** `cargo xtask
  sign-helpers [--release] [--identity <name>]` signs
  `$CARGO_TARGET_DIR/<debug|release>/agentic-extract` in place with
  `crates/am-app/macos/agentic-extract.entitlements` (app-sandbox only, no
  inherit, no network), identifier `app.agentic-manager.agentic-extract`
  (the desktop app's id prefix), hardened runtime; ad hoc (`-`) by default,
  `--identity` for a Developer ID (with `--timestamp`). It then reads the
  entitlements back (`codesign -d --entitlements - --xml`) and fails unless
  they are exactly `com.apple.security.app-sandbox`. Off macOS it says "not
  supported on this platform yet" and fails (exit 1). Placing it in
  `Contents/MacOS/` of a bundle is epic 11 story 16's (question 2).
- **Info.plist:** `crates/am-app/macos/agentic-extract-Info.plist`, embedded
  in `agentic-extract` by a new `crates/am-app/build.rs`
  (`cargo:rustc-link-arg-bin=agentic-extract=...`, macOS targets only), and
  in am-e2e's test build `extract_child` by `crates/am-e2e/build.rs` (same
  file). No crate, version or feature added.
- **Probe mode (am-extract child):** the helper gets a second mode,
  `agentic-extract __isolation-check open <path> | tcp <addr> | udp <addr>`,
  in `am_extract::child::run_binary` (shared by both binaries, so the
  `check-forbid` identity rule is kept). It tries the one thing named and
  prints one line of fixed words: `reached <n>` (bytes read, at most 64; never
  the content) or `refused <os error>` / `failed <os error>`. The `__extract`
  mode is unchanged and still opens nothing. Parent side
  `am_extract::isolation_probe(command, time limit)` starts it like a parse
  (empty environment, fresh working folder, own process group, killed at the
  limit) and parses that line.
- **Self-test (am-app `extract`):**
  - `self_test(agentic, app_data) -> Isolation` (`Isolated`,
    `NotIsolated(reason)`, `NotSupported`). macOS: find the helper exactly
    as `command_for` does (fail closed), write a fresh random canary (0600,
    `create_new`) at `AppDataLayout::sandbox_canary(<uuid>)` (a new path in
    am-domain's layout, so no runtime path is spelled in am-app), launch
    `agentic __exec-clean <helper> __isolation-check open <canary>` and pass
    only on `refused` with EPERM; anything else (opened, another error, a
    crash such as the SIGTRAP of a helper without Info.plist, a timeout,
    garbage) is `NotIsolated` with the reason in words. The canary is
    removed afterwards. AD-13 requires this one path into the app data dir
    to be handed to the helper (AGENTS.md's "no path to the app data dir"
    holds for every parse).
  - `isolated_command(agentic, app_data) -> Result<ChildCommand, String>`:
    the only command story 4.7 should build an `Extractor` from. macOS:
    `Isolated` or `Err(<Doctor sentence> (<reason>))`. Off macOS: debug
    builds run unsandboxed (AD-47); a release build refuses with "not
    supported on this platform yet". `command_for` stays the lookup only.
  - No override. "Run parsers without OS isolation" is privilege-widening
    and story 17's classifier does not exist yet: nothing turns extraction
    on when the self-test fails, and an unknown config key stays refused
    (question 3).
- **`agentic doctor --sandbox`:** prints "Parser isolation: on (App
  Sandbox)." and exits 0, or the Doctor sentence and the reason and exits 1;
  off macOS "Parser isolation: not supported on this platform yet." and
  exit 1. **`agentic serve`** runs the self-test on a background thread at
  start and prints the Doctor sentence on stderr when it fails (nothing in
  serve extracts yet: story 4.7 wires it; question 4).
- **justfile:** a `sandbox` recipe in `check` (macOS: build `agentic` and
  `agentic-extract`, `cargo xtask sign-helpers`, then `agentic doctor
  --sandbox` must exit 0; elsewhere it says it is skipped);
  `smoke-local` and `golden-local` sign after their build. Tests sign their
  own copies in their own folders (`am_testkit::sandbox`, same entitlements
  file, identifier and options), so `cargo nextest` never depends on the
  shared target being signed. CI's macOS job runs `just check` (so it
  ad hoc signs and runs the helper) and signs before uploading.

## Tests first

- `crates/am-e2e/tests/trust/sandbox_extract_denials.rs` (macOS; elsewhere
  each test returns with a named skip reason): the signed helper given a
  path to a canary in an app data dir, to a CLI token file
  (`AppDataLayout::cli_token`) and to `company.yaml` in a copied fixture
  project is refused with EPERM for each and the canary never appears in
  its output; the unsigned control reaches each one (so the denial is the
  sandbox's); the signed helper cannot connect over TCP or send over UDP to
  a loopback listener that the control reaches.
- `crates/am-e2e/tests/trust/sandbox_extract_parses.rs`: through the signed
  helper a sample PDF over stdio extracts to the same text as unsandboxed;
  an LZW bomb is refused at the heap limit (`MemoryLimit`), so the cap
  still holds inside the sandbox; `codesign -d --entitlements -` lists
  exactly `com.apple.security.app-sandbox`, and the entitlements file
  itself holds only that key.
- (built in `crates/am-app/tests/sandbox_self_test.rs` with the Doctor
  tests below, because only am-app's tests get `CARGO_BIN_EXE_agentic`;
  question 5) with the real
  `agentic` lookup (a hard link or copy of `agentic` beside the helper copy)
  `am_app::extract::self_test` is `Isolated` and `isolated_command` extracts
  a file; an unsigned helper makes it `NotIsolated` and `isolated_command`
  refuses with the Doctor sentence; a missing helper fails closed; a signed
  helper whose folder holds the app data dir is `NotIsolated` (fact 4); the
  canary is gone afterwards. Off macOS: `NotSupported` and the words.
- the same file: `agentic doctor --sandbox`
  with a signed helper copy exits 0 and says on; with the unsigned helper
  exits 1 with the Doctor sentence; off macOS prints "not supported on this
  platform yet"; a `company.yaml` carrying a would-be override key is
  refused by `agentic validate` (no override exists).
- xtask unit tests: `sign-helpers`'s codesign argument list (entitlements
  file, identifier, runtime, `--timestamp` only with an identity) and the
  entitlements check (exactly one key).

## Red run (2026-12-14, before any src change)

`cargo nextest run -p am-e2e --test sandbox_extract_denials --test
sandbox_extract_parses -p am-app --test sandbox_self_test`: does not compile
(exit 101). Missing: `am_testkit::sandbox` (9), `am_app::extract::self_test`
(4), `isolated_command` (3), `Isolation` and `PAUSED`,
`am_extract::isolation_probe` (2), `ProbeAnswer`, `Probe`,
`am_extract::child::ISOLATION_CHECK`, and `AppDataLayout::sandbox_canary`
(the test's import path was fixed to `am_domain::runtime::AppDataLayout`
after this run). The behaviour these tests pin was checked by hand first
with the C probe (Facts 1 to 5): the control reaches every target the
signed helper is refused.

## Green run (2026-12-14)

The 13 sandbox tests pass (`sandbox_extract_denials` 3, `sandbox_extract_parses`
3, `sandbox_self_test` 7), with `extract_cli`, xtask, am-extract and am-domain
unchanged. A full `just check` passed before review, its new `sandbox`
recipe ending "Parser isolation: on (App Sandbox).".

## Review round 1 (Opus, independent, read-only; 2026-12-14)

No critical or high findings. Fixed:

- (medium) `command_for` gave a working command without the self-test:
  `command()` is gone, `command_for` is the lookup only, and `xtask
  seam-guard` refuses the name in shipped code outside
  `crates/am-app/src/extract.rs`. `isolated_command` now returns an
  `IsolatedCommand` that only it makes.
- (medium) the passed self-test was tied to a path, not a file: the
  `IsolatedCommand` records the helper file's identity (device, inode,
  size, modified time) when the self-test runs, uses the same resolved
  path, and `checked()` refuses with the Doctor sentence once the file was
  replaced (story 4.7 calls it before each Extractor). Test written first:
  `a_helper_replaced_after_the_self_test_is_refused` (red: no `checked`).
- (low) any EPERM counted: the self-test now also reads the helper's
  signature and requires the App Sandbox entitlement alone, set true. Test
  written first: `a_helper_with_another_entitlement_fails_the_self_test`
  (red: no `sign_with`). An unsigned helper now stops there.
- (low) the canary remover is armed only after `create_new` succeeded, and
  each self-test removes canaries older than 10 minutes
  (`AppDataLayout::is_sandbox_canary`), so a killed serve leaves none for
  long.
- (low) the probe's output is read with a limit (257 bytes), not buffered.
- (low) `smoke-local` and `golden-local` sign only on macOS.
- (low) a relative `CARGO_TARGET_DIR` is read against the folder cargo ran
  in; `sign-helpers` also checks the identifier and the hardened runtime
  (`codesign -dv`).
- (low) the self-test waits 30 s (the first launch makes the container).
- (nit) stale "story 16 signs" comments.

Accepted and asked: the helper's `__isolation-check` mode can open any path
or socket named on its command line (read-only, counts only, inside the
sandbox nothing is widened); restricting it to canary names would make the
CLI-token and project denials refusals of the probe, not of the sandbox.

## Review round 2 (Opus, independent, read-only; 2026-12-14; the last round)

No critical or high findings; round-1 fixes confirmed correct and fail
closed. Fixed (tests written first, red: no `checked_for`):

- (medium) a project or linked folder under the helper's own folder is
  readable inside the sandbox (fact 4) and the canary check alone cannot
  see it: `IsolatedCommand::checked_for(root)` refuses a root under the
  helper's folder with the Doctor sentence (story 4.7 calls it with the
  grant root or project), and the self-test refuses up front, in words,
  when the app data dir is under it. Tests:
  `a_folder_under_the_helper_s_folder_is_refused`, the folder test now
  checks its reason and that no canary is left.
- (low) `Extractor` and `ChildCommand` are kept by `xtask seam-guard` to
  am-extract and `crates/am-app/src/extract.rs`.
- (low) the helper's identity adds its change time and nanoseconds (an
  in-place rewrite changes it).
- (low) tests that took any refusal now check the reason
  (`a_missing_helper_fails_closed`); the stale-canary sweep has its test
  (`a_stale_canary_is_removed_by_the_next_self_test`).
- (nit) the post-probe re-check returns the bare reason
  (`HelperFile::same_as`); the unknown-probe test is renamed and checks
  exit code 2.

Not fixed (no third round): the runtime self-test checks the entitlements
but not the identifier or hardened runtime (`xtask sign-helpers` does);
listed in the PR.

Seen on this Mac only: a test process is now and then ended by SIGKILL
right after a fresh build or copy (both the plain `agentic` in the target
folder and a sandboxed copy; 1 run in 9 locally). It looks like the
endpoint-security software scanning fresh executables, not this change:
every rerun passed, and nothing in it sends a signal.

## Finishes

- finished 2026-12-29T09:33:49Z, source 407972c4bfef
