#!/usr/bin/env python3
"""Records a process's peak resident memory, and holds a recorded process to a bound.

`peak-rss.py run BINARY [ARGS...]` is the target runner the workspace lane gives Cargo. The lane names it by its path
from the checkout's root, and Cargo starts that file as the program, so the file is executable. It starts BINARY with
ARGS, with its own standard streams and with its own environment less `PEAK_RSS_RECORD`, waits for it, and appends one
line to the file `PEAK_RSS_RECORD` names:

    <file name of BINARY>\t<exit N | signal N>\t<peak resident KiB>

The peak is the kernel's `ru_maxrss` for the waited process: the largest resident set the process, or a descendant it
waited for, reached. The runner then ends as BINARY ended, with its exit status or by its signal, so Cargo reports the
test binary's own outcome.

BINARY stays in the process group the runner was started in, and the runner moves to a group of its own once BINARY
runs. A stop of Cargo's group, which the lane's `deadline` sends as TERM and then KILL, therefore ends BINARY and
leaves the runner to record it. A runner that leads its session cannot leave its group, which the kernel refuses a
session leader, and stays in it: the workspace lane starts each of its build steps so, as `deadline`'s own command
with Cargo as BINARY, and the row then holds the largest resident set among Cargo and the compilers it waited for.
A stop of that group ends the runner with BINARY, and no row stands for a step that was stopped.

BINARY starts without `PEAK_RSS_RECORD`, which stops a process that takes the record's path from that variable and no
other. The path stays within reach of BINARY and the processes it starts. The lane names the record `peak-rss.txt`
under its `EVIDENCE`: the workspace job sets that variable to `evidence` at the checkout's root, BINARY inherits it,
and a lane started without it uses `evidence` in the directory it started in. `/proc` shows the environment the
runner was started with, `PEAK_RSS_RECORD` in it. The record is a file of BINARY's user in a directory that user can
write, so a process that finds the path in one of these ways can rewrite the record, and `check` reads what it wrote,
unless the runner holds the directory.

With `PEAK_RSS_HOLD` naming a directory, the runner starts BINARY, without that variable as well, in a Landlock domain
of its own (landlock(7)), which BINARY and every process it starts or leaves behind stay in. The domain leaves reading
alone and allows a change, a write, a truncation, a new or removed entry, a rename or a link, below each entry that
stood beside the directory or beside a directory above it when BINARY started, and nowhere else. So no process of the
domain opens a file under the directory to change it or changes a name there or on the directory's path, and none makes
an entry directly in a directory above it. A file a process holds open from before the domain is not opened in it: the
kernel checks a write or a truncation where the file is opened. The kernel also gives a process of a domain no access to
the memory, the environment, the root or the working directory of a process outside it, the runner's and Cargo's
included, through `/proc` or by tracing. BINARY keeps its user, its groups and the mounts it started with, and makes no
other: the kernel refuses mount(2) and pivot_root(2) to a process of a domain that handles file-system rights, in a user
namespace of its own too, so a test that mounts does not run as it runs unheld. It starts with `no_new_privs` set, which
a domain needs, so a set-user-ID program it runs gains nothing. Where the kernel refuses the domain, BINARY does not
start: the runner writes the refusal to standard error, records no line and exits 1. The hold covers the named directory
alone. BINARY writes every other file its user may write, the checkout's own files among them, and signals that user's
processes; a service that acts for that user on request, over a socket, acts for BINARY; and where a second mount shows
the directory at another path, BINARY writes it there. BINARY's standard streams stay the runner's, whatever file they
are: where one is a file under the directory, BINARY writes and truncates that file through the stream. The workspace
lane starts the suite with a pipe as its standard output and error and copies the pipe into `run.txt` itself, so no
stream of BINARY is a file there.

`peak-rss.py holds DIRECTORY` exits 0 when this host lets the runner hold DIRECTORY so: it starts, as `run` would, a
process that tries to make a file in DIRECTORY, and the kernel refuses the file. The file's name is the call's own,
`peak-rss.py.holds.` and 32 hexadecimal digits of the system's random source, so no entry stands at it, whatever a
process left in DIRECTORY before the call. Otherwise it writes one line with the
reason to standard error and exits 1. A trying process that has not ended in PROBE_SECONDS is killed, and that is such a
reason. The bound runs from the trying process's start: the building of the domain before it is the caller's to bound,
as the lane does with its `deadline`. The kernel offers such a domain from Linux 6.2 with Landlock among its security
modules. The runner holds no directory named through a link or by a path that is not absolute, none with the temporary
directory, `TMPDIR` or `/tmp`, above it, the directory itself or below it, where a held binary could make no temporary
file, and none with the home directory, `HOME`, the directory itself or below it, where a held binary could make nothing
of its own.

`peak-rss.py check RECORD NAME BOUND_MIB [WHAT]` reads RECORD, takes the lines whose file name matches the regular
expression NAME whole, and prints one line with the largest of their peaks, in whole MiB rounded up, and the bound.
The line names the process as WHAT, `the library's test process` where none is given. It exits 0
when that figure is at most BOUND_MIB, and 1 when it is above the bound, when no line matches or when RECORD is
missing. A RECORD that is not UTF-8 text, that holds a line of any file name that is not three fields parted by tabs
with the last 1 to 19 ASCII digits, or whose last line ends with no newline is no evidence of a peak: the check exits 1,
and its one line names RECORD and, for such a line, its number and text. The check reads RECORD's bytes and ends a row
at a newline alone: a carriage return is a character of the field it stands in, and one ahead of the newline leaves
the last field no peak. The workspace receipt names the record's digest, and `scripts/verify-receipts.py credit` gives
the bytes of that digest to the same check, `verdict`, under the lane's NAME and BOUND_MIB.
"""

import ctypes
import functools
import os
import re
import secrets
import signal
import stat
import struct
import subprocess
import sys
from pathlib import Path

# The numbers of landlock_create_ruleset(2), landlock_add_rule(2) and landlock_restrict_self(2), the same on every
# architecture, and of prctl(2)'s PR_SET_NO_NEW_PRIVS.
LANDLOCK_CREATE_RULESET, LANDLOCK_ADD_RULE, LANDLOCK_RESTRICT_SELF, NO_NEW_PRIVS = 444, 445, 446, 38
# The one kind of rule a file-system ruleset takes, LANDLOCK_RULE_PATH_BENEATH: rights below an open file.
PATH_BENEATH = 1
# The file-system rights of <linux/landlock.h> that change a file or a directory: WRITE_FILE, the REMOVE and MAKE
# rights of every file type, REFER and TRUNCATE. A kernel without TRUNCATE, before Linux 6.2, refuses the set. Of
# them a rule on a file may carry WRITE_FILE and TRUNCATE.
CHANGES, FILE_CHANGES = 1 << 1 | 0x1FF << 4 | 1 << 13 | 1 << 14, 1 << 1 | 1 << 14
# The seconds `holds` gives the process that tries the hold: it starts an interpreter and opens one file.
PROBE_SECONDS = 10


def hold(directory):
    """Puts the calling process, which is about to become the binary, in a Landlock domain where no file under
    `directory` and no name on its path can be changed. On a refusal it writes the reason to standard error and
    raises."""
    libc = ctypes.CDLL(None, use_errno=True)

    def kernel(name, call, *arguments):
        result = call(*arguments)
        if result < 0:
            raise OSError(f"{name}: {os.strerror(ctypes.get_errno())}")
        return result

    try:
        # A link in the path is a name a process may put elsewhere, and the rules below follow the physical path.
        if os.path.realpath(directory) != directory:
            raise OSError(f"the path is not the directory's physical path, {os.path.realpath(directory)}")
        # A held process makes no entry directly in a directory above `directory`, and none in `directory` or below
        # it, so a suite whose temporary directory is one of those would fail held.
        temporary = os.path.realpath(os.environ.get("TMPDIR") or "/tmp")
        if Path(temporary) in Path(directory).parents:
            raise OSError(f"the temporary directory {temporary} is above it, where a held process makes no entry")
        if Path(directory) in (Path(temporary), *Path(temporary).parents):
            raise OSError(f"the temporary directory {temporary} is in it, where a held process makes no entry")
        # Nor does a binary whose home directory is `directory` or below it make anything of its own there.
        home = os.path.realpath(os.environ["HOME"]) if os.environ.get("HOME") else None
        if home and Path(directory) in (Path(home), *Path(home).parents):
            raise OSError(f"the home directory {home} is in it, where a held process makes no entry")
        ruleset = kernel("landlock_create_ruleset", libc.syscall, LANDLOCK_CREATE_RULESET, struct.pack("=Q", CHANGES),
                         8, 0)
        # A domain allows a change where a rule on the changed file's directory, or on a directory above that one,
        # allows it. Each entry beside `directory`, and beside each directory above it, gets a rule; `directory` and
        # the directories above it get none. An entry is opened as itself: a rule on the target of a link that
        # leads above `directory` would allow every change below that target.
        below = Path(directory)
        for above in below.parents:
            with os.scandir(above) as entries:
                names = [entry.name for entry in entries if entry.name != below.name]
            parent = os.open(above, os.O_PATH | os.O_DIRECTORY)
            for name in names:
                try:
                    beside = os.open(name, os.O_PATH | os.O_NOFOLLOW, dir_fd=parent)
                except FileNotFoundError:
                    # Another process removed the entry since the listing.
                    continue
                allowed = CHANGES if stat.S_ISDIR(os.fstat(beside).st_mode) else FILE_CHANGES
                kernel("landlock_add_rule", libc.syscall, LANDLOCK_ADD_RULE, ruleset, PATH_BENEATH,
                       struct.pack("=Qi", allowed, beside), 0)
                os.close(beside)
            os.close(parent)
            below = above
        kernel("prctl(PR_SET_NO_NEW_PRIVS)", libc.prctl, NO_NEW_PRIVS, 1, 0, 0, 0)
        kernel("landlock_restrict_self", libc.syscall, LANDLOCK_RESTRICT_SELF, ruleset, 0)
        os.close(ruleset)
    except OSError as error:
        os.write(2, f"peak-rss.py: no Landlock domain holds {directory}: {error}\n".encode())
        raise


def run(argv):
    # The binary starts without the variable, so a process that takes the record's path from it finds none. The path
    # stays within the binary's reach in the ways the module's doc names. With `PEAK_RSS_HOLD` naming the record's
    # directory, the binary starts where it can change nothing there.
    record = os.environ.pop("PEAK_RSS_RECORD", None)
    held = os.environ.pop("PEAK_RSS_HOLD", None)
    try:
        child = subprocess.Popen(argv, preexec_fn=functools.partial(hold, held) if held else None)
    except subprocess.SubprocessError:
        # The hold was refused and said why. The binary did not start, so no line stands for it.
        return 1
    # The kernel refuses a session leader a group other than its own, so such a runner stays where it is.
    if os.getsid(0) != os.getpid():
        os.setpgid(0, 0)
    _, status, usage = os.wait4(child.pid, 0)
    if os.WIFSIGNALED(status):
        end, code = f"signal {os.WTERMSIG(status)}", None
    else:
        end, code = f"exit {os.WEXITSTATUS(status)}", os.WEXITSTATUS(status)
    # `os.wait4` reaped the child, which the Popen object cannot learn by a wait of its own. The object takes the end
    # here, so it does not warn of a running child when it is freed.
    child.returncode = os.waitstatus_to_exitcode(status)
    try:
        with open(record or "", "a", encoding="utf-8") as out:
            out.write(f"{Path(argv[0]).name}\t{end}\t{usage.ru_maxrss}\n")
    except OSError as error:
        # The runner preserves the binary's exit status when recording fails.
        print(f"peak-rss.py: recording to PEAK_RSS_RECORD={record!r} failed: {error}", file=sys.stderr)
    if code is None:
        number = os.WTERMSIG(status)
        if number not in (signal.SIGKILL, signal.SIGSTOP):
            signal.signal(number, signal.SIG_DFL)
        os.kill(os.getpid(), number)
        return 128 + number
    return code


def verdict(data, record, name, bound_mib, what="the library's test process"):
    """Returns the exit status and the one line of `check` for `data`, the bytes of the record whose file name is
    `record`, with the process named as `what`. The lane's `check` and the credit of a workspace receipt, `peak_gap`
    of scripts/verify-receipts.py, both
    judge a record's bytes here, so one record has one verdict. A row ends at a newline and nowhere else: a carriage
    return is a character of the field it stands in, and one at a row's end leaves the last field no peak."""
    pattern = re.compile(name)
    try:
        text = data.decode("utf-8")
    except UnicodeDecodeError as error:
        return 1, f"{record} is not UTF-8 text: {error}"
    # The runner ends each row with a newline, so the text behind the last newline is a row cut short.
    *lines, cut = text.split("\n")
    if cut:
        return 1, f"{record} line {len(lines) + 1} ends with no newline, as a row cut short does: {cut!r}"
    peaks = []
    for number, line in enumerate(lines, 1):
        # The peak is 1 to 19 ASCII digits, the most the kernel's figure, a C long, has, as the runner writes it.
        # `int` would also read a sign, an underscore, padding and digits beyond ASCII, and a negative peak as
        # within any bound, and it raises on more digits than the interpreter's limit on integer text.
        row = re.fullmatch(r"([^\t]*)\t([^\t]*)\t([0-9]{1,19})", line)
        if not row:
            return 1, f"{record} line {number} is not a file name, an end and a peak in KiB parted by tabs: {line!r}"
        binary, end, peak = row.groups()
        if pattern.fullmatch(binary):
            peaks.append((int(peak), binary, end))
    if not peaks:
        return 1, f"no peak resident memory recorded for a test process named {name} in {record}"
    peak, binary, end = max(peaks)
    # Whole MiB, rounded up: a peak above the bound by less than one MiB prints as the bound plus one.
    mib = -(-peak // 1024)
    if mib > bound_mib:
        return 1, f"{what} {binary} ({end}) peaked at {mib} MiB resident, above its bound of {bound_mib} MiB"
    return 0, f"{what} {binary} ({end}) peaked at {mib} MiB resident, within its bound of {bound_mib} MiB"


def check(record, name, bound_mib, *what):
    try:
        data = Path(record).read_bytes()
    except OSError as error:
        print(f"no peak resident memory recorded: {error}")
        return 1
    code, line = verdict(data, Path(record).name, name, bound_mib, *what)
    print(line)
    return code


def holds(directory):
    # The trying process starts as a binary of `run` does, so its answer is the kernel's for such a binary. It makes
    # the file only where the hold does not hold, and then removes it and exits 3. Where an entry stands at the name,
    # the kernel answers the exclusive create with the name-exists error ahead of the domain's refusal, which says
    # nothing of the hold, so the name is this call's own: no process that ran before the call left an entry at it.
    # Any other failure is its own traceback. One that has not ended in PROBE_SECONDS is killed and waited for.
    tries = [sys.executable, "-c", "import os, sys\ntry:\n    os.close(os.open(sys.argv[1], os.O_WRONLY | os.O_CREAT | "
             "os.O_EXCL))\nexcept PermissionError:\n    sys.exit(0)\nos.unlink(sys.argv[1])\nsys.exit(3)",
             os.path.join(directory, f"peak-rss.py.holds.{secrets.token_hex(16)}")]
    try:
        made = subprocess.run(tries, preexec_fn=functools.partial(hold, directory), check=False,
                              timeout=PROBE_SECONDS).returncode
    except subprocess.TimeoutExpired:
        print(f"peak-rss.py: a process started with {directory} held did not end in {PROBE_SECONDS} seconds",
              file=sys.stderr)
        return 1
    except subprocess.SubprocessError:
        return 1
    if made == 3:
        print(f"peak-rss.py: a process started with {directory} held made a file in it", file=sys.stderr)
    return 1 if made else 0


def main(argv):
    if len(argv) >= 2 and argv[0] == "run":
        return run(argv[1:])
    if len(argv) in (4, 5) and argv[0] == "check":
        return check(argv[1], argv[2], int(argv[3]), *argv[4:])
    if len(argv) == 2 and argv[0] == "holds":
        return holds(argv[1])
    print("usage: peak-rss.py run BINARY [ARGS...] | check RECORD NAME BOUND_MIB [WHAT] | holds DIRECTORY",
          file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
