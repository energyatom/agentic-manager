---
title: 'A Source loads one page into a table with provenance'
type: feature
ticket: 1
created: '2026-12-29'
status: built
baseline_revision: 'd419d6953c615f5867dd1ddeaa986567371ce18e'
route: full
route_source: auto
risk: high
review: full
review_source: pinned
lenses_ran: ['network half', 'store, engine and app half', 'verify-only']
review_loop_iteration: 2
followup_review_recommended: false
context:
  - '{project-root}/AGENTS.md'
  - '{project-root}/docs/crate-notes/texting_robots.md'
  - '{project-root}/docs/crate-notes/scraper.md'
  - '{project-root}/docs/crate-notes/dom_smoothie.md'
  - '{project-root}/docs/crate-notes/htmd.md'
warnings: []
deferred: []
source_seal: 6e7c07ae0fccd77f151a315ad0461eecf08ae8e93026e5f65d7cdaf5d48b2c88
---

<intent-contract>

## Intent

**Problem:** A Source can only read files from a drop folder. No Source reads a web page, and none writes table rows, so a table can be filled from the web only by hand.

**Approach:** An `http-reader` Source names its pages, an output table, a mapping and a key. A load run fetches each page through `Fetcher` (robots.txt, product user agent, at least 1 s per host, the owner seat's hosts), reads it in the sandboxed extract helper, maps the declared fields with a type check, and upserts the rows by key with their provenance and taint in one transaction per page. No model is called.

## Boundaries & Constraints

**Always:** all HTML parsing in the `agentic-extract` child; every request through `EgressClient` as the owner seat; robots.txt read before any page request of a host, on every redirect hop too; every row from a page stored with taint 1; one audit entry per request with its Source.

**Ask First:** a new advisory, licence, crate or version; a depth limit other than 128.

**Never:** `parse_json_ld`; JSON-LD switched on; an HTML crate in another workspace crate; a reqwest client outside am-net; cleaning, normalising or enriching a value; a setting that skips robots.txt; department words in `crates/` or `web/src`; raw fuzz inputs in the repository; edits to the architecture, PRD, UX, decision record or deferred register.

## I/O & Edge-Case Matrix

| Scenario | Input / State | Expected Output / Behavior | Error Handling |
|----------|--------------|---------------------------|----------------|
| First load | Page with a table of N rows | N rows with provenance and taint 1; report read 1, new N | None expected |
| Same page again | Unchanged | Zero rows written; all unchanged | None expected |
| One row changed | Same keys | That row updated, its version up by one | None expected |
| robots.txt disallows the URL | 200 with a rule | Zero page requests; skipped in the report | Load still succeeds |
| robots.txt answers 5xx, or cannot be reached | 503, network error | Zero page requests to the host; skipped | Load still succeeds |
| robots.txt answers 4xx | 404 | Everything allowed | None expected |
| Host outside the owner seat's list | Any | Zero requests; blocked and audited | Load fails, one Failure item |
| Redirect | To a URL robots.txt disallows, or a host not allowed | Next hop not requested | Skipped, or failed as blocked |
| Hostile tables | Deep nesting, tables in captions, a very large table | Read whole, or stopped by depth, time or memory in plain words | No row from the page; the next page is read |
| JSON-LD | Title and text only there; malformed `\u` | Nothing of it in the result | None expected |
| Bad value | Word in a number column | Row rejected: row number, column, type; never the value | Other rows load |
| `sources test` | Any | What a load would do with the first page | Writes no row, record, item or run |

</intent-contract>

## Supply-chain report (2026-12-29, before the first line of source)

Read first in a scratch folder (Winston, PR 340), then run on the real lockfiles in this worktree. The owner's go for all four crates and for htmd 0.8.0 came on 2026-12-29, passed on by the manager.

- **Pins:** texting_robots 0.2.2, scraper 0.29.0 (`default-features = false, features = ["errors"]`), dom_smoothie 0.19.0, htmd 0.8.0.
- **Workspace lock:** 13 crates added, no existing version moved: bstr 0.2.17, dom_smoothie 0.19.0, ego-tree 0.11.1, flagset 0.4.7, gjson 0.8.1, htmd 0.8.0, html-escape 0.2.15, lazy_static 1.5.1, minimal-lexical 0.2.1, nom 7.1.3, regex-automata 0.1.10, scraper 0.29.0, texting_robots 0.2.2. The earlier look expected 18 crates and htmd on markup5ever_rcdom; htmd 0.8.0 uses ego-tree by default, so DR-514's sentence on markup5ever_rcdom is out of date.
- **Fuzz lock:** 35 crates added, no existing version moved, every added checksum also in the workspace lock.
- **cargo deny** (licences, bans, sources), macOS and Linux graphs, both locks: pass, no new exception.
- **cargo audit:** 0 vulnerabilities in both. Warnings, all on `main` before: RUSTSEC-2026-0543 (chrono), RUSTSEC-2024-0370 (proc-macro-error), RUSTSEC-2026-0192 (ttf-parser), RUSTSEC-2024-0429 (glib), field-offset 0.3.6 yanked.
- **Sources of the 13:** no `build.rs`, no proc-macro, none yanked; file, process and network use only in tests or example binaries. `unsafe` as a word count: bstr 55, ego-tree 51, minimal-lexical 44, regex-automata 36, gjson 18, html-escape 13, nom 6, flagset 3, lazy_static 2; none in the four crates themselves.
- **Known and accepted:** gjson 0.8.1 is unmaintained with open unsoundness (DR-513). It is reached only from dom_smoothie's JSON-LD reader, which stays off.

Nothing surprising was found, so the build went on.

## Design

### Pages, fields and mapping

- The pages of an `http-reader` Source are `scope.url`, then `scope.seeds`, each once. When `scope.allowed_hosts` is set, a page's host must match it as well as the owner seat's hosts.
- A mapping gives each column a source field. A field is the text of a table's column header, or one of three page fields: `url` (the page's final address), `title`, `text` (the main content as Markdown). A header of the same name in the table that is used wins over the page field.
- The first table whose headers hold every field that is not a page field gives the rows. When only page fields are mapped, the page is one row.
- Type check, no cleaning: `text` and `status` take the text as read (a status must be one of the declared values); `integer`, `number`, `boolean`, `date`, `datetime` and `json` take only their own plain written form (`1,200` is not a number); a `url` column takes the cell's link target when it has one, made absolute, and only http or https. An empty cell is an absent value, and a required column without one rejects the row.
- A row that fails is rejected with its number, column and type. The value is not repeated.

### robots.txt

- Agent name `AgenticManager`; user agent `AgenticManager/<version> (+https://github.com/energyatom/agentic-manager)`: product, version and public repository (AD-39; owner, 2026-12-29), and never a contact, name, host or path of the person or the Mac.
- Rules that end in `$` past a cost of 1,000 (one each, more for a `*` or a long rule) disallow the host: the crate compiles each to a regular expression, and this file is read in the app itself.
- Read once per origin (scheme, host, port) and kept 24 h. 2xx: its rules. 4xx: all allowed. 5xx, a network error, a redirect that ends nowhere, or any other status: all disallowed, and that answer is kept 10 minutes rather than 24 h, so a short outage does not stop a Source for a day.
- **A rule that is not UTF-8.** The crate drops it without a word, which would be a silent allow. So the text is checked first: if any line has bytes that are not UTF-8 outside its comment, the whole host is disallowed. A comment in Latin-1 changes nothing.
- **A file over 500 KiB.** It is cut at the last line end within 500 KiB; the rules before it apply and the rest is not read, as RFC 9309 (2.5) allows. A file with no line end in its first 500 KiB is disallowed.
- **Any parse error**, such as one oversized `$` rule, disallows the host.
- **`Crawl-delay`** is clamped before it becomes a `Duration`. The wait between two requests to a host is the largest of 1 s, `limits.rate_per_host` and the delay. A delay over 60 s is not waited for and not ignored: the host's later pages are skipped in this load, in words.

### Fetcher

- The wait covers robots.txt, pages and redirect hops, and holds across loads in one process.
- am-net follows redirects itself today and knows no robots.txt. A request can now say that redirects come back to the caller. The `Fetcher` follows at most three, each a new request with its own host, robots.txt and wait.
- A page's body is read up to the smaller of 32 MiB and what is left of the Source's bytes for a load.
- One audit entry per request, `source.fetched`: Source, owner seat, host, kind (robots or page), status, bytes. No path or query, because a URL can hold private words; the row's provenance holds the URL. A blocked request is audited by am-net as before, and by `source.fetched` with no status.

### Extract helper

- A new input kind, HTML, with the charset of its header. The helper is not told the page's address: links in the Markdown stay as written, and the mapping makes a `url` column absolute. Text is decoded by byte-order mark, header, `<meta>`, UTF-8, then windows-1252.
- Order: decode, parse (scraper), measure the depth without recursion, tables and links, main content (dom_smoothie, JSON-LD off), Markdown (htmd, `Error(128)`).
- A page nested deeper than 128 is refused before dom_smoothie and htmd run, because they recurse and a stack overflow would end the helper without plain words.
- Time and memory stay the helper's own caps (30 s, 512 MiB); their words are the ones that exist.

### Store

- One transaction per page: rows upserted by key, provenance, item hashes, the page's report line. A row is updated only in its mapped columns. When two rows of a load have one key, the first is kept and the later one is counted as a duplicate.
- Migration 0057 adds `row_provenance` (row version to Source, connector, URL, fetched-at, sha256, load run) and `load_pages` (the ingest report). Both are append-only.
- Row history names the actor as the import of the Source; taint is 1.

### CLI and API

- `agentic sources list`, `test`, `load`, `status`.
- `GET /api/v1/sources`, `GET /api/v1/sources/{id}/status`; `POST /api/v1/sources/{id}/test` and `/load` for a signed-in person in the UI. A drop-folder Source still loads only from the terminal or its trigger.

### Size

About 3,000 lines of source and 2,500 of tests. The stop is 4,000 of source.

## Code Map

- `crates/am-domain/src/sources.rs`, `net.rs` -- the `Fetcher` and `PageExtract` ports; the redirect choice
- `crates/am-net/src/lib.rs` -- hands a redirect back when asked
- `crates/am-connectors/src/{robots,fetcher,http_reader,mapping}.rs` -- new
- `crates/am-extract/src/{html,lib,child,parent}.rs` -- the HTML kind
- `crates/am-store/src/{sources,pages,rows}.rs`, `migrations/0057_*.sql` -- the page transaction and its reads
- `crates/am-engine/src/{sources,web_load}.rs` -- the load run
- `crates/am-app/src/{web_sources,sources,extract,egress,cli,main,serve,drop_watch}.rs` -- wiring and commands
- `crates/am-server/src/{sources,routes,state}.rs`, `crates/am-api/src/lib.rs` -- the routes
- `fuzz/`, `.github/workflows/fuzz-nightly.yml` -- `fuzz_html`

## Tasks & Acceptance

**Execution:**
- [x] Supply-chain check on both lockfiles
- [x] `docs/crate-notes/{texting_robots,scraper,dom_smoothie,htmd}.md`
- [x] The failing tests, then their red run below
- [x] The source, crate by crate in the order of the Code Map
- [x] `fuzz_html` with its seeds, the workflow matrix and the pinned list
- [x] `docs/config-schema.md`: page fields and headers in a mapping
- [x] The depth limit measured

**Acceptance Criteria:**
- Given the ticket's verify line, when the trust tests run, then each clause has a test that failed before the source.
- Given the branch, when `fuzz-nightly` runs on it, then all six jobs are green and `fuzz_html` has more than zero executions.
- Given `just supply-chain`, when it runs, then it passes with no new exception.

## Implementation Notes

### Red run

2026-12-29, before any source edit. `cargo nextest run --no-fail-fast` for each target. Three targets build today and fail on an assertion; the others name ports, types and methods that do not exist yet.

```text
        FAIL [   0.010s] (1/4) am-server::route_table the_table_holds_exactly_the_shipped_routes
    thread 'the_table_holds_exactly_the_shipped_routes' panicked at crates/am-server/tests/route_table.rs:383:5:
    assertion `left == right` failed
     Summary [   0.111s] 4 tests run: 3 passed, 1 failed, 0 skipped

        FAIL [   0.010s] (14/28) am-e2e::rule_14_fuzz_nightly the_pins_time_and_limits_are_unchanged
    thread 'the_pins_time_and_limits_are_unchanged' panicked at crates/am-e2e/tests/trust/rule_14_fuzz_nightly.rs:107:9:
    missing: target: [fuzz_text, fuzz_pdf, fuzz_csv, fuzz_xlsx, fuzz_zip, fuzz_html]
        FAIL [   0.097s] (23/28) am-e2e::connectors_html_crates the_json_ld_reader_is_never_called_and_stays_off
    thread 'the_json_ld_reader_is_never_called_and_stays_off' panicked at crates/am-e2e/tests/trust/connectors_html_crates.rs:91:5:
    assertion `left == right` failed: one place builds a Readability
      left: 0
     right: 1
     Summary [   0.163s] 28 tests run: 26 passed, 2 failed, 0 skipped

error[E0432]: unresolved imports `am_domain::FetchRefused`, `am_domain::FetchedPage`, `am_domain::Fetcher`, `am_domain::PageRequest`
  --> crates/am-connectors/tests/fetcher.rs:14:86
error[E0407]: method `send_one` is not a member of trait `EgressClient`
  --> crates/am-connectors/tests/fetcher.rs:77:5
error: could not compile `am-connectors` (test "fetcher") due to 3 previous errors
error: could not compile `am-connectors` (test "mapping") due to 2 previous errors
error[E0432]: unresolved import `am_domain::PageContent`
  --> crates/am-e2e/tests/trust/rule_14_web_pages.rs:20:17
error[E0599]: no method named `extract_page` found for struct `Extractor` in the current scope
   --> crates/am-e2e/tests/trust/rule_14_web_pages.rs:131:10
error[E0432]: unresolved import `am_store::LoadPageRow`
  --> crates/am-e2e/tests/trust/support/web.rs:12:16
error[E0560]: struct `SourcesContext` has no field named `egress`
   --> crates/am-e2e/tests/trust/support/drop.rs:240:13
error[E0599]: no method named `load_pages` found for struct `am_store::Reader` in the current scope
error[E0599]: no method named `row_provenance` found for struct `Reader` in the current scope
error[E0599]: no method named `source_items` found for struct `Reader` in the current scope
error: could not compile `am-e2e` (test "connectors_robots_disallow") due to 3 previous errors
error: could not compile `am-e2e` (test "connectors_web_hostile") due to 3 previous errors
error: could not compile `am-e2e` (test "connectors_web_load") due to 7 previous errors
error: could not compile `am-e2e` (test "connectors_web_untrusted") due to 3 previous errors
error: could not compile `am-e2e` (test "golden_web_rows") due to 5 previous errors
error: could not compile `am-e2e` (test "rule_14_web_pages") due to 6 previous errors
error[E0432]: unresolved imports `am_api::SourceDto`, `am_api::SourceTestDto`, `am_api::SourceTestPageDto`
 --> crates/am-server/tests/source_routes.rs:9:14
error[E0432]: unresolved imports `am_server::SourceDesk`, `am_server::SourceRefusal`
error: could not compile `am-server` (test "source_routes") due to 2 previous errors
```

### Depth limit, measured (2026-12-29)

- 128 counts every open element, `<html>` and `<body>` included. 125 nested `<div>` with a `<p>` in the innermost are read; one more is refused in words.
- Each table nested in a cell costs four levels (`table`, `tbody`, `tr`, `td`): 30 fit.
- 4,346 HTML pages already on the build Mac (tool manuals and system help; nothing was downloaded), whole page, deepest text or element: median 8, 90% within 14, 99% within 16, deepest 23. None over 64, none over 128.
- These are documentation pages. Pages built by large web apps nest deeper, and none was measured, because the story allows no download. 128 leaves five times the deepest page seen; no reason was found to change it. A page over it fails in words and stores nothing, so a real one would show in the ingest report.

### JSON-LD switch, checked by hand

With `disable_json_ld: false`, `json_ld_is_never_read` failed (`left: "canary-title-7f31"`, `right: "How the tide tables are made"`) and `the_json_ld_reader_is_never_called_and_stays_off` failed ("html.rs turns JSON-LD on"). The switch was put back to `true` and both pass.

### Review round 1

Two read-only reviewers (network half; store, engine and app half): 2 high, 4 medium, 13 low. Each fix has a test, and these failed before the fixes, 2026-12-29:

```text
        FAIL am-connectors::robots an_encoded_letter_does_not_pass_a_rule
        FAIL am-connectors::robots a_nul_ends_a_line_in_the_checks_as_in_the_crate
        FAIL am-connectors::robots a_cut_file_with_a_byte_order_mark_loses_its_last_line
        FAIL am-connectors::mapping a_number_is_never_rounded
        FAIL am-connectors::mapping a_small_page_cannot_make_large_rows
     Summary [   4.018s] 20 tests run: 15 passed, 5 failed, 0 skipped
        FAIL am-e2e::connectors_web_desk a_load_that_panics_is_ended_as_failed
        FAIL am-e2e::connectors_web_desk an_interrupted_loads_counts_are_its_report
        FAIL am-e2e::connectors_web_load a_test_reads_one_page
        FAIL am-e2e::connectors_web_load a_load_never_reads_past_its_bytes
        FAIL am-e2e::rule_14_web_pages noscript_hides_nothing
     Summary [  21.338s] 50 tests run: 45 passed, 5 failed, 0 skipped
```

The new tests of `fetcher.rs` name `FetchRefused::Cut`, which did not exist, so they were first run with their fixes in place.

- **High, fixed.** A long title or `<base>` repeated in each of many rows could fill the app's memory: a row is measured before it is built (64 KiB, an address 8 KiB), and a page's rows end at 64 MiB together.
- **High, fixed.** A NUL in robots.txt hid rules from the checks before the crate: it now ends a line there too.
- **Medium, fixed.** A redirect target is read only up to 8 KiB and a host name of 253 characters.
- **Medium, fixed.** The bytes of a page that was cut, or broke off, count towards the load's limit. A page that does not fit in what is left is `failed` in words.
- **Medium, fixed.** A test reads one page (AD-39), and over the API within 60 s.
- **Medium, open.** AD-21 wants the page's write (`CommitPage`, `NewLoadPage`) named at one call site by `check-deps`. That is a gate file, the owner's to change: the rule and its test are in the PR, not in the code.
- **Low, fixed.** A redirect's host is not named in the refusal; numbers that would be rounded are refused, inside JSON too; a dropped request still owes its wait; a cut robots.txt with a byte-order mark; `<noscript>` taken out before the parsers that would read it; one Source's hosts do not decide for another; percent-encoded letters in rules and addresses; a load that breaks off ends as `failed`; the parser's self-test comes before the files are read; an interrupted load reports what it stored; refusal words as one line. A widening hold and a load left running at a serve start were right already and now have tests.

### Review round 2

The same two halves, read again: 0 high, 5 medium, 10 low. These failed before the fixes, 2026-12-29:

```text
        FAIL am-connectors::robots a_group_may_name_the_product_with_its_version
        FAIL am-connectors::robots every_spelling_of_an_address_meets_its_rule
        FAIL am-connectors::robots a_twice_encoded_dot_stays_where_it_is
        FAIL am-connectors::robots an_empty_disallow_allows_nothing_that_a_rule_closes
        FAIL am-connectors::robots costly_patterns_disallow_the_host
        FAIL am-connectors::fetcher a_dropped_request_still_owes_the_host_its_wait
        FAIL am-connectors::fetcher only_so_many_hosts_are_remembered
     Summary [   1.922s] 41 tests run: 34 passed, 7 failed, 0 skipped
        FAIL am-e2e::rule_14_web_pages noscript_hides_nothing
     Summary [  19.461s] 11 tests run: 10 passed, 1 failed, 0 skipped
error[E0277]: can't compare `u32` with `Option<_>`
   --> crates/am-e2e/tests/trust/connectors_web_desk.rs:193:5
```

`stop_everything_ends_a_running_load` is in the file that did not compile. It was seen to fail afterwards, with the watch for a stop turned off by hand (`left: "succeeded"`, `right: "failed"`), and the watch put back.

- **Medium, fixed.** Characters that only one of the two address parsers encodes (`{ } | \ ^ ' " < >`, the backtick), and a real `*` or `$`, are spelled one way in rules and addresses.
- **Medium, fixed.** The `$` rules of a robots.txt have one cost limit (1,000, more for each `*` and 64 bytes), and at most 64 robots.txt files are kept.
- **Medium, fixed by name only.** A number read by serde_json could differ in its last digit. The app already builds it with `float_roundtrip`, through `jsonschema`; am-connectors now asks for it itself. No crate or version changes. The new assertions passed before that change too.
- **Medium, fixed.** A request dropped after it was sent is in the audit, as `interrupted`.
- **Medium, fixed.** Stop everything ends a running load of pages, whichever process set it (AD-20). A load a person starts while the stop holds runs.
- **Low, fixed.** A page is checked as it parses after its `<noscript>` is taken out; a dot made by decoding; `Disallow:` with no value; a group named with a version; the Failure item of a load that broke off says why; how many pages were left is not given when it is not known; the words for pages past a limit.
- **Low, written down.** In a `json` column the last of two equal keys stays (`docs/config-schema.md`).
- **Low, open.** The owner seat's allowed hosts are read once more after the hold check, as for every other egress user, so an edit in those milliseconds counts. A load whose own ending cannot be written blocks its Source until `agentic serve` starts again.

### Verify-only pass

One read-only reviewer over the round-2 fixes: 0 high, 1 medium, 3 low, all four fixed; the rest confirmed.

```text
        FAIL am-connectors::robots a_line_that_is_no_directive_does_not_become_one
     Summary [   0.121s] 16 tests run: 15 passed, 1 failed, 0 skipped
```

- **Medium, fixed.** A bare `User-agent` line, which the crate passes over, ended the group and opened a path a later rule closes. **Low, fixed.** So did a directive's name written with `%XX`. Only the value of a line the crate reads as a rule is respelled; this is the test above.
- **Low, fixed, no test.** A stop between a load's start and its first look at the audit was missed: the mark is now taken before the load starts. A page written out longer than the limit on expanded bytes is refused at once.

### The `check-deps` rule for a page's write (owner, 2026-12-29)

The owner approved round 1's open item for this story: shipped code names `CommitPage` and `NewLoadPage` only in `crates/am-store/src/` and `crates/am-engine/src/web_load.rs`. A tightening change, in `xtask/src/deps.rs`. Its test before the rule:

```text
        FAIL [   0.321s] (1/1) xtask::check_deps a_loaded_pages_write_is_named_only_by_the_store_and_the_load_run
    panicked at xtask/tests/check_deps.rs:4359:9:
    crates/am-engine/src/run.rs must fail
     Summary [   0.321s] 1 test run: 0 passed, 1 failed, 65 skipped
```

### After the pull request (2026-12-29; the plan was reopened for it)

The owner decided that the user agent names the public repository, as AD-39 says, and nothing of a person or a Mac. An independent review of the first commit found 0 high, 0 medium and 2 low. Before the changes:

```text
        FAIL am-connectors::fetcher the_user_agent_is_product_version_and_repository_only
    AgenticManager/0.1.0
     Summary [   0.068s] 17 tests run: 16 passed, 1 failed, 0 skipped
        FAIL [   5.032s] am-e2e::connectors_robots_disallow every_request_carries_the_product_user_agent
      left: "AgenticManager/0.1.0"
     right: "AgenticManager/0.1.0 (+https://github.com/energyatom/agentic-manager)"
        FAIL [  53.536s] am-e2e::connectors_web_desk stop_everything_ends_a_running_test
    the test is ended: Some(SourceTestDto { page: SourceTestPageDto { url: "https://docs.example.org/list", outcome: "read", ...
     Summary [  53.548s] 14 tests run: 12 passed, 2 failed, 0 skipped
```

The `fixed-hosts` check refused the repository's host. The owner approved listing `github.com` on 443 ("named in the user agent, never contacted"), with a new rule that only `crates/am-connectors/src/fetcher.rs` may name it, and a test that it is never contacted. `api.github.com` and `codeload.github.com` stay refused. Before the entry, then with the entry and no rule:

```text
        FAIL xtask::fixed_hosts github_is_named_only_in_the_website_readers_user_agent
    the user agent: crates/am-connectors/src/fetcher.rs:1: the fixed host github.com is not on the list of hosts the app may name (AD-12: no telemetry); ...
        FAIL xtask::fixed_hosts the_repository_names_only_listed_hosts
     Summary [   2.241s] 11 tests run: 9 passed, 2 failed, 0 skipped

        FAIL xtask::fixed_hosts github_is_named_only_in_the_website_readers_user_agent
    crates/am-connectors/src/robots.rs:  (+https://github.com/energyatom/agentic-manager) must fail
     Summary [   2.263s] 11 tests run: 10 passed, 1 failed, 0 skipped
```

am-net already refuses the host, so `the_host_named_in_the_user_agent_is_never_contacted` passed at once. It was proven by a mutation, since undone: with am-net's seat check letting `github.com` through, it failed.

```text
        FAIL am-e2e::connectors_robots_disallow the_host_named_in_the_user_agent_is_never_contacted
    Some(Seat { seat: "s1" }): expected Blocked, got HTTP 200
     Summary [   4.702s] 5 tests run: 4 passed, 1 failed, 0 skipped
```

The refusal is the ordinary allow-list's, which the owner accepted as built: the app itself never contacts github.com; only a seat whose `allowed_hosts` lists it can read there, by the owner's choice. A third commit, for which the plan was reopened once more, says exactly that in the list's reason and renames the test to `the_app_itself_never_contacts_github_only_a_seat_that_lists_it_can`; the test now also checks that a seat that lists the host reads there. That addition passed at once: the code did not change.

Both Linux jobs failed on the first commit: `a_parser_that_is_not_isolated_means_no_request` expected macOS's words from the real check. The desk's test seam now takes the check's answer, so both refusals are tried on every platform, for a load and a test; the real check is still run, whatever its words. The red on Linux, then here with the changed test before the source:

```text
        FAIL [   0.987s] (2220/5520) am-e2e::connectors_web_desk a_parser_that_is_not_isolated_means_no_request
    panicked at crates/am-e2e/tests/trust/connectors_web_desk.rs:258:5:
    the text extractor .../agentic-extract is missing; text extraction is off until agentic is reinstalled. Nothing was loaded
     Summary 2223/5520 tests run: 2222 passed, 1 failed, 8 skipped

error[E0308]: mismatched types: expected `IsolatedCommand`, found `Result<_, String>`
error: could not compile `am-e2e` (test "connectors_web_desk") due to 2 previous errors
```

- **Low, fixed.** Stop everything ends a running `sources test` too, over the API and from the terminal.
- **Low, open.** The wait between two requests to a host is kept in one process's memory. A load or test from the terminal takes the project's lock, so it is refused while `agentic serve` has that project open. What is left: two projects that read one host at the same time, and two processes one right after the other, can ask it less than 1 s apart.

## Plan Change Log

- The full run found three faults in the story's own tests, now right: the golden test spelled a sample id and could be left out on a platform, and the desk's second load was refused only while the first was still running, which a busy machine did not keep to.

- `sources test` reads the Source's first page only, and the I/O matrix row says so: AD-39 makes a test one item.
- robots.txt: the limit on `$` rules is a cost of 1,000, not 2,000 rules.

- `am-store`'s new file is `pages.rs`, not `web_load.rs`; `am-app` gained `web_sources.rs` (the Source file read for a load, and the API's desk).
- `PageRead` carries the bytes of a page that was refused after it was read, so they count towards `limits.max_bytes_per_load`.
- An `http-reader` Source with `render`, `account`, `scope.include`, `scope.exclude`, or an output of records or knowledge is refused in words before any request: this version cannot honour them, and passing over one would load more than the file says.
- Loads a dead process left running are ended when `agentic serve` opens the project, no longer by the drop folders' watch, which starts later and would have ended a load started from the app.
- Closing the project ends a load started from the app; its run is `failed` and the pages it had stored stay.
- The size refusal of the extract helper says "file" where it said "archive", since a page can meet it too.
- `<noscript>` content is not read.
- Test inputs changed after the red run: the hostile caption page needed an empty `<thead>` to reach the slow path; the far-too-deep page went from 400,000 to 10,000 levels, which the debug build parses in time and which is as far past the limit; the hand-off test's control now compares the first step's taint and the branches' lineage, because the sample flow's own web search taints the branches either way.
- Tests added after the source, so with no red run of their own: `crates/am-store/tests/source_pages.rs` and `crates/am-e2e/tests/trust/connectors_web_desk.rs`.
- The 21 store tests that pin the schema version say 57.

## Finishes

- finished 2026-12-29T13:58:46Z, source d8ac03b308c2
- finished 2026-12-29T16:31:07Z, source 1eb760fcaa5c
- finished 2026-12-29T17:16:04Z, source 6e7c07ae0fcc
