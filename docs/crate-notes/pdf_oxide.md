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
  `ASCII85Decode` expand at most 4 times their input. The image filters
  (`DCTDecode`, `JPXDecode`, `JBIG2Decode`, `CCITTFaxDecode`) were not
  checked for a limit.
- Those paths are stopped only by the parent's memory watchdog, which is
  soft on macOS: owner must-close before v0.1.
