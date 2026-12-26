//! The one guard (AD-13, AD-15) on every request, the WebSocket upgrade
//! included, in this order:
//!
//! 1. Host exactly `127.0.0.1:<port>` or `localhost:<port>` (and an
//!    absolute-form target naming one of them), else 403
//!    `host-not-allowed` before anything else (DNS rebinding);
//! 2. an Origin, when present, must be the served origin, else 403
//!    `origin-not-allowed`;
//! 3. the route table: an unknown path is 404 `not-found`, a method not
//!    declared for it 405 `method-not-allowed` (HEAD only where GET is
//!    declared on a read);
//! 4. the route's class:
//!    - `Page`: nothing more;
//!    - `Exchange`: a present Origin (403 `origin-required`);
//!    - `X-AM-CLI-Token` present: no Origin (403 `cli-token-with-origin`),
//!      not a UI-class route (403 `ui-class-only`), this launch's value
//!      (401 `cli-token-invalid`);
//!    - the session: a non-GET request or an upgrade needs an Origin (403
//!      `origin-required`); the `am_s_<port>` cookie names a session (401
//!      `session-required`); the `X-AM-CSRF` header, or on the upgrade the
//!      `am.csrf.<value>` subprotocol, matches (403 `csrf-required`);
//! 5. with no project open yet (story 5.16), a session or CLI route that
//!    waits for one is 409 `project_not_open`.
//!
//! Every refusal is the envelope; no response carries a CORS header.

use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, header};
use axum::middleware::Next;
use axum::response::Response;

use crate::envelope;
use crate::routes::{RouteClass, RouteSpec};
use crate::secret::ct_eq;
use crate::state::AppState;
use crate::{CLI_TOKEN_HEADER, CSRF_HEADER, WS_PROTOCOL_PREFIX};

/// How a request was authenticated, for the handler (the event stream
/// echoes the session's subprotocol). `Debug` is not derived: it holds the
/// CSRF value.
#[derive(Clone)]
pub(crate) enum Authed {
    /// Story 4.3: with the session's id, for its private frames.
    Session {
        sid: String,
        csrf: String,
    },
    Token,
}

#[derive(Clone)]
pub(crate) struct Guard {
    pub(crate) app: AppState,
    pub(crate) table: Arc<Vec<RouteSpec>>,
}

/// A refusal: the envelope it answers (a small value, built on use).
type Refused = fn() -> Response;

pub(crate) async fn guard(State(g): State<Guard>, mut req: Request, next: Next) -> Response {
    // Story 4.3: the declared state-changing route the request reaches, for
    // the audit of the guard's refusal (its template, never the path sent).
    let changing = lookup(&g.table, req.method(), req.uri().path())
        .ok()
        .filter(|s| s.changes_state)
        .map(|s| (s.method.to_string(), s.path.clone()));
    let resp = match check(&g, &mut req) {
        Ok(()) => next.run(req).await,
        Err(refusal) => {
            let resp = refusal();
            // Review: a confirm token presented on a refused resolve is
            // consumed too (any presentation of its value burns it).
            if changing
                .as_ref()
                .is_some_and(|(m, r)| m == "POST" && r == "/api/v1/inbox/{id}/resolve")
            {
                burn_presented(&g.app, req).await;
            }
            if let Some((method, route)) = changing {
                let code = resp
                    .extensions()
                    .get::<envelope::RefusalCode>()
                    .map(|c| c.0.clone())
                    .unwrap_or_else(|| format!("status-{}", resp.status().as_u16()));
                record_refusal(&g.app, method, route, code).await;
            }
            resp
        }
    };
    finish(&g.app, resp)
}

/// The `confirmToken` a refused resolve's body carries, burned; the body
/// is read up to 64 KiB, and one that is larger or not JSON burns nothing.
async fn burn_presented(app: &AppState, req: Request) {
    let Ok(bytes) = axum::body::to_bytes(req.into_body(), 64 * 1024).await else {
        return;
    };
    burn_in(app, &bytes);
}

/// Burns the `confirmToken` a body carries, read as plain JSON (a body
/// that is not JSON, or has none, burns nothing).
pub(crate) fn burn_in(app: &AppState, bytes: &[u8]) {
    let token = serde_json::from_slice::<serde_json::Value>(bytes)
        .ok()
        .and_then(|v| v.get("confirmToken")?.as_str().map(str::to_string));
    if let Some(token) = token {
        app.confirm().burn(&token);
    }
}

/// Story 4.3 (AD-15, AD-25): a state-changing request the guard refused
/// (its class, its CLI token, its session or CSRF value; a Host or Origin
/// refusal is only logged) is
/// audited `api.refused` as the server, with its method, route and code
/// only (no header value), when a project's writer is open. A handler's own
/// refusal (a body, a state) is not: it is answered in words and writes
/// nothing, as before. A failed audit is
/// logged; the refusal stands.
async fn record_refusal(app: &AppState, method: String, route: String, code: String) {
    // Review: a Host or Origin refusal comes before any authentication and
    // any web page can repeat it, so it is logged, never written.
    if matches!(code.as_str(), "host-not-allowed" | "origin-not-allowed") {
        // Story 4.27 (DR-329): rate-limited, so a page cannot flood the log.
        let (log, missed) = app.refusal_log().take_line(app.now());
        if let Some(count) = missed {
            tracing::info!(
                count,
                "{count} more requests were refused before authentication and not logged"
            );
        }
        if log {
            tracing::info!(%method, %route, %code, "a request was refused before authentication");
        }
        return;
    }
    let Some(writer) = app.project_writer() else {
        return;
    };
    let done = tokio::task::spawn_blocking(move || {
        writer.exec(
            am_domain::Actor::System {
                component: "server".into(),
            },
            am_store::WriteCommand::RecordRefusal {
                method,
                path: route,
                code,
            },
        )
    })
    .await;
    if !matches!(done, Ok(Ok(()))) {
        tracing::warn!("a refused request could not be audited");
    }
}

/// Story 4.27 (DR-329): the most log lines a minute for requests refused
/// on their Host or Origin (the summary line included).
pub(crate) const REFUSAL_LINES_PER_MINUTE: usize = 10;

/// Story 4.27 (DR-329): the log-line budget of Host and Origin refusals,
/// per minute on the server's clock. The refusal itself never depends on
/// it; only whether a line is written.
#[derive(Default)]
pub(crate) struct RefusalLog {
    /// When the current minute began (none before the first refusal).
    window: Option<jiff::Timestamp>,
    /// Lines written in the current minute.
    lines: usize,
    /// Refusals not logged since the last summary.
    missed: u64,
}

impl RefusalLog {
    /// For one refusal at `now`: whether to log it, and the count of
    /// refusals not logged to report first (once, at the start of a new
    /// minute). A clock that stepped back starts a new minute.
    pub(crate) fn take_line(&mut self, now: jiff::Timestamp) -> (bool, Option<u64>) {
        let minute = jiff::SignedDuration::from_secs(60);
        let fresh = self
            .window
            .is_none_or(|w| now < w || now.duration_since(w) >= minute);
        let mut summary = None;
        if fresh {
            self.window = Some(now);
            self.lines = 0;
            if self.missed > 0 {
                summary = Some(std::mem::take(&mut self.missed));
                self.lines += 1;
            }
        }
        if self.lines < REFUSAL_LINES_PER_MINUTE {
            self.lines += 1;
            (true, summary)
        } else {
            self.missed += 1;
            (false, summary)
        }
    }
}

/// The declared route `req` reaches, or the 404 / 405 refusal.
fn lookup<'a>(
    table: &'a [RouteSpec],
    method: &Method,
    path: &str,
) -> Result<&'a RouteSpec, Refused> {
    let on_path: Vec<&RouteSpec> = table.iter().filter(|s| s.matches_path(path)).collect();
    if on_path.is_empty() {
        return Err(envelope::not_found);
    }
    if let Some(s) = on_path.iter().find(|s| s.method == method.as_str()) {
        return Ok(s);
    }
    if method == Method::HEAD
        && let Some(s) = on_path
            .iter()
            .find(|s| s.method == "GET" && !s.changes_state)
    {
        return Ok(s);
    }
    Err(envelope::method_not_allowed)
}

fn check(g: &Guard, req: &mut Request) -> Result<(), Refused> {
    let spec = authorised(g, req)?;
    // 5. The project (story 5.16, AD-32).
    let of_the_project = matches!(spec.class, RouteClass::UiClass | RouteClass::CliClass)
        && !crate::wizard::answers_pre_open(spec);
    if of_the_project && g.app.is_pre_open() {
        return Err(envelope::project_not_open);
    }
    Ok(())
}

/// Checks 1 to 4; the route the request may reach.
fn authorised<'g>(g: &'g Guard, req: &mut Request) -> Result<&'g RouteSpec, Refused> {
    let state = &g.app;
    let headers = req.headers();
    // 1. Host.
    if !state.host_ok(headers, req.uri()) {
        return Err(envelope::host_not_allowed);
    }
    // 2. Origin, when present.
    let mut origins = headers.get_all(header::ORIGIN).iter().peekable();
    let has_origin = origins.peek().is_some();
    for o in origins {
        if !o.to_str().is_ok_and(|o| state.origin_allowed(o)) {
            return Err(envelope::origin_not_allowed);
        }
    }
    // 3. The route.
    let spec = lookup(&g.table, req.method(), req.uri().path())?;
    // 4. The class.
    let is_upgrade = headers.contains_key(header::UPGRADE);
    let is_read = req.method() == Method::GET || req.method() == Method::HEAD;
    match spec.class {
        RouteClass::Page => return Ok(spec),
        RouteClass::Exchange => {
            return if has_origin {
                Ok(spec)
            } else {
                Err(envelope::origin_required)
            };
        }
        RouteClass::UiClass | RouteClass::CliClass => {}
    }
    if let Some(token) = headers.get(CLI_TOKEN_HEADER) {
        if has_origin {
            return Err(envelope::cli_token_with_origin);
        }
        if spec.class == RouteClass::UiClass {
            return Err(envelope::ui_class_only);
        }
        if !token.to_str().is_ok_and(|t| state.token_ok(t)) {
            return Err(envelope::cli_token_invalid);
        }
        req.extensions_mut().insert(Authed::Token);
        return Ok(spec);
    }
    if (!is_read || is_upgrade) && !has_origin {
        return Err(envelope::origin_required);
    }
    let Some((sid, csrf)) = state.session_of(headers) else {
        return Err(envelope::session_required);
    };
    let presented = if is_upgrade {
        offered_protocol(headers, &csrf)
    } else {
        headers
            .get(CSRF_HEADER)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| ct_eq(v, &csrf))
    };
    if !presented {
        return Err(envelope::csrf_required);
    }
    req.extensions_mut().insert(Authed::Session { sid, csrf });
    Ok(spec)
}

/// Whether the upgrade offers the `am.csrf.<csrf>` subprotocol.
fn offered_protocol(headers: &HeaderMap, csrf: &str) -> bool {
    let wanted = format!("{WS_PROTOCOL_PREFIX}{csrf}");
    headers
        .get_all(header::SEC_WEBSOCKET_PROTOCOL)
        .iter()
        .filter_map(|p| p.to_str().ok())
        .flat_map(|p| p.split(','))
        .any(|p| ct_eq(p.trim(), &wanted))
}

/// Security headers on every response; never a CORS header. Story 5.1 (R15,
/// AD-29) tightens the policy for the built UI: nothing is allowed by
/// default, scripts and styles come only from this origin (no inline, no
/// `eval`), there is no font, no remote image and no frame, and
/// `connect-src` is the loopback origin and its event socket only (named,
/// because WebKit has not always matched `ws:` against `'self'`).
fn finish(state: &AppState, mut resp: Response) -> Response {
    let h = resp.headers_mut();
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_str(&format!(
            "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; font-src 'none'; connect-src 'self' ws://127.0.0.1:{p} ws://localhost:{p}; base-uri 'none'; form-action 'none'; frame-ancestors 'none'; object-src 'none'",
            p = state.port()
        ))
        .unwrap_or(HeaderValue::from_static("default-src 'none'")),
    );
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}
