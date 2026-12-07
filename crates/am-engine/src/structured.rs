//! Epic 4 story 24 (AD-36 amended 2026-12-07, AD-42): the one reader every
//! model output the engine reads as JSON against a schema goes through
//! before any parse: a step's final message against its output schema, a
//! loop-back step's reasons object, an AI review verdict and the
//! structured-output part of Test this model.
//!
//! It accepts exactly two forms and refuses everything else:
//!
//! - **bare**: the text, trimmed of SP, HT, LF and CR, does not start with
//!   three backticks. It is returned unchanged (its whitespace too); the
//!   caller's parser decides, as before.
//! - **one fenced block**: an opening line of exactly ```` ``` ```` or
//!   ```` ```json ````, a closing line of exactly ```` ``` ````, each fence
//!   line ending in at most one CR before its LF, at least one line between
//!   them, and no line between that starts (after SP, HT, LF or CR) with three
//!   backticks. The text between the opening line's LF and the closing
//!   line, trimmed of the four whitespace characters, is returned; it must
//!   not be empty.
//!
//! Pure, over text, no serde: it never extracts JSON from prose, searches
//! for a brace, edits, repairs or re-serialises anything. Whitespace is
//! only SP, HT, LF and CR. The returned text keeps the reply's type and
//! taint: it is the caller's to carry (AD-10).

/// The four whitespace characters, the only ones trimmed on any reader
/// path.
pub const WHITESPACE: [char; 4] = [' ', '\t', '\n', '\r'];

const FENCE: &str = "```";

/// Why a reply that starts with a fence is refused. Callers word the
/// refusal as they always have and ignore the reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// The opening line is not exactly ```` ``` ```` or ```` ```json ````.
    Opening,
    /// No closing line of exactly ```` ``` ````, or text after it.
    Closing,
    /// A line between the fence lines starts with three backticks.
    Inside,
    /// Nothing but whitespace between the fence lines.
    Empty,
}

/// `text` read by the rule above: `Ok` with the bare text unchanged or the
/// fenced block's content, `Err` with why it is refused.
pub fn read(text: &str) -> Result<String, Refused> {
    let trimmed = text.trim_matches(WHITESPACE);
    if !trimmed.starts_with(FENCE) {
        return Ok(text.to_string());
    }
    let lines: Vec<&str> = trimmed.split('\n').collect();
    // Each fence line may end with one CR before its LF.
    let strip = |line: &str| -> String { line.strip_suffix('\r').unwrap_or(line).to_string() };
    let opening = strip(lines[0]);
    if opening != FENCE && opening != "```json" {
        return Err(Refused::Opening);
    }
    if lines.len() < 3 {
        return Err(Refused::Closing);
    }
    let last = lines.len() - 1;
    if strip(lines[last]) != FENCE {
        return Err(Refused::Closing);
    }
    if lines[1..last]
        .iter()
        .any(|line| line.trim_start_matches(WHITESPACE).starts_with(FENCE))
    {
        return Err(Refused::Inside);
    }
    // The bytes between the opening line's LF and the closing line's start.
    let from = lines[0].len() + 1;
    let to = trimmed.len() - lines[last].len();
    let content = trimmed[from..to].trim_matches(WHITESPACE);
    if content.is_empty() {
        return Err(Refused::Empty);
    }
    Ok(content.to_string())
}
