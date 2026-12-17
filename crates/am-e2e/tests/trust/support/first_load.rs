//! (A copy of am-app's `tests/support/first_load.rs` for this crate's
//! tests.)
//!
//! Story 4.18a (AD-15, AD-16): the earlier tests' projects are fixture
//! copies opened here for the first time, which the first-load hold now
//! holds until a person confirms what their config grants. These tests
//! stand in for that person: before a project's first start, it is opened
//! once and its files are confirmed as the owner, through the store's one
//! typed door (`Writer::approve_grant_set` with a `HumanActor`), only when
//! no approved set exists yet. Everything after (an app write, a hand edit)
//! is compared with that set as the product compares it.
#![allow(dead_code)]

use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use am_app::cli::RunContext;
use am_app::runtime::{OpenRequest, Places, Prompt, open_project};
use am_domain::{HumanActor, ProjectIdentity};
use am_store::{GrantApproval, GrantReason};

static CONFIRMED: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

struct No;

impl Prompt for No {
    fn interactive(&self) -> bool {
        false
    }
    fn ask(&mut self, _question: &str) -> bool {
        false
    }
}

/// The `--project` folder of `args` (`.` when none).
pub fn project_of(args: &[String]) -> PathBuf {
    let mut words = args.iter();
    while let Some(w) = words.next() {
        if w == "--project"
            && let Some(p) = words.next()
        {
            return PathBuf::from(p);
        }
    }
    PathBuf::from(".")
}

/// Confirms the project at `root` as the owner when no approved grant set
/// exists yet (once per root in this process). A project that does not
/// open here (held, missing, refused) is left to the command under test.
pub fn confirm_first_load(places: &Places, identity: &dyn ProjectIdentity, root: &Path) {
    let Ok(root) = root.canonicalize() else {
        return;
    };
    if CONFIRMED.lock().unwrap().contains(&root) {
        return;
    }
    let req = OpenRequest {
        root: root.clone(),
        confirm_move: false,
        take_over: false,
    };
    let Ok(opened) = open_project(places, identity, &req, &mut No) else {
        return;
    };
    let none = opened
        .store
        .reader()
        .and_then(|r| r.approved_grant_set())
        .is_ok_and(|s| s.is_none());
    if none {
        opened
            .store
            .writer()
            .approve_grant_set(
                HumanActor::new("owner", "Owner").into(),
                GrantApproval {
                    reason: GrantReason::FirstLoad,
                    files: am_config::grant_files(&root),
                    outside_edits: Vec::new(),
                    widened: Vec::new(),
                },
            )
            .expect("the owner confirms the fixture copy's first load");
    }
    drop(opened);
    CONFIRMED.lock().unwrap().insert(root);
}

/// Whether `args` are a well-formed `agentic run` (one workflow and at most
/// one `--project <folder>`): a usage error never opens the project.
fn well_formed(args: &[String]) -> bool {
    let (mut words, mut projects) = (0, 0);
    let mut it = args.iter();
    while let Some(w) = it.next() {
        if w == "--project" {
            projects += 1;
            if it.next().is_none() {
                return false;
            }
        } else if w.starts_with('-') {
            return false;
        } else {
            words += 1;
        }
    }
    words == 1 && projects <= 1
}

/// `am_app::cli::run`, after the owner confirmed the project's first load.
/// What the command refuses before it opens the project (bad usage, no
/// interactive terminal, a config with errors) is left as it was: nothing
/// is opened for it.
pub async fn run(
    args: &[String],
    ctx: RunContext,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let root = project_of(args);
    // `agentic run`'s checks before it opens the project: a folder, and no
    // enabled or unreadable program that runs as the owner.
    let children = am_config::owner_children(&root);
    let opens = root.is_dir() && children.enabled.is_empty() && children.broken.is_empty();
    if well_formed(args) && ctx.terminal.interactive() && opens {
        confirm_first_load(&ctx.places, ctx.identity.as_ref(), &root);
    }
    am_app::cli::run(args, ctx, out, err).await
}
