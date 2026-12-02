//! Story 3.11 review round 2, N3: the holder's real start time read from
//! `ps -o lstart=` (local wall-clock time) is turned into an instant with
//! the system's zone; in the autumn clock-change hour the wall time is
//! ambiguous, and the later instant is used (so a genuine holder is never
//! judged started after its record by an hour); a wall time in the spring
//! gap does not exist and is refused.
//!
//! ```text
//! am_app::stop_watch::lstart_instant(text: &str, tz: &jiff::tz::TimeZone) -> Option<jiff::Timestamp>
//! ```
#![forbid(unsafe_code)]

use am_app::stop_watch::lstart_instant;

fn new_york() -> jiff::tz::TimeZone {
    jiff::tz::TimeZone::get("America/New_York").unwrap()
}

#[test]
fn an_ordinary_lstart_is_read_in_the_zone() {
    let at = lstart_instant("Wed Dec  2 04:46:22 2026", &new_york()).unwrap();
    assert_eq!(at.to_string(), "2026-12-02T09:46:22Z");
}

#[test]
fn an_ambiguous_lstart_in_the_autumn_hour_is_the_later_instant() {
    // 01:30 happens twice on 2026-11-01 in New York: 05:30Z (EDT) and
    // 06:30Z (EST).
    let at = lstart_instant("Sun Nov  1 01:30:00 2026", &new_york()).unwrap();
    assert_eq!(at.to_string(), "2026-11-01T06:30:00Z");
}

#[test]
fn an_lstart_in_the_spring_gap_is_refused() {
    // 02:30 never happens on 2026-03-08 in New York.
    assert_eq!(
        lstart_instant("Sun Mar  8 02:30:00 2026", &new_york()),
        None
    );
}
