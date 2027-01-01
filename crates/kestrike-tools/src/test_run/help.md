Run one Rust test by exact ID, serially, until it fails or N attempts pass.

Usage:
  bash scripts/tool.sh reproduce-test --package NAME
      (--target lib|INTEGRATION | --bin BIN)
      --test ID --attempts N [--watchdog SECONDS] [--artifacts DIR]
      [--run-id ID] [--lane NAME] [--cargo PATH] [--workspace] [--release]
      [--registry-key]

A run names its test target once: `--target lib` for the package's library,
`--target INTEGRATION` for an integration test, or `--bin BIN` for the unit
tests of a binary of the package, BIN being Cargo's name of the binary, as
`kestrike-bind`. A command line with both options, or with neither, is an
argument error.

The tree is the working directory, and a run starts at the top level of its
repository: where `git rev-parse --show-toplevel`, asked in the working
directory with the variables that point Git at another repository taken out,
names another directory, the run ends as rejected input with
`DIRECTORY is not the top level of its repository, TOP` and makes no
directory; a working directory in no repository, and a Git that gives no
answer, refuse nothing. The command reads `--attempts` as Python's
`int` reads a text and `--watchdog` as Python's `float` does: white space
around the value, `_` between two digits and a decimal digit of any script
are read, and so are `inf`, `infinity` and `nan` in any case. It rejects an
`--attempts` below 1, a `--watchdog` that is not a positive finite number of
seconds and a doc-test ID, a test ID that holds ` - ` and later `(line N)`,
each as rejected input with no directory made; a lane that holds a byte that
is no UTF-8, a host whose `uname` cannot be read and a signal recorded ahead
of the run directory end with no directory made too. Every other run makes a
new directory `ARTIFACTS/RUN-ATTEMPT-LANE`, where ARTIFACTS is `--artifacts`
(default `target/reproduce`), RUN is `--run-id`, else `GITHUB_RUN_ID`, else
`local-`, the wall clock's whole seconds, `-` and the process ID, ATTEMPT is
`GITHUB_RUN_ATTEMPT` or `1` and LANE is `--lane` (default `local`); a taken
name gets `.2`, `.3` and so on. The three parts are joined as given, so a part
that holds `/` or `..` places the directory elsewhere; the command trusts
them as it trusts `--artifacts`. The directory holds `artifact.json` and the
output of every child the run starts: the tree's Git probes, `cargo metadata
--format-version 1 --locked`, `rustc -vV` (`RUSTC` where it is set),
`CARGO -V`, the build `cargo test -p NAME --lib|--test INTEGRATION|--bin BIN
[--release] --locked --no-run --message-format=json`, the two listings of the
test executable and each attempt. A `--release` run sets
`CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16` and `CARGO_PROFILE_RELEASE_LTO=false`
for every child, the loom lane's values. The run resolves the package root from `cargo metadata`, the test
executable from the build's one compiler artifact of the target (for `--bin`,
the test artifact named BIN whose kind is `bin`), and the ID
from exactly one `--list --exact` line, a matching `--list --ignored --exact`
line marking it ignored. Each listing and attempt runs the executable from
the package root in its own session, an attempt with `--exact ID
--test-threads=1`, `--ignored` for an ignored ID, and under the watchdog. An
attempt passes only on exit 0 with exactly one summary
`1 passed; 0 failed; 0 ignored` and one `ok` outcome, the requested ID's.

The run opens each file it writes in its directory, `artifact.json` and the
two outputs of each child, without a wait, as a regular file under that name.
A FIFO at such a name, a link there and any other entry that is no regular
file end the run as rejected input, by `the artifact directory refused PATH:
ERROR` for an output and by the record's `save: PATH: ERROR`; a regular file
that stands there is truncated. An attempt that the open of one of its
outputs turns down keeps its entry in the record's `attempts`, with the
`status` `rejected input`, the words the record's `result` then opens with;
the `status` `interrupted` stands for an attempt that ended as an
interruption. The run reads the outputs it judges the same way, without a
wait and as regular files alone, and within a bound: 64 MiB
of a probe's output, of `cargo metadata`'s, of the build's and of an
attempt's standard output, and 1 MiB of a listing. An output that is no
regular file when the run reads it, and one longer than its bound, end the
run as rejected input by `STEP: PATH: the entry is no regular file` and
`STEP: PATH: longer than N bytes`; no part of a longer output is judged.

The build is of the one package: Cargo gives NAME and its dependencies the
features that NAME asks of them, and none that another package of the
workspace asks. With `--workspace` the build is
`cargo test --workspace --lib|--test INTEGRATION|--bin BIN [--release] --locked
--no-run --message-format=json`, over every package of the workspace that
holds such a target, so each package is built with the features that the
workspace's members ask of it, as `cargo test --locked --workspace` of the
workspace lane builds it. That build names a test executable for each such
package; the run takes the one compiler artifact of the target whose
`package_id` is the `id` that `cargo metadata` states for NAME, and runs
no other. Where the metadata states no such `id`, the run ends as rejected
input ahead of the build, and so it does where the build names no such
artifact or more than one. `verify-receipts row --mutant` reruns a row's
tests with `--workspace`.

The run records the SHA-256 of the test executable behind the build and
takes it again behind its last start of the file. Where the second reading
differs, the verdict is `rejected input: another build wrote the test
executable PATH during the run: its SHA-256 was FIRST behind the build and is
SECOND behind the last start`, in the place of the verdict that the listings
and attempts gave; where it finds no regular file, the line ends `behind the
build, and no regular file stands at the path behind the last start`. A
fault and an interruption keep their own verdicts. Equal readings show the
same bytes at the path at both readings: a file that was replaced and then
restored between them passes.

The record names no host. Its `host` holds `architecture`, the machine word
of `uname`; `kernel`, the release word; `processors`, the count of
processors online, or `null` where the system states none; and `cpu`, the
CPU model of `/proc/cpuinfo`. The record spells `package_root`,
`executable.path` and the first word of the build's and of each attempt's
`command` from the working directory where the path lies below it, as
`target/debug/deps/NAME-HASH`, with `.` for that directory itself, and by
its last name where it lies elsewhere; a relative word stands as given.
`result` repeats the verdict line, whose refusals name the test executable
and a fault's file by their full paths, and `environment`, `revision` and
`toolchain` repeat what the caller set and what the probes printed.

The verdict is the one line on standard output, and every run that made its
directory names `artifact: DIR/artifact.json` on standard error once the
record holds its ending, at exit 0 as well. After N passing attempts the
verdict is `not reproduced in N attempts`; otherwise it is the result's name,
`: ` and the reason. Exit 0 is not reproduced, 1 reproduced, 2 rejected input
(a check above, a `cargo metadata` that fails, as `--locked` makes it fail for
a tree whose `Cargo.lock` is absent or does not satisfy its manifests, a
package, build or listing that names other than exactly one, a child that
cannot start, an unreadable output, a record that cannot be written, a test
executable that another build wrote during the run), 3 a build failure, 4 a crash, 5 an interruption and
6 a watchdog expiry; 120 is a verdict that cannot be written. Argument errors
exit 2 with the usage and `reproduce-test: error: MESSAGE` on standard error.

SIGINT, SIGTERM and SIGHUP are recorded from the start, and SIGXFSZ is
ignored, so a write past the file size limit fails and ends the run as
rejected input. A signal stops the child that runs, its whole process group,
by SIGTERM and then SIGKILL, each followed by a wait of up to 10 seconds, then
by SIGKILL to the child itself and a wait of up to 10 seconds more for its
end; a signal that lands between two children takes effect before the next
step. Either ends the run with exit 5 and
`interruption: interrupted by signal N`, also where the child outlives those
waits and still runs, unreaped, when the command exits; a watchdog expiry
ends with exit 6 in that case too. A group that cannot be stopped, and a
child that outlives the waits with no signal and no expiry, end the run as
rejected input with the stop's words. The three signals are ignored once
the run reaches its ending. The command trusts `--artifacts`, each directory
above it and the Cargo program: it creates and writes the run's entries
there with the invoking user's authority.

With `--registry-key` the command reads the other options as a run does and
refuses what a run's reader refuses, with the same usage and exit 2, then
prints one JSON object and a line feed on standard output and starts nothing:
`target`, the package with each `-` as `_` for the target `lib`, BIN with
each `-` as `_` for `--bin BIN`, and else the
target, as the test registry names a row; `id`, the test; and `reported`, the
exits `"0"`, `"1"` and `"6"` beside the words a verdict of each opens with.
It checks no bound of `--attempts` or `--watchdog` and no doc-test ID, which
stay a run's, and writes nothing on standard error at exit 0; a write that
fails exits 120. The quarantine lane of `scripts/rust-lane.sh` reads a
registry row's recipe through it. A unique prefix of an option selects it;
`--re`, a prefix of both `--release` and `--registry-key`, is refused as
ambiguous, and so is `--w`, a prefix of both `--watchdog` and `--workspace`.
