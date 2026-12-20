//! RULE-9 trust test (story 4.27, DR-311; AD-12, AD-17): the words of a
//! TLS or DNS failure against a configured host name the failure and not
//! the host. The resolver's and the transport's words (am-net's own, or a
//! cause chain such as rustls's "certificate not valid for name …") pass
//! through the egress client, which takes the host out of them in any
//! case. The two seams are scripted (no network). Written first.
#![forbid(unsafe_code)]

#[path = "support/egress.rs"]
mod net;

use std::net::IpAddr;
use std::sync::Arc;

use am_domain::{BoxFuture, EgressClient, EgressError, HttpResponse};
use am_net::{Hop, NetEgress, Resolver, Seams, Transport};
use am_testkit::CollectAudit;
use net::{Directory, account, endpoint, keychain, post, roomy};

/// The owner's configured Account and its host.
const ACCOUNT: &str = "c25-words";
const HOST: &str = "c25-words.example.test";

/// Fails every lookup with what a resolver says, the host in it.
struct FailingResolver;

impl Resolver for FailingResolver {
    fn lookup(&self, host: &str, _port: u16) -> BoxFuture<Result<Vec<IpAddr>, EgressError>> {
        let words = format!(
            "could not resolve {host}: failed to lookup address information: \
             nodename nor servname provided, or not known ({})",
            host.to_ascii_uppercase()
        );
        Box::pin(async move { Err(EgressError::Network(words)) })
    }
}

/// Answers every lookup with one public address.
struct PublicResolver;

impl Resolver for PublicResolver {
    fn lookup(&self, _host: &str, _port: u16) -> BoxFuture<Result<Vec<IpAddr>, EgressError>> {
        Box::pin(async move { Ok(vec!["93.184.216.34".parse().unwrap()]) })
    }
}

/// Fails every hop with a TLS failure's cause chain, the host in it.
struct TlsFailing;

impl Transport for TlsFailing {
    fn send(&self, hop: Hop) -> BoxFuture<Result<HttpResponse, EgressError>> {
        let host = reqwest_host(&hop.url);
        let words = format!(
            "error sending request: client error (Connect): invalid peer certificate: \
             certificate not valid for name \"{host}\"; certificate is only valid for \
             DnsName(\"other.example.test\") or DnsName(\"*.{}\")",
            host.to_ascii_uppercase()
        );
        Box::pin(async move { Err(EgressError::Network(words)) })
    }
}

/// The host of a URL, as written in it.
fn reqwest_host(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    rest.split(['/', ':']).next().unwrap_or("").to_string()
}

fn client(resolver: Arc<dyn Resolver>, transport: Arc<dyn Transport>) -> NetEgress {
    let directory = Directory::empty().account(ACCOUNT, endpoint("https", HOST, 443));
    NetEgress::with_seams(
        Arc::new(directory),
        keychain(),
        CollectAudit::new(),
        Seams {
            resolver,
            transport,
            limits: roomy(),
        },
    )
}

/// The words of a network failure; panics on anything else.
fn network(result: Result<HttpResponse, EgressError>, what: &str) -> String {
    match result {
        Err(EgressError::Network(words)) => words,
        Err(other) => panic!("{what}: expected a network failure, got {other:?}"),
        Ok(r) => panic!("{what}: expected a network failure, got HTTP {}", r.status),
    }
}

fn names_no_host(words: &str, what: &str) {
    let lower = words.to_ascii_lowercase();
    assert!(!lower.contains(HOST), "{what}: the host is named: {words}");
    assert!(
        !lower.contains("c25-words"),
        "{what}: a piece of the host is named: {words}"
    );
}

/// DR-311, DNS: a failed lookup of the configured host says it could not
/// be resolved, and why, and does not name the host (in any case).
#[tokio::test]
async fn a_dns_failure_names_the_failure_and_not_the_host() {
    let egress = client(Arc::new(FailingResolver), net::ScriptedTransport::new());
    let url = format!("https://{HOST}/v1/chat/completions");
    let words = network(
        egress.send(post(account(ACCOUNT), &url)).await,
        "a DNS failure",
    );
    assert!(words.contains("could not resolve"), "{words}");
    assert!(words.contains("nodename nor servname"), "{words}");
    names_no_host(&words, "a DNS failure");
}

/// DR-311, TLS: a certificate failure for the configured host says what
/// failed and does not name the host (in any case).
#[tokio::test]
async fn a_tls_failure_names_the_failure_and_not_the_host() {
    let egress = client(Arc::new(PublicResolver), Arc::new(TlsFailing));
    let url = format!("https://{HOST}/v1/chat/completions");
    let words = network(
        egress.send(post(account(ACCOUNT), &url)).await,
        "a TLS failure",
    );
    assert!(words.contains("invalid peer certificate"), "{words}");
    assert!(words.contains("certificate not valid for name"), "{words}");
    names_no_host(&words, "a TLS failure");
}
