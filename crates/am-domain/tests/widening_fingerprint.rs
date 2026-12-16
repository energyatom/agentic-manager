//! Story 4.17 (AD-15; part a), review round 2 (L2): the fingerprint a
//! Proposal's confirm token is bound to is injective: a separator inside
//! a field cannot make two different widening lists read the same.
//! Written before the fix.
#![forbid(unsafe_code)]

use am_domain::widening::{Widening, WideningKind, fingerprint};

fn w(subject: &str, value: &str, sentence: &str) -> Widening {
    Widening {
        kind: WideningKind::HostAdded,
        file: "seats/s.md".into(),
        subject: subject.into(),
        value: value.into(),
        sentence: sentence.into(),
    }
}

#[test]
fn fields_split_at_another_place_give_another_fingerprint() {
    let a = w("s\u{1f}x", "v", "");
    let b = w("s", "x\u{1f}v", "");
    assert_ne!(fingerprint(&[a]), fingerprint(&[b]));
}

#[test]
fn one_widening_holding_a_record_separator_is_not_two() {
    let d = w("s", "v", "t");
    let c = w(
        "s",
        "v",
        "t\u{1e}host_added\u{1f}seats/s.md\u{1f}s\u{1f}v\u{1f}t",
    );
    assert_ne!(fingerprint(&[c]), fingerprint(&[d.clone(), d]));
}
