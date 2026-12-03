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
    """The `-C` paths (joined, relative to cwd) of every `git ... commit` in
    `text`: one entry per commit, None when it names no -C."""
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
        return [paths]
    return []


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
                    return [[tokens[j + 1]]]
                j += 1
    return [[]]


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
targets = []
for paths in commits:
    t = target_of(paths)
    if t not in targets:
        targets.append(t)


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


for target in targets:
    if not os.path.isdir(target):
        block("cannot enter " + target + " to run 'just check'.")

    # Shared build cache (owner rule, 2026-11-23; made structural
    # 2026-12-01): a linked git worktree must never build a copy of the
    # workspace against the shared CARGO_TARGET_DIR (on 2026-12-01 a
    # `git -C <worktree> commit` did, and left stale xtask artifacts).
    # Manager's call: still run the gate there, but with that worktree's own
    # <worktree>/target, overriding any inherited value. The main checkout
    # keeps the inherited environment. If git cannot answer, behave as before.
    env = dict(os.environ)
    try:
        git_dir = git_path(target, "--git-dir")
        common_dir = git_path(target, "--git-common-dir")
        if git_dir and common_dir and git_dir != common_dir:
            env["CARGO_TARGET_DIR"] = os.path.join(os.path.realpath(target), "target")
    except OSError:
        pass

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
    if r.returncode != 0:
        sys.stderr.write("\n".join(r.stdout.splitlines()[-40:]) + "\n")
        block("'just check' is red in " + target + ". Fix it before committing (story 1.2 build hook).")
sys.exit(0)
