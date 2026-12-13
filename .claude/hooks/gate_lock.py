# The gate lock and disk floor of a gate's build dir (DR-326; every dir, the
# main checkout's too, since the owner's 2026-12-13 rule): an exclusive advisory
# flock on `<dir>.lock`, beside the dir, held for a whole `just check` run by
# both commit gates. Under the lock, a gate with less than LIMIT bytes free on
# the dir's disk, or free space it cannot read, is refused. The lock never waits (a hook that times out might let the
# command through) and fails closed. The kernel drops the lock when its
# holder dies, so there is no stale lock; the descriptor is not inherited, so
# nothing the gate leaves running keeps it.
#
# check_before_commit.py loads this file to probe the lock and disk (taken and
# released at once; it builds nothing); .githooks/pre-commit runs it as
# `python3 -I gate_lock.py <dir> <command...>`: the command's exit code, or
# HELD / UNAVAILABLE / NO_SPACE (with the reason on stderr) and the command
# does not run.
import contextlib
import fcntl
import os
import shutil
import subprocess
import sys

BUSY = "another gate is running in this target dir; retry when it ends"
HELD = 75
UNAVAILABLE = 74
NO_SPACE = 73
# Owner, 2026-12-13: no gate builds with less than this free.
LIMIT = 50 * 10**9


class Refused(Exception):
    def __init__(self, reason, code):
        Exception.__init__(self, reason)
        self.code = code


def free_bytes(path):
    """Free bytes on the disk of `path`, or of its nearest folder that exists."""
    while True:
        try:
            os.stat(path)
            break
        except FileNotFoundError:
            parent = os.path.dirname(path)
            if parent == path:
                raise
            path = parent
    return shutil.disk_usage(path).free


def check_disk(target_dir):
    path = os.path.realpath(target_dir)
    try:
        free = int(free_bytes(path))
    except Exception as e:
        raise Refused("cannot read the free disk space for %s, so nothing is built: %s" % (path, e), NO_SPACE)
    if free < LIMIT:
        # Rounded down, so the figure never reads as the limit.
        raise Refused("only %.1f GB free on the disk of %s; a gate builds only with 50 GB (%d bytes) or more free"
                      % (free // 10**8 / 10, path, LIMIT), NO_SPACE)


@contextlib.contextmanager
def held(target_dir):
    path = os.path.realpath(target_dir) + ".lock"
    try:
        os.makedirs(os.path.dirname(path), exist_ok=True)
        fd = os.open(path, os.O_RDWR | os.O_CREAT, 0o644)
    except (OSError, ValueError) as e:
        raise Refused("cannot lock the target dir %s: %s" % (target_dir, e), UNAVAILABLE)
    try:
        try:
            fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            raise Refused("%s (%s)" % (BUSY, path), HELD)
        except OSError as e:
            raise Refused("cannot lock the target dir: %s: %s" % (path, e), UNAVAILABLE)
        check_disk(target_dir)
        yield
    finally:
        os.close(fd)


def main(args):
    if len(args) < 2:
        sys.stderr.write("cannot lock the target dir: no dir or no command given\n")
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
    return 1 if rc < 0 or rc in (HELD, UNAVAILABLE, NO_SPACE) else rc


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
