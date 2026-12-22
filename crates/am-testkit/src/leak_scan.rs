//! The canary leak scan (story 2.5, AD-17; matrix rows 20, 21 and 26):
//! test tooling, in no `agentic` binary.
//!
//! A [`Scanner`] reads every regular file under its roots once (no symlink
//! followed) and looks for each [`Needle`] in every form it knows: the raw
//! bytes; standard and URL-safe base64 at each of the three byte
//! alignments; hex in either case; percent-encoded; JSON-escaped; and any
//! [`FRAGMENT`]-byte piece of it. It also runs the redaction layer's
//! key-shape pass (`am_domain::redaction::key_spans`), so a key-shaped value
//! is found with no needle at all ([`Scanner::patterns_only`]), and its
//! masked-fragment rule (`masked_spans`, story 4.49): a key's start and end
//! with a mask between, as a provider echoes it. A finding
//! names the file, the byte offset and the form, never the value; a needle
//! has no `Debug` or `Display`.
//!
//! The CI scan (`crates/am-e2e/tests/trust/rule_12_leak_scan.rs`) runs it
//! over a temporary app data dir, runtime folder and project folder after
//! the canary flows; the owner runs it over their real folders with `just
//! leak-scan` (`src/bin/leak_scan.rs`), the needle arriving only on stdin.

use std::collections::BTreeSet;
use std::fmt;
use std::io::Read;
use std::path::{Path, PathBuf};

/// The length, in bytes, of a piece of a needle the scan looks for alone.
pub const FRAGMENT: usize = 16;

/// How much of a file is read at a time.
const CHUNK: usize = 8 * 1024 * 1024;

/// What is read again at the start of the next chunk, so no match (and no
/// key-shaped token or PEM block of a normal size) is cut by a chunk's end.
const OVERLAP: usize = 64 * 1024;

/// The mask characters outside ASCII (`…`, `•`, `·`, `●`), as bytes.
const MASK_BYTES: [&[u8]; 4] = [
    "…".as_bytes(),
    "•".as_bytes(),
    "·".as_bytes(),
    "●".as_bytes(),
];

/// A value to look for. Deliberately has no `Debug` or `Display`.
pub struct Needle(Vec<u8>);

impl Needle {
    pub fn new(value: &str) -> Needle {
        Needle(value.as_bytes().to_vec())
    }
}

/// The form a value was found in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Form {
    Raw,
    /// Standard or URL-safe, at any of the three byte alignments.
    Base64,
    /// Either case.
    Hex,
    Percent,
    Json,
    /// A [`FRAGMENT`]-byte piece of a needle, outside a whole match of it.
    Fragment,
    /// A key-shaped value or a PEM private-key block (no needle needed).
    KeyShape,
    /// A masked key fragment (story 4.49): a start and an end with `*`,
    /// `.`, `…` or a run of one `x`, `X`, `-` or `_` between, of a known key
    /// shape or of a needle.
    Masked,
}

impl Form {
    pub fn name(self) -> &'static str {
        match self {
            Form::Raw => "raw",
            Form::Base64 => "base64",
            Form::Hex => "hex",
            Form::Percent => "percent",
            Form::Json => "json",
            Form::Fragment => "fragment",
            Form::KeyShape => "key-shape",
            Form::Masked => "masked fragment",
        }
    }
}

impl fmt::Display for Form {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// One finding: where, and in which form; never the value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub path: PathBuf,
    pub offset: u64,
    pub form: Form,
}

impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}: offset {}: {}",
            self.path.display(),
            self.offset,
            self.form
        )
    }
}

/// What a scan read and found.
#[derive(Debug, Default)]
pub struct Report {
    /// Every regular file read, once each, sorted.
    pub files: Vec<PathBuf>,
    pub bytes: u64,
    pub findings: Vec<Finding>,
    /// Each root as given, with how many regular files it holds (review
    /// round 1, I5: a root that holds none is named, never taken for clean).
    pub roots: Vec<(PathBuf, usize)>,
}

/// One form of one needle, as bytes.
struct Pattern {
    needle: usize,
    form: Form,
    bytes: Vec<u8>,
}

/// The scanner: the needles' patterns and the key-shape pass. Deliberately
/// has no `Debug`.
pub struct Scanner {
    patterns: Vec<Pattern>,
    /// Pattern indices by their first two bytes (patterns of two bytes or
    /// more).
    by_prefix: Vec<Vec<usize>>,
    /// Patterns of one byte, checked at every position.
    single: Vec<usize>,
    longest: usize,
    /// The needles, for their masked fragments (story 4.49).
    values: Vec<String>,
}

impl Scanner {
    /// Looks for every needle, in every form, and for key shapes.
    pub fn new(needles: Vec<Needle>) -> Scanner {
        let mut patterns = Vec::new();
        for (n, needle) in needles.iter().enumerate() {
            let mut add = |form: Form, bytes: Vec<u8>| {
                let known = patterns
                    .iter()
                    .any(|p: &Pattern| p.needle == n && p.bytes == bytes);
                if !bytes.is_empty() && !known {
                    patterns.push(Pattern {
                        needle: n,
                        form,
                        bytes,
                    });
                }
            };
            let raw = needle.0.clone();
            add(Form::Raw, raw.clone());
            for escaped in json_forms(&raw) {
                add(Form::Json, escaped);
            }
            for encoded in percent_forms(&raw) {
                add(Form::Percent, encoded);
            }
            add(Form::Hex, hex(&raw, b"0123456789abcdef"));
            add(Form::Hex, hex(&raw, b"0123456789ABCDEF"));
            for alphabet in [BASE64_STD, BASE64_URL] {
                for align in 0..3 {
                    add(Form::Base64, base64_inner(&raw, align, alphabet));
                }
            }
            if raw.len() > FRAGMENT {
                for piece in raw.windows(FRAGMENT) {
                    add(Form::Fragment, piece.to_vec());
                }
            }
        }
        let mut by_prefix = vec![Vec::new(); 1 << 16];
        let mut single = Vec::new();
        for (i, p) in patterns.iter().enumerate() {
            match p.bytes.as_slice() {
                [a, b, ..] => by_prefix[prefix(*a, *b)].push(i),
                _ => single.push(i),
            }
        }
        let longest = patterns.iter().map(|p| p.bytes.len()).max().unwrap_or(0);
        Scanner {
            patterns,
            by_prefix,
            single,
            longest,
            values: needles
                .iter()
                .map(|n| String::from_utf8_lossy(&n.0).into_owned())
                .collect(),
        }
    }

    /// The key-shape pass alone, with no needle (the owner's fallback with
    /// no Keychain read, Q5(b)).
    pub fn patterns_only() -> Scanner {
        Scanner::new(Vec::new())
    }

    /// Reads every regular file under `roots` once (a root may be a file)
    /// and reports what it found. A root that is a symlink is followed (its
    /// target is scanned, review round 1, I5); a symlink under a root is
    /// not; a file that vanishes meanwhile is skipped. Each root's count of
    /// files is in [`Report::roots`].
    pub fn scan_paths(&self, roots: &[PathBuf]) -> std::io::Result<Report> {
        let mut files = BTreeSet::new();
        let mut counts = Vec::new();
        for root in roots {
            let target = match std::fs::symlink_metadata(root) {
                Ok(meta) if meta.file_type().is_symlink() => match std::fs::canonicalize(root) {
                    Ok(target) => target,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                        counts.push((root.clone(), 0));
                        continue;
                    }
                    Err(e) => return Err(with_path(e, root)),
                },
                _ => root.clone(),
            };
            let mut under = BTreeSet::new();
            collect(&target, &mut under)?;
            counts.push((root.clone(), under.len()));
            files.extend(under);
        }
        let mut report = Report {
            roots: counts,
            ..Report::default()
        };
        for file in files {
            let mut handle = match std::fs::File::open(&file) {
                Ok(h) => h,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(with_path(e, &file)),
            };
            let (bytes, found) = self
                .scan_reader(&mut handle)
                .map_err(|e| with_path(e, &file))?;
            report.bytes += bytes;
            report
                .findings
                .extend(found.into_iter().map(|(offset, form)| Finding {
                    path: file.clone(),
                    offset,
                    form,
                }));
            report.files.push(file);
        }
        Ok(report)
    }

    /// What the scan finds in `bytes` (a command's output, say): offsets and
    /// forms, sorted.
    pub fn scan_bytes(&self, bytes: &[u8]) -> Vec<(u64, Form)> {
        let mut found = self.scan_region(bytes, 0, bytes.len());
        found.sort();
        found.dedup();
        found
            .into_iter()
            .map(|(at, form)| (at as u64, form))
            .collect()
    }

    /// Scans a reader chunk by chunk; returns the bytes read and the
    /// findings by file offset.
    fn scan_reader(&self, reader: &mut dyn Read) -> std::io::Result<(u64, Vec<(u64, Form)>)> {
        let back = self.longest.max(OVERLAP);
        let mut buf: Vec<u8> = Vec::with_capacity(CHUNK + back);
        let mut base: u64 = 0;
        let mut from = 0;
        let mut total: u64 = 0;
        let mut found = BTreeSet::new();
        loop {
            let before = buf.len();
            let eof = fill(reader, &mut buf, CHUNK)?;
            total += (buf.len() - before) as u64;
            let to = if eof {
                buf.len()
            } else {
                buf.len().saturating_sub(back)
            };
            if to > from {
                for (at, form) in self.scan_region(&buf, from, to) {
                    found.insert((base + at as u64, form));
                }
            }
            if eof {
                break;
            }
            // Keep `back` bytes before the next start, as context for the
            // matches and tokens that begin there.
            let keep = to.max(from).saturating_sub(back);
            buf.drain(..keep);
            base += keep as u64;
            from = to.max(from) - keep;
        }
        Ok((total, found.into_iter().collect()))
    }

    /// The findings that start in `buf[from..to]`, by offset in `buf`; the
    /// bytes before `from` and after `to` are context only.
    fn scan_region(&self, buf: &[u8], from: usize, to: usize) -> Vec<(usize, Form)> {
        // Every match of every pattern starting before `to`, context
        // included (a fragment inside a whole match of the same needle that
        // began in the context is not reported again).
        let mut whole: Vec<(usize, usize, usize, Form)> = Vec::new(); // (start, end, needle, form)
        let mut pieces: Vec<(usize, usize, usize)> = Vec::new(); // (start, end, needle)
        for i in 0..to.min(buf.len()) {
            let mut candidates: &[usize] = &[];
            if i + 1 < buf.len() {
                candidates = &self.by_prefix[prefix(buf[i], buf[i + 1])];
            }
            for &p in candidates.iter().chain(&self.single) {
                let pattern = &self.patterns[p];
                if buf[i..].starts_with(&pattern.bytes) {
                    let end = i + pattern.bytes.len();
                    if pattern.form == Form::Fragment {
                        pieces.push((i, end, pattern.needle));
                    } else {
                        whole.push((i, end, pattern.needle, pattern.form));
                    }
                }
            }
        }
        let mut out: Vec<(usize, Form)> = whole
            .iter()
            .filter(|(start, ..)| *start >= from)
            .map(|(start, _, _, form)| (*start, *form))
            .collect();
        // Fragments: outside a whole match of their needle; overlapping or
        // touching pieces of one needle are one finding, at their start.
        pieces.sort();
        let mut runs: Vec<(usize, usize, usize)> = Vec::new();
        for (start, end, needle) in pieces {
            let inside = whole
                .iter()
                .any(|(s, e, n, _)| *n == needle && *s <= start && end <= *e);
            if inside {
                continue;
            }
            match runs
                .iter_mut()
                .find(|(_, e, n)| *n == needle && start <= *e)
            {
                Some(run) => run.1 = run.1.max(end),
                None => runs.push((start, end, needle)),
            }
        }
        out.extend(
            runs.iter()
                .filter(|(start, ..)| *start >= from)
                .map(|(start, ..)| (*start, Form::Fragment)),
        );
        // Key shapes, on the bytes as text (each byte outside ASCII becomes a
        // space, or a `*` in a mask character such as `…`, so offsets stay
        // byte offsets); a shape inside a whole match of a needle is already
        // reported.
        let mut text = String::with_capacity(buf.len());
        while let Some(b) = buf.get(text.len()) {
            let mask = MASK_BYTES
                .iter()
                .find(|m| !b.is_ascii() && buf[text.len()..].starts_with(m));
            match mask {
                Some(m) => text.extend(m.iter().map(|_| '*')),
                None if b.is_ascii() => text.push(char::from(*b)),
                None => text.push(' '),
            }
        }
        let shapes = am_domain::redaction::key_spans(&text);
        for span in &shapes {
            let known = whole
                .iter()
                .any(|(s, e, ..)| *s <= span.start && span.start < *e);
            if span.start >= from && span.start < to && !known {
                out.push((span.start, Form::KeyShape));
            }
        }
        // Story 4.49: masked fragments, by key shape and by each needle's
        // start and end; one that takes in a whole key, a piece or a key
        // shape is already reported as that.
        for span in am_domain::redaction::masked_spans(&text, &self.values) {
            let meets = |s: usize, e: usize| s < span.end && span.start < e;
            let known = whole.iter().any(|(s, e, ..)| meets(*s, *e))
                || runs.iter().any(|(s, e, _)| meets(*s, *e))
                || shapes.iter().any(|s| meets(s.start, s.end));
            if span.start >= from && span.start < to && !known {
                out.push((span.start, Form::Masked));
            }
        }
        out.sort();
        out.dedup();
        out
    }
}

/// Reads into `buf` until it holds `want` more bytes or the input ends;
/// true at the end.
fn fill(reader: &mut dyn Read, buf: &mut Vec<u8>, want: usize) -> std::io::Result<bool> {
    let goal = buf.len() + want;
    let mut chunk = vec![0u8; 64 * 1024];
    while buf.len() < goal {
        let n = match reader.read(&mut chunk[..(goal - buf.len()).min(64 * 1024)]) {
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        if n == 0 {
            return Ok(true);
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    Ok(false)
}

/// Every regular file under `path` (or `path` itself), symlinks not
/// followed; a path that vanishes meanwhile is skipped.
fn collect(path: &Path, files: &mut BTreeSet<PathBuf>) -> std::io::Result<()> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(with_path(e, path)),
    };
    if meta.is_file() {
        files.insert(path.to_path_buf());
    } else if meta.is_dir() {
        let entries = match std::fs::read_dir(path) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(with_path(e, path)),
        };
        for entry in entries {
            collect(&entry.map_err(|e| with_path(e, path))?.path(), files)?;
        }
    }
    Ok(())
}

fn with_path(e: std::io::Error, path: &Path) -> std::io::Error {
    std::io::Error::new(e.kind(), format!("{}: {e}", path.display()))
}

fn prefix(a: u8, b: u8) -> usize {
    (usize::from(a) << 8) | usize::from(b)
}

const BASE64_STD: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const BASE64_URL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// The base64 characters that depend only on `raw` when it starts `align`
/// bytes into a group of three: whatever precedes or follows it, these
/// stand in the encoding.
fn base64_inner(raw: &[u8], align: usize, alphabet: &[u8; 64]) -> Vec<u8> {
    let mut bits: Vec<u8> = vec![0; align];
    bits.extend_from_slice(raw);
    let total_bits = bits.len() * 8;
    let first = (align * 8).div_ceil(6);
    let last = total_bits / 6; // exclusive: a partial last character depends on what follows
    (first..last)
        .map(|i| {
            let bit = i * 6;
            let byte = bit / 8;
            let word = (u32::from(bits[byte]) << 8) | u32::from(*bits.get(byte + 1).unwrap_or(&0));
            let shift = 16 - 6 - (bit % 8);
            alphabet[((word >> shift) & 63) as usize]
        })
        .collect()
}

fn hex(raw: &[u8], digits: &[u8; 16]) -> Vec<u8> {
    raw.iter()
        .flat_map(|b| [digits[usize::from(b >> 4)], digits[usize::from(b & 15)]])
        .collect()
}

/// Every byte outside RFC 3986's unreserved set as `%XX`, in upper and in
/// lower case; nothing when encoding changes no byte.
fn percent_forms(raw: &[u8]) -> Vec<Vec<u8>> {
    if raw
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(b))
    {
        return Vec::new();
    }
    [b"0123456789ABCDEF", b"0123456789abcdef"]
        .iter()
        .map(|digits| {
            let mut out = Vec::new();
            for b in raw {
                if b.is_ascii_alphanumeric() || b"-._~".contains(b) {
                    out.push(*b);
                } else {
                    out.extend_from_slice(&[
                        b'%',
                        digits[usize::from(b >> 4)],
                        digits[usize::from(b & 15)],
                    ]);
                }
            }
            out
        })
        .collect()
}

/// `raw` as it stands inside a JSON string, as serde_json writes it (and
/// with `/` escaped too, as some writers do); nothing when escaping changes
/// no byte.
fn json_forms(raw: &[u8]) -> Vec<Vec<u8>> {
    let escape = |slash: bool| {
        let mut out = Vec::new();
        for b in raw {
            match b {
                b'"' => out.extend_from_slice(b"\\\""),
                b'\\' => out.extend_from_slice(b"\\\\"),
                b'\n' => out.extend_from_slice(b"\\n"),
                b'\r' => out.extend_from_slice(b"\\r"),
                b'\t' => out.extend_from_slice(b"\\t"),
                0x08 => out.extend_from_slice(b"\\b"),
                0x0c => out.extend_from_slice(b"\\f"),
                b'/' if slash => out.extend_from_slice(b"\\/"),
                b if *b < 0x20 => out.extend_from_slice(format!("\\u{b:04x}").as_bytes()),
                b => out.push(*b),
            }
        }
        out
    };
    let mut forms = Vec::new();
    for slash in [false, true] {
        let escaped = escape(slash);
        if escaped != raw && !forms.contains(&escaped) {
            forms.push(escaped);
        }
    }
    forms
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALUE: &str = "c25unitScan-0123456789abcdefABCDEF";

    #[test]
    fn a_needle_across_a_chunk_boundary_is_found_once() {
        let scanner = Scanner::new(vec![Needle::new(VALUE)]);
        let mut bytes = vec![b'.'; CHUNK - 10];
        bytes.extend_from_slice(VALUE.as_bytes());
        bytes.extend_from_slice(&vec![b'.'; CHUNK]);
        let (read, found) = scanner.scan_reader(&mut bytes.as_slice()).unwrap();
        assert_eq!(read, bytes.len() as u64);
        assert_eq!(found, vec![((CHUNK - 10) as u64, Form::Raw)]);
    }

    #[test]
    fn a_partial_needle_is_one_fragment_finding() {
        let scanner = Scanner::new(vec![Needle::new(VALUE)]);
        let piece = &VALUE[3..30];
        assert_eq!(
            scanner.scan_bytes(format!("xx {piece} yy").as_bytes()),
            vec![(3, Form::Fragment)]
        );
    }
}
