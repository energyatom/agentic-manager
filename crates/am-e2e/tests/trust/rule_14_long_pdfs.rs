//! RULE-14, story 5.35 (DR-345; AD-13, AD-30): PDFs of more than 256 pages.
//!
//! From that length pdf_oxide 0.3.82 reads pages on threads of its own unless
//! told not to look for text the document repeats. The child's hard heap
//! limit holds for one thread only (docs/crate-notes/cap.md), so the child
//! tells it not to, and each page is read alone. Here: a long file reads
//! whole, a problem late in it is found while its own page is read, and the
//! heap limit, the time limit and the sandbox hold.
#![forbid(unsafe_code)]

#[path = "support/extract.rs"]
mod extract;

use std::time::{Duration, Instant};

use am_domain::UntrustedContent;
use am_extract::{ChildCommand, ExtractCaps, ExtractKind, Extraction, Extractor, Refusal};
use extract::{Linked, caps, extractor};

/// Past two times 128 pages, where the reader would start two threads.
const PAGES: usize = 300;

/// A PDF of [`PAGES`] pages. Page `n` (from 1) draws `content(n)`; the pages
/// it gives `None` share one stream, `shared`.
fn long_pdf(shared: Vec<u8>, content: impl Fn(usize) -> Option<Vec<u8>>) -> Vec<u8> {
    let kids: Vec<String> = (0..PAGES).map(|i| format!("{} 0 R", 5 + i)).collect();
    let mut objs = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        format!(
            "<< /Type /Pages /Kids [{}] /Count {PAGES} >>",
            kids.join(" ")
        )
        .into_bytes(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
        shared,
    ];
    let mut own = Vec::new();
    for n in 1..=PAGES {
        let stream = match content(n) {
            Some(body) => {
                own.push(body);
                4 + PAGES + own.len()
            }
            None => 4,
        };
        objs.push(
            format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /Fa 3 0 R >> >> /Contents {stream} 0 R >>")
                .into_bytes(),
        );
    }
    objs.extend(own);
    extract::pdf_of(&objs)
}

/// A page's stream that says its number.
fn words(n: usize) -> Vec<u8> {
    extract::stream_obj(
        "",
        format!("BT /Fa 12 Tf 72 720 Td (page {n} words) Tj ET").as_bytes(),
    )
}

async fn extract_with(ex: &Extractor, pdf: &[u8]) -> Result<Extraction, Refusal> {
    let linked = Linked::new();
    linked.write("long.pdf", pdf);
    ex.extract_file(&linked.root, "long.pdf", ExtractKind::PdfText)
        .await
}

/// Every page's words are there, once, in page order.
fn assert_whole(got: Result<Extraction, Refusal>) {
    let Ok(Extraction::Text(part)) = &got else {
        panic!("not whole text: {got:?}");
    };
    let UntrustedContent::Text(text) = part.content() else {
        panic!("{part:?}");
    };
    let pages: Vec<&str> = text.split('\u{c}').map(str::trim).collect();
    let expected: Vec<String> = (1..=PAGES).map(|n| format!("page {n} words")).collect();
    assert_eq!(pages, expected);
}

#[tokio::test]
async fn a_long_pdf_reads_whole() {
    let pdf = long_pdf(words(0), |n| Some(words(n)));
    assert_whole(extract_with(&extractor(caps()), &pdf).await);
}

/// The same inside the App Sandbox (macOS only: elsewhere it returns,
/// saying why).
#[tokio::test]
async fn a_long_pdf_reads_whole_in_the_sandbox() {
    if !cfg!(target_os = "macos") {
        eprintln!(
            "skipped: the App Sandbox is macOS only (AD-47); not supported on this platform yet"
        );
        return;
    }
    let helper = am_testkit::sandbox::helper_copy(
        std::path::Path::new(env!("CARGO_BIN_EXE_extract_child")),
        true,
    )
    .expect("the helper copy is made");
    let ex = Extractor::new(
        ChildCommand {
            program: helper.path.clone(),
            args: vec![am_extract::child::MODE.into()],
        },
        ExtractCaps::default(),
    );
    let pdf = long_pdf(words(0), |n| Some(words(n)));
    assert_whole(extract_with(&ex, &pdf).await);
}

/// Page 200 passes the operator cap. It is found while page 200 is read:
/// were pages read ahead, or the document read whole for its repeated text
/// first, an earlier page would be named.
#[tokio::test]
async fn a_problem_late_in_a_long_pdf_names_its_own_page() {
    let mut ops = b"q Q\n".repeat(600_000);
    ops.extend_from_slice(b"BT /Fa 12 Tf 72 720 Td (after the cap) Tj ET");
    let pdf = long_pdf(words(0), |n| {
        Some(if n == 200 {
            extract::stream_obj("", &ops)
        } else {
            words(n)
        })
    });
    let got = extract_with(&extractor(caps()), &pdf).await;
    assert!(
        matches!(got, Err(Refusal::PageNotDecoded { page: 200 })),
        "{got:?}"
    );
}

/// Page 200's text needs far more than the heap limit: that limit stops it,
/// with the parent's memory watch set far above it.
#[tokio::test]
async fn the_heap_limit_holds_on_a_long_pdf() {
    let heavy = extract::stream_obj(
        "/Filter /RunLengthDecode",
        &extract::long_string_content(60),
    );
    let pdf = long_pdf(words(0), |n| {
        Some(if n == 200 { heavy.clone() } else { words(n) })
    });
    let ex = extractor(ExtractCaps {
        max_child_memory: 2 << 30,
        ..caps()
    });
    let got = extract_with(&ex, &pdf).await;
    assert!(
        matches!(got, Err(Refusal::MemoryLimit { cap }) if cap == am_extract::CHILD_HEAP_LIMIT),
        "{got:?}"
    );
}

/// The time limit ends a long file that needs far longer (minutes), without
/// waiting for its pages.
#[tokio::test]
async fn the_time_limit_holds_on_a_long_pdf() {
    let slow = b"BT /Fa 12 Tf 72 720 Td (slow words) Tj ET\n".repeat(20_000);
    let pdf = long_pdf(extract::stream_obj("", &slow), |_| None);
    let ex = extractor(ExtractCaps {
        time_limit: Duration::from_secs(1),
        ..caps()
    });
    let started = Instant::now();
    let got = extract_with(&ex, &pdf).await;
    assert!(matches!(got, Err(Refusal::TimedOut { .. })), "{got:?}");
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "{:?}",
        started.elapsed()
    );
}
