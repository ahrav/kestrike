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
as a tool failure.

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
| 0 | `credited` | `test PATH ... ok` once in the binary of P's `Running` line, `test result: ok. 1 passed; 0 failed` there, `0 passed; 0 failed` in each other binary, no line that starts `not run:` in P's binary's block, which holds what `--show-output` prints under `---- PATH stdout ----`, and cargo's exit 0 |
| 1 | `mismatch` | `test PATH ... FAILED`, named by its `panicked at` place and message; an unmet witness: no binary of P ran, P's binary ran no test `PATH`, `test PATH ... ignored`, or a `not run:` line; a test of another binary passed or failed |
| 2 | `tool-failure` | a refusal; a version that differs from its pin; a failed probe or build; output outside libtest's forms; a child ended by a signal the judge did not send, other than SIGKILL; a fault of the judge, a panic included |
| 3 | `incomplete` | a deadline (124), the judge's SIGINT (130) or SIGTERM (143), a child or P's test binary ended by a SIGKILL the judge did not send (137), a stop during the tree copy |

The k-th `Running` line of cargo's standard error names the binary of the
k-th block of libtest's standard output, from its `running N tests` line to
its `test result:` line. A binary of P is the one whose file is
`<stem>-<16 hex digits>`, where the stem is P, or `NAME` for `--target
test:NAME`, with each `-` as `_`. For `--target test:NAME` the judge
names the binary by `NAME` alone: the row's `--package P` is one of its
words, and no probe reads which package holds the target.

A refusal of the words, the row, the pins or the receipt's path exits 2
before any tool starts and writes no receipt. Every later end writes the
receipt, a stop and a fault of the judge's own included.

## A run

A live or a mutant run:

1. requires the root to be the top of its Git work tree, lists its tracked
   files with `git ls-files`, copies each into a
   fresh scratch directory under `TMPDIR` (mode 0700, outside the root), and
   takes the sha256 of each input of the lane: for `workspace` and `loom`
   each tracked file under `crates/` and `.cargo/`, the root `Cargo.toml` and
   `Cargo.lock`; for `tlc` and `quint` the files their documents name;
2. writes `record.json` into the new directory `FILE.evidence/`;
3. for `--mutant`, replaces the row's `mutant.old` with `mutant.new` in the
   copy's `mutant.path`, where `old` occurs exactly once;
4. for `tlc`, writes the rewritten configuration
   `tla/<Model>.<NAME>.judge.cfg`, which names the row's conjunct, into the
   copy, from the copy's own configuration;
5. makes the copy a Git work tree with an index of its files, which the
   workspace's build script that judges the index reads;
6. runs the version probes, the build phase where the lane has one, and the
   run phase, each with its streams, status and process group id written into
   `FILE.evidence/`, and stops at the first phase that decides the outcome;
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
`stdin` closed and `stdout` and `stderr` copied into `<name>.out` and
`<name>.err`: through pipes that the judge copies (`Sink::Pipe`), or, for a
phase that writes those files itself (`Sink::File`), straight into them, since
a program such as Node.js writes a pipe without blocking and drops the output
still queued when it exits. A `Sink::File` phase ends once its process group
has no member left after the group's SIGKILL, or only zombies, which write
nothing; the probe reaps the phase's own program first, and it waits a grace
at most. So no member of the group writes the files after the phase. A
descendant that moved to another process group holds the files open and can
write into them after the phase: the judge decides on the bytes it reads at
the phase's end, a replay reads the files as they stand then, and the receipt
holds no digest of them. That is a stated limit of `Sink::File`. The phase
writes the group id into `<name>.pgid` and its end into `<name>.status`, one
line of `exit N`, `signal N` (a signal the judge did not send), `sent 124`,
`sent 130`, `sent 143`, `unstarted`, or `failed` where the copied streams, the
group's probe or the files' sync failed after the program's end, which the
live run and a replay both judge a tool failure. The program gets
`PATH`, `HOME`, `TMPDIR`, `RUSTUP_HOME`, `CARGO_HOME` and
`SPDK_PKG_CONFIG_PATH` from the judge and the phase's own variables; every
other variable is cleared. Its child has a parent-death SIGKILL.

A phase's deadline is a count of whole seconds on `CLOCK_MONOTONIC`, the
clock of Rust's `Instant` on Linux, which stops while the host is suspended.
It runs from the spawn to the program's exit and, with `Sink::Pipe`, the end
of both its output streams. On expiry, or once the judge's stop flag holds SIGINT or SIGTERM,
the phase sends SIGTERM to the group, SIGKILL to the group a grace of whole
seconds after that send, and records 124, 130 or 143. The program's exit is
observed with `WNOWAIT` and reaped after the last signal to its group, so
the group id stays the program's while the phase signals it.

## The ledger, the project file and the receipt

`ledger::row` reads the one row whose `id` is the row id: no row, several
rows, a row with no string `id`, and a row with no string `judge` are
refused. A JSON key that occurs twice in an object and trailing text are
refused. `ledger::pins` reads the one `tools` list of
`verification/project.yaml`, each item `- <name> <version>`: the dash, the
name and the version are parted by whitespace, a `#` that opens the line or
follows whitespace starts a comment, and the version is the rest of the item,
whose words are parted by one space each, as `- tla2tools 2.0 2026-10-06`.
It refuses a repeated tool, an item with no version, a version with other
space between its words, another item form and a wanted tool with no pin. A read
refuses what is no regular file, a FIFO included, and a file of more than
64 MiB.

`receipt::target` takes a receipt path `FILE` that must not exist and
whose directory must lie outside the root; `receipt::reserve` makes
`FILE.evidence/` at mode 0700, which fails where any entry stands at that
name. `receipt::publish` writes the receipt beside `FILE`, syncs it, then
links it to `FILE`, which fails where `FILE` exists.

## Pins

`verification/project.yaml` pins each tool in its `tools` list: the second
word of `cargo +1.99.0 --version` must equal the `cargo` pin, that of
`rustc +1.99.0 --version` the `rustc` pin, and, for `loom`, the version of
`cargo tree`'s first line less its `v` the `loom` pin. The receipt records
each probe's line and the sha256 of the `cargo` and `rustc` that `PATH`
names, the programs the judge starts. The `tlc` and `quint` lanes' pins are
those of their documents: `java` and `tla2tools` (with the jar's sha256
against `jar.sha256` of `verification/tlc/expected.json`), and `node`,
`quint` and `quint-install`, the sha256 of the installed Quint package's tree.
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
phase takes `PATH`, `HOME`, `TMPDIR`, `RUSTUP_HOME`, `CARGO_HOME` and
`SPDK_PKG_CONFIG_PATH` from the process environment, with the plan's own
`PATH` where it sets one, and the scratch directory stands under the
process's `TMPDIR`; a caller whose reader differs from the process
environment gets tool digests for the files its reader names.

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
group. The phase's own child has a parent-death SIGKILL; its descendants do
not. Where the judge itself is killed, they are the grader's to stop: those
in the group by the group id in `FILE.evidence/<phase>.pgid`, and any that
left the group by their own ids.

## The receipt

```json
{
  "key": {
    "row": "<row id>",
    "mode": "live | mutant | replay",
    "command": {"env": {"<lane variable>": "<value>"}, "phases": {"<phase>": ["cargo", "+1.99.0", "..."]}, "dir": "<the copy's directory of the build and run phases, tla for tlc, absent where it is the copy's top>"},
    "inputs": {"<path>": "<sha256>"},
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
first spawn, in whole seconds since the epoch, which can step, so the key
leaves it out;
`run.seconds` is monotonic, from the first spawn to the last phase's end.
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

The cases run no tool: the lanes' cases decide recorded evidence, and the
phase cases run `sh` stand-ins.
