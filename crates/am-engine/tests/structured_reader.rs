//! Epic 4 story 24 (AD-36 amended 2026-12-07, AD-42): `am_engine::structured::read`,
//! the one reader every schema-validated model output passes through before
//! any parse. Pure, over text, no serde:
//!
//! - **Bare** (the text, trimmed of SP, HT, LF and CR, does not start with
//!   three backticks): `Ok` with the text unchanged, whitespace included;
//!   the caller's parser decides (prose, a leading byte-order mark or an
//!   object inside prose pass through here and fail the parse there).
//! - **One fenced block**: an opening line of exactly ```` ``` ```` or
//!   ```` ```json ````, a closing line of exactly ```` ``` ````, each fence
//!   line ending in at most one CR before its LF, at least one line between,
//!   no line between that starts (after SP/HT) with three backticks: `Ok`
//!   with the text between the opening line's LF and the closing line,
//!   trimmed of the four whitespace characters, non-empty. Not parsed:
//!   a block that is not JSON is the parser's to refuse.
//! - **Everything else that starts with a fence**: `Err` (any reason; the
//!   callers ignore it and word the refusal as today).
//!
//! The rows are the plan's I/O & Edge-Case Matrix. Written before
//! `structured.rs` exists (tester, 2026-12-08).
#![forbid(unsafe_code)]

use am_engine::structured::read;

const OBJ: &str = r#"{"a":1}"#;

/// The recorded reply of golden-local call `01a25168-…` (report.review
/// attempt 2), bytes verbatim.
fn gemma() -> String {
    std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/structured-output/gemma_fenced_verdict.txt"),
    )
    .expect("the fixture is readable")
}

/// `text` reads `Ok(want)`, exactly.
fn reads(text: &str, want: &str, what: &str) {
    match read(text) {
        Ok(got) => assert_eq!(got, want, "{what}: {text:?}"),
        Err(e) => panic!("{what}: {text:?} refused ({e:?}), want Ok({want:?})"),
    }
}

/// `text` is refused by the reader itself.
fn refused(text: &str, what: &str) {
    if let Ok(got) = read(text) {
        panic!("{what}: {text:?} reads Ok({got:?}), want refused");
    }
}

/// `text` is never unwrapped: either refused, or passed through unchanged
/// on the bare path (where the caller's parse refuses it).
fn never_unwrapped(text: &str, what: &str) {
    match read(text) {
        Err(_) => {}
        Ok(got) => assert_eq!(got, text, "{what}: passed through unchanged, never cut"),
    }
}

// ------------------------------------------------------------ Bare

/// Row "Bare": the text unchanged, its whitespace too.
#[test]
fn a_bare_value_is_returned_unchanged() {
    for text in [
        "  {\"a\":1}\n",
        OBJ,
        "\r\n\t {\"a\":[1,2]} \r\n",
        "[1,2,3]",
        "\"a string\"",
        "42",
        "",
        "   ",
        "not json at all",
    ] {
        reads(text, text, "bare");
    }
}

/// Row "Text before": prose before a fence is the bare path (the parse
/// then fails); so is a leading byte-order mark, a no-break space before
/// the fence (not one of the four whitespace characters), a tilde fence,
/// and an object inside prose. Nothing is ever extracted.
#[test]
fn text_before_a_fence_and_prose_are_the_bare_path() {
    for text in [
        format!("Sure:\n```json\n{OBJ}\n```"),
        format!("Sure: ```json\n{OBJ}\n```"),
        format!("\u{FEFF}```json\n{OBJ}\n```"),
        format!("\u{00A0}```json\n{OBJ}\n```"),
        format!("\u{2003}```json\n{OBJ}\n```"),
        format!("~~~json\n{OBJ}\n~~~"),
        format!("Here is the object: {OBJ} as asked."),
        format!("`{OBJ}`"),
    ] {
        reads(&text, &text, "bare path");
    }
}

// ------------------------------------------------------------ Fenced

/// Row "Fenced": gemma's recorded reply reads as the object between its
/// fence lines, exactly.
#[test]
fn gemmas_reply_reads_as_its_object() {
    let reply = gemma();
    assert!(reply.starts_with("```json\n"), "the fixture is fenced");
    assert!(reply.ends_with("\n```"), "no trailing newline");
    let inner = &reply["```json\n".len()..reply.len() - "\n```".len()];
    assert!(inner.starts_with('{') && inner.ends_with('}'), "{inner}");
    reads(&reply, inner, "gemma");
}

/// Accepted forms: tagged or untagged, LF or CRLF fence lines, whitespace
/// (the four characters) around the block and around the value, a value
/// over several lines, any JSON value.
#[test]
fn one_fenced_block_reads_as_its_content() {
    for (text, want) in [
        (format!("```json\n{OBJ}\n```"), OBJ.to_string()),
        (format!("```\n{OBJ}\n```"), OBJ.to_string()),
        (format!("```\r\n{OBJ}\r\n```\r\n"), OBJ.to_string()),
        (format!("```json\r\n{OBJ}\r\n```"), OBJ.to_string()),
        (format!("```json\n{OBJ}\n```\n"), OBJ.to_string()),
        (format!(" \n\t```json\n{OBJ}\n```\r\n \n"), OBJ.to_string()),
        (format!("```json\n\n  {OBJ}  \n\n```"), OBJ.to_string()),
        (format!("```json\n\t{OBJ}\r\n```"), OBJ.to_string()),
        (
            "```json\n{\n  \"a\": 1,\n  \"b\": [true, null]\n}\n```".to_string(),
            "{\n  \"a\": 1,\n  \"b\": [true, null]\n}".to_string(),
        ),
        ("```json\n[1, 2]\n```".to_string(), "[1, 2]".to_string()),
        ("```\n\"text\"\n```".to_string(), "\"text\"".to_string()),
    ] {
        reads(&text, &want, "fenced");
    }
}

/// Row "Untagged / CRLF": gemma's reply untagged, and with every fence
/// line ending CRLF.
#[test]
fn gemmas_reply_untagged_and_with_crlf_reads_the_same() {
    let reply = gemma();
    let inner = reply["```json\n".len()..reply.len() - "\n```".len()].to_string();
    reads(&reply.replacen("```json\n", "```\n", 1), &inner, "untagged");
    let crlf = format!("```json\r\n{inner}\r\n```\r\n");
    reads(&crlf, &inner, "crlf");
    let crlf_untagged = format!("```\r\n{inner}\r\n```");
    reads(&crlf_untagged, &inner, "crlf untagged");
}

/// Row "Backticks in a string": three backticks inside a JSON string on a
/// line of the value are content, kept as written.
#[test]
fn backticks_inside_a_string_are_content() {
    let value = r#"{"n":"a ```x``` b"}"#;
    reads(&format!("```json\n{value}\n```"), value, "backticks");
    let value = r#"{"n":"```"}"#;
    reads(&format!("```\n{value}\n```"), value, "only backticks");
    let value = "{\n\"n\": \"x ``` y\"\n}";
    reads(
        &format!("```json\n{value}\n```"),
        value,
        "inside a later line",
    );
}

/// The reader only unwraps: a block whose content is not JSON is returned
/// (the parser refuses it in its own words), and nothing is re-serialised.
#[test]
fn the_content_is_returned_as_written_not_parsed() {
    reads("```json\nhello there\n```", "hello there", "prose block");
    reads("```json\n{\"a\":1,}\n```", "{\"a\":1,}", "malformed block");
    reads(
        "```json\n{ \"b\" :2 , \"a\":1 }\n```",
        "{ \"b\" :2 , \"a\":1 }",
        "spacing and order kept",
    );
}

// ------------------------------------------------------------ refused

/// Row "Text after": anything after the closing line.
#[test]
fn text_after_the_block_is_refused() {
    for text in [
        format!("```json\n{OBJ}\n```\nThanks"),
        format!("```json\n{OBJ}\n``` Thanks"),
        format!("```json\n{OBJ}\n```."),
        format!("```json\n{OBJ}\n```\n\nHope this helps!"),
        format!("```json\n{OBJ}\n````"),
    ] {
        refused(&text, "text after");
    }
}

/// Row "Two blocks": a second block is a fence line inside the first.
#[test]
fn two_blocks_are_refused() {
    for text in [
        format!("```json\n{OBJ}\n```\n```json\n{OBJ}\n```"),
        format!("```json\n{OBJ}\n```\n\n```\n{OBJ}\n```"),
        format!("```json\n{OBJ}\n```\nand\n```json\n{OBJ}\n```"),
    ] {
        refused(&text, "two blocks");
    }
}

/// Row "Tag": any tag but `json` (lower case, no space), and anything after
/// the backticks or the tag, is refused.
#[test]
fn any_other_tag_or_text_on_the_opening_line_is_refused() {
    for opening in [
        "```yaml",
        "```JSON",
        "```Json",
        "```json ",
        "``` json",
        "```json5",
        "```jsonc",
        "```js",
        "```javascript",
        "```text",
        "``` ",
        "````",
        "````json",
        "```json\t",
        "```json\r\r",
        "```\u{00A0}json",
        "```json{",
    ] {
        let text = format!("{opening}\n{OBJ}\n```");
        refused(&text, &format!("opening {opening:?}"));
    }
    // The value on the opening or closing line.
    for text in [
        format!("```json {OBJ}```"),
        format!("```json {OBJ}\n```"),
        format!("```json\n{OBJ}```"),
        format!("```{OBJ}```"),
    ] {
        refused(&text, "the value on a fence line");
    }
}

/// The closing line is exactly three backticks (one CR allowed before its
/// LF, or the end of the text): indented, longer, tagged or with two CRs
/// it is refused.
#[test]
fn the_closing_line_is_exact() {
    // (A trailing SP, HT, CR or LF after the closing backticks is whitespace
    // after the block, trimmed first: `"```  "` at the very end closes.)
    for closing in [
        "  ```",
        "\t```",
        "````",
        "```json",
        "``` x",
        "```\r\r\n.",
        "``",
        "```\u{00A0}",
    ] {
        let text = format!("```json\n{OBJ}\n{closing}");
        refused(&text, &format!("closing {closing:?}"));
    }
}

/// Row "Unclosed", "empty", "fence line inside": refused.
#[test]
fn unclosed_empty_or_fence_inside_is_refused() {
    for text in [
        // Unclosed.
        format!("```json\n{OBJ}"),
        format!("```json\n{OBJ}\n"),
        format!("```\n{OBJ}\n\n"),
        "```json".to_string(),
        "```".to_string(),
        "```\n".to_string(),
        // Empty.
        "```json\n```".to_string(),
        "```\n```".to_string(),
        "```json\n\n```".to_string(),
        "```json\n \t \r\n```".to_string(),
        "```json\r\n\r\n```".to_string(),
        // A fence line inside, at the start of a line or after SP/HT.
        "```json\n{\n```\n}\n```".to_string(),
        "```json\n{\n  ```\n}\n```".to_string(),
        "```json\n{\n\t```json\n}\n```".to_string(),
        format!("```json\n```\n{OBJ}\n```"),
        format!("```json\n{OBJ}\n```\n```"),
    ] {
        refused(&text, "unclosed, empty or inside");
    }
}

/// Review fix: whitespace is SP, HT, LF and CR, so a middle line that
/// starts with a CR then three backticks is a fence inside, refused.
#[test]
fn a_fence_line_inside_after_a_cr_is_refused() {
    for text in [
        "```json\n{\n\r```\n}\n```".to_string(),
        format!("```json\n{OBJ}\n\r```\n```"),
        "```json\n{\n \r\t```json\n}\n```".to_string(),
    ] {
        assert_eq!(
            read(&text),
            Err(am_engine::structured::Refused::Inside),
            "{text:?}"
        );
    }
}

/// Every refused row of the matrix is, at worst, passed through unchanged:
/// the reader never cuts a value out of surrounding text.
#[test]
fn nothing_is_ever_extracted_from_surrounding_text() {
    for text in [
        format!("Sure:\n```json\n{OBJ}\n```"),
        format!("```json\n{OBJ}\n```\nThanks"),
        format!("\u{FEFF}```json\n{OBJ}\n```"),
        format!("Here: {OBJ}"),
        format!("{OBJ} trailing"),
        format!("```yaml\n{OBJ}\n```"),
        format!("```json\n{OBJ}\n```\n```json\n{OBJ}\n```"),
    ] {
        never_unwrapped(&text, "surrounding text");
        assert_ne!(
            read(&text).ok().as_deref(),
            Some(OBJ),
            "{text:?}: the object is never cut out"
        );
    }
}

/// The reader is pure: the same text reads the same every time.
#[test]
fn the_reader_is_pure() {
    let reply = gemma();
    assert_eq!(read(&reply).ok(), read(&reply).ok());
    assert_eq!(
        read("```yaml\n{}\n```").is_err(),
        read("```yaml\n{}\n```").is_err()
    );
}
