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
