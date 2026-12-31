//! The connector model's core (story 4.7, AD-39, AD-30): a Source as the
//! engine reads it, the `Connector`, `SourceState` and `FileExtract` ports,
//! and the cleanup policy of a Local Repository. Value types and traits
//! only; the adapters live in am-connectors (the connector), am-store (the
//! state) and am-app (the extractor), so am-engine names none of them.

use crate::{BoxFuture, UntrustedData};

/// What a Local Repository load does with a dropped file once the
/// transaction that stored its record committed (AD-30, AD-39; owner,
/// 2026-12-14: "Default after loading is move to drop-archive/, not delete;
/// delete is an option the owner chooses").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CleanupPolicy {
    /// Move the file to `drop-archive/<source-id>/` (the default).
    #[default]
    Archive,
    /// Remove the file: the owner's choice, confirmed by typing the
    /// Source id at a Reload (AD-15, stories 4.17 and 4.18c).
    Delete,
    /// Leave the file where it is.
    Keep,
}

impl CleanupPolicy {
    /// The config word: `archive`, `delete` or `keep`.
    pub fn parse(word: &str) -> Option<CleanupPolicy> {
        match word {
            "archive" => Some(CleanupPolicy::Archive),
            "delete" => Some(CleanupPolicy::Delete),
            "keep" => Some(CleanupPolicy::Keep),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            CleanupPolicy::Archive => "archive",
            CleanupPolicy::Delete => "delete",
            CleanupPolicy::Keep => "keep",
        }
    }
    /// The less destructive of two policies (keep, then archive, then
    /// delete): an owed cleanup uses the less destructive of the policy it
    /// was loaded under and the current one, so a switch to `delete` never
    /// reaches a file loaded before it (owner, 2026-12-14).
    pub fn least_destructive(self, other: CleanupPolicy) -> CleanupPolicy {
        let rank = |p: CleanupPolicy| match p {
            CleanupPolicy::Keep => 0,
            CleanupPolicy::Archive => 1,
            CleanupPolicy::Delete => 2,
        };
        if rank(other) < rank(self) {
            other
        } else {
            self
        }
    }
}

/// A Source's limits as a load applies them, each checked before the item
/// it would pass (AD-39).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoadLimits {
    /// Files claimed in one load.
    pub max_items: u32,
    /// Bytes of the files claimed in one load, together.
    pub max_bytes: u64,
    /// Loads of the Source started in the last 24 hours; `None`: no limit.
    pub max_loads_per_day: Option<u32>,
}

impl Default for LoadLimits {
    /// The config's caps (AD-39): 10,000 items and 1 GB a load.
    fn default() -> Self {
        LoadLimits {
            max_items: 10_000,
            max_bytes: 1_000_000_000,
            max_loads_per_day: None,
        }
    }
}

/// A Source as the load runner reads it (from `sources/<id>.yaml`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceSpec {
    pub id: String,
    /// The connector type (`local-repository`).
    pub connector: String,
    pub owner_seat: String,
    pub cleanup: CleanupPolicy,
    /// The Source writes table rows (epic 12): refused by this runner.
    pub table_output: bool,
    pub limits: LoadLimits,
}

/// What identifies the very file a load hashed: a cleanup acts only on a
/// file that still has it, so a file replaced meanwhile is left alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileStamp {
    pub dev: u64,
    pub ino: u64,
    pub len: u64,
    /// Modified time, nanoseconds since the Unix epoch.
    pub modified_ns: i128,
    /// Status-change time (ctime), nanoseconds since the Unix epoch: an
    /// in-place rewrite that restores the length and mtime still moves it.
    pub changed_ns: i128,
}

impl FileStamp {
    /// The mtime as the store keeps it (ns, saturated to i64): the one value
    /// both the store and every comparison with it use.
    pub fn mtime_key(&self) -> i64 {
        i64::try_from(self.modified_ns).unwrap_or(if self.modified_ns < 0 {
            i64::MIN
        } else {
            i64::MAX
        })
    }
}

/// One item a connector acquired: for a Local Repository, a dropped file,
/// hashed. Its name is the file's own (untrusted words: shown, never
/// followed).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Acquired {
    pub name: String,
    pub size: u64,
    /// sha256 of the content, lowercase hex.
    pub sha256: String,
    pub stamp: FileStamp,
}

/// An entry an acquire passed over, and why in fixed words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Passed {
    pub name: String,
    pub why: String,
}

/// What an acquire found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Acquisition {
    /// Items ready to load, in name order.
    pub items: Vec<Acquired>,
    /// Entries not claimed (a link, a folder, a file still being written).
    pub passed: Vec<Passed>,
}

/// The owner-only, content-addressed copy of a file record
/// (`records/<source-id>/<sha256>`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptCopy {
    /// The copy's path relative to the runtime folder.
    pub path: String,
    /// This call made it (it did not exist before).
    pub created: bool,
}

/// What a cleanup did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CleanupDone {
    /// Moved to the archive folder, under this name.
    Archived(String),
    Deleted,
    Kept,
}

/// A connector type's adapter (AD-39). v0.1 has one, `local-repository`:
/// acquire scans the Source's drop folder; the engine claims each item
/// before it reads it, and calls `cleanup` only after the item's record
/// committed.
pub trait Connector: Send + Sync {
    /// The connector type.
    fn kind(&self) -> &'static str;
    /// The items ready to load now.
    fn acquire(&self) -> Result<Acquisition, String>;
    /// The item's bytes, at most `max`, refused unless they still hash to
    /// the item's sha256.
    fn read(&self, item: &Acquired, max: u64) -> Result<Vec<u8>, String>;
    /// Writes the item's bytes to `out` as they are read, whatever their
    /// size; an error unless they still hash to the item's sha256, and then
    /// `out` is of no use.
    fn read_into(&self, item: &Acquired, out: &mut dyn std::io::Write) -> Result<(), String>;
    /// The owner-only, content-addressed copy of the item, made from its
    /// file and checked against its sha256.
    fn keep_copy(&self, item: &Acquired) -> Result<KeptCopy, String>;
    /// Removes a copy this load made, after its record did not commit.
    fn forget_copy(&self, copy: &KeptCopy) -> Result<(), String>;
    /// Applies `policy` to the item's file; refused for a file that is no
    /// longer the one acquired.
    fn cleanup(&self, item: &Acquired, policy: CleanupPolicy) -> Result<CleanupDone, String>;
}

/// Where a Source's claim of a content hash stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClaimState {
    /// Claimed by a load that has not committed it; `claims` is 1 or 2,
    /// `running` whether that load is still running.
    Claimed { claims: u32, running: bool },
    /// Loaded; `file_name` is the name the file had when it was loaded.
    Loaded { file_name: String },
    /// Failed; `retry` when the cause was outside the file (the parser
    /// could not run, the store refused a write, a read failed), so the
    /// next load claims the content again.
    Failed { reason: String, retry: bool },
}

/// The incremental state of Sources (AD-39): what a load reads before it
/// claims an item.
pub trait SourceState: Send + Sync {
    fn claim_of(&self, source: &str, sha256: &str) -> Result<Option<ClaimState>, String>;
    /// The cleanup of the committed load of the content `sha256`.
    fn cleanup_of(&self, source: &str, sha256: &str) -> Result<Option<LoadedCleanup>, String>;
    /// Whether the parser failed to start on this very file (its content
    /// and identity) three times, so no load starts it again.
    fn held(&self, source: &str, sha256: &str, stamp: &FileStamp) -> Result<bool, String>;
}

/// A committed load's cleanup: the file's name then, the policy in force
/// then, and how it ran (`None` while owed; `Some(true)` when the file was
/// left in place, kept or after a failed cleanup; `Some(false)` when it
/// was moved or deleted).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedCleanup {
    pub file_name: String,
    /// The loaded file's device, inode and mtime (ns).
    pub dev: u64,
    pub ino: u64,
    pub modified_ns: i128,
    pub policy: CleanupPolicy,
    pub ran: Option<bool>,
}

/// What to extract a file as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtractAs {
    /// txt, md, csv, tsv, json: decoded to UTF-8.
    Text,
    /// A PDF's text layer.
    PdfText,
}

/// What an extract gave: the text (untrusted), and what is missing from
/// it in words.
#[derive(Debug, Clone)]
pub struct Extracted {
    pub text: Option<UntrustedData>,
    pub notice: Option<String>,
}

/// Why an extract gave nothing: `words` carry nothing of the file;
/// `retry` when the cause was outside the file (the parser could not be
/// isolated or started), so a later load may try the content again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractRefused {
    pub words: String,
    pub retry: bool,
    /// The parser failed to start on the file (it ended before it began):
    /// counted, and after a few the content is not retried (owner,
    /// 2026-12-14).
    pub start_failed: bool,
}

/// The text extractor as a port (AD-30, AD-13): am-app builds it from the
/// isolated extract child.
pub trait FileExtract: Send + Sync {
    fn extract(
        &self,
        kind: ExtractAs,
        label: String,
        bytes: Vec<u8>,
    ) -> BoxFuture<Result<Extracted, ExtractRefused>>;
}

/// Story 12.1 (AD-39): one page a Source asks for, as its owner seat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageRequest {
    pub source: String,
    pub seat: String,
    pub url: String,
    /// The Source's own hosts, which narrow the seat's; empty: the seat's
    /// alone. The egress client checks the seat's on every request.
    pub hosts: Vec<crate::HostPattern>,
    pub max_bytes: u64,
    /// The Source's own least time between two requests to a host; the
    /// fetcher never waits less than one second.
    pub min_interval_ms: u64,
}

/// A page as it came: nothing of it is trusted.
#[derive(Clone, PartialEq, Eq)]
pub struct FetchedPage {
    /// The address that answered, after any redirects.
    pub url: String,
    pub status: u16,
    pub content_type: Option<String>,
    pub body: Vec<u8>,
}

/// The page's own content stays out of a log.
impl std::fmt::Debug for FetchedPage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FetchedPage")
            .field("status", &self.status)
            .field("bytes", &self.body.len())
            .finish()
    }
}

/// Why a page was not read, in words that hold nothing of the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchRefused {
    /// robots.txt does not allow it, or could not be read: skipped.
    Robots(String),
    /// The seat or the Source may not reach the host.
    Blocked(String),
    Failed(String),
    /// The page did not come whole; the `bytes` that did count towards the
    /// load's limit.
    Cut {
        why: String,
        bytes: u64,
    },
}

/// The one way a website is fetched (AD-39): robots.txt first, the product
/// user agent, at least one second between two requests to a host.
pub trait Fetcher: Send + Sync {
    fn fetch(&self, request: PageRequest) -> BoxFuture<Result<FetchedPage, FetchRefused>>;
}

/// What the extract helper reads from a web page. Untrusted: it crosses
/// every port as the JSON text of an [`UntrustedData`].
#[derive(Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PageContent {
    pub title: String,
    /// The main content as Markdown.
    pub markdown: String,
    pub tables: Vec<PageTable>,
    pub links: Vec<PageLink>,
    /// The page's `<base href>`, as written.
    pub base: Option<String>,
}

/// The page's own content stays out of a log.
impl std::fmt::Debug for PageContent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PageContent")
            .field("tables", &self.tables.len())
            .field("links", &self.links.len())
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PageTable {
    pub headers: Vec<String>,
    pub rows: Vec<Vec<PageCell>>,
}

/// A table cell: its text and its first link's target, as written.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PageCell {
    pub text: String,
    pub link: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PageLink {
    pub text: String,
    pub url: String,
}

/// The HTML reader as a port (AD-13): am-app builds it from the isolated
/// extract child. `charset` is the response header's.
pub trait PageExtract: Send + Sync {
    fn extract_page(
        &self,
        label: String,
        charset: Option<String>,
        bytes: Vec<u8>,
    ) -> BoxFuture<Result<UntrustedData, ExtractRefused>>;
}

/// One row a page gives, checked against its table's column types. The
/// values are the page's, so whoever stores it marks it tainted.
#[derive(Clone, PartialEq, Eq)]
pub struct MappedRow {
    /// The key column's value, as JSON.
    pub key_json: String,
    /// The mapped columns, as a JSON object with sorted names.
    pub data_json: String,
    /// The sha256 of `data_json`: a row whose content did not change has
    /// the same.
    pub sha256: String,
}

impl std::fmt::Debug for MappedRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MappedRow")
            .field("sha256", &self.sha256)
            .finish_non_exhaustive()
    }
}

/// One page read: its size, which counts whether or not it gave rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageRead {
    pub bytes: u64,
    pub rows: Result<PageRows, FetchRefused>,
    /// Story 12.25: the units a paid service says it used, in its own
    /// words, which are untrusted ([`crate::money::reported_units`] reads
    /// them). `None` when it says nothing or the page is free.
    pub used: Option<String>,
}

/// What a page gave: its final address, its content's hash and its rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageRows {
    pub url: String,
    pub sha256: String,
    pub rows: Vec<MappedRow>,
    /// One line per row left out: its number, column and type, never a
    /// value.
    pub rejected: Vec<String>,
}

/// A connector whose items are pages that give table rows (AD-39).
pub trait PageConnector: Send + Sync {
    fn kind(&self) -> &'static str;
    /// The addresses of one load, in order, each once.
    fn pages(&self) -> Vec<String>;
    /// Story 12.25: the most units of a paid service that reading `url` can
    /// use, reserved before it is asked for; `None` for a free page.
    fn most_units(&self, _url: &str) -> Option<u64> {
        None
    }
    fn read(&self, url: String, max_bytes: u64) -> BoxFuture<PageRead>;
}

/// Story 4.32 (AD-43): the label of a Source record a step reads,
/// `source:<source id>/<file name>@<sha256>`: what its `record` input, its
/// prompt part and its fence name. The file name is untrusted text (a
/// fence escapes it); the store parses a label back by its last `@`.
pub fn record_label(source: &str, file_name: &str, sha256: &str) -> String {
    format!("source:{source}/{file_name}@{sha256}")
}

/// The (Source id, file name, sha256) a [`record_label`] names; `None`
/// when it is not one.
pub fn parse_record_label(label: &str) -> Option<(String, String, String)> {
    let rest = label.strip_prefix("source:")?;
    let (source, rest) = rest.split_once('/')?;
    let (name, sha) = rest.rsplit_once('@')?;
    let hex = sha.len() == 64
        && sha
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    (!source.is_empty() && hex).then(|| (source.to_string(), name.to_string(), sha.to_string()))
}

/// The owner-only copies of file records (story 4.32, AD-30, AD-39): the
/// engine reads a file record's bytes through this port when it attaches
/// the record to a step's request, never by a path.
pub trait RecordFiles: Send + Sync {
    /// The bytes of `source`'s record copy of the content `sha256`, at most
    /// `max`, refused unless they hash to `sha256`.
    fn read_copy(&self, source: &str, sha256: &str, max: u64) -> Result<Vec<u8>, String>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleanup_words_round_trip_and_archive_is_the_default() {
        for p in [
            CleanupPolicy::Archive,
            CleanupPolicy::Delete,
            CleanupPolicy::Keep,
        ] {
            assert_eq!(CleanupPolicy::parse(p.as_str()), Some(p));
        }
        assert_eq!(CleanupPolicy::parse("Delete"), None);
        assert_eq!(CleanupPolicy::default(), CleanupPolicy::Archive);
        use CleanupPolicy::{Archive, Delete, Keep};
        assert_eq!(Archive.least_destructive(Delete), Archive);
        assert_eq!(Delete.least_destructive(Archive), Archive);
        assert_eq!(Delete.least_destructive(Delete), Delete);
        assert_eq!(Keep.least_destructive(Delete), Keep);
        assert_eq!(Archive.least_destructive(Keep), Keep);
    }
}
