//! Story 4.18b (owner, 2026-12-17, PR 213's verify-only lows): the config
//! History intent steps are no public `WriteCommand`s. `BeginConfigIntent`
//! and `CommitConfigEntry` carry the `tracked_before_sha256` the approved
//! grant set follows, so only the store's own `ConfigHistory` sends them
//! (crate-private), and the seam-guard entries for `begin_intent` and
//! `commit_entry` stay the only doors. Written before the change.
#![forbid(unsafe_code)]

/// The variants of `pub enum WriteCommand` in the store's source.
fn public_commands() -> Vec<String> {
    let path = format!("{}/src/lib.rs", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(path).unwrap();
    let start = text.find("pub enum WriteCommand {").expect("the enum");
    let body = &text[start..];
    let end = body.find("\n}\n").unwrap();
    body[..end]
        .lines()
        .filter_map(|l| {
            let name = l.strip_prefix("    ")?;
            let first = name.chars().next()?;
            if !first.is_ascii_uppercase() {
                return None;
            }
            Some(name.split([' ', '{', ',', '(']).next().unwrap().to_string())
        })
        .collect()
}

#[test]
fn the_intent_steps_are_not_public_write_commands() {
    let got = public_commands();
    assert!(got.len() > 10, "the enum was read: {got:?}");
    // Review round 1 of PR 217 (item 5): the startup reconcile completes an
    // intent as a commit does, so it is crate-private too.
    for private in [
        "BeginConfigIntent",
        "CommitConfigEntry",
        "ReconcileConfigIntent",
    ] {
        assert!(
            !got.iter().any(|c| c == private),
            "{private} is still a public WriteCommand"
        );
    }
}
