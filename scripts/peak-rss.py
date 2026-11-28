#!/usr/bin/env python3
"""Records each test process's peak resident memory, and holds the library's test process to a bound.

`peak-rss.py run BINARY [ARGS...]` is the target runner the workspace lane gives Cargo. It starts BINARY with ARGS and
with its own standard streams and environment, waits for it, and appends one line to the file `PEAK_RSS_RECORD` names:

    <file name of BINARY>\t<exit N | signal N>\t<peak resident KiB>

The peak is the kernel's `ru_maxrss` for the waited process: the largest resident set the process, or a descendant it
waited for, reached. The runner then ends as BINARY ended, with its exit status or by its signal, so Cargo reports the
test binary's own outcome.

BINARY stays in the process group the runner was started in, and the runner moves to a group of its own once BINARY
runs. A stop of Cargo's group, which the lane's `deadline` sends as TERM and then KILL, therefore ends BINARY and
leaves the runner to record it.

`peak-rss.py check RECORD NAME BOUND_MIB` reads RECORD, takes the lines whose file name matches the regular expression
NAME whole, and prints one line with the largest of their peaks in MiB and the bound. It exits 0 when that peak is at
most BOUND_MIB, and 1 when it is above the bound, when no line matches or when RECORD is missing.
"""

import os
import re
import signal
import subprocess
import sys
from pathlib import Path


def run(argv):
    record = os.environ.get("PEAK_RSS_RECORD")
    child = subprocess.Popen(argv)
    os.setpgid(0, 0)
    _, status, usage = os.wait4(child.pid, 0)
    if os.WIFSIGNALED(status):
        end, code = f"signal {os.WTERMSIG(status)}", None
    else:
        end, code = f"exit {os.WEXITSTATUS(status)}", os.WEXITSTATUS(status)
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
        lines = Path(record).read_text(encoding="utf-8").splitlines()
    except OSError as error:
        print(f"no peak resident memory recorded: {error}")
        return 1
    rows = [line.split("\t") for line in lines]
    peaks = [(int(peak), binary, end) for binary, end, peak in rows if pattern.fullmatch(binary)]
    if not peaks:
        print(f"no peak resident memory recorded for a test process named {name} in {Path(record).name}")
        return 1
    peak, binary, end = max(peaks)
    mib = peak / 1024
    if mib > bound_mib:
        print(f"the library's test process {binary} ({end}) peaked at {mib:.0f} MiB resident, above its bound of "
              f"{bound_mib} MiB")
        return 1
    print(f"the library's test process {binary} ({end}) peaked at {mib:.0f} MiB resident, within its bound of "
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
