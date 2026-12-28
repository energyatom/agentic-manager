//! RULE-14 trust test, the extract child's hard heap cap (DR-345, AD-30;
//! owner 2026-12-13: "set a hard heap cap in the extract child. ... an
//! allocation failure, crash or kill of the child is reported as \"file
//! refused\" with a clear message, never as partial success").
//!
//! The memory watchdog is set far above the child's heap limit here, so
//! what stops a file that passes every limit of pdf_oxide's (one page whose
//! text needs gigabytes of records) is the heap limit inside the child,
//! before the memory is touched.
//!
//! The other bombs reached the heap limit with pdf_oxide 0.3.78. 0.3.82
//! stops them itself, in the stream: its decompression limit now covers LZW,
//! RunLength, Brotli, filter chains and a page's `/Contents` streams taken
//! together, and it no longer keeps every page's decoded bytes. Each is
//! still refused in words (or, when its pages truly hold no text, says so).
//!
//! Every way the child can die is a worded refusal with no text. Image
//! filters are not decoded on the text path at all. The child binary these
//! tests start declares the same allocator and limit as `agentic` does.
#![forbid(unsafe_code)]

#[path = "support/extract.rs"]
mod extract;

use std::time::{Duration, Instant};

use am_extract::{ExtractCaps, ExtractKind, Extraction, Extractor, Refusal};
use extract::{Linked, caps, extractor, shell};

/// The extract child's heap limit (DR-345).
const HEAP_LIMIT: u64 = 512 << 20;
/// The memory watchdog, out of the heap limit's way.
const WATCHDOG_AWAY: u64 = 2 << 30;
/// Just under the default 64 MiB Flate limit: each stream decodes whole.
const UNDER_FLATE: u64 = 60 << 20;

/// The parent is still up: the same extractor reads a small text file.
async fn still_up(ex: &Extractor, linked: &Linked) {
    linked.write("ok.txt", b"still here");
    let got = ex
        .extract_file(&linked.root, "ok.txt", ExtractKind::Text)
        .await
        .expect("a small text file extracts after a refusal");
    assert!(matches!(got, Extraction::Text(_)), "{got:?}");
}

/// A refusal reads as one: the file was refused and nothing was kept.
fn assert_worded(case: &str, err: &Refusal) {
    let words = err.to_string();
    assert!(words.contains("file was refused"), "{case}: {words}");
    assert!(words.contains("nothing was kept"), "{case}: {words}");
}

/// Extract `pdf` with the default caps and the watchdog out of the way: it
/// ends quickly, a refusal is worded, and the parent stays up.
async fn run(case: &str, pdf: Vec<u8>) -> Result<Extraction, Refusal> {
    assert!(pdf.len() as u64 <= caps().max_input_bytes, "{case}: input");
    let linked = Linked::new();
    linked.write("bomb.pdf", &pdf);
    let ex = extractor(ExtractCaps {
        max_child_memory: WATCHDOG_AWAY,
        ..caps()
    });
    let started = Instant::now();
    let got = ex
        .extract_file(&linked.root, "bomb.pdf", ExtractKind::PdfText)
        .await;
    if let Err(err) = &got {
        assert_worded(case, err);
    }
    assert!(
        started.elapsed() < Duration::from_secs(25),
        "{case}: {:?}",
        started.elapsed()
    );
    still_up(&ex, &linked).await;
    got
}

/// Pages that decode to nothing but spaces hold no text, and saying so is
/// right. Should the file cost too much time or memory first, it is refused:
/// macOS counts blocks the child has freed as resident for a while, so the
/// watchdog may stop there what the heap limit lets pass.
fn assert_no_text_or_stopped(case: &str, got: Result<Extraction, Refusal>, all: u32) {
    match got {
        Ok(Extraction::NoTextLayer { pages, .. }) => assert_eq!(pages, all, "{case}"),
        Err(Refusal::MemoryLimit { .. } | Refusal::TimedOut { .. }) => {}
        other => panic!("{case}: {other:?}"),
    }
}

/// One page object per entry of `contents` (each the page's `/Contents`
/// value), with the stream objects `streams` after them.
fn pdf_with_pages(contents: &[String], streams: &[Vec<u8>]) -> Vec<u8> {
    let first_page = 3;
    let first_stream = first_page + contents.len();
    let kids: Vec<String> = (0..contents.len())
        .map(|i| format!("{} 0 R", first_page + i))
        .collect();
    let mut objs = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        format!(
            "<< /Type /Pages /Kids [{}] /Count {} >>",
            kids.join(" "),
            contents.len()
        )
        .into_bytes(),
    ];
    for c in contents {
        // `S<n>` names the n-th stream (from 0).
        let mut value = c.clone();
        for n in (0..streams.len()).rev() {
            value = value.replace(&format!("S{n}"), &format!("{} 0 R", first_stream + n));
        }
        objs.push(
            format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents {value} >>")
                .into_bytes(),
        );
    }
    objs.extend(streams.iter().cloned());
    extract::pdf_of(&objs)
}

fn flate_spaces() -> Vec<u8> {
    extract::stream_obj(
        "/Filter /FlateDecode",
        &extract::zlib_run(b' ', UNDER_FLATE),
    )
}

/// A file that passes no limit of pdf_oxide's and still needs far more than
/// the heap limit: only the heap limit stops it.
#[tokio::test]
async fn a_page_whose_text_needs_too_much_memory_is_refused_at_the_heap_limit() {
    let got = run("one long string", extract::pdf_long_string(60)).await;
    let Err(err @ Refusal::MemoryLimit { cap: HEAP_LIMIT }) = &got else {
        panic!("{got:?}");
    };
    assert!(err.to_string().contains("memory limit"), "{err}");
}

#[tokio::test]
async fn many_streams_each_under_the_limit_give_no_text() {
    let contents: Vec<String> = (0..12).map(|i| format!("S{i}")).collect();
    let streams: Vec<Vec<u8>> = (0..12).map(|_| flate_spaces()).collect();
    let got = run("many streams", pdf_with_pages(&contents, &streams)).await;
    assert_no_text_or_stopped("many streams", got, 12);
}

#[tokio::test]
async fn pages_sharing_one_stream_give_no_text() {
    let contents: Vec<String> = (0..40).map(|_| "S0".to_string()).collect();
    let got = run(
        "shared stream",
        pdf_with_pages(&contents, &[flate_spaces()]),
    )
    .await;
    assert_no_text_or_stopped("shared stream", got, 40);
}

#[tokio::test]
async fn a_long_contents_array_is_refused_naming_its_page() {
    let array = format!("[{}]", vec!["S0"; 20].join(" "));
    let got = run(
        "long /Contents",
        pdf_with_pages(&[array], &[flate_spaces()]),
    )
    .await;
    assert!(
        matches!(got, Err(Refusal::PageNotReadWhole { page: 1 })),
        "{got:?}"
    );
}

#[tokio::test]
async fn lzw_runlength_and_brotli_are_refused_naming_the_page() {
    let lzw = extract::lzw_bomb(400_000);
    let rl = extract::runlength_bomb(12 << 20);
    let br = extract::brotli_bomb(48);
    for (case, filter, data) in [
        ("LZW", "/LZWDecode", &lzw),
        ("RunLength", "/RunLengthDecode", &rl),
        ("Brotli", "/BrotliDecode", &br),
    ] {
        let stream = extract::stream_obj(&format!("/Filter {filter}"), data);
        let got = run(case, pdf_with_pages(&["S0".into()], &[stream])).await;
        assert!(
            matches!(got, Err(Refusal::PageNotDecoded { page: 1 })),
            "{case}: {got:?}"
        );
    }
}

#[tokio::test]
async fn filter_chains_are_refused_naming_the_page() {
    let lzw = extract::zlib_stored(&extract::lzw_bomb(400_000));
    let rl = extract::zlib_stored(&extract::runlength_bomb(12 << 20));
    let br = extract::zlib_stored(&extract::brotli_bomb(48));
    for (case, filter, data) in [
        ("Flate then LZW", "[/FlateDecode /LZWDecode]", &lzw),
        (
            "Flate then RunLength",
            "[/FlateDecode /RunLengthDecode]",
            &rl,
        ),
        ("Flate then Brotli", "[/FlateDecode /BrotliDecode]", &br),
    ] {
        let stream = extract::stream_obj(&format!("/Filter {filter}"), data);
        let got = run(case, pdf_with_pages(&["S0".into()], &[stream])).await;
        assert!(
            matches!(got, Err(Refusal::PageNotDecoded { page: 1 })),
            "{case}: {got:?}"
        );
    }
}

#[tokio::test]
async fn an_lzw_bomb_in_a_form_or_the_xref_stream_is_refused() {
    let lzw = extract::lzw_bomb(400_000);
    for (case, pdf) in [
        (
            "Form XObject",
            extract::pdf_form_filtered("/LZWDecode", &lzw),
        ),
        (
            "xref stream, decoded at open",
            extract::pdf_xref_stream("/LZWDecode", &lzw),
        ),
    ] {
        let got = run(case, pdf).await;
        assert!(
            matches!(got, Err(Refusal::DocumentNotReadWhole)),
            "{case}: {got:?}"
        );
    }
}

/// Every way the child can end without a whole answer and a clean exit is
/// a refusal that says the file was refused and nothing was kept, with no
/// text from the child; an answer followed by a crash or a bad exit is
/// refused too, never taken as a partial success.
#[tokio::test]
async fn every_child_death_is_a_refused_file_with_no_text() {
    let linked = Linked::new();
    linked.write("a.txt", b"x");
    let answer = r#"{"ok":{"Text":{"text":"leaked words","encoding":"utf-8"}}}"#;
    let cases = [
        // `\006`: the child's mark that it read its input and began on
        // the file (PR 184, question 2); a death after it is the file's.
        ("abort", "cat >/dev/null; printf '\\006'; kill -ABRT $$".to_string()),
        (
            "panic exit",
            "cat >/dev/null; printf '\\006'; echo \"thread 'main' panicked at x.rs:1:1\" >&2; exit 101".into(),
        ),
        ("SIGKILL", "cat >/dev/null; printf '\\006'; kill -KILL $$".into()),
        ("non-zero exit", "cat >/dev/null; printf '\\006'; exit 3".into()),
        ("empty answer", "cat >/dev/null; exit 0".into()),
        (
            "cut answer",
            "cat >/dev/null; printf '{\"ok\":{\"Text\":{\"text\":\"leaked'".into(),
        ),
        (
            "answer, then abort",
            format!("cat >/dev/null; printf '%s\\n' '{answer}'; kill -ABRT $$"),
        ),
        (
            "answer, then SIGKILL",
            format!("cat >/dev/null; printf '%s\\n' '{answer}'; kill -KILL $$"),
        ),
        (
            "answer, then exit 3",
            format!("cat >/dev/null; printf '%s\\n' '{answer}'; exit 3"),
        ),
    ];
    for (case, script) in cases {
        let ex = Extractor::new(shell(&script), caps());
        let err = ex
            .extract_file(&linked.root, "a.txt", ExtractKind::Text)
            .await
            .expect_err(case);
        assert!(
            matches!(err, Refusal::ChildFailed { .. }),
            "{case}: {err:?}"
        );
        assert_worded(case, &err);
        assert!(!err.to_string().contains("leaked"), "{case}: {err}");
    }
    still_up(&extractor(caps()), &linked).await;
}

/// Owner, 2026-12-14 (PR 184, question 2): a child that died before it
/// began on the file (killed at start, its heap limit not set, an exit
/// before it read its input) is a start failure, not the file's: a
/// `NotStarted` refusal that says so, with no text, and nothing kept.
#[tokio::test]
async fn a_child_that_died_before_it_began_is_not_blamed_on_the_file() {
    let linked = Linked::new();
    linked.write("a.txt", b"x");
    for (case, script) in [
        ("SIGKILL at start", "kill -KILL $$"),
        ("abort at start", "kill -ABRT $$"),
        ("exit before reading", "exit 5"),
        (
            "read, then SIGKILL before the mark",
            "cat >/dev/null; kill -KILL $$",
        ),
    ] {
        let ex = Extractor::new(shell(script), caps());
        let err = ex
            .extract_file(&linked.root, "a.txt", ExtractKind::Text)
            .await
            .expect_err(case);
        assert!(matches!(err, Refusal::NotStarted { .. }), "{case}: {err:?}");
        let words = err.to_string();
        assert!(words.contains("before it began"), "{case}: {words}");
        assert!(words.contains("nothing was kept"), "{case}: {words}");
        assert!(!words.contains("file was refused"), "{case}: {words}");
    }
    still_up(&extractor(caps()), &linked).await;
}

/// A child that died on an allocation past its heap limit (Rust's own
/// last words on stderr, then SIGABRT) is the memory limit, worded.
#[tokio::test]
async fn an_allocation_failure_is_the_memory_limit_in_words() {
    let linked = Linked::new();
    linked.write("a.txt", b"x");
    let ex = Extractor::new(
        shell(
            "cat >/dev/null; echo 'memory allocation of 1073741824 bytes failed' >&2; kill -ABRT $$",
        ),
        caps(),
    );
    let err = ex
        .extract_file(&linked.root, "a.txt", ExtractKind::Text)
        .await
        .unwrap_err();
    assert!(
        matches!(err, Refusal::MemoryLimit { cap } if cap == HEAP_LIMIT),
        "{err:?}"
    );
    assert_worded("allocation failure", &err);
    // The same words on stderr without the abort are not believed.
    let ex = Extractor::new(
        shell(
            "cat >/dev/null; printf '\\006'; echo 'memory allocation of 1 bytes failed' >&2; exit 3",
        ),
        caps(),
    );
    let err = ex
        .extract_file(&linked.root, "a.txt", ExtractKind::Text)
        .await
        .unwrap_err();
    assert!(matches!(err, Refusal::ChildFailed { .. }), "{err:?}");
    still_up(&extractor(caps()), &linked).await;
}

/// A minimal baseline JPEG whose frame header claims 65,500 x 65,500
/// pixels: decoding it would need about 4 GiB.
fn huge_jpeg() -> Vec<u8> {
    let mut j = vec![0xFF, 0xD8];
    j.extend_from_slice(&[0xFF, 0xDB, 0x00, 0x43, 0x00]);
    j.extend_from_slice(&[1u8; 64]);
    j.extend_from_slice(&[
        0xFF, 0xC0, 0x00, 0x0B, 0x08, 0xFF, 0xDC, 0xFF, 0xDC, 0x01, 0x01, 0x11, 0x00,
    ]);
    for class in [0x00u8, 0x10] {
        j.extend_from_slice(&[0xFF, 0xC4, 0x00, 0x14, class, 0x01]);
        j.extend_from_slice(&[0u8; 15]);
        j.push(0x00);
    }
    j.extend_from_slice(&[0xFF, 0xDA, 0x00, 0x08, 0x01, 0x01, 0x00, 0x00, 0x3F, 0x00]);
    j.extend_from_slice(&[0u8; 16]);
    j.extend_from_slice(&[0xFF, 0xD9]);
    j
}

/// Image filters are never decoded on the text path (pdf_oxide 0.3.82:
/// text extraction skips image XObjects and inline images): an image that
/// would take gigabytes to decode is not a refusal, whatever its filter.
/// A version bump that starts decoding them fails here.
#[tokio::test]
async fn image_filters_are_not_decoded_on_the_text_path() {
    let jpeg = huge_jpeg();
    let junk = vec![0x5Au8; 4096];
    let images = [
        ("DCT", "/DCTDecode", jpeg.as_slice()),
        ("JPX", "/JPXDecode", junk.as_slice()),
        ("JBIG2", "/JBIG2Decode", junk.as_slice()),
        (
            "CCITT",
            "/CCITTFaxDecode /DecodeParms << /K -1 /Columns 65000 /Rows 65000 >>",
            junk.as_slice(),
        ),
    ];
    let font = b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec();
    for (case, filter, data) in images {
        // XObject image, drawn beside some text.
        let content = extract::stream_obj(
            "",
            b"BT /Fa 12 Tf 72 720 Td (words) Tj ET q 612 0 0 792 0 0 cm /Im Do Q",
        );
        let image = extract::stream_obj(
            &format!(
                "/Type /XObject /Subtype /Image /Width 65000 /Height 65000 /ColorSpace /DeviceGray /BitsPerComponent 8 /Filter {filter}"
            ),
            data,
        );
        let pdf = extract::pdf_of(&[
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /Fa 6 0 R >> /XObject << /Im 5 0 R >> >> /Contents 4 0 R >>".to_vec(),
            content,
            image,
            font.clone(),
        ]);
        assert_text_read(&format!("{case} image XObject"), pdf).await;
        // Inline image in the content stream.
        let short = filter
            .replace("/DCTDecode", "/DCT")
            .replace("/CCITTFaxDecode", "/CCF")
            .replace("/DecodeParms", "/DP");
        let mut ops = format!(
            "BT /Fa 12 Tf 72 720 Td (words) Tj ET BI /W 65000 /H 65000 /BPC 8 /CS /G /F {short} ID "
        )
        .into_bytes();
        ops.extend_from_slice(data);
        ops.extend_from_slice(b"\nEI");
        let pdf = extract::pdf_of(&[
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /Fa 5 0 R >> >> /Contents 4 0 R >>".to_vec(),
            extract::stream_obj("", &ops),
            font.clone(),
        ]);
        assert_text_read(&format!("{case} inline image"), pdf).await;
    }
}

/// The page's text is read: not a refusal, not the watchdog.
async fn assert_text_read(case: &str, pdf: Vec<u8>) {
    let linked = Linked::new();
    linked.write("img.pdf", &pdf);
    let ex = extractor(ExtractCaps {
        max_child_memory: WATCHDOG_AWAY,
        ..caps()
    });
    match ex
        .extract_file(&linked.root, "img.pdf", ExtractKind::PdfText)
        .await
    {
        Ok(Extraction::Text(part)) => match part.content() {
            am_domain::UntrustedContent::Text(t) => assert!(t.contains("words"), "{case}: {t}"),
            other => panic!("{case}: {other:?}"),
        },
        other => panic!("{case}: {other:?}"),
    }
}

/// The hand-built Flate and Brotli bombs are valid streams, so a refusal
/// above is a limit, not a decode error: the same bombs, small
/// enough to fit, decode whole (16 MiB of zero bytes: no text, not
/// refused), and a 60 MiB Flate stream of spaces decodes whole too.
#[tokio::test]
async fn the_bombs_decode_when_they_fit() {
    let linked = Linked::new();
    let ex = extractor(ExtractCaps {
        max_child_memory: WATCHDOG_AWAY,
        ..caps()
    });
    for (case, stream) in [
        (
            "Brotli, one meta-block",
            extract::stream_obj("/Filter /BrotliDecode", &extract::brotli_bomb(1)),
        ),
        (
            "Flate then Brotli, one meta-block",
            extract::stream_obj(
                "/Filter [/FlateDecode /BrotliDecode]",
                &extract::zlib_stored(&extract::brotli_bomb(1)),
            ),
        ),
        ("Flate, 60 MiB of spaces", flate_spaces()),
    ] {
        linked.write("fits.pdf", &pdf_with_pages(&["S0".into()], &[stream]));
        let got = ex
            .extract_file(&linked.root, "fits.pdf", ExtractKind::PdfText)
            .await;
        assert!(
            matches!(got, Ok(Extraction::NoTextLayer { pages: 1, .. })),
            "{case}: {got:?}"
        );
    }
}
