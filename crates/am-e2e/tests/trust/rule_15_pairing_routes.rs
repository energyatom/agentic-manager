//! RULE-15 trust test (epic 4 story 13, DR-168; AD-13): no route issues or
//! shows a pairing code. am-app's `serve_job_control.rs` proves it on the
//! real binary in a terminal; this is the same sweep in the directory the
//! release gate runs, on the in-process server.
//!
//! With a code outstanding, every route of `am_server::route_table()` is
//! called, GET and POST, with the CLI token and with a session. No answer
//! holds the code or a code-shaped word, and the outstanding code still
//! pairs afterwards: a new one would have replaced it.
#![forbid(unsafe_code)]

#[path = "support/server.rs"]
mod support;

use support::*;

/// `{name}` segments get a run-id-shaped value.
fn filled(path: &str) -> String {
    path.split('/')
        .map(|seg| match seg.starts_with('{') {
            true => "019ab000-0000-7000-8000-000000000000",
            false => seg,
        })
        .collect::<Vec<_>>()
        .join("/")
}

#[tokio::test]
async fn no_route_issues_or_shows_a_pairing_code() {
    // The built page, served byte for byte, is the one body with other words.
    let page = std::fs::read_to_string(am_testkit::repo_root().join("web/dist/index.html")).ok();
    for project in [false, true] {
        let rig = match project {
            true => Rig::with_project().await,
            false => Rig::start().await,
        };
        let session = rig.sign_in().await;
        let code = rig.state.issue_pairing_code().unwrap();
        let code = code.expose().to_string();
        let table = am_server::route_table();
        assert!(table.iter().any(|r| r.path == PAIR), "the table is whole");
        let mut answered = 0;
        for spec in table {
            let path = filled(&spec.path);
            for method in ["GET", "POST"] {
                let body = if method == "POST" { "{}" } else { "" };
                let token = vec![(TOKEN_HEADER, rig.token())];
                let mut signed_in = session.auth();
                signed_in.push(("Origin", rig.origin()));
                for headers in [token, signed_in] {
                    let r = rig.send(method, &path, &headers, body).await;
                    assert_ne!(r.status, 0, "{method} {path}: no answer");
                    answered += 1;
                    assert!(
                        !r.text().contains(&code),
                        "{method} {path} shows the code:\n{}",
                        r.text()
                    );
                    let shown = match page.as_ref() == Some(&r.body) {
                        true => r.head.clone(),
                        false => r.text(),
                    };
                    assert_eq!(
                        base32_words(&shown),
                        Vec::<String>::new(),
                        "{method} {path}:\n{}",
                        r.text()
                    );
                }
            }
        }
        assert!(answered > 100, "only {answered} requests were answered");
        // Past the attempts the sweep itself made at the pairing route.
        rig.clock.advance(secs(1));
        let r = rig.exchange(PAIR, &code).await;
        assert_eq!(r.status, 200, "the code still pairs: {}", r.text());
    }
}
