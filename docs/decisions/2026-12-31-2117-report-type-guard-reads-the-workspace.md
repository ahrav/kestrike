# 2026-12-31. The guard over the report types reads every crate's sources, and the reconciler's renderer is a listed reader

The case `report_types_appear_only_in_the_allowed_readers` of
`crates/kestrike/src/failover/report/tests.rs` held the kernel crate's
`src` to its list of the sources that name `HostReport` or `VolumeEntry`,
and beside it the files that a binary takes from outside the `src` trees.
A source of a sibling crate stood in neither read. The reconciler's
renderer, `crates/kestrike-reconciler/src/host_report.rs`, names both
types and passed unseen, so the record
`host-report-schema-3-bounds-labels-and-readers` stated of the tree what
held for one crate.

The case now reads the `src` tree of every crate of the workspace
(`oracle::guard_tests::workspace`), under the memory hold that the guard
over the status's readers takes, and its list names each source by its
path from the workspace's root. The renderer joins the list as its one
source outside the kernel crate: the reconciler's word `report` accepts a
host report file under the report key that the directory file holds for
the report's writer, and the renderer prints what the reader accepted.
The word writes nothing and hands the report to no judge.

Reason: REPORTS-CONFER-NO-AUTHORITY rests on review seeing each new
source that names a report type, and a crate beside the kernel crate can
name one as the kernel crate can. A planted reader in a sibling crate's
`src` fails the case, also at the path that a listed reader has under the
kernel crate's `src`.

One function judges the tree and each planted reader: it reads the
sources of the `src` trees and, behind them, the files that a binary takes
from outside those trees. A reader planted among the kernel crate's
sources, one among a sibling crate's and one among the files outside are
each found through it, so a check that dropped either read fails the case.
A source is a test source by its path below its crate's directory, as it
was while the case read one crate: the workspace admits a crate of any
name, and a crate whose name ends in `_tests` holds sources that are no
tests. The case writes a workspace of one such crate, and its scan finds
the reader in that crate's `src` and passes the test sources beside it.
The guard over the status's readers, in the same file, asks the
convention the same way in both of its checks and takes each planted
reader through the scan that judges the tree.

The record's reference no longer says that no production caller accepts a
report. It names the word as the one that does, and states as before that
no production caller seals or builds one: the host agent that seals a
report is built in test builds and under the lab cfg alone, and the
reconciler's service runs its loop over a report source that reaches no
host. The record's invariant stands word for word.

It replaces no other decision.
