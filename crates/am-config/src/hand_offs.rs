//! Epic 3 story 15 (AD-41, AD-44's hand-off half): the checks of every
//! step's `handoff:` that need more than its own file, once every file is
//! read: the target team, workflow and step exist and belong together; a
//! step target is the next step of the sending workflow, a workflow target
//! is another workflow; every receiving team other than the sending
//! workflow's lists `<sending-team>/<sending-workflow>` in its `accepts:`;
//! and workflow hand-offs form no cycle.

use std::collections::{BTreeMap, BTreeSet};

use crate::entities::{Company, Seat, Workflow};
use crate::finding::Report;
use crate::refs::HandOffLine;

/// Every hand-off's checks across files; findings go to the report of the
/// workflow file that declares it.
pub(crate) fn check(
    lines: &[HandOffLine],
    company: Option<&Company>,
    seats: &BTreeMap<String, Seat>,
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
    let mut edges: Vec<(String, String, String, u32)> = Vec::new();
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
                ));
                vec![target.team.clone()]
            }
        };
        let entry = format!("{}/{}", w.team, w.id);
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
fn cycles(edges: &[(String, String, String, u32)], reports: &mut BTreeMap<String, Report>) {
    let mut sorted: Vec<&(String, String, String, u32)> = edges.iter().collect();
    sorted.sort();
    let nodes: BTreeSet<&str> = sorted.iter().map(|e| e.0.as_str()).collect();
    let mut done: BTreeSet<String> = BTreeSet::new();
    for start in nodes {
        if done.contains(start) {
            continue;
        }
        let mut stack: Vec<String> = Vec::new();
        visit(start, &sorted, &mut stack, &mut done, reports);
    }
}

fn visit(
    node: &str,
    edges: &[&(String, String, String, u32)],
    stack: &mut Vec<String>,
    done: &mut BTreeSet<String>,
    reports: &mut BTreeMap<String, Report>,
) {
    stack.push(node.to_string());
    for e in edges.iter().filter(|e| e.0 == node) {
        if let Some(at) = stack.iter().position(|n| n == &e.1) {
            let mut path: Vec<&str> = stack[at..].iter().map(String::as_str).collect();
            path.push(&e.1);
            let rep = reports
                .entry(e.2.clone())
                .or_insert_with(|| Report::new(&e.2));
            rep.error(
                e.3,
                format!(
                    "hand-offs between workflows make a cycle: {}",
                    path.join(" → ")
                ),
                format!(
                    "remove the hand-off from '{}' to '{}', or hand off to a workflow outside the cycle",
                    e.0, e.1
                ),
            );
        } else if !done.contains(e.1.as_str()) {
            visit(&e.1, edges, stack, done, reports);
        }
    }
    stack.pop();
    done.insert(node.to_string());
}
