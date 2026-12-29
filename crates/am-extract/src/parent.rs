//! The parent side of the extract child (AD-30, AD-13). It takes only a
//! path confined to a linked folder (a `WorkspacePath`, built by [`resolve`])
//! or bytes already held as `UntrustedData`; reads a file only after checking
//! its size against the cap, and checks again after opening it that the
//! opened file is the one the path names and still lies inside the folder.
//! It then starts the child with an empty environment, a fresh empty
//! working folder, stderr read only for Rust's allocation-failure line
//! (its last 4 KiB kept, never shown) and stdio as the only channel
//! (am-app's command goes through `agentic __exec-clean`, which closes
//! every other descriptor). It caps what it reads back, kills the child at
//! the time limit, and words a crash, a hang or garbage as a [`Refusal`]:
//! an answer counts only with a clean exit, so a child that dies after
//! answering is refused too, never a partial success.
//! What comes back is `UntrustedData`, labelled with its source.

use std::fmt;
use std::io::Read;
use std::path::PathBuf;
use std::process::Stdio;

use am_domain::{FilePart, GrantRoot, UntrustedContent, UntrustedData, WorkspacePath};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::child::{Answer, Header, VERSION};
use crate::{ExtractCaps, ExtractKind, MissingText, Output, Refusal, TextMarks, timed_out};

/// The program and arguments that start the child. am-app gives
/// `agentic __exec-clean <dir>/agentic-extract __extract` (story 4.16 signs
/// `agentic-extract` into the App Sandbox on macOS and gives the command
/// only after its self-test, `am_app::extract::isolated_command`).
#[derive(Debug, Clone)]
pub struct ChildCommand {
    pub program: PathBuf,
    pub args: Vec<std::ffi::OsString>,
}

/// What a parse produced; every piece of content is `UntrustedData`.
#[derive(Debug, Clone)]
pub enum Extraction {
    /// Decoded text or a PDF's whole text layer.
    Text(UntrustedData),
    /// A PDF where some pages gave no text (DR-345), or whose text the
    /// reader marked (DR-351): not the whole document, or not exact.
    /// `without_text` lists the pages with no text (from 1, ascending; may
    /// be empty when a mark is set) out of `pages`; [`Extraction::notice`]
    /// says it all in words. A page counts as not read whether it is blank,
    /// scanned or failed to decode.
    PartialText {
        text: UntrustedData,
        pages: u32,
        without_text: Vec<u32>,
        marks: TextMarks,
    },
    /// A PDF whose pages hold no text (a scan): a result, not an error.
    NoTextLayer { pages: u32, marks: TextMarks },
    /// One part per sheet (csv and tsv: one), its rows as a JSON array of
    /// arrays of strings ([`sheet_rows`] reads it back).
    Sheets(Vec<UntrustedData>),
    /// One file part per archive entry, named by its path in the archive.
    Entries(Vec<UntrustedData>),
    /// A web page: the JSON text of an [`am_domain::PageContent`].
    Page(UntrustedData),
}

impl fmt::Display for Extraction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Extraction::Text(_) => write!(f, "text"),
            Extraction::PartialText {
                pages,
                without_text,
                marks,
                ..
            } => {
                let mut parts = Vec::new();
                if !without_text.is_empty() {
                    parts.push(format!(
                        "{} of {pages} pages with no text read",
                        without_text.len()
                    ));
                }
                if marks.chars_missing {
                    parts.push("some characters not decoded".to_string());
                }
                if marks.no_char_map {
                    parts.push("a font with no character map".to_string());
                }
                if marks.part_unread {
                    parts.push("part of the file may not have been read".to_string());
                }
                write!(f, "text, incomplete ({})", parts.join(", "))
            }
            Extraction::NoTextLayer { .. } => write!(f, "no text layer"),
            Extraction::Sheets(s) => write!(f, "{} sheets", s.len()),
            Extraction::Entries(e) => write!(f, "{} entries", e.len()),
            Extraction::Page(_) => write!(f, "a web page"),
        }
    }
}

impl Extraction {
    /// What is missing from this extract, in words, for whoever uses it:
    /// first the reader's marks in the owner's words (DR-351; 2026-12-14),
    /// then the pages with no text read, joined by "; ". `None` when
    /// nothing is known missing.
    pub fn notice(&self) -> Option<String> {
        match self {
            Extraction::PartialText {
                pages,
                without_text,
                marks,
                ..
            } => {
                let mut parts = mark_words(marks);
                if !without_text.is_empty() {
                    let which = if without_text.len() == 1 {
                        "page"
                    } else {
                        "pages"
                    };
                    parts.push(format!(
                        "incomplete: no text read from {which} {} of {pages}; they are blank or scanned, or a part of them could not be decoded, and any text on them is missing",
                        page_ranges(without_text)
                    ));
                }
                Some(parts.join("; "))
            }
            Extraction::NoTextLayer { pages, marks } => Some(if *pages == 1 {
                "no text read from its one page; it is blank or scanned, or a part of it could not be decoded"
                    .to_string()
            } else {
                format!(
                    "no text read from any of its {pages} pages; they are blank or scanned, or parts of them could not be decoded"
                )
            })
            .map(|pages_words| {
                let mut parts = mark_words(marks);
                parts.push(pages_words);
                parts.join("; ")
            }),
            Extraction::Text(_)
            | Extraction::Sheets(_)
            | Extraction::Entries(_)
            | Extraction::Page(_) => None,
        }
    }
}

/// The owner's words for each mark set (DR-351; 2026-12-14).
fn mark_words(marks: &TextMarks) -> Vec<String> {
    let mut words = Vec::new();
    if marks.chars_missing {
        words.push("incomplete: some characters couldn't be decoded".to_string());
    }
    if marks.no_char_map {
        words.push("incomplete: text may be inaccurate (font has no character map)".to_string());
    }
    if marks.part_unread {
        words.push("incomplete: part of the file may not have been read".to_string());
    }
    words
}

/// Ascending page numbers as ranges: `2-4, 7, 10-11`.
fn page_ranges(pages: &[u32]) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut i = 0;
    while i < pages.len() {
        let start = pages[i];
        let mut end = start;
        while i + 1 < pages.len() && pages[i + 1] == end + 1 {
            i += 1;
            end = pages[i];
        }
        parts.push(if start == end {
            start.to_string()
        } else {
            format!("{start}-{end}")
        });
        i += 1;
    }
    parts.join(", ")
}

/// The rows of one sheet part of [`Extraction::Sheets`].
pub fn sheet_rows(part: &UntrustedData) -> Option<Vec<Vec<String>>> {
    match part.content() {
        UntrustedContent::Text(t) => serde_json::from_str(t).ok(),
        UntrustedContent::File(_) => None,
    }
}

/// Resolve `rel` inside the linked folder `root`: refuse an absolute path
/// or `..` before touching the file system, then canonicalise (links
/// followed) and refuse a target outside the folder.
pub fn resolve(root: &GrantRoot, rel: &str) -> Result<WorkspacePath, Refusal> {
    WorkspacePath::check_relative(rel).map_err(|e| Refusal::Path(e.to_string()))?;
    let canonical = root
        .path()
        .join(rel)
        .canonicalize()
        .map_err(|_| Refusal::Path(format!("{rel} was not found in the linked folder")))?;
    WorkspacePath::confine(root, rel, canonical).map_err(|e| Refusal::Path(e.to_string()))
}

/// Story 4.11 (AD-30): resolve `rel` inside `root` ([`resolve`]) and read
/// it as [`Extractor`] reads a file, under `cap` bytes, with no parse: a
/// regular file with one link, still the confined path once opened.
pub fn read_confined(root: &GrantRoot, rel: &str, cap: u64) -> Result<Vec<u8>, Refusal> {
    read_confined_path(&resolve(root, rel)?, cap)
}

/// Read a confined file under the size cap. Before opening: a regular file
/// (not followed through a link) with one link, under the cap. After
/// opening, the opened file itself (fstat) must be a regular file with one
/// link, and the path, looked up again, must still be the confined path
/// inside its folder and name that same file (device and inode): a folder
/// on the path swapped for a link while it was opened, and swapped back,
/// is caught because the file opened is not the one the path now names.
fn read_confined_path(path: &WorkspacePath, cap: u64) -> Result<Vec<u8>, Refusal> {
    let shown = path.relative().to_string();
    let io = |e: std::io::Error| Refusal::Unreadable {
        reason: format!("{shown} could not be opened ({e})"),
    };
    let before = std::fs::symlink_metadata(path.absolute()).map_err(io)?;
    if !before.is_file() {
        return Err(Refusal::NotAFile { path: shown });
    }
    one_link(&before, &shown)?;
    if before.len() > cap {
        return Err(Refusal::TooLarge {
            bytes: before.len(),
            cap,
        });
    }
    // A pipe swapped in here would make this open wait for a writer; the
    // read runs under the time limit (see `extract_path`).
    let file = std::fs::File::open(path.absolute()).map_err(io)?;
    let opened = file.metadata().map_err(io)?;
    if !opened.is_file() {
        return Err(Refusal::NotAFile { path: shown });
    }
    one_link(&opened, &shown)?;
    let moved = || {
        Refusal::Path(format!(
            "the path {shown} changed while it was opened, so it was not read"
        ))
    };
    let again = path.absolute().canonicalize().map_err(|_| moved())?;
    if again != path.absolute() || !again.starts_with(path.root_path()) {
        return Err(moved());
    }
    let after = std::fs::symlink_metadata(path.absolute()).map_err(|_| moved())?;
    if !same_file(&opened, &after) || !same_file(&opened, &before) {
        return Err(moved());
    }
    if opened.len() > cap {
        return Err(Refusal::TooLarge {
            bytes: opened.len(),
            cap,
        });
    }
    let mut bytes = Vec::with_capacity(opened.len() as usize);
    file.take(cap + 1).read_to_end(&mut bytes).map_err(io)?;
    if bytes.len() as u64 > cap {
        return Err(Refusal::TooLarge {
            bytes: bytes.len() as u64,
            cap,
        });
    }
    Ok(bytes)
}

/// AD-30: a file with a second hard link may be reachable from outside the
/// folder under another name; it is not read.
#[cfg(unix)]
fn one_link(meta: &std::fs::Metadata, shown: &str) -> Result<(), Refusal> {
    use std::os::unix::fs::MetadataExt;
    if meta.nlink() > 1 {
        return Err(Refusal::Path(format!(
            "{shown} has more than one hard link, so it was not read"
        )));
    }
    Ok(())
}

#[cfg(not(unix))]
fn one_link(_meta: &std::fs::Metadata, _shown: &str) -> Result<(), Refusal> {
    Err(Refusal::Path(
        "reading a linked folder is not supported on this platform yet".into(),
    ))
}

#[cfg(unix)]
fn same_file(a: &std::fs::Metadata, b: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    (a.dev(), a.ino()) == (b.dev(), b.ino())
}

#[cfg(not(unix))]
fn same_file(_a: &std::fs::Metadata, _b: &std::fs::Metadata) -> bool {
    false
}

/// How many JSON strings an answer line holds (keys too), counted before
/// it is decoded: each becomes an allocation in this process.
fn json_strings(line: &[u8]) -> u64 {
    let (mut count, mut inside, mut escaped) = (0u64, false, false);
    for &b in line {
        if inside {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                inside = false;
            }
        } else if b == b'"' {
            inside = true;
            count += 1;
        }
    }
    count
}

/// The most strings an honest answer can hold under these caps: every cell
/// and sheet costs the child at least `CELL_COST` of its expansion budget,
/// and an archive entry is four strings, as is a web page's cell or link.
fn max_strings(kind: ExtractKind, caps: &ExtractCaps) -> u64 {
    let cells = caps.max_expanded_bytes / crate::sheet::CELL_COST;
    let cells = match kind {
        ExtractKind::Html => cells.saturating_mul(4),
        _ => cells,
    };
    cells.max(u64::from(caps.max_entries) * 4) + 64
}

fn not_understood() -> Refusal {
    Refusal::ChildFailed {
        reason: "its answer was not understood".into(),
    }
}

/// Check a decoded answer against the request and the caps again: a child
/// that lies (a compromised parser) gets no more through than an honest
/// one, and only the kind of answer its request can have.
fn check_answer(output: &Output, kind: ExtractKind, caps: &ExtractCaps) -> Result<(), Refusal> {
    let too_big = || Refusal::ExpandedTooLarge {
        cap: caps.max_expanded_bytes,
    };
    match (kind, output) {
        (ExtractKind::Text | ExtractKind::PdfText, Output::Text { text, .. }) => {
            if text.len() as u64 > caps.max_expanded_bytes {
                return Err(too_big());
            }
        }
        (
            ExtractKind::PdfText,
            Output::PartialText {
                text,
                pages,
                without_text,
                marks,
            },
        ) => {
            if text.len() as u64 > caps.max_expanded_bytes {
                return Err(too_big());
            }
            if *pages > caps.max_pages {
                return Err(Refusal::TooManyPages {
                    pages: u64::from(*pages),
                    cap: caps.max_pages,
                });
            }
            let ascending = without_text.windows(2).all(|w| w[0] < w[1]);
            let in_range = without_text.iter().all(|p| (1..=*pages).contains(p));
            // Partial means a page with no text or a mark (DR-351); never
            // every page (that is `NoTextLayer`).
            if (without_text.is_empty() && !marks.any())
                || without_text.len() >= *pages as usize
                || !ascending
                || !in_range
            {
                return Err(not_understood());
            }
        }
        (ExtractKind::PdfText, Output::NoTextLayer { pages, .. }) => {
            if *pages > caps.max_pages {
                return Err(Refusal::TooManyPages {
                    pages: u64::from(*pages),
                    cap: caps.max_pages,
                });
            }
        }
        (ExtractKind::Csv | ExtractKind::Tsv | ExtractKind::Xlsx, Output::Sheets(sheets)) => {
            let delimited = kind != ExtractKind::Xlsx;
            if delimited && (sheets.len() != 1 || !sheets[0].name.is_empty()) {
                return Err(not_understood());
            }
            let rows: u64 = sheets.iter().map(|s| s.rows.len() as u64).sum();
            if rows > caps.max_rows {
                return Err(Refusal::TooManyRows { cap: caps.max_rows });
            }
            let mut cost = 0u64;
            for sheet in sheets {
                if sheet.name.chars().count() > crate::sheet::MAX_SHEET_NAME {
                    return Err(not_understood());
                }
                cost += crate::sheet::SHEET_COST + sheet.name.len() as u64;
                for cell in sheet.rows.iter().flatten() {
                    cost += crate::sheet::CELL_COST + cell.len() as u64;
                }
            }
            if cost > caps.max_expanded_bytes {
                return Err(too_big());
            }
        }
        (ExtractKind::Zip, Output::Entries(entries)) => {
            if entries.len() as u64 > u64::from(caps.max_entries) {
                return Err(Refusal::TooManyEntries {
                    entries: entries.len() as u64,
                    cap: caps.max_entries,
                });
            }
            let bytes: u64 = entries.iter().map(|e| e.bytes.len() as u64).sum();
            if bytes > caps.max_expanded_bytes {
                return Err(too_big());
            }
            let mut seen = std::collections::HashSet::new();
            for (index, e) in entries.iter().enumerate() {
                if e.path.ends_with('/') || !seen.insert(e.path.as_str()) {
                    return Err(not_understood());
                }
                crate::archive::check_name(&e.path, caps).map_err(|p| p.at(index))?;
            }
        }
        (ExtractKind::Html, Output::Page(page)) => {
            let rows: u64 = page.tables.iter().map(|t| t.rows.len() as u64).sum();
            if rows > caps.max_rows {
                return Err(Refusal::TooManyRows { cap: caps.max_rows });
            }
            if crate::html::cost(page) > caps.max_expanded_bytes {
                return Err(too_big());
            }
        }
        _ => return Err(not_understood()),
    }
    Ok(())
}

/// A refusal from the child, rebuilt from its kind alone: only numbers and
/// fixed words pass, never text the child (or the file) chose.
fn from_child(refusal: Refusal, kind: ExtractKind, caps: &ExtractCaps) -> Refusal {
    let pdf = kind == ExtractKind::PdfText;
    let page_ok = |page: u32| pdf && page >= 1 && page <= caps.max_pages;
    match refusal {
        // A PDF refusal is believed only for a PDF request, naming a page
        // between 1 and the page cap (review round 2).
        r @ (Refusal::PageNotDecoded { page } | Refusal::PageNotReadWhole { page })
            if page_ok(page) =>
        {
            r
        }
        r @ Refusal::TextMayBeMissing {
            why: MissingText::DamagedPage { page } | MissingText::LargePage { page },
        } if page_ok(page) => r,
        r @ (Refusal::DocumentNotReadWhole
        | Refusal::ReaderWarningsNotWatched
        | Refusal::TextMayBeMissing {
            why: MissingText::Encrypted | MissingText::Damaged | MissingText::LargeAnnotation,
        }) if pdf => r,
        Refusal::NestedTooDeep { .. } if kind == ExtractKind::Html => Refusal::NestedTooDeep {
            cap: crate::html::MAX_DEPTH,
        },
        r @ (Refusal::TooLarge { .. }
        | Refusal::ExpandedTooLarge { .. }
        | Refusal::TooManyEntries { .. }
        | Refusal::TooDeep { .. }
        | Refusal::UnsafeEntry { .. }
        | Refusal::TooManyPages { .. }
        | Refusal::TooManyRows { .. }
        | Refusal::TimedOut { .. }
        | Refusal::NotText
        | Refusal::NotXlsx) => r,
        Refusal::Unreadable { .. } => Refusal::Unreadable {
            reason: match kind {
                ExtractKind::Text => "it could not be decoded as text",
                ExtractKind::PdfText => "it is not a PDF this app can read",
                ExtractKind::Csv | ExtractKind::Tsv => "its rows could not be read",
                ExtractKind::Xlsx => "the workbook could not be read",
                ExtractKind::Zip => "it is not a zip archive this app can read",
                ExtractKind::Html => "it is not a web page this app can read",
            }
            .into(),
        },
        _ => Refusal::ChildFailed {
            reason: "its answer was not understood".into(),
        },
    }
}

/// Whether the stopped child had sent anything not yet read (its mark, say):
/// a byte already in the pipe means it began on the file before the stop.
async fn sent_anything(stdout: &mut tokio::process::ChildStdout) -> bool {
    let mut byte = [0u8; 1];
    matches!(
        tokio::time::timeout(
            std::time::Duration::from_millis(200),
            stdout.read(&mut byte)
        )
        .await,
        Ok(Ok(1))
    )
}

/// The child's resident memory in bytes, or `None` once it is gone.
#[cfg(target_os = "macos")]
async fn resident_bytes(pid: u32) -> Option<u64> {
    let out = tokio::process::Command::new("/bin/ps")
        .args(["-o", "rss=", "-p", &pid.to_string()])
        .env_clear()
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .await
        .ok()?;
    let kib: u64 = String::from_utf8_lossy(&out.stdout).trim().parse().ok()?;
    Some(kib * 1024)
}

#[cfg(target_os = "linux")]
async fn resident_bytes(pid: u32) -> Option<u64> {
    let status = tokio::fs::read_to_string(format!("/proc/{pid}/status"))
        .await
        .ok()?;
    let line = status.lines().find(|l| l.starts_with("VmRSS:"))?;
    let kib: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kib * 1024)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
async fn resident_bytes(_pid: u32) -> Option<u64> {
    None
}

/// Resolves with a refusal when the child's resident memory passes
/// `cap`, or when its memory cannot be read while it runs (the cap never
/// lapses silently); never while it stays under the cap. On macOS this is
/// resident memory, which leaves out compressed pages, so the cap there is
/// soft under memory pressure (the PR's owner question).
async fn memory_watch(pid: Option<u32>, cap: u64) -> Refusal {
    let Some(pid) = pid else {
        return Refusal::ChildFailed {
            reason: "its memory could not be checked".into(),
        };
    };
    let mut tick = tokio::time::interval(std::time::Duration::from_millis(50));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut misses = 0;
    loop {
        tick.tick().await;
        match resident_bytes(pid).await {
            Some(b) if b > cap => return Refusal::MemoryLimit { cap },
            Some(_) => misses = 0,
            None => {
                misses += 1;
                // A child that has exited is reaped by the read side well
                // within this many ticks.
                if misses >= 20 {
                    return Refusal::ChildFailed {
                        reason: "its memory could not be checked".into(),
                    };
                }
            }
        }
    }
}

/// Kill the child's process group: the child leads it (`group` is its pid,
/// taken at spawn). DR-350 (owner, 2026-12-14: "Kill the child's process
/// group before reaping, not after"): call this only while the child is
/// not yet reaped. Until then its pid, and so the group id, cannot be
/// given to another process, so the signal reaches only this parse's
/// processes; after the reap the id may name an unrelated group.
async fn kill_group(group: Option<u32>) {
    #[cfg(unix)]
    if let Some(pid) = group {
        let _ = tokio::process::Command::new("/bin/kill")
            .args(["-KILL", "--", &format!("-{pid}")])
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await;
    }
    #[cfg(not(unix))]
    let _ = group;
}

/// The one place a started child is reaped (DR-350): its group is killed
/// first, and the child itself by its pid (in case it left the group),
/// then the child is waited for. A child whose output has closed
/// has answered and is exiting (its stdout closes only at exit), and a
/// kill does not change the status of a process already exiting, so a
/// good exit stays good; a child that closed its output early and ran on
/// ends by the signal, a refusal (fail closed). Nothing it started
/// outlives the parse, whatever the outcome.
async fn stop_and_reap(
    child: &mut tokio::process::Child,
    group: Option<u32>,
) -> std::io::Result<std::process::ExitStatus> {
    kill_group(group).await;
    // Not reaped yet, so the pid is still this child's.
    let _ = child.start_kill();
    child.wait().await
}

/// Stop the child at a limit (time, memory) the same way, the outcome
/// already decided.
async fn kill_all(child: &mut tokio::process::Child, group: Option<u32>) {
    let _ = stop_and_reap(child, group).await;
}

pub struct Extractor {
    command: ChildCommand,
    caps: ExtractCaps,
}

impl Extractor {
    pub fn new(command: ChildCommand, caps: ExtractCaps) -> Extractor {
        Extractor { command, caps }
    }

    pub fn caps(&self) -> &ExtractCaps {
        &self.caps
    }

    /// Resolve `rel` in the linked folder and extract it.
    pub async fn extract_file(
        &self,
        root: &GrantRoot,
        rel: &str,
        kind: ExtractKind,
    ) -> Result<Extraction, Refusal> {
        let path = resolve(root, rel)?;
        self.extract_path(&path, kind).await
    }

    /// Extract a confined file, labelled `file:<folder>/<path>@<sha256>`.
    pub async fn extract_path(
        &self,
        path: &WorkspacePath,
        kind: ExtractKind,
    ) -> Result<Extraction, Refusal> {
        let owned = path.clone();
        let cap = self.caps.max_input_bytes;
        // One time limit covers the read and the parse together.
        let deadline = tokio::time::Instant::now() + self.caps.time_limit;
        let read = tokio::task::spawn_blocking(move || read_confined_path(&owned, cap));
        let bytes = tokio::time::timeout_at(deadline, read)
            .await
            .map_err(|_| timed_out(self.caps.time_limit))?
            .map_err(|e| Refusal::Unreadable {
                reason: format!("the read did not finish ({e})"),
            })??;
        let label = format!(
            "file:{}/{}@{}",
            path.root_id(),
            path.relative(),
            hex::encode(Sha256::digest(&bytes))
        );
        let output = self.run(kind, None, bytes, deadline).await?;
        Ok(label_output(&label, output))
    }

    /// Read a web page's bytes (story 12.1): the JSON text of an
    /// [`am_domain::PageContent`], labelled `label`. `charset` is the one
    /// its response header named.
    pub async fn extract_page(
        &self,
        label: &str,
        charset: Option<String>,
        bytes: Vec<u8>,
    ) -> Result<UntrustedData, Refusal> {
        if bytes.len() as u64 > self.caps.max_input_bytes {
            return Err(Refusal::TooLarge {
                bytes: bytes.len() as u64,
                cap: self.caps.max_input_bytes,
            });
        }
        // A longer name is no charset's, and must not fill the header line.
        let charset = charset.filter(|c| c.len() <= 64);
        let deadline = tokio::time::Instant::now() + self.caps.time_limit;
        let output = self.run(ExtractKind::Html, charset, bytes, deadline);
        match label_output(label, output.await?) {
            Extraction::Page(page) => Ok(page),
            _ => Err(not_understood()),
        }
    }

    /// Extract bytes already held as an untrusted file part (an archive
    /// from a download, say); the parts keep its label as their prefix.
    pub async fn extract_untrusted(
        &self,
        data: &UntrustedData,
        kind: ExtractKind,
    ) -> Result<Extraction, Refusal> {
        let UntrustedContent::File(file) = data.content() else {
            return Err(Refusal::NotAFile {
                path: data.label().to_string(),
            });
        };
        if file.bytes.len() as u64 > self.caps.max_input_bytes {
            return Err(Refusal::TooLarge {
                bytes: file.bytes.len() as u64,
                cap: self.caps.max_input_bytes,
            });
        }
        let deadline = tokio::time::Instant::now() + self.caps.time_limit;
        let output = self.run(kind, None, file.bytes.clone(), deadline).await?;
        Ok(label_output(data.label(), output))
    }

    /// One child, one request, one answer.
    async fn run(
        &self,
        kind: ExtractKind,
        charset: Option<String>,
        bytes: Vec<u8>,
        deadline: tokio::time::Instant,
    ) -> Result<Output, Refusal> {
        let failed = |reason: String| Refusal::ChildFailed { reason };
        // Before the child has the file, an end is never the file's.
        let not_launched = |reason: String| Refusal::NotStarted {
            reason,
            launched: false,
        };
        let not_started = |reason: String| Refusal::NotStarted {
            reason,
            launched: true,
        };
        let cwd = tempfile::tempdir()
            .map_err(|e| not_launched(format!("no working folder could be made for it: {e}")))?;
        let mut command = tokio::process::Command::new(&self.command.program);
        // Its own process group, so a kill reaches anything it started.
        #[cfg(unix)]
        command.process_group(0);
        let mut child = command
            .args(&self.command.args)
            .env_clear()
            // The one variable the child gets: pdf_oxide's in-stream
            // decompression limit, from the expansion cap.
            .env(
                crate::pdf::FLATE_LIMIT_ENV,
                crate::pdf::flate_limit_mib(&self.caps).to_string(),
            )
            .current_dir(cwd.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| not_launched(format!("it could not be started: {e}")))?;
        let header = Header {
            v: VERSION,
            kind,
            caps: self.caps,
            len: bytes.len() as u64,
            charset,
        };
        let mut request = serde_json::to_vec(&header)
            .map_err(|e| not_launched(format!("the request could not be written: {e}")))?;
        request.push(b'\n');
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| not_launched("it has no input".into()))?;
        let mut stdout = child
            .stdout
            .take()
            .ok_or_else(|| not_launched("it has no output".into()))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| not_launched("it has no error output".into()))?;
        // Drained beside the read, so a child that writes there cannot
        // block; only the tail is kept, and only for `heap_exhausted`.
        let tail = tokio::spawn(stderr_tail(stderr));
        // The input is written beside the read, so a child that answers
        // before it has read everything cannot block on a full pipe.
        let writer = tokio::spawn(async move {
            let _ = stdin.write_all(&request).await;
            let _ = stdin.write_all(&bytes).await;
            let _ = stdin.shutdown().await;
        });
        let cap = crate::answer_cap(&self.caps);
        let memory = self.caps.max_child_memory;
        let group = child.id();
        let watch = memory_watch(group, memory);
        // Set once the child's first byte (its mark, or anything) arrives:
        // a stop before it (the time limit, the memory watch) is not the
        // file's (PR 184, question 2).
        let began = std::sync::atomic::AtomicBool::new(false);
        let work = async {
            let mut answer = Vec::new();
            let mut first = [0u8; 1];
            let n = stdout
                .read(&mut first)
                .await
                .map_err(|e| failed(format!("its answer could not be read: {e}")))?;
            if n == 1 {
                began.store(true, std::sync::atomic::Ordering::SeqCst);
                answer.push(first[0]);
                // One more byte for the child's `BEGAN` mark.
                (&mut stdout)
                    .take(cap + 1)
                    .read_to_end(&mut answer)
                    .await
                    .map_err(|e| failed(format!("its answer could not be read: {e}")))?;
            }
            let marked = usize::from(answer.first() == Some(&crate::child::BEGAN));
            if (answer.len() - marked) as u64 > cap {
                return Err(Refusal::OutputTooLarge { cap });
            }
            let status = stop_and_reap(&mut child, group)
                .await
                .map_err(|e| failed(format!("it could not be waited for: {e}")))?;
            Ok((answer, status))
        };
        let outcome = tokio::time::timeout_at(deadline, async {
            tokio::select! {
                // The child's answer first: a mark already sent is read
                // before a stop is believed (PR 184 final review).
                biased;
                done = work => done,
                refusal = watch => Err(refusal),
            }
        })
        .await;
        writer.abort();
        let mut had_begun = began.load(std::sync::atomic::Ordering::SeqCst);
        let (answer, status) = match outcome {
            Err(_) => {
                tail.abort();
                kill_all(&mut child, group).await;
                had_begun = had_begun || sent_anything(&mut stdout).await;
                if !had_begun {
                    return Err(not_started(format!(
                        "it had not begun on the file when the {} s time limit passed",
                        self.caps.time_limit.as_secs_f64()
                    )));
                }
                return Err(timed_out(self.caps.time_limit));
            }
            Ok(Err(refusal)) => {
                tail.abort();
                kill_all(&mut child, group).await;
                had_begun = had_begun || sent_anything(&mut stdout).await;
                if !had_begun {
                    return Err(not_started(format!(
                        "it was stopped before it began on the file: {refusal}"
                    )));
                }
                return Err(refusal);
            }
            Ok(Ok(done)) => done,
        };
        // The child began on the file when it wrote its mark, or anything.
        let began = !answer.is_empty();
        let marked = answer.first() == Some(&crate::child::BEGAN);
        let answer = match answer.split_first() {
            Some((&crate::child::BEGAN, rest)) => rest.to_vec(),
            _ => answer,
        };
        if !status.success() {
            // Its group was killed before the reap, so nothing should hold
            // stderr open now; wait for its tail briefly all the same.
            let abort = tail.abort_handle();
            let tail = match tokio::time::timeout(STDERR_WAIT, tail).await {
                Ok(Ok(t)) => t,
                _ => Vec::new(),
            };
            abort.abort();
            if heap_exhausted(&status, &tail) {
                return Err(Refusal::MemoryLimit {
                    cap: crate::CHILD_HEAP_LIMIT,
                });
            }
            let reason = match status.code() {
                Some(crate::child::HEAP_NOT_SET) => "its memory limit could not be set".into(),
                Some(code) => format!("it exited with code {code}"),
                None => exit_signal(&status),
            };
            // Before its mark, the launcher's own codes (it could not become
            // the helper) and the helper's codes from before it reads its
            // input (a wrong command line, no memory limit) are launch
            // failures: never the file's, never counted against it. The
            // helper never exits with the launcher's codes
            // (`child::EXIT_CODES`, tested).
            let before_input = status.code().is_some_and(|c| {
                crate::child::LAUNCHER_CODES.contains(&c)
                    || c == crate::child::WRONG_COMMAND_LINE
                    || c == crate::child::HEAP_NOT_SET
            });
            return Err(if began {
                failed(reason)
            } else if before_input {
                not_launched(reason)
            } else {
                not_started(reason)
            });
        }
        tail.abort();
        let line = answer.strip_suffix(b"\n").unwrap_or(&answer);
        if line.contains(&b'\n') {
            return Err(failed("its answer was not understood".into()));
        }
        if json_strings(line) > max_strings(kind, &self.caps) {
            return Err(failed("its answer was not understood".into()));
        }
        match serde_json::from_slice::<Answer>(line) {
            Ok(Answer::Ok(output)) => {
                check_answer(&output, kind, &self.caps)?;
                Ok(output)
            }
            // The child's own refusals before its mark (a header from
            // another build, input that ended early) are not the file's.
            Ok(Answer::Refused(Refusal::ChildFailed { reason })) if !marked => {
                Err(not_launched(format!("it refused the request: {reason}")))
            }
            Ok(Answer::Refused(refusal)) => Err(from_child(refusal, kind, &self.caps)),
            Err(_) => Err(failed("its answer was not understood".into())),
        }
    }
}

/// What the child's isolation check found (story 4.16, AD-13).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Probe {
    /// It opened and read the file (`bytes` read, at most 64), connected,
    /// or sent (`bytes` sent).
    Reached { bytes: u64 },
    /// The OS refused it: `os_error` is the error number (EPERM, 1, from
    /// the App Sandbox), 0 when the error had none.
    Refused { os_error: i32 },
}

/// The isolation check's answer and the line it printed (fixed words and
/// numbers only; the trust tests check no content is in it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeAnswer {
    pub outcome: Probe,
    pub output: String,
}

/// The most of the isolation check's output that is read.
const PROBE_OUTPUT: usize = 256;

/// Start `command` (the helper's `__isolation-check <what> <arg>`, through
/// whatever launcher the caller puts in front) the way a parse starts: an
/// empty environment, a fresh empty working folder, its own process group,
/// stdin closed, stderr discarded; kill it at `limit`. `Err` says in words
/// why there is no answer: it could not start, it did not answer in time,
/// it exited badly (a crash, such as a sandboxed helper without its
/// Info.plist) or it printed anything but one line of the expected words.
pub async fn isolation_probe(
    command: &ChildCommand,
    limit: std::time::Duration,
) -> Result<ProbeAnswer, String> {
    let cwd = tempfile::tempdir()
        .map_err(|e| format!("no working folder could be made for the helper: {e}"))?;
    let mut cmd = tokio::process::Command::new(&command.program);
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = cmd
        .args(&command.args)
        .env_clear()
        .current_dir(cwd.path())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("the helper could not be started: {e}"))?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| "the helper has no output".to_string())?;
    let group = child.id();
    let work = async {
        // At most one byte past the limit is read, so a helper that
        // prints on and on is refused, not buffered.
        let mut answer = Vec::new();
        (&mut stdout)
            .take(PROBE_OUTPUT as u64 + 1)
            .read_to_end(&mut answer)
            .await
            .map_err(|e| format!("the helper's answer could not be read: {e}"))?;
        if answer.len() > PROBE_OUTPUT {
            return Err("the helper's answer was not understood".to_string());
        }
        let status = stop_and_reap(&mut child, group)
            .await
            .map_err(|e| format!("the helper could not be waited for: {e}"))?;
        Ok((answer, status))
    };
    let Ok(done) = tokio::time::timeout(limit, work).await else {
        kill_all(&mut child, group).await;
        return Err(format!(
            "the helper did not answer within {} s",
            limit.as_secs_f64()
        ));
    };
    let (stdout, status) = match done {
        Ok(done) => done,
        Err(e) => {
            kill_all(&mut child, group).await;
            return Err(e);
        }
    };
    if !status.success() {
        return Err(match status.code() {
            Some(code) => format!("the helper exited with code {code}"),
            None => format!("the helper exited: {}", exit_signal(&status)),
        });
    }
    let output = String::from_utf8_lossy(&stdout).into_owned();
    let not_understood = || "the helper's answer was not understood".to_string();
    let line = output.strip_suffix('\n').ok_or_else(not_understood)?;
    let (word, number) = line.split_once(' ').ok_or_else(not_understood)?;
    let outcome = match word {
        "reached" => Probe::Reached {
            bytes: number.parse().map_err(|_| not_understood())?,
        },
        "refused" => Probe::Refused {
            os_error: number.parse().map_err(|_| not_understood())?,
        },
        _ => return Err(not_understood()),
    };
    Ok(ProbeAnswer { outcome, output })
}

/// How long the parent waits for the end of a failed child's stderr.
const STDERR_WAIT: std::time::Duration = std::time::Duration::from_millis(500);
/// How much of the end of the child's stderr is kept.
const STDERR_TAIL: usize = 4096;

/// Read `stderr` to its end, keeping only its last [`STDERR_TAIL`] bytes.
async fn stderr_tail(mut stderr: tokio::process::ChildStderr) -> Vec<u8> {
    let mut tail = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        match stderr.read(&mut buf).await {
            Ok(0) | Err(_) => return tail,
            Ok(n) => {
                tail.extend_from_slice(&buf[..n]);
                if tail.len() > STDERR_TAIL {
                    tail.drain(..tail.len() - STDERR_TAIL);
                }
            }
        }
    }
}

/// The child died on an allocation past its heap limit: Rust's default
/// allocation-error handler writes `memory allocation of N bytes failed`
/// on stderr (then a `note: run with RUST_BACKTRACE=1 ...` line) and
/// aborts (SIGABRT). Only this shape, as the last line but such notes, is
/// read from stderr; its text is never passed on.
#[cfg(unix)]
fn heap_exhausted(status: &std::process::ExitStatus, tail: &[u8]) -> bool {
    use std::os::unix::process::ExitStatusExt;
    const SIGABRT: i32 = 6;
    if status.signal() != Some(SIGABRT) {
        return false;
    }
    let text = String::from_utf8_lossy(tail);
    let Some(last) = text
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty() && !l.starts_with("note: "))
    else {
        return false;
    };
    last.strip_prefix("memory allocation of ")
        .and_then(|rest| rest.strip_suffix(" bytes failed"))
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

#[cfg(not(unix))]
fn heap_exhausted(_status: &std::process::ExitStatus, _tail: &[u8]) -> bool {
    false
}

#[cfg(unix)]
fn exit_signal(status: &std::process::ExitStatus) -> String {
    use std::os::unix::process::ExitStatusExt;
    match status.signal() {
        Some(sig) => format!("it was ended by signal {sig}"),
        None => "it ended without an exit code".into(),
    }
}

#[cfg(not(unix))]
fn exit_signal(_status: &std::process::ExitStatus) -> String {
    "it ended without an exit code".into()
}

fn label_output(label: &str, output: Output) -> Extraction {
    match output {
        Output::Text { text, .. } => Extraction::Text(UntrustedData::text(label, text)),
        Output::PartialText {
            text,
            pages,
            without_text,
            marks,
        } => Extraction::PartialText {
            text: UntrustedData::text(label, text),
            pages,
            without_text,
            marks,
        },
        Output::NoTextLayer { pages, marks } => Extraction::NoTextLayer { pages, marks },
        Output::Page(page) => Extraction::Page(UntrustedData::text(
            label,
            serde_json::to_string(&page).unwrap_or_else(|_| "{}".into()),
        )),
        Output::Sheets(sheets) => Extraction::Sheets(
            sheets
                .into_iter()
                .map(|s| {
                    let part_label = if s.name.is_empty() {
                        label.to_string()
                    } else {
                        format!("{label}#sheet={}", s.name)
                    };
                    let rows = serde_json::to_string(&s.rows).unwrap_or_else(|_| "[]".into());
                    UntrustedData::text(part_label, rows)
                })
                .collect(),
        ),
        Output::Entries(entries) => Extraction::Entries(
            entries
                .into_iter()
                .map(|e| {
                    UntrustedData::file(
                        format!("{label}!{}", e.path),
                        FilePart {
                            name: e.path,
                            media_type: "application/octet-stream".into(),
                            bytes: e.bytes,
                        },
                    )
                })
                .collect(),
        ),
    }
}
