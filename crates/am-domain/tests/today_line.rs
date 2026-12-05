//! Epic 4 story 23, "Every step is told today's date" (AD-27 Today line,
//! amended 2026-12-05; matrix rows 3, 3b, 3c, 3d): the one constructor of
//! the line, `am_domain::today::today_line`, through am-domain's public API.
//!
//! - The line is `Today is <YYYY-MM-DD> (<IANA zone>, UTC<±HH:MM>).`: the
//!   civil date in the zone at the instant, the zone's IANA name, the offset
//!   at that instant (DST followed), always signed, `HH:MM`.
//! - The label is exactly `Today`.
//! - A zone with no IANA name (a fixed offset) is an error, never a
//!   fallback.
//! - `zone_of_line` reads the zone name back out of a line (the store
//!   check rebuilds the line from it).
//!
//! Instants are fixed test values; no clock is read. Written before
//! `today.rs` exists (tests first, 2026-12-05).
#![forbid(unsafe_code)]

use am_domain::today::{TODAY_LABEL, TodayError, today_line, zone_of_line};
use jiff::Timestamp;
use jiff::tz::{Offset, TimeZone};

fn at(text: &str) -> Timestamp {
    text.parse().unwrap()
}

fn zone(name: &str) -> TimeZone {
    TimeZone::get(name).unwrap()
}

fn line(instant: &str, name: &str) -> String {
    today_line(at(instant), &zone(name))
        .unwrap_or_else(|e| panic!("{instant} {name}: {e}"))
        .text()
        .to_string()
}

#[test]
fn the_label_is_today() {
    assert_eq!(TODAY_LABEL, "Today");
}

/// Row 3: the plan's own example, word for word.
#[test]
fn row_3_kolkata_morning() {
    assert_eq!(
        line("2026-12-05T06:30:00Z", "Asia/Kolkata"),
        "Today is 2026-12-05 (Asia/Kolkata, UTC+05:30)."
    );
}

/// Row 3b: the date is the zone's civil date, not UTC's.
#[test]
fn row_3b_kolkata_evening_is_tomorrow() {
    assert_eq!(
        line("2026-12-05T20:00:00Z", "Asia/Kolkata"),
        "Today is 2026-12-06 (Asia/Kolkata, UTC+05:30)."
    );
}

/// Row 3c: a zone behind UTC is still the day before; the sign is `-`.
#[test]
fn row_3c_new_york_early_utc_is_yesterday() {
    assert_eq!(
        line("2026-12-05T03:00:00Z", "America/New_York"),
        "Today is 2026-12-04 (America/New_York, UTC-05:00)."
    );
}

/// Row 3d: the offset is the one at the instant (DST followed); UTC itself
/// is signed `+00:00`.
#[test]
fn row_3d_dst_follows_the_instant_and_utc_is_signed() {
    assert_eq!(
        line("2026-03-08T06:00:00Z", "America/New_York"),
        "Today is 2026-03-08 (America/New_York, UTC-05:00)."
    );
    assert_eq!(
        line("2026-03-08T08:00:00Z", "America/New_York"),
        "Today is 2026-03-08 (America/New_York, UTC-04:00)."
    );
    assert_eq!(
        line("2026-12-05T06:30:00Z", "UTC"),
        "Today is 2026-12-05 (UTC, UTC+00:00)."
    );
    assert_eq!(
        today_line(at("2026-12-05T06:30:00Z"), &TimeZone::UTC)
            .unwrap()
            .text(),
        "Today is 2026-12-05 (UTC, UTC+00:00)."
    );
}

/// The name is the zone's canonical IANA name, whatever spelling it was
/// loaded by; the line is the line alone (no heading, one line).
#[test]
fn the_name_is_the_iana_name_and_the_text_is_one_line() {
    let text = today_line(at("2026-12-05T06:30:00Z"), &zone("asia/KOLKATA"))
        .unwrap()
        .text()
        .to_string();
    assert_eq!(text, "Today is 2026-12-05 (Asia/Kolkata, UTC+05:30).");
    assert!(!text.contains('\n') && !text.starts_with('#'), "{text:?}");
}

/// A zone with no IANA name (a fixed offset) is an error, never a fallback
/// to UTC or to the offset.
#[test]
fn a_zone_with_no_iana_name_is_an_error() {
    let fixed = TimeZone::fixed(Offset::constant(5));
    let refused = today_line(at("2026-12-05T06:30:00Z"), &fixed);
    let err: TodayError = refused.expect_err("a fixed offset has no IANA name");
    let words = err.to_string();
    assert!(!words.is_empty());
    assert!(
        words.to_lowercase().contains("iana") || words.to_lowercase().contains("zone"),
        "the refusal says why: {words}"
    );
}

/// The store check reads the zone back from a line, and only from a
/// well-formed one.
#[test]
fn zone_of_line_reads_the_name_back() {
    assert_eq!(
        zone_of_line("Today is 2026-12-05 (Asia/Kolkata, UTC+05:30)."),
        Some("Asia/Kolkata")
    );
    assert_eq!(
        zone_of_line("Today is 2026-12-04 (America/New_York, UTC-05:00)."),
        Some("America/New_York")
    );
    assert_eq!(
        zone_of_line("Today is 2026-12-05 (UTC, UTC+00:00)."),
        Some("UTC")
    );
    for bad in [
        "",
        "Today is 2026-12-05.",
        "Yesterday was (Asia/Kolkata, UTC+05:30).",
    ] {
        assert_eq!(zone_of_line(bad), None, "{bad:?}");
    }
    // Round trip: the line the constructor builds names its own zone.
    for (instant, name) in [
        ("2026-12-05T06:30:00Z", "Asia/Kolkata"),
        ("2026-03-08T08:00:00Z", "America/New_York"),
    ] {
        let text = line(instant, name);
        assert_eq!(zone_of_line(&text), Some(name), "{text}");
    }
}
