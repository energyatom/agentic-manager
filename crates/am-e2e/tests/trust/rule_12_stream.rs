//! RULE-12 trust test (story 2.5, AD-17; review round 1, I3, manager's
//! triage 2026-11-26): the streaming redactor holds text back by length
//! and line, never by how much of a registered secret the text matches.
//!
//! Round 1 left `am_domain::redaction::settled` public: it answered how
//! much of a text's tail could still begin a registered value, so a caller
//! could recover a 42-character key in 511 calls without naming
//! `expose_secret` (review S3, C4). The fix keeps `settled`, `secret_spans`
//! and `key_spans` inside am-domain, behind one public type,
//! `am_domain::redaction::StreamRedactor`, whose hold-back does not depend
//! on a registered value's content. Pinned here through that type's public
//! API (tester, 2026-11-26):
//!
//! ```text
//! StreamRedactor::new() -> StreamRedactor          (also Default)
//! StreamRedactor::push(&mut self, text: &str) -> String   // what may go out now, redacted
//! StreamRedactor::flush(&mut self) -> String              // what may go out on a flush, redacted
//! StreamRedactor::finish(self) -> String                  // everything left, redacted
//! ```
//!
//! am-domain's `compile_fail` doctests show the three helpers are no longer
//! public, and `cargo xtask check-deps` refuses them outside am-domain
//! (`xtask/tests/check_deps.rs`). Canaries only. Written first (tester,
//! 2026-11-26): red because the type does not exist.
#![forbid(unsafe_code)]

#[path = "support/bounded.rs"]
mod bounded;

use am_domain::SecretString;
use am_domain::redaction::{MARKER, StreamRedactor, register};

/// A registered canary with a quote, a backslash and a slash in it.
const HELD: &str = "Q25holdV/\"\\-0a1b2c3d4e5f6a7b8c9d";
/// A key-shaped canary, never registered (its shape alone redacts it).
const SHAPED: &str = "sk-ant-api03-c25streamA-0123456789abcdefABCDEF";
/// Another registered canary, split across writes below.
const SPLIT: &str = "c25splitS-7f3a9e1b2c4d5e6f708192a3b4c5d6e7";

/// `text` with each ASCII letter and digit moved one place on (`z`, `Z`
/// and `9` wrap): the same length and character classes, and never a
/// piece of a canary here.
fn shifted(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            'z' => 'a',
            'Z' => 'A',
            '9' => '0',
            c if c.is_ascii_alphanumeric() => char::from(c as u8 + 1),
            c => c,
        })
        .collect()
}

/// What one stream gives back: from `push`, from `flush`, from `finish`.
fn stream(text: &str) -> (String, String, String) {
    let mut r = StreamRedactor::new();
    let pushed = r.push(text);
    let flushed = r.flush();
    let rest = r.finish();
    (pushed, flushed, rest)
}

/// No piece of 16 characters of `key`, nor `key` whole, is in `text`.
fn free_of(what: &str, text: &str, key: &str) {
    let chars: Vec<char> = key.chars().collect();
    let pieces = chars
        .windows(16)
        .map(|w| w.iter().collect::<String>())
        .chain(std::iter::once(key.to_string()));
    for piece in pieces {
        assert!(!text.contains(&piece), "{what}: a piece of a canary is out");
    }
}

/// I3: two texts of the same length, the same line ends and the same
/// character classes, one ending with the first 12 characters of a
/// registered value and one not, are held back alike: `push`, `flush` and
/// `finish` each give back the same number of bytes for both (12
/// characters of a value is under the 16 a redaction needs, so neither is
/// changed). The complete line goes out on `push`.
#[test]
fn the_stream_redactor_holds_back_by_length_never_by_content() {
    let _held = SecretString::new(HELD.to_string());
    let matching = &HELD[..12];
    let other = shifted(matching);
    assert_ne!(other.as_str(), matching);
    assert!(
        !HELD.contains(&other[..1]),
        "{other} begins no piece of HELD"
    );

    let a = format!("line one\nnext {matching}");
    let b = format!("line one\nnext {other}");
    assert_eq!(a.len(), b.len());
    let (pa, fa, ra) = stream(&a);
    let (pb, fb, rb) = stream(&b);

    assert!(
        pa.starts_with("line one\n"),
        "the complete line goes out: {pa:?}"
    );
    assert!(pb.starts_with("line one\n"), "{pb:?}");
    assert_eq!(
        (pa.len(), fa.len(), ra.len()),
        (pb.len(), fb.len(), rb.len()),
        "the hold-back depends on length, never on a registered value"
    );
    assert_eq!(format!("{pa}{fa}{ra}"), a, "nothing is changed");
    assert_eq!(format!("{pb}{fb}{rb}"), b);
}

/// The stream still redacts what is split: a registered value and a
/// key-shaped token, each written one character at a time with a flush
/// after every character, come out `[redacted]`, with no piece of 16
/// characters of either; the words around them stay.
#[test]
fn a_secret_written_a_character_at_a_time_with_flushes_is_redacted() {
    let _split = SecretString::new(SPLIT.to_string());
    for (what, key) in [("a registered value", SPLIT), ("a key shape", SHAPED)] {
        let text = format!("before {key} after\nnext line");
        let mut r = StreamRedactor::new();
        let mut out = String::new();
        for c in text.chars() {
            out.push_str(&r.push(&c.to_string()));
            out.push_str(&r.flush());
        }
        out.push_str(&r.finish());
        free_of(what, &out, key);
        assert_eq!(
            out,
            format!("before {MARKER} after\nnext line"),
            "{what}: redacted whole, the rest as written"
        );
    }

    // Two pushes with a flush between them, the value across the cut.
    let mut r = StreamRedactor::new();
    let (head, tail) = SPLIT.split_at(20);
    let mut out = r.push(&format!("start {head}"));
    out.push_str(&r.flush());
    out.push_str(&r.push(&format!("{tail} end\n")));
    out.push_str(&r.finish());
    assert_eq!(out, format!("start {MARKER} end\n"));
}

/// `register` serves values that are not `SecretString`s; the stream sees
/// them too, and `Default` is `new`.
#[test]
fn a_registered_value_is_redacted_by_the_stream() {
    register(HELD);
    let mut r = StreamRedactor::default();
    let mut out = r.push(&format!("echo {HELD}\n"));
    out.push_str(&r.finish());
    assert_eq!(out, format!("echo {MARKER}\n"));
}

// ---------------------------------------------------- review round 2, R2
//
// Manager's triage, 2026-11-26: `push` reads the whole held text only when
// the push holds a line end or a PEM block is held, and the held text is
// capped at 64 KiB: past the cap it is redacted and sent out (fail closed).
// Written first (tester, 2026-11-26).

/// The most the stream holds back.
const CAP: usize = 64 * 1024;

/// `pieces` pushes of `piece` through a new stream: the largest amount it
/// held after any push, the bytes pushed and everything that came out.
fn pushes(piece: &str, pieces: usize) -> (usize, usize, String) {
    let mut r = StreamRedactor::new();
    let (mut pushed, mut out, mut max_held) = (0usize, String::new(), 0usize);
    for _ in 0..pieces {
        out.push_str(&r.push(piece));
        pushed += piece.len();
        max_held = max_held.max(pushed - out.len());
    }
    out.push_str(&r.finish());
    (max_held, pushed, out)
}

/// R2: 40,000 pushes of 8 bytes with no line end (one long run of key
/// characters, the case that is held back longest) finish in linear time,
/// and after every push the stream holds at most 64 KiB; nothing in it is a
/// secret, so all of it comes out, unchanged. Story 3.12: timed against
/// 40,000 pushes of an 8-byte line (`support/bounded.rs`), not a fixed 2 s.
#[test]
fn forty_thousand_small_pushes_finish_within_a_bound_and_hold_at_most_64_kib() {
    let (max_held, pushed, out) = bounded::linear_against(
        "40,000 pushes of 8 bytes",
        || pushes("abcdefgh", 40_000),
        || drop(pushes("abc def\n", 40_000)),
    );
    assert!(max_held <= CAP, "held {max_held} bytes at most, cap {CAP}");
    assert_eq!(out.len(), pushed);
    assert!(out.bytes().all(|b| b"abcdefgh".contains(&b)), "unchanged");
}

/// R2: an unfinished PEM private-key block held past the cap goes out
/// redacted (fail closed): what goes out holds `[redacted]`, never the
/// header, and never the block's first 16 KiB of body lines. The line
/// before it went out as it was. (Review round 3, S3, tester 2026-11-26:
/// superseded in part. A block now ends at a 16 KiB bound; since story
/// 4.41 the lines after the bound go out with their base64 runs redacted
/// until the end line or 1 MiB, so this test, which gives each line its
/// own text, pins only the first 16 KiB.)
#[test]
fn a_held_unfinished_pem_block_past_the_cap_goes_out_redacted() {
    let header = ["-----BEGIN RSA ", "PRIVATE KEY-----\n"].concat();
    let line = |n: usize| {
        let head = format!("c25pemBODYcanary{n:06}");
        format!("{head}{}\n", "Q".repeat(63 - head.len()))
    };
    let mut r = StreamRedactor::new();
    let mut out = r.push("a log line before the block\n");
    out.push_str(&r.push(&header));
    let (mut pushed, mut n, mut first) = (header.len(), 0usize, Vec::new());
    while pushed <= CAP + 4 * 1024 {
        let text = line(n);
        if pushed + text.len() <= 16 * 1024 {
            first.push(text.clone());
        }
        out.push_str(&r.push(&text));
        pushed += text.len();
        n += 1;
    }
    assert!(
        out.starts_with("a log line before the block\n"),
        "{}",
        &out[..out.len().min(200)]
    );
    assert!(out.contains(MARKER), "the held block went out redacted");
    assert!(!first.is_empty());
    for text in &first {
        assert!(
            !out.contains(text.as_str()),
            "no line of its first 16 KiB is out"
        );
    }
    assert!(!out.contains("PRIVATE KEY"), "nor its header");
}

// ---------------------------------------------------- review round 3, S3–S5
//
// Manager's triage, 2026-11-26 (the reviewer's probe, cases 2 to 6): a
// held or dropped PEM block ends at the first complete line that cannot be
// PEM body (a line outside the base64 alphabet, not a `Name: value` header
// and not blank), with a 16 KiB bound as the backstop; the text after the
// last line end survives the clear, so an end line split across it is
// still seen; at the 64 KiB cap a trailing run of key characters or a
// partial `-----BEGIN` is held back (up to a bound), so a key or a header
// split across the cap is still redacted; and while a block is held only
// the new text is searched for its end line. Written first (tester,
// 2026-11-26).

/// A PEM private-key header (built from two pieces).
fn begin() -> String {
    ["-----BEGIN RSA ", "PRIVATE KEY-----"].concat()
}

fn end() -> String {
    ["-----END RSA ", "PRIVATE KEY-----"].concat()
}

/// Body line `n` of a test key: 64 characters of the base64 alphabet,
/// each line different (test-only).
fn body_line(n: usize) -> String {
    let line = format!("MIIEc25pemBODY{n:06}");
    format!("{line}{}\n", "Q".repeat(64 - line.len()))
}

/// S3: one log line that holds a private-key header (a header only, no
/// key), then 5,000 ordinary log lines. The block ends at the first line
/// that cannot be PEM body, so every ordinary line comes out as written;
/// the header does not.
#[test]
fn a_lone_pem_header_does_not_swallow_the_lines_after_it() {
    let mut r = StreamRedactor::new();
    let mut out = r.push("line 1 ok\n");
    out.push_str(&r.push(&format!("attacker: {}\n", begin())));
    for i in 0..5000 {
        out.push_str(&r.push(&format!("2026-11-26T00:00:00Z INFO later legit line {i}\n")));
    }
    out.push_str(&r.finish());
    assert!(
        out.starts_with("line 1 ok\n"),
        "{}",
        &out[..out.len().min(200)]
    );
    assert_eq!(
        out.matches("later legit line").count(),
        5000,
        "every ordinary line after the header comes out"
    );
    for i in [0, 1, 2499, 4999] {
        assert!(
            out.contains(&format!("2026-11-26T00:00:00Z INFO later legit line {i}\n")),
            "line {i} comes out as written"
        );
    }
    assert!(!out.contains(&begin()), "the header itself does not");
}

/// S3: a real block (its header, `Name: value` headers, a blank line, a
/// base64 body and its end line) stays redacted whole, pushed whole or in
/// 7-byte pieces (so its end line is split across pushes); the lines after
/// it come out, and streaming goes on.
#[test]
fn a_real_pem_body_stays_redacted_and_the_stream_resumes_after_it() {
    let mut block = format!(
        "{}\nProc-Type: 4,ENCRYPTED\nDEK-Info: AES-128-CBC,0A1B2C3D4E5F\n\n",
        begin()
    );
    for n in 0..40 {
        block.push_str(&body_line(n));
    }
    block.push_str("MIIEc25pemTAIL==\n");
    block.push_str(&format!("{}\n", end()));
    let text = format!("before the block\n{block}after the block\nanother later line\n");

    for (what, piece) in [("whole", text.len()), ("7-byte pieces", 7)] {
        let mut r = StreamRedactor::new();
        let mut out = String::new();
        let bytes = text.as_bytes();
        for chunk in bytes.chunks(piece) {
            out.push_str(&r.push(std::str::from_utf8(chunk).unwrap()));
        }
        out.push_str(&r.finish());
        assert!(
            !out.contains("c25pemBODY"),
            "{what}: no body line comes out"
        );
        assert!(!out.contains("c25pemTAIL"), "{what}");
        assert!(!out.contains("DEK-Info"), "{what}: nor its headers");
        assert!(out.contains(MARKER), "{what}: the block went out redacted");
        for line in [
            "before the block\n",
            "after the block\n",
            "another later line\n",
        ] {
            assert!(out.contains(line), "{what}: `{line}` comes out: {out}");
        }
    }
}

/// S3: a block whose body goes on past the 16 KiB bound with no end line is
/// ended at the bound: its first 16 KiB never comes out.
///
/// Story 4.41 (DR-212; owner, 2026-12-19: must close before v0.1, "a PEM
/// block over 16 KiB gets the same base64-redacting tail as PGP"): what is
/// pushed after the bound no longer streams out as written. Until the
/// block's end line or 1 MiB, each line goes out with every run of 16 or
/// more base64 characters `[redacted]`; a line with no such run (the log
/// line here) still comes out as written. This replaces S3's "the stream
/// resumes after the bound" by the owner's decision.
#[test]
fn a_pem_block_past_the_16_kib_bound_ends() {
    let mut r = StreamRedactor::new();
    let mut out = r.push(&format!("{}\n", begin()));
    let mut held = 0;
    let mut n = 0;
    while held <= 16 * 1024 + 1024 {
        let line = body_line(n);
        held += line.len();
        out.push_str(&r.push(&line));
        n += 1;
    }
    let before = out.len();
    for _ in 0..200 {
        out.push_str(&r.push("QUJDREVGR0hJSktMTU5PUFFSU1RVVldYWVo=\n"));
    }
    out.push_str(&r.push("a log line after the bound\n"));
    assert!(
        !out.contains("QUJDREVGR0hJSktMTU5PUFFSU1RVVldYWVo="),
        "past the bound, base64 runs stay redacted (story 4.41)"
    );
    assert_eq!(
        out[before..],
        format!("{MARKER}\n").repeat(200) + "a log line after the bound\n",
        "each of the 200 lines as `[redacted]`, the log line as written"
    );
    assert!(
        !out.contains(&body_line(0)),
        "the block's start never comes out"
    );
    assert!(!out.contains(&body_line(10)));
}

/// S3 (the reviewer's probe, case 3): an end line split across the clear
/// of a held block is still found, and the lines after it come out. Body
/// lines are pushed until the stream sends the block's start out, more
/// until just under the 64 KiB cap, then `-----EN` across the cap and
/// `D RSA PRIVATE KEY-----` in the next push.
#[test]
fn an_end_line_split_across_the_clear_is_found_and_streaming_resumes() {
    let mut r = StreamRedactor::new();
    let mut out = r.push(&format!("{}\n", begin()));
    let mut n = 0;
    let mut early = Vec::new();
    loop {
        let line = body_line(n);
        let before = out.len();
        out.push_str(&r.push(&line));
        early.push(line);
        n += 1;
        if out.len() > before || n > 20_000 {
            break;
        }
    }
    let mut held = 0usize;
    while held + 64 < CAP {
        let line = format!("{}\n", "A".repeat(63));
        out.push_str(&r.push(&line));
        held += line.len();
    }
    let pad = CAP - held + 1 - "-----EN".len();
    out.push_str(&r.push(&format!("{}-----EN", "B".repeat(pad))));
    out.push_str(&r.push("D RSA PRIVATE KEY-----\nafter the block: visible\n"));
    out.push_str(&r.push("another later line\n"));
    out.push_str(&r.finish());
    assert!(
        out.contains("after the block: visible\n"),
        "the end line is found"
    );
    assert!(out.contains("another later line\n"), "streaming resumes");
    for line in &early {
        assert!(
            !out.contains(line.as_str()),
            "the block's start never comes out"
        );
    }
}

/// S4 (probe case 4): a key-shaped token (`ghp_` and 36 key characters,
/// never registered) split by the 64 KiB cap, after 8 or after 14 of its
/// characters, comes out redacted: no piece of 16 of it, and not its tail.
#[test]
fn a_key_shaped_token_split_across_the_cap_comes_out_redacted() {
    let token = ["gh", "p_QQQQ"].concat() + &"z9".repeat(16);
    assert_eq!(token.len(), 40);
    let filler = "x".repeat(CAP - 6);
    for split in [8, 14] {
        let mut r = StreamRedactor::new();
        let mut out = r.push(&format!("{filler} {}", &token[..split]));
        out.push_str(&r.push(&format!("{}\n", &token[split..])));
        out.push_str(&r.finish());
        free_of(&format!("split after {split}"), &out, &token);
        assert!(
            !out.contains(&token[split..]),
            "split after {split}: the tail"
        );
        assert!(out.contains(MARKER), "split after {split}");
    }
}

/// S4 (probe case 5): a PEM header split by the 64 KiB cap inside a
/// one-line JSON value (its line ends written `\n`) still redacts the
/// block: its body does not come out.
#[test]
fn a_pem_header_split_across_the_cap_still_redacts_the_block() {
    let begin = ["-----BEGIN ", "PRIVATE KEY-----"].concat();
    let end = ["-----END ", "PRIVATE KEY-----"].concat();
    let body = "MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQC7c25pem";
    let filler = "y".repeat(CAP - 10);
    let mut r = StreamRedactor::new();
    let mut out = r.push(&format!(
        "{{\"f\":\"{filler}\",\"private_key\":\"{}",
        &begin[..14]
    ));
    out.push_str(&r.push(&format!("{}\\n{body}\\n{end}\\n\"}}\n", &begin[14..])));
    out.push_str(&r.finish());
    assert!(!out.contains(body), "the block's body does not come out");
    assert!(!out.contains("c25pem"));
    assert!(out.contains(MARKER));
}

/// S5 (probe case 6): 100,000 eight-byte lines pushed after a block header
/// (each a line of the base64 alphabet, so the block is held as long as
/// the rules hold it) finish in linear time: only the new text is searched
/// for the end line. Story 3.12: timed against the same lines of prose with
/// no header (`support/bounded.rs`), not a fixed 5 s.
#[test]
fn a_hundred_thousand_short_lines_after_a_block_header_finish_within_a_bound() {
    let lines = |head: String, line: &'static str| {
        let mut r = StreamRedactor::new();
        let mut out = r.push(&head);
        for _ in 0..100_000 {
            out.push_str(&r.push(line));
        }
        out.push_str(&r.finish());
        out
    };
    let done = bounded::linear_against(
        "100,000 eight-byte lines after a block header",
        move || lines(format!("{}\n", begin()), "AAAAAAA\n"),
        move || drop(lines("the cat ".repeat(4) + "\n", "the cat\n")),
    );
    assert!(!done.contains(&begin()), "the header never comes out");
}

// ---------------------------------------------------- review round 4, T1, T4
//
// Manager's triage, 2026-11-26 (the reviewer's r4 probe, cases 2, 3, 3b
// and 8): S3's early end let a prefixed PEM body out raw. After a block
// ends early, until its END line or the 16 KiB bound, each line goes out
// at once with every run of 16 or more base64 characters `[redacted]`; and
// one large push finds the chunk's last `-----END` once. Written first
// (tester, 2026-11-26).

/// The longest run of base64-alphabet characters (`A-Z a-z 0-9 + / =`) in
/// `text`.
fn longest_base64_run(text: &str) -> usize {
    let (mut best, mut run) = (0, 0);
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"+/=".contains(&b) {
            run += 1;
            best = best.max(run);
        } else {
            run = 0;
        }
    }
    best
}

/// How a style prints line `n` of a block.
type Prefix = fn(usize, &str) -> String;

/// T1: a 40-line private-key block whose lines all carry a prefix, as
/// `cat -n`, a diff's removed lines and a `> ` quote print it, pushed in
/// 7-byte pieces (so its END line comes in a later push than its start),
/// between two log lines. No body line comes out, no run of 16 or more
/// base64 characters comes out (each is `[redacted]`), and the log lines
/// around it come out as written. (`a_lone_pem_header_does_not_swallow_the_lines_after_it`
/// keeps the 5,000 ordinary lines after a lone header coming out.)
#[test]
fn a_prefixed_pem_body_never_comes_out() {
    let body: Vec<String> = (0..40)
        .map(|n| {
            let mut line = format!("BODY{n:04}c25pem");
            while line.len() < 64 {
                line.push_str("QUJDREVGR0hJSktMTU5PUFFSU1RVVldYWVo");
            }
            line.truncate(64);
            line
        })
        .collect();
    let mut lines = vec![begin()];
    lines.extend(body.iter().cloned());
    lines.push(end());

    let styles: [(&str, Prefix); 3] = [
        ("cat -n", |n, l| format!("{:>6}\t{l}\n", n + 1)),
        ("a diff's removed lines", |_, l| format!("-{l}\n")),
        ("a `> ` quote", |_, l| format!("> {l}\n")),
    ];
    for (what, style) in styles {
        let block: String = lines.iter().enumerate().map(|(n, l)| style(n, l)).collect();
        let text = format!("log: before the block\n{block}log: after the block\n");
        let mut r = StreamRedactor::new();
        let mut out = String::new();
        for chunk in text.as_bytes().chunks(7) {
            out.push_str(&r.push(std::str::from_utf8(chunk).unwrap()));
        }
        out.push_str(&r.finish());
        for line in &body {
            assert!(!out.contains(line.as_str()), "{what}: a body line came out");
        }
        assert!(
            !out.contains("c25pem"),
            "{what}: a piece of the body came out"
        );
        assert!(
            longest_base64_run(&out) < 16,
            "{what}: a run of {} base64 characters came out",
            longest_base64_run(&out)
        );
        assert!(out.contains(MARKER), "{what}");
        assert!(out.starts_with("log: before the block\n"), "{what}");
        assert!(out.ends_with("log: after the block\n"), "{what}: {out}");
    }
}

/// T4 (r4 probe case 8): one push of 1 MiB of lone headers, each followed
/// by a line that cannot be PEM body, finishes in linear time; every
/// header is redacted and every text line comes out. Story 3.12: timed
/// against one push of prose lines of the same size (`support/bounded.rs`),
/// not a fixed 2 s.
#[test]
fn a_megabyte_push_of_lone_headers_finishes_within_a_bound() {
    let unit = format!("{}\nx y\n", begin());
    let count = 1024 * 1024 / unit.len() + 1;
    let big = unit.repeat(count);
    assert!(big.len() >= 1024 * 1024);
    let twin = "the cat\n".repeat(big.len() / 8 + 1);
    let one_push = |text: &str| {
        let mut r = StreamRedactor::new();
        let mut out = r.push(text);
        out.push_str(&r.finish());
        out
    };
    let out = bounded::linear_against(
        "one 1 MiB push of lone headers",
        move || one_push(&big),
        move || drop(one_push(&twin)),
    );
    assert!(!out.contains("PRIVATE KEY"), "every header is redacted");
    assert_eq!(
        out.matches("x y\n").count(),
        count,
        "every text line comes out"
    );
}

// ---------------------------------------------------------- review round 5, U1
//
// Manager's triage, 2026-11-26 (the reviewer's r5 probe, cases B and B3):
// a real private-key header that arrives while a lone header's 16 KiB tail
// is active was used up as an ordinary tail line; the tail then expired
// partway through the new key and the rest of it came out raw (3, 19 and
// 35 of 50 body lines at 13, 14 and 15 KiB). A line that holds a
// private-key header ends the tail without being used up, so the new block
// is held. Written first (tester, 2026-11-26).

/// U1: a lone header line, then 13, 14 or 15 KiB of ordinary log lines,
/// then a real 50-line key whose last body line is short, all pushed in
/// 7-byte pieces. No body line comes out, the short last line included;
/// the log lines and the line after the key come out as written.
#[test]
fn a_real_key_after_a_lone_header_and_log_lines_never_comes_out() {
    let body: Vec<String> = (0..50)
        .map(|n| {
            let mut line = format!("BODY{n:04}c25pem");
            while line.len() < 64 {
                line.push_str("QUJDREVGR0hJSktMTU5PUFFSU1RVVldYWVo");
            }
            line.truncate(64);
            line
        })
        .collect();
    const SHORT: &str = "QUJDc25==";
    let mut key = format!("{}\n", begin());
    for line in &body {
        key.push_str(line);
        key.push('\n');
    }
    key.push_str(&format!("{SHORT}\n{}\n", end()));
    let log_line = "2026-11-26T00:00:00Z INFO an ordinary log line\n";

    for kib in [13usize, 14, 15] {
        let mut filler = String::new();
        while filler.len() < kib * 1024 {
            filler.push_str(log_line);
        }
        let text = format!(
            "error: unexpected {}\nnext line\n{filler}{key}after the key\n",
            begin()
        );
        let mut r = StreamRedactor::new();
        let mut out = String::new();
        for chunk in text.as_bytes().chunks(7) {
            out.push_str(&r.push(std::str::from_utf8(chunk).unwrap()));
        }
        out.push_str(&r.finish());
        let leaked = body.iter().filter(|l| out.contains(l.as_str())).count();
        assert_eq!(leaked, 0, "{kib} KiB: {leaked} of 50 body lines came out");
        assert!(
            !out.contains("c25pem"),
            "{kib} KiB: a piece of the body came out"
        );
        assert!(
            !out.contains(&format!("\n{SHORT}\n")),
            "{kib} KiB: the short last line came out"
        );
        assert_eq!(
            out.matches(log_line).count(),
            filler.matches(log_line).count(),
            "{kib} KiB: every log line comes out"
        );
        assert!(out.contains("next line\n"), "{kib} KiB");
        assert!(out.ends_with("after the key\n"), "{kib} KiB");
    }
}

// ------------------------------------------------- story 4.41, DR-212 (PEM tail)
//
// Owner, 2026-12-19: DR-212 must close before v0.1; "a PEM block over
// 16 KiB gets the same base64-redacting tail as PGP". After a PEM block
// passes its 16 KiB bound, or a line ends it early (a body behind a
// `cat -n`, `grep` file name, diff `-` or `> ` prefix), each line goes out
// with every run of 16 or more base64 characters `[redacted]` until the
// block's end line or 1 MiB; past 1 MiB the stream goes on as written
// (bounded). Written first (story 4.41).

/// Body line `n` of a test key tagged `tag`: 64 characters of the base64
/// alphabet, each line different (test-only).
fn tagged_body_line(tag: &str, n: usize) -> String {
    let mut line = format!("{tag}{n:06}c25pem{tag}");
    while line.len() < 64 {
        line.push_str("QUJDREVGR0hJSktMTU5PUFFSU1RVVldYWVo");
    }
    line.truncate(64);
    line
}

/// A PEM private-key block (header, body lines, end line) of at least
/// `kib` KiB, each line given by `style` (its number in the block and its
/// text).
fn big_block(tag: &str, kib: usize, first: usize, style: Prefix) -> String {
    let mut lines = vec![begin()];
    let mut size = 0;
    let mut n = 0;
    while size < kib * 1024 {
        let line = tagged_body_line(tag, n);
        size += line.len() + 1;
        lines.push(line);
        n += 1;
    }
    lines.push(end());
    lines
        .iter()
        .enumerate()
        .map(|(n, l)| style(first + n, l))
        .collect()
}

/// `text` through one stream in pieces of `piece` bytes.
fn through(text: &str, piece: usize) -> String {
    let mut r = StreamRedactor::new();
    let mut out = String::new();
    for chunk in text.as_bytes().chunks(piece) {
        out.push_str(&r.push(std::str::from_utf8(chunk).unwrap()));
    }
    out.push_str(&r.finish());
    out
}

const PLAIN: Prefix = |_, l| format!("{l}\n");
const CAT_N: Prefix = |n, l| format!("{:>6}\t{l}\n", n + 1);

/// 4.41: a PEM block of 20, 40 or 200 KiB, between two log lines, pushed
/// whole and in 7-byte pieces: no body line comes out, no run of 16 or
/// more base64 characters, and the log lines come out as written.
#[test]
fn a_pem_body_over_16_kib_never_comes_out() {
    for kib in [20usize, 40, 200] {
        let text = format!(
            "log: before the block\n{}log: after the block\n",
            big_block("BODY", kib, 0, PLAIN)
        );
        for piece in [text.len(), 7] {
            let out = through(&text, piece);
            let what = format!("{kib} KiB in pieces of {piece}");
            assert!(
                !out.contains("c25pem"),
                "{what}: a piece of the body came out"
            );
            assert!(
                longest_base64_run(&out) < 16,
                "{what}: a run of {} base64 characters came out",
                longest_base64_run(&out)
            );
            assert!(out.starts_with("log: before the block\n"), "{what}");
            assert!(out.ends_with("log: after the block\n"), "{what}");
        }
    }
}

/// 4.41: a 40 KiB PEM block whose every line carries a prefix (`cat -n`, a
/// `grep` file name, a diff's `-`, a `> ` quote), so its first body line
/// ends it early, pushed in 7-byte pieces: no body line comes out.
#[test]
fn a_prefixed_pem_body_over_16_kib_never_comes_out() {
    let styles: [(&str, Prefix); 4] = [
        ("cat -n", CAT_N),
        ("grep with file names", |_, l| format!("notes.txt:{l}\n")),
        ("a diff's removed lines", |_, l| format!("-{l}\n")),
        ("a `> ` quote", |_, l| format!("> {l}\n")),
    ];
    for (what, style) in styles {
        let text = format!(
            "log: before the block\n{}log: after the block\n",
            big_block("BODY", 40, 0, style)
        );
        let out = through(&text, 7);
        assert!(
            !out.contains("c25pem"),
            "{what}: a piece of the body came out"
        );
        assert!(
            longest_base64_run(&out) < 16,
            "{what}: a run of {} base64 characters came out",
            longest_base64_run(&out)
        );
        assert!(out.starts_with("log: before the block\n"), "{what}");
        assert!(
            out.ends_with("log: after the block\n"),
            "{what}: {}",
            &out[out.len().saturating_sub(200)..]
        );
    }
}

/// 4.41: two 24 KiB PEM blocks back to back (plain, and with `cat -n`
/// numbering across both), pushed whole and in 7-byte pieces: neither
/// body comes out, and the line after them does.
#[test]
fn two_pem_blocks_over_16_kib_back_to_back_never_come_out() {
    for (what, style) in [("plain", PLAIN), ("cat -n", CAT_N)] {
        let first = big_block("ONE", 24, 0, style);
        let second = big_block("TWO", 24, first.lines().count(), style);
        let text = format!("log: before\n{first}{second}log: after both\n");
        for piece in [text.len(), 7] {
            let out = through(&text, piece);
            assert!(
                !out.contains("c25pem"),
                "{what}, pieces of {piece}: a body came out"
            );
            assert!(longest_base64_run(&out) < 16, "{what}, pieces of {piece}");
            assert!(
                out.ends_with("log: after both\n"),
                "{what}, pieces of {piece}"
            );
        }
    }
}

/// 4.41: a 24 KiB PEM block next to a PGP armored private key, either
/// order, in 7-byte pieces: the PEM body never comes out, and the log line
/// after both does. (The PGP block itself is DR-208's, story 4.27; this
/// test pins only that a PGP block beside it does not let the PEM body
/// out.)
#[test]
fn a_pem_block_over_16_kib_next_to_a_pgp_block_never_comes_out() {
    let mut pgp = ["-----BEGIN PGP ", "PRIVATE KEY BLOCK-----\n\n"].concat();
    for n in 0..20 {
        pgp.push_str(&format!("c25pgp{n:04}{}\n", "QUJD".repeat(13)));
    }
    pgp.push_str("=c25p\n");
    pgp.push_str(&["-----END PGP ", "PRIVATE KEY BLOCK-----\n"].concat());
    let pem = big_block("BODY", 24, 0, PLAIN);
    for (what, text) in [
        (
            "PEM then PGP",
            format!("log: before\n{pem}{pgp}log: after both\n"),
        ),
        (
            "PGP then PEM",
            format!("log: before\n{pgp}{pem}log: after both\n"),
        ),
    ] {
        let out = through(&text, 7);
        assert!(
            !out.contains("c25pem"),
            "{what}: a piece of the PEM body came out"
        );
        // PGP bodies are a key shape since story 4.27 (DR-208, PR 225).
        assert!(
            !out.contains("c25pgp"),
            "{what}: a piece of the PGP body came out"
        );
        assert!(out.ends_with("log: after both\n"), "{what}");
    }
}

/// 4.41: the end line ends the tail. A 24 KiB PEM block (plain, and with
/// `cat -n`), then 50 base64-looking lines and a log line, in 7-byte
/// pieces: the body never comes out, and every line after the end line
/// comes out as written.
#[test]
fn the_end_line_inside_the_tail_ends_it() {
    const AFTER: &str = "QUJDREVGR0hJSktMTU5PUFFSU1RVVldYWVo=\n";
    for (what, style) in [("plain", PLAIN), ("cat -n", CAT_N)] {
        let text = format!(
            "{}{}log: after the block\n",
            big_block("BODY", 24, 0, style),
            AFTER.repeat(50)
        );
        let out = through(&text, 7);
        assert!(
            !out.contains("c25pem"),
            "{what}: a piece of the body came out"
        );
        assert_eq!(
            out.matches(AFTER).count(),
            50,
            "{what}: every line after the end line comes out as written"
        );
        assert!(out.ends_with("log: after the block\n"), "{what}");
    }
}

/// 4.41: a PEM block with no end line within 1 MiB. Pushed line by line, no
/// body line within its first 16 KiB and the 1 MiB after it comes out; the
/// tail is bounded, so lines pushed more than 4 KiB past that come out as
/// written.
#[test]
fn a_pem_block_with_no_end_within_1_mib_is_bounded() {
    let covered = 16 * 1024 + 1024 * 1024;
    let mut r = StreamRedactor::new();
    let header = format!("{}\n", begin());
    let mut out = r.push(&header);
    let mut pushed = header.len();
    let mut n = 0;
    loop {
        let line = format!("{}\n", tagged_body_line("IN", n));
        if pushed + line.len() > covered {
            break;
        }
        out.push_str(&r.push(&line));
        pushed += line.len();
        n += 1;
    }
    while pushed < covered + 4 * 1024 {
        let line = format!("{}\n", tagged_body_line("MID", n));
        out.push_str(&r.push(&line));
        pushed += line.len();
        n += 1;
    }
    let past: Vec<String> = (0..100)
        .map(|k| format!("{}\n", tagged_body_line("PAST", k)))
        .collect();
    for line in &past {
        out.push_str(&r.push(line));
    }
    out.push_str(&r.push("log: after the cap\n"));
    out.push_str(&r.finish());
    assert!(
        !out.contains("c25pemIN"),
        "a body line within 16 KiB + 1 MiB came out"
    );
    for line in &past {
        assert!(
            out.contains(line.as_str()),
            "past 1 MiB the stream goes on as written"
        );
    }
    assert!(out.ends_with("log: after the cap\n"));
}

/// 4.41, review round 1 (L1): a private key on one line (a JSON value whose
/// line ends are written `\n`) longer than the 64 KiB cap, pushed in 1 KiB
/// pieces: the cap sends the header's part out redacted, and the rest of
/// the key, past the cap, never comes out either.
#[test]
fn a_one_line_escaped_key_over_the_64_kib_cap_never_comes_out() {
    let mut key = format!("{}\\n", begin());
    let mut n = 0;
    while key.len() < 80 * 1024 {
        key.push_str(&tagged_body_line("BODY", n));
        key.push_str("\\n");
        n += 1;
    }
    key.push_str(&format!("{}\\n", end()));
    let text = format!("{{\"private_key\":\"{key}\"}}\nlog: after the key\n");
    let out = through(&text, 1024);
    assert!(!out.contains("c25pem"), "a piece of the key came out");
    assert!(
        longest_base64_run(&out) < 16,
        "a run of {} base64 characters came out",
        longest_base64_run(&out)
    );
    assert!(out.ends_with("log: after the key\n"));
}

/// 4.41 (owner, 2026-12-19, PR 229): in a one-line key's tail, the 64 KiB
/// cap never cuts right after a `+`, `/` or `=` of a body line, so the
/// short piece of the line before it (here `nc25pem` and its `+`, `/`,
/// `=`) is never sent out in the clear: the kept-back run takes `+`, `/`
/// and `=` while the tail is on, and joins the rest of the line.
#[test]
fn a_one_line_key_cut_after_a_plus_or_slash_at_the_cap_never_comes_out() {
    for ending in ["c25pem+/", "c25pem/+", "c25pem+/="] {
        let mut r = StreamRedactor::new();
        let mut out = r.push(&format!("{{\"private_key\":\"{}\\n", begin()));
        // Past the cap once, so the header goes out and the tail is on.
        let mut first = String::new();
        let mut n = 0;
        while first.len() < 70 * 1024 {
            first.push_str(&tagged_body_line("ONE", n));
            first.push_str("\\n");
            n += 1;
        }
        out.push_str(&r.push(&first));
        // Past the cap again, the push ending inside a body line, just
        // after its `+`, `/` or `=`.
        let mut second = String::new();
        while second.len() <= 66 * 1024 {
            second.push_str(&tagged_body_line("TWO", n));
            second.push_str("\\n");
            n += 1;
        }
        second.push_str(ending);
        out.push_str(&r.push(&second));
        out.push_str(&r.push(&format!(
            "QUJDREVGR0hJSktMTU5PUFFSU1RVVldYWVo\\n{}\\n\"}}\nlog: after the key\n",
            end()
        )));
        out.push_str(&r.finish());
        assert!(
            !out.contains("c25pem"),
            "{ending}: a piece of the key came out"
        );
        assert!(out.ends_with("log: after the key\n"), "{ending}");
    }
}

// ------------------------------------------------------------- story 4.42
//
// Owner, 2026-12-20 (the low at `redaction.rs:443` from the verify-only
// review of PR 229): in a key's tail, when the 64 KiB cap's kept-back run
// starts before the 1 KiB floor, the part of the run before the cut goes out
// as `[redacted]`, never as its characters. Written first (story 4.42).

/// One line of `head_len` base64 characters (the head of a run) and 1 KiB
/// more of the run, after a filler that ends in `ENDOFLOG `, sized so the
/// line is over the 64 KiB cap and the run starts `head_len` bytes before
/// the floor (the line's length less 1 KiB), with no line end.
fn line_with_a_run_across_the_floor(head_len: usize) -> (String, String) {
    let head: String = "c25pemHEADQRSTUVWXYZ".chars().take(head_len).collect();
    let rest = "QUJD".repeat(256);
    let mut filler = String::new();
    while filler.len() < 66 * 1024 {
        filler.push_str("log line words ");
    }
    filler.push_str("ENDOFLOG ");
    // The run is `head` + `rest`; the floor sits 1 KiB before the end, so a
    // `rest` of exactly 1 KiB puts the floor right after `head`.
    assert_eq!(rest.len(), 1024);
    (format!("{filler}{head}{rest}"), head)
}

/// 4.42: a PEM block over 16 KiB, so its tail is on, then one line over the
/// cap whose trailing base64 run starts 1 to 15 bytes before the floor: the
/// text before the run is followed by `[redacted]`, and no character of the
/// run's head comes out.
#[test]
fn a_short_run_head_before_the_cap_floor_in_a_key_tail_never_comes_out() {
    let mut block = format!("{}\n", begin());
    let mut n = 0;
    while block.len() < 20 * 1024 {
        block.push_str(&format!("{}\n", tagged_body_line("BODY", n)));
        n += 1;
    }
    for head_len in 1..=15 {
        let (line, head) = line_with_a_run_across_the_floor(head_len);
        let mut r = StreamRedactor::new();
        let mut out = r.push(&block);
        out.push_str(&r.push(&line));
        out.push_str(&r.push(&format!("\n{}\nlog: after the key\n", end())));
        out.push_str(&r.finish());
        let at = out
            .find("ENDOFLOG ")
            .expect("the text before the run is out")
            + 9;
        assert!(
            out[at..].starts_with(MARKER),
            "head of {head_len}: `{head}` came out as `{}`",
            &out[at..(at + 40).min(out.len())]
        );
        assert!(
            !out.contains("c25pem"),
            "head of {head_len}: a piece of the key came out"
        );
        assert!(out.ends_with("log: after the key\n"), "head of {head_len}");
    }
}

/// 4.42: the same line with no key tail on comes out exactly as written.
#[test]
fn a_line_over_the_cap_with_no_key_tail_comes_out_as_written() {
    for head_len in [1usize, 8, 15] {
        let (line, _) = line_with_a_run_across_the_floor(head_len);
        let text = format!("log: before\n{line}\nlog: after\n");
        let mut r = StreamRedactor::new();
        let mut out = r.push("log: before\n");
        out.push_str(&r.push(&line));
        out.push_str(&r.push("\nlog: after\n"));
        out.push_str(&r.finish());
        assert!(out == text, "head of {head_len}: the line was changed");
    }
}
