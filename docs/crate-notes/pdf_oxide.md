# pdf_oxide 0.3.82

Pinned `=0.3.82`, `default-features = false` (MIT OR Apache-2.0). The
defaults, `icc` (qcms) and `legacy-crypto` (md-5), are off. A PDF encrypted
with the legacy RC4/MD5 scheme is refused as unreadable. Used only in
`am-extract/src/pdf.rs`, `pdf_mend.rs` and `pdf_warnings.rs` (story 4.6),
inside the `agentic-extract __extract` child.

Bumped from 0.3.78 in story 5.35 (owner, 2026-12-28; DR-490). 0.3.78
panicked on 143 fuzz inputs, all for one reason: to find an object's header
it cut a string at a byte that can fall inside a multi-byte character
(`document.rs` 25363). 0.3.82 reads headers as bytes. The hand-written
cases, one for each place that called it, are in
`crates/am-e2e/tests/trust/support/wrapped_headers.rs`.

## What we use

- `PdfDocument::from_bytes(Vec<u8>)`, `page_count()` (checked against the
  page cap before any text is extracted) and `extract_text(page_index)`
  per page, with the deadline checked before each page.
- `extract_text_filtered(page_index, {}, {})` in its place, for a file whose
  catalog has `/OCProperties` (layers): 0.3.82's `extract_text` leaves out
  text in a layer the file turns off and says nothing; 0.3.78 kept it. With
  nothing excluded every layer counts as on, so the filtered call keeps that
  text and its result is the one used. But a membership rule can show text
  because a layer is off, and that call leaves it out. Such rules are written
  again first (Silent losses, below); to be sure, the page's runs
  are read twice through `extract_spans_filtered_with_reading_order`
  (`ContentStream`), as the file sets its layers (both sets empty) and with
  every layer on (one ink no page uses excluded): a run only the first has
  refuses the file (`DocumentNotReadWhole`). The filtered call skips the
  passes for crossing columns, article threads, vertical writing and
  mixed-direction lines, so other files do not take it.
- Pages joined with a form feed between them. A document whose text is
  only whitespace is `NoTextLayer` (a scan without OCR).
- `PageReadOptions` (new since 0.3.78), both set away from their defaults:
  - `RunningArtifacts::Off`. The default looks for repeated heads and feet
    by reading the whole document on the first call, and from 256 pages does
    so on threads of its own (one for each 128 pages, at most 8). The
    child's heap limit holds for one thread only (docs/crate-notes/cap.md).
    Off, no thread starts and a page read reads that page alone.
    `extract_text` keeps repeated heads and feet in either mode
    (`include_artifacts` is true), as 0.3.78 did.
  - `ClippedText::Keep`. The default leaves out text a clip hides and says
    nothing; 0.3.78 kept it.
- The page check (DR-345): `extract_text` returns an empty page, not an
  error, when the page's content stream fails to decode. So before the text
  the child calls `get_page_content_data(index)` for each page, which returns
  that failure as an error: it refuses the file (`PageNotDecoded { page }`).
  A page that decodes but gives no text is listed in `PartialText` (or the
  document is `NoTextLayer`). `get_page_content_data` clones the bytes: one
  more copy of the page's content for a moment, inside the heap limit.
- Reader warnings (owner, 2026-12-13): what fails inside a page (an element
  of a `/Contents` array, a Form XObject, a font) is skipped, not an error.
  pdf_oxide reports it through `log::warn!` / `log::error!`, through
  `take_structured_warnings()`, or both. The child hears both after opening,
  after each page's content and after each page's text
  (`am_extract::pdf_log`, `am_extract::pdf_warnings`): anything unlisted
  refuses the file, naming the page while its content decodes
  (`PageNotReadWhole`), and without a page at opening or in the text pass
  (`DocumentNotReadWhole`: fonts and Form XObjects are shared by pages).
  Measured on ordinary PDFs: docs/crate-notes/log.md.
- Reading order: with two even columns the left column reads whole before
  the right one (`fixtures/extract/two-column-public-domain.pdf`). A short
  line below the end of the other column is placed after it, as a
  full-width line.

## Graph

Even with defaults off, its required dependencies include `image`, `taffy`,
`brotli`, `regex` and `jiff`. 0.3.82 no longer brings `office_oxide`,
`env_logger`, `fax`, `stringprep` or a second `weezl`. It needs `jiff` 1.0.1
or later; the workspace pinned its own time library at 1.0.0, so that pin
moved to 1.1.1 with it. Its `build.rs` (new; 18 lines) reads two feature variables and sets
one cfg; the owner accepted it (2026-12-28).

## Do not

- Do not turn on `rendering`, `ocr`, `ml`, `tsa-client`, `signatures` or
  any feature that adds network (`ureq`) or OCR.
- Do not call its office converters (`from_docx`, `from_pptx`, ...).
- Do not read a document with `RunningArtifacts::Lazy` or `Document`.

## Decompression limits in 0.3.82 (checked 2026-12-28, story 5.35)

- `decompression_limit()` reads `PDF_OXIDE_MAX_DECOMPRESS_MB` (MiB). The
  parent sets it on the extract child from the expansion cap
  (`am_extract::flate_limit_mib`: 64 at the default cap). It now covers every
  filter on our path that expands: `FlateDecode`, `LZWDecode`,
  `RunLengthDecode`, `BrotliDecode`. (In 0.3.78 it covered Flate only.) A
  filter chain's stages are added together (at most 16 filters), and so are
  the streams of one page's `/Contents` array.
- Past it, a stream is an error (`PageNotDecoded` for a page's own content).
  A `/Contents` array is instead cut there: the part read so far is returned
  as a success and only a structured warning says so, so the file is refused
  as `PageNotReadWhole`.
- It is not a total for the document. That is bounded by the child's hard
  heap limit (`am_extract::CHILD_HEAP_LIMIT`, 512 MiB, DR-345), the deadline
  and the memory watchdog. Few files reach the heap limit now, because
  decoded pages are no longer all kept: the tests use one page showing a
  60 MiB string (`extract::pdf_long_string`), whose records do not fit.
- Image filters: the text path does not decode images.
  `rule_14_heap_cap.rs` (`image_filters_are_not_decoded_on_the_text_path`)
  draws a 65,000 x 65,000 image under each filter, as an XObject and
  inline, and fails if a version bump starts decoding them.
- Operator cap: a content stream past 1,000,000 operators is truncated and
  reported as `OperatorCapExceeded` in the structured warnings; the child
  refuses the file (`PageNotDecoded`).
- Heap measured 2026-12-28 with a counting allocator in a scratch build
  (0.3.78's figure for a similar file in brackets): 500 pages giving 61 MB of
  text peak at 175 MiB (345); one page of 900,000 drawing operators at
  204 MiB (309); 500 pages of 1,000 words at 26 MiB (26).

## Warnings that mark instead of refusing (DR-351, 2026-12-14)

Owner, 2026-12-14: truncation and resource warnings refuse, as built; a
missing-character warning keeps the text, marked "incomplete: some
characters couldn't be decoded"; a Type0 font with no ToUnicode keeps the
text, marked "incomplete: text may be inaccurate (font has no character
map)" (both marks can apply). Owner, 2026-12-14, later: "Mark that warning
"incomplete: part of the file may not have been read" instead of refusing.
Keep refusing real resource and truncation failures and the corrupt-object
case, and keep the missing-page check" (a dictionary read as a stream).
Owner, 2026-12-28 (story 5.35): three more mark, so that no file 0.3.78 read
is refused for them. Two are new in 0.3.82 (`unicode_decode` 79, `document`
9080). The third, `font_dict` 1220, was in 0.3.78 at line 390 and refused
there; 0.3.82 reaches it on ordinary files where 0.3.78 did not.

Log records (`am_extract::pdf_log`) are told apart by static metadata only
(level Warn, `module_path_static`, `line`, target equal to the module path),
never by their message:

| Site in 0.3.82 (0.3.78) | Warning | Class |
|---|---|---|
| `fonts::unicode_decode` 71 (194) | a code "is not a valid Unicode code point" ("?" in its place) | missing character |
| `fonts::unicode_decode` 79 (new) | a code "is a Unicode noncharacter" ("?" in its place) | missing character |
| `fonts::font_dict` 2620 (1091) | a Type0 font "has no ToUnicode entry!" | no character map |
| `fonts::font_dict` 1220 (390) | an embedded font's "TrueType cmap extraction failed"; a control code shown in it then reads as nothing | no character map, and missing character |
| `object` 337 (291) | an object "is a dictionary where a stream is expected; read as an empty stream" | part of the file may not have been read |
| `document` 9080 (new) | an object "has no endobj"; it is read up to the next object's header | part of the file may not have been read |
| every other warn, any error | resource, truncation, corrupt object, ... | refuse |

Structured warnings (`am_extract::pdf_warnings`) have no such metadata, so
they are told apart by category and by the fixed words pdf_oxide puts at an
end of the message that the file cannot reach. The message is not kept:

| Category | Words | Class |
|---|---|---|
| `ToUnicodeMissing` | ends "extracted as U+FFFD" | missing character |
| `ToUnicodeMissing` | ends "which is a guess" or "has no ToUnicode entry!" | no character map |
| `SpecViolation` | the whole dictionary-as-stream message | part of the file may not have been read |
| `SpecViolation` | starts "a link's /A is not a usable action and is dropped: " | no loss (the link's text is read) |
| `Layout` | ends "; they were kept, flagged as clipped" | no loss (text outside a form's box, kept) |
| `NoTextLayer` | any | no loss (our page check says it) |
| `OperatorCapExceeded` | any | refuse, naming the page |
| everything else | text too small to see, a cut `/Contents`, warnings dropped past 1,000, ... | refuse |
| any | a list of 1,000 or more: pdf_oxide can drop the next one without a note | refuse |

On a version bump, re-read these lines and words: a moved line or a changed
message refuses again (fail closed). `rule_14_page_check`'s mark tests turn
red for all but `unicode_decode` 71 and 79, which no hand-built PDF
reaches: only the `pdf_log` unit tests name them.

Changed by 0.3.82: a CID that cannot be mapped is no longer logged, only a
structured warning; and an inline `/Encoding` dictionary is no longer probed
as a stream, so the "part of the file" mark no longer appears on ordinary
files (it did on any font with inline `/Differences`).

## Silent losses we read around (story 5.37)

pdf_oxide 0.3.82 leaves this text out with no error, log record or structured
warning. `am_extract::pdf_mend` looks for it before the file is read, and
`am_extract::pdf` reads it whole or refuses the file, naming the reason
(`Refusal::TextMayBeMissing`: encrypted, damaged, too large). Each case has a
hand-built PDF in `rule_14_silent_losses`.

| What is lost | Why | What we do |
|---|---|---|
| Text under a membership rule (`/OCMD`) that hides it with every layer on: `/AllOff`, `/AnyOff`, a `/VE` with `/Not`. New in 0.3.82; the file need not declare layers | `check_ocg_excluded` follows the rule | Name a rule with no layer in its place, which always shows its text |
| The same rule written in the content itself, or named there by its object number, which the format does not allow | the same | Refuse, naming the page; in a form, the file |
| A Form XObject whose `/Subtype` is an escaped name (`/F#6frm`), an indirect object, or follows a string holding another `/Subtype`. Also in 0.3.78 | `is_form_xobject` peeks at the raw bytes | Write the form again with `/Subtype /Form` first |
| A Form XObject that shows text, but whose `/Resources` has no `/Font` and no `/XObject`: the font is set before the form is drawn, or by an `/ExtGState`. Also in 0.3.78 | taken for a form with no text | Write the form again with a copy of the resources that has an empty `/Font` |
| A text block in a stream over 256 KB with `ET` in a string, a font name or a comment. Also in 0.3.78 | the stream is searched for `BT` ... `ET`, not parsed | Read the page a second way, which parses it; refuse if that lacks a character the first way has |
| The same in what an annotation or a form field shows (`/AP`) | read by an extractor that cannot be told to parse | Refuse when an `ET` standing as a word is not the operator (also the few, as in `(10 am ET)`, that the search passes over) |

The first, third and fourth rows hold for what annotations and form fields show
too.

`ET` is taken for the operator when it starts the stream or follows a space or
one of `) > ] } / %`, and ends the stream or is followed by a space or one of
`( < [ / %`. So `(10 am ET daily)` loses its text block and `(10 am ET)` does
not.

The objects are added in memory as an incremental update (ISO 32000-1
§7.5.6); the file on disk is not written. The mended file is looked through
again, and refused unless each object reads back as written, the page count is
the same and nothing is left to mend. A file that does not say where its
table is cannot be mended, nor can an encrypted one whose objects to write hold
a string or a stream; both are refused. An object to be mended is loaded once
more first and what the library says about it is heard: written again as the
library repaired it, a damaged one would raise no warning later.

What the code leans on, to check on a version bump:

- the 256 KB threshold (`TEXT_PRESCAN_MIN_BYTES` in `content::parser`);
- an ink to leave out makes the library parse a long stream in full;
- a rule that names no layer shows its text;
- a later object wins over an earlier one with the same number.

## Still silent (stories 5.35 and 5.37)

Text pdf_oxide leaves out with no error, log record or structured warning,
so the file can come back as whole text:

- In 0.3.78 too: text placed wholly outside the page's box (a viewer does
  not show it either).
- A Form XObject with no `/Subtype` at all, which the format requires.
- From the source, not run: what an annotation shows when its form has no
  `/Resources` of its own, or when `/N` refers to a separate object that lists
  the states.
- In 0.3.78 too (from the source, not run): text with an `/ActualText`. The
  replacement is given in place of the characters drawn, as the PDF format
  asks, so what is shown and what is read can differ.
