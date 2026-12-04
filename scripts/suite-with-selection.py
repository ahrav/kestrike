#!/usr/bin/env python3
"""Run the workspace suite, then judge the selection that run made.

Usage:
  suite-with-selection.py [CARGO-ARGUMENT...] [-- TEST-ARGUMENT...]

A caller runs this where it would run `cargo test --workspace --no-fail-fast`, from the checkout's root, with the
environment it would give that command: the script changes no variable, so the target directory, the profile and
the toolchain are the caller's. It runs four commands in order, each with the caller's standard input:

1. `cargo test --workspace --no-fail-fast` with the script's own arguments behind it. Both of the suite's streams
   are one file, which Cargo and the test binaries write directly, and the script copies what stands in that
   file to its standard output every tenth of a second while the suite runs and once more when it has ended.
   A caller's log therefore holds the suite's text as the suite wrote it, the two streams in the order of their
   writes, and holds the lines a hung suite printed. The script reads the file 64 KiB at a time, so its memory
   does not grow with what the suite prints. The order is of writes and not of lines: libtest writes an outcome
   line in three writes, and a child of a test that writes on the standard error it inherits can write between
   them, so a line of the file can hold text of both streams. The file stays one all the same. Cargo names each
   target on standard error ahead of what the target's binary prints on standard output, and the judge gives a
   line to the target named last ahead of it, an order two files would not keep. The judge counts a passing
   case from such a line as `select-tests.py` states.
2. `cargo test --workspace -- --list`, both streams into a second file.
3. `cargo test --workspace -- --list --ignored`, both streams into a third file.
   Each listing gets the arguments the caller gave ahead of `--`, so that it reads the build the suite ran and
   builds nothing, and none of those behind `--`: a filter on the run is then no filter on the listing, and the
   judge refuses the run for the tests it filtered out. A test filter ahead of `--` filters the listings as it
   filters the run, and the judge refuses that run too: each target's summary counts the tests a filter left
   out, and the judge takes no count but 0. A listing that ends nonzero is printed on standard error.
4. `select-tests.py run --cfg ordinary --arch ARCH` over the three files and the suite's status, ARCH being what
   `uname -m` prints. The judge's report goes to standard output as one line behind the suite's text, and its
   own lines go to standard error.

The last line on standard error names the four statuses. A status is a command's exit status, or 128 plus the
number of the signal that ended it. The script ends with the first of the four that is nonzero, in the order
above, and with 0 where each is 0: a failed suite ends it with the suite's status whatever the judge says, and
a suite that passed ends it nonzero where a listing failed or the judge refused or could not judge.

The three files and the judge's two outputs stand in a directory that `mkdtemp` makes under `TMPDIR`, and the
script removes the directory before it ends. On SIGTERM, SIGINT or SIGHUP it sends that signal once to the command
that runs, or to the next one it starts where none runs, waits for that command, removes the directory and ends
with 128 plus the signal's number, with no report. It signals the one child it has not yet reaped and no other
process: a test binary that outlives a stopped Cargo is left to the caller, as it is when the caller stops a
plain `cargo test`.

A caller that has stopped reading does not hold a stop back. The script writes to its two streams in pieces of at
most `PIPE_BUF` bytes, each once `select` reports that the stream takes data, so a write to a pipe does not wait,
and it looks for a stop signal ahead of each piece and every tenth of a second while the stream takes none. A
stop then gives up what is left to write: it reaches the command that runs as above, and where it arrives behind
the last command it ends the script the same way. The line that names the signal is written where standard error
takes data at once.

A write that fails, as one does when the caller has closed standard output, ends the script 1 behind Python's
report of the error. The script first sends SIGTERM to the command that runs, waits for it and removes the
directory.

The judgment is a caller's own and credits no record: only a lane's receipt does. Here a process of the suite
holds a descriptor of the suite's file and the listings stand behind the run, where `scripts/rust-lane.sh
workspace` judges its listings ahead of the suite and copies the suite's output through a pipe of its own.
"""

import os
import select
import shutil
import signal
import subprocess
import sys
import tempfile

JUDGE = os.path.join(os.path.dirname(os.path.realpath(__file__)), "select-tests.py")
STOPS = (signal.SIGTERM, signal.SIGINT, signal.SIGHUP)
# The descriptors of the caller's two streams.
OUT, ERR = 1, 2
# The most bytes of a file that the script holds at once while it copies the file to a stream.
PIECE = 1 << 16
# The stop signals that have arrived, in their order.
stopped = []


class Stop(Exception):
    """A stop signal arrived, and the command that ran then has ended or no command ran."""


def run(argv, stdout, stderr=subprocess.STDOUT, waiting=lambda: None):
    """Run `argv` with `stdout` and `stderr` as its streams, calling `waiting` every tenth of a second, and return
    its status. The first stop signal to arrive is sent to the command once, and `Stop` is raised when the command
    has ended. Where `waiting` raises another error, the command is sent SIGTERM and waited for ahead of the
    error. `send_signal` signals a child this process has not reaped and nothing else."""
    child = subprocess.Popen(argv, stdout=stdout, stderr=stderr)
    sent = False
    try:
        while True:
            if stopped and not sent:
                child.send_signal(stopped[0])
                sent = True
            try:
                code = child.wait(timeout=0.1)
            except subprocess.TimeoutExpired:
                try:
                    waiting()
                except Stop:
                    # The stop that ended the write is sent to the command at the loop's head.
                    pass
                continue
            if stopped:
                raise Stop
            return code if code >= 0 else 128 - code
    finally:
        if child.returncode is None:
            child.send_signal(signal.SIGTERM)
            child.wait()


def put(sink, data):
    """Write `data` to the descriptor `sink`, and raise `Stop` where a stop signal has arrived before the sink took
    all of it. A piece is at most `PIPE_BUF` bytes and is written once `select` reports that the sink takes data:
    a pipe that takes data takes that many bytes whole, so the write does not wait, and a stop that arrives
    behind the look for one is seen ahead of the next piece. A write that waited with nothing moved would start
    again behind the signal's handler and wait on."""
    left = memoryview(data)
    while left:
        if stopped:
            raise Stop
        if select.select([], [sink], [], 0.1)[1]:
            left = left[os.write(sink, left[:select.PIPE_BUF]):]


def copy(source, sink):
    """Write what `source` holds from its position onward to the descriptor `sink`, with at most `PIECE` bytes of
    it in memory at a time."""
    while True:
        data = source.read(PIECE)
        if not data:
            return
        put(sink, data)


def judged(work, arguments):
    """Run the suite, the listings and the judge with their files under `work`, and return the script's status."""
    output, listing, ignored, report, lines = (
        os.path.join(work, name) for name in ("run.txt", "list.txt", "ignored.txt", "report.json", "judge.txt"))
    cut = arguments.index("--") if "--" in arguments else len(arguments)
    listed = ["cargo", "test", "--workspace", *arguments[:cut], "--", "--list"]
    with open(output, "wb") as sink, open(output, "rb") as written:
        statuses = [run(["cargo", "test", "--workspace", "--no-fail-fast", *arguments], sink,
                        waiting=lambda: copy(written, OUT))]
        copy(written, OUT)
    for path, command in ((listing, listed), (ignored, [*listed, "--ignored"])):
        with open(path, "wb") as sink:
            statuses.append(run(command, sink))
        if statuses[-1]:
            with open(path, "rb") as failed:
                copy(failed, ERR)
    arch = subprocess.run(["uname", "-m"], stdout=subprocess.PIPE, text=True, check=False).stdout.strip()
    with open(report, "wb") as sink, open(lines, "wb") as errors:
        statuses.append(run([sys.executable, JUDGE, "run", "--cfg", "ordinary", "--arch", arch, "--list", listing,
                             "--ignored", ignored, "--output", output, "--exit", str(statuses[0])], sink, errors))
    for path, sink in ((report, OUT), (lines, ERR)):
        with open(path, "rb") as source:
            copy(source, sink)
    code = next((status for status in statuses if status), 0)
    put(ERR, f"suite-with-selection: exit {code}: the suite ended {statuses[0]}, the listing {statuses[1]}, "
             f"the ignored listing {statuses[2]}, the selection judge {statuses[3]}\n".encode())
    return code


def main(arguments):
    for signum in STOPS:
        signal.signal(signum, lambda number, _frame: stopped.append(signal.Signals(number)))
    work = tempfile.mkdtemp(prefix="suite-with-selection.")
    try:
        return judged(work, arguments)
    except Stop:
        if select.select([], [ERR], [], 0)[1]:
            os.write(ERR, f"suite-with-selection: stopped by signal {int(stopped[0])}\n".encode())
        return 128 + stopped[0]
    finally:
        shutil.rmtree(work)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
