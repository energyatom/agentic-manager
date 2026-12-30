//! Story 12.31 trust test (AD-20, AD-39, AD-47; DR-550): `agentic stop`
//! while `agentic sources load` or `agentic sources test` holds the project
//! in another process. It never says that nothing is running then. A load
//! that is ready for it is asked to stop, once and gracefully, and ends as
//! Stop everything ends one today; any other is named as still running, not
//! stopped, with how to stop it in its terminal.
//!
//! What a load or a test writes to its lock record, below the lines every
//! holder writes:
//!
//! ```text
//! role: load | test
//! source: <source id>
//! stoppable: yes          (only while it listens for `agentic stop`)
//! ```
//!
//! The other process is this test binary again ([`child_entry`]).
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

use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::sync::Arc;
use std::time::{Duration, Instant};

use am_app::cli::{StopContext, stop};
use am_app::runtime::Places;
use am_app::sources::SourcesContext;
use am_testkit::crash::CrashChild;
use am_testkit::{FakeProjectIdentity, FakeTerminal};
use drop_rig::{HOST, Ran};
use web::*;

const HOME: &str = "AM_E2E_STOP_LOAD_HOME";
const ROOT: &str = "AM_E2E_STOP_LOAD_ROOT";
const MARKER: &str = "AM_E2E_STOP_LOAD_MARKER";
const MODE: &str = "AM_E2E_STOP_LOAD_MODE";
const WITHIN: Duration = Duration::from_secs(60);
const SOURCE: &str = "pages3";
const NOTHING: &str = "nothing is running";

fn places_of(home: &Path) -> Places {
    Places::under(&home.join("Library/Application Support"), home)
}

/// Runs only inside the re-executed child; a no-op in a normal test run.
///
/// - `load:<n>` / `test:<n>`: `agentic sources <verb> pages3`, whose request
///   for page n is never answered (the marker is written when it is sent).
///   Its code, output and the pages it asked for go to `<marker>.done`.
/// - `ready:<n>`: `load:<n>`, held for a while (the marker) after it opened
///   the project and before its first request.
/// - `files:0`: `agentic sources load drops`, whose parser waits before each
///   file (the marker).
/// - `hold:<lines>`: holds the project with `lines` (`|` between them) added
///   to its lock record, or with a record that cannot be read
///   (`unreadable`); every SIGTERM is counted (`<marker>.sigterm`) and
///   ignored.
#[test]
fn child_entry() {
    let Ok(home) = std::env::var(HOME) else {
        return;
    };
    let root = PathBuf::from(std::env::var(ROOT).unwrap());
    let marker = PathBuf::from(std::env::var(MARKER).unwrap());
    let mode = std::env::var(MODE).unwrap();
    let places = places_of(Path::new(&home));
    let (what, rest) = mode.split_once(':').unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    if what == "hold" {
        rt.block_on(hold(&places, &root, &marker, rest));
        return;
    }
    let transport = egress::ScriptedTransport::new();
    transport.on(DOCS_ROBOTS, status(404));
    for n in 1..=3 {
        let body = format!("<title>Page {n}</title><p>Words");
        transport.on(&numbered(n), html(&body));
    }
    let held = numbered(rest.parse().unwrap());
    let _never = transport.hold(&held);
    let arrived = transport.arrival(&held);
    let (verb, source) = match what {
        "test" => ("test", SOURCE),
        "files" => ("load", "drops"),
        _ => ("load", SOURCE),
    };
    let args: Vec<String> = [verb, source, "--project", &root.to_string_lossy()]
        .map(String::from)
        .to_vec();
    let mut ctx = SourcesContext {
        places,
        identity: Arc::new(FakeProjectIdentity::new(HOST)),
        terminal: Box::new(FakeTerminal::new()),
        extract: Ok(drop_rig::isolated(&drop_rig::child())),
        egress: egress_over(&transport),
    };
    if what == "files" {
        ctx.extract = Ok(slow_parser(&marker));
    }
    if what == "ready" {
        let (egress, at) = (ctx.egress, marker.clone());
        ctx.egress = Arc::new(move |directory, secrets, audit| {
            std::fs::write(&at, b"getting ready").unwrap();
            std::thread::sleep(Duration::from_secs(2));
            egress(directory, secrets, audit)
        });
    }
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = rt.block_on(async {
        let seen = marker.clone();
        tokio::spawn(async move {
            arrived.notified().await;
            std::fs::write(&seen, b"asked").unwrap();
        });
        am_app::sources::sources(&args, ctx, &mut out, &mut err).await
    });
    let asked: Vec<String> = transport.hops().into_iter().map(|h| h.url).collect();
    let text = format!(
        "{code}\n{}\n{}\n{}",
        asked.join(" "),
        String::from_utf8_lossy(&out),
        String::from_utf8_lossy(&err)
    );
    std::fs::write(marker.with_extension("done"), text).unwrap();
}

/// The parser, which writes the marker and waits before each file it reads.
fn slow_parser(marker: &Path) -> am_app::extract::IsolatedCommand {
    let child = drop_rig::child();
    let script = format!(
        ": > '{}'; /bin/sleep 2; exec \"$0\" \"$1\"",
        marker.display()
    );
    am_app::extract::IsolatedCommand::for_tests(
        "/bin/sh".into(),
        vec![
            "-c".into(),
            script.into(),
            child.clone().into(),
            am_extract::child::MODE.into(),
        ],
        child,
    )
    .unwrap()
}

async fn hold(places: &Places, root: &Path, marker: &Path, lines: &str) {
    use tokio::signal::unix::{SignalKind, signal};
    let opened = drop_rig::open(places, root);
    let mut term = signal(SignalKind::terminate()).unwrap();
    let mut record = std::fs::read_to_string(opened.layout.lock()).unwrap();
    for line in lines.split('|').filter(|l| !l.is_empty()) {
        match line.strip_prefix("command: ") {
            Some(command) => {
                record = record
                    .lines()
                    .map(|l| match l.starts_with("command: ") {
                        true => format!("command: {command}\n"),
                        false => format!("{l}\n"),
                    })
                    .collect();
            }
            None if line == "unreadable" => record.clear(),
            None => record.push_str(&format!("{line}\n")),
        }
    }
    std::fs::write(opened.layout.lock(), record).unwrap();
    std::fs::write(marker, b"holding").unwrap();
    let mut n = 0;
    while term.recv().await.is_some() {
        n += 1;
        std::fs::write(marker.with_extension("sigterm"), n.to_string()).unwrap();
    }
}

/// The other process.
struct Other {
    child: CrashChild,
    marker: PathBuf,
}

impl Drop for Other {
    fn drop(&mut self) {
        if self.child.is_alive() {
            self.signal("KILL");
        }
    }
}

impl Other {
    /// Starts it, and waits until it is where `mode` holds it.
    fn start(w: &Web, mode: &str) -> Other {
        let marker = w.env.dir.path().join("marker");
        let _ = std::fs::remove_file(&marker);
        let env = [
            (
                HOME,
                w.env.dir.path().join("home").to_string_lossy().into_owned(),
            ),
            (ROOT, w.env.root.to_string_lossy().into_owned()),
            (MARKER, marker.to_string_lossy().into_owned()),
            (MODE, mode.to_string()),
        ];
        let mut child = CrashChild::spawn("child_entry", &env);
        let started = Instant::now();
        while !marker.exists() {
            assert!(
                child.is_alive() && started.elapsed() < WITHIN,
                "`{mode}` never got there:\n{}",
                child.output()
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        Other { child, marker }
    }

    fn signal(&self, name: &str) {
        let sent = std::process::Command::new("/bin/kill")
            .args([format!("-{name}"), self.child.pid().to_string()])
            .status()
            .unwrap();
        assert!(sent.success());
    }

    fn ended(&mut self) -> ExitStatus {
        let status = self.child.wait_exit(WITHIN);
        status.unwrap_or_else(|| panic!("it goes on:\n{}", self.child.output()))
    }

    /// What its command ended with: the code, the URLs asked for, the words.
    #[cfg(target_os = "macos")]
    fn done(&mut self) -> (String, String, String) {
        self.ended();
        let text = std::fs::read_to_string(self.marker.with_extension("done")).unwrap();
        let mut parts = text.splitn(3, '\n').map(String::from);
        let mut next = || parts.next().unwrap();
        (next(), next(), next())
    }

    /// How many SIGTERMs `hold` got.
    fn sigterms(&self) -> usize {
        std::fs::read_to_string(self.marker.with_extension("sigterm"))
            .map_or(0, |n| n.parse().unwrap())
    }
}

/// The `web-pages` project with a Source of three pages.
fn project() -> Web {
    let w = Web::new();
    w.add_source(SOURCE, 3, "");
    w
}

/// `agentic stop --project <root>`.
fn agentic_stop(w: &Web) -> Ran {
    let args = [
        "--project".to_string(),
        w.env.root.to_string_lossy().into_owned(),
    ];
    let ctx = StopContext {
        places: w.env.places.clone(),
        identity: Arc::new(FakeProjectIdentity::new(HOST)),
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = stop(&args, ctx, &mut out, &mut err);
    Ran {
        code,
        out: String::from_utf8(out).unwrap(),
        err: String::from_utf8(err).unwrap(),
    }
}

/// The words for one that goes on: which, that it was not stopped, and how
/// to stop it.
fn assert_said_to_go_on(ran: &Ran, what: &str) {
    let all = ran.all();
    assert_eq!(ran.code, 1, "{all}");
    assert!(!all.contains(NOTHING), "{all}");
    let said = ran.err.lines().last().unwrap_or_default();
    for words in [what, "is still running", "was not stopped", "Ctrl-C"] {
        assert!(said.contains(words), "`{words}` in: {all}");
    }
}

/// The rows of the Source's pages stored so far, by their address.
fn stored(w: &Web) -> Vec<String> {
    let rows = w.rows("pages", "address");
    rows.into_iter().map(|(key, _)| key).collect()
}

/// The ticket's first case: a load runs in another process, its second page
/// asked for. It ends as Stop everything ends a load: the first page stays,
/// the third is never asked for, the run is ended with its Failure item, and
/// Stop everything holds from then on.
#[cfg(target_os = "macos")]
#[test]
fn a_load_in_another_terminal_is_stopped_and_named() {
    let w = project();
    let mut other = Other::start(&w, "load:2");

    let ran = agentic_stop(&w);

    let all = ran.all();
    assert_eq!(ran.code, 0, "{all}");
    assert!(!all.contains(NOTHING), "{all}");
    let said = format!("stopped the load of Source `{SOURCE}`");
    assert!(ran.out.contains(&said), "{all}");
    let (code, asked, words) = other.done();
    assert_eq!(code, "1", "{words}");
    assert!(words.contains("Stop everything was pressed"), "{words}");
    assert_eq!(asked.split(' ').next_back().unwrap(), numbered(2));
    assert_eq!(stored(&w), [numbered(1)]);
    let reader = w.env.reader();
    let runs = reader.load_runs(SOURCE).unwrap();
    assert_eq!((runs.len(), runs[0].status.as_str()), (1, "failed"));
    assert_eq!(w.env.items(&runs[0].id).len(), 1);
    // It holds from then on, and the audit has the request the command
    // printed, so that a forged one can be told from the owner's.
    let flag = reader.global_stop().unwrap().expect("it holds");
    let nonce = flag.nonce.expect("the request's nonce");
    assert!(ran.out.contains(&format!("stop request {nonce}")), "{all}");
}

/// A stop that comes once the load is open and before it asks for anything:
/// no request is made and no run is started (DR-538).
#[cfg(target_os = "macos")]
#[test]
fn a_load_that_gets_ready_makes_no_request_after_a_stop() {
    let w = project();
    let mut other = Other::start(&w, "ready:1");
    let ran = agentic_stop(&w);
    assert_eq!(ran.code, 0, "{}", ran.all());
    let (code, asked, words) = other.done();
    assert_eq!((code.as_str(), asked.as_str()), ("1", ""), "{words}");
    assert!(words.contains("Stop everything was pressed"), "{words}");
    assert!(w.env.reader().load_runs(SOURCE).unwrap().is_empty());
}

/// A load of a drop folder ends between two files. One whose last file was
/// being read has finished: that is said, not that it was stopped.
#[cfg(target_os = "macos")]
#[test]
fn a_load_of_files_ends_after_the_file_it_reads() {
    for (files, status, said) in [
        (2, "failed", "stopped the load of Source `drops`"),
        (1, "succeeded", "the load of Source `drops` had finished"),
    ] {
        let w = Web {
            env: drop_rig::Env::confirmed(),
            transport: egress::ScriptedTransport::new(),
        };
        for n in 0..files {
            w.env
                .put("drops", &format!("{n}.txt"), format!("file {n}").as_bytes());
        }
        let mut other = Other::start(&w, "files:0");
        let ran = agentic_stop(&w);
        assert_eq!(ran.code, 0, "{}", ran.all());
        assert!(ran.out.contains(said), "`{said}` in: {}", ran.all());
        assert!(!ran.all().contains(NOTHING), "{}", ran.all());
        let (_, _, words) = other.done();
        assert_eq!(w.env.records("drops").len(), 1, "{words}");
        let runs = w.env.reader().load_runs("drops").unwrap();
        assert_eq!(runs[0].status, status, "{words}");
    }
}

/// A plain `kill` after a stop was asked for ends the process too, however
/// long the load would still take.
#[cfg(target_os = "macos")]
#[test]
fn a_kill_ends_a_load_that_is_slow_to_stop() {
    let w = Web {
        env: drop_rig::Env::confirmed(),
        transport: egress::ScriptedTransport::new(),
    };
    w.env.put("drops", "a.txt", b"one");
    let mut other = Other::start(&w, "files:0");
    let holder = am_store::lock_holder(&w.env.layout).unwrap();
    let request = am_store::StopRequest {
        pid: holder.pid,
        started_at: holder.started_at,
        runs: Vec::new(),
        nonce: am_store::new_id(),
    };
    let path = am_store::write_stop_request(&w.env.layout, &request).unwrap();
    other.signal("TERM");
    while path.exists() {
        std::thread::sleep(Duration::from_millis(5));
    }
    other.signal("TERM");
    assert_eq!(other.ended().code(), Some(143));
    assert!(w.env.records("drops").is_empty());
}

/// A test stores nothing and has no run; it is asked and named the same.
#[cfg(target_os = "macos")]
#[test]
fn a_test_in_another_terminal_is_stopped_and_named() {
    let w = project();
    let mut other = Other::start(&w, "test:1");

    let ran = agentic_stop(&w);

    let all = ran.all();
    assert_eq!(ran.code, 0, "{all}");
    assert!(!all.contains(NOTHING), "{all}");
    let said = format!("stopped the test of Source `{SOURCE}`");
    assert!(ran.out.contains(&said), "{all}");
    let (code, _, words) = other.done();
    assert_eq!(code, "1", "{words}");
    assert!(words.contains("Stop everything was pressed"), "{words}");
    assert!(w.env.reader().global_stop().unwrap().is_some());
}

/// AD-47: where a process cannot be asked to stop yet, it is said to go on.
#[cfg(not(target_os = "macos"))]
#[test]
fn a_load_that_cannot_be_asked_here_is_said_to_go_on() {
    for (mode, what) in [("load:2", "load"), ("test:1", "test")] {
        let w = project();
        let mut other = Other::start(&w, mode);
        let ran = agentic_stop(&w);
        assert_said_to_go_on(&ran, &format!("the {what} of Source `{SOURCE}`"));
        assert!(other.child.is_alive());
    }
}

/// One that does not listen for a stop is never signalled, whether or not
/// it could say yet what it is.
#[test]
fn a_load_that_is_not_ready_is_named_and_never_signalled() {
    let listing = "the load of Source `listing`";
    let testing = "the test of Source `listing`";
    let command = "agentic sources load listing --project /p";
    for (lines, what) in [
        ("role: load|source: listing", listing),
        ("role: test|source: listing", testing),
        (
            "command: agentic sources load listing --project /p",
            command,
        ),
    ] {
        let w = Web::new();
        let mut other = Other::start(&w, &format!("hold:{lines}"));
        let ran = agentic_stop(&w);
        assert_said_to_go_on(&ran, what);
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(other.sigterms(), 0, "{lines}");
        assert!(other.child.is_alive());
        assert!(w.env.reader().global_stop().unwrap().is_none());
    }
}

/// One that was asked and has not ended after the wait goes on, as far as
/// `agentic stop` knows: it says so, and asks no second time.
#[cfg(target_os = "macos")]
#[test]
fn a_load_that_does_not_end_is_said_to_go_on() {
    let w = Web::new();
    let other = Other::start(&w, "hold:role: load|source: listing|stoppable: yes");
    let ran = agentic_stop(&w);
    assert_said_to_go_on(&ran, "the load of Source `listing`");
    assert_eq!(other.sigterms(), 1);
}

/// A process that is no load is never signalled for one, and the words with
/// nothing running are as before.
#[test]
fn a_holder_that_is_no_load_is_told_as_before() {
    for lines in ["", "role: other|source: listing|stoppable: yes"] {
        let w = Web::new();
        let other = Other::start(&w, &format!("hold:{lines}"));
        let ran = agentic_stop(&w);
        assert_eq!(ran.code, 1, "{}", ran.all());
        assert!(ran.out.contains(NOTHING), "{}", ran.all());
        assert!(!ran.all().contains("still running"), "{}", ran.all());
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(other.sigterms(), 0);
    }
}

/// A holder whose record cannot be read may be a load, so it is not said
/// that nothing is running.
#[test]
fn a_holder_that_cannot_be_read_is_not_said_to_be_nothing() {
    let w = Web::new();
    let other = Other::start(&w, "hold:unreadable");
    let ran = agentic_stop(&w);
    assert_eq!(ran.code, 1, "{}", ran.all());
    assert!(!ran.all().contains(NOTHING), "{}", ran.all());
    assert!(ran.err.contains("cannot be read"), "{}", ran.all());
    assert_eq!(other.sigterms(), 0);
}

/// Only `agentic stop`'s own request is a stop. Ctrl-C and a plain `kill`
/// end the process as they always did: what was stored stays, nothing is
/// running then, and the next load ends the one that was cut and runs.
#[tokio::test]
async fn any_other_signal_ends_the_process_and_the_next_load_goes_on() {
    for name in ["INT", "TERM"] {
        let w = project();
        let mut other = Other::start(&w, "load:2");
        other.signal(name);
        assert!(!other.ended().success(), "{name}");
        assert!(!other.marker.with_extension("done").exists(), "{name}");
        assert_eq!(stored(&w), [numbered(1)], "{name}");

        let ran = agentic_stop(&w);
        assert_eq!(ran.code, 0, "{name}: {}", ran.all());
        assert!(ran.out.contains(NOTHING), "{name}: {}", ran.all());

        let next = w.load(SOURCE).await;
        assert_eq!(next.code, 0, "{name}: {}", next.all());
        let runs = w.env.reader().load_runs(SOURCE).unwrap();
        let mut ends: Vec<&str> = runs.iter().map(|r| r.status.as_str()).collect();
        ends.sort_unstable();
        assert_eq!(ends, ["failed", "succeeded"], "{name}");
    }
}
