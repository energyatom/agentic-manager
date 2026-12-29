//! Privilege-widening (AD-15, AD-16; story 4.17): what a config write
//! widens, and the person's confirmation of exactly that.
//!
//! `am_config::is_widening` finds the [`Widening`]s of a write by comparing
//! the project before and after it; the config writer refuses a widening
//! write unless it carries a [`WideningConsent`] that [`covers`] exactly
//! what it finds at write time, and then records one `config.widened`
//! audit entry per widening with its History entry.
//!
//! A consent has private fields: it is built only by
//! [`WideningConsent::listed`] (am-server's confirm registry, when the
//! confirm token for that list is taken; story 5.44) and
//! [`WideningConsent::typed_account_ids`] (the CLI Account commands, after
//! the typed id). `cargo xtask check-deps` allows each only there in
//! shipped code (DR-375).
//!
//! [`covers`]: WideningConsent::covers

use std::collections::BTreeSet;
use std::fmt;

/// The kinds of AD-15's widening list (part a of story 4.17). The word is
/// the `kind` of the `config.widened` audit entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WideningKind {
    /// A cap raised or removed (seat, workflow, company, step, tool, Source).
    CapRaised,
    /// A seat granted a tool.
    ToolGranted,
    /// A host pattern the seat's (or Source's) patterns did not cover.
    HostAdded,
    /// A saved link to a host no earlier link had.
    LinkHostAdded,
    /// An MCP server added.
    McpServerAdded,
    /// An MCP server's command, address, environment or tools changed: it
    /// is approved again.
    McpServerChanged,
    /// An MCP tool's action class lowered.
    ToolClassLowered,
    /// A seat's model or fallback, a capability's provider, a Source's
    /// Account or the search provider moved to another Account.
    AccountNamed,
    /// The company default model moved to another Account.
    DefaultModelAccount,
    /// Files of a linked folder or a drop folder now reach a model off this
    /// Mac.
    FolderToCloud,
    /// A capability switched on.
    CapabilityOn,
    /// A capability's provider changed to an Account.
    CapabilityProvider,
    /// A folder linked to a seat (or its path changed).
    FolderLinked,
    /// A linked folder's include patterns widened (or an exclude removed).
    FolderIncludeWidened,
    /// A linked folder's write access switched on.
    FolderWriteOn,
    /// A seat's text fallback switched on.
    TextFallbackOn,
    /// A hand-off added, retargeted or given another payload.
    HandOffAdded,
    /// An `accepts` entry added to a team.
    AcceptsAdded,
    /// An event trigger added or retargeted into another team's work.
    TriggerIntoTeam,
    /// A table granted to another team.
    GrantAdded,
    /// A human gate removed or weakened (a step's `gate:`, a hand-off's
    /// `review:`).
    GateWeakened,
    /// A step's `table:` or `document:` added or changed.
    StepOutput,
    /// The team that owns a table or a document changed.
    OwningTeam,
    /// A seat brought into a fan-out step.
    FanOutSeat,
    /// A plain step moved to another seat.
    StepSeat,
    /// A step given a Source's records as input.
    StepSource,
    /// A Source's owner, type, output, rendering or scope changed.
    SourceChanged,
    /// A Source's `cleanup` set to `delete`.
    CleanupDelete,
    /// A model's or a paid service's price lowered.
    PriceLowered,
    /// A currency rate lowered.
    RateLowered,
    /// A price added for a model or paid service that had none (owner Q18,
    /// DR-378): calls refused for having no price can now run.
    PriceAdded,
    /// A rate added for the company currency, which had none (owner Q18,
    /// DR-378): cloud calls refused for having no rate can now run.
    RateAdded,
    /// The company currency changed: every cap and budget keeps its number
    /// in the new currency (review round 1).
    CurrencyChanged,
    /// A seat moved to another team: it reaches that team's tables and the
    /// tables granted to it (review round 2).
    SeatTeamChanged,
    /// A skill folder created (a skill import).
    SkillAdded,
    /// An Account added to this Mac's list.
    AccountAdded,
    /// An Account's provider or address (`base_url`, path included) changed.
    AccountMoved,
    /// An Account's key state flipped (keyed to keyless or back).
    AccountKeyState,
    /// The write could not be classified (the project does not load).
    Unclassified,
}

impl WideningKind {
    /// The word of the audit entry's `kind`.
    pub fn as_str(self) -> &'static str {
        match self {
            WideningKind::CapRaised => "cap_raised",
            WideningKind::ToolGranted => "tool_granted",
            WideningKind::HostAdded => "host_added",
            WideningKind::LinkHostAdded => "link_host_added",
            WideningKind::McpServerAdded => "mcp_server_added",
            WideningKind::McpServerChanged => "mcp_server_changed",
            WideningKind::ToolClassLowered => "tool_class_lowered",
            WideningKind::AccountNamed => "account_named",
            WideningKind::DefaultModelAccount => "default_model_account",
            WideningKind::FolderToCloud => "folder_to_cloud",
            WideningKind::CapabilityOn => "capability_on",
            WideningKind::CapabilityProvider => "capability_provider",
            WideningKind::FolderLinked => "folder_linked",
            WideningKind::FolderIncludeWidened => "folder_include_widened",
            WideningKind::FolderWriteOn => "folder_write_on",
            WideningKind::TextFallbackOn => "text_fallback_on",
            WideningKind::HandOffAdded => "hand_off_added",
            WideningKind::AcceptsAdded => "accepts_added",
            WideningKind::TriggerIntoTeam => "trigger_into_team",
            WideningKind::GrantAdded => "grant_added",
            WideningKind::GateWeakened => "gate_weakened",
            WideningKind::StepOutput => "step_output",
            WideningKind::OwningTeam => "owning_team",
            WideningKind::FanOutSeat => "fan_out_seat",
            WideningKind::StepSeat => "step_seat",
            WideningKind::StepSource => "step_source",
            WideningKind::SourceChanged => "source_changed",
            WideningKind::CleanupDelete => "cleanup_delete",
            WideningKind::PriceLowered => "price_lowered",
            WideningKind::RateLowered => "rate_lowered",
            WideningKind::PriceAdded => "price_added",
            WideningKind::RateAdded => "rate_added",
            WideningKind::CurrencyChanged => "currency_changed",
            WideningKind::SeatTeamChanged => "seat_team_changed",
            WideningKind::SkillAdded => "skill_added",
            WideningKind::AccountAdded => "account_added",
            WideningKind::AccountMoved => "account_moved",
            WideningKind::AccountKeyState => "account_key_state",
            WideningKind::Unclassified => "unclassified",
        }
    }

    /// Whether the kind is one of an Account of this Mac's list (what a
    /// typed Account id may confirm).
    pub fn is_account(self) -> bool {
        matches!(
            self,
            WideningKind::AccountAdded | WideningKind::AccountMoved | WideningKind::AccountKeyState
        )
    }
}

/// One widening of a write: its kind, the file, what it touches (a seat,
/// workflow step, team, table, document, Source, server or Account id), the
/// value (a host pattern, tool id, folder id, Account id, amount; never
/// content) and the sentence the confirmation shows. The subject and value
/// come from config, which a Proposal's model text may have written, so a
/// reader shows them as untrusted text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Widening {
    pub kind: WideningKind,
    pub file: String,
    pub subject: String,
    pub value: String,
    pub sentence: String,
}

impl Widening {
    /// What a consent compares: kind, file, subject, value and the
    /// sentence shown (which holds the amounts: a consent to raise a cap to
    /// 3 never covers raising it to 300).
    fn key(&self) -> Key {
        (
            self.kind,
            self.file.clone(),
            self.subject.clone(),
            self.value.clone(),
            self.sentence.clone(),
        )
    }
}

/// A consent's key of one widening.
type Key = (WideningKind, String, String, String, String);

/// A fingerprint of `widenings` (their keys, in order): Reload's confirm
/// token and an import's plan are bound to it, so a token issued for one
/// list never confirms another.
pub fn fingerprint(widenings: &[Widening]) -> String {
    // Each field is prefixed by its length in bytes, so no field's text can
    // be read as a separator (review round 2).
    let mut out = String::new();
    for w in widenings {
        for field in [w.kind.as_str(), &w.file, &w.subject, &w.value, &w.sentence] {
            out.push_str(&format!("{}:{field}", field.len()));
        }
        out.push('\n');
    }
    out
}

/// What the person confirmed.
#[derive(Clone, PartialEq, Eq)]
enum Scope {
    /// Exactly this list, as shown before the confirm token was taken.
    Listed(Vec<Key>),
    /// Every Account widening of these Account ids, and nothing else.
    Accounts(BTreeSet<String>),
}

/// The person's confirmation of a widening write (AD-15). Built only by
/// its two constructors, each named in shipped code only where the
/// confirmation is taken (check-deps, DR-375); no `Default`, no
/// `Deserialize`.
#[derive(Clone, PartialEq, Eq)]
pub struct WideningConsent {
    scope: Scope,
}

impl fmt::Debug for WideningConsent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.scope {
            Scope::Listed(list) => write!(f, "WideningConsent(listed: {})", list.len()),
            Scope::Accounts(ids) => write!(f, "WideningConsent(accounts: {})", ids.len()),
        }
    }
}

impl WideningConsent {
    /// The confirmation of exactly the widenings `shown` (am-server's
    /// confirm registry, when the confirm token bound to them is taken).
    pub fn listed(shown: &[Widening]) -> WideningConsent {
        WideningConsent {
            scope: Scope::Listed(shown.iter().map(Widening::key).collect()),
        }
    }

    /// The confirmation, by typing each Account's id at the terminal, of
    /// the Account widenings of `ids` (AD-15 *Record*: the typed name
    /// stands in for the token only for a patch that adds or changes that
    /// Account).
    pub fn typed_account_ids<I: IntoIterator<Item = String>>(ids: I) -> WideningConsent {
        WideningConsent {
            scope: Scope::Accounts(ids.into_iter().collect()),
        }
    }

    /// Whether this consent covers a write that widens exactly `found`: a
    /// listed consent when the lists hold the same widenings; a typed-id
    /// consent when each is an Account widening of a typed id. Story 4.18c
    /// (owner, 2026-12-17): never a write that sets `cleanup: delete`,
    /// which only a Reload confirmed with the Source id typed takes in.
    pub fn covers(&self, found: &[Widening]) -> bool {
        if found.iter().any(|w| w.kind == WideningKind::CleanupDelete) {
            return false;
        }
        match &self.scope {
            Scope::Listed(list) => {
                let mut a: Vec<_> = list.clone();
                let mut b: Vec<_> = found.iter().map(Widening::key).collect();
                a.sort();
                b.sort();
                a == b
            }
            Scope::Accounts(ids) => found
                .iter()
                .all(|w| w.kind.is_account() && ids.contains(&w.subject)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(kind: WideningKind, subject: &str, value: &str) -> Widening {
        Widening {
            kind,
            file: "f".into(),
            subject: subject.into(),
            value: value.into(),
            sentence: String::new(),
        }
    }

    #[test]
    fn a_listed_consent_covers_exactly_its_list() {
        let a = w(WideningKind::HostAdded, "s", "a.example.org");
        let b = w(WideningKind::CapRaised, "s", "per_run");
        let c = WideningConsent::listed(&[a.clone(), b.clone()]);
        assert!(c.covers(&[b.clone(), a.clone()]));
        assert!(!c.covers(std::slice::from_ref(&a)));
        assert!(!c.covers(&[a.clone(), b, a]));
        assert!(WideningConsent::listed(&[]).covers(&[]));
    }

    #[test]
    fn a_typed_id_covers_only_that_accounts_widenings() {
        let c = WideningConsent::typed_account_ids(["x".to_string()]);
        assert!(c.covers(&[w(WideningKind::AccountAdded, "x", "x")]));
        assert!(!c.covers(&[w(WideningKind::AccountAdded, "y", "y")]));
        assert!(!c.covers(&[w(WideningKind::CapRaised, "x", "x")]));
    }
}
