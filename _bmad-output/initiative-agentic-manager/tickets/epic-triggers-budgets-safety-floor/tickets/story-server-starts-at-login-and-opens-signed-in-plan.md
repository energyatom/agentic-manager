---
title: 'Server starts at login and opens signed in'
type: feature
ticket: '14'
created: '2026-12-19'
status: built
baseline_revision: '22d257e'
route: full
route_source: auto
risk: medium
review: ''
review_source: ''
lenses_ran: []
review_loop_iteration: 0
followup_review_recommended: false
context:
  - '{project-root}/AGENTS.md'
warnings:
  - 'hitl = true: the owner runs docs/owner-checks/4-14-login-start.md on their Mac; this build installs nothing on any Mac (no launchctl call, no plist outside test temp folders).'
deferred: []
source_seal: 5e14bdf4f756d2fb659266e8d6a2d29577cf019ec9ceda60c9bba2cff11c96f0
---

# Story 4.14: Server starts at login and opens signed in

Spec: epic 4 `tickets.toml`, entry id 14 (description and verify), arch
AD-13 (launch code, CLI token, `agentic open`: one per 10 s, audited, the
code never returned), AD-30 (dataless files materialise on read), AD-32
(`agentic service install` registers `agentic serve --project <path>
--no-browser` as a per-user LaunchAgent with materialisation on, keeps
every AD-13 rule, fails closed), AD-47 (`agentic service` is an am-app
adapter behind a port, macOS only, a compiling non-macOS branch that says
"not supported on this platform yet").

Branch `story/4-14`; the plan gate maps it to epic 4's slug and this plan's
`ticket: '14'` (no other epic-4 plan has ticket 14).

## What already exists (not rebuilt)

- The run file: `agentic serve` writes `<app data>/serving/<pid>` (the port,
  0600, named by the pid, no secret) and `<pid>.token` (the CLI token,
  0600); `serving_ports` prunes dead pids' records (story 2.2, 3.2).
- Owner-only start (AD-13): `serving::owner_only_at_start` refuses a loose
  app data dir or runtime folder in words on stderr, exit 1
  (`tests/trust/rule_15_permissions.rs`). Under the service, stderr is the
  service log, so the reason is in the log.
- The lock: a second server on a locked project is refused in words.
- Stop everything holds across restarts (story 4.4): `serve` with the flag
  set says so and its loop starts nothing (`rule_11_stop_flag.rs`,
  `stop_hold_cli.rs`). The service runs the same `serve`, so it holds.

## Design (conservative where a choice was open)

D1 `am_app::service` (new module, am-app):
- `plist(&ServiceSpec) -> String`: XML plist, `Label`
  `app.agentic-manager.serve.<project id>`, `ProgramArguments` = [the
  running `agentic`, `serve`, `--project`, <canonical root>,
  `--no-browser`], `RunAtLoad` true, `KeepAlive` = `{Crashed: true}`
  (restarted only after a crash: a fail-closed refusal exits 1 and is not
  restarted), `MaterializeDatalessFiles` true, `ProcessType` `Background`
  is NOT set (default), `StandardInPath` `/dev/null` (serve never reads a
  terminal), `StandardOutPath` and `StandardErrorPath` =
  `<runtime folder>/logs/service.log`, `Umask` 63 (0077). No
  `EnvironmentVariables`, no token, no key. Values XML-escaped.
- `ServiceManager` port: `load(plist, label)`, `unload(label)`,
  `query(label) -> Option<Loaded{pid, last_exit}>`. macOS adapter
  `launchctl bootstrap|bootout|print gui/<uid>/...` (`/bin/launchctl`,
  uid from the home folder's owner); non-macOS adapter answers "not
  supported on this platform yet". `parse_print` reads `pid = N` and
  `last exit code = N` from `launchctl print`.
- `service(args, ServiceContext, out, err)`: `install|uninstall|status
  [--project <folder>]`. Off macOS: "agentic service is not supported on
  this platform yet (login items there are v1.x)", exit 1, nothing
  written. Not an interactive terminal (stdin and stdout): refused in
  words, exit 1, nothing written or loaded (all three subcommands, as the
  ticket's "CLI class, interactive TTY"). Install: the project must have
  a runtime folder on this Mac (`find_runtime`); refused when its plist
  already exists; creates `logs/` 0700 and `service.log` 0600 before
  launchd opens it; writes the plist 0644 (temp file, rename); loads it;
  a failed load removes the plist and says why. Uninstall: unloads when
  loaded, removes the plist; neither present: "not installed; nothing was
  removed", exit 0. Status: one line in words for each state (not
  installed; installed, not loaded; running with pid; loaded, not running
  with the last exit code and the log path; loaded with no plist).

D2 `agentic open [--item <id>]` (am-app `open_cli`): finds the running
servers from the run files (`runtime::running_servers`: live pid, port);
none: "no agentic server is running on this Mac; start one with `agentic
serve --project <folder>`, or install the login service with `agentic
service install --project <folder>`", exit 1; more than one: refused,
naming each pid and port, exit 1 (conservative; question for the owner).
Reads that server's CLI token file and POSTs `/api/v1/open` to
127.0.0.1:<port> over a plain loopback HTTP/1.1 request (std `TcpStream`,
5 s timeouts; not `am-net`: this is the CLI talking to its own server,
which `EgressClient` refuses by design). Prints the server's words; never
a code (the response has none).

D3 `POST /api/v1/open` (am-server `open.rs`, CLI class, the CLI token
only: a session is refused `cli-token-required`): body `{}` or `{"item":
"<uuid>"}` (lowercase canonical UUID text; anything else 400
`item-invalid`); with no project writer `no-project` (it cannot be
audited, so it does nothing); an unknown Inbox item 404 `item-not-found`;
within 10 s of the last accepted open (server clock) 429 `open-too-soon`
with the seconds left in words. Each accepted and each refused open is
audited (`browser.open`, outcome `ok` / `refused`, args `reason`, `item`;
never the code or URL), the accepted one before the launch; an audit that
cannot be written launches nothing. The server issues a fresh launch code
and hands `http://127.0.0.1:<port>/#code=<code>[&item=<id>]` to its
`BrowserLauncher` port; the answer is `{opened: true, words}` with no
code; a launcher failure takes the code back (single use) and says why.
am-app's `SystemBrowser` adapter runs `/usr/bin/open <url>` on macOS and
answers "not supported on this platform yet" elsewhere; `agentic serve`'s
own first open goes through it too.

D4 `web/app.js`: after the launch-code exchange, a well-formed `item` in
the fragment is read and shown ("Opened for Inbox item <id>"), fetched
through `/api/v1/inbox/<id>` with the session's CSRF value; text only.

## Tests (written first)

- `crates/am-e2e/tests/trust/rule_15_open.rs` (RULE-15, AD-13): the CLI
  token opens; the launcher got a URL whose fragment code exchanges once
  for a session and the second exchange is refused; the response body
  holds no 64-hex code; a second open within 10 s is 429 with words and
  launches nothing; after 10 s (FakeClock) it opens again; each open (ok
  and refused) is one `browser.open` audit entry with no code in it; a
  session is refused; a malformed item is 400 and launches nothing; an
  unknown item 404; a known item's URL carries `&item=<id>`; no writer:
  `no-project`, nothing launched; the route is in the table as CLI class,
  state-changing.
- `crates/am-app/tests/service_cli.rs` (fake manager, temp HOME, never
  the real LaunchAgents folder or launchctl): the plist holds the project
  path, `--no-browser`, `RunAtLoad`, `KeepAlive/Crashed`,
  `MaterializeDatalessFiles`, the log path and no secret or env; macOS:
  `plutil -lint` accepts it (on a temp file); install writes it 0644 with
  `service.log` 0600 and loads it; a second install is refused; a failed
  load leaves no plist; not interactive: refused, nothing written;
  uninstall unloads and removes it; status says each state in words;
  off macOS: not supported. The binary, with a temp HOME and piped stdin:
  `agentic service install` refused, nothing written; `agentic open`
  with no server says how to start one.
- `parse_print` on a recorded `launchctl print` text (unit, in the test).

## Red run

2026-12-19, at 22d257e with only the two test files and the am-e2e target
added (`CARGO_TARGET_DIR=~/cargo-target/s414 cargo nextest run -p am-e2e
--test rule_15_open`, then `-p am-app --test service_cli`):

```text
error[E0432]: unresolved import `am_server::BrowserLauncher`
  --> crates/am-e2e/tests/trust/rule_15_open.rs:41:15
   |
41 |     AppState, BrowserLauncher, FixtureRoute, RouteClass, bind, route_table, router_with_fixture,
error: could not compile `am-e2e` (test "rule_15_open") due to 1 previous error

error[E0432]: unresolved import `am_app::service`
  --> crates/am-app/tests/service_cli.rs:36:13
   |
36 | use am_app::service::{Loaded, ServiceContext, ServiceManager, ServiceSpec, label, parse_print, plist};
error[E0433]: cannot find `service` in `am_app`
   --> crates/am-app/tests/service_cli.rs:173:28
    |
173 |         let code = am_app::service::service(&args, self.ctx(interactive), &mut out, &mut err);
error: could not compile `am-app` (test "service_cli") due to 2 previous errors
```

What each first-run group would have failed on had its API existed
(review round 1, L6; the first run stopped at compile):

- rule_15_open, route and code tests: no `POST /api/v1/open` in the route
  table (404 `not-found` for every open), so each status assertion fails.
- rule_15_open, `agentic open` command test: no `open_cli::open`.
- service_cli, plist and plutil tests: no plist to read.
- service_cli, install/uninstall/status: no plist written, no load call.
- service_cli, binary tests: `agentic service` and `agentic open` fell to
  the usage line, exit 2, not the asserted exit 1 and words.

## Round 1 fixes (PR #224 review, head af5e94e)

- M1: `serve` writes no pairing code when stdout is a regular file (the
  LaunchAgent's `service.log`, or `> file`): it says to sign in with
  `agentic open` instead. Not the reviewer's `stdin_reads_the_owner()`
  predicate: story 3.2's and 3.19's tests pin a start code with stdin not a
  terminal on a pipe (`serve_project.rs` P2 (a), (b), P3;
  `serve_job_control.rs`'s pipe test and row 6, `< /dev/null &`), so the
  narrower rule keeps them and still keeps the code out of every log file.
- M2, L3, L8: the owner check re-exports its names after the log-out,
  guards every `launchctl` line, undoes the branch and the chmod, and adds
  the held-project start (AD-16) as a step.
- L4: `gui_domain`: the uid is the process's (`/usr/bin/id -u`) and must
  own HOME, else refused.
- L5: the CLI token file must hold only hex digits; the answer is read
  only with a Content-Length its body matches (no chunked).

## Red run, round 1

2026-12-19, at af5e94e with only the new tests added
(`cargo nextest run -p am-app --test service_cli -E
'test(serve_writes_no_pairing_code_into_a_log_file)'`, `-p am-e2e --test
rule_15_open -E 'test(a_token_file_with_control_characters_is_refused)'`,
`-p am-app --test service_round1`):

```text
        FAIL [   1.922s] (1/1) am-app::service_cli serve_writes_no_pairing_code_into_a_log_file
    thread 'serve_writes_no_pairing_code_into_a_log_file' (1693198) panicked at crates/am-app/tests/service_cli.rs:553:5:
    a pairing code was written into the log:

        FAIL [   0.298s] (1/1) am-e2e::rule_15_open a_token_file_with_control_characters_is_refused
    thread 'a_token_file_with_control_characters_is_refused' (1693662) panicked at crates/am-e2e/tests/trust/rule_15_open.rs:359:5:
    assertion `left == right` failed:
      left: 0
     right: 1

error[E0432]: unresolved import `am_app::service::gui_domain`
  --> crates/am-app/tests/service_round1.rs:14:9
error[E0432]: unresolved import `am_app::open_cli::parse_answer`
  --> crates/am-app/tests/service_round1.rs:26:9
```

The token test's `left: 0` is the finding itself: a token file holding a
line break and a second header was sent as is, and the server opened.
The L4/L5 functions did not exist, so their file (`service_round1.rs`,
kept apart so the other two could compile) stops at compile.

## Green run

`cargo nextest run -p am-server -p am-app -p xtask`: 1151 passed, 3
skipped; `-p am-e2e -E 'binary(/^rule_15/) | binary(route_table)'`: 120
passed (rule_15_open: 8). fmt, clippy `-D warnings` and the xtask repo
checks clean. Built beyond the first design: `check-deps` required the
route file (it looks an Inbox item up) in `REDACTION_CHECK_SITES` and an
answer through `redacted::json`; `fixed-hosts` refused the plist DOCTYPE's
host, so the plist has no DOCTYPE (`plutil -lint` accepts it); the two
CLI modules write to the writers `agentic` hands them through the
redaction layer, as `Redacting` is named only at its listed sites.

Round 1 green: `-p am-app -p am-server` 894 run, all passed once the M1
test's check was narrowed to the code line itself (`agentic: pairing
code `; the new "no pairing code is written to a file" line matched the
first, looser words); `serve_project` and `serve_job_control` (story 3.2,
3.19) pass unchanged; `-p am-e2e` `rule_15*` 121 passed.

## Verification

`just check` in the commit gate; the owner's hands-on check in
`docs/owner-checks/4-14-login-start.md`.

## Finishes

- finished 2026-12-18T20:45:15Z, source 91e2803f6ca4
- finished 2026-12-18T21:32:48Z, source 5e14bdf4f756
