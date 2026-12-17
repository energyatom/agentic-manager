---
title: 'One privilege-widening classifier for every config path (part a: the classifier and the writer that enforces it)'
type: feature
ticket: '17'
created: '2026-12-16'
status: built
baseline_revision: '74ed84a'
route: full
route_source: coordinator
risk: high
review: quick
review_source: pinned
lenses_ran: []
review_loop_iteration: 0
followup_review_recommended: true
context:
  - '{project-root}/AGENTS.md'
  - 'architecture AD-15, AD-16 (classifier, grant set, ConfigCreate, ConfigMigration)'
  - 'docs/deferred-register.md rows targeting 4.17 (DR-038, DR-053, DR-066, DR-095, DR-106, DR-133, DR-134, DR-177, DR-189, DR-229, DR-258, DR-263, DR-277, DR-282, DR-300, DR-301, DR-312, DR-338, DR-359, DR-375)'
  - 'story-one-proposal-shape-part-2b-apply-undo-own-edit-plan.md (4.33b, questions 6 and 7)'
warnings: [split-proposed, owner-gates-open]
source_seal: ebdfd342f7a4d08dccbbeafd8be1c2643d8c4c59ae9f7a282e2bb482131e5a55
---

# Plan: story 4.17, one privilege-widening classifier (part a)

The ticket is large: about thirty widening kinds, five write paths, an audit entry per widening, the shipped-template exception, ConfigCreate and ConfigMigration classification, plus three refusals it lifts (4.7's `cleanup: delete`, 4.32's cloud-model Source input, 4.16's "parsers without isolation" switch) and DR-359's Ollama `/api/show` check. My estimate for all of it is about 5,000 lines of code, past the 3,500-line stop. This plan therefore builds **part a** and proposes a split (owner question Q1). Part b is listed at the end.

<intent-contract>

## Intent

**Problem:** there is no classifier. Every widening kind the owner and the architect have named since 2026-11-19 (gate weakening, step outputs, owning team, fan-out seats, prices and rates, key state, default model, hand-offs, accepts, hand-off review gates, count caps, write documents) is applied unchecked on every path; 4.33b makes every Proposal a two-call apply only because nothing can tell a widening one apart, and the writer takes no proof that the person confirmed (DR-375).

**Approach:** `am_config::is_widening` compares the project's snapshot before and after a write (the writer already loads both to check for added errors) with an exhaustive destructuring of every schema struct and enum (no `..`, no wildcard arm), returning `Vec<Widening>` (kind, file, subject, value, sentence). The writer runs it on every write it makes (edit, create, Undo, Restore, Proposal apply, migration, Account rename) and refuses a widening write unless it carries a `WideningConsent` that covers exactly the widenings it finds now; then it writes one `config.widened` audit entry per widening in the commit's transaction. The consent is an am-domain value with private fields, minted in shipped code only (a new check-deps rule) by the Proposal routes right after the confirm token is taken (bound to the widening list the person was shown), and by the CLI Account commands after the typed id (covering only that Account's widenings).

## Boundaries & Constraints

**Always:**
- One classifier (`am_config::widening`): `is_widening(before, after, &Patch) -> Vec<Widening>` over two `ConfigSnapshot`s, and `accounts_widening(before, after) -> Vec<Widening>` over the user Accounts file's Accounts. Each schema struct is destructured with every field named; each enum matched with every variant; a field that is not widening is named with its reason in a comment. A new field does not compile until classified.
- When a side does not load into a snapshot (the project has an error, before or after), the write is one `unclassified` widening ("the change cannot be checked because the project has an error; confirming it accepts whatever it widens"). Fail closed.
- ConfigCreate: the new file is compared against its absence, every entity it adds against an empty grant set (no tools, hosts, Accounts other than the two reserved local ones, capabilities, folders, hand-offs, accepts, triggers or grants; caps against the loader's defaults). A seat created by `ConfigWriter::create_from_role_template` (the shipped role template's own bytes, embedded in the binary) is not widening for the template's capabilities and their grants; the same bytes created any other way (import, a hand-made create) are.
- ConfigMigration: Account renames (`apply_migration`) are compared with the rename map applied (a renamed reference is the same reference); an accept of the app's own schema migrations (story 1.10) is compared snapshot to snapshot when the old side loads, and otherwise trusted because the writer has already checked each offer is exactly the app's own migration of those bytes (question Q6).
- `project_id` is never widening (an `IdentityChange`, unchanged).
- The writer refuses a widening write without a covering consent as `WriteError::Widening { widenings }` before any intent or write; with one, it commits one `config.widened` audit entry per widening (`kind`, `file`, `subject`, `value`; never content) with its History entry. A consent covers a write only when its list is exactly the widenings found at write time (a list shown earlier that no longer matches refuses).
- The user Accounts file: an Account added, its provider or `base_url` changed (path included, DR-312: a path change is a new endpoint), or its key state flipped either way, are each widening. The CLI's typed id stands in for the token only for widenings of that one Account; the CLI keeps writing its own `account_added` / `account_changed` / `account_listed` entries, which are the per-widening record there (AD-15 *Record*), so the writer adds no second entry on that file.
- Proposal apply and its Undo: the first call's preview lists the widenings (each sentence as untrusted text: subjects and values may be model text); the token is bound to that list (its fingerprint is part of the token's decision), and the second call mints the consent from the list it finds again, so a list that changed in between refuses with nothing written. Every Proposal keeps the two-call exchange (4.33b, question Q7).
- `WideningConsent::listed` is named in shipped code only in am-domain's own module and `crates/am-server/src/proposal.rs`; `WideningConsent::typed_account_ids` only in am-domain and the CLI Account command files (`crates/am-app/src/accounts.rs`, `crates/am-app/src/accounts/`). `cargo xtask check-deps` fails anywhere else.

**Never:** no wildcard arm or `..` in the classifier's patterns; no classification in the UI; no auto-approve; no consent built from a CLI token; no new crate or dependency (no `trybuild`, no `proptest`: question Q3); no change to an AD, the PRD, a ticket or an epic; no department vocabulary in `crates/`; no lifting of 4.7's `delete` refusal, 4.32's cloud refusal or 4.16's isolation switch here (part b; questions Q4 and Q5); no approved grant set (story 18).

## Widening kinds (part a)

| Kind (`config.widened` `kind`) | Fields | Not widening |
|---|---|---|
| `cap_raised` | seat `budget` (`per_run`, `per_week`, `per_month`), workflow `caps` (money and both counts), company `budget.per_week`, `max_chain_depth`, `max_chain_spend`, step `limits`, `max_returns`, `loop_back.max` (or a loop-back added), `max_parallel`, `max_tokens`, a join's `timeout`, a tool's `max_uses_per_step`, a Source's `limits` and `scope.max_depth` | lowered, or left; a cap removed counts as raised |
| `tool_granted` | a seat's `grants` gains a tool (capability expansion, listed tools, `read_skill_file`) | a tool removed |
| `host_added` | a seat's `allowed_hosts` or a Source's `scope.allowed_hosts` gains a pattern its existing patterns do not cover (`HostPattern::covers`) | a covered pattern |
| `link_host_added` | a seat's `links` gain a URL whose host no earlier link had | |
| `mcp_server_added` / `mcp_server_changed` | a server added; its transport, command, args, env names, url, version, network or tools changed (re-approval) | a server removed |
| `tool_class_lowered` | an MCP tool's class lowered | raised |
| `account_named` | a seat's model or fallback, a capability's provider, a Source's `account`, `tools.yaml` `search_provider` moved to another Account (the reserved local Accounts with no `-cloud`/`:cloud` tag excepted) | the model changed within one Account |
| `default_model_account` | `company.yaml` `default_model` moved to another Account (sentence names both) | the model within one Account; removed |
| `folder_to_cloud` | a folder linked to a seat whose effective model or a fallback is off this Mac, or such a seat (or the default model it uses) moved from local to cloud while it has folders; the same for a step reading a `local-repository` Source | |
| `capability_on` / `capability_provider` | a capability switched on (`write_documents` included); its provider changed to a non-builtin one | off; back to builtin |
| `folder_linked` / `folder_include_widened` / `folder_write_on` | a folder added or its path changed; an include pattern added or an exclude removed; `read` → `read_write` | |
| `text_fallback_on` | a seat's `text_fallback` switched on (question Q8) | off |
| `hand_off_added` | a step's `handoff` added, its target (`to` team, workflow or step) or payload changed | removed |
| `accepts_added` | a team's `accepts` gains an entry | removed |
| `trigger_into_team` | an event trigger added or retargeted whose `on` names another team's workflow, step or document | a schedule trigger |
| `grant_added` | a table's `grants` gains a team | |
| `gate_weakened` | a step's `gate:` removed; a gate step moved to a seat with a model, or its seat given a model; a hand-off `review:` removed, its seat moved from a person to a seat with a model (or that seat given a model), its `max_returns` or `timeout` changed | |
| `step_output` | a step's `table:` or `document:` added or changed | removed |
| `owning_team` | a table's `team` changed; a document id's owning team (team of its declaring step's seat) changed by any patch | a workflow's `team`; a seat field that moves no owner |
| `fan_out_seat` | a fan-out step's `seats:` gains a seat it did not run on | removed, reordered |
| `step_seat` | an existing step's `seat:` changed to another seat (question Q2) | |
| `step_source` | a step's `inputs: [source:…]` gains a Source | |
| `source_changed` | a Source's `owner_seat`, `source_type` or `output` changed, `render` switched on, `scope` seeds, url or include widened (question Q9) | |
| `cleanup_delete` | a Source's `cleanup` set to `delete` (the loader still refuses `delete`; part b lifts it) | any other change |
| `price_lowered` / `rate_lowered` | a model's input or output price, or a paid service's unit price, lowered; a `rates:` `per_usd` lowered | raised, added, removed |
| `skill_added` | a skill folder created (a skill import) | its text edited |
| `account_added` / `account_moved` / `account_key_state` | user Accounts file: an Account added; provider or `base_url` changed (path included); key state flipped either way | removed; name |
| `unclassified` | a side that does not load | |

Not widening, each named in the match: names, descriptions, goals, backstories, instructions, avatars, hats, team names and parents, `reports_to`, `role`, knowledge entries, skills' text, schemas, dashboards, views, columns, a table's `key`, schedule triggers, `run_graph`, `output_schema`, `instruction`, join `wait`/`quorum`/`on_branch_failure`, a Source's `terms_checked`, `trigger` schedules, every `models/capabilities.yaml` field (DR-277, DR-282), `prices.yaml` `updated`, the company's `timezone`, `currency`, `week_start`, `project_id`.

## Estimate

Code about **2,600 lines** (am-domain `widening` 230; am-config `widening` 1,350, writer 330; am-app 160; am-server 120; am-api 30; xtask 80; plus generated TS). Tests about **2,400 lines**. Stop and report at 3,500 code lines, hard stop near 4,000.

## Code Map

- `crates/am-domain/src/widening.rs` (new) -- `WideningKind`, `Widening`, `WideningConsent` (`listed`, `typed_account_ids`, `covers`), the token fingerprint.
- `crates/am-config/src/widening.rs` (new) -- `Patch`, `is_widening`, `accounts_widening`, the exhaustive per-struct arms, the sentences.
- `crates/am-config/src/writer.rs` -- classify on every write path; `WriteError::Widening`; `*_confirmed` variants; `classify_edit`, `classify_undo`; `create_from_role_template`; the audit entries.
- `crates/am-config/src/session.rs` -- `apply_confirmed`, `undo_confirmed`, `restore_confirmed`.
- `crates/am-config/src/role_templates.rs` -- the embedded seat bytes by stem.
- `crates/am-app/src/proposal_apply.rs` -- the preview lists widenings; apply and Undo take the consent.
- `crates/am-app/src/accounts.rs`, `accounts/change.rs`, `accounts/migrate.rs` -- the typed-id consent.
- `crates/am-server/src/proposal.rs`, `confirm.rs` -- the token bound to the widening list; the consent minted after the token is taken.
- `crates/am-api/src/lib.rs` -- `ApplyPreviewDto.widenings` (untrusted text each); `web/src/api/generated/` regenerated by `xtask gen-types`.
- `xtask/src/deps.rs` -- the consent rule.

## Tasks & Acceptance

**Acceptance tests, written first and failing:**

| # | File | Verify line |
|---|---|---|
| T1 | `crates/am-config/tests/widening_kinds.rs` | the table-driven test: every kind above by name, each flagged with its sentence naming field, seat or file and value; each narrowing counterpart not flagged; a seat gaining `*.example.org` needs the token, `docs.example.org` beside it does not; a patch changing only `project_id` is not widening; owning team (table `team`, declaring step moved, declaring seat's team, declaration moved) flagged with both teams; a workflow `team` change flags no owning-team widening |
| T2 | `crates/am-config/tests/widening_writer.rs` | each flagged write without a consent changes no file and records nothing; with a consent naming exactly those widenings it applies and the audit holds one `config.widened` entry per widening (a batch of three: exactly three, one consent naming all three); a consent for another list is refused; a Researcher seat created from the shipped template needs no consent while the same bytes created plainly (as an import) do; a created seat carrying a tool grant is widening; a created `company.yaml` with no grants is not; the Account rename migration flags nothing; an Undo that re-widens is classified |
| T3 | `crates/am-e2e/tests/trust/widening_paths.rs` | the property test: generated patches over the classified fields arrive as a UI edit, a Proposal, an import, an Assistant proposal and a raw API edit (each through the writer entry its route uses) and are flagged identically, and each flagged write without the token changes no file |
| T4 | `crates/am-e2e/tests/trust/widening_proposal_classified.rs` | through the API: a Proposal granting a tool shows the widening in its preview as untrusted text and applies with the token, writing one widening audit entry; a token issued for one widening list does not apply another |
| T5 | `crates/am-config/tests/widening_exhaustive.rs` + a `compile_fail` doctest on `am_config::widening` | a struct pattern missing a field does not compile; the classifier's source holds no `..` rest pattern and no `_ =>` arm, and destructures every entity struct |
| T6 | `crates/am-config/tests/user_accounts.rs` (extended) | an Account added, moved (path only included) or flipped keyed/keyless is refused by the writer without a consent; a typed-id consent for another Account does not cover it |
| T7 | `xtask/tests/check_deps_widening.rs` | the consent constructors outside their sites are findings |

**Older tests touched (rig only):** writer tests that write a widening change get a consent; 4.33b tests whose preview words changed.

## Questions for the owner (recommendation each)

Built the most conservative way; the build did not stop for them. The PR stays unmerged until they are answered.

1. **Split.** Part a is this PR. Part b: DR-359 (Ollama `/api/show` `remote_host`, `remote_model`), lifting 4.7's `cleanup: delete` refusal with the typed Source id, lifting 4.32's cloud-model Source refusal once confirmed, the "id no step declares any more but has versions" owning-team case (it needs the store's document versions, and the approved grant set of story 18 keeps the last owner), the "parsers without OS isolation" switch (4.16 decision 2) and DR-301. *Recommend: approve the split; 4.17b after 4.17a, before 4.18.*
2. **A plain step's `seat:` changed** (epic Notes, open question of 2026-11-25) and an `over_folder` route's seat: built as widening (`step_seat`); a new step on an existing workflow is not. *Recommend: keep.*
3. **No new dev-dependency**: the compile-fail test is a rustdoc `compile_fail` doctest plus a source scan, and the property test is a seeded generator, instead of `trybuild` and `proptest`. *Recommend: keep; adding either is your call.*
4. **`cleanup: delete` stays refused** by the loader until part b, because until story 18 holds Reload a hand edit to `delete` would apply unchecked once lifted. *Recommend: keep until 4.18 ships, lift in 4.17b behind the typed Source id.*
5. **4.32's refusal of a cloud-model step reading a drop folder stays** until a per-Source confirmation can be stored (the approved grant set, story 18). *Recommend: keep.*
6. **A schema migration (story 1.10) whose old files do not load** is trusted, because the writer checks each offer is exactly the app's own migration; one whose old side loads is classified, and a widening one is refused. (Review round 1: the classification was missing from `accept_migrations` and is added; the old side never loads today, so this is question 14, DR-376.) *Recommend: keep.*
7. **Every Proposal keeps the two-call exchange** (4.33b Q7), a non-widening one showing "no widening". *Recommend: keep until the UI (epic 6) decides the one-call flow.*
8. **`text_fallback` switched on** is classified as widening (it sends file text that was refused with zero bytes before). AD-15 does not list it. *Recommend: keep, and add it to AD-15.*
9. **A Source's `owner_seat`, type, output, render switch and scope** are classified as widening (`source_changed`); AD-15 names only Source limits. *Recommend: keep.*
10. **A project with an error** classifies every write as `unclassified` (one confirmation), since no snapshot loads. *Recommend: keep.*
11. **Cloud is decided without the Accounts list**: only the two reserved local Accounts, with no `-cloud`/`:cloud` model tag, count as on this Mac; a keyless loopback Account counts as cloud until story 18 gives the classifier the confirmed destinations. *Recommend: keep.*
12. **4.33b question 6 (RESOLVE_SITES)**: the person stays proved by type only up to the Inbox route; the new consent makes the writer refuse a widening apply without the confirmation, which closes DR-375, but a holder of the store `Writer` on the apply chain could still pass a forged `Actor::Human`. *Recommend: keep RESOLVE_SITES as is.*
13. **An empty `include:`** on a linked folder is every file, and a `config.widened` entry carries a `value` arg. *Recommend: keep.*
14. **(Review round 1) Schema migrations are trusted in practice** (DR-376): their old side never loads, so ticket 17's snapshot-to-snapshot comparison would need a loader for the older schema. *Recommend: accept for v1; the architect records it in AD-15.*
15. **(Review round 1, low 7; round 2, M1) A seat's `team:` move** is built as widening (`seat_team_changed`), since the seat then reaches that team's tables and granted tables and an AI reviewer reads them. *Recommend: keep; the owner may relax it.*
16. **(Review round 1) `currency_changed`** is a new kind, not in AD-15. *Recommend: keep and add it to AD-15.*
17. **(Review round 1) The approved grant set** (ticket 17: "a versioned record with its hash") is written by neither 4.17a nor 4.17b; ticket 18 carries the fingerprint on each committed apply, the baseline and the first-load hold (DR-377). *Recommend: 4.18 owns the whole record; Sofia moves the clause.*
18. **(Review round 2, M2; money) An added price or rate** is not widening per ticket 17, yet it can unblock a refused cloud model or currency at a tiny price and void every cap (DR-378). *Recommend: classify a price or rate that newly makes a refused model or currency usable as widening, naming it and the price; the ticket text must change first.*
19. **(Review round 2, M3) A step id new in an existing workflow** is a new step: every seat it names is `step_seat`/`fan_out_seat`, so renaming a step needs a confirmation (this replaces question 2's "a new step is not"). *Recommend: keep.*
20. **(Review round 2, L3) A created workflow's `max_tokens`** counts as raised against the engine's own choice, so a created workflow that sets it needs the confirmation. *Recommend: keep; relax if noisy.*

## Verification

- `cargo nextest run -p am-config --test widening_kinds --test widening_writer --test widening_exhaustive --test user_accounts` -- pass
- `cargo nextest run -p am-e2e --test widening_paths --test widening_proposal_classified` and the 4.33b suites -- pass
- `cargo nextest run -p xtask --test check_deps_widening` -- pass
- `just check` in git's pre-commit at the story commit -- green

## Implementation Notes

### Red run

Run 2026-12-16 before any source change (the tests above, as written; `CARGO_TARGET_DIR=~/cargo-target/s417`):

```text
$ cargo nextest run -p am-config --test widening_kinds --test widening_writer --test widening_accounts --test widening_exhaustive --no-fail-fast
error[E0432]: unresolved import `am_domain::widening`
error[E0599]: no method named `classify_edit` found for struct `ConfigWriter` in the current scope
error[E0599]: no method named `classify_edits` found for struct `ConfigWriter` in the current scope
error[E0599]: no method named `classify_create` found for struct `ConfigWriter` in the current scope
error[E0599]: no method named `classify_undo` found for struct `ConfigWriter` in the current scope
error[E0599]: no method named `apply_confirmed` found for struct `ConfigWriter` in the current scope
error[E0599]: no method named `apply_with_audit_confirmed` found for struct `ConfigWriter` in the current scope
error[E0599]: no method named `create_confirmed` found for struct `ConfigWriter` in the current scope
error[E0599]: no method named `create_from_role_template` found for struct `ConfigWriter` in the current scope
error[E0599]: no method named `undo_confirmed` found for struct `ConfigWriter` in the current scope
error[E0599]: no variant named `Widening` found for enum `WriteError`
error[E0599]: no method named `audits` found for struct `Arc<InMemoryConfigHistory>` in the current scope
error: could not compile `am-config` (test "widening_accounts") due to 11 previous errors
error: could not compile `am-config` (test "widening_kinds") due to 4 previous errors
error: could not compile `am-config` (test "widening_writer") due to 24 previous errors

$ cargo nextest run -p xtask --test check_deps_widening --no-fail-fast
        FAIL [   0.395s] (2/2) xtask::check_deps_widening a_consent_built_elsewhere_is_a_finding
    thread 'a_consent_built_elsewhere_is_a_finding' panicked at xtask/tests/check_deps_widening.rs:120:9:
    the applier: must fail
     Summary [   0.396s] 2 tests run: 1 passed, 1 failed, 0 skipped

$ cargo nextest run -p am-e2e --test widening_paths --test widening_proposal_classified --no-fail-fast
error[E0432]: unresolved import `am_domain::widening`
error[E0050]: method `apply` has 4 parameters but the declaration in trait `am_server::ProposalApplier::apply` has 3
error[E0050]: method `undo` has 4 parameters but the declaration in trait `undo` has 3
error[E0560]: struct `ApplyPreview` has no field named `widenings`
error[E0609]: no field `widenings` on type `ApplyPreview`
error[E0599]: no method named `classify_edit` found for struct `ConfigWriter` in the current scope
error[E0599]: no variant named `Widening` found for enum `WriteError`
error: could not compile `am-e2e` (test "widening_paths") due to 8 previous errors; 3 warnings emitted
error: could not compile `am-e2e` (test "widening_proposal_classified") due to 4 previous errors
```

`widening_exhaustive` compiles but did not run (its siblings in the same run did not compile); it fails on a missing `src/widening.rs` until the classifier exists.

### What was built, and where it differs from the Code Map

- The writer's classification and consent check live in `crates/am-config/src/writer/guard.rs`, a child module of `writer` (at its default path: seam-guard refuses `#[path]` in shipped code), to keep `writer.rs` from growing further. `step`, `create`, Undo, Restore, `apply_proposal` and the Account rename migration call it; `assign_identity` does not (AD-15: an identity change is never widening, and an older project's first identity must stay assignable while another file has an error).
- Restore is classified too (`classify_restore`, `restore_confirmed`), as Undo is.
- `accounts/migrate.rs` is an allowed site of `typed_account_ids` (each new id is typed there), beside `accounts.rs` and `accounts/change.rs`; the check-deps rule allows the `crates/am-app/src/accounts/` folder. `WideningConsent` is also added to the aliased-type rule, so a rename cannot hide a constructor call.
- `ApplyPreviewDto` is not exported to TypeScript, so `xtask gen-types` was not needed.
- A Blank project's first file is compared against the new project's own settings with no seat, workflow, table, Source or skill (`ConfigSnapshot::bare`).
- Step caps (limits, `max_tokens`, loop-back, join timeout, `max_returns`, `max_parallel`) take the workflow id as their subject and name the step in the value (the T1 table).
- The older writer tests now confirm what they widen through a test helper (`tests/common/mod.rs`, `confirmed::*`), which shows the classifier's list and passes exactly it.

### Test corrections after the red run (the tests were wrong, not the code)

- T1: setting a seat's `per_month` where none was is a new cap, a narrowing; the case now raises `per_week` and asserts the new cap is not widening.
- T1: `tables/others.yaml` is already on team `side`; the case now moves it to `core`.
- T1: a folder inside the project is linked read-only by the loader, so the write switch is tried on a `~/` folder; an empty `include` list reads every file, so dropping the last include pattern is `folder_include_widened`.

## Review round 1 (security, PR 209 at a712dcd)

Fixes, tests first: (1) a company `currency` change is widening (new kind `currency_changed`, naming both currencies and that every cap keeps its number); (2) a step on a seat the workflow did not run on before (a new step id, or a fan-out step made plain), and a new step's `max_tokens`/`max_returns` above the workflow's before ceiling; (3) every event-trigger edge is re-judged across files, so a workflow's or the producing workflow's `team:` change that makes a trigger cross teams is `trigger_into_team`; (4) a created `company.yaml` (and a re-create after a hand delete) is compared against an empty grant set (`ConfigSnapshot::empty`), caps against the loader's defaults; (5) `accept_migrations` classifies when its old side loads and refuses a widening one; when it does not load (always, today: a project with an offer builds no snapshot) it is trusted and recorded as a residual (owner question); (6) the Account migration classifies with the never-parsed `models/accounts.yaml` left out of both sides and fails closed as `unclassified` on any other error; lows: (8) a built-in tool's effective `max_uses_per_step` (override or manifest default) raised, in both directions of an override; (9) `capability_on` names its provider and `folder_linked` its access, and a consent's key holds the sentence (so the amounts shown); (10) a service price's `unit` change is `price_lowered`; (11) check-deps matches `<WideningConsent>::` qualified paths. (7) a seat's `team:` move stays not widening on its own (owner question). Ticket 17 says a rate added is not widening, so an added `rates:` entry stays unflagged; the currency change covers adding a new currency with its rate.

### Red run (review round 1)

Run 2026-12-16 before any source change of this round (`CARGO_TARGET_DIR=~/cargo-target/s417`):

```text
$ cargo nextest run -p am-config --test widening_review --no-fail-fast
    thread 'a_created_company_is_compared_against_an_empty_grant_set' panicked at crates/am-config/tests/widening_review.rs:225:5:
    []
    thread 'an_account_migration_of_a_project_with_another_error_fails_closed' panicked at crates/am-config/tests/widening_review.rs:275:10:
    called `Result::unwrap_err()` on an `Ok` value: [HistoryEntry { ... file: "models/accounts.yaml", kind: Removal, ...
    thread 'a_fan_out_step_turned_into_a_plain_step_on_another_seat_is_widening' panicked at crates/am-config/tests/widening_review.rs:166:5:
    []
    thread 'a_company_re_created_after_a_hand_delete_is_compared_against_an_empty_grant_set' panicked at crates/am-config/tests/widening_review.rs:246:5:
    [Widening { kind: CapabilityOn, file: "seats/alpha.md", subject: "alpha", value: "web_search", ... (no default_model_account, no accepts_added)
    thread 'a_company_currency_change_is_widening_naming_both_currencies' panicked at crates/am-config/tests/widening_review.rs:92:28:
    currency_changed: []
    thread 'a_built_in_tool_cap_override_removed_or_set_past_its_default_is_widening' panicked at crates/am-config/tests/widening_review.rs:324:5:
    []
    thread 'a_service_price_unit_change_is_widening' panicked at crates/am-config/tests/widening_review.rs:374:5:
    []
    thread 'a_capability_sentence_names_its_provider_and_a_folder_sentence_its_access' panicked at crates/am-config/tests/widening_review.rs:407:5:
    Switches browse on for seat beta.
    thread 'a_consent_shown_one_amount_does_not_cover_another' panicked at crates/am-config/tests/widening_review.rs:427:57:
    called `Result::unwrap_err()` on an `Ok` value: HistoryEntry { ... file: "seats/alpha.md", kind: Edit, ...
    thread 'a_step_replaced_by_one_on_a_seat_the_workflow_did_not_use_is_widening' panicked at crates/am-config/tests/widening_review.rs:126:5:
    []
    thread 'a_team_change_that_makes_a_trigger_cross_teams_is_widening' panicked at crates/am-config/tests/widening_review.rs:190:5:
    []
     Summary [   0.478s] 12 tests run: 1 passed, 11 failed, 0 skipped

$ cargo nextest run -p xtask --test check_deps_widening
    thread 'a_consent_built_elsewhere_is_a_finding' panicked at xtask/tests/check_deps_widening.rs:134:9:
    a qualified path (review round 1): must fail
     Summary [   0.421s] 2 tests run: 1 passed, 1 failed, 0 skipped
```

The one test that passed in the red run, `an_account_migration_of_a_project_whose_only_error_is_the_old_file_applies`, guards the fix of item 6 (the old file's own error must not refuse the migration). Test corrections while writing the red run (fixture errors made the first cases `unclassified`): the fan-out case uses `rows-documents` with a new seat that may write tables, and the trigger case moves workflows created in the test instead of `digest`, whose team another team's `accepts` names.

After the fix: `writer_runs_one_edit_at_a_time` (tests/writer.rs) raced eight raises of one cap through classify-then-confirm; with the amounts in the consent key each later raise is refused as changed since its list, so the test now races eight non-widening edits (its point is the writer's one-at-a-time order).

## Review round 2 (independent review of ee383df)

Fixes, tests first: (M1) a seat's `team:` change is widening (new kind `seat_team_changed`, naming both teams and the tables it now reaches); (M3) a step id new in an existing workflow is a new step: its seats are `step_seat`/`fan_out_seat` whatever ran before, and its hand-off review by a seat with a model is `gate_weakened` when the workflow before had any review by a person; (L1) the join timeout, Source limit, `max_depth`, `rate_per_host_ms` sentences name both amounts and the MCP sentence names what changed; (L2) the confirm-token fingerprint is length-prefixed; (L3) a created workflow's step caps are compared with the loader's defaults, and a join timeout past the default is widening when the join is new; (L6) `is_widening` destructures `ConfigSnapshot`; (L8) a racing confirmed-widening test. (M2) an added price or rate stays not widening (ticket 17), raised as an owner question; L4, L5, L7 are register residuals.

### Red run (review round 2)

Run 2026-12-16 before any source change of this round (`CARGO_TARGET_DIR=~/cargo-target/s417`):

```text
$ cargo nextest run -p am-config --test widening_review_two --no-fail-fast
    thread 'a_source_limit_sentence_names_both_amounts' panicked at crates/am-config/tests/widening_review_two.rs:196:5:
    Raises the Source docs's max_items_per_load.
    thread 'a_created_workflows_step_caps_are_compared_with_the_loaders_defaults' panicked at crates/am-config/tests/widening_review_two.rs:56:28:
    cap_raised step approve max_returns: []
    thread 'a_join_given_a_timeout_past_its_default_is_widening' panicked at crates/am-config/tests/widening_review_two.rs:161:5:
    Raises gathered's step gather join timeout.
    thread 'a_step_renamed_while_its_review_moves_to_a_model_is_gate_weakening' panicked at crates/am-config/tests/widening_review_two.rs:56:28:
    gate_weakened checker: [Widening { kind: HandOffAdded, file: "workflows/personal.yaml", subject: "personal/make-two", value: "right/inbound", sentence: "Hands personal/make-two's work to right/inbound." }]
    thread 'a_step_deleted_and_re_added_on_a_seat_the_workflow_uses_is_a_seat_move' panicked at crates/am-config/tests/widening_review_two.rs:56:28:
    step_seat beta: []
    thread 'a_seat_moved_to_another_team_is_widening_naming_both_teams' panicked at crates/am-config/tests/widening_review_two.rs:56:28:
    seat_team_changed core: []
        PASS (7/7) am-config::widening_review_two confirmed_widening_writes_that_race_apply_only_what_was_shown
     Summary [   0.525s] 7 tests run: 1 passed, 6 failed, 0 skipped

$ cargo nextest run -p am-domain --test widening_fingerprint --no-fail-fast
    thread 'fields_split_at_another_place_give_another_fingerprint' panicked at crates/am-domain/tests/widening_fingerprint.rs:23:5:
      left: "host_added\u{1f}seats/s.md\u{1f}s\u{1f}x\u{1f}v\u{1f}\u{1e}"
     right: "host_added\u{1f}seats/s.md\u{1f}s\u{1f}x\u{1f}v\u{1f}\u{1e}"
    thread 'one_widening_holding_a_record_separator_is_not_two' panicked at crates/am-domain/tests/widening_fingerprint.rs:34:5:
     Summary [   0.010s] 2 tests run: 0 passed, 2 failed, 0 skipped
```

The racing test (L8) passes already: it guards round 1's sentence-bound consent. Test corrections: the created-workflow case needed a step before the gate step (a lone gate step is a load error); round 1's "no seat brought in" case kept its step ids, since a renamed step is now a new step.

## Finishes

- finished 2026-12-16T12:24:24Z, source 2f91f7142cd3
- finished 2026-12-16T12:58:09Z, source 24cf0e9ee117
- finished 2026-12-16T16:51:09Z, source ebdfd342f7a4
