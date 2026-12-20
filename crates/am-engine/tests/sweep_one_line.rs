//! Refactor sweep (epic 4 story 12): `am-engine` keeps one `one_line`, the
//! prompt's, and `schema.rs` calls it. The two bodies were identical
//! (hidden characters written as `\u{XXXX}`, then each newline and tab a
//! space), so the second copy is gone.
//!
//! Two checks. The words a finding carries are pinned as they were before
//! the sweep (these passed before it and must pass after), and the source
//! of `schema.rs` defines no `one_line` of its own.

use std::path::Path;

use am_engine::prompt::one_line;

#[test]
fn one_line_writes_hidden_characters_and_flattens_newlines_and_tabs() {
    assert_eq!(one_line("a\nb\tc"), "a b c");
    assert_eq!(one_line("x\u{202E}y"), "x\\u{202E}y");
    assert_eq!(one_line("x\u{200B}y"), "x\\u{200B}y");
    assert_eq!(one_line("plain words"), "plain words");
}

#[test]
fn schema_rs_has_no_one_line_of_its_own() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/schema.rs");
    let text = std::fs::read_to_string(&src).expect("schema.rs is readable");
    let own = text
        .lines()
        .any(|l| l.trim_start().starts_with("fn one_line("));
    assert!(
        !own,
        "schema.rs defines its own `one_line`: use `crate::prompt::one_line`"
    );
}
