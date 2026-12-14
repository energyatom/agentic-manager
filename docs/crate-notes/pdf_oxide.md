# pdf_oxide 0.3.78

Pinned `=0.3.78`, `default-features = false` (MIT OR Apache-2.0). The
defaults, `icc` (qcms) and `legacy-crypto` (md-5), are off. A PDF encrypted
with the legacy RC4/MD5 scheme is refused as unreadable. Used only in
`am-extract/src/pdf.rs` (story 4.6), inside the `agentic-extract __extract` child.

## What we use

- `PdfDocument::from_bytes(Vec<u8>)`, `page_count()` (checked against the
  page cap before any text is extracted) and `extract_text(page_index)`
  per page, with the deadline checked before each page.
- Pages joined with a form feed between them. A document whose text is
  only whitespace is `NoTextLayer` (a scan without OCR).
- The page check (DR-345): `extract_text` returns an empty page, not an
  error, when the page's content stream fails to decode
  (`extract_spans_raw` logs and returns no spans). So before each page the
  child calls `get_page_content_data(index)`, which returns that failure as
  an error (a single content stream, or a `/Contents` reference that cannot
  be loaded) and caches the decoded bytes `extract_text` reads next: an
  error refuses the file (`PageNotDecoded { page }`). A page that decodes
  but gives no text is listed in `PartialText` (or the document is
  `NoTextLayer`). `get_page_content_data` clones the bytes: one more copy
  of the page's content for a moment, inside the heap limit.
- Reader warnings (owner, 2026-12-13): an element of a `/Contents` array
  that fails is skipped, a Form XObject, font or other resource that fails
  is skipped, a Flate stream is cut short by "partial recovery", a CID
  font's glyph that cannot be mapped to Unicode is dropped; pdf_oxide
  reports these only through `log::warn!` / `log::error!` (0.3.78 has about 240
  warn and 19 error sites), not in `structured_warnings()`.
  The child counts every warn and error record (`am_extract::pdf_log`, the
  process's one logger; messages are never formatted). Every page's
  content is decoded first, in order: a record then refuses the file
  naming the page (`PageNotReadWhole`). The text pass (`extract_text`)
  reads more than its page: on its first call its running header and
  footer detection reads every page with their fonts and Forms, so a
  record there refuses the file without a page (`DocumentNotReadWhole`),
  as does one while the document opens. Measured on ordinary PDFs: see
  docs/crate-notes/log.md.
- Reading order: with two even columns the left column reads whole before
  the right one (`fixtures/extract/two-column-public-domain.pdf`). A short
  line below the end of the other column is placed after it, as a
  full-width line.

## Graph

Even with defaults off, its required dependencies include `office_oxide`
(an office-format reader crate), `image`, `taffy`, `brotli`, `regex`,
`chrono`, `env_logger` and `rayon`: 70 new packages with calamine and zip.
`office_oxide` 0.1.17 (MIT OR Apache-2.0) is a required dependency: no
feature of pdf_oxide 0.3.78 removes it (checked 2026-12-13). None is
called by us: no docx, pptx or xlsx-to-text reader runs (AD-30).
cargo audit warns that `chrono` and `ttf-parser` are unmaintained (warnings
only).

## Do not

- Do not turn on `rendering`, `ocr`, `ml`, `tsa-client`, `signatures` or
  any feature that adds network (`ureq`) or OCR.
- Do not call its office converters (`from_docx`, `from_pptx`, ...).

## Decompression limits in 0.3.78 (checked 2026-12-13, story 4.6)

- `create_decoder` maps each filter name to a decoder; every stream
  pdf_oxide decodes (content, Form XObject, image, font, object and xref
  streams, each stage of a filter chain) goes through it.
- `FlateDecoder::default()` reads `PDF_OXIDE_MAX_DECOMPRESS_MB` (MiB) and
  decodes through `take(limit)`: the limit stops decompression in the
  stream, and reaching it is an error. The parent sets it on the extract
  child from the expansion cap (`am_extract::flate_limit_mib`: 64 at the
  default cap). The limit is per stream and per chain stage, not a total
  for the document.
- `LZWDecode` (weezl, then its own decoder), `RunLengthDecode` and
  `BrotliDecode` read to the end with no limit, and nothing lets a caller
  pass one (`ParserOptions` limits apply only to `decode_stream_with_options`,
  which the document's own paths do not call). `ASCIIHexDecode` and
  `ASCII85Decode` expand at most 4 times their input.
- Image filters (checked 2026-12-13): in the `StreamDecoder` path,
  `DCTDecode`, `JPXDecode`, `JBIG2Decode` and `CCITTFaxDecode` copy their
  input unchanged; text extraction skips image XObjects and inline images;
  the real image decoders run only from `extract_images`, `classify_page`,
  `to_markdown` and `to_html`, which we do not call.
  `rule_14_heap_cap.rs` (`image_filters_are_not_decoded_on_the_text_path`)
  draws a 65,000 x 65,000 image under each filter, as an XObject and
  inline, and fails if a version bump starts decoding them.
- DR-345 (owner, 2026-12-13): every path is bounded in total by the extract
  child's hard heap limit (`am_extract::CHILD_HEAP_LIMIT`, 512 MiB;
  docs/crate-notes/cap.md). LZW and RunLength grow `Vec`s and abort the
  child at the limit (`MemoryLimit`); Flate and Brotli read through
  `read_to_end`, whose refused allocation is an error: `PageNotDecoded`
  for a page's own single content stream, except that Flate's "partial
  recovery" (`decoders/flate.rs`, `looks_like_real_stream`) returns the
  prefix as a success, and failures in `/Contents` array elements, Form
  XObjects and fonts are skipped; each logs a warning, which refuses the
  file (above). The
  memory watchdog stays as a second layer.
- Operator cap: a content stream past 1,000,000 operators is truncated and
  reported as `OperatorCapExceeded` in `take_structured_warnings()`; the
  child drains them after each page and refuses the file
  (`PageNotDecoded`). The bail-out after 1,024 consecutive parse errors
  logs a warning, which refuses the file.
- Heap measured 2026-12-13 (cap's `stats` in a scratch build, not
  shipped): a 500-page PDF giving 55 MB of text peaks at 345 MiB with its
  27 MiB input; one page with a 60 MiB vector content stream at 309 MiB;
  a 500-page, 1,000-words-a-page PDF at 26 MiB.

## Warnings that mark instead of refusing (DR-351, 2026-12-14)

Owner, 2026-12-14: truncation and resource warnings refuse, as built; a
missing-character warning keeps the text, marked "incomplete: some
characters couldn't be decoded"; a Type0 font with no ToUnicode keeps the
text, marked "incomplete: text may be inaccurate (font has no character
map)" (both marks can apply). Owner, 2026-12-14, later: "Mark that warning
"incomplete: part of the file may not have been read" instead of refusing.
Keep refusing real resource and truncation failures and the corrupt-object
case, and keep the missing-page check" (the warning is `object` 291 below;
any mark can apply with the others). `am_extract::pdf_log` tells the sites apart
by the record's static metadata only (level Warn, `module_path_static`,
`line`, target equal to the module path), never by its message. The sites,
read in 0.3.78's source:

| Site | Warning | Class |
|---|---|---|
| `fonts::font_dict` 4882 | a CID "could not be mapped to Unicode" (U+FFFD, then dropped) | missing character |
| `fonts::unicode_decode` 194 | a code "is not a valid Unicode code point" ("?" in its place) | missing character |
| `fonts::font_dict` 1091 | a Type0 font "has no ToUnicode entry!" (CIDs then read as code points) | no character map |
| `object` 291 | "Dictionary used where Stream expected, treating as empty stream" | part of the file may not have been read |
| every other warn, any error | resource, truncation, corrupt object (`document` 3679), ... | refuse |

`object` 291 is not a resource failure (PR 183 called it one; that was
wrong): `decode_stream_data` met a dictionary where it expected a stream
and returned no bytes. In the Hindi licence the caller is the writing-mode
probe (`fonts::font_dict` ~2347), which decodes every non-name font
`/Encoding` as a stream; its fonts have an inline `/Encoding /Differences`
dictionary, which `parse_encoding` still applies, so the text is whole. A
page whose `/Contents` is a dictionary reaches the same line: the page
gives no text and the missing-page check names it beside the mark. Any
other caller's loss is not visible to us, hence the owner's wording. Expect the mark often: any font whose
`/Encoding` is an inline dictionary (common in LaTeX and word-processor
output) logs 291 with nothing lost, and static metadata cannot tell that
case from a real loss. The mark is for the file, not a page: a 291 during
page N's content decode (one `/Contents` array element that is a
dictionary) no longer refuses naming page N; the page is named only if it
gives no text.

On a version bump, re-read these lines: a moved line refuses again (fail
closed). For 4882, 1091 and object 291 `rule_14_page_check`'s mark tests
then turn red;
no hand-built PDF reaches 194 (pdf_oxide maps an invalid code to U+FFFD
before it in the paths we found), so only the `pdf_log` unit test names it
and a moved 194 would refuse silently. Still silent: a
ToUnicode miss in a non-Identity Type0 font becomes U+FFFD at `debug!`
(font_dict ~4334), never seen by the logger, so that loss is unmarked.

Measured 2026-12-14 on the 51 ordinary PDFs of `docs/crate-notes/log.md`:
42 text, 2 no text layer, 5 kept and marked (Chinese x3: missing
characters; Japanese and Korean: no character map), 2 refused (the Hindi
licence and the ENERGY STAR guide: `object` 291 "Dictionary used where
Stream expected"; the guide also `document` 3679, a corrupt object read as
Null).

Remeasured 2026-12-14 after the `object` 291 mark: 50 read (42 text, 2 no
text layer, 6 kept and marked: the five above and the Hindi licence, "part
of the file may not have been read", no page missing), 1 refused (the
ENERGY STAR guide, `document` 3679, a corrupt object). `rule_14_page_check`
reads the Hindi licence from `/Library/Documentation/License.lpdf` when it
is present (skipped elsewhere, e.g. Linux CI); Apple's PDF is never copied
into the repo.
