# The plan gate (owner, 2026-12-14, DR-360). git's pre-commit runs `check`; a
# builder marks a plan finished with `finish <plan>`, never by editing it.
#
# On a `story/...` branch, a commit that changes source (what is built into the
# app: crates/*/src/ and migrations/, xtask/src/, web/src/, web/app.js,
# web/index.html, templates/, a build.rs) is refused unless the story's plan, as
# committed:
# - holds real failing-test output under a "Red run" heading (a heading alone,
#   a placeholder or a summary in prose is not output), and
# - is open, or was finished by `finish` with exactly this source. A finished
#   plan (built, done, or sealed by `finish`) stays finished until it is
#   reopened (status: in-review or in-progress).
# It reads what is committed, so it does not matter how a file was written.
# In a merge of origin/main only what the commit changes beyond git's own
# merge is judged. A merge, cherry-pick or rebase that runs no pre-commit, and
# a commit on a detached HEAD, are not seen.
# It cannot tell whether a plan was reopened before or after a late change,
# and failing output from an earlier round still counts.
import datetime
import hashlib
import os
import re
import shutil
import subprocess
import sys
import tempfile

TICKETS = "_bmad-output/initiative-agentic-manager/tickets"
SOURCE = re.compile(r"(?:crates/[^/]+/(?:src|migrations)|xtask/src|web/src|templates)/"
                    r"|(?:web/(?:app\.js|index\.html)|(?:crates/[^/]+|xtask)/build\.rs)$")
RED = re.compile(r"\bred[- ]run\b", re.I)
# A line a test run or the compiler printed, matched from its first character.
OUTPUT = re.compile("|".join((
    r"FAIL \[ *[\d.]+s\]",  # nextest
    r"Summary \[[^\]]*\] +\d+ tests? run:.*\b[1-9]\d* (?:failed|timed out)",
    r"test \S.* \.\.\. FAILED",  # libtest
    r"test result: FAILED",
    r"(?:\S+:\d+:\d+: )?error\[E\d{4}\]",  # a test that does not compile yet
    r"error: could not compile ",
    r"(?:FAIL|ERROR): test\w*",  # unittest
    r"FAILED \((?:failures|errors)=[1-9]",
    r"FAIL +\S+\.(?:test|spec)\.[jt]sx?",  # vitest
    r"Tests +[1-9]\d* failed",
)))
FINISH = "python3 -I .claude/hooks/plan_gate.py finish "


class Refused(Exception):
    pass


def run(*args, cwd=None, env=None):
    return subprocess.run(["git"] + list(args), cwd=cwd, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE)


def git(*args, cwd=None, env=None):
    r = run(*args, cwd=cwd, env=env)
    if r.returncode != 0:
        raise Refused("git %s failed, so the plan cannot be checked: %s"
                      % (args[0], r.stderr.decode("utf-8", "replace").strip()))
    return r.stdout.decode("utf-8", "replace")


def seal(env=None, cwd=None):
    """A hash of every source file's mode, blob and path in an index."""
    entries = git("ls-files", "-s", "-z", cwd=cwd, env=env).split("\0")
    source = sorted(e for e in entries if e and SOURCE.match(e.split("\t", 1)[1]))
    return hashlib.sha256("\n".join(source).encode("utf-8")).hexdigest()


def seal_of_worktree(top):
    """The seal of the source as it lies on disk: what `git add` would take."""
    env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
    index = git("rev-parse", "--git-path", "index", cwd=top, env=env).strip()
    with tempfile.TemporaryDirectory() as tmp:
        copy = os.path.join(tmp, "index")
        # copy2 keeps the index's own time: by it git knows to read a file again
        # that changed in the tick the index was written.
        shutil.copy2(os.path.join(top, index), copy)
        env["GIT_INDEX_FILE"] = copy
        roots = [d for d in ("crates", "xtask", "web", "templates")
                 if os.path.isdir(os.path.join(top, d)) or git("ls-files", "--", d, cwd=top, env=env)]
        if roots:
            git("add", "-A", "--", *roots, cwd=top, env=env)
        return seal(env=env, cwd=top)


def front(text, key):
    fm = re.match(r"---\n(.*?)\n---\n", text, re.S)
    found = fm and re.search(r"^%s:\s*['\"]?([\w-]+)" % key, fm.group(1), re.M)
    return found.group(1) if found else ""


def is_finished(text):
    """built or done, or sealed by `finish` and not reopened since."""
    status = front(text, "status").lower()
    if status in ("built", "done"):
        return True
    return bool(front(text, "source_seal")) and status not in ("in-review", "in-progress", "dropped")


def has_red_output(text):
    level, fenced = 0, False
    for line in text.split("\n"):
        heading = None if fenced else re.match(r"(#{1,6})\s+(.*)$", line)
        if line.lstrip().startswith("```"):
            fenced = not fenced
        if heading:
            depth = len(heading.group(1))
            if RED.search(heading.group(2)):
                level = min(level or depth, depth)
            elif depth <= level:
                level = 0
        elif level and OUTPUT.match(line.strip()):
            return True
    return False


def story_plans(epic, story):
    """(path, text) of the story's plans, as this commit holds them."""
    toml = git("show", ":" + TICKETS + "/tickets.toml")
    slug = None
    for chunk in toml.split("[[epic]]")[1:]:
        idm = re.search(r"^id\s*=\s*(\d+)\s*$", chunk, re.M)
        sm = re.search(r'^slug\s*=\s*"([^"]+)"', chunk, re.M)
        if idm and sm and idm.group(1) == epic:
            slug = sm.group(1)
            break
    if not slug:
        raise Refused("epic %s is not in tickets/tickets.toml, so the plan cannot be found." % epic)
    plans = []
    for path in git("ls-files", "-z", "--", "%s/%s/tickets" % (TICKETS, slug)).split("\0"):
        if path.endswith("-plan.md"):
            text = git("show", ":" + path)
            if front(text, "ticket") == story:
                plans.append((path, text))
    return plans


def merged_tree():
    """In a merge of origin/main, the tree git's own merge makes: only what the
    commit changes beyond it is judged. None otherwise: judge against HEAD."""
    path = git("rev-parse", "--git-path", "MERGE_HEAD").strip()
    if not os.path.isfile(path):
        return None
    with open(path) as f:
        heads = f.read().split()
    if len(heads) != 1 or run("merge-base", "--is-ancestor", heads[0], "refs/remotes/origin/main").returncode:
        return None
    merged = run("merge-tree", "--write-tree", "HEAD", heads[0])
    if merged.returncode not in (0, 1):  # 1: it has conflicts
        return None
    return merged.stdout.decode("utf-8", "replace").split("\n", 1)[0]


def check():
    head = run("symbolic-ref", "-q", "HEAD").stdout.decode("utf-8", "replace").strip()
    if not head.startswith("refs/heads/story/"):
        return
    branch = head[len("refs/heads/"):]
    tree = merged_tree()
    changed = git("diff", "--cached", "--name-only", "--no-renames", "-z", *([tree] if tree else [])).split("\0")
    if not any(SOURCE.match(p) for p in changed):
        return
    m = re.match(r"story/(\d+)-(\d+)[a-z]?(?:-.*)?$", branch)
    if not m:
        raise Refused("%s changes source, but it is not named story/<epic>-<story>, so its plan cannot be found."
                      % branch)
    epic, story = m.group(1), m.group(2)
    plans = story_plans(epic, story)
    if not plans:
        raise Refused("story %s.%s changes source but no plan for it is in this commit." % (epic, story))
    paths = [p for p, _ in plans]
    if git("diff", "--name-only", "--", *paths).strip():
        raise Refused("stage the plan: the commit must hold %s as it is on disk." % ", ".join(paths))
    # A finished plan decides, whatever other plans the story also has.
    finished = [p for p in plans if is_finished(p[1])]
    live = finished or [p for p in plans if front(p[1], "status") != "dropped"]
    if not live:
        raise Refused("%s is dropped, so no source is committed for story %s.%s." % (paths[0], epic, story))
    red = [p for p in live if has_red_output(p[1])]
    if not red:
        hint = ""
        if finished and any(p not in finished and front(p[1], "status") != "dropped" for p in plans):
            hint = " It is finished, so it decides; if another plan replaces it, mark it dropped (status: dropped)."
        raise Refused("no failing-test output under a \"Red run\" heading in %s. Paste what the test run printed "
                      "(a FAIL line, a compile error): a heading, a placeholder or a summary is not output.%s"
                      % (live[0][0], hint))
    if not finished:
        return
    now = seal()
    if any(front(text, "source_seal") == now for _, text in red):
        return
    path, text = red[0]
    if not front(text, "source_seal"):
        raise Refused("%s says it is finished but was not finished by the command. Set status: in-review, then "
                      "run: %s%s" % (path, FINISH, path))
    raise Refused("source was changed after the plan was finished (unstaged changes count). Reopen %s (status: "
                  "in-review), then run: %s%s" % (path, FINISH, path))


def finish(plan):
    plan = os.path.abspath(plan)
    top = git("rev-parse", "--show-toplevel", cwd=os.path.dirname(plan)).strip()
    with open(plan, encoding="utf-8") as f:
        text = f.read()
    status = front(text, "status")
    if not status or not front(text, "ticket"):
        raise Refused("%s has no frontmatter with `ticket` and `status`." % plan)
    if status == "dropped":
        raise Refused("%s is dropped." % plan)
    now = seal_of_worktree(top)
    if is_finished(text):
        if front(text, "source_seal") == now:
            print("already finished with this source")
            return
        raise Refused("this plan is marked finished and the source differs from what it was finished with: reopen "
                      "it first (set status: in-review), then run finish again.")
    head, body = re.match(r"(---\n.*?\n---\n)(.*)", text, re.S).groups()
    head = re.sub(r"^status:.*$", "status: built", head, count=1, flags=re.M)
    head = re.sub(r"^source_seal:.*\n", "", head, flags=re.M)
    head = head[:-len("---\n")] + "source_seal: %s\n---\n" % now
    stamp = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    line = "- finished %s, source %s\n" % (stamp, now[:12])
    body = body.rstrip("\n") + "\n" + ("" if "\n## Finishes\n" in body else "\n## Finishes\n\n") + line
    with open(plan, "w", encoding="utf-8") as f:
        f.write(head + body)
    print("finished; stage the plan before committing")


def main(args):
    try:
        if args == ["check"]:
            check()
        elif len(args) == 2 and args[0] == "finish":
            finish(args[1])
        else:
            raise Refused("usage: plan_gate.py check | finish <plan>")
    except Refused as e:
        sys.stderr.write("plan gate: %s\n" % e)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
