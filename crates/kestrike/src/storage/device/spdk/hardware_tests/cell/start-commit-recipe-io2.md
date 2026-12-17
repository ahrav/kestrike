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
and that line names `-C codegen-units=1` once, and unless it names one executable, the path Cargo prints
between backticks behind the word `Executable`.

The probe is the ignored case `storage::device::spdk::hardware_tests::cell::measure::built_at_the_shipped_tick`
of the start tree's own cell: it passes only on an executable built at the shipped tick, and it opens no
device. The block starts it by its exact name on the executable it built and ends unless the probe exits 0
with one case passed.

## Commands

Run the block in bash from the root of a clean checkout of `head`, as a file, in a fresh shell that reads no
startup file and takes none of the caller's variables but the ones the command line names:

`env -i PATH="$PATH" HOME="$HOME" LANG=C.UTF-8 TMPDIR="${TMPDIR:-/tmp}" tree=<a path that names no entry> into=<a directory> bash --noprofile --norc <block-file>`

`tree` is where the block makes the start tree, as a worktree of the checkout, and `into` is the directory
that receives the copy; both are absolute paths.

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
for name in $(compgen -e); do
  case "$name" in
    KESTRIKE_MEASURE_INSTALL_RUN|RUSTFLAGS|CARGO_ENCODED_RUSTFLAGS|CARGO_BUILD_RUSTFLAGS|CARGO_INCREMENTAL| \
    CARGO_BUILD_INCREMENTAL|CARGO_BUILD_TARGET|CARGO_TARGET_DIR|CARGO_BUILD_BUILD_DIR|RUSTC_WRAPPER| \
    CARGO_PROFILE_*|CARGO_TARGET_*_RUSTFLAGS|CARGO_TARGET_*_LINKER|CARGO_TARGET_*_RUNNER|GIT_DIR|GIT_WORK_TREE| \
    GIT_INDEX_FILE)
      refused "the environment holds $name" ;;
  esac
done
test "$(git rev-parse --show-toplevel)" = "$(pwd -P)" || refused "the working directory is no checkout's root"
head=$(git rev-parse --verify 'HEAD^{commit}')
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
lines=$(grep -c -- ' --crate-name kestrike .* --test ' "$build_log" || true)
units=$(grep -- ' --crate-name kestrike .* --test ' "$build_log" | grep -o -- ' -C codegen-units=[0-9]*' || true)
test "$lines" = 1 && test "$units" = " -C codegen-units=1" ||
  refused "the library's test target was not compiled once at one codegen unit: $lines line(s),$units"
measured=$(sed -n 's/^ *Executable `\(.*\)`$/\1/p' "$build_log")
test -n "$measured" && test "$(printf '%s\n' "$measured" | wc -l)" = 1 && test -x "$measured" ||
  refused "the build named no one executable"
cases=$("$measured" --list --ignored) || refused "the executable lists no cases"
grep -qx "storage::device::spdk::hardware_tests::io2::measure::measure: test" <<<"$cases" ||
  refused "the executable holds no measure case of the kind"
"$measured" --ignored --exact "$probe" > "$probe_log" 2>&1 || { cat "$probe_log" >&2; refused "the probe failed"; }
grep -q '^test result: ok. 1 passed; 0 failed' "$probe_log" || refused "the probe ran no one case"
copy=$into/measure-io2-$start-$head
cp -- "$measured" "$copy"
digest=$(sha256sum < "$copy" | cut -d' ' -f1)
test "$digest" = "$(sha256sum < "$measured" | cut -d' ' -f1)" || refused "the copy holds other bytes"
echo "measure-io2-$start-$head sha256 $digest codegen-units=1 $(rustc --version)"
)
```

## What the block holds and what it leaves

- A pass prints one line: the copy's name, with the start commit and `head`, its SHA-256, the codegen unit
  count the block read from the compiler's line, and the compiler's version. Whoever starts a measured run
  records that line beside the run; a run counts where its `RECORD`'s `executable_sha256` equals the printed
  digest and its `warm.install_run` reads 1048576.
- The copy is the executable a measured run of the baseline starts, by the ignored case
  `storage::device::spdk::hardware_tests::io2::measure::measure`. The cases `characterize` and `judged` of
  the module are in the same executable.
- The block ends, with a message that names the step, where `tree` or `into` is unset or relative, where
  `tree` stands or `into` is no directory, where the environment holds a variable that changes a build or
  where git reads its tree, where the working directory is no checkout's root or the checkout is not clean,
  where the start tree stands at another commit or holds another change than the overlay, where a file of
  the module is not `head`'s blob, where the build fails or does not show one compiler line at one codegen
  unit, where the build names no one executable or that executable holds no measure case of the kind, where
  the probe fails, and where the copy holds other bytes than the executable. A block that ends leaves the
  start tree where it stands, and the next run takes a new `tree`; `git worktree remove --force` removes
  one.
- The build's and the probe's output stand in the start tree's `target` directory, `measure-build.log` and
  `measure-probe.log`, which the start commit's ignore rules cover with the build's own output.
- What the block does not hold: it reads the start tree once, ahead of the build, so a change made in it
  while the build runs is not seen; it authenticates neither Cargo nor the compiler; it reads no Cargo
  configuration file outside the tree, in a directory above it or in Cargo's home, which is the operator's
  to keep empty; and it does not sync the copy. The caller runs it in a checkout made for that run that no
  other process writes. A candidate's executor is built in its own tree with the same build command and the
  same probe, with no overlay.
- The module's cases run over the start tree with the lane's values, in that tree and with the tick's
  variable unset:
  `CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only cargo test --locked -p kestrike --lib -- storage::device::spdk::hardware_tests::io2::`.
  They pass there as they pass at `head`: each tree compiles the module against its own cell.
