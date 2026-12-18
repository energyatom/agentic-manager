//! RULE-12 trust test (story 4.27, AD-17; DR-208, DR-211): the redaction
//! layer also knows a PGP private-key block (in one text and streamed), and
//! matches a registered value's case variants, its percent-encoded forms
//! and its double-escaped JSON form. Canary values only; no network, no
//! real Keychain. Each test runs in its own process under nextest, so the
//! registry is this test's alone. Written first.
#![forbid(unsafe_code)]

#[path = "support/egress.rs"]
mod net;
#[path = "support/rule_12.rs"]
mod rule12;

use am_domain::redaction::{MARKER, StreamRedactor, holds_secret, key_spans, redact, register};
use rule12::{assert_free_of, json_escaped, percent};

/// A PGP armored private key, canary body (no real key): its header, two
/// armor headers, a blank line, body lines, the checksum and its end line.
fn pgp_block() -> String {
    [
        ["-----BEGIN PGP ", "PRIVATE KEY BLOCK-----\n"].concat(),
        "Version: c25 canary 1\n".to_string(),
        "Comment: c25 test only\n".to_string(),
        "\n".to_string(),
        "lQOYBGc25pgpCanaryBodyLineOne0123456789abcdefABCDEF0123456789abcd\n".to_string(),
        "c25pgpCanaryBodyLineTwo0123456789abcdefABCDEF0123456789abcdefgh\n".to_string(),
        "=c25X\n".to_string(),
        ["-----END PGP ", "PRIVATE KEY BLOCK-----"].concat(),
    ]
    .concat()
}

/// The body's pieces that must never come out.
const PGP_BODY: [&str; 3] = [
    "lQOYBGc25pgpCanaryBodyLineOne0123456789abcdefABCDEF0123456789abcd",
    "c25pgpCanaryBodyLineTwo0123456789abcdefABCDEF0123456789abcdefgh",
    "c25 canary 1",
];

/// DR-208: a PGP private-key block is redacted whole in one text, as a
/// PEM block is: header, armor headers, body, checksum and end line become
/// one marker, and the words around it stay.
#[test]
fn a_pgp_private_key_block_is_redacted_whole_in_one_text() {
    let block = pgp_block();
    let text = format!("before\n{block}\nafter");
    assert!(holds_secret(&text), "the block is a secret shape");
    let out = redact(&text);
    assert_eq!(out, format!("before\n{MARKER}\nafter"), "{out}");
    assert_free_of("one text", &out, &PGP_BODY);
    assert!(!out.contains("PGP PRIVATE"), "no header left: {out}");
    assert_eq!(
        key_spans(&text).len(),
        1,
        "the whole block is one key-shaped span"
    );
}

/// DR-208, streamed: the same block written to a `StreamRedactor` in
/// small pieces, split inside its header and its body, comes out as one
/// marker; nothing of it goes out before its end line.
#[test]
fn a_pgp_private_key_block_is_redacted_whole_when_streamed() {
    let text = format!("before\n{}\nafter\n", pgp_block());
    let mut stream = StreamRedactor::new();
    let mut out = String::new();
    let bytes = text.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        let mut to = (at + 7).min(bytes.len());
        while !text.is_char_boundary(to) {
            to += 1;
        }
        out.push_str(&stream.push(&text[at..to]));
        at = to;
    }
    out.push_str(&stream.finish());
    assert_eq!(out, format!("before\n{MARKER}\nafter\n"), "{out}");
    assert_free_of("streamed", &out, &PGP_BODY);
}

/// DR-211: a registered value in another case (all upper, all lower, and
/// mixed) is redacted, whole and as a 16-character piece.
#[test]
fn a_case_variant_of_a_registered_value_is_redacted() {
    let value = "c25CaseCanary-MixedVALUE-0a1B2c3D";
    register(value);
    let swapped: String = value
        .chars()
        .map(|c| {
            if c.is_ascii_uppercase() {
                c.to_ascii_lowercase()
            } else {
                c.to_ascii_uppercase()
            }
        })
        .collect();
    for (what, form) in [
        ("upper", value.to_ascii_uppercase()),
        ("lower", value.to_ascii_lowercase()),
        ("swapped", swapped.clone()),
        ("an upper piece of 16", value[4..20].to_ascii_uppercase()),
    ] {
        let out = redact(&format!("left {form} right"));
        assert_eq!(out, format!("left {MARKER} right"), "{what}: {out}");
        assert_free_of(
            what,
            &out.to_ascii_lowercase(),
            &[&value.to_ascii_lowercase()],
        );
    }
}

/// DR-211: a registered value percent-encoded (upper- and lower-case hex,
/// and with a space as `+`, as a form body writes it) is redacted.
#[test]
fn a_percent_encoded_registered_value_is_redacted() {
    let value = "c25/pc t+of=a&b?c#d/e f";
    register(value);
    let upper = percent(value);
    assert_ne!(upper, value, "the canary changes when encoded");
    let lower = upper
        .split('%')
        .enumerate()
        .map(|(i, part)| {
            if i == 0 {
                part.to_string()
            } else {
                let (hex, rest) = part.split_at(2);
                format!("%{}{rest}", hex.to_ascii_lowercase())
            }
        })
        .collect::<String>();
    let plus = upper.replace("%20", "+");
    for (what, form) in [
        ("upper hex", upper),
        ("lower hex", lower),
        ("space as +", plus),
    ] {
        let out = redact(&format!("q={form}&next=1"));
        assert_eq!(out, format!("q={MARKER}&next=1"), "{what}: {out}");
    }
}

/// DR-211: a registered value JSON-escaped twice (a JSON string inside a
/// JSON string, as a logged request body shows it) is redacted.
#[test]
fn a_double_escaped_json_registered_value_is_redacted() {
    let value = "c25\"d\\b\"l/e\\s\"c4\\p\"q\\r";
    register(value);
    let once = json_escaped(value);
    let twice = json_escaped(&once);
    assert_ne!(once, twice);
    for (what, form) in [
        ("double-escaped", twice.clone()),
        (
            "double-escaped with \\/",
            json_escaped(&once.replace('/', "\\/")),
        ),
    ] {
        let out = redact(&format!("{{\"body\":\"{{\\\"k\\\":\\\"{form}\\\"}}\"}}"));
        assert!(out.contains(MARKER), "{what}: {out}");
        assert_free_of(what, &out, &[&form]);
    }
}
