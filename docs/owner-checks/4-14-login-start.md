# Owner check, story 4.14: the server starts at login and opens signed in

What this checks on your Mac (the ticket's owner step): `agentic service
install` registers `agentic serve --project <folder> --no-browser` as a
LaunchAgent; after you log out and back in the server is running; `agentic
open` opens your default browser signed in; a second `agentic open` within
10 s is refused; the service log names why when it cannot start; and the
plist turns on dataless-file materialisation, so a cloud-only file in a
linked folder downloads when it is read.

Each step is one command (or one action). Run them in order in Terminal.
Paste what each one prints into the PR as your record. Every step that
writes something has an undo at the end of this page ("Undo everything").

You need: the branch built, a project folder that has been opened once with
`agentic serve`, and about 15 minutes, including one log-out.

## 0. Set two names for this session

Check out the PR branch in a separate folder, so your main checkout (and
any worktree already on this branch) is left as it is:

```bash
cd ~/Developer/agentic-manager && git fetch origin && git worktree add --detach ~/am-4-14 origin/story/4-14
```

Expected: `HEAD is now at <sha> ...`.

Build the binary from it:

```bash
cd ~/am-4-14 && export CARGO_TARGET_DIR=~/cargo-target/owner-4-14 && cargo build --release -p am-app --bin agentic --bin agentic-extract
```

Expected: `Finished release profile`.

Copy the binary to a fixed place, so the LaunchAgent does not point into a
build folder:

```bash
mkdir -p ~/bin && cp ~/cargo-target/owner-4-14/release/agentic ~/cargo-target/owner-4-14/release/agentic-extract ~/bin/
```

Set the project folder you want served (change the path to yours). Keep it
directly under your home folder: macOS blocks Terminal from `~/Documents`,
`~/Desktop` and `~/Downloads` unless you have granted it access.

```bash
export AM_PROJECT="$HOME/am-4-14-project"
```

```bash
export PATH="$HOME/bin:$PATH" && which agentic
```

Expected: `/Users/<you>/bin/agentic`.

## 1. Open the project once (so it has a runtime folder)

```bash
agentic serve --project "$AM_PROJECT" --no-browser < /dev/null
```

Expected: `agentic: serving on http://127.0.0.1:<port>`. Press Ctrl-C to
stop it. (Skip this step if you have opened this project with `agentic
serve` before.)

## 2. Status before install

```bash
agentic service status --project "$AM_PROJECT"
```

Expected: one line saying the service is not installed for the project.

## 3. Piped input is refused

```bash
echo | agentic service install --project "$AM_PROJECT"; echo "exit $?"
```

Expected: a line saying it runs only on an interactive terminal, nothing
installed, then `exit 1`.

```bash
ls ~/Library/LaunchAgents | grep agentic-manager || echo "none"
```

Expected: `none`.

## 4. Install

```bash
agentic service install --project "$AM_PROJECT"
```

Expected: lines naming the label `app.agentic-manager.serve.<project id>`,
the plist path, the log path, and "open the app with `agentic open`".

Keep the label for the next steps:

```bash
export AM_LABEL="app.agentic-manager.serve.$(awk '/^project_id:/ {print $2}' "$AM_PROJECT/company.yaml" | tr -d "'\"")" && echo "$AM_LABEL" && ls ~/Library/LaunchAgents/"$AM_LABEL".plist
```

Expected: `app.agentic-manager.serve.<project id>`, then that plist's path
(it is read from this project's `company.yaml`, so other installed
projects do not matter). If `ls` says "No such file", stop and record it.

## 5. The plist is valid, 0644, and holds no secret

```bash
plutil -lint ~/Library/LaunchAgents/"$AM_LABEL".plist
```

Expected: `.../app.agentic-manager.serve.<id>.plist: OK`.

```bash
stat -f '%Lp %Su' ~/Library/LaunchAgents/"$AM_LABEL".plist
```

Expected: `644 <your user name>`.

```bash
plutil -p ~/Library/LaunchAgents/"$AM_LABEL".plist
```

Expected: `ProgramArguments` is `<path to agentic>`, `serve`, `--project`,
your project folder, `--no-browser`; `RunAtLoad => true`; `KeepAlive =>
{ "Crashed" => true }`; `MaterializeDatalessFiles => true`; `Umask => 63`;
`StandardInPath => "/dev/null"`; `StandardOutPath` and `StandardErrorPath`
end in `/logs/service.log`. No token, key or `EnvironmentVariables`.

## 6. launchd has it loaded and running

```bash
: "${AM_LABEL:?set AM_LABEL first (step 4)}" && launchctl print gui/$(id -u)/"$AM_LABEL" | grep -E 'state|pid|last exit|materialize'
```

Expected: `state = running` and a `pid = <n>` line. (Every `launchctl`
line on this page starts with `: "${AM_LABEL:?...}"`, which stops with an
error instead of running when `AM_LABEL` is empty.)

```bash
agentic service status --project "$AM_PROJECT"
```

Expected: installed and running, with the same pid.

## 7. The run file and the log are owner-only

```bash
ls -l "$HOME/Library/Application Support/agentic-manager/serving/"
```

Expected: a file named by the server's pid (its port) and `<pid>.token`,
both `-rw-------`.

```bash
SVC_LOG="$(plutil -extract StandardErrorPath raw ~/Library/LaunchAgents/"$AM_LABEL".plist)" && stat -f '%Lp' "$SVC_LOG" && tail -5 "$SVC_LOG"
```

Expected: `600`, then the server's start lines (`serving on
http://127.0.0.1:<port>`, the CLI token's place, and "no pairing code is
written to a file; sign in with `agentic open`"). If the mode is not
`600`, record it: the next start will refuse (fail closed), which is a
finding for the PR.

```bash
grep -c 'agentic: pairing code ' "$SVC_LOG"
```

Expected: `0` (a code line starts `agentic: pairing code `; the log's
"no pairing code is written to a file" line does not match).

## 8. `agentic open` lands signed in

```bash
agentic open; echo "exit $?"
```

Expected: your default browser opens `http://127.0.0.1:<port>/` and the
page says "Connected to the local server."; the terminal prints one line
saying the browser was asked to open, with no code in it, then `exit 0`.

## 9. A second open within 10 s is refused

```bash
agentic open; echo "exit $?"
```

Run it within 10 s of step 8. Expected: a line saying it was opened less
than 10 s ago and to wait, then `exit 1`; no new browser tab.

## 10. Log out and back in

UI action: Apple menu > Log Out, then log back in. Do not start anything.

## 11. After login, the server is running

Open a new Terminal window. The names set before the log-out are gone, so
set all four again (change the project path to yours, as in step 0):

```bash
export PATH="$HOME/bin:$PATH" AM_PROJECT="$HOME/am-4-14-project"
```

```bash
export AM_LABEL="app.agentic-manager.serve.$(awk '/^project_id:/ {print $2}' "$AM_PROJECT/company.yaml" | tr -d "'\"")" && echo "$AM_LABEL"
```

```bash
export SVC_LOG="$(plutil -extract StandardErrorPath raw ~/Library/LaunchAgents/"$AM_LABEL".plist)" && echo "$SVC_LOG"
```

Expected: the label, then a path ending in `/logs/service.log`.

```bash
agentic service status --project "$AM_PROJECT"
```

Expected: installed and running, with a new pid.

```bash
agentic open; echo "exit $?"
```

Expected: the browser opens signed in, `exit 0`.

## 11b. A held project at a login start (AD-16)

```bash
grep -i 'held' "$SVC_LOG" | tail -3
```

Expected: nothing, if this project's config was confirmed on this Mac.
If the line says `held: nothing starts on its own or by hand: this project
has not been confirmed on this Mac yet` (or names a widening config change
waiting for its two-step confirmation), the service is running but starts
no run and fires no schedule until you confirm it in the app (the Reload
in the Inbox). Record which line you saw: a login start must hold like
this, never confirm anything by itself.

## 12. Stop everything still holds under the service

```bash
agentic stop --project "$AM_PROJECT"
```

Expected: "Stopped ... nothing starts on its own until `agentic stop
--release`".

```bash
: "${AM_LABEL:?set AM_LABEL first (step 11)}" && launchctl kickstart -k gui/$(id -u)/"$AM_LABEL" && sleep 10 && grep -n -i 'everything is stopped' "$SVC_LOG" | tail -1
```

Expected: one line, numbered near the end of the log, in which the
restarted service says everything is stopped and it starts nothing on its
own. (The whole log is searched, so a long start does not hide the line;
if nothing prints, wait a few seconds and run the `grep` part again.)

```bash
: "${AM_LABEL:?set AM_LABEL first (step 11)}" && launchctl bootout gui/$(id -u)/"$AM_LABEL" && agentic stop --release --project "$AM_PROJECT"
```

Expected: you are asked to type `release`; type it. Then load the service
again:

```bash
: "${AM_LABEL:?set AM_LABEL first (step 11)}" && launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/"$AM_LABEL".plist && agentic service status --project "$AM_PROJECT"
```

Expected: running.

## 13. A loose app data folder: the service exits with the reason in its log

```bash
: "${AM_LABEL:?set AM_LABEL first (step 11)}" && chmod 755 "$HOME/Library/Application Support/agentic-manager" && launchctl kickstart -k gui/$(id -u)/"$AM_LABEL" && sleep 3 && tail -3 "$SVC_LOG"
```

Expected: `agentic serve did not start: ... can be read or entered by other
users (mode 755); run chmod 700 ...`.

```bash
agentic service status --project "$AM_PROJECT"
```

Expected: loaded but not running, last exit code 1 (launchd does not
restart it: only a crash restarts it).

```bash
: "${AM_LABEL:?set AM_LABEL first (step 11)}" && chmod 700 "$HOME/Library/Application Support/agentic-manager" && launchctl kickstart gui/$(id -u)/"$AM_LABEL" && sleep 3 && agentic service status --project "$AM_PROJECT"
```

Expected: running again.

## 14. A cloud-only file downloads when the service reads it (optional, needs a File Provider folder)

UI action: in Finder, pick a small file in iCloud Drive or OneDrive inside a
folder linked to a seat of this project; right-click > Remove Download, so
it shows the cloud icon.

```bash
ls -lO "<path to that file>"
```

Expected: the flags column shows `dataless`.

UI action: run a workflow step that reads that file from the app (opened
with `agentic open`), so the service's own process reads it. (A terminal
`agentic run` would test your Terminal's process, not the service's.)

```bash
ls -lO "<path to that file>"
```

Expected: `dataless` is gone (the file downloaded), and the step's output
used the file. If it refused with "is in <provider> and not on this Mac",
record that: the plist key did not take effect.

## 15. Undo everything

```bash
agentic service uninstall --project "$AM_PROJECT"
```

Expected: it says the service was unloaded and its plist removed.

If that command fails, do the same by hand:

```bash
: "${AM_LABEL:?set AM_LABEL first (step 11)}" && { launchctl bootout gui/$(id -u)/"$AM_LABEL"; rm -f ~/Library/LaunchAgents/"$AM_LABEL".plist; }
```

Check nothing is left:

```bash
: "${AM_LABEL:?set AM_LABEL first (step 11)}" && { ls ~/Library/LaunchAgents | grep agentic-manager || echo "none"; launchctl print gui/$(id -u)/"$AM_LABEL" 2>&1 | head -1; }
```

Expected: `none`, then `Bad request.` (what `launchctl print` says for a
removed service on current macOS; older versions say `Could not find
service ...`; either means it is gone).

Make sure the app data folder is owner-only again (step 13 loosened it):

```bash
chmod 700 "$HOME/Library/Application Support/agentic-manager" && stat -f '%Lp' "$HOME/Library/Application Support/agentic-manager"
```

Expected: `700`.

If you stopped partway through step 12 (after `agentic stop`, before the
release), the project is still stopped. Release it:

```bash
agentic stop --release --project "$AM_PROJECT"
```

Expected: you are asked to type `release`; type it. (Skip this if step 12
finished.)

Remove the check-out folder from step 0 (your main checkout is untouched):

```bash
cd ~/Developer/agentic-manager && git worktree remove ~/am-4-14
```

Expected: no output; `git worktree list` no longer shows `~/am-4-14`.

Remove the copied binaries and the build folder if you no longer want them:

```bash
rm -f ~/bin/agentic ~/bin/agentic-extract && rm -rf ~/cargo-target/owner-4-14
```

The service log stays in the project's runtime folder
(`<runtime folder>/logs/service.log`) with the other logs; delete it with
`rm "$SVC_LOG"` if you want it gone.

## Result: passed, around 2026-12-20

Reported by the owner on 2026-12-29 and relayed by the manager; the day is
the owner's estimate.

- **After logging out and back in (steps 10 and 11):** the service was running
  again with a new pid (8705).
- **Held (step 11b):** the project was held, so the login start confirmed
  nothing by itself.
- **`agentic open` (steps 8 and 11):** the browser opened signed in.
- **Second open within 10 s (step 9):** refused.
- **The plist (step 5):** no secrets in it.
- **Uninstall (step 15):** clean.

The report does not mention steps 12 (Stop everything under the service), 13
(a loose app data folder) and 14 (a cloud-only file, optional), so nothing is
recorded for them here.
