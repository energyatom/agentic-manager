//! A PDF's text layer through pdf_oxide (AD-30; docs/crate-notes/pdf_oxide.md).
//! The page count is checked against the cap before any text is extracted;
//! the deadline is checked before each page. A PDF whose pages hold no text
//! (a scan without OCR) is the result "no text layer", not an error.
//!
//! The page check (DR-345). pdf_oxide 0.3.78's `extract_text` gives a page
//! no text, rather than an error, when its content stream fails to decode:
//! damaged, stopped at the Flate limit, or an allocation refused at the
//! child's heap limit inside a decoder that reads through `read_to_end`
//! (Flate, Brotli). So each page's content is first decoded through
//! `get_page_content_data`, which returns that same failure as an error
//! and caches the bytes `extract_text` then reads: a page that fails is
//! [`Refusal::PageNotDecoded`], the whole file refused. A page that
//! decodes but gives no text (blank, scanned) is still listed as not read,
//! and a document with such pages is `PartialText`, never whole `Text`.
//! A page whose content stream passed pdf_oxide's operator cap (it stops
//! reading there, `OperatorCapExceeded` in its structured warnings) is
//! refused the same way.
//!
//!
//! The reader's warnings (owner, 2026-12-13). pdf_oxide reports other
//! losses only through `log` records: a failing element of a `/Contents`
//! array, a failing Form XObject, font or other resource, a Flate stream
//! cut short by its "partial recovery", a content stream abandoned after
//! repeated parse errors. [`crate::pdf_log`] counts every warn and error
//! record. Every page's content is decoded first, in order: a record
//! then refuses the file naming the page ([`Refusal::PageNotReadWhole`]).
//! A record while the document opens, or during the text pass (which reads
//! other pages, their fonts and Form XObjects too, so the page cannot be
//! named), refuses it without a page ([`Refusal::DocumentNotReadWhole`]),
//! and when the counter
//! cannot watch (another logger, or warn records compiled out) no PDF is
//! read ([`Refusal::ReaderWarningsNotWatched`]). Still silent: a loss
//! pdf_oxide neither returns nor logs (docs/crate-notes/pdf_oxide.md).
//!
//! The marks (DR-351; owner, 2026-12-14). A warning that one character
//! code could not be decoded, that a font has no character map, or that a
//! dictionary was read as an empty stream where a stream was expected,
//! does not refuse: the text is kept and the extract is marked
//! ([`crate::TextMarks`]), at whatever point it was logged. Only those
//! listed sites mark ([`crate::pdf_log`]); every other warning still
//! refuses as above, and a page that gave no text is still named.

use crate::{Deadline, ExtractCaps, Output, Refusal, TextMarks, pdf_log};

pub(crate) fn text_layer(
    input: &[u8],
    caps: &ExtractCaps,
    deadline: &Deadline,
) -> Result<Output, Refusal> {
    // The library's error text can quote the file, so it is not kept.
    let unreadable = |_: pdf_oxide::Error| Refusal::Unreadable {
        reason: "it is not a PDF this app can read".into(),
    };
    if !pdf_log::watching() {
        return Err(Refusal::ReaderWarningsNotWatched);
    }
    let (chars_before, map_before, unread_before) = (
        pdf_log::chars_missing(),
        pdf_log::no_char_map(),
        pdf_log::part_unread(),
    );
    let opening = pdf_log::refusing();
    let doc = pdf_oxide::PdfDocument::from_bytes(input.to_vec()).map_err(unreadable)?;
    let pages = doc.page_count().map_err(unreadable)?;
    if pdf_log::refusing() != opening {
        return Err(Refusal::DocumentNotReadWhole);
    }
    if pages as u64 > u64::from(caps.max_pages) {
        return Err(Refusal::TooManyPages {
            pages: pages as u64,
            cap: caps.max_pages,
        });
    }
    // First every page's own content, in page order: a failure or a reader
    // warning while page N's content streams decode names page N.
    for index in 0..pages {
        deadline.check()?;
        let page = index as u32 + 1;
        let before = pdf_log::refusing();
        if doc.get_page_content_data(index).is_err() {
            return Err(Refusal::PageNotDecoded { page });
        }
        if pdf_log::refusing() != before {
            return Err(Refusal::PageNotReadWhole { page });
        }
    }
    // Then the text. pdf_oxide's text pass reads more than the page it is
    // asked for (its running header and footer detection reads every page,
    // with their fonts and Form XObjects, on the first call), so a warning
    // here cannot be tied to one page: the file is refused without a page.
    let mut out = String::new();
    let mut without_text = Vec::new();
    for index in 0..pages {
        deadline.check()?;
        let before = pdf_log::refusing();
        let page = doc.extract_text(index).map_err(unreadable)?;
        let truncated = doc.take_structured_warnings().iter().any(|w| {
            w.category == pdf_oxide::extractors::warnings::WarningCategory::OperatorCapExceeded
        });
        if truncated {
            return Err(Refusal::PageNotDecoded {
                page: index as u32 + 1,
            });
        }
        if pdf_log::refusing() != before {
            return Err(Refusal::DocumentNotReadWhole);
        }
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
    let marks = TextMarks {
        chars_missing: pdf_log::chars_missing() != chars_before,
        no_char_map: pdf_log::no_char_map() != map_before,
        part_unread: pdf_log::part_unread() != unread_before,
    };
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

/// The environment variable pdf_oxide 0.3.78 reads (in
/// `FlateDecoder::default`, which every FlateDecode it runs goes through:
/// content, Form XObject, font, object and xref streams, each stage of a
/// filter chain) for the most bytes one FlateDecode may produce. Its
/// decoder reads through `take(limit)`, so the limit stops decompression in
/// the stream; a stream that reaches it is an error. The parent sets it on
/// the child (whose environment is otherwise empty) from the expansion cap.
/// It is per stream, not a total, and LZW, RunLength, Brotli and the image
/// filters have no such limit in pdf_oxide 0.3.78 (docs/crate-notes).
pub const FLATE_LIMIT_ENV: &str = "PDF_OXIDE_MAX_DECOMPRESS_MB";

/// The value for [`FLATE_LIMIT_ENV`]: the expansion cap in whole MiB,
/// rounded down, and at least 1.
pub fn flate_limit_mib(caps: &ExtractCaps) -> u64 {
    (caps.max_expanded_bytes / (1024 * 1024)).max(1)
}
