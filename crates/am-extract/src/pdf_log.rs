//! The PDF reader's warnings (DR-345; owner, 2026-12-13: "any warning or
//! error pdf_oxide logs during an extraction makes the result refused or
//! incomplete naming the page").
//!
//! pdf_oxide 0.3.78 reports some losses only through `log::warn!` and
//! `log::error!`: a `/Contents` array element, a Form XObject, a font or
//! another resource it could not decode and skipped, a Flate stream it
//! cut short ("partial recovery"), a content stream it gave up on. This
//! module is the process's one `log::Log`: it counts every record at warn
//! or error, whatever its target: pdf_oxide's (target or module path
//! `pdf_oxide...`) and, more conservatively, any other crate's, since in
//! the child only the parsers run. It never reads a record's
//! message (`args`), so no file content is formatted, kept or passed on;
//! only the count moves. `crate::pdf` reads the count around the
//! document's opening and around each page and refuses the file when it
//! moved, naming the page when it can.
//!
//! The child runs one parse at a time on one thread, so a count that moved
//! during a page belongs to that page. Fail closed: when this logger is
//! not the process's logger (another was installed first), or the maximum
//! level (run time or compiled, `log::STATIC_MAX_LEVEL`) would drop warn
//! records, [`watching`] is false and no PDF is read.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use log::{Level, LevelFilter, Log, Metadata, Record};

/// Warn and error records seen since the process started.
static RECORDS: AtomicU64 = AtomicU64::new(0);

/// Whether `set_logger` installed [`WATCH`] (decided once).
static INSTALLED: OnceLock<bool> = OnceLock::new();

struct Watch;

static WATCH: Watch = Watch;

impl Log for Watch {
    fn enabled(&self, metadata: &Metadata) -> bool {
        metadata.level() <= Level::Warn
    }

    fn log(&self, record: &Record) {
        // Never `record.args()`: the message can quote the file.
        if record.level() <= Level::Warn {
            RECORDS.fetch_add(1, Ordering::SeqCst);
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

/// Warn and error records seen so far.
pub(crate) fn count() -> u64 {
    RECORDS.load(Ordering::SeqCst)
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
    fn warnings_and_errors_are_counted_and_never_formatted() {
        assert!(watching());
        assert_eq!(log::max_level(), LevelFilter::Warn);
        let start = count();
        emit(Level::Warn, "pdf_oxide::document");
        emit(Level::Error, "pdf_oxide");
        assert_eq!(count(), start + 2);
        // Another crate's warning during a parse counts too (fail closed).
        emit(Level::Warn, "flate2");
        assert_eq!(count(), start + 3);
        // Below warn: not enabled, not counted (the macros skip them).
        emit(Level::Info, "pdf_oxide::fonts");
        emit(Level::Debug, "pdf_oxide::fonts");
        assert_eq!(count(), start + 3);
        assert!(!log::logger().enabled(&Metadata::builder().level(Level::Info).build()));
        // The real macro, the way pdf_oxide logs: counted, the argument
        // never formatted.
        log::warn!(target: "pdf_oxide::parser", "{}", Content);
        assert_eq!(count(), start + 4);
    }

    #[test]
    fn the_static_maximum_keeps_warnings() {
        assert!(log::STATIC_MAX_LEVEL >= LevelFilter::Warn);
    }
}
