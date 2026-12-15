# kestrike-judges

The judges of the verification contract's `workspace`, `loom`, `tlc` and
`quint` lanes. A judge decides one row of `verification/ledger.json` per run:
it runs one check on a fresh scratch copy of the tree, decides the outcome
from the tool's recorded output, and writes one receipt. The `workspace` and
`loom` judges run one cargo test by package, target and exact path; the `tlc`
judge checks one `Safety` conjunct of one TLA+ model; the `quint` judge checks
one invariant of one case module by simulation. The four binaries share one
library; [`tlc`](src/tlc.md) and [`quint`](src/quint.md) document their
lanes' selectors, commands, decision lines and pins.

## Launchers and words

A grader runs a judge from the repository's root through its launcher,
`verification/judges/workspace-judge`, `loom-judge`, `tlc-judge` or
`quint-judge`.
Each launcher is one `#!` line that `env -S` splits into a `cargo run` of the
lane's binary with its build output under `~/.cache/kestrike-judges`; the
binary reads the launcher path, the word after `--`, as its name. A launcher
whose `cargo run` fails exits 101, cargo's own code, which the contract reads
as a tool failure. Before the judge starts, rustup exits 1 where it cannot
supply the 1.99.0 toolchain, and `env` exits 125 to 127; an exit with no
receipt at `FILE` is no verdict of the judge.

```text
<launcher> <row-id> <selectors> --receipt FILE [--mutant | --evidence DIR]
```

- `workspace`: `--package P`, `--target lib` or `--target test:NAME`, `--test PATH`.
- `loom`: `--package P`, `--module M`, `--test PATH`, where `M` is a module of `PATH`.
- `tlc`: `--model tla/<Model>MC.tla`, `--config tla/<Model>.cfg`, `--invariant NAME`.
- `quint`: `--case verification/statements/<file>.qnt`, `--main M`, `--invariant I`,
  `--seed S`, `--max-samples N`, `--max-steps K`.

The runner's words, `--receipt FILE` and `--mutant` or `--evidence DIR`, may
stand anywhere among the words after the launcher path. The words less the runner's must equal the
row's `judge` words after its first, and the row's first word must name the
lane's launcher. The judge reads the one row whose `id` is the row id; no row
or several exit 2. A JSON key that occurs twice in an object, trailing text,
and a `tools` list of `verification/project.yaml` that repeats a tool or
holds an item other than `- <name> <version>` exit 2.

## Outcomes

The table below gives the outcomes of the `workspace` and `loom` lanes; the
`tlc` and `quint` documents give the decision lines of their lanes, under the
same four exit codes.

| Exit | Outcome | When |
| --- | --- | --- |
| 0 | `credited` | `test PATH ... ok` as the one row of the head of P's binary's block, `running 1 test` and `test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured` there, each other binary's block of ignored rows of PATH alone with `0 passed; 0 failed`, no line that starts `not run:` or `skipped:`, or holds `: not run:` or `: skipped:`, in the output P's binary captured or on cargo's standard error under P's `Running` line, and cargo's exit 0 |
| 1 | `mismatch` | `test PATH ... FAILED`, named by the last panic of the test's own thread (with the count where it printed more than one), else by its one panic, by libtest's note for a `#[should_panic]` test (with the thread's panic beside a wrong-message note), or as a count where only other threads panicked; an unmet witness: no binary of P ran, P's binary ran no test `PATH`, `test PATH ... ignored`, or a `not run:` or `skipped:` line (at a line's start or after `: `), or the kestrike fixtures' guard line for a case that took its not-run path; a test of another binary passed or failed |
| 2 | `tool-failure` | a refusal; a version that differs from its pin; a failed probe or build; output outside libtest's forms, output that ends inside a line, and blocks that do not pair one to one with cargo's `Running` lines; a binary that failed PATH ahead of a later binary's run of it; a skip line under another binary's `Running` line or ahead of the first; a child ended by a signal the judge did not send, other than SIGKILL; a fault of the judge, a panic included |
| 3 | `incomplete` | a deadline (124), the judge's SIGINT (130) or SIGTERM (143), a child ended by a SIGKILL the judge did not send (137), or cargo's exit 101 with its last report, after P's `Running` line, that SIGKILL ended P's binary, the last binary it ran, every earlier block being whole and inert; a stop during the tree copy |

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

A binary of P is the one whose file is `<stem>-<16 hex digits>`, where the
stem is the name of P's target with each `-` as `_`. Ahead of the build
phase each lane runs `cargo +1.99.0 metadata --locked --no-deps
--format-version 1`, keeps its output in the evidence as the phase
`cargo-metadata`, and takes the target from it: P's one lib target, or for
`--target test:NAME` the one test target `NAME` of the workspace's members,
which P must own. A package the workspace does not hold once, a target of
another member and a target name two members hold exit 2; a replay reads the
recorded output the same way.

A refusal of the words, the row, the pins or the receipt's path exits 2
before any tool starts and writes no receipt. Every later end writes the
receipt, a stop and a fault of the judge's own included.

## A run

A live or a mutant run:

1. requires the root to be the top of its Git work tree, lists its tracked
   files with `git ls-files`, copies each regular file in chunks of 1 MiB into
   a fresh scratch directory under `TMPDIR` (mode 0700, outside the root),
   checking the copy's deadline and the stop flag before each chunk, and
   takes the sha256 of each input: every tracked file the copy holds but
   the records that grading itself rewrites, `verification/ledger.json` and
   `verification/CLAIM.md`, which the copy holds undigested; a tracked
   symbolic link and a tracked path under `target/` exit 2;
2. writes `identity.json` (the row, mode, command and tool digests) into the
   new directory `FILE.evidence/` before the copy and `record.json`, which
   adds the inputs, after it, each with the copy's Git variables
   (`GIT_CONFIG_GLOBAL=/dev/null`, `GIT_CONFIG_NOSYSTEM=1`, so the Git steps
   read the repository's own configuration alone); the Git steps write their streams,
   status and group id there too, and a stop during the copy writes
   `copy.status`. A replay of evidence with no record checks the row and
   command of `identity.json` and reads a stop of the copy as incomplete,
   and a replay reads a stop of the copy's index steps the same way;
3. for `--mutant`, replaces the row's `mutant.old` with `mutant.new` in the
   copy's `mutant.path`, where `old` occurs exactly once and no component of
   the path is a symbolic link;
4. for `tlc`, writes the rewritten configuration
   `tla/<Model>.<NAME>.judge.cfg`, which names the row's conjunct, into the
   copy, from the copy's own configuration;
5. makes the copy a Git work tree with an index of its files, which the
   workspace's build script that judges the index reads, and, for
   `workspace` and `loom`, refuses a cargo configuration outside the copy:
   `.cargo/config.toml` or `.cargo/config` in a directory above it, or
   `config.toml` or `config` in `CARGO_HOME` (`$HOME/.cargo` where it is
   unset);
6. runs the version probes, for `workspace` and `loom` the metadata probe,
   the build phase where the lane has one, and the run phase, each with its
   streams, status and process group id written into `FILE.evidence/`, and
   stops at the first phase that decides the outcome; a build that cargo
   reports a SIGKILL ended exits 3;
7. removes the scratch directory, build output included, and publishes the
   receipt at `FILE`.

`--evidence DIR` runs nothing: it reads `DIR/record.json`, refuses a record
of another row or command, and decides again from the phases recorded in
`DIR`, with the mode `replay`. A `tlc` or `quint` plan records the sha256 of
each file of the tree it reads (the declaration, the case module); a live
run and a replay are refused where the inputs of the copy or of the record
do not hold that sha256.

Each tool gets `PATH`, `HOME`, `TMPDIR`, `RUSTUP_HOME`, `CARGO_HOME` and
`SPDK_PKG_CONFIG_PATH` from the judge, the lane's variables and
`CARGO_TARGET_DIR` inside the copy; every other variable is cleared, so
`.cargo/config.toml` supplies the aarch64 flags wherever the lane sets no
`RUSTFLAGS`.

### `workspace`

The lane sets `CARGO_PROFILE_DEV_OPT_LEVEL=1`,
`CARGO_PROFILE_DEV_DEBUG=line-tables-only`,
`CARGO_PROFILE_DEV_BUILD_OVERRIDE_DEBUG=line-tables-only` and
`KESTRIKE_REQUIRE_BODY=1`, under which a kestrike case's `not run` path
panics. It builds with `cargo +1.99.0 test --locked --workspace --lib
--no-run` (`--test NAME` for `--target test:NAME`), and runs the same command
with `-- --exact PATH --test-threads=1 --show-output`. `--workspace` keeps the
features each package has in a run of the whole workspace.

### `loom`

The lane sets `RUSTFLAGS="--cfg loom"` and
`CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16`; `CARGO_ENCODED_RUSTFLAGS` and every
`LOOM_` variable stand cleared. Its third probe is `cargo +1.99.0 tree
--locked -p P -i loom --target all --depth 0`, whose first line must be
`loom v<pin>`. It builds with `cargo +1.99.0 test --locked -p P --lib
--release M --no-run` and runs the same command with
`-- --exact PATH --show-output`.

## Phases

`phase::run` starts one phase's program in a process group of its own, with
`stdin` read from `/dev/null` and `stdout` and `stderr` written into
`<name>.out` and `<name>.err`: through pipes that the judge copies
(`Sink::Pipe`), or, for a phase that writes those files itself
(`Sink::File`), straight into them, since a program such as Node.js writes a
pipe without blocking and drops the output still queued when it exits. A
`Sink::File` phase ends once its program has exited and, after the group's
last SIGKILL, its process group holds no live member, within a grace; past
the grace the phase is refused and writes no status. The probe runs while
the exited program stays unreaped, so the program's PID and its group id
name that program alone; it reads the group as empty once a signal 0 to the
group through the program's descriptor finds no member (`ESRCH`), or once
`/proc` lists at least one member of the group and each listed member, with
each of its threads, is a zombie (`Z` or `X`). It reads each `stat` line as
bytes, so a command name of any bytes leaves the listing readable, and a
zombie leader with a live thread is a live member. A
descendant that moved to
another process group holds the files open and can write into them after the
phase: the judge decides on the bytes it reads at the phase's end, a replay
reads the files as they stand then, and the receipt holds no digest of them.
So can a process that rejoins the group after the probe's last reading. Those
are stated limits of `Sink::File`. The runner refuses to run as PID 1, which
takes the system's orphans and ignores each signal it has no handler for.
A thread writes the group id into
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
program's exit and, with `Sink::Pipe`, the end of both its output streams.
The deadline is the contract's bound: an end the runner first observes at or
past it reads `sent 124`, which the verdict judges incomplete, so a late
result reruns rather than credits. A deadline and two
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

The judge passes each lane's plan the ledger's and the project file's paths
(`lanes::Contract`, `verification/ledger.json` and
`verification/project.yaml`), and the `tlc` and `quint` plans name their
contract files beside the project file: `tlc/expected.json` and the case
modules' directory `statements/` there, so neither lane holds a path of its
own under `verification/`.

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

## Pins

`verification/project.yaml` pins each tool in its `tools` list: the second
word of `cargo +1.99.0 --version` must equal the `cargo` pin, that of
`rustc +1.99.0 --version` the `rustc` pin, and, for `loom`, the version of
`cargo tree`'s first line less its `v` the `loom` pin. The receipt records
each probe's line and the sha256 of the `cargo` and `rustc` that `PATH`
names, the programs the judge starts: the first executable regular file
of that name in an absolute `PATH` entry; a relative or empty entry exits 2.
Under rustup that file is rustup's proxy, so the digest names the proxy,
and the toolchain stands named by the version pins and the `+1.99.0` word.
The judge's stated limit here: a program that replaces that file on the
grader's own `PATH` between the digest and a phase's spawn runs undigested.
The scratch base (`TMPDIR`, else `/tmp`), each directory above it, the
`.cargo` entry of each and the Cargo home, each resolved through its links,
with each directory above them (a link that does not resolve exits 2),
must be owned by root or by the judge's user
and be writable by neither a group nor other users, so no
other user can add a Cargo configuration above the copy or in the Cargo home
after the judge has checked for one; another base or home exits 2, and
`/tmp` itself is such a base, so the judge takes a `TMPDIR` of the grader's
own.

The `tlc` and `quint` lanes' pins are those of their documents: `java` and `tla2tools` (with the jar's sha256
against `jar.sha256` of `verification/tlc/expected.json`), and `node`,
`quint` and `quint-install`, the sha256 of the Quint install's whole `node_modules` tree.
A live run takes each tool's sha256 again after the last phase and refuses (2)
a tool that changed. A bare tool name is refused (2) where the `PATH` the
phases receive holds a relative or empty entry, which a phase would search
below the copy, and a `tlc` or `quint` plan refuses (2) a bare tool name in a
live run, since it names each tool it finds by its absolute path. A replay
refuses (2) a record that holds no sha256, 64 lowercase hexadecimal digits,
for each tool and artifact the plan names and for each of its inputs. A live
run writes the sha256 it takes again after the last phase into
`FILE.evidence/ended.json`, and a replay that credits or names a mismatch
compares it with the record's starts, as the live run did, and refuses a
missing one.

The judge reads `PATH` and the tool variables through the environment reader
`judge` takes, which the binaries fill from the process environment. Each
phase takes `HOME`, `TMPDIR`, `RUSTUP_HOME`, `CARGO_HOME` and
`SPDK_PKG_CONFIG_PATH` from the process environment and `PATH` from the
reader, the plan's own `PATH` where it sets one, and the scratch directory
stands under the process's `TMPDIR`. One search on that `PATH` names each
probed tool: the judge takes the sha256 of the file it finds, and every
phase whose first word is that tool starts that file by its absolute path
alone, with the bare word kept as `argv[0]`, so a first candidate that
carries an execute bit and cannot run leaves the phase unstarted (2), where
a search of its own would go on to the next candidate.

## Deadlines and bounds

These are working values, in whole seconds, on `CLOCK_MONOTONIC`, the clock
of Rust's `Instant` on Linux, which stops while the host is suspended:

| Bound | `workspace` | `loom` | `tlc` | `quint` |
| --- | --- | --- | --- | --- |
| each version probe and each Git step of the copy | 60 | 60 | 60 | 60 |
| the tree copy, its Git steps included | 600 | 600 | 600 | 600 |
| the build phase | 1200 | 1200 | 300 (SANY) | none |
| the run phase | 1200 | 3600 | 3600 (TLC) | 1800 (`quint run`) |
| grace from SIGTERM to SIGKILL | 10 | 10 | 10 | 10 |

A phase's deadline runs from its spawn to its exit and, for a phase whose
streams the judge copies through pipes (`Sink::Pipe`), the end of both its
output streams; a Quint phase writes its own files and ends at its exit.
Each phase of each run starts its own deadline. On expiry, on the
judge's SIGINT and on its SIGTERM, the judge sends SIGTERM to the process
group it made for the phase, SIGKILL to that group 10 seconds after that
send on the same clock, records 124, 130 or 143, and exits 3. The judge sets
SIGCHLD to its default, so each exited child stays a zombie, holding its
process and group ids, until the judge has sent its last signal to the
group. It ignores SIGXFSZ, so a write of its own past a file-size limit fails
with `EFBIG` and refuses the run; each phase's program starts with SIGXFSZ at
its default. The phase's own child has a parent-death SIGKILL; its descendants do
not. Where the judge itself is killed, they are the grader's to stop: those
in the group by the group id in `FILE.evidence/<phase>.pgid`, and any that
left the group by their own ids.
A judge killed by a signal it does not catch also leaves its scratch
directory, `kestrike-judge.<pid>.<nanoseconds>.<attempt>` under `TMPDIR`
(`/tmp` where it is unset), with the copy and its build output, for the
grader to remove; `TMPDIR` names a disk-backed directory with room for the
tracked tree and a full build of the lane.

## The receipt

```json
{
  "key": {
    "row": "<row id>",
    "mode": "live | mutant | replay",
    "command": {"env": {"<lane variable>": "<value>"}, "phases": {"<phase>": ["cargo", "+1.99.0", "..."]}, "dir": "<the copy's directory of the build and run phases, tla for tlc, absent where it is the copy's top>"}
    "inputs": {"<tracked path but the ledger and the claim>": "<sha256>"},
    "judge": "<sha256 over the judge's compiled sources>",
    "tool": {"cargo": {"pin": "1.99.0", "line": "<probe line>", "sha256": "<sha256>"}},
    "outcome": "credited | mismatch | tool-failure | incomplete",
    "detail": "<one line>"
  },
  "run": {"started": 1797307200, "seconds": 231.8}
}
```

Two runs agree when their `key` objects are equal. `judge` is the sha256 of
the lines `<sha256>  <path>` for each source file the binary compiles, its
manifest and its lock included. `run.started` is the realtime clock at the
first version probe's spawn, in whole seconds since the epoch, which can step, so the key
leaves it out;
`run.seconds` is monotonic, from that spawn to the last phase's end.
`FILE` must not exist and must lie outside the root, and so must
`FILE.evidence/` for a live or mutant run. The judge writes the receipt
beside `FILE`, then links it to `FILE`, which fails where `FILE` exists.

## Checks

The crate stands in a workspace of its own, with its own `Cargo.lock`, so no
job of the root workspace builds it. Run its cases with

```sh
cargo test --locked --manifest-path verification/judges/Cargo.toml --target-dir <outside the tree>
cargo clippy --locked --manifest-path verification/judges/Cargo.toml --all-targets --target-dir <outside the tree> -- -D warnings
rustfmt --edition 2024 --check verification/judges/src/*.rs verification/judges/src/bin/*.rs
```

The cases run no cargo test of the repository: the lanes' cases and the
verdict cases decide recorded evidence and libtest output, and the phase
cases run `sh` stand-ins and the case binary itself as a helper process for
the cases that set SIGCHLD's disposition, seed the environment or kill the
judge.
