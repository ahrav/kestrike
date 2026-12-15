# kestrike-judges

The library of the verification contract's judges. A judge decides one row
of `verification/ledger.json` per run: it runs one cargo test on a fresh
scratch copy of the tree, decides the outcome from the tool's recorded
output, and writes one receipt. This crate holds the parts every lane's
judge shares: the phase runner, the verdict on libtest's lines, the strict
reads of the ledger and the project file, and the receipt's paths.

## Outcomes

| Exit | Outcome | When |
| --- | --- | --- |
| 0 | `credited` | `test PATH ... ok` as the one row of the head of P's binary's block, `running 1 test` and `test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured` there, each other binary's block of ignored rows of PATH alone with `0 passed; 0 failed`, no line that starts `not run:` or `skipped:`, or holds `: not run:` or `: skipped:`, in the output P's binary captured or on cargo's standard error under P's `Running` line, and cargo's exit 0 |
| 1 | `mismatch` | `test PATH ... FAILED`, named by the last panic of the test's own thread (with the count where it printed more than one), else by its one panic, by libtest's note for a `#[should_panic]` test (with the thread's panic beside a wrong-message note), or as a count where only other threads panicked; an unmet witness: no binary of P ran, P's binary ran no test `PATH`, `test PATH ... ignored`, or a `not run:` or `skipped:` line (at a line's start or after `: `), or the kestrike fixtures' guard line for a case that took its not-run path; a test of another binary passed or failed |
| 2 | `tool-failure` | a refusal; a version that differs from its pin; a failed probe or build; output outside libtest's forms, output that ends inside a line, and blocks that do not pair one to one with cargo's `Running` lines; a binary that failed PATH ahead of a later binary's run of it; a skip line under another binary's `Running` line or ahead of the first; a child ended by a signal the judge did not send, other than SIGKILL; a fault of the judge |
| 3 | `incomplete` | a deadline (124), the judge's SIGINT (130) or SIGTERM (143), a child ended by a SIGKILL the judge did not send (137), or cargo's exit 101 with its last report, after P's `Running` line, that SIGKILL ended P's binary, the last binary it ran, every earlier block being whole and inert |

`verdict::libtest` takes libtest's standard output, cargo's standard error,
cargo's exit, the file stem of P's binary (the target's name with `-` as
`_`) and the test path. The caller binds the stem to the row's package: the
library takes the one `Running` line whose file is `<stem>-<16 hex digits>`
as P's binary. It reads libtest's output forward, block by block, and pairs
the k-th `Running` line with the k-th block. A block is its `running N tests`
line, its head of rows up to the first blank line, the output its test
printed, and its `test result:` line, read whole with each count in
canonical digits and its `finished in` time. A block whose rows are all
`ignored` has libtest's fixed form. The block of a binary that ran PATH ends
at the first `test result:` line that parses and follows its closing lines
(an empty line, `successes:` or `failures:`, `    PATH` and an empty line);
the lines between its `---- PATH stdout ----` banner and those closing lines
are what the test printed, so a test's output is read as payload and never
as libtest's framing. A head row may carry the label ` - should panic`, and
a slow test's notice `test PATH has been running for over 60 seconds` stands
in the head beside its row. A skip line is a line that starts `not run:` or
`skipped:` after its indentation; a test that prints one for any part of its
body reads as an unmet witness. A detail quotes at most 16 lines of a
panic's message.

## Phases

`phase::run` starts one phase's program in a process group of its own, with
`stdin` read from `/dev/null` and `stdout` and `stderr` copied into
`<name>.out` and `<name>.err`. A thread writes the group id into
`<name>.pgid` while the phase runs, and the phase writes its end into
`<name>.status`, one line of `exit N`, `signal N` (a signal the judge did not
send), `sent 124`, `sent 130`, `sent 143` or `unstarted`. The program gets
`PATH`, `HOME`, `TMPDIR`, `RUSTUP_HOME`, `CARGO_HOME` and
`SPDK_PKG_CONFIG_PATH` from the judge and the phase's own variables; every
other variable is cleared. The program itself has a parent-death SIGKILL;
the other members of its group have none, and a grader stops them by the
group id in `<name>.pgid`. The program starts
with descriptors 0, 1 and 2 alone: every other descriptor is marked
close-on-exec ahead of `execve`, and SIGXFSZ at its default. The runner
tries the paths `execvp` tries (a name with a slash as given, another name
in each directory of the phase's `PATH`, made absolute from the judge's and
the phase's directory), goes on after the errors `execvp` goes on after, and
starts the program by `execve` alone, so a file the kernel cannot run
(`ENOEXEC`) is `unstarted`, with no shell. A phase's name is one path
component and its program the first word of a nonempty `argv`.

A phase's deadline is a count of whole seconds on `CLOCK_MONOTONIC`, the
clock of Rust's `Instant` on Linux, which stops while the host is suspended.
It runs from the spawn, after the phase's files are created, to the
program's exit and the end of both its output streams. A deadline and two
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
flag holds SIGINT or SIGTERM, or once a stream copy, a stream's sync or the
group id's record fails; it sends SIGKILL to the program itself and then to
the group a grace of whole seconds after that send, or at once when the
program and both streams have ended. A group signal that the kernel refuses
with another error than an empty group (`ESRCH`) refuses the phase. It records 124, 130 or 143; an end it first observes at or after the
deadline, or with the stop flag set, is recorded as that stop, and so is a
program that outlives its SIGKILL by a grace, which a thread of the judge
reaps once it ends. A stop flag of another signal, a failed stream copy,
sync or record, and an unsynced spawn diagnostic are refused. Each stream
file keeps at most 64 MiB and one byte more; a stream over the limit is a
failed copy, and its reader drains the rest. A phase that ended by itself
writes its status once both stream files and the group id have synced,
within a grace of its end and at least one second; a stopped phase waits as
long for the group id and for each stream whose copy has ended. A phase with
a failed copy or sync writes no status. Each record is written into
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

`phase::Clock` holds the instant and the wall-clock time of the first
phase's spawn and the instant the latest phase returned.

## The ledger, the project file and the receipt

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

`receipt::target` takes a receipt path `FILE` whose last component names a
file, at which no entry stands, and whose directory resolves outside the
resolved root, and opens that directory. `receipt::reserve` makes
`FILE.evidence/` at mode 0700 in the opened directory, which fails where any
entry stands at that name, and holds it open; `Target::evidence` then names
it through that descriptor (`/proc/self/fd/N`), so each record lands in the
directory `reserve` made. `receipt::publish` syncs a
reserved evidence directory, which must still be the directory `reserve`
made, and its entry; it writes the receipt into an unnamed file
(`O_TMPFILE`) of the opened directory, syncs it, then links it at its name
in that directory through `/proc/self/fd`, which fails where an entry
stands at that name. A target takes one publish. A directory sync that
fails after the link is refused: the judge renames the entry at the receipt's
name into a private directory of its own beside it, removes it there only
where it is the judge's staged receipt and renames any other file back, and
the refusal's detail says which. The judge's stated limit here: the
receipt's directory and the evidence directory have one writer, the judge,
and a process of the judge's own user, which could write the receipt itself,
stands outside what the rollback defends. A record of more bytes or values than a
replay reads is refused before `record.json` is written, and a receipt or a
record longer than the soft file-size limit (`RLIMIT_FSIZE`) is refused
before its write; the judge binaries ignore SIGXFSZ, so a write past the
limit fails with `EFBIG` and refuses the run.

## Checks

The crate stands in a workspace of its own, with its own `Cargo.lock`, so no
job of the root workspace builds it. Run its cases with

```sh
cargo test --locked --manifest-path verification/judges/Cargo.toml --target-dir <outside the tree>
cargo clippy --locked --manifest-path verification/judges/Cargo.toml --all-targets --target-dir <outside the tree> -- -D warnings
rustfmt --edition 2024 --check verification/judges/src/*.rs
```

The cases run no cargo test of the repository: the verdict cases decide
recorded libtest output, and the phase cases run `sh` stand-ins and the
case binary itself as a helper process for the cases that set SIGCHLD's
disposition, seed the environment or kill the judge.
