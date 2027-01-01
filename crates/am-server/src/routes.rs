//! The route table (AD-15): every route is declared once, here, with its
//! class and whether it changes state, and the router is built from it, so
//! the guard and the router cannot disagree. A state-changing route is
//! POST, PUT or DELETE, never GET or HEAD.

use std::sync::Arc;

use am_api::{PairBody, SessionBody};
use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::ws::WebSocketUpgrade;
use axum::extract::{DefaultBodyLimit, FromRequestParts, Request, State};
use axum::handler::Handler;
use axum::http::{StatusCode, header};
use axum::middleware;
use axum::response::Response;
use axum::routing::{MethodRouter, get, post};

use crate::assets;
use crate::decide;
use crate::envelope;
use crate::events;
use crate::guard::{self, Authed, Guard};
use crate::inbox;
use crate::lineage;
use crate::pairing::Attempt;
use crate::runs;
use crate::sources;
use crate::state::AppState;
use crate::stop;
use crate::wizard;
use crate::{EVENTS_PATH, WS_PROTOCOL_PREFIX};

/// Who may reach a route (AD-15).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RouteClass {
    /// The page and its script: Host and Origin checks only.
    Page,
    /// The pre-session sign-in exchanges (`session`, `pair`): a matching
    /// Origin, no session.
    Exchange,
    /// The browser session only (cookie plus CSRF value).
    UiClass,
    /// The browser session, or the CLI token on a request with no Origin.
    CliClass,
}

/// One declared route: its method, its path (axum syntax), its class and
/// whether it changes state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteSpec {
    pub method: String,
    pub path: String,
    pub class: RouteClass,
    pub changes_state: bool,
}

impl RouteSpec {
    pub(crate) fn new(method: &str, path: &str, class: RouteClass, changes_state: bool) -> Self {
        RouteSpec {
            method: method.to_string(),
            path: path.to_string(),
            class,
            changes_state,
        }
    }

    /// Whether `path` (a request's) is this route's path; `{name}` matches
    /// one non-empty segment.
    pub(crate) fn matches_path(&self, path: &str) -> bool {
        let want: Vec<&str> = self.path.split('/').collect();
        let got: Vec<&str> = path.split('/').collect();
        want.len() == got.len()
            && want.iter().zip(&got).all(|(w, g)| {
                if w.starts_with('{') && w.ends_with('}') {
                    !g.is_empty()
                } else {
                    w == g
                }
            })
    }
}

/// A declared route with its handler.
pub(crate) struct Route {
    pub(crate) spec: RouteSpec,
    pub(crate) handler: MethodRouter<AppState>,
}

impl Route {
    /// A read (GET; axum answers HEAD from it too).
    fn read<H, T>(path: &str, class: RouteClass, h: H) -> Route
    where
        H: Handler<T, AppState>,
        T: 'static,
    {
        Route {
            spec: RouteSpec::new("GET", path, class, false),
            handler: get(h),
        }
    }

    /// A state change (POST).
    pub(crate) fn change<H, T>(path: &str, class: RouteClass, h: H) -> Route
    where
        H: Handler<T, AppState>,
        T: 'static,
    {
        Route {
            spec: RouteSpec::new("POST", path, class, true),
            handler: post(h),
        }
    }

    /// This route alone reads a body of up to `most` bytes.
    fn taking(self, most: usize) -> Route {
        Route {
            spec: self.spec,
            handler: self.handler.layer(DefaultBodyLimit::max(most)),
        }
    }
}

/// The shipped routes with their handlers.
fn shipped() -> Vec<Route> {
    use RouteClass::{CliClass, Exchange, Page, UiClass};
    vec![
        // Story 5.1: the built UI, embedded (assets.rs); a later story's
        // page is one more line here and one in web/src/app/routes.tsx.
        Route::read("/", Page, assets::index),
        Route::read("/assets/{file}", Page, assets::asset),
        // Story 5.20: the held-project page (web/src/pages/HoldPage.tsx).
        Route::read("/hold", Page, assets::index),
        // Story 5.3: Settings › History (web/src/pages/HistoryPage.tsx).
        Route::read("/settings/history", Page, assets::index),
        // Story 5.5a: Models & Costs.
        Route::read("/models", Page, assets::index),
        // Epic org-seats-ui story 7 (web/src/pages/WorkflowsPage.tsx).
        Route::read("/workflows", Page, assets::index),
        Route::change("/api/v1/session", Exchange, session),
        Route::change("/api/v1/pair", Exchange, pair),
        Route::read("/api/v1/health", CliClass, health),
        Route::read("/api/v1/runs", CliClass, runs::list),
        Route::read("/api/v1/runs/{id}", CliClass, runs::one),
        // Story 4.1 (owner answer 5): a run start with an idempotency key,
        // by the CLI token or (epic org-seats-ui story 7; owner,
        // 2026-12-29) the app's Run now.
        Route::change("/api/v1/runs", CliClass, runs::start),
        // Epic org-seats-ui story 7: the Workflows list with its estimates.
        Route::read("/api/v1/workflows", CliClass, crate::workflows::list),
        // Story 4.1 (AD-18): the schedules, read only.
        Route::read("/api/v1/schedules", CliClass, runs::schedules),
        // Story 4.3 (AD-8, AD-15): a person pauses or resumes one schedule.
        Route::change(
            "/api/v1/schedules/{id}/pause",
            CliClass,
            runs::pause_schedule,
        ),
        Route::change(
            "/api/v1/schedules/{id}/resume",
            CliClass,
            runs::resume_schedule,
        ),
        // Story 4.4 (R6, AD-20): Stop everything, persisted; its release
        // is a session's only (the handler refuses the CLI token).
        // Story 5.6 (DR-248): the read says what a stop would end.
        Route::read("/api/v1/stop", CliClass, stop::state),
        Route::change("/api/v1/stop", CliClass, stop::stop),
        Route::change("/api/v1/stop/release", CliClass, stop::release),
        // Story 4.1, Q8 addendum: the open notices, read only.
        Route::read("/api/v1/notices", CliClass, runs::notices),
        // Story 4.2 (AD-9): every cap's meter and the 80% alerts, read only.
        Route::read("/api/v1/budgets", CliClass, crate::costs::budgets),
        // Story 5.6 (R11): the Costs view, read only.
        Route::read("/api/v1/costs", CliClass, crate::costs::costs),
        // Story 5.1 (AD-14): the company name and teams, read only.
        Route::read("/api/v1/org", CliClass, crate::org::get),
        // Story 12.1 (AD-39): the Sources. A test and a load make requests
        // to websites, so they are a person's in the UI.
        Route::read("/api/v1/sources", CliClass, sources::list),
        Route::change("/api/v1/sources/{id}/test", UiClass, sources::test),
        Route::change("/api/v1/sources/{id}/load", UiClass, sources::load),
        // Story 4.32 (AD-39): a Local Repository Source's drop folder.
        Route::read("/api/v1/sources/{id}/status", CliClass, sources::status),
        // Story 4.32 (owner, 2026-12-14): releasing held files is a
        // person's, on an interactive terminal only: refused here to every
        // caller, the CLI token and a session alike.
        Route::change(
            "/api/v1/sources/{id}/retry-held",
            CliClass,
            sources::retry_held,
        ),
        Route::read(EVENTS_PATH, CliClass, event_stream),
        // Story 3.17 (AD-43): the lineage of a document version, Inbox item,
        // run or step run, computed from the journal on read.
        Route::read("/api/v1/lineage/{kind}/{id}", CliClass, lineage::one),
        // Story 3.4: the Inbox. Reads are CLI class; a resolve is UI class
        // (Question 4, owner-approved 2026-11-24): the CLI token alone
        // resolves nothing.
        Route::read("/api/v1/inbox", CliClass, inbox::list),
        Route::read("/api/v1/inbox/{id}", CliClass, inbox::one),
        Route::change("/api/v1/inbox/{id}/resolve", UiClass, inbox::resolve),
        // Story 4.33a: a person's re-proposal of a Proposal, UI class.
        Route::change("/api/v1/inbox/{id}/repropose", UiClass, inbox::repropose),
        // Story 4.33b: Undo of an applied Proposal (two calls, the confirm
        // token) and "Start my own edit from this" (writes nothing).
        Route::change("/api/v1/inbox/{id}/undo-apply", UiClass, inbox::undo_apply),
        Route::change(
            "/api/v1/inbox/{id}/own-edit",
            UiClass,
            crate::proposal::own_edit,
        ),
        // Story 4.18a (AD-15, AD-16): a person takes outside config changes
        // in (two calls and the confirm token when they widen), UI class;
        // the hold, a read.
        Route::change("/api/v1/config/reload", UiClass, crate::reload::reload),
        Route::read("/api/v1/config/hold", CliClass, crate::reload::hold),
        // Story 5.33 (AD-7, AD-15): the files from an earlier version of the
        // app, and a person's update of them.
        Route::read(
            "/api/v1/config/updates",
            CliClass,
            crate::config_update::read,
        ),
        Route::change(
            "/api/v1/config/update",
            UiClass,
            crate::config_update::update,
        ),
        // Story 5.3 (AD-15): the seat sheet. Reads are CLI class; every
        // write (edit, undo, redo, restore) is UI class, the owner's.
        Route::read("/api/v1/seats/{id}", CliClass, crate::config_edit::seat),
        Route::read(
            "/api/v1/config/history",
            CliClass,
            crate::config_edit::history,
        ),
        Route::read(
            "/api/v1/config/outside",
            CliClass,
            crate::config_edit::outside,
        ),
        Route::change("/api/v1/config/edit", UiClass, crate::config_edit::edit),
        Route::change("/api/v1/config/undo", UiClass, crate::config_edit::undo),
        Route::change("/api/v1/config/redo", UiClass, crate::config_edit::redo),
        Route::change(
            "/api/v1/config/restore",
            UiClass,
            crate::config_edit::restore,
        ),
        // Story 5.8 (R7, R8, AD-15): a CEO goal and a guidance note in
        // company.yaml, the owner's writes.
        Route::change("/api/v1/config/goal", UiClass, crate::config_edit::goal),
        Route::change(
            "/api/v1/config/guidance",
            UiClass,
            crate::config_edit::guidance,
        ),
        // Story 4.11b: import Proposals, applied from the UI class only.
        Route::read("/api/v1/imports", CliClass, crate::import::list),
        Route::change("/api/v1/imports/{id}/apply", UiClass, crate::import::apply),
        // Epic org-seats-ui story 11 (AD-13, AD-15, AD-38): a zip opened in
        // the app, and the import it recorded read again.
        Route::change(
            "/api/v1/imports/zip/{name}",
            UiClass,
            crate::import::open_zip,
        )
        .taking(crate::import::LARGEST_ZIP),
        Route::read("/api/v1/imports/{id}", UiClass, crate::import::review),
        // Story 4.14 (AD-13): `agentic open`, the CLI token only (a session
        // is refused in the handler); the server opens the browser itself.
        Route::change(wizard::OPEN_PATH, CliClass, crate::open::open),
        // Story 5.5a (AD-15, AD-17): this Mac's Accounts. The read is UI
        // class too: a card holds the masked key.
        Route::read("/api/v1/accounts", UiClass, crate::accounts::list),
        Route::change("/api/v1/accounts/add", UiClass, crate::accounts::add),
        Route::change("/api/v1/accounts/remove", UiClass, crate::accounts::remove),
        // Story 5.21 (AD-15 Key replacement).
        Route::change(
            "/api/v1/accounts/replace-key",
            UiClass,
            crate::accounts::replace_key,
        ),
        // Story 5.5b (AD-15 Change, Migrate while the project is open).
        Route::change("/api/v1/accounts/change", UiClass, crate::accounts::change),
        Route::change(
            "/api/v1/accounts/migrate",
            UiClass,
            crate::accounts::migrate,
        ),
        // Story 5.24 (AD-15): asks one keyless Account's server.
        Route::read(
            "/api/v1/accounts/{id}/health",
            UiClass,
            crate::accounts::health,
        ),
        // Story 5.4 (AD-15, AD-31): the seat's Account › Model picker and
        // "Test this model". The read asks this Mac's local servers.
        Route::read("/api/v1/seats/{id}/models", UiClass, crate::models::models),
        Route::change("/api/v1/seats/{id}/model", UiClass, crate::models::set),
        Route::read(
            "/api/v1/seats/{id}/access",
            UiClass,
            crate::seat_access::access,
        ),
        Route::change(
            "/api/v1/seats/{id}/access",
            UiClass,
            crate::seat_access::set,
        ),
        // Story 5.17 (AD-30, AD-35): the copy of a reference file, sent as
        // its own bytes, and links pasted into a drop folder of the seat's.
        Route::change(
            "/api/v1/seats/{id}/reference/{name}",
            UiClass,
            crate::seat_access::keep_file,
        )
        .taking(crate::seat_access::LARGEST_FILE),
        Route::change(
            "/api/v1/seats/{id}/links",
            UiClass,
            crate::seat_access::paste_links,
        ),
        // Story 5.10 (R3, R23, AD-15): seats and teams added, moved and
        // removed on the org chart, the owner's alone.
        Route::read("/api/v1/roles", UiClass, crate::org_change::roles),
        Route::read(
            "/api/v1/roles/{id}/models",
            UiClass,
            crate::org_change::models,
        ),
        Route::read(
            "/api/v1/seats/{id}/removal",
            UiClass,
            crate::org_change::removal,
        ),
        Route::change("/api/v1/org/change", UiClass, crate::org_change::change),
        Route::change(
            "/api/v1/seats/{id}/test-model",
            UiClass,
            crate::models::test,
        ),
        // Story 5.16 (AD-32): whether a project is open, and the first-run
        // wizard: its step, its create and a later step done.
        Route::read(wizard::STATUS_PATH, CliClass, wizard::status),
        Route::read(wizard::WIZARD_PATH, UiClass, wizard::wizard),
        Route::change(wizard::COMPANY_PATH, UiClass, wizard::company),
        Route::change(wizard::COMPLETE_PATH, UiClass, wizard::complete),
        // Story 5.19 (AD-15, AD-32): a person's decision on a project that
        // stays closed, and the open report's `.gitignore` line.
        Route::change(decide::CHECK_PATH, UiClass, decide::check),
        Route::change(decide::DECIDE_PATH, UiClass, decide::decide),
        Route::read(decide::IGNORE_PATH, UiClass, decide::ignore),
        Route::change(decide::IGNORE_PATH, UiClass, decide::add_ignore),
    ]
}

/// The shipped route table.
pub fn route_table() -> Vec<RouteSpec> {
    shipped().into_iter().map(|r| r.spec).collect()
}

/// The shipped router.
pub fn router(state: AppState) -> Router {
    build(state, Vec::new())
}

/// The router of the shipped routes plus `extra` (the test-only fixture
/// route, through `router_with_fixture`), behind the one guard.
pub(crate) fn build(state: AppState, extra: Vec<Route>) -> Router {
    let mut all = shipped();
    all.extend(extra);
    let table: Arc<Vec<RouteSpec>> = Arc::new(all.iter().map(|r| r.spec.clone()).collect());
    let mut router = Router::new();
    for r in all {
        router = router.route(&r.spec.path, r.handler);
    }
    router
        .fallback(|| async { envelope::not_found() })
        .method_not_allowed_fallback(|| async { envelope::method_not_allowed() })
        .layer(middleware::from_fn_with_state(
            Guard {
                app: state.clone(),
                table,
            },
            guard::guard,
        ))
        .with_state(state)
}

async fn health() -> Response {
    envelope::json(StatusCode::OK, &serde_json::json!({ "ok": true }))
}

/// The session both exchanges open: the `am_s_<port>` cookie (HttpOnly,
/// SameSite=Strict, Path=/) and `{csrf}` in the body.
fn opened(state: &AppState) -> Response {
    let (sid, csrf) = state.open_session();
    tracing::info!(port = state.port(), "session opened");
    let cookie = format!(
        "{}={}; HttpOnly; SameSite=Strict; Path=/",
        state.cookie_name(),
        sid
    );
    Response::builder()
        .status(StatusCode::OK)
        .header(header::SET_COOKIE, cookie)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(serde_json::json!({ "csrf": csrf }).to_string()))
        .unwrap_or_else(|_| envelope::internal())
}

const BAD_EXCHANGE: &str = "The body must be JSON {\"code\": \"<code>\"}.";

/// `POST /api/v1/session {code}`: the launch code for a session.
async fn session(State(state): State<AppState>, body: Bytes) -> Response {
    let Ok(SessionBody { code }) = serde_json::from_slice::<SessionBody>(&body) else {
        return envelope::bad_request(BAD_EXCHANGE);
    };
    if !state.take_launch_code(&code) {
        tracing::info!(port = state.port(), "a launch code exchange was refused");
        return envelope::launch_code_invalid();
    }
    opened(&state)
}

/// `POST /api/v1/pair {code}`: the terminal pairing code for a session.
/// Only an attempt with a well-formed body counts.
async fn pair(State(state): State<AppState>, body: Bytes) -> Response {
    let Ok(PairBody { code }) = serde_json::from_slice::<PairBody>(&body) else {
        return envelope::bad_request(BAD_EXCHANGE);
    };
    let now = state.now();
    let outcome = state.auth().pairing.attempt(&code, now);
    match outcome {
        Attempt::Paired => opened(&state),
        Attempt::Invalid => {
            tracing::info!(port = state.port(), "a pairing attempt was refused");
            envelope::pairing_code_invalid()
        }
        Attempt::RateLimited => envelope::pairing_rate_limited(),
        Attempt::Locked => envelope::pairing_locked(),
    }
}

/// `since=<seq>` from the query: `Ok(None)` when absent.
fn since(query: Option<&str>) -> Result<Option<u64>, ()> {
    let Some(q) = query else {
        return Ok(None);
    };
    for kv in q.split('&') {
        if let Some(v) = kv.strip_prefix("since=") {
            return v.parse::<u64>().map(Some).map_err(|_| ());
        }
    }
    Ok(None)
}

/// `GET /api/v1/events[?since=<seq>]`: the upgrade (the guard has checked
/// the session's subprotocol, or the CLI token).
async fn event_stream(State(state): State<AppState>, req: Request) -> Response {
    let Ok(since) = since(req.uri().query()) else {
        return envelope::bad_request("`since` must be a whole number (an event's seq).");
    };
    let authed = req.extensions().get::<Authed>().cloned();
    let (mut parts, _) = req.into_parts();
    let Ok(ws) = WebSocketUpgrade::from_request_parts(&mut parts, &state).await else {
        return envelope::upgrade_required();
    };
    let (ws, sid) = match authed {
        Some(Authed::Session { sid, csrf }) => (
            ws.protocols([format!("{WS_PROTOCOL_PREFIX}{csrf}")]),
            Some(sid),
        ),
        Some(Authed::Token) => (ws, None),
        None => return envelope::internal(),
    };
    let log = state.events();
    // Story 4.3: a session's socket also carries its private frames.
    let private = sid.map(|sid| (state.clone(), sid));
    ws.on_upgrade(move |socket| events::stream(socket, log, since, private))
}
