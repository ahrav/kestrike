# 2026-12-31. The selector reads `--benches` as the library's target and a `--test` target by a plain name

`bash scripts/tool.sh select-tests check` reads two target options of a Cargo
test command in `scripts/rust-lane.sh` as Cargo runs them. `cargo_test` of
`crates/kestrike-tools/src/selector/check.rs` holds both readings.

- `--benches` selects the library's target, as `--lib` does, and no test
  target. The check read it before as naming neither.
- A `--test` value is read without its quotes and names a target only as a
  plain name of ASCII letters, digits, `-` and `_`. A command with another
  value, such as the pattern in `--test 'failover_*'`, is one the reader does
  not take, and a path on its line is one that no command explains.

This adds to the entry of 2026-12-21 in [Decisions](../DECISIONS.md) that
opens "`bash scripts/tool.sh select-tests check` judges each path". That entry
lists the options that select a target and the commands the reader does not
take, and names neither of these two. Each other word of it holds.

Reason for the first: one run of each command on an aarch64 Linux host with
the pinned Cargo 1.99.0. `cargo test -p kestrike --benches -- --exact` with a
test of the library ran that test in the executable that `--lib` runs, and
with a test of `failover_unit` ran no test and started no executable of a test
target. With `bench = false` in a `[lib]` table of
`crates/kestrike/Cargo.toml` the first command ran no library test. So the
reading holds while the manifest sets no such value, and the case
`the_kernel_crate_s_manifest_keeps_the_library_a_target_of_benches` fails when
it does.

Reason for the second: the check took a pattern as a target's name. Alone it
was refused as a target that builds nothing, and beside `--lib` it credited a
library test whatever the pattern matched. A reading of the pattern itself
would need the package's test targets and a second matcher, and the check
reads no manifest.
