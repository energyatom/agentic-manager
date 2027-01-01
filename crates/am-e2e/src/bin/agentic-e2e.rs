//! `agentic-e2e serve …`: the browser tests' server (story 5.5a). It is
//! `agentic serve` itself ([`am_app::serve`]) with a Keychain in memory and
//! a network that is a file, so no test reaches a real key or provider.
//!
//! `AGENTIC_E2E_ANSWERS` names a JSON file, `{"<METHOD> <url>": {"status":
//! 200, "body": "…", "type": "…"}}`, read again for each request; any other
//! request cannot be reached. `type` is the content type, `application/json`
//! without one. In place of one answer a list may stand (story 5.4): the
//! first whose `has` is in the request's body, or that has none, answers.
//! Beside it, `<file>.log` gets one line for each request (`request GET
//! <url>`) and each Keychain call (`keychain set <id>`), never a value.
//!
//! `AGENTIC_E2E_LOCALE` and `AGENTIC_E2E_TIMEZONE` are this Mac's region
//! settings to the first-run wizard (story 5.16); without them it has none.
//!
//! `AGENTIC_E2E_DISK` names a file, read again at each look (story 5.19):
//! `away` has every recorded disk not connected, `fails` has the tool that
//! names a disk fail; anything else, or no file, is this Mac as it is.
//!
//! It runs only on a home folder in the temporary folder, so never on the
//! owner's own. It is built only with am-e2e's feature `e2e-server`, never in a release,
//! and it is no part of `agentic` (`no_test_server.rs`, `release_deps.rs`).
#![forbid(unsafe_code)]

#[cfg(not(debug_assertions))]
compile_error!("agentic-e2e is a test server: it is never built without debug assertions");

use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use am_app::cli::OwnerSide;
use am_app::exec_clean::EXEC_CLEAN;
use am_app::locale::SystemLocale;
use am_app::runtime::Places;
use am_app::serve::{ServeOutput, ServeParts, serve};
use am_domain::net::HttpMethod;
use am_domain::{
    BoxFuture, EgressClient, EgressError, HttpRequest, HttpResponse, IdentityError,
    ProjectIdentity, RootIdentity, SecretError, SecretStore, SecretString, VolumeState,
};
use am_testkit::FakeSecretStore;

/// AD-15 *Test server*: whether `path`, which may not be there yet, lies in
/// this Mac's temporary folder with every link followed.
fn in_the_temporary_folder(path: &Path) -> bool {
    let plain = path
        .components()
        .all(|c| matches!(c, Component::RootDir | Component::Normal(_)));
    let there = path.ancestors().find_map(|p| p.canonicalize().ok());
    let temporary = std::env::temp_dir().canonicalize();
    plain && matches!((there, temporary), (Some(p), Ok(t)) if p.starts_with(&t))
}

/// The answers file and its log.
struct Answers(PathBuf);

impl Answers {
    fn log(&self, line: &str) {
        let mut path = self.0.clone().into_os_string();
        path.push(".log");
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .expect("the log opens");
        writeln!(file, "{line}").expect("the log is written");
    }

    /// The answer to `asked` with the body `sent`, if the file has one now.
    fn to(&self, asked: &str, sent: &[u8]) -> Option<Answer> {
        let text = std::fs::read(&self.0).ok()?;
        let all: serde_json::Value = serde_json::from_slice(&text).ok()?;
        let answer = match all.get(asked)? {
            serde_json::Value::Array(list) => {
                let sent = String::from_utf8_lossy(sent);
                list.iter()
                    .find(|a| a["has"].as_str().is_none_or(|has| sent.contains(has)))?
            }
            one => one,
        };
        Some(Answer {
            status: u16::try_from(answer["status"].as_u64()?).ok()?,
            body: answer["body"].as_str()?.to_string(),
            kind: answer["type"]
                .as_str()
                .unwrap_or("application/json")
                .to_string(),
            wait: std::time::Duration::from_millis(answer["wait_ms"].as_u64().unwrap_or(0)),
        })
    }
}

/// One answer of the file; `kind` is its content type, `wait` how long
/// after its status the body comes (story 5.6: a call in flight).
struct Answer {
    status: u16,
    body: String,
    kind: String,
    wait: std::time::Duration,
}

/// The network: the answers file.
struct FileNetwork(Arc<Answers>);

impl EgressClient for FileNetwork {
    fn send(&self, request: HttpRequest) -> BoxFuture<Result<HttpResponse, EgressError>> {
        let method = match request.method {
            HttpMethod::Get => "GET",
            HttpMethod::Post => "POST",
            HttpMethod::Delete => "DELETE",
        };
        let asked = format!("{method} {}", request.url);
        self.0.log(&format!("request {asked}"));
        let answer = self.0.to(&asked, &request.body);
        Box::pin(async move {
            let Some(Answer {
                status,
                body,
                kind,
                wait,
            }) = answer
            else {
                return Err(EgressError::Network("no answer in the file".into()));
            };
            let (send, chunks) = tokio::sync::mpsc::channel(1);
            tokio::spawn(async move {
                tokio::time::sleep(wait).await;
                let _ = send.send(Ok(body.into_bytes())).await;
            });
            Ok(HttpResponse {
                status,
                headers: vec![("content-type".into(), kind)],
                body: am_net::channel_body(chunks),
            })
        })
    }
}

/// The Keychain: in memory, each call logged by its name and Account.
struct LoggedKeys {
    keys: Arc<FakeSecretStore>,
    answers: Arc<Answers>,
}

impl SecretStore for LoggedKeys {
    fn exists(&self, account: &str) -> Result<bool, SecretError> {
        self.answers.log(&format!("keychain exists {account}"));
        self.keys.exists(account)
    }
    fn get(&self, account: &str) -> Result<Option<SecretString>, SecretError> {
        self.answers.log(&format!("keychain get {account}"));
        self.keys.get(account)
    }
    fn set(&self, account: &str, secret: SecretString) -> Result<(), SecretError> {
        self.answers.log(&format!("keychain set {account}"));
        self.keys.set(account, secret)
    }
    fn delete(&self, account: &str) -> Result<(), SecretError> {
        self.answers.log(&format!("keychain delete {account}"));
        self.keys.delete(account)
    }
    fn list_names(&self) -> Result<Vec<String>, SecretError> {
        self.answers.log("keychain list");
        Err(SecretError::Store("the test server lists no names".into()))
    }
}

/// This Mac's disks, but for what the disk file says now (story 5.19).
struct FileDisk {
    mac: Arc<dyn ProjectIdentity>,
    file: Option<PathBuf>,
}

impl FileDisk {
    fn says(&self, what: &str) -> bool {
        let read = self.file.as_ref().map(std::fs::read_to_string);
        read.is_some_and(|text| text.is_ok_and(|t| t.trim() == what))
    }
}

impl ProjectIdentity for FileDisk {
    fn root(&self, root: &Path) -> Result<RootIdentity, IdentityError> {
        if self.says("fails") {
            return Err(IdentityError::Tool {
                tool: "the test server's disk tool".into(),
                output: "nothing".into(),
            });
        }
        self.mac.root(root)
    }
    fn locate(&self, recorded: &RootIdentity) -> Result<VolumeState, IdentityError> {
        if self.says("away") {
            return Ok(VolumeState::Unmounted);
        }
        self.mac.locate(recorded)
    }
    fn mac_name(&self) -> Result<String, IdentityError> {
        self.mac.mac_name()
    }
}

/// The environment's `name`; missing or empty, this Mac does not say it.
fn said(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

fn main() {
    // Epic org-seats-ui story 11 (AD-13): the isolated parser is started
    // through this mode, first in `main`, as `agentic` does.
    let mut raw = std::env::args_os().skip(1);
    if raw.next().is_some_and(|a| a == EXEC_CLEAN) {
        let not_started = am_app::exec_clean::run(raw.collect());
        eprintln!("{}", not_started.reason);
        std::process::exit(not_started.code);
    }
    served();
}

#[tokio::main]
async fn served() {
    am_app::logging::install_stderr();
    am_app::logging::install_panic_hook();
    println!("AGENTIC E2E TEST SERVER: keys in memory, answers from a file");
    let args: Vec<String> = std::env::args().skip(1).collect();
    let answers = std::env::var_os("AGENTIC_E2E_ANSWERS");
    let (Some("serve"), Some(file)) = (args.first().map(String::as_str), answers) else {
        eprintln!("usage: AGENTIC_E2E_ANSWERS=<file.json> agentic-e2e serve --project <path> …");
        std::process::exit(2);
    };
    let places = Places::from_env().expect("HOME is set");
    let home = PathBuf::from(std::env::var_os("HOME").expect("HOME is set"));
    if !(in_the_temporary_folder(&home) && in_the_temporary_folder(&places.app_data)) {
        eprintln!(
            "agentic-e2e runs only on a home folder a test made in the temporary folder; HOME is not one, so nothing was opened"
        );
        std::process::exit(2);
    }
    let answers = Arc::new(Answers(PathBuf::from(file)));
    let network = answers.clone();
    let parts = ServeParts {
        owner: OwnerSide {
            places,
            identity: Arc::new(FileDisk {
                mac: am_app::identity::system(),
                file: std::env::var_os("AGENTIC_E2E_DISK").map(PathBuf::from),
            }),
            terminal: Box::new(am_app::terminal::OwnerTerminal::new()),
        },
        secrets: Arc::new(LoggedKeys {
            keys: FakeSecretStore::new(),
            answers,
        }),
        egress: Arc::new(move |_, _, _| Arc::new(FileNetwork(network.clone()))),
        output: ServeOutput {
            say: |line| println!("{line}"),
            warn: |line| eprintln!("{line}"),
            stdout: || Box::new(std::io::stdout()),
        },
        extend: |builder, _, _, _| builder,
        locale: || SystemLocale {
            identifier: said("AGENTIC_E2E_LOCALE"),
            timezone: said("AGENTIC_E2E_TIMEZONE"),
        },
    };
    let code = serve(&args[1..], parts).await;
    std::process::exit(code);
}
