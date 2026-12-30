//! `check-deps`: the AD-4 dependency matrix (architecture, Design Paradigm
//! table) checked against `cargo metadata`. Only normal and build edges count;
//! dev-dependencies are test scaffolding. Every workspace crate must be
//! classified here, so a new crate cannot slip past the matrix.
//!
//! Story 3.3 (AD-10, amended 2026-11-23): call-site rules beside the
//! matrix, over the shipped source under `--root` (every `.rs` of a crate
//! but its `tests/`, `benches/` and `examples/`, comments and literals left
//! out; a literal or comment that never ends fails closed):
//!
//! - `TrustedInput`'s two named constructors, `from_step_output` and
//!   `from_owner_note`, are named only in `crates/am-engine/src/` and, in
//!   am-domain, on their definition lines;
//! - `Instruction::authored` (review P14), which turns text into a trusted
//!   instruction, is named only where config or the owner's own words
//!   become one: [`INSTRUCTION_SITES`] (three am-app files), the
//!   `#[cfg(test)]` items of [`INSTRUCTION_TEST_SITES`], and am-domain's
//!   definition line.
//!
//! Story 3.5 (AD-10, the type wall), and what the rule can and cannot do.
//! `UntrustedData` has no conversion into an `Instruction`, but a string
//! can still be pulled out of `UntrustedContent::Text(s)`, `Part::Untrusted`
//! or a `TrustedInput` and handed to `Instruction::authored`. So a file in
//! [`INSTRUCTION_SITES`] may not name `UntrustedData`, `UntrustedContent`,
//! `into_content`, `Part::Untrusted`, `Part::Trusted` or `TrustedInput`, over
//! whole-file text with whitespace normalised (a glob or braced import of
//! `Part`'s variants and an alias of `Part` fail too), and no file in
//! `crates/` may alias the untrusted types or `TrustedInput`. **The limit:**
//! this bans names in a short list of am-app files that build only from
//! config or fixed text. It does not follow data: a `String` already in
//! scope in a site file (a step's output, say) can still be handed to
//! `authored`, so what a site passes in is a review check, not this rule's.
//! The rule only narrows what story 3.3's rule allows.
//!
//! Story 3.4 (AD-15, AD-28; review R12): the one Human-only resolve of an
//! Inbox item, `Writer::resolve_inbox_item`, and the Human actor's type,
//! `HumanActor`, are matched as tokens over whole files (so a split line, a
//! `use … as` or `type` alias or `<HumanActor>::new` is still seen): they
//! stand in shipped code only in am-domain (the definition and its
//! re-export), am-store's `src/lib.rs` (the resolve), the two command
//! handlers ([`RESOLVE_SITES`]) and `#[cfg(test)]` items of am-store.
//! Review S5: in am-domain only `actor.rs` and `lib.rs`'s plain re-export,
//! and in every file an `as` alias or a `pub use` of either fails.
//!
//! Story 3.6, the store slice (AD-21; the owner's condition of the third
//! re-slice and the manager's row 49, 2026-11-24): names unique in
//! `crates/`, matched as bare tokens over whole files, so a split line,
//! spacing, a path call, a function value, a turbofish, `r#` or a `use …
//! as` alias of the store's `Reader` is still seen (review round 1, R4):
//!
//! - the store's row command, `apply_row_write`, stands in shipped code
//!   only in `crates/am-store/src/` ([`ROW_HOME`]) and, since the ToolGate
//!   slice, the engine's implementation of the row-writer port
//!   ([`ROW_WRITER_IMPL`], its one caller);
//! - the readers of row content on the store's `Reader` ([`ROW_READERS`])
//!   stand there only too; the data-free receipt (`row_receipt`) is not
//!   one of them;
//! - since story 4.21, the store's import row command, `apply_row_import`,
//!   stands in shipped code only there and in golden-local's test-row
//!   seeding ([`IMPORT_SITE`], AD-21's named Import call site), and its
//!   type `RowImport` is never renamed;
//! - since story 12.1, the write of a loaded page's rows ([`PAGE_WRITE`])
//!   stands in shipped code only there and in [`PAGE_WRITE_SITE`];
//! - since story 12.25, the writes of a paid service's use
//!   ([`SERVICE_PAY`]) stand only in am-store and am-engine.
//!
//! Story 3.6, the ToolGate slice (AD-10 and AD-21 as amended 2026-11-24;
//! owner conditions Q1, Q4 and b; matrix rows 33, 37 and 43), over whole
//! files, so spacing around `.` and `::`, line breaks and qualified paths
//! are seen:
//!
//! - the port's method `write_row` stands only as the one method call in
//!   ToolGate ([`TOOLGATE`]), inside its `fn write`, and as the `fn
//!   write_row` of its trait
//!   ([`ROWS_PORT`]) and of the engine's implementation
//!   ([`ROW_WRITER_IMPL`]);
//! - `EngineResult::row_written`, the engine result's one constructor, is
//!   called by path only in ToolGate (its definition, `fn row_written`, is
//!   am-domain's);
//! - no file in `crates/` makes an alias (`use … as`, `type`) of
//!   `RowWriter` or `EngineResult`, and no file outside am-domain imports
//!   `am_domain::rows::*` or `am_domain::content::*`;
//! - the records that carry a row's data ([`ROW_RECORDS`]) stand only in
//!   am-store's source, and only am-store depends on `rusqlite` (normal,
//!   build or target-specific edges; dev-dependencies are tests), so no
//!   other crate reads a row and no engine path can pass row content to a
//!   model call but the one read path below.
//!
//! Story 3.22, "Rows reaching later steps" (AD-10, AD-43; matrix row 46):
//! the one read path widens both rules above by one name each and one
//! file. The store's snapshot reader, `row_snapshot` ([`SNAPSHOT_READER`]),
//! and its record, `RowSnapshot` ([`SNAPSHOT_RECORD`]), stand in shipped
//! code only in am-store's source and in am-engine's `row_inputs` module
//! ([`ROW_READ_SITE`]), which hands a step the rows it reads as fenced
//! untrusted data. The other readers and records stay am-store's alone,
//! there too, and an alias of `RowSnapshot` (`use … as`, `type`) fails in
//! every file. Review triage round 1, R1: that module calls the snapshot
//! reader exactly once, and its own items, `read_rows` and `RowRead`
//! ([`READ_ITEMS`]), stand only there (their definitions) and in the
//! engine's driver ([`ROW_DRIVER`]), where `read_rows` is only ever called;
//! neither is renamed in any file. Review triage round 2: the module is
//! `pub(crate)`, its snapshot call stands inside `fn read_rows`, the
//! driver names both items only inside `fn inputs_of` (T2), and `fn
//! inputs_of` names no way to take a part's text out of its fence (T3).
//!
//! Story 3.20, "Seats save documents with write_document" (AD-10, AD-29 as
//! amended 2026-12-01; matrix row 25), over whole files as 3.6's rules:
//!
//! - the document-writer port's method `record_document` stands only as the
//!   one method call in ToolGate, inside its `fn write_document_call`, and
//!   as the `fn record_document` of its trait ([`DOCUMENTS_PORT`]) and of
//!   the engine's implementation ([`DOCUMENT_WRITER_IMPL`]);
//! - the store's document command, `apply_document_write`, stands in
//!   shipped code only in `crates/am-store/src/` and, once, inside that
//!   implementation's `fn record_document`;
//! - `EngineResult::document_written` is called by path only in ToolGate;
//! - the Markdown reader `document_version_text` stands only in am-store
//!   and in `agentic gate` ([`MARKDOWN_READER_SITE`]); so does the
//!   gate-only reader of a held version, `held_version_text_for_review`
//!   (story 3.16b, AD-29 "Person review reads"), there only inside the
//!   review display `fn decide`;
//! - no file makes an alias of `DocumentWriter`, and no file outside
//!   am-domain imports `am_domain::documents::*`.
//!
//! Story 4.22, "A reviewer sees the producing step's inputs" (AD-42,
//! AD-29, AD-43): `shown_inputs` stands only in am-engine's
//! `review_inputs` module and its two callers (the review driver and
//! `agentic gate`); `read_rows` stands there only inside `fn
//! shown_inputs`, which names no way out of a fence (T3); the hand-off
//! input assembly `hand_off_input` only in the driver and that module.
//!
//! Story 4.24, "One reader for structured outputs" (AD-36 amended
//! 2026-12-07, AD-42): in am-engine's shipped code every JSON parse
//! (`from_str`, `from_slice`, `from_reader`, `Deserializer`,
//! `StreamDeserializer`, `from_string`, `deserialize`, `parse::<…Value…>`) stands
//! inside a listed `(file, fn)` site ([`STRUCTURED_SITES`]); the reply
//! sites among them call `structured::read(` in their body; and no file
//! renames `serde_json` or glob-imports it.
//!
//! The 2.8 refactor sweep, PR-A (owner approved the scope 2026-12-09):
//!
//! - DR-292: T3 covers all of am-engine's `review_inputs` module
//!   ([`SHOWN_SITE`]), so its helpers `fn fenced_as` and `fn
//!   hand_off_fences` too: there a fence exit ([`FENCE_EXITS`], `write!` or
//!   a `Debug` placeholder) stands only as the one `.into_content()` method
//!   call inside `fn fenced_as` ([`FENCE_HELPER`]), whose text is fenced
//!   again at once; `#[cfg(test)]` items are exempt.
//! - DR-309: `UntrustedData::row_text` ([`ROW_TEXT`]), which keeps a row's
//!   engine id and version outside its fence, is named in shipped code only
//!   in am-domain and in am-engine's two row-reading modules
//!   ([`ROW_TEXT_SITES`]); `#[cfg(test)]` items are exempt.
//!
//! Story 4.33a, MUST-FIX (b) (AD-10, AD-15): a Proposal's typed patches,
//! `UntrustedPatches::edit_ops` ([`EDIT_OPS`]), are named in shipped code
//! only in am-store and in am-app's applier module ([`EDIT_OPS_SITES`]);
//! every other reader shows the patches as untrusted text. `#[cfg(test)]`
//! items are exempt.

use crate::Failure;
use crate::forbid::{string_literals, strip_comments_and_strings, unterminated_finding};
use crate::seam_guard::names;
use crate::shipped::{in_ranges, sources, test_ranges};
use crate::walk::is_word;
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

/// `TrustedInput`'s two named constructors (AD-10).
const TRUSTED_CONSTRUCTORS: [&str; 2] = ["from_step_output", "from_owner_note"];

/// The one crate that calls them.
const TRUSTED_CALLER: &str = "crates/am-engine/src/";

/// The crate that defines them.
const TRUSTED_HOME: &str = "crates/am-domain/src/";

/// The shipped files that may call `Instruction::authored` (review P14):
/// am-app building a run's plan from the config snapshot (a seat's
/// instructions, a step's instruction) and the spike harness's and the
/// Account test's fixed prompts. Only am-app files: am-engine authors no
/// `Instruction` (its spike driver takes the fixed prompts from the caller).
pub const INSTRUCTION_SITES: [&str; 3] = [
    "crates/am-app/src/run.rs",
    "crates/am-app/src/spike.rs",
    "crates/am-app/src/accounts.rs",
];

/// What a file in [`INSTRUCTION_SITES`] may not name in code (story 3.5,
/// AD-10): the untrusted types, and the accessor that hands their content
/// out.
/// Review R3 adds `Part::Untrusted`, `Part::Trusted` and `TrustedInput`,
/// through which untrusted or journaled text could still be handed on.
const UNTRUSTED_NAMES: [&str; 6] = [
    "UntrustedData",
    "UntrustedContent",
    "into_content",
    "Part::Untrusted",
    "Part::Trusted",
    "TrustedInput",
];

/// The types no file in `crates/` may rename (review R3): an alias would
/// carry them past the site rule above.
const ALIASED_TYPES: [&str; 4] = [
    "UntrustedData",
    "UntrustedContent",
    "TrustedInput",
    // Story 4.17: renamed, it would hide a constructor call below.
    "WideningConsent",
];

/// Story 4.17 (AD-15, DR-375): the person's confirmation of a widening
/// write, and where shipped code may build one: `listed` only in its own
/// module and in am-server's confirm registry, whose take of the token
/// bound to the list gives the consent (story 5.44, DR-527: no route file
/// builds one); `typed_account_ids` only in its own module and in the CLI
/// Account commands (after the typed id).
const CONSENT_TYPE: &str = "WideningConsent";
const CONSENT_SITES: [(&str, &[&str]); 2] = [
    (
        "listed",
        &[
            "crates/am-domain/src/widening.rs",
            "crates/am-server/src/confirm.rs",
        ],
    ),
    (
        "typed_account_ids",
        &[
            "crates/am-domain/src/widening.rs",
            "crates/am-app/src/accounts.rs",
            "crates/am-app/src/accounts/",
        ],
    ),
];

/// Story 4.33a (AD-10): the typed-patch accessor of a Proposal's untrusted
/// patches, and where shipped code may name it: am-store, and the applier
/// (story 4.33b's module in am-app).
const EDIT_OPS: &str = "edit_ops";
const EDIT_OPS_SITES: [&str; 2] = [
    "crates/am-store/src/",
    "crates/am-app/src/proposal_apply.rs",
];

/// Story 4.33b, round 2 (AD-15): binding a config write to a Proposal and
/// the writer's apply of one. Below the API's Inbox route they take an
/// `Actor` (the person is proved by type only up to that route,
/// [`RESOLVE_SITES`]), so they are named in shipped code only on the apply
/// chain, and in am-store's `#[cfg(test)]` items.
const APPLY_BINDING_TOKENS: [&str; 2] = ["begin_proposal_intent", "apply_proposal"];
const APPLY_BINDING_SITES: [&str; 5] = [
    "crates/am-domain/src/config_history.rs",
    "crates/am-store/src/config_history.rs",
    "crates/am-store/src/lib.rs",
    "crates/am-config/src/writer.rs",
    "crates/am-app/src/proposal_apply.rs",
];

/// The shipped files whose `#[cfg(test)]` items (only) may call it: the
/// engine driver's own unit tests build plans with it.
pub const INSTRUCTION_TEST_SITES: [&str; 1] = ["crates/am-engine/src/run.rs"];

/// The Human-only resolve of an Inbox item and the Human actor's type
/// (AD-15, story 3.4), and since story 3.10 the Human-only answer of a
/// Question that offers choices, matched as tokens.
const RESOLVE_TOKENS: [&str; 3] = ["resolve_inbox_item", "HumanActor", "answer_question"];

/// Story 3.10 (AD-31): the context-window port, implemented only by am-app
/// (over am-providers' local discovery and the pinned snapshot).
const WINDOWS_PORT: &str = "ContextWindows";
const WINDOWS_HOME: &str = "crates/am-app/src/";

/// The two command handlers that may name them: the API's resolve route
/// and `agentic gate`.
pub const RESOLVE_SITES: [&str; 2] = ["crates/am-server/src/inbox.rs", "crates/am-app/src/gate.rs"];

/// Where the type is defined (review S5: only there in am-domain).
const HUMAN_HOME: &str = "crates/am-domain/src/actor.rs";

/// Where the type is re-exported, by a plain `pub use`.
const HUMAN_REEXPORT: &str = "crates/am-domain/src/lib.rs";

/// The file that defines the resolve.
const RESOLVE_HOME: &str = "crates/am-store/src/lib.rs";

/// The crate whose `#[cfg(test)]` items may name both (its own tests of
/// the resolve).
const RESOLVE_TEST_CRATE: &str = "crates/am-store/src/";

/// Story 3.20 (AD-29): the document-writer port's method, its trait's file,
/// the engine's implementation, the store's document command, the engine
/// result's constructor, the Markdown reader and its one site outside
/// am-store.
const DOCUMENT_METHOD: &str = "record_document";
const DOCUMENTS_PORT: &str = "crates/am-domain/src/documents.rs";
const DOCUMENT_WRITER_IMPL: &str = "crates/am-engine/src/document_writer.rs";
const DOCUMENT_COMMAND: &str = "apply_document_write";
const DOCUMENT_CONSTRUCTOR: &str = "document_written";
const MARKDOWN_READER: &str = "document_version_text";
const MARKDOWN_READER_SITE: &str = "crates/am-app/src/gate.rs";
/// Story 3.16b (AD-29 "Person review reads", owner 2026-12-03): the store's
/// gate-only reader of a held version, named outside am-store only in
/// [`MARKDOWN_READER_SITE`], the person review display.
const HELD_READER: &str = "held_version_text_for_review";
/// Its one function there: the review display (`decide` of `impl Gate`).
const HELD_READER_FN: &str = "decide";

/// Story 3.15 (AD-29 as amended, owner 2026-12-02: "only the hand-off input
/// assembly may read a delivered version's text, enforced by check-deps"):
/// the store's reader of a delivered document version's Markdown, and its
/// one shipped caller outside am-store: one method call inside the engine
/// driver's hand-off input assembly.
const DELIVERED_READER: &str = "delivered_document_text";
const DELIVERED_READER_FN: &str = "hand_off_input";

/// The store's row command (story 3.6, the store slice; AD-21).
const ROW_COMMAND: &str = "apply_row_write";

/// Story 4.21 (AD-21's later Import write path): the store's import row
/// command, its one shipped call site outside [`ROW_HOME`] (golden-local's
/// test-row seeding of its scratch copy) and its argument type, never
/// renamed.
const IMPORT_COMMAND: &str = "apply_row_import";
const IMPORT_SITE: &str = "crates/am-app/src/golden_local.rs";
const IMPORT_TYPES: [&str; 1] = ["RowImport"];

/// Story 12.1 (AD-21's Import write path of a loaded page): the store's
/// command that writes a page's rows and its argument type, and the one
/// shipped file outside [`ROW_HOME`] that names them (the load run).
const PAGE_WRITE: [&str; 2] = ["CommitPage", "NewLoadPage"];
const PAGE_WRITE_SITE: &str = "crates/am-engine/src/web_load.rs";

/// Story 12.25 (AD-9): the store's writes of a paid service's use and the
/// reservation they carry, and where shipped code may name them.
const SERVICE_PAY: [&str; 2] = ["ServiceCommand", "NewServiceCall"];
const SERVICE_PAY_HOMES: [&str; 2] = ["crates/am-store/", "crates/am-engine/src/"];

/// Story 4.21 (review round 2): golden-local's public seeding function,
/// named in shipped code only where it is defined ([`IMPORT_SITE`]) and
/// re-exported for tests ([`SEED_EXPORT`]), so no other command can seed a
/// project without naming the import row command.
const SEED_FN: &str = "seed_test_rows";
const SEED_EXPORT: &str = "crates/am-app/src/cli.rs";

/// The store `Reader`'s methods that read row content (story 3.6, row 49),
/// named uniquely in `crates/` (review round 1, R4).
const ROW_READERS: [&str; 4] = [
    "table_rows_of",
    "table_row_by_id",
    "row_history_of",
    "row_written_at",
];

/// The one place in shipped code that names them: am-store's own source.
const ROW_HOME: &str = "crates/am-store/src/";

/// The engine's implementation of the row-writer port: the one shipped
/// file outside am-store that names the row command (story 3.6, the
/// ToolGate slice), and the second home of `fn write_row`.
const ROW_WRITER_IMPL: &str = "crates/am-engine/src/row_writer.rs";

/// The one caller of the port's method and builder of an engine result.
const TOOLGATE: &str = "crates/am-engine/src/toolgate.rs";

/// The port's definition.
const ROWS_PORT: &str = "crates/am-domain/src/rows.rs";

/// The port's method and the engine result's constructor.
const PORT_METHOD: &str = "write_row";
const ENGINE_CONSTRUCTOR: &str = "row_written";

/// The types no file in `crates/` may rename (story 3.6): an alias would
/// carry them past the two rules above.
const PORT_TYPES: [&str; 2] = ["RowWriter", "EngineResult"];

/// The am-domain modules no other crate may glob-import.
const GLOBBED_MODULES: [&str; 2] = ["rows", "content"];

/// The records that carry a row's data (story 3.6, row 43).
const ROW_RECORDS: [&str; 2] = ["RowRecord", "RowHistoryRecord"];

/// Story 3.22 (row 46): the store's snapshot reader, a row's current
/// after-image, and the record it returns.
const SNAPSHOT_READER: &str = "row_snapshot";
const SNAPSHOT_RECORD: &str = "RowSnapshot";

/// The one shipped file outside am-store that names them: the engine's
/// read site of the rows a step reads at its start.
const ROW_READ_SITE: &str = "crates/am-engine/src/row_inputs.rs";

/// Story 3.22, review triage round 1, R1: the read site's own items (a
/// read's `part` holds a row's text), and the one file besides the read
/// site that names them, the engine's driver.
const READ_ITEMS: [&str; 2] = ["read_rows", "RowRead"];
const ROW_DRIVER: &str = "crates/am-engine/src/run.rs";

/// Story 3.22, review triage round 2: the engine's crate root, which keeps
/// the read site `pub(crate)` (T2), and the accessors that take a part's
/// text out of its `UntrustedData`, which `fn inputs_of` never names (T3).
const ENGINE_LIB: &str = "crates/am-engine/src/lib.rs";

/// Story 4.22 (AD-42 *Reviewer sees the producing step's inputs*, AD-29,
/// AD-43): the one reader of what a review is shown, and its two callers.
const SHOWN_READER: &str = "shown_inputs";
const SHOWN_SITE: &str = "crates/am-engine/src/review_inputs.rs";
const SHOWN_CALLERS: [&str; 2] = [
    "crates/am-engine/src/review.rs",
    "crates/am-app/src/gate.rs",
];
/// The hand-off input assembly, a free function of the driver since story
/// 4.22, named only there and in [`SHOWN_SITE`].
const HAND_OFF_INPUT: &str = "hand_off_input";
const FENCE_EXITS: [&str; 2] = ["content", "into_content"];

/// DR-292 (2.8 sweep): the one function of [`SHOWN_SITE`] that takes a
/// part's text out of its `UntrustedData`, by one `.into_content()` call,
/// and fences it again.
const FENCE_HELPER: &str = "fenced_as";

/// DR-309 (2.8 sweep): the constructor of a row's fenced text, and where
/// shipped code may name it besides am-domain ([`ROW_TEXT_HOME`]).
const ROW_TEXT: &str = "row_text";
const ROW_TEXT_HOME: &str = "crates/am-domain/src/";
const ROW_TEXT_SITES: [&str; 2] = [ROW_READ_SITE, SHOWN_SITE];

/// The one SQLite library, and the one crate that may depend on it.
const SQLITE: &str = "rusqlite";
const SQLITE_HOME: &str = "am-store";

/// Story 2.5 (AD-17, matrix row 23): the shipped files that may open a
/// `SecretString` by name, AD-17's components as built today: am-net's
/// request building, the am-secrets stores, and the Account commands (the
/// typed key's trim, *Add*'s stored-key check, the masked last four).
/// Later stories add theirs when they build AD-17's other components (the
/// am-store key module, 9.10; am-services, AD-45; am-server's two
/// handlers, 5.5). Tests (`crates/*/tests/`) are not shipped.
pub const EXPOSE_SITES: [&str; 4] = [
    "crates/am-net/src/lib.rs",
    "crates/am-secrets/src/lib.rs",
    "crates/am-app/src/accounts.rs",
    "crates/am-app/src/accounts/change.rs",
];

/// am-testkit's sources (its fakes, the leak scanner and its command): test
/// tooling, in no `agentic` binary.
const EXPOSE_TOOLING: &str = "crates/am-testkit/src/";

/// The one file that defines the accessor, where its `fn` is not a call.
const EXPOSE_HOME: &str = "crates/am-domain/src/secrets.rs";

/// `SecretString`'s accessor (renamed from `expose` so a text scan tells it
/// from AD-13's `CliToken::expose` and `PairingCode::expose`).
const EXPOSE: &str = "expose_secret";

/// Story 2.5 (AD-17): `expose_secret` named in shipped code outside
/// [`EXPOSE_SITES`] and am-testkit, in any form (a call, a function value,
/// a call split over lines), but its definition.
fn expose_findings(name: &str, code: &str) -> Vec<String> {
    if EXPOSE_SITES.contains(&name) || name.starts_with(EXPOSE_TOOLING) {
        return Vec::new();
    }
    token_offsets(code, EXPOSE)
        .into_iter()
        .filter(|at| {
            let before = code[..*at].trim_end();
            let defines = before.ends_with("fn")
                && !before[..before.len() - 2]
                    .chars()
                    .next_back()
                    .is_some_and(is_word);
            !(name == EXPOSE_HOME && defines)
        })
        .map(|at| {
            format!(
                "{name}:{}: names {EXPOSE}, which opens a SecretString's value; AD-17 opens an Account key only in am-net request building, the am-secrets stores and the Account commands, so shipped code names it only in {} and am-testkit (story 2.5)",
                line_at(code, at),
                EXPOSE_SITES.join(", ")
            )
        })
        .collect()
}

/// Story 4.53 (AD-17): the one file that calls `SecretStore::list_names`,
/// `agentic accounts list`'s check for entries no Account matches.
const LIST_NAMES_SITE: &str = "crates/am-app/src/accounts/orphans.rs";

/// `list_names` named in shipped code outside [`LIST_NAMES_SITE`] and
/// am-testkit, in any form but a store's (or the port's) definition of it.
fn list_names_findings(name: &str, code: &str) -> Vec<String> {
    if name == LIST_NAMES_SITE || name.starts_with(EXPOSE_TOOLING) {
        return Vec::new();
    }
    token_offsets(code, "list_names")
        .into_iter()
        .filter(|at| {
            !code[..*at]
                .trim_end()
                .strip_suffix("fn")
                .is_some_and(|b| !b.chars().next_back().is_some_and(is_word))
        })
        .map(|at| {
            format!(
                "{name}:{}: names list_names, which lists this Mac's Keychain entries; only `agentic accounts list` calls it, in {LIST_NAMES_SITE} (story 4.53; AD-17)",
                line_at(code, at)
            )
        })
        .collect()
}

/// Story 2.5, review round 1, I3 (AD-17): the redaction layer's helpers
/// stay inside am-domain. `settled` and `secret_spans` would tell how much
/// of a registered value a text matches (a prefix oracle); `key_spans`
/// matches key shapes only (manager decision, 2026-11-26: it stays public
/// for am-testkit's leak scanner, and nowhere else), and `masked_spans`
/// (story 4.49) only the values its caller gives it, under the same rule.
const REDACTION_HOME: &str = "crates/am-domain/src/";

/// `settled` (a common word) is the helper only as the redaction module's
/// item: after `redaction::`, or named in a `use` of that module.
fn redaction_findings(name: &str, code: &str) -> Vec<String> {
    if name.starts_with(REDACTION_HOME) {
        return Vec::new();
    }
    let mut found: Vec<(usize, &str)> = Vec::new();
    for helper in ["secret_spans", "key_spans", "masked_spans"] {
        if helper != "secret_spans" && name.starts_with(EXPOSE_TOOLING) {
            continue;
        }
        found.extend(
            token_offsets(code, helper)
                .into_iter()
                .map(|at| (at, helper)),
        );
    }
    for at in token_offsets(code, "settled") {
        let before = code[..at].trim_end();
        let by_path = before
            .strip_suffix("::")
            .is_some_and(|b| b.trim_end().ends_with("redaction"));
        let statement = &code[code[..at].rfind(';').map_or(0, |n| n + 1)..at];
        let in_use = token_offsets(statement, "use")
            .first()
            .is_some_and(|u| !token_offsets(&statement[*u..], "redaction").is_empty());
        if by_path || in_use {
            found.push((at, "settled"));
        }
    }
    found.sort_unstable();
    found
        .into_iter()
        .map(|(at, helper)| {
            format!(
                "{name}:{}: names {helper}, the redaction layer's own helper; it stays inside am-domain (key_spans and masked_spans also in am-testkit's leak scanner), and other crates use redact, holds_secret and StreamRedactor (story 2.5, review round 1, I3; AD-17)",
                line_at(code, at)
            )
        })
        .collect()
}

/// Story 2.5, review round 2, R1 (AD-17): the redaction layer's public
/// checks answer whether a text holds a piece of a registered secret, so,
/// like `expose_secret`, they are named only where a sink or a check calls
/// them today (the tester's grep of 2026-11-26, recorded in the plan), and
/// in their definitions. A site is allowed by its file.
pub const REDACTION_CHECK_SITES: [&str; 23] = [
    // Story 4.49 (DR-421): the older executor stores a failed call's error;
    // an error body's message is redacted again once its JSON is read.
    "crates/am-engine/src/journal.rs",
    "crates/am-providers/src/error_words.rs",
    "crates/am-domain/src/redaction.rs",
    "crates/am-config/src/lib.rs",
    "crates/am-config/src/checks.rs",
    "crates/am-app/src/logging.rs",
    "crates/am-app/src/main.rs",
    "crates/am-app/src/gate.rs",
    "crates/am-app/src/key_use.rs",
    "crates/am-app/src/accounts/change.rs",
    "crates/am-providers/src/common.rs",
    "crates/am-providers/src/anthropic.rs",
    "crates/am-providers/src/openai_compat.rs",
    "crates/am-store/src/audit.rs",
    // Story 3.17, owner decision 2026-12-03 (DR-270): the lineage route
    // redacts every string it returns.
    "crates/am-server/src/lineage.rs",
    // Story 3.27 (owner, 2026-12-03; AD-17): the routes that return stored
    // text answer through the shared helper, `redacted.rs`, the only
    // am-server file that calls `redact`; each route file fixed is listed
    // (`route_redaction_findings`).
    "crates/am-server/src/redacted.rs",
    "crates/am-server/src/runs.rs",
    "crates/am-server/src/inbox.rs",
    "crates/am-server/src/events.rs",
    // Story 4.4: the Stop everything routes read the stop flag.
    "crates/am-server/src/stop.rs",
    // Story 4.33b: the Proposal apply, Undo and own-edit routes read the
    // project store and answer through `redacted::json`.
    "crates/am-server/src/proposal.rs",
    // Story 4.14: `agentic open`'s route looks an Inbox item up (it returns
    // none of its text) and answers through `redacted::json`.
    "crates/am-server/src/open.rs",
    // Story 5.6: the budgets route (moved from runs.rs) and the costs route
    // read the project store and answer through `redacted::json`.
    "crates/am-server/src/costs.rs",
];

/// Story 3.27 (AD-17; plan R3): the am-server files, where a route that
/// reads the project store answers.
const ROUTE_HOME: &str = "crates/am-server/src/";

/// Story 3.27 (review fix 3): the one am-server file that calls the
/// redaction layer.
const ROUTE_HELPER: &str = "crates/am-server/src/redacted.rs";

/// Story 3.27 (AD-17; plan R3; review fixes 1 to 3): a shipped am-server
/// file whose code outside its test module reads the project store returns
/// stored text. A store read is the token `Reader` (under any alias, since
/// its import names it), a call of the routes' reader `read(` bare or by
/// `runs::read(`, or any `use` of `runs`' `read` (under any alias); not a
/// method `.read(`, another path's `X::read(` or `fn read(`. Such a file is
/// listed in [`REDACTION_CHECK_SITES`] and answers only through
/// `redacted::json`: `envelope::json` (by path or import), `Json` (axum's)
/// and `Response::builder` are refused there. In am-server only
/// [`ROUTE_HELPER`] names the redaction layer. Each finding names its line.
fn route_redaction_findings(name: &str, code: &str, tests: &[(usize, usize)]) -> Vec<String> {
    if !name.starts_with(ROUTE_HOME) {
        return Vec::new();
    }
    let shipped = |at: usize| !in_ranges(tests, line_at(code, at));
    let statement = |at: usize| &code[code[..at].rfind(';').map_or(0, |n| n + 1)..at];
    let in_use_of = |at: usize, module: &str| {
        let st = statement(at);
        token_offsets(st, "use")
            .first()
            .is_some_and(|u| !token_offsets(&st[*u..], module).is_empty())
    };
    let mut findings = Vec::new();
    if name != ROUTE_HELPER {
        for at in token_offsets(code, "redaction")
            .into_iter()
            .chain(token_offsets(code, "redact"))
            .filter(|at| shipped(*at))
        {
            findings.push(format!(
                "{name}:{}: names the redaction layer; in am-server only {ROUTE_HELPER} calls it, and route files answer through its redacted::json, value and text (story 3.27; AD-17)",
                line_at(code, at)
            ));
        }
    }
    let mut reads: Vec<usize> = token_offsets(code, "Reader")
        .into_iter()
        .filter(|at| shipped(*at))
        .collect();
    reads.extend(token_offsets(code, "read").into_iter().filter(|at| {
        let before = code[..*at].trim_end();
        let called = code[at + "read".len()..].trim_start().starts_with('(');
        let by_runs = before
            .strip_suffix("::")
            .is_some_and(|b| b.trim_end().ends_with("runs"));
        let path_or_method = before.ends_with('.') || before.ends_with("::");
        let defined = before
            .strip_suffix("fn")
            .is_some_and(|b| !b.chars().next_back().is_some_and(is_word));
        let imported = in_use_of(*at, "runs");
        shipped(*at) && (imported || (called && (by_runs || (!path_or_method && !defined))))
    }));
    reads.sort_unstable();
    if reads.is_empty() {
        return findings;
    }
    if !REDACTION_CHECK_SITES.contains(&name) {
        for at in &reads {
            findings.push(format!(
                "{name}:{}: reads the project store, so this route file returns stored text; it must be listed in REDACTION_CHECK_SITES (xtask/src/deps.rs) and answer through redacted::json, so every string passes the redaction layer (story 3.27; AD-17)",
                line_at(code, *at)
            ));
        }
    }
    let mut replies: Vec<(usize, &str)> = Vec::new();
    for at in token_offsets(code, "json") {
        let before = code[..at].trim_end();
        let by_path = before
            .strip_suffix("::")
            .is_some_and(|b| b.trim_end().ends_with("envelope"));
        if by_path || in_use_of(at, "envelope") {
            replies.push((at, "envelope::json"));
        }
    }
    replies.extend(
        token_offsets(code, "Json")
            .into_iter()
            .map(|at| (at, "Json")),
    );
    replies.extend(
        token_offsets(code, "builder")
            .into_iter()
            .filter(|at| {
                code[..*at]
                    .trim_end()
                    .strip_suffix("::")
                    .is_some_and(|b| b.trim_end().ends_with("Response"))
            })
            .map(|at| (at, "Response::builder")),
    );
    replies.sort_unstable();
    for (at, how) in replies.into_iter().filter(|(at, _)| shipped(*at)) {
        findings.push(format!(
            "{name}:{}: answers with {how} in a route file that reads the project store; stored text answers through redacted::json, which passes every string through the redaction layer (story 3.27; AD-17)",
            line_at(code, at)
        ));
    }
    findings
}

/// The redaction layer's public checks: `am_domain::redaction`'s `redact`,
/// `holds_secret` and `StreamRedactor`, and `am_config::looks_like_a_secret`.
const REDACTION_CHECKS: [&str; 5] = [
    "redact",
    "holds_secret",
    "holds_secret_whole",
    "StreamRedactor",
    "looks_like_a_secret",
];

/// Review round 3, S1: the CLI's redacting writer and terminal read back
/// their own redacted output, so each is named only in the files that use
/// it today (the tester's grep of 2026-11-26, recorded in the plan).
const WRITER_SITES: [(&str, &[&str]); 2] = [
    (
        "Redacting",
        &[
            "crates/am-app/src/logging.rs",
            "crates/am-app/src/accounts.rs",
            "crates/am-app/src/cli.rs",
            "crates/am-app/src/gate.rs",
            "crates/am-app/src/run.rs",
            "crates/am-app/src/main.rs",
        ],
    ),
    (
        "RedactingTerminal",
        &[
            "crates/am-app/src/logging.rs",
            "crates/am-app/src/accounts.rs",
            "crates/am-app/src/gate.rs",
        ],
    ),
];

/// am-domain's crate root, where a plain `pub use` of the module's items
/// (under their own names, so every caller still names them) is part of
/// the definition's path.
const DOMAIN_ROOT: &str = "crates/am-domain/src/lib.rs";

/// Review rounds 2 and 3 (R1, S1): a check, or the CLI's redacting writer
/// or terminal, named in shipped code outside its files, in any form (a
/// call, an import, a call through the module, a function value); and, in
/// every file, the allowed ones included, an `as` alias or a `pub use`
/// re-export of one, which would let other code call it under a name the
/// rule does not see (as 3.4's `resolve_findings` treats the Inbox
/// resolve). am-domain's own plain re-export keeps the name and is not one.
fn redaction_check_findings(name: &str, code: &str) -> Vec<String> {
    let mut found: std::collections::BTreeMap<usize, String> = std::collections::BTreeMap::new();
    let line = |at: usize| line_at(code, at);
    let reexports = pub_use_spans(code);
    let own_reexport =
        |at: usize| name == DOMAIN_ROOT && reexports.iter().any(|(s, e)| *s <= at && at < *e);
    if !REDACTION_CHECK_SITES.contains(&name) {
        for check in REDACTION_CHECKS {
            for at in token_offsets(code, check)
                .into_iter()
                .filter(|at| !own_reexport(*at))
            {
                found.insert(at, format!(
                    "{name}:{}: names {check}, one of the redaction layer's checks; each answers whether a text holds a piece of a registered secret, so shipped code names them only in the sink and check files that xtask/src/deps.rs lists as REDACTION_CHECK_SITES, and in their definitions (story 2.5, review round 2, R1; AD-17)",
                    line(at)
                ));
            }
        }
    }
    for (writer, files) in WRITER_SITES {
        if files.contains(&name) {
            continue;
        }
        for at in token_offsets(code, writer) {
            found.insert(at, format!(
                "{name}:{}: names {writer}, the CLI's redacting writer or terminal; a caller could read its own redacted output back and test guesses, so shipped code names it only in the files that xtask/src/deps.rs lists as WRITER_SITES (story 2.5, review round 3, S1; AD-17)",
                line(at)
            ));
        }
    }
    let names = REDACTION_CHECKS
        .iter()
        .copied()
        .chain(WRITER_SITES.iter().map(|(writer, _)| *writer));
    for checked in names {
        for at in token_offsets(code, checked) {
            let after = code[at + checked.len()..].trim_start();
            let aliased = after
                .strip_prefix("as")
                .is_some_and(|rest| !rest.chars().next().is_some_and(is_word));
            let in_pub_use = reexports.iter().any(|(s, e)| *s <= at && at < *e);
            let own_root = name == DOMAIN_ROOT && !aliased;
            if aliased || (in_pub_use && !own_root) {
                found.insert(at, format!(
                    "{name}:{}: {} {checked}, so other code could call it under a name the call-site rule does not see; no file, an allowed one included, aliases or re-exports the redaction layer's checks, writer or terminal (story 2.5, review round 3, S1; AD-17)",
                    line(at),
                    if aliased { "aliases" } else { "re-exports" }
                ));
            }
        }
    }
    // Review round 4, T2: a `type`, `const` or `static` item that names a
    // checked item renames it as well (`type Sink<W> = Redacting<W>;`,
    // `const SCRUB: fn(&str) -> String = redact;`), in every file.
    for keyword in ["type", "const", "static"] {
        for at in token_offsets(code, keyword) {
            if !renames(code, at, keyword) {
                continue;
            }
            let item = &code[at..item_end(code, at)];
            let named = REDACTION_CHECKS
                .iter()
                .copied()
                .chain(WRITER_SITES.iter().map(|(writer, _)| *writer))
                .find(|checked| !token_offsets(item, checked).is_empty());
            if let Some(checked) = named {
                let at_name = at + token_offsets(item, checked)[0];
                found.insert(at_name, format!(
                    "{name}:{}: a `{keyword}` item names {checked}, so other code could call it under another name the call-site rule does not see; no file, an allowed one included, renames the redaction layer's checks, writer or terminal (story 2.5, review round 4, T2; AD-17)",
                    line(at_name)
                ));
            }
        }
    }
    found.into_values().collect()
}

/// Whether the `keyword` token at `at` starts an item that can rename (a
/// `type`, `const` or `static` item): not the `'static` lifetime, not a
/// `const fn` (the whole token `fn` after it), not a const generic
/// parameter (`<const N` or `, const N`) and not a `*const` pointer (review
/// round 5, U2).
fn renames(code: &str, at: usize, keyword: &str) -> bool {
    let before = code[..at].trim_end();
    if code[..at].ends_with('\'') {
        return false;
    }
    if keyword != "const" {
        return true;
    }
    let after = code[at + keyword.len()..].trim_start();
    let fn_follows = after
        .strip_prefix("fn")
        .is_some_and(|rest| !rest.chars().next().is_some_and(is_word));
    !(fn_follows || before.ends_with('<') || before.ends_with(',') || before.ends_with('*'))
}

/// Where the item that starts at `at` ends: its first `;` outside all
/// brackets (review round 5, U2), or the end of `code`.
fn item_end(code: &str, at: usize) -> usize {
    let mut depth = 0usize;
    for (i, c) in code[at..].char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ';' if depth == 0 => return at + i,
            _ => {}
        }
    }
    code.len()
}

/// The one shipped file that builds a `SecretString` with `derived`:
/// am-net's request building (`Credential::header_value`).
const DERIVED_SITE: &str = "crates/am-net/src/lib.rs";

/// Review round 3, S2 (AD-17): `SecretString::derived` (a value not
/// registered apart from its key) named by path (`::derived`, through an
/// alias of `SecretString` or as a function value) anywhere but am-net's
/// request building; its definition is not a path, and another item named
/// `derived` (a local) is not `SecretString`'s.
///
/// Review round 4, T3: a bare `derived` token too (a macro argument such as
/// `mk!(derived)`), outside the definition's file and the files whose own
/// locals are named `derived` (am-config's migrations).
const DERIVED_LOCALS: [&str; 2] = [
    "crates/am-domain/src/secrets.rs",
    "crates/am-config/src/migrate.rs",
];

fn derived_findings(name: &str, code: &str) -> Vec<String> {
    if name == DERIVED_SITE {
        return Vec::new();
    }
    let locals_allowed = DERIVED_LOCALS.contains(&name);
    token_offsets(code, "derived")
        .into_iter()
        .filter(|at| !locals_allowed || code[..*at].trim_end().ends_with("::"))
        .map(|at| {
            format!(
                "{name}:{}: names SecretString::derived, which wraps a value the redaction layer does not register apart from its key; only am-net's request building builds one (story 2.5, review round 3, S2; AD-17)",
                line_at(code, at)
            )
        })
        .collect()
}

/// Every finding of the call-site rules on the shipped source under
/// `root`.
fn call_site_findings(root: &Path) -> Vec<String> {
    let mut findings = Vec::new();
    for source in sources(root) {
        if let Some(finding) = unterminated_finding(&source.name, &source.text) {
            findings.push(finding);
            continue;
        }
        let code = strip_comments_and_strings(&source.text);
        let tests = test_ranges(&source.text);
        for (n, line) in code.lines().enumerate() {
            let flat = line.split_whitespace().collect::<Vec<_>>().join(" ");
            let definition = |name: &str| {
                source.name.starts_with(TRUSTED_HOME)
                    && flat.contains(&format!("fn {name}"))
                    && flat.matches(name).count() == 1
            };
            for name in TRUSTED_CONSTRUCTORS {
                if !names(line, name) || source.name.starts_with(TRUSTED_CALLER) || definition(name)
                {
                    continue;
                }
                findings.push(format!(
                    "{}:{}: names TrustedInput::{name}; only am-engine builds a TrustedInput, from a clean step's journaled output or an owner's note (AD-10: its two constructors are called only in {TRUSTED_CALLER})",
                    source.name,
                    n + 1
                ));
            }
            let allowed = INSTRUCTION_SITES.contains(&source.name.as_str())
                || (INSTRUCTION_TEST_SITES.contains(&source.name.as_str())
                    && in_ranges(&tests, n + 1))
                || definition("authored");
            if INSTRUCTION_SITES.contains(&source.name.as_str()) {
                for name in UNTRUSTED_NAMES {
                    if names(line, name) {
                        findings.push(format!(
                            "{}:{}: names {name}, and this file may call Instruction::authored; a file that turns config or the owner's words into an Instruction may not name untrusted content, so no text of it can become one (AD-10: no conversion from UntrustedData to Instruction)",
                            source.name,
                            n + 1
                        ));
                    }
                }
            }
            if names(line, "authored") && !allowed {
                findings.push(format!(
                    "{}:{}: names Instruction::authored; text becomes a trusted Instruction only where config or the owner's own words do, at the sites xtask/src/deps.rs lists (AD-10; model, tool and file text is never an Instruction)",
                    source.name,
                    n + 1
                ));
            }
        }
        if INSTRUCTION_SITES.contains(&source.name.as_str()) {
            findings.extend(site_findings(&source.name, &code, &findings));
        }
        findings.extend(resolve_findings(&source.name, &code, &tests));
        findings.extend(windows_findings(&source.name, &code));
        findings.extend(row_findings(&source.name, &code));
        findings.extend(import_findings(&source.name, &code));
        findings.extend(page_write_findings(&source.name, &code));
        findings.extend(service_pay_findings(&source.name, &code));
        findings.extend(alias_findings(&source.name, &code, &ALIASED_TYPES));
        findings.extend(port_findings(&source.name, &code));
        findings.extend(document_findings(&source.name, &code));
        findings.extend(verdict_findings(&source.name, &code));
        findings.extend(record_findings(&source.name, &code));
        findings.extend(read_path_findings(&source.name, &code, &source.text));
        findings.extend(shown_findings(&source.name, &code));
        findings.extend(fence_helper_findings(
            &source.name,
            &code,
            &source.text,
            &tests,
        ));
        findings.extend(row_text_findings(&source.name, &code, &tests));
        findings.extend(expose_findings(&source.name, &code));
        findings.extend(list_names_findings(&source.name, &code));
        findings.extend(redaction_findings(&source.name, &code));
        findings.extend(redaction_check_findings(&source.name, &code));
        findings.extend(route_redaction_findings(&source.name, &code, &tests));
        findings.extend(derived_findings(&source.name, &code));
        findings.extend(structured_findings(&source.name, &code, &tests));
        findings.extend(edit_ops_findings(&source.name, &code, &tests));
        findings.extend(apply_binding_findings(&source.name, &code, &tests));
        findings.extend(consent_findings(&source.name, &code));
    }
    findings
}

/// Story 4.33a (AD-10): [`EDIT_OPS`] outside [`EDIT_OPS_SITES`], in shipped
/// code.
fn edit_ops_findings(name: &str, code: &str, tests: &[(usize, usize)]) -> Vec<String> {
    if EDIT_OPS_SITES
        .iter()
        .any(|site| name == *site || (site.ends_with('/') && name.starts_with(site)))
    {
        return Vec::new();
    }
    let lines: BTreeSet<usize> = token_offsets(code, EDIT_OPS)
        .into_iter()
        .map(|at| line_at(code, at))
        .filter(|line| !in_ranges(tests, *line))
        .collect();
    lines
        .into_iter()
        .map(|line| {
            format!(
                "{name}:{line}: names {EDIT_OPS}, a Proposal's typed patches; they are model text, so shipped code names them only in am-store and in am-app's proposal_apply module, and every other reader shows them as untrusted text (AD-10)"
            )
        })
        .collect()
}

/// Story 4.17 (AD-15, DR-375): a [`CONSENT_TYPE`] constructor named in
/// shipped code outside its [`CONSENT_SITES`] (whitespace allowed around
/// the `::`). Each finding names the constructor's line.
fn consent_findings(name: &str, code: &str) -> Vec<String> {
    let mut found: BTreeSet<(usize, &str)> = BTreeSet::new();
    for at in token_offsets(code, CONSENT_TYPE) {
        let rest = &code[at + CONSENT_TYPE.len()..];
        let trimmed = rest.trim_start();
        // A qualified path, `<WideningConsent>::listed` (review round 1).
        let trimmed = trimmed.strip_prefix('>').map_or(trimmed, str::trim_start);
        let Some(after) = trimmed.strip_prefix("::") else {
            continue;
        };
        let method = after.trim_start();
        let offset = code.len() - method.len();
        for (ctor, sites) in CONSENT_SITES {
            let named = method.starts_with(ctor)
                && !method[ctor.len()..].chars().next().is_some_and(is_word);
            let allowed = sites
                .iter()
                .any(|site| name == *site || (site.ends_with('/') && name.starts_with(site)));
            if named && !allowed {
                found.insert((line_at(code, offset), ctor));
            }
        }
    }
    found
        .into_iter()
        .map(|(line, ctor)| {
            format!(
                "{name}:{line}: builds a WideningConsent with {ctor}; the person's confirmation of a widening write is made only where it is taken: `listed` by am-server's confirm registry when the confirm token bound to that list is taken (a route takes it with `take_widening`), `typed_account_ids` by the CLI Account commands after the typed id (AD-15, DR-375)"
            )
        })
        .collect()
}

/// Story 4.33b, round 2 (AD-15): [`APPLY_BINDING_TOKENS`] outside
/// [`APPLY_BINDING_SITES`] in shipped code (am-store's `#[cfg(test)]`
/// items excepted). Each finding names its line and the method.
fn apply_binding_findings(name: &str, code: &str, tests: &[(usize, usize)]) -> Vec<String> {
    if APPLY_BINDING_SITES.contains(&name) {
        return Vec::new();
    }
    let mut found: BTreeSet<(usize, &str)> = BTreeSet::new();
    for token in APPLY_BINDING_TOKENS {
        for at in token_offsets(code, token) {
            let line = line_at(code, at);
            if name.starts_with(RESOLVE_TEST_CRATE) && in_ranges(tests, line) {
                continue;
            }
            found.insert((line, token));
        }
    }
    found
        .into_iter()
        .map(|(line, token)| {
            format!(
                "{name}:{line}: names {token}; a config write is bound to a Proposal, and a Proposal applied, only on the apply chain (the History port, am-store's adapter and Writer, the config writer and am-app's proposal_apply), which a person reaches only through the API's Inbox route (AD-15: no engine, tool, MCP or other code path applies a Proposal)"
            )
        })
        .collect()
}

/// Story 4.24: where am-engine's shipped code holds its JSON parses.
const STRUCTURED_HOME: &str = "crates/am-engine/src/";

/// Story 4.24 (AD-36 amended 2026-12-07, AD-42): the listed parse sites,
/// `(file, fn, reply)`. A reply site parses a model's reply text and must
/// call the one structured-output reader, `structured::read(`, in its
/// body; the others parse no reply text (tool-call arguments, the probe's
/// own schema constant, journaled tool calls, a cron pattern). The rule
/// trusts a non-reply site by name: such a fn must never be handed a
/// model's reply text; one that comes to read it becomes a reply site
/// (round-2 review note).
const STRUCTURED_SITES: [(&str, &str, bool); 11] = [
    ("crates/am-engine/src/schema.rs", "check", true),
    ("crates/am-engine/src/verdict.rs", "read_clear", true),
    ("crates/am-engine/src/run.rs", "reasons_in", true),
    ("crates/am-engine/src/schema.rs", "check_arguments", false),
    ("crates/am-engine/src/probe.rs", "judge_tool_call", false),
    ("crates/am-engine/src/probe.rs", "probe_schema", false),
    ("crates/am-engine/src/resume.rs", "calls_in", false),
    ("crates/am-engine/src/toolgate.rs", "binding", false),
    (
        "crates/am-engine/src/toolgate.rs",
        "document_binding",
        false,
    ),
    // Story 4.9: the tainted-read rule reads a call's arguments.
    ("crates/am-engine/src/toolgate.rs", "single_argument", false),
    ("crates/am-engine/src/scheduler.rs", "next_after", false),
];

/// A byte span of `code`: a function body's braces.
type Span = (usize, usize);

/// The parse tokens of [`structured_findings`].
/// Review fix: also serde_json's other entry points (its `Deserializer`
/// and `StreamDeserializer`, `RawValue::from_string`, and a direct
/// `deserialize` call).
const PARSE_TOKENS: [&str; 7] = [
    "from_str",
    "from_slice",
    "from_reader",
    "Deserializer",
    "StreamDeserializer",
    "from_string",
    "deserialize",
];

/// Story 4.24 (AD-36 amended 2026-12-07, AD-42): in
/// [`STRUCTURED_HOME`]'s shipped code (not `#[cfg(test)]` items), every
/// [`PARSE_TOKENS`] token and every `parse::<…>` whose type names `Value`
/// stands inside a listed site of its own file ([`STRUCTURED_SITES`]);
/// each reply site present calls `structured::read(` in its body; `use
/// serde_json as …` and a `serde_json::*` glob fail. Each finding names
/// its line.
fn structured_findings(name: &str, code: &str, tests: &[(usize, usize)]) -> Vec<String> {
    if !name.starts_with(STRUCTURED_HOME) {
        return Vec::new();
    }
    let sites: Vec<(&str, bool, Option<Span>)> = STRUCTURED_SITES
        .iter()
        .filter(|(file, ..)| *file == name)
        .map(|(_, function, reply)| (*function, *reply, fn_body(code, function)))
        .collect();
    let listed = |at: usize| {
        sites
            .iter()
            .any(|(_, _, body)| body.is_some_and(|(from, to)| (from..to).contains(&at)))
    };
    let shipped = |at: usize| !in_ranges(tests, line_at(code, at));
    let mut parses: BTreeSet<(usize, String)> = BTreeSet::new();
    for token in PARSE_TOKENS {
        for at in token_offsets(code, token) {
            if shipped(at) && !listed(at) {
                parses.insert((line_at(code, at), token.to_string()));
            }
        }
    }
    for at in token_offsets(code, "parse") {
        let Some(rest) = code[at + "parse".len()..].trim_start().strip_prefix("::") else {
            continue;
        };
        let Some(rest) = rest.trim_start().strip_prefix('<') else {
            continue;
        };
        let ty = &rest[..rest.find('>').unwrap_or(rest.len())];
        if !token_offsets(ty, "Value").is_empty() && shipped(at) && !listed(at) {
            parses.insert((line_at(code, at), "parse::<Value>".to_string()));
        }
    }
    let mut findings: Vec<String> = parses
        .into_iter()
        .map(|(line, token)| {
            format!(
                "{name}:{line}: names {token}, a JSON parse outside the listed sites; in am-engine a model's reply is parsed only after the one structured-output reader, structured::read, at the sites xtask/src/deps.rs lists (story 4.24; AD-36 amended 2026-12-07, AD-42)"
            )
        })
        .collect();
    for (function, reply, body) in &sites {
        let Some((from, to)) = body else {
            continue;
        };
        if !reply || calls_reader(&code[*from..*to]) {
            continue;
        }
        findings.push(format!(
            "{name}:{}: fn {function} parses a model's reply without calling structured::read( first; every schema-validated model output goes through the one structured-output reader before any parse (story 4.24; AD-36 amended 2026-12-07, AD-42)",
            line_at(code, *from)
        ));
    }
    let mut renamed: BTreeSet<usize> = BTreeSet::new();
    for at in token_offsets(code, "serde_json") {
        let rest = code[at + "serde_json".len()..].trim_start();
        let alias = rest
            .strip_prefix("as")
            .is_some_and(|after| !after.chars().next().is_some_and(is_word));
        // A glob, or a group holding a glob or `self as …`.
        let glob = rest.strip_prefix("::").is_some_and(|after| {
            let after = after.trim_start();
            after.starts_with('*')
                || after.strip_prefix('{').is_some_and(|group| {
                    let group = &group[..group.find('}').unwrap_or(group.len())];
                    group.contains('*')
                        || token_offsets(group, "self").into_iter().any(|at| {
                            group[at + "self".len()..]
                                .trim_start()
                                .strip_prefix("as")
                                .is_some_and(|a| !a.chars().next().is_some_and(is_word))
                        })
                })
        });
        if (alias || glob) && shipped(at) {
            renamed.insert(line_at(code, at));
        }
    }
    findings.extend(renamed.into_iter().map(|line| {
        format!(
            "{name}:{line}: renames serde_json (`use serde_json as …`, `serde_json::{{self as …}}`) or glob-imports it (`serde_json::*`); am-engine names serde_json as itself, so check-deps sees every JSON parse (story 4.24; AD-36 amended 2026-12-07)"
        )
    }));
    findings
}

/// Whether `body` calls `structured::read(` (spaces around `::` and
/// before `(` allowed; comments and literals are blanked already).
fn calls_reader(body: &str) -> bool {
    token_offsets(body, "structured").into_iter().any(|at| {
        body[at + "structured".len()..]
            .trim_start()
            .strip_prefix("::")
            .map(str::trim_start)
            .and_then(|rest| rest.strip_prefix("read"))
            .is_some_and(|rest| {
                !rest.chars().next().is_some_and(is_word) && rest.trim_start().starts_with('(')
            })
    })
}

/// Story 3.22, review triage round 1, R1 (AD-10, AD-43): [`READ_ITEMS`]
/// stand only in [`ROW_READ_SITE`] and [`ROW_DRIVER`], where `read_rows`
/// is only called (never a function value or an import); neither is
/// renamed in any file; and the read site calls the snapshot reader
/// exactly once. Review triage round 2, T2: that call stands inside `fn
/// read_rows`, both items stand in the driver only inside `fn inputs_of`,
/// and the engine's `lib.rs` keeps the module the crate's own. T3 (as the
/// manager narrowed it): `fn inputs_of` names no way to take a part's text
/// out of its `UntrustedData` ([`FENCE_EXITS`], `write!`, or a `Debug`
/// placeholder in any string there). `text` is the file as written (its
/// string literals); each finding names its line and the exact name.
fn read_path_findings(name: &str, code: &str, text: &str) -> Vec<String> {
    let mut findings: Vec<String> = alias_lines(code, &READ_ITEMS)
        .into_iter()
        .map(|(line, token)| {
            format!(
                "{name}:{line}: makes an alias of {token} (`type` or `use … as`); the read site's items are named as themselves, so check-deps sees every use of them (story 3.22: one read path; AD-10)"
            )
        })
        .collect();
    let called = |at: usize, token: &str| code[at + token.len()..].trim_start().starts_with('(');
    let within = |span: Option<(usize, usize)>, at: usize| {
        span.is_some_and(|(from, to)| (from..to).contains(&at))
    };
    if name == ROW_READ_SITE {
        let offsets = token_offsets(code, SNAPSHOT_READER);
        let read = fn_body(code, "read_rows");
        let calls = offsets
            .iter()
            .filter(|at| {
                before(code, **at) == Before::Dot
                    && called(**at, SNAPSHOT_READER)
                    && within(read, **at)
            })
            .count();
        if offsets.len() > 1 || calls != offsets.len() {
            let lines: BTreeSet<usize> = offsets.iter().map(|at| line_at(code, *at)).collect();
            for line in lines {
                findings.push(format!(
                    "{name}:{line}: names {SNAPSHOT_READER} again, or not as one method call inside fn read_rows; am-engine's row_inputs module reads a row's after-image with exactly one call of the store's snapshot reader, in fn read_rows itself (story 3.22, review triage rounds 1 and 2, R1 and T2; AD-10, AD-43)"
                ));
            }
        }
        return findings;
    }
    if name == ENGINE_LIB {
        for at in token_offsets(code, "row_inputs") {
            let head = code[..at].trim_end();
            let public = head.strip_suffix("mod").is_some_and(|rest| {
                !rest.chars().next_back().is_some_and(is_word)
                    && rest
                        .trim_end()
                        .strip_suffix("pub")
                        .is_some_and(|rest| !rest.chars().next_back().is_some_and(is_word))
            });
            if public {
                findings.push(format!(
                    "{name}:{}: declares row_inputs `pub`; the read site is the crate's own, `pub(crate) mod row_inputs`, so no other crate reads a row through it (story 3.22, review triage round 2, T2; AD-10)",
                    line_at(code, at)
                ));
            }
        }
    }
    // Story 4.22: `fn shown_inputs` also reads the producer's rows, at the
    // images its edges name, under the same rules as `fn inputs_of`.
    let (inputs, home) = if name == ROW_DRIVER {
        (fn_body(code, "inputs_of"), "inputs_of")
    } else if name == SHOWN_SITE {
        (fn_body(code, SHOWN_READER), SHOWN_READER)
    } else {
        (None, "inputs_of")
    };
    let mut named: BTreeSet<(usize, &str)> = BTreeSet::new();
    for token in READ_ITEMS {
        for at in token_offsets(code, token) {
            let allowed = within(inputs, at) && (token != "read_rows" || called(at, token));
            if !allowed {
                named.insert((line_at(code, at), token));
            }
        }
    }
    for (line, token) in named {
        findings.push(format!(
            "{name}:{line}: names {token}, an item of am-engine's row_inputs module, whose reads carry a row's text; it stands in shipped code only in that module, in the engine's driver, its run module, inside fn inputs_of, and in its review_inputs module inside fn shown_inputs, where read_rows is only called (story 3.22, review triage rounds 1 and 2, R1 and T2: one read path, fenced and tainting; story 4.22; AD-10, AD-43)"
        ));
    }
    let Some((from, to)) = inputs else {
        return findings;
    };
    let mut exits: BTreeSet<(usize, &str)> = BTreeSet::new();
    for token in FENCE_EXITS {
        for at in token_offsets(code, token)
            .into_iter()
            .filter(|at| (from..to).contains(at))
        {
            exits.insert((line_at(code, at), token));
        }
    }
    for (at, form) in write_macros(code) {
        if (from..to).contains(&at) {
            exits.insert((line_at(code, at), form));
        }
    }
    let lines = line_at(code, from)..=line_at(code, to);
    for (line, literal) in string_literals(text) {
        if lines.contains(&line) && debug_placeholder(&literal) {
            exits.insert((line, "{:?}"));
        }
    }
    for (line, token) in exits {
        findings.push(format!(
            "{name}:{line}: names {token} inside fn {home}, a way to take a part's text out of its UntrustedData; there a row's text stays fenced, so fn {home} names no content, into_content, write!, writeln! or Debug placeholder (story 3.22, review triage round 2, T3; story 4.22; AD-10)"
        ));
    }
    findings
}

/// DR-292 (2.8 sweep; AD-10): in [`SHOWN_SITE`]'s shipped code outside
/// `fn shown_inputs` (which [`read_path_findings`] checks), a fence exit
/// ([`FENCE_EXITS`], `write!`, or a `Debug` placeholder in a string) stands
/// only as one `.into_content()` method call inside `fn fenced_as`; two
/// such calls there are each a finding. The rule checks that `fn
/// fenced_as` makes exactly one `.into_content()` call, not that the text
/// is fenced again after it (that stays a review check). Review round 1 of
/// PR #131: `writeln!` counts like `write!`, and any `Debug` placeholder
/// ([`debug_placeholder`]) like `{:?}`. Each finding names its line and
/// the exact form.
fn fence_helper_findings(
    name: &str,
    code: &str,
    text: &str,
    tests: &[(usize, usize)],
) -> Vec<String> {
    if name != SHOWN_SITE {
        return Vec::new();
    }
    let within =
        |span: Option<Span>, at: usize| span.is_some_and(|(from, to)| (from..to).contains(&at));
    let shown = fn_body(code, SHOWN_READER);
    let fenced = fn_body(code, FENCE_HELPER);
    let checked = |at: usize| !within(shown, at) && !in_ranges(tests, line_at(code, at));
    let the_one = |at: usize| {
        within(fenced, at)
            && before(code, at) == Before::Dot
            && code[at + "into_content".len()..]
                .trim_start()
                .starts_with('(')
    };
    let calls = token_offsets(code, "into_content")
        .into_iter()
        .filter(|at| checked(*at) && the_one(*at))
        .count();
    let mut exits: BTreeSet<(usize, &str)> = BTreeSet::new();
    for token in FENCE_EXITS {
        for at in token_offsets(code, token)
            .into_iter()
            .filter(|at| checked(*at))
        {
            if token == "into_content" && calls == 1 && the_one(at) {
                continue;
            }
            exits.insert((line_at(code, at), token));
        }
    }
    for (at, form) in write_macros(code) {
        if checked(at) {
            exits.insert((line_at(code, at), form));
        }
    }
    let shown_lines = shown.map(|(from, to)| line_at(code, from)..=line_at(code, to));
    for (line, literal) in string_literals(text) {
        let skipped =
            shown_lines.as_ref().is_some_and(|l| l.contains(&line)) || in_ranges(tests, line);
        if !skipped && debug_placeholder(&literal) {
            exits.insert((line, "{:?}"));
        }
    }
    exits
        .into_iter()
        .map(|(line, token)| {
            format!(
                "{name}:{line}: names {token}, a way to take a part's text out of its UntrustedData; in am-engine's review_inputs module a part's text leaves its fence only by the one .into_content() call inside fn {FENCE_HELPER}, which fences it again, so fn {FENCE_HELPER}, fn hand_off_fences and the module's other shipped code name no other content, into_content, write!, writeln! or Debug placeholder (DR-292, 2.8 sweep; story 3.22's T3; AD-10)"
            )
        })
        .collect()
}

/// The `write!` and `writeln!` macro calls of `code`: each offset and the
/// form (review round 1 of PR #131: `writeln!` too).
fn write_macros(code: &str) -> Vec<(usize, &'static str)> {
    let mut out = Vec::new();
    for form in ["write", "writeln"] {
        for at in token_offsets(code, form) {
            if code[at + form.len()..].trim_start().starts_with('!') {
                out.push((
                    at,
                    if form == "write" {
                        "write!"
                    } else {
                        "writeln!"
                    },
                ));
            }
        }
    }
    out
}

/// Whether a string literal holds a `Debug` placeholder: a `{…}` (not an
/// escaped `{{`) whose format spec, after its `:`, ends in `?`, with any
/// argument name, fill, alignment, flag, width, precision or hex form
/// (`{:?}`, `{:#?}`, `{:1?}`, `{:x?}`, `{:<5?}`, `{u:>1?}`; review round 1
/// of PR #131).
fn debug_placeholder(literal: &str) -> bool {
    let chars: Vec<char> = literal.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '{' {
            if chars.get(i + 1) == Some(&'{') {
                i += 2;
                continue;
            }
            let Some(len) = chars[i + 1..].iter().position(|c| *c == '}') else {
                return false;
            };
            let inner: String = chars[i + 1..i + 1 + len].iter().collect();
            if inner
                .split_once(':')
                .is_some_and(|(_, spec)| spec.ends_with('?'))
            {
                return true;
            }
            i += len + 2;
        } else {
            i += 1;
        }
    }
    false
}

/// DR-309 (2.8 sweep; AD-10, AD-43): `UntrustedData::row_text` stands in
/// shipped code only in [`ROW_TEXT_HOME`] and [`ROW_TEXT_SITES`];
/// `#[cfg(test)]` items are exempt. Matched as a token, so a function
/// value, a split path or a call through an alias of the type is seen.
fn row_text_findings(name: &str, code: &str, tests: &[(usize, usize)]) -> Vec<String> {
    if name.starts_with(ROW_TEXT_HOME) || ROW_TEXT_SITES.contains(&name) {
        return Vec::new();
    }
    let lines: BTreeSet<usize> = token_offsets(code, ROW_TEXT)
        .into_iter()
        .map(|at| line_at(code, at))
        .filter(|line| !in_ranges(tests, *line))
        .collect();
    lines
        .into_iter()
        .map(|line| {
            format!(
                "{name}:{line}: names {ROW_TEXT}, UntrustedData's constructor of a row's fenced text with its engine id and version; it stands in shipped code only in am-domain and in am-engine's two row-reading modules, {ROW_READ_SITE} and {SHOWN_SITE} (DR-309, 2.8 sweep; AD-10, AD-43)"
            )
        })
        .collect()
}

/// Story 4.22 (AD-42 *Reviewer sees the producing step's inputs*, AD-29,
/// AD-43): [`SHOWN_READER`] stands in shipped code only in [`SHOWN_SITE`]
/// and its two callers ([`SHOWN_CALLERS`]: the AI review's assembly and
/// `agentic gate`'s review display); [`HAND_OFF_INPUT`] only in the
/// driver ([`ROW_DRIVER`]) and [`SHOWN_SITE`]. Neither is renamed. Each
/// finding names its line and the token.
fn shown_findings(name: &str, code: &str) -> Vec<String> {
    let mut findings: Vec<String> = alias_lines(code, &[SHOWN_READER, HAND_OFF_INPUT])
        .into_iter()
    .map(|(line, token)| {
        format!(
            "{name}:{line}: makes an alias of {token} (`type` or `use … as`); a reader of what a step or a review is shown is named as itself, so check-deps sees every use of it (story 4.22; AD-10, AD-42)"
        )
    })
    .collect();
    let mut flag = |token: &str, allowed: &dyn Fn(usize) -> bool, why: &str| {
        let lines: BTreeSet<usize> = token_offsets(code, token)
            .into_iter()
            .filter(|at| !allowed(*at))
            .map(|at| line_at(code, at))
            .collect();
        for line in lines {
            findings.push(format!(
                "{name}:{line}: names {token}; {why} (story 4.22; AD-10, AD-42, AD-43)"
            ));
        }
    };
    flag(
        SHOWN_READER,
        &|_| name == SHOWN_SITE || SHOWN_CALLERS.contains(&name),
        "what a review is shown is read by am-engine's review_inputs module alone, for the AI review's assembly (review.rs) and agentic gate's review display (gate.rs)",
    );
    flag(
        HAND_OFF_INPUT,
        &|_| name == ROW_DRIVER || name == SHOWN_SITE,
        "the hand-off input assembly is named only in the engine's driver (run.rs) and its review_inputs module",
    );
    findings
}

/// Review T5: the site ban over whole-file text with whitespace around `::`
/// normalised, so `Part ::Untrusted` or a path split over lines is seen, plus
/// the forms that reach `Part`'s variants without writing the path: a glob
/// or braced import (`Part::*`, `Part::{…}`) and an alias of `Part`. A name
/// already reported with its line by the per-line check is not repeated.
fn site_findings(name: &str, code: &str, earlier: &[String]) -> Vec<String> {
    let mut flat = String::new();
    let mut pending_space = false;
    for word in code.split_whitespace() {
        if !flat.is_empty() && !flat.ends_with("::") && !word.starts_with("::") {
            pending_space = true;
        }
        if pending_space {
            flat.push(' ');
            pending_space = false;
        }
        flat.push_str(word);
    }
    let mut findings = Vec::new();
    for token in UNTRUSTED_NAMES {
        let seen = earlier
            .iter()
            .any(|f| f.starts_with(&format!("{name}:")) && f.contains(&format!("names {token},")));
        if !seen && !token_offsets(&flat, token).is_empty() {
            findings.push(format!(
                "{name}: names {token} (across spaces or line breaks), and this file may call Instruction::authored; a file that turns config or the owner's words into an Instruction may not name untrusted content (AD-10: no conversion from UntrustedData to Instruction)"
            ));
        }
    }
    for form in ["Part::*", "Part::{"] {
        if flat.contains(form) {
            findings.push(format!(
                "{name}: imports Part's variants with `{form}`, and this file may call Instruction::authored; it may not reach Part::Untrusted or Part::Trusted without naming them (AD-10)"
            ));
        }
    }
    findings.extend(alias_findings(name, &flat, &["Part"]));
    findings
}

/// Story 3.5, review R3 (AD-10): a `type X = …Token…;` or a `use … Token
/// as X` of an untrusted type or `TrustedInput`, anywhere in shipped code.
fn alias_findings(name: &str, code: &str, types: &[&'static str]) -> Vec<String> {
    alias_lines(code, types)
        .into_iter()
        .map(|(line, token)| {
            format!(
                "{name}:{line}: makes an alias of {token} (`type` or `use … as`); the types are named as themselves so the call-site rules see every use of them (AD-10: no path from untrusted text to an Instruction)"
            )
        })
        .collect()
}

/// The lines (and the type) of every `type X = …Token…;` or `use … Token as
/// X` of one of `types` in `code`.
fn alias_lines(code: &str, types: &[&'static str]) -> BTreeSet<(usize, &'static str)> {
    let mut lines: BTreeSet<(usize, &'static str)> = BTreeSet::new();
    for token in types.iter().copied() {
        for at in token_offsets(code, token) {
            let after = code[at + token.len()..].trim_start();
            let renamed =
                after.starts_with("as") && !after[2..].chars().next().is_some_and(is_word);
            // The statement the token stands in: back to the last `;`, `{`
            // or `}` that is not a use group's brace is close enough to see
            // a leading `type`.
            let start = code[..at].rfind([';', '}']).map_or(0, |i| i + 1);
            let statement = &code[start..at];
            let type_alias = statement.contains('=')
                && statement
                    .split(|c: char| !is_word(c))
                    .any(|word| word == "type");
            if renamed || type_alias {
                lines.insert((line_at(code, at), token));
            }
        }
    }
    lines
}

/// What stands right before the byte offset `at` in `code`, past
/// whitespace and line breaks: `.` (a method call), `::` (a path) or the
/// keyword `fn` (a definition).
#[derive(PartialEq, Eq)]
enum Before {
    Dot,
    Path,
    Fn,
    Other,
}

fn before(code: &str, at: usize) -> Before {
    let head = code[..at].trim_end();
    if head.ends_with("::") {
        Before::Path
    } else if head.ends_with('.') {
        Before::Dot
    } else if head.ends_with("fn")
        && !head[..head.len() - 2]
            .chars()
            .next_back()
            .is_some_and(is_word)
    {
        Before::Fn
    } else {
        Before::Other
    }
}

/// Story 3.6, the ToolGate slice (AD-10, AD-21 as amended; rows 33 and
/// 37): the row-writer port's method and the engine result's constructor
/// at their sites only, no alias of either type, and no glob import of the
/// am-domain modules that define them outside am-domain.
fn port_findings(name: &str, code: &str) -> Vec<String> {
    let mut findings = Vec::new();
    let mut lines: BTreeSet<usize> = BTreeSet::new();
    // Review round 1, R2, and round 2, T1: ToolGate calls the port once,
    // inside its `fn write`.
    let offsets = token_offsets(code, PORT_METHOD);
    let calls = offsets
        .iter()
        .filter(|at| before(code, **at) == Before::Dot)
        .count();
    let write_path = fn_body(code, "write");
    for at in offsets {
        let allowed = match before(code, at) {
            Before::Dot => {
                name == TOOLGATE
                    && calls == 1
                    && write_path.is_some_and(|(from, to)| (from..to).contains(&at))
            }
            Before::Fn => name == ROWS_PORT || name == ROW_WRITER_IMPL,
            Before::Path | Before::Other => false,
        };
        if !allowed {
            lines.insert(line_at(code, at));
        }
    }
    for line in lines {
        findings.push(format!(
            "{name}:{line}: names {PORT_METHOD}, the row-writer port's method; only ToolGate (am-engine's toolgate module) calls it, once, inside its `fn write`, and it is defined only by the port in am-domain's rows module and implemented only in am-engine's row_writer module (AD-21 as amended 2026-11-24, owner Q1: one path writes a row)"
        ));
    }
    let mut lines: BTreeSet<usize> = BTreeSet::new();
    for at in token_offsets(code, ENGINE_CONSTRUCTOR) {
        if before(code, at) == Before::Path && name != TOOLGATE {
            lines.insert(line_at(code, at));
        }
    }
    for line in lines {
        findings.push(format!(
            "{name}:{line}: names EngineResult::{ENGINE_CONSTRUCTOR}, the engine result's one constructor; only ToolGate (am-engine's toolgate module) builds an EngineResult, from engine values only, and am-domain's content module defines it (AD-10 as amended 2026-11-24, owner Q4)"
        ));
    }
    for (line, token) in alias_lines(code, &PORT_TYPES) {
        findings.push(format!(
            "{name}:{line}: makes an alias of {token} (`type` or `use … as`); the row-writer port and the engine result are named as themselves so check-deps sees every use of them (AD-21, AD-10)"
        ));
    }
    if name == ROW_WRITER_IMPL {
        findings.extend(public_items(name, code, "StoreRowWriter", "row"));
    }
    if !name.starts_with("crates/am-domain/") {
        let flat = flat_paths(code);
        for module in GLOBBED_MODULES {
            if globs(&flat, module) {
                findings.push(format!(
                    "{name}: imports am_domain::{module}::* (a glob); outside am-domain the row-writer port, its types and the engine result are imported by name, so check-deps sees every use of them (AD-21, AD-10)"
                ));
            }
        }
    }
    findings
}

/// Story 3.20 (AD-10, AD-29 as amended 2026-12-01; row 25): the document
/// write's call sites. See the module docs.
fn document_findings(name: &str, code: &str) -> Vec<String> {
    let mut findings = Vec::new();
    // The port's method: one call in ToolGate, inside its
    // `fn write_document_call`; defined by the trait and its one
    // implementation.
    let offsets = token_offsets(code, DOCUMENT_METHOD);
    let calls = offsets
        .iter()
        .filter(|at| before(code, **at) == Before::Dot)
        .count();
    let call_path = fn_body(code, "write_document_call");
    let mut lines: BTreeSet<usize> = BTreeSet::new();
    for at in offsets {
        let allowed = match before(code, at) {
            Before::Dot => {
                name == TOOLGATE
                    && calls == 1
                    && call_path.is_some_and(|(from, to)| (from..to).contains(&at))
            }
            Before::Fn => name == DOCUMENTS_PORT || name == DOCUMENT_WRITER_IMPL,
            Before::Path | Before::Other => false,
        };
        if !allowed {
            lines.insert(line_at(code, at));
        }
    }
    for line in lines {
        findings.push(format!(
            "{name}:{line}: names {DOCUMENT_METHOD}, the document-writer port's method; only ToolGate (am-engine's toolgate module) calls it, once, inside its `fn write_document_call`, and it is defined only by the port in am-domain's documents module and implemented only in am-engine's document_writer module (AD-29 as amended 2026-12-01: write_document goes through ToolGate only)"
        ));
    }
    // The store's command: am-store, and once inside the implementation's
    // `fn record_document`.
    if !name.starts_with(ROW_HOME) {
        let calls = token_offsets(code, DOCUMENT_COMMAND);
        let the_one = name == DOCUMENT_WRITER_IMPL
            && calls.len() == 1
            && before(code, calls[0]) == Before::Dot
            && fn_body(code, DOCUMENT_METHOD)
                .is_some_and(|(from, to)| (from..to).contains(&calls[0]));
        let lines: BTreeSet<usize> = calls
            .into_iter()
            .filter(|_| !the_one)
            .map(|at| line_at(code, at))
            .collect();
        for line in lines {
            findings.push(format!(
                "{name}:{line}: names {DOCUMENT_COMMAND}, the store's document command; it stands in shipped code only in {ROW_HOME} and in am-engine's document_writer module, the document-writer port's implementation and its one caller (AD-29: no other engine, app, server or tool path writes a document draft)"
            ));
        }
        if name != MARKDOWN_READER_SITE {
            let lines: BTreeSet<usize> = token_offsets(code, MARKDOWN_READER)
                .into_iter()
                .map(|at| line_at(code, at))
                .collect();
            for line in lines {
                findings.push(format!(
                    "{name}:{line}: names {MARKDOWN_READER}, the store's reader of a document version's Markdown; it stands in shipped code only in {ROW_HOME} and in am-app's gate module, where a person reads a Draft with `agentic gate` (AD-29: the engine never reads a write's Markdown)"
                ));
            }
        }
        // Round 2, item 7: in the gate module, only inside its review
        // display, `fn decide`.
        let display = (name == MARKDOWN_READER_SITE)
            .then(|| fn_body(code, HELD_READER_FN))
            .flatten();
        let lines: BTreeSet<usize> = token_offsets(code, HELD_READER)
            .into_iter()
            .filter(|at| !display.is_some_and(|(from, to)| (from..to).contains(at)))
            .map(|at| line_at(code, at))
            .collect();
        for line in lines {
            findings.push(format!(
                "{name}:{line}: names {HELD_READER}, the store's gate-only reader of a held document version; it stands in shipped code only in {ROW_HOME} and in am-app's gate module's fn {HELD_READER_FN}, where a person reviews an open hand-off Review item with `agentic gate` (AD-29 \"Person review reads\")"
            ));
        }
    }
    // Story 3.15 (AD-29 as amended): the delivered version's reader stands
    // outside am-store only as one method call in the driver's hand-off
    // input assembly.
    if !name.starts_with(ROW_HOME) {
        let calls = token_offsets(code, DELIVERED_READER);
        let the_one = name == ROW_DRIVER
            && calls.len() == 1
            && before(code, calls[0]) == Before::Dot
            && fn_body(code, DELIVERED_READER_FN)
                .is_some_and(|(from, to)| (from..to).contains(&calls[0]));
        let lines: BTreeSet<usize> = calls
            .into_iter()
            .filter(|_| !the_one)
            .map(|at| line_at(code, at))
            .collect();
        for line in lines {
            findings.push(format!(
                "{name}:{line}: names {DELIVERED_READER}, the store's reader of a delivered document version's Markdown; it stands in shipped code only in {ROW_HOME} and as one method call in am-engine's fn {DELIVERED_READER_FN}, the hand-off input assembly (AD-29 as amended, story 3.15: the text goes through unparsed, fenced and tainting)"
            ));
        }
    }
    // The engine result's constructor: by path only in ToolGate.
    let lines: BTreeSet<usize> = token_offsets(code, DOCUMENT_CONSTRUCTOR)
        .into_iter()
        .filter(|at| before(code, *at) == Before::Path && name != TOOLGATE)
        .map(|at| line_at(code, at))
        .collect();
    for line in lines {
        findings.push(format!(
            "{name}:{line}: names EngineResult::{DOCUMENT_CONSTRUCTOR}, the engine result's constructor for a document write; only ToolGate (am-engine's toolgate module) builds an EngineResult, from engine values only, and am-domain's content module defines it (AD-10 as amended 2026-12-01)"
        ));
    }
    for (line, token) in alias_lines(code, &["DocumentWriter"]) {
        findings.push(format!(
            "{name}:{line}: makes an alias of {token} (`type` or `use … as`); the document-writer port is named as itself so check-deps sees every use of it (AD-29)"
        ));
    }
    if name == DOCUMENT_WRITER_IMPL {
        findings.extend(public_items(name, code, "StoreDocumentWriter", "document"));
    }
    if !name.starts_with("crates/am-domain/") && globs(&flat_paths(code), "documents") {
        findings.push(format!(
            "{name}: imports am_domain::documents::* (a glob); outside am-domain the document-writer port and its types are imported by name, so check-deps sees every use of them (AD-29)"
        ));
    }
    findings
}

/// Story 3.16 (AD-42, C4): the verdict grammar's module and its one
/// caller, the review driver.
const VERDICT_HOME: &str = "crates/am-engine/src/verdict.rs";
const VERDICT_CALLER: &str = "crates/am-engine/src/review.rs";

/// Story 3.16 (AD-42, C4): `verdict::read` is named only in the review
/// driver: a path to it (spaced or split over lines), an import of it
/// (alone, in a group or renamed), a glob or an alias of the module fails
/// in every other shipped file.
fn verdict_findings(name: &str, code: &str) -> Vec<String> {
    if name == VERDICT_HOME || name == VERDICT_CALLER {
        return Vec::new();
    }
    let mut lines: BTreeSet<usize> = BTreeSet::new();
    for at in token_offsets(code, "verdict") {
        let rest = code[at + "verdict".len()..].trim_start();
        let named = if let Some(after) = rest.strip_prefix("::") {
            let after = after.trim_start();
            if let Some(group) = after.strip_prefix('{') {
                let group = &group[..group.find('}').unwrap_or(group.len())];
                !token_offsets(group, "read").is_empty() || group.contains('*')
            } else {
                after.starts_with('*') || token_offsets(after, "read").first() == Some(&0)
            }
        } else {
            rest.starts_with("as") && !rest[2..].chars().next().is_some_and(is_word)
        };
        if named {
            lines.insert(line_at(code, at));
        }
    }
    lines
        .into_iter()
        .map(|line| {
            format!(
                "{name}:{line}: names verdict::read, the AI reviewer's verdict grammar; it is called only in {VERDICT_CALLER}, the review driver (AD-42, owner condition C4: one reader between a model reply and a released hand-off)"
            )
        })
        .collect()
}

/// The byte span of the body of `fn <function>` in `code` (its braces
/// matched; comments and literals are blanked already).
fn fn_body(code: &str, function: &str) -> Option<(usize, usize)> {
    let at = token_offsets(code, function)
        .into_iter()
        .find(|at| before(code, *at) == Before::Fn)?;
    let open = at + code[at..].find('{')?;
    let mut depth = 0usize;
    for (i, c) in code[open..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some((open, open + i));
                }
            }
            _ => {}
        }
    }
    None
}

/// Review round 1, R2: the port's implementation has two public items,
/// `pub struct <owner>` and its `pub fn new`; any other (a method, a
/// field, a `pub(crate)` item) would hand the store's `what` command on.
fn public_items(name: &str, code: &str, owner: &str, what: &str) -> Vec<String> {
    let mut lines: BTreeSet<usize> = BTreeSet::new();
    for at in token_offsets(code, "pub") {
        let item = code[at + 3..]
            .split(['(', '{', ';', ':', '<'])
            .next()
            .unwrap_or("")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if item != format!("struct {owner}") && item != "fn new" {
            lines.insert(line_at(code, at));
        }
    }
    lines
        .into_iter()
        .map(|line| {
            format!(
                "{name}:{line}: makes a public item on {owner} other than the struct and its `new`; the port's implementation hands the store's {what} command to no one but through the port (story 3.6, review round 1, R2; AD-21, AD-29)"
            )
        })
        .collect()
}

/// `code` on one line, whitespace dropped around `::`, `{`, `}` and `,`.
fn flat_paths(code: &str) -> String {
    let mut flat = String::new();
    for word in code.split_whitespace() {
        let joins = flat.ends_with("::")
            || flat.ends_with(['{', ',', '}'])
            || word.starts_with("::")
            || word.starts_with(['{', '}', ',']);
        if !flat.is_empty() && !joins {
            flat.push(' ');
        }
        flat.push_str(word);
    }
    flat
}

/// Whether the flattened `flat` glob-imports `am_domain::<module>::*`,
/// directly or inside an `am_domain::{…}` group.
fn globs(flat: &str, module: &str) -> bool {
    let glob = format!("{module}::*");
    if flat.contains(&format!("am_domain::{glob}")) {
        return true;
    }
    flat.match_indices("am_domain::{").any(|(at, open)| {
        let inner = &flat[at + open.len()..];
        let end = inner.find('}').unwrap_or(inner.len());
        inner[..end].split(',').any(|item| item.trim() == glob)
    })
}

/// Story 3.6, row 43 (owner condition b): the records that carry a row's
/// data stand in shipped code only in am-store's source. Story 3.22 (row
/// 46): the snapshot record there and in [`ROW_READ_SITE`], and never
/// under another name, in any file.
fn record_findings(name: &str, code: &str) -> Vec<String> {
    let mut findings: Vec<String> = alias_lines(code, &[SNAPSHOT_RECORD])
        .into_iter()
        .map(|(line, token)| {
            format!(
                "{name}:{line}: makes an alias of {token} (`type` or `use … as`); the record of a row's current after-image is named as itself, so check-deps sees every use of it (story 3.22: one read site; AD-10)"
            )
        })
        .collect();
    if name.starts_with(ROW_HOME) {
        return findings;
    }
    if name != ROW_READ_SITE {
        let lines: BTreeSet<usize> = token_offsets(code, SNAPSHOT_RECORD)
            .into_iter()
            .map(|at| line_at(code, at))
            .collect();
        for line in lines {
            findings.push(format!(
                "{name}:{line}: names {SNAPSHOT_RECORD}, the record of a row's current after-image; it stands in shipped code only in {ROW_HOME} and in am-engine's row_inputs module, the one site that reads a row for a step (story 3.22, owner Q4: a row reaches a model only fenced and tainting; AD-10, AD-43)"
            ));
        }
    }
    let mut named: BTreeSet<(usize, &str)> = BTreeSet::new();
    for record in ROW_RECORDS {
        for at in token_offsets(code, record) {
            named.insert((line_at(code, at), record));
        }
    }
    findings.extend(named.into_iter().map(|(line, record)| {
        format!(
            "{name}:{line}: names {record}, a record that carries a row's data; it stands in shipped code only in {ROW_HOME} (story 3.6, owner condition b; story 3.22: a step reads a row only through {SNAPSHOT_RECORD} in am-engine's row_inputs module; AD-21)"
        )
    }));
    findings
}

/// The byte offsets of `token` in `code`, as a whole token.
fn token_offsets(code: &str, token: &str) -> Vec<usize> {
    code.match_indices(token)
        .filter(|(at, _)| {
            let before = code[..*at].chars().next_back();
            let after = code[at + token.len()..].chars().next();
            !before.is_some_and(is_word) && !after.is_some_and(is_word)
        })
        .map(|(at, _)| at)
        .collect()
}

/// The 1-based line of the byte offset `at` in `code`.
fn line_at(code: &str, at: usize) -> usize {
    code[..at].matches('\n').count() + 1
}

/// The byte spans of the `pub use …;` statements of `code` (also
/// `pub(crate) use` and the like), from `pub` to the `;`.
fn pub_use_spans(code: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    for start in token_offsets(code, "pub") {
        let mut rest = code[start + 3..].trim_start();
        if let Some(scoped) = rest.strip_prefix('(') {
            let Some(close) = scoped.find(')') else {
                continue;
            };
            rest = scoped[close + 1..].trim_start();
        }
        let is_use = rest.starts_with("use") && !rest[3..].chars().next().is_some_and(is_word);
        if !is_use {
            continue;
        }
        let from = code.len() - rest.len();
        let end = code[from..].find(';').map_or(code.len(), |e| from + e + 1);
        spans.push((start, end));
    }
    spans
}

/// Story 3.4 (AD-15; reviews R12, S5): the Human-only resolve
/// (`resolve_inbox_item`) and the Human actor's type (`HumanActor`),
/// matched as tokens over the whole of one shipped file's code.
///
/// - They stand only in am-domain's `actor.rs` (the definition) and
///   `lib.rs` (its plain re-export), am-store's `lib.rs` (the resolve),
///   the two command handlers ([`RESOLVE_SITES`]), and `#[cfg(test)]`
///   items of am-store.
/// - In every file, the allowed ones included, an `as` alias of either, or
///   a `pub use` of either, fails, but am-domain `lib.rs`'s plain
///   re-export: another name, or another crate's re-export, would carry
///   them past this rule.
fn resolve_findings(name: &str, code: &str, tests: &[(usize, usize)]) -> Vec<String> {
    let pub_uses = pub_use_spans(code);
    let mut renamed: BTreeSet<usize> = BTreeSet::new();
    let mut misplaced: BTreeSet<usize> = BTreeSet::new();
    for token in RESOLVE_TOKENS {
        for at in token_offsets(code, token) {
            let line = line_at(code, at);
            let after = code[at + token.len()..].trim_start();
            let aliased =
                after.starts_with("as") && !after[2..].chars().next().is_some_and(is_word);
            let in_pub_use = pub_uses.iter().any(|(from, to)| (*from..*to).contains(&at));
            if aliased || (in_pub_use && name != HUMAN_REEXPORT) {
                renamed.insert(line);
                continue;
            }
            let allowed = name == HUMAN_HOME
                || (name == HUMAN_REEXPORT && in_pub_use)
                || name == RESOLVE_HOME
                || RESOLVE_SITES.contains(&name)
                || (name.starts_with(RESOLVE_TEST_CRATE) && in_ranges(tests, line));
            if !allowed {
                misplaced.insert(line);
            }
        }
    }
    let mut findings = Vec::new();
    for line in renamed {
        findings.push(format!(
            "{name}:{line}: renames or re-exports HumanActor, resolve_inbox_item or answer_question (`as` or `pub use`); they are named only as themselves, so this rule sees every use of them (AD-15: only a person resolves an Inbox item)"
        ));
    }
    for line in misplaced {
        findings.push(format!(
            "{name}:{line}: names HumanActor, resolve_inbox_item or answer_question; they (and HumanActor::new, which builds the one resolver) stand in shipped code only in am-domain's definition and re-export, am-store's lib.rs and the two command handlers, the API's Inbox route and `agentic gate` (AD-15: no engine, tool, MCP or other code path resolves an item or answers a Question)"
        ));
    }
    findings
}

/// Story 3.10 (AD-31): `impl ContextWindows for` (by any path) stands only
/// under [`WINDOWS_HOME`], and the port is never renamed (`as`) anywhere, so
/// no other crate can answer the engine's window reads. Each finding names
/// its line and the port.
fn windows_findings(name: &str, code: &str) -> Vec<String> {
    let mut findings = BTreeSet::new();
    for at in token_offsets(code, WINDOWS_PORT) {
        let after = code[at + WINDOWS_PORT.len()..].trim_start();
        let follows = |word: &str| {
            after.starts_with(word) && !after[word.len()..].chars().next().is_some_and(is_word)
        };
        let line = line_at(code, at);
        if follows("as") {
            findings.insert((line, "renames"));
            continue;
        }
        if !follows("for") {
            continue;
        }
        // The `impl` this `for` belongs to: the last item start before it.
        let head = &code[..at];
        let from = head.rfind([';', '{', '}']).map_or(0, |i| i + 1);
        let implemented = token_offsets(&head[from..], "impl").len() == 1;
        if implemented && !name.starts_with(WINDOWS_HOME) {
            findings.insert((line, "implements"));
        }
    }
    findings
        .into_iter()
        .map(|(line, what)| {
            format!(
                "{name}:{line}: {what} {WINDOWS_PORT}; the context-window port is implemented only in am-app, over am-providers' local discovery of the two reserved local Accounts, and never renamed (AD-31)"
            )
        })
        .collect()
}

/// Story 4.21 (AD-21's later Import write path; matrix row 12): the token
/// [`IMPORT_COMMAND`] stands in shipped code only in [`ROW_HOME`] and
/// [`IMPORT_SITE`]; the token [`SEED_FN`] only in [`IMPORT_SITE`] and
/// [`SEED_EXPORT`]; an alias of [`IMPORT_TYPES`] (`type` or `use … as`) is
/// a finding in every file. Each finding names its line and the token.
fn import_findings(name: &str, code: &str) -> Vec<String> {
    let mut findings: Vec<String> = alias_lines(code, &IMPORT_TYPES)
        .into_iter()
        .map(|(line, token)| {
            format!(
                "{name}:{line}: makes an alias of {token} (`type` or `use … as`); the import row command's type is named as itself, so check-deps sees every use of it (story 4.21; AD-21)"
            )
        })
        .collect();
    if name != IMPORT_SITE && name != SEED_EXPORT {
        let seeds: BTreeSet<usize> = token_offsets(code, SEED_FN)
            .into_iter()
            .map(|at| line_at(code, at))
            .collect();
        for line in seeds {
            findings.push(format!(
                "{name}:{line}: names {SEED_FN}, golden-local's test-row seeding; it stands in shipped code only in {IMPORT_SITE} and its re-export in {SEED_EXPORT}, so only `agentic golden-local` seeds (story 4.21)"
            ));
        }
    }
    if name.starts_with(ROW_HOME) || name == IMPORT_SITE {
        return findings;
    }
    let lines: BTreeSet<usize> = token_offsets(code, IMPORT_COMMAND)
        .into_iter()
        .map(|at| line_at(code, at))
        .collect();
    for line in lines {
        findings.push(format!(
            "{name}:{line}: names {IMPORT_COMMAND}, the store's import row command; it stands in shipped code only in am-store and in golden-local's test-row seeding of its scratch copy, AD-21's one named Import call site (story 4.21)"
        ));
    }
    findings
}

/// Story 12.1 (AD-21; owner, 2026-12-29): a [`PAGE_WRITE`] token stands in
/// shipped code only in [`ROW_HOME`] and [`PAGE_WRITE_SITE`]. A renamed
/// type does not hide the command, whose own name is a token too.
fn page_write_findings(name: &str, code: &str) -> Vec<String> {
    if name.starts_with(ROW_HOME) || name == PAGE_WRITE_SITE {
        return Vec::new();
    }
    let named: BTreeSet<(usize, &str)> = PAGE_WRITE
        .into_iter()
        .flat_map(|token| {
            token_offsets(code, token)
                .into_iter()
                .map(move |at| (at, token))
        })
        .map(|(at, token)| (line_at(code, at), token))
        .collect();
    named
        .into_iter()
        .map(|(line, token)| {
            format!(
                "{name}:{line}: names {token}, the store's write of a loaded page's rows; it stands in shipped code only in {ROW_HOME} and in {PAGE_WRITE_SITE}, the load run, AD-21's one named call site for it (story 12.1)"
            )
        })
        .collect()
}

/// Story 12.25 (AD-9): a [`SERVICE_PAY`] token stands in shipped code only
/// in [`SERVICE_PAY_HOMES`].
fn service_pay_findings(name: &str, code: &str) -> Vec<String> {
    if SERVICE_PAY_HOMES.iter().any(|home| name.starts_with(home)) {
        return Vec::new();
    }
    let named: BTreeSet<(usize, &str)> = SERVICE_PAY
        .into_iter()
        .flat_map(|token| {
            token_offsets(code, token)
                .into_iter()
                .map(move |at| (at, token))
        })
        .map(|(at, token)| (line_at(code, at), token))
        .collect();
    named
        .into_iter()
        .map(|(line, token)| {
            format!(
                "{name}:{line}: names {token}, the store's writes of a paid service's use; only the engine reserves and settles one, so it stands in shipped code only in {} (story 12.25)",
                SERVICE_PAY_HOMES.join(" and ")
            )
        })
        .collect()
}

/// Story 3.6, the store slice (AD-21; rows 48 and 49): outside
/// [`ROW_HOME`], the token `apply_row_write` (but in [`ROW_WRITER_IMPL`],
/// the ToolGate slice's one caller) or a [`ROW_READERS`] name anywhere in a
/// file's code (comments and literals left out); since story 3.22,
/// [`SNAPSHOT_READER`] outside it and [`ROW_READ_SITE`]. Each finding names
/// its line and the exact name.
fn row_findings(name: &str, code: &str) -> Vec<String> {
    if name.starts_with(ROW_HOME) {
        return Vec::new();
    }
    let mut findings = Vec::new();
    // Review round 1, R2: in the port's implementation, one call only,
    // inside its `fn write_row`.
    let calls = token_offsets(code, ROW_COMMAND);
    let the_one = name == ROW_WRITER_IMPL
        && calls.len() == 1
        && before(code, calls[0]) == Before::Dot
        && fn_body(code, PORT_METHOD).is_some_and(|(from, to)| (from..to).contains(&calls[0]));
    let lines: BTreeSet<usize> = calls
        .into_iter()
        .filter(|_| !the_one)
        .map(|at| line_at(code, at))
        .collect();
    for line in lines {
        findings.push(format!(
            "{name}:{line}: names {ROW_COMMAND}, the store's row command; it stands in shipped code only in {ROW_HOME} and in am-engine's row_writer module, the row-writer port's implementation and its one caller (the owner's condition for story 3.6: no other engine, app, server or tool path writes a row; AD-21)"
        ));
    }
    let mut named: BTreeSet<(usize, &str)> = BTreeSet::new();
    for reader in ROW_READERS {
        for at in token_offsets(code, reader) {
            named.insert((line_at(code, at), reader));
        }
    }
    for (line, reader) in named {
        findings.push(format!(
            "{name}:{line}: names {reader}, a reader of row content on the store's Reader; no shipped code outside {ROW_HOME} names it (story 3.6, manager 2026-11-24; story 3.22: a step reads a row only through {SNAPSHOT_READER} in am-engine's row_inputs module; the data-free row_receipt is allowed; AD-21)"
        ));
    }
    if name != ROW_READ_SITE {
        let lines: BTreeSet<usize> = token_offsets(code, SNAPSHOT_READER)
            .into_iter()
            .map(|at| line_at(code, at))
            .collect();
        for line in lines {
            findings.push(format!(
                "{name}:{line}: names {SNAPSHOT_READER}, the store's reader of a row's current after-image; it stands in shipped code only in {ROW_HOME} and in am-engine's row_inputs module, the one site that reads a row for a step (story 3.22, owner Q4: a row reaches a model only fenced and tainting; AD-10, AD-43)"
            ));
        }
    }
    findings
}

/// What `am-domain` may use besides std (AD-4: no IO, no async runtime).
const DOMAIN_EXTERNALS: &[&str] = &["serde", "thiserror", "jiff", "uuid"];

/// The only external crates `am-glob` may use (architecture Design
/// Paradigm table, amended 2026-11-20).
const GLOB_EXTERNALS: &[&str] = &["globset", "unicode-normalization"];

/// The only crates that may depend on `am-glob`.
const GLOB_USERS: &[&str] = &["am-config", "am-engine", "am-tools", "am-connectors"];

const GLOB: &str = "am-glob";

const ADAPTERS: &[&str] = &[
    "am-net",
    "am-providers",
    "am-tools",
    "am-connectors",
    "am-render",
    "am-services",
    "am-mcp",
    "am-extract",
    "am-secrets",
];

#[derive(Clone, Copy)]
enum Layer {
    Domain,
    /// am-glob: the one glob matcher, a leaf.
    Glob,
    Engine,
    /// am-store and am-config.
    Record,
    Adapter,
    Api,
    Server,
    /// am-app and am-desktop: anything.
    Root,
    /// am-testkit, am-e2e and xtask: exempt from the matrix.
    Exempt,
}

fn layer(name: &str) -> Option<Layer> {
    Some(match name {
        "am-domain" => Layer::Domain,
        GLOB => Layer::Glob,
        "am-engine" => Layer::Engine,
        "am-store" | "am-config" => Layer::Record,
        n if ADAPTERS.contains(&n) => Layer::Adapter,
        "am-api" => Layer::Api,
        "am-server" => Layer::Server,
        "am-app" | "am-desktop" => Layer::Root,
        "am-testkit" | "am-e2e" | "xtask" => Layer::Exempt,
        _ => return None,
    })
}

/// The workspace crates `krate` (of `layer`) may depend on, and the rule's
/// wording. `am-glob` is added for its four users only.
fn allowed(layer: Layer, krate: &str) -> Option<(Vec<&'static str>, String)> {
    let user = GLOB_USERS.contains(&krate);
    let (mut list, rule): (Vec<&'static str>, String) = match layer {
        Layer::Domain => (
            vec![],
            "am-domain may depend only on std, serde, thiserror, jiff and uuid (AD-4)".into(),
        ),
        Layer::Glob => (
            vec![],
            "am-glob may depend on no workspace crate, and on no external crate but globset and unicode-normalization (AD-4)".into(),
        ),
        Layer::Engine => (
            vec!["am-domain", "am-store"],
            "am-engine may depend only on am-domain, am-store and am-glob (AD-4)".into(),
        ),
        Layer::Record if user => (
            vec!["am-domain"],
            format!("{krate} may depend only on am-domain and am-glob (AD-4)"),
        ),
        Layer::Record => (
            vec!["am-domain"],
            format!("{krate} may depend only on am-domain (AD-4)"),
        ),
        Layer::Adapter if user => (
            vec!["am-domain", "am-net"],
            format!("{krate} may depend only on am-domain, am-net and am-glob (AD-4)"),
        ),
        Layer::Adapter => (
            vec!["am-domain", "am-net"],
            "adapters may depend only on am-domain and am-net (AD-4)".into(),
        ),
        Layer::Api => (
            vec!["am-domain"],
            "am-api may depend only on am-domain (AD-4)".into(),
        ),
        Layer::Server => (
            vec!["am-domain", "am-engine", "am-api", "am-store"],
            "am-server may depend only on am-domain, am-engine, am-api and am-store (AD-4)".into(),
        ),
        Layer::Root | Layer::Exempt => return None,
    };
    if user {
        list.push(GLOB);
    }
    Some((list, rule))
}

/// The one glob library, which only am-glob may name (Consistency
/// Conventions: Globs).
const GLOBSET: &str = "globset";

/// The rule for an edge into globset from any crate but am-glob.
fn globset_rule() -> String {
    "only am-glob may depend on globset, the one glob matcher's engine; match globs through am_glob::Glob (AD-4, Conventions: Globs)".into()
}

/// The rule for an edge into am-glob from a crate that is not one of its
/// users.
fn glob_user_rule() -> String {
    "only am-config, am-engine, am-tools and am-connectors may depend on am-glob (AD-4)".into()
}

pub fn run(metadata: Option<&Path>, root: &Path) -> Result<String, Failure> {
    let json = match metadata {
        Some(path) => std::fs::read_to_string(path)
            .map_err(|e| Failure::Setup(format!("cannot read {}: {e}", path.display())))?,
        None => cargo_metadata(root)?,
    };
    let doc: Value = serde_json::from_str(&json)
        .map_err(|e| Failure::Setup(format!("cargo metadata is not JSON: {e}")))?;
    let calls = call_site_findings(root);
    match check(&doc) {
        Ok(summary) if calls.is_empty() => Ok(format!(
            "{summary}; only am-engine builds a TrustedInput, and Instruction::authored is called only at its listed sites (AD-10); only the two command handlers name the Inbox resolve and HumanActor outside am-domain and am-store (AD-15); only ToolGate calls the row-writer port and builds an engine result, only the engine's port implementation names the store's row command, only golden-local's test-row seeding names the store's import row command outside am-store, and its seeding function only there and in its re-export, and outside am-store only the engine's row_inputs module reads a row, through one row_snapshot call in read_rows, for the engine's driver's inputs_of and the review's shown_inputs alone, and what a review is shown is read only by shown_inputs for the review assembly and agentic gate (AD-10, AD-21, AD-42, AD-43); SecretString::expose_secret is named only in AD-17's files, the redaction layer's helpers only in am-domain, its checks only in their sink and check files, its writer and terminal only where they are used, with no alias or re-export, SecretString::derived only in am-net, and SecretStore::list_names only in accounts list's check (AD-17); am-engine parses JSON only at its listed sites, its reply sites through structured::read (AD-36); in am-engine's review_inputs module a part's text leaves its fence only in fn fenced_as (DR-292), and UntrustedData::row_text is built only in am-domain and the engine's two row-reading modules (DR-309)"
        )),
        Ok(_) => Err(Failure::Findings(calls)),
        Err(Failure::Findings(mut findings)) => {
            findings.extend(calls);
            Err(Failure::Findings(findings))
        }
        Err(e) => Err(e),
    }
}

fn cargo_metadata(root: &Path) -> Result<String, Failure> {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let out = Command::new(cargo)
        .args([
            "metadata",
            "--format-version",
            "1",
            "--no-deps",
            "--offline",
        ])
        .current_dir(root)
        .output()
        .map_err(|e| Failure::Setup(format!("cannot run cargo metadata: {e}")))?;
    if !out.status.success() {
        return Err(Failure::Setup(format!(
            "cargo metadata failed: {}",
            String::from_utf8_lossy(&out.stderr)
        )));
    }
    String::from_utf8(out.stdout)
        .map_err(|e| Failure::Setup(format!("cargo metadata output is not UTF-8: {e}")))
}

fn check(doc: &Value) -> Result<String, Failure> {
    let members: BTreeSet<&str> = doc["workspace_members"]
        .as_array()
        .ok_or_else(|| Failure::Setup("metadata has no workspace_members".into()))?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let packages: Vec<&Value> = doc["packages"]
        .as_array()
        .ok_or_else(|| Failure::Setup("metadata has no packages".into()))?
        .iter()
        .filter(|p| p["id"].as_str().is_some_and(|id| members.contains(id)))
        .collect();
    let names: BTreeSet<&str> = packages.iter().filter_map(|p| p["name"].as_str()).collect();

    let mut findings = Vec::new();
    for pkg in &packages {
        let name = pkg["name"].as_str().unwrap_or("?");
        // Story 3.6 (row 43): only am-store opens the database, whatever
        // layer a crate is in; a dev-dependency is test scaffolding.
        let sqlite = pkg["dependencies"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(&[])
            .iter()
            .any(|d| d["kind"].as_str() != Some("dev") && d["name"].as_str() == Some(SQLITE));
        if sqlite && name != SQLITE_HOME {
            findings.push(format!(
                "{name} -> {SQLITE}: only am-store may depend on rusqlite, the one SQLite library, so no other crate opens the database or reads a row (AD-4, AD-21; story 3.6, owner condition b)"
            ));
        }
        let Some(layer) = layer(name) else {
            findings.push(format!(
                "{name}: not in the AD-4 matrix; classify it in xtask/src/deps.rs before it lands"
            ));
            continue;
        };
        let deps = pkg["dependencies"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let Some((list, rule)) = allowed(layer, name) else {
            // Composition roots may use anything but am-glob, which only
            // its four users may, and globset, which only am-glob may
            // (exempt crates are test scaffolding).
            if matches!(layer, Layer::Root) {
                for dep in deps.iter().filter(|d| d["kind"].as_str() != Some("dev")) {
                    match dep["name"].as_str() {
                        Some(GLOB) => {
                            findings.push(format!("{name} -> {GLOB}: {}", glob_user_rule()))
                        }
                        Some(GLOBSET) => {
                            findings.push(format!("{name} -> {GLOBSET}: {}", globset_rule()))
                        }
                        _ => {}
                    }
                }
            }
            continue;
        };
        for dep in deps {
            // Normal (null) and build edges count; dev-dependencies do not.
            if dep["kind"].as_str() == Some("dev") {
                continue;
            }
            let dep_name = dep["name"].as_str().unwrap_or("?");
            if dep_name == SQLITE {
                continue; // reported above
            }
            let internal = names.contains(dep_name);
            let ok = if internal {
                list.contains(&dep_name)
            } else {
                match layer {
                    Layer::Domain => DOMAIN_EXTERNALS.contains(&dep_name),
                    Layer::Glob => GLOB_EXTERNALS.contains(&dep_name),
                    _ => true,
                }
            };
            if dep_name == GLOBSET && !matches!(layer, Layer::Glob) {
                findings.push(format!("{name} -> {dep_name}: {}", globset_rule()));
                continue;
            }
            if !ok {
                let rule = if dep_name == GLOB && !matches!(layer, Layer::Glob) {
                    glob_user_rule()
                } else {
                    rule.clone()
                };
                findings.push(format!("{name} -> {dep_name}: {rule}"));
            }
        }
    }
    if findings.is_empty() {
        Ok(format!(
            "{} workspace crates follow the AD-4 matrix",
            packages.len()
        ))
    } else {
        Err(Failure::Findings(findings))
    }
}
