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
import functools
import json
import os
import re
import shlex
import signal
import subprocess
import sys

BUILD = {"cargo", "cargo-nextest", "nextest", "just", "rustc", "rustdoc"}
WRAPPERS = {"env", "command", "exec", "time", "nice", "nohup", "sudo", "builtin", "xargs"}
SHELLS = {"bash", "sh", "zsh"}
# Options of a wrapper that take the next word as their value.
WRAPPER_VALUE_OPTS = {
    "env": {"-u", "--unset", "-C", "--chdir", "-S", "--split-string", "-P"},
    "nice": {"-n", "--adjustment"},
    "sudo": {"-u", "--user", "-g", "--group", "-C", "-D", "--chdir", "-h", "--host", "-p", "--prompt", "-U",
             "-r", "-t"},
    "xargs": {"-I", "-L", "-n", "-P", "-s", "-d", "-E", "-a"},
    "time": {"-f", "-o"},
    "exec": {"-a"},
}
KEYWORDS = {"if", "then", "else", "elif", "do", "while", "until", "!", "{"}
SEPS = {";", "&&", "||", "|", "&", "|&"}
ASSIGN = re.compile(r"^[A-Za-z_][A-Za-z0-9_]*=")
TOKEN_RE = re.compile(r"\b(cargo|cargo-nextest|nextest|just|rustc|rustdoc)\b")
DEFAULT_SHARED = os.path.expanduser("~/cargo-target/agentic-manager")
# What counts as shared, the same in all three hooks (check_before_commit.py
# and .githooks/pre-commit too): the main checkout's dirs (the fixed default
# and the justfile's fallback), the old shared worktree dir (DR-326, replaced
# on 2026-12-15) and the inherited CARGO_TARGET_DIR. APFS ignores case, so
# paths and names are compared case-folded.
SHARED_DIRS = ("~/cargo-target/agentic-manager", "~/Library/Caches/agentic-manager/target",
               "~/cargo-target/agentic-worktrees")
RESERVED_NAMES = ("agentic-manager", "agentic-worktrees")
SAFE_NAME = re.compile(r"[A-Za-z0-9_-][A-Za-z0-9._-]*\Z")
CONFIG = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "worktree-target-dir")
UNKNOWN = None
# Seconds the hook may take before it blocks; the settings give it 30, and a
# hook past its timeout lets the command run.
DEADLINE = 15


def block(reason):
    sys.stderr.write("Blocked: " + reason + "\n")
    sys.exit(2)


def out_of_time(signum, frame):
    block("the build-folder check ran out of time (its own %d s deadline), so the command is blocked. Split "
          "it into shorter commands." % DEADLINE)


def rp(path):
    return os.path.realpath(path)


def fold(path):
    return path.casefold()


def git(args):
    """(exit code, stdout) of git; (1, "") when it cannot run."""
    try:
        r = subprocess.run(["git"] + args, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                           universal_newlines=True)
    except OSError:
        return 1, ""
    return r.returncode, r.stdout


def main_checkout(start):
    rc, out = git(["-C", start, "rev-parse", "--git-common-dir"])
    out = out.strip()
    if rc != 0 or not out:
        return rp(start)
    common = rp(os.path.join(start, out))
    if os.path.basename(common) == ".git":
        return os.path.dirname(common)
    return rp(start)


def inside(path, root):
    """`path` (made real) is `root` or inside it, ignoring case."""
    path = fold(rp(path))
    root = fold(root).rstrip("/")
    return path == root or path.startswith(root + "/")


@functools.lru_cache(maxsize=None)
def shared_paths():
    paths = {rp(DEFAULT_SHARED)}
    paths.update(rp(os.path.expanduser(p)) for p in SHARED_DIRS)
    inherited = os.environ.get("CARGO_TARGET_DIR")
    if inherited:
        paths.add(rp(inherited))
    return frozenset(paths)


def is_one_of_shared(real):
    return fold(real) in {fold(p) for p in shared_paths()}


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
    if "$" in value:
        return any(fold(p) in fold(value) for p in shared_paths())
    return is_one_of_shared(rp(os.path.join(cwd or os.getcwd(), value)))


@functools.lru_cache(maxsize=None)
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
    for shared in shared_paths():
        if inside(real, shared):
            return None, CONFIG + " names the shared target dir " + shared + " or a folder inside it"
    return real, None


def existing(path):
    p = rp(path)
    while not os.path.isdir(p):
        parent = os.path.dirname(p)
        if parent == p:
            return None
        p = parent
    return p


@functools.lru_cache(maxsize=None)
def git_info(folder):
    """(git dir, common dir, top) of the checkout holding `folder`, or None."""
    rc, out = git(["-C", folder, "rev-parse", "--git-dir", "--git-common-dir", "--show-toplevel"])
    lines = out.splitlines()
    if rc != 0 or len(lines) != 3:
        return None
    return rp(os.path.join(folder, lines[0])), rp(os.path.join(folder, lines[1])), rp(lines[2])


def worktree_of(path, main):
    """The top folder of the linked worktree of this repository that holds
    `path` (or its nearest existing parent), or None."""
    p = existing(path)
    info = git_info(p) if p else None
    if not info:
        return None
    git_dir, common, top = info
    if git_dir == common or common != os.path.join(main, ".git"):
        return None
    return top


@functools.lru_cache(maxsize=None)
def worktree_tops(main):
    rc, out = git(["-C", main, "worktree", "list", "--porcelain", "-z"])
    if rc != 0:
        return None
    return tuple(rp(f[len("worktree "):]) for f in out.split("\0") if f.startswith("worktree "))


def name_refusal(name, top, main):
    if not name or name.startswith(".") or not SAFE_NAME.match(name):
        return "the worktree folder name %r is unsafe for a build dir (only A-Z a-z 0-9 . _ -, no leading dot)" % name
    if fold(name).endswith(".lock"):
        return "the worktree folder name %r ends in .lock, a gate lock's name" % name
    if fold(name) in RESERVED_NAMES:
        return ("the worktree folder name %r is the main checkout's dir name or the old shared worktree dir's "
                "(ignoring case)" % name)
    tops = worktree_tops(main)
    if tops is None:
        return "git cannot list the worktrees of " + main
    for other in tops:
        if other != top and other != main and fold(os.path.basename(other)) == fold(name):
            return ("another worktree of this repository (%s) has the folder name %r, ignoring case, so they "
                    "would share one build dir" % (other, name))
    return None


def dir_refusal(path):
    """Why the build dir `path` cannot be used as it stands, or None: a
    symbolic link, something that is not a folder, or a folder holding a
    symbolic link at its top (cargo would build through it)."""
    if os.path.islink(path):
        return "the worktree build dir " + path + " is a symbolic link"
    if os.path.lexists(path) and not os.path.isdir(path):
        return "the worktree build dir " + path + " is not a folder"
    if os.path.isdir(path):
        try:
            for entry in os.scandir(path):
                if entry.is_symlink():
                    return "the worktree build dir " + path + " holds a symbolic link at its top: " + entry.name
        except OSError as e:
            return "cannot read the worktree build dir " + path + ": " + str(e)
    return None


@functools.lru_cache(maxsize=None)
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
    why = name_refusal(name, top, main)
    if why:
        return None, why
    path = os.path.join(base, name)
    why = dir_refusal(path)
    if why:
        return None, why
    if is_one_of_shared(rp(path)) or fold(os.path.dirname(rp(path))) != fold(base):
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
    if real is None and base is not None and fold(base) in fold(expand(value, cwd)):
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
            elif fold(resolve(value, st.cwd) or "") != fold(own):
                problems.append((cmd, d, "a linked worktree builds only with CARGO_TARGET_DIR=" + own +
                                 " (its own dir), not " + str(value)))
        elif d is not UNKNOWN and inside(d, main):
            continue
        else:
            why = foreign_dir(value, st.cwd)
            if why:
                where = d if d is not UNKNOWN else "a directory that cannot be resolved"
                problems.append((cmd, where, "outside the main checkout it never builds against " + why))


def wrapper_options(w, tokens, i, seg_env):
    """Skips the options (and their values) of the wrapper `w` from tokens[i];
    `env -i`/`-u NAME` drop variables and `env -C` changes the folder.
    Returns (next index, the folder is unknown)."""
    lost_cwd = False
    takes = WRAPPER_VALUE_OPTS.get(w, set())
    while i < len(tokens):
        t = tokens[i]
        if w == "env" and ASSIGN.match(t):
            name, _, val = t.partition("=")
            seg_env[name] = val
            i += 1
            continue
        if t == "--":
            i += 1
            break
        if not t.startswith("-") or t == "-" and w != "env":
            break
        if w == "env":
            # `-i` alone or in a cluster (`-iv`); a stray `i` in an attached
            # value only makes this stricter.
            if t in ("-", "--ignore-environment") or (not t.startswith("--") and "i" in t[1:]):
                # Nothing inherited survives: the dir is unset unless set again.
                seg_env.clear()
                seg_env["CARGO_TARGET_DIR"] = None
            if t.startswith("--unset="):
                seg_env[t[len("--unset="):]] = None
            elif t.startswith("-u") and len(t) > 2:
                seg_env[t[2:]] = None
            elif t in ("-u", "--unset") and i + 1 < len(tokens):
                seg_env[tokens[i + 1]] = None
            if t.startswith("--chdir") or t.startswith("-C"):
                lost_cwd = True
        if t in takes and i + 1 < len(tokens):
            i += 2
        else:
            i += 1
    return i, lost_cwd


def run_segment(tokens, st, main, problems):
    i = 0
    seg_env = {}
    # Shell keywords that lead a command: `then cargo test`, `do just check`.
    while i < len(tokens) and tokens[i] in KEYWORDS:
        i += 1
    while i < len(tokens) and ASSIGN.match(tokens[i]):
        name, _, val = tokens[i].partition("=")
        seg_env[name] = val
        i += 1
    if i >= len(tokens):
        st.env.update(seg_env)  # bare VAR=x sets it for the shell
        return
    lost_cwd = False
    while i < len(tokens) and os.path.basename(tokens[i]) in WRAPPERS:
        w = os.path.basename(tokens[i])
        i, lost = wrapper_options(w, tokens, i + 1, seg_env)
        lost_cwd = lost_cwd or lost
    if i >= len(tokens):
        return
    if lost_cwd:
        st = State(UNKNOWN, st.env)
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
    elif cmd in SHELLS:
        # `bash -c`, `bash -lc`, `sh -ec`: the text after the option cluster
        # that holds `c` is a command line of its own.
        for j, a in enumerate(args):
            if a.startswith("-") and not a.startswith("--") and "c" in a[1:]:
                if j + 1 < len(args):
                    sub = State(st.cwd, dict(st.env))
                    sub.env.update(seg_env)
                    scan(args[j + 1], sub, main, problems)
                break
            if not a.startswith("-") and not a.startswith("+"):
                break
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
    signal.signal(signal.SIGALRM, out_of_time)
    signal.alarm(DEADLINE)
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
