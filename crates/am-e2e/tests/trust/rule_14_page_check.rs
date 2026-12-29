//! RULE-14 trust test, the PDF page check (DR-345 (c); owner 2026-12-13:
//! "Silent page drop: add a page-count check (document pages vs pages
//! extracted). Any mismatch marks the extract incomplete and names the
//! missing pages, or refuses it").
//!
//! pdf_oxide's `extract_text` gives an empty page, not an error, when a
//! page's content stream fails to decode or stops at the decompression
//! limit. The child decodes each page's content first and refuses the file
//! naming a page that fails (`PageNotDecoded`); a page that decodes but
//! gives no text (blank, scanned) is named in a `PartialText`. Never a
//! whole `Text` with a page silently left out.
#![forbid(unsafe_code)]

#[path = "support/extract.rs"]
mod extract;

use am_domain::UntrustedContent;
use am_extract::{ExtractCaps, ExtractKind, Extraction, Extractor, Refusal, TextMarks};
use extract::{Linked, caps, extractor, pdf_pages, shell};

/// A PDF of text pages with `middle` as the second page's content stream
/// object body (font `Fa` in scope).
fn three_pages_with_middle(middle: Vec<u8>) -> Vec<u8> {
    let page = |content: usize| {
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /Fa 3 0 R >> >> /Contents {content} 0 R >>"
        )
        .into_bytes()
    };
    extract::pdf_of(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [4 0 R 5 0 R 6 0 R] /Count 3 >>".to_vec(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
        page(7),
        page(8),
        page(9),
        extract::stream_obj("", b"BT /Fa 12 Tf 72 720 Td (first) Tj ET"),
        middle,
        extract::stream_obj("", b"BT /Fa 12 Tf 72 720 Td (third) Tj ET"),
    ])
}

async fn extract_pdf(pdf: Vec<u8>) -> Result<Extraction, Refusal> {
    let linked = Linked::new();
    linked.write("doc.pdf", &pdf);
    extractor(caps())
        .extract_file(&linked.root, "doc.pdf", ExtractKind::PdfText)
        .await
}

/// The file is refused, naming page 2, in words.
fn assert_page_two_refused(case: &str, got: Result<Extraction, Refusal>) {
    match got {
        Err(ref e @ Refusal::PageNotDecoded { page: 2 }) => {
            let words = e.to_string();
            assert!(
                words.contains("page 2 could not be decoded"),
                "{case}: {words}"
            );
            assert!(words.contains("file was refused"), "{case}: {words}");
        }
        other => panic!("{case}: not refused naming page 2: {other:?}"),
    }
}

/// The extract names page 2 of 3 as not read, keeps the other two pages'
/// text, and says so in words. Never whole text.
fn assert_page_two_named(case: &str, got: Result<Extraction, Refusal>) {
    match got {
        Ok(
            ref e @ Extraction::PartialText {
                ref text,
                pages,
                ref without_text,
                marks,
            },
        ) => {
            assert_eq!(marks, TextMarks::default(), "{case}: no character marks");
            assert_eq!(pages, 3, "{case}");
            assert_eq!(without_text, &vec![2], "{case}");
            match text.content() {
                UntrustedContent::Text(t) => {
                    assert!(t.contains("first") && t.contains("third"), "{case}: {t}")
                }
                other => panic!("{case}: {other:?}"),
            }
            let notice = e.notice().expect("a partial extract has a notice");
            assert!(
                notice.contains("no text read from page 2 of 3"),
                "{case}: {notice}"
            );
        }
        other => panic!("{case}: page 2 not named: {other:?}"),
    }
}

#[tokio::test]
async fn a_blank_page_is_named_as_no_text_read() {
    let got = extract_pdf(pdf_pages(&["first", "", "third"])).await;
    assert_page_two_named("blank page", got);
}

#[tokio::test]
async fn a_page_whose_stream_fails_to_decode_is_refused() {
    let broken = extract::stream_obj("/Filter /FlateDecode", b"this is not zlib at all");
    assert_page_two_refused(
        "undecodable stream",
        extract_pdf(three_pages_with_middle(broken)).await,
    );
}

#[tokio::test]
async fn a_page_stopped_at_the_flate_limit_is_refused() {
    // Past the 64 MiB per-stream Flate limit: pdf_oxide stops the stream
    // and gives the page no text (DR-345 (c), formerly silent).
    let bomb = extract::stream_obj("/Filter /FlateDecode", &extract::zlib_run(b' ', 80 << 20));
    assert_page_two_refused(
        "page at the Flate limit",
        extract_pdf(three_pages_with_middle(bomb)).await,
    );
}

#[tokio::test]
async fn a_whole_document_is_whole_text_with_no_notice() {
    let got = extract_pdf(pdf_pages(&["first", "second"])).await.unwrap();
    assert!(got.notice().is_none(), "{got:?}");
    match got {
        Extraction::Text(part) => match part.content() {
            UntrustedContent::Text(t) => assert!(t.contains("first") && t.contains("second")),
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_document_with_no_text_on_any_page_is_no_text_layer() {
    let got = extract_pdf(pdf_pages(&["", ""])).await.unwrap();
    assert!(
        matches!(got, Extraction::NoTextLayer { pages: 2, marks } if marks == TextMarks::default()),
        "{got:?}"
    );
    let notice = got.notice().expect("no text at all is said too");
    assert!(
        notice.contains("no text read from any of its 2 pages"),
        "{notice}"
    );
}

#[tokio::test]
async fn many_pages_without_text_are_named_as_ranges() {
    let mut pages = vec!["text"; 12];
    for i in [1, 2, 3, 6, 9, 10] {
        pages[i] = "";
    }
    let got = extract_pdf(pdf_pages(&pages)).await.unwrap();
    let Extraction::PartialText {
        ref without_text, ..
    } = got
    else {
        panic!("{got:?}");
    };
    assert_eq!(without_text, &vec![2, 3, 4, 7, 10, 11]);
    let notice = got.notice().unwrap();
    assert!(
        notice.contains("no text read from pages 2-4, 7, 10-11 of 12"),
        "{notice}"
    );
}

/// A lying child's page list is checked against the request: pages past
/// the count or the cap, an empty, unsorted or repeated list, all pages
/// listed, or a partial answer to a request that was not a PDF.
#[tokio::test]
async fn a_lying_child_page_list_is_refused() {
    let linked = Linked::new();
    linked.write("a.pdf", b"%PDF");
    let answer = |pages: u32, list: &str| {
        format!(
            r#"{{"ok":{{"PartialText":{{"text":"x","pages":{pages},"without_text":[{list}]}}}}}}"#
        )
    };
    for (case, kind, line) in [
        ("past the count", ExtractKind::PdfText, answer(2, "3")),
        ("page zero", ExtractKind::PdfText, answer(2, "0")),
        ("empty list", ExtractKind::PdfText, answer(2, "")),
        ("unsorted", ExtractKind::PdfText, answer(3, "2,1")),
        ("repeated", ExtractKind::PdfText, answer(3, "2,2")),
        ("every page", ExtractKind::PdfText, answer(2, "1,2")),
        ("past the page cap", ExtractKind::PdfText, answer(501, "1")),
        ("not a PDF request", ExtractKind::Text, answer(2, "1")),
    ] {
        let ex = Extractor::new(
            shell(&format!("cat >/dev/null; printf '%s\\n' '{line}'")),
            ExtractCaps::default(),
        );
        let err = ex
            .extract_file(&linked.root, "a.pdf", kind)
            .await
            .expect_err(case);
        assert!(
            matches!(
                err,
                Refusal::ChildFailed { .. } | Refusal::TooManyPages { .. }
            ),
            "{case}: {err:?}"
        );
    }
}

/// pdf_oxide stops reading a content stream past 1,000,000 operators and
/// says so only in its structured warnings: the page is refused, not
/// silently cut short.
#[tokio::test]
async fn a_page_past_the_operator_cap_is_refused() {
    let mut ops = b"q Q\n".repeat(600_000);
    ops.extend_from_slice(b"BT /Fa 12 Tf 72 720 Td (after the cap) Tj ET");
    let got = extract_pdf(three_pages_with_middle(extract::stream_obj("", &ops))).await;
    assert_page_two_refused("operator cap", got);
}

/// Review round 2: a child's PDF refusals are believed only for a PDF
/// request and a page between 1 and the page cap; any other is "its
/// answer was not understood".
#[tokio::test]
async fn a_lying_child_page_refusal_is_not_believed() {
    let linked = Linked::new();
    linked.write("a.pdf", b"%PDF");
    for (case, kind, line) in [
        (
            "page zero",
            ExtractKind::PdfText,
            r#"{"refused":{"PageNotDecoded":{"page":0}}}"#,
        ),
        (
            "past the page cap",
            ExtractKind::PdfText,
            r#"{"refused":{"PageNotReadWhole":{"page":501}}}"#,
        ),
        (
            "not a PDF request",
            ExtractKind::Text,
            r#"{"refused":{"PageNotDecoded":{"page":1}}}"#,
        ),
        (
            "document, not a PDF",
            ExtractKind::Csv,
            r#"{"refused":"DocumentNotReadWhole"}"#,
        ),
        (
            "text may be missing on page zero",
            ExtractKind::PdfText,
            r#"{"refused":{"TextMayBeMissing":{"why":{"DamagedPage":{"page":0}}}}}"#,
        ),
        (
            "text may be missing past the page cap",
            ExtractKind::PdfText,
            r#"{"refused":{"TextMayBeMissing":{"why":{"LargePage":{"page":501}}}}}"#,
        ),
        (
            "text may be missing, not a PDF",
            ExtractKind::Text,
            r#"{"refused":{"TextMayBeMissing":{"why":"Encrypted"}}}"#,
        ),
        (
            "watch, not a PDF",
            ExtractKind::Zip,
            r#"{"refused":"ReaderWarningsNotWatched"}"#,
        ),
    ] {
        let ex = Extractor::new(
            shell(&format!("cat >/dev/null; printf '%s\\n' '{line}'")),
            ExtractCaps::default(),
        );
        let err = ex
            .extract_file(&linked.root, "a.pdf", kind)
            .await
            .expect_err(case);
        assert!(
            matches!(&err, Refusal::ChildFailed { reason } if reason.contains("not understood")),
            "{case}: {err:?}"
        );
    }
    // A true one still passes.
    let ex = Extractor::new(
        shell(r#"cat >/dev/null; printf '%s\n' '{"refused":{"PageNotReadWhole":{"page":2}}}'"#),
        ExtractCaps::default(),
    );
    let err = ex
        .extract_file(&linked.root, "a.pdf", ExtractKind::PdfText)
        .await
        .unwrap_err();
    assert_eq!(err, Refusal::PageNotReadWhole { page: 2 });
}

/// Story 5.37 (owner, 2026-12-29): the reason an encrypted PDF is refused
/// for reaches the person in plain words.
#[tokio::test]
async fn an_encrypted_pdf_that_may_miss_text_is_refused_saying_so() {
    let linked = Linked::new();
    linked.write("a.pdf", b"%PDF");
    let ex = Extractor::new(
        shell(
            r#"cat >/dev/null; printf '%s\n' '{"refused":{"TextMayBeMissing":{"why":"Encrypted"}}}'"#,
        ),
        ExtractCaps::default(),
    );
    let err = ex
        .extract_file(&linked.root, "a.pdf", ExtractKind::PdfText)
        .await
        .unwrap_err();
    assert_eq!(
        err.to_string(),
        "the file was refused: the PDF is encrypted, which keeps this app from reading all of it, so part of its text may be missing; nothing was kept"
    );
}

/// Review round 2: pdf_oxide's first text call reads every page (its
/// running header and footer detection), so an operator cap hit on page 3
/// can surface while page 1 is read. The file is refused, never naming a
/// page that is not the one cut (page 3 or no page), never whole text.
#[tokio::test]
async fn an_operator_cap_on_a_later_page_never_names_an_earlier_one() {
    let mut ops = b"q Q\n".repeat(600_000);
    ops.extend_from_slice(b"BT /Fa 12 Tf 72 720 Td (after the cap) Tj ET");
    let pdf = extract::pdf_of(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [4 0 R 5 0 R 6 0 R] /Count 3 >>".to_vec(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /Fa 3 0 R >> >> /Contents 7 0 R >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /Fa 3 0 R >> >> /Contents 8 0 R >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /Fa 3 0 R >> >> /Contents 9 0 R >>".to_vec(),
        extract::stream_obj("", b"BT /Fa 12 Tf 72 720 Td (first) Tj ET"),
        extract::stream_obj("", b"BT /Fa 12 Tf 72 720 Td (second) Tj ET"),
        extract::stream_obj("", &ops),
    ]);
    let got = extract_pdf(pdf).await;
    assert!(
        matches!(
            got,
            Err(Refusal::PageNotDecoded { page: 3 })
                | Err(Refusal::PageNotReadWhole { page: 3 })
                | Err(Refusal::DocumentNotReadWhole)
        ),
        "{got:?}"
    );
}

// DR-345: pdf_oxide reports these only through `log::warn!`; the
// child counts those records (owner, 2026-12-13).

/// A Flate content stream cut off mid-way: pdf_oxide's "partial recovery"
/// returns the part read as a success when it looks like content.
#[tokio::test]
async fn a_cut_flate_stream_is_named_or_refused() {
    let mut ops = Vec::new();
    for i in 0..4000 {
        ops.extend_from_slice(format!("BT /Fa 12 Tf 72 720 Td (line{i}) Tj ET\n").as_bytes());
    }
    let whole = extract::zlib_stored(&ops);
    let cut = whole[..whole.len() / 2].to_vec();
    let got = extract_pdf(three_pages_with_middle(extract::stream_obj(
        "/Filter /FlateDecode",
        &cut,
    )))
    .await;
    assert!(
        matches!(got, Err(Refusal::PageNotDecoded { page: 2 }))
            || matches!(got, Err(Refusal::PageNotReadWhole { page: 2 }))
            || matches!(&got, Ok(Extraction::PartialText { without_text, .. }) if without_text == &vec![2]),
        "{got:?}"
    );
}

/// A Form XObject under a Brotli bomb, drawn after visible text: the
/// allocation refused at the heap limit inside `read_to_end` fails the
/// Form's decode, which pdf_oxide skips.
#[tokio::test]
async fn a_form_refused_at_the_heap_limit_is_not_whole_text() {
    let pdf = extract::pdf_of(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /Fa 6 0 R >> /XObject << /Fx 5 0 R >> >> /Contents 4 0 R >>".to_vec(),
        extract::stream_obj("", b"BT /Fa 12 Tf 72 720 Td (visible) Tj ET q /Fx Do Q"),
        extract::stream_obj(
            "/Type /XObject /Subtype /Form /BBox [0 0 612 792] /Filter /BrotliDecode",
            &extract::brotli_bomb(48),
        ),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
    ]);
    let got = extract_pdf(pdf).await;
    assert!(!matches!(got, Ok(Extraction::Text(_))), "{got:?}");
    // Owner, 2026-12-13: a warning the PDF reader logs refuses the file.
    // A Form is read in the text pass, which reads other pages too, so the
    // page is not named (or the heap limit stopped the child outright).
    assert!(
        matches!(got, Err(Refusal::DocumentNotReadWhole))
            || matches!(got, Err(Refusal::MemoryLimit { .. })),
        "{got:?}"
    );
    if let Err(e) = got {
        assert!(e.to_string().contains("file was refused"), "{e}");
    }
}

/// Owner, 2026-12-13: "any warning or error pdf_oxide logs during an
/// extraction makes the result refused or incomplete". A page whose
/// `/Contents` array holds one element that fails to decode (pdf_oxide
/// skips it and logs a warning) refuses the file, naming the page, and the
/// words carry nothing of the file.
#[tokio::test]
async fn a_failing_contents_array_element_refuses_the_file_naming_the_page() {
    let pdf = extract::pdf_of(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [4 0 R 5 0 R] /Count 2 >>".to_vec(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /Fa 3 0 R >> >> /Contents 6 0 R >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /Fa 3 0 R >> >> /Contents [7 0 R 8 0 R] >>".to_vec(),
        extract::stream_obj("", b"BT /Fa 12 Tf 72 720 Td (first) Tj ET"),
        extract::stream_obj("", b"BT /Fa 12 Tf 72 700 Td (kept) Tj ET"),
        extract::stream_obj("/Filter /FlateDecode", b"secretmarker not a zlib stream"),
    ]);
    let got = extract_pdf(pdf).await;
    match got {
        Err(ref e @ Refusal::PageNotReadWhole { page: 2 }) => {
            let words = e.to_string();
            assert!(words.contains("page 2"), "{words}");
            assert!(words.contains("file was refused"), "{words}");
            assert!(!words.contains("secretmarker"), "{words}");
        }
        Err(Refusal::PageNotDecoded { page: 2 }) => {}
        other => panic!("{other:?}"),
    }
}

/// The measurement the owner asked for, kept as a test: every PDF shipped
/// in `fixtures/` and `templates/` (found by listing, so no fixture name
/// sits in `crates/`) extracts with no reader warning: each is whole text
/// or "no text layer", never refused for a warning.
#[tokio::test]
async fn the_shipped_pdfs_raise_no_reader_warning() {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut found = Vec::new();
    for top in ["fixtures", "templates"] {
        collect_pdfs(&repo.join(top), &mut found);
    }
    assert!(found.len() >= 6, "{found:?}");
    for path in found {
        let got = extract_pdf(std::fs::read(&path).unwrap()).await;
        assert!(
            matches!(
                got,
                Ok(Extraction::Text(_)) | Ok(Extraction::NoTextLayer { .. })
            ),
            "{}: {got:?}",
            path.display()
        );
    }
}

fn collect_pdfs(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            collect_pdfs(&p, out);
        } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("pdf")) {
            out.push(p);
        }
    }
}

// DR-351 (owner, 2026-12-14): "split warnings into truncation/resource
// (refuse, as built) and missing-character (keep the text, mark the
// extract "incomplete: some characters couldn't be decoded")", and, for a
// Type0 font with no character map: keep the text, mark it "incomplete:
// text may be inaccurate (font has no character map)"; both marks can
// apply. The truncation and resource refusals above stay as they are.

const CHARS_MISSING: &str = "incomplete: some characters couldn't be decoded";
const NO_CHAR_MAP: &str = "incomplete: text may be inaccurate (font has no character map)";

/// A one-page PDF drawing `shown` (hex CIDs) in a Type0 font with Identity-H
/// encoding and no embedded font program, with `to_unicode` as its ToUnicode
/// CMap's `bfchar` lines, or no ToUnicode entry at all.
fn type0_pdf(to_unicode: Option<&[(&str, &str)]>, shown: &str) -> Vec<u8> {
    let content = format!("BT /Ft 12 Tf 72 720 Td <{shown}> Tj ET");
    let font = if to_unicode.is_some() {
        "<< /Type /Font /Subtype /Type0 /BaseFont /Plain /Encoding /Identity-H /DescendantFonts [5 0 R] /ToUnicode 7 0 R >>"
    } else {
        "<< /Type /Font /Subtype /Type0 /BaseFont /Plain /Encoding /Identity-H /DescendantFonts [5 0 R] >>"
    };
    let mut objs = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /Ft 4 0 R >> >> /Contents 6 0 R >>".to_vec(),
        font.as_bytes().to_vec(),
        b"<< /Type /Font /Subtype /CIDFontType2 /BaseFont /Plain /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /CIDToGIDMap /Identity /DW 500 >>".to_vec(),
        extract::stream_obj("", content.as_bytes()),
    ];
    if let Some(map) = to_unicode {
        let lines: Vec<String> = map.iter().map(|(c, u)| format!("<{c}> <{u}>")).collect();
        let cmap = format!(
            "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n{} beginbfchar\n{}\nendbfchar\nendcmap\nCMapName currentdict /CMap defineresource pop\nend\nend",
            lines.len(),
            lines.join("\n")
        );
        objs.push(extract::stream_obj("", cmap.as_bytes()));
    }
    extract::pdf_of(&objs)
}

/// The text of a `PartialText` with no missing pages, its marks and notice.
fn kept_and_marked(case: &str, got: Result<Extraction, Refusal>) -> (String, TextMarks, String) {
    match got {
        Ok(
            ref e @ Extraction::PartialText {
                ref text,
                pages,
                ref without_text,
                marks,
            },
        ) => {
            assert_eq!(pages, 1, "{case}");
            assert!(without_text.is_empty(), "{case}: {without_text:?}");
            let UntrustedContent::Text(t) = text.content() else {
                panic!("{case}: {text:?}");
            };
            let notice = e.notice().expect("a marked extract has a notice");
            (t.clone(), marks, notice)
        }
        other => panic!("{case}: not kept and marked: {other:?}"),
    }
}

/// A CID the font's ToUnicode map does not cover: pdf_oxide 0.3.82 says so
/// only in a structured warning. The character is lost and the rest of the
/// text is kept, marked.
#[tokio::test]
async fn a_missing_character_warning_keeps_the_text_and_marks_it() {
    let map = [("0001", "0041"), ("0002", "0042"), ("0003", "0043")];
    let got = extract_pdf(type0_pdf(Some(&map), "0001000200030005")).await;
    let (text, marks, notice) = kept_and_marked("unmapped CID", got);
    assert!(text.contains("ABC"), "{text}");
    assert_eq!(
        marks,
        TextMarks {
            chars_missing: true,
            no_char_map: false,
            part_unread: false
        }
    );
    assert_eq!(notice, CHARS_MISSING);
}

/// pdf_oxide 0.3.82 `fonts::font_dict` line 2620: a Type0 font "has no
/// ToUnicode entry"; pdf_oxide then reads each CID as a code point, so the
/// text is kept and marked as possibly inaccurate.
#[tokio::test]
async fn a_font_without_a_character_map_keeps_the_text_and_marks_it() {
    let got = extract_pdf(type0_pdf(None, "004100420043")).await;
    let (text, marks, notice) = kept_and_marked("no ToUnicode", got);
    assert!(text.contains("ABC"), "{text}");
    assert_eq!(
        marks,
        TextMarks {
            chars_missing: false,
            no_char_map: true,
            part_unread: false
        }
    );
    assert_eq!(notice, NO_CHAR_MAP);
}

/// Both marks apply to one extract: a font with no character map that also
/// shows a CID that is no character (a control code).
#[tokio::test]
async fn both_character_marks_can_apply_at_once() {
    let got = extract_pdf(type0_pdf(None, "0041004200430001")).await;
    let (text, marks, notice) = kept_and_marked("no ToUnicode and a control CID", got);
    assert!(text.contains("ABC"), "{text}");
    assert_eq!(
        marks,
        TextMarks {
            chars_missing: true,
            no_char_map: true,
            part_unread: false
        }
    );
    assert!(notice.contains(CHARS_MISSING), "{notice}");
    assert!(notice.contains(NO_CHAR_MAP), "{notice}");
}

/// A mark and a page with no text: one notice says both.
#[tokio::test]
async fn a_mark_and_missing_pages_are_said_together() {
    let map = [("0001", "0041")];
    let content = "BT /Ft 12 Tf 72 720 Td <00010005> Tj ET";
    let pdf = extract::pdf_of(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R 8 0 R] /Count 2 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /Ft 4 0 R >> >> /Contents 6 0 R >>".to_vec(),
        b"<< /Type /Font /Subtype /Type0 /BaseFont /Plain /Encoding /Identity-H /DescendantFonts [5 0 R] /ToUnicode 7 0 R >>".to_vec(),
        b"<< /Type /Font /Subtype /CIDFontType2 /BaseFont /Plain /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /CIDToGIDMap /Identity /DW 500 >>".to_vec(),
        extract::stream_obj("", content.as_bytes()),
        extract::stream_obj("", format!(
            "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n1 beginbfchar\n<{}> <{}>\nendbfchar\nendcmap\nCMapName currentdict /CMap defineresource pop\nend\nend",
            map[0].0, map[0].1
        ).as_bytes()),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 9 0 R >>".to_vec(),
        extract::stream_obj("", b""),
    ]);
    match extract_pdf(pdf).await {
        Ok(
            ref e @ Extraction::PartialText {
                ref without_text,
                marks,
                ..
            },
        ) => {
            assert_eq!(without_text, &vec![2]);
            assert!(marks.chars_missing && !marks.no_char_map, "{marks:?}");
            let notice = e.notice().unwrap();
            assert!(notice.starts_with(CHARS_MISSING), "{notice}");
            assert!(notice.contains("no text read from page 2 of 2"), "{notice}");
        }
        other => panic!("{other:?}"),
    }
}

// Owner, 2026-12-14: "Mark that warning "incomplete: part of the file may
// not have been read" instead of refusing. Keep refusing real resource and
// truncation failures and the corrupt-object case, and keep the
// missing-page check. Add the Hindi licence to the test set as an expected
// "incomplete" read." The warning is pdf_oxide 0.3.82 `object` 337, "is a
// dictionary where a stream is expected; read as an empty stream". The Hindi
// licence no longer raises it (story 5.35): it reads whole.

const PART_UNREAD: &str = "incomplete: part of the file may not have been read";

/// A one-page PDF drawing `(Hello world)` in a Type1 font whose /Encoding is
/// an inline /Differences dictionary, not a stream.
fn differences_encoding_pdf() -> Vec<u8> {
    extract::pdf_of(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /Fd 4 0 R >> >> /Contents 5 0 R >>".to_vec(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding << /Type /Encoding /BaseEncoding /WinAnsiEncoding /Differences [ 72 /H 101 /e ] >> >>".to_vec(),
        extract::stream_obj("", b"BT /Fd 12 Tf 72 720 Td (Hello world) Tj ET"),
    ])
}

/// The text of an extract that is whole, with nothing to say about it.
fn whole(case: &str, got: Result<Extraction, Refusal>) -> String {
    match got {
        Ok(ref e @ Extraction::Text(ref part)) => {
            assert!(e.notice().is_none(), "{case}: {:?}", e.notice());
            match part.content() {
                UntrustedContent::Text(t) => t.clone(),
                other => panic!("{case}: {other:?}"),
            }
        }
        other => panic!("{case}: not whole text: {other:?}"),
    }
}

/// pdf_oxide 0.3.82 no longer reads an inline encoding dictionary as a
/// stream, so the text, which was always whole, is no longer marked.
#[tokio::test]
async fn an_inline_encoding_dictionary_reads_whole() {
    let got = extract_pdf(differences_encoding_pdf()).await;
    let text = whole("inline /Differences encoding", got);
    assert!(text.contains("Hello world"), "{text}");
}

// Owner, 2026-12-28 (story 5.35): three more warnings keep the text and mark
// it, instead of refusing. pdf_oxide 0.3.78 did not have two of them (an
// object with no end, a noncharacter); it had the third (a font's character
// table), but did not reach it on the ordinary files where 0.3.82 does.

/// `pdf` with the first `from` in it replaced by `to` and spaces, so that no
/// offset moves.
fn overwritten(mut pdf: Vec<u8>, from: &[u8], to: &[u8]) -> Vec<u8> {
    let at = pdf
        .windows(from.len())
        .position(|w| w == from)
        .expect("the bytes to overwrite");
    pdf[at..at + from.len()].fill(b' ');
    pdf[at..at + to.len()].copy_from_slice(to);
    pdf
}

/// A code that Unicode reserves as "not a character" is a lost character.
/// This PDF raises only the structured warning for it, so it passed before
/// `fonts::unicode_decode` 79 was listed: like 71 beside it, no hand-built
/// PDF reaches that line, and only the `pdf_log` unit test names it.
#[tokio::test]
async fn a_noncharacter_code_keeps_the_text_and_marks_it() {
    let got = extract_pdf(type0_pdf(None, "004100420043FDD0")).await;
    let (text, marks, notice) = kept_and_marked("a noncharacter", got);
    assert!(text.contains("ABC"), "{text}");
    assert_eq!(
        marks,
        TextMarks {
            chars_missing: true,
            no_char_map: true,
            part_unread: false
        }
    );
    assert!(notice.contains(CHARS_MISSING), "{notice}");
}

/// `document` 9080: an object with no `endobj` is read up to the next
/// object's header. Its text is kept, marked as maybe not all of the file.
#[tokio::test]
async fn an_object_without_its_end_keeps_the_text_and_marks_it() {
    let pdf = overwritten(
        one_page(b"BT /Fa 12 Tf 72 720 Td (Hello world) Tj ET", ""),
        b"/BaseFont /Helvetica >>\nendobj",
        b"/BaseFont /Helvetica >>",
    );
    let (text, marks, notice) = kept_and_marked("no endobj", extract_pdf(pdf).await);
    assert!(text.contains("Hello world"), "{text}");
    assert_eq!(
        marks,
        TextMarks {
            chars_missing: false,
            no_char_map: false,
            part_unread: true
        }
    );
    assert_eq!(notice, PART_UNREAD);
}

/// An object cut short inside its dictionary, with the next object's header
/// after it, is not an object with only its end missing: the file is refused.
/// The page object loses only its closing marks, so nothing else would
/// refuse the file if the reader took the open dictionary as whole.
#[tokio::test]
async fn an_object_cut_inside_its_dictionary_is_refused() {
    let pdf = overwritten(
        one_page(b"BT /Fa 12 Tf 72 720 Td (Hello world) Tj ET", ""),
        b"/Contents 5 0 R  >>\nendobj",
        b"/Contents 5 0 R",
    );
    let got = extract_pdf(pdf).await;
    assert!(matches!(got, Err(Refusal::DocumentNotReadWhole)), "{got:?}");
}

/// `fonts::font_dict` 1220: the character table inside an embedded TrueType
/// font cannot be read. The text is kept, marked as maybe inaccurate and as
/// maybe missing characters: with no table, pdf_oxide may read a code as
/// itself, and a control code as nothing, so a shown word can be lost.
#[tokio::test]
async fn a_font_whose_character_table_fails_keeps_the_text_and_marks_it() {
    // A font file that lists no tables at all.
    let no_tables = [0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    for (case, shown) in [("letters", "(Hello)"), ("control codes", "<010203>")] {
        let content =
            format!("BT /Fb 12 Tf 72 720 Td (beside) Tj ET BT /Fa 12 Tf 72 600 Td {shown} Tj ET");
        let pdf = extract::pdf_of(&[
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /Fa 4 0 R /Fb 8 0 R >> >> /Contents 5 0 R >>".to_vec(),
            b"<< /Type /Font /Subtype /TrueType /BaseFont /ABCDEF+Plain /FirstChar 32 /LastChar 33 /Widths [500 500] /FontDescriptor 6 0 R >>".to_vec(),
            extract::stream_obj("", content.as_bytes()),
            b"<< /Type /FontDescriptor /FontName /ABCDEF+Plain /Flags 4 /FontBBox [0 0 1000 1000] /ItalicAngle 0 /Ascent 800 /Descent -200 /CapHeight 700 /StemV 80 /FontFile2 7 0 R >>".to_vec(),
            extract::stream_obj("/Length1 12", &no_tables),
            b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
        ]);
        let (text, marks, notice) = kept_and_marked(case, extract_pdf(pdf).await);
        assert!(text.contains("beside"), "{case}: {text}");
        assert_eq!(text.contains("Hello"), case == "letters", "{case}: {text}");
        assert_eq!(
            marks,
            TextMarks {
                chars_missing: true,
                no_char_map: true,
                part_unread: false
            },
            "{case}"
        );
        assert!(notice.contains(CHARS_MISSING), "{case}: {notice}");
        assert!(notice.contains(NO_CHAR_MAP), "{case}: {notice}");
    }
}

/// A one-page PDF whose content stream is `content`, with `page` added to
/// the page's dictionary (font `Fa` in scope).
fn one_page(content: &[u8], page: &str) -> Vec<u8> {
    extract::pdf_of(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /Fa 4 0 R >> >> /Contents 5 0 R {page} >>").into_bytes(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
        extract::stream_obj("", content),
    ])
}

// Story 5.35: pdf_oxide 0.3.82 reports some losses only in its structured
// warnings, with no log record. Each one refuses unless it is listed as a
// mark or as no loss of text.

/// A page's `/Contents` streams together pass the expansion limit:
/// pdf_oxide 0.3.82 keeps what it read so far and says so only in a
/// structured warning. The file is refused, naming the page.
#[tokio::test]
async fn contents_streams_that_together_pass_the_limit_are_refused_naming_the_page() {
    let page = |contents: &str| {
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /Fa 3 0 R >> >> /Contents {contents} >>").into_bytes()
    };
    let pdf = extract::pdf_of(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [4 0 R 5 0 R] /Count 2 >>".to_vec(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
        page("6 0 R"),
        page("[6 0 R 7 0 R 7 0 R 8 0 R]"),
        extract::stream_obj("", b"BT /Fa 12 Tf 72 720 Td (visible) Tj ET"),
        extract::stream_obj("/Filter /FlateDecode", &extract::zlib_run(b' ', 40 << 20)),
        extract::stream_obj("", b"BT /Fa 12 Tf 72 700 Td (lost) Tj ET"),
    ]);
    let got = extract_pdf(pdf).await;
    assert!(
        matches!(got, Err(Refusal::PageNotReadWhole { page: 2 })),
        "{got:?}"
    );
}

/// Text too small to see is left out by pdf_oxide 0.3.82, again only a
/// structured warning: never whole text without a word about it.
#[tokio::test]
async fn text_left_out_for_its_size_refuses_the_file() {
    let got = extract_pdf(one_page(
        b"BT /Fa 12 Tf 72 720 Td (visible) Tj ET BT /Fa 0.001 Tf 72 700 Td (left out) Tj ET",
        "",
    ))
    .await;
    assert!(matches!(got, Err(Refusal::DocumentNotReadWhole)), "{got:?}");
}

/// Text outside the clipping path is not shown by a viewer. pdf_oxide 0.3.82
/// leaves it out by default and says nothing; it is kept, as before.
#[tokio::test]
async fn clipped_text_is_kept() {
    let got = extract_pdf(one_page(
        b"BT /Fa 12 Tf 72 720 Td (visible) Tj ET q 0 0 10 10 re W n BT /Fa 12 Tf 72 600 Td (clipped) Tj ET Q",
        "",
    ))
    .await;
    let text = whole("clipped text", got);
    assert!(
        text.contains("visible") && text.contains("clipped"),
        "{text}"
    );
}

/// The same for text a form draws outside its own box. pdf_oxide says it
/// kept it, in a structured warning: no loss, so the file is read whole.
#[tokio::test]
async fn text_outside_a_forms_box_is_kept() {
    let pdf = extract::pdf_of(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /Fa 4 0 R >> /XObject << /F 6 0 R >> >> /Contents 5 0 R >>".to_vec(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
        extract::stream_obj("", b"BT /Fa 12 Tf 72 720 Td (visible) Tj ET /F Do"),
        extract::stream_obj(
            "/Type /XObject /Subtype /Form /BBox [0 0 50 50] /Resources << /Font << /Fa 4 0 R >> >>",
            b"BT /Fa 12 Tf 72 600 Td (outside) Tj ET",
        ),
    ]);
    let text = whole("text outside a form's box", extract_pdf(pdf).await);
    assert!(
        text.contains("visible") && text.contains("outside"),
        "{text}"
    );
}

/// Text in a layer the file turns off, which a reader can switch on in a
/// viewer. pdf_oxide 0.3.82's `extract_text` leaves it out and says nothing;
/// it is kept, as before.
#[tokio::test]
async fn text_in_a_layer_that_is_off_is_kept() {
    const GROUP: &str = "<< /Type /OCG /Name (Layer) >>";
    const VIEW_OFF: &str =
        "<< /Type /OCG /Name (Layer) /Usage << /View << /ViewState /OFF >> >> >>";
    let marked = b"BT /Fa 12 Tf 72 720 Td (visible) Tj ET /OC /X BDC BT /Fa 12 Tf 72 600 Td (layered) Tj ET EMC";
    let drawn = b"BT /Fa 12 Tf 72 720 Td (visible) Tj ET /F Do";
    for (case, config, group, content) in [
        ("listed as off", "/OFF [6 0 R]", GROUP, &marked[..]),
        ("off unless listed", "/BaseState /OFF", GROUP, &marked[..]),
        (
            "off for viewing",
            "/AS [<< /Event /View /Category [/View] /OCGs [6 0 R] >>]",
            VIEW_OFF,
            &marked[..],
        ),
        ("a form in the layer", "/OFF [6 0 R]", GROUP, &drawn[..]),
    ] {
        let pdf = extract::pdf_of(&[
            format!("<< /Type /Catalog /Pages 2 0 R /OCProperties << /OCGs [6 0 R] /D << {config} >> >> >>").into_bytes(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /Fa 4 0 R >> /Properties << /X 6 0 R >> /XObject << /F 7 0 R >> >> /Contents 5 0 R >>".to_vec(),
            b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
            extract::stream_obj("", content),
            group.as_bytes().to_vec(),
            extract::stream_obj(
                "/Type /XObject /Subtype /Form /OC 6 0 R /BBox [0 0 612 792] /Resources << /Font << /Fa 4 0 R >> >>",
                b"BT /Fa 12 Tf 72 600 Td (layered) Tj ET",
            ),
        ]);
        let text = whole(case, extract_pdf(pdf).await);
        assert!(
            text.contains("visible") && text.contains("layered"),
            "{case}: {text}"
        );
    }
}

/// Text shown because a layer is off (`/AllOff`), which a viewer shows.
/// The library, with every layer on as the test above needs, leaves it out;
/// the file is mended first (story 5.37), so it is read, beside the text of
/// the layer that is off.
#[tokio::test]
async fn text_shown_while_a_layer_is_off_is_not_lost_without_a_word() {
    for (case, off) in [
        ("nothing in the layer", ""),
        ("the same letters", "(who owns this)"),
        ("the same words", "(shown)"),
    ] {
        let off = if off.is_empty() {
            String::new()
        } else {
            format!(" /OC /X BDC BT /Fa 12 Tf 72 500 Td {off} Tj ET EMC")
        };
        let pdf = extract::pdf_of(&[
            b"<< /Type /Catalog /Pages 2 0 R /OCProperties << /OCGs [6 0 R] /D << /OFF [6 0 R] >> >> >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /Fa 4 0 R >> /Properties << /M 7 0 R /X 6 0 R >> >> /Contents 5 0 R >>".to_vec(),
            b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
            extract::stream_obj(
                "",
                format!("BT /Fa 12 Tf 72 720 Td (visible) Tj ET /OC /M BDC BT /Fa 12 Tf 72 600 Td (shown) Tj ET EMC{off}").as_bytes(),
            ),
            b"<< /Type /OCG /Name (Layer) >>".to_vec(),
            b"<< /Type /OCMD /OCGs 6 0 R /P /AllOff >>".to_vec(),
        ]);
        let text = whole(case, extract_pdf(pdf).await);
        let shown = if case == "the same words" { 2 } else { 1 };
        assert_eq!(text.matches("shown").count(), shown, "{case}: {text}");
        let layered = case != "the same letters" || text.contains("who owns this");
        assert!(text.contains("visible") && layered, "{case}: {text}");
    }
}

/// A link with no usable target loses no text: read whole.
#[tokio::test]
async fn a_link_without_a_target_reads_whole() {
    let got = extract_pdf(one_page(
        b"BT /Fa 12 Tf 72 720 Td (visible) Tj ET",
        "/Annots [<< /Type /Annot /Subtype /Link /Rect [70 710 200 740] /A << /S /URI >> >>]",
    ))
    .await;
    let text = whole("link without a target", got);
    assert!(text.contains("visible"), "{text}");
}

/// A line repeated at the top of every page is part of the text.
#[tokio::test]
async fn a_running_head_is_kept_on_every_page() {
    let pages: Vec<Vec<u8>> = (1..=6)
        .map(|n| format!("BT /Fa 12 Tf 72 760 Td (Yearly report page {n}) Tj ET BT /Fa 12 Tf 72 500 Td (body words {n}) Tj ET").into_bytes())
        .collect();
    let mut objs = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [4 0 R 6 0 R 8 0 R 10 0 R 12 0 R 14 0 R] /Count 6 >>".to_vec(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
    ];
    for content in &pages {
        let stream = objs.len() + 2;
        objs.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /Fa 3 0 R >> >> /Contents {stream} 0 R >>").into_bytes());
        objs.push(extract::stream_obj("", content));
    }
    let text = whole("running head", extract_pdf(extract::pdf_of(&objs)).await);
    assert_eq!(text.matches("Yearly report").count(), 6, "{text}");
    assert_eq!(text.matches("body words").count(), 6, "{text}");
}

/// A page whose /Contents is a dictionary, not a stream: the same warning
/// marks the extract, and the missing-page check still names the page that
/// gave no text.
#[tokio::test]
async fn a_dictionary_page_content_is_marked_and_its_page_named() {
    let pdf = three_pages_with_middle(b"<< /Note (not a stream) >>".to_vec());
    match extract_pdf(pdf).await {
        Ok(
            ref e @ Extraction::PartialText {
                pages: 3,
                ref without_text,
                marks,
                ..
            },
        ) => {
            assert_eq!(without_text, &vec![2]);
            assert!(
                marks.part_unread && !marks.chars_missing && !marks.no_char_map,
                "{marks:?}"
            );
            let notice = e.notice().unwrap();
            assert!(notice.starts_with(PART_UNREAD), "{notice}");
            assert!(notice.contains("no text read from page 2 of 3"), "{notice}");
        }
        other => panic!("{other:?}"),
    }
}

/// The macOS licence in Hindi (its fonts have inline /Differences
/// encodings). With pdf_oxide 0.3.78 it carried the "part of the file" mark,
/// though its text was whole; 0.3.82 reads those encodings without the
/// warning, so it reads whole. Apple's PDF is never copied into the repo:
/// read from the system path when present (macOS), skipped where absent
/// (Linux CI).
#[tokio::test]
async fn the_hindi_licence_reads_whole() {
    let path = std::path::Path::new(
        "/Library/Documentation/License.lpdf/Contents/Resources/hi.lproj/License.pdf",
    );
    let Ok(pdf) = std::fs::read(path) else {
        eprintln!("skipped: {} is not present here", path.display());
        return;
    };
    let text = whole("Hindi licence", extract_pdf(pdf).await);
    let devanagari = |c: &char| ('\u{900}'..='\u{97f}').contains(c);
    assert!(
        text.chars().filter(devanagari).count() > 10_000,
        "its Devanagari is read"
    );
    assert!(!text.contains('\u{fffd}'), "no character is a stand-in");
}

/// The marks cross the wire checked: a child's partial answer with a mark
/// and no missing page is accepted; one with neither a mark nor a missing
/// page is refused (it would be whole text claiming to be partial).
#[tokio::test]
async fn a_child_answer_with_a_mark_and_no_missing_page_is_accepted() {
    let linked = Linked::new();
    linked.write("a.pdf", b"%PDF");
    let answer = |chars: bool, map: bool, unread: bool| {
        format!(
            r#"{{"ok":{{"PartialText":{{"text":"x","pages":2,"without_text":[],"marks":{{"chars_missing":{chars},"no_char_map":{map},"part_unread":{unread}}}}}}}}}"#
        )
    };
    for (chars, map, unread) in [
        (true, false, false),
        (false, true, false),
        (true, true, false),
        (false, false, true),
        (true, true, true),
    ] {
        let ex = Extractor::new(
            shell(&format!(
                "cat >/dev/null; printf '%s\\n' '{}'",
                answer(chars, map, unread)
            )),
            ExtractCaps::default(),
        );
        let got = ex
            .extract_file(&linked.root, "a.pdf", ExtractKind::PdfText)
            .await
            .unwrap_or_else(|e| panic!("{chars} {map} {unread}: {e:?}"));
        let Extraction::PartialText { marks, .. } = got else {
            panic!("{got:?}");
        };
        assert_eq!(
            marks,
            TextMarks {
                chars_missing: chars,
                no_char_map: map,
                part_unread: unread
            }
        );
    }
    let ex = Extractor::new(
        shell(&format!(
            "cat >/dev/null; printf '%s\\n' '{}'",
            answer(false, false, false)
        )),
        ExtractCaps::default(),
    );
    let err = ex
        .extract_file(&linked.root, "a.pdf", ExtractKind::PdfText)
        .await
        .unwrap_err();
    assert!(matches!(err, Refusal::ChildFailed { .. }), "{err:?}");
}
