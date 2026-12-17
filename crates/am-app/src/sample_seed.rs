//! Story 4.19 (AD-32, AD-39, AD-30, AD-10): a template's synthetic drop
//! files. A template (the reference sample) ships a Local Repository
//! Source's files under `runtime-seed/drop/<source-id>/<file>` (a template
//! holds no runtime folder, AD-32); applying the template copies them into
//! the project's runtime folder, `drop/<source-id>/`
//! ([`am_domain::RuntimeLayout::drop`]), where the Source's first load
//! finds them.
//!
//! [`seed_drop_files`] is a person's act and writes nothing else. Every
//! template file and every target is checked before the first byte is
//! written, and a failed check writes nothing:
//!
//! - the template's `runtime-seed/`, `drop/` and each Source folder are
//!   plain folders, each file a plain regular file with one name (no link,
//!   opened and compared with what the walk saw), a plain name, at most
//!   [`FILE_MAX`] bytes, at most [`FILES_MAX`] to a Source, and the Source
//!   is one of the template's (`sources/<id>.yaml`);
//! - the runtime folder, its `drop/` and the Source's folder are plain
//!   folders (never a link); a target that holds other bytes refuses the
//!   whole apply (a seed file is never replaced), one that holds the same
//!   bytes is left as it is.
//!
//! The copy is story 4.11b's: create the file new, check it is the file the
//! path names, write, read back, check again ([`crate::import_apply::copy_new`]),
//! here owner-only (0600 files in 0700 folders). A file lands with the
//! current time, so a load within its settling time leaves it for a later
//! load, as for any file dropped by hand.

use std::io::Read;
use std::path::{Path, PathBuf};

use am_domain::runtime::RUNTIME_SEED;
use am_domain::{Actor, RuntimeLayout};

use crate::import_apply::{copy_new, plain_folder};

/// The largest seed file (a sample's file is a few lines).
pub const FILE_MAX: u64 = 1024 * 1024;

/// The most seed files for one Source.
pub const FILES_MAX: usize = 32;

/// What [`seed_drop_files`] did, as `drop/<source-id>/<file>`, sorted.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DropSeedReport {
    pub copied: Vec<String>,
    /// Already there with the same bytes, left as they are.
    pub unchanged: Vec<String>,
}

struct Seed {
    source: String,
    name: String,
    bytes: Vec<u8>,
}

impl Seed {
    fn shown(&self) -> String {
        format!("drop/{}/{}", self.source, self.name)
    }
}

/// A plain name: ASCII letters, digits, `.`, `_`, `-`; no leading dot; not
/// an unfinished download.
fn plain_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        && ![".part", ".crdownload", ".download"]
            .iter()
            .any(|end| name.to_ascii_lowercase().ends_with(end))
}

fn entries(dir: &Path) -> Result<Vec<(String, PathBuf, std::fs::Metadata)>, String> {
    let mut out = Vec::new();
    for entry in
        std::fs::read_dir(dir).map_err(|e| format!("cannot read {}: {e}", dir.display()))?
    {
        let entry = entry.map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
        let path = entry.path();
        let meta = std::fs::symlink_metadata(&path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        out.push((entry.file_name().to_string_lossy().into_owned(), path, meta));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

/// `path`'s bytes, read through one opened handle that is checked to be
/// the plain file the walk saw (`seen`), never past [`FILE_MAX`].
#[cfg(unix)]
fn read_plain(path: &Path, seen: &std::fs::Metadata) -> Result<Vec<u8>, String> {
    use std::os::unix::fs::MetadataExt;
    let mut f =
        std::fs::File::open(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let opened = f
        .metadata()
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    if !opened.is_file()
        || opened.dev() != seen.dev()
        || opened.ino() != seen.ino()
        || opened.nlink() != 1
    {
        return Err(format!(
            "{} is not the plain file with one name that was listed; nothing was written",
            path.display()
        ));
    }
    let mut bytes = Vec::new();
    (&mut f)
        .take(FILE_MAX + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    if bytes.len() as u64 > FILE_MAX {
        return Err(format!(
            "{} is over {FILE_MAX} bytes; a seed file is a small synthetic file; nothing was written",
            path.display()
        ));
    }
    Ok(bytes)
}

#[cfg(not(unix))]
fn read_plain(_path: &Path, _seen: &std::fs::Metadata) -> Result<Vec<u8>, String> {
    Err("copying seed files is not supported on this platform yet".into())
}

/// Every seed file of `template`, checked.
fn read_seeds(template: &Path) -> Result<Vec<Seed>, String> {
    let mut folder = template.to_path_buf();
    for part in [RUNTIME_SEED, "drop"] {
        folder = folder.join(part);
        match std::fs::symlink_metadata(&folder) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(format!("cannot read {}: {e}", folder.display())),
            Ok(m) if m.file_type().is_symlink() => {
                return Err(format!(
                    "{} is a link; a template's seed files are read only from plain folders; nothing was written",
                    folder.display()
                ));
            }
            Ok(m) if !m.is_dir() => {
                return Err(format!(
                    "{} is not a folder; nothing was written",
                    folder.display()
                ));
            }
            Ok(_) => {}
        }
    }
    let mut seeds = Vec::new();
    for (source, dir, meta) in entries(&folder)? {
        if meta.file_type().is_symlink() {
            return Err(format!(
                "{} is a link; a template's seed files are read only from plain folders; nothing was written",
                dir.display()
            ));
        }
        if !meta.is_dir() || !plain_name(&source) {
            return Err(format!(
                "{} is not a plain Source folder under runtime-seed/drop/; nothing was written",
                dir.display()
            ));
        }
        let declared = template.join("sources").join(format!("{source}.yaml"));
        if !std::fs::symlink_metadata(&declared).is_ok_and(|m| m.is_file()) {
            return Err(format!(
                "runtime-seed/drop/{source}/ names no Source: the template has no sources/{source}.yaml; nothing was written"
            ));
        }
        let files = entries(&dir)?;
        if files.len() > FILES_MAX {
            return Err(format!(
                "runtime-seed/drop/{source}/ holds {} files, more than the {FILES_MAX} a Source's seed may; nothing was written",
                files.len()
            ));
        }
        for (name, path, meta) in files {
            if meta.file_type().is_symlink() {
                return Err(format!(
                    "{} is a link; a seed file is a plain file; nothing was written",
                    path.display()
                ));
            }
            if !meta.is_file() || !plain_name(&name) {
                return Err(format!(
                    "{} is not a plain file with a plain name (letters, digits, `.`, `_`, `-`; no leading dot); nothing was written",
                    path.display()
                ));
            }
            let bytes = read_plain(&path, &meta)?;
            seeds.push(Seed {
                source: source.clone(),
                name,
                bytes,
            });
        }
    }
    Ok(seeds)
}

/// Copies a template's synthetic drop files into the runtime folder
/// `layout`'s drop folders, as the person `by`. See the module docs.
pub fn seed_drop_files(
    template: &Path,
    layout: &RuntimeLayout,
    by: &Actor,
) -> Result<DropSeedReport, String> {
    if !matches!(by, Actor::Human { .. }) {
        return Err(
            "Only a person applies a sample's seed files. Nothing was written.".to_string(),
        );
    }
    let seeds = read_seeds(template)?;
    let mut report = DropSeedReport::default();
    if seeds.is_empty() {
        return Ok(report);
    }
    if !plain_folder(layout.dir())? {
        return Err(format!(
            "the runtime folder {} does not exist; nothing was written",
            layout.dir().display()
        ));
    }
    plain_folder(&layout.drops())?;
    let mut todo = Vec::new();
    for seed in &seeds {
        plain_folder(&layout.drop(&seed.source))?;
        let target = layout.drop(&seed.source).join(&seed.name);
        match std::fs::symlink_metadata(&target) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => todo.push((seed, target)),
            Err(e) => return Err(format!("cannot read {}: {e}", target.display())),
            Ok(m) if m.is_file() && !m.file_type().is_symlink() => {
                let now = std::fs::read(&target)
                    .map_err(|e| format!("cannot read {}: {e}", target.display()))?;
                if now != seed.bytes {
                    return Err(format!(
                        "{} already holds other bytes, and applying a sample never replaces a file in a drop folder; nothing was written. Move that file away first",
                        seed.shown()
                    ));
                }
                report.unchanged.push(seed.shown());
            }
            Ok(_) => {
                return Err(format!(
                    "{} is not a plain file; nothing was written",
                    seed.shown()
                ));
            }
        }
    }
    for (seed, target) in todo {
        copy_new(&layout.drops(), &target, &seed.bytes, 0o600, 0o700).map_err(|e| {
            format!(
                "{}: {e}; the files copied before it stay, and applying again copies what is missing",
                seed.shown()
            )
        })?;
        report.copied.push(seed.shown());
    }
    report.copied.sort();
    report.unchanged.sort();
    Ok(report)
}
