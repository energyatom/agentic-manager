//! Story 5.37 (DR-499, DR-500, DR-501): small hand-written PDFs, one for each
//! way pdf_oxide 0.3.82 leaves out text and reports nothing. Each shows
//! "visible" plainly and "kept" in the way that gets lost.
#![allow(dead_code)]

use crate::extract::{pdf_of, stream_obj};

pub struct Case {
    pub name: &'static str,
    pub pdf: Vec<u8>,
    /// There is no whole reading: the file is refused, for this reason.
    pub refused: Option<&'static str>,
}

/// The library's own warning (it met the damage itself).
const REPORTED: &str = "the PDF reader reported a problem reading the document outside any one page, so part of its text may be missing";
const DAMAGED_PAGE: &str = "page 1 is damaged, so part of its text may be missing";
const LARGE_PAGE: &str = "page 1 holds content too large or too damaged to read whole, so part of its text may be missing";
const LARGE_ANNOTATION: &str =
    "a comment or form field is too large to read whole, so part of its text may be missing";

const VISIBLE: &str = "BT /Fa 12 Tf 72 720 Td (visible) Tj ET";
const KEPT: &str = "BT /Fa 12 Tf 72 600 Td (kept) Tj ET";
const FORM: &str = "/Type /XObject /Subtype /Form";
const OWN_FONT: &str = "/BBox [0 0 612 792] /Resources << /Font << /Fa 4 0 R >> >>";
const GROUP: &str = "<< /Type /OCG /Name (Layer) >>";
/// The library's threshold for only searching a stream for its text.
const LONG: usize = 256 * 1024;

/// Drawing that shows no text and is longer than [`LONG`].
fn padding() -> String {
    let line = "0 0 m 1 1 l S\n";
    line.repeat(LONG / line.len() + 1)
}

/// One page: 1 catalog, 2 page tree, 3 page, 4 font, 5 content, then `more`
/// from 6. The font is there as `/Fa` and as `/ET`.
fn page(catalog: &str, resources: &str, content: &str, more: &[Vec<u8>]) -> Vec<u8> {
    let mut objects = vec![
        format!("<< /Type /Catalog /Pages 2 0 R {catalog} >>").into_bytes(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /Fa 4 0 R /ET 4 0 R >> {resources} >> /Contents 5 0 R >>").into_bytes(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
        stream_obj("", content.as_bytes()),
    ];
    objects.extend_from_slice(more);
    pdf_of(&objects)
}

fn ruled() -> String {
    format!("{VISIBLE} /OC /M BDC {KEPT} EMC")
}

/// "kept" under the membership rule `rule`; object 7 is the layer, on.
fn under(rule: &str) -> Vec<u8> {
    page(
        "/OCProperties << /OCGs [7 0 R] /D << >> >>",
        "/Properties << /M 6 0 R >>",
        &ruled(),
        &[rule.into(), GROUP.into()],
    )
}

/// "kept" in the form `dict`, object 6, whose content is `content`.
fn form(dict: &str, content: &str, more: &[Vec<u8>]) -> Vec<u8> {
    let mut objects = vec![stream_obj(dict, content.as_bytes())];
    objects.extend_from_slice(more);
    page(
        "",
        "/XObject << /Fx 6 0 R >>",
        &format!("{VISIBLE} q /Fx Do Q"),
        &objects,
    )
}

/// "kept" under a rule in a file as most programs write them now: the rule
/// (6) and the layer (7) packed in an object stream (8), and the table of
/// objects a stream too (9).
fn packed() -> Vec<u8> {
    let rule = "<< /Type /OCMD /OCGs [7 0 R] /P /AllOff >>";
    let index = format!("6 0 7 {} ", rule.len() + 1);
    let plain = [
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /Fa 4 0 R >> /Properties << /M 6 0 R >> >> /Contents 5 0 R >>".to_vec(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
        stream_obj("", ruled().as_bytes()),
        stream_obj(
            &format!("/Type /ObjStm /N 2 /First {}", index.len()),
            format!("{index}{rule} {GROUP}").as_bytes(),
        ),
    ];
    let mut out = b"%PDF-1.5\n".to_vec();
    // One row for each object: its kind, where it is, its place in a stream.
    let mut rows = vec![0u8; 7];
    let mut row = |kind: u8, at: usize, place: u8| {
        rows.push(kind);
        rows.extend_from_slice(&(at as u32).to_be_bytes());
        rows.extend_from_slice(&[0, place]);
    };
    for (id, object) in [1, 2, 3, 4, 5, 8].into_iter().zip(&plain) {
        if id == 8 {
            row(2, 8, 0);
            row(2, 8, 1);
        }
        row(1, out.len(), 0);
        out.extend_from_slice(format!("{id} 0 obj\n").as_bytes());
        out.extend_from_slice(object);
        out.extend_from_slice(b"\nendobj\n");
    }
    let table = out.len();
    row(1, table, 0);
    out.extend_from_slice(b"9 0 obj\n");
    out.extend_from_slice(&stream_obj(
        "/Type /XRef /Size 10 /Root 1 0 R /W [1 4 2]",
        &rows,
    ));
    out.extend_from_slice(format!("\nendobj\nstartxref\n{table}\n%%EOF\n").as_bytes());
    out
}

/// "kept" in what the annotation of kind `subtype` shows: object 7, a form
/// with the entries `dict` and the content `content`.
fn annotation(subtype: &str, dict: &str, content: &str, more: &[Vec<u8>]) -> Vec<u8> {
    let mut objects = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /Fa 4 0 R >> >> /Contents 5 0 R /Annots [6 0 R] >>".to_vec(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
        stream_obj("", VISIBLE.as_bytes()),
        format!("<< /Type /Annot /Subtype /{subtype} /Rect [0 0 612 792] /F 4 /AP << /N 7 0 R >> >>").into_bytes(),
        stream_obj(&format!("{FORM} /BBox [0 0 612 792] {dict}"), content.as_bytes()),
    ];
    objects.extend_from_slice(more);
    pdf_of(&objects)
}

/// The three losses in what an annotation of kind `subtype` shows.
fn annotations(names: [&'static str; 3], subtype: &str) -> [Case; 3] {
    let font = "/Font << /Fa 4 0 R >>";
    let rule = annotation(
        subtype,
        &format!("/Resources << {font} /Properties << /M << /OCGs 8 0 R /P /AllOff >> >> >>"),
        &format!("/OC /M BDC {KEPT} EMC"),
        &[GROUP.into()],
    );
    let form = annotation(
        subtype,
        "/Resources << /XObject << /Fy 8 0 R >> >>",
        "/Fy Do",
        &[stream_obj(
            &format!("/Type /XObject /Subtype /F#6frm {OWN_FONT}"),
            KEPT.as_bytes(),
        )],
    );
    // The library has no second way to read this one.
    let stray = annotation(
        subtype,
        &format!("/Resources << {font} >>"),
        &format!(
            "{}BT /Fa 12 Tf 72 600 Td (10 am ET daily) Tj 0 -20 Td (kept) Tj ET",
            padding()
        ),
        &[],
    );
    let [a, b, c] = names;
    let case = |name, pdf, refused| Case { name, pdf, refused };
    [
        case(a, rule, None),
        case(b, form, None),
        case(c, stray, Some(LARGE_ANNOTATION)),
    ]
}

/// An odd form whose `/Length` is too short: read by it, "kept" is lost, and
/// the library warns.
fn damaged_form() -> Vec<u8> {
    let content = format!("BT /Fa 12 Tf 72 640 Td (first) Tj ET % x\nendstream\n{KEPT}");
    let form = format!(
        "<< /Type /XObject /Subtype /F#6frm {OWN_FONT} /Length 20 >>\nstream\n{content}\nendstream"
    );
    page(
        "",
        "/XObject << /Fx 6 0 R >>",
        &format!("{VISIBLE} q /Fx Do Q"),
        &[form.into_bytes()],
    )
}

/// An odd form with no `endobj`: the library reads up to the next object's
/// header and says so.
pub fn unended_form() -> Vec<u8> {
    let mut pdf = form(
        &format!("/Type /XObject /Subtype /F#6frm {OWN_FONT}"),
        KEPT,
        &[GROUP.into()],
    );
    let form = pdf.windows(6).position(|w| w == b"F#6frm").unwrap();
    let end = pdf[form..].windows(6).position(|w| w == b"endobj").unwrap();
    pdf[form + end..form + end + 6].fill(b' ');
    pdf
}

fn long(text: &str) -> Vec<u8> {
    page("", "", &format!("{VISIBLE}\n{}{text}", padding()), &[])
}

pub fn cases() -> Vec<Case> {
    let reads = |name, pdf| Case {
        name,
        pdf,
        refused: None,
    };
    let refuses = |why, name, pdf| Case {
        name,
        pdf,
        refused: Some(why),
    };
    let odd = format!("/Type /XObject /Subtype /F#6frm {OWN_FONT}");
    let mut all = vec![
        // Found in review: the same losses in less usual places.
        refuses(
            DAMAGED_PAGE,
            "rule named by reference in the page's content",
            page(
                "",
                "",
                &format!("{VISIBLE} /OC 6 0 R BDC {KEPT} EMC"),
                &[
                    b"<< /Type /OCMD /OCGs [7 0 R] /P /AllOff >>".to_vec(),
                    GROUP.into(),
                ],
            ),
        ),
        refuses(
            DAMAGED_PAGE,
            "rule named by reference, with a NUL",
            page(
                "",
                "",
                &format!("{VISIBLE} /OC 6 0\0R BDC {KEPT} EMC"),
                &[
                    b"<< /Type /OCMD /OCGs [7 0 R] /P /AllOff >>".to_vec(),
                    GROUP.into(),
                ],
            ),
        ),
        reads(
            "rule that is the list of forms too, with a form named /P",
            page(
                "",
                "/XObject 6 0 R /Properties << /M 6 0 R >>",
                &format!("{VISIBLE} /P Do"),
                &[
                    b"<< /P 7 0 R /VE [/Or] >>".to_vec(),
                    stream_obj(&format!("{FORM} {OWN_FONT}"), KEPT.as_bytes()),
                ],
            ),
        ),
        reads(
            "rule that is a stream",
            page(
                "",
                "/Properties << /M 6 0 R >>",
                &ruled(),
                &[
                    stream_obj("/Type /OCMD /OCGs [7 0 R] /P /AllOff", b""),
                    GROUP.into(),
                ],
            ),
        ),
        reads(
            "rule that is the list of forms too",
            page(
                "",
                "/XObject 6 0 R /Properties << /M 6 0 R >>",
                &format!("{VISIBLE} /Fx Do"),
                &[
                    b"<< /Fx 7 0 R /OCGs [8 0 R] /P /AllOff >>".to_vec(),
                    stream_obj(&format!("{FORM} {OWN_FONT}"), KEPT.as_bytes()),
                    GROUP.into(),
                ],
            ),
        ),
        reads(
            "odd form listed as a property too",
            page(
                "",
                "/XObject << /Fx 6 0 R >> /Properties << /Z 6 0 R >>",
                &format!("{VISIBLE} /Fx Do"),
                &[stream_obj(&odd, KEPT.as_bytes())],
            ),
        ),
        reads(
            "form that takes its font from the page",
            page(
                "",
                "/XObject << /Fx 6 0 R >>",
                &format!("{VISIBLE} /Fa 12 Tf /Fx Do"),
                &[stream_obj(
                    &format!("{FORM} /BBox [0 0 612 792] /Resources << /ProcSet [/PDF /Text] >>"),
                    b"BT 72 600 Td (kept) Tj ET",
                )],
            ),
        ),
        reads(
            "form whose resources are a stream",
            form(
                &format!("{FORM} /BBox [0 0 612 792] /Resources 7 0 R"),
                "BT /G gs 72 600 Td (kept) Tj ET",
                &[stream_obj("/ExtGState << /G << /Font [4 0 R 12] >> >>", b"")],
            ),
        ),
        refuses(REPORTED, "odd form with a wrong /Length", damaged_form()),
        // The long form shows no text itself. The search passes over the font
        // it sets, in which "abcd" is "kept".
        refuses(
            LARGE_PAGE,
            "form read in the wrong font, drawn by a form over 256 KB",
            page(
                "",
                "/XObject << /Fx 6 0 R >>",
                &format!("{VISIBLE} /Fa 12 Tf /Fx Do"),
                &[
                    stream_obj(
                        &format!("{FORM} /BBox [0 0 612 792] /Resources << /XObject << /Fy 7 0 R >> /ExtGState << /G << /Font [8 0 R 12] >> >> >>"),
                        format!("/G gs\n{}/Fy Do", padding()).as_bytes(),
                    ),
                    stream_obj(
                        &format!("{FORM} /BBox [0 0 612 792] /Resources << /Font << >> >>"),
                        b"BT 72 600 Td (abcd) Tj ET",
                    ),
                    b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding << /Type /Encoding /Differences [97 /k /e /p /t] >> >>".to_vec(),
                ],
            ),
        ),
        refuses(
            REPORTED,
            "form with damaged resources behind two references",
            form(
                &format!("{FORM} /BBox [0 0 612 792] /Resources 7 0 R"),
                "/Fy Do BT /G gs 72 640 Td (first) Tj ET",
                &[
                    b"8 0 R".to_vec(),
                    // The first list is never closed and takes in the second.
                    b"<< /ExtGState << /G << /Font [4 0 R 12] >> >> /ProcSet [/PDF /XObject << /Fy 9 0 R >> >>".to_vec(),
                    stream_obj(&format!("{FORM} {OWN_FONT}"), KEPT.as_bytes()),
                ],
            ),
        ),
        // DR-499: a rule that hides its text with every layer on.
        reads(
            "rule /AllOff",
            under("<< /Type /OCMD /OCGs [7 0 R] /P /AllOff >>"),
        ),
        reads(
            "rule /AnyOff",
            under("<< /Type /OCMD /OCGs [7 0 R] /P /AnyOff >>"),
        ),
        reads(
            "rule /VE with /Not",
            under("<< /Type /OCMD /VE [/Not 7 0 R] >>"),
        ),
        reads(
            "rule /VE, on and off at once",
            under("<< /Type /OCMD /VE [/And 7 0 R [/Not 7 0 R]] >>"),
        ),
        reads(
            "rule in a file that declares no layers",
            page(
                "",
                "/Properties << /M 6 0 R >>",
                &ruled(),
                &[
                    b"<< /Type /OCMD /OCGs [7 0 R] /P /AllOff >>".to_vec(),
                    GROUP.into(),
                ],
            ),
        ),
        reads(
            "rule written in the page's resources",
            page(
                "",
                "/Properties << /M << /Type /OCMD /OCGs [6 0 R] /P /AllOff >> >>",
                &ruled(),
                &[GROUP.into()],
            ),
        ),
        reads(
            "rule in resources a page inherits",
            pdf_of(&[
                b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
                b"<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 612 792] /Resources << /Font << /Fa 4 0 R >> /Properties << /M << /OCGs 6 0 R /P /AllOff >> >> >> >>".to_vec(),
                b"<< /Type /Page /Parent 2 0 R /Contents 5 0 R >>".to_vec(),
                b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
                stream_obj("", ruled().as_bytes()),
                GROUP.into(),
            ]),
        ),
        reads(
            "rule on a form",
            form(
                &format!("{FORM} /OC << /Type /OCMD /OCGs [7 0 R] /P /AllOff >> {OWN_FONT}"),
                KEPT,
                &[GROUP.into()],
            ),
        ),
        reads("rule packed in an object stream", packed()),
        // Not allowed by the format, and nowhere to write it again.
        refuses(
            DAMAGED_PAGE,
            "rule written in the page's content",
            page(
                "",
                "",
                &format!("{VISIBLE} /OC << /Type /OCMD /VE [/Or] >> BDC {KEPT} EMC"),
                &[],
            ),
        ),
        refuses(
            "the PDF is damaged, so part of its text may be missing",
            "rule written in a form's content",
            form(
                &format!("{FORM} {OWN_FONT}"),
                &format!("/OC << /Type /OCMD /VE [/Or] >> BDC {KEPT} EMC"),
                &[],
            ),
        ),
        // DR-500: the letters `ET` on a page over 256 KB.
        reads(
            "ET in a string",
            long("BT /Fa 12 Tf 72 600 Td (10 am ET daily) Tj 0 -20 Td (kept) Tj ET"),
        ),
        reads(
            "ET as a font's name",
            long("BT /ET 12 Tf 72 600 Td (kept) Tj ET"),
        ),
        reads(
            "ET in a comment",
            long("BT % ET\n/Fa 12 Tf 72 600 Td (kept) Tj ET"),
        ),
        reads(
            "ET in a file with layers",
            page(
                "/OCProperties << /OCGs [6 0 R] /D << >> >>",
                "",
                &format!(
                    "{VISIBLE}\n{}BT /ET 12 Tf 72 600 Td (kept) Tj ET",
                    padding()
                ),
                &[GROUP.into()],
            ),
        ),
        reads(
            "ET in a form's content",
            form(
                &format!("{FORM} {OWN_FONT}"),
                &format!(
                    "{}BT /Fa 12 Tf 72 600 Td (10 am ET daily) Tj 0 -20 Td (kept) Tj ET",
                    padding()
                ),
                &[],
            ),
        ),
        // DR-501: forms the library does not take for forms.
        reads(
            "form with an escaped /Subtype",
            form(
                &format!("/Type /XObject /Subtype /F#6frm {OWN_FONT}"),
                KEPT,
                &[],
            ),
        ),
        reads(
            "form with an indirect /Subtype",
            form(
                &format!("/Type /XObject /Subtype 7 0 R {OWN_FONT}"),
                KEPT,
                &[b"/Form".to_vec()],
            ),
        ),
        reads(
            "form with a string that holds /Subtype /Image",
            form(
                &format!("/Type /XObject /Note (/Subtype /Image) /Subtype /Form {OWN_FONT}"),
                KEPT,
                &[],
            ),
        ),
        reads(
            "form drawn by a form with an escaped /Subtype",
            form(
                "/Type /XObject /Subtype /F#6frm /BBox [0 0 612 792] /Resources << /XObject << /Fy 7 0 R >> >>",
                "/Fy Do",
                &[stream_obj(
                    &format!("/Type /XObject /Subtype /#46orm {OWN_FONT}"),
                    KEPT.as_bytes(),
                )],
            ),
        ),
        reads(
            "form with a font only from an /ExtGState",
            form(
                &format!("{FORM} /BBox [0 0 612 792] /Resources << /ExtGState << /G << /Font [4 0 R 12] >> >> >>"),
                "BT /G gs 72 600 Td (kept) Tj ET",
                &[],
            ),
        ),
    ];
    all.extend(annotations(
        ["rule in a stamp", "odd form in a stamp", "ET in a stamp"],
        "Stamp",
    ));
    all.extend(annotations(
        ["rule in a field", "odd form in a field", "ET in a field"],
        "Widget",
    ));
    all
}

/// Files with nothing to lose, near the ones above, and their text.
pub fn ordinary() -> Vec<(&'static str, Vec<u8>, &'static str)> {
    let words = "BT /Fa 12 Tf 72 600 Td (10 am ET daily) Tj 0 -20 Td (kept) Tj ET";
    let text = "visible\n\n\n10 am ET daily\nkept";
    vec![
        (
            "ET under 256 KB",
            page("", "", &format!("{VISIBLE}\n{words}"), &[]),
            text,
        ),
        (
            "a page over 256 KB with no stray ET",
            long(KEPT),
            "visible\n\n\nkept",
        ),
        (
            "a rule that shows its text",
            under("<< /Type /OCMD /OCGs [7 0 R] /P /AnyOn >>"),
            "visible\n\n\nkept",
        ),
        (
            "a plain layer",
            page(
                "/OCProperties << /OCGs [6 0 R] /D << >> >>",
                "/Properties << /M 6 0 R >>",
                &ruled(),
                &[GROUP.into()],
            ),
            "visible\n\n\nkept",
        ),
        (
            "an empty field drawn as a form with no font of its own",
            page(
                "",
                "/XObject << /Fx 6 0 R >>",
                &format!("{VISIBLE} {KEPT} /Fx Do"),
                &[stream_obj(
                    &format!("{FORM} /BBox [0 0 612 792] /Resources << /ProcSet [/PDF /Text] >>"),
                    b"/Tx BMC q BT /Helv 12 Tf () Tj [( ) 3 ()] TJ ET Q EMC",
                )],
            ),
            "visible\n\n\nkept",
        ),
        (
            "a stamp over 256 KB with no stray ET",
            annotation(
                "Stamp",
                "/Resources << /Font << /Fa 4 0 R >> >>",
                &format!("{}{KEPT}", padding()),
                &[],
            ),
            "visible\n\n\nkept",
        ),
        (
            "a plain form",
            form(&format!("{FORM} {OWN_FONT}"), KEPT, &[]),
            "visible\n\n\nkept",
        ),
    ]
}
