//! The text extractor (AD-30, story 4.6): the only parser in the app.
//!
//! - [`parse`]: one pure entry per parser, run in-process only by the child
//!   (and by the fuzz targets in `fuzz/`): text decoding (encoding_rs to
//!   UTF-8), a PDF's text layer (pdf_oxide), csv and tsv rows (csv), xlsx rows
//!   (calamine's xlsx reader only), zip expansion (zip) and a web page's
//!   main content, tables and links (scraper, dom_smoothie, htmd). Each
//!   enforces its hard limits from [`ExtractCaps`] and refuses in words.
//! - [`child`]: `agentic-extract __extract`, which reads one request on stdin and
//!   writes one answer on stdout.
//! - [`Extractor`]: the parent side. It takes only confined paths
//!   (`WorkspacePath`) or untrusted bytes, starts the child, caps what it
//!   reads back and kills it at the time cap. A crash, a hang or garbage is
//!   a worded [`Refusal`]; the caller keeps running.
//!
//! - [`isolation_probe`]: starts the child's isolation check (story 4.16,
//!   AD-13) and reads its one line, for am-app's sandbox self-test.
//!
//! - [`Heap`]: the hard heap limit (DR-345, AD-30). Only the
//!   `agentic-extract` binary (and am-e2e's test build of it, the same
//!   code) declares a [`Heap`] as its global allocator, already limited to
//!   [`CHILD_HEAP_LIMIT`] from the process's first allocation
//!   ([`child_heap`]); [`child::main`] checks the limit and that this
//!   [`Heap`] is the process allocator before it reads. The `agentic`
//!   server keeps the system allocator (owner, 2026-12-13; `xtask
//!   check-forbid` refuses the attribute anywhere else). Every heap
//!   allocation of every parser is checked before memory is touched. Past it, the allocation fails and Rust aborts the child,
//!   which the parent words as [`Refusal::MemoryLimit`].
//!
//! Everything extracted is `UntrustedData`. No docx, pptx or xlsx-to-text
//! reader and no OCR exist here (AD-30, AD-31).
#![forbid(unsafe_code)]

mod archive;
pub mod child;
mod html;
mod parent;
mod pdf;
mod pdf_log;
mod pdf_mend;
mod pdf_warnings;
mod sheet;
mod text;

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

pub use archive::pack_zip;
pub use parent::{
    ChildCommand, Extraction, Extractor, Probe, ProbeAnswer, isolation_probe, read_confined,
    resolve, sheet_rows,
};
pub use pdf::{FLATE_LIMIT_ENV, flate_limit_mib};

/// The counting allocator a binary that runs the extract child declares as
/// its `#[global_allocator]` (docs/crate-notes/cap.md): the system
/// allocator behind one atomic count and a limit.
pub type Heap = cap::Cap<std::alloc::System>;

/// The value of the extract binary's `#[global_allocator]` static: limited
/// to [`CHILD_HEAP_LIMIT`] from the first allocation, before `main`.
pub const fn child_heap() -> Heap {
    cap::Cap::new(std::alloc::System, CHILD_HEAP_LIMIT as usize)
}

/// A [`Heap`] with no limit, for the unit test that a [`Heap`] which is
/// not the process allocator fails closed. Never a global allocator.
pub const fn unlimited_heap() -> Heap {
    cap::Cap::new(std::alloc::System, usize::MAX)
}

/// The most heap the extract child may hold at once (DR-345): all its Rust
/// allocations together, the input, its copies, the parsers' caches and the
/// answer included, counted in requested bytes (the system allocator's own
/// overhead is not counted: many tiny allocations can take several times
/// their count in resident memory, which `max_child_memory` bounds).
/// Measured for legitimate files at the default caps in the DR-345 plan
/// (worst 351 MiB); it is fixed, so raising `max_input_bytes`,
/// `max_expanded_bytes` or `max_pages` far past their defaults can refuse
/// legitimate files at this limit.
pub const CHILD_HEAP_LIMIT: u64 = 512 * 1024 * 1024;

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
    /// child past it. A second layer behind the child's hard heap limit
    /// ([`CHILD_HEAP_LIMIT`]), which stops every heap allocation first; this
    /// one also sees memory the heap limit does not count.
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
    /// A web page (story 12.1).
    Html,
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
    #[error("the file expands past the {cap}-byte limit; parsing stopped and nothing was kept")]
    ExpandedTooLarge { cap: u64 },
    #[error("the archive has {entries} entries, over the limit of {cap}; nothing was expanded")]
    TooManyEntries { entries: u64, cap: u32 },
    #[error("an archive entry is nested deeper than {cap} folders; nothing was kept")]
    TooDeep { cap: u32 },
    #[error("the page's elements are nested deeper than {cap} levels; nothing was kept")]
    NestedTooDeep { cap: u32 },
    #[error("archive entry {entry} was refused: {problem}; nothing was kept")]
    UnsafeEntry { entry: u64, problem: EntryProblem },
    #[error("the PDF has {pages} pages, over the {cap}-page limit; no text was extracted")]
    TooManyPages { pages: u64, cap: u32 },
    #[error(
        "the file was refused: page {page} could not be decoded (it is damaged, or it expands past the parser's limits); nothing was kept"
    )]
    PageNotDecoded { page: u32 },
    #[error(
        "the file was refused: the PDF reader reported a problem reading page {page}, so part of its text may be missing; nothing was kept"
    )]
    PageNotReadWhole { page: u32 },
    #[error(
        "the file was refused: the PDF reader reported a problem reading the document outside any one page, so part of its text may be missing; nothing was kept"
    )]
    DocumentNotReadWhole,
    /// Found by our own checks: the PDF reader leaves text out and reports
    /// nothing (story 5.37). The reason is named (owner, 2026-12-29).
    #[error("the file was refused: {why}, so part of its text may be missing; nothing was kept")]
    TextMayBeMissing { why: MissingText },
    #[error(
        "the file was refused: the PDF reader's problem reports cannot be watched in this process, so missing text could go unseen; nothing was kept"
    )]
    ReaderWarningsNotWatched,
    #[error("the file has more than {cap} rows, the limit; nothing was kept")]
    TooManyRows { cap: u64 },
    #[error(
        "the file was refused: parsing took longer than the {seconds} s time limit and was stopped; nothing was kept"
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
        "the file was refused: the parser needed more than its {cap}-byte memory limit and was stopped; nothing was kept"
    )]
    MemoryLimit { cap: u64 },
    #[error(
        "the file was refused: the parser stopped without an answer ({reason}); nothing was kept"
    )]
    ChildFailed { reason: String },
    /// Owner, 2026-12-14 (PR 184, question 2): the child ended before it
    /// began on the file (it could not be started, was killed at start, or
    /// exited before it read its input and wrote its mark). Nothing of the
    /// file was learnt, so the file is not blamed and a later try may read
    /// it. Only the parent says this: a child's own answer never can.
    #[error(
        "the file was not read: the parser stopped before it began on the file ({reason}); nothing was kept, and a later try may read it"
    )]
    NotStarted {
        reason: String,
        /// The child was running with its input when it stopped (a kill, a
        /// stop or an exit before its mark); false when it could not be
        /// launched at all (a fault of the Mac, never of the file).
        #[serde(default)]
        launched: bool,
    },
    #[error(
        "the file was refused: the parser's answer passed the {cap}-byte limit and was stopped; nothing was kept"
    )]
    OutputTooLarge { cap: u64 },
}

/// Why a PDF's text may be missing though its reader reported nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
pub enum MissingText {
    #[error("the PDF is encrypted, which keeps this app from reading all of it")]
    Encrypted,
    #[error("the PDF is damaged")]
    Damaged,
    #[error("page {page} is damaged")]
    DamagedPage { page: u32 },
    #[error("page {page} holds content too large or too damaged to read whole")]
    LargePage { page: u32 },
    #[error("a comment or form field is too large to read whole")]
    LargeAnnotation,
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
    Text {
        text: String,
        encoding: String,
    },
    /// A PDF where some pages gave no text (DR-345), or whose text the
    /// reader marked (DR-351): the text read, the page count, the pages
    /// (from 1, ascending) with no text read, and the marks.
    PartialText {
        text: String,
        pages: u32,
        without_text: Vec<u32>,
        marks: TextMarks,
    },
    NoTextLayer {
        pages: u32,
        marks: TextMarks,
    },
    Sheets(Vec<Sheet>),
    Entries(Vec<Entry>),
    Page(am_domain::PageContent),
}

/// What the PDF reader said about the text it kept (DR-351; owner,
/// 2026-12-14). Each mark keeps the text and makes the extract incomplete,
/// in the owner's words ([`Extraction::notice`]); any of them can apply.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextMarks {
    /// Some character codes could not be turned into characters: dropped,
    /// or a "?" put in their place. "incomplete: some characters couldn't
    /// be decoded".
    pub chars_missing: bool,
    /// A font has no character map (ToUnicode), so its codes were read as
    /// code points and the text may be wrong or missing; or the map inside an
    /// embedded font cannot be read (owner, 2026-12-28), which sets
    /// `chars_missing` too. "incomplete: text may be inaccurate (font has no
    /// character map)".
    pub no_char_map: bool,
    /// The reader found a dictionary where it expected a stream and read it
    /// as an empty stream (owner, 2026-12-14), or an object with no end
    /// marker, read up to the next object (owner, 2026-12-28). "incomplete:
    /// part of the file may not have been read".
    pub part_unread: bool,
}

impl TextMarks {
    /// Whether any mark is set.
    pub fn any(&self) -> bool {
        self.chars_missing || self.no_char_map || self.part_unread
    }

    /// Set every mark `other` sets as well.
    pub(crate) fn add(&mut self, other: TextMarks) {
        self.chars_missing |= other.chars_missing;
        self.no_char_map |= other.no_char_map;
        self.part_unread |= other.part_unread;
    }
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
    parse_as(kind, None, caps, input)
}

/// [`parse`], with the charset a web page's response header named.
pub(crate) fn parse_as(
    kind: ExtractKind,
    charset: Option<&str>,
    caps: &ExtractCaps,
    input: &[u8],
) -> Result<Output, Refusal> {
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
        ExtractKind::Html => html::page(input, charset, caps, &deadline),
    }
}
