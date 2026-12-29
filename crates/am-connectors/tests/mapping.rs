//! A page's declared fields as rows (story 12.1, AD-39): which table gives
//! them, the page fields, the type check that cleans nothing, and words
//! that never repeat a value. Written before `mapping.rs`.
#![forbid(unsafe_code)]

use am_connectors::mapping::{Mapped, Mapping};
use am_domain::rows::{ColumnKind, ColumnSpec};
use am_domain::{PageCell, PageContent, PageTable};
use serde_json::{Value, json};

const URL: &str = "https://docs.example.org/dir/page";

fn column(id: &str, kind: ColumnKind, required: bool) -> ColumnSpec {
    ColumnSpec {
        id: id.into(),
        kind,
        required,
        values: match kind {
            ColumnKind::Status => vec!["new".into(), "done".into()],
            _ => vec![],
        },
    }
}

fn cell(text: &str) -> PageCell {
    PageCell {
        text: text.into(),
        link: None,
    }
}

fn table(headers: &[&str], rows: &[&[&str]]) -> PageTable {
    PageTable {
        headers: headers.iter().map(|h| h.to_string()).collect(),
        rows: rows
            .iter()
            .map(|r| r.iter().map(|c| cell(c)).collect())
            .collect(),
    }
}

fn page(tables: Vec<PageTable>) -> PageContent {
    PageContent {
        title: "A title".into(),
        markdown: "The words".into(),
        tables,
        links: vec![],
        base: None,
    }
}

fn mapping(columns: Vec<ColumnSpec>, pairs: &[(&str, &str)], key: &str) -> Mapping {
    Mapping::new(
        columns,
        pairs
            .iter()
            .map(|(c, f)| (c.to_string(), f.to_string()))
            .collect(),
        key.into(),
    )
    .unwrap()
}

fn rows(m: &Mapped) -> Vec<Value> {
    m.rows
        .iter()
        .map(|r| serde_json::from_str(&r.data_json).unwrap())
        .collect()
}

/// One column `v` of `kind`, given `text`: the stored value, or `None`
/// when the row is rejected.
fn typed(kind: ColumnKind, text: &str) -> Option<Value> {
    let m = mapping(
        vec![
            column("k", ColumnKind::Text, true),
            column("v", kind, false),
        ],
        &[("k", "K"), ("v", "V")],
        "k",
    );
    let got = m
        .apply(&page(vec![table(&["K", "V"], &[&["1", text]])]), URL)
        .unwrap();
    rows(&got).first().map(|r| r["v"].clone())
}

#[test]
fn the_first_table_with_every_header_gives_the_rows() {
    let m = mapping(
        vec![
            column("k", ColumnKind::Text, true),
            column("t", ColumnKind::Text, false),
        ],
        &[("k", "Ref"), ("t", "title")],
        "k",
    );
    // `title` is a page field, but the table's own header wins.
    let got = m
        .apply(
            &page(vec![
                table(&["Other"], &[&["x"]]),
                table(&["Ref", "title"], &[&["1", "in the table"]]),
                table(&["Ref"], &[&["2"]]),
            ]),
            URL,
        )
        .unwrap();
    // The first table that has every header that is not a page field.
    assert_eq!(rows(&got), [json!({"k": "1", "t": "in the table"})]);
    // With no such header the page field is used, on every row.
    let got = m
        .apply(&page(vec![table(&["Ref"], &[&["1"], &["2"]])]), URL)
        .unwrap();
    assert_eq!(rows(&got)[1], json!({"k": "2", "t": "A title"}));
}

#[test]
fn page_fields_alone_make_one_row() {
    let m = mapping(
        vec![
            column("u", ColumnKind::Url, true),
            column("b", ColumnKind::Text, false),
        ],
        &[("u", "url"), ("b", "text")],
        "u",
    );
    let got = m.apply(&page(vec![]), URL).unwrap();
    assert_eq!(rows(&got), [json!({"u": URL, "b": "The words"})]);
}

#[test]
fn a_page_with_no_such_table_is_refused_naming_the_headers() {
    let m = mapping(
        vec![column("k", ColumnKind::Text, true)],
        &[("k", "Ref")],
        "k",
    );
    let words = m
        .apply(&page(vec![table(&["Secret words"], &[])]), URL)
        .unwrap_err();
    assert!(words.contains("Ref"), "{words}");
    assert!(
        !words.contains("Secret"),
        "the page's words stay out: {words}"
    );
}

#[test]
fn values_are_checked_and_never_cleaned() {
    use ColumnKind::*;
    assert_eq!(typed(Integer, "12"), Some(json!(12)));
    assert_eq!(typed(Integer, "-3"), Some(json!(-3)));
    for bad in [
        "1,200",
        "12.0",
        "+4",
        "007",
        "12 kg",
        "9999999999999999999999",
    ] {
        assert_eq!(typed(Integer, bad), None, "{bad}");
    }
    assert_eq!(typed(Number, "1.5"), Some(json!(1.5)));
    for bad in ["1,5", "NaN", "inf", "$3", "1e999"] {
        assert_eq!(typed(Number, bad), None, "{bad}");
    }
    assert_eq!(typed(Boolean, "true"), Some(json!(true)));
    assert_eq!(typed(Boolean, "yes"), None);
    assert_eq!(typed(Date, "2026-12-29"), Some(json!("2026-12-29")));
    for bad in ["29/12/2026", "2026-13-01", "2026-02-30", "2026-1-1"] {
        assert_eq!(typed(Date, bad), None, "{bad}");
    }
    assert_eq!(
        typed(Datetime, "2026-12-29T10:00:00Z"),
        Some(json!("2026-12-29T10:00:00Z"))
    );
    assert_eq!(typed(Datetime, "2026-12-29 10:00"), None);
    assert_eq!(typed(Status, "new"), Some(json!("new")));
    assert_eq!(typed(Status, "New"), None);
    assert_eq!(typed(Json, "{\"a\":1}"), Some(json!({"a": 1})));
    assert_eq!(typed(Json, "{a}"), None);
    // An empty cell is an absent value, whatever the type.
    assert_eq!(typed(Integer, ""), Some(Value::Null));
}

/// A number a 64-bit float cannot hold as written is not one of the
/// column's values.
#[test]
fn a_number_is_never_rounded() {
    use ColumnKind::Number;
    assert_eq!(typed(Number, "0.1"), Some(json!(0.1)));
    assert_eq!(typed(Number, "0.000000123456789012345"), {
        Some(json!(0.000000123456789012345))
    });
    assert_eq!(typed(Number, "2.50"), Some(json!(2.5)));
    assert_eq!(typed(Number, "0.0"), Some(json!(0.0)));
    // Read and written by serde_json, twice, as a row is.
    for (text, value) in [("1.2e-30", 1.2e-30), ("966.0829750000000000", 966.082975)] {
        let read = typed(Number, text).unwrap().as_f64().unwrap();
        assert_eq!(read.to_bits(), f64::to_bits(value), "{text}");
        let inside = typed(ColumnKind::Json, &format!("[{text}]")).unwrap();
        assert_eq!(inside[0].as_f64().unwrap().to_bits(), value.to_bits());
    }
    for bad in ["12345678901234567.89", "0.1234567890123456789", "1e-400"] {
        assert_eq!(typed(Number, bad), None, "{bad}");
        let inside = format!(r#"{{"1":"0.1234567890123456789","n":[{bad}]}}"#);
        assert_eq!(typed(ColumnKind::Json, &inside), None, "{inside}");
    }
    let words = r#"{"a \"1e-400":"0.1234567890123456789","n":-1.5e3}"#;
    assert!(typed(ColumnKind::Json, words).is_some());
}

/// What one page can make the app hold is bounded: a row past the store's
/// size is left out before it is built, and so is an address made of a very
/// long `<base>`; a page of many large rows is refused.
#[test]
fn a_small_page_cannot_make_large_rows() {
    let m = mapping(
        vec![
            column("k", ColumnKind::Text, true),
            column("u", ColumnKind::Url, false),
            column("t", ColumnKind::Text, false),
        ],
        &[("k", "K"), ("u", "U"), ("t", "title")],
        "k",
    );
    let keys: Vec<String> = (0..3_000).map(|n| n.to_string()).collect();
    let many = |title: usize, base: Option<String>| {
        let mut p = page(vec![PageTable {
            headers: vec!["K".into(), "U".into()],
            rows: keys
                .iter()
                .map(|k| {
                    let link = PageCell {
                        text: "x".into(),
                        link: Some("x".into()),
                    };
                    vec![cell(k), link]
                })
                .collect(),
        }]);
        p.title = "t".repeat(title);
        p.base = base;
        m.apply(&p, URL)
    };
    let long = many(70_000, None).unwrap();
    assert!(long.rows.is_empty());
    assert_eq!(long.rejected.len(), 3_000);
    assert!(long.rejected[0].contains("64 KiB"), "{}", long.rejected[0]);

    let base = format!("https://docs.example.org/{}/", "a".repeat(10_000));
    let based = many(5, Some(base)).unwrap();
    assert!(based.rows.is_empty());
    assert!(based.rejected[0].contains("`u`"), "{}", based.rejected[0]);

    // 3,000 rows of 30 KB each: each is small enough, all of them are not.
    let refused = many(30_000, None).unwrap_err();
    assert!(refused.contains("64 MiB"), "{refused}");
}

#[test]
fn a_url_takes_the_cells_link_made_absolute() {
    let m = mapping(
        vec![
            column("k", ColumnKind::Text, true),
            column("u", ColumnKind::Url, false),
        ],
        &[("k", "K"), ("u", "L")],
        "k",
    );
    let with = |text: &str, link: Option<&str>, base: Option<&str>| {
        let mut p = page(vec![table(&["K", "L"], &[&["1", text]])]);
        p.tables[0].rows[0][1].link = link.map(String::from);
        p.base = base.map(String::from);
        rows(&m.apply(&p, URL).unwrap())
            .first()
            .map(|r| r["u"].clone())
    };
    assert_eq!(
        with("words", Some("next"), None),
        Some(json!("https://docs.example.org/dir/next"))
    );
    assert_eq!(
        with("words", Some("/top"), None),
        Some(json!("https://docs.example.org/top"))
    );
    assert_eq!(
        with("words", Some("next"), Some("https://cdn.example.org/a/")),
        Some(json!("https://cdn.example.org/a/next"))
    );
    assert_eq!(
        with("https://x.example/", None, None),
        Some(json!("https://x.example/"))
    );
    for bad in [
        "javascript:alert(1)",
        "data:text/html,x",
        "file:///etc/passwd",
        "mailto:a@b.example",
    ] {
        assert_eq!(with("words", Some(bad), None), None, "{bad}");
        assert_eq!(
            with("words", Some("x"), Some(bad)).map(|v| v.to_string().contains("alert")),
            Some(false)
        );
    }
    assert_eq!(with("just words", None, None), None);
}

#[test]
fn a_bad_row_is_named_by_number_column_and_type_only() {
    let m = mapping(
        vec![
            column("k", ColumnKind::Text, true),
            column("n", ColumnKind::Integer, false),
        ],
        &[("k", "K"), ("n", "N")],
        "k",
    );
    let got = m
        .apply(
            &page(vec![table(
                &["K", "N"],
                &[&["1", "canary-value"], &["", "2"], &["3"], &["4", "4"]],
            )]),
            URL,
        )
        .unwrap();
    assert_eq!(rows(&got), [json!({"k": "3"}), json!({"k": "4", "n": 4})]);
    assert_eq!(got.rejected.len(), 2);
    assert!(got.rejected[0].contains("row 1"));
    assert!(got.rejected[0].contains("`n`"));
    assert!(got.rejected[0].contains("integer"));
    assert!(got.rejected[1].contains("row 2") && got.rejected[1].contains("`k`"));
    assert!(!got.rejected.join(" ").contains("canary"));
}

/// The same content hashes the same whatever the mapping's order, and the
/// key is the key column's value as JSON.
#[test]
fn a_rows_hash_is_of_its_mapped_content() {
    let columns = || {
        vec![
            column("k", ColumnKind::Text, true),
            column("t", ColumnKind::Text, false),
        ]
    };
    let p = page(vec![table(&["K", "T", "Views"], &[&["1", "a", "10"]])]);
    let a = mapping(columns(), &[("k", "K"), ("t", "T")], "k")
        .apply(&p, URL)
        .unwrap();
    let b = mapping(columns(), &[("t", "T"), ("k", "K")], "k")
        .apply(&p, URL)
        .unwrap();
    assert_eq!(a.rows[0].sha256, b.rows[0].sha256);
    assert_eq!(a.rows[0].key_json, "\"1\"");
    // A column nobody mapped changes nothing.
    let p = page(vec![table(&["K", "T", "Views"], &[&["1", "a", "11"]])]);
    let c = mapping(columns(), &[("k", "K"), ("t", "T")], "k")
        .apply(&p, URL)
        .unwrap();
    assert_eq!(a.rows[0].sha256, c.rows[0].sha256);
}

#[test]
fn a_mapping_that_cannot_work_is_refused() {
    let columns = || {
        vec![
            column("k", ColumnKind::Text, true),
            column("t", ColumnKind::Text, true),
        ]
    };
    let new = |pairs: &[(&str, &str)], key: &str| {
        Mapping::new(
            columns(),
            pairs
                .iter()
                .map(|(c, f)| (c.to_string(), f.to_string()))
                .collect(),
            key.into(),
        )
        .map(|_| ())
    };
    assert!(new(&[("k", "K"), ("t", "T")], "k").is_ok());
    assert!(
        new(&[("t", "T")], "k").unwrap_err().contains("`k`"),
        "the key is not mapped"
    );
    assert!(
        new(&[("k", "K"), ("x", "X")], "k")
            .unwrap_err()
            .contains("`x`")
    );
    assert!(
        new(&[("k", "K")], "k").unwrap_err().contains("`t`"),
        "a required column"
    );
}
