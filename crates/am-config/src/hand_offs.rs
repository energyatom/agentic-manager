//! Epic 3 story 15 (AD-41, AD-44's hand-off half): the checks of every
//! step's `handoff:` that need more than its own file, once every file is
//! read: the target team, workflow and step exist and belong together; a
//! step target is the next step of the sending workflow, a workflow target
//! is another workflow; every receiving team other than the sending
//! workflow's lists `<sending-team>/<sending-workflow>` in its `accepts:`;
//! workflow hand-offs form no cycle; and (story 3.16) a review's seat
//! exists and its team accepts the sending workflow too.

use std::collections::{BTreeMap, BTreeSet};

use crate::entities::{Company, PayloadDecl, ReviewDecl, Seat, Step, Table, Workflow};
use crate::finding::Report;
use crate::refs::{EventLine, HandOffLine};

/// One edge of the workflow graph: from, to, file, line, and whether it is
/// an event trigger (story 4.15) rather than a hand-off.
type GraphEdge = (String, String, String, u32, bool);

/// Every hand-off's checks across files; findings go to the report of the
/// workflow file that declares it.
pub(crate) fn check(
    lines: &[HandOffLine],
    events: &[EventLine],
    company: Option<&Company>,
    seats: &BTreeMap<String, Seat>,
    tables: &BTreeMap<String, Table>,
    workflows: &BTreeMap<String, Workflow>,
    reports: &mut BTreeMap<String, Report>,
) {
    let teams: BTreeMap<&str, BTreeSet<&str>> = company
        .map(|c| {
            c.teams
                .iter()
                .map(|t| {
                    (
                        t.id.as_str(),
                        t.accepts.iter().map(String::as_str).collect(),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    // Workflow edges for the cycle check: (from, to, file, line).
    let mut edges: Vec<GraphEdge> = event_edges(events, workflows);
    for at in lines {
        let Some((w, i)) = sender(workflows, &at.file, &at.step) else {
            continue;
        };
        let step = &w.steps[i];
        let Some(h) = &step.handoff else {
            continue;
        };
        let rep = reports
            .entry(at.file.clone())
            .or_insert_with(|| Report::new(&at.file));
        let name = &step.id;
        let entry = format!("{}/{}", w.team, w.id);
        if let Some(r) = &h.review {
            review(rep, at, r, step, w, seats, &teams);
            reach(rep, at, r, step, seats, tables);
            // Story 3.16b (AD-42 "Approve makes current what was seen").
            if let (PayloadDecl::Output, Some(doc)) = (&h.payload, &step.document) {
                rep.error(
                    r.line as u32,
                    format!(
                        "the hand-off of step '{name}' is reviewed with `payload: output`, but the step versions document '{doc}': its reviewer would see the final message while an approve makes the document's version current"
                    ),
                    format!(
                        "use `payload: document:{doc}`, so the reviewer sees the version an approve makes current"
                    ),
                );
            }
        }
        if !teams.contains_key(h.to_team.as_str()) {
            rep.error(
                at.to_line,
                format!(
                    "the hand-off of step '{name}' names team '{}', which company.yaml does not declare",
                    h.to_team
                ),
                format!(
                    "use a declared team: {}",
                    teams.keys().copied().collect::<Vec<_>>().join(", ")
                ),
            );
            continue;
        }
        let Some(target) = workflows.get(&h.to_workflow) else {
            rep.error(
                at.to_line,
                format!(
                    "the hand-off of step '{name}' names workflow '{}', which does not exist",
                    h.to_workflow
                ),
                format!(
                    "use one of: {}",
                    workflows.keys().cloned().collect::<Vec<_>>().join(", ")
                ),
            );
            continue;
        };
        if target.team != h.to_team {
            rep.error(
                at.to_line,
                format!(
                    "the hand-off of step '{name}' names '{}/{}', and workflow '{}' belongs to team '{}'",
                    h.to_team, h.to_workflow, h.to_workflow, target.team
                ),
                format!("write `to: {}/{}`", target.team, h.to_workflow),
            );
            continue;
        }
        let receiving: Vec<String> = match &h.to_step {
            Some(to) => {
                if h.to_workflow != w.id {
                    rep.error(
                        at.to_line,
                        format!(
                            "the hand-off of step '{name}' names step '{to}' of workflow '{}'; a hand-off into a step goes to the next step of its own workflow '{}'",
                            h.to_workflow, w.id
                        ),
                        format!(
                            "write `to: {}/{}` to start that workflow, or name the next step of '{}'",
                            h.to_team, h.to_workflow, w.id
                        ),
                    );
                    continue;
                }
                let Some(j) = w.steps.iter().position(|s| &s.id == to) else {
                    rep.error(
                        at.to_line,
                        format!(
                            "the hand-off of step '{name}' names step '{to}', which workflow '{}' does not have",
                            w.id
                        ),
                        format!(
                            "use one of its steps: {}",
                            w.steps.iter().map(|s| s.id.as_str()).collect::<Vec<_>>().join(", ")
                        ),
                    );
                    continue;
                };
                if j != i + 1 {
                    let next = w.steps.get(i + 1).map(|s| s.id.as_str());
                    rep.error(
                        at.to_line,
                        format!(
                            "the hand-off of step '{name}' names step '{to}', which is not the step right after it"
                        ),
                        match next {
                            Some(n) => format!("hand off to the next step: `to: {}/{}/{n}`", w.team, w.id),
                            None => "the last step hands off into another workflow: `to: <team-id>/<workflow-id>`".to_string(),
                        },
                    );
                    continue;
                }
                let target_step = &w.steps[j];
                let mut ids: Vec<String> = target_step.seat.iter().cloned().collect();
                ids.extend(target_step.seats.iter().cloned());
                let mut out: Vec<String> = Vec::new();
                for seat in ids {
                    if let Some(t) = seats.get(&seat).map(|s| s.team.clone())
                        && !out.contains(&t)
                    {
                        out.push(t);
                    }
                }
                out
            }
            None => {
                if h.to_workflow == w.id {
                    rep.error(
                        at.to_line,
                        format!(
                            "the hand-off of step '{name}' names its own workflow '{}'; a hand-off into a workflow starts another workflow",
                            w.id
                        ),
                        "name another workflow, or the next step of this one: `to: <team-id>/<workflow-id>/<step-id>`",
                    );
                    continue;
                }
                edges.push((
                    w.id.clone(),
                    h.to_workflow.clone(),
                    at.file.clone(),
                    at.line,
                    false,
                ));
                vec![target.team.clone()]
            }
        };
        for team in receiving.iter().filter(|t| **t != w.team) {
            let accepted = teams
                .get(team.as_str())
                .is_some_and(|a| a.contains(entry.as_str()));
            if !accepted {
                rep.error(
                    at.line,
                    format!(
                        "the hand-off of step '{name}' goes to team '{team}', which does not accept hand-offs from '{entry}'"
                    ),
                    format!(
                        "add `- {entry}` under `accepts:` of team '{team}' in company.yaml, or hand off within team '{}'",
                        w.team
                    ),
                );
            }
        }
    }
    cycles(&edges, reports);
}

/// Story 3.16 (AD-42; R2, R3, R8, D11): the reviewer is a known seat; its
/// team accepts `<sending-team>/<sending-workflow>` unless it is the
/// sending team (an error at the review's `seat:` line); a seat reviewing
/// its own step is a warning.
fn review(
    rep: &mut Report,
    at: &HandOffLine,
    r: &ReviewDecl,
    step: &Step,
    w: &Workflow,
    seats: &BTreeMap<String, Seat>,
    teams: &BTreeMap<&str, BTreeSet<&str>>,
) {
    let name = &step.id;
    let entry = format!("{}/{}", w.team, w.id);
    let entry = entry.as_str();
    let review_line = r.line as u32;
    let seat_line = at.review_seat_line.unwrap_or(review_line);
    let Some(reviewer) = seats.get(&r.seat) else {
        rep.error(
            review_line,
            format!(
                "the review of the hand-off of step '{name}' names seat '{}', which does not exist",
                r.seat.escape_debug()
            ),
            "set `seat:` under `review:` to the id of a seat (its file name in seats/ without .md)",
        );
        return;
    };
    if step.seat.as_deref() == Some(r.seat.as_str()) {
        rep.warning(
            seat_line,
            format!(
                "step '{name}' is reviewed by its own seat '{}'; a seat reviewing the work it wrote checks nothing new",
                r.seat
            ),
            "name another seat under `review:`, one that did not write the step's output",
        );
    }
    let team = &reviewer.team;
    if *team != w.team && !teams.get(team.as_str()).is_some_and(|a| a.contains(entry)) {
        rep.error(
            seat_line,
            format!(
                "the review of the hand-off of step '{name}' is by seat '{}' of team '{team}', which does not accept hand-offs from '{entry}'",
                r.seat
            ),
            format!(
                "add `- {entry}` under `accepts:` of team '{team}' in company.yaml, or name a reviewer of team '{}'",
                w.team
            ),
        );
    }
}

/// Story 4.22 (AD-42 "Reviewer's reach", owner 2026-12-05): a reviewer
/// is shown the rows its producer read from its declared table only when
/// the reviewer's team owns the table or the table's `grants:` lists it;
/// otherwise the gate fails at run time, so validate warns at the review's
/// `seat:` line.
fn reach(
    rep: &mut Report,
    at: &HandOffLine,
    r: &ReviewDecl,
    step: &Step,
    seats: &BTreeMap<String, Seat>,
    tables: &BTreeMap<String, Table>,
) {
    let (Some(reviewer), Some(table)) = (
        seats.get(&r.seat),
        step.table.as_ref().and_then(|t| tables.get(t)),
    ) else {
        return;
    };
    let team = &reviewer.team;
    if *team == table.team || table.grants.contains(team) {
        return;
    }
    let seat_line = at.review_seat_line.unwrap_or(r.line as u32);
    rep.warning(
        seat_line,
        format!(
            "the review of the hand-off of step '{}' is by seat '{}' of team '{team}', which holds no grant to the step's table '{}' (of team '{}'), so the gate fails when the step has read rows of it: a reviewer is shown only what it may read",
            step.id, r.seat, table.id, table.team
        ),
        format!(
            "add `- {team}` under `grants:` in tables/{}.yaml, or name a reviewer of team '{}'",
            table.id, table.team
        ),
    );
}

/// The sending workflow and the step's index, by the file and step id.
fn sender<'w>(
    workflows: &'w BTreeMap<String, Workflow>,
    file: &str,
    step: &str,
) -> Option<(&'w Workflow, usize)> {
    let stem = file
        .rsplit('/')
        .next()
        .and_then(|f| f.rsplit_once('.'))
        .map(|(s, _)| s)?;
    let w = workflows.get(stem)?;
    let i = w.steps.iter().position(|s| s.id == step)?;
    Some((w, i))
}

/// AD-44 (the hand-off half): a cycle of workflow hand-offs is an error at
/// the hand-off that closes it, naming every workflow in it once.
fn cycles(edges: &[GraphEdge], reports: &mut BTreeMap<String, Report>) {
    let mut sorted: Vec<&GraphEdge> = edges.iter().collect();
    sorted.sort();
    let nodes: BTreeSet<&str> = sorted.iter().map(|e| e.0.as_str()).collect();
    let mut done: BTreeSet<String> = BTreeSet::new();
    for start in nodes {
        if done.contains(start) {
            continue;
        }
        let mut stack: Vec<String> = Vec::new();
        let mut path: Vec<&GraphEdge> = Vec::new();
        visit(start, &sorted, &mut stack, &mut path, &mut done, reports);
    }
}

/// Story 4.15 (AD-44): the event-trigger edges of the workflow graph: the
/// source workflow (a `document_updated` source: every workflow with a
/// step that versions the document) to the workflow the trigger is in.
fn event_edges(events: &[EventLine], workflows: &BTreeMap<String, Workflow>) -> Vec<GraphEdge> {
    let mut out = Vec::new();
    for e in events {
        let Some(target) = e
            .file
            .strip_prefix("workflows/")
            .and_then(|f| f.rsplit_once('.'))
            .map(|(stem, _)| stem)
            .filter(|stem| workflows.contains_key(*stem))
        else {
            continue;
        };
        let sources: Vec<String> = match e.on.split_once(':') {
            Some(("workflow_completed", wf)) => vec![wf.to_string()],
            Some(("step_completed", at)) => at
                .split_once('/')
                .map(|(wf, _)| vec![wf.to_string()])
                .unwrap_or_default(),
            Some(("document_updated", doc)) => workflows
                .values()
                .filter(|w| w.steps.iter().any(|s| s.document.as_deref() == Some(doc)))
                .map(|w| w.id.clone())
                .collect(),
            _ => Vec::new(),
        };
        for s in sources {
            out.push((s, target.to_string(), e.file.clone(), e.line, true));
        }
    }
    out
}

fn visit<'e>(
    node: &str,
    edges: &[&'e GraphEdge],
    stack: &mut Vec<String>,
    path: &mut Vec<&'e GraphEdge>,
    done: &mut BTreeSet<String>,
    reports: &mut BTreeMap<String, Report>,
) {
    stack.push(node.to_string());
    for e in edges.iter().copied().filter(|e| e.0 == node) {
        if let Some(at) = stack.iter().position(|n| n == &e.1) {
            let mut names: Vec<&str> = stack[at..].iter().map(String::as_str).collect();
            names.push(&e.1);
            let rep = reports
                .entry(e.2.clone())
                .or_insert_with(|| Report::new(&e.2));
            let mut cycle: Vec<&GraphEdge> = path[at..].to_vec();
            cycle.push(e);
            if cycle.iter().all(|c| !c.4) {
                rep.error(
                    e.3,
                    format!(
                        "hand-offs between workflows make a cycle: {}",
                        names.join(" → ")
                    ),
                    format!(
                        "remove the hand-off from '{}' to '{}', or hand off to a workflow outside the cycle",
                        e.0, e.1
                    ),
                );
            } else {
                let at_lines: Vec<String> = cycle
                    .iter()
                    .map(|c| {
                        format!(
                            "{}:{} ({} '{}' → '{}')",
                            c.2,
                            c.3,
                            if c.4 { "event trigger" } else { "hand-off" },
                            c.0,
                            c.1
                        )
                    })
                    .collect();
                rep.error(
                    e.3,
                    format!(
                        "event triggers and hand-offs between workflows make a cycle: {}; its edges: {}",
                        names.join(" → "),
                        at_lines.join(", ")
                    ),
                    format!(
                        "remove the {} from '{}' to '{}', or start a workflow outside the cycle (AD-44)",
                        if e.4 { "event trigger" } else { "hand-off" },
                        e.0,
                        e.1
                    ),
                );
            }
        } else if !done.contains(e.1.as_str()) {
            path.push(e);
            visit(&e.1, edges, stack, path, done, reports);
            path.pop();
        }
    }
    stack.pop();
    done.insert(node.to_string());
}
