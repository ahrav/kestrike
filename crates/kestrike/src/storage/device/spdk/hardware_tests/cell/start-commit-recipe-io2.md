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
functions with the same signatures in the form the start commit's cell takes. No `mod` line names
`cell_form.start.rs`, so in the start tree it stays as text beside its copy. No `cfg`, feature, environment
variable or compiler flag selects a form, so both executors are built with one set of flags.

## The install tick and the codegen unit

The warm load installs at most `INSTALL_RUN` entries a lane in one tick. A test build reads
`KESTRIKE_MEASURE_INSTALL_RUN` at compile time: unset, the tick is 16; `shipped`, it is `1 << 20`, the value a
build outside tests compiles. The measure build sets the variable to `shipped` as the prefix of its one
Cargo command, and the block ends where the variable stands in its environment. The measure executable keeps
the test build's publication run and group bits, and it is a release test build of the fixture owner, so a
measure on it is no timing of a shipped build.

The start commit's manifest holds `codegen-units = 1` under `[profile.release]`, so the release test build
compiles the crate as one codegen unit with no override. The block builds with `-v` and ends unless that
output holds exactly one compiler line of the library's test target (`--crate-name kestrike` with `--test`)
and that line sets the codegen units once, as the pair `-C codegen-units=1`. The block reads the line's
arguments, which start behind its first ` --crate-name kestrike `, so the program's path ahead of that text
is not read for the option. A setting counts where it opens an argument, behind a space: `-C`, `--C` or
`--codegen` with `codegen-units=` or `codegen_units=` behind one space or one equals sign, or the short
form with that text joined to it, and the short form may close a group of short options, as `-vC` does. A
second setting therefore ends the block in each spelling the compiler takes, also where it repeats the
value 1: `-C codegen-units=N`, `-Ccodegen-units=N`, `--C=codegen-units=N`, `--codegen codegen-units=N` and
`--codegen=codegen-units=N`, each also with `codegen_units`. The same text inside a path, behind another
character than a space, is no setting, so a `tree` or a dependency's path that holds it ends no build; a
path that holds one of these forms directly behind a space counts as a setting and ends the block. The
check reads the arguments Cargo displays on that line and nothing else: it sees no argument the line does
not show, and none that a compiler wrapper passes on to the compiler. The block also ends
unless the output names one executable, the path Cargo prints between backticks behind the word
`Executable`.

The probe is the ignored case `storage::device::spdk::hardware_tests::cell::measure::built_at_the_shipped_tick`
of the start tree's own cell: it passes only on an executable built at the shipped tick, and it opens no
device. The block starts it by its exact name on its staged copy of the executable it built, the file it
then publishes under the copy's name, and ends unless the probe exits 0 with one case passed.

## Commands

Run the block in bash from the root of a clean checkout of `head`, as a file that stands outside that
checkout, in a fresh shell that reads no startup file and takes none of the caller's variables but the ones
the command line names:

`env -i PATH="$PATH" HOME="$HOME" LANG=C.UTF-8 TMPDIR="${TMPDIR:-/tmp}" tree=<a path that names no entry> into=<a directory> bash --noprofile --norc <block-file>`

A block file saved inside the checkout, where no ignore rule covers it, is untracked there, and the block
then ends on its own check of a clean checkout. `tree` is where the block makes the start tree, as a
worktree of the checkout, and `into` is the directory that receives the copy, one directory for each build;
both are absolute paths.

```bash
(
set -e -o pipefail
start=430275f9df4520fac3c0244232bde336efae994f
module=crates/kestrike/src/storage/device/spdk/hardware_tests/io2
tests=crates/kestrike/src/storage/device/spdk/hardware_tests.rs
probe=storage::device::spdk::hardware_tests::cell::measure::built_at_the_shipped_tick
refused() { echo "start-commit-recipe-io2: $1" >&2; exit 1; }
test -n "${tree:-}" && test -n "${into:-}" || refused "tree and into are not both set"
test "${tree#/}" != "$tree" && test "${into#/}" != "$into" || refused "tree and into are not both absolute paths"
test ! -e "$tree" && test ! -L "$tree" || refused "$tree stands"
test -d "$into" || refused "$into is no directory"
build_log=$tree/target/measure-build.log
probe_log=$tree/target/measure-probe.log
exported=$(compgen -e) || refused "the environment's names cannot be listed"
for name in $exported; do
  case "$name" in
    KESTRIKE_MEASURE_INSTALL_RUN|RUSTFLAGS|CARGO_ENCODED_RUSTFLAGS|CARGO_BUILD_RUSTFLAGS|CARGO_INCREMENTAL| \
    CARGO_BUILD_INCREMENTAL|CARGO_BUILD_TARGET|CARGO_TARGET_DIR|CARGO_BUILD_TARGET_DIR|CARGO_BUILD_BUILD_DIR| \
    RUSTC|RUSTC_WRAPPER|RUSTC_WORKSPACE_WRAPPER|CARGO_BUILD_RUSTC|CARGO_BUILD_RUSTC_WRAPPER| \
    CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER|RUSTUP_TOOLCHAIN|CARGO_PROFILE_*|CARGO_TARGET_*_RUSTFLAGS| \
    CARGO_TARGET_*_LINKER|CARGO_TARGET_*_RUNNER)
      refused "the environment holds $name" ;;
  esac
done
# Git lists GIT_NO_REPLACE_OBJECTS among its local variables, so the refusal runs ahead of the export.
# Behind the export every git read of the block takes each object as its id names it.
local_names=$(git rev-parse --local-env-vars) && test -n "$local_names" ||
  refused "git's local variables cannot be listed"
for name in $local_names; do
  test -z "${!name+set}" || refused "the environment holds $name"
done
export GIT_NO_REPLACE_OBJECTS=1
test "$(git rev-parse --show-toplevel)" = "$(pwd -P)" || refused "the working directory is no checkout's root"
head=$(git rev-parse --verify 'HEAD^{commit}')
copy=$into/measure-io2-$start-$head
test ! -e "$copy" && test ! -L "$copy" || refused "$copy stands"
test -z "$(git status --porcelain --untracked-files=all)" || refused "the checkout of $head is not clean"
git worktree add --detach "$tree" "$start" >&2
git archive "$head" -- "$module" | tar -x -C "$tree"
cp -- "$tree/$module/cell_form.start.rs" "$tree/$module/cell_form.rs"
sed -i 's/^mod gated;$/mod gated;\nmod io2;/' "$tree/$tests"
# The start tree holds the start commit with the overlay and nothing else: one line added to the tests' file,
# and each file of the module as head holds it, the cell's form as head's start form.
test "$(git -C "$tree" rev-parse HEAD)" = "$start" || refused "the start tree is at another commit"
test "$(git -C "$tree" diff --numstat)" = $'1\t0\t'"$tests" || refused "the tests' file gained another change than the one line"
changed=$(git -C "$tree" diff)
grep -qx '+mod io2;' <<<"$changed" || refused "the added line is not the module's"
listed=$(git ls-tree -r --name-only "$head" -- "$module" | LC_ALL=C sort)
found=$(git -C "$tree" status --porcelain --untracked-files=all | LC_ALL=C sort)
expected=$( { echo " M $tests"; echo "$listed" | sed 's/^/?? /'; } | LC_ALL=C sort)
test "$found" = "$expected" || refused "the start tree's status is not the overlay's"
for path in $listed; do
  from=$path
  test "$path" != "$module/cell_form.rs" || from=$module/cell_form.start.rs
  test "$(git hash-object --no-filters "$tree/$path")" = "$(git rev-parse "$head:$from")" ||
    refused "$path is not head's blob of $from"
done
cd "$tree"
mkdir -p "$tree/target"
KESTRIKE_MEASURE_INSTALL_RUN=shipped cargo test --locked --release -p kestrike --lib --no-run -v 2> "$build_log" ||
  { tail -n 40 "$build_log" >&2; refused "the measure build failed"; }
line=$(grep -- ' --crate-name kestrike .* --test ' "$build_log" || true)
lines=$(grep -c . <<<"$line" || true)
args=" ${line#* --crate-name kestrike }"
units=$(grep -oE -- ' ((-[A-Za-z]*C|--C|--codegen)[ =]|-[A-Za-z]*C)codegen[-_]units=[^ `]*' <<<"$args" || true)
test "$lines" = 1 && test "$units" = " -C codegen-units=1" ||
  refused "the library's test target was not compiled once at one codegen unit: $lines line(s),${units//$'\n'/,}"
measured=$(sed -n 's/^ *Executable `\(.*\)`$/\1/p' "$build_log")
test -n "$measured" && test "$(printf '%s\n' "$measured" | wc -l)" = 1 && test -x "$measured" ||
  refused "the build named no one executable"
# One staged file is listed, probed, hashed and published; its link to the copy's name replaces nothing.
staged=$(mktemp -- "$into/.measure-io2.XXXXXXXX") || refused "no file can be staged in $into"
trap 'rm -f -- "$staged"' EXIT
cp -- "$measured" "$staged"
chmod 0755 -- "$staged"
cases=$("$staged" --list --ignored) || refused "the executable lists no cases"
grep -qx "storage::device::spdk::hardware_tests::io2::measure::measure: test" <<<"$cases" ||
  refused "the executable holds no measure case of the kind"
"$staged" --ignored --exact "$probe" > "$probe_log" 2>&1 || { cat "$probe_log" >&2; refused "the probe failed"; }
grep -q '^test result: ok. 1 passed; 0 failed' "$probe_log" || refused "the probe ran no one case"
digest=$(sha256sum < "$staged" | cut -d' ' -f1)
test "$digest" = "$(sha256sum < "$measured" | cut -d' ' -f1)" ||
  refused "the copy holds other bytes than the executable"
ln -T -- "$staged" "$copy" || refused "$copy cannot be published: the name stands, or $into takes no hard link"
test ! -L "$copy" && test "$copy" -ef "$staged" || refused "$copy is not the staged file"
rm -f -- "$staged"
trap - EXIT
printf '%q sha256 %s codegen-units=1 %s\n' "$copy" "$digest" "$(rustc --version)"
)
```

## What the block holds and what it leaves

- A pass prints one line: the copy's path, which holds `into` and the copy's name with the start commit and
  `head`, its SHA-256, the codegen unit count the block read from the compiler's line, and the compiler's
  version. The block prints the path as bash's `printf '%q'` quotes it, so the line stays one line where
  `into` holds white space, and two builds of the same two commits made into two directories print two
  lines that differ, also where their bytes and digests are equal. The digest is the staged file's, and the
  copy is that file under its published name. Whoever starts a measured run records beside the run the line
  of the copy that run launches; a run counts where its `RECORD`'s `executable_sha256` equals the printed
  digest and its `warm.install_run` reads 1048576.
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
- The block copies the executable once, to a fresh name in `into` that opens with `.measure-io2.`, and sets
  that staged file's mode to 0755 itself, whatever the caller's mask. It lists the cases, runs the probe
  and takes the digest on the staged file, and publishes it as a hard link under the copy's name. The link
  replaces nothing: where the name stands by then, or `into` takes no hard link, the link fails and the
  block ends. Behind a link that was made the block reads the copy's name once and ends where the name is a
  link or is not the staged file. That read sees the name at one moment: another writer of `into` can
  change the name behind it, and the block holds `into` against no other writer.
- Each build takes an `into` of its own. The copy's name holds the two commits and nothing else of a build,
  so a second build of the same two commits is made into another directory: the rule file's noise runs take
  two builds of the start commit's source made in two directories, and each directory keeps its copy.
- Git reads each commit, tree and blob of the block as the object its id names. Ahead of its first read of
  the repository the block refuses each variable that `git rev-parse --local-env-vars` lists and then
  exports `GIT_NO_REPLACE_OBJECTS=1`, so a ref under `refs/replace/` changes no read, in the checkout and
  through `git -C` in the start tree alike.
- The block builds no tools. Every run of the kind, a characterization, a baseline run and a candidate's,
  starts the `kestrike-tools` binary built in the checkout of `head`, from the thirteen tool files that
  `workload-io2.json` names under `inputs`. The start tree keeps its own tool sources, and no run starts a
  binary built from them. Whoever compares runs holds each run's `RECORD` `tools_sha256` equal across them,
  and the characterization run's `workload_sha256` to the digest of the workload file the first seal holds.
- The block ends, with a message that names the step, where `tree` or `into` is unset or relative, where
  `tree` stands or `into` is no directory, where the environment's names or git's list of its local
  variables cannot be read, where the environment holds one of the build variables the block names or one
  of the variables git lists, where the working directory is no checkout's root, where the copy's name
  stands in `into`, a link included, where the checkout is not clean, where the start tree stands at
  another commit or holds another change than the overlay, where a file of the module is not `head`'s blob,
  where the build fails or does not show one compiler line that sets one codegen unit once, where the build
  names no one executable, where no file can be staged in `into`, where the staged file's list of its cases
  fails or holds no measure case of the kind, where the probe fails or its output shows no one case passed,
  where the copy holds other bytes than the executable, where the copy's name stands when the block
  publishes or `into` takes no hard link, and where the link was made and the copy's name is then a link or
  is not the staged file. Where the copy's name stands when the block publishes, nothing there is written:
  the entry keeps its bytes and its mode, and so does a link's target. The block names its build variables
  one by one, and no finite list holds every variable that can change a build: the command line's `env -i`
  is what keeps the others out. A block that ends leaves no staged file in `into`; one that ends behind the
  link leaves the entry under the copy's name as it stands and prints no line for it. It leaves the start
  tree where it stands, and the next run takes a new `tree`; `git worktree remove --force` removes one.
- The build's and the probe's output stand in the start tree's `target` directory, `measure-build.log` and
  `measure-probe.log`, which the start commit's ignore rules cover with the build's own output.
- What the block does not hold: it reads the start tree once, ahead of the build, so a change made in it
  while the build runs is not seen; it authenticates neither Cargo nor the compiler; it reads no Cargo
  configuration file outside the tree, in a directory above it or in Cargo's home, which is the operator's
  to keep empty; it holds `into` against no other writer; and it does not sync the copy. The caller runs it
  in a checkout made for that run that no other process writes, with an `into` that no other process
  writes. A candidate's executor is built in its own tree with the same build command and the same probe,
  with no overlay.
- The module's cases run over the start tree with the lane's values, in that tree and with the tick's
  variable unset:
  `CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only cargo test --locked -p kestrike --lib -- storage::device::spdk::hardware_tests::io2::`.
  They pass there as they pass at `head`: each tree compiles the module against its own cell.
