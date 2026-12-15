# kestrike-judges

The library of the verification contract's judges. A judge decides one row
of `verification/ledger.json` per run: it runs one cargo test on a fresh
scratch copy of the tree, decides the outcome from the tool's recorded
output, and writes one receipt. This crate holds the parts every lane's
judge shares. This part holds the phase runner and the strict reads of the
ledger and the project file; the verdict on libtest's lines and the receipt's
paths stand beside them.

## Phases

`phase::run` starts one phase's program in a process group of its own, with
`stdin` read from `/dev/null` and `stdout` and `stderr` copied into
`<name>.out` and `<name>.err`. The forked child writes its process id to the
runner and waits for one release byte before it starts the program; the
runner writes the group id into `<name>.pgid`, syncs it, and only then
writes that byte, so the program and every process it starts run behind a
recorded group id. The phase writes its end into
`<name>.status`, one line of `exit N`, `signal N` (a signal the judge did not
send), `sent 124`, `sent 130`, `sent 143`, `cut out` or `cut err` (the stream
that passed its bound), or `unstarted`. The program gets
`PATH`, `HOME`, `TMPDIR`, `RUSTUP_HOME`, `CARGO_HOME` and
`SPDK_PKG_CONFIG_PATH` from the judge and the phase's own variables; every
other variable is cleared. The program itself has a parent-death SIGKILL,
which the kernel sends when the runner's thread that forked it ends, and
that thread lives until the program is reaped; a judge that dies before the
release ends the child unstarted. The other members of its group have no
parent-death signal, and a grader stops them by the group id in
`<name>.pgid`. The program starts
with descriptors 0, 1 and 2 alone: every other descriptor is marked
close-on-exec ahead of `execve`, the signal mask of the thread that called
`phase::run`, and SIGXFSZ at its default. The runner
tries the paths `execvp` tries (a name with a slash as given, another name
in each directory of the phase's `PATH`, made absolute from the judge's and
the phase's directory), goes on after the errors `execvp` goes on after, and
starts the program by `execve` alone, so a file the kernel cannot run
(`ENOEXEC`) is `unstarted`, with no shell. A phase's name is one path
component and its program the first word of a nonempty `argv`.

A phase's deadline is a count of whole seconds on `CLOCK_MONOTONIC`, the
clock of Rust's `Instant` on Linux, which stops while the host is suspended.
It runs from the spawn, after the phase's files are created, to the
program's exit and the end of both its output streams, and it covers the
launch: the fork, the child's steps ahead of `execve`, the group id's record
and the release. A deadline or a stop that comes during the launch sends
SIGKILL to the child and its group, closes the release, waits up to 10
seconds for the start to return, reaps the child, and records `sent 124`,
`sent 130` or `sent 143` once the group id's record has ended. A deadline and two
graces that `Instant` cannot hold are refused before any file is created; a
grace of zero sends SIGKILL with SIGTERM. Before any file, the runner also
refuses an existing `<name>.out`, `.err`, `.pgid`, `.status` or
`.status.partial` and a soft file-size limit (`RLIMIT_FSIZE`) under which a
stream file of 64 MiB and one byte would raise SIGXFSZ, and, once no stop is
pending, a kernel that refuses `PIDFD_SIGNAL_PROCESS_GROUP` on a descriptor
of the judge itself. A stop flag that holds SIGINT or
SIGTERM before the spawn, read before the phase's files are created and
again after, records `sent 130` or `sent 143` and starts nothing: a stop
read before the files leaves `<name>.status` alone, and one read after them
leaves it beside the empty `<name>.out`, `<name>.err` and `<name>.pgid`.

The phase sends SIGTERM to the group at the deadline, once the judge's stop
flag holds SIGINT or SIGTERM, once a stream passes its bound, or once a
stream copy, a stream's sync or the
group id's record fails; it sends SIGKILL to the program itself and then to
the group a grace of whole seconds after that send, or at once when the
program and both streams have ended. A group signal that the kernel refuses
with another error than an empty group (`ESRCH`) refuses the phase. It records 124, 130 or 143; an end it first observes at or after the
deadline, or with the stop flag set, is recorded as that stop, and so is a
program that outlives its SIGKILL by a grace, which a thread of the judge
reaps once it ends. A stop flag of another signal, a failed stream copy,
sync or record, and an unsynced spawn diagnostic are refused. Each stream
file keeps at most 64 MiB and one byte more. A stream that passes 64 MiB is
cut: its copy keeps the one byte more, reads and drops the rest, and the
phase records `cut out` or `cut err`, unless a stop came first, whose code
stands. Each copy reads its pipe without blocking, in polls of 20
milliseconds, and ends at the pipe's end or once the runner cancels it. The
runner cancels both copies once it has its end, and on every return, an
unwind included; a phase writes its status only once both copies have ended
and synced their files and the group id has synced, within a grace and at
least one second, so no stream file changes after its status. A copy that
does not end within that bound, a failed copy and a failed sync refuse the
phase with no status. Each record is written into
`<file>.partial`, synced, and renamed to its name with `RENAME_NOREPLACE`, so
the name appears once the record is synced and never replaces an entry; a
record whose write or sync fails is removed. The runner's own threads block
every signal but the ones a fault raises, so a handler installed without
`SA_RESTART` interrupts none of their copies, records and waits.

The phase signals its group and waits for its program through a process
descriptor (`pidfd_open`, and `pidfd_send_signal` with
`PIDFD_SIGNAL_PROCESS_GROUP`, which takes Linux 6.9), so each signal reaches
the group the program leads and no group that later takes its number. The
program's exit is observed with `WNOWAIT` and reaped only after the last
signal to its group. The runner rests on the sole-waiter invariant, which the
caller keeps: the calling process is its child's sole waiter, it
reaps its children by their own ids alone, and SIGCHLD leaves an exited child
waitable. `phase::run` refuses a SIGCHLD that is ignored or carries
`SA_NOCLDWAIT`, and a wait or a reap that another waiter answers ends the
phase with SIGKILL to the group and a refusal. Each return after the spawn,
an unwind included, sends SIGKILL to the group and reaps the program, or,
where the program has not ended within 10 seconds of that SIGKILL, hands it
to a thread that reaps it; a program that outlived the watcher's own SIGKILL
by a grace goes to that thread at once. Where no thread starts, the program
stays unreaped until the judge ends.

## The ledger and the project file

`ledger::Root` holds a checkout's root open, and `ledger::row` and
`ledger::pins` open their file beneath it: a path that an absolute name, a
`..` or a symbolic link would take out of the root is refused, as is a link
with an absolute target, and a relative link that stays beneath it is
followed. A descriptor 0 that `openat2` returns while descriptor 0 was open
before is refused and left open, and `openat2` is retried up to 8 times on
`EINTR` or `EAGAIN`. `ledger::row` reads the ledger of
schema 1 and the one row whose `id` is the row id: another schema, no row,
several rows, a row with no string `id`, and a row with no string `judge`
are refused. A JSON key that occurs twice in an object and trailing text are
refused. `ledger::pins` reads the one `tools:` block list of the project
file, each item `- <name> <version>` at the first item's indentation (a plain
name, and a version of one or more words, such as TLC's `2.0 2026-10-06`,
that opens with no YAML indicator and holds no `: `), and
refuses a top-level line that is no `<key>:` entry with a plain key of ASCII
letters, digits, `_`, `-` and `.`, an indentation of another character than
a space, a `tools` key with a value, a top-level quoted or flow value that
its line leaves open, a second `tools:` list, a repeated
tool, another item form, a tools item with a space character other than a
space or a tab, a line break other than a line feed (a carriage return but
the one that ends a line before its line feed, a
vertical tab, a form feed, U+001C to U+001E, U+0085, U+2028 and U+2029) and
a wanted tool with
no pin. A `#` opens a comment at a line's start or after a space or a tab,
and a line's end loses its spaces and tabs alone. A read refuses what is no
regular file, a FIFO included, and a file of more than 64 MiB; `ledger::row`,
`ledger::pins` and `ledger::json` refuse a document of more than 16 MiB
before they decode it, and `ledger::row` and `ledger::json` refuse a JSON
document of more than 1,048,576 values, nested ones included, as they
decode it.

## Checks

The crate stands in a workspace of its own, with its own `Cargo.lock`, so no
job of the root workspace builds it. Run its cases with

```sh
cargo test --locked --manifest-path verification/judges/Cargo.toml --target-dir <outside the tree>
cargo clippy --locked --manifest-path verification/judges/Cargo.toml --all-targets --target-dir <outside the tree> -- -D warnings
rustfmt --edition 2024 --check verification/judges/src/*.rs
```

The cases run no cargo test of the repository: the phase cases run `sh`
stand-ins.
