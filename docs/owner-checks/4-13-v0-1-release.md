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
