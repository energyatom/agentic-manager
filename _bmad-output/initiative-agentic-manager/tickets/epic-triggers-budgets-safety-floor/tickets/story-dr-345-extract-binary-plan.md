# DR-345 prerequisite: the extract child as its own binary (plan)

Branch `feat/extract-binary`, from main after PR 171. Owner, 2026-12-13,
verbatim: "Don't accept the server slowdown. Build the separate extract
binary (cap allocator only there; the server keeps the system allocator)
in its own PR, unmerged, with the cost (including Mac signing and
packaging) in the PR body." This PR moves the child only: no heap cap, no
behaviour change in what the child does. The heap-cap PR stacks on it.

## Design

- Owner crate: am-app, the composition root, gains a second `[[bin]]`,
  `agentic-extract` (`src/bin/agentic-extract.rs`). It calls only
  `am_extract::child::main` and accepts exactly one argument, `__extract`
  (`am_extract::child::MODE`); any other command line exits 2 with no
  answer and without reading stdin. No new crate, no new top-level folder,
  no new dependency. am-extract stays an adapter without a binary.
- `agentic` loses its `__extract` mode.
- Parent: `am_app::extract::command()` resolves `current_exe()` (symlinks
  followed), looks for `agentic-extract` in that folder only (never PATH,
  never the working folder) and returns `agentic __exec-clean
  <dir>/agentic-extract __extract`, keeping the exec-clean launcher
  (descriptors 0 to 2 only). A missing child, a link, a folder or a file
  without the owner's execute bit is an error in words ("text extraction
  is off"): fail closed. Nothing in production calls `command()` yet (story
  4.7 wires the Extractor).
- am-e2e's `extract_child` has the same one-line body as
  `agentic-extract` (`am_extract::child::run_binary`; first built from the
  same file by path, changed in review round 1), so the rule_14 tests run
  the real child's code; its rig passes `__extract`.
- CI builds and uploads both binaries.
- Architecture (owner's requested change, in this PR): Design Paradigm,
  AD-13 (the helper is no longer a copy of `agentic`), AD-30, AD-39
  pointer, Structural Seed, containers diagram; memlog entry.

## Tests first (crates/am-app/tests/extract_cli.rs)

- the real `agentic` finds `agentic-extract` beside itself and extracts
  through exec-clean;
- `agentic-extract __extract` answers an unreadable request with a refusal
  line;
- `agentic-extract` refuses every other command line (exit 2, no answer);
- `agentic __extract` is no longer a mode;
- a missing child, a link, a folder or a non-executable file is refused in
  words; a missing `agentic` too;
- the child is found beside the real binary only: a link to `agentic` in a
  folder holding a decoy `agentic-extract` uses the real folder.

## Red run (2026-12-13, before any src change)

`cargo nextest run -p am-app --test extract_cli`: does not compile.
`CARGO_BIN_EXE_agentic-extract` not defined; `command_for` takes a
`PathBuf` and returns a `ChildCommand`, not a `Result` (9 errors).

## Green run (2026-12-13)

- `extract_cli`: 6 passed.
- am-e2e rule_14 suites (`binary(/rule_14/)`): 44 passed, 3 skipped (the
  three DR-345 ignored tests, unchanged).

## Measured cost (2026-12-13, Apple M4 Pro, this worktree's build dir)

- Size: release `agentic` 30.6 MB, release `agentic-extract` 9.3 MB
  (debug 85.1 MB and 32.3 MB). The second binary links am-extract's
  parsers again (pdf_oxide, calamine, zip, csv, encoding_rs) beside
  `agentic`, which still links them for the parent side.
- Build time: a release build of `agentic` from cold dependencies 95.7 s
  wall; `agentic-extract` afterwards 0.7 s (only its link); its debug
  relink 0.5 s.
- `otool -L agentic-extract`: CoreFoundation, libiconv, libSystem only.

## Review round 1 (one Opus reviewer, 2026-12-13) and fixes

- High: am-e2e's `[[bin]] path` into am-app's folder failed `xtask
  seam-guard` (a manifest target outside the crate's scanned source). Fixed:
  the argument check and dispatch moved into
  `am_extract::child::run_binary`; am-app's `agentic-extract.rs` and
  am-e2e's restored `src/bin/extract_child.rs` are both one-line wrappers
  (the rig passes `__extract`).
- High: rustfmt. Fixed (`cargo fmt`).
- Medium: the cap Stack row still said "declared by the `agentic`
  binary". Reworded: declared only by `agentic-extract`; `agentic` keeps the
  system allocator.
- Medium: story 4.16's ticket still says `agentic-extract` is "a copy of
  the `agentic` binary". Not edited (tickets are Sofia's); owner question
  in the PR.
- Medium: `just smoke-local` and `just golden-local` now build
  `agentic-extract` too.
- Low: `MODE` took `main`'s doc comment (fixed); stale `agentic __extract`
  in AD-13, AD-38 and a Cargo.toml comment (fixed); a relative
  `current_exe()` (possible on macOS) is now refused rather than read
  against the working folder; a child others can write to (mode & 0o022)
  is refused; a test's PATH claim reworded (the command names the child by
  absolute path, so PATH is never consulted).
- Green after fixes: `extract_cli` 6 passed, rule_14 44 passed (3
  skipped), `xtask seam-guard` clean.

## Review round 2 (one Opus reviewer, 2026-12-13; last round)

No critical, high or medium findings; round-1 fixes confirmed. Lows fixed:
stale doc lines (`run_binary`, "same body", no "copy"), the memlog and
AD-30 refusal list, and `agentic_has_no_extract_mode` now asserts exit 2
and the usage text. Kept: refusing a group-writable child (a Linux box
with umask 002 builds 0775 binaries, so extraction is off there in dev;
macOS and CI use 022); noted that 4.7 must build the command per
Extractor or re-check before each start.
