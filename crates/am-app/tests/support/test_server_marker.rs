//! Story 5.5a: the one line only the browser tests' server holds, and the one
//! scan for it. `agentic` is scanned in am-app's `no_test_server.rs`, and
//! `agentic-e2e` in am-e2e's, with this same function. Pulled in with
//! `#[path]`.

use std::path::Path;

/// The line `agentic-e2e` prints when it starts, exactly.
pub const MARKER: &str = "AGENTIC E2E TEST SERVER: keys in memory, answers from a file";

/// Whether `bytes` hold the marker.
pub fn holds_marker(bytes: &[u8]) -> bool {
    let marker = MARKER.as_bytes();
    bytes.windows(marker.len()).any(|w| w == marker)
}

/// Whether the built program at `path` holds the marker.
pub fn program_holds_marker(path: &Path) -> bool {
    let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    assert!(bytes.len() > 1_000_000, "{} is a program", path.display());
    holds_marker(&bytes)
}
