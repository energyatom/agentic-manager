//! Story 5.35 (DR-490): hand-written PDFs for the crash the first fuzz run
//! found. An object header may be split over lines, and a comment may stand
//! inside it: `2 0 %<byte>` then `obj` on the next line. pdf_oxide 0.3.78
//! cut that text at a fixed distance before `obj`, inside the non-ASCII
//! character, and panicked. One PDF per place in the reader that loads the
//! object, so each of the ten call paths the run crashed on has its own.
//! Written by hand from the shape of the bug; no fuzz input is copied here.
#![allow(dead_code)]

pub struct Case {
    pub name: &'static str,
    pub pdf: Vec<u8>,
    /// Every word the document shows: a text extract holds them all.
    pub words: &'static [&'static str],
    /// Read whole by pdf_oxide 0.3.82. The others are refused in words, or
    /// have no pages.
    pub reads: bool,
}

const CATALOG: &str = "<< /Type /Catalog /Pages 2 0 R >>";
const PAGES: &str = "<< /Type /Pages /Kids [6 0 R] /Count 1 >>";
/// An object nothing refers to: only a scan of every object loads it, and
/// one that stops at the first page meets it before the page.
const SPARE: &str = "<< /Spare true >>";
const FONT: &str = "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>";
const PAGE: &str = "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /Fa 4 0 R >> /XObject << /Fx 3 0 R >> >> /Contents 5 0 R >>";
const SHOWN: &str = "BT /Fa 12 Tf 72 720 Td (kept) Tj ET";

/// What stands between an object's number and `obj`. A comment ending in a
/// non-ASCII byte, which the format allows.
const COMMENT: &[u8] = b" 0 %\xFF\n";
/// A no-break space, which the format does not count as a space. The reader
/// checks the catalog's header on opening and does not look past a comment.
const WIDE_SPACE: &[u8] = b"\xC2\xA00 ";

fn stream(dict: &str, data: &str) -> String {
    format!(
        "<< {dict} /Length {} >>\nstream\n{data}\nendstream",
        data.len()
    )
}

/// The objects numbered from 1, those in `split` with `header` between
/// their number and `obj`; `root` puts /Root in the trailer.
fn pdf(objs: &[String], split: &[usize], header: &[u8], root: bool) -> Vec<u8> {
    let mut out = b"%PDF-1.5\n".to_vec();
    let mut offsets = Vec::new();
    for (i, body) in objs.iter().enumerate() {
        let id = i + 1;
        offsets.push(out.len());
        out.extend_from_slice(id.to_string().as_bytes());
        out.extend_from_slice(if split.contains(&id) { header } else { b" 0 " });
        out.extend_from_slice(format!("obj\n{body}\nendobj\n").as_bytes());
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for off in offsets {
        out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    let root = if root { " /Root 1 0 R" } else { "" };
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {}{root} >>\nstartxref\n{xref}\n%%EOF\n",
            objs.len() + 1
        )
        .as_bytes(),
    );
    out
}

/// One page showing "kept", with `pages` as the page tree's root, `third`
/// as object 3 and `content` as the page's content.
fn objects(pages: &str, third: String, content: &str) -> Vec<String> {
    vec![
        CATALOG.into(),
        pages.into(),
        third,
        FONT.into(),
        stream("", content),
        PAGE.into(),
    ]
}

pub fn cases() -> Vec<Case> {
    let plain = objects(PAGES, SPARE.into(), SHOWN);
    let with_form = |form: String| objects(PAGES, form, &format!("{SHOWN} q /Fx Do Q"));
    let comment = |name, objs: &[String], split| Case {
        name,
        pdf: pdf(objs, &[split], COMMENT, true),
        words: &["kept"],
        reads: true,
    };
    vec![
        comment("a page", &plain, 6),
        comment("a page's font", &plain, 4),
        comment("a page's content", &plain, 5),
        comment("the root of the page tree", &plain, 2),
        Case {
            name: "the catalog",
            pdf: pdf(&plain, &[1], WIDE_SPACE, true),
            words: &["kept"],
            reads: false,
        },
        // The trailer names no catalog and no header is on one line, so the
        // reader loads the objects in turn to find it.
        Case {
            name: "every object, with the catalog not named",
            pdf: pdf(&plain, &[1, 2, 3, 4, 5, 6], COMMENT, false),
            words: &["kept"],
            reads: false,
        },
        Case {
            reads: false,
            ..comment(
                "an unused object, when the page tree counts no pages",
                &objects("<< /Type /Pages /Kids [] /Count 0 >>", SPARE.into(), SHOWN),
                3,
            )
        },
        Case {
            reads: false,
            ..comment(
                "an unused object, when the page tree leads to no page",
                &objects("<< /Type /Pages /Count 1 >>", SPARE.into(), SHOWN),
                3,
            )
        },
        Case {
            words: &["kept", "inside"],
            ..comment(
                "a form with text",
                &with_form(stream(
                    "/Type /XObject /Subtype /Form /BBox [0 0 612 792] /Resources << /Font << /Fa 4 0 R >> >>",
                    "BT /Fa 12 Tf 72 700 Td (inside) Tj ET",
                )),
                3,
            )
        },
        // 0.3.78's text pass took this form for an image (it read the first
        // /Subtype), so the pass that looks for ruled lines loaded it first.
        comment(
            "a form with lines only",
            &with_form(stream(
                "/Type /XObject /PieceInfo << /Subtype /Image >> /Subtype /Form /BBox [0 0 612 792]",
                "72 600 m 300 600 l S",
            )),
            3,
        ),
    ]
}
