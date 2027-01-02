# 2026-12-31. A later view of an opened tenure is held to the open's check of its shard record

From 2026-12-31 a view that arrives behind a tenure's open is held to the
check that the open makes on its shard record, that the record names a
checkpoint or holds no ancestry (VIEW-MANIFEST, `manifests` in
`crates/kestrike/src/host/duties.rs`). A view that breaks it becomes
neither the bound roll's view nor the duties' read, and the open stops,
as it does over the same record at the open: the tenure serves hits,
submits no further job for the open and starts no roll at its bound. A
view that the duties judge stale is held to it as every later view. An
exit that already runs goes on reading every view of its tenure, one that
breaks the check among them, so a transfer that has stopped fills still
sees that its standby moved. Decided in the owner's place.

Reason: the judgment of a later view reads its version and its checkpoint
alone. A stored record of a higher version with no checkpoint and a
suffix of the tenure's own session met the last condition of a roll's
start, so a tenure with a due roll stopped its fills for a roll that
could not end in its planned restart while the record stood so. A
restart for another cause would have met the same record and refused it.
The property this keeps: no roll at the bound starts from a view whose
record names no checkpoint and holds a suffix, and no fills stop for
one. The reservation of a suffix refuses a record that names no
checkpoint. A replacement cannot add a suffix while it leaves the
checkpoint absent. It may name the first checkpoint and add a legal
suffix of the current session together. A create admits a record that
holds suffixes under no checkpoint, and a write that leaves the chain of
such a record unchanged keeps it.

The other reading, to pass over the view as a stale one is passed over,
would leave the open's jobs running over a record that the tenure cannot
own.

The second holder of a view, which the start of an accepted request reads
(`Roll::seen`), stays set from every view: a requested exit has start
conditions of its own.
