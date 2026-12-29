//! The one way a website is fetched (story 12.1, AD-39): over am-net's
//! client as the Source's owner seat, with the host's robots.txt read
//! first, the product user agent, and one request at a time to a host with
//! at least one second between two.
//!
//! Redirects come back from the client (`EgressClient::send_one`), so each
//! hop has its own host check, robots.txt and wait. Every request leaves
//! one `source.fetched` audit entry: Source, seat, host, kind and status,
//! never a path.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use am_domain::{
    Actor, AuditEvent, AuditSink, BoxFuture, Caller, EgressClient, EgressError, FetchRefused,
    FetchedPage, Fetcher, HttpRequest, HttpResponse, PageRequest,
};
use tokio::time::Instant;
use url::Url;

use crate::robots::{self, Robots};

/// The product user agent of every website request: product, version and
/// public repository (AD-39), and never anything of the person or the Mac
/// (owner, 2026-12-29).
pub const USER_AGENT: &str = concat!(
    "AgenticManager/",
    env!("CARGO_PKG_VERSION"),
    " (+https://github.com/energyatom/agentic-manager)"
);

const LEAST_WAIT: Duration = Duration::from_secs(1);
/// A `Crawl-delay` longer than this skips the host instead.
const LONGEST_WAIT: Duration = Duration::from_secs(60);
const MAX_REDIRECTS: usize = 3;
/// A request, its body included, ends within this.
const REQUEST_MAX: Duration = Duration::from_secs(120);
const ROBOTS_KEPT: Duration = Duration::from_secs(24 * 3600);
/// How long "could not be read" is kept: an outage does not cost a day.
const FAILURE_KEPT: Duration = Duration::from_secs(600);
/// An answer about one Source's or seat's hosts says nothing to another.
const NOT_KEPT: Duration = Duration::ZERO;
/// How many robots.txt files are kept.
const ROBOTS_MAX: usize = 64;
/// The longest redirect target read, and the longest host name DNS has.
const TARGET_MAX: usize = 8 * 1024;
const HOST_MAX: usize = 253;

/// What is known of the hosts asked so far. One per process, shared by its
/// loads, so the waits and robots.txt hold across them.
#[derive(Default)]
pub struct Hosts(Mutex<HashMap<String, Arc<Host>>>);

#[derive(Default)]
struct Host {
    /// When the last request to it ended, or began when it was dropped;
    /// held through a request, and nothing else is locked while it is.
    last: tokio::sync::Mutex<Option<Instant>>,
    /// robots.txt by origin; held while one is read.
    robots: tokio::sync::Mutex<HashMap<String, (Arc<Robots>, Instant)>>,
}

impl Hosts {
    fn of(&self, url: &Url) -> Arc<Host> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(host_name(url))
            .or_default()
            .clone()
    }

    /// Lets go of every robots.txt past its time, and of those that end
    /// soonest past [`ROBOTS_MAX`]. The hosts' waits stay. One being read
    /// now is left alone.
    fn make_room(&self) {
        let hosts: Vec<Arc<Host>> = {
            let all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            all.values().cloned().collect()
        };
        let now = Instant::now();
        let mut held = Vec::new();
        for host in hosts {
            if let Ok(mut robots) = host.robots.try_lock() {
                robots.retain(|_, (_, until)| now < *until);
                held.extend(robots.iter().map(|(o, r)| (r.1, o.clone(), host.clone())));
            }
        }
        held.sort_by_key(|(until, ..)| *until);
        let over = held.len().saturating_sub(ROBOTS_MAX);
        for (_, origin, host) in held.into_iter().take(over) {
            if let Ok(mut robots) = host.robots.try_lock() {
                robots.remove(&origin);
            }
        }
    }
}

#[derive(Clone)]
pub struct HttpFetcher {
    egress: Arc<dyn EgressClient>,
    audit: Arc<dyn AuditSink>,
    hosts: Arc<Hosts>,
}

/// One answer, its body read up to the request's limit.
struct Answer {
    status: u16,
    location: Option<String>,
    content_type: Option<String>,
    encoded: bool,
    body: Vec<u8>,
    /// Why the body is not whole.
    cut: Option<Cut>,
}

/// A request under way: one dropped before its answer (a stopped load, a
/// test that ran out of time) is in the audit too.
struct Asked<'f> {
    fetcher: &'f HttpFetcher,
    request: &'f PageRequest,
    host: String,
    kind: &'f str,
    answered: bool,
}

impl Drop for Asked<'_> {
    fn drop(&mut self) {
        if !self.answered {
            self.fetcher
                .note(self.request, &self.host, self.kind, "interrupted", None);
        }
    }
}

enum Cut {
    /// It was longer than the limit.
    Limit,
    Broken(EgressError),
}

impl HttpFetcher {
    pub fn new(
        egress: Arc<dyn EgressClient>,
        audit: Arc<dyn AuditSink>,
        hosts: Arc<Hosts>,
    ) -> HttpFetcher {
        HttpFetcher {
            egress,
            audit,
            hosts,
        }
    }

    async fn page(&self, request: PageRequest) -> Result<FetchedPage, FetchRefused> {
        let mut url = Url::parse(&request.url)
            .map_err(|_| FetchRefused::Failed("its address cannot be read".into()))?;
        for hop in 0..=MAX_REDIRECTS {
            url.set_fragment(None);
            let host = host_name(&url);
            // A website chose the host of a redirect: it is not named.
            let refused = |e: FetchRefused| match e {
                FetchRefused::Blocked(_) if hop > 0 => FetchRefused::Blocked(
                    "it redirects to a host that is not one of the allowed hosts".into(),
                ),
                other => other,
            };
            self.in_scope(&request, &url, "page").map_err(refused)?;
            let robots = self.robots(&request, &url).await.map_err(refused)?;
            if let Some(why) = robots.refusal() {
                return Err(FetchRefused::Robots(format!(
                    "{host}'s robots.txt {why}, so nothing of the host is read"
                )));
            }
            if !robots.allowed(url.as_str()) {
                return Err(FetchRefused::Robots(format!(
                    "{host}'s robots.txt does not allow it"
                )));
            }
            if robots.delay() > LONGEST_WAIT {
                return Err(FetchRefused::Robots(format!(
                    "{host}'s robots.txt asks for a wait of {} s between two requests, and a load waits at most {} s",
                    robots.delay().as_secs(),
                    LONGEST_WAIT.as_secs()
                )));
            }
            let answer = self
                .ask(&request, &url, "page", robots.delay(), request.max_bytes)
                .await
                .map_err(|e| match e {
                    EgressError::Blocked(why) => refused(FetchRefused::Blocked(why)),
                    other => FetchRefused::Failed(other.to_string()),
                })?;
            if let Some(next) = redirect(&answer, &url) {
                url = next?;
                continue;
            }
            if !(200..300).contains(&answer.status) {
                return Err(FetchRefused::Failed(format!(
                    "{host} answered with status {}",
                    answer.status
                )));
            }
            if answer.encoded {
                return Err(FetchRefused::Failed(format!(
                    "{host} sent it compressed, which was not asked for"
                )));
            }
            if let Some(cut) = answer.cut {
                return Err(FetchRefused::Cut {
                    why: match cut {
                        Cut::Limit => format!(
                            "it is longer than the {} bytes left for this load",
                            request.max_bytes
                        ),
                        Cut::Broken(e) => e.to_string(),
                    },
                    bytes: answer.body.len() as u64,
                });
            }
            return Ok(FetchedPage {
                url: url.to_string(),
                status: answer.status,
                content_type: answer.content_type,
                body: answer.body,
            });
        }
        Err(FetchRefused::Failed(format!(
            "it was redirected more than {MAX_REDIRECTS} times"
        )))
    }

    /// The Source's own hosts, when it names any; the seat's are am-net's
    /// to check, on every request.
    fn in_scope(&self, request: &PageRequest, url: &Url, kind: &str) -> Result<(), FetchRefused> {
        let host = host_name(url);
        let port = url.port_or_known_default().unwrap_or_default();
        let inside = |p: &am_domain::HostPattern| p.admits(url.scheme(), &host, port);
        if request.hosts.is_empty() || request.hosts.iter().any(inside) {
            return Ok(());
        }
        self.note(request, &host, kind, "blocked", None);
        Err(FetchRefused::Blocked(format!(
            "{host} is not one of the Source's allowed hosts"
        )))
    }

    /// The robots.txt of `url`'s origin, kept for a day.
    async fn robots(&self, request: &PageRequest, url: &Url) -> Result<Arc<Robots>, FetchRefused> {
        let origin = url.origin().ascii_serialization();
        let host = self.hosts.of(url);
        let mut kept = host.robots.lock().await;
        if let Some((robots, until)) = kept.get(&origin)
            && Instant::now() < *until
        {
            return Ok(robots.clone());
        }
        let (robots, keep) = self.read_robots(request, url).await?;
        let robots = Arc::new(robots);
        kept.insert(origin, (robots.clone(), Instant::now() + keep));
        drop(kept);
        self.hosts.make_room();
        Ok(robots)
    }

    /// Asks for it: 2xx gives its rules, 4xx allows everything, anything
    /// else disallows everything (AD-39).
    async fn read_robots(
        &self,
        request: &PageRequest,
        page: &Url,
    ) -> Result<(Robots, Duration), FetchRefused> {
        let unread = |why: String| Ok((Robots::disallow_all(why), FAILURE_KEPT));
        let elsewhere = || {
            let why = "redirects to a host that is not allowed";
            (Robots::disallow_all(why), NOT_KEPT)
        };
        let Ok(mut url) = page.join("/robots.txt") else {
            return unread("has no address".into());
        };
        for hop in 0..=MAX_REDIRECTS {
            if hop > 0 && self.in_scope(request, &url, "robots").is_err() {
                return Ok(elsewhere());
            }
            let limit = robots::MAX_BYTES as u64;
            let answer = match self
                .ask(request, &url, "robots", Duration::ZERO, limit)
                .await
            {
                Ok(answer) => answer,
                // The page's own host is refused: a block, not an outage.
                Err(EgressError::Blocked(why)) if hop == 0 => {
                    return Err(FetchRefused::Blocked(why));
                }
                Err(EgressError::Blocked(_)) => return Ok(elsewhere()),
                Err(_) => return unread("could not be read".into()),
            };
            match redirect(&answer, &url) {
                Some(Ok(next)) => url = next,
                Some(Err(_)) => return unread("redirects to an address that is refused".into()),
                None => {
                    return match answer.status {
                        200..300 if answer.encoded => unread("came compressed".into()),
                        200..300 if matches!(answer.cut, Some(Cut::Broken(_))) => {
                            unread("could not be read".into())
                        }
                        200..300 => Ok((Robots::read(&answer.body), ROBOTS_KEPT)),
                        400..500 => Ok((Robots::allow_all(), ROBOTS_KEPT)),
                        status => unread(format!("answered with status {status}")),
                    };
                }
            }
        }
        unread(format!("was redirected more than {MAX_REDIRECTS} times"))
    }

    /// One request, after the host's wait, and its audit entry.
    async fn ask(
        &self,
        request: &PageRequest,
        url: &Url,
        kind: &str,
        delay: Duration,
        max_bytes: u64,
    ) -> Result<Answer, EgressError> {
        let wait = LEAST_WAIT
            .max(Duration::from_millis(request.min_interval_ms))
            .max(delay);
        let host = self.hosts.of(url);
        let mut last = host.last.lock().await;
        if let Some(ended) = *last {
            tokio::time::sleep_until(ended + wait).await;
        }
        let mut http = HttpRequest::get(url.as_str());
        http.headers = vec![
            ("user-agent".into(), USER_AGENT.into()),
            (
                "accept".into(),
                match kind {
                    "robots" => "text/plain",
                    _ => "text/html,application/xhtml+xml",
                }
                .into(),
            ),
        ];
        http.caller = Some(Caller::Seat {
            seat: request.seat.clone(),
        });
        let began = Instant::now();
        let until = began + REQUEST_MAX;
        // Before it is sent: a load dropped halfway has asked all the same.
        let before = last.replace(began);
        let mut asked = Asked {
            fetcher: self,
            request,
            host: host_name(url),
            kind,
            answered: false,
        };
        let answer = match tokio::time::timeout_at(until, self.egress.send_one(http)).await {
            Ok(Ok(response)) => Ok(read(response, max_bytes, until).await),
            Ok(Err(e)) => Err(e),
            Err(_) => Err(late()),
        };
        // A blocked request never left, so the host is owed no wait.
        *last = match answer {
            Err(EgressError::Blocked(_)) => before,
            _ => Some(Instant::now()),
        };
        let outcome = match &answer {
            Ok(Answer {
                cut: Some(Cut::Broken(_)),
                ..
            }) => "failed",
            Ok(_) => "ok",
            Err(EgressError::Blocked(_)) => "blocked",
            Err(_) => "failed",
        };
        asked.answered = true;
        self.note(request, &asked.host, kind, outcome, answer.as_ref().ok());
        answer
    }

    fn note(
        &self,
        request: &PageRequest,
        host: &str,
        kind: &str,
        outcome: &str,
        answer: Option<&Answer>,
    ) {
        let mut args = BTreeMap::from([
            ("host".to_string(), host.to_string()),
            ("kind".to_string(), kind.to_string()),
            ("seat".to_string(), request.seat.clone()),
        ]);
        if let Some(answer) = answer {
            args.insert("status".into(), answer.status.to_string());
            args.insert("bytes".into(), answer.body.len().to_string());
        }
        self.audit.record(AuditEvent {
            actor: Actor::System {
                component: "fetcher".into(),
            },
            action: "source.fetched".into(),
            target: format!("source:{}", request.source),
            outcome: outcome.into(),
            hash: None,
            args,
        });
    }
}

impl Fetcher for HttpFetcher {
    fn fetch(&self, request: PageRequest) -> BoxFuture<Result<FetchedPage, FetchRefused>> {
        let fetcher = self.clone();
        Box::pin(async move { fetcher.page(request).await })
    }
}

fn late() -> EgressError {
    EgressError::Network(format!(
        "no whole answer within {} s",
        REQUEST_MAX.as_secs()
    ))
}

/// The head, and a success's body up to one chunk past `max_bytes`; a
/// compressed one, which was not asked for, is not read.
async fn read(response: HttpResponse, max_bytes: u64, until: Instant) -> Answer {
    let mut answer = Answer {
        status: response.status,
        location: response.header("location"),
        content_type: response.header("content-type"),
        encoded: response
            .header("content-encoding")
            .is_some_and(|e| !e.trim().is_empty() && !e.trim().eq_ignore_ascii_case("identity")),
        body: Vec::new(),
        cut: None,
    };
    if !(200..300).contains(&answer.status) || answer.encoded {
        return answer;
    }
    while answer.cut.is_none() {
        match tokio::time::timeout_at(until, response.body.next()).await {
            Ok(None) => break,
            Ok(Some(Ok(chunk))) => {
                answer.body.extend_from_slice(&chunk);
                if answer.body.len() as u64 > max_bytes {
                    answer.cut = Some(Cut::Limit);
                }
            }
            Ok(Some(Err(e))) => answer.cut = Some(Cut::Broken(e)),
            Err(_) => answer.cut = Some(Cut::Broken(late())),
        }
    }
    answer
}

/// Where a redirect answer points; `None` when it is not one.
fn redirect(answer: &Answer, from: &Url) -> Option<Result<Url, FetchRefused>> {
    if !matches!(answer.status, 301 | 302 | 303 | 307 | 308) {
        return None;
    }
    let to = answer.location.as_ref()?;
    let next = match to.len() > TARGET_MAX {
        true => Err(url::ParseError::Overflow),
        false => from.join(to),
    };
    Some(match next {
        Ok(next) if host_name(&next).len() > HOST_MAX => Err(FetchRefused::Failed(
            "it redirects to an address that cannot be read".into(),
        )),
        Ok(next) if matches!(next.scheme(), "http" | "https") => Ok(next),
        Ok(_) => Err(FetchRefused::Blocked(
            "it redirects to an address that is not a website's".into(),
        )),
        Err(_) => Err(FetchRefused::Failed(
            "it redirects to an address that cannot be read".into(),
        )),
    })
}

fn host_name(url: &Url) -> String {
    url.host_str().unwrap_or_default().to_ascii_lowercase()
}
