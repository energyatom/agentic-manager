---
title: 'Confined paths and the capped extract child'
type: feature
ticket: '6'
created: '2026-12-13'
status: built
baseline_revision: '2a84ac1'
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

<intent-contract>

## Intent

**Problem:** No parser exists. AD-30 wants every parse (text decoding, a PDF's text layer, sheet rows for table imports, zip expansion) to run in an `agentic __extract` child of the same binary under size, page, archive-expansion and time caps, taking only confined paths (`WorkspacePath`), returning text or a worded refusal while the engine stays up. Story 16 then sandboxes that child; stories 7, 11 and 12.22 consume it.

**Approach:** `am-extract` gets three parts:

1. `parse` (pure, in-process): `parse(kind, caps, bytes, deadline) -> Result<Output, Refusal>` with one entry per parser (text, pdf, csv, xlsx, zip). This is the fuzz seam: each fuzz target is a few lines over it.
2. `child`: `child_main()` reads one request from stdin (a JSON header line and the raw input bytes), runs `parse` under `catch_unwind` and writes one JSON response line to stdout. `agentic __extract` dispatches to it before the async runtime starts.
3. `Extractor` (parent side, async): resolves a path in a grant root to a `WorkspacePath` (lexical check, canonicalise, confine), re-checks the opened file against the path (same device and inode, still inside the root, a regular file), checks the size cap before reading, spawns the child (`agentic __exec-clean <agentic> __extract`, so it starts with descriptors 0 to 2 only, with an empty environment, a fresh empty temporary folder as cwd and stderr discarded), feeds it over stdin, caps the bytes it reads back, kills it at the time cap, and maps a crash or garbage to a worded refusal. Everything extracted comes back as `UntrustedData`.

`WorkspacePath` keeps its canonical root, so a later open can be re-checked. am-app wires `__extract` and builds the command. Fuzz targets (one per parser) live in a separate `fuzz/` crate outside the workspace on `afl` (Apache-2.0), with a nightly CI job. `libfuzzer-sys` is "(MIT OR Apache-2.0) AND NCSA", and NCSA is not on the allow-list, so it is not used.

## Boundaries & Constraints

**Always:**
- Caps are checked before the work they bound:
  - input size from metadata before reading;
  - zip entry count from the central directory before any expansion;
  - expanded bytes counted while streaming, so a lying header cannot get past the cap;
  - PDF page count before any text extraction;
  - rows counted as they are read;
  - the deadline checked between pages, entries, rows and decompression chunks, with the parent's kill as the backstop.
- A zip entry name that is absolute, holds `..`, a backslash, NUL or a control character is refused, and so is a link entry, an encrypted entry or a duplicate name. Nested archives are never opened: they come back as opaque untrusted entries.
- xlsx goes only through `calamine::Xlsx::new`, never the auto-detecting opener. Input that is not an xlsx package (OLE `.xls`, `.xlsb`, `.ods`, anything else) is refused before calamine sees it. calamine 0.40.0 has no feature that switches its xls, xlsb or ods readers off (its features are `chrono`, `dates` and `picture`), so the code check is the guard.
- A scanned PDF with no text layer returns `NoTextLayer { pages }`, a result, not an error.

**Conservative defaults (owner questions in the PR body):** 32 MiB input (AD-30's per-file cap), 500 PDF pages, 64 MiB expanded, 10,000 zip entries, 16 folder levels in an entry path, 100,000 rows, 30 s per parse. The child gets no environment at all and stderr is discarded. Nested archives are not expanded. Text holding NUL after decoding is refused as "not text".

**Never:** no docx/pptx/xlsx-to-text reader, no OCR, no delete/move/rename tool; no sandbox (story 16); no new crate beyond the five Stack pins plus calamine's `cfb`; fuzzing crates only in `fuzz/`; no AD, ticket, PRD or UX edit; no licence exception.

## I/O & Edge-Case Matrix

| Scenario | Expected |
|---|---|
| `../x`, `/etc/passwd`, a symlink to a file outside the root | worded refusal, zero bytes read, no child started |
| a file over the input cap | `TooLarge` before reading; parent fine afterwards |
| a zip expanding past the cap (bomb, lying header) | `ExpandedTooLarge` |
| a zip with more entries than the cap / an entry too deep | `TooManyEntries` / `TooDeep` |
| zip-slip names, link entries | `UnsafeEntry` |
| PDF past the page cap | `TooManyPages` |
| parse past the time cap; child that sleeps | `TimedOut`; child killed |
| child crashes (SIGKILL) or prints garbage | `ChildFailed`; parent fine |
| public-domain two-column PDF | text of both columns |
| image-only PDF | `NoTextLayer` |
| Windows-1252 text | UTF-8 (`café “quoted” €`) |
| xls / xlsb / ods passed as xlsx | refused as not an xlsx workbook |

## Code Map

- `crates/am-domain/src/workspace.rs`: `WorkspacePath` keeps its root.
- `crates/am-extract/src/{lib,caps,refusal,parse,text,pdf,sheet,archive,child,parent,confined}.rs`
- `crates/am-app/src/main.rs` (`__extract` dispatch), `crates/am-app/src/extract.rs` (the command)
- `crates/am-e2e/src/bin/extract_child.rs` (the child entry for tests); `tests/trust/rule_14_*.rs`
- `fixtures/extract/` (two sample PDFs and a README); `fuzz/` (afl targets); `.github/workflows/fuzz-nightly.yml`
- `docs/crate-notes/{calamine,pdf_oxide,encoding_rs,afl}.md`

</intent-contract>

## Implementation Notes

### Tests written first (2026-12-13)

- `crates/am-e2e/tests/trust/rule_14_confined_paths.rs` (6 tests): `../`, absolute paths and symlinks out of the folder are refused, with no child started; the folder tools refuse the same three; files inside and links that stay inside extract; a folder is not a file.
- `crates/am-e2e/tests/trust/rule_14_extract_caps.rs` (11 tests):
  - input size, zip expansion (also at the default cap, and for a workbook), entry count, nesting depth, unsafe entries, PDF page cap and time cap;
  - a child that hangs, crashes, answers garbage or floods its output;
  - after each one, the same `Extractor` still works.
- `crates/am-e2e/tests/trust/rule_14_extract_formats.rs` (12 tests): the two-column public-domain PDF, the scanned PDF as "no text layer", a damaged PDF, Windows-1252, UTF-8 with and without a BOM, binary refused, csv and tsv rows, the row cap, xlsx rows, xls/xlsb/ods refused, zip entries with a nested archive left closed, labels and taint.
- Rig: `tests/trust/support/extract.rs`; the child binary is `crates/am-e2e/src/bin/extract_child.rs`; the samples are in `fixtures/extract/`.

### Red run

2026-12-13 19:27 IST, `cargo nextest run -p am-e2e --test rule_14_confined_paths --test rule_14_extract_caps --test rule_14_extract_formats`, before any `src/` change: does not compile (`cannot find child in am_extract`; the rest of the API is missing too). The first `src/` edit (`WorkspacePath` keeps its root) came after this run.

### Built (2026-12-13)

- `am-extract`: `parse` (in the child) for text, PDF text layer, csv/tsv,
  xlsx and zip, each under `ExtractCaps`; `child::main` answers one JSON
  line; `Extractor` (parent) resolves and reads confined files (size checked
  before reading; the opened file re-checked against the path by
  canonical path and device/inode), runs the child with an empty env, a
  fresh empty cwd and stderr discarded, caps its answer, kills it at the
  time limit and words crashes and garbage. Results are `UntrustedData`
  labelled `file:<folder>/<path>@<sha256>` (`#sheet=`, `!entry`).
- `WorkspacePath` keeps its grant root's path (`root_path`) for the
  re-check after open.
- `am-app`: `agentic __extract` is dispatched first in `main`;
  `am_app::extract::command()` is `agentic __exec-clean <agentic>
  __extract`. No consumer wires it yet (4.7 adds the `DocExtractor` port
  with its first use); the sandbox is story 16.
- calamine: no feature turns off xls/xlsb/ods; only `Xlsx::new` is called,
  after a zip/`xl/workbook.xml` check under the archive caps
  (docs/crate-notes/calamine.md). Sheets are streamed with
  `worksheet_cells_reader`; every cell (padding too) costs its length plus
  16 bytes against the expansion cap, so a sparse sheet cannot allocate a
  huge rectangle. Same per-cell budget for csv/tsv.
- Fuzzing: `fuzz/` (own workspace, own Cargo.lock, never shipped) with
  `afl` 0.19.2 (Apache-2.0), one target per parser and seeds;
  `.github/workflows/fuzz-nightly.yml` runs each for 600 s on ubuntu with
  cargo-afl 0.19.2 installed on the runner. libfuzzer-sys was not used
  (NCSA). `just supply-chain` now runs cargo deny and cargo audit over
  fuzz/ too. Nothing was installed on the Mac.
- DR-057 (config-bearing and hardlink refusal in the folder tools): not
  closed here (both need `is_config_bearing` and the project-root walk);
  the register row is left as it is (owner 2026-12-13: moved to 12.22 in
  a docs PR). The extractor itself refuses hard-linked files.
- Two-column fixture: the first version had uneven columns, and pdf_oxide
  placed the short column's last line after the other column's end; the
  fixture now has even columns and the test checks that the left column
  reads whole first.

### Review round 1 (Opus, independent; 2026-12-13)

1. HIGH, PDF filter bomb (LZW/RunLength expand inside pdf_oxide before its
   size check; no OS memory limit on macOS): fixed. New cap
   `max_child_memory` (default 1 GiB); the parent polls the child's
   resident memory every 25 ms (`ps` on macOS, `/proc` on Linux) and kills
   it past the cap with `Refusal::MemoryLimit`. Test: an LZW-bomb PDF
   (about 1.5 GB expanded) stopped at a 256 MiB cap, parent up. A counting
   global allocator would be tighter but needs a new crate: owner question.
2. MEDIUM, path race between check and open: fixed (as revised in round
   2): after the open, the path is looked up again and must be the
   confined path inside the root and name the opened file (device and
   inode, fstat against a fresh lstat); a swap-and-swap-back is caught.
3. MEDIUM, FIFO hang: fixed. A pipe is refused by lstat before any open;
   one swapped in during the open is bounded by the time limit, which now
   covers the read step too. Test with mkfifo.
4. MEDIUM, refusal text carrying author-written words: fixed. Entry
   refusals name the entry by number with a fixed `EntryProblem`; library
   error text is dropped; the parent rebuilds every child refusal from its
   kind (`from_child`), and a parent-only variant from the child becomes
   ChildFailed. Tests: a lying child's injected words never reach the
   caller; a hostile entry name never appears.
5. MEDIUM, parent trusts the child's answer: fixed. `check_answer`
   re-checks rows, bytes, entries, names and duplicates against the caps;
   the answer cap is now 2 x expansion + 1 MiB (the child refuses a longer
   answer itself).
6. LOW, xlsx bookkeeping above the budget: cell cost raised to 64 bytes;
   the memory cap bounds the rest.
7. LOW, tests: added the marker child's positive control, the env/cwd
   test, a FIFO and a hard-link test, and an in-child deadline unit test.
   Descriptors 0-2 are proved by am-app's exec_clean test (the real chain
   is `agentic __exec-clean agentic __extract`).
8. LOW, fuzz job hides hangs: targets panic on `TimedOut` with a 2 s
   limit; AFL runs with `-t 3000 -m 2048`.
9. LOW, AD-30 link-count check: the extractor now refuses a file with more
   than one hard link; `is_config_bearing` stays with DR-057 at 12.22.
10. LOW, office_oxide in the linked graph: owner question (unreachable;
    documented in docs/crate-notes/pdf_oxide.md).

### Review round 2 (Opus, independent; the last round)

1. MEDIUM, macOS cap is resident memory (compressed pages not counted):
   kept as a soft cap, documented in `memory_watch`; owner question (an
   exact footprint needs `proc_pid_rusage`, a new crate such as libproc).
2. MEDIUM, watchdog fails open: fixed; 20 unreadable checks in a row
   (1 s) end the child with "its memory could not be checked".
3. MEDIUM, answer decoded before counting; sheets under-checked: fixed.
   JSON strings are counted before decoding (at most expansion/64, or four
   per entry); `check_answer` charges cells and sheets as the child's
   budget does, caps sheet names at 255 characters. Test added.
4. MEDIUM, answer of another kind than the request: fixed (kind/variant
   table; csv/tsv need one unnamed sheet). Cases added.
5. MEDIUM (policy), nix `fs` feature: the Stack pins nix to `term` and a
   test enforces it, so the feature and F_GETPATH were removed; the
   post-open check is std-only (finding 2 of round 1 above).
6. LOW, link-count order: moot (no descriptor path); nlink checked on
   lstat and fstat before anything else.
7. LOW, exact path equality: canonical paths on both sides; kept.
8. LOW, grandchildren: fixed; the child leads its own process group and a
   kill goes to the group. Test with a background sleep.
9. LOW, two time limits: fixed; one deadline covers read and parse.
10. LOW, `ps` spawns: poll every 50 ms; owner question with finding 1.

### Owner answers (2026-12-13)

- Soft memory cap accepted for v0.1; the hard cap is a follow-up (in the
  PR body; no register row).
- office_oxide: pdf_oxide 0.3.78 depends on it unconditionally
  (`[dependencies.office_oxide]`, not optional); none of its 27 features
  removes it. Licence MIT OR Apache-2.0; cargo audit passes.
- DR-057 left in the register as it is.

### Owner answers 2 to 4 (2026-12-13, after the PR opened)

- (2) Limits kept as they are. (3) No nix `fs` feature for v0.1; the
  non-blocking open is a follow-up (owner registers it).
- (4) The 64 MiB expansion cap must stop PDF decompression in the stream.
  pdf_oxide 0.3.78 has one in-stream limit, FlateDecode's
  `PDF_OXIDE_MAX_DECOMPRESS_MB`; the parent now sets it on the child from
  the cap (the child's one environment variable), and the nightly fuzz job
  sets the same value. Flate is then capped in the stream for every path
  (content, chained, Form XObject, image, object and xref streams), per
  stream. LZW, RunLength and Brotli have no limit and no way to pass one;
  a pre-pass of our own that decodes every stream first is not sound
  without a PDF object parser matching pdf_oxide's lenient recovery,
  decryption (new direct crates) and a Brotli decoder (a new direct
  crate), so it was not built. Those paths stay behind the soft watchdog:
  must-close before v0.1, DR-345 (owner registers it; the three ignored
  tests name it). Tests: a 1 GiB Flate bomb
  in each of the six places, with the watchdog as a tripwire at 320 MiB
  that must not fire; ignored tests for LZW, RunLength and Flate-then-LZW
  that fail today.

#### Red run and measurements for answer 4 (2026-12-13 20:42 IST)

- Red: with the `.env(...)` line removed, the six-place Flate test fails
  ("content stream: decompression was not stopped in the stream (the
  tripwire fired)"; at 320 MiB the second run failed on the chained case).
  Restored: 44 passed, 3 skipped (the DR-345 tests).
- Peak footprint of the child on a 1 GiB Flate bomb (`/usr/bin/time -l`),
  by limit in MiB, content stream / Form XObject: 1: 11 / 11 MB;
  16: 46 / 63 MB; 64: 147 / 214 MB; 256 (pdf_oxide's default): 549 / 818
  MB. Decompression stops at the limit; the process holds about 2.3 to
  3.3 times it (buffer growth and copies), so the tripwire is 320 MiB.

## Finishes

- finished 2026-12-29T09:33:49Z, source 407972c4bfef
