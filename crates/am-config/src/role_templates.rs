//! The role templates' preferred models, embedded (story 2.6, R3; Design
//! decision "Role templates reach the binary by `include_str!`"). The files
//! under `templates/roles/<role>/seats/` stay the one source: the binary
//! embeds their bytes and parses each with the loader's own seat parser, so
//! the Recommended model changes with the data only. A test proves the
//! embedded lists equal what `agentic validate --template` reads from the
//! folder.

use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::entities::{ModelRef, Seat};
use crate::finding::Report;
use crate::{frontmatter, kinds, refs::Refs, seat_fix};

/// Story 4.17: the seat file of the role template `role` (its folder name)
/// as shipped in this binary.
pub(crate) fn seat_text(role: &str) -> Option<&'static str> {
    ROLE_SEATS
        .iter()
        .find(|(stem, _)| *stem == role)
        .map(|(_, text)| *text)
}

/// Each role template's seat file, in the order the app lists the roles:
/// its folder name and its bytes.
const ROLE_SEATS: [(&str, &str); 8] = [
    (
        "head",
        include_str!("../../../templates/roles/head/seats/head.md"),
    ),
    (
        "coordinator",
        include_str!("../../../templates/roles/coordinator/seats/coordinator.md"),
    ),
    (
        "analyst",
        include_str!("../../../templates/roles/analyst/seats/analyst.md"),
    ),
    (
        "researcher",
        include_str!("../../../templates/roles/researcher/seats/researcher.md"),
    ),
    (
        "reviewer",
        include_str!("../../../templates/roles/reviewer/seats/reviewer.md"),
    ),
    (
        "writer",
        include_str!("../../../templates/roles/writer/seats/writer.md"),
    ),
    (
        "specialist",
        include_str!("../../../templates/roles/specialist/seats/specialist.md"),
    ),
    (
        "human",
        include_str!("../../../templates/roles/human/seats/human.md"),
    ),
];

/// Role (the template seat's `role:`) → its preferred models: the template's
/// `model`, then its `fallback`, in order. The Human seat's role maps to an
/// empty list.
pub fn preferences() -> BTreeMap<String, Vec<ModelRef>> {
    seats()
        .into_iter()
        .map(|seat| {
            let mut prefs: Vec<ModelRef> = seat.model.iter().cloned().collect();
            prefs.extend(seat.fallback.iter().cloned());
            (seat.role, prefs)
        })
        .collect()
}

/// Story 5.10: each role template's seat as the loader reads it, its id the
/// template's folder name, in the order the app lists the roles. A template
/// that does not parse is left out (the template tests keep them clean).
pub fn seats() -> Vec<Seat> {
    let mut out = Vec::new();
    for (stem, text) in ROLE_SEATS {
        let rel = format!("seats/{stem}.md");
        let mut rep = Report::new(&rel);
        let mut refs = Refs::default();
        let places = kinds::Places {
            project: PathBuf::from(format!("templates/roles/{stem}")),
            home: None,
            knowledge_root: None,
            recent_roots: Vec::new(),
        };
        let Some((front, offset, body)) = frontmatter(&mut rep, text, &seat_fix()) else {
            continue;
        };
        let Some(node) = kinds::yaml(&mut rep, front, offset) else {
            continue;
        };
        let Some(seat) = kinds::seat(&mut rep, &mut refs, &places, stem, &node, body) else {
            continue;
        };
        out.push(seat);
    }
    out
}
