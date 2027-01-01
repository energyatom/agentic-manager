//! Trust test (story 5.48; AD-15, AD-38; DR-577, owner, 2026-12-30): a seat's
//! first skill gives it the tool that reads skill files. Detaching its only
//! skill takes that tool away in one call; the Undo gives it back, so it
//! takes the two calls and the single-use token of any other widening: not
//! refused, and never written without them. Through the real routes, desks
//! and config writer.
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "support/account_card.rs"]
mod card;
#[path = "support/egress.rs"]
mod net;
#[path = "support/rule_12.rs"]
mod rule12;
#[path = "support/server.rs"]
mod server;

use std::sync::{Arc, Mutex};

use am_app::access_desk::{AccessDeskParts, desk};
use am_app::config_edit;
use am_app::runtime::Opened;
use am_domain::Clock;
use am_server::{AppState, bind, router, serve_router};
use am_testkit::{FakeClock, FakeSecretStore};
use card::{Browser, Card, with};
use rule12::{Env, Recording};
use serde_json::{Value, json};
use server::{Resp, T0, secs};

const ACCESS: &str = "/api/v1/seats/alpha/access";
const UNDO: &str = "/api/v1/config/undo";
const REDO: &str = "/api/v1/config/redo";
const RESTORE: &str = "/api/v1/config/restore";
const TOOL: &str = "read_skill_file";

struct Rig {
    env: Env,
    opened: Opened,
    app: Card,
}

/// Seat alpha with `skills` attached, of the project's two.
async fn rig(skills: &[&str]) -> Rig {
    let env = rule12::env();
    for id in ["first", "second"] {
        let folder = env.root.join("skills").join(id);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(
            folder.join("SKILL.md"),
            format!("---\nname: {id}\ndescription: Says how.\nlicense: MIT\n---\nWrite so.\n"),
        )
        .unwrap();
    }
    let list: String = skills.iter().map(|id| format!("  - {id}\n")).collect();
    std::fs::write(
        env.root.join("seats/alpha.md"),
        format!(
            "---\nschema_version: 2\nname: Alpha\nrole: Analyst\nteam: core\nskills:\n{list}---\nDo the work.\n"
        ),
    )
    .unwrap();
    let opened = env.open();
    let store = Arc::new(opened.store.handle());
    let editor = config_edit::open_on_this_mac(&env.places, &env.root, &store);
    let clock = FakeClock::at(T0);
    let (listener, port) = bind(0).await.unwrap();
    let state = AppState::builder(port)
        .clock(clock.clone() as Arc<dyn Clock>)
        .config_editor(editor.clone())
        .access_desk(desk(AccessDeskParts {
            places: env.places.clone(),
            root: env.root.clone(),
            store,
            editor,
        }))
        .build();
    let app = router(state.clone());
    tokio::spawn(async move {
        let _ = serve_router(listener, app, std::future::pending()).await;
    });
    let app = Card {
        port,
        state,
        clock,
        store: Recording::new(&FakeSecretStore::new()),
        seen: Mutex::new(Vec::new()),
    };
    Rig { env, opened, app }
}

fn token(token: &str) -> Value {
    json!({ "confirmToken": token })
}

impl Rig {
    fn file(&self) -> Vec<u8> {
        std::fs::read(self.env.root.join("seats/alpha.md")).unwrap()
    }

    /// Whether the seat has the tool, as the config is loaded.
    fn has_tool(&self) -> bool {
        let loaded = am_config::load(&self.env.root).unwrap().snapshot.unwrap();
        loaded.seats()["alpha"].grants.contains(TOOL)
    }

    /// How many audit entries of `action` there are.
    fn audited(&self, action: &str) -> usize {
        let mut out = Vec::new();
        let reader = self.opened.store.handle().reader().unwrap();
        reader.export_audit_jsonl(&mut out).unwrap();
        String::from_utf8(out)
            .unwrap()
            .lines()
            .filter(|l| l.contains(&format!("\"{action}\"")))
            .count()
    }

    async fn json(&self, me: &Browser, path: &str) -> Value {
        let r = self.app.get(me, path).await;
        assert_eq!(r.status, 200, "{}", r.body);
        serde_json::from_str(&r.body).unwrap()
    }

    /// The History entries, newest first.
    async fn history(&self, me: &Browser) -> Vec<Value> {
        let all = self.json(me, "/api/v1/config/history").await;
        all["entries"].as_array().unwrap().clone()
    }

    /// The body that attaches or detaches `skill`, of the file as it is now.
    async fn skill(&self, me: &Browser, skill: &str, on: bool) -> Value {
        json!({
            "changes": [{ "kind": "skill", "skill": skill, "on": on }],
            "beforeSha256": self.json(me, ACCESS).await["beforeSha256"],
        })
    }

    /// Detaches `skill`, which is one call.
    async fn detach(&self, me: &Browser, skill: &str) {
        let body = self.skill(me, skill, false).await;
        let r = self.app.post(me, ACCESS, &body).await;
        assert_eq!(r.status, 200, "{}", r.body);
    }
}

fn not_confirmed(r: &Resp, why: &str) {
    assert_eq!(r.status, 403, "{why}: {}", r.body);
    assert!(
        r.body.contains("confirm-token-invalid"),
        "{why}: {}",
        r.body
    );
}

#[tokio::test]
async fn undo_of_detaching_the_only_skill_is_confirmed_and_written_once() {
    let r = rig(&["first"]).await;
    let mut me = r.app.browser().await;
    let attached = r.file();
    assert!(r.has_tool());
    r.detach(&me, "first").await;
    let detached = r.file();
    assert!(!r.has_tool());
    let entries = r.history(&me).await.len();

    // Call 1 names the tool, as untrusted text, and writes nothing; so does
    // a second call 1, after a person kept the access as it is: that edit is
    // still the next one to undo.
    let mut last = String::new();
    for _ in 0..2 {
        let (first, issued) = r.app.ask(&mut me, UNDO, &json!({})).await;
        let first: Value = serde_json::from_str(&first.body).unwrap();
        let shown = first["preview"]["widenings"].as_array().unwrap();
        assert_eq!(shown.len(), 1, "{first}");
        assert!(shown[0]["text"].as_str().unwrap().contains(TOOL));
        assert_eq!(shown[0]["untrusted"], true);
        assert_eq!(r.file(), detached);
        last = issued;
    }
    assert_eq!(r.history(&me).await.len(), entries);
    assert_eq!(r.audited("config.undone"), 0);

    // The yes puts the skill back, once, with one entry of each kind.
    let yes = r.app.post(&me, UNDO, &token(&last)).await;
    assert_eq!(yes.status, 200, "{}", yes.body);
    assert_eq!(r.file(), attached);
    assert!(r.has_tool());
    let now = r.history(&me).await;
    assert_eq!(now.len(), entries + 1);
    assert_eq!(r.audited("config.undone"), 1);
    not_confirmed(&r.app.post(&me, UNDO, &token(&last)).await, "used");
    assert_eq!(r.file(), attached);

    // Redo takes the tool away again, so it is one call; its Undo asks again.
    let redo = r.app.post(&me, REDO, &json!({})).await;
    assert_eq!(redo.status, 200, "{}", redo.body);
    assert_eq!(r.file(), detached);
    r.app.ask(&mut me, UNDO, &json!({})).await;
    assert_eq!(r.file(), detached);
}

#[tokio::test]
async fn no_other_token_gives_the_skill_file_tool_back() {
    let r = rig(&["first"]).await;
    let mut me = r.app.browser().await;
    r.detach(&me, "first").await;
    let detached = r.file();
    let entries = r.history(&me).await.len();

    // Expired.
    let (_, old) = r.app.ask(&mut me, UNDO, &json!({})).await;
    r.app.clock.advance(secs(121));
    not_confirmed(&r.app.post(&me, UNDO, &token(&old)).await, "expired");

    // Another session's; it is used up by the try.
    let mut other = r.app.browser().await;
    let (_, theirs) = r.app.ask(&mut other, UNDO, &json!({})).await;
    not_confirmed(&r.app.post(&me, UNDO, &token(&theirs)).await, "foreign");
    not_confirmed(&r.app.post(&other, UNDO, &token(&theirs)).await, "burnt");

    // Another change's, though it gives the same tool: attaching the skill.
    let attach = r.skill(&me, "first", true).await;
    let (_, attaching) = r.app.ask(&mut me, ACCESS, &attach).await;
    not_confirmed(&r.app.post(&me, UNDO, &token(&attaching)).await, "attach");
    let again = r
        .app
        .post(&me, ACCESS, &with(attach, token(&attaching)))
        .await;
    not_confirmed(&again, "burnt by the Undo");

    // Made up, and the CLI's own token with no session.
    let made_up = "0".repeat(64);
    not_confirmed(&r.app.post(&me, UNDO, &token(&made_up)).await, "made up");
    assert_ne!(r.app.cli(UNDO, &json!({})).await.status, 200);
    assert_eq!(r.file(), detached);
    assert_eq!(r.history(&me).await.len(), entries);

    // A Restore that widens is refused, as before this story.
    let entry = r.history(&me).await[0]["id"].clone();
    let undone = r.app.ask(&mut me, UNDO, &json!({})).await.1;
    let yes = r.app.post(&me, UNDO, &token(&undone)).await;
    assert_eq!(yes.status, 200, "{}", yes.body);
    let back = r.history(&me).await[0]["id"].clone();
    let down = r.app.post(&me, RESTORE, &json!({ "entryId": entry })).await;
    assert_eq!(down.status, 200, "{}", down.body);
    assert_eq!(r.file(), detached);
    let up = r.app.post(&me, RESTORE, &json!({ "entryId": back })).await;
    assert_eq!(up.status, 403, "{}", up.body);
    assert_eq!(r.file(), detached);
    assert_eq!(r.history(&me).await.len(), entries + 2);
}

#[tokio::test]
async fn undo_of_detaching_one_of_two_skills_is_one_call() {
    let r = rig(&["first", "second"]).await;
    let me = r.app.browser().await;
    let both = r.file();
    r.detach(&me, "second").await;
    assert!(r.has_tool() && r.file() != both);
    let undone = r.app.post(&me, UNDO, &json!({})).await;
    assert_eq!(undone.status, 200, "{}", undone.body);
    assert_eq!(r.file(), both);
}
