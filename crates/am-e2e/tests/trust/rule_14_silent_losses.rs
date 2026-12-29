//! RULE-14, story 5.37 (DR-499, DR-500, DR-501; AD-13, AD-30): the text the
//! PDF library leaves out without a word is read, or the file is refused in
//! words (`support/silent_losses.rs`), through the real helper.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "support/extract.rs"]
mod extract;

#[path = "support/silent_losses.rs"]
mod silent_losses;

use am_domain::UntrustedContent;
use am_extract::{ExtractKind, Extraction, Refusal};
use extract::{Linked, caps, extractor};
use silent_losses::{cases, ordinary, unended_form};

async fn read(linked: &Linked, pdf: &[u8]) -> Result<Extraction, Refusal> {
    linked.write("case.pdf", pdf);
    extractor(caps())
        .extract_file(&linked.root, "case.pdf", ExtractKind::PdfText)
        .await
}

/// The text of a file read whole.
fn whole(got: &Result<Extraction, Refusal>) -> Option<&str> {
    match got {
        Ok(Extraction::Text(part)) => match part.content() {
            UntrustedContent::Text(text) => Some(text),
            _ => None,
        },
        _ => None,
    }
}

#[tokio::test]
async fn text_the_library_drops_is_read_or_the_file_is_refused() {
    let linked = Linked::new();
    let mut wrong = Vec::new();
    for case in cases() {
        let got = read(&linked, &case.pdf).await;
        let right = match (case.refused, &got) {
            (None, _) => whole(&got).is_some_and(|t| t.contains("visible") && t.contains("kept")),
            // Owner, 2026-12-29: a refusal names its reason in plain words.
            (Some(why), Err(refusal)) => {
                refusal.to_string() == format!("the file was refused: {why}; nothing was kept")
            }
            (Some(_), Ok(_)) => false,
        };
        if !right {
            wrong.push(format!("{}: {got:?}", case.name));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// What the library says about an object is still heard when it is mended.
#[tokio::test]
async fn a_mended_object_keeps_its_mark() {
    let linked = Linked::new();
    match read(&linked, &unended_form()).await {
        Ok(Extraction::PartialText { marks, .. }) => assert!(marks.part_unread),
        other => panic!("not marked: {other:?}"),
    }
}

/// Files near the ones above that lose nothing read as they always did.
#[tokio::test]
async fn ordinary_files_near_the_cases_read_as_before() {
    let linked = Linked::new();
    for (name, pdf, text) in ordinary() {
        let got = read(&linked, &pdf).await;
        assert_eq!(whole(&got), Some(text), "{name}: {got:?}");
    }
}

/// The file is mended in memory only: a read never writes to a linked file.
#[tokio::test]
async fn a_mended_file_is_not_changed_on_disk() {
    let linked = Linked::new();
    for case in cases() {
        let _ = read(&linked, &case.pdf).await;
        let on_disk = std::fs::read(linked.inside().join("case.pdf")).unwrap();
        assert!(on_disk == case.pdf, "{}: the file changed", case.name);
    }
}
