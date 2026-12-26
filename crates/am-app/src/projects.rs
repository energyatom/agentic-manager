//! `agentic projects forget [--project <id|path>]` (story 4.51 as the owner
//! extended it on 2026-12-24; DR-419; AD-32): takes known projects whose
//! folders no longer exist off this Mac's list, once the owner types `yes`
//! in an interactive terminal. Never on its own.
//!
//! Only the project's root record and its index line go
//! ([`crate::runtime::unregister`]); its runtime data stays where it is, and
//! an open of the project, should its folder come back, records it again
//! with that data. A folder that is there, one that moved, one on a volume
//! that is not mounted and one the identity tools cannot place are never
//! forgotten; each is looked up again right before its record goes. Each
//! project is recorded in this Mac's audit chain as the owner's: `started`
//! before its record goes (AD-32: the entry first, then the effect), and
//! `ok` or `failed` after, so an `ok` never stands for a project still
//! listed and a crash in between leaves `started` alone.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use am_domain::{AuditEvent, ProjectId, ProjectIdentity, RootIdentity, Terminal, TerminalError};

use crate::accounts::{CONFIRM_WITHIN, EXIT_INTERRUPTED};
use crate::cli::{EXIT_ERRORS, EXIT_OK, EXIT_USAGE};
use crate::runtime::{Places, Refusal, RootRecord};
use crate::user::{Whereabouts, first_two, part_gone, paths, shown, whereabouts};

const USAGE: &str = "usage: agentic projects forget [--project <id|path>]  (takes projects whose folders no longer exist off this Mac's list; it deletes no data)";
const NOTHING: &str = "Nothing was changed";

/// What the command is given.
pub struct ProjectsContext {
    pub places: Places,
    pub identity: Arc<dyn ProjectIdentity>,
    pub terminal: Box<dyn Terminal>,
}

/// `forget`'s `--project`, if given.
fn parse(args: &[String]) -> Result<Option<String>, String> {
    let Some(("forget", rest)) = args.split_first().map(|(c, r)| (c.as_str(), r)) else {
        return Err("projects takes `forget`".into());
    };
    match rest {
        [] => Ok(None),
        [option, which] if option == "--project" => Ok(Some(which.clone())),
        [option, ..] if option == "--project" => {
            Err("--project takes one project id or path, once".into())
        }
        [other, ..] => Err(crate::run::unknown_option(other, &["--project"])),
    }
}

/// [`crate::cli::projects`], behind its redaction layer.
pub(crate) fn projects_redacted(
    args: &[String],
    mut ctx: ProjectsContext,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let which = match parse(args) {
        Ok(which) => which,
        Err(why) => {
            let _ = writeln!(err, "{USAGE}\nagentic: {why}");
            return EXIT_USAGE;
        }
    };
    match forget(which.as_deref(), &mut ctx, out, err) {
        Ok(code) => code,
        Err((code, why)) => {
            let _ = writeln!(err, "agentic: {why}. {NOTHING}");
            code
        }
    }
}

fn forget(
    which: Option<&str>,
    ctx: &mut ProjectsContext,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<i32, (i32, String)> {
    let refuse = |why: String| Err((EXIT_ERRORS, why));
    if !ctx.terminal.interactive() {
        return refuse("`agentic projects forget` runs only in an interactive terminal, because only you decide which projects this Mac knows".into());
    }
    let base = ctx.places.base.clone();
    let known = crate::runtime::records(&base);
    let gone: Vec<RootRecord> = match which {
        Some(which) => {
            let found = named(which, known);
            if found.is_empty() {
                return refuse(format!(
                    "this Mac does not know a project with the id or path {}",
                    shown(which)
                ));
            }
            for record in &found {
                still_gone(&record.root, ctx.identity.as_ref())
                    .map_err(|why| (EXIT_ERRORS, why))?;
            }
            found
        }
        None => {
            let roots: Vec<RootIdentity> = known.iter().map(|r| r.root.clone()).collect();
            let (gone, _) = part_gone(&roots, ctx.identity.as_ref());
            known
                .into_iter()
                .filter(|r| gone.contains(&r.root))
                .collect()
        }
    };
    if gone.is_empty() {
        let _ = writeln!(
            out,
            "agentic: no project this Mac knows has a folder that is known to be gone; there is nothing to forget"
        );
        return Ok(EXIT_OK);
    }

    let (which, whose, data) = match gone.as_slice() {
        [one] => (
            "this project",
            "whose folder no longer exists",
            base.project(&one.project_id).dir().to_path_buf(),
        ),
        _ => (
            "these projects",
            "whose folders no longer exist",
            base.dir().to_path_buf(),
        ),
    };
    let roots: Vec<RootIdentity> = gone.iter().map(|r| r.root.clone()).collect();
    // Only an answer typed after the sentence counts.
    ctx.terminal.discard_typed_ahead();
    ctx.terminal.show(&format!(
        "Taking {which}, {whose}, off the projects this Mac knows: {}.\nFrom then on the Account commands no longer check {which} for the Accounts named there.\nNothing is deleted: the runtime data (runs, journals, documents) stays in {}. If a folder comes back, opening the project puts it on the list again with that data.\nTo confirm, type yes within 2 minutes: ",
        first_two(&paths(&roots)),
        shown(&data.display().to_string())
    ));
    match ctx.terminal.read_line(Some(CONFIRM_WITHIN)) {
        Ok(line) if line.trim() == "yes" => {}
        Ok(_) => return refuse("what was typed is not `yes`".into()),
        Err(TerminalError::Interrupted) => {
            ctx.terminal.show("\n");
            return Err((EXIT_INTERRUPTED, "interrupted (Ctrl-C)".into()));
        }
        Err(TerminalError::TimedOut) => {
            ctx.terminal.show("\n");
            return refuse("`yes` was not typed within 2 minutes".into());
        }
        Err(e) => return refuse(format!("`yes` was not typed ({e})")),
    }

    // Held to the end, so no Account command decides on a list that changes.
    let locked = crate::user::Locked::take(&ctx.places).map_err(|why| (EXIT_ERRORS, why))?;
    for line in locked.told() {
        let _ = writeln!(out, "agentic: {line}");
    }
    let audit = |id: ProjectId, outcome: &str| {
        locked
            .history
            .append_audit(AuditEvent {
                actor: crate::runtime::owner(),
                action: "project.forgotten".into(),
                target: id.to_string(),
                outcome: outcome.into(),
                hash: None,
                args: Default::default(),
            })
            .map_err(|e| format!("it cannot be recorded in this Mac's audit ({e})"))
    };
    let mut forgotten: Vec<String> = Vec::new();
    let mut code = EXIT_OK;
    for (turn, shown_record) in gone.iter().enumerate() {
        if ctx.terminal.interrupted() {
            if turn == 0 {
                return Err((EXIT_INTERRUPTED, "interrupted (Ctrl-C)".into()));
            }
            let (left, stay) = match gone.len() - turn {
                1 => ("1 project".to_string(), "stays"),
                n => (format!("{n} projects"), "stay"),
            };
            let _ = writeln!(
                err,
                "agentic: interrupted (Ctrl-C); {left} {stay} among those this Mac knows"
            );
            code = EXIT_INTERRUPTED;
            break;
        }
        let id = shown_record.project_id;
        let path = shown(&shown_record.root.path.display().to_string());
        let mut recorded = false;
        let done = crate::runtime::unregister(&base, id, |now| {
            if now != shown_record {
                return Err(Refusal("its record changed meanwhile".into()));
            }
            still_gone(&now.root, ctx.identity.as_ref()).map_err(Refusal)?;
            audit(id, "started").map_err(Refusal)?;
            recorded = true;
            Ok(())
        });
        match done {
            Ok(true) => {
                if let Err(why) = audit(id, "ok") {
                    code = EXIT_ERRORS;
                    let _ = writeln!(
                        err,
                        "agentic: {path} was forgotten, but its end is not recorded: {why}"
                    );
                }
                forgotten.push(path);
            }
            // Another command took it off the list meanwhile.
            Ok(false) => {}
            Err(why) => {
                code = EXIT_ERRORS;
                if recorded {
                    let _ = audit(id, "failed");
                }
                let _ = writeln!(err, "agentic: {path} was not forgotten: {why}");
            }
        }
    }
    // The sentence named two at most; this is the one place all are named.
    let (count, s) = match forgotten.len() {
        1 => (1, ""),
        n => (n, "s"),
    };
    let _ = writeln!(
        out,
        "agentic: took {count} project{s} off the projects this Mac knows; no runtime data was deleted ({})",
        shown(&data.display().to_string())
    );
    for path in &forgotten {
        let _ = writeln!(out, "  {path}");
    }
    Ok(code)
}

/// Why the project recorded at `root` is not one to forget.
fn still_gone(root: &RootIdentity, identity: &dyn ProjectIdentity) -> Result<(), String> {
    let path = shown(&root.path.display().to_string());
    Err(match whereabouts(root, identity) {
        Whereabouts::Gone => return Ok(()),
        Whereabouts::There => format!("the folder {path} still exists"),
        Whereabouts::Moved => {
            format!("the project at {path} moved to another folder on the same volume")
        }
        Whereabouts::Unmounted => {
            format!("the volume of {path} is not mounted, so the project may come back")
        }
        Whereabouts::Unknown(why) => {
            format!(
                "whether {path} still exists cannot be told ({})",
                shown(&why)
            )
        }
    })
}

/// The projects of `known` that `which` names: the one with that id, or
/// those recorded at that path.
fn named(which: &str, known: Vec<RootRecord>) -> Vec<RootRecord> {
    if let Some(id) = ProjectId::parse(which) {
        return known.into_iter().filter(|r| r.project_id == id).collect();
    }
    let path = canonical(Path::new(which));
    known.into_iter().filter(|r| r.root.path == path).collect()
}

/// `path` as a root record holds it, though its folder is gone: absolute,
/// its nearest existing ancestor canonicalised.
fn canonical(path: &Path) -> PathBuf {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    path.ancestors()
        .find_map(|there| {
            let rest = path.strip_prefix(there).ok()?;
            let there = there.canonicalize().ok()?;
            Some(if rest.as_os_str().is_empty() {
                there
            } else {
                there.join(rest)
            })
        })
        .unwrap_or(path.clone())
}
