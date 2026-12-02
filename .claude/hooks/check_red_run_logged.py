# Claude Code PreToolUse hook (owner, 2026-12-03, after the 3.16 process
# slip): blocks a file-tool edit under `crates/*/src/`, `xtask/src/` or
# `web/src/` on a `story/<epic>-<story>` branch until that story's plan has a
# red-run log section (a heading whose text contains "red run"). Run by
# check-red-run-logged.sh with `python3 -I`; payload (JSON) on stdin; exit 2
# blocks and shows stderr to the agent, exit 0 allows.
#
# Scope: the Edit, Write, MultiEdit and NotebookEdit tools. A shell command
# that writes into src/ is not judged here; the tests-first rule still binds
# it.
import glob
import json
import os
import re
import subprocess
import sys


def block(reason):
    sys.stderr.write("Blocked: " + reason + "\n")
    sys.exit(2)


try:
    payload = json.loads(sys.stdin.read())
except Exception:
    block("the hook payload is not readable JSON, so this edit cannot be checked against the plan's red-run log.")
if not isinstance(payload, dict):
    block("the hook payload is not a JSON object, so this edit cannot be checked against the plan's red-run log.")

tool_input = payload.get("tool_input")
if not isinstance(tool_input, dict):
    sys.exit(0)
path = tool_input.get("file_path") or tool_input.get("notebook_path")
if not isinstance(path, str) or not path:
    sys.exit(0)

cwd = payload.get("cwd")
if not isinstance(cwd, str) or not cwd:
    cwd = os.environ.get("CLAUDE_PROJECT_DIR") or os.getcwd()
path = os.path.realpath(os.path.join(cwd, path))

# The checkout that holds the file (a linked worktree answers for itself).
probe = os.path.dirname(path)
while probe and not os.path.isdir(probe):
    parent = os.path.dirname(probe)
    if parent == probe:
        break
    probe = parent


def git(*args):
    try:
        r = subprocess.run(
            ["git", "-C", probe] + list(args),
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            universal_newlines=True,
        )
    except OSError:
        return None
    if r.returncode != 0:
        return None
    return r.stdout.strip()


top = git("rev-parse", "--show-toplevel")
if not top:
    sys.exit(0)
top = os.path.realpath(top)
rel = os.path.relpath(path, top)
if rel.startswith(".."):
    sys.exit(0)
parts = rel.split(os.sep)
in_src = (
    (len(parts) >= 4 and parts[0] == "crates" and parts[2] == "src")
    or (len(parts) >= 3 and parts[0] in ("xtask", "web") and parts[1] == "src")
)
if not in_src:
    sys.exit(0)

branch = git("rev-parse", "--abbrev-ref", "HEAD") or ""
m = re.fullmatch(r"story/(\d+)-(\d+)[a-z]?", branch)
if not m:
    sys.exit(0)
epic_id, story_id = m.group(1), m.group(2)

tickets = os.path.join(top, "_bmad-output", "initiative-agentic-manager", "tickets")
try:
    with open(os.path.join(tickets, "tickets.toml"), encoding="utf-8") as f:
        epics_toml = f.read()
except OSError:
    block("cannot read the epic list (tickets/tickets.toml), so the plan for " + branch + " cannot be found; no src/ edit until it can.")

slug = None
for chunk in epics_toml.split("[[epic]]")[1:]:
    idm = re.search(r"^id\s*=\s*(\d+)\s*$", chunk, re.M)
    sm = re.search(r'^slug\s*=\s*"([^"]+)"', chunk, re.M)
    if idm and sm and idm.group(1) == epic_id:
        slug = sm.group(1)
        break
if not slug:
    block("epic " + epic_id + " is not in tickets/tickets.toml, so the plan for " + branch + " cannot be found; no src/ edit until it can.")

plans = []
for plan in sorted(glob.glob(os.path.join(tickets, slug, "tickets", "*-plan.md"))):
    try:
        with open(plan, encoding="utf-8") as f:
            text = f.read()
    except OSError:
        continue
    fm = re.match(r"---\n(.*?)\n---\n", text, re.S)
    if not fm:
        continue
    tm = re.search(r"^ticket:\s*['\"]?(\d+)['\"]?\s*$", fm.group(1), re.M)
    if not tm or tm.group(1) != story_id:
        continue
    st = re.search(r"^status:\s*['\"]?([\w-]+)", fm.group(1), re.M)
    status = st.group(1) if st else ""
    plans.append((plan, status, text))

live = [p for p in plans if p[1] not in ("built", "done", "dropped")]
if not live:
    block(
        "story " + epic_id + "." + story_id + " has no open plan in "
        + os.path.join("tickets", slug, "tickets") + "; write and approve the plan, "
        "then log the red run, before any src/ edit."
    )

heading = re.compile(r"^#{2,6}\s.*\bred[- ]run\b", re.I | re.M)
for plan, _status, text in live:
    if heading.search(text):
        sys.exit(0)

block(
    "tests first (owner rule): the plan " + os.path.relpath(live[0][0], top)
    + " has no red-run log section yet. Write the failing tests, run them, "
    "and log the red run under a heading such as '### Red run' before editing "
    + rel + "."
)
