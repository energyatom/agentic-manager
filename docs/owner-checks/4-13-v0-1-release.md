# Owner check, story 4.13: release v0.1.0

Only you tag. Run these in order, in Terminal, in the main checkout, one command at a time.

**Nothing merges to main from the moment you start step 3 until you have done step 6.** A merge moves HEAD, and the record of your golden-local run is then of an older commit, so step 4 refuses it.

You need: Ollama running with `qwen3.5:9b`, and the Mac awake. Close register row DR-168 (in a pull request) before you start, or step 4 refuses it.

## 1. Be on main

```bash
git switch main
```

## 2. At the newest commit

```bash
git pull --ff-only
```

## 3. The golden run on the real model

```bash
AGENTIC_GOLDEN_MODEL=qwen3.5:9b AGENTIC_GOLDEN_RAW_STREAM=1 just golden-local
```

Answer its gate in the same Terminal, without ending it: an answer given later with `agentic gate` leaves no pass. Near its end it prints a line `record (pass)` with the record's path; `record (fail)` comes with the reason, and the run is then to be made again. Lines after it name the Drafts still open, which is fine. The latest run of a commit counts, so a later run that fails replaces a pass.

**Before you tag, look at any saved raw stream** (DR-234). golden-local prints the path of each one, `raw stream saved (untrusted, owner-only)`. If thinking text leaked into an answer, stop: that is a fix story before the tag. If not, or if no raw stream was saved, it is accepted as a known limit.

## 4. The release gate

```bash
just release-check
```

It takes as long as two full test runs. It prints HEAD's sha and the record's sha on one line, and at the end the next command and every failure. A line `warning: not in the commit` names a file that is on your Mac but would not be in the tag. It compares with `origin/main` as step 2 left it. Go on only when it says the commit may be tagged.

## 5. Tag

```bash
git tag -a v0.1.0 -m "Agentic Manager v0.1.0"
```

## 6. Push the tag

```bash
git push origin v0.1.0
```

Merges to main may start again now. After the tag you start shadow-running your own departments beside Paperclip.

## Result: passed, 2026-12-27

Reported by the owner, who ran every step. The model, sha, result and repairs were also read from the golden-local record.

- **Tag:** v0.1.0, annotated, on `2e2d07dbfe7a674eb124910a4e47010bf07497f6`, pushed.
- **golden-local (step 3):** pass, on `qwen3.5:9b`, with the raw-stream option on. Run `01a2b72b-fc6f-7109-a667-b074505c7ea8`, tracked files clean, no repair on any step. The record is `~/Library/Application Support/agentic-manager/golden-local/2e2d07dbfe7a674eb124910a4e47010bf07497f6.json`.
- **Report review:** it escalated to the owner after 3 AI returns, past `max_returns` 2, and the owner approved it. This is the designed behaviour (DR-486).
- **Owner's gate:** approved.
- **Drafts:** three Draft items were left open in the scratch project, which step 3 expects.
- **Raw stream:** no files saved, so DR-234 is accepted as a known limit for v0.1 and carried to 11.8.
- **release-check (step 4):** "2e2d07d may be tagged", all suites green.

Merging to main has resumed.
