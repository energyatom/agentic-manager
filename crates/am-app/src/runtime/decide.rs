//! Open decisions (AD-32, story 5.19): a project that stays closed for a
//! reason a person can settle is [`Held`] with that [`Reason`], and their
//! [`Action`] opens it. What no decision settles is held with its words.
//!
//! A held folder has its pre-open lock (never a marker), so no other
//! process opens it meanwhile; holding writes nothing in the project, its
//! runtime folder or the root index. A decision goes back through
//! [`resolve`] under the runtime base's lock, which reads the reason and
//! `company.yaml` again: only the very ones the person was shown count.
//! When a second reason follows the first (a copy that also holds another
//! Mac's marker), the first decision waits in memory and nothing is written
//! until the last one is taken.

use super::*;

/// How a marker that cannot be read is named.
pub(super) const UNKNOWN_MAC: &str = "an unknown Mac (the marker cannot be read)";

/// Why a project stays closed until a person decides.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reason {
    /// Another Mac's open marker is in the folder.
    AnotherMac { marker: Marker },
    /// The project's recorded root is on a volume that is not mounted.
    DiskAway {
        recorded: RootIdentity,
        project: ProjectId,
    },
    /// This Mac recorded another id for the folder than its `company.yaml`
    /// has now (`None`: it has none; a malformed one as it stands there).
    IdChanged {
        recorded: ProjectId,
        found: Option<String>,
    },
    /// The folder at `original` holds the same id.
    Copy {
        original: RootIdentity,
        project: ProjectId,
    },
}

/// What a person can decide.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Replace the other Mac's marker.
    OpenHere,
    /// Point the project's recorded root at this folder.
    ConfirmMove,
    /// Write the recorded id back.
    KeepState,
    /// Give the folder an id, and a runtime folder, of its own.
    TreatAsNew,
}

impl Reason {
    /// What settles it, in the page's order.
    pub fn actions(&self) -> &'static [Action] {
        match self {
            Reason::AnotherMac { .. } => &[Action::OpenHere],
            Reason::DiskAway { .. } => &[Action::TreatAsNew, Action::ConfirmMove],
            Reason::IdChanged { .. } => &[Action::TreatAsNew, Action::KeepState],
            Reason::Copy { .. } => &[Action::TreatAsNew],
        }
    }

    /// The arguments of the audit entry of a decision that writes an id.
    pub(super) fn audit_args(&self) -> BTreeMap<String, String> {
        let path = |root: &RootIdentity| root.path.display().to_string();
        match self {
            Reason::AnotherMac { marker } => args(&[
                ("reason", "another-mac"),
                ("other_mac", &marker.mac_name),
                ("opened_at", &marker.opened_at),
            ]),
            Reason::DiskAway { recorded, project } => args(&[
                ("reason", "disk-away"),
                ("old_root", &path(recorded)),
                ("old_id", &project.to_string()),
            ]),
            Reason::IdChanged { recorded, found } => args(&[
                ("reason", "id-changed"),
                ("old_id", &recorded.to_string()),
                ("found_id", found.as_deref().unwrap_or("none")),
            ]),
            Reason::Copy { original, project } => args(&[
                ("reason", "copy"),
                ("old_root", &path(original)),
                ("old_id", &project.to_string()),
            ]),
        }
    }
}

pub(super) fn args(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect()
}

/// The sha256 of the folder's `company.yaml` (of nothing when it cannot be
/// read).
pub(super) fn company_sha256(root: &Path) -> String {
    am_config::sha256_hex(&std::fs::read(root.join("company.yaml")).unwrap_or_default())
}

/// A decision a person took, and what they were shown.
#[derive(Debug, Clone)]
pub(super) struct Approved {
    action: Action,
    reason: Reason,
    company_sha256: String,
}

/// The decisions as one open uses them.
pub(super) struct Approvals<'a> {
    approved: &'a [Approved],
    used: usize,
    company_sha256: &'a str,
}

/// How [`resolve`] takes the decisions a person approved.
#[derive(Clone, Copy)]
pub(super) enum Decisions<'a> {
    /// The last of them was taken just now: they are carried out.
    CarryOut(&'a [Approved]),
    /// They wait for the next one: only whether it is still asked is read.
    /// Were none asked any more, they are out of date, never carried out.
    Waiting(&'a [Approved]),
}

impl Decisions<'_> {
    pub(super) const NONE: Decisions<'static> = Decisions::CarryOut(&[]);
}

impl<'a> Approvals<'a> {
    pub(super) fn new(decisions: Decisions<'a>, company_sha256: &'a str) -> Approvals<'a> {
        let (Decisions::CarryOut(approved) | Decisions::Waiting(approved)) = decisions;
        Approvals {
            approved,
            used: 0,
            company_sha256,
        }
    }

    /// The action decided for `reason`, or the stop that asks for it.
    pub(super) fn ask(&mut self, reason: &Reason, words: Refusal) -> Result<Action, Stop> {
        let Some(next) = self.approved.get(self.used) else {
            return Err(Stop::Ask {
                reason: Box::new(reason.clone()),
                words,
                company_sha256: self.company_sha256.to_string(),
            });
        };
        if next.reason != *reason || next.company_sha256 != self.company_sha256 {
            return Err(Stop::Changed);
        }
        self.used += 1;
        Ok(next.action)
    }

    /// Refuses a decision whose reason did not come up.
    pub(super) fn all_used(&self) -> Result<(), Stop> {
        if self.used == self.approved.len() {
            Ok(())
        } else {
            Err(Stop::Changed)
        }
    }
}

/// A folder looked at: its project, open, or why it stays closed.
pub enum Look {
    Open(Box<Opened>),
    Held(Box<Held>),
}

/// [`open_project`] for `agentic serve`: what a decision may settle, and
/// what nothing here settles, holds the folder instead of refusing it. Still
/// refused: no folder, a project open or held elsewhere, a failed write.
pub fn open_or_hold(
    places: &Places,
    identity: &dyn ProjectIdentity,
    req: &OpenRequest,
    prompt: &mut dyn Prompt,
) -> Result<Look, Refusal> {
    let mut looked = resolve(places, identity, req, Decisions::NONE, false, prompt);
    if matches!(looked, Err(Stop::Ask { .. })) && (req.confirm_move || req.take_over) {
        // A flag settled one reason and another follows, which the page
        // asks. It takes no flag, so it asks from the first reason on.
        let plain = OpenRequest {
            root: req.root.clone(),
            confirm_move: false,
            take_over: false,
        };
        looked = resolve(places, identity, &plain, Decisions::NONE, false, prompt);
    }
    let state = match looked {
        Ok(opened) => return Ok(Look::Open(Box::new(opened))),
        Err(stop) => State::of(stop)?,
    };
    let mut held = Held {
        places: places.clone(),
        root: req.root.canonicalize().unwrap_or_else(|_| req.root.clone()),
        state,
        approved: Vec::new(),
        lock: None,
    };
    held.hold(identity)?;
    Ok(Look::Held(Box::new(held)))
}

enum State {
    Words(String),
    Ask {
        reason: Reason,
        words: String,
        company_sha256: String,
    },
}

impl State {
    fn of(stop: Stop) -> Result<State, Refusal> {
        match stop {
            Stop::Words(Refusal(words)) => Ok(State::Words(words)),
            Stop::Ask {
                reason,
                words: Refusal(words),
                company_sha256,
            } => Ok(State::Ask {
                reason: *reason,
                words,
                company_sha256,
            }),
            stop => Err(stop.into_refusal()),
        }
    }
}

/// A folder that stays closed, held for a person's decision.
pub struct Held {
    places: Places,
    root: PathBuf,
    state: State,
    /// Decisions taken while another reason followed.
    approved: Vec<Approved>,
    /// The pre-open lock and the root it is for; none while the folder has
    /// no identity (its tool fails).
    lock: Option<(RootIdentity, File)>,
}

/// Why a decision was not carried out, in words. Nothing was changed, but
/// for a failure once its audit entry stood.
pub struct DecideRefusal {
    pub kind: DecideRefusalKind,
    pub words: String,
    /// The project, when nothing keeps it closed any more
    /// ([`DecideRefusalKind::Changed`] only).
    pub opened: Option<Box<Opened>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecideRefusalKind {
    /// The reason or `company.yaml` is not the one that was shown.
    Changed,
    /// The action does not settle the reason.
    NotOffered,
    Failed,
}

impl DecideRefusal {
    fn new(kind: DecideRefusalKind, words: impl Into<String>) -> DecideRefusal {
        DecideRefusal {
            kind,
            words: words.into(),
            opened: None,
        }
    }
}

impl Held {
    /// The folder, canonicalised.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Why it stays closed; none when no decision settles it.
    pub fn reason(&self) -> Option<&Reason> {
        match &self.state {
            State::Ask { reason, .. } => Some(reason),
            State::Words(_) => None,
        }
    }

    /// The decision already taken that waits for this one.
    pub fn waiting(&self) -> Option<Action> {
        self.approved.last().map(|a| a.action)
    }

    /// [`Held::reason`] in words, as the command line says it.
    pub fn words(&self) -> &str {
        match &self.state {
            State::Ask { words, .. } | State::Words(words) => words,
        }
    }

    /// Names what is shown now: the reason, the decision that waits for it
    /// and the `company.yaml` it was read with. A decision carries it back.
    pub fn shown(&self) -> String {
        let text = match &self.state {
            State::Ask {
                reason,
                company_sha256,
                ..
            } => format!("{reason:?}\n{:?}\n{company_sha256}", self.waiting()),
            State::Words(words) => words.clone(),
        };
        am_config::sha256_hex(text.as_bytes())
    }

    /// From here on the folder is closed for `words`, which no decision
    /// settles (its project could not be handed over).
    pub(crate) fn close_with(&mut self, words: &str) {
        self.state = State::Words(words.to_string());
        self.approved.clear();
    }

    /// Takes the folder's pre-open lock, or keeps it: refused while another
    /// process holds the folder.
    fn hold(&mut self, identity: &dyn ProjectIdentity) -> Result<(), Refusal> {
        let Ok(now) = identity.root(&self.root) else {
            return Ok(());
        };
        if self.lock.as_ref().is_some_and(|(of, _)| of.same_root(&now)) {
            return Ok(());
        }
        self.lock = None;
        let _base_lock = take_base_lock(&self.places.base)?;
        let file = pre_open::lock_folder(&self.places.base, &now, Some(pre_open::DECISION))?;
        self.lock = Some((now, file));
        Ok(())
    }

    /// The open with `decisions`; the project opens, or the stop says why
    /// not.
    fn attempt(
        &mut self,
        identity: &dyn ProjectIdentity,
        decisions: Decisions,
    ) -> Result<Opened, Stop> {
        self.hold(identity)?;
        // The start's flags were for the start: its terminal is not asked
        // from the page.
        let req = OpenRequest {
            root: self.root.clone(),
            confirm_move: false,
            take_over: false,
        };
        let opened = resolve(
            &self.places,
            identity,
            &req,
            decisions,
            self.lock.is_some(),
            &mut crate::run::NoQuestion,
        )?;
        // From here its store's lock holds the folder.
        self.lock = None;
        Ok(opened)
    }

    /// Reads again why the folder stays closed (*Check again*): opens the
    /// project when nothing holds it any more, as a start on it would. A
    /// decision that waits is never carried out here: once what it waited
    /// for is gone, it goes too, and its reason is asked again.
    pub fn check(&mut self, identity: &dyn ProjectIdentity) -> Result<Option<Opened>, Refusal> {
        let approved = self.approved.clone();
        let mut tried = self.attempt(identity, Decisions::Waiting(&approved));
        if matches!(tried, Err(Stop::Changed)) {
            self.approved.clear();
            tried = self.attempt(identity, Decisions::NONE);
        }
        match tried {
            Ok(opened) => Ok(Some(opened)),
            Err(stop) => {
                self.state = State::of(stop)?;
                Ok(None)
            }
        }
    }

    /// Carries out a person's `action` on what they were `shown`. `None`:
    /// something else keeps the project closed, see [`Held::reason`].
    pub fn decide(
        &mut self,
        identity: &dyn ProjectIdentity,
        action: Action,
        shown: &str,
    ) -> Result<Option<Opened>, DecideRefusal> {
        if shown != self.shown() {
            return Err(self.changed(identity));
        }
        let State::Ask {
            reason,
            company_sha256,
            ..
        } = &self.state
        else {
            return Err(not_offered());
        };
        if !reason.actions().contains(&action) {
            return Err(not_offered());
        }
        if *company_sha256 != self::company_sha256(&self.root) {
            return Err(self.changed(identity));
        }
        let mut approved = self.approved.clone();
        approved.push(Approved {
            action,
            reason: reason.clone(),
            company_sha256: company_sha256.clone(),
        });
        match self.attempt(identity, Decisions::CarryOut(&approved)) {
            Ok(opened) => Ok(Some(opened)),
            Err(Stop::Changed) => Err(self.changed(identity)),
            Err(Stop::Exit(Refusal(words))) => {
                Err(DecideRefusal::new(DecideRefusalKind::Failed, words))
            }
            Err(stop) => {
                self.state = State::of(stop)
                    .map_err(|e| DecideRefusal::new(DecideRefusalKind::Failed, e.0))?;
                self.approved = approved;
                Ok(None)
            }
        }
    }

    /// The refusal of a decision that is out of date, once the state says
    /// how things are now.
    fn changed(&mut self, identity: &dyn ProjectIdentity) -> DecideRefusal {
        let mut refusal = DecideRefusal::new(
            DecideRefusalKind::Changed,
            "This changed since the page opened. Nothing was done.",
        );
        match self.check(identity) {
            Ok(opened) => refusal.opened = opened.map(Box::new),
            Err(e) => tracing::warn!("a closed project could not be read again: {e}"),
        }
        refusal
    }
}

fn not_offered() -> DecideRefusal {
    DecideRefusal::new(
        DecideRefusalKind::NotOffered,
        "That does not settle why the project is closed. Nothing was done.",
    )
}
