//! Story 5.33 (AD-7, AD-15, AD-16; DR-052): am-app's config updater, behind
//! `GET /api/v1/config/updates` and `POST /api/v1/config/update`
//! (am-server's `ConfigUpdater`). It reads am-config's listing of the older
//! files as data, and hands a person's accept to
//! `am_config::accept_migrations`, the one writer of a config migration and
//! of its return. Nothing else calls the accept.

use std::collections::{BTreeMap, BTreeSet};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use am_api::{
    ConfigUpdateBlockedDto, ConfigUpdateBlockedWhyDto, ConfigUpdateCauseDto, ConfigUpdateDto,
    ConfigUpdateFileDto, ConfigUpdateLeftDto, ConfigUpdateLeftWhyDto, ConfigUpdateNoPathDto,
    ConfigUpdateNoteDto, ConfigUpdateShownDto, ConfigUpdateUnfinishedDto, ConfigUpdatedDto,
    UntrustedTextDto,
};
use am_config::{
    BlockedWhy, ConfigWriter, MigrationListing, MigrationNote, NotPutBackWhy, WriteError,
};
use am_domain::{Actor, ConfigHistory, HistoryKind};
use am_server::{ConfigReloader, ConfigUpdater, UpdateRefusal};
use am_store::{Store, StoreConfigHistory};

/// The updater of the project at `root`; after an accept the hold's Inbox
/// notice is settled through `reloader`. `recent_roots`: the other projects
/// this Mac has opened (DR-058).
pub fn updater(
    root: &Path,
    store: &Store,
    reloader: Arc<dyn ConfigReloader>,
    recent_roots: Vec<PathBuf>,
) -> Arc<dyn ConfigUpdater> {
    Arc::new(Updater {
        recent_roots,
        root: root.canonicalize().unwrap_or_else(|_| root.to_path_buf()),
        store: store.handle(),
        reloader,
    })
}

struct Updater {
    root: PathBuf,
    store: Store,
    reloader: Arc<dyn ConfigReloader>,
    recent_roots: Vec<PathBuf>,
}

fn note(n: MigrationNote) -> ConfigUpdateNoteDto {
    match n {
        MigrationNote::Gains { hosts } => ConfigUpdateNoteDto::Gains { hosts },
        MigrationNote::Dropped { entry, why } => ConfigUpdateNoteDto::Dropped { entry, why },
        MigrationNote::DroppedNotHost { holds } => ConfigUpdateNoteDto::DroppedNotHost { holds },
        MigrationNote::SeatNotStepped { seat, hosts } => {
            ConfigUpdateNoteDto::SeatNotUpdated { seat, hosts }
        }
        MigrationNote::ReachedNoSeat { hosts } => ConfigUpdateNoteDto::ReachedNoSeat { hosts },
    }
}

fn blocked(why: BlockedWhy) -> ConfigUpdateBlockedWhyDto {
    match why {
        BlockedWhy::Secret => ConfigUpdateBlockedWhyDto::Secret,
        BlockedWhy::Link { link } => ConfigUpdateBlockedWhyDto::Link { link },
        BlockedWhy::HostsNotAList { holds } => ConfigUpdateBlockedWhyDto::HostsNotAList { holds },
        BlockedWhy::Other { reason } => ConfigUpdateBlockedWhyDto::Other { reason },
    }
}

fn cause(e: &WriteError) -> ConfigUpdateCauseDto {
    match e {
        WriteError::Io { source, .. } => match source.kind() {
            ErrorKind::StorageFull | ErrorKind::QuotaExceeded => ConfigUpdateCauseDto::DiskFull,
            ErrorKind::PermissionDenied => ConfigUpdateCauseDto::NoPermission,
            ErrorKind::ReadOnlyFilesystem => ConfigUpdateCauseDto::ReadOnly,
            _ => ConfigUpdateCauseDto::Other,
        },
        WriteError::ChangedSince { .. } | WriteError::ChangedOnDisk { .. } => {
            ConfigUpdateCauseDto::Changed
        }
        WriteError::History(_) => ConfigUpdateCauseDto::History,
        _ => ConfigUpdateCauseDto::Other,
    }
}

fn refusal(e: WriteError) -> UpdateRefusal {
    match e {
        WriteError::ChangedSince { file, .. } | WriteError::Secret { file, .. } => {
            UpdateRefusal::Changed(vec![file])
        }
        WriteError::Invalid { findings, .. } => {
            let files: BTreeSet<String> = findings.into_iter().map(|f| f.file).collect();
            UpdateRefusal::Invalid(files.into_iter().collect())
        }
        WriteError::MigrationPutBack {
            file,
            cause: why,
            left,
        } => UpdateRefusal::Unfinished(ConfigUpdateUnfinishedDto {
            file,
            cause: cause(&why),
            left: left
                .into_iter()
                .map(|l| ConfigUpdateLeftDto {
                    file: l.file,
                    why: match l.why {
                        NotPutBackWhy::SavedSince => ConfigUpdateLeftWhyDto::SavedSince,
                        NotPutBackWhy::Refused { cause: why } => {
                            ConfigUpdateLeftWhyDto::Refused { cause: cause(&why) }
                        }
                        NotPutBackWhy::StoppedAt { file } => {
                            ConfigUpdateLeftWhyDto::StoppedAt { at: file }
                        }
                    },
                })
                .collect(),
        }),
        // The files, or what stands at their paths, changed since the check.
        WriteError::BadEdit(_) | WriteError::BadPath { .. } => UpdateRefusal::NotReady,
        other => UpdateRefusal::Failed(format!(
            "The files were not updated ({other}). Nothing was written."
        )),
    }
}

impl Updater {
    fn listing(&self) -> Result<MigrationListing, String> {
        am_config::migration_listing(&self.root).map_err(|e| e.to_string())
    }

    fn history(&self) -> Result<Arc<StoreConfigHistory>, String> {
        StoreConfigHistory::new(&self.store)
            .map(Arc::new)
            .map_err(|e| e.to_string())
    }

    /// Whether an earlier update wrote a file that still holds what it
    /// wrote while others are left.
    fn partial(&self, listing: &MigrationListing) -> Result<bool, String> {
        if listing.offers.is_empty() && listing.blocked.is_empty() {
            return Ok(false);
        }
        let history = self.history()?;
        for (file, sha256) in &listing.inputs {
            if listing.offers.iter().any(|o| &o.file == file)
                || listing.blocked.iter().any(|b| &b.file == file)
            {
                continue;
            }
            let entries = history
                .entries(Some(file.clone()))
                .map_err(|e| e.to_string())?;
            let last = entries.iter().max_by_key(|e| e.seq);
            if last.is_some_and(|e| e.kind == HistoryKind::Migration && &e.after_sha256 == sha256) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The listing when it is still what was `shown` and every file in it
    /// can be updated, with the binding of its files and updated bytes.
    fn ready(
        &self,
        shown: &[ConfigUpdateShownDto],
    ) -> Result<(MigrationListing, String), UpdateRefusal> {
        let listing = self.listing().map_err(UpdateRefusal::Failed)?;
        // A blocked listing shows nothing that can be accepted.
        if shown.is_empty() {
            return Err(UpdateRefusal::NotReady);
        }
        let was: BTreeMap<&str, &str> = shown
            .iter()
            .map(|s| (s.file.as_str(), s.sha256.as_str()))
            .collect();
        let now: BTreeMap<&str, &str> = listing
            .inputs
            .iter()
            .map(|(f, h)| (f.as_str(), h.as_str()))
            .collect();
        let changed: BTreeSet<&str> = was
            .keys()
            .chain(now.keys())
            .filter(|f| was.get(*f) != now.get(*f))
            .copied()
            .collect();
        if !changed.is_empty() {
            return Err(UpdateRefusal::Changed(
                changed.into_iter().map(str::to_string).collect(),
            ));
        }
        if !listing.blocked.is_empty() || listing.offers.is_empty() {
            return Err(UpdateRefusal::NotReady);
        }
        let mut bound: BTreeMap<String, Vec<u8>> = listing
            .inputs
            .iter()
            .map(|(file, sha256)| (format!("from/{file}"), sha256.clone().into_bytes()))
            .collect();
        for o in &listing.offers {
            bound.insert(format!("to/{}", o.file), o.after.clone());
        }
        let binding = am_config::hash_grant_files(&bound);
        Ok((listing, binding))
    }
}

impl ConfigUpdater for Updater {
    fn read(&self) -> Result<ConfigUpdateDto, String> {
        let listing = self.listing()?;
        let partial = self.partial(&listing)?;
        let shown = if listing.blocked.is_empty() && !listing.offers.is_empty() {
            listing
                .inputs
                .iter()
                .map(|(file, sha256)| ConfigUpdateShownDto {
                    file: file.clone(),
                    sha256: sha256.clone(),
                })
                .collect()
        } else {
            Vec::new()
        };
        Ok(ConfigUpdateDto {
            to: am_config::SCHEMA_VERSION,
            files: listing
                .offers
                .into_iter()
                .map(|o| ConfigUpdateFileDto {
                    diff: UntrustedTextDto {
                        text: o.diff,
                        label: format!("config:update:{}", o.file),
                        untrusted: true,
                    },
                    file: o.file,
                    from: o.from,
                    notes: o.said.into_iter().map(note).collect(),
                })
                .collect(),
            blocked: listing
                .blocked
                .into_iter()
                .map(|b| ConfigUpdateBlockedDto {
                    file: b.file,
                    why: blocked(b.why),
                })
                .collect(),
            no_path: listing
                .no_path
                .into_iter()
                .map(|n| ConfigUpdateNoPathDto {
                    file: n.file,
                    from: n.from,
                })
                .collect(),
            shown,
            partial,
        })
    }

    fn check(&self, shown: &[ConfigUpdateShownDto]) -> Result<String, UpdateRefusal> {
        self.ready(shown).map(|(_, binding)| binding)
    }

    fn accept(
        &self,
        by: Actor,
        shown: &[ConfigUpdateShownDto],
        binding: &str,
    ) -> Result<ConfigUpdatedDto, UpdateRefusal> {
        let (listing, now) = self.ready(shown)?;
        if now != binding {
            return Err(UpdateRefusal::NotReady);
        }
        let writer = self
            .history()
            .and_then(|h| ConfigWriter::open(&self.root, h).map_err(|e| e.to_string()))
            .map(|writer| writer.with_recent_roots(self.recent_roots.clone()))
            .map_err(|e| {
                UpdateRefusal::Failed(format!(
                    "The files were not updated ({e}). Nothing was written."
                ))
            })?;
        let done = am_config::accept_migrations(&writer, by.clone(), listing.offers);
        // Written, put back or left part-way: the Inbox says what holds now.
        crate::grant_hold::settle_hold_notice(self.reloader.as_ref(), &self.store, by);
        done.map(|entries| ConfigUpdatedDto {
            files: entries.into_iter().map(|e| e.file).collect(),
        })
        .map_err(refusal)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use am_config::NotPutBack;

    fn io(kind: ErrorKind) -> WriteError {
        WriteError::Io {
            context: "cannot replace it".into(),
            source: kind.into(),
        }
    }

    #[test]
    fn each_file_not_put_back_keeps_its_place_and_its_own_reason() {
        let left = |file: &str, why| NotPutBack {
            file: file.into(),
            why,
        };
        let refused = |kind| NotPutBackWhy::Refused {
            cause: Box::new(io(kind)),
        };
        let got = refusal(WriteError::MigrationPutBack {
            file: "d".into(),
            cause: Box::new(io(ErrorKind::StorageFull)),
            left: vec![
                left("c", NotPutBackWhy::SavedSince),
                left("b", refused(ErrorKind::ReadOnlyFilesystem)),
                left("a", NotPutBackWhy::StoppedAt { file: "c".into() }),
            ],
        });
        let UpdateRefusal::Unfinished(why) = got else {
            panic!("expected Unfinished, got {got:?}");
        };
        assert_eq!(why.file, "d");
        assert_eq!(why.cause, ConfigUpdateCauseDto::DiskFull);
        let left: Vec<_> = why.left.into_iter().map(|l| (l.file, l.why)).collect();
        assert_eq!(
            left,
            [
                ("c".into(), ConfigUpdateLeftWhyDto::SavedSince),
                (
                    "b".into(),
                    ConfigUpdateLeftWhyDto::Refused {
                        cause: ConfigUpdateCauseDto::ReadOnly
                    }
                ),
                (
                    "a".into(),
                    ConfigUpdateLeftWhyDto::StoppedAt { at: "c".into() }
                ),
            ]
        );
    }

    #[test]
    fn a_refusal_that_says_to_ask_for_offers_again_goes_out_without_its_words() {
        let e = WriteError::BadEdit("ask for the migration offers again".into());
        assert_eq!(refusal(e), UpdateRefusal::NotReady);
    }
}
