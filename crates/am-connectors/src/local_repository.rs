//! The `local-repository` connector (story 4.7, AD-39, AD-30): a Source's
//! drop folder, `drop/<source-id>/` in the runtime folder.
//!
//! - **Acquire** lists the folder's own entries (no subfolder is entered,
//!   so `drop-archive/`, which lies beside it, is never scanned). A file is
//!   an item only when it is a regular file with one name: a symlink, a
//!   hard link, a folder, a hidden file, a file modified in the last
//!   [`SETTLE`] or one that changes while it is hashed is passed over and
//!   left as it is. Each item is hashed (sha256) as it is read, from the
//!   very file listed (device and inode checked after the open).
//! - **Keep a copy** writes a file record's owner-only, content-addressed
//!   copy under `records/<source-id>/<sha256>` (a temporary file renamed
//!   into place, its hash checked).
//! - **Cleanup** acts only after the engine committed the item's record,
//!   only on a path confined to the drop folder (and, for `archive`, to a
//!   destination confined to `drop-archive/<source-id>/`), and only while
//!   the file is still the one hashed; an archive move never replaces a
//!   file already there. A file is made owner-only before it is archived
//!   (story 12.34), and a move that a crash cut in half is finished by the
//!   next start ([`LocalRepository::finish_moves`]).

use std::fs::{self, File, Metadata};
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use am_domain::{
    Access, Acquired, Acquisition, CleanupDone, CleanupPolicy, Connector, FileStamp, GrantRoot,
    KeptCopy, Passed, RuntimeLayout, WorkspacePath,
};
use sha2::{Digest, Sha256};

/// A file modified more recently than this is taken to be still being
/// written and is left for a later load.
pub const SETTLE: Duration = Duration::from_secs(2);

/// Why a file modified within [`SETTLE`] is not an item yet.
const STILL_WRITTEN: &str = "it is still being written; a later load takes it";

/// Name endings of downloads that have not finished.
const UNFINISHED: [&str; 3] = [".part", ".crdownload", ".download"];

pub struct LocalRepository {
    source: String,
    runtime: PathBuf,
    drop: PathBuf,
    archive: PathBuf,
    records: PathBuf,
}

impl LocalRepository {
    /// The Source type this connector serves.
    pub const KIND: &'static str = "local-repository";

    /// The connector of the Source `source` in the runtime folder `layout`.
    pub fn new(layout: &RuntimeLayout, source: &str) -> LocalRepository {
        LocalRepository {
            source: source.to_string(),
            runtime: layout.dir().to_path_buf(),
            drop: layout.drop(source),
            archive: layout.drop_archive(source),
            records: layout.records_of(source),
        }
    }

    /// The drop folder, made owner-only when missing, resolved.
    pub fn drop_folder_made(&self) -> Result<PathBuf, String> {
        self.folder(&self.drop)
    }

    /// The folder, owner-only, with any missing folder up to the runtime
    /// folder made owner-only too; refused when it is a link or a file.
    fn folder(&self, dir: &Path) -> Result<PathBuf, String> {
        if !dir.starts_with(&self.runtime) {
            return Err(format!("{} is outside the runtime folder", dir.display()));
        }
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .map_err(|e| format!("cannot make the folder {}: {e}", dir.display()))?;
        let meta = fs::symlink_metadata(dir)
            .map_err(|e| format!("cannot read the folder {}: {e}", dir.display()))?;
        if !meta.file_type().is_dir() {
            return Err(format!("{} is not a folder", dir.display()));
        }
        dir.canonicalize()
            .map_err(|e| format!("cannot resolve the folder {}: {e}", dir.display()))
    }

    /// Story 4.32: how many files in the drop folder are still being
    /// written (regular files, not hidden, modified within [`SETTLE`]): a
    /// watch looks again once they settle. Nothing is followed or opened.
    pub fn settling(&self) -> Result<u32, String> {
        let entries = match fs::read_dir(&self.drop) {
            Ok(e) => e,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
            Err(e) => return Err(format!("cannot list the drop folder: {e}")),
        };
        let now = SystemTime::now();
        let mut n = 0;
        for entry in entries {
            let entry = entry.map_err(|e| format!("cannot list the drop folder: {e}"))?;
            let name = entry.file_name();
            if name.to_string_lossy().starts_with('.') {
                continue;
            }
            let Ok(meta) = fs::symlink_metadata(entry.path()) else {
                continue;
            };
            if meta.file_type().is_file()
                && not_an_item(&name.to_string_lossy(), &meta, now) == Some(STILL_WRITTEN)
            {
                n += 1;
            }
        }
        Ok(n)
    }

    /// Story 4.32, review round 2 (finding 3): [`Connector::acquire`],
    /// except that a regular file over `max_bytes` is counted (the second
    /// value) from its metadata and never opened or hashed.
    pub fn acquire_up_to(&self, max_bytes: u64) -> Result<(Acquisition, u32), String> {
        let dir = self.folder(&self.drop)?;
        let now = SystemTime::now();
        let mut found = Acquisition::default();
        let mut too_large = 0u32;
        let entries = fs::read_dir(&dir)
            .map_err(|e| format!("cannot list the drop folder {}: {e}", dir.display()))?;
        for entry in entries {
            let entry = entry.map_err(|e| format!("cannot list the drop folder: {e}"))?;
            let Some(name) = entry.file_name().to_str().map(str::to_string) else {
                found.passed.push(Passed {
                    name: entry.file_name().to_string_lossy().into_owned(),
                    why: "its name is not valid text".into(),
                });
                continue;
            };
            if name.starts_with('.') {
                continue;
            }
            let path = dir.join(&name);
            let meta = match fs::symlink_metadata(&path) {
                Ok(m) => m,
                Err(_) => continue,
            };
            if let Some(why) = not_an_item(&name, &meta, now) {
                found.passed.push(Passed {
                    name,
                    why: why.into(),
                });
                continue;
            }
            if meta.len() > max_bytes {
                too_large += 1;
                continue;
            }
            let listed = stamp(&meta);
            let hashed = open_same(&path, &listed).and_then(|mut f| {
                let (sha256, len) = stream(&mut f, u64::MAX, None)?;
                let after = f
                    .metadata()
                    .map_err(|e| format!("it could not be read ({e})"))?;
                if len != listed.len || stamp(&after) != listed {
                    return Err("it is still being written; a later load takes it".into());
                }
                Ok(sha256)
            });
            match hashed {
                Ok(sha256) => found.items.push(Acquired {
                    name,
                    size: listed.len,
                    sha256,
                    stamp: listed,
                }),
                Err(why) => found.passed.push(Passed { name, why }),
            }
        }
        found.items.sort_by(|a, b| a.name.cmp(&b.name));
        found.passed.sort_by(|a, b| a.name.cmp(&b.name));
        Ok((found, too_large))
    }

    /// Story 4.32: the hidden `.loaded-<sha256>` files a crash during a
    /// cleanup left in the drop folder (names only, sorted); none when the
    /// folder does not exist. Nothing is followed or opened.
    pub fn leftovers(&self) -> Result<Vec<String>, String> {
        let entries = match fs::read_dir(&self.drop) {
            Ok(e) => e,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(format!("cannot list the drop folder: {e}")),
        };
        let mut out = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|e| format!("cannot list the drop folder: {e}"))?;
            let Some(name) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            if name.strip_prefix(".loaded-").is_some_and(is_sha256) {
                out.push(name);
            }
        }
        out.sort();
        Ok(out)
    }

    /// Story 12.34 (DR-590): finishes the moves that a crash cut between
    /// the hard link and the removal, which left one file under two names:
    /// its hidden `.loaded-<sha256>` name is removed. That is done only when
    /// the file belongs to `owner`, has exactly two names and has the other
    /// one directly in this Source's archive or drop folder, so its bytes
    /// stay there; both names are looked at again immediately before the
    /// removal (story 12.35). Anything else is left as it is: a name that cannot be
    /// removed too, and every name in a folder that is a link or that others
    /// can enter. Call it only while no load can run.
    pub fn finish_moves(&self, owner: u32) {
        self.finish_moves_after(owner, &|_| {});
    }

    /// [`LocalRepository::finish_moves`], calling `found` with a file's
    /// other name after it was found and before the hidden name is looked at
    /// again and removed (story 12.35: a test changes the folder there).
    #[doc(hidden)]
    pub fn finish_moves_after(&self, owner: u32, found: &dyn Fn(&Path)) {
        let private = |dir: &Path| {
            fs::symlink_metadata(dir)
                .is_ok_and(|m| m.file_type().is_dir() && m.permissions().mode() & 0o077 == 0)
        };
        // The folder itself and the one that holds the Sources' folders.
        let folders: Vec<&Path> = [self.drop.as_path(), self.archive.as_path()]
            .into_iter()
            .filter(|dir| dir.parent().is_some_and(private) && private(dir))
            .collect();
        if !private(&self.runtime) || !folders.contains(&self.drop.as_path()) {
            return;
        }
        for name in self.leftovers().unwrap_or_default() {
            let aside = self.drop.join(name);
            let Ok(meta) = fs::symlink_metadata(&aside) else {
                continue;
            };
            if !meta.file_type().is_file() || meta.nlink() != 2 || meta.uid() != owner {
                continue;
            }
            let same = |m: &Metadata| (m.dev(), m.ino()) == (meta.dev(), meta.ino());
            let other = folders
                .iter()
                .filter_map(|dir| fs::read_dir(dir).ok())
                .flatten()
                .flatten()
                .map(|entry| entry.path())
                .find(|path| *path != aside && fs::symlink_metadata(path).is_ok_and(|m| same(&m)));
            let Some(other) = other else {
                continue;
            };
            found(&other);
            // Story 12.35 (DR-597): both names again. The other one last,
            // with nothing between that look and the removal: were it gone,
            // the hidden name would be the last copy, so it stays.
            let still = |path: &Path| {
                fs::symlink_metadata(path)
                    .is_ok_and(|m| m.file_type().is_file() && same(&m) && m.nlink() == 2)
            };
            if still(&aside) && still(&other) {
                let _ = fs::remove_file(&aside);
            }
        }
    }

    /// The drop folder's file `name`, confined to it.
    fn in_drop(&self, name: &str) -> Result<WorkspacePath, String> {
        let root = GrantRoot::new(
            format!("drop:{}", self.source),
            self.folder(&self.drop)?,
            Access::ReadWrite,
        );
        one_name(name)?;
        WorkspacePath::confine(&root, name, root.path().join(name)).map_err(|e| e.to_string())
    }
}

/// A name of one component, not hidden.
fn one_name(name: &str) -> Result<(), String> {
    WorkspacePath::check_relative(name).map_err(|e| e.to_string())?;
    if name.is_empty() || name.contains('/') || name == "." {
        return Err(format!("{name} is not a file name"));
    }
    Ok(())
}

fn is_sha256(h: &str) -> bool {
    h.len() == 64
        && h.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Puts a file set aside back under its own name, never over a file there
/// now; the words say where it is.
fn put_back(aside: &Path, name: &Path) -> String {
    match fs::hard_link(aside, name) {
        Ok(()) => {
            let _ = fs::remove_file(aside);
            "the file was put back".into()
        }
        Err(_) => {
            "the file was left in the drop folder under a hidden name starting `.loaded-`".into()
        }
    }
}

/// `Keep` returns before a file is set aside; were it reached, the file
/// goes back.
fn unreachable_keep(aside: &Path, name: &Path) -> Result<CleanupDone, String> {
    let _ = put_back(aside, name);
    Ok(CleanupDone::Kept)
}

fn stamp(meta: &Metadata) -> FileStamp {
    FileStamp {
        dev: meta.dev(),
        ino: meta.ino(),
        len: meta.len(),
        modified_ns: i128::from(meta.mtime()) * 1_000_000_000 + i128::from(meta.mtime_nsec()),
        changed_ns: i128::from(meta.ctime()) * 1_000_000_000 + i128::from(meta.ctime_nsec()),
    }
}

/// Why an entry is not an item yet, or `None` for a regular file with one
/// name that has settled.
fn not_an_item(name: &str, meta: &Metadata, now: SystemTime) -> Option<&'static str> {
    let kind = meta.file_type();
    if kind.is_symlink() {
        return Some("it is a link, which a load never follows");
    }
    if kind.is_dir() {
        return Some("it is a folder; only files directly in the drop folder are loaded");
    }
    if !kind.is_file() {
        return Some("it is not a regular file");
    }
    if meta.nlink() > 1 {
        return Some("it has another name (a hard link), so it is not loaded");
    }
    if UNFINISHED.iter().any(|end| name.ends_with(end)) {
        return Some("it is still being downloaded");
    }
    let modified = UNIX_EPOCH
        + Duration::new(
            u64::try_from(meta.mtime()).unwrap_or(0),
            u32::try_from(meta.mtime_nsec()).unwrap_or(0),
        );
    match now.duration_since(modified) {
        Ok(age) if age >= SETTLE => None,
        _ => Some(STILL_WRITTEN),
    }
}

/// Opens `path` and checks it is still the file `want` describes (no link
/// swapped in, not rewritten).
fn open_same(path: &Path, want: &FileStamp) -> Result<File, String> {
    let f = fs::OpenOptions::new()
        .read(true)
        .open(path)
        .map_err(|e| format!("it could not be opened ({e})"))?;
    let meta = f
        .metadata()
        .map_err(|e| format!("it could not be read ({e})"))?;
    if !meta.file_type().is_file() || stamp(&meta) != *want || meta.nlink() > 1 {
        return Err("it changed after it was listed, so it was left as it is".into());
    }
    Ok(f)
}

/// Story 12.34 (DR-590, AD-13): takes the rights of the group and of others
/// from the file at `path`, and gives none. The mode is changed through the
/// open file, which must be the very file `want` describes, so the mode of a
/// file put in its place never changes.
fn make_owner_only(path: &Path, want: &FileStamp) -> Result<(), String> {
    let f = open_same(path, want)?;
    let kept = |e| {
        format!(
            "it can be read by other users and that could not be changed ({e}), so it was left as it is"
        )
    };
    let mode = f.metadata().map_err(kept)?.permissions().mode();
    if mode & 0o077 == 0 {
        return Ok(());
    }
    f.set_permissions(fs::Permissions::from_mode(mode & 0o700))
        .map_err(kept)
}

/// Streams `f` into the hasher (and `out`, when given), at most `max`
/// bytes; the hash, the byte count.
fn stream(
    f: &mut File,
    max: u64,
    mut out: Option<&mut dyn Write>,
) -> Result<(String, u64), String> {
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut total: u64 = 0;
    loop {
        let n = f
            .read(&mut buf)
            .map_err(|e| format!("it could not be read ({e})"))?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > max {
            return Err(format!("it is over the {max}-byte limit; nothing was kept"));
        }
        hasher.update(&buf[..n]);
        if let Some(w) = out.as_deref_mut() {
            w.write_all(&buf[..n])
                .map_err(|e| format!("its copy could not be written ({e})"))?;
        }
    }
    Ok((hex::encode(hasher.finalize()), total))
}

impl Connector for LocalRepository {
    fn kind(&self) -> &'static str {
        Self::KIND
    }

    fn acquire(&self) -> Result<Acquisition, String> {
        self.acquire_up_to(u64::MAX).map(|(found, _)| found)
    }

    fn read(&self, item: &Acquired, max: u64) -> Result<Vec<u8>, String> {
        if item.size > max {
            return Err(format!(
                "it is {} bytes, over the {max}-byte limit for parsing; nothing was read",
                item.size
            ));
        }
        let path = self.in_drop(&item.name)?;
        let mut f = open_same(path.absolute(), &item.stamp)?;
        let mut bytes = Vec::with_capacity(usize::try_from(item.size).unwrap_or(0));
        Read::by_ref(&mut f)
            .take(max.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|e| format!("it could not be read ({e})"))?;
        if hex::encode(Sha256::digest(&bytes)) != item.sha256 {
            return Err("it changed after it was claimed, so it was left as it is".into());
        }
        Ok(bytes)
    }

    fn read_into(&self, item: &Acquired, out: &mut dyn Write) -> Result<(), String> {
        let path = self.in_drop(&item.name)?;
        let mut f = open_same(path.absolute(), &item.stamp)?;
        let (sha256, _) = stream(&mut f, u64::MAX, Some(out))?;
        if sha256 != item.sha256 {
            return Err("it changed after it was listed, so it was left as it is".into());
        }
        Ok(())
    }

    fn keep_copy(&self, item: &Acquired) -> Result<KeptCopy, String> {
        if !is_sha256(&item.sha256) {
            return Err("its content hash is not a sha256".into());
        }
        let dir = self.folder(&self.records)?;
        let target = dir.join(&item.sha256);
        let rel = |p: &Path| -> String {
            p.strip_prefix(self.runtime.canonicalize().unwrap_or(self.runtime.clone()))
                .unwrap_or(p)
                .to_string_lossy()
                .into_owned()
        };
        if let Ok(meta) = fs::symlink_metadata(&target) {
            if !meta.file_type().is_file() {
                return Err("its record copy's place holds something else".into());
            }
            let mut f = File::open(&target)
                .map_err(|e| format!("its record copy could not be read ({e})"))?;
            let (sha256, _) = stream(&mut f, u64::MAX, None)?;
            if sha256 != item.sha256 {
                return Err("its record copy holds other content".into());
            }
            return Ok(KeptCopy {
                path: rel(&target),
                created: false,
            });
        }
        let path = self.in_drop(&item.name)?;
        let mut from = open_same(path.absolute(), &item.stamp)?;
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let temp = dir.join(format!(
            ".part-{}-{}-{nanos}",
            item.sha256,
            std::process::id()
        ));
        let written = (|| {
            let mut to = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&temp)
                .map_err(|e| format!("its record copy could not be made ({e})"))?;
            let (sha256, _) = stream(&mut from, u64::MAX, Some(&mut to))?;
            to.sync_all()
                .map_err(|e| format!("its record copy could not be written ({e})"))?;
            if sha256 != item.sha256 {
                return Err("it changed after it was claimed, so it was left as it is".to_string());
            }
            fs::rename(&temp, &target)
                .map_err(|e| format!("its record copy could not be put in place ({e})"))
        })();
        if written.is_err() {
            let _ = fs::remove_file(&temp);
        }
        written?;
        Ok(KeptCopy {
            path: rel(&target),
            created: true,
        })
    }

    fn forget_copy(&self, copy: &KeptCopy) -> Result<(), String> {
        if !copy.created {
            return Ok(());
        }
        let records = self.folder(&self.records)?;
        let name = Path::new(&copy.path)
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| "not a record copy".to_string())?;
        if !is_sha256(name) {
            return Err("not a record copy".into());
        }
        fs::remove_file(records.join(name)).map_err(|e| format!("cannot remove the copy ({e})"))
    }

    fn cleanup(&self, item: &Acquired, policy: CleanupPolicy) -> Result<CleanupDone, String> {
        if policy == CleanupPolicy::Keep {
            return Ok(CleanupDone::Kept);
        }
        let from = self.in_drop(&item.name)?;
        let meta = fs::symlink_metadata(from.absolute())
            .map_err(|e| format!("the file could not be read ({e})"))?;
        if !meta.file_type().is_file() || stamp(&meta) != item.stamp || meta.nlink() > 1 {
            return Err("the file changed after it was loaded, so it was left as it is".into());
        }
        // The archive folder and its names, before the file is touched.
        let targets = match policy {
            CleanupPolicy::Archive => {
                let archive = GrantRoot::new(
                    format!("drop-archive:{}", self.source),
                    self.folder(&self.archive)?,
                    Access::ReadWrite,
                );
                let short = &item.sha256[..12];
                let mut to = Vec::new();
                // The name, then numbered names: a file dropped again and
                // again is archived each time, never over another.
                let names = std::iter::once(item.name.clone())
                    .chain(std::iter::once(format!("{short}-{}", item.name)))
                    .chain((2..1000).map(|n| format!("{short}-{n}-{}", item.name)));
                for name in names {
                    let path = WorkspacePath::confine(&archive, &name, archive.path().join(&name))
                        .map_err(|e| e.to_string())?;
                    to.push((name, path));
                }
                to
            }
            _ => Vec::new(),
        };
        // Take the file out of the drop folder's view under a private
        // (hidden, so never acquired) name, then check it is the very file
        // the load hashed: a file renamed over it meanwhile is put back.
        let aside_name = format!(".loaded-{}", item.sha256);
        let aside = self.in_drop(&aside_name)?;
        // Never over a hidden file left by an earlier cleanup.
        if fs::symlink_metadata(aside.absolute()).is_ok() {
            return Err(format!(
                "a hidden file `{aside_name}` from an earlier cleanup is in the drop folder, so the file was left as it is"
            ));
        }
        // Before the first move, so that a file is owner-only under every
        // name a crash can leave it (the change moves the ctime, which is
        // not looked at again below).
        if policy == CleanupPolicy::Archive {
            make_owner_only(from.absolute(), &item.stamp)?;
        }
        fs::rename(from.absolute(), aside.absolute())
            .map_err(|e| format!("the file could not be moved ({e})"))?;
        // The very file, unchanged (ctime moves on a rename; the rest not).
        let same = fs::symlink_metadata(aside.absolute())
            .map(|m| {
                let now = stamp(&m);
                m.file_type().is_file()
                    && m.nlink() == 1
                    && now.dev == item.stamp.dev
                    && now.ino == item.stamp.ino
                    && now.len == item.stamp.len
                    && now.modified_ns == item.stamp.modified_ns
            })
            .unwrap_or(false);
        if !same {
            return Err(put_back(aside.absolute(), from.absolute()));
        }
        match policy {
            CleanupPolicy::Keep => unreachable_keep(aside.absolute(), from.absolute()),
            CleanupPolicy::Delete => {
                fs::remove_file(aside.absolute())
                    .map_err(|e| format!("the file could not be removed ({e})"))?;
                Ok(CleanupDone::Deleted)
            }
            CleanupPolicy::Archive => {
                for (name, to) in targets {
                    // A hard link never replaces a file already there.
                    match fs::hard_link(aside.absolute(), to.absolute()) {
                        Ok(()) => {
                            if let Err(e) = fs::remove_file(aside.absolute()) {
                                let _ = fs::remove_file(to.absolute());
                                let back = put_back(aside.absolute(), from.absolute());
                                return Err(format!("the file could not be moved ({e}); {back}"));
                            }
                            return Ok(CleanupDone::Archived(name));
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                        Err(e) => {
                            let back = put_back(aside.absolute(), from.absolute());
                            return Err(format!("the file could not be moved ({e}); {back}"));
                        }
                    }
                }
                Err(format!(
                    "the archive holds other files under each name tried; {}",
                    put_back(aside.absolute(), from.absolute())
                ))
            }
        }
    }
}

/// Story 4.32 (AD-30, AD-39): the owner-only record copies of a project's
/// runtime folder, `records/<source-id>/<sha256>`, as the engine reads them
/// for a step's request. A copy is read only when it is a regular file with
/// one name (no link followed), no larger than asked, and its bytes hash
/// to its name.
pub struct RecordCopies {
    layout: RuntimeLayout,
}

impl RecordCopies {
    pub fn new(layout: &RuntimeLayout) -> RecordCopies {
        RecordCopies {
            layout: layout.clone(),
        }
    }
}

impl am_domain::RecordFiles for RecordCopies {
    fn read_copy(&self, source: &str, sha256: &str, max: u64) -> Result<Vec<u8>, String> {
        if !is_sha256(sha256) || !am_domain::config_names::is_config_id(source) {
            return Err("the record copy is not named by a Source and a sha256".into());
        }
        let path = self.layout.records_of(source).join(sha256);
        let meta = fs::symlink_metadata(&path)
            .map_err(|e| format!("its record copy could not be read ({e})"))?;
        if !meta.file_type().is_file() || meta.nlink() > 1 {
            return Err("its record copy's place holds something else".into());
        }
        if meta.len() > max {
            return Err(format!(
                "its record copy is {} bytes, over the {max}-byte limit",
                meta.len()
            ));
        }
        let mut f =
            File::open(&path).map_err(|e| format!("its record copy could not be read ({e})"))?;
        let opened = f
            .metadata()
            .map_err(|e| format!("its record copy could not be read ({e})"))?;
        if opened.dev() != meta.dev() || opened.ino() != meta.ino() {
            return Err("its record copy changed while it was opened".into());
        }
        let mut bytes = Vec::with_capacity(usize::try_from(meta.len()).unwrap_or(0));
        Read::by_ref(&mut f)
            .take(max.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|e| format!("its record copy could not be read ({e})"))?;
        if bytes.len() as u64 > max || hex::encode(Sha256::digest(&bytes)) != sha256 {
            return Err("its record copy does not hold the content its record names".into());
        }
        Ok(bytes)
    }
}
