//! Story 4.18c (owner, 2026-12-17: PR 211 Q1, PR 217 Q1; AD-15):
//! `cleanup: delete` is confirmed only by typing the Source id at a
//! Reload. No consent an app write carries covers the `cleanup_delete`
//! widening: neither a Proposal's listed consent, even one listing exactly
//! that widening, nor a typed Account id.
//!
//! Written before the change.
#![forbid(unsafe_code)]

use am_domain::widening::{Widening, WideningConsent, WideningKind};

fn w(kind: WideningKind, subject: &str, value: &str) -> Widening {
    Widening {
        kind,
        file: format!("sources/{subject}.yaml"),
        subject: subject.into(),
        value: value.into(),
        sentence: format!(
            "Sets the Source {subject} to delete each dropped file permanently after its load, instead of moving it to drop-archive/."
        ),
    }
}

#[test]
fn no_app_write_consent_covers_cleanup_delete() {
    let delete = w(WideningKind::CleanupDelete, "drops", "delete");
    assert!(
        !WideningConsent::listed(std::slice::from_ref(&delete))
            .covers(std::slice::from_ref(&delete))
    );
    assert!(
        !WideningConsent::typed_account_ids(["drops".to_string()])
            .covers(std::slice::from_ref(&delete))
    );
    let other = w(WideningKind::SourceChanged, "drops", "owner");
    let both = vec![delete, other.clone()];
    assert!(!WideningConsent::listed(&both).covers(&both));
    assert!(
        WideningConsent::listed(std::slice::from_ref(&other)).covers(std::slice::from_ref(&other)),
        "every other kind is covered as before"
    );
}
