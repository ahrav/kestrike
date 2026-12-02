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

The binding file is also the one file of the executor that names an item of the soak module which the start
commit lacks, and the rigs' other files call each of them through it. The two forms differ in these rows:

| Item | `binding.rs` | `binding_start.rs` |
| --- | --- | --- |
| `Draw`, `draw`, `Draw::take` | the soak's draw of a tenancy under the owner lock | a tenancy of `soak::tenure_authority`'s fixture authority, with no store handle |
| `Tenancy` | the soak's tenancy: an authority and the store handle of a single-reach tenure | an authority and an empty handle |
| `Records` | the soak's store handle | a type with no value, so no start-form rig holds a handle |
| `Reach` | the shard record's reach | a type with no value |
| `read_step` | the soak's read step, run where the rig holds a handle | never called, since no handle exists |
| `format` | the soak's format: the volume's format, under a pending label on single reach | the volume's `format` |
| `begin_replay` | the soak's replay transition behind the record window | the volume's `begin_replay` from `Loaded` |
| `window_open` | the soak's record-window check | `true` |
| `staged_checksum` | the checksum with the storage's block-write verdict | the checksum alone |
| `head_form!` | expands its tokens | expands to nothing |
| `forward_single_reach!` | the capped driver's forward of the single-reach statement | expands to nothing |

The start form therefore runs no record-window pause and no shard-record read. A baseline measured on the start
form and a run on the head form differ by those calls on a single-reach cell, and by none of them on a cell of
`ebs`, where the head form's rig draws a tenancy with no store handle, its window check reads open off the record
basis, and its format and replay are the volume's own.

`head_form!` holds what the start commit's crate cannot express in the two files the measure command does not
reach: the simulated rig's statement of single reach (`cell/sim.rs`) and the module line of the owner's
single-reach cases (`cell/owner_tests.rs`, whose module `cell/owner_reach_tests.rs` the start tree keeps as text).
The case `binding_tests::the_soak_items_the_start_commit_lacks_stand_behind_the_binding_file` holds one use in
each of those two files and none in any other file of this directory. The capped driver's forward of the
single-reach statement (`cell/cap.rs`) names `forward_single_reach!` alone, whose body stands in the binding file.
The measure cell's own pull request defines a macro of that name in its binding file; the take step that brings
that stack keeps the measure cell's definition where the two meet.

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
test "$(git -C "$tree" diff --numstat | cut -f1,2 | sort | tr '\t\n' '+ ')" = "1+0 12+1 "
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
  `storage/volume/warm_cycle_tests.rs` between the start commit and this commit: seven added lines for
  `warmed`, four for the default `Rig::read_failure` that the cell's rigs override, and one replaced line
  that hands the staged checkpoint of `before` the block-write verdict. The line
  `mod cell;` is added ahead of `mod warm_cycle;` by the `sed` command (GNU sed), since the base branch changed
  a second place of `hardware_tests.rs` (the name of the driver's attach for a test build), which the baseline
  does not take. `git -C "$tree" diff --stat` then reads one added line, and twelve added lines and one
  removed line, for the two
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
