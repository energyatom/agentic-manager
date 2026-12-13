//! A PDF's text layer through pdf_oxide (AD-30; docs/crate-notes/pdf_oxide.md).
//! The page count is checked against the cap before any text is extracted;
//! the deadline is checked before each page. A PDF whose pages hold no text
//! (a scan without OCR) is the result "no text layer", not an error.

use crate::{Deadline, ExtractCaps, Output, Refusal};

pub(crate) fn text_layer(
    input: &[u8],
    caps: &ExtractCaps,
    deadline: &Deadline,
) -> Result<Output, Refusal> {
    // The library's error text can quote the file, so it is not kept.
    let unreadable = |_: pdf_oxide::Error| Refusal::Unreadable {
        reason: "it is not a PDF this app can read".into(),
    };
    let doc = pdf_oxide::PdfDocument::from_bytes(input.to_vec()).map_err(unreadable)?;
    let pages = doc.page_count().map_err(unreadable)?;
    if pages as u64 > u64::from(caps.max_pages) {
        return Err(Refusal::TooManyPages {
            pages: pages as u64,
            cap: caps.max_pages,
        });
    }
    let mut out = String::new();
    for index in 0..pages {
        deadline.check()?;
        let page = doc.extract_text(index).map_err(unreadable)?;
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
    if out.chars().all(|c| c.is_whitespace() || c == '\u{c}') {
        return Ok(Output::NoTextLayer {
            pages: pages as u32,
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
