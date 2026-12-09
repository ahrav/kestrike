# Tools

Read this before you start, add or change a tool under `crates/kestrike-tools`, port a script to one, or
change a file at or under a path that a row of [Rules held twice](#rules-held-twice) names.
The repository's tools are modules of one Rust binary. A caller starts a tool through one launcher, and a
port keeps its script's contract.

## The command

```sh
bash scripts/tool.sh <tool> [argument ...]
bash scripts/tool.sh --fresh-build <directory> <tool> [argument ...]
```

`<tool>` is the stem of the script the tool replaces. Where two ported scripts share a stem, the name is the
script's directory, a hyphen and the stem. A tool that replaces no script, as `python-rise`, is named in
the stems' form, lower-case words joined by hyphens, for what it judges.
A trace writer that a family's module under `quint/` holds is named `<model>_fixtures`, after the model it runs. A caller that ran `python3 [-I] <path>/<stem>.py <arguments>`
runs `bash scripts/tool.sh <tool> <arguments>` and changes nothing else. The second form builds the binary
for that one call in `<directory>`, as [A fresh build](#a-fresh-build) states.
Two callers start the binary by its path in place of the launcher: the `workspace` lane names
`target/tools/<host>/debug/kestrike-tools . peak-rss run` as Cargo's runner, as
[The tool peak-rss](#the-tool-peak-rss) states, and the generated-traces tests of the binder, detect, route
and detect-witness replays start the binary that `KESTRIKE_REPLAY_TOOLS` names, as
`<binary> <top> <tool> <arguments>`, which in the `quint` lane is the lane's own
[fresh build](#a-fresh-build).

## The launcher

`scripts/tool.sh` finds the checkout's top level from its own file, with every link to the file or to a
directory above it resolved, so it runs from any directory and leaves the caller's working directory as it
is. The preparation below runs in a subshell, so its working variables, its working directory and the
environment it gives rustup and Cargo stay out of the final step. The preparation reads its standard input
from `/dev/null`, and the tool the launcher starts last reads the caller's standard input. It runs each rustup and Cargo call in the
top level. Before the first, it makes a relative `RUSTUP_HOME` or `CARGO_HOME` absolute against the caller's
physical directory, since rustup and Cargo read a relative value against their own working directory, and
finds `rustup` on the caller's `PATH` from the caller's directory: it takes each entry as written, as
`exec` does, so a `~` stays a literal name, reads an empty entry as the caller's directory, and picks the
first executable regular file named `rustup`, passing over a shell function of that name. An unexported
`PATH` reads as `/bin:/usr/bin`, the C library's default. An empty `CARGO_HOME` stays empty, and an empty
`RUSTUP_HOME` is unset for the launcher's own rustup and Cargo calls; rustup and Cargo read both forms as
unset, and Cargo's rustc cache stays on. Before all of this, the launcher refuses where a variable it
clears or sets below, or `RUSTUP_HOME` or `CARGO_HOME`, carries an attribute other than export in its own
shell, as a `BASH_ENV` file can give it one: bash keeps a readonly variable's value when `unset`, `export`
or an assignment of it fails, applies each of them to the target of a name reference, exports no array,
and stores an assigned value changed under the integer and case attributes. It reads each variable's
attributes in bash, set or unset, from the record that `declare -p` prints for the name. It reads each
name it lists one by one whether or not the name holds a value, and of the `CARGO_PROFILE_*`,
`CARGO_BUILD_*` and `CARGO_TARGET_*` names those that hold a value, the empty string included: a name of
those classes that holds none is not exported, and the launcher leaves it as it is. `CARGO_BUILD_JOBS`
may carry any attribute. One subshell assigns the empty string to each name and prints the records, so
each record the check passes is one line whatever the caller's value held; the subshell is the one
process the check starts, and it runs no program. A shell function under the name of a builtin the
launcher uses, `export` say, runs in place of that builtin, whether a `BASH_ENV` file defines it or the
caller's environment exports it, and the check sees no function. The launcher needs bash 4.4 or later,
for `mapfile -d`, in posix mode too. The launcher's cases in `crates/kestrike-tools/tests/launcher.rs`
start the first `bash` on `PATH`, and no lane runs them under bash 4.4: a change to the launcher runs
`cargo test -p kestrike-tools --test tools launcher::` with the directory of a bash 4.4 build first on
`PATH` and states the release it ran. Two of bash's answers differ by release. On bash 4.4 `${name@a}`
is empty for a declared name that holds no value, which the rows `an unset RUSTC` and
`a RUSTC made readonly with no value` show. Up to bash 5.1 `declare -p` prints a line feed of a value
as it stands, which the row `values that hold lines like records` shows. On every call the launcher:

1. Reads the stable toolchain that `.github/workflows/agent-checks.yml` pins as `STABLE`, and checks
   that `rustup toolchain list` names `<pin>-<host>` as the first word of a line. The launcher installs
   nothing. The workflow path must be a regular file once links are followed. A line ends at a line feed
   or a carriage return, so `\r\n` and a lone `\r` both end one. A line that holds, after spaces or tabs
   alone, `STABLE: "VALUE"` is a pin, where `VALUE` is one or more characters up to the first `"` on the
   line; text after that quote is allowed. Exactly one such line must stand in the file, and its `VALUE`
   must hold no whitespace. A NUL byte reads as the byte 0x02, an ordinary character. A read error after
   the file opened is refused as a file that cannot be opened is: after `mapfile` returns, the launcher
   reads one more byte and takes only the end of the file as a complete read.
2. Runs the pinned toolchain's own `cargo`, which `rustup which --toolchain <pin> cargo` names by an
   absolute path, with `RUSTC` set to the `rustc` beside it, so neither a `cargo` earlier on `PATH` nor a
   `build.rustc` in a Cargo configuration file replaces the pin. It builds the `kestrike-tools` binary for
   the host (`--target <host>`, which also takes the place of a configured `build.target`) into
   `target/tools/<host>/debug`, with the top level as the build's working directory, `RUSTUP_TOOLCHAIN` set
   to the pinned toolchain's full name `<pin>-<host>`, as the list named it, and `RUSTUP_AUTO_INSTALL=0`.
   For this build it clears `RUSTFLAGS`, `CARGO_ENCODED_RUSTFLAGS`, `RUSTDOCFLAGS`,
   `CARGO_ENCODED_RUSTDOCFLAGS`, every `CARGO_PROFILE_*`, every `CARGO_BUILD_*` except `CARGO_BUILD_JOBS`,
   every `CARGO_TARGET_*` (`CARGO_TARGET_DIR` included), `RUSTDOC`, `RUSTC_WRAPPER` and
   `RUSTC_WORKSPACE_WRAPPER`, and keeps the rest. It then sets `RUSTC_WRAPPER` and `RUSTC_WORKSPACE_WRAPPER`
   to `/usr/bin/env`, which outranks a wrapper a Cargo configuration file names and starts rustc with the
   same arguments and environment. Cargo keeps its cache of rustc's answers in
   `target/tools/.rustc_info.json` only when each wrapper is a file it can hash, and the empty value, which
   Cargo also reads as no wrapper, turns the cache off, so every call would run rustc's probes again. Where
   `/usr/bin/env` is no executable file, or the `rustc` path holds a `=`, which `env` would read as an
   assignment, both wrappers take the empty value instead. While `RUSTUP_HOME` is set, Cargo fingerprints
   rustc for that cache as `RUSTUP_HOME/toolchains/<RUSTUP_TOOLCHAIN>/bin/rustc`: the full name gives the
   path of rustup's own directory for the toolchain, and a bare pin gives no file, which turns the cache
   off. The launcher also sets `CARGO_BUILD_BUILD_DIR=target/tools`, which outranks a configured
   `build.build-dir`, so the build's fingerprints and lock stay under `target/tools`. With `--target`, the
   repository's `target.<cfg>.rustflags` apply to the binary and its dependencies and not to build scripts.
   A tool is then the same program whatever lane starts it. Ahead of Cargo, the launcher starts the pinned
   `rustc -vV` itself in the build's environment, and a rustc that exits nonzero or cannot start fails the
   call as a failed build does: with Cargo's cache, a call that compiles nothing starts no rustc of
   Cargo's, so this check is the one rustc start of a warm call. A toolchain whose `rustc -vV` succeeds
   while a later probe of Cargo's would fail is refused at the next call that compiles. Cargo writes the
   cache through a link at its path, so the launcher refuses, just before Cargo runs, where
   `target/tools/.rustc_info.json` exists and is not a regular file. Cargo stores a probe that ran and
   failed in that file and replays it while rustc's file stands unchanged, so a failed call removes the
   file where it is a regular file, and the next call probes rustc again.
3. Replaces itself with the binary, started as `kestrike-tools <top> <tool> <arguments>` in the caller's
   directory, with `<top>` the top level's canonical path. The binary gets the caller's environment as
   bash passes it on: bash, which runs the launcher, may set `PWD`, `OLDPWD`, `SHLVL` and `_`, and leaves
   every other variable as the caller set it, a relative `RUSTUP_HOME` and `CARGO_HOME` included.

The build prints nothing unless it fails. Cargo's fingerprint decides whether it compiles anything, and
Cargo's lock on `target/tools` makes a second caller wait for the first; that wait has no limit of its
own, so the caller's deadline counts it. The launcher keeps no record of its own of a current binary and
compares no file time: each call resolves the pinned toolchain, runs the one `cargo build` and starts the
binary that build left, and a failed build starts none. Cargo's lock orders the builds of two calls at
once in one checkout and covers the build alone. Where the two builds differ for the same host, the call
whose build ended first can start the binary the other's build left, and the call whose build ended last
starts its own. Two builds differ where the calls' `CARGO_HOME`, `HOME` or `RUSTUP_HOME` differ, or where
the sources are edited between the two builds. The fingerprint compares file times: a source changed
under an older time keeps the old binary until `target/tools` is removed. The build passes `--locked`: it
reads the tracked `Cargo.lock` and fails where the manifests ask for another resolution, and it writes no
lock. Git replaces a lock that its ignore rules matched with the tracked bytes, without a word, at a
checkout, a merge or a rebase, so a clone that held an untracked lock reads the tracked file. A branch
that changes a manifest writes the lock's change with one resolving command without the flag, run by its
author, and commits it with the manifest. Where a branch brings manifests from another tree, or meets another
open change in the lock, its author starts from `main`'s `Cargo.lock`, applies the manifest changes and runs
one resolving command without the flag.

The build reads Cargo configuration from the checkout, from each directory above it and from `CARGO_HOME`,
as a script was read from the checkout, so a checkout that another user can write, or one below a
directory another user can write, is no safe place to start a tool from. The launcher adds no check of
its own for that; a tool's own ownership checks run after the build.

### A fresh build

With the two words `--fresh-build <directory>` ahead of the tool's name, the launcher builds the binary
for that one call and starts the binary that build left. `<directory>` is an absolute path of an existing
directory that holds no entry and is itself no link. The launcher trusts that directory as the caller's
own and adds no ownership check. The directory is Cargo's build directory and its target directory for
the call (`CARGO_BUILD_BUILD_DIR` and `--target-dir`), so Cargo finds no fingerprint and no binary of an
earlier build and compiles the checkout's sources, with the same pinned toolchain and the same cleared
variables as every call. The call reads and writes no entry of `target/tools` and waits for no other
call's build. The launcher then starts `<directory>/<host>/debug/kestrike-tools` as
`kestrike-tools <top> <tool> <arguments>`. A failed build exits 127 with the build's output and starts no
binary, the one under `target/tools` included. The build stays in the directory, which the caller
removes.

A caller that credits a tool's result against a revision asks for this form: the shared binary follows
Cargo's fingerprint, which compares file times, and a fresh build compiles the sources that stand in the
checkout. Its callers are the operator's run of `readiness judge` whose receipt is credited against a
revision, which [the CI guide](ci.md#hardware-and-fis) gives as
`bash scripts/tool.sh --fresh-build DIR readiness judge`, the reruns of the tools `readiness`, in its
`judge`, and `readiness-admission`, and the `quint` lane of `scripts/rust-lane.sh`. The lane builds into a
new `target/quint-tools.XXXXXX` of the checkout ahead of its runner, exports that build's binary as
`KESTRIKE_REPLAY_TOOLS`, and removes the directory behind the runner or at an earlier exit; `tools` of
`crates/kestrike/src/bind/fixture.rs` starts that binary for the generated-traces tests of the binder, detect,
route and detect-witness replays, and starts `bash scripts/tool.sh` where the variable is unset. Each rerun
makes the directory inside a directory of its own under the
checkout's `target` and attempts to remove both before every return; a failed removal replaces the
rerun's result with a fault. Either tool keeps the disposition of SIGINT, SIGTERM and SIGHUP
it inherits and changes no signal mask; at the default action such a signal ends it at once, and during
the rerun it leaves the rerun's directory in place. A signal the starter blocked stays pending.

### Failures

| Exit | Cause | Output |
| --- | --- | --- |
| 127 | A variable the launcher clears or sets carries an attribute other than export in its shell | `tool.sh: the variable <name> is a name reference`, `... is readonly`, `... is an array`, `... is an integer`, `... carries a case attribute` or, for any other attribute, `... carries the attribute <letters>`, on standard error. Where a variable carries several, the line names the first in this order |
| 127 | The read of those variables' attributes gives no record for a name: the `declare` builtin is disabled, say, or a shell function stands in the place of `builtin` | `tool.sh: cannot read the attributes of the build's variables` |
| 127 | The top level cannot be found | `tool.sh: cannot find the top level` |
| 127 | `--fresh-build` is the last word, or the word after it is empty or a relative path | `tool.sh: --fresh-build names no absolute path` |
| 127 | The path after `--fresh-build` is absent, is no directory or is a link | `tool.sh: <path> is not a directory` |
| 127 | The directory after `--fresh-build` holds an entry, a name that starts with a dot included, or the launcher cannot list it: it lacks read permission, or a glob setting of the listing cannot be made | `tool.sh: <path> is not an empty directory` |
| 127 | The workflow path is absent, a directory, a FIFO, a device or another file that is not a regular file once links are followed | `tool.sh: <path> is not a regular file` |
| 127 | The workflow is a regular file that cannot be opened, or a read of it fails | `tool.sh: cannot read <path>` |
| 127 | The workflow holds no pin line, two or more, or a pin whose value holds whitespace | `tool.sh: <path> pins no single STABLE toolchain` |
| 127 | No executable regular file named `rustup` stands on `PATH` | `tool.sh: no rustup on PATH` |
| 127 | `rustup show` names no single `Default host` | `tool.sh: rustup names no single host` |
| 127 | `rustup toolchain list` fails | `tool.sh: rustup lists no toolchains` |
| 127 | The list names no `<pin>-<host>`, `rustup which` fails or names no absolute path, or no executable `rustc` stands beside that `cargo` | `tool.sh: the pinned toolchain <pin>-<host> is not installed; install it with: rustup toolchain install <pin>`, `... has no cargo` or `... has no rustc` |
| 127 | `target/tools/.rustc_info.json` exists and is not a regular file: a link, a dangling link, a FIFO or a directory | `tool.sh: <path> is not a regular file` |
| 127 | The pinned `rustc -vV` exits nonzero or cannot start, or the build fails, a `Cargo.lock` that is missing or does not satisfy the manifests included, and a download that fails for a locked package the Cargo home lacks. A toolchain whose `rustc -vV` succeeds while a later probe of Cargo's fails is refused at the next call that compiles | rustc's or Cargo's output, then `tool.sh: the build of kestrike-tools failed`; the launcher removes a regular `target/tools/.rustc_info.json`, and the next call probes rustc and builds again |
| 127 | An entry of `src/tools/` or `tests/` is outside the rules of [Adding a tool](#adding-a-tool), an entry of a judge's directory or a list of the build script stops it as [What a port keeps](#what-a-port-keeps) states, a tool root lacks `NAME` or `run`, or two tools share a name | the build script's `kestrike-tools build script: <path>: <reason>` line or rustc's error, then the line above |
| 2 | The tool name is missing or names no tool | the binary's `kestrike-tools:` line on standard error |

Every other exit code is the tool's own. A tool returns 127 of its own on no path, but a 127 of a child can
reach the caller through a tool that passes its child's status on, `peak-rss run` (as
[The tool peak-rss](#the-tool-peak-rss) states) and `bounded-start` among them, and the exit code alone does
not tell that 127 from the launcher's. The launcher exits 127 on its own
failures even when standard error is closed or full.

## Adding a tool

Add each new script, helper or check as a Rust tool of `crates/kestrike-tools` run through `scripts/tool.sh` or as a test of its crate; [What gets committed](../../AGENTS.md#what-gets-committed) gives the rule for Python and for new shell files, and [the Python rise check](#the-python-rise-check) says what the tool refuses and which changes need an exception that already stands at the base.

A port adds files. The package's `build.rs` lists `crates/kestrike-tools/src/tools/` and
`crates/kestrike-tools/tests/` whenever Cargo runs it and declares a module for each tool and case entry,
and each unit test file is declared by its owner, so no tool, case or
unit test file has a registration line. A port still adds one sorted `pub mod` line to
`crates/kestrike-tools/src/lib.rs` for a new library module and a line under `[dependencies]` of
`crates/kestrike-tools/Cargo.toml` for a dependency it needs. A port that brings rules from a file that
stays in the tree, a Python file, a lane script or the launcher, a file its script loads included, adds a
row to [Rules held twice](#rules-held-twice).

1. Write the tool as one module under `crates/kestrike-tools/src/tools/`: a file `<module>.rs`, or a
   directory `<module>/` with `mod.rs`. Its root holds `pub const NAME: &str = "<tool>";` and the entry
   `pub fn run(top: &Path, args: &[OsString]) -> u8`, its own or re-exported with `pub use`. A root that
   needs its name in another constant takes it from `NAME`. `top` is the checkout's top level, which a
   script took from its own path. `NAMES` lists the names in ascending order of their bytes, whatever the
   module names.
2. Put a function that two tools share in a library module, declared with one `pub mod` line in
   `crates/kestrike-tools/src/lib.rs`, kept sorted. A tool may call another tool's public entry, such as
   `scan_range` of `scan-weakened-tests`, which takes the Git environment and the report stream as
   values.
3. Declare a unit test file in its owner with `#[cfg(test)] #[path = "<m>_tests.rs"] mod tests;`. From a
   library module's `mod.rs` the path is `"../<m>_tests.rs"`. A tool's own files, its unit test files
   included, stand inside its directory: rustc reads a tool root through `#[path]` and resolves a `mod`
   line or a relative `#[path]` inside it beside the root, and every `<id>.rs` directly under
   `src/tools/` is a tool. A tool with unit test files of its own is therefore a directory, whose
   `mod.rs` declares them with `#[cfg(test)] mod tests;` or
   `#[cfg(test)] #[path = "<m>_tests.rs"] mod tests;`. A test module
   whose items another test file uses is declared `pub(crate) mod tests;`, as
   `crates/kestrike-tools/src/paths.rs` declares the one that holds `Scratch`.
4. Add an integration case under `crates/kestrike-tools/tests/`: a file `<case>.rs`, or a directory
   `<case>/` with `mod.rs` and its helpers beside it. A file case declares no module file, since
   its `mod h;` would read `tests/h.rs`, itself a case; an inline `mod h { ... }` is fine. A helper
   that several cases share is a case of its own, which the others reach as `crate::<helper>`.
   A case takes the directory for its scratch files from `scratch_root` of
   `crates/kestrike-tools/tests/scratch_support.rs` and makes a directory of its own there; a case of
   that file fails where another file outside `crates/kestrike-tools/tests/measure/` names
   `CARGO_TARGET_TMPDIR` in a string. The cases of that directory read the variable themselves, so in
   a first run under a umask of 002 they pass only once another case has called `scratch_root`.
   Every case is a module of the one test executable `tools`, built from
   `crates/kestrike-tools/tests/tools.rs`, so a test `<rest>` of a case has the id `<case>::<rest>`, and
   one process runs every case: the tests of all cases run as threads of one libtest process, so a setting
   that applies to the whole process (the umask, the working directory, the environment, a signal
   disposition, a resource limit) is made in a child process the case starts, or it holds for every case.
   `scripts/test-inventory.json` lists the package's targets, `doc:kestrike_tools`, `kestrike_tools` and
   `tools`, and a case adds no line there. The test selection therefore counts the `tools` executable as a
   whole: a deleted case module is found by the weakened-test scan, whose blocking class `case-removed`
   names a case of the base that the head lacks (see
   [the pre-push checks](ci.md#pre-push-checks)), and whose report line names removed assertions. The
   reader of a regression target in `scripts/verify-receipts.py admit` resolves no case id of `tools`,
   so an intake record that names such a test waits for that script's own port.

A case that starts a child puts a stand-in in the place of each program the tool starts, so the crate's
test run needs no Quint and no cargo mutants. The stand-in is most often a script the case writes in a
scratch directory, which the child finds because that directory is its whole PATH or stands ahead of the
host's PATH, or because the case names the stand-in to the tool by its whole path; one case of
`crates/kestrike-tools/src/measurement_frame/declarations_tests.rs` links `/usr/bin/cat` as a stand-in
that is no script. The guest binder cases use the tracked `crates/kestrike-tools/tests/guest_binder/qemu` stand-in, which trusts the case's state directory and starts `/bin/bash`, `/usr/bin/stat`, `/usr/bin/head`, `/usr/bin/tr`, `/usr/bin/iconv` and `/usr/bin/sleep` by their whole paths. The run needs `git`, which a case starts from the host's `PATH` on a scratch tree the
case makes; some cases also ask `git` about the checkout itself and write no tracked file there, as
`crates/kestrike-tools/src/hook_tests.rs`, `crates/kestrike-tools/src/rust_tokens_tests.rs` and
`crates/kestrike-tools/tests/mutants_diff/functions.rs` list its tracked files.
Where a tool sends Python text of its own to python3
(`crates/kestrike-tools/src/measurement_frame/declarations.rs`, and no other without
a ruling), named cases of its test file run that text under /usr/bin/python3 through a stand-in that
execs it, on files the case writes, load no tracked file, assert nothing the interpreter words, fail on a
host without the interpreter, and are deleted with the text by the port of the files it reads.
`crates/kestrike-tools/src/measurement_frame/declarations_tests.rs` holds those named cases. The test run
needs the host's Python for them and for the cases of the test files that follow, and a case that starts
the interpreter is added to no other file without a ruling.
The three process cases of `crates/kestrike-tools/tests/fis_controller/judged.rs`, which are
ignored by default, run the registry check of the controller's judgment in the controller's process
over the checkout's own registry files, and hold that the episode starts the host's `python3` for no step.
The tool `suite-with-selection` judges its run with the selector library in its own process, and the
cases of `crates/kestrike-tools/tests/suite_with_selection/` read the declared inventory from the tools
binary's `select-tests inventory`; they start no interpreter. The cases' stand-in
`cargo` is a script that `/bin/bash` runs. It reads `/proc/$$/stat` and the links of `/proc/$$/fd`, and
starts `readlink`, `cat`, `ls`, `grep`, `sort`, `sleep`, `mkdir` and `chmod` of the host's `PATH`. In the
cases that send the tool a stop signal it reads `EPOCHREALTIME`, which `bash` holds from version 5, to
end half a second behind the signal; under an older `bash` that stand-in suite does not end, and those
cases fail at their limit of 120 seconds.
The cases of `crates/kestrike-tools/tests/rust_lane/` and of the entries `rust_lane_*` beside it run
`scripts/rust-lane.sh` over stand-ins. The lane script starts the `python3` of the host's `PATH` for its
inline programs, so a case that reaches one fails on a host without the interpreter. The GenMC case
list in `crates/kestrike-tools/tests/rust_lane_checkers/genmc.rs` and the hardware gate's admission rows
and the aggregate's lanes in `crates/kestrike-tools/tests/rust_lane_workflows/event_policy.rs`
start the interpreter directly. The aggregate's case starts it once for the test process, to print the
jobs `selected_jobs` gives and the keys of `lane_domains` of `scripts/verify-receipts.py` for each
event, which it compares with the lanes and profiles the workflow's text selects; the receipt
verifier's port replaces that start with the Rust aggregate. The ASan, QEMU, workspace and qualified cases replay the workflow's
`Obligation receipt and credit` step against the lane's evidence. The receipt verifier's port removes
that step's interpreter start. The cases of `crates/kestrike-tools/tests/rust_lane/quarantine.rs` start the host's `python3` for the
quarantine lane's own inline program, which loads `scripts/select-tests.py`; they fail on a host
without the interpreter and lose that start with the port of the lane's program and of the selector. The lane's lines also start the tool `peak-rss` through the launcher, which the cases
of `rust_lane_build.rs`, `rust_lane_held.rs` and `rust_lane_suite.rs` reach through the lane's step
`tool`, its build steps, its hold probe and its bounds; `crates/kestrike-tools/tests/rust_lane/tool.rs`
builds the tool once for the test executable through the launcher, and each of those cases prints a
`skipped:` line and passes where the launcher finds no `rustup` or no pinned toolchain. The stand-in
suite starts the tools' binary that build left under `target/tools/<host>/debug/` as its runner.
The moved workspace cases use a private launcher that dispatches to the same binary. The
hold-timeout case dispatches `holds` to a probe whose trying step pauses so the test can check the
lane's unheld fallback after the tool's own timeout.
`cargo_starts_the_workspace_lane_s_runner_from_a_checkout_path_that_holds_whitespace` of
`rust_lane_build.rs` also starts the `cargo` of the host's `PATH` on the pinned stable, which starts
that binary as its runner; the case prints a `skipped:` line and passes where no executable
`cargo` stands on `PATH` or `rustc` of that release does not answer.
The lane script's Rust cases in `crates/kestrike-tools/tests/rust_lane_summary.rs` and
`crates/kestrike-tools/tests/rust_lane_tsan.rs` that take the declared
inventory read it through the `select-tests inventory` helper of the `suite_with_selection` cases.
The cases of the red-green tool (`children.rs`, `defects.rs`, `directories.rs`, `git_steps.rs`,
`lock.rs`, `proven.rs`, `reds.rs`, `rejected.rs`, `signals.rs` and `trees.rs` under
`crates/kestrike-tools/tests/red_green/`) run the tool, whose legs start the built binary as the tool
`reproduce-test`, with a test executable and a `cargo` that are Python stand-ins under the `python3` of
the host's `PATH`; `crates/kestrike-tools/tests/red_green/children.rs` links /usr/bin/python3 into the
one directory of a case's `PATH` in one case, and in two more names as the legs' program a shell wrapper
that records its signal mask or writes a marker and then runs the built binary. The cases that stub the
runner name as the legs' program a POSIX `sh` stub that starts the test executable in a role, which runs
the built binary and changes what it printed or left. The cases of `crates/kestrike-tools/tests/plant_runner/`
run the plant runner, whose proof reruns start the built binary again as the tool `reproduce-test`, with a
`cargo` and a test executable that are the test executable started in a role and a POSIX `sh` `rustc`, all
three on the case's `PATH`; they start no interpreter. One case of `crates/kestrike-tools/tests/test_run/command.rs`, `a_tree_whose_lock_is_absent_or_stale_ends_as_rejected_input`, starts the tool with the test run's own `CARGO` on three scratch packages and builds and runs the control package's one test, so it needs a working Cargo and `rustc`. One case of
`crates/kestrike-tools/tests/pre_push_checks/row_unit.rs` starts a `python3` of the host's `PATH` from
its row's stub and is skipped where none loads `ctypes`. One case of
`crates/kestrike-tools/tests/readiness.rs`,
`the_launcher_s_check_of_the_checkout_exits_0_with_an_empty_standard_error`, starts the tool `readiness`
on the checkout itself as `bash scripts/tool.sh readiness check`: the launcher builds into the checkout's
`target`, and the tool's `check` starts Cargo for the source lister, the `python3` of the host's `PATH`
for a Python source's declarations, and Git. It is the one case that runs the whole check over the
committed catalog and record, and `docs/DECISIONS.md` holds its ruling. The cases of
`crates/kestrike-tools/tests/plants_due.rs` start `bash scripts/rust-lane.sh plants-due` in a Git
checkout of their own, and through it the `python3` of the host's `PATH`: the rule under test is the
Python text of the lane script's `plants_due`. That text starts `bash scripts/tool.sh plant-runner roots`
for a tree, and each case's checkout holds a stand-in `scripts/tool.sh` that starts the tool of this
build, which starts a real `cargo` by its path: the one that runs the test, where Cargo names it in `CARGO`,
else the first on the host's `PATH`; a stand-in `rustup` on each case's `PATH` prints that path for the
lane. The cases of `crates/kestrike-tools/tests/plant_runner/roots.rs` start the tool
the same way on a tree of their own, and one of them on the checkout itself. Cargo runs
`metadata --no-deps --offline` for them, which reads manifests, lists directories and writes no file.
Each case of `plants_due.rs` copies
`scripts/rust-lane.sh`, `scripts/verify-receipts.py`, `scripts/judge-rc11.py` and
`scripts/test-inventory.json` from the tree into its checkout, asserts the lines the rule prints and
its exit and nothing the interpreter or Cargo words, and fails on a host without the interpreter or
without Cargo; `docs/DECISIONS.md` holds the ruling for both files. The change
that moves that rule's walk to a tool deletes the cases' use of `python3`.

In both directories the build script checks each entry whose name starts with a byte other than `.` and
that is a directory, a link to one, or named `*.rs`; the directory's own root (`src/tools/mod.rs`,
`tests/tools.rs`) is skipped. It passes over every other entry, so an editor's swap or lock file, a backup
`x.rs~`, a merge's `x.rs.orig`, `.gitkeep` and `README.md` change no generated list; a newer time on one
still reruns the build script and rebuilds the binary, so build output and links into it stand outside
both directories. A checked entry is a regular file `<id>.rs` or a directory `<id>/` that holds a regular
file `mod.rs`, with `<id>` matching `[a-z][a-z0-9_]*`. Any other checked entry stops the build with its
path: a directory without `mod.rs`, a link, a `*.rs` entry of another file type (a fifo, a socket, a
device), `<id>.rs` beside `<id>/`, a name outside the pattern, a Rust keyword, or a name the build
reserves: `std` and `tests` under `src/tools/`, which `src/tools/mod.rs` uses, and `std` and `tools` under
`tests/`: `std` is the path that `tests/tools.rs` uses, and `tools` is the name of that root file. The
build script reads listings, so an untracked file counts. A tool root without `NAME` or `run` is rustc's
unresolved-name error, and two tools of one name are rustc's `unreachable pattern` error.

In a judge's directory the build script passes over a name that begins with `.`, and a regular file named
other than `*.rs` or `*.json` that `PRODUCTION` leaves off, so a backup `x.rs~`, a merge's `x.rs.orig`,
an editor's swap file and a note change no digest. The script reads a judge's directory at its runs,
which a change under `src/tools/` or `tests/`, of `build.rs` or of a file it hashes starts: a link, a FIFO
or a stale list entry added since a run stops the build at the next one, and a stray `*.rs` or `*.json`
file without a left-out name enters that judge's constant there. The case
`judge_digests::the_hashed_set_is_the_production_set` lists each judge's directory at its own run and
names each of these by its path.

`cargo fmt --all -- --check` reaches neither the tool roots nor the case files, since they are declared
through `include!`. The `rust-format` job and the rustfmt over every tracked Rust file that `AGENTS.md`
names format them.

A change under either directory reruns the build script, so the next call of `scripts/tool.sh`
rebuilds the binary. A change of a file the build script hashes reruns it too and changes that judge's
constant, and an edit of a judge's test file compiles nothing beyond the test targets. The script runs
when a file it hashed changes or is gone; a file that joins a judge behind a build that failed for its
absence enters the constant at the script's next run, and until then `judge_digests` fails by that
file's name. Cargo compares the times of the directories and their entries with its last run,
so an entry is missed when the directory and its entries all carry older times, as when an archive
that holds the directory is unpacked with its times: a missed tool's call exits 2 with the binary's
refusal, and a missed case fails `every_entry_of_tests_is_a_case` in
`crates/kestrike-tools/tests/tools.rs`. Removing `target/tools` repairs a missed tool, and removing the
test run's own build directory (Cargo's `build.build-dir`, the target directory unless it is set apart)
repairs a missed case. The generated declarations name each file by its
absolute path, and rustc's diagnostics and a panic's location name a tool or case file by it. The build
script watches the two directories and each file of a judge it hashes by their absolute paths, so a checkout moved or copied with its
build directory reruns it at the next build, and each generated list asserts at compile time that
`CARGO_MANIFEST_DIR` is the package path it was written for: a list left from another place stops the
build with `the package moved after its build script ran; remove the build directory`.

The change that makes a tool startable deletes its script and the script's self-test with `git rm`, and
edits each caller's command text; for a script switched one starter at a time, that change is the one that switches its last starter, as the entry of 2026-12-07 on Python self-test cases in `docs/DECISIONS.md` states. A change that lands Rust cases for rules of a script ahead of that change deletes each Python self-test case whose last asserted rule it lands, with the support lines that lose their last user, names each deleted case beside its Rust case in the pull request's rule map with a planted defect that fails the Rust case, adds no Python line and changes no line of the script; which cases stay, and what a Rust case holds of the script while it stands, is in the entry of 2026-12-07 on self-test cases in `docs/DECISIONS.md`. Each change that turns a caller's command text from a script to its
tool is a switch, in the words of the entry of 2026-12-07 on the row files in `docs/DECISIONS.md`. The
same change removes each row of
[Rules held twice](#rules-held-twice) that names a file it deletes. A change that deletes a Python file
deletes the file's row file, `<path>.lines` under `crates/kestrike-tools/tests/python_lines/rows/` for
the Python file at `<path>`, and touches no other row file. By the row files the case
`python_lines::checkout::each_tracked_python_file_has_a_row_and_holds_at_most_the_row_s_lines` holds each
tracked Python file to a count of lines. A change that removes lines of a Python file that stays leaves
the file's row file as it is; the row files are lowered to the tip's counts by a change of their own.
Beside the case, the tool `python-rise` fails a range of commits in which a commit adds a Python file,
adds more lines to one than it removes, adds a row file or raises a row file's count, unless
`verification/python-exceptions.json` names the Python file in the tree of the range's base and, for the
Python file's rise, the commit sets the row file to the file's count.
The hosted job `comment-policy` of `.github/workflows/agent-checks.yml` runs it on a pull request of this
repository and on a push to `main`. [The Python rise check](#the-python-rise-check)
states its rule and the two kinds of change that get no run.
`scripts/hit-gate.py` and its
self-test stay, cut to the items that standing scripts load, until those scripts are ported; the rows
of its removed rules leave with the cut, and the rows of the staying items stay until the file leaves.
`judge-tlc` and `tla-check` are the TLC judge and runner.

`scripts/select-tests.py` stands the same way, cut to what the receipt verifier, the
hardware lane and the self-tests of the lane script and the receipt verifier load, and its self-test is
deleted: the tool `select-tests` serves every command a caller starts, and the cut file leaves when no
tracked file loads it.
`scripts/judge-verus.py` stays too, cut to the functions that `scripts/verify-receipts.py` and
`scripts/judge-kani.py` load; its
commands are the tool `judge-verus`, a start of the file exits 1 with one line that names the tool, and
its self-test is deleted. The file leaves with the last of those loaders.
The `quint` lane runs `bash scripts/tool.sh quint-check`. The Rust runner selects all 45
families through `RUN_TABLE` and preserves the declaration order. The `cases` word prints one
JSON array in that order with case fields, input texts and the projection module for each join
projection. A case whose family is outside the run table makes the listing refuse with exit 2.

The Rust library and family CLI tests compare the declarations, outputs and refusals with
recorded runs.

The tool `judge-quint` is the Quint judge's one implementation: the Python judge left with the
change that turned the workflow's join, the `quint` lane's five starts and the receipt verifier's five uses
to the tool. Its entry, `crates/kestrike-tools/src/judge_quint/command.rs`, serves twelve words. `trees`,
`identity`, `shard`, `artifact` and `host-run` are the lane's: `trees --node DIR --modules DIR` and
`identity --java PATH --node PATH --apalache DIR --quint PATH --evidence DIR [--shard N]` print nothing at exit
0, `shard --shard N` prints that shard's case names one a line, `artifact --shard N` the name of the directory a
join reads the shard from, and `host-run` a host run's name. `judge --evidence DIR [--revision SHA]` writes
`report.json` and `receipt.json`, and for a join `quint-shards.json` and `pins.txt`, in the evidence directory,
prints the report as one line and exits with the report's code, 0 to 3; `pins --evidence DIR [--revision SHA]`
prints the `cases` entries of a run it credits with the registry's `cases` map unread, or its refusal with the
report's code. On every word an error of class `Refusal`, `Os` or `Key` is one line on standard error and exit
2, and an error of class `Type`, `Value`, `Runtime`, `Index` or `Loop` is one line and exit 1 with no report or
document written, so `judge`'s exit 1 is the report's code only where `report.json` stands. Five words print one
document on standard output and write no file:
`derive --evidence=DIR [--revision=SHA]`, one JSON object of `receipt` and `report` at exit 0
whatever the report's code, with the join's run read from `GITHUB_RUN_ID` and `GITHUB_RUN_ATTEMPT` or
`QUINT_HOST_RUN`; `model-files`, each path a receipt binds, one a line, the judge's own sources behind the
models; `blocked-cases`, the registry's blocked mapping with the registry's digest; `outcomes`, each case's
`expected` word with its `invariant` and `temporal` properties by name; and `properties FILE`, the properties the passing cases of a model check with the
digest of the model text read. The judge reads the roster from the Rust case declarations.
When judging a result, it reads that case's inputs and derives its command, constants and log
verdict from the same runner. A join case resolves properties within its
projection module. The recorded view tests compare commands, input digests, constants, verdicts
and properties with the frozen reference.
The reproducer's script left the tree behind its self-test and the hardware lane's script, and the
tool `reproduce-test` is the one implementation of the reproducer's command. The case
`every_tool_that_builds_the_library_test_target_in_release_names_one_unit_count` of
`crates/kestrike-tools/tests/rust_lane_loom.rs` holds `LIBRARY_TEST_UNITS` of
`crates/kestrike-tools/src/test_run/run.rs` to the lane script's count.
The two generators of `crates/spdk-sys`, `crates/spdk-sys/native/macro_closure.rs` and
`crates/spdk-sys/native/layout_table.rs`, with `crates/spdk-sys/native/pattern.rs` that both include,
are Rust programs outside this crate: `crates/spdk-sys/regenerate.sh` compiles each with `rustc --edition 2024`
and starts it, and the crate's unit tests run each entry in the test process.

## Rules held twice

Each row names a Rust module and a file that stays in the tree: a Python file, a lane script, the
launcher or a Rust module of another crate. The two hold the same rules. Some rows name a test that
holds the pair or a part of it. For every rule a row lists that no test named in its row holds, an
editor of one file reads the other.
Where an edit changes a rule a row lists, change both files in one pull request and show that they agree
on recorded inputs, or port the second file and remove its rows. A second file stays while it stands in
the tree, and a port's own script is listed until the change that deletes it.

| Rust module | File that stays: Python, lane script, launcher or a Rust module of another crate | Rules held in both |
| --- | --- | --- |
| `crates/kestrike-tools/src/acceptance/lane.rs` | `scripts/verify-receipts.py` | The command the lane adapter starts and what it reads of that command's output: the words `credit --job <job> --evidence <evidence> --revision <revision> --receipt <receipt> --read-only`, followed by `--module <module>` for a module that is not empty, behind the verifier's path, started by the adapter's interpreter in the checkout's top with the caller's variables less `GITHUB_STEP_SUMMARY`; the report on the first line of standard output, decoded with replacement, read as the verifier's report where it is an object that holds `obligations`, whatever else it holds, and otherwise refused as `verify-receipts credited nothing (exit <status>): <crash>; <last line of standard error>`, where `<crash>` is an object's `crash` member (`None` where it holds none), the line itself where it is no object, or `no report` for an empty line; ahead of both, a first line nested deeper than `json::MAX_DEPTH` levels is the fault `the report of verify-receipts credit nests deeper than <limit> levels`, which names the depth alone. With `crates/kestrike-tools/src/acceptance/verdict.rs`, whose `lane_verdict` reads the report's shape: `blocked` as an object from a record id to that record's withheld values; `obligations` as the records the credit judged; and `refusals`, each an object with `code`, `reason` and `record`: a refusal applies to a record where its `record` is absent, is `null` or equals the record's id, and the verifier also writes other values there, such as the label of a lane that no record names or the name of a census surface. `missing` is the acceptance judge's own entry for a lane it refused, which `lane_verdict` reads ahead of the report's members; the verifier writes none. |
| `crates/kestrike-tools/src/chaos_replay/` | `chaos/harness/run_scenario.py` | The judge's wait and argument vector and what its exit and receipt mean: `JUDGE_WAIT` in the Rust module and `JUDGE_WAIT_S` in the Python file, 600 seconds; the outcome of each exit, `expected` in the Rust module and `OUTCOMES` in the Python file (0 `held`, 1 `broken`, 2 `invalid`, 3 `incomplete`); a judge's argument vector, `python3 -I -B <judge file> <row> --evidence <evidence> --receipt <receipt>`, which the Python file starts with its own interpreter; and the rule text a broken receipt's detail holds, the row's `control.expect` as a substring of `key.detail` where that detail is a string; the Python file refuses a detail of another kind, and the Rust module also finds the rule as an exact member of a list detail or a key of an object detail. |
| `crates/kestrike-tools/src/classify_atomics/command.rs` | `scripts/verify-receipts.py` | The protocol between `tool_document` of the Python file and the entry of `check`: the Python file starts `bash scripts/tool.sh bounded-start --seconds 60 --bytes 1048576 -- classify-atomics check --catalog FILE --inventory FILE` with standard input on a pipe whose write end it holds until the start returns, and reads standard output as one JSON object with the lists `refusals` and `reported`, taken at exit 0 and at exit 1 exactly where `refusals` holds an entry; at exit 2 it reads the `error` member of the object the entry writes for an input it cannot read, and on every other end the last line of standard error, which the entry writes for a usage fault (exit 2), an end of the judgment (exit 1) and a failed write (exit 120). The cases of `scripts/test-verify-receipts.py` that run `census_judgment` unpatched hold the documents of exits 0 and 1; no case there holds the Python file's reading of another end. The Python file stages the catalog's census members alone and the inventory whole; the entry reads JSON integers of at most 4,300 digits and nesting to 1,000 levels (`crates/kestrike-tools/src/json.rs`), so an inventory past either that the Python file's interpreter read ends the check with exit 2 and reaches the Python file as a crash, as does a committed census past either. |
| `crates/kestrike-tools/src/classify_atomics/judge.rs` | `scripts/verify-receipts.py` | The jobs whose witness text a census check reads from no source: `UNREAD_JOBS` in the Rust module, `tlc`, `quint`, `tag-compare-x86-64` and `tag-compare-aarch64`, where `control_text` of the Python file answers `tlc` and `quint` from a runner case's declared outcome and the two tag-compare jobs from a site's `flags`. The Rust module refuses a witness of those jobs under `irrelevant-witness` with `<test> is a witness of the job <job>, whose text this check does not read`. |
| `crates/kestrike-tools/src/control_text/cfg.rs` | `scripts/verify-receipts.py` | The reading of a `cfg` predicate and its truth: `name_of`, `word_of`, `cfg_value`, `cfg_formula` and `cfg_truth` under the same names in both, with `CFG_DEPTH`, `CFG_KEYWORDS` and `NEVER_RAW`; the patterns `NAME_CHARACTER`, `CFG_TOKEN` and `CFG_ESCAPE` are `is_name_character`, `tokens` and `escape` in the Rust module, and the refusals `Unparsed` and the `ValueError` of the depth are `Refusal::Unparsed` and `Refusal::Depth`, each with the same sentence. `control_text::cfg_tests` holds the Python file's texts of those names to the digests of `cfg_recorded.json`. Stated differences: a text that holds a lone surrogate has no form the Rust module takes; a refused value holds no sentence; `name_of` gives the NFC form of Unicode 18.0, where Python 3.9 gives that of Unicode 13.0, and the two agree on a text of the characters Unicode 13.0 assigns; `held` answers with a `bool`, where the Python file takes any value and returns the answer of an option as `held` gives it. |
| `crates/kestrike-tools/src/control_text/declarations.rs` | `scripts/verify-receipts.py` | Direct `mod` headers, in source order: comments, literals and closed inline module spans mask nested declarations. Attributes determine the path override, the empty scope for a path attribute the reader cannot parse and exclusion under `cfg(any())`. A letter or number present in only one Unicode table can change a match. |
| `crates/kestrike-tools/src/control_text/items.rs` | `scripts/verify-receipts.py` | Match a function name at a line-start header in masked code. Keep whole attribute lines and the original bytes through the brace that closes the first opening brace after the name. Exclude headers inside closed inline modules. A letter or number present in only one Unicode table can change a name match or a word boundary. |
| `crates/kestrike-tools/src/control_text/reader.rs` | `scripts/verify-receipts.py` | For a Rust function id, return its item text only when one package defines it and every reached scope of that package contains the same definition. Otherwise return empty text. Each lookup reads the checkout anew and propagates the module walk's path errors. Package selection and include resolution have the differences in the roots and walk rows below. |
| `crates/kestrike-tools/src/control_text/roots.rs` | `scripts/verify-receipts.py` | Read library then binary as UTF-8 with universal newlines. Expand a root's sibling include once where its semicolon is code. On a stable tree the sibling must resolve within the package, open as a regular file of at most 8 MiB, decode as UTF-8 and contain only closed block comments. Resolution checks the path before the separate open. Rust uses the UTF-8 bytes of the include name; the verifier spells it in the interpreter's filesystem encoding. Strip its leading byte-order mark and normalize CRLF alone. A rejected include keeps its text. Where the platform refuses a chain longer than its link limit, or a link target with a regular file before `/..`, `/.` or a trailing slash, Rust keeps the include line. If the interpreter resolves the same path to a readable sibling, the verifier inserts its text. A root read fault names the path and carries the I/O error. |
| `crates/kestrike-tools/src/control_text/walk.rs` | `scripts/verify-receipts.py` | Follow the test id up to its last component from each root, taking every matching declaration in order. Inline blocks, path overrides and ordinary module files determine the two directories for the next step. `*` searches every package in name order; another selector names one directory literally, looked up where `crates` is a directory: an absent or denied `crates` yields no packages. For a directory checkout, a selector with no single name returns `InvalidInput`. A denied listing yields no packages. A denied package classification ends the listing with its collected prefix; a denied `src` lookup skips just that package. Only the retained entries are sorted. A wildcard entry takes its kind from the listing where its joined path is at most 4,095 bytes; a longer one is asked by that path and the lookup returns `ENAMETOOLONG` for it, where the verifier skips such an entry that the listing types as no directory and raises only where the listing gives no type. Rust sorts names as UTF-8 with surrogate escapes and spells paths from source as UTF-8; a different interpreter filesystem encoding can change both. Each result owns its text and identifies its directory and root. An unrecognized override contributes an empty scope even partway through the id; it takes precedence over an unclosed block and gives the empty scope there too, and as component 128 it gives the empty scope where a module's text would be refused. A root or module status or read fault reports the path and Rust error. The walk refuses at module depth 128 with `InvalidData` naming the containing file, even where the interpreter still has recursion frames available. An unresolved id that stops earlier does not reach this limit. |
| `crates/kestrike-tools/src/fis_controller/mappings.rs` | `crates/kestrike/src/bind/mappings.rs` | The byte bound on a mappings file, `MAPPINGS_BYTES` in both: the next hops of `MAX_PEERS` peers at `NEXT_HOP_BYTES`, 34 bytes each, plus 1 MiB, 3,276,766 bytes. The binder's constant is `pub(crate)` in a private module and is built from its own `NEXT_HOP_BYTES` and from `MAX_PEERS` of `crates/kestrike/src/net/datagram.rs`; the reader's is the number `65535 * 34 + (1 << 20)`. `the_reader_s_byte_bound_is_the_binder_s_declared_bound` in `crates/kestrike-tools/src/fis_controller/mappings_tests.rs` reads the binder's declarations of `NEXT_HOP_BYTES` and `MAPPINGS_BYTES`, its `use` of `MAX_PEERS` and the declaration of `MAX_PEERS` as source text, each as a whole line that stands once outside comments and literals, requires the `pub use datagram::{...}` group of `crates/kestrike/src/net/mod.rs` to list `MAX_PEERS` under its own name, and compares the reader's constant with `usize::from(u16::MAX) * 34 + (1 << 20)`. |
| `crates/kestrike-tools/src/genmc/case.rs` | `scripts/judge-genmc.py` | The judgment of one case run: `check_line`, `check_graph` and `judge_case`, with the patterns `ABORTS`, `ERROR_EVENT`, `GRAPH_EVENT`, `GRAPH_ERROR` and `TEXT_EVENT`, under the same names in both, and the order of the declared intrinsics, `sorted_values` in the Rust module, which sorts through `sorted` of `crates/kestrike-tools/src/python.rs`, and `sorted(declared["intrinsics"])` of `judge_case` in the Python file. The Rust module's `check_line` is held to the recorded inputs of the table `scripts/judge-genmc-fixtures/check-lines.json`, which the cases of `crates/kestrike-tools/src/genmc/case_tests.rs` read: a kernel text with the line of each message, the count of the candidates that carry it or the line it shares with another call, kernel texts whose first line decides, and kernel texts that give `check` another name or spell those words where none is given. The Python file's `check_line` has no case on the table: the agreement of the two versions is that of the scan both read, for a declared message that is a text and a declared package and kernel file that are relative UTF-8 paths without a `..` component under the checkout, within the lexer's limit that the row of `crates/kestrike-tools/src/orderings/sources.rs` states. The Rust module alone refuses a declared package that is absolute or holds a `..` component and a declared kernel file that is absolute, holds one or leaves the checkout through a link; the Python file attempts the read. A file name with a byte outside UTF-8 names no kernel file in the Rust module, and the Python file reads it. The Rust module reads an execution count or an event's line of at most 4,300 decimal digits (`MAX_INTEGER_DIGITS` of `crates/kestrike-tools/src/json.rs`), a fixed limit equal to the interpreter's default for the conversion of a string to an integer; the Python file's `int` takes the interpreter's active limit, which `PYTHONINTMAXSTRDIGITS`, the option `-X int_max_str_digits` or the running program can set to another value, so a judge under another limit refuses a shorter number or reads a longer one. |
| `crates/kestrike-tools/src/genmc/command.rs` | `scripts/judge-genmc.py` | The judge's argument table and the lines and exits of `options`, `cases`, `identity`, `config` and `judge`, and the arms `derive` and `declared-sources` of the Python file's functions `derive` with `host=False` and `declared_sources`: one parser for every command, the command word, one of `options`, `cases`, `identity`, `config` and `judge` in both, and `derive` and `declared-sources` in the Rust module alone, whose word list and usage name the seven words where the Python file's parser names five and refuses the two as unknown words, and the options `--profile`, `--toolchain`, `--evidence` and `--revision`, each with one value, before or behind the word, a unique prefix selecting its option and a later value replacing an earlier one, and an attached `--`, as in `--profile=--`, read as the empty list, as the parser of Python 3.9.25 reads it; an unknown word refused as `argument command: invalid choice: <repr> (choose from ...)` where it stands ahead of an option's fault and every argument ahead of the first `--` reads as an option or a value; `judge needs --profile and --toolchain` for a `judge` whose `--profile` or `--toolchain` is missing, empty or `--`; `config needs --evidence`, `identity needs --evidence` and `judge needs --evidence` for a `config`, an `identity` or a `judge` whose `--evidence` is missing, empty or `--`, and behind it `identity needs --toolchain` for an `identity` whose `--toolchain` is missing, empty or `--`; `config` reading the directory `--evidence` names in its pure form, with empty and `.` components dropped as `Path` of the Python file drops them; `options` printing the declaration's `options` and `cases` the cases of `profile_cases`, one to a line, with one line feed at the end and a lone line feed for none, the Rust module writing each name as UTF-8 bytes whatever the locale and the Python file through its standard output's encoding, strict UTF-8 under `en_US.UTF-8`, the rows' locale; `identity` printing `{"identity": "<evidence>/identity.json"}` and one line feed; `judge` printing its report as one line with sorted keys and one line feed, `judge-genmc: <reason>` on standard error where the report holds a reason, and the report's code, 0 to 3, as the exit; `derive needs --profile, --evidence and --revision` for a `derive` whose `--profile`, `--evidence` or `--revision` is missing, empty or `--`; `derive` judging the evidence as `derive(evidence, revision, profile, host=False)` of the Python file does, with the identity checked on the record alone and each case's command checked by names, starting no child and writing no file, and printing `{"receipt": ..., "report": ...}` as one line with sorted keys, as `json.dumps(value, sort_keys=True)` writes it, and one line feed, exit 0 whatever the report's code; `declared-sources` printing the paths `declared_sources` of the Python file returns for the committed declaration as one JSON array of strings and one line feed; `--toolchain` under `derive` and every option under `declared-sources` read and left unused; `judge`, `identity`, `derive` and `declared-sources` served on Linux alone, each refused elsewhere with `the command <word> is served on Linux alone` and exit 2; a refusal, a failed read and a missing key as one message `judge-genmc: <words>` ending in one line feed, exit 2. Where the Python file ends with a traceback and exit 1 (a `TypeError`, a `UnicodeEncodeError` for a name with a lone surrogate under a strict encoding, a `RecursionError`, an `IndexError` of the parser of Python 3.9.25 on `-h=`), the Rust module writes one message and exit 1, or for `-h=` the usage fault `ignored explicit argument ''` with exit 2. The Python file refuses JSON nested past 993 levels under Python 3.9.25 at these calls, its interpreter's recursion limit, and the Rust module reads up to `MAX_DEPTH` of `crates/kestrike-tools/src/json.rs`, 1,000 levels, so between the two the Rust module admits what the Python file refuses. A quoted text writes a code point that Unicode 13.0 leaves unassigned as it is in the Rust module and as an escape in the Python file, in an unknown word and in a text attached to `-h` or `--help`. `the_entry_holds_every_recorded_row` in `crates/kestrike-tools/src/genmc/command_tests.rs` holds the Rust module to the rows of `crates/kestrike-tools/src/genmc/command_recorded.json`, recorded once from the Python file and marked with each stated difference, and the cases of `crates/kestrike-tools/src/genmc/identity_tests.rs` hold the `identity` arm to the rows of `crates/kestrike-tools/src/genmc/identity_recorded.json` and those of `crates/kestrike-tools/src/genmc/judgment_tests.rs` the `judge` arm to the rows of `crates/kestrike-tools/src/genmc/judgment_recorded.json`, each usage block and choice list of those rows read with the seven words; the cases of `crates/kestrike-tools/src/genmc/derive_tests.rs` hold the `derive` and `declared-sources` arms to the rows of `crates/kestrike-tools/src/genmc/derive_recorded.json`, recorded from the Python file's loaded functions and marked with each stated difference: the words of an interpreter's error and of an operating-system error, a path that is no UTF-8, which `declared_sources` returns and the Rust module refuses, a package file that leaves the checkout through a link, which the row of `crates/kestrike-tools/src/genmc/sources.rs` states, and the usage fault of `derive`, which the Python file's parser refuses as an unknown word; an editor of the Python file reads the Rust module. |
| `crates/kestrike-tools/src/genmc/correspondence.rs` | `scripts/judge-genmc.py` | A case's litmus tests against its expectation: `check_correspondence`. |
| `crates/kestrike-tools/src/genmc/evidence.rs` | `scripts/judge-genmc.py` | The lane's recorded build and command: `check_config` with `SHAPING_TABLES`, `SHAPING_BUILD_KEYS`, `SHAPING_ENV_PREFIXES` and `ADMITTED_TARGET`, and `check_command`, under the same names in both. The Rust `check_command` holds the rule for a run on the lane's host: it returns the roots the script's function returns, the graph's directory and the checkout the manifest lies in, and refuses an absolute declared package whose manifest lies outside the checkout with `Error::Value`, as the script's `relative_to` raises `ValueError`; both read the manifest and the resolved checkout root as text, so a manifest spelled through a link into the checkout lies outside it and one that leaves it by a `..` step behind the root's components lies under it. Under `Site::Away`, the Python file's `host` false, the graph argument's last component equals the file name of the case's resolved graph path and the manifest argument's last components equal the manifest's components under the checkout, each compared as text with empty and `.` components dropped as `Path` of the Python file drops them, and neither argument is resolved. `Runner::genmc` of `crates/kestrike-tools/src/tools/weaken_orderings/runner.rs` holds the comparison of the roots that the script's `judge` makes, for every case of one lane call's evidence directory, whichever of its calls judges the case: it refuses a case whose roots differ from those of the directory's first case with roots with the sentence of `Outcome::moved` in `crates/kestrike-tools/src/orderings/verdicts.rs`, the script's refusal of `judge`, and goes on to judge the cases with the first roots, where the script ends the whole judgment at that case. The order of the judgment's reads is held with the script: `genmc_result` of `crates/kestrike-tools/src/orderings/verdicts.rs` gives the roots' refusal directly behind the command check and ahead of its reads of the case's check log, output and intrinsics, as `judge` refuses a second pair of roots before it reads the case's exit, output or intrinsics. `Runner::genmc` reads the exit of each case a lane call ran and hashes its output for the report when the lane call ends, ahead of every call of `genmc_result`, where the script reads neither for a case it refuses. |
| `crates/kestrike-tools/src/genmc/identity.rs` | `scripts/judge-genmc.py` | The toolchain identity check and the evidence of the command `identity`: `tree`, `rustc_identity`, `loaded_llvm`, `check_identity`, `check_installed` and `pin_lines`, under the same names in both, and `identity` in both: the declaration read, then `<toolchain>/identity.json`, the record checked on the lane's host, the evidence directory made with its parents, the record written with sorted keys at an indent of two and a final line feed, non-finite numbers as `NaN` and `Infinity`, then the pin lines, then the line that names the written record. The Rust module reads `<toolchain>/identity.json` once and takes the provisioned record from that read, where the Python file reads it twice. `tree` orders the files by the components of their paths below the root in both. The Rust module starts `rustc -vV` and `ldd` through `spawned` of `crates/kestrike-tools/src/process.rs` with the environment its caller hands in, which finds `ldd` along that environment's `PATH`. The Rust search passes over a candidate whose start fails with `EACCES`, `ENOENT`, `ENOTDIR`, `ESTALE`, `ENODEV` or `ETIMEDOUT` and stops at one that fails with any other error (`ENOEXEC` among them), where the Python file's `subprocess` tries every entry; it refuses an entry of `PATH_MAX` bytes or more ahead of the last, tries `./ldd` for an empty entry where the Python file tries `ldd` (a `#!` stand-in then receives another `$0`), and with no `PATH` searches the C library's default list, which equals the Python file's `/bin:/usr/bin` under glibc and is `/usr/local/bin:/bin:/usr/bin` under musl. The Rust module keeps the descriptors it inherits open in the child and leaves the signal dispositions as the standard library's start leaves them, where the Python file closes descriptors above 2 and resets SIGPIPE and SIGXFSZ; the Rust module refuses a start under an ignored SIGCHLD or one that carries `SA_NOCLDWAIT`, where the Python file starts both children. It decodes the children's output and writes `pins.txt` as UTF-8 whatever the locale, where the Python file uses the locale's encoding, and a stream outside UTF-8 ends the Rust module with exit 1 ahead of the child's exit status, as the Python file's decode ends it with a traceback. It reads the recorded paths, `--toolchain` and `--evidence` as UTF-8 with the bytes outside UTF-8 as U+DC80 to U+DCFF, which equals the Python file's filesystem encoding under a UTF-8 locale and the coerced C and POSIX locales; under another encoding the Rust module can refuse a toolchain the Python file admits, or admit one it refuses. It reads an integer of at most 4,300 digits (`MAX_INTEGER_DIGITS` of `crates/kestrike-tools/src/json.rs`) in the declaration and the record, the interpreter's default, where the Python file takes the interpreter's active limit, which `PYTHONINTMAXSTRDIGITS` or `-X int_max_str_digits` can set; the rows run under `-I` at the default. A quoted value writes a code point that Unicode 13.0 leaves unassigned as it is in the Rust module and as an escape in the Python file, in every quoted value the module writes: a non-text pin of `pins.txt` and each refusal that quotes a value. The Rust module encodes the pin lines ahead of the `pins.txt` write, so a lone surrogate there ends with exit 1 whatever stands at `pins.txt`, where the Python file's writer refuses a link or a directory there first with exit 2. The write reads the umask from `/proc/thread-self/status`, as the row of `crates/kestrike-tools/src/hit_gate/write.rs` states. `tree` refuses directories nested past `WALK_DEPTH` (900) of `crates/kestrike-tools/src/genmc/sources.rs` with exit 1, where the Python file descends to its interpreter's recursion limit, and the Rust module reads JSON to `json::MAX_DEPTH` (1,000 levels) where the Python file refuses a declaration nested past 992 levels at the `identity` call, one level fewer than the 993 of the calls of `options`, `cases` and `config`; the words behind the colon of `rustc -vV failed for <compiler>: ` and `ldd cannot list what <binary> loads: ` differ between the two. `check_identity` takes the host as a value, `Host::Lane` or `Host::Away` in the Rust module and `host=True` or `host=False` in the Python file; away from the lane's host both check the record against the declaration and the committed patches and recipe alone. The cases of `crates/kestrike-tools/src/genmc/identity_tests.rs` hold the Rust module to the rows of `crates/kestrike-tools/src/genmc/identity_recorded.json`, recorded from the Python file and marked with each stated difference. |
| `crates/kestrike-tools/src/genmc/identity.rs` | `scripts/judge-rc11.py` | The shape of a recorded file in the toolchain record: `recorded_gap` in both, with its sentences `names no <field> for <member>` and `holds no SHA-256 <digest> for <member>`. The writes of `identity.json` and `pins.txt` go through `write_receipt` of `crates/kestrike-tools/src/hit_gate/write.rs` in the Rust module and through `write_output` of the Python file, which loads `write_receipt` of `scripts/hit-gate.py`; the writer's refusal names the path as `'<path>'` in the Rust module and as `PosixPath('<path>')` in the Python file. |
| `crates/kestrike-tools/src/genmc/identity.rs` | `verification/genmc/provision.sh` | The toolchain record that the recipe's inline program writes and the Rust module checks: the digest of the `genmc-std` tree, `tree` in both; the libLLVM that `ldd` reports for the `genmc` binary, `loaded_llvm` in both, the first line whose name starts with `libLLVM`, resolved, where the Rust module passes over such a line with no target as `scripts/judge-genmc.py` does and the recipe takes it; and the fields `release`, `commit-hash` and `LLVM version` of `rustc -vV`, which the recipe records and `rustc_identity` reads. |
| `crates/kestrike-tools/src/genmc/judgment.rs` | `scripts/judge-genmc.py` | The judgment of a lane run on the lane's host and the command `judge`, and the judgment away from the lane's host that `derived` composes for the arm `derive`: `declared_sources`, `inputs`, `receipt` and `derive` under the same names in both, the Python file's `judge` as `judgment` and its `run_judge` as `judge`; away from the lane's host the identity is checked on the record alone and each command by names. The order of the judgment's checks: the transcription, the correspondence, the identity against the record provisioned at `<toolchain>/identity.json`, `pins.txt` decoded with replacement against `pin_lines`, `check_config`, the profile's cases, the outputs `genmc-*.txt` outside the profile, then for each case its four files, the command check, one pair of roots across the cases, the exit as an integer, the output decoded with replacement, the intrinsics as a sorted set and the case's judgment. The end of a judgment as the report's `code`, `verdict`, `credited`, `reason`, `profile` and `cases`: a refusal's own code, reason and completion, `correspondence drift` for a drift, `the judgment cannot read an input: ` for an operating-system error and `malformed evidence: ` for every other error; the receipt's members as the Python file composes them, `ci` from `GITHUB_RUN_ID`, `GITHUB_RUN_ATTEMPT` and `GITHUB_JOB` of the environment the entry is given; `report.json` and then `receipt.json` with sorted keys at an indent of two and a final line feed, the receipt's `report.json` digest that of the report's bytes; a refusal of `inputs` or of the receipt, an operating-system error and a missing key there as one line and exit 2 with no file written. The declaration, the litmus tests, the recipe, the patches and the declared sources are read by their checks and again by `inputs` in both, so bytes that change between the two reads reach the receipt beside the judgment. Both credit a profile with no cases, pass over an environment line with no `=` and keep a repeated name's last value, judge a FIFO, socket or device by its bytes and leave it out of the receipt's inputs, and let a declared source whose path under the top equals an evidence name replace that name's digest. Stated differences: the Rust module lists the evidence directory once and reads each regular file once, whatever names lead to it, and a FIFO, socket or device once at each name, judges those bytes and hashes those of each regular file, where the Python file reads `pins.txt` three times and each output twice; it refuses, as a tool failure with a report, an entry it reads or hashes that is a symbolic link out of the evidence directory or whose path resolves out of it at its first lookup, a nested case name's files among them (`<name> is a symbolic link out of the evidence directory`), and a `genmc-*` entry whose name is no UTF-8 (`the evidence holds an entry whose name is no UTF-8`), the listed entries ahead of every other check, and leaves such an entry out of the receipt's inputs, and a `pins.txt` that links out of the directory out of `tool.provenance`, where the Python file reads through the link and hashes the name; a listed link to an outside entry that is no regular file is refused only where a rule reads it, and a link to a directory outside is no refusal in either; it decodes the evidence's files as UTF-8 whatever the locale, where the Python file reads `.env`, `.argv`, `.exit` and `.intrinsics` in the locale's encoding; where `--toolchain` names the evidence directory it takes the record it read there as the provisioned one where that record is a regular file, and reads a FIFO, socket or device there at each of the two places, as the Python file reads it; a listing of the evidence directory that fails other than by a refused permission ends with one line and exit 2 ahead of the judgment, where the Python file reports it and ends with exit 2 at the receipt's inputs; an evidence path that names a directory whose canonical path does not resolve ends with the error of that resolution, one line and exit 2 ahead of the judgment with no file written, where the Python file judges the entries by their names; it hashes the report from the bytes it wrote once the written file opens, where the Python file reads the file; it finds Git by the crate's search of `PATH`, which stops at a candidate whose start fails with an error other than those after which it tries the next and refuses a `PATH` entry of `PATH_MAX` bytes or more, and then ends with exit 2 and no file written, where the Python file's `subprocess` tries every entry; a link loop met while a path is resolved ends with one line and exit 1, and a sum of executions past 4,300 digits with one line and exit 1, beside the written report under `judge` and with no file under `derive`, where the Python file ends both with a traceback; a `pins.txt` or an `identity.json` that is a link to itself reads as absent, and the words behind `the judgment cannot read an input: ` or `unreadable <path>: ` say `No such file or directory` where the Python file's say `Too many levels of symbolic links`, both with exit 2; it writes one line and exit 1 where the Python file ends with a traceback; and the words behind `malformed evidence: `, `<case> records no exit code: `, `unreadable <path>: `, `the recorded cargo configuration is unreadable: ` and `the judgment cannot read an input: `, and of an operating-system error, differ; a reason that quotes a path or an argument holding bytes that are no UTF-8 carries U+FFFD or a `\udcXX` text where the Python file's JSON writes one `\udcXX` escape. A `report.json` that is a link, a directory or another entry that is no regular file ends, in both, with the writer's refusal, exit 2, no new report and no new receipt; a `receipt.json` of that kind ends with the writer's refusal and exit 2 beside the newly written report. The command `judge` is served on Linux alone. The cases of `crates/kestrike-tools/src/genmc/judgment_tests.rs` hold the Rust module to the rows of `crates/kestrike-tools/src/genmc/judgment_recorded.json`, recorded from the Python file and marked with each stated difference. |
| `crates/kestrike-tools/src/genmc/judgment.rs` | `scripts/judge-rc11.py` | The verdict words of the exit codes, `VERDICTS` in the Python file and `verdict` in the Rust module, and the revision a receipt names, `git_revision` in the Python file and `revision` in the Rust module: the output of `git -C <top> rev-parse --verify --quiet HEAD^{commit}` with white space stripped where Git exits 0 and prints 40 or 64 lowercase hexadecimal digits, and `null` otherwise, asked where `--revision` is absent, empty or the `--` that `--revision=--` gives. The Rust module starts Git through `output` of `crates/kestrike-tools/src/git.rs`, the first `git` on the `PATH` of the environment it is given, which sets `GIT_NO_REPLACE_OBJECTS=1` and gives Git the null device as its standard input, and refuses a start under an ignored SIGCHLD; the Rust module decodes Git's two streams as UTF-8 whatever the locale and the Python file decodes them in the locale's encoding, UTF-8 under the rows' locale, and for a stream that is no UTF-8 there the Rust module ends with one line and exit 1 where the Python file ends with a traceback and exit 1; a Git that cannot start is one line and exit 2 in both, with the words of the operating-system error. `git_revision` of the module `scan_barriers` holds the same rule for the barrier scan's revision; the Rust module keeps its own `revision`, since it ends a Git that cannot start with exit 2 and the words of the operating-system error and a stream that is no UTF-8 with exit 1, where `git_revision` gives one refusal of text for both. The writes of `report.json` and `receipt.json` go through `write_receipt` of `crates/kestrike-tools/src/hit_gate/write.rs` in the Rust module and through `write_output` of the Python file; the writer's refusal names the path as `'<path>'` in the Rust module and as `PosixPath('<path>')` in the Python file. |
| `crates/kestrike-tools/src/genmc/profile.rs` | `scripts/judge-genmc.py` | The cases a run of a profile judges: `profile_cases` in both, the members of `profiles.pr` and of `profiles[profile]`, each once, in the order of the sort, an unhashable member of `profiles.pr` refused before `profiles[profile]` is read, and the refusal `profile <repr> is not declared` where `profiles` does not hold the profile, `None` for no profile and `[]` for `--profile=--`, as the parser of Python 3.9.25 reads it; membership is Python's `in` for each JSON type, through `contains` of `crates/kestrike-tools/src/genmc/input.rs`. The refusal's quoted profile writes a code point that Unicode 13.0 leaves unassigned as it is in the Rust module and as an escape in the Python file. The sort's input is the members in first occurrence in the Rust module and the iteration order of a set in the Python file, so members that hold a NaN can stand in another order in the two. The `cases` rows of `crates/kestrike-tools/src/genmc/command_recorded.json`, recorded once from the Python file, hold the Rust module; an editor of the Python file reads the Rust module. |
| `crates/kestrike-tools/src/genmc/refusal.rs` | `scripts/judge-genmc.py` | The drift refusal: `DRIFT` in both, `Refusal::drift` in the Rust module and `Drift` in the Python file. |
| `crates/kestrike-tools/src/genmc/refusal.rs` | `scripts/judge-rc11.py` | The judge's refusal and its completions, `Refusal`; the interrupted exits, `INTERRUPTED`; `read_json`; and `single`, under the same names in both. |
| `crates/kestrike-tools/src/genmc/sources.rs` | `scripts/judge-genmc.py` | The sources of a GenMC case build and the forms a transcription check compares: `INCLUDED`, `code`, `normalized`, `bodies` and `package_sources`, under the same names in both, and the text that stands for each lexeme kind, `lexeme_text` in the Rust module and `LEXEME_TEXT` in the Python file. The Python file's `read_source` reads a declared file with the file's own line ends, as `read_decoded` does in the Rust module, and itself reads each `\r\n` as `\n` and refuses a carriage return that no line feed follows; the Rust module's transcription check does both on the text `read_decoded` gives, as its row states. `package_sources` lists the same files in both for a package whose files stand under the checkout; the Rust module alone takes the checkout root and refuses a file of the package that leaves it through a link, which the Python file reads. `normalized` and `bodies` read a word character through `WORD` and `is_word` of `crates/kestrike-tools/src/python.rs`, the crate's word class limited to the code points Unicode 13.0 had assigned, so on a text that both lexers read alike the two files agree on the spaces beside a letter, a number or a digit assigned later and on a header beside one, under an interpreter whose tables are Unicode 13.0's (Python 3.9); the check of the ordering catalog in `crates/kestrike-tools/src/orderings/check.rs` reads both functions too. The lexer of `crates/kestrike-tools/src/rust_text.rs`, which `code` reads, keeps the crate's word class: where a letter or a number assigned after Unicode 13.0 stands directly ahead of a literal's prefix or a quote, the two lexers can read the literal apart, and the forms then differ. |
| `crates/kestrike-tools/src/genmc/transcription.rs` | `scripts/judge-genmc.py` | The transcription check: `ORDERING`, `STRENGTH`, `arguments`, `strengths`, `locate`, `transcription_drift` and `check_transcription`, under the same names in both, and the method rule of each binding kind, `kind_rule` in the Rust module and `KINDS` in the Python file; and the membership of a production file among the transcribed files, `contains` of `crates/kestrike-tools/src/genmc/input.rs`, which the Rust module calls, and `site["file"] not in declared["transcribed"]` of `transcription_drift` in the Python file. Where the Rust module comes to read the file of a strength or of a binding's side, it alone refuses a path, the package joined to a kernel file or a production file as declared, that is absolute, holds a `..` component or leaves the checkout through a link; the Python file attempts the read. Both refuse a file of a strength or of a binding's side that each of them opens and decodes as UTF-8 and whose text holds a carriage return that no line feed follows, with the same sentence: the file, the line of that carriage return counted by line feeds, and `a carriage return with no line feed behind it`. The word class of `ORDERING`, `STRENGTH` and the constant pattern of `strengths` in the Rust module, the left edge of a callee in its `calls`, the edges of a header in `bodies` and the punctuation rule of `normalized` in `crates/kestrike-tools/src/genmc/sources.rs` are read through `WORD` of `crates/kestrike-tools/src/python.rs`, the crate's word class limited to the code points Unicode 13.0 had assigned, and the digits of `ERROR_EVENT`, `GRAPH_EVENT`, `GRAPH_ERROR`, `TEXT_EVENT` and the execution count in `crates/kestrike-tools/src/genmc/case.rs` through the crate's one table of the decimal digits assigned after Unicode 13.0, which they leave out, so the agreement on them is with the Python file under an interpreter whose tables are Unicode 13.0's (Python 3.9); under an interpreter with later tables the Python file's `\d`, `\w` and `int` read more code points. A drift line writes a value by `python::repr`, which leaves a code point that Unicode 13.0 leaves unassigned as it is, where the Python file under Python 3.9 writes its escape: the two agree on whether such a binding drifts and not on that line's text. |
| `crates/kestrike-tools/src/guest_binder/console.rs` | `scripts/verify-receipts.py` | The reading of a logged guest console: `PREFIX`, `PASSING`, `REPORT_BOUND`, `CONSOLE_BYTES`, `LINE_CHARS` and `EXIT_CODE`, and `kind`, `console_lines`, `console_entries`, `exit_code`, `summary_line`, `passing_summary`, `console_reports`, `console_ready`, `console_exit`, `console_summary` and `overflowed`, under the same names in both, which `console_gaps` of the Python file calls; the Python file names `EXIT_CODE` `GUEST_EXIT_CODE`. Every count of characters is a count of code points, and a word is split at the white space of Python's `str.split()`. The Rust module states the rules of a console line once, in `summary_line`, `kind` and `exit_code` and in `line_report`, `ready_facts` and `exit_value`, which hold the report behind a line's first `PREFIX`, the handshake's facts and the value of a well-formed exit code that the supervision's loop and `console_entries`, `console_ready` and `console_exit` read. Over a whole console the Rust module holds the first four summary lines in `console_summary`, the one exit report with a well-formed code in `console_exit` and the overflow past `REPORT_BOUND` reports in `overflowed`. Whether a handshake came before is the `ready` argument of `kind`, which a caller of one line holds, and which `console_entries` holds over a whole console, a handshake of empty facts included. Under other names: the kinds `"ready"`, `"exit"` and `"report"` are `Kind`, whose `as_str` gives the same words; `console_entries` returns a list where the Python file yields from a generator; `EXIT_CODE` is matched as a whole through `classes::compiled`, where the Python file calls `fullmatch`. The cases of `crates/kestrike-tools/src/guest_binder/recorded_tests.rs` hold the functions to the rows of `crates/kestrike-tools/src/guest_binder/console_recorded.json`, recorded from the console readers of scripts/guest-binder.py, and `the_verifiers_guest_tables_hold_the_librarys_reports_outcome_and_console_bounds` of `crates/kestrike-tools/tests/guest_binder/texts.rs` holds the constants to the Python file's text. Stated differences: none. |
| `crates/kestrike-tools/src/guest_binder/witnesses.rs` | `scripts/verify-receipts.py` | The namespace witnesses: `namespace_gaps` in both, which `console_gaps` and `guest_gaps` of the Python file call, with the two sentences of `namespace_gaps` and its lists written as Python writes a list. The Rust `namespace_gaps` takes the ids as an argument, where the Python file reads `NAMESPACE_REPORTS`, which it builds at its load from the `qemu` entry of `scripts/test-inventory.json`. Stated difference: a list of the first sentence writes a code point that Unicode 13.0 leaves unassigned as that code point, where the Python file under Python 3.9 writes its escape. |
| `crates/kestrike-tools/src/guest_binder/witnesses.rs` | `scripts/verify-receipts.py` | The seven witnesses of a passing guest run, `REPORTS` in the Rust module and `GUEST_REPORTS` in the Python file (line 530), and their order rule, `ordered` in the Rust module and the lines of `guest_gaps` in the Python file that compare the witnesses' first positions (lines 3596 to 3598). |
| `crates/kestrike-tools/src/hit_gate/constants.rs`, `crates/kestrike-tools/src/hit_gate/read.rs` and `crates/kestrike-tools/src/hit_gate/refusal.rs` | `scripts/hit-gate.py` | What the scripts that load the Python file read first, under the same names in both: `read_file` and `read_open`, and the constant `READ_LIMIT`. Under other names: the exception `Refusal` is `Refusal` with its kind `Kind::Refused`; the path written as `{path!r}` in `read_file`'s refusals is the `Form` its caller passes, `Form::Text` for a string and `Form::Path` for a path object. The Python file's `read_open` ignores a failed close of the descriptor, where the Rust module returns a fault. The Rust module's `read_file` passes `O_NOCTTY` to its open beside `O_NONBLOCK`, where the Python file's passes `O_NONBLOCK` without it (line 23), so the Rust module's open of a terminal device leaves the process's controlling terminal as it was. A refusal of `read_file` for a failed open ends in the system's text alone, where the Python file writes the whole `OSError`, `[Errno N] <text>: '<path>'` (line 25), and for a path that holds a NUL byte in the standard library's text, where the Python file writes the `ValueError`'s; a path that holds a code point Unicode 13.0 leaves unassigned is written as it is in a refusal, where the Python file under Python 3.9.25 writes its escape. |
| `crates/kestrike-tools/src/hit_gate/tree.rs` | `scripts/hit-gate.py` | The walk of an evidence tree, under the same names in both: `plain_tree` with `TREE_ENTRIES` and `TREE_DEPTH`, with its eight sentences and the order in which it gives them: the root's status read without following a link, a stack of directories whose last is listed first, a listing that takes at most one entry past the budget left and ends before an entry is examined, the count ahead of the entry's status, each status read by path without following a link, the depth before a directory is pushed, then the kind and the size against `READ_LIMIT`. An entry is named by its path below the root, joined by `/` and written by `repr`. Under other names: the Rust module's private `walk` takes the two bounds and the listing that `plain_tree` passes. The Rust module writes the system's text of the error behind the colon of the three sentences that end in one, where the Python file writes the whole `OSError`, `[Errno N] <text>: '<path>'` (lines 77, 85 and 94 of the Python file); it returns a fault of its own sentence, `<what> names a path that holds a NUL byte`, for a root that holds a NUL byte, where the Python file raises `ValueError` (line 74); and it writes a code point that Unicode 13.0 leaves unassigned as it is in an entry's name, where the Python file under Python 3.9.25, whose tables are of Unicode 13.0, writes its escape (lines 94, 97, 100 and 102). Entry names decode alike where the Python file's file system encoding is UTF-8 with `surrogateescape`; the code point difference above applies after decoding. |
| `crates/kestrike-tools/src/hit_gate/write.rs` | `scripts/hit-gate.py` | The write of a receipt behind `--output`: `write_receipt` in both, for a path given as a text, which is the one form held; each sentence opens with `--output` and the path's `repr`, and the argument and the folded parent that the second refusal prints decode alike in both where the Python file's file system encoding is UTF-8 with `surrogateescape`, the difference of unassigned code points below applying after the decoding. In the Python file's order: the refusal of a path with a `..` component, ahead of every read and create (line 114); the refusal of a parent that is a symbolic link, a dangling one included, by `lstat` of the folded parent, where an absent parent, a parent below a file, a loop and a NUL byte are no link (line 116); the refusal of an entry at the folded path that `lstat` finds and that is no regular file, where an absent entry passes (lines 117 to 121); then a sibling in the folded parent named `.`, the last component, `.` and eight letters of `a` to `z`, `0` to `9` and `_`, created exclusively at mode 0600 for reading and writing without following a link and drawn again while the name is taken (line 122); mode 0666 less the umask on the open sibling (lines 124 to 126); the text written, synced and closed ahead of the rename over the folded path (lines 127 to 131); and the sibling's removal attempted on any failure after its create (lines 132 to 134). Each step of both acts on the path by name, and the Rust module's caller trusts the path's directory, each directory above it and, for a relative path, the working directory. The Rust module's private `staged` holds the steps from the sibling's create on and takes the check of the soft file size limit, the sync and the rename as parameters; a text over that limit fails the write before its first byte with `EFBIG` and the sibling removed, the Python file's own outcome (its write fails with `File too large`). Stated differences: the umask is read from `/proc/thread-self/status` and left as it is, where the Python file sets it to 0 and back, and a failed read is a fault (lines 124 and 125); a failed query of the soft file size limit is a fault of the write, a query the Python file does not make (line 127); the letters come from the kernel's random bytes, and a failed read of those bytes is a fault of the sibling's create, at most 10,000 names are drawn where Python 3.9.25 draws up to `tempfile.TMP_MAX`, and the sibling's path is not made absolute (line 122); at an interrupt the Python file removes the sibling and the Rust module leaves it (line 132); a failed removal joins the sentence, where the Python file raises the removal's error in place of the first (line 133); each failure that is no refusal is a `Refusal` of kind `Kind::Fault` with the Rust module's sentence `--output <repr> is not written: <step>: <error text>`, the system's text where the failed call returns an error code and the error's own text otherwise (the standard library's for a NUL byte, `it names no umask` for a thread status with no readable `Umask:` line, `no free name was found` for no free sibling name), where the Python file raises the interpreter's exception with `[Errno N]` and the sibling's drawn name, or `ValueError` for a NUL byte at line 118; after a failed write, the Python file's close of its stream writes the pending bytes again and can raise that later error in place of the first, where the Rust module writes once and reports the first write error when the close succeeds (lines 127 to 130); the text is written as its UTF-8 bytes, where the Python file encodes it in the locale's encoding (line 127); a failed mask read or mode closes the sibling's descriptor, which the Python file leaves open (lines 124 to 126); and a path that holds a code point Unicode 13.0 leaves unassigned writes it as it is in a sentence, where the Python file under Python 3.9.25 writes its escape. |
| `crates/kestrike-tools/src/hook/guard.rs` | `chaos/tests/test_ordering.py` | The rule of a possible AWS account number, twelve ASCII digits with no ASCII letter or digit beside them, or three groups of four joined by `-` with no ASCII letter, digit or `-` beside them: the byte tests of `account_number` in the Rust module and the regular expression of the local `account_number` of the case `test_no_string_of_a_receipt_holds_what_the_hook_reads_as_an_account_number` in the Python file; and the walk over each key, string and integer a record decodes to, with a Boolean, a float and null skipped: `record_values` in the Rust module and `decoded_values` in the Python file. |
| `crates/kestrike-tools/src/hook/reads.rs` and `crates/kestrike-tools/src/tools/pre_push_checks/worktree.rs` | `scripts/verify-receipts.py` | The option's spelling, `--base`, which `worktree.rs` passes to `admit` and the Python file's parser declares, and the eight bytes of that spelling between double quotes, `"--base"`, whose presence in the pushed tip's Python file `reads.rs` reads to decide whether the tool names a base. An edit of the Python file that renames the option or writes it with other quotes ends the base in the tool, so the editor of one file reads the other. `admit_names_the_tips_merge_base_with_origin_main_at_a_tip_whose_script_takes_a_base` in `crates/kestrike-tools/tests/pre_push_checks/admit_base.rs` holds the tool's side for the option it passes and the merge base it names, and `admit_names_no_base_without_origin_main_a_shared_history_or_a_script_that_takes_one` in the same file holds the quotes and the read at the pushed tip; both run on a stand-in script, and `the_checkouts_admission_script_holds_the_quoted_option_the_tool_reads` in the same file holds the checkout's own Python file to the eight bytes. |
| `crates/kestrike-tools/src/hook/table.rs` | `scripts/select-tests.py` | The files the selection judge loads, a change to which runs the suite tool's cases: `INVENTORY`, `REGISTRY` and `CATALOG` in the Python file, and the three paths of `SUITE_READS` of the Rust module, `scripts/test-inventory.json`, `scripts/test-registry.json` and `verification/obligations.json`, which the case `the_suite_inputs_are_the_selector_s_three_files` of `crates/kestrike-tools/src/hook_tests.rs` holds to the selector library's `INVENTORY`, `REGISTRY` and `CATALOG`. No case reads the Python file's three assignments: the case `the_cut_selector_library_is_its_pinned_blob` of `crates/kestrike-tools/tests/test_run/attempts.rs` fails where the Python file changes, and an editor then compares the pair by hand. |
| `crates/kestrike-tools/src/install_digest.rs` | `scripts/judge-verus.py` | The digest of an install tree, `install_digest` in both (lines 145 to 161 of the Python file), which `scripts/judge-kani.py` loads from the Python file: the manifest's line for each entry under the root that is no directory, `link <target> <path>` for a link of any kind and `x <sha256> <path>` or `- <sha256> <path>` for another entry by the bits of 0o111, `<path>` relative to the root and each line ended by a line feed; the lines' order, the paths compared component by component, each component by code point with a byte outside UTF-8 read as its surrogate; the count of the entries that are no link; nothing behind a link below the root while the tree, its root's resolution and the working directory stay unchanged for the whole call (`O_NOFOLLOW` guards the last component of each open, and the walk stops at an entry its `lstat` named a link), the root followed where it is a link and the empty root read as `.`, a directory that may not be listed and an empty one adding no line, and a root that is no directory giving the digest of the empty text and the count 0. Both keep the manifest's bytes, in which a space or a line feed of a name or a link target falls on a field or line boundary, so two trees can share a digest; a link target can spell another tree's manifest lines. Names and link targets agree where the Python file's file-system encoding is UTF-8 with `surrogateescape`, as the recording's head names it; under another encoding the Python file writes other manifest bytes for a name outside ASCII and can digest a name the Rust module refuses. The Rust module lists through `walk` of `crates/kestrike-tools/src/genmc/sources.rs`, opens each file with `O_NOFOLLOW`, so a link at the entry itself is not followed, opens it again without `O_NONBLOCK` where a write lease makes the first open fail with `EWOULDBLOCK` and `lstat` still names a regular file, and then waits until the holder releases or downgrades the lease or the kernel breaks it, which `fs.lease-break-time` bounds where it is positive (at 0 or below the kernel sets no deadline, and the wait lasts until the holder acts), as the Python file's open waits (the first open already makes the kernel notify the lease holder, and a FIFO renamed over the entry between that `lstat` and the second open makes the open wait for a writer), takes its mode and bytes from the open that succeeds, closes that descriptor and ends the entry with a failed close's error, as the Python file's read does, and hashes on at most eight threads, the Python file's count. `each_recorded_tree_digests_as_the_script_digests_it` of `crates/kestrike-tools/src/install_digest_tests.rs` holds the pair on the rows of `crates/kestrike-tools/src/install_digest_recorded.json`, `two_trees_whose_manifest_lines_read_alike_share_a_digest` holds the shared digest, and `the_document_names_the_blobs_of_the_scripts_it_was_recorded_from` fails once the blob of `scripts/judge-rc11.py` differs from the one the document names; the Python file is cut behind the recording, so the case compares it with no blob, and an editor of its `install_digest` reads the Rust module. Stated differences: the words of an operating-system error, where the error's errno and entry agree; a name or a link target outside UTF-8 is `DigestError::NameNotUtf8`, where the Python file raises `UnicodeEncodeError` behind the hashing; a FIFO, a socket or a device is refused with `ENXIO` before any open, where the Python file fails with `EACCES` at the open of each such entry the caller may not read and, for one it may open, waits for a FIFO's writer, fails at a socket's open with `ENXIO` and hashes the bytes a device gives; the Rust module looks up no link's target, where the Python file's listing does, so a link whose target holds a component too long to look up gives its line, where the Python file raises `OSError` with errno 36, and a link into a directory that may not be searched leaves every sibling's line, where the Python file stops listing that link's directory; where more than one lookup of an entry fails, the Rust module names the first in sorted order and the Python file the first in its listing's order, and a link target that cannot be read is refused ahead of the hashing, where the Python file reads the targets behind it; a root spelled with a trailing `/.` over a directory that may not be searched is looked up as spelled and refused there with `EACCES`, where the Python file's `Path` drops the `/.` and refuses the first entry's lookup where the directory lists one, and gives the digest of the empty text with the count 0 where it lists none; a listing below the root that fails otherwise than by a refused permission is `DigestError::Walk`, which keeps the errno and names the root it walked, where the Python file names the directory; and directories nested more than 900 deep (`WALK_DEPTH`) are `DigestError::Walk`, which names the root it walked. |
| `crates/kestrike-tools/src/judge_tlc/command.rs` | `scripts/verify-receipts.py` | The three words of the tool `judge-tlc` the verifier starts for the job `tlc`, through `judge_tlc(*words)` and `scan_tool_document`, which starts `<binary> <top> bounded-start --seconds 60 --bytes 67108864 -- judge-tlc <words>` from the verifier's own fresh build and credits exit 0 with an empty standard error and one JSON document alone: `derive --profile <module> --evidence=<directory> --revision=<revision>` in `derive_checker_receipt`, whose one line is a JSON object with the members `report` and `receipt` (the tool writes it with sorted keys and one line feed, exit 0 whatever the report's code, the judgment away from the lane's host); `profile-cases --profile <module>` in `credited_modules`, one JSON array of the case names in name order; and `model-files` in `checker_inputs`, one JSON array of paths relative to the top in the order of `model_files`. Every other end of a start is the verifier's `Crash` with the last line of standard error. |
| `crates/kestrike-tools/src/judge_tlc/run.rs` | `scripts/rust-lane.sh` | The runner command the `tlc` lane writes into `tlc.argv`, one word a line: `bash scripts/tool.sh tla-check --jar <jar> --workers <workers> --tier <profile> --output <output>`, the jar and the output recorded resolved, which `command_rules` rebuilds from the identity record and the registry's `workers` and compares the fixed words literally, the interpreter by its `bash` basename, and the jar and output under the host or off-host path rules; and the files `tlc.exit`, `tlc.txt` and `results.json` the lane leaves beside it. |
| `crates/kestrike-tools/src/kani/surface.rs` | `scripts/judge-kani.py` | The listing of what a build of `kestrike` compiles: `MANIFESTS`, `COMPILED` and `compiled_sources` in both (lines 311 to 313 and 1336 to 1347 of the Python file). `compiled_sources` starts `git -C <top> ls-files -z -- <top>/crates/kestrike <top>/crates/spdk-sys`, followed by each extra root its caller hands in (`extra` in both, empty for the Kani judge and `WRITER` for the Quint judge), and returns the three manifests, then each listed name sorted component by component, with the leads `git ls-files cannot list the compiled packages: ` for a Git that cannot start or exits other than 0 and `git ls-files lists a compiled path that is not UTF-8: ` for a listing that is no UTF-8, each a tool failure. The Rust module returns each path below the top, where the Python file joins it to its `ROOT`; a relative top is joined to the working directory ahead of the start, so `-C` and the package paths name one tree. The rows of `crates/kestrike-tools/src/judge_quint/models_recorded.json` hold the listing through `model_files`, and the cases of `crates/kestrike-tools/src/kani/surface_tests.rs` hold the Git start's arguments, its order and its refusals on a stand-in Git. Stated differences: the start runs in the environment its caller hands in, through `git_spawned` of `crates/kestrike-tools/src/git.rs`, which adds `GIT_NO_REPLACE_OBJECTS=1`, where the Python file's child inherits the interpreter's environment; the listing runs under `GIT_SECONDS`, 60 seconds on the monotonic clock, past which the capture kills and reaps its child and the function refuses with the lead and `git ls-files did not end within 60 seconds`, where the Python file waits without a bound; a start is refused under the lead while SIGCHLD is ignored or carries `SA_NOCLDWAIT`, and a signal recorded in the process-wide `INTERRUPT` of `crates/kestrike-tools/src/process.rs` ends the listing under the lead with its child killed and reaped, where the Python file starts Git and waits; and the words behind each lead, where the Python file writes the exception's own text. |
| `crates/kestrike-tools/src/orderings/built.rs` | `scripts/judge-verus.py` | The reading of the dependency file rustc writes for the kernel crate's library: `listed` in the Rust module and `dep_paths` in the Python file. Both read the file as rules of a target and the paths behind it, each path relative to the directory the compiler started in. The Python file passes over a line that starts with `#`, and the Rust module over one that starts with `# `, which is how rustc writes such a line. They differ in what they keep. The Python file splits each line at its first `:` and keeps the parts behind it that white space divides and that end in `.rs`, so it reads a name with a space as its parts and passes over a line with no `:`. The Rust module takes the paths from the lines `<file>:`, which hold no `: `, one name a line, with `\ ` read as a space, which is how rustc writes a space of a name; it requires every other line to be an output, `: ` and those names joined by single spaces, refuses a file whose lines disagree, and refuses a file with no output named `libkestrike-<hex>.rlib`. `Record::read` of the Rust module keeps a path by the place it leads to under `crates/kestrike/src`, each link followed, and compares with the dependency file's own modification time that of each listed file it inspects and the own modification time of each link such a path passes; the Python file resolves each path and reads no time. |
| `crates/kestrike-tools/src/orderings/built.rs` | `scripts/rust-lane.sh` | Which dependency file of the kernel crate's library stands for a build outside `cfg(test)`. The two rules differ on purpose, and an editor of one reads the other before feeding one side's file to the other. `verus` of the lane script runs `"${STABLE_CARGO[@]}" check --locked -p kestrike --lib --message-format=json-render-diagnostics`, takes the artifact messages of the library whose profile is no test, requires one file name among theirs that ends in `.rmeta`, and copies the `.d` file beside that `.rmeta` as `cargo.d`: a file whose rules name the `.d` and a `.rmeta`. The lane script copies the file's bytes and reads no path of it; `scripts/judge-verus.py` reads them. The Rust module takes a file by its own rules, one whose output is named `libkestrike-<hex>.rlib`, which a build of the library writes into the same `deps` directory and a check does not, so `Record::read` refuses the lane's `cargo.d` as it refuses the `.d` file of a test build. `workspace` of the lane script holds the Rust module's rule and passes its file to that module: its `build` step runs `"${built[@]}" --message-format=json-render-diagnostics`, and the lane takes the artifact messages of the library whose profile is no test, requires one file name among theirs that ends in `.rlib`, copies the `.d` file beside that `.rlib` into its evidence with the file's time kept, and gives the copy's path to the suite's run as `WEAKEN_BUILD_RECORD`. The case of `crates/kestrike-tools/tests/weaken_orderings/check.rs` that runs the check on the checkout passes that path as `--record`, so `Record::read` reads a file with a rule for `libkestrike-<hex>.rlib` and compares the sources' times with the time rustc left. The variable's name stands in both files, and `the_workspace_suite_runs_through_the_peak_runner_and_holds_the_library_to_its_bound` of `crates/kestrike-tools/tests/rust_lane_build.rs` holds the lane's word to the case's constant. |
| `crates/kestrike-tools/src/orderings/sites.rs` | `scripts/judge-genmc.py` | The innermost bracket open at an offset of a scanned text: `opener` in both. |
| `crates/kestrike-tools/src/orderings/sources.rs` | `scripts/judge-genmc.py` | The lexically recognized `check!` message candidates and the line of the `check` token, counted by line feeds: `check_sites`, `check_name`, `check_heads`, `renamed`, `joins_a_name`, `marked`, `CHECK`, `LEXER_SPACE` and `LAST_ARGUMENT`, under the same names in both. A candidate is a cooked `c"..."` literal whose innermost open bracket is the `(`, `[` or `{` of a `check`, `!` and bracket, with only white space, comments and at most one comma between it and the bracket that closes the call as it opened. `check_heads` gives the line of each `check`, `!` and opening bracket. `renamed` gives the line of the first `check`, `as` and name other than `_`, with white space or comments between the three. Four refusals of a message rest on them, `check_site` in the Rust module, which `check_line` of `crates/kestrike-tools/src/genmc/case.rs` and the catalog check's count of a failure's messages read, and the body of `check_line` in the Python file, in this order: a text that starts, behind U+FEFF or not, with `#!` and not with `#![`, a text that gives `check` another name with `as`, a count of candidates other than one, and a line that holds a second head. The scan reads one white space, the Rust lexer's, which `LEXER_SPACE` lists (U+0009 to U+000D, U+0020, U+0085, U+200E, U+200F, U+2028 and U+2029), and no table of letters or of white space: `joins_a_name` holds for an ASCII letter, digit or `_` and for every character outside ASCII that `LEXER_SPACE` does not list. `marked` gives the text the scan reads, with a comment as spaces and a string or char literal as quote marks. The scan does not show that a call is expanded or active under `cfg`: a `check!` among another macro's tokens and a literal that ends a condition are candidates, a raw C string is none, and a call behind a path split across lines is located at the line of `check`. The two files can still differ on a text where the lexer of the row for `scripts/judge-rc11.py` differs between the `regex` crate's Unicode tables and the interpreter's: a letter that one table alone holds, such as U+11F04, decides differently in the two where a raw identifier ends and whether an `r` behind it opens a raw string. Both `check_line` paths keep the pattern scan against the shared table, and the catalog's check alone also reads tokens and refuses an uncovered kernel or a disagreement in message, line, multiplicity or unique attribution. |
| `crates/kestrike-tools/src/orderings/verdicts.rs` | `crates/kestrike-tools/tests/rust_lane_checkers/genmc.rs` | The Cargo status line of a GenMC case build that compiled the kernel package, `^\s*(?:Checking\|Compiling) genmc-kernels v`: `GENMC_REBUILT` in the Rust module and `REBUILT`, which `a_genmc_case_list_runs_only_its_cases_and_leaves_no_receipt` reads, in the case file. |
| `crates/kestrike-tools/src/peak_rss/` | `scripts/verify-receipts.py` | The verdict on a peak record's bytes: `check` of `crates/kestrike-tools/src/peak_rss/check.rs`, which the lane's `peak_bound` and `compiler_bound` start through the tool `peak-rss`, and `verdict` of the Python file, which `peak_gap` calls on the bytes a workspace receipt binds. The verdicts, in order, name invalid UTF-8, an incomplete tail, a malformed row (three fields parted by tabs, the last 1 to 19 ASCII digits), no whole-name match, or the largest matching peak (then greatest basename and end on ties), rounded up to MiB and compared with the bound, each with the line the two print alike on the recorded rows. The case `the_peak_bound_and_credit_give_one_verdict_on_each_peak_record` of `crates/kestrike-tools/tests/rust_lane_workspace/receipt.rs` holds the pair: on each record the lane's `peak_bound` and credit give one verdict under one line, and on a record whose bytes are no UTF-8 the two lines are equal up to `is not UTF-8 text: `, behind which stands the Rust library's text of the decoding error where the Python file writes the interpreter's. The case `the_verifier_holds_the_verdict_of_the_recorded_blob` of `crates/kestrike-tools/src/peak_rss/peak_rss_tests.rs` fails on an edit of the Python file's 34 lines of `verdict`, and `every_record_has_its_observed_code_and_line` holds the Rust module to the rows of `crates/kestrike-tools/src/peak_rss/verdict_recorded.json`, recorded from the script's last blob, whose `verdict` those 34 lines are but for three lines of the docstring. Stated differences: NAME is the subset of patterns `crates/kestrike-tools/src/peak_rss/pattern.rs` compiles, which holds every pattern the lane passes, and a pattern outside it gives a line on standard output and exit 2 after reading the record, where the Python file compiles any pattern of the interpreter's `re`; for a NAME with a doubled bar inside a class, as `[a\|\|b]`, the interpreter also prints its `FutureWarning: Possible set union` on standard error, which the library does not; the text of a cut row or a malformed line is written by `crate::python::repr` where the Python file uses the interpreter's `repr`, and the two can part on a code point that the Unicode version of the one leaves unassigned and the other's assigns. |
| `crates/kestrike-tools/src/plants/judge.rs` | `scripts/rust-lane.sh` | The call of the judge behind a plant run: `plants` of the lane script starts `bash scripts/tool.sh plant-runner judge --score=<evidence>/score.json --work=<work> --summary=<summary> --runner-exit=<code> --workers=<workers>` and one `--plant=<id>` for each plant named to the lane, each option joined to its value, and `TABLE` of the Rust module reads those six options. The lane takes `<work>` from the first line of the runner's standard error that starts with `work: `, the line `run` of `crates/kestrike-tools/src/tools/plant_runner/runner.rs` writes once the checks pass and ahead of every progress line, and passes an empty `--work` where no line starts so; the judge then refuses the score with `the run named no work directory, so no record of a proof rerun is read`. The lane reads the judge's exit and standard output: exit 0 credits the run, and any other exit fails the lane with `the plant score is not credited: ` and the judge's one line, or `the judge read no score it could judge; see score.json` where the judge printed nothing, as it does at exit 2. The runner writes the work directory's path into that line as text, so a path that holds a line feed or bytes outside UTF-8 reaches the judge altered, and the lane is red for a run in such a directory. `crates/kestrike-tools/tests/rust_lane_plants/` holds the lane's words of the call against a stand-in of the judge, and `crates/kestrike-tools/tests/plant_runner/judged.rs` holds the judge's reading of them; no test starts the lane with the tool's judge. |
| `crates/kestrike-tools/src/plants/roots.rs` | `scripts/rust-lane.sh` | The call of the tool behind the selection rule and the form of its answer: `named` of the lane script's `plants_due` starts `bash scripts/tool.sh plant-runner roots --cargo=<path> <tree> crates/kestrike` from the checkout's top with the null device as its standard input, where `<path>` is what `rustup which --toolchain "$STABLE" cargo` printed in `plants_due` or the empty word, reads the standard output as one JSON object where the tool exits 0, and takes every other exit as no answer for the tree; `target_roots` of the Rust module reads the option and those two arguments, answers for no tree where the path is empty, and prints that object, each test target's name with the list of its root, relative to the tree, and whether a walk starts there, which `place` of the lane script reads as the pair of `root` and `sound`. The crate's path stands in the lane script alone, as `library`. The cases of `crates/kestrike-tools/tests/plants_due.rs` start the lane over a stand-in launcher that starts the tool, so they hold the two sides together, and `crates/kestrike-tools/tests/plant_runner/roots.rs` holds the tool's line for each spelling of a manifest. |
| `crates/kestrike-tools/src/plants/suspects.rs` | `crates/campaign-supervisor/src/campaign/seeds.rs` | The form of a suspect's key, which `test_source_panic` reads for a panic as the text behind `panic: ` up to its first `:`, where the supervisor cuts a panic's claim at its first `: `: the class, `: ` and, for a panic, the text ahead of the first `: ` of its claim. `caught` of `crates/kestrike/src/sim/unwind.rs` writes the claim: `file:line:column` from the location its hook's `location` recorded, or `an unknown location` where no recorded panic matches. The supervisor keeps the longest character prefix of the class-and-identity key within its 256-byte `KEY_BOUND` budget. It charges six bytes for U+0000 through U+001F, two for a quote or backslash, and the UTF-8 width otherwise. A profile's keys past its 256th are `other` (`KEYS`; `OTHER` of `crates/kestrike-tools/src/plants/status.rs` reads the same word). The class words of a suspect: `violation` and `panic`, the two that can catch (`CATCH_CLASSES`; `test_source_panic` keeps a panic in a test source from catching), and `replay differs` (`REPLAY_DIFFERS`). The case `each_class_word_stands_as_the_literal_by_which_the_supervisor_makes_its_class` of `crates/kestrike-tools/src/plants/suspects_tests.rs` reads the supervisor's file as source text with the tools crate's token reader and holds each of the three words to the literal by which that file makes its class, at four arms. In the one `fn ending`, the arm `Some(Run::Panicked(_))` returns `Ending::Suspect("panic".into())`, which the case holds to `PANIC`, and the arm `Outcome::Violation` returns `Ending::Suspect("violation".into())`, the other word of `CATCH_CLASSES`, whose order is free. In the one `fn compared`, the arm `Some(replayed)` returns `Some((.., Some(replayed)))` and the arm `None` returns `Some((.., Some(Block { code: Some(code), ..Block::default() })))`, each headed by the string literal, cooked or raw, of `REPLAY_DIFFERS`; the case holds the tokens of each inner `Some(..)` to those, one trailing comma apart. The file holds the words `fn ending` and `fn compared` once each, a macro's input included: `fn ending` directly in a group at file scope whose item starts with `impl`, and `fn compared` at file scope. The case refuses a function whose first brace group behind its name, or a group around its name, holds the input of a macro, and a function with a square group that starts with `cfg` or `cfg_attr` on it or inside its body. An arm read without a leading `return` stands in a match that the case reads as ending its function: by its tokens the match is the function's last expression, or the whole result of an arm of such a match. The case refuses an arm, read with a leading `return` or without one, where a group on the path from the arm's match up to the function's body has a `\|`, an `async` or an `fn` ahead of it in its own statement, as the body of a closure, of an `async` block or of a nested `fn` has, or holds the input of a macro. That rule also refuses two forms whose `return` does leave the function: a statement with a binary `\|` ahead of a group on the arm's path, and a comma list whose earlier element holds a closure. The case refuses an arm that is absent from its function or stands twice in it, a result of another form and another word. It also counts the string literals of the three words in each function: `fn ending` holds each of the two catch words once and the word of `REPLAY_DIFFERS` at no place, and `fn compared` holds the word of `REPLAY_DIFFERS` twice and neither catch word, so the case refuses another place of either function that writes one of the three words as one string literal. The count compares a literal's source text, so the case refuses a cooked string literal of either function that holds an escape other than `\n`, `\r`, `\t`, `\0`, `\\`, `\'` and `\"`. The case reads string literals as the file writes them and the named arms of the two functions: it does not hold a class word built from pieces or from a byte string, an arm with a guard ahead of a read arm, or a disabled twin of a function under a raw identifier. Inside either function the digest below fails such an edit; a twin outside both items changes no digest. The case also holds each of the two functions to a digest that `DIGESTS` of the cases' file records: the SHA-256 of the function's item as the token reader's words, each behind its length in bytes, and of the place of each sign token that the next sign token follows with no byte between them. The item runs from the first token behind the last brace group or `;` ahead of the first brace group behind the function's name, which the case reads as the body, to that group's closing brace: the doc comments and attributes ahead of the `fn`, the signature and the body. Where a `>` or a `,` follows that group, as one follows a braced const argument, the case refuses the function and prints no digest, so that form reaches no record. Where no brace group or `;` stands ahead of the function in its group, the item starts at the group's first token and holds the group's inner attributes and inner doc comments. The case reads each CRLF as a line feed for the digest. An edit of white space or of a plain comment keeps a digest where it keeps the item's words and the pairs of sign tokens that stand together; every other edit of either item changes its digest, the text of a doc comment included. Where the case finds a function's declaration as this row states it and the item's digest differs from its record, the case fails with the function's name and the item's digest; it fails the same way where `DIGESTS` holds no record of a function or two of one, and it fails where `DIGESTS` holds a record of another function. The reader's rules pass forms in which a function returns another class than the case reads: an operator ahead of a match with a braced scrutinee, an arm written in the tokens of an attribute other than `cfg` and `cfg_attr`, an attribute macro on the function, and a const argument's brace group in the return type, which the reader takes for the body. The digest fails each of them: the last by its refusal of a braced const argument, the others until a new digest is recorded. A matching digest shows that an item's tokens are the recorded ones. Neither it nor the reader's pass shows which expression gives a function its result, so that reading is the editor's. The editor reads the rules of this row against the function as it now stands, the expression that gives the function's result included, brings the reader's rows to it where the pairing changed, and only then records the printed digest. The digest holds the tokens of the two items and nothing outside them: an inner attribute of the file or of the `impl` block that stands outside the item, an item the functions call, an impl that gives one of their operators its meaning and the definition of a macro they call change no digest. A change of a word on either side fails the case, which names the word, both files and this row; the refusal of an escape names the function, the line, both files and this row. The case `a_word_or_a_form_changed_at_one_producing_arm_fails_the_class_word_reading` beside it plants such changes in copies of the supervisor's text, each at a text that stands there once. In such copies the case `each_clause_of_the_statement_rule_decides_whether_a_return_leaves_its_function` plants the forms of the rule for a group on an arm's path, and the case `a_watched_function_behind_a_macro_or_a_nested_fn_fails_the_class_word_reading` plants a watched function behind a macro's input, outside its place or under a `cfg`, and an arm without `return` inside a nested `fn`. The case `an_edit_of_a_watched_function_s_tokens_changes_the_digest_of_that_function_alone` plants edits that the reader's rules pass: white space, plain comments, a CRLF on a doc line and an item planted ahead of a function or behind one keep both digests, and a changed token of one function changes that function's digest alone. It also plants a braced const argument in each function's signature and reads the digest's refusal. After a change of either file, run `cargo test -p kestrike-tools --lib -- plants::suspects` on a Linux host and read the `ok` line of each of the five cases: the `plants` module is built on Linux alone, and on another host the command selects none of the five. The `workspace` job runs the five among the crate's cases once its workflow is enabled. An edit that changes a word in either file changes its constant in the tools crate (`CATCH_CLASSES`, `PANIC` or `REPLAY_DIFFERS`), for `panic` also the prefix `panic: ` that `test_source_panic` strips, and the words where the run's rules in `crates/kestrike-tools/src/plants/help.md` state them; an edit of a word in the supervisor's file also changes its function's record in `DIGESTS`. `violation` and `panic` are also the serialized `FindingKind` labels of `crates/campaign-supervisor/src/record/finding.rs`: `finding_of` of `crates/kestrike-tools/src/plants/suspects.rs` confirms a suspect by a finding whose `kind` equals the suspect's class, and `shown` of the supervisor's file compares both words again. The case reads neither, so a change of `violation` or `panic` also needs a review of those comparisons and of the findings already stored. |
| `crates/kestrike-tools/src/python.rs` | `scripts/judge-genmc.py` | The order of a sorted list of decoded values: `sorted` in the Rust module, which `sorted_values` of `crates/kestrike-tools/src/genmc/case.rs` and `profile_cases` of `crates/kestrike-tools/src/genmc/profile.rs` call, and `sorted(declared["intrinsics"])` of `judge_case` and `sorted(...)` of `profile_cases` in the Python file. The two give one order for a list of fewer than 64 members; from 64 members on the Python file merges runs, so a list that holds a NaN can stand in another order in the two files, and where its members are arrays one file can fail on a pair the other never compares. |
| `crates/kestrike-tools/src/qualified_envelope/deadline.rs` | `scripts/verify-receipts.py` | Whether a lane's deadlines cover its measured basis: `FACTORS`, `unmeasured_seconds` and `deadline_gaps` under the same names in both, with each sentence, the values written into it and their order. The least bound is `ceil((seconds * factor + added) / 60)` as Python computes it: for an integer `seconds` the numerator is exact and the quotient is the double nearest the exact quotient, for a float the three steps are double operations, and the ceiling is taken of that double, so it can lie one below the exact ceiling (seconds 6755399441055612, factor 10 and 1321 added give 1125899906842624). Under other names: the Rust `deadline_gaps` takes a `Basis` of `crates/kestrike-tools/src/qualified_envelope/measurement.rs`, which carries the domain, where the Python file's takes the measurement and the domain; it takes the inventory's `qemu` entry through a function of its caller, which it calls for the guest lane's run alone and only behind a positive integer of minutes, where the Python file reads `scripts/test-inventory.json` under its `ROOT`. The Rust module returns a `Fault` in place of the list, the gaps found ahead of it dropped, where the Python file raises: the caller's function gives no entry (no file, no JSON, no `qemu` member), the entry is no record, its `namespace_cases` is absent or is a number, a boolean or `null`, a case is no record, a case's `deadline_seconds` is absent or of a kind the Python file cannot add to an integer (a text, `null`, a list or a record), the `member_drain_seconds` beside a case is absent or of such a kind, or the computation of a least bound overflows a double, as for a `deadline_seconds` of 400 digits, for members of 4,300 digits beside the scaled seconds, for a numerator of 60 times the midpoint between the largest double and 2¹⁰²⁴, or for a `deadline_seconds` of 310 digits or one at that midpoint beside float seconds; and also where the Python file computes on an entry of another shape: a `namespace_cases` that is a record or a text (whose keys or characters the Python file iterates, and an empty one of which adds 0), a `deadline_seconds` or a `member_drain_seconds` that is a float or a boolean, which the Python file adds, and an entry with no namespace case whose `member_drain_seconds` is absent or no integer, which the Python file never reads, its sum being 0. The Rust module checks the cases in order and, inside each case, its record, then its `deadline_seconds`, then `member_drain_seconds`, and checks `member_drain_seconds` alone for an empty list. Across cases the two files agree; inside one case the Python file looks both members up before it adds them, so for a `deadline_seconds` of another kind beside an absent `member_drain_seconds` the Rust fault names the deadline where the Python file raises for the drain (the recorded row `a text deadline and no drain`). A negative `deadline_seconds` or `member_drain_seconds` adds with its sign and lowers the least bound in both, a defect of the Python file that the Rust module keeps (the recorded rows `a negative deadline`, `a deadline of minus 1000` and `a deadline of minus 340`). A sentence writes a value by `python::repr`, which leaves a code point that Unicode 13.0 leaves unassigned as itself where Python 3.9 writes its escape, as for U+0378 in a factor of the recorded rows. A value nested past the interpreter's recursion limit makes the Python file raise `RecursionError` where it writes the value; the Rust module writes a value within the `json::MAX_DEPTH` levels its module comment requires, and a depth between the two is written by the Rust module alone. `crates/kestrike-tools/src/qualified_envelope/gaps_tests.rs` holds the Rust module to the rows of `crates/kestrike-tools/src/qualified_envelope/gaps_recorded.json`, recorded from the envelope writer at `fff95075`. The test reads those rows; a change to the verifier's rules needs a corresponding check of the Rust module. |
| `crates/kestrike-tools/src/qualified_envelope/host.rs` | `scripts/verify-receipts.py` | Whether a guest run's host and guest settings are those its measurement was taken under: `host_gaps` and `guest_resource_gaps` under the same names in both, with each sentence, the values written into it and their order; the run's runner is a member of the measured `runners` by `python::same` and every other comparison is `python::equal`. The Rust `host_gaps` takes a `Basis` of `crates/kestrike-tools/src/qualified_envelope/measurement.rs` and the run's host as a record. It reads the measured host's `machine`, `runners` and `accel` whatever the basis's domain, and returns a `Fault` where the Python file raises: a measured host that is no record, or one that lacks `machine`, `runners` or `accel`, or whose `runners` is a number or `null`; and where `runners` is a text or a record, in which the Python file tests a part of the text or a key of the record, the Rust module returns a fault too, so this stated difference stands between the Rust module and the verifier’s `host_gaps`. A `qemu` basis holds a measured host of a text machine, a nonempty list of texts and a known accelerator, so the faults stand for an `asan` basis alone. The Rust module checks the measured host's record, then `machine`, then `runners`, then `accel`, and returns the fault of the first that fails, the order of the Python file's lookups where it raises for each (the recorded rows `an asan basis with no machine and runners a number` and `an asan basis with runners a number and no accelerator`). A sentence writes a value by `python::repr`, which leaves a code point that Unicode 13.0 leaves unassigned as itself where Python 3.9 writes its escape. A value nested past the interpreter's recursion limit makes the Python file raise `RecursionError` where it writes the value or where its `!=` and `in` compare two such values; the Rust module writes and compares, by `python::equal` and `python::same`, a value within the `json::MAX_DEPTH` levels its module comment requires, and only an `asan` basis reaches a nested measured host. `crates/kestrike-tools/src/qualified_envelope/gaps_tests.rs` holds the Rust module to the recorded rows; that test reads no Python file, so an editor of the Python file reads the Rust module. |
| `crates/kestrike-tools/src/qualified_envelope/measurement.rs` | `scripts/verify-receipts.py` | Whether a measurement is a basis for a domain's deadlines: `DEADLINES`, `ACCELERATORS`, `GUEST_RESOURCES`, `FIGURE_BOUND`, `figures`, `measured_host` and `measurement_gaps` under the same names in both, with each sentence, the values written into it and their order; the peaks are compared with the memory only where no figure drew a gap. Under other names: a domain is `Domain`, `asan` or `qemu`, where the Python file takes any text it holds a key of `DEADLINES` for; `positive` takes `Kinds::Numbers` or `Kinds::Integers` where the verifier’s `positive_figure` takes a tuple of types; `Basis::new` gives the gaps of `measurement_gaps` or a `Basis`, which the deadline and host rules take, where the Python file's functions take the measurement and index it. Each sentence writes a value by `python::repr` or `python::str_of` of `crates/kestrike-tools/src/python.rs`, which leaves a code point that Unicode 13.0 leaves unassigned as itself where Python 3.9 writes its escape, as for U+1FAE0 in a host of the recorded rows. A value nested past the interpreter's recursion limit makes the Python file raise `RecursionError` where it writes the value; the Rust module writes a value within the `json::MAX_DEPTH` levels its module comment requires. The verifier applies these rules to the envelope it credits; `crates/kestrike-tools/src/qualified_envelope/gaps_tests.rs` holds the Rust module to the recorded rows; that test reads no Python file, so an editor of the Python file reads the Rust module. |
| `crates/kestrike-tools/src/qualified_envelope/records.rs` | `crates/spdk-sys/native/select.rs` | Which lines of an install record are its controlled build's lineage: a line that starts with one of `Source: `, `Patches: `, `Build inputs: `, `Compilers: `, `Configure: ` and `Archive: `, which `LINEAGE_LINE` of the Rust module matches at a line's start and which `LINEAGE` and `ARCHIVE` of `crates/spdk-sys/native/select.rs` hold as prefixes. `crates/spdk-sys/native/install.sh` writes the six lines into the record. `lineage` of the Rust module takes a record that holds one such line as one with a lineage and names it by the SHA-256 of the record's bytes, else by `unrecorded`; `select.rs` parses the values of the same lines. The two files share the six prefixes and no rule for a line's start: the Rust module takes `\r\n`, a lone `\r` and `\n` as line ends, where `select.rs` splits at `\n` alone, so for a prefix behind a lone `\r` the Rust module names the record by its digest where `select.rs` reads no lineage line. A change to the set of prefixes changes both files. |
| `crates/kestrike-tools/src/qualified_envelope/records.rs` | `scripts/rust-lane.sh` | The lineage identity of an install record: `native_identity` of `scripts/rust-lane.sh` sets `NATIVE_LINEAGE` to the SHA-256 of the record's bytes where `grep -E` finds a line that starts with `Source: `, `Patches: `, `Build inputs: `, `Compilers: `, `Configure: ` or `Archive: `, and `lineage` of the Rust module refuses a run whose `--lineage` is another value than that digest, or than `unrecorded` where no such line stands. The two files share the six prefixes and the SHA-256 of the record's bytes, and no rule for a line's start: `grep` starts a line behind `\n` alone, where the Rust module also starts one behind a lone `\r`, so for a record whose lineage line stands behind a lone `\r` the lane passes `unrecorded` and the Rust module refuses it with `the record is stale` and writes no envelope. The lane passes `NATIVE_LINEAGE` as the run's lineage, so the two definitions change together. |
| `crates/kestrike-tools/src/qualified_envelope/records.rs` | `scripts/verify-receipts.py` | The lineage identity an envelope names: `lineage_gaps` of `scripts/verify-receipts.py` computes the SHA-256 of the committed record's bytes where its text holds a line that starts with one of the six lineage prefixes, else `unrecorded`, and refuses an envelope whose `native.lineage` differs, and `lineage` of the Rust module refuses to write an envelope whose identity differs by the same definition. The verifier credits what the writer wrote, so the two definitions change together. |
| `crates/kestrike-tools/src/rust_text.rs` | `scripts/judge-rc11.py` | The lexer of Rust source: `lexemes` in the Rust module, `rust_lexemes` with `RUST_LEXEME` in the Python file, and `BLOCK_EDGE` in both. The text of a source with its comments and literal contents blanked at the same offsets: `blank` in both, which `scripts/judge-genmc.py` calls, and `code` in the Rust module and `masked` in the Python file, which no other file of the tree calls. |
| `crates/kestrike-tools/src/rust_text.rs` | `scripts/judge-verus.py` | The readings of Rust source that `scripts/judge-kani.py` loads from the Python file and that the links check of `crates/kestrike-tools/src/links/` calls in the Rust module, under the same names in both (lines 60 to 95 of the Python file): `code_text`, each comment blanked with one space for each code point other than a line feed, and the refusal `<path>:<line> opens a block comment that never closes`, the line 1 more than the line feeds ahead of the comment; `masked_literals`, each lexeme of any kind blanked from its second character to its end the same way; `utf8_text`, a file read whole through a link where the path is one, a failed close after the read ending the read with its error, and refused as `<path> is not UTF-8: <words>` for bytes outside UTF-8, an error of the open or the read passed on as itself; and `source_text`, that text with each `\r\n` as `\n` and a lone `\r` kept. The read of a FIFO waits for a writer in both. The Rust module's `utf8_decoded` and `source_decoded` give the same texts from bytes read once. The cases of `crates/kestrike-tools/src/rust_text_tests.rs` that end in `_as_the_script_does` hold the pair on the rows of `crates/kestrike-tools/src/install_digest_recorded.json`. The case `links::replay::the_readers_and_the_tool_give_the_frozen_judge_s_results_on_every_recorded_row` of `crates/kestrike-tools/tests/links/replay.rs` holds `source_text`, `code_text` and `masked_literals`, and the tool `model-links` over them, to the rows of `crates/kestrike-tools/tests/links/files_recorded.json`, recorded from the Python file's blob `d6910c58708a`, the file before its cut. Stated differences: the words behind `is not UTF-8: ` and the words of an operating-system error, whose errno agrees and whose path the Rust module writes as the caller spelled it, where the Python file writes the path `Path` gives; a path is opened as the caller spelled it, so a file's path with a trailing `/` or `/.` is refused with `ENOTDIR` where the Python file's `Path` drops it and reads the file, and the empty path is refused with `ENOENT` where the Python file reads `.` and raises `IsADirectoryError`; a path that holds a NUL byte is `Unreadable::Io` with the standard library's `InvalidInput`, which carries no errno, where the Python file raises `ValueError`; and the lexer's word class, the row of `scripts/judge-rc11.py` above, which gives `masked_literals` and `code_text` another value where a letter or a number assigned after Unicode 13.0 stands directly ahead of the prefix of a raw, byte or C literal, as `r"`, `r#"` or `br"`, or of a raw identifier's `r#`, and moves `code_text` between a text and a refusal in both directions: on `let s = \u{870}r"\" /* ";` the Python file refuses a comment that never closes and the Rust module returns the text, and on `let s = \u{870}r#""/* "#;` the Python file returns the text and the Rust module refuses; the number U+11F50 in the letter's place gives the same two results; and ahead of a raw identifier, on `let s = \u{870}r#r"\" /* ";` the Python file returns the text and the Rust module refuses, and on `let s = \u{870}r#r#""/* "#;` the Python file refuses and the Rust module returns the text. The six rows of `crates/kestrike-tools/tests/links/files_recorded.json` whose names begin `file-later-` hold both results of each form. |
| `crates/kestrike-tools/src/scan_barriers/command.rs` | `scripts/verify-receipts.py` | The document `judge` prints and the verifier's `judged_scan` reads: `refused` with the declaration's sentence (a crash in the verifier), `unread` with the statement (no judgment, the lane's `unbound-input`), `malformed` with `class` and `sentence` or `statement` (no judgment, `unbound-input`), and the four members `credited`, `sha256`, `sites` and `machine`, which are the verifier's `SCAN_FIELDS`; the exits 2, 1, 1 and 0, which the verifier accepts. `judge_prints_one_document_for_each_outcome` of `crates/kestrike-tools/src/scan_barriers/command_tests.rs` holds the Rust side, and `judge_prints_the_recorded_document_for_each_recorded_extents_record` of `crates/kestrike-tools/tests/scan_barriers/mod.rs` reads documents the tool printed, recorded in `scripts/scan-tool-fixtures/barrier-judgments.json`. An editor of one side reads the other. The verifier's `barrier_receipt` also reads `credited`, `sha256`, `sites`, `machine`, `executable`, `ci`, `identity` and `reason` of the `report.json` that `scan` writes, `revision`, `ci`, `executable` and `sha256` of the identity the report embeds, and the whole `identity.json` that `identity` writes, which it compares with that member; `judge_prints_the_recorded_document_for_each_recorded_extents_record` of `crates/kestrike-tools/tests/scan_barriers/mod.rs` runs the binary on each recorded extents record and compares the exit and the document with the row, and no test runs `barrier_receipt` on a report the tool wrote. Stated differences: the verifier's reader of the tool's document ends in `RecursionError` near 990 nested containers, and `judge` answers `unread` for an extents record whose text nests deeper than 900 containers in any member, one the judgment never reads included, so such a record is `unbound-input` where the Python judge in the verifier's process judged a record nested up to the interpreter's limit; the bound reaches `judge`'s reading of the extents record alone, and the identity that `scan` embeds in `report.json` is the tool's own output, which the verifier reads with its own reader; a reason of a malformed record of an interpreter's class reads `<class>: <statement>`. |
| `crates/kestrike-tools/src/scan_barriers/command.rs` | `scripts/rust-lane.sh` | The four calls of the lane `barriers` and what it reads of them: `limits` (its lines, into the step summary), `select --cargo-json FILE` (the one line it prints, the executable the lane runs and scans, and a nonzero exit as a failed lane), `identity --cargo-json FILE --target-features LIST --pins FILE --output FILE` (a nonzero exit as a failed lane) and `scan --executable PATH --output FILE --demangler CMD --identity FILE --extents FILE` (the exit, and the report's `credited`, `executable`, `sha256`, `reason`, each entry of `sites` with its `site`, `verdict`, `symbol`, `address`, `size`, `barriers`, `reason` and `calls`, and `identity` with `revision` and `ci`, which its summary prints). The cases of `crates/kestrike-tools/src/scan_barriers/command_tests.rs` hold the tool's side of the calls; no test holds the lane's words of them or joins the lane to the built tool. |
| `crates/kestrike-tools/src/scan_barriers/revision.rs` | `scripts/judge-rc11.py` | `git_revision` runs `git -C <top> rev-parse --verify --quiet HEAD^{commit}`. Both streams must decode. Only a successful reply of 40 or 64 lowercase hexadecimal digits after stripping whitespace gives a revision. `revision_passes_the_git_arguments_and_only_the_supplied_environment_with_replacements_off` observes Git's arguments, environment and stdin; `revision_reads_the_commit_of_the_named_repository` queries an unborn and a committed HEAD; `revision_requires_a_waitable_child_status_before_start` checks admission before Git starts. The recorded document names this script's blob; the module's blob check compares only its `script` member, for the barrier script. `an_empty_path_selects_the_local_git_and_an_absent_path_uses_the_default` distinguishes empty PATH from unset PATH. Stated differences: Rust forces `GIT_NO_REPLACE_OBJECTS=1` and supplies null stdin with descriptors 0 through 2 open at launch; Python inherits the setting and stdin. The caller permits pipe creation and nonblocking I/O for the shared collector. Rust refuses before spawn with SIGCHLD ignored or `SA_NOCLDWAIT`; Python can read a lost status as zero and accept a valid id on decodable streams. A start or decoding error gives the Rust refusal, with strict UTF-8 instead of the locale encoding. On Linux, Rust continues the search on ENOENT, ENOTDIR, EACCES, ESTALE, ENODEV and ETIMEDOUT. Any other start error (for example ELOOP, ENOEXEC or ENAMETOOLONG) ends it, where Python can find a later candidate. A non-final PATH entry of PATH_MAX bytes or more refuses before the first start; Python still searches. With PATH absent, Rust uses the C library's default. By code inspection, musl includes `/usr/local/bin` before Python's `/bin:/usr/bin`, so a different Git can run; no lane builds musl. An empty PATH instead searches the working directory. Inheritable descriptors above 2 remain open in Rust and are closed by Python. The shared runner's child dispositions and interrupt handling apply instead of those of `subprocess`. |
| `crates/kestrike-tools/src/scan_tag_compare/run.rs` | `scripts/verify-receipts.py` | The files a tag comparison lane's receipt binds: the evidence names of `EVIDENCE`, which `LANE_EVIDENCE` of the Python file lists for `tag-compare-x86-64` and `tag-compare-aarch64`, and the committed inputs of `COMMITTED`, which `COMMITTED` and `checker_inputs` of the Python file name; and what the Python file reads of `derive` and `callers-gaps`, one JSON document on standard output with exit 0. No test holds the pair. |
| `crates/kestrike-tools/src/selector/` | `scripts/select-tests.py` | The parse of a libtest run's text, under the same names in both: `parse_summaries`, `target_of`, `new_summary`, `Refusal` with its code and reason, and `EXECUTION_MISMATCH`; the patterns `RUNNING`, `DOC_TESTS`, `OUTCOME`, `STARTED`, `FINISHED`, `SUMMARY` and `INTERRUPTED`; and the texts `DEFAULT_TARGET` and `DOC_PREFIX`. A summary's names under `FAILED` are `failed_names` in the Rust module, and `parse_summaries` returns the targets as pairs in the order of their first record. Each pattern holds `\A` and `\z` where the Python file holds `^` and `$` or calls `match`, `classes::SPACE` for `\s`, its complement for `\S` and `python::DIGIT` for `\d`. The Rust module takes a `Text`, where the Python file raises on an argument that is no string; refuses a line that holds a lone surrogate with the code `EXECUTION_MISMATCH` ahead of the seven tests, where the Python file matches the line; returns a fault where a count holds more than 4,300 digits, where the Python file raises `ValueError`, and, once every line is read, where a sum holds more than 4,300 digits, which the Python file returns; and writes the line of a refusal by `Text::repr`, which writes a code point that Unicode 13.0 leaves unassigned as it is, where Python 3.9 escapes it. |
| `crates/kestrike-tools/src/selector/command.rs` | `scripts/select-tests.py` | The judge's entry: `verdict` with the arguments the Python file's parser declares, the order of its checks, the report's keys and the exit codes; and the cut's replay of the self-test's command starts against both files held their results equal. One difference: the Python file's parser under Python 3.9.25 takes `--exit=--` as an empty list and the run goes on to its judgment, where the tool refuses it with the usage and exit 2. No case reads the Python file: the case `the_cut_selector_library_is_its_pinned_blob` of `crates/kestrike-tools/tests/test_run/attempts.rs` fails where the Python file changes, and an editor then compares the pair by hand. The cases of `crates/kestrike-tools/tests/select_tests_command.rs` start a copy of `scripts/tool.sh` in a small tree for each row of `crates/kestrike-tools/tests/select_tests_command_recorded.json`, recorded from the Python file of `a5acb7e76` for each subcommand a starter calls, and hold the tool's standard output, standard error, exit status and written files to the row's. The rows of that document and of the selector's recorded documents hold the recorded script's rules. A tool rule that differs from the script's by intent has the rows it decides retired, with their names and the reason, in the pull request that makes the difference; the corpus keeps them in history. |
| `crates/kestrike-tools/src/selector/fleet_scenarios.rs` | `scripts/select-tests.py` | The judge of the `fleet-scenarios` row's run lines, under the same names in both: `judge_fleet_scenarios`, with the reasons in their order and words; `closing_line`, the one line of a start or, for several, `None` and the reason `<count> lines start with <start>`; `counts_of`, the counts of a line's `name N` items or `None`; the patterns `FLEET_SCENARIO`, `FLEET_VERDICT` and `FLEET_SCENARIO_TOTALS`; and the texts `FLEET_SCENARIO_LINE`, `FLEET_SCENARIO_COUNT` and `FLEET_SITUATIONS`. The item pattern of `counts_of` is `COUNT_ITEM` in the Rust module and stands inline in the Python file. Each pattern holds `\A` and `\z` where the Python file holds `^` and `$` or calls `fullmatch`, and `classes::NONSPACE` for `\S`; `FLEET_SCENARIO_TOTALS` holds `\A` alone and reads the count line's opening, as the Python file's `match` does. The Rust functions take the lines as `Text` and the row as a JSON value, read each member of the row where the Python function reads it, compare a group's `verdicts` and `situations` and a hostile entry's `situations` and `verdicts` with `python::equal`, so `1`, `1.0` and `true` are equal where the Python file holds them equal, and compare a hostile entry's `profile` and `credit` as strings, so a member that is no string equals no line's profile or credit, as in the Python file; `closing_line` takes its start as `&str`, and `counts_of` returns `Option<Vec<u32>>`. The recorded rows of `crates/kestrike-tools/src/selector/fleet_scenarios_recorded.json` hold the two files to the same reasons, and its head names the blob of the Python file they were recorded from; the case `the_cut_selector_library_is_its_pinned_blob` of `crates/kestrike-tools/tests/test_run/attempts.rs` fails where the Python file changes, and an editor then compares the pair by hand. Stated differences: (a) where the Python function raises on its row, the Rust judge returns `selector::Error::Fault`, a sentence that names the row or the member it cannot read and either that value's type or that it is absent; (b) a run line that ends in a line feed stands outside the run line's form for the Rust judge, where the Python file's `$` matches before the line feed, and the lines the Python file judges hold no line feed; (c) a string written by `repr` (a verdict name of a line, a string or a key inside a row member written by `str()`, and the start `closing_line` writes) writes a code point that Unicode 13.0 leaves unassigned as that code point, where Python 3.9 writes a backslash escape; (d) a row member written into a reason by `str()` is written to the nesting `json::parse` admits, where the Python file's `repr` stops at the interpreter's recursion limit; (e) a line that holds a lone surrogate is `selector::Error::Fault`, naming the line by its number, before the Rust judge reads the row, where the Python function judges the line. |
| `crates/kestrike-tools/src/selector/input.rs` | `scripts/select-tests.py` | The read of an input file, under the same names in both: `read` and `READ_BYTES`, 268,435,456 bytes, with the code `TOOL_FAILURE` of `crates/kestrike-tools/src/selector/summaries.rs`; one open of the path as it is spelled, read-only, with `O_NOFOLLOW`, `O_NONBLOCK` and `O_CLOEXEC`, links in the path's directories followed; on the open descriptor, in this order, its status, `not a regular file`, `over <READ_BYTES> bytes` before a byte is read, reads that ask the kernel for the largest multiple of the status's block size that the size and one byte hold and then for the rest of one block, as Python's buffered reader asks, the block size read as a signed count, 8,192 bytes where that count is 1 or less, a fault `unreadable input <path>: a block size of <block> bytes is no length of a buffer` before any buffer or read where it is from 2,147,483,648 to 4,294,967,295, and at most `READ_BYTES`, keeping at most the size and one byte, and `it grew while it was read`; a file that ends short of its size returned as read; the error of a failed close in place of every outcome of the open file; the bytes decoded as UTF-8, `\r\n` and then `\r` read as `\n`, and each match of the pattern `ANSI` removed in one pass, which `without_ansi` of the Rust module scans by hand; every refusal `unreadable input <path>: ` and its words, with code 2. The rows `read` of `crates/kestrike-tools/src/selector/listing_recorded.json`, through the cases of `crates/kestrike-tools/src/selector/input_tests.rs`, hold the pair on each rule above whose result a row records, and the case `the_cut_selector_library_is_its_pinned_blob` of `crates/kestrike-tools/tests/test_run/attempts.rs` fails where the Python file changes, and an editor then compares the pair by hand; the document's head names the blob the rows were recorded from. The lengths of the requests, the block size's default and its cap, and the refused buffers have no recorded row: cases of `input_tests.rs` that read no Python file hold them, so an editor of the Python file's open or read compares the Rust module by hand. Stated differences: the words behind `unreadable input <path>: ` are the Rust module's for an operating-system error, the standard library's text of the error, and for bytes that are no UTF-8, the text of `Utf8Error`, where the Python file writes the interpreter's `OSError` and `UnicodeDecodeError`; and a directory is refused as `not a regular file`, where the Python file writes the error of `os.fdopen`; a path with a NUL byte is refused with code 2 in the standard library's words, where the Python file raises `ValueError` past its handler and the entry reports `unexpected ValueError: embedded null byte`, code 2; a read that would block is refused with the error's words, where the Python file takes the bytes read before it as the text or, with none, raises `TypeError` outside its refusals; a status block size from 2,147,483,648 to 4,294,967,295 is a fault in the library's words, where the Python file's `os.fdopen` raises `ValueError: invalid buffering size` past its handler and its entry reports code 2; the Python file opens the descriptor through `os.fdopen` ahead of its checks of the file's kind and size, so a file with such a block size that is also no regular file or over the bound gets the library's refusal of the kind or the size where the Python file raises, and both refuse; for a status block size over `READ_BYTES` and under 2,147,483,648, the Python file's reader takes the block size as it is and the library caps it at `READ_BYTES`, so the lengths of the read requests and of the block buffer differ and no result does; a buffer of the size and one byte, or of one block, that the allocator refuses is a fault, `unreadable input <path>: a buffer of <bytes> bytes does not fit in memory`, before the read that would fill it, where the Python file raises `MemoryError` and its entry reports code 2; the read asks the allocator for up to the size, one byte and one block, and a read that keeps fewer than half of its buffer's bytes copies them into a buffer of their own length; and an allocation that the allocator refuses after the read ends the process, where the Python file raises `MemoryError` and its entry reports code 2. Kept defect of both files: the open takes no `O_NOCTTY`, so a terminal that the path names can become the process's controlling terminal before it is refused (Refs #1950). |
| `crates/kestrike-tools/src/selector/inventory.rs` | `scripts/select-tests.py` | The declared inventory, under the same names in both: `load_inventory`, `check_inventory`, `declare` and `cited_tests`, with `FLEET_JUDGE_IDS`, `FUZZ_TARGETS`, `ISA_ARCHES` and `TEST_KINDS`. The rows of `crates/kestrike-tools/src/selector/inventory_recorded.json`, through the cases of `inventory_tests.rs`, hold the pair. Its stated differences are named in the module's doc comment and marked `stated` on their rows; the case `the_cut_selector_library_is_its_pinned_blob` of `crates/kestrike-tools/tests/test_run/attempts.rs` fails where the Python file changes, and an editor then compares the pair by hand. |
| `crates/kestrike-tools/src/selector/judges.rs` | `scripts/select-tests.py` | The judges of a lane's listings and run, under the same names in both: `judge_ordinary`, `judge_loom`, `judge_miri`, `judge_sweep`, `judge_asan`, `judge_qualified`, `judge_scoped`, `judge_run`, `check_scoped_filter` and `loom_summaries`, with `MIRI_SELECTIONS` and `SCOPED`. The rows of `crates/kestrike-tools/src/selector/judges_recorded.json`, through the cases of `judges_tests.rs`, hold the pair. Its stated differences are named in the module's doc comment and marked `stated` on their rows; the case `the_cut_selector_library_is_its_pinned_blob` of `crates/kestrike-tools/tests/test_run/attempts.rs` fails where the Python file changes, and an editor then compares the pair by hand. |
| `crates/kestrike-tools/src/selector/lane.rs` | `scripts/select-tests.py` | A lane's selection, a row's members and a target's unbuilt modules, under the same names in both: `selection_of`, `members_of` and `unbuilt`, which the recorded rows of `inventory_recorded.json`, `judges_recorded.json` and `rows_recorded.json` reach; the case `the_cut_selector_library_is_its_pinned_blob` of `crates/kestrike-tools/tests/test_run/attempts.rs` fails where the Python file changes, and an editor then compares the pair by hand. |
| `crates/kestrike-tools/src/selector/listing.rs` | `scripts/select-tests.py` | The parse of a `--list` listing, under the same names in both: `parse_listing`, which returns the targets as pairs of a name and its test names in the order of each target's first record, where the Python file returns a dict; `LISTED`; the pattern `FOOTER`, with `\A` and `\z` where the Python file holds `^` and `$` and `python::DIGIT` for `\d`; the codes `TOOL_FAILURE` and `INVENTORY_MISMATCH`, the maker `Refusal::new`, `DEFAULT_TARGET`, `DOC_PREFIX` and `target_of` of `crates/kestrike-tools/src/selector/summaries.rs`; the three rules of a line in the Python file's order, the refusal of a second footer of a target whose name does not start with `doc:` ahead of the conversion of its count, and the checks after the last line: `<listing>` first, then for each target in order a missing footer, a footer count other than the count of its names, and the sorted names that stand more than once, this last refusal with `INVENTORY_MISMATCH` and each other with `TOOL_FAILURE`; each list of names written by `python::repr`. The rows `parse_listing` of `crates/kestrike-tools/src/selector/listing_recorded.json`, through the cases of `crates/kestrike-tools/src/selector/listing_tests.rs`, hold the pair; the case `the_cut_selector_library_is_its_pinned_blob` of `crates/kestrike-tools/tests/test_run/attempts.rs` fails where the Python file changes, and an editor then compares the pair by hand. Stated differences: a footer count of more than 4,300 digits is a fault in the Rust module's words, where the Python file raises `ValueError` at `int`, and so is a `doc:` target's sum of footer counts of more digits than that once the checks reach the target, where the Python file raises `ValueError` as it writes the sum into the reason; a text that holds a lone surrogate is a fault at the first line that holds one, where the Python file reads the line; and a list of names is written by `python::repr`, which writes a code point that Unicode 13.0 leaves unassigned as it is, where Python 3.9 escapes it. |
| `crates/kestrike-tools/src/selector/pattern.rs` | `scripts/select-tests.py` | The reading of the patterns that rows of the inventory carry under `witnesses`, `bound` and `member`: the compile of `compiled` (its `re.compile`) is `Pattern::compile` with `Pattern::groups` for `.groups`, and each `re.search` of `judge_rows`, with the `found.group(1)` it reads, is `Pattern::search` with `Match::group`. The grammar: `^` as the first character, `$`, a literal, the escapes `\.`, `\[`, `\]`, `\{`, `\}`, `\S`, `\d` and `\w`, `.`, a bracket class of characters and ranges with a last `-`, the groups `(...)` and `(?:...)`, the lookaheads `(?=...)` and `(?!...)`, alternation, and the greedy `*`, `+`, `?` and `{n}`; a quantified group needs, in each alternative, an item that consumes a character, read by its syntax, so `^`, `$` and a lookahead count as consuming nothing; `\d` and `\w` are `python::DIGIT` and `python::WORD` and `\S` is `classes::NONSPACE`. Stated differences, each marked by `stated` in `crates/kestrike-tools/src/selector/pattern_recorded.json`: the matcher refuses a text that Python 3.9 compiles where the text holds a construct outside the grammar (any other escape, a lazy quantifier, `{m,n}` and its forms, a count spelled with no ASCII digit, a negated class, an escape or a `[` inside a class, a `-` that neither opens a range nor stands last, a range that ends in `-` or `[`, a doubled `&`, `\|`, `~` or `-` behind a class's first item, on which Python 3.9 writes a `FutureWarning`, a `]` first in a class, named groups and references, lookbehinds, inline flags, conditionals, comments, `^` behind the first character, a quantifier behind a lookahead, a repeat of a group with an alternative that consumes nothing, an unescaped `]`, `{` or `}`, nesting past `MAX_NESTING`, a count above `MAX_COUNT`, a capturing group inside a negative lookahead, on which Python 3.9 and Python 3.11 give group 1 different values, and a capturing group inside a lookahead inside a repeated group, on which Python 3.9.25 gives group 1 another value than the search of this module); a search past `MAX_STEPS` returns `StepsExceeded`, where Python's `re` has no bound, the lane script starts the judge under no limit of its own, and the job's or the caller's limit ends a search without end; and the words of a refusal are the matcher's own on a text both refuse. A quantifier behind `^` or `$` is refused by both, and so are a count of more than `MAX_COUNT_DIGITS` (4,300, Python's default limit of the digits `int` reads; the matcher reads no `PYTHONINTMAXSTRDIGITS` or `-X int_max_str_digits`) digits and a count that Python 3.9 reads past its repeat limit, where `re.compile` raises `ValueError` or `OverflowError`, which `compiled` does not catch, so the script ends with a tool failure in the interpreter's words where `Pattern::compile` returns its refusal. `MAX_STEPS` is 16,777,216 steps, a step being one instruction of the compiled pattern at one position, jumps and match instructions aside; a step pushes at most two backtracking frames of at most 24 bytes, so the live frames of a search hold at most 805,306,368 bytes, which bounds neither the stack's spare capacity nor the search's other memory, and the committed patterns take at most 3,183 steps on a recorded line. `MAX_NESTING` is 32, which bounds the depth of the search's calls, one for each lookahead it enters, where the committed patterns nest to 4. `MAX_COUNT` equals `MAX_STEPS`, since a repeat that runs its count `n` takes at least `2n + 2` steps, where the committed patterns count to 64. Outside the bound of steps: one search copies its line as code points, four bytes each, before its first step; an allocation that fails during a search (the line's copy, the counters, the stack of frames, group 1's text) ends the process, below the bound of steps as well; and the compile of a very large pattern ends the process with no document where an allocation fails, where the script's `MemoryError` passes `compiled` and `verdict` writes a tool failure with code 2 while memory remains to write it. The patterns are files of the checkout, and a line is a line of the run's captured output, which the checkout's own suite prints and the script's read bounds at 256 MiB. The cases `each_recorded_pattern_compiles_as_the_matcher_is_to_compile_it`, `each_recorded_row_gives_the_matcher_s_result` and `the_fields_differ_on_the_stated_differences_alone` of `crates/kestrike-tools/src/selector/pattern_tests.rs` hold the pair by the recorded rows; the case `the_cut_selector_library_is_its_pinned_blob` of `crates/kestrike-tools/tests/test_run/attempts.rs` fails where the Python file changes, and an editor then compares the pair by hand. |
| `crates/kestrike-tools/src/selector/registry.rs` | `scripts/select-tests.py` | The ignore registry, under the same names in both: `load_registry`, `policy_gaps` and `judge_registry`, and the constants `CLASSES`, `QUARANTINE_FIELDS` and `MAX_QUARANTINE_DAYS`, 90; the codes `TOOL_FAILURE` and `INVENTORY_MISMATCH` and the maker `Refusal::new` of `crates/kestrike-tools/src/selector/summaries.rs`, and `read` of `crates/kestrike-tools/src/selector/input.rs`. `load_registry` reads the file through `read` and checks, in the Python file's order, the JSON text and the members `rows` and `baseline` (`unreadable registry <path>: `), the baseline's form (`malformed registry <path>: `, 40 lower-case hexadecimal digits: the pattern `REVISION` under `fullmatch` in the Python file, `revision_like` in the Rust module), the baseline against its argument, and each row in the file's order: an object whose `cfg`, `target` and `id` are strings and whose `cause` is true (`registry row <repr> needs cfg, target, id and cause text`), a `class` of `CLASSES`, a `flaky-quarantine` cause whose `str` starts with `flaky`, and a key `(cfg, target, id)` met once; it returns a `Registry` that holds the rows in the file's order and finds each by its key, where the Python file returns a dict. `policy_gaps` takes a row's first gap in the Python file's order, and reads a `date` and an `expiry` as `Day` of `crates/kestrike-tools/src/selector/day.rs` reads them, as Python 3.9's `date.fromisoformat` does: ten bytes `YYYY-MM-DD` of ASCII digits naming a day of the proleptic Gregorian calendar from year 1 to 9999. `judge_registry` takes the ignored tests sorted by target and name, each test's row being the first of `cfgs` whose key the registry holds, with the module for `loom`, and returns `policy_gaps` of the found rows sorted by key. The rows of `crates/kestrike-tools/src/selector/registry_recorded.json`, through the cases of `crates/kestrike-tools/src/selector/registry_tests.rs`, hold the pair. Stated differences: the words behind `unreadable registry <path>: ` are the Rust module's, where the Python file writes the interpreter's; `read`'s refusal passes on unchanged, with the words that row states, and a path with a NUL byte is `read`'s refusal, where the Python file refuses it as an unreadable registry with the interpreter's words; a registry file whose status reports a block size from 2,147,483,648 to 4,294,967,295 gets `read`'s fault, which `load_registry` passes on, where the Python file's `load_registry` catches the interpreter's `ValueError` and refuses with code 2, `unreadable registry <path>: invalid buffering size`, and both refuse; a JSON text whose brackets outside strings nest past `MAX_REGISTRY_DEPTH`, 256 levels (a member that a repeated key replaces counted), where the Python file raises `RecursionError` past the interpreter's recursion limit, `rows` that is a number, a boolean or null, a `flaky-quarantine` row whose date plus 90 days passes 9999-12-31 behind the checks before the last, and an empty `cfgs` beside an ignored test are faults in the Rust module's words, where the Python file raises; a text whose parse the allocator refuses is a fault, and an allocation that the allocator refuses outside the parse (the buffers of `read` after its read, the text of that fault, the vector of rows, the copies of a row's texts, the index, the text of a reason) ends the process, where the Python file raises `MemoryError` and its entry reports code 2; a JSON text nested from 257 levels to the interpreter's recursion limit is that fault, where the Python file reads it; invalid JSON nested at most 1,000 levels, `json::MAX_DEPTH`, is an unreadable registry, where the Python file raises `RecursionError` past the interpreter's recursion limit (the recorder's call meets that limit at 990 levels, a level the call's depth of frames sets); an integer token of more than 4,300 digits is refused as unreadable in both under the interpreter's default limit of integer digits, which the recorded rows assume, under a raised or lifted limit, through `PYTHONINTMAXSTRDIGITS` or `sys.set_int_max_str_digits`, the Python file reads a token that the Rust module refuses, and under a lowered limit it refuses a shorter token that the Rust module reads; and a value written by `python::repr` writes a code point that Unicode 13.0 leaves unassigned as it is, where Python 3.9 escapes it. |
| `crates/kestrike-tools/src/selector/rows.rs` | `scripts/select-tests.py` | The judges of the qualified rows' lines, under the same names in both: `judge_rows`, `test_outputs`, `custom_harnesses`, `libtest_lane`, `judge_fleet_cycles` and `judge_fleet_cycle_set`, with `FLEET_JUDGES`, `FLEET_LINK_ROUNDS`, `FLEET_CYCLE_ROUNDS`, `FLEET_CYCLE_ZONES` and `FLEET_CYCLE_RECONCILERS`. The rows of `crates/kestrike-tools/src/selector/rows_recorded.json`, through the cases of `rows_tests.rs`, hold the pair. Its stated differences are named in the module's doc comment and marked `stated` on their rows; the case `the_cut_selector_library_is_its_pinned_blob` of `crates/kestrike-tools/tests/test_run/attempts.rs` fails where the Python file changes, and an editor then compares the pair by hand. |
| `crates/kestrike-tools/src/test_run/command.rs` | `scripts/rust-lane.sh` | The quarantine lane's reading of a registry row's recipe: the opening words `bash scripts/tool.sh reproduce-test`, optionally behind exactly the lane's three words `RUSTUP_TOOLCHAIN=<STABLE> CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only`; the query `--registry-key`, which the lane starts as those three words, `--registry-key` and the recipe's other words, and whose answer it credits only at exit 0 with an empty standard error and one JSON object of the keys `target`, `id` and `reported` followed by a line feed: `target` and `id` compared with the row's, and the `reported` text of the run's exit the opening words of the verdict a reported row needs; and the `artifact: ` line of the run's standard error and the `artifact.json` it names, which the lane reads for the summary's executable line. The cases of `crates/kestrike-tools/tests/rust_lane/quarantine.rs` hold the pair. |
| `crates/kestrike-tools/src/test_run/run.rs` | `scripts/rust-lane.sh` | The codegen units of a release run's children: `LIBRARY_TEST_UNITS` in both, 16, which the lane exports for its loom lane and `release_units` sets as `CARGO_PROFILE_RELEASE_CODEGEN_UNITS` in the environment a release run is made over. The case `the_release_count_is_the_lane_scripts_count` of `crates/kestrike-tools/src/test_run/run_tests.rs` reads the lane script's one line `LIBRARY_TEST_UNITS=<n>` and fails where the two differ. |
| `crates/kestrike-tools/src/tla_check/documents.rs` | `scripts/verify-receipts.py` | The TLC documents `profiles`, `cases` and `properties <name.tla>`. The verifier accepts one JSON line from a clean start and compares the model digest with the bytes it read. |
| `crates/kestrike-tools/src/tools/peak_rss.rs` | `scripts/rust-lane.sh` | The start of the tool as Cargo's runner: `runner_variable` of the lane sets `BUILT` to `target/tools/<host>/debug/kestrike-tools` from its `rustc -vV` line, the path the launcher prints for the binary it built (`scripts/tool.sh`, `printf '%s' "$top/target/tools/$host/debug/kestrike-tools"`), and the lane's `RUN` names `$BUILT . peak-rss run`, the tool's `NAME` and its command `run`; the case `peak_rss::tool::the_lane_s_runner_value_names_the_binary_the_launcher_builds` of the tools crate reads both files as text and fails where the two paths part or the value names another tool. The lane's patterns: the three of `UNIT_TEST_PROCESSES` and `cargo`, which `peak_bound` and `compiler_bound` pass to `check`, stand inside NAME's subset, which `peak_rss::tool::each_pattern_the_lane_passes_is_one_the_check_compiles` holds. The lane's host and the launcher's are rustup's toolchain host by two reads, `rustc +$STABLE -vV` and `rustup show`, which agree where the launcher starts. |
| `crates/kestrike-tools/src/tools/weaken_orderings/execute.rs` | `scripts/rust-lane.sh` | The GenMC lane's deadlines: `GENMC_DEADLINE`, the sum of a case's `deadline 5m` for its `cargo check` and `deadline 15m` for its checker, and `GENMC_SETUP`, the lane's `deadline 40m` for the checker's provisioning plus 5 minutes; and `STOP_GRACE`, 45 seconds, which outlasts the 30 seconds `stop_group` of the lane gives a stopped session. |
| `crates/kestrike-tools/src/tools/weaken_orderings/pins.rs` | `scripts/rust-lane.sh` | The codegen units of the loom tests' release build of the library test target: `LIBRARY_TEST_UNITS` in both, 16, which the lane exports and the tool sets as `CARGO_PROFILE_RELEASE_CODEGEN_UNITS` in `lane_env`. `every_tool_that_builds_the_library_test_target_in_release_names_one_unit_count` of `crates/kestrike-tools/tests/rust_lane_loom.rs` reads both and fails where they differ; it also reads `CODEGEN_UNITS` of `crates/kestrike-tools/src/scan_tag_compare/run.rs` and `LIBRARY_TEST_UNITS` of `crates/kestrike-tools/src/test_run/run.rs`, the count of the tool `reproduce-test`. |
| `crates/kestrike-tools/src/tools/weaken_orderings/run.rs` | `scripts/tool.sh` | The files the launcher builds the tool from, which a run's `HEAD` check holds against `HEAD`: `JUDGING` in the Rust module lists `crates/kestrike-tools`, the root `Cargo.toml`, `.cargo/config.toml`, `scripts/tool.sh`, `.github/workflows/agent-checks.yml`, whose `STABLE` pin the launcher reads, and the root `Cargo.lock`, from which the launcher's `cargo build --locked` resolves the tool's dependencies. |
| `crates/kestrike-tools/src/tools/weaken_orderings/runner.rs` | `scripts/rust-lane.sh` | The paths the GenMC lane builds from a case's name: the directory `run-<case>` beside the kernel package, which the lane removes and makes, and the evidence files `genmc-<case>.*` and `check-<case>.txt`. `Runner::genmc` in the Rust module holds each name to `is_case_name` of `crates/kestrike-tools/src/genmc/names.rs` before it starts the lane; the lane script takes the name as given. `Runner::genmc` also holds the comparison of roots that the row of `crates/kestrike-tools/src/genmc/evidence.rs` lists. |
| `crates/kestrike-tools/src/verify_receipts/` | `scripts/verify-receipts.py` | `five_policy_literals_agree_with_the_checkout` compares `EVENT_HEAVY`, `FAST_JOBS`, `HEAVY_JOBS`, `ADVISORY_JOBS` and `PENDING_JOBS` with the script's literals. The module also holds `selected_jobs`, the report of `emit`, the admission, refusal and crash codes, the option rows and the rule for `--base`. `the_checkout_holds_the_gate_text_the_rows_ran_through` holds twelve texts of the script to `recorded.gate_text`, the SHA-256 digest the recorder takes over the same texts of the recorded script: the five tables, `PULL_REQUEST_ACTIONS`, `ADVISORY_RESULTS`, the line that binds `ADMITTED`, `REFUSED` and `CRASHED`, and `selected_jobs`, `gate_command`, `emit` and `main`, each from its first line to the next line that starts at column 0. An edit of one of them fails the case until the rows are recorded again; the script's other lines stand outside it. `main` serves every command, so an edit of another command's dispatch there also records the digest again, and the rows come out as they were. These entries leave this row when the caller switches. `every_recorded_command_has_its_exit_and_streams` checks `crates/kestrike-tools/src/verify_receipts/gate_recorded.json`. When the policy or a held text changes, update the Rust tables and record the rows again with `recorded.program`, which writes the digest, updating the commit, script blob, input blobs and Python release in `recorder_identifies_the_script_and_its_inputs` and the replay case’s row count when rows change. After the command leaves the script, update the rows with the tables by hand. |
| `crates/kestrike-tools/src/verify_receipts/shapes.rs` | `scripts/verify-receipts.py` | The shape rules of a catalog record, a saved receipt and a lane receipt's identity: `check_shape` with `FIELDS`, `receipt_shape_gap` with `RECEIPT_SHAPES`, and `identity_gap`, which writes a value by `python::repr_3_9` (Python 3.9's `repr`, a code point Unicode 13.0 leaves unassigned escaped) and compares two values by Python's `str`, a text as itself and any other value as that `repr`, and takes the expected revision, run and attempt as the named fields of `Expected` where the Python file reads them from a mapping, under the same names in both, with each sentence, the values written into it and the order of the rules. The Rust `check_shape` takes the fuzz lanes as an argument, where the Python file computes `FUZZ` at its load from the `qualified` entries of `scripts/test-inventory.json` that hold no `target`; a caller hands in those names. The Rust `identity_gap` returns a crash that names the type of a `ci` member that is true by Python's truth and no object, where the Python file raises `AttributeError`. `crates/kestrike-tools/src/verify_receipts/shapes_tests.rs` holds the Rust module to the rows of `crates/kestrike-tools/src/verify_receipts/shapes_recorded.json`, and `the_checkout_holds_the_texts_the_shape_rows_ran_through` reads the Python file by its path at run time and holds seventeen of its texts to the digests of `recorded.texts`: `read_json`, `same_json`, `check_shape`, `bounded_read`, `nonblank`, `positive`, `dict_of`, `identity_gap`, `receipt_shape_gap`, and the module-level names they read, `Crash`, `FUZZ`, `FIELDS`, `RECEIPT_SHAPES`, `LANES`, `COMMITTED`, `CATALOG` and `ROOT`, each from its first line, behind the `@` lines above a function, to the next line that starts at column 0. An edit of one of them fails the case until the rows are recorded again with `recorded.program`; a tree without the Python file passes it. |
| `crates/kestrike-tools/src/verify_receipts/shared.rs` | `scripts/verify-receipts.py` | The verifier's readers and value rules: `read_json`, `bounded_read`, `nonblank`, `positive`, `dict_of` and `same_json` under the same names in both. `read_json` opens the path in the form of `paths::pure_bytes`, as `pathlib` spells it, reads the file once, following links, as UTF-8 and as `json.loads` reads a text, and refuses with `unreadable <path>: <reason>`; a system error's reason is Python's text of the `OSError` for a failed open and for a directory, the spelled path in it written by `repr`, and the reason of a text that is no UTF-8 or no JSON is the Rust reader's own. A failed close replaces a failed read other than a directory's in both. The Rust `read_json` refuses a file of more than 1 GiB (`READ_LIMIT`, the value of `hit_gate::READ_LIMIT`) and a text whose arrays and objects nest deeper than 256 levels (`READ_DEPTH`), a value that a repeated name replaces included, where the Python file reads without a bound of size and refuses nesting at the interpreter's recursion limit. A reservation of the read buffer or of the parse that the allocator refuses is the crash `unreadable <path>: <n> more bytes do not fit in memory` where that sentence itself still finds room, where the Python file raises `MemoryError`. The Rust `read_json` refuses a file that holds a number of more than 999,999,000 bytes (`NUMBER_BYTES`) with `it holds a number of more than 999999000 bytes`: Python 3.9.25's `json.loads` refuses a float token of more than 1,000,000,000 significant or fraction digits and reads an exponent of more than nine significant digits as 1,100,000,000 with its sign, and a token reaches either effect on its value only past that length, so the Python file reads the shorter such tokens that the Rust module refuses. `bounded_read` refuses a directory with the system error `[Errno 21] Is a directory`, where the Python file's text ends in its descriptor's number, any other file that is not regular with `it is no regular file`, and a longer file with `it holds more than <limit> bytes`. `same_json` holds two values equal and of one JSON type at every level, and `NaN` differs from itself. `crates/kestrike-tools/src/verify_receipts/shared_tests.rs` holds the Rust module to the rows of `crates/kestrike-tools/src/verify_receipts/shapes_recorded.json`; the digest case of the row above holds the Python file's texts of these functions. |
| `crates/kestrike-tools/src/verus/command.rs` and `crates/kestrike-tools/src/verus/declaration.rs` | `scripts/judge-verus.py` | The declaration check, `check_declaration` in both, with `OPTIONS` and `PINS` under the same names, its rules in one order and the sentence of each, and `source_names`. The Python file holds no command: it is cut to the functions that `scripts/verify-receipts.py` and `scripts/judge-kani.py` load, and a start of it exits 1 with one line that names the tool. The Rust entry alone holds the argument table (one word and the options `--verus`, `--evidence` and `--revision`, each taking one value, ahead of the word or behind it, where a unique prefix selects an option, `--name=value` is read and the last of a repeated option stands), the words `command`, `identity`, `judge`, `reconcile`, `derive` and `committed`, and the lines and exits of `command`: the declared command, one argument to a line, with exit 0, and for a refused or unreadable declaration nothing on standard output and `judge-verus: <reason>` on standard error with exit 2. Its usage, its help and its refusal of another word list the words it holds. What follows states the entry against the whole script, with its four commands, that the rows were recorded from. The cases of `crates/kestrike-tools/src/verus/command_tests.rs` hold the entry to the rows of `crates/kestrike-tools/src/verus/command_recorded.json`, recorded from the whole script at the commit the document's head names; an edit to a rule the cut file still holds changes both files. The document's head names the commit, the blob ids of both Python files it records from, the release 3.9.25 and the recorder under `command`; a case compares the blob id of `scripts/judge-rc11.py` with that file where it stands in the checkout, so an edit of it fails that case until the rows are recorded again, and while `scripts/judge-verus.py` stands the case requires `scripts/judge-rc11.py` beside it; the case compares the cut `scripts/judge-verus.py` with no blob. The recorder runs with `python3 -I -B` from the top of a clean checkout of the named commit and writes its output outside the checkout. Stated differences: the program's name, the help text, the words behind `unreadable <path>: `, a traceback that the entry gives as one line with exit 1, and the named bound `NESTING` of `crates/kestrike-tools/src/verus/declaration.rs`, 256 levels: the Rust entry refuses a declaration nested deeper with one line and exit 1, where the Python file reads on to the interpreter's recursion limit (994 levels under Python 3.9.25, a level that moves with that limit) and ends there with a traceback and exit 1; where the nesting reaches that band ahead of a fault of the declaration's syntax, the Python file under Python 3.9.25 ends with its recursion error and exit 1 and the Rust entry refuses it under `unreadable <path>: ` with the reader's sentence and exit 2, and a declaration that passes 1,000 levels ahead of its fault ends with exit 1 on both sides. A second difference of verdict: a float token of the declaration of more than 1,000,000,000 fraction digits or significant digits reads the value it spells, where Python's `json.loads` raises `ValueError` and the Python file refuses the declaration under `unreadable <path>: ` with exit 2, and a token within that limit whose exponent holds more than nine significant digits reads the value it spells, where Python 3.9.25's float reader takes such an exponent as 1,100,000,000 with its sign before it subtracts the fraction's digits; the members the checks read admit no float, so the second can change no outcome there. `-h=` is a usage fault with exit 2, where the Python file's parser under Python 3.9 raises `IndexError` and ends with a traceback and exit 1; `--help=` is a usage fault with exit 2 on both sides. The Rust entry's refusals write a code point that Unicode 13.0 leaves unassigned as it is, where the Python file under Python 3.9.25 writes an escape. A top that holds a byte outside UTF-8 shows that byte as U+FFFD in `unreadable <path>: `, where the Python file writes `\udcXX`. A read whose buffer cannot be reserved is the refusal `unreadable <path>: ` with exit 2, and the Rust entry's other allocations (the line-end translation, the reader's values and the texts it copies) end the process where the allocator finds no room, where the Python file raises `MemoryError` and ends with a traceback and exit 1. The Rust entry writes the command as UTF-8 and reads an integer of at most 4,300 digits whatever the interpreter's settings, where the Python file started without `-I` follows `PYTHONIOENCODING`, the locale and `PYTHONINTMAXSTRDIGITS` (read and not run). |
| `crates/kestrike-tools/src/verus/identity.rs` and `crates/kestrike-tools/src/verus/check.rs` | `scripts/judge-verus.py` | `check_identity` is the one rule of this row that the cut Python file still holds; the word `identity` is the Rust arm's alone, and what follows states it against the whole script that the rows were recorded from. The word `identity`: its usage faults `identity needs --evidence`, then `identity needs --verus`, for an option absent or empty. The record, in the Python file's order: the declaration read once and checked; the digest of the directory of the `--verus` path; `binary.path`, `install` (`files` and `sha256`) and `z3_path`, the value of `VERUS_Z3_PATH` or null; only where the digest is the declared `install`, the starts of `<verus> --version` and `<its directory>/z3 --version` and the read of `version.json` there, giving `version` and `platform` (null where the field is absent), `toolchain` (the field up to its first space, the empty text where absent), `z3` (the second output, stripped) and `commit` (the member `commit` of `verus`, null where absent), a field being a line `<spaces><word>: <rest>` of the first output with the later of two standing; the evidence directory made with its parents; `identity.json` with sorted keys and an indent of two, and the three lines of `pins.txt` with `None` for a null, each through the writer `hit_gate::write_receipt` and `write_output` of `scripts/judge-rc11.py`; then the check, and the line `{"identity": "<evidence>/identity.json"}` with exit 0. `check_identity` in both, with its seven checks in one order and the sentence of each: the record is an object; `install` is an object whose `sha256` is the declared pin; `version`, `commit`, `toolchain` and `platform` each equal the pin by Python's `==`; `z3` is a text that opens with `Z3 version <pin> `; `binary.path` is a text that is not empty; it starts with `/`; `z3_path` equals `<directory of binary.path>/z3`. Each start names its program as the path is spelled, searched along the given environment's `PATH` where the name holds no `/`, with the caller's environment and working directory and no time limit. Both digest the install and then start two of its files and read a third by name, so a file changed between the digest and its use is credited under the earlier digest; a case pins it. The cases of `crates/kestrike-tools/src/verus/identity_tests.rs` hold the arm, and those of `crates/kestrike-tools/src/verus/check_tests.rs` hold `check_identity`, to the rows and checks of `crates/kestrike-tools/src/verus/identity_recorded.json`, recorded from the Python file with `scripts/judge-rc11.py` and `scripts/hit-gate.py` beside it; the document's head names the commit, the three blob ids, the release 3.9.25 and the recorder under `command`, and a case compares the blob ids of `scripts/judge-rc11.py` and `scripts/hit-gate.py` with those files of the checkout, and the cut `scripts/judge-verus.py` with no blob. Stated differences: the usage block and the program's name; the words of a system error, with the path behind them; the words behind `unreadable <path>: `; a traceback that the Rust arm gives as one line with exit 1; the writer's refusal, which names the path as `'<path>'` where the Python file writes `PosixPath('<path>')`, the sentence differing in those words alone; a member of the pins' text outside UTF-8 (a `VERUS_Z3_PATH` outside UTF-8, or a `commit` holding a lone surrogate) beside an entry at `pins.txt` that is no regular file, an input that needs both faults together, which the Python file refuses by the writer with exit 2 and the Rust arm ends at the pins' text with exit 1; a SIGCHLD the process ignores, which the Rust arm refuses with exit 2 ahead of its first start and with nothing written, where the Python file records; and the named bound `NESTING` of `crates/kestrike-tools/src/verus/declaration.rs`, 256 levels: the Rust arm refuses a declaration or a `version.json` nested deeper with one line and exit 1, where the Python file reads on to the interpreter's recursion limit (the declaration rows read 993 levels and end at 994 under Python 3.9.25) and ends there with a traceback and exit 1; and a declaration or a `version.json` that opens arrays past the interpreter's recursion limit and never closes them (the rows read 999 levels), which the Python file ends with a traceback and exit 1, where the Rust arm reads a syntax fault and refuses with `unreadable <path>: ` and exit 2. The differences of the install digest in the row of `crates/kestrike-tools/src/install_digest.rs` reach this arm: a digest that fails ends the arm with nothing written, and a digest off the pin writes `identity.json` and `pins.txt` ahead of the refusal. On a target other than Linux the Rust entry refuses `identity` behind its usage faults with `judge-verus: identity needs Linux` and exit 2, reading and writing nothing, where the Python file records; `identity.rs` and its cases build on Linux alone, and `check.rs` with the cases of `crates/kestrike-tools/src/verus/check_tests.rs` on every target. Read and not run: the Rust arm decodes a child's output as UTF-8 whatever the locale; a SIGXFSZ that the process ignores stays ignored in its children; a path outside UTF-8 shows that byte as U+FFFD behind `unreadable `, where the Python file writes `\udcXX`; a fault of the evidence directory's ancestor names the evidence directory, where the Python file names the ancestor; a fault inside the writer reads `--output '<path>' is not written: <step>: <error>`, where the Python file gives the system error of the sibling's name; and a float token of `version.json` of more than 1,000,000,000 digits reads the value it spells, where the Python file refuses it under `unreadable <path>: `; a failed close of the declaration or of `version.json` is ignored by the reader, where the Python file's read refuses it under `unreadable <path>: `; a descriptor this process inherited without close-on-exec reaches each probe, where the Python file's `subprocess` closes every descriptor above 2 in the child (the descriptors the Rust arm opens are close-on-exec); the writer reads the umask through `/proc/thread-self/status`; the install digest's walk bound of 900 levels ends the arm with exit 2, where the Python file digests deeper; a hash thread the process cannot start leaves its files to the calling thread, so the Rust arm digests and writes both files, where the Python file's thread pool raises `RuntimeError` and ends with a traceback, exit 1 and nothing written; a code point that Unicode 13.0 leaves unassigned, in a value a check's sentence or `pins.txt` shows by `repr`, is written as it stands (`Text::repr`), where the Python file writes its escape; the off-Linux refusal, which no build off Linux has run; and a bare `--verus` searched along `PATH` ends at a candidate whose start fails with an error other than `EACCES`, `ENOENT`, `ENOTDIR`, `ESTALE`, `ENODEV` and `ETIMEDOUT` (an `ENOEXEC` or an `ELOOP`, for example), and refuses an overlong entry of `PATH` ahead of its last, where Python's search passes on to the next candidate. |
| `crates/kestrike-tools/src/verus/inventory.rs` | `scripts/judge-verus.py` | The trust inventory's check and the word `reconcile`, under the same names in both (lines 98 to 142 and 309 to 359 of the Python file): `scanned_sources`, every entry under `verification/verus/src` whose name ends in `.rs`, a directory and a link among them, in Python's order of paths (component by component, each by its code points, a byte outside UTF-8 read as its surrogate), then each declared source joined to the top in the order of the sorted names, a name declared twice standing twice; `source_digests`; and `check_inventory`, with the declaration's check first; the inventory an object whose `sources` is an object of strings and whose `rows` is an array of objects with string `item`, `class` and `source` and, where present, a string `text`; the least declared source without a digest and the least digested source no row names; in the order of the names, each digested source a regular file whose SHA-256 is its digest; each row's class one of `verified`, `trusted`, `excluded` and `tested` and its source digested, and a trusted row's `text` occurring exactly once in its source's text, that occurrence the row's span in code points; each escape in a scanned source's comment-blanked text refused unless it lies inside a span of its source and is no strict form; and `check_items` of `crates/kestrike-tools/src/verus/modules.rs` last, each refusal in the same order with the same sentence; and the lines and exits of `reconcile`, which the Rust entry alone holds since the Python file's cut and which the rows record from the whole script, `judge-verus: the trust inventory matches its sources` on standard output with exit 0 for a pass and `judge-verus: <words>` on standard error with exit 2 for a refusal, an operating-system error or a missing key, which `crates/kestrike-tools/src/verus/command.rs` writes. The escape is a match of `ESCAPES`, eight alternatives tried in order at each place, each starting where no word character of Python 3.9 stands ahead and five of them ending where none stands behind; the strict form is a match of `STRICT_FORM` at the escape's start that ends where no word character stands behind; white space is that of Python's `str` patterns. `check_inventory` reads the declaration and the inventory and hands them to `check_held`, which also takes the bytes its caller holds for a joined path: `judge` of `crates/kestrike-tools/src/verus/judgment.rs` gives it the parsed declaration, the inventory it read and the bytes of each declared source it digested, so one read of each serves both. The Rust module reads each joined path once and takes the digest, the quoted text and the scanned text from that read, the declaration's and the inventory's digests from the bytes it parsed, and reads a file reached by two joined paths once for each; it keeps the bytes of a file a later step reads and the digest alone of every other; spans and scanned texts are keyed by the resolved path as each name spells it, a walked path as its bytes decode; a declared or digested name joins the top as a pure path, so an absolute name stands for itself, and a refusal shows the name as written and, for a read, the joined path as the name spells it. The cases of `crates/kestrike-tools/src/verus/inventory_tests.rs` hold the word to the rows of `crates/kestrike-tools/src/verus/inventory_recorded.json`, recorded from the Python file through `reconcile`; the document's head names the commit, the blob ids of `scripts/judge-verus.py` and `scripts/judge-rc11.py` and the recorder, and a case compares the blob id of `scripts/judge-rc11.py` with that script where it stands, and the cut `scripts/judge-verus.py` with no blob. Stated differences: the words of an operating-system error, which the Rust module writes as `<path>: <words> (os error <n>)`; the words behind `unreadable <path>: ` and behind `is not UTF-8: `; a traceback that the Rust module gives as one line with exit 1; a code point Unicode 13.0 leaves unassigned, written as it is where the Python file's `repr` escapes it; the declaration and the inventory refused where an array or an object opens past 256 levels, counted over the text behind the parse as the declaration reader of `crates/kestrike-tools/src/verus/declaration.rs` counts it, so a value a repeated key replaces counts as well, with exit 1, which the Python file reads up to its interpreter's recursion limit; a document nested past that limit whose syntax fault the reader reaches behind the deep value, an unclosed one or a closed one with text behind it, which the Python file ends with a traceback and exit 1 and the Rust module refuses under `unreadable <path>: ` with the reader's words and exit 2 (the rows `deep-*-unclosed-995-levels` and `deep-*-text-behind-995-levels`); directories nested more than 900 deep under `verification/verus/src`, which the Rust module refuses with exit 1 where the Python file lists them; a link under `verification/verus/src` whose target's lookup with links followed fails with an error outside `ENOENT`, `ENOTDIR`, `EBADF` and `ELOOP`, where the Python file's listing raises the first such error its directory order meets and the Rust module looks up each link of its walk in the walk's order and refuses the first under the link's path, both with exit 2 (the row `reads-package-link-past-the-name-limit`, under the letter `l`); and a listing that fails below `verification/verus/src` with an error other than a refused permission, which the Rust module writes with no path; and a code point that Unicode 13.0 leaves unassigned and a later version makes a letter, ahead of a raw string's prefix or a raw identifier's `r#`, which the lexer under the comment blanking reads as part of an identifier where the Python file's lexer reads the raw string or the raw identifier, so a verdict can differ in either direction (the rows `lexer-*`). A kept defect of the Python file: U+200E and U+200F between an escape's tokens are no white space of Python's `str` patterns, so `#[verifier\u200e::external]` passes both (the rows `words-left-to-right-mark-inside-verifier-passes` and `words-right-to-left-mark-inside-axiom-fn-passes`, with the control `words-space-inside-verifier`). A second kept defect: the Python file reads the declaration once and looks its name up again to digest it, so a FIFO's name that a regular file replaces between the two is digested from the replacement; the Rust module does the same where the document it read is no regular file. The Rust module opens a digested file without blocking and, where a write lease refuses that open, opens it again without blocking every 10 ms until the open gives another result, as the Python file's read waits for the lease's break. It lists the package once ahead of the digests, for the files whose bytes it keeps, and again behind the trusted rows for the scan, where the Python file lists it. A digested source that the second listing alone holds is read again for the scan, and its bytes must match the digest the digest step checked, or the scan refuses with `inventory source <name> changed since its digest was reviewed`, where the Python file scans the bytes it reads. The head also names the annotator, which writes the letters of the stated differences. Cases: `cargo test -p kestrike-tools --lib -- verus::inventory`. |
| `crates/kestrike-tools/src/verus/judgment.rs` | `scripts/judge-verus.py` | The judgment of a run's evidence, `judge` in both (lines 362 to 406 of the Python file), with the results pattern `RESULTS` and the reading of a dependency file, `dep_paths` (lines 186 to 193). The steps in one order, each refusal with the same sentence, code and completion: the declaration's check and then `check_identity`; `verus.argv` read as UTF-8 against the declared command, one argument and a line feed each; `verus.exit`, stripped, read as Python's `int` reads it, with 124, 130 and 143 an incomplete run of completion `timeout`; the lines of `verus.txt`, decoded with replacement, split as `str.splitlines` splits and each stripped: a line that opens with `verification results` and is no whole match of `RESULTS` over Python 3.9's decimal digits, then an exit other than 0, a line that opens with `error` or a second number other than the text `0`, then more than one results line, then a first number that differs from the declared count as text, its leading zeros removed; each declared source's digest in the inventory, in the order of the sorted names; the package root in `verus.d` and each declared source in `verus.d` and `cargo.d`; each path of `verus.d` a resolved scanned source, the least other path named; no line of `tree.txt`, read as UTF-8, that opens with `vstd ` or with `verus_`, word characters of Python 3.9 and a space; `pins.txt` read as UTF-8; and `check_inventory`. `dep_paths` decodes the file with replacement, takes each line that holds a `:` and opens with no `#`, and of the text behind the first `:` each part between white space that ends in `.rs`, each joined to its base and resolved as `Path.resolve()` of Python 3.9.23 and later resolves it. Under other names: the Rust `judge` takes the top and the evidence directory as arguments where the Python file reads its `ROOT`, and returns a `Judged`. The Rust module reads each evidence file and the inventory once and gives `check_held` of `crates/kestrike-tools/src/verus/inventory.rs` the bytes of each declared source it digested from a regular file, where the Python file reads the inventory and each declared source again in `check_inventory`. The cases of `crates/kestrike-tools/src/verus/judgment_tests.rs` hold `judge` to the rows of `crates/kestrike-tools/src/verus/judgment_recorded.json`, recorded from the loaded `judge` of the whole script; the document's head names the commit, the blob ids of `scripts/judge-verus.py` and `scripts/judge-rc11.py`, the release 3.9.25 and the recorder, and a case compares the blob id of `scripts/judge-rc11.py` with that script where it stands. Stated differences, each marked in its row: the words behind `the run records no exit code: ` for an operating-system error, for bytes outside UTF-8, for more than 4,300 digits and for a text Python cuts at 200 characters; a code point that Unicode 13.0 leaves unassigned in the quoted exit text or in the quoted `verus.argv`, written as it is where the Python file's `repr` escapes it; `verus.exit` decoded as UTF-8 whatever the locale, where the Python file's `read_text()` decodes the locale's encoding, so under a locale other than UTF-8 the Rust module reads a UTF-8 decimal digit outside ASCII that the Python file refuses, and refuses with code 2 a byte outside UTF-8 that such a locale decodes (ahead of an exit of 124, 130 or 143 that changes code 3 into code 2); a `verus.exit` that is no regular file, which the Rust module refuses with code 2 and `the run records no exit code: verus.exit is not a regular file` where the Python file reads it; a failed close of an evidence file, of a declared source or of the inventory behind a whole read, which the Rust module ignores where the Python file's read raises it; a reason that holds a lone surrogate, as a declared or credited name with U+DCFF gives, which holds the text of its escape where the Python file's reason holds the code point (the row `inventory-a-lone-surrogate-in-a-credited-name`, letter `s`); the words behind `is not UTF-8: ` and behind `unreadable <path>: `; and the classes that pass on, an operating-system error as `Error::Os` with the same errno, a link loop at a resolved path as `Error::Runtime` and a NUL in a dependency name as `Error::Value` with the words `embedded null byte`. Cases: `cargo test -p kestrike-tools --lib -- verus::judgment`. |
| `crates/kestrike-tools/src/verus/modules.rs` | `scripts/judge-verus.py` | The package root's module map and the check of the credited names, under the same names in both (lines 196 to 257 of the Python file): `module_files`, with the root read item by item from its masked literals as `ROOT_ITEM` reads it (white space, then an attribute with no bracket outside a literal or `pub mod <name>;`), an attribute whose masked text holds a `'` and an inner attribute that names `path`, `cfg` or `cfg_attr` refusing the root, an outer attribute kept for the next module, the module's one `path = "<value>"` attribute (a value with no quote, backslash or line feed) or else the candidates `<name>.rs` and `<name>/mod.rs` under `verification/verus/src`, each resolved, the candidate among the sources or else the first, and each refusal in the same order with the same sentence; and `check_items`, with each key of `tests` in its order, the text ahead of its first `::` a module of the map, that module's file among the sources, and the text behind it an identifier that follows `fn` and white space and stands ahead of optional white space and `(` or `<`, with no word character directly ahead of `fn`. In the Rust module's own patterns and checks, a word character and white space are those of Python 3.9's `str` patterns. The Rust module takes the top and the sources from its caller. Stated differences: the words behind `does not resolve: ` for a link loop are the interpreter's in the Python file and those of `crates/kestrike-tools/src/paths.rs` in the Rust module, for a path value and for a default candidate alike; the Rust module resolves the root and each path value through `resolved` of `crates/kestrike-tools/src/genmc/evidence.rs` and refuses a NUL with the same words as the Python file, `embedded null byte`; a looping root is a `RuntimeError` outside the refusals in the Python file and an `Error::Runtime` in the Rust module; a code point that the crate's word class counts and Python 3.9's does not, as U+0870 (assigned after Unicode 13.0), directly ahead of a raw literal's prefix makes the two lexers read the literal apart: ahead of `r"` the Python file's lexer reads a raw string and the lexer of `crates/kestrike-tools/src/rust_text.rs` an identifier and a cooked string (row `map-later-letter-ahead-of-a-raw-prefix`), and ahead of `r#r"` the Python file's lexer reads a raw identifier and a cooked string and the crate's lexer a raw string at the later `r` (row `map-later-letter-ahead-of-a-raw-identifier`), so the map and the check can differ either way; a refusal whose words hold a lone surrogate, from a credited name or from a path byte outside UTF-8, holds the code point in the Python file and its backslash escape in the Rust module, equal byte for byte on a UTF-8 standard error under Python's `backslashreplace` and different as the returned reason's data, as a JSON writer would show; the rows are recorded in UTF-8 mode, where the Python file encodes each module name and path value as its UTF-8 bytes as the Rust module does, and under another file system encoding the Python file can refuse a candidate outside ASCII as not resolving or find it outside the scanned sources where the Rust module maps and credits it (recorded by no row); links nested close to 993 deep, which the Rust module follows, can pass the interpreter's recursion limit in the Python file, which then refuses a candidate as not resolving and ends with a traceback at the root (inferred from the two resolvers, recorded by no row). The Rust module joins a relative top to the working directory before it resolves, as `Path.resolve()` does. The scanned sources are keyed by each resolved path's text, as `Text::from_os` decodes a path read from the file system and as the declaration spells a declared name, so `//x` and `/x` stay two keys and a declared name spelled with surrogate escapes stays apart from its decoded spelling, as two `Path` values of the Python file do. The rows stand in `crates/kestrike-tools/src/verus/modules_recorded.json`, whose head names the commit, both script blobs, the release 3.9.25 and the recorder's text under `recorder`; `each_recorded_script_is_the_checkout_s_script_while_it_stands` of `crates/kestrike-tools/src/verus/modules_tests.rs` fails where `scripts/judge-rc11.py` stands at another blob, or `scripts/judge-verus.py` stands without `scripts/judge-rc11.py`, until the rows are recorded again; the cut `scripts/judge-verus.py` is compared with no blob, so an editor of its `module_files` or `check_items` reads the Rust module. Cases: `cargo test -p kestrike-tools --lib -- verus::modules`. |
| `crates/kestrike-tools/src/verus/receipt.rs` | `scripts/judge-verus.py` | The report and the receipt of a judgment, under the same names in both (lines 116 to 118 and 409 to 467 of the Python file): `committed`, the declaration, the inventory and the scanned sources, each as its text under the top, a declared name that encodes to no bytes among them; `inputs`, the SHA-256 of each of the nine evidence names that is a regular file, then of `scripts/test-inventory.json`, `scripts/test-registry.json`, `verification/obligations.json` and the committed files by their paths relative to the top, where a credited run ends at a file that cannot be read or lies outside the top and a refused run leaves such a file out, with a file whose resolved path lies outside the top, and takes the declaration and the inventory alone as the committed files where the declaration cannot be read; `receipt`, with its members and their values, `tool.provenance` the lines of `pins.txt` decoded with replacement and stripped, none where the file is absent, `executed` the judgment's items for a credited run and none otherwise, and `ci` the three `GITHUB_` variables or null; and `derive`, which turns an operating-system error or a missing key into code 2 with `unreadable evidence: <words>` and returns the report (`code`, `verdict`, `credited`, `reason`, `results`) with the receipt. The Rust module's `judged` is the word `judge`, which the Python file held as `run_judge` until its cut: the revision is `--revision` or, where that is absent or empty, the commit `HEAD` names under the top, null where Git gives none; it writes `report.json`, puts the digest of the bytes it reads back from the saved `report.json` into the receipt's `inputs`, writes `receipt.json`, each through `hit_gate::write_receipt` as indented JSON with sorted keys, prints the report as one line with sorted keys and returns its code. The words `derive` and `committed` of the Rust entry print what the two functions return, `derive` as one object with the keys `report` and `receipt` at exit 0 whatever the report's code. `scripts/verify-receipts.py` loads the Python file's `derive` and `committed` and applies them to the evidence it credits, so an edit of a rule of this row changes both files. The cases of `crates/kestrike-tools/src/verus/receipt_tests.rs` hold the Rust module by assertions on the receipt's members, the inputs' rule and each word's end over trees of the judgment's recorded rows; they read no Python file, so an editor of the Python file reads the Rust module. Stated differences: an `identity.json` nested past the named bound `NESTING`, 256 levels, is code 2 with `malformed evidence: <words>` in the Rust module's words, where the Python file gives that sentence from the interpreter's recursion limit on, and a declaration nested past that bound ends `judge` and `derive` with one line on standard error and exit 1, neither document written, where the Python file reads on to that limit; a failed close behind a whole read of an evidence or a committed file is ignored, where the Python file's read raises it; the word `judge` is built on Linux alone and refuses with `judge needs Linux` and exit 2 elsewhere; the words behind `unreadable evidence: `; a reason that holds a lone surrogate, as a credited name `proof::` and U+DCFF gives, stands in the report, on standard output and in the receipt's `detail` and `selection.reason` as the text of its escape (`proof::\\udcff` in the JSON), where the Python file's JSON holds the escape of the code point (`proof::\udcff`), standard error being equal (the case `a_lone_surrogate_in_a_reason_is_written_as_its_escape_s_text`); a failed read of a bound or committed file of a credited run names the file ahead of the system's words; Git starts with `GIT_NO_REPLACE_OBJECTS=1` behind a refusal of an ignored SIGCHLD; the Rust module decodes Git's two streams as UTF-8 whatever the locale and the Python file decodes them strictly in the locale's encoding, UTF-8 under the rows' locale; and an error class the Python file ends as a traceback ends the Rust entry as one line with exit 1. Cases: `cargo test -p kestrike-tools --lib -- verus::receipt`. |
| `crates/kestrike-tools/tests/genmc_declaration/` | `scripts/test-judge-genmc.py` | Two cases of the GenMC self-test, each under its name without `test_` and with the same assertions on the same inputs: `every_binding_entry_holds_and_each_of_its_mutants_drifts` and `an_unbound_strength_a_wrong_kind_or_a_production_file_outside_the_transcribed_list_drifts`. The cases `each_case_agrees_with_the_litmus_tests_it_names`, `the_cutoff_control_is_the_production_entry_with_the_cutoff_read_first` and `every_declared_check_is_one_live_invocation_of_its_kernel` stand in the Rust directory alone, and so does the carriage return case of `crates/kestrike-tools/tests/genmc_declaration/transcription.rs`, its refusal through `judge` held by the rows `carriage-return-*` of `crates/kestrike-tools/src/genmc/judgment_recorded.json`, and the count of 2 over a raw text with a lone carriage return held by `a_raw_text_with_a_lone_carriage_return_counts_the_commented_load_as_code` of `crates/kestrike-tools/src/genmc/transcription_tests.rs`. The table of binding mutants, `MUTANTS` in the Python file and `mutants.json` of the case directory, whose head names the commit, the blobs and the program that wrote it from the Python table; the text each kind of drift puts into its line, `SYMPTOM` in both; and `mutated` in both. No case compares the two; an edit of a mutant is made in both, committed, and the document is written again by its program from that commit: with `P` the document's `recorder.program`, run `python3 -I -B -X pycache_prefix="$(mktemp -d)" -c "$P" <commit> "$P" > crates/kestrike-tools/tests/genmc_declaration/mutants.json` from the checkout's top. |
| `crates/kestrike-tools/tests/rust_lane_checkers/kani/` | `scripts/judge-kani.py` | The fixture expands harness names from the declaration, sorts the selected names, and starts a new batch when the next harness's weight exceeds the remaining budget. A single batch uses unnumbered evidence names; multiple batches use names indexed from one. `the_kani_lane_runs_each_batch_in_order_in_its_own_process_and_records_it` compares the plan and evidence names with the lane's actual invocations and records. |
| `crates/kestrike-tools/tests/rust_lane_text.rs` | `scripts/rust-lane.sh` | `measured_run` and `measured_comment` read the `<LANE>_MEASURED_SECONDS` declaration and the comments directly above it. `tlc_allowance` multiplies the factor of the TLC lane's `allowance` line by the declared measure. The cases of `crates/kestrike-tools/tests/rust_lane_checkers/tlc.rs` read the allowance and comments. |
| `crates/kestrike/src/bind/fixture.rs` | `scripts/rust-lane.sh` | The variable `KESTRIKE_REPLAY_TOOLS` and the words of a start through it: the function `quint` of the lane script sets the variable to the one binary its fresh build leaves, `<directory>/<host>/debug/kestrike-tools`, and `tools` of the Rust module reads it and starts that binary as `<binary> <top> <tool> <arguments>`, with the checkout's canonical top ahead of the tool's name, as the launcher starts it. A name that differs between the two leaves the replay tests on the launcher's shared build. `the_runner_takes_the_lanes_own_tools_build_over_an_inherited_one` in `crates/kestrike-tools/tests/rust_lane_quint.rs` holds the lane's side under stand-ins; `a_writer_starts_as_the_binary_the_variable_names_from_the_checkout_s_top` in `crates/kestrike/src/failover/detect_route_replay_tests.rs` starts a writer under the variable in a child process and reads the stand-in binary's record of its words and working directory; `a_tools_start_runs_the_named_binary_on_the_checkout_and_the_launcher_where_none_is_named` in `crates/kestrike/src/bind/fixture_tests.rs` holds the words of both starts. |
| `crates/kestrike/src/bind/identity.rs` | `crates/kestrike-tools/src/fis_controller/mappings.rs` | The kinds and PCI pairs whose serial is the volume id: the rows of `IDENTITIES` whose serial rule is `VolumeId`, `ebs` and `hdd` on the EBS controller `1d0f:8061`, are the pairs of `VOLUME_ID_BINDINGS` in the reader's module, where the constant stays private. The two agree on the shared table `crates/kestrike/src/bind/volume_id_bindings.json`, which a test of each crate reads: `the_volume_id_rows_are_the_recorded_kinds_and_pci_pairs` in `crates/kestrike/src/bind/kind_tests.rs` compares the rows, as the mappings file spells them, with the table, and `the_admitted_bindings_are_the_binder_s_recorded_volume_id_pairs` in `crates/kestrike-tools/src/fis_controller/mappings_tests.rs` compares the constant with it. |

For burst, escrow, gate, grace, lookup, marklog, reclaim, register, settle and watchdog, the family
files under `crates/kestrike-tools/src/quint_check/` take checked runs from `RECIPES` by position.
Their tests compare each run's name and recipe with the frozen rows. A change to an observed name
or order fails the comparison. `crates/kestrike-tools/tests/fixture_writers.rs` compares the traces
each writer produces with the committed traces. The recordings preserve the source values and
provenance of the reference runner. When the witness declarations of grace, lookup, reclaim,
register or report change, check and refresh that family's names recording against the model.

The fill and put writers take their shared recipes from their family declarations in
`crates/kestrike-tools/src/quint_check/fill.rs` and `crates/kestrike-tools/src/quint_check/put.rs`.
The fill writer takes both checked runs. The put writer takes `successor` and `failed_header`;
its `published` trace extends `put-run-published` by one `data(1)` action. The two families' Rust
cases bind the recorded rows to both family modules and both models by Git blob ID.

Of the read family's nine checked runs a trace records the recipe of three, `read-run-complete`, `read-run-failed-ahead` and
`read-deep-run-complete`, each through one constant that the family's row and the writer's table name; the
traces of the other six hold further actions. Four of those are deep runs whose trace's recipe is the run's
recipe and then further actions, `read-deep-run-handed-full`, `read-deep-run-cancel-full`,
`read-deep-run-failed-ahead` and `read-deep-run-kept-failed-ahead`: the case
`each_deep_trace_that_extends_a_checked_run_starts_with_the_runs_recipe` of
`crates/kestrike-tools/src/quint_check/read_tests.rs` fails where such a trace's recipe in the writer's table
does not start with its run's. No case compares the other two, `read-run-ahead-first` and
`read-run-cancel-two-out`. `crates/kestrike-tools/tests/fixture_writers.rs` compares both read variants with
their committed traces.

The writers `extent_fixtures`, `pool_fixtures` and `visit_fixtures` read their checked runs from their
families' `RUNS` tables. Their recorded cases pin each family module and its model.
`crates/kestrike-tools/tests/fixture_writers.rs` compares each of their 30 traces with the committed bytes.

The binder, detect and route tests compare cases, argv and input texts with `binder_recorded.json`,
`detect_recorded.json` and `route_recorded.json`. The binder writer, `binder_fixtures`, takes its recipes
from `fixture_recipes` of `crates/kestrike-tools/src/quint_check/binder.rs`. The binder case
`binder-campaign` runs the recipe of the trace `campaign`. The detect and route writers,
`detect_route_fixtures` and `detect_witness_fixtures`, take their recipes from `fixture_recipes` and
`witness_recipes` of `crates/kestrike-tools/src/quint_check/detect_route.rs`.

The read and detect writers share one argument reader. It keeps the read writer's optional `--deep`
flag after `--output` in the usage and the detect and route writer's required `--family` choice before
it. The shared writer uses the trace's step count to check the returned states and uses `Trace::declared`
for callers that give Quint a separate `--max-steps` bound.

## What a port keeps

For the same inputs a tool returns the script's exit code and writes the script's bytes: every file, and
on each stream every line the script's own source composes. A port keeps the script's behavior, a defect
included; its test asserts that behavior and the defect is reported for a fix after the port.

A tool composes its own text where the Python interpreter composed the script's:

- An argument parser's usage block and help text, and the program name. The words after `error:` stay.
- The message and the class name of an exception. A traceback becomes one line `<tool>: <message>` with
  the script's exit code.

The pull request of each port lists every such place, and every other difference its side-by-side run
found.

A tool also runs where the Python interpreter ran the script without a standard stream or ended ahead
of the script's first line. Two such starts are measured, under Python 3.9. With descriptor 1 or 2
closed at the process's start, the interpreter runs the script with that stream absent, and the
script's text for it goes to the other stream or nowhere; the Rust runtime opens a closed descriptor 0,
1 or 2 on the null device, so the tool writes that text there and returns its ordinary exit. With
descriptor 0, 1 or 2 on a directory, the interpreter ends with exit 1 ahead of the script's first line;
the tool runs, and its write to that stream fails with `EBADF`. The commands of the acceptance judge, the
hit gate, the measurement frame, the recovery packages and the sizing worksheet, which were measured, return 120
where they write that stream and their ordinary exit where they do not.

A tool asks a path's status through the standard library, whose call is `statx` where the kernel provides it. That call mounts an idle automount point at the path's last name, links followed, where the script's `stat` reads the status of the automount point itself. A mount that fails gives the status call an error, and the tool treats it as it treats that error at any other path.

A Rust judge's `judge_sha256` is the SHA-256 that the build script computed over the judge's own
production source files, the files of `src/<judge>/`, and compiled into the binary, so it is equal on every
host for one commit's files and changes only when one of those files, or the set the build script
hashes, does; it covers neither another
judge's module, the shared modules at the crate's root, a tool's root, the dependencies Cargo resolved,
the toolchain nor the built image. The judges are `acceptance`, `hardware_lane`, `hit_gate`,
`judge_quint`, `measurement_frame`, `readiness`, `recovery_packages`, `scan_barriers`, `scan_tag_compare`, `selector`,
`sizing_worksheet` and `tla_check`;
the build script hashes `test_run`, the source of the tool `reproduce-test`, the same way, and a readiness
receipt names that digest under `reproduce-test` among its owning judges;
`judges::digest` of `crates/kestrike-tools/src/judges.rs` gives a judge's digest by its name, and
`LC_ALL=C sha256sum <the paths judges::files gives, in its order> | sha256sum` in `crates/kestrike-tools`
prints it again, followed by two spaces and `-`. A file of a judge's directory that test code alone reads carries one of four left-out
names (an ending `_tests.rs`, `_support.rs` or `_recorded.json`, or a `.json` name that begins with
`recorded`) or stands on the build script's list `TEST_ONLY`, which `judges::TEST_ONLY` gives; a production file with such a name, or
with an ending other than `.rs` and `.json`, stands on `PRODUCTION`; and the case
`judge_digests::the_hashed_set_is_the_production_set` names a file that stands on the wrong side. The
build stops with the path where `src` or a judge's directory is a link or no directory, a link whose
target is a valid judge's tree included; the two cases that read the checkout name that path too, on a
test build made before the link. The build also stops with the path on a link or
another entry of a judge's directory that is neither a regular file nor a directory, on an entry of either
list that names no regular file of a judge's directory, on an
entry of `TEST_ONLY` that the name rule leaves out or of `PRODUCTION` that it hashes, on a judge with no
hashed file, and on a hashed path that is no UTF-8 or holds a backslash or a line feed, which `sha256sum`
escapes, a carriage return, which splits the line a reader compares, or trailing whitespace, which Cargo
trims from a watched path, so the watch line would name another file: the message quotes the path and
asks for a rename. The tool `gameday-judge` is named
by the SHA-256 of its running image under `owning_judges_sha256`, a form these digests leave as it
stands.

## The bounded start

```sh
bash scripts/tool.sh bounded-start --seconds <n> --bytes <n> -- <tool> [argument ...]
```

The tool starts `<tool>` of its own binary and ports no script, so its name follows no script's stem.
Its program is the link `/proc/self/exe`, the image the supervisor runs, followed by the top level, the
tool's name and its arguments, so a start judges with the supervisor's own build where the file at its
path was replaced or removed. `--seconds` and `--bytes` are read as the crate's integer reads a number,
as Python's `int` reads one; `--seconds` is a whole number of seconds. The child's standard input is the
null device and its standard output and standard error are pipes to the supervisor. The child leads a
session of its own, keeps the supervisor's environment, working directory and resource limits, the
address-space limit among them, and holds descriptors 0, 1 and 2 alone: every descriptor above 2 is
marked close-on-exec ahead of its `execve` through `close_range`, which needs Linux 5.11; a start
that fails with `ENOSYS`, `EINVAL` or `EPERM` names that call in its reason.

The ends:

- `-h` or `--help`: the usage on standard output, exit 0, no start.
- A usage fault (a missing `--seconds`, `--bytes` or tool name, a word ahead of `--`, a value the
  integer reader refuses): the crate's usage refusal on standard error, exit 2, no start.
- A clean end: the leader exited, both streams reached their end, standard output holds at most
  `--bytes` bytes, standard error is empty or one line of at most 4,096 bytes with its line feed (a last
  line without a line feed passes as it stands), and a reading of the leader's state saw that end
  complete. The supervisor reads the leader's state at most 20 ms apart and once more when the
  clock reads the limit, so an end that a reading sees complete is clean whatever the clock reads
  then. The tool can run past the limit by the wait's own pauses, about 2 ms (the poll's timeout is
  rounded up to whole milliseconds, so a remainder under a millisecond waits one, and a pause of up
  to 1 ms between two readings can pass the limit), and by the scheduler's delay. A reader thread
  for each stream reads the tool's output, so a read that the kernel holds behind a stalled
  writer, as one that sits in `splice` from an empty socket into the pipe, delays no reading of
  the clock and no stop. The supervisor writes that
  line to its standard error, then the tool's standard output whole to its own, and exits with the
  tool's exit code, whatever it is.
- Every other end behind a start writes nothing to standard output and one line
  `bounded-start: <reason>` of at most 4,096 bytes to standard error, and exits 125: the limit passed;
  standard output passed `--bytes`;
  standard error held a byte behind its first line feed or a 4,097th byte; the leader exited while a
  process it started holds a stream open; the leader exited and a stream whose pipe reports no
  writer was not read to its end within 10 seconds; a read, a poll, a count or the wait failed; a reader
  thread panicked, or did not end within 10 seconds behind the stop; the supervisor's standard
  input polled readable, at its end or with a byte, at any poll up to the leader's exit, also behind
  the end of both streams; the tool was ended by a signal; the supervisor took
  SIGHUP, SIGINT or SIGTERM up to the stop's return; another waiter reaped the leader, behind which
  the supervisor sends no signal and the reason says that the session may still run.
- A write of a clean end that fails exits 125. Behind an empty standard error the supervisor writes
  its one line. Behind the tool's own line it writes no further line, so standard error then holds
  the tool's line, or a part of it, and standard output can hold a part of the tool's output: exit
  125 without the prefix is this end or a tool's own 125.
- Refusals ahead of any start, each one line and exit 125: an ignored SIGCHLD or one with
  `SA_NOCLDWAIT`; a SIGXFSZ that cannot be caught; a `--seconds` that is
  not above zero, or that the monotonic clock cannot add to its reading; a `--bytes` below zero, or of
  `isize::MAX` or more, which no capture holds; a tool
  named `bounded-start`; a capture whose buffers or wake socket cannot be made; a pipe for the
  tool's output that cannot be made, or a reader thread or the thread that closes the write
  ends that cannot start, all ahead of the
  spawn; a signal the supervisor took
  ahead of the start (`took signal <n>`); a probe of the group stop that does not show the host's
  support. For the probe the supervisor forks a child whose only call is `_exit`, asks by the
  child's id until it has ended, opens a process descriptor on it and makes through that
  descriptor the wait the group stop makes first (`waitid` with `WEXITED | WNOWAIT | WNOHANG`).
  Only the answer that the child has ended passes. A fork, an open or a wait that fails refuses
  with its error, whatever the error, and a wait that returns `EINTR` 32 times in a row is a
  failed wait; the answer `ECHILD`, which the group stop would read as a
  reap by another waiter and behind which it signals nothing, refuses, and so do the answer of a
  running child and a child that another waiter reaped. A child that has not ended within 10
  seconds is sent SIGKILL and refuses the start, and so is a child whose wait by its id fails. The
  supervisor then reaps the child on every path under one bound of 10 seconds: by `waitpid`, and
  behind a `waitpid` error other than `ECHILD`, or behind 32 calls that return `EINTR`, by a
  consuming `waitid` on the child's id, which it asks again until that bound while the child has
  no end to collect. A `waitpid` that fails refuses the start with its own words, since the stop
  reaps its leader the same way; a child still unreaped at the bound is named behind them.
  Further refusals: a start that failed, as for a
  program path that names no file; a standard input that polls readable ahead of the start, as the
  null device, a
  pipe at its end, a pipe that holds a byte and a closed descriptor 0, which the Rust runtime opens on
  the null device, do. The look at standard input and at the signal record comes last, behind the
  probe and the command's preparation and directly ahead of the spawn, and bounds the refusal
  with no start: a close, a byte or a signal behind it stops the tool at the wait's first turn,
  except where the spawn itself returns behind the limit: the wait then returns at the limit
  before it looks at standard input, and the line names the limit, or a signal, which the end
  reads from the signal record itself.

Between two readings of the leader's state, at most 20 ms apart, the supervisor waits in `poll` on
its standard input and on the socket through which a reader thread reports, and returns to the
leader at once when a stream reaches its end or the clock reads the limit. One reader thread for
each stream, started ahead of the spawn on a pipe the supervisor makes, with SIGHUP, SIGINT and
SIGTERM blocked, waits in `poll` on
its pipe and reads it as its bytes arrive, up to 32 reads between two looks at the start's end.
The supervisor's own thread reads neither pipe: a read, a count and the last close of a pipe each
wait for the pipe's lock, which
a writer holds while the kernel copies into the pipe, and a poll does not. Behind the leader's
exit, a pipe whose read end does not report `POLLHUP` still has a writer, which ends the start as
a held stream, and so does a stream that reached its end earlier and whose pipe then holds a byte
or a writer again; the supervisor's thread and the pipe's reader each make that poll, the reader
ahead of every batch of reads. A pipe that reports `POLLHUP` is read to its end: the reader takes
the count of bytes the pipe holds directly ahead of its first such poll and keeps at most that
many bytes, and a read that returns a byte past
that count, or `WouldBlock` while the pipe is open and empty, shows a writer that reopened the
pipe, which ends the start as a held stream too, unless the counted bytes themselves pass the
stream's bound or the same
watch records a cut (the requester's close or byte, or the other stream's bound), whose reason
stands. A writer that came and left ahead of the count is beyond the count's reach. The wait for
both streams' end behind the exit runs outside the limit and lasts at most
10 seconds from the reading that found the exit; at that bound the start ends with a reason that
names the unread stream, and an end that both readers have reported when a turn of that wait
looks is clean whatever the clock reads then. The limit, the
requester's end and a signal take effect once
the spawn has returned: the time the kernel takes to start the program counts toward the limit and
is watched by nothing.

At every end behind a start, the clean one included, the supervisor stops the leader's process group
through `stop_group` of `crates/kestrike-tools/src/process.rs` while it holds the leader unreaped as its
only waiter: SIGTERM and SIGKILL to the group with no grace between them, then a reap within 10
seconds. At a clean end the group holds no process but a descendant that stayed in it behind closed
streams, and that descendant ends with the group where the supervisor may signal it. A descendant in a group or a session of its own is
outside the stop, and so is a member of the group that the supervisor may not signal, as a
set-user-ID program it started: the leader's reap shows the leader's end alone, so a requester
starts through the supervisor only tools that keep its credentials. The supervisor signals nothing else, waits for no stream's end behind the kill, and
sends nothing behind the reap. A stop that fails or a leader still unreaped behind the reap's 10
seconds is named in the reason, which then says that the session may still run. Once the end is
decided and ahead of the stop, the supervisor tells its readers to end, so they keep no byte read
behind the decision, and behind the stop it joins them. A reader in `poll` wakes at once. A reader
inside a read, a count or the last close of its pipe that the kernel holds returns
when the writer that holds the pipe's lock ends, as it does with the group; where a writer
outside the stop holds the lock, the supervisor waits 10 seconds for both readers, leaves each
unfinished thread and names it in the reason: a start that leaves a reader thread behind exits
125, also where the tool exited by itself with both streams whole. The supervisor's own copies of
the pipes' write ends are closed by a thread of their own, started ahead of the spawn; the wait
for both streams' end waits for it first, and the join names it like a reader where it has not
ended. The line is written inside the
bounds. The kernel completes the supervisor's exit, and with it the end of its standard output
and standard error, only once that reader's call has returned, which is when the writer outside
the stop lets the pipe go: no process that holds a descriptor of such a pipe can finish its last
close or its exit before that.

The exit 125 is one that no constant of the crate and no launcher returns; a tool that passes a child's
status on can, and the prefix `bounded-start: ` tells the two apart. A tool whose own one line opens
with that prefix beside its own exit 125 reads as the supervisor's.

Behind the stop the supervisor sets each of SIGHUP, SIGINT and SIGTERM whose handler it installed
back to its default action and then writes its report; a signal ignored at its start stays
ignored. A signal its handlers recorded up to that reset turns a clean end into the line
`bounded-start: took signal <n>` with exit 125, and a reset that fails turns it into the line
`bounded-start: the signal handlers cannot be reset: <error>` with exit 125. One of the three at its
default action that arrives during the writes ends the supervisor by that signal, with what it had
written, unless the supervisor is the first process of a PID namespace, whose kernel drops a signal
at its default action; the stop of the tool's group has returned by then.

The requester's contract. The requester holds the write end of the supervisor's standard input alone,
makes it behind any fork of its own and closes it only behind its read, and writes nothing to it: a
close of that end, the requester's death among them, or a byte through it ends the start. Python's
`communicate` closes standard input first and so ends the start. The requester reads standard output to
its end and then the line of standard error, which fits a pipe's buffer, and reads a refusal of the
tool from exit 125 together with the prefix. A requester that holds a deadline counts the limit,
three waits of up to 10 seconds each (the wait for both streams' end behind the tool's exit, the
wait for the leader's reap behind the stop's kill, and the wait for a reader thread behind the
stop), the supervisor's start and its
writes, which run outside the limit; through
`scripts/tool.sh` also the launcher's build and its wait on Cargo's lock, which stand ahead of the
supervisor's count and have no bound. Where the line names a reader thread left behind, the
supervisor's exit and the end of its streams wait for a process outside the stop, so a requester
takes that line, or its own deadline, as the end and ends the supervisor itself. A supervisor ended by a signal it does not handle and whose
default action ends a process, SIGKILL and SIGQUIT among them, leaves the tool's
session to run until a write of the tool to its closed pipe fails, where the tool ends as it ends at
a failed write.

## The TLC runner

`bash scripts/tool.sh tla-check --jar <jar>` runs the finite TLC suite on Linux. The caller supplies
trusted checkout and evidence paths. `--workers`, `--case`, `--tier` and `--output` select the run.
The runner prints the evidence directory first, retains model and configuration copies and logs,
and writes `results.json` when it finishes. It exits 0 on success, 1 for a failed run, 2 for a usage error,
120 if a standard-stream write fails, and 130 or 143 on a caught interrupt or termination. A run
interrupted before the evidence line has no `results.json`.

On supported Unix hosts, `profiles` prints ordered profile names and `cases` prints case names and outcomes in declaration
order. `properties <name.tla>` reports the properties of a model that completing, unmutated cases
check, after removing configuration rebindings. It hashes the bytes it parses. An unreadable model
or base produces an `unreadable` document. Each document is one JSON line; usage and evaluation
errors leave a line on standard error. Receipt admission starts the document through the launcher.
For a pre-push tip the launcher builds in the guarded Cargo directory while the hook holds its lock.
TLC credit and TLC rejudgment use a fresh build. The verifier waits on the document's direct child
on Linux and macOS, bounds its wait and reads, and signals that child alone on expiry. A process the
launcher started may continue. A fresh-build timeout names the retained build directory in the
lane-local refusal.

## The TLC judge

```sh
bash scripts/tool.sh judge-tlc identity --java <java> --jar <jar> --evidence <directory>
bash scripts/tool.sh judge-tlc judge --profile pr|scheduled --evidence <directory> [--revision <sha>]
bash scripts/tool.sh judge-tlc pins --evidence <directory>
bash scripts/tool.sh judge-tlc derive --profile pr|scheduled --evidence <directory> --revision <sha>
bash scripts/tool.sh judge-tlc profile-cases --profile pr|scheduled
bash scripts/tool.sh judge-tlc model-files
```

The tool `judge-tlc` pins the TLC installation of a `tlc` lane run and credits a profile of TLA+ cases
only where the runner reached every declared outcome; its library is
`crates/kestrike-tools/src/judge_tlc/`. The registry is `verification/tlc/expected.json` and the
models are the files of `tla/`, both under the top.

- `identity` records `java -version`, the digest of the JDK tree two levels above the resolved `--java`,
  the jar's digest and manifest version, each `.tla` and `.cfg` digest, and the compiled `tla_check`
  source digest in `identity.json` and
  `pins.txt` of the evidence directory, which it makes with its parents. `java -version` has 60
  seconds to end; the jar is read once, up to 256 MiB.
- `judge` checks the identity record, the static contract of the registry against the runner's cases and
  the models, the lane's recorded command, its output's first line, its exit and each case's result,
  retained inputs and logs, and writes `report.json`, then `receipt.json`, which binds the report's
  digest. It prints the report on one line and its reason, where it has one, on standard error, and
  exits with the report's code: 0 credited, 1 an outcome mismatch, 2 a tool failure or drift, 3
  incomplete. Without `--revision` it starts `git -C <top> rev-parse HEAD`, which has 60 seconds to end.
- `pins` prints the registry entry of each case of a run that the judgment credits under the profile
  `tlc.argv` names, with the comparisons with the registry's `cases` map left out; a refused run prints
  nothing and exits with the refusal's code.
- `derive` prints `{"report": ..., "receipt": ...}` on one line with sorted keys, judged away from the
  lane's host, writes no file and exits 0 whatever the report's code. `profile-cases` prints the names
  of a profile's cases in name order, and `model-files` the model, configuration and runner
  source paths the receipt binds, relative to the top. These two commands print JSON arrays. The
  receipt verifier reads one JSON document from each of the three commands.

A usage fault writes the usage block and a line `judge-tlc: error: <words>` and ends with exit 2. `judge`
and `pins` end a refused run with the refusal's code, 1, 2 or 3, and one line that opens `judge-tlc: `;
`identity`, `derive`, `profile-cases` and `model-files` end a refusal with exit 2 and that line, and an
error outside a word's refusal classes ends with exit 1. At exit 0 standard error is empty, and a failed
write of a standard stream ends with 120. `identity`, and `judge` without `--revision`, refuse with exit
2 ahead of the child's start where SIGCHLD is ignored or set with `SA_NOCLDWAIT`. `pins` refuses where
`tlc.argv` differs between the read that names the profile and the judgment's read. Each JSON file is
read once up to 1 GiB and refused where it nests deeper than 256 levels. The tool trusts the directory
`--evidence` names and the paths `--java` and `--jar` name, which it reads and writes by name; each file
it judges under the evidence directory opens with no link followed below that directory.

## The research-artifact scan

```sh
bash scripts/tool.sh scan-research-artifacts [--head REV]
```

The tool judges the tree of one commit, `HEAD` by default, through Git. Git finds the repository from
the caller's working directory and Git environment (`GIT_DIR` and `GIT_WORK_TREE` among it), so a
subdirectory of a checkout scans that checkout. The rules judge the committed tree, which the tool
reads from its top: `git grep` takes the commit ahead of `--` and the pathspec `:(top)`, with
`--full-name` and `--no-literal-pathspecs`. The verdict is the same from every directory of the
checkout, under a work tree above the checkout, as `GIT_WORK_TREE` or `core.worktree` can name one,
under a work tree that names no directory, under `GIT_LITERAL_PATHSPECS`, and beside an entry of the
work tree named as the commit's full id. With `GIT_GLOB_PATHSPECS` and `GIT_NOGLOB_PATHSPECS` both
set, Git refuses every pathspec, `git grep` ends 128, and the scan ends with exit 2 and no refusal
line. The state of the local checkout can also keep Git from
giving a verdict: with `submodule.recurse` set to a
value Git reads as true (`true`, `yes`, `on` or a number other than 0), an
active submodule whose local repository lacks the commit its gitlink records makes `git grep` fail,
which ends the scan with exit 2 and no refusal line. The tool's reference is the script
scan-research-artifacts.py of the repository's history at commit
`bf8ea9e1247f7548fc778c7f113e413e5f9017a5`, which no file of the tree holds, so the tool has no row in
[Rules held twice](#rules-held-twice). It refuses seven classes, each with one line
`refuses CLASS:PATH DETAIL` on standard output:

- `bench-target`: a `Cargo.toml` anywhere in the tree declares a bench target, as a `[[bench]]` table or
  as an item of an inline `bench = [..]` array, that no entry admits. The detail is the target's `name`,
  or `(unnamed)`. A top-level `bench` key of any other type counts as one target, and `bench = false` in
  a library or a binary declares none.
- `bench-crate`: a dependency table of a `Cargo.toml` names a benchmark harness crate, one of the
  nineteen names of `BENCH_CRATES` in `crates/kestrike-tools/src/research_artifacts/manifests.rs`,
  lowered and with `_` read as `-`. The tables are `dependencies`, `dev-dependencies`,
  `build-dependencies` and their `_` spellings, of the package, of `[workspace]` and of each
  `[target.X]`. A dependency is the crate its `package` key names, or else its own key. The detail is
  the crate and its table.
- `benches-path`: a directory of the path is named `benches`.
- `bench-path`: a component of the path, a directory or the file itself, is named `bench` or `benchmarks`.
- `bench-line`: a file whose name ends in `.rs` holds a line that opens, behind white space alone, with
  `#[bench]` or with `#![feature(..)]` whose list holds `test`. The detail names the file's first such
  line. Where `git grep` exits 0 or 1 beside an error for a blob Git cannot read, such as one a partial
  clone has not fetched, that file is judged by its path alone, as the script judges it.
- `profile-output`: the file's base name is one a profiler writes, a row of `PROFILE_OUTPUT` in
  `crates/kestrike-tools/src/research_artifacts/rules.rs`.
- `stale-admission`: an entry of the admissions file admits nothing the scan refuses in the tree.

The admissions file is `verification/end-to-end-benchmarks.json` at the head: a JSON object whose one
key `admitted` holds a list of objects, each of one of two forms, with string values. An entry with the
keys `manifest`, `name` and `reason` admits the bench target `name` of the `Cargo.toml` at `manifest`,
and the paths `benches/<name>.rs` and `benches/<name>/..` beside that manifest with the lines they
hold, by the spellings of the paths and of the manifest alone: the manifest declares the target `name`,
or declares no such target and holds a `[package]` whose `autobenches` is anything but `false`; the
scan reads no edition and checks no source file's presence. A declared target with
a string `path` narrows that: the file where the `path` is `benches/<name>.rs`, and the directory where the
`path` is that file or a file below the directory written with no `..`. Where the entry admits a
target or a path, it also admits the harness crates of that manifest's package tables and of its
`[target.X]` tables, and of no `[workspace]` table. An entry with the keys `path` and `reason` admits the file at `path`, or with a `/`
at its end each path below it, where `benches-path`, `bench-path` or `bench-line` refuses it. An entry
that covers a file clears that file's `benches-path`, `bench-path` and `bench-line` refusals; the scan decides for each entry over the whole tree
whether it is in use, by a target it admits or by a covered file that credits it. A file refused by
`benches-path` or `bench-path` credits each entry that covers it; a file refused by `bench-line` alone
credits them where one of its attribute lines has ASCII white space alone ahead of its `#` and ASCII
alone from the line's start through the first `bench` or `feature` behind that `#`. `name`
and `reason` each hold a character that is not white space. No entry admits a path that is a link or a
submodule, a profiler's output, or a harness crate by its path. A tree without the file admits nothing.

Exit 0 passes and writes nothing. Exit 1 is a refusal: the lines, sorted by class, path and detail, then
one summary line on standard error. Exit 2 is a Git command that failed, such as a head Git cannot read,
a refused command line, or a manifest or an admissions file the scan cannot read: a path the listing
names twice, a link or a submodule, one above 1,048,576 bytes by the size the listing gives or by the
bytes `git cat-file` writes, a listing record with no object id, a path whose `<commit>:<path>` Git
rejects or resolves to another object than the listing's record, a blob Git cannot read, a reader
thread that does not start, bytes that are not UTF-8, a manifest that is not TOML or that holds a
carriage return outside a `\r\n`, and an admissions file that is not JSON, nests deeper than 992
levels (each `NaN`, `Infinity` or `-Infinity` one level below its container), or is off the form above (another top-level shape, an entry with other keys or a value that is not a
string, a blank `name` or `reason`, a `manifest` that is no `Cargo.toml` path, a `path` that is empty,
starts with `/` or holds an empty component, `.` or `..`, or one entry listed twice). The scan reads
the admissions file and then each manifest in the listing's order, and the first it cannot read gives
the line. Exit 1 with one line on standard error is also a Git command the scan needs that cannot
start or whose wait fails (behind a failed `git cat-file --batch-check` the scan resolves each path
again; this holds on Linux, and on another target, by the code and by no run there, a start that
fails behind the standard library's fork under an ignored SIGCHLD or `SA_NOCLDWAIT`, or whose forked child another thread reaps, panics in the
standard library), a name of the commit that `rev-parse` gives in bytes that are no UTF-8, a work tree's
top that cannot be entered, or a `git grep` record of no form Git writes, where a counted line's number
is ASCII digits behind an optional `-`, as Git's `%d` writes a line past `i32::MAX`; Git that cannot
start for a blob's read names the path ahead of `git: <system error>`. Exit 120 is a write that
failed: after a failed write to standard output the tool tries one line on standard error, and after a
failed write to standard error it writes nothing more. In a refusal line, a path, a target's name, a
crate or a table that holds a
character Unicode 13.0 marks nonprintable prints quoted, with a byte that is no UTF-8 as its surrogate
escape. A line with no verdict on standard error writes a path or a value of a manifest or of the
admissions file as it stands, with a byte that is no UTF-8 as its surrogate escape; the work tree's
top prints as a refusal line's path prints. The text behind a failed Git command is Git's.

The rules stand in the library module `crates/kestrike-tools/src/research_artifacts/`, whose function
`scan` judges one commit and writes its lines to two descriptors it is given; its caller catches or
ignores SIGXFSZ, ignores SIGPIPE and leaves SIGCHLD at a disposition that keeps a child's status. The
root `crates/kestrike-tools/src/tools/scan_research_artifacts.rs` catches SIGXFSZ and calls the module's
command; a caller of the root ignores SIGPIPE for each of its writes, the line it writes where SIGXFSZ
cannot be caught among them. The cases stand in `crates/kestrike-tools/tests/scan_research_artifacts/`, and the case
`scan_research_artifacts::reference::this_checkout_s_head_passes_the_research_artifact_scan` holds the
head to the seven classes in each run of the tools test executable that selects it, as the workspace
lane's `cargo test` does.

The tool holds the tree's listing and the lines `git grep` selects whole, with no bound on their size,
and beside them one blob at a time: it reads the admissions file and each manifest by the object id of
its listing record, parses and drops each on a thread with a stack of 64 MiB, and keeps of a manifest
the targets, the crates and `autobenches`. Ahead of the first read one `git cat-file --batch-check -Z` resolves
`<commit>:<path>` of those blobs from the caller's directory; where an answer differs from the
listing's id or the command fails, as on a Git before 2.42, which has no `-Z` (more starts, the same verdicts; not run), the tool resolves each path again with `git rev-parse --verify
--default` ahead of its read. Each Git child takes `--no-replace-objects`, as the script's do. The bound of
1 MiB on those blobs is the tool's own and judges, without capping a read: a blob the listing gives
above it is refused ahead of its read, and a blob whose bytes read pass it, as a tag's peeled blob in
a blob's record or one listed `BAD` can, is refused once held whole.

`git grep` runs with `LC_ALL=C` in its own copy of the environment and the pattern
`^[^[:graph:]]*#.*(bench|feature)`, which selects a line whose bytes ahead of its first `#` are ASCII
spaces, ASCII control bytes or bytes from 0x80 up. Every character of Python's `\s` encodes in UTF-8
to such bytes, so the selection follows no locale and holds every line the tool's attribute patterns
can refuse; those patterns then judge each selected line from its first byte, with Python's `\s` as
their white space. The `^` restricts a match to start at a line's first byte, so the pattern is not
tried again at each later byte of a line; on one worker with Git 2.50.1, one line of 2^20, 2^21 and
2^22 signs took 0.02, 0.04 and 0.08 s, so the time grows with the line's length. The other Git
children take the environment as the caller hands it. Where the tool differs from the script:

- The usage and the help name the tool without `.py` and are written at a fixed width. `--head=--` is
  the value `--`, and `-h=` is a usage fault with exit 2.
- Output is UTF-8, and a path's bytes reach Git as they are, whatever the locale.
- `git grep` reads the tree from its top by its pathspec, in the caller's directory, where the script
  runs `git grep` with no pathspec at the work tree's top that `rev-parse --show-cdup` gives. Where
  `GIT_WORK_TREE` names the directory above the checkout as `..`, beside `GIT_DIR` or from a
  subdirectory of the checkout without it, the script's search covers the part of the tree below
  the checkout's place in that work tree and passes a bench line outside it, which the tool refuses,
  on the strict side. Where `GIT_WORK_TREE` or `core.worktree` names that directory by its absolute
  path with no `GIT_DIR`, or `GIT_WORK_TREE` is `..` at the checkout's top with no `GIT_DIR`, the
  script's `git grep` starts above the repository and ends `not a git repository`, and the script
  ends with exit 2. Beside a top-level entry named as the commit's full id the script ends with
  exit 2, and under a work tree that names no directory in a traceback with exit 1. The tool judges
  the tree in each of these. With `GIT_GLOB_PATHSPECS` and `GIT_NOGLOB_PATHSPECS` both set the
  script judges the tree, and the tool ends with exit 2, on the strict side.
- The bytes of `--head` reach Git as the caller gives them. Under a locale
  whose codeset is no UTF-8, where the C library's decoder and Python's codec disagree on a byte
  sequence, the script hands Git the other spelling: under `zh_TW.big5` it turns `a2 cc` into
  `a4 51`. Where a second ref stands under that spelling, the script judges that ref's commit and the
  tool the commit the caller named. The script enters the work tree's top by another spelling where
  `rev-parse --show-cdup` gives an absolute top, the top holds bytes outside ASCII and the codeset is
  no UTF-8: under `en_US.iso88591` it enters the top `work-` and `c2 a3` as `work-` and `a3`, ends in a
  traceback with exit 1 where no entry stands under that name, and the tool scans the tree; where a
  link of that name to a subtree stands beside the top, the script searches that subtree and passes a
  line outside it that the tool refuses, on the strict side. Under `LC_ALL=C` with the
  interpreter's UTF-8 mode off (`-X utf8=0`, or `PYTHONUTF8=0` with `PYTHONCOERCECLOCALE=0`), the
  script ends in a traceback with exit 1 at its `git cat-file` of a manifest path outside ASCII, such
  as `café/Cargo.toml`, and the tool judges the tree; under the C locale as the interpreter starts by
  default, and under a UTF-8 locale, both judge it.
- A line opened by a character that Python's `\s` holds and that `[[:space:]]` of the script's
  `git grep` locale does not: U+001C to U+001F under every locale; in glibc's UTF-8 locales, U+0085,
  U+00A0, U+2007 and U+202F among others; and every space outside ASCII, such as U+3000, under
  `LC_ALL=C`, a C locale on a host with no UTF-8 character type, or a single-byte locale. The tool
  refuses the file at that line, where the script passes the file or refuses it at a later line or for
  another attribute. A line that opens with an ASCII `#` and holds a space outside ASCII inside the
  attribute, such as `#[`, U+0085 in UTF-8 and `bench]`, is a second input of that kind: under
  `zh_TW.big5` the script passes the file and the tool refuses it, since under a legacy multibyte
  locale the script's pattern does not cross bytes that are no character of that locale, and the
  tool's selection reads bytes. A `git grep` that fails prints its message untranslated, and the
  command in that line names the tool's pattern.
- Where `LC_ALL` is unset or empty, the character type resolves to C and `LC_MESSAGES` names a
  translation, the script's Git children run with a UTF-8 character type where the interpreter
  coerces the C locale, which it does only where its coercion is enabled and a target locale exists
  on the host, and the tool's with the caller's, so a failed `rev-parse` or `ls-tree` can write its
  translated message in other bytes, with the same exit.
- Git's children inherit each descriptor of the caller that is open without close-on-exec, and Git is
  found through `PATH` from the caller's directory, where the script's `git grep` child searches a
  relative `PATH` entry from the work tree's top. On Linux the tool tries each candidate along the
  caller's `PATH` by one start each, with no `fork`: a missing or denied candidate and a script
  whose interpreter is missing pass the search on, and a candidate the kernel refuses with
  `ENOEXEC` fails the Git start, which ends the scan with exit 1 at its first Git command, where
  the script tries the next entry. Under a glibc below 2.28 the tool
  makes the same search behind a `fork`, where a hook tries each candidate by `execve`, and a
  refused candidate fails the Git start alike; such a start is refused where SIGCHLD is
  ignored. The bound is 2.29 for a start that names a working directory, which no Git start of
  this scan does; the tool reads the version's text, so a distribution's older glibc that
  carries the later fix starts behind a `fork` too. On Linux
  a candidate behind
  an empty `PATH` entry is `./` and the name, where the script tries the name alone, the same
  file. For a `PATH` entry of `PATH_MAX` bytes or more ahead of the last the tool refuses, on
  Linux, a start that its script makes, and the scan ends with exit 1: the script's interpreter passes such an
  entry over with its error kept and tries the next one.
- Where SIGCHLD is ignored or set with `SA_NOCLDWAIT`, or another thread reaps a Git child the scan
  needs, on Linux the wait for a Git child that started fails and the tool exits 1, where the script
  reads the wait as status 0 and judges. A failed start or wait of the one
  `git cat-file --batch-check` alone ends nothing: the scan resolves each path again, and those
  reads decide. On a target other than Linux, by the code and by no run on such a target, a Git
  start that fails behind the standard library's fork under an ignored SIGCHLD or `SA_NOCLDWAIT`, or whose forked child another thread reaps,
  panics in the standard library.
- A code point that Unicode 13.0 leaves unassigned prints as it stands, where the script under Python
  3.9 quotes the path.
- A stream closed at the start is the null device. Where the script ends in a traceback, the tool writes
  one line and exits 1: `scan-research-artifacts: git: <system error>` for Git that cannot start, a line
  for a name of the commit that is no UTF-8, and a line that names the byte of a `git grep` record of
  no form Git writes. A write that
  fails exits 120, as the exits above say.
- The manifests are parsed with `toml::de::DeTable::parse`, which reads TOML 1.1, where the script takes
  the first of `tomllib`, `tomli` and pip's vendored `tomli` that imports. Where the script's reader
  finds no TOML document, the tool judges the manifest on what it holds: under a TOML 1.0 reader, a line
  break or a trailing comma in an inline table, `\e` or `\x41` in a string or a quoted key, and a time
  without seconds; under every reader, a leading byte order mark, a second of 60, the year 0000, and the
integers the parser keeps as unchecked text (`0x`, `1_a`, 4,301 digits); under the oldest reader
alone, a lowercase `t` or `z` in a datetime; under the later readers alone, a dotted key that extends
an array of tables (`[[a.arr]]`, `[a]`, `arr.inner.value = 1`). Where the script judges, the tool
gives exit 2: arrays and inline tables nested 81 deep together, and a dotted key or a table header of
81 parts; under the oldest reader alone, a lone carriage return in a multi-line string, a dotted
key that extends a header's table, and the short form of a dotted key that extends an array of tables
(`[[a.arr]]`, `[a]`, `arr.value = 1`). Where the script ends in a
traceback with exit 1, the tool gives exit 2: 1,100
nested arrays, a dotted key of 2,000 parts under the later readers, and an admissions file nested 993
deep or more, a value that a repeated key replaces counted and a `NaN` or an infinity counted one
level below its container; 993 is the depth at which the script,
run by Python 3.9.25 as the self-test runs it, ends in a traceback. Each `\r\n` of a manifest reads as `\n` in
both; a carriage return that stands after that fold, as in `\r\r\n`, gives exit 2, as the later readers
give; pip's `tomli` 1.0.3 judges one inside a multi-line basic string. The script with no TOML reader gives no
verdict on a tree with a manifest, and the tool judges it. With `PYTHONINTMAXSTRDIGITS` lowered in the
environment of both, as to 640, the script gives no verdict on an admissions file whose integer passes
that limit, such as `{"admitted": <641 digits>, "admitted": []}`, and the tool, which reads no such
variable, judges it; under the interpreter's default limit both give exit 2 at 4,301 digits.
- A file refused by `bench-line` alone credits no entry that covers it where each of its attribute
  lines has a character outside ASCII white space ahead of the `#`, or one outside ASCII ahead of its
  `bench` or `feature`; where nothing else credits the entry, it is refused as `stale-admission`.
  Under a UTF-8 locale whose `[[:space:]]` holds U+3000, the script's `git grep` selects such a line
  opened by U+3000, uses the entry and passes. Under C and UTF-8 locales the script credits `#[`,
  U+2002, `bench]` and passes, where the tool refuses the entry, on the strict side: under GB18030 the
  script's pattern reads the byte ahead of the `b` with it as one character, selects no line and
  refuses the entry, a side read from the encoding's byte table and not run.
- A tree whose listing names a manifest or the admissions file twice gives exit 2, where the script
  reads the first record's blob for each.
- Where `<commit>:<path>` of a manifest or the admissions file fails to resolve, both give exit 2.
  Where it names another object than the listing's record, as `./Cargo.toml` of a subtree named `.`,
  which the lookup resolves from the working directory, the script reads that object as a blob and
  judges it where the read succeeds, and the tool gives exit 2.
- On macOS with `core.precomposeUnicode` true in the repository's configuration, Git rewrites the
  arguments of `cat-file` from the decomposed spelling to the composed one and leaves those of
  `rev-parse` as they are. For a tree that holds one directory's name in both spellings, each with a
  `Cargo.toml`, the script reads the composed spelling's manifest for both records, so it judges other
  bytes than the decomposed record names and can refuse a bench target there that no entry admits;
  the tool reads each record's own blob and judges it. Neither side was run: the ground is a read of
  Git 2.50.1's `git.c`, `builtin/rev-parse.c` and `compat/precompose_utf8.c`.
- On macOS the C library's `regexec` returns an error for a byte sequence that is no character of the
  locale, and Git reads that error as no match. Under a UTF-8 locale the script's `git grep` then
  selects no attribute line that holds such bytes behind its keyword: for a tree whose one attribute
  line is `#[bench] // caf` and the byte 0xE9, in a file a `path` entry covers, the script finds the
  entry unused, refuses it as `stale-admission` and exits 1, where the tool selects under `LC_ALL=C`,
  credits the entry and exits 0. Nothing was run on macOS: the ground is a read of the matcher's
  sources and of Git 2.50.1's `grep.c`. On Linux both exit 0 on that tree, run at commit
  `76728ebf22bc`.
- The words behind `is not TOML: `, `is not JSON: ` and `<path>: ` are the tool's: the TOML parser's
  message or the scan's own `a carriage return stands outside a line break`, the JSON reader's reason
  and byte offset or the scan's own `nesting deeper than 992 levels`, and Rust's UTF-8 error. A failed blob read names
  the path and the object id where the script names `<commit>:<path>`. The listing carries `-l`, so the
  line of a failed listing names `git ls-tree -r -z -l --full-tree`, and Git reads the size of every
  blob of the tree, which in a partial clone can fetch blobs the clone lacks.

## The barrier scan

`bash scripts/tool.sh scan-barriers` scans the linked AArch64 kestrike library-test executable for a
sufficient barrier inside each declared function's extent. The lane `barriers` of `scripts/rust-lane.sh`
starts four of its commands, and `scripts/verify-receipts.py` starts the fifth.

- `limits` prints the two limits every result carries, one a line.
- `select --cargo-json FILE` prints the one test-profile executable of the kestrike library that the Cargo
  messages of FILE name, or refuses.
- `identity --cargo-json FILE --target-features LIST --pins FILE --output FILE` writes the build identity:
  the revision of the checkout, the CI run, the selected executable with its SHA-256, the profile, the LTO
  setting of `CARGO_PROFILE_DEV_LTO`, every `CARGO_PROFILE_*` variable, `RUSTFLAGS`, the features and the
  pin lines.
- `scan --executable PATH --output FILE [--declaration FILE] [--demangler CMD] [--identity FILE]
  [--extents FILE]` reads the executable once, demangles its function names with CMD (by default
  `llvm-cxxfilt`), writes the extents record where `--extents` names a file and the scan reached the sites,
  then the report, and prints one line for each site on standard error.
- `judge --extents FILE` prints one JSON document on standard output and writes no file: `refused` for a
  committed declaration that is refused (exit 2), `unread` for a FILE that cannot be read or is no JSON
  (exit 1), `malformed` for a malformed record (exit 1), else `credited`, `sha256`, `sites` and `machine`
  (exit 0, whatever the sites' verdicts).

For `scan`, exit 0 credits every site, 1 is a site without a sufficient barrier and 2 a refused
executable, declaration, symbol or write. `select` and `identity` exit 0, or 2 for a refusal. `judge` exits
by its document, as above; a fault of the committed declaration is exit 1 with one line on standard error
and no document. For every command a fault is exit 1, a usage fault 2 and a failed write of a stream 120.
The tool runs on Linux. It refuses a start where SIGCHLD is ignored, carries `SA_NOCLDWAIT` or cannot be
read, exit 2, since it could not read its children's exits. The demangler and its version query get the caller's environment and have no deadline
of the tool's: the lane step's `timeout` ends one that hangs. Each file is written through the hit gate's
writer, which replaces a regular file by a renamed sibling and refuses a destination that is a link or a
special file, whose immediate directory is a link or that holds a `..` step. The writer follows a link
among the directories above that one, so the starter trusts the output's directory, each directory above
it and, for a relative path, the working directory.

## The Python rise check

```sh
bash scripts/tool.sh python-rise --base BASE [--head HEAD]
```

The tool reads each commit on the first-parent line from `BASE`, not included, to `HEAD`, included, and
compares it with its first parent. `HEAD` is the default head, each name is a full commit id or a name
Git resolves to one commit, and a `BASE` that the walk from the head along first parents does not reach
is refused. Git finds the repository from the caller's working directory and Git environment. The tool
reads commits, and of the work tree only the attributes by which Git decides whether it counts a path's
lines: an attribute that marks a `.py` path as binary makes its change fail as one Git counts no lines
for. A merge commit is compared with its first parent, so what the merge brings in from its other
parents is judged as the merge's own change. The range to judge for a branch is therefore the merge of
the branch into its target: the base is the target's tip ahead of the merge, which is the merge's first
parent, and the head is the merge, made as a trial merge where the branch has not landed. That one
commit's difference from the target's tip holds the branch's net change. A pull request is judged as
its merge, in the hosted step and at its landing alike: its inner commits are judged as one, by the
merge's difference from its first parent. A range along a branch's own
first-parent line judges each merge of the target into the branch by everything the target changed
since the branch last met it: such a merge fails for a Python file that the target raised with its row
file and then shortened, though no commit of the branch changed the file.

### The exceptions file

`verification/python-exceptions.json` is a JSON array of entries. An entry is an object of five members,
each a text that holds more than white space: `path`, the path of one tracked file from the top of the
tree; `reason`, one sentence that says why the work cannot be Rust now; `decision`, the heading of the
entry of `docs/DECISIONS.md` that rules it; `issue`, the issue that tracks the file's deletion; and
`leaves`, the date by which the file leaves, as `YYYY-MM-DD`. The tool reads the file from the tree of
`BASE` and from no other commit, so a change of the file inside the range grants nothing in that range:
an entry lands on `main` in an earlier pull request than the change that uses it. A base whose tree
holds no entry at that path names no path. An entry there that is no regular file, as a link or a
directory is, is refused with exit 2, and a commit of the range that leaves the path as such an entry,
or adds or changes a path below it, fails, whatever the exceptions name. A file there of another form is refused with exit 2: bytes
that are no UTF-8 or no JSON, an object that repeats a key, a document that is no array, an entry that
is no object, that lacks a member, holds another one, or holds one that is no text or a blank text, a
`path` with an empty, `.` or `..` component, a `path` that an earlier entry names, and a `leaves` of
another form or of a day the Gregorian calendar lacks. The tool compares no date with the day of its run, and an
entry may name a path that no commit holds yet. The case
`python_rise::exceptions::the_checkout_s_exceptions_file_is_one_the_tool_reads_and_names_entries_of_the_decisions`
holds the checkout's file to a regular file of that form in the work tree and in Git's index, and each `decision` to the opening words of
exactly one entry of `docs/DECISIONS.md`, ended ahead of a character that is no letter and no digit. A
match says which entry is cited; whether that entry grants the exception is the reviewer's to read. A commit that adds or changes an entry
passes the tool, and [the review policy](../../REVIEW.md#tests-and-evidence) has the reviewer report it.

### Python files and their row files

In a commit, a path whose name ends in `.py` fails in three cases:

- The commit adds the path. The difference is read with renames turned off, so a renamed file is a
  deleted path and an added one. A commit that changes the type of the path's entry, as where a link
  becomes a regular file or a regular file a link, is judged as one that adds the path, whatever lines
  Git counts for it.
- The commit adds more lines to the path than it removes, by the counts of
  `git diff-tree --numstat` for the two blobs. Git counts a last line that has no line feed as a line.
- Git counts no lines for the path, as for a file it reads as binary. No count then shows that the
  commit adds no more lines than it removes.

A commit that deletes a Python file or removes at least as many lines as it adds passes. A path that
the base's exceptions file does not name fails in each of the three cases whatever the commit does to
a row file. For a path that the base's exceptions file names, a commit passes for the Python file at `<path>` where it also
adds that file's row file, `<path>.lines` under `crates/kestrike-tools/tests/python_lines/rows/`, or
raises its count above the count that the row file holds as a regular file at the first parent, where
the row file and the Python file are regular files at the commit, and where the
row file holds the file's count of line feed bytes at the commit, in the form the case
`python_lines::checkout::each_tracked_python_file_has_a_row_and_holds_at_most_the_row_s_lines` reads. A
row file that another commit of the range sets lifts no fault. A row file the commit sets lifts none
where it holds another count, where it has another form, where the commit lowers its count, and where
the first parent's entry at its path holds no count or is no regular file; the fault's line names each
of those four. A file that stands below its row file's count rises by the exception once an earlier
commit has lowered the row file: the row files are lowered by a change of their own, as the entry of
2026-12-07 on the row files states.

A row file is a path `<path>.lines` under the row files' directory. Where the base's exceptions file
does not name `<path>`, a commit that changes the row file's blob, or turns its entry from a regular
file into a link or back, fails in three cases: it adds the row
file; it raises the count, both the commit and its first parent holding the row file as a regular file
with a count; or one of the two holds no count there, as an entry that is no regular file holds none,
so no count shows that the commit leaves the count unraised. A commit that lowers the count, keeps it or deletes the row file passes.
An entry names the Python file and not its row file: where the base's exceptions file names `<path>`,
the tool reads a changed row file under the next heading, as a path that the exceptions file does
not name.

### Shell files and lines that start Python

The tool reads each other path whose blob a commit changes, or whose entry the commit turns from a
regular file into a link or a gitlink or back: the blob at the commit and the blob at the first
parent, each where the entry is a regular file, and an entry that is none by its path alone. It asks
Git for one path's blobs at a time and holds them whole, so its memory follows the largest changed
file and its count of Git children the count of changed paths. A change of a regular file's mode
alone is not read. A script is a file whose first line opens with `#!` and a word follows that does not
open with `[`, whatever program that line names; the first line `#![...]` of a Rust file makes none.
The tool reads no syntax of `env` or of another program in that line.

- **A new shell file.** A shell file is a path whose name ends in `.sh`, or a script whose first line
  behind `#!`, cut at white space, `/`, `=` and quote marks, has a piece that ends in the letters `sh`:
  `sh`, `bash`, `zsh` and `dash`, and `-iSbash` behind `env`. A program such as `wish` and an option
  such as `--flush` make a shell file as well, so the rule fails closed. A commit fails
  for a path that is a shell file at the commit and none at its first parent: a file the commit adds, a
  renamed one included, and a file that gains such a first line. A shell file of the first parent
  changes freely. The base's exceptions file lifts the fault for a path it names.
- **A line that starts a Python interpreter.** The tool counts such lines in three classes of file: a
  path whose name ends in `.sh`, a path under `.github/` whose name ends in `.yml` or `.yaml`, and a
  script. A commit fails for a path whose count at the commit is above
  its count at the first parent, where a path the first parent lacks, or holds outside the three
  classes, counts 0. The base's exceptions file lifts the fault for a path it names. The pattern is
  one: a line counts where its first byte that is no space or tab is other than `#`, and it holds
  `python`, alone or followed by digits and dots (`python3`, `python3.12`), as a whole word. The word
  ends at the line's end or at a byte other than an ASCII letter, a digit, `_` and `-`. On its left it
  opens at the line's start or behind a byte other than an ASCII letter, a digit, `_` and `.`; a `-`
  there closes it only behind a letter, a digit or `_`. The pattern takes the word in command position
  (`python3 scripts/a.py`, `run: python3 -I a.py`, `exec python3`, `$(python3 -c ...)`, behind a pipe,
  `&&`, `sudo` or `env`), as a path (`/usr/bin/python3`), in an assignment (`PYTHON=python3`,
  `${PYTHON:-python3}`) and in an argument or a text (`dnf install python3`, `echo "needs python3"`,
  a comment behind a command on the same line). It leaves a comment line, a longer name (`python-rise`,
  `setup-python`, `python3-devel`, `python_lines`, `.python-version`, `python.org`) and another
  spelling (`Python`, `pypy3`).
- **A first line that names a Python interpreter.** A first line names one where it is a script's
  and holds the letters `python`, in any case, anywhere behind `#!`: in the program's path, in an
  operand or an assignment of `env`, inside quotes, or joined to an option. `#!/opt/pythonista/bin/tool`
  names one as well. A commit fails for a path that does not end in `.py` and whose first line names
  one at the commit and not at its first parent: a file the commit adds, and a file that gains that
  line. No entry of the exceptions file lifts this fault. A file whose first line named a Python
  interpreter at the first parent changes under the rule above alone. An interpreter that a first
  line starts under a name without those letters passes.

The tool reads text, and three kinds of line pass it. A command word spelled in pieces, as
`pyth''on3 a.py` or `p\ython3 a.py`, holds no such word. A command built at run time, from a variable
assigned elsewhere, a command substitution or `eval`, holds none either. An interpreter started under
another name or behind another program, as `pypy3` or a program whose own first line names Python, is
not named by the line. [The review policy](../../REVIEW.md#tests-and-evidence) has a reviewer report a
line of the first two kinds. The tool reads no line of a file outside these classes, and a new helper
written into a shell file of the first parent passes it; that stays the reviewer's.

| Exit | Cause | Output |
| --- | --- | --- |
| 0 | No commit of the range holds a fault | One line on standard output: `python-rise: BASE..HEAD: N commits read, M Python files changed`, with both full ids, the count of commits on the line and the count of distinct `.py` paths they add, change or delete; a count of one reads `1 commit read` and `1 Python file changed` |
| 1 | A commit of the range holds a fault | One line on standard error for each fault of each commit, oldest commit first and by path within a commit, with the commit's full id. For a Python file: `python-rise: COMMIT PATH: +A -R lines: FAULT`, or `python-rise: COMMIT PATH: lines not counted, Git reads the file as binary: FAULT` where Git counts none. Where the base's exceptions file names the path and the commit sets the row file without lifting the fault, the line goes on with the row file's path and its count beside the file's, its bytes where they are no count, that it holds more than 64 bytes, that it or the Python file is no regular file, or the count its first parent holds where the commit does not raise it. For a row file, a shell file and a file that gains a line that starts a Python interpreter: `python-rise: COMMIT PATH: FAULT`. Each of these lines but that of a first line that names a Python interpreter ends with `; verification/python-exceptions.json at the base does not name PATH`, with the Python file's path for a row file |
| 2 | `BASE` or `HEAD` names no single commit, `BASE` is off the head's first-parent line, the exceptions file in the tree of `BASE` has another form than the tool reads, Git does not start or exits with a failure, or a reply of Git has another form than the tool reads, a Git that exits 0 included; a refused command line | One line on standard error, `python-rise: REASON`; for a refused command line the usage and `python-rise: error: REASON` |
| 120 | A write to standard output or standard error fails | The error on standard error, where that stream takes it |

Every fault of the range is named in one run. A path's control characters and bytes that are no UTF-8
are written as escapes, so each line is one fault. The tool replaces no script and has no row in
[Rules held twice](#rules-held-twice): `crates/kestrike-tools/src/tools/python_rise/rows.rs` holds the
row files' place, their form and the line count once, and the case reads the checkout by them.

The job `comment-policy` of `.github/workflows/agent-checks.yml` runs the tool in its step
`Python rise`: on a pull request with `HEAD^1` as the base, the first parent of the test merge, so the
range is that one merge and holds the pull request's net change; on a push to `main` with the commit
before the push as the base, so each commit the push adds to the first-parent line is judged; on any
other event with `origin/main` as the base. Two
kinds of change get no run of the step: a pull request from a fork, which the job's condition leaves
out, and a push to `main` whose run GitHub replaces while it waits behind a running one of the
workflow's concurrency group, since the run of the later push starts at its own base. The landing gate
runs the same check on the pull request's head merged onto the tip of `main`, so a change that lands
through the merge rule is judged whichever way it came; a direct push to `main` and a merge from a pull
request's page are the two ways past the gate. The tool's lines reach the job's log
as the tool writes them, with no suspension of the runner's workflow commands around them.

## The readiness word tables

The case directory `crates/kestrike-tools/tests/readiness_words/` of the test executable `tools`
holds what a case expects of a committed document as rows of JSON tables under its `tables/`
directory, for example `crates/kestrike-tools/tests/readiness_words/tables/gamedays.json`. A table
is `{"rows": [...]}`, and a row has one of three forms:

- A word row holds `case`, the name of the case it stands for without the prefix `test_`;
  `document`, a path from the tree's top; `region`, a list of cuts applied in order, where `[]` is
  the whole text; and one or more of the keys `in` and `out` (lists of marks the region holds or
  lacks: in a text, a part of it; in a JSON list, an element equal to the mark; in a JSON object, a
  key), `count` (an object of a mark and the number of places, none overlapping, where it stands),
  `equals` (the region whole and unstripped, or a JSON value), `order` (two or more marks whose
  first places rise), `starts`, `ends` and `"nonempty": true` (every cut is made and the region it
  leaves is a text that is not empty).
- An entries row holds `case`, `document`, `each` (a member path to a list of objects), `region`
  (opening with a `member` cut from the element), `in` (a list of marks) and `ids`, and no other
  key: `ids` are the `id`s, in the list's order, of the elements whose region holds every mark of
  `in`. An element whose region no cut can give holds no mark. An element whose region a cut cannot
  give because a text it reaches holds a lone surrogate, or whose region is a number, a boolean or
  null where `in` asks a mark, fails the row and names the element. Where the list holds elements
  and no element gives the region, the row fails and names the region; an empty list holds
  `"ids": []`.
- A hand row holds `case`, `hand` (a label) and `words`, any JSON value that a hand-written case
  reads through `hand`.

A Markdown document that the word tables read holds no HTML comment: for a `document` whose
path ends in `.md`, the reader refuses one that holds the comment opener on any line, inside a
fenced block or outside one, and every row of it fails with that line's number. The reader
removes nothing, so a row is held to the lines the file holds. A document of another kind is
read as its file stands.

The cuts, each a JSON object:

- `{"step": "7"}`: from the line that opens with `### Step 7: ` to the next line that opens with
  `#`, or the end, its runs of white space as one blank; `{"step": "G1", "field": "Deviation"}`:
  in that step, the text behind `- **Deviation:** ` at a line's start to the next line that opens
  with `- **`, or the step's end, joined the same way.
- `{"section": "## A heading"}`: from the line that is the heading, a line feed behind it, to the
  next line that opens with `## `, or the end, joined.
- `{"row": "Verification"}`: the one line that opens with `| Verification |`, which must read
  `| Verification | ... |`, gives the text between the name's cell and the closing ` |`; a second
  line that opens with `| Verification |` fails the cut; `{"line": "| Outcome |"}`: the whole line
  that opens with the text;
  `{"cells": "handoff-due", "cell": 4}`: a cell, from 0, of the five of the decision row whose first
  cell is the id in a code span.
- `{"member": [...]}`: a path into a JSON document, each step a key, an index (negative from the
  end), `{"id": "GD-5"}` for the one element with that `id`, or `"*"` for every element.
- `{"after": m}`, `{"before": m}` and `{"after_last": m}`: the text behind the first place of `m`,
  ahead of it, or behind its last place; `{"flat": true}`: the region joined, a list of texts first
  joined by one blank.

A cut by a step, a field, a section, a row or a line reads one line at a time, so a name that holds a
line feed opens no line. A heading, field, header row, line, decision row or `{"id": X}` that a cut
names must stand once, a mark that a cut cuts at must stand, a `cell` or an index must lie within
its list, and a cut that leaves an empty text fails its row. On a region that is a JSON value and no
text, `in`, `out` and `equals` apply, and `flat` applies to a list of texts; every other cut,
`member` among them, and every other key fail the row. A `member` cut that ends at a text, and
`flat` over a list, fail on a text that holds a lone surrogate; a list that a `member` cut gives is
compared by `in`, `out` and `equals` as the document holds it. A `member` cut reads a JSON document
of up to 1,000 levels of nesting. The reader refuses a table, with one line for
each row, where a row has none of the three forms (a word row with no key among them), a key or cut
is unknown, a mark is empty or stands in both `in` and `out`, a `count` is 0, an `order` holds one
mark, or `nonempty` holds any value but `true`. The walking cases refuse a `case` that stands in two
tables, with one line at the later table's first row of it; `table(name)` reads one table and leaves
that check to them.

A `document` can be a runbook, a source file of another crate or a JSON record. The pull request
that changes a document's words changes its rows in the same pull request, by the session that
prepares it; a port of a document from another repository is one such pull request. The walking
cases `readiness_words::walking::every_word_row_of_the_tables_holds`,
`every_entries_row_of_the_tables_holds` and `every_table_has_its_form` read every table in name
order and print one line for each failure:

```text
tables/gamedays.json row 6 case a_committed_abort_stops_the_controllers_dispatch_first_and_accounts_for_each_command_sent: document verification/readiness/gamedays.json: key in "decides no command": absent from the region
```

The line names the table, the row's index from 0, its `case`, the document, the cut or key that
failed and its word; a reader's refusal names the table, the row's index and the row's `case` where
it has one. A `case`, a `document` or a table's file name that holds a control character, U+2028 or
U+2029 stands written as JSON writes a text, so each failure stays one line.

The case directory is compiled on Linux alone.
`cargo test -p kestrike-tools --test tools -- readiness_words readiness_routing readiness_access` runs,
by its three filters together, the walking cases, every case module that reads a row of a word table (the
modules whose names begin with `readiness_words`, and `readiness_routing`) and the cases of
`readiness_access`, whose names stand as the `case` of word rows that the walking cases check. A
module that reads hand rows holds, in one case, the list of the `(case, label)` pairs it reads equal
to `hand_rows` of its tables.

## The tag comparison scan

```sh
bash scripts/tool.sh scan-tag-compare limits
bash scripts/tool.sh scan-tag-compare select --cargo-json FILE
bash scripts/tool.sh scan-tag-compare identity --cargo-json FILE --target-features LIST --pins FILE --output FILE
bash scripts/tool.sh scan-tag-compare scan --executable PATH --evidence DIR [--objdump CMD] [--demangler CMD]
bash scripts/tool.sh scan-tag-compare judge --evidence DIR [--revision REV]
bash scripts/tool.sh scan-tag-compare derive --evidence DIR [--revision REV]
bash scripts/tool.sh scan-tag-compare callers-gaps --evidence DIR -- NAME...
```

The lanes `tag-compare-x86-64` and `tag-compare-aarch64` of `scripts/rust-lane.sh` start the first four
commands; `scripts/verify-receipts.py` starts `derive` for a tag comparison lane's receipt and
`callers-gaps` for the barrier lane's callers' run, through its helper `tool_document`. `limits` prints
the judgment's six limits. `select` prints the one kestrike library-test executable of a release
build's Cargo messages. `identity` writes the build identity, refusing an unset
`CARGO_PROFILE_RELEASE_LTO` or `CARGO_PROFILE_RELEASE_CODEGEN_UNITS`, an empty feature list and a
checkout with no revision. `scan` admits a little-endian ELF64 executable for x86-64 or AArch64,
resolves each site of `verification/tag-compare/expected.json` to one function symbol inside one
executable `PROGBITS` section, records each extent's listing of `--objdump` in `extents.json`, and
judges it; `judge` judges recorded evidence at `--revision`, or at the checkout's revision where it is
absent or empty. Both write `report.json` and `receipt.json` and print one line for each site.
`derive` prints one JSON object of the `report` and the `receipt` the evidence supports at
`--revision` as given, and `callers-gaps` one JSON array of the callers' run's gaps against the names
behind `--`; neither writes a file.

Exit 0 credits the run, or prints the document of `derive` or `callers-gaps`; 1 is a site off its
expectation, or a fault, one line `scan-tag-compare: <statement>` where the input holds a value of a
type the judgment cannot read; 2 is a refusal, one line `scan-tag-compare: refused: <sentence>`, or a
usage fault; 120 is a failed write of a standard stream. A start with SIGCHLD ignored is refused with
exit 2. A receipt names the judges `scan_barriers` and `scan_tag_compare` under `tool.judges` by
their build-time digests, and binds the file that `BARRIER_SCRIPT` of
`crates/kestrike-tools/src/scan_tag_compare/run.rs` names among its inputs while the checkout holds that file.

The stated differences from the script the tool replaced, beside those of
[What a port keeps](#what-a-port-keeps):

- The usage block, the help and the program's name, and the commands `derive` and `callers-gaps`.
- An exception the script left to the interpreter is one line with exit 1, its statement the
  interpreter's message where the tool composes the same one. A JSON document that does not parse is
  refused with the library's statement in the place of the interpreter's.
- The receipt names the two judges under `tool.judges` in the place of the script's digest under
  `inputs`, and binds the file that `BARRIER_SCRIPT` names under `inputs` while the checkout holds it.
- Files and streams read as UTF-8 where the script read by the locale's encoding; `\r\n` and a lone
  `\r` read as `\n`, as the script read them. `select` prints the executable's path as its bytes.
- A refused write names the path as a text, `--output '…'`, where the script named a `PosixPath`.
- A number, an offset or a sum outside the signed 128-bit range refuses the site, and so does a
  register's list, a repeat or a tile of more than 65,536 bytes; the joined lists of `extr`, `ccmp`
  and `ccmn` and a `movk` splice are built whole, as the script built them, before the write
  checks the register's list. A list count below the signed 64-bit minimum raises `OverflowError`,
  which ends the command with exit 1. A decimal literal of more than 4,300 digits names no
  immediate on every
  host, and an index or arrangement count past that limit raises `ValueError` with the library's
  statement. `Mask::Immediate` sign-extends a parsed 128-bit operand. A shift of a vector immediate
  at or past its element's bits gives an empty pattern.
- A listing that holds a lone surrogate refuses its site with `a disassembly that holds a lone
  surrogate`.
- A branch inside the extent to an address above its own whose row stands at or ahead of the branch's
  row in the listing refuses its site with `a branch at <address> to <target>, which an earlier row of
  the listing starts`.
- The demangler and the disassembler start as the crate's other children start: a bare word is
  searched in the child's `PATH`, each name of the environment is handed once, a failed wait and a
  start that fails are refused with the tool's statement, and a demangler ended by a signal reads
  `died with signal N.`; an empty `--objdump` or `--demangler` is a fault.

## The FIS controller's Python

The tool `fis-controller` and its cases name Python in these places:

- The `--lane` default: the tool's root, `run` in `crates/kestrike-tools/src/tools/fis_controller.rs`,
  passes `own_lane`, which joins the running tools executable, the top and `hardware-lane`, so the
  tool's lane starts with no build child that would inherit the host's reservation. `read` and
  `entry` in `crates/kestrike-tools/src/fis_controller/` take no caller's default and join `bash`,
  the top's `scripts/tool.sh` and `hardware-lane`, as the root does where the executable's path
  cannot be read. The cases
  `the_default_lane_command_survives_a_space_in_the_interpreter_s_path` and
  `each_caller_s_default_lane_stands_where_the_words_name_none` of
  `crates/kestrike-tools/tests/fis_controller/entry.rs` check those words. The lane starts no
  interpreter.
- The registry check: `judge` in `crates/kestrike-tools/src/fis_controller/judge.rs` calls the library's
  `judge_launch`. Once the manifest passes its checks, `registry_rows` of
  `crates/kestrike-tools/src/hardware_host/registry.rs` checks the profiles in the controller's process
  through `load_inventory` and `load_registry` of `crates/kestrike-tools/src/selector/`. The controller
  reads its signal record at the judgment's entry and behind it; `--aws-seconds` bounds no step of the
  check, whose reads the selector's reader bounds. The receipt and the launch identity stay in the
  controller.
- The three process cases of `crates/kestrike-tools/tests/fis_controller/judged.rs` put a wrapper of
  the host's interpreter ahead of the controller's `PATH` and hold that no step starts it. Two also
  grade an episode through `readiness::fis_episode` and `readiness::fis_grade` with the same
  `registry_rows`.
- The supervisor's vectors for the lane: `argv` in `crates/campaign-supervisor/src/hardware/controller.rs`
  starts `bash` with the launcher and `hardware-lane` for a sweep and a fleet. Where the operator gave
  `--lane`, the episode's `--lane` word is `bash '<launcher>' hardware-lane`, which `quoted_lane` in
  `crates/campaign-supervisor/src/hardware/target.rs` writes; an episode without the option passes the
  controller no `--lane`.
- The stand-in named `python3`: `crates/kestrike-tools/tests/fis_support/process.rs` plants a wrapper of
  that name, which `crates/kestrike-tools/tests/fis_support/role.rs` answers in the test executable; it
  starts no Python, and the cases read the stand-in's log `python3.log`.
- The host records' unit cases: under `crates/kestrike-tools/src/hardware_host/`, a comment of
  `custody_tests.rs` names a value that interpreter gives.

Two texts still name the deleted script, and each stays: `scripts/hardware-profiles.json` and
`verification/measurement/acceptance.json`, whose SHA-256 `verification/readiness/failover.json` pins.
Changing either is the owner's. The evidence text of `verification/measurement/acceptance.json` also names
the measurement frame's deleted script, scripts/measurement-frame.py, and stays for the same pin. The
`evidence` text of the hardware packages' source in `verification/measurement/acceptance.json` also names
the recovery packages' deleted script, and it stays under the same pin. Line 111 of
`verification/measurement/acceptance.json`, the `evidence` text of its `comparisons` source that
names the measurement frame's script, names `scripts/hit-gate.py` as H's
judge; that file stays, cut, and the text stays under the same pin.

The last line of the `requalification` list of `verification/measurement/frame.json` names the census
self-test that the change making `classify-atomics` startable deleted; the frame's pins hold that text, so it
stays. Its checks are `bash scripts/tool.sh classify-atomics check` over the committed census and
`cargo test -p kestrike-tools --lib -- classify_atomics::`, whose cases plant defects in the checkout's sources.

## The tool peak-rss

```sh
bash scripts/tool.sh peak-rss run BINARY [ARGS...]
bash scripts/tool.sh peak-rss check RECORD NAME BOUND_MIB [WHAT]
bash scripts/tool.sh peak-rss holds DIRECTORY
```

`run` starts BINARY with ARGS and the caller's environment less `PEAK_RSS_RECORD` and `PEAK_RSS_HOLD`,
in the hold of the directory a nonempty `PEAK_RSS_HOLD` names, waits for it, and appends
`<basename>\t<exit N | signal N>\t<peak KiB>` to the file `PEAK_RSS_RECORD` names. It ends as BINARY
ended, with its exit code or by its signal, so a BINARY that exits 127 makes the tool exit 127, which is
BINARY's exit and no failure of the launcher, with three exceptions: where the signal BINARY died of
stays blocked in the tool, it returns 128 plus the signal's number; where BINARY's basename is no UTF-8
and the record opened and closed, it writes no row and exits 1 with `binary basename is not UTF-8`; and a
refusal before the start (a tab or a line feed in the basename, SIGCHLD ignored, a hold the kernel
refuses, a start that fails) or a failed wait exits 1 with no row. A record it cannot write leaves
BINARY's end as the tool's. `check` prints the verdict on RECORD's largest peak under NAME, a regular
expression of the subset `crates/kestrike-tools/src/peak_rss/pattern.rs` compiles, and exits 0 within
BOUND_MIB, 1 above it or on a record it refuses, 2 for a NAME outside that subset and 120 where it cannot
write the verdict line. `holds` exits 0 where a process in the hold of DIRECTORY is refused a new file
there, and 1 otherwise. Every other word list prints the usage line on standard error and exits 2. The
docs of `entry`, of `crates/kestrike-tools/src/peak_rss/run.rs` and of
`crates/kestrike-tools/src/peak_rss/hold.rs` state the rules in full.

The tool reads no file under the top the binary is given: every path it opens comes from its arguments
or its environment, and each command ends alike under a top that does not exist
(`peak_rss::tool::each_command_ends_alike_under_a_top_that_does_not_exist`). The `workspace` lane starts
it through the launcher in five lines: the step `tool`, the build steps' `built`, the probe in
`suite_hold`, and the checks in `peak_bound` and in `compiler_bound`. The sixth place, Cargo's runner for
the suite's test binaries, names the binary by its path with `.`, the test process's own directory, as its
top, since the launcher runs rustup three times, `rustc -vV` and a build with Cargo's lock ahead of its
`exec`, and that would stand ahead of each test binary. The row of
`crates/kestrike-tools/src/tools/peak_rss.rs` under [Rules held twice](#rules-held-twice) holds that value
to the launcher's layout. A case of the suite that starts the launcher can build the binary again; Cargo
starts one test binary at a time, so the build lands between two starts of the runner and never during
one. The lane's self-test reads the probe's bound from the line of `PROBE_SECONDS` in
`crates/kestrike-tools/src/peak_rss/hold.rs` (`the_workspace_suite_runs_through_the_peak_runner_and_holds_the_library_to_its_bound`
of `crates/kestrike-tools/tests/rust_lane_build.rs`) and holds the lane's 30 seconds around the probe above it.

The hold's rules are keyed to the inodes of the entries it opened beside the held directory's path, so
where such an entry is the held directory, a directory above it or a file in it, that directory or file
stays writable under that name: a parent that folds case lists a directory of the path under another
spelling, a second mount of such a directory can stand beside the path, and a hard link beside the path
can name a file in the held directory (Refs #2134).

## The test selector

`bash scripts/tool.sh select-tests` judges the test selection against the declared inventory: the
committed `scripts/test-inventory.json` with its ignores from `scripts/test-registry.json` and its
controls from `verification/obligations.json`.

- `listing` and `run` take the options `--cfg`, `--module`, `--crate`, `--target`, `--arch`, `--list`,
  `--ignored`, `--output`, `--exit` and `--today`. Each writes one JSON report, its keys sorted, on
  standard output; `select-tests: <reason>` for a refusal and `select-tests: policy gap: <gap>` for each
  policy gap on standard error; and exits with the report's code: 0 credited, 1 an inventory mismatch, 2
  a tool failure, 3 a zero selection, 4 an execution mismatch. A policy gap leaves the code as it is. An
  argument fault writes the usage and exits 2 with no report.
- `check` holds the inventory, the registry and the catalog to each other and to the crates' sources,
  and the qualified rows to their sample lines. It writes nothing and exits 0 where every rule holds,
  and otherwise writes `select-tests: <problem>` for each problem and exits 2. The pre-push hook's first
  row and the workflow's step run it. It runs no case of the selector library: after a change under
  `crates/kestrike-tools/src/selector/` or to the inventory, also run
  `cargo test -p kestrike-tools --lib -- selector::`.
- `samples` prints each qualified test row's sample lines by row id; with `--lane LANE` it prints that
  lane's sample run, of its selection or of each test `--ran` names. A writer who adds or changes a
  qualified row edits its lines in `crates/kestrike-tools/src/selector/samples.json`.
- `inventory [--catalog FILE]`, `registry [--today DAY]`, `summaries [--output FILE]` (standard input
  where no `--output` is given), `harness --module LANE` and `judged` (the options of `run`) print what
  the selector's loaders read, one JSON object and a line feed, and exit 0. A refusal of a loader is exit
  2 with one line `select-tests: <words>`; `judged` exits 0 for every report it prints.

Every command exits 120 where a write to a standard stream fails or ends short.
