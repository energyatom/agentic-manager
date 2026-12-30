//! The seat sheet's routes (story 5.3; R4; AD-15, AD-16).
//!
//! - `GET /api/v1/seats/{id}` (CLI class, a read): the sheet's contents and
//!   the sha256 of the seat file they were read at.
//! - `POST /api/v1/config/edit {seat, field, value, beforeSha256}`,
//!   `POST /api/v1/config/undo {entryId?}`, `POST /api/v1/config/redo {}`
//!   and `POST /api/v1/config/restore {entryId}` (UI class: a session, its
//!   CSRF value and the served Origin; the CLI token is refused by the
//!   guard, 403 `ui-class-only`). Each hands am-app's [`ConfigEditor`] the
//!   owner as a person; the editor writes through the config writer, whose
//!   History records it. An edit carries the hash it was read at: a file
//!   changed since is refused as `config-changed` and nothing is written.
//! - `POST /api/v1/config/goal {id, goal, beforeSha256}` and
//!   `POST /api/v1/config/guidance {id, note, beforeSha256}` (story 5.8; UI
//!   class): a CEO goal and a guidance note in `company.yaml`, added,
//!   replaced or removed the same way.
//! - `GET /api/v1/config/history` and `GET /api/v1/config/outside` (CLI
//!   class, reads): Settings › History, and whether a file changed outside
//!   the app or does not load.
//!
//! No engine, Assistant, Proposal, import or CLI path reaches the editor's
//! writes: only these UI-class handlers hold it, and they hand in the person
//! (AD-15).

use am_api::{
    ConfigEditBody, EditedDto, GoalEditBody, GuidanceEditBody, HistoryDto, OutsideDto, RedoBody,
    RestoreBody, SeatSheetDto, UndoBody, UndoneDto,
};
use am_domain::Actor;
use am_domain::widening::{Widening, WideningConsent};
use axum::Extension;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;

use crate::envelope;
use crate::guard::Authed;
use crate::redacted;
use crate::state::AppState;
use crate::two_step::{Shown, Token};

/// Why the editor refused, as the route answers it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditRefusalKind {
    /// No such seat, goal or note (an edit) or no such History entry (undo,
    /// restore).
    NotFound,
    /// A field the sheet does not edit.
    NotEditable,
    /// The file changed on disk since it was read (an outside edit waits
    /// for Reload, or the hash is old).
    Changed,
    /// The change would leave the project invalid.
    Invalid,
    /// Refused on a rule: an agent, a widening, a secret-looking value.
    Refused,
    /// The value is what the file holds already.
    NoChange,
    NothingToUndo,
    NothingToRedo,
    /// Anything else, after which nothing is known to be written.
    Failed,
}

/// A refusal of am-app's editor: its kind and its words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditRefusal {
    pub kind: EditRefusalKind,
    pub words: String,
}

/// Story 5.10: what an undo or a redo would write and widen, for the person
/// to read first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UndoPlan {
    /// The History entry it takes back.
    pub entry: String,
    pub diff: String,
    pub words: String,
    pub widenings: Vec<Widening>,
}

/// Story 5.3: am-app's seat sheet editor. Its writes' only callers are this
/// module's UI-class handlers, which hand in the person.
pub trait ConfigEditor: Send + Sync {
    /// The sheet of seat `id`, `Ok(None)` when there is none, or why the
    /// config cannot be read. Writes nothing.
    fn seat(&self, id: &str) -> Result<Option<SeatSheetDto>, String>;
    /// Sets `field` of seat `seat` to `value`, built on the file whose bytes
    /// hash to `before_sha256`.
    fn edit(
        &self,
        by: Actor,
        seat: &str,
        field: &str,
        value: &str,
        before_sha256: &str,
    ) -> Result<EditedDto, EditRefusal>;
    /// Story 5.8 (R7): adds a CEO goal (no `id`), replaces one, or removes
    /// it (no `goal`), built on the `company.yaml` that hashes to
    /// `before_sha256`.
    fn set_goal(&self, by: Actor, body: GoalEditBody) -> Result<EditedDto, EditRefusal>;
    /// Story 5.8 (R8): the same for a guidance note.
    fn set_guidance(&self, by: Actor, body: GuidanceEditBody) -> Result<EditedDto, EditRefusal>;
    /// Story 5.10: every check of that undo (or, with `redo`, of the redo),
    /// and what it would widen. Writes nothing.
    fn plan_undo(&self, entry_id: Option<&str>, redo: bool) -> Result<UndoPlan, EditRefusal>;
    /// Story 5.10: the undo or redo of `entry_id` that `plan_undo` named,
    /// refused when it widens anything `consent` does not cover exactly.
    fn undo_confirmed(
        &self,
        by: Actor,
        entry_id: &str,
        redo: bool,
        consent: &WideningConsent,
    ) -> Result<UndoneDto, EditRefusal>;
    /// Undoes `entry_id`, or (`None`) the last edit of this run of the app.
    fn undo(&self, by: Actor, entry_id: Option<&str>) -> Result<UndoneDto, EditRefusal>;
    /// Puts back what the last undo took away.
    fn redo(&self, by: Actor) -> Result<UndoneDto, EditRefusal>;
    /// Writes an older entry's bytes back, as a new entry.
    fn restore(&self, by: Actor, entry_id: &str) -> Result<UndoneDto, EditRefusal>;
    /// Every entry, newest first. Writes nothing.
    fn history(&self) -> Result<HistoryDto, String>;
    /// Whether a file changed outside the app or does not load. Writes
    /// nothing.
    fn outside(&self) -> Result<OutsideDto, String>;
}

/// The person who edits: the owner at the app's window (AD-15; the writer
/// and the store refuse any other actor).
pub(crate) fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

pub(crate) fn unavailable() -> Response {
    envelope::error(
        StatusCode::SERVICE_UNAVAILABLE,
        "no-config-editor",
        "This server has no open project whose config the sheet can edit. Nothing was written.",
        Some("Open a project in the app, then try again."),
    )
}

pub(crate) fn unreadable(why: &str) -> Response {
    envelope::error(
        StatusCode::CONFLICT,
        "config-unreadable",
        &format!(
            "The config cannot be read: {}",
            redacted::text(why)
                .lines()
                .next()
                .unwrap_or("it does not load")
        ),
        Some("Fix the file the banner names, then try again."),
    )
}

/// `refusal` as the route answers it; `entry` says whether the thing that
/// was not found is a History entry (undo, restore) or a seat (edit).
pub(crate) fn refusal_response(r: EditRefusal, entry: bool) -> Response {
    let words = redacted::text(&r.words);
    match r.kind {
        EditRefusalKind::NotFound if entry => envelope::error(
            StatusCode::NOT_FOUND,
            "entry-not-found",
            &words,
            Some("Open Settings › History for the entries there are."),
        ),
        EditRefusalKind::NotFound => envelope::error(
            StatusCode::NOT_FOUND,
            "seat-not-found",
            &words,
            Some("Pick a seat from the org chart."),
        ),
        EditRefusalKind::NotEditable => envelope::error(
            StatusCode::BAD_REQUEST,
            "field-not-editable",
            &words,
            Some(
                "The sheet edits name, role, description, goal, backstory, tint and instructions.",
            ),
        ),
        EditRefusalKind::Changed => envelope::error(
            StatusCode::CONFLICT,
            "config-changed",
            &words,
            Some(
                "Reload the change made outside the app, then edit again; your text is kept on screen.",
            ),
        ),
        EditRefusalKind::Invalid => envelope::error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "config-invalid",
            &words,
            Some("Change the text so the file stays valid, then leave the field again."),
        ),
        EditRefusalKind::Refused => {
            envelope::error(StatusCode::FORBIDDEN, "edit-refused", &words, None)
        }
        EditRefusalKind::NoChange => {
            envelope::error(StatusCode::CONFLICT, "no-change", &words, None)
        }
        EditRefusalKind::NothingToUndo => envelope::error(
            StatusCode::CONFLICT,
            "nothing-to-undo",
            &words,
            Some("Settings › History lists older changes, each with Restore."),
        ),
        EditRefusalKind::NothingToRedo => {
            envelope::error(StatusCode::CONFLICT, "nothing-to-redo", &words, None)
        }
        EditRefusalKind::Failed => envelope::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "edit-failed",
            &words,
            Some("Try again. If it fails again, close the app and open the project again."),
        ),
    }
}

/// Runs `work` off the async runtime (the editor reads and writes files).
async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    tokio::task::spawn_blocking(work).await.ok()
}

/// `GET /api/v1/seats/{id}`.
pub(crate) async fn seat(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let Some(editor) = state.config_editor() else {
        return unavailable();
    };
    match blocking(move || editor.seat(&id)).await {
        Some(Ok(Some(sheet))) => redacted::json(StatusCode::OK, &sheet),
        Some(Ok(None)) => envelope::error(
            StatusCode::NOT_FOUND,
            "seat-not-found",
            "There is no seat with that id in this project.",
            Some("Pick a seat from the org chart."),
        ),
        Some(Err(why)) => unreadable(&why),
        None => envelope::internal(),
    }
}

/// `GET /api/v1/config/history`.
pub(crate) async fn history(State(state): State<AppState>) -> Response {
    let Some(editor) = state.config_editor() else {
        return unavailable();
    };
    match blocking(move || editor.history()).await {
        Some(Ok(dto)) => redacted::json(StatusCode::OK, &dto),
        Some(Err(why)) => envelope::error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "history-unreadable",
            &redacted::text(&why),
            Some("Try again. If it fails again, close the app and open the project again."),
        ),
        None => envelope::internal(),
    }
}

/// `GET /api/v1/config/outside`.
pub(crate) async fn outside(State(state): State<AppState>) -> Response {
    let Some(editor) = state.config_editor() else {
        return unavailable();
    };
    match blocking(move || editor.outside()).await {
        Some(Ok(dto)) => redacted::json(StatusCode::OK, &dto),
        Some(Err(why)) => unreadable(&why),
        None => envelope::internal(),
    }
}

/// `POST /api/v1/config/edit`: the guard has checked the session, its CSRF
/// value and the Origin (UI class).
pub(crate) async fn edit(State(state): State<AppState>, body: Bytes) -> Response {
    let Some(editor) = state.config_editor() else {
        return unavailable();
    };
    let Ok(ConfigEditBody {
        seat,
        field,
        value,
        before_sha256,
    }) = serde_json::from_slice::<ConfigEditBody>(&body)
    else {
        return envelope::bad_request(
            "The body must be JSON {\"seat\": \"<id>\", \"field\": \"<field>\", \"value\": \"<text>\", \"beforeSha256\": \"<hash>\"}.",
        );
    };
    let done = blocking(move || editor.edit(owner(), &seat, &field, &value, &before_sha256)).await;
    match done {
        Some(Ok(dto)) => redacted::json(StatusCode::OK, &dto),
        Some(Err(r)) => refusal_response(r, false),
        None => envelope::internal(),
    }
}

/// The answer of a goal or note edit; its refusals name what the person sees
/// on that sheet, not a seat or a field.
fn direction_answer(done: Option<Result<EditedDto, EditRefusal>>) -> Response {
    match done {
        Some(Ok(dto)) => redacted::json(StatusCode::OK, &dto),
        Some(Err(r)) => match r.kind {
            EditRefusalKind::NotFound => envelope::error(
                StatusCode::NOT_FOUND,
                "entry-not-found",
                &redacted::text(&r.words),
                Some("Close the sheet and open it again for the entries there are."),
            ),
            EditRefusalKind::Invalid => envelope::error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "config-invalid",
                &redacted::text(&r.words),
                Some("Change the field it names, then save again."),
            ),
            // Another window of the app may have made the change: then there
            // is nothing to reload.
            EditRefusalKind::Changed => envelope::error(
                StatusCode::CONFLICT,
                "config-changed",
                &redacted::text(&r.words),
                Some(
                    "If the page says a file changed outside the app, reload it; otherwise check the entries. Then save again; your text is kept.",
                ),
            ),
            _ => refusal_response(r, false),
        },
        None => envelope::internal(),
    }
}

/// `body` as `T`, only when it names `key`: a `null` there removes an entry,
/// so a body that left the key out must not read as one.
fn naming<T: serde::de::DeserializeOwned>(body: &[u8], key: &str) -> Option<T> {
    let value: serde_json::Value = serde_json::from_slice(body).ok()?;
    value.get(key)?;
    serde_json::from_value(value).ok()
}

/// `POST /api/v1/config/goal` (story 5.8).
pub(crate) async fn goal(State(state): State<AppState>, body: Bytes) -> Response {
    let Some(editor) = state.config_editor() else {
        return unavailable();
    };
    let Some(body) = naming::<GoalEditBody>(&body, "goal") else {
        return envelope::bad_request(
            "The body must be JSON {\"id\": \"<goal id>\" or null, \"goal\": {\"text\", \"team\", \"target\", \"period\", \"ends\"} or null, \"beforeSha256\": \"<hash>\"}.",
        );
    };
    direction_answer(blocking(move || editor.set_goal(owner(), body)).await)
}

/// `POST /api/v1/config/guidance` (story 5.8).
pub(crate) async fn guidance(State(state): State<AppState>, body: Bytes) -> Response {
    let Some(editor) = state.config_editor() else {
        return unavailable();
    };
    let Some(body) = naming::<GuidanceEditBody>(&body, "note") else {
        return envelope::bad_request(
            "The body must be JSON {\"id\": \"<note id>\" or null, \"note\": {\"text\", \"team\", \"seat\", \"expiresInDays\"} or null, \"beforeSha256\": \"<hash>\"}.",
        );
    };
    direction_answer(blocking(move || editor.set_guidance(owner(), body)).await)
}

fn answer(done: Option<Result<UndoneDto, EditRefusal>>) -> Response {
    match done {
        Some(Ok(dto)) => redacted::json(StatusCode::OK, &dto),
        Some(Err(r)) => refusal_response(r, true),
        None => envelope::internal(),
    }
}

/// The body of an undo or a redo; an empty one is `{}`.
fn body_or_default<T: serde::de::DeserializeOwned + Default>(body: &[u8]) -> Option<T> {
    if body.is_empty() {
        return Some(T::default());
    }
    serde_json::from_slice(body).ok()
}

/// `POST /api/v1/config/undo`.
pub(crate) async fn undo(
    State(state): State<AppState>,
    authed: Option<Extension<Authed>>,
    body: Bytes,
) -> Response {
    let Some(UndoBody {
        entry_id,
        confirm_token,
    }) = body_or_default(&body)
    else {
        crate::guard::burn_in(&state, &body);
        return envelope::bad_request(
            "The body must be JSON {} or {\"entryId\": \"<History entry>\"}; the second call of one you confirm adds \"confirmToken\".",
        );
    };
    put_back(state, authed, confirm_token, entry_id, false).await
}

/// `POST /api/v1/config/redo`.
pub(crate) async fn redo(
    State(state): State<AppState>,
    authed: Option<Extension<Authed>>,
    body: Bytes,
) -> Response {
    let Some(RedoBody { confirm_token }) = body_or_default(&body) else {
        crate::guard::burn_in(&state, &body);
        return envelope::bad_request(
            "The body must be JSON {}; the second call of a redo you confirm adds \"confirmToken\".",
        );
    };
    put_back(state, authed, confirm_token, None, true).await
}

/// An undo or a redo: one call, or two when it widens (story 5.10; DR-545;
/// owner, 2026-12-30: it opens the confirmation, never silent or refused).
async fn put_back(
    state: AppState,
    authed: Option<Extension<Authed>>,
    confirm_token: Option<String>,
    entry_id: Option<String>,
    redo: bool,
) -> Response {
    let token = Token::new(&state, confirm_token);
    let Some(editor) = state.config_editor() else {
        return unavailable();
    };
    let planner = editor.clone();
    let plan = match blocking(move || planner.plan_undo(entry_id.as_deref(), redo)).await {
        Some(Ok(plan)) => plan,
        Some(Err(refusal)) => return token.refused(refusal_response(refusal, true)),
        None => return envelope::internal(),
    };
    let shown = Shown {
        item: if redo { "config-redo" } else { "config-undo" },
        ask: plan.entry.clone(),
        diff: plan.diff,
        words: plan.words,
        effects: plan.widenings.iter().map(|w| w.sentence.clone()).collect(),
        confirm: false,
        widenings: plan.widenings,
    };
    let consent = match token.step(authed.as_ref(), &shown) {
        Ok(consent) => consent,
        Err(answer) => return *answer,
    };
    let done = blocking(move || match consent {
        Some(consent) => editor.undo_confirmed(owner(), &plan.entry, redo, &consent),
        None if redo => editor.redo(owner()),
        // The entry that was planned, not whatever is the last one by now.
        None => editor.undo(owner(), Some(&plan.entry)),
    });
    answer(done.await)
}

/// `POST /api/v1/config/restore {entryId}`.
pub(crate) async fn restore(State(state): State<AppState>, body: Bytes) -> Response {
    let Some(editor) = state.config_editor() else {
        return unavailable();
    };
    let Ok(RestoreBody { entry_id }) = serde_json::from_slice::<RestoreBody>(&body) else {
        return envelope::bad_request("The body must be JSON {\"entryId\": \"<History entry>\"}.");
    };
    answer(blocking(move || editor.restore(owner(), &entry_id)).await)
}
