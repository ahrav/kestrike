# 2027-01-02. A planned transfer hands over a digest of the members on saturated coverage pages, and the load of the next start keeps those members where its own entries add up to it

A saturated coverage page names no key. A load therefore omits every member of
such a page, and behind a planned handoff that lost the objects that no
INVALIDATE had named. The entry of 2026-12-17 in [Decisions](../DECISIONS.md)
that opens "The omission of an eligible checkpoint member on a saturated
coverage page" left that gap open. This closes it for one load, the first behind
a planned transfer. The entry stands for every other load.

**What is decided.** Behind the stop of mutations the outgoing owner walks its
members and adds up 128 bits over each one that lies on a saturated page and
over the set of those pages. The transfer write stores the sum in the shard
record. The target's first write of the record takes it out. The target's load
adds up its own entries in the same way, ahead of the conversion. Where the two
sums are equal it keeps the members of the saturated pages. Where they differ,
or where no sum was handed over, it omits them all, as before.

**Why a wrong version cannot come back.** The owner removes a member ahead of
the acknowledgment of an INVALIDATE that covers it, so at rest it holds no
member that an acknowledged INVALIDATE covers. Equal sums say that the load
restored exactly the members that the owner held there. The evidence is the
restored set itself. It is therefore the same whichever checkpoint the record
names, whichever block was open and whichever removal record never landed. The
named invariants are HELD-UNCOVERED, HANDED-AT-REST and SAME-SET of
`crates/kestrike/src/storage/cache/handed.rs`.

Two different sets share a sum with a chance of about one in `2^128`. That holds
for sets that nobody chose against the function, which is fixed and public. A
party that picks the keys and also decides which removal records are lost is
outside it.

A load binds again no entry that an earlier load left out. The outgoing owner
held each member that is kept, so no fill had taken a unit of one.

**Evidence about the log was considered, and each form of it brings an
invalidated object back:**

- *The checkpoint and the journal are the outgoing owner's own.* The owner
  acknowledges an INVALIDATE from its saturated page, and the block of the
  removal record never lands. A block that was never written reads like one that
  was never used.
- *Every record that the outgoing owner appended was read.* The tenure before it
  acknowledged the INVALIDATE and lost the removal record. The outgoing owner
  left the object out by the coverage alone, and its journal says nothing of it.
- *The record states equal certified and reserved ends.* Equal ends say that the
  log was read whole. They do not say that the result is right: the check of the
  certified end does not count the block still open, where the removal record
  can stand.

A list of the invalidated keys beside the page was considered too. It grows with
the shard's life and has to pass through every fence; the digest has one size.

**An INVALIDATE with no outcome.** The owner can hold an INVALIDATE whose removal
waits for the journal's open. Its object is still a member. Where the stop of
mutations drops that INVALIDATE, or its removal fails, the client gets no answer,
and the entry of 2026-12-15 in [Decisions](../DECISIONS.md) that opens "An
invalidation whose outcome is unknown at a crash or at a transfer" reads it as an
invalidation. So a tenure that ended one in this way hands no digest over
(TAKEN-REMOVED of `crates/kestrike/src/storage/cache/handed.rs`), up to its end and
also where the client's resend was acknowledged later. One word for the tenure is
kept and not a list of keys, since the wait ends with the journal's open. A
digest can still stand for the object of an INVALIDATE that the owner declined, as
for that of one that never reached it: the owner holds neither, and the next owner
can serve the object until the client's resend is acknowledged.

**The digest is taken once.** A tenure acknowledges an INVALIDATE of a key on
its saturated page with no page write. If it then stops and its removal record
is lost, a later load adds up to the digest again and would restore the object.
So each bump, takeover, flip and dropped checkpoint stores the record without
the digest (HANDED-ONCE of `crates/kestrike/src/failover/flip.rs`), and that
write fails its version condition if the record changed since it was read.

**The walk holds a handoff for a bounded time.** It visits a bounded number of
slots a turn, so the owner answers hits meanwhile, and begins again where a
member joined or left. It ends after one second, or at half of what the exit's
deadline leaves if that is less (`HANDING_US` of
`crates/kestrike/src/host/duties_roll.rs`). The transfer then goes out with no
digest. The bounds are chosen, not measured.

**What is still lost.** The objects of saturated pages that no INVALIDATE named
still miss:

- behind a crash, a restart on the same host and a takeover of a tenure that
  handed nothing over;
- behind a handoff of a tenure that ended an INVALIDATE with no answer ahead of its
  removal;
- behind a handoff from a build older than this one, or with a walk that did not
  end in time;
- behind a target that stops between its first write of the record and its first
  answer, or whose first write has an unknown outcome;
- where the load differs from the owner's members on those pages by one entry,
  or finds one more page saturated. All of those pages' members are then
  omitted, not the one that differs.

A PUT of a key on a saturated page is refused as before, so an object that one
of these loads omits does not come back in the shard's life.

**The record.** The digest is stored as shard record format 8: the 267 bytes of
format 3 and 16 bytes behind them, for a record of shared reach at any
generation or end. A record with no digest keeps its format, so a handoff with
no saturated page writes what it wrote before. The declared reads and writes of
a shard record, formats 2 to 7 in the entry of 2026-12-26 that opens "The
journal's last LSN is", become formats 2 to 8. This build reads and writes
format 8 at once. The rule in `crates/kestrike/src/failover/records.rs` is that
readers are deployed ahead of the first writer. Nothing stands on the earlier
side here: no build outside a lab has started an owner. The step stands as owed
in `BREAKS` of `crates/kestrike/src/failover/rollout_tests/landed.rs`.

**Old and new builds side by side.** An older build as the outgoing owner hands
no digest over, and the load omits as before. An older build as the target, as a
takeover's successor or as the reconciler refuses a record of format 8 by its
length, `Length`, and so writes nothing over it. The rollout gate keeps such a
pair apart: it refuses a wave between this build and one whose shard reads end
at 7, in both directions. The declared write range holds format 8, so each build
that the gate admits beside this one reads what it writes. The exact-version
condition of each record write stands as it was.

**What the checks cover.** `crates/kestrike/src/failover/handed_search_tests.rs`
searches every order of fills, INVALIDATEs, page writes, checkpoints, lost
records, crashes, parked and landed transfers and starts for two objects on one
page over four tenures, under the production functions of the record, the digest
and the coverage. It restores no object whose INVALIDATE was acknowledged and
loses none that the digest stands for. The forms refused above, a digest that
outlives the start and a walk ahead of the stop each fail it along a stated
path. It judges both outcomes of a saturating write that is still undecided at
the withdrawal, which the entry of 2026-12-17 found in no check. The cases of
`crates/kestrike/src/host/duties_transfer_handed_tests.rs` drive the same
histories through the owner, the store and the load.

**What they do not cover.** No run on a device measured the walk or the load's
sum. The load's sum runs over entries that are in memory already: it adds no
read, no device command and no pass over a journal. The search leaves out the
order within one load, the fence rounds, a page that still keeps its intervals,
expiry and eviction, a flip to another volume and a second tenure beside the
first. No model of `quint/` or `tla/` joins a saturated page with a load, and
this changes none of them. That a deployed owner is composed as the test builds
are is DEPLOYED-COMPOSITION of `docs/storage-assumptions.md`, an external
assumption.
