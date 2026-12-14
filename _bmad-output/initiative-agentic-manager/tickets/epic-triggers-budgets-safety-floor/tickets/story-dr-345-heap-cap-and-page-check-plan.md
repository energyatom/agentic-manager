# DR-345 fix: a hard heap cap in the extract child, and the page check (plan)

Branch `story/4-6-heap-cap`, follow-up to story 4.6 (#166). Owner,
2026-12-13: option C of `docs/proposal-dr-345.md`; the architecture change
(Stack row for `cap` 0.1.2, AD-30 note) is PR 171. Both parts land before
4.7 starts.

## Owner conditions

- `cap = "=0.1.2"` only (MIT OR Apache-2.0, no dependencies); nothing else
  new. cargo audit and cargo deny pass.
- A hard heap limit in the extract child, set as its first act; fail closed
  if it cannot be set. The `agentic` binary declares the allocator;
  unlimited everywhere else. Keep the Flate env limit and the watchdog.
- An allocation failure, crash or kill of the child is a refused file with
  a clear message, never partial success.
- Prove (1) `#[global_allocator]` compiles with `#![forbid(unsafe_code)]`
  in every crate; (2) the cost in the server process (measured).
- Page check: document pages against pages with text read; a mismatch marks
  the extract incomplete and names the pages, or refuses.

## Design

- am-extract owns the cap: `am_extract::Heap` (= `cap::Cap<System>`),
  `unlimited_heap()` (the const fn both binaries put in their
  `#[global_allocator]` static) and `CHILD_HEAP_LIMIT`. `child::main(&HEAP)`
  sets the limit before it reads anything, then checks that the `Heap` it
  was given really is the process allocator (an allocation moves its
  count); either failure exits with code 5 and no answer.
- `agentic` (am-app `main.rs`) and the test child (am-e2e
  `src/bin/extract_child.rs`) declare the same static and call the same
  `child::main`, so the tests run the real limit.
- Parent: stderr is drained (bounded tail kept, never shown); a death by
  SIGABRT whose stderr ends with Rust's "memory allocation of N bytes
  failed" is `MemoryLimit { cap: CHILD_HEAP_LIMIT }`; every other death,
  non-zero exit, empty or cut answer stays `ChildFailed`. Both say "the
  file was refused" and "nothing was kept". An answer followed by a bad
  exit is refused (already so; now tested).
- Page check: a page whose extracted text is blank is listed as a page
  with no text read. Some pages blank: `Output::PartialText` /
  `Extraction::PartialText { text, pages, without_text }` with a worded
  `notice()`; all blank: `NoTextLayer` as before. The parent checks the
  list against the page count and the page cap.

## Tests first (crates/am-e2e/tests/trust/)

- `rule_14_heap_cap.rs`: many Flate streams under 64 MiB each, pages
  sharing one stream, a long `/Contents` array, LZW, RunLength, Brotli and
  filter chains, each refused as `MemoryLimit` at the child's heap limit
  with the watchdog set far above it (2 GiB); child abort, panic exit,
  SIGKILL, non-zero exit, empty answer, cut answer and a whole answer
  followed by a crash each a "file was refused" refusal with no text; image
  filters (DCT, JPX, JBIG2, CCITT) not decoded on the text path.
- `rule_14_extract_caps.rs`: the three DR-345 tests un-ignored; the
  tripwire moved above the heap limit; the watchdog test's cap lowered so
  the watchdog, not the heap limit, is what it sees.
- `rule_14_page_check.rs`: a blank page, a page whose stream fails and a
  page stopped at the Flate limit are named; a whole document stays
  `Text`; a lying child's page list is refused.
- am-app `tests/extract_cli.rs`: the real `agentic __extract` refuses a
  RunLength bomb at the heap limit.

## Red run (2026-12-13, before any src change; only `cap` added to the
## manifests)

- `rule_14_page_check`: does not compile (`Extraction::PartialText` and
  `Extraction::notice` do not exist): 7 errors.
- `rule_14_heap_cap` (`-j 1`): 1 passed, 8 failed. Long `/Contents`,
  shared stream, Form XObject LZW, LZW, Flate then LZW: the 2 GiB watchdog
  fired (`MemoryLimit { cap: 2147483648 }`; LZW within 0.4 s). Many streams:
  not refused ("no text layer": the spaces decoded whole, 720 MiB). Child
  abort: "the parser stopped without an answer (it was ended by signal 6);
  nothing was kept" (no "file was refused"). Allocation failure:
  `ChildFailed`, not the memory limit. Image filters: passed (a regression
  guard; pdf_oxide 0.3.78 does not decode them on the text path).
- `rule_14_extract_caps` (un-ignored): LZW and Flate-then-LZW fail ("the
  2147483648-byte limit fired"); RunLength (512 MiB) passes under the
  2 GiB tripwire. 19 others pass.
- am-app `extract_cli`: the real `agentic` child on a 768 MiB RunLength
  bomb: `MemoryLimit { cap: 2147483648 }` (the watchdog), failing.

## Build notes (2026-12-13)

- Point (1) proven: with `#[global_allocator] static HEAP: am_extract::Heap
  = am_extract::unlimited_heap();` in am-app `main.rs` and am-e2e
  `src/bin/extract_child.rs`, both crates (and am-extract) keep
  `#![forbid(unsafe_code)]` and compile; `cargo xtask check-forbid`: 21
  crates forbid unsafe code. The `unsafe impl GlobalAlloc` is inside cap.
- Rust's allocation-failure message is followed by a `note: run with
  RUST_BACKTRACE=1` line, so the parent matches the last line but `note:`
  lines.
- Found while going green: std's `Read::read_to_end` allocates with
  `try_reserve`, so in Flate and Brotli (pdf_oxide reads both through it)
  an allocation refused at the heap limit is an error, not an abort, and
  `extract_text` turned it into an empty page (a Brotli bomb came back
  "no text layer"). Design change, within the owner's "or refuses it":
  before each page the child decodes the page's content through
  `get_page_content_data` (public; returns that same failure as an error
  and caches the bytes `extract_text` reads next) and refuses the file on
  an error, `Refusal::PageNotDecoded { page }`. So a damaged page, a page
  at the Flate limit and a page whose decode hit the heap limit all refuse
  the file, naming the page; only pages that decode but give no text are
  named in `PartialText`. The heap-cap tests accept `MemoryLimit` at the
  heap limit or `PageNotDecoded` (both stop the stream at the heap limit);
  the page-check tests expect `PageNotDecoded { page: 2 }` for the
  undecodable and Flate-limit pages.
- The watchdog test (`a_pdf_filter_bomb_is_stopped_at_the_memory_cap`)
  could no longer see its LZW bomb: the heap limit aborts it within 0.1 s,
  before the watchdog's 50 ms tick passes 128 MiB. Replaced by
  `a_child_past_the_memory_cap_is_stopped_by_the_watchdog`, a shell child
  (`exec awk`, doubling a string) that grows memory outside any heap limit.

## Limit chosen: 512 MiB (measured)

Exact heap peaks (cap's `stats`, a scratch build outside the repo, release;
input included), legitimate files at the other caps:

| Input | Peak heap |
|---|---|
| 500-page PDF, 55 MB of text out, 27 MiB in | 345 MiB |
| 100-page PDF, 21,000 words a page (most off the page) | 351 MiB |
| one page, 60 MiB vector content stream | 309 MiB |
| 200-page PDF, 22 MB of text | 249 MiB |
| 500-page PDF, about 1,000 words a page | 26 MiB |
| zip, 64 MiB of entries (base64 answer 84 MB) | 226 MiB |
| 32 MiB text of control characters (answer 117 MB) | 192 MiB |
| 32 MiB Latin-1 text | about 130 MiB |
| 32 MiB ASCII text | 128 MiB |
| xlsx, 600,000 cells | 40 MiB |
| csv past the expansion cap (refused) | 52 MiB |

The worst legitimate case is about 351 MiB, so 512 MiB leaves about 45%
headroom. (Peak footprint from `/usr/bin/time -l` overstates: 1,266 MB for
the 351 MiB case, freed pages kept by the system allocator.)

## Server cost (point 2), measured; see docs/crate-notes/cap.md

One thread: no measurable change (alloc/free 355 ms both; JSON round trips
about 4%). Many threads allocating at once serialise on cap's one counter:
JSON round trips on 8 threads 0.41-0.56 s with System, 6.0-6.1 s with Cap
(about 12x); 4 threads 0.92-1.0 s against 4.0-4.5 s. `agentic validate` on
the sample: 0.23 s both. No stable test is possible; owner question in the
PR.

## Green run (2026-12-13)

- rule_14 (heap_cap, page_check, extract_caps, extract_formats,
  confined_paths, fuzz_targets): 63 passed; am-extract 5 passed; am-app
  extract_cli 3 passed.
- `just supply-chain`: bans, licenses, sources ok on both graphs and
  fuzz/; cargo audit: no vulnerabilities (the existing allowed warnings).
- `just golden`: 17 passed.

## Review round 1 (two Opus reviewers, 2026-12-13) and fixes

Fixed:
- Operator cap (medium): pdf_oxide truncates a content stream past
  1,000,000 operators and reports it only in `take_structured_warnings()`;
  the child drains them after each page and refuses (`PageNotDecoded`).
  Test: `a_page_past_the_operator_cap_is_refused`.
- Tests could pass for the wrong reason (medium): LZW and RunLength cases
  (and chains ending in them, the Form and xref LZW cases) now accept only
  `MemoryLimit` at the heap limit; a control test shows the hand-built
  Brotli bomb (alone and after Flate) and the 60 MiB Flate stream decode
  whole when they fit (`the_bombs_decode_when_they_fit`).
- `assert_stopped` checks the size of a `PartialText` too.
- On a failed exit the parent aborts the stderr task and kills the
  child's process group (its pid taken at spawn).
- `TimedOut` and `OutputTooLarge` say "the file was refused".
- Docs: cap's concurrency gap worded exactly; the heap limit counts
  requested bytes (tiny allocations can cost several times more resident
  memory, which the watchdog bounds); `CHILD_HEAP_LIMIT` is fixed, so
  raising the caps far past the defaults can refuse legitimate files;
  plan names corrected.
- Timings: the five rule_14 suites run in about 13 s together (`-j 2`);
  no bomb case is near the 25 s assertion.

Not fixed, owner questions (high):
- Flate "partial recovery": a Flate stream that fails part-way (a cut or
  corrupt stream, or an allocation refused at the heap limit inside
  `read_to_end`) comes back as a shorter success when the part read looks
  like content; the page's text is cut short with no mark. And a refused
  or failed decode inside a `/Contents` array element, a Form XObject or a
  font is skipped. pdf_oxide reports these only through `log::warn!`.
  Closing them needs a capturing `log::Log` in the child (a direct `log`
  0.4 dependency; `log` is already in the graph through pdf_oxide), which
  is outside "only cap". Two ignored tests in `rule_14_page_check.rs` fail
  today (`a_cut_flate_stream_is_named_or_refused`,
  `a_form_refused_at_the_heap_limit_is_not_whole_text`).
- Server cost: about 12x slower for allocation-heavy work on 8 threads at
  once; the alternative is a separate extract binary declaring the
  allocator (an architecture change).

Round 2 waits for the owner's answers, so it reviews the final change.

## Owner answers (2026-12-13) and the stacked PR

Owner, verbatim: "(2) Add log 0.4 as a direct dependency; any warning or
error pdf_oxide logs during an extraction makes the result refused or
incomplete. (3) Don't accept the server slowdown. Build the separate
extract binary (cap allocator only there; the server keeps the system
allocator) in its own PR". Branch `feat/heap-cap`, stacked on
`feat/extract-binary` (PR 172).

- Allocator: declared only in `agentic-extract` (am-app
  `src/bin/agentic-extract.rs`) and its test build (am-e2e
  `src/bin/extract_child.rs`, same code), as `am_extract::child_heap()`,
  limited from the first allocation; `child::main` re-arms and probes as
  before. `agentic` keeps the system allocator. `xtask check-forbid` fails
  on `global_allocator` anywhere else, on the binary lacking it, and on
  the two files' code differing (unit tests first: red as a compile
  failure, `EXTRACT_BINARY`/`TEST_CHILD`/`allocator_findings` missing).
- log `=0.4.35`, no features; deny.toml bans the max_level features that
  drop warn. `am_extract::pdf_log`: the one logger, counts every warn and
  error record, never formats a message; fail closed when not installed
  or warn records are compiled or set out (`ReaderWarningsNotWatched`).
- pdf.rs: every page's content decoded first (a record names the page,
  `PageNotReadWhole`), then the text pass (a record refuses without a
  page, `DocumentNotReadWhole`: pdf_oxide's running header/footer
  detection reads every page on the first `extract_text`, traced
  2026-12-13: the cut Flate stream of page 2 logged during page 1's text).

### Red run (2026-12-13, before the pdf_log src change)

`rule_14_page_check` with the three new refusal variants only: 9 passed,
3 failed: `a_cut_flate_stream_is_named_or_refused` (whole `Text`, page 2
cut at 2,012 of 4,000 lines), `a_form_refused_at_the_heap_limit_is_not_whole_text`
(`Text("visible")`), `a_failing_contents_array_element_refuses_the_file_naming_the_page`
(`Text("first\f kept")`).

### Green (2026-12-13)

rule_14 suites 69 passed (the two formerly ignored tests included);
am-extract 7; am-app extract_cli 7; xtask 227.

### Measured: ordinary PDFs (docs/crate-notes/log.md)

51 PDFs: 44 read, 7 refused (`DocumentNotReadWhole`): six CJK and Hindi
licences (CID glyphs not mappable to Unicode: real missing characters)
and one product guide ("Dictionary used where Stream expected").

## Review round 2 (one Opus reviewer, 2026-12-13; last round)

cap's unsafe code, the limit from the first allocation, the logger (never
formats a message; fails closed), deny.toml and the parent's death
handling confirmed. Findings:
- Medium: the operator-cap refusal names `index + 1`, but pdf_oxide's
  warning carries no page and its first text call reads every page. Test
  added first (`an_operator_cap_on_a_later_page_never_names_an_earlier_one`,
  cap on page 3): it passed before any change (the cap is reported on its
  own page's call), so the code is kept; owner question in the PR.
- Low, fixed (test first, red: `PageNotDecoded { page: 0 }` believed): the
  parent believes the PDF refusals only for a PDF request and a page from
  1 to the page cap.
- Low, fixed: the log level is checked again before an answer.
- Low, not fixed (owner questions): the group kill after the child is
  reaped could reach a reused process group; the xtask allocator check
  stops accidents, not a deliberate bypass (`include!` of generated code,
  `#[path]` outside the crates, a dependency's allocator).
- Green: am-extract 7, rule_14 71.
