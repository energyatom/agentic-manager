//! Story 2.9 ("Models take files: native file parts, file chips and Test
//! this model probes them"; R7, AD-5, AD-30, AD-31): the pure, shared
//! pieces in am-domain.
//!
//! - `check_files`: the one file check every adapter's `check_file_parts`
//!   calls. A non-text file part passes only when the model's facts say it
//!   reads that kind, the adapter's API takes that exact type natively, and
//!   no size limit is passed (each file, each image, and the sum of the
//!   request's non-text file bytes). Plain text (`FileKind::Text`) always
//!   passes. A refusal is a worded `ProviderError::Unsupported`: nothing is
//!   converted and nothing is sent.
//! - `FileEstimate::tokens`: a per-type token estimate from a measure the
//!   caller supplies (no page counting, no image decoding; AD-30), ceiling
//!   division; `None` when the model has no estimate for that type.
//! - `file_chips`: the four file chips ("Reads PDF", "Reads images",
//!   "Reads office files", "Reads audio"), known from a capabilities file,
//!   not known, or tested only from a passed probe of that exact chip at the
//!   Account's current destination.
//!
//! The API pinned here (tests first, 2026-12-04; the plan's Code Map):
//!
//! ```text
//! // am_domain (llm.rs, re-exported from lib.rs)
//! pub struct FileLimits { pub file_max_bytes: Option<u64>, pub image_max_bytes: Option<u64>,
//!                         pub request_max_bytes: Option<u64> }
//!     // Debug, Clone, Copy, Default, PartialEq, Eq
//! pub enum FileMeasure { PdfPages(u64), ImagePixels { width: u64, height: u64 }, TextChars(u64) }
//! pub struct FileEstimate { pub pdf_page_tokens: Option<u64>,
//!                           pub image_token_pixels: Option<u64>,
//!                           pub text_token_chars: Option<u64> }
//!     // Debug, Clone, Copy, Default, PartialEq, Eq
//! impl FileEstimate { pub fn tokens(&self, measure: FileMeasure) -> Option<u64> }
//!     // PdfPages(n) -> n × pdf_page_tokens; ImagePixels -> ceil(w×h / image_token_pixels);
//!     // TextChars(n) -> ceil(n / text_token_chars)
//! pub struct FileInputs { pub reads: ModelCapabilities, pub limits: FileLimits,
//!                         pub estimate: FileEstimate }
//!     // Debug, Clone, Copy, Default, PartialEq, Eq
//! ProviderError::too_large(file_name: &str, media_type: &str, model: &str, bytes: u64,
//!                          encoded: u64, limit: u64) -> ProviderError
//!     // an Unsupported { media_type, model, message } whose message names the
//!     // file, the size, its base64-encoded size and the limit, and ends
//!     // "Nothing was sent." (DR-287: `encoded` added, 2026-12-04)
//! pub fn check_files(request: &ChatRequest, reads: ModelCapabilities, limits: &FileLimits,
//!                    native: impl Fn(FileKind, &str) -> bool) -> Result<(), ProviderError>
//!     // `native(kind, media_type)`: whether the adapter's API takes that type
//!     // DR-287 (owner, 2026-12-04): every limit is held to the file's
//!     // base64-encoded size, 4 × ceil(raw / 3), as every adapter sends it
//!
//! // am_domain::chips
//! pub enum FileChip { Pdf, Images, Office, Audio }      // Debug, Clone, Copy, PartialEq, Eq
//! impl FileChip { pub fn label(self) -> &'static str;  // "Reads PDF", "Reads images",
//!                                                       // "Reads office files", "Reads audio"
//!                 pub fn as_str(self) -> &'static str; // "pdf", "images", "office", "audio"
//!                 pub fn parse(text: &str) -> Option<FileChip> }
//! ChipKind::File(FileChip)                              // ChipKind::label() is the chip's label
//! pub struct FileFacts { pub reads_pdf: Option<Fact<bool>>, pub reads_images: Option<Fact<bool>>,
//!                        pub reads_office: Option<Fact<bool>>, pub reads_audio: Option<Fact<bool>> }
//!     // Debug, Clone, PartialEq, Eq, Default
//! pub struct FileProbeFact { pub chip: FileChip, pub passed: bool, pub date: String,
//!                            pub destination: String }
//! pub fn file_chips(facts: &FileFacts, probes: &[FileProbeFact], destination: &str) -> Vec<Chip>
//!     // four chips in FileChip order; `probes` holds the latest probe per
//!     // chip of that exact Account and model (as the store's
//!     // latest_file_probes returns them); `Chip::words` treats them as
//!     // bool chips; `chips()` (2.7) is unchanged
//! ```
//!
//! Written before any of it exists: every test is red at compile time.
#![forbid(unsafe_code)]

use am_domain::chips::{
    Chip, ChipKind, Fact, FileChip, FileFacts, FileProbeFact, Known, Mark, file_chips,
};
use am_domain::{
    ChatRequest, CheckedWindow, FileEstimate, FileInputs, FileKind, FileLimits, FileMeasure,
    FilePart, Instruction, Message, ModelCapabilities, Part, ProviderError, Role, UntrustedData,
    check_files,
};

const MODEL: &str = "example-model";
const DEST: &str = "lmstudio http://127.0.0.1:1234/v1";
const XLSX: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";

fn part(name: &str, media_type: &str, len: usize) -> Part {
    Part::Untrusted(UntrustedData::file(
        format!("file:{name}@0000"),
        FilePart {
            name: name.into(),
            media_type: media_type.into(),
            bytes: vec![b'x'; len],
        },
    ))
}

fn request(parts: Vec<Part>) -> ChatRequest {
    let mut all = vec![Part::Instruction(Instruction::authored("Read the file."))];
    all.extend(parts);
    ChatRequest {
        model: MODEL.into(),
        system: Vec::new(),
        messages: vec![Message {
            role: Role::User,
            parts: all,
        }],
        tools: Vec::new(),
        max_output_tokens: 64,
        context_window: CheckedWindow::no_window_checked(),
    }
}

fn reads(pdf: bool, images: bool, office: bool, audio: bool) -> ModelCapabilities {
    ModelCapabilities {
        reads_pdf: pdf,
        reads_images: images,
        reads_office: office,
        reads_audio: audio,
    }
}

fn all_reads() -> ModelCapabilities {
    reads(true, true, true, true)
}

fn any_native(_kind: FileKind, _media_type: &str) -> bool {
    true
}

fn no_native(_kind: FileKind, _media_type: &str) -> bool {
    false
}

fn unsupported(e: ProviderError) -> (String, String, String) {
    match e {
        ProviderError::Unsupported {
            media_type,
            model,
            message,
        } => (media_type, model, message),
        other => panic!("expected Unsupported, got {other:?}"),
    }
}

// ------------------------------------------------------------ check_files

/// Each flag gates its own kind: the kind passes when its flag is true and
/// is refused, in words naming the file and the model, when it is false.
#[test]
fn each_flag_gates_its_kind() {
    let none = FileLimits::default();
    for (name, media_type, caps_on, caps_off) in [
        (
            "scan.pdf",
            "application/pdf",
            reads(true, false, false, false),
            reads(false, true, true, true),
        ),
        (
            "swatch.png",
            "image/png",
            reads(false, true, false, false),
            reads(true, false, true, true),
        ),
        (
            "sheet.xlsx",
            XLSX,
            reads(false, false, true, false),
            reads(true, true, false, true),
        ),
        (
            "memo.wav",
            "audio/wav",
            reads(false, false, false, true),
            reads(true, true, true, false),
        ),
    ] {
        let req = request(vec![part(name, media_type, 8)]);
        assert_eq!(
            check_files(&req, caps_on, &none, any_native),
            Ok(()),
            "{name} passes with its flag"
        );
        let (mt, model, message) =
            unsupported(check_files(&req, caps_off, &none, any_native).unwrap_err());
        assert_eq!(mt, media_type);
        assert_eq!(model, MODEL);
        assert!(message.contains(name), "{message}");
        assert!(message.contains(MODEL), "{message}");
        assert!(message.ends_with("Nothing was sent."), "{message}");
    }
}

/// The adapter's native filter: a kind the facts allow is still refused
/// when the adapter's API does not take that exact type; `native` is asked
/// with the part's kind and media type.
#[test]
fn the_native_filter_refuses_what_the_api_does_not_take() {
    let none = FileLimits::default();
    let req = request(vec![part("photo.gif", "image/gif", 8)]);
    let only_png =
        |kind: FileKind, media_type: &str| kind == FileKind::Image && media_type == "image/png";
    let (mt, _, message) =
        unsupported(check_files(&req, all_reads(), &none, only_png).unwrap_err());
    assert_eq!(mt, "image/gif");
    assert!(message.contains("photo.gif"), "{message}");

    let png = request(vec![part("swatch.png", "image/png", 8)]);
    assert_eq!(check_files(&png, all_reads(), &none, only_png), Ok(()));
    assert!(check_files(&png, all_reads(), &none, no_native).is_err());
}

/// A file of no known kind is refused whatever the facts say.
#[test]
fn another_kind_is_refused() {
    let req = request(vec![part("blob.bin", "application/octet-stream", 8)]);
    assert!(check_files(&req, all_reads(), &FileLimits::default(), any_native).is_err());
}

/// Plain text always passes: no flag, no native type, and not counted in
/// the request's sum of file bytes.
#[test]
fn text_always_passes() {
    let limits = FileLimits {
        file_max_bytes: None,
        image_max_bytes: None,
        request_max_bytes: Some(10),
    };
    let req = request(vec![
        part("notes.txt", "text/plain", 50),
        part("table.csv", "text/csv", 50),
        part("data.json", "application/json", 50),
    ]);
    assert_eq!(
        check_files(&req, ModelCapabilities::default(), &limits, no_native),
        Ok(())
    );
    // A text part beside a small PDF (6 bytes, 8 encoded) does not push the
    // sum over the limit.
    let mixed = request(vec![
        part("notes.txt", "text/plain", 50),
        part("scan.pdf", "application/pdf", 6),
    ]);
    assert_eq!(
        check_files(&mixed, all_reads(), &limits, any_native),
        Ok(())
    );
}

/// A request with no file part passes whatever the facts.
#[test]
fn no_file_part_passes() {
    let req = request(Vec::new());
    assert_eq!(
        check_files(
            &req,
            ModelCapabilities::default(),
            &FileLimits::default(),
            no_native
        ),
        Ok(())
    );
}

/// Row "Too large": a file whose encoded size is over `file_max_bytes` is
/// refused with the size, the encoded size and the limit in words; at the
/// limit it passes (DR-287: 12 bytes encode to 16, 20 to 28).
#[test]
fn a_file_over_file_max_bytes_is_refused() {
    let limits = FileLimits {
        file_max_bytes: Some(16),
        image_max_bytes: None,
        request_max_bytes: None,
    };
    let at = request(vec![part("small.pdf", "application/pdf", 12)]);
    assert_eq!(check_files(&at, all_reads(), &limits, any_native), Ok(()));

    let over = request(vec![part("big.pdf", "application/pdf", 20)]);
    let (mt, model, message) =
        unsupported(check_files(&over, all_reads(), &limits, any_native).unwrap_err());
    assert_eq!(mt, "application/pdf");
    assert_eq!(model, MODEL);
    assert!(message.contains("big.pdf"), "{message}");
    assert!(message.contains("28"), "names the encoded size: {message}");
    assert!(message.contains("16"), "names the limit: {message}");
    assert!(message.ends_with("Nothing was sent."), "{message}");
}

/// An image over `image_max_bytes` is refused; another kind of file of
/// that size is not held to the image limit.
#[test]
fn an_image_over_image_max_bytes_is_refused() {
    let limits = FileLimits {
        file_max_bytes: None,
        image_max_bytes: Some(16),
        request_max_bytes: None,
    };
    let img = request(vec![part("big.png", "image/png", 20)]);
    let (_, _, message) =
        unsupported(check_files(&img, all_reads(), &limits, any_native).unwrap_err());
    assert!(message.contains("big.png"), "{message}");
    assert!(
        message.contains("28") && message.contains("16"),
        "{message}"
    );

    let pdf = request(vec![part("doc.pdf", "application/pdf", 20)]);
    assert_eq!(check_files(&pdf, all_reads(), &limits, any_native), Ok(()));
}

/// The sum of the request's encoded non-text file bytes is held to
/// `request_max_bytes`, though each file is under every other limit
/// (DR-287: 15 bytes encode to 20, 20 to 28).
#[test]
fn the_request_sum_is_held_to_request_max_bytes() {
    let limits = FileLimits {
        file_max_bytes: Some(100),
        image_max_bytes: Some(100),
        request_max_bytes: Some(40),
    };
    let under = request(vec![
        part("a.pdf", "application/pdf", 15),
        part("b.png", "image/png", 15),
    ]);
    assert_eq!(
        check_files(&under, all_reads(), &limits, any_native),
        Ok(())
    );

    let over = request(vec![
        part("a.pdf", "application/pdf", 20),
        part("b.png", "image/png", 20),
    ]);
    let (_, _, message) =
        unsupported(check_files(&over, all_reads(), &limits, any_native).unwrap_err());
    assert!(message.contains("56"), "names the encoded sum: {message}");
    assert!(message.contains("40"), "names the limit: {message}");
    assert!(message.ends_with("Nothing was sent."), "{message}");
}

/// DR-287 (owner, 2026-12-04): each limit is held to the file's
/// base64-encoded size (4 × ceil(raw / 3)), the size every adapter sends.
/// A 76-byte file is under a 100-byte limit raw but 104 bytes encoded: it
/// is refused before any request, in words naming the real limit and the
/// encoded size. A 72-byte file (96 encoded, just under) and a 75-byte
/// file (100 encoded, at the limit) pass.
#[test]
fn dr_287_each_limit_is_held_to_the_encoded_size() {
    let limit_sets = [
        (
            "file_max_bytes",
            FileLimits {
                file_max_bytes: Some(100),
                ..FileLimits::default()
            },
        ),
        (
            "image_max_bytes",
            FileLimits {
                image_max_bytes: Some(100),
                ..FileLimits::default()
            },
        ),
        (
            "request_max_bytes",
            FileLimits {
                request_max_bytes: Some(100),
                ..FileLimits::default()
            },
        ),
    ];
    for (field, limits) in limit_sets {
        let over = request(vec![part("photo.png", "image/png", 76)]);
        let (mt, model, message) = unsupported(
            check_files(&over, all_reads(), &limits, any_native)
                .expect_err(&format!("{field}: 76 raw, 104 encoded, over 100")),
        );
        assert_eq!(mt, "image/png");
        assert_eq!(model, MODEL);
        assert!(
            message.contains("104"),
            "{field} names the encoded size: {message}"
        );
        assert!(
            message.contains("100"),
            "{field} names the limit: {message}"
        );
        assert!(
            message.contains("encoded"),
            "{field} says the size is encoded: {message}"
        );
        assert!(message.ends_with("Nothing was sent."), "{message}");

        for raw in [72, 75] {
            let under = request(vec![part("photo.png", "image/png", raw)]);
            assert_eq!(
                check_files(&under, all_reads(), &limits, any_native),
                Ok(()),
                "{field}: {raw} raw is at or under 100 encoded"
            );
        }
    }
}

/// DR-287: the request sum adds encoded sizes: two 36-byte files are 72
/// raw but 96 encoded, over a 90-byte request limit.
#[test]
fn dr_287_the_request_sum_adds_encoded_sizes() {
    let limits = FileLimits {
        request_max_bytes: Some(90),
        ..FileLimits::default()
    };
    let req = request(vec![
        part("a.pdf", "application/pdf", 36),
        part("b.pdf", "application/pdf", 36),
    ]);
    let (_, _, message) =
        unsupported(check_files(&req, all_reads(), &limits, any_native).unwrap_err());
    assert!(message.contains("96"), "names the encoded sum: {message}");
    assert!(message.contains("90"), "names the limit: {message}");
    assert!(message.ends_with("Nothing was sent."), "{message}");
}

/// A file part in a tool result is checked too.
#[test]
fn a_file_in_a_tool_result_is_checked() {
    let mut req = request(Vec::new());
    req.messages[0].parts.push(Part::ToolResult {
        call_id: "call-1".into(),
        content: UntrustedData::file(
            "mcp:server/tool",
            FilePart {
                name: "scan.pdf".into(),
                media_type: "application/pdf".into(),
                bytes: b"%PDF-1.4".to_vec(),
            },
        ),
    });
    assert!(
        check_files(
            &req,
            reads(false, true, true, true),
            &FileLimits::default(),
            any_native
        )
        .is_err()
    );
}

/// `too_large` is an `Unsupported` in its own words.
#[test]
fn too_large_is_a_worded_unsupported() {
    let (mt, model, message) = unsupported(ProviderError::too_large(
        "big.pdf",
        "application/pdf",
        MODEL,
        20,
        28,
        10,
    ));
    assert_eq!(mt, "application/pdf");
    assert_eq!(model, MODEL);
    assert!(message.contains("big.pdf"), "{message}");
    assert!(
        message.contains("20") && message.contains("28") && message.contains("10"),
        "{message}"
    );
    assert!(message.contains(MODEL), "{message}");
    assert!(message.ends_with("Nothing was sent."), "{message}");
}

/// `FileInputs` holds the three parts; its default reads nothing and sets
/// no limit or estimate.
#[test]
fn file_inputs_default_reads_nothing() {
    let d = FileInputs::default();
    assert_eq!(d.reads, ModelCapabilities::default());
    assert_eq!(d.limits, FileLimits::default());
    assert_eq!(d.estimate, FileEstimate::default());
    assert_eq!(d.limits.file_max_bytes, None);
    assert_eq!(d.estimate.pdf_page_tokens, None);
}

// ------------------------------------------------------------ estimates

fn estimate() -> FileEstimate {
    FileEstimate {
        pdf_page_tokens: Some(3000),
        image_token_pixels: Some(750),
        text_token_chars: Some(4),
    }
}

/// Row "Token estimate": pdf pages × tokens per page; image pixels over
/// pixels per token, rounded up; text characters over characters per
/// token, rounded up.
#[test]
fn token_estimates_per_type() {
    let e = estimate();
    assert_eq!(e.tokens(FileMeasure::PdfPages(2)), Some(6000));
    assert_eq!(
        e.tokens(FileMeasure::ImagePixels {
            width: 1000,
            height: 750
        }),
        Some(1000)
    );
    assert_eq!(e.tokens(FileMeasure::TextChars(4000)), Some(1000));
}

/// Ceiling division, never rounding down.
#[test]
fn token_estimates_round_up() {
    let e = estimate();
    assert_eq!(e.tokens(FileMeasure::TextChars(4001)), Some(1001));
    assert_eq!(e.tokens(FileMeasure::TextChars(1)), Some(1));
    assert_eq!(
        e.tokens(FileMeasure::ImagePixels {
            width: 1001,
            height: 1
        }),
        Some(2)
    );
    assert_eq!(e.tokens(FileMeasure::TextChars(0)), Some(0));
}

/// A missing estimate for the type is `None`, never a guess.
#[test]
fn a_missing_estimate_is_none() {
    let none = FileEstimate::default();
    assert_eq!(none.tokens(FileMeasure::PdfPages(2)), None);
    assert_eq!(
        none.tokens(FileMeasure::ImagePixels {
            width: 10,
            height: 10
        }),
        None
    );
    assert_eq!(none.tokens(FileMeasure::TextChars(10)), None);
    let text_only = FileEstimate {
        text_token_chars: Some(4),
        ..FileEstimate::default()
    };
    assert_eq!(text_only.tokens(FileMeasure::TextChars(8)), Some(2));
    assert_eq!(text_only.tokens(FileMeasure::PdfPages(1)), None);
}

// ------------------------------------------------------------ file chips

fn fact(value: bool, from: Known) -> Option<Fact<bool>> {
    Some(Fact { value, from })
}

/// The shipped facts of an Anthropic model: PDF and images, no office
/// files, no audio.
fn shipped() -> FileFacts {
    FileFacts {
        reads_pdf: fact(true, Known::Shipped),
        reads_images: fact(true, Known::Shipped),
        reads_office: fact(false, Known::Shipped),
        reads_audio: fact(false, Known::Shipped),
    }
}

fn probe(chip: FileChip, passed: bool, date: &str, destination: &str) -> FileProbeFact {
    FileProbeFact {
        chip,
        passed,
        date: date.into(),
        destination: destination.into(),
    }
}

fn chip(all: &[Chip], which: FileChip) -> &Chip {
    all.iter()
        .find(|c| c.kind == ChipKind::File(which))
        .expect("the chip")
}

/// The chip names, `as_str` and `parse`.
#[test]
fn file_chip_names() {
    for (c, label, text) in [
        (FileChip::Pdf, "Reads PDF", "pdf"),
        (FileChip::Images, "Reads images", "images"),
        (FileChip::Office, "Reads office files", "office"),
        (FileChip::Audio, "Reads audio", "audio"),
    ] {
        assert_eq!(c.label(), label);
        assert_eq!(ChipKind::File(c).label(), label);
        assert_eq!(c.as_str(), text);
        assert_eq!(FileChip::parse(text), Some(c));
    }
    assert_eq!(FileChip::parse("video"), None);
    assert_eq!(FileChip::parse("PDF "), None);
}

/// Four chips, in FileChip order, known from the shipped list, a false
/// fact reading "no".
#[test]
fn shipped_facts_read_known() {
    let all = file_chips(&shipped(), &[], DEST);
    let kinds: Vec<ChipKind> = all.iter().map(|c| c.kind).collect();
    assert_eq!(
        kinds,
        vec![
            ChipKind::File(FileChip::Pdf),
            ChipKind::File(FileChip::Images),
            ChipKind::File(FileChip::Office),
            ChipKind::File(FileChip::Audio),
        ]
    );
    let pdf = chip(&all, FileChip::Pdf);
    assert_eq!(pdf.value, "yes");
    assert_eq!(pdf.mark, Mark::Known(Known::Shipped));
    assert_eq!(pdf.words(), "Reads PDF ○ known (shipped model list)");
    let office = chip(&all, FileChip::Office);
    assert_eq!(office.value, "no");
    assert_eq!(
        office.words(),
        "Reads office files no ○ known (shipped model list)"
    );
}

/// Row "Override known": a project fact reads known from
/// `models/capabilities.yaml`.
#[test]
fn a_project_fact_reads_known_from_the_project_file() {
    let facts = FileFacts {
        reads_office: fact(true, Known::Project),
        ..shipped()
    };
    let all = file_chips(&facts, &[], DEST);
    let office = chip(&all, FileChip::Office);
    assert_eq!(office.mark, Mark::Known(Known::Project));
    assert_eq!(
        office.words(),
        "Reads office files ○ known (models/capabilities.yaml)"
    );
}

/// A model in neither file: every file chip reads not known.
#[test]
fn no_fact_reads_not_known() {
    let all = file_chips(&FileFacts::default(), &[], DEST);
    assert_eq!(all.len(), 4);
    for c in &all {
        assert_eq!(c.mark, Mark::NotKnown, "{c:?}");
        assert_eq!(c.value, "");
    }
    assert_eq!(chip(&all, FileChip::Audio).words(), "Reads audio not known");
}

/// Row "File probe pass": a passed probe of that chip at the current
/// destination reads tested on its date; every other chip stays known.
#[test]
fn a_passed_probe_tests_only_its_chip() {
    let all = file_chips(
        &shipped(),
        &[probe(FileChip::Images, true, "2026-12-04", DEST)],
        DEST,
    );
    let images = chip(&all, FileChip::Images);
    assert_eq!(
        images.mark,
        Mark::Tested {
            date: "2026-12-04".into()
        }
    );
    assert_eq!(images.value, "yes");
    assert_eq!(images.words(), "Reads images ✓ tested 2026-12-04");
    assert_eq!(chip(&all, FileChip::Pdf).mark, Mark::Known(Known::Shipped));
    assert_eq!(
        chip(&all, FileChip::Office).mark,
        Mark::Known(Known::Shipped)
    );
    assert_eq!(
        chip(&all, FileChip::Audio).mark,
        Mark::Known(Known::Shipped)
    );
}

/// Row "File probe miss": a failed latest probe leaves the chip known
/// (latest wins: the caller passes only the latest row per chip).
#[test]
fn a_failed_latest_probe_reads_known() {
    let all = file_chips(
        &shipped(),
        &[probe(FileChip::Pdf, false, "2026-12-04", DEST)],
        DEST,
    );
    assert_eq!(chip(&all, FileChip::Pdf).mark, Mark::Known(Known::Shipped));
}

/// A passed probe at another destination (the Account moved since) does
/// not mark the chip tested.
#[test]
fn a_probe_at_another_destination_reads_known() {
    let all = file_chips(
        &shipped(),
        &[probe(
            FileChip::Images,
            true,
            "2026-12-04",
            "lmstudio http://127.0.0.1:9999/v1",
        )],
        DEST,
    );
    assert_eq!(
        chip(&all, FileChip::Images).mark,
        Mark::Known(Known::Shipped)
    );
}

/// Several chips' latest probes: each marks only its own chip.
#[test]
fn each_probe_marks_its_own_chip() {
    let all = file_chips(
        &FileFacts::default(),
        &[
            probe(FileChip::Images, true, "2026-12-03", DEST),
            probe(FileChip::Pdf, false, "2026-12-04", DEST),
            probe(FileChip::Office, true, "2026-12-04", DEST),
        ],
        DEST,
    );
    assert_eq!(
        chip(&all, FileChip::Images).mark,
        Mark::Tested {
            date: "2026-12-03".into()
        }
    );
    assert_eq!(chip(&all, FileChip::Pdf).mark, Mark::NotKnown);
    assert_eq!(
        chip(&all, FileChip::Office).mark,
        Mark::Tested {
            date: "2026-12-04".into()
        }
    );
    assert_eq!(chip(&all, FileChip::Audio).mark, Mark::NotKnown);
}

/// DR-287 review: an image over both its limits is refused naming the
/// tighter one, the size it must get under.
#[test]
fn dr_287_the_tighter_limit_is_named() {
    let limits = FileLimits {
        file_max_bytes: Some(100),
        image_max_bytes: Some(50),
        request_max_bytes: None,
    };
    let req = request(vec![part("photo.png", "image/png", 76)]);
    let (_, _, message) =
        unsupported(check_files(&req, all_reads(), &limits, any_native).unwrap_err());
    assert!(message.contains("limit of 50 bytes"), "{message}");
}
