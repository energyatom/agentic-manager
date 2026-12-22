//! Masked key fragments (story 4.49, AD-17; DR-421): a provider that
//! refuses a key echoes its start and its end with a mask between, such as
//! `sk-proj-abc****wxyz`. One rule for the redaction layer, the config
//! check and the leak scan.

use std::ops::Range;

use super::{OPEN_PREFIXES, token_char};

/// The characters providers mask with, each with how much of a mask it is:
/// an ellipsis is one alone.
const MASK_CHARS: [(char, usize); 7] = [
    ('*', 1),
    ('.', 1),
    ('#', 1),
    ('•', 1),
    ('·', 1),
    ('●', 1),
    ('…', MASK_WEIGHT),
];

/// Characters a key may hold itself that providers mask with too: only a
/// run of one of them is a mask (`sk-ab-cd` holds none).
const KEY_MASKS: &[u8] = b"xX-_";

/// The least a run of mask characters weighs to be a mask, so that
/// `**bold**`, `..`, `--flag` and a file's extension are none.
const MASK_WEIGHT: usize = 3;

/// How many characters of a value's start and of its end are compared, at
/// most and at least. Once the most match, further characters change
/// nothing, so a caller cannot learn a value one character at a time.
const SHOWN: usize = 4;
const SHOWN_MIN: usize = 3;

/// The shortest value whose start and end are looked for.
const VALUE_MIN: usize = 8;

/// How far from a mask a value's start or end is looked for, in bytes, and
/// how many masks one fragment of a value may have.
const REACH: usize = 128;
const MASKS: usize = 8;

/// True for a character a mask is written with, a JSON escape's `\`
/// included: a stream that must cut a line keeps a run of them back.
pub(super) fn mask_char(c: char) -> bool {
    c == '\\' || MASK_CHARS.iter().any(|(m, _)| *m == c)
}

/// The byte ranges of the masked key fragments in `text`, in order and
/// disjoint: a start, a mask and an end, where the start begins with a
/// known key prefix, or the start and the end are those of one of `values`
/// (in any ASCII case). A start with no end is left, and so is a mask with
/// no start. It holds no registered value. Linear in the text, for a given
/// list of values.
pub fn masked_spans(text: &str, values: &[String]) -> Vec<Range<usize>> {
    let masks = masks(text);
    let mut spans: Vec<Range<usize>> = Vec::new();
    for n in 0..masks.len() {
        if spans.last().is_some_and(|s| masks[n].start < s.end) {
            continue;
        }
        let from = match n {
            0 => 0,
            _ => masks[n - 1].end,
        };
        let shape = shape_start(text, from, &masks[n])
            .and_then(|start| Some(start..shape_end(text, &masks[n..])?));
        let value = values
            .iter()
            .filter_map(|v| value_span(text, from, &masks[n..], v.as_bytes()))
            .reduce(|a, b| a.start.min(b.start)..a.end.max(b.end));
        match (shape, value) {
            (Some(a), Some(b)) => spans.push(a.start.min(b.start)..a.end.max(b.end)),
            (Some(span), None) | (None, Some(span)) => spans.push(span),
            (None, None) => {}
        }
    }
    spans
}

/// The masks of `text`, in order and disjoint: its maximal runs of mask
/// characters, and of one repeated [`KEY_MASKS`] character, that weigh
/// enough.
fn masks(text: &str) -> Vec<Range<usize>> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let (mut at, mut start, mut weight) = (0, 0, 0);
    while at < text.len() {
        if let Some((len, w)) = mask_unit(&text[at..]) {
            if weight == 0 {
                start = at;
            }
            weight += w;
            at += len;
            continue;
        }
        if weight >= MASK_WEIGHT {
            found.push(start..at);
        }
        weight = 0;
        if KEY_MASKS.contains(&bytes[at]) {
            let run = bytes[at..].iter().take_while(|b| **b == bytes[at]).count();
            if run >= MASK_WEIGHT {
                found.push(at..at + run);
            }
            at += run;
            continue;
        }
        at += text[at..].chars().next().map_or(1, char::len_utf8);
    }
    if weight >= MASK_WEIGHT {
        found.push(start..at);
    }
    found
}

/// The mask character `text` begins with, as itself or as a JSON escape
/// (`\u2026`, also escaped again): its length in bytes and its weight.
fn mask_unit(text: &str) -> Option<(usize, usize)> {
    let first = text.chars().next()?;
    if first != '\\' {
        return MASK_CHARS
            .iter()
            .find(|(m, _)| *m == first)
            .map(|(m, w)| (m.len_utf8(), *w));
    }
    let slashes = text.bytes().take(SHOWN).take_while(|b| *b == b'\\').count();
    let code = text[slashes..].strip_prefix('u')?.get(..4)?;
    let code = u32::from_str_radix(code, 16).ok()?;
    MASK_CHARS
        .iter()
        .find(|(m, _)| u32::from(*m) == code)
        .map(|(_, w)| (slashes + 5, *w))
}

/// How many characters at either end of `mask` may be the key's own: all but
/// the least a mask takes, when a key may hold the mask's character
/// (`sk-` then `-----`).
fn spare(text: &str, mask: &Range<usize>) -> usize {
    if KEY_MASKS.contains(&text.as_bytes()[mask.start]) {
        mask.len() - MASK_WEIGHT
    } else {
        0
    }
}

/// Where a key-shaped start that runs up to `mask` begins, at or after
/// `from`: a known prefix at a token boundary, then key characters only.
fn shape_start(text: &str, from: usize, mask: &Range<usize>) -> Option<usize> {
    let to = mask.start;
    let run = text[from..to].trim_end_matches(token_char).len() + from;
    let shown = to + spare(text, mask);
    // Key characters are ASCII, so every position is a character's.
    (run..to).find(|p| starts_token(text.as_bytes(), *p) && has_prefix(&text[*p..shown]))
}

/// True when `start` begins with a known key prefix.
pub(super) fn has_prefix(start: &str) -> bool {
    OPEN_PREFIXES.iter().any(|(p, _)| start.starts_with(p))
        || start.starts_with("AKIA")
        || start.starts_with("AIza")
        || start.strip_prefix("xox").is_some_and(|rest| {
            rest.starts_with(|c| "abprs".contains(c)) && rest[1..].starts_with('-')
        })
}

/// Where the fragment that begins before `masks[0]` ends: the key
/// characters after the mask, and after each mask that follows them (or
/// that mask) at once. `None` when none follow.
fn shape_end(text: &str, masks: &[Range<usize>]) -> Option<usize> {
    let mut end = None;
    let mut at = masks[0].start;
    for mask in masks {
        if mask.start > at {
            break;
        }
        if mask.end <= at {
            continue; // a run of a key character, among those after a mask
        }
        let rest = &text[mask.end..];
        let run = rest.len() - rest.trim_start_matches(token_char).len();
        at = mask.end + run;
        if run > 0 {
            end = Some(at);
        }
    }
    end
}

/// The fragment around `masks[0]` that shows `value`'s start and end.
fn value_span(
    text: &str,
    from: usize,
    masks: &[Range<usize>],
    value: &[u8],
) -> Option<Range<usize>> {
    if value.len() < VALUE_MIN {
        return None;
    }
    let bytes = text.as_bytes();
    let shows = |shown: &[u8], of: &[u8]| {
        shown.eq_ignore_ascii_case(of) && shown.iter().any(u8::is_ascii_alphanumeric)
    };
    let to = masks[0].start;
    let near = (from.max(to.saturating_sub(REACH))..to)
        .rev()
        .take_while(|p| !bytes[*p].is_ascii_whitespace())
        .last()?;
    // What is shown ends at the mask; when a key may hold the mask's
    // character, the last of it may lie in the run.
    let starts = |p: usize, k: usize| shows(&bytes[p..p + k], &value[..k]);
    let start = (near..to).find(|p| {
        let k = SHOWN.min(to - p);
        text.is_char_boundary(*p)
            && starts_token(bytes, *p)
            && (k >= SHOWN_MIN && starts(*p, k)
                || k < SHOWN && p + SHOWN <= to + spare(text, &masks[0]) && starts(*p, SHOWN))
    })?;
    let ends = |e: usize, k: usize| shows(&bytes[e - k..e], &value[value.len() - k..]);
    let mut end = None;
    for (n, mask) in masks.iter().enumerate().take(MASKS) {
        let next = masks.get(n + 1).map_or(text.len(), |m| m.start);
        let far = (mask.end..next.min(mask.end + REACH))
            .take_while(|p| !bytes[*p].is_ascii_whitespace())
            .last()
            .map_or(mask.end, |p| p + 1);
        let found = (mask.end + 1..=far).rev().find(|e| {
            let k = SHOWN.min(e - mask.end);
            text.is_char_boundary(*e)
                && !bytes.get(*e).is_some_and(u8::is_ascii_alphanumeric)
                && (k >= SHOWN_MIN && ends(*e, k)
                    || k < SHOWN && e + spare(text, mask) >= mask.end + SHOWN && ends(*e, SHOWN))
        });
        end = found.or(end);
        if far != next {
            break;
        }
    }
    Some(start..end?)
}

/// True when a token can begin at `at`: after no letter or digit, or after
/// an escape that ends in one: `\n`, `\r`, `\t`, `\u003c`, `\x3c`, `%3D`.
pub(super) fn starts_token(bytes: &[u8], at: usize) -> bool {
    let hex = |digits: &[u8]| digits.iter().all(u8::is_ascii_hexdigit);
    match &bytes[..at] {
        [] | [.., b'\\', b'n' | b'r' | b't'] => true,
        [.., b'\\', b'u', a, b, c, d] if hex(&[*a, *b, *c, *d]) => true,
        [.., b'\\', b'x', a, b] | [.., b'%', a, b] if hex(&[*a, *b]) => true,
        [.., last] => !last.is_ascii_alphanumeric(),
    }
}
