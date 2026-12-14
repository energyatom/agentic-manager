# Plan: DR-350 and DR-351 (one small PR, before 4.7 merges)

Branch `story/4-6-extract-fixes`, crate `am-extract` (plus its trust tests in
`am-e2e` and one `am-app` test). Owner, 2026-12-14 (docs/owner-answers-2026-12-14.md):
"split warnings into truncation/resource (refuse, as built) and missing-character
(keep the text, mark the extract "incomplete: some characters couldn't be
decoded")" and "Kill the child's process group before reaping, not after.
Must-close before 4.7 merges." No new dependency, no version change, no AD change.

## Owner answers during the build (2026-12-14)

The draft plan had two open questions; the owner answered both before the PR:
1. A Type0 font with no ToUnicode (`fonts::font_dict` 1091): keep the text, do
   not refuse; mark the extract "incomplete: text may be inaccurate (font has no
   character map)". Its own mark, distinct from missing characters; both can apply.
2. An invalid code replaced by "?" (`fonts::unicode_decode` 194): keep the text,
   mark "incomplete: some characters couldn't be decoded".

## (a) DR-350: kill the group before reaping

- `parent.rs`: one reaper, `stop_and_reap`: group SIGKILL (`/bin/kill -KILL --
  -<pgid>`), then SIGKILL to the child by pid (it may have left the group; it is
  not reaped, so the pid is still its own), then `wait`. After spawn, `wait`
  appears only there. Used after stdout EOF on the success path (no group kill
  there before), and by `kill_all` (time and memory limits). The failure path's
  post-wait `kill_all` (the DR) is gone. `isolation_probe` reaps the same way and
  now also kills the group on its time limit and on a bad answer.
- Correction to the draft: `kill_all` kept `child.kill()` after the group kill in
  the draft; the reaper's own pid kill makes it one path.

## (b) DR-351: split the reader's warnings

- `pdf_log.rs`: three counts, `refusing`, `chars_missing`, `no_char_map`, sorted
  by static metadata only (level Warn, `module_path_static`, `line`, target equal
  to the module path); never `args()`. Sites: `CHARS_MISSING_SITES` =
  font_dict 4882, unicode_decode 194; `NO_CHAR_MAP_SITE` = font_dict 1091. Any
  other record refuses.
- `pdf.rs`: opening, per-page decode and text-pass checks compare `refusing()`;
  the marks are read across the whole parse. Marks with text and no empty page
  give `PartialText` with an empty `without_text`.
- `lib.rs`: `TextMarks { chars_missing, no_char_map }` on `Output::PartialText`
  and `NoTextLayer`; `child::VERSION` 2.
- `parent.rs`: `check_answer` accepts `PartialText` with a mark or a page;
  `Extraction` carries `marks`; `notice()` gives the owner's words first, then the
  pages sentence, joined by "; "; `Display` names the marks.
- Correction to the draft: no linked-folder read path shows `notice()` yet (4.7
  wires the extractor); the notice is ready for it.

## Tests first

Red run (2026-12-14, before any src change, worktree build dir):
- `rule_14_extract_caps`: `a_process_the_child_started_is_gone_after_a_successful_parse`
  FAIL (background process still running); `a_child_that_closes_its_output_and_runs_on_is_refused`
  FAIL (20 s, `TimedOut`); `..._after_a_failed_exit` PASS (kept as the regression).
- `extract_cli`: `parses_still_succeed_with_the_group_killed_before_the_reap`
  PASS (a guard for the kill-during-exit race; 50 parses through the real binary).
- `rule_14_page_check` (mark tests, wire test, existing tests matching `marks`)
  and `am-extract` lib (`pdf_log` site test): do not compile (`TextMarks`,
  `marks`, `refusing` missing).

Green: am-extract 9, rule_14 and sandbox extract tests 85 (incl. the six new),
am-app extract/sandbox 13.

## Measured: the 51 ordinary PDFs of PR 173

Same corpus (docs/crate-notes/log.md), the printed PDF regenerated with
`cupsfilter`. 49 read: 42 text, 2 no text layer, 5 kept and marked (Chinese x3
"some characters couldn't be decoded"; Japanese and Korean "text may be
inaccurate (font has no character map)"). 2 refused: Hindi licence and ENERGY
STAR guide, both `pdf_oxide::object` 291 "Dictionary used where Stream
expected" (the guide also `document` 3679, a corrupt object). Answer 1 affects 2
of 51 (Japanese, Korean), each refused if it had stayed a refusal. PR 173's
note that the Hindi licence was a missing-character refusal was wrong.

## Review

Round 1 (one Opus reviewer, read-only, 2026-12-14): no critical, high or
medium. Five low:
1. Fixed: the docs said a moved line turns the trust tests red; no test PDF
   reaches unicode_decode 194, so the docs now say only 4882 and 1091 do.
2. Fixed: `Display` read "0 of N pages with no text read" for a marked extract
   with every page read; the page part is now left out when no page is missing.
   (A `NoTextLayer` notice keeps its marks before the pages sentence.)
3. Open, not changed (before this change too): `wait` after SIGKILL has no time
   bound; a process stuck uninterruptibly would hang the parse.
4. Open, not changed (before this change too, fails safe): the memory watch can
   still win the race while a good child is being reaped, refusing a good parse.
5. Open, not changed (before this change too): if `/bin/kill` cannot start, the
   group kill is skipped silently (the child itself is still killed by pid).
No medium or higher, so no round 2. The gate's first run failed on the
denylist (a test font resource named like a sample flow id); renamed.
