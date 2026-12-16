//! A person applies, undoes or starts their own edit from a Proposal (epic
//! 4 story 34, '4.33b'; AD-10, AD-13, AD-15, AD-16, AD-28; owner,
//! 2026-12-15).
//!
//! - `POST /api/v1/inbox/{id}/resolve {"decision":"apply"}` (UI class): a
//!   two-call exchange, as Raise once's (story 4.3). Every Proposal counts
//!   as privilege-widening until story 4.17, so its apply needs the confirm
//!   token: call 1 checks everything and answers 202 with the diff (model
//!   text, so untrusted) while the single-use token goes to the asking
//!   session's live socket only (none: 409 `websocket-required`); call 2
//!   with the token applies it as one History entry by the person, bound
//!   to this Proposal (the store records the application in the commit).
//! - `POST /api/v1/inbox/{id}/undo-apply` (UI class): the same exchange for
//!   Undo of the applied entry (one `undo` entry).
//! - `POST /api/v1/inbox/{id}/own-edit` (UI class): "Start my own edit from
//!   this": the patches as an unsaved edit to start from; writes nothing.
//!
//! The server checks the item (it exists, is a Proposal item, waits, has
//! its record and its run, is not tainted-origin, has no apply under way)
//! before am-app's [`ProposalApplier`] checks the change (single file, the
//! approved shape, no outside change, nothing changed since the snapshot)
//! and writes through the config writer. A token presented with any
//! refusal is burned. No engine, Assistant or CLI path reaches the applier:
//! only these UI-class handlers hold it.

use am_api::{
    ApplyPreviewDto, OwnEditDto, ProposalAppliedDto, ProposalUndoneDto, ResolveBody, UndoApplyBody,
    UntrustedTextDto,
};
use am_domain::proposal::ProposalClass;
use am_domain::widening::{Widening, WideningConsent, fingerprint};
use am_domain::{Actor, InboxKind};
use am_store::{ProposalRow, Reader, StoreError};
use axum::Extension;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use serde_json::json;

use crate::envelope;
use crate::guard::Authed;
use crate::inbox::card_refusal;
use crate::redacted;
use crate::state::AppState;

/// The confirm token's decision for an apply.
const APPLY: &str = "apply";
/// The confirm token's decision for an Undo of an apply.
const UNDO: &str = "undo_apply";

/// What an apply or an Undo would write, for the person to read before
/// confirming: the diff (untrusted: it holds model text) and the words.
/// Its Debug never prints the diff (round 2, L4).
#[derive(Clone, PartialEq, Eq)]
pub struct ApplyPreview {
    pub diff: String,
    pub words: String,
    /// Story 4.17 (AD-15): what the write widens now, as the writer's
    /// classifier finds it; the confirm token is bound to this list.
    pub widenings: Vec<Widening>,
}

impl std::fmt::Debug for ApplyPreview {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ApplyPreview")
            .field("diff_bytes", &self.diff.len())
            .field("words", &self.words)
            .field("widenings", &self.widenings.len())
            .finish()
    }
}

/// Why am-app's applier refused, as the route answers it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApplyRefusalKind {
    /// The Proposal names more than one file: "Start my own edit from this".
    MultiFile,
    /// The file is not one a Proposal may change (not owned, missing, an
    /// Accounts file, the project's identity).
    Target,
    /// The config changed on disk outside the app and was not reloaded.
    OutsideChange,
    /// The file changed since the Proposal's snapshot: re-propose it.
    ChangedSince,
    /// The writer refused the edit itself (it does not apply, adds an
    /// error, holds a secret-looking value).
    EditRefused,
    /// Undo of a Proposal never applied.
    NotApplied,
    /// Undo of an apply already undone.
    Undone,
    /// Undo refused: the file no longer holds what the apply wrote.
    UndoChanged,
    /// Another request applied (or is applying) this Proposal meanwhile;
    /// this one wrote nothing (round 2, L5).
    AppliedMeanwhile,
    /// Anything else, after which nothing is known to be written.
    Failed,
}

/// A refusal of am-app's applier: its kind and its words (which hold no
/// model text).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApplyRefusal {
    pub kind: ApplyRefusalKind,
    pub words: String,
}

/// Story 4.33b: am-app's Proposal applier (AD-15, AD-16, AD-28). Its only
/// caller is this module's UI-class handlers, which pass the person the
/// Inbox route proves (AD-15); every layer below refuses another actor.
pub trait ProposalApplier: Send + Sync {
    /// Every check of an apply of item `item_id`'s Proposal; the diff it
    /// would make. Writes nothing.
    fn check(&self, by: Actor, item_id: &str) -> Result<ApplyPreview, ApplyRefusal>;
    /// The apply, after the checks again; `consent` is the person's
    /// confirmation of exactly the widenings they were shown (story 4.17),
    /// minted only by this module after the confirm token bound to that
    /// list is taken.
    fn apply(
        &self,
        by: Actor,
        item_id: &str,
        consent: &WideningConsent,
    ) -> Result<ProposalAppliedDto, ApplyRefusal>;
    /// Every check of an Undo of the apply; the diff it would make.
    fn check_undo(&self, by: Actor, item_id: &str) -> Result<ApplyPreview, ApplyRefusal>;
    /// The Undo, after the checks again (`consent` as for an apply).
    fn undo(
        &self,
        by: Actor,
        item_id: &str,
        consent: &WideningConsent,
    ) -> Result<ProposalUndoneDto, ApplyRefusal>;
}

fn refusal_response(r: ApplyRefusal) -> Response {
    let words = redacted::text(&r.words);
    match r.kind {
        ApplyRefusalKind::MultiFile => envelope::error_with_details(
            StatusCode::UNPROCESSABLE_ENTITY,
            "proposal-multi-file",
            &words,
            Some("Choose \"Start my own edit from this\" and make the change one file at a time."),
            json!({"ownEditOffered": true}),
        ),
        ApplyRefusalKind::Target => envelope::error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "proposal-target-refused",
            &words,
            Some("Dismiss it, or make the edit yourself."),
        ),
        ApplyRefusalKind::OutsideChange => envelope::config_changed(&words),
        ApplyRefusalKind::ChangedSince => envelope::error_with_details(
            StatusCode::CONFLICT,
            "proposal-changed-since",
            &words,
            Some("Re-propose it: the new Proposal is pinned to the config as it is now."),
            json!({"reproposeOffered": true}),
        ),
        ApplyRefusalKind::EditRefused => envelope::error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "proposal-edit-refused",
            &words,
            Some("Dismiss it, or start your own edit from it."),
        ),
        ApplyRefusalKind::NotApplied => {
            envelope::error(StatusCode::CONFLICT, "proposal-not-applied", &words, None)
        }
        ApplyRefusalKind::Undone => envelope::error(
            StatusCode::CONFLICT,
            "proposal-undone",
            &words,
            Some("Read the file's History to see the Undo."),
        ),
        ApplyRefusalKind::UndoChanged => envelope::error(
            StatusCode::CONFLICT,
            "proposal-undo-changed",
            &words,
            Some("Read the file's History; change it back yourself if you want to."),
        ),
        ApplyRefusalKind::AppliedMeanwhile => envelope::error(
            StatusCode::CONFLICT,
            "item-resolved",
            &words,
            Some("Read the item again."),
        ),
        ApplyRefusalKind::Failed => envelope::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "proposal-apply-failed",
            &words,
            Some("Read the file's History before trying again."),
        ),
    }
}

/// The untrusted diff of a preview, as the API shows it.
fn preview_dto(p: ApplyPreview, label: &str) -> ApplyPreviewDto {
    let widenings = p
        .widenings
        .iter()
        .enumerate()
        .map(|(i, w)| UntrustedTextDto {
            text: w.sentence.clone(),
            label: format!("{label}:widening-{i}"),
            untrusted: true,
        })
        .collect();
    ApplyPreviewDto {
        diff: UntrustedTextDto {
            text: p.diff,
            label: label.to_string(),
            untrusted: true,
        },
        words: p.words,
        widenings,
    }
}

/// Story 4.17 (AD-15, DR-375): the confirm token's decision, bound to the
/// widening list the person is shown, so a token issued for one list never
/// confirms another.
fn bound(decision: &str, widenings: &[Widening]) -> String {
    format!("{decision}#{}", fingerprint(widenings))
}

/// What the item checks need from the store.
enum For {
    Apply,
    Undo,
    OwnEdit,
}

/// The server's checks of item `id` for `what`, from one read: the item
/// exists and is a Proposal item with its record and run; an apply needs
/// it open, not closed, `ordinary`, its run not stopped and no apply under
/// way; an Undo needs it applied and not undone.
fn item_checks(
    db: &std::path::Path,
    id: &str,
    what: For,
) -> Result<Result<ProposalRow, Response>, StoreError> {
    let reader = Reader::open(db)?;
    reader.snapshot(|r| {
        let item = match r.inbox_item(id) {
            Ok(Some(item)) => item,
            Ok(None) => return Ok(Err(envelope::not_found())),
            Err(e) => return Err(e),
        };
        if item.kind != InboxKind::Proposal {
            return Ok(Err(envelope::decision_not_allowed(&format!(
                "A {} item is not applied, undone or edited from; only a Proposal is. Nothing was written.",
                item.kind.title()
            ))));
        }
        let p = match r.proposal_card(&item.id) {
            Ok(p) => p,
            Err(StoreError::Invalid(words)) => return Ok(Err(card_refusal(&words)())),
            Err(e) => return Err(e),
        };
        match what {
            For::OwnEdit => Ok(Ok(p)),
            For::Undo => match r.proposal_application(&p.id)? {
                None => Ok(Err(refusal_response(ApplyRefusal {
                    kind: ApplyRefusalKind::NotApplied,
                    words: "This Proposal was never applied, so there is nothing to undo. Nothing was written.".into(),
                }))),
                Some(a) if a.undone_by.is_some() => Ok(Err(refusal_response(ApplyRefusal {
                    kind: ApplyRefusalKind::Undone,
                    words: "This Proposal's apply was undone already; an apply is undone once. Nothing was written.".into(),
                }))),
                Some(_) => Ok(Ok(p)),
            },
            For::Apply => {
                if let Some(closed) = &item.closed {
                    return Ok(Err(if closed == am_store::CLOSED_REVIEW_REFUSED {
                        envelope::review_refused()
                    } else {
                        envelope::run_cancelled()
                    }));
                }
                if item.status == "resolved" {
                    return Ok(Err(envelope::item_resolved()));
                }
                if p.class == ProposalClass::TaintedOrigin {
                    return Ok(Err(envelope::proposal_tainted_origin()));
                }
                match r.run(&p.run_id)? {
                    None => return Ok(Err(envelope::proposal_no_run())),
                    Some(run) if run.status == "cancelled" => {
                        return Ok(Err(envelope::run_cancelled()));
                    }
                    Some(_) => {}
                }
                if r.proposal_apply_pending(&item.id)? {
                    return Ok(Err(envelope::proposal_apply_pending()));
                }
                Ok(Ok(p))
            }
        }
    })
}

/// [`item_checks`] off the async runtime; a store failure is a 500.
async fn checked(state: &AppState, id: &str, what: For) -> Result<ProposalRow, Box<Response>> {
    let Some(db) = state.project_db() else {
        return Err(Box::new(envelope::no_project()));
    };
    let id = id.to_string();
    match tokio::task::spawn_blocking(move || item_checks(&db, &id, what)).await {
        Ok(Ok(checked)) => checked.map_err(Box::new),
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "a Proposal item could not be read");
            Err(Box::new(envelope::internal()))
        }
        Err(_) => Err(Box::new(envelope::internal())),
    }
}

/// The asking UI session, from the guard.
fn session_of(authed: Option<Extension<Authed>>) -> Option<String> {
    match authed.as_deref() {
        Some(Authed::Session { sid, .. }) => Some(sid.clone()),
        _ => None,
    }
}

/// One exchange (apply or Undo) of item `id` for session `sid` by person
/// `by` (handed in by the Inbox route, AD-15's one source of a person),
/// with the token `token` presented or not. `decision` names the exchange.
async fn exchange(
    state: AppState,
    id: String,
    sid: Option<String>,
    token: Option<String>,
    decision: &'static str,
    by: Actor,
) -> Response {
    let burn = |state: &AppState| {
        if let Some(t) = &token {
            state.confirm().burn(t);
        }
    };
    let Some(sid) = sid else {
        burn(&state);
        return envelope::session_required();
    };
    let what = if decision == APPLY {
        For::Apply
    } else {
        For::Undo
    };
    if let Err(refused) = checked(&state, &id, what).await {
        burn(&state);
        return *refused;
    }
    let Some(applier) = state.proposal_applier() else {
        burn(&state);
        return envelope::proposal_apply_unavailable();
    };
    // Both calls classify the write as it is now (story 4.17): the token
    // is bound to the list call 1 shows, and call 2 takes it only for the
    // same list.
    let (check_applier, item, check_by) = (applier.clone(), id.clone(), by.clone());
    let checked = tokio::task::spawn_blocking(move || {
        if decision == APPLY {
            check_applier.check(check_by, &item)
        } else {
            check_applier.check_undo(check_by, &item)
        }
    })
    .await;
    let preview = match checked {
        Ok(Ok(preview)) => preview,
        Ok(Err(refusal)) => {
            burn(&state);
            return refusal_response(refusal);
        }
        Err(_) => {
            burn(&state);
            return envelope::internal();
        }
    };
    let bound_decision = bound(decision, &preview.widenings);
    let req = crate::confirm::Request {
        sid: &sid,
        item_id: &id,
        decision: &bound_decision,
        amount: 0,
    };
    match &token {
        None => match state.confirm().issue(&req, state.now()) {
            Some(mut issued) => {
                issued.words = preview.words.clone();
                let label = if decision == APPLY {
                    format!("inbox:{id}:apply-diff")
                } else {
                    format!("inbox:{id}:undo-diff")
                };
                issued.preview = Some(preview_dto(preview, &label));
                redacted::json(StatusCode::ACCEPTED, &issued)
            }
            None => envelope::websocket_required_for(if decision == APPLY {
                "Applying a Proposal"
            } else {
                "Undoing an applied Proposal"
            }),
        },
        Some(token) => {
            if !state.confirm().take(token, &req, state.now()) {
                return envelope::confirm_token_invalid();
            }
            // The one place a Proposal's consent is made (check-deps): the
            // list the person was shown, found again unchanged.
            let consent = WideningConsent::listed(&preview.widenings);
            let item = id.clone();
            let done = tokio::task::spawn_blocking(move || {
                if decision == APPLY {
                    applier
                        .apply(by, &item, &consent)
                        .map(|a| serde_json::to_value(a).unwrap_or_default())
                } else {
                    applier
                        .undo(by, &item, &consent)
                        .map(|u| serde_json::to_value(u).unwrap_or_default())
                }
            })
            .await;
            match done {
                Ok(Ok(body)) => redacted::json(StatusCode::OK, &body),
                Ok(Err(refusal)) => refusal_response(refusal),
                Err(_) => envelope::internal(),
            }
        }
    }
}

/// `POST /api/v1/inbox/{id}/resolve {"decision":"apply"}`: the guard has
/// checked the session, its CSRF value and the Origin (UI class); the
/// Inbox route hands in the person `by`.
pub(crate) async fn resolve_apply(
    state: AppState,
    id: String,
    body: ResolveBody,
    sid: Option<String>,
    by: Actor,
) -> Response {
    if body.note.is_some()
        || body.choice.is_some()
        || body.confirm_item_id.is_some()
        || body.raise_to_micro.is_some()
        || body.retyped_raise_to_micro.is_some()
    {
        if let Some(t) = &body.confirm_token {
            state.confirm().burn(t);
        }
        return envelope::bad_request(
            "An apply carries no note, choice, confirmItemId or amount; its second call carries `confirmToken` only. Nothing was written.",
        );
    }
    exchange(state, id, sid, body.confirm_token, APPLY, by).await
}

/// `POST /api/v1/inbox/{id}/undo-apply {confirmToken?}` (UI class): Undo of
/// an applied Proposal, in two calls, by the person `by` the Inbox route
/// (`inbox::undo_apply`) hands in.
pub(crate) async fn undo(
    state: AppState,
    id: String,
    authed: Option<Extension<Authed>>,
    body: Bytes,
    by: Actor,
) -> Response {
    let body: UndoApplyBody = if body.is_empty() {
        UndoApplyBody::default()
    } else {
        match serde_json::from_slice(&body) {
            Ok(b) => b,
            Err(_) => {
                crate::guard::burn_in(&state, &body);
                return envelope::bad_request(
                    "The body must be JSON {} on the first call and {\"confirmToken\": \"<token>\"} on the second.",
                );
            }
        }
    };
    exchange(state, id, session_of(authed), body.confirm_token, UNDO, by).await
}

/// `POST /api/v1/inbox/{id}/own-edit` (UI class): "Start my own edit from
/// this": the Proposal's patches as an unsaved edit to start from, in any
/// state, a tainted-origin one's too. It writes nothing (no file, History
/// entry, item or audit entry) and names no Proposal id.
pub(crate) async fn own_edit(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    if !body.is_empty()
        && serde_json::from_slice::<serde_json::Map<String, serde_json::Value>>(&body)
            .map(|m| !m.is_empty())
            .unwrap_or(true)
    {
        crate::guard::burn_in(&state, &body);
        return envelope::bad_request("The body must be empty or {}. Nothing was written.");
    }
    let p = match checked(&state, &id, For::OwnEdit).await {
        Ok(p) => p,
        Err(refused) => return *refused,
    };
    let tainted = p.class == ProposalClass::TaintedOrigin;
    let words = if tainted {
        "This is the change a step that read untrusted content proposed, as an unsaved edit: read every line before you save anything. Nothing was written."
    } else {
        "This is the proposed change as an unsaved edit: change it as you like, then save it yourself. Nothing was written."
    };
    redacted::json(
        StatusCode::OK,
        &OwnEditDto {
            patches: UntrustedTextDto {
                text: p.patches.text().text,
                label: format!("inbox:{id}:own-edit"),
                untrusted: true,
            },
            tainted_origin: tainted,
            words: words.to_string(),
        },
    )
}
