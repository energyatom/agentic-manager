//! Story 12.2 trust test (AD-20, AD-39; DR-538): the stop mark on the
//! terminal and for a drop folder. `agentic sources` reads it before the
//! parser's self-test, which comes before the project is opened; a load of
//! files looks at it before it starts and before each file.
//!
//! Interfaces:
//! am_engine::sources::StopMark::now(&Store) -> Result<StopMark, String>
//! am_engine::sources::run_load(&Store, Actor, &SourceSpec, &LoadDeps, StopMark)
//! am_app::sources::stop_mark(&[String], &Places, &dyn Terminal) -> Asked
//! am_app::sources::Asked = Result<Option<StopMark>, String>
//! am_app::sources::sources_since(&[String], SourcesContext, Asked, out, err) -> i32
#![forbid(unsafe_code)]
#![cfg(unix)]

#[path = "support/egress.rs"]
mod egress;

#[path = "support/extract.rs"]
mod extract;

#[path = "support/drop.rs"]
mod drop_rig;

#[path = "support/web.rs"]
mod web;

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use am_app::sources::{SourcesContext, sources_since, stop_mark};
use am_domain::{
    Acquired, Acquisition, Actor, CleanupDone, CleanupPolicy, Connector, ExtractAs, ExtractRefused,
    Extracted, FileExtract, KeptCopy, LoadLimits, SourceSpec,
};
use am_engine::sources::{LoadDeps, StopMark, run_load};
use am_store::{Store, WriteCommand};
use am_testkit::{FakeProjectIdentity, FakeTerminal};
use web::*;

fn owner() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

fn press(store: &Store) {
    let stop = WriteCommand::SetGlobalStop { nonce: None };
    store.writer().exec(owner(), stop).unwrap();
}

#[tokio::test]
async fn a_stop_during_the_terminals_self_test_sends_nothing() {
    for verb in ["load", "test"] {
        let w = Web::new();
        w.transport.on(LIST, html(&page("listing.html")));
        let args: Vec<String> = [verb, "listing", "--project", &w.env.root.to_string_lossy()]
            .map(String::from)
            .to_vec();
        let mark = stop_mark(&args, &w.env.places, &FakeTerminal::new());
        assert!(matches!(mark, Ok(Some(_))), "the project was opened before");
        // The self-test runs here; another process presses the stop.
        press(&w.env.open().store.handle());
        let ctx = SourcesContext {
            places: w.env.places.clone(),
            identity: Arc::new(FakeProjectIdentity::new(drop_rig::HOST)),
            terminal: Box::new(FakeTerminal::new()),
            extract: Ok(drop_rig::isolated(&w.env.helper)),
            egress: egress_over(&w.transport),
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = sources_since(&args, ctx, mark, &mut out, &mut err).await;
        let err = String::from_utf8(err).unwrap();
        assert_eq!(code, 1, "{verb}: {err}");
        assert!(err.contains("Stop everything was pressed"), "{verb}: {err}");
        assert!(w.requested().is_empty(), "{verb}: {:?}", w.requested());
        assert!(w.env.reader().load_runs("listing").unwrap().is_empty());
        // The person's next one runs, while the stop holds (AD-20).
        assert_eq!(w.sources(&[verb, "listing"]).await.code, 0, "{verb}");
    }
}

/// A database that is there and cannot be read: no load, since a stop
/// could be missed. Away from a terminal nothing is read at all.
#[tokio::test]
async fn a_mark_that_cannot_be_read_refuses_the_load() {
    let w = Web::new();
    w.transport.on(LIST, html(&page("listing.html")));
    let args: Vec<String> = [
        "load",
        "listing",
        "--project",
        &w.env.root.to_string_lossy(),
    ]
    .map(String::from)
    .to_vec();
    let ctx = SourcesContext {
        places: w.env.places.clone(),
        identity: Arc::new(FakeProjectIdentity::new(drop_rig::HOST)),
        terminal: Box::new(FakeTerminal::new()),
        extract: Ok(drop_rig::isolated(&w.env.helper)),
        egress: egress_over(&w.transport),
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let unread = Err("canary".to_string());
    let code = sources_since(&args, ctx, unread, &mut out, &mut err).await;
    let err = String::from_utf8(err).unwrap();
    assert_eq!(code, 1, "{err}");
    assert!(err.contains("Stop everything"), "{err}");
    assert!(w.requested().is_empty());

    let db = w.env.layout.state_db();
    std::fs::write(&db, "not a database").unwrap();
    assert!(stop_mark(&args, &w.env.places, &FakeTerminal::new()).is_err());
    let away = FakeTerminal::piped();
    assert_eq!(stop_mark(&args, &w.env.places, &away), Ok(None));
}

/// A drop folder whose reader presses Stop everything at the `at`-th file.
struct Pressing {
    inner: Arc<dyn Connector>,
    store: Store,
    read: AtomicU32,
    at: u32,
}

impl Connector for Pressing {
    fn kind(&self) -> &'static str {
        self.inner.kind()
    }
    fn acquire(&self) -> Result<Acquisition, String> {
        self.inner.acquire()
    }
    fn read(&self, item: &Acquired, max: u64) -> Result<Vec<u8>, String> {
        if self.read.fetch_add(1, Ordering::SeqCst) + 1 == self.at {
            press(&self.store);
        }
        self.inner.read(item, max)
    }
    fn read_into(&self, item: &Acquired, out: &mut dyn std::io::Write) -> Result<(), String> {
        self.inner.read_into(item, out)
    }
    fn keep_copy(&self, item: &Acquired) -> Result<KeptCopy, String> {
        self.inner.keep_copy(item)
    }
    fn forget_copy(&self, copy: &KeptCopy) -> Result<(), String> {
        self.inner.forget_copy(copy)
    }
    fn cleanup(&self, item: &Acquired, policy: CleanupPolicy) -> Result<CleanupDone, String> {
        self.inner.cleanup(item, policy)
    }
}

/// Gives a file's bytes back as its text, with no child process.
struct AsText;

impl FileExtract for AsText {
    fn extract(
        &self,
        _how: ExtractAs,
        label: String,
        bytes: Vec<u8>,
    ) -> am_domain::BoxFuture<Result<Extracted, ExtractRefused>> {
        Box::pin(async move {
            Ok(Extracted {
                text: Some(am_domain::UntrustedData::text(
                    label,
                    String::from_utf8(bytes).unwrap(),
                )),
                notice: None,
            })
        })
    }
}

fn drops() -> SourceSpec {
    SourceSpec {
        id: "drops".into(),
        connector: "local-repository".into(),
        owner_seat: "keeper".into(),
        cleanup: CleanupPolicy::Keep,
        table_output: false,
        limits: LoadLimits::default(),
    }
}

fn deps(env: &drop_rig::Env, store: &Store, at: u32) -> LoadDeps {
    LoadDeps {
        connector: Arc::new(Pressing {
            inner: Arc::new(am_connectors::LocalRepository::new(&env.layout, "drops")),
            store: store.handle(),
            read: AtomicU32::new(0),
            at,
        }),
        extract: Arc::new(AsText),
        key: am_store::audit_key::AuditKey::open(&env.layout).unwrap(),
    }
}

#[tokio::test]
async fn a_stop_before_a_load_of_files_starts_it_not() {
    let env = drop_rig::Env::confirmed();
    env.put("drops", "a.txt", b"one");
    let opened = env.open();
    let store = opened.store.handle();
    let mark = StopMark::now(&store).unwrap();
    press(&store);
    let why = run_load(&store, owner(), &drops(), &deps(&env, &store, 0), mark)
        .await
        .unwrap_err();
    assert!(why.contains("Stop everything was pressed"), "{why}");
    assert!(env.reader().load_runs("drops").unwrap().is_empty());
}

/// The file being read is finished; the ones after it are left in place,
/// and the next load a person starts takes them.
#[tokio::test]
async fn a_stop_between_two_files_leaves_the_rest() {
    let env = drop_rig::Env::confirmed();
    for name in ["a.txt", "b.txt", "c.txt"] {
        env.put("drops", name, name.as_bytes());
    }
    let opened = env.open();
    let store = opened.store.handle();
    let mark = StopMark::now(&store).unwrap();
    let ended = run_load(&store, owner(), &drops(), &deps(&env, &store, 1), mark)
        .await
        .unwrap();
    assert_eq!(
        (ended.status.as_str(), ended.loaded, ended.left),
        ("failed", 1, 2),
        "{:?}",
        ended.lines
    );
    assert!(
        ended
            .lines
            .iter()
            .any(|l| l.contains("Stop everything was pressed")),
        "{:?}",
        ended.lines
    );

    let mark = StopMark::now(&store).unwrap();
    let next = run_load(&store, owner(), &drops(), &deps(&env, &store, 0), mark)
        .await
        .unwrap();
    assert_eq!((next.status.as_str(), next.loaded), ("succeeded", 2));

    // All three are kept in the folder. A stop with nothing else to load
    // left nothing: the load succeeded.
    env.put("drops", "a0.txt", b"a0");
    let mark = StopMark::now(&store).unwrap();
    let last = run_load(&store, owner(), &drops(), &deps(&env, &store, 1), mark)
        .await
        .unwrap();
    assert_eq!(
        (last.status.as_str(), last.loaded, last.left),
        ("succeeded", 1, 0),
        "{:?}",
        last.lines
    );
}
