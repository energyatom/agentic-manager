# Claude Code PreToolUse hook logic (owner rule "Shared build cache", AGENTS.md;
# made structural 2026-12-03). Run by check-cargo-target.sh with `python3 -I`;
# payload (JSON) on stdin; exit 2 blocks and shows stderr to the agent, exit 0
# allows.
#
# Judges a command that runs cargo, cargo-nextest, just, rustc or rustdoc by
# the directory (or --manifest-path) it builds and the effective
# CARGO_TARGET_DIR (inline prefix, `export`, `--target-dir`, else the
# inherited environment; unset counts as shared because the justfile defaults
# to it); `~`, `$HOME` and `$PWD` are expanded before the comparison.
# - In a linked worktree of this repository (wherever it sits, the manager's
#   .claude/worktrees/ inside the main checkout included), owner 2026-12-15:
#   allowed only with CARGO_TARGET_DIR exactly that worktree's own dir,
#   <base>/<worktree folder name>, the base named in
#   .claude/worktree-target-dir beside this folder. A base that is missing,
#   odd, shared or inside the repository, an unsafe folder name (only A-Z a-z
#   0-9 . _ -, no leading dot, not the old shared `agentic-worktrees`), a dir
#   that is a symbolic link or the main checkout's dir blocks every build there.
# - Elsewhere in the main checkout: allowed.
# - Outside it (a scratch copy) or in a folder that cannot be resolved: blocked
#   when the dir is the shared one, the old shared worktree dir, the base or a
#   folder inside the base (another worktree's dir).
# check_before_commit.py runs no build, so it never reaches here. Unparseable
# text without a build tool token is allowed; with one, in a linked worktree or
# outside the main checkout, it is blocked.
import json
import os
import re
import shlex
import subprocess
import sys

BUILD = {"cargo", "cargo-nextest", "nextest", "just", "rustc", "rustdoc"}
WRAPPERS = {"env", "command", "exec", "time", "nice", "nohup", "sudo", "builtin", "xargs"}
SHELLS = {"bash", "sh", "zsh"}
SEPS = {";", "&&", "||", "|", "&", "|&"}
ASSIGN = re.compile(r"^[A-Za-z_][A-Za-z0-9_]*=")
TOKEN_RE = re.compile(r"\b(cargo|cargo-nextest|nextest|just|rustc|rustdoc)\b")
DEFAULT_SHARED = os.path.expanduser("~/cargo-target/agentic-manager")
# The main checkout's dirs (the fixed default and the justfile's fallback) and
# the old shared worktree dir (DR-326, replaced on 2026-12-15).
SHARED_DIRS = ("~/cargo-target/agentic-manager", "~/Library/Caches/agentic-manager/target",
               "~/cargo-target/agentic-worktrees")
OLD_WORKTREE_NAME = "agentic-worktrees"
SAFE_NAME = re.compile(r"[A-Za-z0-9_-][A-Za-z0-9._-]*\Z")
CONFIG = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "worktree-target-dir")
UNKNOWN = None


def block(reason):
    sys.stderr.write("Blocked: " + reason + "\n")
    sys.exit(2)


def rp(path):
    return os.path.realpath(path)


def main_checkout(start):
    try:
        r = subprocess.run(
            ["git", "-C", start, "rev-parse", "--git-common-dir"],
            stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, universal_newlines=True)
    except OSError:
        return rp(start)
    out = r.stdout.strip()
    if r.returncode != 0 or not out:
        return rp(start)
    common = rp(os.path.join(start, out))
    if os.path.basename(common) == ".git":
        return os.path.dirname(common)
    return rp(start)


def inside(path, root):
    path = rp(path)
    return path == root or path.startswith(root + os.sep)


def fixed_shared():
    return {rp(os.path.expanduser(p)) for p in SHARED_DIRS}


def shared_paths():
    paths = {rp(DEFAULT_SHARED)}
    paths.update(fixed_shared())
    inherited = os.environ.get("CARGO_TARGET_DIR")
    if inherited:
        paths.add(rp(inherited))
    return paths


def expand(value, cwd):
    """The text of a CARGO_TARGET_DIR value with `~`, `$PWD` and `$HOME`
    expanded (a `$` may remain)."""
    base = cwd or os.getcwd()
    value = os.path.expanduser(value).replace("${PWD}", base).replace("$PWD", base)
    # `$HOME/...` names the same dir as `~/...`.
    home = os.environ.get("HOME")
    if home:
        value = value.replace("${HOME}", home).replace("$HOME", home)
    return value


def resolve(value, cwd):
    """The real path a CARGO_TARGET_DIR value names, or None when unset or it
    cannot be resolved."""
    if not value:
        return None
    value = expand(value, cwd)
    if "$" in value or "`" in value:
        return None
    return rp(os.path.join(cwd or os.getcwd(), value))


def is_shared(value, cwd):
    if not value:
        return True  # unset: the repo's justfile default is the shared dir
    value = expand(value, cwd)
    shared = shared_paths()
    if "$" in value:
        return any(p in value for p in shared)
    return rp(os.path.join(cwd or os.getcwd(), value)) in shared


def worktree_base():
    """(the real base path, None), or (None, why it is refused)."""
    try:
        if not os.path.isfile(CONFIG):
            return None, "cannot read " + CONFIG + " as a regular file"
        with open(CONFIG, "rb") as f:
            value = f.read(4096).decode("utf-8").strip()
    except (OSError, UnicodeDecodeError):
        return None, "cannot read " + CONFIG
    if not value:
        return None, CONFIG + " is empty"
    if "\n" in value or "\r" in value:
        return None, CONFIG + " holds more than one line"
    if value == "~" or value.startswith("~/"):
        home = os.environ.get("HOME")
        if not home:
            return None, "HOME is not set, so " + CONFIG + " cannot be read"
        value = home + value[1:]
    if not os.path.isabs(value):
        return None, CONFIG + " does not name an absolute path"
    if any(part in (".", "..") for part in value.split("/")):
        return None, CONFIG + " holds a '.' or '..' part"
    real = rp(value)
    if real == "/":
        return None, CONFIG + " names the root folder"
    for shared in fixed_shared():
        if inside(real, shared):
            return None, CONFIG + " names the shared target dir " + shared + " or a folder inside it"
    return real, None


def worktree_of(path, main):
    """The top folder of the linked worktree of this repository that holds
    `path` (or its nearest existing parent), or None."""
    p = rp(path)
    while not os.path.isdir(p):
        parent = os.path.dirname(p)
        if parent == p:
            return None
        p = parent
    try:
        r = subprocess.run(
            ["git", "-C", p, "rev-parse", "--git-dir", "--git-common-dir", "--show-toplevel"],
            stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, universal_newlines=True)
    except OSError:
        return None
    lines = r.stdout.splitlines()
    if r.returncode != 0 or len(lines) != 3:
        return None
    git_dir = rp(os.path.join(p, lines[0]))
    common = rp(os.path.join(p, lines[1]))
    if git_dir == common or common != os.path.join(main, ".git"):
        return None
    return rp(lines[2])


def own_dir(top, main):
    """(the real build dir of the linked worktree at `top`, None), or (None,
    why it has none)."""
    base, why = worktree_base()
    if why:
        return None, why
    for root in (top, main):
        if inside(base, root):
            return None, CONFIG + " names " + base + ", inside the repository " + root
    other = worktree_of(base, main)
    if other:
        return None, CONFIG + " names " + base + ", inside the repository's worktree " + other
    name = os.path.basename(top)
    if not name or name.startswith(".") or not SAFE_NAME.match(name):
        return None, ("the worktree folder name %r is unsafe for a build dir (only A-Z a-z 0-9 . _ -, no "
                      "leading dot)" % name)
    if name == OLD_WORKTREE_NAME:
        return None, "the worktree folder name %r is the old shared worktree dir's" % name
    path = os.path.join(base, name)
    if os.path.islink(path):
        return None, "the worktree build dir " + path + " is a symbolic link"
    if rp(path) in fixed_shared() or os.path.dirname(rp(path)) != base:
        return None, "the worktree build dir " + path + " is the shared target dir"
    return rp(path), None


def foreign_dir(value, cwd):
    """Why a copy or an unresolved folder may not build into `value`, or None:
    the shared dir, the old shared worktree dir, the base or a worktree's dir."""
    if is_shared(value, cwd):
        return "the shared CARGO_TARGET_DIR"
    real = resolve(value, cwd)
    base, _ = worktree_base()
    if real is not None and base is not None and inside(real, base):
        return "the worktree base " + base + " or a worktree's own dir"
    if real is None and base is not None and base in expand(value, cwd):
        return "the worktree base " + base + " or a worktree's own dir"
    return None


def tokenize(text):
    text = text.replace("\r", "").replace("\n", " ; ")
    lex = shlex.shlex(text, posix=True, punctuation_chars=True)
    lex.whitespace_split = True
    lex.commenters = ""
    return list(lex)


class State:
    def __init__(self, cwd, env):
        self.cwd = cwd  # None when unknown
        self.env = env  # name -> value or None (unset)


def opt_value(args, names):
    out = []
    for i, a in enumerate(args):
        if a == "--":
            break
        for n in names:
            if a == n and i + 1 < len(args):
                out.append(args[i + 1])
            elif n.startswith("--") and a.startswith(n + "="):
                out.append(a[len(n) + 1:])
    return out


def check_command(cmd, args, st, seg_env, main, problems):
    env = dict(st.env)
    env.update(seg_env)
    dirs = []
    base = st.cwd
    if cmd == "cargo" or cmd == "cargo-nextest" or cmd == "nextest":
        for d in opt_value(args, ["-C"]):
            base = os.path.join(base, d) if base else UNKNOWN
        dirs.append(base)
        for m in opt_value(args, ["--manifest-path"]):
            dirs.append(os.path.dirname(os.path.join(st.cwd, m)) if st.cwd else UNKNOWN)
        for t in opt_value(args, ["--target-dir"]):
            env["CARGO_TARGET_DIR"] = t
    elif cmd == "just":
        wd = opt_value(args, ["--working-directory", "-d"])
        jf = opt_value(args, ["--justfile", "-f"])
        for d in wd:
            dirs.append(os.path.join(st.cwd, d) if st.cwd else UNKNOWN)
        if not wd:
            for f in jf:
                dirs.append(os.path.dirname(os.path.join(st.cwd, f)) if st.cwd else UNKNOWN)
        if not wd and not jf:
            dirs.append(st.cwd)
    else:
        dirs.append(st.cwd)
    if "CARGO_TARGET_DIR" in env:
        value = env["CARGO_TARGET_DIR"]
    else:
        value = os.environ.get("CARGO_TARGET_DIR")
    for d in dirs:
        top = worktree_of(d, main) if d is not UNKNOWN else None
        if top:
            own, why = own_dir(top, main)
            if why:
                problems.append((cmd, d, why + ", so nothing builds in this worktree"))
            elif resolve(value, st.cwd) != own:
                problems.append((cmd, d, "a linked worktree builds only with CARGO_TARGET_DIR=" + own +
                                 " (its own dir), not " + str(value)))
        elif d is not UNKNOWN and inside(d, main):
            continue
        else:
            why = foreign_dir(value, st.cwd)
            if why:
                where = d if d is not UNKNOWN else "a directory that cannot be resolved"
                problems.append((cmd, where, "outside the main checkout it never builds against " + why))


def run_segment(tokens, st, main, problems):
    i = 0
    seg_env = {}
    while i < len(tokens) and ASSIGN.match(tokens[i]):
        name, _, val = tokens[i].partition("=")
        seg_env[name] = val
        i += 1
    if i >= len(tokens):
        st.env.update(seg_env)  # bare VAR=x sets it for the shell
        return
    while i < len(tokens) and os.path.basename(tokens[i]) in WRAPPERS:
        w = os.path.basename(tokens[i])
        i += 1
        while i < len(tokens) and (tokens[i].startswith("-") or (w == "env" and ASSIGN.match(tokens[i]))):
            if ASSIGN.match(tokens[i]):
                name, _, val = tokens[i].partition("=")
                seg_env[name] = val
            i += 1
    if i >= len(tokens):
        return
    cmd = os.path.basename(tokens[i])
    args = tokens[i + 1:]
    if cmd == "export":
        for a in args:
            if ASSIGN.match(a):
                name, _, val = a.partition("=")
                st.env[name] = val
    elif cmd == "unset":
        for a in args:
            st.env[a] = None
    elif cmd in ("cd", "pushd"):
        targets = [a for a in args if not a.startswith("-")]
        if args and args[0] == "-" or not targets or "$" in targets[0] or "`" in targets[0]:
            st.cwd = UNKNOWN if targets or args else os.path.expanduser("~")
        elif st.cwd is not UNKNOWN or os.path.isabs(os.path.expanduser(targets[0])):
            st.cwd = os.path.join(st.cwd or "/", os.path.expanduser(targets[0]))
    elif cmd in SHELLS and "-c" in args and args.index("-c") + 1 < len(args):
        scan(args[args.index("-c") + 1], State(st.cwd, dict(st.env)), main, problems)
    elif cmd in BUILD:
        check_command(cmd, args, st, seg_env, main, problems)


def scan(text, st, main, problems):
    try:
        toks = tokenize(text)
    except ValueError:
        if not TOKEN_RE.search(text):
            return
        where = st.cwd or "an unresolved directory"
        if st.cwd is not UNKNOWN and worktree_of(st.cwd, main):
            problems.append(("a build command", where, "text that cannot be read, in a linked worktree"))
        elif st.cwd is UNKNOWN or not inside(st.cwd, main):
            why = foreign_dir(st.env.get("CARGO_TARGET_DIR", os.environ.get("CARGO_TARGET_DIR")), st.cwd)
            if why:
                problems.append(("a build command", where, "outside the main checkout it never builds against " +
                                 why))
        return
    stack = []
    seg = []
    for t in toks + [";"]:
        if t == "(":
            run_segment(seg, st, main, problems)
            seg = []
            stack.append((st.cwd, dict(st.env)))
        elif t == ")":
            run_segment(seg, st, main, problems)
            seg = []
            if stack:
                st.cwd, st.env = stack.pop()
        elif t in SEPS:
            run_segment(seg, st, main, problems)
            seg = []
        else:
            seg.append(t)


def main_():
    try:
        payload = json.loads(sys.stdin.read())
    except Exception:
        sys.exit(0)  # check_before_commit.py already fails closed on a bad payload
    if not isinstance(payload, dict):
        sys.exit(0)
    ti = payload.get("tool_input")
    if not isinstance(ti, dict):
        sys.exit(0)
    cmd = ti.get("command")
    if not isinstance(cmd, str) or not TOKEN_RE.search(cmd):
        sys.exit(0)
    cwd = ti.get("cwd") if isinstance(ti.get("cwd"), str) and ti.get("cwd") else payload.get("cwd")
    project = os.environ.get("CLAUDE_PROJECT_DIR") or os.getcwd()
    if not isinstance(cwd, str) or not cwd:
        cwd = project
    main = main_checkout(project)
    problems = []
    scan(cmd, State(cwd, {}), main, problems)
    if problems:
        tool, where, why = problems[0]
        block(
            "'" + tool + "' would build " + str(where) + " (main checkout " + main + "): " + why + ". "
            "Another checkout's crates overwrite a shared dir's artifacts (owner rule 'Shared build "
            "cache', AGENTS.md). In a linked worktree prefix the command with its own dir, "
            "CARGO_TARGET_DIR=~/cargo-target/<worktree folder name> (the base is in "
            ".claude/worktree-target-dir); in a scratch copy use CARGO_TARGET_DIR=<copy>/target.")
    sys.exit(0)


main_()
