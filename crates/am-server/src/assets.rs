//! Story 5.1 (R15, AD-14, AD-29): the built UI (`web/dist`, Vite's output),
//! embedded in the binary. The strict CSP (this origin and its event socket
//! only: no inline script or style, no remote font, image or script) and
//! the other security headers are on every response, in the guard's
//! `finish`. A folder with no `index.html` (a clone that has not built the
//! UI) is answered with the error envelope in words, never a blank page.

use axum::extract::Path;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use rust_embed::RustEmbed;

use crate::envelope;

#[derive(RustEmbed)]
#[folder = "../../web/dist"]
struct Dist;

/// What a built file's extension says it is; a name this does not know is
/// not served.
fn content_type(name: &str) -> Option<&'static str> {
    Some(match name.rsplit_once('.')?.1 {
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "svg" => "image/svg+xml",
        "html" => "text/html; charset=utf-8",
        _ => return None,
    })
}

fn file(data: Vec<u8>, kind: &'static str) -> Response {
    let mut response = (StatusCode::OK, data).into_response();
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(kind));
    response
}

/// `GET /`: the app's one page.
pub(crate) async fn index() -> Response {
    match Dist::get("index.html") {
        Some(page) => file(page.data.into_owned(), "text/html; charset=utf-8"),
        None => envelope::error(
            StatusCode::SERVICE_UNAVAILABLE,
            "ui-not-built",
            "this build of Agentic Manager has no app screen: its UI was not built",
            Some("run `just web-build`, then build and start `agentic serve` again"),
        ),
    }
}

/// `GET /assets/{file}`: one of Vite's hashed files. A name with a slash,
/// or one the build does not hold, is the not-found envelope.
pub(crate) async fn asset(Path(name): Path<String>) -> Response {
    if name.contains('/') || name.contains("..") {
        return envelope::not_found();
    }
    match (Dist::get(&format!("assets/{name}")), content_type(&name)) {
        (Some(found), Some(kind)) => file(found.data.into_owned(), kind),
        _ => envelope::not_found(),
    }
}
