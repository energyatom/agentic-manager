# Owner check, story 4.27: redaction, network words and the refusal log

What this checks on your Mac (the ticket is `hitl`): the new trust tests
pass on your machine (PGP private-key blocks; a registered value's case
variants, percent-encoded and double-escaped JSON forms; TLS and DNS
failure words that do not name the host); and, on a real `agentic serve`,
a burst of 50 requests refused on their Host header writes exactly 10 log
lines in that minute, while every request is still refused. Then you answer
the eight questions in the PR.

Each step is one command (or one action). Run them in order in Terminal.
Paste what each one prints into the PR as your record. Nothing here
installs, registers or loads anything, touches your keychain, or reaches
the network; every request goes to 127.0.0.1. The check builds in its own
detached worktree, `~/Developer/owner-4-27`; your main checkout stays on
`main`, and "Undo everything" at the end removes that worktree and its
build folder.

The reference-transaction hook (PR 207) lets `git worktree add --detach`
run in your main checkout: the owner's check of 2026-12-20 confirmed it.
If step 0's worktree command is ever refused, stop there and paste what it
printed into the PR.

You need: about 15 minutes, and a project folder that has been opened once
with `agentic serve` (the same one as the 4.14 check is fine).

## 0. Get the branch and build

The branch is checked out in the builder's worktree, so `git switch` would
fail; the check uses its own detached worktree beside your checkout, and
your main checkout stays on `main` throughout.

```bash
cd ~/Developer/agentic-manager && git fetch origin
```

```bash
test -e ~/Developer/owner-4-27 && echo "exists: remove it first (Undo)" || git worktree add --detach ~/Developer/owner-4-27 origin/story/4-27
```

Expected: `Preparing worktree (detached HEAD …)` and `HEAD is now at …`.

```bash
cd ~/Developer/owner-4-27 && git log --oneline -1
```

Expected: the PR's head commit (`Story 4.27: …`).

```bash
export CARGO_TARGET_DIR=~/cargo-target/owner-4-27
```

```bash
cargo build --release -p am-app --bin agentic --bin agentic-extract
```

Expected: `Finished release profile`. This builds both binaries, as the 4.14 check does: with `agentic` alone, `agentic serve` in step 3 says `agentic-extract` is missing (harmless for this check, but noise).

## 1. The new trust tests

```bash
cargo nextest run -p am-e2e --test rule_12_redaction_forms --test rule_09_failure_words --test rule_15_refusal_log
```

Expected: `11 tests run: 11 passed`.

## 2. The rule_12 suite stays green

```bash
cargo nextest run -p am-e2e -E 'binary(/rule_12/)'
```

Expected: `... tests run: ... passed, 0 failed` (no `FAIL` line).

## 3. Start the server (Terminal tab 1)

Set your project folder (change the path to yours):

```bash
export AM_PROJECT="$HOME/Documents/agentic-projects/my-project"
```

```bash
~/cargo-target/owner-4-27/release/agentic serve --project "$AM_PROJECT" --no-browser < /dev/null
```

Expected: `agentic: serving on http://127.0.0.1:<port>`. Note the port.
Leave this tab running.

## 4. Send 50 requests with a foreign Host (Terminal tab 2)

Open a second tab (Cmd-T). Exports do not carry over, so set them again:

```bash
export AM_PROJECT="$HOME/Documents/agentic-projects/my-project"
```

```bash
export AM_PORT=<the port from step 3>
```

Find the project's runtime log and count its refusal lines before the
burst:

```bash
export AM_ID="$(grep -m1 '^project_id:' "$AM_PROJECT/company.yaml" | awk '{print $2}' | tr -d "\"'")" && echo "$AM_ID"
```

Expected: one id (a UUID).

```bash
export AM_LOG="$HOME/Library/Application Support/agentic-manager-projects/$AM_ID/logs/agentic.log" && test -f "$AM_LOG" && echo "log found"
```

Expected: `log found`.

```bash
export AM_BEFORE="$(grep -c 'refused before authentication' "$AM_LOG")"; echo "$AM_BEFORE"
```

Expected: a number (0 if no request was refused before).

Each request below names `evil.example` as its Host, so the guard refuses
it before anything else (403 `host-not-allowed`); the route is never
reached and nothing is stopped or changed:

```bash
for i in $(seq 1 50); do curl -s -o /dev/null -w '%{http_code}\n' -X POST -H "Host: evil.example:$AM_PORT" "http://127.0.0.1:$AM_PORT/api/v1/stop"; done | sort | uniq -c
```

Expected: exactly one line, `  50 403`.

## 5. Count the log lines

```bash
echo $(( $(grep -c 'refused before authentication' "$AM_LOG") - AM_BEFORE ))
```

Expected: exactly `10` (the burst's first 10 refusals; the other 40 are
not logged), on a server started fresh in step 3. Run it before step 6.

## 6. After a minute, the summary line

Wait 61 seconds, then send one more:

```bash
sleep 61 && curl -s -o /dev/null -w '%{http_code}\n' -X POST -H "Host: evil.example:$AM_PORT" "http://127.0.0.1:$AM_PORT/api/v1/stop"
```

Expected: `403`.

```bash
grep 'not logged' "$AM_LOG" | tail -1
```

Expected: one JSON line whose message reads `40 more requests were refused
before authentication and not logged` (50 sent, 10 logged).

## 7. Stop the server

In tab 1, press Ctrl-C.

Expected: the server stops and the prompt comes back.

## 8. Answer the questions in the PR

Eight questions: DR-212 (the stream redactor's 16 KiB tail), DR-076 (the
fixed-hosts scan), the refusal-log bound, DR-212's PEM size case, and the
known limits L7, L4, L6 and L9. Each has a recommendation in the PR body;
reply "accept" or your choice for each.

## Undo everything

Nothing was installed. The log lines stay in your project's log (rotated
as usual). Your main checkout never left `main`. To remove the check's
worktree and its build folder:

```bash
cd ~/Developer/agentic-manager && git worktree remove ~/Developer/owner-4-27 && git worktree prune
```

Expected: no output. (If it says the worktree has changes, run `git -C
~/Developer/owner-4-27 status` first: the check writes nothing there.)

```bash
git -C ~/Developer/agentic-manager branch --show-current
```

Expected: `main`.

```bash
test -d ~/cargo-target/owner-4-27 && rm -rf ~/cargo-target/owner-4-27; ls ~/cargo-target | grep owner-4-27 || echo "removed"
```

Expected: `removed`.

Run this in tab 2, then the same line in tab 1 (tab 1 still holds
`CARGO_TARGET_DIR` and `AM_PROJECT`); closing both tabs does the same:

```bash
unset CARGO_TARGET_DIR AM_PROJECT AM_PORT AM_ID AM_LOG AM_BEFORE
```
