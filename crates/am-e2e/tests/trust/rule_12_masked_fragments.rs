//! RULE-12 trust test (story 4.49, AD-17; DR-421): a provider that refuses
//! a key echoes its start and its end with a mask between (`sk-ab****yz`).
//! The redaction layer replaces the whole fragment, for a known key shape
//! and for a registered key with no known shape, in one text and streamed;
//! the config check finds the shape; ordinary text stays; and after a flow
//! whose provider echoes such fragments, neither the start nor the end of
//! the key is in any output, log, journal, History or audit file. Canary
//! values only; no network, no real Keychain. Each test runs in its own
//! process under nextest, so the registry is this test's alone. Written
//! first.
#![forbid(unsafe_code)]

#[path = "support/egress.rs"]
mod net;
#[path = "support/rule_12.rs"]
mod rule12;

use am_domain::redaction::{
    MARKER, StreamRedactor, holds_secret, holds_secret_whole, redact, register,
};
use am_testkit::FakeSecretStore;
use am_testkit::leak_scan::{Needle, Scanner};
use rule12::{
    ACCOUNT_A, ACCOUNT_C, ANTHROPIC_MESSAGES, COMPAT_COMPLETIONS, COMPAT_URL, KEY_A, KEY_C, Kit,
    add_anthropic, error, wire,
};

/// No known shape, and an end no hash or id can hold by chance.
const KEY_M: &str = "m49plainM-7f3a9e1b2c4d5e6f7081-wZqX";

/// The masks providers write between a key's start and end.
const MASKS: [&str; 9] = [
    "********************",
    "***",
    "...",
    "…",
    "••••",
    "····",
    "####",
    "\\u2026",
    "\\u2022\\u2022\\u2022",
];

/// Key-shaped starts, each too short to be a key by its shape alone.
const STARTS: [&str; 9] = [
    "sk-proj-Q7z",
    "sk-Q7z",
    "sk-",
    "sk-ant-Q7z",
    "ghp_Q7z",
    "hf_Q7z",
    "xoxb-Q7z",
    "AKIAQ7",
    "AIzaQ7z",
];

/// Row 1: start, mask and end become one marker, whatever the mask and the
/// prefix, inside JSON too; the words around stay.
#[test]
fn a_masked_key_fragment_becomes_one_marker() {
    for start in STARTS {
        for mask in MASKS {
            let text = format!("Incorrect API key provided: {start}{mask}w9Kx. You can");
            assert!(holds_secret(&text), "{text}");
            assert_eq!(
                redact(&text),
                format!("Incorrect API key provided: {MARKER}. You can"),
                "{text}"
            );
        }
    }
    assert_eq!(
        redact(r#"{"message":"bad key\nsk-proj-Q7z****w9Kx\nend"}"#),
        format!(r#"{{"message":"bad key\n{MARKER}\nend"}}"#),
        "after an escaped newline"
    );
    assert_eq!(
        redact("sk-Q7z...mid1...w9Kx!"),
        format!("{MARKER}!"),
        "a mask in two places leaves no tail"
    );
    assert_eq!(
        redact("sk-ant-api03-Q7zAAAABBBB****w9Kx"),
        MARKER,
        "a start long enough to be a shape takes its end with it"
    );
}

/// Row 2: the same of a registered key with no known shape, in any case;
/// a start and an end that are not both the key's stay.
#[test]
fn a_masked_fragment_of_a_registered_key_becomes_one_marker() {
    let before = redact("key c25p****d6e7");
    assert_eq!(before, "key c25p****d6e7", "not registered yet");
    register(KEY_C);
    for (start, end) in [
        ("c25p", "d6e7"),
        ("c25plai", "d6e7"),
        ("c25", "6e7"),
        ("C25P", "D6E7"),
        ("c25plainC-7f", "b4c5d6e7"),
    ] {
        for mask in MASKS {
            let text = format!("key={start}{mask}{end} refused");
            assert_eq!(redact(&text), format!("key={MARKER} refused"), "{text}");
            assert!(holds_secret(&text), "{text}");
        }
    }
    for other in ["c25p****zzzz", "zzzz****d6e7", "xc25p****d6e7x", "c2...e7"] {
        assert_eq!(redact(other), other, "not this key's start and end");
    }
}

/// Masks written with a character a key may hold itself: a run of one.
const TOKEN_MASKS: [&str; 7] = [
    "xxxxxxxx", "xxx", "XXXXXXXX", "--------", "---", "________", "___",
];

/// Review round 1, medium 1: a run of one repeated `x`, `X`, `-` or `_`
/// after a known prefix is a mask too, also when the prefix ends in it.
#[test]
fn a_fragment_masked_with_a_key_character_becomes_one_marker() {
    for start in STARTS {
        for mask in TOKEN_MASKS {
            let text = format!("Incorrect API key provided: {start}{mask}w9Kx. You can");
            assert!(holds_secret(&text), "{text}");
            assert!(holds_secret_whole(&text), "{text}");
            assert_eq!(
                redact(&text),
                format!("Incorrect API key provided: {MARKER}. You can"),
                "{text}"
            );
        }
    }
    for text in ["sk-Q7z-****w9Kx", "sk-Q7z---****w9Kx", "sk-Q7zxxx...w9Kx"] {
        assert_eq!(redact(text), MARKER, "two masks side by side: {text}");
    }
}

/// The same of a registered key with no known shape, also when the key's
/// own start or end holds the mask's character.
#[test]
fn a_registered_key_masked_with_a_key_character_becomes_one_marker() {
    const KEY_X: &str = "q4xxplain-7f3a9e1b2c4d5e6f-xxK9";
    register(KEY_C);
    register(KEY_X);
    for (start, end) in [
        ("c25p", "d6e7"),
        ("c25", "6e7"),
        ("C25P", "D6E7"),
        ("c25plainC-7f", "b4c5d6e7"),
        ("q4xx", "xxK9"),
        ("Q4XX", "XXK9"),
    ] {
        for mask in TOKEN_MASKS {
            let text = format!("key={start}{mask}{end} refused");
            assert_eq!(redact(&text), format!("key={MARKER} refused"), "{text}");
            assert!(holds_secret(&text), "{text}");
            assert!(!holds_secret_whole(&text), "shape only: {text}");
        }
    }
    for other in [
        "c25pxxxxzzzz",
        "zzzz----d6e7",
        "c25p--d6e7",
        "ac25p____d6e7",
    ] {
        assert_eq!(redact(other), other, "not this key's start and end");
    }
}

/// Review round 1, low 3: a fragment, or a whole key, straight after an
/// escape that ends in a letter or digit begins there.
#[test]
fn a_key_after_an_escape_that_ends_in_a_letter_is_found() {
    register(KEY_C);
    for escape in [
        "\\u003c",
        "\\u003C",
        "\\\\u0022",
        "%3D",
        "%3d",
        "\\x3c",
        "\\n",
    ] {
        for key in ["sk-Q7z***w9Kx", "sk-Q7zxxxxw9Kx", "c25p...d6e7", KEY_A] {
            let text = format!("key{escape}{key}\" end");
            assert_eq!(redact(&text), format!("key{escape}{MARKER}\" end"));
        }
    }
    for text in [
        "a003csk-Q7z***w9Kx",
        "3Dsk-Q7z***w9Kx",
        "u003csk-Q7z***w9Kx",
    ] {
        assert_eq!(redact(text), text, "no escape");
    }
}

/// Once the first and last four characters match, more of them give the
/// same answer whether they are right or wrong, so the layer is no oracle
/// for the rest of a key.
#[test]
fn longer_guesses_learn_nothing_about_a_registered_key() {
    register(KEY_C);
    assert_eq!(redact("c25plai****d6e7"), MARKER, "right");
    assert_eq!(redact("c25pZZZ****d6e7"), MARKER, "wrong after four");
    assert_eq!(redact("c25p****ZZZd6e7"), MARKER, "wrong before four");
    assert_eq!(redact("c25pZZZxxxxZZZd6e7"), MARKER, "whatever the mask");
}

/// Row 3: ordinary text with asterisks, dots or a bare prefix stays.
#[test]
fn ordinary_text_with_a_run_of_asterisks_or_dots_stays() {
    register(KEY_C);
    for text in [
        "***\n\n* * *\n\n**bold**text and ***strong***words",
        "wait...what? and so on…then more ... dots",
        "chapter 1 .......... 12",
        "/* ******** */ ####heading",
        "a bare sk-... or hf_***, or ghp_… and no end",
        "task-...list and disk-***x and risk-…y",
        "1.2.3 and ../../sk- and v1...v2",
        "****abcd",
        "---\ntitle: x\n---\n| --- | --- |\n-----BEGIN NOTE-----",
        "sign here: ________ or xxxxxxxx, XXXX",
        "a---b, snake___case and disk-xxxxy",
        "sk-xxxxxxxx, sk-____ and no end",
        "sk-toggleable__content sk-top--container",
    ] {
        assert_eq!(redact(text), text);
        assert!(!holds_secret(text), "{text}");
    }
}

/// Row 4: streamed in pieces of every size the fragment is still whole;
/// also when the 64 KiB cap falls inside it.
#[test]
fn a_masked_fragment_is_redacted_when_streamed() {
    for mask in ["****…", "xxxxxxxx"] {
        let text = format!("error: sk-Q7z{mask}w9Kx refused\nnext\n");
        for size in 1..12 {
            let mut stream = StreamRedactor::new();
            let mut out = String::new();
            let chars: Vec<char> = text.chars().collect();
            for piece in chars.chunks(size) {
                out.push_str(&stream.push(&piece.iter().collect::<String>()));
            }
            out.push_str(&stream.finish());
            assert_eq!(out, format!("error: {MARKER} refused\nnext\n"), "{size}");
        }
    }
    let mut stream = StreamRedactor::new();
    let mut out = stream.push(&format!("{} sk-proj-Q7z****", "word ".repeat(13_200)));
    assert!(!out.is_empty(), "past the cap");
    out.push_str(&stream.push("****w9Kx refused"));
    out.push_str(&stream.finish());
    assert!(
        out.ends_with(&format!(" {MARKER} refused")),
        "{}",
        out.len()
    );
}

/// Row 4, config: the check that keeps secrets out of files finds a masked
/// key by its shape, and never answers for a registered value's ends.
#[test]
fn the_config_check_finds_the_shape_and_is_no_oracle() {
    register(KEY_C);
    assert!(holds_secret_whole("token: sk-proj-Q7z****w9Kx"));
    assert!(!holds_secret_whole("token: c25p****d6e7"));
}

/// Row 12 (the ticket's high-risk extra): Accounts whose provider echoes
/// masked fragments of their key, tested with each error. The canary's
/// start and end, as separate needles, are in no output and no file.
#[tokio::test]
async fn a_flow_with_echoed_fragments_leaves_neither_start_nor_end() {
    let env = rule12::env();
    let keychain = FakeSecretStore::new();
    let wire = wire().answering();
    let mut printed = String::new();
    let (_, ran) = add_anthropic(&env, &keychain, &wire).await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    printed.push_str(&ran.all());
    let args = [
        "add",
        ACCOUNT_C,
        "--provider",
        "openai-compatible",
        "--base-url",
        COMPAT_URL,
    ];
    let ran = Kit::typing(&keychain, &[ACCOUNT_C, KEY_M])
        .run(&env, &wire, &args)
        .await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    printed.push_str(&ran.all());
    // What a provider shows of each key: its first 17 or 7, and last 4.
    let ends = [
        (&KEY_A[..17], &KEY_A[KEY_A.len() - 4..]),
        (&KEY_M[..7], &KEY_M[KEY_M.len() - 4..]),
    ];
    for status in [400, 401, 404, 429, 500, 503] {
        for mask in ["*********", "...", "…"] {
            for (url, account, (start, end)) in [
                (ANTHROPIC_MESSAGES, ACCOUNT_A, ends[0]),
                (COMPAT_COMPLETIONS, ACCOUNT_C, ends[1]),
            ] {
                let body = format!(
                    r#"{{"error":{{"message":"Incorrect API key provided: {start}{mask}{end}.","type":"x"}}}}"#
                );
                wire.transport.on(url, error(status, &body));
                let ran = Kit::piped(&keychain)
                    .run(&env, &wire, &["test", account, "--model", "example-model"])
                    .await;
                assert_eq!(ran.code, 1, "{}", ran.all());
                printed.push_str(&ran.all());
            }
        }
    }
    let scanner = Scanner::new(
        ends.iter()
            .flat_map(|(start, end)| [Needle::new(start), Needle::new(end)])
            .collect(),
    );
    assert!(
        scanner.scan_bytes(printed.as_bytes()).is_empty(),
        "a start or an end is printed"
    );
    let report = scanner.scan_paths(&env.scan_roots()).unwrap();
    assert!(!report.files.is_empty());
    assert!(report.findings.is_empty(), "{:#?}", report.findings);
}
