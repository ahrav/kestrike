# 2027-01-01. A checkpoint of the returns' claims saves a clear of the zone hold the Evidence of returns that it lists as ended

Step 1 of `docs/runbooks/failover/RB-zone-hold.md` has two persons write a
checkpoint of the claims that runs of RB-zone-return recorded for the
zone. They write it in the evidence store, by hand, in one holding of the
directory lock that serves nothing else. Where checkpoints count in the
zone, a clear of the operator hold rests on one. It makes two reads in
its own holding, inside one `{evidence_store_wait}`:

- **The returns' claims.** The claims that the search by `zone` returns
  from the checkpoint's `version` on, that one included, and each claim
  that the checkpoint carries as open or uncertain. Of these it reads the
  Evidence of each claim of another execution, unless a checkpoint that
  stands holds that claim in its first list.
- **The runs that relied on this hold,** from the start that this read had
  before. No search from the checkpoint's `version` stands for it.

No clear is made on a read that stays unresolved. Step 5 and the rollback
of step 1 of `docs/runbooks/failover/RB-zone-return.md` have a checkpoint
written ahead of a clear that they attempt, where step 1 of RB-zone-hold
has one written in the zone. A completion or a rollback that leaves the
hold set needs none.

- The checkpoint is one record, written once and never replaced. Its
  header gives the directory `version` and the `InvocationID` of the
  reconciler unit, both read under the lock, the zone's reconciler host,
  directory file, lock and state directory, the checkpoint before it, the
  start of its search with the checkpoint that gave that start, and each
  checkpoint on whose first list it left a claim out. Its two lists hold
  the claims whose end was read in that holding, and every other claim, as
  open or as uncertain.
- A timeout, or a checkpoint that is missing, incomplete or in doubt,
  authorizes no clear.
- Only a recorded end takes a claim off the second list: a completion, a
  rollback or an abandonment.
- A claim whose Evidence the wait left unread is listed as uncertain, and
  a further checkpoint reads on from there.
- The operator file states for checkpoints, and for the records that one
  is contradicted, what step 1 asks of the store for claims, and that a
  search by a checkpoint's name returns both. It names the site's record
  of each change of the four values, in which a contradiction can be
  entered, and the way in which the last checkpoint is found. Where it
  does not, no checkpoint counts and none is written.
- A checkpoint counts only under the reconciler host, directory file, lock
  and state directory under which it was written. Behind a change of one
  of the four, or where the site's record leaves that unknown, none counts
  and none is written.
- Where no checkpoint counts, a clear searches every `version`. A search
  from the lowest `version` uses no first list, for a checkpoint as for a
  clear.
- The two persons look for a record that a checkpoint is contradicted by
  the name of each checkpoint that theirs rests on. Where they find one
  themselves and have not read its record back when they are to release
  the lock, that record cannot stop the next pair. So they first enter the
  contradiction, with what shows it, in the site's record of the four
  values, which each later holding reads.
- A holding that writes a checkpoint has a sum of its own against the
  wait, apart from the one sum of the holding that clears.

Reason: each clear read the Evidence of every return that the zone ever
had, from the lowest `version` on, and nothing recorded what an earlier
holder of the lock had proved. A clear whose reads took longer than the
wait timed out and left the hold set, also with no claim open. A store
that was slow once can answer a later attempt inside the wait. A history
whose read never fits the wait leaves each attempt at the same end: the
question goes to the escalation owner, and that ends no hold.

Two persons write it, and no tool does. The claims that it lists are
written and read by hand as well, in a store that each site names in its
operator file, so no program of this tree could read them.

## No open claim is lost

What has to hold: each claim of a return at a `version` below the
checkpoint's has a recorded end that no record or reading contradicts, or
stands in the second list. A clear then misses none, since it reads both:
the claims from the checkpoint's `version` on, that one included, and the
claims of the second list.

1. **A claim is recorded while a checkpoint is written.** A run records a
   claim under the same lock, so none is recorded between the search and
   the write. An earlier holder can have left a write open. By the
   property that step 1 already asks of the store, that write is returned
   by the checkpoint's search or never commits. A claim recorded later
   carries the checkpoint's `version` or a higher one, where the clear's
   search finds it.
2. **The two persons stop between the read and the write.** No checkpoint
   is recorded, and what they read serves no later holding. The earlier
   checkpoint is judged as before: a later claim of the same run is a
   claim of its own, and a contradiction that the two found is recorded
   also where they wrote no checkpoint. Where the write itself was left
   open, every later search from its `version` or below returns the
   checkpoint whole or it never commits, by the property that the operator
   file states for checkpoints. One that is returned is the record that
   the second person compared, and its search was complete ahead of the
   write.
3. **Two checkpoints stand in a row.** The second searches from the
   `version` of the first and accounts for each claim that the first lists
   as open or uncertain: in its own first list where it read the end, and
   else in its second list. A claim below the second's `version` is thus
   either below the first's, and ended or listed there, or returned by
   this search. The first of all searches from the lowest `version`.

The third point and the last sentence of the first need one more thing:
no claim is recorded below the checkpoint's `version` behind it. A
`version` by itself does not show that, because a restarted reconciler
can take the file on disk, also one with a lower `version`. Two readings
together show it.

- An equal `InvocationID` shows one invocation on one host. That one admits no
  `version` below one that it admitted, and the check in step 2 lets no
  pass record a claim at a `version` that the loop has not admitted.
- It does not show that this host's loop was the zone's reconciler at each
  claim in between. The site's record of the changes of the zone's
  reconciler host, directory file, lock and state directory shows that.

Without the first reading the checkpoint is in doubt, and the next one
searches from the lowest `version`. Without the second no checkpoint
counts in the zone. A lock orders the writes of its own holders alone. A
claim that was left open under another lock can commit below a
checkpoint's `version` after that checkpoint was written, and a search
from that `version` does not return it.

A checkpoint can leave a claim out because another one lists it as ended,
so it names each one that it rests on in that way. A record or a reading
that contradicts one of them puts each checkpoint that rests on it in
doubt. Such a record can stand at a `version` below the start of a later
search, so it is looked for by the name of each of them, and not of the
last one alone.

The next checkpoint is written after that doubt was found and searches
from the lowest `version`. It uses no first list, and so it accounts for
each claim anew: as ended where it read the end, and else as open or
uncertain. That holds behind a restart as well, which contradicts no
listed end.

## What stays open

- What is saved is the Evidence of the ended returns that the first list
  of a checkpoint that stands holds, in the search for the returns'
  claims, and nothing else. The ended returns that relied on the current
  hold are still read in the other read.
- The gap is closed for a history behind a checkpoint and not for every
  history. A first checkpoint, and the next one behind a doubt, as behind
  a restart, asks one search for every claim of the zone, and no first list
  saves it a read. So does each clear where no checkpoint counts.
- Behind a change of the zone's reconciler host, directory file, lock or
  state directory nothing is saved, then and later. This decision gives no
  way back.
- A reference that was never handed on, or a search with no one last
  checkpoint, gives no checkpoint and the search of every `version`.
- Where neither record of a contradiction is read back, a later pair can
  clear without knowing of it.
- A checkpoint is written and read back whole inside the wait, so a second
  list too long for it stops the checkpoint. Claims recorded as fast as
  they are read leave a further checkpoint with no fewer unread.
- A search from a checkpoint's own `version` can pass the wait on every
  holding, as where the directory stays at one `version`. The searches by
  name stand in the same wait, one for each checkpoint that the last one
  rests on and one for itself.
- In each case above that passes the wait, and where no fewer claims stay
  unread, the hold stays set and the question goes to the escalation
  owner, who decides nothing new.
- The Rollback of step 1 of RB-zone-hold writes no checkpoint and changes
  none.
- In the search for the returns' claims, a claim listed as ended is read
  again only where its checkpoint does not stand or the search starts at
  the lowest `version`. Where its run worked on behind its recorded end
  and wrote no new claim, a clear finds that only where one of the two
  persons knows of a record of it.
- Where the Evidence does not rule out a lower directory file since the
  hold was set, the search for the runs that relied on this hold covers
  every `version`, as before.
- Another return that recorded no end keeps the hold set, as before. The
  clearing return's own claim stays in the checkpoint for other clears and
  does not stop its own.

This narrows the limit that a history longer than the wait leaves the
hold set. The entry of 2026-12-18 in [Decisions](../DECISIONS.md) on the
claims of relying runs stands, with its three dispositions.
