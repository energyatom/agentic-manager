//! The key of the audit log's keyed hashes (story 5.47; owner, 2026-12-31):
//! the log may hold a target redacted, and a plain hash of it could be
//! guessed back, so an entry names its whole target by HMAC-SHA256 under a
//! random key of the project. Since story 5.53 the content of a
//! kept file or a pasted list, which can hold tokens, is named the same way,
//! and since story 5.55 that of a file a Source loads.
//!
//! The key is a file of the runtime folder
//! ([`RuntimeLayout::audit_target_key`], mode 600), outside `state.db` and so
//! outside the log, its export and the database's backups. It never leaves
//! this module: no accessor, no `Serialize`, a redacted `Debug`, and no error
//! that holds any of it.

use std::fmt;
use std::io::{ErrorKind, Read, Write};
use std::path::Path;

use am_domain::RuntimeLayout;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::{StoreError, fsx};

const KEY_LEN: usize = 32;
/// SHA-256's block, which HMAC fills the key up to.
const BLOCK: usize = 64;

/// A project's key for [`crate::audit::TARGET_HMAC`] and
/// [`crate::audit::CONTENT_HMAC`].
pub struct AuditKey([u8; KEY_LEN]);

impl fmt::Debug for AuditKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AuditKey(<redacted>)")
    }
}

impl AuditKey {
    /// The key of the project at `layout`, made when there is none. A key
    /// file that is a link, readable by others or not whole is refused and
    /// left as it is.
    pub fn open(layout: &RuntimeLayout) -> Result<AuditKey, StoreError> {
        let path = layout.audit_target_key();
        if let Some(key) = read(&path)? {
            return Ok(key);
        }
        make(layout.dir(), &path)
            .map_err(|e| StoreError::io(format!("cannot create {}", path.display()), e))?;
        read(&path)?.ok_or_else(|| {
            StoreError::Invalid(format!(
                "{} is gone right after it was made",
                path.display()
            ))
        })
    }

    /// HMAC-SHA256 of `target`, as lowercase hex.
    pub fn tag(&self, target: &str) -> String {
        let mut hmac = self.hmac();
        hmac.inner.update(target.as_bytes());
        hmac.finish()
    }

    /// The same of `content`, after `content` and a NUL: the log refuses a
    /// target with a NUL, so no content has the tag of a target.
    pub fn tag_content(&self, content: &[u8]) -> String {
        let mut tagger = self.content_tagger();
        tagger.0.inner.update(content);
        tagger.finish().0
    }

    /// [`AuditKey::tag_content`] of content that is written to it in pieces
    /// (story 5.55: a file a Source loads may be large).
    pub fn content_tagger(&self) -> ContentTagger {
        let mut hmac = self.hmac();
        hmac.inner.update(b"content\0");
        ContentTagger(hmac)
    }

    /// HMAC-SHA256 (RFC 2104) under this key, of nothing yet.
    fn hmac(&self) -> Hmac {
        let pad = |with: u8| {
            let mut block = [with; BLOCK];
            for (b, k) in block.iter_mut().zip(self.0) {
                *b ^= k;
            }
            Sha256::new().chain_update(block)
        };
        Hmac {
            inner: pad(0x36),
            outer: pad(0x5c),
        }
    }
}

struct Hmac {
    inner: Sha256,
    outer: Sha256,
}

impl Hmac {
    fn finish(self) -> String {
        let outer = self.outer.chain_update(self.inner.finalize());
        hex::encode(outer.finalize())
    }
}

/// Takes content as it is read ([`AuditKey::content_tagger`]). No `Debug`:
/// it is made from the key.
pub struct ContentTagger(Hmac);

impl ContentTagger {
    pub fn finish(self) -> ContentTag {
        ContentTag(self.0.finish())
    }
}

impl Write for ContentTagger {
    fn write(&mut self, piece: &[u8]) -> std::io::Result<usize> {
        self.0.inner.update(piece);
        Ok(piece.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The project's keyed hash of some content. Only the key makes one, so a
/// command that takes it cannot be given a plain hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentTag(String);

impl ContentTag {
    /// Lowercase hex.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The key at `path`; `None` when nothing is there.
fn read(path: &Path) -> Result<Option<AuditKey>, StoreError> {
    let unread = |e| StoreError::io(format!("cannot read {}", path.display()), e);
    let refused = |why: &str| StoreError::Invalid(format!("{} {why}", path.display()));
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(unread(e)),
    };
    if !meta.is_file() {
        return Err(refused("is not a plain file"));
    }
    if fsx::mode_bits(&meta).is_some_and(|mode| mode & 0o077 != 0) {
        return Err(refused("can be read by other users; run `chmod 600` on it"));
    }
    if meta.len() != KEY_LEN as u64 {
        return Err(refused("is not a whole key"));
    }
    let mut key = [0u8; KEY_LEN];
    std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut key))
        .map_err(unread)?;
    Ok(Some(AuditKey(key)))
}

/// Writes a new key to a file of its own in `dir`, then links it to `path`:
/// the key is there whole or not at all, and one that is there stays.
fn make(dir: &Path, path: &Path) -> std::io::Result<()> {
    // Two v4 UUIDs: 244 bits of the OS random number generator, with no
    // crate added for it.
    let mut key = [0u8; KEY_LEN];
    key[..16].copy_from_slice(Uuid::new_v4().as_bytes());
    key[16..].copy_from_slice(Uuid::new_v4().as_bytes());
    let aside = path.with_extension(format!("{}.new", Uuid::now_v7()));
    let linked = fsx::create_private_file(&aside)
        .and_then(|mut f| f.write_all(&key).and_then(|()| f.sync_all()))
        .and_then(|()| match std::fs::hard_link(&aside, path) {
            Err(e) if e.kind() == ErrorKind::AlreadyExists => Ok(()),
            other => other,
        });
    let removed = match std::fs::remove_file(&aside) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    };
    linked.and(removed)?;
    std::fs::File::open(dir)?.sync_all()
}
