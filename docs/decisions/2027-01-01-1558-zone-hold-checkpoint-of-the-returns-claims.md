# 2027-01-01. A clear of the zone hold reads a checkpoint of the returns' claims

Step 1 of `docs/runbooks/failover/RB-zone-hold.md` has two persons write a
checkpoint of the claims that runs of RB-zone-return recorded for the
zone. They write it in the evidence store, by hand, in one holding of the
directory lock that serves nothing else. A clear of the operator hold
rests on such a checkpoint. It reads the checkpoint, the claims that the
search by `zone` returns from the checkpoint's `version` on, and the
Evidence of each of these claims that is not listed as ended, all inside
`{evidence_store_wait}`. Step 5 and the rollback of step 1 of
`docs/runbooks/failover/RB-zone-return.md` write one ahead of their clear.

- The checkpoint gives the directory `version` and the `InvocationID` of
  the reconciler unit, both read under the lock, and two lists: the
  claims whose end was read in that holding, and every other claim, as
  open or as uncertain.
- A timeout, or a checkpoint that is missing, incomplete or in doubt,
  authorizes no clear.
- Only a recorded end takes a claim off the second list: a completion, a
  rollback or an abandonment.
- A claim whose Evidence the wait left unread is listed as uncertain, and
  a further checkpoint reads on from there.

Reason: each clear read the Evidence of every return that the zone ever
had, from the lowest `version` on, and nothing recorded what an earlier
holder of the lock had proved. Once that read took longer than the wait,
every clear timed out, also with no claim open. The hold then stayed set
until the escalation owner acted.

Two persons write it, and no tool does. The claims that it lists are
written and read by hand as well, in a store that each site names in its
operator file, so no program of this tree could read them.

## No open claim is lost

What has to hold: each claim of a return at a `version` below the
checkpoint's has a recorded end or stands in the second list. A clear
then misses none, since it searches from the checkpoint's `version`, that
one included.

1. **A claim is recorded while a checkpoint is written.** A run records a
   claim under the same lock, so none is recorded between the search and
   the write. An earlier holder can have left a write open. By the
   property that step 1 already asks of the store, that write is returned
   by the checkpoint's search or never commits. A claim recorded later
   carries the checkpoint's `version` or a higher one, where the clear's
   search finds it.
2. **The two persons stop between the read and the write.** Nothing is
   recorded, and what they read serves no later holding. The earlier
   checkpoint stays true, because an end once recorded stays recorded and
   a later claim of the same run is a claim of its own. Where the write
   itself was left open, a later search returns the checkpoint or it is
   missing, and the counts of its lists show one that lost a part. A
   checkpoint returned whole is true as well, since its search was
   complete ahead of the write.
3. **Two checkpoints stand in a row.** The second searches from the
   `version` of the first and reads each claim that the first lists as
   open or uncertain. A claim below the second's `version` is thus either
   below the first's, and ended or listed there, or returned by this
   search. The first of all searches from the lowest `version`. The first
   one stays usable: a clear that rests on it has more to read.

The third point and the last sentence of the first need one more thing:
no claim is recorded below the checkpoint's `version` behind it. A
`version` by itself does not show that, because a restarted reconciler
takes the file on disk, also one with a lower `version`. An equal
`InvocationID` does. One invocation admits no lower `version`, and the
check in step 2 lets no pass record a claim at a `version` that the loop
has not admitted. Where the two values differ, or one cannot be read or
was not recorded, the checkpoint is in doubt. The next one then searches
from the lowest `version`. It reads no claim again that a complete
checkpoint lists as ended.

## What stays open

- The gap is closed for a history behind a checkpoint and not for every
  history. A first checkpoint, and the next one behind a restart of the
  reconciler, asks one search for every claim of the zone. Where that
  search does not fit the wait, no checkpoint is written, the hold stays
  set and the question goes to the escalation owner.
- The Rollback of step 1 of RB-zone-hold writes no checkpoint and changes
  none.
- A claim listed as ended is read no further. Where its run worked on
  behind its recorded end and wrote no new claim, a clear finds that only
  where one of the two persons knows of a record of it.
- Where the Evidence does not rule out a lower directory file since the
  hold was set, the search for the runs that relied on this hold covers
  every `version`, as before.
- A return that recorded no end keeps the hold set, as before.

This narrows the limit that a history longer than the wait leaves the
hold set: the Evidence of ended returns no longer counts against one
wait, and the one search of a first checkpoint still does. The entry of
2026-12-18 in [Decisions](../DECISIONS.md) on the claims of relying runs
stands, with its three dispositions.
