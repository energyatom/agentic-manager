# Claude Code PreToolUse hook logic (owner rule "Shared build cache", AGENTS.md;
# made structural 2026-12-03). Run by check-cargo-target.sh with `python3 -I`;
# payload (JSON) on stdin; exit 2 blocks and shows stderr to the agent, exit 0
# allows.
#
# Blocks a command that runs cargo, cargo-nextest, just, rustc or rustdoc when
# the directory (or --manifest-path) it builds is outside the main checkout and
# the effective CARGO_TARGET_DIR is the shared one (inline prefix, `export`,
# `--target-dir`, else the inherited environment; unset counts as shared because
# the justfile defaults to it). check_before_commit.py sets its own target in a
# linked worktree, so it never reaches here. The builders' one worktree dir
# (~/cargo-target/agentic-worktrees, DR-326) is not shared, so it is allowed;
# `~` and `$HOME` are expanded before the comparison. Unparseable text without a build
# tool token is allowed; with one, outside the main checkout, it is blocked.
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


def shared_paths():
    paths = {rp(DEFAULT_SHARED)}
    inherited = os.environ.get("CARGO_TARGET_DIR")
    if inherited:
        paths.add(rp(inherited))
    return paths


def is_shared(value, cwd):
    if not value:
        return True  # unset: the repo's justfile default is the shared dir
    base = cwd or os.getcwd()
    value = os.path.expanduser(value).replace("${PWD}", base).replace("$PWD", base)
    # `$HOME/...` names the same dir as `~/...` (DR-326: builders export
    # $HOME/cargo-target/agentic-worktrees; the shared dir by $HOME stays blocked).
    home = os.environ.get("HOME")
    if home:
        value = value.replace("${HOME}", home).replace("$HOME", home)
    shared = shared_paths()
    if "$" in value:
        return any(p in value for p in shared)
    return rp(os.path.join(base, value)) in shared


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
    outside = [d for d in dirs if d is UNKNOWN or not inside(d, main)]
    if not outside:
        return
    if "CARGO_TARGET_DIR" in env:
        value = env["CARGO_TARGET_DIR"]
    else:
        value = os.environ.get("CARGO_TARGET_DIR")
    if is_shared(value, st.cwd):
        where = outside[0] if outside[0] is not UNKNOWN else "an directory that cannot be resolved"
        problems.append((cmd, where))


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
        if TOKEN_RE.search(text) and (st.cwd is UNKNOWN or not inside(st.cwd, main)):
            if is_shared(st.env.get("CARGO_TARGET_DIR", os.environ.get("CARGO_TARGET_DIR")), st.cwd):
                problems.append(("a build command", st.cwd or "an unresolved directory"))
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
        tool, where = problems[0]
        block(
            "'" + tool + "' would build " + str(where) + ", outside the main checkout " + main +
            ", against the shared CARGO_TARGET_DIR. A copy's path crates overwrite this checkout's "
            "artifacts (owner rule 'Shared build cache', AGENTS.md). Prefix the command with its own "
            "build folder, for example CARGO_TARGET_DIR=<copy>/target cargo ... (<copy> is the folder "
            "you build in), or run it in the main checkout.")
    sys.exit(0)


main_()
