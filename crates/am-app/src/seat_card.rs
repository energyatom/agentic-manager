//! Story 5.17 (AD-30, AD-31, AD-38, AD-46): the rest of the seat's card. The
//! read: its capabilities as chips, its linked folders with what its model
//! gets of each file type, the project's skills, its reference files and its
//! saved links. The changes to those, as edits of the seat's file and in
//! words. Nothing here decides what widens: the config writer does.
//!
//! A folder is counted from its files' names alone. No file in it is opened.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use am_api::{
    CapabilityChipDto, FileBadgeDto, ProviderChoiceDto, ReferenceFileDto, SeatCardDto,
    SeatFolderDto, SeatLinkDto, SkillAskDto, SkillCardDto,
};
use am_config::{EditOp, Folder, Seat};
use am_domain::capability::{BUILTIN_PROVIDER, Capability, FOLDER_WRITE_TOOL, SKILL_TOOL};
use am_domain::config_names::is_config_id;
use am_domain::net::Endpoint;
use am_domain::redaction::shown_model;
use am_domain::widening::WideningKind;
use am_domain::{Access, FileKind, HostPattern, ModelCapabilities, RuntimeLayout};
use am_server::EditRefusal;
use serde_json::{Value, json};

use crate::access_desk::{Said, invalid, path};
use crate::accounts::one_line;
use crate::seat_files::kept;
use crate::touch::{View, capability_name, listed, tool_name};

/// The most entries of a linked folder the card looks at.
const MOST_ENTRIES: usize = 5_000;

/// Where a web address leads: http or https, a host, no name or password.
pub(crate) fn link_target(url: &str) -> Option<Endpoint> {
    if url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return None;
    }
    let target = am_net::url_target(url).ok()?;
    if target.userinfo || target.host.is_empty() || !matches!(&*target.scheme, "http" | "https") {
        return None;
    }
    target.endpoint()
}

/// Whether `seat`'s readers may open pages at `to`.
pub(crate) fn allowed(seat: &Seat, to: &Endpoint) -> bool {
    seat.allowed_hosts
        .iter()
        .any(|h| h.admits(&to.scheme, &to.host, to.port))
}

/// Whether a seat that is allowed the host of `to` could open pages at `to`:
/// never at an IP address or another port.
pub(crate) fn can_allow(to: &Endpoint) -> bool {
    HostPattern::parse(&to.host).is_ok_and(|h| h.admits(&to.scheme, &to.host, to.port))
}

// ----------------------------------------------------------------- the read

/// The rest of `seat`'s card; `layout`: the project's runtime folder on this
/// Mac, when it has one.
pub(crate) fn card(
    view: &View<'_>,
    seat: &Seat,
    root: &Path,
    layout: Option<&RuntimeLayout>,
) -> SeatCardDto {
    if view.person(seat) {
        return SeatCardDto::default();
    }
    SeatCardDto {
        capabilities: Capability::all()
            .into_iter()
            .map(|c| capability(view, seat, c))
            .collect(),
        folders: seat
            .folders
            .iter()
            .map(|f| folder(view, seat, root, f))
            .collect(),
        text_fallback: seat.text_fallback,
        leaves_to: view.model_hosts(seat),
        skills: skills(view, seat),
        references: seat
            .knowledge
            .iter()
            .map(|k| ReferenceFileDto {
                file: k.file.clone(),
                note: k.note.clone(),
                size: layout
                    .and_then(|l| kept(l, &seat.id, &k.file))
                    .map(|(_, size)| size),
            })
            .collect(),
        links: seat
            .links
            .iter()
            .map(|l| {
                let at = link_target(&l.url);
                SeatLinkDto {
                    title: l.title.clone(),
                    url: l.url.clone(),
                    group: l.group.clone(),
                    allowed: at.as_ref().is_some_and(|at| allowed(seat, at)),
                    can_allow: at.as_ref().is_some_and(can_allow),
                    host: at.map(|at| at.host).unwrap_or_default(),
                }
            })
            .collect(),
        budget_is_template: am_config::role_templates::seats()
            .iter()
            .any(|t| t.role == seat.role && t.budget == seat.budget),
    }
}

fn capability(view: &View<'_>, seat: &Seat, c: Capability) -> CapabilityChipDto {
    let runs = view.provider(seat, c);
    let mut providers = Vec::new();
    if let Some(kind) = c.provider_kind() {
        providers.push(ProviderChoiceDto {
            account: None,
            name: "Built-in".into(),
            price: "Free · no key".into(),
            current: runs.is_none(),
        });
        providers.extend(
            view.accounts_of(kind)
                .into_iter()
                .map(|id| ProviderChoiceDto {
                    name: view.account_name(&id),
                    price: view.price(&id),
                    current: runs == Some(id.as_str()),
                    account: Some(id),
                }),
        );
    }
    CapabilityChipDto {
        id: c.id().into(),
        name: capability_name(c).into(),
        on: view.is_on(seat, c),
        provider: runs.map(|id| view.account_name(id)),
        lets: format!("Lets {} {}", one_line(&seat.name), lets(c)),
        providers,
    }
}

/// What a capability lets a seat do, after "Lets <seat>".
fn lets(c: Capability) -> &'static str {
    match c {
        Capability::WebSearch => "search the web and read the results.",
        Capability::Browse => "read web pages on the hosts it is allowed.",
        Capability::Crawl => "own Sources that read a whole site, page by page.",
        Capability::FolderAccess => {
            "read the folders linked here, and write in one only when you allow it."
        }
        Capability::Files => "keep working files in a folder of its own.",
        Capability::Tables => "read its team's tables and write the one a step names.",
        Capability::WriteDocuments => "write the document a step names.",
        Capability::Memory => "keep notes for its later runs.",
        Capability::HandoffAsk => "ask another seat a question, at that seat's cost.",
        Capability::Calculate => "add up, compare and query tables on this Mac. It runs no code.",
    }
}

fn skills(view: &View<'_>, seat: &Seat) -> Vec<SkillCardDto> {
    let mut out: Vec<SkillCardDto> = view
        .snapshot
        .skills()
        .values()
        .map(|s| SkillCardDto {
            id: s.id.clone(),
            name: s.name.clone(),
            description: s.description.clone(),
            references: s.references.len() as u32,
            asks: s
                .asks_for
                .iter()
                .map(|t| SkillAskDto {
                    tool: one_line(t),
                    granted: seat.grants.contains(t),
                })
                .collect(),
            attached: seat.skills.contains(&s.id),
        })
        .collect();
    out.sort_by_key(|s| !s.attached);
    out
}

/// Where the folder `written` in a seat's file is.
fn place_of(root: &Path, written: &str) -> Option<PathBuf> {
    let home = || std::env::var_os("HOME").map(PathBuf::from);
    match written.strip_prefix("~/") {
        Some(rest) => Some(home()?.join(rest)),
        None if written == "~" => home(),
        None => Some(root.join(written)),
    }
}

fn folder(view: &View<'_>, seat: &Seat, root: &Path, f: &Folder) -> SeatFolderDto {
    let mut dto = SeatFolderDto {
        id: f.id.clone(),
        path: f.path.clone(),
        write: f.access == Access::ReadWrite,
        include: f.include.clone(),
        exclude: f.exclude.clone(),
        files: None,
        badges: Vec::new(),
        problem: None,
    };
    let names = place_of(root, &f.path)
        .ok_or_else(|| "this Mac's home folder is not known".to_string())
        .and_then(|at| {
            let grant = am_tools::link_folder(&f.id, &at, Access::Read).map_err(|e| match e {
                am_tools::FolderError::Refused(_, why) => why,
                other => other.to_string(),
            })?;
            am_tools::folder_names(&grant, &f.include, &f.exclude, MOST_ENTRIES)
                .map_err(|e| e.to_string())
        });
    let names = match names {
        Ok(names) => names,
        Err(why) => {
            dto.problem = Some(format!(
                "The folder cannot be listed now: {}.",
                one_line(&why)
            ));
            return dto;
        }
    };
    if names.more {
        dto.problem = Some(format!(
            "It holds more than {MOST_ENTRIES} entries; only those were counted."
        ));
    }
    dto.files = Some(names.files.len() as u32);
    let mut by: BTreeMap<String, (u32, FileKind)> = BTreeMap::new();
    for file in &names.files {
        let file = Path::new(file);
        let ext = file
            .extension()
            .map(|e| one_line(&e.to_string_lossy()).to_lowercase())
            .unwrap_or_default();
        let kind = FileKind::of(&am_tools::media_type(file, b""));
        by.entry(ext).or_insert((0, kind)).0 += 1;
    }
    let reads = view.file_reads(seat);
    dto.badges = by
        .into_iter()
        .map(|(ext, (files, kind))| badge(view, seat, reads, &ext, files, kind))
        .collect();
    // The one with no extension last: it has the only name in words.
    dto.badges
        .sort_by_key(|b| (b.ext == NO_EXTENSION, b.ext.clone()));
    dto
}

const NO_EXTENSION: &str = "no extension";

/// How the seat's model gets the files of `ext` (AD-31): as they are, as
/// plain text, by a PDF's text layer, or not at all.
fn badge(
    view: &View<'_>,
    seat: &Seat,
    model: ModelCapabilities,
    ext: &str,
    files: u32,
    kind: FileKind,
) -> FileBadgeDto {
    let native = match kind {
        FileKind::Text => true,
        FileKind::Pdf => model.reads_pdf,
        FileKind::Image => model.reads_images,
        FileKind::Office => model.reads_office,
        FileKind::Audio => model.reads_audio,
        FileKind::Other => false,
    };
    let reads = match kind {
        FileKind::Text if seat.text_fallback => "text",
        FileKind::Pdf if !native && seat.text_fallback => "text-layer",
        _ if native => "native",
        _ => "no",
    };
    let what = match kind {
        FileKind::Text => "text",
        FileKind::Pdf => "PDF files",
        FileKind::Image => "images",
        FileKind::Office => "office files",
        FileKind::Audio => "audio",
        FileKind::Other => "",
    };
    let which = if ext.is_empty() {
        "files with no extension".to_string()
    } else {
        format!(".{ext} files")
    };
    let route = "route these files to another seat.";
    let fix = match kind {
        FileKind::Other => "The app has no way to give a model this type.".to_string(),
        FileKind::Pdf => format!(
            "Choose a model that reads {what} for this seat, switch on Text fallback, or {route}"
        ),
        _ => format!("Choose a model that reads {what} for this seat, or {route}"),
    };
    FileBadgeDto {
        ext: if ext.is_empty() {
            NO_EXTENSION.into()
        } else {
            ext.to_uppercase()
        },
        files,
        reads: reads.into(),
        reason: (reads == "no").then(|| {
            let who = one_line(&seat.name);
            match view.model(seat) {
                Some(m) => format!(
                    "{who}'s model {} cannot read {which}. {fix}",
                    one_line(&shown_model(&m.model))
                ),
                None => format!("{who} has no model yet, so nothing reads {which}."),
            }
        }),
    }
}

// -------------------------------------------------------------- the changes

/// Edits of one list of the seat's file, by the places its items have now,
/// so each change lands on its own item in whatever order they came.
pub(crate) struct ListEdit {
    key: &'static str,
    count: usize,
    sets: Vec<(usize, &'static str, Value)>,
    removed: BTreeSet<usize>,
    added: Vec<Value>,
}

impl ListEdit {
    pub(crate) fn new(key: &'static str, count: usize) -> ListEdit {
        ListEdit {
            key,
            count,
            sets: Vec::new(),
            removed: BTreeSet::new(),
            added: Vec::new(),
        }
    }

    pub(crate) fn ops(self) -> Vec<EditOp> {
        let kept = self.count - self.removed.len();
        let whole = path(&[self.key]);
        if kept == 0 {
            return match (self.added.is_empty(), self.count) {
                (true, 0) => Vec::new(),
                (true, _) => vec![EditOp::Remove { path: whole }],
                (false, _) => vec![EditOp::Set {
                    path: whole,
                    value: self.added.into(),
                }],
            };
        }
        let at = |i: usize| path(&[self.key, &i.to_string()]);
        let sets = self
            .sets
            .into_iter()
            .filter(|(i, ..)| !self.removed.contains(i))
            .map(|(i, field, value)| EditOp::Set {
                path: path(&[self.key, &i.to_string(), field]),
                value,
            });
        let removes = self
            .removed
            .iter()
            .rev()
            .map(|i| EditOp::Remove { path: at(*i) });
        let adds = self
            .added
            .into_iter()
            .enumerate()
            .map(|(i, value)| EditOp::Set {
                path: at(kept + i),
                value,
            });
        sets.chain(removes).chain(adds).collect()
    }
}

/// The lists of the card one set of changes edits.
pub(crate) struct Lists {
    folders: ListEdit,
    skills: ListEdit,
    links: ListEdit,
    knowledge: ListEdit,
    /// The ids and paths of folders linked by this same set.
    linked: Vec<(String, String)>,
}

impl Lists {
    pub(crate) fn of(seat: &Seat) -> Lists {
        Lists {
            folders: ListEdit::new("folders", seat.folders.len()),
            skills: ListEdit::new("skills", seat.skills.len()),
            links: ListEdit::new("links", seat.links.len()),
            knowledge: ListEdit::new("knowledge", seat.knowledge.len()),
            linked: Vec::new(),
        }
    }

    pub(crate) fn ops(self) -> Vec<EditOp> {
        [self.folders, self.skills, self.links, self.knowledge]
            .into_iter()
            .flat_map(ListEdit::ops)
            .collect()
    }
}

/// `path` without what does not change where it leads.
fn plain_path(path: &str) -> &str {
    let mut out = path.trim();
    while let Some(rest) = out.strip_prefix("./") {
        out = rest;
    }
    out.trim_end_matches('/')
}

/// An id for the folder at `path`: its name as a config id, with a number
/// when `taken` has it.
fn folder_id(path: &str, taken: &dyn Fn(&str) -> bool) -> String {
    let name = path.rsplit('/').next().unwrap_or(path).to_lowercase();
    let words: Vec<&str> = name
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let base = Some(words.join("-"))
        .filter(|id| is_config_id(id))
        .unwrap_or_else(|| "folder".into());
    if !taken(&base) {
        return base;
    }
    (2u32..)
        .map(|n| format!("{base}-{n}"))
        .find(|id| !taken(id))
        .unwrap_or(base)
}

pub(crate) fn link_folder(
    view: &View<'_>,
    seat: &Seat,
    root: &Path,
    written: &str,
    lists: &mut Lists,
) -> Result<Said, EditRefusal> {
    let at = plain_path(written);
    if at.is_empty() || at.chars().any(char::is_control) {
        return Err(invalid(
            "Write the folder's path: from the project folder, or from your home folder with ~/ first.",
        ));
    }
    let shown = one_line(at);
    let place = place_of(root, at);
    let same = |other: &str| {
        plain_path(other) == at
            || match (&place, place_of(root, other)) {
                (Some(a), Some(b)) => a
                    .canonicalize()
                    .is_ok_and(|a| b.canonicalize().is_ok_and(|b| a == b)),
                _ => false,
            }
    };
    let linked = seat
        .folders
        .iter()
        .map(|f| f.path.as_str())
        .chain(lists.linked.iter().map(|(_, p)| p.as_str()))
        .any(same);
    if linked {
        return Err(invalid(format!("{shown} is linked already.")));
    }
    if !place.is_some_and(|p| p.is_dir()) {
        return Err(invalid(format!("There is no folder at {shown}.")));
    }
    let id = folder_id(at, &|id| {
        seat.folders.iter().any(|f| f.id == id) || lists.linked.iter().any(|(i, _)| i == id)
    });
    lists
        .folders
        .added
        .push(json!({"id": id, "path": at, "access": "read"}));
    lists.linked.push((id.clone(), at.to_string()));
    let who = one_line(&seat.name);
    let to = view.model_places(seat);
    let mut kinds = vec![(WideningKind::FolderLinked, id.clone())];
    let effect = if to.is_empty() {
        format!("{who} may read the files in {shown}.")
    } else {
        kinds.push((WideningKind::FolderToCloud, id));
        format!(
            "Files in {shown} will be sent to {} when {who} reads them. They leave this Mac.",
            listed(&to)
        )
    };
    Ok(Said {
        kinds,
        otherwise: effect.clone(),
        effect,
    })
}

fn folder_at<'s>(seat: &'s Seat, id: &str) -> Result<(usize, &'s Folder), EditRefusal> {
    seat.folders
        .iter()
        .enumerate()
        .find(|(_, f)| f.id == id)
        .ok_or_else(|| {
            invalid(format!(
                "The folder {} is not linked to this seat.",
                one_line(id)
            ))
        })
}

pub(crate) fn folder_access(
    seat: &Seat,
    root: &Path,
    id: &str,
    write: bool,
    lists: &mut Lists,
) -> Result<Said, EditRefusal> {
    let (i, f) = folder_at(seat, id)?;
    // The config's own rule (AD-30), said for a person at the card.
    let inside = |at: PathBuf| {
        let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
        real(&at).starts_with(real(root))
    };
    if write && place_of(root, &f.path).is_some_and(inside) {
        return Err(invalid(format!(
            "{} is inside the project, where a linked folder is only read. Link a folder outside the project to let the seat write in it.",
            one_line(&f.path)
        )));
    }
    let access = if write { "read_write" } else { "read" };
    lists.folders.sets.push((i, "access", access.into()));
    let (who, at) = (one_line(&seat.name), one_line(&f.path));
    let effect =
        format!("{who} may create and replace files in {at}. It never deletes or moves them.");
    Ok(Said {
        kinds: vec![
            (WideningKind::FolderWriteOn, f.id.clone()),
            (WideningKind::ToolGranted, FOLDER_WRITE_TOOL.into()),
        ],
        otherwise: if write {
            effect.clone()
        } else {
            format!("{who} only reads in {at}.")
        },
        effect,
    })
}

pub(crate) fn unlink_folder(seat: &Seat, id: &str, lists: &mut Lists) -> Result<Said, EditRefusal> {
    let (i, f) = folder_at(seat, id)?;
    lists.folders.removed.insert(i);
    Ok(plain(format!(
        "{} is taken off {}. No file in it is touched.",
        one_line(&f.path),
        one_line(&seat.name)
    )))
}

/// A change that never widens on its own.
fn plain(words: String) -> Said {
    Said {
        kinds: Vec::new(),
        effect: words.clone(),
        otherwise: words,
    }
}

pub(crate) fn text_fallback(view: &View<'_>, seat: &Seat, on: bool, ops: &mut Vec<EditOp>) -> Said {
    let at = path(&["text_fallback"]);
    if on {
        ops.push(EditOp::Set {
            path: at,
            value: true.into(),
        });
    } else if seat.text_fallback {
        ops.push(EditOp::Remove { path: at });
    }
    let who = one_line(&seat.name);
    let to = view.model_places(seat);
    let sent = if to.is_empty() {
        String::new()
    } else {
        format!(" It goes to {}.", listed(&to))
    };
    let effect = format!(
        "{who}'s model gets the plain text of text files and of PDF text layers.{sent} Office files and images are never converted."
    );
    Said {
        kinds: vec![(WideningKind::TextFallbackOn, "text_fallback".into())],
        otherwise: if on {
            effect.clone()
        } else {
            format!("{who}'s model gets only the files it reads itself.")
        },
        effect,
    }
}

pub(crate) fn skill(
    view: &View<'_>,
    seat: &Seat,
    id: &str,
    on: bool,
    lists: &mut Lists,
) -> Result<Said, EditRefusal> {
    let has = seat.skills.iter().position(|s| s == id);
    let name = one_line(id);
    if on && !view.snapshot.skills().contains_key(id) {
        return Err(invalid(format!(
            "There is no skill {name} in this project."
        )));
    }
    match (on, has) {
        (true, None) => lists.skills.added.push(id.into()),
        (false, Some(i)) => {
            lists.skills.removed.insert(i);
        }
        _ => {}
    }
    let who = one_line(&seat.name);
    Ok(Said {
        kinds: if on {
            vec![(WideningKind::ToolGranted, SKILL_TOOL.into())]
        } else {
            Vec::new()
        },
        effect: format!(
            "{who} gets the skill {name}, and with its first skill {}, which opens the files of its skills and nothing else.",
            tool_name(SKILL_TOOL)
        ),
        otherwise: if on {
            format!("{who} gets the skill {name}: instructions, no tool and no host.")
        } else {
            format!("{who} loses the skill {name}.")
        },
    })
}

/// `seat`: with the hosts the same list allows.
pub(crate) fn add_link(
    seat: &Seat,
    title: &str,
    url: &str,
    group: Option<&str>,
    lists: &mut Lists,
) -> Result<Said, EditRefusal> {
    let (title, url) = (title.trim(), url.trim());
    let group = group.map(str::trim).filter(|g| !g.is_empty());
    if title.is_empty() {
        return Err(invalid("The link needs a title."));
    }
    let Some(at) = link_target(url) else {
        return Err(invalid(format!(
            "{} is not a web address this can save. It starts with https:// or http://, with no name or password in it.",
            one_line(url)
        )));
    };
    if seat.links.iter().any(|l| l.url == url) {
        return Err(invalid(format!("{} is saved already.", one_line(url))));
    }
    let mut item = json!({"title": title, "url": url});
    if let Some(group) = group {
        item["group"] = group.into();
    }
    lists.links.added.push(item);
    let (who, host) = (one_line(&seat.name), at.host.clone());
    let effect = if allowed(seat, &at) {
        format!("{who} keeps a link to {host}, which its readers may open.")
    } else if !can_allow(&at) {
        format!(
            "{who} keeps a link to {host}. Its readers cannot open it, and allowing {host} would not change that."
        )
    } else {
        format!(
            "{who} keeps a link to {host}. Its readers open nothing there until you allow {host}."
        )
    };
    Ok(Said {
        kinds: vec![(WideningKind::LinkHostAdded, host)],
        otherwise: effect.clone(),
        effect,
    })
}

pub(crate) fn remove_link(seat: &Seat, url: &str, lists: &mut Lists) -> Result<Said, EditRefusal> {
    let Some(i) = seat.links.iter().position(|l| l.url == url) else {
        return Err(invalid(format!(
            "{} is not one of the seat's links.",
            one_line(url)
        )));
    };
    lists.links.removed.insert(i);
    Ok(plain(format!(
        "The link {} is taken off {}.",
        one_line(&seat.links[i].title),
        one_line(&seat.name)
    )))
}

/// A kept file on the list or off it. Its copy is never touched.
pub(crate) fn reference(
    layout: Option<&RuntimeLayout>,
    seat: &Seat,
    file: &str,
    on: bool,
    lists: &mut Lists,
) -> Result<Said, EditRefusal> {
    let has = seat.knowledge.iter().position(|k| k.file == file);
    let (who, name) = (one_line(&seat.name), one_line(file));
    if on && layout.and_then(|l| kept(l, &seat.id, file)).is_none() {
        return Err(invalid(format!(
            "The app keeps no file {name} for this seat. Add the file first."
        )));
    }
    match (on, has) {
        (true, None) => lists.knowledge.added.push(json!({"file": file})),
        (false, Some(i)) => {
            lists.knowledge.removed.insert(i);
        }
        _ => {}
    }
    Ok(plain(if on {
        format!("{who} may read the reference file {name}.")
    } else {
        format!("The reference file {name} is taken off {who}. The app keeps its copy.")
    }))
}

/// Where a capability's Account sends what it is given, said first.
pub(crate) fn account_first(
    view: &View<'_>,
    seat: &Seat,
    c: Capability,
    account: Option<&str>,
) -> String {
    match account.filter(|a| *a != BUILTIN_PROVIDER) {
        Some(a) if c == Capability::WebSearch => format!(
            "{} may send search queries to {}. ",
            one_line(&seat.name),
            view.service_host(a)
        ),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folders_id_is_its_name_and_never_taken_twice() {
        let id = |path: &str, taken: &[&str]| folder_id(path, &|id| taken.contains(&id));
        assert_eq!(id("files/inputs", &[]), "inputs");
        assert_eq!(id("~/My Notes (2)", &[]), "my-notes-2");
        assert_eq!(id("files/inputs", &["inputs", "inputs-2"]), "inputs-3");
        assert_eq!(id("files/…", &[]), "folder");
    }

    #[test]
    fn list_edits_land_on_the_items_they_were_made_for() {
        let mut e = ListEdit::new("folders", 3);
        e.removed.extend([0, 1]);
        e.sets.push((2, "access", "read".into()));
        e.sets.push((1, "access", "read".into()));
        e.added.push("new".into());
        assert_eq!(
            e.ops(),
            [
                EditOp::Set {
                    path: path(&["folders", "2", "access"]),
                    value: "read".into()
                },
                EditOp::Remove {
                    path: path(&["folders", "1"])
                },
                EditOp::Remove {
                    path: path(&["folders", "0"])
                },
                EditOp::Set {
                    path: path(&["folders", "1"]),
                    value: "new".into()
                },
            ]
        );
        let mut e = ListEdit::new("skills", 1);
        e.removed.insert(0);
        assert_eq!(
            e.ops(),
            [EditOp::Remove {
                path: path(&["skills"])
            }]
        );
        assert!(ListEdit::new("skills", 0).ops().is_empty());
    }

    #[test]
    fn a_link_is_a_plain_web_address() {
        assert_eq!(
            link_target("https://Site.example/x").unwrap().host,
            "site.example"
        );
        for bad in [
            "file:///etc/hosts",
            "javascript:x",
            "https://name:word@site.example/",
            "https://site.example/a b",
            "site.example",
            "",
        ] {
            assert!(link_target(bad).is_none(), "{bad}");
        }
    }
}
