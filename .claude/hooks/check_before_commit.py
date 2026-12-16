# Claude Code PreToolUse hook logic (story 1.2 build hook, R7; story 3.12
# made it parse the command); run by check-before-commit.sh with `python3 -I`.
# Reads the hook payload (JSON) on stdin. Exit 2 blocks the tool call and
# shows stderr to the agent; exit 0 lets it run.
#
# Owner, 2026-12-13: the slow `just check` runs only in git's pre-commit hook
# (.githooks/pre-commit). This hook never builds; it makes only instant checks
# (a few git reads, all under DEADLINE seconds) so that every commit an agent
# makes reaches that gate: a Mac sleep made the old in-hook `just check` pass
# the harness timeout, and a timed-out hook lets the command run.
#
# DR-347 (owner, 2026-12-15): a commit is what runs `git commit`, never the
# words. A small shell lexer (Lexer) reads quotes, escapes, `$...`
# expansions, `$(...)`, backticks, `<(...)`, here-documents and here-strings,
# comments and operators; a walker (analyze) finds each simple command and how
# deeply it is nested (substitutions, subshells, groups, functions, if and
# loop bodies). Prefixes and wrappers (`env`, `command`, `exec`, `nohup`,
# `time`, `sudo`, `xargs`, `nice`, `timeout`) are skipped and git's options
# before the subcommand (`-C <dir>`, `-c k=v`, `--git-dir`, ...) read; `sh -c`,
# `eval`, `trap`, a shell reading a here-document or here-string, `find
# -exec`, `git rebase --exec` and `git submodule foreach` are walked in turn.
# Quoted text, here-document bodies, file arguments and other programs' words
# are data. `git commit --dry-run` makes no commit. Whatever could run a commit
# the hook cannot see is refused (HIDDEN): a program, git subcommand or option
# named by an expansion; another program running git (`caffeinate git ...`); a
# shell reading a pipe; code an interpreter runs (`python -c`, a file, stdin)
# or a script file run by a shell, `source`, a path, `just` or `make` (DR-360)
# that names git and commit, unless it is the main checkout's committed copy,
# or that cannot be found or is written by the same command; a function named
# git. A command it cannot lex (unclosed quotes, `case`, an unended
# here-document) is refused when it names git or commit at all (UNREAD).
# DR-372 A-C (2026-12-16): also refused, whatever the command runs, a
# start-up variable (STARTUP_ENV: `BASH_ENV`, `PS4`, `LD_PRELOAD`, ...), a gh
# alias or extension made or run, and `gh config set` of a program key;
# `gh repo fork -- <args>` is checked as git clone (gh_in). Review round 2:
# names are read after quotes resolve (`export "BASH_ENV=x"`); osascript,
# automator, `shortcuts run` and `open` of a terminal app or runnable file
# are refused; an unparsable command's words are read as scripts.
#
# Review round 2 (2026-12-13) made it an allow-list: a commit is accepted only
# in plain form (see PLAIN below) from the Bash tool, at the top level, with no
# expansion outside single quotes (one double-quoted `"$(cat <<'EOF' ...)"`
# message excepted), known full option names, and only author, committer or
# GIT_EDITOR=true settings before it; never from the terminal tool, never
# through a `!` alias or help.autocorrect. A hard SIGALRM stops it at DEADLINE.
# A commit is also refused when:
# - the hook cannot place it in a linked worktree (unreadable command, `cd`
#   without an absolute `git -C`, `--git-dir`, `GIT_DIR=`, a substitution in
#   place of git's folder or subcommand, a terminal tool commit without an
#   absolute `git -C`), or it is in the main checkout (owner, 2026-12-13);
# - anything else runs beside it, other than `git add`, read-only git commands
#   (READ_ONLY_GIT, `branch --list`, `config --get`, ...; DR-347), `echo`,
#   `printf`, `cat` and `true`, or output goes to a file: the gate runs
#   while the command runs, so a neighbour could change what it gates;
# - it sets config or environment that can skip git's hooks or change which
#   hooks run (`-c core.hooksPath=`, `--config-env`, `include.*`,
#   `GIT_CONFIG_*`, other `GIT_*` but the author, committer, editor and pager
#   ones, `HOME=`, `XDG_CONFIG_HOME=`, `env -i`/`-u`, `--exec-path`);
# - git's pre-commit is not installed: the effective core.hooksPath of the
#   target must resolve to the .githooks of that worktree or of the main
#   checkout, its pre-commit must be an executable file, and that pre-commit,
#   the gate_lock.py, plan_gate.py (DR-360) and worktree-target-dir beside it
#   must equal the main checkout's committed ones (a stale or edited copy would
#   gate nothing);
# - it skips git's hooks (`--no-verify`, `-n` in any cluster, any unique
#   prefix of `--no-verify`) unless every file it could take in is a document:
#   all of `git status` (staged, unstaged and untracked: `-a`, pathspecs,
#   `--include`/`--only` and an earlier `git add` take only from these), plus
#   the replaced commit's files for `--amend`, under docs/ or _bmad-output/,
#   and no `git add -f` or `git -c ... add` (which can take in ignored files)
#   in the command (AGENTS.md "Documents-only worktrees");
# - for a commit that git's pre-commit will gate: the worktree's own build dir
#   (owner, 2026-12-15: <base>/<worktree folder name>, the base named in
#   .claude/worktree-target-dir) cannot be made (base missing, unreadable,
#   shared or inside the repository; an unsafe folder name; a symbolic link;
#   the main checkout's dir), gate_lock.py's lock on it is held or cannot be
#   taken (a non-blocking probe, released at once), or its disk has less than
#   50 GB free.
# Fail-closed: any uncaught exception, or a git read past the deadline, exits
# 2, never 1 (which would let the command run).
import importlib.util
import json
import os
import re
import shlex
import shutil
import signal
import stat
import subprocess
import sys
import time

# Seconds the whole hook may take before it refuses; .claude/settings.json
# gives the harness timeout as a multiple of this.
DEADLINE = 60
START = time.monotonic()


def block(reason):
    sys.stderr.write("Blocked: " + reason + "\n")
    sys.exit(2)


def block_on_error(kind, value, traceback):
    try:
        sys.stderr.write("Blocked: the commit hook failed (%s: %s), so this command cannot be checked.\n"
                         % (kind.__name__, value))
        sys.stderr.flush()
    finally:
        os._exit(2)


sys.excepthook = block_on_error


def out_of_time(signum, frame):
    # Review round 2 (M2): a hard stop that no blocking read survives.
    try:
        sys.stderr.write("Blocked: the commit hook ran out of its %d s, so this commit cannot be checked. "
                         "Commit refused.\n" % DEADLINE)
        sys.stderr.flush()
    finally:
        os._exit(2)


signal.signal(signal.SIGALRM, out_of_time)
signal.alarm(DEADLINE)


def read_regular(path):
    """The bytes of `path`, or None unless it is a regular file (a FIFO or a
    device would block)."""
    try:
        if not stat.S_ISREG(os.stat(path).st_mode):
            return None
        with open(path, "rb") as f:
            return f.read()
    except OSError:
        return None

try:
    payload = json.loads(sys.stdin.read())
except Exception:
    block("the hook payload is not readable JSON, so this command cannot be checked for a git commit.")
if not isinstance(payload, dict):
    block("the hook payload is not a JSON object, so this command cannot be checked for a git commit.")

cwd = payload.get("cwd")
if not isinstance(cwd, str) or not cwd:
    cwd = os.environ.get("CLAUDE_PROJECT_DIR") or os.getcwd()


def run_git(args, text=True):
    """`git <args>` with no stdin, inside what is left of the deadline:
    (returncode, stdout). Past the deadline the hook refuses."""
    left = DEADLINE - (time.monotonic() - START)
    if left <= 0:
        block("the commit hook ran out of its %d s, so this commit cannot be checked. Commit refused." % DEADLINE)
    try:
        r = subprocess.run(["git"] + args, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                           stderr=subprocess.DEVNULL, timeout=left)
    except subprocess.TimeoutExpired:
        block("a git read took longer than the hook's %d s, so this commit cannot be checked. Commit refused."
              % DEADLINE)
    out = r.stdout.decode("utf-8", "surrogateescape") if text else r.stdout
    return r.returncode, out


def mentions(text):
    """True when `text` may spell git and commit: both words once case,
    quotes, spaces and punctuation are dropped (`'com''mit'`, `"g"+"it"`).
    Used only where the hook does not parse: code an interpreter runs,
    script files, config values."""
    flat = re.sub(r"[^a-z0-9]", "", text.lower())
    return "git" in flat and "commit" in flat


class Unparsed(Exception):
    """The command cannot be read with certainty."""


# DR-347 (owner, 2026-12-15): a small shell lexer and walker in place of
# shlex and word matching. A Word's text is its value after quote removal or,
# when it holds an expansion, its source text (so a `$` stays visible).
class Word(str):
    pass


def new_word(value, raw, dynamic, runs):
    w = Word(raw if dynamic else value)
    w.raw, w.dynamic, w.runs = raw, dynamic, runs
    return w


OPERATORS = sorted(("&&", "||", ";;&", ";;", ";&", "|&", "<<<", "<<-", "<<", ">>", "&>>", "&>", ">&", "<&", ">|",
                    "<>", ";", "&", "|", "(", ")", "<", ">"), key=len, reverse=True)
REDIRECTS = {"<", ">", ">>", "<<<", ">&", "<&", "&>", "&>>", ">|", "<>"}
WRITE_OPS = {">", ">>", ">&", "&>", "&>>", ">|", "<>"}
COMMAND_START = {"then", "do", "else", "elif", "if", "while", "until", "{", "!", "time"}
GLOB_OR_BRACE = re.compile(r"[*?]|\[.*\]|\{[^{}]*(,|\.\.)[^{}]*\}")


def starts_command(toks):
    if not toks:
        return True
    kind, value = toks[-1][0], toks[-1][1]
    if kind == "op":
        return value not in REDIRECTS
    return kind == "word" and value.raw in COMMAND_START


class Lexer:
    """Tokens of shell text: ("op", text), ("word", Word) and ("heredoc",
    op, info) with info's body read at the next newline. `features` lists
    the expansions outside single quotes (the plain-form check)."""

    def __init__(self, text, at=0):
        self.s, self.i = text, at
        self.features = []
        self.pending = []

    def feature(self, why):
        self.features.append(why)

    def all(self):
        toks = self.lex()
        if self.pending:
            raise Unparsed()
        return toks

    def lex(self, closing=False):
        """Tokens to the end, or (closing) to the `)` that ends a `$(`,
        `<(` or `>(`."""
        s, toks, depth = self.s, [], 0
        while True:
            if self.i >= len(s):
                if closing or self.pending:
                    raise Unparsed()
                return toks
            c = s[self.i]
            if c in " \t\r":
                self.i += 1
            elif s.startswith("\\\n", self.i):
                self.i += 2
            elif c == "#":
                end = s.find("\n", self.i)
                self.i = len(s) if end < 0 else end
            elif c == "\n":
                self.i += 1
                toks.append(("op", "\n"))
                self.read_bodies()
            elif c in ";&|()<>" and not (c in "<>" and s.startswith("(", self.i + 1)):
                op = next(o for o in OPERATORS if s.startswith(o, self.i))
                self.i += len(op)
                if op == "(":
                    depth += 1
                elif op == ")":
                    if closing and depth == 0:
                        if self.pending:
                            raise Unparsed()
                        return toks
                    depth -= 1
                if op in ("<<", "<<-"):
                    toks.append(self.heredoc(op))
                else:
                    toks.append(("op", op))
            else:
                w = self.word()
                if w.raw.isdigit() and s[self.i:self.i + 1] in ("<", ">"):
                    continue  # a file descriptor number: `2>&1`
                if w.raw in ("case", "esac", "select") and starts_command(toks):
                    raise Unparsed()
                toks.append(("word", w))

    def heredoc(self, op):
        while self.s[self.i:self.i + 1] in (" ", "\t"):
            self.i += 1
        delim = self.word()
        if delim.dynamic or not delim:
            raise Unparsed()
        info = {"delim": str(delim), "strip": op == "<<-", "body": None, "runs": [],
                "quoted": any(ch in delim.raw for ch in "'\"\\")}
        self.pending.append(info)
        return ("heredoc", op, info)

    def read_bodies(self):
        s = self.s
        for info in self.pending:
            lines = []
            while True:
                if self.i >= len(s):
                    raise Unparsed()
                end = s.find("\n", self.i)
                line = s[self.i:] if end < 0 else s[self.i:end]
                self.i = len(s) if end < 0 else end + 1
                if (line.lstrip("\t") if info["strip"] else line) == info["delim"]:
                    break
                lines.append(line)
            info["body"] = "\n".join(lines)
            if not info["quoted"]:
                # An unquoted end word: the body's $ and backticks expand.
                body = Lexer(info["body"])
                body.quoted(info["runs"], end=None)
                if body.features:
                    self.feature("a here-document with an unquoted end word holding $ or a backtick")
        self.pending = []

    def word(self):
        s, start, parts, dynamic, runs, bare = self.s, self.i, [], False, [], []
        while self.i < len(s):
            c = s[self.i]
            if c in "<>" and s.startswith("(", self.i + 1):
                self.i += 2
                runs.append(self.sub().lex(closing=True))
                self.i = self.last.i
                self.feature("a process substitution")
                dynamic = True
            elif c in " \t\r\n;&|()<>":
                break
            elif c == "'":
                end = s.find("'", self.i + 1)
                if end < 0:
                    raise Unparsed()
                parts.append(s[self.i + 1:end])
                self.i = end + 1
            elif c == '"':
                self.i += 1
                text, d = self.quoted(runs)
                parts.append(text)
                dynamic = dynamic or d
            elif c == "\\":
                if s.startswith("\\\n", self.i):
                    self.i += 2
                else:
                    parts.append(s[self.i + 1:self.i + 2])
                    self.i += 2
            elif c == "$":
                if self.dollar(runs, False):
                    dynamic = True
                else:
                    parts.append("$")
            elif c == "`":
                self.backtick(runs)
                dynamic = True
            else:
                if c in "*?[{}":
                    self.feature("a " + c)
                parts.append(c)
                bare.append(c)
                self.i += 1
        # Unquoted glob or brace expansion (`gi?`, `{git,}`) changes the word.
        if GLOB_OR_BRACE.search("".join(bare)):
            dynamic = True
        return new_word("".join(parts), s[start:self.i], dynamic, runs)

    def sub(self):
        self.last = Lexer(self.s, self.i)
        return self.last

    def quoted(self, runs, end='"'):
        """Double-quoted text (or, with end None, an unquoted here-document
        body) from here: (its value, whether it holds an expansion)."""
        s, parts, dynamic = self.s, [], False
        while True:
            if self.i >= len(s):
                if end is None:
                    return "".join(parts), dynamic
                raise Unparsed()
            c = s[self.i]
            if c == end:
                self.i += 1
                return "".join(parts), dynamic
            if c == "\\":
                n = s[self.i + 1:self.i + 2]
                if n == "\n":
                    self.i += 2
                elif n in ("$", "`", "\\") or (n == '"' and end):
                    parts.append(n)
                    self.i += 2
                else:
                    parts.append("\\")
                    self.i += 1
            elif c == "$":
                if self.dollar(runs, True):
                    dynamic = True
                else:
                    parts.append("$")
            elif c == "`":
                self.backtick(runs)
                dynamic = True
            else:
                parts.append(c)
                self.i += 1

    def dollar(self, runs, in_quotes):
        """Reads the expansion at a `$`: True, or False for a literal `$`."""
        s, i = self.s, self.i
        nxt = s[i + 1:i + 2]
        self.feature("a $ expansion")
        if nxt == "'" and not in_quotes:
            j = i + 2
            while j < len(s) and s[j] != "'":
                j += 2 if s[j] == "\\" else 1
            if j >= len(s):
                raise Unparsed()
            self.i = j + 1
            return True
        if nxt == '"' and not in_quotes:
            self.i += 2
            self.quoted(runs)
            return True
        if s.startswith("$((", i):
            j, depth = i + 3, 2
            while j < len(s) and depth:
                depth += {"(": 1, ")": -1}.get(s[j], 0)
                j += 1
            if depth or "$(" in s[i + 3:j] or "`" in s[i + 3:j]:
                raise Unparsed()
            self.i = j
            return True
        if nxt == "(":
            self.features.pop()
            self.i += 2
            toks = self.sub().lex(closing=True)
            self.i = self.last.i
            runs.append(toks)
            # The one substitution the plain form allows: a double-quoted
            # `"$(cat <<'EOF' ... EOF)"` message.
            if not (in_quotes and cat_heredoc(toks) and not self.last.features):
                self.feature("a $ expansion")
            return True
        if nxt == "{":
            self.i += 2
            while True:
                if self.i >= len(s):
                    raise Unparsed()
                c = s[self.i]
                if c == "}":
                    self.i += 1
                    return True
                if c == "\\":
                    self.i += 2
                elif c == "'" and not in_quotes:
                    end = s.find("'", self.i + 1)
                    if end < 0:
                        raise Unparsed()
                    self.i = end + 1
                elif c == '"':
                    self.i += 1
                    self.quoted(runs)
                elif c == "$":
                    self.dollar(runs, True)
                elif c == "`":
                    self.backtick(runs)
                else:
                    self.i += 1
        if nxt.isdigit() or nxt in ("@", "*", "#", "?", "$", "!", "-"):
            self.i += 2
            return True
        m = re.compile(r"[A-Za-z_][A-Za-z0-9_]*").match(s, i + 1)
        if m:
            self.i = m.end()
            return True
        self.i += 1
        return False

    def backtick(self, runs):
        s, j, buf = self.s, self.i + 1, []
        while j < len(s) and s[j] != "`":
            if s[j] == "\\" and s[j + 1:j + 2] in ("$", "`", "\\"):
                buf.append(s[j + 1])
                j += 2
            else:
                buf.append(s[j])
                j += 1
        if j >= len(s):
            raise Unparsed()
        self.i = j + 1
        self.feature("a backtick")
        runs.append(Lexer("".join(buf)).all())


def cat_heredoc(toks):
    """`toks` is one `cat` reading a quoted here-document, nothing else
    (redirections aside)."""
    words = [t[1] for t in toks if t[0] == "word"]
    docs = [t for t in toks if t[0] == "heredoc"]
    ops = [t[1] for t in toks if t[0] == "op"]
    redirects = sum(1 for o in ops if o in REDIRECTS)
    return (bool(words) and words[0].raw == "cat" and bool(docs) and all(d[2]["quoted"] for d in docs)
            and len(words) == 1 + redirects and all(o in REDIRECTS or o == "\n" for o in ops))


def lex(text):
    return Lexer(text).all()


class Seen:
    """What the walk found."""

    def __init__(self, dirs):
        self.commits = []  # (`-C` paths, commit flags) of each commit
        self.moved = []  # not empty: the command changes folder
        self.redirected = []  # not empty: the command points git at another repository
        self.hidden = []  # what may commit where the hook cannot see
        self.skipping = []  # config or environment that can skip git's hooks
        self.neighbours = []  # commands that may not run beside a commit
        self.writes = []  # output redirected to a file
        self.written = set()  # names of the files written
        self.scripts = []  # names of the script files run
        self.forced_adds = []  # `git add` forms that can take in ignored files
        self.not_plain = []  # why a commit command is not in the accepted plain form
        self.dirs = dirs  # folders the command may be in; None: cannot tell
        self.env = {}  # variables the command sets, with their values
        self.risky = []  # config or variables that make any git command run a program


S = Seen({cwd})
MAX_DEPTH = 8


def may_commit(run, text=""):
    """True when `run()`, walked on its own, finds a commit, something hidden,
    or config or variables that change what git runs (or, unreadable, `text`
    mentions git and commit). Variables it sets are kept (review round 2)."""
    global S
    outer = S
    S = Seen(outer.dirs)
    S.env = dict(outer.env)
    try:
        run()
        inner = S
    except Unparsed:
        return mentions(text)
    finally:
        S = outer
    outer.env.update(inner.env)
    outer.risky += inner.risky
    return bool(inner.commits or inner.hidden or inner.risky or inner.skipping or inner.redirected)


KEYWORDS = {"{", "}", "if", "then", "else", "elif", "fi", "while", "until", "do", "done", "for", "!", "function"}
OPENERS = {"{": "}", "if": "fi", "while": "done", "until": "done", "for": "done"}


def analyze(toks, depth):
    """Walks tokens: each simple command, at what depth (substitutions,
    subshells, groups, function bodies and loop or if bodies are nested)."""
    if depth > MAX_DEPTH:
        raise Unparsed()
    stack, words, redirs, piped, header = [], [], [], False, False
    k = 0

    def flush(next_piped):
        nonlocal words, redirs, piped
        if words or redirs:
            simple(words, redirs, depth + len(stack), piped)
        words, redirs, piped = [], [], next_piped

    while k < len(toks):
        kind, value = toks[k][0], toks[k][1]
        k += 1
        if kind == "heredoc":
            redirs.append(toks[k - 1])
            continue
        if kind == "op":
            if value in REDIRECTS:
                if k >= len(toks) or toks[k][0] != "word":
                    raise Unparsed()
                redirs.append(("redir", value, toks[k][1]))
                k += 1
            elif value == "(":
                if header:
                    raise Unparsed()
                if len(words) == 1 and not redirs and toks[k:k + 1] == [("op", ")")]:
                    define(words[0])
                    words = []
                    k += 1
                    continue
                if words:
                    raise Unparsed()
                flush(False)
                stack.append("(")
            elif value == ")":
                flush(False)
                if not stack or stack.pop() != "(":
                    raise Unparsed()
            else:
                flush(value in ("|", "|&"))
                header = False
            continue
        if header:
            for t in value.runs:
                analyze(t, depth + len(stack) + 1)
            continue
        if not words and not redirs and not value.dynamic and value.raw in KEYWORDS:
            kw = value.raw
            if kw in OPENERS:
                stack.append(kw)
                header = kw == "for"
            elif kw in ("}", "fi", "done"):
                if not stack or OPENERS.get(stack.pop()) != kw:
                    raise Unparsed()
            elif kw == "function":
                if k >= len(toks) or toks[k][0] != "word":
                    raise Unparsed()
                define(toks[k][1])
                k += 1
                if toks[k:k + 2] == [("op", "("), ("op", ")")]:
                    k += 2
            continue
        words.append(value)
    flush(False)
    if stack:
        raise Unparsed()


def define(name):
    """A shell function: its body is walked where it stands (nested)."""
    S.neighbours.append("a function definition")
    if name.dynamic or os.path.basename(name).casefold() in ("git", "git-commit") or name in WRAPPERS \
            or name in SHELLS or name in ("cd", "eval", "source", "."):
        S.hidden.append("a shell function named %s" % name.raw)


def simple(words, redirs, depth, piped):
    """One simple command: its substitutions run first, then the command."""
    for w in words:
        for t in w.runs:
            analyze(t, depth + 1)
    stdin = ("pipe", None) if piped else None
    for r in redirs:
        if r[0] == "heredoc":
            for t in r[2]["runs"]:
                analyze(t, depth + 1)
            stdin = ("text", r[2]["body"])
            continue
        op, target = r[1], r[2]
        for t in target.runs:
            analyze(t, depth + 1)
        if op == "<<<":
            stdin = ("text", target)
        elif op == "<":
            stdin = ("file", target)
        elif op in WRITE_OPS and not (target == "/dev/null" or (op in (">&",) and (target.isdigit() or target == "-"))):
            S.writes.append(op + " " + target)
            S.written.add(os.path.basename(target))
    if words:
        commit_in(words, depth, stdin)


SHELLS = {"bash", "sh", "zsh", "dash", "ksh"}
# Long shell options that take no value; any other is refused.
SHELL_LONG = {"--norc", "--noprofile", "--login", "--posix", "--restricted", "--verbose", "--noediting", "--help",
              "--version"}
# Words that run the rest of the line as a command (their own options and,
# for `timeout`, its duration, are skipped).
WRAPPERS = {"env", "command", "builtin", "exec", "nohup", "time", "sudo", "xargs", "nice", "timeout", "!",
            "noglob", "nocorrect"}
# Wrappers that change what the commit is given (xargs adds arguments from
# stdin, sudo another user's config): not allowed beside a commit.
UNSAFE_WRAPPERS = {"xargs", "sudo"}
# Each wrapper's options that take the next word as their value.
WRAPPER_VALUES = {"sudo": {"-u", "-g", "-C", "-D", "-h", "-p", "-r", "-t", "-U", "-T"},
                  "xargs": {"-I", "-L", "-P", "-s", "-d", "-a", "-E", "-n", "-J", "-R", "-S"},
                  "nice": {"-n"}, "env": {"-u", "-C", "-S", "-P"}, "timeout": {"-s", "-k"},
                  "exec": {"-a"}}
# git's global options that take the next word as their value.
GIT_VALUE_OPTIONS = {"-C", "-c", "--git-dir", "--work-tree", "--namespace", "--config-env",
                     "--super-prefix", "--exec-path", "--list-cmds", "--attr-source"}
ASSIGNMENT = re.compile(r"^[A-Za-z_][A-Za-z0-9_]*=")
# What makes a commit's checkout unreadable from the command text.
FOLDER_CHANGES = {"cd", "chdir", "pushd", "popd", "source", "."}
GIT_REDIRECTS = {"GIT_DIR", "GIT_WORK_TREE", "GIT_COMMON_DIR"}
# The only GIT_* variables a commit command may set.
SAFE_GIT_ENV = {"GIT_AUTHOR_NAME", "GIT_AUTHOR_EMAIL", "GIT_AUTHOR_DATE", "GIT_COMMITTER_NAME",
                "GIT_COMMITTER_EMAIL", "GIT_COMMITTER_DATE", "GIT_EDITOR", "GIT_PAGER",
                "GIT_TERMINAL_PROMPT"}
# Other variables that decide which config git reads.
CONFIG_ENV = {"HOME", "XDG_CONFIG_HOME", "PREFIX"}
# What may run beside a commit in one command.
SAFE_NEIGHBOURS = {"true", "false", ":", "echo", "printf", "cat", "head", "tail", "grep", "wc"}
# Programs that run code given as their words, a file or stdin (DR-360).
INTERPRETERS = {"python", "python3", "perl", "ruby", "node", "osascript", "php", "lua", "tclsh", "awk", "gawk",
                "nawk", "tcsh", "csh", "fish"}
CODE_OPTIONS = {"-c", "-e", "-E", "-r", "-p", "--eval", "--print", "--command"}
VALUE_OPTIONS = {"-W", "-X", "-I", "-M", "-v", "-F", "--require", "--import"}
# Programs that run a command line given as one of their words.
RUNNERS = {"watch", "su", "script", "ssh", "parallel", "tmux", "screen", "flock", "sandbox-exec", "unbuffer",
           "chronic", "launchctl", "osascript"}
# Programs that write the files their words name (a script it then runs
# would not be the one the hook read).
COPIERS = {"tee", "cp", "mv", "ln", "install", "rsync", "ditto", "dd", "curl", "wget"}
# git options that answer by themselves, with no subcommand.
GIT_ANSWERS = {"--version", "-v", "--help", "-h", "--exec-path", "--html-path", "--man-path", "--info-path"}


# DR-372 A (owner, 2026-12-16): variables that make a shell, interpreter or
# loader run a file, module or command line at start-up, which the hook does
# not read (`BASH_ENV=x bash -c ...`, `PS4='$(x)' bash -x`, `LD_PRELOAD`).
# Setting one refuses the command, whatever it runs.
STARTUP_ENV = {"BASH_ENV", "ENV", "ZDOTDIR", "PROMPT_COMMAND", "PS0", "PS1", "PS2", "PS3", "PS4", "SHELLOPTS",
               "BASHOPTS", "BASH_LOADABLES_PATH", "FPATH", "PYTHONSTARTUP", "PYTHONPATH", "PYTHONHOME",
               "PYTHONUSERBASE", "PERL5OPT", "PERL5LIB", "PERLLIB", "PERL5DB", "RUBYOPT", "RUBYLIB",
               "NODE_OPTIONS", "NODE_PATH", "LUA_INIT", "LUA_PATH", "PHPRC", "PHP_INI_SCAN_DIR", "TCLLIBPATH",
               "LD_PRELOAD", "LD_LIBRARY_PATH", "LD_AUDIT", "DYLD_INSERT_LIBRARIES", "DYLD_LIBRARY_PATH",
               "DYLD_FRAMEWORK_PATH", "DYLD_FALLBACK_LIBRARY_PATH", "GH_CONFIG_DIR", "JAVA_TOOL_OPTIONS",
               "_JAVA_OPTIONS", "GCONV_PATH", "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER", "npm_config_script_shell",
               "NPM_CONFIG_SCRIPT_SHELL"}


def startup_name(name):
    return name in STARTUP_ENV or name.startswith(("LUA_INIT_", "BASH_FUNC_"))


def assignment(w):
    """The `NAME=value` a word sets, or None. Review round 2 (DR-372): the
    name is read after quotes and escapes are resolved (`export
    "BASH_ENV=x"`, `export B\\ASH_ENV=x`, `env 'GIT_DIR=x'`); a word with an
    expansion keeps its raw text, and one whose name the hook cannot resolve
    is no assignment, so `export` notes it by name (refused when dynamic)."""
    if ASSIGNMENT.match(w.raw):
        return w.raw if w.dynamic else w
    if not w.dynamic and ASSIGNMENT.match(w):
        return w
    return None


def note_assignment(word):
    name, value = word.split("=", 1) if "=" in word else (word, "")
    S.env[name] = value
    if startup_name(name):
        S.hidden.append("the variable %s, which makes a shell or program run code the hook does not read" % name)
    if name in GIT_REDIRECTS:
        S.redirected.append(word)
    if (name.startswith("GIT_") and name not in SAFE_GIT_ENV) or name in CONFIG_ENV:
        S.skipping.append(name)
    if name.startswith("GIT_") and mentions(value):
        S.hidden.append("the setting " + name)


def config_key_skips(key):
    key = key.split("=", 1)[0].lower()
    return (key == "core.hookspath" or key.startswith("include.") or key.startswith("includeif.")
            or key.startswith("alias."))


def commit_in(words, depth, stdin=None):
    i, reps = 0, None
    # Assignments and wrappers before the command word.
    while i < len(words):
        w = words[i]
        if assignment(w):
            note_assignment(assignment(w))
            i += 1
            continue
        if w.startswith("BASH_FUNC_") and "=" in w:
            # `env 'BASH_FUNC_name%%=() { ...; }' bash`: an exported function.
            note_assignment(w.split("=", 1)[0])
            i += 1
            continue
        if os.path.basename(w) in WRAPPERS and not w.dynamic:
            name = os.path.basename(w)  # `/usr/bin/env` is env
            if name in UNSAFE_WRAPPERS:
                S.neighbours.append(name)
            if name == "xargs":
                reps = {"{}"}
            i += 1
            while i < len(words) and words[i].startswith("-"):
                opt = words[i]
                i += 1
                if name == "env" and (opt.startswith("--chdir")
                                      or (not opt.startswith("--") and "C" in opt)):
                    S.moved.append(opt)
                    S.dirs = None
                    # The folder is the next word, unless attached.
                    if opt == "--chdir" or (opt != "-C" and opt.endswith("C")):
                        i += 1
                if name == "env" and (opt.startswith("--split-string")
                                      or (not opt.startswith("--") and "S" in opt)):
                    # `env -S '<command line>'`: a command the hook cannot read.
                    S.hidden.append("env " + opt)
                if name == "env" and (opt.startswith("--ignore-environment") or opt.startswith("--unset")
                                      or (not opt.startswith("--") and ("i" in opt or "u" in opt))):
                    S.skipping.append("env " + opt)
                if name == "xargs" and (opt[:2] in ("-I", "-J") or opt.startswith("--replace")):
                    reps.add(opt[2:] if opt[:2] in ("-I", "-J") and len(opt) > 2 else
                             opt.split("=", 1)[1] if "=" in opt else words[i] if i < len(words) else "{}")
                # Options with a value of their own.
                if opt in WRAPPER_VALUES.get(name, ()):
                    i += 1
            if name == "timeout" and i < len(words):
                i += 1  # the duration
            continue
        break
    if i >= len(words):
        return
    if reps:
        # Words xargs fills in from its input are not what the hook reads.
        words = words[:i] + [new_word(x, x.raw, True, x.runs) if any(r in x for r in reps) else x
                             for x in words[i:]]
    w, rest = words[i], words[i + 1:]
    if w.dynamic:
        S.hidden.append("the program %s, named by an expansion" % w.raw)
        return
    cmd = os.path.basename(w)
    if cmd.casefold() == "git-commit" or (cmd.casefold() == "git" and (w == "git" or trusted_git(w))):
        return git_in(words[:i], w, rest, depth, reps)
    # Any other program named git is read as a script, its words below.
    if reps and (cmd in SHELLS or cmd in INTERPRETERS or cmd.startswith("python") or "/" in w
                 or cmd in ("eval", "source", ".", "just", "make", "env")):
        # xargs adds words the hook cannot see: a script or `-c` code.
        S.hidden.append("xargs " + cmd)
        return
    if cmd in ("source", "."):
        if rest:
            script_file(rest[0])
        S.moved.append(cmd)
        S.dirs = None  # the script may change folder
        return
    if cmd in FOLDER_CHANGES:
        S.moved.append(cmd)
        change_dirs(cmd, rest)
    if cmd in ("export", "declare", "typeset", "local", "readonly"):
        for x in rest:
            if assignment(x):
                note_assignment(assignment(x))
            elif not x.startswith("-"):
                note_name(x)  # `export NAME`: a value set some other way
        return
    if cmd == "printf":
        for k, x in enumerate(rest[:-1]):
            if x == "-v":
                note_name(rest[k + 1])
    if cmd in ("read", "mapfile", "readarray", "getopts"):
        for x in rest:
            if not x.startswith("-"):
                note_name(x)
    if cmd not in SAFE_NEIGHBOURS:
        S.neighbours.append(cmd)
    if cmd in COPIERS:
        S.written.update(os.path.basename(x) for x in rest if not x.startswith("-"))
    if cmd == "alias":
        if any(x.dynamic or mentions(x) for x in rest):
            S.hidden.append("an alias")
    elif cmd in ("osascript", "automator") or (cmd == "shortcuts" and "run" in rest):
        # Review round 2 (DR-372): AppleScript (`do shell script`, `tell app
        # "Terminal" to do script`, System Events keystrokes), JavaScript for
        # Automation, workflows and shortcuts run command lines the hook
        # cannot read.
        S.hidden.append("%s, which can run a command line the hook cannot read" % cmd)
    elif cmd == "open" and open_runs(rest):
        S.hidden.append("open %s, which can run a command line the hook cannot read"
                        % " ".join(x.raw for x in rest))
    elif cmd in SHELLS:
        shell_in(cmd, rest, depth, stdin)
    elif cmd in ("eval", "trap"):
        args = rest if cmd == "eval" else rest[:1]
        if args and not args[0].startswith("-"):
            if any(x.dynamic for x in args):
                S.hidden.append(cmd + " of an expansion")
            else:
                analyze(lex(" ".join(args)), depth + 1)
    elif cmd in INTERPRETERS or cmd.startswith("python"):
        interpreter_in(cmd, rest, stdin)
    elif cmd in ("just", "make", "gmake"):
        recipe_file(cmd, rest)
    elif cmd == "find":
        find_in(rest, depth)
    elif cmd in ("at", "batch"):
        # A command line read from stdin or a file, run later by a shell.
        if "-f" in rest[:-1]:
            script_file(rest[rest.index("-f") + 1])
        else:
            read_stdin(cmd, stdin, depth, shell=True)
    elif cmd == "enable" or (cmd == "hash" and any("=" in x or x == "-p" for x in rest)):
        # A builtin loaded, or a name bound to a program (`hash zz=git`).
        S.hidden.append(cmd + " " + " ".join(x.raw for x in rest))
    else:
        if "/" in w:
            script_file(w)  # a compiled program is not read, its words are
        data = cmd in DATA_PROGRAMS and (cmd != "gh" or rest[:1] in [[s] for s in GH_DATA])
        if cmd == "gh":
            gh_in(rest, depth)
        if cmd not in SAFE_NEIGHBOURS and not data:
            other_program(cmd, words[:i] + rest, rest, depth, stdin)


# Review round 2 (DR-372): apps that run what they are given or typed into
# them (matched in an app name or bundle id), and files `open` runs.
RUNNING_APPS = ("terminal", "iterm", "warp", "kitty", "alacritty", "wezterm", "ghostty", "hyper", "tabby",
                "scripteditor", "script editor", "automator", "shortcuts", "xcode")
RUNNING_FILES = (".command", ".tool", ".sh", ".bash", ".zsh", ".scpt", ".scptd", ".applescript", ".workflow",
                 ".shortcut", ".terminal", ".app")


def open_runs(rest):
    """`open` with an app that runs command lines (`-a Terminal`, `-b
    com.apple.Terminal`), or given a file that runs (`x.command`)."""
    for k, x in enumerate(rest):
        if x.dynamic:
            return True
        if x in ("-a", "-b") and k + 1 < len(rest):
            app = rest[k + 1]
            if app.dynamic or any(n in app.lower().replace("-", "").replace(".app", "") for n in RUNNING_APPS):
                return True
        if not x.startswith("-") and x.lower().rstrip("/").endswith(RUNNING_FILES):
            return True
    return False


def trusted_git(w):
    """`w` is the git the hook itself runs (review round 2: a path named git
    elsewhere is some other program)."""
    real = os.path.realpath(os.path.expanduser(w))
    return real in {os.path.realpath(p) for p in ("/usr/bin/git", shutil.which("git") or "/usr/bin/git")}


def note_name(x):
    """A variable set without an assignment word (`read NAME`, `printf -v
    NAME`, then `export NAME`): its value is unknown."""
    if x.dynamic:
        S.hidden.append("a variable named by an expansion")
        return
    if not re.match(r"[A-Za-z_][A-Za-z0-9_]*\Z", x):
        return
    if x in PROGRAM_ENV or x == "PATH":
        S.hidden.append("the variable %s, set to a value the hook cannot read" % x)
    note_assignment(x + "=")


def file_arg(x):
    """"exec" or "file" when the word names existing regular files (an
    executable one, or none executable), "missing" for a path that does not
    exist, else None."""
    if x.dynamic or x.startswith("-"):
        return None
    path = os.path.expanduser(x)
    if os.path.isabs(path):
        paths = [path]
    elif S.dirs is not None:
        paths = [os.path.join(d, path) for d in sorted(S.dirs)]
    else:
        paths = []
    if paths and all(os.path.isfile(p) for p in paths):
        return "exec" if any(os.access(p, os.X_OK) for p in paths) else "file"
    if path.startswith(("/", "./", "../")) and not any(os.path.exists(p) for p in paths):
        return "missing"
    return None


# Programs whose words are data: they run no command line of their own.
# Not rg, sort, tar, less, cargo: options of theirs run a program.
DATA_PROGRAMS = {"gh", "ls", "mkdir", "rm", "rmdir", "touch", "diff", "uniq", "cut", "tr", "jq", "tee", "cp", "mv",
                 "ln", "chmod", "date", "basename", "dirname", "realpath", "stat", "file", "xxd", "od", "column",
                 "nl", "paste", "comm", "cmp", "sleep", "test", "[", "read", "curl", "wget", "which", "type", "pwd",
                 "du", "df"}
# Programs that show the files they are given and run none.
READERS = {"sed", "less", "more", "bat", "fold", "fmt", "expand", "strings", "hexdump", "md5", "shasum",
           "sha256sum", "sum", "cksum"}
# gh's own commands (any other word may be an alias, which can run a shell).
GH_DATA = {"pr", "issue", "repo", "run", "api", "release", "workflow", "auth", "browse", "search", "label",
           "status", "gist", "cache"}


# DR-372 C (owner, 2026-12-16): gh's built-in commands. Any other word is an
# alias or an extension, which can run a shell; it is refused, never looked up.
GH_BUILTIN = GH_DATA | {"codespace", "org", "project", "secret", "ssh-key", "variable", "gpg-key", "completion",
                        "help", "ruleset", "attestation", "version", "preview", "config", "alias", "extension",
                        "ext", "extensions", "agent-task"}
# gh config keys a command may set; gh runs the values of others (`pager`,
# `editor`, `browser`) as programs.
GH_SAFE_CONFIG = {"git_protocol", "prompt", "prefer_editor_prompt", "spinner", "color_labels", "accessible_colors",
                  "accessible_prompter"}


def gh_words(args, values):
    """The words of a gh command that are no option or option value."""
    out, k = [], 0
    while k < len(args):
        a = args[k]
        if a == "--":
            break
        if a.startswith("-"):
            k += 2 if a in values else 1
            continue
        out.append(a)
        k += 1
    return out


def gh_in(rest, depth):
    """gh: aliases and extensions (a command the hook cannot read later),
    config that names a program, and the git clone options that `gh repo
    clone` and `gh repo fork` pass on after `--` (DR-372 B, C)."""
    words = gh_words(rest, {"-R", "--repo"})
    if not words:
        return
    sub = words[0]
    act = words[1] if len(words) > 1 else None
    if sub.dynamic or (act is not None and act.dynamic and sub in ("alias", "extension", "ext", "extensions",
                                                                    "config", "repo")):
        S.hidden.append("gh with a command named by an expansion")
        return
    # Review 1: a flag's value (`gh config --host h set`) may stand before the
    # verb, so the verbs that make something are looked for in every word.
    verbs = set(words[1:])
    if sub not in GH_BUILTIN:
        S.hidden.append("gh %s, a command the hook does not know (a gh alias or extension may run a shell)" % sub.raw)
    elif sub == "alias" and (act not in (None, "list", "ls", "delete", "rm") or verbs & {"set", "import"}):
        S.hidden.append("gh alias %s, which makes a command the hook cannot read when it later runs" % act.raw)
    elif sub in ("extension", "ext", "extensions") and (
            act not in (None, "list", "ls", "search", "browse", "remove", "rm")
            or verbs & {"install", "upgrade", "create", "exec"}):
        S.hidden.append("gh %s %s, which installs or runs a program the hook cannot read" % (sub.raw, act.raw))
    elif sub == "config" and "set" in verbs:
        keys = gh_words(rest[rest.index("set") + 1:], {"-h", "--host"})
        if not keys or keys[0] not in GH_SAFE_CONFIG:
            S.hidden.append("gh config set %s, a setting that may name a program gh runs"
                            % (keys[0].raw if keys else ""))
    elif sub == "repo" and act in ("clone", "fork", "create") and "--" in rest:
        # `gh repo clone|fork|create --clone ... -- <git clone options>`
        git = new_word("git", "git", False, [])
        git_in([], git, [new_word("clone", "clone", False, [])] + rest[rest.index("--") + 1:], depth, None)


def other_program(cmd, others, rest, depth, stdin):
    """Any other program may run what its words or input say (`caffeinate
    git commit`, `watch 'git commit'`, `m4 <<< 'syscmd(...)'`, a copy of git
    under another name): refused when they could make a commit."""
    # DR-372 review 1: a launcher the hook does not know (`caffeinate`,
    # `stdbuf`, `arch`, ...) may run git, env or gh, or set a start-up
    # variable, from its words: those are walked as a command of their own.
    for x in rest:
        if not x.dynamic and (assignment(x) or x.startswith("BASH_FUNC_")) \
                and startup_name(x.split("=", 1)[0]):
            S.hidden.append("%s given the variable %s" % (cmd, x.split("=", 1)[0]))
    for k, x in enumerate(others):
        if not x.dynamic and os.path.basename(x).casefold() in ("git", "git-commit", "env", "gh"):
            for y in others[:k]:
                if assignment(y):
                    note_assignment(assignment(y))  # `caffeinate env X=1 git ...`
            if may_commit(lambda: commit_in(others[k:], depth + 1)):
                S.hidden.append("%s running %s" % (cmd, os.path.basename(x)))
            break
    if cmd in RUNNERS:
        for x in rest:
            if x.dynamic or (" " in x and may_commit(lambda: analyze(lex(x), depth + 1), x)):
                S.hidden.append(cmd + " running " + x.raw)
    if any(not x.dynamic and x.casefold() == "commit" for x in rest):
        S.hidden.append(cmd + " given the word commit")
    # A launcher given a script (`caffeinate -i ./x`, `open ./x`): each file
    # or missing path is read as one, except a file a reader only shows
    # (`sed -n 1p .githooks/pre-commit`); files leave the words check.
    kinds = [file_arg(x) for x in rest]
    for x, kind in zip(rest, kinds):
        if kind in ("exec", "missing") or (kind == "file" and cmd not in READERS):
            script_file(x)
    text = " ".join(x.raw for x, kind in zip(rest, kinds) if kind not in ("exec", "file"))
    if stdin and stdin[0] == "text":
        text += " " + stdin[1]
    elif stdin and stdin[0] == "pipe":
        text = command  # what the pipe carries is somewhere in the command
    if mentions(text):
        S.hidden.append(cmd + " given words or input that name git and commit")


def change_dirs(cmd, rest):
    """Where the command may be after `cd`: each folder it was in, joined
    with a plain path (the change may fail), or unknown."""
    args = [a for a in rest if not a.startswith("-") or a == "-"]
    if S.dirs is not None and cmd in ("cd", "chdir", "pushd") and len(args) == 1 and not args[0].dynamic \
            and args[0] != "-":
        path = os.path.expanduser(args[0])
        S.dirs = S.dirs | {os.path.normpath(os.path.join(d, path)) for d in S.dirs}
    else:
        S.dirs = None


def shell_in(cmd, rest, depth, stdin):
    j = 0
    while j < len(rest):
        w = rest[j]
        if w.dynamic:
            S.hidden.append("%s %s" % (cmd, w.raw))
            return
        if w.startswith("-") and not w.startswith("--") and "c" in w[1:]:
            if j + 1 < len(rest):
                if rest[j + 1].dynamic:
                    S.hidden.append("%s -c %s" % (cmd, rest[j + 1].raw))
                else:
                    analyze(lex(rest[j + 1]), depth + 1)
            return
        if w in ("-o", "+o", "-O", "+O"):
            j += 2
            continue
        if w == "--":
            j += 1
            break
        if w.startswith("--"):
            if w in ("--rcfile", "--init-file"):
                if j + 1 < len(rest):
                    script_file(rest[j + 1])
                j += 2
                continue
            if w not in SHELL_LONG:
                S.hidden.append("%s %s, an option the hook does not know" % (cmd, w))
                return
        if not (w.startswith("-") or w.startswith("+")):
            break
        j += 1
    if j < len(rest):
        script_file(rest[j])
    else:
        read_stdin(cmd, stdin, depth, shell=True)


def read_stdin(cmd, stdin, depth, shell):
    """Code a shell or interpreter reads on stdin: a here-document or
    here-string (walked, or for an interpreter read for the words), a file
    (read) or a pipe (cannot be seen)."""
    if stdin is None:
        return
    kind, value = stdin
    if kind == "pipe":
        S.hidden.append(cmd + " reading a pipe")
    elif kind == "file":
        script_file(value)
    elif getattr(value, "dynamic", False):
        S.hidden.append(cmd + " reading " + value.raw)
    elif shell:
        analyze(lex(value), depth + 1)
    elif mentions(value):
        S.hidden.append(cmd + " code that names git and commit")


def interpreter_in(cmd, rest, stdin):
    """Code an interpreter runs: given as an option's value (`-c`, `-e`,
    ...), a file (the first word that is no option), a module (`python -m`)
    or stdin. Read for the words git and commit."""
    awk, python = cmd in ("awk", "gawk", "nawk"), cmd.startswith("python")
    j, code_seen = 0, False
    while j < len(rest):
        w = rest[j]
        if w.dynamic:
            S.hidden.append("%s %s" % (cmd, w.raw))
            return
        name = w.split("=", 1)[0]
        code = None
        if name in CODE_OPTIONS and not (awk and name != "-e"):
            if "=" in w:
                code = w.split("=", 1)[1]
            else:
                code = rest[j + 1] if j + 1 < len(rest) else ""
                j += 1
                if code and code.dynamic:
                    S.hidden.append("%s %s %s" % (cmd, w, code.raw))
                    return
        elif w[:2] in ("-c", "-e", "-E") and len(w) > 2 and not awk:
            code = w[2:]
        if code is not None:
            code_seen = True
            if mentions(code):
                S.hidden.append(cmd + " code that names git and commit")
            j += 1
            continue
        if code_seen and not w.startswith("-"):
            return  # the code's own arguments
        if w == "-f":
            if j + 1 < len(rest):
                script_file(rest[j + 1])
            return
        if w == "-m" and cmd.startswith("python"):
            module = rest[j + 1] if j + 1 < len(rest) else ""
            for d in S.dirs or ():
                for rel in (module.replace(".", "/") + ".py", module.replace(".", "/") + "/__main__.py"):
                    if os.path.isfile(os.path.join(d, rel)):
                        script_file(new_word(os.path.join(d, rel), os.path.join(d, rel), False, []))
            # A module that runs a file it is given (`-m unittest x.py`,
            # `-m pdb x.py`, `-m runpy`): each file named is read too.
            for a in rest[j + 2:]:
                if a.dynamic or ("/" in a or a.endswith(".py")) and not a.startswith("-"):
                    script_file(a)
            return
        if w == "-":
            break
        if w.startswith("-"):
            j += 2 if w in (("-W", "-X") if python else VALUE_OPTIONS) else 1
            continue
        if awk:
            if mentions(w):
                S.hidden.append(cmd + " code that names git and commit")
        else:
            script_file(w)
        return
    if not code_seen:
        read_stdin(cmd, stdin, 0, shell=False)


def recipe_file(cmd, rest):
    """The justfile or makefile a `just` or `make` runs."""
    j, folder = 0, None
    while j < len(rest):
        w, j = rest[j], j + 1
        if w in ("-f", "--justfile", "--file", "--makefile"):
            if j < len(rest):
                script_file(rest[j])
            return
        for prefix in ("--justfile=", "--file=", "--makefile="):
            if w.startswith(prefix):
                script_file(new_word(w[len(prefix):], w[len(prefix):], w.dynamic, []))
                return
        if cmd != "just" and w.startswith("-f") and len(w) > 2:
            script_file(new_word(w[2:], w[2:], w.dynamic, []))
            return
        if cmd != "just" and w == "-C" and j < len(rest):
            folder = rest[j]
    if S.dirs is None or (folder is not None and folder.dynamic):
        S.hidden.append(cmd + " in a folder the hook cannot tell")
        return
    names = ("justfile", "Justfile", ".justfile") if cmd == "just" else ("GNUmakefile", "makefile", "Makefile")
    for d in sorted(S.dirs):
        d = os.path.join(d, folder) if folder else d
        while True:
            found = [os.path.join(d, n) for n in names if os.path.isfile(os.path.join(d, n))]
            if found:
                script_file(new_word(found[0], found[0], False, []))
                break
            if cmd != "just" or os.path.dirname(d) == d:
                break
            d = os.path.dirname(d)


def find_in(rest, depth):
    k = 0
    while k < len(rest):
        if rest[k] in ("-exec", "-execdir", "-ok", "-okdir"):
            end = k + 1
            while end < len(rest) and rest[end] not in (";", "+"):
                end += 1
            run = rest[k + 1:end]
            # `{}` is a found path, so any word holding it is read as an
            # expansion (`git -C x {} -n`, run on a folder named commit).
            run = [new_word(x, x.raw, True, x.runs) if "{}" in x else x for x in run]
            if run and (run[0].dynamic or may_commit(lambda: commit_in(run, depth + 1))):
                S.hidden.append("find " + rest[k] + " " + run[0].raw)
            k = end
        k += 1


def script_file(w):
    """A script the command runs (DR-360): refused when the hook cannot find
    or read it, or when it names git and commit and is not the main
    checkout's committed copy. A compiled program is not read."""
    if w.dynamic:
        S.hidden.append("the script %s, named by an expansion" % w.raw)
        return
    path = os.path.expanduser(w)
    if os.path.isabs(path):
        found = [path]
    elif S.dirs is None:
        S.hidden.append("the script %s, in a folder the hook cannot tell" % w)
        return
    else:
        found = [os.path.join(d, path) for d in sorted(S.dirs)]
    S.scripts.append(os.path.basename(path))
    found = [p for p in found if os.path.isfile(p)]
    if not found:
        S.hidden.append("the script %s, which the hook cannot find" % w)
    for p in found:
        why = script_risk(p)
        if why:
            S.hidden.append("the script %s, %s" % (p, why))


def script_risk(path):
    try:
        if os.path.getsize(path) > 4 * 2 ** 20:
            return "too large to read"
    except OSError:
        return "which cannot be read"
    data = read_regular(path)
    if data is None:
        return "which cannot be read"
    if b"\0" in data[:8192]:
        return None
    if mentions(data.decode("utf-8", "replace")) and not committed_on_main(path, data):
        return "which names git and commit and is not the main checkout's committed copy"
    return None


def committed_on_main(path, data):
    """`path` holds what the main checkout's HEAD holds at the same place in
    its repository: reviewed code, not a script an agent wrote."""
    real = os.path.realpath(path)
    rc, top = run_git(["-C", os.path.dirname(real), "rev-parse", "--show-toplevel"])
    if rc != 0 or not top.strip():
        return False
    rc, out = run_git(["-C", top.strip(), "worktree", "list", "--porcelain", "-z"])
    field = out.split("\0")[0] if rc == 0 else ""
    if not field.startswith("worktree "):
        return False
    rel = os.path.relpath(real, os.path.realpath(top.strip()))
    if rel.startswith(".."):
        return False
    rc, blob = run_git(["-C", field[len("worktree "):], "cat-file", "blob", "HEAD:" + rel], text=False)
    return rc == 0 and blob == data


# Read-only git subcommands: allowed beside a commit and never an alias
# (owner, 2026-12-14, DR-347). Not fetch, pull, push, checkout, reset, merge;
# not ls-remote, grep or archive (review 2026-12-16): options of theirs run a
# program or write a file.
READ_ONLY_GIT = {"status", "log", "diff", "show", "rev-parse", "merge-base", "ls-files", "ls-tree",
                 "cat-file", "rev-list", "describe", "blame", "shortlog", "for-each-ref", "show-ref", "name-rev",
                 "cherry", "count-objects", "var", "check-ignore", "check-attr", "diff-tree", "diff-index",
                 "diff-files", "version", "whatchanged", "show-branch"}
LISTING = {"branch": ("dDmMcCfu", {"--delete", "--move", "--copy", "--force", "--set-upstream-to", "--unset-upstream",
                                   "--edit-description", "--track", "--no-track", "--create-reflog",
                                   "--set-upstream"}),
           "tag": ("dasufmFe", {"--delete", "--annotate", "--sign", "--local-user", "--force", "--message",
                                "--file", "--edit"})}
LIST_VALUES = {"--contains", "--no-contains", "--merged", "--no-merged", "--points-at", "--format", "--sort"}
CONFIG_READS = {"--get", "--get-all", "--get-regexp", "--get-urlmatch", "--list", "-l", "--get-color",
                "--get-colorbool"}
CONFIG_WRITES = {"--add", "--unset", "--unset-all", "--replace-all", "--rename-section", "--remove-section", "-e",
                 "--edit"}
# `git config` options that take the next word as their value.
CONFIG_VALUES = {"-f", "--file", "--blob", "--type", "--default", "--value", "--comment", "--url", "-t"}


def first_word(args, value_options):
    """The first word that is no option nor an option's value."""
    k = 0
    while k < len(args):
        a = args[k]
        if not a.startswith("-"):
            return a
        k += 2 if a in value_options else 1
    return None


def read_only(sub, args):
    """`git <sub> <args>` only reads."""
    if sub in READ_ONLY_GIT:
        return True
    first = first_word(args, CONFIG_VALUES if sub == "config" else ())
    if sub in LISTING:
        short, long = LISTING[sub]
        listing, positional, k = False, False, 0
        while k < len(args):
            a = args[k]
            k += 1
            if a in ("-l", "--list", "--show-current"):
                listing = True
            elif a.startswith("--"):
                name = a.split("=", 1)[0]
                # A write option or git's abbreviation of one (`--set-u=`).
                if name not in LIST_VALUES and takes_value(name, long):
                    return False
                if a in LIST_VALUES:
                    k += 1
            elif a.startswith("-"):
                if set(a[1:]) & set(short):
                    return False
            else:
                positional = True
        return listing or not positional
    if sub == "config":
        if any(a.split("=", 1)[0] in CONFIG_WRITES for a in args):
            return False
        return first in ("get", "list") or any(a in CONFIG_READS for a in args)
    if sub == "worktree":
        return first == "list"
    if sub == "remote":
        return first in (None, "get-url", "show")
    if sub in ("stash", "notes"):
        return first in ("list", "show")
    if sub == "reflog":
        return first in (None, "show")
    return False


def git_in(prefix, git_word, rest, depth, reps):
    """A `git` (or `git-commit`) command: its global options, subcommand and
    what that runs."""
    if os.path.basename(git_word).casefold() == "git-commit":
        plain_commit(prefix, git_word, [], rest, depth)
        S.commits.append(([], commit_flags(rest)))
        return
    paths, configs = [], []
    j = 0
    while j < len(rest):
        w = rest[j]
        if not w.startswith("-") and not w.dynamic:
            break
        if w.dynamic:
            S.hidden.append("git " + w.raw)
            return
        name = w.split("=", 1)[0]
        if name in ("--git-dir", "--work-tree", "--bare"):
            S.redirected.append(w)
        if name == "--exec-path" and "=" in w:
            S.skipping.append("--exec-path")
        if name in GIT_VALUE_OPTIONS and "=" not in w:
            value = rest[j + 1] if j + 1 < len(rest) else new_word("", "", False, [])
            if w == "-C":
                paths.append(value)
            elif value.dynamic:
                S.hidden.append("git %s %s" % (w, value.raw))
                return
            if w in ("-c", "--config-env"):
                configs.append(value)
            j += 2
            continue
        if name == "--config-env":
            configs.append(w.split("=", 1)[1])
        j += 1
    for value in configs:
        if config_key_skips(value):
            S.skipping.append("-c " + value)
        key = value.split("=", 1)[0].lower()
        if key in PROGRAM_KEYS or key.startswith("pager.") or key.endswith(PROGRAM_KEY_ENDS):
            # A config value git runs as a shell command (`core.pager=...`).
            run_line("git -c " + key, value.split("=", 1)[1] if "=" in value else "", depth)
    if any(re.match(r"[A-Za-z0-9+.-]+::", a) for a in rest):
        # `ext::`, `fd::`, `zz::` run a command or a git-remote-<name> program.
        S.hidden.append("git with a <transport>:: address")
    if j >= len(rest):
        if reps or (rest and not all(w in GIT_ANSWERS for w in rest)):
            # Nothing names the subcommand (`xargs git`, `xargs git -C x`):
            # it comes from elsewhere. A bare `git` is only a mention
            # (`command -v git`).
            S.hidden.append("git " + " ".join(x.raw for x in rest))
        return
    sub, args = rest[j], rest[j + 1:]
    if reps and any(r in sub for r in reps):
        S.hidden.append("xargs git " + sub.raw)
        return
    if sub.casefold() == "commit":
        flags = commit_flags(args)
        before = len(S.not_plain)
        if sub.raw != "commit":
            S.not_plain.append("the subcommand " + sub.raw)
        plain_commit(prefix, git_word, rest[:j], args, depth)
        if flags["dry_run"] and len(S.not_plain) == before and not configs and not S.skipping \
                and not S.redirected:
            del S.not_plain[before:]
            return  # a plain `git commit --dry-run` makes no commit
        S.commits.append((paths, flags))
        return
    # Config or environment that runs programs on any git command, not only
    # a commit (review 2026-12-16). A commit's own are refused by the plain
    # form.
    S.risky += ["-c " + v.split("=", 1)[0] for v in configs if not safe_key(v.split("=", 1)[0].lower())]
    S.risky += [w for w in rest[:j] if w.startswith("--exec-path=")]
    if sub == "config" and not read_only(sub, args) \
            and any(a.dynamic or ("." in a and not a.startswith("-") and not safe_key(a.split("=", 1)[0].lower()))
                    for a in args):
        S.risky.append("git config " + " ".join(a.raw for a in args))
    if sub in ("clone", "init"):
        # Config and templates (hooks) for the new repository.
        for k, a in enumerate(args):
            name = a.split("=", 1)[0]
            if name in ("-c", "--config") and "=" not in a and k + 1 < len(args):
                a = args[k + 1]
            elif not (a.startswith("-c") and len(a) > 2) and name not in ("--config",):
                if takes_value(name, {"--template", "--separate-git-dir"}) and a.startswith("--"):
                    S.risky.append("git %s %s" % (sub, name))
                if sub == "clone" and a.startswith("--") and takes_value(name, {"--recurse-submodules",
                                                                                 "--recursive"}):
                    # Review round 2 (DR-372): submodules cloned and checked
                    # out from someone else's repository (fail closed; git
                    # bugs have run hooks from them, CVE-2024-32002).
                    S.risky.append("git clone %s" % name)
                continue
            else:
                # A Word again (DR-372 review 1: `--config=<key>=<value>` crashed).
                a = new_word(a[2:] if a.startswith("-c") and not a.startswith("--") else a.split("=", 1)[1],
                             a.raw, a.dynamic, [])
            if a.dynamic or not safe_key(a.split("=", 1)[0].lower()):
                S.risky.append("git %s -c %s" % (sub, a.raw))
    safe = sub == "add" or read_only(sub, args)
    if not safe:
        S.neighbours.append("git " + sub)
    # `--output=<file>` and git's abbreviations of it (`--outp=`) write a
    # file, as does `git archive -o`.
    if any(a.startswith("--out") for a in args) or (sub == "archive" and any(a.startswith("-o") for a in args)):
        S.writes.append("git %s --output" % sub)
    if sub not in COMMON_GIT and sub not in READ_ONLY_GIT:
        # Review round 2: never looked up. It may be an alias, a git-<name>
        # program or, with help.autocorrect, run as commit.
        S.hidden.append("git %s, a subcommand the hook does not know (an alias, a git-%s program or a "
                        "help.autocorrect guess)" % (sub.raw, sub.raw))
    if sub == "add" and (configs or adds_ignored(args)):
        S.forced_adds.append(" ".join(rest))
    # Options whose value git runs as a command line.
    options = SUB_EXEC.get(sub, set())
    # Matched by git's abbreviations too (`--upload-pa=`, `rebase --exe`).
    longs = {o for o in options if o.startswith("--")}
    for k, a in enumerate(args):
        name = a.split("=", 1)[0]
        if a.startswith("--") and takes_value(name, longs):
            if "=" in a:
                run_line("git %s %s" % (sub, name), new_word(a.split("=", 1)[1], a.raw, a.dynamic, []), depth)
            elif sub not in OPTIONAL_VALUE and k + 1 < len(args):
                run_line("git %s %s" % (sub, a), args[k + 1], depth)
        elif a in options and sub not in OPTIONAL_VALUE and k + 1 < len(args):
            run_line("git %s %s" % (sub, a), args[k + 1], depth)
        elif a[:2] in options and len(a) > 2 and not a.startswith("--"):
            run_line("git %s %s" % (sub, a[:2]), new_word(a[2:], a.raw, a.dynamic, []), depth)
    if sub in ("submodule", "bisect") and args[:1] in (["foreach"], ["run"]):
        line = [a for a in args[1:] if a not in ("--recursive", "-q", "--quiet")]
        if any(a.dynamic for a in args):
            S.hidden.append("git " + sub + " of an expansion")
        elif line:
            # One word is a shell line; several are a command and its
            # arguments, rebuilt quoted (`bisect run sh -c '...'`).
            analyze(lex(line[0] if len(line) == 1 else shlex.join(line)), depth + 1)


# git options and config keys whose value git runs as a shell command line.
SUB_EXEC = {"rebase": {"-x", "--exec"}, "difftool": {"-x", "--extcmd"}, "clone": {"-u", "--upload-pack"},
            "ls-remote": {"--upload-pack", "--exec"}, "fetch": {"--upload-pack"}, "pull": {"--upload-pack"},
            "push": {"--receive-pack", "--exec"}, "archive": {"--exec"},
            "grep": {"-O", "--open-files-in-pager"},
            "filter-branch": {"--setup", "--env-filter", "--tree-filter", "--index-filter", "--parent-filter",
                              "--msg-filter", "--commit-filter", "--tag-name-filter"}}
PROGRAM_KEYS = {"core.fsmonitor", "core.pager", "core.editor", "sequence.editor", "core.sshcommand",
                "diff.external", "gpg.program", "credential.helper", "core.askpass", "interactive.difffilter",
                "uploadpack.packobjectshook"}
PROGRAM_KEY_ENDS = (".command", ".textconv", ".program", ".helper", ".cmd", ".sshcommand", ".driver", ".clean",
                    ".smudge", ".process", ".receivepack", ".uploadpack")
# Subcommands whose program option takes only an attached value (`grep -O`).
OPTIONAL_VALUE = {"grep"}
# Variables whose value git runs as a command line.
PROGRAM_ENV = ("PAGER", "GIT_PAGER", "EDITOR", "VISUAL", "GIT_EDITOR", "GIT_SEQUENCE_EDITOR", "GIT_SSH",
               "GIT_SSH_COMMAND", "GIT_ASKPASS", "SSH_ASKPASS", "GIT_EXTERNAL_DIFF", "LESSOPEN", "LESSCLOSE",
               "GH_BROWSER", "GH_PAGER", "GH_EDITOR", "BROWSER")


# Config keys a command may set (`-c`, `git config`, `clone -c`); any other
# may run a program (review round 2: a deny-list failed twice).
SAFE_KEY_PREFIXES = ("user.", "color.", "advice.", "log.", "column.", "i18n.", "status.", "format.", "pretty.")
SAFE_KEYS = {"core.quotepath", "core.abbrev", "core.excludesfile", "diff.renames", "diff.noprefix", "init.defaultbranch",
             "core.autocrlf", "core.safecrlf", "pull.rebase", "push.default", "merge.conflictstyle"}


def safe_key(key):
    return key in SAFE_KEYS or key.startswith(SAFE_KEY_PREFIXES)


def run_line(what, line, depth):
    """A command line git runs (an option's or config's value): walked, or
    refused when an expansion builds it."""
    if getattr(line, "dynamic", False):
        S.hidden.append("%s %s" % (what, line.raw))
    elif line:
        analyze(lex(line), depth + 1)


# Common git commands, never an alias (git ignores an alias named like one);
# any other subcommand is looked up.
COMMON_GIT = {"archive", "ls-remote", "difftool", "range-diff", "sparse-checkout", "prune", "repack",
              "maintenance", "bundle", "verify-commit", "verify-tag", "hash-object", "check-ref-format",
              "interpret-trailers", "add", "status", "log", "diff", "show", "rev-parse", "commit", "push", "fetch", "pull", "worktree",
              "branch", "checkout", "switch", "merge", "rebase", "stash", "config", "remote", "ls-files",
              "cat-file", "reset", "restore", "rm", "mv", "tag", "clone", "init", "describe", "blame", "grep",
              "cherry-pick", "revert", "am", "apply", "commit-tree", "update-ref", "rev-list", "ls-tree",
              "diff-tree", "merge-base", "reflog", "clean", "format-patch", "symbolic-ref", "for-each-ref",
              "show-ref", "version", "help", "gc", "fsck", "notes", "submodule", "bisect", "shortlog"}


# Review round 2: an allow-list. A commit command is accepted only in plain
# form: `[ASSIGNMENTS] git [-C <abs dir>] [-c user.name=..|user.email=..|
# core.editor=true] [--no-pager] commit <known flags> [-- <paths>]`, at the top
# level, with no expansion anywhere in the command (checked on the text).
SAFE_COMMIT_ENV = {"GIT_AUTHOR_NAME", "GIT_AUTHOR_EMAIL", "GIT_AUTHOR_DATE", "GIT_COMMITTER_NAME",
                   "GIT_COMMITTER_EMAIL", "GIT_COMMITTER_DATE"}
SAFE_COMMIT_CONFIG = {"user.name", "user.email"}
COMMIT_NOVALUE = {"--all", "--no-verify", "--verify", "--amend", "--quiet", "--allow-empty", "--dry-run",
                  "--allow-empty-message", "--signoff", "--no-signoff", "--no-edit", "--only", "--include",
                  "--reset-author", "--no-gpg-sign", "--verbose"}
COMMIT_VALUE = {"--message", "--file", "--author", "--date", "--cleanup", "--trailer", "--fixup", "--squash",
                "--reuse-message", "--reedit-message"}
SHORT_NOVALUE = set("anqsoiv")
SHORT_VALUE = set("mFCc")
PLAIN = ("Write an agent commit in the plain form: git -C <absolute worktree path> commit [-a] [-n] "
         "[-m '<message>' | -F <file> | -m \"$(cat <<'EOF' ... EOF)\"] [--amend] [-- <paths>], at the top "
         "level of the command, with only GIT_AUTHOR_*/GIT_COMMITTER_* or GIT_EDITOR=true before it, git options "
         "-C, -c user.name/user.email/core.editor=true and --no-pager, full option names, and no $, backtick, "
         "braces or globs outside single quotes. ")


def plain_commit(prefix, git_word, global_opts, args, depth):
    not_plain = S.not_plain
    if depth:
        not_plain.append("a commit inside a shell, eval, here-document, substitution, group, function or loop")
    for w in prefix:
        if ASSIGNMENT.match(w):
            name, value = w.split("=", 1)
            if not (name in SAFE_COMMIT_ENV or (name == "GIT_EDITOR" and value in ("true", ":"))):
                not_plain.append("the setting " + name)
        elif w != "env":
            not_plain.append("the wrapper " + w)
    # DR-347: git spelled plainly (`'git'`, `g\it`, `GIT`, `git-commit` are not).
    if os.path.basename(git_word) != "git" or not (git_word == "git" or os.path.isabs(git_word)) \
            or git_word.raw != git_word:
        not_plain.append("git as " + git_word.raw)
    k = 0
    while k < len(global_opts):
        w = global_opts[k]
        value = global_opts[k + 1] if k + 1 < len(global_opts) else ""
        if w == "-C":
            k += 2
        elif w == "-c" and (value.split("=", 1)[0].lower() in SAFE_COMMIT_CONFIG
                            or value.lower() == "core.editor=true"):
            k += 2
        elif w == "--no-pager":
            k += 1
        else:
            not_plain.append("the git option " + w)
            k += 1
    k = 0
    while k < len(args):
        w = args[k]
        k += 1
        if w == "--":
            break
        if w.startswith("--"):
            name = w.split("=", 1)[0]
            if name in COMMIT_VALUE:
                if "=" not in w:
                    k += 1
            elif name not in COMMIT_NOVALUE or "=" in w:
                not_plain.append("the commit option " + w)
        elif w.startswith("-") and len(w) > 1:
            for n, c in enumerate(w[1:], 1):
                if c in SHORT_VALUE:
                    if n == len(w) - 1:
                        k += 1
                    break
                if c not in SHORT_NOVALUE:
                    not_plain.append("the commit option " + w)
                    break


def adds_ignored(args):
    """True when `git add` may take in an ignored file: `-f` in any short
    cluster or a prefix of `--force`."""
    for w in args:
        if w == "--":
            break
        if w.startswith("--"):
            if len(w) >= 3 and "--force".startswith(w.split("=", 1)[0]):
                return True
        elif w.startswith("-") and "f" in w[1:]:
            return True
    return False


# `git commit` options whose value is the next word (when not attached).
COMMIT_LONG_VALUE = {"--message", "--file", "--author", "--date", "--template", "--reuse-message",
                     "--reedit-message", "--fixup", "--squash", "--cleanup", "--trailer",
                     "--pathspec-from-file"}
# Not `-S`/`--gpg-sign` or `-u`/`--untracked-files`: their value is optional
# and only attached, so the next word is an option of its own (review,
# 2026-12-13: `commit -S -n` skipped the hooks).
COMMIT_SHORT_VALUE = set("mFCct")


def is_prefix(word, option, shortest):
    """`word` is git's unique abbreviation of `option`, at least `shortest`
    long."""
    return len(word) >= len(shortest) and option.startswith(word)


def takes_value(name, options):
    """`name` is one of `options` or an abbreviation git may read as one
    (review 2026-12-16: `--mess` takes the next word as its value)."""
    return len(name) > 2 and any(o.startswith(name) for o in options)


def commit_flags(args):
    """{"no_verify", "amend"} of a commit's own options: `--no-verify`, `-n`
    (also inside a short cluster such as `-anm`) and any prefix of
    `--no-verify` down to `--no-v` (over-counted on purpose), undone only by a
    later `--verify` spelled at least `--veri`; `--amend` down to `--am`.
    Option values are skipped, so a message of `-n` does not count. DR-347:
    "dry_run" only for `--dry-run` spelled in full and not undone by a later
    prefix of `--no-dry-run`."""
    no_verify, amend, dry_run, i = False, False, False, 0
    while i < len(args):
        w = args[i]
        i += 1
        if w == "--":
            break
        if w.startswith("--"):
            name = w.split("=", 1)[0]
            if w == "--dry-run":
                dry_run = True
            elif is_prefix(name, "--no-dry-run", "--no-d"):
                dry_run = False
            elif is_prefix(name, "--no-verify", "--no-v"):
                no_verify = True
            elif is_prefix(name, "--verify", "--veri"):
                no_verify = False
            elif is_prefix(name, "--amend", "--am"):
                amend = True
            elif is_prefix(name, "--no-amend", "--no-am"):
                amend = False
            elif "=" not in w and takes_value(name, COMMIT_LONG_VALUE):
                i += 1  # git's abbreviation (`--mess`) takes the next word too
        elif w.startswith("-") and len(w) > 1:
            for k, c in enumerate(w[1:], 1):
                if c == "n":
                    no_verify = True
                elif c in COMMIT_SHORT_VALUE:
                    if k == len(w) - 1:
                        i += 1  # the value is the next word
                    break
    return {"no_verify": no_verify, "amend": amend, "dry_run": dry_run}


DOC_ROOTS = ("docs/", "_bmad-output/")


def hidden_index_entries(target):
    """Why `git status` may not list every changed file: an assume-unchanged
    or skip-worktree entry (review round 2, M4), or None."""
    rc, out = run_git(["-C", target, "ls-files", "-v", "-z"])
    if rc != 0:
        return "git ls-files cannot be read there"
    for entry in out.split("\0"):
        if entry and (entry[0].islower() or entry[0] == "S"):
            return "%r is marked assume-unchanged or skip-worktree, so git status may hide its changes" % entry[2:]
    return None


def changed_paths(target):
    """Every path `git status` lists in `target` (both sides of a rename),
    or None when the status cannot be read or holds a conflict."""
    rc, out = run_git(["-C", target, "status", "--porcelain", "-uall", "-z"])
    if rc != 0:
        return None
    entries = out.split("\0")
    if entries and entries[-1] == "":
        entries.pop()
    paths, i = [], 0
    while i < len(entries):
        e = entries[i]
        i += 1
        if len(e) < 4 or e[2] != " ":
            return None
        code = e[:2]
        if "U" in code or code in ("AA", "DD"):
            return None
        paths.append(e[3:])
        if "R" in code or "C" in code:
            if i >= len(entries):
                return None
            paths.append(entries[i])
            i += 1
    return paths


def amended_paths(target):
    """The files of the commit `--amend` replaces, or None when it has more
    than one parent or cannot be read."""
    rc, out = run_git(["-C", target, "rev-list", "--parents", "-n", "1", "HEAD"])
    if rc != 0 or not out.split():
        return None
    parents = out.split()[1:]
    if len(parents) > 1:
        return None
    if parents:
        rc, out = run_git(["-C", target, "diff", "--name-only", "-z", "--no-renames", "HEAD~1", "HEAD"])
    else:
        rc, out = run_git(["-C", target, "ls-tree", "-r", "-z", "--name-only", "HEAD"])
    if rc != 0:
        return None
    return [p for p in out.split("\0") if p]


def documents_only(target, amend):
    """(True, None) only when the commit can take in at least one file and
    every one is a plain relative path under docs/ or _bmad-output/; else
    (False, why)."""
    paths = changed_paths(target)
    if paths is None:
        return False, "git status cannot be read there, or shows a conflict"
    if amend:
        old = amended_paths(target)
        if old is None:
            return False, "the commit --amend replaces cannot be read, or is a merge"
        paths = paths + old
    if not paths:
        return False, "nothing is changed there"
    for path in paths:
        if (not path.startswith(DOC_ROOTS) or any(c in path for c in '"\\\n\r')
                or any(part in ("", ".", "..") for part in path.split("/"))):
            return False, "it could take in " + repr(path)
    return True, None


def target_of(paths):
    if not paths:
        return cwd
    path = cwd
    for p in paths:
        path = os.path.join(path, p)
    rc, out = run_git(["-C", path, "rev-parse", "--show-toplevel"])
    if rc == 0 and out.strip():
        return out.strip()
    return path


tool_input = payload.get("tool_input")
command = tool_input.get("command") if isinstance(tool_input, dict) else None

UNPLACED = ("the hook cannot tell which checkout this commit is for, so it cannot be checked. Commit from a "
            "linked worktree, with the commit command alone: git -C <absolute worktree path> commit ... . "
            "Commit refused.")
UNREAD = ("the hook cannot read this command (%s), and it names git or commit, so the hook cannot tell whether "
          "it makes a git commit. Write it in plain shell. Command refused.")
HIDDEN = ("the hook cannot tell whether this command makes a git commit: it runs %s. Run git commit yourself, "
          "in plain form and alone, and run a script only when it is the main checkout's committed copy or "
          "names no git commit. Command refused.")


def unreadable_mention(text):
    """For text the hook cannot parse: it names git or commit at all, or
    holds an escaped byte that could spell them (`\\x67`, `\\u0067`, `\\147`).
    Stricter than mentions(): an alias such as `git ci` names no commit."""
    flat = re.sub(r"[^a-z0-9]", "", text.lower())
    return "git" in flat or "commit" in flat or bool(re.search(r"\\(x[0-9a-f]|u[0-9a-f]|[0-7]{3})", text.lower()))


UNREAD_STARTUP = ("the hook cannot read this command (unclosed quotes, a case statement, an unended here-document "
                  "or unbalanced brackets), and it runs gh or sets a variable that makes a shell or program run "
                  "code (DR-372), so the hook cannot tell whether it makes a git commit. Write it in plain shell. "
                  "Command refused.")
STARTUP_WORD = re.compile(r"(?<![A-Za-z0-9_])(%s|BASH_FUNC_[^\s=]*|LUA_INIT_\w*)=" % "|".join(sorted(STARTUP_ENV)))
GH_WORD = re.compile(r"(?<![A-Za-z0-9_./-])gh(?![A-Za-z0-9_.-])")


def unreadable_startup(text):
    """DR-372 review 1: for text the hook cannot parse, it sets a start-up
    variable or names gh."""
    return bool(STARTUP_WORD.search(text) or GH_WORD.search(text))


UNREAD_SCRIPT = ("the hook cannot read this command (unclosed quotes, a case statement, an unended here-document "
                 "or unbalanced brackets), and it names %s, so the hook cannot tell whether it runs a git commit "
                 "(DR-372). Write it in plain shell. Command refused.")


def unreadable_script(text):
    """Review round 2 (DR-372): for text the hook cannot parse, any word
    could be a script it runs. A word naming an existing file is read as a
    script (refused when it names git and commit and is not the main
    checkout's committed copy); a path with a `/` that does not exist is
    refused (the command may write it). URLs and words with `$` are left
    out. Cost: an unparsable command naming such a path is refused."""
    if "`" in text:
        # Verify-only check (DR-372): a path built by a substitution.
        return "a backtick substitution"
    for tok in re.split(r"[\s;|&()<>`]+", text):
        for t in {re.sub(r"['\"\\]", "", tok), re.sub(r"['\"\\]", "", tok).rsplit("=", 1)[-1]}:
            if not t or t.startswith("-") or "://" in t:
                continue
            # Verify-only check: a path built by an expansion (`$PWD/y`,
            # `${D}/y`) or a glob (`y[2]`, `y?`, `y*`) cannot be read.
            if "$" in t and "/" in t:
                return "the path %s, built by an expansion" % t
            if re.search(r"\[[^\]]+\]|[*?]", t) and t.strip("*?") and not t.startswith("$"):
                return "the word %s, a glob that may name a script" % t
            if "$" in t:
                continue
            path = os.path.expanduser(t)
            full = path if os.path.isabs(path) else os.path.join(cwd, path)
            if os.path.isfile(full):
                why = script_risk(full)
                if why:
                    return "the script %s, %s" % (t, why)
            elif "/" in t and not os.path.exists(full):
                return "the path %s, which does not exist yet" % t
    return None


top = Lexer("")
if isinstance(command, str):
    try:
        top = Lexer(command)
        analyze(top.all(), 0)
        # A variable whose value a program runs (`PAGER=... git log`,
        # `GH_BROWSER=... gh browse`), for whichever program reads it.
        for name in PROGRAM_ENV:
            if name in S.env:
                run_line(name, S.env[name], 1)
        # Variables that change git's config or programs, on any command.
        S.risky += [n for n in S.env if (n.startswith("GIT_") and n not in SAFE_GIT_ENV) or n in CONFIG_ENV
                    or n == "PATH"]
        # A script the command also writes is not the one the hook read.
        for name in S.scripts:
            if name in S.written:
                S.hidden.append("the script %s, which this command also writes" % name)
    except (Unparsed, RecursionError) as e:
        if unreadable_startup(command):
            block(UNREAD_STARTUP)
        why = unreadable_script(command)
        if why:
            block(UNREAD_SCRIPT % why)
        if unreadable_mention(command):
            block(UNREAD % ("too deeply nested" if isinstance(e, RecursionError) else
                            "unclosed quotes, a case statement, an unended here-document or unbalanced brackets"))
        S = Seen({cwd})
        top = Lexer("")
    if S.hidden:
        block(HIDDEN % "; ".join(dict.fromkeys(S.hidden)))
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
    if any(mentions(s) for s in strings):
        block(UNPLACED)
commits, moved, redirected, skipping = S.commits, S.moved, S.redirected, S.skipping
neighbours, writes, forced_adds, not_plain = S.neighbours, S.writes, S.forced_adds, S.not_plain

TERMINAL = ("an agent never commits from the terminal tool: its shell keeps state from earlier commands "
            "(exports, aliases) that the hook cannot see. Commit with the Bash tool: git -C <absolute worktree "
            "path> commit ... . Command refused.")
SKIPPING = ("this command sets %s, which could skip git's hooks or change which hooks run, so the commit would "
            "not be gated. Commit refused.")
RISKY = ("this command sets %s, which makes git run a program or read other config, so the hook cannot tell "
         "whether it commits. Command refused.")
if not commits:
    if S.risky:
        block(RISKY % ", ".join(dict.fromkeys(S.risky)))
    sys.exit(0)

# Review round 2 (M1): the terminal tool's shell keeps exports and aliases
# from earlier commands, so no commit runs there.
if payload.get("tool_name") != "Bash":
    block(TERMINAL)
for paths, _ in commits:
    absolute = any(os.path.isabs(p) for p in paths)
    if redirected or (moved and not absolute) or any(p.dynamic for p in paths):
        block(UNPLACED)

if skipping:
    block(SKIPPING % ", ".join(sorted(set(skipping))))

# The plain form: no expansion outside single quotes anywhere in the command
# (the lexer's features), one double-quoted `"$(cat <<'EOF' ... EOF)"` aside.
why_not = top.features[:1]
if not_plain or why_not:
    block(PLAIN + "This command has %s. Commit refused." % ", ".join(sorted(set(not_plain + why_not))))

ALONE = ("git's pre-commit hook gates this commit while the command runs, so a commit runs alone in its "
         "command: only `git add`, read-only git commands (status, log, diff, show, rev-parse, "
         "merge-base, branch --list, worktree list, remote -v, config --get, ...), `echo`, `printf`, `cat` and "
         "`true` may sit beside it, with no output written to a file. ")
if neighbours:
    block(ALONE + "This one also runs %s. Commit refused." % ", ".join(sorted(set(neighbours))))
if writes:
    block(ALONE + "This one writes %s. Commit refused." % ", ".join(writes))
if S.risky:
    block(RISKY % ", ".join(dict.fromkeys(S.risky)))

# One check per tree; most commands commit once.
targets, any_no_verify, any_gated, any_amend = [], {}, {}, {}
for paths, flags in commits:
    t = target_of(paths)
    if t not in targets:
        targets.append(t)
    any_no_verify[t] = any_no_verify.get(t, False) or flags["no_verify"]
    any_gated[t] = any_gated.get(t, False) or not flags["no_verify"]
    any_amend[t] = any_amend.get(t, False) or (flags["no_verify"] and flags["amend"])


def git_path(target, flag):
    rc, out = run_git(["-C", target, "rev-parse", flag])
    if rc != 0 or not out.strip():
        return None
    return os.path.realpath(os.path.join(target, out.strip()))


# Owner, 2026-12-15 (replacing DR-326's one shared worktree dir): each linked
# worktree's gate builds into its own dir, <base>/<worktree folder name>, the
# base named in .claude/worktree-target-dir (one line; a leading `~/` is
# $HOME), the file .githooks/pre-commit reads too. Neither the base nor the
# dir may be the main checkout's shared dir (the fixed default, the justfile's
# fallback or the CARGO_TARGET_DIR this hook inherits) or the old shared
# worktree dir, or lie inside one; the base never lies inside the repository.
WORKTREE_CONFIG = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))),
                               "worktree-target-dir")
SHARED_DIRS = ("~/cargo-target/agentic-manager", "~/Library/Caches/agentic-manager/target",
               "~/cargo-target/agentic-worktrees")
# The main checkout's dir name and the old shared worktree dir's. APFS ignores
# case, so names and paths are compared case-folded; check_cargo_target.py
# and .githooks/pre-commit count the same dirs as shared.
RESERVED_NAMES = ("agentic-manager", "agentic-worktrees")
SAFE_NAME = re.compile(r"[A-Za-z0-9_-][A-Za-z0-9._-]*\Z")


def within(path, root):
    """`path` is `root` or inside it, ignoring case."""
    path = path.casefold()
    root = root.casefold().rstrip("/")
    return path == root or path.startswith(root + "/")


def name_refusal(name, top, main):
    """Why a worktree folder name cannot name a build dir, or None."""
    if not name or name in (".", "..") or name.startswith(".") or not SAFE_NAME.match(name):
        return ("the worktree folder name %r is unsafe for a build dir (only A-Z a-z 0-9 . _ -, no leading "
                "dot)" % name)
    if name.casefold().endswith(".lock"):
        return "the worktree folder name %r ends in .lock, a gate lock's name" % name
    if name.casefold() in RESERVED_NAMES:
        return ("the worktree folder name %r is the main checkout's dir name or the old shared worktree dir's "
                "(ignoring case)" % name)
    rc, out = run_git(["-C", main, "worktree", "list", "--porcelain", "-z"])
    if rc != 0:
        return "git cannot list the worktrees of " + main
    for field in out.split("\0"):
        if not field.startswith("worktree "):
            continue
        other = os.path.realpath(field[len("worktree "):])
        if other not in (top, main) and os.path.basename(other).casefold() == name.casefold():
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


def worktree_target_dir(target):
    """(the build dir of the linked worktree `target`, None), or (None, why it
    is refused)."""
    base, why = worktree_base()
    if why:
        return None, why
    rc, top = run_git(["-C", target, "rev-parse", "--show-toplevel"])
    main = main_checkout(target)
    if rc != 0 or not top.strip() or not main:
        return None, "git cannot say where the worktree " + target + " and its main checkout are"
    top = os.path.realpath(top.strip())
    real_base = os.path.realpath(base)
    for root in (top, main):
        if within(real_base, root):
            return None, WORKTREE_CONFIG + " names " + real_base + ", inside the repository " + root
    # Inside any other worktree of the repository, too.
    probe = real_base
    while not os.path.isdir(probe) and os.path.dirname(probe) != probe:
        probe = os.path.dirname(probe)
    common = git_path(target, "--git-common-dir")
    if git_path(probe, "--git-common-dir") == common:
        return None, WORKTREE_CONFIG + " names " + real_base + ", inside a worktree of the repository"
    name = os.path.basename(top)
    why = name_refusal(name, top, main)
    if why:
        return None, why
    path = os.path.join(base, name)
    why = dir_refusal(path)
    if why:
        return None, why
    real = os.path.realpath(path)
    # The inherited CARGO_TARGET_DIR is shared only when it is not this
    # worktree's own dir (a session may export its own dir, as AGENTS.md says).
    fixed = {os.path.realpath(os.path.expanduser(p)).casefold() for p in SHARED_DIRS}
    if real.casefold() in fixed:
        return None, "the worktree build dir " + path + " is the shared target dir " + real
    if os.path.dirname(real).casefold() != real_base.casefold():
        return None, "the worktree build dir " + path + " does not resolve inside " + real_base
    return path, None


def shared_dirs():
    shared = {os.path.realpath(os.path.expanduser(p)) for p in SHARED_DIRS}
    inherited = os.environ.get("CARGO_TARGET_DIR")
    if inherited:
        shared.add(os.path.realpath(inherited))
    return shared


def worktree_base():
    """(base, None), or (None, why it is refused)."""
    data = read_regular(WORKTREE_CONFIG)
    try:
        value = data.decode("utf-8").strip() if data is not None else None
    except UnicodeDecodeError:
        value = None
    if value is None:
        return None, "cannot read " + WORKTREE_CONFIG + " as a regular file"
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
    real = os.path.realpath(value)
    for shared in shared_dirs():
        if within(real, shared):
            return None, WORKTREE_CONFIG + " names the shared target dir " + shared + " or a folder inside it"
    if real == "/":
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


def is_linked(target):
    """True only when git says `target` is in a linked worktree."""
    git_dir = git_path(target, "--git-dir")
    common_dir = git_path(target, "--git-common-dir")
    return bool(git_dir and common_dir and git_dir != common_dir)


def main_checkout(target):
    """The main worktree of `target`'s repository (git lists it first)."""
    rc, out = run_git(["-C", target, "worktree", "list", "--porcelain", "-z"])
    if rc != 0:
        return None
    for field in out.split("\0"):
        if field.startswith("worktree "):
            return os.path.realpath(field[len("worktree "):])
        break
    return None


# The files git's pre-commit runs or reads, beside its folder.
HOOK_FILES = (".githooks/pre-commit", ".claude/hooks/gate_lock.py", ".claude/hooks/plan_gate.py",
              ".claude/worktree-target-dir")
INSTALL = " Run `just install-hooks` in the main checkout (core.hooksPath = .githooks). Commit refused."


def check_hooks_installed(target):
    """Refuses unless git's pre-commit will run for a commit in `target`."""
    rc, top = run_git(["-C", target, "rev-parse", "--show-toplevel"])
    main = main_checkout(target)
    if rc != 0 or not top.strip() or not main:
        block("cannot read where %s and its main checkout are, so git's pre-commit hook cannot be "
              "checked." % target + INSTALL)
    top = os.path.realpath(top.strip())
    rc, value = run_git(["-C", target, "config", "--type=path", "--get", "core.hooksPath"])
    value = value.rstrip("\n")
    if rc != 0 or not value:
        block("git's pre-commit hook is not installed for %s: core.hooksPath is not set." % target + INSTALL)
    hooks = os.path.realpath(value if os.path.isabs(value) else os.path.join(top, value))
    allowed = {os.path.realpath(os.path.join(top, ".githooks")), os.path.realpath(os.path.join(main, ".githooks"))}
    if hooks not in allowed:
        block("git's pre-commit hook is not installed for %s: core.hooksPath %r resolves to %s, not this "
              "repository's .githooks." % (target, value, hooks) + INSTALL)
    pre = os.path.join(hooks, "pre-commit")
    if not os.path.isfile(pre):
        block("git's pre-commit hook %s is missing." % pre + INSTALL)
    if not os.access(pre, os.X_OK):
        block("git's pre-commit hook %s is not executable, so git would skip it." % pre + INSTALL)
    # The copy that runs must be the main checkout's committed one: a stale
    # worktree copy, or an edited one, would gate nothing.
    root = os.path.dirname(hooks)
    for rel in HOOK_FILES:
        disk = read_regular(os.path.join(root, rel))
        rc, blob = run_git(["-C", main, "cat-file", "blob", "HEAD:" + rel], text=False)
        if disk is None or rc != 0 or disk != blob:
            block("%s, which git's pre-commit runs or reads for this commit, differs from the one committed in "
                  "the main checkout %s (or one of them is missing). Rebase the worktree on main, or undo the "
                  "edit, so the gate that runs is the reviewed one. Commit refused."
                  % (os.path.join(root, rel), main))


# Every target is checked before the command runs.
for target in targets:
    if not os.path.isdir(target):
        block("cannot enter " + target + " to check this commit.")
    # Owner, 2026-12-13: an agent never runs the gate in the main checkout.
    if not is_linked(target):
        block("this commit is in " + target + ", which is not a linked worktree; an agent never commits "
              "with the gate in the main checkout. Commit from a worktree: git -C <absolute worktree path> "
              "commit ... . Commit refused.")
    check_hooks_installed(target)

for target in targets:
    # --no-verify skips git's pre-commit, so it is allowed only for a
    # documents-only commit (AGENTS.md, 2026-11-24). The status is read now,
    # before the command: a `git add` in it takes only from what it lists.
    if any_no_verify.get(target):
        why = None
        if forced_adds:
            why = "the command runs " + "; ".join("git " + a for a in forced_adds) + \
                  ", which can take in ignored files"
        else:
            ok, why = documents_only(target, any_amend.get(target))
            if not why:
                why = hidden_index_entries(target)
        if why:
            block("--no-verify (or -n) skips git's pre-commit hook, so it is allowed only for a documents-only "
                  "commit (every file it could take in under docs/ or _bmad-output/); in %s %s. Drop "
                  "--no-verify and let git's pre-commit gate it. Commit refused." % (target, why))
    if not any_gated.get(target):
        continue
    # Shared build cache (owner rule, 2026-11-23; structural 2026-12-01): a
    # linked worktree never builds against the shared CARGO_TARGET_DIR; since
    # the owner's 2026-12-15 rule each worktree builds into its own dir,
    # <base>/<worktree folder name>. git's pre-commit takes the lock for its
    # `just check`; here it is only probed.
    wtd, why = worktree_target_dir(target)
    if why:
        block("this commit's gate would build the worktree " + target + " but " + why +
              " (owner, 2026-12-15: each worktree its own build dir under the base, never the shared one). "
              "Commit refused.")
    try:
        with load_gate_lock().held(wtd):
            pass
    except Exception as e:
        reason = str(e)
        if type(e).__name__ != "Refused":
            reason = "cannot lock the target dir: " + reason
        block(reason + ". Commit refused.")
sys.exit(0)
