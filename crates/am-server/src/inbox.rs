//! The Inbox over `/api/v1` (epic 3 story 4; AD-13, AD-14, AD-15, AD-28):
//!
//! - `GET /api/v1/inbox` (CLI class): the open items of the open project;
//! - `GET /api/v1/inbox/{id}` (CLI class): one item, its payload's text and,
//!   once resolved, the note it carried;
//! - `POST /api/v1/inbox/{id}/resolve {decision, note?, confirmItemId?}`
//!   (UI class, Question 4): a person's decision, recorded as You
//!   (Reviewer) through the store's one Human-only command, then applied by
//!   the server as `System(engine)` (`am_engine::gate::apply_resolution`).
//!   It runs no model step: a run it leaves ready goes on with `agentic
//!   resume` (story 3.9). A tainted Review's approve needs `confirmItemId` equal to the
//!   item's id (owner condition 2), as `agentic gate` needs it typed.
//!
//! Review round 1: an approve or a return is refused before anything is
//! written while the project's config is not the snapshot the run pinned
//! (R1: [`PinCheck`], which am-app hands the server; none fails closed),
//! or while the run could not go on (R2: `am_engine::run::ready_to_go_on`).
//! An apply that fails after the person's decision committed answers 200
//! with `applied: false`, never 500.
//!
//! Story 3.10 (D11): a Question that offers choices (a context overflow's)
//! is answered with `choice`, one it offers (`choice-required`,
//! `choice-not-offered`), and an optional note under ticket 4's rules
//! (`note-invalid`), through the store's one Human-only answer command; the
//! server applies it as `System(engine)` (Split input finishes the run;
//! Use fallback leaves it ready for `agentic resume`). Use fallback is
//! checked as an approve is (R1, R2) before anything is written.
//!
//! Story 4.29 (DR-315; AD-42, AD-29): an approve of a Review item that holds
//! a document version is refused `decision-not-allowed` with "approve in
//! the terminal for now" until story 6.7 shows the held text here.
//!
//! Every refusal is AD-14's envelope and changes nothing: `not-found`,
//! `no-project`, `run-cancelled` (story 3.11), `review-refused` (story 4.30), `item-resolved`, `not-waiting`, `decision-not-allowed`,
//! `note-required`, `confirm-required` (Decision 6), `config-changed` and
//! `not-continuable` (review round 1).
//!
//! Story 4.3 (AD-8, AD-15, AD-28; RULE-11): a Budget ask is answered
//! `leave_stopped` (200) or `raise_once`, a two-call exchange: without
//! `confirmToken` the request is checked and a single-use token goes to
//! the asking session's latest live event socket only (202, nothing
//! written; no live socket: 409 `websocket-required`); with it, the token
//! is taken (403 `confirm-token-invalid` when it does not confirm exactly
//! this request) and the raise recorded (200). See [`crate::confirm`].
//! Story 4.31 (DR-327): both calls carry the amount typed a second time
//! (`retypedRaiseToMicro`); without it, or with another amount, the first
//! call issues no token and the writer refuses the second.

use am_api::{
    ApprovalPayloadDto, InboxItemDetailDto, InboxItemDto, ProposalCardDto, ProposalSourceDto,
    ReproposedDto, ResolutionDto, ResolveBody, ReviewNoteDto, UntrustedTextDto,
};
use am_domain::{Decision, HumanActor, InboxKind, QuestionChoice, REVIEWER_HAT, StepStatus};
use am_engine::scheduler::UnsavedStop;
use am_store::{InboxItemRow, Reader, StoreError};
use axum::Extension;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use std::sync::{Arc, Mutex};

use crate::envelope;
use crate::guard::Authed;
use crate::redacted;
use crate::runs::{read, run_dto};
use crate::state::AppState;

/// Story 3.4, review R1 (AD-16, Question 2): the project's config as a run
/// would go on on it. am-app gives the server one (`agentic gate`'s check
/// 5): the hash of the snapshot the project's files give now, or why no
/// run may go on on them (an outside change, a pending config migration, a
/// config error), in words.
pub trait PinCheck: Send + Sync {
    fn current_snapshot(&self) -> Result<String, String>;
    /// The sha256 of this Mac's Accounts file as it is now, `None` when
    /// there is none (AD-15 *Key use*, AD-19). A run that pinned another is
    /// not decided on. The default (no file) refuses every pinned run.
    fn accounts_sha256(&self) -> Result<Option<String>, String> {
        Ok(None)
    }
}

/// An item as the API shows it: who resolved it in words, never the note.
pub(crate) fn item_dto(item: InboxItemRow) -> InboxItemDto {
    let resolved_by = item.resolved_by.as_ref().map(|_| {
        item.resolver()
            .map(|actor| actor.describe())
            .unwrap_or_else(|| "an unknown resolver".into())
    });
    InboxItemDto {
        id: item.id,
        kind: item.kind.as_str().to_string(),
        status: item.status,
        run_id: item.run_id,
        step_run_id: item.step_run_id,
        taint: item.taint.is_tainted(),
        title: item.title,
        // Story 4.28 (DR-299): the words a person reads, display only.
        body: item.body.words().to_string(),
        created_at: item.created_at,
        max_returns: item.max_returns,
        decision: item.decision.map(|d| d.as_str().to_string()),
        resolved_by,
        resolved_at: item.resolved_at,
        choices: item
            .choices
            .iter()
            .map(|c| c.as_str().to_string())
            .collect(),
        choice: item.choice.map(|c| c.as_str().to_string()),
        closed: item.closed.map(|c| {
            if c == am_store::CLOSED_REVIEW_REFUSED {
                "reviewRefused".to_string()
            } else {
                "runCancelled".to_string()
            }
        }),
    }
}

/// `GET /api/v1/inbox`: every open item of the open project.
pub(crate) async fn list(State(state): State<AppState>) -> Response {
    match read(&state, |r| r.open_items()).await {
        Ok(items) => {
            let items: Vec<InboxItemDto> = items.into_iter().map(item_dto).collect();
            redacted::json(StatusCode::OK, &items)
        }
        Err(refused) => refused(),
    }
}

/// `GET /api/v1/inbox/{id}`: one item, with its payload's text.
pub(crate) async fn one(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let found = read(&state, move |r| {
        let Some(item) = r.inbox_item(&id)? else {
            return Ok(None);
        };
        let payload = match &item.payload {
            Some(step_run) => r
                .steps(&item.run_id)?
                .into_iter()
                .find(|s| &s.id == step_run)
                .and_then(|s| s.output),
            None => None,
        };
        // Story 4.26: an escalated Review item's AI notes (none on any other).
        let notes = r.escalation_notes(&item.id)?;
        // Story 4.8: an Approval's held call, its payload exactly.
        let approval = r.tool_approval(&item.id)?;
        // Story 4.33a (DR-368): a Proposal item's card, or none when it
        // holds no Proposal record (refused below).
        let card = if item.kind == InboxKind::Proposal {
            match r.proposal_card(&item.id) {
                Ok(p) => {
                    let applied = r.proposal_application(&p.id)?;
                    // Round 2, L3: an item still open on a stopped run
                    // offers no apply or re-proposal.
                    let stopped = r
                        .run(&p.run_id)?
                        .is_none_or(|run| run.status == "cancelled");
                    Some(Ok((p, applied, stopped)))
                }
                Err(StoreError::Invalid(words)) => Some(Err(card_refusal(&words))),
                Err(e) => return Err(e),
            }
        } else {
            None
        };
        Ok(Some((item, payload, notes, approval, card)))
    })
    .await;
    match found {
        Ok(Some((_, _, _, _, Some(Err(refused))))) => refused(),
        Ok(Some((item, payload, notes, approval, card))) => {
            let card = card
                .and_then(Result::ok)
                .map(|(p, applied, stopped)| card_dto(p, &item, applied, stopped));
            let note = item.note.clone();
            let review_notes = notes
                .into_iter()
                .map(|n| ReviewNoteDto {
                    return_no: n.return_no,
                    attempt: n.attempt,
                    verdict: n.verdict,
                    note: n.note,
                    code: n.code,
                })
                .collect();
            redacted::json(
                StatusCode::OK,
                &InboxItemDetailDto {
                    item: item_dto(item),
                    payload,
                    note,
                    review_notes,
                    approval: approval.map(|a| ApprovalPayloadDto {
                        tool: a.tool,
                        host: a.host,
                        arguments_json: a.arguments_json,
                        size_bytes: a.size_bytes,
                        first_record: a.first_record,
                        status: a.status,
                    }),
                    proposal: card,
                },
            )
        }
        Ok(None) => envelope::not_found(),
        Err(refused) => refused(),
    }
}

/// Story 4.33a (MUST-FIX (b); AD-10): a Proposal's card: the summary and
/// the patches as untrusted text, each source with its taint. Story 4.33b:
/// what a person may do with it now, and its application.
fn card_dto(
    p: am_store::ProposalRow,
    item: &InboxItemRow,
    applied: Option<am_store::ProposalApplication>,
    run_stopped: bool,
) -> ProposalCardDto {
    let waits = item.status == "open" && item.closed.is_none();
    let decidable = waits && !run_stopped;
    let tainted = p.class == am_domain::proposal::ProposalClass::TaintedOrigin;
    let mut actions: Vec<&str> = Vec::new();
    match &applied {
        Some(a) if a.undone_by.is_none() => actions.push("undo"),
        Some(_) => {}
        None if waits && (tainted || run_stopped) => actions.push("dismiss"),
        None if decidable => actions.extend(["apply", "dismiss", "repropose"]),
        None => {}
    }
    actions.push("own_edit");
    let (applied_history_id, undone_history_id) = match applied {
        Some(a) => (Some(a.history_id), a.undone_by),
        None => (None, None),
    };
    let untrusted = |t: am_store::UntrustedText| UntrustedTextDto {
        text: t.text,
        label: t.label.unwrap_or_default(),
        untrusted: true,
    };
    ProposalCardDto {
        class: p.class.as_str().to_string(),
        privilege_widening: p.privilege_widening,
        patches: untrusted(p.patches.text()),
        summary: untrusted(p.summary),
        sources: p
            .sources
            .into_iter()
            .map(|s| ProposalSourceDto {
                kind: s.kind.as_str().to_string(),
                id: s.id,
                taint: s.taint.is_tainted(),
            })
            .collect(),
        estimate_micro: p.estimate_micro,
        snapshot_hash: p.snapshot_hash,
        predecessor_id: p.predecessor_id,
        created_at: p.created_at,
        id: p.id,
        actions: actions.into_iter().map(str::to_string).collect(),
        applied_history_id,
        undone_history_id,
    }
}

/// Story 4.33b (round 2, H1): `POST /api/v1/inbox/{id}/undo-apply` (UI
/// class): the person comes from this route's private [`owner`] (AD-15),
/// and [`crate::proposal::undo`] runs the two-call exchange.
pub(crate) async fn undo_apply(
    State(state): State<AppState>,
    Path(id): Path<String>,
    authed: Option<Extension<Authed>>,
    body: axum::body::Bytes,
) -> Response {
    crate::proposal::undo(state, id, authed, body, am_domain::Actor::from(owner())).await
}

/// Story 4.33b (PR 201 review L5): a card refusal's response: a run-less
/// Proposal in its own words, otherwise a missing record.
pub(crate) fn card_refusal(words: &str) -> fn() -> Response {
    if words.contains(am_store::PROPOSAL_NO_RUN) {
        envelope::proposal_no_run
    } else {
        envelope::proposal_record_missing
    }
}

/// Story 4.33a (AD-10, AD-15, AD-28; owner, 2026-12-15, questions 4 and
/// 8): `POST /api/v1/inbox/{id}/repropose` (UI class: the guard checked
/// the session, its CSRF value and the Origin). A person re-proposes an
/// open Proposal, pinned to the snapshot the project's config gives now
/// ([`PinCheck`]; none, or a config that cannot be used, is refused
/// `config-changed`), through the store's one Human-only command. A
/// tainted-origin Proposal is refused `proposal-tainted-origin`; a resolved
/// or closed item as a resolve is. Nothing is applied. Every refusal
/// writes nothing.
pub(crate) async fn repropose(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let lookup = id.clone();
    let found = read(&state, move |r| {
        let Some(item) = r.inbox_item(&lookup)? else {
            return Ok(None);
        };
        #[cfg(test)]
        tests::after_item_read(&lookup);
        let card = match r.proposal_card(&item.id) {
            Ok(p) => Ok(p),
            Err(StoreError::Invalid(words)) => Err(card_refusal(&words)),
            Err(e) => return Err(e),
        };
        Ok(Some((item, card)))
    })
    .await;
    let (item, card) = match found {
        Ok(Some(found)) => found,
        Ok(None) => return envelope::not_found(),
        Err(refused) => return refused(),
    };
    if let Some(closed) = &item.closed {
        return Refusal::closed(closed).response();
    }
    if item.status == "resolved" {
        return envelope::item_resolved();
    }
    if item.kind != InboxKind::Proposal {
        return envelope::decision_not_allowed(&format!(
            "A {} item is not re-proposed; only a Proposal is.",
            item.kind.title()
        ));
    }
    let card = match card {
        Ok(card) => card,
        Err(refused) => return refused(),
    };
    if card.class == am_domain::proposal::ProposalClass::TaintedOrigin {
        return envelope::proposal_tainted_origin();
    }
    let Some(pin) = state.pin_check() else {
        return envelope::config_changed(
            "This server cannot read the project's config snapshot, so a Proposal is not re-proposed (fail closed). Nothing was written.",
        );
    };
    let snapshot = match pin.current_snapshot() {
        Ok(hash) => hash,
        Err(why) => {
            return envelope::config_changed(&redacted::text(&format!(
                "The project's config cannot be used for a re-proposal: {why}. Nothing was written."
            )));
        }
    };
    let Some(writer) = state.project_writer() else {
        return envelope::no_project();
    };
    let item_id = item.id.clone();
    let done =
        tokio::task::spawn_blocking(move || writer.repropose_ids(owner(), &item_id, &snapshot))
            .await;
    match done {
        // Review L4 (PR 201): the ids were minted before the commit, so no
        // read after it can fail a committed re-proposal.
        Ok(Ok((proposal_id, item_id))) => redacted::json(
            StatusCode::OK,
            &ReproposedDto {
                proposal_id,
                item_id,
            },
        ),
        Ok(Err(StoreError::Invalid(words))) => {
            // Review L4: decided from what committed: another request won
            // the race (a resolve, a Stop), or the store refused in words.
            let lookup = id.clone();
            match read(&state, move |r| r.inbox_item(&lookup)).await {
                Ok(Some(now)) if now.closed.is_some() => {
                    Refusal::closed(now.closed.as_deref().unwrap_or_default()).response()
                }
                Ok(Some(now)) if now.status == "resolved" => envelope::item_resolved(),
                _ => envelope::decision_not_allowed(&redacted::text(&words)),
            }
        }
        Ok(Err(_)) | Err(_) => envelope::internal(),
    }
}

/// Why a resolve was refused before or by the store.
enum Refusal {
    NotFound,
    /// Story 3.11: closed by a person's stop of its run.
    RunCancelled,
    /// Story 4.30: the leftover Review item of a refused review, closed.
    ReviewRefused,
    Resolved,
    NotWaiting,
    NotAllowed(String),
    NoteRequired,
    ConfirmRequired,
    ConfigChanged(String),
    NotContinuable(String),
    Bad(String),
    ChoiceRequired(String),
    ChoiceNotOffered(String),
    NoteInvalid(String),
    /// Story 4.33b: a Proposal's apply takes its own exchange
    /// ([`crate::proposal::resolve_apply`]); none reaches here.
    ProposalApplyUnavailable,
}

impl Refusal {
    /// Story 4.8, review round 2: a pin refusal's words, for the check an
    /// approved call makes as it begins.
    fn words(&self) -> String {
        match self {
            Refusal::ConfigChanged(words) | Refusal::NotContinuable(words) => words.clone(),
            Refusal::NotFound => "the run is gone".into(),
            _ => "the run's pin no longer holds".into(),
        }
    }

    /// Why the closed value `closed` refuses a decision.
    fn closed(closed: &str) -> Refusal {
        if closed == am_store::CLOSED_REVIEW_REFUSED {
            Refusal::ReviewRefused
        } else {
            Refusal::RunCancelled
        }
    }

    fn response(self) -> Response {
        match self {
            Refusal::NotFound => envelope::not_found(),
            Refusal::RunCancelled => envelope::run_cancelled(),
            Refusal::ReviewRefused => envelope::review_refused(),
            Refusal::Resolved => envelope::item_resolved(),
            Refusal::NotWaiting => envelope::not_waiting(),
            // Story 3.27 (plan R4): words that may hold stored text are
            // redacted; the rest are compiled in.
            Refusal::NotAllowed(words) => envelope::decision_not_allowed(&redacted::text(&words)),
            Refusal::NoteRequired => envelope::note_required(),
            Refusal::ConfirmRequired => envelope::confirm_required(),
            Refusal::ConfigChanged(words) => envelope::config_changed(&redacted::text(&words)),
            Refusal::NotContinuable(words) => envelope::not_continuable(&redacted::text(&words)),
            Refusal::Bad(words) => envelope::bad_request(&redacted::text(&words)),
            Refusal::ChoiceRequired(offered) => {
                envelope::choice_required(&redacted::text(&offered))
            }
            Refusal::ChoiceNotOffered(words) => {
                envelope::choice_not_offered(&redacted::text(&words))
            }
            Refusal::NoteInvalid(words) => envelope::note_invalid(&redacted::text(&words)),
            Refusal::ProposalApplyUnavailable => envelope::proposal_apply_unavailable(),
        }
    }
}

/// The story a kind's decisions arrive with, for a kind this version does
/// not resolve (Question 3).
fn later_story(kind: InboxKind) -> Option<&'static str> {
    match kind {
        // Story 3.21 (owner Q8): a Draft is dismissed, as a Failure is;
        // story 4.3: a Budget ask has its own path ([`resolve_budget`]);
        // story 4.8: an Approval too (`crate::approval`); story 4.10: a
        // Proposal is dismissed, and its apply is refused in `check`.
        InboxKind::Proposal
        | InboxKind::Approval
        | InboxKind::Review
        | InboxKind::Question
        | InboxKind::Failure
        | InboxKind::Draft
        | InboxKind::BudgetAsk => None,
    }
}

/// The checks the API makes before it writes, from one committed state (the
/// caller's read transaction, with the item it read there): the item
/// exists and is open, the decision fits its kind, a return or answer has
/// its text, a tainted approve has the id typed back, and the step waits.
fn check(
    reader: &Reader,
    item: &InboxItemRow,
    body: &ResolveBody,
) -> Result<(Decision, Option<QuestionChoice>), Refusal> {
    // Story 3.11 (D13): a closed item is never decided.
    if let Some(closed) = &item.closed {
        return Err(Refusal::closed(closed));
    }
    if item.status == "resolved" {
        return Err(Refusal::Resolved);
    }
    // Story 3.10 (decision 1, D11): a Question that offers choices is answered with
    // one of them; its note is optional.
    if !item.choices.is_empty() {
        return check_choice(reader, item, body);
    }
    if body.choice.is_some() {
        return Err(Refusal::Bad(format!(
            "A {} item offers no choice, so `choice` is not sent.",
            item.kind.title()
        )));
    }
    let Some(decision) = Decision::parse(&body.decision) else {
        return Err(Refusal::Bad(
            "`decision` is one of approve, return, reject, answer, dismiss, leave_stopped, raise_once, approve_once, deny, apply or repropose.".into(),
        ));
    };
    // Story 4.30: `dismiss` closes the Review item a refused review left
    // behind, deciding nothing; the store checks it again.
    if item.kind == InboxKind::Review
        && decision == Decision::Dismiss
        && reader.review_refused_leftover(&item.id).unwrap_or(false)
    {
        return match body.note {
            None => Ok((decision, None)),
            Some(_) => Err(Refusal::Bad(
                "Closing this Review item carries no note. Nothing was written.".into(),
            )),
        };
    }
    // Story 4.33b: a Proposal's apply takes its own two-call exchange
    // (`resolve` sends it there first); none is a plain resolve.
    if item.kind == InboxKind::Proposal && decision == Decision::Apply {
        return Err(Refusal::ProposalApplyUnavailable);
    }
    // Story 4.33a: a re-proposal has its own route, never a plain resolve.
    if decision == Decision::Repropose {
        return Err(Refusal::NotAllowed(
            "A re-proposal makes a new Proposal, so it is not a plain resolve: POST /api/v1/inbox/{id}/repropose. Nothing was written.".into(),
        ));
    }
    if let Some(story) = later_story(item.kind) {
        return Err(Refusal::NotAllowed(format!(
            "A {} item is resolved from story {story} on, not in this version.",
            item.kind.title()
        )));
    }
    if !Decision::allowed_for(item.kind).contains(&decision) {
        let names: Vec<&str> = Decision::allowed_for(item.kind)
            .iter()
            .map(|d| d.as_str())
            .collect();
        return Err(Refusal::NotAllowed(format!(
            "A {} item takes {}, not `{}`.",
            item.kind.title(),
            names.join(", "),
            decision.as_str()
        )));
    }
    match (decision.takes_note(), body.note.as_deref()) {
        (true, None) => return Err(Refusal::NoteRequired),
        (true, Some(note)) if note.trim().is_empty() => return Err(Refusal::NoteRequired),
        (false, Some(_)) => {
            return Err(Refusal::Bad(format!(
                "A decision `{}` carries no note.",
                decision.as_str()
            )));
        }
        _ => {}
    }
    // Story 4.29 (DR-315; AD-42 *Approving a held version in the UI*, AD-29
    // *UI reads*): the UI never reads a held version until story 6.7, and an
    // approve makes current only what was shown, so only `agentic gate`
    // approves one for now. Ahead of the confirm and waiting checks, so its
    // words win over theirs.
    if item.kind == InboxKind::Review
        && decision == Decision::Approve
        && holds_a_version(reader, item)
    {
        return Err(Refusal::NotAllowed(format!(
            "This Review item holds a document version awaiting review, which this app does not show yet, and an approve makes current only the version you were shown (AD-42), so approve in the terminal for now: `agentic gate {}`, which can also return or reject it. Nothing was written.",
            item.id
        )));
    }
    // Owner condition 2: the API is no way around the typed id.
    if item.kind == InboxKind::Review
        && decision == Decision::Approve
        && item.taint.is_tainted()
        && body.confirm_item_id.as_deref() != Some(item.id.as_str())
    {
        return Err(Refusal::ConfirmRequired);
    }
    if matches!(item.kind, InboxKind::Review | InboxKind::Question) {
        let waiting = reader
            .steps(&item.run_id)
            .map_err(|_| Refusal::NotWaiting)?
            .into_iter()
            .any(|s| {
                Some(s.id.as_str()) == item.step_run_id.as_deref()
                    && s.status == StepStatus::WaitingHuman.as_str()
            });
        if !waiting {
            return Err(Refusal::NotWaiting);
        }
    }
    Ok((decision, None))
}

/// Story 4.29: whether a Review item holds a document version: its hand-off
/// delivery is held with a document payload, or the step run it names (or
/// its payload) has a version `awaiting_review`. Ids and states only, never
/// a version's text (AD-29). A read that fails counts as holding one (fail
/// closed: the approve is refused, in the held words, though no version was
/// established).
fn holds_a_version(reader: &Reader, item: &InboxItemRow) -> bool {
    let held_delivery = match reader.deliveries_of_run(&item.run_id) {
        Ok(ds) => ds.into_iter().any(|d| {
            Some(d.from_step_run.as_str()) == item.step_run_id.as_deref()
                && d.review.as_deref() == Some("held")
                && (d.payload_document.is_some() || d.payload_document_version.is_some())
        }),
        Err(_) => return true,
    };
    if held_delivery {
        return true;
    }
    item.step_run_id
        .iter()
        .chain(item.payload.as_ref())
        .any(|step_run| match reader.document_version_of(step_run) {
            Ok(v) => v.is_some_and(|v| v.review == "awaiting_review"),
            Err(_) => true,
        })
}

/// Story 3.10 (decision 1, D11): the checks on an answer to a Question that offers
/// choices: `answer`, a `choice` it offers, and the step waits. The note is
/// checked by the store's command (ticket 4's rules).
fn check_choice(
    reader: &Reader,
    item: &InboxItemRow,
    body: &ResolveBody,
) -> Result<(Decision, Option<QuestionChoice>), Refusal> {
    let offered: Vec<&str> = item.choices.iter().map(|c| c.as_str()).collect();
    if Decision::parse(&body.decision) != Some(Decision::Answer) {
        return Err(Refusal::NotAllowed(format!(
            "A Question takes answer, not `{}`.",
            body.decision
        )));
    }
    let Some(choice) = body.choice.as_deref() else {
        return Err(Refusal::ChoiceRequired(offered.join(", ")));
    };
    let Some(choice) = QuestionChoice::parse(choice).filter(|c| item.choices.contains(c)) else {
        return Err(Refusal::ChoiceNotOffered(format!(
            "This Question offers {}, so that choice is not one of them.",
            offered.join(", ")
        )));
    };
    let waiting = reader
        .steps(&item.run_id)
        .map_err(|_| Refusal::NotWaiting)?
        .into_iter()
        .any(|s| {
            Some(s.id.as_str()) == item.step_run_id.as_deref()
                && s.status == StepStatus::WaitingHuman.as_str()
        });
    if !waiting {
        return Err(Refusal::NotWaiting);
    }
    Ok((Decision::Answer, Some(choice)))
}

/// R1 and R2, for an approve or a return of a Review, before anything is
/// written: the project's config is still the snapshot the run pinned, and
/// the run could go on.
fn ready_to_go_on(
    reader: &Reader,
    item: &InboxItemRow,
    pin: Option<&dyn PinCheck>,
) -> Result<Result<(), Refusal>, StoreError> {
    let Some(run) = reader.run(&item.run_id)? else {
        return Ok(Err(Refusal::NotFound));
    };
    if let Err(refusal) = still_pinned(reader, &run, pin)? {
        return Ok(Err(refusal));
    }
    match am_engine::run::ready_to_go_on(reader, &item.run_id) {
        Ok(_) => Ok(Ok(())),
        Err(am_engine::run::RunError::NotContinuable(words)) => Ok(Err(Refusal::NotContinuable(
            format!("Run {}: {words}.", run.id),
        ))),
        Err(am_engine::run::RunError::Store(e)) => Err(e),
        Err(e) => Err(StoreError::Invalid(e.to_string())),
    }
}

/// Review R1 and story 4.25: the project's config and this Mac's Accounts
/// file are still the ones `run` pinned (none fails closed). Story 4.8
/// review round 1: Approve once checks it too.
fn still_pinned(
    reader: &Reader,
    run: &am_store::RunRow,
    pin: Option<&dyn PinCheck>,
) -> Result<Result<(), Refusal>, StoreError> {
    let pinned = run.config_hash.as_deref().unwrap_or("no snapshot");
    let Some(pin) = pin else {
        return Ok(Err(Refusal::ConfigChanged(
            "This server cannot check the project's config against the snapshot the run pinned, so approve and return are refused (fail closed). Nothing was written.".into(),
        )));
    };
    match pin.current_snapshot() {
        Err(why) => {
            return Ok(Err(Refusal::ConfigChanged(format!(
                "The project's config cannot be used to go on with run {}: {why}. Nothing was written.",
                run.id
            ))));
        }
        Ok(now) if Some(now.as_str()) != run.config_hash.as_deref() => {
            return Ok(Err(Refusal::ConfigChanged(format!(
                "The project's config is not the snapshot run {} pinned: the run pinned {pinned}, and the project's files now give {now}. A run goes on only on the config it started with (AD-16). Nothing was written.",
                run.id
            ))));
        }
        Ok(_) => {}
    }
    // Story 4.25: and the Accounts file the run pinned, as `agentic gate`
    // checks; a run with no pin and no destinations has none to compare.
    if run.accounts_sha256.is_some() || !reader.run_destinations(&run.id)?.is_empty() {
        match pin.accounts_sha256() {
            Ok(now) if now == run.accounts_sha256 => {}
            Ok(now) => {
                return Ok(Err(Refusal::ConfigChanged(format!(
                    "This Mac's Accounts file is not the one run {} pinned: the run pinned {}, and the file now gives {}. A run goes on only to the Accounts it started with (AD-15). Nothing was written. Put the Accounts back as they were, or `agentic stop` cancels the run.",
                    run.id,
                    run.accounts_sha256.as_deref().unwrap_or("none"),
                    now.as_deref().unwrap_or("no file")
                ))));
            }
            Err(why) => {
                return Ok(Err(Refusal::ConfigChanged(format!(
                    "This Mac's Accounts file cannot be checked against the one run {} pinned: {why}. Nothing was written.",
                    run.id
                ))));
            }
        }
    }
    Ok(Ok(()))
}

/// `POST /api/v1/inbox/{id}/resolve`: the guard has checked the session,
/// its CSRF value and the Origin (UI class).
pub(crate) async fn resolve(
    State(state): State<AppState>,
    Path(id): Path<String>,
    authed: Option<Extension<Authed>>,
    body: Bytes,
) -> Response {
    let Ok(body) = serde_json::from_slice::<ResolveBody>(&body) else {
        // Story 4.3: a confirm token presented in a body that does not
        // parse is consumed all the same.
        crate::guard::burn_in(&state, &body);
        return envelope::bad_request(
            "The body must be JSON {\"decision\": \"<decision>\", \"note\": \"<text>\"?, \"confirmItemId\": \"<id>\"?}.",
        );
    };
    // Story 4.33b: a Proposal's apply takes its own two-call exchange,
    // ahead of every other path (its second call carries `confirmToken`).
    if body.decision == Decision::Apply.as_str() {
        let sid = match authed.as_deref() {
            Some(Authed::Session { sid, .. }) => Some(sid.clone()),
            _ => None,
        };
        return crate::proposal::resolve_apply(
            state,
            id,
            body,
            sid,
            am_domain::Actor::from(owner()),
        )
        .await;
    }
    // Story 4.8: an Approval's decisions take their own path.
    if is_approval_decision(&body) {
        let sid = match authed.as_deref() {
            Some(Authed::Session { sid, .. }) => Some(sid.clone()),
            _ => None,
        };
        return resolve_approval(state, id, body, sid).await;
    }
    // Story 4.3: a Budget ask's answers and anything carrying Raise once's
    // fields take their own path.
    let budget = matches!(body.decision.as_str(), "leave_stopped" | "raise_once")
        || body.raise_to_micro.is_some()
        || body.retyped_raise_to_micro.is_some()
        || body.confirm_token.is_some();
    if budget {
        let sid = match authed.as_deref() {
            Some(Authed::Session { sid, .. }) => Some(sid.clone()),
            _ => None,
        };
        return resolve_budget(state, id, body, sid).await;
    }
    let (Some(db), Some(writer)) = (state.project_db(), state.project_writer()) else {
        return envelope::no_project();
    };
    let pin = state.pin_check();
    // S6: once the decision is recorded, what the API answers if anything
    // after it fails (a read-back error, a missing row, a panic in the
    // task): 200, the item as read before with its new status, the run as
    // read before, `applied: false`.
    let recorded: Arc<Mutex<Option<ResolutionDto>>> = Arc::new(Mutex::new(None));
    let after_commit = recorded.clone();
    let done = tokio::task::spawn_blocking(
        move || -> Result<Result<ResolutionDto, Refusal>, StoreError> {
            let reader = Reader::open(&db)?;
            // Owner (2026-11-25): the item and the step status are read in
            // one transaction, not re-read, so the checks see one committed
            // state; it ends before the write, so a refused write reads back
            // what committed since.
            let prechecked = reader.snapshot(|reader| {
                let Some(item) = reader.inbox_item(&id)? else {
                    return Ok(Err(Refusal::NotFound));
                };
                #[cfg(test)]
                tests::after_item_read(&id);
                let Some(run_before) = reader.run(&item.run_id)? else {
                    return Ok(Err(Refusal::NotFound));
                };
                let (decision, choice) = match check(reader, &item, &body) {
                    Ok(checked) => checked,
                    Err(refusal) => return Ok(Err(refusal)),
                };
                // Story 3.10: Use fallback goes on with the run, so it is
                // checked as an approve is; story 3.14 (D8, owner Q1): so do
                // a fan-in's Continue and Retry.
                let goes_on = (item.kind == InboxKind::Review
                    && matches!(decision, Decision::Approve | Decision::Return))
                    || matches!(
                        choice,
                        Some(
                            QuestionChoice::UseFallback
                                | QuestionChoice::ContinueWithFinished
                                | QuestionChoice::RetryBranches
                        )
                    );
                if goes_on && let Err(refusal) = ready_to_go_on(reader, &item, pin.as_deref())? {
                    return Ok(Err(refusal));
                }
                Ok(Ok((item, run_before, decision, choice)))
            })?;
            let (item, run_before, decision, choice) = match prechecked {
                Ok(prechecked) => prechecked,
                Err(refusal) => return Ok(Err(refusal)),
            };
            // The one Human-only command (AD-15): the person is the owner as
            // Reviewer, whatever the request says.
            let recorded = match choice {
                // Story 3.10: the one Human-only answer command.
                Some(choice) => writer.answer_question(
                    HumanActor::new("owner", REVIEWER_HAT),
                    &id,
                    choice,
                    body.note.clone(),
                ),
                None => writer.resolve_inbox_item(
                    HumanActor::new("owner", REVIEWER_HAT),
                    &id,
                    decision,
                    body.note.clone(),
                ),
            };
            if let Err(e) = recorded {
                // Decided from what committed: another resolve won, or the
                // store refused the note in its own words.
                let now = reader.inbox_item(&id)?;
                return match (now, e) {
                    (Some(now), _) if now.closed.is_some() => Ok(Err(Refusal::closed(
                        now.closed.as_deref().unwrap_or_default(),
                    ))),
                    (Some(now), _) if now.status == "resolved" => Ok(Err(Refusal::Resolved)),
                    (_, StoreError::Invalid(words)) if choice.is_some() => {
                        Ok(Err(Refusal::NoteInvalid(words)))
                    }
                    (_, StoreError::Invalid(words)) => Ok(Err(Refusal::Bad(words))),
                    (_, e) => Err(e),
                };
            }
            // Recorded: from here the answer is 200 whatever fails (S6).
            // Story 4.30: a `dismiss` of a Review item only closes it; it
            // is not decided, and there is nothing to apply.
            let closes = item.kind == InboxKind::Review && decision == Decision::Dismiss;
            let mut fallback = item_dto(item.clone());
            if closes {
                fallback.closed = Some("reviewRefused".into());
            } else {
                fallback.status = "resolved".into();
                fallback.decision = Some(decision.as_str().to_string());
                fallback.choice = choice.map(|c| c.as_str().to_string());
                fallback.resolved_by = Some("You (Reviewer)".into());
            }
            *after_commit
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(ResolutionDto {
                item: fallback,
                run: run_dto(run_before),
                applied: closes,
            });
            // The engine applies the decision as System(engine); the server
            // runs no model step (Question 1). The decision is recorded
            // whatever the apply does: a failed apply is `applied: false`
            // (R2), and the run waits for `agentic resume` (story 3.9).
            let mut applied = true;
            if ((item.kind == InboxKind::Review && !closes) || choice.is_some())
                && let Err(e) = am_engine::gate::apply_resolution(&writer, &reader, &id)
            {
                tracing::warn!(error = %e, "a recorded decision could not be applied");
                applied = false;
            }
            let item = reader
                .inbox_item(&id)?
                .ok_or_else(|| StoreError::Invalid(format!("Inbox item {id} is gone")))?;
            let run = reader
                .run(&item.run_id)?
                .ok_or_else(|| StoreError::Invalid(format!("run {} is gone", item.run_id)))?;
            Ok(Ok(ResolutionDto {
                item: item_dto(item),
                run: run_dto(run),
                applied,
            }))
        },
    )
    .await;
    let unapplied = || {
        recorded
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
    };
    match done {
        Ok(Ok(Ok(resolution))) => redacted::json(StatusCode::OK, &resolution),
        Ok(Ok(Err(refusal))) => refusal.response(),
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "an Inbox resolve could not be completed");
            match unapplied() {
                Some(resolution) => redacted::json(StatusCode::OK, &resolution),
                None => envelope::internal(),
            }
        }
        Err(_) => match unapplied() {
            Some(resolution) => redacted::json(StatusCode::OK, &resolution),
            None => envelope::internal(),
        },
    }
}

/// Story 4.3: what a Budget ask's answer comes to, off the async threads.
enum Answered {
    Done(Box<ResolutionDto>),
    /// The raise checked out: issue its confirm token, with these words on
    /// how far it reaches (owner answer Q3).
    Issue(String),
    Refused(Refusal),
}

/// The owner as the person who answers a Budget ask.
fn owner() -> HumanActor {
    HumanActor::new("owner", "Owner")
}

/// Story 4.3: `leave_stopped` and `raise_once` on a Budget ask (see the
/// module notes). `sid` is the asking UI session (the guard let only a
/// session through this UI-class route).
async fn resolve_budget(
    state: AppState,
    id: String,
    body: ResolveBody,
    sid: Option<String>,
) -> Response {
    let (Some(db), Some(writer)) = (state.project_db(), state.project_writer()) else {
        if let Some(t) = &body.confirm_token {
            state.confirm().burn(t);
        }
        return envelope::no_project();
    };
    let raise = body.decision == "raise_once";
    if !raise {
        if let Some(t) = &body.confirm_token {
            state.confirm().burn(t);
        }
        if body.decision != "leave_stopped"
            || body.raise_to_micro.is_some()
            || body.retyped_raise_to_micro.is_some()
            || body.confirm_token.is_some()
        {
            return envelope::bad_request(
                "`raiseToMicro`, `retypedRaiseToMicro` and `confirmToken` go only with the decision `raise_once`. Nothing was written.",
            );
        }
    }
    if body.note.is_some() || body.choice.is_some() || body.confirm_item_id.is_some() {
        if let Some(t) = &body.confirm_token {
            state.confirm().burn(t);
        }
        return envelope::bad_request(
            "A Budget ask's answer carries no note, choice or confirmItemId. Nothing was written.",
        );
    }
    let Some(sid) = sid else {
        if let Some(t) = &body.confirm_token {
            state.confirm().burn(t);
        }
        return envelope::session_required();
    };
    let amount = body.raise_to_micro;
    // Story 4.31 (DR-327): the amount typed a second time; the writer
    // refuses a raise without it or with another amount.
    let retyped = body.retyped_raise_to_micro;
    if raise && let Some(token) = &body.confirm_token {
        let Some(amount) = amount else {
            state.confirm().burn(token);
            return envelope::bad_request(
                "Raise once needs `raiseToMicro`, the cap it raises to, in micro-units of the company currency. Nothing was written.",
            );
        };
        let now = state.now();
        let req = crate::confirm::Request {
            sid: &sid,
            item_id: &id,
            decision: "raise_once",
            amount,
        };
        if !state.confirm().take(token, &req, now) {
            return envelope::confirm_token_invalid();
        }
    }
    let confirmed = body.confirm_token.is_some();
    let item_id = id.clone();
    // S6: once the decision is recorded, a failed read-back answers 200
    // with the item as read before (its new status and decision), the run
    // as read before, `applied: false`.
    let recorded: Arc<Mutex<Option<ResolutionDto>>> = Arc::new(Mutex::new(None));
    let after_commit = recorded.clone();
    let done = tokio::task::spawn_blocking(move || -> Result<Answered, StoreError> {
        let reader = Reader::open(&db)?;
        let Some(item) = reader.inbox_item(&id)? else {
            return Ok(Answered::Refused(Refusal::NotFound));
        };
        if item.closed.is_some() {
            return Ok(Answered::Refused(Refusal::RunCancelled));
        }
        if item.status == "resolved" {
            return Ok(Answered::Refused(Refusal::Resolved));
        }
        if item.kind != InboxKind::BudgetAsk {
            let names: Vec<&str> = Decision::allowed_for(item.kind)
                .iter()
                .map(|d| d.as_str())
                .collect();
            return Ok(Answered::Refused(Refusal::NotAllowed(format!(
                "A {} item takes {}, not `{}`.",
                item.kind.title(),
                if names.is_empty() { "no decision in this version".to_string() } else { names.join(", ") },
                body.decision
            ))));
        }
        let run_before = reader.run(&item.run_id)?;
        let item_before = item.clone();
        let recorded = if !raise {
            writer.leave_stopped(owner(), &id)
        } else {
            let Some(amount) = amount else {
                return Ok(Answered::Refused(Refusal::Bad(
                    "Raise once needs `raiseToMicro`, the cap it raises to, in micro-units of the company currency. Nothing was written.".into(),
                )));
            };
            if !confirmed {
                return Ok(match reader.check_raise_once(&id, amount, retyped) {
                    Ok(()) => Answered::Issue(
                        reader
                            .budget_breaches(&item.run_id)?
                            .into_iter()
                            .find(|b| b.item_id == item.id)
                            .map(|b| am_store::raise_once_reach(&b))
                            .ok_or_else(|| {
                                StoreError::Invalid(format!("Inbox item {id} records no breach"))
                            })?,
                    ),
                    Err(StoreError::Invalid(words)) => Answered::Refused(Refusal::Bad(words)),
                    Err(e) => return Err(e),
                });
            }
            writer.raise_once(owner(), &id, amount, retyped)
        };
        if let Err(e) = recorded {
            let now = reader.inbox_item(&id)?;
            return match (now, e) {
                (Some(now), _) if now.closed.is_some() => {
                    Ok(Answered::Refused(Refusal::RunCancelled))
                }
                (Some(now), _) if now.status == "resolved" => {
                    Ok(Answered::Refused(Refusal::Resolved))
                }
                (_, StoreError::Invalid(words)) => Ok(Answered::Refused(Refusal::Bad(words))),
                (_, e) => Err(e),
            };
        }
        if let Some(run_before) = run_before {
            let mut fallback = item_dto(item_before);
            fallback.status = "resolved".into();
            fallback.decision = Some(if raise { "raise_once" } else { "leave_stopped" }.into());
            fallback.resolved_by = Some("You (Owner)".into());
            *after_commit
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(ResolutionDto {
                item: fallback,
                run: run_dto(run_before),
                applied: false,
            });
        }
        let item = reader
            .inbox_item(&id)?
            .ok_or_else(|| StoreError::Invalid(format!("Inbox item {id} is gone")))?;
        let run = reader
            .run(&item.run_id)?
            .ok_or_else(|| StoreError::Invalid(format!("run {} is gone", item.run_id)))?;
        Ok(Answered::Done(Box::new(ResolutionDto {
            item: item_dto(item),
            run: run_dto(run),
            applied: true,
        })))
    })
    .await;
    match done {
        Ok(Ok(Answered::Done(resolution))) => redacted::json(StatusCode::OK, &*resolution),
        Ok(Ok(Answered::Refused(refusal))) => refusal.response(),
        Ok(Ok(Answered::Issue(words))) => {
            let Some(amount) = amount else {
                return envelope::internal();
            };
            let req = crate::confirm::Request {
                sid: &sid,
                item_id: &item_id,
                decision: "raise_once",
                amount,
            };
            let now = state.now();
            match state.confirm().issue(&req, now) {
                Some(mut issued) => {
                    issued.words = words;
                    redacted::json(StatusCode::ACCEPTED, &issued)
                }
                None => envelope::websocket_required(),
            }
        }
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "a Budget ask's answer could not be completed");
            budget_unapplied(&recorded)
        }
        Err(_) => budget_unapplied(&recorded),
    }
}

/// S6 for a Budget ask: the recorded answer's fallback (200, `applied:
/// false`), or 500 when nothing was recorded.
fn budget_unapplied(recorded: &Mutex<Option<ResolutionDto>>) -> Response {
    match recorded
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take()
    {
        Some(resolution) => redacted::json(StatusCode::OK, &resolution),
        None => envelope::internal(),
    }
}

/// The words of a stop that could not be saved (story 12.32's hold), for an
/// approval or an approved call it refuses.
const UNSAVED_STOP_HOLDS: &str = "Stop everything is in force now, but it could not be saved, so it will not hold after a restart. Until `agentic serve` is restarted, no external-effect call is approved or run.";

/// The refusal of an approval while Stop everything holds, if it does: after
/// a saved stop until its release, after one that could not be saved until
/// the server restarts (story 12.40).
fn stop_holds(reader: &Reader, unsaved: &UnsavedStop) -> Result<Option<Response>, StoreError> {
    let (message, fix) = match (reader.global_stop()?.is_some(), unsaved.holds()) {
        (false, false) => return Ok(None),
        (true, false) => (
            "Stop everything holds, so no external-effect call is approved or run until it is released. Nothing was written.".to_string(),
            "Release Stop everything in the app, then approve the call again.",
        ),
        (false, true) => (
            format!("{UNSAVED_STOP_HOLDS} Nothing was written."),
            "Restart `agentic serve`, then approve the call again.",
        ),
        (true, true) => (
            format!(
                "Stop everything holds, so no external-effect call is approved or run until it is released.{} Nothing was written.",
                crate::stop::earlier(unsaved)
            ),
            "Release Stop everything in the app and restart `agentic serve`, then approve the call again.",
        ),
    };
    Ok(Some(envelope::error(
        StatusCode::CONFLICT,
        "stop-holds",
        &message,
        Some(fix),
    )))
}

/// Story 4.8: what an Approval decision's blocking part comes to.
enum ApprovalChecked {
    /// The item may be approved: issue a token with these words.
    Issue(String),
    /// Recorded (Deny, or Approve once).
    Recorded,
    Refused(Response),
}

/// Story 4.8: whether the body is an Approval's decision.
fn is_approval_decision(body: &ResolveBody) -> bool {
    matches!(body.decision.as_str(), "approve_once" | "deny")
}

/// Story 4.8 (AD-8, AD-15, AD-20, AD-28; RULE-10): `approve_once` or
/// `deny` on the Approval item `id` (see `crate::approval`); `sid` is the asking UI
/// session (the guard lets only a session through this route).
async fn resolve_approval(
    state: AppState,
    id: String,
    body: ResolveBody,
    sid: Option<String>,
) -> Response {
    let burn = |state: &AppState, body: &ResolveBody| {
        if let Some(t) = &body.confirm_token {
            state.confirm().burn(t);
        }
    };
    let (Some(db), Some(writer)) = (state.project_db(), state.project_writer()) else {
        burn(&state, &body);
        return envelope::no_project();
    };
    let approve = body.decision == "approve_once";
    if body.note.is_some()
        || body.choice.is_some()
        || body.confirm_item_id.is_some()
        || body.raise_to_micro.is_some()
        || body.retyped_raise_to_micro.is_some()
        || (!approve && body.confirm_token.is_some())
    {
        burn(&state, &body);
        return envelope::bad_request(
            "An Approval's decision carries no note, choice, confirmItemId or amount, and only `approve_once` carries `confirmToken`. Nothing was written.",
        );
    }
    let Some(sid) = sid else {
        burn(&state, &body);
        return envelope::session_required();
    };
    let req = crate::confirm::Request {
        sid: &sid,
        item_id: &id,
        decision: "approve_once",
        amount: 0,
    };
    let confirmed = match (&body.confirm_token, approve) {
        (Some(token), true) => {
            if !state.confirm().take(token, &req, state.now()) {
                return envelope::confirm_token_invalid();
            }
            true
        }
        _ => false,
    };
    let blocking = {
        let (db, writer, id) = (db.clone(), writer.clone(), id.clone());
        let (tools, pin) = (state.approval_tools(), state.pin_check());
        let unsaved = state.unsaved_stop();
        tokio::task::spawn_blocking(move || -> Result<ApprovalChecked, StoreError> {
            let reader = Reader::open(&db)?;
            let Some(item) = reader.inbox_item(&id)? else {
                return Ok(ApprovalChecked::Refused(envelope::not_found()));
            };
            if item.closed.is_some() {
                return Ok(ApprovalChecked::Refused(envelope::run_cancelled()));
            }
            if item.status == "resolved" {
                return Ok(ApprovalChecked::Refused(envelope::item_resolved()));
            }
            if item.kind != InboxKind::Approval {
                let names: Vec<&str> = Decision::allowed_for(item.kind)
                    .iter()
                    .map(|d| d.as_str())
                    .collect();
                return Ok(ApprovalChecked::Refused(envelope::decision_not_allowed(
                    &redacted::text(&format!(
                        "A {} item takes {}, not `{}`.",
                        item.kind.title(),
                        if names.is_empty() {
                            "no decision in this version".to_string()
                        } else {
                            names.join(", ")
                        },
                        if approve { "approve_once" } else { "deny" }
                    )),
                )));
            }
            let Some(held) = reader.tool_approval(&id)? else {
                return Ok(ApprovalChecked::Refused(envelope::bad_request(
                    "This Approval holds no call. Nothing was written.",
                )));
            };
            if approve && let Some(refusal) = stop_holds(&reader, &unsaved)? {
                return Ok(ApprovalChecked::Refused(refusal));
            }
            // Review round 1 (M2, L1; AD-11, AD-16): Approve once only for a
            // call this server runs exactly as it was held and shown, on the
            // config and Accounts the run pinned (the grants and limits it
            // was admitted under). Checked at both calls: before the token
            // is issued, and again before the person's approval is recorded.
            // Round 2: `run_approved` checks the pin a third time as the call
            // begins, and returns the call unrun if it no longer holds.
            if approve {
                if let Err(why) = am_engine::approval::check_runnable(&tools, &held) {
                    return Ok(ApprovalChecked::Refused(envelope::decision_not_allowed(
                        &redacted::text(&format!(
                            "This call cannot be approved: {why}. Deny it. Nothing was written."
                        )),
                    )));
                }
                let Some(run) = reader.run(&item.run_id)? else {
                    return Ok(ApprovalChecked::Refused(envelope::not_found()));
                };
                if let Err(refusal) = still_pinned(&reader, &run, pin.as_deref())? {
                    return Ok(ApprovalChecked::Refused(refusal.response()));
                }
            }
            // AD-17 vs. the exact payload: the app never shows a value shaped
            // like a secret, so arguments holding one were not shown exactly,
            // and what was not shown is never approved.
            if approve && redacted::text(&held.arguments_json) != held.arguments_json {
                return Ok(ApprovalChecked::Refused(envelope::decision_not_allowed(
                    "This call's arguments hold a value shaped like a secret, which the app never shows, so they cannot be shown exactly and the call is not approved. Deny it. Nothing was written.",
                )));
            }
            if approve && !confirmed {
                return Ok(ApprovalChecked::Issue(format!(
                    "Approve once runs {} on {} once, with exactly the {} bytes of arguments shown.",
                    held.tool,
                    held.host.as_deref().unwrap_or("a host it does not name"),
                    held.size_bytes
                )));
            }
            let recorded = if approve {
                writer.approve_once(owner(), &id)
            } else {
                writer.resolve_inbox_item(owner(), &id, Decision::Deny, None)
            };
            match recorded {
                Ok(()) => Ok(ApprovalChecked::Recorded),
                Err(e) => {
                    let now = reader.inbox_item(&id)?;
                    let stopped = if approve {
                        stop_holds(&reader, &unsaved)?
                    } else {
                        None
                    };
                    Ok(ApprovalChecked::Refused(match (now, stopped, e) {
                        (Some(now), _, _) if now.closed.is_some() => envelope::run_cancelled(),
                        (Some(now), _, _) if now.status == "resolved" => envelope::item_resolved(),
                        (_, Some(refusal), _) => refusal,
                        (_, _, StoreError::Invalid(words)) => {
                            envelope::bad_request(&redacted::text(&words))
                        }
                        (_, _, e) => return Err(e),
                    }))
                }
            }
        })
    };
    let checked = match blocking.await {
        Ok(Ok(c)) => c,
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "an Approval's decision could not be completed");
            return envelope::internal();
        }
        Err(_) => return envelope::internal(),
    };
    match checked {
        ApprovalChecked::Refused(r) => r,
        ApprovalChecked::Issue(words) => match state.confirm().issue(&req, state.now()) {
            Some(mut issued) => {
                issued.words = words;
                redacted::json(StatusCode::ACCEPTED, &issued)
            }
            None => envelope::websocket_required(),
        },
        ApprovalChecked::Recorded => {
            // Approve once: the stored arguments run once, in a task of
            // their own (review round 2): it owns the call's finish or
            // return and its entry in the running calls, so a client that
            // leaves never drops the call, and Stop everything still reaches
            // it. The handler waits for it; the run goes on with `agentic
            // resume`.
            let mut applied = true;
            if approve {
                let running = Arc::new(crate::approval::Running::default());
                state.approvals_running().push(running.clone());
                let pin = state.pin_check();
                let pin_db = db.clone();
                let unsaved = state.unsaved_stop();
                let tools = state.approval_tools().with_run_check(Arc::new(
                    move |run: &am_store::RunRow| {
                        let reader = Reader::open(&pin_db).map_err(|e| e.to_string())?;
                        match still_pinned(&reader, run, pin.as_deref()) {
                            // Story 12.40: the store refuses to begin the call
                            // after a saved stop; one that could not be saved
                            // is asked here. The app's Stop all holds before
                            // it cancels the running calls, and this one is
                            // among them, so it meets the hold or the cancel.
                            // An `agentic stop` the server takes holds too,
                            // but cancels only the driver's runs: a call past
                            // this check runs on (to close before the first
                            // external-effect tool: story 9.6, DR-588).
                            Ok(Ok(())) if unsaved.holds() => Err(UNSAVED_STOP_HOLDS.into()),
                            Ok(Ok(())) => Ok(()),
                            Ok(Err(refusal)) => Err(refusal.words()),
                            Err(e) => Err(e.to_string()),
                        }
                    },
                ));
                let task = {
                    let (state, writer, db, id) =
                        (state.clone(), writer.clone(), db.clone(), id.clone());
                    tokio::spawn(async move {
                        let ran = am_engine::approval::run_approved(
                            &writer,
                            &db,
                            &tools,
                            &id,
                            Arc::new(crate::approval::Signal(running.clone())),
                        )
                        .await;
                        state
                            .approvals_running()
                            .retain(|r| !Arc::ptr_eq(r, &running));
                        if let Err(e) = &ran {
                            tracing::warn!(error = %e, "an approved call did not run");
                        }
                        ran.is_ok()
                    })
                };
                applied = task.await.unwrap_or(false);
            }
            let read = tokio::task::spawn_blocking(move || -> Result<ResolutionDto, StoreError> {
                let reader = Reader::open(&db)?;
                let item = reader
                    .inbox_item(&id)?
                    .ok_or_else(|| StoreError::Invalid(format!("Inbox item {id} is gone")))?;
                let run = reader
                    .run(&item.run_id)?
                    .ok_or_else(|| StoreError::Invalid(format!("run {} is gone", item.run_id)))?;
                Ok(ResolutionDto {
                    item: item_dto(item),
                    run: run_dto(run),
                    applied,
                })
            })
            .await;
            match read {
                Ok(Ok(resolution)) => redacted::json(StatusCode::OK, &resolution),
                _ => envelope::internal(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    //! Post-merge fix of story 3.4 (owner, 2026-11-25): the second-resolve
    //! race. `resolve` read the item, then the step's status in a separate
    //! read; a first resolve that committed between the two made a second
    //! request answer 409 `not-waiting` instead of `item-resolved`. The
    //! owner's fix: the item and the step status are read in one
    //! transaction, not re-read.
    //!
    //! The seam these tests need, test-only (the fix adds it): `resolve`'s
    //! blocking work calls [`after_item_read`] with the item's id right
    //! after it first reads the item, inside the read transaction its
    //! pre-checks share, under `#[cfg(test)]`:
    //!
    //! ```ignore
    //! #[cfg(test)]
    //! tests::after_item_read(&id);
    //! ```
    //!
    //! A test commits another request's decision there, so the race is
    //! reproduced without timing: the item read as open, the first resolve
    //! committed, then every later read. No store, no network beyond the
    //! system temp folder; the handler is called directly.
    use super::*;
    use am_domain::{Actor, Taint};
    use am_store::{
        AttemptWrites, CallPurpose, NewInboxItem, StepInput, Store, WriteCommand, new_id,
    };
    use serde_json::Value;
    use std::path::PathBuf;
    use std::sync::Condvar;
    use std::time::Duration;

    type Hook = Box<dyn FnOnce() + Send>;

    /// The hooks a test set, by item id; each runs once, in the order set.
    static HOOKS: Mutex<Vec<(String, Hook)>> = Mutex::new(Vec::new());
    /// Every item id `resolve` reported reading, in order.
    static READS: Mutex<Vec<String>> = Mutex::new(Vec::new());

    fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
        m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The seam: `resolve` calls this right after it first reads the item
    /// `id` (inside the read transaction its pre-checks share). It runs the
    /// first hook a test set for `id`, if any.
    pub(super) fn after_item_read(id: &str) {
        lock(&READS).push(id.to_string());
        let hook = {
            let mut hooks = lock(&HOOKS);
            hooks
                .iter()
                .position(|(k, _)| k == id)
                .map(|i| hooks.remove(i).1)
        };
        if let Some(hook) = hook {
            hook();
        }
    }

    /// Runs `hook` once, the next time a resolve of `id` has read the item.
    fn on_item_read(id: &str, hook: impl FnOnce() + Send + 'static) {
        lock(&HOOKS).push((id.to_string(), Box::new(hook)));
    }

    /// How many times a resolve of `id` reported reading the item.
    fn reads_of(id: &str) -> usize {
        lock(&READS).iter().filter(|r| r.as_str() == id).count()
    }

    const SEAM: &str = "the seam is missing: `resolve` must call `tests::after_item_read(&id)` right after it first reads the item (inside the read transaction its pre-checks share)";

    /// The snapshot hash the rig's run pinned, and what its pin check finds.
    const PINNED: &str = "0a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f9";

    struct Pinned;

    impl PinCheck for Pinned {
        fn current_snapshot(&self) -> Result<String, String> {
            Ok(PINNED.into())
        }
    }

    fn engine() -> Actor {
        Actor::System {
            component: "engine".into(),
        }
    }

    fn note_of(decision: Decision) -> Option<String> {
        (decision == Decision::Return).then(|| "tighten it".to_string())
    }

    fn body_of(decision: Decision) -> String {
        match note_of(decision) {
            Some(note) => serde_json::json!({"decision": decision.as_str(), "note": note}),
            None => serde_json::json!({"decision": decision.as_str()}),
        }
        .to_string()
    }

    /// A store with one run of `make`, `check` and `next`: `make` succeeded,
    /// the gate `check` waits with an open, clean Review item on its output
    /// (`max_returns` 2); the run pinned [`PINNED`]. The server's state
    /// holds the store's path, its writer and a pin check finding the pin.
    struct Rig {
        dir: PathBuf,
        db: PathBuf,
        store: Store,
        state: AppState,
        run: String,
        item: String,
        gate: String,
    }

    impl Drop for Rig {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn rig() -> Rig {
        let dir = std::env::temp_dir().join(format!("am-server-inbox-race-{}", new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let db = dir.join("state.db");
        let store = Store::open(&db).unwrap();
        let w = store.writer();
        let run = new_id();
        w.exec(
            engine(),
            WriteCommand::CreateRun {
                run_id: run.clone(),
                workflow: "wf".into(),
                origin: "manual".into(),
                steps: vec!["make".into(), "check".into(), "next".into()],
                config_hash: Some(PINNED.into()),
                accounts_sha256: None,
                destinations: Vec::new(),
                branches: vec![],
                hand_offs: vec![],
            },
        )
        .unwrap();
        let steps = store.reader().unwrap().steps(&run).unwrap();
        let (make, gate) = (steps[0].id.clone(), steps[1].id.clone());
        w.exec(
            engine(),
            WriteCommand::StartAttempt {
                step_run_id: make.clone(),
                inputs: vec![],
                taint: Taint::Clean,
                prompt: vec![],
                writes: AttemptWrites {
                    seat: "seat".into(),
                    table: None,
                    document: None,
                },
                started_at: am_store::now(),
            },
        )
        .unwrap();
        let call = new_id();
        w.exec(
            engine(),
            WriteCommand::ReserveCall {
                step_run_id: make.clone(),
                call_id: call.clone(),
                call_seq: 1,
                price: am_domain::money::CallPrice::local(),
                rate: am_domain::money::Rate::none("EUR"),
                counted_input_tokens: 0,
                max_output_tokens: 0,
                week: "2026-11-23".into(),
                team: "core".into(),
                taint: Taint::Clean,
                purpose: CallPurpose::Turn,
                prompt: vec![],
                account: "test-account".into(),
                model: "test-model".into(),
                turn: 1,
                try_kind: am_store::TryKind::First,
                window: None,
                caps: am_store::CallCaps::none("2026-11".into()),
            },
        )
        .unwrap();
        w.exec(
            engine(),
            WriteCommand::SettleAndFinishStep {
                call_id: call,
                usage: None,
                step_run_id: make.clone(),
                status: "succeeded".into(),
                output: Some("the output to review".into()),
            },
        )
        .unwrap();
        let item = new_id();
        w.exec(
            engine(),
            WriteCommand::PauseStep {
                step_run_id: gate.clone(),
                inputs: vec![StepInput {
                    kind: "step_output".into(),
                    from_step_run: Some(make.clone()),
                    from_item: None,
                    from_row: None,
                    label: "step:make@1".into(),
                    taint: Taint::Clean,
                }],
                taint: Taint::Clean,
                item: NewInboxItem {
                    id: item.clone(),
                    kind: InboxKind::Review,
                    payload: Some(make),
                    taint: Taint::Clean,
                    title: "Review before step check goes on".into(),
                    body: "Step `check` waits for your review of the output of step `make`.".into(),
                    max_returns: Some(2),
                },
            },
        )
        .unwrap();
        let state = AppState::builder(0)
            .project_db(db.clone())
            .project_writer(store.writer())
            .pin_check(Arc::new(Pinned))
            .build();
        Rig {
            dir,
            db,
            store,
            state,
            run,
            item,
            gate,
        }
    }

    /// The resolve route's handler, called directly: its status and its
    /// JSON body.
    async fn post(state: &AppState, id: &str, decision: Decision) -> (u16, Value) {
        let response = resolve(
            State(state.clone()),
            Path(id.to_string()),
            None,
            Bytes::from(body_of(decision)),
        )
        .await;
        let status = response.status().as_u16();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("a body");
        let body = serde_json::from_slice(&bytes).expect("a JSON body");
        (status, body)
    }

    fn code(body: &Value) -> &str {
        body["code"].as_str().unwrap_or("")
    }

    impl Rig {
        /// Another request's decision, as its handler records it: the one
        /// Human-only command, and then (when `applied`) the engine's apply.
        fn commit(&self, decision: Decision, applied: bool) -> impl FnOnce() + Send + 'static {
            let (w, db, item) = (self.store.writer(), self.db.clone(), self.item.clone());
            move || {
                w.resolve_inbox_item(
                    HumanActor::new("owner", REVIEWER_HAT),
                    &item,
                    decision,
                    note_of(decision),
                )
                .expect("the first request records its decision");
                if applied {
                    am_engine::gate::apply_resolution(&w, &Reader::open(&db).unwrap(), &item)
                        .expect("the first request applies it");
                }
            }
        }

        fn audit(&self) -> Vec<Value> {
            let mut out = Vec::new();
            Reader::open(&self.db)
                .unwrap()
                .export_audit_jsonl(&mut out)
                .unwrap();
            String::from_utf8(out)
                .unwrap()
                .lines()
                .map(|l| serde_json::from_str(l).unwrap())
                .collect()
        }

        /// Exactly one resolution, `decision`'s: the item holds it, one
        /// `inbox.resolved` entry, the gate attempt moved once (one
        /// `step.finished` or `step.looped_back` entry on it) to what the
        /// decision gives, no other item.
        fn assert_one_resolution(&self, decision: Decision, case: &str) {
            let reader = Reader::open(&self.db).unwrap();
            let item = reader.inbox_item(&self.item).unwrap().unwrap();
            assert_eq!(item.status, "resolved", "{case}");
            assert_eq!(item.decision, Some(decision), "{case}");
            let audit = self.audit();
            let resolved: Vec<&Value> = audit
                .iter()
                .filter(|e| e["action"] == "inbox.resolved" && e["target"] == self.item.as_str())
                .collect();
            assert_eq!(
                resolved.len(),
                1,
                "one inbox.resolved entry ({case}): {resolved:#?}"
            );
            assert_eq!(resolved[0]["args"]["decision"], decision.as_str(), "{case}");
            let moves: Vec<&Value> = audit
                .iter()
                .filter(|e| {
                    e["target"] == self.gate.as_str()
                        && (e["action"] == "step.finished" || e["action"] == "step.looped_back")
                })
                .collect();
            assert_eq!(
                moves.len(),
                1,
                "the gate is applied once ({case}): {moves:#?}"
            );
            let steps = reader.steps(&self.run).unwrap();
            let shape: Vec<(String, i64, String)> = steps
                .iter()
                .map(|s| (s.step_key.clone(), s.attempt, s.status.clone()))
                .collect();
            let want: &[(&str, i64, &str)] = match decision {
                Decision::Approve => &[
                    ("make", 1, "succeeded"),
                    ("check", 1, "succeeded"),
                    ("next", 1, "queued"),
                ],
                Decision::Reject => &[
                    ("make", 1, "succeeded"),
                    ("check", 1, "failed"),
                    ("next", 1, "queued"),
                ],
                _ => &[
                    ("make", 1, "succeeded"),
                    ("make", 2, "queued"),
                    ("check", 1, "looped_back"),
                    ("check", 2, "queued"),
                    ("next", 1, "queued"),
                ],
            };
            let want: Vec<(String, i64, String)> = want
                .iter()
                .map(|(k, a, s)| (k.to_string(), *a, s.to_string()))
                .collect();
            assert_eq!(shape, want, "{case}");
            let run = reader.run(&self.run).unwrap().unwrap();
            let run_status = if decision == Decision::Reject {
                "failed"
            } else {
                "running"
            };
            assert_eq!(run.status, run_status, "{case}");
            assert_eq!(
                reader.inbox_items(&self.run).unwrap().len(),
                1,
                "no other item ({case})"
            );
        }
    }

    /// Who commits first (A) and who read the item while it was open (B).
    const PAIRS: [(Decision, Decision); 5] = [
        (Decision::Approve, Decision::Reject),
        (Decision::Reject, Decision::Approve),
        (Decision::Approve, Decision::Return),
        (Decision::Return, Decision::Approve),
        (Decision::Approve, Decision::Approve),
    ];

    /// The race, deterministic (owner, 2026-11-25): request B reads the
    /// item while it is open; request A's decision commits right then
    /// (recorded only, as A's handler is between its write and its apply;
    /// or recorded and applied); B goes on. B's answer is 409
    /// `item-resolved`, never `not-waiting` (nor `not-continuable` or a
    /// 400 from a read inside a stale snapshot), and A's decision alone is
    /// recorded and applied, once.
    #[tokio::test]
    async fn a_resolve_that_read_the_item_before_another_committed_answers_item_resolved() {
        for (a, b) in PAIRS {
            for a_applied in [false, true] {
                let case = format!(
                    "A {} ({}), then B {}",
                    a.as_str(),
                    if a_applied {
                        "recorded and applied"
                    } else {
                        "recorded"
                    },
                    b.as_str()
                );
                let r = rig();
                on_item_read(&r.item, r.commit(a, a_applied));

                let (status, body) = post(&r.state, &r.item, b).await;

                assert_eq!(reads_of(&r.item), 1, "{SEAM} ({case})");
                assert_ne!(
                    code(&body),
                    "not-waiting",
                    "the stale read ({case}): B read the item open, A committed, then B read the step"
                );
                assert_eq!(
                    (status, code(&body)),
                    (409, "item-resolved"),
                    "{case}: {body}"
                );
                if !a_applied {
                    let reader = Reader::open(&r.db).unwrap();
                    am_engine::gate::apply_resolution(&r.store.writer(), &reader, &r.item)
                        .expect("A's handler applies its decision after B's answer");
                }
                r.assert_one_resolution(a, &case);
            }
        }
    }

    /// A meeting point for `n` requests, with a 5 s limit (a request that
    /// never comes is recorded, not waited for forever).
    struct Meeting {
        n: usize,
        here: Mutex<usize>,
        cv: Condvar,
        late: Mutex<bool>,
    }

    impl Meeting {
        fn new(n: usize) -> Arc<Meeting> {
            Arc::new(Meeting {
                n,
                here: Mutex::new(0),
                cv: Condvar::new(),
                late: Mutex::new(false),
            })
        }

        fn arrive(&self) {
            let mut here = lock(&self.here);
            *here += 1;
            self.cv.notify_all();
            let (_here, waited) = self
                .cv
                .wait_timeout_while(here, Duration::from_secs(5), |h| *h < self.n)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if waited.timed_out() {
                *lock(&self.late) = true;
            }
        }
    }

    /// Both requests read the item while it is open, then both go on at
    /// once (owner: "both resolves' prechecks before either commit"), with
    /// approve vs reject, approve vs return and approve vs approve, many
    /// rounds: exactly one 200, the other 409 `item-resolved`; one decision
    /// recorded, the winner's, applied once.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn two_resolves_that_both_read_the_item_open_record_one_decision() {
        for (a, b) in [
            (Decision::Approve, Decision::Reject),
            (Decision::Approve, Decision::Return),
            (Decision::Approve, Decision::Approve),
        ] {
            for round in 0..10 {
                let case = format!("{} and {}, round {round}", a.as_str(), b.as_str());
                let r = rig();
                let meeting = Meeting::new(2);
                for _ in 0..2 {
                    let m = meeting.clone();
                    on_item_read(&r.item, move || m.arrive());
                }

                let ((sa, ba), (sb, bb)) =
                    tokio::join!(post(&r.state, &r.item, a), post(&r.state, &r.item, b));

                assert_eq!(reads_of(&r.item), 2, "{SEAM} ({case})");
                assert!(!*lock(&meeting.late), "both reached the seam ({case})");
                let mut statuses = [sa, sb];
                statuses.sort_unstable();
                assert_eq!(statuses, [200, 409], "{case}: {ba} / {bb}");
                let (winner, lost) = if sa == 200 { (a, &bb) } else { (b, &ba) };
                assert_eq!(code(lost), "item-resolved", "{case}: {lost}");
                r.assert_one_resolution(winner, &case);
            }
        }
    }

    /// Epic 4 story 30 (matrix row 10): the resolve route's `dismiss` of the
    /// Review item a refusal left behind closes it (`reviewRefused`); no
    /// other decision does, and a second one is refused as closed.
    #[tokio::test]
    async fn story_4_30_dismiss_closes_a_leftover_review_item() {
        let rig = rig();
        let (state, item) = leftover(&rig);
        let (status, body) = post(&state, &item, Decision::Approve).await;
        assert_ne!(status, 200, "{body}");
        let (status, body) = post(&state, &item, Decision::Dismiss).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["item"]["closed"], "reviewRefused", "{body}");
        assert_eq!(body["item"]["status"], "open", "{body}");
        assert_eq!(body["item"]["decision"], Value::Null, "{body}");
        let (status, body) = post(&state, &item, Decision::Dismiss).await;
        assert_eq!((status, code(&body)), (409, "review-refused"), "{body}");
    }

    /// A second run in `rig`'s store whose hand-off's person review was
    /// refused after its item was raised: the state and the item.
    fn leftover(rig: &Rig) -> (AppState, String) {
        let w = rig.store.writer();
        let run = new_id();
        w.exec(
            engine(),
            WriteCommand::CreateRun {
                run_id: run.clone(),
                workflow: "wf-sender".into(),
                origin: "manual".into(),
                steps: vec!["make".into(), "tail".into()],
                config_hash: Some(PINNED.into()),
                accounts_sha256: None,
                destinations: Vec::new(),
                branches: vec![],
                hand_offs: vec![am_store::NewHandOff {
                    from_step: "make".into(),
                    from_team: "team-left".into(),
                    to_teams: vec!["team-right".into()],
                    to_workflow: "wf-inbound".into(),
                    to_step: None,
                    payload: am_store::HandOffPayload::Output,
                    review: Some(am_store::NewReview {
                        seat: "seat-person".into(),
                        team: "team-right".into(),
                        person: true,
                        max_returns: 2,
                        timeout_ms: None,
                    }),
                }],
            },
        )
        .unwrap();
        let make = rig.store.reader().unwrap().steps(&run).unwrap()[0]
            .id
            .clone();
        w.exec(
            engine(),
            WriteCommand::StartAttempt {
                step_run_id: make.clone(),
                inputs: vec![],
                taint: Taint::Clean,
                prompt: vec![],
                writes: AttemptWrites {
                    seat: "seat".into(),
                    table: None,
                    document: None,
                },
                started_at: am_store::now(),
            },
        )
        .unwrap();
        let call = new_id();
        w.exec(
            engine(),
            WriteCommand::ReserveCall {
                step_run_id: make.clone(),
                call_id: call.clone(),
                call_seq: 1,
                price: am_domain::money::CallPrice::local(),
                rate: am_domain::money::Rate::none("EUR"),
                counted_input_tokens: 0,
                max_output_tokens: 0,
                week: "2026-11-23".into(),
                team: "core".into(),
                taint: Taint::Clean,
                purpose: CallPurpose::Turn,
                prompt: vec![],
                account: "test-account".into(),
                model: "test-model".into(),
                turn: 1,
                try_kind: am_store::TryKind::First,
                window: None,
                caps: am_store::CallCaps::none("2026-11".into()),
            },
        )
        .unwrap();
        w.exec(
            engine(),
            WriteCommand::SettleAndFinishStep {
                call_id: call,
                usage: None,
                step_run_id: make.clone(),
                status: "succeeded".into(),
                output: Some("the output to hand on".into()),
            },
        )
        .unwrap();
        let item = new_id();
        w.exec(
            engine(),
            WriteCommand::RaiseReviewItem {
                producer_step_run_id: make.clone(),
                item: NewInboxItem {
                    id: item.clone(),
                    kind: InboxKind::Review,
                    payload: Some(make.clone()),
                    taint: Taint::Clean,
                    title: "Review the hand-off of step make".into(),
                    body: "Step `make` hands its output on after your review.".into(),
                    max_returns: Some(2),
                },
            },
        )
        .unwrap();
        w.exec(
            engine(),
            WriteCommand::FailReview {
                producer_step_run_id: make.clone(),
                failure: NewInboxItem {
                    id: new_id(),
                    kind: InboxKind::Failure,
                    payload: Some(make),
                    taint: Taint::Clean,
                    title: "The review of step make was refused".into(),
                    body: "The hand-off was not delivered and the run failed.".into(),
                    max_returns: None,
                },
                item_id: Some(item.clone()),
            },
        )
        .unwrap();
        (rig.state.clone(), item)
    }

    /// Story 4.33b, review L4 (PR 201): a re-proposal that read the
    /// Proposal item open, while a person's Dismiss committed, answers 409
    /// `item-resolved` (as a resolve's lost race does), never
    /// `decision-not-allowed` or 500; nothing more is written.
    #[tokio::test]
    async fn a_repropose_that_lost_the_race_to_a_dismiss_answers_item_resolved() {
        let r = rig();
        let (run, item) = proposal_item(&r);
        let (w, id) = (r.store.writer(), item.clone());
        on_item_read(&item, move || {
            w.resolve_inbox_item(
                HumanActor::new("owner", REVIEWER_HAT),
                &id,
                Decision::Dismiss,
                None,
            )
            .expect("the other request dismisses");
        });
        let response = repropose(State(r.state.clone()), Path(item.clone())).await;
        let status = response.status().as_u16();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(reads_of(&item), 1, "{SEAM} (repropose)");
        assert_eq!((status, code(&body)), (409, "item-resolved"), "{body}");
        let reader = Reader::open(&r.db).unwrap();
        assert_eq!(
            reader.inbox_item(&item).unwrap().unwrap().decision,
            Some(Decision::Dismiss)
        );
        assert_eq!(reader.proposals(&run).unwrap().len(), 1, "no re-proposal");
    }

    /// A clean run in `r`'s store whose step raised one ordinary Proposal:
    /// its run and item ids.
    fn proposal_item(r: &Rig) -> (String, String) {
        let w = r.store.writer();
        let run = new_id();
        w.exec(
            engine(),
            WriteCommand::CreateRun {
                run_id: run.clone(),
                workflow: "wf-proposal".into(),
                origin: "manual".into(),
                steps: vec!["propose".into()],
                config_hash: Some(PINNED.into()),
                accounts_sha256: None,
                destinations: Vec::new(),
                branches: vec![],
                hand_offs: vec![],
            },
        )
        .unwrap();
        let step = r.store.reader().unwrap().steps(&run).unwrap()[0].id.clone();
        w.exec(
            engine(),
            WriteCommand::StartAttempt {
                step_run_id: step.clone(),
                inputs: vec![],
                taint: Taint::Clean,
                prompt: vec![],
                writes: AttemptWrites {
                    seat: "seat".into(),
                    table: None,
                    document: None,
                },
                started_at: am_store::now(),
            },
        )
        .unwrap();
        w.exec(
            engine(),
            WriteCommand::ReserveCall {
                step_run_id: step.clone(),
                call_id: new_id(),
                call_seq: 1,
                price: am_domain::money::CallPrice::local(),
                rate: am_domain::money::Rate::none("EUR"),
                counted_input_tokens: 0,
                max_output_tokens: 0,
                week: "2026-11-23".into(),
                team: "core".into(),
                taint: Taint::Clean,
                purpose: CallPurpose::Turn,
                prompt: vec![],
                account: "test-account".into(),
                model: "test-model".into(),
                turn: 1,
                try_kind: am_store::TryKind::First,
                window: None,
                caps: am_store::CallCaps::none("2026-11".into()),
            },
        )
        .unwrap();
        let call = new_id();
        w.exec(
            engine(),
            WriteCommand::RecordToolCall {
                tool_call_id: call.clone(),
                step_run_id: step.clone(),
                call_seq: 1,
                tool: "propose_change".into(),
                status: "issued".into(),
            },
        )
        .unwrap();
        let args = am_store::parse_proposal_args(
            r#"{"patches":[{"file":"seats/a.yaml","ops":[{"op":"set","path":["k"],"value":1}]}],"summary":"s"}"#,
        )
        .unwrap();
        let proposal_id = new_id();
        let seat: Actor = serde_json::from_value(serde_json::json!(
            {"kind": "seat", "seat": "seat", "run": run, "step": "propose"}
        ))
        .unwrap();
        w.exec(
            seat,
            WriteCommand::RaiseProposal {
                step_run_id: step,
                tool_call_id: call,
                call_seq: 1,
                proposal_id: proposal_id.clone(),
                args,
                snapshot_hash: PINNED.into(),
                receipt: "Proposal recorded; it waits for a person.".into(),
            },
        )
        .unwrap();
        let item = r
            .store
            .reader()
            .unwrap()
            .proposal(&proposal_id)
            .unwrap()
            .unwrap()
            .item_id;
        (run, item)
    }
}
