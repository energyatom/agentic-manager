//! The pre-open state (AD-32, story 5.16): a served folder that holds no
//! project yet is held by its marker and by a lock keyed by its root's
//! identity, and the first-run wizard's create makes the project in it.
//!
//! [`pre_open`] writes nothing else: no runtime folder, no root record, no
//! index line. [`PreOpen::create`] follows AD-32's order under the base's
//! lock: the runtime folder, the root record, the store, then the
//! `ConfigCreate` of `company.yaml` by the person; only then is the root
//! put in the index. A failure before the file was placed removes the new
//! runtime folder; once the file is placed it is the owner's, the runtime
//! folder stays, and the next open finishes the create (AD-16).
//!
//! The words of a [`CreateRefusal`] are for the wizard's page.

use super::*;
pub use am_server::{CreateRefusal, CreateRefusalKind};

const COMPANY_FILE: &str = "company.yaml";
/// The store's schema version that brought the config History.
const HISTORY_SINCE: i64 = 4;

/// What the wizard's first step asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewCompanyInput {
    pub name: String,
    pub timezone: String,
    pub currency: String,
}

/// A folder held while no project is open in it. Fields drop in order: the
/// marker first, then the lock.
pub struct PreOpen {
    /// None while another Mac's marker is there, and once a project is open.
    marker: Option<MarkerGuard>,
    /// None once a project is open: its store's lock holds the folder.
    lock: Option<File>,
    places: Places,
    root: PathBuf,
    id_root: RootIdentity,
    folder: Option<(u64, u64)>,
    mac_name: String,
    mac_id: MacId,
}

/// The folder's device and file id now, to tell it from one put in its
/// place meanwhile; `None` where the OS has neither.
fn folder_now(root: &Path) -> Option<(u64, u64)> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let m = std::fs::metadata(root).ok()?;
        Some((m.dev(), m.ino()))
    }
    #[cfg(not(unix))]
    {
        let _ = root;
        None
    }
}

/// Whether an earlier create that did not finish may have left `layout`: it
/// holds no completed History and no move of an older project's state.
fn is_unfinished_create(layout: &RuntimeLayout) -> Result<bool, Refusal> {
    if legacy::read_journal(layout).map_err(store_words)?.is_some() {
        return Ok(false);
    }
    let db = layout.state_db();
    if is_absent(&db) {
        return Ok(true);
    }
    am_store::check_database(&db).map_err(store_words)?;
    let reader = am_store::Reader::open(&db).map_err(store_words)?;
    // Each migration commits alone: a crash between two leaves a store with
    // no History table yet.
    if reader.schema_version().map_err(store_words)? < HISTORY_SINCE {
        return Ok(true);
    }
    let entries = reader.config_history(None).map_err(store_words)?;
    Ok(entries.is_empty())
}

/// What a pre-open lock file says it waits for while a project is held for a
/// person's decision (story 5.19).
pub(super) const DECISION: &str = "decision";

/// Takes the pre-open lock of the folder `id_root` and records this process
/// in it, with what it waits `for_a` (nothing: the company's setup). The
/// caller holds the base's lock.
pub(super) fn lock_folder(
    base: &RuntimeBase,
    id_root: &RootIdentity,
    for_a: Option<&str>,
) -> Result<File, Refusal> {
    let path = base.pre_open_lock(&id_root.volume, id_root.file_id);
    let cannot = |e: std::io::Error| Refusal(format!("cannot lock {}: {e}", path.display()));
    let mut lock = private_options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(cannot)?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => {
            refuse_held(base, id_root)?;
            return refuse("the folder is already open on this Mac; close it there first");
        }
        Err(std::fs::TryLockError::Error(e)) => return Err(cannot(e)),
    }
    let waits = for_a.map(|w| format!("waits_for: {w}\n"));
    let text = format!("pid: {}\n{}", std::process::id(), waits.unwrap_or_default());
    lock.set_len(0)
        .and_then(|()| lock.write_all(text.as_bytes()))
        .map_err(cannot)?;
    Ok(lock)
}

/// Refuses, naming the holder, while a process holds the folder of
/// `id_root` in the pre-open state. The caller holds the base's lock.
pub(super) fn refuse_held(base: &RuntimeBase, id_root: &RootIdentity) -> Result<(), Refusal> {
    let path = base.pre_open_lock(&id_root.volume, id_root.file_id);
    let held = match File::open(&path) {
        Ok(f) => matches!(f.try_lock_shared(), Err(std::fs::TryLockError::WouldBlock)),
        Err(_) => false,
    };
    if !held {
        return Ok(());
    }
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let field = |key: &str| text.lines().find_map(|l| l.strip_prefix(key));
    let who = field("pid: ")
        .and_then(|p| p.parse::<u32>().ok())
        .map_or_else(|| "another process".into(), |pid| format!("pid {pid}"));
    let what = if field("waits_for: ") == Some(DECISION) {
        "where it waits for a decision; decide or close it there first"
    } else {
        "where its company is being set up; finish or close it there first"
    };
    refuse(format!(
        "the folder is already open on this Mac ({who}), {what}"
    ))
}

/// Holds the folder `root`, which has no `company.yaml`, in the pre-open
/// state: this Mac's marker (never over another Mac's) and the pre-open
/// lock, both released when the result drops.
pub fn pre_open(
    places: &Places,
    identity: &dyn ProjectIdentity,
    root: &Path,
) -> Result<PreOpen, Refusal> {
    let root = match root.canonicalize() {
        Ok(r) if r.is_dir() => r,
        _ => return refuse(format!("{} is not a folder", root.display())),
    };
    let id_root = identity.root(&root).map_err(identity_words)?;
    let mac_name = identity.mac_name().map_err(identity_words)?;
    match am_config::read_company(&root) {
        Err(am_config::CompanyRefusal::Empty | am_config::CompanyRefusal::NoCompanyYaml) => {}
        Err(e) => return Err(words(e)),
        Ok(_) => {
            return refuse(format!(
                "{} holds a company.yaml now; open the project again",
                root.display()
            ));
        }
    }
    let _base_lock = take_base_lock(&places.base)?;
    let folder = folder_now(&root);
    if !identity
        .root(&root)
        .map_err(identity_words)?
        .same_root(&id_root)
    {
        return refuse(format!(
            "the project folder {} changed while it was being opened; open it again",
            root.display()
        ));
    }
    if let Some(rec) = records(&places.base)
        .iter()
        .find(|r| r.root.same_root(&id_root))
    {
        let layout = places.base.project(&rec.project_id);
        if am_store::lock_is_held(&layout) {
            let who = am_store::lock_holder(&layout)
                .map_or_else(|| "another process".into(), |h| h.to_string());
            return refuse(format!(
                "the project is already open on this Mac ({who}); close it there first"
            ));
        }
    }
    let lock = lock_folder(&places.base, &id_root, None)?;
    let mac_id = match read_mac_id(&places.app_data)? {
        Some(id) => id,
        None => mint_mac_id(&places.app_data)?,
    };
    let mut held = PreOpen {
        marker: None,
        lock: Some(lock),
        places: places.clone(),
        root,
        id_root,
        folder,
        mac_name,
        mac_id,
    };
    if held.other_marker().is_none() {
        held.mark()?;
    }
    Ok(held)
}

fn create_refusal(kind: CreateRefusalKind, words: impl Into<String>) -> CreateRefusal {
    CreateRefusal {
        kind,
        words: words.into(),
    }
}

fn invalid(words: impl Into<String>) -> CreateRefusal {
    create_refusal(CreateRefusalKind::Invalid, words)
}

/// A failure from below, in its own words.
fn failed(why: impl std::fmt::Display) -> CreateRefusal {
    create_refusal(
        CreateRefusalKind::Failed,
        format!("The company could not be created: {why}. Nothing was kept; try again."),
    )
}

pub(crate) fn company_exists() -> CreateRefusal {
    create_refusal(
        CreateRefusalKind::CompanyExists,
        "This folder already holds a company.yaml, so nothing was written. Quit the app and open it again on this folder to open that company.",
    )
}

/// What a failed create leaves, once the store is closed.
enum Left {
    /// `company.yaml` was placed with this create's id.
    Placed,
    /// Another `company.yaml` is there.
    Other,
    Nothing,
}

impl PreOpen {
    /// The served folder, canonicalised.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The marker at the folder when it is not this Mac's; its Mac's name.
    fn other_marker(&self) -> Option<String> {
        let path = open_marker(&self.root);
        if is_absent(&path) {
            return None;
        }
        match std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| Marker::parse(&t))
        {
            Some(m) if m.mac_id == self.mac_id.to_string() => None,
            Some(m) => Some(m.mac_name),
            None => Some("an unknown Mac (its marker cannot be read)".into()),
        }
    }

    /// Writes this process's marker.
    fn mark(&mut self) -> Result<(), Refusal> {
        let path = open_marker(&self.root);
        let own = Marker {
            mac_name: self.mac_name.clone(),
            mac_id: self.mac_id.to_string(),
            pid: std::process::id(),
            opened_at: am_store::ts(jiff::Timestamp::now()),
        };
        write_marker(&path, &own)?;
        self.marker = Some(MarkerGuard { path, own });
        Ok(())
    }

    /// Whether nothing stands in the way of a create in the folder.
    fn check_folder(&self) -> Result<(), CreateRefusal> {
        if folder_now(&self.root) != self.folder {
            return Err(create_refusal(
                CreateRefusalKind::Failed,
                "The folder was moved or replaced while it was open, so nothing was written. Quit the app and open it again on the folder you want.",
            ));
        }
        if !is_absent(&self.root.join(COMPANY_FILE)) {
            return Err(company_exists());
        }
        if am_config::read_company(&self.root) == Err(am_config::CompanyRefusal::NoCompanyYaml) {
            return Err(invalid(
                "This folder holds config files but no company.yaml, so no company can be created in it. Nothing was written. Put its company.yaml back, or use an empty folder.",
            ));
        }
        if let Some(mac) = self.other_marker() {
            return Err(create_refusal(
                CreateRefusalKind::OpenElsewhere,
                format!(
                    "This folder is marked open on another Mac, {mac}, so nothing was written. Close it there first, then try again."
                ),
            ));
        }
        if !is_absent(&legacy_dir(&self.root)) {
            return Err(invalid(
                "This folder still holds an older project's saved state (.agentic), so no company can be created in it. Nothing was written. Use an empty folder.",
            ));
        }
        Ok(())
    }

    /// The runtime folder an earlier create of this folder left, to take up
    /// again; refused when it belongs to a project.
    fn left_over(&self) -> Result<Option<ProjectId>, CreateRefusal> {
        let kept = |id: &ProjectId| {
            invalid(format!(
                "This folder held a company before (project {id}), and its saved state is still at {}. Nothing was written. Put its company.yaml back, or use an empty folder.",
                self.places.base.project(id).dir().display()
            ))
        };
        let all = records(&self.places.base);
        let Some(rec) = all.iter().find(|r| r.root.same_root(&self.id_root)) else {
            return match unreadable_indexed(&self.places.base, &self.id_root) {
                Some(lost) => Err(kept(&lost)),
                None => Ok(None),
            };
        };
        let layout = self.places.base.project(&rec.project_id);
        if am_store::lock_is_held(&layout) || !is_unfinished_create(&layout).map_err(failed)? {
            return Err(kept(&rec.project_id));
        }
        Ok(Some(rec.project_id))
    }

    /// Creates the project as the owner and opens it: the wizard's first
    /// step. A refusal leaves the folder as it was, except when the file was
    /// already placed: then the next open finishes the create.
    pub fn create(&mut self, input: &NewCompanyInput) -> Result<Opened, CreateRefusal> {
        let places = self.places.clone();
        let _base_lock = take_base_lock(&places.base).map_err(failed)?;
        self.check_folder()?;
        let left = self.left_over()?;
        let id = left.unwrap_or_else(ProjectId::mint);
        let bytes = am_config::new_company(&am_config::NewCompany {
            project_id: id,
            name: input.name.clone(),
            timezone: input.timezone.clone(),
            currency: input.currency.clone(),
        })
        .map_err(invalid)?;
        if !crate::locale::is_known_currency(&input.currency) {
            return Err(invalid(format!(
                "{} is not a currency the app knows, so nothing was written. Choose one from the list.",
                input.currency
            )));
        }
        // Another Mac's was there at first, or ours was removed meanwhile.
        // Settled before the write: nothing after it can fail for the marker.
        if self.marker.is_none() || is_absent(&open_marker(&self.root)) {
            self.mark().map_err(failed)?;
        }
        let Some(marker) = self.marker.take() else {
            return Err(failed("the folder's marker is missing"));
        };
        let layout = places.base.project(&id);
        match self.write(&layout, id, bytes) {
            Ok((writer, store, mut lines)) => {
                // The records are authoritative: an index that could not be
                // written is rebuilt by the next open.
                if let Err(e) = refresh_index(&places.base) {
                    lines.push(format!("the root index could not be written: {e}"));
                }
                lines.extend(open_log(&layout));
                self.lock = None;
                Ok(Opened {
                    marker,
                    writer,
                    store,
                    layout,
                    project_id: id,
                    lines,
                })
            }
            Err(why) => {
                self.marker = Some(marker);
                Err(match self.left_by(id) {
                    Left::Placed => create_refusal(
                        CreateRefusalKind::Failed,
                        format!(
                            "company.yaml was written, but the company could not be opened: {why}. Quit the app and open it again on this folder to finish."
                        ),
                    ),
                    now => {
                        if left.is_none() {
                            let _ = std::fs::remove_dir_all(layout.dir());
                            let _ = refresh_index(&places.base);
                        }
                        match now {
                            Left::Other => company_exists(),
                            _ => failed(why),
                        }
                    }
                })
            }
        }
    }

    /// What is in the folder after a create of project `id` failed.
    fn left_by(&self, id: ProjectId) -> Left {
        if is_absent(&self.root.join(COMPANY_FILE)) {
            return Left::Nothing;
        }
        match am_config::read_company(&self.root) {
            Ok(head) if head.project_id == Some(id) => Left::Placed,
            _ => Left::Other,
        }
    }

    /// AD-32's writes, up to the commit of `company.yaml` and the wizard's
    /// first step. The store is closed again when it fails.
    fn write(
        &self,
        layout: &RuntimeLayout,
        id: ProjectId,
        bytes: Vec<u8>,
    ) -> Result<(ConfigWriter, Store, Vec<String>), Refusal> {
        ensure_private_dir(layout.dir())?;
        let record = RootRecord {
            project_id: id,
            root: RootIdentity {
                path: self.root.clone(),
                ..self.id_root.clone()
            },
        };
        replace_file(&layout.root_record(), record.to_text().as_bytes())?;
        let (store, report) =
            am_store::open_runtime(layout, self.mac_name.clone()).map_err(store_words)?;
        let mut lines = report.lines();
        let history = StoreConfigHistory::new(&store).map_err(store_words)?;
        let writer = ConfigWriter::open(&self.root, std::sync::Arc::new(history)).map_err(words)?;
        // An intent an earlier create left without its file is dropped.
        let reconciled = writer
            .reconcile(Actor::System {
                component: "config-writer".into(),
            })
            .map_err(words)?;
        lines.extend(reconciled.left_aside);
        #[cfg(feature = "test-support")]
        {
            writer.fail_at(testing::writer_fail_point(&self.root));
            if testing::failing(testing::FailPoint::BeforeCompanyCreate) {
                return refuse("simulated failure before the create");
            }
        }
        writer
            .create(
                owner(),
                am_config::ConfigCreate {
                    file: COMPANY_FILE.into(),
                    bytes,
                    audit: Vec::new(),
                },
            )
            .map_err(words)?;
        lines.push(format!("created the project {id} (company.yaml)"));
        lines.extend(finish_first_step(&store)?);
        Ok((writer, store, lines))
    }
}

/// Completes the wizard's first step, as the person who created
/// `company.yaml`, when that create committed and its step did not (a crash
/// between the two); what it did, as printed.
pub(super) fn finish_first_step(store: &Store) -> Result<Option<String>, Refusal> {
    let reader = store.reader().map_err(store_words)?;
    if !reader.wizard_steps().map_err(store_words)?.is_empty() {
        return Ok(None);
    }
    let created = reader
        .config_history(Some(COMPANY_FILE))
        .map_err(store_words)?
        .into_iter()
        .find(|e| e.kind == am_domain::HistoryKind::Create);
    let Some(entry) = created.filter(|e| matches!(e.actor, Actor::Human { .. })) else {
        return Ok(None);
    };
    store
        .writer()
        .exec(entry.actor, WriteCommand::CompleteWizardStep { step: 1 })
        .map_err(store_words)?;
    Ok(Some("the company's setup: step 1 is done".into()))
}
