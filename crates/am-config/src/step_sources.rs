//! Story 4.32 (AD-39, AD-10): a step's `inputs: [source:<id>]`, checked
//! once every Source is read. The Source must exist, be a Local Repository
//! writing records (a Source writing a table is read through the table),
//! and belong to the step's seat: a seat reads only the Sources it owns,
//! the most conservative reading until epic 5's seat sheet says more.

use std::collections::BTreeMap;

use crate::entities::{Seat, Source, SourceOutput};
use crate::finding::Report;
use crate::refs::StepSourceLine;

/// The one Source type whose records a step reads in v1.
pub(crate) const LOCAL_REPOSITORY: &str = "local-repository";

pub(crate) fn check(
    lines: &[StepSourceLine],
    sources: &BTreeMap<String, Source>,
    seats: &BTreeMap<String, Seat>,
    reports: &mut BTreeMap<String, Report>,
) {
    for l in lines {
        let rep = reports
            .entry(l.file.clone())
            .or_insert_with(|| Report::new(&l.file));
        let Some(source) = sources.get(&l.source) else {
            let known: Vec<&str> = sources.keys().map(String::as_str).collect();
            rep.error(
                l.line,
                format!(
                    "step '{}' reads the Source '{}', and there is no sources/{}.yaml (known: {})",
                    l.step,
                    l.source,
                    l.source,
                    if known.is_empty() {
                        "(none yet)".to_string()
                    } else {
                        known.join(", ")
                    }
                ),
                "name a Source in sources/, or add its file",
            );
            continue;
        };
        if source.source_type != LOCAL_REPOSITORY {
            rep.error(
                l.line,
                format!(
                    "step '{}' reads the Source '{}' of type '{}'; a step reads the records of a local-repository Source only",
                    l.step, l.source, source.source_type
                ),
                "read a local-repository Source, or read this Source's output where it writes it",
            );
            continue;
        }
        if source.output != SourceOutput::Records {
            rep.error(
                l.line,
                format!(
                    "step '{}' reads the Source '{}', which writes a table, not records; a step reads that table instead",
                    l.step, l.source
                ),
                "give the Source `output: { records: true }`, or remove the input",
            );
            continue;
        }
        // Review round 1, item 5 (until story 4.9): no tool on the reading
        // seat could carry a record off this Mac or out of the journal.
        if let Some(seat) = seats.get(&l.seat) {
            let off: Vec<String> = seat
                .grants
                .iter()
                .filter(|g| !am_domain::tool_manifest::keeps_records_on_this_mac(g))
                .map(|g| format!("`{g}`"))
                .collect();
            if !off.is_empty() {
                rep.error(
                    l.line,
                    format!(
                        "step '{}' reads the Source '{}' on the seat '{}', which is granted {}; until story 4.9 a step that reads dropped files runs on a seat with no tool that could carry them off this Mac or out of the journal (a network or MCP tool, `ask_seat`, memory, or workspace and folder writes)",
                        l.step,
                        l.source,
                        l.seat,
                        off.join(", ")
                    ),
                    "turn those capabilities or tools off for the seat, or read the Source on a seat without them",
                );
            }
        }
        if source.owner_seat != l.seat {
            rep.error(
                l.line,
                format!(
                    "step '{}' runs on the seat '{}' and reads the Source '{}', which belongs to the seat '{}'; a seat reads only the Sources it owns",
                    l.step, l.seat, l.source, source.owner_seat
                ),
                format!(
                    "run the step on the seat '{}', or make that seat the Source's `owner_seat`",
                    source.owner_seat
                ),
            );
        }
    }
}
