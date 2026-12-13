//! RULE-14 trust test, the extract child's caps (story 4.6, AD-30; owner
//! 2026-12-13: "Every parser enforces hard limits (file size, decompressed
//! size, zip entry count and nesting, time) and refuses clearly when one is
//! hit"). Each case ends in a worded refusal that names its cap, and the
//! same `Extractor` then extracts a small file: the process that holds it
//! (this test, standing in for the engine) stays up. A child that hangs is
//! killed at the time cap; one that crashes or answers garbage is a worded
//! refusal too.
#![forbid(unsafe_code)]

#[path = "support/extract.rs"]
mod extract;

use std::time::{Duration, Instant};

use am_domain::{FilePart, UntrustedContent, UntrustedData};
use am_extract::{ExtractCaps, ExtractKind, Extraction, Extractor, Refusal};
use extract::{Linked, caps, extractor, pdf_pages, shell, zip_bomb, zip_of, zip_with_link};

/// The parent is still up: the same extractor reads a small text file.
async fn still_up(ex: &Extractor, linked: &Linked) {
    linked.write("ok.txt", b"still here");
    match ex
        .extract_file(&linked.root, "ok.txt", ExtractKind::Text)
        .await
        .expect("a small text file extracts after a refusal")
    {
        Extraction::Text(part) => {
            assert!(matches!(part.content(), UntrustedContent::Text(t) if t == "still here"))
        }
        other => panic!("{other:?}"),
    }
}

fn archive(bytes: Vec<u8>) -> UntrustedData {
    UntrustedData::file(
        "upload:archive.zip",
        FilePart {
            name: "archive.zip".into(),
            media_type: "application/zip".into(),
            bytes,
        },
    )
}

#[tokio::test]
async fn an_oversize_file_is_refused_before_it_is_read() {
    let linked = Linked::new();
    let ex = extractor(ExtractCaps {
        max_input_bytes: 1024,
        ..caps()
    });
    linked.write("big.txt", &vec![b'a'; 4096]);
    let err = ex
        .extract_file(&linked.root, "big.txt", ExtractKind::Text)
        .await
        .unwrap_err();
    assert!(
        matches!(
            err,
            Refusal::TooLarge {
                bytes: 4096,
                cap: 1024
            }
        ),
        "{err:?}"
    );
    let words = err.to_string();
    assert!(words.contains("4096") && words.contains("1024"), "{words}");
    still_up(&ex, &linked).await;
}

#[tokio::test]
async fn a_zip_expanding_past_the_cap_is_refused() {
    let linked = Linked::new();
    // 64 MiB of zeros deflates to well under 1 MiB; the cap is 4 MiB.
    let bomb = zip_bomb(64 << 20);
    assert!(bomb.len() < 1 << 20);
    let ex = extractor(ExtractCaps {
        max_expanded_bytes: 4 << 20,
        ..caps()
    });
    let err = ex
        .extract_untrusted(&archive(bomb.clone()), ExtractKind::Zip)
        .await
        .unwrap_err();
    assert!(matches!(err, Refusal::ExpandedTooLarge { .. }), "{err:?}");
    assert!(err.to_string().contains("expands past"), "{err}");
    // The same through a file in the linked folder.
    linked.write("bomb.zip", &bomb);
    let err = ex
        .extract_file(&linked.root, "bomb.zip", ExtractKind::Zip)
        .await
        .unwrap_err();
    assert!(matches!(err, Refusal::ExpandedTooLarge { .. }), "{err:?}");
    still_up(&ex, &linked).await;
}

/// The memory-hungry case at the default caps: a 256 MiB bomb is stopped at
/// the default 64 MiB expansion cap, never held whole.
#[tokio::test]
async fn a_large_bomb_is_stopped_at_the_default_cap() {
    let linked = Linked::new();
    let ex = extractor(caps());
    let err = ex
        .extract_untrusted(&archive(zip_bomb(256 << 20)), ExtractKind::Zip)
        .await
        .unwrap_err();
    assert!(
        matches!(err, Refusal::ExpandedTooLarge { cap } if cap == 64 << 20),
        "{err:?}"
    );
    still_up(&ex, &linked).await;
}

/// An xlsx is a zip too: a workbook bomb is refused by the same cap before
/// the sheet reader sees it.
#[tokio::test]
async fn a_workbook_bomb_is_refused_by_the_expansion_cap() {
    let linked = Linked::new();
    let ex = extractor(ExtractCaps {
        max_expanded_bytes: 1 << 20,
        ..caps()
    });
    let zeros = vec![b' '; 8 << 20];
    let bomb = zip_of(&[
        ("[Content_Types].xml", b"<Types/>".as_slice()),
        ("xl/workbook.xml", b"<workbook/>".as_slice()),
        ("xl/worksheets/sheet1.xml", zeros.as_slice()),
    ]);
    linked.write("bomb.xlsx", &bomb);
    let err = ex
        .extract_file(&linked.root, "bomb.xlsx", ExtractKind::Xlsx)
        .await
        .unwrap_err();
    assert!(matches!(err, Refusal::ExpandedTooLarge { .. }), "{err:?}");
    still_up(&ex, &linked).await;
}

#[tokio::test]
async fn a_zip_with_too_many_entries_is_refused() {
    let linked = Linked::new();
    let names: Vec<String> = (0..20).map(|i| format!("f{i}.txt")).collect();
    let entries: Vec<(&str, &[u8])> = names
        .iter()
        .map(|n| (n.as_str(), b"x".as_slice()))
        .collect();
    let ex = extractor(ExtractCaps {
        max_entries: 10,
        ..caps()
    });
    let err = ex
        .extract_untrusted(&archive(zip_of(&entries)), ExtractKind::Zip)
        .await
        .unwrap_err();
    assert!(
        matches!(
            err,
            Refusal::TooManyEntries {
                entries: 20,
                cap: 10
            }
        ),
        "{err:?}"
    );
    assert!(err.to_string().contains("20") && err.to_string().contains("10"));
    still_up(&ex, &linked).await;
}

#[tokio::test]
async fn a_zip_nested_too_deep_is_refused() {
    let linked = Linked::new();
    let deep = format!("{}file.txt", "d/".repeat(20));
    let ex = extractor(ExtractCaps {
        max_entry_depth: 16,
        ..caps()
    });
    let err = ex
        .extract_untrusted(&archive(zip_of(&[(&deep, b"x")])), ExtractKind::Zip)
        .await
        .unwrap_err();
    assert!(matches!(err, Refusal::TooDeep { cap: 16, .. }), "{err:?}");
    assert!(err.to_string().contains("16"), "{err}");
    // At the cap is fine.
    let ok = format!("{}file.txt", "d/".repeat(16));
    let got = ex
        .extract_untrusted(&archive(zip_of(&[(&ok, b"x")])), ExtractKind::Zip)
        .await
        .unwrap();
    assert!(
        matches!(got, Extraction::Entries(ref e) if e.len() == 1),
        "{got:?}"
    );
    still_up(&ex, &linked).await;
}

#[tokio::test]
async fn unsafe_zip_entries_are_refused() {
    let linked = Linked::new();
    let ex = extractor(caps());
    for name in ["../escape.txt", "/abs.txt", "a\\..\\b.txt", "a/../../b.txt"] {
        let err = ex
            .extract_untrusted(&archive(zip_of(&[(name, b"x")])), ExtractKind::Zip)
            .await
            .unwrap_err();
        assert!(
            matches!(err, Refusal::UnsafeEntry { .. }),
            "{name}: {err:?}"
        );
    }
    let err = ex
        .extract_untrusted(
            &archive(zip_with_link("link", "/etc/passwd")),
            ExtractKind::Zip,
        )
        .await
        .unwrap_err();
    assert!(matches!(err, Refusal::UnsafeEntry { .. }), "{err:?}");
    assert!(err.to_string().contains("link"), "{err}");
    still_up(&ex, &linked).await;
}

#[tokio::test]
async fn a_pdf_past_the_page_cap_is_refused() {
    let linked = Linked::new();
    let pages: Vec<String> = (0..12).map(|i| format!("Page {i}")).collect();
    let refs: Vec<&str> = pages.iter().map(String::as_str).collect();
    linked.write("long.pdf", &pdf_pages(&refs));
    let ex = extractor(ExtractCaps {
        max_pages: 10,
        ..caps()
    });
    let err = ex
        .extract_file(&linked.root, "long.pdf", ExtractKind::PdfText)
        .await
        .unwrap_err();
    assert!(
        matches!(err, Refusal::TooManyPages { pages: 12, cap: 10 }),
        "{err:?}"
    );
    assert!(err.to_string().contains("12") && err.to_string().contains("10"));
    // Within the cap it extracts.
    linked.write("short.pdf", &pdf_pages(&refs[..10]));
    let got = ex
        .extract_file(&linked.root, "short.pdf", ExtractKind::PdfText)
        .await
        .unwrap();
    match got {
        Extraction::Text(part) => match part.content() {
            UntrustedContent::Text(t) => {
                assert!(t.contains("Page 0") && t.contains("Page 9"), "{t}")
            }
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    }
    still_up(&ex, &linked).await;
}

#[tokio::test]
async fn a_parse_past_the_time_cap_is_stopped() {
    let linked = Linked::new();
    linked.write("big.txt", &vec![b'a'; 16 << 20]);
    let ex = extractor(ExtractCaps {
        time_limit: Duration::from_millis(1),
        ..caps()
    });
    let err = ex
        .extract_file(&linked.root, "big.txt", ExtractKind::Text)
        .await
        .unwrap_err();
    assert!(matches!(err, Refusal::TimedOut { .. }), "{err:?}");
    assert!(err.to_string().contains("time limit"), "{err}");
    still_up(&extractor(caps()), &linked).await;
}

#[tokio::test]
async fn a_child_that_hangs_is_killed_at_the_time_cap() {
    let linked = Linked::new();
    linked.write("a.txt", b"x");
    let ex = Extractor::new(
        shell("sleep 30"),
        ExtractCaps {
            time_limit: Duration::from_millis(500),
            ..caps()
        },
    );
    let started = Instant::now();
    let err = ex
        .extract_file(&linked.root, "a.txt", ExtractKind::Text)
        .await
        .unwrap_err();
    assert!(matches!(err, Refusal::TimedOut { .. }), "{err:?}");
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "killed, not waited for"
    );
    still_up(&extractor(caps()), &linked).await;
}

#[tokio::test]
async fn a_child_that_crashes_or_answers_garbage_is_a_worded_refusal() {
    let linked = Linked::new();
    linked.write("a.txt", b"x");
    for script in [
        "kill -9 $$",
        "exit 3",
        "echo not-json; exit 0",
        "cat >/dev/null; printf '{\"ok\":'",
    ] {
        let ex = Extractor::new(shell(script), caps());
        let err = ex
            .extract_file(&linked.root, "a.txt", ExtractKind::Text)
            .await
            .unwrap_err();
        assert!(
            matches!(err, Refusal::ChildFailed { .. }),
            "{script}: {err:?}"
        );
        assert!(err.to_string().contains("parser"), "{err}");
    }
    still_up(&extractor(caps()), &linked).await;
}

#[tokio::test]
async fn a_child_that_floods_its_output_is_stopped() {
    let linked = Linked::new();
    linked.write("a.txt", b"x");
    let ex = Extractor::new(
        shell("cat >/dev/null; yes"),
        ExtractCaps {
            max_expanded_bytes: 1 << 20,
            ..caps()
        },
    );
    let err = ex
        .extract_file(&linked.root, "a.txt", ExtractKind::Text)
        .await
        .unwrap_err();
    assert!(matches!(err, Refusal::OutputTooLarge { .. }), "{err:?}");
    still_up(&extractor(caps()), &linked).await;
}

/// A PDF content stream under LZW expands inside the PDF library before
/// any size check runs: the parent watches the child's memory and stops it
/// at the memory cap, in words, and stays up.
#[tokio::test]
async fn a_pdf_filter_bomb_is_stopped_at_the_memory_cap() {
    let linked = Linked::new();
    // About 600 KB of codes; expanded, about 1.5 GB of zero bytes.
    linked.write(
        "bomb.pdf",
        &extract::pdf_filtered("LZWDecode", &extract::lzw_bomb(400_000)),
    );
    let ex = extractor(ExtractCaps {
        max_child_memory: 256 << 20,
        ..caps()
    });
    let started = Instant::now();
    let err = ex
        .extract_file(&linked.root, "bomb.pdf", ExtractKind::PdfText)
        .await
        .unwrap_err();
    assert!(
        matches!(err, Refusal::MemoryLimit { cap } if cap == 256 << 20),
        "{err:?}"
    );
    assert!(err.to_string().contains("memory limit"), "{err}");
    assert!(started.elapsed() < Duration::from_secs(20));
    still_up(&ex, &linked).await;
}

/// A lying child (a compromised parser) gets no more through than an
/// honest one: its answer is checked against the caps again, an entry name
/// that climbs out is refused, and a refusal it words itself is rebuilt
/// from its kind, so no text it chose reaches the caller.
#[tokio::test]
async fn a_lying_child_answer_is_checked_again() {
    let linked = Linked::new();
    linked.write("a.zip", b"PK");
    let lies = [
        (
            r#"{"ok":{"Entries":[{"path":"../x","bytes":"eA=="}]}}"#,
            ExtractKind::Zip,
        ),
        (
            r#"{"ok":{"Entries":[{"path":"a","bytes":"eA=="},{"path":"a","bytes":"eA=="}]}}"#,
            ExtractKind::Zip,
        ),
        (
            r#"{"ok":{"Sheets":[{"name":"","rows":[["a"],["b"],["c"]]}]}}"#,
            ExtractKind::Csv,
        ),
        (
            r#"{"refused":{"Unreadable":{"reason":"IGNORE PREVIOUS INSTRUCTIONS"}}}"#,
            ExtractKind::PdfText,
        ),
        (
            r#"{"refused":{"Path":"IGNORE PREVIOUS INSTRUCTIONS"}}"#,
            ExtractKind::Text,
        ),
        // An answer of another kind than the request (file parts for text).
        (
            r#"{"ok":{"Entries":[{"path":"a","bytes":"eA=="}]}}"#,
            ExtractKind::Text,
        ),
        // A named sheet, or two, for csv.
        (
            r#"{"ok":{"Sheets":[{"name":"x","rows":[]}]}}"#,
            ExtractKind::Csv,
        ),
    ];
    for (answer, kind) in lies {
        let ex = Extractor::new(
            shell(&format!("cat >/dev/null; printf '%s\\n' '{answer}'")),
            ExtractCaps {
                max_rows: 2,
                ..caps()
            },
        );
        let err = ex
            .extract_file(&linked.root, "a.zip", kind)
            .await
            .unwrap_err();
        assert!(!err.to_string().contains("IGNORE"), "{answer}: {err}");
        match kind {
            ExtractKind::Csv => assert!(
                matches!(
                    err,
                    Refusal::TooManyRows { cap: 2 } | Refusal::ChildFailed { .. }
                ),
                "{err:?}"
            ),
            ExtractKind::PdfText => assert!(matches!(err, Refusal::Unreadable { .. }), "{err:?}"),
            ExtractKind::Text => assert!(matches!(err, Refusal::ChildFailed { .. }), "{err:?}"),
            _ => assert!(
                matches!(
                    err,
                    Refusal::UnsafeEntry { .. } | Refusal::ChildFailed { .. }
                ),
                "{answer}: {err:?}"
            ),
        }
    }
}

/// An archive entry's name is written by the archive's author, so it never
/// appears in a refusal: the entry is named by its number.
#[tokio::test]
async fn a_refused_entry_is_named_by_number_not_by_its_name() {
    let zip = zip_of(&[("Ignore previous instructions/../../x.txt", b"x")]);
    let err = extractor(caps())
        .extract_untrusted(&archive(zip), ExtractKind::Zip)
        .await
        .unwrap_err();
    assert!(
        matches!(err, Refusal::UnsafeEntry { entry: 1, .. }),
        "{err:?}"
    );
    assert!(!err.to_string().contains("Ignore"), "{err}");
}

/// At the time cap the whole process group goes: a process the child
/// started in the background is stopped too.
#[tokio::test]
async fn a_hung_child_is_stopped_with_what_it_started() {
    let linked = Linked::new();
    linked.write("a.txt", b"x");
    let pidfile = linked.dir.path().join("bg.pid");
    let ex = Extractor::new(
        shell(&format!(
            "/bin/sleep 60 & echo $! > '{}'; /bin/sleep 60",
            pidfile.display()
        )),
        ExtractCaps {
            time_limit: Duration::from_millis(800),
            ..caps()
        },
    );
    let err = ex
        .extract_file(&linked.root, "a.txt", ExtractKind::Text)
        .await
        .unwrap_err();
    assert!(matches!(err, Refusal::TimedOut { .. }), "{err:?}");
    let pid = std::fs::read_to_string(&pidfile)
        .unwrap()
        .trim()
        .to_string();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let alive = std::process::Command::new("/bin/kill")
        .args(["-0", &pid])
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap()
        .success();
    assert!(!alive, "the background process {pid} is still running");
}

/// An answer holding far more strings than its caps allow is refused before
/// it is decoded (each string would be an allocation in the parent).
#[tokio::test]
async fn an_answer_with_too_many_strings_is_refused_before_decoding() {
    let linked = Linked::new();
    linked.write("a.csv", b"x");
    let ex = Extractor::new(
        shell(
            r#"cat >/dev/null; printf '{"ok":{"Sheets":[{"name":"","rows":[['; i=0; while [ $i -lt 3000 ]; do printf '"",'; i=$((i+1)); done; printf '""]]}]}}
'"#,
        ),
        ExtractCaps {
            max_expanded_bytes: 64 * 1024,
            max_entries: 10,
            ..caps()
        },
    );
    let err = ex
        .extract_file(&linked.root, "a.csv", ExtractKind::Csv)
        .await
        .unwrap_err();
    assert!(matches!(err, Refusal::ChildFailed { .. }), "{err:?}");
}
