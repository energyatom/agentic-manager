//! RULE-14 trust test, web pages (story 12.1, AD-30, AD-39; owner,
//! 2026-12-29): the real extract child reads HTML, and a hostile page is
//! read whole or stopped by a limit with plain words.
//!
//! - JSON-LD is never read (DR-513): its words are nowhere in the result.
//! - Depth: a page nested deeper than 128 levels is refused before the
//!   parsers that recurse see it (DR-514).
//! - Tables nested in captions, which make htmd's work double with each
//!   level, meet the time limit; a very large table meets the memory limit.
//! - After each, the next good page is read.
//!
//! Written before the HTML kind exists.
#![forbid(unsafe_code)]

#[path = "support/extract.rs"]
mod extract;

use std::time::{Duration, Instant};

use am_domain::{PageContent, UntrustedContent, UntrustedData};
use am_extract::{ExtractCaps, Extractor, Refusal};
use extract::{caps, extractor};

const LABEL: &str = "page:https://docs.example.org/x";

async fn read(ex: &Extractor, html: &[u8]) -> Result<PageContent, Refusal> {
    ex.extract_page(LABEL, None, html.to_vec())
        .await
        .map(|d| content(&d))
}

fn content(data: &UntrustedData) -> PageContent {
    assert_eq!(data.label(), LABEL, "what a page says is untrusted");
    match data.content() {
        UntrustedContent::Text(t) => serde_json::from_str(t).unwrap(),
        UntrustedContent::File(_) => panic!("not a file"),
    }
}

fn fixture(name: &str) -> String {
    std::fs::read_to_string(am_testkit::fixture(&format!("http/web-pages/{name}"))).unwrap()
}

/// The helper still reads a good page.
async fn still_up(ex: &Extractor) {
    let page = read(ex, fixture("listing.html").as_bytes())
        .await
        .expect("the next good page is read");
    assert_eq!(page.tables.len(), 2);
}

/// The article with `json` as its JSON-LD.
fn with_json_ld(json: &str) -> String {
    fixture("article.html").replace(
        "</head>",
        &format!("<script type=\"application/ld+json\">{json}</script></head>"),
    )
}

#[tokio::test]
async fn a_page_gives_its_tables_links_title_and_main_content() {
    let ex = extractor(caps());
    let page = read(&ex, fixture("listing.html").as_bytes()).await.unwrap();
    let table = &page.tables[1];
    assert_eq!(table.headers, ["Ref", "Title", "Amount"]);
    assert_eq!(table.rows.len(), 3);
    assert_eq!(table.rows[0][0].text, "e-1");
    assert_eq!(table.rows[0][1].text, "First entry");
    assert_eq!(table.rows[0][1].link.as_deref(), Some("/entries/1"));
    assert_eq!(table.rows[2][2].text, "");
    assert!(page.links.iter().any(|l| l.url == "/entries/2"));

    let page = read(&ex, fixture("article.html").as_bytes()).await.unwrap();
    assert_eq!(page.title, "How the tide tables are made");
    assert!(page.markdown.contains("every six minutes"));
    assert!(page.markdown.contains("[readings](/readings)"));
    assert!(!page.markdown.contains("tracking"), "{}", page.markdown);
    assert!(!page.markdown.contains("<p>"), "{}", page.markdown);
}

/// DR-513: fails when `disable_json_ld` is turned off (checked by hand; the
/// story plan holds the run).
#[tokio::test]
async fn json_ld_is_never_read() {
    let ex = extractor(caps());
    let page = read(
        &ex,
        with_json_ld(
            r#"{"@context":"https://schema.org","@type":"Article","headline":"canary-title-7f31","name":"canary-title-7f31","description":"canary-words-7f31","articleBody":"canary-words-7f31","author":{"@type":"Person","name":"canary-person-7f31"}}"#,
        )
        .as_bytes(),
    )
    .await
    .unwrap();
    assert_eq!(page.title, "How the tide tables are made");
    let all = serde_json::to_string(&page).unwrap();
    assert!(!all.contains("canary"), "{all}");
    assert!(all.contains("every six minutes"), "the page is still read");
}

#[tokio::test]
async fn a_malformed_escape_in_json_ld_changes_nothing() {
    let ex = extractor(caps());
    let plain = read(&ex, fixture("article.html").as_bytes()).await.unwrap();
    for bad in [
        r#"{"@context":"https://schema.org","@type":"Article","headline":"\u"}"#,
        r#"{"@context":"https://schema.org","@type":"Article","headline":"\u12"}"#,
        r#"{"@context":"https://schema.org","@type":"Article","headline":"\ud800\u"#,
    ] {
        let page = read(&ex, with_json_ld(bad).as_bytes()).await.unwrap();
        assert_eq!(page, plain, "{bad}");
    }
}

/// The charset: a byte-order mark, then the header, then the page's own
/// `<meta>`, then UTF-8, then windows-1252.
#[tokio::test]
async fn a_page_is_decoded_by_its_charset() {
    let ex = extractor(caps());
    let table = |cell: &[u8], meta: &str| {
        let mut out =
            format!("<!DOCTYPE html>{meta}<table><tr><th>A</th></tr><tr><td>").into_bytes();
        out.extend_from_slice(cell);
        out.extend_from_slice(b"</td></tr></table>");
        out
    };
    let cell = |d: UntrustedData| content(&d).tables[0].rows[0][0].text.clone();
    // "Привет" in windows-1251.
    let cyrillic = [0xCF, 0xF0, 0xE8, 0xE2, 0xE5, 0xF2];
    let got = ex
        .extract_page(
            LABEL,
            Some("windows-1251".into()),
            table(&cyrillic, "<meta charset=utf-8>"),
        )
        .await
        .unwrap();
    assert_eq!(cell(got), "Привет", "the header wins over the page");
    let got = ex
        .extract_page(LABEL, None, table(&cyrillic, "<meta charset=windows-1251>"))
        .await
        .unwrap();
    assert_eq!(cell(got), "Привет");
    let got = ex
        .extract_page(LABEL, None, table("žluť".as_bytes(), ""))
        .await
        .unwrap();
    assert_eq!(cell(got), "žluť");
    let got = ex
        .extract_page(LABEL, Some("no-such-charset".into()), table(&[0xE9], ""))
        .await
        .unwrap();
    assert_eq!(cell(got), "é", "windows-1252 is the last resort");
}

// ------------------------------------------------------------------ hostile pages

fn nested(open: &str, close: &str, levels: usize, inside: &str) -> String {
    format!(
        "<!DOCTYPE html><html><head><title>t</title></head><body>{}{inside}{}</body></html>",
        open.repeat(levels),
        close.repeat(levels)
    )
}

fn assert_too_deep(got: Result<PageContent, Refusal>, what: &str) {
    let refusal = got.expect_err(what);
    let words = refusal.to_string();
    assert!(
        words.contains("nested") && words.contains("128"),
        "{what}: {words}"
    );
    assert!(words.contains("nothing was kept"), "{what}: {words}");
}

/// The depth counts `<html>` and `<body>`: 126 levels inside them fit.
#[tokio::test]
async fn a_page_nested_past_128_levels_is_refused_in_words() {
    let ex = extractor(caps());
    let fits = nested("<div>", "</div>", 125, "<p>words that are read</p>");
    let page = read(&ex, fits.as_bytes()).await.unwrap();
    assert!(page.markdown.contains("words that are read"));

    let over = nested("<div>", "</div>", 126, "<p>words</p>");
    assert_too_deep(read(&ex, over.as_bytes()).await, "one level over");
    // Deep enough to end any reader that recurses. (The HTML standard's own
    // parsing slows with depth: at 400,000 levels the time limit comes first.)
    let far = nested("<div>", "", 10_000, "words");
    assert_too_deep(read(&ex, far.as_bytes()).await, "10,000 levels");
    // Tables in table cells: four levels each.
    let tables = nested(
        "<table><tr><td>",
        "</td></tr></table>",
        60,
        "words in the middle",
    );
    assert_too_deep(read(&ex, tables.as_bytes()).await, "tables in cells");
    still_up(&ex).await;
}

/// A parser with scripting off reads what `<noscript>` holds as elements,
/// one with scripting on as text: it is taken out before either counts, so
/// it neither hides depth nor puts words in the page.
#[tokio::test]
async fn noscript_hides_nothing() {
    let ex = extractor(caps());
    let deep = "<div>".repeat(10_000);
    let words = "Words, many of them, so that this is the main content. ".repeat(20);
    for page in [
        format!("<head><noscript>{deep}<p>canary {words}</noscript></head><body><p>{words}"),
        format!("<body><p>{words}</p><noscript>{deep}<p>canary {words}</noscript>"),
    ] {
        let page = format!("<!DOCTYPE html><html>{page}");
        let read = read(&ex, page.as_bytes()).await.unwrap();
        let all = serde_json::to_string(&read).unwrap();
        assert!(all.contains("Words, many"), "{all}");
        assert!(!all.contains("canary"), "{all}");
    }
    // Written out and parsed again, this page's text becomes elements.
    let shifts = format!(
        "<!DOCTYPE html><noscript></noscript><form><math><mtext></form><form><mglyph><style></math>{deep}<p>{words}"
    );
    let refusal = read(&ex, shifts.as_bytes()).await.expect_err("refused");
    assert_eq!(refusal, Refusal::NestedTooDeep { cap: 128 });
    still_up(&ex).await;
}

/// Tables in cells within the depth limit are read whole.
#[tokio::test]
async fn tables_nested_in_cells_within_the_limit_are_read() {
    let ex = extractor(caps());
    let tables = nested(
        "<table><tr><td>",
        "</td></tr></table>",
        30,
        "words in the middle",
    );
    let page = read(&ex, tables.as_bytes()).await.unwrap();
    assert_eq!(page.tables.len(), 30);
}

/// DR-514: each level of a table in a caption doubles htmd's work, and the
/// depth limit does not stop it. The time limit does.
#[tokio::test]
async fn tables_nested_in_captions_meet_the_time_limit() {
    let limit = Duration::from_secs(4);
    let ex = extractor(ExtractCaps {
        time_limit: limit,
        ..caps()
    });
    // The empty `<thead>` makes htmd convert each caption twice, and marks
    // each as a data table, so the main content keeps them.
    let words = "Words, many of them, so that this is the main content. ".repeat(20);
    let page = nested(
        "<table><caption>",
        "</caption><thead></thead></table>",
        58,
        "words in the middle",
    )
    .replace("<body>", &format!("<body><article><p>{words}</p>"));
    let started = Instant::now();
    let refusal = read(&ex, page.as_bytes()).await.expect_err("stopped");
    assert!(
        matches!(refusal, Refusal::TimedOut { .. }),
        "the time limit: {refusal:?}"
    );
    let words = refusal.to_string();
    assert!(
        words.contains("4 s time limit") && words.contains("nothing was kept"),
        "{words}"
    );
    assert!(
        started.elapsed() < limit + Duration::from_secs(4),
        "{:?}",
        started.elapsed()
    );
    still_up(&ex).await;
}

/// A table of millions of cells passes the input limit and needs more
/// memory than the child has.
#[tokio::test]
async fn a_very_large_table_meets_the_memory_limit() {
    let ex = extractor(ExtractCaps {
        // The watchdog out of the way: the heap limit is what stops it.
        max_child_memory: 1 << 40,
        ..caps()
    });
    let mut page = String::from("<!DOCTYPE html><table><tr>");
    let room = caps().max_input_bytes as usize - page.len();
    page.push_str(&"<td>a".repeat(room / 5));
    assert!(page.len() as u64 <= caps().max_input_bytes);
    let refusal = read(&ex, page.as_bytes()).await.expect_err("stopped");
    assert!(
        matches!(refusal, Refusal::MemoryLimit { .. }),
        "the memory limit: {refusal:?}"
    );
    assert!(refusal.to_string().contains("memory limit"), "{refusal}");
    still_up(&ex).await;
}

/// A table past the row limit is refused, never cut.
#[tokio::test]
async fn a_table_past_the_row_limit_is_refused() {
    let ex = extractor(ExtractCaps {
        max_rows: 100,
        ..caps()
    });
    let rows = "<tr><td>a</td></tr>".repeat(101);
    let page = format!("<table><tr><th>A</th></tr>{rows}</table>");
    let refusal = read(&ex, page.as_bytes()).await.expect_err("refused");
    assert_eq!(refusal, Refusal::TooManyRows { cap: 100 });
}

/// Odd input is read or refused, and never ends the helper.
#[tokio::test]
async fn odd_input_never_ends_the_helper() {
    let ex = extractor(caps());
    for (what, bytes) in [
        ("empty", &b""[..]),
        ("not HTML", b"just words"),
        ("cut", b"<table><tr><td>a<td"),
        ("binary", &[0xFF, 0xFE, 0x00, 0xD8, 0x01]),
        ("NUL", b"<p>a\0b</p>"),
        (
            "spans",
            b"<table><tr><td colspan=99999999 rowspan=99999999>a</table>",
        ),
    ] {
        if let Err(e) = read(&ex, bytes).await {
            assert!(
                !matches!(e, Refusal::ChildFailed { .. }),
                "{what}: the helper ended: {e}"
            );
        }
    }
    still_up(&ex).await;
}
