---
title: 'Import dialog with its diff'
type: 'feature'
ticket: '11'
created: '2027-01-01'
status: built
baseline_revision: '69a3188bd9e38f2a2b6a022d3f64a138bfe5bb77'
route: 'full'
route_source: 'pinned'
risk: 'high'
review: 'quick'
review_source: 'pinned'
lenses_ran: ['quick', 'security']
review_loop_iteration: 0
followup_review_recommended: false
context:
  - '{project-root}/AGENTS.md'
  - '{project-root}/docs/owner-standing-rules.md'
warnings: ['oversized']
deferred: []
source_seal: ed1f3320241268d157bfc9ed6192b673ff541a1b97bd7e2c44320e8698797b49
---

<intent-contract>

## Intent

**Problem:** A department zip can be imported only from a terminal (`agentic import` records a Proposal), and the app has no screen that shows what an import adds or applies it. The server has the apply route (story 4.11b) and nothing calls it.

**Approach:** An "Import department…" button on the Org page opens a dialog. The person picks a zip; its bytes go to a new UI-class route, which has the isolated child parse them, plans the import with `plan_import` and records epic 4's import Proposal. The dialog shows the plan in sections and every outside instruction text in full under its flag. Apply runs the existing two-call apply through the shared `WideningDialog`. Dismiss sends nothing.

## Boundaries & Constraints

**Always:**
- The zip is read only by the isolated `agentic-extract` child (AD-13), from bytes on its stdin. When the parser cannot be isolated the upload is refused in the Doctor's words and nothing is parsed.
- The upload and the single-review read are `UiClass`; the CLI token is refused. Opening an import writes nothing to the project or the runtime folder except the Proposal record.
- What is confirmed is what was shown: the review carries the plan's fingerprint as `shown`; Apply sends it back on both calls, and a plan that now differs is refused (409 `import-changed`) before a token is issued. The dialog then reads the review again.
- Every imported string is redacted, then has its hidden characters escaped, and travels as `UntrustedTextDto`; the page draws it as text in the untrusted well.
- Apply acts only on a trusted event (`isTrusted`). Dismiss has the first focus; Escape dismisses.
- Schedules arrive paused, and the dialog says so and "Nothing runs until you review the diff."
- DESIGN tokens only; works by keyboard; axe clean in light and dark.

**Never:**
- No new crate, npm package, migration or config field. No edit to PRD, architecture, UX spines or decision record.
- No command-line command named in anything the dialog can show.
- No department vocabulary in `crates/` or `web/src`.
- No change to `crates/am-app/src/serving.rs`, `am-domain` redaction, the accounts probe, `am-store`/`am-server` stop files or `web/src/stop/StopEverything.tsx` (open PRs); importing `Popover`/`Refused` from the last is fine.
- No weaker check on the existing apply route.

## I/O & Edge-Case Matrix

| Scenario | Input / State | Expected | Test |
|---|---|---|---|
| Open | zip: 2 tools, 1 MCP server, 1 schedule, web search on | 200 review with an id; each listed under its section; one Proposal recorded; project tree unchanged | `widening_import_dialog`, Playwright |
| Turns on | a seat with web search on | section `capabilities`, heading "Turns on", holds the widening's effect sentence; the 202 lists it too | `widening_import_dialog`, Playwright |
| Instructions | seat body, goal, backstory, SKILL.md, a skill reference | each in full with its file, flagged "Written outside this project" | `widening_import_dialog`, vitest |
| Hostile text | bidi or zero-width characters, markup | escaped as `\u{XXXX}`; markup drawn as text | `widening_import_dialog`, vitest |
| Import with errors | a seat naming an unknown team | 200 review, `id` null, `errors` listed, nothing recorded; no Apply button | `widening_import_dialog`, vitest |
| Not a zip, or too large | garbage bytes; over 32 MiB | refused in words; nothing recorded; over-size refused by the page before sending and by the server (413) | `widening_import_dialog`, vitest |
| No isolated parser | self-test failed | 409 `import-paused` in the Doctor's words; nothing parsed or recorded | `widening_import_dialog` |
| CLI token | upload or single review with the CLI token | 403 `ui-class-only` | `widening_import_dialog`, `route_table` |
| Apply | real click, then confirm | call 1 opens `WideningDialog`; call 2 writes the files; the schedule is paused; the chart is read again and a notice says it | Playwright, vitest |
| Apply with no or a wrong token | `{shown}` alone; a made-up token | 202 and nothing written; 403 `confirm-token-invalid` and nothing written | `widening_import_dialog`, Playwright |
| Project changed since shown | a tracked file edited after the review | Apply: 409 `import-changed`, no token frame; the dialog reads the review again and says it changed | `widening_import_dialog`, vitest |
| Scripted click | `element.click()` | nothing is sent | Playwright, vitest |
| Kept | "Keep current access" | nothing written; the import dialog stays open | vitest |
| Nothing widens | only a description changes | still confirmed; the dialog does not claim that something widens | vitest |
| Dismiss | button or Escape | no request; project unchanged; focus back on the opener | Playwright, vitest |
| Account missing | a seat names an Account this Mac lacks | its line ends "not on this Mac yet" | `widening_import_dialog` |

</intent-contract>

## Code Map

- `crates/am-server/src/import.rs` -- the import routes and the `ImportApplier` port; `refusal_response` fixes name terminal commands today.
- `crates/am-server/src/seat_access.rs` `keep_file` -- the pattern for a raw-bytes upload with a size cap.
- `crates/am-server/src/{routes,state,lib}.rs`, `crates/am-server/tests/route_table.rs` -- route, builder and re-export wiring; the pinned route list.
- `crates/am-app/src/import_apply.rs`, `department.rs` (`print_plan`, `shown`) -- the applier; how the CLI words the same plan.
- `crates/am-app/src/extract.rs` -- the only file that may name `Extractor` (`xtask seam-guard`); `zip_entries` reads a zip by path.
- `crates/am-app/src/web_sources.rs` `isolated(places)` -- self-test and parser command for the server.
- `crates/am-app/src/serve.rs` ~379 -- where the applier is handed to the server.
- `crates/am-config/src/department.rs` `ImportPlan`, `plan_import`, `taken_files`.
- `crates/am-api/src/lib.rs` ~826 -- the import DTOs, not exported to TypeScript yet.
- `crates/am-e2e/tests/trust/support/import.rs` -- the rig; `support/drop.rs` `isolated(helper)` and `extract_child` give a test parser.
- `crates/am-e2e/src/bin/agentic-e2e.rs` -- the browser tests' server; lacks the `__exec-clean` mode the parser is started through.
- `web/src/sheet/edits.ts` `EditsStore.run` -- the whole two-call confirmation; `tell`, `bump`.
- `web/src/confirm/{WideningDialog,SentenceList,UntrustedBlock,confirm.ts,confirm.css}`; `web/src/app/App.tsx` draws `snap.review`.
- `web/src/org/useOrgEditor.tsx`, `web/src/pages/{OrgPage,OrgRoute}.tsx`, `web/src/app/routes.tsx` -- "Add team" is the button to sit beside.
- `web/e2e/server.ts`, `web/e2e/org-edit.spec.ts`, `web/e2e/axe.ts`; `.github/workflows/ci.yml` web job.

## Tasks & Acceptance

**Execution:**

API (pinned for the tests):
- [x] `crates/am-api/src/lib.rs` -- `ImportReviewDto { id: Option<String>, source: UntrustedTextDto, shown: String, summary: String, files: Vec<ImportFileDto>, sections: Vec<ImportSectionDto>, instructions: Vec<ImportTextDto>, errors: Vec<UntrustedTextDto> }`; `ImportFileDto { path: UntrustedTextDto, change: String /* new|changed|unchanged */, diff: Option<UntrustedTextDto> }`; `ImportSectionDto { key: String, heading: String, lines: Vec<UntrustedTextDto> }` (only non-empty sections); `ImportTextDto { file: UntrustedTextDto, what: String, text: UntrustedTextDto }`; `ImportApplyBody` gains `shown: Option<String>`; export these, `ImportAppliedDto` and the body to TypeScript. `summary` is counts in words: "adds 2 tools, 1 MCP server and 1 schedule" ("adds or changes" when a file changed; tools counted by distinct name; files when none of the three).
- [x] Section keys and headings: `teams` Teams, `tools` Tools, `mcp-servers` MCP servers, `schedules` "Schedules (they arrive paused)", `hosts` "Hosts it may reach", `capabilities` "Turns on" (the sentences of `CapabilityOn` and `CapabilityProvider`), `accounts` Accounts, `accepts` "Hand-offs accepted", `hand-offs` Hand-offs, `event-triggers` "Event triggers (they arrive paused)", `grants` "Table grants", `review-gates` "Review gates" (the plan's lines plus the sentences of widenings that remove or weaken a human gate), `seeds` "Reference files for this Mac", `also-paused` "Also paused, outside the import", `dashboards` Dashboards, `not-imported` "Not imported".
- [x] `crates/am-server/src/import.rs` and wiring -- port `ImportDesk { open(by, name, zip) -> BoxFuture<Result<ImportReviewDto, ImportApplyRefusal>>; review(id) -> Result<ImportReviewDto, ImportApplyRefusal> }`, builder method `import_desk`; `POST /api/v1/imports/zip/{name}` and `GET /api/v1/imports/{id}`, both `UiClass`; `ImportRefusalKind::Paused` is 409 `import-paused`; on apply, `shown` given and unequal to the fingerprint is `import-changed` and burns any token; the fixes no longer name commands.
- [x] `crates/am-app/src/extract.rs` -- `zip_bytes_entries(isolated, root, name, bytes, caps)` through `checked_for(root)`; share the answer handling with `zip_entries`.
- [x] `crates/am-app/src/import_desk.rs` (new), `serve.rs` -- `import_desk::desk(root: &Path, store: &Store, places: &Places) -> ImportDesk` value with a `test-support` `with_parser(Result<IsolatedCommand, String>)`; builds the DTO; records as the owner only when the plan can be applied; rewords a project that does not load without a command.
- [x] `crates/am-e2e/src/bin/agentic-e2e.rs`, `.github/workflows/ci.yml` -- `__exec-clean` first in `main`, as `agentic` does; the web job also builds `agentic-extract`.
- [x] `web/src/imports/ImportDialog.tsx` (new, with its CSS and test) -- choose, read, review, apply; props `{ api, edits, onClose, onImported }` plus a test seam for `isTrusted`, so stories 5.12, 5.13 and 9.16 can open it. Title `"<source>" <summary>.`
- [x] `OrgPage`/`OrgRoute`/`useOrgEditor`/`routes.tsx` -- the "Import department…" button; after an import: notice, `bump`, hold read again.
- [x] `WideningDialog`/`confirm.ts`/`App.tsx` -- with no sentence: title "Confirm this change", a lead that claims no widening, button words kept.
- [x] `web/e2e/import-department.spec.ts` (new) -- the ticket's Verify, axe in both themes, keyboard only; the zip is built in the spec (stored entries, `node:zlib` `crc32`).

**Acceptance Criteria:**
- Given the ticket's zip, when it is opened, applied and confirmed, then its files exist in the project and its schedule is paused.
- Given an open import, when it is dismissed, then the project tree is byte-identical and no apply request was sent.
- Given any import, when Apply is pressed, then nothing is written before the second confirmation.

## Implementation Notes

Rules for whoever edits: change files with the Edit and Write tools only (exceptions: `cargo fmt`, `cargo xtask gen-types`, `plan_gate.py finish`, `npm ci --ignore-scripts`). No scripts, heredocs, redirects, symlinks or `cd` chains; absolute paths. Prefix each cargo call with `export CARGO_TARGET_DIR=~/cargo-target/s511`. Never `cargo clean`, commit, push, touch the Keychain or the network. If a hook refuses, stop and report its exact words. Web tests: `npm --prefix <web> test -- <files>` and `npm --prefix <web> run typecheck`.

### Red run

2027-01-01, before any change under a `src/` folder. W is the worktree's absolute path; each cargo call ran after `export CARGO_TARGET_DIR=~/cargo-target/s511`.

1. `cargo nextest run --manifest-path W/Cargo.toml -p am-e2e --test widening_import_dialog --no-fail-fast` (exit 101): the test does not compile, because the API it pins is missing. All 16 of its tests are red by this; none has run yet.

```text
error[E0432]: unresolved imports `am_api::ImportReviewDto`, `am_api::ImportSectionDto`
  --> crates/am-e2e/tests/trust/widening_import_dialog.rs:41:50
error[E0433]: cannot find `import_desk` in `am_app`
   --> crates/am-e2e/tests/trust/widening_import_dialog.rs:127:24
error[E0405]: cannot find trait `ImportDesk` in crate `am_server`
   --> crates/am-e2e/tests/trust/widening_import_dialog.rs:134:59
error[E0599]: no method named `import_desk` found for struct `AppStateBuilder` in the current scope
   --> crates/am-e2e/tests/trust/widening_import_dialog.rs:134:10
error: could not compile `am-e2e` (test "widening_import_dialog") due to 4 previous errors
```

2. `cargo nextest run --manifest-path W/Cargo.toml -p am-server --test route_table --no-fail-fast` (exit 100): 4 tests run, 3 passed, 1 failed. The two sets are cut here to what differs.

```text
        FAIL [   0.017s] (1/4) am-server::route_table the_table_holds_exactly_the_shipped_routes
    thread 'the_table_holds_exactly_the_shipped_routes' (87021473) panicked at crates/am-server/tests/route_table.rs:439:5:
    assertion `left == right` failed
      left: {… ("GET", "/api/v1/imports"), ("GET", "/api/v1/inbox"), …}
     right: {… ("GET", "/api/v1/imports"), ("GET", "/api/v1/imports/{id}"), ("GET", "/api/v1/inbox"), …}
     Summary [   0.516s] 4 tests run: 3 passed, 1 failed, 0 skipped
```

3. `npm --prefix W/web test -- src/imports/ImportDialog.test.tsx src/confirm/WideningDialog.test.tsx` (exit 1), before any source file under `web/src` other than these two tests was touched. The dialog's tests cannot load, because there is no dialog; the confirmation with no sentence says "Review 0 changes".

```text
 FAIL  src/imports/ImportDialog.test.tsx [ src/imports/ImportDialog.test.tsx ]
Error: Failed to resolve import "./ImportDialog" from "src/imports/ImportDialog.test.tsx". Does the file exist?
 FAIL  src/confirm/WideningDialog.test.tsx > the privilege-widening confirmation dialog > with no sentence asks for the change without saying that it widens anything
TestingLibraryElementError: Unable to find an accessible element with the role "dialog" and name "Confirm this change"
  Name "Review 0 changes":
 Test Files  2 failed (2)
      Tests  1 failed | 9 passed (10)
```

4. `AM_E2E_CHANNEL=chrome npm --prefix W/web run e2e -- import-department --timeout 15000` (exit 1), on the unchanged page (bundled with `vite build` alone, as the typecheck fails on the tests above), with `agentic`, `agentic-extract` (signed) and `agentic-e2e` built. All 6 tests fail for want of the button. The server's own log shows the second gap: without `__exec-clean` the test server cannot isolate the parser.

```text
Running 6 tests using 1 worker
  agentic: Text fallback and imports are paused: the parser could not be isolated on this Mac.
  agentic: Why: the helper did not run its canary check (the helper exited with code 2).
  ✘  1 [local-chrome] › e2e/import-department.spec.ts:128:1 › the review says what the zip adds, and apply writes it only after the second confirmation (15.0s)
  ✘  6 [local-chrome] › e2e/import-department.spec.ts:238:1 › the whole import works by keyboard alone (15.0s)
    Error: locator.click: Test timeout of 15000ms exceeded.
    Call log:
      - waiting for getByRole('button', { name: 'Import department…' })
```

Fixture correction, in a test that had never run: `only_the_token_of_what_was_shown_writes_the_files` (`widening_import_dialog.rs`) looked for a paused schedule row, but its rig runs no scheduler, so there was no row for the import to pause. The fixture now seeds the row `weekly-0` (`SyncTrigger`, then the owner's `ResumeTrigger`) before the import. The assertion is unchanged.

Test added during the build, after the dialog's code and so never seen red: "stays open when the file picker is closed with no file" (`ImportDialog.test.tsx`).

5. Review round 1, before its patches: `cargo nextest run --manifest-path W/Cargo.toml -p am-e2e -p am-server -p am-config -E 'binary(/widening_import/) or test(a_refusals_words) or binary(import_outside)' --no-fail-fast` (exit 100) and `npm --prefix W/web test -- src/imports/ImportDialog.test.tsx` (exit 1).

```text
     Summary [   5.721s] 46 tests run: 40 passed, 6 failed, 2670 skipped
        FAIL am-config::import_outside the_fingerprint_covers_who_decides_each_review_gate
        FAIL am-e2e::widening_import_apply after_a_stop_that_leaves_errors_applying_again_is_refused_naming_validate
        FAIL am-e2e::widening_import_dialog a_new_files_own_text_is_shown
        FAIL am-e2e::widening_import_dialog the_zips_name_holds_no_key_and_no_quote
        FAIL am-e2e::widening_import_dialog every_widening_the_confirmation_lists_is_in_the_review
    not in the review: Adds the MCP server notes: its tools may run commands on this Mac, and seats given them could start processes.
        FAIL am-server import::tests::a_refusals_words_have_their_hidden_characters_escaped

     × refuses a file over 32 MiB before sending it, and says the server's refusal of another
     × says in its own words that the import now has errors, and shows them in the well alone
     × has the project read again when an apply stopped part-way, and keeps its words
     × marks what the confirmation quotes as written outside the project
     × shows a new file's own text, and says that it is new
      Tests  5 failed | 11 passed (16)
```

The new browser assertion (a new file's text, "https://notes.example/mcp") was seen failing too, against a server built before the patches: 2 failed, 36 passed with `--repeat-each 2`.

6. Review round 2, before its patches (same two commands, narrowed):

```text
     × reads the review again and says it changed when the project moved under it
AssertionError: expected 'The project or the import changed sin…' not to contain 'Nothing was written'
        FAIL am-e2e::widening_import_dialog the_zips_name_holds_no_key_and_no_quote
    team' adds 1 file. [redacted] 'xʺ＂.zip
```

One assertion of story 4.11b changed on purpose: `after_a_stop_that_leaves_errors_applying_again_is_refused_naming_validate` asked the 500 `import-failed` words to name a command. The import dialog now shows those words, so the test asks for none there, and for "refused until they are fixed" instead. Its 422 half, which names the command, is unchanged; the dialog never shows those words.

## Plan Change Log

- 2027-01-01, review pass 1: sections gain `widens`; `ImportFileDto.diff` of a new file is its whole text; the dialog's props gain `onStopped`.
- 2027-01-01, after CI on the PR: reopened only to regenerate `ImportFileDto.ts`, whose comment was stale. The first commit's gate had missed it, because the xtask in the build dir had been built from the main checkout and its checks read that checkout.

## Review Triage Log

### 2027-01-01 — Review pass 1 (quick and security lenses)

verdicts: high 0, medium 8, low 9, false 1

findings:
- medium, patch: a new file's content (an MCP server's address or command, its tool classes, a cap, a Source) was in neither the review nor the confirmation. Its whole text is shown.
- medium, patch: widenings such as a linked folder were first read in the second confirmation. New section `widens`, "Also widens access", beyond the plan's pinned list.
- medium, patch: a gate's "a person" could become "an AI seat" after the review with the same fingerprint. The fingerprint covers the gates' lines.
- medium, patch: refusal words quoting the import kept hidden characters and stood outside the well.
- medium, patch: a key in the zip's name was stored in the project database.
- medium, patch: a quote in the zip's name could end the title's own and forge its words.
- medium, patch: after an apply that stopped part-way the chart and the hold were stale.
- medium, patch: the second confirmation said that imported text was from the project's files.
- low, patch: the raw file name in the page's own size refusal; "choose the zip again" where nothing could be chosen; "You see all"; `import-failed` naming a command.
- low, defer: the review read again no longer lists the files an import never takes.
- low, defer: a seed file is listed by its path alone; its content is not shown.
- low, defer: no cap on the review's size; a zip near the limits (64 MB expanded) costs much memory in the server and the page.
- low, defer: every opened zip that could be applied stays recorded, and `GET /api/v1/imports` reads them all. (Dismiss is as the Design Notes say.)
- low, defer: a seat with no model of its own gets no line on the company's default Account.
- false: an import that sets a Source to `cleanup: delete` needs no typed id. The writer refuses that import under any consent (`cleanup_delete_writes.rs`); what is left is low, deferred: it is refused only after the confirmation.

### 2027-01-01 — Review pass 2 (verify only)

verdicts: medium 1, low 3

findings:
- medium, patch: a refusal after the first file was placed said "Nothing was written" and left the chart stale. The page reads the project again after every refusal and no longer claims it.
- low, patch: the page dropped the words on triggers that stay paused; characters that look like quotes passed in the zip's name.
- low, defer: a zip refused as it is opened (an id given twice, an odd path) has its words, which quote the zip, shown outside the well; they are redacted and escaped.

## Auto Run Result

**Summary:** "Import department…" on the Org page opens a dialog. A zip is parsed by the isolated child, planned, recorded as an import Proposal and shown in sections, with every outside text and every new file in full. Apply goes through the two-call confirmation; Dismiss sends nothing.

**Files:** new `am-app/src/import_desk.rs`, `web/src/imports/`; two routes in `am-server/src/import.rs`; DTOs in `am-api`; small changes in `am-config` (fingerprint, two messages) and the shared confirmation.

**Review:** pass 1 had 8 medium findings, all patched, and pass 2 had 1, patched. 7 lows are deferred (the triage log); they are for the deferred register. No further review is recommended: pass 2 was the last of the two allowed, and its patches are wording, a re-read of the project and a longer list of quote characters, each with a test.

**Verification:** whole browser suite 222 passed (before pass 2's patches), then `import-department` 18 of 18 (three times each test); am-e2e `widening_import*` 36 passed; web unit tests 747 passed; clippy and typecheck clean. `just check` runs in the commit.

**Residual risks:** the route class of the two new routes is an owner decision; the ⌘K entry waits for story 5.13.

## Design Notes

- **Route class.** AD-15 and AD-38 leave open which class creates an import Proposal from a local zip. UI class is the stricter reading and is taken here; named as an OWNER DECISION in the PR.
- **Dismiss.** The store's import records are append-only and have no discard. Dismiss therefore sends nothing: the record stays, unapplied, and can be applied only by a person through the same confirmation. A discard mark would need a migration.
- **⌘K.** The palette is story 5.13. Until then the dialog opens from the Org page; 5.13 adds the entry.
- **Folders.** A browser hands over files, so the dialog takes a zip; folders stay with the terminal import.

## Verification

**Commands:**
- `cargo nextest run -p am-server -p am-app` and `cargo nextest run -p am-e2e -E 'binary(/widening_import/)'` -- pass
- `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --check`, `cargo xtask check-forbid`, `cargo xtask seam-guard` -- clean
- `npm test`, `npm run typecheck`, `npm run build` in `web/` -- pass
- `npx playwright test import-department org-edit` on the installed Chrome, after building `agentic`, `agentic-extract` (signed by `cargo xtask sign-helpers`) and `agentic-e2e` -- pass

## Finishes

- finished 2027-01-01T14:40:12Z, source 8a4f1b6a31de
- finished 2027-01-01T15:01:13Z, source ed1f33202412
