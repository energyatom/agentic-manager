//! The Fetcher (story 12.1, AD-39): robots.txt first and for 24 h, one
//! request at a time to a host with at least 1 s between two, redirects
//! checked hop by hop, a body read up to its limit, and one audit entry a
//! request. A scripted `EgressClient` and paused time; no network. Written
//! before `fetcher.rs`.
#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use am_connectors::fetcher::{Hosts, HttpFetcher, USER_AGENT};
use am_domain::{
    AuditEvent, AuditSink, BodyChunks, BoxFuture, Caller, EgressClient, EgressError, FetchRefused,
    FetchedPage, Fetcher, HostPattern, HttpRequest, HttpResponse, PageRequest,
};
use tokio::time::Instant;

const PAGE: &str = "https://docs.example.org/list";
const ROBOTS: &str = "https://docs.example.org/robots.txt";

#[derive(Clone)]
enum Answer {
    Status(u16, Vec<(String, String)>, Vec<Vec<u8>>),
    Fails(EgressError),
}

fn ok(body: &str) -> Answer {
    Answer::Status(200, vec![], vec![body.as_bytes().to_vec()])
}

fn redirect(to: &str) -> Answer {
    Answer::Status(302, vec![("location".into(), to.into())], vec![])
}

/// Answers by URL (404 when none is scripted) and records each request and
/// when it came.
#[derive(Default)]
struct Net {
    answers: Mutex<BTreeMap<String, Answer>>,
    seen: Mutex<Vec<(String, Instant)>>,
    requests: Mutex<Vec<HttpRequest>>,
    /// How long each answer takes.
    takes: Duration,
    chunks_read: Arc<Mutex<usize>>,
}

struct Chunks(Mutex<std::vec::IntoIter<Vec<u8>>>, Arc<Mutex<usize>>);

impl BodyChunks for Chunks {
    fn next(&self) -> BoxFuture<Option<Result<Vec<u8>, EgressError>>> {
        let next = self.0.lock().unwrap().next();
        if next.is_some() {
            *self.1.lock().unwrap() += 1;
        }
        Box::pin(async move { next.map(Ok) })
    }
}

impl Net {
    fn on(&self, url: &str, answer: Answer) {
        self.answers.lock().unwrap().insert(url.into(), answer);
    }
    fn urls(&self) -> Vec<String> {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .map(|s| s.0.clone())
            .collect()
    }
    fn gaps(&self) -> Vec<Duration> {
        let seen = self.seen.lock().unwrap();
        seen.windows(2).map(|w| w[1].1 - w[0].1).collect()
    }
}

impl EgressClient for Net {
    fn send(&self, r: HttpRequest) -> BoxFuture<Result<HttpResponse, EgressError>> {
        panic!(
            "{}: a client that follows redirects itself skips robots.txt",
            r.url
        )
    }
    fn send_one(&self, r: HttpRequest) -> BoxFuture<Result<HttpResponse, EgressError>> {
        self.seen
            .lock()
            .unwrap()
            .push((r.url.clone(), Instant::now()));
        let answer = self
            .answers
            .lock()
            .unwrap()
            .get(&r.url)
            .cloned()
            .unwrap_or(Answer::Status(404, vec![], vec![]));
        self.requests.lock().unwrap().push(r);
        let (takes, read) = (self.takes, self.chunks_read.clone());
        Box::pin(async move {
            tokio::time::sleep(takes).await;
            match answer {
                Answer::Fails(e) => Err(e),
                Answer::Status(status, headers, body) => Ok(HttpResponse {
                    status,
                    headers,
                    body: Box::new(Chunks(Mutex::new(body.into_iter()), read)),
                }),
            }
        })
    }
}

#[derive(Default)]
struct Audit(Mutex<Vec<AuditEvent>>);

impl AuditSink for Audit {
    fn record(&self, event: AuditEvent) {
        self.0.lock().unwrap().push(event);
    }
}

struct Rig {
    net: Arc<Net>,
    audit: Arc<Audit>,
    fetcher: HttpFetcher,
}

fn rig_with(net: Net) -> Rig {
    let (net, audit) = (Arc::new(net), Arc::new(Audit::default()));
    Rig {
        fetcher: HttpFetcher::new(net.clone(), audit.clone(), Arc::new(Hosts::default())),
        net,
        audit,
    }
}

fn rig() -> Rig {
    rig_with(Net::default())
}

fn request(url: &str) -> PageRequest {
    PageRequest {
        source: "listing".into(),
        seat: "keeper".into(),
        url: url.into(),
        hosts: vec![],
        max_bytes: 1 << 20,
        min_interval_ms: 0,
    }
}

async fn fetch(r: &Rig, url: &str) -> Result<FetchedPage, FetchRefused> {
    r.fetcher.fetch(request(url)).await
}

fn robots_words(got: Result<FetchedPage, FetchRefused>) -> String {
    match got {
        Err(FetchRefused::Robots(words)) => words,
        other => panic!("not refused by robots.txt: {other:?}"),
    }
}

#[tokio::test(start_paused = true)]
async fn robots_is_read_once_a_day_and_as_the_owner_seat() {
    let r = rig();
    r.net.on(PAGE, ok("<p>hello"));
    let page = fetch(&r, PAGE).await.unwrap();
    assert_eq!((page.status, page.url.as_str()), (200, PAGE));
    assert_eq!(page.body, b"<p>hello");
    fetch(&r, PAGE).await.unwrap();
    assert_eq!(r.net.urls(), [ROBOTS, PAGE, PAGE]);

    tokio::time::advance(Duration::from_secs(24 * 3600)).await;
    fetch(&r, PAGE).await.unwrap();
    assert_eq!(r.net.urls()[3..], [ROBOTS, PAGE], "read again after 24 h");

    for request in r.net.requests.lock().unwrap().iter() {
        assert_eq!(
            request.caller,
            Some(Caller::Seat {
                seat: "keeper".into()
            })
        );
        assert!(request.auth.is_none());
        let agent = &request
            .headers
            .iter()
            .find(|(k, _)| k == "user-agent")
            .unwrap()
            .1;
        assert_eq!(agent, USER_AGENT);
    }
}

/// Owner, 2026-12-29: the product, its version and the public repository,
/// and nothing of the person or the Mac: no contact, name, host or path.
#[test]
fn the_user_agent_is_product_version_and_repository_only() {
    let version = USER_AGENT
        .strip_prefix("AgenticManager/")
        .and_then(|rest| rest.strip_suffix(" (+https://github.com/energyatom/agentic-manager)"))
        .unwrap_or_else(|| panic!("{USER_AGENT}"));
    assert_eq!(version, env!("CARGO_PKG_VERSION"));
    let parts: Vec<&str> = version.split('.').collect();
    assert_eq!(parts.len(), 3, "{version}");
    for part in parts {
        assert!(part.parse::<u32>().is_ok(), "{version}");
    }
}

/// 4xx allows; 5xx, no answer and a robots.txt that redirects without end
/// disallow, and that is kept for ten minutes, not a day.
#[tokio::test(start_paused = true)]
async fn what_robots_answers_decides() {
    for status in [401, 403, 404, 410, 429] {
        let r = rig();
        r.net.on(ROBOTS, Answer::Status(status, vec![], vec![]));
        r.net.on(PAGE, ok("x"));
        fetch(&r, PAGE).await.unwrap();
    }
    for bad in [
        Answer::Status(500, vec![], vec![]),
        Answer::Status(503, vec![], vec![]),
        Answer::Status(100, vec![], vec![]),
        Answer::Fails(EgressError::Network("no route".into())),
        redirect(ROBOTS),
    ] {
        let r = rig();
        r.net.on(ROBOTS, bad);
        r.net.on(PAGE, ok("x"));
        assert!(robots_words(fetch(&r, PAGE).await).contains("robots.txt"));
        let asked = r.net.urls().len();
        robots_words(fetch(&r, PAGE).await);
        assert_eq!(r.net.urls().len(), asked, "the answer is kept");
        assert!(!r.net.urls().contains(&PAGE.to_string()), "no page request");
        r.net.on(ROBOTS, ok(""));
        tokio::time::advance(Duration::from_secs(600)).await;
        fetch(&r, PAGE).await.unwrap();
    }
}

#[tokio::test(start_paused = true)]
async fn two_requests_to_a_host_are_at_least_a_second_apart() {
    let r = rig_with(Net {
        takes: Duration::from_millis(300),
        ..Net::default()
    });
    r.net.on(PAGE, ok("x"));
    let (a, b) = tokio::join!(fetch(&r, PAGE), fetch(&r, PAGE));
    a.unwrap();
    b.unwrap();
    assert_eq!(r.net.urls().len(), 3);
    for gap in r.net.gaps() {
        assert!(gap >= Duration::from_millis(1300), "from its end: {gap:?}");
    }
}

/// The largest of 1 s, the Source's own interval and robots.txt's delay.
#[tokio::test(start_paused = true)]
async fn a_longer_interval_or_crawl_delay_is_kept() {
    let r = rig();
    r.net.on(ROBOTS, ok("User-agent: *\nCrawl-delay: 5\n"));
    r.net.on(PAGE, ok("x"));
    fetch(&r, PAGE).await.unwrap();
    assert!(r.net.gaps()[0] >= Duration::from_secs(5));
    let slow = PageRequest {
        min_interval_ms: 9_000,
        ..request(PAGE)
    };
    r.fetcher.fetch(slow).await.unwrap();
    assert!(r.net.gaps()[1] >= Duration::from_secs(9));
}

/// A delay over a minute is neither waited for nor ignored.
#[tokio::test(start_paused = true)]
async fn a_very_long_crawl_delay_skips_the_page() {
    let r = rig();
    r.net.on(ROBOTS, ok("User-agent: *\nCrawl-delay: inf\n"));
    r.net.on(PAGE, ok("x"));
    let words = robots_words(fetch(&r, PAGE).await);
    assert!(words.contains("wait"), "{words}");
    assert_eq!(r.net.urls(), [ROBOTS]);
}

#[tokio::test(start_paused = true)]
async fn at_most_three_redirects_are_followed_each_checked() {
    let r = rig();
    let at = |n: u32| format!("https://docs.example.org/{n}");
    for n in 0..5 {
        r.net.on(&at(n), redirect(&format!("/{}", n + 1)));
    }
    r.net.on(&at(3), ok("the end"));
    let page = fetch(&r, &at(0)).await.unwrap();
    assert_eq!(page.url, at(3), "the final address");

    r.net.on(&at(3), redirect("/4"));
    assert!(
        matches!(fetch(&r, &at(0)).await, Err(FetchRefused::Failed(w)) if w.contains("redirect"))
    );
    assert!(!r.net.urls().contains(&at(4)));

    // Another host: its robots.txt first; not http(s): refused.
    let r = rig();
    r.net.on(PAGE, redirect("https://cdn.example.org/list"));
    r.net.on(
        "https://cdn.example.org/robots.txt",
        ok("User-agent: *\nDisallow: /"),
    );
    robots_words(fetch(&r, PAGE).await);
    assert!(
        !r.net
            .urls()
            .contains(&"https://cdn.example.org/list".to_string())
    );
    r.net.on(PAGE, redirect("file:///etc/passwd"));
    assert!(matches!(
        fetch(&r, PAGE).await,
        Err(FetchRefused::Blocked(_))
    ));
}

/// A website writes the target: neither a very long address nor a host no
/// DNS name can be is matched against robots.txt, asked for or written down.
#[tokio::test(start_paused = true)]
async fn an_overlong_redirect_target_is_refused_unread() {
    for to in [
        format!("/{}", "a".repeat(9_000)),
        format!("https://{}example.org/", "canary.".repeat(40)),
    ] {
        let r = rig();
        r.net.on(PAGE, redirect(&to));
        let got = fetch(&r, PAGE).await;
        assert!(
            matches!(&got, Err(FetchRefused::Failed(w)) if w.len() < 200 && !w.contains("canary")),
            "{got:?}"
        );
        assert_eq!(r.net.urls(), [ROBOTS, PAGE]);
        assert!(!format!("{:?}", r.audit.0.lock().unwrap()).contains("canary"));
    }
}

/// A fetch dropped halfway has asked the host all the same.
#[tokio::test(start_paused = true)]
async fn a_dropped_request_still_owes_the_host_its_wait() {
    let r = rig_with(Net {
        takes: Duration::from_millis(500),
        ..Net::default()
    });
    r.net.on(PAGE, ok("x"));
    fetch(&r, PAGE).await.unwrap();
    // Dropped 200 ms into its request, which began after a 1 s wait.
    let dropped = tokio::time::timeout(Duration::from_millis(1_200), fetch(&r, PAGE)).await;
    assert!(dropped.is_err());
    fetch(&r, PAGE).await.unwrap();
    let gaps = r.net.gaps();
    assert_eq!(gaps.len(), 3);
    assert!(gaps[2] >= Duration::from_secs(1), "{gaps:?}");
    // It is in the audit as well: the website was asked.
    let audit = r.audit.0.lock().unwrap();
    let said: Vec<&str> = audit.iter().map(|e| e.outcome.as_str()).collect();
    assert_eq!(said, ["ok", "ok", "interrupted", "ok"]);
}

/// Neither a wildcard of hosts nor a site's many names fills the memory:
/// what was read of robots.txt is let go, and asked for again.
#[tokio::test(start_paused = true)]
async fn only_so_many_hosts_are_remembered() {
    let r = rig();
    let at = |n: usize| format!("https://h{n}.example.org/list");
    for n in 0..70 {
        r.net.on(&at(n), ok("x"));
        fetch(&r, &at(n)).await.unwrap();
    }
    fetch(&r, &at(0)).await.unwrap();
    let robots = "https://h0.example.org/robots.txt";
    let asked = r.net.urls().iter().filter(|u| *u == robots).count();
    assert_eq!(asked, 2);
}

/// robots.txt sends the reader to a host one Source may not reach: that
/// says nothing to a Source that may.
#[tokio::test(start_paused = true)]
async fn one_sources_hosts_do_not_decide_for_another() {
    let r = rig();
    r.net
        .on(ROBOTS, redirect("https://cdn.example.org/robots.txt"));
    r.net.on("https://cdn.example.org/robots.txt", ok(""));
    r.net.on(PAGE, ok("x"));
    let narrowed = PageRequest {
        source: "narrow".into(),
        hosts: vec![HostPattern::parse("docs.example.org").unwrap()],
        ..request(PAGE)
    };
    robots_words(r.fetcher.fetch(narrowed).await);
    fetch(&r, PAGE).await.unwrap();
}

/// The Source's own hosts narrow the seat's, on a redirect too.
#[tokio::test(start_paused = true)]
async fn the_sources_hosts_are_kept_on_every_hop() {
    let r = rig();
    r.net.on(PAGE, redirect("https://cdn.example.org/list"));
    let narrowed = |url: &str| PageRequest {
        hosts: vec![HostPattern::parse("docs.example.org").unwrap()],
        ..request(url)
    };
    let got = r.fetcher.fetch(narrowed(PAGE)).await;
    assert!(matches!(got, Err(FetchRefused::Blocked(_))), "{got:?}");
    let got = r
        .fetcher
        .fetch(narrowed("https://cdn.example.org/list"))
        .await;
    assert!(matches!(got, Err(FetchRefused::Blocked(_))), "{got:?}");
    assert_eq!(r.net.urls(), [ROBOTS, PAGE]);
}

/// A host the seat may not reach: am-net refuses robots.txt, and that is a
/// block, not a robots.txt that could not be reached.
#[tokio::test(start_paused = true)]
async fn a_blocked_host_is_blocked_not_skipped() {
    let r = rig();
    r.net.on(
        ROBOTS,
        Answer::Fails(EgressError::Blocked(
            "not on the seat's allowed hosts".into(),
        )),
    );
    let got = fetch(&r, PAGE).await;
    assert!(
        matches!(&got, Err(FetchRefused::Blocked(w)) if w.contains("allowed hosts")),
        "{got:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn a_body_is_read_only_up_to_its_limit() {
    let r = rig();
    r.net.on(
        PAGE,
        Answer::Status(200, vec![], vec![vec![b'a'; 1000]; 50]),
    );
    let small = PageRequest {
        max_bytes: 2_500,
        ..request(PAGE)
    };
    let got = r.fetcher.fetch(small).await;
    assert!(
        matches!(&got, Err(FetchRefused::Cut { why, bytes: 3_000 }) if why.contains("2500")),
        "what came is counted: {got:?}"
    );
    assert_eq!(
        *r.net.chunks_read.lock().unwrap(),
        3,
        "the rest is not read"
    );
}

/// A compressed body, which was not asked for, is not read at all.
#[tokio::test(start_paused = true)]
async fn a_compressed_body_is_refused_unread() {
    let r = rig();
    let gzip = vec![("content-encoding".to_string(), "gzip".to_string())];
    r.net
        .on(PAGE, Answer::Status(200, gzip.clone(), vec![vec![1; 100]]));
    let got = fetch(&r, PAGE).await;
    assert!(
        matches!(&got, Err(FetchRefused::Failed(w)) if w.contains("compressed")),
        "{got:?}"
    );
    let r = rig();
    r.net
        .on(ROBOTS, Answer::Status(200, gzip, vec![vec![1; 100]]));
    r.net.on(PAGE, ok("x"));
    assert!(robots_words(fetch(&r, PAGE).await).contains("compressed"));
    assert_eq!(*r.net.chunks_read.lock().unwrap(), 0);
}

/// Only a page answered 2xx is a page.
#[tokio::test(start_paused = true)]
async fn another_status_is_a_failure_in_words() {
    for status in [404, 500, 304] {
        let r = rig();
        r.net.on(
            PAGE,
            Answer::Status(status, vec![], vec![b"<p>no".to_vec()]),
        );
        let got = fetch(&r, PAGE).await;
        assert!(
            matches!(&got, Err(FetchRefused::Failed(w)) if w.contains(&status.to_string())),
            "{got:?}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn every_request_is_audited_with_its_source_and_no_path() {
    let r = rig();
    r.net
        .on(PAGE, redirect("https://cdn.example.org/secret-path?q=1"));
    let _ = fetch(&r, PAGE).await;
    let events = r.audit.0.lock().unwrap().clone();
    assert_eq!(events.len(), r.net.urls().len());
    for (event, kind) in events.iter().zip(["robots", "page", "robots", "page"]) {
        assert_eq!(event.action, "source.fetched");
        assert_eq!(event.target, "source:listing");
        assert_eq!(event.args["kind"], kind);
        assert_eq!(event.args["seat"], "keeper");
        let shown = format!("{event:?}");
        for word in ["secret-path", "q=1", "/list"] {
            assert!(!shown.contains(word), "{word}: {shown}");
        }
    }
    assert_eq!(events[1].args["status"], "302");
    assert_eq!(events[3].args["host"], "cdn.example.org");
}
