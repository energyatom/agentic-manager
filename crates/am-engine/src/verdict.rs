//! Epic 3 story 16 (AD-42; owner condition C4): the AI reviewer's verdict
//! grammar, exact. It is the only thing between a model reply and a
//! released hand-off, so it reads approve only on an exact, unambiguous
//! match; every other reply is [`Reading::Unclear`] with its reason:
//!
//! 1. no tool call, a normal end of turn, at most [`REPLY_MAX_BYTES`];
//! 2. the text goes through the one structured-output reader
//!    ([`crate::structured::read`], story 4.24, AD-36 amended 2026-12-07):
//!    the bare object, or exactly one fenced block with nothing around it;
//!    a refused reply is `Shape`. The returned text, trimmed of ASCII SP,
//!    HT, LF and CR, starts with `{` and ends with `}`;
//! 3. it is exactly one JSON object (RFC 8259, the whole text);
//! 4. its keys are within `verdict`, `note` and `branch`, each once
//!    (a duplicate is found, never last-wins);
//! 5. the raw `verdict` token is byte-equal to `"approve"`, `"return"` or
//!    `"reject"` (no escape, no padding, no other case);
//! 6. `note` is a string of at most [`NOTE_MAX_CHARS`] characters, required
//!    and not blank for return and reject;
//! 7. `branch` only with return, only on a fan-in, byte-equal to one of
//!    its pinned branch keys.
//!
//! Pure: no store, no model. The review driver (`crate::review`) is its one
//! caller (`cargo xtask check-deps`).

use std::collections::BTreeMap;

use am_domain::StopReason;
use serde_json::value::RawValue;

use crate::structured;

/// The longest reply read, in bytes, before trimming.
pub const REPLY_MAX_BYTES: usize = 8192;
/// The longest note, in characters.
pub const NOTE_MAX_CHARS: usize = 4000;

/// A review attempt's final reply, as the grammar reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewReply {
    pub text: String,
    pub stop: StopReason,
    pub tool_calls: usize,
}

/// A verdict the grammar read. `Approve` is built only by [`read`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Approve {
        note: Option<String>,
    },
    Return {
        note: String,
        branch: Option<String>,
    },
    Reject {
        note: String,
    },
}

/// Why a reply is unclear (its code is journaled on the verdict row).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unclear {
    Stop,
    Tool,
    Size,
    Shape,
    Json,
    Keys,
    Verdict,
    Note,
    Branch,
}

impl Unclear {
    pub fn code(&self) -> &'static str {
        match self {
            Unclear::Stop => "stop",
            Unclear::Tool => "tool",
            Unclear::Size => "size",
            Unclear::Shape => "shape",
            Unclear::Json => "json",
            Unclear::Keys => "keys",
            Unclear::Verdict => "verdict",
            Unclear::Note => "note",
            Unclear::Branch => "branch",
        }
    }
}

/// What a reply reads as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reading {
    Clear(Verdict),
    Unclear(Unclear),
}

/// The members of the valid JSON object `t` at its top level (a key
/// written twice counts twice, whatever its escapes).
fn members(t: &str) -> usize {
    let (mut depth, mut in_str, mut escaped, mut n) = (0usize, false, false, 0usize);
    for b in t.bytes() {
        if in_str {
            match b {
                _ if escaped => escaped = false,
                b'\\' => escaped = true,
                b'"' => in_str = false,
                _ => {}
            }
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'{' | b'[' => depth += 1,
            b'}' | b']' => depth = depth.saturating_sub(1),
            b':' if depth == 1 => n += 1,
            _ => {}
        }
    }
    n
}

/// Reads `reply` by the grammar above. `branch_keys`: the pinned branch
/// keys when the reviewed producer is a fan-in, `None` when it is not.
pub fn read(reply: &ReviewReply, branch_keys: Option<&[String]>) -> Reading {
    match read_clear(reply, branch_keys) {
        Ok(v) => Reading::Clear(v),
        Err(u) => Reading::Unclear(u),
    }
}

fn read_clear(reply: &ReviewReply, branch_keys: Option<&[String]>) -> Result<Verdict, Unclear> {
    if reply.tool_calls > 0 {
        return Err(Unclear::Tool);
    }
    if reply.stop != StopReason::EndTurn {
        return Err(Unclear::Stop);
    }
    if reply.text.len() > REPLY_MAX_BYTES {
        return Err(Unclear::Size);
    }
    // Story 4.24 (AD-36 amended 2026-12-07): the one structured-output
    // reader, after the size check; what it refuses is `Shape`, as before.
    let text = structured::read(&reply.text).map_err(|_| Unclear::Shape)?;
    let t = text.trim_matches(structured::WHITESPACE);
    if !(t.len() >= 2 && t.starts_with('{') && t.ends_with('}')) {
        return Err(Unclear::Shape);
    }
    let map: BTreeMap<String, Box<RawValue>> =
        serde_json::from_str(t).map_err(|_| Unclear::Json)?;
    if map.len() != members(t)
        || map
            .keys()
            .any(|k| !matches!(k.as_str(), "verdict" | "note" | "branch"))
    {
        return Err(Unclear::Keys);
    }
    let string = |key: &str| {
        map.get(key)
            .map(|raw| serde_json::from_str::<String>(raw.get()))
    };
    let word = match map.get("verdict").map(|raw| raw.get()) {
        Some(w @ ("\"approve\"" | "\"return\"" | "\"reject\"")) => w,
        _ => return Err(Unclear::Verdict),
    };
    let note = match string("note") {
        None => None,
        Some(Ok(n)) if n.chars().count() <= NOTE_MAX_CHARS => Some(n),
        Some(_) => return Err(Unclear::Note),
    };
    let blank = note.as_deref().is_none_or(|n| n.trim().is_empty());
    let branch = match (string("branch"), word, branch_keys) {
        (None, ..) => None,
        (Some(Ok(b)), "\"return\"", Some(keys)) if keys.contains(&b) => Some(b),
        _ => return Err(Unclear::Branch),
    };
    match (word, note) {
        ("\"approve\"", note) => Ok(Verdict::Approve {
            note: note.filter(|_| !blank),
        }),
        (_, _) if blank => Err(Unclear::Note),
        ("\"return\"", Some(note)) => Ok(Verdict::Return { note, branch }),
        (_, Some(note)) => Ok(Verdict::Reject { note }),
        (_, None) => Err(Unclear::Note),
    }
}
