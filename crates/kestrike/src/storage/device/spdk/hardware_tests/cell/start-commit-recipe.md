# Building the executor in a checkout of the start commit

The executor under this directory builds in two trees: the tree of the commit that holds this file, and a
checkout of the start commit `a6887b8829ef52ac6262eb9e3ec8a1675a2bddf3` that receives the harness alone.
The harness is five things:

1. this directory, `crates/kestrike/src/storage/device/spdk/hardware_tests/cell/`;
2. the line `mod cell;` in `crates/kestrike/src/storage/device/spdk/hardware_tests.rs`;
3. the test function `warmed` in `crates/kestrike/src/storage/volume/warm_cycle_tests.rs`;
4. the three golden files the cases of `cell/` include from `crates/kestrike-tools/tests/measure/`:
   `tape.jsonl`, `samples.jsonl` and `workload.json`;
5. `cell/binding_start.rs` copied over `cell/binding.rs`.

`cell/binding.rs` is the one file of the executor that names an item of the crate's `bind` module: the owner
lock, the host's roots, the mappings record, the controller, the bind request, the manifest and the binder.
`cell/binding_start.rs` holds the same items against the bind module of the start commit. No `mod` line
names it, so the tree of this commit compiles `cell/binding.rs` and leaves `cell/binding_start.rs` as text.

## Commands

Run them from the root of a checkout of the commit that holds this file. `head` is that commit.

```sh
start=a6887b8829ef52ac6262eb9e3ec8a1675a2bddf3
head="$(git rev-parse HEAD)"
cell=crates/kestrike/src/storage/device/spdk/hardware_tests/cell
measure=crates/kestrike-tools/tests/measure
tree=../kestrike-start

git worktree add --detach "$tree" "$start"
git archive "$head" "$cell" "$measure/tape.jsonl" "$measure/samples.jsonl" "$measure/workload.json" \
  | tar -x -C "$tree"
git diff "$start" "$head" -- crates/kestrike/src/storage/volume/warm_cycle_tests.rs \
  | git -C "$tree" apply
sed -i 's/^mod warm_cycle;$/mod cell;\nmod warm_cycle;/' \
  "$tree/crates/kestrike/src/storage/device/spdk/hardware_tests.rs"
git -C "$tree" diff --stat
test "$(git -C "$tree" diff --numstat | cut -f1,2 | sort | tr '\t\n' '+ ')" = "1+0 7+0 "
cp "$tree/$cell/binding_start.rs" "$tree/$cell/binding.rs"
cd "$tree"

CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only \
  cargo test -p kestrike --lib --no-run
CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only \
  cargo test -p kestrike --lib -- storage::device::spdk::hardware_tests::cell::
CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only \
  cargo test -p kestrike --lib -- storage::device::spdk::hardware_tests::cell:: --ignored --list

cargo test -p kestrike --lib --release --no-run
cargo test -p kestrike --lib --release -- storage::device::spdk::hardware_tests::cell::
```

## What each step holds

- The function `warmed` with its comment reaches the start checkout as the `git diff` of
  `storage/volume/warm_cycle_tests.rs` between the start commit and this commit: seven added lines. The line
  `mod cell;` is added ahead of `mod warm_cycle;` by the `sed` command (GNU sed), since the base branch changed
  a second place of `hardware_tests.rs` (the name of the driver's attach for a test build), which the baseline
  does not take. `git -C "$tree" diff --stat` then reads one added line and seven added lines for the two
  files, and the `test` command behind it fails where the start tree's diff reads anything else: a line the
  `sed` did not add, or a later change that reached one of the two files. The recipe ends there, and the line
  and the function are then taken by hand.
- `git status --short` in the start checkout lists the two modified files, `cell/` and
  `crates/kestrike-tools/tests/measure/` as the whole difference from the start commit.
- The repository tracks no `Cargo.lock`, so each tree resolves its own. To build the start checkout with the
  versions of this commit's build wherever the manifests agree, copy this checkout's `Cargo.lock` into the
  start checkout ahead of the first build.
- Each `--no-run` build prints the path of the test executable. The measured run is that executable's ignored
  case `storage::device::spdk::hardware_tests::cell::measure::measure`; the executable's SHA-256 identifies the
  build in a run's record.
- The `cell::` cases pass in both builds of the start checkout, and the listing of the ignored cases names
  `measure::measure` alone. The test files of `cell/` name the binding file's own items, so the same text
  runs over either form.
