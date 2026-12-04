# Building the executor in a checkout of the start commit

The executor under this directory builds in two trees: the tree of the commit that holds this file, and a
checkout of the start commit `a6887b8829ef52ac6262eb9e3ec8a1675a2bddf3` that receives the harness alone.
The harness is five things:

1. this directory, `crates/kestrike/src/storage/device/spdk/hardware_tests/cell/`;
2. the line `mod cell;` in `crates/kestrike/src/storage/device/spdk/hardware_tests.rs`;
3. the test function `warmed` and the default method `Rig::read_failure` in
   `crates/kestrike/src/storage/volume/warm_cycle_tests.rs`, carried as `cell/warmed.patch`, a diff against the
   start commit's file;
4. the three golden files the cases of `cell/` include from `crates/kestrike-tools/tests/measure/`:
   `tape.jsonl`, `samples.jsonl` and `workload.json`;
5. `cell/binding_start.rs` copied over `cell/binding.rs`.

The start checkout also resolves the kind's dependency set, which every later build of the kind is held to.

Two files of the executor may name an item of the crate's `bind` module, and no other does: `cell/binding.rs`, the
binding file's head form, and `cell/binding/kinds.rs`, the other kinds' file that the one line `mod kinds;` of
`cell/binding.rs` names. `cell/binding.rs` names the owner lock, the host's roots, the mappings record, the
controller, the bind request, the manifest and the binder. `cell/binding_start.rs` holds the same items against the
bind module of the start commit and holds no `mod kinds;` line. No `mod` line names it, so the tree of this commit
compiles `cell/binding.rs` with the other kinds' file and leaves `cell/binding_start.rs` as text, and the start tree,
where `cell/binding_start.rs` stands in the place of `cell/binding.rs`, leaves the other kinds' file as text.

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
| `head_form!` | expands its tokens | expands to nothing |
| `forward_single_reach!` | the capped driver's forward of the single-reach statement | expands to nothing |

The start form therefore runs no record-window pause and no shard-record read. The measure command attaches a
cell of `ebs` alone, in both forms: the head form's device rig refuses a mapping of another kind at its admission
with the code `mappings`, ahead of the soak store, and the start commit's mappings record holds no kind. A
baseline measured on the start form and a run on the head form are therefore both runs on `ebs`, where the head
form's rig draws a tenancy with no store handle, its window check reads open off the record basis, and its format
and replay are the volume's own, so the two differ by none of those calls. The head form makes those calls on
single reach in its simulated cases alone (`cell/owner_tests/reach.rs` over `cell/sim.rs`), which the start tree
keeps as text.

`head_form!` holds what the start commit's crate cannot express in two files: the simulated rig's statement of
single reach (`cell/sim.rs`) and the module line of the owner's single-reach cases (`cell/owner_tests.rs`, whose
module `cell/owner_tests/reach.rs` the start tree keeps as text).
The case `binding_tests::the_soak_items_the_start_commit_lacks_stand_behind_the_binding_file` holds one use in
each of those two files and none in any other file of this directory. The capped driver's forward of the
single-reach statement (`cell/cap.rs`) names `forward_single_reach!` alone, whose body and case stand in the
binding file, as the next paragraph states.

The binding file also holds the macro `forward_single_reach!`, which `cell/cap.rs` expands inside the capped
driver's `Disk` impl. In `cell/binding.rs` it expands to `single_reach`, the forward of the inner driver's
single-reach statement, with that forward's case. In `cell/binding_start.rs` it expands to an empty item
list, since the `Disk` trait of the start commit ends at the reservation methods.

The binding file also holds the functions `seal` and `area`, which `cell/owner.rs` calls for a clean stop's
checkpoint and for a zeroing's metadata area. In `cell/binding.rs` the seal is the CRC kernel with the
block-write verdict the storage holds, and the area is built under the verdict of the driver's attach facts,
each with its case. In `cell/binding_start.rs` the seal is the CRC kernel and the area is built from the
profile and the units, which are the arguments the checkpoint and the metadata area of the start commit take.
A baseline on the start form and a run on the head form differ by the verdict's read at those two places and
by nothing inside a timed span: a clean stop's checkpoint and a zeroing each end ahead of the next span's
first clock reading.

## Commands

Run them in bash from the root of a checkout of the commit that holds this file. `head` is that commit. Each
block starts with `set -e -o pipefail`, so it ends at the first command that fails, a command that feeds a
pipeline included: a `cargo tree` that fails ends its block ahead of the listing's hash and comparison.

```bash
set -e -o pipefail
start=a6887b8829ef52ac6262eb9e3ec8a1675a2bddf3
head="$(git rev-parse HEAD)"
cell=crates/kestrike/src/storage/device/spdk/hardware_tests/cell
measure=crates/kestrike-tools/tests/measure
tree=../kestrike-start

git worktree add --detach "$tree" "$start"
git archive "$head" "$cell" "$measure/tape.jsonl" "$measure/samples.jsonl" "$measure/workload.json" \
  | tar -x -C "$tree"
git -C "$tree" apply "$cell/warmed.patch"
sed -i 's/^mod warm_cycle;$/mod cell;\nmod warm_cycle;/' \
  "$tree/crates/kestrike/src/storage/device/spdk/hardware_tests.rs"
git -C "$tree" diff --stat
test "$(git -C "$tree" diff --numstat | cut -f1,2 | sort | tr '\t\n' '+ ')" = "1+0 11+0 "
cp "$tree/$cell/binding_start.rs" "$tree/$cell/binding.rs"
kind="$(cd .. && pwd)/kestrike-kind"
mkdir "$kind"
cd "$tree"
test ! -e Cargo.lock

CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only \
  cargo test -p kestrike --lib --no-run
cp Cargo.lock "$kind/Cargo.lock"
cargo tree --locked -p kestrike -e normal,build,dev --prefix none -f '{p} {f}' \
  | ROOT=" ($(pwd -P)/" LC_ALL=C awk '{ at = index($0, ENVIRON["ROOT"]); if (at)
      $0 = substr($0, 1, at + 1) substr($0, at + length(ENVIRON["ROOT"])); print }' \
  | sed -e 's/ (\*)$//' -e 's/ *$//' | LC_ALL=C sort -u > "$kind/closure.txt"
CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only \
  cargo test --locked -p kestrike --lib -- storage::device::spdk::hardware_tests::cell::
CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only \
  cargo test --locked -p kestrike --lib -- storage::device::spdk::hardware_tests::cell:: --ignored --list

cargo test --locked -p kestrike --lib --release --no-run
cargo test --locked -p kestrike --lib --release -- storage::device::spdk::hardware_tests::cell::
sha256sum "$kind/Cargo.lock" Cargo.lock "$kind/closure.txt"
```

## A later build of the kind

The start checkout is the first build of a kind: it starts with no `Cargo.lock`, and the file its first Cargo
command leaves is the kind's lock file, kept in `$kind` beside the listing of the executable's packages. Every
later build of the kind (this commit's tree, each candidate's tree) runs these commands from the root of its own
checkout, with `kind` set as above:

```bash
set -e -o pipefail
cp "$kind/Cargo.lock" Cargo.lock
cargo metadata --format-version 1 > /dev/null
cargo tree --locked -p kestrike -e normal,build,dev --prefix none -f '{p} {f}' \
  | ROOT=" ($(pwd -P)/" LC_ALL=C awk '{ at = index($0, ENVIRON["ROOT"]); if (at)
      $0 = substr($0, 1, at + 1) substr($0, at + length(ENVIRON["ROOT"])); print }' \
  | sed -e 's/ (\*)$//' -e 's/ *$//' | LC_ALL=C sort -u | cmp - "$kind/closure.txt"

CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only \
  cargo test --locked -p kestrike --lib --no-run
CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only \
  cargo test --locked -p kestrike --lib -- storage::device::spdk::hardware_tests::cell::

cargo test --locked -p kestrike --lib --release --no-run
cargo test --locked -p kestrike --lib --release -- storage::device::spdk::hardware_tests::cell::
sha256sum "$kind/Cargo.lock" Cargo.lock "$kind/closure.txt"
```

## What each step holds

- The function `warmed` with its comment reaches the start checkout as the file `cell/warmed.patch`, a diff
  against the start commit's `storage/volume/warm_cycle_tests.rs`: four added lines for the default
  `Rig::read_failure` that the cell's rigs override, and seven for `warmed`. The archive's extraction puts the
  file into the start tree, and `git apply` reads it there. This commit's own file may differ from the start
  commit's in other lines, which the baseline does not take; a case of `cell/` holds the added lines of each of
  the patch's two hunks to one run of lines in this tree's file. The line
  `mod cell;` is added ahead of `mod warm_cycle;` by the `sed` command (GNU sed), since the base branch changed
  a second place of `hardware_tests.rs` (the name of the driver's attach for a test build), which the baseline
  does not take. `git -C "$tree" diff --stat` then reads one added line and eleven added lines for the two
  files, and the `test` command behind it fails where the start tree's diff reads anything else: a line the
  `sed` did not add, or a later change that reached one of the two files. The recipe ends there, and the line
  and the function are then taken by hand.
- `git status --short` in the start checkout lists the two modified files, `cell/` and
  `crates/kestrike-tools/tests/measure/` as the whole difference from the start commit.
- The repository tracks no `Cargo.lock`. A kind's measured runs are built from one resolved set of the packages
  the executable links. The start checkout resolves that set: `test ! -e Cargo.lock` fails where a lock file
  stands ahead of its first build. A later build copies the kind's lock file and lets `cargo metadata` adapt
  it once without `--locked`: Cargo keeps every locked version and adds or removes only the packages that
  tree's own manifests ask for. The `cmp` then compares the packages of `kestrike`'s normal, build and dev
  dependencies, each by name, version, source and enabled features, with the first build's listing, byte for
  byte, and the build ends there where they differ. A line of the listing is a package as `cargo tree` prints
  it (`{p}`: the name, the version, the source of a package from a path or a Git revision, and the mark of a
  procedural macro) and its enabled features (`{f}`). The `awk` cuts one thing: the checkout's own root at the
  front of a path source, found as the bytes of ` (`, the root and `/` and compared byte for byte, so a crate
  of the workspace reads alike in every tree, whatever characters the root's path holds. The `sed` cuts the
  mark `(*)` of a package printed before, with the spaces at a line's end. The listing is sorted and its
  repeated lines dropped by their bytes (`LC_ALL=C`), so it reads alike under every locale. Every Cargo
  command behind that carries `--locked`, so Cargo refuses a further change of the tree's lock file.
- A `cmp` that fails means the later tree's manifests change a package of the executable's closure, its source
  or its features, so that tree cannot be built under the kind's set. Such a candidate is built only by a
  ruling that names each line that differs.
- Each build ends with three SHA-256 values: the kind's lock file, the tree's own lock file (the same bytes in
  the start checkout, the adapted file in a later tree) and the closure listing. Whoever starts a measured run
  records the tree's lock digest beside the executable's; the command's own `RECORD` holds the executable's.
  A kind's first build fixes its lock file. A first build made later may resolve other versions of packages
  outside the closure, so its lock file can read another digest; the listing's digest is the one that must
  be equal between the two forms, and between the builds of one kind on two hosts.
- Each `--no-run` build prints the path of its test executable. The `--release` test executable of each form
  is the one a measured run starts, by its ignored case
  `storage::device::spdk::hardware_tests::cell::measure::measure`; the executable built with the lane's values
  is the one whose plain cases run with the checks on. The executable's SHA-256 identifies the build in a
  run's record.
- The `cell::` cases pass in both builds of the start checkout, and the listing of the ignored cases names
  six: `commands::check`, `commands::fill`, `commands::owner`, `commands::start`, `commands::stop` and
  `measure::measure`. The test files of `cell/` name the binding file's own items, so the same text
  runs over either form.
