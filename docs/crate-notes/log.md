# log 0.4.35

Pinned `=0.4.35` (the version pdf_oxide already compiled), no features
(`std` comes from other crates; no `max_level_*` or
`release_max_level_*`). MIT OR Apache-2.0. Owner, 2026-12-13: "Add log 0.4
as a direct dependency; any warning or error pdf_oxide logs during an
extraction makes the result refused or incomplete." Used only by
am-extract's `pdf_log` module, in the extract child.

## How we use it

- `pdf_log::watching()` installs one static `log::Log` with `set_logger`
  (once per process) and sets the maximum level to `Warn`, so info, debug
  and trace records are never built. It returns false, and every PDF is
  refused (`ReaderWarningsNotWatched`), when another logger was installed
  first, or the run-time or compiled maximum level (`log::max_level()`,
  `log::STATIC_MAX_LEVEL`) would drop warn records. Nothing else in the
  child installs a logger: `agentic-extract` runs only `child::main`.
  `agentic`'s own logger lives in the other binary.
- DR-351 (owner, 2026-12-14): three pdf_oxide 0.3.82 sites mark the
  extract instead of refusing it (docs/crate-notes/pdf_oxide.md, "Warnings
  that mark"); they are told apart by `module_path_static()`, `line()`,
  `target()` and `level()` only, static values the macro sets at compile
  time, never by the message. Everything below still holds for every
  other record.
- The logger counts every record at warn or error, whatever its target
  (pdf_oxide's targets are its module paths, `pdf_oxide::...`; one site
  sets `target: "pdf_oxide::fonts"`). In the child only the parsers run,
  so counting every target is the conservative reading of "pdf_oxide
  logs". It never calls `record.args()`: a message can quote the file, and
  none is formatted, stored, written to stderr or passed to the parent.
  Only the counts move (`pdf_log::refusing()`, `chars_missing()`,
  `no_char_map()`, `part_unread()`).
- `pdf.rs` compares the count around the document's opening, around each
  page's content decode (names the page) and around each page's text
  extraction (does not, see docs/crate-notes/pdf_oxide.md).
- deny.toml bans `max_level_off`, `max_level_error`,
  `release_max_level_off` and `release_max_level_error` for log anywhere
  in the graph, and a unit test checks `STATIC_MAX_LEVEL >= Warn`.

## Measured on ordinary PDFs (2026-12-13)

51 PDFs not built to fail: every PDF in fixtures/ and templates/ (6), the
macOS licence PDF in 41 languages (`/Library/Documentation/License.lpdf`),
the Command Line Tools' Acknowledgments.pdf, the ENERGY STAR product
guide, Automator's sample PDF and one PDF printed from plain text with
`cupsfilter`. 44 were read (42 text, 2 no text layer), 7 refused
(`DocumentNotReadWhole`):

- 6 licences in Chinese (3), Japanese, Korean and Hindi: pdf_oxide logs
  that CID glyphs of the embedded fonts (Identity encoding, no usable
  ToUnicode entry) "could not be mapped to Unicode". Those characters are
  missing from the text it returns, so the refusal is a real loss caught,
  not a false alarm.
- The ENERGY STAR guide: "Dictionary used where Stream expected, treating
  as empty stream" (an object holding no content where a stream was
  expected). Probably no text lost; refused all the same.

So ordinary CJK and some Indic PDFs from a mainstream producer were
refused. Owner question in the heap-cap PR, answered 2026-12-14 (DR-351).

Remeasured 2026-12-14 after DR-351, with each refusal's sites read: the
Chinese licences (3) are kept and marked "some characters couldn't be
decoded", the Japanese and Korean ones "text may be inaccurate (font has
no character map)". The Hindi licence was in fact refused for "Dictionary
used where Stream expected" (`pdf_oxide::object` 291), not a missing
character, and stays refused with the ENERGY STAR guide: 49 read, 2
refused. That warning is not a resource failure (PR 183 said so in error):
the owner had it marked instead, "incomplete: part of the file may not have
been read" (2026-12-14). Remeasured: 50 read (the Hindi licence kept and
marked), 1 refused (the ENERGY STAR guide, `document` 3679, a corrupt
object).

Remeasured 2026-12-28 with pdf_oxide 0.3.82 (story 5.35), after moving the
listed lines: the same 1 refused, 48 text and 2 no text layer, with 2 of the
48 marked (Japanese and Korean, no character map). The Chinese (3) and Hindi
licences read whole and unmarked. No character went missing with the marks:
0.3.78's codes for the Chinese ones (E9BC, E9AB, E8B5 ...) were the first
bytes of UTF-8 text it had already decoded and decoded again, and the Hindi
one was the encoding probe (docs/crate-notes/pdf_oxide.md). So the 2026-12-13
line above, "a real loss caught", was wrong for the Chinese licences.

A wider set, those 51 and 168 more PDFs that macOS ships (219):

| | 0.3.78 | 0.3.82 |
|---|---|---|
| text, unmarked | 111 | 118 |
| text, marked | 94 | 66 |
| no text layer | 5 | 5 |
| refused | 9 | 30 |

24 files that 0.3.78 read (21 of them marked) are now refused, all Apple
regulatory sheets, for two warnings 0.3.78 did not raise: `document` 9080
"Object N G has no endobj" (21 files; the object is read whole up to the next
object's header) and `fonts::font_dict` 1220 "TrueType cmap extraction
failed" (3 files; their text is there all the same). Both are unlisted, so
they refuse; whether they should mark instead is an owner question in story
5.35's PR. 3 files 0.3.78 refused are now read.

## Do not

- Do not install another logger in the extract child, lower the maximum
  level, read `record.args()`, or enable a `max_level_*` feature.
- Do not bump the version outside a story (Stack pin).
