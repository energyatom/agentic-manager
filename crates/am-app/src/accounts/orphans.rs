//! Story 4.53 (AD-15 *Orphaned entries*, AD-17; DR-425): the end of
//! `agentic accounts list`, the Keychain entries that no Account matches, by
//! name only. No value is read, nothing is deleted and nothing is asked.
//!
//! An entry matches when the user Accounts file, a live confirmation record
//! or the old Accounts file of a project this Mac knows holds its name as an
//! Account id; the app's own entries are never flagged. What cannot be read
//! means that nothing is flagged and one line says so; a project that cannot
//! be read is named beside the entries it may still need.
//!
//! `add` stores a key, and a removal deletes one, before it writes the file,
//! both under `user.lock`. So the file is read before the names and again
//! after them, once no command holds the lock: one of the two reads holds an
//! Account that is changing meanwhile.

use am_domain::runtime::RuntimeBase;
use am_domain::secrets::is_app_entry;
use am_domain::{ProjectId, RootIdentity};

use super::*;
use crate::user::shown;

/// What the check found.
struct Orphans {
    /// The entries' names, sorted; never empty.
    names: Vec<String>,
    /// The projects whose old Accounts file could not be read, in words.
    unchecked: String,
}

/// Prints the entries no Account matches, `before` being the file as `list`
/// showed it; nothing when there is none.
pub(super) fn show(ctx: &AccountsContext, before: &Standing, out: &mut dyn Write) {
    let found = match find(ctx, before) {
        Ok(Some(found)) => found,
        Ok(None) => return,
        Err(why) => return not_made(&why, out),
    };
    let _ = writeln!(
        out,
        "agentic: this Mac's Keychain holds entries of the service {} that no Account on this Mac uses, by name:",
        am_secrets::SERVICE
    );
    for name in &found.names {
        let _ = writeln!(out, "  '{}'", shown(name));
    }
    let _ = writeln!(
        out,
        "agentic: an older project whose Accounts were not yet moved to this Mac may still need a key listed here; delete one in Keychain Access (it shows the name under Account) only when no such project needs it"
    );
    if !found.unchecked.is_empty() {
        let _ = writeln!(
            out,
            "agentic: these projects this Mac knows could not be checked, so one of them may need a key listed here: {}",
            found.unchecked
        );
    }
}

/// The line of a check that was not made.
pub(super) fn not_made(why: &str, out: &mut dyn Write) {
    let _ = writeln!(
        out,
        "agentic: whether the Keychain holds a key that no Account uses was not checked: {}",
        shown(why)
    );
}

fn find(ctx: &AccountsContext, before: &Standing) -> Result<Option<Orphans>, String> {
    let places = &ctx.places;
    let mut names = ctx
        .secrets
        .list_names()
        .map_err(|e| format!("the Keychain cannot be read: {e}"))?;
    names.retain(|name| !is_app_entry(name) && !before.file.has(name));
    if names.is_empty() {
        return Ok(None);
    }
    if !key_use::wait_for_lock(places) {
        return Err("another command is changing this Mac's Accounts; run this one again".into());
    }
    // Before the user file: `accounts migrate` writes that one first.
    let old = OldProjects::read(&places.base)?;
    let now = Standing::read(places).map_err(|why| unread_records(&why))?;
    if let Some(problem) = &now.file.problem {
        return Err(unread_file(problem));
    }
    if now.file.ids.contains(&None) {
        return Err(format!(
            "an entry of {USER_ACCOUNTS_FILE} has no id that can be read"
        ));
    }
    let mut orphans = Vec::new();
    for name in names {
        if now.file.has(&name) || old.ids.contains(&name) {
            continue;
        }
        if key_use::live_record(places, &name)
            .map_err(|why| unread_records(&why))?
            .is_none()
        {
            orphans.push(name);
        }
    }
    orphans.sort();
    orphans.dedup();
    Ok((!orphans.is_empty()).then(|| Orphans {
        names: orphans,
        unchecked: crate::user::not_reached(old.by_id, &old.unchecked, ctx.identity.as_ref()),
    }))
}

/// Why the check was not made, when the user store cannot be read.
pub(super) fn unread_records(why: &str) -> String {
    format!("the records of this Mac's Accounts cannot be read ({why})")
}

/// Why the check was not made, when the user Accounts file cannot be read.
pub(super) fn unread_file(problem: &str) -> String {
    format!("{USER_ACCOUNTS_FILE} cannot be read as Accounts because {problem}")
}

/// The Account ids in the old files of the projects this Mac knows.
#[derive(Default)]
struct OldProjects {
    ids: Vec<String>,
    /// The roots that could not be read whole.
    unchecked: Vec<RootIdentity>,
    /// The projects whose folder is not known, by their ids, as shown.
    by_id: Vec<String>,
}

impl OldProjects {
    /// Unlike [`crate::runtime::records`], a runtime folder whose root
    /// record cannot be read is not passed over, unless the project is off
    /// this Mac's list ([`crate::runtime::off_the_list`]).
    fn read(base: &RuntimeBase) -> Result<OldProjects, String> {
        let failed =
            |e: std::io::Error| format!("the projects this Mac knows cannot be read ({e})");
        let mut out = OldProjects::default();
        let entries = match std::fs::read_dir(base.dir()) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(out),
            Err(e) => return Err(failed(e)),
        };
        for entry in entries {
            let name = entry.map_err(failed)?.file_name();
            let Some(id) = RuntimeBase::project_of(&name.to_string_lossy()) else {
                continue;
            };
            let by_id = format!("the project with the id {id}");
            let Some(root) = root_of(base, &id) else {
                if !crate::runtime::off_the_list(base, &id) {
                    out.by_id.push(by_id);
                }
                continue;
            };
            // What is read there counts, whosever it is.
            let old = am_config::legacy_account_ids(&root.path);
            out.ids.extend(old.ids);
            match am_config::read_company(&root.path).map(|company| company.project_id) {
                Ok(Some(there)) if there == id => {
                    if !old.whole {
                        out.unchecked.push(root);
                    }
                }
                // Another project has the folder: this one has moved.
                Ok(Some(_)) => out.by_id.push(by_id),
                _ => out.unchecked.push(root),
            }
        }
        out.by_id.sort();
        Ok(out)
    }
}

fn root_of(base: &RuntimeBase, id: &ProjectId) -> Option<RootIdentity> {
    crate::runtime::read_record(&base.project(id))
        .filter(|record| record.project_id == *id)
        .map(|record| record.root)
}
