# cap 0.1.2

Pinned `=0.1.2`, default features (none on; `stats` and `nightly` off).
MIT OR Apache-2.0, no dependencies, last released 2023. Owner-approved
2026-12-13 (DR-345, option C; architecture Stack row and AD-30 note).
Used only by am-extract (`Heap`, `child_heap`, `child::main`) and
declared as the `#[global_allocator]` of the extract binary only:
`agentic-extract` (am-app `src/bin/agentic-extract.rs`) and its build for
the rule_14 tests (am-e2e `src/bin/extract_child.rs`, the same code). The
`agentic` server keeps the system allocator (owner, 2026-12-13); `xtask
check-forbid` fails on `global_allocator` anywhere else, and when the two
files' code differs.

## What it does

`Cap<H>` wraps an allocator `H` (here `std::alloc::System`) with two
atomics, `remaining` and `limit`. Every `alloc`, `alloc_zeroed` and growing
`realloc` first subtracts the requested size from `remaining`; if the old
value was smaller than the request it adds it back and returns null, so the
memory is never touched. `dealloc` and shrinking `realloc` add the size
back. `set_limit` moves `remaining` by the difference and refuses a limit
below what is already held. Sizes are the requested `Layout` sizes, not the
system allocator's real footprint: a 1-byte allocation takes 16 bytes in
macOS's tiny zone, so many tiny allocations can use several times their
count in resident memory. Non-heap memory (thread stacks, mapped files) is
not counted either. The memory watchdog (`max_child_memory`) bounds
resident memory; the heap limit bounds requested bytes, before they are
touched. On macOS `ps` goes on counting large freed blocks as resident: 40
pages sharing one 60 MiB stream hold 64 MiB live throughout (160 MiB at
most) while resident memory passes 2 GiB (measured 2026-12-28, pdf_oxide
0.3.82). So the watchdog can refuse a file the heap limit lets pass, never
the other way round.

A null return from the global allocator makes Rust's infallible paths
(`Vec`, `Box`, `String` growth) call `handle_alloc_error`, which writes
`memory allocation of N bytes failed` (then a `note: run with
RUST_BACKTRACE=1` line) to stderr and aborts (SIGABRT). Fallible paths
(`try_reserve`, and std's `Read::read_to_end`, which uses it) get an error
instead.

## How we use it

- The extract binary declares `static HEAP: am_extract::Heap =
  am_extract::child_heap();`: the limit holds from the process's first
  allocation, before `main`. Our crates
  keep `#![forbid(unsafe_code)]`: the attribute and a `static` need no
  `unsafe` on our side (checked by the first compile, 2026-12-13); the
  `unsafe impl GlobalAlloc` is inside cap.
- `am_extract::child::main(&HEAP)` sets `CHILD_HEAP_LIMIT` (512 MiB) again
  (a no-op) before it reads its request, then allocates a 64 KiB probe and checks that the
  count moved (the `Heap` it was given is the process allocator). Either
  failure exits with code 5 and no answer; the parent words it as a refused
  file.
- The parent (`parent.rs`) keeps the last 4 KiB of the child's stderr and
  reads it only for the allocation-failure line: a SIGABRT whose last line
  (but `note:` lines) is `memory allocation of N bytes failed` is
  `Refusal::MemoryLimit { cap: CHILD_HEAP_LIMIT }`. Every other death is
  `ChildFailed`. Nothing from stderr is passed on.
- A fallible allocation refused inside pdf_oxide (Flate and Brotli decode
  through `read_to_end`, which uses `try_reserve`) is an error, not an
  abort. For a page's own single content stream under Brotli, the page
  check refuses the file (`PageNotDecoded`). Flate's "partial recovery"
  (the part decoded so far returned as a success) and a refused decode
  inside a `/Contents` array element, a Form XObject or a font are reported
  by pdf_oxide only through `log::warn!`; since the owner's 2026-12-13
  decision the child counts those records (`am_extract::pdf_log`,
  docs/crate-notes/log.md) and refuses the file (`PageNotReadWhole` naming
  the page, or `DocumentNotReadWhole`; `rule_14_page_check.rs`).

## Unsafe code review (2026-12-13, all 478 lines of `src/lib.rs`)

- `alloc`, `alloc_zeroed`: `fetch_sub(size, Acquire)`; on an old value
  below `size` the subtraction wraps, the call returns null and
  `fetch_add` restores it. Correct on one thread.
- **Concurrency gap.** Between that wrapping `fetch_sub` and its restoring
  `fetch_add`, `remaining` holds a huge value. Another thread allocating in
  that window passes the check even past the limit; if its request was
  larger than what was left, the restore leaves `remaining` wrapped: no
  allocation by any thread is checked until enough is freed to bring it
  back (in effect the rest of a parse), and `allocated()` spins while it is
  wrapped. The extract
  child runs its parse on one thread (calamine, zip, csv and encoding_rs
  spawn none; pdf_oxide 0.3.82's text path starts threads of its own from
  256 pages, one for each 128 pages and at most 8, only while it looks for
  repeated heads and feet, which `am_extract::pdf` turns off with
  `RunningArtifacts::Off`, story 5.35; pdf_oxide's `parallel`
  feature, the only rayon path we could reach, is off; jpeg-decoder's rayon
  runs only when images are decoded, which the text path does not do,
  rule_14_heap_cap.rs; `ps -M` sampled during 500-page PDF, 64 MiB zip,
  xlsx and csv parses showed one thread throughout), so the window cannot
  be raced there. No other process uses cap.
- `realloc`: grow checks only the difference; shrink adds the difference
  back only on success; `Layout::from_size_align_unchecked(new_s,
  old_l.align())` is the same layout the `GlobalAlloc` contract already
  requires of the caller. No other unsafe code; `stats` (off) adds two more
  atomics; `nightly` (off) implements the unstable `Alloc` trait.
- `set_limit` loops on `compare_exchange`; with the limit lowered it
  subtracts first and undoes it if the old value was too small. Called once,
  in the child, before any other thread could exist.

## Cost in the server process (measured 2026-12-13, Apple M4 Pro, release)

Kept for the record: these numbers are why the owner moved the allocator
out of `agentic` into its own extract binary ("Don't accept the server
slowdown", 2026-12-13). The server no longer pays any of it.

Each allocation and free adds one atomic read-modify-write on one shared
counter.

- One thread, 20 million 64-byte alloc/free pairs: 355 ms both ways
  (System 354-363 ms, Cap 339-364 ms).
- One thread, 320 serde_json parse-and-print round trips of a 2 MB
  document: System 2.42-2.46 s, Cap 2.50-2.58 s (about 4%).
- The same 320 round trips spread over threads (System / Cap): 2 threads
  1.8-2.8 s / 3.3-3.4 s; 4 threads 0.92-1.0 s / 4.0-4.5 s; 8 threads
  0.41-0.56 s / 6.0-6.1 s. Allocation-heavy work on many threads at once
  serialises on the counter's cache line: about 12 times slower at 8
  threads.
- `agentic validate --template templates/samples/company-a`, 30 runs:
  0.23 s both ways (single-threaded, little allocation).

No stable test is possible for this (timing); the numbers are in the PR.

## Do not

- Do not enable `stats` or `nightly`, or bump the version, without the
  owner (Stack pin).
- Do not set a limit anywhere but `am_extract::child::main`, and do not let
  the child start a thread while the limit is set (the concurrency gap
  above). Do not enable pdf_oxide's `parallel` feature, set its
  `RunningArtifacts` to anything but `Off`, or call any rayon API in the
  child. `rule_14_long_pdfs.rs` reads 300 pages and fails if pages are read
  ahead.
- Do not call `child::main` with any `Heap` but the binary's
  `#[global_allocator]` (it fails closed if you do).
