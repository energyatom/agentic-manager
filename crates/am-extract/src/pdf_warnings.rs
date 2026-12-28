//! The PDF reader's structured warnings (story 5.35). pdf_oxide 0.3.82 says
//! some of what it lost only here, with no `log` record: a page's `/Contents`
//! cut at the expansion limit, characters with no Unicode value, text left
//! out for its size. They follow the rule of [`crate::pdf_log`]: a warning
//! refuses the file unless it is listed below, so one a later version adds
//! or rewords refuses (fail closed), as does the reader's own note that it
//! dropped further warnings.
//!
//! A message can quote the file. It is only compared with the fixed words
//! pdf_oxide puts around what it quotes, at an end of the message the file
//! cannot reach; it is never kept or passed on.

use pdf_oxide::extractors::warnings::{Warning, WarningCategory};

use crate::TextMarks;

/// What one structured warning means for the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Meaning {
    /// No text is lost, or our own check says it (a page without text).
    NoLoss,
    /// Some characters could not be decoded.
    CharsMissing,
    /// Codes were read by guess: the text may be wrong.
    NoCharMap,
    /// A dictionary was read as an empty stream.
    PartUnread,
    /// The page's operators were cut at the reader's cap.
    CutShort,
    /// Anything else.
    Refuses,
}

/// The fixed endings of the four `ToUnicodeMissing` messages. The font's name
/// always comes before them.
const CHARS_MISSING_END: &str = "extracted as U+FFFD";
const GUESSED_END: &str = "which is a guess";
const NO_TO_UNICODE_END: &str = "has no ToUnicode entry!";

/// The end of the dictionary-as-stream message, after "an object" or
/// "object N G".
const DICT_AS_STREAM_END: &str =
    " is a dictionary where a stream is expected; read as an empty stream";

/// The start of the message for a link whose target cannot be used. The
/// link's text is page content and is read all the same.
const LINK_TARGET_START: &str = "a link's /A is not a usable action and is dropped: ";

/// The end of the message for text a form draws outside its own box, when it
/// was kept. The rest of the message is a number and fixed words.
const KEPT_OUTSIDE_END: &str = "; they were kept, flagged as clipped";

pub(crate) fn meaning(w: &Warning) -> Meaning {
    let text = w.message.as_str();
    match w.category {
        WarningCategory::Layout if text.ends_with(KEPT_OUTSIDE_END) => Meaning::NoLoss,
        WarningCategory::NoTextLayer => Meaning::NoLoss,
        WarningCategory::OperatorCapExceeded => Meaning::CutShort,
        WarningCategory::ToUnicodeMissing if text.ends_with(CHARS_MISSING_END) => {
            Meaning::CharsMissing
        }
        WarningCategory::ToUnicodeMissing
            if text.ends_with(GUESSED_END) || text.ends_with(NO_TO_UNICODE_END) =>
        {
            Meaning::NoCharMap
        }
        WarningCategory::SpecViolation if is_dict_as_stream(text) => Meaning::PartUnread,
        WarningCategory::SpecViolation if text.starts_with(LINK_TARGET_START) => Meaning::NoLoss,
        _ => Meaning::Refuses,
    }
}

/// The whole message is pdf_oxide's own words and two numbers, so no other
/// message that ends in text from the file can pass for it.
fn is_dict_as_stream(text: &str) -> bool {
    let Some(which) = text.strip_suffix(DICT_AS_STREAM_END) else {
        return false;
    };
    which == "an object"
        || which.strip_prefix("object ").is_some_and(|numbers| {
            numbers
                .split(' ')
                .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        })
}

/// What the warnings raised since the last look mean together.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Heard {
    pub marks: TextMarks,
    pub cut_short: bool,
    pub refuses: bool,
}

/// The length from which pdf_oxide drops warnings. It adds a note then, but
/// not on every path that fills the list, so a full list refuses by itself.
const FULL: usize = 1000;

pub(crate) fn hear(warnings: &[Warning]) -> Heard {
    let mut heard = Heard {
        refuses: warnings.len() >= FULL,
        ..Heard::default()
    };
    for w in warnings {
        match meaning(w) {
            Meaning::NoLoss => {}
            Meaning::CharsMissing => heard.marks.chars_missing = true,
            Meaning::NoCharMap => heard.marks.no_char_map = true,
            Meaning::PartUnread => heard.marks.part_unread = true,
            Meaning::CutShort => heard.cut_short = true,
            Meaning::Refuses => heard.refuses = true,
        }
    }
    heard
}

#[cfg(test)]
mod tests {
    use super::*;

    fn warning(category: WarningCategory, message: &str) -> Warning {
        Warning {
            category,
            page: None,
            message: message.into(),
            spec_section: None,
        }
    }

    /// The listed messages, as pdf_oxide 0.3.82 writes them.
    #[test]
    fn the_listed_warnings_mark_or_lose_nothing() {
        use WarningCategory::*;
        for (category, message, expected) in [
            (
                ToUnicodeMissing,
                "font /Fa has codes that neither its ToUnicode nor any other method maps to Unicode; they were extracted as U+FFFD",
                Meaning::CharsMissing,
            ),
            (
                ToUnicodeMissing,
                "font /Fa has no ToUnicode and no Unicode cmap or glyph names, and its codes are glyph ids (no /CIDToGIDMap stream, and /W numbering the embedded program's glyphs from 1); its characters were extracted as U+FFFD",
                Meaning::CharsMissing,
            ),
            (
                ToUnicodeMissing,
                "font /Fa has codes that no ToUnicode entry, Unicode cmap or glyph name maps; they were read as Unicode code points, which is a guess",
                Meaning::NoCharMap,
            ),
            (
                ToUnicodeMissing,
                "font /Fa shows codes its /Differences gives glyph names with no known character; they were read by the base encoding, which is a guess",
                Meaning::NoCharMap,
            ),
            (
                ToUnicodeMissing,
                "Type0 font 'Fa' has no ToUnicode entry!",
                Meaning::NoCharMap,
            ),
            (
                SpecViolation,
                "object 12 0 is a dictionary where a stream is expected; read as an empty stream",
                Meaning::PartUnread,
            ),
            (
                SpecViolation,
                "an object is a dictionary where a stream is expected; read as an empty stream",
                Meaning::PartUnread,
            ),
            (
                SpecViolation,
                "a link's /A is not a usable action and is dropped: Invalid PDF: URI action missing /URI field",
                Meaning::NoLoss,
            ),
            (
                Layout,
                "7 characters of text a form draws lie outside its /BBox or a clip within it, which a viewer does not show; they were kept, flagged as clipped",
                Meaning::NoLoss,
            ),
            (NoTextLayer, "page 1 has no text", Meaning::NoLoss),
            (OperatorCapExceeded, "any words", Meaning::CutShort),
        ] {
            assert_eq!(meaning(&warning(category, message)), expected, "{message}");
        }
    }

    /// Every other warning refuses: another category, a listed message under
    /// another category, new wording, words a file could put in a message,
    /// and the reader's note that it dropped warnings.
    #[test]
    fn every_other_warning_refuses() {
        use WarningCategory::*;
        for (category, message) in [
            (ContentSkipped, "page 1's text not read: x"),
            (Font, "font /Fa: its text is not extracted"),
            (FontLoadFailed, "x"),
            (ResourcesUnresolved, "x"),
            (Layout, "2 text run(s) were not extracted"),
            (
                Layout,
                "7 characters of text a form draws lie outside its /BBox or a clip within it, which a viewer does not show; they were left out",
            ),
            (EofPremature, "x"),
            (XrefRecovery, "x"),
            (Encryption, "x"),
            (Type3Font, "x"),
            (GlyphDropped, "x"),
            (Font, "Type0 font 'Fa' has no ToUnicode entry!"),
            (ToUnicodeMissing, "font /has no ToUnicode entry! is new"),
            (
                SpecViolation,
                "a /Contents array element on page 1 could not be decoded (the streams together pass the 64 MB decompression limit)",
            ),
            (
                SpecViolation,
                "12 further diagnostics were dropped after the 1000-entry cap",
            ),
            (
                SpecViolation,
                "key /x is a dictionary where a stream is expected; read as an empty stream",
            ),
            (
                SpecViolation,
                "object 1 x is a dictionary where a stream is expected; read as an empty stream",
            ),
            (
                SpecViolation,
                "bad key: a link's /A is not a usable action and is dropped: x",
            ),
        ] {
            assert_eq!(
                meaning(&warning(category, message)),
                Meaning::Refuses,
                "{message}"
            );
        }
    }

    #[test]
    fn warnings_heard_together_all_count() {
        use WarningCategory::*;
        let heard = hear(&[
            warning(NoTextLayer, "x"),
            warning(ToUnicodeMissing, "Type0 font 'Fa' has no ToUnicode entry!"),
            warning(ToUnicodeMissing, "they were extracted as U+FFFD"),
        ]);
        assert_eq!(
            heard,
            Heard {
                marks: TextMarks {
                    chars_missing: true,
                    no_char_map: true,
                    part_unread: false
                },
                cut_short: false,
                refuses: false
            }
        );
        let heard = hear(&[
            warning(OperatorCapExceeded, "x"),
            warning(ContentSkipped, "x"),
        ]);
        assert!(heard.cut_short && heard.refuses && !heard.marks.any());
    }

    /// From 1000 warnings on, pdf_oxide may drop one without its note.
    #[test]
    fn a_full_list_refuses_whatever_it_holds() {
        let harmless = warning(WarningCategory::NoTextLayer, "x");
        assert!(!hear(&vec![harmless.clone(); 999]).refuses);
        assert!(hear(&vec![harmless; 1000]).refuses);
    }
}
