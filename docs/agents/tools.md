# Tools

Read this before you start, add or change a tool under `crates/kestrike-tools`, port a script to one, or
change a file at or under a path that a row of [Rules held twice](#rules-held-twice) names.
The repository's tools are modules of one Rust binary. A caller starts a tool through one launcher, and a
port keeps its script's contract.

## The command

```sh
bash scripts/tool.sh <tool> [argument ...]
```

`<tool>` is the stem of the script the tool replaces. Where two ported scripts share a stem, the name is the
script's directory, a hyphen and the stem. A caller that ran `python3 [-I] <path>/<stem>.py <arguments>`
runs `bash scripts/tool.sh <tool> <arguments>` and changes nothing else.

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
under an older time keeps the old binary until `target/tools` is removed. A first build in a clone writes
the untracked `Cargo.lock`.

The build reads Cargo configuration from the checkout, from each directory above it and from `CARGO_HOME`,
as a script was read from the checkout, so a checkout that another user can write, or one below a
directory another user can write, is no safe place to start a tool from. The launcher adds no check of
its own for that; a tool's own ownership checks run after the build.

### Failures

| Exit | Cause | Output |
| --- | --- | --- |
| 127 | A variable the launcher clears or sets carries an attribute other than export in its shell | `tool.sh: the variable <name> is a name reference`, `... is readonly`, `... is an array`, `... is an integer`, `... carries a case attribute` or, for any other attribute, `... carries the attribute <letters>`, on standard error. Where a variable carries several, the line names the first in this order |
| 127 | The read of those variables' attributes gives no record for a name: the `declare` builtin is disabled, say, or a shell function stands in the place of `builtin` | `tool.sh: cannot read the attributes of the build's variables` |
| 127 | The top level cannot be found | `tool.sh: cannot find the top level` |
| 127 | The workflow path is absent, a directory, a FIFO, a device or another file that is not a regular file once links are followed | `tool.sh: <path> is not a regular file` |
| 127 | The workflow is a regular file that cannot be opened, or a read of it fails | `tool.sh: cannot read <path>` |
| 127 | The workflow holds no pin line, two or more, or a pin whose value holds whitespace | `tool.sh: <path> pins no single STABLE toolchain` |
| 127 | No executable regular file named `rustup` stands on `PATH` | `tool.sh: no rustup on PATH` |
| 127 | `rustup show` names no single `Default host` | `tool.sh: rustup names no single host` |
| 127 | `rustup toolchain list` fails | `tool.sh: rustup lists no toolchains` |
| 127 | The list names no `<pin>-<host>`, `rustup which` fails or names no absolute path, or no executable `rustc` stands beside that `cargo` | `tool.sh: the pinned toolchain <pin>-<host> is not installed; install it with: rustup toolchain install <pin>`, `... has no cargo` or `... has no rustc` |
| 127 | `target/tools/.rustc_info.json` exists and is not a regular file: a link, a dangling link, a FIFO or a directory | `tool.sh: <path> is not a regular file` |
| 127 | The pinned `rustc -vV` exits nonzero or cannot start, or the build fails, a first dependency resolution without network included. A toolchain whose `rustc -vV` succeeds while a later probe of Cargo's fails is refused at the next call that compiles | rustc's or Cargo's output, then `tool.sh: the build of kestrike-tools failed`; the launcher removes a regular `target/tools/.rustc_info.json`, and the next call probes rustc and builds again |
| 127 | An entry of `src/tools/` or `tests/` is outside the rules of [Adding a tool](#adding-a-tool), a tool root lacks `NAME` or `run`, or two tools share a name | the build script's `kestrike-tools build script: <path>: <reason>` line or rustc's error, then the line above |
| 2 | The tool name is missing or names no tool | the binary's `kestrike-tools:` line on standard error |

Every other exit code is the tool's own, and no tool returns 127. The launcher exits 127 on its own
failures even when standard error is closed or full.

## Adding a tool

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
   that several cases share is a case directory of its own, which the others reach as `crate::<helper>`.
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

`cargo fmt --all -- --check` reaches neither the tool roots nor the case files, since they are declared
through `include!`. The `rust-format` job and the rustfmt over every tracked Rust file that `AGENTS.md`
names format them.

A change under either directory reruns the build script, so the next call of `scripts/tool.sh`
rebuilds the binary. Cargo compares the times of the directories and their entries with its last run,
so an entry is missed when the directory and its entries all carry older times, as when an archive
that holds the directory is unpacked with its times: a missed tool's call exits 2 with the binary's
refusal, and a missed case fails `every_entry_of_tests_is_a_case` in
`crates/kestrike-tools/tests/tools.rs`. Removing `target/tools` repairs a missed tool, and removing the
test run's own build directory (Cargo's `build.build-dir`, the target directory unless it is set apart)
repairs a missed case. The generated declarations name each file by its
absolute path, and rustc's diagnostics and a panic's location name a tool or case file by it. The build
script watches the two directories by their absolute paths, so a checkout moved or copied with its
build directory reruns it at the next build, and each generated list asserts at compile time that
`CARGO_MANIFEST_DIR` is the package path it was written for: a list left from another place stops the
build with `the package moved after its build script ran; remove the build directory`.

The change that makes a tool startable deletes its script and the script's self-test with `git rm`, and
edits each caller's command text. The same change removes each row of
[Rules held twice](#rules-held-twice) that names a file it deletes.

## Rules held twice

Each row names a Rust module and a file that stays in the tree: a Python file, a lane script or the
launcher. The two hold the same rules and no check reads both files, so an editor of one reads the other.
Where an edit changes a rule a row lists, change both files in one pull request and show that they agree
on recorded inputs, or port the second file and remove its rows. A second file stays while it stands in
the tree, and a port's own script is listed until the change that deletes it.

| Rust module | File that stays: Python, lane script or launcher | Rules held in both |
| --- | --- | --- |
| `crates/kestrike-tools/src/chaos_replay/` | `chaos/harness/run_scenario.py` | The judge's wait and argument vector and what its exit and receipt mean: `JUDGE_WAIT` in the Rust module and `JUDGE_WAIT_S` in the Python file, 600 seconds; the outcome of each exit, `expected` in the Rust module and `OUTCOMES` in the Python file (0 `held`, 1 `broken`, 2 `invalid`, 3 `incomplete`); a judge's argument vector, `python3 -I -B <judge file> <row> --evidence <evidence> --receipt <receipt>`, which the Python file starts with its own interpreter; and the rule text a broken receipt's detail holds, the row's `control.expect` as a substring of `key.detail` where that detail is a string; the Python file refuses a detail of another kind, and the Rust module also finds the rule as an exact member of a list detail or a key of an object detail. |
| `crates/kestrike-tools/src/chaos_replay/` | `scripts/chaos-receipt-replay.py` | The replay of each stored run receipt: the `out_of_scope` test of `chaos/project.yaml`; the judge and the control's rule text of each row of `invariants` and `scenarios` in `chaos/ledger.json`; the copy of `chaos/` without its top entry `receipts` into one scratch tree for every judge of a call; each `chaos/receipts/*/*.json` outside `fences`, in the order of its path's components, replayed against the judge its row names on `chaos/runs/<run_id>`, with its refusals in the order build, no receipt to compare with, differing fields, an exit that is not the written outcome's, and a broken outcome whose detail lacks the rule text; the fields `run.judged` and `run.interpreter`, which the comparison leaves out; the 64 lowercase hexadecimal digits of `system_build` in a receipt and in each `chaos/runs/*/run.json`; and the line that replaces the refusals gathered before an unreadable project file, ledger or copy. The Rust module reads the root and the scratch parent its caller names as given and checks the owner of neither. |
| `crates/kestrike-tools/src/decimal.rs` | `scripts/gameday-judge.py` | The number rules of the strict JSON read and of a package's windows: `nearest_double` and `spells_shortest` in the Rust module hold the test of `double` in the Python file, a token's nearest double and whether the token has the decimal value of that double's shortest form, within the exponent range of Python's `decimal` module (`EMAX` and `ETINY` in the Rust module); `whole_quotient` holds the test of the interval count in `check_package`, a whole number from 1 to the bound its caller passes, `MAX_INTERVALS`; the product of two decimals and `floor_quotient` hold the exact `*` and `//` of two fractions in `origin_load`, whose index of an interval may pass 300 digits. |
| `crates/kestrike-tools/src/decimal.rs` | `scripts/hit-gate.py` | The exact product of a declared value and a whole number, `Fraction(str(milliseconds)) * 1000` of `microseconds` in the Python file: `Mul<u32>` of `&Decimal` in the Rust module. |
| `crates/kestrike-tools/src/fis_controller/` | `scripts/fis-controller.py` | The checks of a run's inputs before any call and the bounds of one episode, under the same names in both: `Rejected`; `RUN_WINDOWS`, `CLEANUP_WINDOWS`, `RUN_CALLS`, `CLEANUP_CALLS`, `OBSERVER_OPERATIONS`, `KILL_GRACE_SECONDS`, `CLEANUP_PATH_WINDOWS`, `CLOSE_OUT_SECONDS`, `TAG_VALUE_MAX`, `NAME_MAX`, `DEFAULT_BUDGET_SECONDS`, `OPERATOR_KEYS` and `ATTACHMENT_MODES`; `strings` and `positive_seconds`; `check_operator`, `check_manifest`, `check_attachments`, `check_episode`, `check_profiles` and `check_grace`; and `run_bound`, `phase_bound`, `close_seconds`, `episode_bound` and `cleanup_bound`. The Rust module's `check_operator` returns the contract it admits as `Operator` and its `check_manifest` the file it admits as `Manifest`; `check_episode`, `check_attachments`, `check_profiles` and `check_grace` take the `Manifest`, and the bounds take the `Operator` and one profile's decoded value; a bound that converts a whole number past the largest float returns `Error::Overflow`, and a lane whose whole number or boolean names no item of a list or a string of the hardware manifest `Error::OutOfRange`. What every phase records and waits on. The receipt's section: the members of the constructor of `Episode` in the Python file, which the Rust module holds as `Section::new` with `Opening`, `ENVELOPE` as `Section::receipt`, `kernel_timeout` in both, and the rules `fail`, `contaminate` and `disprove` in both. The write of a file whole or not at all: `write_file`, `make_directory` and the use of `sync_directory` in both, the Rust module's step 4 being `create_partial`. The custody marker: `quarantine` of `Episode` in the Python file, which the Rust module holds as `Marker::write` with `Marker::text`, `Progress` and `Moment`, and the removal of the marker in `episode` in the Python file, which the Rust module holds as `Marker::remove`. The marks: the names of `started`, `ended` and `abandoned`, the statements of `watch` and `restoration` that append `fault-start` and `fault-end` and write their ordinals, which the Rust module holds as `Marks::start` and `Marks::end`, the write of `abandon`, which it holds as `Marks::abandon`, and `event` in both. The deadline rules: `window` and `nap` in both, the head of `aws`, which the Rust module holds as `Deadlines::limit` with `call`, the reading of a `null` reply as none in `aws`, which the Rust module holds in `call`, and `positive_seconds` of the poll, which the Rust module holds as the poll's refusal in `Deadlines::new`. The controller's observer: `lane.Observer` under the role `fis` in the constructor of `Episode`, which the Rust module holds as `observer` with `ROLE`. The call and what it reads. The body of `aws` behind its limit, which the Rust module holds as `Aws::call` with `words`; `Aws::new` splits `--aws` once, where the Python file splits it in each call. The reply readers `paged`, `acknowledged`, `readable`, `observed`, `listed`, `faulting` and `partial` in both, `experiment` in both, and `TERMINAL` in both; the Rust module's `faulting` and `partial` return none where the Python file raises. `mapped_volume` with `MAPPINGS_BYTES` in both. The target check: `validate` of `Episode`, which the Rust module holds as `check_targets` with `Targets` and `Target`, and `least_latency_ms`, which the Rust module's caller holds, started by `least_latency` and set by `check_targets`. The template and the binding: `template` in the Python file, which the Rust module holds as `Template::document`; `bound` with `target`, which it holds as `Template::bound`; and `unbound` with `binding_checked`, which it holds as `Binding::unbound` and `Binding::checked`. The run to the start's acknowledgement. The constructor of `Episode` in the Python file, which the Rust module holds as `Episode::new` with `Invocation` and the `Manifest` that `check_manifest` admitted, the two links it rejects included; the statements of `run` from its first target check to the experiment's ID in the section, which the Rust module holds as `Episode::run` with `Stopped`, the frontier's `max` as its read of the observer log's highest ordinal and `uuid.uuid4().hex` as its read of 16 bytes of `/dev/urandom` with the version 4 bits set; `create` in the Python file, which the Rust module holds as `Episode::create`; `start`, which it holds as `Episode::start_experiment`; and `case_exited` in both. The real case: the `subprocess.Popen` of `run` with its log and the reservation, which the Rust module holds as `LaneStart::start` under the environment `LaneStart::new` takes, and the case's `poll`, `wait`, SIGTERM and SIGKILL, which it holds as the `Case` methods of `LaneCase`. The watch to the experiment's end. `watch` in both, the fault-start mark and the case's first timeout included; `restoration`, which the Rust module holds as `Episode::conclude`, the fault-end mark behind a confirmed restoration included; `stop`, `await_end` and `attribute_stop` in both; and `restored` with `poll_restored` in both, the Rust module holding the poll's mapping of each `VolumeId` under Python's dictionary equality by value, with each `nan` a key of its own. The episode's `binding_checked` is the `Binding` the Rust module's `Episode` holds, and the section's `unbound_targets` a key that binding alone writes. The template's end. `delete_template` of `Episode` in both; `discover_template`, `deleted`, `confirm_quiet` and `unlisted` in both, private to the Rust module, and `tagged_templates`, which it holds as the private `tagged_template`; `template_experiments` in both, whose experiments and reason the Rust module returns as `Experiments`, refusing a deadline that is NaN or positive infinity; and `late_start` in both, where the Rust module refuses an entry of a shape `listed` refuses before any change. |
| `crates/kestrike-tools/src/fis_controller/` | `scripts/hardware-lane.py` | The seconds of a call: `finite_seconds`, which the Rust module holds as the call's refusal in `Deadlines::new`. |
| `crates/kestrike-tools/src/fixtures/case.rs` | `quint/burst_check.py` | The text of `case.qnt` for a case of the burst model without mutations or extra text: `case::bounded` and `inputs`. |
| `crates/kestrike-tools/src/fixtures/case.rs` | `quint/escrow_check.py` | The text of `case.qnt` for a case of the escrow model without mutations or extra text: `case::escrow` and `inputs`. |
| `crates/kestrike-tools/src/fixtures/case.rs` | `quint/gate_check.py` | The text of `case.qnt` for a case of the gate model without mutations or extra text: `case::gate` and `inputs`. |
| `crates/kestrike-tools/src/fixtures/case.rs` | `quint/grace_check.py` | The text of `case.qnt` for a case of the grace model without mutations or extra text: `case::bounded` and `inputs`. |
| `crates/kestrike-tools/src/fixtures/case.rs` | `quint/lookup_check.py` | The text of `case.qnt` for a case of the lookup model without mutations or extra text: `case::bounded` and `inputs`. |
| `crates/kestrike-tools/src/fixtures/case.rs` | `quint/marklog_check.py` | The text of `case.qnt` for a case of the marklog model without mutations or extra text: `case::marklog` and `inputs`. |
| `crates/kestrike-tools/src/fixtures/case.rs` | `quint/reclaim_check.py` | The text of `case.qnt` for a case of the reclaim model without mutations or extra text: `case::bounded` and `inputs`. |
| `crates/kestrike-tools/src/fixtures/case.rs` | `quint/register_check.py` | The text of `case.qnt` for a case of the register model without mutations or extra text: `case::bounded` and `inputs`. |
| `crates/kestrike-tools/src/fixtures/case.rs` | `quint/settle_check.py` | The text of `case.qnt` for a case of the settle model without mutations or extra text: `case::settle` and `inputs`. |
| `crates/kestrike-tools/src/fixtures/case.rs` | `quint/watchdog_check.py` | The text of `case.qnt` for a case of the watchdog model without mutations or extra text: `case::bounded` and `inputs`. |
| `crates/kestrike-tools/src/gameday/` | `scripts/gameday-judge.py` | The rules that read a game-day package for GD-2, under the same names in both: `Refusal` and `need`; `read_file` and `stored`; `decode` and `parsed`; `exact` and `shown`; `finite`, `encodable`, `calendar`, `member_of` and `conform`; `VERSION`, `REQUEST`, `PACKAGE_SCHEMA` and `LAYOUT`; `fleet_bound`, `declared_bound` and `check_package` with `FLEET_BOUNDS`; `gd2_entry`; `roles_reach`; and the constants they read, `CATALOG`, `FILE_LIMIT` and `DIRECT_BLOCK` among them. |
| `crates/kestrike-tools/src/gameday/` | `scripts/gameday-judge.py` | The load of a game-day evidence directory, under the same names in both: `open_dir`, `entries` and `ordered`; `read_evidence`, `package_of`, `collected`, `layout_of`, `admit` and `load_evidence`; `check_seal`; `check_order`, `ends_observation` and `later`; and the constants they read, `LAYOUT_DIRS`, `COLLECTED` and `MARKS`. |
| `crates/kestrike-tools/src/gameday/constants.rs` | `scripts/readiness.py` | The mark of a prerequisite the readiness catalog leaves unmet, which blocks a run: `TBD` in both. |
| `crates/kestrike-tools/src/gameday/facts.rs` | `scripts/gameday-judge.py` | What the rules read from loaded evidence, under the same names in both: `inside` and `in_run`; `observed`; `history`; `placed`; `found_or_held`; `takeover_write`; `bounds` with `BUDGETS`; and `reach`; and the facts and the refusals of `judge` before it grades a rule, `reading` in the Rust module. |
| `crates/kestrike-tools/src/gameday/judge.rs` | `scripts/gameday-judge.py` | The judgment of one run to its record, under the same names in both: `RULES` with `rule_text`, `graded`, `verdict_of`, `judge`, `summary` and `encode`. The Rust module holds the members of a row of `RULES` as `Rule` with `Said`, `Unmet` and `Evaluator`, and the start of a collection's coverage, which `graded` in the Python file picks by the evaluator a row holds, as the `Span` of that `Evaluator`. |
| `crates/kestrike-tools/src/gameday/judge.rs` | `scripts/measurement-frame.py` | The digest of a value: `canonical`, which `package_digest` in the Rust module holds as the SHA-256 of `json::text_sorted`. |
| `crates/kestrike-tools/src/gameday/judge.rs` | `scripts/readiness.py` | The digest of a package's catalog entry and the read of the catalog and the profiles: `package_digest` in both, the entry without its `judge` member, and `parse`, which the Rust module holds as `parse_input` with `InputRefusal`. |
| `crates/kestrike-tools/src/gameday/judge.rs` | `scripts/recovery-packages.py` | The read of JSON bytes whose objects hold each key once: `parse`, which the Rust module holds as `parse_input`, with the sentences `<what> repeats an object key` and `<what> is not JSON: <reason>`. |
| `crates/kestrike-tools/src/gameday/version_rules.rs` | `scripts/gameday-judge.py` | The five GD-2 rules over a shard's versions and the hosts' activations, under the same names in both: `takeover`, `others_keep_owner`, `no_generation_change`, `one_owner_per_tenure` and `changes_hands_once`. |
| `crates/kestrike-tools/src/gameday/window.rs` | `scripts/gameday-judge.py` | The six GD-2 rules that read a window of the cut evidence, under the same names in both: `no_volume_created`, `in_drain` with `standby_again`, `origin_load`, `unhit` with `witness_first_hit`, `no_origin_before_hit` and `no_replacement_receipt`; the Rust module's `origin_rates` holds the comparison of `origin_load` over the values it reads. |
| `crates/kestrike-tools/src/genmc/case.rs` | `scripts/judge-genmc.py` | The judgment of one case run: `check_line`, `check_graph` and `judge_case`, with the patterns `ABORTS`, `ERROR_EVENT`, `GRAPH_EVENT`, `GRAPH_ERROR` and `TEXT_EVENT`, under the same names in both, and the order of the declared intrinsics, `sorted_values` in the Rust module and `sorted(declared["intrinsics"])` of `judge_case` in the Python file. The two versions of `check_line` agree on the recorded inputs of the shared table, `scripts/judge-genmc-fixtures/check-lines.json`, which the tests of both files read: a kernel text with the line of each message, the count of the candidates that carry it or the line it shares with another call, kernel texts whose first line decides, and kernel texts that give `check` another name or spell those words where none is given. Beyond the table the agreement is that of the scan both read, for a declared message that is a text and a declared package and kernel file that are relative UTF-8 paths without a `..` component under the checkout, within the lexer's limit that the row of `crates/kestrike-tools/src/orderings/sources.rs` states. The Rust module alone refuses a declared package that is absolute or holds a `..` component and a declared kernel file that is absolute, holds one or leaves the checkout through a link; the Python file attempts the read. A file name with a byte outside UTF-8 names no kernel file in the Rust module, and the Python file reads it. |
| `crates/kestrike-tools/src/genmc/correspondence.rs` | `scripts/judge-genmc.py` | A case's litmus tests against its expectation: `check_correspondence`. |
| `crates/kestrike-tools/src/genmc/evidence.rs` | `scripts/judge-genmc.py` | The lane's recorded build and command: `check_config` with `SHAPING_TABLES`, `SHAPING_BUILD_KEYS`, `SHAPING_ENV_PREFIXES` and `ADMITTED_TARGET`, and `check_command`, under the same names in both. The Rust `check_command` holds the rule for a run on the lane's host: it returns the roots the script's function returns, the graph's directory and the checkout the manifest lies in, and refuses an absolute declared package whose manifest lies outside the checkout with `Error::Value`, as the script's `relative_to` raises `ValueError`; both read the manifest and the resolved checkout root as text, so a manifest spelled through a link into the checkout lies outside it and one that leaves it by a `..` step behind the root's components lies under it. The rule for a run judged off the lane's host (`host` false) stands in the script alone until `scripts/verify-receipts.py` is ported. `Runner::genmc` of `crates/kestrike-tools/src/tools/weaken_orderings/runner.rs` holds the comparison of the roots that the script's `judge` makes, for the cases one call of `Runner::genmc` judges under one evidence directory: it refuses a case whose roots differ from those of the first case with roots with the sentence of `Outcome::moved` in `crates/kestrike-tools/src/orderings/verdicts.rs`, the script's refusal of `judge`, and keeps the verdicts of the cases with the first roots, where the script ends the whole judgment at that case. |
| `crates/kestrike-tools/src/genmc/refusal.rs` | `scripts/judge-genmc.py` | The drift refusal: `DRIFT` in both, `Refusal::drift` in the Rust module and `Drift` in the Python file. |
| `crates/kestrike-tools/src/genmc/refusal.rs` | `scripts/judge-rc11.py` | The judge's refusal and its completions, `Refusal`; the interrupted exits, `INTERRUPTED`; `read_json`; and `single`, under the same names in both. |
| `crates/kestrike-tools/src/genmc/sources.rs` | `scripts/judge-genmc.py` | The sources of a GenMC case build and the forms a transcription check compares: `INCLUDED`, `code`, `normalized`, `bodies`, `read_source` and `package_sources`, under the same names in both, and the text that stands for each lexeme kind, `lexeme_text` in the Rust module and `LEXEME_TEXT` in the Python file. `package_sources` lists the same files in both for a package whose files stand under the checkout; the Rust module alone takes the checkout root and refuses a file of the package that leaves it through a link, which the Python file reads. |
| `crates/kestrike-tools/src/genmc/transcription.rs` | `scripts/judge-genmc.py` | The transcription check: `ORDERING`, `STRENGTH`, `arguments`, `strengths`, `locate`, `transcription_drift` and `check_transcription`, under the same names in both, and the method rule of each binding kind, `kind_rule` in the Rust module and `KINDS` in the Python file; and the membership of a production file among the transcribed files, `contains` in the Rust module and `site["file"] not in declared["transcribed"]` of `transcription_drift` in the Python file. Where the Rust module comes to read the file of a strength or of a binding's side, it alone refuses a path, the package joined to a kernel file or a production file as declared, that is absolute, holds a `..` component or leaves the checkout through a link; the Python file attempts the read. The word class of `ORDERING`, `STRENGTH` and the constant pattern of `strengths` in the Rust module, and the digits of the patterns of `crates/kestrike-tools/src/genmc/case.rs` and `crates/kestrike-tools/src/orderings/verdicts.rs`, are read through the crate's one table of the decimal digits assigned after Unicode 13.0, which they leave out, so the agreement on them is with the Python file under an interpreter whose tables are Unicode 13.0's (Python 3.9); under a later interpreter the Python file's `\d`, `\w` and `int` read more digits. |
| `crates/kestrike-tools/src/hardware_host/` | `scripts/hardware-lane.py` | The records of one host. The observer log: `Observer` in both, with `events`, `append` without its `frontier` branch, and `ready`, which holds `role_events`; the log's name, the `O_NOFOLLOW` of every open, the lines `events` and `append` count and skip, the event's members and its line in `json.dumps(event, sort_keys=True)`; the lock's wait, `lock` in the Python file and `Observer::lock` in the Rust module, with `POLL`, the one reading before the first attempt, the one reading after each refusal and its sentence. The host reservation, `reserve_host` in both, whose descriptor the Python file returns and the Rust module holds as `Reservation` with `spawn_holding`. The custody markers: `held_custody`, `boot_id`, `BOOT_ID`, `stat_fields` and `group_members` in both; `BOOT_IDENTITY`, which the Rust module holds as `is_identity`; and `group_still_held` with `members_hold_memory`, which the Rust module holds as `still_held`: the nine states, their order, their texts and the two that remove a marker. A launch's identity: `git_revision` and `mappings_facts` in both, the latter with `MAPPED_FUNCTIONS`, `MAPPED_VOLUME` and `MAPPED_ADDRESS` of the Python file written in the Rust module's body. |
| `crates/kestrike-tools/src/hardware_lane/` | `scripts/hardware-lane.py` | The rules a controller applies to its inputs before it starts the lane, under the same names in both: the exit codes `HELD` and `INTERRUPTED`; `MANIFEST`, the path under the top level, which `manifest_path` joins; `CONTROLLER_SECONDS`, `STOP_SECONDS`, `OBSERVER_SECONDS` and `CUSTODY_DIR`; `EPISODE_NAME` with `episode_name`; `finite_seconds`; `platform_refusal`; `read_manifest` over `check_manifest` with `predecessors`, and the constants they read, `CHANNEL`, `PROFILE_KEYS`, `DISPOSITIONS`, `OPTIONAL_PROFILE_KEYS`, `CASE_KEYS`, `ROLE_KEYS`, `ENVIRONMENT_NAME`, `OBSERVED`, `ENVELOPE_FIELDS` and `UNREAD`. Under other names: the stop error `Stop` and its reason are `Error::Refused` and its sentence; the `argparse.ArgumentTypeError` of `episode_name` and of `finite_seconds` for a value that is not finite or is below 0 is `Error::Refused` with its sentence, and the `ValueError` of `float` for text that spells no number is `Error::NoNumber`; the default words of `platform_refusal`'s `named_by` are `PLATFORM_NAMED_BY`, which a Rust caller passes; the device pattern inside `check_manifest` is `DEVICE_IDENTITY`; the whole-match tests of `EPISODE_NAME.fullmatch` and `ENVIRONMENT_NAME.fullmatch` are `is_episode_name` and `is_environment_name`. The Rust module's `read_manifest` returns the platform rows alone. The Rust module's `finite_seconds` refuses a `_` between digits and a digit outside ASCII, which Python's `float` reads; its `read_manifest` reads UTF-8 alone, where `json.loads` also reads UTF-16 and UTF-32 and the UTF-8 bytes of a lone surrogate. |
| `crates/kestrike-tools/src/hardware_lane/` | `scripts/reproduce-test.py` | The lines of `/proc/cpuinfo` that identify a CPU family on each machine: `IDENTITY_LINES` in both. |
| `crates/kestrike-tools/src/hit_gate/campaign.rs` and `crates/kestrike-tools/src/hit_gate/generator.rs` | `scripts/hit-gate.py` | What fixes a campaign before any run, under the same names in both: `draw`, `campaign_seed`, `campaign_id` and `schedule`. The Rust module's `generator.rs` gives the order that `schedule` in the Python file takes from Python's `random`: `random.Random` seeded with the text `seed/workload/phase/share` and its `shuffle`, which the Rust module holds as `Generator::keyed` and `Generator::shuffle`. Under other names: the protocol's three counts that `schedule` reads are `Counts`, and each tuple of the order is a `Position`. The Rust module's `draw` returns none for weights that are empty or sum to 0, where the Python file raises `ZeroDivisionError`, and `campaign_seed` and `schedule` return none for a text with a lone surrogate, where the Python file raises `UnicodeEncodeError`. The Rust module's `schedule` takes the seed and the cell's share as texts, which its caller writes as their decimal digits where the Python file formats the integers itself; `draw` takes its seed, index and weights as `u64` values, and `Counts` holds `u32` counts. `draw` sums the weights exactly in both, past 2⁶⁴ − 1 included. The caller of the Rust module's `schedule` bounds the counts: it holds `null_blocks + blocks` patterns and returns `4 × (null_blocks + blocks) × repeats` positions, and an allocation failure aborts the process where the Python file raises `MemoryError`. |
| `crates/kestrike-tools/src/hit_gate/cell.rs` and `crates/kestrike-tools/src/hit_gate/statistics.rs` | `scripts/hit-gate.py` | A cell's statistics, its comparison of the candidate against main by blocks, its verdict, the combined verdict and the selection of the pacing share, under the same names in both: `microseconds`, `quantile`, `latency_us`, `lag_us`, `wait_us`, `routed`, `hit_latencies`, `ms`, `arm_stats`, `compare`, `judge_cell`, `worst` and `pacing`. Under other names: a sample and a run are the types `Sample` and `Run`, with the stratum `Stratum` and the arm `Arm`; the statements of `compare` are `comparisons`, `pooled`, `contrast` and `verdict`, which `compare` and `judge_cell` call; the body of `arm_stats` is `pool` with `by_size`, and the reads at the head of `judge_cell` are `inputs`, its generator limit `limited` and its ceilings `ceilings`. The Rust module's `ms` takes the exact decimal of a count of microseconds and returns none where the Python file raises `OverflowError`; `half_ms` writes a contrast or a band and `written_ms` a tolerance or a ceiling through `ms`. `quantile` takes the fraction of `QUANTILES` as its numerator and denominator. |
| `crates/kestrike-tools/src/hit_gate/constants.rs`, `crates/kestrike-tools/src/hit_gate/documents.rs`, `crates/kestrike-tools/src/hit_gate/number.rs`, `crates/kestrike-tools/src/hit_gate/parse.rs`, `crates/kestrike-tools/src/hit_gate/read.rs` and `crates/kestrike-tools/src/hit_gate/refusal.rs` | `scripts/hit-gate.py` | What every rule of the gate and of the scripts that load it reads first, under the same names in both: `read_file`, `read_open`, `parse`, `integer`, `positive`, `read_document` and `obligation_ids`, and the constants `MANIFEST`, `OBLIGATIONS`, `ENVELOPE`, `PHASES`, `NOMINAL`, `QUANTILES`, `GATED`, `QUALIFICATION_KEYS`, `PROTOCOL_COUNTS`, `PROTOCOL_KEYS`, `SAMPLES`, `DIGEST`, `STRATA`, `HEADER_KEYS`, `RUN_FIELDS`, `INTENDED`, `ATTEMPTED`, `ADMITTED`, `END`, `RECORD`, `STRATUM`, `SOURCE`, `U64`, `GAMMA`, `READ_LIMIT`, `MAX_REQUESTS`, `MAX_RUNS`, `MAX_CELL_SAMPLES`, `SERVE_MARGIN_S` and `OPT_LEVEL`. Under other names: the exception `Refusal` and the errors of `FAULTS` are `Refusal` with its kinds `Kind::Refused` and `Kind::Fault`; the path written as `{path!r}` in `read_file`'s refusals is the `Form` its caller passes, `Form::Text` for a string and `Form::Path` for a path object; `SAMPLES.fullmatch` and `DIGEST.fullmatch` are the method `fullmatch` of `SAMPLES` and `DIGEST`; the set `obligation_ids` returns is `ObligationIds`; `lane.check_manifest` and `lane.Stop` are `hardware_lane::check_manifest` and its `Error::Refused`. The Rust module's `MANIFEST` and `OBLIGATIONS` are paths under the top level, and `QUANTILES` holds each fraction as its numerator and denominator. The Rust module's `parse` reads UTF-8 alone, where `json.loads` also reads UTF-16 and UTF-32 in either byte order, with a byte order mark or detected by a NUL byte, and the UTF-8 bytes of a lone surrogate. |
| `crates/kestrike-tools/src/hook/guard.rs` | `chaos/tests/test_ordering.py` | The rule of a possible AWS account number, twelve ASCII digits with no ASCII letter or digit beside them, or three groups of four joined by `-` with no ASCII letter, digit or `-` beside them: the byte tests of `account_number` in the Rust module and the regular expression of the local `account_number` of the case `test_no_string_of_a_receipt_holds_what_the_hook_reads_as_an_account_number` in the Python file; and the walk over each key, string and integer a record decodes to, with a Boolean, a float and null skipped: `record_values` in the Rust module and `decoded_values` in the Python file. |
| `crates/kestrike-tools/src/host_stop/launch.rs` | `scripts/fis-controller.py` | The child of one AWS call under its limit, which `output` gives in the Rust module and `aws` gets from `subprocess.run` in the Python file: both output streams captured, the limit counted from the child's start, SIGKILL to the child at the limit, and the child reaped before the call returns. |
| `crates/kestrike-tools/src/host_stop/mark.rs` | `scripts/fis-controller.py` | The sync of a directory's entries: `sync_directory` in both. |
| `crates/kestrike-tools/src/json.rs` | `scripts/gameday-judge.py` | The strict JSON read, which refuses a repeated key, a constant that is no number, and a number with a fraction or an exponent whose value is not the shortest form of a finite double: `parse_strict` in the Rust module, and `DECODER` with `distinct_keys`, `no_constant` and `double` in the Python file. |
| `crates/kestrike-tools/src/measurement_frame/floors.rs` | `scripts/measurement-frame.py` | The floor kind of a quantile over a stratum's requests: `floor_kind` in both, with the expected exceedances compared with the two members of `FLOORS`, 10 for `quantile` and 1 for `edge`, and `beyond the sample` below. The Rust module's `floor_kind` takes the quantile as its numerator and denominator, as `QUANTILES` of `crates/kestrike-tools/src/hit_gate/constants.rs` holds it, compares the exceedances exactly in 128-bit integers, and takes a count up to 2⁶⁴ − 1, where the Python file takes an integer of any size; a count of 0 and a pair whose numerator is not below its denominator give `beyond the sample`, as the Python file gives it for a quantile of 1 or more. |
| `crates/kestrike-tools/src/measurement_frame/patterns.rs` | `scripts/measurement-frame.py` | The tests of a text, under the same names in both: `COMMIT`, `TICKET`, `SNAKE`, `DECLARATION`, `VARIANT` and `PATHED`. The method `fullmatch` of the first five is the Python file's whole match of a `str`, and gives false for a text that holds a lone surrogate; `search` of `PATHED` is its search of bytes, with `\b` and `\s` of ASCII. A word character is a code point of `WORD` of `crates/kestrike-tools/src/python.rs`, so a letter or a number other than a decimal digit that Unicode assigned after 13.0 and that the regex crate's Unicode 16.0 tables hold passes `DECLARATION` and `VARIANT` in a word position (the name of a declaration, a character of a variant behind its capital) in the Rust module and fails them under Python 3.9. The Python file's lookahead in `DECLARATION` is the Rust module's test that a name directly behind `pub ` or `pub(scope) `, with no keyword between, is none of `KEYWORD`; a name behind a keyword may be one, as in `fn def`. |
| `crates/kestrike-tools/src/measurement_frame/values.rs` | `scripts/measurement-frame.py` | The tests of a decoded value, under the same names in both: `text`, `digest`, `is_pin`, `is_ref`, `fraction` and `texts`, and the table `VALUES`, whose index in the Python file is `VALUES.get` in the Rust module, `None` for a key outside the table. The sentence that `need` raises in the Python file, `malformed measurement records: ` and the message: `malformed` in the Rust module, which tests no condition. |
| `crates/kestrike-tools/src/measurement_frame/vocabulary.rs` | `scripts/measurement-frame.py` | The constants of the records' rules, under the same names in both: `RECORDS_PATH`, `KINDS`, `ENVELOPE`, `EVIDENCE`, `CLASSES`, `COLD`, `PARENTS`, `SOURCES`, `HANDOFF`, `LABELS`, `UNITS`, `TIMING`, `H`, `F`, `RETAINED`, `TAIL`, `READERS`, `FAMILY`, `WARM`, `STAGES`, `CONTROLS`, `CONTRASTS`, `SETS`, `ORDERS`, `COLUMNS`, `PASS`, `REGRESSION`, `UNDECIDED`, `VERDICTS`, `VERDICT_NAMES`, `COMPARISON_KEYS`, `SIZING`, `DERIVED`, `WARM_ONLY`, `PROPERTIES`, `IDENTITY`, `ENVELOPE_KEYS`, `MEASURED`, `HEADER`, `FLOORS`, `NO_PATCH`, `GATE_PROVENANCE`, `FLOOR_EXAMPLE`, `RETIRED`, `R6`, `PROVISIONAL`, `RULES`, `PROSE`, `READINESS`, `FRAME_KEYS`, `ARRIVAL_KEYS`, `STATISTICS_KEYS`, `POLICY_KEYS`, `CAMPAIGN_KEYS`, `FIELD_KEYS`, `FIXED`, `KEYWORD`, `MAX_HOSTS` and `MAX_CELLS`. A set of the Python file is an array in ascending order of code points in the Rust module, and `KEYWORD`, a pattern's text there, is its ten words. The Python file's `ROOT` is the top level a Rust caller passes, and `RECORDS` that top joined with `RECORDS_PATH`. `FIXED` holds the three digests of the records' fixed content, `0bdfd5a1ada7ab53f14d93ac32dbc406edbae01c74f6f88d58da09047c900be8` of `frame`, `48308613b41895c3e24e44fa4503bf63665a2af325c8af31be224069f99a0d29` of `statistics` and `4065d325ccee8ec68dd39dd2531afb3d38bc74cda0edb41ae6419b3ce7287b71` of `policy`: a merge that repins the Python file's three digests owes the Rust module's three in the same change, and the library's case over the committed records, which the ticket of the records' loading adds, is red until they follow. |
| `crates/kestrike-tools/src/orderings/sites.rs` | `scripts/judge-genmc.py` | The innermost bracket open at an offset of a scanned text: `opener` in both. |
| `crates/kestrike-tools/src/orderings/sources.rs` | `scripts/judge-genmc.py` | The lexically recognized `check!` message candidates and the line of the `check` token, counted by line feeds: `check_sites`, `check_name`, `check_heads`, `renamed`, `joins_a_name`, `marked`, `CHECK`, `LEXER_SPACE` and `LAST_ARGUMENT`, under the same names in both. A candidate is a cooked `c"..."` literal whose innermost open bracket is the `(`, `[` or `{` of a `check`, `!` and bracket, with only white space, comments and at most one comma between it and the bracket that closes the call as it opened. `check_heads` gives the line of each `check`, `!` and opening bracket. `renamed` gives the line of the first `check`, `as` and name other than `_`, with white space or comments between the three. Four refusals of a message rest on them, `check_site` in the Rust module, which `check_line` of `crates/kestrike-tools/src/genmc/case.rs` and the catalog check's count of a failure's messages read, and the body of `check_line` in the Python file, in this order: a text that starts, behind U+FEFF or not, with `#!` and not with `#![`, a text that gives `check` another name with `as`, a count of candidates other than one, and a line that holds a second head. The scan reads one white space, the Rust lexer's, which `LEXER_SPACE` lists (U+0009 to U+000D, U+0020, U+0085, U+200E, U+200F, U+2028 and U+2029), and no table of letters or of white space: `joins_a_name` holds for an ASCII letter, digit or `_` and for every character outside ASCII that `LEXER_SPACE` does not list. `marked` gives the text the scan reads, with a comment as spaces and a string or char literal as quote marks. The scan does not show that a call is expanded or active under `cfg`: a `check!` among another macro's tokens and a literal that ends a condition are candidates, a raw C string is none, and a call behind a path split across lines is located at the line of `check`. The two files can still differ on a text where the lexer of the row for `scripts/judge-rc11.py` differs between the `regex` crate's Unicode tables and the interpreter's: a letter that one table alone holds, such as U+11F04, decides differently in the two where a raw identifier ends and whether an `r` behind it opens a raw string. |
| `crates/kestrike-tools/src/orderings/verdicts.rs` | `scripts/test-rust-lane.py` | The Cargo status line of a GenMC case build that compiled the kernel package, `^\s*(?:Checking\|Compiling) genmc-kernels v`: `GENMC_REBUILT` in the Rust module and `rebuilt` of `test_a_genmc_case_list_runs_only_its_cases_and_leaves_no_receipt` in the Python file. |
| `crates/kestrike-tools/src/production_text.rs` | `scripts/classify-atomics.py` | The test-only reading of a Rust source: `closing`, `item_end`, `readings`, `macro_spans`, `own_comma`, `analyzed`, `spliced` and `blanked`, with the patterns `RUN`, `ITEM` and `PROVEN`, and `MACRO`, which the Rust module holds as `MACRO_DEFINITION` and `MACRO_BANG`. |
| `crates/kestrike-tools/src/python.rs` | `scripts/hardware-lane.py` | The membership of a set of decoded scalars that the duplicate check of `check_manifest` builds, by value with two NaN one member: `same` over `equal` and the private `Number` in the Rust module, and the set of `check_manifest` in the Python file. |
| `crates/kestrike-tools/src/python.rs` | `scripts/hit-gate.py` | Python's `==` between decoded values and the membership of a set of decoded scalars, which the gate's rules apply to the manifest's and the catalog's values: `equal` and `same`, over the private `Number`; `same` is the membership of the set that `obligation_ids` returns in the Python file. |
| `crates/kestrike-tools/src/red_green/` | `scripts/reproduce-test.py` | The runner's output as a leg reads it, in `red_green/runner.rs`: the seven exit codes of `range(7)` under the same names, `RESULTS` and `reported`; the absent-test text `matched 0 listed` of `select` as `ABSENT`; the leg directory's name `RUN-ATTEMPT-LANE` of `Run.open` as `leg_directory`; and the `artifact: ` line of `Run.finish` as `ANNOUNCEMENT`. In `red_green/evidence.rs`: the suffix `.N` that `Run.open` adds to a taken directory name, read in `own` as a dot and one or more decimal digits; the file name `artifact.json` of `Run.save`; and the output names `attempt-N.stdout` and `attempt-N.stderr` of `attempt`, of which `evidence` reads attempt 1. |
| `crates/kestrike-tools/src/rust_text.rs` | `scripts/classify-atomics.py` | `blank` and `code`, which blank a Rust source's comments and literal contents; the Python file takes both from `scripts/judge-rc11.py`, as `blank` and `masked`. |
| `crates/kestrike-tools/src/rust_text.rs` | `scripts/judge-rc11.py` | The lexer of Rust source: `lexemes` in the Rust module, `rust_lexemes` with `RUST_LEXEME` in the Python file, and `BLOCK_EDGE` in both. The text of a source with its comments and literal contents blanked at the same offsets: `blank` in both, and `code` in the Rust module and `masked` in the Python file, which `scripts/classify-atomics.py` and `scripts/judge-genmc.py` call. |
| `crates/kestrike-tools/src/tools/burst_fixtures.rs` | `quint/burst_check.py` | The two checked runs: the first two rows of `RECIPES` and `RUNS`. |
| `crates/kestrike-tools/src/tools/escrow_fixtures.rs` | `quint/escrow_check.py` | The four checked runs, each with its volume: the first four rows of `RECIPES` and `RUNS`. |
| `crates/kestrike-tools/src/tools/gate_fixtures.rs` | `quint/gate_check.py` | The four checked runs: the first four rows of `RECIPES` and `RUNS`, with `SUBMIT` in both. The turns up to a submitted report are `REPORTED` in the Python file and the macro `reported!` in the Rust module, whose constant `REPORTED` holds the macro's turns and is read by no recipe. The second checked run writes those turns out after its first turn in the Rust module. |
| `crates/kestrike-tools/src/tools/grace_fixtures.rs` | `quint/grace_check.py` | The four checked runs: the first four rows of `RECIPES` and `RUNS`. |
| `crates/kestrike-tools/src/tools/lookup_fixtures.rs` | `quint/lookup_check.py` | The three checked runs: the first three rows of `RECIPES` and `RUNS`. |
| `crates/kestrike-tools/src/tools/marklog_fixtures.rs` | `quint/marklog_check.py` | The three checked runs: the first three rows of `RECIPES` and `RUNS`. |
| `crates/kestrike-tools/src/tools/reclaim_fixtures.rs` | `quint/reclaim_check.py` | The four checked runs: the first four rows of `RECIPES` and `RUNS`. |
| `crates/kestrike-tools/src/tools/register_fixtures.rs` | `quint/register_check.py` | The three checked runs: the first three rows of `RECIPES` and `RUNS`. |
| `crates/kestrike-tools/src/tools/settle_fixtures.rs` | `quint/settle_check.py` | The four checked runs that a replay trace records: the four rows of `RECIPES`, and the rows of `RUNS` other than `settle-run-rowless-settle`. |
| `crates/kestrike-tools/src/tools/watchdog_fixtures.rs` | `quint/watchdog_check.py` | The two checked runs: the first two rows of `RECIPES` and `RUNS`. |
| `crates/kestrike-tools/src/tools/weaken_orderings/execute.rs` | `scripts/rust-lane.sh` | The GenMC lane's deadlines: `GENMC_DEADLINE`, the sum of a case's `deadline 5m` for its `cargo check` and `deadline 15m` for its checker, and `GENMC_SETUP`, the lane's `deadline 40m` for the checker's provisioning plus 5 minutes; and `STOP_GRACE`, 45 seconds, which outlasts the 30 seconds `stop_group` of the lane gives a stopped session. |
| `crates/kestrike-tools/src/tools/weaken_orderings/run.rs` | `scripts/tool.sh` | The files the launcher builds the tool from, which a run's `HEAD` check holds against `HEAD`: `JUDGING` in the Rust module lists `crates/kestrike-tools`, the root `Cargo.toml`, `.cargo/config.toml`, `scripts/tool.sh` and `.github/workflows/agent-checks.yml`, whose `STABLE` pin the launcher reads. |
| `crates/kestrike-tools/src/tools/weaken_orderings/runner.rs` | `scripts/rust-lane.sh` | The paths the GenMC lane builds from a case's name: the directory `run-<case>` beside the kernel package, which the lane removes and makes, and the evidence files `genmc-<case>.*` and `check-<case>.txt`. `Runner::genmc` in the Rust module holds each name to `is_case_name` of `crates/kestrike-tools/src/genmc/names.rs` before it starts the lane; the lane script takes the name as given. `Runner::genmc` also compares the roots `check_command` returns for the cases of one lane call, the comparison of `judge` in `scripts/judge-genmc.py`. |

The checked runs of the ten `*_fixtures.rs` rows under `crates/kestrike-tools/src/tools/` are each compared with the
committed replay traces: `scripts/test-quint-check.py` compares each run of `RUNS` with its trace's recipe,
and passes over `settle-run-rowless-settle` of `quint/settle_check.py`, the one checked run that no trace records,
and `crates/kestrike-tools/tests/fixture_writers.rs` compares each trace a tool writes with the committed
one. Neither compares which recipes are the checked runs, so the count in a row and in the comment on
`RECIPES` is kept by hand.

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
