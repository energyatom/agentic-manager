//! The Today line (AD-27, amended 2026-12-05; story 4.23): the one
//! engine-provided [`Instruction`] that tells every step attempt today's
//! date.
//!
//! The line reads `Today is <YYYY-MM-DD> (<IANA zone>, UTC<±HH:MM>).`: the
//! civil date in the zone at the attempt's start instant, the zone's IANA
//! name, and the zone's offset at that instant (DST followed), always
//! signed. [`today_line`] is the only code that builds this text; it takes
//! the instant and the zone as typed values and never free text, and a zone
//! with no IANA name is an error, never a fallback.
//!
//! ```
//! use am_domain::today::{TODAY_LABEL, today_line, zone_of_line};
//! use jiff::tz::TimeZone;
//! let zone = TimeZone::get("Asia/Kolkata").unwrap();
//! let line = today_line("2026-12-05T06:30:00Z".parse().unwrap(), &zone).unwrap();
//! assert_eq!(line.text(), "Today is 2026-12-05 (Asia/Kolkata, UTC+05:30).");
//! assert_eq!(zone_of_line(line.text()), Some("Asia/Kolkata"));
//! assert_eq!(TODAY_LABEL, "Today");
//! ```

use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::{Offset, TimeZone};

use crate::content::Instruction;

/// The label of the Today part, exactly.
pub const TODAY_LABEL: &str = "Today";

/// The words that open every Today line.
const OPENING: &str = "Today is ";

/// Why a Today line could not be built.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TodayError {
    /// The zone was not loaded from the IANA time zone database, so it has
    /// no name to state (a fixed offset, a POSIX rule or an unknown zone).
    #[error(
        "the company time zone has no IANA name (a fixed offset or an unknown zone), so today's date cannot be stated; set company.timezone to an IANA zone such as Region/City"
    )]
    NoIanaName,
}

/// The one constructor of the Today line: the civil date of `at` in `zone`,
/// the zone's IANA name and its offset at `at`.
pub fn today_line(at: Timestamp, zone: &TimeZone) -> Result<Instruction, TodayError> {
    let name = zone.iana_name().ok_or(TodayError::NoIanaName)?;
    let date = at.to_zoned_datetime(zone.clone()).date();
    let offset = zone.to_offset(at);
    Ok(Instruction::fixed(format_line(date, name, offset)))
}

/// The line from typed parts only.
fn format_line(date: Date, name: &str, offset: Offset) -> String {
    let seconds = offset.seconds();
    let sign = if seconds < 0 { '-' } else { '+' };
    let minutes = seconds.unsigned_abs() / 60;
    format!(
        "{OPENING}{date} ({name}, UTC{sign}{:02}:{:02}).",
        minutes / 60,
        minutes % 60
    )
}

/// The zone name a well-formed Today line states, or `None` when `text` is
/// not shaped like one. The store rebuilds the line from this name with
/// [`today_line`] and compares, so a malformed or forged line never passes.
pub fn zone_of_line(text: &str) -> Option<&str> {
    let rest = text.strip_prefix(OPENING)?;
    let (_date, rest) = rest.split_once(" (")?;
    let (name, rest) = rest.split_once(", UTC")?;
    let offset = rest.strip_suffix(").")?;
    if name.is_empty() || offset.is_empty() || name.contains(['(', ')', ',', ' ']) {
        return None;
    }
    Some(name)
}
