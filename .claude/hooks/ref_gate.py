# The ref gate (DR-376, owner-approved 2026-12-16). git's reference-transaction
# hook (.githooks/reference-transaction) runs this, as committed on local main,
# for every ref update; in the "prepared" state a non-zero exit aborts it.
#
# A branch (refs/heads/*) may move only to:
# - a commit already on a local branch or on origin (refs/remotes/origin/*);
#   local main only to an ancestor of origin/main, and it is never deleted;
# - a documents-only change of its tip (docs/, _bmad-output/), as a child of the
#   tip or an amend of it;
# - a commit whose tree the gate tested on this branch and tip: `just check`
#   ends with `ref_gate.py stamp`, which writes a single-use stamp, at most
#   TTL seconds old, under the git common dir.
# Deleting a branch (but main), tags, remote-tracking refs, stash and HEAD are
# not judged. Any error refuses (fail closed). A program that writes a stamp or
# a remote-tracking ref itself is not stopped (see the plan's residuals).
import hashlib
import json
import os
import subprocess
import sys
import tempfile
import time

TTL = 600
STAMPS = "am-ref-gate"
MAIN = "refs/heads/main"
ORIGIN_MAIN = "refs/remotes/origin/main"
DOCS = ("docs/", "_bmad-output/")
HELP = ("A branch moves only to a commit the gate passed (plain `git commit` with everything staged: git's "
        "pre-commit runs `just check`, which stamps the tree it tested), a documents-only commit (docs/, "
        "_bmad-output/), or a commit already on a local branch or origin. For a merge use `git merge --no-commit "
        "<x>` then `git commit`; redo a cherry-pick or revert with `--no-commit` then `git commit`, and a rebase "
        "as a merge. Local main moves only to origin/main (`git pull --ff-only`). (DR-376)")


def git(*args, env=None, cwd=None, check=True):
    p = subprocess.run(["git", *args], stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                       stderr=subprocess.PIPE, env=env, cwd=cwd)
    if check and p.returncode != 0:
        raise RuntimeError("git %s failed: %s" % (" ".join(args[:2]), p.stderr.decode("utf-8", "replace").strip()))
    return p


def out(*args, **kw):
    return git(*args, **kw).stdout.decode("utf-8", "replace").strip()


def is_oid(s):
    return len(s) in (40, 64) and all(c in "0123456789abcdef" for c in s)


def current(ref):
    """The ref's value now, or "" when it does not exist."""
    p = git("rev-parse", "-q", "--verify", ref, check=False)
    value = p.stdout.decode().strip()
    if p.returncode != 0 or not value:
        return ""
    if not is_oid(value):
        raise RuntimeError("cannot read %s" % ref)
    return value


def parents(oid):
    return out("rev-list", "--parents", "-n", "1", oid).split()[1:]


def stamp_dir():
    return os.path.join(os.path.abspath(out("rev-parse", "--git-common-dir")), STAMPS)


def stamp_path(branch, head, tree):
    key = hashlib.sha256(("%s\0%s\0%s" % (branch, head or "none", tree)).encode()).hexdigest()
    return os.path.join(stamp_dir(), key + ".json")


def child_or_amend(new_parents, cur):
    """A commit on the tip (first parent; a merge has more) or an amend of it."""
    if not cur:
        return new_parents == []
    return new_parents[:1] == [cur] or new_parents == parents(cur)


def documents_only(cur, new, new_parents):
    if not cur or out("cat-file", "-t", cur) != "commit" or not child_or_amend(new_parents, cur):
        return False
    names = git("diff-tree", "-r", "-z", "--no-renames", "--name-only", cur, new).stdout.decode("utf-8", "replace")
    return all(n.startswith(DOCS) for n in names.split("\0") if n)


def stamp_refusal(path, ref, cur, tree, new_parents):
    """Why the stamp at `path` does not let this commit on, or None."""
    if not os.path.exists(path):
        return "the gate has not stamped this tree for this branch and tip"
    with open(path) as f:
        record = json.load(f)
    if (record.get("v") != 1 or record.get("branch") != ref or record.get("head") != (cur or "none")
            or record.get("tree") != tree):
        return "the stamp does not match this branch, tip and tree"
    age = time.time() - float(record["time"])
    if age < -60 or age > TTL:
        return "the gate's stamp is older than %d minutes" % (TTL // 60)
    if not child_or_amend(new_parents, cur):
        return "the commit's parents are not the tip the gate ran on"
    return None


def judge(ref, new, used):
    """Why `ref` may not move to `new`, or None; a stamp it uses is added to `used`."""
    if not ref.startswith("refs/heads/"):
        return None
    if new.startswith("ref:"):
        return "a branch may not become a symbolic ref"
    if not is_oid(new):
        raise RuntimeError("unreadable value %r for %s" % (new, ref))
    if set(new) == {"0"}:
        return "local main is never deleted" if ref == MAIN else None
    cur = current(ref)
    if new == cur:
        return None
    kind = out("cat-file", "-t", new)
    if kind != "commit":
        return "a branch may point only at a commit, not a %s" % kind
    if ref == MAIN:
        if git("merge-base", "--is-ancestor", new, ORIGIN_MAIN, check=False).returncode == 0:
            return None
        return "local main moves only to a commit on origin/main"
    if not out("rev-list", "-n", "1", new, "--not", "--branches", "--remotes=origin"):
        return None
    new_parents = parents(new)
    if documents_only(cur, new, new_parents):
        return None
    tree = out("rev-parse", new + "^{tree}")
    path = stamp_path(ref, cur, tree)
    why = stamp_refusal(path, ref, cur, tree, new_parents)
    if why is None:
        used.append(path)
    return why


def txn(state):
    if state in ("preparing", "committed", "aborted"):
        return 0
    data = sys.stdin.buffer.read().decode("utf-8")
    used, refusals, seen = [], [], set()
    for line in data.splitlines():
        parts = line.split(" ")
        if len(parts) != 3 or not parts[2]:
            raise RuntimeError("unreadable update line %r" % line)
        _, new, ref = parts
        if (ref, new) in seen:
            continue
        seen.add((ref, new))
        why = judge(ref, new, used)
        if why:
            refusals.append("%s -> %s: %s" % (ref, new[:12], why))
    if refusals:
        sys.stderr.write("ref gate: refused " + "; ".join(refusals) + ". " + HELP + "\n")
        return 1
    for path in used:
        os.unlink(path)  # single use
    return 0


def stamp():
    """The gate's last step: stamp the working tree's tree for this branch and tip."""
    top = out("rev-parse", "--show-toplevel")
    head = current("HEAD")
    sym = git("symbolic-ref", "-q", "HEAD", check=False)
    branch = sym.stdout.decode().strip() if sym.returncode == 0 else "HEAD"
    env = {k: v for k, v in os.environ.items() if k != "GIT_INDEX_FILE"}
    with tempfile.TemporaryDirectory() as tmp:
        env["GIT_INDEX_FILE"] = os.path.join(tmp, "index")
        git("read-tree", *([head] if head else ["--empty"]), env=env, cwd=top)
        git("add", "-A", "--", ".", ":(exclude).claude/worktrees", env=env, cwd=top)
        tree = out("write-tree", env=env, cwd=top)
    d = stamp_dir()
    os.makedirs(d, exist_ok=True)
    for name in os.listdir(d):
        try:
            if time.time() - os.path.getmtime(os.path.join(d, name)) > 2 * TTL:
                os.unlink(os.path.join(d, name))
        except OSError:
            pass
    path = stamp_path(branch, head, tree)
    record = {"v": 1, "branch": branch, "head": head or "none", "tree": tree, "time": time.time()}
    part = "%s.%d.part" % (path, os.getpid())
    with open(part, "w") as f:
        json.dump(record, f)
    os.replace(part, path)
    print("ref gate: stamped tree %s for %s at %s" % (tree[:12], branch, (head or "none")[:12]))
    return 0


def main(argv):
    if argv[:1] == ["txn"] and len(argv) == 2:
        return txn(argv[1])
    if argv == ["stamp"]:
        return stamp()
    raise RuntimeError("usage: ref_gate.py txn <state> | stamp")


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1:]))
    except SystemExit:
        raise
    except BaseException as e:
        sys.stderr.write("ref gate: %s: %s; refused (fail closed, DR-376).\n" % (type(e).__name__, e))
        sys.exit(1)
