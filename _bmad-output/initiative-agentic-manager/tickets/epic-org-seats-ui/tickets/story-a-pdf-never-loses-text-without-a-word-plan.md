---
title: 'A PDF never loses text without a word'
type: bugfix
ticket: 37
created: '2026-12-29'
status: built
baseline_revision: '069b729b0e116ea39f7c0984e27b6b933670561c'
route: full
route_source: auto
risk: high
review: quick
review_source: pinned
lenses_ran: [quick]
review_loop_iteration: 0
followup_review_recommended: false
context:
  - '{project-root}/AGENTS.md'
  - '{project-root}/docs/crate-notes/pdf_oxide.md'
warnings: []
deferred: []
source_seal: 665d040e58242400981919711e85a176986adb8091117c5f878b1fee03b86024
---

<intent-contract>

## Intent

**Problem:** pdf_oxide 0.3.82 leaves out text in three cases and reports nothing, so the app takes the PDF for read whole: text under a layer membership rule that hides it with every layer on (DR-499), a text block with the letters `ET` in a stream over 256 KB (DR-500), and forms it does not take for text-bearing forms (DR-501).

**Approach:** Before the text is read, a look of our own through the pages, their resources and their forms finds the first and third case. The objects at fault are written again, in memory, as an incremental update at the end of the file, and the library reads the result whole. A page with a stream over 256 KB is read a second way, which parses the whole stream. What cannot be read whole is refused in the words that exist.

## Boundaries & Constraints

**Always:** the check runs only in the extract helper, on its one thread, within its heap, time and expansion limits; the file on disk is never written; the mended file is looked through again and refused unless every object reads back as written and nothing is left to mend; the reader's warnings are heard as before.

**Never:** a new crate or library version, new wording, a new mark, raw fuzz inputs in the repository, an edit of the deferred register (Sofia's).

## I/O & Edge-Case Matrix

| Scenario | Input / State | Expected Output / Behavior | Error Handling |
|----------|--------------|---------------------------|----------------|
| Rule hides text with every layer on | `/AllOff`, `/AnyOff`, `/VE` with `/Not`; as an object, in resources, inherited, on a form | All the text | Refused if the file cannot be mended |
| Rule in the page's content | Inline `/OCMD` that hides | Refused, naming the page | `PageNotReadWhole` |
| Stray `ET` over 256 KB | In a string, a font name, a comment; in a page, a form, a file with layers | All the text | Refused if the second reading lacks text the first has |
| Odd `/Subtype` | Escaped, indirect, after a string with `/Subtype /Image`, nested | All the text | Refused if the file cannot be mended |
| Font only from an `/ExtGState` | A form with no `/Font` | All the text | Refused if the file cannot be mended |
| Nothing to lose | `ET` under 256 KB, a plain layer, a plain form, a long page | The same text as before | None expected |

</intent-contract>

## Code Map

- `crates/am-extract/src/pdf.rs` -- the text layer: opening, page pass, text pass
- `crates/am-extract/src/pdf_mend.rs` -- new: the look, the mending, the update
- `crates/am-extract/src/lib.rs` -- the module list
- `crates/am-e2e/tests/trust/support/silent_losses.rs` -- the PDFs, built in Rust
- `crates/am-e2e/tests/trust/rule_14_silent_losses.rs` -- the tests, through the real helper

## Tasks & Acceptance

**Execution:**
- [x] `crates/am-e2e/tests/trust/rule_14_silent_losses.rs`, `support/silent_losses.rs`, `rule_14_page_check.rs` -- the matrix, seen to fail first
- [x] `crates/am-extract/src/pdf_mend.rs` -- find and mend rules and forms; tell the long streams
- [x] `crates/am-extract/src/pdf.rs` -- read the mended bytes; read a long page both ways
- [x] `docs/crate-notes/pdf_oxide.md`, `docs/release-notes/v0.1.0.md` -- what is closed, and what older versions left out

**Acceptance Criteria:**
- Given story 35's 219 ordinary PDFs, when they are read before and after, then the outcomes and text are the same, apart from text that was lost and is now there.
- Given the helper's heap, time and sandbox tests, when they run, then they pass unchanged.
- Given the branch, when `fuzz-nightly` runs on it, then all five jobs are green.

## Implementation Notes

### Red run

Before any source change, with pdf_oxide 0.3.82 as merged in story 35. The file labels are cut short (`...`).

`CARGO_TARGET_DIR=~/cargo-target/s537 cargo nextest run -p am-e2e --test rule_14_silent_losses --test rule_14_page_check --no-fail-fast`

```text
        FAIL [   0.044s] (27/37) am-e2e::rule_14_page_check text_shown_while_a_layer_is_off_is_not_lost_without_a_word
    panicked at crates/am-e2e/tests/trust/rule_14_page_check.rs:628:18:
    nothing in the layer: not whole text: Err(DocumentNotReadWhole)

        FAIL [   0.328s] (35/37) am-e2e::rule_14_silent_losses text_the_library_drops_is_read_or_the_file_is_refused
    panicked at crates/am-e2e/tests/trust/rule_14_silent_losses.rs:52:5:
    rule /AllOff: Ok(Text(UntrustedData { label: ..., content: Text("visible"), row: None }))
    rule /AnyOff: Ok(Text(UntrustedData { label: ..., content: Text("visible"), row: None }))
    rule /VE with /Not: Ok(Text(UntrustedData { label: ..., content: Text("visible"), row: None }))
    rule /VE, on and off at once: Ok(Text(UntrustedData { label: ..., content: Text("visible"), row: None }))
    rule in a file that declares no layers: Ok(Text(UntrustedData { label: ..., content: Text("visible"), row: None }))
    rule written in the page's resources: Ok(Text(UntrustedData { label: ..., content: Text("visible"), row: None }))
    rule in resources a page inherits: Ok(Text(UntrustedData { label: ..., content: Text("visible"), row: None }))
    rule on a form: Ok(Text(UntrustedData { label: ..., content: Text("visible"), row: None }))
    rule written in the page's content: Ok(Text(UntrustedData { label: ..., content: Text("visible"), row: None }))
    ET in a string: Ok(Text(UntrustedData { label: ..., content: Text("visible"), row: None }))
    ET as a font's name: Ok(Text(UntrustedData { label: ..., content: Text("visible"), row: None }))
    ET in a comment: Ok(Text(UntrustedData { label: ..., content: Text("visible"), row: None }))
    ET in a file with layers: Ok(Text(UntrustedData { label: ..., content: Text("visible"), row: None }))
    ET in a form's content: Ok(Text(UntrustedData { label: ..., content: Text("visible"), row: None }))
    form with an escaped /Subtype: Ok(Text(UntrustedData { label: ..., content: Text("visible"), row: None }))
    form with an indirect /Subtype: Ok(Text(UntrustedData { label: ..., content: Text("visible"), row: None }))
    form with a string that holds /Subtype /Image: Ok(Text(UntrustedData { label: ..., content: Text("visible"), row: None }))
    form drawn by a form with an escaped /Subtype: Ok(Text(UntrustedData { label: ..., content: Text("visible"), row: None }))
    form with a font only from an /ExtGState: Ok(Text(UntrustedData { label: ..., content: Text("visible"), row: None }))

     Summary [   1.159s] 37 tests run: 35 passed, 2 failed, 0 skipped
```

The two tests that pass here pin what must not change: ordinary files near the cases read the same, and the file on disk is not written. A first run used `(10 am ET)`, which does not lose text: the library takes `ET` for the operator only when a space or one of `( < [ / %` follows it. The case is now `(10 am ET daily)`.

### The 219 ordinary PDFs

Story 35's 219 files, read with the reader as it was merged there and with this story's sources, in the same scratch program (no sandbox or heap cap; those are the tests' part):

| Outcome | Before | After |
|---|---|---|
| Whole text | 118 | 118 |
| Text with a mark | 90 | 90 |
| No text layer | 5 | 5 |
| Refused | 6 | 6 |

Each file has the same outcome, and all 219 texts are the same byte for byte. No file that was read is refused. The look found nothing to mend in any of them, and some hold a page over 256 KB whose two readings agree. Measured again after each review pass's fixes, with the same result.

### Added after the source

`rule packed in an object stream` (a file with an object stream and a table that is a stream) and the unit tests in `pdf_mend.rs` were written after the source, to test the writing of the update. They were not seen to fail before it.

## Plan Change Log

## Review Triage Log

### 2026-12-29 — Review pass 1
- verdicts: high 1, medium 5, low 4, false 0
- findings:
  - `[high]` `[patch]` A damaged object was written again as the library repaired it, so its warning was gone and a refused file came back whole. The objects to mend are now loaded once more and heard first: refused, or marked, as without mending.
  - `[medium]` `[patch]` What annotations and form fields show was not looked at. It is now; a stray `ET` in a long one refuses, because the library cannot be told to parse it.
  - `[medium]` `[patch]` A form that takes its font from the page was still skipped. Any form that shows text and has neither `/Font` nor `/XObject` gets an empty `/Font`.
  - `[medium]` `[patch]` A dictionary that is a stream object was passed over. It is taken as the library takes it.
  - `[medium]` `[patch]` An odd form already loaded in another role was taken for a plain one. A second reader that loads nothing is asked.
  - `[medium]` `[patch]` A rule named by reference in the content was missed. Refused, as one written there.
  - `[low]` `[patch]` Mending a rule dropped the object's other entries. Only `/OCGs`, `/VE` and `/P` go.
  - `[low]` `[owner]` A page over 256 KB with a string never closed, read whole today, is refused. See Owner decision.
  - `[low]` `[patch]` No deadline check inside one long list. Each entry checks it.
  - `[low]` `[documented]` A form with no `/Subtype` at all is still silent: outside the ticket's three cases, listed in the crate note.
- the new cases were seen to fail before the fix: 13 of the loss cases read as whole text without "kept", and `a_mended_object_keeps_its_mark` came back with no mark.

### 2026-12-29 — Review pass 2
- verdicts: high 0, medium 1, low 6, false 0; all of pass 1's fixes confirmed closed
- findings:
  - `[medium]` `[patch]` A form that shows only an empty string (an empty field) counted as showing text, and the file was refused. Only a string that is neither empty nor one space counts.
  - `[low]` `[patch]` Mending an object that is a rule and a list of forms could drop a form. The rule object is no longer changed: what names it gets a rule of ours in its place.
  - `[low]` `[patch]` Mending shared resources changed how a page using them was read. The form gets a copy of its own.
  - `[low]` `[patch]` A NUL before the `R` of a reference in the content hid the rule.
  - `[low]` `[kept]` A long annotation with `(10 am ET)` is refused though nothing is lost. Told apart, a real `ET` the search does not see could make up for a stray one it does.
  - `[low]` `[kept]` An object that nothing draws can refuse or mark a file. It errs on the safe side; see Owner decision.
  - `[low]` `[patch]` The Design Notes were out of date.
- the new cases (NUL, form named `/P`, empty field) were seen to fail before the fix.

### 2026-12-29 — Review pass 3 (verify only)
- verdicts: high 0, medium 0, low 3; every fix of passes 1 and 2 confirmed closed
- findings:
  - `[low]` `[patch]` Damaged resources behind two references were replaced unheard. Every reference on the way is now loaded and heard. The new case was seen to fail before the fix.
  - `[low]` `[kept]` More encrypted files are refused, because what names a rule is written again, not the rule. See Owner decision.
  - `[low]` `[patch in part]` One large resources object shared by many forms is copied for each. The writing now checks the deadline; the heap limit bounds the rest (a crafted file only; not run in the real helper).
- these last two patches were checked by the tests and the 219 files, not by another review.

### 2026-12-29 — Reopened after CI
- The Linux job failed two tests of the helper's limits, `many_streams_each_under_the_limit_give_no_text` and `pages_sharing_one_stream_give_no_text`: over 30 s, where 25 s is allowed (16 s in the local gate). Their pages decode to 60 MiB of spaces, which this story's checks scanned and read more often.
- `[patch]` Content that holds no `T`, `D`, `'` or `"` can neither show text nor draw a form, so it is not read a second way; content with no `B` holds no `BDC`, so it is not searched for one. The heap limit tests are unchanged.
- Review pass 4 (verify only): `D` was missing from those bytes at first (N-4), so a long form that only sets a font and draws another form was not read a second way, and the text came in the wrong font. The new case, run without the `D`, was red:

```
form read in the wrong font, drawn by a form over 256 KB: Ok(Text(UntrustedData { label: "file:work/case.pdf@59e37472…", content: Text("visible\n\n\nabcd"), row: None }))
Summary [   1.845s] 4 tests run: 3 passed, 1 failed, 0 skipped
```

  Two earlier tries at the case were refused with and without the `D`, so they showed nothing and were dropped.
- `[kept]` N-3 stays a known limit: a crafted file whose many forms share one very large resources object needs much memory and time; the helper's limits end it.

### 2026-12-29 — Reopened for the owner's answer: refusals name their reason
The owner accepted the refusals below, and asked that each names its reason in plain words (encrypted, damaged page, too large), with a test for the wording. This story's own checks get a refusal of their own with those reasons. What the library itself reports keeps its words.

Red before any source change (the tests now compare the whole sentence):

```
rule named by reference in the page's content: Err(PageNotReadWhole { page: 1 })
rule named by reference, with a NUL: Err(PageNotReadWhole { page: 1 })
form read in the wrong font, drawn by a form over 256 KB: Err(DocumentNotReadWhole)
rule written in the page's content: Err(PageNotReadWhole { page: 1 })
rule written in a form's content: Err(DocumentNotReadWhole)
ET in a stamp: Err(DocumentNotReadWhole)
ET in a field: Err(DocumentNotReadWhole)
Summary [  11.226s] 173 tests run: 172 passed, 1 failed, 0 skipped

FAIL am-extract pdf_mend::tests::a_file_with_no_table_to_add_to_is_refused
FAIL am-extract pdf_mend::tests::an_encrypted_file_is_mended_or_refused
Summary [   0.149s] 4 tests run: 2 passed, 2 failed, 17 skipped
```

The first of these two went back to the words it had: the library reports that damage itself, so the refusal is not new. "Damaged" is tested by the cases with a rule in a page's or a form's content.

### Owner decision

**Accepted by the owner, 2026-12-29**, with the wording asked for above.

None of the 219 files is refused that was read before. By design, though, these rarer files, read today, would be refused:
1. a page over 256 KB so malformed that the full parse lacks text the search finds (a string never closed). No text is known to be missing from it today;
2. an annotation or form field whose drawing is over 256 KB and holds `ET` as a word where the library happens to cope, or that is hidden;
3. a file that cannot be mended (encrypted, or it does not say where its table is) with a form or rule at fault that no page draws (this can be an ordinary encrypted page that names a hiding rule it never uses and holds a date string), and a form with no font of its own that shows only two or more spaces;
4. files that lose text silently today and cannot be mended: an encrypted one whose object to write holds a string or a stream, one that does not say where its table is, a rule in the content itself, a stray `ET` in a long annotation.

The fourth kind is what the ticket asks for. The first three lose nothing today, and are the owner's to accept.

## Design Notes

Mending the file, and not the text, keeps the library's own layout, fonts and warnings for the text that comes back. The look uses a reader of its own whose warnings are dropped, because it loads objects the text never needs (pictures); the reader that gives the text meets its own objects again and is heard.

An encrypted file is mended only when the objects to write hold no string and no stream, because those would have to be encrypted.

Where a membership rule is named, one that names no layer is put in its place, which always shows its text; the rule's own object is not changed. That matches how the app reads layers: every layer on (owner, 2026-12-28).

## Verification

**Commands:**
- `CARGO_TARGET_DIR=~/cargo-target/s537 cargo nextest run -p am-e2e --test rule_14_silent_losses --test rule_14_page_check` -- expected: all pass
- `CARGO_TARGET_DIR=~/cargo-target/s537 cargo nextest run -p am-e2e -E 'binary(/rule_14/) + binary(/sandbox/)'` -- expected: all pass
- `just check` -- expected: green, run by the commit

## Auto Run Result

**Summary:** each of the three losses is read whole, or the file is refused in words that name the reason (owner, 2026-12-29). A look before the read (`pdf_mend.rs`) mends rules and forms in memory; a page with a stream over 256 KB is read a second way (`pdf.rs`).

**Files:** `crates/am-extract/src/{pdf_mend.rs (new), pdf.rs, lib.rs}`, `crates/am-e2e/tests/trust/{rule_14_silent_losses.rs (new), support/silent_losses.rs (new), rule_14_page_check.rs}`, `crates/am-e2e/Cargo.toml` (the test's entry), `docs/crate-notes/pdf_oxide.md`, `docs/release-notes/v0.1.0.md`.

**Review:** two rounds and a verify-only pass: 1 high and 6 medium, all fixed; lows fixed or kept as the log says.

**Verification:** 173 extraction, rule 14 and sandbox tests pass; the 219 ordinary PDFs give the same outcomes and text; clippy is clean.

**Risks:** the mending leans on how pdf_oxide 0.3.82 behaves (listed in the crate note for a version bump). The kinds of files under Owner decision would be refused though they read today.

**Follow-up review:** not recommended; `fuzz-nightly` on the branch is owed before merge.

## Finishes

- finished 2026-12-28T23:05:20Z, source a5168633ae06
- finished 2026-12-29T00:11:55Z, source 01114dab1eef
- finished 2026-12-29T00:39:32Z, source 665d040e5824
