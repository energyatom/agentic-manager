//! Story 5.8 (owner, 2026-12-28): which Human seat wears each of
//! `company.yaml`'s hats, decided here once for the check and the chart.

use std::collections::BTreeMap;

use crate::entities::{Hat, Seat};
use crate::finding::Report;
use crate::snapshot::ConfigSnapshot;
use crate::widening::PERSON_ROLE;

/// Where a hat is written, for the check across files.
#[derive(Debug, Clone)]
pub(crate) struct HatLine {
    pub file: String,
    pub hat: String,
    /// The line of its `seat:`, else of its id.
    pub line: u32,
    pub seat: Option<String>,
}

impl ConfigSnapshot {
    /// The seat that wears `hat`: the one it names, else the project's only
    /// Human seat. `None`: it names none and there is no Human seat, or more
    /// than one.
    pub fn hat_seat(&self, hat: &Hat) -> Option<String> {
        match (&hat.seat, people(self.seats()).as_slice()) {
            (Some(id), _) => Some(id.clone()),
            (None, [only]) => Some(only.to_string()),
            (None, _) => None,
        }
    }
}

/// The ids of the Human seats, in order.
fn people(seats: &BTreeMap<String, Seat>) -> Vec<&str> {
    seats
        .values()
        .filter(|s| s.role == PERSON_ROLE)
        .map(|s| s.id.as_str())
        .collect()
}

/// A hat is worn by a person, so the seat it names must be a Human seat; a
/// hat that names none is nobody's once there are several. An unknown seat is
/// reported by its own reference.
pub(crate) fn check(
    hats: &[HatLine],
    seats: &BTreeMap<String, Seat>,
    reports: &mut BTreeMap<String, Report>,
) {
    let people = people(seats);
    for h in hats {
        let rep = reports
            .entry(h.file.clone())
            .or_insert_with(|| Report::new(&h.file));
        match &h.seat {
            Some(id) if seats.get(id).is_some_and(|s| s.role != PERSON_ROLE) => {
                let fix = if people.is_empty() {
                    format!(
                        "remove `seat:` from the hat, or add a seat with `role: {PERSON_ROLE}` and name it"
                    )
                } else {
                    format!("name one of the Human seats: {}", people.join(", "))
                };
                rep.error(
                    h.line,
                    format!("hat '{}': seat '{id}' is not a Human seat", h.hat),
                    fix,
                );
            }
            None if people.len() > 1 => rep.warning(
                h.line,
                format!(
                    "hat '{}' does not say which Human seat wears it, so it is on no card",
                    h.hat
                ),
                format!(
                    "add `seat: <seat-id>` to the hat, one of: {}",
                    people.join(", ")
                ),
            ),
            _ => {}
        }
    }
}
