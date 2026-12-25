//! Adding an Account from its card (story 5.5a; AD-12, AD-15, AD-17).
//!
//! [`plan`] writes nothing and sends nothing. It checks the provider and its
//! endpoint, this Mac's records, the id and what names it, asks the Keychain
//! only whether it holds a key under the id, and gives the sentence the
//! person confirms with a hash of everything it read (the binding).
//!
//! [`add`] is the confirmed second call. In order, and the first that fails
//! ends it with nothing written: a person asks; the same plan still gives
//! the same binding; the key can be a key (or is the one the Keychain
//! holds); the provider is asked about a new one ([`super::key_check`]),
//! unless the person chose not to before any refusal; then, under `user.lock`, what was
//! read is read again, the key is stored (create-only), and the file, its
//! History entry and the `account_added` record commit together. When that
//! write fails, the key this add stored is deleted again.

use am_api::AccountDoneDto;
use am_domain::Actor;
use am_server::{AccountRefusal, AccountRefusalKind as Kind, AddAsk, KeyStep, NewKey};

use super::card::{Desk, blocking, digest, no, person_only, stopped};
use super::error_words::{key_not_checked, key_refused};
use super::key_check::{Checked, check};
use super::*;

const NOT_ADDED: &str = "No Account was added and no key was read or stored";
/// What a refused add did not do, once a key was typed.
const NOT_ADDED_NOR_STORED: &str = "No Account was added and no key was stored";

/// The owner's rule for a compatible server's address (EXPERIENCE.md).
const NOT_LAN: &str =
    "Agentic Manager only calls servers on this Mac or on the internet, not on your local network.";

/// Where the calls would go, and whether they carry a key.
struct Target {
    endpoint: AccountEndpoint,
    no_key: bool,
}

/// What this Mac's records and projects say, read again under the lock.
struct Reads {
    standing: Standing,
    scan: Scan,
    /// The user store confirmed this id with a key for this very provider
    /// and endpoint: only then is a held key reused without typing it.
    confirmed: bool,
}

impl Reads {
    /// Everything read, as one hash.
    fn digest(&self) -> String {
        digest(&[
            &format!("{:?}", self.standing.file.sha256),
            &format!("{:?}", self.scan.uses),
            &format!("{:?}", self.scan.unreachable),
            &self.confirmed.to_string(),
        ])
    }

    /// Whether `now`, read under the lock, still stands where this read
    /// stood: the app's own write of another Account may have come between.
    fn still(&self, now: &Reads, id: &str) -> bool {
        self.standing.still(&now.standing, id, false)
            && self.scan.uses == now.scan.uses
            && self.scan.unreachable == now.scan.unreachable
            && self.confirmed == now.confirmed
    }
}

pub(super) struct Plan {
    pub(super) sentence: String,
    pub(super) host_words: String,
    pub(super) key: KeyStep,
    pub(super) binding: String,
    target: Target,
    reads: Reads,
}

/// Whether `url` names a computer on the local network.
fn on_the_lan(url: &str) -> bool {
    let Ok(target) = am_net::url_target(url) else {
        return false;
    };
    match target.ip {
        Some(std::net::IpAddr::V4(ip)) => ip.is_private() || ip.is_link_local(),
        Some(std::net::IpAddr::V6(ip)) => ip.is_unique_local() || ip.is_unicast_link_local(),
        None => target.host.trim_end_matches('.').ends_with(".local"),
    }
}

fn target(places: &Places, ask: &AddAsk) -> Result<Target, AccountRefusal> {
    let invalid = |words: String| no(Kind::Invalid, words);
    if !is_model_provider(&ask.provider) {
        return Err(invalid(format!(
            "the provider given is not one an Account can be added for (anthropic, openai, openai-compatible or ollama). {NOT_ADDED}"
        )));
    }
    if ask.base_url.as_deref().is_some_and(on_the_lan) {
        return Err(invalid(format!(
            "{NOT_LAN} Give the address of one of those. {NOT_ADDED}"
        )));
    }
    // A key pasted into the address is never shown or written.
    if ask.base_url.as_deref().is_some_and(change::holds_a_key) {
        return Err(invalid(format!(
            "the server URL holds a secret-looking value; a key is never part of an address, it is typed in the key field. {NOT_ADDED}"
        )));
    }
    let own_address = matches!(ask.provider.as_str(), OPENAI_COMPATIBLE | OLLAMA);
    if ask.base_url.is_some() && !own_address {
        return Err(invalid(format!(
            "a server URL is given only for an OpenAI-compatible or an Ollama Account: the provider given has its own. {NOT_ADDED}"
        )));
    }
    let endpoint = endpoint_of(&ask.provider, ask.base_url.as_deref(), "Server URL")
        .map_err(|why| invalid(format!("{why}. {NOT_ADDED}")))?;
    if endpoint.loopback {
        let own = crate::egress::ProjectDirectory::for_accounts(places).own_ports();
        if own.contains(&endpoint.port) {
            return Err(invalid(format!(
                "{NOT_LAN} That address is Agentic Manager itself: {}. {NOT_ADDED}",
                crate::egress::own_server_words(endpoint.port)
            )));
        }
    }
    not_a_taken_port(places, &endpoint, NOT_ADDED).map_err(stopped(Kind::Invalid))?;
    // Story 4.43 (DR-274): an Ollama Account never has a key.
    let no_key = ask.no_key || ask.provider == OLLAMA;
    if no_key && !endpoint.loopback {
        return Err(invalid(format!(
            "only a server on this Mac, at http://127.0.0.1:<port>, can go without a key: a remote one always needs one. {NOT_ADDED}"
        )));
    }
    Ok(Target { endpoint, no_key })
}

fn read(places: &Places, ask: &AddAsk, target: &Target) -> Result<Reads, AccountRefusal> {
    let id = &ask.id;
    let standing = stand(places, NOT_ADDED).map_err(stopped(Kind::Failed))?;
    if reserved(id) {
        return Err(no(
            Kind::Invalid,
            format!(
                "'{id}' is a reserved local Account: it is always available and is never added. {NOT_ADDED}"
            ),
        ));
    }
    if standing.file.has(id) {
        return Err(no(
            Kind::Invalid,
            format!(
                "this Mac already has an Account '{id}' (in {USER_ACCOUNTS_FILE}). {NOT_ADDED}; choose another id"
            ),
        ));
    }
    if !am_config::is_config_id(id) {
        return Err(no(
            Kind::Invalid,
            format!(
                "what was given is not an Account id: use lowercase letters, digits and single hyphens (kebab-case), for example `cloud-main`. {NOT_REPEATED}. {NOT_ADDED}"
            ),
        ));
    }
    let confirmed = !target.no_key
        && key_use::confirmed_destination(places, id)
            .map_err(|why| no(Kind::Failed, format!("{why}. {NOT_ADDED}")))?
            .is_some_and(|d| {
                d.names(&ask.provider, &target.endpoint) && d.key_state() == KeyState::Stored
            });
    Ok(Reads {
        scan: crate::user::scan(places, id),
        standing,
        confirmed,
    })
}

/// The sentence the person confirms; `held` is whether the Keychain already
/// holds a key for the id.
fn sentence(
    desk: &Desk,
    ask: &AddAsk,
    target: &Target,
    reads: &Reads,
    held: bool,
) -> Result<String, AccountRefusal> {
    let (id, endpoint) = (&ask.id, &target.endpoint);
    let reused = if held {
        // Where that key was last confirmed, also when a removal followed.
        let last = match key_use::last_confirmed(&desk.places, id) {
            Ok(Some(d)) => format!(" It was last confirmed for {}.", d.words()),
            Ok(None) => " No confirmation of it is recorded on this Mac.".to_string(),
            Err(why) => return Err(no(Kind::Failed, format!("{why}. {NOT_ADDED}"))),
        };
        let typed = if reads.confirmed {
            ""
        } else {
            " This Mac has no confirmation of that key for this provider and endpoint, so you will type it once more, hidden, to show it is yours."
        };
        format!(
            " This Mac's Keychain already holds a key for '{id}': that key is reused, and it will be sent to {}.{last}{typed}",
            endpoint.base_url
        )
    } else {
        String::new()
    };
    let carries = if target.no_key {
        " with no key: no key is read or stored, and its calls carry no credential.".to_string()
    } else {
        format!(", with a key kept only in this Mac's Keychain.{reused}")
    };
    let named = if reads.scan.uses.is_empty() {
        "Nothing in the projects this Mac knows names it yet.".to_string()
    } else {
        format!(
            "Already naming it, and brought into force by this add: {}.",
            reads.scan.uses_words()
        )
    };
    let unreached = reads.scan.unreachable_words(desk.identity.as_ref());
    Ok(format!(
        "Adding the Account '{id}' (provider {}) on this Mac, for every project: its calls go to {}{carries} {named}{}",
        ask.provider,
        endpoint.goes_to(),
        not_checked(&unreached)
    ))
}

pub(super) fn plan(desk: &Desk, ask: &AddAsk) -> Result<Plan, AccountRefusal> {
    let target = target(&desk.places, ask)?;
    let reads = read(&desk.places, ask, &target)?;
    // Owner answer (a), 2026-11-29 (AD-15): a person confirms only what they
    // can read whole, so both sentences are checked before any Keychain call.
    let plain = sentence(desk, ask, &target, &reads, false)?;
    let with_key = if target.no_key {
        None
    } else {
        Some(sentence(desk, ask, &target, &reads, true)?)
    };
    if std::iter::once(&plain)
        .chain(with_key.as_ref())
        .any(|s| !change::shown_whole(s))
    {
        return Err(no(Kind::Invalid, change::not_shown_whole(NOT_ADDED)));
    }
    // Presence only (AD-17); a keyless add asks no Keychain (story 2.10).
    let (key, sentence) = match with_key {
        None => (KeyStep::None, plain),
        Some(with_key) => match desk.secrets.exists(&ask.id) {
            Ok(false) => (KeyStep::New, plain),
            Ok(true) if reads.confirmed => (KeyStep::Reused, with_key),
            Ok(true) => (KeyStep::SameAsStored, with_key),
            Err(e) => {
                return Err(no(
                    Kind::Failed,
                    format!("the Keychain cannot be read ({e}). {NOT_ADDED}"),
                ));
            }
        },
    };
    let host_words = if target.endpoint.loopback {
        format!("On this Mac · {}", target.endpoint.host_shown())
    } else {
        format!("Calls will go to {}", target.endpoint.host)
    };
    let binding = digest(&[
        &format!("{ask:?}"),
        &sentence,
        &host_words,
        &format!("{key:?}"),
        &reads.digest(),
    ]);
    Ok(Plan {
        sentence,
        host_words,
        key,
        binding,
        target,
        reads,
    })
}

/// The key as typed, once it can be used for `step`: trimmed, and one the
/// Keychain can take, or the same as the one it holds. Never repeated.
fn typed_key(
    desk: &Desk,
    ask: &AddAsk,
    step: KeyStep,
    typed: Option<SecretString>,
    looks_wrong_ok: bool,
) -> Result<Option<SecretString>, AccountRefusal> {
    let id = &ask.id;
    if matches!(step, KeyStep::Reused | KeyStep::None) {
        return match typed {
            None => Ok(None),
            Some(_) => Err(no(
                Kind::Invalid,
                format!("a key was sent, and none is asked for; it was dropped. {NOT_ADDED}"),
            )),
        };
    }
    let Some(key) = typed.as_ref().and_then(trimmed) else {
        return Err(no(
            Kind::KeyShape,
            format!("the key field was empty: no key was typed. {NOT_ADDED_NOR_STORED}"),
        ));
    };
    if !is_key_text(&key) {
        return Err(no(
            Kind::KeyShape,
            format!(
                "what was typed is not a key: it holds a space, a quote, or a control or invisible character, which no key does. It is not shown here. {NOT_ADDED_NOR_STORED}; copy the key again"
            ),
        ));
    }
    if step == KeyStep::SameAsStored {
        return match desk.secrets.get(id) {
            Ok(Some(stored)) if same_key(&stored, &key) => Ok(Some(key)),
            Ok(Some(_)) => Err(no(
                Kind::KeyMismatch,
                format!(
                    "the key you typed does not match the key the Keychain holds for '{id}'. {NOT_ADDED_NOR_STORED}; the Keychain entry is left as it is"
                ),
            )),
            Ok(None) => Err(entry_changed(id)),
            Err(e) => Err(no(
                Kind::Failed,
                format!("the Keychain cannot be read ({e}). {NOT_ADDED_NOR_STORED}"),
            )),
        };
    }
    if let Some(starts) = odd_start(&ask.provider, &key)
        && !looks_wrong_ok
    {
        return Err(no(
            Kind::KeyLooksWrong,
            format!(
                "what you typed does not look like an {} key, which {starts}. It is not shown here. {NOT_ADDED_NOR_STORED}",
                ask.provider
            ),
        ));
    }
    Ok(Some(key))
}

fn entry_changed(id: &str) -> AccountRefusal {
    no(
        Kind::Changed,
        format!(
            "the Keychain entry for '{id}' changed since you were shown this. {NOT_ADDED_NOR_STORED}; the entry is left as it is now. Start again"
        ),
    )
}

fn changed(now: &Scan) -> AccountRefusal {
    no(
        Kind::Changed,
        format!(
            "something this was built on changed since you were shown it: this Mac's Accounts, its key, or what names it (now {}). {NOT_ADDED_NOR_STORED}; start again to see how things are now",
            now.uses_words()
        ),
    )
}

/// A planned add that no longer passes its own checks: what it was planned
/// on changed.
fn again(refusal: AccountRefusal) -> AccountRefusal {
    if refusal.kind != Kind::Invalid {
        return refusal;
    }
    AccountRefusal {
        kind: Kind::Changed,
        words: format!(
            "{} This changed since you were shown it: start again.",
            refusal.words
        ),
        ..refusal
    }
}

/// The confirmed add.
pub(super) async fn add(
    desk: Arc<Desk>,
    by: Actor,
    ask: AddAsk,
    binding: String,
    new: NewKey,
) -> Result<AccountDoneDto, AccountRefusal> {
    person_only(&by)?;
    let NewKey {
        key,
        check: wanted,
        looks_wrong_ok,
    } = new;
    let (on, asked) = (desk.clone(), ask.clone());
    let (plan, key) = blocking(move || {
        let plan = plan(&on, &asked).map_err(again)?;
        if plan.binding != binding {
            return Err(changed(&plan.reads.scan));
        }
        let key = typed_key(&on, &asked, plan.key, key, looks_wrong_ok)?;
        Ok((plan, key))
    })
    .await?;

    // Only a new key is checked, and a keyless server asked: an add that
    // reuses a Keychain entry makes no request, though its key was typed
    // again to show whose it is (AD-15 *New-key check*).
    let endpoint = &plan.target.endpoint;
    let who = provider_name(&ask.provider, endpoint);
    let at = endpoint.to_domain().to_string();
    let no_key = plan.target.no_key;
    let mut models = Vec::new();
    let mut said = None;
    let key_check = if wanted && matches!(plan.key, KeyStep::New | KeyStep::None) {
        let answer = check(
            &desk.check_egress,
            &desk.places,
            &ask.id,
            &ask.provider,
            endpoint,
            key.as_ref(),
        )
        .await;
        match answer {
            Checked::Status(401 | 403, _) if !no_key => {
                desk.refused().insert(at);
                return Err(no(Kind::KeyRefused, key_refused(&who)));
            }
            Checked::Status(status, found) => {
                desk.refused().remove(&at);
                if status != 200 {
                    said = Some(format!("{who} answered HTTP {status}"));
                }
                models = found;
                status.to_string()
            }
            Checked::NoAnswer => {
                said = Some(format!("no answer from {who} could be used"));
                "no_answer".to_string()
            }
        }
    } else if plan.key == KeyStep::New && desk.refused().contains(&at) {
        // Owner, 2026-12-24: skipping is chosen before the check, never
        // after a refusal. A reused key is not one that was refused here.
        return Err(no(
            Kind::KeyRefused,
            format!(
                "{who} refused a key typed here before, so a key for it is added only once it is checked. This one was not sent"
            ),
        ));
    } else {
        "skipped".to_string()
    };
    let said = said.map(|why| {
        if no_key {
            format!("Agentic Manager couldn't read its models: {why}.")
        } else {
            key_not_checked(&why)
        }
    });

    blocking(move || {
        let key = key.filter(|_| plan.key == KeyStep::New);
        let done = commit(&desk, &ask, &plan, key, &key_check)?;
        Ok(AccountDoneDto {
            id: ask.id,
            words: match said {
                Some(said) => format!("{} {said}", done.0),
                None => done.0,
            },
            entry_id: Some(done.1),
            models,
            key_check: Some(key_check),
        })
    })
    .await
}

/// Under `user.lock`: what was read, again; the key; the file and its
/// records. Gives the words and the History entry's id.
fn commit(
    desk: &Desk,
    ask: &AddAsk,
    plan: &Plan,
    new_key: Option<SecretString>,
    key_check: &str,
) -> Result<(String, String), AccountRefusal> {
    let (id, provider, endpoint) = (&ask.id, &ask.provider, &plan.target.endpoint);
    let (places, no_key) = (&desk.places, plan.target.no_key);
    let locked = card::lock(places, NOT_ADDED_NOR_STORED)?;
    let now = read(places, ask, &plan.target).map_err(again)?;
    if !plan.reads.still(&now, id) {
        return Err(changed(&now.scan));
    }
    // The ports again (story 2.10, review K4): an `agentic serve` may have
    // started on this one meanwhile.
    not_a_taken_port(places, endpoint, NOT_ADDED_NOR_STORED).map_err(stopped(Kind::Changed))?;
    let stored_here = match new_key {
        // Create-only (AD-17): an entry another process stored meanwhile is
        // never overwritten, deleted or used.
        Some(key) => match desk.secrets.set(id, key) {
            Ok(()) => true,
            Err(am_domain::SecretError::Exists) => return Err(entry_changed(id)),
            Err(e) => {
                return Err(no(
                    Kind::Failed,
                    format!(
                        "the key could not be stored in the Keychain ({e}). No Account was added"
                    ),
                ));
            }
        },
        None if no_key => false,
        None => match desk.secrets.exists(id) {
            Ok(true) => false,
            Ok(false) => return Err(entry_changed(id)),
            Err(e) => {
                return Err(no(
                    Kind::Failed,
                    format!("the Keychain cannot be read ({e}). {NOT_ADDED_NOR_STORED}"),
                ));
            }
        },
    };

    let references: Vec<String> = now
        .scan
        .uses
        .iter()
        .map(|(root, u)| format!("{}:{u}", root.display()))
        .collect();
    let key_state = if no_key {
        KeyState::None
    } else {
        KeyState::Stored
    };
    let note = change::note(
        "config.widened",
        id,
        vec![
            ("kind", "account_added".to_string()),
            ("provider", provider.clone()),
            ("scheme", endpoint.scheme.to_string()),
            ("host", endpoint.host.clone()),
            ("port", endpoint.port.to_string()),
            ("references", references.join(", ")),
            ("key", key_state.recorded().to_string()),
            ("confirmation", "typed_id".to_string()),
            ("key_check", key_check.to_string()),
        ],
    );
    // Story 4.17 (AD-15 *Record*): the token confirmed this Account's
    // widening, and nothing else.
    let consent = WideningConsent::typed_account_ids([id.clone()]);
    let name = ask.name.as_deref().filter(|n| !n.trim().is_empty());
    let file = &now.standing.file;
    let written = match (&file.sha256, file.exists) {
        (Some(built_on), true) => locked.writer.apply_with_audit_confirmed(
            owner(),
            am_config::add_account_edit(file, id, provider, name, endpoint.written(), key_state),
            built_on,
            vec![note],
            &consent,
        ),
        _ => am_config::new_accounts_file(id, provider, name, endpoint.written(), key_state)
            .and_then(|bytes| {
                locked.writer.create_confirmed(
                    owner(),
                    ConfigCreate {
                        file: USER_ACCOUNTS_FILE.into(),
                        bytes,
                        audit: vec![note],
                    },
                    &consent,
                )
            }),
    };
    let entry = written.map_err(|e| {
        let why = write_words(&e);
        let words = match written_pending(places, locked.history.as_ref()) {
            // The file was written (the folder sync or the History commit
            // failed after it): the next lock records the entry, and the
            // key stays.
            Some(true) => format!(
                "the Account '{id}' was written to {USER_ACCOUNTS_FILE}, but the write did not finish: {why}. Its History entry is recorded the next time this Mac's Accounts are changed; {}",
                if no_key { "it has no key" } else { "its key is in the Keychain" }
            ),
            Some(false) => format!(
                "the Account '{id}' was not added: {why}. {USER_ACCOUNTS_FILE} was not changed, and {}",
                key_undone(desk.secrets.as_ref(), id, no_key, stored_here)
            ),
            None => format!(
                "the write of the Account '{id}' stopped ({why}), and this Mac's user store could not be read to tell whether {USER_ACCOUNTS_FILE} was written; the Accounts page shows what it holds. {}",
                if no_key { "No Keychain call was made" } else { "A key this add stored is still in the Keychain" }
            ),
        };
        no(Kind::Failed, words)
    })?;
    let key = if no_key {
        "It is keyless: no key was read or stored, and its calls carry no credential."
    } else if stored_here {
        "Its key is in the Keychain."
    } else {
        "It reuses the key the Keychain already held."
    };
    Ok((
        format!(
            "Added the Account '{id}' ({provider}, {}) to this Mac's Accounts. {key}{}",
            endpoint.base_url,
            card::settled(&locked)
        ),
        entry.id,
    ))
}

/// What became of the Keychain entry when the write failed: the key this
/// add stored goes again, any other stays.
fn key_undone(secrets: &dyn SecretStore, id: &str, no_key: bool, stored_here: bool) -> String {
    if no_key {
        return "no Keychain call was made (the Account has no key)".to_string();
    }
    if !stored_here {
        return "the Keychain entry it would have reused is unchanged".to_string();
    }
    match secrets.delete(id) {
        Ok(()) => "the key this add stored was deleted from the Keychain".to_string(),
        Err(d) => format!(
            "the key this add stored could not be deleted from the Keychain ({d}); delete the entry '{id}' of service agentic-manager by hand"
        ),
    }
}
