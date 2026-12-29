//! A PDF's text layer through pdf_oxide (AD-30; docs/crate-notes/pdf_oxide.md).
//! The page count is checked against the cap before any text is extracted;
//! the deadline is checked before each page. A PDF whose pages hold no text
//! (a scan without OCR) is the result "no text layer", not an error.
//!
//! The page check (DR-345). pdf_oxide's `extract_text` gives a page no text,
//! rather than an error, when its content stream fails to decode: damaged,
//! or stopped at the decompression limit. So each page's content is first
//! decoded through `get_page_content_data`, which returns that same failure
//! as an error: a page that fails is [`Refusal::PageNotDecoded`], the whole
//! file refused. A page that
//! decodes but gives no text (blank, scanned) is still listed as not read,
//! and a document with such pages is `PartialText`, never whole `Text`.
//! A page whose content stream passed pdf_oxide's operator cap (it stops
//! reading there, `OperatorCapExceeded` in its structured warnings) is
//! refused the same way.
//!
//! The reader's warnings (owner, 2026-12-13). pdf_oxide reports other
//! losses only through `log` records ([`crate::pdf_log`]), its structured
//! warnings ([`crate::pdf_warnings`]) or both: a failing element of a
//! `/Contents` array, a failing Form XObject, font or other resource, a
//! Flate stream cut short by its "partial recovery". Both are heard after
//! each step.
//! Every page's content is decoded first, in order: a warning then refuses
//! the file naming the page ([`Refusal::PageNotReadWhole`]). A warning while
//! the document opens, or during the text pass (which reads fonts and Form
//! XObjects that pages share, so the page is not named), refuses it without
//! a page ([`Refusal::DocumentNotReadWhole`]), and when the log counter
//! cannot watch (another logger, or warn records compiled out) no PDF is
//! read ([`Refusal::ReaderWarningsNotWatched`]).
//!
//! Losses pdf_oxide does not report (story 5.37). [`crate::pdf_mend`] looks
//! for those we know before the file is read, and hands back a file the
//! library reads whole, or a refusal that names its reason
//! ([`Refusal::TextMayBeMissing`]). The one it cannot mend, an `ET` that is
//! no operator in a long stream, is met in [`page_text`]. What is still
//! silent is listed in docs/crate-notes/pdf_oxide.md.
//!
//! The marks (DR-351; owner, 2026-12-14 and 2026-12-28). A warning that one
//! character code could not be decoded, that a font has no character map or
//! one that cannot be read, that a dictionary was read as an empty stream
//! where a stream was expected, or that an object has no end marker, does
//! not refuse: the text is kept and the extract is marked
//! ([`crate::TextMarks`]), at whatever point it was raised. Only those
//! listed mark; every other warning still refuses as above, and a page that
//! gave no text is still named.

use std::collections::{HashMap, HashSet};

use pdf_oxide::document::ReadingOrder;
use pdf_oxide::page_read_options::{ClippedText, PageReadOptions, RunningArtifacts};

use crate::{
    Deadline, ExtractCaps, MissingText, Output, Refusal, TextMarks, pdf_log, pdf_mend, pdf_warnings,
};

/// How pages are read.
///
/// Repeated heads and feet are not looked for. pdf_oxide 0.3.82 does that by
/// reading the whole document first, on threads of its own from 256 pages,
/// and the child's heap limit holds for one thread only
/// (docs/crate-notes/cap.md). No text changes: `extract_text` keeps such
/// lines either way.
///
/// Text a clip hides is kept: left out, the default, it would go without any
/// warning.
fn read_options() -> PageReadOptions {
    PageReadOptions::default()
        .with_running_artifacts(RunningArtifacts::Off)
        .with_clipped_text(ClippedText::Keep)
}

/// Whether the file declares layers (optional content). `extract_text` leaves
/// out the text of those the file turns off, with no warning, and only a
/// declared layer can be turned off.
fn has_layers(doc: &pdf_oxide::PdfDocument) -> bool {
    doc.catalog().map_or(true, |c| {
        c.as_dict().is_none_or(|c| c.contains_key("OCProperties"))
    })
}

/// A page's text. A file with layers is read with every layer on, so text in
/// one the file turns off is kept. That path does less to order columns,
/// vertical and mixed-direction text, so other files do not take it.
///
/// With every layer on, a rule could hide text the file shows because a layer
/// is off. [`crate::pdf_mend`] has put such rules right; to be sure, the runs
/// drawn on the page as the file shows it are read too, and one that is not
/// among those drawn with every layer on refuses the file.
///
/// `long`: a content stream on the page may be so long that the library only
/// searches it for text, and loses some (`pdf_mend::LONG_STREAM`). It parses
/// the whole stream when it is given something to leave out, so the page is
/// read both ways. Where they differ the parsed text is the page's, unless it
/// lacks something the other has; where they do not, the page is read as any
/// other, because the parsed reading does less to order columns.
fn page_text(
    doc: &pdf_oxide::PdfDocument,
    index: usize,
    layers: bool,
    long: bool,
) -> Result<String, Refusal> {
    if long {
        let searched = doc
            .extract_text_filtered(index, Default::default(), Default::default())
            .map_err(unreadable)?;
        let parsed = doc
            .extract_text_filtered(index, Default::default(), no_such_ink())
            .map_err(unreadable)?;
        if searched != parsed {
            return if holds_all(&parsed, &searched) {
                Ok(parsed)
            } else {
                let page = index as u32 + 1;
                let why = MissingText::LargePage { page };
                Err(Refusal::TextMayBeMissing { why })
            };
        }
    }
    if !layers {
        return doc.extract_text(index).map_err(unreadable);
    }
    let mut every = runs(doc, index, true)?;
    for (run, count) in runs(doc, index, false)? {
        if every.remove(&run).is_none_or(|n| n < count) {
            return Err(Refusal::DocumentNotReadWhole);
        }
    }
    doc.extract_text_filtered(index, Default::default(), Default::default())
        .map_err(unreadable)
}

/// The text runs a page draws, each by its text and where it stands, and how
/// often: with every layer on, or as the file sets its layers.
///
/// pdf_oxide applies the file's own setting when it is given nothing to leave
/// out. Leaving out an ink no page uses turns every layer on; were a page to
/// use that name, its runs would be missing and the file refused.
fn runs(
    doc: &pdf_oxide::PdfDocument,
    index: usize,
    every_layer: bool,
) -> Result<HashMap<(String, i64, i64), usize>, Refusal> {
    let inks = if every_layer {
        no_such_ink()
    } else {
        HashSet::new()
    };
    let spans = doc
        .extract_spans_filtered_with_reading_order(
            index,
            ReadingOrder::ContentStream,
            Default::default(),
            inks,
        )
        .map_err(unreadable)?;
    let mut runs = HashMap::new();
    for s in spans {
        let at = (s.bbox.x.round() as i64, s.bbox.y.round() as i64);
        *runs.entry((s.text, at.0, at.1)).or_default() += 1;
    }
    Ok(runs)
}

/// An ink to leave out that no page uses.
fn no_such_ink() -> HashSet<String> {
    HashSet::from(["am-extract: no such ink".to_string()])
}

/// Whether `text` has every character of `part`, each at least as often,
/// spaces aside.
fn holds_all(text: &str, part: &str) -> bool {
    let mut left: HashMap<char, usize> = HashMap::new();
    for c in text.chars() {
        *left.entry(c).or_default() += 1;
    }
    part.chars()
        .filter(|c| !c.is_whitespace())
        .all(|c| match left.get_mut(&c) {
            Some(n) if *n > 0 => {
                *n -= 1;
                true
            }
            _ => false,
        })
}

/// The library's error text can quote the file, so it is not kept.
fn unreadable(_: pdf_oxide::Error) -> Refusal {
    Refusal::Unreadable {
        reason: "it is not a PDF this app can read".into(),
    }
}

pub(crate) fn text_layer(
    input: &[u8],
    caps: &ExtractCaps,
    deadline: &Deadline,
) -> Result<Output, Refusal> {
    if !pdf_log::watching() {
        return Err(Refusal::ReaderWarningsNotWatched);
    }
    // Before the counts are taken: its warnings are not the text's.
    let readable = pdf_mend::readable(input, caps, deadline)?;
    let (chars_before, map_before, unread_before) = (
        pdf_log::chars_missing(),
        pdf_log::no_char_map(),
        pdf_log::part_unread(),
    );
    let mut heard_marks = readable.marks;
    let opening = pdf_log::refusing();
    let doc = pdf_oxide::PdfDocument::from_bytes(readable.input)
        .map_err(unreadable)?
        .with_page_read_options(read_options());
    let pages = doc.page_count().map_err(unreadable)?;
    let layers = has_layers(&doc);
    let heard = pdf_warnings::hear(&doc.take_structured_warnings());
    if pdf_log::refusing() != opening || heard.refuses || heard.cut_short {
        return Err(Refusal::DocumentNotReadWhole);
    }
    heard_marks.add(heard.marks);
    if pages as u64 > u64::from(caps.max_pages) {
        return Err(Refusal::TooManyPages {
            pages: pages as u64,
            cap: caps.max_pages,
        });
    }
    // First every page's own content, in page order: a failure or a reader
    // warning while page N's content streams decode names page N.
    let mut long = Vec::with_capacity(pages);
    for index in 0..pages {
        deadline.check()?;
        let page = index as u32 + 1;
        let before = pdf_log::refusing();
        let Ok(content) = doc.get_page_content_data(index) else {
            return Err(Refusal::PageNotDecoded { page });
        };
        long.push(readable.long_form || pdf_mend::only_searched(&content));
        let heard = pdf_warnings::hear(&doc.take_structured_warnings());
        if pdf_log::refusing() != before || heard.refuses || heard.cut_short {
            return Err(Refusal::PageNotReadWhole { page });
        }
        heard_marks.add(heard.marks);
        if pdf_mend::hidden_in_content(&doc, &content, deadline)? {
            let why = MissingText::DamagedPage { page };
            return Err(Refusal::TextMayBeMissing { why });
        }
        // What that check's own parse said; the text pass says its own.
        doc.take_structured_warnings();
    }
    // Then the text. A page is read alone (`read_options`), but with parts of
    // the document it shares (fonts, Form XObjects, the structure tree), so a
    // warning here is not tied to one page: the file is refused without a
    // page. Only the operator cap is the page's own.
    let mut out = String::new();
    let mut without_text = Vec::new();
    for (index, long) in long.into_iter().enumerate() {
        deadline.check()?;
        let before = pdf_log::refusing();
        let page = page_text(&doc, index, layers, long)?;
        let heard = pdf_warnings::hear(&doc.take_structured_warnings());
        if heard.cut_short {
            return Err(Refusal::PageNotDecoded {
                page: index as u32 + 1,
            });
        }
        if pdf_log::refusing() != before || heard.refuses {
            return Err(Refusal::DocumentNotReadWhole);
        }
        heard_marks.add(heard.marks);
        if page.trim().is_empty() {
            without_text.push(index as u32 + 1);
        }
        if index > 0 {
            out.push_str("\n\u{c}\n");
        }
        out.push_str(page.trim_end());
        if out.len() as u64 > caps.max_expanded_bytes {
            return Err(Refusal::ExpandedTooLarge {
                cap: caps.max_expanded_bytes,
            });
        }
    }
    deadline.check()?;
    // Review round 2: the level is checked again at the end, so a change
    // during the parse cannot hide a warning (fail closed).
    if !pdf_log::watching() {
        return Err(Refusal::ReaderWarningsNotWatched);
    }
    let mut marks = TextMarks {
        chars_missing: pdf_log::chars_missing() != chars_before,
        no_char_map: pdf_log::no_char_map() != map_before,
        part_unread: pdf_log::part_unread() != unread_before,
    };
    marks.add(heard_marks);
    if without_text.len() == pages || out.chars().all(|c| c.is_whitespace() || c == '\u{c}') {
        return Ok(Output::NoTextLayer {
            pages: pages as u32,
            marks,
        });
    }
    if !without_text.is_empty() || marks.any() {
        return Ok(Output::PartialText {
            text: out,
            pages: pages as u32,
            without_text,
            marks,
        });
    }
    Ok(Output::Text {
        text: out,
        encoding: "pdf-text-layer".into(),
    })
}

/// The environment variable pdf_oxide 0.3.82 reads for the most bytes one
/// decode may produce. It covers every filter on our path that expands
/// (Flate, LZW, RunLength, Brotli), a filter chain's stages added together,
/// and one page's `/Contents` streams added together, whatever the stream
/// holds (content, Form XObject, font, object and xref streams). It stops
/// decompression in the stream. A stream that reaches it is an error; a
/// `/Contents` array is cut there with a warning ([`crate::pdf_warnings`]).
/// The parent sets it on the child (whose environment is otherwise empty)
/// from the expansion cap. It is not a total for the document: the child's
/// heap limit and the deadline bound that (docs/crate-notes/pdf_oxide.md).
pub const FLATE_LIMIT_ENV: &str = "PDF_OXIDE_MAX_DECOMPRESS_MB";

/// The value for [`FLATE_LIMIT_ENV`]: the expansion cap in whole MiB,
/// rounded down, and at least 1.
pub fn flate_limit_mib(caps: &ExtractCaps) -> u64 {
    (caps.max_expanded_bytes / (1024 * 1024)).max(1)
}
