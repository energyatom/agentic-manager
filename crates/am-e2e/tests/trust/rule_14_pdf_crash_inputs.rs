//! RULE-14, story 5.35 (DR-490; AD-13, AD-30): the PDFs that made the reader
//! panic in the first fuzz run, one hand-written file for each place in the
//! reader that crashed (`support/wrapped_headers.rs`). Each is read whole or
//! refused in words, in this process and through the real helper, and the
//! helper's parent goes on to read a good PDF. A load of a folder holding
//! one of them loads the good file beside it.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "support/extract.rs"]
mod extract;

#[path = "support/drop.rs"]
mod drop_rig;

#[path = "support/wrapped_headers.rs"]
mod wrapped_headers;

use am_domain::UntrustedContent;
use am_extract::{ExtractKind, Extraction, Output, Refusal};
use drop_rig::Env;
use extract::{Linked, caps, extractor, pdf_pages};
use wrapped_headers::{Case, cases};

/// The words `text` lacks, as a complaint.
fn missing(case: &Case, text: &str) -> Option<String> {
    let lost: Vec<_> = case.words.iter().filter(|w| !text.contains(*w)).collect();
    (!lost.is_empty()).then(|| format!("{}: read without {lost:?}", case.name))
}

/// `case` read in this process; `Err` if the reader panicked. A thread each:
/// a panic leaves the reader's per-thread list of the objects it is loading
/// as it was, and the next file trips over it.
fn read_here(case: &Case) -> std::thread::Result<Result<Output, Refusal>> {
    let pdf = case.pdf.clone();
    std::thread::spawn(move || am_extract::parse(ExtractKind::PdfText, &caps(), &pdf)).join()
}

#[test]
fn the_reader_panics_on_none_of_them() {
    let mut wrong = Vec::new();
    for case in cases() {
        wrong.extend(match read_here(&case) {
            Err(_) => Some(format!("{}: the reader panicked", case.name)),
            Ok(Ok(Output::Text { text, .. })) => missing(&case, &text),
            Ok(other) if case.reads => Some(format!("{}: not read: {other:?}", case.name)),
            // A page tree that counts no pages.
            Ok(Ok(Output::NoTextLayer { pages: 0, .. })) => None,
            Ok(Ok(other)) => Some(format!("{}: {other:?}", case.name)),
            Ok(Err(refused)) => refused
                .to_string()
                .is_empty()
                .then(|| format!("{}: refused without words", case.name)),
        });
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[tokio::test]
async fn the_helper_reads_or_refuses_each_and_then_reads_a_good_pdf() {
    let linked = Linked::new();
    linked.write("good.pdf", &pdf_pages(&["good"]));
    let extractor = extractor(caps());
    let mut wrong = Vec::new();
    for case in cases() {
        linked.write("case.pdf", &case.pdf);
        let got = extractor
            .extract_file(&linked.root, "case.pdf", ExtractKind::PdfText)
            .await;
        wrong.extend(match got {
            Ok(Extraction::Text(part)) => match part.content() {
                UntrustedContent::Text(t) => missing(&case, t),
                other => Some(format!("{}: {other:?}", case.name)),
            },
            other if case.reads => Some(format!("{}: not read: {other:?}", case.name)),
            Ok(Extraction::NoTextLayer { pages: 0, .. }) => None,
            // Also what the parent says of a helper whose reader panicked,
            // so the reader itself must have said it.
            Err(Refusal::Unreadable { .. })
                if !matches!(read_here(&case), Ok(Err(Refusal::Unreadable { .. }))) =>
            {
                Some(format!("{}: refused as unreadable", case.name))
            }
            Err(refused) => refused
                .to_string()
                .is_empty()
                .then(|| format!("{}: refused without words", case.name)),
            Ok(other) => Some(format!("{}: {other:?}", case.name)),
        });
        let good = extractor
            .extract_file(&linked.root, "good.pdf", ExtractKind::PdfText)
            .await;
        assert!(
            matches!(good, Ok(Extraction::Text(_))),
            "after {}: {good:?}",
            case.name
        );
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

fn named(name: &str) -> Vec<u8> {
    let found = cases().into_iter().find(|c| c.name == name);
    found.unwrap_or_else(|| panic!("no case {name}")).pdf
}

/// Whether a loaded record's text holds `word`.
fn loaded(env: &Env, word: &str) -> bool {
    env.records("drops").iter().any(|r| {
        r.text
            .as_ref()
            .is_some_and(|t| am_store::person_words(t).contains(word))
    })
}

/// A split header is no fault in the file, so both files are loaded.
#[tokio::test]
async fn a_folder_with_a_split_header_loads_both_files() {
    let env = Env::confirmed();
    env.put("drops", "split.pdf", &named("a page"));
    env.put("drops", "good.pdf", &pdf_pages(&["good"]));
    let ran = env.load("drops").await;
    assert!(loaded(&env, "good"), "{}", ran.all());
    assert!(loaded(&env, "kept"), "split.pdf is read: {}", ran.all());
    assert_eq!(ran.code, 0, "{}", ran.all());
}

/// One whose page tree is broken as well is still refused, for that reason:
/// the good file is loaded, the load ends as failed with one Failure item
/// naming the bad file, and that file stays in the folder.
#[tokio::test]
async fn a_folder_with_a_broken_page_tree_loads_the_good_file_and_names_the_bad_one() {
    let env = Env::confirmed();
    let bad = named("an unused object, when the page tree leads to no page");
    env.put("drops", "bad.pdf", &bad);
    env.put("drops", "good.pdf", &pdf_pages(&["good"]));
    let ran = env.load("drops").await;
    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(loaded(&env, "good"), "{}", ran.all());
    assert!(!loaded(&env, "kept"), "{}", ran.all());
    assert_eq!(env.names(&env.drop_dir("drops")), vec!["bad.pdf"]);
    let items = env.items(&ran.run_id());
    assert_eq!(items.len(), 1, "{items:?}");
    let words = items[0].body.words().to_string();
    assert!(words.contains("bad.pdf"), "{words}");
    assert!(!words.contains("good.pdf"), "{words}");
    assert!(
        words.contains("reported a problem"),
        "refused for its page tree, not because the reader panicked: {words}"
    );
}
