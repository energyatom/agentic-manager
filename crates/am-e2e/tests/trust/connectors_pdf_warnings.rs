//! Story 4.7 (4.7a) trust test (AD-30, DR-351; owner, 2026-12-14): a
//! dropped PDF whose reader warns of truncation or a resource limit is
//! refused and stores no text (the file stays, with a Failure item); one
//! whose reader warns only of missing characters keeps its text, and its
//! record carries the extract's notice "incomplete: some characters
//! couldn't be decoded". The API is pinned in `connectors_cleanup.rs`.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "support/extract.rs"]
mod extract;

#[path = "support/drop.rs"]
mod drop_rig;

use drop_rig::Env;

const CHARS_MISSING: &str = "incomplete: some characters couldn't be decoded";

/// A one-page PDF drawing `shown` (hex CIDs) in a Type0 font whose
/// ToUnicode map covers only `map` (rule_14_page_check's builder).
fn type0_pdf(map: &[(&str, &str)], shown: &str) -> Vec<u8> {
    let content = format!("BT /Ft 12 Tf 72 720 Td <{shown}> Tj ET");
    let lines: Vec<String> = map.iter().map(|(c, u)| format!("<{c}> <{u}>")).collect();
    let cmap = format!(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n{} beginbfchar\n{}\nendbfchar\nendcmap\nCMapName currentdict /CMap defineresource pop\nend\nend",
        lines.len(),
        lines.join("\n")
    );
    extract::pdf_of(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /Ft 4 0 R >> >> /Contents 6 0 R >>".to_vec(),
        b"<< /Type /Font /Subtype /Type0 /BaseFont /Plain /Encoding /Identity-H /DescendantFonts [5 0 R] /ToUnicode 7 0 R >>".to_vec(),
        b"<< /Type /Font /Subtype /CIDFontType2 /BaseFont /Plain /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /CIDToGIDMap /Identity /DW 500 >>".to_vec(),
        extract::stream_obj("", content.as_bytes()),
        extract::stream_obj("", cmap.as_bytes()),
    ])
}

/// A page whose `/Contents` array holds an element that fails to decode:
/// the reader skips it and warns, so part of the text is missing.
fn truncated_pdf() -> Vec<u8> {
    extract::pdf_of(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [4 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /Fa 3 0 R >> >> /Contents [5 0 R 6 0 R] >>".to_vec(),
        extract::stream_obj("", b"BT /Fa 12 Tf 72 700 Td (kept) Tj ET"),
        extract::stream_obj("/Filter /FlateDecode", b"secretmarker not a zlib stream"),
    ])
}

#[tokio::test]
async fn a_truncation_warning_refuses_the_pdf_and_stores_no_text() {
    let env = Env::confirmed();
    env.put("drops", "cut.pdf", &truncated_pdf());
    let ran = env.load("drops").await;
    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(env.records("drops").is_empty(), "no text, no record");
    assert_eq!(env.names(&env.drop_dir("drops")), vec!["cut.pdf"]);
    let items = env.items(&ran.run_id());
    assert_eq!(items.len(), 1, "{items:?}");
    let words = items[0].body.words().to_string();
    assert!(words.contains("cut.pdf"), "{words}");
    assert!(words.contains("refused"), "{words}");
    assert!(!words.contains("secretmarker"), "{words}");
    assert!(!ran.all().contains("secretmarker"), "{}", ran.all());
}

#[tokio::test]
async fn a_resource_limit_refuses_the_pdf_and_stores_no_text() {
    let env = Env::confirmed();
    // More pages than the parser's page limit.
    let pages: Vec<String> = (0..501).map(|i| format!("p{i}")).collect();
    let refs: Vec<&str> = pages.iter().map(String::as_str).collect();
    env.put("drops", "long.pdf", &extract::pdf_pages(&refs));
    let ran = env.load("drops").await;
    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(env.records("drops").is_empty());
    assert_eq!(env.names(&env.drop_dir("drops")), vec!["long.pdf"]);
    let items = env.items(&ran.run_id());
    assert!(items[0].body.words().contains("long.pdf"), "{items:?}");
}

#[tokio::test]
async fn a_missing_character_warning_keeps_the_text_and_marks_the_record() {
    let env = Env::confirmed();
    let map = [("0001", "0041"), ("0002", "0042"), ("0003", "0043")];
    env.put("drops", "marked.pdf", &type0_pdf(&map, "0001000200030005"));
    let ran = env.load("drops").await;
    assert_eq!(ran.code, 0, "{}", ran.all());
    let records = env.records("drops");
    assert_eq!(records.len(), 1, "{records:?}");
    let r = &records[0];
    let text = r.text.as_ref().expect("the text is kept");
    assert!(am_store::person_words(text).contains("ABC"), "{text:?}");
    assert_eq!(r.notice.as_deref(), Some(CHARS_MISSING), "{r:?}");
    assert!(ran.out.contains(CHARS_MISSING), "{}", ran.all());
}
