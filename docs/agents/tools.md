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
route and detect-witness replays, and starts `bash scripts/tool.sh` where the variable is unset. The receipt verifier's starts of `judge-genmc`
run the shared binary, which neither a fresh build nor the check of the
checked checkout's tracked files binds to the revision. Each rerun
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
   reader of a regression target in `bash scripts/tool.sh verify-receipts admit` resolves no case id of
   `tools`, so an intake record that names such a test waits for that reader's own change.

A case that starts a child puts a stand-in in the place of each program the tool starts, so the crate's
test run needs no Quint and no cargo mutants. One case of `crates/kestrike-tools/src/verify_receipts/lane_tests.rs`
starts the host's `rustc` where `PATH` holds one, and prints one line and returns where it holds none. The stand-in is most often a script the case writes in a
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
inline programs, so a case that reaches one fails on a host without the interpreter. The hardware gate's admission rows
and the aggregate's lanes in `crates/kestrike-tools/tests/rust_lane_workflows/event_policy.rs`
start the interpreter directly. The aggregate's case of that file takes the jobs the gate expects to
succeed and the keys of `lane_domains` from the library of the tool `verify-receipts` for each
event, and compares them with the lanes and profiles the workflow's text selects. The GenMC cases of
`crates/kestrike-tools/tests/rust_lane_checkers/genmc.rs` start the tool `judge-genmc` through
`scripts/tool.sh`, which builds it under the checkout's `target/tools`. The ASan, QEMU, workspace and qualified cases replay the workflow's
`Obligation receipt and credit` step against the lane's evidence, which starts the tool
`verify-receipts` through the launcher. The cases of `crates/kestrike-tools/tests/rust_lane/quarantine.rs` start the host's `python3` for the
quarantine lane's own inline program, which starts the tool `select-tests` through the case's launcher; they fail on a host
without the interpreter and lose that start with the port of the lane's program.
The lane's lines also start the tool `peak-rss` through the launcher, which the cases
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
The cases of `crates/kestrike-tools/tests/verify_genmc/` start the tool `verify-receipts` over
evidence they build.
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
checkout of their own: the rule under test is the tool `plants-due`, which the lane script's
`plants_due` starts. The tool starts `bash scripts/tool.sh plant-runner roots`
for a tree, and each case's checkout holds a stand-in `scripts/tool.sh` that starts the tool of this
build, which starts a real `cargo` by its path: the one that runs the test, where Cargo names it in `CARGO`,
else the first on the host's `PATH`; a stand-in `rustup` on each case's `PATH` prints that path for the
lane. The cases of `crates/kestrike-tools/tests/plant_runner/roots.rs` start the tool
the same way on a tree of their own, and one of them on the checkout itself. Cargo runs
`metadata --no-deps --offline` for them, which reads manifests, lists directories and writes no file.
Each case of `plants_due.rs` copies
`scripts/rust-lane.sh` and
`scripts/test-inventory.json` from the tree into its checkout, asserts the lines the rule prints and
its exit and nothing Cargo words, and fails on a host
without Cargo; `docs/DECISIONS.md` holds the ruling for both files.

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

The selector's script and its self-test left the tree: the tool `select-tests` serves every command a
caller starts, and the library `crates/kestrike-tools/src/selector/` is the one implementation of the
selection judge.
The Verus judge's script and its self-test left the tree: its commands are the tool `judge-verus`,
and the library `crates/kestrike-tools/src/verus/` is the one implementation of the Verus judge.
The Kani judge's script and its self-test left the tree with the change
that made the tool `judge-kani` the one implementation of the Kani judge.
The tool `quint-check` is startable while `quint/check.py` stands: while the run table, `RUN_TABLE` of
`crates/kestrike-tools/src/quint_check/run_table.rs`, the list of families whose cases the tool runs through
`run_case`, is empty (the declarations of `DISPATCH` move no case off the bridge), its run is the bridge, `run` of
`crates/kestrike-tools/src/quint_check/bridge.rs`, which replaces the tool's process with `python3
quint/check.py` and the tool's operands, so the script runs as the process the caller started, in the
caller's directory and environment, takes its signals and gives its exit; the output directory and every
byte under it are the script's. The `quint` lane starts the runner
through it, and the Quint judge credits a run recorded under that command alone. The first change that
registers a family in the run table replaces the bridge by the per-case choice, and the change that deletes
`quint/check.py` deletes the bridge, as the entry of 2026-12-08 in `docs/DECISIONS.md` states.
The command `bash scripts/tool.sh quint-check cases` prints one JSON array of every case in the runner's order,
each an object of the fields of the script's `Case` in their order with null for an unset field, then the case's
input texts `inputs` and a join case's projection module `module`: a family of
the run table from the Rust library, every other case from one start of the script's `cases()` by `made` of
`crates/kestrike-tools/src/quint_check/bridge.rs`; a case the script refuses ends it with the script's
sentence and exit 2.
The receipt verifier's `admit` starts that command once, through `bounded-start` under 300 seconds and 512 MiB, at
the first Quint control or Quint model pointer it judges, and reads each control's outcome and each model's
properties from the listing (`Runner` of `crates/kestrike-tools/src/verify_receipts/quint_cases.rs`).
The cases of `crates/kestrike-tools/tests/quint_check.rs` run the tool and the host's `python3` on the
committed `quint/check.py` side by side under `sh` stand-ins for Quint and Java, and those of
`crates/kestrike-tools/tests/quint_cases.rs` hold the listing of `quint-check cases` equal to the script's
`cases()`; both fail on a host without the interpreter, and the change that deletes `quint/check.py` deletes
those runs.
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
digest of the model text read. The judgment words read the fields of the runner's cases from `listed_fields` of
`crates/kestrike-tools/src/quint_check/listing.rs`, the listing of `quint-check cases` with each case's `inputs`
left empty and its `module` null, so a model whose input text the runner refuses still lists its cases, as the
Python judge listed them; they read each judged
case's command, inputs, constants and log judgment from one child that loads `quint/check.py`
(`crates/kestrike-tools/src/quint_check/served.rs`), a start that ends with the change that deletes
`quint/check.py`.
The reproducer's script left the tree behind its self-test and the hardware lane's script, and the
tool `reproduce-test` is the one implementation of the reproducer's command. The case
`every_tool_that_builds_the_library_test_target_in_release_names_one_unit_count` of
`crates/kestrike-tools/tests/rust_lane_loom.rs` holds `LIBRARY_TEST_UNITS` of
`crates/kestrike-tools/src/test_run/run.rs` to the lane script's count.
The two generators of `crates/spdk-sys`, `crates/spdk-sys/native/macro_closure.rs` and
`crates/spdk-sys/native/layout_table.rs`, with `crates/spdk-sys/native/pattern.rs` that both include,
are Rust programs outside this crate: `crates/spdk-sys/regenerate.sh` compiles each with `rustc --edition 2024`
and starts it, and the crate's unit tests run each entry in the test process.
The tool `judge-genmc` states its commands with their options, exits and written files under
[the scheduled and manual tier](ci.md#scheduled-and-manual-tier) of the CI guide.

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
| `crates/kestrike-tools/src/chaos_replay/` | `chaos/harness/run_scenario.py` | The judge's wait and argument vector and what its exit and receipt mean: `JUDGE_WAIT` in the Rust module and `JUDGE_WAIT_S` in the Python file, 600 seconds; the outcome of each exit, `expected` in the Rust module and `OUTCOMES` in the Python file (0 `held`, 1 `broken`, 2 `invalid`, 3 `incomplete`); a judge's argument vector, `python3 -I -B <judge file> <row> --evidence <evidence> --receipt <receipt>`, which the Python file starts with its own interpreter; and the rule text a broken receipt's detail holds, the row's `control.expect` as a substring of `key.detail` where that detail is a string; the Python file refuses a detail of another kind, and the Rust module also finds the rule as an exact member of a list detail or a key of an object detail. |
| `crates/kestrike-tools/src/fis_controller/mappings.rs` | `crates/kestrike/src/bind/mappings.rs` | The byte bound on a mappings file, `MAPPINGS_BYTES` in both: the next hops of `MAX_PEERS` peers at `NEXT_HOP_BYTES`, 34 bytes each, plus 1 MiB, 3,276,766 bytes. The binder's constant is `pub(crate)` in a private module and is built from its own `NEXT_HOP_BYTES` and from `MAX_PEERS` of `crates/kestrike/src/net/datagram.rs`; the reader's is the number `65535 * 34 + (1 << 20)`. `the_reader_s_byte_bound_is_the_binder_s_declared_bound` in `crates/kestrike-tools/src/fis_controller/mappings_tests.rs` reads the binder's declarations of `NEXT_HOP_BYTES` and `MAPPINGS_BYTES`, its `use` of `MAX_PEERS` and the declaration of `MAX_PEERS` as source text, each as a whole line that stands once outside comments and literals, requires the `pub use datagram::{...}` group of `crates/kestrike/src/net/mod.rs` to list `MAX_PEERS` under its own name, and compares the reader's constant with `usize::from(u16::MAX) * 34 + (1 << 20)`. |
| `crates/kestrike-tools/src/fixtures/case.rs` | `quint/burst_check.py` | The text of `case.qnt` for a case of the burst model: `case::module` with the bindings `BOUND = <bound>` and the case's extra text followed by the recipe block of `case::grouped`, as `forms::instance` of `crates/kestrike-tools/src/quint_check/forms.rs` calls them, and `case::bounded` for a case without extra text, against `inputs`. The mutations of the model's copy are `forms::mutate`'s, which the row of `crates/kestrike-tools/src/quint_check/burst.rs` lists. |
| `crates/kestrike-tools/src/fixtures/case.rs` | `quint/escrow_check.py` | The text of `case.qnt` for a case of the escrow model: `case::module` with the bindings `BOUND = <bound>, VOLUME = <volume>` and the case's extra text followed by the recipe block of `case::grouped`, as `forms::framed` of `crates/kestrike-tools/src/quint_check/forms.rs` calls them, and `case::escrow` for a case without extra text, against `inputs`. The mutations of the model's copy are `forms::mutate`'s, which the row of `crates/kestrike-tools/src/quint_check/escrow.rs` lists. |
| `crates/kestrike-tools/src/fixtures/case.rs` | `quint/gate_check.py` | The text of `case.qnt` for a case of the gate model: `case::module` with the bindings `BOUND = <bound>` and the case's extra text followed by the recipe block of `case::grouped`, as `forms::instance` of `crates/kestrike-tools/src/quint_check/forms.rs` calls them, and `case::gate` for a case without extra text, against `inputs`. The mutations of the model's copy are `forms::mutate`'s, which the row of `crates/kestrike-tools/src/quint_check/gate.rs` lists. |
| `crates/kestrike-tools/src/fixtures/case.rs` | `quint/grace_check.py` | The text of `case.qnt` for a case of the grace model: `case::module` with the bindings `BOUND = <bound>` and the case's extra text followed by the recipe block of `case::grouped`, as `forms::instance` of `crates/kestrike-tools/src/quint_check/forms.rs` calls them, and `case::bounded` for a case without extra text, against `inputs`. The mutations of the model's copy are `forms::mutate`'s, which the row of `crates/kestrike-tools/src/quint_check/grace.rs` lists. |
| `crates/kestrike-tools/src/fixtures/case.rs` | `quint/lookup_check.py` | The text of `case.qnt` for a case of the lookup model: `case::module` with the bindings `BOUND = <bound>` and the case's extra text followed by the recipe block of `case::grouped`, as `forms::instance` of `crates/kestrike-tools/src/quint_check/forms.rs` calls them, and `case::bounded` for a case without extra text, against `inputs`. The mutations of the model's copy are `forms::mutate`'s, which the row of `crates/kestrike-tools/src/quint_check/lookup.rs` lists. |
| `crates/kestrike-tools/src/fixtures/case.rs` | `quint/marklog_check.py` | The text of `case.qnt` for a case of the marklog model: `case::module` with the bindings `BOUND = <bound>` and the case's extra text followed by the recipe block of `case::turned`, as `forms::instance` of `crates/kestrike-tools/src/quint_check/forms.rs` calls them, and `case::marklog` for a case without extra text, against `inputs`. The mutations of the model's copy are `forms::mutate`'s, which the row of `crates/kestrike-tools/src/quint_check/marklog.rs` lists. |
| `crates/kestrike-tools/src/fixtures/case.rs` | `quint/reclaim_check.py` | The text of `case.qnt` for a case of the reclaim model: `case::module` with the bindings `BOUND = <bound>` and the case's extra text followed by the recipe block of `case::grouped`, as `forms::instance` of `crates/kestrike-tools/src/quint_check/forms.rs` calls them, and `case::bounded` for a case without extra text, against `inputs`. The mutations of the model's copy are `forms::mutate`'s, which the row of `crates/kestrike-tools/src/quint_check/reclaim.rs` lists. |
| `crates/kestrike-tools/src/fixtures/case.rs` | `quint/register_check.py` | The text of `case.qnt` for a case of the register model: `case::module` with the bindings `BOUND = <bound>` and the case's extra text followed by the recipe block of `case::grouped`, as `forms::instance` of `crates/kestrike-tools/src/quint_check/forms.rs` calls them, and `case::bounded` for a case without extra text, against `inputs`. The mutations of the model's copy are `forms::mutate`'s, which the row of `crates/kestrike-tools/src/quint_check/register.rs` lists. |
| `crates/kestrike-tools/src/fixtures/case.rs` | `quint/settle_check.py` | The text of `case.qnt` for a case of the settle model: `case::module` with the bindings `BOUND = <bound>` and the case's extra text followed by the recipe block of `case::turned`, as `forms::instance` of `crates/kestrike-tools/src/quint_check/forms.rs` calls them, and `case::settle` for a case without extra text, against `inputs`. The mutations of the model's copy are `forms::mutate`'s, which the row of `crates/kestrike-tools/src/quint_check/settle.rs` lists. |
| `crates/kestrike-tools/src/fixtures/case.rs` | `quint/watchdog_check.py` | The text of `case.qnt` for a case of the watchdog model: `case::module` with the bindings `BOUND = <bound>` and the case's extra text followed by the recipe block of `case::grouped`, as `forms::instance` of `crates/kestrike-tools/src/quint_check/forms.rs` calls them, and `case::bounded` for a case without extra text, against `inputs`. The mutations of the model's copy are `forms::mutate`'s, which the row of `crates/kestrike-tools/src/quint_check/watchdog.rs` lists. |
| `crates/kestrike-tools/src/fixtures/loss.rs` | `quint/loss_fixtures.py` | The reading of a state and the rule that refuses a trace the Rust replay leaves out, under the same names in both: `STATE`, `plain` (lines 167 to 182) and `left_out` (189 to 228), with `PROVISIONED`, `RETIRED` and `RETIREMENTS`, and the helpers of `left_out` (234 to 332): `_attach_reason`, `_provision_reason`, `_settles` and `_flip_reason`, which are `attach_reason`, `provision_reason`, `settles` and `flip_reason` in the Rust module, and `_retires` and `_displaces`, which are one function there, `commits`, with the write the process owes as its argument. `plain` reads a single-key `#bigint` object as Python's `int` of its value, a single-key `#map` object as a map of its pairs in order, where a repeated key keeps its first place and takes its last value, a single-key `#set` or `#tup` object as a sequence of its members in order with repeats kept, any other object as a map of its keys in order, and an array as a sequence; it unpacks each pair of a `#map` by taking at most three members of it and refuses a pair of other than two members before it copies any of the pair's text. The six sentences, where `<at>` is the index of the step's post-state: `state <at>: the attach of volume <v> precedes the retirement write of process <q>`, `state <at>: the attach of volume <v> precedes the naming write of process <q>`, `state <at>: a provision read of volume <v>, whose attach is written`, `state <at>: a shard write precedes the settling write of process <p>`, `state <at>: the settling write of process <p> clears the spare it retired` and `state <at>: the settling write of process <p> precedes a shard write of process <q>`, each value written as Python's `str` writes it. The naming test reads the model's convention that the first volume of shard `s` is volume `s` and that a process holds a `dver` above 0 only in a flip, from its read of the volume it displaces until its naming write of that volume is acknowledged; the lost reply of that write is judged on the record of the volume the process's `shard` names. A shard version and its count of settling writes compare exactly where their sum passes 4,300 digits. The Rust `left_out` takes the ITF states and reads each one through `plain` before its walk, as the writer's `run` does (line 384), and it returns a `Refusal` of one of the six classes that `run` catches (385), in the order Python raises them. Values compare, hash and index as Python's do: `1`, `true` and `1.0` are one value and one key, a map is unhashable, a sequence and a text take an integer index. A map is searched by a scan, so building or comparing a map of `n` keys makes about `n * n / 2` comparisons; the maps of a loss state hold a few keys each. The cases of `crates/kestrike-tools/src/fixtures/loss_tests.rs` hold the pair over the rows of `crates/kestrike-tools/src/fixtures/loss_recorded.json`: the 33 calls of the self-test's case of the six interleavings, the rows of the branches and the readings that case does not reach, and each committed trace of `crates/kestrike/src/failover/loss_replay_fixtures`. The document's head records the commit, the blobs of the Python file and of `scripts/test-quint-check.py`, the Python release 3.9.25, the locale and, as `command`, the recorder, which runs only on a commit whose self-test still holds the case of the six interleavings, such as the recorded commit; `the_recorded_document_names_the_blob_of_the_tree_s_loss_writer` fails once the Python file's blob differs from the one the head names. An edit of the Python function is made in the Rust module in the same pull request: the edit is committed on top of the recorded commit, and its rows are recorded by the recorder run at the top of a clean checkout of that commit, whose blob the head then names. The Python function stays until the writer's tool lands. Stated differences: the words of a refusal are the Rust module's, where `run` writes the exception's `repr` (386); a `#bigint` of a decimal digit outside ASCII refuses with `Class::ValueError`, where Python reads the digit (171); a `#bigint` of more than 4,300 digits refuses with `Class::ValueError`, where an interpreter with Python's default limit lifted reads it (171); a `#bigint` of `Infinity` or `-Infinity` refuses with `Class::ValueError`, where Python raises `OverflowError`, which `run` does not catch (171); `plain` refuses with `Class::RecursionError` a container it reaches that is nested inside `json::MAX_DEPTH`, 1,000, others, the state at depth 0 and the arrays that carry a `#map`'s pairs or a `#set`'s members counted as `json::parse` counts them, so a parsed document never reaches the refusal, where the interpreter raises `RecursionError` at its own recursion limit, which counts the script's frames too: at the top of a script under Python 3.9.25 `plain` raises from about 500 nested containers, so between about 500 and 1,000 the script refuses a trace that the Rust module reads; and a text inside a sequence or a map that a sentence names, or a key a refusal names, is written by `Text::repr`, which writes a code point that Unicode 13.0 leaves unassigned as it is, where Python 3.9 escapes it, as the row `a process keyed by a tuple of an unassigned code point is named so` pins. |
| `crates/kestrike-tools/src/genmc/identity.rs` | `scripts/judge-rc11.py` | The shape of a recorded file in the toolchain record: `recorded_gap` in both, with its sentences `names no <field> for <member>` and `holds no SHA-256 <digest> for <member>`. |
| `crates/kestrike-tools/src/genmc/identity.rs` | `verification/genmc/provision.sh` | The toolchain record that the recipe's inline program writes and the Rust module checks: the digest of the `genmc-std` tree, `tree` in both; the libLLVM that `ldd` reports for the `genmc` binary, `loaded_llvm` in both, the first line whose name starts with `libLLVM`, resolved, where the Rust module passes over such a line with no target and the recipe takes it; and the fields `release`, `commit-hash` and `LLVM version` of `rustc -vV`, which the recipe records and `rustc_identity` reads. |
| `crates/kestrike-tools/src/genmc/judgment.rs` | `scripts/judge-rc11.py` | The verdict words of the exit codes, `VERDICTS` in the Python file and `verdict` in the Rust module, and the revision a receipt names, `git_revision` in the Python file and `revision` in the Rust module: the output of `git -C <top> rev-parse --verify --quiet HEAD^{commit}` with white space stripped where Git exits 0 and prints 40 or 64 lowercase hexadecimal digits, and `null` otherwise, asked where `--revision` is absent, empty or the `--` that `--revision=--` gives. The Rust module starts Git through `output` of `crates/kestrike-tools/src/git.rs`, the first `git` on the `PATH` of the environment it is given, which sets `GIT_NO_REPLACE_OBJECTS=1` and gives Git the null device as its standard input, and refuses a start under an ignored SIGCHLD; the Rust module decodes Git's two streams as UTF-8 whatever the locale and the Python file decodes them in the locale's encoding, UTF-8 under the rows' locale, and for a stream that is no UTF-8 there the Rust module ends with one line and exit 1 where the Python file ends with a traceback and exit 1; a Git that cannot start is one line and exit 2 in both, with the words of the operating-system error. `git_revision` of the module `scan_barriers` holds the same rule for the barrier scan's revision; the Rust module keeps its own `revision`, since it ends a Git that cannot start with exit 2 and the words of the operating-system error and a stream that is no UTF-8 with exit 1, where `git_revision` gives one refusal of text for both. The writes of `report.json` and `receipt.json` go through `write_receipt` of `crates/kestrike-tools/src/hit_gate/write.rs` in the Rust module and through `write_output` of the Python file; the writer's refusal names the path as `'<path>'` in the Rust module and as `PosixPath('<path>')` in the Python file. |
| `crates/kestrike-tools/src/genmc/refusal.rs` | `scripts/judge-rc11.py` | The judge's refusal and its completions, `Refusal`; the interrupted exits, `INTERRUPTED`; `read_json`; and `single`, under the same names in both. |
| `crates/kestrike-tools/src/hit_gate/constants.rs`, `crates/kestrike-tools/src/hit_gate/read.rs` and `crates/kestrike-tools/src/hit_gate/refusal.rs` | `scripts/hit-gate.py` | What the scripts that load the Python file read first, under the same names in both: `read_file` and `read_open`, and the constant `READ_LIMIT`. Under other names: the exception `Refusal` is `Refusal` with its kind `Kind::Refused`; the path written as `{path!r}` in `read_file`'s refusals is the `Form` its caller passes, `Form::Text` for a string and `Form::Path` for a path object. The Python file's `read_open` ignores a failed close of the descriptor, where the Rust module returns a fault. The Rust module's `read_file` passes `O_NOCTTY` to its open beside `O_NONBLOCK`, where the Python file's passes `O_NONBLOCK` without it (line 23), so the Rust module's open of a terminal device leaves the process's controlling terminal as it was. A refusal of `read_file` for a failed open ends in the system's text alone, where the Python file writes the whole `OSError`, `[Errno N] <text>: '<path>'` (line 25), and for a path that holds a NUL byte in the standard library's text, where the Python file writes the `ValueError`'s; a path that holds a code point Unicode 13.0 leaves unassigned is written as it is in a refusal, where the Python file under Python 3.9.25 writes its escape. |
| `crates/kestrike-tools/src/hit_gate/tree.rs` | `scripts/hit-gate.py` | The walk of an evidence tree, under the same names in both: `plain_tree` with `TREE_ENTRIES` and `TREE_DEPTH`, with its eight sentences and the order in which it gives them: the root's status read without following a link, a stack of directories whose last is listed first, a listing that takes at most one entry past the budget left and ends before an entry is examined, the count ahead of the entry's status, each status read by path without following a link, the depth before a directory is pushed, then the kind and the size against `READ_LIMIT`. An entry is named by its path below the root, joined by `/` and written by `repr`. Under other names: the Rust module's private `walk` takes the two bounds and the listing that `plain_tree` passes. The Rust module writes the system's text of the error behind the colon of the three sentences that end in one, where the Python file writes the whole `OSError`, `[Errno N] <text>: '<path>'` (lines 77, 85 and 94 of the Python file); it returns a fault of its own sentence, `<what> names a path that holds a NUL byte`, for a root that holds a NUL byte, where the Python file raises `ValueError` (line 74); and it writes a code point that Unicode 13.0 leaves unassigned as it is in an entry's name, where the Python file under Python 3.9.25, whose tables are of Unicode 13.0, writes its escape (lines 94, 97, 100 and 102). Entry names decode alike where the Python file's file system encoding is UTF-8 with `surrogateescape`; the code point difference above applies after decoding. |
| `crates/kestrike-tools/src/hit_gate/write.rs` | `scripts/hit-gate.py` | The write of a receipt behind `--output`: `write_receipt` in both, for a path given as a text, which is the one form held; each sentence opens with `--output` and the path's `repr`, and the argument and the folded parent that the second refusal prints decode alike in both where the Python file's file system encoding is UTF-8 with `surrogateescape`, the difference of unassigned code points below applying after the decoding. In the Python file's order: the refusal of a path with a `..` component, ahead of every read and create (line 114); the refusal of a parent that is a symbolic link, a dangling one included, by `lstat` of the folded parent, where an absent parent, a parent below a file, a loop and a NUL byte are no link (line 116); the refusal of an entry at the folded path that `lstat` finds and that is no regular file, where an absent entry passes (lines 117 to 121); then a sibling in the folded parent named `.`, the last component, `.` and eight letters of `a` to `z`, `0` to `9` and `_`, created exclusively at mode 0600 for reading and writing without following a link and drawn again while the name is taken (line 122); mode 0666 less the umask on the open sibling (lines 124 to 126); the text written, synced and closed ahead of the rename over the folded path (lines 127 to 131); and the sibling's removal attempted on any failure after its create (lines 132 to 134). Each step of both acts on the path by name, and the Rust module's caller trusts the path's directory, each directory above it and, for a relative path, the working directory. The Rust module's private `staged` holds the steps from the sibling's create on and takes the check of the soft file size limit, the sync and the rename as parameters; a text over that limit fails the write before its first byte with `EFBIG` and the sibling removed, the Python file's own outcome (its write fails with `File too large`). Stated differences: the umask is read from `/proc/thread-self/status` and left as it is, where the Python file sets it to 0 and back, and a failed read is a fault (lines 124 and 125); a failed query of the soft file size limit is a fault of the write, a query the Python file does not make (line 127); the letters come from the kernel's random bytes, and a failed read of those bytes is a fault of the sibling's create, at most 10,000 names are drawn where Python 3.9.25 draws up to `tempfile.TMP_MAX`, and the sibling's path is not made absolute (line 122); at an interrupt the Python file removes the sibling and the Rust module leaves it (line 132); a failed removal joins the sentence, where the Python file raises the removal's error in place of the first (line 133); each failure that is no refusal is a `Refusal` of kind `Kind::Fault` with the Rust module's sentence `--output <repr> is not written: <step>: <error text>`, the system's text where the failed call returns an error code and the error's own text otherwise (the standard library's for a NUL byte, `it names no umask` for a thread status with no readable `Umask:` line, `no free name was found` for no free sibling name), where the Python file raises the interpreter's exception with `[Errno N]` and the sibling's drawn name, or `ValueError` for a NUL byte at line 118; after a failed write, the Python file's close of its stream writes the pending bytes again and can raise that later error in place of the first, where the Rust module writes once and reports the first write error when the close succeeds (lines 127 to 130); the text is written as its UTF-8 bytes, where the Python file encodes it in the locale's encoding (line 127); a failed mask read or mode closes the sibling's descriptor, which the Python file leaves open (lines 124 to 126); and a path that holds a code point Unicode 13.0 leaves unassigned writes it as it is in a sentence, where the Python file under Python 3.9.25 writes its escape. |
| `crates/kestrike-tools/src/hook/guard.rs` | `chaos/tests/test_ordering.py` | The rule of a possible AWS account number, twelve ASCII digits with no ASCII letter or digit beside them, or three groups of four joined by `-` with no ASCII letter, digit or `-` beside them: the byte tests of `account_number` in the Rust module and the regular expression of the local `account_number` of the case `test_no_string_of_a_receipt_holds_what_the_hook_reads_as_an_account_number` in the Python file; and the walk over each key, string and integer a record decodes to, with a Boolean, a float and null skipped: `record_values` in the Rust module and `decoded_values` in the Python file. |
| `crates/kestrike-tools/src/hook/table.rs` | `crates/kestrike-tools/src/verify_receipts/admit.rs` | The inputs of the receipt admission, a change to which selects the hook's rows `select-tests check` and `verify-receipts admit`: `selection_input` of the hook's module, and what `admit` of the verifier reads from the tree and takes from its own image. The hook's list is the eight paths of `SELECTION_INPUTS` (`scripts/test-inventory.json`, `scripts/test-registry.json`, `verification/obligations.json`, `verification/control-less.json`, `.github/workflows/agent-checks.yml`, `verification/atomics/census.json`, `quint/check.py` and `verification/verus/inventory.json`); a judge script `scripts/judge-<name>.py` and a checker's `verification/<name>/expected.json` (`SELECTION_PATTERN`); each path under `verification/intake/` (`INTAKE_PREFIX`); the verifier's sources under `crates/kestrike-tools/src/verify_receipts/` and `crates/kestrike-tools/src/control_text/` and its two tool roots, `crates/kestrike-tools/src/tools/verify_receipts.rs` and `crates/kestrike-tools/src/tools/verify_receipts_child.rs` (`VERIFIER_PREFIXES`, whose third prefix matches both roots); each path at or under the three directories of `ADMISSION_MODULES`, which are `crates/kestrike-tools/src/kani/` (the library of the tool `judge-kani`, whose word `profiles` `kani_declaration` of `crates/kestrike-tools/src/verify_receipts/checker.rs` starts), `crates/kestrike-tools/src/tla_check/` (`tla_check::cases` in `runner_cases` of `crates/kestrike-tools/src/verify_receipts/catalog.rs`, and `definitions`, `cases`, `completes`, `configuration`, `checked`, `statements` and `safety` in `tla_properties` of `crates/kestrike-tools/src/verify_receipts/models.rs`) and `crates/kestrike-tools/src/judge_quint/` (`blocked_cases` in `quint_blocks` of the verifier's module); each path under the selector library `crates/kestrike-tools/src/selector/` (`SELECTOR_PREFIX`); each path at or under the Quint runner's library `crates/kestrike-tools/src/quint_check/` (`QUINT_CHECK_PREFIX`); and the census tool, which the admission starts through `bounded-start`, at or under `crates/kestrike-tools/src/classify_atomics/` and `crates/kestrike-tools/src/control_text/` (`CENSUS_DIRS`) and in the five files of `CENSUS_READS`: `crates/kestrike-tools/src/tools/classify_atomics.rs`, `crates/kestrike-tools/src/production_text.rs`, `crates/kestrike-tools/src/rust_text.rs`, `crates/kestrike-tools/src/bounded_start.rs` and `crates/kestrike-tools/src/tools/bounded_start.rs`. The cases `a_judge_script_change_runs_selection_checks`, `each_admission_input_runs_its_checks`, `each_module_the_admission_reads_in_its_own_process_runs_the_admission` and `a_path_beside_a_module_the_admission_reads_selects_the_links_check_alone` of `crates/kestrike-tools/src/hook_tests.rs` hold the hook's list to these paths. No case compares the list with the verifier's reads: an editor who gives the admission a read of a further file of the tree or of a further module of the crate adds its path to the hook's list, to those cases and to this row. |
| `crates/kestrike-tools/src/judge_quint/command.rs` | `crates/kestrike-tools/src/verify_receipts/checker.rs` | The two words of the tool `judge-quint` the receipt verifier starts for the job `quint`, each from its own image through `bounded-start` under the limit its caller holds, crediting exit 0 with an empty standard error alone: `derive --evidence=<directory>`, with `--revision=<revision>` for a given revision, in `derive_checker_receipt`, whose one line is a JSON object with the members `report` and `receipt`, the join's run handed to the tool as `GITHUB_RUN_ID` and `GITHUB_RUN_ATTEMPT` with `QUINT_HOST_RUN` removed; and `model-files` in `checker_inputs`, one repository path a line, each line ended by a line feed, which `model_files` of the tool's module writes and `repository_paths` of the verifier's module reads. The verifier refuses, with `judge-quint model-files printed <text>, which is no list of repository paths`, an output with no final line feed, a line that stands twice, and a line that is blank, absolute or holds an empty, `.` or `..` component, and joins each path to the checkout's top. `the_quint_lane_binds_each_path_the_built_judge_lists` of `crates/kestrike-tools/tests/verify_receipts_starts.rs` holds the pair for `model-files` on the built binary. Every other end of a start is the verifier's `Crash`. |
| `crates/kestrike-tools/src/judge_tlc/command.rs` | `crates/kestrike-tools/src/verify_receipts/checker.rs` | The words of the tool `judge-tlc` the receipt verifier starts for the job `tlc`, each from its own image through `bounded-start --seconds 60 --bytes 67108864` (`TLC` of the verifier's module), crediting exit 0 with an empty standard error and one JSON document alone: `derive --evidence=<directory> --revision=<revision> --profile=<module>` in `derive_checker_receipt`, whose one line is a JSON object with the members `report` and `receipt` (the tool writes it with sorted keys and one line feed, exit 0 whatever the report's code, the judgment away from the lane's host), with the text `None` for a revision the caller does not give, since the word needs the option; and `profile-cases --profile=<module>` in `CheckerJudges::names`, one JSON array of the case names in name order. For the files a TLC receipt binds the verifier calls `judge_tlc::model_files`, the function behind the word `model-files`, in its own process. Every other end of a start is the verifier's `Crash`. |
| `crates/kestrike-tools/src/judge_tlc/run.rs` | `scripts/rust-lane.sh` | The runner command the `tlc` lane writes into `tlc.argv`, one word a line: `bash scripts/tool.sh tla-check --jar <jar> --workers <workers> --tier <profile> --output <output>`, the jar and the output recorded resolved, which `command_rules` rebuilds from the identity record and the registry's `workers` and compares the fixed words literally, the interpreter by its `bash` basename, and the jar and output under the host or off-host path rules; and the files `tlc.exit`, `tlc.txt` and `results.json` the lane leaves beside it. |
| `crates/kestrike-tools/src/kani/command.rs` | `crates/kestrike-tools/src/verify_receipts/checker.rs` | The documents the receipt verifier reads from the tool `judge-kani`, started from its own image through `bounded-start`: `profiles`, one JSON object that maps each of the two profiles to its list of harness names, then a line feed; `cases --profile <module>` and `evidence-files --profile <module>`, one name a line, each line ended by a line feed; `committed`, one JSON array of the committed paths below the checkout's top, then a line feed; and `derive --evidence <dir> --revision <revision> --profile <module>`, one JSON object with the members `report` and `receipt`, judged away from the lane's host. The verifier takes a start that exits 0 with nothing on standard error and reports every other end as a crash. |
| `crates/kestrike-tools/src/kani/declaration.rs` | `crates/kestrike-tools/tests/rust_lane_checkers/kani/fixture.rs` | The batch plan and its evidence names: `batches` and `batch_files` in the Rust module, `harnesses` and `planned` in the case file. The fixture expands harness names from the declaration, sorts the selected names, and starts a new batch when the next harness's weight exceeds the remaining budget. A single batch uses unnumbered evidence names; multiple batches use names indexed from one. `the_kani_lane_runs_each_batch_in_order_in_its_own_process_and_records_it` compares the plan and evidence names with the lane's actual invocations and records. |
| `crates/kestrike-tools/src/kani/run.rs` | `scripts/judge-rc11.py` | The revision lookup, `git_revision` in both: `git -C <top> rev-parse --verify --quiet HEAD^{commit}`, the stripped output where Git exits 0 and it is 40 or 64 lowercase hexadecimal digits, else none. |
| `crates/kestrike-tools/src/orderings/built.rs` | `scripts/rust-lane.sh` | Which dependency file of the kernel crate's library stands for a build outside `cfg(test)`. The two rules differ on purpose, and an editor of one reads the other before feeding one side's file to the other. `verus` of the lane script runs `"${STABLE_CARGO[@]}" check --locked -p kestrike --lib --message-format=json-render-diagnostics`, takes the artifact messages of the library whose profile is no test, requires one file name among theirs that ends in `.rmeta`, and copies the `.d` file beside that `.rmeta` as `cargo.d`: a file whose rules name the `.d` and a `.rmeta`. The lane script copies the file's bytes and reads no path of it; the tool `judge-verus` reads them. The Rust module takes a file by its own rules, one whose output is named `libkestrike-<hex>.rlib`, which a build of the library writes into the same `deps` directory and a check does not, so `Record::read` refuses the lane's `cargo.d` as it refuses the `.d` file of a test build. `workspace` of the lane script holds the Rust module's rule and passes its file to that module: its `build` step runs `"${built[@]}" --message-format=json-render-diagnostics`, and the lane takes the artifact messages of the library whose profile is no test, requires one file name among theirs that ends in `.rlib`, copies the `.d` file beside that `.rlib` into its evidence with the file's time kept, and gives the copy's path to the suite's run as `WEAKEN_BUILD_RECORD`. The case of `crates/kestrike-tools/tests/weaken_orderings/check.rs` that runs the check on the checkout passes that path as `--record`, so `Record::read` reads a file with a rule for `libkestrike-<hex>.rlib` and compares the sources' times with the time rustc left. The variable's name stands in both files, and `the_workspace_suite_runs_through_the_peak_runner_and_holds_the_library_to_its_bound` of `crates/kestrike-tools/tests/rust_lane_build.rs` holds the lane's word to the case's constant. |
| `crates/kestrike-tools/src/orderings/verdicts.rs` | `crates/kestrike-tools/tests/rust_lane_checkers/genmc.rs` | The Cargo status line of a GenMC case build that compiled the kernel package, `^\s*(?:Checking\|Compiling) genmc-kernels v`: `GENMC_REBUILT` in the Rust module and `REBUILT`, which `a_genmc_case_list_runs_only_its_cases_and_leaves_no_receipt` reads, in the case file. |
| `crates/kestrike-tools/src/plants/judge.rs` | `scripts/rust-lane.sh` | The call of the judge behind a plant run: `plants` of the lane script starts `bash scripts/tool.sh plant-runner judge --score=<evidence>/score.json --work=<work> --summary=<summary> --runner-exit=<code> --workers=<workers>` and one `--plant=<id>` for each plant named to the lane, each option joined to its value, and `TABLE` of the Rust module reads those six options. The lane takes `<work>` from the first line of the runner's standard error that starts with `work: `, the line `run` of `crates/kestrike-tools/src/tools/plant_runner/runner.rs` writes once the checks pass and ahead of every progress line, and passes an empty `--work` where no line starts so; the judge then refuses the score with `the run named no work directory, so no record of a proof rerun is read`. The lane reads the judge's exit and standard output: exit 0 credits the run, and any other exit fails the lane with `the plant score is not credited: ` and the judge's one line, or `the judge read no score it could judge; see score.json` where the judge printed nothing, as it does at exit 2. The runner writes the work directory's path into that line as text, so a path that holds a line feed or bytes outside UTF-8 reaches the judge altered, and the lane is red for a run in such a directory. `crates/kestrike-tools/tests/rust_lane_plants/` holds the lane's words of the call against a stand-in of the judge, and `crates/kestrike-tools/tests/plant_runner/judged.rs` holds the judge's reading of them; no test starts the lane with the tool's judge. |
| `crates/kestrike-tools/src/plants/roots.rs` | `scripts/rust-lane.sh` | The call of the tool behind the selection rule and the form of its answer: `named` of the lane script's `plants_due` starts `bash scripts/tool.sh plant-runner roots --cargo=<path> <tree> crates/kestrike` from the checkout's top with the null device as its standard input, where `<path>` is what `rustup which --toolchain "$STABLE" cargo` printed in `plants_due` or the empty word, reads the standard output as one JSON object where the tool exits 0, and takes every other exit as no answer for the tree; `target_roots` of the Rust module reads the option and those two arguments, answers for no tree where the path is empty, and prints that object, each test target's name with the list of its root, relative to the tree, and whether a walk starts there, which `place` of the lane script reads as the pair of `root` and `sound`. The crate's path stands in the lane script alone, as `library`. The cases of `crates/kestrike-tools/tests/plants_due.rs` start the lane over a stand-in launcher that starts the tool, so they hold the two sides together, and `crates/kestrike-tools/tests/plant_runner/roots.rs` holds the tool's line for each spelling of a manifest. |
| `crates/kestrike-tools/src/plants/suspects.rs` | `crates/campaign-supervisor/src/campaign/seeds.rs` | The form of a suspect's key, which `test_source_panic` reads for a panic as the text behind `panic: ` up to its first `:`, where the supervisor cuts a panic's claim at its first `: `: the class, `: ` and, for a panic, the text ahead of the first `: ` of its claim. `caught` of `crates/kestrike/src/sim/unwind.rs` writes the claim: `file:line:column` from the location its hook's `location` recorded, or `an unknown location` where no recorded panic matches. The supervisor keeps the longest character prefix of the class-and-identity key within its 256-byte `KEY_BOUND` budget. It charges six bytes for U+0000 through U+001F, two for a quote or backslash, and the UTF-8 width otherwise. A profile's keys past its 256th are `other` (`KEYS`; `OTHER` of `crates/kestrike-tools/src/plants/status.rs` reads the same word). The class words of a suspect: `violation` and `panic`, the two that can catch (`CATCH_CLASSES`; `test_source_panic` keeps a panic in a test source from catching), and `replay differs` (`REPLAY_DIFFERS`). The case `each_class_word_stands_as_the_literal_by_which_the_supervisor_makes_its_class` of `crates/kestrike-tools/src/plants/suspects_tests.rs` reads the supervisor's file as source text with the tools crate's token reader and holds each of the three words to the literal by which that file makes its class, at four arms. In the one `fn ending`, the arm `Some(Run::Panicked(_))` returns `Ending::Suspect("panic".into())`, which the case holds to `PANIC`, and the arm `Outcome::Violation` returns `Ending::Suspect("violation".into())`, the other word of `CATCH_CLASSES`, whose order is free. In the one `fn compared`, the arm `Some(replayed)` returns `Some((.., Some(replayed)))` and the arm `None` returns `Some((.., Some(Block { code: Some(code), ..Block::default() })))`, each headed by the string literal, cooked or raw, of `REPLAY_DIFFERS`; the case holds the tokens of each inner `Some(..)` to those, one trailing comma apart. The file holds the words `fn ending` and `fn compared` once each, a macro's input included: `fn ending` directly in a group at file scope whose item starts with `impl`, and `fn compared` at file scope. The case refuses a function whose first brace group behind its name, or a group around its name, holds the input of a macro, and a function with a square group that starts with `cfg` or `cfg_attr` on it or inside its body. An arm read without a leading `return` stands in a match that the case reads as ending its function: by its tokens the match is the function's last expression, or the whole result of an arm of such a match. The case refuses an arm, read with a leading `return` or without one, where a group on the path from the arm's match up to the function's body has a `\|`, an `async` or an `fn` ahead of it in its own statement, as the body of a closure, of an `async` block or of a nested `fn` has, or holds the input of a macro. That rule also refuses two forms whose `return` does leave the function: a statement with a binary `\|` ahead of a group on the arm's path, and a comma list whose earlier element holds a closure. The case refuses an arm that is absent from its function or stands twice in it, a result of another form and another word. It also counts the string literals of the three words in each function: `fn ending` holds each of the two catch words once and the word of `REPLAY_DIFFERS` at no place, and `fn compared` holds the word of `REPLAY_DIFFERS` twice and neither catch word, so the case refuses another place of either function that writes one of the three words as one string literal. The count compares a literal's source text, so the case refuses a cooked string literal of either function that holds an escape other than `\n`, `\r`, `\t`, `\0`, `\\`, `\'` and `\"`. The case reads string literals as the file writes them and the named arms of the two functions: it does not hold a class word built from pieces or from a byte string, an arm with a guard ahead of a read arm, or a disabled twin of a function under a raw identifier. Inside either function the digest below fails such an edit; a twin outside both items changes no digest. The case also holds each of the two functions to a digest that `DIGESTS` of the cases' file records: the SHA-256 of the function's item as the token reader's words, each behind its length in bytes, and of the place of each sign token that the next sign token follows with no byte between them. The item runs from the first token behind the last brace group or `;` ahead of the first brace group behind the function's name, which the case reads as the body, to that group's closing brace: the doc comments and attributes ahead of the `fn`, the signature and the body. Where a `>` or a `,` follows that group, as one follows a braced const argument, the case refuses the function and prints no digest, so that form reaches no record. Where no brace group or `;` stands ahead of the function in its group, the item starts at the group's first token and holds the group's inner attributes and inner doc comments. The case reads each CRLF as a line feed for the digest. An edit of white space or of a plain comment keeps a digest where it keeps the item's words and the pairs of sign tokens that stand together; every other edit of either item changes its digest, the text of a doc comment included. Where the case finds a function's declaration as this row states it and the item's digest differs from its record, the case fails with the function's name and the item's digest; it fails the same way where `DIGESTS` holds no record of a function or two of one, and it fails where `DIGESTS` holds a record of another function. The reader's rules pass forms in which a function returns another class than the case reads: an operator ahead of a match with a braced scrutinee, an arm written in the tokens of an attribute other than `cfg` and `cfg_attr`, an attribute macro on the function, and a const argument's brace group in the return type, which the reader takes for the body. The digest fails each of them: the last by its refusal of a braced const argument, the others until a new digest is recorded. A matching digest shows that an item's tokens are the recorded ones. Neither it nor the reader's pass shows which expression gives a function its result, so that reading is the editor's. The editor reads the rules of this row against the function as it now stands, the expression that gives the function's result included, brings the reader's rows to it where the pairing changed, and only then records the printed digest. The digest holds the tokens of the two items and nothing outside them: an inner attribute of the file or of the `impl` block that stands outside the item, an item the functions call, an impl that gives one of their operators its meaning and the definition of a macro they call change no digest. A change of a word on either side fails the case, which names the word, both files and this row; the refusal of an escape names the function, the line, both files and this row. The case `a_word_or_a_form_changed_at_one_producing_arm_fails_the_class_word_reading` beside it plants such changes in copies of the supervisor's text, each at a text that stands there once. In such copies the case `each_clause_of_the_statement_rule_decides_whether_a_return_leaves_its_function` plants the forms of the rule for a group on an arm's path, and the case `a_watched_function_behind_a_macro_or_a_nested_fn_fails_the_class_word_reading` plants a watched function behind a macro's input, outside its place or under a `cfg`, and an arm without `return` inside a nested `fn`. The case `an_edit_of_a_watched_function_s_tokens_changes_the_digest_of_that_function_alone` plants edits that the reader's rules pass: white space, plain comments, a CRLF on a doc line and an item planted ahead of a function or behind one keep both digests, and a changed token of one function changes that function's digest alone. It also plants a braced const argument in each function's signature and reads the digest's refusal. After a change of either file, run `cargo test -p kestrike-tools --lib -- plants::suspects` on a Linux host and read the `ok` line of each of the five cases: the `plants` module is built on Linux alone, and on another host the command selects none of the five. The `workspace` job runs the five among the crate's cases once its workflow is enabled. An edit that changes a word in either file changes its constant in the tools crate (`CATCH_CLASSES`, `PANIC` or `REPLAY_DIFFERS`), for `panic` also the prefix `panic: ` that `test_source_panic` strips, and the words where the run's rules in `crates/kestrike-tools/src/plants/help.md` state them; an edit of a word in the supervisor's file also changes its function's record in `DIGESTS`. `violation` and `panic` are also the serialized `FindingKind` labels of `crates/campaign-supervisor/src/record/finding.rs`: `finding_of` of `crates/kestrike-tools/src/plants/suspects.rs` confirms a suspect by a finding whose `kind` equals the suspect's class, and `shown` of the supervisor's file compares both words again. The case reads neither, so a change of `violation` or `panic` also needs a review of those comparisons and of the findings already stored. |
| `crates/kestrike-tools/src/qualified_envelope/records.rs` | `crates/spdk-sys/native/select.rs` | Which lines of an install record are its controlled build's lineage: a line that starts with one of `Source: `, `Patches: `, `Build inputs: `, `Compilers: `, `Configure: ` and `Archive: `, which `LINEAGE_LINE` of the Rust module matches at a line's start and which `LINEAGE` and `ARCHIVE` of `crates/spdk-sys/native/select.rs` hold as prefixes. `crates/spdk-sys/native/install.sh` writes the six lines into the record. `lineage` of the Rust module takes a record that holds one such line as one with a lineage and names it by the SHA-256 of the record's bytes, else by `unrecorded`; `select.rs` parses the values of the same lines. The two files share the six prefixes and no rule for a line's start: the Rust module takes `\r\n`, a lone `\r` and `\n` as line ends, where `select.rs` splits at `\n` alone, so for a prefix behind a lone `\r` the Rust module names the record by its digest where `select.rs` reads no lineage line. A change to the set of prefixes changes both files. |
| `crates/kestrike-tools/src/qualified_envelope/records.rs` | `scripts/rust-lane.sh` | The lineage identity of an install record: `native_identity` of `scripts/rust-lane.sh` sets `NATIVE_LINEAGE` to the SHA-256 of the record's bytes where `grep -E` finds a line that starts with `Source: `, `Patches: `, `Build inputs: `, `Compilers: `, `Configure: ` or `Archive: `, and `lineage` of the Rust module refuses a run whose `--lineage` is another value than that digest, or than `unrecorded` where no such line stands. The two files share the six prefixes and the SHA-256 of the record's bytes, and no rule for a line's start: `grep` starts a line behind `\n` alone, where the Rust module also starts one behind a lone `\r`, so for a record whose lineage line stands behind a lone `\r` the lane passes `unrecorded` and the Rust module refuses it with `the record is stale` and writes no envelope. The lane passes `NATIVE_LINEAGE` as the run's lineage, so the two definitions change together. |
| `crates/kestrike-tools/src/quint_check/` | `quint/check.py` | Case declarations and projections, module order, family dispatch, constants, input texts and command arguments. The command `quint-check cases` of `crates/kestrike-tools/src/quint_check/listing.rs` lists the cases with the members `FIELDS` names, the fields of the script's `Case` in their order, then `inputs` (the script's `inputs` of the case) and `module` (a join case's projection module), and places the run table's families by the module order `ORDER`; `crates/kestrike-tools/tests/quint_cases.rs` holds the listing equal to the script's `cases()`, `inputs` and projection modules member by member, so a field the script adds, drops or moves fails the listing. The session family takes its witness names from `quint/session.qnt`; its replay binds no committed traces. It generates reach cases in witness order, applies each mutation to its unique target, checks the replay bindings and builds the typecheck, replay, simulation and TLC arguments. Session model reads use strict UTF-8 and report I/O or decoding errors with the path. A simulation without an invariant returns a refusal; the script includes `None` and fails at child start. A case of every command refuses `true` and `false` as its invariant or temporal property, with a sentence for a case other than a tlc case, and refuses a comma list whose every item is `true` or `false`; the script refuses them for a tlc case alone, and Quint 0.33.0 checks no property for either word. A simulation requested without witness text also returns a refusal; the script loads those names itself. A family's replay binds no traces, is pending, or is bound to a declaration of committed traces; a bound replay's inputs first bind its trace directory to the declaration: the trace names byte for byte, each declared member but `model_sha256` by Python's `==` with an absent recorded member read as null, the recorded `model_sha256` against the digest of the model's bytes, and one state more than the declared steps, with the script's sentence for each fault. A replay named `detect-witness-replay` binds the declaration that the family registered as `detect` gives it, whatever family owns the case, as `replay_traces` of the script selects the witness traces by the case's name ahead of its family; a dispatch table that registers no bound `detect` refuses that replay with the pending replay's sentence, a table the script does not have. The binding reads each trace and model once, refuses a link at its name and a file over 64 MiB, digests a model's bytes and decodes a trace as strict UTF-8; a malformed trace keeps the script's sentence head with the library's reason. `Trace::new` refuses a declared `steps` that is no integer, where the script counts with a declared `24.0` or `true`. The shared forms in `crates/kestrike-tools/src/quint_check/forms.rs` follow `quint/allowance_check.py` (case groups, mutation and argv) and `quint/creation_check.py` (replay argv). The Rust declarations are typed. A projection returns all cases or the first refusal, with its own message for an invalid `BOUND`. Conversion allows 4,300 digits: a lower interpreter limit can refuse an accepted bound; a higher or disabled limit can admit a refused one. The tests read `crates/kestrike-tools/src/quint_check/case_recorded.json`, `crates/kestrike-tools/src/quint_check/names_recorded.json`, `crates/kestrike-tools/src/quint_check/session_recorded.json`, `crates/kestrike-tools/src/quint_check/loss_recorded.json`, `crates/kestrike-tools/src/quint_check/command_recorded.json` and `crates/kestrike-tools/src/quint_check/traces_recorded.json`, whose head also names the blob of each committed trace of the declared directories, each declared model and each module `quint/check.py` loads; each recording names the commit and the blob of `quint/check.py` it was recorded from, and the reader holds each recording to that head and compares it with no file of the tree, so an edit of the runner fails no Rust case by its blob. Family modules contribute the names, mutation rows and creation replay row. After a runner edit that changes a recorded row, regenerate all four recordings with Python 3.9.25 at the changed commit using the [case recorder](https://github.com/ahrav/kestrike/pull/1906), [names recorder](https://github.com/ahrav/kestrike/pull/1939), [session recorder](https://github.com/ahrav/kestrike/pull/2079) and [traces recorder](https://github.com/ahrav/kestrike/pull/2128). A runner edit also requires each `crates/kestrike-tools/src/quint_check/<family>_recorded.json` of allowance, board, burst, capture, claims, creation, custody, episode, escrow, gate, grace, identity, lookup, marklog, mempool, parked, reclaim, register, report, saturation, settle, watchdog, watermark and window to be recorded again, and an edit of `quint/<family>_check.py` requires that family's, as the paragraph under this table states. A runner edit also requires `crates/kestrike-tools/src/quint_check/loss_recorded.json` to be recorded again with the [loss recorder](https://github.com/ahrav/kestrike/pull/2111), as the row of `crates/kestrike-tools/src/quint_check/loss.rs` states. A runner edit also requires `crates/kestrike-tools/src/quint_check/command_recorded.json` to be recorded again with the [command recorder](https://github.com/ahrav/kestrike/pull/2232), as the row of `crates/kestrike-tools/src/quint_check/command.rs` states. Refresh the names recording when a family edit changes recorded names, their order or a recorded result. Refresh the traces recording when a file its head names changes, whether or not the runner changed, so a family edit can need both the names and the traces recordings; run its recorder as a user that cannot read a mode-000 file, which the recorder checks, and update the count of loaded modules in `crates/kestrike-tools/src/quint_check/traces_tests.rs` when that set changes. An edit of `quint/replay.qnt` requires a new session recording. After an edit of `quint/session.qnt`, the session comparison skips the reach declarations, the simulation arguments and the session model copy digests until the session recording is refreshed. A changed witness roster also needs a new names recording and a matching pin. Use a fresh checkout with no cached Python bytecode. Write the outputs outside it and replace the recordings only after every required run succeeds and repeated outputs agree. If the number of names changed, verify the added and removed names and update the independent count in `crates/kestrike-tools/src/quint_check/names_tests.rs`. `crates/kestrike-tools/src/quint_check/endbind.rs` has no second holder in the tree: its rows were recorded from quint/endbind_check.py and quint/endbind_fixtures.py of the repository's history at the commit `6cba7cd51b7b9d869d373e3296f01ca84f9152b4`, which no file of this tree holds, and its tests read `crates/kestrike-tools/src/quint_check/endbind_recorded.json`, so a runner edit that changes a recorded row regenerates that recording too with the [endbind recorder](https://github.com/ahrav/kestrike/pull/2182), which reads both files from that commit with `git show`; after an edit of `quint/endbind.qnt` the endbind comparison skips the model copy digests until the recording is refreshed, and the trace binding case fails until the traces are written again. The judgment of a case's log and exit status, `judge` of `crates/kestrike-tools/src/quint_check/judge.rs`, holds the script's `judge` with `blocks`, `event`, `lasso` and `model_actions`; `terminals` is `outcomes` of `crates/kestrike-tools/src/tla_check/`, and the caller gives the session model's actions and witness names from one load. It refuses with the script's class (mismatch, incomplete, value or key) and, where the script composes the sentence, with the script's sentence; a value or a key that the interpreter raises in the script (a malformed `per_action` pair, an average `float` refuses, a number past 4,300 digits, a `BOUND` that `int` refuses, a loop over a state with no block) carries the library's words. A replay of a pending family refuses with the binding's sentence, where the script judges the replay's core counts against the traces the family declares. The cases of `crates/kestrike-tools/src/quint_check/judge_tests.rs` hold it to the rows of `crates/kestrike-tools/src/quint_check/judge_recorded.json`, whose head names the blob of every tracked file the recorder read. After a runner edit, regenerate it with Python 3.9.25 and the [judge recorder](https://github.com/ahrav/kestrike/pull/2159) in a scratch checkout that holds the edited `quint/check.py` and the modules it loads beside the two self-tests as the recording's commit holds them, and review each changed row before replacing the recording. After an edit of `quint/session.qnt`, the comparison of the live session model with the recorded actions and witness names skips until the recording is refreshed; the checks that its actions start with `init`, repeat none and each name an `action` line still run. |
| `crates/kestrike-tools/src/quint_check/allowance.rs` | `quint/allowance_check.py` | The allowance family's cases, input texts and argv. `CONSTANTS`, `WITNESSES`, `RUNS` and `MUTANTS` under the same names in both, two runs and three mutants, each mutant with its settings behind its `BOUND` (none of the three sets one); the Rust `RUNS` holds each run's name behind `allowance-run-`; `cases`, `inputs` and `command` of the Python file are `cases` of the Rust module and the shared forms `checked`, `mutant`, `settled`, `bindings`, `framed` and `instance_argv` of `crates/kestrike-tools/src/quint_check/forms.rs`; the recipe block of `case.qnt` is grouped by action, as `case::grouped` of `crates/kestrike-tools/src/fixtures/case.rs` writes it, behind the case's extra text, and the import binds every constant of `CONSTANTS` in its order, each at the case's setting where it has one, then the case's other settings. `crates/kestrike-tools/src/quint_check/allowance_tests.rs` holds the Rust module to the rows of `crates/kestrike-tools/src/quint_check/allowance_recorded.json`, recorded from the Python file, through the family's callbacks and through the dispatch; while `quint/allowance.qnt` differs from the blob the rows name, it passes over the model copy's digest and the application of the mutations. Stated differences: the model is read as strict UTF-8, where the Python file decodes it in the locale's encoding; a case other than a typecheck whose invariant is unset is refused, where the Python file gives an argv that holds no value at the invariant's place, and no case the Python file declares is such a case. |
| `crates/kestrike-tools/src/quint_check/binder.rs` | `quint/binder_check.py` | The binder family, lines 3 to 234: `CONSTANTS`, `FIXTURES`, `REPLAY_TEST`, `ACTIONS`, `OUTCOMES`, `BROKEN`, `ROLLBACK` and `UNLINK`; the recipe builders and `campaign`, a recipe of 225 actions; `fixture_recipes`, whose two recipes are the declaration's traces `campaign` and `lock_gap_prefix` on `binder.qnt` under the directory `FIXTURES` and the key `binder`, and the recipes the tool `binder_fixtures` writes; the 67 cases of `cases` in their order; `inputs`, the model's copy with each mutation applied to its one target and `case.qnt` with the constants overlaid by the settings and, for a recipe, the action `recipe = all { turn' = turn + 1, any { ... } }` with one branch for each distinct action; and `command`, whose replay argv is `cargo test -p kestrike --lib -- --ignored --exact bind::replay_tests::generated_traces_replay --nocapture`. The tool `binder_fixtures` of `crates/kestrike-tools/src/tools/binder_fixtures.rs` takes its two recipes from `fixture_recipes`, and the binder case `binder-campaign` runs the recipe of the trace `campaign`. The cases of `crates/kestrike-tools/src/quint_check/binder_tests.rs` hold the rules a self-test of `scripts/test-quint-check.py` holds beside them, and `crates/kestrike-tools/tests/fixture_writers.rs` holds the tool's traces to the committed ones byte for byte. No case compares the two copies of the cases. Stated differences: the model is read as strict UTF-8 with line endings made line feeds, and a read that fails names the model's path, where the Python file reads the locale's encoding; a check case with no invariant or an empty one refuses with `<name>: a binder check names an invariant`, where the Python file passes `None` or the empty text to the command line; a simulate case refuses with `<name>: a binder case runs no simulation`, where the Python file builds its verify command; and the tool copies the model's bytes unchanged beside each trace, where the Python file wrote the text it read with line endings made line feeds, writes Quint's trace to `../<name>.itf.json` from the trace's directory, removes an entry at that path before Quint runs, writes the rewrite to a new file it renames over the trace, ends a failure with one line `binder_fixtures: <message>` and exit 1 where the Python file ends with a traceback, exits 120 where it cannot write that line, and answers its command line with the usage and help of the fixture writers' parser, where `-h=` is a usage fault with exit 2 and the Python file's parser under Python 3.9 raised `IndexError` and ended with a traceback and exit 1. |
| `crates/kestrike-tools/src/quint_check/board.rs` | `quint/board_check.py` | The board family's cases, input texts and argv. `WITNESSES`, `RUNS`, `CREDITS` and `MUTANTS` under the same names in both, two runs, each a `runSafety` case with its `-reached` companion, and two mutants under the invariant `OrphanConservation`, `INVARIANT` in the Rust module; the Rust `RUNS` holds each run's name behind `board-run-`; `cases`, `inputs` and `command` of the Python file are `cases` of the Rust module and the shared forms `checked`, `mutant`, `instance` and `instance_argv` of `crates/kestrike-tools/src/quint_check/forms.rs`; the recipe block of `case.qnt` is one branch a turn, as `case::turned` of `crates/kestrike-tools/src/fixtures/case.rs` writes it, behind the case's extra text, and `BOUND` takes the case's setting or else the family's default as the text stands. `crates/kestrike-tools/src/quint_check/board_tests.rs` holds the Rust module to the rows of `crates/kestrike-tools/src/quint_check/board_recorded.json`, recorded from the Python file, through the family's callbacks and through the dispatch; while `quint/board.qnt` differs from the blob the rows name, it passes over the model copy's digest and the application of the mutations. Stated differences: the model is read as strict UTF-8, where the Python file decodes it in the locale's encoding; a case other than a typecheck whose invariant is unset is refused, where the Python file gives an argv that holds no value at the invariant's place, and no case the Python file declares is such a case. |
| `crates/kestrike-tools/src/quint_check/burst.rs` | `quint/burst_check.py` | The burst family's cases, input texts and argv. `WITNESSES` and `MUTANTS` under the same names in both, and the checked runs `RUNS`, which in the Rust module take their names and recipes from rows 0 and 1 of `RECIPES` of `crates/kestrike-tools/src/tools/burst_fixtures.rs` by position and hold the outcome texts of the Python file's `RUNS`, two runs in both; `cases`, `inputs` and `command` of the Python file are `cases` of the Rust module and the shared forms `checked`, `mutant`, `instance` and `instance_argv` of `crates/kestrike-tools/src/quint_check/forms.rs`; the recipe block of `case.qnt` is grouped by action, as `case::grouped` of `crates/kestrike-tools/src/fixtures/case.rs` writes it, behind the case's extra text, and `BOUND` takes the case's setting or else the family's default as the text stands. `crates/kestrike-tools/src/quint_check/burst_tests.rs` holds the Rust module to the rows of `crates/kestrike-tools/src/quint_check/burst_recorded.json`, recorded from the Python file, through the family's callbacks and through the dispatch; while `quint/burst.qnt` differs from the blob the rows name, it passes over the model copy's digest and the application of the mutations. Stated differences: the model is read as strict UTF-8, where the Python file decodes it in the locale's encoding; a case other than a typecheck whose invariant is unset is refused, where the Python file gives an argv that holds no value at the invariant's place, and no case the Python file declares is such a case. |
| `crates/kestrike-tools/src/quint_check/capture.rs` | `quint/capture_check.py` | The capture family's cases, input texts and argv. `REUSE`, `VISITED`, `RUNS`, `MUTANTS` and `KILLS` under the same names in both, with the two reach witnesses of `cases` as `WITNESSES`; each run is named as `RUNS` names it, `cxT1` first, and has the twin `<name>-reachable` whose `runWitness` is `not(<outcome>)` with no turn; each mutant is `capture-mutant-<name>` under the invariant that is its name up to the first `-`; `KILLS`, whose trace length is the index of the named action in the mutant's recipe plus 2, the Rust module naming the occurrence (the second `scan` for `UnitsExclusive`) and refusing the family's cases where the recipe holds fewer, or where a kill names no mutant, where the Python file ends at its load; `cases`, `inputs` and `command` of the Python file are `cases` of the Rust module, the public forms `typecheck`, `safety`, `reach` and `directed` and the shared forms `mutant`, `instance` and `instance_argv` of `crates/kestrike-tools/src/quint_check/forms.rs`; the recipe block of `case.qnt` is grouped by action, as `case::grouped` of `crates/kestrike-tools/src/fixtures/case.rs` writes it, behind the case's extra text, and `BOUND` takes the case's setting or else the family's default as the text stands. `crates/kestrike-tools/src/quint_check/capture_tests.rs` holds the Rust module to the rows of `crates/kestrike-tools/src/quint_check/capture_recorded.json`, recorded from the Python file, through the family's callbacks and through the dispatch; while `quint/capture.qnt` differs from the blob the rows name, it passes over the model copy's digest and the application of the mutations. Stated differences: the model is read as strict UTF-8, where the Python file decodes it in the locale's encoding; a case other than a typecheck whose invariant is unset is refused, where the Python file gives an argv that holds no value at the invariant's place, and no case the Python file declares is such a case. |
| `crates/kestrike-tools/src/quint_check/claims.rs` | `quint/claims_check.py` | The claims family's cases, input texts and argv. `CONSTANTS`, `WITNESSES`, `RUNS` and `MUTANTS` under the same names in both, two runs and four mutants, each mutant with its settings behind its `BOUND` (`ReadyNeverRefusesFull` at `LIMIT` 1 and `LEASES` 5); the Rust `RUNS` holds each run's name behind `claims-run-` and writes `IDLE` out in each outcome; `cases`, `inputs` and `command` of the Python file are `cases` of the Rust module and the shared forms `checked`, `mutant`, `settled`, `bindings`, `framed` and `instance_argv` of `crates/kestrike-tools/src/quint_check/forms.rs`; the recipe block of `case.qnt` is grouped by action, as `case::grouped` of `crates/kestrike-tools/src/fixtures/case.rs` writes it, behind the case's extra text, and the import binds every constant of `CONSTANTS` in its order, each at the case's setting where it has one, then the case's other settings. `crates/kestrike-tools/src/quint_check/claims_tests.rs` holds the Rust module to the rows of `crates/kestrike-tools/src/quint_check/claims_recorded.json`, recorded from the Python file, through the family's callbacks and through the dispatch; while `quint/claims.qnt` differs from the blob the rows name, it passes over the model copy's digest and the application of the mutations. Stated differences: the model is read as strict UTF-8, where the Python file decodes it in the locale's encoding; a case other than a typecheck whose invariant is unset is refused, where the Python file gives an argv that holds no value at the invariant's place, and no case the Python file declares is such a case. |
| `crates/kestrike-tools/src/quint_check/command.rs` | `quint/check.py` | `main` of the Python file and `command` of the Rust module: the options `--quint`, which is required, `--workers`, read as Python's `int` reads it with 8 where it is absent, `--case`, each value kept, and `--output`, each by a unique prefix and as `--option=value`, the last of a repeated one; the refusal `--workers must be positive` below 1 and then, behind the listing of the cases, `unknown cases: <the sorted names' list repr>`, each in the parser's form with exit 2 and nothing made; the selection in the cases' order, where a name given twice runs once and no `--case` selects every case; the output directory made with its parents, and refused with exit 1 where it exists, or else a new directory `kestrike-quint-` and eight letters of mode 0700 under the first usable of `TMPDIR`, `TEMP`, `TMP`, `/tmp`, `/var/tmp`, `/usr/tmp` and the working directory; `Evidence: <output>` ahead of every start; `<quint> --version` stripped as `quint`, `java -version` whole as `runtime`, each of the two with exit 0, and the two Git reads with their exits ignored, `revision` stripped and `dirty` split into lines, each read with `\r\n` and `\r` as `\n`; the record's members in their order (`date`, `revision`, `dirty`, `quint`, `runtime`, `results`, `complete`, `failure`, `ci`, `host`), written as `json.dumps(record, indent=2)` writes it and one line feed on every end behind its making; the failure `{"case": <name>, "reason": <reason>}` of the first case that returns no result, with `<name>: the runner stopped on a signal (exit <code>)` for a signal's end; and the ends: 0 behind `All <n> expected outcomes verified.`, 124 for an incomplete case, a signal's code, and 1 for every other failure. The run of one case is `RunCase`, which the caller gives the Rust module, and `run_case` in the Python file. The cases of `crates/kestrike-tools/src/quint_check/command_tests.rs` hold the Rust module to the rows of `crates/kestrike-tools/src/quint_check/command_recorded.json`, recorded from the Python file with made cases, made ends of a case and `sh` stand-ins for the Quint program, `java` and `git`, whose head names the commit and the blob of the Python file and the blob of each file it loads or reads; the reader holds the recording to that head and compares it with no file of the tree. Stated differences: the usage line, the help and the program's name `quint-check`; one line `quint-check: <sentence>` with exit 1 in place of a traceback; a model that cannot be read ends the Rust module behind the argument faults; strict UTF-8 where the Python file decodes by the locale; each of the four starts bounded at 60 seconds on the monotonic clock, killed and reaped at the bound with exit 1; `java -version`'s standard output and then its standard error, where the Python file reads both on one pipe; the starts' `PATH` search by the candidates of `process::spawned`, where the Python file searches as `os.get_exec_path` and `execvpe` do; descriptors above 2 inherited by each start, where the Python file's starts close them; a start's standard error captured and written to the Rust module's standard error once the start ends, where the Python file's `--version` and Git reads inherit it, so a process that holds that stream open past the start's exit keeps the start to its bound; a start refused under a SIGCHLD that is ignored or set with `SA_NOCLDWAIT`; a scratch root tried by making the output directory in it, where the Python file writes a test file; an output path that is no UTF-8 written as its bytes in `Evidence:`, where the Python file's `print` fails under a strict codec; an attached `--`, as in `--workers=--`, read as the value `--`, and `-h=` a usage fault with exit 2, where Python 3.9's parser reads the first as an empty list and ends the second with exit 1; exit 120 for a failed or short write of a standard stream, behind `quint-check: standard output: <error>` where the failed write is to standard output; and SIGINT between two cases, which ends the Rust module by its default action with no `results.json`, where the Python file's `finally` writes it; a SIGTERM there leaves no `results.json` in either. After an edit of the Python file, record the rows again with Python 3.9.25 in a clean checkout of the changed commit using the [command recorder](https://github.com/ahrav/kestrike/pull/2232) and replace the document once two runs give the same rows. |
| `crates/kestrike-tools/src/quint_check/coverage.rs` | `quint/coverage_check.py` | The coverage family: `CONSTANTS`, `UNFENCED`, `INVARIANTS`, `WITNESSES`, `MUTANTS` and `MUTANT_SETTINGS` under the same names in both, `fence` and `invalidate`, the runs of `RUNS` with `FIRST` (`runs` and `first` in the Rust module), and `cases`, `inputs` and `command` (`argv` in the Rust module) (lines 41 to 189). The directed runs, `coverage-safety-unfenced` and the two mutants of `MUTANT_SETTINGS` set `FENCED_FIRST` to `false`; every other case keeps the default `true`, under which tenure 1 starts with both pages fenced. The Rust module also holds the helpers of a family that copies one model: `read`, `framed`, which writes a model's mutated copy and then `case.qnt` with the case's `extra` and its grouped recipe, `setting`, `verify` and `framed_argv`. The cases of `crates/kestrike-tools/src/quint_check/coverage_tests.rs` hold the pair over the rows of `crates/kestrike-tools/src/quint_check/coverage_recorded.json`, read through `recorded_tests::rows`, whose head names the commit, the blobs of `quint/check.py` and of the Python file, Python 3.9.25 and the recorder's command; a change of the Python file's blob fails those cases until the rows are recorded again. The argv of every case row, and of every command row where the script and the Rust module both give one, is compared whole; a command row where the Rust module refuses is held to the refusal's sentence. The text of `case.qnt` is compared always, and the copy of `coverage.qnt` only while the tree's file keeps the SHA-256 the rows name; a case that passes one over prints its name. The cases fail on a pin that is not the SHA-256 of the tree's `coverage.qnt` while the typecheck row holds the tree's bytes under that name, and the recording alone does not detect a pin replaced together with the digest of the typecheck row's copy. The rows are recorded again with the recorder in the body of [the coverage pull request](https://github.com/ahrav/kestrike/pull/2103), under Python 3.9.25 from a clean checkout at the changed commit, when the blob of `quint/coverage_check.py` changes. Stated differences: a mutant row always holds its property, so the end of an empty row (line 161) has no input; a `replay`, `simulate` or `tlc` case that names no invariant, or an empty one, refuses with `<case>: the coverage command names no invariant`, where the script puts `None` or the empty text into its argv (line 188), and for a `tlc` case that also declares a step that is not empty this refusal stands where the script refuses with `<case>: the coverage command drops the case's step <step>` (`quint/check.py` line 742); a model that cannot be opened, read or closed, or that is no UTF-8, refuses with its path and the system's error, where the script raises `OSError` for a failed open, read or close and `UnicodeDecodeError` for bytes its locale's encoding does not decode (line 167). A runner edit that changes a recorded row also requires `crates/kestrike-tools/src/quint_check/coverage_recorded.json` to be recorded again with the recorder in the body of [pull request 2103](https://github.com/ahrav/kestrike/pull/2103). |
| `crates/kestrike-tools/src/quint_check/creation.rs` | `quint/creation_check.py` | The creation family's cases, input texts and argv. `op` and `ends` under the same names in both; `WITNESSES`, `RUNS`, `BESIDE` and `MUTANTS` of the Python file, with `CREATE`, `ATTACHED`, `RACE`, `RACED`, `MET_FENCE` and `PROC`, are the tables `witnesses` and the locals of `cases` of the Rust module, in the same order, and a name a table lacks refuses the family's cases as `creation: no row is named <name>`, where the Python file ends at its load; `creation-replay`, whose argv is `replay_argv` of `crates/kestrike-tools/src/quint_check/forms.rs` with `REPLAY_TEST` and whose input texts the dispatch refuses as `creation-replay: the creation replay requires committed traces`, since the family's row holds its trace binding pending (`Traces::Pending`), under which `Dispatch::replay_traces`, `Dispatch::replay_steps` and `Dispatch::inputs` refuse the replay; each reach case checks `not(<predicate>)` of its witness; each `creation-beside-<witness>` case checks `beside` under its recipe with `depth` of the recipe's length plus 1; `cases`, `inputs` and `command` of the Python file are `cases` of the Rust module and the shared forms `typecheck`, `safety`, `reach`, `directed`, `mutant`, `instance`, `instance_argv` and `replay_argv`; the recipe block of `case.qnt` is grouped by action, as `case::grouped` of `crates/kestrike-tools/src/fixtures/case.rs` writes it, behind the case's extra text, and `BOUND` takes the case's setting or else the family's default. `crates/kestrike-tools/src/quint_check/creation_tests.rs` holds the Rust module to the rows of `crates/kestrike-tools/src/quint_check/creation_recorded.json`, recorded from the Python file, through the family's callbacks and through the dispatch; the replay's row holds its argv, and its input row holds no texts and is held by the dispatch's refusal; while `quint/creation.qnt` differs from the blob the rows name, it passes over the model copy's digest and the application of the mutations. Stated differences: the model is read as strict UTF-8, where the Python file decodes it in the locale's encoding; a case other than a typecheck or a replay whose invariant is unset is refused, where the Python file gives an argv that holds no value at the invariant's place, and no case the Python file declares is such a case. |
| `crates/kestrike-tools/src/quint_check/custody.rs` | `quint/custody_check.py` | The custody family's cases, input texts and argv. `WITNESSES`, `RECOVER`, `UNPROVEN`, `RUNS` and `MUTANTS` under the same names in both, five runs and four mutants, then `custody-mutant-FailedRestartReturnsEvery-charged`, `CHARGED` in the Rust module, on the recipe of the mutant it names: the Rust module refuses the family's cases where no mutant has that name, where the Python file ends while it builds the cases; the Rust `RUNS` holds each run's name behind `custody-run-`; `cases`, `inputs` and `command` of the Python file are `cases` of the Rust module and the shared forms `checked`, `mutant`, `instance` and `instance_argv` of `crates/kestrike-tools/src/quint_check/forms.rs`; the recipe block of `case.qnt` is grouped by action, as `case::grouped` of `crates/kestrike-tools/src/fixtures/case.rs` writes it, behind the case's extra text, and `BOUND` takes the case's setting or else the family's default as the text stands. `crates/kestrike-tools/src/quint_check/custody_tests.rs` holds the Rust module to the rows of `crates/kestrike-tools/src/quint_check/custody_recorded.json`, recorded from the Python file, through the family's callbacks and through the dispatch; while `quint/custody.qnt` differs from the blob the rows name, it passes over the model copy's digest and the application of the mutations. Stated differences: the model is read as strict UTF-8, where the Python file decodes it in the locale's encoding; a case other than a typecheck whose invariant is unset is refused, where the Python file gives an argv that holds no value at the invariant's place, and no case the Python file declares is such a case. |
| `crates/kestrike-tools/src/quint_check/detect_route.rs` | `quint/detect_route_check.py` | The cases, input texts and argv of the families `detect` and `route` and the declaration of their two replays' traces, in their order: `CONSTANTS` as `BOUND`; `WITNESS_REPLAY`, which the Rust module imports under that name from `DETECT_WITNESS_REPLAY` of `crates/kestrike-tools/src/quint_check/dispatch.rs`, and `WITNESS_REPLAY_TEST`; `WINDOW`, `SUSPECT`, `PROBED`, `NOMINATE`, `DECLARED`, `GRAY`, `GRAY_DECLARING` and `PREFIXES`; `GRAY_RULE`; `FRAME`, `receive` and `response`, which the Rust module writes as `Frame`, `F`, `frame`, `receive` and `response`; `FAULTS`; `recipes`, whose detect row `Gray` the Rust module holds as `HEALTHY` and whose route rows stand in `route_recipes`; `cases`, which the Rust module writes as `cases`, `temporal`, `mutants` and `after_prefixes`; `FREE`; `prefixed`; `inputs`; `command`; `fixture_recipes`; and `fixtures()`, which is the declaration `declaration` gives `detect-replay` and `route-replay` (lines 3 to 230). The directory and key of that declaration are `DETECT_ROUTE_FIXTURES` and the key `cores` of `replay_traces` in `quint/check.py` (lines 372, 635 and 636), `FIXTURES` and `cores` in the Rust module. The tool `detect_route_fixtures` of `crates/kestrike-tools/src/tools/detect_route_fixtures.rs` writes the four traces of that declaration, one family's two at a run, from `fixture_recipes` and `trace_case` of the Rust module; the Python file holds no writer. The cases of `crates/kestrike-tools/src/quint_check/detect_route_tests.rs` hold each replay's directory, key, ordered traces and step counts to the rows of `traces_recorded.json` that `quint/check.py` recorded, each replay's binding of the committed traces, whole model text and argv, the whole text of `prefixed`, and of every case the parts of its texts and argv they name: the mutation targets, the import of the model with its `BOUND`, the recipe's branches and the `--step` and property flags. `the_cases_texts_and_argv_of_both_families_are_the_rows_recorded_from_the_script_and_a_changed_row_fails` of that file holds the 56 detect and 36 route cases, their argv and the digests of their input texts to `crates/kestrike-tools/src/quint_check/detect_recorded.json` and `crates/kestrike-tools/src/quint_check/route_recorded.json`, which are recorded from the Python file. A replay's binding reads its models first and refuses a missing one in the binding's own words. Stated differences: a model file that is missing or no UTF-8 is refused by the family's model read as `<path>: <error>` with the Rust standard library's words, where the Python file raises `FileNotFoundError` or `UnicodeDecodeError`; the argv of a case that names neither an invariant nor a temporal property is refused, where the Python file returns an argv that holds `None`; and the model is read as strict UTF-8, where the Python file reads it in the locale's encoding. |
| `crates/kestrike-tools/src/quint_check/detect_route.rs` | `quint/detect_witness_fixtures.py` | The declaration of the witness replay's traces: `FIXTURES`, `EXHAUSTED`, `witness_recipes` and `fixtures()` (lines 19 to 33) as `WITNESS_FIXTURES`, `EXHAUSTED`, `witness_recipes` and the declaration `declaration` gives the case `detect-witness-replay`, under the key `cores` that `replay_traces` of `quint/check.py` names for that case (lines 633 and 634). The tool `detect_witness_fixtures` of `crates/kestrike-tools/src/tools/detect_witness_fixtures.rs` writes the 32 traces of that declaration from `witness_recipes` and `trace_case` of the Rust module; the Python file holds no writer. The cases of the row against `quint/detect_route_check.py` hold this declaration too. Stated differences: none. |
| `crates/kestrike-tools/src/quint_check/episode.rs` | `quint/episode_check.py` | The episode family's cases, input texts and argv. `CONSTANTS`, `WITNESSES`, `UNARMED_WITNESSES`, `RUNS`, `UNARMED_RUNS` and `MUTANTS` under the same names in both: `episode-safety-unarmed`, the reach cases of `UNARMED_WITNESSES` and the runs of `UNARMED_RUNS` take `ARMABLE` false, the runs of `RUNS` take it true, beside `BOUND`, and each mutant takes its row's `ARMABLE` and the invariant named by its name up to the first `-`; `cases`, `inputs` and `command` of the Python file are `cases` and `inputs` of the Rust module with the shared forms `typecheck`, `safety`, `reach`, `directed`, `mutant`, `instance` and `instance_argv` of `crates/kestrike-tools/src/quint_check/forms.rs`; `case.qnt` binds every constant of `CONSTANTS` in table order, each at the case's setting where it holds one, and its recipe block is grouped by action, as `case::grouped` of `crates/kestrike-tools/src/fixtures/case.rs` writes it, behind the case's extra text. `crates/kestrike-tools/src/quint_check/episode_tests.rs` holds the Rust module to the rows of `crates/kestrike-tools/src/quint_check/episode_recorded.json`, recorded from the Python file, through the family's callbacks and through the dispatch; while `quint/episode.qnt` differs from the blob the rows name, it passes over the model copy's digest and the application of the mutations. Stated differences: the model is read as strict UTF-8, where the Python file decodes it in the locale's encoding; a case other than a typecheck whose invariant is unset is refused, where the Python file gives an argv that holds no value at the invariant's place, and no case the Python file declares is such a case. |
| `crates/kestrike-tools/src/quint_check/escrow.rs` | `quint/escrow_check.py` | The escrow family's cases, input texts and argv. `CONSTANTS` as the family row's constants, `WITNESSES`, `MUTANTS` and `RESERVE_MUTANT` under the same names in both, and the checked runs `RUNS`, which in the Rust module take their names, recipes and volumes from rows 0 to 3 of `RECIPES` of `crates/kestrike-tools/src/tools/escrow_fixtures.rs` by position, the volume a number there and the case's `VOLUME` its decimal text, and hold the outcome texts of the Python file's `RUNS`, four runs in both; the recipe of `RESERVE_MUTANT` is the first three turns of row 3; the cases `escrow-safety-volume-315` and `escrow-reach-witnessPromiseShortByReserve-volume-315` stand ahead of the reach cases and `escrow-mutant-PromiseNeedsAllocatable-reserve-volume-315` behind the mutants; `cases`, `inputs` and `command` of the Python file are `cases` of the Rust module, the public forms `typecheck`, `safety`, `reach` and `directed` and the shared forms `mutant`, `settled`, `setting`, `framed` and `instance_argv` of `crates/kestrike-tools/src/quint_check/forms.rs`; the recipe block of `case.qnt` is grouped by action, as `case::grouped` of `crates/kestrike-tools/src/fixtures/case.rs` writes it, behind the case's extra text, and the import binds `BOUND` and `VOLUME`, each at the case's setting or else the family's default. `crates/kestrike-tools/src/quint_check/escrow_tests.rs` holds the Rust module to the rows of `crates/kestrike-tools/src/quint_check/escrow_recorded.json`, recorded from the Python file, through the family's callbacks and through the dispatch; while `quint/escrow.qnt` differs from the blob the rows name, it passes over the model copy's digest and the application of the mutations. Stated differences: the model is read as strict UTF-8, where the Python file decodes it in the locale's encoding; a case other than a typecheck whose invariant is unset is refused, where the Python file gives an argv that holds no value at the invariant's place, and no case the Python file declares is such a case. |
| `crates/kestrike-tools/src/quint_check/extent.rs` | `quint/extent_check.py` | The extent family's cases, input texts and command: the constant `BOUND`, 15; the reach cases' witnesses, every match of `(?m)^  val (witness\w+) =` over the model's text in file order, `WITNESSES` in the Python file and `witnesses` of `crates/kestrike-tools/src/quint_check/forms.rs` in the Rust module, with `python::WORD` for `\w`, from the text the dispatch reads once for the listing; `RUNS` and `MUTANTS` under one name in both, the Rust `RUNS` holding each run's name behind `extent-run-`; `cases`, `inputs` and `command` of the Python file are `cases` of the Rust module and the shared forms `checked`, `mutant`, `instance` and `instance_argv` of `crates/kestrike-tools/src/quint_check/forms.rs`; the recipe block of `case.qnt` is grouped by action, as `case::grouped` of `crates/kestrike-tools/src/fixtures/case.rs` writes it, behind the case's extra text, and `BOUND` takes the case's setting or else the family's default as the text stands. The recipes the Python file composes from `SINGLES` and `DROPPED` and the recipe of `extent-mutant-full-offer-drops-nothing` are written out in the Rust module, whose `BEST_FIT` holds the recipe of `extent-run-bestFit` and `extent-mutant-indexed-fit-by-start`. The cases of `crates/kestrike-tools/src/quint_check/extent_tests.rs` hold every case, its texts and its argv to `crates/kestrike-tools/src/quint_check/extent_recorded.json`, recorded from the Python file. The recording's head names the blobs of the Python file, of `quint/check.py` and of the family's model, and the family's cases compare the Python file's and the model's with the tree's files, so an edit of either fails them until the document is recorded again: at a clean checkout of the commit that holds the edit, with Python 3.9.25 under `LC_ALL=C.UTF-8`, run the family recorder that the description of [pull request 2110](https://github.com/ahrav/kestrike/pull/2110) gives whole under its heading "The recorder" twice into a directory outside the checkout and replace the document once the two outputs are equal. The blob of `quint/check.py` is the recording's own and is compared with no file of the tree, as the runner's row states. The tool `extent_fixtures` reads its four directed recipes from `RUNS` of the Rust module. |
| `crates/kestrike-tools/src/quint_check/fill.rs` | `quint/fill_check.py` | The family's cases, input texts and argv, in their order: `CONSTANTS` as `BOUND`, `WITNESSES`, `RUNS`, whose two recipes the Rust module holds as `REPLACEMENT` and `EXHAUSTED`, `MUTANTS`, `cases`, `inputs` and `command` (lines 3 to 63). `inputs`, `argv` and `mutant` of the Rust module also serve the put family. The cases of `crates/kestrike-tools/src/quint_check/fill_put_tests.rs` hold the pair over `crates/kestrike-tools/src/quint_check/fill_put_recorded.json`: every case's sixteen fields, the digests of its input texts, its `case.qnt` and its argv, and the texts and refusals of made inputs. Its head records the blob of the Python file under `blob` and the blobs of `quint/check.py`, `quint/put_check.py`, `quint/fill.qnt` and `quint/put.qnt` under `blobs`, so an edit of the Python file, of `quint/put_check.py` or of a model fails those cases until the document is recorded again, with the recorder that [the pull request that added the pair](https://github.com/ahrav/kestrike/pull/2100) gives whole, under Python 3.9.25 and `LC_ALL=C.UTF-8` in a clean worktree of the changed commit. The blob of `quint/check.py` is the recording's own and is compared with no file of the tree, as the runner's row states. Stated differences: a model file that is missing or no UTF-8 is refused as `<path>: <error>` with the Rust standard library's words, where the Python file raises `FileNotFoundError` or `UnicodeDecodeError`; and the argv of a case that names no invariant is refused, where the Python file returns an argv that holds `None`; and the model is read as UTF-8, where the Python file reads it in the interpreter's preferred encoding: the two agree under a UTF-8 locale, under the C and POSIX locales through the interpreter's locale coercion, and in UTF-8 mode. |
| `crates/kestrike-tools/src/quint_check/gate.rs` | `quint/gate_check.py` | The gate family's cases, input texts and argv. `WITNESSES` and `MUTANTS` under the same names in both, and the checked runs `RUNS`, which in the Rust module take their names and recipes from rows 0 to 3 of `RECIPES` of `crates/kestrike-tools/src/tools/gate_fixtures.rs` by position and hold the outcome texts of the Python file's `RUNS`, four runs in both; `SUBMIT` and `REPORTED`, which the mutant recipes read, are the constants of that root; `cases`, `inputs` and `command` of the Python file are `cases` of the Rust module and the shared forms `checked`, `mutant`, `instance` and `instance_argv` of `crates/kestrike-tools/src/quint_check/forms.rs`; the recipe block of `case.qnt` is grouped by action, as `case::grouped` of `crates/kestrike-tools/src/fixtures/case.rs` writes it, behind the case's extra text, and `BOUND` takes the case's setting or else the family's default as the text stands. `crates/kestrike-tools/src/quint_check/gate_tests.rs` holds the Rust module to the rows of `crates/kestrike-tools/src/quint_check/gate_recorded.json`, recorded from the Python file, through the family's callbacks and through the dispatch; while `quint/gate.qnt` differs from the blob the rows name, it passes over the model copy's digest and the application of the mutations. Stated differences: the model is read as strict UTF-8, where the Python file decodes it in the locale's encoding; a case other than a typecheck whose invariant is unset is refused, where the Python file gives an argv that holds no value at the invariant's place, and no case the Python file declares is such a case. |
| `crates/kestrike-tools/src/quint_check/grace.rs` | `quint/grace_check.py` | The grace family's cases, input texts and argv. The reach cases' witnesses are the `witness…` values of `quint/grace.qnt` in file order, which the Python file takes by the pattern `(?m)^  val (witness\w+) =` and the Rust module by `witnesses` of `crates/kestrike-tools/src/quint_check/forms.rs`, with `python::WORD` for `\w`, from the text the dispatch reads once for the listing; `MUTANTS` under the same name in both, each with its case name, invariant, recipe and mutation; the checked runs `RUNS`, which in the Rust module take their names and recipes from rows 0 to 3 of `RECIPES` of `crates/kestrike-tools/src/tools/grace_fixtures.rs` by position and hold the outcome texts of the Python file's `RUNS`, four runs in both; `READER_FIRST` of the Python file is the recipe of row 0; `cases`, `inputs` and `command` of the Python file are `cases` of the Rust module and the shared forms `checked`, `mutant`, `instance` and `instance_argv` of `crates/kestrike-tools/src/quint_check/forms.rs`; the recipe block of `case.qnt` is grouped by action, as `case::grouped` of `crates/kestrike-tools/src/fixtures/case.rs` writes it, behind the case's extra text, and `BOUND` takes the case's setting or else the family's default as the text stands. `crates/kestrike-tools/src/quint_check/grace_tests.rs` holds the Rust module to the rows of `crates/kestrike-tools/src/quint_check/grace_recorded.json`, recorded from the Python file, through the family's callbacks and through the dispatch; while `quint/grace.qnt` differs from the blob the rows name, it passes over the model copy's digest and the application of the mutations and the reach declarations. Stated differences: the model is read as strict UTF-8, where the Python file decodes it in the locale's encoding; a case other than a typecheck whose invariant is unset is refused, where the Python file gives an argv that holds no value at the invariant's place, and no case the Python file declares is such a case. |
| `crates/kestrike-tools/src/quint_check/identity.rs` | `quint/identity_check.py` | The identity family's cases, input texts and argv. `WITNESSES`, `RUNS` and `MUTANTS` under the same names in both; each reach case takes the setting `BOUND` 5, and 6 for `witnessStaleRelease`; `cases`, `inputs` and `command` of the Python file are `cases` of the Rust module and the shared forms `typecheck`, `safety`, `reach`, `directed`, `mutant`, `instance` and `instance_argv` of `crates/kestrike-tools/src/quint_check/forms.rs`; the recipe block of `case.qnt` holds one branch a turn, as `case::turned` of `crates/kestrike-tools/src/fixtures/case.rs` writes it, behind the case's extra text, and `BOUND` takes the case's setting or else the family's default. `crates/kestrike-tools/src/quint_check/identity_tests.rs` holds the Rust module to the rows of `crates/kestrike-tools/src/quint_check/identity_recorded.json`, recorded from the Python file, through the family's callbacks and through the dispatch; while `quint/identity.qnt` differs from the blob the rows name, it passes over the model copy's digest and the application of the mutations. Stated differences: the model is read as strict UTF-8, where the Python file decodes it in the locale's encoding; a case other than a typecheck whose invariant is unset is refused, where the Python file gives an argv that holds no value at the invariant's place, and no case the Python file declares is such a case. |
| `crates/kestrike-tools/src/quint_check/join.rs` | `quint/join_check.py` | The join family: `CONSTANTS` and `PROJECTIONS` (a `Row` each, its settings held as `bound`), `SOURCES` as `sources`, `projection` as `row_of`, `module_text`, `inputs` (`texts`, which takes the rows and a reader, in the Rust module) and `command` (`argv` in the Rust module) (lines 14 to 115); `cases` gives `projection_cases` over each row in table order, behind the typecheck the dispatch puts first. The cases of `crates/kestrike-tools/src/quint_check/join_tests.rs` hold the pair over the rows of `crates/kestrike-tools/src/quint_check/join_recorded.json`, read through `recorded_tests::rows`, whose head names the commit, the blobs of `quint/check.py` and of the Python file, Python 3.9.25 and the recorder's command; a change of the Python file's blob fails those cases until the rows are recorded again. Every argv and every text's name is compared always. A text's digest is compared only while the file it is cut or copied from keeps the SHA-256 the rows name: `case.qnt` and the typecheck's `joins.qnt` under `joins.qnt`, and each source's copy under that source; a case that passes one over prints its name. The rows are recorded again with the recorder in the body of [the prefix and join pull request](https://github.com/ahrav/kestrike/pull/2104), with `join` as its argument, under Python 3.9.25 from a clean checkout at the changed commit, when the blob of `quint/join_check.py` changes; a changed model digest alone asks for no new recording. Stated differences: the module's name stands in the pattern of line 83 as literal text; a reduction that names a file outside its row's sources refuses, where the script raises `KeyError` (line 96); a mutated module that holds no `}` refuses, where `rindex` raises `ValueError` (line 107); the verify form refuses a case whose invariant is unset or empty with `<case>: the join command names no invariant`, where the script puts `None` or the empty text into its argv (line 114), and then a case whose step is unset with `<case>: the join command names no step`, where the script puts `None` behind `--step` (line 115); an empty step stays in the argv as the script writes it, the typecheck consults neither, and a `tlc` case with a recipe refuses with the script's sentence `<case>: the join command drops the case's recipe` ahead of both; a file is read as strict UTF-8, as the coverage row states. A runner edit that changes a recorded row also requires `crates/kestrike-tools/src/quint_check/join_recorded.json` to be recorded again with the recorder in the body of [pull request 2104](https://github.com/ahrav/kestrike/pull/2104). |
| `crates/kestrike-tools/src/quint_check/lookup.rs` | `quint/lookup_check.py` | The lookup family's cases, input texts and argv. The reach cases' witnesses are the `witness…` values of `quint/lookup.qnt` in file order, which the Python file takes by the pattern `(?m)^  val (witness\w+) =` and the Rust module by `witnesses` of `crates/kestrike-tools/src/quint_check/forms.rs`, with `python::WORD` for `\w`, from the text the dispatch reads once for the listing; `MUTANTS` under the same name in both, each with its case name, invariant, recipe and mutation; the checked runs `RUNS`, which in the Rust module take their names and recipes from rows 0 to 2 of `RECIPES` of `crates/kestrike-tools/src/tools/lookup_fixtures.rs` by position and hold the outcome texts of the Python file's `RUNS`, three runs in both; `cases`, `inputs` and `command` of the Python file are `cases` of the Rust module and the shared forms `checked`, `mutant`, `instance` and `instance_argv` of `crates/kestrike-tools/src/quint_check/forms.rs`; the recipe block of `case.qnt` is grouped by action, as `case::grouped` of `crates/kestrike-tools/src/fixtures/case.rs` writes it, behind the case's extra text, and `BOUND` takes the case's setting or else the family's default as the text stands. `crates/kestrike-tools/src/quint_check/lookup_tests.rs` holds the Rust module to the rows of `crates/kestrike-tools/src/quint_check/lookup_recorded.json`, recorded from the Python file, through the family's callbacks and through the dispatch; while `quint/lookup.qnt` differs from the blob the rows name, it passes over the model copy's digest and the application of the mutations and the reach declarations. Stated differences: the model is read as strict UTF-8, where the Python file decodes it in the locale's encoding; a case other than a typecheck whose invariant is unset is refused, where the Python file gives an argv that holds no value at the invariant's place, and no case the Python file declares is such a case. |
| `crates/kestrike-tools/src/quint_check/loss.rs` | `quint/loss_check.py` | The cases of the family `loss`, their input texts and their argv: the recipe fragments built with `op` and `typed`; the tables `STANDS`, `WITNESSES`, `CLAUSES` with the invariants and statements it gives, `REACHED_BY`, the mutation texts, `GUARDS`, `NAMEABLE` and `BLOCKS`, under the same names in both, and `ROOTS`, `RUNS`, `CHECKPOINTS`, `MUTANTS`, `RUN_MUTANTS` and `GUARD_RUNS`, which the Rust module holds as the functions `roots`, `runs`, `checkpoints`, `mutants`, `run_mutants` and `guard_runs`; `rooted`; `bound`, with its refusal of a free count below 1; the case generator (`cases` in the Python file, `generate` in the Rust module), with its two refusals of a checkpoint and the order of the cases; the instance `lossCase` with `BOUND` at the case's setting or 9; and the replay, typecheck and verify argv. The Rust module returns all cases or the first refusal, refuses a table row that names an absent root or stand where the Python file raises `KeyError`, refuses a verify argv for a case whose invariant is unset or empty, opens the pure form of the model's path, and reads `quint/loss.qnt` as strict UTF-8. The dispatch refuses the replay's inputs, which bind committed traces. `crates/kestrike-tools/src/quint_check/loss_tests.rs` compares every case's fields, argv and input names and the digest of each `case.qnt` with `crates/kestrike-tools/src/quint_check/loss_recorded.json`, which names the blobs of `quint/check.py` and `quint/loss_check.py` and the SHA-256 of `quint/loss.qnt` it was recorded from. The digests of the model copies `loss.qnt` are compared only while the tree's `quint/loss.qnt` has that SHA-256; under another digest the case passes them over and prints a line that says so, and a recording taken again restores their comparison. No case compares the two copies of `CLAUSES` or `REACHED_BY`, which no case, text or argv reads: an editor of either copy reads the other. After an edit of either Python file, record the rows again with Python 3.9.25 at the changed commit using the [loss recorder](https://github.com/ahrav/kestrike/pull/2111). |
| `crates/kestrike-tools/src/quint_check/marklog.rs` | `quint/marklog_check.py` | The marklog family's cases, input texts and argv. `INVARIANTS`, `WITNESSES` and `MUTANTS` under the same names in both, and the checked runs `RUNS`, which in the Rust module take their names and recipes from rows 0 to 2 of `RECIPES` of `crates/kestrike-tools/src/tools/marklog_fixtures.rs` by position and hold the outcome texts of the Python file's `RUNS`, three runs in both; each mutant is a case with no recipe under its row's invariant; `marklog-mutant-safety-two-new-marks-in-place` and `marklog-run-whole-replacement-tears` take the mutation of the row they name, the Rust module refusing the family's cases where no row has that name, where the Python file ends while it builds the cases, and the second takes its recipe, `TEARS` in the Rust module, as the first two turns of row 1; `cases`, `inputs` and `command` of the Python file are `cases` of the Rust module, the public forms `typecheck`, `safety`, `reach` and `directed` and the shared forms `instance` and `instance_argv` of `crates/kestrike-tools/src/quint_check/forms.rs`; the recipe block of `case.qnt` is one branch a turn, as `case::turned` of `crates/kestrike-tools/src/fixtures/case.rs` writes it, behind the case's extra text, and `BOUND` takes the case's setting or else the family's default as the text stands. `crates/kestrike-tools/src/quint_check/marklog_tests.rs` holds the Rust module to the rows of `crates/kestrike-tools/src/quint_check/marklog_recorded.json`, recorded from the Python file, through the family's callbacks and through the dispatch; while `quint/marklog.qnt` differs from the blob the rows name, it passes over the model copy's digest and the application of the mutations. Stated differences: the model is read as strict UTF-8, where the Python file decodes it in the locale's encoding; a case other than a typecheck whose invariant is unset is refused, where the Python file gives an argv that holds no value at the invariant's place, and no case the Python file declares is such a case. |
| `crates/kestrike-tools/src/quint_check/mempool.rs` | `quint/mempool_check.py` | The mempool family's cases, input texts and argv. `WITNESSES`, `SOURCE_FREED`, `RUNS` and `MUTANTS` under the same names in both, four runs and four mutants; the Rust `RUNS` holds each run's name behind `mempool-run-` and writes out the outcome the Python file derives from `SOURCE_FREED` for `two-segments`; `cases`, `inputs` and `command` of the Python file are `cases` of the Rust module and the shared forms `checked`, `mutant`, `instance` and `instance_argv` of `crates/kestrike-tools/src/quint_check/forms.rs`; the recipe block of `case.qnt` is grouped by action, as `case::grouped` of `crates/kestrike-tools/src/fixtures/case.rs` writes it, behind the case's extra text, and `BOUND` takes the case's setting or else the family's default as the text stands. `crates/kestrike-tools/src/quint_check/mempool_tests.rs` holds the Rust module to the rows of `crates/kestrike-tools/src/quint_check/mempool_recorded.json`, recorded from the Python file, through the family's callbacks and through the dispatch; while `quint/mempool.qnt` differs from the blob the rows name, it passes over the model copy's digest and the application of the mutations. Stated differences: the model is read as strict UTF-8, where the Python file decodes it in the locale's encoding; a case other than a typecheck whose invariant is unset is refused, where the Python file gives an argv that holds no value at the invariant's place, and no case the Python file declares is such a case. |
| `crates/kestrike-tools/src/quint_check/mint.rs` | `quint/mint_check.py` | The mint family's 41 cases in one order, their input texts and argument vectors: the constants, `BOUND` 28 and `STARTS` `Set(0, 1)`; the reach witnesses, each match of `(?m)^  val (witness\w+) =` over `quint/mint.qnt` in file order, with `\w` as Python 3.9's over Unicode 13.0 (`python::WORD`), so under a later interpreter the Python file can list a witness whose name holds a word character that a later Unicode release assigned and the Rust module omits it; the five held invariants, `mint-bound`, the three directed runs of `RUNS` with their recipes, outcomes and `STARTS`, and the eighteen mutant rows of `MUTANTS`, each a free row (`after` 1 to `BOUND`) or a directed row (a recipe of one nonempty action or more and `start` 0 or 1), refused by name with one sentence otherwise; `inputs`, the model copy and the instance `mintCase` with one recipe branch per turn and every constant bound; and `command`, the typecheck of `mint.qnt` or the verify argv with `--step recipe` behind a recipe. `model_inputs` and `argv_of` in the Rust module hold the read, the mutation step and the argv. The Rust module's rows are typed, so eight stray rows the Python file refuses by name (a recipe that is no list of texts, a `start` or `after` that is no integer, a row with both or neither of `after` and a recipe, a row with other keys) cannot be written; it reads the model as strict UTF-8 and refuses a case that names no invariant where the Python file puts `None` in the argv. A model it cannot open, read, decode or close is refused with its path, a colon, a space and the Rust library's text of the error, where the Python file raises the interpreter's exception. The cases of `crates/kestrike-tools/src/quint_check/mint_tests.rs` compare every case, its input texts and its argv, and the twelve stray rows the self-test held at the recorded commit (four refused in full by the typed builder and eight counted), with `crates/kestrike-tools/src/quint_check/mint_recorded.json`. Its head names the blobs of `quint/check.py`, `quint/mint_check.py`, `quint/mint.qnt` and `scripts/test-quint-check.py`; the cases fail where `quint/mint_check.py` or `quint/mint.qnt` has another blob, and the blobs of `quint/check.py` and `scripts/test-quint-check.py` are the recording's own and are compared with no file of the tree, as the runner's row states. After an edit of either of those two, or a runner edit that changes a recorded row, regenerate the cases member with the [mint recorder](https://github.com/ahrav/kestrike/pull/2092) under Python 3.9.25 at the changed commit, in a fresh checkout with no cached bytecode, writing outside it and replacing the file only after two runs agree. The recorder runs the self-test's case over the stray rows where the self-test holds it; otherwise it runs each `row` of the `strays` member of the committed recording through `cases` of the changed Python file, appended to `MUTANTS` under the name `mint-mutant-stray`, and records the sentence each raises. |
| `crates/kestrike-tools/src/quint_check/overlap.rs` | `quint/overlap_check.py` | The overlap family's 61 cases in one order, their input texts and argument vectors: the constants, `BOUND` 32, `CONFIG` `"L"` and `WATCH` `"none"`; the tables `TARGETS`, `SHORTEST`, `CONTROLS`, `OWED`, `MUTANTS`, `MUTANT_CASES`, `LOCK_OUTCOME`, `LONGEST` and `END_WATCH`, which the Rust module holds as `TABLES` and its own constants; the cases of each of `L`, `D` and `U` (its targets, `-end`, a reach case for each owed witness, `-lock` and `-bound`), then the thirteen mutant cases, each with `BOUND`, `CONFIG` and `WATCH` in that order; `inputs`, which binds the three constants from the case's settings or their defaults; and `command`, which never passes `--step`. The scan of the model, `recorded` and `check_model` in both: the token pattern `TOKEN` with the keywords `KEYWORDS`, the forms of a `rec` call it reads, the witnesses behind a keyword, its three refusals with a line number counted by line feeds, and the three checks of the model against the tables with their sentences. The Python file runs the scan at its load and the Rust module ahead of the family's first case, on the text the entry reads; the entry reads every registered family's model before it scans any, so for a source whose `quint/mint.qnt` cannot be read and whose `quint/overlap.qnt` the scan refuses, the Rust entry names the mint model where the script, which loads the overlap file first, gives the scan's sentence. The Rust module reads the model as strict UTF-8, refuses a case that names no invariant where the Python file puts `None` in the argv, and refuses a table that lacks a row of a configuration or a mutant with `overlap: the tables hold no row <key>` where the Python file raises `KeyError`. Its input texts and argv come from `model_inputs` and `argv_of` of `crates/kestrike-tools/src/quint_check/mint.rs`. The cases of `crates/kestrike-tools/src/quint_check/overlap_tests.rs` compare every case, its input texts and its argv, the 38 edit sets of the scan and one made `SHORTEST` with `crates/kestrike-tools/src/quint_check/overlap_recorded.json`, whose head names the blobs of `quint/check.py`, `quint/overlap_check.py`, `quint/overlap.qnt` and `scripts/test-quint-check.py`, and fail where `quint/overlap_check.py` or `quint/overlap.qnt` changes; the blob of `quint/check.py` is the recording's own, compared with no file of the tree, and the self-test's blob names the revision that held the scan's edit sets. After an edit of one of those two files, or a runner edit that changes a recorded row, record the file again with Python 3.9.25 at the changed commit by the recorder of the [mint family's pull request](https://github.com/ahrav/kestrike/pull/2092) with the argument `overlap`, in a fresh checkout whose `scripts/test-quint-check.py` is replaced by the recorded self-test blob; where an edit set's old text no longer occurs once in the changed model, the recorder fails, and the edit set is written again by hand before the record is replaced. Replace the file only where two runs give the same bytes. The cases also hold the obligation record `overlap-former-owner-window-bounds-admission-model` of `verification/obligations.json` to the family's cases, a rule no Python file holds once the self-test's roster cases are gone. |
| `crates/kestrike-tools/src/quint_check/parked.rs` | `quint/parked_check.py` | The parked family's cases, input texts and argv. `WITNESSES`, `PASS`, `RUNS` and `MUTANTS` under the same names in both, each recipe of the Rust module the concatenation of its parts; each reach case takes the setting `BOUND` 12; `KILLS`, whose trace length is the index of the second `visit` in the mutant's recipe plus 2: the Rust module refuses the family's cases where the recipe holds no second `visit`, or where a kill names no mutant, where the Python file ends at its load; `cases`, `inputs` and `command` of the Python file are `cases` of the Rust module and the shared forms `typecheck`, `safety`, `reach`, `directed`, `mutant`, `instance` and `instance_argv` of `crates/kestrike-tools/src/quint_check/forms.rs`; the recipe block of `case.qnt` is grouped by action, as `case::grouped` of `crates/kestrike-tools/src/fixtures/case.rs` writes it, behind the case's extra text, and `BOUND` takes the case's setting or else the family's default. `crates/kestrike-tools/src/quint_check/parked_tests.rs` holds the Rust module to the rows of `crates/kestrike-tools/src/quint_check/parked_recorded.json`, recorded from the Python file, through the family's callbacks and through the dispatch; while `quint/parked.qnt` differs from the blob the rows name, it passes over the model copy's digest and the application of the mutations. Stated differences: the model is read as strict UTF-8, where the Python file decodes it in the locale's encoding; a case other than a typecheck whose invariant is unset is refused, where the Python file gives an argv that holds no value at the invariant's place, and no case the Python file declares is such a case. |
| `crates/kestrike-tools/src/quint_check/pool.rs` | `quint/pool_check.py` | The pool family's cases, input texts and command: the constant `BOUND`, 11; the witness names, read as the extent row states from `quint/pool.qnt`; `RUNS` and `MUTANTS` under one name in both, the Rust `RUNS` holding each run's name behind `pool-run-`; `cases`, `inputs` and `command` of the Python file are `cases` of the Rust module and the shared forms the extent row names, with `BOUND` bound as that row states. The recipe of `pool-mutant-return-ignores-incarnation`, the first seven actions of `pool-run-olderIncarnation` in the Python file, is written out in the Rust module. The cases of `crates/kestrike-tools/src/quint_check/pool_tests.rs` hold every case, its texts and its argv to `crates/kestrike-tools/src/quint_check/pool_recorded.json`, recorded from the Python file and pinned and recorded again as the extent row states. The tool `pool_fixtures` reads its directed recipes from the Rust module: the five runs of `RUNS`, then `EXHAUSTED`, which only the writer reads. |
| `crates/kestrike-tools/src/quint_check/prefix.rs` | `quint/prefix_check.py` | The prefix family: `CONSTANTS`, `INVARIANTS`, `WITNESSES`, `MUTANTS`, `CXA2F`, `CONFIRM_FIELD`, `RUNS`, `QUARANTINE` and `COLD` under the same names in both, `REFUSAL_FRAME` as the macro `refusal_frame!`, and `SLOT_REFUSAL` and `ENTRIES_REFUSAL` assembled from the macros `slot_refusal!` and `entries_refusal!`, which hold each target's head up to its `tick`, and the tail `unchangedHost }`, `PUBLISHED`, `QUARANTINED`, `REUSED` and `WARM` built by `published` and `published_three`, and `cases` (`cases_with`, which takes the reused recipe), `inputs` (through `instance` of `crates/kestrike-tools/src/quint_check/forms.rs`) and `command` (`argv` in the Rust module, through `framed_argv` of `crates/kestrike-tools/src/quint_check/coverage.rs`) (lines 8 to 154). The cases of `crates/kestrike-tools/src/quint_check/prefix_tests.rs` hold the pair over the rows of `crates/kestrike-tools/src/quint_check/prefix_recorded.json`, read through `recorded_tests::rows`, whose head names the commit, the blobs of `quint/check.py` and of the Python file, Python 3.9.25 and the recorder's command; a change of the Python file's blob fails those cases until the rows are recorded again. Every argv and the text of `case.qnt` is compared always, and the copy of `prefix.qnt` only while the tree's file keeps the SHA-256 the rows name; a case that passes one over prints its name. The rows are recorded again with the recorder in the body of [the prefix and join pull request](https://github.com/ahrav/kestrike/pull/2104), with `prefix` as its argument, under Python 3.9.25 from a clean checkout at the changed commit, when the blob of `quint/prefix_check.py` changes. Stated differences: a reused recipe without `staleOf(1, 1)` refuses every case with the Rust module's sentence, where `list.index` raises `ValueError` (line 123); the empty mutant row and a command with no invariant are as the coverage row states (lines 127 and 153); `prefix.qnt` is read as strict UTF-8 and a failed open, read, decode or close refuses with its path, where the script decodes its locale's encoding and raises `OSError` or `UnicodeDecodeError` (line 132). A runner edit that changes a recorded row also requires `crates/kestrike-tools/src/quint_check/prefix_recorded.json` to be recorded again with the recorder in the body of [pull request 2104](https://github.com/ahrav/kestrike/pull/2104). |
| `crates/kestrike-tools/src/quint_check/preserve.rs` | `quint/preserve_check.py` | The preservation family: `CONSTANTS`, `DAMAGE_BOUND`, `WITNESSES`, `DAMAGE_WITNESSES`, `RUNS` (a `Run` each, its checks a map from turn to check), `NO_END_RUNS`, `KEPT`, `ALL_OR_NOTHING`, `NO_END`, `REPLAY_SKIP`, `BOTH_HIT_STEP`, `MUTANTS`, `LAND_GUARD` and `LAND_ID_GUARD`, the recipes as functions of their names, and `cases` (`cases_with`, which takes the runs), `inputs` and `command` (`argv` in the Rust module) (lines 13 to 249), with the refusal of a check outside its recipe (line 201). The cases of `crates/kestrike-tools/src/quint_check/preserve_tests.rs` hold the pair over the rows of `crates/kestrike-tools/src/quint_check/preserve_recorded.json`, read through `recorded_tests::rows`, whose head names the commit, the blobs of `quint/check.py` and of the Python file, Python 3.9.25 and the recorder's command; a change of the Python file's blob fails those cases until the rows are recorded again. Every argv and the text of `case.qnt` is compared always, and the copy of `preserve.qnt` only while the tree's file keeps the SHA-256 the rows name; a case that passes one over prints its name. The rows are recorded again with the recorder in the body of [the preserve pull request](https://github.com/ahrav/kestrike/pull/2105), with `preserve` as its argument, under Python 3.9.25 from a clean checkout at the changed commit, when the blob of `quint/preserve_check.py` changes. Stated differences: a run that `NO_END_RUNS` names and the runs lack refuses with the Rust module's sentence, where the script raises `KeyError` (line 207); a `replay`, `simulate` or `tlc` command whose case names no invariant, or an empty one, refuses with `<case>: the preserve command names no invariant`, where the script puts `None` or the empty text into its argv (line 248); the case's step stays in the argv as the script writes it, and an empty step adds no `--step`; two runs of one name refuse every case, where the script's table holds one row a name; `preserve.qnt` is read as strict UTF-8 and a failed open, read, decode or close refuses with its path, where the script decodes its locale's encoding and raises `OSError` or `UnicodeDecodeError` (line 226). A runner edit that changes a recorded row also requires `crates/kestrike-tools/src/quint_check/preserve_recorded.json` to be recorded again with the recorder in the body of [pull request 2105](https://github.com/ahrav/kestrike/pull/2105). |
| `crates/kestrike-tools/src/quint_check/put.rs` | `quint/put_check.py` | The family's cases, input texts and argv, in their order: `CONSTANTS` as `BOUND`, `WITNESSES`, `READY`, whose four actions the macro `ready!` of the Rust module holds and writes ahead of a recipe's other actions, `READY` being `ready![]` there, `RUNS`, whose last two recipes the Rust module holds as `SUCCESSOR` and `FAILED_HEADER`, `BESIDE`, `MUTANTS`, `cases`, `inputs` and `command` (lines 3 to 89). The Rust module takes `inputs`, `argv` and `mutant` from `crates/kestrike-tools/src/quint_check/fill.rs`, and the cases and the stated differences of that row hold this pair too. |
| `crates/kestrike-tools/src/quint_check/read.rs` | `quint/read_check.py` | The read family's case side, under the same names in both: `CONSTANTS`, `DEEP` and `DEEP_BOUND`; `WITNESSES` and `DEEP_WITNESSES`; `RUNS` and `DEEP_RUNS`, each recipe written out where the Python file composes it from `TWO` and `EIGHT`; `MUTANTS`, with `HELD_GRANT` and `HELD_KEPT`, and the deep mutant's recipe, `DEEP_HELD` in the Rust module and `deep_held` in the Python file's `cases`; the 44 cases of `cases` in their order, the base instance's 28 and then the deep instance's 16, each deep case binding `COMMANDS` and `AHEAD` ahead of `BOUND`; `inputs`, the model's copy with each mutation applied to its one match and `case.qnt` binding `BOUND`, `COMMANDS` and `AHEAD` in that order from the case's settings or the defaults; and the family's argv, `command` in the Python file and `argv` in the Rust module: the typecheck's argv and the TLC argv with `--step recipe` for a case with a recipe. The cases of `crates/kestrike-tools/src/quint_check/read_tests.rs` hold the pair over `crates/kestrike-tools/src/quint_check/read_recorded.json`, whose head names the Python file's blob, the blobs of `quint/check.py` and `quint/read.qnt` under `blobs`, the Python release 3.9.25 the rows were recorded under, and the recorder's command; an edit of the Python file or of `quint/read.qnt` fails those cases until the document is recorded again with Python 3.9.25 from a clean checkout of the changed commit, by the [read recorder](https://github.com/ahrav/kestrike/pull/2109), and two runs must give the same bytes. The recipes of `read-run-complete`, `read-run-failed-ahead` and `read-deep-run-complete` are the constants `COMPLETE`, `FAILED_AHEAD` and `DEEP_COMPLETE` of the Rust module, which the rows of `RUNS` and `DEEP_RUNS` and the trace tables of `read_fixtures` both name. Stated differences: a model that is missing or no UTF-8 is a refusal that names the model's path with the Rust error, where the Python file raises the interpreter's `FileNotFoundError` or `UnicodeDecodeError`; the model decodes as UTF-8, where the Python file decodes the locale's encoding; a failed close of the model is a refusal ahead of the read's; a case of the family with no invariant whose command is no typecheck is refused before its argv is built, where the Python file puts `None` into the argv. |
| `crates/kestrike-tools/src/quint_check/reclaim.rs` | `quint/reclaim_check.py` | The reclaim family's cases, input texts and argv. The reach cases' witnesses are the `witness…` values of `quint/reclaim.qnt` in file order, which the Python file takes by the pattern `(?m)^  val (witness\w+) =` and the Rust module by `witnesses` of `crates/kestrike-tools/src/quint_check/forms.rs`, with `python::WORD` for `\w`, from the text the dispatch reads once for the listing; `MUTANTS` under the same name in both, each with its case name, invariant, recipe and mutation; the checked runs `RUNS`, which in the Rust module take their names and recipes from rows 0 to 3 of `RECIPES` of `crates/kestrike-tools/src/tools/reclaim_fixtures.rs` by position and hold the outcome texts of the Python file's `RUNS`, four runs in both; `ANCHOR_LAST` of the Python file is the recipe of row 0 and `PINNED` the first six actions of row 2, and a mutant recipe joins its parts; `cases`, `inputs` and `command` of the Python file are `cases` of the Rust module and the shared forms `checked`, `mutant`, `instance` and `instance_argv` of `crates/kestrike-tools/src/quint_check/forms.rs`; the recipe block of `case.qnt` is grouped by action, as `case::grouped` of `crates/kestrike-tools/src/fixtures/case.rs` writes it, behind the case's extra text, and `BOUND` takes the case's setting or else the family's default as the text stands. `crates/kestrike-tools/src/quint_check/reclaim_tests.rs` holds the Rust module to the rows of `crates/kestrike-tools/src/quint_check/reclaim_recorded.json`, recorded from the Python file, through the family's callbacks and through the dispatch; while `quint/reclaim.qnt` differs from the blob the rows name, it passes over the model copy's digest and the application of the mutations and the reach declarations. Stated differences: the model is read as strict UTF-8, where the Python file decodes it in the locale's encoding; a case other than a typecheck whose invariant is unset is refused, where the Python file gives an argv that holds no value at the invariant's place, and no case the Python file declares is such a case. |
| `crates/kestrike-tools/src/quint_check/register.rs` | `quint/register_check.py` | The register family's cases, input texts and argv. The reach cases' witnesses are the `witness…` values of `quint/register.qnt` in file order, which the Python file takes by the pattern `(?m)^  val (witness\w+) =` and the Rust module by `witnesses` of `crates/kestrike-tools/src/quint_check/forms.rs`, with `python::WORD` for `\w`, from the text the dispatch reads once for the listing; `MUTANTS` under the same name in both, each with its case name, invariant, recipe and mutation; the checked runs `RUNS`, which in the Rust module take their names and recipes from rows 0 to 2 of `RECIPES` of `crates/kestrike-tools/src/tools/register_fixtures.rs` by position and hold the outcome texts of the Python file's `RUNS`, three runs in both; `cases`, `inputs` and `command` of the Python file are `cases` of the Rust module and the shared forms `checked`, `mutant`, `instance` and `instance_argv` of `crates/kestrike-tools/src/quint_check/forms.rs`; the recipe block of `case.qnt` is grouped by action, as `case::grouped` of `crates/kestrike-tools/src/fixtures/case.rs` writes it, behind the case's extra text, and `BOUND` takes the case's setting or else the family's default as the text stands. `crates/kestrike-tools/src/quint_check/register_tests.rs` holds the Rust module to the rows of `crates/kestrike-tools/src/quint_check/register_recorded.json`, recorded from the Python file, through the family's callbacks and through the dispatch; while `quint/register.qnt` differs from the blob the rows name, it passes over the model copy's digest and the application of the mutations and the reach declarations. Stated differences: the model is read as strict UTF-8, where the Python file decodes it in the locale's encoding; a case other than a typecheck whose invariant is unset is refused, where the Python file gives an argv that holds no value at the invariant's place, and no case the Python file declares is such a case. |
| `crates/kestrike-tools/src/quint_check/report.rs` | `quint/report_check.py` | The report family's cases, input texts and argv. The reach cases' witnesses are the `witness…` values of `quint/report.qnt` in file order, which the Python file takes by the pattern `(?m)^  val (witness\w+) =` and the Rust module by `witnesses` of `crates/kestrike-tools/src/quint_check/forms.rs`, with `python::WORD` for `\w`, from the text the dispatch reads once for the listing; `ACCEPT`, `LATE`, `RUNS` and `MUTANTS` under the same names in both, each mutant with its case name, invariant, recipe and mutation, and the first five steps of `LATE` as the recipe of `report-mutant-late-terminal-publishes`; a run's name is `report-run-` and its row's name; `cases`, `inputs` and `command` of the Python file are `cases` of the Rust module and the shared forms `checked`, `mutant`, `instance` and `instance_argv`; the recipe block of `case.qnt` is grouped by action, as `case::grouped` of `crates/kestrike-tools/src/fixtures/case.rs` writes it, behind the case's extra text, and `BOUND` takes the case's setting or else the family's default. `crates/kestrike-tools/src/quint_check/report_tests.rs` holds the Rust module to the rows of `crates/kestrike-tools/src/quint_check/report_recorded.json`, recorded from the Python file, through the family's callbacks and through the dispatch; while `quint/report.qnt` differs from the blob the rows name, it passes over the model copy's digest and the application of the mutations and the reach declarations. Stated differences: the model is read as strict UTF-8, where the Python file decodes it in the locale's encoding; a case other than a typecheck whose invariant is unset is refused, where the Python file gives an argv that holds no value at the invariant's place, and no case the Python file declares is such a case. |
| `crates/kestrike-tools/src/quint_check/saturation.rs` | `quint/saturation_check.py` | The saturation family's cases, input texts and argv. `INDUCTIVE`, `WITNESSES` and `MUTANTS` under the same names in both, and `CONSTANTS` of the Python file as the constants of the family's row, `BOUND` 8 and `INIT` `init`: each `saturation-inductive-<part>` case and each mutant takes the settings `BOUND` 1 and `INIT` of its part, and each mutant `trace` 2; a mutant whose part `INDUCTIVE` lacks refuses the family's cases, where the Python file ends while it builds them; `cases`, `inputs` and `command` of the Python file are `cases` and `argv` of the Rust module with the shared forms `typecheck`, `safety`, `reach`, `mutant`, `instance`, `typecheck_argv` and `verify_argv` of `crates/kestrike-tools/src/quint_check/forms.rs`; the import of `case.qnt` binds `BOUND` alone, at the case's setting or else the family's default, since `INIT` is a constant of the family and no binding of the model, and the case's extra text follows it with no recipe block; the verify argv passes no `--step`, ends with `--init` and the case's `INIT` or the default `init`, and an `INIT` other than `init`, `initLog` and `initSlots` is refused as `<case>: unknown initial action <INIT>` in both. `crates/kestrike-tools/src/quint_check/saturation_tests.rs` holds the Rust module to the rows of `crates/kestrike-tools/src/quint_check/saturation_recorded.json`, recorded from the Python file, through the family's callbacks and through the dispatch; while `quint/saturation.qnt` differs from the blob the rows name, it passes over the model copy's digest and the application of the mutations. Stated differences: the model is read as strict UTF-8, where the Python file decodes it in the locale's encoding; a case other than a typecheck whose invariant is unset is refused behind the `INIT` check, a tlc case with a step or a recipe with the runner's sentence for it and any other as `<case>: the saturation command needs an invariant`, where the Python file gives an argv that holds no value at the invariant's place, and no case the Python file declares is such a case. |
| `crates/kestrike-tools/src/quint_check/settle.rs` | `quint/settle_check.py` | The settle family's cases, input texts and argv. `WITNESSES` and `MUTANTS` under the same names in both, and the checked runs `RUNS`, five in both, in the Python file's order: in the Rust module rows 0 and 1 of `RECIPES` of `crates/kestrike-tools/src/tools/settle_fixtures.rs`, then `ROWLESS`, the recipe of `settle-run-rowless-settle`, then rows 2 and 3, each with the outcome text of the Python file's `RUNS`; `cases`, `inputs` and `command` of the Python file are `cases` of the Rust module and the shared forms `checked`, `mutant`, `instance` and `instance_argv` of `crates/kestrike-tools/src/quint_check/forms.rs`; the recipe block of `case.qnt` is one branch a turn, as `case::turned` of `crates/kestrike-tools/src/fixtures/case.rs` writes it, behind the case's extra text, and `BOUND` takes the case's setting or else the family's default as the text stands. `crates/kestrike-tools/src/quint_check/settle_tests.rs` holds the Rust module to the rows of `crates/kestrike-tools/src/quint_check/settle_recorded.json`, recorded from the Python file, through the family's callbacks and through the dispatch; while `quint/settle.qnt` differs from the blob the rows name, it passes over the model copy's digest and the application of the mutations. Stated differences: the model is read as strict UTF-8, where the Python file decodes it in the locale's encoding; a case other than a typecheck whose invariant is unset is refused, where the Python file gives an argv that holds no value at the invariant's place, and no case the Python file declares is such a case. |
| `crates/kestrike-tools/src/quint_check/standbys/` | `quint/standbys_check.py` | The tables the family's prefix roots are built from, under the same names in both: the instances `CONSTANTS`, `S2H`, `S4`, `S3` and `S2E` and the overrides `CROSS_BOTH`, `DOUBLE` and `CROSS_END`, each an ordered map from a constant's name to its text, where an overlay keeps its base's order, replaces a name in place and appends a new one; the operation builders `op`, `reserve`, `designate`, `release`, `attach` and `both_reserve`; `root`, whose row holds its prefix, the step `step`, its instance (none where none is given) overlaid with `BOUND` as the prefix's length plus `steps` (6 where none is given), its witnesses and its mutants (none where none is given); the 36 mutation texts, `WITNESSES`, the 16 named recipes with `END_STANDBY`, `OVERTAKEN` and `UNCOVERED`; and `PROJECTIONS`, the 27 roots in the script's order; and, written with those names, `RUNS`, the 25 directed runs, each a name, its recipe, the outcome its last turn reaches, its checks as turns with their texts and its instance; `MUTANTS`, the 47 mutants, each a name, the property it violates, its recipe, its ordered `(old, new)` replacements and its instance; and `RECIPES`, the 23 recipe reach cases, each a name, its recipe, the outcome its last action reaches and its instance; each of the three in the script's order. A run's recipe ends each operation of a reconciler before that reconciler's next `begin`, and a mutant's recipe follows its mutant's request order. Under other names: `root_cases` gives the roots' 122 cases through `projection_cases` in table order, the whole list or the first refusal, where `cases` of `quint/check.py` loops over `standbys_checks.PROJECTIONS`. The Rust instances are `Settings`, the Rust mutants of a root are typed rows of a name, a property, a witness and a list of `(old, new)` pairs, and `root` takes its instance and its steps as options. A row of `RUNS`, `MUTANTS` or `RECIPES` is a typed row with one optional instance, so a row that names two instances, which the script's `single_instances` refuses, has no Rust form. The tests in `crates/kestrike-tools/src/quint_check/standbys/roots_tests.rs` compare each table, each builder on every argument list the script calls it with and the 122 cases with every field against `crates/kestrike-tools/src/quint_check/standbys/roots_recorded.json`, and fail where the blob of `quint/standbys_check.py` differs from the recording's head. The tests in `crates/kestrike-tools/src/quint_check/standbys/tables_tests.rs` compare `RUNS`, `MUTANTS` and `RECIPES` row by row and part by part, in order, against `crates/kestrike-tools/src/quint_check/standbys/tables_recorded.json`, whose head is held the same way. After an edit of either script, record both documents again with Python 3.9.25 in a clean checkout of the changed commit, using the [recorder in PR 2076](https://github.com/ahrav/kestrike/pull/2076) for the roots and the [recorder in PR 2115](https://github.com/ahrav/kestrike/pull/2115) for the three tables. The roots recorder selects the mutation texts and the named recipes by line ranges of the recorded revision and asserts their counts: where an edit moves those lines, update the ranges first, and change no count the edit did not change. The family's registration in the dispatch holds, under the same names in both: `cases`, the typecheck, `standbys-safety` at depth `BOUND` plus one, the replay, a reach case with `after` 1 for each witness, each run's case, whose invariant holds its checks as clauses in ascending turn order, and that run's `-reached` case, whose invariant negates the last turn's outcome, and one case for each mutant and each recipe, where the `-reached`, mutant and recipe cases set `trace` to the recipe's length plus one, refusing a check at a turn below 1 or past its recipe; the reduction `entries`, `items` with its seven refusals in the same order, `code`, `prune` and `mutated`; `inputs`, which reads `quint/standbys.qnt` once, prunes it for every command but the typecheck and the replay and, for a pruned command, refuses a mutation that leaves the pruned text unchanged or that a later mutation needs; under other names, `family_cases` gives those 130 cases and then the roots' 122, where `cases` of `quint/check.py` yields the two groups, and `argv` of `family.rs` gives the three argv forms of the script's `command`. Kept as the script has them: `items` takes one item from a line, so a second declaration behind a `;` on an item's opening line belongs to that item and leaves with it, and a word inside a string or a comment of an item's code reaches the definition of that name. Stated differences: a run's checks are a list, so two checks of one turn, which the script's map cannot hold, stand in text order; a model that is missing or no UTF-8 is a refusal that names the file's path, where the script ends in an uncaught exception, and the Rust read decodes strict UTF-8 where the script decodes under the interpreter's preferred encoding, which can depend on the locale; a pruned model with no `}` line or no `module ` line is a refusal that starts with the case's name, in the Rust module's words, where the script ends in an uncaught exception; a verify argv for a case with no invariant is a refusal; the dispatch refuses the replay's inputs until its traces bind. The tests in `crates/kestrike-tools/src/quint_check/standbys/standbys_tests.rs` compare the 252 cases with every field, each case's argv and the SHA-256 of each of its texts, and the reduction's rows on made models, against `crates/kestrike-tools/src/quint_check/standbys/standbys_recorded.json`, whose head names the blobs of both scripts and of `quint/standbys.qnt`; a row that reads the tree's model is held while that model has the recorded blob; under another blob each case's texts are built with its mutations left out, which must succeed, and its file names and its `case.qnt` digest are still compared, as are those of each inputs row on the tree's model whose recorded result is its texts; the digest of the model's copy alone is passed over, with a printed line. Record it again with the [recorder in PR 2129](https://github.com/ahrav/kestrike/pull/2129) after an edit of either script or of the model. |
| `crates/kestrike-tools/src/quint_check/suffix.rs` | `quint/suffix_check.py` | The dispatch registers all 98 cases in the script's order: typecheck, safety, ten properties, four witnesses, 21 run pairs, 18 mutants, then the 22 planned-exit cases. The exit safety and three reach cases use tenure's `prefixed` action with `drainStep`. The safety depth counts the initial state and the entire bound; a reach violation must extend past the initial state and root turns. The four exit run pairs and ten exit mutants use recipes, with an exact trace of the initial state and the full recipe on each violation. The original run twins leave the trace length unset. The script and the Rust module use the same names for `CONSTANTS`, `INVARIANTS`, `TIGHT`, `WITNESSES`, `RUNS`, `RUN_SETTINGS`, `MUTANTS`, `MUTANT_RECIPES`, `DRAINED`, `PENDING_REMOVE`, `UNSEALED`, `SEALS_OPEN`, `SKIPS_PUBLISH`, `HANDOFF_RUNS`, `HANDOFF_MUTANTS`, `DRAIN_ROOT` and `DRAIN_TURNS`. Rust recipes list shared parts in turn order. The family supplies `BOUND` 12 and `UNCERTIFIED` 4, takes its witness names from tables and declares no replay. `Dispatch::inputs` checks settings before reading `suffix.qnt`; the family reads strict UTF-8, refuses a missing or undecodable model, and reads whole a model served by a pipe carrying only packets of at most 64 KiB, where the script can cut a packet. `command` refuses an unset invariant outside typecheck and passes an empty invariant on. `Dispatch::command` checks each TLC step or recipe against the returned argv. `crates/kestrike-tools/src/quint_check/suffix_recorded.json` holds the sixteen fields, input names, model digest, whole `case.qnt`, and argv of each case, plus synthetic states and the list of prefixed violations across all families. The recording names the runner blob as provenance and the tests pin `quint/suffix_check.py`, `quint/tenure_check.py`, `quint/detect_route_check.py` and `quint/suffix.qnt`. After any pinned input changes, or after a runner edit changes any recorded case, input text, argv, synthetic refusal row or prefixed-violation row, use the [suffix handoff recorder](https://github.com/ahrav/kestrike/pull/2247) in a fresh checkout of the changed commit with Python 3.9.25. Keep the recording once two runs give identical bytes. |
| `crates/kestrike-tools/src/quint_check/tenure/` | `quint/tenure_check.py` | The family's constant, name lists, model texts, mutants, schedule rule and three recipe builders, under the same names in both: `CONSTANTS`, `INVARIANTS`, `TAKEOVER_INVARIANTS`, `WITNESSES`, `FLIP_CONDITION`, `DEVICE_FAILURE_RETIRES`, `DEVICE_FAILURE_TARGET`, `RECORDED_HOLDER_RETIRES`, `CONFIRMED`, `TAKEOVER_HOLDER`, `NAMED`, `TENURE_CHECK`, `BIND_WITHOUT_EVENT`, `MUTANTS`, `RESTART_ONLY`, `RESTART_ALSO`, `RESTART_STEP`, `RESTART_CASES`, `TAKEOVER_STEP`, `TAKEOVER_CASES`, `schedule`, `fresh_foreign_attach`, `mid_tenure` and `arm`, each list and each mutant's replacements in the same order. In the Rust module a dict of constants is an ordered array of pairs, a step dict is the struct `Schedule`, a mutant row is the struct `ModelMutant` of its name, its invariant and its replacements, `schedule` gives `None` for the empty dict, and `mid_tenure` takes `unregisters` with no default. The family's recipes, ends, model-text replacements, the small tables of its run controls and arm root, and its checked runs, under the same names in both: `RESTART_FB`, `DEVICE_FAIL_RERUN`, `RETIRED_V2`, `FRESH_H1`, `CHAIN`, `INTERRUPTED`, `THREE_HOP`, `PAUSED_SUCCESSOR`, `REUSED_KEY`, `EMAX_FOUR`, `RUN_MUTATIONS`, `REUSED_KEY_CONTROLS`, `UNKNOWN_RESTART`, `CRASHED_RESTART`, `REGISTERED_CRASH_RESTART`, `REGISTER_ISSUES`, `REGISTERS_ALWAYS`, `REGISTER_INVERTED`, `REGISTER_READS_TABLE`, `LISTED_REGISTER_FAILS`, `ARM_BUMP_UNKNOWN_RERUN`, `ARM_MOVED`, `ARM_PAUSED`, `UNRECORDED_ARM`, `ARM_ROOT`, `ARM_TURNS`, `ARM_CONSTANTS`, `ARM_WITNESSES`, `SKIPS_REREAD`, `ARM_REPORT2_SKIPS_TENURE`, `REPORT2_SKIPS_HOLDER`, `REPORT2_UNRECORDED`, `PAUSED_ACROSS_TAKEOVER`, `ARM_ROOT_MUTANTS`, `RESTART_WON`, `RACE_LOST` and `RUNS`, each recipe's actions, each table's rows and each row's replacements in the same order. In the Rust module a recipe is a `Vec<String>` built once on first read from literal actions, the builders and the recipes it names, a dict is an ordered array of rows, a run of `RUNS` is the triple of its name, its recipe and its end, `ARM_ROOT` refers to `UNKNOWN_RESTART`, and the trace lengths of `REUSED_KEY_CONTROLS` are taken from `REUSED_KEY`. The family's reclaim builders, reclaim recipes, ends, model texts, guard texts and reclaim roots, under the same names in both: `TAKEOVER_IGNORES_E`, `HOSTS_LINE`, `hosts`, `constant`, `RECLAIM_INIT`, `RECLAIM_INVARIANTS`, `r_takeover`, `r_cas`, `r_end`, `r_attach`, `r_reclaim`, `FOUR`, `RECLAIM_ROOTS_PAUSED`, `PAUSED_ENDED`, `LATE_REGISTER`, `REGISTERED_ENDED`, `REATTACHED`, `ENDED_PREDECESSOR`, `RACED`, `STALE_CAS`, `FAILED_LATE`, `STALE_CAS_RECOVERY`, `REKEYED`, `REKEYED_POLL`, `REKEYED_SUCCESSOR`, `REKEYED_OLDER`, `TENURE_KEY_REKEYS`, `DEPOSED_REKEYS`, `REATTACHED_UNENROLLED`, `UNREGISTERED_PREEMPT`, `ENDED_ARM`, `UNREGISTERED_ARM`, `PAIR_DROPPED_ARM`, `UNREGISTERED_ARM_END`, `LISTED_KEY_REMOVED_ARM`, `LISTED_KEY_REMOVED_END`, `UNREGISTERED_END`, `MISSING_OWNER`, `ENDED_BEFORE_REPORT_2`, `OWNER_ENDED`, `FOREIGN_POLL`, `DEPOSED_SERVING`, `SUPERSEDED_POLL`, `RECLAIMED_3`, `RACING_POLL`, `processes`, `DROPPED_KEY_HOLDER`, `DROPPED_KEY_RESTART`, `ENDED_PREEMPT_MOVES`, `REJUDGED_HOLDER`, `REJUDGED_HOLDER_END`, `RECORDED`, `DRAINING_OWNER_ENDED`, `DRAIN_LOSS`, `DRAIN_STATUS`, `DRAIN_OBSERVE`, `OWN_KEY_ENDED`, `SELF_PREEMPT_UNREGISTERED`, `SELF_PREEMPT_END`, `SELF_PREEMPT_NON_HOLDER`, `NON_HOLDER_PREEMPT_END`, `SELF_PREEMPT_UNREGISTERS`, `NON_HOLDER_UNREGISTERS_END`, `SELF_PREEMPT_RELEASES`, `ABSENT_THEN_TAKEOVER`, `PAUSED_ABSENT_REGISTERED`, `chain`, `chain_settings`, `REPLACED`, `TRANSFERRED_REATTACH`, `KEY_MAP_SPENT`, `DRAIN_DECIDED_PREEMPT`, `DRAIN_DECIDED_PREEMPT_TRANSFERRED`, `ACTIVE_ALONE`, `ISSUABLE`, `ENDABLE`, `NAME_GUARD`, `NO_END`, `REFUSES_ENDED_HOLDER` and `RECLAIM_ROOTS`, each recipe's actions, each builder's actions and edits, the names of `RECLAIM_INVARIANTS` and the roots in the same order. In the Rust module `hosts`, `constant`, `processes` and `chain_settings` give each model edit as a pair of owned texts, the form a case holds; a recipe cut at an action's first position panics with the value's name and the action where its recipe lacks the action; a root of `RECLAIM_ROOTS` is the triple of its name, its prefix and its turns; and `REFUSES_ENDED_HOLDER` extends `TAKEOVER_HOLDER`. The family's two reclaim tables, under the same names in both: `RECLAIM_RUNS` and `RECLAIM_MUTANTS`, each table's rows, each row's recipe and each row's model edits in the same order. In the Rust module a table is an array of rows: a run of `RECLAIM_RUNS` is the quadruple of its name, its recipe, its end and its model edits, a mutant of `RECLAIM_MUTANTS` the quadruple of its name, its invariant, its recipe and its model edits; each model edit is a pair of owned texts; and a row cut at an action's first position panics with the row's name and the action where its recipe lacks the action. The family's search text and its two case builders, under the same names in both: `prefixed`, `arm_root_cases` and `reclaim_cases`, the cases in the same order with every field of each. In the Rust module `prefixed` takes its step as an `Option`, `None` for `reclaimStep`; each builder takes its tables as arguments and returns its cases in a vector or its first refusal; and where a run, a root or an action that a builder reads by name is missing from its table, the builder gives a refusal that names the case and the missing run, root or action, where the Python file raises `KeyError` or `ValueError`; a search bound that overflows `usize` gives a refusal that names the case, where a Python integer has no bound. The family's handoff schedule, under the same names in both: `HANDOFF_INIT`, `ISSUED`, `TRANSFERRED`, `target`, `own_restart`, `HANDOFF_FB`, `UNKNOWN_UNCOMMITTED`, `REFUSED`, `RACE`, `STALE_TAKEOVER`, `LAST_ATTEMPT`, `TAKEOVER_BUMPS`, `PENDING_REQUEST`, `TARGET_ENDED`, `ON_READ`, `TARGET_ON_READ`, `TRANSFER_APPLIED`, `HANDOFF_RUNS`, `HANDOFF_MUTANTS`, `HANDOFF_ROOTS`, `HANDOFF_REACHES` and `handoff_cases`, each recipe's actions, each table's rows, each row's model edits and the 72 cases with every field in the same order. In the Rust module a run of `HANDOFF_RUNS` is the quadruple of its name, its recipe, its end and its model edits, a mutant of `HANDOFF_MUTANTS` the quadruple of its name, its invariant, its recipe and its model edits, and a root of `HANDOFF_ROOTS` the quadruple of its name, its prefix, its turns and its model edits; `handoff_cases` takes the four tables, the reclaim mutants and the model mutants as arguments, and where a root, a run or a mutant it reads by name is missing it gives a refusal that names the case, the table and the row, where the Python file raises `KeyError`; a root whose prefix length plus turns overflows `usize` gives a refusal that names the case, where a Python integer has no bound, and a sum of `usize::MAX` is written with its depth one more; and the first read of `HANDOFF_MUTANTS` panics with the row's name and the action or the mutant where `UNKNOWN_UNCOMMITTED` lacks `decideOf(1)` or `MUTANTS` lacks `target-activates-on-read`, where the Python file raises `ValueError` or `KeyError` at its load. The family's registration, under the same names in both: `cases`, in order the typecheck, `tenure-safety`, a case for each of `INVARIANTS` (under `RESTART_STEP` for a name of `RESTART_ONLY`), `tenure-takeover-<name>` for each of `TAKEOVER_INVARIANTS` but `ArmFbConfirmed`, a reach case for each of `WITNESSES` under `schedule`, a case for each run of `RUNS` with its `RUN_MUTATIONS`, the 35 run controls, the arm root's cases, `tenure-reach-witnessRerunAfterRecordedRefusal`, `tenure-restart-<name>` for each of `RESTART_ALSO`, a case for each of `MUTANTS` under `schedule`, the reclaim cases, the handoff cases and `tenure-replay`, 482 cases; the reduction of the standbys family, `entries`, `items`, `code`, `prune` and `mutated`, where `entries` takes the rule that the default entry `init` is left out where the extra text holds `action caseInit` as a substring (an `init` that the case's own texts name stays an entry) and `prune` the rule that a name refuses where two types or two items of the other kinds define it, both as arguments that the standbys family gives its own rules in; `inputs`, which reads `tenure.qnt` once from the source directory its caller names and trusts that directory, prunes it for every command but the typecheck and the replay and, for a pruned command, refuses a mutation that changes no item of the instance or that a later mutation needs, and writes `case.qnt` as the frame for `coreCase` over `tenure` with the one binding `BOUND`; under another name, `argv` of `family.rs` gives the argv forms of the script's `command`: the replay argv, the typecheck argv, or the verify argv with `--init caseInit` where the extra text holds `action caseInit` and behind it `--step recipe`, `--step <step>` or neither. In the Rust module `cases` takes `RUNS`, `RUN_MUTATIONS` and `MUTANTS` as arguments, and where a run, a run's mutations, a model mutant or an action it reads by name is missing it gives a refusal that names the case and the missing row or action, where the Python file raises `KeyError` or `ValueError`. Stated differences of the registration: a model that is missing or no UTF-8 is a refusal that names the file, and the Rust read decodes strict UTF-8 where the script decodes under the interpreter's preferred encoding, which can depend on the locale; an entry at the model's path that is no regular file is a refusal that names the path, made on the opened file before any read, where the script reads it; for a command that prunes, a model with no line equal to `}` or, behind that check, no line that starts with `module ` is a refusal that names the case, in the Rust module's words; a verify argv for a case with no invariant is a refusal; the dispatch refuses the replay's inputs until its traces bind. The tests compare against `crates/kestrike-tools/src/quint_check/tenure/head_recorded.json`, `crates/kestrike-tools/src/quint_check/tenure/runs_recorded.json`, `crates/kestrike-tools/src/quint_check/tenure/reclaim_recorded.json`, `crates/kestrike-tools/src/quint_check/tenure/reclaim_tables_recorded.json`, `crates/kestrike-tools/src/quint_check/tenure/reclaim_cases_recorded.json`, `crates/kestrike-tools/src/quint_check/tenure/handoff_recorded.json` and `crates/kestrike-tools/src/quint_check/tenure/tenure_recorded.json`, whose heads name the blobs of `quint/check.py`, `quint/tenure_check.py` and `quint/standbys_check.py`; the head of `tenure_recorded.json` also names the blob of `quint/tenure.qnt`. Where that model has another blob, each case's two texts are built with its mutations left out, which must succeed, and its file names, its argv and its `case.qnt` digest are still compared; only its `tenure.qnt` digest is passed over, the prune rows and the refused inputs rows on the tree's model are passed over whole, and an inputs row on the tree's model whose recorded result is its texts is built with its mutations left out, which must succeed, and held to its file names and its `case.qnt` digest, each named on standard error with what was passed over. Every case that reads `handoff_recorded.json` or `tenure_recorded.json` fails where `quint/tenure_check.py` or `quint/standbys_check.py` has another blob than that recording's head names; for the five earlier recordings the blob case alone fails; and the tenure case that reads the split rows of the standbys family's recording fails where `quint/standbys_check.py` has another blob than that recording names. After any edit of one of the three files, record the seven documents again with Python 3.9.25 using the [recorder in PR 2098](https://github.com/ahrav/kestrike/pull/2098) for `head_recorded.json`, the [recorder in PR 2121](https://github.com/ahrav/kestrike/pull/2121) for `runs_recorded.json`, the [recorder in PR 2126](https://github.com/ahrav/kestrike/pull/2126) for `reclaim_recorded.json`, the [recorder in PR 2135](https://github.com/ahrav/kestrike/pull/2135) for `reclaim_tables_recorded.json`, the [recorder in PR 2142](https://github.com/ahrav/kestrike/pull/2142) for `reclaim_cases_recorded.json` and the [recorder in PR 2160](https://github.com/ahrav/kestrike/pull/2160) for `handoff_recorded.json` and the [recorder in PR 2161](https://github.com/ahrav/kestrike/pull/2161) for `tenure_recorded.json`, the last also after an edit of `quint/tenure.qnt`. The first recorder and the third resolve the commit once, make a private detached worktree of it, point the interpreter's bytecode cache at a new empty directory before they load any file of that worktree, so `quint/check.py` and every module it loads compile from their source, and hash the three pinned files of that worktree; the second runs in a clean checkout of the changed commit, reads its files from the checkout it is started in, and points the bytecode cache at a new empty directory before it loads `quint/check.py`; the fourth runs in a clean checkout of the changed commit, points the bytecode cache at a new empty directory, and serves every module file under the repository's root that the interpreter loads from bytes it read once and checked against that commit's blob; the fifth runs in a clean checkout of the changed commit, points the bytecode cache at a new empty directory, and serves the three pinned files to the interpreter from bytes it read once and checked against that commit's blob; the sixth runs in a clean checkout of the changed commit and points the bytecode cache at a new empty directory so every loaded module compiles from its source; the seventh runs in a clean checkout of the changed commit and points the bytecode cache at a new empty directory so every loaded module compiles from its source; where the edit changes a recorded count or value, change that recorder's assertions and the Rust module with it; the fifth recorder also asserts the first and last line numbers of `prefixed`, `arm_root_cases` and `reclaim_cases` in `quint/tenure_check.py` and stops where an edit moves one of them, so change those assertions with such an edit. Callers of the Rust module read these contracts: `schedule` takes a bare witness or mutant name and gives `None` where the case keeps the default scheduler; `fresh_foreign_attach(stale)` lists the foreign attachment in both forms and records its attach event in the stale form alone; `mid_tenure("reset", true)` reaches its last action, `landQueued`; `arm(p)` is the suffix that follows restart `p`'s Report #1; and a mutant's `invariant` is the property a check of the edited model is expected to report violated, with its replacements applied in order. |
| `crates/kestrike-tools/src/quint_check/visit.rs` | `quint/visit_check.py` | The visit family's cases, input texts and command: `CONSTANTS`, `BOUND` at 8, each overlaid by every setting of a case in `case.qnt`; the fifteen names of `WITNESSES`, which one case holds to the declarations of `quint/visit.qnt`; `RUNS`, whose Rust rows `three_extents` and `right_held` the shared form `checked` names `visit-run-three-extents` and `visit-run-right-held`; `MUTANTS`, each row named `visit-mutant-<invariant>` with `BOUND` at the length of its recipe; `cases`, `inputs` and `command` of the Python file are `cases` of the Rust module and the shared forms `checked`, `mutant`, `bindings`, `framed` and `instance_argv` of `crates/kestrike-tools/src/quint_check/forms.rs`. Stated difference: a row of `MUTANTS` in the Python file ends in a mapping of settings laid over `BOUND`, empty in all four rows, and the Rust rows hold no such column; an editor who fills one adds the column to the Rust rows in the same change. The cases of `crates/kestrike-tools/src/quint_check/visit_tests.rs` hold every case, its texts and its argv to `crates/kestrike-tools/src/quint_check/visit_recorded.json`, recorded from the Python file and pinned and recorded again as the extent row states; the document's `made` member, the Python file's case for a row with three settings, is read by no case. The tool `visit_fixtures` reads its directed recipes from the Rust module: the two rows of `RUNS`, whose recipes are `THREE_EXTENTS` and `RIGHT_HELD`, then `BESIDE` and `DIRECT`, which only the writer reads. |
| `crates/kestrike-tools/src/quint_check/watchdog.rs` | `quint/watchdog_check.py` | The watchdog family's cases, input texts and argv. `WITNESSES` and `MUTANTS` under the same names in both, and the checked runs `RUNS`, which in the Rust module take their names and recipes from rows 0 and 1 of `RECIPES` of `crates/kestrike-tools/src/tools/watchdog_fixtures.rs` by position and hold the outcome texts of the Python file's `RUNS`, two runs in both; `KILLS`, whose trace length is the index of the named action `rearm` in the mutant's recipe plus 2: the Rust module refuses the family's cases where the recipe holds no such action, where the Python file ends at its load; `cases`, `inputs` and `command` of the Python file are `cases` of the Rust module and the shared forms `checked`, `mutant`, `instance` and `instance_argv` of `crates/kestrike-tools/src/quint_check/forms.rs`; the recipe block of `case.qnt` is grouped by action, as `case::grouped` of `crates/kestrike-tools/src/fixtures/case.rs` writes it, behind the case's extra text, and `BOUND` takes the case's setting or else the family's default as the text stands. `crates/kestrike-tools/src/quint_check/watchdog_tests.rs` holds the Rust module to the rows of `crates/kestrike-tools/src/quint_check/watchdog_recorded.json`, recorded from the Python file, through the family's callbacks and through the dispatch; while `quint/watchdog.qnt` differs from the blob the rows name, it passes over the model copy's digest and the application of the mutations. Stated differences: the model is read as strict UTF-8, where the Python file decodes it in the locale's encoding; a case other than a typecheck whose invariant is unset is refused, where the Python file gives an argv that holds no value at the invariant's place, and no case the Python file declares is such a case. |
| `crates/kestrike-tools/src/quint_check/watermark.rs` | `quint/watermark_check.py` | The watermark family's cases, input texts and argv. `INVARIANTS`, `WITNESSES`, `RUNS` and `MUTANTS` under the same names in both: one `watermark-<invariant>` case an invariant, and each mutant with its invariant and mutation and no recipe or setting; the three written-out cases of the Python file are `watermark-mutant-safety-observe-accepts-any-result`, which takes the mutation of the row `observe-accepts-any-result`, `watermark-uncommitted-timeout-is-unwitnessed`, which holds the mutation `UNCOMMITTED` of the Rust module and expects `ok`, and `watermark-run-restart-keeps-the-mark-from-empty-mark` (`restarted`), which takes the recipe of the run `watermark-run-restart-keeps-the-mark` and the mutation of the row `restart-from-empty-mark`, with `trace` the index of `restart` in its recipe plus 2; a row the written-out cases name and the tables lack, or a recipe with no `restart`, refuses the family's cases, where the Python file ends while it builds them; `cases`, `inputs` and `command` of the Python file are `cases` of the Rust module and the shared forms `typecheck`, `safety`, `reach`, `directed`, `mutant`, `instance` and `instance_argv` of `crates/kestrike-tools/src/quint_check/forms.rs`; the recipe block of `case.qnt` holds one branch a turn, as `case::turned` of `crates/kestrike-tools/src/fixtures/case.rs` writes it, behind the case's extra text, and `BOUND` takes the case's setting or else the family's default. `crates/kestrike-tools/src/quint_check/watermark_tests.rs` holds the Rust module to the rows of `crates/kestrike-tools/src/quint_check/watermark_recorded.json`, recorded from the Python file, through the family's callbacks and through the dispatch; while `quint/watermark.qnt` differs from the blob the rows name, it passes over the model copy's digest and the application of the mutations. Stated differences: the model is read as strict UTF-8, where the Python file decodes it in the locale's encoding; a case other than a typecheck whose invariant is unset is refused, where the Python file gives an argv that holds no value at the invariant's place, and no case the Python file declares is such a case. |
| `crates/kestrike-tools/src/quint_check/window.rs` | `quint/window_check.py` | The window family's cases, input texts and argv. `WITNESSES`, `BOUND_A`, `RUNS` and `MUTANTS` under the same names in both, each recipe of the Rust module the concatenation of its parts; each reach case takes the setting `BOUND` 14; `cases`, `inputs` and `command` of the Python file are `cases` of the Rust module and the shared forms `typecheck`, `safety`, `reach`, `directed`, `mutant`, `instance` and `instance_argv` of `crates/kestrike-tools/src/quint_check/forms.rs`; the recipe block of `case.qnt` is grouped by action, as `case::grouped` of `crates/kestrike-tools/src/fixtures/case.rs` writes it, behind the case's extra text, and `BOUND` takes the case's setting or else the family's default. `crates/kestrike-tools/src/quint_check/window_tests.rs` holds the Rust module to the rows of `crates/kestrike-tools/src/quint_check/window_recorded.json`, recorded from the Python file, through the family's callbacks and through the dispatch; while `quint/window.qnt` differs from the blob the rows name, it passes over the model copy's digest and the application of the mutations. Stated differences: the model is read as strict UTF-8, where the Python file decodes it in the locale's encoding; a case other than a typecheck whose invariant is unset is refused, where the Python file gives an argv that holds no value at the invariant's place, and no case the Python file declares is such a case. |
| `crates/kestrike-tools/src/rc11/` | `scripts/judge-rc11.py` | The judge's commands `options`, `identity` and `judge`, their arguments, exits and refusal sentences: the litmus reader (`program`, `compact`, `dropped` and `fence_lines` in both), the relation rules (`field_defects`, `relation_defects` and `read_litmus`), the identity record with its pins and `check_identity`, the judgment of each recorded run (`check_command`, `judge_test` and `judge`), and the report and the receipt (`derive`, `receipt` and `inputs`). The Rust module also serves `derive`, which the Python file lacks. It reads each file once per judgment where the read succeeds and takes a digest from the bytes it judged, where the Python file reads a litmus file, `identity.json` and each run file again for the receipt; and it refuses a symbolic link at `identity.json`, at a `herd-*` name or at `pins.txt`, which the Python file reads through. Where the interpreter composes text (the usage block, the exception behind `malformed evidence: `, the decoder's words) the Rust module writes its own words, and its writer quotes a path where the Python file's prints a path object. The cases of `crates/kestrike-tools/src/rc11/replay_tests.rs` replay the rows of `crates/kestrike-tools/src/rc11/replay_recorded.json`, which a recorder kept outside the tree wrote under Python 3.9.25 from the Python file's blob at the commit of `main` that the document's head names: the recorder runs the Python file's self-test from that commit's blobs, captures each start of the Python file and each relation plant, and runs the Python file on each of those inputs, on two evidence directories of the lane `rc11` made with herd7 7.58, on one control for each declared test, on boundary inputs of its own and, as the lane starts each command, on the checkout, so an edit of `verification/rc11/expected.json` or of a litmus file fails the command rows until the recorder records them again from that blob. |
| `crates/kestrike-tools/src/rust_text.rs` | `scripts/judge-rc11.py` | The lexer of Rust source: `lexemes` in the Rust module, `rust_lexemes` with `RUST_LEXEME` in the Python file, and `BLOCK_EDGE` in both. The text of a source with its comments and literal contents blanked at the same offsets: `blank` in both, and `code` in the Rust module and `masked` in the Python file, which no other file of the tree calls. |
| `crates/kestrike-tools/src/scan_barriers/command.rs` | `scripts/rust-lane.sh` | The four calls of the lane `barriers` and what it reads of them: `limits` (its lines, into the step summary), `select --cargo-json FILE` (the one line it prints, the executable the lane runs and scans, and a nonzero exit as a failed lane), `identity --cargo-json FILE --target-features LIST --pins FILE --output FILE` (a nonzero exit as a failed lane) and `scan --executable PATH --output FILE --demangler CMD --identity FILE --extents FILE` (the exit, and the report's `credited`, `executable`, `sha256`, `reason`, each entry of `sites` with its `site`, `verdict`, `symbol`, `address`, `size`, `barriers`, `reason` and `calls`, and `identity` with `revision` and `ci`, which its summary prints). The cases of `crates/kestrike-tools/src/scan_barriers/command_tests.rs` hold the tool's side of the calls; no test holds the lane's words of them or joins the lane to the built tool. |
| `crates/kestrike-tools/src/scan_barriers/revision.rs` | `scripts/judge-rc11.py` | `git_revision` runs `git -C <top> rev-parse --verify --quiet HEAD^{commit}`. Both streams must decode. Only a successful reply of 40 or 64 lowercase hexadecimal digits after stripping whitespace gives a revision. `revision_passes_the_git_arguments_and_only_the_supplied_environment_with_replacements_off` observes Git's arguments, environment and stdin; `revision_reads_the_commit_of_the_named_repository` queries an unborn and a committed HEAD; `revision_requires_a_waitable_child_status_before_start` checks admission before Git starts. The recorded document names this script's blob; the module's blob check compares only its `script` member, for the barrier script. `an_empty_path_selects_the_local_git_and_an_absent_path_uses_the_default` distinguishes empty PATH from unset PATH. Stated differences: Rust forces `GIT_NO_REPLACE_OBJECTS=1` and supplies null stdin with descriptors 0 through 2 open at launch; Python inherits the setting and stdin. The caller permits pipe creation and nonblocking I/O for the shared collector. Rust refuses before spawn with SIGCHLD ignored or `SA_NOCLDWAIT`; Python can read a lost status as zero and accept a valid id on decodable streams. A start or decoding error gives the Rust refusal, with strict UTF-8 instead of the locale encoding. On Linux, Rust continues the search on ENOENT, ENOTDIR, EACCES, ESTALE, ENODEV and ETIMEDOUT. Any other start error (for example ELOOP, ENOEXEC or ENAMETOOLONG) ends it, where Python can find a later candidate. A non-final PATH entry of PATH_MAX bytes or more refuses before the first start; Python still searches. With PATH absent, Rust uses the C library's default. By code inspection, musl includes `/usr/local/bin` before Python's `/bin:/usr/bin`, so a different Git can run; no lane builds musl. An empty PATH instead searches the working directory. Inheritable descriptors above 2 remain open in Rust and are closed by Python. The shared runner's child dispositions and interrupt handling apply instead of those of `subprocess`. |
| `crates/kestrike-tools/src/test_run/command.rs` | `scripts/rust-lane.sh` | The quarantine lane's reading of a registry row's recipe: the opening words `bash scripts/tool.sh reproduce-test`, optionally behind exactly the lane's three words `RUSTUP_TOOLCHAIN=<STABLE> CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only`; the query `--registry-key`, which the lane starts as those three words, `--registry-key` and the recipe's other words, and whose answer it credits only at exit 0 with an empty standard error and one JSON object of the keys `target`, `id` and `reported` followed by a line feed: `target` and `id` compared with the row's, and the `reported` text of the run's exit the opening words of the verdict a reported row needs; and the `artifact: ` line of the run's standard error and the `artifact.json` it names, which the lane reads for the summary's executable line. The cases of `crates/kestrike-tools/tests/rust_lane/quarantine.rs` hold the pair. |
| `crates/kestrike-tools/src/test_run/run.rs` | `scripts/rust-lane.sh` | The codegen units of a release run's children: `LIBRARY_TEST_UNITS` in both, 16, which the lane exports for its loom lane and `release_units` sets as `CARGO_PROFILE_RELEASE_CODEGEN_UNITS` in the environment a release run is made over. The case `the_release_count_is_the_lane_scripts_count` of `crates/kestrike-tools/src/test_run/run_tests.rs` reads the lane script's one line `LIBRARY_TEST_UNITS=<n>` and fails where the two differ. |
| `crates/kestrike-tools/src/tools/burst_fixtures.rs` | `quint/burst_check.py` | The two checked runs: the first two rows of `RECIPES` and `RUNS`. |
| `crates/kestrike-tools/src/tools/escrow_fixtures.rs` | `quint/escrow_check.py` | The four checked runs, each with its volume: the first four rows of `RECIPES` and `RUNS`. |
| `crates/kestrike-tools/src/tools/fill_fixtures.rs` | `quint/fill_check.py` | The traces' names, recipes, seeds and step counts, in the Rust module and in `fixtures()`: `RECIPES` as `FIXTURE_RECIPES`, whose first two rows are the family's `REPLACEMENT` and `EXHAUSTED` of `crates/kestrike-tools/src/quint_check/fill.rs`; the seed `0x1f10` of every directed trace; `SEEDS` as `FIXTURE_SEEDS`; and `STEPS`, 8. `crates/kestrike-tools/tests/fixture_writers.rs` compares each trace the tool writes with the committed one. The shared launcher on Linux refuses an ignored `SIGCHLD` or `SA_NOCLDWAIT` before starting Quint; the Python file can lose the child status. The Linux launcher also refuses executable files in a format the operating system does not recognize. A model copy, a `case.qnt` or a rewritten trace longer than the soft `RLIMIT_FSIZE` is refused with `EFBIG` before a byte of it is written, where the Python file leaves a prefix. A trace nested up to `json::MAX_DEPTH` levels is read and a deeper one refused with the reader's words; the Python file raises `RecursionError` from about 992 levels on, a level that moves with the caller's depth. |
| `crates/kestrike-tools/src/tools/gate_fixtures.rs` | `quint/gate_check.py` | The four checked runs: the first four rows of `RECIPES` and `RUNS`, with `SUBMIT` in both. The turns up to a submitted report are `REPORTED` in the Python file and the macro `reported!` in the Rust module, whose constant `REPORTED` holds the macro's turns, which no row of `RECIPES` reads and the mutant recipes of `crates/kestrike-tools/src/quint_check/gate.rs` read. The second checked run writes those turns out after its first turn in the Rust module. |
| `crates/kestrike-tools/src/tools/grace_fixtures.rs` | `quint/grace_check.py` | The four checked runs: the first four rows of `RECIPES` and `RUNS`. |
| `crates/kestrike-tools/src/tools/lookup_fixtures.rs` | `quint/lookup_check.py` | The three checked runs: the first three rows of `RECIPES` and `RUNS`. |
| `crates/kestrike-tools/src/tools/marklog_fixtures.rs` | `quint/marklog_check.py` | The three checked runs: the first three rows of `RECIPES` and `RUNS`. |
| `crates/kestrike-tools/src/tools/peak_rss.rs` | `scripts/rust-lane.sh` | The start of the tool as Cargo's runner: `runner_variable` of the lane sets `BUILT` to `target/tools/<host>/debug/kestrike-tools` from its `rustc -vV` line, the path the launcher prints for the binary it built (`scripts/tool.sh`, `printf '%s' "$top/target/tools/$host/debug/kestrike-tools"`), and the lane's `RUN` names `$BUILT . peak-rss run`, the tool's `NAME` and its command `run`; the case `peak_rss::tool::the_lane_s_runner_value_names_the_binary_the_launcher_builds` of the tools crate reads both files as text and fails where the two paths part or the value names another tool. The lane's patterns: the three of `UNIT_TEST_PROCESSES` and `cargo`, which `peak_bound` and `compiler_bound` pass to `check`, stand inside NAME's subset, which `peak_rss::tool::each_pattern_the_lane_passes_is_one_the_check_compiles` holds. The lane's host and the launcher's are rustup's toolchain host by two reads, `rustc +$STABLE -vV` and `rustup show`, which agree where the launcher starts. |
| `crates/kestrike-tools/src/tools/put_fixtures.rs` | `quint/put_check.py` | The traces' names, recipes, seeds and step counts, in the Rust module and in `fixtures()`: `RECIPES` as `FIXTURE_RECIPES`, whose rows `successor` and `failed_header` are the family's `SUCCESSOR` and `FAILED_HEADER` of `crates/kestrike-tools/src/quint_check/put.rs` and whose other rows open with `ready!` where the Python file's open with `READY`; the seed `0x2a00` of every directed trace; and `SEEDS` as `FIXTURE_SEEDS`, each seed with the steps its trace declares, 5, 7 and 4. The bound 10 of a seeded run and of its `case.qnt` is `STEPS` in both modules. `crates/kestrike-tools/tests/fixture_writers.rs` compares each trace the tool writes with the committed one. The stated differences of the `fill_fixtures.rs` row hold this pair too. |
| `crates/kestrike-tools/src/tools/read_fixtures.rs` | `quint/read_check.py` | The read model's trace writer, which stands in both files until the change that deletes the Python file, as the entry of 2026-12-07 on `read_fixtures` in `docs/DECISIONS.md` states: `generate` and the `__main__` block of the Python file are `traces` and `run` of the Rust module with `write_flagged` of `crates/kestrike-tools/src/fixtures/`. Under the same names in both: `STEPS`, 10; `DEEP_STEPS`, 24; and the text `WALK`. `FIXTURE_RECIPES` and `DEEP_FIXTURE_RECIPES` of the Python file are `RECIPES`, thirteen rows, and `DEEP_RECIPES`, nine rows, each recipe written out where the Python file composes it from `TWO`, `EIGHT` and the rows of `RUNS` and `DEEP_RUNS`; `FIXTURE_SEEDS` and `DEEP_FIXTURE_SEEDS` are `SEEDS` and `DEEP_SEEDS`; the directed traces' seed `0x3b00` is `RECIPE_SEED`; the limit of 60 seconds for one `quint run` is `MODEL.limit`; the flag `--deep` has the help line `write the deep instance's traces` in both; a seeded trace steps by `step` and under `--deep` by `walk`; and the record under `#meta.read` holds `recipe`, `seed`, `steps`, `model_sha256`, `commands` and `ahead` in that order. The directories `FIXTURES` and `DEEP_FIXTURES` of the Python file are the two read rows of `WRITERS` in `crates/kestrike-tools/tests/fixture_writers.rs`, whose cases hold each trace the tool writes to the committed trace byte for byte. No case starts the Python writer or compares the two: an edit of a recipe, a seed, a step count or `WALK` is made in both files, and the committed traces are written again with the tool. Stated differences: the tool passes `--out-itf ../<name>.itf.json`, where the Python file passes the absolute path; it removes an entry at `<output>/<name>.itf.json` before Quint runs, where the Python file leaves it for Quint to overwrite; it writes the trace through a new file in `<output>/<name>/` and a rename, where the Python file truncates the trace in place; a failure is one line `read_fixtures: <message>` with exit 1, where the Python file ends in a traceback; a stream that cannot be written is exit 120; the usage and the help name `read_fixtures` with the tool's own description; behind `the trace is unreadable: ` stand the Rust reader's words for the error, where the Python file writes the interpreter's exception; the trace decodes as UTF-8, where the Python file decodes the locale's encoding; and the model is read once, its digest and each copy from that read and each copy holding the model's bytes, where the Python file reads the model again for each trace with universal newlines and writes the normalized text. |
| `crates/kestrike-tools/src/tools/reclaim_fixtures.rs` | `quint/reclaim_check.py` | The four checked runs: the first four rows of `RECIPES` and `RUNS`. |
| `crates/kestrike-tools/src/tools/register_fixtures.rs` | `quint/register_check.py` | The three checked runs: the first three rows of `RECIPES` and `RUNS`. |
| `crates/kestrike-tools/src/tools/settle_fixtures.rs` | `quint/settle_check.py` | The four checked runs that a replay trace records: the four rows of `RECIPES`, and the rows of `RUNS` other than `settle-run-rowless-settle`. |
| `crates/kestrike-tools/src/tools/watchdog_fixtures.rs` | `quint/watchdog_check.py` | The two checked runs: the first two rows of `RECIPES` and `RUNS`. |
| `crates/kestrike-tools/src/tools/weaken_orderings/execute.rs` | `scripts/rust-lane.sh` | The GenMC lane's deadlines: `GENMC_DEADLINE`, the sum of a case's `deadline 5m` for its `cargo check` and `deadline 15m` for its checker, and `GENMC_SETUP`, the lane's `deadline 40m` for the checker's provisioning plus 5 minutes; and `STOP_GRACE`, 45 seconds, which outlasts the 30 seconds `stop_group` of the lane gives a stopped session. |
| `crates/kestrike-tools/src/tools/weaken_orderings/pins.rs` | `scripts/rust-lane.sh` | The codegen units of the loom tests' release build of the library test target: `LIBRARY_TEST_UNITS` in both, 16, which the lane exports and the tool sets as `CARGO_PROFILE_RELEASE_CODEGEN_UNITS` in `lane_env`. `every_tool_that_builds_the_library_test_target_in_release_names_one_unit_count` of `crates/kestrike-tools/tests/rust_lane_loom.rs` reads both and fails where they differ; it also reads `CODEGEN_UNITS` of `crates/kestrike-tools/src/scan_tag_compare/run.rs` and `LIBRARY_TEST_UNITS` of `crates/kestrike-tools/src/test_run/run.rs`, the count of the tool `reproduce-test`. |
| `crates/kestrike-tools/src/tools/weaken_orderings/run.rs` | `scripts/tool.sh` | The files the launcher builds the tool from, which a run's `HEAD` check holds against `HEAD`: `JUDGING` in the Rust module lists `crates/kestrike-tools`, the root `Cargo.toml`, `.cargo/config.toml`, `scripts/tool.sh`, `.github/workflows/agent-checks.yml`, whose `STABLE` pin the launcher reads, and the root `Cargo.lock`, from which the launcher's `cargo build --locked` resolves the tool's dependencies. |
| `crates/kestrike-tools/src/tools/weaken_orderings/runner.rs` | `scripts/rust-lane.sh` | The paths the GenMC lane builds from a case's name: the directory `run-<case>` beside the kernel package, which the lane removes and makes, and the evidence files `genmc-<case>.*` and `check-<case>.txt`. `Runner::genmc` in the Rust module holds each name to `is_case_name` of `crates/kestrike-tools/src/genmc/names.rs` before it starts the lane; the lane script takes the name as given. `Runner::genmc` also holds the comparison of roots that the row of `crates/kestrike-tools/src/genmc/evidence.rs` lists. |
| `crates/kestrike-tools/tests/rust_lane_text.rs` | `scripts/rust-lane.sh` | `measured_run` and `measured_comment` read the `<LANE>_MEASURED_SECONDS` declaration and the comments directly above it. `tlc_allowance` multiplies the factor of the TLC lane's `allowance` line by the declared measure. The cases of `crates/kestrike-tools/tests/rust_lane_checkers/tlc.rs` read the allowance and comments. |
| `crates/kestrike/src/bind/fixture.rs` | `scripts/rust-lane.sh` | The variable `KESTRIKE_REPLAY_TOOLS` and the words of a start through it: the function `quint` of the lane script sets the variable to the one binary its fresh build leaves, `<directory>/<host>/debug/kestrike-tools`, and `tools` of the Rust module reads it and starts that binary as `<binary> <top> <tool> <arguments>`, with the checkout's canonical top ahead of the tool's name, as the launcher starts it. A name that differs between the two leaves the replay tests on the launcher's shared build. `the_runner_takes_the_lanes_own_tools_build_over_an_inherited_one` in `crates/kestrike-tools/tests/rust_lane_quint.rs` holds the lane's side under stand-ins; `a_writer_starts_as_the_binary_the_variable_names_from_the_checkout_s_top` in `crates/kestrike/src/failover/detect_route_replay_tests.rs` starts a writer under the variable in a child process and reads the stand-in binary's record of its words and working directory; `a_tools_start_runs_the_named_binary_on_the_checkout_and_the_launcher_where_none_is_named` in `crates/kestrike/src/bind/fixture_tests.rs` holds the words of both starts. |
| `crates/kestrike/src/bind/identity.rs` | `crates/kestrike-tools/src/fis_controller/mappings.rs` | The kinds and PCI pairs whose serial is the volume id: the rows of `IDENTITIES` whose serial rule is `VolumeId`, `ebs` and `hdd` on the EBS controller `1d0f:8061`, are the pairs of `VOLUME_ID_BINDINGS` in the reader's module, where the constant stays private. The two agree on the shared table `crates/kestrike/src/bind/volume_id_bindings.json`, which a test of each crate reads: `the_volume_id_rows_are_the_recorded_kinds_and_pci_pairs` in `crates/kestrike/src/bind/kind_tests.rs` compares the rows, as the mappings file spells them, with the table, and `the_admitted_bindings_are_the_binder_s_recorded_volume_id_pairs` in `crates/kestrike-tools/src/fis_controller/mappings_tests.rs` compares the constant with it. |

The checked runs of ten of the nineteen `*_fixtures.rs` rows under `crates/kestrike-tools/src/tools/` are each compared with the
committed replay traces: `scripts/test-quint-check.py` compares each run of `RUNS` with its trace's recipe,
and passes over `settle-run-rowless-settle` of `quint/settle_check.py`, the one checked run that no trace records,
and `crates/kestrike-tools/tests/fixture_writers.rs` compares each trace a tool writes with the committed
one. For burst, escrow, gate, grace, lookup, marklog, reclaim, register, settle and watchdog, the family files under
`crates/kestrike-tools/src/quint_check/` read the checked runs from `RECIPES` by position, and their cases compare
each run's name and recipe with the rows recorded from the Python file, so a row moved in a root, or renamed so
that its run's name changes, fails them. An edit of `quint/check.py` fails the cases of each family whose `<family>_recorded.json` the row of
`crates/kestrike-tools/src/quint_check/` lists as recorded again after a runner edit, and an edit of
`quint/<family>_check.py` fails that family's, until its `<family>_recorded.json` is recorded again with the
recorder that the body of [pull request 2108](https://github.com/ahrav/kestrike/pull/2108) gives; the session
recording is made again with the session recorder that row names; an edit of
`quint/<family>.qnt` alone needs no new `<family>_recorded.json`; where it changes the witness lines of grace, lookup, reclaim or
register, the names recording is refreshed as the row of `crates/kestrike-tools/src/quint_check/` says. The same holds for
creation, episode, identity, parked, report, saturation, watermark and window, whose `<family>_recorded.json` is
recorded again with the recorder that the body of [pull request 2187](https://github.com/ahrav/kestrike/pull/2187)
gives, which records the input texts of `creation-replay` as `null`; a change of the witness lines of `quint/report.qnt`
refreshes the names recording too.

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

The cases of binder, detect and route compare their cases, argv and input texts in the same way with `binder_recorded.json`,
`detect_recorded.json` and `route_recorded.json`: an edit of `quint/check.py`, `quint/binder_check.py` or
`quint/detect_route_check.py` fails them until the documents of the edited module's families are recorded again
with the recorder that the message of the commit that added the three documents gives.

The binder writer, `binder_fixtures`, takes its recipes from
`fixture_recipes` of `crates/kestrike-tools/src/quint_check/binder.rs`, whose row holds them, and the binder
case `binder-campaign` runs the recipe of the trace `campaign`. The two detect and route writers,
`detect_route_fixtures` and `detect_witness_fixtures`, take theirs from `fixture_recipes` and `witness_recipes`
of `crates/kestrike-tools/src/quint_check/detect_route.rs`, whose rows hold them.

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
the toolchain nor the built image. The judges are `acceptance`, `control_text`, `hardware_lane`, `hit_gate`, `judge_quint`, `kani`,
`measurement_frame`, `readiness`, `recovery_packages`, `scan_barriers`, `scan_tag_compare`, `selector`,
`sizing_worksheet`, `tla_check` and `verify_receipts`;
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

## The Kani judge

The tool `judge-kani` (`bash scripts/tool.sh judge-kani <command> [action] [options]`) is the Kani
judge of the lanes `kani` and `kani-compare` of `scripts/rust-lane.sh` and the source of the documents
the receipt verifier reads. Each command parses its arguments before any read. A usage fault, a
refusal, malformed evidence and an operating-system error write one line `judge-kani: <words>` on
standard error and exit 2; a failed write to standard output exits 120.

| Command | Options | Reads and writes | Exit |
| --- | --- | --- | --- |
| arguments | none | prints the declaration's CBMC arguments, one a line | 0 |
| bands | none | writes each band file the declaration renders under `crates/kestrike/src/`, following a link at the name | 0 |
| batches | `--profile` | prints the profile's batches, one a line, harnesses separated by spaces | 0 |
| cases | `--profile` | prints the profile's harnesses, one a line | 0 |
| committed | none | prints one JSON array of the checkout paths a receipt binds | 0 |
| compare | `--evidence` | compares `compare-without.*` with `compare-with.*`; prints the comparison | 0 equal, 1 a difference |
| derive | `--evidence`, `--revision`, `--profile` | judges away from the lane's host; prints one JSON object with `report` and `receipt`, and writes no file | 0 |
| evidence-files | `--profile` | prints the run record's name and every batch file of the profile, one a line | 0 |
| identity | `--evidence`, `--kani-home`, `--cargo-kani` | starts `cargo-kani kani --version`; writes `identity.json` and `pins.txt` | 0 |
| inventory | `--evidence` | checks `kani-list.json` against the declaration; prints nothing | 0 |
| judge | `--evidence`, `--profile`, `--kani-home`, `--cargo-kani`, `--revision` | judges on the lane's host; writes `report.json`, then `receipt.json` | the judgment's code, 0 to 3 |
| profiles | none | prints one JSON object of each profile's harnesses | 0 |
| record batch | `--evidence`, `--index`, `--start` | appends batch `--index` to `kani-run.json` | 0 |
| record begin | `--evidence`, `--profile`, `--workers`, `--total`, `--cap` | writes a new run record `kani-run.json` | 0 |
| record complete | `--evidence` | marks the run complete where every batch is recorded | 0 |
| record remaining | `--evidence` | prints the whole seconds the total leaves and the seconds since `begin` | 0 |
| record timeout | `--evidence`, `--index` | records the batch the total cut off | 0 |

The judgment's codes: 0 credited, 1 an outcome mismatch, 2 a tool failure, 3 an interrupted run. The
judge reads each evidence file once, refuses a link at an evidence name and a file above 1 GiB, and
reads a FIFO, a socket or a device as no regular file from its status, ahead of any open.

The cases of `crates/kestrike-tools/src/kani/replay_tests.rs` hold the tool, through its library entry
and through `bash scripts/tool.sh judge-kani` started in a checkout the cases make, to the rows of
`crates/kestrike-tools/src/kani/replay_recorded.json`, which a recorder kept outside the tree wrote from
the starts of the judge's Python file at the commit and blob the document's head names, with the
recorder's SHA-256 as `recorder`, its method as `method` and each mark of a recorded text under `marks`.
The made checkout's `scripts/tool.sh` starts the binary that the launcher built on the crate's own
checkout: the cases start `bash scripts/tool.sh judge-kani -h` there once ahead of the rows, so the
crate's test run needs the pinned toolchain and writes that checkout's `target/tools`.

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
errors leave a line on standard error. The receipt verifier reads the same profiles, cases and
properties from the `tla_check` library in its own process.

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
starts four of its commands, and the tool `verify-receipts` calls the judgment of the fifth, `judge`, in
its own process.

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
commands; the tool `verify-receipts` starts `derive` for a tag comparison lane's receipt and
`callers-gaps` for the barrier lane's callers' run, each through `bounded-start`. `limits` prints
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
