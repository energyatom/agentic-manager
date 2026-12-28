//! The PDF reader's warnings (DR-345; owner, 2026-12-13: "any warning or
//! error pdf_oxide logs during an extraction makes the result refused or
//! incomplete naming the page"; DR-351, owner, 2026-12-14: "split warnings
//! into truncation/resource (refuse, as built) and missing-character (keep
//! the text, mark the extract ...)", and a font with no character map keeps
//! its text under its own mark; owner, 2026-12-14: "Mark that warning
//! "incomplete: part of the file may not have been read" instead of
//! refusing", for a dictionary read as an empty stream).
//!
//! pdf_oxide 0.3.82 reports some losses only through `log::warn!` and
//! `log::error!` (others only in its structured warnings, which
//! [`crate::pdf_warnings`] hears): a `/Contents` array element, a Form
//! XObject, a font or another resource it could not decode and skipped, a
//! Flate stream it cut short ("partial recovery"), a character code it could
//! not turn into a character. This module is the process's one `log::Log`:
//! it sorts every record at warn or error, whatever its target, into one of
//! four counts:
//!
//! - [`chars_missing`]: a warning from one of [`CHARS_MISSING_SITES`], the
//!   pdf_oxide 0.3.82 call sites that say one character code could not be
//!   turned into a character (a "?" put in its place);
//! - [`no_char_map`]: a warning from one of [`NO_CHAR_MAP_SITES`], a Type0
//!   font with no ToUnicode map (pdf_oxide then reads each code as a code
//!   point, so the text may be wrong, not only short) or an embedded font
//!   whose character table cannot be read ([`FONT_TABLE_SITE`], which moves
//!   [`chars_missing`] as well);
//! - [`part_unread`]: a warning from one of [`PART_UNREAD_SITES`], a
//!   dictionary found where a stream was expected and read as an empty stream
//!   (a page's `/Contents` that is a dictionary; what it held may not have
//!   been read) or an object with no `endobj`, read up to the next object;
//! - [`refusing`]: every other warn or error record, from pdf_oxide or, more
//!   conservatively, any other crate (in the child only the parsers run).
//!
//! A site is told apart only by the record's static metadata, set by the
//! macro at compile time: its level, `module_path_static`, `line` and
//! `target` (which must be the module path, the macros' default). None of
//! these can hold file content. It never reads a record's message
//! (`args`), so no file content is formatted, kept or passed on; only the
//! counts move. A record missing any of these, an `error!`, another line
//! of the same module, or a target set apart from the module path refuses.
//! The lines are pdf_oxide 0.3.82's: a version that moves them makes those
//! warnings refuse again (fail closed); for font_dict 2620 and 1220, object
//! 337 and document 9080 the trust tests in `rule_14_page_check` turn red,
//! which forces a re-read (docs/crate-notes/pdf_oxide.md; no test PDF
//! reaches unicode_decode 71 or 79).
//!
//! `crate::pdf` reads the counts around the document's opening and around
//! each page and refuses the file when the refusing count moved, naming
//! the page when it can; the other three only mark the extract.
//!
//! The child runs one parse at a time on one thread (`crate::pdf` turns off
//! the reader's own threads), so a count that moved during a page belongs to
//! that page. The counts are the process's, so a record from any other
//! thread would still be heard. Fail closed: when this logger is
//! not the process's logger (another was installed first), or the maximum
//! level (run time or compiled, `log::STATIC_MAX_LEVEL`) would drop warn
//! records, [`watching`] is false and no PDF is read.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use log::{Level, LevelFilter, Log, Metadata, Record};

/// pdf_oxide 0.3.82's warnings that one character code could not be turned
/// into a character (module path, line of the `log::warn!`):
/// `fonts::unicode_decode` 71, "Character code ... is not a valid Unicode
/// code point" (a "?" takes its place). Owner, 2026-12-14: keep the text,
/// marked. And 79, "Character code ... is a Unicode noncharacter" (a "?"
/// too; owner, 2026-12-28: mark). The other such loss, a CID with no Unicode
/// value, is no longer logged: [`crate::pdf_warnings`] hears it.
pub(crate) const CHARS_MISSING_SITES: &[(&str, u32)] = &[
    ("pdf_oxide::fonts::unicode_decode", 71),
    ("pdf_oxide::fonts::unicode_decode", 79),
];

/// pdf_oxide 0.3.82's warnings that a font's character map is not there:
/// a Type0 font "has no ToUnicode entry" (`fonts::font_dict` 2620; owner,
/// 2026-12-14: keep the text, marked "text may be inaccurate (font has no
/// character map)"), and [`FONT_TABLE_SITE`].
pub(crate) const NO_CHAR_MAP_SITES: &[(&str, u32)] =
    &[("pdf_oxide::fonts::font_dict", 2620), FONT_TABLE_SITE];

/// pdf_oxide 0.3.82's warning that an embedded font's "TrueType cmap
/// extraction failed" (`fonts::font_dict` 1220; owner, 2026-12-28: mark).
/// It counts as a missing character too: with no table a code may be read as
/// itself, and a control code as nothing, with no other warning.
pub(crate) const FONT_TABLE_SITE: (&str, u32) = ("pdf_oxide::fonts::font_dict", 1220);

/// pdf_oxide 0.3.82's warnings after which part of the file may not have
/// been read: an object "is a dictionary where a stream is expected; read as
/// an empty stream" (`object` 337; owner, 2026-12-14: keep the text, marked
/// "incomplete: part of the file may not have been read"), and an object
/// that "has no endobj" and was read up to the next object's header
/// (`document` 9080; owner, 2026-12-28: mark).
pub(crate) const PART_UNREAD_SITES: &[(&str, u32)] =
    &[("pdf_oxide::object", 337), ("pdf_oxide::document", 9080)];

/// Warn and error records that refuse, seen since the process started.
static REFUSING: AtomicU64 = AtomicU64::new(0);
/// Records from [`CHARS_MISSING_SITES`] and [`FONT_TABLE_SITE`].
static CHARS_MISSING: AtomicU64 = AtomicU64::new(0);
/// Records from [`NO_CHAR_MAP_SITES`].
static NO_CHAR_MAP: AtomicU64 = AtomicU64::new(0);
/// Records from [`PART_UNREAD_SITES`].
static PART_UNREAD: AtomicU64 = AtomicU64::new(0);

/// Whether `set_logger` installed [`WATCH`] (decided once).
static INSTALLED: OnceLock<bool> = OnceLock::new();

struct Watch;

static WATCH: Watch = Watch;

/// Which counts a warn or error record moves (one, or two for
/// [`FONT_TABLE_SITE`]), from its static metadata only.
fn counts_for(record: &Record) -> (&'static AtomicU64, Option<&'static AtomicU64>) {
    if record.level() != Level::Warn {
        return (&REFUSING, None);
    }
    let (Some(module), Some(line)) = (record.module_path_static(), record.line()) else {
        return (&REFUSING, None);
    };
    if record.target() != module {
        return (&REFUSING, None);
    }
    if (module, line) == FONT_TABLE_SITE {
        (&NO_CHAR_MAP, Some(&CHARS_MISSING))
    } else if CHARS_MISSING_SITES.contains(&(module, line)) {
        (&CHARS_MISSING, None)
    } else if NO_CHAR_MAP_SITES.contains(&(module, line)) {
        (&NO_CHAR_MAP, None)
    } else if PART_UNREAD_SITES.contains(&(module, line)) {
        (&PART_UNREAD, None)
    } else {
        (&REFUSING, None)
    }
}

impl Log for Watch {
    fn enabled(&self, metadata: &Metadata) -> bool {
        metadata.level() <= Level::Warn
    }

    fn log(&self, record: &Record) {
        // Never `record.args()`: the message can quote the file.
        if record.level() <= Level::Warn {
            let (count, also) = counts_for(record);
            count.fetch_add(1, Ordering::SeqCst);
            if let Some(also) = also {
                also.fetch_add(1, Ordering::SeqCst);
            }
        }
    }

    fn flush(&self) {}
}

/// Install the counter as the process's logger (once) and report whether
/// warn and error records reach it now. False refuses every PDF.
pub(crate) fn watching() -> bool {
    let installed = *INSTALLED.get_or_init(|| {
        if log::set_logger(&WATCH).is_ok() {
            log::set_max_level(LevelFilter::Warn);
            true
        } else {
            false
        }
    });
    installed && log::max_level() >= LevelFilter::Warn && log::STATIC_MAX_LEVEL >= LevelFilter::Warn
}

/// Warn and error records that refuse the file, seen so far.
pub(crate) fn refusing() -> u64 {
    REFUSING.load(Ordering::SeqCst)
}

/// Missing-character warnings seen so far.
pub(crate) fn chars_missing() -> u64 {
    CHARS_MISSING.load(Ordering::SeqCst)
}

/// No-character-map warnings seen so far.
pub(crate) fn no_char_map() -> u64 {
    NO_CHAR_MAP.load(Ordering::SeqCst)
}

/// Warnings from [`PART_UNREAD_SITES`] seen so far.
pub(crate) fn part_unread() -> u64 {
    PART_UNREAD.load(Ordering::SeqCst)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A message whose formatting fails the test: the counter must never
    /// format it.
    struct Content;

    impl std::fmt::Display for Content {
        fn fmt(&self, _: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            panic!("the logger formatted a message");
        }
    }

    fn emit(level: Level, target: &str) {
        log::logger().log(
            &Record::builder()
                .level(level)
                .target(target)
                .module_path(Some(target))
                .args(format_args!("{}", Content))
                .build(),
        );
    }

    /// Each test runs in its own process under nextest, so this test's
    /// `watching()` installs the counter.
    #[test]
    fn other_warnings_and_errors_refuse_and_are_never_formatted() {
        assert!(watching());
        assert_eq!(log::max_level(), LevelFilter::Warn);
        let start = refusing();
        emit(Level::Warn, "pdf_oxide::document");
        emit(Level::Error, "pdf_oxide");
        assert_eq!(refusing(), start + 2);
        // Another crate's warning during a parse counts too (fail closed).
        emit(Level::Warn, "flate2");
        assert_eq!(refusing(), start + 3);
        // Below warn: not enabled, not counted (the macros skip them).
        emit(Level::Info, "pdf_oxide::fonts");
        emit(Level::Debug, "pdf_oxide::fonts");
        assert_eq!(refusing(), start + 3);
        assert!(!log::logger().enabled(&Metadata::builder().level(Level::Info).build()));
        // The real macro, the way pdf_oxide logs: counted, the argument
        // never formatted.
        log::warn!(target: "pdf_oxide::parser", "{}", Content);
        assert_eq!(refusing(), start + 4);
    }

    /// A record as a `log::warn!` at `module`, `line` builds it (target =
    /// module path, the macro's default), its message never formatted.
    fn emit_at(level: Level, target: &str, module: &'static str, line: u32) {
        log::logger().log(
            &Record::builder()
                .level(level)
                .target(target)
                .module_path_static(Some(module))
                .line(Some(line))
                .args(format_args!("{}", Content))
                .build(),
        );
    }

    /// DR-351 (owner, 2026-12-14): only the listed pdf_oxide 0.3.82 sites
    /// count as a missing character or a font with no character map; any
    /// other record, the same module at another line (0.3.78's too), an
    /// error at a listed line or a listed line under another target still
    /// refuses.
    #[test]
    fn only_the_listed_sites_are_marks_and_none_is_formatted() {
        assert!(watching());
        let (r, c, n) = (refusing(), chars_missing(), no_char_map());
        let font = "pdf_oxide::fonts::font_dict";
        let decode = "pdf_oxide::fonts::unicode_decode";
        emit_at(Level::Warn, decode, decode, 71);
        assert_eq!((refusing(), chars_missing(), no_char_map()), (r, c + 1, n));
        emit_at(Level::Warn, font, font, 2620);
        assert_eq!(
            (refusing(), chars_missing(), no_char_map()),
            (r, c + 1, n + 1)
        );
        // Each of these refuses.
        emit_at(Level::Warn, font, font, 2621);
        emit_at(Level::Error, font, font, 2620);
        emit_at(Level::Warn, "pdf_oxide::fonts", font, 2620);
        emit_at(Level::Warn, decode, decode, 72);
        emit_at(Level::Warn, "flate2", "flate2", 71);
        emit(Level::Warn, font);
        // 0.3.78's lines.
        emit_at(Level::Warn, font, font, 4882);
        emit_at(Level::Warn, font, font, 1091);
        emit_at(Level::Warn, decode, decode, 194);
        assert_eq!(
            (refusing(), chars_missing(), no_char_map()),
            (r + 9, c + 1, n + 1)
        );
    }

    /// Owner, 2026-12-14: pdf_oxide 0.3.82 `object` 337 marks; the same
    /// module's other lines, an error there, another target, and another
    /// module's same line still refuse.
    #[test]
    fn the_dictionary_as_stream_site_marks_and_its_neighbours_refuse() {
        assert!(watching());
        let (r, c, n, u) = (refusing(), chars_missing(), no_char_map(), part_unread());
        let object = "pdf_oxide::object";
        let document = "pdf_oxide::document";
        emit_at(Level::Warn, object, object, 337);
        assert_eq!(
            (refusing(), chars_missing(), no_char_map(), part_unread()),
            (r, c, n, u + 1)
        );
        // Each of these refuses.
        emit_at(Level::Warn, object, object, 336);
        emit_at(Level::Warn, object, object, 338);
        emit_at(Level::Error, object, object, 337);
        emit_at(Level::Warn, "pdf_oxide", object, 337);
        emit_at(Level::Warn, document, document, 337);
        emit_at(Level::Warn, object, object, 291);
        assert_eq!(
            (refusing(), chars_missing(), no_char_map(), part_unread()),
            (r + 6, c, n, u + 1)
        );
    }

    /// Owner, 2026-12-28 (story 5.35): three more warnings mark, each at its
    /// own line; the lines beside them and an error there refuse. A font
    /// table that cannot be read sets two marks: its text may be wrong, and
    /// characters may be missing.
    #[test]
    fn the_three_warnings_of_story_5_35_mark_and_their_neighbours_refuse() {
        assert!(watching());
        let counts = || (refusing(), chars_missing(), no_char_map(), part_unread());
        let (r, c, n, u) = counts();
        let decode = "pdf_oxide::fonts::unicode_decode";
        let font = "pdf_oxide::fonts::font_dict";
        let document = "pdf_oxide::document";
        emit_at(Level::Warn, decode, decode, 79);
        assert_eq!(counts(), (r, c + 1, n, u));
        emit_at(Level::Warn, font, font, 1220);
        assert_eq!(counts(), (r, c + 2, n + 1, u));
        emit_at(Level::Warn, document, document, 9080);
        assert_eq!(counts(), (r, c + 2, n + 1, u + 1));
        for (module, line) in [(decode, 79), (font, 1220), (document, 9080)] {
            emit_at(Level::Warn, module, module, line - 1);
            emit_at(Level::Warn, module, module, line + 1);
            emit_at(Level::Error, module, module, line);
        }
        assert_eq!(counts(), (r + 9, c + 2, n + 1, u + 1));
    }

    /// The counts are the process's: a record from a thread the reader might
    /// start is counted like one from the parse's own.
    #[test]
    fn a_record_from_another_thread_is_counted() {
        assert!(watching());
        let start = refusing();
        std::thread::spawn(|| emit(Level::Warn, "pdf_oxide::document"))
            .join()
            .unwrap();
        assert_eq!(refusing(), start + 1);
    }

    #[test]
    fn the_static_maximum_keeps_warnings() {
        assert!(log::STATIC_MAX_LEVEL >= LevelFilter::Warn);
    }
}
