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
# It judges a command only when it runs `git ... commit`: the command is
# tokenized with shlex, split into simple commands at `;`, `&`, `&&`, `||`,
# `|`, newlines, `(`, `)`, `$(` and backticks; env-var prefixes and wrappers
# (`env`, `command`, `exec`, `nohup`, `time`, `sudo`, `xargs`, `nice`,
# `timeout`) are skipped, and git's options before the subcommand (`-C <dir>`,
# `-c k=v`, `--git-dir`, ...) are read. `bash|sh|zsh|dash|ksh -c "<script>"`
# and `eval <words>` are parsed in turn. Words such as `gh run list --commit`
# or `git worktree` are not a commit (2026-12-03 false positives). A command
# shlex cannot parse, one nested too deep, or a payload with no `command`
# string is refused whenever its text holds the words `git` and `commit`.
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
# - anything else runs beside it, other than `git add`, a few git reads,
#   `echo`, `printf`, `cat` and `true`, or output goes to a file: the gate runs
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
# Wrappers that change what the commit is given (xargs adds arguments from
# stdin, sudo another user's config): not allowed beside a commit.
UNSAFE_WRAPPERS = {"xargs", "sudo"}
# git's global options that take the next word as their value.
GIT_VALUE_OPTIONS = {"-C", "-c", "--git-dir", "--work-tree", "--namespace", "--config-env",
                     "--super-prefix", "--exec-path", "--list-cmds", "--attr-source"}
ASSIGNMENT = re.compile(r"^[A-Za-z_][A-Za-z0-9_]*=")
MAX_DEPTH = 6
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
SAFE_NEIGHBOURS = {"true", "false", ":", "echo", "printf", "cat", "head", "tail", "grep", "wc", "fi", "done",
                   "esac"}
# Programs that run a command line given as their own words or text.
INTERPRETERS = {"python", "python3", "perl", "ruby", "node", "osascript", "php", "lua", "tclsh", "awk"}
SAFE_GIT = {None, "add", "status", "log", "diff", "show", "rev-parse"}
moved = []  # not empty: the command changes folder
redirected = []  # not empty: the command points git at another repository
hidden = []  # not empty: a git command whose subcommand cannot be read
skipping = []  # config or environment that can skip git's hooks
neighbours = []  # commands that may not run beside a commit
writes = []  # output redirected to a file
forced_adds = []  # `git add` forms that can take in ignored files
unknown_subs = []  # (`-C` paths, subcommand) that may be an alias
not_plain = []  # why a commit command is not in the accepted plain form
opaque = []  # a command word built by expansion, followed by `commit`
# git options that answer by themselves, with no subcommand.
GIT_ANSWERS = {"--version", "-v", "--help", "-h", "--exec-path", "--html-path", "--man-path", "--info-path"}
REDIRECT = re.compile(r"^\d*(<|>|>>|<<|<<<|>&|<&|&>|&>>|>\||<>)$")
WRITE_OPS = {">", ">>", ">&", "&>", "&>>", ">|", "<>"}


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
        if tok and (all(c in ";&|()\n`" for c in tok)
                    or (all(c in ";&|()<>\n`" for c in tok) and "(" in tok)):
            # `<(` and `>(` open a process substitution: a command too.
            if current:
                commands.append(current)
            current = []
            continue
        if tok in ("<", ">", ">>", "<<", "<<<", ">&", "<&", "&>", "&>>", ">|", "<>"):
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
        if REDIRECT.match(w):
            skip = True
            continue
        out.append(w)
    return out


def note_writes(words):
    """Output redirected to anything but /dev/null or another descriptor."""
    for k, w in enumerate(words):
        m = REDIRECT.match(w)
        if not m or m.group(1) not in WRITE_OPS:
            continue
        target = words[k + 1] if k + 1 < len(words) else ""
        if target == "/dev/null" or (m.group(1) in (">&",) and (target.isdigit() or target == "-")):
            continue
        writes.append(w + " " + target)


def note_assignment(word):
    name = word.split("=", 1)[0]
    if name in GIT_REDIRECTS:
        redirected.append(word)
    if (name.startswith("GIT_") and name not in SAFE_GIT_ENV) or name in CONFIG_ENV:
        skipping.append(name)


def commit_targets(text, depth=0):
    """(`-C` paths, commit flags) of every `git ... commit` in `text`: one
    entry per commit."""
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
        note_writes(words)
        found.extend(commit_in(strip_redirections(words), depth, "<<" in words or "<<-" in words))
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


def config_key_skips(key):
    key = key.split("=", 1)[0].lower()
    return (key == "core.hookspath" or key.startswith("include.") or key.startswith("includeif.")
            or key.startswith("alias."))


def commit_in(words, depth, heredoc=False):
    i = 0
    # Assignments and wrappers before the command word.
    while i < len(words):
        w = words[i]
        if ASSIGNMENT.match(w):
            note_assignment(w)
            i += 1
            continue
        if w in WRAPPERS:
            name = w
            if name in UNSAFE_WRAPPERS:
                neighbours.append(name)
            i += 1
            while i < len(words) and words[i].startswith("-"):
                opt = words[i]
                i += 1
                if name == "env" and (opt.startswith("--chdir")
                                      or (not opt.startswith("--") and "C" in opt)):
                    moved.append(opt)
                    # The folder is the next word, unless attached.
                    if opt == "--chdir" or (opt != "-C" and opt.endswith("C")):
                        i += 1
                if name == "env" and (opt.startswith("--split-string")
                                      or (not opt.startswith("--") and "S" in opt)):
                    # `env -S '<command line>'`: a command the hook cannot read.
                    hidden.append(opt)
                if name == "env" and (opt.startswith("--ignore-environment") or opt.startswith("--unset")
                                      or (not opt.startswith("--") and ("i" in opt or "u" in opt))):
                    skipping.append("env " + opt)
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
    if ("$" in words[i] or "`" in words[i]) and "commit" in rest:
        # `$G commit`, `"$(command -v git)" commit`: git through a variable.
        opaque.append(words[i])
    if cmd in FOLDER_CHANGES:
        moved.append(cmd)
    if cmd == "export":
        for w in rest:
            note_assignment(w)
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
        # A shell reading a here-document the hook has parsed runs nothing
        # else; one reading a script file or a pipe runs what the hook cannot
        # see.
        if j < len(rest) or not heredoc:
            neighbours.append(cmd)
        return []
    if cmd == "eval":
        return commit_targets(" ".join(rest), depth + 1)
    if cmd != "git":
        if cmd not in SAFE_NEIGHBOURS:
            neighbours.append(cmd)
            # Another program running git (`caffeinate git commit`, `find
            # -exec git commit`, `python3 -c "...git...commit..."`): a commit
            # the hook cannot read.
            names = [os.path.basename(w) for w in rest]
            if "git" in names and "commit" in names[names.index("git"):]:
                hidden.append(cmd)
            if (cmd in INTERPRETERS or cmd.startswith("python")) and words_match(" ".join(rest)):
                hidden.append(cmd)
        return []
    paths, configs = [], []
    j = 0
    while j < len(rest):
        w = rest[j]
        if not w.startswith("-"):
            break
        name = w.split("=", 1)[0]
        if name in ("--git-dir", "--work-tree", "--bare"):
            redirected.append(w)
        if name == "--exec-path" and "=" in w:
            skipping.append("--exec-path")
        if name in GIT_VALUE_OPTIONS and "=" not in w:
            value = rest[j + 1] if j + 1 < len(rest) else ""
            if w == "-C":
                paths.append(value)
            if w in ("-c", "--config-env"):
                configs.append(value)
            j += 2
            continue
        if name == "--config-env":
            configs.append(w.split("=", 1)[1])
        j += 1
    for value in configs:
        if config_key_skips(value):
            skipping.append("-c " + value)
    sub = None
    if j < len(rest):
        sub = rest[j]
        if "$" in rest[j] or "`" in rest[j]:
            hidden.append(rest[j])
    elif rest and not all(w in GIT_ANSWERS for w in rest):
        # A substitution split off the subcommand (or an option's value). A
        # bare `git` is only a mention (`command -v git`, a backticked word).
        hidden.append(cmd)
    if sub == "commit":
        plain_commit(words[:i], words[i], rest[:j], rest[j + 1:], depth)
        return [(paths, commit_flags(rest[j + 1:]))]
    if sub not in SAFE_GIT:
        neighbours.append("git " + sub)
    # `--output=<file>` and git's abbreviations of it (`--outp=`) write a file.
    if any(w.startswith("--out") for w in rest[j + 1:]):
        writes.append("git %s --output" % sub)
    if sub and sub not in COMMON_GIT:
        unknown_subs.append((paths, sub))
    if sub == "add" and (configs or adds_ignored(rest[j + 1:])):
        forced_adds.append(" ".join(rest))
    return []


# Common git commands, never an alias (git ignores an alias named like one);
# any other subcommand is looked up.
COMMON_GIT = {"add", "status", "log", "diff", "show", "rev-parse", "commit", "push", "fetch", "pull", "worktree",
              "branch", "checkout", "switch", "merge", "rebase", "stash", "config", "remote", "ls-files",
              "cat-file", "reset", "restore", "rm", "mv", "tag", "clone", "init", "describe", "blame", "grep",
              "cherry-pick", "revert", "am", "apply", "commit-tree", "update-ref", "rev-list", "ls-tree",
              "diff-tree", "merge-base", "reflog", "clean", "format-patch", "symbolic-ref", "for-each-ref",
              "show-ref", "version", "help", "gc", "fsck", "notes", "submodule", "bisect", "shortlog"}


def git_commands():
    rc, out = run_git(["--list-cmds=builtins,main,others"])
    if rc != 0:
        block("cannot list git's commands, so a git alias in this command cannot be checked. Command refused.")
    return set(out.split())


def check_alias(folder, sub, known, depth=0):
    """Refuses when `sub` is an alias that runs `commit` or a shell, or one
    that cannot be read."""
    if sub in known or sub in COMMON_GIT:
        return
    if depth > 5:
        block("the git alias %r nests too deep to be checked. Command refused." % sub)
    rc, value = run_git(["-C", folder, "config", "--get", "alias." + sub])
    if rc != 0:
        return  # no such alias: git refuses the unknown command
    value = value.strip()
    if value.startswith("!"):
        # Review round 2 (M3): a shell alias can commit however it spells it.
        block("the git alias %r runs a shell command (%r); the hook cannot tell whether it commits. Run the "
              "commands yourself. Command refused." % (sub, value))
    try:
        words = shlex.split(value)
    except ValueError:
        block("the git alias %r cannot be read (%r). Command refused." % (sub, value))
    if "commit" in words or any(w.startswith("-c") or w.startswith("--config-env") for w in words):
        block("the git alias %r runs %r, a commit or config the hook cannot check. Run git commit itself. "
              "Command refused." % (sub, value))
    first = next((w for w in words if not w.startswith("-")), None)
    if first:
        check_alias(folder, first, known, depth + 1)


# Review round 2: an allow-list. A commit command is accepted only in plain
# form: `[ASSIGNMENTS] git [-C <abs dir>] [-c user.name=..|user.email=..|
# core.editor=true] [--no-pager] commit <known flags> [-- <paths>]`, at the top
# level, with no expansion anywhere in the command (checked on the text).
SAFE_COMMIT_ENV = {"GIT_AUTHOR_NAME", "GIT_AUTHOR_EMAIL", "GIT_AUTHOR_DATE", "GIT_COMMITTER_NAME",
                   "GIT_COMMITTER_EMAIL", "GIT_COMMITTER_DATE"}
SAFE_COMMIT_CONFIG = {"user.name", "user.email"}
COMMIT_NOVALUE = {"--all", "--no-verify", "--verify", "--amend", "--quiet", "--allow-empty",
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
    if depth:
        not_plain.append("a commit inside a shell, eval, here-document or substitution")
    for w in prefix:
        if ASSIGNMENT.match(w):
            name, value = w.split("=", 1)
            if not (name in SAFE_COMMIT_ENV or (name == "GIT_EDITOR" and value in ("true", ":"))):
                not_plain.append("the setting " + name)
        elif w != "env":
            not_plain.append("the wrapper " + w)
    if os.path.basename(git_word) != "git" or not (git_word == "git" or os.path.isabs(git_word)):
        not_plain.append("git as " + git_word)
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


def inert_text(text):
    """Why `text` (a whole command with a commit) holds an expansion outside
    single quotes, or None. The one substitution allowed is a double-quoted
    `"$(cat <<'EOF' ... EOF)"` message whose here-document is quoted."""
    try:
        outer, bodies = split_heredocs(text)
    except Unparsed:
        return "an unreadable here-document"
    for line, body in bodies:
        for m in HEREDOC.finditer(line):
            if not m.group(2) and ("$" in body or "`" in body):
                return "a here-document with an unquoted end word holding $ or a backtick"
    state, i = None, 0
    while i < len(outer):
        c = outer[i]
        if state == "s":
            if c == "'":
                state = None
        elif state == "d":
            if c == "\\":
                i += 1
            elif c == '"':
                state = None
            elif c == "`":
                return "a backtick"
            elif c == "$":
                if not outer.startswith("$(cat <<", i):
                    return "a $ expansion"
                end = outer.find(")", i)
                if end < 0:
                    return "an unclosed substitution"
                i = end
        else:
            if c == "'":
                state = "s"
            elif c == '"':
                state = "d"
            elif c == "\\":
                i += 1
            elif c == "$":
                return "a $ expansion"
            elif c == "`":
                return "a backtick"
            elif c in "{}*?[":
                return "a " + c
        i += 1
    return None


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


def commit_flags(args):
    """{"no_verify", "amend"} of a commit's own options: `--no-verify`, `-n`
    (also inside a short cluster such as `-anm`) and any prefix of
    `--no-verify` down to `--no-v` (over-counted on purpose), undone only by a
    later `--verify` spelled at least `--veri`; `--amend` down to `--am`.
    Option values are skipped, so a message of `-n` does not count."""
    no_verify, amend, i = False, False, 0
    while i < len(args):
        w = args[i]
        i += 1
        if w == "--":
            break
        if w.startswith("--"):
            name = w.split("=", 1)[0]
            if is_prefix(name, "--no-verify", "--no-v"):
                no_verify = True
            elif is_prefix(name, "--verify", "--veri"):
                no_verify = False
            elif is_prefix(name, "--amend", "--am"):
                amend = True
            elif is_prefix(name, "--no-amend", "--no-am"):
                amend = False
            elif w in COMMIT_LONG_VALUE:
                i += 1
        elif w.startswith("-") and len(w) > 1:
            for k, c in enumerate(w[1:], 1):
                if c == "n":
                    no_verify = True
                elif c in COMMIT_SHORT_VALUE:
                    if k == len(w) - 1:
                        i += 1  # the value is the next word
                    break
    return {"no_verify": no_verify, "amend": amend}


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

if isinstance(command, str):
    try:
        commits = commit_targets(command)
    except (Unparsed, RecursionError):
        if words_match(command):
            block(UNPLACED)
        commits = []
    if (hidden and words_match(command)) or opaque:
        block(UNPLACED)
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
    if any(words_match(s) for s in strings):
        block(UNPLACED)
    commits = []

# A subcommand that is not one of git's own may be an alias for a commit
# (review, 2026-12-13): look each up where it runs.
TERMINAL = ("an agent never commits from the terminal tool: its shell keeps state from earlier commands "
            "(exports, aliases) that the hook cannot see. Commit with the Bash tool: git -C <absolute worktree "
            "path> commit ... . Command refused.")
SKIPPING = ("this command sets %s, which could skip git's hooks or change which hooks run, so the commit would "
            "not be gated. Commit refused.")
if unknown_subs:
    if skipping:
        block(SKIPPING % ", ".join(sorted(set(skipping))))
    own = {"git " + s for _, s in unknown_subs}
    if [n for n in neighbours if n not in own] or moved or redirected:
        # `git config alias.x ... && git x`: the alias the hook reads is not
        # the one that runs.
        block("this command runs a git subcommand that may be an alias (%s) beside other commands or in another "
              "folder, so the hook cannot tell whether it commits. Run it alone. Command refused."
              % ", ".join(sorted({s for _, s in unknown_subs})))
    known = git_commands()
    if payload.get("tool_name") != "Bash" and [s for _, s in unknown_subs if s not in known]:
        block(TERMINAL)
    for paths, sub in unknown_subs:
        if any("$" in p or "`" in p for p in paths):
            block(UNPLACED)
        folder = cwd
        for p in paths:
            folder = os.path.join(folder, p)
        check_alias(folder, sub, known)
        if sub not in known and sub not in COMMON_GIT:
            # help.autocorrect would run the command git guesses (`git comit`).
            rc, value = run_git(["-C", folder, "config", "--get", "help.autocorrect"])
            if rc == 0 and value.strip().lower() not in ("0", "false", "no", "off", "never", "show"):
                block("git's help.autocorrect is %r, so the unknown subcommand %r may run as another one, such "
                      "as commit. Command refused." % (value.strip(), sub))

if not commits:
    sys.exit(0)

# Review round 2 (M1): the terminal tool's shell keeps exports and aliases
# from earlier commands, so no commit runs there.
if payload.get("tool_name") != "Bash":
    block(TERMINAL)
cwd_known = True
for paths, _ in commits:
    absolute = any(os.path.isabs(p) for p in paths)
    if redirected or ((moved or not cwd_known) and not absolute) or any("$" in p or "`" in p for p in paths):
        block(UNPLACED)

if skipping:
    block(SKIPPING % ", ".join(sorted(set(skipping))))

why_not = inert_text(command)
if not_plain or why_not:
    block(PLAIN + "This command has %s. Commit refused." % ", ".join(sorted(set(not_plain + [why_not] if why_not
                                                                                else not_plain))))

ALONE = ("git's pre-commit hook gates this commit while the command runs, so a commit runs alone in its "
         "command: only `git add`, `git status`, `git log`, `git diff`, `git show`, `git rev-parse`, `echo`, "
         "`printf`, `cat` and `true` may sit beside it, with no output written to a file. ")
if neighbours:
    block(ALONE + "This one also runs %s. Commit refused." % ", ".join(sorted(set(neighbours))))
if writes:
    block(ALONE + "This one writes %s. Commit refused." % ", ".join(writes))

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
