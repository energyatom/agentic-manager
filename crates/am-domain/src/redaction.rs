//! The redaction layer's matcher and registry (story 2.5, AD-17; owner Q1,
//! 2026-11-25: they live in am-domain so that no sink can be built without
//! them).
//!
//! - **Key shapes:** a value shaped like a known provider key, or a PEM
//!   private-key block. The rule is the one am-config's secret check has
//!   applied since story 1.4 (owner decision c, 2026-11-20; DR-012), moved
//!   here so config checks and redaction share it: open-ended prefixes
//!   (`sk-ant-`, `ghp_`, `github_pat_`, `hf_`, `xox?-`) need at least 8 more
//!   key characters, `sk-` at least 20, `AKIA` 16 upper-case letters or
//!   digits, `AIza` 35, so that a bare word such as `hf_` or `sk-short` is
//!   left as it is.
//! - **The registry:** a process-wide list of secret values. Every
//!   [`crate::SecretString::new`] registers its value; [`register`] serves the
//!   secrets that are not `SecretString`s (AD-26's MCP environment values,
//!   AD-45's search secret). A value under [`MIN_REGISTERED`] characters is
//!   never registered. A value stays registered for the process's life (a
//!   dropped `SecretString` included): the layer holds registered values only
//!   to replace them (AD-17), and that copy is not wiped (register row, Q8).
//!
//! [`redact`] replaces every key-shaped token whole, and every run of 16 or
//! more bytes that is a piece of a registered value, of its JSON-escaped
//! forms (with and without `\/`), of its `{:?}` form (between the
//! quotes), or (story 4.27, DR-211) of its percent-encoded and
//! twice-JSON-escaped forms, in any ASCII case, by [`MARKER`]; a PGP
//! armored private key is a key shape like a PEM block (DR-208);
//! overlapping matches become one marker, so a registered `Bearer <key>`
//! goes whole and no character of overlapping copies is left. Every sink
//! calls it before text leaves the process or is stored: the log sink and
//! the CLI's writers (am-app, through [`StreamRedactor`]), the audit log of
//! both chains (am-store), provider error bodies (am-providers). Nothing
//! turns it off. Both matchers run in time linear in the text (review round
//! 1, I1).
//!
//! Story 2.5, review round 1, I3 (manager's triage, 2026-11-26): no caller
//! outside am-domain can ask how much of a registered value its text
//! matches. The matcher's helpers are am-domain's own, and none of these
//! compiles in another crate (tester, 2026-11-26):
//!
//! ```compile_fail
//! let _ = am_domain::redaction::settled("ok: c25");
//! ```
//!
//! ```compile_fail
//! let _ = am_domain::redaction::secret_spans("ok: c25");
//! ```
//!
//! Manager decision, 2026-11-26: `key_spans` stays public (shape-only). It
//! matches key shapes alone and holds no registered value, so it is no
//! oracle; am-testkit's leak scanner uses it, and `cargo xtask check-deps`
//! refuses it outside am-domain and am-testkit:
//!
//! ```
//! let _ = am_domain::redaction::key_spans("ok: c25");
//! ```
//!
//! Story 4.49 (DR-421): a masked key fragment, its start and end with `*`,
//! `.`, `…` or a run of one `x`, `X`, `-` or `_` between, is replaced whole
//! too ([`masked_spans`]):
//! by its known prefix, or by a registered value's first and last
//! characters, of which at most four each are compared. [`masked_spans`]
//! holds no registered value and is guarded as `key_spans` is.

mod masked;
pub use masked::masked_spans;

use std::collections::HashMap;
use std::ops::Range;
use std::sync::{LazyLock, RwLock};

/// What every redacted value becomes.
pub const MARKER: &str = "[redacted]";

/// The fewest characters a registered value has: a shorter value (a dummy
/// key such as `lm-studio`) is never registered (review round 1, N4).
pub const MIN_REGISTERED: usize = 16;

/// The length, in bytes, of a piece of a registered form that is redacted
/// alone (the leak scanner's fragment, review round 1, I2).
const PIECE: usize = 16;

/// The registered values and every piece of their forms.
#[derive(Default)]
struct Registry {
    values: Vec<String>,
    /// Each value's raw, JSON-escaped (with and without `\/`) and `{:?}`
    /// forms, each once.
    forms: Vec<Vec<u8>>,
    /// Every [`PIECE`]-byte window of every form: (form, offset).
    windows: HashMap<[u8; PIECE], Vec<(usize, usize)>>,
    /// The first two bytes of every window, as a 65,536-bit set: most
    /// positions of a text are passed over on one bit test.
    pairs: Vec<u64>,
}

static REGISTRY: LazyLock<RwLock<Registry>> = LazyLock::new(|| {
    RwLock::new(Registry {
        pairs: vec![0; 1 << 10],
        ..Registry::default()
    })
});

/// Registers `value` for the process's life: from now on [`redact`]
/// replaces it, any piece of 16 bytes or more of it and its escaped forms,
/// and [`holds_secret`] finds them. Ignored under [`MIN_REGISTERED`]
/// characters.
pub fn register(value: &str) {
    if value.chars().count() < MIN_REGISTERED {
        return;
    }
    let mut reg = REGISTRY.write().unwrap_or_else(|e| e.into_inner());
    if reg.values.iter().any(|v| v == value) {
        return;
    }
    reg.values.push(value.to_string());
    // Story 4.27 (DR-211): forms are kept ASCII-lowercased and texts are
    // compared lowercased, so any case variant matches (the byte length is
    // the same, so a span in the folded text is the span in the text).
    for form in forms_of(value) {
        let form = form.to_ascii_lowercase();
        if reg.forms.contains(&form) {
            continue;
        }
        let f = reg.forms.len();
        for (offset, window) in form.windows(PIECE).enumerate() {
            let pair = pair_of(window[0], window[1]);
            reg.pairs[pair >> 6] |= 1 << (pair & 63);
            let key: [u8; PIECE] = window.try_into().expect("a window of PIECE bytes");
            reg.windows.entry(key).or_default().push((f, offset));
        }
        reg.forms.push(form);
    }
}

/// True when `text` holds a known key shape, a registered piece or a masked
/// key fragment (story 4.49). For whole keys it matches exactly the shapes
/// am-config's secret check matched before story 2.5 (DR-012).
pub fn holds_secret(text: &str) -> bool {
    if text.contains(PEM_BEGIN) && text.contains(PEM_PRIVATE) {
        return true;
    }
    !shape_spans(text, &[]).is_empty()
        || !registered_spans(text).is_empty()
        || !registered_masked_spans(text).is_empty()
}

/// The masked key fragments of `text` (story 4.49): of a known key shape,
/// or of a registered value.
fn registered_masked_spans(text: &str) -> Vec<Range<usize>> {
    let reg = REGISTRY.read().unwrap_or_else(|e| e.into_inner());
    masked_spans(text, &reg.values)
}

/// True when `text` holds a known key shape, whole or masked (story 4.49),
/// or a registered value whole (raw or in one of its escaped forms), never
/// only a piece of one: the config check's matcher (matrix row 18), so
/// loading or writing config is no piece oracle (story 2.5, review round 3,
/// S1).
pub fn holds_secret_whole(text: &str) -> bool {
    if text.contains(PEM_BEGIN) && text.contains(PEM_PRIVATE) {
        return true;
    }
    if !shape_spans(text, &[]).is_empty() || !masked_spans(text, &[]).is_empty() {
        return true;
    }
    let reg = REGISTRY.read().unwrap_or_else(|e| e.into_inner());
    let folded = text.to_ascii_lowercase();
    reg.forms.iter().any(|form| {
        folded
            .as_bytes()
            .windows(form.len())
            .any(|w| w == form.as_slice())
    })
}

/// True when `name`, a word typed where a model's name belongs, is shaped
/// as a key (story 4.49; owner, 2026-12-22): it begins with a known key
/// prefix, holds a key shape, whole or masked, or holds a run of 16 or more
/// base64 characters, as a PEM body's tail is redacted by. A `/` parts a
/// provider's name from a model's, so each part is looked at alone. Shape
/// only: it holds no registered value.
pub fn key_shaped_name(name: &str) -> bool {
    masked::has_prefix(name)
        || !key_spans(name).is_empty()
        || !masked_spans(name, &[]).is_empty()
        || name.split('/').any(|part| redact_base64_runs(part) != part)
}

/// True when `name`, typed where a model's name belongs, is refused as a key
/// before it is sent or stored (story 12.48; owner, 2027-01-01). As
/// [`key_shaped_name`], but a run of 16 or more letters, digits, `+` or `=`
/// counts only with a digit in it, as a real provider's name is such a run
/// of letters (`togethercomputer`). Story 12.49 (owner, 2027-01-01): a known
/// beginning counts after leading spaces and after each `/`, `:` and space
/// too. It misses a key with no known prefix that is shorter, has no digit,
/// or is broken by other characters.
pub fn key_shaped_model(name: &str) -> bool {
    let in_run = |c: char| c.is_ascii_alphanumeric() || c == '+' || c == '=';
    let parts = |c: char| c == '/' || c == ':' || c.is_whitespace();
    name.split(parts).any(masked::has_prefix)
        || !key_spans(name).is_empty()
        || !masked_spans(name, &[]).is_empty()
        || name
            .split(|c: char| !in_run(c))
            .any(|run| run.len() >= PIECE && run.contains(|c: char| c.is_ascii_digit()))
}

/// `name`, a model's name, as it is stored and said: [`MARKER`] when it is
/// shaped as a key ([`key_shaped_model`]), else as it is (story 12.49).
pub fn shown_model(name: &str) -> String {
    if key_shaped_model(name) {
        MARKER.to_string()
    } else {
        name.to_string()
    }
}

/// The byte ranges of the whole key-shaped tokens in `text`, in order: a
/// token from its prefix to its last key character, and a PEM private-key
/// block from its `-----BEGIN` line through its `-----END … PRIVATE
/// KEY-----` line (to the end of `text` when no end line follows). Empty for
/// DR-012's short forms. Key shapes only: it holds no registered value.
pub fn key_spans(text: &str) -> Vec<Range<usize>> {
    let pems: Vec<Range<usize>> = pem_blocks(text).into_iter().map(|(r, _)| r).collect();
    let mut spans = shape_spans(text, &pems);
    spans.extend(pems);
    spans.sort_by_key(|r| r.start);
    spans
}

/// `text` with every key-shaped token, every registered piece and every
/// masked key fragment replaced by [`MARKER`].
pub fn redact(text: &str) -> String {
    let spans = secret_spans(text);
    if spans.is_empty() {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    for span in spans {
        out.push_str(&text[from..span.start]);
        out.push_str(MARKER);
        from = span.end;
    }
    out.push_str(&text[from..]);
    out
}

/// The byte ranges [`redact`] replaces in `text`: key shapes, registered
/// pieces and masked fragments, sorted, overlapping ones merged.
pub(crate) fn secret_spans(text: &str) -> Vec<Range<usize>> {
    let mut spans = key_spans(text);
    spans.extend(registered_spans(text));
    spans.extend(registered_masked_spans(text));
    spans.sort_by_key(|r| (r.start, std::cmp::Reverse(r.end)));
    let mut merged: Vec<Range<usize>> = Vec::with_capacity(spans.len());
    for span in spans {
        match merged.last_mut() {
            Some(last) if span.start < last.end => last.end = last.end.max(span.end),
            _ => merged.push(span),
        }
    }
    merged
}

/// The most text a [`StreamRedactor`] holds back (review round 2, R2).
const HOLD_CAP: usize = 64 * 1024;

/// The most of a PEM block a [`StreamRedactor`] holds (review round 3, S3).
const BLOCK_BOUND: usize = 16 * 1024;

/// The most text kept back at the cap, or across a block's clear (review
/// round 3, S3 and S4): enough for any key or end line.
const TAIL_BOUND: usize = 1024;

/// Story 4.27, review round 1 (M1), and story 4.41 (DR-212; owner,
/// 2026-12-19): after a held block (PEM or PGP) passes its 16 KiB bound or
/// ends early, how far its tail goes, until the block's end line, with
/// every base64 run redacted.
const OVERFLOW_TAIL_BOUND: usize = 1024 * 1024;

/// Redacts a stream of text written in pieces (a command's stdout, say)
/// (story 2.5, review round 1, I3). A complete line goes out, redacted, on
/// [`StreamRedactor::push`]; the rest of a line is held back until its line
/// end or [`StreamRedactor::finish`], whatever it holds, so a secret split
/// across writes (and flushes) is still matched whole, and what is held
/// back never tells how much of a registered value it matches.
///
/// Review rounds 2 and 3 (R2, S3–S5):
/// - a push without a line end costs nothing but the append; at most 64 KiB
///   of a line is held, and past that the line goes out redacted (fail
///   closed), but a trailing run of key characters or a `-----BEGIN` near
///   its end (up to 1 KiB) is kept back, so a key or a header split by the
///   cap is still matched whole;
/// - a PEM private-key block whose header line has come is held line by
///   line until its end line (then it goes out as `[redacted]`), or until a
///   line that cannot be PEM body (not base64, not a `Name: value` header,
///   not blank), or past 16 KiB; then what was held goes out as
///   `[redacted]` and the stream goes on. Only each new line is looked at;
/// - after a line ends a block early (a lone header, or a body behind a
///   prefix such as `cat -n`, a diff `-` or a `> ` quote), each line of the
///   next 16 KiB, until the block's end line, goes out at once with every
///   run of 16 or more base64 characters (letters, digits, `+`, `/`, `=`)
///   as `[redacted]` (review round 4, T1). So, for 16 KiB after a lone
///   header, long hex hashes, base64 image lines, paths and URL paths, and
///   words of 16 or more letters come out as `[redacted]` too: it fails
///   closed and is bounded, and output that holds no header is never
///   changed this way. A new private-key header in that tail is held as a
///   block of its own (review round 5, U1);
/// - story 4.27, review rounds 1 and 2, for a PGP armored key, and story
///   4.41 (DR-212; owner, 2026-12-19, must close before v0.1), for a PEM
///   block: every tail runs until the block's end line or 1 MiB, not
///   16 KiB, both when a line ends the block early (a lone header, or a
///   body behind a prefix) and when the block passes its 16 KiB bound
///   (held lines, or a held line still being written; the held part goes
///   out as `[redacted]`). A line over the 64 KiB cap in the tail has its
///   base64 runs redacted too, keeps `+`, `/` and `=` in its kept-back run,
///   and counts towards the 1 MiB; a header with no end line in what the
///   cap sends out (a key on one line) starts the tail as well. So a large
///   key body, plain or behind a prefix, never comes out, and a lone header
///   (`grep` printing only the header, say) over-redacts base64 runs of 16
///   or more characters for 1 MiB: it fails closed and is bounded. Past
///   1 MiB the stream goes on as written.
#[derive(Default)]
pub struct StreamRedactor {
    /// The current line, not ended yet.
    pending: String,
    /// The held PEM block's complete lines, from its `-----BEGIN` on.
    block: Option<String>,
    /// After a held block ended (early, on a line that cannot be PEM body,
    /// or past its 16 KiB bound): how much of its tail has gone by, and the
    /// tail's bound. Until its end line or that bound, each line goes out at
    /// once with every run of 16 or more base64 characters redacted (review
    /// round 4, T1). The bound is 1 MiB for every block, PEM or PGP, ended
    /// early or past its bound (stories 4.27 and 4.41).
    tail: Option<(usize, usize)>,
}

impl StreamRedactor {
    pub fn new() -> StreamRedactor {
        StreamRedactor::default()
    }

    /// Takes `text`; returns what may go out now, redacted.
    pub fn push(&mut self, text: &str) -> String {
        self.pending.push_str(text);
        let mut out = String::new();
        if text.contains('\n') {
            let lines = self.pending.rfind('\n').map_or(0, |n| n + 1);
            let chunk: String = self.pending.drain(..lines).collect();
            out.push_str(&self.lines(&chunk));
        }
        match &self.block {
            Some(block) if block.len() + self.pending.len() > BLOCK_BOUND => {
                out.push_str(&self.clear());
            }
            None if self.pending.len() > HOLD_CAP => out.push_str(&self.cap()),
            _ => {}
        }
        out
    }

    /// What may go out on a flush, redacted: complete lines only, and they
    /// went out on their push already.
    pub fn flush(&mut self) -> String {
        String::new()
    }

    /// Everything held back, redacted.
    pub fn finish(mut self) -> String {
        let rest = std::mem::take(&mut self.pending);
        let mut out = self.lines(&rest);
        if let Some(block) = self.block.take() {
            out.push_str(&redact(&block));
        }
        out
    }

    /// Complete lines (or the last text, at the end) through the stream: a
    /// held block, or a block's tail, takes them line by line; otherwise they
    /// go out redacted, and a PEM block whose end is not among them starts to
    /// be held. Linear in the chunk (review round 4, T4): its last end line
    /// is found once, and every search moves forward only.
    fn lines(&mut self, chunk: &str) -> String {
        let mut out = String::new();
        let mut finder = HeaderFinder::new(chunk);
        let mut pos = 0;
        while pos < chunk.len() {
            if self.block.is_some() {
                pos += self.block_lines(&chunk[pos..], &mut out);
                continue;
            }
            if self.tail.is_some() {
                pos += self.tail_lines(&chunk[pos..], &mut out);
                continue;
            }
            match finder.next_unfinished(pos) {
                None => {
                    out.push_str(&redact(&chunk[pos..]));
                    pos = chunk.len();
                }
                Some(begin) => {
                    out.push_str(&redact(&chunk[pos..begin]));
                    let header = chunk[begin..]
                        .find('\n')
                        .map_or(chunk.len(), |n| begin + n + 1);
                    self.block = Some(chunk[begin..header].to_string());
                    pos = header;
                }
            }
        }
        out
    }

    /// Lines of a block's tail, each out at once with its base64 runs
    /// redacted, until the block's end line or the tail's bound (1 MiB);
    /// returns how much was used.
    fn tail_lines(&mut self, text: &str, out: &mut String) -> usize {
        let mut used = 0;
        for line in text.split_inclusive('\n') {
            let Some((seen, bound)) = self.tail.as_mut() else {
                break;
            };
            // A new private-key header ends the tail, unused, so the stream
            // holds the new block (review round 5, U1).
            if is_pem_header_line(line) {
                self.tail = None;
                break;
            }
            out.push_str(&redact_base64_runs(&redact(line)));
            used += line.len();
            *seen += line.len();
            if is_pem_end_line(line) || *seen > *bound {
                self.tail = None;
            }
        }
        used
    }

    /// Lines of the held block, one at a time, until the block ends or the
    /// text does; returns how much was used (the line that ends a block
    /// without being part of it is left for the caller).
    fn block_lines(&mut self, text: &str, out: &mut String) -> usize {
        let mut used = 0;
        for line in text.split_inclusive('\n') {
            let Some(block) = self.block.as_mut() else {
                break;
            };
            if is_pem_end_line(line) {
                block.push_str(line);
                let whole = std::mem::take(block);
                self.block = None;
                out.push_str(&redact(&whole));
                return used + line.len();
            }
            if !is_pem_body_line(line) {
                let held = std::mem::take(block);
                self.block = None;
                // Stories 4.27 (review round 2) and 4.41: an early-ended
                // block (a body behind a prefix) keeps the long tail.
                self.tail = Some((0, OVERFLOW_TAIL_BOUND));
                out.push_str(&redact(held.trim_end_matches('\n')));
                out.push('\n');
                return used;
            }
            block.push_str(line);
            used += line.len();
            if block.len() > BLOCK_BOUND {
                self.block = None;
                self.tail = Some((0, OVERFLOW_TAIL_BOUND));
                out.push_str(MARKER);
                out.push('\n');
                return used;
            }
        }
        used
    }

    /// Past 16 KiB of a held block: it goes out as `[redacted]`, the tail
    /// starts (story 4.41), and the current line's last 1 KiB is kept, so
    /// an end line split across the clear is still seen as a line.
    fn clear(&mut self) -> String {
        self.block = None;
        self.tail = Some((0, OVERFLOW_TAIL_BOUND));
        let keep = floor_boundary(&self.pending, self.pending.len().saturating_sub(TAIL_BOUND));
        self.pending.drain(..keep);
        format!("{MARKER}\n")
    }

    /// Past 64 KiB of one line: it goes out redacted, but for a trailing run
    /// of key characters or a `-----BEGIN` in its last 1 KiB, which is kept
    /// back; never cut inside a match.
    fn cap(&mut self) -> String {
        let text = &self.pending;
        let floor = floor_boundary(text, text.len().saturating_sub(TAIL_BOUND));
        // Story 4.41 (owner, 2026-12-19): in a block's tail the kept-back
        // run also takes `+`, `/` and `=`, so the cut never falls inside a
        // base64 run with a short piece of it before the cut in the clear.
        let in_tail = self.tail.is_some();
        // Story 4.49: a mask is kept back with the key's start before it.
        let run = text
            .char_indices()
            .rev()
            .find(|(_, c)| {
                !(token_char(*c)
                    || masked::mask_char(*c)
                    || in_tail && matches!(c, '+' | '/' | '='))
            })
            .map_or(0, |(at, c)| at + c.len_utf8());
        let begin = text[floor..].rfind(PEM_BEGIN).map(|n| floor + n);
        let mut cut = run.max(floor).min(begin.unwrap_or(text.len()));
        let spans = secret_spans(text);
        for span in &spans {
            if span.start < cut && cut < span.end {
                cut = span.end;
            }
        }
        // Story 4.42 (owner, 2026-12-20): in a block's tail, a kept-back run
        // that starts before the floor has its head, before the cut, sent
        // out as `[redacted]`: a head under 16 characters is no base64 run
        // to `redact_base64_runs`, so it would go out in the clear. The head
        // starts no later than any match it would split.
        let mut head = if in_tail && run < floor && run < cut {
            run
        } else {
            cut
        };
        for span in &spans {
            if span.start < head && head < span.end {
                head = span.start;
            }
        }
        let mut out = redact(&text[..head]);
        // Stories 4.27 (M1) and 4.41: in a block's tail, a line over the cap
        // is body, and counts towards the tail's bound (4.41 review round 1,
        // L2).
        if let Some((seen, bound)) = self.tail.as_mut() {
            out = redact_base64_runs(&out);
            if head < cut {
                out.push_str(MARKER);
            }
            *seen += cut;
            if *seen > *bound {
                self.tail = None;
            }
        }
        // Story 4.41 review round 1, L1: a private-key header with no end
        // line in what goes out (a key on one line, past the cap) starts the
        // tail, so the rest of the key is redacted too.
        if pem_blocks(&text[..cut]).iter().any(|(_, ended)| !ended) {
            self.tail = Some((0, OVERFLOW_TAIL_BOUND));
        }
        self.pending.drain(..cut);
        out
    }
}

/// Finds, in one chunk of a stream, the private-key headers whose block
/// has no end line in the chunk; every search moves forward only, and the
/// chunk's last end line is found once (review round 4, T4).
struct HeaderFinder<'a> {
    text: &'a str,
    begins: Next<'a>,
    ends: Next<'a>,
    privates: Next<'a>,
    lines: Next<'a>,
    /// Where the chunk's last end line starts, if it has one.
    last_end: Option<usize>,
}

impl<'a> HeaderFinder<'a> {
    fn new(text: &'a str) -> HeaderFinder<'a> {
        let mut ends = Next::new(text, PEM_END);
        let mut privates = Next::new(text, PEM_PRIVATE);
        let mut lines = Next::new(text, "\n");
        let mut last_end = None;
        let mut from = 0;
        while let Some(at) = ends.at_or_after(from) {
            let line = lines.at_or_after(at).unwrap_or(text.len());
            if privates.at_or_after(at).is_some_and(|p| p < line) {
                last_end = Some(at);
            }
            from = at + PEM_END.len();
        }
        HeaderFinder {
            text,
            begins: Next::new(text, PEM_BEGIN),
            ends: Next::new(text, PEM_END),
            privates: Next::new(text, PEM_PRIVATE),
            lines: Next::new(text, "\n"),
            last_end,
        }
    }

    /// The start of the first private-key header at or after `from` whose
    /// block has no end line after it in the chunk (a whole block is passed
    /// over: `redact` replaces it).
    fn next_unfinished(&mut self, mut from: usize) -> Option<usize> {
        while let Some(begin) = self.begins.at_or_after(from) {
            let line = self.lines.at_or_after(begin).unwrap_or(self.text.len());
            let Some(header) = self.privates.at_or_after(begin).filter(|p| *p < line) else {
                from = begin + PEM_BEGIN.len();
                continue;
            };
            let body = label_end(self.text, header);
            if self.last_end.is_none_or(|e| e < body) {
                return Some(begin);
            }
            let mut search = body;
            let mut end = None;
            while let Some(at) = self.ends.at_or_after(search) {
                let line = self.lines.at_or_after(at).unwrap_or(self.text.len());
                if let Some(tail) = self.privates.at_or_after(at).filter(|p| *p < line) {
                    end = Some(label_end(self.text, tail));
                    break;
                }
                search = at + PEM_END.len();
            }
            match end {
                Some(end) => from = end,
                None => return Some(begin),
            }
        }
        None
    }
}

/// `text` with every run of 16 or more base64 characters (letters, digits,
/// `+`, `/`, `=`) replaced by [`MARKER`]: a PEM body line behind any prefix.
fn redact_base64_runs(text: &str) -> String {
    let base64 = |b: u8| b.is_ascii_alphanumeric() || b == b'+' || b == b'/' || b == b'=';
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    let mut i = 0;
    while i < bytes.len() {
        if !base64(bytes[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && base64(bytes[i]) {
            i += 1;
        }
        if i - start >= PIECE {
            out.push_str(&text[from..start]);
            out.push_str(MARKER);
            from = i;
        }
    }
    out.push_str(&text[from..]);
    out
}

/// The largest character boundary of `text` at or before `at`.
fn floor_boundary(text: &str, mut at: usize) -> usize {
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// A line holding a PEM private-key header: `-----BEGIN`, then `PRIVATE
/// KEY-----`.
fn is_pem_header_line(line: &str) -> bool {
    line.find(PEM_BEGIN)
        .is_some_and(|at| line[at..].contains(PEM_PRIVATE))
}

/// A PEM private-key end line: `-----END`, then `PRIVATE KEY-----`.
fn is_pem_end_line(line: &str) -> bool {
    line.find(PEM_END)
        .is_some_and(|at| line[at..].contains(PEM_PRIVATE))
}

/// A line that can be part of a PEM block's body: blank, base64 (with `=`
/// padding), or a `Name: value` header such as `Proc-Type: 4,ENCRYPTED`.
fn is_pem_body_line(line: &str) -> bool {
    let line = line.trim();
    if line.is_empty()
        || line
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/' || b == b'=')
    {
        return true;
    }
    let Some((name, _)) = line.split_once(": ") else {
        return false;
    };
    name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

// --------------------------------------------------------------- registry

/// A value's forms: raw, JSON-escaped as serde_json writes it, the same
/// with `/` escaped, and as `{:?}` prints it between its quotes (the quotes
/// are left, so a redacted JSON or Debug string stays one).
///
/// Story 4.27 (DR-211): also percent-encoded (every byte outside RFC
/// 3986's unreserved set as `%XX`; hex in either case matches, as every
/// form is compared case-folded), the same with a space as `+`, with `/`
/// kept, and percent-encoded twice (`%252F`), and
/// JSON-escaped twice (a JSON string inside a JSON string), with and
/// without `\/` at either level.
fn forms_of(value: &str) -> Vec<Vec<u8>> {
    let json = json_escaped(value);
    let json_slash = json.replace('/', "\\/");
    let debug = format!("{value:?}");
    let debug = debug[1..debug.len() - 1].to_string();
    let percent = percent_encoded(value);
    let twice = json_escaped(&json);
    vec![
        value.as_bytes().to_vec(),
        json.as_bytes().to_vec(),
        json_slash.as_bytes().to_vec(),
        debug.into_bytes(),
        percent.replace("%20", "+").into_bytes(),
        // Review round 1, L5: `/` kept (Python's `quote`), and encoded twice.
        percent.replace("%2F", "/").into_bytes(),
        percent_encoded(&percent).into_bytes(),
        percent.into_bytes(),
        twice.replace('/', "\\/").into_bytes(),
        twice.into_bytes(),
        json_escaped(&json_slash).into_bytes(),
    ]
}

/// `text` with every byte outside RFC 3986's unreserved set (letters,
/// digits, `-`, `.`, `_`, `~`) as `%XX`, upper-case hex.
fn percent_encoded(text: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(text.len() * 3);
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push('%');
            out.push(char::from(HEX[usize::from(b >> 4)]));
            out.push(char::from(HEX[usize::from(b & 15)]));
        }
    }
    out
}

fn json_escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if u32::from(c) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out
}

fn pair_of(a: u8, b: u8) -> usize {
    (usize::from(a) << 8) | usize::from(b)
}

/// The byte ranges of `text` that are runs of [`PIECE`] bytes or more of a
/// registered form, widened to character boundaries. Every position is
/// tried, so overlapping copies are all found; one pass, with one bit test
/// for most positions.
fn registered_spans(text: &str) -> Vec<Range<usize>> {
    let reg = REGISTRY.read().unwrap_or_else(|e| e.into_inner());
    if reg.forms.is_empty() || text.len() < PIECE {
        return Vec::new();
    }
    // Story 4.27 (DR-211): matched case-folded (the forms are stored so).
    let folded = text.to_ascii_lowercase();
    let bytes = folded.as_bytes();
    let mut spans: Vec<Range<usize>> = Vec::new();
    for i in 0..=bytes.len() - PIECE {
        let pair = pair_of(bytes[i], bytes[i + 1]);
        if reg.pairs[pair >> 6] & (1 << (pair & 63)) == 0 {
            continue;
        }
        let key: [u8; PIECE] = bytes[i..i + PIECE]
            .try_into()
            .expect("a window of PIECE bytes");
        let Some(hits) = reg.windows.get(&key) else {
            continue;
        };
        let mut end = i + PIECE;
        for &(form, offset) in hits {
            let common = bytes[i..]
                .iter()
                .zip(&reg.forms[form][offset..])
                .take_while(|(a, b)| a == b)
                .count();
            end = end.max(i + common);
        }
        if spans.last().is_some_and(|last| last.end >= end) {
            continue; // inside a run found already
        }
        let mut start = i;
        while !text.is_char_boundary(start) {
            start -= 1;
        }
        while !text.is_char_boundary(end) {
            end += 1;
        }
        // Whitespace at a run's edges is the text's own (a piece of a
        // registered `Bearer <key>` may begin with the space before a key):
        // it is left, and the marker replaces the rest.
        let run = &text[start..end];
        let trimmed = run.trim_start();
        start += run.len() - trimmed.len();
        end = start + trimmed.trim_end().len();
        if start < end {
            spans.push(start..end);
        }
    }
    spans
}

// ------------------------------------------------------------- key shapes

const PEM_BEGIN: &str = "-----BEGIN";
const PEM_END: &str = "-----END";
/// The label of a private-key header or end line: a PEM block's
/// `PRIVATE KEY-----`, or a PGP armored key's `PRIVATE KEY BLOCK-----`
/// (story 4.27, DR-208). Matched without the closing dashes, which
/// [`label_end`] takes in: a line that lacks them still starts a block
/// (fails closed).
const PEM_PRIVATE: &str = "PRIVATE KEY";

/// Where a private-key label found at `at` ends: past an optional ` BLOCK`
/// (PGP) and the closing `-----`, when they follow.
fn label_end(text: &str, at: usize) -> usize {
    let mut end = at + PEM_PRIVATE.len();
    if text[end..].starts_with(" BLOCK") {
        end += " BLOCK".len();
    }
    if text[end..].starts_with("-----") {
        end += "-----".len();
    }
    end
}

/// The next match of a pattern at or after a position, for positions that
/// never go back: each search starts where the last one ended, so all the
/// searches of one text take linear time.
struct Next<'a> {
    text: &'a str,
    pattern: &'a str,
    found: Option<Option<usize>>,
}

impl<'a> Next<'a> {
    fn new(text: &'a str, pattern: &'a str) -> Next<'a> {
        Next {
            text,
            pattern,
            found: None,
        }
    }

    fn at_or_after(&mut self, from: usize) -> Option<usize> {
        match self.found {
            Some(Some(at)) if at >= from => return Some(at),
            Some(None) => return None,
            _ => {}
        }
        let at = self.text[from..].find(self.pattern).map(|n| from + n);
        self.found = Some(at);
        at
    }
}

/// The PEM private-key blocks of `text`, each with whether its end line
/// was found (an unfinished block runs to the end of `text`). Linear in the
/// text: every search moves forward only.
fn pem_blocks(text: &str) -> Vec<(Range<usize>, bool)> {
    let mut begins = Next::new(text, PEM_BEGIN);
    let mut ends = Next::new(text, PEM_END);
    let mut privates = Next::new(text, PEM_PRIVATE);
    let mut lines = Next::new(text, "\n");
    let mut blocks = Vec::new();
    let mut from = 0;
    while let Some(begin) = begins.at_or_after(from) {
        let line = lines.at_or_after(begin).unwrap_or(text.len());
        let header = privates.at_or_after(begin).filter(|p| *p < line);
        let Some(header) = header else {
            from = begin + PEM_BEGIN.len();
            continue;
        };
        let body = label_end(text, header);
        let mut end = None;
        let mut search = body;
        while let Some(at) = ends.at_or_after(search) {
            let line = lines.at_or_after(at).unwrap_or(text.len());
            if let Some(tail) = privates.at_or_after(at).filter(|p| *p < line) {
                end = Some(label_end(text, tail));
                break;
            }
            search = at + PEM_END.len();
        }
        let (stop, ended) = end.map_or((text.len(), false), |e| (e, true));
        blocks.push((begin..stop, ended));
        from = stop;
    }
    blocks
}

fn token_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

fn upper_or_digit(c: char) -> bool {
    c.is_ascii_uppercase() || c.is_ascii_digit()
}

/// The open-ended key prefixes, each with the key characters it needs after
/// it (am-config's rule since story 1.4; `sk-ant-` before `sk-`).
const OPEN_PREFIXES: [(&str, usize); 5] = [
    ("sk-ant-", 8),
    ("sk-", 20),
    ("ghp_", 8),
    ("github_pat_", 8),
    ("hf_", 8),
];

/// The key-shaped tokens of `text` outside `skip` (sorted, disjoint), in
/// order. Linear: the runs of key characters are counted once, from the
/// end, and each position checks its prefix before anything else.
fn shape_spans(text: &str, skip: &[Range<usize>]) -> Vec<Range<usize>> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let n = chars.len();
    // runs[i]: key characters from i on; upper[i]: upper-case letters or
    // digits from i on.
    let mut runs = vec![0usize; n + 1];
    let mut upper = vec![0usize; n + 1];
    for i in (0..n).rev() {
        let c = chars[i].1;
        runs[i] = if token_char(c) { runs[i + 1] + 1 } else { 0 };
        upper[i] = if upper_or_digit(c) {
            upper[i + 1] + 1
        } else {
            0
        };
    }
    let starts = |i: usize, prefix: &str| {
        (i..)
            .zip(prefix.chars())
            .all(|(k, p)| k < n && chars[k].1 == p)
    };
    let mut spans = Vec::new();
    let mut next_skip = 0;
    let mut i = 0;
    while i < n {
        let at = chars[i].0;
        while next_skip < skip.len() && skip[next_skip].end <= at {
            next_skip += 1;
        }
        if let Some(block) = skip.get(next_skip).filter(|s| s.start <= at) {
            i = chars.partition_point(|(b, _)| *b < block.end);
            continue;
        }
        let len = match masked::starts_token(text.as_bytes(), at) {
            true => shape_at(&chars, &runs, &upper, i, &starts),
            false => None,
        };
        if let Some(len) = len {
            let end = chars.get(i + len).map_or(text.len(), |(b, _)| *b);
            spans.push(at..end);
            i += len;
            continue;
        }
        i += 1;
    }
    spans
}

/// The length, in characters, of the key-shaped token starting at
/// `chars[i]` (a token boundary, `masked::starts_token`), if one does: a
/// known prefix and enough key characters after it. Constant time per
/// position.
fn shape_at(
    chars: &[(usize, char)],
    runs: &[usize],
    upper: &[usize],
    i: usize,
    starts: &impl Fn(usize, &str) -> bool,
) -> Option<usize> {
    if !matches!(chars[i].1, 's' | 'g' | 'h' | 'x' | 'A') {
        return None; // no known prefix starts here
    }
    for (prefix, min) in OPEN_PREFIXES {
        let after = i + prefix.chars().count();
        if starts(i, prefix) && runs[after] >= min {
            return Some(after - i + runs[after]);
        }
    }
    // xox[abprs]-
    if starts(i, "xox")
        && chars.get(i + 3).is_some_and(|(_, c)| "abprs".contains(*c))
        && chars.get(i + 4).is_some_and(|(_, c)| *c == '-')
        && runs[i + 5] >= 8
    {
        return Some(5 + runs[i + 5]);
    }
    if starts(i, "AKIA") && upper[i + 4] >= 16 {
        return Some(4 + runs[i + 4]);
    }
    if starts(i, "AIza") && runs[i + 4] >= 35 {
        return Some(4 + runs[i + 4]);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    // Test values only, each built from two pieces.
    fn anthropic() -> String {
        ["sk-ant-", "api03-c25unitA-0123456789"].concat()
    }

    #[test]
    fn shapes_are_replaced_whole_and_short_forms_kept() {
        let key = anthropic();
        let text = format!("x-api-key: {key}; next");
        assert_eq!(redact(&text), "x-api-key: [redacted]; next");
        assert_eq!(key_spans(&text), vec![11..11 + key.len()]);
        for kept in ["sk-short", "hf_", "hf_abc", "task-ant-abcdefgh", "skill"] {
            assert_eq!(redact(kept), kept);
            assert!(!holds_secret(kept));
        }
    }

    #[test]
    fn a_pem_block_goes_whole_and_an_unfinished_one_to_the_end() {
        let begin = ["-----BEGIN RSA ", "PRIVATE KEY-----"].concat();
        let text = format!("a {begin}\nbody\n-----END RSA PRIVATE KEY----- b");
        assert_eq!(redact(&text), "a [redacted] b");
        let cut = format!("a {begin}\nbody\n");
        assert_eq!(redact(&cut), "a [redacted]");
        let mut stream = StreamRedactor::new();
        assert_eq!(stream.push(&cut), "a ", "an unfinished block is held back");
        assert_eq!(stream.push("done here\n"), "[redacted]\ndone here\n");
    }

    #[test]
    fn registered_pieces_and_the_stream() {
        let value = "c25unit-registered-0a1b2c3d";
        register("short-under-16");
        register(value);
        assert_eq!(redact("short-under-16"), "short-under-16");
        assert_eq!(redact(&format!("<{value}>")), "<[redacted]>");
        assert_eq!(redact(&format!("<{}>", &value[2..20])), "<[redacted]>");
        assert!(holds_secret(&format!("x{value}y")));
        // Held back by line, whatever the tail holds.
        let mut stream = StreamRedactor::new();
        assert_eq!(stream.push("ok: c25unit-reg"), "");
        assert_eq!(stream.push("istered-0a1b2c3d\nnext"), "ok: [redacted]\n");
        assert_eq!(stream.finish(), "next");
    }
}
