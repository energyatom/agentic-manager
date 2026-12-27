# The ref gate (DR-383, owner-approved 2026-12-16). git's reference-transaction
# hook (.githooks/reference-transaction) runs this, as committed on local main,
# for every ref update that is not plainly a tag, remote-tracking ref, stash or
# git's own; in the "prepared" state a non-zero exit aborts the update.
#
# Not a wall against a program running as the same user: it can write ref
# files, the stamp folder or git's config directly. CI on every PR and main's
# protection are the wall; this keeps ungated commits off branches by every
# git route (owner, 2026-12-16).
#
# Refs: only HEAD-like names, refs/heads/, refs/tags/, refs/remotes/,
# refs/notes/, refs/bisect/, refs/rewritten/, refs/worktree/, refs/prefetch/
# and refs/stash, spelled exactly; a branch may not equal another branch or
# main ignoring case; refs/replace/ and anything else are refused. git runs
# with a scrubbed environment, no grafts, no replacements, no commit-graph.
#
# Only the repository whose hook fired is judged (the stub passes its git dir).
# Local main is pinned (am-ref-gate/main): git writes `branch -c/-C/-m/-M`
# around this hook, so while main is not where the gate let it (or on
# origin/main, keeping the pinned main's gate files) every branch update is
# refused, and the gate that runs is the pinned main's (the stub passes it).
#
# A branch may move only to:
# - local main: an ancestor of origin/main that keeps main's gate files
#   (KEPT_ON_MAIN) byte for byte; main is never deleted;
# - a commit on origin (refs/remotes/origin/*) or below a tip this hook let
#   onto a branch (its ledger), never merely "on a local branch";
# - a documents-only change of its tip (regular files under docs/ or
#   _bmad-output/) whose parents are exactly the tip, or the tip's own;
# - a commit whose tree the gate tested on this branch and tip, in this same
#   `git commit` process (start and stamp run only in that process's real
#   pre-commit hook, the tree unchanged between them); single use, at most TTL
#   seconds old; every parent but the first already known; and, once main
#   holds the gate, the commit keeps main's gate, stub and `just check`.
# Any error refuses (fail closed).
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
LEDGER_MAX = 3000
MAIN = "refs/heads/main"
ORIGIN_MAIN = "refs/remotes/origin/main"
GATE = ".claude/hooks/ref_gate.py"
STUB = ".githooks/reference-transaction"
PRE_COMMIT = ".githooks/pre-commit"
# The gate and every file git's pre-commit runs or reads on the way to it;
# since the review of 2834cc9 also cargo's config and the toolchain pin, which
# choose what `just check` builds and runs with; since the owner order after
# ddd59e6 also their legacy names and nextest's, clippy's and rustfmt's config.
KEPT_ON_MAIN = (GATE, STUB, PRE_COMMIT, ".claude/hooks/gate_lock.py", ".claude/hooks/plan_gate.py",
                ".claude/worktree-target-dir", ".cargo/config.toml", ".cargo/config", "rust-toolchain.toml",
                "rust-toolchain", ".config/nextest.toml", "clippy.toml", ".clippy.toml", "rustfmt.toml",
                ".rustfmt.toml")
# The owner's recovery after taking a gate change with hooks off: write local
# main's new id into the pin (never remove it: with no pin, a forged
# origin/main plus a main written around the hook would choose the gate).
REPIN = 'git rev-parse refs/heads/main > "$(git rev-parse --git-common-dir)/am-ref-gate/main"'
GITDIR = None  # the repository whose hook fired (txn); None: found from the working folder
BASE = None  # the main commit whose gate runs (txn)
DOCS = ("docs/", "_bmad-output/")
OTHER_REFS = ("refs/tags/", "refs/remotes/", "refs/notes/", "refs/bisect/", "refs/rewritten/", "refs/worktree/",
              "refs/prefetch/")
PSEUDO = re.compile(r"(?:worktrees/[^/]+/|main-worktree/)?[A-Z][A-Z_]*")
GIT, PS, LSOF = "/usr/bin/git", "/bin/ps", "/usr/sbin/lsof"
HELP = ("A branch moves only to a commit the gate passed (plain `git commit` with everything staged: git's "
        "pre-commit runs `just check`, which stamps the tree it tested), a documents-only commit (docs/, "
        "_bmad-output/), or a commit already on origin or let onto a branch by this hook. For a merge use "
        "`git merge --no-commit <x>` then `git commit`; redo a cherry-pick or revert with `--no-commit` then "
        "`git commit`, and a rebase as a merge. Local main moves only to origin/main, keeping its ref gate "
        "(`git pull --ff-only`). (DR-383)")


def clean_env(extra=None):
    """No inherited GIT_* (grafts, object dirs, config) and a fixed PATH."""
    env = {"PATH": "/usr/bin:/bin:/usr/sbin:/sbin", "LC_ALL": "C", "GIT_NO_REPLACE_OBJECTS": "1",
           "GIT_GRAFT_FILE": "/dev/null", "GIT_CONFIG_NOSYSTEM": "1"}
    if os.environ.get("HOME"):
        env["HOME"] = os.environ["HOME"]
    env.update(extra or {})
    return env


def git(*args, extra=None, cwd=None, check=True, input=None):
    where = ["--git-dir=" + GITDIR] if GITDIR else []
    p = subprocess.run([GIT, *where, "-c", "core.commitGraph=false", *args], input=input, stdout=subprocess.PIPE,
                       stderr=subprocess.PIPE, env=clean_env(extra), cwd=cwd,
                       stdin=None if input is not None else subprocess.DEVNULL)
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


def blob(commit, path):
    p = git("rev-parse", "-q", "--verify", "%s:%s" % (commit, path), check=False)
    return p.stdout.decode().strip() if p.returncode == 0 else None


def blob_text(commit, path):
    oid = blob(commit, path)
    return None if oid is None else git("cat-file", "blob", oid).stdout.decode("utf-8", "replace")


def stamp_dir():
    return os.path.join(out("rev-parse", "--path-format=absolute", "--git-common-dir"), STAMPS)


def ancestor(a, b):
    return git("merge-base", "--is-ancestor", a, b, check=False).returncode == 0


def same_gate(a, b):
    return all(blob(a, p) == blob(b, p) for p in KEPT_ON_MAIN)


# -- local main's pin: where this hook last let main be -----------------------

def pin_path():
    return os.path.join(stamp_dir(), "main")


def read_pin():
    try:
        with open(pin_path()) as f:
            oid = f.read().strip()
    except FileNotFoundError:
        return ""
    if not is_oid(oid):
        raise RuntimeError("unreadable pin of local main %s" % pin_path())
    return oid


def write_pin(oid):
    os.makedirs(stamp_dir(), exist_ok=True)
    part = "%s.%d.part" % (pin_path(), os.getpid())
    with open(part, "w") as f:
        f.write(oid + "\n")
    os.replace(part, pin_path())


def main_misplaced(pin):
    """Why local main is not where the gate let it, or None."""
    cur = current(MAIN)
    if pin:
        if cur == pin or (cur and ancestor(cur, ORIGIN_MAIN) and (ancestor(pin, cur) or ancestor(cur, pin))
                          and same_gate(cur, pin)):
            return None
    elif not cur or not current(ORIGIN_MAIN) or ancestor(cur, ORIGIN_MAIN):
        return None
    return ("local main is at %s, where this hook did not let it (git writes `branch -c/-C/-m/-M` around "
            "it), so no branch moves; the owner puts main back with `git -c core.hooksPath=/dev/null "
            "update-ref refs/heads/main %s`" % ((cur or "nothing")[:12], (pin or "origin/main")[:12]))


def trusted_base():
    """The main commit whose gate runs, as the stub picks it, or None."""
    pin = read_pin()
    if pin and blob(pin, GATE):
        return pin
    main = current(MAIN)
    if main and blob(main, GATE) and (not current(ORIGIN_MAIN) or ancestor(main, ORIGIN_MAIN)):
        return main
    origin = current(ORIGIN_MAIN)
    return origin if origin and blob(origin, GATE) else None


# -- the ledger: the branch tips this hook let through ------------------------

def ledger_path():
    return os.path.join(stamp_dir(), "ledger")


def ledger():
    try:
        with open(ledger_path()) as f:
            oids = [l.strip() for l in f if is_oid(l.strip())]
    except FileNotFoundError:
        return []
    if not oids:
        return []
    check = git("cat-file", "--batch-check", input=("\n".join(oids) + "\n").encode()).stdout.decode()
    return [l.split()[0] for l in check.splitlines() if l.split()[1:2] == ["commit"]]


def record(oids):
    if not oids:
        return
    os.makedirs(stamp_dir(), exist_ok=True)
    kept = []
    try:
        with open(ledger_path()) as f:
            kept = [l.strip() for l in f if is_oid(l.strip())]
    except FileNotFoundError:
        pass
    for oid in oids:
        if oid in kept:
            kept.remove(oid)
        kept.append(oid)
    part = "%s.%d.part" % (ledger_path(), os.getpid())
    with open(part, "w") as f:
        f.write("\n".join(kept[-LEDGER_MAX:]) + "\n")
    os.replace(part, ledger_path())


def known(oid):
    """On origin, or below a tip this hook let onto a branch."""
    return not out("rev-list", "-n", "1", oid, *["^" + t for t in ledger()], "--not", "--remotes=origin")


# -- the git process that runs the gate -------------------------------------

def process(pid):
    """(parent pid, start time, argument words) of a running process."""
    p = subprocess.run([PS, "-ww", "-o", "ppid=", "-o", "lstart=", "-o", "args=", "-p", str(pid)],
                       stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=clean_env())
    words = p.stdout.decode("utf-8", "replace").split()
    if p.returncode != 0 or len(words) < 7 or not words[0].isdigit():
        raise RuntimeError("cannot read process %s" % pid)
    return int(words[0]), " ".join(words[1:6]), words[6:]


def cwd_of(pid):
    proc = "/proc/%d/cwd" % pid
    if os.path.exists(proc):
        return os.path.realpath(proc)
    p = subprocess.run([LSOF, "-a", "-p", str(pid), "-d", "cwd", "-Fn"], stdin=subprocess.DEVNULL,
                       stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=clean_env())
    for line in p.stdout.decode("utf-8", "replace").splitlines():
        if line.startswith("n/"):
            return os.path.realpath(line[1:])
    raise RuntimeError("cannot read the working folder of process %d" % pid)


def a_plain_commit(args):
    """git's words name `commit` as its command, without --no-verify or -n."""
    words = iter(args[1:])
    for w in words:
        if w in ("-C", "-c", "--git-dir", "--work-tree", "--namespace", "--exec-path", "--config-env"):
            next(words, None)
        elif not w.startswith("-"):
            if w != "commit":
                return False
            break
    else:
        return False
    return not any(w.startswith("--no-v") or re.fullmatch(r"-[A-Za-z]*n[A-Za-z]*", w) for w in words)


def committing_git():
    """(pid, start) of the plain `git commit` whose own pre-commit hook (this
    worktree's hooks folder, run with no arguments, a direct child of git, git
    working in this worktree) runs this; None anywhere else."""
    top = os.path.realpath(out("rev-parse", "--show-toplevel"))
    hooks = out("config", "--path", "--get", "core.hooksPath", check=False, cwd=top) or \
        out("rev-parse", "--git-path", "hooks", cwd=top)
    hook = os.path.realpath(os.path.join(top, hooks, "pre-commit"))
    pid = os.getppid()
    for _ in range(64):
        if pid <= 1:
            return None
        ppid, start, args = process(pid)
        script = args[1:] if len(args) == 2 and os.path.basename(args[0]) in ("sh", "bash", "dash", "zsh") else args
        if len(script) == 1 and os.path.realpath(os.path.join(top, script[0])) == hook:
            _, git_start, git_args = process(ppid)
            if (os.path.basename(git_args[0]) == "git" and a_plain_commit(git_args)
                    and cwd_of(ppid) == top):
                return ppid, git_start, hook
            return None
        if os.path.basename(args[0]) == "git":
            return None
        pid = ppid
    return None


# -- what a stamped commit must keep from main --------------------------------

def parse_justfile(text):
    """(settings and variables, {recipe: block with its attributes})."""
    pre, recipes, attrs, cur = [], {}, [], None
    for line in text.split("\n"):
        if line[:1] in (" ", "\t"):
            (recipes[cur] if cur else pre).append(line.rstrip())
            continue
        s = line.strip()
        if not s or s.startswith("#"):
            continue
        if s.startswith("["):
            attrs.append(s)
            cur = None
            continue
        m = re.match(r"@?([A-Za-z_][A-Za-z0-9_-]*)[^:=]*:(?!=)", line)
        if m:
            cur = m.group(1)
            recipes[cur] = attrs + [line.rstrip()]
        else:
            pre.append(line.rstrip())
            cur = None
        attrs = []
    return pre, recipes


def deps(block):
    header = [l for l in block if not l.startswith("[") and not l[:1].isspace()][0]
    return [w for w in header.split(":", 1)[1].split() if re.fullmatch(r"[A-Za-z_][A-Za-z0-9_-]*", w)]


def justfile_refusal(main_text, new_text):
    mp, mr = parse_justfile(main_text)
    np_, nr = parse_justfile(new_text or "")
    if np_ != mp:
        return "its justfile's settings or variables differ from main's"
    if "check" not in nr:
        return "its justfile has no check recipe"
    md, nd = deps(mr["check"]), deps(nr["check"])
    it = iter(nd)
    if nd[:1] != md[:1] or nd[-1:] != md[-1:] or not all(d in it for d in md):
        return "its `just check` does not run main's checks in main's order, first and last"
    if [l for l in nr["check"] if l.startswith("[") or l[:1].isspace()] != \
            [l for l in mr["check"] if l.startswith("[") or l[:1].isspace()]:
        return "its check recipe differs from main's"
    todo, seen = list(md), set()
    while todo:
        name = todo.pop()
        if name in seen or name not in mr:
            continue
        seen.add(name)
        if nr.get(name) != mr[name]:
            return "its justfile recipe %s differs from main's" % name
        todo.extend(deps(mr[name]))
    return None


def keeps_main(new):
    """Why a stamped commit does not keep main's gate, or None."""
    if blob(BASE, GATE) is None:
        return None  # main has no gate yet (installing it)
    for path in KEPT_ON_MAIN:
        if blob(new, path) != blob(BASE, path):
            return "it changes %s, which runs this gate; a gate change is the owner's" % path
    main_just = blob_text(BASE, "justfile")
    if main_just is not None and "gate-stamp" in main_just:
        return justfile_refusal(main_just, blob_text(new, "justfile"))
    return None


# -- the judge ---------------------------------------------------------------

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
    raw = git("diff-tree", "-r", "-z", "--no-renames", cur, new).stdout.decode("utf-8", "replace").split("\0")
    for meta, name in zip(raw[0::2], raw[1::2]):
        modes = meta.lstrip(":").split()[:2]
        if not name.startswith(DOCS) or any(m in ("120000", "160000") for m in modes):
            return False
    return True


def stamp_refusal(path, ref, cur, tree, new, new_parents, gitpid):
    """Why the stamp at `path` does not let this commit on, or None."""
    if not os.path.exists(path):
        return "the gate has not stamped this tree for this branch and tip"
    with open(path) as f:
        record_ = json.load(f)
    if (record_.get("v") != 2 or record_.get("branch") != ref or record_.get("head") != (cur or "none")
            or record_.get("tree") != tree):
        return "the stamp does not match this branch, tip and tree"
    if not gitpid.isdigit() or record_.get("git_pid") != int(gitpid) or \
            record_.get("git_start") != process(int(gitpid))[1]:
        return "the stamp was not made by the pre-commit of the git commit making this update"
    age = time.time() - float(record_["time"])
    if age < -60 or age > TTL:
        return "the gate's stamp is older than %d minutes" % (TTL // 60)
    if not cur:
        ok = new_parents == []
    else:
        ok = amend_of(new_parents, cur) or (new_parents[:1] == [cur] and all(known(p) for p in new_parents[1:]))
    if not ok:
        return "the commit's parents are not the tip the gate ran on (and commits already known)"
    return keeps_main(new)


def judge(ref, new, used, gitpid, pin, misplaced):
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
    if ref == MAIN and set(new) == {"0"}:
        return "local main is never deleted"
    if set(new) == {"0"}:
        return misplaced
    cur = current(ref)
    if new == cur:
        return None  # moves nothing
    if ref != MAIN and misplaced:
        return misplaced
    kind = out("cat-file", "-t", new)
    if kind != "commit":
        return "a branch may point only at a commit, not a %s" % kind
    if ref == MAIN:
        if not ancestor(new, ORIGIN_MAIN):
            return "local main moves only to a commit on origin/main"
        old = cur or pin
        if old and blob(old, GATE) is not None and not same_gate(new, old):
            return ("this would change one of main's gate files (%s); the owner takes a gate change in a "
                    "terminal with `git -c core.hooksPath=/dev/null pull --ff-only`, then writes main's new "
                    "id into the pin am-ref-gate/main: `%s`" % (", ".join(KEPT_ON_MAIN), REPIN))
        return None
    if known(new):
        return None
    new_parents = parents(new)
    if documents_only(cur, new, new_parents):
        return None
    tree = out("rev-parse", new + "^{tree}")
    path = stamp_path(ref, cur, tree)
    why = stamp_refusal(path, ref, cur, tree, new, new_parents, gitpid)
    if why is None:
        used.append(path)
    return why


def put_back_renamed_log(deletes):
    """Owner decision 3 (2026-12-17): `branch -m/-M` moves the old name's
    reflog to logs/refs/.tmp-renamed-log before its transactions, and when this
    hook refuses one git dies without moving it back, so every later
    -c/-C/-m/-M fails until it is removed. Called only when this hook refuses
    a transaction that deletes a branch. A deleted branch that still exists
    with no reflog gets it back (git's own rollback); otherwise it is kept in
    am-ref-gate/renamed-logs/. It moves a reflog only, which the gate never
    trusts. Returns what it did, or None."""
    common = out("rev-parse", "--path-format=absolute", "--git-common-dir")
    tmp = os.path.join(common, "logs", "refs", ".tmp-renamed-log")
    if not deletes or os.path.islink(tmp) or not os.path.isfile(tmp):
        return None
    for ref in deletes:
        log = os.path.join(common, "logs", *ref.split("/"))
        if current(ref) and not os.path.lexists(log):
            os.makedirs(os.path.dirname(log), exist_ok=True)
            os.rename(tmp, log)
            return "git's temporary log of the rename was put back as the reflog of %s" % ref
    keep = os.path.join(stamp_dir(), "renamed-logs")
    os.makedirs(keep, exist_ok=True)
    dest = os.path.join(keep, "%d.%d" % (int(time.time() * 1000), os.getpid()))
    os.rename(tmp, dest)
    return "git's temporary log of the rename (the old name's reflog) was kept as %s" % dest


def txn(state, gitpid, gitdir, base):
    global GITDIR, BASE
    if state in ("preparing", "committed", "aborted"):
        return 0
    if not os.path.isabs(gitdir) or not os.path.isdir(gitdir) or not is_oid(base):
        raise RuntimeError("the hook did not name its repository and gate")
    GITDIR, BASE = gitdir, base
    data = sys.stdin.buffer.read().decode("utf-8")
    pin = read_pin()
    misplaced = main_misplaced(pin)
    used, refusals, seen, tips, main_to, deletes = [], [], set(), [], None, []
    for line in data.splitlines():
        if not line:
            continue
        parts = line.split(" ")
        if len(parts) != 3 or not parts[2]:
            raise RuntimeError("unreadable update line %r" % line)
        _, new, ref = parts
        if ref.startswith("refs/heads/") and set(new) == {"0"} and ref not in deletes:
            deletes.append(ref)
        if (ref, new) in seen:
            continue
        seen.add((ref, new))
        why = judge(ref, new, used, gitpid, pin, misplaced)
        if why:
            refusals.append("%s -> %s: %s" % (ref, new[:12], why))
        elif ref.startswith("refs/heads/") and is_oid(new) and set(new) != {"0"}:
            tips.append(new)
            if ref == MAIN:
                main_to = new
    if refusals:
        sys.stderr.write("ref gate: refused " + "; ".join(refusals) + ". " + HELP + "\n")
        try:
            did = put_back_renamed_log(deletes)
        except Exception as e:  # the refusal stands whatever happens here
            did = "git's temporary log of the rename could not be put back: %s" % e
        if did:
            sys.stderr.write("ref gate: %s.\n" % did)
        return 1
    for path in used:
        os.unlink(path)  # single use
    record(tips)
    if main_to is None and not misplaced and current(MAIN) != pin:
        main_to = current(MAIN)
    # The pin only moves forward (owner order after ddd59e6): a main moved back
    # to an older commit, through the hook or around it, keeps the newer pin,
    # so its older justfile never becomes the one stories are judged against.
    if main_to and main_to != pin and (not pin or ancestor(pin, main_to)):
        write_pin(main_to)
    return 0


# -- the gate's first and last steps ----------------------------------------

def worktree_tree():
    """The tree of the working tree, as `git add -A` would stage it."""
    top = out("rev-parse", "--show-toplevel")
    head = current("HEAD")
    with tempfile.TemporaryDirectory() as tmp:
        extra = {"GIT_INDEX_FILE": os.path.join(tmp, "index")}
        git("read-tree", *([head] if head else ["--empty"]), extra=extra, cwd=top)
        git("add", "-A", "--", ".", ":(exclude).claude/worktrees", extra=extra, cwd=top)
        return out("write-tree", extra=extra, cwd=top)


def step(mode):
    """`start` records the tree the gate is about to test; `stamp`, after every
    check is green, stamps it if it is unchanged. Only inside a plain git
    commit's own pre-commit hook; anywhere else (CI, a run by hand, an editor
    named pre-commit, --no-verify) nothing is written."""
    git_proc = committing_git()
    if git_proc is None:
        print("ref gate: not inside a git commit's own pre-commit hook, so nothing is stamped")
        return 0
    pid, start, hook = git_proc
    base = trusted_base()
    if base is not None:
        want = git("cat-file", "blob", "%s:%s" % (base, PRE_COMMIT), check=False)
        with open(hook, "rb") as f:
            have = f.read()
        if want.returncode != 0 or want.stdout != have:
            raise RuntimeError("the pre-commit that runs (%s) is not the one committed on main, so nothing is "
                               "stamped" % hook)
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
            # The ledger and the pin are never pruned (review of 2834cc9).
            if name in ("ledger", "main"):
                continue
            # A start record of a gate that is still running (its git process is alive) is never pruned:
            # a gate can take longer than 2 * TTL, and deleting its record makes its own stamp fail.
            if name.startswith("run-") and name.endswith(".start"):
                try:
                    os.kill(int(name[len("run-"):-len(".start")]), 0)
                    continue
                except (ValueError, ProcessLookupError):
                    pass
                except PermissionError:
                    continue
            if time.time() - os.path.getmtime(os.path.join(d, name)) > 2 * TTL:
                os.unlink(os.path.join(d, name))
        except OSError:
            pass
    head = current("HEAD")
    sym = git("symbolic-ref", "-q", "HEAD", check=False)
    branch = sym.stdout.decode().strip() if sym.returncode == 0 else "HEAD"
    path = stamp_path(branch, head, tree)
    rec = {"v": 2, "branch": branch, "head": head or "none", "tree": tree, "time": time.time(),
           "git_pid": pid, "git_start": start}
    part = "%s.%d.part" % (path, os.getpid())
    with open(part, "w") as f:
        json.dump(rec, f)
    os.replace(part, path)
    print("ref gate: stamped tree %s for %s at %s" % (tree[:12], branch, (head or "none")[:12]))
    return 0


def main(argv):
    if argv[:1] == ["txn"] and len(argv) == 5:
        return txn(*argv[1:])
    if argv in (["start"], ["stamp"]):
        return step(argv[0])
    raise RuntimeError("usage: ref_gate.py txn <state> <git pid> <git dir> <main commit> | start | stamp")


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1:]))
    except SystemExit:
        raise
    except BaseException as e:
        sys.stderr.write("ref gate: %s: %s; refused (fail closed, DR-383).\n" % (type(e).__name__, e))
        sys.exit(1)
