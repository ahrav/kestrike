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

The record's reference no longer says that no production caller accepts a
report. It names the word as the one that does, and states as before that
no production caller seals or builds one: the host agent that seals a
report is built in test builds and under the lab cfg alone, and the
reconciler's service runs its loop over a report source that reaches no
host. The record's invariant stands word for word.

It replaces no other decision.
