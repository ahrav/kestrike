# Building the baseline's executor of the kind `io2`

The baseline of the device kind `io2` is measured with an executor built from the start commit
`430275f9df4520fac3c0244232bde336efae994f` with the kind's module laid over it. This file states what is
laid over that commit, the one build that makes the executor, its probe and the copy a measured run starts.
The recipe of the kind `ebs`, `start-commit-recipe.md` of this directory, is another kind's and builds from
another start commit; nothing of it runs here.

## What is laid over the start commit

`head` is the commit that holds this file. Three things reach the start tree, and nothing else of it changes:

1. the directory `crates/kestrike/src/storage/device/spdk/hardware_tests/io2/`, each file as `head` holds it;
2. the line `mod io2;` in `crates/kestrike/src/storage/device/spdk/hardware_tests.rs`, directly behind the
   line `mod gated;`;
3. one copy inside the start tree: `io2/cell_form.start.rs` over `io2/cell_form.rs`.

The start tree keeps its own cell (`hardware_tests/cell/`), its own tools, its manifests and its tracked
`Cargo.lock`. The module calls the cell through its `pub(crate)` items alone, and every file of the module but
one is the same bytes in the baseline's executor and in a candidate's. The one file is `io2/cell_form.rs`,
which holds each call of a cell item whose form differs between the two cells: `head` compiles it in the
form its own cell takes, and the start tree takes `io2/cell_form.start.rs` in its place, which holds the same
functions with the same signatures in the form the start commit's cell takes. One of those functions calls
the pool and no item of the cell, and the module's case files alone call it: `membership`, the pool's one
try of the capture mutex for a membership change. `head`'s form calls `capture_membership_guard`, which
settles a poisoned mutex and returns the guard; the start form calls the start commit's
`capture_membership_lock`, the same try, which settles a poisoned mutex itself and returns the guard alone,
where `head`'s method of that name returns an `Unsettled`, which yields the guard through `settle` alone.
Another, `failed_gets`, lists
the outcomes of a get that the module counts with a span's failed gets: `head`'s form answers the cell's
`Error` and `Mismatched`, the outcome of a get whose read handed off other bytes, and the start form answers
`Error` alone, since the start commit's cell ends that read as an error. A third, `held_to_version`, is called
by the capture tenure's timed loop: `head`'s form sets the member of the cell's `Local` under which a hit at
another version than its get asks for ends `Mismatched`, and the start form leaves the `Local` as it stands,
since the start commit's cell holds a read's `Done` to the version of its first chunk. So the baseline's executor counts
such a get with its span's hits, where a candidate's counts it with the span's failed gets. No `mod` line names
`cell_form.start.rs`, so in the start tree it stays as text beside its copy. No `cfg`, feature, environment
variable or compiler flag selects a form, so both executors are built with one set of flags.

## The install tick and the codegen unit

The warm load installs at most `INSTALL_RUN` entries a lane in one tick. A test build reads
`KESTRIKE_MEASURE_INSTALL_RUN` at compile time: unset, the tick is 16; `shipped`, it is `1 << 20`, the value a
build outside tests compiles. The tool starts its one Cargo command,
`cargo test --locked --release -p kestrike --lib --no-run -v` in the start tree, with the variable at
`shipped`, and refuses a caller whose environment holds the variable. The measure executable keeps
the test build's publication run and group bits, and it is a release test build of the fixture owner, so a
measure on it is no timing of a shipped build.

The start commit's manifest holds `codegen-units = 1` under `[profile.release]`, so the release test build
compiles the crate as one codegen unit with no override. The tool builds with `-v` and refuses unless that
output holds exactly one compiler line of the library's test target (`--crate-name kestrike` with `--test`)
and that line sets the codegen units once, as the pair `-C codegen-units=1`. The tool reads the line's
arguments, which start behind its first ` --crate-name kestrike `, so the program's path ahead of that text
is not read for the option. A setting counts where it opens an argument, behind a space: `-C`, `--C` or
`--codegen` with `codegen-units=` or `codegen_units=` behind one space or one equals sign, or the short
form with that text joined to it, and the short form may close a group of short options, as `-vC` does. A
second setting therefore ends the run in each spelling the compiler takes, also where it repeats the
value 1: `-C codegen-units=N`, `-Ccodegen-units=N`, `--C=codegen-units=N`, `--codegen codegen-units=N` and
`--codegen=codegen-units=N`, each also with `codegen_units`. The same text inside a path, behind another
character than a space, is no setting, so a `tree` or a dependency's path that holds it ends no build; a
path that holds one of these forms directly behind a space counts as a setting and ends the run. The
check reads the arguments Cargo displays on that line and nothing else: it sees no argument the line does
not show, and none that a compiler wrapper passes on to the compiler. The tool also refuses
unless the output names one executable, the path Cargo prints between backticks behind the word
`Executable`, and that path is a regular file with an execute bit.

The probe is the ignored case `storage::device::spdk::hardware_tests::cell::measure::built_at_the_shipped_tick`
of the start tree's own cell: it passes only on an executable built at the shipped tick, and it opens no
device. The tool starts it by its exact name on its staged copy of the executable it built, the file it
then publishes under the copy's name, and refuses unless the probe exits 0 with one case passed.

## Commands

One tool of the tools crate builds the executor, `baseline-executor`, whose source stands in
`crates/kestrike-tools/src/tools/baseline_executor/`. Start it through the launcher of a clean checkout of
`head`:

`bash scripts/tool.sh baseline-executor io2 <tree> <into>`

The first word names the kind, and `io2` is the one kind the tool holds. `tree` is where the tool makes the
start tree, as a worktree of the checkout that holds the launcher, and names no entry. It stands below
no directory that holds a Cargo configuration file, `.cargo/config.toml` or `.cargo/config`: the
checkout holds one, so a `tree` inside the checkout, under its `target` directory among them, is refused.
An operator whose clone stands below a directory that holds such a file, and who names a `tree` below
that directory, reads `baseline-executor: <file> is a Cargo configuration file outside the start tree`
behind exit 1, with nothing written. He leaves the file and the clone where they are and names a `tree`
below another directory, above which no such file stands: Cargo starts the executor's build in the start
tree and reads the configuration files of that tree, of the directories above it and of its home, so a
file that stands above the clone alone reaches the launcher's build of the tools' binary and not the
executor's.
`into` is the
directory that receives the copy, one directory for each build. Both are absolute paths, and `into` holds
no character but the letters `A` to `Z` and `a` to `z`, the digits, `/`, `.`, `_` and `-`, so the copy's
path stands in the printed line as it is, with no quoting. The launcher builds the tools' binary under the
checkout's `target` directory, which the ignore rules cover, so the tool's check of a clean checkout passes
behind that build. The tool takes the checkout from the launcher and names each directory to Git itself,
so the caller's working directory decides nothing.

The kind's constants stand once, in `kind.rs` of the tool's directory: the start commit, the module's
directory `crates/kestrike/src/storage/device/spdk/hardware_tests/io2`, the two names of the cell's form,
`cell_form.rs` and `cell_form.start.rs`, the file of test modules
`crates/kestrike/src/storage/device/spdk/hardware_tests.rs` with the line `mod gated;` and the line
`mod io2;` that the overlay adds behind it, the package `kestrike`, the probe's name, the name of the
measure case `storage::device::spdk::hardware_tests::io2::measure::measure`, the opening of the copy's
name, `measure-io2-`, and the opening of a staged file's name, `.measure-io2.`. A case of the tool holds
those constants to the tree's files and to this file. No shell program builds an executor of this kind,
in this file or beside it.

## What the tool holds and what it leaves

- A pass prints one line on the tool's standard output and exits 0: the copy's path, which holds `into`
  and the copy's name with the start commit and `head`, the word `sha256` and the copy's SHA-256, the
  codegen unit count the tool read from the compiler's line, as `codegen-units=1`, and the compiler's
  version, the one line that `rustc --version` prints in the start tree. The tool prints the path as it
  is: it refuses an `into` that holds a character outside `A-Z a-z 0-9 / . _ -` ahead of any write, so the
  line stays one line and holds no white space inside the path, and two builds of the same two commits
  made into two directories print two lines that differ, also where their bytes and digests are equal.
  The executor's bytes hold the absolute path of its start tree, so a comparison of two builds by their
  digests takes one `tree` path for both.
  The digest is the staged file's, and the copy is that file under its published name. Whoever starts a
  measured run records beside the run the line of the copy that run launches; a run counts where its
  `RECORD`'s `executable_sha256` equals the printed digest and its `warm.install_run` reads 1048576.
- The copy is the executable a measured run of the baseline starts, by the ignored case
  `storage::device::spdk::hardware_tests::io2::measure::measure`. The cases `characterize` and `judged` of
  the module are in the same executable. A characterization at whose end the stop of `fio-run` is unproven,
  which is where the runner read its exit as other than 0 or ended in an error other than its refusal of a
  late start, an error ahead of its spawn of `fio-run` included,
  keeps its lock until the entry `cell-unstopped` stands in the state directory, and leaves the entry. Under
  it every command that is given that state directory and binds the volume is refused in that boot; a
  command given another state directory, another host the volume is attached to, and the cell's `fill` and
  `check` read no mark, so the operator keeps them off the volume by hand, from ahead of the run until
  the later of the command's return and the writers' end: `fio-run` and every fio process it started have
  exited and no process holds the node. A reboot of the
  host lifts the entry. The entry holds a boot's id and no word of its writer: one that a measure run's
  tenure left behind a driver's stop that was not proven is lifted by a reboot alone. The operator removes
  it only where a characterization's `RECORD` offers its removal under `unstopped`, which it does where
  that run read the entry as the file it lodged, once the command has returned and `fio-run` and every
  fio process it started have exited and no process holds the node, and where no other command of the
  cell has run in that state directory since that `RECORD`; where one has, a reboot alone lifts the entry.
  The operator removes the entry only where the state path has named the same directory since that
  `RECORD`; where a mount, a link or a name on that path changed in between, a reboot alone lifts the
  entry.
- The tool copies the executable once, to a fresh name in `into` that opens with `.measure-io2.`, and sets
  that staged file's mode to 0755 itself, whatever the caller's mask. It makes the staged file through a
  descriptor opened for reading and `cp` writes its bytes, so the tool holds no descriptor of the file
  that is open for writing when it starts the file. It lists the cases, runs the probe and takes the
  digest on the staged file, and publishes it as a hard link under the copy's name. The link replaces
  nothing: where the name stands by then, or `into` takes no hard link, the link fails and the tool
  refuses. Behind a link that was made the tool reads the copy's name once and refuses where the name is a
  link or is not the staged file. That read sees the name at one moment: another writer of `into` can
  change the name behind it, and the tool holds `into` against no other writer.
- Each build takes an `into` of its own. The copy's name holds the two commits and nothing else of a build,
  so a second build of the same two commits is made into another directory: the rule file's noise runs take
  two builds of the start commit's source made in two directories, and each directory keeps its copy.
- Git reads each commit, tree and blob as the object its id names. The tool starts every Git with
  `GIT_NO_REPLACE_OBJECTS=1`, so a ref under `refs/replace/` changes no read, in the checkout and in the
  start tree alike, and it names the directory of each read to Git by `-C`. Ahead of its first read of the
  repository the tool refuses each variable that `git rev-parse --local-env-vars` lists and the caller's
  environment holds. Every Git of the tool also starts with `GIT_CONFIG_NOSYSTEM=1`,
  `GIT_CONFIG_GLOBAL=/dev/null`, `GIT_ATTR_NOSYSTEM=1` and three configuration values of the environment,
  `core.attributesFile=/dev/null`, `core.hooksPath=/dev/null` and `core.excludesFile=/dev/null`, as
  `GIT_CONFIG_COUNT=3` with `GIT_CONFIG_KEY_0`, `GIT_CONFIG_VALUE_0`, `GIT_CONFIG_KEY_1`,
  `GIT_CONFIG_VALUE_1`, `GIT_CONFIG_KEY_2` and `GIT_CONFIG_VALUE_2`, and with
  `GIT_OPTIONAL_LOCKS=0`. So
  it reads no configuration and no attributes file of the system's or under the caller's home: an
  attributes file under the
  caller's home would otherwise convert tracked files of the start tree at its checkout, and the tool's
  checks would read the tree through the same conversion. Those files hold Git's `safe.directory`
  exceptions as well, which the tool's Git therefore does not read: the tool runs as the user that owns
  the checkout, since Git refuses a checkout that it reads as another user's, and the tool then refuses
  the launcher's top level as no checkout's root. Git reads `GIT_CONFIG_GLOBAL` from its release
  2.32 on and a configuration value of the environment from 2.31 on. So behind its refusals of the
  caller's variables and ahead of its first read of the repository the tool reads the release of the Git
  it starts, by `git version` in the children's environment, and refuses one older than 2.32 and one
  whose version it cannot read. The settings bind every Git the tool starts behind that check. Two
  probes run ahead of it with the caller's home, the listing of Git's local variables and
  `git version`: under a Git older than 2.32 those two read the caller's Git configuration, and the
  tool then refuses and builds nothing. The tool makes the start tree with
  `-c core.hooksPath=/dev/null` as well, and the second configuration value turns the hooks of a hooks'
  directory off for every Git the tool starts: a `diff` or a
  `status` that refreshes an index entry writes the index, and Git would then run the checkout's
  `post-index-change` hook in the start tree, behind the entries that read has collected and ahead of
  the build. With `GIT_OPTIONAL_LOCKS=0` a status read writes no index, in the checkout and in the start
  tree alike; a `diff` can still write the start tree's index, and runs no such hook when it does. A
  command that the checkout's configuration names under another key is no hook of that
  directory and is the operator's. The tool reads the start tree's status with
  its ignored entries, so a file that an exclude rule covers refuses the tree as an untracked file does.
  The checkout's own configuration, attributes and exclude rules are read as they stand, a file that its
  configuration includes among them, but for the three keys the environment sets, `core.attributesFile`,
  `core.hooksPath` and `core.excludesFile`, whose values stand above the checkout's own. Two things
  there are the operator's: a checkout filter that they name converts tracked files of the start tree,
  which the checks read through the same filter, and an exclude rule that covers a file of the overlay
  makes the status check refuse.
- Each child of the tool, Git, Cargo with the compiler it starts, `cp`, `rustc --version` and the staged
  executable, starts with these variables and no other: `PATH` and `HOME` as the caller holds them,
  `CARGO_HOME`, `RUSTUP_HOME` and `SPDK_PKG_CONFIG_PATH` where the caller holds them, `TMPDIR`
  as the caller holds it, or `/tmp` where the caller holds none or an empty one, `LANG=C.UTF-8`,
  `GIT_NO_REPLACE_OBJECTS=1`, `GIT_OPTIONAL_LOCKS=0` and the ten variables of the bullet above that
  keep a Git from the files outside the checkout and from the hooks of a hooks' directory. The build's
  Cargo also starts with `KESTRIKE_MEASURE_INSTALL_RUN=shipped`.
  The three that a caller may hold are places of a host: the homes that Cargo and rustup use in the
  place of `.cargo` and `.rustup` under `HOME`, and the directory of the native install's metadata that
  the build script of `spdk-sys` reads in the place of `/usr/local/lib/pkgconfig`. A host whose
  toolchain or native install stands elsewhere than those defaults names the place by its variable, and
  a caller that holds none of the three starts the same children as before.
  The start tree's build script takes an install where the digest of its headers is the one that the start
  tree's own record states, and the present tree's script takes such an install at another prefix as well.
  So an install that the present tree builds on can end this build with `the installed headers (digest
  <digest>) differ from the ones <record> records`: the caller then names the start commit's own install by
  `SPDK_PKG_CONFIG_PATH`. The tool `start-form-overlays` shows nothing of this, since it states the digest
  of the install it finds in the start tree's record.
  So no variable of the caller's environment reaches a build but those six, and the command line needs
  no `env -i`: the launcher starts the tool in the caller's environment and sets no variable of its own
  for it, and the environment the tool gives its children is what holds every other variable out. The
  launcher builds the tools' binary with its pinned toolchain in an environment of its own, as
  `docs/agents/tools.md` states, and nothing of that build's environment reaches the tool. The tool's
  Cargo and compiler are the first `cargo` and `rustc` on the caller's `PATH`.
- The tool keeps each refusal of a variable all the same, so a caller that set one learns that it does not
  count: `KESTRIKE_MEASURE_INSTALL_RUN`, `RUSTFLAGS`, `CARGO_ENCODED_RUSTFLAGS`, `CARGO_BUILD_RUSTFLAGS`,
  `CARGO_INCREMENTAL`, `CARGO_BUILD_INCREMENTAL`, `CARGO_BUILD_TARGET`, `CARGO_TARGET_DIR`,
  `CARGO_BUILD_TARGET_DIR`, `CARGO_BUILD_BUILD_DIR`, `RUSTC`, `RUSTC_WRAPPER`, `RUSTC_WORKSPACE_WRAPPER`,
  `CARGO_BUILD_RUSTC`, `CARGO_BUILD_RUSTC_WRAPPER`, `CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER`,
  `RUSTUP_TOOLCHAIN`, each variable whose name opens with `CARGO_PROFILE_`, each whose name opens with
  `CARGO_TARGET_` and ends with `_RUSTFLAGS`, `_LINKER` or `_RUNNER`, and each variable Git lists as local.
  The launcher sets none of them for the tool, so a start through the launcher from a shell that exports
  none passes these refusals. The tool names its build variables one by one, and no finite list holds
  every variable that can change a build: the environment the tool gives its children is what keeps the
  others out.
- The tool builds no tools' binary for a run. Every run of the kind, a characterization, a baseline run
  and a candidate's, starts the `kestrike-tools` binary built in the checkout of `head`, the binary this
  tool is a part of. `workload-io2.json` names under `inputs` the thirteen tool files that a run's lines
  pass through and the source files of this tool. The start tree keeps its own tool sources, and no run
  starts a binary built from them. Whoever compares runs holds each run's `RECORD` `tools_sha256` equal
  across them, and the characterization run's `workload_sha256` to the digest of the workload file the
  first seal holds.
- The tool refuses, with exit 1 and one line on its standard error that opens `baseline-executor: ` and
  names the step, where `tree` or `into` is empty or relative, where `tree` stands or its lookup fails
  otherwise than as absent, or `into` is no
  directory, where `into` holds a character outside the set above, where the environment holds one of the
  build variables the tool names or one of the variables Git lists, or Git's list of its local variables
  cannot be read, where the Git it would start is older than 2.32 (`git MAJOR.MINOR is older than 2.32,
  the first release that reads every setting the tool keeps its Git children apart by`) or prints no
  version the tool can read (`git's version cannot be read`), where the launcher's top level is no checkout's root, where `HEAD` names no commit,
  where the copy's name stands in `into`, a link included, or its lookup fails otherwise than as absent,
  where the checkout is not clean or Git warns beside its status of it, where an entry stands at a name
  of a Cargo configuration file outside the start tree (`<file> is a Cargo configuration file outside
  the start tree`): `.cargo/config.toml` or `.cargo/config` in a directory above `tree`, read from the
  nearest directory above `tree` that stands with its links resolved, or `config.toml` or `config` in
  Cargo's home, which is the caller's nonempty `CARGO_HOME` or else `.cargo` under the caller's nonempty
  `HOME`, where the caller holds neither of those two (`the environment holds neither CARGO_HOME nor
  HOME, so Cargo's home is unknown`), where Git
  makes no start tree, where the start tree's root is a link or no directory, where the start tree holds
  an entry at the module's path, a link among the directories above that path or above the file of test modules, a directory there that
  cannot be read, or a file of test modules that is no regular file or has a second name, each read with
  no link followed and ahead of the overlay's first write, where a file of `head`'s module is no regular file, where `head` holds no file at a path the overlay lays, where the start tree stands at
  another commit or holds another change than the overlay, where Git warns beside its status of the start
  tree, as of a directory it could not open, where a file of the module is no regular file
  in the start tree, a link at its path among them, or is not `head`'s
  blob, where the build fails or does not show one compiler line that sets one codegen unit once, where
  the build names no one executable, where `rustc --version` prints no one line in the start tree, where
  no file can be staged in `into`, where the staged file's list of its cases fails or holds no measure case
  of the kind, where the probe fails or its output shows no one case passed, where the copy holds other
  bytes than the executable, where the copy's name stands when the tool publishes or `into` takes no hard
  link, and where the link was made and the copy's name is then a link or is not the staged file. A
  command line of another form, another kind's name among them, prints the tool's usage line and exits 2.
  Where the copy's name stands when the tool publishes, nothing there is written: the entry keeps its
  bytes and its mode, and so does a link's target. A run that is refused leaves no staged file in `into`;
  one that is refused behind the link leaves the entry under the copy's name as it stands and prints no
  line for it; one that a signal ends can leave a staged file, which no run reads. A refused run leaves
  the start tree where it stands, and the next run takes a new `tree`; `git worktree remove --force`
  removes one.
- The build's and the probe's output stand in the start tree's `target` directory, `measure-build.log` and
  `measure-probe.log`, which the start commit's ignore rules cover with the build's own output. A build
  that fails writes the last 40 lines of its log on the tool's standard error ahead of the refusal, and a
  probe that fails its output. When the build starts, the tool writes one line on its standard error,
  `baseline-executor: the build's lines go to <tree>/target/measure-build.log; it writes nothing here
  for tens of minutes`, and then no byte on either standard stream until its pass line or its refusal.
  The log stands still for most of the build: Cargo writes its lines for the packages the library needs
  early, and the compiler's one process of the library's test target then runs to the build's end with
  no line added.
- The tool starts Cargo under the tools binary's own supervisor, its image as
  `lane-supervise --drain 6h cargo test ...`, which runs Cargo at the head of a process group of its
  own and receives SIGTERM from the kernel when the tool's process ends. A signal that ends the tool,
  SIGINT, SIGHUP, SIGTERM or SIGKILL, sent to its process alone or to its process group, therefore ends
  the build too: the supervisor sends the build's group SIGTERM, waits up to 30 seconds and sends
  SIGKILL. The tool prints no line for such an end and publishes nothing. The supervisor stops a build
  that passes 6 hours the same way, and the tool then refuses with `the measure build failed` behind
  the log's last lines, the supervisor's `deadline:` line among them. A signal that ends the supervisor
  alone leaves Cargo running.
- What the tool does not hold: it reads the start tree once, ahead of the build, so a change made in it
  while the build runs is not seen; it authenticates neither Cargo nor the compiler, which it takes from
  the caller's `PATH`; it reads the names of a Cargo configuration file outside the tree once, ahead of
  the start tree's making, so a file made there behind that read reaches the build, and it reads no
  key of the start tree's own `.cargo/config.toml`; it holds `into` against no other writer; it
  bounds the build by the supervisor's 6 hours and no other child by a time limit; and it does not sync the copy. The caller runs it in a checkout made
  for that run that no other process writes, with an `into` that no other process writes, and with a
  `tree` under a directory that only the caller writes: from before the tool starts until it returns no
  other process changes that path or a directory above it, or writes into the tree, since the tool makes
  the tree, writes the overlay and checks it by each path's name. A candidate's
  executor is built in its own tree with the same Cargo command at the same tick and the same probe, with
  no overlay.
- The module's cases run over the start tree with the lane's values, in that tree and with the tick's
  variable unset:
  `CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only cargo test --locked -p kestrike --lib -- storage::device::spdk::hardware_tests::io2::`.
