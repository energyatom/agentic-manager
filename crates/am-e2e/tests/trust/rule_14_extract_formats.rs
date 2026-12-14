//! RULE-14 trust test, what the extract child reads (story 4.6, AD-30): a
//! public-domain two-column PDF's text layer, a scanned PDF's "no text
//! layer" (a result, not an error), Windows-1252 text decoded to UTF-8, csv
//! and tsv rows, and xlsx rows through calamine's xlsx reader only (an
//! `.xls`, `.xlsb` or `.ods` is refused before calamine sees it). Every
//! extraction is `UntrustedData` labelled with its file and hash.
#![forbid(unsafe_code)]

#[path = "support/extract.rs"]
mod extract;

use am_domain::{FilePart, UntrustedContent, UntrustedData};
use am_extract::{ExtractKind, Extraction, Refusal, sheet_rows};
use extract::{Linked, caps, extractor, fixture_pdf, ods, xls_header, xlsb, xlsx, zip_of};

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest;
    hex::encode(sha2::Sha256::digest(bytes))
}

fn text(e: &Extraction) -> &str {
    match e {
        Extraction::Text(part) => match part.content() {
            UntrustedContent::Text(t) => t,
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_public_domain_two_column_pdf_extracts_through_the_child() {
    let linked = Linked::new();
    let bytes = fixture_pdf(false);
    linked.write("address.pdf", &bytes);
    let got = extractor(caps())
        .extract_file(&linked.root, "address.pdf", ExtractKind::PdfText)
        .await
        .unwrap();
    let t = text(&got);
    for phrase in [
        "Four score and seven years ago",
        "created equal",
        "can long endure",
        "great battle-field",
        "we should do this",
        "consecrate this ground",
    ] {
        assert!(t.contains(phrase), "missing {phrase:?} in {t:?}");
    }
    // The left column reads whole before the right one.
    assert!(
        t.find("can long endure").unwrap() < t.find("We are met").unwrap(),
        "{t}"
    );
    let Extraction::Text(part) = &got else {
        unreachable!()
    };
    assert_eq!(
        part.label(),
        format!("file:work/address.pdf@{}", sha256_hex(&bytes))
    );
}

#[tokio::test]
async fn a_scanned_pdf_has_no_text_layer_as_a_result() {
    let linked = Linked::new();
    linked.write("scan.pdf", &fixture_pdf(true));
    let got = extractor(caps())
        .extract_file(&linked.root, "scan.pdf", ExtractKind::PdfText)
        .await
        .expect("no text layer is a result, not an error");
    assert!(
        matches!(got, Extraction::NoTextLayer { pages: 1, .. }),
        "{got:?}"
    );
    assert_eq!(got.to_string(), "no text layer");
}

#[tokio::test]
async fn a_damaged_pdf_is_a_worded_refusal() {
    let linked = Linked::new();
    linked.write("bad.pdf", b"%PDF-1.4\n this is not a pdf at all");
    let err = extractor(caps())
        .extract_file(&linked.root, "bad.pdf", ExtractKind::PdfText)
        .await
        .unwrap_err();
    assert!(matches!(err, Refusal::Unreadable { .. }), "{err:?}");
}

#[tokio::test]
async fn windows_1252_text_decodes_to_utf8() {
    let linked = Linked::new();
    linked.write("old.txt", b"caf\xe9 \x93quoted\x94 \x80 5");
    let got = extractor(caps())
        .extract_file(&linked.root, "old.txt", ExtractKind::Text)
        .await
        .unwrap();
    assert_eq!(text(&got), "café “quoted” € 5");
}

#[tokio::test]
async fn utf8_and_bom_text_stay_as_written() {
    let linked = Linked::new();
    linked.write("u.md", "# Größe — ok\n".as_bytes());
    linked.write("bom.txt", b"\xef\xbb\xbfhello");
    linked.write("u16.txt", b"\xff\xfeh\x00i\x00");
    let ex = extractor(caps());
    for (f, want) in [
        ("u.md", "# Größe — ok\n"),
        ("bom.txt", "hello"),
        ("u16.txt", "hi"),
    ] {
        let got = ex
            .extract_file(&linked.root, f, ExtractKind::Text)
            .await
            .unwrap();
        assert_eq!(text(&got), want, "{f}");
    }
}

#[tokio::test]
async fn binary_bytes_are_not_text() {
    let linked = Linked::new();
    linked.write("blob.txt", b"ab\x00\x00cd");
    let err = extractor(caps())
        .extract_file(&linked.root, "blob.txt", ExtractKind::Text)
        .await
        .unwrap_err();
    assert!(matches!(err, Refusal::NotText), "{err:?}");
}

#[tokio::test]
async fn csv_and_tsv_become_untrusted_rows() {
    let linked = Linked::new();
    linked.write("a.csv", b"name,count\n\"Smith, J\",3\nLe\xf3n,4\n");
    linked.write("a.tsv", b"name\tcount\nx\t1\n");
    let ex = extractor(caps());
    let got = ex
        .extract_file(&linked.root, "a.csv", ExtractKind::Csv)
        .await
        .unwrap();
    let Extraction::Sheets(sheets) = got else {
        panic!("{got:?}")
    };
    assert_eq!(sheets.len(), 1);
    assert!(sheets[0].label().starts_with("file:work/a.csv@"));
    assert_eq!(
        sheet_rows(&sheets[0]).unwrap(),
        vec![
            vec!["name".to_string(), "count".into()],
            vec!["Smith, J".into(), "3".into()],
            vec!["León".into(), "4".into()],
        ]
    );
    let got = ex
        .extract_file(&linked.root, "a.tsv", ExtractKind::Tsv)
        .await
        .unwrap();
    let Extraction::Sheets(sheets) = got else {
        panic!("{got:?}")
    };
    assert_eq!(sheet_rows(&sheets[0]).unwrap()[1], vec!["x", "1"]);
}

#[tokio::test]
async fn rows_past_the_row_cap_are_refused() {
    let linked = Linked::new();
    let mut body = String::new();
    for i in 0..50 {
        body.push_str(&format!("{i},x\n"));
    }
    linked.write("many.csv", body.as_bytes());
    let err = extractor(am_extract::ExtractCaps {
        max_rows: 10,
        ..caps()
    })
    .extract_file(&linked.root, "many.csv", ExtractKind::Csv)
    .await
    .unwrap_err();
    assert!(matches!(err, Refusal::TooManyRows { cap: 10 }), "{err:?}");
}

#[tokio::test]
async fn xlsx_rows_come_through_the_xlsx_reader() {
    let linked = Linked::new();
    linked.write("t.xlsx", &xlsx(&[&["name", "count"], &["alpha", "3"]]));
    let got = extractor(caps())
        .extract_file(&linked.root, "t.xlsx", ExtractKind::Xlsx)
        .await
        .unwrap();
    let Extraction::Sheets(sheets) = got else {
        panic!("{got:?}")
    };
    assert_eq!(sheets.len(), 1);
    assert!(
        sheets[0].label().ends_with("#sheet=Items"),
        "{}",
        sheets[0].label()
    );
    assert_eq!(
        sheet_rows(&sheets[0]).unwrap(),
        vec![vec!["name", "count"], vec!["alpha", "3"]]
    );
}

/// calamine 0.40.0 has no feature that turns its xls, xlsb and ods readers
/// off, so the child checks the package before calamine sees it.
#[tokio::test]
async fn xls_xlsb_and_ods_are_refused_before_the_sheet_reader() {
    let linked = Linked::new();
    linked.write("old.xls", &xls_header());
    linked.write("bin.xlsb", &xlsb());
    linked.write("doc.ods", &ods());
    linked.write("plain.zip", &zip_of(&[("a.txt", b"x")]));
    let ex = extractor(caps());
    for f in ["old.xls", "bin.xlsb", "doc.ods", "plain.zip"] {
        let err = ex
            .extract_file(&linked.root, f, ExtractKind::Xlsx)
            .await
            .unwrap_err();
        assert!(matches!(err, Refusal::NotXlsx), "{f}: {err:?}");
        assert!(err.to_string().contains(".xlsx"), "{err}");
    }
}

#[tokio::test]
async fn zip_entries_are_untrusted_files_and_nested_archives_stay_closed() {
    let inner = zip_of(&[("deep.txt", b"inner")]);
    let outer = zip_of(&[("a/one.txt", b"one"), ("inner.zip", &inner), ("b/", b"")]);
    let data = UntrustedData::file(
        "upload:pack.zip",
        FilePart {
            name: "pack.zip".into(),
            media_type: "application/zip".into(),
            bytes: outer,
        },
    );
    let got = extractor(caps())
        .extract_untrusted(&data, ExtractKind::Zip)
        .await
        .unwrap();
    let Extraction::Entries(entries) = got else {
        panic!("{got:?}")
    };
    let names: Vec<(String, Vec<u8>)> = entries
        .iter()
        .map(|e| match e.content() {
            UntrustedContent::File(f) => (f.name.clone(), f.bytes.clone()),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        names,
        vec![
            ("a/one.txt".to_string(), b"one".to_vec()),
            ("inner.zip".into(), inner)
        ]
    );
    assert_eq!(entries[0].label(), "upload:pack.zip!a/one.txt");
}

#[tokio::test]
async fn text_from_bytes_needs_a_file_part() {
    let err = extractor(caps())
        .extract_untrusted(&UntrustedData::text("x", "y"), ExtractKind::Zip)
        .await
        .unwrap_err();
    assert!(matches!(err, Refusal::NotAFile { .. }), "{err:?}");
}
