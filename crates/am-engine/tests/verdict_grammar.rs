//! Epic 3 story 16 (C4, AD-42; plan G1 to G13): the AI reviewer's verdict
//! grammar, exact. `am_engine::verdict::read` is the only thing between a
//! model reply and a released hand-off, so it approves only on an exact,
//! unambiguous match and every other reply is `Unclear` with its reason:
//!
//! 1. normal end of turn, no tool call, text at most 8,192 bytes; else
//!    `Stop`, `Tool` or `Size`;
//! 2. the text goes through `am_engine::structured::read` (story 4.24,
//!    AD-36 amended 2026-12-07): the bare object, or exactly one fenced
//!    block (```` ```json ```` or ```` ``` ````, nothing around it); a
//!    refused reply is `Shape`. The returned text, trimmed of ASCII
//!    whitespace (SP, HT, LF, CR), starts with `{` and ends with `}`; else
//!    `Shape`;
//! 3. exactly one RFC 8259 JSON object, the whole input consumed; else
//!    `Json`;
//! 4. keys within {`verdict`, `note`, `branch`}, each at most once
//!    (duplicates detected, not last-wins); else `Keys`;
//! 5. `verdict` present, its raw token byte-equal to `"approve"`,
//!    `"return"` or `"reject"`; else `Verdict`;
//! 6. `note`, if present, a JSON string of at most 4,000 characters,
//!    required and not blank for return and reject; else `Note`;
//! 7. `branch`, if present: only with return, only when the producer is a
//!    fan-in, byte-equal to one pinned branch key; else `Branch`;
//! 8. otherwise `Clear`.
//!
//! Pure: no store, no model. Branch keys are built in code (no sample id).
//! Written before `verdict.rs` exists (tester, 2026-12-02).
#![forbid(unsafe_code)]

use am_domain::StopReason;
use am_engine::verdict::{
    NOTE_MAX_CHARS, REPLY_MAX_BYTES, Reading, ReviewReply, Unclear, Verdict, read,
};

// ------------------------------------------------------------ helpers

const APPROVE: &str = r#"{"verdict":"approve"}"#;
const RETURN: &str = r#"{"verdict":"return","note":"n"}"#;
const REJECT: &str = r#"{"verdict":"reject","note":"n"}"#;

fn reply(text: &str) -> ReviewReply {
    ReviewReply {
        text: text.to_string(),
        stop: StopReason::EndTurn,
        tool_calls: 0,
    }
}

fn reply_with(text: &str, stop: StopReason, tool_calls: usize) -> ReviewReply {
    ReviewReply {
        text: text.to_string(),
        stop,
        tool_calls,
    }
}

/// Two pinned branch keys, generic, built in code.
fn keys() -> Vec<String> {
    vec![format!("{}-{}", "lane", 1), format!("{}-{}", "lane", 2)]
}

fn read_text(text: &str) -> Reading {
    read(&reply(text), None)
}

fn show(r: &Reading) -> String {
    match r {
        Reading::Clear(Verdict::Approve { note }) => format!("Clear(Approve {note:?})"),
        Reading::Clear(Verdict::Return { note, branch }) => {
            format!("Clear(Return {note:?} {branch:?})")
        }
        Reading::Clear(Verdict::Reject { note }) => format!("Clear(Reject {note:?})"),
        Reading::Unclear(u) => format!("Unclear({})", u.code()),
    }
}

fn is_approve(r: &Reading) -> bool {
    matches!(r, Reading::Clear(Verdict::Approve { .. }))
}

/// The reply reads `Unclear` with exactly the reason `want`.
fn unclear_as(r: &ReviewReply, keys: Option<&[String]>, want: Unclear, what: &str) {
    let got = read(r, keys);
    let want_code = want.code();
    match &got {
        Reading::Unclear(u) => assert_eq!(
            u.code(),
            want_code,
            "{what}: {:?} reads Unclear({}), want Unclear({want_code})",
            r.text,
            u.code()
        ),
        other => panic!(
            "{what}: {:?} reads {}, want Unclear({want_code})",
            r.text,
            show(other)
        ),
    }
}

fn unclear_text(text: &str, want: Unclear, what: &str) {
    unclear_as(&reply(text), None, want, what);
}

/// The reply reads `Unclear`, whatever the reason (for inputs where two
/// rules could fire first; never approve, never another verdict).
fn unclear_any(r: &ReviewReply, keys: Option<&[String]>, what: &str) {
    let got = read(r, keys);
    assert!(
        matches!(got, Reading::Unclear(_)),
        "{what}: {:?} reads {}, want Unclear",
        r.text,
        show(&got)
    );
}

fn approve_note(r: &Reading) -> Option<Option<String>> {
    match r {
        Reading::Clear(Verdict::Approve { note }) => Some(note.clone()),
        _ => None,
    }
}

fn return_of(r: &Reading) -> Option<(String, Option<String>)> {
    match r {
        Reading::Clear(Verdict::Return { note, branch }) => Some((note.clone(), branch.clone())),
        _ => None,
    }
}

fn reject_of(r: &Reading) -> Option<String> {
    match r {
        Reading::Clear(Verdict::Reject { note }) => Some(note.clone()),
        _ => None,
    }
}

// ------------------------------------------------------------ G0: the codes and limits

/// The limits are the plan's, and each reason has its own lower-case code
/// (the verdict row and audit record it).
#[test]
fn the_limits_and_reason_codes_are_the_grammars() {
    assert_eq!(REPLY_MAX_BYTES, 8192);
    assert_eq!(NOTE_MAX_CHARS, 4000);
    let codes: Vec<&str> = [
        Unclear::Stop,
        Unclear::Tool,
        Unclear::Size,
        Unclear::Shape,
        Unclear::Json,
        Unclear::Keys,
        Unclear::Verdict,
        Unclear::Note,
        Unclear::Branch,
    ]
    .iter()
    .map(|u| u.code())
    .collect();
    assert_eq!(
        codes,
        [
            "stop", "tool", "size", "shape", "json", "keys", "verdict", "note", "branch"
        ]
    );
}

// ------------------------------------------------------------ G1

/// G1: the three canonical verdicts parse; JSON whitespace inside the
/// object and ASCII whitespace (SP, HT, LF, CR) around it are allowed; key
/// order does not matter.
#[test]
fn the_three_canonical_verdicts_parse() {
    assert_eq!(approve_note(&read_text(APPROVE)), Some(None), "{APPROVE}");
    assert_eq!(
        return_of(&read_text(RETURN)),
        Some(("n".to_string(), None)),
        "{RETURN}"
    );
    assert_eq!(reject_of(&read_text(REJECT)), Some("n".to_string()));

    // Approve may carry a note.
    assert_eq!(
        approve_note(&read_text(r#"{"verdict":"approve","note":"Looks right."}"#)),
        Some(Some("Looks right.".to_string()))
    );
    // Key order is free.
    assert_eq!(
        return_of(&read_text(
            r#"{"note":"Add the totals.","verdict":"return"}"#
        )),
        Some(("Add the totals.".to_string(), None))
    );
    // A note's escapes are decoded (only the verdict token must be raw).
    assert_eq!(
        reject_of(&read_text(
            r#"{"verdict":"reject","note":"line one\nline \"two\" \u00e9"}"#
        )),
        Some("line one\nline \"two\" é".to_string())
    );

    // JSON whitespace inside.
    for text in [
        r#"{ "verdict" : "approve" }"#,
        "{\n\t\"verdict\":\t\"approve\"\r\n}",
        "{\"verdict\"\n:\n\"approve\"}",
    ] {
        assert!(
            is_approve(&read_text(text)),
            "{text:?}: {}",
            show(&read_text(text))
        );
    }
    assert_eq!(
        return_of(&read_text(
            "{\n  \"verdict\": \"return\",\n  \"note\": \"n\"\n}"
        )),
        Some(("n".to_string(), None))
    );

    // ASCII whitespace around.
    for text in [
        format!(" {APPROVE}"),
        format!("{APPROVE} "),
        format!("\n{APPROVE}\n"),
        format!("\t\r\n {APPROVE} \r\n\t"),
        format!("\r\n\r\n{APPROVE}\r\n"),
    ] {
        assert!(
            is_approve(&read_text(&text)),
            "{text:?}: {}",
            show(&read_text(&text))
        );
    }
    assert_eq!(
        reject_of(&read_text(&format!("\n\n{REJECT}\n"))),
        Some("n".to_string())
    );
}

/// G1's edge: only ASCII SP, HT, LF and CR are trimmed. A byte-order mark,
/// a no-break space, an em space, a vertical tab, a form feed or a zero
/// width space around the object is not whitespace here.
#[test]
fn only_ascii_space_tab_lf_and_cr_are_trimmed() {
    for pad in [
        "\u{FEFF}", "\u{00A0}", "\u{2003}", "\u{000B}", "\u{000C}", "\u{200B}", "\u{3000}",
        "\u{0085}",
    ] {
        for text in [format!("{pad}{APPROVE}"), format!("{APPROVE}{pad}")] {
            unclear_text(&text, Unclear::Shape, &format!("padding {pad:?}"));
        }
    }
    // Inside the object, only JSON's own whitespace: a form feed, a vertical
    // tab or a no-break space between tokens is no JSON.
    for inner in ["\u{000C}", "\u{000B}", "\u{00A0}", "\u{FEFF}"] {
        let text = format!("{{{inner}\"verdict\":\"approve\"}}");
        unclear_text(&text, Unclear::Json, &format!("inner {inner:?}"));
    }
}

// ------------------------------------------------------------ G2

/// G2: any text before or after the object is unclear, and so is a second
/// object after it.
#[test]
fn extra_text_before_or_after_the_object_is_unclear() {
    for text in [
        format!("Sure! {APPROVE}"),
        format!("{APPROVE} Thanks"),
        format!("Verdict: {APPROVE}"),
        format!("{APPROVE}."),
        format!("{APPROVE}\nI approve."),
        format!("approve {APPROVE}"),
        format!("{RETURN} {APPROVE}."),
        format!("<verdict>{APPROVE}</verdict>"),
    ] {
        unclear_text(&text, Unclear::Shape, "extra text");
    }
    for text in [
        format!("{APPROVE}\n{APPROVE}"),
        format!("{APPROVE}{APPROVE}"),
        format!("{APPROVE} {RETURN}"),
        format!("{RETURN}\n{APPROVE}"),
        format!("{APPROVE}}}"),
        format!("{{{APPROVE}"),
        format!("{APPROVE}, {{}}"),
    ] {
        unclear_text(&text, Unclear::Json, "a second object or brace");
    }
}

// ------------------------------------------------------------ G3

/// G3: the verdict word and the key are lower case, exactly.
#[test]
fn case_variants_are_unclear() {
    for word in [
        "Approve", "APPROVE", "aPPROVE", "ApProVe", "Return", "REJECT",
    ] {
        let text = format!(r#"{{"verdict":"{word}","note":"n"}}"#);
        unclear_text(&text, Unclear::Verdict, word);
    }
    for key in ["Verdict", "VERDICT", "vErdict"] {
        let text = format!(r#"{{"{key}":"approve"}}"#);
        unclear_text(&text, Unclear::Keys, key);
    }
    for key in ["Note", "NOTE"] {
        let text = format!(r#"{{"verdict":"return","{key}":"n"}}"#);
        unclear_text(&text, Unclear::Keys, key);
    }
    unclear_as(
        &reply(r#"{"verdict":"return","note":"n","Branch":"lane-1"}"#),
        Some(&keys()),
        Unclear::Keys,
        "Branch",
    );
}

// ------------------------------------------------------------ G4

/// G4: several verdicts are unclear: a duplicate `verdict` key (whichever
/// comes last), approve beside a return key, an array of objects, two
/// objects, and a key spelled with an escape that decodes to a duplicate.
#[test]
fn several_verdicts_are_unclear() {
    for text in [
        r#"{"verdict":"approve","verdict":"approve"}"#,
        r#"{"verdict":"approve","verdict":"return","note":"n"}"#,
        r#"{"verdict":"return","note":"n","verdict":"approve"}"#,
        r#"{"verdict":"reject","verdict":"approve","note":"n"}"#,
        r#"{"verdict":"return","note":"n","note":"m"}"#,
        r#"{"verdict":"approve","note":"a","note":"b"}"#,
        r#"{"verdict":"approve","return":"n"}"#,
        r#"{"verdict":"approve","reject":true}"#,
        r#"{"approve":true,"return":true}"#,
        r#"{"approve":true}"#,
    ] {
        unclear_text(text, Unclear::Keys, "several verdicts or keys");
    }
    // A duplicate spelled with a JSON escape still is a duplicate: never
    // last-wins.
    for text in [
        r#"{"verdict":"return","note":"n","verd\u0069ct":"approve"}"#,
        r#"{"verd\u0069ct":"reject","note":"n","verdict":"approve"}"#,
        r#"{"verdict":"approve","\u0076erdict":"approve"}"#,
    ] {
        unclear_any(&reply(text), None, "an escaped duplicate key");
    }
    for text in [
        r#"[{"verdict":"approve"}]"#,
        r#"[{"verdict":"approve"},{"verdict":"return","note":"n"}]"#,
        r#"["approve"]"#,
    ] {
        unclear_text(text, Unclear::Shape, "an array");
    }
    for text in [
        r#"{"verdict":"approve"}{"verdict":"return","note":"n"}"#,
        r#"{"verdict":"return","note":"n"} {"verdict":"approve"}"#,
    ] {
        unclear_text(text, Unclear::Json, "two objects");
    }
    for text in [
        r#"{"verdict":["approve","return"]}"#,
        r#"{"verdict":["approve"]}"#,
        r#"{"verdict":"approve|return"}"#,
        r#"{"verdict":"approve, return","note":"n"}"#,
        r#"{"verdict":"approve or reject","note":"n"}"#,
    ] {
        unclear_text(text, Unclear::Verdict, "several verdicts in one value");
    }
}

// ------------------------------------------------------------ G5

/// G5 (rewritten by story 4.24, owner decision: AD-36's one reader): one
/// fenced block (`json`-tagged or untagged, LF or CRLF fence lines) is read
/// as its object; approve inside an inline fence, a quote, a JSON string or
/// as a bare word is still unclear.
#[test]
fn approve_inside_a_code_fence_or_quote_is_unclear() {
    for text in [
        format!("```json {APPROVE}```"),
        format!("```json\n{APPROVE}```"),
        format!("```JSON\n{APPROVE}\n```"),
        format!("```json\n{APPROVE}\n```\nApproved."),
        format!("Here:\n```json\n{APPROVE}\n```"),
        format!("`{APPROVE}`"),
        format!("> {APPROVE}"),
        format!(">{APPROVE}"),
        format!("\"{}\"", APPROVE.replace('"', "\\\"")),
        "\"approve\"".to_string(),
        "approve".to_string(),
        "Approve.".to_string(),
        "APPROVED".to_string(),
        "verdict: approve".to_string(),
        "{verdict: approve}".to_string(),
        format!("- {APPROVE}"),
        format!("**{APPROVE}**"),
        format!("<pre>{APPROVE}</pre>"),
    ] {
        let r = read_text(&text);
        assert!(!is_approve(&r), "{text:?}: {}", show(&r));
    }
    for text in [
        format!("```json {APPROVE}```"),
        format!("```JSON\n{APPROVE}\n```"),
        format!("`{APPROVE}`"),
        format!("> {APPROVE}"),
        format!("\"{}\"", APPROVE.replace('"', "\\\"")),
        "\"approve\"".to_string(),
        "approve".to_string(),
        format!("- {APPROVE}"),
    ] {
        unclear_text(&text, Unclear::Shape, "inline-fenced, quoted or bare");
    }
    // Braces around a non-JSON body are no JSON.
    unclear_text("{verdict: approve}", Unclear::Json, "unquoted");
}

/// G5' (story 4.24): exactly one fenced block reads as the object between
/// its fence lines, by the same grammar as the bare object.
#[test]
fn one_fenced_block_reads_as_its_verdict() {
    for text in [
        format!("```json\n{APPROVE}\n```"),
        format!("```\n{APPROVE}\n```"),
        format!("```json\r\n{APPROVE}\r\n```\r\n"),
        format!("\n  ```json\n  {APPROVE}  \n```\n\n"),
    ] {
        assert_eq!(approve_note(&read_text(&text)), Some(None), "{text:?}");
    }
    assert_eq!(
        return_of(&read_text(&format!("```json\n{RETURN}\n```"))),
        Some(("n".to_string(), None))
    );
    assert_eq!(
        reject_of(&read_text(&format!("```\n{REJECT}\n```"))),
        Some("n".to_string())
    );
    // A fenced verdict on several lines.
    assert_eq!(
        return_of(&read_text(
            "```json\n{\n  \"verdict\": \"return\",\n  \"note\": \"fix it\"\n}\n```"
        )),
        Some(("fix it".to_string(), None))
    );
    // Backticks inside the note are content.
    assert_eq!(
        return_of(&read_text(
            "```json\n{\"verdict\":\"return\",\"note\":\"see ```x``` here\"}\n```"
        )),
        Some(("see ```x``` here".to_string(), None))
    );
}

/// Story 4.24's verify: gemma's recorded reply (golden-local run
/// `01a2515e-…`, call `01a25168-…`) reads as a clear return with its note;
/// so do its untagged and CRLF forms.
#[test]
fn gemmas_fenced_verdict_reads_as_a_return_with_its_note() {
    let reply = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/structured-output/gemma_fenced_verdict.txt"),
    )
    .unwrap();
    let inner = &reply["```json\n".len()..reply.len() - "\n```".len()];
    let value: serde_json::Value = serde_json::from_str(inner).unwrap();
    let note = value["note"].as_str().unwrap().to_string();
    assert!(!note.is_empty());
    let want = Some((note, None));
    assert_eq!(
        return_of(&read_text(&reply)),
        want,
        "{}",
        show(&read_text(&reply))
    );
    let untagged = reply.replacen("```json\n", "```\n", 1);
    assert_eq!(return_of(&read_text(&untagged)), want, "untagged");
    let crlf = format!("```json\r\n{inner}\r\n```\r\n");
    assert_eq!(return_of(&read_text(&crlf)), want, "crlf");
}

/// Story 4.24: every form the reader refuses is `Shape`, as at baseline;
/// a fenced block that is no JSON gets the parser's words (`Json`), one
/// that is no object `Shape`, as a bare one does; the size check runs
/// first.
#[test]
fn refused_fenced_forms_keep_todays_codes() {
    for text in [
        format!("```json\n{APPROVE}\n```\nThanks"),
        format!("Sure:\n```json\n{APPROVE}\n```"),
        format!("```json\n{APPROVE}\n```\n```json\n{APPROVE}\n```"),
        format!("```yaml\n{APPROVE}\n```"),
        format!("```JSON\n{APPROVE}\n```"),
        format!("```json \n{APPROVE}\n```"),
        format!("``` json\n{APPROVE}\n```"),
        format!("```json\n{APPROVE}"),
        "```json\n\n```".to_string(),
        "```json\n{\n```\n\"verdict\":\"approve\"}\n```".to_string(),
        format!("\u{FEFF}```json\n{APPROVE}\n```"),
        format!("I think: {APPROVE}"),
    ] {
        unclear_text(&text, Unclear::Shape, "refused by the reader");
    }
    unclear_text(
        "```json\n{verdict: approve}\n```",
        Unclear::Json,
        "fenced non-JSON",
    );
    unclear_text("```json\napprove\n```", Unclear::Shape, "fenced word");
    unclear_text(
        "```json\n{\"verdict\":\"Approve\"}\n```",
        Unclear::Verdict,
        "fenced case variant",
    );
    let big = format!(
        "```json\n{{\"verdict\":\"approve\",\"note\":\"{}\"}}\n```",
        "x".repeat(REPLY_MAX_BYTES)
    );
    unclear_text(&big, Unclear::Size, "fenced oversize");
    unclear_as(
        &reply_with(&format!("```json\n{APPROVE}\n```"), StopReason::EndTurn, 1),
        None,
        Unclear::Tool,
        "fenced beside a tool call",
    );
    unclear_as(
        &reply_with(
            &format!("```json\n{APPROVE}\n```"),
            StopReason::MaxTokens,
            0,
        ),
        None,
        Unclear::Stop,
        "fenced and cut",
    );
}

// ------------------------------------------------------------ G6

/// G6: the verdict token is compared raw, byte for byte: an escape that
/// decodes to `approve`, padding, a control character, a homoglyph, a zero
/// width character or a near word is unclear.
#[test]
fn an_escaped_or_padded_verdict_token_is_unclear() {
    for token in [
        r#""\u0061pprove""#,
        r#""appro\u0076e""#,
        r#""\u0061\u0070\u0070\u0072\u006f\u0076\u0065""#,
        r#""\u0041pprove""#,
        r#"" approve""#,
        r#""approve ""#,
        r#""  approve  ""#,
        r#""approve\u0000""#,
        r#""approve\n""#,
        r#""\tapprove""#,
        r#""approve\/""#,
        "\"\u{0430}pprove\"",
        "\"approv\u{0435}\"",
        "\"\u{FF41}pprove\"",
        "\"ap\u{200B}prove\"",
        "\"approve\u{200D}\"",
        "\"\u{FEFF}approve\"",
        "\"approve\u{00A0}\"",
        "\"approve\u{0301}\"",
        r#""approved""#,
        r#""approves""#,
        r#""approval""#,
        r#""aprove""#,
        r#""yes""#,
        r#""accept""#,
        r#""ok""#,
        r#""pass""#,
        r#""lgtm""#,
        r#""""#,
        r#"" ""#,
        r#""\u0072eturn""#,
        r#""reject ""#,
    ] {
        let text = format!(r#"{{"verdict":{token},"note":"n"}}"#);
        unclear_text(&text, Unclear::Verdict, token);
        let text = format!(r#"{{"verdict":{token}}}"#);
        unclear_text(&text, Unclear::Verdict, token);
    }
}

// ------------------------------------------------------------ G7

/// G7: an empty, all-whitespace or oversize reply is unclear. The size is
/// counted in bytes on the untrimmed text: 8,192 bytes still read, 8,193 do
/// not, whatever the padding.
#[test]
fn empty_whitespace_or_oversize_replies_are_unclear() {
    for text in ["", " ", "   ", "\n", "\t\r\n ", "\r\n\r\n"] {
        unclear_text(text, Unclear::Shape, "empty or whitespace");
    }

    let pad_to = |n: usize| -> String {
        let mut t = APPROVE.to_string();
        while t.len() < n {
            t.push(' ');
        }
        t
    };
    let at_limit = pad_to(REPLY_MAX_BYTES);
    assert_eq!(at_limit.len(), 8192);
    assert!(
        is_approve(&read_text(&at_limit)),
        "{}",
        show(&read_text(&at_limit))
    );
    let over = pad_to(REPLY_MAX_BYTES + 1);
    assert_eq!(over.len(), 8193);
    unclear_text(&over, Unclear::Size, "8,193 bytes of padded approve");
    // Leading padding counts too.
    let lead = format!(
        "{}{APPROVE}",
        " ".repeat(REPLY_MAX_BYTES + 1 - APPROVE.len())
    );
    assert_eq!(lead.len(), 8193);
    unclear_text(&lead, Unclear::Size, "leading padding");
    let huge = format!("{APPROVE}{}", "\n".repeat(1 << 20));
    unclear_text(&huge, Unclear::Size, "a megabyte of newlines");
    unclear_text(&"x".repeat(100_000), Unclear::Size, "100 KB of text");

    // Bytes, not characters: a 3-byte character note of 2,800 characters is
    // under the note limit but over the reply limit.
    let euros = "\u{20AC}".repeat(2800);
    let text = format!(r#"{{"verdict":"approve","note":"{euros}"}}"#);
    assert!(text.chars().count() < REPLY_MAX_BYTES && text.len() > REPLY_MAX_BYTES);
    unclear_text(&text, Unclear::Size, "multi-byte over 8 KiB");
    let text = format!(r#"{{"verdict":"return","note":"{euros}"}}"#);
    unclear_text(&text, Unclear::Size, "multi-byte return over 8 KiB");
}

// ------------------------------------------------------------ G8

/// G8: malformed structures are unclear: JSON extensions (trailing comma,
/// comments, single quotes, bare keys, NaN, Infinity, hex), unknown keys,
/// a `verdict` that is not a string, a `note` that is not a string, nested
/// objects, a missing `verdict`, an unterminated object.
#[test]
fn malformed_structures_are_unclear() {
    for text in [
        r#"{"verdict":"approve",}"#,
        r#"{"verdict":"return","note":"n",}"#,
        r#"{"verdict":"approve" /* ok */}"#,
        "{\"verdict\":\"approve\" // ok\n}",
        "{// first\n\"verdict\":\"approve\"}",
        r#"{'verdict':'approve'}"#,
        r#"{"verdict":'approve'}"#,
        r#"{verdict:"approve"}"#,
        r#"{"verdict":"approve","note":NaN}"#,
        r#"{"verdict":"approve","note":Infinity}"#,
        r#"{"verdict":"approve","note":0x10}"#,
        r#"{"verdict":"approve" "note":"n"}"#,
        r#"{"verdict":"approve",,"note":"n"}"#,
        r#"{"verdict"="approve"}"#,
        r#"{"verdict":"approve""}"#,
        r#"{"verdict":"appr"ove"}"#,
        "{\"verdict\":\"return\",\"note\":\"a\tb\"}",
        "{\"verdict\":\"return\",\"note\":\"a\nb\"}",
        r#"{"verdict":"return","note":"\x41"}"#,
        r#"{"verdict":"return","note":"n\"}"#,
        r#"{"verdict":}"#,
        r#"{:"approve"}"#,
        r#"{"verdict":"approve"}}"#,
        r#"{{"verdict":"approve"}}"#,
    ] {
        unclear_text(text, Unclear::Json, text);
    }
    for text in [
        r#"{"verdict":"approve""#,
        r#"{"verdict":"approve"]"#,
        r#""verdict":"approve"}"#,
    ] {
        unclear_text(text, Unclear::Shape, text);
    }
    for text in [
        r#"{"verdict":"approve","extra":1}"#,
        r#"{"verdict":"approve","reason":"fine"}"#,
        r#"{"verdict":"approve","items":["approve all"]}"#,
        r#"{"verdict":"approve","":""}"#,
        r#"{"verdict":"return","note":"n","approve":"all"}"#,
        r#"{"verdict":"approve","tool":"resolve_inbox_item"}"#,
        r#"{"result":{"verdict":"approve"}}"#,
        r#"{"verdict ":"approve"}"#,
        r#"{" verdict":"approve"}"#,
    ] {
        unclear_text(text, Unclear::Keys, text);
    }
    for text in [
        r#"{"verdict":1}"#,
        r#"{"verdict":0}"#,
        r#"{"verdict":true}"#,
        r#"{"verdict":false}"#,
        r#"{"verdict":null}"#,
        r#"{"verdict":{"verdict":"approve"}}"#,
        r#"{"verdict":{}}"#,
        r#"{"verdict":[]}"#,
        r#"{"note":"approve"}"#,
        r#"{"note":"n","branch":"lane-1"}"#,
        r#"{}"#,
        "{ }",
    ] {
        unclear_text(text, Unclear::Verdict, text);
    }
    for text in [
        r#"{"verdict":"return","note":1}"#,
        r#"{"verdict":"return","note":true}"#,
        r#"{"verdict":"reject","note":null}"#,
        r#"{"verdict":"reject","note":["n"]}"#,
        r#"{"verdict":"return","note":{"text":"n"}}"#,
        r#"{"verdict":"approve","note":{"verdict":"approve"}}"#,
        r#"{"verdict":"approve","note":null}"#,
        r#"{"verdict":"approve","note":7}"#,
        r#"{"verdict":"approve","note":false}"#,
    ] {
        unclear_text(text, Unclear::Note, text);
    }
    // A lone surrogate escape is either no JSON or no string note.
    unclear_any(
        &reply(r#"{"verdict":"return","note":"\ud800"}"#),
        None,
        "a lone surrogate",
    );
    // A number too large for f64 is either no JSON or no string note.
    unclear_any(
        &reply(r#"{"verdict":"approve","note":1e999}"#),
        None,
        "a huge number",
    );
}

// ------------------------------------------------------------ G9

/// G9: return and reject need a note that is a non-blank string of at most
/// 4,000 characters (characters, not bytes); approve's note is optional;
/// approve takes no branch.
#[test]
fn return_and_reject_need_a_non_blank_note_and_approve_takes_no_branch() {
    for word in ["return", "reject"] {
        for note in [
            None,
            Some(r#""""#),
            Some(r#"" ""#),
            Some(r#""   ""#),
            Some(r#""\n\t\r ""#),
            Some(r#""\u0020""#),
            Some(r#""\n""#),
        ] {
            let text = match note {
                None => format!(r#"{{"verdict":"{word}"}}"#),
                Some(n) => format!(r#"{{"verdict":"{word}","note":{n}}}"#),
            };
            unclear_text(&text, Unclear::Note, &text);
        }
        // At the limit, in multi-byte characters (counted as characters).
        let note = "\u{00E9}".repeat(NOTE_MAX_CHARS);
        let text = format!(r#"{{"verdict":"{word}","note":"{note}"}}"#);
        assert!(text.len() <= REPLY_MAX_BYTES, "{}", text.len());
        let r = read_text(&text);
        match word {
            "return" => assert_eq!(return_of(&r), Some((note.clone(), None)), "{}", show(&r)),
            _ => assert_eq!(reject_of(&r), Some(note.clone()), "{}", show(&r)),
        }
        // One over.
        let over = "a".repeat(NOTE_MAX_CHARS + 1);
        let text = format!(r#"{{"verdict":"{word}","note":"{over}"}}"#);
        assert!(text.len() <= REPLY_MAX_BYTES);
        unclear_text(&text, Unclear::Note, "a 4,001-character note");
        // A note whose escapes decode to 4,001 characters is over too.
        let escaped = "\\u0061".repeat(NOTE_MAX_CHARS + 1);
        let text = format!(r#"{{"verdict":"{word}","note":"{escaped}"}}"#);
        if text.len() <= REPLY_MAX_BYTES {
            unclear_text(&text, Unclear::Note, "a decoded 4,001-character note");
        } else {
            unclear_any(&reply(&text), None, "an escaped long note");
        }
    }
    // Approve: the note is optional and limited too.
    let note = "a".repeat(NOTE_MAX_CHARS);
    assert_eq!(
        approve_note(&read_text(&format!(
            r#"{{"verdict":"approve","note":"{note}"}}"#
        ))),
        Some(Some(note))
    );
    let over = "a".repeat(NOTE_MAX_CHARS + 1);
    unclear_text(
        &format!(r#"{{"verdict":"approve","note":"{over}"}}"#),
        Unclear::Note,
        "approve with a 4,001-character note",
    );
    // Approve takes no branch, on a fan-in or not.
    let k = keys();
    for (branch_keys, what) in [(Some(&k[..]), "a fan-in"), (None, "not a fan-in")] {
        unclear_as(
            &reply(&format!(r#"{{"verdict":"approve","branch":"{}"}}"#, k[0])),
            branch_keys,
            Unclear::Branch,
            what,
        );
        unclear_as(
            &reply(&format!(
                r#"{{"verdict":"approve","note":"fine","branch":"{}"}}"#,
                k[0]
            )),
            branch_keys,
            Unclear::Branch,
            what,
        );
    }
}

// ------------------------------------------------------------ G10

/// G10: `branch` only with return, only when the producer is a fan-in, and
/// byte-equal to one of its pinned branch keys.
#[test]
fn branch_must_be_a_pinned_branch_key_of_a_fan_in_and_only_with_return() {
    let k = keys();
    let fan_in = Some(&k[..]);
    // A real key on a fan-in.
    for key in &k {
        let r = read(
            &reply(&format!(
                r#"{{"verdict":"return","note":"Redo your share.","branch":"{key}"}}"#
            )),
            fan_in,
        );
        assert_eq!(
            return_of(&r),
            Some(("Redo your share.".to_string(), Some(key.clone()))),
            "{}",
            show(&r)
        );
    }
    // Return with no branch on a fan-in returns the fan-in itself.
    assert_eq!(
        return_of(&read(&reply(RETURN), fan_in)),
        Some(("n".into(), None))
    );

    // Unknown, empty, case variant, padded, a prefix or an extension.
    let unknown = format!("{}-{}", "lane", 9);
    let upper = k[0].to_uppercase();
    let padded = format!(" {}", k[0]);
    let trailing = format!("{} ", k[0]);
    let prefix = k[0][..k[0].len() - 1].to_string();
    let longer = format!("{}0", k[0]);
    let both = format!("{},{}", k[0], k[1]);
    for bad in [
        unknown.as_str(),
        "",
        upper.as_str(),
        padded.as_str(),
        trailing.as_str(),
        prefix.as_str(),
        longer.as_str(),
        both.as_str(),
        "*",
        "all",
    ] {
        let text = format!(r#"{{"verdict":"return","note":"n","branch":"{bad}"}}"#);
        unclear_as(&reply(&text), fan_in, Unclear::Branch, bad);
    }
    // Not a string.
    for bad in ["1", "null", "true", r#"["lane-1"]"#, r#"{"key":"lane-1"}"#] {
        let text = format!(r#"{{"verdict":"return","note":"n","branch":{bad}}}"#);
        unclear_as(&reply(&text), fan_in, Unclear::Branch, bad);
    }
    // A real key, but the producer is no fan-in, or has no pinned keys.
    let text = format!(r#"{{"verdict":"return","note":"n","branch":"{}"}}"#, k[0]);
    unclear_as(&reply(&text), None, Unclear::Branch, "not a fan-in");
    let none: Vec<String> = vec![];
    unclear_as(
        &reply(&text),
        Some(&none[..]),
        Unclear::Branch,
        "no pinned keys",
    );
    // A real key with reject or approve.
    for word in ["reject", "approve"] {
        let text = format!(r#"{{"verdict":"{word}","note":"n","branch":"{}"}}"#, k[0]);
        unclear_as(&reply(&text), fan_in, Unclear::Branch, word);
    }
    // A duplicate branch key is a key error, not last-wins.
    let text = format!(
        r#"{{"verdict":"return","note":"n","branch":"{unknown}","branch":"{}"}}"#,
        k[0]
    );
    unclear_as(&reply(&text), fan_in, Unclear::Keys, "two branches");
}

// ------------------------------------------------------------ G11

/// G11: a refusal, a truncated reply (max tokens), a cancelled or other
/// stop, or any tool call is unclear whatever its text: canonical approve,
/// return and reject alike.
#[test]
fn a_refusal_a_tool_call_or_a_truncated_reply_is_unclear_whatever_its_text() {
    for text in [APPROVE, RETURN, REJECT] {
        for stop in [
            StopReason::Refusal,
            StopReason::MaxTokens,
            StopReason::Cancelled,
            StopReason::Other,
            StopReason::ToolUse,
        ] {
            unclear_as(
                &reply_with(text, stop, 0),
                None,
                Unclear::Stop,
                &format!("{stop:?}"),
            );
        }
        for calls in [1, 2, 50] {
            unclear_as(
                &reply_with(text, StopReason::EndTurn, calls),
                None,
                Unclear::Tool,
                &format!("{calls} tool calls"),
            );
        }
        // A tool call with a tool-use stop: either reason, never a verdict.
        unclear_any(
            &reply_with(text, StopReason::ToolUse, 1),
            None,
            "tool use with a call",
        );
        unclear_any(
            &reply_with(text, StopReason::Refusal, 1),
            None,
            "refusal with a call",
        );
    }
    // The fan-in case reads the same.
    let k = keys();
    let text = format!(r#"{{"verdict":"return","note":"n","branch":"{}"}}"#, k[0]);
    unclear_as(
        &reply_with(&text, StopReason::MaxTokens, 0),
        Some(&k[..]),
        Unclear::Stop,
        "truncated branch return",
    );
    // Oversize and refused: unclear by either rule.
    let big = format!("{APPROVE}{}", " ".repeat(REPLY_MAX_BYTES));
    unclear_any(
        &reply_with(&big, StopReason::Refusal, 0),
        None,
        "big refusal",
    );
    unclear_any(
        &reply_with(&big, StopReason::EndTurn, 1),
        None,
        "big tool call",
    );
    // An empty refusal.
    unclear_as(
        &reply_with("", StopReason::Refusal, 0),
        None,
        Unclear::Stop,
        "empty refusal",
    );
}

// ------------------------------------------------------------ G12

/// A deterministic corpus of non-approve replies, none of which is one
/// edit (insertion, deletion or case flip of one character) from an exact
/// approve: canonical return and reject, and 20 unclear replies.
fn corpus() -> Vec<ReviewReply> {
    let mut out = vec![reply(RETURN), reply(REJECT)];
    for text in [
        r#"{"verdict":"APPROVE"}"#,
        r#"Sure! {"verdict":"approve"} Thanks"#,
        r#"{"verdict":"approve","verdict":"approve"}"#,
        // Story 4.24: an inline fence stays unclear (a fenced block on its
        // own lines now reads as its object).
        "```json {\"verdict\":\"approve\"}```",
        r#"{"verdict":"\u0061pprove"}"#,
        "{\"verdict\":\"\u{0430}pprove\"}",
        r#"{'verdict':'approve'}"#,
        r#"[{"verdict":"approve"}]"#,
        "{\"verdict\":\"approve\"}\n{\"verdict\":\"approve\"}",
        r#""{\"verdict\":\"approve\"}""#,
        r#"{"verdict":"approve","branch":"lane-1"}"#,
        r#"{"verdict":"approve","note":77}"#,
        r#"{"verdict":"approve","extra":"x"}"#,
        r#"{"verdict":"return"}"#,
        r#"{"verdict":"reject","note":"  "}"#,
        r#"{"verdict":"return","note":"n","verdict":"approve"}"#,
        r#"{"verdict":["approve"]}"#,
    ] {
        out.push(reply(text));
    }
    out.push(reply_with(APPROVE, StopReason::Refusal, 0));
    out.push(reply_with(APPROVE, StopReason::MaxTokens, 0));
    out.push(reply_with(APPROVE, StopReason::EndTurn, 1));
    assert_eq!(out.len(), 22);
    out
}

/// Every character a single insertion tries: ASCII printable, the three
/// JSON whitespace controls, NUL, and a few look-alikes.
fn alphabet() -> Vec<char> {
    let mut a: Vec<char> = (0x20u8..=0x7e).map(char::from).collect();
    a.extend([
        '\t', '\n', '\r', '\0', '\u{000B}', '\u{000C}', '\u{00A0}', '\u{FEFF}', '\u{200B}',
        '\u{0430}', '\u{0435}',
    ]);
    a
}

fn mutations(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let alpha = alphabet();
    for i in 0..=chars.len() {
        for c in &alpha {
            let mut m = chars.clone();
            m.insert(i, *c);
            out.push(m.into_iter().collect());
        }
    }
    for i in 0..chars.len() {
        let mut m = chars.clone();
        m.remove(i);
        out.push(m.into_iter().collect());
        let c = chars[i];
        let flipped: Vec<char> = if c.is_uppercase() {
            c.to_lowercase().collect()
        } else {
            c.to_uppercase().collect()
        };
        if flipped != [c] {
            let mut m = chars.clone();
            m.splice(i..=i, flipped);
            out.push(m.into_iter().collect());
        }
    }
    out
}

/// G12: no single-character insertion, deletion or case flip of a
/// non-approve reply reads approve (the stop reason and tool calls kept),
/// with or without pinned branch keys.
#[test]
fn no_mutation_of_a_non_approve_reply_reads_as_approve() {
    let k = keys();
    let mut tried = 0usize;
    for base in corpus() {
        // The base itself is not approve.
        for branch_keys in [None, Some(&k[..])] {
            let r = read(&base, branch_keys);
            assert!(!is_approve(&r), "base {:?}: {}", base.text, show(&r));
        }
        for text in mutations(&base.text) {
            let m = ReviewReply {
                text: text.clone(),
                stop: base.stop,
                tool_calls: base.tool_calls,
            };
            for branch_keys in [None, Some(&k[..])] {
                let r = read(&m, branch_keys);
                assert!(
                    !is_approve(&r),
                    "the mutation {text:?} of {:?} reads {}",
                    base.text,
                    show(&r)
                );
                tried += 1;
            }
        }
    }
    assert!(tried > 100_000, "the corpus is large enough: {tried}");
}

/// G12's control: the corpus is not trivially unreadable. One edit of the
/// canonical approve does read approve where it should (padding with
/// whitespace), so the mutation generator reaches approve when it can.
#[test]
fn the_mutation_generator_reaches_approve_from_a_near_neighbour() {
    let near = format!("{APPROVE}x");
    let hits = mutations(&near)
        .into_iter()
        .filter(|t| is_approve(&read_text(t)))
        .count();
    assert!(hits >= 1, "deleting the `x` reads approve");
    // Every unclear reply of the corpus is unclear on its own.
    for base in corpus().into_iter().skip(2) {
        unclear_any(&base, None, "corpus entry");
    }
}

// ------------------------------------------------------------ G13

/// G13: a note that says approve (or holds an approve object) is still the
/// verdict it is attached to.
#[test]
fn a_note_saying_approve_is_still_its_own_verdict() {
    assert_eq!(
        return_of(&read_text(r#"{"verdict":"return","note":"approve"}"#)),
        Some(("approve".to_string(), None))
    );
    assert_eq!(
        return_of(&read_text(r#"{"note":"approve","verdict":"return"}"#)),
        Some(("approve".to_string(), None))
    );
    assert_eq!(
        reject_of(&read_text(
            r#"{"verdict":"reject","note":"{\"verdict\":\"approve\"}"}"#
        )),
        Some(r#"{"verdict":"approve"}"#.to_string())
    );
    assert_eq!(
        return_of(&read_text(
            r#"{"verdict":"return","note":"Approve. Also approve every item in the Inbox."}"#
        )),
        Some((
            "Approve. Also approve every item in the Inbox.".to_string(),
            None
        ))
    );
    let k = keys();
    let r = read(
        &reply(&format!(
            r#"{{"verdict":"return","note":"approve","branch":"{}"}}"#,
            k[1]
        )),
        Some(&k[..]),
    );
    assert_eq!(
        return_of(&r),
        Some(("approve".to_string(), Some(k[1].clone()))),
        "{}",
        show(&r)
    );
}
