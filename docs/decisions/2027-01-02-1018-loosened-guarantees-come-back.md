# 2027-01-02. Six loosened rules of the guarantees come back, each marked as not kept until the code keeps it again

Between 22 December 2026 and 1 January 2027 changes of this repository took
six rules out of `docs/durability-guarantees.md` or made them say less. None
of them showed that the old rule could not be kept. The old rules come back. At
each place the old sentence stands again, behind it a mark that says what the
code does today, and the sentence of today beside it. The mark goes with the
change that makes the code keep the rule, and not ahead of it. No claim rests on
a marked sentence.

1. **A journal's tail.** In the range that a start reads, a removal record that
   it reads whole takes out the entry it names, whatever is lost ahead of it. A
   suffix's first hole is damage where a later block of that suffix passes its
   identity and crc checks. Since 28 December neither is kept behind a
   first hole at or above the certified end that failed those checks, where every
   later block of its suffix that passed them names a write command that starts at
   or below the hole, as the other blocks of its own command do. Such a hole stays
   the tail, and the replay drops the records of those blocks, whole removals
   among them. A block that the device could not read still holds the load. Where
   the load opens, an acknowledged
   upload can be missing, and an entry that it replaced, or an evicted one, can
   answer. An acknowledged INVALIDATE keeps its versions out by its coverage page.
   **The code gives way by its writer:** one journal block a write command, the
   next one sent once the one ahead has ended durably, on every kind of device. An
   ordinary torn write then leaves no whole block behind the hole.

2. **What a crash costs on `nvme`.** One lost journal block takes at the most 23
   acknowledged uploads that each evict an object, and a full queue of 128
   blocks at the most 2,900. An owner on `nvme` writes a shorter removal record
   since 31 December. By the packing case
   `a_full_block_takes_22_to_24_uploads_that_each_evict_an_object_and_29_to_33_in_the_short_form`
   29 to 33 such uploads of one extent each then end in a full block. At 33 a
   block 128 blocks would hold 4,224, which is arithmetic and no measured loss.
   **The code gives way:** the owner writes the long record again, seals a block
   ahead of the 24th such upload, and holds or refuses one ahead of its
   acknowledgment while 2,900 wait. On `ebs` and `hdd` the old figure of 22 or 23
   a block was false of the record that these kinds always wrote: the same case
   finds 24. There the true count of 22 to 24 stands, and the page names the old
   figures as superseded.

3. **One write a place.** A tenure writes each block of its journal and each
   checkpoint slot at most once. A resend of the same bytes at their own place is
   no second write. Since 28 December a journal that turns can write a block a
   second time, and a slot that is free again can take another capture. What a start
   brings back from the journal or from a published checkpoint behind such a
   second use then rests on one premise more, COMPLETED-LANDS-NO-LATER: a write that the device reported as done changes the
   medium no later. That a place is used again is shown by simulated runs of a
   tenure of single reach and by reading for shared reach, and no loss by it is
   shown. **The code gives way:** a used place is taken by no second write,
   and where no fresh place is left the owner rolls in order or refuses an upload
   ahead of its acknowledgment.

4. **A checkpoint unit that no read returns.** A checkpoint lists what the cache
   held, in units of 4 KiB. A start that gets one of its data units back from no
   read installs and serves nothing, takes no fill, writes nothing and leaves its
   checkpoint named, and the next start reads the unit again. Since 27 December a
   start of a tenure that takes captures can leave such a unit out. The
   guarantees' row on such a unit states when; among its conditions are that the
   unit's own read and each retry end in Unrecovered Read Error, that no more units
   are lost than the smaller of four and the units of one read window, and that
   another entry of the slot is whole. Where the rest of the load passes too, the
   start opens without the entries listed on the unit, and serves and fills once a
   new checkpoint is named. From then on no start brings those entries back, also
   where the old unit reads again and their own bytes are whole. Each such key can
   be filled anew. **The code gives way:** the start holds again, and no time, no
   number of starts and no number of tries gives the unit up. Damage that two
   reads agree on keeps its rule, and so does the second read of one unit behind a
   failed check, whose failure holds the start.

5. **The cold fallback.** A cold open gives up only what the refused checkpoint
   held. The clear ahead of it also stops naming the journal behind that
   checkpoint, so an entry that only the journal would bring back is given up too,
   although its record is whole. Since 22 December the guarantees said so as a
   rule. **The code gives way:** a start keeps the journal of a checkpoint that is
   given up. By the guarantees no deployed composition runs this fallback today.

6. **A fill over a pending removal.** Recovery loads no entry that a later fill of
   its key superseded, with one exception: that fill's REPLACE never landed and
   its block reads as the unflushed tail. Since 1 January a second case stood
   beside it, and a decision called the code right to admit it: an eviction and
   the fill behind it are both lost with the tail, and the earlier entry can come
   back where the replay keeps it and the load installs it. **The code gives
   way:** a fill waits, or is refused, while the removal record of its key's
   former entry is not durable.

**Beside these six** the same change says more, point by point.

- **The warm start and the memory.** The promise I6 of `docs/promises.md` says
  that a healthy device opens warm when its saved state verifies. It is not kept
  where the memory given to the cache holds the cold start and not the warm one:
  that start serves nothing, the fallback clears the name of a checkpoint that may
  be sound, and the next start opens cold. The row on the cold fallback names the
  case now. The page of the six promises keeps its bytes.
- **Two places of `docs/storage-assumptions.md`** take older words back with a
  mark: when the replacement of a lost volume goes on, and that one tenure writes
  a place once. A third gives way: `ebs` is the kind for an `io2` volume with
  Multi-Attach that the provider confirms, and not for each EBS volume. An operator
  with another EBS volume has no kind for it, but for `st1`, whose kind is `hdd`.
- **Ten records of `verification/obligations.json`.** Eleven older clauses come
  back, ten of them with a mark, since the code does not keep them. Ten others give
  way by the ruling of three readers of three makers, each to the strongest words
  that one of them named: seven were shown false or contradictory, two lose nothing
  by the words that stand now, and one would have failed a right run. Each record
  has an intake row that holds the older words, what showed them false and what is
  lost.
- **Four records more, on the zone loop and on the warm start.** Three readers of
  three makers went through two lists of clauses that changes of December had
  turned. Six clauses stand again with a mark that the code does not keep
  them, and each comes back in the code with a cure for the fault that it was turned
  for. Six stand with the mark "turned without a ruling": no proof against them is
  on record, and the bracket says what the code does or what no case checks today.
  Six give way, each to the strongest words that a reader named, with the older
  words and the loss beside them; one of the six is narrower than today's words and
  carries a mark where the code falls short. Eight more places of the two lists give way as well, and their
  words come with a later change. Each clause with the second mark is
  ruled on again behind a run or gets its case back; until then no claim rests on
  the later words of one.
- **Two records on starts and on waiting reads.** Three readers of three makers
  ruled on ten older clauses in two sittings. Seven stand, and carry the mark that
  the code does not keep them: how long a start goes on with its fence behind a
  throttled write, how long it waits there, what it does at a slow table, when a
  retry's clock starts, when the purges of a full page are answered, how narrow a
  reply ring may be, and which writes of a start's fence count as throttled. All
  come back in the code, each with a cure for the fault that it was turned for. A third
  sitting let one more clause give way, that a GET bound to a read draws no answer:
  no build keeps it beside the rule by which a GET behind a stalled read ends
  complete. Two more give way to stronger
  words than today's: how many store calls a start spends, whose mark names both the
  older clause and the one thing that the ruling changes in it, and what a start
  checks of its reply ring, whose words come with a later change.
- **Six records on who may serve and on what an acknowledged INVALIDATE rests.**
  Three readers of three makers ruled on two older rules, and both stand. They
  come back in the code, each with a cure for the fault that it was turned for, and
  carry the mark that they are not kept: an owner answers a repeat of an acknowledged
  INVALIDATE with no page write only on its own coverage write, and a Report that
  gave no answer in time ends the owner's window at once. Two more older rules gave
  way at a second sitting, and the records keep their present words: in which builds a
  first start that was cut off is taken up, and how long the owner of a replaced
  volume can serve older bytes.
- **The step that ends a killed process's writes.** The first disable of the
  controller behind the kill is that step only where the start's proof or its first
  connect finds the controller enabled. Two places of the guarantees say so again. And
  a paragraph beside the row STOPPED-ENDS-LANDING of the assumptions says that the row
  speaks there of an attach that connects a controller, and of no other: the driver of a
  range that a holder lends connects none.
- **Three older clauses of three further records stay out,** by a reader of one
  maker and the agreement of two others. That the cases of
  `a-restart-misses-a-member-removed-inside-the-walk-of-its-checkpoint-s-pass-by-the-journal-s-remove-alone`
  test that an acknowledged invalidation holds across restarts: they run local
  removals and write no coverage page, so they never did. That the claim of
  `return-under-closed-admission-recovers-intact` rests on three premises: its
  fixture ends the old owner by dropping the device, so a deployment needs a fourth,
  NEW-EXCLUSION, which the record names now. Nothing is lost by these two. And that
  behind the refused load of
  `takeover-history-lying-read-loses-within-its-damage-set-or-refuses` the next start
  opens cold: the store can leave the clear uncommitted. That record says now what
  follows then, and a cold open at the very next start is no longer promised.

Reason: where the code does not keep a promise, the fault is the code's, and the
promise keeps its words with a mark beside them. A figure that a case shows false
is corrected, and the old figure stays named. The reasons on record for the first
four changes were pace, that a crash had to let a healthy device open again, and
that one bad unit held a whole cache. The first is no ground for a smaller
promise. The second is to be met by the writer of point 1, whose order leaves no
whole block behind the hole of an ordinary tear; no run shows that yet, and a
journal that stands keeps its form and its recovery. The third is the price that the decision of 2026-12-23 named
and took: no text calls a device healthy that cannot return a block it was asked
for. Points 5 and 6 had no reason but that the code did so.

What each costs: more write commands for point 1, and uploads that wait or are
refused sooner under slow writes for points 1, 2, 3 and 6. Nobody has measured
that yet. For point 4 one block that never reads again can keep a cache shut,
with every other object whole. No reading of a real failing disk stands behind
the count of tries. In the case's own fixture of 400 objects one unit listed 41.
A target that is missed for one of these is recorded as missed.

The restored rules hold from today, and each mark says where the builds that stand
fall short. As statements of what the product promises they supersede the entries of
2026-12-28 on the class of a suffix's first hole and on a tenure's second use of
a journal block and of a checkpoint slot; the decision of 31 December on short
removals of local drives, which did not name the loss of point 2; the entries of
2026-12-26, 2026-12-27 and 2026-12-28 on a data unit that is lost, as far as they
give a unit up; the entry of 2026-12-22 on a cold open behind a committed
fallback clear; and the decision of 2027-01-01 on a fill over a pending removal,
as far as it calls that fill right. Each of them stays as the account of what the
code does until its change lands.
