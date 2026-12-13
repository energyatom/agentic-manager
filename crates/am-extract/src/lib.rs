//! The text extractor (AD-30, story 4.6): the only parser in the app.
//!
//! - [`parse`]: one pure entry per parser, run in-process only by the child
//!   (and by the fuzz targets in `fuzz/`): text decoding (encoding_rs to
//!   UTF-8), a PDF's text layer (pdf_oxide), csv and tsv rows (csv), xlsx rows
//!   (calamine's xlsx reader only) and zip expansion (zip). Each enforces
//!   its hard limits from [`ExtractCaps`] and refuses in words.
//! - [`child`]: `agentic-extract __extract`, which reads one request on stdin and
//!   writes one answer on stdout.
//! - [`Extractor`]: the parent side. It takes only confined paths
//!   (`WorkspacePath`) or untrusted bytes, starts the child, caps what it
//!   reads back and kills it at the time cap. A crash, a hang or garbage is
//!   a worded [`Refusal`]; the caller keeps running.
//!
//! Everything extracted is `UntrustedData`. No docx, pptx or xlsx-to-text
//! reader and no OCR exist here (AD-30, AD-31).
#![forbid(unsafe_code)]

mod archive;
pub mod child;
mod parent;
mod pdf;
mod sheet;
mod text;

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

pub use parent::{ChildCommand, Extraction, Extractor, resolve, sheet_rows};
pub use pdf::{FLATE_LIMIT_ENV, flate_limit_mib};

/// The hard limits of one parse (conservative defaults; raising one is the
/// caller's decision, AD-30).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtractCaps {
    /// Bytes of input: checked from the file's size before it is read.
    pub max_input_bytes: u64,
    /// Pages of a PDF: checked before any text is extracted.
    pub max_pages: u32,
    /// Bytes an archive (zip, or the zip inside an xlsx) expands to, counted
    /// while it is decompressed; also bounds the text and rows produced.
    pub max_expanded_bytes: u64,
    /// Entries in an archive: checked before any is expanded.
    pub max_entries: u32,
    /// Folder levels in an archive entry's path.
    pub max_entry_depth: u32,
    /// Rows of csv, tsv or xlsx, all sheets together.
    pub max_rows: u64,
    /// Wall-clock time of one parse, child start included.
    pub time_limit: Duration,
    /// Resident memory of the child: the parent watches it and stops the
    /// child past it (a PDF stream filter can expand before any size check
    /// in the PDF library runs).
    pub max_child_memory: u64,
}

impl Default for ExtractCaps {
    fn default() -> Self {
        ExtractCaps {
            max_input_bytes: 32 * 1024 * 1024,
            max_pages: 500,
            max_expanded_bytes: 64 * 1024 * 1024,
            max_entries: 10_000,
            max_entry_depth: 16,
            max_rows: 100_000,
            time_limit: Duration::from_secs(30),
            max_child_memory: 1024 * 1024 * 1024,
        }
    }
}

/// The most the parent reads back from the child: the expansion limit
/// twice over (JSON escapes, base64 for archive entries) and a margin. The
/// child refuses an answer longer than this instead of sending it.
pub(crate) fn answer_cap(caps: &ExtractCaps) -> u64 {
    caps.max_expanded_bytes
        .saturating_mul(2)
        .saturating_add(1024 * 1024)
}

/// What to parse the input as. The caller chooses; nothing is sniffed into
/// another parser.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExtractKind {
    /// txt, md, json and other text: decoded to UTF-8.
    Text,
    /// A PDF's text layer.
    PdfText,
    /// Comma-separated rows (decoded to UTF-8 first).
    Csv,
    /// Tab-separated rows (decoded to UTF-8 first).
    Tsv,
    /// An xlsx workbook's rows, through calamine's xlsx reader only.
    Xlsx,
    /// A zip archive's entries.
    Zip,
}

/// Why a parse produced nothing. Every variant reads as a sentence that
/// names the limit or the reason; none carries the input's content.
#[derive(Debug, Clone, PartialEq, thiserror::Error, Serialize, Deserialize)]
pub enum Refusal {
    #[error("{0}")]
    Path(String),
    #[error("{path} is not a regular file, so it was not read")]
    NotAFile { path: String },
    #[error("the file is {bytes} bytes, over the {cap}-byte limit for parsing; nothing was read")]
    TooLarge { bytes: u64, cap: u64 },
    #[error("the archive expands past the {cap}-byte limit; parsing stopped and nothing was kept")]
    ExpandedTooLarge { cap: u64 },
    #[error("the archive has {entries} entries, over the limit of {cap}; nothing was expanded")]
    TooManyEntries { entries: u64, cap: u32 },
    #[error("an archive entry is nested deeper than {cap} folders; nothing was kept")]
    TooDeep { cap: u32 },
    #[error("archive entry {entry} was refused: {problem}; nothing was kept")]
    UnsafeEntry { entry: u64, problem: EntryProblem },
    #[error("the PDF has {pages} pages, over the {cap}-page limit; no text was extracted")]
    TooManyPages { pages: u64, cap: u32 },
    #[error("the file has more than {cap} rows, the limit; nothing was kept")]
    TooManyRows { cap: u64 },
    #[error(
        "parsing took longer than the {seconds} s time limit and was stopped; nothing was kept"
    )]
    TimedOut { seconds: f64 },
    #[error("the file does not hold text (it has NUL bytes); nothing was kept")]
    NotText,
    #[error(
        "only .xlsx workbooks are read for rows; this is not an .xlsx workbook (.xls, .xlsb and .ods are not read)"
    )]
    NotXlsx,
    #[error("the file could not be read: {reason}")]
    Unreadable { reason: String },
    #[error(
        "the parser used more than the {cap}-byte memory limit and was stopped; nothing was kept"
    )]
    MemoryLimit { cap: u64 },
    #[error("the parser stopped without an answer ({reason}); nothing was kept")]
    ChildFailed { reason: String },
    #[error("the parser's answer passed the {cap}-byte limit and was stopped; nothing was kept")]
    OutputTooLarge { cap: u64 },
}

/// Why an archive entry was refused. Fixed words only: an entry's name is
/// written by the archive's author, so it never goes into a refusal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
pub enum EntryProblem {
    #[error("its name is empty")]
    Empty,
    #[error("its name is not valid text")]
    NotText,
    #[error("its name holds a backslash")]
    Backslash,
    #[error("its name holds a control character")]
    ControlCharacter,
    #[error("its name is an absolute path")]
    Absolute,
    #[error("its name climbs out of the archive with `..`")]
    ParentTraversal,
    #[error("its name is not a valid path")]
    InvalidPath,
    #[error("it is a link")]
    Link,
    #[error("it is encrypted")]
    Encrypted,
    #[error("another entry has the same name")]
    Duplicate,
}

/// The raw result of a parse, before the parent labels it as untrusted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Output {
    Text { text: String, encoding: String },
    NoTextLayer { pages: u32 },
    Sheets(Vec<Sheet>),
    Entries(Vec<Entry>),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sheet {
    pub name: String,
    pub rows: Vec<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub path: String,
    #[serde(with = "b64")]
    pub bytes: Vec<u8>,
}

mod b64 {
    use base64::Engine;
    use serde::{Deserialize, Deserializer, Serializer};
    pub fn serialize<S: Serializer>(v: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&base64::engine::general_purpose::STANDARD.encode(v))
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        let s = String::deserialize(d)?;
        base64::engine::general_purpose::STANDARD
            .decode(s)
            .map_err(serde::de::Error::custom)
    }
}

/// The point in time a parse must stop by.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Deadline {
    end: Instant,
    limit: Duration,
}

impl Deadline {
    pub(crate) fn after(limit: Duration) -> Deadline {
        Deadline {
            end: Instant::now() + limit,
            limit,
        }
    }
    pub(crate) fn check(&self) -> Result<(), Refusal> {
        if Instant::now() >= self.end {
            Err(timed_out(self.limit))
        } else {
            Ok(())
        }
    }
}

pub(crate) fn timed_out(limit: Duration) -> Refusal {
    Refusal::TimedOut {
        seconds: limit.as_secs_f64(),
    }
}

/// Parse `input` as `kind` under `caps`, in this process. Only the child
/// and the fuzz targets call it: everything else goes through
/// [`Extractor`], so a parser fault never reaches the engine's process.
pub fn parse(kind: ExtractKind, caps: &ExtractCaps, input: &[u8]) -> Result<Output, Refusal> {
    let deadline = Deadline::after(caps.time_limit);
    if input.len() as u64 > caps.max_input_bytes {
        return Err(Refusal::TooLarge {
            bytes: input.len() as u64,
            cap: caps.max_input_bytes,
        });
    }
    match kind {
        ExtractKind::Text => {
            let (text, encoding) = text::decode(input, caps)?;
            Ok(Output::Text { text, encoding })
        }
        ExtractKind::PdfText => pdf::text_layer(input, caps, &deadline),
        ExtractKind::Csv => sheet::delimited(input, b',', caps, &deadline),
        ExtractKind::Tsv => sheet::delimited(input, b'\t', caps, &deadline),
        ExtractKind::Xlsx => sheet::xlsx(input, caps, &deadline),
        ExtractKind::Zip => archive::expand(input, caps, &deadline).map(Output::Entries),
    }
}
