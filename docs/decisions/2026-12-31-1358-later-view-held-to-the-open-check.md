# 2026-12-31. A later view of an opened tenure is held to the open's check of its shard record

From 2026-12-31 the bound roll's view, and the view that the
duties take while the open stands `Opened`, are held to what
the open and its job ask of the shard record alone (`fits` in
`crates/kestrike/src/host/duties.rs`). The record names a checkpoint
or holds no ancestry (VIEW-MANIFEST, `manifests`). A checkpoint that
it names lies in a slot of the layout that the set was built under,
with units that a slot holds. Each suffix of its chain, a
predecessor's included, ends within the delta region from its start,
since a warm load refuses a chain with a longer one. A view that
breaks it stops the open, in
every state of the open and ahead of the duties' read, and no bound
roll starts from it. The tenure then serves hits, submits no further
job for the open and starts no roll, as over the same record at the
open. A view that the duties judge stale is held to it as every later
view. An exit that already runs still takes the view as its record and
judges it itself, so a transfer ends where the record names another
standby. Decided in the owner's place.

This narrows one sentence of the entry of 2026-12-26 on
LOAD-BEFORE-CHAIN in `docs/DECISIONS.md`, that a view adopted while
the open stands `Opened` is held to the checkpoint's name and not to
the ancestry. The limit that the sentence states goes with it: for a
tenure whose attach loaded no checkpoint, the same two views are held
to suffixes of its own session (`own_chain`), as a view that returns
its open to the Confirm was. A stop over a foreign suffix repairs no
record: it ends the open's later publications, which would drop that
suffix, and a later start finds it where the record has not changed.

Reason: the judgment of a later view reads its version and its
checkpoint alone. A stored record of a higher version with no
checkpoint and a suffix of the tenure's own session met the last
condition of a roll's start, so a tenure with a due roll started
one and stopped fills over a record that every restart refuses. Over
a suffix past the region a due roll started as well, and where the
duties held no read a checkpoint outside the layout became it. The
property this keeps: a view of an opened tenure's record that this
check refuses stops the open and starts neither a bound roll nor a
fill drain. A record with neither suffix nor checkpoint passes this
check; a flip can store it.

The other reading, to pass over the view as a stale one is passed
over, would leave the open's jobs running over a record that the
tenure cannot own.

The second holder of a view, which the start of an accepted request
reads (`Roll::seen`), stays set from every view: a requested exit
has start conditions of its own.

The opening is held to the rule on the region as well. It asked the
tenure's own last suffix alone, and now refuses
`WriteRefused::Manifest` over a chain in which a predecessor's suffix
is longer than the region. This adds to the entry of 2026-12-15 on
`open_suffix` in `docs/DECISIONS.md`.

The Confirm of a first acquisition of shared reach, and of its
resume, is held to the rule on suffixes as well. Where its re-read
finds the record of its tenure with a suffix under no checkpoint, it
refuses as over a record that names a checkpoint (`Check::Named` in
`crates/kestrike/src/failover/fresh.rs`), with the flip of its own
tenure and with no page fenced. Reason: the Confirm wrote that record
back unchanged, which passes the successor rule, and returned a
tenure over a record that a restart and a takeover refuse at the
record checks of their first step, where they get that far.
Provisioning starts a record with an empty ancestry, a suffix reservation and a planned transfer ask a checkpoint, and a clearing drops the ancestry, so none of these writers brings such a record in.
