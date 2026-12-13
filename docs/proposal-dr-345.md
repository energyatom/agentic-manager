# DR-345: bounding PDF expansion in the extract child — costed proposal (architect, 2026-12-13)

Proposal only. Nothing built, no AD changed. Line (c) of DR-345 (a page silently dropped at the Flate limit) is handled elsewhere and is not costed here.

## Comparison

| | 0. Do nothing more | A. Refuse LZW / RunLength / Brotli (own scanner) | B. Total expansion budget (own capped reader) | C. Hard heap cap (`cap` crate) | Image filters |
|---|---|---|---|---|---|
| Closes | nothing new | (b) for LZW, RL, Brotli | part of (a) | (a) and (b): every Rust heap allocation in the child, every path | nothing to close in 0.3.78 (see below) |
| Stays open | (a), (b): only the RSS watchdog, which is soft on macOS | (a) entirely; gaps where the scanner reads the file differently from pdf_oxide | gaps where pdf_oxide makes copies the model does not count; needs A for LZW/RL/Brotli | non-heap memory (thread stacks, about 10% allocator overhead); the refusal says "memory limit", not "expanded too large" | becomes a gap only on a pdf_oxide bump |
| Sound? | no | partly | no (a model of pdf_oxide internals) | yes for the heap (verify the two unverified items) | yes, checked in source |
| Product / test lines | 0 / 0 | 250–350 / 300–400 | 400–600 / 400 (plus A) | 40–60 / 150–250 | 0 / 30–50 |
| Agent time, review | — | about 1 day, 2 rounds, security review of the tokenizer | about 2 days plus A, 2 rounds | 2–4 h, 2 rounds, read `cap`'s ~200 lines of unsafe code | under 1 h, inside C's PR |
| New crate | none | none | none (uses pdf_oxide's public `FlateDecoder::with_limit`) | `cap` 0.1.2, MIT OR Apache-2.0, no dependencies (crates.io, checked today) | none |
| AD / Stack change | none, but DR-345 says must-close before v0.1 | AD-30 note (filters refused) | AD-30 note | Stack row for `cap`; AD-30/AD-13 note (heap cap in the child); allowed-dependency table: am-app → cap | crate-notes only |

## What I checked in pdf_oxide 0.3.78 (source in ~/.cargo/registry)

- Filter names come only from a direct `/Filter` name or array of names (`object.rs extract_filter_names`). A `/Filter` given as an indirect reference, or array entries that are references, gives **no** filter: the raw bytes are returned, so nothing expands. Names reach the decoder after the lexer resolves `#xx`; `normalize_filter_name` accepts full names, the abbreviations (`LZW`, `RL`, `Fl`, …) and any case (`lzwdecode`).
- **Image filters**: in the `StreamDecoder` path every stream goes through, `DCTDecode`, `JPXDecode`, `JBIG2Decode` and `CCITTFaxDecode` copy their input unchanged (no expansion). Text extraction skips Image XObjects (`is_form_xobject`) and ignores inline images (BI/ID/EI). Real image decoding (`image`, `jpeg-decoder`, `ccitt::decode`) is reached only from `extract_images`, `classify_page`, `to_markdown` and `to_html`. We call only `from_bytes`, `page_count` and `extract_text`. So in 0.3.78, image filters on the text path expand at most 1×, even on a content stream labelled DCTDecode. The work needed is a regression test plus a crate-notes line, so a version bump is caught.
- LZW (weezl, then its own fallback decoder), RunLength and Brotli read to the end with no limit. LZW can expand about 2,700× and Brotli far more, so a 32 MiB input reaches tens of GiB. No C code is in pdf_oxide's graph on macOS (Cargo.lock in s46: zlib-rs uses `rust-allocator`; brotli and weezl are pure Rust). pdf_oxide calls no `mmap` and no `libc::` outside `ffi.rs`.
- Copies that a budget would have to model: one decoded `/Contents` stream per array entry (the same stream 1,000 times means 1,000 copies in one `combined` Vec); `page_content_cache` holds 64 pages and hands out clones; the object cache (64 MB) and a 50 MiB Form cache; ObjStm members decoded at open.

## Option notes (adversarial)

**A. Refuse filters.** Two layers are needed. (1) A raw tokenizer runs before `from_bytes`, because the xref stream and any ObjStm holding the catalog are decoded during open. It handles names with `#xx`, strings, comments and dicts, and skips stream bodies (otherwise "/RL" turns up by chance in binary data, about once per 100 MB). (2) After open, a walk over `all_object_ids()` / `load_object` checks each object's `/Filter` through pdf_oxide's own object model. That walk covers objects inside object streams, encrypted object streams (pdf_oxide decrypts them; stream dicts are never encrypted) and objects found by lenient xref recovery. Use an allow-list (Flate, AHx, A85 and image names, exact case), not a deny-list, so new aliases fail closed. Exempt `/Subtype /Image` streams (never decoded for text).
- Open: a parser differential in layer (1). A wrong or indirect `/Length`, a fake `endstream` or recovery that pdf_oxide performs and we do not can hide a dict from the pre-open scan.
- Open: old revisions of incrementally updated files can cause false refusals.
- Open: all of (a).
- False refusals of real documents: LZW in content or font streams is mostly in PDF 1.0–1.2-era files (pre-2000 archives, some fax and scanner software). RunLength appears mainly in images, which are exempt. Brotli is a recent proposal and close to unused. I estimate well under 1% of real files (unverified, no corpus counted).

**B. Total budget.** Decode every non-image stream ourselves, capped at the remaining budget, counting each `/Contents` reference and each Form use. Counting Form `Do` calls means parsing content streams, which reimplements part of the interpreter. It doubles decode CPU inside the 30 s limit. It bounds what goes **into** pdf_oxide, not pdf_oxide's memory (2–3 copies per page plus caches), so it is not sound. It needs A for LZW/RL/Brotli. Not recommended.

**C. Hard heap cap.**
- What macOS offers (verified on this Mac, macOS 27.2.1, arm64): `setrlimit` for RLIMIT_DATA, RLIMIT_AS and RLIMIT_RSS is refused with EINVAL (`ulimit -d/-v/-m`), and a 1 GiB allocation still succeeds. Jetsam and footprint limits are private API (unverified for this version). An RSS watchdog misses compressed memory: zero-filled pages compress, which is how 4–12 GiB went unseen. So no OS cap is available.
- How C works: a counting global allocator, `cap::Cap<System>`, in `agentic`'s `main.rs`. It is unlimited in server mode and set (for example to 512 MiB) as the first act of `__extract`. Every Rust heap allocation (all of pdf_oxide, weezl, brotli, zlib-rs, Vec growth inside a decoder) is checked **before** memory is touched, so decompression stops in-stream at a process total. That is (a) and (b) together, including paths nobody modelled.
- An over-limit `Vec`/`Box` makes Rust abort (SIGABRT). The parent maps that death to `MemoryLimit`. Other aborts would share that wording, unless stderr carries Rust's "memory allocation of N bytes failed" line, which the parent could read.
- pdf_oxide uses `try_reserve` only in ccitt code, which is off the text path. A failed try-allocation elsewhere would become an error, not growth.
- Unverified (1): that `#[global_allocator]` compiles under `#![forbid(unsafe_code)]`. The unsafe code is inside `cap`, and our side declares a static only. Check in the story's first compile; if it fails, ask the owner.
- Unverified (2): the overhead of one atomic per allocation in the server process. Expected to be negligible; measure it. The App-Sandboxed `agentic-extract` copy (story 16) inherits the allocator for free.
- `cap` was last released in 2023 and has about 2.8M downloads. It is small enough to review line by line.
- Keep the Flate env limit (a clear per-stream refusal) and the watchdog (second layer).

**0. Do nothing / patch nothing.** We never patch or fork dependencies. Upstream may add limits later. A sharper watchdog (phys_footprint through `/usr/bin/footprint`) still acts only after the fact, a 50 ms tick can overshoot by hundreds of MB, and it does not meet the owner's "stop in-stream".

## Recommendation (one)

**C, with the image-filter regression test, keeping the per-stream Flate limit and the watchdog. Not A or B.**
- C is the only option that bounds total memory on every path, whatever pdf_oxide does inside. It is the smallest change (about 50 product lines), and it adds one no-dependency MIT/Apache crate.
- A and B are hundreds of lines of security-critical PDF parsing that model pdf_oxide's internals. They still leave differential gaps and refuse some real files.
- If the owner later wants a worded "uses a compression this app does not read" refusal, A's layer (2) alone (about 80 lines, post-open walk) can be added on top of C. It would be a clearer message, not a security bound.

**What it means for 4.7:** land C as its own small PR (am-app `main.rs` and am-extract only), **before 4.7 merges**. 4.7 is the first story that calls the extractor from runs. This needs a REPLAN through Sofia first: a Stack row for `cap` 0.1.2, a one-line AD-30/AD-13 note (the extract child runs under a hard heap cap set at start), and am-app → cap in the dependency table. DR-345 (a) and (b) would then close; (c) stays its own line. 4.7's own scope does not change, and 4.7 can start in parallel because nothing calls the extractor until it merges.
