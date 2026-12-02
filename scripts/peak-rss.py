#!/usr/bin/env python3
"""Records each test process's peak resident memory, and holds the library's test process to a bound.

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
leaves the runner to record it.

BINARY starts without `PEAK_RSS_RECORD`, which stops a process that takes the record's path from that variable and no
other. The path stays within reach of BINARY and the processes it starts. The lane names the record `peak-rss.txt`
under its `EVIDENCE`: the workspace job sets that variable to `evidence` at the checkout's root, BINARY inherits it,
and a lane started without it uses `evidence` in the directory it started in. `/proc` shows the environment the
runner was started with, `PEAK_RSS_RECORD` in it. The record is a file of BINARY's user in a directory that user can
write, so a process that finds the path in one of these ways can rewrite the record, and `check` reads what it wrote.

`peak-rss.py check RECORD NAME BOUND_MIB` reads RECORD, takes the lines whose file name matches the regular expression
NAME whole, and prints one line with the largest of their peaks, in whole MiB rounded up, and the bound. It exits 0
when that figure is at most BOUND_MIB, and 1 when it is above the bound, when no line matches or when RECORD is
missing. A RECORD that is not UTF-8 text, that holds a line of any file name that is not three fields parted by tabs
with the last 1 to 19 ASCII digits, or whose last line ends with no newline is no evidence of a peak: the check exits 1,
and its one line names RECORD and, for such a line, its number and text.
"""

import os
import re
import signal
import subprocess
import sys
from pathlib import Path


def run(argv):
    # The binary starts without the variable, so a process that takes the record's path from it finds none. The path
    # stays within the binary's reach in the ways the module's doc names.
    record = os.environ.pop("PEAK_RSS_RECORD", None)
    child = subprocess.Popen(argv)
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


def check(record, name, bound_mib):
    pattern = re.compile(name)
    try:
        text = Path(record).read_text(encoding="utf-8")
    except OSError as error:
        print(f"no peak resident memory recorded: {error}")
        return 1
    except UnicodeDecodeError as error:
        print(f"{Path(record).name} is not UTF-8 text: {error}")
        return 1
    # The runner ends each row with a newline, so the text behind the last newline is a row cut short.
    *lines, cut = text.split("\n")
    if cut:
        print(f"{Path(record).name} line {len(lines) + 1} ends with no newline, as a row cut short does: {cut!r}")
        return 1
    peaks = []
    for number, line in enumerate(lines, 1):
        # The peak is 1 to 19 ASCII digits, the most the kernel's figure, a C long, has, as the runner writes it.
        # `int` would also read a sign, an underscore, padding and digits beyond ASCII, and a negative peak as
        # within any bound, and it raises on more digits than the interpreter's limit on integer text.
        row = re.fullmatch(r"([^\t]*)\t([^\t]*)\t([0-9]{1,19})", line)
        if not row:
            print(f"{Path(record).name} line {number} is not a file name, an end and a peak in KiB parted by tabs: "
                  f"{line!r}")
            return 1
        binary, end, peak = row.groups()
        if pattern.fullmatch(binary):
            peaks.append((int(peak), binary, end))
    if not peaks:
        print(f"no peak resident memory recorded for a test process named {name} in {Path(record).name}")
        return 1
    peak, binary, end = max(peaks)
    # Whole MiB, rounded up: a peak above the bound by less than one MiB prints as the bound plus one.
    mib = -(-peak // 1024)
    if mib > bound_mib:
        print(f"the library's test process {binary} ({end}) peaked at {mib} MiB resident, above its bound of "
              f"{bound_mib} MiB")
        return 1
    print(f"the library's test process {binary} ({end}) peaked at {mib} MiB resident, within its bound of "
          f"{bound_mib} MiB")
    return 0


def main(argv):
    if len(argv) >= 2 and argv[0] == "run":
        return run(argv[1:])
    if len(argv) == 4 and argv[0] == "check":
        return check(argv[1], argv[2], int(argv[3]))
    print("usage: peak-rss.py run BINARY [ARGS...] | check RECORD NAME BOUND_MIB", file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
