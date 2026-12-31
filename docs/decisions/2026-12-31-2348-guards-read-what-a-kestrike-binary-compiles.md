# 2026-12-31. The syscall wrapper's guard and the report types' guard read the files a `kestrike` binary takes from another package's `src`

The case
`the_crate_sources_outside_test_modules_name_the_syscall_wrapper_in_raw_and_the_installer_alone`
of `crates/kestrike/src/bind/tool_tests.rs` and the case
`report_types_appear_only_in_the_allowed_readers` of
`crates/kestrike/src/failover/report/tests.rs` read, beside the sources
under `crates/kestrike/src` and the files that a binary reaches under no
`src` tree, each file under another package's `src` that a binary of the
package `kestrike` reaches (`reached_past_own` of
`crates/kestrike/src/clients_closed_tests.rs`). This adds to the entry of
2026-12-14 under "Tests" in [Decisions](../DECISIONS.md) that opens "One
case holds the cache crate's uses of the C library's `syscall` to two
functions", which has its case read every source under
`crates/kestrike/src`: the case reads those sources and the files named
here, each of the latter under its path from the workspace's root. The
entry stays on the page word for word, and the rest of it stands.

Reason: the program `kestrike-end-to-end`, a binary of `kestrike`,
compiles eight files of `crates/kestrike-tools/src/tools/measure_drive/`
through `crates/kestrike/benches/end_to_end/mod.rs`. The walk's reader
for the guards, `reached_outside`, leaves out each file under a `src`
tree, since the four guards that read every member's tree hold such a
file there. These two guards read one tree, so a `syscall` token or a
report type in such a file failed no case.

What stays as it is: the device-kind guard, the detach guard, the reach
readers' guard and the status reader's guard keep their inputs. No
source is judged twice: a file under `crates/kestrike/src` that a binary
reaches stands in the tree the two guards read and is left out. The
roots of another member's binaries add no file under a `src` tree: the
reconciler's library names the report types by design, and a walk from
every member's roots would hand the report types' guard those sources.

## A source under a test's name that a binary compiles without `test` fails the adapter rule

The adapter rule of `crates/kestrike/src/clients_closed_tests.rs`
records a finding, by the file's path, for a source that `test_source`
of `crates/kestrike/src/oracle/guard_tests.rs` names (a `tests.rs`, a
name that ends in `_tests.rs`, or a file under a directory whose name
ends in `_tests`) and that a binary compiles in a build without `test`:
a binary's root, or a file that the walk reaches from a root by
declarations none of which stands under a `cfg` that is false in every
build without `test`. Such a `cfg`, on a declaration or on an inline
module around it, holds for every file below the declaration. The walk
reads a `cfg` through `left_out` with `excludes_without_test` of
`crates/kestrike/src/sim/chaos_guard_tests.rs`, by which the syscall
wrapper's case tells a test-only inline module, and no second reader of
`cfg` is written: `cfg(test)` and `cfg(all(test, kestrike_lab))` are
such gates, and `cfg(any(test, feature = "measure"))` is none.

Reason: that entry takes a source for a test module by its name, and so
do the other guards that judge the production sources by a name. The
walk of the binaries reads no `cfg`, so it hands those guards the test
files that a binary declares under `cfg(test)` as well, as those of
`crates/kestrike/benches/end_to_end/mod.rs`, and the name alone tells a
guard to pass them. A file of such a name that a binary compiled in
every build was read by no guard. The adapter rule walks every binary's
declarations, so the finding stands there, and each guard keeps its
test by the name.

What the rule does not read: a library's sources, since the walk starts
at the roots of the binaries; a module that a macro declares, as the
guard's module documentation states for the walk; and the count of the
ranges that `left_out` flags, since such a range runs past its item's
end only through the commas of a list, where no declaration stands.

The case that holds the rule takes the lab cfg's name from `LAB` of
`crates/kestrike/src/gates_closed_tests.rs`, which is now visible to
the crate: clause 3 of the closed-gates rule lists each source that
holds the name, and the closed-clients guard's source holds no copy of
it.
