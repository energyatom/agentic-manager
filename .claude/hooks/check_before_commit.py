# Claude Code PreToolUse hook logic (story 1.2 build hook, R7; story 3.12
# made it parse the command); run by check-before-commit.sh with `python3 -I`.
# Reads the hook payload (JSON) on stdin. Exit 2 blocks the tool call and
# shows stderr to the agent; exit 0 lets it run.
#
# It gates a command on a green `just check` only when the command runs
# `git ... commit`: the command is tokenized with shlex, split into simple
# commands at `;`, `&`, `&&`, `||`, `|`, newlines, `(`, `)`, `$(` and
# backticks; env-var prefixes and wrappers (`env`, `command`, `exec`,
# `nohup`, `time`, `sudo`, `xargs`, `nice`, `timeout`) are skipped, and git's
# options before the subcommand (`-C <dir>`, `-c k=v`, `--git-dir`, ...)
# are read. `bash|sh|zsh|dash|ksh -c "<script>"` and `eval <words>` are
# parsed in turn. Words such as `gh run list --commit` or `git worktree` are
# not a commit (2026-12-03 false positives). Fail-closed: a command shlex
# cannot parse, one nested too deep, or a payload with no `command` string
# is gated whenever its text holds the words `git` and `commit`, as before.
# Exception (AGENTS.md "Documents-only worktrees"): no gate for a linked
# worktree when every `git commit` aimed at it carries `--no-verify`/`-n` and
# `git status` there lists only paths under docs/ or _bmad-output/.
# In a linked worktree the gate builds into the one worktree dir named in
# .claude/worktree-target-dir (DR-326); a missing, unreadable or shared one
# blocks the commit. The main checkout keeps the inherited environment.
# That worktree gate holds gate_lock.py's lock on the dir for the whole run;
# a held lock, or one that cannot be taken, blocks the commit at once.
import contextlib
import importlib.util
import json
import os
import re
import shlex
import subprocess
import sys


def block(reason):
    sys.stderr.write("Blocked: " + reason + "\n")
    sys.exit(2)


try:
    payload = json.loads(sys.stdin.read())
except Exception:
    block("the hook payload is not readable JSON, so this command cannot be checked for a git commit.")
if not isinstance(payload, dict):
    block("the hook payload is not a JSON object, so this command cannot be checked for a git commit.")

cwd = payload.get("cwd")
if not isinstance(cwd, str) or not cwd:
    cwd = os.environ.get("CLAUDE_PROJECT_DIR") or os.getcwd()


def words_match(text):
    return bool(re.search(r"\bgit\b", text) and re.search(r"\bcommit\b", text))


class Unparsed(Exception):
    """The command cannot be read; the caller falls back to the words."""


SEPARATORS = {";", "&", "&&", "||", "|", "|&", ";;", "\n", "(", ")", "`"}
SHELLS = {"bash", "sh", "zsh", "dash", "ksh"}
# Words that run the rest of the line as a command (their own options and,
# for `timeout`, its duration, are skipped).
WRAPPERS = {"env", "command", "builtin", "exec", "nohup", "time", "sudo", "xargs", "nice", "timeout",
            "!", "{", "}", "then", "do", "else", "elif", "if", "while", "until"}
# git's global options that take the next word as their value.
GIT_VALUE_OPTIONS = {"-C", "-c", "--git-dir", "--work-tree", "--namespace", "--config-env",
                     "--super-prefix", "--exec-path", "--list-cmds", "--attr-source"}
ASSIGNMENT = re.compile(r"^[A-Za-z_][A-Za-z0-9_]*=")
MAX_DEPTH = 6


def tokens_of(text):
    """shlex tokens of `text`, operators as their own tokens; newlines,
    `$(` and backticks outside quotes become separators."""
    # Backticks and `$(` open a command; mark them outside single quotes so
    # shlex keeps them apart. A backtick inside double quotes still runs.
    lex = shlex.shlex(text, posix=True, punctuation_chars=";&|()<>\n`")
    lex.whitespace = " \t\r"
    lex.whitespace_split = True
    lex.commenters = ""
    try:
        out = []
        for tok in lex:
            out.append(tok)
        return out
    except ValueError:
        raise Unparsed()


def split_commands(tokens):
    commands, current = [], []
    for tok in tokens:
        # A punctuation run such as `&&(` or `);` comes as one token.
        if tok and all(c in ";&|()\n`" for c in tok):
            if current:
                commands.append(current)
            current = []
            continue
        if tok in ("<", ">", ">>", "<<", "<<<", ">&", "<&", "&>", ">|", "<>"):
            current.append(tok)
            continue
        if tok.endswith("$"):
            # `$` directly before `(`: a command substitution starts there.
            tok = tok[:-1]
            if not tok:
                continue
        current.append(tok)
    if current:
        commands.append(current)
    return commands


def strip_redirections(words):
    out, skip = [], False
    for w in words:
        if skip:
            skip = False
            continue
        if re.match(r"^\d*(<|>|>>|<<|<<<|>&|<&|&>|>\||<>)$", w):
            skip = True
            continue
        out.append(w)
    return out


def commit_targets(text, depth=0):
    """(`-C` paths, has `--no-verify`) of every `git ... commit` in `text`:
    one entry per commit."""
    if depth > MAX_DEPTH:
        raise Unparsed()
    found = []
    text, bodies = split_heredocs(text)
    for line, body in bodies:
        # A here-document is data, unless a shell or eval reads it.
        try:
            words = shlex.split(line)
        except ValueError:
            words = line.split()
        if any(os.path.basename(w) in SHELLS or w in ("eval", "source", ".") for w in words):
            found.extend(commit_targets(body, depth + 1))
    for words in split_commands(tokens_of(text)):
        found.extend(commit_in(strip_redirections(words), depth))
        # A `$( … )` or backtick inside a quoted word still runs.
        for w in words:
            for inner in substitutions(w):
                found.extend(commit_targets(inner, depth + 1))
    return found


HEREDOC = re.compile(r"(?<!<)<<(?!<)(-?)\s*(['\"]?)([A-Za-z_][A-Za-z0-9_]*)\2")


def split_heredocs(text):
    """`text` with each here-document's body lines taken out, and the
    bodies, each with the line that opened it. A body whose end line never
    comes cannot be read (fail-closed)."""
    lines = text.split("\n")
    kept, bodies, i = [], [], 0
    while i < len(lines):
        line = lines[i]
        kept.append(line)
        i += 1
        for m in HEREDOC.finditer(line):
            dash, delim = m.group(1) == "-", m.group(3)
            body, ended = [], False
            while i < len(lines):
                body_line = lines[i]
                i += 1
                if (body_line.lstrip("\t") if dash else body_line) == delim:
                    ended = True
                    break
                body.append(body_line)
            # No end line: unreadable, unless nothing follows (a substitution
            # whose body the outer pass already took out).
            if not ended and any(b.strip() for b in body):
                raise Unparsed()
            bodies.append((line, "\n".join(body)))
    return "\n".join(kept), bodies


def substitutions(word):
    """The command text of each `$(` or backtick substitution left inside
    one (double-quoted) word; shlex leaves those whole."""
    out = []
    if "$(" in word:
        inner = word[word.index("$(") + 2:]
        out.append(inner[:-1] if inner.endswith(")") else inner)
    if word.count("`") >= 2:
        out.append(word.split("`")[1])
    return out


def commit_in(words, depth):
    i = 0
    # Assignments and wrappers before the command word.
    while i < len(words):
        w = words[i]
        if ASSIGNMENT.match(w):
            i += 1
            continue
        if w in WRAPPERS:
            name = w
            i += 1
            while i < len(words) and words[i].startswith("-"):
                opt = words[i]
                i += 1
                # Options with a value of their own.
                if name in ("sudo", "nice", "xargs", "env", "timeout") and opt in (
                        "-u", "-g", "-n", "-I", "-L", "-P", "-s", "-E", "-d", "-a", "-C", "-S", "-k", "-s"):
                    i += 1
            if name == "timeout" and i < len(words):
                i += 1  # the duration
            continue
        break
    if i >= len(words):
        return []
    cmd = os.path.basename(words[i])
    rest = words[i + 1:]
    if cmd in SHELLS:
        j = 0
        while j < len(rest):
            w = rest[j]
            if w.startswith("-") and not w.startswith("--") and "c" in w[1:]:
                if j + 1 < len(rest):
                    return commit_targets(rest[j + 1], depth + 1)
                return []
            if w in ("-o", "+o", "-O", "+O"):
                j += 2
                continue
            if not (w.startswith("-") or w.startswith("+")):
                break
            j += 1
        return []
    if cmd == "eval":
        return commit_targets(" ".join(rest), depth + 1)
    if cmd != "git":
        return []
    paths = []
    j = 0
    while j < len(rest):
        w = rest[j]
        if not w.startswith("-"):
            break
        name = w.split("=", 1)[0]
        if name in GIT_VALUE_OPTIONS and "=" not in w:
            if w == "-C" and j + 1 < len(rest):
                paths.append(rest[j + 1])
            j += 2
            continue
        j += 1
    if j < len(rest) and rest[j] == "commit":
        return [(paths, has_no_verify(rest[j + 1:]))]
    return []


# `git commit` options whose value is the next word (when not attached).
COMMIT_LONG_VALUE = {"--message", "--file", "--author", "--date", "--template", "--reuse-message",
                     "--reedit-message", "--fixup", "--squash", "--cleanup", "--trailer",
                     "--pathspec-from-file", "--gpg-sign"}
COMMIT_SHORT_VALUE = set("mFCctS")


def has_no_verify(args):
    """True when the commit's own options carry `--no-verify` or `-n` (also
    inside a short cluster such as `-anm`); option values are skipped, so a
    message of `-n` does not count. Anything else is False (fail-closed)."""
    found, i = False, 0
    while i < len(args):
        w = args[i]
        i += 1
        if w == "--":
            break
        if w == "--no-verify":
            found = True
        elif w == "--verify":
            found = False
        elif w.startswith("--"):
            if w in COMMIT_LONG_VALUE:
                i += 1
        elif w.startswith("-") and len(w) > 1:
            for k, c in enumerate(w[1:], 1):
                if c == "n":
                    found = True
                elif c in COMMIT_SHORT_VALUE:
                    if k == len(w) - 1:
                        i += 1  # the value is the next word
                    break
    return found


DOC_ROOTS = ("docs/", "_bmad-output/")


def documents_only(target):
    """True only when `git status` lists at least one path and every path
    (both sides of a rename) is a plain relative path under docs/ or
    _bmad-output/. Any doubt is False."""
    try:
        r = subprocess.run(
            ["git", "-C", target, "status", "--porcelain", "-uall", "-z"],
            stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, universal_newlines=True)
    except OSError:
        return False
    if r.returncode != 0 or not r.stdout:
        return False
    entries = r.stdout.split("\0")
    if entries and entries[-1] == "":
        entries.pop()
    paths, i = [], 0
    while i < len(entries):
        e = entries[i]
        i += 1
        if len(e) < 4 or e[2] != " ":
            return False
        code = e[:2]
        if "U" in code or code in ("AA", "DD"):
            return False
        paths.append(e[3:])
        if "R" in code or "C" in code:
            if i >= len(entries):
                return False
            paths.append(entries[i])
            i += 1
    if not paths:
        return False
    for path in paths:
        if (not path.startswith(DOC_ROOTS) or any(c in path for c in '"\\\n\r')
                or any(part in ("", ".", "..") for part in path.split("/"))):
            return False
    return True


def target_of(paths):
    if not paths:
        return cwd
    path = cwd
    for p in paths:
        path = os.path.join(path, p)
    try:
        r = subprocess.run(
            ["git", "-C", path, "rev-parse", "--show-toplevel"],
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            universal_newlines=True,
        )
        if r.returncode == 0 and r.stdout.strip():
            return r.stdout.strip()
    except OSError:
        pass
    return path


def legacy_targets(texts):
    """The word match of story 1.2, kept for what cannot be parsed: the
    `-C` path after any `git` word, else the cwd."""
    for s in texts:
        try:
            tokens = shlex.split(s)
        except ValueError:
            tokens = s.split()
        for i, tok in enumerate(tokens):
            if os.path.basename(tok) != "git":
                continue
            j = i + 1
            while j < len(tokens) and tokens[j].startswith("-"):
                if tokens[j] == "-C" and j + 1 < len(tokens):
                    return [([tokens[j + 1]], False)]
                j += 1
    return [([], False)]


tool_input = payload.get("tool_input")
command = tool_input.get("command") if isinstance(tool_input, dict) else None

if isinstance(command, str):
    try:
        commits = commit_targets(command)
    except (Unparsed, RecursionError):
        commits = legacy_targets([command]) if words_match(command) else []
else:
    strings = []

    def collect(value):
        if isinstance(value, str):
            strings.append(value)
        elif isinstance(value, dict):
            for v in value.values():
                collect(v)
        elif isinstance(value, list):
            for v in value:
                collect(v)

    collect(tool_input)
    if not strings:
        block("the hook payload has no tool_input text, so this command cannot be checked for a git commit.")
    commits = legacy_targets(strings) if any(words_match(s) for s in strings) else []

if not commits:
    sys.exit(0)

# One gate per tree; most commands commit once.
targets, all_no_verify = [], {}
for paths, no_verify in commits:
    t = target_of(paths)
    if t not in targets:
        targets.append(t)
    all_no_verify[t] = all_no_verify.get(t, True) and no_verify


def git_path(target, flag):
    r = subprocess.run(
        ["git", "-C", target, "rev-parse", flag],
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
        universal_newlines=True,
    )
    if r.returncode != 0 or not r.stdout.strip():
        return None
    return os.path.realpath(os.path.join(target, r.stdout.strip()))


# DR-326 (owner, 2026-12-12): the one build dir of every linked worktree's
# gate, named in .claude/worktree-target-dir (one line; a leading `~/` is
# $HOME), the file .githooks/pre-commit reads too. It must never be the main
# checkout's shared dir: the fixed default, the justfile's fallback or the
# CARGO_TARGET_DIR this hook inherits.
WORKTREE_CONFIG = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))),
                               "worktree-target-dir")
SHARED_DIRS = ("~/cargo-target/agentic-manager", "~/Library/Caches/agentic-manager/target")


def worktree_target_dir():
    """(dir, None), or (None, why it is refused)."""
    try:
        with open(WORKTREE_CONFIG) as f:
            value = f.read().strip()
    except (OSError, UnicodeDecodeError):
        return None, "cannot read " + WORKTREE_CONFIG
    if not value:
        return None, WORKTREE_CONFIG + " is empty"
    if "\n" in value or "\r" in value:
        return None, WORKTREE_CONFIG + " holds more than one line"
    if value == "~" or value.startswith("~/"):
        home = os.environ.get("HOME")
        if not home:
            return None, "HOME is not set, so " + WORKTREE_CONFIG + " cannot be read"
        value = home + value[1:]
    if not os.path.isabs(value):
        return None, WORKTREE_CONFIG + " does not name an absolute path"
    if any(part in (".", "..") for part in value.split("/")):
        return None, WORKTREE_CONFIG + " holds a '.' or '..' part"
    shared = {os.path.realpath(os.path.expanduser(p)) for p in SHARED_DIRS}
    inherited = os.environ.get("CARGO_TARGET_DIR")
    if inherited:
        shared.add(os.path.realpath(inherited))
    if os.path.realpath(value) in shared:
        return None, WORKTREE_CONFIG + " names the shared target dir " + os.path.realpath(value)
    if os.path.realpath(value) == "/":
        return None, WORKTREE_CONFIG + " names the root folder"
    return value, None


def load_gate_lock():
    """gate_lock.py beside this file; loaded by path, as `-I` keeps this
    folder off sys.path."""
    sys.dont_write_bytecode = True
    path = os.path.join(os.path.dirname(os.path.abspath(__file__)), "gate_lock.py")
    spec = importlib.util.spec_from_file_location("gate_lock", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


for target in targets:
    if not os.path.isdir(target):
        block("cannot enter " + target + " to run 'just check'.")

    # Shared build cache (owner rule, 2026-11-23; made structural
    # 2026-12-01): a linked git worktree must never build a copy of the
    # workspace against the shared CARGO_TARGET_DIR (on 2026-12-01 a
    # `git -C <worktree> commit` did, and left stale xtask artifacts).
    # Manager's call: still run the gate there, overriding any inherited
    # value; since DR-326 (owner, 2026-12-12) with the one worktree dir that
    # .claude/worktree-target-dir names, shared by every builder worktree
    # (one builder at a time). The main checkout keeps the inherited
    # environment. If git cannot answer, behave as before.
    env = dict(os.environ)
    lock = contextlib.nullcontext()  # the main checkout takes no lock
    try:
        git_dir = git_path(target, "--git-dir")
        common_dir = git_path(target, "--git-common-dir")
        linked = bool(git_dir and common_dir and git_dir != common_dir)
    except OSError:
        linked = False
    if linked:
        # Documents-only worktree commit with --no-verify on every commit
        # aimed here (AGENTS.md, 2026-11-24): the git pre-commit hook skips
        # `just check` for it, so this hook does too. The status is read now
        # (this runs before the command, so a `git add` in the same command
        # has not happened yet).
        if all_no_verify.get(target) and documents_only(target):
            continue
        wtd, why = worktree_target_dir()
        if why:
            block("this commit's gate would build the worktree " + target + " but " + why +
                  " (DR-326: one worktree build dir, never the shared one). Commit refused.")
        env["CARGO_TARGET_DIR"] = wtd
        # Any error must block: an uncaught one would exit 1, which lets the
        # command run.
        try:
            lock = load_gate_lock().held(wtd)
            lock.__enter__()
        except Exception as e:
            reason = str(e)
            if not reason.startswith(("another gate", "cannot lock")):
                reason = "cannot lock the worktree target dir: " + reason
            block(reason + ". Commit refused.")

    try:
        r = subprocess.run(
            ["just", "check"],
            cwd=target,
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            universal_newlines=True,
        )
    except OSError:
        block("'just' is not installed, so 'just check' cannot prove this commit green.")
    finally:
        lock.__exit__(None, None, None)
    if r.returncode != 0:
        sys.stderr.write("\n".join(r.stdout.splitlines()[-40:]) + "\n")
        block("'just check' is red in " + target + ". Fix it before committing (story 1.2 build hook).")
sys.exit(0)
