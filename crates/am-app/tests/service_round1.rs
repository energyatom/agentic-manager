//! Story 4.14, review round 1 (L4, L5): two pure checks of `agentic
//! service` and `agentic open`, written before the functions exist.
//!
//! ```text
//! am_app::service::gui_domain(process_uid: Option<u32>, home_owner: Option<u32>) -> Result<String, String>
//! am_app::open_cli::parse_answer(raw: &[u8]) -> Result<(u16, String), String>
//! ```
#![forbid(unsafe_code)]

/// L4: the launchd domain is the process's own uid, and that uid must own
/// HOME (the folder LaunchAgents is under); otherwise refused.
#[test]
fn the_gui_domain_is_the_process_uid_and_it_must_own_home() {
    use am_app::service::gui_domain;
    assert_eq!(gui_domain(Some(501), Some(501)), Ok("gui/501".to_string()));
    let mismatch = gui_domain(Some(501), Some(0)).unwrap_err();
    assert!(mismatch.contains("does not own"), "{mismatch}");
    assert!(gui_domain(None, Some(501)).is_err());
    assert!(gui_domain(Some(501), None).is_err());
}

/// L5: the open command reads an answer only with a Content-Length that
/// its body matches; a chunked or length-less answer is refused.
#[test]
fn an_answer_is_read_only_with_a_content_length() {
    use am_app::open_cli::parse_answer;
    let ok = b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 13\r\n\r\n{\"opened\":1}\n";
    assert_eq!(parse_answer(ok), Ok((200, "{\"opened\":1}\n".to_string())));
    let chunked =
        b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\nd\r\n{\"opened\":1}\n\r\n0\r\n\r\n";
    assert!(parse_answer(chunked).is_err());
    let none = b"HTTP/1.1 200 OK\r\n\r\n{}";
    assert!(parse_answer(none).is_err());
    let short = b"HTTP/1.1 200 OK\r\ncontent-length: 50\r\n\r\n{}";
    assert!(parse_answer(short).is_err());
}
