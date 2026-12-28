---
title: 'The PDF inputs that crash the parser are triaged, then fixed'
type: bugfix
ticket: 35
created: '2026-12-28'
status: built
baseline_revision: '45d239d06e2c9ca809f6477ef2ae1d202ff912c0'
route: oneshot
route_source: auto
risk: high
review: quick
review_source: pinned
lenses_ran: [quick]
review_loop_iteration: 2
followup_review_recommended: false
context:
  - '{project-root}/AGENTS.md'
  - '{project-root}/docs/crate-notes/pdf_oxide.md'
warnings: []
deferred: []
source_seal: 1446b1bb2c64ba5651900a7deb5eed667f41aae7039ab702cbc79d068065af43
---

<intent-contract>

## Intent

**Problem:** The first `fuzz_pdf` run that worked saved 143 inputs that crash the PDF reader (DR-490). In the app the helper process catches the crash and the file is refused as "not a PDF this app can read", so nothing else is lost, but valid PDFs are refused with a wrong reason.

**Approach:** All 143 crashes are one bug in pdf_oxide 0.3.78, fixed upstream in 0.3.82. Ten hand-written PDFs, one for each call path that reached the bug, fail first on 0.3.78 and pass on 0.3.82, in process and through the real helper. The warnings the app relies on moved between the two versions, so the code that sorts them is mapped again in the same story. No raw fuzz input enters the repository.

</intent-contract>

## Implementation Notes

### Triage

- One cause: `pdf_oxide-0.3.78/src/document.rs:25363`, `has_standalone_obj_keyword`. It looks at the three bytes before each `obj` in an object's header by slicing a `str`; when that cut falls inside a multi-byte character it panics. The text is the header line, plus up to four more lines, read with `from_utf8_lossy`, so one stray byte is enough. It is a panic, not a memory error; no input ran out of memory, hung or took a signal.
- 143 of 143 inputs panic there on 0.3.78, in a build with debug assertions and overflow checks and in a release build alike.
- The bug is in pdf_oxide, not in our code. Upstream #2995 and #3016; fixed in 0.3.82, which reads the header as bytes. In a scratch crate 0.3.82 crashes on none of the 143.
- Ten call paths reached it: `page_count` probing `get_page` by scanning, 52; `cached_page_content` through the same scan, 22; `find_catalog_by_scan`, 17; `cached_page_content` loading the content stream, 12; `get_page_from_tree`, 11; `load_fonts`, 9; `get_page_count_standard` loading the page tree's root, 7, and the catalog, 4; `extract_paths` loading a form, 7; `process_xobject` loading a form, 2.

### Decisions

- The fixtures are built in Rust, in `crates/am-e2e/tests/trust/support/wrapped_headers.rs`, not saved as files beside the fuzz seeds: the seeds must stay as they are for the comparison run, and a builder shows what each PDF is. Each one's call path was read from a backtrace on 0.3.78, and the ten match the ten above.
- Nine of the ten split the header with a comment, which the PDF format allows. The catalog's uses a no-break space, because the reader checks that header on opening and repairs the file when it meets a comment there.
- The in-process test gives each PDF its own thread. A panic leaves pdf_oxide's per-thread list of objects being loaded as it was, so in one thread the later files are refused for that and their own panic is hidden. The app is not exposed to this: its helper reads one file per process.
- pdf_oxide 0.3.82 asks for `jiff` 1.0.1 or later, so the workspace's own pin moves from 1.0.0 to 1.1.1 with it. That is the app's time library, so the bump reaches beyond the PDF helper.

- The reader is told not to look for repeated heads and feet (`RunningArtifacts::Off`). By default 0.3.82 reads the whole document for them, on threads of its own from 256 pages, and the helper's heap limit only holds for one thread (`docs/crate-notes/cap.md`). No text changes: `extract_text` keeps such lines in both versions.
- Text hidden by a clip is kept (`ClippedText::Keep`), as in 0.3.78. By default 0.3.82 leaves it out and says nothing.
- `Unreadable` is a right answer for the split catalog header and "no text layer" for a page tree that counts no pages. The helper test takes `Unreadable` only when the reader itself says it, without a panic.
- The bombs of `rule_14_heap_cap` no longer reach the heap limit, because 0.3.82 stops them at its own decompression limit or lets decoded pages go. Each now expects what really stops it. The heap limit itself is proven by a new file: one page showing a 60 MiB string, which passes every limit of pdf_oxide's.

### The warnings, 0.3.78 to 0.3.82

`pdf_log.rs` tells three kinds of warning apart by module and line. In 0.3.82:

| Mark | 0.3.78 | 0.3.82 |
| --- | --- | --- |
| a character is missing | `font_dict` 4882 | no log record; a structured `ToUnicodeMissing` at the end of the page |
| a character is missing | `unicode_decode` 194 | `unicode_decode` 71 |
| the font has no character map | `font_dict` 1091 | `font_dict` 2620, and a structured `ToUnicodeMissing` |
| a dictionary read as a stream | `object` 291 | `object` 337, and a structured `SpecViolation` |

- New line numbers alone would let a missing character through without its mark. `pdf_warnings.rs` therefore sorts the structured warnings as well; before, only `OperatorCapExceeded` was looked for.
- They follow the log's rule: every one refuses unless it is listed. The list is by category and by the fixed words at an end of the message the file cannot reach (font names come earlier). An unknown ending refuses.
- One warning is listed as no loss: a link whose target cannot be used. The link's text is read.
- The list of structured warnings holds 1000, then one entry saying more were dropped. That entry is not listed, so it refuses. It is not added on every path, so a list of 1000 or more refuses by itself.
- A page's `/Contents` streams that together pass the decompression limit are cut there, and only a structured warning says so. Without this list the page would have been taken as whole.

### Measured on ordinary PDFs

Text of each file from the committed code on 0.3.78 against this code on 0.3.82.

| | 0.3.78, the 51 | 0.3.82, the 51 | 0.3.78, all 219 | 0.3.82, all 219 |
| --- | --- | --- | --- | --- |
| text, unmarked | 42 | 46 | 111 | 118 |
| text, marked | 6 | 2 | 94 | 66 |
| no text layer | 2 | 2 | 5 | 5 |
| refused | 1 | 1 | 9 | 30 |

- The 51 are the set of `docs/crate-notes/log.md`; the 219 add the other PDFs macOS ships.
- 24 files that were read are now refused, none of them among the 51, for two log warnings 0.3.78 did not raise on them: "Object N G has no endobj" (21) and "TrueType cmap extraction failed" (3). Whether these should mark instead is the owner's decision.
- 3 files that were refused are now read.
- The four licences that lost their mark lost no characters: 0.3.78 decoded already decoded UTF-8 text again (Chinese), or probed an encoding dictionary as a stream (Hindi).
- An earlier comparison in this story's scratch notes took 0.3.82 with the old line numbers for 0.3.78 and gave 95 refusals. It was wrong and is not used here.

### The 143 inputs on the final code

No panic. 102 `DocumentNotReadWhole`, 18 `PageNotDecoded`, 18 `Unreadable`, 4 `PageNotReadWhole`, 1 no text layer. Run on this Mac, one sandboxed process each; the ticket asks for a CI runner, which is the `fuzz-nightly` run on this branch.

### Red run

On pdf_oxide 0.3.78, before any change under `crates/*/src`:

`cargo nextest run -p am-e2e --test rule_14_pdf_crash_inputs --no-fail-fast`

```
FAIL [   0.016s] (1/4) am-e2e::rule_14_pdf_crash_inputs the_reader_panics_on_none_of_them
FAIL [   0.377s] (2/4) am-e2e::rule_14_pdf_crash_inputs the_helper_reads_or_refuses_each_and_then_reads_a_good_pdf
FAIL [   0.573s] (3/4) am-e2e::rule_14_pdf_crash_inputs a_folder_with_a_split_header_loads_both_files
FAIL [   0.583s] (4/4) am-e2e::rule_14_pdf_crash_inputs a_folder_with_a_broken_page_tree_loads_the_good_file_and_names_the_bad_one
Summary [   0.584s] 4 tests run: 0 passed, 4 failed, 0 skipped

thread '<unnamed>' (40057355) panicked at pdf_oxide-0.3.78/src/document.rs:25363:24:
start byte index 7 is not a char boundary; it is inside '�' (bytes 5..8 of string)
(ten such panics, one for each PDF; the catalog's is at byte index 2, inside '\u{a0}')

thread 'the_reader_panics_on_none_of_them' (40057354) panicked at crates/am-e2e/tests/trust/rule_14_pdf_crash_inputs.rs:51:5:
a page: the reader panicked
a page's font: the reader panicked
a page's content: the reader panicked
the root of the page tree: the reader panicked
the catalog: the reader panicked
every object, with the catalog not named: the reader panicked
an unused object, when the page tree counts no pages: the reader panicked
an unused object, when the page tree leads to no page: the reader panicked
a form with text: the reader panicked
a form with lines only: the reader panicked

thread 'the_helper_reads_or_refuses_each_and_then_reads_a_good_pdf' (40057353) panicked at crates/am-e2e/tests/trust/rule_14_pdf_crash_inputs.rs:89:5:
a page: refused as unreadable
(and the other nine, the same)

thread 'a_folder_with_a_split_header_loads_both_files' (40057352) panicked at crates/am-e2e/tests/trust/rule_14_pdf_crash_inputs.rs:114:5:
agentic: split.pdf: failed: the file could not be read: it is not a PDF this app can read

thread 'a_folder_with_a_broken_page_tree_loads_the_good_file_and_names_the_bad_one' (40057351) panicked at crates/am-e2e/tests/trust/rule_14_pdf_crash_inputs.rs:137:5:
refused for its page tree, not because the reader panicked: bad.pdf: the file could not be read: it is not a PDF this app can read
```

(The paths of the registry and of the temporary project are cut from the paste, and repeated lines are given in words.)

On pdf_oxide 0.3.82 with the reader code not changed yet, the existing extraction tests: 164 run, 21 failed (20 on a repeat). The ones that show the loss the new mapping has to close:

```
connectors_pdf_warnings a_missing_character_warning_keeps_the_text_and_marks_the_record: left: None, right: "incomplete: some characters couldn't be decoded"
rule_14_page_check a_missing_character_warning_keeps_the_text_and_marks_it: whole Text("ABC"), no mark
rule_14_page_check a_font_without_a_character_map_keeps_the_text_and_marks_it: Err(DocumentNotReadWhole)
rule_14_page_check a_page_past_the_operator_cap_is_refused: PageNotDecoded { page: 1 }, page 2 expected
rule_14_heap_cap: 6 tests, each bomb now stopped by something other than the heap limit
```

Then the new tests, still before the change (`rule_14_long_pdfs`, `rule_14_page_check`, `pdf_log`):

```
Summary [  30.124s] 37 tests run: 24 passed, 13 failed, 1548 skipped
FAIL am-e2e::rule_14_page_check contents_streams_that_together_pass_the_limit_are_refused_naming_the_page
    Ok(Text(UntrustedData { .. content: Text("visible\n\u{c}\nvisible"), row: None }))
FAIL am-e2e::rule_14_page_check clipped_text_is_kept
FAIL am-e2e::rule_14_page_check text_left_out_for_its_size_refuses_the_file
FAIL am-e2e::rule_14_long_pdfs a_problem_late_in_a_long_pdf_names_its_own_page
    Err(PageNotDecoded { page: 1 })
FAIL am-extract pdf_log::tests::only_the_listed_sites_are_marks_and_none_is_formatted
    left: (1, 0, 0)  right: (0, 1, 0)
FAIL am-extract pdf_log::tests::the_dictionary_as_stream_site_marks_and_its_neighbours_refuse
    left: (1, 0, 0, 0)  right: (0, 0, 0, 1)
(and seven of the tests listed above)
```

`text_left_out_for_its_size` was red for the wrong reason: its text was at the reader's limit, not under it, so nothing was left out. The fixture was corrected after the change, so its red run is a mutation instead: with unlisted structured warnings ignored it fails with `Ok(Text(.. "visible" ..))`, and so do the `/Contents` test and two unit tests. The unit tests of `pdf_warnings.rs` were written with the module, not before it. The 60 MiB string test was also written after the change; it checks a limit that this story does not alter.

From review round 1, before the change it asked for:

```
Summary [   0.676s] 2 tests run: 0 passed, 2 failed, 1589 skipped
FAIL am-e2e::rule_14_page_check text_in_a_layer_that_is_off_is_kept
    listed as off: visible
FAIL am-extract pdf_warnings::tests::a_full_list_refuses_whatever_it_holds
    assertion failed: hear(&vec![harmless; 1000]).refuses
```

From review round 2, again before the change:

```
FAIL am-e2e::rule_14_page_check text_shown_while_a_layer_is_off_is_not_lost_without_a_word
    Ok(Text(UntrustedData { .. content: Text("visible"), row: None }))
FAIL am-e2e::rule_14_page_check text_outside_a_forms_box_is_kept
    text outside a form's box: not whole text: Err(DocumentNotReadWhole)
```

## Review Triage Log

### Round 1 (independent reviewer, source only; each claim then run as a PDF on both versions)

- High, fixed: 0.3.82 leaves out text in a layer the file turns off and says nothing; 0.3.78 kept it. Files with layers are now read with nothing excluded.
- High, accepted by the owner (2026-12-28) as a known silent loss: text under a layer membership rule is hidden the same way and no public call we found avoids it. Found while checking the fix above. In the crate note; a check of our own is a later story, due before 11.7.
- High, not new, for the owner: a form whose `/Subtype` is written oddly, or whose font comes only from an `/ExtGState`, is skipped silently by both versions. In the crate note.
- Medium, not confirmed: "an unclosed string hides the rest of the page". Run: 0.3.82 refuses that file, and text after 3000 broken operators is read. The two comments that spoke of an abandoned content stream described 0.3.78 and are corrected.
- Medium, fixed: a refusing warning could be dropped without a note once 1000 are held.
- Low, fixed: a tight time bound in a test; the crash cases now say which files must be read, which showed that the one with no catalog named is refused, not read; a comment about 0.3.78 written as if current.
- Low, for the owner: a "noncharacter" code (`unicode_decode` 79) refuses while its neighbour marks.

### Round 2 (same reviewer, on the fixes)

- High, fixed: round 1's layer fix read every layer as on, which left out text shown because a layer is off. The runs drawn are now read both ways, and the file is refused when one is missing from the reading used. The first form of this fix counted letters; the verify pass found that text in the hidden layer could stand in for the lost text, and a second failing test ("the same letters: Ok(Text(.. "visible\n\n\nwho owns this" ..))") led to comparing runs by text and place.
- Medium, fixed: the crate note's "Still silent" list was too narrow about layer rules and did not name `/ActualText`.
- Low, fixed: text outside a form's box is kept, but its warning refused the file. It is now listed as no loss.
- Low, fixed: the note left out one pass the filtered call skips.
- Low, no change: a file with layers is read more than once. The deadline and the heap limit bound it.

### Verify only (same reviewer)

- The layer fix is closed: the run comparison is sound and leaves nothing on the document that changes the later read.
- Medium, not fixed here, for the owner: a page with over 256 KB of contents loses, without a word, a text block that holds a stray `ET` in a string, a font name or a comment. Run on both versions with hand-built PDFs: both lose it, so the version change did not cause it. In the crate note and the PR.

### After the first CI run (99f9d6c)

macOS CI failed one test of this story, a fault in the test and not in the reader:

```
FAIL [  28.468s] (3106/5336) am-e2e::rule_14_heap_cap pages_sharing_one_stream_give_no_text
thread 'pages_sharing_one_stream_give_no_text' panicked at crates/am-e2e/tests/trust/rule_14_heap_cap.rs:71:5:
shared stream: 28.447737833s
```

It allowed two endings. On the builder's Mac the 2 GiB memory watch counted freed blocks and stopped the file after 2 seconds; the CI Mac did not count that far, read all 40 pages, and passed the test's 25 second bound. With the watch moved out of the way the full read shows here too (11.9 s). Now the watch cannot end these tests, the only right answer is "no text layer", and the file has 12 pages: still 720 MiB together, over the 512 MiB heap limit, so a reader that kept the pages would be refused. The heap limit, the 25 second bound and the source are unchanged. The Linux job of that run died of a full runner disk while building; no test ran.

### Reopened for the owner's answers (2026-12-28)

The owner answered the open questions: the two newly reported warnings and the noncharacter code mark the text instead of refusing the file, and no file that 0.3.78 accepted may be newly refused. The stray `ET` loss and the odd forms are registered by Sofia and are not part of this story. No new mark or wording: `document` 9080 (no `endobj`) uses "part of the file may not have been read", `fonts::font_dict` 1220 (character table of an embedded font) "text may be inaccurate (font has no character map)" and "some characters couldn't be decoded" (the second after the review below), and `fonts::unicode_decode` 79 "some characters couldn't be decoded".

Red run, before the change under `crates/am-extract/src`:

```
FAIL [   0.014s] (1/4) am-extract pdf_log::tests::the_three_warnings_new_in_0_3_82_mark_and_their_neighbours_refuse
  left: (1, 0, 0, 0)
 right: (0, 1, 0, 0)
FAIL [   0.699s] (2/4) am-e2e::rule_14_page_check a_font_whose_character_table_fails_keeps_the_text_and_marks_it
no character table: not kept and marked: Err(DocumentNotReadWhole)
FAIL [   0.699s] (3/4) am-e2e::rule_14_page_check an_object_without_its_end_keeps_the_text_and_marks_it
no endobj: not kept and marked: Err(DocumentNotReadWhole)
Summary [   0.714s] 4 tests run: 1 passed, 3 failed, 1593 skipped
```

The one that passed, a PDF with a noncharacter code, was already marked through a structured warning. No hand-built PDF reaches line 79, so only the unit test proves it, as for line 71.

After it: 167 extraction tests pass. The 219 ordinary PDFs give 118 text, 90 marked, 5 no text layer, 6 refused; the 6 were refused by 0.3.78 too, and the 24 files now marked give every character 0.3.78 gave. The 51 are unchanged. The 143 inputs: no panic; 99 `DocumentNotReadWhole`, 21 `PageNotDecoded`, 18 `Unreadable`, 4 `PageNotReadWhole`, 1 no text layer.

Verify only (same reviewer), on this change:

- Medium, fixed: `font_dict` 1220 can also lose text (a control code shown in such a font reads as nothing, with no other warning), but the mark said only "may be inaccurate". It now sets both marks. Red run, before the fix:

```
FAIL [   0.051s] (1/4) am-extract pdf_log::tests::the_three_warnings_of_story_5_35_mark_and_their_neighbours_refuse
  left: (0, 1, 1, 0)
 right: (0, 2, 1, 0)
FAIL [   0.810s] (4/4) am-e2e::rule_14_page_check a_font_whose_character_table_fails_keeps_the_text_and_marks_it
assertion `left == right` failed: letters
  left: TextMarks { chars_missing: false, no_char_map: true, part_unread: false }
 right: TextMarks { chars_missing: true, no_char_map: true, part_unread: false }
```

- Low, fixed: 1220 is not new in 0.3.82. 0.3.78 had it at line 390, where it refused; a file on which 0.3.78 reached it is now marked. The notes, comments and a test name said otherwise.
- Closed: the line numbers, and `document` 9080 lets no other loss through. A new test keeps that true: an object cut inside its dictionary is still refused.

After it: 168 extraction tests pass. The 219 and the 143 were run again: the same counts, and 3 of the 219 now carry both marks.

Second pass on these fixes: all closed but one. The first cut-object test also lost the page count, so it would have stayed green if the reader began to accept an open dictionary. It now cuts only the closing marks of the page object. It passed as soon as it was written: it guards what 0.3.82 does today and has no red run. Four wording lows fixed.

## Auto Run Result

**Summary:** `pdf_oxide` goes from 0.3.78 to 0.3.82, which fixes the one bug behind all 143 crashes, and `jiff` from 1.0.0 to 1.1.1 with it. The reader's warnings are mapped again, its structured warnings are heard as well, it reads on one thread, and text it would now leave out silently (clipped, or in a layer that is off) is kept or refuses the file.

**Files:**
- `Cargo.toml`, `Cargo.lock`, `fuzz/Cargo.lock`: the approved crates and removals only.
- `crates/am-extract/src`: `pdf.rs`, `pdf_log.rs`, `pdf_warnings.rs` (new), `lib.rs`, and a comment in `parent.rs`.
- Tests: `rule_14_pdf_crash_inputs.rs` and `rule_14_long_pdfs.rs` (new) with `support/wrapped_headers.rs` (new); cases in `rule_14_page_check.rs`; `rule_14_heap_cap.rs`, `rule_14_extract_caps.rs`, `sandbox_extract_parses.rs`, `support/extract.rs` and `am-app`'s `extract_cli.rs` for limits that now stop a file sooner.
- `docs/crate-notes/{pdf_oxide,log,cap,croner}.md` and the fuzzing line of `docs/release-notes/v0.1.0.md`.

**Owner decisions:** the `build.rs` of 0.3.82 is accepted; text under a layer rule that hides it in both readings is accepted as a known silent loss, with a check of our own as a later story due before 11.7. Two warnings 0.3.82 raises on 24 of 219 ordinary files, and the "noncharacter" one, mark instead of refusing. The older silent losses (odd forms, and a stray `ET` on a page with over 256 KB of contents) are registered, the second as a must-close story before 11.7. None is open.

**For others:** Winston has the two Stack rows; Sofia has the register rows and the DR-490 note.

**Verification** (2026-12-28), on the final code: 163 extraction tests passed; clippy and `cargo fmt --check` clean; `cargo deny` clean for the workspace on macOS and the fuzz crate on macOS and Linux; the 143 inputs read without a panic; the 219 ordinary PDFs give the outcomes in the table. The whole suite runs in the commit gate. `fuzz-nightly` on this branch follows the push.

**Residual risks:** the silent losses listed in `docs/crate-notes/pdf_oxide.md`.

## Finishes
- finished 2026-12-28T07:50:52Z, source dd277f6315bc
- finished 2026-12-28T13:39:56Z, source 1446b1bb2c64
