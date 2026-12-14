//! The parent side of the extract child (AD-30, AD-13). It takes only a
//! path confined to a linked folder (a `WorkspacePath`, built by [`resolve`])
//! or bytes already held as `UntrustedData`; reads a file only after checking
//! its size against the cap, and checks again after opening it that the
//! opened file is the one the path names and still lies inside the folder.
//! It then starts the child with an empty environment, a fresh empty
//! working folder, stderr discarded and stdio as the only channel
//! (am-app's command goes through `agentic __exec-clean`, which closes
//! every other descriptor). It caps what it reads back, kills the child at
//! the time limit, and words a crash, a hang or garbage as a [`Refusal`].
//! What comes back is `UntrustedData`, labelled with its source.

use std::fmt;
use std::io::Read;
use std::path::PathBuf;
use std::process::Stdio;

use am_domain::{FilePart, GrantRoot, UntrustedContent, UntrustedData, WorkspacePath};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::child::{Answer, Header, VERSION};
use crate::{ExtractCaps, ExtractKind, Output, Refusal, timed_out};

/// The program and arguments that start the child. am-app gives
/// `agentic __exec-clean <dir>/agentic-extract __extract` (story 16 signs
/// `agentic-extract` with the App Sandbox entitlement on macOS).
#[derive(Debug, Clone)]
pub struct ChildCommand {
    pub program: PathBuf,
    pub args: Vec<std::ffi::OsString>,
}

/// What a parse produced; every piece of content is `UntrustedData`.
#[derive(Debug, Clone)]
pub enum Extraction {
    /// Decoded text or a PDF's text layer.
    Text(UntrustedData),
    /// A PDF whose pages hold no text (a scan): a result, not an error.
    NoTextLayer { pages: u32 },
    /// One part per sheet (csv and tsv: one), its rows as a JSON array of
    /// arrays of strings ([`sheet_rows`] reads it back).
    Sheets(Vec<UntrustedData>),
    /// One file part per archive entry, named by its path in the archive.
    Entries(Vec<UntrustedData>),
}

impl fmt::Display for Extraction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Extraction::Text(_) => write!(f, "text"),
            Extraction::NoTextLayer { .. } => write!(f, "no text layer"),
            Extraction::Sheets(s) => write!(f, "{} sheets", s.len()),
            Extraction::Entries(e) => write!(f, "{} entries", e.len()),
        }
    }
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

/// Read a confined file under the size cap. Before opening: a regular file
/// (not followed through a link) with one link, under the cap. After
/// opening, the opened file itself (fstat) must be a regular file with one
/// link, and the path, looked up again, must still be the confined path
/// inside its folder and name that same file (device and inode): a folder
/// on the path swapped for a link while it was opened, and swapped back,
/// is caught because the file opened is not the one the path now names.
fn read_confined(path: &WorkspacePath, cap: u64) -> Result<Vec<u8>, Refusal> {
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
/// and an archive entry is four strings.
fn max_strings(caps: &ExtractCaps) -> u64 {
    (caps.max_expanded_bytes / crate::sheet::CELL_COST).max(u64::from(caps.max_entries) * 4) + 64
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
        (ExtractKind::PdfText, Output::NoTextLayer { pages }) => {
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
        _ => return Err(not_understood()),
    }
    Ok(())
}

/// A refusal from the child, rebuilt from its kind alone: only numbers and
/// fixed words pass, never text the child (or the file) chose.
fn from_child(refusal: Refusal, kind: ExtractKind) -> Refusal {
    match refusal {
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
            }
            .into(),
        },
        _ => Refusal::ChildFailed {
            reason: "its answer was not understood".into(),
        },
    }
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

/// Stop the child and anything it started: it leads its own process group.
async fn kill_all(child: &mut tokio::process::Child) {
    #[cfg(unix)]
    if let Some(pid) = child.id() {
        let _ = tokio::process::Command::new("/bin/kill")
            .args(["-KILL", "--", &format!("-{pid}")])
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await;
    }
    let _ = child.kill().await;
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
        let read = tokio::task::spawn_blocking(move || read_confined(&owned, cap));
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
        let output = self.run(kind, bytes, deadline).await?;
        Ok(label_output(&label, output))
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
        let output = self.run(kind, file.bytes.clone(), deadline).await?;
        Ok(label_output(data.label(), output))
    }

    /// One child, one request, one answer.
    async fn run(
        &self,
        kind: ExtractKind,
        bytes: Vec<u8>,
        deadline: tokio::time::Instant,
    ) -> Result<Output, Refusal> {
        let failed = |reason: String| Refusal::ChildFailed { reason };
        let cwd = tempfile::tempdir()
            .map_err(|e| failed(format!("no working folder could be made for it: {e}")))?;
        let mut command = tokio::process::Command::new(&self.command.program);
        // Its own process group, so a kill reaches anything it started.
        #[cfg(unix)]
        command.process_group(0);
        let mut child = command
            .args(&self.command.args)
            .env_clear()
            // The one variable the child gets: pdf_oxide's in-stream
            // FlateDecode limit, from the expansion cap.
            .env(
                crate::pdf::FLATE_LIMIT_ENV,
                crate::pdf::flate_limit_mib(&self.caps).to_string(),
            )
            .current_dir(cwd.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| failed(format!("it could not be started: {e}")))?;
        let header = Header {
            v: VERSION,
            kind,
            caps: self.caps,
            len: bytes.len() as u64,
        };
        let mut request = serde_json::to_vec(&header)
            .map_err(|e| failed(format!("the request could not be written: {e}")))?;
        request.push(b'\n');
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| failed("it has no input".into()))?;
        let mut stdout = child
            .stdout
            .take()
            .ok_or_else(|| failed("it has no output".into()))?;
        // The input is written beside the read, so a child that answers
        // before it has read everything cannot block on a full pipe.
        let writer = tokio::spawn(async move {
            let _ = stdin.write_all(&request).await;
            let _ = stdin.write_all(&bytes).await;
            let _ = stdin.shutdown().await;
        });
        let cap = crate::answer_cap(&self.caps);
        let memory = self.caps.max_child_memory;
        let watch = memory_watch(child.id(), memory);
        let work = async {
            let mut answer = Vec::new();
            (&mut stdout)
                .take(cap + 1)
                .read_to_end(&mut answer)
                .await
                .map_err(|e| failed(format!("its answer could not be read: {e}")))?;
            if answer.len() as u64 > cap {
                return Err(Refusal::OutputTooLarge { cap });
            }
            let status = child
                .wait()
                .await
                .map_err(|e| failed(format!("it could not be waited for: {e}")))?;
            Ok((answer, status))
        };
        let outcome = tokio::time::timeout_at(deadline, async {
            tokio::select! {
                done = work => done,
                refusal = watch => Err(refusal),
            }
        })
        .await;
        writer.abort();
        let (answer, status) = match outcome {
            Err(_) => {
                kill_all(&mut child).await;
                return Err(timed_out(self.caps.time_limit));
            }
            Ok(Err(refusal)) => {
                kill_all(&mut child).await;
                return Err(refusal);
            }
            Ok(Ok(done)) => done,
        };
        if !status.success() {
            return Err(failed(match status.code() {
                Some(code) => format!("it exited with code {code}"),
                None => exit_signal(&status),
            }));
        }
        let line = answer.strip_suffix(b"\n").unwrap_or(&answer);
        if line.contains(&b'\n') {
            return Err(failed("its answer was not understood".into()));
        }
        if json_strings(line) > max_strings(&self.caps) {
            return Err(failed("its answer was not understood".into()));
        }
        match serde_json::from_slice::<Answer>(line) {
            Ok(Answer::Ok(output)) => {
                check_answer(&output, kind, &self.caps)?;
                Ok(output)
            }
            Ok(Answer::Refused(refusal)) => Err(from_child(refusal, kind)),
            Err(_) => Err(failed("its answer was not understood".into())),
        }
    }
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
        Output::NoTextLayer { pages } => Extraction::NoTextLayer { pages },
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
