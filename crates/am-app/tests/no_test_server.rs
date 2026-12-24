//! Story 5.5a: the browser tests' server (a Keychain in memory, answers from
//! a file) is am-e2e's own program, `agentic-e2e`, and nothing of it is in
//! `agentic`. This half needs `agentic`, which Cargo builds for am-app's tests
//! only; am-e2e's `no_test_server.rs` runs the same scan on `agentic-e2e`,
//! where it must find the marker. Written first.
#![forbid(unsafe_code)]

#[path = "support/test_server_marker.rs"]
mod test_server_marker;

use std::path::Path;

use test_server_marker::{MARKER, holds_marker, program_holds_marker};

#[test]
fn the_built_agentic_holds_no_test_server() {
    assert!(
        !program_holds_marker(Path::new(env!("CARGO_BIN_EXE_agentic"))),
        "`agentic` holds the test server's marker"
    );
}

/// The scan finds the marker at the start, in the middle and at the end of a
/// file, and not in one that holds only a part of it.
#[test]
fn the_scan_finds_a_planted_marker() {
    let filler: &[u8] = &[0; 4096];
    let marker = MARKER.as_bytes();
    for planted in [
        [marker, filler].concat(),
        [filler, marker, filler].concat(),
        [filler, marker].concat(),
    ] {
        assert!(holds_marker(&planted));
    }
    let part = [filler, &marker[..marker.len() - 1], filler].concat();
    assert!(!holds_marker(&part));
    assert!(!holds_marker(filler));
}
