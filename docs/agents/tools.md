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
script's directory, a hyphen and the stem. A tool that replaces no script, as `no-python`, is named in
the stems' form, lower-case words joined by hyphens, for what it judges.
A Quint trace writer that replaces no script of its own is named `<model>_fixtures`, after the model it
runs; `detect_route_fixtures`, which runs `detect` or `route`, and `detect_witness_fixtures`, which runs
`detect`, keep their scripts' stems. A caller that ran
`python3 [-I] <path>/<stem>.py <arguments>`
runs `bash scripts/tool.sh <tool> <arguments>` and changes nothing else. The second form builds the binary
for that one call in `<directory>`, as [A fresh build](#a-fresh-build) states.
Two callers start the binary by its path in place of the launcher: the `workspace` lane names
`target/tools/<host>/debug/kestrike-tools . peak-rss run` as Cargo's runner, as
[The tool peak-rss](#the-tool-peak-rss) states, and the generated-traces tests for binder, capture, coverage, creation,
detect, detect-witness, displaced, join, keyops, loss, prefix, preserve, route, saturation, standbys, suffix and tenure start the
binary that `KESTRIKE_REPLAY_TOOLS` names as
`<binary> <top> <tool> <arguments>`, which in the `quint` lane is the lane's own
[fresh build](#a-fresh-build).

## The launcher

`scripts/tool.sh` runs in two shells. The caller's shell, the bash that runs the launcher, tests the host,
starts the build's shell and starts the binary that shell names. The build's shell finds the checkout's top
level from the launcher's file, with every link to the file or to a directory above it resolved, so the
launcher runs from any directory and leaves the caller's working directory as it is. Where that top level holds
no regular file `.github/workflows/agent-checks.yml`, the usual state of a copy of the launcher that stands
alone outside a checkout, a call that reaches the check of that file ends as the workflow path's row under
[Failures](#failures) states, with status 127, and a caller that starts such a copy carries that limit
wherever its own work tree stands, since the build's shell reads no top level from the caller's work tree. It
reads its standard
input from `/dev/null`, and the tool the launcher starts last reads the caller's standard input. It runs each rustup and Cargo call in the
top level. Before the first, it makes a relative `RUSTUP_HOME` or `CARGO_HOME` absolute against the caller's
physical directory, since rustup and Cargo read a relative value against their own working directory, and
finds `rustup` on the caller's `PATH` from the caller's directory: it takes each entry as written, as
`exec` does, so a `~` stays a literal name, reads an empty entry as the caller's directory, and picks the
first executable regular file named `rustup`, passing over a shell function of that name. An unexported
`PATH` reads as `/bin:/usr/bin`, the C library's default. An empty `CARGO_HOME` stays empty, and an empty
`RUSTUP_HOME` is unset for the launcher's own rustup and Cargo calls; rustup and Cargo read both forms as
unset, and Cargo's rustc cache stays on.

The caller's shell first tests five things of the host, and the call ends with status 126 where one fails:
its bash is release 4.4 or later, `/usr/bin/env` and `/bin/bash` are executable regular files, and
`/proc/self/cmdline` and `/proc/self/environ` are readable. The release test is a command of its own ahead
of the first command that holds `[[ -R ]]`, which bash parses from release 4.3 on, so bash 3.2, the bash
that macOS ships, ends with the test's line and status 126. The launcher therefore builds on Linux alone. On
a host without `/proc`, macOS among them, every call ends with status 126, no tool runs, and the hooks of
`.githooks`, which start their tools through the launcher, refuse a commit or a push there. The caller's
shell then starts the build's shell ahead of every other step: `/usr/bin/env -i`, which `exec -c` starts with
an empty environment, starts
`/bin/bash --noprofile --norc -- <the launcher's file> --build <descriptor>`, where `<descriptor>` is the
number, 10 or more, of a descriptor that bash allocates among those the caller left free and that holds a
copy of descriptor 2 of the caller's shell, or `-` where that shell holds no descriptor 2, with the directory
of a [fresh build](#a-fresh-build) as one more word, and an environment of these names alone, each where the
caller's shell exports it as a scalar, in this order: `PATH`, `HOME`, `CARGO_HOME`, `RUSTUP_HOME`,
`CARGO_BUILD_JOBS`, `TMPDIR`, `LANG`, `LC_ALL`, `LC_COLLATE`, `LC_CTYPE`, `LC_MESSAGES`, `LC_MONETARY`,
`LC_NUMERIC`, `LC_TIME` and `TERM`. Outside posix mode the start's subshell enters it by the assignment
`POSIXLY_CORRECT=1`, a literal that an integer attribute reads as itself and that the subshell passes over
where `POSIXLY_CORRECT` is a name reference or is set outside posix mode, and in posix mode the special
builtins `exec` and `unset` come
ahead of a function of their name. The subshell
writes each builtin with a backslash, which alias expansion passes by, so the start takes no word from a
function or an alias of the caller's, one named `builtin`, `exec`, `env` or `/usr/bin/env` included. The
subshell collects the names in its own loop and calls no function, and a name that is a name reference stays
out of the environment, read by `[[ -R ]]` alone, so a subscript of its target expands nowhere. The two
functions of the caller's shell, `refuse` and `launch`, are defined in the form `function <name> {`, whose
name no alias rewrites; where a caller's readonly function named `refuse` or `launch` keeps that definition from
holding, the call ends with status 126. The
build's shell reads no startup file and holds no function, alias, trap, shell option or variable attribute
of the caller's: `BASH_ENV`, `ENV`, `SHELLOPTS`, `BASHOPTS`, `POSIXLY_CORRECT`, `CDPATH`, each exported
function and every other name of the caller's environment, a proxy variable, `CC` and `CARGO_TERM_COLOR`
among them, stay out of its environment, so a Cargo home that needs a proxy variable to download a locked
package fails the build. The build's shell enters posix mode by the assignment `POSIXLY_CORRECT=1` ahead of
its first builtin and removes a function named `mapfile`, `printf` or `read`, so a function that a start's
environment exports under one of those names, or under the name of a special builtin such as `exec`, `exit`
or `unset`, stands in for none of those builtins in its steps. Ahead of the host tests it copies the descriptor that the word
behind `--build` names onto its standard error, by a redirection that bash releases before 4.4 also run, so
a refusal reaches the caller's standard error; a start whose word is no such number, a start by hand with no
word among them, keeps its own standard error. It closes that descriptor ahead of its proof. The build's
shell proves its start by the kernel's records of it: it reads `/proc/self/cmdline` and `/proc/self/environ`
field by field with `read -d ''`, each field ended by a NUL byte, and then reads one more byte, so it takes a
record as read only where that byte read meets the record's end: a record that does not open, a read that
fails, after a matching prefix of fields included, and a last field with no NUL byte are refused. It sets
`LC_ALL=C` for the two reads and then puts `LC_ALL` back as the start left it: under a UTF-8 locale bash 5.2
takes a NUL byte behind a UTF-8 lead byte into that byte's character, so a value or a word that ends in such
a byte, as a name in a one-byte encoding can, would join the field behind it. It compares
the fields with the words above and with the listed names it exports, in the list's order. A start with
another word, option, name or order of names is refused. The proof trusts the view of `/proc/self` that the
build's shell has: a file that stands in for a record there, as in a mount namespace the caller made, can
hold the expected bytes, and the proof reads such a file, a FIFO among them, with no bound of its own. Where the build's shell cannot be started or cannot prove its start, the call ends with status
126 and one line of [Failures](#failures), and starts no rustc, no Cargo and no binary, the one an earlier
call built included. A caller's startup file, function, alias, trap, disabled builtin or variable attribute
runs in the caller's shell alone; where it stops that shell's start of the build's shell, as a readonly
`POSIXLY_CORRECT`, `entry`, `fields` or `saved` does, or a name reference named `POSIXLY_CORRECT`, the call ends
with status 126 as well: each start runs once `SHELLOPTS` names `posix`. Code of the caller's
that rewrites the launcher's own commands in the caller's shell, a `DEBUG` trap that changes the start's
words, an alias on a reserved word or on `{`, which bash expands outside posix mode, or a function or a
program named `exec` beside a disabled `exec` builtin, does the launcher's work in a shell the caller
controls, and so does a start of the launcher's file with `--build` behind a startup file of the caller's,
which can replace the proof's `read`; the proof removes an exported function named `mapfile`, `printf` or
`read` ahead of its reads, so such a start meets the list's refusal. A caller's function named `exit`
beside a state that keeps posix mode off for the refusal, a readonly or name-reference
`POSIXLY_CORRECT`, can change the status the refusal ends
with; the caller's shell then goes on in the launcher's file, whose build steps run under `--build` alone, in
a build's shell that proved its start. The build's shell inherits the caller's open
descriptors and ignored signals, as every program the caller starts does, and closes the one copy of the
caller's standard error that it takes on the descriptor its word names. Under a caller's `execfail` a start
that fails still ends the call: the start's subshell then ends with no word, and the binary's start is
followed by `\exit`, which keeps bash's status for it. The caller's shell starts the binary in the same form, `\exec` under posix mode, so no function,
alias or exported function of the caller's named `exec` stands in for that start either. Where the
caller's shell stands outside posix mode with `POSIXLY_CORRECT` unset, it enters posix mode the same way and
takes the export attribute off the variable, so the binary sees the caller's environment; a set
`POSIXLY_CORRECT` stays as the caller left it. Where the caller exports `SHELLOPTS`,
which bash keeps readonly and current, the binary sees `posix` among its options. The launcher's cases in
`crates/kestrike-tools/tests/launcher.rs` start the first `bash` on `PATH` as the caller's shell, and no
lane runs them under bash 4.4: a change to the launcher runs
`cargo test -p kestrike-tools --test tools launcher::` with the directory of a bash 4.4 build first on
`PATH`, and with that release mounted at `/bin/bash` in a mount namespace for the build's shell, and states
the releases it ran. On every call the launcher:

1. Reads the stable toolchain that `.github/workflows/agent-checks.yml` pins as `STABLE`, and checks
   that `rustup toolchain list` names `<pin>-<host>` as the first word of a line. The launcher installs
   nothing. The workflow path must be a regular file once links are followed. A line ends at a line feed
   or a carriage return, so `\r\n` and a lone `\r` both end one. A line that holds, after spaces or tabs
   alone, `STABLE: "VALUE"` is a pin, where `VALUE` is one or more characters up to the first `"` on the
   line; text after that quote is allowed. Exactly one such line must stand in the file, and every byte
   of its `VALUE` must be ASCII graphic, 0x21 to 0x7E, the bytes the chaos digests take in a pin. The
   build's shell writes the `VALUE` to the standard input of `/usr/bin/grep`, which `/usr/bin/env -i LC_ALL=C`
   starts with `LC_ALL=C` as its whole environment, so the test reads bytes under every locale of the
   caller, a readonly `LC_ALL` and `nocasematch` among them, and rustup, Cargo and the tool get the
   caller's `LC_ALL`. Where either program cannot start, or grep fails, the launcher refuses the pin with
   the line of a workflow with no single pin, so a host with no executable `/usr/bin/env` or
   `/usr/bin/grep` refuses every call. A NUL byte reads as the byte 0x02, which the launcher refuses in a
   `VALUE`. A read error after
   the file opened is refused as a file that cannot be opened is: after `mapfile` returns, the launcher
   reads one more byte and takes only the end of the file as a complete read.
2. Runs the pinned toolchain's own `cargo`, which `rustup which --toolchain <pin> cargo` names by an
   absolute path, with `RUSTC` set to the `rustc` beside it, so neither a `cargo` earlier on `PATH` nor a
   `build.rustc` in a Cargo configuration file replaces the pin. It builds the `kestrike-tools` binary for
   the host (`--target <host>`, which also takes the place of a configured `build.target`) into
   `target/tools/<host>/debug`, with the top level as the build's working directory, `RUSTUP_TOOLCHAIN` set
   to the pinned toolchain's full name `<pin>-<host>`, as the list named it, and `RUSTUP_AUTO_INSTALL=0`.
   The build's environment holds the listed names alone, so `RUSTFLAGS`, `CARGO_ENCODED_RUSTFLAGS`,
   `RUSTDOCFLAGS`, `CARGO_ENCODED_RUSTDOCFLAGS`, every `CARGO_PROFILE_*`, every `CARGO_BUILD_*` but
   `CARGO_BUILD_JOBS`, every `CARGO_TARGET_*`, `RUSTDOC`, `RUSTC_WRAPPER`, `RUSTC_WORKSPACE_WRAPPER` and
   `KESTRIKE_MEASURE_INSTALL_RUN` of the caller stay out of it; a test build of `kestrike` reads the last
   at compile time for the warm load's install tick. It then sets `RUSTC_WRAPPER` and `RUSTC_WORKSPACE_WRAPPER`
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
   The lanes share the workspace build profile. The hosted `tracker-references` job sets a private
   `CARGO_HOME` and builds the scanner without optimization or debug information to shorten the check.
   Ahead of Cargo, the launcher starts the pinned
   `rustc -vV` itself in the build's environment, and a rustc that exits nonzero or cannot start fails the
   call as a failed build does: with Cargo's cache, a call that compiles nothing starts no rustc of
   Cargo's, so this check is the one rustc start of a warm call. A toolchain whose `rustc -vV` succeeds
   while a later probe of Cargo's would fail is refused at the next call that compiles. Cargo writes the
   cache through a link at its path, so the launcher refuses, just before Cargo runs, where
   `target/tools/.rustc_info.json` exists and is not a regular file. Cargo stores a probe that ran and
   failed in that file and replays it while rustc's file stands unchanged, so a failed call removes the
   file where it is a regular file, and the next call probes rustc again.
3. Replaces itself with the binary, which the build's shell names by its path, started as
   `kestrike-tools <top> <tool> <arguments>` in the caller's
   directory, with `<top>` the top level's canonical path. The binary gets the caller's environment as
   bash passes it on: bash, which runs the launcher, may set `PWD`, `OLDPWD`, `SHLVL` and `_`, and leaves
   every other variable as the caller set it, a relative `RUSTUP_HOME` and `CARGO_HOME` included, an
   exported `SHELLOPTS` aside, which names `posix` among its options. The launcher removes its two
   functions, `refuse` and `launch`, ahead of the start, so the binary gets no exported function of
   either name, the caller's own included.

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
one resolving command without the flag. The lock and the manifests are files of the chaos judges'
digests and of `frozen_paths`, as [What a port keeps](#what-a-port-keeps) states, so a change to one
changes both chaos digests and, after the freeze, takes the route that `chaos/approval-policy.md` states
for an edit under `frozen_paths`.

The build reads Cargo configuration from the checkout, from each directory above it and from `CARGO_HOME`,
as a script was read from the checkout, so a checkout that another user can write, or one below a
directory another user can write, is no safe place to start a tool from. The launcher adds no check of
its own for that; a tool's own ownership checks run after the build.

### A fresh build

With the two words `--fresh-build <directory>` ahead of the tool's name, the launcher builds the binary
for that one call and starts the binary that build left. `<directory>` is an absolute path of an existing
directory that holds no entry and is itself no link. The launcher refuses a path that holds `{` or `}`,
since Cargo reads a brace in its build directory as a path template. The launcher trusts that directory as the caller's
own and adds no ownership check. The directory is Cargo's build directory and its target directory for
the call (`CARGO_BUILD_BUILD_DIR` and `--target-dir`), so Cargo finds no fingerprint and no binary of an
earlier build and compiles the checkout's sources, with the same pinned toolchain and the same build
environment as every call. The call reads and writes no entry of `target/tools` and waits for no other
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
`crates/kestrike/src/bind/fixture.rs` starts that binary for each generated-traces test that
[The command](#the-command) lists, and starts `bash scripts/tool.sh` where the variable is unset. The receipt verifier's starts of `judge-genmc`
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
| 126 | The caller's bash is older than release 4.4, `/usr/bin/env` or `/bin/bash` is no executable regular file, or `/proc/self/cmdline` or `/proc/self/environ` cannot be read, as on macOS, which has no `/proc`. The launcher tests the five ahead of every other step, so the call starts no rustup, no rustc, no Cargo and no binary | `tool.sh: no build outside a clean shell: bash is older than bash 4.4`, `... /usr/bin/env is no executable file`, `... /bin/bash is no executable file`, `... /proc/self/cmdline is not readable` or `... /proc/self/environ is not readable`, for the first of the five that fails |
| 126 | The build's shell gives no proof of its start: `/usr/bin/env` or `/bin/bash` does not start, or the start's subshell ends with no word, as under a readonly `POSIXLY_CORRECT`, `entry` or `fields` or a name reference named `POSIXLY_CORRECT`, and under a readonly `saved`, a disabled `exec` builtin of the caller's or a caller that holds no free descriptor of 10 or more, for which bash adds lines of its own. The call starts no binary | `tool.sh: no build outside a clean shell: the build's shell gave no proof of its start` |
| 126 | A caller's readonly function named `refuse` or `launch` keeps the launcher's function of that name from being defined, and bash adds its own line for the definition; a caller's errexit ends the call at neither. For either, as for each refusal of the caller's shell and of the release test, the launcher enters posix mode first, where `POSIXLY_CORRECT` is neither readonly nor a name reference, and removes a caller's `printf` function that is not readonly, so a caller's `printf` or `exit` function changes neither that line nor the status; a caller's readonly `printf` function stays and runs in place of the builtin, as caller code that can change both. The call starts no rustup, no rustc, no Cargo and no binary | `tool.sh: no build outside a clean shell: the caller's shell holds a readonly function named refuse` or `... named launch` |
| 126 | The build's shell cannot prove its start: a record cannot be opened there or a read of it fails before the record's end, or a record differs from the launcher's start in a field, in the count of fields or in a last field that no NUL byte ends, as where the caller starts the launcher's file with `--build` or a start holds another option or name. The shell starts no rustup, no rustc and no Cargo, and the call starts no binary | `tool.sh: no build outside a clean shell: /proc/self/cmdline is not readable`, `... /proc/self/environ is not readable`, `... /proc/self/cmdline is not the launcher's start of the build's shell` or `... /proc/self/environ is not the launcher's list of names`; a start with `--build` also prints `no-clean-shell` on standard output |
| 127 | The first word is `--build`, the word that starts the build's shell, and the words behind it are not the number of an open descriptor of 10 or more or `-`, with at most one more word | `tool.sh: --build is the launcher's own word`. At this row and at every other row of status 127, which the build's shell ends, a start with `--build` also prints `failed` on standard output, where a build prints the binary's path; the caller's shell reads the word and exits 127 |
| 127 | The top level cannot be found | `tool.sh: cannot find the top level` |
| 127 | The top level's physical path holds a line feed, which the one line that names the binary to the caller's shell cannot carry; the build's shell refuses it ahead of rustup, rustc and Cargo, for a fresh build as well | `tool.sh: the top level's path holds a line feed` |
| 127 | `--fresh-build` is the last word, or the word after it is empty or a relative path | `tool.sh: --fresh-build names no absolute path` |
| 127 | The path after `--fresh-build` is absent, is no directory or is a link | `tool.sh: <path> is not a directory` |
| 127 | The path after `--fresh-build` holds `{` or `}`, which Cargo reads in its build directory as a path template | `tool.sh: <path> holds a brace, which Cargo reads as a template` |
| 127 | The directory after `--fresh-build` holds an entry, a name that starts with a dot included, or the launcher cannot list it: it lacks read permission, or a glob setting of the listing cannot be made | `tool.sh: <path> is not an empty directory` |
| 127 | The workflow path is absent, a directory, a FIFO, a device or another file that is not a regular file once links are followed | `tool.sh: <path> is not a regular file` |
| 127 | The workflow is a regular file that cannot be opened, or a read of it fails | `tool.sh: cannot read <path>` |
| 127 | The workflow holds no pin line, two or more, or a pin whose value holds a byte outside the ASCII graphic bytes, 0x21 to 0x7E; or the byte test of the pin cannot start `/usr/bin/env` or `/usr/bin/grep`, or grep fails | `tool.sh: <path> pins no single STABLE toolchain` |
| 127 | No executable regular file named `rustup` stands on `PATH` | `tool.sh: no rustup on PATH` |
| 127 | `rustup show` names no single `Default host` | `tool.sh: rustup names no single host` |
| 127 | `rustup toolchain list` fails | `tool.sh: rustup lists no toolchains` |
| 127 | The list names no `<pin>-<host>`, `rustup which` fails or names no absolute path, or no executable `rustc` stands beside that `cargo` | `tool.sh: the pinned toolchain <pin>-<host> is not installed; install it with: rustup toolchain install <pin>`, `... has no cargo` or `... has no rustc` |
| 127 | `target/tools/.rustc_info.json` exists and is not a regular file: a link, a dangling link, a FIFO or a directory | `tool.sh: <path> is not a regular file` |
| 127 | The pinned `rustc -vV` exits nonzero or cannot start, or the build fails, a `Cargo.lock` that is missing or does not satisfy the manifests included, and a download that fails for a locked package the Cargo home lacks. A toolchain whose `rustc -vV` succeeds while a later probe of Cargo's fails is refused at the next call that compiles | rustc's or Cargo's output, then `tool.sh: the build of kestrike-tools failed`; the launcher removes a regular `target/tools/.rustc_info.json`, and the next call probes rustc and builds again |
| 127 | An entry of `src/tools/` or `tests/` is outside the rules of [Adding a tool](#adding-a-tool), an entry of a judge's directory or a list of the build script stops it as [What a port keeps](#what-a-port-keeps) states, a tool root lacks `NAME` or `run`, or two tools share a name | the build script's `kestrike-tools build script: <path>: <reason>` line or rustc's error, then the line above |
| 2 | The tool name is missing or names no tool | the binary's `kestrike-tools:` line on standard error |

Every other exit code is the tool's own. A tool returns 127 of its own on no path, and `lane-supervise`
returns 126 for a command it cannot start, as [The tool lane-supervise](#the-tool-lane-supervise) states. A
126 or a 127 of a child can
reach the caller through a tool that passes its child's status on, `peak-rss run` (as
[The tool peak-rss](#the-tool-peak-rss) states) and `bounded-start` among them, and the exit code alone does
not tell that status from the launcher's. The launcher exits 126 where it refuses to build and 127 on its
other failures, even when standard error is closed or full.

### The top a tool reads

Nine tools ask Git from the caller's working directory: `tracker-references`, `no-python`,
`scan-research-artifacts`, `scan-weakened-tests`, `scan-document-figures`, `activation-records`,
`mutants-diff`, `red-green` and `plant-runner`, in its run and in `judge`. Each reads the repository
Git finds from that directory. `<top>`, the checkout's top that the launcher names, bounds that search: from a working
directory at or below `<top>`, every Git child of the tool that reads the source repository starts
with the directory above `<top>` first in `GIT_CEILING_DIRECTORIES`, ahead of the caller's entries,
so Git finds a repository at `<top>` or below it, or none. `Launch` of
`crates/kestrike-tools/src/tools/record_places/top.rs` makes that environment. `ceiling` of
`crates/kestrike-tools/src/kani/top.rs` gives the value, as it does for the Quint lane's readers
and for `record-places`; the tool's module declares that file by its path on a system where the
library builds no `kani`.

The form this closes is a copy of the tree that holds no `.git` entry and stands below another
repository's top: an archive unpacked inside a checkout, a copy of named paths, a vendored tree.
With no bound, each tool there judged the other repository's commits and index, `mutants-diff`
wrote its report and its lock under that repository's `target/mutants/`, and `plant-runner` read
that repository's plant store. Such a start ends with exit 2 and one line on standard error, ahead
of the tool's other reads of a repository and of its writes. The line holds, behind the tool's own
lead, `<top> is not the top level of its repository, <top level>`. The tool makes one read for that
line, `git rev-parse --show-toplevel` in the caller's environment, and only where no directory from
the working directory up to `<top>` holds a `.git` entry and `GIT_DIR` is unset. Each tool starts
it through its own reader, so `no-python` and `tracker-references` stop it after 120 seconds with
no sign. Where the bound stands and that read prints no top level outside `<top>`, the tool goes on
under the bound. A start with a `.git` entry on that way starts no further Git child.

`mutants-diff`, `red-green` and `plant-runner` write below the top level Git names, so they also
refuse, with the same line, a top level that Git prints outside `<top>`, as under a `core.worktree`
that names another tree.

These starts read as before: a start from a directory outside `<top>`, which names another checkout
by its directory and takes no bound; a start in a repository of its own below `<top>`; a linked
worktree, whose `.git` entry is a file; a `<top>` named through a symbolic link; and, for the five
tools that read commits and the index alone, a `GIT_DIR`, a `GIT_WORK_TREE` or a `core.worktree`.

Limits. A `<top>` below a directory whose path holds a colon takes no bound, since the variable
separates its entries by colons. There the tool refuses each start with no `.git` entry on its way
and `GIT_DIR` unset, also where the repository above names `<top>` as its work tree and where the
read gives no answer, as in a bare repository, and a `.git` entry that Git does not take as a
repository lets the search go above `<top>`. The bound ends Git's search upward
and says nothing of the repository found: a start in a repository of its own below `<top>` reads
that repository.

Two further tools ask Git from the working directory and take no bound. `reproduce-test` takes the
working directory as its tree and records the revision and the status Git names there.
`lane-summary` names that revision in a report's heading.

## Adding a tool

Add each new script, helper or check as a Rust tool of `crates/kestrike-tools` run through `scripts/tool.sh` or as a test of its crate; [What gets committed](../../AGENTS.md#what-gets-committed) gives the rule for Python and names its exception, the driver and the check of a performance contract, and [the no-Python rule](#the-no-python-rule) says what every tree is held to and where.

A port adds files. The package's `build.rs` lists `crates/kestrike-tools/src/tools/` and
`crates/kestrike-tools/tests/` whenever Cargo runs it and declares a module for each tool and case entry,
and each unit test file is declared by its owner, so no tool, case or
unit test file has a registration line. A port still adds one sorted `pub mod` line to
`crates/kestrike-tools/src/lib.rs` for a new library module and a line under `[dependencies]` of
`crates/kestrike-tools/Cargo.toml` for a dependency it needs. Both files, the workspace's `Cargo.toml`
and `Cargo.lock` are hashed by the two chaos judges and listed under `frozen_paths`, so such an edit
changes both chaos digests and, after the freeze, takes the route of an edit under `frozen_paths`:
[What a port keeps](#what-a-port-keeps) states the set and what a change to it does. A port that brings rules from a file that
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
   `crates/kestrike-tools/tests/scratch_support.rs` and makes a directory of its own there through
   the checked helper, `crate::paths::tests::Scratch::within(scratch_root(), label)`, where the
   helper takes the parent; a case that
   needs the temporary directory takes `Scratch::new(label)`. The helper's text is
   `crates/kestrike-tools/tests/paths/scratch.rs`: the library's unit tests include it from
   `src/paths_tests.rs` and the case directory `tests/paths/` declares it, so both test builds name
   it `crate::paths::tests::Scratch`. It refuses a parent whose lineage holds a directory owned by
   an account other than the three it trusts (this user's real id, 0 and the id that its `root_id`
   returns), or one that group or others can write without the sticky bit. It also refuses a
   parent whose resolved path holds `:` or is no UTF-8 text, and a label that holds `/`; for a root
   whose resolved path is no UTF-8 text, `Tree::under` of `crates/kestrike-tools/tests/review_workflow/mod.rs` checks
   the root and takes `fresh`, the exception that the entry of 2026-12-19 under "Tests" in
   `docs/DECISIONS.md` states. It reads the owner and the mode
   bits of each directory as the process sees them.
   The helper's value tries to remove its directory when it drops, so a case keeps the value for
   as long as the directory is used; a type that removes the directory itself takes the path
   through `released()` at the making, and a copy of the value's `.0` hands nothing over.
   The helper's removal, on the value's drop and through `removed`, does not stop at a mount point
   that the process sees below the directory: a case that mounts there unmounts ahead of the
   removal, on an unwinding too, and gives the path up with `disowned` where the unmount fails.
   A case of
   `crates/kestrike-tools/tests/scratch_support.rs` fails where another file names
   `CARGO_TARGET_TMPDIR` in a string. The first call of
   `scratch_root` in a process judges the root's lineage, and every call panics where the judgment
   refused it, so each case under that root stands under a judged lineage. A new fixture that
   starts a child under a root of its own, or that makes its first directory under the resolved
   root, passes the root to `judged` of the same file ahead of that directory and works under the
   path that call returns.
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
   `tools`, so an intake record that names such a test waits for that reader's own change. A `workspace`
   record of the obligation catalog cites a case, or a unit test of the library, once a `required` list of its
   target in the package's inventory entry names the test: [the test selector](#the-test-selector) states the
   rule.
   For a slow table of independent child processes, use `each_row` in
   `crates/kestrike-tools/tests/row_support.rs`. Give each row its own scratch directory
   and set the environment and working directory on the child. The helper limits each
   table to eight workers and the available processor count. It returns results in table
   order. Keep rows that depend on earlier results in sequence.

On Linux with glibc, each process of `tools`, a case that is started again included, arranges two
things before `main` (`crates/kestrike-tools/tests/tools.rs`). They hold for every case of the
executable:

- `mallopt` fixes the trim threshold at 128 KiB, glibc's built-in default, in the place of a value
  the environment gave. The call ends glibc's raising of the mmap and trim thresholds at the free of
  a large mapped block. Not every later free tries a trim, and a trim can return nothing: the module
  text of `crates/kestrike-tools/src/restart/watcher.rs`, which fixes the same threshold for the
  library's test executable, says which frees try one.
- A `pthread_atfork` prepare handler calls `malloc_trim` ahead of one in 64 of the forks the process
  makes through the C library's `fork`. A start through `posix_spawn` runs no fork handler.

The cases run as threads of one process and glibc keeps what a thread frees in that thread's arena.
A fork copies the page tables of the process's resident memory, so a start behind a `pre_exec` hook
costs time in proportion to what the process holds resident. The case
`a_freed_block_leaves_the_mmap_threshold_and_a_fork_returns_freed_chunks` checks both settings in a
process of its own, since its readings count the whole process's allocator and resident memory.
On Linux the stand-in writer of `crates/kestrike-tools/tests/stand_in/` carries no hook: its
working directory is the staging directory's descriptor under `/proc/self/fd`, which needs procfs
at `/proc`. The standard library then starts the writer through `posix_spawn` where the C library
gives that call a working directory, as a dynamically linked glibc from 2.29 does, and forks
elsewhere; on both paths the writer enters the directory the stage holds open. On every other
target the writer starts through a `pre_exec` hook that calls `fchdir` on the directory's descriptor,
and the standard library forks for it.

A unit test file runs in the library's test executable, a second executable beside `tools`. On Linux
outside Miri, each process of that executable, a role that a case starts again included, arranges
three things before `main` (`crates/kestrike-tools/src/restart/watcher.rs`). They hold for every case
of the executable, whether or not the case uses `Start`:

- The descriptors above 2 that the process was started with close on `exec`, once
  `CLOSE_RANGE_CLOEXEC` (Linux 5.11) has marked them. A descriptor a case opens later keeps the flag
  its opener gives it, so a case that hands a descriptor to a program clears the flag in the child, in
  a `pre_exec` hook.
- A child that the process forks through the C library's `fork` requests SIGKILL at the exit of the
  thread that forked it and, where a watcher process answered at the start of the test process,
  starts its program once that watcher holds a process descriptor of it. The standard library forks
  for a `Command` that carries a `pre_exec` hook, that sets a
  user or group id, or that names its program with no slash and changes `PATH`, which
  `env("PATH", ..)` and `env_clear()` both do. Where a user or group id setting changes the
  child's effective id, the kernel clears the child's request for SIGKILL at that change, which
  follows the fork handler. The kernel also clears the request where the child's `exec` starts a
  set-user-ID program, a set-group-ID program or a program with file capabilities. The kernel
  permits the watcher's SIGKILL where the watcher's real or effective user id equals the child's
  real or saved set-user-ID, or where the watcher holds `CAP_KILL` in the child's user namespace.
  A case
  that starts such a child from a helper thread keeps that thread alive for as long as the child must
  run. A child whose request for SIGKILL the kernel refuses, or whose handoff to the watcher fails,
  attempts at most one write of a line on descriptor 2 and ends by SIGKILL
  before its program starts, or by
  an exit with status 127 where the kernel refuses the child that signal.
- Once the process has ended, the watcher sends SIGKILL to each such child and, on Linux 6.9 or
  later, to the process group the child leads. Where no watcher answered at the start of the
  process, `arranged` records it and a child hands nothing over. Its request for SIGKILL at the
  exit of its forking thread is then the only cleanup, and a child whose request the kernel
  cleared is not ended.

Ahead of a start through `Start::of` (`crates/kestrike-tools/src/restart/mod.rs`), the process the
handlers were registered in also asks the allocator to return free memory to the system
(`malloc_trim`), once it has entered `fork` through the C library, at most one claim in two seconds
and on glibc alone (`trim_ahead_of_a_start` of `crates/kestrike-tools/src/restart/watcher.rs`): a
`fork` costs what the process holds resident, and under the whole line most of that is memory the
cases have freed. The trim runs in normal context. The executable `tools` trims in its fork handler,
ahead of one in 64 of its forks; the library's executable trims in `Start::of`, since its fork
handlers call async-signal-safe functions alone and `malloc_trim` takes the allocator's locks. The
fork handler that runs in the parent stores the process's id and does nothing else, and the case
`the_prepare_handler_stores_the_forker_alone_and_a_trim_is_claimed_once_when_due` of
`crates/kestrike-tools/src/restart/watcher_tests.rs` holds it to that. A case that reads its own
process's resident size, its mapped size or the allocator's free bytes reads it in a process it starts
again, which trims nothing until two seconds have passed since its first `Start::of` behind a `fork`
of its own through the C library.

A child that the standard library starts through `posix_spawn`, a
process that left its starter's group and a child of a process that forked and ran on without `exec`
are outside the arrangement. The stand-in writer of `crates/kestrike-tools/tests/stand_in/`, which
this executable builds too, is such a child on Linux where the standard library starts it through
`posix_spawn`; the writer's own limit of 10 seconds, behind which its starter stops and reaps it,
is then its one bound. So is a start inside `crate::restart::exempt`: use it for a child that
must outlive the process that starts it, and for a child whose own parent-death setting the case
observes. The cases of `restart::watcher::tests` that end a role and require its stand-ins' end need
Linux 6.9. Three cases of the failure line need Linux 6.4, where a pipe takes a write with
`RWF_NOWAIT`: `a_failed_start_whose_pipe_on_descriptor_2_fills_ahead_of_its_line_ends_by_sigkill`,
`a_failed_start_whose_descriptor_2_has_no_reader_ends_by_sigkill`, for its row of a pipe with a
reader, and `the_line_is_written_whole_where_descriptor_2_takes_it_at_once_and_left_out_elsewhere`,
for its rows of a pipe. The row of a socket with a peer in the second and the rows of a socket with
room and of a full socket in the third need Linux 6.5, where a socket takes one. The third's row of a named FIFO requires
a kernel that answers
`RWF_NOWAIT` on a named FIFO with `EOPNOTSUPP`, as Linux 6.12 does. A character device on
descriptor 2 other than the null device, a terminal included, takes no failure line, and no more
does a descriptor of a type other than a regular file, a pipe, a FIFO or a socket. A pipe, a FIFO or
a socket takes the line through one `RWF_NOWAIT` write, and takes none where the kernel answers that
write with `EOPNOTSUPP`: on a pipe before Linux 6.4, on a socket before Linux 6.5 and on a named
FIFO on Linux 6.12. The child writes the line only with SIGPIPE and SIGXFSZ blocked, so a child
whose block the kernel refuses writes none.

A case that starts a child puts a stand-in in the place of each program the tool starts, so the crate's
test run needs no Quint and no cargo mutants. One case of `crates/kestrike-tools/src/verify_receipts/lane_tests.rs`
starts the host's `rustc` where `PATH` holds one, and prints one line and returns where it holds none. The stand-in is most often a script the case writes in a
scratch directory, which the child finds because that directory is its whole PATH or stands ahead of the
host's PATH, or because the case names the stand-in to the tool by its whole path.
A case that starts a program it wrote writes it through `stand_in` (`crates/kestrike-tools/tests/stand_in/mod.rs`), since a file the test process wrote can be busy at its start.
The guest binder cases use the tracked `crates/kestrike-tools/tests/guest_binder/qemu` stand-in, which trusts the case's state directory and starts `/bin/bash`, `/usr/bin/stat`, `/usr/bin/head`, `/usr/bin/tr`, `/usr/bin/iconv` and `/usr/bin/sleep` by their whole paths. The run needs `git`, which a case starts from the host's `PATH` on a scratch tree the
case makes; some cases also ask `git` about the checkout itself and write no tracked file there, as
`crates/kestrike-tools/src/hook_tests.rs`, `crates/kestrike-tools/src/rust_tokens_tests.rs` and
`crates/kestrike-tools/tests/mutants_diff/functions.rs` list its tracked files.
In the `tools` executable, a fixture's own Git that commits, merges or fetches in a scratch tree
starts through `unmaintained` of `crates/kestrike-tools/tests/git_support.rs`, which turns Git's
automatic maintenance off for that command. With maintenance on, such a command can start a
detached maintenance process; a test executable that a fixture has made a child subreaper adopts
it, and no case waits for it. These starts stay as they are: the fixtures of `pre_push_checks`,
which turn maintenance off in the repository's own configuration and read that setting back; a
commit that runs the hook under test, as in `agent_hooks.rs`; the Git that a tool, a workflow step
or a stand-in script under test starts itself; and a file that the library's test executable
also builds, which cannot name the helper and spells the option itself, as
`crates/kestrike-tools/tests/verify_receipts_replay/runner.rs` does.
No tool of the crate sends Python text to an interpreter, and none starts one: the tool
`measurement-frame` and the three tools that run its check take declarations from Rust sources
alone. The anchor
resolution of `measurement-frame` refuses an anchor whose symbol is a declaration or an enum
variant and whose path ends in `.py` with
`source <path> is a Python file, and this check reads Rust sources alone`, whatever the file holds.
That sentence is the resolution's alone. A check that stands ahead of the resolver refuses such a
path in its own words: a structural input of the sizing worksheet named `missing.py` gets the
refusal of a path that does not resolve, and a runbook's action on a `.py` file above the input
bound gets the size's refusal. No interpreter starts in either.
One case of `crates/kestrike-tools/src/measurement_frame/sources_tests.rs` puts a stand-in named
`python3` ahead of the `PATH` it gives the tool and holds by the stand-in's log that the tool does not
start it. Of the cases of the test files that follow, none
needs the host's Python, the three ignored cases named next among them; and a case that starts the
interpreter is added to no file.
The three process cases of `crates/kestrike-tools/tests/fis_controller/judged.rs`, which are
ignored by default, run the registry check of the controller's judgment in the controller's process
over the checkout's own registry files. They put a stand-in named `python3`, which logs its start and
ends with status 1, ahead of the episode's `PATH`, and hold by its log that no step of the episode
called that stand-in through the given `PATH`.
The tool `suite-with-selection` judges its run with the selector library in its own process, and the
cases of `crates/kestrike-tools/tests/suite_with_selection/` read the declared inventory from the tools
binary's `select-tests inventory`; they start no interpreter. The cases' stand-in
`cargo` is a script that `/bin/bash` runs. It reads `/proc/$$/stat` and the links of `/proc/$$/fd`, and
starts `readlink`, `cat`, `ls`, `grep`, `sort`, `sleep`, `mkdir` and `chmod` of the host's `PATH`. In the
cases that send the tool a stop signal it reads `EPOCHREALTIME`, which `bash` holds from version 5, to
end half a second behind the signal; under an older `bash` that stand-in suite does not end, and those
cases fail at their limit of 120 seconds.
The cases of `crates/kestrike-tools/tests/rust_lane/` and of the entries `rust_lane_*` beside it run
`scripts/rust-lane.sh` over stand-ins. The lane script starts no interpreter. It
reads its declarations and a build's messages through the tools `json-field` and `lane-read`, credits a
fuzz run through `fuzz-credit`, writes a scan's and a lane's summary through `lane-summary`, runs
the quarantine lane through `lane-quarantine` ([The lane's reads](#the-lanes-reads)) and runs each command of a `deadline` through `lane-supervise` ([The tool lane-supervise](#the-tool-lane-supervise)): a case whose lane runs in the checkout starts them through the
launcher, the cases of `rust_lane_hosts.rs`, `rust_lane_native.rs` and `rust_lane_checker_tools.rs` that
run a copy of the script in a root of their own link the checkout's launcher into that root, and the stand-in
`bash` of `rust_lane_quint.rs` starts the tools' binary that `crates/kestrike-tools/tests/rust_lane/tool.rs`
built through the launcher; each of them fails on a host without the pinned toolchain. The hardware gate's admission rows
are rows of `crates/kestrike-tools/src/tools/hardware_gate/recorded.json`, which the tool's own case replays,
and the case of `crates/kestrike-tools/tests/rust_lane_workflows/event_policy.rs` holds the workflow's line to
the tool's word. The aggregate's case of that file takes the jobs the gate expects to
succeed and the keys of `lane_domains` from the library of the tool `verify-receipts` for each
event, and compares them with the lanes and profiles the workflow's text selects. The GenMC cases of
`crates/kestrike-tools/tests/rust_lane_checkers/genmc.rs` start the tool `judge-genmc` through
`scripts/tool.sh`, which builds it under the checkout's `target/tools`. The workflow's
`Obligation receipt and credit` step starts `verify-receipts` through that launcher. The ASan, QEMU,
workspace and qualified fixtures require the step's literal `bash scripts/tool.sh ` prefix and run
its arguments against the lane's evidence with the `kestrike-tools` binary Cargo built for the
integration tests. The cases of `crates/kestrike-tools/tests/rust_lane/quarantine.rs` start the
quarantine lane's tool `lane-quarantine` through the case's launcher, which starts the tools `select-tests` and
`reproduce-test` through that launcher in turn; they start no interpreter.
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
Two more cases of that file start that `cargo` on the pinned stable for `cargo tree`, under the same
skip: `the_pinned_cargo_s_listings_fail_a_selection_whose_excluded_member_alone_enables_a_feature`
lists two fixture workspaces the case writes, and
`each_build_step_that_excludes_members_selects_packages_with_the_workspace_s_features` lists this
checkout with `--locked`. Those two and
`a_selection_that_gives_a_package_other_features_fails_the_lane_with_the_package` start the tool
`lane-read` through the launcher for the comparison, the fixture workspaces through a link to the
checkout's launcher, and each prints a `skipped:` line and passes where the launcher finds no `rustup`
or no pinned toolchain.
The lane script's Rust cases in `crates/kestrike-tools/tests/rust_lane_summary.rs` and
`crates/kestrike-tools/tests/rust_lane_tsan.rs` that take the declared
inventory read it through the `select-tests inventory` helper of the `suite_with_selection` cases.
The cases of `crates/kestrike-tools/tests/verify_genmc/` start the tool `verify-receipts` over
evidence they build.
The cases of the red-green tool (`children.rs`, `defects.rs`, `directories.rs`, `git_steps.rs`,
`lock.rs`, `proven.rs`, `reds.rs`, `rejected.rs`, `signals.rs` and `trees.rs` under
`crates/kestrike-tools/tests/red_green/`) run the tool, whose legs start the built binary as the tool
`reproduce-test`, with a test executable and a `cargo` that are POSIX `sh` stand-ins: each starts the
test executable in a role of `crates/kestrike-tools/tests/red_green/standins.rs`, and a held attempt or
build starts `/usr/bin/sleep` by its whole path. They start no interpreter, and no case of the module
lays or links one. One case of `standins.rs` starts a stand-in through `/usr/bin/env`, by its whole
path, with SIGSEGV blocked. `crates/kestrike-tools/tests/red_green/children.rs` gives the run of one case a `PATH` of
one directory that holds a Git wrapper alone, so that both legs run their stand-ins with no other
program on it, and in two more cases names as the legs' program a shell wrapper
that records which signals it ignores or writes a marker and then runs the built binary. One case of
`crates/kestrike-tools/tests/red_green/signals.rs` starts the test executable in the role of a parent
recorder from two shell texts, one that starts it as the shell's child and one that becomes it through
`exec`, as one case of `standins.rs` does from the `exec` text. The cases that stub the
runner name as the legs' program a POSIX `sh` stub that starts the test executable in a role, which runs
the built binary and changes what it printed or left. The cases of `crates/kestrike-tools/tests/plant_runner/`
run the plant runner, whose proof reruns start the built binary again as the tool `reproduce-test`, with a
`cargo` and a test executable that are the test executable started in a role and a POSIX `sh` `rustc`, all
three on the case's `PATH`; they start no interpreter. One case of `crates/kestrike-tools/tests/test_run/command.rs`, `a_tree_whose_lock_is_absent_or_stale_ends_as_rejected_input`, starts the tool with the test run's own `CARGO` on three scratch packages and builds and runs the control package's one test, so it needs a working Cargo and `rustc`. One case of
`crates/kestrike-tools/tests/pre_push_checks/row_unit.rs` has its row's stub start the test executable again in
a role that ends the process's first thread while a second thread waits; it starts no interpreter. One case of
`crates/kestrike-tools/tests/readiness.rs`,
`the_launcher_s_check_of_the_checkout_exits_0_with_an_empty_standard_error`, starts the tool `readiness`
on the checkout itself as `bash scripts/tool.sh readiness check`: the launcher builds into the checkout's
`target`, and the tool's `check` starts Cargo for the source lister and Git, and no Python
interpreter. It is the one case that runs the whole check over the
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
edits each caller's command text; for a script switched one starter at a time, that change is the one that switches its last starter, as the entry of 2026-12-07 on Python self-test cases in `docs/DECISIONS.md` states. Where other scripts load the script, that change lands in one merge with the removal or the switch of each loader. Each change that turns a caller's command text from a script to its
tool is a switch. The
same change removes each row of
[Rules held twice](#rules-held-twice) that names a file it deletes. No tree holds a Python file:
[the no-Python rule](#the-no-python-rule) fails each entry's tree for one, and a change that ports a
line of the rule's port list removes the line's row in the same commit.
`judge-tlc` and `tla-check` are the TLC judge and runner.

The selector's script and its self-test left the tree: the tool `select-tests` serves every command a
caller starts, and the library `crates/kestrike-tools/src/selector/` is the one implementation of the
selection judge.
The Verus judge's script and its self-test left the tree: its commands are the tool `judge-verus`,
and the library `crates/kestrike-tools/src/verus/` is the one implementation of the Verus judge.
The Kani judge's script and its self-test left the tree with the change
that made the tool `judge-kani` the one implementation of the Kani judge.

The `quint` lane runs `bash scripts/tool.sh quint-check`. Ahead of its first case the runner
holds the program behind `--quint` and the `java` on `PATH` to the versions that
`verification/quint/expected.json` declares, as [the Quint guide](../../quint/README.md) states.
The Rust runner selects the registered families through `RUN_TABLE` and
preserves the declaration order. The `cases` word prints one
JSON array in that order with case fields, input texts and the projection module for each join
projection. `cases --fields` prints every case from its declaration alone, with empty `inputs` and a
null `module`, and gives each case the member `stepped`, whose fields
[the Quint guide](../../quint/README.md) states, and `cases --case NAME`, with one pair for each case,
prints the named cases alone with
their input texts and modules.
The receipt verifier reads the member to count a `tlc` case under a step as an exhaustive test
(`unscripted` of `crates/kestrike-tools/src/verify_receipts/quint_cases.rs`), and the two files
change together: the admission table's rows over `loss-safety-init` and
`join-prefix-saturation-safety` and the reader's case over the tree's listing hold them to one
another. The verifier's table `stating` (`verify_receipts/pointer.rs`) names the files that
give a value to the member or to a case's `depth`; a site that comes to state a whole search
for another family adds its files there.
A case whose family is outside the run table makes each form refuse
with exit 2, as do operands of another form, a name given twice and a name that no case holds.
A listing that a read ended for want of room, of a model's text or of a replay's model or trace, is no refusal: it ends with exit 3 and the reader's one line on standard error, and a caller that takes exit 2 as the runner's answer about its cases takes exit 3 as a failed start.

The `compiled` word makes the TLA+ texts under `tla/suffixClosed/` and `tla/suffixAttempt/` again and
compares them with the committed files, as
[the Quint guide](../../quint/README.md#tla-texts-of-the-two-modules) states.
`crates/kestrike-tools/tests/quint_compiled.rs` holds the comparison with stand-ins for `quint` and
`jar`.

The case `the_whole_listing_holds_each_declared_case_with_its_input_texts_and_its_module` of
`crates/kestrike-tools/src/quint_check/listing_tests.rs` holds the listing to the dispatch: each case in
its order with its declaration's fields, the input texts the dispatch gives and a join case's module.
`crates/kestrike-tools/tests/quint_cases.rs` holds the built tool's three forms to the names of the
registry and to each other. A family's recording holds the fields, argv and input texts of the cases
it records. The family `starting`, which `crates/kestrike-tools/tests/quint_starts/born_in_rust.json`
lists, has no recording: `crates/kestrike-tools/src/quint_check/starting_tests.rs` and
`crates/kestrike-tools/tests/quint_starting_cli.rs` hold its cases. The family `displaced` stands in
that list as well, and `crates/kestrike-tools/src/quint_check/displaced_tests.rs` and
`crates/kestrike-tools/tests/quint_displaced_cli.rs` hold its cases. A case of `added_cases.json` stands
in no recording either, and its family's test file holds it. The family CLI tests replay recorded
outputs and refusals. The loss writer's recording test in
`crates/kestrike-tools/src/fixtures/loss_tests.rs` checks the frozen writer blob ID and the row
counts.

A model file can hold a second module behind its first, as `quint/suffix.qnt` holds `suffixClosed`.
`opening_end` of `crates/kestrike-tools/src/quint_check/forms.rs` gives the end of the first one: behind the
first line that is `}` where a later line opens with `module `, and the file's end where none does. The
text up to there is the copy that every case over the first module takes and that a join typecheck or search takes of each
source, and it is what the replay traces' `model_sha256` and the recordings' pins digest. The writer
`suffix_fixtures` puts that text into a new directory under `TMPDIR`, hands it to the shared trace
writer as the model and removes the directory. An edit confined to the second module that leaves its column-zero `module `
opening recognizable does not move those first-module copies or digests. The cases over the second module copy the
whole file. The two readers of a model's credited properties (`crates/kestrike-tools/src/judge_quint/properties.rs`
and `crates/kestrike-tools/src/verify_receipts/models.rs`) take a copy of either extent as the file's own,
and they look a property up over the whole file, so no value of the second module takes the name of one of
the first. `quint/joins.qnt` is read apart from this: its typecheck and its three replays copy the whole file, and each other case
one projection. A trace of the joins pins `joins.qnt` and the source models of its projection by their whole files, so a
change of the second module of `quint/suffix.qnt` moves each trace of capture with suffix and of a pass's publication too. The suffix family also lists the cases over `quint/attempt.qnt`. Each takes that file
whole beside the first module of `quint/suffix.qnt`, and the two readers of credited properties, which
look a family's properties up in the file of the family's name, credit none of its own.

`crates/kestrike-tools/src/quint_check/added_cases.json` lists each case that the Rust runner
declares beyond the rows of the recorded documents: its family, its name and the case the runner
lists directly ahead of it. A change that declares a case adds its row there and leaves the recorded
documents as they are. The name order of `crates/kestrike-tools/src/quint_check/names_tests.rs` holds
each added case to that place, and `registered_names_and_outcomes_match_the_tree_pin` of that file
holds every case's outcome to the registry. `compare` reads the runner's listing with the added cases
taken out, as `holds_recording` of `crates/kestrike-tools/src/quint_check/coverage_tests.rs` does for
the recordings of join, prefix and preserve. The cases of `crates/kestrike-tools/tests/judge_quint_words/` judge evidence that holds a
result of every case the runner lists, each added case among them, under the checkout's registry; the
step `trees` of the lane's install holds the installed tree to the checkout's `quint.install`.
A case of a family that `crates/kestrike-tools/tests/quint_starts/born_in_rust.json` lists takes no row of
`added_cases.json`. Its change raises the family's `cases` in that list, adds to `models` each model file
that the family's cases begin to read, and quotes the case's name in
`crates/kestrike-tools/tests/quint_<family>_cli.rs`, which names no recording. `names_tests.rs` holds the
count and the models to the runner, and `each_family_of_the_run_table_has_one_command_level_replay` of
`crates/kestrike-tools/tests/quint_starts/mod.rs` holds the quoted names.
The same change adds a case to the family's test file for the new case's
fields, argv and input texts. The mint family's case
`mint-mutant-write-skips-a-version-at-the-write` takes them from the recorded rows of the two
cases whose search and whose mutation the added case shares. Each other added mint case takes the
argv of a recorded case of its form under its own invariant, and holds its `case.qnt` to a digest
of its own. While `quint/mint.qnt` has the recorded blob, the test applies the case's mutation and
holds the mutated `mint.qnt` to a second digest; where the blob differs and `BEHIND` names the family,
it skips both.
The join family's mutants
`join-coverage-preserve-mutant-acknowledged-entry-stays-live`,
`join-coverage-preserve-mutant-recover-reads-acks-alone` and
`join-coverage-preserve-mutant-cover-at-submission` take their
fields and argv from the recorded row of a mutant of the same projection, and hold each `case.qnt` to a
digest of its own. The fourteen cases of the projection `coverage-replacement` take their fields and argv
from the recorded rows of `coverage-preserve`, whose prefix they share, under their own bound,
invariants and replacements, and hold each `case.qnt` to a digest of its own. The seven cases of
`pass-publication` take theirs in the same way from the recorded rows of `capture-suffix`, whose prefix and
reduction they share, and the safety case has a deadline of its own beside them.
The preserve family's case takes its
fields, its argv and the digest of its model copy from the recorded rows of the mutant whose model
copy it shares and of the run whose recipe it follows, with each text of its replacement behind the
indentation of its model line, and holds its `case.qnt` to a digest of its own.

A recorded run keeps its outcome, since its row is recorded. Where a check asks more of such a
run's last state, an added run of the same recipe carries it:
`watermark-run-refused-drop-keeps-the-adopted-floor` runs the recipe of
`watermark-run-drop-refused-behind-another-writers-fifth-version`, and
`crates/kestrike-tools/src/quint_check/watermark.rs` builds its outcome from the recorded run's
outcome and the terms on the floor, the log's floor, the observation and `obs`. A change of what the
refused drop leaves behind goes to the added run. The family's test file holds each added
watermark case to a recorded case of the family, which its row of the test's table names. The
two share their argv, and the added case's fields are the recorded case's apart from its name,
its `mutations`, `extra` and `recipe`, its `BOUND` setting, which is the recipe's length, and its
`trace`, which for a violation is that length plus one. The row holds three SHA-256 digests: of
the model's text behind the case's mutations, of `case.qnt`, which carries `BOUND`, `extra` and
the recipe, and of the mutations. The test passes over the model's digest while the model's blob
differs from the recorded one, as `compare` does.

`control` of `crates/kestrike-tools/src/quint_check/recorded_tests.rs` compares the recordings of the
families that hold one case row and one input row a case, `coverage_recorded.json` and
`loss_recorded.json` among them, and plants a change of each kind of row in a copy that the comparison
must refuse. An input row with no texts stands for a replay. For loss, whose recorder rendered no texts
for its replay (`UNRENDERED_REPLAYS`), the comparison requires the dispatch to bind the committed traces;
for a family that binds traces and whose recorder gave the replay's texts, a row with no texts is refused
as `<case>: the dispatch gives inputs the recording has none of`; elsewhere the comparison requires the
refusal `<case>: the <family> replay requires committed traces`. The
recordings of join, prefix and preserve keep their pinned models and are read by
`recorded` of `crates/kestrike-tools/src/quint_check/coverage_tests.rs`.

Where a change gives a model another text, the recordings taken over the earlier one no longer hold the
digests of its copies, and the cases of each such family fail as `<family>: the recording was taken over
another text of <model>: take its rows again, or name it in BEHIND`. Take the rows again from the
family's frozen Python program, whose blob the header names, over the changed model, and record the act
under `again`; first run the program over the earlier model and see that it gives the standing rows.
Or add the family and the model to `BEHIND` in
`crates/kestrike-tools/src/quint_check/recorded_tests.rs`: the cases then pass over those digests, and
fail once the rows are taken again until the name leaves the table.

A recording whose header holds `over` was taken from the tree of the header's `commit` with the paths
`over.paths` lists taken from the commit `over.commit`. Most such headers list eight paths, the check
programs and models of the suffix, preserve, watermark and join families as the cold fallback's cases
state them; `join_cli_recorded.json` and `preserve_cli_recorded.json` list models alone. A header's
`over.changed` lists each of those paths whose text the recording took changed from the second
commit's: the watermark check program and the watermark model, which hold the changes that the
watermark family's cases and `quint/watermark.qnt` took behind that commit.
`crates/kestrike-tools/src/quint_check/watermark_check_recorded.json` holds the changed check
program's text, one line of the program a string of `lines`. The lines, each with a line feed behind
it, are the text of the blob that the document's `recorded.blob` names, and `recorded.over` names the
second commit and that commit's blob of the program. `watermark_recorded.json` names the program's
blob and the model's in `blobs`.
Each row of `crates/kestrike-tools/src/quint_check/frozen_sources.json` is a blob that the header of a
recording names; a header can name a blob that the table lacks. `frozen_blob` of
`crates/kestrike-tools/src/quint_check/sweep_tests.rs` reads the table: it gives
the changed text's blob for a path that the document's `over.changed` lists and the second commit's
blob for the other paths of `over.paths`. For `quint/loss.qnt` and `quint/watchdog.qnt`, each of
which changed behind the document's `commit`, it gives the changed model's blob, which
`loss_recorded.json` and `watchdog_recorded.json` name, and for every other path the blob of
`commit`. Where only some rows were taken from the overlay, the header names them beside
`over.command`, the recorder's command for them, and the other rows keep their first recording:
`over.rows` counts them in the two family CLI recordings.

A recording whose header holds `again` took the rows it names over a later tree: each path of
`again.paths` taken from the commit `again.commit`, at the blob that `again.blobs` names, or the
head's `blobs` where `again` holds none, and each path of `again.changed` written from the
document that holds its text. In `quint_check/join_recorded.json`, `quint_check/join_cli_recorded.json`,
`quint_check/traces_recorded.json`,
`quint_check/standbys/native_recorded.json`, `quint_check/standbys/tables_recorded.json`,
`quint_check/standbys/writer_recorded.json`, `tests/quint_tenure_replay_recorded.json` and
`tests/quint_check_command_recorded.json` the header's
`again` is a list of such objects, one for each set of rows the recording took over a later tree, and each
member named here reads for each object of the list. The tenure model, whose restart takes the resume of a
first acquisition and whose takeover fences every host other than the successor, and its 21 replay traces
were laid this way under the tenure rows of
`traces_recorded.json` and every row of `tests/quint_tenure_replay_recorded.json`. The rows
`the-workers-option` and `the-tenure-family-runs-a-case` of
`tests/quint_check_command_recorded.json` took the model alone.
The seven handoff traces of that model, the tenure declaration's 24th to 30th, were laid this way over the
model whose restart asks a throttled bump again: seven rows of `quint_check/tenure/writer_recorded.json`, whose head holds this
`again` beside its `over`; the seven blobs, the declaration's entries and the step counts of
`traces_recorded.json`; and in `tests/quint_tenure_replay_recorded.json` the log and the row of `tenure-replay`
and the row `replay-wrong-action-total`, which state the count of traces and steps, with the digest of that
recording's refusal stimuli in `tests/quint_family_refusals.json`. Every other row of the three stands.
The coverage model whose tenure answers a repeat of an acknowledged INVALIDATE with no request was
laid this way under five recordings: the 44 input rows of `coverage_recorded.json`, the 61 rows of
`coverage_cli_recorded.json`, the model's pin and eleven rows of `join_recorded.json`, ten rows of
`join_cli_recorded.json`, and the rows `the-coverage-family-runs-a-case` and
`the-join-family-runs-a-case` of `tests/quint_check_command_recorded.json`. Each row took the SHA-256
of its copy of the model from the tool's `quint-check cases` at that commit, the two command rows the
copy's byte length as well, and each keeps every other part of its first record.
The suffix model that holds the closed end, the three roads of a planned transfer, the steps of a tenure
whose ring turns, a journal command of up to two blocks whose blocks name it, the record at the stop of all
mutations and the host loss that ends a drain phase was laid this way under
four recordings, with the `quint/joins.qnt` that carries its seventeen further variables and also holds the
module `coverageReplacement`. In `suffix_recorded.json`: the 119 input rows and the refusal rows that
render the model; the fields of twelve case rows, of which three runs with their reach twins and two mutants
take other recipes or outcomes, three further mutants replace other text and `suffix-safety` takes another bound; the whole row of one mutant
that takes another recipe, replacement and property; and the row of
`suffix-mutant-transfer-on-earlier-publish` taken out. In `suffix_run_recorded.json`: each digest of the
model's copy, with the probes and results of the seven cases of other recipes in its roster and the bound of
`suffix-safety`. In
`join_recorded.json` and `join_cli_recorded.json`: the two pins, the typecheck rows and the rows of the
join of capture with suffix. The two rows of `suffix_recorded.json` whose replacement no declared case
makes, `pure val J = 4` by `pure val J = 3` and by `pure val J = 5`, took the SHA-256 of the model's first
module behind it. `blobs` of the two suffix heads names the blob of that module, and `PROVENANCE` of
`tests/quint_suffix.rs` holds the second head whole. The tool `suffix_fixtures` wrote the 40 replay traces
at that commit. The cases that the family adds, those of the ring and of the journal command among them,
stand in `added_cases.json` and take no row of these recordings. Behind that commit, the mutations of
`suffix-mutant-transfer-unsealed` and `suffix-mutant-transfer-with-open-block` in `suffix_recorded.json`
lost the line feed at the end of each text, which leaves the copy of the model as it was.
The preservation model that holds the committed coverage, with the `quint/joins.qnt` whose projection
`coveragePreserve` commits it, was laid this way under four recordings. In `preserve_recorded.json` and
`preserve_cli_recorded.json`: the pin and each digest of a copy of the model, mutated or not. In
`join_recorded.json` and `join_cli_recorded.json`: the two pins, the typecheck rows and the digests of the join
of coverage with preservation, whose case `join-coverage-preserve-reach-witnessLostReplyExcluded` took the
place, the name and the witness of `join-coverage-preserve-reach-witnessLostReplyRetained` in its rows. Every
other part of each row stands as recorded.
The `quint/joins.qnt` that also holds the module `passPublication` was laid this way under the two join
recordings: the model's pin and the typecheck row of `join_recorded.json`, and the three rows of
`join_cli_recorded.json` that start `join-typecheck`, took the SHA-256 of its copy. Those rows took it once
more over the text whose two joins of the prefix model keep `reuses` and `loose` in their frames, and in
`join_recorded.json` the seven case rows of the join of prefix with saturation took the digest of their
`case.qnt` over it.
Each of these recordings states in `again.command` how the tool gave the rows. The tool
`tenure_fixtures` wrote the 21 traces at the commit that `traces_recorded.json` names, and its own
recording is `quint_check/tenure/writer_recorded.json`. The eighteen cases of the resume stand in
`added_cases.json` and take no row of these recordings;
`crates/kestrike-tools/src/quint_check/tenure/resume_tests.rs` holds each of them to its argv and to
the SHA-256 of its `case.qnt`.

A header that holds a `note` on the loss family beside `over` was taken with that family's files
laid over the same tree, as the note states them: `quint/loss.qnt` and the traces of
`crates/kestrike/src/failover/loss_replay_fixtures` as the commit that holds the recording holds
them, and a copy of the first commit's loss check program with the declarations of
`crates/kestrike-tools/src/quint_check/loss.rs` entered by hand. The note names the model's blob,
the copy's blob where a row depends on the copy, and the rows that hold that family's change.

`crates/kestrike-tools/src/quint_check/window_recorded.json` holds every case of the window family
as `crates/kestrike-tools/src/quint_check/window.rs` declares it: the model's exchange holds no START
and no COMPLETE frame, and the check program of the first record declares the cases of the model
with both. Each case row is the case's fields from `quint-check cases --case NAME`, with a null trace
in the row of a run's reached twin, and each input row holds the SHA-256 of each input text of the
same listing. The head's `again` names the commit that holds the model and the count of rows that
equal the first record, and the refusal rows stand as recorded. The family's cases stand in no row of
`added_cases.json`. Its command-level replay is the row `the-window-family-runs-a-case` of
`tests/quint_check_command_recorded.json`, which `NAMED` of `tests/quint_starts/mod.rs` gives it.

`quint_replay_report/watermark_run_recorded.json` holds the program that recorded its rows, and the
program prints a head without `over`. The header states its invocation over the overlay in
`command`, as numbered steps: a checkout of the base that `commit` names; the paths of `over.paths`
with the blob of each, which `over.blobs` names as `frozen_sources.json` does; the check of the tree
the rows come from; the recorder's start; and the step that lays `over` into the head the recorder
printed, which `over.step` names. The runner's recorder starts on a commit of the overlay tree, where
its own check of a clean checkout passes, and the last step sets `commit` back to the base. The case
`a_head_whose_over_or_command_disagrees_with_its_base_or_blobs_is_refused` of
`tests/quint_replay_report/controls.rs` builds its `command` from the header's own commit and
`over`, and compares `over.blobs` with the header's own `blobs`. It compares `over` with `over` of
`frozen_sources.json`, and the replay compares the SHA-256 of the program its header holds with a
constant of its module.

The cases of `crates/kestrike-tools/tests/judge_quint_words/` start the words `judge`, `pins`,
`derive`, `properties` and `shard` of the tool `judge-quint` as the build's binary. `evidence.rs` of
that directory writes each evidence directory from the cases the checkout's runner declares and the
registry's pins: a case's result, its input texts and a log in the form of its command and its
declared outcome. `credit.rs` holds whole credit of a single run and of a join under a GitHub run
and under a host run; `scenarios.rs` lists each refused evidence with its exit code, completion and
reason, which `judge.rs`, `pins.rs` and `derive.rs` hold under their word; `properties.rs` holds each
model under `quint/` to a row of its table `MODELS`, so a change of a model's credited property
names changes that model's row; `shard.rs` holds each shard's listing to the registry's names of its
parity; and `launcher.rs` holds `bash scripts/tool.sh judge-quint` to the binary's exit status,
streams and report.

The receipt verifier's `admit` starts `quint-check cases --fields` of its own image once, through `bounded-start` under 300 seconds
and 512 MiB, at the first Quint control or Quint model pointer it judges, and reads each control's outcome from that
list. For a Quint model pointer whose family lists a passing case it starts `quint-check cases` once more under the
same bounds, with one `--case` pair for each passing case of that family, and reads the model's properties from those
cases' texts (`Runner` of `crates/kestrike-tools/src/verify_receipts/quint_cases.rs`).
The reader keeps, for each case of that list, the replacements the case declares, the listing's `mutations`, each a pair of an old and a new text, and refuses a listing in which a mutation is of another form; `verify-receipts row` selects a Quint row's mutant by them.

A scratch copy is reached through `Scratch::within` of `row_copy.rs` alone, which removes the copy behind the work and ends the run as a refusal where the removal fails; a copy in which a child was not seen to stop is kept, and the refusal names it; a removal behind a child whose leader stopped does not show that every member of its group stopped. The verifier's source digest, which a receipt's `key.tool` names, holds the `.rs` and `.json` files of the verifier's directory but those named `*_tests.rs`, `*_support.rs`, `*_recorded.json` and `recorded*.json`, so an arm's cases stand in a `_tests.rs` file or under `tests/`.

Standbys and tenure share a pruner that refuses a second module-level declaration on an item's
line. Local bindings stay in their enclosing declaration. The frozen standbys case records the
reference result that dropped both declarations; the Rust case checks the refusal.

The pruner of `crates/kestrike-tools/src/quint_check/standbys/reduce.rs` keeps or drops whole items, so
every nonblank line between a module's opening line and its closing `}` belongs to one item, and a line
that belongs to none is a `Refusal`. An item opens on a line indented by two spaces that starts with
`pure val`, `pure def`, `action`, `def`, `val`, `type`, `var` or `const` and a name. The `///` lines above
that line and the lines indented by three spaces or more below it are the item's, and a line that starts
with `  }` is the item's last while the item holds a brace open. A brace inside a string or a comment
counts as none. Reachability is by word: an `action`, `def`, `val` or `pure def` item stays while one of
the case's entries or the code of an item that stays holds its name as a word, so a field or a parameter
that shares a definition's name keeps that definition. Items of the other kinds always stay. Each mutation
changes a pruned instance by itself: leaving one mutation out gives another pruned text and leaves each
later mutation's target present once, and a case that breaks either rule is a `Refusal`. `model` of the
same file reads the pure form of `source/file` as strict UTF-8 with its line ends normalised. Its
`Refusal` names that path where the open fails, where the opened entry is no regular file, where the bytes
are no UTF-8 and where the close fails, and it reports a close error in preference to a check or read
error when both occur.

`cases` of `crates/kestrike-tools/src/quint_check/standbys/cases.rs` builds the standbys family's cases
from the tables it is given, and `family_cases` appends the prefix roots' cases. Each turn that a run's
check names lies inside the run's recipe; a check on another turn is a `Refusal`. `cases` of
`crates/kestrike-tools/src/quint_check/tenure/cases.rs` builds the tenure family's cases from the checked
runs, the runs' model edits and the model mutants it is given, and places the arm root's, the reclaim and
the handoff cases among them. `family_cases` of that file places the cases that `ready_cases` of
`crates/kestrike-tools/src/quint_check/tenure/reclaim_cases.rs` builds from the recipes and model edits of
`crates/kestrike-tools/src/quint_check/tenure/ready.rs` behind the last reclaim case and returns a `Refusal`
where the listing lacks that case. A row or an action that a case reads by name and its table or recipe lacks
is a `Refusal` that names the case. In both files a `Refusal` discards all cases accumulated by the
builder. Where a root's prefix length plus its turns overflows `usize`, `handoff_cases` of
`crates/kestrike-tools/src/quint_check/tenure/handoff.rs` returns a `Refusal` naming the case; a sum of
`usize::MAX` is a bound, and its case's depth is one more.

The Quint replays and histories of the `kestrike` crate read these models and traces. Quint regenerates each
trace that the `creation_fixtures` tool declares for `generated_creation_traces_replay` of
`crates/kestrike/src/failover/creation_replay_tests.rs`, each trace that the `prefix_fixtures` tool declares
for `generated_prefix_traces_replay` of `crates/kestrike/src/storage/prefix_replay_tests.rs`, each trace that
the `displaced_fixtures` tool declares for `generated_displaced_traces_replay` of
`crates/kestrike/src/storage/displaced_replay_tests.rs`, and each trace
that the `detect_witness_fixtures`
tool declares for `generated_detect_witness_traces_replay` of
`crates/kestrike/src/failover/detect_route_replay_tests/witness.rs`; the committed fixture must equal the
model's states, so the workspace replay of the committed fixtures replays the model's traces. In
`connect_replays_generated_q1_traces` of `crates/kestrike/src/net/q1_replay_tests.rs`, Quint Connect
generates traces of `quint/replay.qnt` and replays each action against `Sessions`, comparing every projected
state. The report line counts executions of each action; the judge of the tool `quint-check` reads the
model's actions from the `session.qnt` that the runner staged for the case and requires every action to be
reached. Quint Connect requires `quint` on `PATH`, which the scheduled `quint` lane provides.

Three histories of `crates/kestrike/src/net/world_tests/histories/` realize Quint schedules. Q2 of
`copies.rs` realizes the schedule of the Q1 session model's reachability witnesses `witnessStaleHello`,
`witnessChallengeStale`, `witnessConfirmStale` and `witnessReadyRepeat`, the `reach-` cases of those names
in the session family of `quint-check`: a replacement boot opens while the link delivers a second copy of
its HELLO, of the owner's CHALLENGE, of its CONFIRM and of the READY. The ends refuse the second HELLO,
CHALLENGE and CONFIRM as stale, and the second READY repeats the active session. The sibling runs the same
opening with single copies. Q1 of `handshakes.rs` realizes the schedule of the witnesses
`witnessPendingDisplaced` and `witnessDisplacedRestart`, the cases `reach-witnessPendingDisplaced` and
`reach-witnessDisplacedRestart` of the same family: a replacement boot sends its HELLO, the owner's
CHALLENGE for it is delayed, and the older boot's HELLO reaches the owner in that delay and takes the
pending handshake. The replacement's CONFIRM and each of its `CONFIRM_REPEATS` repeats then name a
handshake the owner no longer holds, and the client restarts with a fresh HELLO. No frame is delayed or
sent by the older boot after that HELLO, so the environment is stable from there on. The sibling runs the
same steps without the older boot's HELLO, so the delayed CHALLENGE's CONFIRM activates.

Pooled fixture writers stop claiming traces when a worker reports a failure. They start
publication after all traces pass and their state sequences are distinct. In existing-output mode
publication replaces files by rename. In empty-output modes it uses a hard link, which refuses a
name created during generation and preserves the file already at that name.

A pooled writer and a serial writer find a bare `--quint` name by one rule on Linux: each job starts
Quint through the crate's shared search in its trace directory, under the `PATH` of the writer's
environment with each entry of `PATH_MAX` bytes or more left out, and the kernel reads a relative entry
against that directory. A pooled writer resolves a `--quint` value that holds a `/` once, against its own
working directory. With a per-run limit (`--timeout` above 0, or the writer's default), each job of a
pooled writer leads a process group of its own on Linux and starts on a thread of its own. The start has
the limit to return: the writer ends the child of a start that is still out then with SIGKILL and reports
`Quint did not start within N seconds`. The run has the limit from the start's return: at the limit the
writer sends the job's group SIGTERM and then SIGKILL and reaps its leader within ten seconds. Such a
writer records SIGINT, SIGTERM and SIGHUP. A recorded signal cuts each start that is out, stops each
running job's group and starts no further job. The writer reads the record a last time behind its check
that the traces differ and ahead of its first install: a signal recorded by then publishes no trace and
the writer exits with 128 plus the signal's number, and a run past that read publishes every trace or
exits 1 by its own error. A start whose child the kernel holds past the SIGKILL is reported ten seconds
later as a start that stayed out. Each start carries a permit that one read takes. The writer reads it
as it cuts the start: where that read takes the permit, a child that the start forks later starts no
Quint. Such a child ends at its permit or at its id report, ahead of its search, or the cut's SIGKILL
ends it first. Where its read took the permit, the writer reports `the start stayed out behind its cut;
its permit is taken, so it starts no Quint` for a start that stayed out and for a child that ended at its
permit, behind the signal it took or the limit, and a stopped group for a child that the cut ended.
With `--timeout 0` each job stays in
the writer's process group and the writer keeps the signals' dispositions, so the caller that owns the
deadline stops the jobs with a signal to the writer's group.

The tool `judge-quint` is the Quint judge's one implementation: the Python judge left with the
change that turned the workflow's join, the `quint` lane's five starts and the receipt verifier's five uses
to the tool. Its entry, `crates/kestrike-tools/src/judge_quint/command.rs`, serves fourteen words. `trees`,
`installed`, `identity`, `shard`, `artifact`, `host-run` and `sources` are the lane's: `trees --node DIR --modules DIR`,
`installed --jdk DIR --node DIR --apalache DIR --modules DIR` and
`identity --java PATH --node PATH --apalache DIR --quint PATH --evidence DIR [--shard N]` print nothing at exit
0. `installed` lists each directory of the four trees, compares each tree's digest with the registry's `install` of
`java`, `node`, `apalache` and `quint`, starts no program and ends at the first difference with exit 2, the tree's path,
the digest it read and the declared one, or at the first directory it cannot list with that directory's path. The lane
runs it ahead of its first start of a cached tool and behind an install.
`shard --shard N` prints that shard's case names one a line, `artifact --shard N` the name of the directory a
join reads the shard from, and `host-run` a host run's name. `sources --revision SHA` prints nothing at exit 0
where HEAD names the commit `SHA`, an empty `SHA` standing for a checkout without a commit, no entry stands at
the root `.cargo/config`, and each file under the paths of `BUILT` in
`crates/kestrike-tools/src/judge_quint/sources.rs` (the workspace manifest, the compiled packages, the writer's sources, the data files that sources of `crates/kestrike` embed from outside its directory, the models' directory `quint`, and the two directories of TLA+ texts under `tla/`) is tracked, unchanged from the commit and held by an index
entry Git compares, and holds the bytes of its blob in the commit, which the word hashes from the worktree through
no clean filter and no stat cache: a link's target text, and a regular file's bytes where it stands as the kind its mode names with that mode's owner execute bit. `Cargo.lock` stands in `BUILT`, and the lane's lock check also compares it with its own bytes at the lane's start. `scripts/hardware-profiles.json`, `scripts/recovery-package-lines.json`, `scripts/test-inventory.json`, `tla/Recovery.tla`, `verification/obligations.json`, `verification/pairs/model.pict` and `verification/pairs/rows.tsv`, which sources of `crates/kestrike` embed, stand in `BUILT` too. The word compares no file outside `BUILT`: a file the builds or the runner's cases read from elsewhere, such as a data file that a test of the tools crate embeds, passes where it differs from the commit, and the two starts compare the worktree at two moments, not the bytes a build read between them. The word reads HEAD ahead of its scans and again behind them, each time as the ref `HEAD` itself, through `git show-ref --verify --hash HEAD`: Git's revision lookup takes a tag or a branch named `HEAD` for an unborn HEAD, and this read takes neither. HEAD is unborn where `git show-ref` ends its read with exit 128 and the one line `fatal: 'HEAD' - not a valid ref`, read under `LC_ALL=C`, `git symbolic-ref` names a ref under `refs/` for it, `git show-ref --exists` exits 2 for that ref, and `git for-each-ref` exits 0 with no ref of that name in its listing; the word compares the ref's name as bytes. A HEAD that names a tag, a tree or a blob, as `git cat-file -t` reads its object, and every other failed read end the word with `git show-ref could not read the checkout's commit: <reason>`; the reason for such a HEAD is `HEAD names the <type> <id>, and the Quint lane reads a commit`. A read that names another commit than `SHA` ends the word with `the checkout moved from the commit <SHA> to the commit <found> while the Quint lane ran`, also where both commits hold the same tree; the line holds `none` in the place of an empty `SHA` and of an unborn HEAD. The check is a sample of its reads: a HEAD that moves and returns between the two reads of HEAD passes, and so does a move behind the second read. A single built file under another process's write lease opens by a retry that ends at the word's 60-second Git limit, and a lease that outlasts it ends the check with the open's error. A file below a built directory is read by the walk of `crates/kestrike-tools/src/red_green/tree.rs`, whose second open behind a write lease waits until the kernel breaks the lease, and waits on a FIFO put at that name between the two opens until a writer opens it. An entry below a built directory that the commit lacks, a nested repository's
`.git`, an empty directory and a FIFO among them, differs. The lane starts it ahead of its tools' build and again behind its runner. `judge --evidence DIR [--revision SHA]` writes
`report.json` and `receipt.json`, and for a join `quint-shards.json` and `pins.txt`, in the evidence directory,
prints the report as one line and exits with the report's code, 0 to 3; `pins --evidence DIR [--revision SHA]`
prints the `cases` entries of a run it credits with the registry's `cases` map unread, or its refusal with the
report's code. With no `--revision`, or an empty one, `judge` and `pins` read the commit as `sources` reads HEAD, through `git show-ref --verify --hash HEAD` at the top, whatever repository the environment's Git variables name: an unborn HEAD is no revision, also beside a tag or a branch named `HEAD`, and every other failed read ends the word with `git show-ref could not read the checkout's commit: <reason>` at exit 2 and no report. On every word an error of class `Refusal`, `Os` or `Key` is one line on standard error and exit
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
projection module. `crates/kestrike-tools/src/judge_quint/view_tests.rs` holds the command, the instance
and the constants of a typecheck, of a TLC case and of a replay to rows written by hand, and the facts or
the refusal of a log to its text. `crates/kestrike-tools/tests/judge_quint_words/properties.rs` holds the
property names of each model to its row of `MODELS`.
The reproducer's script left the tree behind its self-test and the hardware lane's script, and the
tool `reproduce-test` is the one implementation of the reproducer's command. The case
`every_tool_that_builds_the_library_test_target_in_release_names_one_unit_count` of
`crates/kestrike-tools/tests/rust_lane_loom.rs` holds `LIBRARY_TEST_UNITS` of
`crates/kestrike-tools/src/test_run/run.rs` to the lane script's count, and the
`LIBRARY_TEST_LTO` of both to `false`.
The two generators of `crates/spdk-sys`, `crates/spdk-sys/native/macro_closure.rs` and
`crates/spdk-sys/native/layout_table.rs`, with `crates/spdk-sys/native/pattern.rs` that both include,
are Rust programs outside this crate: `crates/spdk-sys/regenerate.sh` compiles each with `rustc --edition 2024`
and starts it, and the crate's unit tests run each entry in the test process.
The tool `judge-genmc` states its commands with their options, exits and written files under
[the scheduled and manual tier](ci.md#scheduled-and-manual-tier) of the CI guide.

## Rules held twice

Each row names a Rust module and a file that stays in the tree: a lane script, the
launcher, a build script or a Rust module of another crate. The two hold the same rules. Some rows name a test that
holds the pair or a part of it. For every rule a row lists that no test named in its row holds, an
editor of one file reads the other.
Where an edit changes a rule a row lists, change both files in one pull request and show that they agree
on recorded inputs, or port the second file and remove its rows.
A second file stays while it stands in
the tree, and a port's own script is listed until the change that deletes it.

| Rust module | File that stays: lane script, launcher, build script or a Rust module of another crate | Rules held in both |
| --- | --- | --- |
| `crates/kestrike-tools/build.rs` | `scripts/tool.sh` | The files above the package that the launcher's build reads, which both chaos judges hash: `CHAOS_INPUTS` in the build script lists `.cargo/config.toml`, `.github/workflows/agent-checks.yml`, whose `STABLE` pin the launcher reads, the root `Cargo.lock`, the root `Cargo.toml` and `scripts/tool.sh`, and `CHAOS_ABSENT` lists `.cargo/config`, which Cargo reads in place of `.cargo/config.toml`. `INPUTS` of `crates/kestrike-tools/tests/judge_digests.rs` and `frozen_paths` of `chaos/project.yaml` name the same files, the last with the directory `.cargo/`. The cases of `judge_digests` hold the three lists to one another and the workflow to one `STABLE` line with a pin; no case reads the launcher for the files its build reads. |
| `crates/kestrike-tools/src/chaos_contract/projection.rs` | `scripts/tool.sh` | Which line of `.github/workflows/agent-checks.yml` pins the toolchain: the text splits at each `"`, and a pin is a field that a `"` follows, of one byte or more with no line feed or carriage return, behind a field that ends in `STABLE: ` with spaces and tabs alone between that and its line's start, where a line starts at the text's start and behind each line feed and carriage return; both refuse a text with no pin or several. `prepare` of the launcher builds with the pin, and `pin` of the Rust module gives the pin's line to both chaos digests. Both hold the one pin to the ASCII graphic bytes, 0x21 to 0x7E, and refuse a pin with any other byte: a space, a control byte, a NUL byte, which the launcher reads as 0x02, and each byte above 0x7E. The launcher tests the pin in `/usr/bin/grep`, which `/usr/bin/env -i LC_ALL=C` starts in the build's shell, so it reads bytes under every locale of its caller, and the Rust module reads the file's bytes: the launcher builds with each pin whose line the module hashes and refuses each pin the module refuses. `the_pin_line_is_the_line_of_the_launcher_s_one_pin` of `crates/kestrike-tools/src/chaos_contract/projection_tests.rs` gives the Rust module the workflow texts of `the_pin_is_read_by_the_line_rule` of `crates/kestrike-tools/tests/launcher.rs`, which runs the launcher on them with an empty environment, so under the C locale; the two tables are kept alike by hand: the launcher's holds each row of the module's, and two rows whose pin holds several bytes outside 0x21 to 0x7E. `a_pin_the_chaos_digests_hash_is_the_launcher_s_pin_under_each_locale` of `launcher.rs` runs the launcher under `LC_ALL=C` and under `LC_ALL=C.UTF-8` on a plain pin and on a pin with U+2003, with a byte that is no UTF-8, with a tab, a DEL byte, a space, the byte 0x1f or the byte 0x80 and, where `nocasematch` is set, with U+212A, and compares each of its verdicts with the module's. |
| `crates/kestrike-tools/src/chaos_judges/ordering/records.rs` | `crates/campaign-supervisor/src/campaign/seeds.rs` | The suspect classes of a missed control run, the totals keys that give a sweep its exit 1 and the `uncredited` key of a plant that took no effect: `MISSED`, `FLAGS` and `NO_EFFECT` in the Rust module; `MISSED` and the keys `carries_verdict` tests in the supervisor's file, which writes an `uncredited` key as `unsuccessful: ` and its rule, with `NO_EFFECT` of `crates/campaign-supervisor/src/campaign/calibration/controls.rs` as that rule. `the_suspect_classes_the_no_effect_ending_and_the_flags_are_the_supervisor_s` in `crates/kestrike-tools/src/chaos_judges/ordering/records_tests.rs` compares the literals of the three sources; it runs no code of the supervisor. |
| `crates/kestrike-tools/src/control_text/generated.rs` | `crates/kestrike-tools/build.rs` | Which modules the tools crate's build declares for its tools and for the cases of its test executable `tools`. `list` of the script takes a directory, the one entry it skips and the module names the including file reserves. `write_lists` calls it for `src/tools` with `mod.rs` and `["std", "tests"]` and writes each module as `#[path = "<root>"]` and `pub mod <id>;` into `OUT_DIR/tools.rs`, which `src/tools/mod.rs` includes, and for `tests` with `tools.rs` and `["std", "tools"]`, writing `#[path = "<root>"]` and `mod <id>;` into `OUT_DIR/cases.rs`, which `tests/tools.rs` includes. `list_within` of the Rust module restates the rule with the same three parameters, beside the file a caller reads the list for and a ceiling on the list's names: the entries passed over (a name that starts with `.`, and an entry that is neither a directory, a link to one nor named `*.rs`); the two forms of a module (`<id>.rs`, a regular file, and `<id>/` that holds a regular file `mod.rs`, with `<id>` matching `[a-z][a-z0-9_]*`); the order of the entry names' bytes; the root, `<directory>/<entry>` or `<directory>/<entry>/mod.rs`; and each refusal with its reason (a name outside UTF-8, a link, a directory with no regular file `mod.rs`, an entry that is neither a regular file nor a directory, a module name outside the pattern, a keyword of `KEYWORDS` or a reserved name, a file beside the directory of the same module). `GENERATED` of the Rust module holds the two calls' parameters with the file that includes each list, and `spliced` puts a declaration of each of those modules in the place of the include, naming each root from the including file's directory (`<entry>` or `<entry>/mod.rs`) where the script names the same file by its absolute path, where a reader of sources reads that file of a tools package, `crates/kestrike-tools` under any top: the control-text reader, which `verify-receipts admit` and the verifier's lane reader share. A reader fails on a tools package with an entry the script refuses, since such a package has no build, and where a file's generated declarations with its sibling includes pass the 8 MiB a reader takes for one root. It also fails where an outer attribute stands directly before the include: a `cfg` or `cfg_attr` there gates the whole list, and Rust ignores any other attribute on a macro call. An include inside a block is left as written, so its modules are not reached. The script's other generated lines, the assertion on the package's place, the `tools!` call and `CASES`, declare no module and are not restated. `the_restated_rule_declares_the_modules_the_build_script_wrote_for_the_checkout` of `crates/kestrike-tools/src/control_text/generated_tests.rs` includes the two files the script wrote for the build under test, holds the modules of the restated rule, written as the script writes them, to their module lines byte for byte, and holds the declarations of `spliced` to the same modules in the same order, each root naming the script's file; `each_lane_architecture_lists_the_controls_of_a_required_list_on_each_tools_target` of `crates/kestrike-tools/src/verify_receipts/lane_listings_tests.rs` holds the root the listing judge reads for `tools` to the cases of the build's own list. So the pair is held on the checkout's own entries. No test runs the script on an entry it refuses: `an_entry_the_build_script_refuses_is_refused_with_its_path_and_this_file_s_reason` holds each refusal to a sentence written in the case, so no case compares a refusal's reason with the script's text, and `the_keywords_and_the_list_parameters_are_the_build_script_s` holds the list `KEYWORDS` and each call's directory, skipped entry and reserved names to the script's text. An edit of the script's rule, of a parameter of either call or of the file that includes a list changes the Rust module in the same pull request. |
| `crates/kestrike-tools/src/fis_controller/finish.rs` | `crates/kestrike-tools/src/hardware_lane/judge.rs` | The four names by which a receipt is the receipt of a launch, and their comparison: `NAMED` in both, `profile`, `role`, `episode` and `revision` in the order of the judge's reasons, each compared by Python's `!=` with a member that either side lacks read as null. `launched` of the judge's module gives a reason for each name the receipt's section records otherwise, inside a whole judgment against the manifest, and `other_launch` of the controller's module gives the first of them behind the words `the case's lane receipt`, ahead of every verdict it takes from an uncredited receipt. The judge's loop is private to its module, whose public names are the list of `crates/kestrike-tools/src/hardware_lane/mod.rs`, and `judge_launch`, its one public caller, reads the manifest and runs the registry check ahead of the loop, so the controller holds a copy. `an_uncredited_receipt_of_another_launch_is_inconclusive_and_disproves_nothing` of `crates/kestrike-tools/src/fis_controller/finish_tests.rs` asks `judge_launch` for the same receipt and launch and holds the controller's sentence to the judge's first reason, for each of the four names and for a name the receipt lacks. |
| `crates/kestrike-tools/src/fis_controller/mappings.rs` | `crates/kestrike/src/bind/mappings.rs` | The byte bound on a mappings file, `MAPPINGS_BYTES` in both: the next hops of `MAX_PEERS` peers at `NEXT_HOP_BYTES`, 34 bytes each, plus 1 MiB, 3,276,766 bytes. The binder's constant is `pub(crate)` in a private module and is built from its own `NEXT_HOP_BYTES` and from `MAX_PEERS` of `crates/kestrike/src/net/datagram.rs`; the reader's is the number `65535 * 34 + (1 << 20)`. `the_reader_s_byte_bound_is_the_binder_s_declared_bound` in `crates/kestrike-tools/src/fis_controller/mappings_tests.rs` reads the binder's declarations of `NEXT_HOP_BYTES` and `MAPPINGS_BYTES`, its `use` of `MAX_PEERS` and the declaration of `MAX_PEERS` as source text, each as a whole line that stands once outside comments and literals, requires the `pub use datagram::{...}` group of `crates/kestrike/src/net/mod.rs` to list `MAX_PEERS` under its own name, and compares the reader's constant with `usize::from(u16::MAX) * 34 + (1 << 20)`. The hardware lane's reader of the same file, `mappings_read` of `crates/kestrike-tools/src/hardware_host/launch.rs`, reads through this module's `fill` under the same constant, so a change of the bound moves both readers of the tools crate. |
| `crates/kestrike-tools/src/fis_controller/mappings.rs` | `crates/kestrike/src/bind/mappings.rs` | The split of a mappings text into fields: `fields` of the Rust module and `parse_under` of the binder's both end a line at LF or CRLF, as `str::lines` does, take a line's key ahead of its first `=`, and read every other line boundary (a lone CR, U+000B, U+000C, U+001C to U+001E, U+0085, U+2028 and U+2029) as an ordinary character of the key or the value it stands in. The two differ in what they take of the lines. The binder refuses a line with no `=`, a key its format does not name and a key that stands twice. The tools crate's two readers of the fields give a line with no `=` its key with an empty value, take the first `nvme.volume` and the first `eni.ipv4`, collect every `nvme.bdf` and `eni.bdf`, and count every `nvme.kind` and `nvme.pci`: `record` of the Rust module reads the kinds, the pairs and the volume through `fields` for the fault controller's target check and launch, and `facts` of `crates/kestrike-tools/src/hardware_host/launch.rs` reads the functions, the volume and the address through it for the launch identity and for the hardware lane. `every_other_line_boundary_stays_inside_its_field` in `crates/kestrike-tools/src/fis_controller/mappings_tests.rs` holds `fields` to the nine other boundaries and to a CRLF. No case compares the two sources for the split, so an editor of one reads the other. |
| `crates/kestrike-tools/src/fis_controller/run.rs` | `crates/kestrike/src/storage/device/spdk/hardware_tests.rs` | The variable under which the fault controller hands a fault case its volume, `KESTRIKE_FIS_EXPECTED_VOLUME`, which each file holds as a literal: `Episode::launch` of the Rust module adds it as the case's sixth variable, and `under_fault` of the kernel crate's file reads it as its first act, by `std::env::var_os`, and fails where it is absent. Its value is one volume ID as the operator contract writes it: the contract's first volume, which the launch has held equal to each other volume of the contract and to the volume of the mappings file. The case holds the mappings its owner lock reads to that value, byte for byte, on a kind and PCI pair whose row of the binder's identity table takes the volume ID as its serial (`locked_as_read`), and takes no device step where they differ. The hardware lane starts a case without the `KESTRIKE_` variables of its own environment and gives it those that the case's `inputs` and its role's `env` name, so the one case of each of the profiles `fis-read`, `fis-write` and `fis-stop` of `scripts/hardware-profiles.json` declares the name as its last input, and the lane refuses a start that lacks it. `the_case_starts_with_the_lane_s_words_variables_log_and_reservation` of `crates/kestrike-tools/tests/fis_controller/run.rs` holds the launch to the name and to the contract's volume; the cases of `crates/kestrike/src/storage/device/spdk/hardware_tests/pair/non_holder_tests.rs` that hand `locked_as_read` a volume hold the comparison; and `the_committed_manifest_checks_and_judges_no_pass` of `crates/kestrike-tools/src/hit_gate/command_tests.rs` holds the manifest to the name as the last input of those three cases. No case runs `under_fault`, which needs the device, and none compares the name across the two crates, so an editor of one file reads the other and the manifest's three cases. |
| `crates/kestrike-tools/src/genmc/identity.rs` | `crates/kestrike-tools/src/tools/genmc_record/record.rs` | The toolchain record that the recipe `verification/genmc/provision.sh` writes through the tool `genmc-record` and the judge's module checks: the digest of the `genmc-std` tree, which the tool takes from the judge's own `tree`; the libLLVM that `ldd` reports for the `genmc` binary, `loaded_llvm` in both, the first line whose name starts with `libLLVM`, resolved, where the judge's module passes over such a line with no target and the tool takes it; and the fields `release`, `commit-hash` and `LLVM version` of `rustc -vV`, which the tool records, refusing a `rustc` that lacks one, and `rustc_identity` reads as `null` where a line is absent. The record's member `recipe` is the SHA-256 of `provision.sh`, so a change of the recipe's text selects a fresh cache entry and a new record. The GenMC lane's cache key digests `record.rs` beside the recipe and its patches, so a change of the record's writer selects both as well. |
| `crates/kestrike-tools/src/hardware_lane/defects.rs` | `crates/kestrike/src/bind/group_hardware_tests.rs` | The names of the two events by which a hardware release case shows the record it released: `RELEASED_RECORDS` of the Rust module, `mappings-selected` and `mappings-released`, and the two lines of `a_device_only_holder_refuses_release` in the case's file that print `observe: mappings-selected <digest>` and `observe: mappings-released <digest>`, each with the SHA-256 of a mappings record's bytes. The hardware lane relays such a line as an event of kind `observed` whose `name` is the word behind `observe: ` and whose `detail` is the rest of the line, and the lane's judge takes a release case's null end digest only under the lane's word `absent`, which the row of `crates/kestrike-tools/src/hardware_run/case.rs` below states, and with one event of each name of the list and of the recorded digest, among the receipt's own events and in the observer's log. `the_release_case_prints_one_line_for_each_name_the_judge_reads` of `crates/kestrike-tools/src/hardware_lane/defects_tests.rs` reads the case's file as source text and requires, for each name of the list, exactly one line outside the comments that prints `observe: `, that name and one value. The case holds the names alone: that the value is the digest of the record, and that the first line stands ahead of the release and the second behind it, is the editor's to keep. |
| `crates/kestrike-tools/src/hardware_lane/defects.rs` | `crates/kestrike-tools/src/hardware_run/case.rs` | The member by which the hardware lane says why its read behind a case gave no digest, and its words: `MAPPINGS_UNREAD` and `ABSENT` of the judge's module, `mappings_unread` and `absent`, and the texts `mappings_unread`, `absent`, `refused` and `failed` of the lane's module, which `case_body` writes into a case's entry where a reading stands ahead of the case and none behind it, and `after_case` into the case's exit event where the entry holds the member. The judge reads `absent` alone as a word: `released` takes a null end digest only under it, so each other word, and no member, is the defect; `case_defects` takes the recorded digest only with no member beside it; and `case_defect` of `crates/kestrike-tools/src/hardware_lane/judge/run_files.rs` holds the entry's member to the exit event's by the judge's constant. `a_release_case_credits_only_with_the_two_events_of_the_record_the_lane_read`, `a_release_the_lane_turned_down_behind_its_second_read_stays_refused_with_its_summary_rewritten`, `a_release_whose_path_holds_a_directory_behind_the_case_earns_no_credit` and `a_release_s_end_digest_set_to_the_recorded_one_beside_the_lane_s_word_earns_no_credit` of `crates/kestrike-tools/tests/hardware_run/ways_out.rs` run the lane and the judge over one receipt for `absent`, `refused` and `failed`; `a_word_of_the_read_behind_a_case_changed_in_the_receipt_alone_earns_no_credit` of `crates/kestrike-tools/tests/hardware_run/run_files.rs` reads the member the lane wrote into the exit event and runs the judge over receipts changed alone; and `a_case_of_the_release_state_directory_alone_may_end_with_no_mappings_file` of `crates/kestrike-tools/src/hardware_lane/defects_tests.rs` holds the judge's reading of the member's values. A name or a word changed in one of the two files alone fails the first of those cases: the judge then refuses a release that the lane found with no entry at its path. A member's name changed in the exit event alone fails the case of `run_files.rs`. The lane's module is built on Linux alone, so the judge imports nothing of it. |
| `crates/kestrike-tools/src/hardware_lane/defects.rs` | `crates/kestrike-tools/src/hardware_run/kill.rs` | The member `ended` of what the hardware lane stores of a kill, which the lane's writer and three readers each hold as the literal `ended`. `Lane::kill` of the lane's module writes the leader's status under it where its read just ahead of the SIGKILL's send found the leader ended beside a living member of the group: into the fields of the `killed` event, into the object with the member `unrecorded` that it stores where that event's append ends with an error that `failure` of `crates/kestrike-tools/src/hardware_run/lane.rs` takes and, under a lane with no observer log, into an object that holds the member alone, in the place of its null. Each reader takes a `killed` that holds the member as no kill at the declared point: `case_defects` of the judge's module gives the case the defect `was not killed at its declared point` among the case's defects in their order, `after_case` of `crates/kestrike-tools/src/hardware_run/case.rs` fails the role by those words where the entry holds no custody, as the role's first failure where no earlier one stands, and `killed_as_declared` of `crates/kestrike-tools/src/fis_controller/finish.rs` returns false, so the controller counts no declared kill there and reads the case by the exit it records. `a_kill_role_whose_leader_had_ended_ahead_of_the_lane_s_kill_is_failed` of `crates/kestrike-tools/src/hardware_run/case_tests.rs` runs the lane's kill and the lane's verdict over one entry, and `a_lane_with_no_observer_log_keeps_the_status_of_a_leader_that_ended_ahead_of_its_kill` of `crates/kestrike-tools/src/hardware_run/kill_tests.rs` holds the object that a lane with no observer log stores. `a_killed_role_without_its_kill_is_the_defect` of `crates/kestrike-tools/src/hardware_lane/defects_tests.rs` holds the pass to a recorded receipt whose `killed` event is given the member, and row 88 of `crates/kestrike-tools/src/fis_controller/finish_receipts.jsonl` and one receipt of `a_death_by_a_signal_goes_ahead_of_an_unread_result_and_the_lane_s_declared_kill_is_none` in `crates/kestrike-tools/tests/fis_controller/finish.rs` hold the controller's reading to that object. No case runs the lane's kill and the judge's pass over one receipt, and none runs the lane's kill and the controller's reading over one: the cases of those two readers spell the member in receipts of their own, so an editor of the member's name in one of the four files reads the other three. The lane's module is built on Linux alone, so the judge imports nothing of it. |
| `crates/kestrike-tools/src/hardware_lane/judge/run_files.rs` | `crates/kestrike-tools/src/hardware_host/facts.rs` | The byte budgets of the reads of a run's files: `RECEIPT_BYTES` (16 MiB), `LOG_BYTES` (64 MiB) and `TRANSCRIPT_BYTES` (64 MiB) in both. The host module's three bound the lane's reads of a case's transcripts and of a role's receipt, the observer's reads of its log and the fault controller's read of a receipt; the judge's three bound its reads of the same files beside a receipt. The judge's module is built on every target and the host module on Linux alone, and no new name leaves `crates/kestrike-tools/src/hardware_lane/mod.rs`, so neither module reads the other's constants. Each read refuses a longer file whole, the lane, the observer and the judge in words that name the file and the budget, the fault controller and a sweep as a receipt they cannot read; and a file that the lane took is one the judge takes only while the numbers agree. `a_file_of_a_run_past_the_judge_s_budget_is_a_defect_and_no_part_of_it_is_judged` of `crates/kestrike-tools/src/hardware_lane/judge_tests.rs` holds the judge's three to the host module's on Linux. |
| `crates/kestrike-tools/src/hardware_lane/judge/run_files.rs` | `crates/kestrike-tools/src/hardware_run/lane.rs` | The reading of an observation from a line of a case's transcripts: `observation` and `told` of the judge's reads, and `relay` of the lane, which relays each such line into the observer's log as an event of kind `observed`. Both read the standard output transcript and the standard error transcript, each apart and up to its last line feed, replace each invalid UTF-8 sequence, split the text by `Text::splitlines`, take a line that starts with `observe: ` and split the rest at its first space into the event's `name` and `detail`, a rest without a space being the whole `name` with an empty `detail`. The judge holds a release case's two lines in its transcripts by that reading and calls nothing of the lane, whose module is built on Linux alone. `an_observation_is_read_from_a_line_as_the_relay_reads_it` of `crates/kestrike-tools/src/hardware_lane/judge_tests.rs` holds the judge's reading of one line, and the release cases of `crates/kestrike-tools/tests/hardware_run/run_files.rs` run the lane's relay and the judge over the same transcripts. That the two read the same streams and cut them into the same lines is the editor's to keep. |
| `crates/kestrike-tools/src/hardware_lane/judge/run_files.rs` | `crates/kestrike-tools/src/hardware_run/role.rs` | The role's `end` event: `finish` of the lane's module appends at most one event of kind `end`, and none behind a fatal end, which returns ahead of the append, or in a role with no observer log: for a role that ran a case and has a run directory, behind the role's last case and behind its write of the receipt, as one line with its line feed, with the code it decided as `status`, 0 (`CREDITED`) for a role it credits then, and, as `last_exit`, the `ordinal` of the exit event that the receipt's last case records, where it records one, ahead of the custody status 4; `end_defect` of the judge's reads holds a receipt to the first such event of its episode, profile and role behind its last recorded case's exit event, on a line that a line feed ends, refuses a start event of the role between the two, asks that its `last_exit` and the `ordinal` of that exit event in the log be integers of one value, asks it for the integer 0 as its `status`, and asks that the recorded exit events stand in the receipt's order with no such event between two of them. The judge's module holds the kind, the member `status` and the 0 as literals and the member `last_exit` as its constant `LAST_EXIT`, the lane's module holds both members as literals, and the judge calls nothing of the lane, whose module is built on Linux alone. `a_role_the_lane_ended_on_a_signal_behind_its_last_case_stays_refused_with_its_summary_rewritten`, `a_receipt_whose_role_s_end_event_was_cut_from_the_observer_s_log_or_changed_there_is_refused` and `a_credited_role_s_end_event_names_its_last_exit_event_and_the_judge_holds_it_to_that` of `crates/kestrike-tools/tests/hardware_run/run_files.rs` run the lane's write and the judge's read over one log, for the statuses 5 and 0 and for the link: a member's name changed in one of the two files alone fails the last of them, since the judge then refuses the receipt of a whole run. That the lane appends the event behind its check of a recorded signal and behind its write of the receipt is held by three cases of `crates/kestrike-tools/src/hardware_run/role_tests.rs`, which stage through `finish` a signal recorded once the append has opened the log whose lock the case holds, an append that fails behind its whole line and a failed write of the receipt. An append that fails with no line under the code 0 sets the code that `finish` decides to 2 and leaves no event, and on each path the custody status and the output's write still decide how the role's process exits; an editor of `finish` who adds a decision behind the append reads the judge's rule. |
| `crates/kestrike-tools/src/hardware_run/case.rs` | `crates/kestrike/src/bind/group_hardware_tests.rs` | The variable under which the hardware lane hands a case the SHA-256 it recorded of the case's mappings file ahead of the case, `KESTRIKE_RECORD_SHA256`: `RECORD_SHA256` of the Rust module, which `case_body` sets for each case whose entry records a mappings file, and the line of `a_device_only_holder_refuses_release` in the case's file that reads it with `std::env::var`. The hardware case requires the variable, holds the digest of its own selection read to it ahead of any use of the device, and gives it to both of its releases as the digest they expect. `the_release_case_reads_the_record_s_digest_under_the_name_the_lane_sets` of `crates/kestrike-tools/src/hardware_run/case_tests.rs` reads the case's file as source text and requires exactly one line outside the comments that reads the variable under the module's name. That case holds the name alone: that the comparison stands ahead of the VFIO open and that both releases get the value is the editor's to keep, since no case on a worker runs the hardware case. The manifest check holds the same name as the text `KESTRIKE_RECORD_SHA256` in `LANE_SET` of `crates/kestrike-tools/src/hardware_lane/manifest.rs` and refuses a case or a role's `env` that names it; `a_case_that_names_the_record_digest_the_lane_sets_is_refused` of `crates/kestrike-tools/src/hardware_lane/manifest_tests.rs` holds the check to that text, and `the_manifest_check_refuses_the_name_under_which_the_lane_sets_the_record_s_digest` of `crates/kestrike-tools/src/hardware_run/case_tests.rs` compares the list with the module's constant: it hands the check the committed manifest with `RECORD_SHA256` among the inputs of the release case and requires the refusal that names it. |
| `crates/kestrike-tools/src/hardware_run/supervise.rs` | `crates/kestrike/src/storage/device/spdk/connect.rs` | The words that end the line of a custody notice, `custody stays held until the host is contained`: `NOTICE_END` of the Rust module, and the format text of `noticed` in the cache crate's file, `"kestrike: {why}; custody stays held until the host is contained\n{ENDS}"`, which each attempt of a park through `hold` or `hold_once` of that file writes, whatever the park's cause. On the turn a role's kill point falls due, `watched` of the Rust module reads, through `withheld`, the case's standard output and its standard error, the lines of each apart, for a line that ends with those words. It reads them once, ahead of the kill marker's write. Where such a line stands at that read, the hardware lane withholds the kill: the entry's `stop` reads `kill withheld: the case's output holds a custody notice`, the role fails with that sentence behind the case's id, and the case takes the lane's close, which sends SIGKILL only behind a containment that the controller acknowledged. Where a stream gave no text at that read and the other holds no such line, the lane withholds the kill as well, under `kill withheld: the case's output cannot be read`. A notice written behind that read does not withhold the kill, and the lane reads no other sign, so an owner that has met a fault and has not yet written its notice is killed. The lane reads no cause: the three notices of the hardware runner (`stopped_or_held` of `crates/kestrike/src/net/ena_hardware_tests.rs`) and the notices of the cache crate's file end alike, and a notice of two lines of cause carries the words at the end of its second line. `the_park_ends_its_notice_s_line_with_the_words_the_kill_point_reads` of `crates/kestrike-tools/src/hardware_run/supervise_tests.rs` reads the cache crate's file as source text and requires exactly one line outside the comments that holds that format text with the module's words. That case holds the words alone: that a park which keeps a device goes through `hold` or `hold_once`, and that its stream is one of the two files the lane gave the case, is the editor's to keep, since no case on a worker runs a park of the cache crate under the lane. A park of the cache crate behind a stop that is not shown that goes through neither writes no such line, so the lane does not read it and kills its process at a kill point as it kills a case that serves. A search of `crates/kestrike/` for `thread::park()` and for a loop of sleeps finds these: the lost channel of `crates/kestrike/src/native/containment.rs`, which parks its callers with no line printed, and behind it a thread that joins a watchdog whose worker stands in that park (`Watchdog::drop` and `Rearmable::disarm` of `crates/kestrike/src/native/watchdog.rs`); the stop-fault case of `crates/kestrike/src/storage/device/spdk/hardware_tests.rs`, which prints an `observe: ` line and parks; the non-holder of `crates/kestrike/src/storage/device/spdk/hardware_tests/pair/non_holder.rs`, which prints a `non-holder waiting: ` line where its run waits for a kill and a `non-holder held: ` line where its stop stayed unproven, and then sleeps for good; `stay` of `crates/kestrike/benches/end_to_end/program.rs`, which writes the end-to-end program's own sentence and parks, and the arm of that program's `main` behind an unwind, which parks with no line of its own; and `parked` of `crates/kestrike/src/storage/device/spdk/hardware_tests/cell/holds.rs` and of `crates/kestrike/src/storage/device/spdk/hardware_tests/gated/instants.rs`, the hold of a fixture owner that runs as a unit, which parks behind the lodging of its record and prints no line of its own. The search's other lines are waits that end, helper threads, the text of two documentation examples and the stand-ins of cases that run with no device. No role runs one of the named parks to a kill point. A kill point stands only behind the readiness line of a role that declares `kill`, and the committed manifest holds one such role. Its case, `net::host_pair_tests::the_owner_serves_the_volume`, waits for good in `hold` alone: its runner (`stopped_or_held`) and its driver park through `hold`, and the supervisor it hands its start panics where it is asked to contain. The manifest's two cases that build the lost channel's supervisor, and the stop-fault case, stand under roles with no `kill`. The end-to-end program is a child of a case whose role has none, and its error stream is a file of that case's directory, which the lane does not read. The non-holder and the unit holds are the cell's: their device cases have the registry class `cell-privileged`, and the hold of `cell/holds.rs` runs as well in the cell's program `kestrike-measure`. A role names cases of the registry's class `hardware-privileged` alone, which the lane's registry check (`registry_rows` of `crates/kestrike-tools/src/hardware_lane/registry.rs`) holds ahead of any case, so no role runs one of them. The rule that keeps it so: a role of the manifest `scripts/hardware-profiles.json` declares `kill` only over a case whose every park behind a stop that is not shown goes through `hold` or `hold_once`. The manifest check holds that rule: `check_role` of `crates/kestrike-tools/src/hardware_lane/manifest.rs` refuses a role that declares `kill` over a case that its table `KILL_PARKS` names in no row. A row holds the case's full name and one sentence, from a read of the case's source, of what the case parks through, and the table's one row names `net::host_pair_tests::the_owner_serves_the_volume`. `the_row_of_a_kill_role_s_case_stands_on_a_reading_of_the_case_s_source` of `crates/kestrike-tools/src/hardware_lane/manifest_tests.rs` reads that case's function and its runner as source text and fails for a row it has no reading for. That case holds the runner, the supervisor and the park's name: a park added in a function that the case's body or the runner calls stays the editor's to find. Of the lines that step 4 of `docs/runbooks/failover/RB-bind-volume.md` counts as a custody notice the lane reads this ending alone: it reads neither the second line of a park's notice, nor a refused attach's line that a failed write cut short, nor the line of a lab build of `kestrike-owner`, nor the soak's line of its park's act. |
| `crates/kestrike-tools/src/hook/table.rs` | `crates/kestrike-tools/src/verify_receipts/admit.rs` | `selection_input` lists the changed-path triggers for `select-tests check` and `verify-receipts admit`; the [pre-push guide](ci.md#pre-push-checks) lists these paths and the separate ignore-change rule. The hook groups paths in `SELECTION_INPUTS`, `SELECTION_PATTERN`, `ADMISSION_MODULES`, `CENSUS_DIRS`, `CENSUS_READS` and its prefixes. Under `tla/`, the entire subtree selects; under `quint/`, direct `.qnt` children select. Admission also reads regression and history sources selected by the inventory and intake register. The tests `each_admission_input_runs_its_checks`, `each_module_the_admission_reads_in_its_own_process_runs_the_admission` and `the_quint_runner_s_library_and_models_select_the_admission` verify selection. When admission gains a fixed input or in-process module, check its selection rule and update the selection cases and guide; the cases exercise the hook rather than tracing the verifier’s reads. The admission's pointer rule (`crates/kestrike-tools/src/verify_receipts/pointer.rs`) has one fixed input, the list of ledgers `verification/ledgers.txt`, and reads each ledger that the list or a `--ledger` argument names with the files that ledger's entries name. The hook's table, a frozen path, and the workflow name neither the list nor a ledger: no change to the list or to a ledger alone starts the admission in the hook, and the hosted admission step reads the listed ledgers at every pull request and every push to `main`. The table names neither of the two operator contracts that the comparison with a base reads (`NUMBERED` of `crates/kestrike-tools/src/verify_receipts/contract.rs`): a change to one of them alone starts no admission in the hook either. The rule opens a working-tree file through `open_beneath` of `crates/kestrike-tools/src/readiness/`, in its own process, and reads the Quint runner's listing of its cases and the lane's blocked cases, both of which the admission reads already. The comparison of standing credit uses one in-process module, the chaos contract's list reader `yaml_list` of `crates/kestrike-tools/src/chaos_contract/`, with which the rule reads a project file's `frozen_paths`; the rule calls the reader as it stands, and a change to it starts no admission in the hook. The same holds of `blob_id` of `crates/kestrike-tools/src/red_green/tree.rs`, by which the frozen comparison holds a file to its entry's id. |
| `crates/kestrike-tools/src/hook/table.rs` | `docs/agents/ci.md` | The checks of the pre-push hook that the landing gate's suite does not run: the rows of `ORDER` in the Rust module whose command is no `cargo test` of a package of the workspace, and the rows of the table under [A landing gate outside the workflow](ci.md#a-landing-gate-outside-the-workflow) whose Cover cell holds such a command as a code span, alone or with options behind it, beside the table's words for a command the gate runs at each landing, `every landing` or `At each landing run`, or for an entry it does not run yet, `Not run by the gate today` or `Not run at a landing today`. `each_row_outside_the_suite_stands_in_the_table_of_the_landing_gate` of `crates/kestrike-tools/src/hook_tests.rs` reads both and fails for each row of `ORDER` that no such cell names, by its check and its command. The case holds no cell to the gate's own list of commands, which stands outside the tree, and it passes a cell whose command has left `ORDER`: an editor who takes a row out of the hook's table reads the guide's table for it. |
| `crates/kestrike-tools/src/judge_quint/command.rs` | `crates/kestrike-tools/src/verify_receipts/checker.rs` | The two words of the tool `judge-quint` the receipt verifier starts for the job `quint`, each from its own image through `bounded-start` under the limit its caller holds, crediting exit 0 with an empty standard error alone: `derive --evidence=<directory>`, with `--revision=<revision>` for a given revision, in `derive_checker_receipt`, whose one line is a JSON object with the members `report` and `receipt`, for an aggregate run, the join's run handed to the tool as `GITHUB_RUN_ID` and `GITHUB_RUN_ATTEMPT` with `QUINT_HOST_RUN` removed; direct credit uses the caller's run environment; and `model-files` in `checker_inputs`, one repository path a line, each line ended by a line feed, which `model_files` of the tool's module writes and `repository_paths` of the verifier's module reads. The verifier refuses, with `judge-quint model-files printed <text>, which is no list of repository paths`, an output with no final line feed, a line that stands twice, and a line that is blank, absolute or holds an empty, `.` or `..` component, and joins each path to the checkout's top. `the_quint_lane_binds_each_path_the_built_judge_lists` of `crates/kestrike-tools/tests/verify_receipts_starts.rs` holds the pair for `model-files` on the built binary. Every other end of a start is the verifier's `Crash`. |
| `crates/kestrike-tools/src/judge_tlc/command.rs` | `crates/kestrike-tools/src/verify_receipts/checker.rs` | The words of the tool `judge-tlc` the receipt verifier starts for the job `tlc`, each from its own image through `bounded-start --seconds 60 --bytes 67108864` (`TLC` of the verifier's module), crediting exit 0 with an empty standard error and one JSON document alone: `derive --evidence=<directory> --revision=<revision> --profile=<module>` in `derive_checker_receipt`, whose one line is a JSON object with the members `report` and `receipt` (the tool writes it with sorted keys and one line feed, exit 0 whatever the report's code, the judgment away from the lane's host), with the text `None` for a revision the caller does not give, since the word needs the option; and `profile-cases --profile=<module>` in `CheckerJudges::names`, one JSON array of the case names in name order. For the files a TLC receipt binds the verifier calls `judge_tlc::model_files`, the function behind the word `model-files`, in its own process. Every other end of a start is the verifier's `Crash`. |
| `crates/kestrike-tools/src/judge_tlc/run.rs` | `scripts/rust-lane.sh` | The runner command the `tlc` lane writes into `tlc.argv`, one word a line: `bash scripts/tool.sh tla-check --jar <jar> --workers <workers> --tier <profile> --output <output>`, the jar and the output recorded resolved, which `command_rules` rebuilds from the identity record and the registry's `workers` and compares the fixed words literally, the interpreter by its `bash` basename, and the jar and output under the host or off-host path rules; and the files `tlc.exit`, `tlc.txt` and `results.json` the lane leaves beside it. |
| `crates/kestrike-tools/src/kani/command.rs` | `crates/kestrike-tools/src/verify_receipts/checker.rs` | The documents the receipt verifier reads from the tool `judge-kani`, started from its own image through `bounded-start`: `profiles`, one JSON object that maps each of the two profiles to its list of harness names, then a line feed; `cases --profile <module>` and `evidence-files --profile <module>`, one name a line, each line ended by a line feed; `committed --evidence <dir>`, one JSON array of the committed paths below the checkout's top, then a line feed; and `derive --evidence <dir> --revision <revision> --profile <module>`, one JSON object with the members `report` and `receipt`, judged away from the lane's host. The verifier takes a start that exits 0 with nothing on standard error and reports every other end as a crash. |
| `crates/kestrike-tools/src/kani/declaration.rs` | `crates/kestrike-tools/tests/rust_lane_checkers/kani/fixture.rs` | The batch plan and its evidence names: `batches` and `batch_files` in the Rust module, `harnesses` and `planned` in the case file. The fixture expands harness names from the declaration, sorts the selected names, and starts a new batch when the next harness's weight exceeds the remaining budget. A single batch uses unnumbered evidence names; multiple batches use names indexed from one. `the_kani_lane_runs_each_batch_in_order_in_its_own_process_and_records_it` compares the plan and evidence names with the lane's actual invocations and records. |
| `crates/kestrike-tools/src/orderings/built.rs` | `scripts/rust-lane.sh` | Which dependency file of the kernel crate's library stands for a build outside `cfg(test)`. The two rules differ on purpose, and an editor of one reads the other before feeding one side's file to the other. `verus` of the lane script runs `"${STABLE_CARGO[@]}" check --locked -p kestrike --lib --message-format=json-render-diagnostics` and starts `lane-read check-record` on its output, which takes the artifact messages of the library whose profile is no test, requires one file name among theirs that ends in `.rmeta`, and prints the `.d` file beside that `.rmeta`, which the lane copies as `cargo.d`: a file whose rules name the `.d` and a `.rmeta`. The lane script copies the file's bytes and reads no path of it; the tool `judge-verus` reads them. The Rust module takes a file by its own rules, one whose output is named `libkestrike-<hex>.rlib`, which a build of the library writes into the same `deps` directory and a check does not, so `Record::read` refuses the lane's `cargo.d` as it refuses the `.d` file of a test build. `workspace` of the lane script holds the Rust module's rule and passes its file to that module: its `build` step runs `"${built[@]}" --message-format=json-render-diagnostics`, and the lane starts `lane-read build-record` on its output, which takes the artifact messages of the library whose profile is no test, requires one file name among theirs that ends in `.rlib` and prints the `.d` file beside that `.rlib` (`library_record` of `crates/kestrike-tools/src/tools/lane_read/built.rs` holds both words' rule); the lane copies that file into its evidence with the file's time kept, and gives the copy's path to the suite's run as `WEAKEN_BUILD_RECORD`. The case of `crates/kestrike-tools/tests/weaken_orderings/check.rs` that runs the check on the checkout passes that path as `--record`, so `Record::read` reads a file with a rule for `libkestrike-<hex>.rlib` and compares the sources' times with the time rustc left. The variable's name stands in both files, and `the_workspace_suite_runs_through_the_peak_runner_and_holds_the_library_to_its_bound` of `crates/kestrike-tools/tests/rust_lane_build.rs` holds the lane's word to the case's constant. |
| `crates/kestrike-tools/src/orderings/verdicts.rs` | `crates/kestrike-tools/tests/rust_lane_checkers/genmc.rs` | The Cargo status line of a GenMC case build that compiled the kernel package, `^\s*(?:Checking\|Compiling) genmc-kernels v`: `GENMC_REBUILT` in the Rust module and `REBUILT`, which `a_genmc_case_list_runs_only_its_cases_and_leaves_no_receipt` reads, in the case file. |
| `crates/kestrike-tools/src/ownership.rs` | `crates/kestrike-tools/src/hardware_host/observer.rs`, with `crates/kestrike-tools/src/hardware_host/marker.rs`, `crates/kestrike-tools/src/hardware_host/reservation.rs`, `crates/kestrike-tools/src/fis_controller/mappings.rs`, `crates/kestrike-tools/src/test_run/supervise.rs` and `crates/kestrike-tools/src/fis_controller/run.rs` | The open of a run's file that does not wait. `open_regular` of the first module looks the path up, opens what the lookup finds to be a regular file with `O_NONBLOCK` and `O_NOCTTY`, so the open of a FIFO waits for no other end, the open of a file on which another process holds a lease waits for no holder, and a terminal does not become the controlling terminal, and gives the file only where the opened descriptor names a regular file. The flags end those two waits and set no deadline on a filesystem's or a device driver's own open; what stands at the name is read from the descriptor, behind the open. The hardware lane's reads of a run's files go through it and keep their own words for what it gives: the host module's reader and `past` of the relay, `regular` of the judge's reads, `regular_closed` and `receipt_line` of the fault controller's end, `evidence_file` and the assignments file's open of the lane, `regular_bytes` of the launch, `marker_bytes` of the custody census, which reads through the host module's reader within a bound, and `digested` of the build and `read` of the steps' outputs in the run's module. Two reads of a run's record outside the lane's modules go through it as well, by one function: `record` of `crates/kestrike-tools/src/red_green/evidence.rs` reads a leg's `artifact.json` for `red-green`, and `executable` of `crates/kestrike-tools/src/tools/lane_quarantine/lane.rs` reads the record a quarantine row's run names through that function. Six opens hold the same rule in flags and a look at the descriptor of their own. Three open for a read or by their caller's options: `Log::open` of the observer and `opened` of the custody marker, which add `O_NOFOLLOW` and give their own errors, and `read_closing` of the controller's mappings reader, whose error is the open's own with its number and the path. Two open for a write, which the first module does not: `output` of the run's supervision, through which `truncated` makes a step's two outputs and a case's two transcripts and `Run::save` writes `artifact.json`, and `open_case_log` of the controller's run; with `O_NONBLOCK` on an open for writing, a FIFO with no reader at the name fails the open at once, and both add `O_NOFOLLOW`, which refuses a link there. One opens for reading and writing: `lock_file` of the host reservation, the open of `fis.lock`, which keeps `O_NOFOLLOW` and the open's own error; such an open takes a FIFO with no other end, which the look at the descriptor refuses, and with `O_NONBLOCK` a lease that another process holds on the file, a read lease or a write lease, fails the open at once. `output` opens one path with no `O_NOFOLLOW`: `/proc/self/fd/<number>`, the path of one of the descriptors this process holds, which the row judge of `crates/kestrike-tools/src/verify_receipts/row_workspace.rs` hands it for a file it made itself. That path is the kernel's link to the file the descriptor names, and what it opens is held to a regular file as for every path. The kernel's listing of this process's descriptors holds the descriptors this process holds, whether it opened, inherited or received them, and nothing written into a run's directory puts an entry there; `own_descriptor` reads the spelling and no descriptor, and every other spelling of a descriptor's path, `/dev/fd/<number>` and `/proc/<pid>/fd/<number>` among them, keeps `O_NOFOLLOW` on its last component. `an_output_at_the_path_of_this_process_s_own_descriptor_is_the_file_the_descriptor_names` of `crates/kestrike-tools/src/test_run/supervise_tests.rs` holds it: the descriptor given for that spelling carries `O_NONBLOCK`, and a link at a name and the two other spellings are refused with the file's bytes kept. The first module stands under a frozen path and gives one answer for every path that holds no entry, so the six do not go through it. `waits_for_no_end` of `crates/kestrike-tools/src/hardware_host/within_tests.rs` states the rule once: beside a FIFO with no other end the open returns inside the bound and gives no file, a directory gives no file, and a regular file gives the file. `the_shared_opener_waits_for_no_end_and_gives_a_regular_file_alone` of that file, `the_log_s_open_waits_for_no_end_and_gives_a_regular_file_alone` of `crates/kestrike-tools/src/hardware_host/observer_tests.rs`, `the_marker_s_open_waits_for_no_end_and_gives_a_regular_file_alone` of `crates/kestrike-tools/src/hardware_host/marker_tests.rs`, `the_mappings_file_s_read_waits_for_no_end_and_reads_a_regular_file_alone` of `crates/kestrike-tools/src/fis_controller/mappings_tests.rs`, `the_lock_s_open_waits_for_no_end_and_gives_a_regular_file_alone` of `crates/kestrike-tools/src/hardware_host/reservation_tests.rs` and `the_open_of_an_output_file_waits_for_no_end_and_gives_a_regular_file_alone` of `crates/kestrike-tools/src/test_run/supervise_tests.rs` call it for the first module's opener and for five of the six. The sixth, `open_case_log`, stands behind a whole run and is held by a case of its own, `a_fifo_at_the_case_log_s_name_is_refused_with_no_wait_and_starts_no_case` of `crates/kestrike-tools/tests/fis_controller/run.rs`, to a FIFO with no reader and to one with a reader. `a_terminal_at_the_mappings_path_does_not_become_the_controlling_terminal` of the mappings cases holds `read_closing` to `O_NOCTTY`. An editor who changes the rule in one of these opens changes it in each, and an open of a run's file that joins them gets a case that calls the helper. |
| `crates/kestrike-tools/src/peak_rss/run.rs` | `crates/kestrike/src/own_peak.rs` | The hand-off of a test executable's own peak resident memory: the runner names an empty file of mode 0600, `own` in a directory of mode 0700 that it made, in `PEAK_RSS_OWN` and its own process ID, in decimal, in `PEAK_RSS_RUNNER` (`OWN` and `RUNNER` of the Rust module), and an executable whose parent is that process writes the `ru_maxrss` of `getrusage(RUSAGE_SELF)`, in KiB, as decimal digits and one line feed to that file from an exit handler (`arrange` and `write_own` of the kernel crate's module, which holds the two names as literals). `own_peak` of the runner reads 1 to 19 digits and a line feed as a figure and an empty file as none, and gives none for every other content behind one line on standard error. `own_peak_tests::only_a_child_of_the_named_runner_writes_its_peak_and_the_kernel_s_mark_bounds_it` of the kernel crate holds the writer to the two names and the form, and the cases of `peak_rss::runs` and `peak_rss::start` in the tools crate hold the runner to them with stand-in writers. No case starts a kernel test executable through the runner: the `workspace` lane's suite does, and `peak_bound` fails that lane where the two files part. |
| `crates/kestrike-tools/src/plants/judge.rs` | `scripts/rust-lane.sh` | The call of the judge behind a plant run: `plants` of the lane script starts `bash scripts/tool.sh plant-runner judge --score=<evidence>/score.json --work=<work> --summary=<summary> --runner-exit=<code> --workers=<workers>` and one `--plant=<id>` for each plant named to the lane, each option joined to its value, and `TABLE` of the Rust module reads those six options. The lane takes `<work>` from the first line of the runner's standard error that starts with `work: `, the line `run` of `crates/kestrike-tools/src/tools/plant_runner/runner.rs` writes once the checks pass and ahead of every progress line, and passes an empty `--work` where no line starts so; the judge then refuses the score with `the run named no work directory, so no record of a proof rerun is read`. The lane reads the judge's exit and standard output: exit 0 credits the run, and any other exit fails the lane with `the plant score is not credited: ` and the judge's one line, or `the judge read no score it could judge; see score.json` where the judge printed nothing, as it does at exit 2. The runner writes the work directory's path into that line as text, so a path that holds a line feed or bytes outside UTF-8 reaches the judge altered, and the lane is red for a run in such a directory. `crates/kestrike-tools/tests/rust_lane_plants/` holds the lane's words of the call against a stand-in of the judge, and `crates/kestrike-tools/tests/plant_runner/judged.rs` holds the judge's reading of them; no test starts the lane with the tool's judge. |
| `crates/kestrike-tools/src/plants/roots.rs` | `scripts/rust-lane.sh` | The call of the tool behind the selection rule and the form of its answer: `named` of the lane script's `plants_due` starts `bash scripts/tool.sh plant-runner roots --cargo=<path> <tree> crates/kestrike` from the checkout's top with the null device as its standard input, where `<path>` is what `rustup which --toolchain "$STABLE" cargo` printed in `plants_due` or the empty word, reads the standard output as one JSON object where the tool exits 0, and takes every other exit as no answer for the tree; `target_roots` of the Rust module reads the option and those two arguments, answers for no tree where the path is empty, and prints that object, each test target's name with the list of its root, relative to the tree, and whether a walk starts there, which `place` of the lane script reads as the pair of `root` and `sound`. The crate's path stands in the lane script alone, as `library`. The cases of `crates/kestrike-tools/tests/plants_due.rs` start the lane over a stand-in launcher that starts the tool, so they hold the two sides together, and `crates/kestrike-tools/tests/plant_runner/roots.rs` holds the tool's line for each spelling of a manifest. |
| `crates/kestrike-tools/src/plants/suspects.rs` | `crates/campaign-supervisor/src/campaign/seeds.rs` | The form of a suspect's key, which `test_source_panic` reads for a panic as the text behind `panic: ` up to its first `:`, where the supervisor cuts a panic's claim at its first `: `: the class, `: ` and, for a panic, the text ahead of the first `: ` of its claim. `caught` of `crates/kestrike/src/sim/unwind.rs` writes the claim: `file:line:column` from the location its hook's `location` recorded, or `an unknown location` where no recorded panic matches. The supervisor keeps the longest character prefix of the class-and-identity key within its 256-byte `KEY_BOUND` budget. It charges six bytes for U+0000 through U+001F, two for a quote or backslash, and the UTF-8 width otherwise. A profile's keys past its 256th are `other` (`KEYS`; `OTHER` of `crates/kestrike-tools/src/plants/status.rs` reads the same word). The class words of a suspect: `violation` and `panic`, the two that can catch (`CATCH_CLASSES`; `test_source_panic` keeps a panic in a test source from catching), and `replay differs` (`REPLAY_DIFFERS`). The case `each_class_word_stands_as_the_literal_by_which_the_supervisor_makes_its_class` of `crates/kestrike-tools/src/plants/suspects_tests.rs` reads the supervisor's file as source text with the tools crate's token reader and holds each of the three words to the literal by which that file makes its class, at four arms. In the one `fn ending`, the arm `Some(Run::Panicked(_))` returns `Ending::Suspect("panic".into())`, which the case holds to `PANIC`, and the arm `Outcome::Violation` returns `Ending::Suspect("violation".into())`, the other word of `CATCH_CLASSES`, whose order is free. In the one `fn compared`, the arm `Some(replayed)` returns `Some((.., Some(replayed)))` and the arm `None` returns `Some((.., Some(Block { code: Some(code), ..Block::default() })))`, each headed by the string literal, cooked or raw, of `REPLAY_DIFFERS`; the case holds the tokens of each inner `Some(..)` to those, one trailing comma apart. The file holds the words `fn ending` and `fn compared` once each, a macro's input included: `fn ending` directly in a group at file scope whose item starts with `impl`, and `fn compared` at file scope. The case refuses a function whose first brace group behind its name, or a group around its name, holds the input of a macro, and a function with a square group that starts with `cfg` or `cfg_attr` on it or inside its body, and it refuses either function where an inner attribute `#![..]` of the file starts with `cfg` or `cfg_attr`, a raw `r#cfg` included, and `fn ending` where such an attribute stands in the `impl` block that holds it. The case reads the supervisor's file alone, so a `cfg` on the `mod` item that declares the file stays the editor's to read. An arm read without a leading `return` stands in a match that the case reads as ending its function: by its tokens the match is the function's last expression, or the whole result of an arm of such a match. The case refuses an arm, read with a leading `return` or without one, where a group on the path from the arm's match up to the function's body has a `\|`, an `async` or an `fn` ahead of it in its own statement, as the body of a closure, of an `async` block or of a nested `fn` has, or holds the input of a macro. That rule also refuses two forms whose `return` does leave the function: a statement with a binary `\|` ahead of a group on the arm's path, and a comma list whose earlier element holds a closure. The case refuses an arm that is absent from its function or stands twice in it, a result of another form and another word. It also counts the string literals of the three words in each function: `fn ending` holds each of the two catch words once and the word of `REPLAY_DIFFERS` at no place, and `fn compared` holds the word of `REPLAY_DIFFERS` twice and neither catch word, so the case refuses another place of either function that writes one of the three words as one string literal. The count compares a literal's source text, so the case refuses a cooked string literal of either function that holds an escape other than `\n`, `\r`, `\t`, `\0`, `\\`, `\'` and `\"`. The case reads string literals as the file writes them and the named arms of the two functions: it does not hold a class word built from pieces or from a byte string, an arm with a guard ahead of a read arm, or a disabled twin of a function under a raw identifier. Inside either function the digest below fails such an edit; a twin outside both items changes no digest. The case also holds each of the two functions to a digest that `DIGESTS` of the cases' file records: the SHA-256 of the function's item as the token reader's words, each behind its length in bytes, and of the place of each sign token that the next sign token follows with no byte between them. The item runs from the first token behind the last brace group or `;` ahead of the first brace group behind the function's name, which the case reads as the body, to that group's closing brace: the doc comments and attributes ahead of the `fn`, the signature and the body. Where a `>` or a `,` follows that group, as one follows a braced const argument, the case refuses the function and prints no digest, so that form reaches no record. Where no brace group or `;` stands ahead of the function in its group, the item starts at the group's first token and holds the group's inner attributes and inner doc comments. The case reads each CRLF as a line feed for the digest. An edit of white space or of a plain comment keeps a digest where it keeps the item's words and the pairs of sign tokens that stand together; every other edit of either item changes its digest, the text of a doc comment included. Where the case finds a function's declaration as this row states it and the item's digest differs from its record, the case fails with the function's name and the item's digest; it fails the same way where `DIGESTS` holds no record of a function or two of one, and it fails where `DIGESTS` holds a record of another function. The reader's rules pass forms in which a function returns another class than the case reads: an operator ahead of a match with a braced scrutinee, an arm written in the tokens of an attribute other than `cfg` and `cfg_attr`, an attribute macro on the function, and a const argument's brace group in the return type, which the reader takes for the body. The digest fails each of them: the last by its refusal of a braced const argument, the others until a new digest is recorded. A matching digest shows that an item's tokens are the recorded ones. Neither it nor the reader's pass shows which expression gives a function its result, so that reading is the editor's. The editor reads the rules of this row against the function as it now stands, the expression that gives the function's result included, brings the reader's rows to it where the pairing changed, and only then records the printed digest. The digest holds the tokens of the two items and nothing outside them: an inner attribute of the file or of the `impl` block that stands outside the item, an item the functions call, an impl that gives one of their operators its meaning and the definition of a macro they call change no digest; of those, the case's reader refuses an inner `cfg` or `cfg_attr` of the file and of the `impl` block of `fn ending`. A change of a word on either side fails the case, which names the word, both files and this row; the refusal of an escape names the function, the line, both files and this row. The case `a_word_or_a_form_changed_at_one_producing_arm_fails_the_class_word_reading` beside it plants such changes in copies of the supervisor's text, each at a text that stands there once. In such copies the case `each_clause_of_the_statement_rule_decides_whether_a_return_leaves_its_function` plants the forms of the rule for a group on an arm's path, and the case `a_watched_function_behind_a_macro_or_a_nested_fn_fails_the_class_word_reading` plants a watched function behind a macro's input, outside its place or under a `cfg`, an inner `cfg` or `cfg_attr` of the file or in the `impl` block of `fn ending`, and an arm without `return` inside a nested `fn`. The case `an_edit_of_a_watched_function_s_tokens_changes_the_digest_of_that_function_alone` plants edits that the reader's rules pass: white space, plain comments, a CRLF on a doc line and an item planted ahead of a function or behind one keep both digests, and a changed token of one function changes that function's digest alone. It also plants a braced const argument in each function's signature and reads the digest's refusal. After a change of either file, run `cargo test -p kestrike-tools --lib -- plants::suspects` on a Linux host and read the `ok` line of each of the five cases: the `plants` module is built on Linux alone, and on another host the command selects none of the five. The `workspace` job runs the five among the crate's cases once its workflow is enabled. An edit that changes a word in either file changes its constant in the tools crate (`CATCH_CLASSES`, `PANIC` or `REPLAY_DIFFERS`), for `panic` also the prefix `panic: ` that `test_source_panic` strips, and the words where the run's rules in `crates/kestrike-tools/src/plants/help.md` state them; an edit of a word in the supervisor's file also changes its function's record in `DIGESTS`. `violation` and `panic` are also the serialized `FindingKind` labels of `crates/campaign-supervisor/src/record/finding.rs`: `finding_of` of `crates/kestrike-tools/src/plants/suspects.rs` confirms a suspect by a finding whose `kind` equals the suspect's class, and `shown` of the supervisor's file compares both words again. The case reads neither, so a change of `violation` or `panic` also needs a review of those comparisons and of the findings already stored. |
| `crates/kestrike-tools/src/qualified_envelope/records.rs` | `crates/spdk-sys/native/select.rs` | Which lines of an install record are its controlled build's lineage: a line that starts with one of `Source: ` and `Patches: `, which `LINEAGE_LINE` of the Rust module matches at a line's start and which `LINEAGE` of `crates/spdk-sys/native/select.rs` holds as prefixes. `crates/spdk-sys/native/install.sh` writes the two lines into the record. `lineage` of the Rust module takes a record that holds such a line as one with a lineage only where it holds each of the two once, with a value other than the empty one, `unrecorded` and `stale`, and names it by the SHA-256 of the record's bytes; it names a record with no such line `unrecorded` and refuses every other. `lineage` of `select.rs` holds the same rule and parses the values of the two lines. `LINEAGE_LINES` of `crates/kestrike-tools/src/verify_receipts/envelope.rs` holds the same two prefixes and the same rule, by which the receipt verifier names the same identity or gives a gap. Both files refuse a record with a line that starts with `Build inputs: `, `Compilers: `, `Configure: ` or `Archive: `, the lines of one build's measurement, which stay in the install's `build.txt`: `MEASUREMENT` of `select.rs` holds the four prefixes, `MEASUREMENT_LINE` of the Rust module matches them at a line's start, and `MEASUREMENT_LINES` of `crates/kestrike-tools/src/verify_receipts/envelope.rs` gives the receipt verifier a gap for such a record. The eleven recorded rows whose record holds such a line, and the three whose record holds one of the two lineage lines alone, stand in `OTHERWISE` of `crates/kestrike-tools/src/qualified_envelope/writer_tests.rs` with the module's refusal, and `a_lineage_needs_each_of_its_two_lines_once_and_refuses_a_line_of_a_measurement` of `crates/spdk-sys/src/select_tests.rs` holds the refusal of `select.rs`. The files share the rule for a line's start: a line starts at the record's start and behind a line feed or a carriage return. The Rust module reads `\r\n`, a lone `\r` and `\n` as line ends, and `select.rs` and the receipt verifier split at `\n` and at `\r`, so a prefix behind a lone `\r` opens a line in each. `record` of `crates/spdk-sys/native/install.sh` drops each line of the six prefixes from the record it writes again and refuses a record that holds one of them behind a carriage return. A change to the set of prefixes changes both files. |
| `crates/kestrike-tools/src/qualified_envelope/records.rs` | `scripts/rust-lane.sh` | The lineage identity of an install record: `native_identity` of `scripts/rust-lane.sh` sets `NATIVE_LINEAGE` to the SHA-256 of the record's bytes where `grep -oE` finds a `Source: ` or `Patches: ` field at a line's start and the fields it finds are the pinned `Source` line and the measured `Patches` line, once each, and to `unrecorded` where it finds none; it ends the lane at a record that holds a NUL byte, which the shell drops from what it reads, at any other set of such fields and at a read of the record that fails. `lineage` of the Rust module refuses a run whose `--lineage` is another value than that digest, or than `unrecorded` where no such line stands, and refuses a record that holds one of the two lines without the other, or one of them twice. `native_identity` ends the lane at a record with a line that starts with `Build inputs: `, `Compilers: `, `Configure: ` or `Archive: `, and `lineage` of the Rust module refuses such a record, so neither names it by a lineage. The two files share the two prefixes, the SHA-256 of the record's bytes and the rule for a line's start: the lane's patterns take a field at a line's start or behind a carriage return, `(^\|\r)`, and the Rust module starts a line behind `\n`, `\r\n` and a lone `\r`. The lane passes `NATIVE_LINEAGE` as the run's lineage, so the two definitions change together. |
| `crates/kestrike-tools/src/quint_check/run.rs` | `crates/kestrike/src/net/q1_replay_tests.rs` | The variable `KESTRIKE_Q1_REPLAY_SPEC`, which gives the session replay's test the instance that both of its batches read: `REPLAY_SPEC` in the first file, which `replay_environment` sets to the case's staged `replay.qnt`, and `SPEC` in the second, which the test reads. A name that differs between the two leaves the test, under the runner, on the checkout's file or on what its own name inherits, and the record then holds the digests of two files that Quint did not read. A changed name in the first file alone fails the runner's case; one in the second alone fails no test. `each_batch_of_the_session_replay_reads_the_staged_pair_that_its_record_digests` of `crates/kestrike-tools/src/quint_check/run_session_tests.rs` holds the runner's side with a stand-in for the test, and `the_generated_replay_reads_the_given_pair_or_fails_and_the_checkout_s_file_by_default` of the second file holds the test's choice from a given value. |
| `crates/kestrike-tools/src/scan_barriers/command.rs` | `scripts/rust-lane.sh` | The four calls of the lane `barriers` and what it reads of them: `limits` (its lines, into the step summary), `select --cargo-json FILE` (the one line it prints, the executable the lane runs and scans, and a nonzero exit as a failed lane), `identity --cargo-json FILE --target-features LIST --pins FILE --output FILE` (a nonzero exit as a failed lane) and `scan --executable PATH --output FILE --demangler CMD --identity FILE --extents FILE` (the exit, and the report's `credited`, `executable`, `sha256`, `reason`, each entry of `sites` with its `site`, `verdict`, `symbol`, `address`, `size`, `barriers`, `reason` and `calls`, and `identity` with `revision` and `ci`, which the lane's start of `lane-summary barriers` prints from the report: `barriers` of `crates/kestrike-tools/src/tools/lane_summary/scans.rs` reads those members). The cases of `crates/kestrike-tools/src/scan_barriers/command_tests.rs` hold the tool's side of the calls; no test holds the lane's words of them or joins the lane to the built tool. |
| `crates/kestrike-tools/src/selector/check.rs` | `scripts/rust-lane.sh` | The two forms of a lane line that names a documentation case. The step: `step`, a name, `deadline`, a limit, then `cargo`, `cargo "+$NAME"` or `"${NAME[@]}"`, where the script assigns the array once as a Cargo command up to its word `cargo`, then `test`, any plain words, `--doc` and words to the line's end, as the steps `lab-doc` and `doctests` stand. The entry: one quoted `FILE.rs - PATH:COUNT` a line, as `LAB_DOC_CASES` holds them. `documented` of the Rust module leaves a path of `host` or `storage` unread as a documentation case's name on a line of these forms alone, and its comment states each form whole. On a line of another form, `bash scripts/tool.sh select-tests check` judges the paths left after its comment and `--skip` rules. If `host::lab` from `lab-doc` or `LAB_DOC_CASES` reaches that judgment, the check refuses it unless the command it assigns selects a target that builds it or tests another package. The case `a_path_that_names_a_documentation_case_in_the_lane_script_is_no_name_a_lane_runs` of `crates/kestrike-tools/src/selector/check_tests.rs` holds the forms on lines of its own, and `the_doctest_step_names_exactly_the_packages_whose_sources_hold_a_compile_fail_block` of `crates/kestrike-tools/tests/rust_lane_text.rs` holds the line of the `doctests` step, which names no path. |
| `crates/kestrike-tools/src/selector/check.rs` | `scripts/rust-lane.sh` | Which part of an entry of `LITMUS_TESTS` the litmus step runs as a test: the entry's text ahead of its first space. `litmus` of the lane script hands `${entry%% *}` of each entry to the library's test executable under `--exact` and reads the rest as the loop's label. `first_field` of the Rust module gives the command of that run to a path that opens its entry and ends at the entry's end or ahead of a space, and `bash scripts/tool.sh select-tests check` refuses every other path of the list as one that no command explains. The case `a_declared_name_is_held_to_the_targets_of_the_command_that_runs_it` of `crates/kestrike-tools/src/selector/check_tests.rs` holds the module's side on entries of its own; no test holds the lane's words. |
| `crates/kestrike-tools/src/selector/check.rs` | `scripts/rust-lane.sh` | Which tests the command of a declared name runs by their `#[ignore]` attributes. `litmus` of the lane script passes `--ignored` ahead of the names of `LITMUS_TESTS`. `tsan` passes neither `--ignored` nor `--include-ignored`, to the run of `TSAN_FILTERS`, whose output has to hold the passing line of `TSAN_POSITIVE`, and to the run of `TSAN_CONTROL`. The last member of each row of `DECLARED` of the Rust module says the same, and `bash scripts/tool.sh select-tests check` refuses a name that its command runs no test of: a plain test in the litmus list, and an ignored one in the three others. The case `a_declared_name_is_held_to_the_targets_of_the_command_that_runs_it` of `crates/kestrike-tools/src/selector/check_tests.rs` holds the module's side. The cases `the_litmus_step_runs_each_loop_by_exact_id_and_reports_its_line` of `crates/kestrike-tools/tests/rust_lane_hosts.rs` and `the_tsan_step_runs_the_selection_then_requires_the_control_to_race` of `crates/kestrike-tools/tests/rust_lane_tsan.rs` hold the lane's words. |
| `crates/kestrike-tools/src/selector/check.rs` | `scripts/rust-lane.sh` | How many words the functions of the lane script take ahead of the command that they run: `step` and `judged` a name, and `deadline` a limit. `runs` of the Rust module takes a Cargo command behind these words, behind assignments and behind `env` with its operands, and `bash scripts/tool.sh select-tests check` refuses a test's name on a command behind any other word. The case `a_command_that_the_words_ahead_of_it_do_not_run_answers_for_no_keeper` of `crates/kestrike-tools/src/selector/check_tests.rs` holds the module's side; no test holds the pair. |
| `crates/kestrike-tools/src/selector/check.rs` | `scripts/rust-lane.sh` | Which line of the lane script dispatches a lane that reads a declared name: the first line whose first two words are the lane's name closed with `)` and that name, as the arms `tsan) tsan ;;` and `litmus) litmus ;;` of the script's last `case` on `"${1:-}"` stand. `DECLARED` of the Rust module gives the lane of each variable, `tsan` for the four that open with `TSAN_` and `litmus` for `LITMUS_TESTS`. `script_names` refuses a declaration behind that line, and each declaration of a lane for which the script holds no such line, so an arm that is worded otherwise fails `bash scripts/tool.sh select-tests check`. The case `a_declaration_in_a_script_that_dispatches_its_lane_in_another_form_is_a_problem` of `crates/kestrike-tools/src/selector/check_tests.rs` holds the pair for `tsan`: it exchanges that arm in the script's own text. |
| `crates/kestrike-tools/src/selector/check.rs` | `crates/kestrike-tools/src/quint_check/keyops.rs` | How the replay of the keyops driver names its test: `REPLAY_TEST` holds the test's whole path and nothing else, and the driver hands the constant on, by `replay_argv` of `crates/kestrike-tools/src/quint_check/forms.rs`, as one word behind `--exact`. `script_names` of the selector's module credits a path in the constant's literal as the test that the replay runs only where the path is the literal's whole content, and `bash scripts/tool.sh select-tests check` refuses any other path in it as one that no command explains. The case `a_declared_name_is_held_to_the_targets_of_the_command_that_runs_it` of `crates/kestrike-tools/src/selector/check_tests.rs` holds the selector's side on the driver's file with the literal changed. |
| `crates/kestrike-tools/src/selector/check.rs` | `crates/kestrike-tools/src/quint_check/forms.rs` | Which tests the replay runs by their `#[ignore]` attributes: `target_replay_argv`, which `replay_argv` calls, passes `--ignored` ahead of `--exact` and the test's name. `script_names` of the selector's module gives the name of `REPLAY_TEST` the same mode, and `bash scripts/tool.sh select-tests check` refuses there a test that is not ignored. The case `a_declared_name_is_held_to_the_targets_of_the_command_that_runs_it` of `crates/kestrike-tools/src/selector/check_tests.rs` holds the selector's side, and `family_argv_preserve_each_argument_and_its_order` of `crates/kestrike-tools/src/quint_check/forms_tests.rs` the words of the replay. |
| `crates/kestrike-tools/src/sizing_worksheet/spans.rs` | `crates/kestrike-tools/src/json.rs` | The member walk of one JSON object: each member's decoded key with the byte range of its value's text, a pair for each occurrence of a repeated key, the range from the value's first byte that is no white space to behind its last, a value's depth counted from itself, and no pair for a text that is no object of the reader's forms. `member_spans` of the JSON module builds each value with the reader and ends the process on a failed reservation; `members` of the worksheet's module delimits each key and each value by the object's structure, reads both with `json::try_parse` and returns a failed reservation as a refusal. `members_gives_the_pairs_and_the_refusals_of_the_reader_s_walk` and `both_walks_give_the_same_spans_on_the_checkout_s_worksheet_and_pin_records` of `crates/kestrike-tools/src/sizing_worksheet/spans_tests.rs` hold the pair on a table of texts and on the checkout's worksheet and two pin records. |
| `crates/kestrike-tools/src/test_run/command.rs` | `crates/kestrike-tools/src/tools/lane_quarantine/rows.rs` | The quarantine lane's reading of a registry row's recipe, which `quarantine` of the lane script starts as `bash scripts/tool.sh lane-quarantine <evidence> <summary>`: the opening words `bash scripts/tool.sh reproduce-test`, optionally behind exactly the lane's three words `RUSTUP_TOOLCHAIN=<STABLE> CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only`; the query `--registry-key`, which the lane starts as those three words, `--registry-key` and the recipe's other words, and whose answer it credits only at exit 0 with an empty standard error and one JSON object of the keys `target`, `id` and `reported` followed by a line feed: `target` and `id` compared with the row's, and the `reported` text of the run's exit the opening words of the verdict a reported row needs; and the `artifact: ` line of the run's standard error and the `artifact.json` it names, which the lane reads for the summary's executable line (`recipe` and `key` of the second module, and `Run::row` of `lane.rs` beside it). The cases of `crates/kestrike-tools/tests/rust_lane/quarantine.rs` hold the pair. |
| `crates/kestrike-tools/src/test_run/run.rs` | `scripts/rust-lane.sh` | The codegen units and the LTO setting of a release run's children: `LIBRARY_TEST_UNITS` and `LIBRARY_TEST_LTO` in both, 16 and `false`, which the lane exports for its loom lane and `release_settings` sets as `CARGO_PROFILE_RELEASE_CODEGEN_UNITS` and `CARGO_PROFILE_RELEASE_LTO` in the environment a release run is made over. The case `the_release_values_are_the_lane_scripts_values` of `crates/kestrike-tools/src/test_run/run_tests.rs` reads the lane script's one line `LIBRARY_TEST_UNITS=<n>` and its one line `LIBRARY_TEST_LTO=<setting>` and fails where a value differs. |
| `crates/kestrike-tools/src/tools/baseline_executor/kind.rs` | `crates/kestrike/src/storage/device/spdk/hardware_tests/cell/start-commit-recipe-io2.md` | The constants of the kind `io2` from which the tool `baseline-executor` builds a baseline's executor, `IO2` of the Rust module, where each stands once for the tool: the start commit; the module's directory and the two names of the cell's form, `cell_form.rs` and `cell_form.start.rs`; the file of test modules with the line `mod gated;` and the line `mod io2;` that the overlay adds behind it; the package; the probe's id; the measure case's id; and the openings of the copy's name and of a staged file's name. The recipe names each of them in prose and gives the tool's one command line; the rule file `verification/measurement/targets/value-rules-io2.md` names the start commit; `crates/kestrike/src/storage/device/spdk/hardware_tests.rs` holds the two lines; and the two ids are the paths and names of `fn measure` in `hardware_tests/io2/measure.rs` and of `fn built_at_the_shipped_tick` in `hardware_tests/cell/measure.rs`. `the_constants_of_io2_are_the_names_the_checkout_and_the_kind_s_recipe_state` of `crates/kestrike-tools/src/tools/baseline_executor/tests.rs` reads those files as text. It holds `mod gated;` to one line of the file of test modules with `mod io2;` once, as the first line behind it that is no attribute line, with one line `#[cfg(test)]` between the two at most, the module's directory to that file's path and the added line's name, both forms to files of the directory, each id to its file's path and to one line that declares the function, the package to the manifest's name, the recipe to each constant and to one command line of the tool, and the rule file to the start commit. The case reads this tree's files: it holds the probe's id to this tree's cell, where the tool runs the probe of the start commit's cell, which no case reads, and it holds the recipe to the names alone, so the recipe's sentences on what the tool does are the editor's to keep. An edit of a constant changes the Rust module, the recipe and each file the case names in one change. The tool's source files are inputs of `verification/measurement/targets/workload-io2.json`, which keeps the digests of its sealed commit: a change of one states the file's present digest in the table `LATER` of `crates/kestrike/src/storage/device/spdk/hardware_tests/io2_journal/sealed_tests.rs` and restates no row of the list. The row `io2` of the tool `start-form-overlays` is `IO2` itself, which `overlay.rs` of this directory hands it as an overlay, so that tool holds no copy of a constant of the kind. A change at or under the module's directory `crates/kestrike/src/storage/device/spdk/hardware_tests/io2/`, or to a file of this tool's directory, is checked by `bash scripts/tool.sh start-form-overlays` before it is pushed ([The tool start-form-overlays](#the-tool-start-form-overlays)). |
| `crates/kestrike-tools/src/tools/build_record/record.rs` | `crates/kestrike/src/bin/kestrike-inspect.rs` | The form of a build record and of a print. The record: `text` of the Rust module writes the line `build-record=1`, the line `source-revision=` with the commit's full name, one line `output=<name> executable-sha256=<digest> set-printed-by=<digest>` for each output in the order of the names' bytes, the owner's with the inspector's digest as the second and ` because=it-prints-none` behind it, and then each print whole in the same order; `record` of the inspector's module `built` inside `formats` reads that form and refuses a record whole that departs from it, a set that no output prints among them. Both hold the form's two names: `OWNER` and `INSPECTOR` of `crates/kestrike-tools/src/tools/build_record/mod.rs`, `kestrike-owner` and `kestrike-inspect`, stand again as `OWNER` and `INSPECTOR` of the inspector's module `built`, which takes ` because=it-prints-none` on the line of the output named `kestrike-owner` alone, holds the digest that line names to the output named `kestrike-inspect`, and holds every other output to naming its own digest. No case compares the two pairs of constants as text; the fixture's record, whose owner's line both sets of cases read, holds each side to the two names. The print: `rows` of `crates/kestrike-tools/src/tools/build_record/prints.rs` takes a print as the form line `format-set=1`, the digest line `executable-sha256=` with the digest the tool computed, and one family row or more, `family=<name> reads=<low>-<high> writes=<low>-<high>`, with a name of ASCII letters and digits that stands once in the print, four numbers below 2^32 with no sign and no leading zero, and each range low to high; the inspector reads a record's sets through `entries` of `crates/kestrike/src/failover/rollout/print.rs`, which takes its lines through the parsers of `crates/kestrike/src/version.rs`, and refuses a set with no row. The tools crate does not depend on the kernel crate, so the writer holds a reader of a print of its own, and it takes no print that the inspector refuses. The case `a_whole_run_writes_the_fixture_s_record_byte_for_byte_and_prints_its_digest_and_path` of `crates/kestrike-tools/tests/build_record/mod.rs` holds the writer to the fixture `crates/kestrike/tests/support/build_record/record`, and the cases of the word `built` in `mod formats` of `crates/kestrike/tests/inspect_cli.rs` hold the inspector to the same file, so a change of the record's form moves the fixture and both sets of cases. No case gives one print to both readers of a print: a change of what either takes as a row is the editor's to carry to the other. |
| `crates/kestrike-tools/src/tools/clock_daemon_build/mod.rs` | `crates/kestrike/clock-daemon/README.md` | The build of the clock daemon. The readme gives it as the commands under "The build", and the Rust module as `SOURCE`, `COMMIT`, `TREE`, `PATCH`, `TARGET` and the words and variables of `build` and `built_under`. The module also holds the patch's SHA-256, `PATCH_SHA256`, which the readme does not state. `the_tool_and_the_readme_s_commands_start_the_same_programs` of `crates/kestrike-tools/tests/clock_daemon_build.rs` runs the readme's commands in a shell and starts the tool, each over stand-ins for `git` and `cargo`, and compares each start's program, working directory and words and the build's seven variables. It compares no start of `readlink`, `mkdir` or `sha256sum`. The readme prints a line at another source tree and goes on, where the tool ends; `another_tree_a_failed_step_another_patch_a_taken_name_and_a_name_with_a_blank_each_end_1_and_start_nothing_more` of that file holds the tool's end. A shell passes `GIT_DIR`, `GIT_WORK_TREE`, `GIT_INDEX_FILE`, `GIT_COMMON_DIR` and `GIT_OBJECT_DIRECTORY` on to `git`, where the tool starts `git` without them; `the_tool_s_git_starts_without_the_variables_that_name_another_repository` holds both. |
| `crates/kestrike-tools/src/tools/clock_daemon_build/mod.rs` | `crates/kestrike/src/storage/portable/clock_writer.rs` | The audited executable: `AUDITED_SHA256` and `COMMIT` of the Rust module are the `sha256` and the `commit` of one entry of `AUDITED_WRITERS`. `the_audited_digest_and_the_commit_stand_in_one_entry_of_the_reader_s_table` of `crates/kestrike-tools/tests/clock_daemon_build.rs` holds the pair. The tool holds one digest: an entry added to the table adds none to it. |
| `crates/kestrike-tools/src/tools/kind_receipt/mod.rs` | `crates/kestrike/src/storage/device/spdk/hardware_tests/cell/binding_tests.rs` | The words of the tool `kind-receipt` that the measurement cell's recipe `start-commit-recipe.md` starts through the launcher: `seed <kind> <commit> <lock digest> <listing digest>`, `check <kind>`, `lock <kind>` and `listing <kind>`, which `run` of the Rust module takes, and which `SEEDING`, `HOLD_IN`, `COPIED_IN`, `COMPARE_IN`, `COMPARE`, `HELD_COPY`, `LOCKSUM`, `LISTSUM` and the reader's pinned line of the case file hold the recipe's lines to. The case file runs those lines over a stand-in launcher that records its arguments and writes the kept file for `lock` and `listing`. `each_start_of_the_tool_in_the_cell_s_recipe_runs_the_built_tool_with_the_words_it_takes` of `crates/kestrike-tools/tests/kind_receipt.rs` runs each distinct line of the recipe on the built tool: the seeding writes the receipt's three lines, each check and each read of a kept file passes them and each refuses a replaced listing. `an_exchange_made_and_taken_back_around_the_check_reaches_no_later_read_of_a_publishing_block` of that file runs a publishing block's reads of the kind on the built tool with a file of the kind exchanged around a numbered start of the tool, or written in place behind one. |
| `crates/kestrike-tools/src/tools/lane_probe/` | `scripts/rust-lane.sh` | The call of the tool behind the lab step of the `workspace` lane: four lines `step <name> deadline 1m bash scripts/tool.sh lane-probe [pair] STATUS PREFIX LINE COMMAND [ARGUMENT ...]`, whose words `probe` of the Rust module reads as the word `pair` where it stands first and, behind it, a status of 0 to 255 in decimal digits, a prefix and a line. The lane gives the word `pair`, 2, the empty prefix and the lab line's words, which end with ` patches=`, for the start of the lab-built owner binary, and 101, `error` and the build's own error line for each of the three builds the lab guard must refuse. `step` fails on each exit of its command but 0, and the tool exits with no 124 and no 125 of its own, which the lane reads as the supervisor's. The cases of `crates/kestrike-tools/tests/lane_probe.rs` hold the tool's side, and cases of `rust_lane_deadline.rs` and `rust_lane_build.rs` beside it run the lane's own lines over the built tool. The lane's comment above the lab step restates the tool's rules: the tool starts the command with its standard output at the null device, copies the command's standard error to the step's log as it arrives, exits 0 only where the command ended with the given status and the first line of its standard error that starts with the given prefix is the given line, whole and by its bytes, or, behind the word `pair`, is that line with a pair of digests behind it, and reads that line from the command's pipe. No case holds that comment to the module, so an editor of either reads the other. |
| `crates/kestrike-tools/src/tools/lane_probe/first.rs` | `crates/kestrike-aws/src/bin/kestrike-owner/lab.rs` | The form of a pair of digests: `PAIR` of the Rust module holds `{"install":H,"commit":H}` with no space, each `H` 64 lowercase hexadecimal digits in double quotes or `null` in the install's place, and `pair` of the owner program's lab module renders it, which `answered` of the program's `main.rs` writes as the end of the lab line. `behind_the_word_pair_the_first_line_is_the_given_opening_and_a_pair_of_digests` of `crates/kestrike-tools/tests/lane_probe.rs` holds the pair: it holds the lab module and its own file to one text of the function `pair`, each once, and feeds the built tool what that function writes, for an install's digest and for none. The step `lab-line` of `scripts/rust-lane.sh` holds a started lab build's line to the form, through the tool's word `pair`. `PAIRED` of `crates/kestrike-tools/src/tools/lane_probe/command.rs` states the form in the words of the tool's fault, and the comment of `PAIR` lists each further text that states it in words, the comment of the owner program's `pair`, this row and the guide's passage on the tool among them; no case holds those words to the pattern, so an editor of the pattern reads them. The header of a driven run's samples file states a program's pair in the same form: `Pair` of `crates/kestrike-tools/src/tools/measure_drive/samples.rs` writes it, and `pair` of `crates/kestrike-tools/src/tools/measure_pair/driven.rs` reads it as a JSON object, the two members in either order and with white space between tokens, and refuses another member, a missing one and a digest outside its form. A change of the spacing or of the members' order in the owner program's renderer alone is therefore not refused there, and no case holds the owner program's two holders and the header's two to each other, so an editor of one side reads the other. |
| `crates/kestrike-tools/src/tools/lane_read/command.rs` | `scripts/rust-lane.sh` | The words of the tool `lane-read` that the lane script starts and what it reads of each answer: `loom-modules` (one JSON array, into the job's output and the summary), `build-record FILE` and `check-record FILE` (one path, and a nonzero exit as a failed step with the answer's line as its reason), `qualified LANE HARNESS` (lines: the crate, the target, `--ignored` or an empty line, the harness, then the tests), `isa LANE` (the architecture, then the features, split at spaces), `loom-crate MODULE` (one name), `test-executable FILE` (one path, or an empty line as no unique executable), `miri-controls` (a test, a tab and a diagnostic on each line), `verus FILE` (four words, of which the lane requires the last to be a letter or a digit and then letters, digits, `.`, `_`, `+` and `-`), `tlc-urls FILE` (two words, of which the second must open with `https://api.github.com/` where the lane installs), `tlc-digests FILE` (the lines `sha256sum --check` reads), `tlc-prefix FILE` (one name, which `tlc_tools` requires to be two groups of 16 lowercase hexadecimal digits joined by a hyphen), `quint-apalache FILE` (one name, which `quint_tools` requires to be `apalache-dist-` and a version of the form of the Verus one) and `quint-prefix FILE` (one name, which `quint_tools` requires to be five groups of 12 lowercase hexadecimal digits joined by hyphens; the tool cuts the digests without a check of their characters), `quint-archives FILE` (a file name, a digest and a URL on each line), `fuzz-seconds LANE` (four numbers), `worker-executables FILE` (paths, of which the lane takes the last), `other-features WHOLE PART` (one line of package lines joined by `; `, where a line that is not empty fails the lane with those packages, and a nonzero exit fails the lane with the answer's line as its reason), `unheld FILE` (nothing, and a nonzero exit fails the lane with the answer's line as its reason, the run's exit status behind it), `unheld-kept FILE SHA256` (nothing, and a nonzero exit fails the lane with the lane's own sentence, behind the tool's line on standard error), `killed NAME FILE` (one line, which stays on the lane's standard output; the Kani batch loop and `kani-compare` start the word behind a wait that returned 137, and a nonzero exit of that start fails the lane through its `ERR` trap), `artifact-rows ARTIFACT ROWS SHA256` (one line, which the QEMU lane writes into its `pins.txt`; exit 1 fails the lane with the answer's line as its reason, and every other nonzero exit fails it with a sentence that names the status), `provisioned-apart EVIDENCE INPUTS ARTIFACT KERNEL INITRD QEMU` (nothing; behind exit 0 beside an inputs file it accepted, the QEMU lane unlinks an earlier attempt's files and removes its directory `guest`; behind every other exit it ends with the answer's line for exit 1 or with a sentence that names the status, behind exit 0 beside an inputs file it refused with that refusal, and in both it unlinks those of the files that are no symbolic link, no directory and no file of a provisioned path), `measured-rows ROWS SHA256` (one line, which the ASan lane appends to its `pins.txt`; exit 1 fails the lane with the answer's line as its reason, and every other nonzero exit fails it with a sentence that names the status), `exact-names TOP` (nothing; exit 1 fails the Kani lane with the answer's line as its reason, and every other nonzero exit fails it with a sentence that names the status) and `evidence lane PATH [NAME ...]` or `evidence run|join PATH SHARD [NAME ...]` (nothing where `PATH` passes; exit 1 with one sentence is a refusal, which ends a lane with exit 2 and `<lane>: <sentence>` on standard error and a Quint lane with exit 1 and its `::error::` line; exit 3 with one sentence is a Quint run's refusal of a directory that holds `shards`, which the lane writes to `failure.txt`; every other answer ends the lane with the start's status and its own line on standard error). The word `unheld` reads the lane script's own text: the declaration `MOUNT_CASE` as the lines between `MOUNT_CASE=(` and `)`, each two spaces and a case, which `listed_cases` of `crates/kestrike-tools/src/verify_receipts/unheld.rs` parses by the list's name for the word and for the credit of a workspace receipt alike; that credit reads `LAB_CASES`, in the same form, through it as well. The case `tools::lane_read::tests::each_word_the_lane_script_starts_is_one_the_tool_serves` reads the lane script's starts and fails for a word outside the tool's table or a start with another count of operands; no test holds what the lane does with an answer beyond the lane cases that reach the line. |
| `crates/kestrike-tools/src/tools/lane_read/evidence.rs` | `scripts/rust-lane.sh` | The physical path of a Quint lane's `EVIDENCE`: `physical` of the Rust module and `QUINT_PHYSICAL` of the script's start each resolve the nearest entry that exists and keep the steps behind it as named. The word `evidence` judges the first, and `fail` reads the second for the step summary of a Quint lane that ends ahead of its checks. The records a Quint run removes and the entries a join removes or its judge writes: `RUN_RECORDS` and `JOINED` of the module, `records` and `joined` of the function `quint`. No case compares the two files for either rule; the cases of `crates/kestrike-tools/tests/rust_lane_quint.rs` run both through the lane. |
| `crates/kestrike-tools/src/tools/lane_read/unheld.rs` | `crates/kestrike/src/bind/fixture.rs` | The line a case that mounts prints once its body ran, `body ran <case>`: `body_ran` of the binder's fixture writes it, and `gap` of the tool's module requires it once for each listed case and counts each line that starts with `body ran `. No test holds the pair: the cases of `crates/kestrike-tools/src/tools/lane_read/unheld_tests.rs` and of `crates/kestrike-tools/tests/mount_cases/` write the line themselves, and the workspace lane's own run of the listed cases outside its hold is the one place where the fixture's line meets the tool. |
| `crates/kestrike-tools/src/tools/lane_supervise/` | `scripts/rust-lane.sh` | The run of a lane's command under a limit. `deadline` of the lane script starts `bash "$LAUNCHER" lane-supervise` with its own words, `--drain` first where the caller gave it, then the limit and the command, and returns the tool's exit; the lane reads 124 as a command stopped at its limit (`step` writes it to `exit.txt`, and each lane's own failure sentence names the deadline) and 125 as an exit that was not read or a stop or a drain that did not complete, `TIMED_OUT` and `UNREAD` of the Rust module. The limit's forms: `seconds_of` of the lane script admits one to six digits and at most one of `s`, `m` and `h` for `KANI_TOTAL` in the Kani lane, whose batch loop hands `deadline` the count of seconds that `judge-kani record remaining` prints, and `kani-compare` hands `deadline` its `KANI_TOTAL` as written; `limit` of the Rust module admits each of them. The grace of 30 seconds and the reap of 10 seconds, `GRACE` and `REAP` of the Rust module, which the comments of `deadline` and `on_signal` state as the bound of the shell's two waits for the tool, with the 60 seconds of the launch, `LAUNCH`, the probe's two waits of 10 seconds and the two waits of 10 seconds for the end file's create and for its write and close, `STATED`, in the comment of `deadline`. The line `deadline: <command> passed <limit>; stopping it`, which the cases of `crates/kestrike-tools/tests/rust_lane_build.rs`, `crates/kestrike-tools/tests/rust_lane_deadline.rs`, `crates/kestrike-tools/tests/rust_lane_suite.rs`, `crates/kestrike-tools/tests/rust_lane_checkers/kani.rs` and `crates/kestrike-tools/tests/rust_lane_checkers/kani/batches.rs` take from a lane's output with its exact text where it stands, or as absent: a reader can count on a line of the tool's within one second or not at all, and a lane reads a stop by the limit from 124. The end file: the Kani batch loop and `kani-compare` give `deadline` the words `--end` and the file, behind `--drain` in the batch loop, as `run` of the Rust module reads them; the tool makes the file ahead of the command's start and writes `exit <code>` or `signal <number>` with one line feed behind its reap (`stated` of the Rust module) and closes the file, the create on one thread and the write with the close, or the close alone of a run with no line, on another, each inside a wait of 10 seconds on the monotonic clock that ends in exit 125, and behind a wait that returns 137 the lane starts `lane-read killed` with the batch's or the arm's name and the file, which reads `signal 9` as the command's end, `exit 137` as the command's own exit, an empty or absent file and another line of `exit` or `signal` with a number of 0 to 255 as the supervisor's end, and every other content and a file it could not read as unknown. `Line` of `crates/kestrike-tools/src/tools/lane_supervise/end.rs` holds the line's form for both: `stated` writes the bytes its `text` gives, and the word reads them through its `read`, which accepts those bytes alone. The Kani lane removes `kani.end` and `kani-*.end` with the batch files at its start, and the opening removal of `kani-compare` names `compare-<arm>.end` of both arms. The cases of `crates/kestrike-tools/tests/lane_supervise.rs` hold the tool's side, those of `crates/kestrike-tools/src/tools/lane_read/killed_tests.rs` each reading of the word, and those of `crates/kestrike-tools/tests/rust_lane_checkers/kani.rs` and `kani/batches.rs` the lane's start of the word for two of them. |
| `crates/kestrike-tools/src/tools/lane_supervise/` | `verification/reach/measure.sh` | The run of each start of `reach-measure` under a bound. Each of the script's two starts is the command of `reach-measure hold` whose words `"$bash" "$checkout/scripts/tool.sh" lane-supervise --drain "$tool_seconds"` name `$bash`, the absolute pathname of the first `bash` on `PATH`, and the launcher of `reach-measure` as the command, and the script ends with the answer that `reach-measure hold` writes on its status end: 124 for a start stopped at its bound, 125 for an exit that was not read or a group that was not emptied, `TIMED_OUT` and `UNREAD` of the Rust module, and 128 plus the number of a SIGHUP, SIGINT or SIGTERM, the codes the script's own traps exit with where the tool gives no answer; behind a signal that one of the script's stop traps names to it, `reach-measure hold` writes 125 where its own reading of the start is 125, as where the supervisor exited with 125, where the tool's SIGKILL ended the supervisor or where the tool read no exit of it, and that signal's code else, and a signal that reaches the script behind an answer other than 0 and the script's close of the stop end leaves that answer. The bound's form: the script admits `TOOL_SECONDS` as digits with no leading zero, each of which `limit` of the Rust module reads as a count of seconds; the tool exits 125 and starts no command for digits past `u64::MAX`, which `limit` refuses, and for a count that the monotonic clock cannot add to its reading with a day to spare. The session of its own that the tool gives its command, which leaves a start with no controlling terminal. The cases of `verification/reach/tool/tests/measure.rs` run the script over the built tool and read 124 at the bound, 125 for a bound the tool refuses, the three signal codes and the end of the group's members, and 125 at a signal over a stand-in for the tool and under signals that follow a stand-in's 125; they run in no lane. |
| `crates/kestrike-tools/src/tools/measure_compare/rows.rs` | `crates/kestrike-tools/src/tools/measure_pair/run.rs` | The two marks of a `MEASURE` line that the comparison refuses: `REFUSED_MARKS` of the Rust module, `no_install` and `no_digests`. The pair program's `run.rs` declares the names of its three marks, `NO_INSTALL`, `NO_DIGESTS` and `OWNER_UNSTATED`. `membered` of `crates/kestrike-tools/src/tools/measure_pair/command.rs` writes a run's mark as a member of each line's `members` at the whole number 1. Two readings give a run its mark: `patched` of `crates/kestrike-tools/src/tools/measure_pair/driven.rs` gives `no_install` to a driver's file whose header's `patches` is `null`, whose writer linked no native install, and `owner_unstated` to one whose header states `null` for the owner's pair, and `read` of `crates/kestrike-tools/src/tools/measure_pair/gate.rs` gives `no_digests` to the hit gate's file, whose form states no digests. The pair program's files are inputs that the workload files under `verification/measurement/targets/` name by digest and its constants are private to its tool, so the comparison holds the two texts itself. `the_marks_that_refuse_a_line_are_the_pair_program_s_texts` of `crates/kestrike-tools/src/tools/measure_compare/rows_tests.rs` reads the pair program's `run.rs` as source text and requires, for each of the two names, exactly one line that declares it with the comparison's text. The case holds the two texts alone: that the pair program writes a mark under `members`, which reading gives each mark, and that the third mark, `owner_unstated`, refuses no line, is the editor's to keep. |
| `crates/kestrike-tools/src/tools/measure_composed/member.rs` | `crates/kestrike/src/storage/device/spdk/hardware_tests/cell/composition.rs` | The member `composition` of a composed workload file, `split` in both: the file's last member, whose text runs from the comma ahead of its key through its closing brace; the four members `retired_units` (an integer from 1 to 4294967295), `invalidate_share` and `replace_share` (each a decimal from 0 to below 1 in 0 to 9 digits, the two summing to at most 1) and `attach_budget_bytes` (a power of two from 2^28 to 2^32), with `young_keys` (an integer from 1 to 2^32, at most `sizes.population_objects`) as an optional fifth; and the text with the member cut, which each hands to its crate's workload reader. Both read each file under `crates/kestrike/src/storage/device/spdk/hardware_tests/cell/plan_tests/composed/fixtures/members/` against the list `expected.txt` there, which states for each file `refused` or `taken` with the SHA-256 of the cut text and the four values: `the_split_takes_and_refuses_each_file_of_the_cell_s_members_fixtures_as_their_list_states` of the tool's `member_tests.rs` and `the_split_takes_and_refuses_each_file_of_the_members_fixtures_as_their_list_states` of the cell's `input_tests.rs`. The list holds no refusal's text, so the two word a refusal each in its own way. The list holds no file with `young_keys`: the cases of `young_tests.rs` beside each module hold that key's bounds in their own crate. |
| `crates/kestrike-tools/src/tools/measure_composed/tape.rs` | `crates/kestrike/src/storage/device/spdk/hardware_tests/cell/plan_tests/composed/tape.rs` | The two words of a composed tape's open section, in the row form `[offset,"<word>",key,class,version]`: `invalidate` at version 1 and `replace` at version 2 or above, where the tool writes a replace of the row at index `i` at version `i + 2`. `write` of the tool's module writes them in place of gets of loaded keys, and `Taped::read` of the cell's module takes a row of either word in that written form and hands every other row to the cell's tape reader. The header names the SHA-256 of the whole composed file: the tool writes it, and `of_run` of the cell's `measure.rs` holds a run's tape to it. `the_fixture_workload_s_tape_is_the_cell_s_fixture_tape_byte_for_byte` of the tool's `tape_tests.rs` writes `fixtures/tape.jsonl` of the cell's module from `fixtures/workload.json` at seed 34, and the cell's cases read that tape. For a file that states `composition.young_keys`, `write` of the tool's module gives each open row of a loaded key and each saturation row a key of the load's last `young_keys` keys, and `sized_over` of the cell's `input.rs` refuses a tape with such a row of an older key. The cases of the tool's `young_tests.rs` hold the draw and those of the cell's `young_tests.rs` the refusal, each on a tape of its own crate. |
| `crates/kestrike-tools/src/tools/measure_composed/third.rs` | `crates/kestrike/src/storage/device/spdk/hardware_tests/cell/plan_tests/composed/file.rs` | The file `cell-composed` of a composed run, form 1, `FORM` in both: the run line's members `attach_budget_bytes`, `form`, `kind`, `low_units`, `reserve_units`, `retired_units`, `run`, `seed` and `workload_sha256`; a phase line's fourteen members `absent`, `elapsed_us`, `ended`, `evicted`, `held`, `history`, `issued`, `maintained`, `open`, `phase`, `refused`, `restarted`, `rows` and `writes_failed`; the line of a phase of fills, which holds those fourteen members and `fill_bytes` under the name `fills-load`, directly behind the load's phase line, or `fills-reads`, directly behind the saturation's, with no row ahead of it; a mutation's row `[intended_us,start_us,end_us,"<word>",key,bytes,"<outcome>"]`; and the digest line `{"composed_sha256":"<hex>","samples_sha256":"<hex>"}`, the last line of the published file of a run whose record states no cut, which states the SHA-256 of the bytes ahead of it and of the run's `cell-samples`; the published file of a run whose record states a cut holds no such line, and `Composed::read` refuses it. `seal` of the cell's module writes that line, the case `the_digest_line_names_the_bytes_ahead_of_it_and_the_samples_as_the_sealed_golden_file_holds_them` holds it to `fixtures/composed-sealed.jsonl`, and the tool's `command_tests.rs` judges that file. `Lines` of the cell's module writes the file and `Composed::read` of the tool's module reads it. `the_fixture_s_run_writes_the_samples_and_the_composed_text_of_the_golden_files` of the cell's `run_tests.rs` holds a simulated run to `fixtures/composed.jsonl` and `fixtures/samples.jsonl` byte for byte in the head's tree, and to the run line and five phase lines in the start form's tree, and the cases of the tool's `command_tests.rs` judge those two files. `a_run_that_ends_behind_its_fills_writes_the_filled_files_and_the_run_of_five_phases_begins_with_them` of the cell's `run_tests.rs` holds a simulated run with a phase of fills behind its saturation to `fixtures/filled/composed.jsonl` and `fixtures/filled/samples.jsonl`, and `the_filled_run_s_files_give_a_record_with_its_phase_of_fills_and_no_judgment` of the tool's `command_tests.rs` reads those two files. |
| `crates/kestrike-tools/src/tools/measure_host/command.rs` | `crates/kestrike/src/storage/device/spdk/hardware_tests/cell/ledger.rs` | The form of a run's name, 1 to 64 bytes of `A-Z a-z 0-9 . _ -`: the check of `--run` in the tool and `named` in the cell's file. The tool alone refuses a name that begins with two hyphens, by its reader of flags. No test holds the pair. |
| `crates/kestrike-tools/src/tools/measure_host/figure.rs` | `crates/kestrike-tools/src/measure/judge.rs` | The rows of the measures `hit-latency-p99`, `hit-latency-large-p99` and `fill-latency-p99`: the hits of `steady`, those of the workload file's `large_object_bytes`, and the acknowledged fills, each timed from the intended send. The judge takes one owner's whole phase, and the tool pools the owners over the shared window. For a run of three phases, `verdict` of the first file takes the judge's refusal of an absent `restart` as the end of its checks of the header and of each get that ended `mismatched`, which the judge makes ahead of that refusal, and as the word that `load`, `steady` and `saturation` stand, since the judge names the first absent phase in the order of `PHASES`; a check that the judge makes behind that refusal, as its limit on the rows of a measure, holds no such run. `verdict` repeats the judge's note that counts a phase's `refused` and `error` rows. `a_run_of_three_phases_is_held_to_its_record_its_tape_and_the_other_units` of `crates/kestrike-tools/tests/measure_host.rs` holds the refusals of another digest, of another kind, of a `mismatched` get and of an absent `saturation` ahead of the absent `restart`, and `runs_that_ended_behind_their_saturation_give_the_figures_of_whole_ones_and_no_later_phase` the text of the note. No test holds the rest of the pair. |
| `crates/kestrike-tools/src/tools/measure_host/figure.rs` | `crates/kestrike-tools/src/tools/measure_composed/command.rs` | Four rules on a closed phase of a run, `as_the_cell_ends` in the first file: a row's size is that of `Tape::bytes` for its key, each fill of `load` is acknowledged, a refill ends ahead of `refill_cap_s` from its command, and a phase ends at its last row, or `saturation` at the later of that and `saturation_s` from its begin. The composed judge reads the rows of two files, and `measure-host` those of the samples file alone. The two differ on a phase with no row: the composed judge refuses each but a `saturation` that ends at its cutoff, and `measure-host` takes a `saturation` that ends there or later and leaves the other phases to the tape check. Each refuses a second fill of one key in `refill`: `measure-host` by the keys, and the composed judge by the count of the phase's fills, which is that of the population. `measure-host` alone refuses a row that started at or behind the cutoff of `saturation` or `restart`. No test holds the pair. |
| `crates/kestrike-tools/src/tools/measure_host/figure.rs` | `crates/kestrike/src/storage/device/spdk/hardware_tests/cell/timed.rs` | How a phase closes. `as_the_cell_ends` in the first file holds a samples file to what `counted` of the cell's loop writes with the spans that `cell/phases.rs` hands it, and the tool holds these rules: no row of `saturation` started `saturation_s` or later behind the phase's begin and none of `restart` `restart_span_s` or later behind its command, answer fills among them; a phase ends at its last row, or `saturation` at the later of that and its cutoff; no fill of `refill` ended `refill_cap_s` or later behind its command; each fill of `load` is acknowledged; and `refill` holds one fill of a key at most, where `as_the_cell_ends` refuses a second as two fills of one key and the tape check, `Samples::taped`, takes it. A change of the loop makes the tool refuse the runs of that build. `a_samples_file_that_the_cell_wrote_closes_as_the_judge_asks` of the tool's `figure_tests.rs` holds the rules to `crates/kestrike/src/storage/device/spdk/hardware_tests/cell/plan_tests/composed/fixtures/samples.jsonl`, which the cell's own case writes byte for byte; there `steady` and `restart` can end at a row of the second file of that run, so the case ends the two at their last row. No test holds a cutoff or the cap to the cell's loop. |
| `crates/kestrike-tools/src/tools/measure_host/run/admitted.rs` | `crates/kestrike/src/storage/device/spdk/hardware_tests/cell/shape.rs`, with `device.rs`, `inputs.rs` and `owner.rs` beside it, `crates/kestrike/src/storage/volume/attach.rs` and `crates/kestrike/src/storage/device/spdk/limits.rs` | What a shape record's text must hold, `shaped` of the tool, so that a record that the owner's input check refuses ends the command ahead of the first write. The members and their types. A `table_depth` of 8 to 192. The read commands, the metadata commands and the 2 reservation commands together under that depth. A `read_ahead` of at most 7. A `buffer_bytes` that is a power of two from 8192, the owner's chunk, to 2 MiB. A `write_join` that is a multiple of 4096 and at most the smaller of `buffer_bytes` and 262144, `MAX_COMMAND` of the driver's limits. No other count of 0. `a_shape_that_the_cell_s_input_check_refuses_by_its_text_is_refused_ahead_of_a_write` of the module's cases reads the depths, the reservation's count, the chunk, the bound of `read_ahead` and the largest command from the sources of the kernel crate; no test holds the rest. The tool leaves the pools' bytes and the attach budget to the owner, since they depend on the owner's memory and on the population. |
| `crates/kestrike-tools/src/tools/measure_host/run/admitted.rs` | `crates/kestrike/src/bind/authority.rs`, with `local_fs.rs` beside it | Where an owner keeps its state directory, `durable` of the tool, which it holds the directory above `--dir` to: outside `/run` and `/var/run` by device and inode of each directory on the way up, and on a file system of `LOCAL` of `local_fs.rs` other than tmpfs. `a_directory_that_no_owner_keeps_its_state_in_is_refused_ahead_of_a_write` of the module's cases reads the seven names of `LOCAL` from the source; no test holds the two roots. The owners and modes of the directories above are held by `destination` of `crates/kestrike-tools/src/tools/measure_host/start/command.rs`. |
| `crates/kestrike-tools/src/tools/measure_host/start/` | `crates/kestrike/src/storage/device/spdk/hardware_tests/cell/inputs.rs`, with `phases.rs` and `measure.rs` beside it | What the starter of several owners gives a stepped run. The phase words and their order, `WORDS` of `gate.rs` and `PHASES` of the cell's `phases.rs`, which `the_words_are_the_cell_s_phases_in_their_order` of the module's cases reads from the cell's source. No test holds the rest: the first three words where `KESTRIKE_CELL_ENDS` reads `saturation`; the names of the variables in `OWN`, `LOCAL` and `KIND` of `owners.rs`, with the go end ahead of the ready end in `KESTRIKE_CELL_STEP`; the limit, 1 to 604800 seconds; and node 0's count of free pages, which the cell reads for the nodes of its arena. Two rules differ on purpose. The cell holds the processor that its measuring thread starts on below 128, and the starter each processor of the list, since the thread can start on any. The cell takes a device and a serial by its own forms, and the starter asks the plain node of a whole NVMe namespace, as `/dev/nvme0n1`, and a serial of 1 to 20 printable ASCII characters with no space, no `=` and no `@`. |
| `crates/kestrike-tools/src/tools/measure_host/unit.rs` | `crates/kestrike/src/storage/device/spdk/hardware_tests/cell/merge.rs` | What a unit's files must state and what two units of one host may not share. The keys: the eighteen of `COMPARED` in the cell's file, which the tool holds to the call (`run`, `cycle`, `commit` and `executable_sha256`, refused as `stale`), to its own form and the workload file (`form`, `workload_sha256` and `kind`) or between the units (`class`, `seed`, `tools_sha256`, `volume_rates`, `clock`, `compare`, `pool_bytes`, `concurrency`, `fills_in_flight`, `journal` and the members of `shape` without its `sha256`). The phases, `phases` of the record, by a rule beside the keys in both: the merge takes the five of a whole run alone, and the tool also takes `load`, `steady` and `saturation`, and units of which none states them, and holds the units to one list. Both hold `bytes` of the identity, the tool to the workload file's `volume_gib` and the merge between the units. One directory: one device and inode. One drive: a serial or a namespace in common, where a volume ID reads alike with and without its hyphen for the kinds `ebs` and `hdd` alone (`one_drive` and `distinct`), by the grammar of `serial_of` in `crates/kestrike/src/bind/host.rs`. One owner processor: `cpus.owner` in common. An `exit` of 0 beside a failure: `cut`, `teardown`, `unstopped`, `release`, `judge` or `limit` that is stated, an `unsynced` that stands at all, a null `kernel_read`, or a hit of a phase under `gets_reported_from_draining`. The members of `gets_reported_from_draining`: a count for each phase that ran and for no other, so both refuse a record of three phases that counts `restart` or `refill`, the merge with every record of three phases. The form of `shape`: a `sha256` of 64 hexadecimal digits, the six members of `SHAPE_MEMBERS`, `read_ops`, `read_commands` and `metadata_commands` above 0, and a `write_join`, where it stands, that is a multiple of 4096 above 0 and below 2^32. The words of `compare`, `whole` and `edges`, the second beside the class `characterization` alone, and of `journal`, `closed` and `open`. The form of `volume_rates` where a record holds it: the two rates `operations` and `bytes_per_s`, each above 0, and no other member; a unit that states the pair beside one that holds no such member is refused in both. A `fills_in_flight` above 0. An absent `pool_bytes` or `concurrency` reads as null in the tool, where it compares the units, and the merge refuses a record that lacks one; the tool refuses a record that lacks one beside a `queue` under its `io`, and one that lacks `fills_in_flight` beside a `node` under its `cpus`; the tool holds a stated `concurrency` to the workload file's and a `pool_bytes` to a whole number or null. A generator: the share that its other members give, `compared_bytes` at or above `hit_bytes` and 0 beside no hit bytes, or under `edges` at least 128 a hit, two of `BLOCK` of the cell's `ops.rs`, and at most the records of the gets that ended `hit` or `error`, each the body of the get's key with the most metadata of a class of that body and at most `MAX_RECORD` of the cell's `inputs.rs`, 2^30 (`judged` of the tool's `figure.rs`; `edges_read` of the cell's file admits 2^30 a get, and its count also holds the gets that ended `mismatched`, which the tool refuses ahead of it), its `span_us` and `hit_bytes` held to the samples' whole saturation (`judged` of the tool's `figure.rs`), and the bound on the share, `BOUND_PPM` of the cell's file and `GENERATOR_PPM` of `crates/kestrike-tools/src/tools/measure_host/command.rs`, 250,000, refused at the bound. The load: the merge compares the units' rows and filled bytes with each other, and the tool holds each owner's rows to its tape by key, size and acknowledgment (`figure.rs`). The executable is held ahead of the record's `exit` in both. `every_key_of_the_merge_s_compared_is_refused_where_one_unit_holds_another_value` of `crates/kestrike-tools/tests/measure_host.rs` reads the eighteen keys of the array `COMPARED` and the bound from the cell's source, and gives the tool a unit with another value under each key; the merge compares `bytes`, the load's rows and the huge pages outside that array, and the case reads none of the three, and `each_word_that_the_cell_writes_for_compare_and_journal_passes` there takes the words of `compare` from the cell's `ops.rs` and those of `journal` from its `merge.rs`. `nine_hits_under_edges_compare_from_1152_bytes_to_the_6305472_of_their_records` there reads `BLOCK` from the cell's `ops.rs` and holds the tool to 128 a hit and to the nine records, and `a_record_that_the_workload_file_puts_past_1_gib_is_credited_1_gib` reads `MAX_RECORD` from its `inputs.rs`. No test holds the rest of the pair. These differences stand, among others that no list here holds. The tool holds `executable_sha256` to the call's `--executable`, and the merge to the executable that runs it. The tool takes the three phases beside the class `characterization` alone, a rule of the cell's input check. It alone refuses a record of the kind `ebs` that lacks `serving`; it asks that the member's `answer_us` is an object, and the merge alone holds what `answer_us` states and refuses a member of `serving` that the merge does not know. The tool alone screens for files of another boot, by the kernel's `btime` and its own `CLOCK_MONOTONIC`, and leaves the namespace of an identity older than `btime` out. It alone holds a `read_ops` to the workload file's `concurrency` and a `fills_in_flight` to 1024 or less, rules of the cell's input check, and a `verdict` beside judged lines, or another than `none` for a run of three phases. The merge alone refuses a member that it does not know at the top of a record or of an identity, a shape past the bounds of its build, a count of recovery processors past its bounds, hugepages that are set in one unit and not in another or whose shares differ or pass the free pages, a phase that one unit begins ahead of another's end of the phase before, a `clock` other than `scripted`, `segment` or `segment-untrusted`, the last beside another class than `characterization`, a `clock_cause` beside another clock than `segment-untrusted` or none beside it, a `pool_bytes` beside `whole` or none beside `edges`, a `volume_rates` beside no `shape_scope` or a `shape_scope` beside no `volume_rates`, a record that lacks `phases`, `clock`, `compare`, `journal`, `clock_cause`, `shape_selected`, `shape_run` or `shape_product`, a record that lacks `pool_bytes` or `concurrency` and holds no `queue` under its `io`, a record that lacks `fills_in_flight` and holds no `node` under its `cpus`, and an owner processor at or above `RTE_MAX_LCORE`, where the tool takes one of 32 bits. The tool holds each owner's load to its tape, and `load`, `steady` and `saturation` to their shared windows; it holds `restart` and `refill` to no rule between the owners, and each owner's own judge and tape check read them. |
| `crates/kestrike-tools/src/tools/measure_host/unit.rs` | `crates/kestrike/src/storage/device/spdk/hardware_tests/cell/exercise.rs` | Whether a process reads the host's clocks, `in_host_time` in both: its `ns/time` file has the inode number of the first time namespace, 0xEFFFFFFA, or its kernel lists no `time`. For a kernel that lists none, the tool asks for the entry `mnt`, which every kernel lists, and the cell for `uts`, which a kernel can be built without: there the tool judges and the cell's function returns an error. Its callers, the exercise commands of the cell and of the gated tree, read an error as another namespace than the host's. The measure command calls it nowhere, so no file of a unit states the outcome. An entry that is not read, and a `time` link that names no file, are errors in both. The tool's own case and the cell's hold the two apart, and no test holds the pair. |
| `crates/kestrike-tools/src/tools/measure_host/unit.rs` | `crates/kestrike/src/storage/device/spdk/hardware_tests/cell/record.rs` | The files of a unit and their members. The names `cell-record` and `cell-identity`, and `cell-samples` of `crates/kestrike-tools/src/tools/measure_host/figure.rs`; form 1; the members that `identity` and `ended_with` of the cell's file write and `Unit::read` reads by name, those of `GENERATOR` and `cpus.owner`, the six members of `shape` with its `sha256` and an optional `write_join`, `best_fit` and `hold_full`, and the `hit` of each phase under `gets_reported_from_draining` among them; for the kind `ebs` alone the member `serving`, which `serving_member` of the cell's `binding/bounded.rs` makes, its `clock` of `boottime`, its `period_us`, `deadline_us` and `start_gap_us_max`, and `sent`, `ended` and `given_up` of its `reports`, with an object as its `answer_us`; the `pairs_requested` and `pairs` of `io.queue`, which `queue_noted` of the cell's `binding.rs` makes and the cell's `device.rs` calls under the name `queued`; and the four classes, `CLASSES` of `inputs.rs` beside the cell's file. The tool refuses a record that lacks such a member as `missing` and names the member, except `serving`, whose absence reads `serving` for the kind `ebs` and nothing for another kind, and `unsynced`, `clock`, `compare`, `pool_bytes`, `concurrency`, `fills_in_flight`, `journal`, `phases`, `shape_selected`, `volume_rates`, `io` and its `queue`, which a record can lack. Of these a record can lack `clock`, `compare`, `pool_bytes`, `concurrency`, `journal`, `phases` and `shape_selected` only where its `io` holds no `queue`, and `fills_in_flight` only where its `cpus` holds no `node`; beside a `queue` a null `concurrency` is refused too, and so is an `io` that is null. On the first-parent line of `main`, the cell writes `queue` through `queue_noted`, a null among its values, since the change that made `ended_with` write `pool_bytes` and `concurrency`, which came behind the other five, and `ended_with` writes `node` since the change that made it write `fills_in_flight`. A record that holds the one and lacks the other is of no build of that line and is refused as `missing`; one of a build cut at a commit inside a branch that `main` merged for them can be so, and is refused the same way. `a_record_with_a_member_of_a_later_build_is_refused_as_missing_where_it_lacks_one_of_that_build` of `crates/kestrike-tools/tests/measure_host.rs` holds the refusals and reads from the cell's source that it writes the ten members; no test holds that each pair came in one change. `the_made_queue_stands_where_the_cell_writes_it_and_states_its_members` of `crates/kestrike-tools/tests/measure_host.rs` holds the cases' `io.queue` to the member names in `queue_noted`, `the_made_serving_states_the_members_that_the_cell_writes` there holds the cases' `serving` to the member names in `serving_member` and to the object that each of them stands in, and `a_unit_that_lacks_a_member_that_every_record_states_is_refused_as_missing_by_that_member` there takes each such member of the cases' own files away from one unit. No test holds the rest of the pair. |
| `crates/kestrike-tools/src/tools/measure_judge.rs` | `crates/kestrike/src/storage/device/spdk/hardware_tests/io2/characterize.rs` | Four refusals that `fio-run` makes before it starts fio, which the characterization of the kind `io2` makes ahead of its state directory's creation, since it reads each exit of `fio-run` other than 0 as a writer whose end is not proven and keeps its mark of an unproven stop. The three of fio's path and of the mount list, which `fio_named` of the second file makes, it makes once more through `fio_of`, behind that directory's making and ahead of its read of fio's program. A `--fio` whose resolution meets an entry on a mount of type proc of `/proc/self/mountinfo`: `guarded` of the Rust module refuses it by `walked` over the devices of `mount_devices`, and `fio_named` of the second file refuses `KESTRIKE_CELL_FIO` by `through_procfs` over the devices of `procfs_devices`. A mount list that cannot be read: `mounted_procfs` of the Rust module refuses where it cannot open the list, and `fio_listed` of the second file, which `fio_named` hands its read of the list, refuses `KESTRIKE_CELL_FIO` for a read that fails. A mount list of more than 1 MiB: `listed` of the Rust module reads the list through `input::bounded` at `MOUNTS_MAX_BYTES` and refuses a longer one, and `fio_named_by` of the second file reads the list through the cell's `regular`, a reader of regular files with no link followed at the name and the same bound of 1 MiB, by the length the file states at its open and by the bytes the read returns, so `fio_listed` refuses `KESTRIKE_CELL_FIO` for a longer list. The second file alone checks whether the mount list is a regular file: `regular` refuses an entry of another type, so `fio_listed` refuses `KESTRIKE_CELL_FIO` for it, while the Rust module's reader of the list asks nothing of the file's type: beside the bound of `listed`, `mounted_procfs` opens the list twice and compares the device of each open with the device of `/proc`. Where either differs, the Rust module refuses the list ahead of any read of it; it also refuses a list whose two reads differ (`read_twice`), a list that fails a check of `mount_devices` (a last line with no newline, a row that `mount_row` refuses, a repeated mount id, or no `proc` row on the device of `/proc`) and an entry on a device that no row names, and the second file, whose `fio_named_by` reads the list once, reads on at all four. A workload whose `rates.miss_share` is 0: `fit` of `crates/kestrike-tools/src/measure/fio.rs`, which `fitted` of the Rust module reaches through `job_file`, refuses a share whose numerator is 0, and `misses_admitted` of the second file refuses a share whose digits are all zeros. No test holds the pair: the cases of `crates/kestrike/src/storage/device/spdk/hardware_tests/io2/characterize_tests.rs` hold the second file's side alone. |
| `crates/kestrike-tools/src/tools/measure_pair/` | `crates/kestrike-tools/src/tools/measure_drive/` | The driver's samples file, form 2, and the loops that write it, which `read` of `driven.rs` and `held` of `schedule.rs` hold a file to. The layout: `Samples` of `samples.rs` writes the header with `form` 2 (`FORM` in both), each phase's opening and closing line and the read-back's two, each with `counters`, `handle_counters` and, where the driver has a count for that bound, `poll_turns`, behind which a line states `poll_cpu_us` and a closing line `poll_longest_us` where the client's runtime gave that reading of its polling thread (`POLL_CPU_US` and `POLL_LONGEST_US` of `client.rs` and of `driven.rs`), each row as `[intended_us,start_us,end_us,op,key,bytes,outcome,compared,attempted_us,owner,order,in_flight,engine_us]` by `Samples::row`, and the last line by `closed` or `failed`; `read` and `entry` take those lines and words, and `read` refuses a file that states counters and whose opening or closing line of `load`, `steady` or `saturation` states no `poll_turns`, or whose count falls from a phase's opening line to its closing line, so a file of a client that states no thread for its poll gives no line; `read` takes beside them the earlier form of a driver's file, whose phase lines state no counters and which holds no line of the read-back, and which stands for no candidate. A line that holds the client's names, the header and each opening and closing line, holds at most `NAMED_LINE_MAX_BYTES` of `samples.rs` ahead of its line feed: the writer writes no longer one, and the reader's `HEADER_MAX_BYTES` is that constant. A row's `order` is its call's token, which `Run::spent` of `driver.rs` counts from 0 over the calls of the run that the client admitted, the read-backs among them, and its `in_flight` is the count of requests its loop held in flight directly behind its admission; `admitted` of `schedule.rs` holds both to the file's stamps and to the closing line's count of read-backs, and `held` holds the rows of a closed loop to an `order` that does not fall (`OUT_OF_TURN`). The open loop: each pass of `Run::steady` of `steady.rs` takes every request whose time has come into its waiting calls ahead of its offers, the pass that admits a call answered `busy` among them, and once more behind those offers, for the requests that came due while it made them; offers the waiting calls in the tape's order, each call once between two turns and each behind a reading of the clock that the call keeps as its first attempt through every `busy` answer; and queues the fill of each miss that `Run::turn` of `driver.rs` returns at the place directly behind its miss, ahead of every later GET. `Run::turn` polls the client once and gives every request that poll decided one end. `held` holds the steady rows to these by its refusals `REVERSED`, `PASSED_OVER`, `LEFT_OUT` and `TURNED`, the last through `turned` of `run.rs`. The closed loop walks the saturation section in order: `phases` of `driver.rs` gives `Run::closed` of `closed.rs` row `at % len` of the tape's saturation section until the phase's span has passed, and none where the phase has admitted its row budget with its span still open, which stops the run with no closing line; `closed` starts request `at + 1` only behind the admission of request `at`; `held` holds saturation row `at` to that tape row, each start at or behind the start before it (`BACKWARD`) and ahead of `begin_us` plus `saturation_s` in microseconds (`LATE`). The case `a_file_the_measuring_driver_writes_on_its_stand_in_is_read_at_exit_0` of `crates/kestrike-tools/src/tools/measure_pair/driver_file_tests.rs` runs the driver on its stand-in client and reads the file it wrote with `measure-pair lines` at exit 0, so an edit of the header, a phase line, a row or the last line in `samples.rs` that `read` does not take fails that case. Four more cases of that file run the driver on a client of their own around the stand-in: one holds what the client answers at each bound to the record and the notes, two hold a line of the client's names at the reader's bound and a byte past it, and one holds the forms of a run that did not go clean, a refused steady fill and a miss in the saturation, which the reader counts as the rows state them, and the `failed` line of a run that stopped at a hit, which the reader refuses by the line's four members. The cases hold the layout: the stand-in admits every request and decides it at its next turn, so no rule of the loops' order is strained there, and no test holds those to the pair. |
| `crates/kestrike-tools/src/tools/measure_pair/` | `crates/kestrike/src/net/host_pair_tests/hit_gate.rs`, with `retire` of `crates/kestrike/src/net/client.rs` | The passes and turns of the hit gate's client cell, which `read` of `gate.rs` holds a samples file's stamps to. A run starts with no request in flight: `the_client_drives_the_open_loop_hit_gate` gives `open_loop` a client whose session has just opened, so the pass that first tries the first GET admits it, both stamps being that pass's one clock reading, and `read` refuses a line 0 admitted behind its first attempt. A pass runs one turn, which gives one end to every GET it decides: each pass of `open_loop` stamps the first attempt of every GET whose intended send has come, admits the stamped GETs in order as far as the client takes them and calls `turn`, which runs one client turn and stamps every GET that turn decided with one reading taken behind it; `turned` of `run.rs` finds two ends of earlier lines that differ, at or behind a line's intended send and ahead of its first attempt, and `read` refuses that line. The pass that retires a GET that ended in an error can run further turns, each at or behind that GET's end: `open_loop` calls `turn` again until `retire` returns true, and `retire` returns false until the GET's CANCEL, where it holds one, was sent; so where earlier lines ended in an error ahead of the later of the two earliest such ends, `read` holds the two only where the earlier stands at or behind the instant that `second_pass` of `gate.rs` gives, the second of the two earliest instants behind the greatest end of those errors at which an earlier line is first tried or admitted. Two cases hold the pair on one kept file, `crates/kestrike/src/net/host_pair_tests/fixtures/hit-gate-samples.jsonl`: `a_simulated_run_writes_the_kept_samples_file_byte_for_byte` of the cache crate's file holds the text that a simulated run's `open_loop` and `write_samples` make to that file byte for byte, and `a_samples_file_the_cell_s_simulated_run_wrote_is_read_at_exit_0` of `crates/kestrike-tools/src/tools/measure_pair/gate_tests.rs` hands the file to `measure-pair lines` at exit 0, so an edit of the cell's loop or layout fails the first until the kept file follows it, and the second where `read` does not take the file that follows. The kept run is a clean simulated run of 24 hits over two request slots, which strains no rule of a pass that retires an error. |
| `crates/kestrike-tools/src/tools/measure_pair/gate.rs` | `crates/kestrike/src/net/host_pair_tests/hit_gate.rs` | The layout of the hit gate's samples file, which the cache crate's client cell writes and the tool `measure-pair` reads. `write_samples` of the cache crate's file writes one header object of ten members (`workload`, `records` as a list of `[body, metadata]` sizes, `weights`, `rate`, `requests`, `seed`, `previous`, `slots`, `source` and `started_unix_ms`), then one line `[intended_us, attempted_us, admitted_us, end_us, record, stratum, source]` a GET in request order, each ended by a line feed; `Plan::intended_us` places request `i` at `floor(i * 1,000,000 / rate)` microseconds behind the first, and `Plan::record` draws its record from the first SplitMix64 output of the state `seed + i` over the workload's weights. `open_loop` admits a GET only where the client's table of `SLOTS` request slots, the header's `slots`, holds a free one, stamps `admitted_us` with the time of that pass and `end_us` with the end of the turn that decided the GET, and frees a GET's slot only behind that end, so no more GETs than `slots` stand between admission and end at one instant. `read` of the Rust module holds a file to those ten members, to one line a request, to a line's seven members with its times in order, to that schedule and to that draw, through `HEADER_KEYS`, `parse`, `Sample` and `draw` of `crates/kestrike-tools/src/hit_gate/`, the items the hit gate's judge holds the same file to in `bound_samples` of `crates/kestrike-tools/src/hit_gate/binding.rs`. Rules that are `read`'s or the command's and not the binder's, these among them: a line whose `source` is not the header's is refused, where the binder takes it and the judge's figures pool the header's source alone; `previous` is a JSON text, `none` or 64 lowercase hexadecimal digits by `DIGEST`, where the binder matches the text form of any value; the header's `requests` is at most `MAX_REQUESTS` of the judge's constants, 4,194,304, the largest count that `Plan::checked` of the cache crate's file takes by its own `MAX_REQUESTS` and that the judge holds in its qualification, so 4,194,305 is the first count refused; the header's `slots` is the most GETs between admission and end at one instant; line `i` is first tried and admitted at or behind line `i - 1`; no earlier line is first tried or admitted at or behind line `i`'s intended send and ahead of its first attempt, since `open_loop` reads its clock once a pass and gives that reading as the first attempt to every GET whose intended send has come and as the admission to every GET the pass admits; the rules of the first GET's admission, of a pass's one turn and of an error's retirement, which the row of `crates/kestrike-tools/src/tools/measure_pair/` against the same file states; the header's `workload` is `request-weighted` or `large-object`; and line 1 holds at most 65,536 bytes, is read first by `measure::reader`, and every other line holds at most 4,096. One case holds the two files together for the names a header's `workload` may take, `the_workloads_a_header_may_name_are_the_rows_of_the_cell_s_table` of `crates/kestrike-tools/src/tools/measure_pair/gate_tests.rs`, and two hold the layout on one kept file of a simulated run, which the row of `crates/kestrike-tools/src/tools/measure_pair/` against the same file names; the other cases of that file make their file with the judge's `draw`, the cache crate's case `the_schedule_draws_records_by_the_workload_weights` pins its own draws and intended sends, and the first run of the tool on a file that a cell wrote on a device is the measurement cell's. A change of the layout in the cache crate's file changes `HEADER_KEYS` or the readers of both the judge and this module. |
| `crates/kestrike-tools/src/tools/measure_raw/` | `crates/kestrike-tools/src/measure/fio.rs` | The seconds of a workload's timed sections: `timed_s` of `crates/kestrike-tools/src/tools/measure_raw/run.rs` gives three of `durations.steady_s` and two of `durations.saturation_s`, the `runtime=` values of the job file that `jobs` of the measure module prints, each section behind a stonewall. `the_timed_seconds_are_the_runtimes_of_the_job_file` of `crates/kestrike-tools/src/tools/measure_raw/run_tests.rs` sums the `runtime=` lines of `fio::job_file` for the golden workload. The prefill, the job file's first section, writes the span in blocks of 1 MiB and holds no `runtime=`: `prefill_s` of the tool's `run.rs` counts it by the span, one second for each 4 GiB, rounded up, and `the_prefill_s_seconds_are_one_for_each_four_gib_of_the_span_rounded_up` of the same case file reads that section of `fio::job_file` for the golden workload. |
| `crates/kestrike-tools/src/tools/measure_raw/` | `crates/kestrike-tools/src/measure/fio.rs` | The fio release the raw judge takes, `fio-3.32`: `RELEASE` in both. `judged` of the measure module holds the `fio version` member of fio's output to it, behind fio's run, and `taken` of `crates/kestrike-tools/src/tools/measure_raw/run.rs` holds the one line the fio program writes for `--version` to it, ahead of fio's writes. `the_release_the_command_takes_is_the_one_the_judge_takes` of `crates/kestrike-tools/src/tools/measure_raw/run_tests.rs` gives the judge an output that states another release and reads the judge's refusal, which names the judge's release, and gives it an output that states the tool's release, which the judge reads past. |
| `crates/kestrike-tools/src/tools/measure_raw/` | `crates/kestrike-tools/src/measure/judge.rs` | The form of a `MEASURE` line: `render` of the judge's `Line` prints `MEASURE {"target": "<kind>.<name>", "value": V, "low": L, "high": H}` with each number as digits alone or as digits, a point and three or six digits. The raw judge prints a latency target as one value of three decimals in all three places and a rate target as whole numbers, and `measured` of `crates/kestrike-tools/src/tools/measure_raw/record.rs` takes a line of exactly that print in the form of its target. `the_judge_s_own_lines_are_taken_for_the_targets_the_run_names` of `crates/kestrike-tools/src/tools/measure_raw/record_tests.rs` reads `crates/kestrike-tools/tests/measure/raw-measures.txt`, the lines the judge's own cases hold its print to. |
| `crates/kestrike-tools/src/tools/measure_raw/` | `crates/kestrike-tools/src/process.rs` | The pauses of a poll: `until` of `crates/kestrike-tools/src/tools/measure_raw/bounded.rs` runs its step, then reads its limit and its stop, and pauses from `FIRST_PAUSE` doubling up to `POLL`, as `polled_while` of the process module does; the tool imports both constants. `until` takes its limit as an instant of the monotonic clock, as the process module's private `polled_until` does, where its `polled` takes a duration that it adds to a clock reading of its own. No test holds the pair. |
| `crates/kestrike-tools/src/tools/measure_raw/` | `crates/kestrike-tools/src/tools/lane_supervise/supervise.rs` | The time a supervisor takes beside its limit: `OVERHEAD_S` of `crates/kestrike-tools/src/tools/measure_raw/run.rs` is the sum of `PROBE_S`, `LAUNCH`, `GRACE` and `REAP`. The tool imports `PROBE`, `LAUNCH`, `GRACE` and `REAP` from the supervisor. `PROBE_S` is twice `PROBE`, for the two waits of `PROBE` in `probed` of the supervisor; no test holds that count of two. The tool holds each child to a bound of its own, so a supervisor that takes longer is stopped and the command's limit holds. |
| `crates/kestrike-tools/src/tools/measure_raw/` | `crates/kestrike-tools/src/tools/measure_judge.rs` | The members of a run receipt of form 1: `RECEIPT_KEYS`, `DEVICE_KEYS` and the form number stand in both, and `bound` of `crates/kestrike-tools/src/tools/measure_raw/record.rs` reads a receipt by the rules of the judge's `RunReceipt::read`, which is private to the judge's file. Both hold the device's word to the name of a descriptor, `/proc/self/fd/0/N`, through the judge's `held_number`. `bound` also forms the six words that form 1 states as `arguments` (the program, `--filename=` with the device's word, `--size=` with the span, `--output-format=json`, `--output=` with the samples' name, and the job's name) as `invocation` of the judge's file does, and holds the receipt's `arguments` to them; like the judge's `output_bound`, the tool compares the samples' global file name with the device's word. `stated` of the tool's `record.rs` reads that name and the fio version from one parse of the samples, from their first `{`, where the judge's `fio::global_name` strips the notice lines the workload predicts; samples whose name does not read bind no receipt in the tool. `a_run_over_a_regular_file_leaves_its_files_and_prints_the_judge_s_lines` of `crates/kestrike-tools/tests/measure_raw.rs` runs the tool over the receipt that `measure-judge fio-run` itself published, so a word the two form differently refuses that run. |
| `crates/kestrike-tools/src/tools/measure_raw/` | `crates/kestrike/src/storage/device/spdk/hardware_tests/cell/record.rs` | The names under which a measured run leaves its samples and its record in the state directory, `cell-samples` and `cell-record`: `SAMPLES` and `RECORD` of `crates/kestrike-tools/src/tools/measure_raw/state.rs` and of the cell's file. `the_samples_and_record_names_are_the_cell_s_declared_names` of `crates/kestrike-tools/src/tools/measure_raw/state_tests.rs` reads the cell's two declarations as source text, each as a whole line that stands once. The tool's record also holds members under the cell record's names (`form`, `run`, `kind`, `class`, `commit`, `tools_sha256`, `workload_sha256`, `samples_sha256`, `measures` and `exit`), and the tool reads variables under the names `crates/kestrike/src/storage/device/spdk/hardware_tests/cell/inputs.rs` reads (`KESTRIKE_CELL_RUN`, `KESTRIKE_CELL_CLASS`, `KESTRIKE_CELL_COMMIT`, `KESTRIKE_CELL_DEVICE`, `KESTRIKE_CELL_BYTES`, `KESTRIKE_CELL_STATE`, `KESTRIKE_CELL_LIMIT_S`, `KESTRIKE_CELL_WORKLOAD`, `KESTRIKE_CELL_TOOLS` and `KESTRIKE_CELL_TARGETS`). Five forms of `crates/kestrike-tools/src/tools/measure_raw/inputs.rs` copy the cell's rules: the four class words (`CLASSES` in both), the limit's range of 1 to 604800 (`LIMIT_MAX_S` and the cell's `MAX_LIMIT_S`), the run's name of 1 to 64 of `A-Z a-z 0-9 . _ -`, the commit's 40 lowercase hexadecimal digits, and a number of decimal digits with leading zeros taken (`number` and the cell's `Reader::number`). No test holds those member names, variable names or forms to the cell's. |
| `crates/kestrike-tools/src/tools/measure_raw/disk/spdk.rs` | `crates/kestrike/src/bind/`, with `crates/kestrike/src/bin/kestrike-bind.rs` | What `measure-raw` takes of a `kestrike-bind` that it started. The name of the bind's record in the state directory (`MAPPINGS` and `MAPPINGS_NAME` of `mappings.rs`) and its keys `nvme.bdf`, `nvme.nsid`, `nvme.serial` and `nvme.capacity`, which `Seat::holds` compares with the marked drive. The model by which an EBS volume is known (`EBS_MODEL` in both). The first words of a line on standard error: the refusals of a drive (`REFUSALS`), the two answers of a drive in use (`IN_USE`), the lines that can stand ahead of the answer (`NOTICES`) and the value `unreadable`, by which `kind-model` and `kind-pci` are no refusal. `the_words_that_this_road_takes_of_kestrike_bind_stand_in_the_binder_s_sources` of `crates/kestrike-tools/src/tools/measure_raw/disk/command_spdk_tests.rs` finds each of these words in the binder's sources as text, and the keys and the format that the cases' stand-in for the binder writes. It starts no `kestrike-bind`, so no test holds the exit status of an answer or the order of its lines. |
| `crates/kestrike-tools/src/tools/measure_raw_pair/command.rs` | `crates/kestrike/src/storage/device/spdk/hardware_tests/raw_volume.rs` | The suffix of a samples file's second name: `PENDING` in the Rust module, in the case's file and in `crates/kestrike/src/net/host_pair_tests/raw_wire.rs`. `samples` of the module and `placed_below` of each case refuse a path under it. `the_reader_s_limits_are_the_raw_cases_declared_limits` of `raw_tests.rs` requires the declaration once in each case file, with the module's text. |
| `crates/kestrike-tools/src/tools/measure_raw_pair/plan.rs` | `crates/kestrike/src/storage/device/spdk/hardware_tests/raw_volume.rs` | The names and the order of the plan's eight lines and the form of a line, a name and its values separated by single spaces: `NAMES` and `text` in the Rust module, `PLAN` and `Plan::read` in the case's file, and the same two in `crates/kestrike/src/net/host_pair_tests/raw_wire.rs`. Equal literals hold the pair: the `expected` text of `the_plan_is_one_line_for_each_figure_in_the_plan_s_order` in `plan_tests.rs` is `PLAN_TEXT` of `raw_volume_tests.rs` and of `raw_wire_tests.rs`, byte for byte. `the_reader_s_limits_are_the_raw_cases_declared_limits` of `raw_tests.rs` reads both case files as source text and requires `PLAN` once in each, outside comments, with the names of `NAMES` in their order. The plan's digest: each case writes the SHA-256 of the plan file's bytes into the header's `facts` as `plan_sha256`, and `facts` of `raw.rs` holds it to the SHA-256 of `text`'s output. Equal literals hold the pair: `PLAN_SHA256` of both companions and the digests of `the_reader_opens_the_headers_the_raw_cases_fixtures_hold`. |
| `crates/kestrike-tools/src/tools/measure_raw_pair/raw.rs` | `crates/kestrike/src/net/host_pair_tests/raw_wire.rs` | The form of the wire's raw samples file, which the pinger's `run` and `part` write and `Opened::open` and `Opened::read` hold a file to: the header's members and its `facts`, the parts `open`, `hit-1`, `hit`, `fill-1` and `fill` with their depths and order, the member `counters` behind the stamp of each of a rate part's two lines, and a row's six members with the operations `hit` and `fill` and the outcomes `ok` and `lost`. The DATA datagrams of an object stand on both sides, `ceil((body + metadata) / 8192)`: `datagrams` over `DATA_LEN` in the case's file, `DATA_BYTES` in the Rust module. No test holds the pair but for a rate part's two lines: `the_wire_case_s_written_lines_of_a_rate_part_are_lines_the_reader_takes` of `raw_tests.rs` reads the companion as source text and requires that the reader takes the opening line and the closing line the companion holds `part` to, and refuses each without its `counters`. The tool's other cases read files that `samples` of `raw_tests.rs` makes, and the case's cases compare what it writes with their own literals. The loss second, 1,000,000 microseconds from the send: `LOST_US` in both files. The rows of a part, 33,554,432: `PART_ROWS` in the case's file, `bounds::COUNT_MAX` in `Opened::read` and in `open_rows` of `schedule.rs`. The DATA datagrams of one object, 64 at most: `STRIPE` in the case's file, `STRIPE_DATAGRAMS` in the Rust module. Equal edges hold the pair: the companion takes 524,288 bytes and refuses 524,289, and `a_file_of_an_object_longer_than_its_raw_case_takes_is_refused` takes 64 datagrams and refuses 65. A row's longest span, `u32::MAX` microseconds: the `u32` of `Stamp::span_us` in the case's file, `SPAN_MAX_US` in the Rust module, which refuses a longer row. The exchanges in flight, 1,024 at the most: `SLOTS` in both files, which the Rust module holds the wire's open part to. The span of a rate: the cases start a row of a rate part only on a turn that begins inside `saturation_s` (`closed`, `duration_us`), and `saturation_us` of the Rust module with `rate` of `derive.rs` count a row that ends inside that span from the part's begin. No test holds the pair. The declared limits: `the_reader_s_limits_are_the_raw_cases_declared_limits` of `raw_tests.rs` reads the case's file and `crates/kestrike/src/net/geometry.rs` as source text and requires each of these declarations once, as a whole line outside comments and literals, stating the number of the Rust module's side: `SLOTS` (`SLOTS`), `LOST_US` (`LOST_US`), `STRIPE` (`STRIPE_DATAGRAMS`), `COUNTERS` (`COUNTERS`), `PART_ROWS` (`bounds::COUNT_MAX`), `ROWS_PER_SECOND` (`ROWS_PER_SECOND`), `DATA_LEN` as `FRAGMENT_LEN`, which the file takes by its `use` of the geometry's constant, with the geometry's `FRAGMENT_LEN` of 8,192 (`DATA_BYTES`), and the field line `span_us: u32,` (`SPAN_MAX_US`). The rows a case stores of a part, which bound a rate part: `part_rows`, `room` and the refusal of a filled part in `run` in the case's file, `storage` and `rows` in the Rust module; the same case requires each line of the case's rule once. |
| `crates/kestrike-tools/src/tools/measure_raw_pair/raw.rs` | `crates/kestrike/src/storage/device/spdk/hardware_tests/raw_volume.rs` | The form of the volume's raw samples file, as the row above states it for the wire but for the member `counters`, with the parts `open`, `read-1`, `read`, `write-1` and `write`, of which the file of a run that wrote nothing holds the first three, the operations `read` and `write`, the outcomes `ok` and `error`, the page lines of the two readings of the volume's statistics page at each part with the look ahead of a later part, which the case writes by the functions of `crates/kestrike/src/storage/device/spdk/page_reading.rs`, the one writer of a reading's lines for the case and for the ask of a lab owner's word `page`, with the bound `BOUND_US` that a constant assertion of the case's file holds equal to its `PAGE_BOUND_US` and that the ask holds three times over as its own bound, and the line of the held reads behind the open part of a run that held one. Two readers read the lines of one reading, the three of a reading that returned a page and the one of a reading that gave none: `Opened::paged` reads a volume's file, and `grouped` of `crates/kestrike-tools/src/tools/measure_pair/driven.rs` reads the two groups that a measuring driver's file holds around its saturation. The two share the parse of a reading's first line, `reading` of the Rust module, and of a line of bins, `bins`. Each reader assembles a group by its own rules, names the two lists of bins itself and admits the states by its own set: `grouped` takes each state of `STATES`, and `Opened::failed` holds a state to the raw volume case's rules of a file. A third check holds the same lines ahead of the driver: `formed` of `crates/kestrike/benches/end_to_end/page.rs` holds each answer of the `page_command` of `kestrike-end-to-end` to the case's own spelling of one reading, under the word of the asked edge, before the adapter hands the lines to the driver. It takes a part of what `reading` and `bins` take: no space, each number in its own digits within `u64`, at most 64 bins a histogram (`BINS_MAX` there, `PAGE_BINS` in the Rust module) with a count within `u32`, a state of the five (`STATES` in both), and a reason with no quote, no backslash and no control character. Equal literals hold the pair: `OPEN` and `CLOSE` of `crates/kestrike/benches/end_to_end/page_tests.rs` are those of `crates/kestrike-tools/src/tools/measure_drive/page_tests.rs`, `CLOSE_PAGE` of the first is the three lines that `page` of `crates/kestrike-tools/src/tools/measure_pair/page_tests.rs` gives for that file's `CLOSE` at the close, and the four lines of a close with no answer in `crates/kestrike/benches/end_to_end/program_tests.rs` are the lines that `the_reader_takes_a_reading_that_gave_none_of_a_file_the_driver_wrote` of `crates/kestrike-tools/src/tools/measure_pair/page_tests.rs` drives through the driver and `grouped`. No test reads the program's states or its bound of bins from the Rust module. Three figures stand on both sides: the 4,096-byte unit (`UNIT`, `UNIT_BYTES`), the driver's largest command of 256 KiB (`BUFFER`, `COMMAND_MAX_BYTES`) and the rounding of an object's bytes to the device's block (`length`, the `facts` check). No test holds the rounding; the declared limits below hold the other two. A row's longest span, `u32::MAX` microseconds: `poll` ends the case above it, `SPAN_MAX_US` refuses it. The rows of a part: `PART_ROWS_MAX`, `bounds::COUNT_MAX`. A plan whose `raw_flush` is true: `Shape::of` and `facts` refuse it. The commands of one object, 255 at most: the `u8` of `Stamp::left`, which `Shape::of` refuses above, and `COMMANDS_MAX` in the Rust module. Equal edges hold the pair: the companion takes `255 * 4096` bytes at a transfer of 4,096 and refuses a byte more, and the tool's case refuses 256 commands by the count and 255 by the queue. The span of the volume, 95 GiB at most: `SPAN_GIB_MAX` in both files, which `Shape::of` and `facts` refuse above. Equal edges hold the pair: both companions take 95 GiB and refuse 96. The queue the case asks its driver for, four commands an object of the concurrency and 64 at least: `QUEUE`, `QUEUE_PER_OBJECT` and `queue` in both files. `Shape::of` refuses a plan whose `concurrency` objects of the longest class take more commands than the granted queue, which is the asked one or a shorter one; `facts` refuses a header whose objects take more than the asked queue, and `rows` an open row whose class's commands, with one command for each row in flight at its start, pass that queue. Equal values hold the pair: `queue` of 1, 16, 17 and 1,024 gives 64, 64, 68 and 4,096 in both companions. The fit of the span in the device and the granted queue stand in the case's file alone. The span of a rate: the cases start a row of a rate part only on a turn that begins inside `saturation_s` (`closed`, `duration_us`), and `saturation_us` of the Rust module with `rate` of `derive.rs` count a row that ends inside that span from the part's begin. No test holds the pair. The declared limits: `the_reader_s_limits_are_the_raw_cases_declared_limits` of `raw_tests.rs` reads the case's file as source text and requires each of these declarations once, as a whole line outside comments and literals, stating the number of the Rust module's side: `UNIT` (`UNIT_BYTES`), `SPAN_GIB_MAX` (`SPAN_GIB_MAX`), `BUFFER` (`COMMAND_MAX_BYTES`), `QUEUE` (`QUEUE`), `QUEUE_PER_OBJECT` (`QUEUE_PER_OBJECT`), `PART_ROWS_MAX` (`bounds::COUNT_MAX`), `ROWS_PER_SECOND` (`ROWS_PER_SECOND`), `PAGE_BOUND_US` (`PAGE_BOUND_US`), and the field lines `left: u8,` (`COMMANDS_MAX`) and `span_us: u32,` (`SPAN_MAX_US`). The rows a case stores of a part, which bound a rate part: `part_rows`, `Rig::full` and the refusal of a filled part in `run` in the case's file, `storage` and `rows` in the Rust module; the same case requires each line of the case's rule once. The first turn of a rate part: `closed` in the case's file starts rows until the part's depth is in flight, ahead of that turn's one pick of completions, and `poll` reads the clock for a row's end only behind a pick. `Batch` in the Rust module states it again for a volume's file: it refuses a rate part at its depth-th row where that row starts behind the end of a row before it, and at its closing line where the part holds a row and fewer rows than its depth; a row that ends in the microsecond of the depth-th start is read, a part with no row is read, and a wire's part has no floor. Equal edges hold the pair: `a_rate_part_keeps_its_depth_in_flight_behind_every_completion` of `raw_volume_tests.rs` holds that row `n` below the depth starts with `n` rows in flight, and the tool's cases refuse the part `read` and the part `write` with their rows one behind another at the fourth row and a part of three rows at its closing line. That a part kept its depth in flight between its first rows and its last stands in the case's file alone. |
| `crates/kestrike-tools/src/tools/measure_raw_pair/schedule.rs` | `crates/kestrike/src/net/host_pair_tests/raw_wire.rs` | Which tape rows a part follows: the open section's rows with an offset below `steady_s` seconds, a key at or above the population as a fill (`Tape::read` and `open` in the case's file, `Schedule::of` in the Rust module), and a rate part's classes in a cycle over its section, each row intended at its start, in start order and at most the depth in flight, for `saturation_s` or longer, with at most the depth of rows that end at or behind `saturation_s` and no row started behind the first such end (`closed` and `part` in the case's file, `expected`, `sample`, `Flight`, `Drain` and `part` of `raw.rs`). The same rules stand in `raw_volume.rs`, where a run that wrote nothing follows the open section's rows of a key of the population alone and no write part (`Tape::without_writes` in the case's file, `Opened::open_rows` of `raw.rs`), and whose turn that starts a row leaves the depth in flight ahead of its pick (`Rig::closed`): `Drain::closes` holds a volume's rate part whose last row starts at or behind `saturation_s` to exactly the depth of rows that end there. No test holds the pair. The tape's digest: each case writes the SHA-256 of the tape file's bytes into `facts` as `tape_sha256`, and `Opened::read` holds it to `Schedule::tape_sha256`. Equal literals hold the pair: the digest of the small workload's tape of seed 1 in both companions and in `the_reader_opens_the_headers_the_raw_cases_fixtures_hold`. |
| `crates/kestrike-tools/src/tools/native_install/answer.rs` | `crates/spdk-sys/native/install.sh` | The lines of the word `answer` and the sanitizer's word. The word prints each word of an answer on a line of its own, which the reader of `crates/kestrike-tools/src/tools/native_install/reader.rs` holds free of white space. `record` of the script reads the flags' lines with `mapfile -t` and takes the install as an ASan install where one whole line of the answer for libdpdk's static libraries is `-lasan` (a pattern of the shell over the answer between two line feeds, which starts no process), as `sanitizer` of `crates/spdk-sys/native/select.rs` takes it where one word of that answer is `-lasan`; `native_identity` of `scripts/rust-lane.sh` reads the same lines by the same test. `record_refuses_an_install_whose_core_no_install_record_holds` of `crates/spdk-sys/src/select_tests.rs` holds `record`'s side over the real `pkg-config`, and `an_asan_install_needs_rust_address_and_an_ordinary_install_takes_rust_only_sanitizers` the selector's; no case compares the three as text. `crates/spdk-sys/regenerate.sh` reads the same lines by the same test. |
| `crates/kestrike-tools/src/tools/native_install/cleared.rs` | `crates/spdk-sys/native/install.sh` | The variables a build records: `KEPT` of the Rust module ends in `CC`, `CFLAGS` and `LDFLAGS`, which the word `cleared` passes to `configure` and `make` with the three before them, and `build` of the script exports those three, gives `configure` and `make` its `CC` with the build tree's prefix map behind it, and writes the three as its shell holds them into the `env` line of `build-inputs.txt`. `the_build_starts_configure_and_make_under_its_kept_variables_whatever_its_caller_exports` of `crates/spdk-sys/src/select_tests.rs` holds the names the stand-ins start under, the `env` line and the module's six names, and `built_as` of that file holds the `CC` each stand-in starts under and the `CXX` word of `make` to one map. |
| `crates/kestrike-tools/src/tools/native_install/digest.rs` | `crates/spdk-sys/native/select.rs` | The prefix rule of a header digest: `record_prefix` of the Rust module, which the word `digest-prefixes` answers `crates/spdk-sys/native/install.sh record` by, and `prefixes` of `select.rs`, which the build script of `spdk-sys` takes its digest words from, each take the record's include root from the first word of its target line that starts with `-I` and is not `-Inative`, the line split into words at each ASCII space and at no other byte: the root is that word without its `-I`. Each gives the record's prefix, that root without its final `/include`, where the install's include root is its prefix and `/include` byte for byte, and no prefix otherwise. The build reads a record only where its stored line is words of the answers' word bytes parted by single spaces, so `prefixes` meets no NUL byte and no tab. `record` hands `digest-prefixes` a stored line that the word `target-line` held to that form first. `the_build_and_the_tool_s_word_give_one_answer_for_each_row_of_the_prefix_rule` of `crates/spdk-sys/src/select_tests.rs` gives one table of rows to both, the word started through the checkout's launcher. The install's include root and prefix reach both holders as the one word of an answer that the reader of `crates/kestrike-tools/src/tools/native_install/reader.rs` gave, so neither meets a byte outside `0x21` to `0x7E`. |
| `crates/kestrike-tools/src/tools/native_install/lookups.rs` | `crates/kestrike-tools/src/bounded_start.rs` | The witness of the group's stop, by which each decides ahead of its first spawn whether `stop_group` can hold a leader on this host: `stoppable`, `asked` and `reaped` of both, with `probed` of the start's file and `ended` of the word's module `witness`, which is a copy of the start's check. Both fork a child whose only call is `_exit`, open a process descriptor on it, poll it by its id until it has ended, and pass only where `waitid` through the descriptor then reports the end; `ECHILD`, a running child and an error each refuse, and so does a wait that `EINTR` interrupts 32 times in a row (`TRIES` of both). Both reap the child behind a pass and behind a refusal, with a patience of 10 seconds for the child's end and for its reap (`PROBE` of the start, `PATIENCE` of the word), and send their one signal, SIGKILL to a child that has not ended, through the child's descriptor. The word's copy frames each refusal in the word's own sentence and names a probe where the start names the tool. It is a copy and no call because `bounded_start.rs` and `process.rs` stand under `frozen_paths` of `chaos/project.yaml`. `a_recorded_signal_or_a_refused_process_descriptor_starts_no_stand_in` of `crates/kestrike-tools/tests/bounded_start/ends.rs` holds the start's side on the filters of that directory, and `the_built_word_starts_no_probe_where_a_descriptor_wait_shows_no_ended_child` of `crates/kestrike-tools/tests/bounded_start/lookups.rs` holds the word's side on six of them; the rows `waitpid-refused` and `spent` run on the start alone, and no case compares the two texts. |
| `crates/kestrike-tools/src/tools/native_install/outputs.rs` | `crates/spdk-sys/native/select.rs` | The output an install record names. `recorded` of the build's module takes the text behind `Output: ` on the first line that opens with it, where a line ends at a line feed and a carriage return directly ahead of that line feed is dropped, and refuses a value of another form than 16 lowercase hexadecimal digits, so the build joins no other text to the path of `outputs`. `named` of the tool's module takes a record only where every reader reads it alike: one line that opens with `Output: `, 16 lowercase hexadecimal digits behind it, and a carriage return only directly ahead of a line feed. It reads the record as bytes and decodes the digits of that one line alone, so bytes outside UTF-8 on another line pass it. The word `unnamed-outputs`, whose answer the sweep of `crates/spdk-sys/regenerate.sh` removes, and the word `named-output`, to which `record` of `crates/spdk-sys/native/install.sh` gives its copy and the record it assembled, hold a record to that parse alone, so where `recorded` reads a record a writer took, it reads the output that record names. A record with bytes outside UTF-8 on another line passes both words, and `recorded`, which reads a record as UTF-8 text, ends with an error at it. `OUTPUT` of the envelope reader also ends a line at a lone carriage return and takes the first `Output: ` line with text of no white space, and `native_identity` takes every such line. `the_sweep_keeps_the_output_the_build_script_s_parse_reads_from_each_record` and `the_regeneration_stops_at_a_record_whose_output_line_two_readers_could_read_apart` of `crates/spdk-sys/src/select_tests.rs` give `recorded` and the sweep the same records, and the second states for each record what `recorded` answers. |
| `crates/kestrike-tools/src/tools/native_install/prefix.rs` | `crates/spdk-sys/native/install.sh` | The byte list of a PREFIX: `LISTED` of the Rust module, which the word `prefix` holds PREFIX and its resolved path to, and `LISTED` of the script, which `build` holds the word's answer to before it hands a path to `configure`. `the_install_script_holds_the_byte_list_of_the_tool` of `crates/kestrike-tools/tests/native_install.rs` holds the script to one `LISTED` line with the module's bytes. The second line of the word's answer: `judged` of the Rust module prints `directory` or `parent` and the judged directory's device and inode in decimal, and `build` of the script reads that form, requires each component of the path to be a plain name, and compares the numbers with the line the word `identity` of the same module prints for its working directory, for the parent of a last name it made and for PREFIX as configured. `prefix_prints_the_resolved_path_and_the_judged_directory_and_refuses_with_one_line_at_exit_1` and `identity_prints_the_numbers_of_the_entry_its_path_resolves_to_as_prefix_and_stat_print_them` of the same file hold the built binary's numbers to `stat`'s, and the cases of `crates/spdk-sys/src/select_tests.rs` that run `build` through the launcher hold the script's reading of them. |
| `crates/kestrike-tools/src/tools/native_install/register.rs` | `crates/spdk-sys/native/install.sh` | The text form of an Arm implementer and part: `arm_part` of the Rust module prints the two as `0x41 0xd84`, lower-case hexadecimal fields of two and three digits with one space between, and `build` of the script compares that line as text with its pin `NEOVERSE_V3`. `arm_part_prints_the_pair_that_the_install_script_pins_for_neoverse_v3` of `crates/kestrike-tools/tests/native_install.rs` gives the built binary a Neoverse V3 register and holds the script to one `NEOVERSE_V3` line with the text it prints. |
| `crates/kestrike-tools/src/tools/native_install/sums.rs` | `crates/spdk-sys/build.rs` | The digest of a patch set: `patch_set` of the Rust module, which the word `patches` prints and `crates/spdk-sys/native/install.sh` writes into an install's build record as its `Patches` line, and `commit_patches` of the build script, which takes the digest of the crate's `native/patches` and hands it to the library as `COMMIT_PATCHES`. Both take the SHA-256 of one line for each entry of the directory `patches` whose name ends in `.patch` and opens with no dot, in the byte order of the names, each line the SHA-256 of the file, two spaces, `patches/` with the name and a line feed, and a name that holds a backslash or a line feed behind a backslash with both escaped. Both refuse a selected name that is no UTF-8 or holds a carriage return and a selected entry that is no regular file: the word ends at status 1 and the build fails. The module hashes with the crate `sha2` and the build script with `crates/kestrike-tools/src/measure/sha256.rs`, which it includes by path. `the_build_and_the_tool_s_word_give_one_digest_for_the_commit_s_patch_set` in `crates/spdk-sys/src/select_tests.rs` starts the word through the launcher for the crate's `native` directory and compares its line with the library's constant, and `the_build_takes_the_commit_s_patch_set_by_the_tool_s_rule_on_every_name` runs the compiled build script and the word over one scratch tree, with each of those names and each refusal. |
| `crates/kestrike-tools/src/tools/native_install/sums.rs` | `crates/spdk-sys/native/install.sh` | The form of an archive's line: `line` of the Rust module writes the SHA-256 as 64 lower-case hexadecimal digits, two spaces and the name, behind a backslash for a name it escapes, and `measure` of the script selects the lines it writes to `native-archives.txt` by `^\\?[0-9a-f]{64}  libspdk_` and `^\\?[0-9a-f]{64}  librte_` and prints each line of the word `archives` behind `Archive: `. `measure_lists_every_archive_once_in_byte_order_with_its_digest` of `crates/kestrike-tools/tests/rust_lane_native.rs` runs the script over the tool and holds both outputs to the archives' own digests. |
| `crates/kestrike-tools/src/tools/peak_rss.rs` | `scripts/rust-lane.sh` | The start of the tool as Cargo's runner: `runner_variable` of the lane sets `BUILT` to `target/tools/<host>/debug/kestrike-tools` from its `rustc -vV` line, the path the launcher prints for the binary it built (`scripts/tool.sh`, `printf '%s' "$top/target/tools/$host/debug/kestrike-tools"`), and the lane's `RUN` names `$BUILT . peak-rss run`, the tool's `NAME` and its command `run`; the case `peak_rss::tool::the_lane_s_runner_value_names_the_binary_the_launcher_builds` of the tools crate reads both files as text and fails where the two paths part or the value names another tool. The lane's patterns: the five of `UNIT_TEST_PROCESSES`, which `peak_bound` passes to `own`, and `cargo`, which `compiler_bound` passes to `check`, stand inside NAME's subset, which `peak_rss::tool::each_pattern_the_lane_passes_is_one_the_check_compiles` holds. The lane's host and the launcher's are rustup's toolchain host by two reads, `rustc +$STABLE -vV` and `rustup show`, which agree where the launcher starts. |
| `crates/kestrike-tools/src/tools/reach_measure/hold.rs` | `verification/reach/measure.sh` | The protocol of `reach-measure hold`: the stop end on descriptor 3 and the status end on descriptor 4, which the script's coprocess gives the tool as `3<&0 4>&1`, each a pipe end of its side, whose ownership the binary's `main` passes to the unsafe function `hold`, while the tool's entry `run` refuses the word `hold` with exit 2; `--group` for the batch pool alone; the line feeds that the tool writes to an empty status end, each of which ends one `read` of the script's wait; the grant, the script's read of the first line feed, ahead of which a byte on the stop end, its close or a signal ends the tool with no command started; behind the grant a stop at a byte on the stop end or at its close, where a byte `H`, `I` or `T`, which the script's `HUP`, `INT` and `TERM` traps write, names the script's signal; the drain of the group behind the leader's end with `--group`, whose scans count only where one descriptor of `/proc` gives both the mount ID, from `statx`, and the mount table, and which open that table and each member's record with `O_NONBLOCK` and `O_NOCTTY` and refuse one that is no regular file, with two things outside that check, the blocking read of `self/status` in `own_view` of `crates/kestrike-tools/src/process.rs` and a change of the mounts at `/proc`, a mount over it behind the open of that descriptor and an unmount or a change of its options behind the table's read; the answer, one line of decimal digits behind the reap of the tool's child: 125 first, 128 plus the named signal where a stop was asked and the command's status else, with a second answer for a signal named behind a command's own status; the script's wait in `builtin read` for the first line that is not empty, which it passes to `exit` as the tool wrote it where it is other than 0, and `measure.sh: reach-measure hold gave no status` with 125 where the status pipe ends with no such line and no signal came; the three signals set to ignored ahead of the script's close of its two ends where the answer is other than 0 or missing, so that a signal behind that close leaves the answer; a stop trap that exits with the last line of the status end that is not empty, keeps an answer other than 0 that the script read ahead of it only where the status end gives no further such line, and drops a 0, also one that it reads itself; the tool's exit at the close of the stop end, with 125 where a write of an answer failed; the tool's lines of standard error, each from a thread that blocks SIGXFSZ, so that a standard error at its file size limit leaves the tool's answer, as the script sets PIPE and XFSZ to ignored ahead of its own line of a missing answer. The cases of `crates/kestrike-tools/tests/reach_measure_hold.rs` start the built tool on two pipes of their own and hold the line feeds, the grant, the launch, the named signal, the stop signal and SIGCONT, the SIGKILL 60 seconds behind them, the drain of a group whose member outlives its leader, the two answers, the wait for the close and the answer behind a line that a standard error at its file size limit refuses; the cases of `crates/kestrike-tools/src/tools/reach_measure/hold_tests.rs` and `crates/kestrike-tools/src/tools/lane_supervise/members_tests.rs` hold the scan's one descriptor and its two opens. The cases of `verification/reach/tool/tests/measure.rs` run the script over the built tool and read these through each start's outcome, two of them replace `reach-measure hold` with a stand-in at each of its three starts and send the script one signal behind its read of the stand-in's answer or behind its close of its two ends, others send one signal while the script waits in its status read or in the write of a diagnostic to a full pipe, and one of them fails where the script defines a function beside `clean` and `freeze` or times a `read`; they run in no lane. |
| `crates/kestrike-tools/src/tools/start_form_overlays/table.rs` | `crates/kestrike/src/storage/device/spdk/hardware_tests/cell/start-commit-recipe.md` | The constants of the measuring cell's lay over its start commit, `CELL` of the Rust module, where each stands once for the tool `start-form-overlays`: the start commit; the cell's directory `crates/kestrike/src/storage/device/spdk/hardware_tests/cell/` and the three golden files of `crates/kestrike-tools/tests/measure/` that are laid beside it; the two names of the binding file, `binding.rs` and `binding_start.rs`; the file of test modules with the line `mod warm_cycle;` and the line `mod cell;` that the lay adds ahead of it; and the two patches `warmed.patch` and `tick.patch`, each with its SHA-256 and with the file it changes and that file's SHA-256 behind it. The recipe gives the same lay as shell lines under "Commands" and checks the same four digests. `the_table_s_rows_are_the_cell_as_its_recipe_states_it_and_the_kind_io2_itself` of `crates/kestrike-tools/src/tools/start_form_overlays/tests.rs` reads the recipe as text and requires, for each constant, the recipe's line that states it: the assignments of `start`, `cell`, `measure`, `volume`, `parent` and `overlay`, the `cp` of the binding file, the `sed` line that adds the module's line, the `git apply` of the two patches and the four digest lines. The case holds the text of those lines alone. It runs no line of the recipe, and the recipe's digest of the file of test modules behind the lay, its lock steps, its receipt and its builds stand in no constant of the tool, so they are the editor's to keep. The tool compiles the library's test target in the start tree and publishes nothing, where the recipe builds, probes and publishes the executor. An edit of a constant changes the Rust module and the recipe in one change. A change at or under the cell's directory, to one of the three golden files, to the root `Cargo.lock` or to a file of the tool's directory is checked by `bash scripts/tool.sh start-form-overlays` before it is pushed ([The tool start-form-overlays](#the-tool-start-form-overlays)). |
| `crates/kestrike-tools/src/tools/weaken_orderings/execute.rs` | `scripts/rust-lane.sh` | The GenMC lane's deadlines: `GENMC_DEADLINE`, the sum of a case's `deadline 5m` for its `cargo check` and `deadline 15m` for its checker, and `GENMC_SETUP`, the lane's `deadline 40m` for the checker's provisioning plus 5 minutes; and `STOP_GRACE`, 45 seconds, which outlasts the stop of a lane's command by the tool `lane-supervise`: the 30 seconds of `GRACE` and the 10 seconds of `REAP` in `crates/kestrike-tools/src/tools/lane_supervise/supervise.rs`, and up to one second for each line the tool writes. A constant assertion beside `STOP_GRACE` fails the build where `STOP_GRACE` is at or below the sum of `GRACE` and `REAP`. |
| `crates/kestrike-tools/src/tools/weaken_orderings/pins.rs` | `scripts/rust-lane.sh` | The codegen units and the LTO setting of the loom tests' release build of the library test target: `LIBRARY_TEST_UNITS` and `LIBRARY_TEST_LTO` in both, 16 and `false`, which the lane exports and the tool sets as `CARGO_PROFILE_RELEASE_CODEGEN_UNITS` and `CARGO_PROFILE_RELEASE_LTO` in `lane_env`. `every_tool_that_builds_the_library_test_target_in_release_names_one_unit_count` of `crates/kestrike-tools/tests/rust_lane_loom.rs` reads both and fails where they differ; it also reads `CODEGEN_UNITS` of `crates/kestrike-tools/src/scan_tag_compare/run.rs` and `LIBRARY_TEST_UNITS` and `LIBRARY_TEST_LTO` of `crates/kestrike-tools/src/test_run/run.rs`, the values of the tool `reproduce-test`. |
| `crates/kestrike-tools/src/tools/weaken_orderings/run.rs` | `scripts/tool.sh` | The files the launcher builds the tool from, which a run's `HEAD` check holds against `HEAD`: `JUDGING` in the Rust module lists `crates/kestrike-tools`, the root `Cargo.toml`, `.cargo/config.toml`, `scripts/tool.sh`, `.github/workflows/agent-checks.yml`, whose `STABLE` pin the launcher reads, and the root `Cargo.lock`, from which the launcher's `cargo build --locked` resolves the tool's dependencies. |
| `crates/kestrike-tools/src/tools/weaken_orderings/runner.rs` | `scripts/rust-lane.sh` | The paths the GenMC lane builds from a case's name: the directory `run-<case>` beside the kernel package, which the lane removes and makes, and the evidence files `genmc-<case>.*` and `check-<case>.txt`. `Runner::genmc` in the Rust module holds each name to `is_case_name` of `crates/kestrike-tools/src/genmc/names.rs` before it starts the lane; the lane script takes the name as given. `Runner::genmc` also holds the comparison of roots that the row of `crates/kestrike-tools/src/genmc/evidence.rs` lists. |
| `crates/kestrike-tools/src/verify_receipts/command.rs` | `scripts/rust-lane.sh` | The line by which the workspace lane says that each of its lab commands returned 0, `lab commands ended: every command returned 0`. The lane appends it to `lab-test.txt` of the evidence behind `lab-refused-empty`, the last probe of the lane case of the lab guard, where the log's name holds a regular file and no link, and `LAB` of the Rust module holds the line and its opening, `lab commands ended`, by which `listed_gap` requires the line once and as the log's last for the credit of a workspace receipt. `END` of `crates/kestrike-tools/tests/mount_cases/lab.rs` states the line a third time: the cases of that file end a whole log with it and hold the credit to it through the built tool, `the_lane_case_of_the_lab_guard_starts_the_lab_built_binary_and_requires_three_refused_builds` of `crates/kestrike-tools/tests/rust_lane_text.rs` holds the lane's write to that constant and to its place, and `the_lane_writes_the_end_line_behind_the_last_probe_alone_and_through_no_link` of `crates/kestrike-tools/tests/rust_lane_deadline.rs` runs the lane's lines over stand-in probes. The opening stands in the Rust module alone, since the lane writes no line that says another thing. |
| `crates/kestrike-tools/src/verify_receipts/lane_end.rs` | `scripts/rust-lane.sh` | The end a checker lane records behind its judge: `rc11`, `genmc`, `verus`, `kani`, `tlc` and `quint_judge` of the lane script set `LANE_JUDGED` behind a credit, the script's last line then writes `exit.txt` of the evidence, `0` and one line feed, and `fail` writes `failure.txt`; the second set of `rc11` has a directory of its own, whose `exit.txt` its judgment writes. The Rust module takes the lanes from `CHECKERS` and reads `failure.txt` alone for the two of `TAG_COMPARE`, whose start removes an earlier one; `EXIT`, `FAILURE` and `SHARDS` name the two files and the directory of a join's shards. `a_tlc_lane_writes_its_0_behind_every_check_of_the_lock_and_the_checkout` of `crates/kestrike-tools/tests/rust_lane/evidence.rs` runs the script and holds that one line of it writes the `0`, `a_join_whose_judge_writes_a_report_ends_with_its_reason_or_keeps_the_new_report` of `crates/kestrike-tools/tests/rust_lane_quint.rs` holds the join's `pending`, `a_join_stopped_in_its_removal_leaves_no_receipt_without_its_end` of that file the order of its removal, and `a_completed_receipt_of_a_lane_that_records_its_end_is_credited_by_an_end_of_0_alone` of `crates/kestrike-tools/src/verify_receipts/credit_tests.rs` holds the reader. No case compares the script's lanes with `CHECKERS`: a lane of the six that sets no `LANE_JUDGED` leaves no `0`, so `credit` refuses its receipt. The tag comparison lanes set none, since `credit` does not read their `exit.txt`, and a hosted Quint join passes with neither file. |
| `crates/kestrike-tools/src/verify_receipts/receipt.rs` | `scripts/rust-lane.sh` | The record of the commit a lane runs on, `commit.txt` of the evidence: `commit_record` of the lane script writes the id of the commit `HEAD` names and one line feed, and `COMMIT_RECORD` and `other_commit` of the Rust module name the file and hold its bytes to a revision and one line feed, for the receipt step and, through `recorded_commit` of that module, for `credit`, for the barrier scan's judgment and for `ran_on` of `crates/kestrike-tools/src/verify_receipts/row.rs`. `crates/kestrike-tools/src/judge_tlc/derive.rs` takes the name from that constant and holds the form in its own `ran_on`, and no source digest covers it: the digest that the TLC judge records is of `crates/kestrike-tools/src/tla_check/`. The cases of `crates/kestrike-tools/tests/rust_lane/commit.rs` run the script's two functions in a scratch repository and read the record's bytes; `the_receipt_step_binds_the_commit_record_of_its_revision_and_refuses_another` of `crates/kestrike-tools/src/verify_receipts/receipt_tests.rs` and `a_commit_record_is_bound_by_its_digest_and_one_of_another_commit_credits_no_case` of `crates/kestrike-tools/tests/judge_tlc/refusals.rs` hold the two readers to that form. No case reads the script's file name against the constant. |
| `crates/kestrike-tools/src/verify_receipts/row_workspace.rs` | `scripts/rust-lane.sh` | The lane's two builds of library test targets: the arrays `library` and `tools_library` of the lane script and the words `test --locked --workspace --no-run --lib` of its build steps, which `LIBRARY_SELECTIONS`, `LIBRARY_BUILD` and `excluded` of the Rust module name and read; `a_rerun_s_two_builds_of_library_tests_are_the_lane_script_s_own` holds the module to the checkout's script. |
| `crates/kestrike-tools/tests/mount_cases/` | `scripts/rust-lane.sh` | The run of the cases that mount outside the hold. The cases read the list `MOUNT_CASE` from the script's text and cut the functions `deadline`, `fail`, `summary`, `standing`, `unheld_case` and `unheld_kept` from it by name, so the script holds each as `<name>() {` at a line's start with `}` alone on its closing line; the launcher is a stand-in in the cases' program: it starts the tools binary Cargo built for the cases with the case's directory as the top, where `scripts/rust-lane.sh` holds the case's declaration, and it starts the tool `lane-supervise` of that binary for the cut `deadline` whatever tools binary a case names. Held in both: the create under `noclobber` and the umask 077, on one descriptor ahead of the run, of the staging file that `mktemp -u` names, which the lane refuses where an entry stands at that name, the file required to be an empty regular file, the removal of the staging name only while it names that file, and its link at `unheld.txt` with `ln -LT`, which refuses an entry at the name, the run's output on that descriptor, the digest of the log taken through the descriptor ahead of `lane-read unheld`, kept from a `sha256sum` record of the one line `<64 lowercase hexadecimal digits>  -` and its one line feed alone, and the lane's one start of `lane-read unheld` on `/proc/self/fd/$log`, behind the run, the comparison of the files and the tests that the name is no link and names the opened log, and ahead of the run's exit status, with both `tail`s of a failed run on the same descriptor and the line `unheld: the lane could not read the log it opened` behind a failed `tail`; `unheld_kept` as the last line of `workspace`, with its one start of `lane-read unheld-kept` on `unheld.txt` of the evidence and the 64 hexadecimal digits of that digest, and the tool's line on standard error ahead of the lane's sentence; the two line forms the tool requires of `unheld.txt`, `test <case> ... ok` and `body ran <case>` (`body` of `mod.rs`, and `output` of `lane.rs`, which writes them as libtest's `--show-output` does); the command's words behind `cargo`, `+$STABLE test --locked --workspace --lib --test tools --exclude kestrike-c -- --exact`, the listed names and `--show-output`, with `KESTRIKE_REQUIRE_BODY=1` in its environment; the three listings the lane requires in the evidence ahead of the run, `list.txt`, `ignored.txt` and `selection.json` (`LISTINGS`); the line `unheld took <seconds> s of its 60s deadline`; and each failure's sentence, which `lane.rs` writes out, the tool's line with `, in a run that exited <status>; see unheld.txt in the evidence` behind it among them. |
| `crates/kestrike-tools/tests/rust_lane_text.rs` | `scripts/rust-lane.sh` | `measured_run` and `measured_comment` read the `<LANE>_MEASURED_SECONDS` declaration and the comments directly above it. `tlc_allowance` multiplies the factor of the TLC lane's `allowance` line by the declared measure. The cases of `crates/kestrike-tools/tests/rust_lane_checkers/tlc.rs` read the allowance and comments. The cases of the `workspace` lane read one sentence of the lane's comment by its words, "the suite took N,NNN s:", and three sentences of `docs/agents/ci.md`, each of which stands there once: "sum to N minutes, M minutes above the workflow's K-minute step.", "`check` took N s, `clippy` on its one job N s and the eight build steps" with a figure for each step, and "`contract` took N s, `lab-clippy` N s, `lab-test` N s, `lab-doc` N s and `lab-owner` N s.", and hold the lane's deadlines to them. The cases of `rust_lane_deadline.rs` and `rust_lane_build.rs` beside it take the lane case's lines from the script by their text, from the removal of `lab-owner.txt` to `set +o noclobber` ahead of `unheld_kept`, and cut `fail`, `step` and `runner_variable` by name. |
| `crates/kestrike-tools/tests/scratch_support.rs` | `crates/spdk-sys/src/generators_tests.rs` | The judgment of a scratch root ahead of a case's first directory, `judgment` in both: the root is resolved with every link followed; each directory of the resolved path is judged from `/` down to the root itself, each ahead of the one below it; a directory that neither the process's real user nor root owns, or whose mode gives its group or others write access, sticky or not, is refused with a text that opens `another user owns or can write` and holds the `Debug` form of a list of paths; behind the walk the resolved root is resolved again, and one that resolves elsewhere is refused with `the scratch root <root> resolves to <path> behind its judgment`; the resolved root is returned. The tools crate's module reads each directory through `shared_directories` of `crates/kestrike-tools/src/ownership.rs`, which reads the directory with its whole lineage and passes over an absent member, so its list can hold further members of that lineage. The `spdk-sys` module, whose crate has no dependency, reads each directory once with the standard library and one declared `getuid`, lists the one refused directory, and refuses a directory whose status it cannot read. `scratch_root` of the tools crate's module returns its root as spelled, so its preparation also judges each directory that the spelling leads through: those on the way to the root's holder ahead of any write, and those on the way to the root itself behind the judgment. Between the two, ahead of the judgment, it clears the group and other write bits of its root and of the root's holder, each where the process's effective user owns it and its sticky bit is clear; it keeps that one preparation a process, and a fixture of that crate that calls `judged` or `judgment` judges its root again when it is made. `scratch` of the `spdk-sys` module makes each directory below the resolved root, changes no mode and keeps one judgment of its output directory a process. The two texts of the first refusal share their opening and the `Debug` form of a list of paths and differ in the remedy that ends them: the tools crate's ends `; build under a target directory of your own`, whose root and holder its preparation clears, and the `spdk-sys` module's ends `; build under a target directory of your own and a umask that clears 022`, since no mode changes there and a directory that Cargo makes under a umask of 002, where the umask governs its mode, is refused in any target directory. The two helpers also hold the refusal of a label that holds `/`, ahead of any directory: `made` of the `spdk-sys` module refuses it with the text of `Scratch::unchecked` of `crates/kestrike-tools/tests/paths/scratch.rs`, the tools crate's checked scratch helper. No case compares the two. |
| `crates/kestrike/src/bind/fixture.rs` | `scripts/rust-lane.sh` | The variable under which a `not run` path fails, `KESTRIKE_REQUIRE_BODY`: `REQUIRE_BODY` in the Rust module, which fails for any value, and the one command of `unheld_case` that sets it. The names of `MOUNT_CASE` are the names the cases' own `run_body` calls state, which `each_listed_case_is_a_test_that_mounts_and_prints_that_its_body_ran` of `crates/kestrike-tools/tests/mount_cases/lane.rs` holds. |
| `crates/kestrike/src/bind/fixture.rs` | `scripts/rust-lane.sh` | The variable `KESTRIKE_REPLAY_TOOLS` and the words of a start through it: the function `quint` of the lane script sets the variable to the one binary its fresh build leaves, `<directory>/<host>/debug/kestrike-tools`, and `tools` of the Rust module reads it and starts that binary as `<binary> <top> <tool> <arguments>`, with the checkout's canonical top ahead of the tool's name, as the launcher starts it. A name that differs between the two leaves the replay tests on the launcher's shared build. `the_runner_takes_the_lanes_own_tools_build_and_declared_jar_over_inherited_ones` in `crates/kestrike-tools/tests/rust_lane_quint.rs` holds the lane's side under stand-ins; `a_writer_starts_as_the_binary_the_variable_names_from_the_checkout_s_top` in `crates/kestrike/src/failover/detect_route_replay_tests.rs` starts a writer under the variable in a child process and reads the stand-in binary's record of its words and working directory; `a_tools_start_runs_the_named_binary_on_the_checkout_and_the_launcher_where_none_is_named` in `crates/kestrike/src/bind/fixture_tests.rs` holds the words of both starts. |
| `crates/kestrike/src/bind/identity.rs` | `crates/kestrike-tools/src/fis_controller/mappings.rs` | The kinds and PCI pairs whose serial is the volume id: the rows of `IDENTITIES` whose serial rule is `VolumeId`, `ebs` and `hdd` on the EBS controller `1d0f:8061`, are the pairs of `VOLUME_ID_BINDINGS` in the reader's module, where the constant stays private. The two agree on the shared table `crates/kestrike/src/bind/volume_id_bindings.json`, which a test of each crate reads: `the_volume_id_rows_are_the_recorded_kinds_and_pci_pairs` in `crates/kestrike/src/bind/kind_tests.rs` compares the rows, as the mappings file spells them, with the table, and `the_admitted_bindings_are_the_binder_s_recorded_volume_id_pairs` in `crates/kestrike-tools/src/fis_controller/mappings_tests.rs` compares the constant with it. |
| `crates/kestrike/src/native/hosted.rs`, with `native/hosted/words.rs`, `native/containment.rs`, `net/session.rs`, `net/driver/mod.rs`, `host/keys.rs`, `host/config.rs`, `bind/local_fs.rs`, `storage/device/config.rs` and `soak/mod.rs` | `crates/kestrike-c/native/c_words.h` and `crates/kestrike-c/native/c_client.c` | What the C programs of the host exercise state again: the members of the hosted client's configuration record that no word gives (the window, the fetch, upload and bootstrap policies, the client's batch, the key epoch, the table's entries and caps, the session policy's two values, the one slot's endpoints, a client's index for each owner the words name, the key function), the key file's bound, the rule of owner's list of local file systems, the channel's frame and waits, the socket's name, the exercise's objects (the fill set's lengths, the put's length and numbers, the absent number, the time to live and the cache version) and the content generator's seed and three shifts. The case `each_value_the_programs_state_again_stands_once_in_its_rust_source_and_once_in_c` of the C crate's target `c_client` holds each row of its table `STATED`: the Rust line stands once in its source and the C line once in its own, each as a whole line. The case evaluates no expression of either language and reads no order of lines, so an editor who changes a Rust line of the table changes the C line and the row in one pull request and checks that the two values agree. The row of the slot's endpoints pairs two lines that list the clients' indexes from 0, one for each owner the words name. Both programs take an `--endpoint` for each `--peer`: the Rust program counts its clients by its `--endpoint` words, and its configuration refuses another count of `--peer` words; the C programs count theirs by their `--peer` words and refuse another count of `--endpoint` words with the usage line. An editor who changes what either program counts reads the other's line and that row. The layout rule of a buffer arena's backing is stated again as code, `backing_pages` of `c_words.h`, and the case `the_arena_s_backing_pages_in_c_are_the_validator_s_for_the_same_words` holds its figure to `BufferConfig::validate` for chosen words: an editor of that rule changes the C function in the same pull request. The words of `serve`, the request table, the reply forms and the names of outcomes are in no row: an editor of `hosted.rs` or `words.rs` reads `c_words.h` and `c_client.c` for them. |
| `crates/kestrike/src/net/driver/mod.rs` | `crates/kestrike/src/net/client.rs` | The INVALIDATED frames the engine keeps between two reads of its inbox, 64: `INVALIDATED_INBOX` of the client, at which it drops the next frame, and `INVALIDATED_INBOX` of the driver, above which `Driver::new` refuses a client batch. The client's case `an_inbox_filled_to_its_bound_drops_nothing` holds its number to 64; the driver's case `a_batch_at_the_inbox_bound_acknowledges_every_invalidate_of_one_receive` fails where the client keeps fewer. |
| `crates/spdk-sys/build.rs` | `crates/spdk-sys/native/header-digest.sh` | The variables a header digest is computed under, `PATH`, `HOME` and `TMPDIR`: `KEPT` of `Digest` in the build script, under which it starts both digest scripts, and `kept` of the shell script, under which the script starts its compiler for every caller. The form of a compile as well: the crate directory as the working directory, `-Inative` ahead of the install's flags, and the source by its path under `native/`, in `compile_shim` of the build script and in the script's start of `cc` for its listing. `the_header_digest_compiles_where_the_shim_compiles_and_refuses_a_forced_include_outside_the_include_root` of `crates/spdk-sys/src/select_tests.rs` holds the script's side over a stand-in compiler that records its directory and its words; no case compares the two starts as text. `the_build_script_reads_the_digest_scripts_answers_under_its_caller_s_environment` of `crates/spdk-sys/src/select_tests.rs` runs the build script whole under a `BASH_ENV` that prints and a `CPATH`; no case compares the two lists as text. |
| `crates/spdk-sys/build.rs` | `scripts/rust-lane.sh` | The measure of an install's archives. The lane takes the SHA-256 of the `Archive: ` lines that `crates/spdk-sys/native/install.sh measure` prints and exports it as `SPDK_SYS_ARCHIVES`; the build script takes the SHA-256 of the `Archive: ` lines of the install's build record, each ended by one line feed, and, where the variable is set, hands the record's patch set to the library only where the two are one value. The build script also takes the SHA-256 of each copy it stages, the plan's archives' and the archives' of the libraries the link takes by a bare name, and, wherever the record holds `Archive: ` lines, hands the patch set on only where the one line of the archive's name states that digest and no line names such a library's archive that does not stand: `states` and `names` of `crates/spdk-sys/native/select.rs` read the line in the form `line` of `crates/kestrike-tools/src/tools/native_install/sums.rs` writes it, for a name that needs no escape. `a_link_under_a_handed_digest_takes_no_archive_of_the_libdir_that_the_script_did_not_read` of `crates/spdk-sys/src/select_tests.rs` holds the build script's reading to `sha256sum` over a copied install's archives, and `an_install_gives_the_digest_of_the_one_patches_line_of_its_build_record_alone` holds `states` and `names` to rows of its own. `the_build_hands_the_library_the_patch_set_of_the_linked_install_s_build_record` in `crates/spdk-sys/src/select_tests.rs` holds the build script's half to `sha256sum` over a record's lines; `preflight_gives_cargo_the_digest_of_every_archive_row_a_bundled_archive_s_among_them` in `crates/kestrike-tools/tests/rust_lane_native.rs` runs the lane's preflight and holds the variable its cargo starts under to the digest of the measured lines. The lane also exports the lines themselves, each ended by one line feed, as `SPDK_SYS_ARCHIVE_ROWS`; the build script fails unless the SHA-256 of that value is `SPDK_SYS_ARCHIVES` and, where it hands on no patch set, fails for a copy of the link plan whose SHA-256 is another than the one row of its archive's file name states. `the_build_holds_each_copy_it_links_to_the_lane_s_row_of_its_archive` in `crates/spdk-sys/src/select_tests.rs` holds the build script's half, and the preflight case holds the exported lines to the measured ones and to the bytes of `native-archive-rows.txt`. |
| `crates/spdk-sys/native/refusal.rs` | `crates/spdk-sys/native/install.sh` | What an install that the install records turn down is told: each refusal states what was read and names each route with the condition under which it applies, and says nothing of how a build that it has not read would end. For an install whose target and core no record names: `unrecorded` of the Rust module, which the build script of `spdk-sys` prints, and the line of `record` of the shell script each name a regeneration in a private checkout with the variable `SPDK_PKG_CONFIG_PATH` naming the refused install's metadata (the module as the build read it, the script with the install's metadata directory, since `regenerate.sh` reads `/usr/local/lib/pkgconfig` without it) and, for an x86-64 target alone (the module reads the whole triple, `x86_64-unknown-linux-gnu`) and an install whose flags do not name the portable core already, the build of the portable install by the words `crates/spdk-sys/native/install.sh build PREFIX --target-arch=x86-64-v2, where PREFIX is another absolute path, absent or an empty directory, builds the portable install, which selects a shipped record where its flags are that record's; set SPDK_PKG_CONFIG_PATH to PREFIX/lib/pkgconfig`, `portable` of the module and `portable` of the script. For an AArch64 install each goes by the machine that the install's `rte_build_config.h` defines, which the crate's CPU guard `crates/spdk-sys/native/cpu.c` reads, and not by the `-mcpu` word of the flags: the module, which is handed no header, states the condition (`GUARDED`), and the script reads the header and names the routes for `neoverse-n1`, `neoverse-v1` and `neoverse-v2`, the header's machine and no route for another, and the condition where the header shows no one definition. The module names the two targets of the records and no route for another target, which the script never sees, since its target is `uname -m` with the GNU triple; for flags that name no core the module names the portable build on x86-64 and no route on AArch64, where the script stops at its own rule that the flags name a core. For an install of the record's core whose flags are not the record's: the module, which reads it as an install that no record names, and the script, which finds the record of that name and refuses its target line, each name the regeneration and, for an x86-64 install of another core than the portable one, the portable build. For a sanitized install both put `--enable-asan` behind `--target-arch=x86-64-v2` in those words: the module where the target line holds ` Sanitizer: address. `, the script where libdpdk links `-lasan`. For an install whose headers digest otherwise than its record's: `other_headers` of the module and the line of `record` each name the record and the digest, send the builder to what DPDK's configuration found on the build host and to `rte_build_config.h`, name a build on a host with the development files of the record's host, into a new, empty prefix and with the options of the refused install's own build (the module names `--target-arch=x86-64-v2` and `--enable-asan` as the record's line shows them, the script asks for them in words), and a regeneration in a private checkout, with `install.sh record` behind it under its condition, the pins, the patch set and the build inputs that the install's build recorded (`LINEAGE` of the module, `lineage` of the script), and add the portable build for an x86-64 install whose flags name `-march=native`. The module reads the target from the record's target line and the script from `uname -m`. The cases of `crates/spdk-sys/src/refusal_tests.rs` hold the module's texts whole for both targets and for the installs that have no route, `the_build_sends_an_install_no_record_names_to_the_portable_build_on_x86_64_alone` and `the_build_script_refuses_an_install_whose_headers_differ_from_its_record_s` of `crates/spdk-sys/src/select_tests.rs` hold them through the build script, and `record_refuses_an_install_whose_core_no_install_record_holds` of that file, with its sanitized row and its rows of a header that defines a guarded machine, another machine and none, `record_sends_a_portable_install_of_other_flags_to_the_regeneration_and_to_no_build` of that file, with its row of a native install, and `record_s_refusal_by_the_header_digest_names_the_header_and_both_routes_and_on_x86_64_the_portable_build` of `crates/kestrike-tools/tests/rust_lane_native.rs` hold the script's lines over a stand-in `uname`. No case compares the words of the two files with one another. |
| `crates/spdk-sys/native/select.rs` | `crates/spdk-sys/native/install.sh` | The record an install's build left in it, `share/spdk-sys/build.txt`, as each reader takes it: only where its name resolves, each link followed, to a file under the resolved prefix, and no more of it than 1 MiB. `Held::record_below` and `RECORD_BYTES_MAX` of the Rust module, by which the build script of `spdk-sys` reads the record and gives no digest for one outside the prefix or above the bound, and `record` of the shell script with its `RECORD_BYTES_MAX`, which refuses both ahead of its search for the `Source` line. `a_file_is_opened_beneath_the_held_prefix_and_no_link_is_followed_behind_its_resolution` and `an_install_gives_the_digest_of_the_one_patches_line_of_its_build_record_alone` of `crates/spdk-sys/src/select_tests.rs` hold the Rust module's side, and `record_refuses_a_record_outside_the_resolved_prefix_and_one_above_the_build_s_bound` the script's, each to a bound of 1 MiB that the case writes; no case compares the two constants as text. |
| `crates/spdk-sys/native/select.rs` | `crates/spdk-sys/native/install.sh` | The words of a target line. `normalized` and `prefixes` of the Rust module part a line at single spaces, and `normalize_include_root` of the script at every blank. `spaced` of the Rust module admits a record only where its target line is words of the bytes `0x21` to `0x7E` without the backslash parted by single spaces, and on such a line the two give the same words. `the_build_and_the_install_script_normalize_one_target_line_alike` of `crates/spdk-sys/src/select_tests.rs` gives both the same lines, and `a_record_whose_target_line_holds_a_tab_is_refused_when_it_is_read` holds the form; `record` of the script and `native_identity` of `scripts/rust-lane.sh` take a stored line from the word `target-line` of the tool `native-install` (`target_lines` of `crates/kestrike-tools/src/tools/native_install/outputs.rs`), which holds it to the same form by the same `word_byte` that `spaced` calls. `a_record_whose_target_line_holds_a_tab_is_refused_when_it_is_read` gives one table of lines to `spaced` and to the word. |
| `crates/spdk-sys/native/select.rs` | `crates/spdk-sys/regenerate.sh` | The lock of the generated tree, the file `lock` under `crates/spdk-sys/src/generated`: `LOCK` and `shared` of the Rust module, by which the build script holds it shared from its read of the install records through its last read of the selected output, and the `flock -x` of the shell script, which holds it from the copy of its output through its sweep. `record` of `crates/spdk-sys/native/install.sh` holds it by the same words around its rename. `the_sweep_waits_for_a_writer_s_rename_and_keeps_the_output_its_record_names`, `the_sweep_waits_for_a_reader_and_the_reader_s_output_stands_at_its_second_read` and `record_waits_for_the_lock_and_leaves_a_record_that_changed_while_it_ran` of `crates/spdk-sys/src/select_tests.rs` hold a lock on that file from the case and read that each script waits for it. While it holds the lock, the build script copies the three files of the selected output into `generated` under `OUT_DIR` and hands that copy to the compiler as `SPDK_SYS_GENERATED`, in a bindings-only build as well, so the compile reads no file under the checkout's `outputs`; `the_compile_reads_the_build_s_copy_of_an_output_the_sweep_removed_behind_the_script` of the same file holds that. The copy is stable while one build uses `OUT_DIR`, which Cargo's lock of the build directory gives: a run that fails at a copy leaves the published copy whole, and a later run replaces it. Beside `src/generated` the build script names `installs`, the selected record and the three files of the selected output as rerun inputs, in both builds, so a change of one of them reruns the script in a tree that Cargo can search and not list; the same case reads those lines. `native_identity` of `scripts/rust-lane.sh` and `output_bindings` of `crates/kestrike-tools/src/qualified_envelope/records.rs` read a record and its output without the lock. An account that can open the file can hold the lock; the build then stops after 60 seconds and a writer after 600. A held span starts no build of `spdk-sys`. The one program the shell script starts through the launcher under the lock is the word `unnamed-outputs` of the tool `native-install`, behind its start of the word `scratch` ahead of the lock, and with the lock's descriptor closed for that start; the launcher builds into `target/tools`, a target directory of its own, so its Cargo waits for no lock of a build directory that a build of `spdk-sys` holds. Each start of the launcher in `record` stands ahead of the lock. |

For burst, escrow, gate, grace, lookup, marklog, reclaim, register, settle and watchdog, the family
files under `crates/kestrike-tools/src/quint_check/` take checked runs from `RECIPES` by position.
Their tests compare each run's name and recipe with the frozen rows. A change to an observed name
or order fails the comparison. `crates/kestrike-tools/tests/fixture_writers.rs` compares the traces
each writer produces with the committed traces. The recordings preserve the source values and
provenance of the reference runner. When the witness declarations of grace, lookup, reclaim,
register or report change, the runner's `<family>-reach-<witness>` cases change with them. Give each
new case its entry in `tests` and `cases` of `verification/quint/expected.json` and take out the
entry of each case that left; `crates/kestrike-tools/src/quint_check/names_tests.rs` fails until the
registry and the runner agree. For grace and reclaim make the same change in the `tests` of the
family's record in `verification/obligations.json`. Leave the family's recording as it is: its
comparison passes over the reach declarations while the model's blob differs from the recorded one, and
still holds each reach row's argv, the names of its input texts and the digest of its `case.qnt`.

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
hashes, does; for a judge other than the two chaos judges it covers neither another
judge's module, the shared modules at the crate's root, a tool's root, the dependencies Cargo resolved,
the toolchain nor the built image. The judges are `acceptance`, `chaos_harness`, `chaos_judges`, `control_text`, `hardware_lane`,
`hit_gate`, `judge_quint`, `kani`, `measurement_frame`, `readiness`, `recovery_packages`, `scan_barriers`, `scan_tag_compare`,
`selector`, `sizing_worksheet`, `tla_check` and `verify_receipts`;
the build script hashes `test_run`, the source of the tool `reproduce-test`, the same way, and a readiness
receipt names that digest under `reproduce-test` among its owning judges;
`judges::digest` of `crates/kestrike-tools/src/judges.rs` gives a judge's digest by its name, and
`LC_ALL=C sha256sum <the paths judges::files gives, in its order> | sha256sum` in `crates/kestrike-tools`
prints it again, followed by two spaces and `-`, for each judge other than the two chaos judges. A chaos
digest holds two of its lines otherwise than `sha256sum` prints them: the lines of `../../Cargo.lock` and
of `../../.github/workflows/agent-checks.yml` hold the SHA-256 of a projection of the file, which the
paragraphs below state, so the recipe prints a chaos digest once those two lines of its first output
hold the two SHA-256 that the inventory case prints on its `projection` lines. A chaos judge's receipt holds the `chaos_judges` digest under `key.judge`, keyed by the tool's name, and holds no `judge_sha256`; a run record of `chaos-run-scenario` holds the `chaos_harness` digest under `harness`, keyed by `chaos-run-scenario`.

The digests of the two chaos judges, `chaos_harness` and `chaos_judges`, cover the files of the
package that a chaos tool's verdict runs through and selected build inputs of the tool's
image, so each of the two names the same set. The set has three parts. The first is the
production files of `src/chaos_contract/`, `src/chaos_harness/`, `src/chaos_judges/` and
`src/chaos_replay/`, taken by the name rule and the two lists below. The second is the files of the
build script's list `CHAOS_FILES`: the package's manifest `Cargo.toml`, which holds the version a
receipt names, the dependencies and their features; `build.rs`; the crate's root `src/lib.rs`, which
declares each module and the file it stands in; `src/judges.rs`, `src/main.rs`, `src/tools/mod.rs`, the ten
tool roots `src/tools/chaos_*.rs`, and each module file that those files and the four directories reach
through a path led by `crate`, `super` or `self` or named by a `use`, taken transitively, with the
`mod.rs` of each module above a reached one. At this writing the reached modules are `args`, `bounded_start`, `classes`,
`cpuinfo`, `decimal`, `environ`, `fixtures` (five of its files), `gameday` (twenty of its files), `git`,
`hardware_lane` (two of its files), `hook`,
`host_stop` (ten of its files), `host_stop_controller::fault`, `json`, `links` (two of its files), `ownership`, `paths`,
`plants::files`, `process`, `python`, `python_errors`, `red_green::tree`, `rust_text`,
`stream`, `temp_dir` and `text`. The third is the five build inputs of the build script's list
`CHAOS_INPUTS`, which stand above the package's directory, so a digest line names each from that
directory. Three enter a digest whole and two as a projection of their bytes:

- `../../.cargo/config.toml`, Cargo's configuration file, which sets the compiler's flags;
- `../../.github/workflows/agent-checks.yml`, the workflow, as its pin line alone: the one line on
  which `scripts/tool.sh` finds the toolchain pin it builds with, `STABLE: "<pin>"` behind spaces
  and tabs, taken without its line end and followed by a line feed. No other line of the workflow
  changes a digest;
- `../../Cargo.lock`, as the closure of the tools package alone: the lock file's `version` line
  and, behind a line feed each, the whole entry of each package reached from the entry named
  `kestrike-tools` through `dependencies` lists, taken transitively, in the file's order, the
  `kestrike-tools` entry among them. A reached entry names the package's version and, for a package
  from the registry, its source and its archive's checksum, those of `sha2` and `libc` among them. The
  lock file lists a package's dev-dependencies and build-dependencies in the same list, and names
  no target and no feature, so the closure keeps the tools package's dev-dependencies and holds
  each entry a list names whether or not this host's build compiles it. A line of the lock file
  outside the closure, such as a line in another member's list, changes no digest;
- `../../Cargo.toml`, the workspace's manifest, which holds the profile settings;
- `../../scripts/tool.sh`, the launcher, which sets the build's command line and environment.

One reader computes both projections from the file's own bytes, `projection::Input` of
`crates/kestrike-tools/src/chaos_contract/projection.rs`, a hashed file: the build script compiles it
as a module of its own, and `judges::tree_digest`, the judge's checks at its start and its end and the
validator's digest of a freeze commit call it in the library, so the five compute one digest for one
tree and none of them starts Cargo. The reader refuses what it does not read, and a refusal stops the
build with the file, the line and the reason, gives `judges::tree_digest` an error that names the file
and the reason, and gives the validator's digest of a freeze commit `null`. It refuses a lock file
with a reached entry that has no `checksum`, as an entry of a path source, of a `[patch]` to a path
or of a Git source has none, except the `kestrike-tools` entry itself; with a dependency string, of a
reached entry or of any other, that names several entries or none, or that is no name, name and
version, or name, version and source in parentheses; with a `[metadata]` table or any table other than `[[package]]`;
with no single `version = 3` or `version = 4` line ahead of its entries; with no single entry named
`kestrike-tools`; with two entries of one name, version and source; with an entry that lacks its name
or its version; with a line of another form than Cargo writes, a key other than `name`, `version`,
`source`, `checksum` and `dependencies` or a key out of that order among them; with a last line that
has no line feed; and above 2^22 bytes. It refuses a workflow with no pin line or several, with a pin
that holds a byte outside the ASCII graphic bytes, 0x21 to 0x7E, and above 2^22 bytes. The launcher
builds with each pin of those bytes under every locale. A dependency string names an entry by its
name, by its name and version, or by its name, version and source: the string holds a Git entry's
source without the `#` and the commit that end it, and a string with no source names the entry with
no source among the entries of its name and one version. The cases of
`cargo test -p kestrike-tools --lib -- chaos_contract::projection::` plant each form.

`judges::inputs` gives the five, and `judges::below_top` gives a hashed path below the repository's
top, where `frozen_paths` names it. Cargo reads `.cargo/config` in place of `.cargo/config.toml`
where both stand, so the build script's list `CHAOS_ABSENT` names that path: the build and
`judges::tree_digest` stop at an entry of any kind there, the validator's digest of a freeze commit
is `null` where the commit holds one, and `frozen_paths` names the directory
`.cargo/`, so a freeze check reports a file added to it. `judges::absent` gives the path. The case
`cargo test -p kestrike-tools --test tools -- judge_digests::the_chaos_judges_hash_what_the_chaos_tools_reach`
derives the package's module files from the sources, adds the package's manifest, the build script,
the crate's root, the tools' table and its own list of the five build inputs, and compares the whole
with each chaos digest's paths: it names each path that `CHAOS_FILES` lacks or holds beyond the
derived files and each build input that its list and `CHAOS_INPUTS` do not share. It also holds the
two projections: the build script compiles the reader from its hashed file, the workflow and the lock
file are the two inputs a digest holds as a projection, the reader's SHA-256 of each equals the
SHA-256 of what the case derives from the checkout's file by a reading of its own, and the closure
holds the tools package, each dependency the package's manifest names and no entry of the cache
crate. No case finds a file
that the launcher or Cargo starts to read; such a file joins both lists by hand. The case
`judge_digests::the_frozen_paths_cover_each_hashed_file_of_the_chaos_judges` holds `frozen_paths` of
`chaos/project.yaml` to the same set, beside the contract's own two files. The case
`judge_digests::the_inventory_of_the_chaos_digests_names_each_build_input_and_derives_each_digest`,
run with `--exact` and `--nocapture`, prints the inventory: each file the set holds whole and the
contract's two files by its path below the repository's top with its SHA-256, as `sha256sum` prints it
there; a line `projection` for the workflow, with the SHA-256 of its pin line and the line, and one for
the lock file, with the SHA-256 of the closure and its count of entries; a line `closure` with the name
and the version of each entry the closure holds; and then the two digests. Two inventories with one
`projection` line for the lock file are of lock files with one closure, whatever else differs between
them. `judges::tree_digest` computes a judge's digest
from the files of a tree it is given, by the build script's rule, so a reader of a receipt compares
the digest it names with the tree it judges.

A digest holds each file as the build script read it. Cargo reads the lock file, the two manifests
and its configuration ahead of the build script, and the launcher reads the pin ahead of Cargo, so a
file changed between two of those reads gives a digest of other bytes than the build used; the
judge's check of its tree against the compiled digest at its start and its end reports a tree that
differs at either moment.

Other inputs of a chaos tool's image stay outside the set, and the digest attests none of them. The
digest binds the toolchain's pinned name, and the launcher builds only with a toolchain
installed under that name; the installed files of that toolchain, under `RUSTUP_HOME`, stay outside.
The closure binds the version and the archive's checksum of each registry package the tools package
reaches; the unpacked sources Cargo compiles, under `CARGO_HOME`, stay outside, and so does each line
of the lock file outside the closure and each line of the workflow other than the pin line. Cargo also reads a configuration file of
`CARGO_HOME` and of each directory above the checkout, and the values of the names the build's
environment holds; both stay outside. The linker and the C runtime that the
toolchain takes from the host stay outside. The package's sources that no chaos tool reaches are
compiled into the same image and stay outside, as the tool roots of the other tools do. The built
image stays outside: a digest names the sources and inputs a
build read, and two builds of one set can differ. A build the launcher did not start, such as a test
executable or a `cargo run`, compiles in the same digest under whatever profile, flags and toolchain
built it.

The files of the set that a port's routine steps edit are `crates/kestrike-tools/src/lib.rs`,
`crates/kestrike-tools/Cargo.toml`, the workspace's `Cargo.toml` and `Cargo.lock`. A change to a
file the set holds whole, to the closure or to the pin line changes both chaos digests, so each
receipt that names a chaos tool's digest reads stale until its run is judged again. A change to
`Cargo.lock` outside the closure, or to the workflow off its pin line, changes neither digest, and
each such receipt stays current. After the freeze a change to any file of the set is an edit under
`frozen_paths`, which takes the route that `chaos/approval-policy.md` states for such an edit: the
freeze check compares the whole file, so it reports `frozen-path-changed` for `Cargo.lock` and for
the workflow whatever lines changed, as the entry of 2026-12-12 under "Judges and receipts" in
`docs/DECISIONS.md` states.

A file of a judge's directory that test code alone reads carries one of four left-out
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
hashed file, on a file of `CHAOS_FILES` or `CHAOS_INPUTS` that is absent, a link or another entry, or
stands under a link, on an entry at a path of `CHAOS_ABSENT`, on a package that stands elsewhere than `crates/kestrike-tools` below the
repository's top, and on a hashed path that is no UTF-8 or holds a backslash or a line feed, which `sha256sum`
escapes, a carriage return, which splits the line a reader compares, or trailing whitespace, which Cargo
trims from a watched path, so the watch line would name another file: the message quotes the path and
asks for a rename. The tool `gameday-judge` is named
by the SHA-256 of its running image under `owning_judges_sha256`, a form these digests leave as it
stands.

The chaos tools are held to the frozen scripts on Linux, the one target the campaign's hosts and the
replay under `crates/kestrike-tools/tests/chaos_recorded/` run on (`#![cfg(target_os = "linux")]`);
a verdict, a receipt or a claim that enters the contract comes from a run on Linux. The harness and
the fence probe (`chaos-run-scenario`, `chaos-reach-probe`) run on Linux alone: on another target
each writes `<tool>: ... runs on Linux alone` on standard error and exits 2
(`chaos-run-scenario: the harness runs on Linux alone`,
`chaos-reach-probe: the probe runs on Linux alone`), and their cases, the recorded whole runs
included, are compiled for Linux alone. A host of `cargo test -p kestrike-tools --test tools` needs a
user service manager that gives `systemd-run --user --scope -p Delegate=yes`, since
`chaos_recorded::whole::the_built_harness_gives_each_recorded_whole_run_under_a_delegated_cgroup`
fails, with `systemd-run`'s reason, where no delegated scope opens. A host of
`cargo test -p kestrike-tools --lib` needs Linux 5.11 for the close-on-exec marking of the library
test executable, Linux 6.9 for the cases of `restart::watcher::tests` that end a role, and a kernel
that lets its user make a user namespace (`unshare` with `CLONE_NEWUSER`) for the third run of
`a_send_waits_while_the_descriptors_in_flight_exceed_the_sender_s_limit` and for
`tools::lane_quarantine::tests::a_node_named_unknown_gives_the_heading_an_empty_word`, which sets the
node name of a UTS namespace it makes with the user namespace; a test process that holds
`CAP_SYS_ADMIN` and `CAP_SYS_RESOURCE` in its effective set starts that third run with no namespace
([Adding a tool](#adding-a-tool) states the arrangement). The read of which standard streams stood closed at the start
(`closed_at_start`) is the Linux read, so no other target is covered for it.
`chaos-receipt-replay` writes `chaos-receipt-replay: the replay runs on Linux alone` on standard
error and exits 1 on another target.

Two rules of the tools hold on Linux alone and are stated here as the tools' coverage. A judge lists
its evidence directory through the held descriptor on Linux, macOS, iOS and FreeBSD, the targets on
which `clear_errno` of `crates/kestrike-tools/src/chaos_judges/core/read.rs` can tell a failed
`readdir` from the end of a directory; on any other target `Evidence::open` refuses every directory
with `the evidence directory is unreadable: OSError`, where the script lists it. The tools binary
records which of the descriptors 0, 1 and 2 the process started without during `.init_array`
processing on Linux alone (`record` of `crates/kestrike-tools/src/tools/chaos_validate_contract.rs`);
on another target each standard descriptor reads as open, and a tool writes to the null device the
Rust runtime opened where the script's interpreter holds `None`. That recorder is the one initializer
the tools binary's sources register, and the validator, the judges, the harness and the fence probe read it
through `closed_at_start` of the same file. The library's test executable registers a second
initializer, `ARRANGE` of `crates/kestrike-tools/src/restart/watcher.rs`, which `src/lib.rs` declares
under `#[cfg(test)] mod restart;` and `src/restart/mod.rs` under
`#[cfg(all(target_os = "linux", not(miri)))] mod watcher;`. The case
`the_package_registers_one_initializer_and_defines_closed_at_start_once` of
`cargo test -p kestrike-tools --test tools -- start_recorder::` reads the tokens of each `.rs` file under
the package's `src/` whose text holds `link_section` or `closed_at_start`. It compares the direct tokens
of each item and of each operand list, with the text of each parenthesized or square group among them
as it is written and each braced group as `{..}`: a pass covers the registrations spelled with the
identifier `link_section` in those files. It says nothing of an initializer that a
dependency or the Rust runtime links in, of which function a tool calls, of a source compiled from
another place or under another suffix, or of a `cfg` on a whole file, since an inner attribute stays
out of the item's tokens. It compares the report with the recorder's three lines and three more: the
line of `ARRANGE` and one line for each of those two declarations, read from the two files that
hold them. It fails on a `link_section` in any further source, whatever section it names; on a
declaration of `restart` or of `watcher` in those two files that is changed, repeated, missing or
inside a group, and where either file is unread; on
a `link_section` of the recorder's file whose item, with its outer attributes, is other than
`#[cfg(target_os = "linux")] #[used] #[unsafe(link_section = ".init_array")] static RECORD: extern "C" fn() = record;`
at the file's top level; on a second `fn closed_at_start`; on operands in the recorder's file that
directly follow the identifier `fcntl`, name `F_GETFD` and differ in their tokens from
`fd, libc::F_GETFD, 0 as libc::c_ulong`; and on an identifier `F_GETFD` in that file outside such
operands. A doc comment among the item's attributes and a comma behind the last operand change no
line. Its walk fails where `src` is a link, and on a visible entry that is neither a regular file
nor a directory where its name ends in `.rs`, where it leads to a directory, or where the lookup of
what it leads to fails. A hidden entry of that kind fails no walk, an editor's lock link that leads
nowhere among them, and the walk passes over each other visible one, as a backup link that leads to a
file; it opens no entry it passes over. The case
`the_report_names_each_recorder_each_reader_and_each_form_it_cannot_read` plants each form of the
report, and the case
`the_test_executable_s_initializer_is_recorded_under_its_two_declarations_alone` each form of those
two declarations. On Linux, the case
`the_walk_refuses_each_entry_that_could_hold_an_unread_source_and_passes_over_the_rest` plants each
form of the walk in a tree, and two cases start the built `chaos-run-scenario` through
`restart::bounded`, which needs a kernel with `pidfd_open` and `waitid` with `P_PIDFD`. The case
`the_harness_writes_its_help_on_standard_error_where_it_started_without_standard_output` requires the
help on standard error where descriptor 1 started closed. The case
`the_harness_writes_its_usage_on_standard_output_where_it_started_without_standard_error` requires,
behind a refused argument where descriptor 2 started closed, standard output that equals the usage
block of the help byte for byte, the lines ahead of the help's first blank line.
`chaos-validate-contract` starts on
every target, and off Linux it also keeps UTF-8 for names, arguments and output whatever the locale,
where on Linux it takes the codec of the locale's codeset
(`chaos_contract::locale::of_environment`). A judge's results under an address space limit rest on
the host's locale archive, which the C library maps for the interpreter and for the judge tool
alike; `crates/kestrike-tools/tests/chaos_recorded/limits.rs` states which rows rest on it.

The ordinary `chaos_recorded` tests compare each eligible limited start and each of the 23 panel
cases with its recording. For a difference they require a witness: a recorded completion on the
same evidence that the tool gives with and without the limit, a recorded memory fault at the
stage the tool reached, or a loader refusal. The loader check uses `readelf -lW` on the test's
own tool image for the case whose span exceeds the limit. To see every literal difference
on the current image, run the three strict diagnostic replays separately from the ordinary tests:

```sh
cargo test -p kestrike-tools --test tools -- --ignored --nocapture --exact \
  chaos_recorded::limits::each_judge_tool_gives_each_recorded_row_under_its_address_space_limit \
  chaos_recorded::limits::each_judge_tool_gives_each_row_recorded_under_the_recorder_s_locales \
  chaos_recorded::panel_cases::each_judge_s_recorded_case_gives_the_script_s_result_through_the_built_tool
```

The strict replays compare each start only with its own recording and fail on a mismatch.

Each limited start of the judges' replays runs under a limit moved by the size of the built image.
The rule covers the rows of
`crates/kestrike-tools/tests/chaos_recorded/judges_limit_command_recorded.json`, the planted-sources
row of `judges_hasher_rows.json` and the 23 panel cases. The validator's limited starts
(`contract_child.rs`) and the stream limits run under their limits as recorded. An address space
limit applies to two extents of the image. At `execve` the kernel maps the first segment of a
position-independent image over the span from the first segment's page to the end of the furthest
segment's page, and then unmaps what lies past that segment. After `execve` the image keeps the
pages of its `LOAD` segments at the host's page size: a page two segments share counts once and the
pages between segments count as none. A segment of no memory size covers no page on Linux from 6.7
on, from 6.6.92 on in the 6.6 series and from 6.1.140 on in the 6.1 series, and in every other
release the page that holds its start where it starts inside a page; the image's read takes the
running kernel's release from `/proc/sys/kernel/osrelease` and counts as that kernel maps. The
cutoffs are read from the kernel's stable tags: the loader that maps file bytes only where a segment
has some stands in 6.7, 6.6.92 and 6.1.140, and in no release of 5.4, 5.10, 5.15 or 6.2 to 6.5 up to
5.4.302, 5.10.276, 5.15.227, 6.2.16, 6.3.13, 6.4.16 and 6.5.13. The other releases' rule was run on
no such kernel, and a vendor kernel that carries the loader under another number is counted by its
number. A Debian release such as `6.1.0-37-amd64` holds an ABI number where the stable patch
number stands, so it reads as patch 0 and counts the older loader's page whatever its kernel maps:
the release is a heuristic for a vendor's build. That file's
`tool_room` holds one entry for each architecture, `aarch64` and `x86_64`, and a host of another
architecture fails each limited start by name. The entry of `aarch64` holds both extents of the
image the rows were checked against, the sizes the limits are
counted from: `base_kept_kib`, 24,156 KiB of kept pages, and `base_span_kib`, 24,296 KiB of span,
on Linux AArch64, pages of 4 KiB, Rust 1.99.0, the `workspace` lane's profile values. The entry of
`x86_64` holds one size for both extents, 23,828 KiB: the kept pages of the AArch64 entry less
328 KiB. On x86-64 the image's span equals its kept pages, and a start needs more room above its
image than on AArch64: counted from the AArch64 sizes, the starts nearest the image hold their
classes under their limits and two of three lose them with the headroom less (Linux 6.18, pages of
4 KiB, Rust 1.99.0, the release profile and the `workspace` lane's profile values). The x86-64
sizes stand lower by the 328 KiB those starts have to spare on AArch64. The moved
limit is the row's limit plus the larger of two differences: the image's kept pages less
`base_kept_kib`, and its span less `base_span_kib`. A binary that gains a tool, or a build under
another profile, then has at least the room above each extent that each row had on that image, and
exactly that room above the extent that grew more; an image of another size is no reason to change
a base. Where the span grows more than the kept pages, a start has that difference more above its
kept pages than its row had. A span that grew over 1,024 KiB more than the kept pages moves no
limit: each limited start then fails and names both extents and both bases, because the rows'
classes were read with at most that much more room. Lowering both bases leaves that excess as it
is: find what widened the span against the kept pages, such as a segment alignment or a linker
script, and remove it. A larger bound needs runs at it, recorded in `docs/DECISIONS.md`. The bound
applies ahead of the rounding: each moved limit is rounded up to a whole
number of the host's pages, since the kernel counts whole pages under an address space limit, which
adds less than one page. A reduced start loses its reduction rounded up to whole pages. The
image's read (`Image::read`) returns each refusal by name, among them a listing whose `LOAD`
segments overlap or descend, whose first segment holds
no file bytes, whose file type is not `DYN`, or whose program-header lines differ in number from
the count the listing announces. The cases
`an_image_s_listing_gives_its_two_extents_at_the_host_s_page_under_the_kernel_s_release` and
`a_listing_cut_short_of_its_announced_program_headers_is_refused` plant
each refusal the read returns. The witness case
`chaos_recorded::panel_cases::stage_forms::each_eligible_limit_start_has_its_recorded_result_or_a_witness`
prints the image's two extents and both bases as its first line under `--nocapture`.

`tool_room` also names `headroom_kib` for each architecture. The case
`the_starts_nearest_the_image_s_size_keep_their_results_with_the_headroom_less` classifies the three
starts nearest the image's size under their limits and again with that much less, and requires the
same class. A start with no class under its own limit is reported apart, and the witness case
reports it too. When a start loses its class only with the headroom less, the tool's start needs
more address space above its image than the rows leave to spare. The failure alone does not name the
cause: it can be a new shared library, a deeper stack, a larger allocation ahead of the decision, a
judge's own among them, or a host whose loader, C library or page size differs from the measured
one. The sizes are unmeasured on targets other than the two `tool_room` names. Find what the start
gained before changing a size.
Where the gain stays, lowering `base_kept_kib` and `base_span_kib` of that architecture by the same
size gives every
start that room, the loader starts among them: the start recorded at 21,500 KiB must stay under the
image's span, and those at 25,000 KiB short of mapping a shared library. The case
`chaos_recorded::limits::a_tool_room_of_other_members_or_sizes_is_refused` pins the three sizes of
each architecture, so change its figures with the file's. Run
`cargo test --locked -p kestrike-tools --test tools -- chaos_recorded::`, whose witness case shows
whether the start at 21,500 KiB still ends at its span and those at 25,000 KiB at a shared library.
Record the change of the bases, its size and its reason in `docs/DECISIONS.md`: from then on the
bases differ from the measured extents by what was granted.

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
| committed | `--evidence` | prints one JSON array of the committed files a judgment of that evidence depends on; a receipt binds each of them, with the catalogs and the evidence files beside them | 0 |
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

The judgment's codes: 0 credited, 1 an outcome mismatch, 2 a tool failure, 3 an interrupted run. A
refused judgment whose receipt cannot read a manifest still writes its report and a receipt, which
binds the evidence files, the catalogs, the declarations and the manifests it can read. A
judgment keeps the first read of each evidence name that succeeds, an absent name included, so the
receipt binds the bytes the judgment read; a name whose read was refused or failed is read again at
the next call, and `compare` reads each of its files once through the same reader and keeps none. The
reader refuses a symbolic link at the name itself, while the evidence directory and the directories
above it may be links. It refuses a file whose opened descriptor reports a length above the bound, and
reads a FIFO, a socket, a device or a directory as no regular file from its status, ahead of any open.
The bound is
1 GiB; `compare` holds each `compare-<arm>.argv` to 6 MiB and each `compare-<arm>.exit` to 64 bytes.

The judge's reader is `read_file` of `crates/kestrike-tools/src/kani/evidence.rs`. It reads one name of
the evidence directory under the bound its caller gives and returns the bytes of a regular file of at
most that bound. It returns `Absent` where the status or the open of the name fails with `ENOENT` or
`ENOTDIR`, and `Irregular` where the status of the name or of the opened descriptor shows a FIFO, a
socket, a device or a directory. It refuses with a tool failure in four cases:

- `<name> names no entry of the evidence directory` for a name that is empty, `.`, `..` or holds a `/`;
- `<name> is a symbolic link in the evidence directory` for a link at the name;
- `<name> is larger than <bound> bytes` for a file whose reported length is above the bound;
- `<name> changed while it was read` for a read whose count of bytes differs from the length the opened
  descriptor reported. A rewrite that keeps the length passes this comparison.

The reader closes the opened descriptor once. A failed close behind a whole read is the system's error;
behind a refused or failed read, that read's refusal or error stands. The reader repeats a read that
fails as interrupted and returns the 32nd such failure in a row as the system's error. `compare` gives
`Absent` the line of its kind of arm file with `No such file or directory (os error 2)` and `Irregular`
the line `<name> is no regular file`.

The cases of `crates/kestrike-tools/src/kani/replay_tests.rs` hold the tool, through its library entry
and through `bash scripts/tool.sh judge-kani` started in a checkout the cases make, to the rows of
`crates/kestrike-tools/src/kani/replay_recorded.json`, which a recorder kept outside the tree wrote from
the starts of the judge's Python file at the commit and blob the document's head names, with the
recorder's SHA-256 as `recorder`, its method as `method` and each mark of a recorded text under `marks`.
The judge holds each batch's and each comparison arm's command to `cargo kani -p PACKAGE --lib --exact`
and its harnesses, so the lane lists and runs the package's library target alone; the recorded rows ran
the commands without `--lib`. The replay gives each recorded argument file, each refusal that states
such a command or quotes its first words, and each SHA-256 a blob holds of a changed blob of no mark,
the word `--lib` behind the package, and a row that reads such a blob takes stated difference 16.
The recorded listings name every harness under the one file key `crates/kestrike/src/lib.rs`, a
form no build of the recorded checkout writes. The replay gives each of them the two sources of
that checkout that spell `kani::proof` as its file keys, with the first name under the first and
the others under the second, and a row that reads such a listing, or a blob that holds its
SHA-256, takes stated difference 17.
The recorded evidence holds no dependency record. Ahead of each row the replay writes one record
as `kani-list.d`, and beside each batch output, that names the six Rust sources of the recorded
checkout's two packages that Git tracks; a row whose receipt is compared takes stated difference 18,
and its expected receipt binds each record the evidence holds.
The two proof sources of the recorded checkout each spell one proof that the recorded listing does
not name. The replay names each of those two functions after a harness the listing holds under
that source, the first and the second name of the recorded listing, and gives each SHA-256 a blob
holds of a source's recorded text the SHA-256 of the renamed text; a row that reads such a blob
takes stated difference 19.
The refusal of a declared harness that stands in neither comparison list says that the lane runs the
second arm where the first arm's status is outside 125, 129, 130, 137 and 143, where the recorded
text says that the lane runs both; the one recorded row that holds the refusal takes stated
difference 20.
The made checkout's `scripts/tool.sh` starts the binary that the launcher built on the crate's own
checkout: the cases start `bash scripts/tool.sh judge-kani -h` there once ahead of the rows, so the
crate's test run needs the pinned toolchain and writes that checkout's `target/tools`.

The judge reads the local packages that a build of `kestrike` compiles: `PACKAGES` of
`crates/kestrike-tools/src/kani/surface.rs` names `crates/kestrike`, `crates/spdk-sys` and
`crates/kept-threads`. It scans the tracked Rust sources of each for Kani spellings, checks the
manifest of each for Kani configuration, and binds each tracked file of each in a receipt. The list is
held to the checkout in two directions. `packages` walks the manifests from `crates/kestrike`: each
entry with a `path` in a `dependencies` or `build-dependencies` table, at top level or under a
`target`, reaches a package, an entry with `workspace = true` takes its `path` from the workspace's
`dependencies`, also where the entry holds a `path` of its own, which Cargo leaves unread, and a
`patch` or `replace` entry of the workspace's manifest with a `path` counts as reached; such an
entry of another manifest is passed over, as Cargo passes it over. The scan reads the tracked
Rust sources and each declared source, whatever its extension.
A reached package outside the list is refused by the manifest, the entry and the package, so a
further package is named and not passed over. `build_sources` then refuses a listed package that Git
tracks files of and that no entry reaches. A listed package that the checkout holds no tracked file of
is not read: the recorded checkout of the replay reaches `crates/spdk-sys` alone, and its rows keep the
two packages they were recorded with. The walk leaves `dev-dependencies` out, since the lane's build,
`cargo kani --lib`, compiles none: a listing and a batch of Kani 0.68.0 on this tree compiled
`kestrike`, `spdk-sys` and `kept-threads` and no dev-dependency. An entry whose form does not say
whether it names a local package is refused by name, and so is an entry with a `base`, which places
its path below a directory the manifest does not state. A reached manifest that holds a `workspace`
table or a `package.workspace` key is refused: the walk reads the dependencies a workspace gives from
the top's `Cargo.toml` alone. A declared source that stands in the checkout outside the files the
judge scans is refused by its name, and one the checkout does not hold is passed over.

The lane keeps Cargo's dependency record of each build in the evidence: `kani-list.d` behind the
listing's build and `<stem>.d` behind each batch (`kani.d`, or `kani-N.d` for batch N). Cargo writes
the record beside the library it builds, `kani/<target>/debug/libkestrike.d` of the lane's target
directory, when a build finishes. Each of the lanes `kani` and `kani-compare` takes an exclusive
lock (`flock`) on its resolved target directory ahead of its first change of the evidence,
and holds it until the lane's shell exits; each command the lane starts inherits the lock's
descriptor. A second name of the directory, as a link or a bind mount gives it, meets the same
lock. Where the lock is held, the lane exits 2 with the directory's path on its standard error
and leaves the evidence directory as it stands, since the lane that holds the lock can write
there. The lane fails where another user owns the target directory or a link at its name, and where
the directory's group or every user can write it. Under
the lock the lane removes the `kani` directory of its target directory,
since Cargo's fingerprint compares file times and takes a build that an
earlier run left there, from another checkout or behind a copy that keeps file times, as the build
of this checkout's sources. Where a mount stands at or below `kani`, the lane fails ahead of the
removal. Cargo keeps fingerprints and intermediate files in its build
directory, which a `build.build-dir` of a configuration file sets apart from the target
directory: `kani-compare` exports `CARGO_BUILD_BUILD_DIR`, which outranks that key, as the
`kani` directory it removed, and `kani` refuses a configuration that sets the key through
`judge-genmc config`. The lane `kani` removes the record ahead of
each batch, so the copy it keeps is one that batch's build wrote. A build that does not finish
can leave no record or a part of one: the lane fails behind a listing that left none, and the
judge refuses a batch whose record is absent, is no whole rule or names another set of paths
than the listing's. The target directory is `kani-target` under `RUNNER_TEMP`, or under `TMPDIR` or
`/tmp` where that is unset. The lane resolves that name from the top and builds in the resolved
directory, so a relative name means one place for the listing, which Cargo starts in the
package's directory, and for the batches. The lane fails ahead of provisioning where the name resolves to a place at
or below the checkout, since the record would name the files a build generates there and the
judge refuses a path below the checkout that Git does not track. It fails as well, ahead of the
removal, where the checkout or the evidence directory stands at or below the `kani`
directory that the lane removes, and where the resolved path of the target directory or of the checkout holds a
line feed. The record is one rule, the library's path and a colon, then the absolute path
of each file the compiler read for the library and for each local package it depends on, build
scripts included, and each path a build script asked Cargo to watch, with a space in a path written
as `\ `. `Built::read` of `crates/kestrike-tools/src/kani/built.rs` requires that form and refuses
a record above 16 MiB, a text of several lines or of none, a first word that is no path and a colon,
an empty name, a relative path, a path with a NUL and a path that stands twice. Cargo escapes a
space and no backslash, so a backslash, a space and a slash in a row spell one name with a space
and two names alike; the reader refuses a rule that holds them. That check reads absolute paths,
and Cargo writes the record's paths relative to a directory that `CARGO_BUILD_DEP_INFO_BASEDIR`
or `build.dep-info-basedir` of a configuration file names: the lane clears the variable, and the
shaping rule of `crates/kestrike-tools/src/genmc/configuration.rs` names the key, so `kani`
refuses a configuration that sets it through `judge-genmc config`. Cargo's record is exact for a
name that holds no white space other than a space, does not end in a space and has no step that
ends in a backslash. The
compiler's record escapes a space alone, and Cargo parts that record at every white-space
character, as `char::is_whitespace` reads one, and joins a word that ends in a backslash to the
next: under each of the two pinned toolchains, a name that ends in a tab or in U+00A0 reached
Cargo's record without that end, and a name with U+2003 inside reached it as two names. The
final record shows no such loss, so two checks stand ahead of it. The lane `kani` refuses, ahead
of the listing, a checkout that holds an entry with another name, tracked or not, outside its
`target` and `.git` directories, where the judge refuses every path as untracked (the word
`exact-names` of the tool `lane-read`), and the judge refuses a checkout in which Git tracks one
(`check_names` of `crates/kestrike-tools/src/kani/surface.rs`). `kani-compare` keeps no record
and makes no such check. The record states the lane's top:
the directory above the one path that ends in `crates/kestrike/src/lib.rs`, so a judgment on
another host reads the same names. The judge takes each path below that top, with its `.` and `..`
steps folded, and refuses one that reaches its place through a symbolic link of the checkout or
through a step outside the top, one that is written below the top and steps above it, whether or
not it returns, and one whose `..` step follows a name that is no directory of the judge's
checkout. Each such path must be a file Git tracks or a directory with a tracked file below it,
inside the judge's packages and outside them alike; the judgment refuses
every other path by its name, since no receipt can bind a file that Git does not track. The record
names a watched directory and no entry of it, so an untracked file below a recorded directory is
not refused by this rule; the build script of `crates/spdk-sys` asks Cargo to watch each patch it
reads beside the patch directory, so an untracked patch is refused by its own name. A tracked
file at or below a path outside the three packages is scanned and bound as a file of the packages
is: the build script of `crates/spdk-sys` takes `crates/kestrike-tools/src/measure/sha256.rs` by
`#[path]`, and the record names it. A tracked symbolic link at or below a path the record names
is refused, inside the packages and outside them, and so is a file the record brings in at the
checkout's top under a name a receipt gives an evidence file, such as `Cargo.lock`. A file the
record names itself is scanned whatever its extension, since the record does not say which inputs
the compiler read as Rust; one that is no UTF-8, no `.rs` file and no declared source is passed
over as data. A
path outside the top, such as a file of the build's output directory or an installed library, is
not read. Behind the batches' judgments the judge compares
each batch's record with the listing's and refuses a batch whose record is absent or names another
set of paths. A judgment of evidence with no `kani-list.d` refuses by that name.
`committed --evidence DIR` prints the committed files a judgment of `DIR` depends on: the
declaration, the Verus declaration and inventory, the manifests, the packages' tracked files, the
tracked files at or below the paths that the record of `DIR` names outside the packages, and the
judge's hashed sources. A receipt binds each of them, and the catalogs beside them. Where `DIR`
holds no record the command prints the same list without the files that a record names outside the packages. The record names a manifest or a lock file only where a build script asks Cargo to watch one; the judge binds the
manifests by its own walk and the lane keeps `Cargo.lock` and the Cargo configuration beside it. A
file that a build script reads without asking Cargo to watch it stands in no record.

Two rules hold a declared source to the library target, and each decides what the other cannot.

- The path rule (`check_surface`) decides for every `kani::` path of a declared source, a harness or
  not. The path is refused where the source stands outside `crates/kestrike/src`, under its `bin`
  directory, at its `main.rs`, or at the `path` of a `[[bin]]`, `[[test]]`, `[[example]]` or
  `[[bench]]` table of the package's manifest. A target path in that manifest that is absolute or
  climbs above the checkout is refused by the target's name and the path, ahead of any read of the
  file system, and so is one that passes through a symbolic link, as it is written or with its `.` and
  `..` steps folded.
  The rule reads the source's path and the manifest. It reads no module tree and no `cfg`, and it takes
  Cargo's default layout, a library rooted at `src/lib.rs` and binaries found under `src/bin`.
- The listing rule (`check_listed`, in the judgment) decides whether the build compiles a harness
  source. Kani 0.68.0 keys `standard-harnesses` of `kani-list.json` by the checkout path of the file in
  which a harness's item stands: the module's file, also under `#[path]`; an included file for an item
  that `include!` brings in; the file that defines a macro for a harness whose item stands in the
  macro's body; and the calling file for an item the call hands to a macro. That is the file in which
  the source rule reads the spelling `kani::proof`. So each declared source that spells `kani::proof`
  must be a file key with a harness under it, or the judgment refuses by the source's name, and each
  such key must be one of those sources, or the judgment refuses by the key. A file under `src` that
  no module declares, or that only a module the Kani build leaves out declares, has no key. A key and
  a source are compared with their `.` and `..` steps folded, with no symbolic link resolved, and a
  key that is absolute or climbs above the checkout names no source. The rule also holds each proof
  the source rule can name. A proof is named where the attribute `#[kani::proof]`, also written
  `#[::kani::proof]`, `#[r#kani::proof]` or with an empty argument list, stands outside a string
  on a function with a plain name: behind the attribute come only further attributes that hold no `]`
  inside, a visibility, `const`, `async`, `unsafe` and `extern` with its ABI, and `fn NAME`. For
  each such name a source spells, counted with repeats, the listing must hold as many harnesses
  under the source's key whose last path segment is that name, with or without a leading `r#`, or
  the judgment refuses by the source, the name and both counts. So a source with one listed
  harness is refused where a `cfg` leaves out a named proof of another name in the same file, also
  where the declaration names no such harness. The count is by the name within the file: the
  listing gives a harness its module path and no place in the file, and the rule reads no module
  tree, so a listed harness of the same name in another module of the file counts for a proof that
  a `cfg` leaves out. A proof that a macro variable names (`fn $name`), one behind `cfg_attr` and one spelled
  through an import of `kani::proof` have no name for this rule; the per-file rule and the
  comparison of the harness names with the declaration hold them.

The path rule alone decides for a declared source that spells no `kani::proof`, such as one that
holds symbolic constructors: the listing holds no key for it. The command `inventory` compares the
listing's harness names with the declaration and runs neither rule.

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
The runner reads `--output` and the jar that `--jar` or `TLA_TOOLS_JAR` names in their lexical
form, with empty and `.` components dropped, so a trailing slash or a `.` component names what the
other components name. It creates the `--output` directory with
mode 0700 and, where its parent is missing, makes each missing parent in turn and creates it
again; each failure names the path whose step failed. A parent that is a regular file, or a link
loop in a parent's place, fails the first creation, so the run ends with the system's error at the
output path, `Not a directory` for the file. A dangling link in a parent's place ends the run with
`File exists` at the link. A name that another process takes with another entry than a directory while
the runner makes the parents ends the run with `File exists` at that name, or with the error of the
name's status read where that read fails for another reason than a missing target. A missing parent that ends in `..`,
the output itself included, ends the run with `No such file or directory` and nothing made.
With no `--output`, it makes the evidence
directory under the first parent that takes one, of `TMPDIR`, `TEMP` and `TMP` where set to one
byte or more, then `/tmp`, `/var/tmp`, `/usr/tmp` and the working directory. It keeps a parent
spelled `.` as written and reads every other parent by its text: a relative parent is joined to
the working directory where that directory can be read, empty and `.` components are dropped, and
each `..` is removed with the component before it, so `absent/../made` names `made`. A leading
run of `..` components is dropped behind the root and stays in a relative parent that the runner
could not join to the working directory, and the last parent is then spelled `.`. A parent
that refuses the directory's creation passes
the search to the next; a failed draw of random bytes for the name, and a parent where each of
10,000 drawn names is taken, end the run at that parent. Where every parent refuses, the run
ends with `No usable temporary directory found in [<parents>]`, the parents in the order asked.
`quint-check` makes its `--output`
directory, with the default mode, and its evidence directory under these parents through the same
functions of `crates/kestrike-tools/src/tla_check/command.rs`. A jar whose lookup fails with `ENOENT`,
`ENOTDIR`, `EBADF` or `ELOOP`, a jar path that holds a NUL byte, and a jar path that names no
regular file, are a usage error; any other failed lookup of the jar, `EACCES` and `ENAMETOOLONG`
among them, ends the command with exit 1 and the path's error ahead of the checks that `--workers`
is positive and that each `--case` is known. The runner resolves the jar's path at selection and
gives Java the resolved path. Java on Linux splits a class path at each colon, and under the POSIX
locale it opens each byte above 0x7F of a class path as `?`, so a resolved path that holds a colon
or a byte outside ASCII is a usage error that names the path, ahead of the same two checks, the
evidence directory, the jar's digest and every Java start. An ASCII path reaches Java's open
unchanged under the POSIX and the UTF-8 locale, and the rule reads no locale. `run_case` gives Java
the jar path its caller names and refuses one that holds a colon or a byte outside ASCII as
`Invalid`, ahead of the case's directory.
The runner prints the evidence directory first, retains model and configuration copies and logs,
and writes `results.json` when it finishes. It exits 0 on success, 1 for a failed run, 2 for a usage error,
120 if a standard-stream write fails, and 129, 130 or 143 for a recorded SIGHUP,
SIGINT or SIGTERM, respectively. Behind the summary's encode the runner reads the signal record
ahead of the summary write, and a signal recorded by that read leaves no `results.json`. The
command reads the record for the last time behind the closing line or the line of its failure,
and a signal recorded by that read takes precedence over every other exit: the command removes the
`results.json` its exclusive create made and exits 129, 130 or 143, or exits 1 where the removal
fails. A `results.json` the run did not create stays. Exits 129, 130 and 143 thus stand beside no
`results.json` of the run, and a signal recorded behind the last read leaves the exit that read
found beside the file, exit 0 beside a whole file where every case passed. A SIGKILL, or the loss
of the host, between the summary write and the exit leaves a whole file beside the kill's exit
status or beside no recorded exit. Exit 0, and not the file's
presence, shows an uninterrupted run: the TLC judge refuses a nonzero exit, and evidence with no
recorded exit, ahead of its read of the summary. Once the entry's stream writer observes a
recorded signal, it refuses further writes.
A failure of a step on a Java child, the pipe of its captured output, the reader thread, a read of
the output or the wait for and the end of the child, names that step ahead of the system's error,
and output that is not UTF-8 names its source: `java -version output`, `SANY output`, the model a
mutation edits or the jar's manifest.

The runner library's error, `RunFailure` of `crates/kestrike-tools/src/tla_check/run.rs`, serves two
callers: `run_case`, which a caller of the library starts for one case, and the command, which
writes the error of each variant other than `Interrupted` and `Stream` behind `tla-check: ` on
standard error and exits 1. Its variants:

- `Io`: a system error whose text names its subject, written as the error's own text; class `OSError`.
  The search that every scratch parent refused ends as `Io`.
- `IoAt`: a system error of an operation at a path, an open, read, write, close, start, status
  read or directory creation among them,
  written `<path>: <error>`; class `OSError`. A scratch parent whose drawn names are all taken is
  `IoAt` at that parent.
- `Step`: a system error of a step on a Java child (`the pipe of <output>`, `the reader of <output>`,
  `the read of <output>`, `the wait for <output>`, `the wait for java`, `the end of java`), or of
  the draw of random bytes for a temporary evidence name (`the draw of a temporary name`), written
  `<step>: <error>`; class `OSError`.
- `Case`: a refusal of the case library, with the library's own class.
- `Decode`: bytes that are not UTF-8, written `<source> is not UTF-8: <decoder error>`; class
  `UnicodeDecodeError`.
- `Invalid`: an input or a retained file the runner refuses; class `ValueError`.
- `Runtime`: a failed `java -version`, a failed SANY step or a TLC log the case's checks refuse; class
  `RuntimeError`.
- `Limit`: a byte bound or a deadline that passed; class `Limit`.
- `Sigchld`: SIGCHLD ignored or set with `SA_NOCLDWAIT` ahead of a Java start; class `Sigchld`.
- `Interrupted`: a recorded signal, by its number, written `interrupted by signal <number>`; class
  `Interrupted`. The command exits 128 plus the number. It offers the line
  `tla-check: interrupted by signal <number>` to standard error, and the entry's stream writer,
  which refuses each write once a signal is recorded, leaves that line unwritten.
- `Stream`: a failed write or flush of a standard stream; class `OSError`. The command exits 120
  and writes no line of the stream's own error; where the write or close of `results.json` also
  fails, it writes that error behind `tla-check: ` ahead of the exit.

`run`, the command's entry, installs process-wide handlers that record SIGHUP, SIGINT and SIGTERM
and a SIGXFSZ handler that does nothing, as `process::install_handlers` and
`stream::catch_file_size_signal` state. The process holds one record, which every entry that
installs the handlers shares. A signal of the three that the process inherited as
ignored stays ignored and adds nothing to the record. Each installing call registers a further
recording action for each signal it handles, and an action stays registered while the process
lives, so one delivered signal raises `Interrupt::deliveries` by the number of registered
actions: by two in a process that called `run` twice and no other installing entry. A caller that
reads each rise of the count as one stop request runs one installing entry in its process.
`run` blocks the three signals in the calling thread alone
while the handlers register, so its caller calls it before it starts another thread. `run` then
unblocks the three in the calling thread, those the caller had blocked included, and they stay
unblocked after `run` returns: a handled signal that was pending at entry is recorded at the
unblock and ends the run. The record
keeps the first signal after `run` returns, and a later `run` in the same process ends at that
signal.

`run_case` writes a `RUN  <case>` line (two spaces) ahead of each case's TLC start and a
`PASS <case> (<seconds>s)` line behind each case that passes. The command writes the `Evidence:`
line ahead of those lines and `All <count> expected outcomes verified.` behind them, the last only
where every selected case passed and `results.json` was written and closed. Each progress line is
flushed when it is written.

SANY and TLC receive the jar path as its bytes, which the jar rule above holds to ASCII. The
evidence line prints the directory's native bytes; the JSON record escapes undecodable
bytes. The runner gives `java -version` and its capture one 60-second deadline after
spawn. The supervisor accepts bytes when a nonblocking probe obtains the result by
the final probe and both the capture timestamp and the observed exit meet the original
deadline.

The observation rule holds for every Java child, `java -version`, SANY and TLC alike. Each
reading is of the monotonic clock. The count starts at the reading the supervisor takes when the
spawn returns, ahead of the open of the child's process descriptor. The supervisor observes the exit at the reading it
takes behind the poll that reaps the exit status, and the end of captured output at the reading
the capture reader takes when its read meets end of file, its byte bound or an error. The child
ends in time when the exit and, for captured output, its end both stand at readings no later than
the start plus the deadline; a later reading of either fails the run with the deadline's message,
so a child that exits late and a child whose output a background process holds open past the
deadline each fail alone. The supervisor waits between probes no longer than the time the deadline
leaves, and the deadline's passage ends the count. It opens a process descriptor after launch
and uses that descriptor to poll, signal and reap the direct child. If the open fails, or the
kernel refuses the descriptor's signal while the child is unreaped, the supervisor kills and
reaps the child by its process ID. Behind a signal the kernel takes, the supervisor sends no
second signal, and the descriptor's wait can fail in three ways. `ESRCH` or `ECHILD` counts as
the child's reap. `EINVAL` or `ENOSYS`, which a kernel whose `waitid` takes no process descriptor
returns, makes the supervisor poll for the killed child's reap by its process ID and report the
result of that reap alone. Every other error is kept: the supervisor makes no further descriptor
wait, polls for the reap by the process ID, and reports the kept error once the child is reaped,
and that error joined to the reap's failure or timeout otherwise. Each poll for a reap, the one
behind a refused signal included, runs for five seconds from its start and then makes one more
wait, and a reap that wait finds counts. On error, a
direct-child reap and a bounded worker join can follow the deadline. Behind a failure, the
supervisor ends the child and then checks for a recorded signal: a recorded signal replaces the
failure and a failed end of the child, and a failed end of the child replaces the failure, so an
exit of 129, 130 or 143 alone does not show that the child was reaped.

The runner searches the child's `PATH` for `java`. A candidate that fails with `ENOENT`, `ENOTDIR`,
`EACCES`, `ESTALE`, `ENODEV` or `ETIMEDOUT` lets the search try the next candidate. Other errors end
it. When the search exhausts its candidates, any `EACCES` takes precedence over the last error.

On supported Unix hosts, `profiles` prints ordered profile names and `cases` prints case names and outcomes in declaration
order. `properties <name.tla>` reports the properties of a model that completing, unmutated cases
check, after removing configuration rebindings. It hashes the bytes it parses. An unreadable model
or base produces an `unreadable` document. Each document is one JSON line; usage and evaluation
errors leave a line on standard error. The receipt verifier uses the library's cases,
model parser and configuration helpers in its own process. It resolves the cited model
under its own path rules and derives properties from bounded model and base reads.
The TLC checker declaration supplies the obligation modules; during credit the
runner's profile names identify which receipt modules name runner profiles.

## The TLC judge

The embedded recorder in `crates/kestrike-tools/src/judge_tlc/registry_recorded.json` reproduces the
historical Python answers at the revision in its header. For rows that differ,
it emits the embedded `library` result and `stated` reason alongside the Python
answer. The Rust registry tests compare the current library with those results.

```sh
bash scripts/tool.sh judge-tlc installed --jdk <directory> --jar <jar>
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

- `installed` compares the jar's digest with the registry's `jar.sha256`, lists each directory of the tree at
  `--jdk` and compares that tree's digest with `java.install`, and starts no program. It prints nothing at exit 0
  and ends at the first difference with the path, the digest it read and the declared one, or at a directory it
  cannot list. It refuses a `--jar` that is no regular file, a FIFO among them, and waits for no writer. The `tlc`
  lane runs it ahead of its first start of the cached Java or jar and behind an install.
- `identity` records `java -version`, the digest of the JDK tree two levels above the resolved `--java`,
  the jar's digest and manifest version, each `.tla` and `.cfg` digest, and the compiled `tla_check`
  source digest in `identity.json` and
  `pins.txt` of the evidence directory, which it makes with its parents. `java -version` has 60
  seconds to end; the jar is read once, up to 256 MiB. The source digest covers every file the build
  hashes under `crates/kestrike-tools/src/tla_check`, `command.rs` and `run.rs` among them, the two
  modules the runner library compiles on Linux alone; the judge compiles on Linux alone as well, and
  the registry case `the_runner_digest_covers_each_module_the_runner_compiles_on_linux_alone` holds
  the library's Linux-gated modules to that list.
- `judge` checks the identity record, the static contract of the registry against the runner's cases and
  the models, the lane's recorded command, its output's first line, its exit and each case's result,
  retained inputs and logs, and writes `report.json`, then `receipt.json`, which binds the report's
  digest and, where the judge could read the receipt's other inputs and the evidence holds a readable
  `commit.txt`, that record's. A record that holds other bytes than
  the revision and one line feed is a tool failure. Each case's recorded command is held to every word the
  runner starts. A runner's exit 120, a failed write to one of its standard streams, is a tool failure,
  whatever `results.json` holds. It prints the report on one line and its reason, where it has one, on standard error, and
  exits with the report's code: 0 credited, 1 an outcome mismatch, 2 a tool failure or drift, 3
  incomplete. Without `--revision` it starts `git -C <top> rev-parse --verify --quiet HEAD^{commit}`, which has 60
  seconds to end; where Git exits nonzero, as at an unborn `HEAD`, the receipt's revision is null.
- `pins` prints the registry entry of each case of a run that the judgment credits under the profile
  `tlc.argv` names, with the comparisons with the registry's `cases` map left out. It reads none of the
  inputs that the receipt alone binds, `commit.txt` and `pins.txt` among them. A refused run prints
  nothing and exits with the refusal's code.
- `derive` prints `{"report": ..., "receipt": ...}` on one line with sorted keys, judged away from the
  lane's host, writes no file and exits 0 whatever the report's code. `profile-cases` prints the names
  of a profile's cases in name order, and `model-files` the model, configuration and runner
  source paths the receipt binds, relative to the top. These two commands print JSON arrays.
  [Rules held twice](#rules-held-twice) describes how the verifier uses these interfaces.

A usage fault writes the usage block and a line `judge-tlc: error: <words>` and ends with exit 2. `judge`
and `pins` end a refused run with the refusal's code, 1, 2 or 3, and one line that opens `judge-tlc: `;
`installed`, `identity`, `derive`, `profile-cases` and `model-files` end a refusal with exit 2 and that
line, and an error outside a word's refusal classes ends with exit 1. At exit 0 standard error is empty, and a failed
write of a standard stream ends with 120. `identity`, and `judge` without `--revision`, refuse with exit
2 ahead of the child's start where SIGCHLD is ignored or set with `SA_NOCLDWAIT`. `pins` refuses where
`tlc.argv` differs between the read that names the profile and the judgment's read. Each JSON file is
read once up to 1 GiB and refused where it nests deeper than 256 levels. The tool trusts the directory
`--evidence` names and the paths `--jdk`, `--java` and `--jar` name, which it reads and writes by name; each file
it judges under the evidence directory opens with no link followed below that directory.

## The document-figure scan

```sh
bash scripts/tool.sh scan-document-figures [--base BASE] [--head HEAD] [--at COMMIT]
```

The tool refuses a commit that adds to a page under `docs/` a time, a rate or a share that a run
read, and lists each one that passed by a mark. With `--at` it judges one commit on the way to HEAD, for
the figures that HEAD no longer holds. [Figures of a run](writing.md#figures-of-a-run) gives
the rule and the marks, and the tool's help states what it misses. Exit 0 passes, 1 refuses, 2 has no
verdict and 120 is a failed write.

## The research-artifact scan

```sh
bash scripts/tool.sh scan-research-artifacts [--head REV]
```

The tool judges the tree of one commit, `HEAD` by default, through Git. Git finds the repository from
the caller's working directory and Git environment (`GIT_DIR` and `GIT_WORK_TREE` among it), so a
subdirectory of a checkout scans that checkout. The rules judge the committed tree, which the tool
reads from its top: `git grep` takes the commit ahead of `--` and the pathspec `:(top)`, with
`--full-name`, `--no-literal-pathspecs` and `--threads=1`. The verdict is the same from every directory of the
checkout, under a work tree above the checkout, as `GIT_WORK_TREE` or `core.worktree` can name one,
under a work tree that names no directory, under `GIT_LITERAL_PATHSPECS`, and beside an entry of the
work tree named as the commit's full id. With `GIT_GLOB_PATHSPECS` and `GIT_NOGLOB_PATHSPECS` both
set, Git refuses every pathspec, `git grep` ends 128, and the scan ends with exit 2 and no refusal
line. The state of the local checkout can also keep Git from
giving a verdict: with `submodule.recurse` set to a
value Git reads as true (`true`, `yes`, `on` or a number other than 0), an
active submodule whose local repository lacks the commit its gitlink records makes `git grep` fail,
which ends the scan with exit 2 and no refusal line.
`git grep` searches with one thread, so Git reads no `.gitmodules` of the work tree ahead of its search:
with `submodule.recurse` true and a `.gitmodules` there that Git cannot parse, the scan judges the committed
tree.
The tool's reference is the script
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
the targets, the crates and `autobenches`.
`git grep` takes `--threads=1`, so it starts no search thread, whatever the host's processors and
`grep.threads` name: with no count Git starts one thread for each processor and maps a stack for each, which
a caller's bound on address space can refuse, and the pre-push tool runs the scan under its caller's limits.
No count promises a verdict under such a bound: where an allocation of Git fails, `git grep` ends 128 and
the scan ends with exit 2 and no refusal line.
Ahead of the first read one `git cat-file --batch-check -Z` resolves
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
- `git grep` searches with one thread, where the script's `git grep` names no count and Git starts the count
  `grep.threads` names or one thread for each processor. Under a caller's bound on address space that those
  threads' stacks pass, the script's `git grep` ends 128 and the script ends with exit 2, and the tool
  judges the tree. With `submodule.recurse` true and a `.gitmodules` in the work tree that Git cannot parse,
  the script ends with exit 2 on a host of two processors or more, and the tool judges the committed tree.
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

## The no-Python rule

```sh
bash scripts/tool.sh no-python (--staged | --pushed | --commit COMMIT [--since BASE])
```

No tree that an entry below judges holds Python; under `--since`, a first parent that the range does
not hold is read for the comparison alone and gets no verdict. One function, `judged` of
`crates/kestrike-tools/src/tools/no_python/tree.rs`, reads one tree and returns its faults. The
hooks, the build script and a bare `--commit` call it. With `--since`, the tool reads each commit's
tree by the same rule and compares the commit's port list and shell files with its first parent's.
`judged` reads the tree alone: it takes no base commit and compares no count, and the
one list it reads is the rule's own source file in the tree it judges. A tree fails:

- for each tracked path that ends in `.py`, `.pyi`, `.pyw` or `.ipynb`, in any ASCII case, whatever the
  entry is: a regular file, a link or a submodule;
- for each regular file whose first line opens with `#!` and a word that does not open with `[`, and
  holds the letters `python` in any ASCII case;
- for each line that starts a Python interpreter in a regular file whose name ends in `.sh`, in a file
  whose first line opens with `#!` and such a word, in a `.yml` or `.yaml` file under `.github/`, in a
  file named `Makefile`, `makefile` or `GNUmakefile` or whose name ends in `.mk`, and in a file under
  `scripts/` whose name ends in neither `.json` nor `.jsonl`. Such a line is no comment line, its first
  byte that is no space or tab being other than `#`, and holds `python` as a whole word, alone or
  followed by digits and dots, which one `t` may follow behind a digit: `python`, `python3`,
  `python3.12 -m venv`, `python3.13t`, `env python3` and `${PYTHON:-python3}` each hold one, and `setup-python`, `python_lines` and `python.org` hold none. A file whose name ends in `.rs` is none of these files: the word stands in a Rust source's module names, recorded arguments and comments, so the rule reads a Rust source by the two items below alone, also where it is an entry of `scripts/` or opens with another interpreter's line than a shell's.
  A file whose name ends in `.rs` and whose first line is a shell's, by the test of a shell file
  that [Where the rule runs](#where-the-rule-runs) states, is a shell text that the compiler can
  read as a Rust source as well, so the rule reads it line by line, as it reads a file of any
  other name with that first line, and by the two items below. A line of it counts once: one that
  the item below takes is a line of that item alone, also where the reading by lines takes it, and
  a comment line of the shell that holds a form of either item is a line of theirs;
- for each line of a regular file whose name ends in `.rs` that names a Python interpreter as a
  program to start, in one of three forms. The first is the one argument of a `Command::new`, behind
  any `&` and with or without a comma behind it: a string literal that spells the name, alone or as
  the last part of a path, or a constant or static of the same file whose value is such a literal,
  named alone or by a path, which may open with `::`, with a type in angle brackets, as
  `<Runner as Tool>::PROGRAM`, or in a macro's text with `$crate`, and hold a generic list behind
  any word; `<Command>::new` is read as the plain form, and so is a generic list behind `new` in
  which each `<` opens a list and each `>` closes one. A generic list behind `new` runs to the
  `>` that closes it: a `>` of an arrow or inside parentheses, brackets or braces closes nothing.
  Where the receiver stands in angle brackets, that reading holds for a path that ends in `Command`; a
  reference, a pointer and a type behind `dyn` or `impl` are no such path, and a start behind one is read by
  the count of `<` and `>` alone. One list is read otherwise behind such a receiver whose brackets open with
  `&`, `*const`, `*mut`, `dyn`, `impl` or `fn`: where both readings end it at one `>` and it holds a `<`
  that the two close apart, the count alone reached that end by a miscount, and such a start passes, as in
  `<fn() -> Command>::new::<{ 1 < 2 }, fn() -> u8>("python3")`.
  A macro's repetition whose separator holds an angle bracket, as `>`, `<` and `=>` do, can be the
  exception: where the separator stands in the list itself, inside no parentheses, brackets or
  braces, the reader may not find the end of the list, behind `new` or in an
  argument's path, and such a start then passes; where a bracketed group of the list holds the
  repetition, as a macro's call does, the reading passes over it and the start is read.
  The second is the value of a constant or
  static: a string literal that spells an absolute path whose last part is the name. The third is a
  string literal that spells a script's text, its first line opening with `#!` and a word that does
  not open with `[`, in which the word behind an `exec` on a later line is such an absolute path.
  The word ends at white space and at a shell
  operator and counts with the quote marks at its ends aside; where it opens with a quote mark it
  counts as the bytes up to the mark that closes it as well, which in double quotes is no mark that
  a backslash takes, and either reading is a finding. The word behind each `exec` is read, the one
  behind the label of a case arm among them. The name is `python`, alone or followed by
  digits and dots, which one `t` may follow behind a digit, and nothing more: `python3`,
  `/usr/bin/python3.12` and `venv/bin/python` each name it, and `python3-config` and `python3 -c`
  do not. A comment and a char literal hold no form. No row of the port list passes such a line;
- for each line of a regular file whose name ends in `.rs`, outside the rule's own two directories
  `crates/kestrike-tools/src/tools/no_python/` and `crates/kestrike-tools/tests/no_python/`, whose
  sources hold such texts as the rule's words and its cases, that holds one of two forms of a
  start of a Python interpreter, in the text of a string literal or, for the second of the two,
  in the source's code, where the line is none of the item above.
  Such a line is a starting line, as a line of the third item is, and passes on a row of the port
  list. The text is the literal's bytes: the escapes `\n`, `\r`, `\t`, `\0`, `\\`, `\'` and `\"` are
  read as the bytes they spell and a backslash at a line's end as nothing, with the white space
  behind it, and a raw literal's bytes stand as they are. The name is the name of the item above:
  1. the text's first line, which ends at its first line feed, is a script line of a Python
     interpreter by the test of the second item: `#!`, a word that does not open with `[`, and
     `python` in any ASCII case, as the first line of a stand-in's text. A literal that opens with
     a Rust attribute (`"#![python]"`) passes, as a file that opens with one does;
  2. `exec` or `env`, one space or tab or more, and the name as the executable's one shell word:
     `exec python3 "$@"`. The word ends at the text's end, at a space, a tab, a line feed and a
     carriage return, and at `<`, `>`, `|`, `&`, `;`, `(`, `)`, a quote mark and a backtick:
     `exec python3</dev/null` holds the form and `exec cat>/tmp/python3` does not. The name is the
     whole of the word's last part: a path may stand ahead of it, as in `env /usr/bin/python3`,
     and nothing stands behind it, so `exec python3+custom` and
     `cannot exec python3: permission denied` hold no form. A word that opens with `-` is an
     option and no executable. Behind `env` a word that holds `=` is an assignment and no
     executable, ahead of its first `/` or behind it: `env build=debug/bin/python3` and
     `env group/key=/opt/python3 true` hold no form. Behind `exec` the word is the executable
     whatever `=` it holds, so `exec build=debug/bin/python3` holds the form. The form
     reads `exec` and `env` at any byte of the text, also behind an escape, as in
     `"shift\nexec python3"`, and at the end of a longer word, as in `pyenv python3`.

  The second form is read in the code of a source as well, as in the tokens of a macro's call
  (`sh!(exec python3 </dev/null)`) and in a shell text in a file whose name ends `.rs` and whose
  first line is no shell's, which the rule reads as a Rust source: a word of
  the code that ends in `exec` or `env`, one space or tab or more behind it in the source's bytes,
  and the executable's word by the same test, read in those bytes. The name of such a word is a
  piece of the source, so a name that stands in a comment is none (`env //python3`). A comment
  of the Rust source holds no form of either reading, and the first form is read in a string
  literal's text alone.

  A form of the second kind stands on the line of the source that holds it, once for a line,
  so a row of the port list for one line of a literal covers no start on another: two forms on
  two lines of one literal are two starting lines, and two on one line are one. The rule reads a
  literal's text one line at a time. A line of the text ends at a line feed of the text, which
  the escape `\n` spells as well: of `"#!/bin/sh\n\`, `    exec python3 \"$@\"\n\` and
  `    echo done\n"` on three lines of a source the second alone is a starting line, since the
  first holds of that line nothing but the backslash that carries it on. A line that a
  backslash at a line's end carries on is one
  line of the text, and where it stands on more lines of the source than one its form stands on
  each of those lines that holds a byte of that line which the literal spells, whichever of them
  holds the form's own bytes: `"exec \` with `python3 run"` on the line below is a starting
  line at both of the two, and so are `"set -e; \` and `exec python3 run"` below it. Each such
  line needs its own row of the port list, and a start added or rewritten on any of them is a
  line with no row. A line of the source that holds white space alone, which the backslash takes
  with the line feed, or nothing but the backslash that carries the text on, holds no such byte
  and is no starting line. The first form stands on the line on which its literal opens,
  where its `#!` stands. An `exec` of an absolute path on a later line of a script's text that the
  item above takes with the line on which the literal opens draws no second line by these two forms,
  and neither does another start on the same line of the text.
  The reading by lines of a shell text can take the line of the `exec` as well.

  Where a Rust source opens with an interpreter line as the compiler tells one, a shell's
  among them, the rule reads
  the bytes behind that line by the item above and by the two forms, since the compiler reads no
  token of the line: a quote or the opening of a comment on it takes no code below it. A source
  opens with one where, behind a byte order mark or none, it opens with `#!` and the first byte
  behind that `#!` which is neither white space nor part of a comment that is no doc comment is
  no `[`. With a `[` there the line opens an inner attribute and is cut with its source. The
  second item reads the line itself, as it reads each file's first line.

The rule reads a Rust source by a reader of its own in `rule.rs`, which finds the comments, the char
literals and the string literals of the text: the build script compiles the rule with the standard
library alone, as [Where the rule runs](#where-the-rule-runs) states, so the crate's reader of Rust
text is out of its reach. For the class on a program's name the rule cuts a Rust source into its
pieces only where the source's bytes, its comments among them, spell the name directly behind a
`/`, or directly behind a `"` where they hold `Command` as well, as a word or inside a longer one.
Between the mark and the name may stand a backslash with a line feed or a carriage return directly
behind it and further ASCII white space. Every other source is held whole and read
no further for that class. For the two forms of a
literal's text and the second form in a source's code the rule cuts a source, and reads a
literal's bytes, only where the
source's bytes hold the letters in a place a form may hold them: in the bytes
that spell the first line of a text that opens with `#!`, or as the name behind a
`/`, white space or the escape of a tab, with the text's end, a byte that ends a word or a backslash
behind it, and with `exec` or `env` ahead of it on the same line of the source or on a line that a
backslash carries on to it, past lines of white space alone. In a literal with escapes the bytes
of a first line end ahead of the first escape of a line feed, of the quote that closes the
literal and of a line feed that no backslash takes, and go on past a backslash at a line's end
and the white space behind it; in a raw literal they are the source line on which the text
begins, with each line that a backslash at a line's end would carry it on to. The search ahead of
the cutting reads the source's bytes as they stand, its comments and its code among them. So a
source whose bytes hold the letters in no such place, as one that holds them behind a script's
first line alone, is not cut into its pieces for the two forms, and one that holds them
there in a comment alone is cut, within
the limit on one source's pieces and lists, though a comment holds no form. The verdict on a
literal is that of its own bytes.

The rule reads text, and these pass it. Each stays the reviewer's, as
[the review policy](../../REVIEW.md) states:

- a line that starts Python by a word spelled in pieces (`pyth''on3`) or built at run time;
- an interpreter whose name the text does not spell: one under another name, as `pypy3`, or one that
  another program starts, as `uv run tool.py` does. Where the text spells the name behind another
  program, the items under "A tree fails:" decide: `env python3 tool.py` is a starting line of a
  shell file, and a script's text that a Rust source hands to `sh -c` is read for its `exec`;
- a line of a here-document that a listed line feeds to an interpreter, and a `#!` line inside a
  here-document that writes a helper, which the rule reads as a comment line;
- a start of Python in a Rust source in a form the rule does not read: a name whose letters `python`
  the source spells in pieces alone or builds at run time, a name in the literal of a `Command::new`
  or in a constant's value with an escape or a backslash at a line's end inside it or directly ahead
  of it, as in `Command::new("python\x33")`, the declaration of a constant whose absolute path has its
  first `/` spelled with an escape, as `"\x2fusr/bin/python3"`, though a start by that constant is
  refused where a later `/` stands plainly ahead of the name, as it does there, a name in a script's
  text with another
  escape than the seven the rule reads inside it or directly ahead of or behind it, a name that a
  `let`, a parameter or a field
  holds, as in
  `let python = "python3"; Command::new(python)`, a constant of another file that no constant of
  this file shares its name with, a program that a function looks up on
  the `PATH`, the name as the argument of a call that the reader takes for no `Command::new`, in
  `Command::new("sh").arg("-c").arg("python3")`, `host_program("python3")`,
  `Pair::<Command, u8>::new("python3")` and `<Factory<Command>>::new("python3")`, where it takes
  `Factory::<Command>::new("python3")` and `<&Command>::new("python3")` for one,
  a line of a script's text that the shell itself joins with the next, the code of a
  doctest, which stands in a comment, a start by `Command::new` with its literal in parentheses, a
  `Command::new` in parentheses that close ahead of its call, as in `(Command::new)("python3")`,
  and a start through an alias of `Command` whose call holds no word `Command`. Among the texts that
  are refused though they may start
  nothing are: an `exec` of such a path in a comment of a script's text; a word behind an `exec`
  that is such a path by one of its two readings alone, as `exec '/usr/bin/python3'x`; a start by
  a constant where another constant of the source under the same name holds the interpreter's
  name; a call behind the `>` at which the count of `<` and `>` alone ends a generic list behind
  `new`, as `Command::new::<{ a > ("python3") }>(x);` holds one inside the list's braces; and a
  start whose argument's path ends, where each `>` is taken for the end of a list, at a name that
  holds the interpreter's, as `Command::new(Wrap::<{ a > ::PROGRAM) }>::OTHER)`. A start by a
  constant, named alone or by a path, and one by the name of a `let` or a parameter
  is refused where any constant or static of the source
  under that name holds the interpreter's name, whatever path names it: module paths do not tell
  two constants apart.
  A constant's value is read behind a type that a macro's call spells, whichever of the three kinds of
  bracket opens its group, and a static or a constant that a raw name names `mut` is a declaration as any
  other. A brace of a const argument in the type, as in `const P: Name<{ N }> = "python3";`, ends the search
  for the value, and a start by such a constant passes.
  Where the search ends at the `=` of a binding in the type's angle brackets, as in
  `const P: <dyn Iterator<Item = &'static str> as Iterator>::Item = "python3";`, the value is searched a
  second time with each group in angle brackets passed, and the value behind the type is the constant's.
  The `=` of a binding is one directly behind a word that stands directly behind a `<` or a `,`, with no
  literal and `;` behind it, so a binding whose name has a generic list of its own, as `Gat<'a> = X`, is not
  taken for one, and a start by such a constant passes.
  A name that a `use` renames with `as` counts as the name it was brought
  from, so a start by the new name is refused where a constant of the source under the old name
  holds the interpreter's name. A `use` in a macro's text is read through a repetition in its
  path, `$(..)` with a separator of one piece that is no bracket, of `::` or none, and its mark,
  and a rename behind it or inside it counts as any other where the source spells the name it
  brings,
  and a macro's parameter ahead of `as` brings none behind the start of the first repetition of its `use`.
  Ahead of that start it brings its word, as in a `use` with no repetition.
  Behind a repetition's mark and as its first piece, `as` renames each spelled word that
  may end the path there, the words ahead of a repetition that may stand no time among them. A
  `$(` of another form, a separator of two other pieces as `=>` among them, ends the `use`. No
  macro is expanded.
  A repetition that may stand more than once with no separator puts its first piece behind its last, so an
  `as` that opens one renames the words that its pieces leave as well.
  Where a repetition that may stand no time stands ahead of an `as` inside such a repetition, as `$(::$m)?`
  does in `$($(::$m)? $(as TOOL, $x)?, P)+`, the `as` can stand behind the last piece as well, and the reader
  does not take it for one that opens the repetition: it does not rename `P`, and a start by `TOOL` passes
  where `P` holds the interpreter's name. So it is with the second of two such repetitions that each open
  with an `as`: in `$($(as A, $x)? $(as B, $y)?, P)+` the `as` of `A` renames `P` and that of `B` does not,
  so a start by `B` passes as one by `TOOL` does.
  A `*` leaves no word to end the path,
  and a name `r#as` is a name and renames nothing. A name `r#use` opens no import, and a parameter `$use`
  opens one unless `as` or one `:` stands directly behind it, so a cast by either is no rename; inside an
  import, ahead of the `;` that ends it, one outside every bracket opened since its opening and no separator
  of a repetition, such a word is read in one of two ways. Where the walk of the import ended ahead of the
  word, as at a `$(` of another form, the walk is taken up at the word and reads the repetitions behind it.
  Where the walk read the word, the pieces behind it are read a second time as a `use` with no repetition is
  read, and there a parameter ahead of `as` brings its word. A repetition's separator is passed unread, so a
  name that stands as one is brought under no name.
  A name spelled with a byte above 127 counts as any name, since
  the compiler compares names in their composed form and the reader holds no table of it. So a
  path to another module's constant of the same name,
  `Command::new(vcs::PROGRAM)` beside another module's `PROGRAM = "python3"`, is refused though
  it starts nothing, as a bare name, `Self`, `crate` and a type's word are. The remedy is to
  give the two constants distinct names in ASCII, with their uses, or, where a trait fixes the name, to move the
  constant that holds the interpreter's name, or the other one with each start that names it,
  into another source. A harmless constant that stores the interpreter's bare name as data is
  no fault of a source: the remedy is for the collision of two names alone. A start inside a
  macro's call is read as the pieces the source holds, and the reader expands no macro.
  A call of a macro that rewrites its input, or a macro's text whose parameter gives a bracket, can make a
  start out of pieces that are each harmless, and the reader draws no line for it. So does a start behind
  `<dyn::module::Command>` in a source of the 2015 edition, where `dyn` may name a module, ahead of a
  generic list behind `new` that the two readings end apart, as one with an arrow, or that the count alone
  ends by a miscount.
  A start with an empty generic list directly behind `Command` passes, in any spelling, as
  `Command::<>::new`, `<Command<>>::new` and `<Command::<>>::new`. So can a start behind a
  generic list, of `new` or of an argument's path, that holds a macro's repetition whose separator
  holds an angle bracket and stands inside no parentheses, brackets or braces of the list, as
  `Command::new::<$($t)>+>` does, and a start that holds a repetition
  itself, in its receiver, around the list behind `new` or in its argument's path; a repetition
  that ends ahead of the word `Command`, or that stands inside a group in angle brackets of the
  argument's path, hides nothing. A separator that holds `>` or `<` can hide a list's end, as `>`,
  `<` and `=>` do. A repetition separated by the arrow
  `->` is read, since the arrow's `>` closes nothing, and its start is refused. The three forms
  of a repetition in the start itself are: in the argument's path,
  `Command::new($($module::PROGRAM)::+)`; in the receiver,
  `$($module::Command)::+::new("python3")`; and around the list behind `new`,
  `Command::new$(::<$t>)?("python3")`.
  The tree holds no such start: the tool `measurement-frame` refuses an anchor whose
  symbol is a declaration or an enum variant and whose path ends in `.py` with
  `source <path> is a Python file, and this check reads Rust sources alone`, and starts nothing
  to read one: judging an anchor can start the build of the source lister, the lister itself and
  Git's listing of the tracked files, and no interpreter. An `exec` of the bare name in a script's text,
  which the `PATH` resolves, and an `exec` in a text with no `#!` line are no form of the class on a
  program's name, and the second form of a literal's text takes both where the word behind the `exec`
  passes that form's test on a line of the text that the form reads: the first line of a literal
  that the rule reads for the two forms, or a later line in which the source spells the name as the
  second form reads it;
- in the text of a string literal of a Rust source, or in its code, a start in another way than
  the two forms. What the items above say passes is said of the class on a program's name: the two
  forms read each line by themselves, and a line that holds one is a starting line whatever that
  class passes on it. A
  line of a shell text that calls a file named `python3` by its bare name or by its path, with
  neither `exec` nor `env` ahead of it, as `"#!/bin/sh\n/opt/scratch/python3 \"$@\"\n"`: a form
  that refused it would read a path and a name with an argument behind them, and would take path
  literals and recorded commands that start nothing. A name behind an option of `env`
  (`env -i /usr/bin/python3`), behind an assignment of `env`
  (`env PYTHONDONTWRITEBYTECODE=1 python3`) or behind an option of `exec` (`exec -a py python3`),
  and a name behind a quote mark (`exec "python3"`), which the class on a program's name takes
  only as an absolute path behind an `exec` of a script's text. A name that a format argument, a
  shell variable or a constant fills (`exec {python}`, `exec "$PYTHON"`): no reader of text can
  refuse it, since the name is no part of the text. A name whose letters `python` the source
  spells in pieces alone: with a backslash at a line's end inside them, with another escape than the
  seven the rule reads, or through `concat!`. A name with such an escape inside it or directly ahead
  of or behind it, in the word behind an `exec` or an `env` (`"exec python\x33"`,
  `"exec /usr/bin\x2fpython3"`, `"exec python3\x20run.py"`); the first form asks
  for the letters alone, so `"#!/usr/bin/python\x33"` is a starting line. An `exec` or an `env` with
  such an escape directly
  behind it (`"exec\x20python3"`). A script line behind a backslash at a line's end
  that opens the literal: the first form reads a literal whose bytes between its quotes open with
  `#!`. A script line that does not open its literal is no first form, on a later line of the
  literal as behind other bytes of its first, and is a starting line only where it holds the
  second form, as `#!/usr/bin/env python3` does. A literal whose first line opens `#![`, as
  `"#![tools]/bin/python3"`, which passes as a file whose first line opens so does: the rule's test
  of a script's first line reads `#![` as the opening of a Rust attribute. A form in a comment: a
  line of a doc comment is a comment line to the reader, though `cargo test` compiles and runs its
  fenced code as a doctest. A conversion of the name's literal that is no method call on it, as
  `Command::new(String::from("python3"))`, which passes the reader of ordinary calls as a
  literal in parentheses does: that reader takes a literal of the name with a method call
  directly behind it, as `Command::new("python3".to_owned())`, as a line of the class on a
  program's name, which no row of the port list passes, and reads no other conversion;
- a start of Python in a file outside the classes above, as a source in another language than Rust;
- a new helper written in shell that starts no Python, at the hooks and in the build: the rule on a
  tree fails no file for being a shell file, and
  [What gets committed](../../AGENTS.md#what-gets-committed) has every new script, helper and tool
  written in Rust. The hosted step fails the commit that adds a shell file, as
  [Where the rule runs](#where-the-rule-runs) states.

### The port list

`crates/kestrike-tools/src/tools/no_python/left.rs` holds the port list: each line of the tree that
starts a Python interpreter today, verbatim, with its file. A starting line passes where the list holds a row of its path
and its bytes that no other line of the file has taken. A starting line with no such row is a fault,
and so is a row that no line of the tree takes, so a tree passes with exactly the listed lines. The
change that ports a line removes its row in the same commit. The last row left with the port of the
hardware workflow's, the reach measurement's and the GenMC recipe's lines, so the list stands with no
row and a tree passes with no starting line. The list holds lines of the files the rule reads line
by line: a line of a Rust source that names an interpreter as a program to start is a fault with or
without a row. A line of a Rust source that a form of a literal's text or of the code makes a
starting line passes on a row
as every starting line does; the list holds none, and the case
`no_python::rule::each_row_of_the_port_list_is_a_starting_line_of_a_file_the_rule_reads` holds each
row of the checkout's list to the rule's verdict on a tree whose file at the row's path holds the
row's line alone: with the row, the tree has no fault. A change that lists a row of a line that starts
an interpreter by another line of its file, as a line of a script that its `#!` line alone names,
changes the case with it. A line that holds the first form of a literal's text can wait in no row,
since a row's text ends at the first `"#` and such a line holds one: its cure is its removal.
A listed line keeps its bytes and its path, white space included, until its port: a
change of either leaves a row that no line takes and a line that no row takes, and the port, with
the row's removal, is the cure of that fault.
The list is a constant of the rule's source: no option, other file of the tree or variable adds a row,
so a new starting line needs an edit of the rule itself, which
[the review policy](../../REVIEW.md) has a reviewer report. A change that adds a starting line
together with its row passes the hooks and the build script, which read one tree. The hosted step
fails it where the commit's first parent holds a port list: a row enters the port list of a commit
of the range it reads only for a line that the tree of the commit's first parent, read by the same
tool, already holds as a starting line at that path, once for each occurrence. Where the base
already reaches the commit, the range holds no commit and no row is compared, as the paragraph on
the hosted step's range says below.

Each entry reads the list from the tree it judges, the file's text in the index or in the commit, so
a tree is held to its own list whatever checkout built the tool: a change that stages a new line
without its row, or a row without its line, fails at the hook that reads that index. The text has one
form: after `pub const LEFT: &[(&str, &str)] = &[`, each row is the path between double quotes and
the line between `r#"` and `"#` in parentheses, and `];` ends the list. A list of another form, and
an entry at the list's path that is no regular file, give no verdict, and so does a tree that holds
no entry at the path, as a commit older than the rule. The case
`no_python::rule::the_checkout_s_port_list_reads_as_the_list_the_crate_is_built_with` holds the two
readings of the checkout's list to the same rows.

### Where the rule runs

The pre-commit hook runs it on the index, the pre-push hook on each pushed tip, every build of the workspace on the index through the build script of `crates/no-python`, and the hosted job on the head of each pull request of this repository and of each push to `main`, with each commit the change adds to the first-parent chain below that head.

| Entry | Tree | Started by |
| --- | --- | --- |
| `no-python --staged` | The whole index, from any directory of the work tree; an unmerged path once, at its stage 2, the side of the branch being merged into, and where that side holds none at stage 3, else at stage 1 | `.githooks/pre-commit`, behind the comment-marker scan and the tool `tracker-references` |
| `no-python --pushed` | The tree that each ref line on standard input names by its local id, the id of a commit, of a tree or of an annotated tag that leads to one of the two, each id once and a deleted ref's line aside | `.githooks/pre-push`, ahead of `pre-push-checks` |
| The build script of `crates/no-python` | The index of the checkout Cargo builds, read as `--staged` reads it | A build that selects the whole workspace, as `cargo check --workspace`, `cargo clippy --workspace` and `cargo test --workspace`; a build of named packages (`-p kestrike`) leaves the package out |
| `no-python --commit HEAD --since BASE` | The tree of the checkout's head, a pull request's test merge, and the tree of each other commit on the head's first-parent chain that `BASE` does not reach. `BASE` is the test merge's first parent on a pull request, the commit `main` held before a push, and `origin/main` on the schedule and on a manual start | The step `No Python` of the job `comment-policy` of `.github/workflows/agent-checks.yml` |

The hosted step runs on a pull request of this repository, on a push to `main`, on the workflow's
schedule and on a manual start, and reads the head each time. With `--since` it reads a range as
well: each commit on the head's first-parent chain that the base does not reach. Where the base
reaches the head, the range holds no commit, and the tool judges the head's own tree alone, with no
comparison. On a pull request
that is the test merge, read against the base branch's tip, and on a push to `main` it is each commit
the push adds to `main`'s first-parent chain, after the push. Each commit of the range is held to the
rule by its own tree and by the port list that tree holds, so a Python file that one commit of a push
adds and a later one deletes fails the step, and an earlier commit of a range of several commits is
judged with its own list, whatever the head's list holds. Each is also held to its first parent: a
row of the commit's list that the parent's list lacks is the fault
`the port list holds a row that the first parent's list lacks`, where each occurrence in the parent's
list matches one in the commit's, unless the parent's tree holds the row's line as a starting line at
the row's path, which admits one row for each such line that no row of the parent's list stands
for: of one path and line the commit's list holds at most as many rows as the parent's list, or as many as
the parent's tree holds such lines where that is more, and not the sum of the two. A line of the
parent's Rust source that names an interpreter as a program to start counts among such lines
where one of the two forms stands on it as well, each line once: the parent's own tree fails for
it whatever its list holds, and its row enters where the commit takes the cause of that fault
away, as by another value of a constant, and keeps the line. A line that only names a program to
start holds no form and counts as none, but for such a line of a shell text in a file whose name
ends in `.rs` that the reading by lines takes as well, which counts once. To tell, the
tool reads of the parent the
file at the row's path, by the reading it was built with, and no other file, and reads that
file's bytes a second time where the first read finds in it a line that names a program to
start: for a commit whose list gains no row it asks nothing more of the parent than its port list
and the shell files below, so a file of the parent that the comparison does not read keeps no such
commit from its verdict. So the list only
loses rows along the chain, except
that a row may enter for a line the first parent's tree already holds: a row for a line the parent
lacks at that path is a fault, so is a second row for a line the parent holds once, and so is the
row of a listed line that a commit rewrites together with its row, whose new bytes the parent neither
lists nor holds. The condition lets a change that widens the rule's reading list the lines which the
wider reading finds in the tree as it stood, and it stands unless a later change removes it. Each is
held to its first parent's shell files
as well: a shell file of the commit at a path where the parent's tree holds no shell file is the
fault `the commit adds a shell file`. A shell file is an entry whose path ends in `.sh`, or a regular
file whose first line opens with `#!` and a word that does not open with `[` and holds a piece that
ends in `sh`, the line behind `#!` cut at ASCII white space, `/`, `=` and quote marks. A commit whose first
parent holds no port list, as the commit that brought the rule, is held to no list but its own, and a
commit whose stored header names no parent is read by its tree alone. A first parent outside the judged range that holds
a directory at the port list's path counts as a parent with no port list for the comparison of rows.
A link or a submodule's entry there gives no verdict, and every judged tree still needs a regular
file of its own at that path. A first parent that the range does not hold is
read for that comparison alone: its port list, and at each path that is a shell file in the commit
whether the parent holds a shell file. Git is asked for the port list and for the files at those
paths alone, and a path that ends in `.sh` tells a shell file with no byte of it read. No Rust
source of such a parent is scanned, no line check runs on it and no file of it but the port list is
held whole, so a file of such a parent that the comparison does not read keeps no commit of the
range from its verdict. These sentences hold for a commit whose list gains no row. For a commit
whose list holds a row that its first parent's list lacks, the tool reads more of that parent, in
the range or outside it: the regular file that the listing of the parent's tree gives at the path
of each such row, where it gives one, as it reads a file of a tree it judges, and as the sentences
above on a row that enters state. For that read the tool
lists the parent's tree once more, and holds that listing to 16,777,216 bytes: a parent whose
listing takes more, or for whose listing the memory is refused, gives the range no verdict. The
cap is on that one listing: the listing of a tree that the tool judges, and the listing of a first
parent for its port list and its shell files, are held to 67,108,864 bytes each. A
commit that a merge brings in behind its second parent is outside the range. Two kinds of change get no run of the step: a
pull request from a fork, which the job's condition leaves out, and a push to `main` whose run GitHub
replaces while it waits behind a running one of the workflow's concurrency group; the run of the later
push reads its own head. `main` moves by one merge for each pull request, whose test merge the step
read ahead of it.

The package `no-python` holds the build script `check-index.rs` and a library with no item, whose
test target holds no case and makes a test build of the workspace build the package. The script
compiles the rule's two source files `rule.rs` and `tree.rs`, which name only the standard library,
and reads the port list from the index as every entry does. It runs Git in the checkout's top
directory without `GIT_DIR`, `GIT_WORK_TREE`, `GIT_INDEX_FILE`, `GIT_COMMON_DIR` and
`GIT_OBJECT_DIRECTORY`. Cargo runs the script in every build that holds the package and rebuilds
the package's empty library behind it and no other crate: the script names Cargo the path
`/dev/null/every-build`, which is missing on every Unix host, and Cargo runs a script again when a
path it names is missing. The path is absolute because Cargo leaves a path below
`$CARGO_HOME/git` or `$CARGO_HOME/registry` unchecked. The verdict is therefore the index's at each
build. A second checkout that builds into the same target directory gets the verdict of its own
index, and so does an index file whose modification time is older than the last build. The script
is not named `build.rs`: a target directory that holds a run of a script of that name, as the
script was before it ran in every build, compiles and runs this one anew.

Cost, measured on the campaign's aarch64 host: `cargo check --workspace` with nothing else to do
takes 0.80 s against 0.10 s with a watched index. Git sends each regular blob of the index whole
in every build, so the cost follows the blobs' bytes and not the count of files. The entry of
2026-12-11 in `docs/DECISIONS.md` holds the runs and what they leave unmeasured. Cargo builds a build script
unoptimized, so the rule searches each Rust source for the letters through the standard library's
byte search and cuts a source into its pieces only where the search finds them in a place a form
holds them.

The script stops the build with one line for each fault, and with `the index has no verdict` where
the directory is not the top of a Git work tree: a copy of the tree without its repository, or
below another repository's top, does not build the workspace. In a copy below another repository's
top the tools of [The top a tool reads](#the-top-a-tool-reads) end with exit 2 as well.

Each entry lists the index with `git --no-literal-pathspecs ls-files --stage -z --full-name -- :/`,
which reads the whole index from any directory of the work tree, under a relative `GIT_DIR` or
`GIT_WORK_TREE`, and expands a sparse index. A listing passes only in Git's order: paths ascend by
their bytes, a path at stage 0 has one record, and the stages of an unmerged path ascend. A record
at stage 0 whose path extends by `/` the path of a file, a link or a submodule at stage 0 gives no
verdict, so a commit's tree that holds a file and a directory of one name has none; an index holds
such a pair where one of the two paths is unmerged, and that pair passes. A record of a commit
whose name, relative to the deepest directory listed above it or to the tree's top, holds a `/`
gives no verdict either: Git lists a record for each directory ahead of that directory's entries,
so such a record stands for a tree entry whose own name holds a `/`. Behind a real directory of
that prefix such an entry lists as a path below it, so `record-places pinned` and
`workload-inputs --commit` ask Git's own lookup of `<commit>:<path>` for each path they take from a
commit's listing, and give no verdict where it fails or names another object. `no-python` asks no
such lookup: where a sentence on the no-Python rule or on its port list says that a tree holds a
file or a line at a path, the path is one that the tree's listing gives. A listing of more
than 67,108,864 bytes gives no verdict. A path
with an empty component, `.` or `..` gives no verdict, and so does a commit's listing whose ids
have another length than the id the entry named: Git then read the name as a ref or an
abbreviation. Git sends each regular blob in full. The reader keeps the whole blob for the port
list, for a file the rule selects by its path, a Rust source among them, and for a script. Of any other file it keeps the
first two bytes, or the first line where the file starts with `#!`, and drains the rest. It keeps
at most 134,217,728 bytes of one file: a larger file that the rule reads whole, and a larger first
line, give no verdict. The findings of one tree are charged against 134,217,728 bytes as well,
each with its path and its line, and a tree whose findings take more has no verdict. The fault
lines of one run, of every tree it reads, are charged against 134,217,728 bytes too, each with its
bytes as written and a fixed charge for its record, and in the tool's run with the words that name
its tree, and a run whose charges take more has no verdict.
The lists read from a port list are charged against 134,217,728 bytes for each tree that is judged:
the rows of its list, the view and the count that its verdict makes of them and, under `--since`,
the rows of its first parent's list and the count made of them. For a commit whose list holds a row
that its first parent's list lacks, that room pays for the lists of the row's comparison as well:
the rows that the parent's list lacks, their paths, the starting lines that the parent's tree holds
in the files at those paths, and the count of those lines. A tree whose lists take more, or
for which the memory is refused, has no verdict in one line.
The pieces that the rule cuts one Rust source into and the lists that its reader makes of them are
held to 134,217,728 bytes together once the source is cut. While the reader cuts it, the list of
the pieces and the list of the counts that place its char literals are each held to that limit
alone, so the two can stand reserved above it together until the cutting ends. The bytes counted
are the room the reader asks for them ahead of each growth, not the bytes they fill, so a source
whose pieces and lists would fit in less can pass the limit; a source whose requests pass it
together, and one for which the memory is refused, has no verdict in one line that names it.
The lists that the reader makes of a source's pieces are charged to the same room, among them one name for
each rename it follows, the words that may end the path of a `use` with a repetition and, for a source with
a start, or a `$(` of a `use`, that asks where a group ends, or with a declaration whose value is searched a
second time, two indexes for each piece. One index more for each piece is charged where a `>` stands
directly behind a start's `Command` ahead of a generic list and where a value is searched a second time,
with a second record of that search, and one count for each piece where a start stands behind brackets that
open with `&`, `*const`, `*mut`, `dyn`, `impl` or `fn` and hold no path to `Command`, ahead of a list that
both readings end at one `>`.
Each of the two readings of a Rust source, that of the class on a program's
name and that of the two forms, is given that room whole: the bound holds for each reading, and
neither is charged what the other took.
A fault shows its path and its line within 4,096 bytes each,
counted as the fault writes them, and a gained row of the range check shows its path and its line
the same way. The comparison with the first parent writes a line for a row of the commit's port
list only where the row is beyond those that the parent allows.
Three refusals that name a path of the tree show it within 4,096 bytes the same way, counted ahead
of the tool's escape of the whole line: of a record that repeats a path or breaks Git's order, of a
file or a first line larger than the bound on one file, and of a Rust source whose pieces and lists
pass their room.
The bound counts neither the sentence nor the count behind a cut, which gives the
bytes of the path or of the line that the fault leaves out.

Every entry starts Git with `-c core.useReplaceRefs=false` ahead of the subcommand and with
`GIT_NO_REPLACE_OBJECTS=1`, `GIT_NO_LAZY_FETCH=1`, an empty `GIT_GRAFT_FILE`, an empty `GIT_ALLOW_PROTOCOL`,
the four pathspec variables set to 0 and `LC_ALL=C`. Git then reads each object as the repository stores it,
also where the repository's configuration sets `core.useReplaceRefs=true`, and each commit with the parents
it stores, also where a local graft file names others; an object that a partial clone lacks is a failed read
with no verdict. The tools `tracker-references`, `record-places`, `activation-records` and, with `--commit`,
`workload-inputs` start their Git children under the same variables, and so with no graft file as well.
A Git older than 2.45.0 does not read `GIT_NO_LAZY_FETCH` and starts the fetch, which
the empty protocol list refuses. A Git child that exits with success and writes a line that opens
with `error:` or `fatal:` to standard error has no verdict: Git lists a sparse index whose folded
tree it cannot read without that directory and exits 0.

A child that gives no sign for 120 seconds is killed, and the tree has no verdict. A sign is the
end of a listing, one reply of the batch read and judged, or the child's exit after its last byte,
so the limit runs from one sign to the next and is no limit on the whole read. Every read that
ends in an error kills its child where the child's status says it still runs, and waits at most
five seconds for its exit; a child whose status cannot be read gets no signal, and the refusal
says what the stop found. The threads that read a child's streams are not joined, so a refusal
returns while another process holds a stream open, and such a thread stays until that process
closes the stream or the tool exits. On Linux the tool refuses a start with SIGCHLD ignored, under
which the kernel reaps a child and may give its process id to another process.

`--pushed` reads a ref line from its right: the remote id, the remote ref name and the local id
are its last three fields with one space between two, and every byte before them is the push
source, which may hold spaces. A remote ref name may hold white space outside ASCII, as U+00A0,
and holds no ASCII control byte and no space, which ends its field. The local id's tree is listed
by that id, and the listing's ids must have its length. The
hook's second reader, `pre-push-checks`, cuts a line at any white space and refuses a line that
this reader takes for its white space. A file that is in the work tree and not in the
index is outside every entry until `git add` stages it.

| Exit | Meaning | Output |
| --- | --- | --- |
| 0 | Every tree judged passes; a first parent that is read for the comparison alone is no such tree | One line on standard output for each tree judged: `no-python: TREE: the tree holds no Python`, where `TREE` is `the index` or the full id the entry judged by: a commit's under `--commit`, and under `--pushed` the local id of the ref line, whatever object it names |
| 1 | A tree holds a fault | One line on standard error for each fault, by path: `no-python: TREE: PATH: FAULT`. A control character of a path or a line is written as its escape |
| 2 | A tree has no verdict: Git does not start, fails, gives no sign for 120 seconds or reports an error line with a successful exit, a record of a listing or a reply of `git cat-file --batch` has another form than Git writes, a listing repeats a path at stage 0 or one stage of an unmerged path, breaks Git's order, or holds ids of another length than the id that the entry named, the tree's port list has another form than the rule reads, the rule would hold more than 134,217,728 bytes of one file, of the tree's findings, of the pieces and lists of one Rust source, of the lists read from port lists for one tree or of the run's fault lines, more than 67,108,864 bytes of a tree's listing or more than 16,777,216 bytes of the listing of a first parent's tree that a gained row has it read, or the file does not fit in memory, `COMMIT` or `BASE` names no single commit, a ref line does not end in a local id, a remote ref name and a remote id of the local id's length, or, on Linux, SIGCHLD is ignored. A commit of the range to which Git gives no parent is held to its stored header: where the header names a parent, as at the boundary of a shallow history, or is not whole, the range has no verdict in one line that names the commit. Where the base's history is cut and the range's oldest commit does not descend from each commit at the cut, the range has no verdict in one line that asks for the base's history. Where the history is cut on both sides, that line comes first, and the line that names a commit of the tip's side follows the fetch it asks for. Fetch the history below the commit or the base and run again. A shallow history that is cut below the range and its base keeps its verdict. Where Git's reply to the question of a shallow repository is not `true` or `false` on a line of its own, the range has no verdict either. A listing of the range that does not end at COMMIT, or in which the first parent of a commit is not the commit listed ahead of it, gives the range no verdict, and so do an empty listing where Git does not confirm that BASE reaches COMMIT and a reply to the descent question that is no count. So does a listing whose oldest commit names a first parent that BASE does not reach, by Git's count of the commits on that parent's first-parent chain that BASE does not reach. A range that holds a commit is listed twice, and the second listing, taken behind the read of BASE's side, is held to the first: where the two differ, as where a fetch deepens the history between them, the range has no verdict in one line that says to run again | One line on standard error |
| 2 | The command line is refused | The usage line and the refusal on standard error |
| 120 | A write to standard output or standard error fails | What reached the stream |

The tool replaces no script and has no row in [Rules held twice](#rules-held-twice). The cases
`no_python::entries` hold each entry to a new `.py` file, a file renamed to `.py`, a first line that
names an interpreter, a workflow line that starts one, a new starting line in
`scripts/rust-lane.sh`, a Rust source that starts one and a Rust source whose literal execs one, and hold the checkout's index and head to the rule through the tool. They
run the hosted step's command line, read from the workflow, on a range whose earlier commit adds a
Python file that a later one deletes, on a commit that adds a starting line together with its
row, on a commit that lists lines its first parent holds, lacks at the row's path or holds once
under two rows, on a commit that rewrites a listed line together with its row, on a commit that
lists a line which its first parent held under a constant that named the interpreter, on a range whose
rows enter against a first parent that holds a Rust source over the limit, and on a commit
that adds a shell file with no Python. They hold the listing that the range check asks of a
first parent for a row that enters to its cap, and the lines it counts of that parent to the
lines that the reading by lines takes or on which one of the two forms stands, each once. The
cases `no_python::readers` hold
the build script to the index of each build, the listings to Git's order, the ref lines to Git's
fields and the repository's id length, the reads to the bound on one file, and each Git child to
its limit and to no fetch. Two more of them hold the range check and the reader's limit through
the tool:
`a_file_of_a_first_parent_that_the_comparison_does_not_read_keeps_no_commit_from_its_verdict`
holds that a file of a first parent which the comparison does not read keeps no commit of the
range from its verdict, and
`a_dense_rust_source_whose_lists_pass_the_limit_has_no_verdict_in_one_line` holds the tool to no
verdict, in one line that names the source, for a Rust source whose lists pass the limit. The cases
`no_python::rule` hold the class on Rust sources to nine forms
that stood in the tools crate before the class, each as it was written, to the two forms of a name
looked up at run time, which it passes, to a stand-in planted on a scratch path and to words that
start nothing, and hold its reader to sources worked by hand. They hold the lookup of a constant to
a name of the source, whatever path names it, with the remedy of a rename, to a name that a `use`
renames, to a whole qualified path and to a name spelled above byte 127, and hold the reader's
lists, the fault lines of a run, a fault's path and a gained row's path to their bounds. They hold
the reading of a literal's text and of a source's code to tables of lines that each form takes
and that pass, to the rule's own two directories, to one finding of one class a line on the line
of the source that holds the form, and, over every text of up to four pieces of a literal, to
the forms' own words read with no
search ahead of them. A case of
`no_python::readers` holds the fault lines of a range to one room across its commits. The cases
`no_python::entries` hold a gained row's line to its bound and the range check to a first parent
whose Rust source passes a limit of the reader.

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

A Markdown document that the word tables read holds its text where a rendered page shows it. For a
`document` whose path ends in `.md`, the reader refuses a document that holds one of the forms
below, and every row of it fails with the number of a refused line and the form that line holds: a
document that holds `<!--` fails at the line of its first `<!--`, ahead of every other form, a
document that opens with a byte order mark fails next, at line 1, and every other document fails
at its first refused line. The reader removes nothing, so a row is held to the lines the file
holds. It follows a fenced block that opens behind at most three spaces and a code span that opens
and closes on one line, and it refuses:

- the comment opener `<!--` on any line, inside a fenced block or a code span as well as outside
  them;
- a byte order mark ahead of the document's first character, which a page drops ahead of the form
  that opens line 1;
- outside a code span and a fenced block, `<` directly ahead of any character but a blank or a tab:
  an HTML element, whose attributes and hidden content a page does not show, or an address in
  angle brackets. The closed anchor `<a id="..."></a>` that the runbook index
  (`docs/runbooks/failover/README.md`) admits at a line's start is such an element, so a
  runbook that a word table names holds none;
- outside them, `![`, an image, and `$`, since a page can draw the text between two dollar signs as
  math, a code span between them included;
- a link whose parentheses hold white space, a control character or the line's end ahead of the
  closing `)`, where a backslash escapes ASCII punctuation alone: a title, or a destination in
  angle brackets. A link is a `](` whose `]` closes a `[` that opens a link: an unescaped `[`
  outside a code span, in the same paragraph, with no link closed between the two. The reader ends
  a paragraph at a blank line, at a fenced block and, behind at most three spaces, at a heading
  line that opens with `#`, at a thematic break, at the line that opens a bullet item or an item
  of number 1 with content, at a line that opens with a quote mark where no line of the paragraph
  holds one among the marks that open it, and at a line of quote marks alone, each behind at most
  three spaces and ahead of at most one space of its own, with blanks and tabs alone behind
  them. It reads through every other line, and it ends no paragraph where a page reads on, so
  a link's destination stays veiled. A page can end the paragraph at a line the reader reads
  through: a table row, an item of another number, a line under a heading, a quote inside a
  quote, or the mark of a block behind more than three spaces or a tab. So the reader refuses a
  `](` whose `[` stands ahead of such a line, or in another cell of its table's row, since a
  page can show the parentheses of that `](` as text. It takes a line as text of its paragraph
  where the line stands outside a table, holds no quote mark or holds each of its quote marks
  at the place of the same mark of the line that opens that text, counted from the first, and
  opens its text with a character other than
  `>`, with no heading mark (one to six `#` ahead of a blank, a tab or the line's end), with no
  list mark ahead of white space or at the line's end, with no line of `=` or `-` among blanks
  and tabs and with no three or more `*` or `_` among them; a line that opens with a heading
  mark behind such marks also ends the text of
  its own `[`. A `#` ahead of another character, as in `#tag`, a `**`, and one or two `_` are
  text. Every other line opens a text of its own, and the reader holds the lines below
  it to that line's quote marks. Behind a line with a quote mark whose text, behind its list
  marks and the quote marks among them, is empty, opens with a heading mark or is such a line
  of `=`, `-`, `*` or `_`, the next line that holds text opens one, since a page ends an empty list item,
  an empty quote, a heading, a thematic break and a line under a heading with the line. The
  line below a thematic break that opens its line behind at most three spaces opens a text as
  the line below a heading does, so a quote behind a list mark there keeps its link. Inside a link's parentheses it also
  refuses a backtick, `<`, `$`, `![` and an unescaped `[`, which a page that shows the
  parentheses reads as the opener of a link behind them. It refuses a `](` whose `]` closes a
  `[` ahead of a closed link where a later `[` of the paragraph stands behind that link and no
  link closes behind that `[`, since a page can read the pair as a link around the closed one. It refuses a link whose parentheses
  nest more than 32 pairs of parentheses, the deepest at which `cmark-gfm` reads a link, since a
  page then reads the `](` as text and can close a `[` ahead of it as a link. A `](` that closes
  no link is text, which the rules of this list read as any other;
- a line that opens with `[`, behind indentation, quote marks and list marks, and holds no `]`
  behind it or holds `]:` there: a link reference definition, which a page does not show;
- outside a code span and a fenced block, a character reference by its form: an unescaped `&`
  ahead of 1 to 32 letters and digits, of `#` and 1 to 7 digits or of `#x` and 1 to 6
  hexadecimal digits, closed by `;`. A page shows the character in the place of a reference it
  knows; the rule goes by the form and refuses an unknown name as well;
- outside a code span and a fenced block, an unescaped `[` behind `://`, `www.`, `mailto:` or
  `xmpp:`, in either ASCII case, with no blank, tab, code span or closed link between, since a
  page can take the `[` into a bare address behind `://` or `www.` and show the parentheses as
  text. The reader holds `mailto:` and `xmpp:` to the same rule, where a page reads the link;
- in a table, from the line above a delimiter row to the next blank line or line of quote marks
  alone, a row with more cells than the narrowest delimiter-shaped line since the last such line
  or fenced block, and a code span
  or a link's parentheses over a `|` with no backslash directly ahead of it, since a page splits
  a row into cells ahead of its code spans and its links. A page drops the cells behind those of
  the table's delimiter row; a delimiter-shaped row of an open table can make the reader's limit
  stricter than the page's. A delimiter-shaped line holds, behind its leading blanks, tabs and
  quote marks, a hyphen among `|`, `:`, blanks, tabs, vertical tabs and form feeds alone, and
  the whole line holds one of `|`, `:`, a vertical tab and a form feed: a
  page reads hyphens beside a vertical tab or a form feed as a delimiter row of one column. A
  vertical tab or a form feed ahead of a row's first `|` counts as a cell, as a page counts it;
- a fenced block whose info string opens with `mermaid`, `geojson`, `topojson`, `stl` or `math`,
  which a page draws, and a fence whose info string holds `&` or a backslash, which a page decodes
  before it reads the block's language;
- each form under which a page can pair a code span or a fence otherwise than the reader: a run of
  backticks that no run of its length follows on its line; a run of backticks behind `://`, `www.`,
  `mailto:` or `xmpp:` with no white space between; a run of more than 80 backticks, or of more
  than 80 tildes that opens its line, since `cmark-gfm` opens no code span with a longer run of
  backticks and the reader follows no longer fence; a run of three or more backticks or tildes
  that opens its line behind a list or quote mark, a tab or more than three spaces; inside a fenced
  block, a closing run at another indent than the block's fence, and a line left of the fence of an
  indented block.

The reader reads no indented code block as code, and it refuses a link on each line that a page
can read as a line of one. For that it keeps the content column of list items, each of which a
page holds open as well. An item opens at a list mark with text behind it where a page opens one whatever
stands above: at a bullet or the number 1, at another number below a line that leaves no
paragraph open (a blank line, a heading, a thematic break, a fenced block's end) or on a line
that closes an item, and inside an item that the same line opens. An item closes at a line
whose text stands left of the item's content, at a line whose opening quote marks differ from
those of the line above, and at a tab ahead of a line's text. A line can be code where its text
stands behind a tab, or four or more columns behind the content of its innermost open item, its
quote marks and its own list marks. Such a line, with no tab ahead of its text, is text where it
continues a paragraph: the
line above holds a paragraph's text and the same opening quote marks, and the line holds no
list mark and no further quote mark. On every other such line, and on each line whose text
stands behind a tab, the reader refuses a link, and
below it a `](` whose `[` stands on it. The rule refuses more than a page shows as code: the
reader holds no item open behind a line that stands left of it, a lazy line of the item's own
paragraph included, and none for a list mark with no text, so a paragraph four or more columns
deep under such an item is refused with its link. A writer sets a literal example in a fenced
block that opens behind at most three spaces.

A rule can refuse a line that a page shows in full; its writer sets the text in a code span or a
fenced block. The rule for `$` is such a rule: it refuses every dollar sign outside code and reads
no math. The comment opener is refused inside code as well, so its writer takes it out.

For a `document` whose path ends in `.rs`, a row reads the file's code, by the tokens that the
lexer crate of the compiler gives: the text with each `\r\n` read as `\n`, one blank in place of
each character of each comment, line and block, doc comments included, of a leading byte order
mark and of a shebang line, and each line feed kept. A line that opens the file with `#!` ahead of
`[` is an inner attribute and code. The reader refuses the document with the line of a carriage
return that no line feed follows, since a line comment runs through it, and with the line that
opens a block comment, a string or a character literal that never closes. It also refuses the
document with the line of the `---` that opens a frontmatter block, which the compiler reads as
metadata ahead of the file's first token; an opener behind blanks on its line and a block that
never closes are refused the same way. It refuses the document with the line of a lifetime
whose name is no identifier, as one that opens with a digit, and of a lifetime directly ahead
of `#`: the compiler of edition 2024 refuses both, and a character literal of an emoji that
never closes reads as the first. It refuses the document with the line of a string directly behind
one or more `#`, a guarded string, which the same edition reserves. A document of another
kind is read as its file stands, with `\r\n` and `\r` read as `\n`.

A mark of a word row or an entries row stands at a place that holds: a place with a character
other than white space outside a link's destination of a Markdown document (the text between the
`](` of a link and its `)`, outside a code span and a fenced block), outside a fence's info string
(the text behind the run that opens a fenced block, to the line's end) and outside the content of
a string or character literal of a `.rs` document. A literal's content runs from behind its
opening quote through its closing quote; a raw string's runs from behind its `r` through its last
hash, so its hashes and both quotes are content, and a `b` or `c` ahead of the quote or the `r` is
code, as is a literal's suffix. A mark that runs from a link's text or bracket into its
destination holds, and so do a mark that opens at a fence's run, a mark that opens at a literal's
opening quote or at a raw string's `r`, and a mark that ends in code behind a literal; a mark
inside a destination, an info string or a literal's content alone holds no place. A mark of white
space alone holds at every place where it stands, inside those texts included. The keys `in`,
`count`, `order`, `starts` and `ends` and the cuts `after`, `before`, `after_last`, `line`, `row`,
`step`, `field` and `section` read the places that hold, the cut `cells` holds its row's first
cell to them, and a step, a field and a section end at
a line whose lead holds; a field's item can end sooner, at a separator line, as its cut states. `out` fails on a mark at any place. `equals` compares the region's
text, and it fails on a text region whose characters other than white space all stand inside a
destination, an info string or a literal's content. A row that reads a doc comment or the words of a literal opens its region with the cut
`{"written": true}` and reads the file as it stands, where every place holds. A hand case reads
the text `document` gives, and a Rust file as it stands through `written`; the rule of places is
the row check's. A hand case that counts a mark in a document's code counts through `flat`,
which gives the document with its runs of white space joined and counts the places that hold, so
a fragment inside a literal's content counts for none.

The cuts, each a JSON object:

- `{"step": "7"}`: from the line that opens with `### Step 7: ` to the next line that opens with
  `#`, or the end, its runs of white space as one blank; `{"step": "G1", "field": "Deviation"}`:
  in that step, the text behind `- **Deviation:** ` at a line's start to the next line that opens
  with `- **`, or the step's end, joined the same way. The item ends sooner at a separator line, one
  that is empty or holds blanks and tabs alone, where the next line with text is indented by neither
  a tab nor two blanks; a line indented by a tab or by two blanks behind a separator line stays in
  the item. With no separator line ahead of it, the item ends at a line indented by neither in two
  cases. One: the line opens a block of its own on a page: a heading, a thematic break, a quote, a
  fenced block, a list marker alone, or an item that opens with `- ` and its text; a step that
  holds any other list marker ahead of a blank at that margin fails the cut. Two: no paragraph of
  the item stands open for the line to continue, as behind a nested fenced block that closed, a
  nested heading, a nested thematic break or a nested marker alone. The cut reads the heading, the
  break and the marker alone behind the quote marks of a nested quote as well, and a nested
  quote's line that holds its marks alone closes the paragraph too. A
  heading there is one to six `#` ahead of a space, a tab or the line's end; any other run of `#` opens
  text. A line left of the item that
  follows text of the item, a nested item's or a nested quote's included, continues that
  paragraph and stays in the item. The cut reads each such lead where it holds, so a lead inside a
  literal of a `.rs` document changes nothing. `field_span` of the activation-record checker
  (`crates/kestrike-tools/src/tools/activation_records/runbook.rs`) still cuts a field at the next
  line that opens with `- **`; the checker's own reader calls it no more and takes a runbook in
  one strict form, which `bash scripts/tool.sh activation-records -h` states.
- `{"section": "## A heading"}`: from the line that is the heading, a line feed behind it, to the
  next line that opens with `## `, or the end, joined.
- `{"row": "Verification"}`: the one line that opens with `| Verification |`, which must read
  `| Verification | ... |`, gives the text between the name's cell and the closing ` |`; a second
  line that opens with `| Verification |` fails the cut; `{"line": "| Outcome |"}`: the whole line
  that opens with the text;
  `{"cells": "handoff-due", "cell": 4}`: a cell, from 0, of the five of the decision row whose first
  cell is the id in a code span, the row split at each `|` with no backslash directly ahead of it,
  where one `|` at the row's start and one at its end close no cell. Over a `.md` document a word
  row's cut gives the cell with one backslash removed from directly ahead of each `|`, as a page reads a
  table's cell ahead of its inline text: the cell `a \| b` is `a | b` for the keys, inside a code
  span as well. A backslash ahead of that one stays, so the cell `a \\| b` is `a \| b`. The cuts
  `row` and `line` and every other region give a row as the file spells it, and so does the cut
  of a hand case, which reads a text and no document's path. The cut reads a decision row
  whose first cell holds a place, so a line inside a literal's content of a `.rs` document is no
  decision row.
- `{"member": [...]}`: a path into a JSON document, each step a key, an index (negative from the
  end), `{"id": "GD-5"}` for the one element with that `id`, or `"*"` for every element. The cut
  fails on a region that holds a character of a link's destination, of a fence's info string or of
  a literal's content, since the values it gives carry no places; behind the cut `written` it reads
  a literal's words. Over a `.md` document a word row's cut also fails on a region that holds a backslash:
  a parse decodes an escape, and a page shows the escape as the document spells it. The rule
  goes by the backslash alone, so it also refuses an escape that decodes to the character a page
  shows.
- `{"after": m}`, `{"before": m}` and `{"after_last": m}`: the text behind the first place of `m`,
  ahead of it, or behind its last place; `{"flat": true}`: the region joined, a list of texts first
  joined by one blank.
- `{"written": true}`: first in the region of a word row over a `.rs` document, the file as it
  stands, its comments and the contents of its literals included, for the cuts behind it. The
  cut fails on an empty file, as each cut that leaves an empty text does.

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
mark, `nonempty` holds any value but `true`, or the cut `written` stands elsewhere than first in
the region of a word row over a `.rs` document. The walking cases refuse a `case` that stands in two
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

## The runbook commands case

The case `crates/kestrike-tools/tests/runbook_commands.rs` of the test executable `tools` holds each
command that a failover runbook names to its program. A code span, or a line of a fenced block, of a
runbook under `docs/runbooks/failover/` names a command where it starts with a program of this
repository and a command word; the word must be a text of a match arm on `Some(..)` in the program's
root source (`src/bin/NAME.rs`, `src/bin/NAME/main.rs`, or `src/main.rs` under the name its manifest
builds it by). A program whose root hands its command line to a function of its crate's library or
of another module of its binary is named in the case's list `ELSEWHERE` with each such function, and
its words are those its root lists and the texts of each function's match arms on a text, or the
texts its arms give where the list marks the function `Side::Value`. A change that adds a command
word to a program adds its arm to the root's match on the first argument, or to a function
`ELSEWHERE` names for it, and a change that names a command in a runbook runs
`cargo test -p kestrike-tools --test tools -- runbook_commands::`.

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
  `crates/kestrike-tools/src/hardware_lane/registry.rs` checks the profiles in the controller's process
  through `load_inventory` and `load_registry` of `crates/kestrike-tools/src/selector/`. That load
  declares the inventory, so the check refuses a catalog that holds a record the catalog's shape rule
  fails, as `select-tests` does; `hardware-lane run` and `judge` and the readiness judge run the same
  check. The controller
  reads its signal record at the judgment's entry and behind it; `--aws-seconds` bounds no step of the
  check, whose reads the selector's reader bounds. The receipt and the launch identity stay in the
  controller.
- The three process cases of `crates/kestrike-tools/tests/fis_controller/judged.rs` put a stand-in
  named `python3`, which logs its start and ends with status 1, ahead of the controller's `PATH` and
  hold by its log that no step of the episode called that stand-in through the given `PATH`. Two also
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
The lead of a ticket decides whether either mention of the script changes, with the reason in a
[decision entry](../DECISIONS.md), and its pin in the readiness record changes with it. The evidence text of
`verification/measurement/acceptance.json` also names
the measurement frame's deleted script, scripts/measurement-frame.py, and stays for the same pin. The
`evidence` text of the hardware packages' source in `verification/measurement/acceptance.json` also names
the recovery packages' deleted script, and it stays under the same pin. Line 111 of
`verification/measurement/acceptance.json`, the `evidence` text of its `comparisons` source that
names the measurement frame's script, names the deleted Python hit gate, scripts/hit-gate.py, as H's
judge, and the text stays under the same pin.

The last line of the `requalification` list of `verification/measurement/frame.json` names the census
self-test that the change making `classify-atomics` startable deleted; the frame's pins hold that text, so it
stays. Its checks are `bash scripts/tool.sh classify-atomics check` over the committed census and
`cargo test -p kestrike-tools --lib -- classify_atomics::`, whose cases plant defects in the checkout's sources.
The member `hit_gate.judge` of the same frame names the deleted scripts/hit-gate.py, and `JUDGE` of
`crates/kestrike-tools/src/measurement_frame/frame.rs` requires that text in the frame's check; both stay
under the frame's pins until a frame revision changes them together. The judge is the tool `hit-gate`.

## The tool peak-rss

```sh
bash scripts/tool.sh peak-rss run BINARY [ARGS...]
bash scripts/tool.sh peak-rss check RECORD NAME BOUND_MIB [WHAT]
bash scripts/tool.sh peak-rss own RECORD NAME BOUND_MIB TREE_BOUND_MIB
bash scripts/tool.sh peak-rss holds DIRECTORY
```

`run` starts BINARY with ARGS and the caller's environment less `PEAK_RSS_RECORD`, `PEAK_RSS_HOLD`,
`PEAK_RSS_OUTCOMES` and `PEAK_RSS_THREADS`,
in the hold of the directory a nonempty `PEAK_RSS_HOLD` names, waits for it, and appends
`<basename>\t<exit N | signal N>\t<peak KiB>` to the file `PEAK_RSS_RECORD` names. That peak is the
`ru_maxrss` of the runner's `wait4`: the largest resident set among BINARY and the descendants it waited
for, so a compiler that a test case starts and waits for reads there. `run` also makes a directory of
mode 0700 under a fresh name in the temporary directory, `TMPDIR` where it is set and not empty and
`/tmp` otherwise, resolved to its canonical path, so that the path names one directory in the runner and in
BINARY whatever BINARY's working directory, and an empty file `own` of mode 0600 in it. It sets both
modes through the made entries, so the caller's umask narrows neither. It gives BINARY the file's path
in `PEAK_RSS_OWN` and the runner's process ID in `PEAK_RSS_RUNNER`, in place of the values an outer
runner gave. A BINARY that
writes its own peak there, as 1 to 19 decimal digits of KiB and a line feed, gets a row of four fields,
`<basename>\t<exit N>\t<peak KiB>\t<own peak KiB>`. The test executables of the `kestrike`
crate write it from an exit handler, as the `ru_maxrss` of `getrusage(RUSAGE_SELF)`, which counts no
child, where the runner is their parent (`crates/kestrike/src/own_peak.rs`); a child that inherits the
two variables has another parent and writes nothing. The figure is the process's own statement of its
high-water mark when the handler runs: memory it takes behind the handler shows in the first figure
alone, and the runner holds no second reading of the process without its children. A BINARY that
writes nothing there, as one that ends ahead of its exit handlers or that carries no writer does, leaves
the file empty and gets a row
of three fields, and a BINARY that a signal ends gets a row of three fields whatever the file holds.
`run` reads the file through the descriptor it made it with and removes the file and the directory;
content of another form, or a figure above the wait's, gives a row of three fields behind one line on
standard error, and so does a temporary directory that takes no file, where BINARY starts with neither
variable. It ends as BINARY
ended, with its exit code or by its signal, so a BINARY that exits 127 makes the tool exit 127, which is
BINARY's exit and no failure of the launcher, with three exceptions: where the signal BINARY died of
stays blocked in the tool, it returns 128 plus the signal's number; where BINARY's basename is no UTF-8
and the record opened and closed, it writes no row and exits 1 with `binary basename is not UTF-8`; and a
refusal before the start (a tab or a line feed in the basename, SIGCHLD ignored, a hold the kernel
refuses, a start that fails) or a failed wait exits 1 with no row. A record it cannot write leaves
BINARY's end as the tool's: `run` opens the record behind BINARY's end, creates it where the name is
free, and writes to a regular file or to the null device alone, so a symbolic link at the record's last
name and an entry of another type are records it cannot write. `check` prints the verdict on RECORD's largest peak under NAME, a regular
expression of the subset `crates/kestrike-tools/src/peak_rss/pattern.rs` compiles, and exits 0 within
BOUND_MIB, 1 above it or on a record it refuses, 2 for a NAME outside that subset and 120 where it cannot
write the verdict line. `check` reads rows of three fields alone and refuses a record that holds a row of
four, so it judges the records of the build steps, whose Cargo leaves no own peak. `own` reads rows of
either form, refuses a row whose own peak is above its third field or stands beside another end than
`exit N` with N from 0 to 255, and
judges the rows NAME matches:
it exits 1 where one of them holds no own peak, and names that row; otherwise it holds the greatest own
peak to BOUND_MIB and the greatest third field, the tree's largest process, to TREE_BOUND_MIB, prints
both figures with their bounds on one line, and exits 0 where both stand within and 1 where either is
above. `check` and `own` each refuse a record that holds a row of three fields whose end is neither that
`exit N` nor `signal N` with N from 1 to 64. Where the two figures stand in two rows of one name and end,
the line names the tree as another
run's. Its other exits are those of `check`. Both commands open RECORD without waiting and without
following a link at its last name, read a regular file alone, and refuse one that holds more than the
receipt verifier's `READ_LIMIT` bytes, each with exit 1. `holds` exits 0 where a process in the hold of DIRECTORY is refused a new file
there, and 1 otherwise. Every other word list prints the usage line on standard error and exits 2. The
docs of `entry`, of `crates/kestrike-tools/src/peak_rss/run.rs` and of
`crates/kestrike-tools/src/peak_rss/hold.rs` state the rules in full.

Where a nonempty `PEAK_RSS_OUTCOMES` names a directory, `run` leaves there the outcome record of a
BINARY that runs libtest's harness, which the selector's `run --outcomes` reads
([The test selector](#the-test-selector)). `run` takes a BINARY for such a one where its basename is
`<target>-<hash>`, the hash one or more lowercase hexadecimal digits, as Cargo names a test executable,
and where no `[[test]]` table of the manifest `CARGO_MANIFEST_PATH` names, which Cargo sets for a test
executable it starts, gives that target `harness = false`; a hyphen and an underscore in the target's
name read alike. To such a BINARY `run` gives the words `--logfile` and the path `log` in the directory
it made for `own`, ahead of ARGS, so a `--` among ARGS leaves the two words an option: libtest writes
one line for each case that ended there, `ok NAME`,
`failed NAME`, `failed: MESSAGE NAME`, `ignored NAME` or `ignored: REASON NAME`, through a descriptor
of its own, so the bytes a case or a process it starts writes to BINARY's standard streams stand in
no line of it, and libtest prints `` warning: `--logfile` is deprecated `` on standard error with no
line feed behind it. When BINARY has ended, by an exit or a signal, `run` copies that file to
`<basename>.<the runner's process ID>.outcomes` in the directory, a name it creates exclusively, and
removes `log` with the directory. Every other BINARY starts with ARGS alone and leaves no record: a
documentation test's executable, which rustdoc names `rust_out`, and a target with a harness of its
own, to which the option would be a filter or an unknown flag. A BINARY that wrote no `log`, a
record's name that is taken and a copy that fails, behind which `run` removes the record it created,
each leave no record, and `run` then says
`peak-rss: no outcome record of <basename> in PEAK_RSS_OUTCOMES=<directory>: <cause>` on standard
error. A temporary directory that takes no file and a basename outside UTF-8 leave no record without
that line. Each of the five leaves the tool's end as stated above. A manifest that cannot be read or parsed ends
`run` with exit 1 ahead of the start. Where `PEAK_RSS_THREADS` holds `<target>=<count>` and such a BINARY
is that target's, `run` gives it the words `--test-threads` and the count behind the log's, and libtest
refuses a count that is no positive number. Every other BINARY keeps the thread count of its environment
and ARGS. The cases stand in
`crates/kestrike-tools/tests/peak_rss/outcomes.rs` and in
`crates/kestrike-tools/src/peak_rss/peak_rss_tests.rs`.

The tool reads no file under the top the binary is given: every path it opens comes from its arguments
or its environment, and each command ends alike under a top that does not exist
(`peak_rss::tool::each_command_ends_alike_under_a_top_that_does_not_exist`). The `workspace` lane starts
it through the launcher in five lines: the step `tool`, the build steps' `built`, the probe in
`suite_hold`, and the checks in `peak_bound`, which runs `own` under `LIBRARY_PEAK_MIB` and
`LIBRARY_TREE_PEAK_MIB`, and in `compiler_bound`, which runs `check`. The sixth place, Cargo's runner for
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
can name a file in the held directory.

## The test selector

`bash scripts/tool.sh select-tests` judges the test selection against the declared inventory: the
committed `scripts/test-inventory.json` with its ignores from `scripts/test-registry.json` and its
controls from `verification/obligations.json`.

- `listing` and `run` take the options `--cfg`, `--module`, `--crate`, `--target`, `--arch`, `--list`,
  `--ignored`, `--output`, `--exit` and `--today`, and `run` under `--cfg ordinary` takes
  `--outcomes`. Each writes one JSON report, its keys sorted, on
  standard output; `select-tests: <reason>` for a refusal and `select-tests: policy gap: <gap>` for each
  policy gap on standard error; and exits with the report's code: 0 credited, 1 an inventory mismatch, 2
  a tool failure, 3 a zero selection, 4 an execution mismatch. A policy gap leaves the code as it is. An
  argument fault writes the usage and exits 2 with no report.
- `run --cfg ordinary --outcomes DIR` takes the outcomes of each libtest program from the program's
  record in DIR, a file `<program>.<digits>.outcomes` that
  [the tool peak-rss](#the-tool-peak-rss) leaves: `<program>` is the file name of the executable in the
  program's `Running` line of the run's text. A case's own bytes on the program's streams can break a
  `test NAME ... ok` line of the text and no line of the record. The judge holds the record's `ok` and
  `ignored` names to the listing as it holds the text's, and refuses a `failed` line of a record
  whatever the text shows. The summary line's counts stay a second reading: where they differ from the
  record's, the refusal adds `; its record lacks [...]` with the listed cases that have no outcome
  there. Each target judged on a record gains the count `unread_lines` in the report, the outcomes of
  its record that the text's lines did not give. Two programs of one target, a `failed` line of a
  target that has no summary, a `Running` line's program with no record or with
  several, a record whose program no `Running` line starts with libtest's harness, an `.outcomes` name
  of another form, and a record with a name on two lines, with a last line that lacks its line feed or
  with a line of another form are each an execution mismatch that names the file, the program or the
  failed cases. A record with no `failed` line whose target has no summary changes nothing: the judge
  refuses a listed target without a summary and reads no other. The judge reads two kinds of target
  from the text's lines as before, since neither has a libtest log tied to a `Running` line: a `doc:`
  target, whose cases rustdoc runs through executables it names itself under a `Doc-tests` line, and a
  target whose `[[test]]` table in `crates/<crate>/Cargo.toml` holds `harness = false`. A case of such
  a target that writes to its descriptors can still break its line. The headers, the summary lines and
  the markers of a canceled or timed-out run still come from the text, so bytes that a case writes to
  the program's streams refuse a run whose records are whole where they are no UTF-8, or stand on a
  line that reads as such a marker or as a summary line of another form. A call without `--outcomes`
  judges every target on the text.
- `check` holds the inventory, the registry and the catalog to each other and to the crates' sources,
  and the qualified rows to their sample lines. It writes `select-tests: <problem>` on standard error
  for each problem and exits 2, and exits 0 where every rule holds. Behind the problems it writes
  `select-tests: policy gap: <cfg> <target>: <gap>` for each `flaky-quarantine` row of the registry
  that has a gap on the local day: the row's `cfg` and `target`, then the sentence of the row's first
  gap, which `listing` and `run` print with no key ahead of it for the rows their listing selects. An
  `ordinary` row and its `miri` twin are judged apart: each prints a line where it has a gap of its
  own, so a gap that both hold is printed twice, once under each `cfg`. A gap leaves the exit as it is: 0 with gap
  lines alone, 2 with a problem, and 120 where the write of either kind of line fails. Where the local
  day cannot be read and the registry holds such a row, the one gap line is
  `select-tests: policy gap: the local day is unknown`. A fault of a row's gap is a problem,
  `select-tests: unexpected <words>`. Where every rule holds and no row has a gap, as with a registry
  that holds no `flaky-quarantine` row, it writes nothing. A gap line of `check`, `listing` or `run` is
  reported and blocks no pull request, as
  [the lane evidence rules](ci.md#lane-evidence-and-flaky-tests) state; a problem line is repaired.
  The pre-push hook's first
  row and the workflow's step run it. It runs no case of the selector library: after a change under
  `crates/kestrike-tools/src/selector/` or to the inventory, also run
  `cargo test -p kestrike-tools --lib -- selector::`.
- `sections --output FILE [--lib] [--test NAME] [--positive ID] [--skipped TEXT] [--filter PREFIX]`, with
  `--test` and `--filter` given once for each name, judges a libtest run by the sections of the executables
  that Cargo selection builds: the library's, by its line `Running unittests src/lib.rs (...)`, and each
  NAME's, by the target its `Running` line names. It refuses a run that holds a NUL byte. It exits 0 where
  each executable has a section, each section holds exactly one complete passing result line with a count
  above zero and its line feed, ID has a passing line, TEXT occurs nowhere in the run and each PREFIX
  starts a passed test. It then prints one line `result NAME LINE` a section, one line `library PATH` for
  each section of the library and one line `filter PREFIX COUNT` a filter; every other run is exit 2 with
  one line `select-tests: <words>`. The ThreadSanitizer step of `scripts/rust-lane.sh` judges its run with
  it and gives it the step's own selection, `TSAN_EXECUTABLES`.
- `samples` prints each qualified test row's sample lines by row id; with `--lane LANE` it prints that
  lane's sample run, of its selection or of each test `--ran` names. A writer who adds or changes a
  qualified row edits its lines in `crates/kestrike-tools/src/selector/samples.json`.
- `inventory [--catalog FILE]`, `registry [--today DAY]`, `summaries [--output FILE]` (standard input
  where no `--output` is given), `harness --module LANE` and `judged` (the options of `run`) print what
  the selector's loaders read, one JSON object and a line feed, and exit 0. A refusal of a loader is exit
  2 with one line `select-tests: <words>`; `judged` exits 0 for every report it prints.
- Each command that declares the inventory holds each record of the catalog to the shape rule that
  `bash scripts/tool.sh verify-receipts admit` holds it to, `check_shape` of
  `crates/kestrike-tools/src/verify_receipts/shapes.rs`, before it takes a required target's tests from
  the catalog's records. The check runs where a required target of a crate or of the `asan` entry
  names a catalog job; an inventory whose targets name none declares without a read of the catalog's
  records. `select-tests check` runs the rule on the loaded catalog whatever its targets name, ahead
  of its own rules, which read the catalog's records themselves. It refuses the catalog at the first record the rule fails, as a tool failure
  with the reason `malformed catalog record <index>`, ` with id <id>` for a map that holds one, `: ` and
  the rule's sentence; `<index>` counts the records from 0. A `records` map or text holds no record:
  each of its keys or code points is an item the rule fails, so the command refuses a map with a key
  and a text with a code point at record 0. The receipt verifier declares the inventory from the
  records the rule admits, and from none for a `records` map or text, so `verify-receipts admit`
  reports each record, key and code point the rule fails.

Every command that loads the inventory, the registry and the catalog reads them by a walk from the top
level, which refuses a symbolic link at each directory of a document's name and at the file. The refusal
carries the code 2 and the reason `unreadable input <path>: <link> is a symbolic link`: a command exits 2
with it, and `judged` writes it into its report and exits 0. The top level's own path is resolved with
its links followed. On Linux the walk reads the type of a document's entry through an `O_PATH` descriptor
and opens a regular file alone for reading. `inventory --catalog FILE` reads FILE in the place of `verification/obligations.json`
and walks the directories of FILE's path alone: from the top level where FILE's written leading
components are the top level's, and otherwise from the root directory for an absolute FILE or the working
directory for a relative one. A FILE with a `..` component behind that start is refused. A FILE that ends
in `/` or in `/.` names a directory, as in path resolution, so a regular file spelled that way is refused
with the system's `Not a directory`.

Every command exits 120 where a write to a standard stream fails or ends short.

The declared inventory gives each test a `workspace` record cites to one target. A test that a
`required` list of another crate's entry names belongs to that crate and target: the declaration keeps
it out of the list of the kernel library, the one holder of the `workspace` job, the listing judge
requires it in its own target's listing, and it runs on an architecture by its own target's `unbuilt`
modules. Every other cited test is the kernel crate's, in the library's list unless another required
target of that crate lists it or the registry ignores it. The rule serves the `workspace` job alone: a
target that holds another job takes each test its records cite. The declaration refuses, as an inventory
mismatch, a cited test that a target of another crate lists beside a second required target of any
crate, and a test that two required targets outside the kernel crate both list, cited or not, so
`check`, each judgment and `verify-receipts admit` refuse such an inventory. `check` routes a cited test
of another crate to no target of the kernel crate, whatever its name starts with. `verify-receipts admit`
resolves the test in the target that lists it, as
[the lane evidence rules](ci.md#lane-evidence-and-flaky-tests) state.

## The lane's reads

```sh
bash scripts/tool.sh json-field [--lines] FILE KEY [KEY ...]
bash scripts/tool.sh lane-read WORD [OPERAND ...]
bash scripts/tool.sh fuzz-credit control LOG CODE
bash scripts/tool.sh fuzz-credit target RECORD LOG TARGET SEEDS RUNS
bash scripts/tool.sh lane-summary barriers REPORT SUMMARY CODE
bash scripts/tool.sh lane-summary tag-compare REPORT SUMMARY CODE
bash scripts/tool.sh lane-summary report LANE EVIDENCE MODULE
bash scripts/tool.sh lane-quarantine EVIDENCE SUMMARY
bash scripts/tool.sh hardware-gate admission JOBS
bash scripts/tool.sh hardware-gate revision (hardware | fis)
bash scripts/tool.sh reach-measure campaign-executable
bash scripts/tool.sh reach-measure batches SCRATCH PROFILES RECOVERY RESTARTS LONG EXTENT COMMIT FLAGS LAST WIDTH BUILD
bash scripts/tool.sh reach-measure hold [--group] STOP STATUS COMMAND [ARGUMENT ...]
bash scripts/tool.sh genmc-record PREFIX RECIPE COMMIT TOOLCHAIN NAME LLVM_CONFIG CLANG CXX
bash scripts/tool.sh lane-probe [pair] STATUS PREFIX LINE COMMAND [ARGUMENT ...]
```

The lane script reads its declarations, a judge's report and a build's messages through the first two tools,
where it started an inline Python program for each read; the two tools behind them judge a fuzz run and
write a scan's summary, and [Fuzz credit and the scan summaries](#fuzz-credit-and-the-scan-summaries)
states them. `json-field` prints the member of the JSON file
`FILE` that the keys name in order, as Python's `print` writes it: a string as it stands, `None`, `True` and
`False`, a number as Python's `str` gives it, and a list or an object as Python's `repr`. With `--lines`
it prints the member's items, each a string, one a line; a string member gives its characters, an object
its keys, and an empty list one empty line. `lane-read` serves one word for each shaped read, which the
row of `crates/kestrike-tools/src/tools/lane_read/command.rs` under [Rules held twice](#rules-held-twice)
lists with what the lane reads of it. The words `loom-modules`, `qualified`, `isa`, `loom-crate`,
`miri-controls` and `fuzz-seconds` read `scripts/test-inventory.json` from the working directory, and
the words that take a `FILE` read that file. The word `other-features WHOLE PART` reads two listings that
`cargo tree --prefix none --format '{p} [{f}]'` printed over the same edges and prints, on one line and
joined by `; `, each package line of `PART` that `WHOLE` lacks, once and in `PART`'s order: an empty line
where `WHOLE` holds them all. A package line holds a name, `v` and a version, each note in parentheses
and the features in brackets, and is read without the mark ` (*)` of a repeated package; every other line
of a listing counts for nothing.
The word `artifact-rows ARTIFACT ROWS SHA256` reads `ROWS`, the `native-archive-rows.txt` the lane
measured of the reference's install, and then the artifact reference `ARTIFACT`. `SHA256` is the
digest the lane took of the `Archive: ` rows its measurement printed: the word first refuses a
`SHA256` of another form than 64 lowercase hexadecimal digits and a `ROWS` whose SHA-256 differs
from it. Where the reference holds
`archives_sha256`, 64 lowercase hexadecimal digits, and that value is the SHA-256 of the bytes of
`ROWS`, it prints `- artifact reference archives_sha256 <digest>: the SHA-256 of its install's archive rows`.
Where the reference holds no `archives_sha256`, it prints
`- artifact reference holds no archives_sha256: unprotected, an archive of its install outside native-archives.txt can change under it`.
It refuses a reference that is no regular file of at most 2^30 bytes or no JSON object, an
`archives_sha256` of another form, a value that differs from the digest of `ROWS`, and a `ROWS`
that is no regular file of at most 2^30 bytes, that is
empty, that ends in a line without its line feed, that holds a line other than `Archive: `, an
optional backslash, 64 lowercase hexadecimal digits, two spaces and a nonempty name with no
carriage return, or that names one
archive in two rows. A refusal is one line on standard output and exit 1. `reference_rows` of
`crates/kestrike-tools/src/qualified_envelope/writer.rs` holds the comparison.
The word `provisioned-apart EVIDENCE INPUTS ARTIFACT KERNEL INITRD QEMU` reads no file's bytes. It
reads the device and inode of the directory `EVIDENCE` and walks the lookup of each of the five
paths behind it, in that order: a relative path from the root through the working directory, each
name in the directory reached so far, and a symbolic link's target in the link's place, at most 40
links. It prints nothing where no name on a walk is read in a directory with that device and
inode; a walk ends at a name that has no entry, and an empty path has no walk. For the first path
that reads a name there it prints
`<what> <path> resolves through the evidence directory <EVIDENCE>, where the lane writes and removes files; provision it outside that directory`
and exits 1, with `the guest inputs file`, `the artifact reference`, `the guest kernel`,
`the guest initrd` or `the guest emulator` as `<what>`. A bind mount of the directory has its
device and inode, so a path through one is refused; a hard link gives a file a second name, which
the word reads as another entry and the lane unlinks ahead of its own write there, and a bind mount of a directory below `EVIDENCE` has that
directory's device and inode and passes. It exits 3 where it cannot read the status of `EVIDENCE`,
of the working directory or of a directory on a walk, where a name on a walk cannot be read for
another cause than a missing entry, or where a walk holds more than 40 links. The QEMU lane starts
it once, ahead of its unlink of the twenty-four files of an earlier attempt and of its removal of
that attempt's directory `guest`, on the inputs file
`KESTRIKE_GUEST_INPUTS` names and the four paths that file names.
The word `measured-rows ROWS SHA256` reads `ROWS`, the `native-archive-rows.txt` the ASan lane
measured of its install, under the refusals the word `artifact-rows` holds for `ROWS` and `SHA256`,
and prints `- measured archives_sha256 <digest>: the SHA-256 of the install's archive rows` for the
SHA-256 of the file. A refusal is one line on standard output and exit 1. `measured_rows` of
`crates/kestrike-tools/src/qualified_envelope/writer.rs` holds the line, which the receipt verifier
compares with an ASan envelope's `native.archives_sha256`.
The word `exact-names TOP` walks the directory `TOP` and prints nothing where Cargo's dependency
record can state each name below it. It leaves out `target` and `.git` of `TOP` itself and follows no
symbolic link. For the first name that `inexact` of `crates/kestrike-tools/src/kani/surface.rs`
flags, the rule the Kani judge holds the tracked names to, it prints one line that gives the name with
its escapes and exits 1; it exits 3 where a directory cannot be listed. The Kani lane starts it ahead
of its listing.
The word `unheld FILE` reads `FILE`, the workspace lane's `unheld.txt`, and the declaration `MOUNT_CASE` of
`scripts/rust-lane.sh` in the working directory, and prints nothing where the declaration lists fifty-two
tests, each once, and `FILE` holds the lines `test <case> ... ok` and `body ran <case>` once each for
every listed case and no further line of a case, in any outcome, or line that starts with `body ran `.
It holds a listed name to the form of a test's path, two or more words of ASCII
letters, digits and `_` joined by `::`. The word shares the parse of the declaration, the reading of a case's
line and the count of a passing line with the
credit of a workspace receipt (`crates/kestrike-tools/src/verify_receipts/unheld.rs`). The parse takes a
list's name, and the credit reads `LAB_CASES` through it as well, for the lab step's `lab-test.txt`, where it
also requires as the last line the lane's word that each of its lab commands returned 0.
The word `unheld-kept FILE SHA256` takes a descriptor of `FILE` with `O_PATH` and `O_NOFOLLOW`, reads the
entry's type at that descriptor, and prints nothing where the entry is a regular file of at most 2^30 bytes
whose SHA-256 is `SHA256`, 64 lowercase hexadecimal digits. It refuses a link at the last component, a
FIFO, a socket and a device by that type, ahead of any read open, so it starts the open of a regular file
alone. It opens `/proc/thread-self/fd`, the descriptors of the calling thread, as a directory, requires `fstatfs` to report `PROC_SUPER_MAGIC` for that
open directory, and reads the device and inode numbers of the descriptor's entry there through an
`O_PATH` open, by `openat` from the directory it holds. It requires those numbers to equal the held
entry's, opens the entry for reading with `O_NONBLOCK` and `O_NOCTTY`, and requires the same numbers of
the file it reopened (`reopened_within` of `crates/kestrike-tools/src/verify_receipts/register.rs`), so
the bytes are those of the inode whose type it read, and
reads them
with `bounded_read` of `crates/kestrike-tools/src/verify_receipts/shared.rs`, the reader of the receipt's
credit. The word runs on Linux, and on every other system it refuses each call. The workspace lane starts
it as its last step on `unheld.txt` of the evidence, with the digest it
took of the log ahead of `lane-read unheld`: the lane keeps that digest from a `sha256sum` record of one
line alone, 64 lowercase hexadecimal digits, two spaces, `-` and one line feed, and ends where the record
has another form. The lane reads the record through `tr`, which writes `?` for a NUL, with a sentinel
character behind it, since a command substitution drops each NUL and every trailing line feed: a record
with a second line feed, with none or with a NUL ends the lane.
The word `killed NAME FILE` reads `FILE`, the end file of a command the lane ran through
`lane-supervise --end FILE` ([The tool lane-supervise](#the-tool-lane-supervise)) and whose wait
returned 137, and prints one line that opens with `NAME ended with 137` and says what the file states
of the command's end. It exits 0 behind every reading. It takes a descriptor of `FILE` with
`O_PATH` and `O_NOFOLLOW`, reads the entry's type at that descriptor, and starts the read open of a
regular file alone, through the descriptor's entry of `/proc/thread-self/fd` under the checks of the word
`unheld-kept` (`entry` of `crates/kestrike-tools/src/tools/lane_read/unheld.rs` serves both words), so a
device, a FIFO or a socket at the name gets no read open. It takes at
most 12 bytes of a regular file, one more than the longest line. `signal 9` reads as the
command's end and `exit 137` as the command's own exit. An empty file reads as the supervisor's end with
a command that may still run, and a name at which no entry stands (`ENOENT`) as the supervisor's end
ahead of its command's start. Another line of `exit` or `signal` with a number of 0 to 255, in decimal
digits with no sign and no leading zero, reads as the end of a command whose supervisor SIGKILL ended
behind that statement. Every other reading is unknown: a failed open, status call or read prints
`its end file was not read ([Errno N] <the system's text>)`, a link at the last component among them,
an entry that is no regular file prints the same with `it is no regular file`, a descriptor directory
that does not serve the reopen prints the same with the refusal of `unheld-kept`, and other bytes print
`its end file states no end`. The word runs on Linux, and on every other system each reading is
`its end file was not read (the word killed needs Linux)`. The word and the tool that writes the
file share `Line` of `crates/kestrike-tools/src/tools/lane_supervise/end.rs`, whose `read` accepts the
bytes its `text` gives and no others.
The word `evidence lane PATH [NAME ...]`, or `evidence run|join PATH SHARD [NAME ...]`, judges the
directory a lane's `EVIDENCE` names, ahead of
the lane's first write, removal or open under it, and changes no entry. `PATH` is absolute. The word
judges the physical path: the nearest entry of `PATH` that exists, with its links resolved, and the steps
behind it as named. For every kind it refuses a physical path whose nearest entry cannot be entered, one
that holds a step named `.git`, one at or under a directory that holds `HEAD` beside `objects` or
`commondir`, and one at or under the directory that `git rev-parse --path-format=absolute --git-dir` or
`--git-common-dir` names at a directory above it that holds `.git`. Git passes over a damaged `.git`
directory, and over a `.git` that is a link to nothing, and names a repository further up, so the word
also refuses where the entry `.git` there is neither the directory that `--git-dir` names nor a regular
file whose `gitdir: ` line names that directory. `lane` is the kind of every lane but `quint`. For every kind the word also refuses a repository above `PATH` that holds a commit and no
index, and one that tracks an entry the lane changes: any entry under `PATH`, or for a join one of its
nine. `run`, for a Quint run or the shard `SHARD`, and `join` make the Quint lane's further checks,
which [the Quint guide](../../quint/README.md) states: a run's name with a line feed and a run's `PATH` that
is a link, a `..` step, the working directory, a work tree at or below `PATH`, a run's `shards` entry, and a run's
record name that is a directory. A join whose `shards` holds a directory ends where `PATH` holds
`results.json`, `quint.exit`, `quint.argv` or `quint`, which a run alone writes. `lane` refuses a `PATH` that holds a `..` step, and `join` a `shards`
entry that is a symbolic link or a directory that holds no directory. Each `NAME` is an entry directly
under `PATH` that the lane appends to or removes as a tree: the word refuses a `NAME` that is a symbolic
link, one that is neither a directory nor a regular file with one link, and one that is a directory
where it or a directory under it holds `HEAD` beside `objects` or `commondir`, or holds an entry named
`.git`; a Quint run's tree `quint` is judged without a name, and a run that ends at `shards` has its
names judged first. The lane script names `summary.md`
where the step summary is the evidence directory's own, `tlc` for the `tlc` lane, `tsan-run` and
`tsan-control` for `tsan`, `guest` for `qemu`, and `seeds`, `artifacts` and `campaign-control` with the
three targets' `-seeds` and `-artifacts` directories for the fuzz lanes. The summary is the evidence
directory's own where its directory is `PATH`, by spelling or as one directory, and its name is its last
component. Each Git child starts with the caller's repository and pathspec-mode
variables removed, `GIT_NO_REPLACE_OBJECTS=1`, `GIT_NO_LAZY_FETCH=1` and an empty `GIT_ALLOW_PROTOCOL`,
without the caller's `GIT_TRACE` variables and with the three Trace2 targets at 0,
and has 60 seconds from ahead of its start to end and close both streams; a child that passes them is
a failed read and a refusal, and so is one that gives no answer ten seconds later, which the word
names a cleanup timeout and leaves behind. A lane whose `EVIDENCE` stands below a work tree needs Git
2.31 for these reads, and Git 2.43 where the repository holds no commit and no index. The word is built
on Linux and refuses each call on every other system. The lane script starts the word once: `evidence lane` at its start for every lane but `quint`,
`toolchains` and `herdtools`, and `evidence run` or `evidence join` in the function `quint`. A start
that ends with no sentence, a launcher that cannot build the tools among them, ends the lane with that
status and leaves `EVIDENCE` as it stands.

| Exit | Cause | Output |
| --- | --- | --- |
| 0 | The read gave its answer | The answer on standard output |
| 1 | The file cannot be read or is no UTF-8 or no JSON, a key or a member is absent, or a value has another form than the read takes: every case in which the inline program ended in a traceback | One line on standard error, `<tool>: <reason>`, behind the lines the program had printed |
| 1 | `lane-read build-record`: the messages name none or several library artifacts | `the build reported N kestrike library artifacts` on standard output |
| 1 | `lane-read check-record`: the same | `cargo check reported N kestrike library artifacts` on standard error |
| 1 | `lane-read loom-crate`: none or several crates hold the module's target | `Loom module M declares target T, which N crates of the inventory hold` on standard error |
| 1 | `lane-read other-features`: the listing `PART` holds no package line | `the listing names no package` on standard output |
| 1 | `lane-read unheld`: the first gap, in this order | One line on standard output: `scripts/rust-lane.sh names no MOUNT_CASE, the cases that mount`; `MOUNT_CASE lists N cases that mount, not fifty-two`, or `MOUNT_CASE lists 1 case that mounts, not fifty-two` for one name; `MOUNT_CASE lists 'NAME', which is no exact name of a test`; `MOUNT_CASE lists NAME twice`; `the case NAME did not run its body and pass once outside the hold`, for the first listed case of which either line stands no times or more than once; `unheld.txt holds N outcome and body lines, more than one of each for each of the M cases that mount`, where the lines of a case in any outcome and the lines that start with `body ran ` number other than two for each listed case |
| 1 | `lane-read unheld-kept`: the first of these | One line on standard error behind `lane-read: `: `the digest '<operand>' is not 64 lowercase hexadecimal digits`; `<file>: [Errno N] <the system's text>` for a failed open, a link at the last component among them, for a directory and for a failed read; `<file>: it is no regular file`; `<file>: /proc/thread-self/fd does not resolve, which the read needs`, and with the same close `does not open as a directory (<error>)`, `is no directory of a procfs` and `did not give its filesystem's type (<error>)`; `<file>: the entry of its descriptor in /proc/thread-self/fd names another file`; `<file>: it holds more than 1073741824 bytes`; `<file> holds bytes of the SHA-256 <digest>, not <SHA256>`; on a system other than Linux, `the word unheld-kept needs Linux` |
| 1 | `lane-read evidence`: a refusal that keeps `PATH` as it stands | One sentence on standard output, and on standard error what the word's Git children and its search wrote; a kind other than `lane`, `run` and `join`, a relative `PATH`, a `NAME` that is no single entry's name, or a system other than Linux, is one line on standard error behind `lane-read: ` and nothing on standard output |
| 3 | `lane-read evidence run`: `PATH` holds `shards` | One sentence on standard output, which the lane writes to `failure.txt` under `PATH` |
| 1 | `lane-read provisioned-apart`: the lookup of one of the five paths reads a name in the directory `EVIDENCE` | The sentence on standard output |
| 1 | `lane-read exact-names`: an entry below `TOP` has a name that Cargo's dependency record cannot state | The sentence on standard output |
| 2 | A command line of another form | The usage on standard error |
| 3 | `lane-read provisioned-apart`: the status of `EVIDENCE`, of the working directory or of a directory on a walk cannot be read, a name on a walk cannot be read for another cause than a missing entry, or a walk holds more than 40 links | One line on standard error behind `lane-read: `: the path, a colon and the system's text |
| 3 | `lane-read exact-names`: a directory cannot be listed, or an entry's type cannot be read | One line on standard error behind `lane-read: `: the path, a colon and the system's text |
| 120 | A write to standard output or standard error fails | What the stream took |

The cases
`tools::json_field::tests::each_recorded_read_gives_the_program_s_output_and_exit_code` and
`tools::lane_read::tests::each_recorded_read_gives_the_program_s_output_and_exit_code` compare the
bytes and exit code of each word but `other-features`, `unheld`, `unheld-kept`, `killed`, `evidence`, `artifact-rows`, `provisioned-apart`, `measured-rows` and `exact-names`, which replace no inline program, with the rows of `recorded.json` beside each tool,
which hold what the inline
program at the recorded commit printed for the same input under Python 3.9.25 in the locale
`en_US.UTF-8`. Four differences stand beside [What a port keeps](#what-a-port-keeps).
A value that holds a lone surrogate is refused with exit 1 in every locale, where the interpreter under the
locales `C`, `POSIX` and `C.UTF-8` wrote a surrogate U+DC80 to U+DCFF as its byte. The tools read a file as
UTF-8 whatever the locale, where the programs read it in the locale's encoding; the words `build-record`
and `check-record` alone read it as UTF-8 with replacement, as their programs did. A command line of another
form exits 2 with the usage, where the programs had none. The tools convert an integer of a JSON
document, a decimal operand and a count from at most 4,300 digits, the limit Python 3.9.25 starts with, so
the two agree under the interpreter's default; under `PYTHONINTMAXSTRDIGITS` the programs converted to
that variable's limit, or with none for 0, and the tools read no such variable. A start through the launcher costs its rustup and
Cargo calls: 0.25 s against the interpreter's 0.01 s on an aarch64 host of 32 CPUs, the median of three warm
calls each. The first start in a checkout that holds no build of the tools pays that build, 59 s on an
aarch64 host of 16 CPUs as the median of three builds. Those three builds were taken ahead of
`opt-level = 2` for the tools crate in the dev profile, which lengthens the build; the entry of 2026-12-27
on that level under "Tooling" in `docs/DECISIONS.md` gives the cold builds taken with it, none of them on
a host of 16 CPUs. The lanes `preflight`, `fuzz` and `fuzz-smoke`
started no tool before these reads, so each pays the build in such a checkout.

### Fuzz credit and the scan summaries

`fuzz-credit control LOG CODE` judges the fuzz lane's wrong-byte control: it exits 0 where `CODE`, read
as Python's `int` reads it, is nonzero and none of 124, 125, 129, 130, 137 and 143, the codes of a stop
at a deadline, of an exit that was not read and of SIGHUP, SIGINT, SIGKILL and SIGTERM, and `LOG` holds the line
`fuzz: audited and tore down planted: planted: complete violation` ahead of the words `deadly signal`,
and 1 otherwise: with nothing on either stream for a control that earns no credit, and with one line on
standard error, `fuzz-credit: <reason>`, for a `LOG` it cannot read or a `CODE` that is no integer.
`fuzz-credit target RECORD LOG TARGET SEEDS RUNS` credits a timed run. The run's counts are the
`key=digits` pairs of the last line of `LOG` that opens with `fuzz: TARGET `, and `RUNS` holds the run's
count of executions and its seconds. The tool exits 1 with one
line on standard error, and leaves `RECORD` as it stood, where the log holds no such line
(`it printed no counts line`), where the executions or the `executed` count are at most `SEEDS` plus one
or the `failure` count is absent or nonzero (`it did not run past its seeds without a failure`), and
where `nonseed_pass` is absent or zero (`no generated input passed the oracle`). It refuses, with exit 1
and the line `fuzz-credit: <reason>`, a `LOG` or a `RECORD` it cannot read, `SEEDS` or `RUNS` that do not
hold their integers, a `RECORD` that is no JSON object or holds a `parsers` that is no object, and a
`RECORD` it cannot write. Otherwise it sets
`campaign` of the JSON object in `RECORD`, or the target's member of `parsers` for another target, to the
seeds, the runs, the seconds and each count, and writes the object back on one line without a line feed,
as Python's `json.dump` wrote it. The lane takes both streams of this start as the reason of a refused
run.

`lane-summary barriers` and `lane-summary tag-compare` append a scan's lines to the file `SUMMARY`: a
heading with the verdict and the scan's exit `CODE`, a line of the report's identity, a line for each
site and the reason of a refused scan; the tag comparison prints the reason only where the report holds
no site. A member the report lacks prints as `None`. Both exit 0 behind the append and 1 with one line,
`lane-summary: <reason>`, for a `CODE` that is no integer, for a report they cannot read or whose form
they do not take, and for a `SUMMARY` they cannot open; the summary then gains no line. A command line
of another form exits 2 with the usage, and a failed write to a standard
stream exits 120. The cases `tools::fuzz_credit::tests::each_recorded_judgment_ends_as_the_program_did_and_leaves_its_record`
and `tools::lane_summary::tests::each_recorded_summary_holds_the_program_s_lines` replay 78 and 84 rows
recorded from the lane's inline programs under Python 3.9.25, with the record and the summary each
program left. The differences of [The lane's reads](#the-lanes-reads) hold here too.

### The lane summary

`lane-summary report LANE EVIDENCE MODULE` prints the lines the lane script's `summary` appends to the
step summary: a heading, the revision `git rev-parse HEAD` prints, or `unknown`, and the lines of the
lane's judgment, read from the files of the directory `EVIDENCE`. `MODULE` is the lane's profile or
Loom module, or the empty word. The checker lanes `rc11`, `genmc`, `kani`, `verus`, `tlc` and `quint`
read `report.json`; a failure in `failure.txt`, a report that is absent, unreadable or no JSON, and a
report whose `credited` is false each print a red heading with the reason. Every other lane first
starts `bash scripts/tool.sh select-tests inventory` from the working directory: where that exits
nonzero the tool prints `### LANE: red` with the last line of the launcher's standard error and exits 1.
The fuzz lanes read `fuzz.json` and print the version `cargo +$STABLE fuzz --version` prints. The lanes
the selection judges read `report.json`, or `selection.json` where no report stands, and then their own
files: `run.txt` for a qualified lane, whose lines print where a row's `witnesses` or `bound` pattern is
found in them, `controls.txt` for `miri`, `qualified.json` for `asan`, and `qualified.json` and
`guest.json` for `qemu`. A case's first output line can stand behind its name on the start line, as
`test NAME ... OUTPUT`: where no pattern is found in that whole line and one is found in `OUTPUT`,
`OUTPUT` prints alone. The Loom lane reads the module's one source under its crate's `src`, a file
named for the module or one inline `mod MODULE {` block, and prints the count of sites at each
preemption bound, with `$LOOM` as the version. It names that tree `crates/<crate>/src`, from the
working directory and with nothing ahead, as the program did, so it reads a source whose path from
there holds `PATH_MAX - 1` bytes. The tool reads `EVIDENCE` and the crate's name as the program's
`pathlib` did: a `.` component and the empty components of a run of `/` are dropped, `..` stays, and
exactly two leading `/` stay two. It walks that tree as the program's `rglob` did: a
directory ahead of the directories it holds, those in the order of the directory's listing, through no
link, and it reads a file at the visit of its directory. A link's target is looked up: a lookup that
fails with `ENOENT`, `ENOTDIR`, `ELOOP` or `EBADF` passes the link by, one that a permission denies ends
the walk of the link's directory, and any other error ends the summary with exit 1. An entry whose type
the directory's listing leaves unknown is looked up by its whole path at its turn in the walk, and an
error of that lookup ends as a link's does. The file `MODULE.rs`
is looked up by its path, so it is found in a directory that can be searched and not listed. A directory
989 or more directories below `src` ends the summary with exit 1, where the program ended in a
`RecursionError`. Where the evidence holds a `pins.txt`, a credited checker
lane prints its lines last, and a lane the selection judges from a `report.json`, the Loom lane aside,
prints them behind its own lines and ahead of the report's `reason` line. The fuzz lanes, the Loom lane,
a checker lane's red summary, the summary of a lane with no `report.json` and the red summary of a
failed inventory read print the lines of no `pins.txt`.

| Exit | Cause | Output |
| --- | --- | --- |
| 0 | The summary is printed, a red one included | The lines on standard output |
| 1 | The tool `select-tests` gives no inventory | The red heading with the reason on standard output |
| 1 | A file or a document has another form than the lane's lines read, or `STABLE` or `LOOM` is unset where a line needs it: every case in which the inline program ended in a traceback. An `EVIDENCE` that names no directory, as the differences below state. A command that cannot start, or whose output cannot be collected or is no UTF-8; the differences below state where the program started one. A socket at a text file of the evidence or at a file of the checkout, a FIFO or a device there whose open fails, and a link loop at a file of the checkout end as the program's own read failures do, behind the lines printed, and so do a pattern outside the grammar, a search past its step bound and a refused Loom module name. Where another process holds a write lease on a file, the nonblocking open fails: a text file of the evidence or a file of the checkout then ends the summary here, and a JSON document reads as no document | The lines printed ahead of the fault on standard output, and `lane-summary: <reason>` on standard error |
| 1 | A file the tool refuses by a rule the program did not have, as the differences below state: a symbolic link at an evidence file, a FIFO or a device whose open passes, a socket or another special entry at one of the five JSON documents whose open fails, a file of more than 1,073,741,824 bytes, or a read buffer that finds no room | An empty standard output, the lines printed ahead of the read included, and `lane-summary: <reason>` on standard error |
| 2 | A command line of another form | The usage on standard error |
| 101 | On a host that starts a command through `fork`, a start whose forked child reports an error where SIGCHLD carries `SA_NOCLDWAIT` and is not ignored: the standard library's wait for that child panics | No summary on standard output, and the panic's message on standard error with no `lane-summary:` line |
| 120 | A write to standard output or standard error fails | What the stream took |

The case `tools::lane_summary::tests::each_recorded_lane_summary_prints_the_program_s_lines` compares
the word's standard output and exit code with 299 rows of `report_recorded.json`, recorded from the
lane's inline program under Python 3.9.25 over evidence directories, inventories and stand-ins for
`git`, `cargo` and the launcher. Ten differences stand beside those of
[The lane's reads](#the-lanes-reads). The tool opens `failure.txt` as the receipt verifier opens a file
of the evidence: the evidence directory as it is spelled, then the name on that directory's descriptor
with no link followed, an entry that is no regular file held without a read; on Linux that open reads
`/proc/thread-self/fd`. It reads the file up to 1,073,741,824 bytes, the verifier's `READ_LIMIT`, and prints a
reason of at most 65,536 bytes: a longer one prints cut at the last whole character inside that bound,
without the white space around it, and behind it the mark
` [the reason is cut here: failure.txt holds N bytes, and the summary prints at most its first 65536]`.
A `failure.txt` that is a symbolic link, a FIFO, a socket or another entry that is no regular file, or
that holds more than the verifier's limit, ends the summary with exit 1, where the program read a link's
target as the reason, read a
dangling or looping link as no failure, waited on a FIFO and read a file of any length. Where that open
finds no entry, the tool reads no failure only in an evidence directory that stands with no entry at the
name, and an `EVIDENCE` that names no directory ends the summary with exit 1, where the program printed
the summary of a lane with no failure. The tool reads each other file of the evidence that the
lane's summary reads through one open of its path that fails on a symbolic link at the name and returns
at once for a FIFO, up to the same limit; a file the lane's lines do not read is not opened. A `pins.txt`, a
`controls.txt` or a `run.txt` that is a symbolic link, a FIFO or a device whose open passes, or that holds
more bytes, ends the summary with exit 1 and an empty standard output, where the program printed a
link's target, read a dangling link as no file, waited on a FIFO and read a file of any length; one
that is a directory ends it with exit 1 behind the lines it printed, as the program ended. A
`report.json`, `selection.json`, `fuzz.json`, `qualified.json` or `guest.json` that is a symbolic
link, a FIFO, a device or a socket, or that holds more bytes, ends the summary with exit 1 and an
empty standard output, where the
program read a link's target, waited on a FIFO and read a dangling link or an empty device as no
document; a document that is absent, a directory, a regular file whose open or read fails, bytes
outside UTF-8 or no JSON reads as no document, as under the program. The Loom sources and
`verification/genmc/expected.json` are files of the checkout: the tool reads each through the same
open with a link followed, up to the same limit, so a FIFO or a device whose open passes at such a name ends the
summary with exit 1 and an empty standard output, where the program waited on the FIFO. A summary
that one of these refusals ends prints no heading: the lane script appends the tool's standard output
to the step summary, and a heading printed ahead of the refused read would stand there with no
refusal beside it. A witness or bound pattern is read by the test selection's
matcher, `Pattern` of `crates/kestrike-tools/src/selector/pattern.rs`, whose grammar the check
`select-tests check` holds the inventory to; a pattern outside that grammar is refused, where Python's
`re` took every pattern it compiles. The search of one pattern in one line of `run.txt` takes at most
16,777,216 steps, `MAX_STEPS` of the same file, and a search that needs more is refused, where Python's
`re` searched with no bound. A witness behind a case's name on its start line prints without the name,
where the program searched the whole line alone and printed nothing for a pattern anchored at its start.
The closing line of an architecture lane says that a row's witness line names its kernel's count with the
predicate or the verdict its case read, where the program called each one a kernel's count; the case
exchanges that one sentence in the two recorded rows that hold it.
A Loom module whose name holds `/`, `*`, `?` or `[` is refused,
where the program read the name as a glob. In the Kani summary's ten slowest, a harness whose seconds
are `NaN` ranks behind every harness whose seconds are a number, and such harnesses keep the report's
order among themselves, where the program's sort placed each by what its comparisons with `NaN` gave.
The three commands start through the crate's shared start, `process::spawned`: `git`, `bash` and `cargo`
are searched along this process's `PATH` by one start a candidate, and each name of the environment is
handed once with its first value. A candidate that is missing or denied (`ENOENT`, `ENOTDIR`, `EACCES`,
`ESTALE`, `ENODEV`, `ETIMEDOUT`) passes the search on. Any other error of a candidate ends the search
and the summary with exit 1, `ENOEXEC`, `ELOOP`, the kernel's `ENAMETOOLONG` and `ETXTBSY` among them,
where the program tried the next entry. An empty entry gives the candidate `./NAME`, where the program
passed `NAME`: both name the file of the working directory, and a `#!` command found there gets
`./NAME` as its path. An entry of `PATH_MAX` bytes or more gives no candidate, as under the program, and
the child holds the whole `PATH`. A wait that fails with `ECHILD`, as where SIGCHLD is ignored or carries
`SA_NOCLDWAIT`, reads as exit 0 beside both streams, as the program read it; on a host whose C library
sends the shared start through `fork`, as a glibc below 2.29 does for a command with a working
directory, the start itself fails where SIGCHLD is ignored, and the summary ends with exit 1. On such a
host, where SIGCHLD carries `SA_NOCLDWAIT` and is not ignored, a start whose forked child reports an
error, as for a program that no entry holds, makes the standard library's wait for that child fail with
`ECHILD`: the library's assertion on that wait panics, and the tool ends with exit 101. A start that
fails ahead of the fork, as for a `PATH` whose entries all hold `PATH_MAX` bytes or more, ends the
summary with exit 1.

### The quarantine lane

`lane-quarantine EVIDENCE SUMMARY` is the quarantine lane. It starts
`bash scripts/tool.sh select-tests registry` from the working directory and takes the rows of class
`flaky-quarantine`, in the registry's order. Where the selector exits nonzero, writes to standard error
or prints another document than a registry, it appends `### Quarantine: red` with the reason to
`SUMMARY`, prints the reason behind `::error::` and exits 1. It then appends the heading: the count of
rows, the host's name and machine with the line `rustc --version` prints, the registry's policy gaps
that name a row of the lane, and one line for each row of another cfg whose target and test an ordinary
row names too, which runs through that ordinary row. Each other row runs where its cfg is `ordinary`,
its recipe opens with `bash scripts/tool.sh reproduce-test`, optionally behind exactly
`RUSTUP_TOOLCHAIN=$STABLE CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only`, and the
reproducer's `--registry-key` query answers with the row's own target and test; any other row gets a
`not run` line and is red as an unusable recipe. A run is the recipe's command with
`--artifacts EVIDENCE/reproduce --run-id RUN --lane quarantine` behind it, started with SIGINT and
SIGTERM at their default actions and, for a pinned recipe, with the three variables set. The tool
appends the run's two streams to `EVIDENCE/reproduce.log`, appends the row's verdict line, the last line
of the run's standard output with its exit, and, where the run's standard error names an artifact
record that holds an executable, a line of the executable and its attempts. A row is red where the
verdict does not open with the words the key query reports for the run's exit. The tool prints one
`::error::` line for each red row and exits 1 where one is red, and 0 otherwise.

It exits 1 with `lane-quarantine: <reason>` on standard error, and the summary's lines so far in place,
where the inline program ended in a traceback: a row without `cfg`, `target` or `id`, a registry without
`policy_gaps`, an environment without `STABLE`, a command that cannot start, an artifact outside
`EVIDENCE`, and an artifact record of another form than the executable line reads. A command line of
another form exits 2 with the usage, and a failed write to a standard stream exits 120. The case
`tools::lane_quarantine::tests::each_recorded_lane_ends_as_the_program_did_and_leaves_its_files` compares
the tool's ending, the summary, the log and a stand-in launcher's record of its starts with 114 rows
recorded from the inline program under Python 3.9.25, and the cases of
`crates/kestrike-tools/tests/rust_lane/quarantine.rs` run the lane over the tools `select-tests` and
`reproduce-test` themselves. Two differences stand beside those of
[The lane's reads](#the-lanes-reads). The lane's commands start as the crate's other children start: a
program named without a `/`, as `bash` and `rustc` are, is searched along this process's `PATH`, one
candidate path a try in the order of the entries, each name of the environment is handed once with its
first value, and a candidate the kernel refuses with `ENOEXEC` fails the start, where the program tried
the next entry. The selector, `rustc` and a row's key query start through `git::spawned`. A row's run
starts through `defaulted` of `crates/kestrike-tools/src/tools/lane_quarantine/host.rs`, which registers
the hook of `process::exec_last` behind the hook that sets the two signals, so the run's search tries
the same candidates in the same order. A SIGINT that reaches the tool itself ends it at once by the
signal's default action, where the interpreter killed the run it was waiting for and ended with a
traceback; a lane started with the signal ignored keeps it ignored in the tool and at its default in
the run, as the program did.

### The hardware workflow's steps

`.github/workflows/hardware.yml` starts the tool `hardware-gate` in three steps. Each step first
installs the stable toolchain that the default branch's `agent-checks.yml` pins, by one `rustup toolchain
install` line that reads the pin with `sed`, since the launcher builds with that toolchain and installs
none; the launcher reads the same line by its own rule ([The launcher](#the-launcher)). The launcher
of each step is the default branch's. The `gate` job checks that branch out. A device job first empties
its workspace: the step exits 1 where `/proc/self/mountinfo` names a mount point below the workspace,
where that file does not read or is empty,
or where the workspace's path holds a blank or a backslash, which that file writes in another form;
it then gives the owner write permission with `chmod -R u+w .` and removes every entry with
`find . -mindepth 1 -xdev -delete`. The job then checks out the revision it runs into `revision`
and the default branch into `gate` beside it. Its revision step and its lane steps run in `revision`,
where the job's `EVIDENCE` stays. The launcher resolves a relative `CARGO_HOME`, `RUSTUP_HOME` or
`PATH` entry in the directory it starts from, which here is the revision's, so the revision step
first exits 1 with the variable's name for a relative `CARGO_HOME` or `RUSTUP_HOME` and for an empty
or relative entry of `PATH`. The step then starts
`bash ../gate/scripts/tool.sh hardware-gate revision` and removes `../gate`
behind the tool, so a revision from before the tool is read as one that holds it. The step's
`timeout-minutes` of 15 bounds the toolchain install and the launcher's cold build of the tool in the
clean `gate` checkout, as the `gate` job's limit of 15 minutes bounds the same build there. A device
job's own `timeout-minutes` holds that limit, the toolchains step and the lane step, each of the two
with its kill grace: the cases `rust_lane_workflows::event_policy::fast_dependencies_precede_heavy_lanes`
and `rust_lane_fis::the_fis_campaign_budget_is_what_the_build_left_of_the_step` hold the sums for the
hardware job and the FIS job. Cargo reads the
configuration of the directory it starts in and of each parent, and the launcher starts it in `gate`,
whose parent is the workspace's top that the job emptied, so the tool's build reads no
`.cargo/config.toml` of the revision. The cases
`rust_lane_workflows::each_revision_step_reads_a_revision_that_holds_no_launcher`,
`rust_lane_workflows::the_gate_s_build_reads_no_cargo_configuration_of_the_revision` and
`rust_lane_workflows::each_revision_step_keeps_every_file_of_the_revision` run both steps over a
revision and a gate checkout placed as the workflow's `path` values place them. In the second, the
gate's stand-in launcher starts Cargo in the gate checkout's top with an alias that the revision's
configuration defines; the launcher's own build of the tools runs in this checkout.
`rust_lane_workflows::each_device_job_checks_the_revision_and_the_default_branch_out_side_by_side`
reads the checkout steps' order and keys,
`rust_lane_workflows::each_revision_step_refuses_a_relative_home_or_search_path_entry_ahead_of_the_launcher`
runs the revision step under each such variable, and
`rust_lane_workflows::each_device_job_empties_its_workspace_ahead_of_its_checkouts` runs the first
step's lines over a workspace that holds a directory its owner cannot write, and in a user namespace
over one that holds a mount point, alone and while an older mount goes, and under a mount list that
does not read; on a host that starts no such namespace the case prints a line
and leaves that run out.

`hardware-gate admission JOBS` reads the jobs of a completed `agent-checks` run from the JSON file
`JOBS`, as the REST API lists them, and the attempt from `RUN_ATTEMPT`. It prints `true` or `false` for
the hardware lane, a space, and `true` or `false` for the FIS campaign. Both need the jobs
`comment-policy` and `preflight` with the conclusion `success` in any attempt. The hardware lane also
needs `workspace` with `success` in the attempt `RUN_ATTEMPT` names; the FIS campaign needs `workspace`
with `success` in any attempt and `fis-controller` with `success` in that attempt. A job the list names
twice counts by its last entry. The gate job runs on the default branch's checkout, so the admission's
rule is that branch's.

`hardware-gate revision hardware` and `hardware-gate revision fis` read the checked-out revision from
the working directory. They take the first `env:` block of `.github/workflows/agent-checks.yml`, the
lines behind a line `env:` that open with two spaces and a character that is no white space, and append
`NAME=VALUE` to the file `GITHUB_ENV` names for each line `  NAME: VALUE` of it, the value without the
white space around it and without one pair of double quotes. `revision hardware` appends
`SPDK_PKG_CONFIG_PATH` with the value of `NATIVE_SPDK` behind the pins where that value is not empty.
Each then appends `split=true` or `split=false` to the file `GITHUB_OUTPUT` names and prints one line
that states it: the hardware job is split where `agent-checks.yml` holds no line `  hardware:`, and the
FIS job where `scripts/rust-lane.sh` holds a line that opens with `  fis) ` and `agent-checks.yml` holds
no line `  fis:`.

Both words exit 1 with `hardware-gate: <reason>` where the inline program ended in a traceback: a file
that cannot be read, a jobs document of another form, a job without `name`, `conclusion` or
`run_attempt`, a workflow without an `env:` block, and an unset `RUN_ATTEMPT`, `GITHUB_ENV`,
`GITHUB_OUTPUT` or, for the hardware job, `NATIVE_SPDK`. A command line of another form exits 2 with the
usage. `revision hardware` and `revision fis` open `.github/workflows/agent-checks.yml`, and
`revision fis` alone opens `scripts/rust-lane.sh`, each beneath the working directory through
`readiness::open_beneath`, which opens each component of a path on the descriptor of the directory
above it with `O_NOFOLLOW`. Where a component of such a path is a link, also one whose target lies
inside the revision, or the path ends at an entry that is no regular file, the word exits 1 with
`hardware-gate: <path> is no regular file of the revision: a link, another entry or a refused open
stands on its path` and writes neither file; the inline program followed the link. That open is built
on Linux: on another host both words exit 1 with `hardware-gate: a revision is read on a Linux host`.
The case
`tools::hardware_gate::tests::a_revision_file_behind_a_link_is_refused_with_its_target_unread` holds
that for a linked workflow under both words, a linked lane script under `revision fis` and a linked
`.github`. The case
`tools::hardware_gate::tests::each_recorded_step_ends_as_the_program_did_and_leaves_its_files` compares
both words with 88 rows recorded from the workflow's three inline programs under Python 3.9.25, the
twelve admission rows of the workflow's earlier self-test among them.

### The reach measurement's steps

`verification/reach/measure.sh` starts the tool `reach-measure` through the launcher of the checkout it
measures. Each start is the command of [the tool lane-supervise](#the-tool-lane-supervise) with `--drain`
and the bound `TOOL_SECONDS`, a positive integer, 1800 by default:
`"$bash" scripts/tool.sh lane-supervise --drain "$tool_seconds" "$bash" scripts/tool.sh reach-measure ...`,
with both launchers by the checkout's path. `reach-measure hold`, which runs each start and the batch
pool, and its launcher's build run under no bound. One Bash runs the supervisor's launcher and is the
supervisor's command: `bash`, the first `bash` that Bash's own search of `PATH` finds, by its
absolute pathname. The search is `builtin type -P bash` in a subshell with hashing off
(`builtin set +h`), so a location Bash remembers for `bash` and a function named `type` or `set`
change nothing. The script ends with 2 and `measure.sh: the search path holds no bash` where that
search finds none or its answer is no executable regular file. The script reads the working
directory once with `pwd -P`, whole, a line feed at the end of its name included, and ends with 2
and `measure.sh: the working directory cannot be read` where `pwd` fails. A relative answer of that
search, a relative `STATE` and a relative `SCRATCH` are joined to that directory. The script reads no `$BASH`: Bash derives that value from its argument zero,
which can name a program that is no Bash. The supervisor searches no `PATH` for a command named with a `/`, so a search
path with an entry of `PATH_MAX` bytes or more ahead of its last starts both words, where the
supervisor's search for a bare name refuses such a path with 126. At its entry the script takes the
export attribute off `SHELLOPTS` and `BASHOPTS` (`export -n`), so a Bash that the script starts takes
no option from the script's `SHELLOPTS` or `BASHOPTS`: under an exported `SHELLOPTS` that held `monitor`, each batch's
shell started with job control on and put its worker in a process group apart from the pool's, which
the script's signal to the pool's group did not reach. The script turns job control off at
its entry (`builtin set +m`), so the supervisor stays in the script's process group, also where Bash started
the script with `monitor` set (`bash -m`, or an exported `SHELLOPTS` that holds it), and
starts the launcher of `reach-measure` at the head of a session and process group of its own. That
session has no controlling terminal, so a write of the start to a terminal with `stty tostop` set gets
no SIGTTOU. The bound holds that launcher's build of the tools and its wait on the build's lock. The
build that the supervisor's own launcher makes ahead of the supervisor stands under no bound, as in a
lane; where the tools are stale it is the build that compiles them, and the launcher under the bound
then finds them built. At the bound the supervisor clears the start's group, with SIGTERM, up to 30
seconds for the end of the group's members and SIGKILL, and exits 124 once a pass finds no running
member, so a member that outlasts SIGTERM ends ahead of the script's exit. The script runs each
supervisor, and the batch pool, as the command of `reach-measure hold` in a coprocess, in direct
lines at each of its three starts and with no function: the coprocess gives the tool the read end of a stop pipe as descriptor 3 and the
write end of a status pipe as descriptor 4, the script moves its own two ends to descriptors of its
own, and it waits in `builtin read` on the status end, with `IFS` empty, for the tool's answer, the
first line there that is not empty. The tool takes ownership of the two descriptors, and it closes the
status end. `hold` of `crates/kestrike-tools/src/tools/reach_measure/hold.rs` is therefore an
`unsafe` function whose caller passes it sole ownership of both, and the binary's `main` is its one
caller: it calls `hold` of the tools' table, `crates/kestrike-tools/src/tools/mod.rs`, an `unsafe`
function of the same contract that passes the words behind `TOP reach-measure hold` on, ahead of every tool's entry,
where each descriptor above 2 is one the process inherited. The tool's entry `run`, which any
caller in a process reaches through `tools::entry`, refuses the word `hold` with exit 2 and
`reach-measure: hold starts from the main function of the tool's own process alone`, so a call of
the entry closes no descriptor of its caller. Each coprocess unsets `MAKEFLAGS`, `MFLAGS` and
`CARGO_MAKEFLAGS` ahead of the tool's launcher, whose build inherits descriptors 3 and 4: a
jobserver client of that build then reads no flag that names those two numbers as a jobserver's
ends. The script sets `TMOUT` empty at its entry, so an inherited
`TMOUT` ends no `read` of that wait, also where the tool's launcher takes longer than it to start
the tool. The
tool checks that both descriptors are pipe ends of the right side, refuses an `O_PATH` descriptor and
the two ends of one pipe with exit 2, marks them close-on-exec, starts its command as its child with
the tool's standard streams on a thread of its own and holds the child by a process descriptor from
the start's return to its reap. That thread lives until the reap, since the kernel sends a child the
parent-death signal it asked for when the thread that forked it ends. The tool keeps SIGHUP, SIGINT and SIGTERM blocked outside its waits,
and each wait is a `ppoll` that admits them and watches the stop end at once. The drain of a
group takes no such wait, so ahead of its first answer the tool takes one pending signal of the
three off its queue without waiting (`sigtimedwait` with a zero timeout) and reads it as a stop:
a signal that reached the tool during the drain gets 125 or 128 plus its number, where the
command's own status would have stood. The tool asks for those of the three that it did not
inherit as ignored: a signal that it inherited as ignored stays ignored, as under `nohup`, and
the command's own status stands. A thread of the tool
writes a line feed to the status end whenever it finds that end empty, each 0.1 seconds once the
script has read the first one, so at most one line feed stands unread, each `read` of the script's
wait ends within 0.1 seconds, and Bash runs there a trap that it queued ahead of that read's
`read(2)`; the timing is the tool's, and the script times no `read`. The tool starts its
command once the script has read the first line feed, which is the grant; a byte on the stop end,
its close or a SIGHUP, SIGINT or SIGTERM to
the tool ahead of the grant ends the tool with no command started. Behind the first line feed the
tool takes one more poll of both ends with no wait and reads the signal record behind it; where
that poll fails, or where a write of a line feed or a read of the status end's count failed ahead
of the grant, the tool starts no command, writes 125 where the status end takes it, and closes the
status end. Behind the grant
a stop is a byte on the stop end, its close, or a SIGHUP,
SIGINT or SIGTERM to the tool, and a byte `H`, `I` or `T` names the signal that the script took. The tool reads the stop end
`PIPE_BUF` bytes at a time, so on a pipe in packet mode a byte that names a signal behind other
bytes of one write still names it. The thread that starts the command reads, once and ahead of its fork,
a flag that the tool sets behind its read of a stop: a stop whose flag that read finds starts no
child, and a child that the thread forks before the flag is set takes the SIGKILL of a stop during the start. A stop during the start sends SIGKILL, through a process
descriptor, to the child that reported its process ID from its last hook ahead of `execve`. With
`--group` the child's group takes SIGKILL once the start has returned that child: until then the
thread that started it reaps a child whose `execve` failed, and the ID of a reaped child names no
group of the tool's. A poll of that descriptor that fails
leaves the answer to a `waitid` that keeps the child unreaped, and a `waitid` that reads no child or
fails sends no SIGKILL at that look. The tool reaps that child once
the start returns it. One deadline bounds the wait for the
child's end, with `--group` the scans of `/proc` for a running member of its group, which keep the
ended child unreaped, and the reap: 10 seconds behind the first SIGKILL, or behind the start's
return where the tool sent none. The tool writes 125 where the child has not ended at that
deadline and where the reap fails or gives no status by it. With `--group` it writes 125 as well
where a reading of the child's state fails or names no child, and where the scan that it takes at
the deadline fails or finds a running member.
With `--group`, where the SIGKILL of the group fails, the tool takes no scan: the group's members
are unknown, so it waits for the child's reap inside that deadline and writes 125. A process ID that
the tool read and could not open a descriptor on stays with it for the next try. Its answer is 128 plus
the number of the signal that stopped the start, also where the child had ended
ahead of that SIGKILL, and 125 where the start does not return within 10
seconds or where a failed wait on the start, with no stop requested, cut it, whatever the child's
status. Without `--group` the answer is 125 as well where a SIGKILL of the tool ended the child,
the one through its descriptor during the start or the one that the tool sends a child that reads
as running when the start returns it, as for the SIGKILL at 60 seconds below: the child reports its
process ID ahead of `execve`, so the SIGKILL during the start can end a child that runs its
command. At the first stop behind
the start the tool sends the child one stop signal and SIGCONT, so a child that job control stopped
takes the stop signal, and sends it SIGKILL through its descriptor, and with `--group` to its group,
where it runs 60 seconds behind them; a child that stays unreaped 10 seconds behind that SIGKILL
gets 125 and no reap. The 60 seconds and the 10 seconds are deadlines on the monotonic clock, which
runs on while a job-control stop holds the tool: the tool's wait on the process descriptor behind
the stop signal wakes each second and reads that clock, so a tool that resumes past a deadline acts
on it within one second. The tool reads that clock for the 60 seconds behind its stop signal and
SIGCONT, so a job-control stop that holds the tool after it sends them and before it reads the
clock starts the 60 seconds at the resume. Behind the end that the process descriptor reports, the tool reaps the child
within 10 seconds and writes 125 where no status comes in that time, as where a tracer holds the
child's end. A child that another SIGKILL ended behind a SIGKILL of the tool that failed reads 128
plus the stop signal. Without `--group`, a child that this SIGKILL ended reads 125 as well, since what it started, such as the supervisor's command in its own session, may run on. The stop
signal is the first of SIGTERM, SIGHUP and SIGINT that the tool did not inherit as ignored. With `--group`, which the pool's start passes, the
command leads a process group of its own, which takes the stop signal and SIGCONT, and the group
takes both again at the command's end, ahead of the reap. The tool keeps the ended leader unreaped
then, so the group's ID names that group alone, and scans `/proc` for a running member of the group.
The tool waits for an empty group twice, each time by one rule. A scan that finds no running member
ends the wait, whenever the tool takes it. Behind a scan that fails or finds a running member the
tool reads the monotonic clock, ends the wait where its deadline has passed, and else scans again
0.1 seconds later or at the deadline, whichever comes first. A failed scan is no empty scan, so it
ends a wait only at that wait's deadline. The first wait has its deadline 60 seconds behind that
second stop signal. A scan can miss a process that a member started behind the scan's listing of
`/proc`, so the group takes SIGKILL behind the first wait, however that wait ended. A process that
SIGKILL ends starts no other, so a scan behind that SIGKILL that finds no running member shows the
end of every member that the SIGKILL reached. The second wait has its deadline 10 seconds behind
the SIGKILL, or behind the line that the tool writes where the first wait ended at its deadline, a
write of up to one second. The tool writes 125 where the second wait ends at its deadline, behind a
scan that failed or found a running member, or where the SIGKILL was not
sent, else its answer
by the command's own status, so that answer comes behind the end of every member that the tool may
signal;
`timeout --foreground` leaves each batch worker in that group. The group's SIGKILL succeeds where
the kernel signals one member, so a member under credentials that the tool may not signal takes
none. A scan finds such a member while it runs. Where it starts a process behind a scan's listing
and ends ahead of that scan's check of it, an empty scan shows no end of the group; the same holds
for the SIGKILL and the scans behind a stop during the start. A scan counts only where the tool's
mount table passes these tests; each scan that fails one is a failed scan of
the rule above, so under such a table the drain gives the group its 60 seconds and its SIGKILL and
writes 125, with the refusal in its line:

- Each scan opens `/proc` once, with `O_DIRECTORY` and `O_NOFOLLOW`, and takes the mount ID and
  the mount table through that descriptor: the ID from `statx` on the descriptor, and the table
  by an `openat` of `self/mountinfo` with `O_NONBLOCK` and `O_NOCTTY`. The tool reads the type of
  the opened table, refuses one that is no regular file, and reads the table through that
  descriptor. The ID and the table so come from one directory, a FIFO at the table's name fails
  the scan where a blocking open would hold it, and a root that is a symbolic link or no
  directory fails the scan. The tool also asks `statx` for the mount ID of the opened table and
  `fstatfs` for its filesystem type, and refuses a table on another mount than `/proc` and one
  on a filesystem that is no procfs, so a file that a mount puts over the table's name fails
  the scan.
- A `statx` that fails fails the scan, and so does one that reports no mount ID. Kernels before
  Linux 5.8 report none, and a read of their mount table can omit the row behind a mount removed
  during the read, where the tests below need every row. Every group drain on such a kernel so
  writes 125, with `the mount of /proc: statx reports no mount ID` in its line.
- The tool reads the table by its bytes and takes 1 MiB at most. A table that holds more, one that
  the tool cannot open or read, one that ends inside an entry and one with an entry that does not
  parse fail the scan. An entry parses where its fields, each parted from the next by one space,
  start with a mount ID and a parent's ID of decimal digits, hold a field `-` behind the sixth,
  and end with exactly three fields behind that `-`: the type, the source and the super-block
  options. The type and the options each hold a byte or more. The source is empty for a mount
  whose source is the empty string, as `mount -t tmpfs "" DIRECTORY` makes one: its row holds
  two spaces behind the type. An NFS mount whose `fsc=` or `clientaddr=` value holds a line feed
  leaves an entry that does not parse.
- The tool judges one entry at `/proc`, the one with the mount ID that `statx` gave. A table with
  no such entry, or with two, fails the scan.
- The judged entry is a procfs whose `hidepid` option, where it has one, reads `0`, `off`, `1` or
  `noaccess`: a procfs mounted with `2`, `invisible`, `4` or `ptraceable` can leave a member out of
  its listing.
- An entry at `/proc` or under `/proc/` that is not UTF-8 in its mount point, its source or its
  options fails the scan. The tool reads every other entry by its bytes, whatever they are.
- A mount at or below the directory of a process, `/proc/<digits>`, fails the scan, since it can
  hide that process's record. A mount elsewhere under `/proc`, as at `/proc/sys/fs/binfmt_misc`,
  passes.

By the
kernel's source, under `1` or `noaccess` the listing holds every process of the PID namespace and
the read of a record that the mount refuses fails with `EPERM`. A scan that fails at a member's
record is a failed scan of the rule above. A member's record that is missing is read as that
member's exit only where the kernel agrees: behind a read that fails with `ENOENT` or `ESRCH` the
scan asks `getpgid` for the ID again, an ID that then names no process or another group counts as
no member, and one that still names the group fails the scan. The scan opens a member's record
with `O_NONBLOCK` and `O_NOCTTY`, reads the type of the opened descriptor and refuses one that is
no regular file, so a FIFO at a record's name fails the scan where a blocking open would hold it.
Two things stay outside the check. The listing and each record reach `/proc` by its path, and
the records are read behind the listing. A mount over `/proc` so passes from the open of the
scan's descriptor to the read of the last record, and an unmount or a change of the options at
`/proc` from the table's read to that read. The scan's check that `/proc` shows the tool's own PID namespace opens
`self/status` with `O_NONBLOCK` and `O_NOCTTY` too and refuses an opened entry that is no regular
file (`viewed` of `crates/kestrike-tools/src/process.rs`), so a FIFO at that name fails the scan.
The case of a procfs mounted with `hidepid=1` runs a tool that may read every
record of its namespace, and no case runs a member whose record such a mount refuses. The two paths where the tool cannot
hold the child by a process descriptor, or its wait on that descriptor fails, wait for the leader's
end unreaped and drain its group the same way ahead of their 125; a read of the child's state that
fails there reads as no end, so they still send the SIGKILL at 60 seconds. Each read of a child's
state is one `waitid` that the tool calls again where a signal interrupts it, 32 times at most; a
read that 32 interrupts end reads as unknown. Each signal that the tool sends by ID goes to a child it holds unreaped or to the group that child leads: from the start's return the tool is that child's one waiter and reaps it behind its last signal, so neither ID names another process. Both keep the deadline of their SIGKILL at 60 seconds behind the stop signal, and the wait-error path keeps a SIGKILL that the failed wait had already sent and its 10-second reap bound. At the bound of the reap behind a SIGKILL the tool takes one more look at the process descriptor. Behind the reap the tool writes its answer and a line feed to the status end in one
write that does not block. For a command that ended with no stop asked the answer is the command's
status: its exit code, 128 plus the signal's number for a command that a signal ended and 125
for an end the tool did not read. Where a stop was asked the answer is 125 for a status of 125, and
else 128 plus the number of the signal that the script named, of the signal that the tool took where
the script named none, and of the tool's stop signal where neither stands: a stopped command reads
128 plus that signal whatever its own status, 137 among them. The tool closes the status end behind
the answer to a stop. Behind the other answer it keeps the status end open until the close of the
stop end, and the first signal that the script names ahead of that close gets a second answer by the
same rule. The tool exits at the close of the stop end with its last answer, or with 125 where
a write did not take the whole line. The tool writes each line of standard error from a thread of
its own and waits for that write up to one second, so a standard error that takes no byte holds
neither the stop nor the answer. That thread blocks SIGXFSZ ahead of its write. A write past the
soft file size limit raises that signal on the writing thread, where it stays pending, and fails
with `EFBIG`, so a standard error at its file size limit ends no tool ahead of its answer. The
signal's disposition and its place in the mask of the tool's other threads stay as the tool
inherited them, and the command starts with both. Where the block fails the thread writes no line. Each of the script's `HUP`, `INT` and `TERM` traps first sets the
three signals to ignored, so a second signal behind that command changes neither the stop nor the
status, and then writes the byte that names its signal to the stop end, from a subshell, which a
holder that has ended ends with SIGPIPE. The trap then reads the status end to its end and exits
with the last line there that is not empty, the tool's answer, or with its own code, 129, 130 or
143, where the tool gave none, as outside a start. A trap keeps an answer other than 0 that the
script read ahead of it and exits with that answer where the status end gives no further line, as
where the tool closed its status end behind the answer. A trap drops a 0, one that the script read
ahead of it and one that it reads itself as the last line of the status end, and exits with its own
code: the tool answers a named stop with 125 or with 128 plus a signal's number. The trap returns to no line of the script, so the
script keeps no record of a signal. Outside POSIX mode Bash runs a trap inside
`read`, so the script turns POSIX mode off at its entry
(`builtin set +o posix`) and ends with 2 where it stays on. The
script removes a function named `exec` at its entry (`builtin unset -f exec`), so each move and close of a
descriptor is the builtin's. At its entry the script also unsets 42 names: the 41 it assigns
behind that point and `holder_PID`, which Bash assigns at each `coproc holder`.
Among them are `status` and `line`,
which its status reads and its stop traps hold as plain strings, empty for a missing answer and `0`
for success, and `stop`, `report` and `answer`, whose empty value the traps read as an absent
descriptor or directory. Under an integer attribute from a startup file Bash stores an empty value
as 0, so a trap would act on descriptor 0 or on the path `0`. The script ends with 2 where one of
the 42 names is a name reference or a read-only variable, and where `TMOUT`, which it sets empty
ahead of that test, is a name reference: a name reference under `lines`, `campaign` or
`holder_PID` would send an assignment into `answer`, and the removal of the answer's directory
would then name another path, and one under `TMOUT` would make another variable's value, as the 5
of `width`, the time limit of each `read`. A read-only `TMOUT` ends the script with 1 at that
assignment, with Bash's own line. The script sends Bash's own error line
of that `unset`, of a failed status read and of a failed open of the answer file to the null
device, and sets SIGPIPE and
SIGXFSZ to ignored ahead of the refusal's line, so a standard error that refuses writes leaves the
2 and the 125. Ahead of each start's status read the
script clears `status` and `line`, so a read that fails leaves no answer of an earlier start and the
script ends with 125. Behind an answer other than 0, and behind a status pipe that ended
with no answer, the script sets the three signals to ignored ahead of its close of the stop end and
the status end, and exits with the answer as the tool wrote it, or with 125 for no answer. A
signal that reaches the script behind that close runs none of the three stop traps, so the script
exits with that answer; at the first start the exit trap, which the lines below state, still runs.
The script writes the line of a missing status ahead of the ignore, with the stop traps set. It
writes the line with `builtin printf`, so the write runs in the script's own shell and in no child,
also where a startup file defines a function named `echo` or disables that builtin. Ahead of the
line the script sets SIGPIPE and SIGXFSZ to ignored, and it sends Bash's own message of a failed
write to the null device. A stop signal that arrives while the write waits, as on a full pipe, ends
the write and runs its trap; one that arrives ahead of the write's system call leaves the write
waiting. The answer's form is the tool's, and the script holds no rule on it. The order of 125, a
signal's code and the command's status is the tool's as well, and the script's one rule on it is the
stop traps' rule above: a trap exits with the last line of the status end that is not empty, or with
the answer that the script read ahead of it where no such line comes, and with its own code where
that answer is 0 or missing.
The script itself signals no process and waits for no process ID: the stop goes to the supervisor
through the tool's process descriptor, and the script's wait ends at the tool's answer or
at the end of the status pipe, which the script reads as 125 with
`measure.sh: reach-measure hold gave no status` where no signal came, also where standard error
refuses that line: a full device, a pipe with every read end closed or a file at its size limit. A holder that Bash reaped ahead of the move of its
ends reads the same way: Bash unsets the coprocess's array and closes both of its descriptors when
it reaps an ended coprocess, and the script then opens both of its names on the null device. So a SIGHUP, SIGINT or SIGTERM to the script alone, ahead of the tool's answer,
stops a start, as one to the script's process group does, a terminal's interrupt among them, and the
script ends with the code of the signal it took once the supervisor has ended, inside the
supervisor's grace of 30 seconds and its reap of 10 seconds, or with 125 where the tool's own
reading of the start is 125: where the supervisor ended with 125, where the tool's SIGKILL ended the
supervisor and where the tool read no exit of it. A second signal behind the trap's first command changes neither the stop nor the status. A SIGHUP, SIGINT or SIGTERM to the
group reaches the supervisor, the tool and the tool's launcher as well, members of that group; where it ends
that launcher ahead of its `exec` of the tool, during its build among them, no command starts and the
script ends with the signal's code once the last process of that build has ended: the build
inherits the status end as its descriptor 4, and the trap reads the status end to its end. Bash starts a coprocess
with SIGQUIT ignored while job control is off, so the coprocess sets SIGQUIT to ignored
(`trap "" QUIT`) and replaces its subshell with the tool's launcher through `exec`; the tool, its
command and the build each launcher makes take SIGINT as the script inherited it and ignore SIGQUIT.
The supervisor leaves ignored a signal it inherits as ignored. The `campaign-executable` start takes
the build's messages as its standard input, and the `batches` start and the pool take the null device
as theirs. A signal whose trap runs behind the coprocess's start and ahead of the script's first
read of the status end starts no command: the tool reads the trap's byte, or the close of the
script's ends at its exit, ahead of the grant. A signal that Bash
reads ahead of a start ends the script with its code and starts no tool. Six limits stand.
The stop signal of `reach-measure hold` goes to the supervisor's launcher alone, by its process
descriptor, and where it arrives ahead of the launcher's `exec` of the tool it ends the
launcher's shell alone: the build check it started runs on to its end and no command starts, as in
a lane; a SIGTERM to the script's group reaches that build check as well. A signal that the script inherited as ignored reaches no trap, so that signal to the script
alone stops no start; where the tool inherited all three as ignored, its stop signal is SIGTERM,
which its command ignores too, and the script ends behind the start's end or its bound. The tool
bounds the read of the status: the supervisor's end, or the tool's SIGKILL 60 seconds behind its stop
signal and its 125 10 seconds later. The fourth limit is Bash's own: while Bash 5.2 waits for a foreground command or
for a command substitution it keeps a SIGINT in a flag of that wait, and a SIGINT that arrives behind
its last read of the flag queues no trap, so the script goes on as if that signal had not come. The
capture of `mktemp`'s answer is such a wait under the traps of the first start; the script builds
the argument of `batches` ahead of its traps, with no command substitution. The fifth limit is the
script's read of the status pipe, whose write end is the tool's descriptor 4, which the tool
marks close-on-exec and its command does not inherit: where the tool ended with no answer behind
the start of its command, as a SIGKILL of the tool leaves it, the pipe ends with the tool, and a
signal to the script ends the script with that
signal's code, where 125 would say that the command may run; ahead of the launcher's `exec` of the
tool, the launcher's build holds the status end as well, so the script's read and a trap's read
last until the last process of that build has ended, also where a SIGKILL ended the launcher alone; and a second signal that Bash reads
ahead of the first trap's first command runs its own trap first, so the script ends with the tool's
answer to that signal. The sixth limit is a startup file that defines a function over a command
of the script, as `exit` or `trap`: Bash runs the function wherever the script names that
command, so such a file can replace the script's whole behavior, its exit codes among them. The
script removes a function named `exec`, names `printf`, `read`, `mapfile`, `unset`, `set` and
`type` through `builtin` and `rm` through `command`, and runs every other command by its bare
name, `exit` and `trap` among them. The exit trap, which
stands from the creation of the answer's directory to its removal, sets the three signals to `:`, a
handler that does nothing, as its first command and then attempts the removal. Its `rm` starts with
the three signals at their default action, unless the script inherited them as ignored, so a signal
to the script's group ends a removal that blocks. Each exit that a trap makes, and each exit behind a
start, first sets the three signals to ignored, so a second signal
leaves the exit trap whole. One limit stands: where errexit ends the script while the answer's
directory stands, a signal that Bash reads behind that decision and ahead of the exit trap's first
command runs its trap inside the exit trap, the trap ends the script there with the signal's code,
and the answer's directory stays. The answer of
`campaign-executable` goes to a file in a directory that `mktemp` makes with mode 0700 under `TMPDIR`,
ahead of `STATE` and `SCRATCH`. `mktemp` runs with the three signals ignored, so a signal to the
script's group leaves it to print the name of the directory it made, which the exit trap then
removes. The script reads the answer of the tool alone, reads the file behind an
answer of 0 and attempts the removal of the directory at each exit it makes, so a process that holds the
start's standard output holds no script behind the supervisor's exit. The exit's removal is an
attempt: where it fails, `rm`'s line stands on standard error, the directory stays and the script
ends with the status it was ending with. The removal behind the read is checked, and the script ends
where it fails. The script reads the file's lines with `builtin mapfile` in its own shell, with no child to
wait for under its traps, and removes the directory with `command rm`, so a function named
`mapfile` or `rm` runs at neither. An answer file that cannot be read, is empty or holds more than one
line ends the script with 125 and
`measure.sh: the answer file of campaign-executable cannot be read or is empty`, ahead of `STATE`
and `SCRATCH`, also where standard error refuses that line, which the script writes as it writes the line of a missing status. Behind a start that ends inside the bound the supervisor clears what is
left of the start's group and the script goes on with the start's status. The script ends with 125
where the supervisor started no command, did not read the start's exit or left a member of the group
running; a `TOOL_SECONDS` above the limits the supervisor admits ends that way with the supervisor's
line. SIGKILL to the script's group ends the supervisor with the script, and the start then runs to
its own end under no bound. `reach-measure campaign-executable` reads Cargo's JSON messages on standard input, one a
line, and prints the one executable a `compiler-artifact` message names for the target `campaign`; it
exits 1 where a line is no JSON object or the messages name none or several. `reach-measure batches`
judges the run's batches. It first holds the archive's build record `BUILD` to the commit `COMMIT`, a
clean tree and the flags `FLAGS`. The run's record states `RESTARTS` as the setting of each profile
of `RECOVERY`, `LONG` as that of `cluster-long` and `EXTENT` as that of `cluster-extent`. For each
profile of `PROFILES` and each batch of `WIDTH` roots up to `LAST`, it requires exactly one nonempty
profile file `<profile>-<first>-<id>.profraw` under `SCRATCH/prof`, the batch's roots and
no other among the blocks an `end:` line closes in `SCRATCH/out/<profile>-<first>.out`, each of `code`,
`terminal`, `counts` and `profile` once in a root's block, and each closed block a complete run of the batch's
profile, credited (`code: 0`, `counts: true`, a terminal that opens with `complete pass `) or not
(`code: 1`, `counts: false`, a terminal that opens with `complete `). A `root:` line replaces a block
that is still open, which is then judged by none of these, as under the inline program; a block left
open at the end of the output is refused. A batch that fails one of these
ends the tool with exit 2 and `measure.sh: <reason>` on standard error, and no file written. Behind the
last batch it writes `SCRATCH/run.json`, the run's record on one line, `SCRATCH/merge.list`, the profile
files one a line, and `SCRATCH/violations.txt`, one line for each root whose terminal opens with
`complete violation`, and prints `<profile>: <passes> of <last> roots pass` for each profile. It exits 1
with `reach-measure: <reason>` where the inline program ended in a traceback, and 2 with the usage for
a command line of another form. The case
`tools::reach_measure::tests::each_recorded_step_ends_as_the_program_did_and_leaves_its_files` compares
both words with 91 rows recorded from the script's two inline programs, and the cases of
`verification/reach/tool/tests/measure.rs` run the script over the tool through a stand-in launcher that
starts this checkout's. Two differences stand: a last root or a width outside 64 bits is refused, and a
profile name is matched as it stands, where the program read `*`, `?` and `[` in it as a glob.

### The GenMC recipe's record

`verification/genmc/provision.sh` ends with `genmc-record`, which writes `PREFIX/identity.json` and
prints the same record on one line with its keys sorted: the upstream commit `COMMIT`; the SHA-256 of
each file of `RECIPE/patches` whose name ends in `.patch`, by name; the SHA-256 of `RECIPE/provision.sh`;
the path and SHA-256 of `PREFIX/build/bin/genmc` and of the libLLVM that `ldd` reports for it; the path of
the shipped `genmc-std` tree with the digest `tree` of `crates/kestrike-tools/src/genmc/identity.rs`
gives it; the first line of `--version` of `LLVM_CONFIG`, `CLANG` and `CXX`; and of the Rust toolchain
`TOOLCHAIN`, the fields `release`, `commit-hash` and `LLVM version` of its `rustc -vV`, the rustup name
`NAME`, its path and the SHA-256 of its `rustc`. It exits 1 with `provision: <binary> loads no libLLVM`
where `ldd` names none, 1 with `genmc-record: <reason>` where a file cannot be read, a command fails
or prints no line, or `rustc -vV` lacks a field, and 2 with the usage for another count of operands. A
`RECIPE/patches` whose lookup fails otherwise than with `ENOENT`, `ENOTDIR`, `ELOOP` or `EBADF`, a
permission error included, ends the record with exit 1, and so does one whose listing fails;
`reach-measure batches` lists `SCRATCH/prof` by the same rule. The
case `tools::genmc_record::tests::each_recorded_prefix_gives_the_program_s_record` compares the printed
record and the written file with 31 rows recorded from the recipe's inline program over stand-ins for
`ldd`, the compilers and `rustc`, and the cases of `crates/kestrike-tools/tests/genmc_recipe.rs` run the
recipe's checks ahead of it. The record's commands start as the crate's other children start, through
`git::spawned`: `ldd`, and a compiler named without a `/`, are searched along this process's `PATH` by
one start a candidate, each name of the environment is handed once with its first value, and a
candidate the kernel refuses with `ENOEXEC` fails the start, which ends the record with exit 1, where
the program tried the next entry. The record's module builds on Linux, where `judge-genmc` digests the
`genmc-std` tree. On another host the tool exits 1 with
`genmc-record: the identity of a GenMC toolchain is recorded on a Linux host`, and the other tools build.
The lane `genmc` of `scripts/rust-lane.sh` names a toolchain's cache entry by the nightly's name and
`sha256sum`'s lines for the recipe, each patch and `crates/kestrike-tools/src/tools/genmc_record/record.rs`,
so a change of the record's writer provisions the toolchain and writes its record afresh. The case
`rust_lane_checkers::genmc::a_cache_keyed_by_the_recipe_and_the_patches_alone_is_provisioned_afresh`
holds that for an entry keyed without the writer.

### The lab guard's lane case

`lane-probe` runs `COMMAND` with the tool's standard input and with its standard output at the null
device, copies the command's standard error to its own as it arrives, and exits 0 where the command
exited with `STATUS` and the first line of its standard error that starts with `PREFIX` is `LINE`, whole
and by its bytes; an empty `PREFIX` takes the first line, and a last line with no line feed counts where
it holds a byte. With the word `pair` ahead of `STATUS`, `LINE` is the opening of that line, compared by
its bytes, and the rest of the line must be a pair of digests: `{"install":H,"commit":H}` with no space,
each `H` 64 lowercase hexadecimal digits in double quotes, or `null` in the install's place. The tool
holds the pair to that form and to no digest's value, and its fault for another line states the form.
It reads the line from the command's pipe and from no file.

Every other run exits 1 with one line on standard error, `lane-probe: ` and each fault, joined by
`, and `: an ending other than an exit with `STATUS`, another first line or none, a failed read of the
command's standard error, and a failed write of its copy. The line stands behind the copy. Where the
last byte the copy took is another byte than a line feed, the tool writes one line feed ahead of its
line, so a fault stands on no line of the command's; a run that passes writes no byte of the tool's.
A command that does not start, or whose exit the tool cannot read, exits 1 with one line that gives the
system's reason. The tool exits 120 where a line of its own cannot be written, the usage among them,
and 2 with the usage for words it cannot read, ahead of any start. Ahead of its read of its words the
tool's ending sets the catching of SIGXFSZ, so that a write past a file size limit fails as a write;
where that setting fails, the tool starts no command and writes one line that names the cause and is
not the usage, with the signal neither caught nor blocked. It exits 2 behind that line and 120 where
the line's write fails, and where that write passes a file size limit under the signal's default
action the signal ends the tool.

The tool starts `COMMAND` with its own environment, unchanged, through the standard library's own start,
so a `COMMAND` named without a `/` is searched along the tool's `PATH`; `MAKERS` of
`crates/kestrike-tools/tests/git_starts.rs` lists that start among those of its kind. It sets no limit of
its own. It reads the command's standard error until the last writer of that stream has closed it, or a
read fails, and then waits for the command's exit: a process that holds the stream open behind the
command's exit holds the tool for as long, and so does a command that closes the stream and runs on. The
caller runs the tool under a limit, which is the bound where neither ends. The `workspace` lane starts it
for the four probes of the lab guard's lane case, the steps `lab-line`, `lab-refused-flags`,
`lab-refused-encoded` and `lab-refused-empty` of `scripts/rust-lane.sh`, each under a deadline of one
minute; the row of `crates/kestrike-tools/src/tools/lane_probe/` under
[Rules held twice](#rules-held-twice) states the call.

The cases of `crates/kestrike-tools/tests/lane_probe.rs` start the built tool over commands of `bash`,
and the unit cases under `tools::lane_probe::` hold the reader of the first line, the reading of a
status, the relay and the faults' texts.

## The tool baseline-executor

```sh
bash scripts/tool.sh baseline-executor KIND TREE INTO
```

The tool builds the executor that the baseline of a device kind is measured with. KIND is `io2`, the one
kind the tool holds; TREE is an absolute path that names no entry, where the tool makes the start tree as
a worktree of the checkout, under a directory that only the caller writes: no other process changes
that path or a directory above it, or writes into the tree, from before the tool starts until it
returns; INTO is an absolute path of a directory, of letters, digits, `/`, `.`, `_` and
`-` alone, that receives the copy. The kind's recipe,
`crates/kestrike/src/storage/device/spdk/hardware_tests/cell/start-commit-recipe-io2.md`, gives the one
command line and states each step, each refusal and what the tool leaves to its caller, and it is the
text an editor of the tool keeps true: a case holds it to the kind's constants alone, as the tool's row
under [Rules held twice](#rules-held-twice) states.

The tool makes the refusals of its two paths, of its caller's environment, of a Git older than 2.32, of
the checkout, of the
copy's name and of a Cargo configuration file outside the start tree ahead of any write. Such a file is
an entry named `.cargo/config.toml` or `.cargo/config` in a directory above TREE, the checkout's own
among them where TREE stands inside the checkout, or `config.toml` or `config` in Cargo's home, the
caller's nonempty `CARGO_HOME` or else `.cargo` under its nonempty `HOME`; a caller that holds neither
is refused, since the tool cannot name Cargo's home (`configured` of `executor.rs`). It then adds the start tree at the kind's start commit with no hook run,
writes each file that `HEAD` holds under the kind's module into it from its blob, copies the start form
over the cell's form, adds the module's line to the file of test modules, and holds the tree to four
checks: its commit, the one changed file with its one added line, its status with its ignored entries,
and each file of the module as a regular file that holds `HEAD`'s blob. The overlay's own refusals, of a file of the module that is
no regular file, of a path the overlay lays at which `HEAD` holds no file, of a start tree whose root is a link, that holds an entry at the module's path, a link above it or above its file of test modules, or a
directory above it that cannot be read, or whose file of test modules is no regular file or has a second name, and of each of the four checks, come behind the worktree's making and leave the start
tree where it stands. It then writes one line on standard error that names the build's log and starts its own image as
`lane-supervise --drain 6h cargo test --locked --release -p <package> --lib --no-run -v` in the start tree with
`KESTRIKE_MEASURE_INSTALL_RUN=shipped`, so [the supervisor](#the-tool-lane-supervise) runs Cargo at the head of
a process group of its own and stops that group at 6 hours and at its own SIGTERM, SIGINT or SIGHUP. The kernel
sends the supervisor SIGTERM when the tool's process ends (`ended_with_parent` of `compiled.rs`), so a signal that
ends the tool, SIGKILL among them, reaches the supervisor as SIGTERM. A supervisor that acts on it stops Cargo and
the compiler; the delivery alone proves no end of the build. The tool reads Cargo's standard error for one compiler line of the
library's test target that sets the codegen units once, to 1, and for one `Executable` line, stages that
executable in INTO through `cp`, lists its cases, runs the kind's probe on the staged file, compares the
staged file's SHA-256 with the executable's and publishes the staged file by a hard link that replaces
nothing. A pass prints one line on standard output and exits 0: the copy's path, `sha256` and the digest,
`codegen-units=1`, and the line of `rustc --version`. A refusal is one line `baseline-executor: <words>`
on standard error and exit 1, behind the last 40 lines of the build's log for a failed build and behind
the probe's output for a failed probe. A command line of another form, another kind's name among them,
prints the usage line on standard error and exits 2, and a standard stream that takes no line gives exit
120. The tool runs on Linux; on another system it exits 2 with
`baseline-executor: error: the run needs Linux`.

Each child of the tool starts with `PATH` and `HOME` as the caller holds them, `CARGO_HOME`,
`RUSTUP_HOME` and `SPDK_PKG_CONFIG_PATH` where the caller holds them (`KEPT` of `environment.rs`: the
homes of Cargo and of the toolchains and the metadata directory of a native install that stand
elsewhere than under `HOME` and at `/usr/local/lib/pkgconfig`), `TMPDIR` as the caller
holds it or `/tmp`, `LANG=C.UTF-8`, `GIT_NO_REPLACE_OBJECTS=1`, `GIT_OPTIONAL_LOCKS=0`, so a status
read writes no index, and ten variables that keep a Git child from the system's configuration, the
configuration under the caller's home, the system's attributes file, the attributes file and the
excludes file under the
caller's home, and from the hooks of a hooks' directory
(`GIT_CONFIG_NOSYSTEM=1`, `GIT_CONFIG_GLOBAL=/dev/null`, `GIT_ATTR_NOSYSTEM=1`, and three configuration
values, `core.attributesFile=/dev/null`, `core.hooksPath=/dev/null` and `core.excludesFile=/dev/null`,
as `GIT_CONFIG_COUNT=3` with
`GIT_CONFIG_KEY_0`, `GIT_CONFIG_VALUE_0`, `GIT_CONFIG_KEY_1`, `GIT_CONFIG_VALUE_1`, `GIT_CONFIG_KEY_2`
and `GIT_CONFIG_VALUE_2`),
and the build's Cargo with the tick's variable beside them (`children`, `UNLOCKED`, `GIT_APART` and
`TICK` of `environment.rs`); no other variable of the caller's reaches a child. Git reads the newest of
those settings from its release 2.32 on and ignores one it does not know with no word, so behind its
refusals of the caller's variables and ahead of its first read of the repository the tool reads
`git version` in the children's environment and refuses a Git older than 2.32 and a version it cannot
read (`supported` and `GIT_FLOOR` of `environment.rs`). The settings bind every Git the tool starts
behind that check. Two probes run ahead of it with the caller's home, the listing of Git's local
variables and `git version`: under a Git older than 2.32 those two read the caller's Git
configuration, and the tool then refuses and builds nothing. The checkout's own configuration,
attributes and exclude rules are read as they stand, a filter that converts a tracked file among them,
and the recipe states what of them is the
operator's. The test selector's check (`bash scripts/tool.sh select-tests check`) holds the tracked
files that name the tick's variable to its places: it admits each file of this tool's directory beside the
seam, the measurement cell's directory, the registry, the lane script's clearing lines and their texts,
and it reports `environment.rs` of this directory where that file no longer names the variable, since a
tool that stopped setting it would build a baseline's executor at the test build's tick. The tool finds
`git`, `cargo`, `rustc` and `cp` on that `PATH`, bounds the build by the supervisor's 6 hours and no other child by a time
limit and gives each Git its directory by `-C`, so the caller's working directory decides nothing. It
holds no descriptor of the staged file that is open for writing, so its start of that file meets no
`ETXTBSY` from this process, in a test process of several threads as well.

The cases of `cargo test -p kestrike-tools --lib -- tools::baseline_executor::` run the tool's core,
`built` of `executor.rs`, which takes a kind's constants as a value, over a scratch checkout of two
commits with stand-ins for Cargo, the compiler and the built executable on the children's `PATH`: a pass
with its line, its copy and its start tree, what the build's Cargo is started with, each refusal ahead of
the first write, the refusal of a Git older than 2.32 and of a version that cannot be read among them,
with a stand-in Git that prints the version and hands every other command to the host's Git, the four checks of the overlay, an ignored file among them, a link at a file's path whose target holds the
file's bytes, the refusal ahead of the overlay's first write of a start tree with an entry at the
module's path, a link above it, a directory above it that cannot be read, a root that is a link, or a
file of test modules that is a link or has a second name, over a worktree the case made and
prepared, the start tree's making with
no hook run and with no configuration and no attributes file under the caller's home read, the tool's reads of a stale index entry with
no hook run and no index of the checkout written, the reader of the compiler's line and the
reader of the executable's line over tables, each refusal of the build and of the staged file with no
staged file left, and the publication over a name that stands. The cases need `git`, `cp`, `sh`, `env`,
`cat`, `mkdir`, `kill` and
`chmod` of the host, and an `env` that takes `--default-signal` (GNU coreutils 8.31 or later). The cases of `cargo test -p kestrike-tools --test tools -- baseline_executor::` start
the built tool for its usage fault and for each refusal that needs neither the start commit nor a build,
the refusal of a Cargo configuration file above TREE among them.
Two more of them start the test executable again and no tool: one holds that the fixture's Git starts
from a cleared environment, so an inherited `GIT_INDEX_FILE` reaches none of its commands, and one that
the started process takes its part by its parent's token and not by the variable alone.
No case starts a real Cargo or builds the start commit: the built tool's one kind names a start commit
that a scratch checkout does not hold, so the kind's real build is a run on a checkout of the repository,
as the recipe gives it. The cases of the tool's core start a stand-in in the supervisor's place, which
records its words and starts the stand-in for Cargo; one of them starts the test executable again,
four times, with SIGINT, SIGHUP and SIGTERM at their default actions, ends that process by each of
SIGINT, SIGHUP, SIGTERM and SIGKILL while its stand-in supervisor runs, and requires the stand-in's
SIGTERM each time. No case
runs the tool's build under the real supervisor. No case holds the refusal of a copy that is not the staged file behind its link,
which needs a second writer of INTO, or the refusal of an INTO that takes no hard link.

## The tool start-form-overlays

```sh
bash scripts/tool.sh start-form-overlays
```

The tool compiles each overlay of the tree over its start commit. Two directories of the tree are built
a second time, for the executor that a baseline is measured with: laid over an old start commit, with one
file exchanged for its start form. A file of such a directory that names an item the start commit lacks
compiles in the tree of `HEAD` and passes every other check, so a writer runs this tool before a push
that changes a path the two rows of [Rules held twice](#rules-held-twice) name for it: the cell's
directory, the module `io2`, a file laid beside either, the root `Cargo.lock`, or a file of this tool or
of the tool `baseline-executor`. It takes no argument. No hook row and no hosted lane starts it, so it
holds only where someone runs it.

The table of `crates/kestrike-tools/src/tools/start_form_overlays/table.rs` holds two rows, and each
compiles the library's test target of the package `kestrike`:

| Row | Directory of `HEAD` | Start commit | Exchanged file | Laid beside it |
| --- | --- | --- | --- | --- |
| `cell` | `crates/kestrike/src/storage/device/spdk/hardware_tests/cell/` | `a6887b8829ef52ac6262eb9e3ec8a1675a2bddf3` | `binding_start.rs` over `binding.rs` | the line `mod cell;` ahead of `mod warm_cycle;`; `warmed.patch` and `tick.patch`, applied; `tape.jsonl`, `samples.jsonl` and `workload.json` of `crates/kestrike-tools/tests/measure/`; `HEAD`'s `Cargo.lock`, which Cargo adapts once |
| `io2` | `crates/kestrike/src/storage/device/spdk/hardware_tests/io2/` | `430275f9df4520fac3c0244232bde336efae994f` | `cell_form.start.rs` over `cell_form.rs` | the line `mod io2;` behind `mod gated;` |

The row `cell` holds its constants beside the cell's recipe, and the row `io2` is the kind's own `IO2` of
the tool `baseline-executor`; the two rows of [Rules held twice](#rules-held-twice) state each pair.
For each row in turn the tool makes a directory `kestrike-start-form-` and eight drawn letters, of mode
0700, under `TMPDIR`, and the start tree inside it as a worktree of the checkout at the row's
start commit. It lays the row through `laid` of
`crates/kestrike-tools/src/tools/baseline_executor/overlay.rs`, the function
[the tool baseline-executor](#the-tool-baseline-executor) lays through: each laid file from `HEAD`'s
blob, the start form over the exchanged file, the patches, each held to its digest ahead of the one
`git apply`, the module's line, and the four checks of the
tree. The lay refuses a path the row declares at which `HEAD` holds no file, by that path's name
and ahead of its first write: a laid path, which a file at it or below it meets by whole members of
the path, either name of the exchanged file, and a patch. It refuses as well a link among the
directories above a file it rewrites where it stands, the file of test modules and each file a
patch changes, as `PATH is a link in the start tree`: its read of such a file by the file's own
name would follow that link. It then reads the Cargo configuration in effect in the start tree, through `merged_under` of
[the tool cargo-config](#the-tool-cargo-config), and gives the row no verdict where `build.target`
names another platform than the host's own: such a build compiles neither overlay. The host's own
platform is the `host: ` line of `cargo -vV`, which the tool asks for only where a target is
configured; the text `host-tuple` names it as well, and a list names it where it holds a member and
each member does. An empty list is refused in words of its own, since Cargo compiles no unit under it.
The tool passes no `--target` itself, so a configured target of the host's own is built as Cargo
builds it. It then readies the native install's record and, for the row `cell`, the lock, and starts its own
image as `lane-supervise --drain 30m cargo check --locked -p kestrike --lib --profile test
--message-format=json --config profile.test.debug-assertions=true` in the start tree, and, behind a
pass that compiled, once more with `--config profile.test.debug-assertions=false`, in the same target
directory and with message files of its own. A row compiles where both passes do: the measured
executable is a release build, and a laid line that names an item compiled under debug assertions
alone passes the first and fails the second. The limit of 30 minutes is each pass's. Each Cargo start of a row, the read of the configuration,
`cargo -vV`, `cargo metadata` for the lock and
the check, runs with `CARGO_TARGET_DIR` and `CARGO_BUILD_BUILD_DIR` at the tree's own `target` and
`CARGO_RESOLVER_LOCKFILE_PATH` at the tree's own `Cargo.lock`, as the cell's recipe exports the three
for its builds. The tool reads
Cargo's JSON messages and no word of Cargo's text, and a row whose messages it could not read gets no
verdict, whatever the build's exit. Each child of a row starts in the environment that
`environment.rs` of the tool `baseline-executor` builds, with its refusals of a build variable of the
caller's and of a Git older than 2.32: each Git, each start of Cargo, the digest scripts, and the
three queries of the install, which the tool's own image answers as `native-install answer`, so
`pkg-config` takes no other variable of the caller's.

One line a row goes to standard output, in the table's order, and each notice to standard error:

| End | Line | Exit |
| --- | --- | --- |
| Each row compiles, in both passes | `ROW: compiles over START` | 0 |
| An error in a laid file, one line for each | `ROW: FILE:LINE: ERROR`, with `FILE` as `HEAD` names it: an error in the start tree's `binding.rs` reads `binding_start.rs`, and one in its `cell_form.rs` reads `cell_form.start.rs` | 1 |
| The start commit is absent, as in a clone of depth 1 | `ROW: no verdict: the start commit START is not in this checkout` | 3 |
| No record of the start tree holds the install's header digest by `HEAD`'s rule, that digest reads differently at its second take, or the install's metadata does not read | `ROW: no verdict: no native install that HEAD's rule takes at DIR: REASON` | 3 |
| An error in a file that is not laid | `ROW: no verdict: an error outside the laid files: FILE:LINE: ERROR`, or `ROW: no verdict: an error with no place: ERROR` | 3 |
| A pass of the build passed its limit | `ROW: no verdict: the build passed its limit of 30m`, behind a line for each error the compiler had reported by then; an error in a laid file among them makes the row broken | 3, or 1 |
| The build failed with no compiler error | `ROW: no verdict: the build failed with no compiler error, Cargo's exit N`, behind the last 40 lines of Cargo's standard error | 3 |
| The build's messages do not read | `ROW: no verdict: PATH: KIND`, with `PATH` the row's `messages.json`, or `messages.unasserted.json` for the second pass, and `KIND` the read's error, whatever the build's exit; the limit's line follows it where the build passed its limit | 3 |
| The Cargo configuration in effect for the start tree sets `build.target` to another platform than the host's | `ROW: no verdict: the Cargo configuration in effect for the start tree sets build.target to another platform than this host's, HOST`, with `HOST` the host's triple | 3 |
| It sets `build.target` to a list with no member | `ROW: no verdict: the Cargo configuration in effect for the start tree sets build.target to an empty list, which names no platform, so Cargo compiles no unit` | 3 |
| Cargo adds or moves a package in the lock it adapts | `ROW: no verdict: Cargo adds or moves the package NAME VERSION in the lock it adapts from HEAD's` | 3 |
| A lock, `HEAD`'s or the one Cargo adapts, opens a table that is none of `[[package]]`, `[metadata]` and `[[patch.unused]]` | `ROW: no verdict: LOCK: line N opens the table TEXT, which is none of [[package]], [metadata] and [[patch.unused]]`, with `LOCK` as `HEAD's Cargo.lock` or `the lock Cargo adapts from HEAD's` | 3 |
| Such a lock holds no package | `ROW: no verdict: LOCK holds no package` | 3 |
| The lay's own refusal | `ROW: no verdict: the lay failed: WORDS` | 3 |
| A change under a path the row reads is not committed | `ROW: no verdict: PATH is changed and not committed` | 3 |
| A file under such a path carries an index mark, assume-unchanged or skip-worktree | `ROW: no verdict: PATH carries an index mark, so its working file is not compared` | 3 |
| Another refusal of a row's step: a Git read that fails or warns, a Cargo configuration or a host's platform that does not read, a Cargo that does not adapt the lock, a supervisor that does not start | `ROW: no verdict: WORDS` | 3 |
| A refusal ahead of every row | `start-form-overlays: no verdict: WORDS` | 3 |
| An argument | `usage: start-form-overlays` on standard error | 2 |
| A recorded SIGINT, SIGTERM or SIGHUP | `start-form-overlays: signal N` on standard error | 128 + N |
| A write of a line on standard output fails | `start-form-overlays: standard output takes no line` on standard error | 120 |

`ERROR` is `error[CODE]: MESSAGE`, or `error: MESSAGE` where the compiler gives no code. A row's line
stays one line: a character that is no printing one is written escaped. An error's place is one of its
primary spans, or the call site of a macro expansion one of them reports: a laid place of any of them
makes the row broken. The tool brings each path the compiler names to one form ahead of that match:
the start tree's own path goes from its front, and `.` and `..` are taken out by the path's members,
with no read of the disk. So a path that enters a laid directory and leaves it by `..` is outside the
laid files, a laid file behind `./` or behind the tree's path is laid, and a row's line prints the
path inside the tree. A path outside the start tree keeps the compiler's words.
Exit 1 goes ahead of exit 3: a run with one broken row and one row without a verdict prints both rows'
lines and exits 1. A row with an error in a laid file and one outside prints both lines and counts as
broken. A recorded signal goes ahead of both, and of exit 120. A standard output that is closed when the
tool starts takes each line and discards it, so the rows' own exit stands. The tool runs on Linux; on
another system it exits 2 with `start-form-overlays: error: the run needs Linux`.

What the tool asks of the host:

- Both start commits in the checkout. A clone that lacks one gives that row no verdict.
- A native install whose headers `HEAD`'s header-digest rule matches to a record of the start tree,
  named by `SPDK_PKG_CONFIG_PATH` or at
  `/usr/local/lib/pkgconfig`. The build script of a start tree compares the raw digest of the install's
  headers with its install record, where `HEAD`'s takes the digest with the install's prefix replaced
  by the record's. So the tool takes the digest by `HEAD`'s rule (`HEAD`'s
  `crates/spdk-sys/native/header-digest.sh`, with the prefix that `record_prefix` of the tool
  `native-install` reads from a record's target line) against each record of the start tree. For a
  record whose digest that is, it states the raw digest, taken by the start tree's own script, in the
  scratch tree's record and says so in one line on standard error; it rewrites a record only where
  its entry is a regular file with one name. It takes each digest by the rule first, then the raw
  digest, and then once more each digest by the rule that a record matched, and it writes no record
  ahead of that second take: two takes that differ give the row no verdict, since the install changed
  while the tool read it. An install that is replaced and put back between the two takes is not seen.
  With no such record the row gets no
  verdict. The start tree's script then selects its record itself and keeps each other check. The tool
  applies that one rule of `HEAD`'s and nothing more of `HEAD`'s selection of an install.
- Git 2.32 or later, `cargo`, `bash`, `pkg-config`, a C compiler, `ar` and `nm` on `PATH`: the last four
  are what the build script of `spdk-sys` starts.
- A private scratch directory, named by `TMPDIR` as an absolute path with no brace in it. A plain
  `/tmp` is refused, and with it a `TMPDIR` that is unset or empty, which names `/tmp`. The tool
  holds the directory to two rules ahead of
  every row. `scratch_refusal` of the pre-push checks admits a directory in which no other account can
  rename or replace the directory the tool makes. `foreign_toolchain_paths` of
  `crates/kestrike-tools/src/ownership.rs`, the rule of the crate's other worktree runners, refuses a
  directory, among the scratch directory and those above it, that an account other than the
  operator's and root owns or that its group or others can write, a sticky one included, and a Cargo
  or rustup configuration entry there that another account owns or can write, root's among them:
  Cargo and rustup read their configuration from each directory above the start tree, so such an
  account could name the program the build starts. The tool reads that rule first and prints its line,
  which asks for a private `TMPDIR`: the scratch rule's own advice for a directory that others can
  write names the sticky bit, which this tool does not admit, and a directory that the first rule
  admits gives the scratch rule no such directory to advise on. The rules say what stood when they
  read.
- Memory for one compile of the kernel crate's library test target at a time, and the disk of one
  row's two passes, which share one build directory: the tool builds its rows in turn, and each row's build directory goes with its tree.

The tool reads `HEAD`'s blobs and no working file, but for the digest script and the files beside it
under `crates/spdk-sys/native/`, which it holds to `HEAD` by the same read. A change that is not
committed, or a file that Git's status lists as not tracked, under a laid path, at `Cargo.lock` for the
row `cell` or under `crates/spdk-sys/native/`
gives its row no verdict ahead of the worktree, and so does a file there that carries an index mark,
so no pass is read for bytes no build read. A file that an ignore rule covers is not listed and not
laid. The two reads take each path as UTF-8, so a tracked name under such a path that is no UTF-8,
a name beside the digest script among them, gives the rows that read it no verdict.

The row's directory goes on every way out of the row but one, a refusal and a recorded signal included: the
worktree through `git worktree remove --force --force`, then the directory with Cargo's messages, its
log and the build directory. A directory that cannot be removed is named on standard error as
`start-form-overlays: TREE stays: WORDS`, and a run that would exit 0 then exits 3. A directory that
is removed behind a removal of the worktree that Git did not confirm, by a refusal or by a Git that
did not start, is named as
`start-form-overlays: TREE is removed, but Git did not confirm the removal of its worktree, so Git's record of the worktree may remain: WORDS`,
with Git's words in `WORDS` on one line, and a run that would exit 0 then exits 3 as well. The tool
reads no record of Git's behind that removal. Where `git worktree list --porcelain` in the checkout
still lists `TREE`, `git worktree remove --force --force TREE` there clears that entry. The supervisor's
end confirms that it cleared the build's process group, but for three ends: its exit 125, a signal that
ended the supervisor itself, and a wait for it that failed behind its start. Behind one of those the
tool makes the same removal and then says on standard error
`start-form-overlays: TREE: the build's stop is not confirmed (WORDS), so a process of it can still run and write there`,
with the end in `WORDS`; where the directory stays as well, the two are one line,
`start-form-overlays: TREE stays: WORDS; the build's stop is not confirmed (WORDS), so a process of it can still run and write there`,
and where the directory is removed behind a removal that Git did not confirm, the line of that
removal stands in the same place, ahead of `; the build's stop is not confirmed`.
The tool stops no such process, and the exit stays the row's own: 3, 1, or 128 plus the number behind
a recorded signal. Behind a recorded signal the tool sends the supervisor SIGTERM once and looks for
its end for 45 seconds, the supervisor's own grace and reap and 5 seconds. A supervisor that has not
ended by then, or that the signal could not be sent to, is left as it stands: the tool sends it no
SIGKILL, since the build runs in a session of its own and would go on with nothing to stop it. On
that one way out the tool removes nothing and says
`start-form-overlays: TREE stays: the build's stop is not confirmed (its supervisor, process PID, did not end within 45 s of SIGTERM), so a process of it can still run and write there`,
or, for a signal that was not sent, the same line with `its supervisor, process PID, was sent no
SIGTERM: KIND` between the brackets, and then exits with 128 plus the signal's number. The
supervisor starts with SIGTERM at its default action, so a tool that was started with SIGTERM
ignored still stops its build at SIGINT and SIGHUP, and its supervisor takes the SIGTERM the kernel
sends it when the tool's process ends. The tool reads the record of signals behind the lay and behind
each step ahead of the build, the reads of the Cargo configuration and of the host, the install's
reads and the lock, and starts nothing further behind a signal. A child of such a step, a read of
Cargo's, a digest script, a query of the install or `cargo metadata`, is ended by SIGKILL at a recorded signal and reaped
ahead of the removal; a process that an ended child started is not waited for. The lay's Git calls,
and the Git read of `HEAD`'s lock, run to their end. A SIGKILL of the tool takes none of this way out: the
directory stays, and the kernel sends the supervisor SIGTERM when the tool's process ends. That
signal's delivery is no confirmed stop. A supervisor that answers it stops the build's process group,
as at a recorded signal. One that did not answer the tool's own SIGTERM, which is the case of a tool
that hangs behind a recorded signal, is sent the same signal again, and Cargo and the compiler can run
on and write in the tree. Ahead of the build a SIGKILL of the tool leaves the directory and the
worktree, a Git of the lay, which runs to its end, and the child of the step in hand, which nothing
stops: `cargo metadata` can wait on a registry for minutes and write `Cargo.lock` in the tree that
stays. So behind a SIGKILL of the tool, first end each process of the build that
still runs, the supervisor, Cargo, the compiler, a build script and a child of a step ahead of the build among them, then remove the tree with
`git worktree remove --force --force <TMPDIR>/kestrike-start-form-<letters>/tree` in the checkout, and
then the directory `<TMPDIR>/kestrike-start-form-<letters>` itself.

What a pass does not show:

- It runs no case. `cargo check` of the library's test target generates no code for that target and links
  no test executable, so an error that only code generation or the link gives passes it.
- It holds no flag of a measured executable. The tool takes no refusal of a Cargo configuration file
  outside the start tree, as the tool `baseline-executor` does: it reads the operator's own Cargo
  configuration as it stands, but for the three places it names itself and for a `build.target` of
  another platform than the host's, which it refuses.
- It compiles for the host's platform alone. It compares the configured target's text with the host's
  triple and reads no target file, and it reads the configuration once, ahead of the build: a file that
  changes between that read and the build is not seen.
- It reads a lock by its lines, as Cargo writes one: a package is a table `[[package]]` with its name,
  version, source and checksum each on a line of its own. A package stated in a form that is no table
  header, as an inline array, is compared with nothing; Cargo writes no such form.
- It compiles each row twice at the check depth of the test profile, with debug assertions on and
  then off, where the measured executable is a release build. The second pass reads each line that
  `cfg(not(debug_assertions))` keeps and misses each item that stands under `cfg(debug_assertions)`
  alone, as the release build does. It takes no other setting of the release profile and generates
  no code: an error that only the release build's optimisation, its link or another `cfg` gives
  passes both.
- It judges `HEAD`, and only where someone runs it.
- It resolves no link of a path the compiler names: a laid file that a message names through a link
  inside the start tree is read by the name the compiler wrote.
- Four more start forms stand under the hardware tests and have no row:
  `crates/kestrike/src/storage/device/spdk/hardware_tests/io2_duties/host_form.start.rs`,
  `crates/kestrike/src/storage/device/spdk/hardware_tests/io2_ceiling/cell_form.start.rs` and
  `crates/kestrike/src/storage/device/spdk/hardware_tests/io2_journal/mod.start.rs`, whose lays
  over the start commit of `io2` no tool makes, and
  `crates/kestrike/src/storage/device/spdk/hardware_tests/io2_journal/volume_form.start.rs`, whose lay
  does not build. A case of the tool's directory walks the hardware tests for files named `*start.rs`
  and holds each to a row or to one of those four paths.

The cases of `cargo test -p kestrike-tools --lib -- tools::start_form_overlays::` run the tool's core,
`checked` of `check.rs`, which takes its rows as a value, over a scratch checkout of two commits with
stand-ins for Cargo and for the supervisor: a pass with what the build is started with, in its two
passes, and what the
start tree holds, a start commit the checkout lacks, each cause of no verdict of a failed build and a
limit behind an error, an error of the second pass alone, of the first alone and a row that passes
both, messages that were not read behind a failed build, behind a good one and at the
limit, a
change that is not committed, an index mark and a status that Git warned beside, the exchanged file's
name at `HEAD`, a macro's call site and two primary spans beside a row
with no verdict in both orders, a path that leaves a laid directory by `..`, a laid file behind `./`
and behind the start tree's path, at a primary span and at a call site, and a path led out of the
tree, a configured target of another platform, of the host's own and in a
list, a configuration and a host that do not read, the lock, a lock with an unknown table or with no
package and the two tables that add no package, each refused lay, a declared path that `HEAD` lacks, a link
above a file that a patch changes, over a start commit of the case's own that tracks the link, each scratch directory the tool refuses, a
recorded signal and a refused line of a passing run, a stop of the build that the supervisor's end does
not confirm, by its exit 125, by a signal that ended it and behind a recorded signal, with a directory
that stays beside it, a directory that is removed behind a removal of the worktree that a stand-in
for Git refuses, alone and beside such a stop, with the entry that Git still lists and the command
that clears it, and what each end of the supervisor confirms, a supervisor that takes no SIGTERM,
which the tool leaves at its bound with the tree, and a tool started with SIGTERM ignored, whose
supervisor still takes the tool's SIGTERM, a signal ahead of the build, during `cargo metadata` and
during the read of the configuration, behind which no further step starts, the table against the cell's recipe, the walk
for start forms, and SIGINT, SIGHUP, SIGTERM and SIGKILL sent to a second process of the test
executable while its stand-in supervisor runs. The stand-in answers SIGTERM by ending, so behind
SIGKILL the case holds the signal's delivery and no stop of a build. The fixtures stand beside the test executable, in the
build's own directory, since the tool refuses a scratch directory below a shared one; on a host that
refuses that directory as well, each case holds the one line ahead of every row, prints a line that
opens with `skipped:` and names the premise, and fails where `KESTRIKE_REQUIRE_BODY` requires its
body. The cases of
`cargo test -p kestrike-tools --test tools -- start_form_overlays::` start the built tool for its usage
line, for a checkout that holds neither start commit and for a standard output that refuses the rows'
lines. One case calls the tool's digest step with the three answers of `pkg-config` as values and two
scripts in the place of the digest scripts: it holds the order of the takes, the refusal of two takes
that differ, and that no record is written ahead of the second take. One case runs the tool's core
in a second process of the test executable whose own environment holds `PKG_CONFIG_SYSROOT_DIR`,
over a row with an install and a stand-in for `pkg-config`: the three queries reach the stand-in with
that variable absent, and a query it refuses gives the row's line with the reader's refusal. The
fixture's image hands the word `native-install answer` to the test executable, which runs the word
as the tool's image does. No
case builds a start form or reads a real install's metadata: the two rows' real builds are runs on a checkout of
the repository.

## The tool record-places

```sh
bash scripts/tool.sh record-places pinned
bash scripts/tool.sh record-places moved
```

The tool holds the quotations of `docs/durability-guarantees.md` and `docs/storage-assumptions.md` to
the files they cite. A record names a path in a code span and words of that path in quotation marks,
and names once the commit its places were read at. `pinned` reads each quotation where the record's
head says its citation resolves: a quotation of `docs/DECISIONS.md` or of the other record in
the working tree, and each other quotation in the tree of the record's commit, from Git's object
store with replacement objects, a local graft file and lazy fetches off. `pinned` reads commits of the project's
history: it lists the tree of each commit a record names, holds the listing to the form and the
order Git writes, and has Git look up each cited path that the listing holds as a file, so a
path at which the look-up
fails or names another object has no verdict. `moved` reads every quotation in the working tree
and reports each one that stands on no line of its path there. A quotation behind its own record's
path is a fault of both readings, the cell word `not stated` aside, which is counted as a cell.
`bash scripts/tool.sh record-places -h` states the
form of a record, the report's lines, the exit statuses and what a pass leaves unchecked.

The tool holds the two records and one cited file at a time, each of at most 134,217,728 bytes. A
reading keeps at most 1,048,576 line numbers for all its quotations together and at most 16,777,216
bytes of report lines above the count lines, each line feed uncounted, and has no verdict, exit 2,
past either. A
path of the working tree names no file where a part of it reads `.git` in letters of either case
once its trailing dots are taken off. A reading holds for a tree that no other process changes
while it runs.

The case `record_places::the_checkout_s_two_records_pass_pinned`, a case of the test target `tools`
that is itself compiled on Linux alone, starts
`pinned` on the checkout, so the `workspace` job's suite, whose checkout holds the full history, fails
a record whose quotation is absent where the record reads it, once that job's workflow is enabled. Until
then the case runs where an author or a landing check runs that test target. On a host that is not
Linux the test target holds no such case and the launcher runs no tool, so an author there runs
both readings on a Linux host on the same tree. The case needs the record's commit in
the checkout's object store and fails in a clone that lacks it. No hook row and no lane starts
`moved`. A change to a quoted line of `docs/DECISIONS.md` or of the other record fails `pinned`,
which reads those quotations in the working tree, once the quoted words stand on no line of that
file. A change to any other quoted line passes every check, and `moved` reports it once the quoted
words stand on no line of its file.

After a change to a record, run both readings. Where `moved` reports a place, read the place and its
row, and bring the row to the tree's words. Then name in the record a commit whose tree holds every
word the record quotes outside `docs/DECISIONS.md` and the two records, and run `pinned`. A commit of
the change's own branch is such a commit once it holds the cited files' change, and it stays in
`main`'s history where the change lands as a merge commit, as the decision under "Landing" in
`docs/DECISIONS.md` has it.

Where a record's commit moves from one commit to another, read again each row that cites a path
whose text differs between the two commits: read in the new commit whether the item the row names
still holds the lines it quotes. At the checkout's top,
`env -u GIT_DIFF_OPTS git --no-replace-objects diff --no-ext-diff --no-textconv --text -U3 OLD NEW -- PATH`
prints the changed lines of a cited path with three lines on either side, from the objects `pinned`
reads, where `PATH` is the row's path as written. Where a line a row quotes stands in a hunk,
changed or as context, read also whether two quotations side by side are still consecutive lines.
Both readings compare the quoted words alone
and read no item around a line, so a quoted line that now stands under an item of another name, and
two quotations side by side whose lines are no longer consecutive, pass `pinned` and `moved`. This
step is their check for the quotations read at the record's commit. A quotation of
`docs/DECISIONS.md` or of the other record is read in the working tree, so a moved commit changes
nothing of it: after an edit of that file, read again each row that quotes a line in or beside the
edit.

## The tool workload-inputs

```sh
bash scripts/tool.sh workload-inputs verification/measurement/targets/workload-KIND.json
bash scripts/tool.sh workload-inputs --commit COMMIT verification/measurement/targets/workload-KIND.json
```

The tool checks each row of a workload file's `inputs`: the SHA-256 of the file at the row's `path`
against the row's `sha256`. The first form reads the working tree of the checkout it is started
for. The second reads the workload file and each row's file from the tree of the commit `COMMIT`,
a full object id, through one listing of that tree and one read of each blob, and reads no file
of the working tree. It prints nothing and exits 0 where every row holds, prints one line for each
row whose file holds another digest or is absent and exits 1, and exits 2 with one line on
standard error for a top that is no directory, a workload file or a row it refuses and a file
whose read fails. The second form also exits 2 for a listed object that Git states as no blob and
for a path that Git's own lookup in the commit does not give the listed object for. A usage fault
exits 2 with the whole usage text on standard error, which states
the form of a row, the two lines and the bounds.

A seal takes its rows at the commit it is made from, so a seal is checked with `--commit` and that
commit: a pass of the first form holds for the working tree and shows nothing of a commit. Between
two seals a change to a file that a row names leaves that row off its file until the rows are
stated again, and no lane and no hook row starts the tool. The cases
of `tools::workload_inputs::tests` and of `workload_inputs` in the test target `tools` run it over
trees and repositories they make, and none runs it over the checkout's own workload files.

## The tool cargo-config

```sh
bash scripts/tool.sh cargo-config record --directory DIR --output FILE [--toolchain NAME]
bash scripts/tool.sh cargo-config check --directory DIR [--toolchain NAME] [--assigned NAME]...
```

The Kani, GenMC, `quint`, Miri and sweep lanes read Cargo's merged configuration through this tool, so
no lane writes what `cargo config get` prints. Both words start
`cargo [+NAME] -Zunstable-options config get --format json` in `DIR`, with `RUSTC_BOOTSTRAP=1` set for
that child and the null device as its standard error, and read its standard output in the tool's own
process: `printed` of `crates/kestrike-tools/src/tools/cargo_config/merged.rs` gives Cargo 60 seconds to
exit and to end that output, and takes at most 1 MiB of it. An output past either bound ends the tool
with exit 1 and one line. A Cargo that still runs at the 60 seconds gets SIGKILL and 10 seconds to be
reaped; behind that reap the output has up to 10 seconds more to end; where that reap does not come, the
line ends with
`it stayed unreaped for 10 seconds after SIGKILL`. The tool `weaken-orderings` gives the Cargo it starts
in its copy to the same `printed` and records the projection in its own evidence directory. The
configuration holds every value Cargo merged from the files above `DIR` and under `CARGO_HOME`, a
registry token and a proxy URL with credentials included, and Cargo's standard error lists the
`CARGO_*` variables with their values. The tool writes none of it: a Cargo that fails ends the tool with
exit 1 and one line that holds `DIR` and Cargo's exit code or signal. The tool runs on Linux; on another
system it exits 2 with `cargo-config: error: the run needs Linux`.

`record` writes the projection of the configuration to `FILE` as one line of JSON with sorted keys and
prints nothing at exit 0. The projection is `projected` of
`crates/kestrike-tools/src/genmc/configuration.rs`: the members and keys that the lanes' rules read,
each with `null` in the place of its value, and the repository's aarch64 LSE `target` table where the
configuration holds exactly that table. Of `alias` it keeps the names `kani` and `miri`, each an alias
that Cargo runs in place of a subcommand a lane starts. `shaping` of that file names the same entries for a
configuration and for its projection, so `judge-genmc config`, the GenMC and Kani judgments and the
receipt verifier read `cargo-config.json` by the rule they held. `FILE` is written through
`hit_gate::write_receipt`: an entry at `FILE` that is no regular file, a link included, ends the tool
and stays as it is.

`check` writes nothing. It exits 1 with one line, `cargo-config: the environment sets <names>, ...`, for
each variable of its environment that `shapes_as_variable` of the same file matches and no `--assigned`
names, and starts no Cargo then. Otherwise it exits 1 with `cargo-config: the cargo configuration sets
<entries>` for each entry `shaping` names in the projection, for every other `[env]` name and for
`alias.miri`, and 0 with nothing printed where it finds none of them. A name that holds a quote, a backslash or a nonprintable code
point stands in either line as Python's `repr` writes it. `--assigned NAME` names a variable the caller assigned itself
ahead of the start; a name that `shapes_as_variable` does not match is a usage fault. The `quint` lane
names its two profile variables and `CARGO_TARGET_DIR`. The Miri and sweep lanes start `check` in the
checkout's top with `--toolchain` as the pinned nightly, ahead of `cargo miri setup`, and name
`CARGO_ENCODED_RUSTFLAGS` and `CARGO_TARGET_DIR`, the two shaping variables they export: a configuration
file that sets a target's runner, `alias.miri` or an `[env]` name such as `MIRIFLAGS` ends either lane
before the interpreter is set up. A command line of another form exits 2 with the
usage.

The cases of `crates/kestrike-tools/tests/cargo_config.rs` run the built binary over a stand-in `cargo`,
two cases over the host's Cargo with a configuration file above the directory and a scratch
`CARGO_HOME`, and one case the tool's `answer` under a limit of 2 seconds over a stand-in that stalls.
The cases of `crates/kestrike-tools/src/tools/cargo_config/merged_tests.rs` hold the read to its limit
and to the grace behind SIGKILL, over a scripted child and over a child of the host. The lane's cases hold the lanes to the tool: the stand-in `cargo` of
`crates/kestrike-tools/tests/rust_lane/mod.rs` prints `STUB_CARGO_CONFIG`, or the file
`STUB_CARGO_CONFIG_FILE` names, and writes `STUB_CARGO_NOTE` to standard error. One case of
`crates/kestrike-tools/tests/rust_lane_miri.rs` gives the Miri lane's `check` the host's Cargo over a
configuration file alone in a scratch `CARGO_HOME`. The cases of
`crates/kestrike-tools/tests/weaken_orderings/configuration.rs` hold the run of `weaken-orderings` to the
projection and to a refusal with none of Cargo's output.

## The measurement road

A measurement leads from a workload file to a judged run of one cell, to the figure of a host and to a judged pair. The
table lists each tool that the launcher lists under `measure-` and the cell's binary
`kestrike-measure`, in one reading order, with what each reads and writes. The usage
text of each `measure-` tool names the tool before it and the tool behind it on this road.

| Step | Tool | Reads | Writes |
| --- | --- | --- | --- |
| 1 | `measure-tape` | a workload file and a seed | the run's tape; `fio-job` and `fio-shape-job` write the fio job file of the raw mode |
| 2 | `measure-composed` | a composed workload file and a seed; `judge` reads the samples file and the composed file of one composed run; `record` reads those three files and the cell's `cell-record`, and `spells` that record alone | the composed tape; `judge` writes that run's `MEASURE` lines, `record` the run's record, and `spells` the record's `SPELLS`, `SPELL` and `SECOND` lines |
| 3 | `measure-symbols` | the built binary `kestrike-measure` | one line with the binary's SHA-256 and `passed`, or one line for each symbol it refuses |
| 4 | `kestrike-measure` | the cell's `KESTRIKE_CELL_` variables and the workload file; `measure` starts `measure-tape tape` and `measure-judge samples` from the tools binary | the run's samples file `cell-samples`, its `MEASURE` lines and its `RECORD` line |
| 5 | `measure-host` | the state directories of the owners that ran in step on one host, and the workload file; `run` takes drives, their ceilings and the binary `kestrike-measure`, and `share` the series it writes with the records they name | the `HOST` lines of the host, and the `SHARE` lines of a series; `--record` writes the record of either |
| 6 | `measure-trace` | a checkout, the binary `kestrike-measure` and a bound in seconds | a new evidence directory of one run of `kestrike-measure measure` under trace |
| 7 | `measure-judge` | a workload file and a samples file; `fio` and `fio-shape` read an fio output and its receipt | the `MEASURE` lines of a judged run; `fio-run` writes the fio output and its receipt |
| 8 | `measure-raw` | the cell's `KESTRIKE_CELL_` variables; it runs `measure-judge fio-run` and `measure-judge fio`; `sweep`, `point` and `condition` read a drive named by its serial | the record and the `MEASURE` lines of one raw measure of a cell; `sweep`, `point` and `condition` write the record of a raw drive |
| 9 | `measure-raw-pair` | a workload file and the raw samples files of the volume and of the wire; `lines` also reads the reference file | the `MEASURE` lines of the kind's raw pair; `--record` writes its record |
| 10 | `measure-drive` | `plan` reads a workload file; `dry` reads a plan and a tape | the measuring driver's plan; `dry` writes the samples file of a run on the stand-in |
| 11 | `measure-pair` | a workload file and the samples file of the measuring driver or of the hit gate | the `MEASURE` lines of a judged pair; `--record` writes its record |
| 12 | `measure-compare` | the `MEASURE` lines of a judged pair, the benchmark's recorded baseline and the kind's targets file | one `COMPARE` line for each row of the record and one closing `COMPARED` line |

Steps 1 to 4, 6 and 7 give a judged run of one cell, step 5 the figure of a host over several such
runs, step 8 the raw measure of a cell, steps 9 to 11 a judged pair, and step 12 holds a judged pair
against a recorded baseline. On a driven measured run of a
pair the samples file that `measure-pair` reads is written by the cache crate's program
`kestrike-end-to-end` (`crates/kestrike/benches/end_to_end/`, which one bin table of
`crates/kestrike/Cargo.toml` names), which runs the measuring driver over a hosted client; it is no tool
of the launcher, so the table holds no row for it. The hosted client's runtime turns the client's
poll on a thread of its own, so at each phase's bound the program's adapter reads that thread's CPU
time through the handle, from the thread's own CPU-time clock, and it takes the count of that
thread's turns and the longest turn of the phase from one snapshot of the handle's counters, whose
span of turns the phase's opening snapshot began. A bound can wait for a read of the port, and what
the thread runs in that wait is in no phase: an opening bound takes the count from its last
snapshot and reads the clock behind it, and a closing bound reads the clock ahead of its first
snapshot and takes the count and the longest turn from that one, or from the first whose last
counted turn has returned from its call. The phase lines state them: `poll_turns`
and `poll_cpu_us` on each opening and closing line and `poll_longest_us` on each closing line,
each absent where it was not read and never 0 in its place.
[The raw measure tools](#the-raw-measure-tools) states
how to read a `MEASURE` line.

`measure-raw-pair` refuses, for `plan` and for `lines`, a workload file whose `sizes.volume_gib` is
above 95 or whose `rates.requests_per_second` is above 13,900: it prints the member, its value and
the ceiling under the file's path on standard error and exits 1. `measure-drive plan` refuses such
a file with the same sentence and exits 2; `measure-drive dry` reads no workload file.
`measure-pair lines` refuses such a file with the same sentence and exits 1, ahead of its samples
file. `measure-tape tape` still writes a tape for such a workload, and no figure of a pair follows
from it.

## The raw measure tools

`measure-tape`, `measure-judge` and `measure-raw` share the module
`crates/kestrike-tools/src/measure/`. Each tool's usage text, which `--help` prints on standard
output with exit 0, states its inputs, its refusals and its exit codes. A usage fault prints its
cause in one line and the usage lines of its subcommand on standard error, with exit 2. This
section lists the commands and states how to read their lines.

| Command | What it does |
| --- | --- |
| `measure-tape tape` | writes the tape of a workload file and a seed |
| `measure-tape fio-job` | prints the fio job file of the raw mode |
| `measure-tape fio-shape-job` | prints the job file of the raw mode at a shape, with each device named as text |
| `measure-judge samples` | judges a samples file against its workload file and the tape of its seed |
| `measure-judge fio` | judges a raw fio output, which a receipt of form 1 binds to its run |
| `measure-judge fio-run` | starts fio on one device, or with `--shape` and `--devices` on each device that the devices file names, hands fio the names of the descriptors it holds of each device, the job file and the output, and publishes the run's receipt |
| `measure-judge fio-shape` | judges the output of a shape run, which a receipt of form 2 binds to its run |
| `measure-raw` | runs `fio-run` and `fio` as one raw measure of a cell and writes the cell's record |

One refusal of `measure-judge fio-run` removes nothing, where its usage text says that a refusal behind the creates
removes the `.part` name. A staged file that holds a byte or stands past offset 0 when the receipt is written, or
whose offset or attributes are unread, is refused ahead of the write: the `.part` name and the name of `--receipt`
are left as they are, and this refusal looks `--receipt` up nowhere. A handle that takes no seek has no offset to
read, and its length alone is held to 0.

A `MEASURE` line holds `value`, `low` and `high` in one unit, which follows from the target's name:

- milliseconds with three decimals: `hit-latency-p50`, `hit-latency-p90`, `hit-latency-p99`,
  `hit-latency-large-p99`, `fill-latency-p99`, `raw-read-p50`, `raw-read-p90`, `raw-read-p99`,
  `raw-read-large-p99` and `raw-write-p99`;
- seconds with six decimals: `first-recovered-hit` and `refill-time`;
- bytes a second: `hit-throughput`, `fill-throughput`, `raw-read-rate`, `raw-write-rate`,
  `raw-shape-read-rate` and `raw-shape-write-rate`;
- a count of fills: `origin-load`.

A line states a figure. No line and no exit status of these tools states that a target is met:
exit 0 means that the lines were written whole, and `--targets` selects which lines are printed.

`measure-raw` counts the prefill inside `KESTRIKE_CELL_LIMIT_S`. Its admission refuses a limit that
is not above 365 seconds plus the prefill's seconds plus the workload's timed sections, three of
`durations.steady_s` and two of `durations.saturation_s`. The prefill's seconds are one for each
4 GiB of the span, rounded up. A device that takes the prefill's writes more slowly spends the
difference inside the limit as well.

## The raw drive words

`measure-raw` without a word is sized by a workload file and stays the raw side of the sealed rows.
Three words of the same tool are sized by the drive. A sweep, a condition and a point that writes
destroy the data of the drive they name; a point of random reads without `--condition` writes
nothing. `bash scripts/tool.sh measure-raw WORD --help` states its flags, refusals and exit codes.

| Word | What it does |
| --- | --- |
| `measure-raw sweep` | climbs over depth and queues to the plateau of each load and size on one drive, and names what bound each |
| `measure-raw point` | measures one load at one depth and count of queues, at one request size or at a workload's sizes, on one or more drives at the same time |
| `measure-raw condition` | puts one or more drives into a stated condition and measures nothing |

```sh
bash scripts/tool.sh measure-raw point --drive /dev/nvme1n1=SERIAL --condition fresh \
  --span 68719476736 --load random-read --size 4096 --depth 32 --queues 4 --cpus 0-3 \
  --limit-s 900 --fio /usr/bin/fio --record point.json
```

- `--drive PATH=SERIAL` is the mark of a drive that may be destroyed. `lsblk -d -o NAME,SERIAL`
  prints the serial, which NVMe gives to a controller: the command refuses a serial that names no
  one namespace. It serves drives of one path, and it refuses a zoned drive, whose `queue/zoned`
  reads another word than `none`. On the kernel's road it needs read and write access to the
  drive's node, and to read, write and search the record's directory, in which it makes the
  record, and no other right. Its `flock` lies on the node that `--drive` named, so a program that
  takes its lock on another node of the same drive does not see it. On that road fio inherits the
  command's exclusive open of each drive and its lock, so a fio that a killed command left keeps
  the drive held to its own end: a mount and a second command are refused until then.
- `--fio` names fio itself. A stop ends the one process that the command started, and no program
  that a launcher started behind it. The command holds that program open and starts it by the
  descriptor; a rewrite of the file in place is not covered. fio counts the processors online by
  its own C library, and the command by the kernel's list.
- A signal that was ignored when the command started stays ignored, as SIGHUP is under `nohup`.
  `--limit-s` bounds the waits and the runs of fio; the making of the record, its first sync and
  its write stand outside it.
- Read a climb's `ceiling` alone. It is the rate of the rung that a climb ended on, run once more
  behind the doublings that raised nothing. `best_rung` can stand above it, since a drive can serve
  a burst to the first load that asks for more than it holds. A burst that outlasts the repeat still
  reads as the ceiling: `load_ahead_s` of the held rung says how long the load had run.
  `least_in_flight` is the least depth times queues that read within 2 percent of the ceiling behind
  that repeat.
- Each rung writes in order from the head of its queues' parts, whatever the condition. The repeat
  that is a ceiling of a load that writes therefore writes again the blocks that its climb wrote in
  order.
- `ceiling` is null where `bound` reads `unsettled` or `cut`, and the sweep exits 1. `ran_out` says
  what an `unsettled` climb lacked: `processors`, `depth`, `processors and depth` or `repeats`. For
  the two that name processors give the sweep more of them, on device queues of both parities.
  `drive` says that more depth and more queues raised nothing; a limit that the host sets on the
  drive reads the same.
- A climb ends behind one flat doubling of the depth and one of the queues where the doubled count
  stands on device queues of both parities and on a queue more than the doubling ahead of it. Else
  the count doubles again. Two flat doublings one after the other end the climb too, once a further
  queue of the list was tried or where no doubled count stands on one, but not where the whole list
  stands on both parities and on a queue more than the second of them: there it goes on until such a
  count is tried or the processors run out. A list whose queues all have one parity can leave a
  further queue untried. A doubling of the queues is flat where it reads under 2 percent above the
  doubling ahead of it, and the first under 2 percent above the rung that it doubles.
- With `--workload FILE` a sweep adds one climb for each load, of `size` `"workload"`, which draws
  the sizes of that workload; `split` of the record lists them with their percents.
  `payload_bytes_per_s` is then an estimate by the mix asked. On the kernel's road a point at `--rate`
  runs each size as a job of its own on the same processors: `parts` holds the rates and the
  percentiles of each, and the payload follows from what each moved. Figures by size stand where
  the point is split so; one job that draws the sizes has one entry in `parts`. `region_bytes` is
  the least region of the point's jobs where each size has a job of its own. The rates of a rung
  rest on one time, the milliseconds of its longest queue.
- A sweep has no fixed length: it takes the runs of each climb, 12 s each, and the condition ahead of
  each load. Two passes over the whole drive open `preconditioned` and `sustained`, whatever the
  span. Set `--limit-s` with room: a sweep that reaches it keeps its finished climbs and exits 1.
- `--start-at-us`, `--seconds` and `--bytes`, with `--burst-s` and `--burst-bytes`, are of the kernel's road. The
  road through SPDK refuses each by name, and its record has null for `fio_start_us`.
- `--seconds` or `--bytes` gives a point the length of another run that it is compared with, with no warm-up, and
  `--burst-s` or `--burst-bytes` the part ahead that no figure counts. Read `settled` then: it sums the counted
  rates over the drives, and it is null where a drive counted for under five seconds. A point of bytes writes the
  part ahead as a job of its own, and the counted job starts at that one's end, so the queues empty once between.
  Ahead of its condition the command refuses a point of bytes whose part ahead or counted part gives a queue
  under the least region that the workload's requests take, and one whose whole requests in either part differ
  from the bytes asked by over 1 percent.
- `--start-at-us` holds fio's load of a point until an instant of `CLOCK_MONOTONIC`. A condition that the point
  makes itself begins at once, ahead of that instant. `condition --again` refreshes a standing
  `fresh` or `preconditioned` by one write of the span, for `fresh` behind a new discard. The rest between the two is
  `conditioned_us` of the condition's record to `fio_start_us` of the point's, fio's start as a process. A point
  whose fio did not start states null there. A point whose `--seconds` cannot end inside `--limit-s` is refused
  ahead of its condition, counted from `--start-at-us` where it is given and else from the admission, and so is one
  whose `--seconds` less `--burst-s` leave under five seconds of count.
- The command makes the condition itself: `fresh`, `preconditioned` or `sustained`. Without one the
  record of a point reads `as-found`. `measure-host share` reads such a point under the condition of the
  condition record that its series names beside it; no ceiling and no share is read from the point alone.
  `fresh` rests on a discard that the kernel accepted, which is no proof that the device freed its
  blocks. Under `sustained` the starts of the last five runs of overwrites span five minutes or
  more, and `window_s` states how many seconds. Those overwrites run 1,800 s at the least for a
  point or a condition and 2,550 s for a sweep, which overwrites again for five runs ahead of each
  of its two loads that write. A `--limit-s` under that is refused ahead of the first write, and
  so is a command that has fewer seconds left once it holds its drives' locks.
- On the kernel's road the command refuses a drive that another program used while fio ran or
  between two of its runs. The check sees the kernel's counts of completed requests and flushes, and
  the requests in flight at its end. fio's own count holds what it read and wrote on every disk, so
  foreign reads up to that many can pass in any run, and foreign writes in a run that writes. An
  NVMe command handed to the drive past the kernel's queue is in no count.
- Behind each run of fio on the kernel's road the command reads again the map of processors to
  device queues, the processors online and its own list of processors, and refuses a run behind
  which one of them differs. A map that changes and returns between two of these reads is not seen.
- A local disk can serve a burst above the rate it holds to the first load behind a pause. A point
  that is to read the held rate runs behind a load that spent the burst.
- The record is one JSON object of `form` 1, and its member `word` tells it from the standing mode's
  `cell-record`. It names the drive, the machine, the boot, the tools binary's digest and the
  condition asked. A line of another form leaves no record, and no more does a refusal ahead of the
  record's making: of the drive, the shape, fio's file or the record's place. A later refusal, as
  of fio's release, leaves a record with exit 1. `steps` holds each step of the condition that was
  taken; one that was refused or cut can have changed the drive too and is not there, but for a
  step of overwrites, which holds its finished runs. A rung or a point holds its rates, the count
  of requests and the milliseconds behind them, the p50, p90 and p99 of the reads and of the writes
  from ahead of the submit, and a queue's mean share of its processor as fio states it: 105 is a
  bound that the command asks of fio's figure, and the record states the figure. `parts` holds the
  rates, the counts and the percentiles of each size with depth levels: fio states the levels of
  each queue, and their mean over the queues, weighted by the requests that each issued, is this
  command's. On the kernel's road a rung of N queues ran on the first N of its drive's
  `processor_queues`, which pairs each processor with its device queue. Each queue ran over
  `region_bytes`; where each size has a job of its own, a job ran over its queue's part in whole
  requests of its size, and `region_bytes` is the least of these regions. `queue_entries` of a
  drive are the entries of one device queue. `device_commands` is the commands that the device
  queues of the rung hold together, one fewer than its entries for each. `device_in_flight` is a
  bound worked out from these and no reading. It counts whole requests: commands of one request
  more can be at the device, and it can be 0 while one request works, where that request takes
  more commands than a queue holds. Both read null on the road through SPDK.
  `exit` is 1 and `refusal` holds the cause where the command ended early or a climb is unsettled.

### The road through SPDK

`point` reaches the drive through the kernel's block device by default, which adds its own time to a
p99. `point --road spdk` runs the same fio on SPDK's NVMe driver, the one that the cache uses.

The repository's installed SPDK is configured without fio and stays as it is. Build the engine in a
directory of its own, from the top of this checkout. Install libaio's development package first:
fio's `configure` passes without it and leaves the kernel's engine out.

```sh
work=$(mktemp -d) &&
pin=$(sed -n 's/^SPDK_COMMIT=//p' crates/spdk-sys/native/install.sh) && [ -n "$pin" ] &&
git clone --branch fio-3.32 --depth 1 https://github.com/axboe/fio "$work/fio" &&
(cd "$work/fio" && ./configure && grep -Fqx CONFIG_LIBAIO=y config-host.mak && make -j"$(nproc)") &&
git clone https://github.com/spdk/spdk "$work/spdk" &&
git -C "$work/spdk" checkout "$pin" &&
git -C "$work/spdk" submodule update --init dpdk isa-l isa-l-crypto &&
bash scripts/tool.sh native-install apply crates/spdk-sys/native "$work/patches" "$work/spdk" &&
(cd "$work/spdk" && ./configure --with-fio="$work/fio" --disable-tests --disable-unit-tests \
  --disable-apps --without-nvme-cuse --without-vhost --without-virtio \
  && make -j"$(nproc)" && make -C app/fio/nvme) &&
echo "built in $work"
```

The last line prints only where every step passed. On a Neoverse V3 host, whose part number the pinned
DPDK does not list, give the first `make` in `$work/spdk` the argument
`DPDKBUILD_FLAGS=-Dplatform=v2`, as `install.sh` does.

`$work/fio/fio` is the program for `--fio` and `$work/spdk/build/fio/spdk_nvme` the object for
`--plugin`. The engine loads into the fio that it was built against. The record holds its digest. fio
loads the open file from which the command took that digest, so an object that looks for a library
beside its own path (`$ORIGIN`) does not find it; this build needs none. An object that does not hold
the version text of the pinned SPDK is refused.

```sh
bash scripts/tool.sh measure-raw point --road spdk --kind nvme --drive /dev/nvme1n1=SERIAL \
  --condition fresh --span 68719476736 --load random-read --size 4096 --depth 32 --queues 4 \
  --cpus 0-3 --limit-s 900 --fio "$work/fio/fio" \
  --plugin "$work/spdk/build/fio/spdk_nvme" --bind /usr/local/bin/kestrike-bind \
  --wc-manifest /etc/kestrike/wc-manifest --allow-no-iommu --record point.json
```

- The command runs as root, as `kestrike-bind` does. The host meets that program's requirements, which
  `kestrike-bind --help` states, and holds free 2 MiB pages: 512 MiB and the point's buffers, which
  are its queues times its depth times its request size over every drive. With `--allow-no-iommu` it
  holds no hugepage outside its reserved pools: the overcommit and surplus counts of each size read 0,
  ahead of the bind and again behind it. The command reserves 1,048,577 bytes for the standard error
  of fio and of each `kestrike-bind` ahead of their start, and refuses, ahead of its first write, a
  soft limit on a file's size below that figure.
- A point of many drives and queues at depth 256 can ask for more than those 512 MiB, since SPDK keeps
  memory of its own for each request in flight. fio then ends with an error and the record holds no
  figure. The drives are released where fio's standard error reads and holds none of the lines that
  leave its stop unproven; else they stay bound and `refusal` asks for a reboot.
- A bind, a release and the wait for the drive can end behind `--limit-s`. Give an outer limit room for
  them: 600 s for each bind and release, and 60 s for fio's end and for each drive's return.
- Keep the host quiet. `kestrike-bind` waits for a moment in which no process starts, and where it finds
  none it ends with `identity: unverifiable`. The command then exits 1, since that is no answer on the
  drive. It does so too where another program holds the drive open for 180 s. The command asks the bind
  again for that long: udev keeps an event for each writer that closed the drive under the command's
  lock, and holds the drive for about 90 ms for each once the lock is gone. `bind_asks` in the record
  counts the asks. `kestrike-bind --help` lets no caller start it again on its status 1; this command
  does so for its two answers of a drive in use alone, which come ahead of every driver write.
- A refusal of the drive itself, by its kind or by more than one namespace on its controller, stands in
  `drives[].spdk.refused`, and the command exits 1. `Group` and `Posture` are no such refusal, since
  `kestrike-bind` also gives them for a read that failed.
- A point at `--rate` runs each size on processors of its own, so `--cpus` gives each drive `--queues`
  times the number of sizes.
- A request above the drive's largest transfer is split. `lat_ns` holds the time that its parts wait for
  room in the queue. It leaves out another wait: SPDK gives a queue 512 request objects, a split request
  takes one for each part and one more, and a request that finds too few goes back to fio, whose clock
  then starts again. With parts of 128 KiB that begins at depth 57 for 1 MiB, so read the p99 of large
  requests from a lower depth.
- A rung on this road names its queues in `queue_ids`, which count from 1. `processor_queues` is the
  kernel's map, which counts from 0, as it stood behind the last release. The counters that refuse
  another program's use of the drive are not read around such a rung.
- Look at `refusal` and `spdk` first where the command exits 1. Where `refusal` asks for a reboot, make
  no release and reboot the host ahead of the next bind: `overstayed_fio` holds the process ID of an fio
  that may still drive the disk, `fio_killed_by` the signal that ended fio, or `fio_unstopped` the line
  of fio's standard error by which its exit does not show that the drive stopped. A `fio_unstopped` of
  null is no proof of a stop: it says that none of the known lines stood there. It is null also where
  `overstayed_fio` or `fio_killed_by` was recorded first.
- `drives[].spdk` holds the state directory of the bind. `stands` reads `bound` where the command does
  not hold the drive again and that directory may still hold the bind's record, whatever driver the
  drive is on. Where no reboot is asked, release it with `kestrike-bind --release --state-dir DIR`, with
  the directory that the record names. It reads `unknown` where the end of a `kestrike-bind` was not
  seen, in its 600 s or at all. Wait for the end of the process in `running_bind`, then make the same
  release: it returns a drive whose bind ended late, and it prints `nothing to release` where the
  directory holds no bind. Look then with `lsblk` whether the drive is back, since that line does not
  say so. `stands` reads `unheld` where the bind is off the record and the command could not hold the
  drive again: there is nothing to release.
- A SIGKILL of the command leaves the record empty and can leave the drive bound, with fio or
  `kestrike-bind` still at work. The state directory then stands under `/run` with a name that starts
  with `kestrike-measure-raw-`. A process that is gone does not show how it ended, and fio's standard
  error is gone with the command. Release the drive by hand only once both are gone and fio is known
  never to have started; else reboot the host in place of the release.

## The busy time of the measuring owner

Beside exit 0 the words `measure` and `kinds-measure` of `kestrike-measure`, and those two
alone, print two lines: `BUSY`, the
saturation's busy turns with its hits, and `FILL-BUSY`, the load's busy turns with its
acknowledged fills and `made_ns`, the harness's own preparation of those fills. The usage text of
its word `measure` states the rule of a busy turn and each member. `measure-host run` copies the
owners' lines into its series, where `measure-host share` reads them for its `limit`.

`campaign-perf/bench/` holds two programs of the performance contracts. They are no tools of this
crate and the launcher does not start them. The driver alone reads the two lines.

| Program | What it does |
| --- | --- |
| `check verify` | makes one measure run on the workload and the shape of the directory that its `--inputs` names and holds the run's samples to the correctness rules; its usage text states the options, which it needs whole |
| `driver <run file>` | starts that check once and prints `busy_ns_per_hit` and `busy_ns_per_fill` of the run |

The directory's workload states the device kind. `campaign-perf/policy.md` states the unit that
reads an EBS volume, and `campaign-perf/nvme/policy.md` the two units that read a local disk, which
are not enrolled. A run overwrites its device: both policies state which one it may take.

## The tool measure-host

```sh
bash scripts/tool.sh measure-host judge --owners N --unit DIR=SERIAL [--unit DIR=SERIAL]... --run RUN \
  --cycle CYCLE --workload FILE --commit COMMIT --executable SHA256 --record FILE [--generator-ppm PPM] \
  [--burst-s N] [--burst-bytes N]
```

`judge` gives one figure for the owners that ran in step on one host, each a run of `kestrike-measure measure`
or `kinds-measure` on a drive of its own. Run it on that host in that boot, behind the last owner, as the user
who owns the state directories. It starts no owner: [`start`](#owners-in-step) starts several in step.

- DIR holds `cell-record`, `cell-identity` and `cell-samples` as its owner left them; DIR can be a link, and
  those three cannot. No file states the host or the boot of its run or the time namespace of its stamps. Each
  owner and this command must read the host's own `CLOCK_MONOTONIC`: the command refuses its own process in
  another time namespace at exit 2, and an owner's it cannot see.
- `instance_type` and `boot_id` in the record are those of the host that runs `judge`. The two checks behind
  the word `stale` that read a clock are a screen: files copied from another host or boot can pass both, and so
  can a record of an earlier boot where the wall clock stepped back. A wall clock that stepped forward by more
  than the uptime at the record's write makes a record of this boot read `stale`; the reason prints both times.
- A drive's name is that of the `cell-identity` in DIR. No member ties it to the `cell-record` and the
  `cell-samples` beside it, so the command does not detect such a pair that was moved between two owners of
  one run and cycle.
- An owner's `namespace` is the name that its state directory first claimed. Where `cell-identity` was last
  modified ahead of the kernel's `btime`, the command takes that name as one of an earlier boot: the record then
  holds null for it, and it doubles no other owner's. This is a screen as well: a wall clock that stepped
  forward can drop a name of this boot, and one that stepped back, or an identity copied with a new time, can
  keep a name of an earlier one. A claim of this boot can also be older than the run. The serial and the
  processor are held in each case.
- For the kinds `ebs` and `hdd` a serial of the form of a volume ID reads alike with and without its hyphen.
  A unit's files do not tell an attached volume of the kind `hdd` from a local drive, so a local drive whose own
  serial has that form reads by the same rule. A `SERIAL` holds 1 to 20 printable ASCII characters, with no space
  and no `=`, or is a volume ID.
- The figure of `load`, `steady` and `saturation` is the sum of the bytes of the gets that hit and of the
  acknowledged fills of all owners that ended in the phase's shared window, over that
  window, in bytes a second (`<kind>.load-throughput` and so on). The record's `counted` calls the bytes of a hit
  verified: the word names the cell's compare of the bytes that a get handed over with those of its fill, every
  byte under the compare `whole`, and under `edges` the first and the last 64 bytes of each record and every byte
  of the record of an operation that a draw from the seed and the operation's number picks, one in 64 on average.
  It names no checksum: under either compare the store hands over only chunks that it checked against their own
  checksums. A read that the store did not complete ends `error`, unless a chunk that it handed over
  ahead of that differs from its fill's bytes: the cell makes that check first, and the get ends `mismatched`. A
  get that ended `error` adds no byte to a figure and stands in no latency; in `steady` it stays due and lowers
  the delivered share. The window runs from the latest `begin_us` to
  the earliest `end_us` of the owners, both ends included. `restart` and `refill` have no figure of the host.
- It reads the owners' own files, each samples file twice: once to judge it and form the windows, once to sum.
  The record's digest binds both reads. The times of all owners' `steady` requests stay in memory for the
  pooled ranks. No judge credits a file that `kestrike-measure merge` writes of two or more owners: each owner
  loads the same keys from 0, and the tape check, which takes one copy of each key, refuses the file.
- `measure-host` makes the checks of `measure-judge samples` of a whole run. Beside them it refuses, as `judge`, a
  file that no run of the cell writes: a row of another size than the tape gives its key, a fill of `load` that is not
  acknowledged, a refill that took `refill_cap_s` or holds two fills of one key, a row of `saturation` that
  started `saturation_s` or later behind the phase's begin, a row of `restart` that started `restart_span_s` or
  later behind its command, and a phase that ends elsewhere than at the end of its last row, or for `saturation`
  at the later of that end and `saturation_s` from its begin. A `saturation` with no row can end there or later,
  and `apart` or `idle` refuses it.
- `generator` refuses a share that the record's own members do not give, one whose `span_us` or `hit_bytes`
  is not that of the samples' whole `saturation`, and, for a compare other than `edges`, `compared_bytes` below
  `hit_bytes` or beside no hit bytes.
  Under the compare `edges` the cell reads the first and the last 64 bytes of each hit's record, the whole record of
  a get that a draw from the seed and the operation's number picks, one in 64 on average, and of a get that failed
  what it was handed ahead of the failure, at most that get's record. The
  command refuses fewer than 128 bytes a hit, and more than the records of the gets of `saturation` that ended
  `hit` or `error` hold together. A get's record is the body that the tape gives its key and the most metadata
  that the workload file states for a class of that body, and counts as 1 GiB at most, the cell's bound on a
  record. A fill that failed is credited nothing. Members that agree with
  each other and with the samples are taken as true: these checks find a record that contradicts itself and measure
  no processor time.
- A `HOST` line is a figure of the whole host over the window that the owners shared, and exit 0 says that no
  refusal held. No line compares the figure with a ceiling, and the record's `condition`, `ceiling` and
  `share` are null.
- `<kind>.request-latency-p50`, `-p90` and `-p99`, in milliseconds, pool the hits and the acknowledged fills of
  `steady`; `hit-latency`, `hit-latency-large-p99` (the hits of the workload file's `large_object_bytes`) and
  `fill-latency-p99` stand apart, and count from the intended send as the `MEASURE` lines of those names do.
  The same name behind `submit-` counts from the row's own submit, a fill's behind its miss. A name of no
  counted request has no line, and its `count` in the record is 0.
- `low` and `high` are the latencies at the ranks of a nominal 95 percent interval, which takes the requests as
  independent draws. They are null where no rank meets it, above 33554432 requests and in the other figures.
  Every owner replays one tape on one host, so that coverage is not established for the run, and the
  interval bounds no other run.
- `<kind>.steady-delivered-ppm` is of the time in which `steady` offered load to every owner: from the shared
  window's begin to the least of the owners' last intended sends of a get. It counts the gets that were due in
  that time, by their intended send, and gives the share of them that ended hit or miss in it, rounded down. It is
  at most 1000000. The cell sends every get of `steady` and closes the phase at its last answer, so the shared
  window ends with an owner's last answer: owners that all run behind the offered rate stretch it until each get
  that was due has ended inside it. The offered load ends at the last intended send, which the tape fixes, so
  such owners read under 1000000 by the gets that they answered behind it. A get due at that time's end that
  ended behind it counts as due and not delivered, so owners that answered every get at once read under 1000000
  by at least the last get of each owner whose last send is the least, and 1000000 only where each of those gets
  ended in the microsecond of its send. Of two owners, one has such a get where they began `steady` apart, and
  both where they began it in one microsecond. Where one owner's `steady` began behind another's last
  intended send, no get was due: the line is
  absent and the record's `delivered.ppm` is null. It refuses nothing, and no value of it says
  which requests the quantiles hold: a get due ahead of the window can end inside it, a request that ended behind
  the window stands in no quantile, and a delivered miss gives one only through its acknowledged fill.
- The generator's share is of `saturation` alone. No figure states what the harness took of the owner's time
  in `load`, where it makes each fill's bytes under the compare `whole`, or in `steady`.
- `steady-throughput` follows the offered load and says nothing of what the drives can give.
- The record states `compare`, `run_phases`, `clock`, `fills_in_flight` and `journal` beside `shape`: the one value
  that every unit's `cell-record` holds, its `phases` under the name `run_phases`, since the record's own `phases`
  holds the windows. One that no unit states reads `unstated`, as in a record of a build from before it; beside
  exit 1 each is null, and a record that states the text `unstated` or a null for one of them is refused as
  `missing`. Units that differ in one of the five are refused as `unlike`, a unit of an earlier build that lacks it
  among them. A record that lacks one beside a member of a later build is refused as `missing`, as the second point
  below says.
- `fills_in_flight` is the count of fills that `load` and `refill` hold in flight at once, 1 to 1024, so the rate of
  `load` stands under it. `steady` and `saturation` hold the workload file's `concurrency`.
- Units that differ in `pool_bytes` or `concurrency` are refused as `unlike` as well, and so is a unit that states
  another `concurrency` than the workload file's. A `pool_bytes` that is neither a whole number nor null is refused
  as `missing`. An absent member reads as null here, so a unit of a build from before the member agrees with a
  unit that states null; the cell's merge refuses a record that lacks one. A record tells a later build by a member
  that came with these on the first-parent line of `main`: `queue` under `io`, a null there among them, came there
  with `pool_bytes` and `concurrency`, and `node` under `cpus` came there with `fills_in_flight`. A record that
  holds such a member and lacks one that came with it is refused as `missing`, by the name of the member it lacks.
  `compare`, `clock`, `journal`, `phases` and `shape_selected` came ahead of `queue`, so a record that holds a
  `queue` and lacks one of them is refused so too, as is one whose `io` is null.
  On the branches that `main` merged for them the members came in commits of their own: on one `queue` stood ahead
  of `pool_bytes` and `concurrency`, and on another `node` stood without `fills_in_flight`. A record of a build cut
  at such a commit is refused the same way. The record states neither `pool_bytes` nor `concurrency`: the
  workload file holds the `concurrency`.
- `volume_rates` is the pair of rates that a unit's run stated of its volume, and a run that stated none writes
  no such member. Units that differ in it, a unit that states the pair beside one that states none among them,
  are refused as `unlike`. A member of another form than the two rates `operations` and `bytes_per_s` above 0,
  a null among them, is refused as `missing`. The record does not state the rates. A merge whose units state
  no `volume_rates` passes this rule and shows nothing of the rates that their volumes ran at.
- `clock` is the cell's word for the clock that its volume attaches: `scripted`, `segment` or
  `segment-untrusted`. It is not the clock of the stamps, and equal words show no common time namespace,
  host or boot.
- A run whose class is not `characterization` compares `whole`, so a record of another class that states `edges`
  is refused as `missing`. The check says that the cell takes the pair and not which compare the run made.
- A run that ended behind its `saturation` (`KESTRIKE_CELL_ENDS=saturation`) is judged as a whole one is, over its
  three phases: the figures of the host are of these three in either case. The cell takes such a run of the class
  `characterization` alone and writes `measures` of 0 and the `verdict` `none` into its `cell-record`, so a record
  of three phases that states another of these is refused as `missing`, and so is one whose
  `gets_reported_from_draining` holds a count of a phase that did not run, as `restart`. No judge of the unit read
  such a run. This
  command holds the run's samples to the module's checks of the header and of `mismatched` gets, to the cell's
  closing rules and to the tape. Units of which one ran three phases and another five are refused as `unlike`, and
  a run of either form that exited other than 0 is refused as `missing`, ahead of its phases.
- In the host's record the owner of a run of three phases has empty `measures`, so no figure there covers more of
  its phases than the shared windows, except each owner's `share_ppm` and its notes, which are of whole phases.
  The same call with `--owners 1`, that owner's `--unit` alone and a new
  `--record` gives its figures over each whole phase, as those of one owner.
- An owner of the kind `ebs` states under `serving` that its serving clock ran and which Reports of its reservation
  it sent. A record of that kind that lacks the member, or holds a null there, is refused as `serving`: its owner
  served under a clock that stood still and sent no Report behind its attach gate, so its rates carry none of a
  Report's cost. The start form of the cell, and a build from before the member, write such a record. A member
  that lacks its `clock` of `boottime`, one of the whole numbers `period_us`, `deadline_us` and `start_gap_us_max`,
  or one of `sent`, `ended` and `given_up` under `reports`, or that holds no object as `answer_us`, is refused as
  `missing`. The kinds `nvme` and `hdd`
  send no Report and need no such member, and the command asks for it of no kind but `ebs`. It holds `clock` to
  its word, `period_us`, `deadline_us`, `start_gap_us_max`, `sent`, `ended` and `given_up` to whole numbers and
  `reports` and `answer_us` to objects, and judges none of the counts or times.
- An owner's `clock` and `shape_selected` in the record are those of its `cell-record`, null where that has no
  such member. Units that differ in `shape_selected` are not refused.
- An owner's `queue` in the record holds the two counts `pairs_requested` and `pairs` of `io.queue` in its
  `cell-record`, and is null where `io` is absent or its `queue` is null or absent, as in a record of a build from
  before the member; a record whose `io` is null is refused as `missing`. An owner that its drive grants fewer pairs than it asked ends at its attach, and its record, with a cut and
  an exit other than 0, is refused as `missing`. The word `queue` refuses any other record whose
  `io.queue.pairs` is not its `io.queue.pairs_requested`. The record's `shape` states neither count.
- For a whole run, an owner's `measures` and `notes` in the record are what this command's own judge gives for its
  samples file, over each whole phase, `restart` and `refill` among them. They are not the lines that the unit
  printed: no targets file selects them and none holds `warm_install_run`. `tools_sha256` names the units' tools.
- A row that ended `refused` or `error` stands in no `HOST` figure of bytes or of latency; a get of `steady` that
  ended so and was due while load was offered to every owner counts as due under `steady-delivered-ppm`. An owner's notes count such rows
  of its whole phases, gets and fills together, and not of the shared windows alone. A whole run's `origin-load`
  counts each fill that ended inside its restart span, whatever its outcome.
- A refusal prints one word, the unit's SERIAL as the call names it and the reason at exit 1, with `no unit` in
  the serial's place where the count of the units is the fault. The record then holds the refusal and
  no figure. The words are `missing`, `doubled`, `another-drive`, `stale`, `unlike`, `serving`, `queue`, `generator`,
  `judge`, `apart` and `idle`. `measure-host` without words prints what each refuses and the exit codes. A unit that
  exited other than 0 reads `missing` ahead of its generator and its samples, with each failure its record names.
- `exit` in the record is the judgment, 0 or 1. It does not say that the lines were written: where that fails
  the command exits 3 and the record stands. With standard output closed the command writes the record, prints
  nothing and exits 0.
- `bytes` beside `shape` is the span of each drive, that of the workload file's `volume_gib`. Under a phase, `bytes`
  is counted payload. An owner's `share_ppm` is its generator's share, and the record's `share` is kept for a
  share of the ceiling. The record's own `latency` pools `steady`.
- The record holds, for each of `load`, `steady` and `saturation`, each owner's `bytes` and `bytes_per_s` in the order of
  `owners`, the sum of the bytes and that sum's rate, each rate rounded down once, and under `steady` the
  latencies of the hits, of the hits of `large_object_bytes` and of the fills. Its stamps are microseconds of
  `CLOCK_MONOTONIC`.
- Under each of the three phases `requests` counts the requests that ended in the shared window: `all`, and of them
  `refused` and `failed` (outcome `error`). A get that misses and the fill that answers it are one request of
  `all`, which counts where the fill ended and by the fill's outcome. A miss that no fill answers counts in none:
  the cell starts no answer behind a saturation's cutoff.
- `extent` is a member of the record itself, with `begin_us` and `end_us`: the first begin and the last end of any
  owner over all its phases, where a phase's own window is the part that all owners share. It is null beside a
  refusal.
- `settled` under a phase is its rate behind a drive's burst, the rate above the held one that a drive can serve
  to the first load that asks for more, with each owner's part under `owners`. It leaves out `--burst-s` seconds of
  the shared window, or for `load` the bytes that ended up to and in the microsecond by which each owner had ended
  its own part of `--burst-bytes`, the bytes over the count of owners, rounded up. So no owner is counted inside
  its own drive's burst, and the bytes of all owners together have ended by then as well. Give bytes to compare a
  load with a raw run of another speed: a slower side takes less of the burst in
  the same seconds. A completion at `settled.begin_us` itself counts where seconds are left out, and is left out where bytes
  are. For `saturation` it counts the hits alone, so a miss lowers it. It is null where under five seconds stand
  behind `settled.begin_us`, and where an owner never ends its part of `--burst-bytes`.
- Compare two records only where `instance_type`, the drives, `workload_sha256`, `shape`, `compare`, `clock`,
  `fills_in_flight` and `journal` agree and `instance_type` is not null, and two `settled` parts only where `burst_s`
  and `burst_bytes` agree too. `edges` and `whole` do different work on the owner's thread.
  `unstated` agrees with no word, itself among them: read the build's source for what it did. The record states
  no condition of the drives, so the caller holds it alike.

### Raw and cache in pairs

```sh
bash scripts/tool.sh measure-host run --kind KIND --drive DEVICE=SERIAL@CPUS --ceiling FILE \
  --metric hit|fill|mixed --load saturation|half|ninety --pairs N --raw-cpus LIST --fio PATH --measure PATH \
  --commit COMMIT --wc-manifest PATH --shape PATH --dir DIR
```

`run` measures the raw drives and the cache on them by turns and judges the series with `share`. It destroys the
data of each drive it names.

- Make each ceiling first: `measure-raw sweep` with `--workload` naming the sealed file of the kind and a `--span` of
  whole GiB, which is the owner's volume. One sweep serves the three loads and both builds of a comparison.
- Compare two builds on one drive in one boot: run each build's series there and name both to `share`. Drives of one
  instance type differ from host to host by more than the bars.
- A pair takes the length of both sides, twice the 60 seconds of rest and the condition's refresh twice. While the
  command runs it prints causes on standard error alone, and `DIR/series` holds the sides that ended.
- The cache's side is a short run of `kestrike-measure measure`, or of `kestrike-measure kinds-measure` for the
  kinds `nvme` and `hdd`, so it shows nothing of a restart or a refill.
- The volume and the owner's keys bound a population. A load whose counted part would hold under five seconds is
  refused ahead of the first write, with the count of objects that fit. Several drives, a sweep of another boot, and
  one whose held rung stands fewer seconds into its load than `--burst-s` plan again from the raw point, so there
  the same refusal can stand behind the condition and that point.
- The owner's rules on `--shape` and `--dir` are held ahead of the first write: a shape record whose members the
  owner's input check refuses, and a DIR under `/run` or `/var/run` or on a file system on which no owner keeps its
  state, `tmpfs` among them, end the command at exit 2. A shape whose pools or whose attach pass the owner's memory
  bounds is refused by the owner alone, behind the first condition, and its pair is void.
- Give `--raw-cpus` the processors that the ceilings' sweeps ran on. Each drive takes an equal slice of the list, and
  a rung of N queues runs on the first N processors of its slice. Where the drive's sweep names a device queue for
  each of those, `run` holds them to the ceiling's rung ahead of the first write, by the count of distinct device
  queues and of the odd ones that `share` compares, and ends at exit 2 on another spread. `run` reads no map of the
  host: a processor that the sweep did not run on is held by `share` alone, behind the first condition and the
  raw point or, for one drive with a sweep of this boot, behind every pair.
- A fill at saturation takes several drives as well. Both sides leave out each drive's own part of the burst's
  bytes, and each counts once the last drive has ended its part.
- Where the command ends with no proof that an owner gave its drive back, reboot the host before you name the drive
  again: [`start`](#owners-in-step) states the rule. A drive that is not back within 60 seconds has no such proof.

### Owners in step

```sh
bash scripts/tool.sh measure-host start --owner DEVICE=SERIAL@CPUS [--owner DEVICE=SERIAL@CPUS]... --dir DIR \
  [--load-at-us N] -- PROGRAM [ARGUMENT]...
```

`start` runs one program for each owner of a host and releases them phase by phase through the step gate of
`kestrike-measure measure`, or of `kestrike-measure kinds-measure` with `KESTRIKE_CELL_KIND` set for the kinds
`nvme` and `hdd`. A drive of the kind `hdd` is an st1 volume, whose serial is its volume ID, or a directly attached
rotating disk, which any other serial names; the command takes either by the plain node of its NVMe namespace. The
variables that the owners share stand in the command's own environment, and it adds each owner's drive, state
directory, gate and share of node 0's free 2 MiB pages.

- Run it as root, as the measure asks. DIR is an absolute path below directories that no other user can write, where
  the measure takes a state directory: outside `/run` and `/var/run`, on a file system other than `tmpfs` and `ramfs`.
- DEVICE is the plain node of a whole NVMe namespace, as `/dev/nvme0n1`: the look for a drive's holder compares
  that name with the files that processes hold open. Another name is refused, a partition, a link under
  `/dev/disk` and a path with `..` among them.
- Each owner overwrites its drive ahead of the release of `load`: its data is lost once the owner starts.
- Give each owner processors of its own, on node 0 where the pages are, and keep other work off them, this command
  and their sibling threads included. The command refuses two owners that share one, or a drive.
- The page share bounds an owner's arena alone. The driver takes further pages from the same pool: leave some free.
- The command starts no owner while a process has a drive open or udev holds events back, and it asks for 180 seconds
  at the most. udev opens a drive again behind a writer's close, which would else end an owner at its bind. The asks
  are one look ahead of the first start. They see the descriptors that processes of the host hold open by name,
  so the command refuses to run in another PID namespace than the host's, and an owner's bind is the whole check.
- The command's limit is the owners' own and 120 seconds more, and it begins behind the asks.
- `--load-at-us` holds the first phase until an instant of the host's `CLOCK_MONOTONIC`, so the binds and the
  zeroing stand inside a rest that both sides of a pair take. An owner that is ready later delays the release.
- The command signals no owner, at a fault and at its own limit alike: on a host with no IOMMU a killed owner leaves
  its drive able to write to memory. It closes the gates, and each owner ends by its own rules. A signal to the
  command closes the gates while an owner runs; one that arrives behind the command's read of the last owner's end
  stands in neither `start-record` nor the exit.
- An owner that exits while a process that it started still holds its gate open is a fault, also behind its last
  phase: the command reads no line that such a process writes later.
- The end of an owner's process does not show that its driver stopped. Bind its drive again only where its
  `cell-record` reads null under `unstopped` and null or `no bind stood` under `release`, and its state directory
  holds no `cell-unstopped`. Else, for an owner that a signal ended or that leaves no record, and for one that
  still runs behind its own limit, reboot the host first, by a platform reset and no kexec, and kill no owner: a
  kexec starts a kernel under a new boot id and resets no device, so nothing would have shown the drive quiet.
- `start-record` states no figure. `judge` reads the state directories `owner-N` that it names.

### The cache's share of the ceiling

```sh
bash scripts/tool.sh measure-host share --series FILE [--series FILE]... --record FILE
```

`share` reads runs of the raw drives and of the cache in pairs and prints the cache's share of the drives'
ceiling, and its ratio to the raw side with a one-sided 95 percent bound. The bound is of the ratio. It refuses sides that do not compare, and it starts no run. A series
file holds one metric (`hit`, `fill` or `mixed`), one load (`saturation`, `half` or `ninety`) and one build, and
names each record by a file under its own directory with that file's SHA-256. `measure-host share`
without words prints the rows, the states, the words of a void pair and of a refusal, and the exit codes.

- Two sides of unequal settings refuse the whole call, with both sides' settings printed: a ratio of such sides
  compares nothing. The settings are the instance, the boot, the drives by serial and namespace, the span, the
  condition, the mix and pattern, the sizes, the offered rate, the planned length and, where a side writes, what
  the drive reports of its write cache. The offered rate of a raw side is fio's own, within 1 percent of the rate
  that was asked: the division over queues and sizes rounds down. An equal rate does not show an equal split.
- The raw point runs behind a condition record of its own and reads `as-found` itself; its condition is then that
  record's. A side of another condition than its series states is refused as an unequal pair is. A point that made
  its condition itself is refused: the rest is counted from the record's own instant, `conditioned_us`, which the
  series has to repeat. The ceiling's point and each raw side are late where the release stands other than 60 to 61
  seconds behind that instant, or where the point's own `fio_start_us` stands ahead of the release or over 10
  seconds behind it, or the series' `first_us` over 10 seconds behind it: such a point refuses the call, and such a
  side voids its pair. A `first_us` ahead of its release is no late side: the instants of a pair's side then stand
  against the stated order and refuse the call as `order`, and those of the ceiling's point refuse it as `ceiling`. A drive's
  namespace is the NSID on the raw side and the number of the node's name on the cache's, since no record of an owner
  states an NSID. The two agree where the namespace's NSID is the number in its node's name.
- One series holds one build, one shape, one count of queue pairs for each owner's drive, and one value each of
  `compare`, `clock`, `journal`, `fills_in_flight` and `run_phases`. The record names them, `unstated` where the
  host's record has no such member. Its `queue_pairs` holds the distinct counts and does not say which owner's drive
  held which. In that comparison a cache side whose clock reads `segment-untrusted`, beside a whole side whose
  clock reads `segment` or `scripted`, is asked for its commit and executable alone, and its pair is void. A side
  that states no clock sets no untrusted side apart, so a series of untrusted sides and one unstated clock is
  compared whole and refused as `unlike` in `clock`.
- Set `pairs_set` ahead of the first run. A series of another count is refused, so a run that went badly cannot be
  left out unseen.
- The three instants of a side are microseconds of `CLOCK_MONOTONIC`: the end of its condition, its release and its
  first request. They hold the order that the series states, and no record is named by two sides. A side that was
  cut states a planned release and first request, so the side behind it is held to the end of its condition alone.
- A series names the sweep of each drive. Its climb of the row's own load over the workload's sizes gives the ceiling,
  so a sweep that ended with exit 1 for an unsettled climb of another load or size still serves. Without a raw point
  its held rung stands `burst_s` seconds or more into the load, as `load_ahead_s` counts them over separate runs.
- `write_cache` is the kernel's reading of the drive's queue. It proves no state of the drive's own cache, so leave it
  as the driver set it: `volatile` refuses what the kernel reports, and no more.
- A rung of the same depth and queues can reach half a drive where its device queues are of one parity. The ceiling
  and the raw sides agree in the count of distinct device queues and of the odd ones, which does not show equal rates.
  A cache side states no count of device queues, so none is asked of it. `queue spread` holds the two counts over the
  first N processors of a drive's slice, for a rung of N queues, and not the order of the queues. Over several drives
  a slice whose counts differ from those of the ceiling's climb refuses the series as `unlike`.
- Several drives, and a sweep of an earlier boot, take the ceiling from a raw point over all drives at once: unpaced,
  behind a condition record of its own, with the series' `burst_s` left out and no drive under half of an even
  share. The point runs at the shape of the slowest drive's climb, and `climbed` lists each drive's own.
- A series of fills at `saturation` takes several drives. The cache's side counts once each owner has ended its own
  part of the burst's bytes, as the raw side does for each drive. `share` holds the record to that: an owner whose
  bytes ahead of its settled count are under its part is refused as `unread`, a record of a `judge` that counted
  behind the first bytes of all owners together among them.
- `share` holds the cache side's `settled` at `saturation` to the record's other members, and refuses it as `unread`
  where they do not give it: its bytes to the sum of its owners' settled bytes, the rate to its bytes over the time
  from its begin to the phase's end, and the begin to
  the phase's begin and `burst_s`. Where bytes are left out no member gives the begin, so a record that states a
  later one beside the rate that follows from it passes.
- `half` and `ninety` hold the workload's rate to that share of the ceiling within 1 percent, 1 percent itself
  included, as the raw side's offered rate is held to the asked one, and the mix at
  `saturation` to 1.10 of it beside an unpaced raw side. A raw side of `half` or `ninety` that left out a burst
  of its own is refused as `unlike`: the cache side counts its whole phase. The burst is read from `settled` and,
  where that is null, from a `load_ahead_s` above 0 of a rung. A `settled` that is neither an object nor null is
  refused as `unread`.
- Name the series of two builds in one call to see a change: each row then holds both, the first named ahead.
  The loads of one build also belong in one call, since a paced row takes its `limit` from the saturation's.
- `ratio` compares the cache with the raw side of its own pair, and `share` with the ceiling. Read the states:
  `met` and `missed` each hold at 95 percent, one side at a time, and `bound` is the figure behind `met` alone.
- Choose the count of pairs ahead of the first run. Pairs added to a series that read `undecided` give no bound at 95
  percent: run a new and longer series.
- The pairs are the sample. The bound takes the logarithms of their ratios as independent and normal, and it
  covers the drives, the boot and the condition of the series alone.
- A fault of one run voids its pair, and a row under ten whole pairs reads `no verdict`. So does a row behind two
  pairs in which the cache's own side was at fault, whatever word names the pair: absent beside a raw side, but not
  where that side ran first and was cut; cut, late, failed or idle, which a side whose record states a null
  `delivered.ppm` is too; short beside a raw side that ran whole; or
  refused by `judge` as `missing`, `serving`, `judge`, `queue`, `idle` or `apart`. Such a void has the cache's word and reason,
  whatever the raw side did. A side that reads `segment-untrusted` counts among them where it failed, was idle or was
  short beside a whole raw side, also where it was late, and its void then names that fault beside the clock. It
  does not count for being late alone. A cache that fails its slow runs would else be judged by its
  fast ones. The other refusals of `judge` are faults of the call or of the harness.
- A latency reads `no verdict` over a ceiling on the kernel's road, with `kernel road` in `unjudged`. That road adds
  its own time to the raw side's figure, and by how much is unknown on a given drive, so a low ratio says nothing of
  the drive. `measure-raw` writes every sweep on that road, so today no latency has a verdict. It also reads `no
  verdict` where the bound of `delivered` is under 0.95, with `load not served`: the tail is then that of a drive at
  a lower load than the raw side carried. Rates keep their verdicts.
- A cache side is held to the first begin and the last end of any owner, `extent` of its record. A record without
  that member is held to the owners' shared windows, which are the same instants for one owner and hide a part of
  the run for several. A raw side is held to its own start, `fio_start_us`, and the ceiling's raw point to its own as
  well; no record states the end of either. `measure-raw point` writes `fio_start_us`, the `length` that was asked and
  `settled`, which a point without a length has as null, and `measure-raw condition` writes `conditioned_us`.
- A failed request is one of 1,000 requests, and a miss with its fill is one request. A hit series counts hits
  alone, so a cache that misses reads lower in the rate and in `delivered`.
- `delivered` holds each side to the rate that it was offered itself: the part of its rate that the cache served,
  over the part that the raw side served. The raw side's queues can be offered up to 1 percent less than the cache,
  so the two completed rates alone would read kind to the cache. A raw record that lacks `offered_per_s` is refused
  as `unread`.
- Over several drives a latency reads `met` against the quickest drive's raw figure and `missed` against the
  slowest's, since the raw figure of all drives together lies between the two. `ratio` and `bound` are of the
  quickest.
- At `saturation` both sides leave out a drive's burst, the series' `burst_s` seconds. For fills they leave out the
  bytes that the ceiling moves in those seconds, since a slower side takes less of the burst in the same time. A
  side with under five seconds behind the burst voids its pair as `short`: a fill's load ends with the owner's
  keys, so read the row's `population` beside it.
- The raw side runs at the shape of the ceiling's climb for the row's own load, so reads and writes each stand
  against the drive's best.
- `limit` is a reading of the run and no proof of a cause. `owner-thread` rests on the owners' `BUSY` lines, or
  `FILL-BUSY` for fills, over the whole phase with its burst. The measuring cell prints `FILL-BUSY` with `made_ns`,
  the part of `busy_ns` in which the harness makes a fill: for a fill the owner's time is `busy_ns` less `made_ns`,
  and a line with no `made_ns` reads `unstated`. An empty list reads `unstated` as well. Each further line is read all
  the same, and one that contradicts itself is refused as `unread`. A fill's `in-flight` takes
  `fills_in_flight` from 1 to 1024, and another count is refused. `unknown` says that none of the three signs held, or
  that no sign was read: the call holds no judged saturation of that build. A mix never reads `owner-thread`.


## The tool measure-raw-pair

```sh
bash scripts/tool.sh measure-raw-pair plan --workload FILE
bash scripts/tool.sh measure-raw-pair lines --workload FILE --volume FILE --wire FILE --reference FILE \
  [--record FILE] [--page-lines first-unit-form] [--purpose pilot] \
  --sustained-bits-per-s N --peak-bits-per-s N --share N/D --rule NAME
```

The tool serves a device kind's ceiling run: three ignored cases of the cache crate's test build time the
workload's objects on the host pair with no cache code between, and the tool turns their two files into
the kind's seven `MEASURE` lines.
`storage::device::spdk::hardware_tests::raw_volume::the_raw_volume_is_timed` reads and writes the objects
on the bound volume through the SPDK driver;
`net::host_pair_tests::raw_wire::the_owner_answers_prepared_datagrams` and
`net::host_pair_tests::raw_wire::the_client_times_prepared_datagrams` send each object's datagrams
between the pair's dataplane ports from prepared buffers. Each module's text states its inputs and its
rules. The measurement cell starts the cases by their exact names from a release test build.

`plan` prints the figures of the workload file that the cases run by, which the raw volume case and the
wire's pinger read from the file `KESTRIKE_RAW_PLAN` names: one line each for `object_bytes`,
`metadata_bytes`, `population_objects`, `volume_gib`, `concurrency`, `steady_s`, `saturation_s` and
`raw_flush`, the name and its values separated by single spaces. The word exits 0 once the plan is
written whole, 1 for a workload file that is unread or refused, with standard output empty, 2 for a usage
fault, a target other than 64-bit Linux on x86-64 or aarch64 or a SIGXFSZ that cannot be caught, and 3
where the duplication of standard output or a write returns an error, where the two standard streams are
not compared, or where an offset of one regular file that both streams share is not read or not moved.
`plan` and `lines` refuse, with exit 1, a workload file above one of the two ceilings that
[The measurement road](#the-measurement-road) states. A workload whose open part, `requests_per_second` times
`steady_s`, holds more than 33,554,432 rows is refused with exit 1: a part of a raw samples file holds no
more. A workload whose tape holds more than 33,554,432 rows in a section is refused as well:
`requests_per_second` times the longer of `steady_s` and `restart_span_s` in its open section, or
`population_objects` in each of its two others. The tool holds the tape's text whole where it builds the
tape again, and at that count the text of the rows is under 3 GB.

`lines` reads the raw samples file of the volume and of the wire. It builds the tape of their seed again
from the workload file, in memory, with the tape writer `measure-tape tape` prints by, and refuses a file
unless:

- each line is one JSON value with no white space around it, and an object's members stand in the form's
  order;
- its header names the workload's kind, its digest, one of its seeds and a commit of 40 lowercase
  hexadecimal digits, both headers name one seed and one commit and state one patch set, the pair names
  the commit and states the patch set of the one line of `--reference FILE`, and its `facts` follow the
  derivation: the device's block is a power of two from 512 to 4,096 bytes, the longest command is a
  multiple of 4,096 bytes of at most 256 KiB, and the commands of the longest object or the DATA
  datagrams of each class are what the sizes give; its `facts` end with `plan_sha256` and `tape_sha256`,
  the SHA-256 of the plan file's and of the tape file's bytes as the case read them, which equal the
  SHA-256 of the plan `plan` prints for the workload and of the tape `measure-tape tape` prints for the
  workload and the header's seed; ahead of those two its `facts` state `install_patches` and
  `commit_patches`, each 64 lowercase hexadecimal digits, and the two are one digest; no wire's file is
  one of a workload with an object of more than 64 DATA datagrams, and no volume's file one whose longest
  object takes more than 255 commands at the stated block and transfer; no volume's file is one of a
  workload whose `raw_flush` is true or whose span is above 95 GiB; and no volume's file is one whose
  `concurrency` objects of the longest class take, at the stated block and transfer, more commands than
  the queue the raw volume case asks its driver for, 4 for each object of the concurrency and 64 at
  least;
- its `open` part holds the open section's first `rate * steady_s` rows, or of them the rows of a key of
  the population alone in a volume's file whose header states `reads_only`, with their offsets,
  operations and classes, a key of the population as a read or a hit and a key at or above the
  population as a write or a fill, and no more rows in flight than 1,024 on the wire, a pinger's slots,
  and than the commands of that queue on the volume, where a row takes a command or more: a row of the
  volume's open part starts only where the commands of its class at the stated block and transfer, and
  one command for each row in flight, are no more than the commands of that queue;
- its rate parts hold the depths 1 and `concurrency`, span `saturation_s` or longer, and hold their
  section's classes in order, the saturation section's for reads and hits and the load section's for
  writes and fills, and each row of a rate part is intended at its own start;
- the rows of a part stand in the order they started, and a rate part holds at most its depth of rows in
  flight, a row from its start up to its end, and at most its depth of rows that end at or behind
  `saturation_s`, with no row started behind the first such end, since a raw case starts a row only on a
  turn that begins inside `saturation_s`; a rate part of the volume whose last row starts at or behind
  `saturation_s` holds exactly its depth of rows that end there, since the raw volume case's turn that
  starts a row leaves the depth in flight ahead of its one pick of completions; a rate part of the volume
  that holds a row holds its depth of rows or more, none of them ended ahead of the start of the
  depth-th, since the raw volume case starts the depth's rows ahead of the part's first pick of
  completions, and the wire's parts are held from above alone;
- a rate part holds fewer rows than the storage its raw case reserves for a part, since a case ends a
  rate part that filled it: 300,000 rows for each second of `saturation_s` and 33,554,432 at the most, or
  the open part's rows where those are more, or, on the volume, the commands of the queue where those are
  more;
- a row of the wire is `ok` where it ends less than a second behind its start and `lost` from a second
  on, and a row of either file ends at most 4,294,967,295 microseconds behind its start;
- a volume's file holds the lines of the arm that its `facts` name between `large_commands` and the two
  patch sets, and of no other: under `held_read_offset_bytes`, the byte at the end of the workload's
  span, one line of the held reads by outcome, one or more, behind the open part; under `reads_only` the
  parts `open`, `read-1` and `read` alone; and under neither member, the default run's, no such line and
  all five parts;
- a volume's file holds the raw volume case's two readings of the volume's statistics page at every part,
  the open reading's lines ahead of the part's opening line and the close reading's behind its closing
  line, or a page line at none; each such line stands in its form, its stamps in the case's order and its
  readings and looks in an order the case can write, no reading holds the state `lost`, and a returned
  page's sequence number rises above that of the returned page before it by more than the count of the
  failed readings between the two; a wire's file holds no page line;
- each of the two lines of a rate part of the wire's file, its opening line and its closing line, holds
  behind its stamp the member `counters`, an object of `client` and `owner`, each port's five allowance
  counts or `null`, and no line of the open part or of the volume's file holds it;
- it meets each further rule of its form: this list names by subject what `lines` holds a file to and is
  not whole. The module text of `raw.rs` states what an accepted file holds, and `Opened::open` and
  `Opened::read` refuse a file at the first line that differs from it, an empty file, an open part of
  another depth than 0 and a line behind the last part among them; `samples` of `command.rs` refuses a
  path that names no regular file.

A refusal inside a samples file names its path and its line and gives one sentence; a word it quotes from
the file is printed escaped. That the span fits the device, and that the queue the driver granted, which
can be shorter than the one the case asks for, holds the objects, stays the raw volume case's rule: the
header names neither. That a rate part kept its depth of rows in flight over its first `saturation_s`
stays its raw case's rule as well: of the volume's the reader holds the first rows and the last alone. A
file that is not opened names its path and the error. Two headers of two seeds, of two commits or of two
patch sets name both paths and both values, and a pair that names another commit or states another patch
set than the reference names both paths, what they state and the reference's commit and digest. A
workload refused for its open part's rows names the workload file. A line holds at most 4,096 bytes ahead
of its line feed and a part at most 33,554,432 rows, the count both raw cases hold a part to; a file
above either is refused. The reader holds the tape's text whole while it reads it, about 30 bytes a row,
since the tape's digest is taken of all of it. `lines` then prints one line for each of the seven rows
that has a value:

- `hit-latency-p50`, `-p90`, `-p99`: the nearest-rank quantile, over the volume's counting reads of the
  `open` part, of each read's latency plus the wire's median of the counting hits of the same class.
  `hit-latency-large-p99`: the same over the large object's reads, with one median over the hits of every
  class of its body size. `fill-latency-p99`: the same over the writes, with the fills' median by class.
  `low` and `high` are the sums at the ranks of the 95 percent interval. A latency runs from a row's
  intended send to its end. A latency row whose figure takes a class's median transport prints no line
  where a class with a counting raw read or write has no counting raw transport of that operation. The
  bound on a latency line holds in every `characterization` run: a raw read, a raw write or a raw
  transport exchange that did not end well counts for no figure, and a latency row prints no line where
  more than one in a thousand of the operations it expects, of the device or of the transport, ended
  otherwise. One sentence on standard error names the line with the class and both counts, or with each
  side's count that ended otherwise and its count read.
- `hit-throughput` and `fill-throughput`: the smaller of the volume's and the wire's body bytes a second
  in the rate part at depth `concurrency`, with `low` and `high` the least and greatest of ten equal
  parts. All three figures come from the file whose part counts fewer bytes, and from the volume's where
  both count the same. Each of the three prints as the smaller of that figure and the row's cap, the body
  bytes a second that the client class's sustained rate, `--sustained-bits-per-s`, carries in the row's
  direction, and one sentence on standard error names a row with a figure above it. A rate and its ten
  parts are taken over a rate part's first `saturation_s`, the span in which the turns begin on which the
  raw cases start the part's rows: a row that ends at or behind that span's end counts for no rate. The
  volume's case holds the part at its depth there; on the wire the depth is a target and an upper bound
  that the pinger refills toward. The bound on a throughput line holds by record size for each raw rate
  part a throughput row reads, the volume's and the wire's at depth `concurrency`: where a record size of
  positive weight has no row that started inside that span, or more than one in a thousand of the rows of
  one record size that started inside it ended otherwise, the row prints no line, and one sentence on
  standard error names the file and the part with, for each record size, the count that ended otherwise
  and the count that started there. A record size is a body size: the classes that hold one body size are
  taken together. Above a `saturation_s` of 111 the 33,554,432 rows of a part, and not the raw cases'
  reserve of 300,000 rows a second, bound the rate a part can hold: 33,554,432 rows divided by
  `saturation_s`.

A row whose outcome is not `ok` counts for no line, and one sentence for each file on standard error
counts such rows by part. A line has no value, and one sentence on standard error names the cause in its
place, where a class the line counts on the volume has no counting row on the wire, where more than one
in a thousand of its operations on a side ended otherwise, where the volume's counting rows of the line
are too few for a value with both ranks of the interval, where a rate part at depth `concurrency` does
not hold the bound by record size, where the lost exchanges of the wire's part `hit` or `fill` held more
than 0.05 of its slot time, its depth times its `saturation_s`, a lost row holding 1,000,000 microseconds
from its start, cut at the span's end, where the line is `fill-throughput` and the volume's file is of a
run that wrote nothing, or where a part at depth `concurrency` holds no counting row that ends inside its
`saturation_s`. Exit 0 says that each line with a value is written whole, and not that seven lines are.
`--record FILE` creates, with the mode 0644 at the most, one JSON object with both headers and, for each
part and each operation of the part, the counts by outcome, the median, p90 and p99 and the rate of a
rate part, `null` where no row counts; for the open part's reads and hits the large object's counts,
median and p99; for each operation of either file's open part each class's counts, median, p90 and p99,
of the device and of the transport; for either file's open part, under `lag_us`, the largest start of a
row behind its intended send in microseconds, the device's and the transport's apart; for the open part
of a volume's run that held a read, under `held_read`, the held reads by outcome; for each rate part of
the wire, under `lost_share`, the share of its slot time that its lost exchanges held, and under
`counters`, `tenths_bytes_per_s`, `cap_bytes_per_s`, `regime` and `reasons` the two snapshots of both
ports' allowance counters as `begin` and `end` with, beside them inside `counters`, each count's rise
between the two as `differences`, the ten tenth rates of the part's first `saturation_s`, the cap of the
part's direction, the part's word, `baseline` or `peak`, or `null`, and each reason for which it names
none; for each part of the volume, under `page_open` and
`page_close`, its two readings of the statistics page and, under `page_look`, the case's look where the
part holds one; beside the header of a volume's file of the first unit's form, one whose failed page
lines hold no state or one that the call names with `--page-lines first-unit-form`, `page_lines` with the
word `first-unit-form`, and in each part of such a file both readings as failed and no look; under
`allowance` the four values as given and, for hits and for fills, the cap, the peak's term
and the threshold in body bytes a second; under `paired`, for each of the five latency rows, the
nearest-rank figure at the row's quantile over the sums of the volume's and the wire's latency at one
tape position, with the count of the positions paired and of those left out, beside `by`, the word
`tape-position` for the pairing's rule, and `unpaired`, which is `null` where the volume's open part
holds as many rows as its run holds positions and names both counts otherwise; and as its last member,
under `reference`, the reference's commit and patch set. It holds the terms of the lines and no line's
`low` and `high` as such: the least and the greatest of a wire part's ten tenths are the `low` and the
`high`, ahead of the cap, of a throughput line that the wire's part gives. It holds none of the counts by
record size that the bound on a throughput line reads.

A volume's file of the first unit's form gives pilot lines alone. `lines` knows the form from the file
where a failed page line holds no `state`, and from the call's `--page-lines first-unit-form`, which an
order takes from the build record of the volume case, where every page read returned; it refuses, at
exit 1, that word beside a failed page line with a `state` and beside a file with no page line. For a
file of that form `lines` prints no line and creates no record, at exit 1, unless the call states
`--purpose pilot`; with it, the lines are those of the file's rows and the record names the form. A call
without `--page-lines first-unit-form` beside a first unit's file whose every page read returned reads it
as a second unit's, also where it states `--purpose pilot`: the form of such a file is the order's to
state, and its pilot states both words.

The tool exits 0 once its output is written whole, 1 for an input that is unread or refused, for a
reservation that finds no memory and for a record that is not created, a path that holds an entry among
the causes, with standard output empty, 2 for a usage fault, a target other than 64-bit Linux on x86-64
or aarch64 or a SIGXFSZ that cannot be caught, and 3 where the duplication of standard output, a write of
the plan, of the lines or of the record, or the record's sync returns an error, where the two standard
streams are not compared, or where an offset of one regular file that both streams share is not read or
not moved. The record is made only with `--record` and is written and synced ahead of the lines, so at
exit 3 FILE can stand, whole or in part, and a second run takes another path.

The lines show that the two files follow the workload's tape and what the derivation gives for their
rows. The tool reads no device and no clock: that the cases ran on the pair, from the commit both headers
name, is the cell's record. `lines` reads no verdict of a raw case either, and a samples file holds no
mark of whether its case passed. A raw case writes its samples file under the path it is given with the
suffix `.pending` and gives the file that path as its last act, behind every check of its verdict, by a
link that replaces no entry. So a file appears at the path a case was given only behind a verdict that
passed, on the wire the pinger's, and a file under the suffix is the file of a run that failed or has not
ended: `lines` refuses a `--volume` or `--wire` path whose file name ends in `.pending`, with exit 1, by
the path's file name alone. A file at the path a case was given is no proof that its case passed: the
case's exit status is the verdict, since a case that fails or is stopped while it settles the name can
leave the file there, and `lines` is given the files of cases that exited 0. That the wire's responder
passed as well is read from the responder's own status. The measure rests on `raw_volume.rs`,
`raw_wire.rs`, each file of `crates/kestrike-tools/src/tools/measure_raw_pair/` whose name does not end
in `_tests.rs` and the files of the tools crate that those files name, files of the measurement library
`crates/kestrike-tools/src/measure/` among them; a workload file that lists them under `inputs` seals
them, and a change to one of them behind that seal breaks it.

The cases of `cargo test -p kestrike-tools --lib -- tools::measure_raw_pair::` make both files from the
tape of a small workload whose p99 rows each count 368 rows or more, compare each of the seven lines with
the figure computed by hand from the fixture's layout, and refuse a file that differs from the tape in
one offset, one operation, one class or one count, or that lacks a part. `cargo test -p kestrike-tools
--test tools -- measure_raw_pair::` starts the built tool and holds the exit statuses 0, 1, 2 and 3 of
`plan` with what a run writes, and of `lines` a usage fault, a samples file and a reference that are
unread or refused, the seven lines of an accepted pair where a file size limit stops the sentences on
standard error and where one file stands under both streams, and exit 3 with no line where that limit
stops the record; the library's cases hold what `lines` writes for accepted files.

## The tool measure-drive

```sh
bash scripts/tool.sh measure-drive plan --workload FILE --run RUN
bash scripts/tool.sh measure-drive dry --plan FILE --tape FILE --samples FILE
```

The tool holds the measuring driver, the in-process half of the end-to-end measure of a device kind
on a pair of hosts; the entry of 2026-12-15 under "What is committed" in `docs/DECISIONS.md` says why
the tree holds it. The driver runs a kind's seeded tape against a cache through one small client
interface, compares every returned byte with content it generates itself, and writes a samples file
of form 2. Reading that file into `MEASURE` lines is the work of the pair's measuring command, a tool
of its own ([The tool measure-pair](#the-tool-measure-pair)). The tool's usage text states the plan's
seven lines, the dry run on the stand-in client, the last members of the samples file's header and of
a row, what a phase line holds behind its stamp, the read limits and the exit statuses 0, 1 and 2;
`samples.rs` states the file's whole form. Behind `counters` and `handle_counters` a phase line
states up to three readings of the thread that turns the client's poll: `poll_turns`, the count of
its turns, which is the driver's own count where the driver's thread turns the poll; and, where a
thread of the client's runtime turns it and the client read them, `poll_cpu_us`, that thread's
cumulative CPU time in microseconds from its own clock, and on a closing line `poll_longest_us`,
its longest turn of the phase in microseconds. A reading that was not taken is absent and never 0,
the driver reads no thread's clock itself, and the stand-in's file states the count alone. Through
the interface's eighth operation the driver asks
its client for one reading of the volume's statistics page at each bound of the saturation's span,
outside the span, and writes each answer's lines as given, in the raw volume case's forms: the
open's directly ahead of the saturation's opening line and the close's directly behind its closing
line. A client that has no volume answers none, as the stand-in does and the adapter of
`kestrike-end-to-end` in a run whose settings file names no `page_command`, and its file holds
no such line; the form's number is 2 either way. With that setting the adapter answers through
two children of the program, which run the named command as `COMMAND open RUN` and
`COMMAND close RUN`: the module text of `crates/kestrike/benches/end_to_end/page.rs` states the
children, the wait of an ask, which bounds how long the program looks and not which ended command
it takes, and the form an answer is held to, and that of `program.rs` beside it what a run writes
for an ask with no answer and what the command owes, which the program cannot check beyond the
form: among it that the command ends at status 0 at the open only with no work of the open left
for the span, leaves no other writer of its standard output, ends its own processes and writes
nothing into its lines that its operator protects.
Through the interface's ninth operation the driver asks its client, ahead of each turn, whether
something asks the run to stop. At a name it takes no further turn and stops: the file holds the
open phase's opening line and the rows that had ended, and neither last line. The stand-in keeps
the provided answer of none. The adapter of `kestrike-end-to-end` answers with the name of the
signal that asked its program to stop, `SIGTERM`, or `SIGINT` or `SIGHUP` where the program was
not started with it ignored. The program then stops its client and ends at status 1 where that
stop's report holds a release; where the report holds none, the program stays and gives no exit
status. The module text of `program.rs` states where else that program reads the signal and
where it reads none.
The tool takes no `--help`: a
command line it cannot read, that word among them, prints its cause and the whole usage text on
standard error and exits 2.

The driver's own files are `client.rs`, `closed.rs`, `content.rs`, `driver.rs`, `plan.rs`,
`samples.rs`, `steady.rs` and `tape.rs` of `crates/kestrike-tools/src/tools/measure_drive/`, and
`mod.rs`, `command.rs` and `stand_in.rs` are the tool around the driver. Each file's own text states
its rules: the client interface of nine operations (`client.rs`), a key's content (`content.rs`), the
plan and the tape's reader (`plan.rs`, `tape.rs`), the run with its three phases, its read-back and
its stops (`driver.rs`, with the open loop of the steady phase in `steady.rs` and the closed loops in
`closed.rs`), the writer of the samples file (`samples.rs`), the stand-in client (`stand_in.rs`) and
the two commands with their exit statuses (`command.rs`). The driver retries no request that was
refused or failed. Every file of the
directory whose name does not end in `_tests.rs` is a sealed input of a kind's workload once the
kind's workload file names it, as `verification/measurement/targets/workload-io2-served.json` names
each of the eleven: a change of one behind the seal breaks the seal at every later commit. The
case `the_driver_s_own_files_name_paths_under_std_core_self_and_super_alone` holds the driver's own
files to the paths they may name.

The cases stand in the `*_tests.rs` files of the directory, each of which says at its head what it
holds, and run in the library's test executable
(`cargo test -p kestrike-tools --lib -- tools::measure_drive::`). The cases of `measure_drive::` of the
crate's integration target (`cargo test -p kestrike-tools --test tools -- measure_drive::`) start the
built tool. `command_tests.rs` runs the two commands on a workload of kind `io2-served` (the dry run
closes, and a second run writes the same bytes). Many of the other cases run the driver on the
stand-in behind a rig that plants faults and records what the driver asked, and read the tape and the
samples file through the repository's JSON reader. Four controls among them run a second driver,
compiled from `driver.rs` and `closed.rs` by `#[path]` beside one planted sibling and the crate's
compiled `client`, `samples` and `tape`. `planted_compare_tests.rs` also compiles `steady.rs` and
plants a `content` whose comparison is a constant false, over the crate's own generator;
`planted_loop_tests.rs` plants a `steady` that sends in a closed loop of one slot. Each control
shows the check of its property fire.

## The tool measure-pair

```sh
bash scripts/tool.sh measure-pair lines --workload FILE --samples FILE [--samples-sha256 DIGEST] [--plan FILE] [--sustained-bits-per-second N] [--targets FILE] [--record FILE] [--member NAME=NUMBER]...
```

The tool reads one samples file of the host pair into the `MEASURE` lines of the workload file's kind,
lines on standard output and notes on standard error. Behind the notes of a measuring driver's file
whose header states no debug build,
standard error also holds an observation of the steady phase, whose lines open with
`measure-pair: observed:` and are no notes: no line, note, exit status or member of the record reads
it. The tool is the judge of the end-to-end measure of a
device kind on the host pair, which the entry of 2026-12-15 on the tool under "What is committed" in
`docs/DECISIONS.md` records, and it takes no word for the class of a run. The tool's usage text states
the two forms of a samples file, the flags, each row with the notes that stand in a line's place, the
record of `--record` and the exit statuses 0 to 3. The tool takes no `--help`: a command line it cannot
read, that word among them, prints its cause and the whole usage text on standard error and exits 2.
The tool runs on Linux, where the hit gate's module is built; on another system it exits 2 with
`measure-pair: error: the run needs Linux`.

The first line of the samples file names its form. The command reads line 1 with `measure::reader` to
pick the form and refuses, as no JSON object, a first line that opens with a byte order mark, repeats a
key or holds a whole number above 2^64 - 1; the hit gate judge's `parse`, which then reads the hit gate's
header and lines, drops one such mark and keeps a repeated key's last value, so the judge takes a
header in those two spellings and this tool does not. For a measuring driver's file, `read` of
`crates/kestrike-tools/src/tools/measure_pair/driven.rs` holds each line to the form, and that file's
text states the rules. In a file that states counters it takes at most one group of page lines
directly ahead of the saturation's opening line and one directly behind its closing line, and
reads a group's first line and its lines of bins by the raw pair's parse of them, as the row of
`measure_raw_pair/raw.rs` and `raw_volume.rs` under [Rules held twice](#rules-held-twice) states.
`held` of `schedule.rs` beside it then builds the tape of the workload file and
the header's seed again with `measure::tape::write` and refuses a file that differs from it. The rows
are held to the tape last, so a file that differs in a row and in one of the points that read no tape
row is refused by the point. For the file of the open-loop hit gate's client cell, `read` of `gate.rs`
reads it through the hit gate judge's own items, as the two rows of that file under
[Rules held twice](#rules-held-twice) state. `rows.rs` computes the lines, `cap.rs` the cap of the two
throughput rows, `arrivals.rs` reads the observation, and `record.rs` writes the record and states
each of its members. Its member `volume_page` states the two readings of the volume's statistics
page around a driver's saturation span as the file's groups state them, or each side's state and
reason, and a note that the span has no attribution where the two are no pair, by the first of
six causes that holds: a side is missing, a side holds no page, a group stands in the other's
place, a side's sequence is 0, which is no publication, the close's sequence is not above the
open's, or the stamps do not run in order on the owner's clock. No such cause refuses the file or
moves a `MEASURE` line. Its member `poll` states, for each of a driver's three phases, the CPU time
that the thread that turns the client's poll took in the phase, the count of its turns in it and
its longest turn of it, as the phase's two lines state `poll_cpu_us`, `poll_turns` and
`poll_longest_us`. Each of the three is `null` by itself where it is unknown, and never 0: `cpu_us` where a line
lacks its CPU time, and `longest_us` where the closing line states none; `turns` is unknown in no
record, since `read` refuses the file where a line of a phase lacks its count or the count fell
over the phase. A CPU time that does not
move over a phase is a reading and is stated as 0. Behind
the phases stands `longest_span`, the fixed word `turn-call`: a longest turn is the call of one
turn of the polling thread. It opens at the turn's own time, which the thread reads as the turn
takes the table's work, and ends at one reading of the same clock as the call returns, behind the
turn's publication and its wakes. It leaves out the wait for the table's lock ahead of the turn's
time, the recovery of the port, the look at the port with its read of the port's counts, and the
wait between two turns. It is wall time in whole microseconds on the runtime's clock, so it holds
time in which the system had the thread off its processor; it is taken over each turn that the
phase's two lines count between them; and it is no bound on the wait of a datagram
([The longest turn](hosted-client.md#the-longest-turn)). In a file of
which any phase line states `poll_cpu_us` or `poll_longest_us`, each opening and closing line of
the three phases has to state the first and each of their closing lines the second, but for a
phase whose two lines state equal counts of turns: it counted no turn, so its closing line states
no longest turn, and one stated there is refused. Behind the form's own refusals `read` refuses
such a file at the first phase line, in the file's order, that breaks this or that closes a phase
or the read-back with a `poll_cpu_us` under its opening line's. A file that states neither reads
with both `null`, and a header whose `members` name one of the three readings is refused. The two
times leave the form's number at 2, and a `measure-pair` built before it read them refuses a file
that states either as no phase line of the form.

The cases stand beside the tool's files and run in the library's test executable
(`cargo test -p kestrike-tools --lib -- tools::measure_pair::`). They make a driver's file from the tape
of a small workload of the kind `io2-served` and a file in the hit gate's form for the same workload, in
a scratch directory; the cases of `driver_file_tests.rs` and `held_slot_tests.rs` read a file that the
measuring driver itself wrote on its stand-in, and one case of `gate_tests.rs` reads the file that the
hit gate's cell wrote in a simulated run, kept as
`crates/kestrike/src/net/host_pair_tests/fixtures/hit-gate-samples.jsonl`. `schedule_tests.rs` and `gate_tests.rs` change one point of a file for each refusal,
`rows_tests.rs` holds each figure to the samples of the file, and `schedule_tests.rs` and
`rows_tests.rs` each hold one control, a case that plants a fault and must fail by its named assertion.
The cases of `measure_pair::` of the crate's integration target
(`cargo test -p kestrike-tools --test tools -- measure_pair::`) start the built tool, among them with
`--record` under a soft file size limit below the record's size, where it exits 1 with no line and
leaves no entry, beside a run without the limit that writes the record, and with standard output on a
file at its soft file size limit, where it exits 3 with the record standing; and the library's case
`stream::tests::a_tool_without_its_file_size_handler_writes_its_diagnostic_with_the_signal_blocked`
holds the entry's line for a SIGXFSZ that cannot be caught.

## The tool measure-compare

```sh
bash scripts/tool.sh measure-compare rows --lines FILE --baseline FILE --targets FILE
```

The tool holds the `MEASURE` lines of one run of the end-to-end benchmark against the benchmark's
recorded baseline, with each row's sealed noise floor as the tolerance. `--lines` is a file of the
run's `MEASURE` lines alone, as `measure-pair lines` prints them, `--baseline` the record and
`--targets` the targets file of the record's kind; each holds at most 1 MiB. Of a line the tool
reads its `target`, its `value` and the marks under `members`, and nothing else: it does not show
that the pair program wrote the line. The tool writes no record of its own and names no device
kind: the record's `kind`, the targets file's and the prefix of every target agree, or the input
is refused. No input states the digest of the workload that the run played, so the tool cannot
tell a run of another workload from a run of the record's: its caller holds the run's workload
file to the record's `workload_sha256`, as the client case of the hardware profile `end-to-end`
does ahead of its first child (`crates/kestrike/src/net/host_pair_tests/end_to_end.rs`). The tool
opens the record and the targets file by path, behind that case's read of them, and a lines file
that the case writes; the workload file is the pair program's. On a run that failed nowhere
before, the case reads the record, the workload file and the targets file again in turn, behind
the comparison's end and the look for its closing line, and fails at the first whose bytes have
another SHA-256 than at its first read. It does not see a file that is replaced and put back
between the two reads, or one that changes behind its own second read.

The record is one JSON object of ten members and no other: `form`, the whole number 1; `kind`;
`hosts`, with `client`, `owner` and `volume`; `workload_sha256`; `seal`, with `id` and `sha256`;
`commit`; `runs`, five entries on five seeds, each with `id`, `seed`, `values`, a number for each
target, and `sizes`, an object; `gate_runs`, five ids; `rows`, one or more, each with `target`,
`figure` and `spread`; and `floors_read_on`, a text. `hosts` states the instance type of the client
and of the owner and the volume's type, each as a text, and never a name, an address or an id of a
host, since the record is a committed file of a public tree. `read` of
`crates/kestrike-tools/src/tools/measure_compare/record.rs` refuses a record where a member is
missing, unknown or of another type, where `rows` and a run's `values` name different targets,
where a `figure` is not the median of its target's five values, written as the token of a run, and
where a `spread` is not their greatest less their least.

The tool reads each number with `measure::reader`, which keeps a number's token, and compares in
exact decimals (`crates/kestrike-tools/src/decimal.rs`). A whole number is read by its digits,
and one of digits alone is refused above 2^64 - 1. A number with a fraction or an exponent is
refused where its token holds more digits than a double carries or states a value beyond a
double's range, so a record whose row's five values lie so far apart that no such token states
their spread is refused by the spread's path. Its usage text states the two lines it prints,
`COMPARE` for each row of the record and the closing `COMPARED`, the five words of a row
(`no-target`, `no-line`, `head-lead`, `worse` and `clear`, of which a row takes the first that
holds) and the exit statuses: 0 where every row is `clear`, 1 where a row is not, where an input
cannot be judged, with standard output empty and one diagnostic on standard error that names the
file and the reason, and where standard output does not take the report, and 2 for a usage fault.
A diagnostic is written as a best effort, and a path or a member's name that holds a line feed is
written as it stands. A closed standard output takes no byte and leaves the status as the rows
give it. A line that carries the mark `no_install` or `no_digests` is an input that cannot be
judged; a row of [Rules held twice](#rules-held-twice) names the pair program's files that
declare the marks' names, write a mark on a line and give a run its mark. The tool takes no
`--help`.

The cases stand beside the tool's files and run in the library's test executable
(`cargo test -p kestrike-tools --lib -- tools::measure_compare::`): a table over a hand-written
record that lacks one member in each row, a boundary table for both directions and a property over
drawn rows against a predicate over whole thousandths, and three controls, each a case that plants
a wrong reader or a wrong comparison and must fail by its named assertion. The cases of
`measure_compare::` of the crate's integration target
(`cargo test -p kestrike-tools --test tools -- measure_compare::`) start the built tool over the
recorded artifacts of `crates/kestrike-tools/tests/measure_compare/`.

## The tool lane-supervise

```sh
bash scripts/tool.sh lane-supervise [--drain] [--end FILE] LIMIT COMMAND [ARGUMENT ...]
```

`deadline` of `scripts/rust-lane.sh` starts each of its commands through this tool, by the launcher's
path from the lane's starting directory, and waits for the tool. The tool ports no script, so its name
follows no script's stem. It starts `COMMAND` as its own child at the head of a new session and process
group, with the tool's standard streams, environment, working directory and descriptors, and is that
child's only waiter. `--drain` is read as the first word alone, and `--end FILE` as the two words
behind it, or as the first two where no `--drain` stands.

`--end FILE` states the command's end apart from the tool's exit. The tool creates `FILE` ahead of the
command's start, exclusively, so an entry that stands at the name is left as it is and starts no
command, and it writes one line to the file behind its reap of the command: `exit <code>` for a command
that exited, or `signal <number>` for a command that a signal ended. The line is the status the reap
read, at the command's own end, behind a drain and behind a stop at the limit or at a signal alike. A
tool that made no reap writes no line, and a tool that ended ahead of its reap leaves the file empty:
a caller whose wait for the tool returns 137 reads `signal 9` for a command that SIGKILL ended under a
tool that stated it, `exit 137` for a command's own exit, and an empty or absent file for a tool that
SIGKILL ended, whose command may still run. A line that the tool could not write gives exit 125 with
`deadline: the end of <command> (<ID>) was not written to its end file: <error>`, so no caller reads a
living tool's 137 beside an empty file. The command inherits no descriptor of the file.

The create runs on a thread of the tool's own, and the write and the close of the file behind it run on
a second, which owns the file from the write on. The tool waits for each thread's answer up to 10
seconds (`STATED`) on the monotonic clock, counted from the hand-off of the call to its thread, with
one attempt. A create that has not returned at the bound starts no command, and the tool exits 125 with
`deadline: the end file <FILE> of <command> was not created: the call did not return within 10s; <command> is not started`.
A write or a close that has not returned at the bound finds the command reaped, and the tool exits 125 with
`deadline: the end of <command> (<ID>) was not written to its end file: the call did not return within 10s`.
A close that fails behind its write gives the same exit with the close's error.
The tool's exit sends the thread that the call still holds SIGKILL, with the process's other
threads. Behind a 125 for the create the name holds the entry that already stood there, which the tool
leaves as it was, or no entry, or an empty file where the create completed behind the bound, which the
thread that made it then closes. Behind a 125 for a write
the file is empty, holds the first bytes of the line where the write failed part way or was cut at the
bound, or holds the whole line where the write completed between the bound and the exit or where the
close failed or held. The word `killed` of `lane-read` reads a part of the line as no stated end. A run
that writes no line, one that started no command or read no exit, closes the file behind the run on a
thread of its own, inside a wait of the same 10 seconds. A close that passes keeps the run's own exit,
and one that fails or has not returned at the bound gives 125 with
`deadline: the end file <FILE> of <command> was not closed: <error>`.

`LIMIT` is one or more digits, an optional `.` with zero or more digits behind it, and at most one of
`s`, `m`, `h` and `d`; without a unit it counts seconds. A fraction counts in the unit of its number, so
`1.5m` is 90 seconds, and a part below a nanosecond rounds up to one. Every form that `seconds_of` of
the lane script admits is such a limit. The limit counts on the monotonic clock from the reading the
tool takes once its wait for the command's start has found the start returned.

The ends:

- The command ends inside the limit: the tool reaps it and exits with its exit status, or with 128 plus
  the signal's number for a command a signal ended. With `--drain` it first clears the group the command
  led: SIGTERM to the group, a wait of up to 30 seconds while a pass over `/proc` finds a running member
  of the group or fails, SIGKILL, and a wait of up to 10 seconds behind the SIGKILL until a pass finds
  no running member. Without `--drain` the group's other members get no signal.
- The limit passes: the wait takes its last reading of the command's state behind a clock reading
  that found the limit spent. Where that reading finds the command running and no signal is
  recorded, the tool takes one further reading. A further reading that finds it running
  prints `deadline: <command> passed <limit>; stopping it` on standard error, with the command's first
  word and the limit as given, and clears the group: SIGTERM, a wait of up to 30 seconds for the
  command's end and for the end of the group's other members, SIGKILL, and inside 10 seconds behind
  it the command's end, a pass that finds no other running member, and the reap.
  The tool exits 124.
  A caller reads the stop from that code: a reader can count on the line within one second or not at all, as
  on each of the tool's lines, so a run that ends with 124 can hold no such line.
  A command that either of the two readings finds ended returns its own status,
  whatever the clock reads.
- SIGTERM, SIGINT or SIGHUP is recorded when the tool judges its wait for the command: the tool
  clears the group as at the limit, prints no line of the limit, and exits 128 plus the signal's
  number. The record comes ahead of an ended command: a signal recorded while the command ends
  still reaches the group's other members, and the tool exits 128 plus the signal's number, with
  `--drain` or without it. A signal recorded ahead of the start starts no command and gives the same
  exit where the probe passes and, with `--end FILE`, the create and the close of the file pass: a
  failure of one of those gives 125 in its place. A signal that arrives during a drain ends the drain's wait of 30 seconds: the `KILL` goes out,
  the wait behind it runs as in every drain, and the
  tool returns the command's status. A signal that arrives while the tool stops a command at its
  limit changes nothing, and the tool exits 124. A signal that is ignored when the tool starts
  stays ignored, for the tool and for the command.
- Exit 125 with `deadline: <reason>; <command> is not started` and no start: a limit of another form,
  or one the monotonic clock cannot add to its reading with a day to spare; an ignored SIGCHLD or one
  with `SA_NOCLDWAIT`; handlers that cannot be installed; an end file that was not created, with
  `deadline: the end file <FILE> of <command> was not created: <error>; <command> is not started`,
  where the error of a create that outlasts its 10 seconds is `the call did not return within 10s`; a
  kernel that refuses the state reading.
  Ahead of reading its arguments the tool sets SIGXFSZ to ignored, so a write past the soft file size
  limit fails with `EFBIG` in place of ending the tool; where that setting fails, the tool exits 125
  with `deadline: SIGXFSZ was not ignored: <error>; no command is started`.
  Ahead of the start the tool forks a child that exits at once and makes the reading of it: the
  reading must answer that the child has ended, inside 10 seconds, and the tool then reaps the
  child. A failed reading, an answer of `ECHILD` for that unreaped child, a child that reads as
  running to the bound and a failed reap each start no command. On another system than Linux the tool prints `deadline: lane-supervise needs Linux` and
  exits 125. A call without a limit or a command prints
  `deadline: usage: lane-supervise [--drain] [--end FILE] LIMIT COMMAND [ARGUMENT ...]` and exits 125,
  with no end file made.
- Exit 127 with `deadline: <command> is not started: <error>` for a program that no file names, and
  126 for every other failed start.
- The launch is cut. The tool starts the command on a thread of its own and waits for the start's
  return up to 60 seconds (`LAUNCH`) or a recorded SIGTERM, SIGINT or SIGHUP. The start returns once
  the kernel has closed the child's close-on-exec descriptors inside `execve`, so the bound covers the
  child up to that point, and the time `execve` takes behind it counts under the command's limit only
  from the reading the tool takes once its wait has found the start returned, and
  ends at a recorded signal. A child that stalls ahead of that point, in a program on a file system
  that does not answer, holds that thread alone. At the bound the tool prints
  `deadline: the start of <command> passed its 60s; stopping it`. At the bound and at a recorded
  signal the tool waits up to 10 seconds for the start's return. In each turn of that wait, until a
  reading or a `KILL` has settled the child's stop, it reads a close-on-exec pipe whose write end
  the child inherited at its fork and whose own write end the tool closed once the child had
  reported its ID. A read that would block shows a writer. The tool then attempts SIGKILL through a
  process descriptor that it opened on the ID the child reported from behind its `setsid` and
  checked with `waitid` to name its own child, and it makes the attempt again in the next turn where
  the attempt failed or no descriptor stood. The tool clears the group of a child that took that
  `KILL` once the start hands it back, SIGTERM and SIGKILL with no grace and the wait of up to 10
  seconds behind the `KILL`, and reaps it. A read that meets the pipe's end shows that every writer
  has closed: the child has called `execve` or ended, and inside the 10 seconds of the wait it gets
  no signal from that reading until the start hands it back. Two ends of the wait bring the SIGKILL
  attempts stated below with no hand-back: a start that stays out to the end of those 10 seconds,
  and a thread that starts the command and ends with no answer inside them. Any other answer of
  the read shows neither, and the tool attempts no SIGKILL on it. The
  tool stops the group of each child that the start hands back and that took no such `KILL` as it
  stops a running command's: SIGTERM, a wait for the command's end and for the end of the group's
  other members, SIGKILL, the wait of up to 10 seconds behind it, and the reap. The wait between
  the `TERM` and the `KILL` ends at the first reading that finds the command ended and no running
  member of its group. Its deadline stands 30 seconds behind the cut, a clock reading the tool takes
  at the cut ahead of any line it writes about it, so the time the start stayed out counts inside
  the 30 seconds; the 10 seconds behind the `KILL` have their own deadline. A process other than the child that holds a copy
  of the write end, as a child that another thread of the same process forks does until its own
  `execve`, keeps the read at a writer, and the tool reads the command as ahead of its `execve` for
  that long; the tool itself forks from no other thread while the pipe stands. Where the start has
  not returned at its 10 seconds, the tool attempts SIGKILL for the child's process group through
  the descriptor, which Linux 6.9 and later take, and for the child alone where that attempt fails
  and no earlier `KILL` went out. A tool that holds no descriptor at that point, or at the reading
  that finds the starting thread ended, makes one more attempt to open and check one, and a tool
  that then holds none sends no signal. The reading and the
  `KILL` are two calls, so a child whose `execve` completes between them takes the `KILL` in its
  first instants.
  A pause of the wait of up to 60 seconds for the start's return that fails cuts the launch as
  well, with
  `deadline: the start of <command> cannot be awaited: <error>; stopping it`.
  A pause of the 10 seconds behind the cut that fails is followed by the next reading at once.
  It exits 128 plus the signal's number for a launch that a signal cut, where the child ended and was
  reaped or the start then failed, and 125 for a launch cut at its bound or at a failed pause, also
  beside a recorded signal, and for a cut that did not complete; a start that has
  not returned 10 seconds behind its stop prints
  `deadline: the start of <command> did not return 10 seconds behind its stop; <command> may run`.
  Where the thread that starts the command ends with no answer, the tool cannot tell whether a
  command started. At the reading that finds the thread ended, inside the wait for the start's
  return or inside the 10 seconds behind a cut, the tool makes the SIGKILL attempts of a start that
  stays out, prints
  `deadline: the thread that starts <command> ended with no answer; <command> may run`
  and exits 125, also beside a recorded signal.
  The thread that forked the command lives until the tool has reaped the command or returns, so a
  parent-death signal the command requests is sent at that point and not at the start's return.
  A thread that starts the command and ends with no answer is the exception: the kernel sends that
  signal when the thread ends.
- Exit 125 for a command whose exit the tool did not read: another waiter reaped it, a state reading
  failed, or the reap found it running. The line names the command and its ID. The same exit stands
  for an end that the tool read and could not write to its end file, a write or a close of the file
  that fails or outlasts its 10 seconds among them, and for the end file of a run with no line whose
  close fails or outlasts its 10 seconds, in place of the run's own exit.
- Exit 125 for a drain or a stop that did not complete: a `KILL` that was not sent, a reading ahead
  of a signal that found the command gone, a failed state reading, the reading ahead of the `TERM`
  among them, a command still unreaped 10
  seconds behind its `KILL`, or a member of the group that a pass still finds running 10 seconds
  behind the `KILL`, where a pass that still fails counts as such a member; the tool makes its reap
  of the command ahead of that exit, but for a stop whose wait behind the `KILL` did not read the
  command's end. The 125 stands in place of the command's status behind a drain, of 124
  at the limit and of 128 plus the signal's number at a signal, and the tool's line names the step
  that failed. The lane's Kani loop breaks on 124, 125, 129, 130, 137 and 143, and `kani-compare` ends
  behind an arm that exits 125, 129, 130, 137 or 143. Both loops read the code alone, so a command's
  own exit of that number stops them as well. The batches and the two arms run in one target
  directory. Behind a 125 a member of the group that was not cleared can still run, and behind a 137
  the command of a tool that SIGKILL ended can still run. Each batch and each arm runs with an end
  file in the evidence, `<stem>.end` beside the batch's `<stem>.exit` and `compare-<arm>.end`, and
  behind a wait that returns 137 the lane starts the word `killed` of `lane-read`
  ([The lane's reads](#the-lanes-reads)), which reads the file and prints one line under
  the batch's or the arm's name that says what the file states: the command's end by SIGKILL, where the file
  holds `signal 9`; the supervisor's end by SIGKILL, where it is empty or absent or holds another stated end; and
  no end, as unknown, for a file that the word could not read or that holds any other content. `exit 137`
  reads as the command's own exit. The tool returns 129, 130 and 143 for a command it stopped at SIGHUP,
  SIGINT or SIGTERM, behind its clear of the command's group, and for one that the signal ended. The
  batch loop, whose `--drain` clears the group ahead of those codes as well, ends the run at them as at
  the signal's stop. In `kani-compare`, whose arms run without `--drain`, the other members of the
  group of an arm that the signal ended get no signal from a tool that recorded none itself, and they
  can still run. The Kani judge refuses a run that stopped at 130 or 143 as an interrupted run, with
  judgment code 3. A run that stopped at 125, 129 or 137 ahead of its last planned batch leaves a run
  record that is not marked complete, which the judge refuses with judgment code 2. Behind a last or
  only planned batch that exits one of those codes the record is marked complete, and the judge
  refuses the first batch in planned order that fails a check of `judge_batch`. Inside a batch
  `judge_batch` returns its first failed check: it checks the exit code behind the `Complete` line and
  ahead of its last check, that the output holds the harness starts and results and then ends with
  `Manual Harness Summary:` and the `Complete` line.
  The TLC and Verus lanes fail at 125 ahead of their judgments, with 125 in `exit.txt` and
  `the exit of the model check was not read, or its stop did not complete (125); the lane judges no run behind it; see tlc.txt`
  (`the Verus run` and `verus.txt` in the Verus lane). They fail at 129 and 137 as well, with the
  code in `exit.txt` and
  `the model check ended with <code>, a stop by SIGHUP (129) or SIGKILL (137); the lane judges no run behind it; see tlc.txt`;
  130 and 143 go to the judges, which read them as an interrupted run. The controls of the ThreadSanitizer, Miri and
  fuzz lanes fail at 124 and 125, and at 129, 130, 137 and 143 with
  `ended with <code>, a stop by SIGHUP (129), SIGINT (130), SIGKILL (137) or SIGTERM (143)`: the tool
  returns 129, 130 and 143 for a command it stopped at a signal and for a command the signal ended,
  137 is the code of a command or of a tool that SIGKILL ended, which these lanes run with no end
  file to tell the two apart, and a control passes
  on its own nonzero exit alone. `fuzz-credit control` and the Miri credit's control rule
  (`control_gaps` of `crates/kestrike-tools/src/verify_receipts/controls.rs`) refuse the same six
  codes for a recorded control. A tool that another signal ends, one it does not record, gives the
  lane 128 plus that signal's number, which a control still reads as its own exit.

A caller that names no end file cannot tell the tool's 124, 125, 126 and 127 from a command's own exit
of the same number, and the launcher's own 126 and 127 read as the command's. An end file holds
`exit <that number>` for a command's own exit of it, and no line where the tool started no command, so
it tells the tool's 126 and 127 from a command's own. Of 124 and 125 a file that this run created
leaves one case open: the whole line `exit 124` beside 124, or `exit 125` beside 125. Such a line is
the status the reap read, and it stands behind a command's own exit of that number and behind the
tool's own code alike. With an end file the tool gives 124 for a stop at the limit only where the reap
read a status and the write and the close of the file passed, and that status can itself be
`exit 124`. The line `exit 125` beside 125 shows only that the reap read that status and the write
passed: the tool gives its own 125 behind such a write for more causes than one, a drain or a stop
that did not complete and a close that failed behind the write among them.
In such a file, beside 124 every other whole line, and beside 125 every other whole line or no whole
line, shows the tool's own code.

Each state reading is `waitid` with `WNOHANG | WNOWAIT` on the child's ID (`answered` of
`crates/kestrike-tools/src/process.rs`), called again while a signal interrupts it, up to 32 calls;
the 32nd `EINTR` in a row is a failed reading. It reads no `/proc` record and reports a command ended once
its last thread has. Each signal goes to the group by the child's ID directly behind such a reading
that finds the child unreaped, so the ID names the child's group, and a reading of `ECHILD` ends the
signals. The pass over `/proc` for the group's other members runs only where the `NStgid` line of
`/proc/self/status` holds the tool's one ID (`own_view` of the same file). The pass asks `getpgid` for
the process group of a listed ID and reads the `stat` record of an ID the kernel places in the
command's group, so the record of a process outside the group fails no pass. Where that record is
missing, the pass asks `getpgid` for the ID once more: an ID that then names no process or another
group has left, and one that the kernel still places in the group fails the pass. The pass opens
a record with `O_NONBLOCK` and `O_NOCTTY`, reads the type of the opened descriptor and fails at
one that is no regular file, so a FIFO at a record's name fails the pass where a blocking open
would hold it. The pass takes a record that ends in a line feed and holds, behind the command
name, each field from the state through the thread count and whatever fields the kernel writes
behind that count, each of a byte or more. Every other record fails the pass, so a record that
a read cut short is no answer. A pass that fails counts as
a member that runs for that pass alone: the wait goes on, and a later pass that finds no running
member ends it. Where the wait reaches its bound behind a pass that failed, the tool says so, with
the whole seconds that passed since the `TERM`. The bound stands 30 seconds behind the `TERM`, and
for a child that a cut launch hands back 30 seconds behind the cut.
Behind the `KILL` the wait takes its passes the same way for up to 10 seconds, and where it
reaches that bound behind a pass that failed or found a running member, the tool says so and
exits 125. The 10 seconds count from a clock reading the tool takes directly behind the clearing,
behind its `KILL` or the attempt that sent none, and ahead of the line it writes about the
clearing, so the tool's wait for that line's writer, up to one second, runs inside them. Where the
clearing sent no `KILL` and the command runs on to that bound, the tool prints
`deadline: <command> (<ID>) stays unreaped 10 seconds behind the clearing that sent no KILL`.
Every wait reads the
monotonic clock. The tool writes each line from a thread of its own and goes on after one second where
standard error takes no byte.
A write that the second finds unfinished is left to its thread, which the tool's exit ends: a reader can
count on a line within one second or not at all, and a write that is only late can leave no line, since the
wait cannot tell it from a blocked one.
The tool ignores SIGXFSZ from its start, so a line written to a standard error
at its file size limit fails with `EFBIG` and the stop goes on; the command starts with SIGXFSZ at its
default action. A `TERM` that the kernel refuses for the group, with `ESRCH`, `ECHILD` or any other
error, skips the wait: the `KILL` goes out behind
its own reading, and the tool's line says that the `TERM` was refused and the group got its `KILL`.
The child is unreaped at each signal and so a member of the group it leads, which makes `ESRCH` for
that group a refusal: a `KILL` answered with `ESRCH` was not sent, and the tool exits 125. Where the
state reading ahead of the `TERM` fails, no `TERM` goes out and the wait is skipped as well: the
`KILL` goes out behind its own reading, the tool prints
`deadline: the state of <command> (<ID>) was not read ahead of its TERM: <error>; the group got its KILL and no TERM`,
makes the wait behind the `KILL`, reaps the command and exits 125, at the limit, at a signal and
behind a drain. A reading ahead of the `KILL` that fails leaves the `KILL` unsent. A reading inside
the wait between the `TERM` and the `KILL` that fails ends that wait. Where the `KILL` then goes out behind
its own reading, the tool prints
`deadline: the state of <command> (<ID>) was not read inside the grace behind its TERM: <error>; the group got its KILL`
and makes the wait behind the `KILL` with its passes. It exits 125 behind each of these failed
readings.

Each wait reads the clock ahead of each reading of its state. A wait that ends because its bound
expired ends behind a reading that began with the bound spent, so a line that names a bound follows
a reading that began at or behind it. Behind a reading the wait reads the clock again and asks for a
pause of at most the time left, and for none where nothing is left.
Between two readings of a wait the tool pauses by one `clock_nanosleep` call on the monotonic clock
(`paused` and `polled` of `crates/kestrike-tools/src/tools/lane_supervise/poll.rs`): 0.5 milliseconds
at first, doubling up to 20 milliseconds, and up to 100 milliseconds in the waits of a stop. A pause
that a signal interrupts returns to the wait, which reads its limit and the signal record again, so a
kernel policy that answers every pause with `EINTR` holds no wait past its bound: the wait then reads
with no pause. A pause that fails with another error ends the wait for the command: the tool prints
`deadline: the state of <command> (<ID>) cannot be read: the pause between two readings failed: <error>; stopping it`,
clears the group, reaps the command and exits 125. In the probe ahead of the start such a pause
starts no command, and the probe still reaps its child. The waits of a stop, of a drain, of the
probe's reap and of the end file's create, write and close take their next reading at once where a
pause fails and still end at their bounds. The
wait for a line's writer ends at a failed pause.

The lane's shell keeps two waits, since only a shell reaps its own child. `deadline` starts the tool in
the background and calls `wait` for its ID. `on_signal` sends the tool SIGTERM by the job
specification `%?lane-supervise` and calls `wait` for it
where the `kill` returned 0. The lane then exits 125 where that `wait` returned 125, the tool's code for
a stop that did not complete, and 143 behind every other stop. `exit.txt` holds 143 in both, the
record that a receipt reads as an interrupted run, unless the handler could not write it: where its
write fails, or its unlink of the entry at `exit.txt`, the handler leaves the name as
it stood, still stops the tool, prints the cause on its standard error behind that stop and exits with
that code. The handler writes the record ahead of its stop of the tool. Each of the two waits ends when the tool does: inside
the two waits of the probe ahead of the start, 10 seconds each, the 60 seconds of the launch, the
limit, 30 seconds of grace and 10
seconds of reap, or 30 seconds of drain and 10 seconds behind the drain's `KILL`, and up to one second
for each line the tool writes outside those waits; the tool's wait for the writer of a line that it
writes between a `KILL` and the wait
behind it runs inside that wait's 10 seconds. A wait that runs to its bound ends behind one reading that began with the
bound spent. The length of that reading, and of a reading that began ahead of the bound and ends behind it, stands outside the sum. A stop that arrives inside the launch ends the tool inside two waits
of 10 seconds, or inside the 30 seconds of grace and the 10 seconds of reap where the command's
program had started, and with `--end FILE` inside a further wait, for the write and the close of the
file or for its close alone. The
launcher's steps ahead of the tool's start stand outside the limit and have no bound of the tool's.
With `--end FILE` two more waits stand in that sum, each of up to 10 seconds on the monotonic clock
(`STATED`): the wait for the exclusive create of the file, ahead of the probe, and one wait behind the
run, for the write of its one line and the close of the file behind the reap, or for the close alone
in a run that writes no line. Each runs on a thread of
its own, so a file system that holds one of those calls holds that thread alone: at the bound the tool
writes its own line to standard error and exits 125. The write and the close behind it share one wait,
so a close that holds gives that 125 beside an end file that holds the command's line. The
tool's exit sends the held thread SIGKILL. By the kernel's source a call in a wait that a fatal signal
ends returns there, and the shell's wait reads the 125 behind the tool's exit, in which the kernel
closes the tool's other descriptors as well; a call that the kernel holds in an
uninterruptible wait keeps the exit status from the shell's wait until the call returns, behind the
tool's line.

Limits. A member of the group under another user ID, or one that left the group, gets no signal the
tool can send. A pass reads a member under another user ID where `/proc` shows its record, so the
stop or the drain exits 125 while that member runs; a member that left the group stands outside every pass. No case ran
with a member under another user ID. A `/proc` that refuses a member's record to the tool fails each
pass, the waits run to their bounds, 30 seconds behind the `TERM` (behind the cut for a child that
a cut launch hands back) and 10 seconds behind the `KILL`, and the tool exits 125: by the kernel's source a mount
with `hidepid=1` refuses the record of a process the tool
may not trace. The wait behind the `TERM` ends ahead of its 30 seconds at a signal recorded inside a
drain, and a child that took the `KILL` of a cut launch gets no grace. A `/proc` that leaves such a member out of its listing, as `hidepid=2` does, hides it
from the pass. No case ran under either mount. No case holds a member that outlasts a `KILL` the
kernel took: the unit case of that end scripts the pass. A command
that SIGKILL does not end inside 10 seconds stays unreaped, and the tool says so and exits 125. A tool that
SIGKILL ends leaves its command running. No case holds a thread of an end file's call in the kernel:
the unit cases of the bounds script a create, a write and a close that sleep past a bound of 5
seconds.

The cases of `crates/kestrike-tools/tests/lane_supervise.rs` run the built binary over the host's `bash`
and `sleep`; two of them take 30 seconds each, the length of the grace. The lane's cases start the
tool through the launcher or through a stand-in launcher: `supervising` of
`crates/kestrike-tools/tests/rust_lane/tool.rs` gives a stand-in the line that starts the tool of the
binary Cargo built for the test executable.

## The tool activation-records

```sh
bash scripts/tool.sh activation-records check --record FILE [--commit REV] [--operator FILE] [--partial]
```

The tool checks a step record of `docs/runbooks/failover/RB-activation.md` against the runbook at a
commit, and a pass prints which of three the record is: `handed over`, `two-person` or, with `--partial`
alone, `partial: closed A; in part B; open C`. The
marked step is the one step whose Effect item holds `TWO-PERSON-REQUIRED`: the runbook's two-person
decision, which no agent runs and no agent signs. The record itself lives outside the repository. The
repository holds the checker and fixtures with made names.
`bash scripts/tool.sh activation-records -h` states the record's form and every rule: the strict check
and the check under `--partial`, the operator file that `--operator` names, the line a pass prints, each
refusal, the exit statuses 0, 1, 2 and 120, and the one strict form of the runbook, as a table. A pass
over the fixtures shows nothing of a real record.

The tool's directory `crates/kestrike-tools/src/tools/activation_records/` holds the tool's entry with
its reads of Git and its exit statuses (`command.rs`), the reader of a runbook (`read` of `runbook.rs`)
over the one pass that holds the text to its strict form (`form.rs`), the record's form (`record.rs`),
the operator file (`operator.rs`) and the rules (`check.rs`). `runbook.rs`, `record.rs`, `operator.rs`
and `check.rs` each have their unit cases, and those of `runbook.rs` hold the rules of `form.rs`.
`runbook.rs` also holds `step_span` and `field_span`, which the step and field cuts of
[the readiness word tables](#the-readiness-word-tables) call and the tool's own reader does not.
The other readers of a step in the tools test
target keep their own rules, `steps_of` of `crates/kestrike-tools/tests/readiness_access/scans.rs` among
them, which ends a step at a visible heading of level one to three. The cases of
`crates/kestrike-tools/tests/activation_records/` start the built binary in a scratch repository that
holds a fixture runbook at a commit: beside the three cases that the rule of `AGENTS.md` on the
step-record checker names, the inputs that leave a record or a runbook unread, a replace ref, a partial
clone that lacks the runbook's object, and the checkout's own runbook, on which the reader finds one
marked step and the tool refuses every signer where no operator file is given and, with one, prints
`two-person` for a record that two persons sign whom the file lists for the step's two role slots.
Beside the built binary
the cases start Git, which makes the scratch repositories and a partial clone of one over `file://`,
`/usr/bin/mkfifo` and `env --ignore-signal=CHLD`, and they open `/dev/full` as a stream the tool cannot
write to. The tool runs on Linux, and its modules and cases are compiled on Linux
alone: on another system the tool exits 2 with
`activation-records: error: the check needs Linux`. No hook row and no workflow step starts the tool.
Its cases run with the crate's cases, and alone by the command that the same rule of `AGENTS.md` gives.

## The tool build-record

```sh
bash scripts/tool.sh build-record write --directory DIRECTORY
```

The tool makes one release build of the seven programs a release ships and writes one record of it,
`DIRECTORY/build-record`, which names each output by the SHA-256 of its file, with the commit the build
was made from and the format set that each output but the owner's printed. The programs are `kestrike-bind`,
`kestrike-client`, `kestrike-inspect`, `kestrike-record` and `kestrike-soak` of the package `kestrike`,
`kestrike-owner` of `kestrike-aws` and `kestrike-reconciler` of its own package.
`bash scripts/tool.sh build-record -h` states each step, the record's lines, each refusal, the exit
statuses 0, 1, 2 and 120 and what a record does not show. The entry of 2026-12-30 under "Failover
rollout" in `docs/DECISIONS.md` holds the choices behind it with their reasons, and
`docs/decisions/2026-12-31-1058-build-record-syncs.md` amends its choices (5) and (6), on the two syncs
of the record's write and on a last line that no line feed ends.

`DIRECTORY` is an absolute UTF-8 path at which nothing stands, with no `.`, no `..` and no brace. The run
makes it with mode 0700 and gives it to Cargo as the target directory and as the build directory, so no
unit of an earlier build stands there, and it starts one `cargo build --locked --release` for each of the
three packages, each program by `--bin` and with no feature word: one build of the three would turn on
features of shared crates that a package's own default build leaves off. Start the tool with no profile
value and no other variable that shapes a build in the environment, as the tool `end-to-end-inputs` is
started: it refuses them through the same check, ahead of any start of Cargo, and it refuses an ignored
SIGCHLD. The build is a release build of every crate of the three packages under link-time optimization
and takes the time and the memory of one.

The run reads the checkout's commit and whether a tracked file differs from it, ahead of the builds and
behind them, with `GIT_DIR=.git` and no other variable whose name opens with `GIT_`, and gives the commit
to each build as `KESTRIKE_SOURCE_REVISION`. It takes each output from Cargo's messages: the one
executable of the program's bin target whose message reads `fresh` false, inside `DIRECTORY`. It
computes the output's SHA-256, starts the output by its path with an empty environment and no standard
input, once with `--version` and once with `format-set`, and takes a print only at status 0 under the
digest it computed. The owner's output is started once, with `format-set`, and must refuse as a default
build does, with status 2 and an empty standard output: the record gives it the print of the same
build's inspector under both digests and says `because=it-prints-none`. Where the checkout or one output
is refused the run prints a line that opens with `refused:` for each cause, writes no record and exits
1; the directory then holds what Cargo built. A branch with no commit is such a refusal, by the one end
that Git gives for it, status 1 and no output of `git rev-parse --verify --quiet HEAD`; every other end
of that read without a commit's name, over a `.git` that is no repository as by a signal, is Git's
failure and ends the run at exit 2 with Git's status. The record's text is written to a new file of
the name `build-record.writing` in the directory, which is synced, linked at `build-record` and then
removed, and the directory is synced behind the removal, so the record's name stands only behind a
whole write; the help states what a failed write can leave.
No line of the tool holds a byte that Cargo, Git or an output printed, apart from a commit's name and
from the lines of the screen of a shaped build, which name the variables and the entries of Cargo's
configuration that it refuses.

`kestrike-inspect formats built --record FILE [--laid FILE]... [--printed FILE]...` reads the record.
It refuses a record that is not of the form whole, one that gives `because=it-prints-none` to another
output than `kestrike-owner` or whose owner's line names another digest than that of `kestrike-inspect`
among them, computes the SHA-256 of each laid file itself,
matches the file to an output by the last name of its path, and holds each captured print to the
record's set of the print's digest. It exits 0 only where every output has an equal laid file and every
capture given is equal.

A record states what one run did on one host. It holds no signature, so it cannot show who wrote it,
and it names neither the toolchain nor the native install of its build. Git's status passes over an
entry that the index marks assume-unchanged. The run waits for Cargo and for each output it starts with
no limit of its own, so an output that hangs holds it. No record of a real build is committed: the
fixture `crates/kestrike/tests/support/build_record/` holds a record written by hand, the 26 rows of
its sets and `programs.rs`, the text in Rust source of the seven scripts that stand in for outputs and
that the record's digests are written over: six print a set, and the owner's refuses every command
line. The checkout holds no file of a script: each case writes the scripts from that text into a
directory of its own.

The tool's directory `crates/kestrike-tools/src/tools/build_record/` holds the words, the help and the
order of the checks (`command.rs`), the two reads of the checkout (`checkout.rs`), the builds and the
outputs (`outputs.rs`), the starts of the outputs and the form of a print (`prints.rs`) and the record's
text and its write (`record.rs`). The unit case of `record_tests.rs` holds the order of the write's two
syncs: it gives the write a value of the host stop layer's `Files` that notes what stands in the
record's directory at each sync. The tool drives Cargo through `unshaped` and `ran` of
`crates/kestrike-tools/src/tools/end_to_end_inputs/fresh.rs` and reads Cargo's messages through
`compiled_executables` of `crates/kestrike-tools/src/tools/lane_read/built.rs`. The cases of
`crates/kestrike-tools/tests/build_record/mod.rs` start the built binary for a scratch repository of one
commit, under a cleared environment whose `PATH` opens with a stand-in `cargo` that lays the fixture's
scripts, as the case wrote them into its state directory, and prints Cargo's messages; they start Git,
`/usr/bin/sha256sum` and, for the names of the
three packages' binary targets, the `cargo` that runs the test with `metadata --no-deps --offline` on
the checkout. The cases of the word `built` stand in `mod formats` of
`crates/kestrike/tests/inspect_cli.rs` and read the same fixture, whose `programs.rs` both test targets
take in by path, so one text gives the scripts of both. The tool runs on Linux, and its
modules and cases are compiled on Linux alone: on another system the tool exits 2 with
`build-record: error: the tool needs Linux`. No hook row and no workflow step starts the tool. Its cases
run with the crate's cases, and alone by
`cargo test -p kestrike-tools --lib -- tools::build_record::`,
`cargo test -p kestrike-tools --test tools -- build_record::` and
`cargo test -p kestrike --test inspect_cli -- formats::`.

## The tool native-install

```sh
bash scripts/tool.sh native-install answer METADATA ARGUMENT [ARGUMENT ...]
bash scripts/tool.sh native-install apply ROOT COPY TREE
bash scripts/tool.sh native-install archives LIBDIR
bash scripts/tool.sh native-install arm-part FILE
bash scripts/tool.sh native-install cleared -- COMMAND [ARGUMENT ...]
bash scripts/tool.sh native-install digest-prefixes INCLUDEDIR PREFIX LINE
bash scripts/tool.sh native-install header-digest RECORD
bash scripts/tool.sh native-install identity PATH
bash scripts/tool.sh native-install lookups FILE [HEADER ...] --libraries [LIBRARY ...] --packages [PACKAGE ...]
bash scripts/tool.sh native-install named-output RECORD
bash scripts/tool.sh native-install patches ROOT
bash scripts/tool.sh native-install prefix PREFIX
bash scripts/tool.sh native-install scratch
bash scripts/tool.sh native-install target-line RECORD [RECORD ...]
bash scripts/tool.sh native-install unnamed-outputs GENERATED RECORD
```

`answer` starts `pkg-config` with the arguments over the metadata directories of METADATA and prints the
words of its answer one a line. `header-digest` prints the header digest of an install record, and
`target-line` the target line of each record.

`crates/spdk-sys/native/install.sh build` starts `arm-part` and `prefix` ahead of its clone and stops
at a nonzero exit with that exit code. The script starts each word of the tool without `BASH_ENV`, whose file a noninteractive Bash runs
ahead of the launcher and could print ahead of the answer, and it stops ahead of the clone at an
answer of another form than the word prints: a path that is not absolute, holds a byte outside
`LISTED` or holds a component that is empty, `.` or `..`, a PREFIX answer without its second line `directory DEVICE INODE` or `parent DEVICE INODE`
in decimal digits, or a register answer that is neither empty nor one pair as `0x41 0xd84`. The script keeps
the build's recipe and its pins, and the tool holds the reads of the build host and the start of
each program that runs under the fixed list of variables: `build` starts `configure`, `make` and its compiler probe
through `cleared`, starts the probes of the build host's lookups through `lookups` and reads the
directory it installs into through `identity`,
and `record` asks each of its four queries of `pkg-config` through `answer` and stops at a nonzero exit of
the word with that exit code, then starts `native/header-digest.sh` through `cleared` and `digest-prefixes`
behind its checks of the install's flags and target line, and stops at a nonzero exit of `digest-prefixes`
with that exit code.
`pins` and `native_identity` of `scripts/rust-lane.sh` ask the lane's six queries through `answer` as well.
`crates/spdk-sys/regenerate.sh` asks its three queries through `answer` as well and ends at a nonzero exit
of the word, so it needs `rustup` and the pinned toolchain before its first query, as it does for `scratch`.
`build` and `record` start `scratch` ahead of
each `mktemp -d`. `build` starts `apply` behind its clone, and `measure`, which `build`, `record`
and the lanes run, starts `patches` and `archives`, so `measure` needs the launcher as well: the
tool holds the listing and hashing of the patch set and of an install's archives, and `measure`
makes no scratch directory.
The script and `crates/spdk-sys/native/header-digest.sh` unset `CDPATH` ahead of their first `cd`. That
`cd`, and the first `cd` of `crates/spdk-sys/native/generator-digest.sh`, is physical (`cd -P --` on the
path the script was started by), the install script takes the crate's path from its process with the program
`pwd`, and it takes the directory of a relative `TMPDIR`, `RUSTUP_HOME` or `CARGO_HOME` from the process as
well, as the header digest script does for a relative `TMPDIR` or `PATH` entry. So the launcher, the patches
and the bindings they
read stand in the checkout the script was started in, also where the caller's `BASH_ENV` file renamed that
checkout and put another at its path ahead of the script's first command. The guarantee covers a script
started by a relative path.
`build` therefore needs `rustup` and the pinned
stable toolchain before its first clone, and `record` before its header digest, as every caller of
the launcher does. A `build` run as
another user, root for a PREFIX under `/opt` say, stops at the launcher with exit 127 where that user
has no `rustup` or no pinned toolchain, and a `record` run as another user stops there the same way
at its first word, `answer`, behind its checks of the `Source` line of the install's `build.txt` and ahead
of every check of the install's flags, of the install record and of the measurement in `build.txt`. Where
that user has both, the launcher builds the binary as
that user and leaves that user's files under `target/tools`, where a later call of the launcher by
the checkout's owner can fail to write until they are removed. A command line of another form exits
2 with the usage. The tool runs on Linux; on another system it exits 2 with
`native-install: error: the run needs Linux`, and the tools crate builds there without the tool's
modules.

`answer METADATA ARGUMENT [ARGUMENT ...]` starts `pkg-config` with the ARGUMENTs under the tool's `PATH`,
with `PKG_CONFIG_PATH` and `PKG_CONFIG_LIBDIR` set to METADATA, and under no other variable, and prints the
words of its answer, one a line, at exit 0. The reader is
`crates/kestrike-tools/src/tools/native_install/reader.rs`, a module of the tool, which the build script and
the library's cases of `spdk-sys` include by its path: the list of the queries, the table of an answer's
closed form, the one check and the start stand in that file, so the build, `record` and the lane take an
answer's words by one rule. The ARGUMENTs are one of the reader's queries, the build's eight or the lane's
two, word for word. An answer is at most 65,536 bytes, words of the bytes `0x21` to `0x7E` without the
backslash, parted by spaces and ended by its one line feed, and a variable's or a version's answer is one
word, and the answer of a directory variable, the library directory and the include root, opens with a
slash. The lane's `--print-errors --exists libdpdk` answers by its exit status alone: the word prints
nothing for it and reads nothing `pkg-config` prints. For a query outside the lists, a query that does not
exit 0 and an answer outside the table, the word prints nothing on standard output and one line on standard
error at exit 1,
`native-install: pkg-config ARGUMENTS <what the answer held> (row <row> of the table of an answer in crates/kestrike-tools/src/tools/native_install/reader.rs)`,
with what `pkg-config` wrote to standard error behind the row of a failed query. A process that wrote more
than 65,536 bytes to standard error and did not exit 0 is refused under row A2 by that stream's name. A
refusal writes each ARGUMENT with its bytes escaped, so it is one line whatever the ARGUMENTs hold. A word
holds no white space, so a script reads each line as one word and tests `-lasan` as a whole line of the
answer. A command line with no ARGUMENT exits 2 with the usage. The word refuses a METADATA that is no UTF-8
at exit 1, ahead of any start of `pkg-config`, as the build refuses such a value of `SPDK_PKG_CONFIG_PATH`.
The word refuses a METADATA that holds an entry that is no absolute path, an empty entry among them, as the
build refuses such a value of `SPDK_PKG_CONFIG_PATH`.

`arm-part FILE` reads an Arm main ID register in the text form Linux gives `MIDR_EL1` under
`/sys/devices/system/cpu/cpu<n>/regs/identification/`: `0x`, 1 to 16 hexadecimal digits of either case
and at most one line feed. It prints the implementer (bits 31:24) and the part (bits 15:4) as
`0x41 0xd84` and a line feed, two lower-case hexadecimal fields of two and three digits. `build`
compares that line with its pin `NEOVERSE_V3` and appends `NEOVERSE_V3_PLATFORM` to `DPDKBUILD_FLAGS`
where the two are equal. Such an install's flags name `-mcpu=neoverse-v2`, and it selects the
record `<target>-neoverse-v2`, which Graviton4 and Graviton5 builds share. `record` appends
`-asan` to that name where the static libraries of the install's libdpdk metadata hold the word
`-lasan`. A build with `--enable-asan` whose metadata holds that word selects
`<target>-neoverse-v2-asan`. A build whose record this checkout lacks, as a
sanitized one for `neoverse-v1`, has its `record` exit 1 with
`install.sh: no install record src/generated/installs/<target>-neoverse-v1-asan; in a private checkout on a host that regenerate.sh serves, SPDK_PKG_CONFIG_PATH=PREFIX/lib/pkgconfig crates/spdk-sys/regenerate.sh writes this install's record (the script reads /usr/local/lib/pkgconfig where that variable is unset)`.
On an x86-64 host, where `uname -m` prints `x86_64`, the line goes on with the second route that
an install has there unless its flags name the portable core already, with the condition under
which that build's install selects a record:
`; or crates/spdk-sys/native/install.sh build PREFIX --target-arch=x86-64-v2, where PREFIX is another absolute path, absent or an empty directory, builds the portable install, which selects a shipped record where its flags are that record's; set SPDK_PKG_CONFIG_PATH to PREFIX/lib/pkgconfig`.
On an AArch64 host the line goes by the machine that the install's `rte_build_config.h`
defines as `RTE_MACHINE`, which the crate's CPU guard `crates/spdk-sys/native/cpu.c` reads, and
not by the `-mcpu` word of the flags. The guard holds a rule for `neoverse-n1`, `neoverse-v1`
and `neoverse-v2`, and an install of `-mcpu=neoverse-v1+crypto` whose header defines
`neoverse-v1` is sent to the regeneration. For a header that defines another machine the line
names no route:
`install.sh: no install record src/generated/installs/<target>-<core>[-asan]; no route goes on for this install: INCLUDEDIR/rte_build_config.h defines RTE_MACHINE as "MACHINE", and the crate's CPU guard, crates/spdk-sys/native/cpu.c, which the crate's build compiles against that header, holds a rule for neoverse-n1, neoverse-v1 and neoverse-v2 alone`.
Where the header shows no one such definition, the line names the regeneration behind
`where INCLUDEDIR/rte_build_config.h defines RTE_MACHINE as neoverse-n1, neoverse-v1 or neoverse-v2, the machines that the crate's CPU guard, crates/spdk-sys/native/cpu.c, holds a rule for,`.
Where the open and the lookup of FILE both fail with `ENOENT` or `ENOTDIR`,
FILE names no entry, as on x86-64: the word prints nothing at exit 0, and `build` judges no part and
passes its make variables as pinned. `arm-part` gives every other FILE one of two refusals, each at
exit 1 with a diagnostic on standard error, and `build` stops before its clone:

- `native-install: reading FILE failed: <error>` for a failed lookup, open or read, among them a link
  whose target is missing, a link loop and a file the user cannot open, and for an entry that is no
  regular file. The open returns at once on a FIFO.
- ``native-install: FILE reads `<bytes>`, not `0x` followed by 1 to 16 hexadecimal digits`` for a text of
  another form, with the bytes read, 20 at most, escaped.

An Arm host whose sysfs names no `MIDR_EL1` entry, a Neoverse V3 host included, is a limit of `build`:
`build` appends no platform flag there, and where SPDK builds its bundled DPDK in a native AArch64
build, the pinned SPDK and DPDK choose the platform. The outcomes below hold at SPDK commit
`44b23be7c35469bc0aba4b942c08c935125e2315` and DPDK commit `cf36799c473a686fa14fde9af97f917a2125d3d5`;
a change of `SPDK_COMMIT` or `DPDK_COMMIT` in `crates/spdk-sys/native/install.sh` calls for reading
the four files this paragraph names again. At those commits SPDK's `dpdkbuild/Makefile`, lines 15
to 18, passes `-Dplatform=generic` where `uname -m` prints `aarch64` and `uname -p` prints `unknown`. That
platform's flags name `-march=armv8-a+crc`, a core that no install record of this checkout holds,
and its header defines the machine `armv8a` (`config/arm/meson.build`, line 35), which the
crate's CPU guard holds no rule for, so
where that build reaches `record`, `record` exits 1 with the line above that names the header's
machine and no route,
and the install already under PREFIX. A second `build` into that PREFIX is refused as occupied, and
one into a PREFIX that is absent or empty stops at the same step. On every other such AArch64 host,
in a build with no `--cross-prefix`, DPDK's default platform (`meson_options.txt`), `native`, runs
`config/arm/armv8_machine.py` from `config/arm/meson.build`; that script opens the same sysfs path,
and `meson setup` stops behind the clone with `Error when getting Arm Implementer ID and part number.`
Those four lines of the Makefile read no register, so a host whose sysfs names the entry gets
the Makefile's `-Dplatform=generic` as well where `uname -p` prints `unknown`. Where `uname -p`
prints another word, lines 19 to 23 of the Makefile run `config/arm/armv8_machine.py` and pass
`-Dplatform=generic` where the script's fourth field, the part, reads `0x0`. A Graviton3
install's flags therefore name `-mcpu=neoverse-v1`, the core of its install record, where
`uname -p` prints another word than `unknown` and that field reads another part than `0x0`.
The Makefile's option and the platform of the build are two things on part `0xd84`: line 229
of the Makefile gives `meson setup` its own options ahead of `DPDKBUILD_FLAGS`, so the
`-Dplatform=v2` that `build` appends stands behind a `-Dplatform=generic` of the Makefile, and
Meson configures the later value of a repeated option, `v2` (read with Meson 0.63.3 on a
string option, the type of DPDK's `platform`).

`prefix PREFIX` prints two lines at exit 0 and exits 1 with one line for a PREFIX outside the rule
below. The first line is the resolved path of the directory the build installs into. The second is
the directory the word judged, in the decimal device and inode numbers `stat -c '%d %i'` prints for
it: `directory DEVICE INODE` for a PREFIX that names a directory, and `parent DEVICE INODE`, the
parent's numbers, for a PREFIX that names no entry. `build` compares those numbers with the
directory it copies the install into. The rule:

- PREFIX is absolute.
- Each byte of PREFIX as spelled and of its resolved path stands in
  `ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789/._+-`, `LISTED` of
  `crates/kestrike-tools/src/tools/native_install/prefix.rs`. At the pinned SPDK commit `configure`
  writes its options and the prefix into `mk/config.mk` through two `sed` commands delimited by `#`,
  whose replacement reads `&` and `\` as syntax, and Make expands `$` in that file, so a prefix with one
  of those bytes installs under another path than PREFIX. The list admits no space, quote, `~`, `:`, `%`
  or `=` either.
- A PREFIX that names an entry is looked up as spelled, with one `stat`, and then judged by its resolved
  path: the path with each link, `.`, `..` and repeated slash resolved. That path is a directory that
  holds no entry, read through one open of the directory, and that the real user can search and write
  (`access` with `W_OK | X_OK`). The real
  user owns it, and its mode gives its group and others no write access, so no other account can add
  an entry to it. The word reads these in that order and prints the first that fails: an entry, then
  `native-install: PATH is no directory this user can search and write; the controlled build installs into it`,
  then the owner, then the mode. A directory of another owner that gives this user no write access
  is therefore refused for the access. One that this user can write, through its group or through
  the bits for others, is refused with
  `native-install: PATH belongs to user <owner>, and user <user> runs the build; the controlled build installs into a directory its own user owns and alone writes`,
  and the user's own directory of mode 0775, 0777 or 1777 with
  `native-install: PATH has mode <mode>, which lets its group or others write it; the controlled build installs into a directory its own user owns and alone writes`.
  A link to an empty directory and `empty/.` are admitted, and the word prints the directory's own path.
- A PREFIX that names no entry ends in a plain name, neither empty nor `.` nor `..`, and its parent
  resolves to a directory the real user owns and can search and write, whose mode gives its group and
  others no write access; a parent of another owner or of such a mode is refused with the same two
  reasons behind `PREFIX names no entry, and its parent PATH`. The word prints the resolved parent and
  that name. A `..` behind a missing component, as `absent/../occupied`, is refused, since its parent
  does not resolve.
- The kernel reaches one directory through one mount by PREFIX as spelled and by its resolved path,
  or by the parent of each for a PREFIX that names no entry: `statx` gives both the same device and
  inode, and the same mount ID where the kernel's `statx` reports one. The word resolves a link by
  its text, and the kernel follows a link of procfs such as `/proc/<pid>/root` into that process's
  view of the file system, where the same text can name another directory. Such a PREFIX is refused
  with
  `native-install: PREFIX names another directory than <path>, the path its links resolve to by their text; name PREFIX through that path`,
  where `<path>` is the resolved directory, or the resolved parent of a PREFIX that names no entry.
  A `statx` the kernel or a filter refuses is a refusal of the PREFIX with that error, and so is
  an answer whose mask names no inode.
- The kernel's walk of PREFIX stands at no name under `/proc` or `/dev/fd`, `PER_PROCESS` of
  `prefix.rs`, and at no entry of a procfs under another name, as a second mount or a bind mount of
  `/proc` gives one. The kernel resolves such a name for the process that asks: `/proc/self/cwd/p`
  names one directory to the tool and another to `configure` and `make`, which start in the build's
  own tree. The word follows PREFIX name by name and replaces each link by its text, so a link that
  leads into `/proc`, as `/dev/stdin` does, is refused with the PREFIX that spells `/proc`. At each
  name it opens the entry itself (`O_PATH` with `O_NOFOLLOW`) and reads the file system the entry
  stands on, so `<mount>/self/cwd/p` is refused at `<mount>` wherever a procfs is mounted. The
  open is one direct `openat` call, `open_at` of `crates/kestrike-tools/src/verify_receipts/register.rs`,
  so `O_PATH` reaches the kernel under musl as under glibc: the standard library's open clears the
  bits of `O_ACCMODE` from its custom flags, and musl's `O_ACCMODE` holds the bit of `O_PATH`. The
  refusal is
  `native-install: PREFIX passes through <path>, a name the kernel resolves for each process on its own; name PREFIX by a path every process of the build resolves alike`.
- A lookup that fails for another cause than a missing entry is a refusal that carries the error: a
  name over the length limit, a link loop, a link whose target is missing, a parent that is a file and
  a directory the user cannot search or list are refused this way. The lookup of PREFIX as spelled
  walks every component in the kernel before the path is resolved. A file ahead of `..`, as
  `file/../empty`, therefore fails with `ENOTDIR` on every target, also where the C library's `realpath`
  simplifies `file/..` lexically and resolves the sibling `empty`. A spelling over the kernel's path
  limit, `PATH_MAX`, fails with `ENAMETOOLONG`, also where its resolved path is short, as `empty` with
  `/.` repeated behind it. A `..` behind a directory the real user cannot search, as `locked/../empty`,
  fails with `EACCES`, also where glibc's `realpath` resolves the sibling `empty`.

`identity PATH` prints one line, `DEVICE INODE`, for the entry PATH resolves to through its
links: the two decimal numbers of the second line of `prefix`, read through the same `statx`
call. A PATH whose lookup fails exits 1 with `native-install: PATH cannot be looked up: <error>`.
`build` starts the word for its working directory, as `identity .`, for the parent of the last
name it made, as `identity ..`, and for PREFIX as configured, and compares each line with the
numbers `prefix` printed or, for the last name `build` made, with the line the word prints for
the working directory `build` entered. `record` starts it for PREFIX where `build` calls it.

`scratch` takes no operand. It prints nothing at exit 0 for a directory in which a script may make
its scratch directory, and exits 1 with a diagnostic on standard error for every other. It judges
the directory
`mktemp -d` uses: the value of `TMPDIR` in the tool's environment where it is set and not empty,
and `/tmp` otherwise. The rule is the one `pre-push-checks` holds for the parent of its worktrees,
`scratch_refusal` of `crates/kestrike-tools/src/tools/pre_push_checks/worktree.rs`, whose module
text states it whole: the real user or root owns the directory and each directory in which its
path looks a name up, from `/` down and through the links on the way, and none of them gives its
group or others write access without the sticky bit. In such a directory no other account can
rename or replace the directory `mktemp -d` makes, which the scripts open again by name. The
word, the command `row` of the receipt verifier, which holds the one temporary directory of
a run to the rule ahead of the admission's census, and the tool `start-form-overlays`, which holds
its scratch directory to it ahead of every row, are the reader's three callers outside the
pre-push checks. A
root-owned `/tmp` of mode 1777 is admitted. A `TMPDIR` of mode 0775 is refused with
`native-install: the scratch directory PATH is writable by its group or by other users and has no sticky bit; set TMPDIR to a directory that you own and only you can write`,
a private directory below such a one with a line that names both, and a path that names no
directory with `native-install: the scratch directory PATH names no directory: <cause>`. `build`
starts the word ahead of the tree of its clone, so a refused `TMPDIR` stops it ahead of the clone;
`record` starts it ahead of its own scratch directory, and `regenerate.sh` ahead
of its work directory, which holds the two programs it compiles and runs. `measure` writes its
three files, `native-configure.txt`, `native-archives.txt` and `native-archive-rows.txt`, into the
directory its caller names and makes no scratch directory, so it starts no `scratch`.
`native/header-digest.sh` keeps no file and so starts no word: one pipe carries each header's
name and bytes to `sha256sum`.

`unnamed-outputs GENERATED RECORD` prints the name of each directory of `GENERATED/outputs` that
no install record of `GENERATED/installs` names, one a line in the byte order of the names.
`regenerate.sh` removes those directories. The word answers only for a tree of the form the
scripts write, and at any other tree it exits 1 with one line that names the entry, so the sweep
removes nothing:

- `installs` and `outputs` are directories and no links.
- Each entry of `installs`, a dot name among them, is a regular file and no link. The word opens
  it once, without a wait at a FIFO, and reads its type and its bytes from that descriptor. The
  largest record it accepts holds 1 MiB: a longer entry is the refusal of a failed read, with
  `it holds more than 1048576 bytes` as its error. It
  holds one line that opens with `Output: `, with 16 lowercase hexadecimal digits behind it, and
  a carriage return only directly ahead of a line feed. The word counts the lines and reads
  bytes: an empty second `Output: ` line and a NUL among the digits are refusals.
- RECORD, the record the run renamed, is one of the entries. A listing that fails or lacks it,
  an empty one among them, is a refusal.
- Each entry of `outputs` is a directory and no link, on the file system of `outputs`, under a
  name of 16 lowercase hexadecimal digits, and holds `bindings.rs`, `layout.inc` and
  `layout_table.rs` as regular files and nothing else.
- Each output that a record names stands in `outputs`.

The refusals read
`native-install: the install record ENTRY is no regular file, so every output stays`,
``native-install: the install record ENTRY names no output, so every output stays: a record holds one `Output: ` line of 16 lowercase hexadecimal digits and a carriage return only before a line feed``,
`native-install: reading the install record ENTRY failed, so every output stays: <error>`,
`native-install: DIRECTORY cannot be listed, so every output stays: <error>`,
`native-install: DIRECTORY lists no install record RECORD, so every output stays`,
`native-install: DIRECTORY is no directory, so every output stays`,
`native-install: the entry ENTRY is no output, so every output stays: an output is a directory of the file system of DIRECTORY, named by 16 lowercase hexadecimal digits`,
`native-install: reading the output ENTRY failed, so every output stays: <error>`,
`native-install: the output ENTRY holds other entries than the regular files bindings.rs, layout.inc, layout_table.rs, so every output stays` and
`native-install: the install record ENTRY names the output NAME, which DIRECTORY lacks, so every output stays`.
The rule reads the tree by its names behind the records' open, so an entry of `outputs`
exchanged between the word's read and the script's removal is outside it; the lock orders the
programs that take it.

`named-output RECORD` prints the name that one record names by the same parse and exits 1 with
``native-install: RECORD is no install record: a record holds one `Output: ` line of 16 lowercase hexadecimal digits and a carriage return only before a line feed``
at a file of another form, with `native-install: RECORD is no regular file` at a link or an entry
of another type, and with `native-install: reading RECORD failed: <error>` at a failed open or
read and at a record of more than 1 MiB. `record` gives it the copy it took of the install record
and, in a second start ahead of the lock and the rename, the record it assembled.

`header-digest RECORD` prints the header digest of RECORD: the value of the record's first line that opens
with `Header digest: `, without the carriage return that ends the line ahead of its line feed, from the
stored bytes. The build of `spdk-sys` compares that value with a digest of 64 lowercase hexadecimal digits,
so the word refuses a record with no such line and a value of another form at exit 1, by the record's path
and the value, its bytes escaped. It refuses a record that is no UTF-8, in any of its lines, since the build
decodes a whole record ahead of any line. `record` of `crates/spdk-sys/native/install.sh` takes its record's
digest from the word over its copy of the record: a shell's reading of the line drops a NUL byte and keeps a
carriage return.

`target-line RECORD [RECORD ...]` prints the target line of each RECORD, one a line in their order: the
record's first line that opens with `Target: `, without the carriage return that ends it ahead of its line
feed, and an empty line for a record that holds none. It reads the stored bytes, by the read of
`named-output`. The build of `spdk-sys` reads a record only where that line is words of the bytes `0x21` to
`0x7E` without the backslash, parted by single spaces (`spaced` of `crates/spdk-sys/native/select.rs`), and
refuses every record for one that holds another line; the word refuses such a record at exit 1, with nothing
on standard output and the record's path and the line, its bytes escaped, on standard error. It refuses a
record that is no UTF-8, in any of its lines, since the build decodes a whole record ahead of any line.
`record` of `crates/spdk-sys/native/install.sh` takes its record's line from the word over its copy of the
record, and `native_identity` of `scripts/rust-lane.sh` the lines of every record under `installs` from one
start of it, so neither reads a line that the build refuses. The lane holds the output's name to 16
lowercase hexadecimal digits and ends at a selected record that holds a `Target`, `Header digest` or
`Output` field behind a carriage return that ends no line.

`build` configures, installs, measures and records under PREFIX as spelled where each component of
the spelling is a plain name, through every link the spelling holds, and under the printed path where
the spelling holds an empty component (a repeated or a trailing slash), `.` or `..`. The installed
`rte_build_config.h` holds the prefix `configure` got on one line, `RTE_EAL_PMD_PATH`, and a record's header digest covers that
header. `record` compares the install's target line with the record's with the include root
normalized. It then starts the word `digest-prefixes INCLUDEDIR PREFIX LINE` with the `includedir`
and the `prefix` variable of the install's libdpdk metadata, each the one word that `answer` prints
for its query, and the record's target line. Those two metadata values, and not the path
`record` is called with, are the install's include root and prefix here. LINE splits into words at
each ASCII space and at no other byte: a tab or any other white space
is a byte of its word.
`record` takes the stored target line from the word `target-line`, which refuses a line that is other than
words of the bytes `0x21` to `0x7E` without the backslash, parted by single spaces, so LINE holds no NUL
byte and no tab. The build reads a record only where its target line is words of the bytes `0x21` to `0x7E`
without the backslash parted by single spaces (`spaced` of `crates/spdk-sys/native/select.rs`), so it
refuses a record whose line holds a tab, a NUL byte or two spaces together.
The record's include root
is the first word of LINE that starts with `-I` and is not `-Inative`, without the `-I`, and the
record's prefix is that root without its final `/include`. Where the record's include root ends in
`/include` and the install's include root is, byte for byte, the install's prefix and `/include`,
the word prints `record ` and the record's prefix, empty for a record taken at the root, and
`record` compares the digest that `native/header-digest.sh --prefixes` takes, with each quoted lead
of a path at the install's prefix replaced by the same lead at the record's prefix. Otherwise the
word prints `raw`, and `record` compares the digest of the raw bytes. The word exits 1 with
``native-install: the record's prefix `<bytes>` is no line of UTF-8 text`` for a
record's prefix that is no line of UTF-8 text, and only where it would print that prefix: it
prints `raw` ahead of that check, so behind `raw` a record whose prefix is no such line goes
through `record`'s other checks as every record does.
`the_answer_is_one_line_and_a_record_s_prefix_that_is_no_line_of_text_is_refused` of
`digest_tests.rs` holds the refusal and the `raw` answer over the same lines. An install at another prefix than the record's
therefore meets the record where the word prints the record's prefix, its target line and every
other header byte match, and `record`'s other checks pass; where the word prints `raw`, the prefix
the headers hold is among the bytes the digest covers. A build at `/opt/spdk-v25.05.1-x86-64-v2`
meets the record taken there whether or not `/opt` or that name is a link, and so do the same build
under the link's target and one under a spelling with an empty component, `.` or `..` whose printed
path is not the record's prefix. A prefix that leads a path a header holds as
a fixed literal is the exception that `crates/spdk-sys/src/lib.rs` states under
"Prerequisite install".
`build` keeps the effective build inputs as `PREFIX/share/spdk-sys/build-inputs.txt`, one input a
line, in this order: a `configure` line for each configure option, which are the pinned options,
`--prefix=PREFIX` and each CONFIGURE_OPTION; a `make` line for each make variable; a `cc` line with
the first line of the compiler's version; an `env` line with `CC`, `CFLAGS` and `LDFLAGS` as the
script's shell holds them; a `map` line with the prefix map of the build tree, the word `TREE` in
the tree's place; and, where PREFIX as spelled differs from its resolved path, a `prefix` line with
both paths.
Where the printed path differs from PREFIX as spelled, `build-inputs.txt` ends with the line
`prefix PREFIX resolves to PATH`. Neither `build.txt` nor the install record holds such a line, and a
PREFIX that is its own resolved path, as `/usr/local`, adds no line to any file.

`build` runs in the shell that starts it, and runs `configure`, `make` and `make install` as one
background job under Bash's job control (`set -m`), so the job leads a process group of its own
and `$!` is that group's id, which `build` records. On HUP, INT or TERM, `build` sends TERM and
CONT to the recorded group, probes the group up to 50 times at intervals of 0.1 seconds until
it holds no process, sends KILL to a group that still holds one, waits for the job, removes its
scratch tree, prints `install.sh: the signal NAME stops the build` and exits with 129, 130 or
143. A `sleep` that fails ends the grace, and the next probe that finds the group sends KILL.
Where the removal of the scratch tree fails, `build` prints
`install.sh: the scratch tree PATH stays, its removal failed` and keeps its exit status.
A TERM of the script's
process therefore ends the build it started before the script exits, and nothing is copied into
PREFIX behind it. A job that fails takes the same road at the job's own exit status. The stop
reaches the recorded group: a process of the build that leads a group of its own, as a compile
that Ninja starts, is ended by its starter. A starter that ignores TERM takes the stop's KILL,
which ends it before it can stop what it started, so a process it started in another group runs
on behind the script's exit. The stop names the job `build` started and no other: the script
unsets the names the stop uses ahead of their first assignment, so an attribute or a name
reference of the caller's startup file does not reach them, and the stop reads `$!` only between
the job's start and its recording, where `$!` differs from the value it had ahead of the start.
A background job that the caller's startup file left in the shell is neither signalled nor
waited for. A signal that reaches the script alone while another
step behind the first trap runs, the clone, the
copy into PREFIX or `record`, takes effect when that step ends; behind a copy that ended whole
and wrote `build.txt`, `install.sh record PREFIX` writes the lineage where `record`'s own checks
pass, as the end of this section states. The copy into PREFIX, with the two files `build` writes
under it, runs with HUP, INT and TERM ignored, so a signal of the script's process group, as a
terminal sends, ends the script behind a copy that ended whole. Inside the copy, `build` starts
the tool through `setsid` of util-linux, in a session of its own: the launcher starts the pinned
`rustc`, which catches INT where it starts with INT ignored, and a signal of the script's
process group reaches the members of that group alone. `build` and `record` remove the scratch tree and
the scratch directory with HUP, INT and TERM ignored, and `rm` inherits those dispositions, so
the removal ends whole under the signals of a closing terminal.

`install.sh record PREFIX` runs `record` as a background job of the same form, under the same
traps. On HUP, INT or TERM the script stops that job's group as `build` stops its own, prints
`install.sh: the signal NAME stops record` and exits with 129, 130 or 143, so `record` writes
nothing behind the script's exit. For both words the script's shell ignores TTOU ahead of the
job's start, and the job inherits that, so its writes pass on a terminal under `stty tostop`,
which stops a background job at a write.

<!-- figures: bound -->
`make install` writes into a stage under the build's own scratch tree (`DESTDIR`), where no link of
PREFIX leads. The script makes a relative `TMPDIR`, `RUSTUP_HOME` and
`CARGO_HOME` absolute against its caller's working directory
ahead of its first `cd`, so the tree, the stage and the scratch directory of
`record` stand where the caller named them,
and each start of the launcher, from the crate and from the clone, finds one toolchain. It unsets
`GLOBIGNORE` there as well: a value the caller's `BASH_ENV` file set would drop each matching name
from the globs over the stage and the archives.
As its first command behind `set`, the script unsets each name it assigns as a variable of the whole shell
(`unset -n`, then `unset -v`), so a value, an attribute or a reference that the caller's `BASH_ENV` file
left on one does not reach an assignment or a read: `measure` under `declare -u CONFIGURE` prints the digest
of the build inputs. It stops with
`install.sh: the name NAME does not unset, so the script cannot hold it as a plain variable` at a name that
does not unset, as a read-only one. The header of the script states, as one table, what it accepts of a
start-up file's leavings, of the entries of the patch directory, of the module's two means and of the
development files the host holds for DPDK's lookups, and what it
does with every other form; a function, an alias, a trap, another option or another variable that such a
file leaves is checked by nothing, as [Who the controlled build trusts](#who-the-controlled-build-trusts)
states for each process of the build's user. `record` and `normalize` join and part a target line under an
`IFS` of their own, row S6 of the script's table.
The stage stands under `DESTDIR` at
the prefix `configure` got: PREFIX as spelled where each of its components is a plain name, and
the word's first line otherwise. `build` stops ahead of the clone at an answer with an empty
component, `.` or `..`, which would name a place outside the stage. Ahead of the clone `build`
also reads the first line of the compiler's version, which `build-inputs.txt` records, and stops
with `install.sh: the compiler CC prints no version, which build-inputs.txt records` where the
probe fails, and with a line of its own where that first line is empty. In the same form, and
ahead of the clone as well, `build` reads the version of each program of the script's
`HOST_PROGRAMS`, which are `meson`, `ninja` and `autoreconf`, and on a host whose `uname -m`
prints `x86_64` of each of `HOST_PROGRAMS_X86_64`, which is `nasm`: it starts
`PROGRAM --version` through the word `cleared` and stops with
`install.sh: the program PROGRAM prints no version, and this build starts it` where that start
fails or its first line is empty. SPDK's `configure` runs ISA-L's `autogen.sh`, which starts
`autoreconf`; the DPDK build runs `meson`, which starts the first of `ninja`, `ninja-build` and
`samu` it finds, and the check reads the name `ninja` alone; and on x86-64 ISA-L assembles with
`nasm`, where the pinned `configure` turns ISA-L off with a warning and goes on unless `nasm -v`
names version 2.14 or later.
DPDK's build imports the Python module `elftools` (the package pyelftools) for its driver information files,
and `configure` and `make` start under the fixed list of variables, so the build's Python finds the module
only where a Python reads it with no variable set: in the per-user directory under `HOME`
(`.local/lib/*/site-packages`), in a system directory of a Python's packages (`*/site-packages` or
`*/dist-packages` below `/usr/lib`, `/usr/lib64`, `/usr/local/lib` or `/usr/local/lib64`), or in the
environment into which `pkgdep.sh` in the `scripts` directory of the pinned SPDK installs it on a host whose
system Python takes no package from `pip` (`/var/spdk/dependencies/pip`). Ahead of the clone as well,
`build` tells whether the host holds the module there, and starts no Python: by a file test for
`elftools/__init__.py` in those directories, and by the package queries `rpm -q python3-pyelftools` and
`dpkg-query -W` for the same name, each started through the word `cleared`. Where a means answers and
neither tells the module present, `build` stops with
`install.sh: the Python module elftools, which DPDK's build imports, is absent`, a line that goes on to name
the package and the directories read; where the host gives no means, the build goes on and the refusal stays
DPDK's own. A module that only a path file (`.pth`) adds, one under the prefix of a Python that stands
elsewhere and one in a directory that a variable names are told as absent: install the package, or the
module into one of those directories. A module that stands for another Python than the build starts is told
as present.
Behind those reads, and ahead of the clone as well, `build` asks
the host for what the configuration of the pinned DPDK looks up (`config/meson.build` and
`lib/vhost/meson.build` at `DPDK_COMMIT`) and the host of each install record holds. For each
header of the script's `HOST_HEADERS`, which are `numaif.h`, `execinfo.h` and
`linux/userfaultfd.h`, it preprocesses the text of Meson's `cc.has_header`: a test of the
header's presence, `__has_include("NAME")`, which reads none of the header's contents, and an
inclusion of `<NAME>` for a compiler that defines no such operator. It links a program of no
statement with `-lNAME` for each library of `HOST_LIBRARIES`, which is `numa`, and starts
`pkg-config --exists NAME` for each package of `HOST_PACKAGES`, which is `openssl`. The word
`lookups` of the tool runs the probes, and one start of the tool carries them all. Each probe
starts under the fixed list of variables, as `configure` starts, with the words of `CC` parted
at spaces, tabs and line feeds, and with no word of `CFLAGS` or `LDFLAGS`. The probes stand for
the lookups of the bundled DPDK's configuration, which SPDK's `dpdkbuild/Makefile` starts with
`CC` and with compile and link arguments of its own (`-Dc_args` and `-Dc_link_args`, line 229
at `SPDK_COMMIT`): that configuration reads neither variable, so a header or a library that the
host reaches through one of them alone is one it does not find, and the probes do not find it
either. No quoting is read in `CC`, since `detect_cc.sh` in the pinned SPDK's `scripts` directory (line 87) and
`configure` (line 183) expand `$CC` unquoted: a `CC` with a quoted blank is not served. `build`
starts the word from a directory of its own in the scratch tree, where a compiler writes each
output that its words name by a relative path, and the link probe writes its program to the
word's FILE, a name in that directory, in the place of a file that stands there; an output
that a word of `CC` names by an absolute path lands where that path names. A probe asks for
its operand byte for byte, and an operand that no probe can carry, or that the word's one
line of result cannot, is the usage at exit 2: a
header that holds `>`, `"`, a line feed or a carriage return, which the preprocessor reads as
the end of a line as well, a header whose probe's text is longer than 4,096 bytes, a library
or a package that holds a line feed or a carriage return, and a
package whose first byte is `-`. Ahead of its first probe the word asks this host once
whether it lets the word end a probe's process group, by a witness: it forks a child whose
only call is its own end, opens a process descriptor on that child with `pidfd_open`, waits
by the child's id until the child has ended, and asks `waitid` through the descriptor. The
host passes only where that wait reports that the unreaped child has ended. On a host that
refuses the open, or whose wait through the descriptor fails, answers `ECHILD`, reports a
running child or is interrupted 32 times in a row, as a kernel older than Linux 5.4, one
that denies `pidfd_open` to the word or a process policy that answers that wait with
`ECHILD`, the group stop would end ahead of any signal and a probe's compiler would run on.
The word starts no probe there and exits 1 with one line on standard error that names the
failed step and Linux 5.4, the least kernel of the stop. The word reaps the witness on every
road and sends no signal to a process group by its number ahead of the answer: a witness
that has not ended within ten seconds gets SIGKILL through its own descriptor.
No probe holds the word: it writes a probe's text in one
write, which returns whether or not the probe reads, since a text of at most 4,096 bytes fits
the smallest buffer Linux gives a pipe. Each probe's program leads a session and a process
group of its own and runs under a limit of 60 seconds, which counts from a reading of the
clock ahead of its start; a thread of the word reads the probe's standard error to its end
and keeps its first 512 bytes. The limit does not bound the start itself: the call that
starts a program returns only once the program is loaded, and the word reads the clock and
a recorded signal behind that return. The word waits for the program's exit, for the limit or for a
SIGINT, SIGTERM or SIGHUP, which it records, and then ends the probe's process group through
the crate's group stop (`stop_group` of `crates/kestrike-tools/src/process.rs`), whichever of
the three came: SIGTERM and then SIGKILL to the group in immediate succession, and a reap of
the program bounded by 10 seconds, with the program held unreaped until that stop so that its
id names its group. A compiler that the probe's program started and waits on, and a process
it left behind in its group, so end with the probe. The stop reaches the group's members
that the word may signal: a process that moved to a session or a group of its own, or that
took other credentials, can run on behind it. The word
prints nothing at exit 0 where each probe exits 0; where one exits otherwise, it prints each
failed probe, parted by `; `, at exit 1, as `the header NAME (PROGRAM exited CODE: TEXT)`,
`the library NAME (...)` or `the pkg-config metadata of NAME (...)`, where TEXT is the kept
bytes of the program's standard error on one line, `(PROGRAM exited CODE and printed
nothing)` where it printed none, and `(PROGRAM exited CODE and printed no visible character in
its first 512 bytes)` where the kept bytes hold none. A failed probe is not yet a file the host lacks: a link that
cannot write its output, as where FILE's directory is gone or full, exits as a link that
finds no library does, and the program's words tell the two apart. A probe that does not
start, whose end cannot be read, that a signal ends, that the word does not see exit within
the limit of its start, whose group the stop does not see end, or whose wait a recorded
signal ends, the wait for the rest of a failed probe's standard error among them, has answered
nothing: the word exits 1 with nothing on standard
output and one line on standard error that names the program, and `build` stops with
`install.sh: the probes of what the build host holds of DPDK's lookups did not run (exit 1)`,
as it does at the usage's exit 2. For each one the configuration finds it writes a line into the installed
`rte_build_config.h` (`RTE_HAS_LIBNUMA` and through it `RTE_EAL_NUMA_AWARE_HUGEPAGES` and
`RTE_LIBRTE_VHOST_NUMA`, `RTE_BACKTRACE`, `RTE_LIBRTE_VHOST_POSTCOPY`, `RTE_HAS_OPENSSL`), and a
record's header digest covers that header. Where a probe fails, `build` stops ahead of the clone
with one line,
`install.sh: of DPDK's lookups that the host of each shipped install record answers with "found", these probes failed on this host: PROBES. Each is named with what its program printed; read it, since a failed probe is not yet a development file the host lacks, as where the compiler could not write its output. For each of these lookups that it answers with "found", DPDK's configuration writes a line into rte_build_config.h, which the records' header digests cover. Where a probe failed because the host lacks the development file it names, install the package that holds that file and run build again`,
where PROBES is the word's output, in the lists' order. The line says what the probes printed
and what the lookups decide, names the development package for a probe that failed on an
absent file alone, and says nothing of how far a build on the host would run. By the pinned
sources DPDK's configuration stops with an error where it is set for more than one NUMA
node and finds no libnuma (`config/meson.build`, lines 446 to 454), and goes on without
`execinfo.h`, without `linux/userfaultfd.h` and without
OpenSSL's pkg-config metadata; the script reads no further into what a build on such a host
does. The refusal is a rule of this script: it holds a build to what the hosts of the shipped
records hold. It closes
one route a builder had, to build on a host without one of them and then regenerate a
local record from that install in a private checkout; such a host installs the development
files first, and no option skips the refusal. The same configuration looks for five
libraries that the install does not require, libfdt, libarchive, libbsd, jansson and libpcap, and
at the pinned commit writes a line for each one it finds (`RTE_HAS_LIBFDT`,
`RTE_HAS_LIBARCHIVE`, `RTE_USE_LIBBSD`, `RTE_HAS_JANSSON`, `RTE_HAS_LIBPCAP`), with the library
among libdpdk's link words for libfdt and libpcap. The patch
`config-find-no-optional-library-of-the-build-host` of `native/patches` gives each of the five
lookups Meson's dependency that is never found, so the development files of the five change no
line of `rte_build_config.h` and no link word of libdpdk on any host, and `build` probes none
of them. The pinned SPDK's own `configure` still looks up libbsd and libarchive, by
`pkg-config libbsd` and `pkg-config libarchive`: where it finds one, one line of the install's
`spdk/config.h` reads `#define SPDK_CONFIG_HAVE_LIBBSD 1` or
`#define SPDK_CONFIG_HAVE_LIBARCHIVE 1` where it read `#undef` (the pinned SPDK's
`genconfig.py` writes one line for each setting, either way), and `spdk_syslibs.pc`
holds one link word more. `measure` takes the `#define SPDK_CONFIG_` lines of that header
into the `Configure` line of the install's own `build.txt`, and `record` holds the install to
that measurement; a record's lineage holds no `Configure` line and its header digest does not
cover that header, so no shipped record reads either.
`the_checkout_s_patches_hold_dpdk_s_lookups_of_five_unused_libraries_to_not_found` of
`crates/kestrike-tools/tests/rust_lane_native.rs` applies the checkout's patches to the pinned
lookups and holds each of the five to that one answer, and
`the_controlled_build_refuses_a_host_without_a_lookup_of_the_records_hosts_ahead_of_its_clone`
of that file holds the refusal over stand-ins of `cc` and `pkg-config`. A missing `make`
stops the build behind `configure` with the word's own line,
`native-install: make cannot be started: <error>`. Behind `make install`,
`build` refuses a stage that holds, below the prefix `configure` got, an entry other than a link
whose mode gives its group or others write access, since the copy keeps each mode:
`install.sh: the stage holds an entry whose mode lets its group or others write it, and the copy keeps each mode`.
The read covers the entries the copy takes. A default ACL of the scratch directory gives
`make install` such entries under any umask where it makes one with a plain `mkdir` or create; an
entry staged with a mode of its own, as `install -m` sets one, keeps that mode. The same ACL
gives the group write access to the directories `build` makes for the stage, from `DESTDIR` down
to that prefix, which stay in the scratch tree. `build` then
enters the printed path with `cd -P` and requires the device and inode
of its working directory to be the numbers the word printed: for `directory` the directory itself,
and for `parent` the parent, in which `build` makes PREFIX's last name with `mkdir -m 0755`, which
fails on a name that stands and sets the mode in the creating call, and enters it as `./NAME`, so
a last name of one dash is a name and not
Bash's previous directory. `build` takes the made directory's numbers from the working directory
it entered, and requires that this user owns that directory and that its parent is the judged
one. In both branches it reads the mode of the directory it entered and stops with
`install.sh: PATH has a mode that lets its group or others write it` at a group or other write
bit. Under a parent whose default ACL gives a group write access, a plain `mkdir` makes a leaf
that group can write whatever the umask; the mode of the creating call bounds the group class,
which is the mask of the leaf's ACL, so a leaf of mode 0755 gives no named user or group of an
ACL write access either. `build` makes `share` and `share/spdk-sys` the same way where the stage
brought none. From that working directory `build` requires that the directory
still holds no entry, read with `find`, whose failed listing of a directory without read access is
a refusal, and that PREFIX as configured names it. It copies the entries of the stage into it
(`cp -a --remove-destination`), so PREFIX keeps its own mode and owner and a staged name that
stands is replaced and never written through, requires once more that PREFIX names it, and writes
`build-inputs.txt` and, once `measure` has read the whole install through the same working
directory, `build.txt`. Each of the two files is written under a name `mktemp` makes beside its own
and renamed over it, and `build` refuses an install whose `share` or `share/spdk-sys` is a link. A
comparison that fails ahead of the copy stops the build with every directory as it stood, but for
the empty last name `build` made for a PREFIX that named no entry. The comparison behind the copy
stops it with the install in the judged directory and neither file written. The refusals are
`install.sh: PATH is no longer the directory the build judged before its clone`,
`install.sh: PATH cannot be listed, so the build cannot tell that it still holds no entry`,
`install.sh: PATH holds an entry made after the build judged it empty`,
`install.sh: PATH named no entry before the clone, and the build cannot make it`,
`install.sh: PREFIX no longer names PATH, the directory the build judged before its clone` and
`install.sh: PATH/share/spdk-sys stands behind a link of the install; build writes its two files into the install`,
and, for a made last name that another entry replaced,
`install.sh: PATH is no longer the directory the build made`.
A link of PREFIX that changes during the build therefore moves no file of the install: the copy
and the two files go to the directory the word judged or nowhere. `record`, the last step, reads
the install by PREFIX as `pkg-config` names it. Where `build` calls it, `record` gets the numbers
of the directory `build` installed into and the `build.txt` of the build's scratch tree. `build`
notes those numbers in the file `held` of its scratch tree and reads them back with Bash's
`read`, which fails on a file it cannot read, on an empty one and on a line cut short of its line
feed: it stops with
`install.sh: the build's note of the directory it installed into cannot be read whole`, and with
a line that shows the text where the note holds another form than `DEVICE INODE`, so `record`
under `build` always gets the numbers and runs both comparisons. `record`
requires that PREFIX names that directory ahead of its first read and again ahead of its write,
and at the same two places that the install's `build.txt` holds the bytes this build wrote, and
stops with
`install.sh: PREFIX no longer names the directory the build installed into` or
`install.sh: FILE holds other bytes than this build wrote`. Between the two it reads the `Source`
line and the measurement from the scratch tree's file, so the record holds the `Source` and
`Patches` lines of this build.
Called alone, `record` reads both from the install's `build.txt`. Ahead of that read `record` holds
the file to the prefix's own build and to the size under which the crate's build reads it: it
resolves PREFIX and the file, each link followed, and stops with
`install.sh: FILE resolves to PATH, outside the resolved prefix ROOT; record reads the record of the prefix's own build`
where the file stands outside the resolved prefix, and with
`install.sh: FILE holds more than 1048576 bytes; the controlled build writes about ten kilobytes`
for a longer file. Both searches for the `Source` line read one snapshot of the file, of that
bound and a byte at the most. Under `build` and called alone it requires that
the include root `pkg-config` names is the directory `PREFIX/include`, by device and inode, and
stops with
`install.sh: the install's pkg-config names the include root DIRECTORY, which is another directory than PREFIX/include`,
so the header digest reads the headers of the install whose archives it measures. It writes the
new record under a name
`mktemp` makes in `src/generated/` and renames it over the record, so a second hard link of the
record keeps the old bytes. It holds `src/generated/lock` exclusively around that rename and
stops with
`install.sh: RECORD changed while record ran, so it stays as it is; run install.sh record PREFIX again`
where the record differs from the copy it read ahead of the lock. It takes that copy ahead of
its first read of the record's target line and header digest, through the words
`target-line` and `header-digest`, and it gives the copy to the word
`named-output`: where the word refuses the copy, `record` stops with
`install.sh: RECORD is no install record, so it stays as it is; in a private checkout on a host that regenerate.sh serves, SPDK_PKG_CONFIG_PATH=PREFIX/lib/pkgconfig crates/spdk-sys/regenerate.sh writes this install's record (the script reads /usr/local/lib/pkgconfig where that variable is unset); where that checkout holds the pins, the patch set and the build inputs that this install's build recorded in PREFIX/share/spdk-sys/build.txt, and the install measures as that file records, install.sh record PREFIX then writes its lineage`.
It gives the word the record it assembled as well, ahead of the lock and the rename: where the
lineage takes a record past the word's 1 MiB, `record` stops with
`install.sh: RECORD with the lineage of PREFIX is no install record, so it stays as it is`.
So `record` writes a lineage only to a record the sweep takes, and a record that holds a carriage
return ahead of another byte than a line feed, or as its last byte, stays as it is. Both of its
renames and the sweep's removal take `-f`, so a writer asks nothing at a terminal while it holds
the lock.

`build` starts the word `apply`, which copies the patches of `native/patches` into its scratch tree, applies that copy with
`git apply` and prints the `Patches` digest of that copy. Behind `measure`, which reads the
checkout's patches through the word `patches`, it requires the `Patches` line of `build.txt` to be the digest of the copy,
and stops with `install.sh: DIRECTORY holds other patches than the build applied` where a patch
changed in between. `measure` exits 1, with no measurement on its standard output, where the patch
directory cannot be listed, a patch cannot be hashed, `build-inputs.txt` or the configure text
cannot be read, an archive cannot be listed or hashed, or the sort of the compilers' names fails.
A `native/patches` that names no entry
is a directory the word `patches` cannot list, so `measure` exits 1 there with
`install.sh: reading the patch set under DIRECTORY failed` behind the word's own line. It tells a
`build-inputs.txt` that is absent from a
failed lookup by listing the directory that would hold it: the file reads as `unrecorded`
only where the listing of the directory above
holds no such name. A `patches` that is a file, a `share` the user cannot search and a
`build-inputs.txt` that is a directory each end `measure` at exit 1. `measure` enters `LIBDIR`
with `cd -P`, so a relative `LIBDIR`, as `build` gives it, is entered from the directory the
process stands in; Bash's plain `cd` enters the path it forms from the text of `PWD`, which names
another directory once the working directory was renamed.

The word judges one reading of the file system, and `build` holds the directory of that reading
by its device and inode from the copy on. Those comparisons hold against a link or a name that
changed by a caller's mistake; a process of the build's own user that changes one between two
system calls of the build is inside the trust boundary, as
[Who the controlled build trusts](#who-the-controlled-build-trusts) states. `access` answers for the real user and group. The byte list holds
for the prefix; the `CONFIGURE_OPTION`s of `build` reach `configure` as the caller wrote them.

`cleared -- COMMAND [ARGUMENT ...]` replaces the tool's process with COMMAND under an environment
of a fixed list, `KEPT` of `crates/kestrike-tools/src/tools/native_install/cleared.rs`:
`PATH`, `HOME`, `TMPDIR`, `CC`, `CFLAGS` and `LDFLAGS`, each with the value the tool's own
environment holds and absent where it holds none. COMMAND runs in the caller's working directory
on the caller's three streams, with SIGPIPE at its default action, and its exit code is the
word's. A stream the caller closed reaches COMMAND open on `/dev/null`: the runtime of the tool's
process opens that file at each of the descriptors 0, 1 and 2 it finds closed at its start.
COMMAND inherits the action of every signal the caller ignores other than SIGPIPE: the tool
starts COMMAND ahead of the SIGXFSZ handler of its own writes, which `execve` would reset to the
default action. The start is `exec_last` of `crates/kestrike-tools/src/process.rs`: for a bare COMMAND it
tries each candidate of the `PATH` COMMAND gets with `execve`. The exit code follows the error of
the start: 127 where it is `ENOENT`, which a missing COMMAND gives and also a script whose
interpreter is missing, and 126 for every other error, as `EACCES` for a file without the execute
bit or under a directory the user cannot search and `ENOEXEC` for a file with no interpreter
line. Neither code alone tells whether the file exists. Each prints
`native-install: COMMAND cannot be started: <error>`.
`build` starts `configure`, `make`, the compiler probe of `build-inputs.txt` and the version
read of each host program through the word,
and `record` starts `native/header-digest.sh` through it. `build` exports `CC`, `CFLAGS` and
`LDFLAGS` ahead of its first start, so `CFLAGS` and `LDFLAGS` reach those programs as the script's
shell holds them, which is how `build-inputs.txt` records them. `configure` and `make` get the
shell's `CC`, or `cc` where it holds none, with the build tree's prefix map behind it:
`-ffile-prefix-map=TREE=/spdk-sys-build -fdebug-prefix-map=TREE=/spdk-sys-build`, where TREE is the
directory `mktemp -d` made for the build, and the same two flags once more for the tree's resolved
path where that differs from its spelling. `make` also gets the word `CXX=c++` with the same map
behind it: `cleared` hands on no `CXX`, so the makefiles of the pinned SPDK compile C++ with `c++`
either way. The compiler probe starts the shell's `CC` as it stands. `build-inputs.txt` records the
shell's `CC` in its `env` line and the map in a line of its own,
`map -ffile-prefix-map=TREE=/spdk-sys-build -fdebug-prefix-map=TREE=/spdk-sys-build`, with the word
`TREE` in the tree's place, so the file holds the same bytes whatever name `mktemp` drew. The map
gives the compilers one name for the build tree in debug information and in `__FILE__`. The first
flag reaches the C and C++ compilers. The second reaches the assembler as well, which GCC 11 gives
no map for `-ffile-prefix-map`. `CC` carries the map because it is the one variable that reaches
SPDK's makefiles, the configure and make of isa-l and isa-l-crypto, and DPDK's meson. `build` stops
ahead of its clone with
`install.sh: the build tree TREE, which resolves to PATH, holds a byte outside BYTES, and the compilers' prefix map names it as one word; set TMPDIR to a directory of those bytes`
where the tree's name, as spelled or as resolved, holds a byte outside the byte list of a PREFIX,
as a `TMPDIR` with a space or `=` in its path gives. The map reaches the compilers alone. The
installed `include/spdk/config.h`, `lib/pkgconfig/spdk_dpdklibs.pc` and
`lib/pkgconfig/spdk_syslibs.pc` hold the build tree's path as SPDK's `configure` and makefiles
wrote it, and libtool's archiver writes
the time of the build into the member headers of `libisal.a` and `libisal_crypto.a`. So the
`Configure` line of `build.txt` and its `Archive` lines for those two archives differ between two
builds of one source. No other variable and no exported
function of the caller reaches those programs: `DESTDIR`, `prefix`, `bindir`, `libdir`,
`includedir` and each `CONFIG_*` variable, which the makefiles of the pinned SPDK read ahead of the
configured prefix; `MAKEFLAGS`, `MFLAGS`, `GNUMAKEFLAGS`, `MAKEOVERRIDES`, `MAKEFILES`, `MAKE` and
`MAKE_COMMAND`, which Make reads; `BASH_ENV`, whose file each Bash script of the build would run;
and `CXX`, `CXXFLAGS`, `LD`, `TARGET_ARCHITECTURE` and `PKG_CONFIG_PATH`, which `build-inputs.txt`
does not record. A build that needs another compiler names it through `CC`. `build` starts
`make install` with `setup_cmd=true` on its command line. The install step of the pinned SPDK's
`python/Makefile` runs `$(setup_cmd)` on the tree's `python` directory, and its own value is
`pip install --prefix=PREFIX --root DESTDIR`; a variable of Make's command line replaces the
makefile's assignments, so the step runs `true`. The build therefore starts no pip and stages no
Python package: PREFIX holds no `bin/spdk-cli`, `bin/spdk-rpc` or `bin/spdk-sma` and no
`lib/python*`, and a `spdk` package that an earlier install left in the interpreter's site
directory stays as it is. The build still starts Python: Meson is a Python program, DPDK's build
runs Python scripts, and `python/Makefile` asks `python3` for its library directory each time
Make reads it. `PIP_CONFIG_FILE` and every other variable of pip reach neither `configure` nor
`make`. `build-inputs.txt` holds no line for `setup_cmd`, which changes no archive and no
header, so an install built before this form keeps its `Build inputs` digest.
The launcher and the
tool run under the caller's environment without `BASH_ENV`, and `git`, `nproc` and the script's
own commands under the caller's environment whole. `build` sets its umask to 022.
`native/header-digest.sh` starts its compiler under `PATH`, `HOME` and `TMPDIR` alone, whoever
starts the script, and the build script of `spdk-sys` starts the digest scripts and the `cc` of
its shim and probe compiles under the same three, `KEPT` of `crates/spdk-sys/build.rs`.
The script changes to the crate directory and starts
`cc -Inative <the install's flags> -M -MT x native/bindings.h`, as `compile_shim` of
`crates/spdk-sys/build.rs` starts the shim's compile in that directory with `-Inative` ahead of the
install's flags, so a file the flags force in is one file to both. It refuses an include root that is no
absolute path, and it reads the listing by the table in its own text: the driver answers as GCC does, the
listing is one rule of at most 1 MiB, a file the flags force in with `-include` is listed under the include
root and a flag that forces one in by another spelling is refused, and a listed name that is no absolute
path is `native/bindings.h` or `native/shim.h`. It refuses a response file in every place among the flags,
flags that end in `-include` with no name, a listed absolute name that holds a tab or a number sign raw, and
an include root that holds a `bindings.h` or a `shim.h`.
So
`record`, `regenerate.sh` and a Cargo build read one digest of one install under any caller's
`CPATH` or `BASH_ENV`, and the shim compiles under the include path that digest was taken
under: GCC searches
`CPATH` ahead of a `-I` that names a system directory, as `/usr/local/include`. The digest covers
the headers `native/bindings.h` reaches. Seven headers of the install stand outside the digest:
the C sources under `native/` reach them and `bindings.h` does not. They are `bus_driver.h`,
`bus_pci_driver.h`, `dev_driver.h`, `rte_bus_pci.h`, `rte_pci.h` and `rte_tailq.h`, which
`native/registry.c` and `native/ena_probe.c` reach, and `spdk/log.h`, which `native/shim.c` and
`native/log.c` reach.
A change to one of the seven changes no record's header digest. The digest's set stays as it is,
since another set gives every install's record another digest.
`select_tests::the_guide_names_each_header_the_shim_reaches_outside_the_header_digest` of
`crates/spdk-sys` takes both sets from the host's compiler and install and holds this paragraph
to their difference. The digest script makes each relative entry of `PATH`, the empty one included, absolute
against its caller's working directory ahead of its `cd`, so its `cc` is the one the build
script's own starts find from that directory. `regenerate.sh`
unsets `CPATH`, `C_INCLUDE_PATH`, `CPLUS_INCLUDE_PATH`, `OBJC_INCLUDE_PATH`,
`CCC_OVERRIDE_OPTIONS`, each `BINDGEN_EXTRA_CLANG_ARGS*` variable and `TARGET` ahead of its `clang` and
`bindgen` starts: bindgen 0.73.2 reads `BINDGEN_EXTRA_CLANG_ARGS_<target>` for the target `TARGET`
names alone, and Bash holds no variable of a hyphenated name to unset. The script unsets
`GLOBIGNORE`, makes a relative `TMPDIR` absolute against its caller's working directory, holds
each digest script's answer to its form (64 hexadecimal digits, 16 for
the output's name) before it names a directory by one or writes one into a record, and writes
the record under a fresh name beside the install records' directory and renames it. It holds
`src/generated/lock` exclusively from the copy of its output through its sweep. For the sweep
it starts the word `unnamed-outputs` once, with the lock's descriptor closed for that start,
holds the answer to lines of 16 lowercase hexadecimal digits and removes the directories of
`outputs` the answer names, and no other. Where the word refuses, the script stops with
`regenerate.sh: reading the install records failed, so every output stays` behind the word's
own line, and where the answer has another form, with
``regenerate.sh: native-install unnamed-outputs answered `<answer>`, which is no list of output names, so every output stays``;
in both cases every output is in place. The header
digest script keeps each header the compiler names under
`includedir` as spelled or under its physical path, by the header's path below `includedir`, and
stops with a message where the compiler names none or where its `sort` of the names fails. The install is the work of the pinned
`configure` and makefiles under the options and variables `build` gives them: the rule is no
sandbox.

`archives LIBDIR` prints one line for each entry of LIBDIR whose name ends in `.a` and starts with
another byte than `.`, in the byte order of the names: the SHA-256 of the entry's bytes, two spaces
and the name, as `sha256sum` prints a file. A name that holds a backslash or a line feed gives a line
that starts with a backslash and holds `\\` and `\n` in their places. `measure` writes the lines of
the `libspdk_` and `librte_` archives to its file `native-archives.txt`, prints every line behind
`Archive: ` and writes those `Archive: ` lines to its file `native-archive-rows.txt`.

`patches ROOT` prints the SHA-256 of the lines of the `.patch` entries of the directory `patches`
under ROOT, selected and ordered the same way and each named by `patches/` and its name, and a line
feed. For no patch it prints the SHA-256 of the empty text. `measure` prints the digest as its
`Patches` line. The build script of `spdk-sys` takes the same digest of the crate's own
`native/patches` and hands it to the library as `COMMIT_PATCHES`, beside `INSTALL_PATCHES`, the
digest on the `Patches` line of the build record of the install it links; the row of
[Rules held twice](#rules-held-twice) for `sums.rs` and `crates/spdk-sys/build.rs` names the two
holders and their cases.

The build script compares the two digests with nothing. It holds an install to the patches by
what the linked archives contain. A check refuses an install without one of the patches `0001` to
`0007` or `0012` in every build. For each of `0008` to `0011` and for `0013` the script reads one
symbol, a row of
`MARKED_PATCHES` in `crates/spdk-sys/native/metadata.rs`: three marks in `librte_net_ena.a`, and
`eal_memalloc_set_page_hold` and `eal_config_finds_no_optional_library` in `librte_eal.a`. Where an archive defines no such symbol, a build of
the release profile, or of a profile that inherits it, stops and names each absent patch by its
file, and a debug build goes on and prints the same line once as a `cargo::warning`. Cargo's
`PROFILE` alone selects between the two: no other variable and no feature or flag lets a release
build pass, and a bindings-only build, which links no library, reads no archive. An install with a
further patch passes. `crates/spdk-sys/native/install.sh build PREFIX`, run from the checkout with
another absolute path, absent or an empty directory, as PREFIX and with the options of the refused
install's own build that name no destination, `--enable-asan` and
`--target-arch` where it took them, makes an install of the same kind with every patch, and
`SPDK_PKG_CONFIG_PATH=PREFIX/lib/pkgconfig` names it; the line gives this remedy, as the
refusals of the checks of the patches `0001` to `0007` and `0012` do. The refusals of the checks
of `0001`, `0002` and `0003`, which are handed no prefix, name the refused install's prefix in
words where the others give its path. A change that
adds a patch adds its check or its row:
`each_patch_of_the_checkout_has_a_check_or_a_mark_that_the_build_knows` of
`crates/spdk-sys/src/select_tests.rs` fails for a patch file with neither. The thirteenth patch
holds DPDK's lookups of five libraries of the build host
to one answer, and its row reads the mark that it defines in a file of the EAL that every target
compiles: the mark shows that the patch was applied to the tree the archive was built from, as
`docs/decisions/2027-01-02-0210-the-lookups-patch-has-a-mark.md` states. The header digest refuses an install built without it on a host that holds one of
the five, against a record taken from an install with none of the five lines, as each shipped
record is. It is no check of the patch itself: an install built without the patch on a host
with none of the five digests alike, and a record regenerated from an install that holds such a
line accepts that install.

`apply ROOT COPY TREE` makes the directory COPY and the directory `patches` in it, each at mode 0700
by a create that fails on an entry of that name, and writes each patch of ROOT into a new file
there. With every copy written it runs `git -C TREE apply` on each copy in the byte order of the
names, under `LC_ALL=C`, so Git's refusal of a patch reads in English. Each apply changes the files
of TREE by their paths from TREE, a file of a submodule among them, and leaves the index of TREE and
of each submodule as it stands. `apply` prints the digest `patches` prints for the bytes it copied.
`build` compares that digest with the `Patches` line it measures behind the build.

Each of the three words exits 1 with a diagnostic on standard error for a directory it cannot list,
for a selected name that is not UTF-8 or holds a carriage return, and for a selected entry that it
cannot open or read or that is no regular file by its opened descriptor. `apply` also exits 1 for a
COPY it cannot make and for a `git apply` that fails, with the command and Git's standard error in
its diagnostic.

The cases of `crates/kestrike-tools/src/tools/native_install/register_tests.rs` that give
`arm-part` a path hold each acceptance and refusal on a directory of their own; the row of a
mode 000 register is skipped with a line where the process opens such a file, as root does.
The two decoder cases give `decoded` byte strings, and the case of a read that fails gives
`head` a reader of its own in the place of the opened file: it yields its bytes and then fails
each read with `EIO`, at the start of the text and behind a whole register text. The cases of
`prefix_tests.rs` stand on directories of their own as well, and four of them take a path of
the host as their input: the case of the byte list looks up `/x<byte>y` under `/` for each of
the 67 listed bytes; the case of the names the kernel resolves per process reads `/proc/self/root`,
`/proc/<pid>/root`, `/proc/thread-self/root`, `/proc/self/fd/<n>` and `/dev/fd/<n>`, and returns
ahead of those lookups, with no line, under a scratch root whose path holds a byte outside the list; the case
of an entry on procfs reads `/proc`, `/proc/self`, `/proc/self/cwd`, `/proc/self/status/under`
and `/`; and the case of an absent PREFIX under the root directory looks up a name under `/`
and lists `/root` where the tool admits that PREFIX. The row of `build` over a register whose read fails behind its open, in
`crates/spdk-sys/src/select_tests.rs`, reads `/proc/self/mem`. That case runs a copy of the
script under a stand-in launcher that answers `prefix` from a file and hands `arm-part` to the
checkout's launcher, so the PREFIX byte list stops no build of the case ahead of its register
read, and the row requires `EIO` of the tool's refusal. A scratch root whose path holds a
colon still stops the case, whose stand-in directory stands in `PATH`. Where `/proc/self/mem` does not open as a regular file
that fails a read at its start, the row is skipped with a line that names the case, and the
case's two rows of a link run. The rows of a listing that fails give
`empty` a failed open and a failed read as values, so they hold under every user; the rows that set a
directory's mode are skipped with a line where the process lists a mode 0300 directory, as root does,
and a guard returns each mode to 0700 ahead of the scratch tree's removal. One case gives `resolved_by`
the stand-in `lexical` in the place of `canonicalize`, which resolves `..` from the components of the
path as such a `realpath` does, and holds `file/../empty` to the lookup's `ENOTDIR`. That case, the
row of the spelling over the path limit and, where the modes bind, the row of a `..` behind the mode
0600 directory fail on Linux where the lookup is taken out of `bound` of
`crates/kestrike-tools/src/fis_controller/bound.rs`, which `resolved_by` calls and which the fault
controller's close-out calls for the hardware manifest's path.
`crates/kestrike-tools/tests/native_install.rs` starts the built binary and holds the script's pin to
the line `arm-part` prints and the script's `LISTED` to the tool's, the lines of `archives` and the
digest of `patches` to the host's `sha256sum`, `apply` to a Git tree of its own and the answer of
`digest-prefixes` to one line. The cases of
`crates/kestrike-tools/src/tools/native_install/digest_tests.rs` hold both answers of
`digest-prefixes` and its refusal, and
`the_build_and_the_tool_s_word_give_one_answer_for_each_row_of_the_prefix_rule` of
`crates/spdk-sys/src/select_tests.rs` gives one table of rows to the word, started through the
launcher, and to `prefixes` of `crates/spdk-sys/native/select.rs`. The cases of
`crates/kestrike-tools/src/tools/native_install/sums_tests.rs` hold the selection, the order, the
line's form and each refusal; a listing that fails gives `selected` a failed open and a failed read
as values. `the_build_and_the_tool_s_word_give_one_digest_for_the_commit_s_patch_set` of
`crates/spdk-sys/src/select_tests.rs` holds the line `patches` prints for the crate's `native`
directory, started through the launcher, to the library's `COMMIT_PATCHES`, and
`the_build_takes_the_commit_s_patch_set_by_the_tool_s_rule_on_every_name` of that file gives one
scratch tree to the compiled build script and to the word and holds both to one digest and to the
same refusals. The case of `identity` in `crates/kestrike-tools/tests/native_install.rs`, a file of the
tools crate's test target `tools`, holds the
line to the numbers of the second line of `prefix` and to the line `stat -c '%d %i'` prints, and
to the line of `stat` alone under a scratch root whose path holds a byte outside the list;
that file's cases of `cleared` hold the variables, the arguments, the working directory, the streams and
the action of SIGPIPE its command starts with, and the exit codes. That file's case of a PREFIX through
`/proc/<pid>/root` starts `unshare` for a process with a mount namespace of its own, and its case
of a procfs under another mount point starts the binary in such a namespace behind
`mount --rbind /proc`; each is skipped
with a line where the system gives the user none, and returns ahead of `unshare` under a
scratch root whose path holds a byte outside the list. The unit cases of the owner and the mode set a
directory's mode themselves; the cases that expect an accepted PREFIX take the mode the test
process's umask gives a new directory, 0755 under the umask 022 of the lanes. The cases of `crates/spdk-sys/src/select_tests.rs` that run the script's
`build` over stand-ins of `git`, `configure` and `make`, that file's case of the prefix rule's rows, and the cases of
`crates/kestrike-tools/tests/rust_lane_native.rs` that run its `build`, its `record` or its `measure`, start the
tool through the launcher: they fail on a
host without the pinned toolchain. The case of an answer of another form and the case of an entry
made behind the emptiness check run a copy of the script
under a stand-in launcher, and
`record_takes_the_digest_s_prefixes_from_the_tool_and_stops_where_the_launcher_fails` of
`crates/kestrike-tools/tests/rust_lane_native.rs` puts a stand-in in the launcher's place. The stand-ins of `configure` and `make` start under the tool's `KEPT`
variables, so they find their case's directory through `TMPDIR` and list the variables they start
under, and the case of the build script runs `build.rs` whole against the host's install. The first case of `select_tests.rs` to start `bash` starts the
launcher once, in the environment each of those cases gives `bash` and with the test process's `PATH`,
ahead of a `PATH` whose first entry holds a stand-in `cc`. Under a build
directory whose resolved path holds a byte outside the list, their accepting rows assert the byte
refusal. `measure` starts the words `patches` and `archives` and `regenerate.sh` the word `scratch`, so the cases that run either
start the launcher too: a copy of the crate stands under a directory whose `scripts/tool.sh` is a
link to the checkout's launcher. The unit cases of `scratch_tests.rs` hold the guard of the
pre-push cases that store a signal in the record the scratch rule reads. The two cases of the
default ACL, one of `select_tests.rs` and one of `rust_lane_native.rs`, set one with `setfacl` and
are skipped with a line where that gives a new directory no group write access, as on a file
system without ACLs. The case of `record`'s scratch steps in `rust_lane_native.rs` puts a
stand-in `mktemp` ahead of the one on `PATH`. The cases that expect an admitted `TMPDIR` stand
under the build directory and the test process's own `TMPDIR`: they fail where a directory on
the way to `TMPDIR` gives its group or others write access without the sticky bit. Every case of
`spdk-sys` that takes its directory from `scratch` of `crates/spdk-sys/src/generators_tests.rs`,
a `Tree` of `select_tests.rs` among them, fails where a directory from `/` to the build's
resolved output directory belongs to another account than the run's user and root or gives its
group or others write access, sticky or not, as a checkout made under a umask of 002 does.
The cases of `crates/spdk-sys/src/answer_tests.rs` hold the reader's table over written answers and its
start over the crate's install.
`answer_prints_the_words_of_an_answer_one_a_line_and_one_refusal_line_for_every_other` of
`crates/kestrike-tools/tests/native_install.rs` holds the word over a stand-in `pkg-config`, the cases of
`crates/spdk-sys/src/select_tests.rs` that run the compiled build script over a stand-in `pkg-config` and
over stand-in installs hold the build's refusals, and
`record_refuses_a_flags_query_that_printed_its_line_and_then_failed` of
`crates/kestrike-tools/tests/rust_lane_native.rs` holds `record`'s.
`target_line_prints_each_record_s_target_line_and_refuses_one_outside_the_build_s_form` of
`crates/kestrike-tools/tests/native_install.rs` holds the word `target-line`,
`header_digest_prints_a_record_s_header_digest_and_refuses_a_value_of_another_form` the word
`header-digest`, `answer_starts_pkg_config_under_the_tool_s_path_and_the_two_search_paths_alone` the
environment of the word `answer`'s start, and
`answer_refuses_a_metadata_path_that_is_no_utf8_ahead_of_any_start_of_pkg_config` its refusal of a METADATA
that is no UTF-8.

### Who the controlled build trusts

One trust model holds for `build`, `record`, `measure` and the words of the tool. This section,
[the CI guide](ci.md) at its two sites of a controlled build and the header of
`crates/spdk-sys/native/install.sh` state it:

- The build runs as one user, into a PREFIX that user owns. The word `prefix` holds that: the
  directory `build` installs into, or the parent of a PREFIX that names no entry, is the real
  user's own with no write access for its group or for others. That user also owns the checkout,
  where the launcher writes `target/tools` and `record` writes the install record under
  `crates/spdk-sys/src/generated/installs/`. The scratch directory `TMPDIR` names, where
  `build` keeps its tree and its stage, is that user's or root's on its whole path, with no
  directory another account can rename an entry in: the word `scratch` holds that.
- Root acts once, and only for a PREFIX whose parent is a directory of root, as `/opt`: where
  PREFIX names no entry, root makes the empty directory and gives it to that user with
  `mkdir -m 0755 -- PREFIX` and then `chown -h -- <user> PREFIX`.
  `mkdir` fails on a name that stands, a directory or a link, and `chown -h` changes the owner
  of the name itself, so root hands over no directory that held an entry. Every other step is
  that user's, and the install stays
  that user's tree: root changes no owner under it, removes nothing and takes nothing back. A
  PREFIX under a directory the user owns needs no act of root, since `build` makes its last
  name.
- Each process of the build's user is inside the trust boundary. Such a process can write
  everything the build writes, so what it changes between two system calls of the build, a link
  it retargets or a directory it renames, is outside what the checks hold. The rule of the word
  `prefix`, the comparisons of `build` and the refusals of `record` keep a caller's mistake and
  a caller's environment away from the install: an occupied or misspelled PREFIX, a PREFIX that
  each process resolves on its own, a variable that sends the install elsewhere and a link of
  PREFIX that names another directory by the time of the copy.
- An install that an account that runs jobs must not write is made read-only for that account
  by the operator, by the operator's own means, once `build` has exited 0. That act is the
  operator's and stands outside `install.sh`, which reads no account and checks no owner of the
  finished install. The
  lanes link whatever stands at the path their workflow reads, and the committed records hold
  no archive digest, so the operator's act is what keeps a job's account from rewriting an
  archive. The act covers the path as well as the tree: an account that can rename or replace a
  name on the way to PREFIX, a directory above it or a link the workflow's path passes through,
  puts another tree at the path its jobs open, whatever the modes below PREFIX. The same holds
  for an install made by hand from the SPDK tree, as
  `crates/spdk-sys/src/lib.rs` gives the commands.

PREFIX is a directory of its own, as `/opt/spdk-v25.05.1-x86-64-v2`. Where it holds an entry,
`build` refuses it as occupied and changes nothing: `build` takes nothing from an earlier
install, and that tree stays its owner's to keep or remove. `/usr/local`, which root's `PATH`
and the loader search, is no PREFIX of a controlled build: it holds other entries, `build`
refuses it as occupied, and [the simulation hosts guide](sim-hosts.md) gives the install under
it from the SPDK tree.

After a `build` that stopped in its `record` step, `install.sh record PREFIX` writes the lineage
once the record's target line and header digest are the install's and the install measures as
its build recorded, in place of a second `build`;
`regenerate.sh` reads the install it rewrites the record for through
`SPDK_PKG_CONFIG_PATH=PREFIX/lib/pkgconfig`, a sanitized install included. `build` puts
`build.txt` into the install once its measurement is whole, and `record` refuses an install
without that file and one whose `Source` line names other commits than the script pins, so a
`build` that stopped ahead of that file is built again, into an empty PREFIX.

The repository ships seven install records, and each serves the installs of one target, core
and sanitizer whose headers digest as the record's: `aarch64-unknown-linux-gnu-neoverse-v1`
(Graviton3), `aarch64-unknown-linux-gnu-neoverse-v2` (Graviton4, and Graviton5 under
`-Dplatform=v2`) and its `-asan` record, the portable `x86_64-unknown-linux-gnu-x86-64-v2` and
its `-asan` record, which a build with `--target-arch=x86-64-v2` selects on a host where DPDK's
configuration adds no flag of its own (at the pinned commit `config/x86/meson.build` adds
`-mno-avx512f` where its probe of the assembler or of the compiler fails, and libdpdk's
metadata carries that word into the install's flags), and
`x86_64-unknown-linux-gnu-native` with its `-asan` record, which hold the headers of the one
build they were taken from, since `rte_build_config.h` names what that build's compiler gave
for its CPU (`RTE_COMPILE_TIME_CPUFLAGS`): another build digests alike where it wrote the same
bytes, on whatever CPU it ran. Three things turn an install down, at `record` and in the build
script of `spdk-sys` alike. Each refusal states what was read, the flags line or the record
and the digests, and names each route on with the condition under which it applies; neither
text says how a build that it has not read would end, and the two name the same routes under
the same conditions. No record names its target and core, as for a Graviton2 build
(`neoverse-n1`) or another `--target-arch`: `record` exits 1 with the missing record's line
above, and the build script with
``no install record names `LINE` (recorded for TARGET: LINES); in a private checkout on a host that crates/spdk-sys/regenerate.sh serves, run that script with SPDK_PKG_CONFIG_PATH naming this install's metadata, as this build read it (the script reads /usr/local/lib/pkgconfig where that variable is unset): it writes this install's record into that checkout``,
to which it adds for the target `x86_64-unknown-linux-gnu`, the one target whose portable install the records name,
and for an install whose flags do not name `-march=x86-64-v2` already,
`; or crates/spdk-sys/native/install.sh build PREFIX --target-arch=x86-64-v2, where PREFIX is another absolute path, absent or an empty directory, builds the portable install, which selects a shipped record where its flags are that record's; set SPDK_PKG_CONFIG_PATH to PREFIX/lib/pkgconfig`.
For
a target other than `aarch64-unknown-linux-gnu` and `x86_64-unknown-linux-gnu`, a musl one
among them, the text behind the semicolon is
`the install records name the targets aarch64-unknown-linux-gnu and x86_64-unknown-linux-gnu alone, and crates/spdk-sys/regenerate.sh writes a record of the GNU target that its host's machine names, so no regeneration writes a record of TARGET: build the crate for one of those two targets`.
For flags that name no `-mcpu` and no `-march` word, which `regenerate.sh` refuses at its
first read of them, it is
`this install's flags name no -mcpu or -march core, and crates/spdk-sys/regenerate.sh refuses an install whose flags name none`,
with `; ` and the portable build behind it for the x86-64 target and
`, so no route goes on for this install` for the AArch64 one; `record` stops at such flags
ahead of its routes, with `install.sh: the install's flags name no -mcpu or -march core`.
For an AArch64 install the build script, which is handed no header, puts the guard's
condition ahead of the regeneration,
`where this install's rte_build_config.h defines RTE_MACHINE as neoverse-n1, neoverse-v1 or neoverse-v2, the machines that the crate's CPU guard, crates/spdk-sys/native/cpu.c, holds a rule for,`,
and behind it
`; the build compiles that guard against this install's headers, and the guard admits no other machine`,
where `record` reads the header and names the regeneration, the header's machine and no
route, or the condition, as above.
Or the record of the install's core holds other flags, which `record` reads by the record's
name and the build script as an install that no record names. `record` exits 1 with
``install.sh: RECORD records `LINE`, not this install's `LINE`; in a private checkout on a host that regenerate.sh serves, SPDK_PKG_CONFIG_PATH=PREFIX/lib/pkgconfig crates/spdk-sys/regenerate.sh writes this install's record (the script reads /usr/local/lib/pkgconfig where that variable is unset), in the place of the record of that name; where that checkout holds the pins, the patch set and the build inputs that this install's build recorded in PREFIX/share/spdk-sys/build.txt, and the install measures as that file records, install.sh record PREFIX then writes its lineage``,
and behind it, for an x86-64 install of another core than the portable one, the portable
build in the words above. For a portable install the build script's text behind the semicolon is
`this install's flags name the portable core, -march=x86-64-v2, and no record holds this flags line;`
and the regeneration as above: neither names the portable build for an install that is a
portable one already, and neither says why its flags are not the record's.
Or the record it selects holds another header digest. `record` then exits 1 with
``install.sh: RECORD records headers with digest DIGEST, and this install's headers digest DIGEST; read what DPDK's configuration found on the build host, the `found` and `Has header` lines of the build's output, against INCLUDEDIR/rte_build_config.h: a library that the host's discovery finds or misses changes a line of that header. Two routes go on: build again on a host that holds the development files of the record's host, into a PREFIX that is another absolute path, absent or an empty directory, and with each option this install's own build took, --enable-asan and --target-arch among them, and set SPDK_PKG_CONFIG_PATH to PREFIX/lib/pkgconfig; or, in a private checkout on a host that regenerate.sh serves, SPDK_PKG_CONFIG_PATH=PREFIX/lib/pkgconfig crates/spdk-sys/regenerate.sh writes this install's record (the script reads /usr/local/lib/pkgconfig where that variable is unset); where that checkout holds the pins, the patch set and the build inputs that this install's build recorded in PREFIX/share/spdk-sys/build.txt, and the install measures as that file records, install.sh record PREFIX then writes its lineage``,
and the build script with the same two routes behind
`the installed headers (digest DIGEST) differ from the ones RECORD records;`. For an AArch64
install both stand by the header's machine as the refusals above do: `record` opens the routes
with `Where INCLUDEDIR/rte_build_config.h defines RTE_MACHINE as` and the guard's three
machines where the header shows no one definition, and ends at `No route goes on for this
install:` with the header's machine where it defines another, as for a generic install that
selected a record a regeneration once wrote for it; the build script opens them with
`Where this install's rte_build_config.h defines RTE_MACHINE as` and the three. The build script
names the first route's build with the options the record's line shows,
`crates/spdk-sys/native/install.sh build PREFIX` with `--target-arch=x86-64-v2` for a portable
record and `--enable-asan` for a sanitized one, and asks for each further option the install's
own build took: a build named bare gives a native install of no sanitizer, which selects
another record. Its second route is the regeneration, with the variable naming this install's
metadata, and names `install.sh record` under its condition. `record` compares the install's
build record with the pins of the checkout it runs in and measures the install against that
record, whose lines hold the digests of the patch set and of the build's inputs: it asks for
those inputs, in whichever checkout holds them, and refuses an install whose evidence is
missing or differs, as an install of a checkout that held one patch fewer or one that holds
no build record, whoever made the install. For an x86-64
install whose flags name `-march=native`, each of the two lines ends
`. On x86-64 the headers of a -march=native install hold what its build host's compiler and DPDK's configuration gave, so such an install of another CPU or toolchain than the record's can digest otherwise as well: crates/spdk-sys/native/install.sh build PREFIX --target-arch=x86-64-v2, where PREFIX is another absolute path, absent or an empty directory, builds the portable install, which selects a shipped record where its flags are that record's; set SPDK_PKG_CONFIG_PATH to PREFIX/lib/pkgconfig`.
For a sanitized install, each line that names the portable build names it with
`--target-arch=x86-64-v2 --enable-asan`: the portable sanitized install selects a record of its
own, and the build named without that option gives an install of no sanitizer.
`crates/spdk-sys/native/refusal.rs` holds the build script's two texts.

The routes on differ by the refusal. Where no record names the target and core, or the record
of the core holds other flags, the install has the regeneration, and an x86-64 install that is
no portable one has the portable build as well, whose install selects a shipped record where
its flags are that record's. An install of a target that no record names, an AArch64 install
whose flags name no core, and an AArch64 install whose header defines a machine that the CPU
guard holds no rule for have no route on, and the refusal says so.
Where the selected record holds another
header digest, two routes go on. A new build takes a PREFIX that is absent or empty, so the refused
install stays where it stands and `SPDK_PKG_CONFIG_PATH` names the new prefix's
`lib/pkgconfig`: on x86-64 with `--target-arch=x86-64-v2` for a `-march=native` install, and
on any host with the development files the record's host holds. The new build takes the options
of the refused install's own build, `--enable-asan` and `--target-arch` among them: named bare
it gives a native install of no sanitizer, whose flags select another record. A regeneration records the install as it stands:
`SPDK_PKG_CONFIG_PATH=PREFIX/lib/pkgconfig crates/spdk-sys/regenerate.sh`, on a host that
`regenerate.sh` serves, which is one whose `bindgen`, `clang` and `rustfmt` print the versions
the script requires (`bindgen 0.73.2`, `clang version 15.0.7 (AWS 15.0.7-3.amzn2023.0.4)`,
which is Amazon Linux 2023's package, and `rustfmt 1.10.0`), writes the record the build
reads; without the variable the script reads the install
at `/usr/local`, and it writes a record of the GNU target that `uname -m` names and of no
other. `crates/spdk-sys/native/install.sh record PREFIX`
then writes the lineage of an install whose build record names the pins of that checkout and
that measures as the record says, under the checkout's patch set and build inputs. It
compares files and measures: it refuses an install whose evidence is missing or differs, as
one that holds no build record or one of another patch set, whoever made the install, and
the build takes such an install's regenerated record with a warning that it holds no lineage. The regeneration writes tracked
files, the install's record and its output, beside the shipped records or in the place of the
one whose name the install's flags give, so run it in a private checkout, a clone of the
builder's own that is built from on that host, at a path that stays as it is while the script
runs. `regenerate.sh` takes the checkout by the path it was started from, with a logical
`cd`: it holds the record and the outputs it writes to the checkout that path names for the
whole run, and a checkout renamed or replaced under that path while it runs is outside what
it holds, where `install.sh` enters its crate by a physical `cd` (row S4 of its table). The
build takes such a record as it takes a
shipped one. The cases of `spdk-sys` pass with a record under a name of its own beside the
seven: `select_tests.rs` holds the seven shipped records by their names and prefixes
(`SHIPPED`), and `no_two_records_name_one_install` holds every record of a set to being
the one its own target line selects, over the checkout's records and over a scratch set of
the seven with an eighth beside them, which the cases on the shipped names and on their
prefixes read as well. A record regenerated under a name that a shipped record
holds is held as that shipped record is:
`an_install_and_a_record_give_their_prefixes_from_include_roots_under_them` fails in that
checkout where the record's include root stands under another prefix than `SHIPPED` states.
Such a regeneration changes the record of the checkout it was started in, under the stable
path named above; every other checkout keeps the
shipped one and builds against the installs it serves.
