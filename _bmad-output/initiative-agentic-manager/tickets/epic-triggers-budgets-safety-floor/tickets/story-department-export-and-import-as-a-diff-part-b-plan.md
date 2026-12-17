---
title: 'Department export and import as a diff (part b: the import Proposal record, its UI-class apply, the runtime-seed copy and paused schedules)'
type: feature
ticket: '36'
created: '2026-12-17'
status: built
baseline_revision: '114b86f'
route: full
route_source: auto
risk: high
review: ''
review_source: ''
lenses_ran: []
review_loop_iteration: 0
followup_review_recommended: false
context:
  - '{project-root}/AGENTS.md'
  - '{project-root}/_bmad-output/initiative-agentic-manager/tickets/epic-triggers-budgets-safety-floor/tickets/story-department-export-and-import-as-a-diff-plan.md'
warnings: [owner-gates-open]
deferred: []
source_seal: f2330355fba2121b0f39434990b74a277238e66b0f75997aa7c8c47c94678d50
---

# Plan: story 4.11b, the rest of ticket 11 (entry 36)

Part a (PR 212) shows an import as a read-only diff. Part b records the import as a Proposal of its own, applies it only from the UI class with the confirm token, copies the runtime-seed files into the runtime folder, pauses the schedules of the workflows it writes, and fixes PR 212's lows. Entry 36 exists only so the ticket tool and the plan gate find this plan (branch `story/4-36`, as PR 205 used `story/4-34b` for entry 34).

<intent-contract>

## Intent

An owner can run `agentic import <folder|zip>` and get the diff (part a) plus, when the import can apply, one import Proposal id recorded in the project store with the exact bytes and sha256 of every file it read. Nothing is written to the project. The Proposal is applied only through `POST /api/v1/imports/{id}/apply`, a UI-class route, in two calls: call 1 recomputes the plan from the stored sha-pinned bytes and answers 202 with the diff, the words and each widening, and sends a confirm token on the session's live socket; call 2 with that token recomputes the plan again and applies it only when it is the same plan (its fingerprint). The apply writes every file through the config writer as `Actor::Human`, in one checked batch, with the widening consent minted by the route; copies the seed files sha-checked into the runtime folder's `knowledge/`; and pauses every active schedule of a workflow it writes.

## Boundaries & Constraints

Always:
- The import Proposal is its own record (`import_proposals`, `import_proposal_files`, `import_applications`; migration 0050); `proposals` keeps its run-less refusal. Rows are never changed or deleted (triggers). The reader re-checks every file's sha256 and the set hash and refuses a record that does not match.
- Only `Actor::Human` records or applies an import (checked in the store transaction and in the writer).
- At apply, `plan_import` runs again on the stored bytes, and the apply goes ahead only when the plan's fingerprint (every write's path, before and after sha256, every seed file, the widenings) is the one the token was issued for.
- Every apply needs the confirm token, widening or not (conservative; Q3).
- The writer's `apply_import` checks everything before it writes anything: the actor, each path (plain, ASCII, an import kind, exact name, no link), each file's bytes on disk equal to the plan's `before`, no secret before or after, no error added, and the widenings covered by the consent. Bytes are written exactly as imported (AD-38), creates by hard link, edits by temp and rename, each with its History entry; the first entry carries the `config.widened` notes.
- Import paths: hidden or control characters refuse the whole import (terminal safety); a non-ASCII path refuses it only when the import would take that path (a path listed "not imported" is listed, not refused); collisions are judged among taken paths.
- A team or MCP server id that is a project id under another spelling (case or accents folded) is refused, not appended.
- Export refuses the names import refuses: non-ASCII names, hidden or control characters, and two names that fold to one (`A.md` beside `a.md`), naming them.
- Seed files go to `<runtime>/knowledge/<folder>/<file>` only (never the project folder); an existing target with other bytes refuses the whole apply before anything is written; each copy is read back and its sha256 checked.
- Imported text stays untrusted: every diff, instruction and widening sentence goes out as `UntrustedTextDto`.

Never:
- No CLI apply, no CLI token apply, no terminal confirmation (owner: there is none; the dialog is epic 5 story 20).
- No removal of any file, team or server; no write into the project of `runtime-seed/`, `.agentic/` or `models/`.
- No secret in an export, an import record, a log or an audit entry; no new crate or dependency.
- No `WideningConsent::listed` outside the route module (`crates/am-server/src/import.rs` is added to check-deps' consent sites).

## I/O & Edge-Case Matrix

| Case | Input | Expected |
|---|---|---|
| Record | `agentic import` of an appliable import into an opened project | diff printed, Proposal id printed, project byte-identical, one `import.proposed` audit entry |
| Record refused | plan has errors / project never opened / serve holds the lock | nothing recorded, words say why, exit 1 |
| Apply | Company A into Blank, call 1 then call 2 with token | 202 then 200; files written; `agentic validate` passes; seed files sha-identical under runtime `knowledge/`; no `runtime-seed/` or `.agentic/` in the project |
| Schedules | D1 into a project whose D1 workflow has an active schedule | that schedule `paused:owner` after apply |
| Changed after diff | a project file the import replaces is edited between call 1 and call 2 | 403 `confirm-token-invalid`, nothing written, token used up |
| Tampered record | stored bytes changed in the database | refused, nothing written |
| CLI token | the CLI token on the apply route | 403 `ui-class-only` |
| Applied twice | call 1 on an applied Proposal | 409 `import-applied` |
| Non-ASCII not imported | `files/caf\u{e9}.txt` beside a seat | planned; listed not imported |
| ASCII fold | `skills/x/references/A.md` and `.../a.md` | refused naming both (import and export) |
| Folded team id | `D1`-style id against the project's lower-case id | refused, naming both |

## Estimate

About 2,600 lines of code (store 350, am-config 450, am-app 650, am-server 350, am-api 80, CLI 150, wiring and check-deps 60) and about 1,500 lines of tests. Under the 3,500 stop.

## Code Map

```text
am_store::{NewImportProposal { source: String, files: BTreeMap<String, Vec<u8>> },
           ImportProposal { id, created_at, actor: Actor, source, files, files_hash, applied: Option<ImportApplication> },
           ImportApplication { applied_at, actor: Actor, history_ids: Vec<String>, seed_files: Vec<String> }}
Writer::propose_import(by: Actor, NewImportProposal) -> Result<String, StoreError>          // Human only
Writer::record_import_applied(by: Actor, id: &str, history_ids, seed_files) -> Result<(), StoreError>  // Human only, once
Reader::import_proposal(id) -> Result<Option<ImportProposal>, StoreError>                   // sha-checked
Reader::import_proposals() -> Result<Vec<ImportProposal>, StoreError>

am_config::department::{ImportWrite { path, before: Option<Vec<u8>>, after: Vec<u8> }}
ImportPlan.writes: Vec<ImportWrite>; ImportPlan::fingerprint(&self) -> String
ImportRefusal::IdCollision { file, id, existing }; ExportRefusal::Name(String)
ConfigWriter::apply_import(&self, by: Actor, writes: &[ImportWrite], consent: &WideningConsent)
    -> Result<Vec<HistoryEntry>, WriteError>; WriteError::ImportStopped { file, written, cause }

am_server::{ImportApplier, ImportPreview, ImportApplyRefusal, ImportRefusalKind}; AppStateBuilder::import_applier
GET  /api/v1/imports              (CLI class, read)  -> Vec<am_api::ImportProposalDto>
POST /api/v1/imports/{id}/apply   (UI class) body am_api::ImportApplyBody { confirmToken? }
     call 1 -> 202 ConfirmIssuedDto with preview; call 2 -> 200 am_api::ImportAppliedDto
     token decision `import#<plan fingerprint>`, item `import:<id>`

am_app::cli::DepartmentContext gains identity: Arc<dyn ProjectIdentity>
am_app::import_apply::applier(root: &Path, store: &Store, knowledge: PathBuf) -> Arc<dyn ImportApplier>
```

## Tasks & Acceptance

1. Tests first (red run below): am-config `department_import.rs` and `department_export.rs` additions, `import_apply.rs`; am-store `import_proposal.rs`; am-app `department_cli.rs` recording; trust `widening_import_apply.rs`, `widening_import_recomputed.rs`, `widening_import_ui_only.rs`.
2. Store record and commands; migration 0050.
3. am-config plan writes and fingerprint, name fixes, id collision, export name refusal, writer `apply_import`.
4. am-app CLI recording and the applier; serve wiring.
5. am-server routes, state, DTOs, generated types; check-deps consent site.

## Questions for the PR (recommendation each)

Listed in the PR body.

## Verification

Targeted nextest runs of every new and touched test file, clippy `-D warnings`, fmt, and the xtask checks; the commit gate runs `just check`.

</intent-contract>

## Implementation Notes

### Red run

Before any source change, `CARGO_TARGET_DIR=~/cargo-target/s411b cargo nextest run --no-fail-fast` of each new and touched test target (am-config `department_import`, `department_export`, `import_apply`; am-store `import_proposal`; am-app `department_cli`; am-e2e `widening_import_apply`, `widening_import_recomputed`, `widening_import_ui_only`). Excerpt of what it printed (one line per distinct error, in order):

```text
error[E0432]: unresolved import `am_config::department::ImportWrite`
error[E0609]: no field `writes` on type `ImportPlan`
error[E0599]: no method named `apply_import` found for struct `ConfigWriter` in the current scope
error[E0599]: no method named `fingerprint` found for struct `ImportPlan` in the current scope
error: could not compile `am-config` (test "import_apply") due to 15 previous errors
error: could not compile `am-config` (test "department_import") due to 6 previous errors
error[E0432]: unresolved import `am_store::NewImportProposal`
error[E0599]: no method named `propose_import` found for struct `Writer` in the current scope
error[E0599]: no method named `import_proposal` found for struct `Reader` in the current scope
error[E0599]: no method named `import_proposals` found for struct `Reader` in the current scope
error[E0599]: no method named `record_import_applied` found for struct `Writer` in the current scope
error: could not compile `am-store` (test "import_proposal") due to 14 previous errors
error[E0560]: struct `DepartmentContext` has no field named `identity`
error: could not compile `am-app` (test "department_cli") due to 1 previous error
error[E0432]: unresolved imports `am_api::ImportAppliedDto`, `am_api::ImportProposalDto`
error[E0433]: cannot find `import_apply` in `am_app`
error[E0425]: cannot find type `ImportProposal` in crate `am_store`
error[E0599]: no method named `import_applier` found for struct `AppStateBuilder` in the current scope
error: could not compile `am-e2e` (test "widening_import_apply") due to 6 previous errors
error: could not compile `am-e2e` (test "widening_import_recomputed") due to 6 previous errors
error: could not compile `am-e2e` (test "widening_import_ui_only") due to 6 previous errors
```

### What was built

- am-store: migration 0050 (`import_proposals`, `import_proposal_files`, `import_applications`, append-only triggers); `import.rs` with `Writer::propose_import`, `Writer::record_import_applied` (Human only, in the transaction; once), `Reader::import_proposal(s)` (each file's sha256 and the set hash checked); audit `import.proposed` / `import.applied` without content. Schema version pins in 17 store tests moved 49 to 50.
- am-config: `check_names` judges non-ASCII names and collisions among taken paths only; `IdCollision` for a folded team or MCP server id; `ImportPlan.writes` and `fingerprint()`; a secret-looking value in a written or seeded file is a plan error; `taken_files`; export refuses the names import refuses (`ExportRefusal::Name`); writer `apply_import` (all checks before any write, exact bytes, creates by hard link, `ImportStopped` on a later failure; `place_step` and `resolve_exact` split out of `create_with` and `resolve`).
- am-server: `import.rs` (`GET /api/v1/imports`, CLI class; `POST /api/v1/imports/{id}/apply`, UI class, always two calls, token decision `import#<fingerprint>`); state slot released with the writer; route table test.
- am-api: `ImportApplyBody`, `ImportProposalDto`, `ImportAppliedDto`.
- am-app: `agentic import` records the Proposal (only the files the plan reads) through `open_project_unchanged`, prints its id, and its last line changed; `import_apply.rs` applier; serve wiring.
- xtask: `crates/am-server/src/import.rs` added to the `WideningConsent::listed` sites.

## Plan Change Log

- 2026-12-17: the "D1 into a project holding D2 and the Owner" verify is run as D1 (one seat edited) into a full Company A copy whose D1 workflow has an active schedule: a project with D2 and the Owner but no D1 does not validate (D2's flow fans out to D1's seats), so it cannot hold an active schedule to pause. Every import's apply pauses active schedules of every workflow it carries, changed or not. Only the files the plan reads are recorded (not-imported files never enter the store).
- 2026-12-17: written; branch renamed from `story/4-11b` to `story/4-36` so the plan gate finds this plan by its entry (part a's finished plan holds ticket '11').

## Review Triage Log

## Finishes
- finished 2026-12-17T08:53:45Z, source f2330355fba2
