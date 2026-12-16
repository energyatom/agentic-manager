# The ref gate (DR-376, owner-approved 2026-12-16). git's reference-transaction
# hook (.githooks/reference-transaction) runs this, as committed on local main,
# for every ref update that is not plainly a tag, remote-tracking ref, stash or
# git's own; in the "prepared" state a non-zero exit aborts the update.
#
# Refs: only HEAD-like names, refs/heads/, refs/tags/, refs/remotes/,
# refs/notes/, refs/bisect/, refs/rewritten/, refs/worktree/, refs/prefetch/
# and refs/stash, spelled exactly (a case variant such as refs/Heads/main names
# the same file on a case-insensitive disk); refs/replace/ and anything else are
# refused. A branch may not share a name, ignoring case, with another branch.
#
# A branch may move only to:
# - local main: an ancestor of origin/main that keeps main's ref gate and stub
#   byte for byte (a gate change is taken by the owner with hooks off); main is
#   never deleted;
# - a commit already on a local branch or on origin (refs/remotes/origin/*);
# - a documents-only change of its tip (docs/, _bmad-output/) whose parents are
#   exactly the tip, or the tip's own (an amend);
# - a commit whose tree the gate tested on this branch and tip, in this same
#   `git commit` process: `just check` starts with `ref_gate.py start` (the tree
#   it is about to test) and ends with `ref_gate.py stamp` (the tree unchanged),
#   both only inside git commit's pre-commit hook; the stamp names that git
#   process, is single use and at most TTL seconds old, and every parent but the
#   first must already be on a branch or origin.
# Any error refuses (fail closed). Same user, same files: a program that sets
# out to forge a stamp or a remote-tracking ref is not stopped (DR-376).
import hashlib
import json
import os
import re
import subprocess
import sys
import tempfile
import time

TTL = 600
STAMPS = "am-ref-gate"
MAIN = "refs/heads/main"
ORIGIN_MAIN = "refs/remotes/origin/main"
KEPT_ON_MAIN = (".claude/hooks/ref_gate.py", ".githooks/reference-transaction")
DOCS = ("docs/", "_bmad-output/")
OTHER_REFS = ("refs/tags/", "refs/remotes/", "refs/notes/", "refs/bisect/", "refs/rewritten/", "refs/worktree/",
              "refs/prefetch/")
PSEUDO = re.compile(r"(?:worktrees/[^/]+/|main-worktree/)?[A-Z][A-Z_]*")
HELP = ("A branch moves only to a commit the gate passed (plain `git commit` with everything staged: git's "
        "pre-commit runs `just check`, which stamps the tree it tested), a documents-only commit (docs/, "
        "_bmad-output/), or a commit already on a local branch or origin. For a merge use `git merge --no-commit "
        "<x>` then `git commit`; redo a cherry-pick or revert with `--no-commit` then `git commit`, and a rebase "
        "as a merge. Local main moves only to origin/main, keeping its ref gate (`git pull --ff-only`). (DR-376)")


def git(*args, env=None, cwd=None, check=True):
    env = dict(os.environ if env is None else env, GIT_NO_REPLACE_OBJECTS="1")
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


def known(oid):
    """On a local branch or on origin already."""
    return not out("rev-list", "-n", "1", oid, "--not", "--branches", "--remotes=origin")


def blob(commit, path):
    p = git("rev-parse", "-q", "--verify", "%s:%s" % (commit, path), check=False)
    return p.stdout.decode().strip() if p.returncode == 0 else None


# -- the git process that runs this gate -----------------------------------

def process(pid):
    """(parent pid, start time, argument words) of a running process."""
    p = subprocess.run(["ps", "-o", "ppid=", "-o", "lstart=", "-o", "args=", "-p", str(pid)],
                       stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                       env=dict(os.environ, LC_ALL="C"))
    words = p.stdout.decode("utf-8", "replace").split()
    if p.returncode != 0 or len(words) < 7 or not words[0].isdigit():
        raise RuntimeError("cannot read process %s" % pid)
    return int(words[0]), " ".join(words[1:6]), words[6:]


def cwd_of(pid):
    proc = "/proc/%d/cwd" % pid
    if os.path.exists(proc):
        return os.path.realpath(proc)
    p = subprocess.run(["lsof", "-a", "-p", str(pid), "-d", "cwd", "-Fn"], stdin=subprocess.DEVNULL,
                       stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    for line in p.stdout.decode("utf-8", "replace").splitlines():
        if line.startswith("n/"):
            return os.path.realpath(line[1:])
    raise RuntimeError("cannot read the working folder of process %d" % pid)


def committing_git():
    """(pid, start) of the `git commit` whose pre-commit hook runs this, in this
    worktree (git runs its hooks from the worktree's top), or None."""
    pid, hook = os.getppid(), False
    for _ in range(64):
        if pid <= 1:
            return None
        ppid, start, args = process(pid)
        if any(os.path.basename(a) == "pre-commit" for a in args):
            hook = True
        elif os.path.basename(args[0]) == "git":
            if not hook or "commit" not in args[1:]:
                return None
            top = os.path.realpath(out("rev-parse", "--show-toplevel"))
            return (pid, start) if cwd_of(pid) == top else None
        pid = ppid
    return None


# -- the judge ---------------------------------------------------------------

def stamp_dir():
    return os.path.join(os.path.abspath(out("rev-parse", "--git-common-dir")), STAMPS)


def stamp_path(branch, head, tree):
    key = hashlib.sha256(("%s\0%s\0%s" % (branch, head or "none", tree)).encode()).hexdigest()
    return os.path.join(stamp_dir(), key + ".json")


def amend_of(new_parents, cur):
    return bool(cur) and new_parents == parents(cur)


def documents_only(cur, new, new_parents):
    if not cur or out("cat-file", "-t", cur) != "commit":
        return False
    if new_parents != [cur] and not amend_of(new_parents, cur):
        return False
    names = git("diff-tree", "-r", "-z", "--no-renames", "--name-only", cur, new).stdout.decode("utf-8", "replace")
    return all(n.startswith(DOCS) for n in names.split("\0") if n)


def stamp_refusal(path, ref, cur, tree, new_parents, gitpid):
    """Why the stamp at `path` does not let this commit on, or None."""
    if not os.path.exists(path):
        return "the gate has not stamped this tree for this branch and tip"
    with open(path) as f:
        record = json.load(f)
    if (record.get("v") != 2 or record.get("branch") != ref or record.get("head") != (cur or "none")
            or record.get("tree") != tree):
        return "the stamp does not match this branch, tip and tree"
    if not gitpid.isdigit() or record.get("git_pid") != int(gitpid) or record.get("git_start") != process(gitpid)[1]:
        return "the stamp was not made by the pre-commit of the git commit making this update"
    age = time.time() - float(record["time"])
    if age < -60 or age > TTL:
        return "the gate's stamp is older than %d minutes" % (TTL // 60)
    if not cur:
        ok = new_parents == []
    else:
        ok = amend_of(new_parents, cur) or (new_parents[:1] == [cur] and all(known(p) for p in new_parents[1:]))
    if not ok:
        return "the commit's parents are not the tip the gate ran on (and commits already on a branch)"
    return None


def judge(ref, new, used, gitpid):
    """Why `ref` may not move to `new`, or None; a stamp it uses is added to `used`."""
    if PSEUDO.fullmatch(ref) or ref == "refs/stash" or ref.startswith(OTHER_REFS):
        return None
    if not ref.startswith("refs/heads/"):
        return "only branches, tags, remote-tracking refs, notes, stash and git's own refs, spelled exactly, " \
               "may be updated"
    if new.startswith("ref:"):
        return "a branch may not become a symbolic ref"
    if not is_oid(new):
        raise RuntimeError("unreadable value %r for %s" % (new, ref))
    lower = ref.lower()
    if lower == MAIN and ref != MAIN:
        return "this names local main in other letters"
    for other in out("for-each-ref", "--format=%(refname)", "refs/heads/").split("\n"):
        if other and other != ref and other.lower() == lower:
            return "this names the branch %s in other letters" % other
    if set(new) == {"0"}:
        return "local main is never deleted" if ref == MAIN else None
    cur = current(ref)
    if new == cur:
        return None
    kind = out("cat-file", "-t", new)
    if kind != "commit":
        return "a branch may point only at a commit, not a %s" % kind
    if ref == MAIN:
        if git("merge-base", "--is-ancestor", new, ORIGIN_MAIN, check=False).returncode != 0:
            return "local main moves only to a commit on origin/main"
        for path in KEPT_ON_MAIN:
            old = blob(cur, path) if cur else None
            if old is not None and blob(new, path) != old:
                return ("this would change main's %s, which runs this gate; the owner takes a gate change in a "
                        "terminal with `git -c core.hooksPath=/dev/null pull --ff-only`" % path)
        return None
    if known(new):
        return None
    new_parents = parents(new)
    if documents_only(cur, new, new_parents):
        return None
    tree = out("rev-parse", new + "^{tree}")
    path = stamp_path(ref, cur, tree)
    why = stamp_refusal(path, ref, cur, tree, new_parents, gitpid)
    if why is None:
        used.append(path)
    return why


def txn(state, gitpid):
    if state in ("preparing", "committed", "aborted"):
        return 0
    data = sys.stdin.buffer.read().decode("utf-8")
    used, refusals, seen = [], [], set()
    for line in data.splitlines():
        if not line:
            continue
        parts = line.split(" ")
        if len(parts) != 3 or not parts[2]:
            raise RuntimeError("unreadable update line %r" % line)
        _, new, ref = parts
        if (ref, new) in seen:
            continue
        seen.add((ref, new))
        why = judge(ref, new, used, gitpid)
        if why:
            refusals.append("%s -> %s: %s" % (ref, new[:12], why))
    if refusals:
        sys.stderr.write("ref gate: refused " + "; ".join(refusals) + ". " + HELP + "\n")
        return 1
    for path in used:
        os.unlink(path)  # single use
    return 0


# -- the gate's first and last steps ----------------------------------------

def worktree_tree():
    """The tree of the working tree, as `git add -A` would stage it."""
    top = out("rev-parse", "--show-toplevel")
    head = current("HEAD")
    env = {k: v for k, v in os.environ.items() if k != "GIT_INDEX_FILE"}
    with tempfile.TemporaryDirectory() as tmp:
        env["GIT_INDEX_FILE"] = os.path.join(tmp, "index")
        git("read-tree", *([head] if head else ["--empty"]), env=env, cwd=top)
        git("add", "-A", "--", ".", ":(exclude).claude/worktrees", env=env, cwd=top)
        return out("write-tree", env=env, cwd=top)


def step(mode):
    """`start` records the tree the gate is about to test; `stamp`, after every
    check is green, stamps it if it is unchanged. Only inside git commit's
    pre-commit; anywhere else (CI, a run by hand) nothing is written."""
    git_proc = committing_git()
    if git_proc is None:
        print("ref gate: not inside git commit's pre-commit, so nothing is stamped")
        return 0
    pid, start = git_proc
    d = stamp_dir()
    os.makedirs(d, exist_ok=True)
    run = os.path.join(d, "run-%d.start" % pid)
    tree = worktree_tree()
    if mode == "start":
        with open(run, "w") as f:
            json.dump({"git_start": start, "tree": tree}, f)
        return 0
    try:
        with open(run) as f:
            began = json.load(f)
    except FileNotFoundError:
        raise RuntimeError("the gate did not record its tree at the start (gate-start)")
    os.unlink(run)
    if began.get("git_start") != start or began.get("tree") != tree:
        raise RuntimeError("the working tree changed while the gate ran, so the tree it tested is not stamped")
    for name in os.listdir(d):
        try:
            if time.time() - os.path.getmtime(os.path.join(d, name)) > 2 * TTL:
                os.unlink(os.path.join(d, name))
        except OSError:
            pass
    head = current("HEAD")
    sym = git("symbolic-ref", "-q", "HEAD", check=False)
    branch = sym.stdout.decode().strip() if sym.returncode == 0 else "HEAD"
    path = stamp_path(branch, head, tree)
    record = {"v": 2, "branch": branch, "head": head or "none", "tree": tree, "time": time.time(),
              "git_pid": pid, "git_start": start}
    part = "%s.%d.part" % (path, os.getpid())
    with open(part, "w") as f:
        json.dump(record, f)
    os.replace(part, path)
    print("ref gate: stamped tree %s for %s at %s" % (tree[:12], branch, (head or "none")[:12]))
    return 0


def main(argv):
    if argv[:1] == ["txn"] and len(argv) == 3:
        return txn(argv[1], argv[2])
    if argv in (["start"], ["stamp"]):
        return step(argv[0])
    raise RuntimeError("usage: ref_gate.py txn <state> <git pid> | start | stamp")


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1:]))
    except SystemExit:
        raise
    except BaseException as e:
        sys.stderr.write("ref gate: %s: %s; refused (fail closed, DR-376).\n" % (type(e).__name__, e))
        sys.exit(1)
