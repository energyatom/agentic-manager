# The gate lock of the one worktree build dir (DR-326): an exclusive advisory
# flock on `<dir>.lock`, beside the dir, held for a whole `just check` run by
# both commit gates. It never waits (a hook that times out might let the
# command through) and fails closed. The kernel drops the lock when its
# holder dies, so there is no stale lock; the descriptor is not inherited, so
# nothing the gate leaves running keeps it.
#
# check_before_commit.py loads this file; .githooks/pre-commit runs it as
# `python3 -I gate_lock.py <dir> <command...>`: the command's exit code, or
# HELD / UNAVAILABLE (with the reason on stderr) and the command does not run.
import contextlib
import fcntl
import os
import subprocess
import sys

BUSY = "another gate is running in the shared worktree dir; retry when it ends"
HELD = 75
UNAVAILABLE = 74


class Refused(Exception):
    def __init__(self, reason, code):
        Exception.__init__(self, reason)
        self.code = code


@contextlib.contextmanager
def held(target_dir):
    path = os.path.realpath(target_dir) + ".lock"
    try:
        os.makedirs(os.path.dirname(path), exist_ok=True)
        fd = os.open(path, os.O_RDWR | os.O_CREAT, 0o644)
    except (OSError, ValueError) as e:
        raise Refused("cannot lock the worktree target dir: %s" % e, UNAVAILABLE)
    try:
        try:
            fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            raise Refused(BUSY, HELD)
        except OSError as e:
            raise Refused("cannot lock the worktree target dir: %s: %s" % (path, e), UNAVAILABLE)
        yield
    finally:
        os.close(fd)


def main(args):
    if len(args) < 2:
        sys.stderr.write("cannot lock the worktree target dir: no dir or no command given\n")
        return UNAVAILABLE
    try:
        with held(args[0]):
            try:
                rc = subprocess.run(args[1:]).returncode
            except OSError as e:
                sys.stderr.write("cannot run %s: %s\n" % (args[1], e))
                return 1
    except Refused as e:
        sys.stderr.write(str(e) + "\n")
        return e.code
    # The command's own exit code must not read as a refusal of the lock.
    return 1 if rc < 0 or rc in (HELD, UNAVAILABLE) else rc


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
