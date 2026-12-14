//! Story 4.16 trust test (AD-13, AD-30, DR-345): inside the App Sandbox
//! the extract helper still does its one job over stdio, its hard heap
//! limit still stops a bomb, and it is signed with exactly one
//! entitlement, `com.apple.security.app-sandbox` (no inherit, no network).
//! The helper is am-e2e's `extract_child` (the same body as
//! `agentic-extract`), ad hoc signed as `xtask sign-helpers` signs it
//! (`am_testkit::sandbox`). macOS only: elsewhere each test returns,
//! saying why.
#![forbid(unsafe_code)]

#[path = "support/extract.rs"]
mod extract;

use std::path::{Path, PathBuf};

use am_domain::UntrustedContent;
use am_extract::{ChildCommand, ExtractCaps, ExtractKind, Extraction, Extractor, Refusal};
use extract::Linked;

const APP_SANDBOX: &str = "com.apple.security.app-sandbox";

fn skip() -> bool {
    if cfg!(target_os = "macos") {
        return false;
    }
    eprintln!("skipped: the App Sandbox is macOS only (AD-47); not supported on this platform yet");
    true
}

fn helper(signed: bool) -> am_testkit::sandbox::HelperCopy {
    am_testkit::sandbox::helper_copy(Path::new(env!("CARGO_BIN_EXE_extract_child")), signed)
        .expect("the helper copy is made")
}

fn extractor(helper: &Path, caps: ExtractCaps) -> Extractor {
    Extractor::new(
        ChildCommand {
            program: PathBuf::from(helper),
            args: vec![am_extract::child::MODE.into()],
        },
        caps,
    )
}

fn text(got: &Extraction) -> String {
    match got {
        Extraction::Text(part) | Extraction::PartialText { text: part, .. } => {
            match part.content() {
                UntrustedContent::Text(t) => t.clone(),
                other => panic!("{other:?}"),
            }
        }
        other => panic!("{other}"),
    }
}

#[tokio::test]
async fn a_pdf_passed_over_stdio_still_extracts_in_the_sandbox() {
    if skip() {
        return;
    }
    let linked = Linked::new();
    linked.write("sample.pdf", &extract::fixture_pdf(false));
    let signed = helper(true);
    let inside = extractor(&signed.path, ExtractCaps::default())
        .extract_file(&linked.root, "sample.pdf", ExtractKind::PdfText)
        .await
        .expect("the sandboxed helper extracts the PDF");
    let outside = extract::extractor(ExtractCaps::default())
        .extract_file(&linked.root, "sample.pdf", ExtractKind::PdfText)
        .await
        .expect("the unsandboxed helper extracts the PDF");
    assert!(!text(&inside).trim().is_empty());
    assert_eq!(text(&inside), text(&outside));
}

#[tokio::test]
async fn the_heap_limit_still_stops_a_bomb_in_the_sandbox() {
    if skip() {
        return;
    }
    let lzw = extract::lzw_bomb(400_000);
    let stream = extract::stream_obj("/Filter /LZWDecode", &lzw);
    let pdf = extract::pdf_of(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R >>".to_vec(),
        stream,
    ]);
    let linked = Linked::new();
    linked.write("bomb.pdf", &pdf);
    let signed = helper(true);
    // The memory watchdog out of the way: only the child's own heap limit
    // can stop it.
    let caps = ExtractCaps {
        max_child_memory: 2 << 30,
        ..ExtractCaps::default()
    };
    let ex = extractor(&signed.path, caps);
    let err = ex
        .extract_file(&linked.root, "bomb.pdf", ExtractKind::PdfText)
        .await
        .expect_err("the bomb is refused");
    assert!(
        matches!(err, Refusal::MemoryLimit { cap } if cap == am_extract::CHILD_HEAP_LIMIT),
        "{err:?}"
    );
    // The same sandboxed helper still reads a small file afterwards.
    linked.write("ok.txt", b"still here");
    let got = ex
        .extract_file(&linked.root, "ok.txt", ExtractKind::Text)
        .await
        .expect("a small file extracts after the refusal");
    assert_eq!(text(&got), "still here");
}

#[test]
fn the_helper_is_signed_with_the_app_sandbox_entitlement_alone() {
    if skip() {
        return;
    }
    let signed = helper(true);
    assert_eq!(
        am_testkit::sandbox::entitlement_keys(&signed.path).unwrap(),
        vec![APP_SANDBOX.to_string()]
    );
    // The entitlements file `xtask sign-helpers` signs with holds that one
    // key, set to true, and nothing else.
    let file = std::fs::read_to_string(am_testkit::sandbox::entitlements()).unwrap();
    assert_eq!(file.matches("<key>").count(), 1, "{file}");
    assert!(
        file.contains(&format!("<key>{APP_SANDBOX}</key>")),
        "{file}"
    );
    assert!(!file.contains("inherit"), "{file}");
    assert!(!file.contains("network"), "{file}");
    // The unsigned control has none.
    let control = helper(false);
    assert_eq!(
        am_testkit::sandbox::entitlement_keys(&control.path).unwrap(),
        Vec::<String>::new()
    );
}
