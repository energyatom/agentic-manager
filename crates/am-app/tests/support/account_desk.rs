//! Story 5.5a: `accounts add` and `accounts remove` left the command line for
//! the Account card in Models & Costs. The tests that set up or take away an
//! Account with those words keep them: [`accounts`] here has the signature of
//! `am_app::cli::accounts`, drives the public desk (`am_app::accounts::card`)
//! for `add` and `remove`, and hands every other word list to the command.
//!
//! It stands where the page and am-server's handler stand: it plans, shows
//! the sentence on the test's fake terminal, reads the id (and `yes`), then
//! the key at the hidden prompt when the plan asks for one, and commits with
//! the plan's binding. So a test's `line_and` still acts between the plan and
//! the commit. What the person did not confirm never reaches the desk; those
//! checks are the handler's and are tested in am-server's `accounts_api.rs`.
//!
//! No key check is asked for (`check: false`): these tests' egress fakes
//! count requests. The check has its own tests (`accounts_card.rs`,
//! `rule_12_account_card.rs`), and [`desk`] is what they build on. What the
//! desk answers is printed as it is, with no redaction in between, so a test
//! that looks for a key in the output sees the desk's own words.
//!
//! Pulled in with `#[path]`, also by am-e2e.
#![allow(dead_code)]

use std::io::Write;
use std::sync::Arc;
use std::time::Duration;

use am_app::accounts::EgressFactory;
use am_app::accounts::card::{CardParts, KeyedEgressFactory, desk as card_desk};
use am_app::cli::AccountsContext;
use am_app::runtime::Places;
use am_domain::net::EgressDirectory;
use am_domain::{
    Actor, AuditSink, ProjectIdentity, SecretStore, SecretString, Terminal, TerminalError,
};
use am_server::{
    AccountRefusal, AccountRefusalKind, AccountsDesk, AddAsk, KeyStep, NewKey, RemoveAsk,
    RemovePlanned,
};

const WITHIN: Duration = Duration::from_secs(120);

/// The person at the app's window, as am-server's handler hands them in.
pub fn person() -> Actor {
    Actor::Human {
        person: "owner".into(),
        hat: "Owner".into(),
    }
}

/// A key check that must not happen: building its client fails the test.
pub fn no_check() -> KeyedEgressFactory {
    Arc::new(
        |_: Arc<dyn EgressDirectory>, _: Arc<dyn SecretStore>, _: Arc<dyn AuditSink>| {
            panic!("no key check was asked for")
        },
    )
}

/// The desk over these parts, with no project open.
pub fn desk(
    places: &Places,
    identity: Arc<dyn ProjectIdentity>,
    secrets: Arc<dyn SecretStore>,
    egress: EgressFactory,
    check_egress: KeyedEgressFactory,
) -> Arc<dyn AccountsDesk> {
    card_desk(CardParts {
        places: places.clone(),
        identity,
        secrets,
        egress,
        check_egress,
        project: None,
    })
}

enum Words {
    Add {
        id: String,
        provider: String,
        name: Option<String>,
        base_url: Option<String>,
        no_key: bool,
    },
    Remove {
        id: String,
        keep_key: bool,
    },
}

/// The words of `add` and `remove` the tests use; anything else (`--force`,
/// a missing value) is `None` and goes to the command, which refuses it.
fn read(args: &[String]) -> Option<Words> {
    let (verb, rest) = args.split_first()?;
    let (id, mut rest) = rest.split_first()?;
    if id.starts_with("--") {
        return None;
    }
    let id = id.clone();
    match verb.as_str() {
        "add" => {
            let (mut provider, mut name, mut base_url, mut no_key) = (None, None, None, false);
            while let Some((flag, after)) = rest.split_first() {
                rest = after;
                if flag == "--no-key" {
                    no_key = true;
                    continue;
                }
                let (value, after) = rest.split_first()?;
                rest = after;
                let slot = match flag.as_str() {
                    "--provider" => &mut provider,
                    "--name" => &mut name,
                    "--base-url" => &mut base_url,
                    _ => return None,
                };
                *slot = Some(value.clone());
            }
            Some(Words::Add {
                id,
                provider: provider?,
                name,
                base_url,
                no_key,
            })
        }
        "remove" => match rest {
            [] => Some(Words::Remove {
                id,
                keep_key: false,
            }),
            [flag] if flag == "--keep-key" => Some(Words::Remove { id, keep_key: true }),
            _ => None,
        },
        _ => None,
    }
}

/// Why nothing was committed: the exit code and the words.
struct Stop(i32, String);

impl From<AccountRefusal> for Stop {
    fn from(refusal: AccountRefusal) -> Stop {
        let fix = refusal.fix.map(|f| format!(" {f}")).unwrap_or_default();
        let details = refusal
            .details
            .map(|d| format!("\n{d}"))
            .unwrap_or_default();
        Stop(1, format!("{}{fix}{details}", refusal.words))
    }
}

impl From<TerminalError> for Stop {
    fn from(e: TerminalError) -> Stop {
        match e {
            TerminalError::Interrupted => Stop(130, "interrupted".into()),
            TerminalError::TimedOut => Stop(1, "not typed within 2 minutes".into()),
            other => Stop(1, format!("nothing was typed ({other})")),
        }
    }
}

/// `agentic accounts <args>` as these tests always ran it.
pub async fn accounts(
    args: &[String],
    ctx: AccountsContext,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let Some(words) = read(args) else {
        return am_app::cli::accounts(args, ctx, out, err).await;
    };
    let AccountsContext {
        places,
        identity,
        mut terminal,
        secrets,
        egress,
    } = ctx;
    let desk = desk(&places, identity, secrets, egress, no_check());
    let done = match words {
        Words::Add {
            id,
            provider,
            name,
            base_url,
            no_key,
        } => {
            let ask = || AddAsk {
                id: id.clone(),
                provider: provider.clone(),
                name: name.clone(),
                base_url: base_url.clone(),
                no_key,
            };
            add(desk.as_ref(), terminal.as_mut(), &id, ask).await
        }
        Words::Remove { id, keep_key } => remove(desk.as_ref(), terminal.as_mut(), &id, keep_key),
    };
    match done {
        Ok(words) => {
            writeln!(out, "agentic: {words}").unwrap();
            0
        }
        Err(Stop(code, words)) => {
            writeln!(err, "agentic: {words}").unwrap();
            code
        }
    }
}

fn typed_id(terminal: &mut dyn Terminal, id: &str) -> Result<(), Stop> {
    terminal.show(&format!(
        "\nTo confirm, type the Account's id ({id}) within 2 minutes: "
    ));
    if terminal.read_line(Some(WITHIN))?.trim() == id {
        Ok(())
    } else {
        Err(Stop(1, "what was typed is not the Account's id".into()))
    }
}

fn typed_yes(terminal: &mut dyn Terminal, question: &str) -> Result<(), Stop> {
    terminal.discard_typed_ahead();
    terminal.show(question);
    if terminal.read_line(Some(WITHIN))?.trim() == "yes" {
        Ok(())
    } else {
        Err(Stop(1, "`yes` was not typed".into()))
    }
}

async fn add(
    desk: &dyn AccountsDesk,
    terminal: &mut dyn Terminal,
    id: &str,
    ask: impl Fn() -> AddAsk,
) -> Result<String, Stop> {
    let planned = desk.plan_add(ask())?;
    terminal.show(&planned.sentence);
    typed_id(terminal, id)?;
    let key = match planned.key {
        KeyStep::New | KeyStep::SameAsStored => {
            terminal.show(&format!("Key for '{id}' (not shown): "));
            Some(terminal.read_secret()?)
        }
        KeyStep::Reused | KeyStep::None => None,
    };
    let new_key = |looks_wrong_ok: bool| NewKey {
        key: key
            .as_ref()
            .map(|k| SecretString::new(k.expose_secret().to_string())),
        check: false,
        looks_wrong_ok,
    };
    let done = match desk
        .add(person(), ask(), planned.binding.clone(), new_key(false))
        .await
    {
        // A key without its provider's prefix is stored only after a yes.
        Err(refusal) if refusal.kind == AccountRefusalKind::KeyLooksWrong => {
            terminal.show(&format!("Warning: {}\n", refusal.words));
            typed_yes(terminal, "Type yes to store it anyway: ")?;
            desk.add(person(), ask(), planned.binding, new_key(true))
                .await?
        }
        done => done?,
    };
    Ok(told(done))
}

fn remove(
    desk: &dyn AccountsDesk,
    terminal: &mut dyn Terminal,
    id: &str,
    keep_key: bool,
) -> Result<String, Stop> {
    let ask = || RemoveAsk {
        id: id.to_string(),
        keep_key,
    };
    let binding = match desk.plan_remove(ask())? {
        RemovePlanned::Confirm { sentence, binding } => {
            terminal.show(&sentence);
            typed_id(terminal, id)?;
            typed_yes(
                terminal,
                "Type yes to remove it (any other answer removes nothing): ",
            )?;
            binding
        }
        // Confirmed before a crash: nothing is typed again, and the page's
        // button sends the token alone.
        RemovePlanned::Finish { binding, .. } => binding,
    };
    Ok(told(desk.remove(person(), ask(), binding)?))
}

/// What the page tells the person, with the History entry it links to.
fn told(done: am_api::AccountDoneDto) -> String {
    match done.entry_id {
        Some(entry) => format!("{} (entry {entry})", done.words),
        None => done.words,
    }
}
