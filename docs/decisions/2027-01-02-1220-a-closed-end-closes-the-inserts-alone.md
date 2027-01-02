# 2027-01-02. A warm load reads the blocks at and above a closed end for their removals alone

A suffix that a later suffix of another session follows in the stored
ancestry is closed at its certified end (CLOSED-TAIL in
`crates/kestrike/src/storage/recovery/delta_replay.rs`). The replay applies
its records in full below that end alone, as before. It now also reads the
blocks from that end to the suffix's recorded end, each once. Of a block
there that passes its checks, each whole REMOVE and the removing half of each
whole REPLACE excludes the identity it names, at that load and at every
later one. No INSERT, no inserting half of a REPLACE and no MOVE of such a
block applies at any load. A block there that fails a check, that stands
under the other block-write encoding or that no read returns is the suffix's
unwritten end, as before: it holds no load, is no damage, stands in no count
of unread, disputed or missed blocks, takes no second read and bars no drop
of a checkpoint. The stop at the end keeps its cause, `BlockHole::Closed`,
and its row `suffix-closed` of the corruption table of
`crates/kestrike/src/storage/recovery/mod.rs`. A load that opened before
this change opens.

This replaces sentences of four entries of [Decisions](../DECISIONS.md),
which keep their bytes.

- The entry of 2026-12-24 that opens "A warm load reads a suffix that a
  later suffix of another session follows". It says that the records of
  such a suffix at or above that end apply at no later start, and that the
  reader issues no command over a block at or above the end. Both hold now
  for the inserts alone: the reader asks once for each block there, in
  commands that hold no block below the end, and the removals count. It says
  that an acknowledged REPLACE and an eviction's REMOVE whose record stands
  only in such a block stay out at every later start, that the replaced key
  answers with its earlier publication and that the evicted entry stays
  eligible. A start that reads the block whole now takes the old entry out:
  the replaced key answers `Missing`, and the evicted entry stays out. It
  says that the coverage page is the one holder of an acknowledged
  INVALIDATE there. The page still holds it, and the REMOVE counts beside
  it where its block reads whole. Its reason ends "every later start keeps
  what that load kept": a later start keeps what that load kept less the
  entries that a whole removal above the end names. Its sentence on the
  `Units` refusal of a covered entry stands, since the conversion omits
  that entry as before.
- The entry of 2026-12-24 that opens "A zone runs no build without the
  closed-end rule from its first deploy on". It names a case in which an
  evicted entry whose REMOVE stands at or above a closed end is restored
  under a wider reading and refuses `Units`. Where that block reads whole
  the entry is out under every reading and the load opens; the case now
  states that, as
  `an_evicted_entry_whose_removal_stands_in_a_closed_block_stays_out_under_a_wider_reading_and_the_load_opens`
  of `crates/kestrike/src/storage/volume/suffix_entry_cap_tests.rs`.
- The entry of 2026-12-26 that opens "The entry of 2026-12-24 that opens
  'A block of an earlier suffix that fails its header or chunk check alike
  on both reads'". It says that a replay reads no block at or above the
  certified end of a followed suffix. The replay reads them; the two holds
  that the entry names are still not given there.
- The entry of 2026-12-24, amended 2026-12-26 and 2026-12-27, that opens
  "Whole-load refusal is the accepted bound of a damaged journal history".
  It says that a block at or above such an end is read by no load. It is
  read once; it still holds no start, is no damage, bars no drop and takes
  no second read.

The entry of 2026-12-21 under "Recovery" that opens "An unreadable block of
an earlier suffix that a later suffix follows never opens warm" stays
narrowed as the entry of 2026-12-24 narrowed it: a block at or above a
closed end that no read returns holds no load. While its read fails, the
load counts nothing of it, so a key whose replacement stands in it can
answer its earlier publication for as long as the read fails, and misses
from the first start that reads the block whole. One road keeps the earlier
publication past that: a start that served it publishes a checkpoint of it,
and the next start loads from a cut above the block, as the third item of
the open roads below states.

What is kept. An INSERT at or above a closed end applies nowhere, whenever
its block reached the medium. A removal names one incarnation's identity,
so a block of a deposed owner that lands behind its successor's load takes
out the entry that the owner held and that the successor served, whose key
then misses, and never an entry that the successor or a later tenure wrote,
also one of the same key in the same slot and unit. A record whose first
part stands at or above the end of one suffix and whose rest lies in no
block of that suffix counts for nothing. The certificate of a suffix does
not move by what a load reads above its end.

Reason: an acknowledged replacement and an acknowledged eviction were
undone. A successor that read the owner's last block wrong twice took it
for the unwritten end and certified the suffix below it. Each later start
then passed over the block, though it stood whole, and the key answered the
publication before the acknowledged one. For a cache a miss is a right
answer there and an older publication is not.

The reads. A start now issues read commands over the recorded range of each
closed suffix above its certified end, a reserved range that was never
written among them, each block once. The replay's bound, the reader's
memory estimate and the decode's count of pending blocks hold those blocks.
The ranges that a replay reads lie apart above the cut, and a tenure
reserves no block past the region's length above the record's floor, so a
chain's charge stays within the charge of a full region, which is what a
plan budgets a start for
(`a_chain_s_blocks_with_those_above_each_closed_end_fit_one_region_at_262_144_blocks`
of `crates/kestrike/src/storage/recovery/held_tests.rs`). No device ran, and
the time of the added reads on a device is unmeasured.

What stays open, each named by a case or a sentence of the cases' files.

- A block at or above a closed end whose one read fails or returns wrong
  bytes counts for nothing at that start and is not read again in it. A
  failed command takes each block it covers with it.
- A block there that stands under the other block-write encoding counts as
  unwritten.
- A start that served the older entry and published a checkpoint of it
  carries that entry past the block: once the record's cut stands above the
  block, no load reads it. The successor that misread the block can do so,
  and so can a later start whose one read of the block failed
  (`a_cut_past_a_closed_suffix_leaves_its_blocks_unread_and_its_removal_uncounted`
  of `crates/kestrike/src/storage/recovery/delta_replay_tests.rs`, and the
  two cases of a misread block in
  `crates/kestrike/src/host/duties_unreadable_tail_tests.rs`).
- An entry that an INSERT alone brought in over an older entry of its key,
  with no REPLACE, supersedes that entry only while it stands: a removal
  above a closed end that takes the newer entry out leaves the older one
  eligible, as a removal below an end does
  (`an_entry_that_a_removal_above_a_closed_end_takes_out_supersedes_nothing`
  of the same file).
- A last block that was written and acknowledged and that never reads whole
  again is the loss of the unflushed tail, as before: while no start reads
  the block whole, a key whose replacement stands in it answers its older
  publication at each start.

When the history arises. A running owner certifies its durable end at each
step period (`Duties::step` of `crates/kestrike/src/host/duties.rs` and
`step_bounded` of `crates/kestrike/src/storage/checkpoint.rs`), and a block
below a certified end that reads wrong is damage, which holds the load. So
the history is open from a block's landing until that step's write, and for
good where the owner goes ahead of that write.

The loss row of the unflushed tail of a suffix in
`docs/durability-guarantees.md`, in three forms.

- On 17 December 2026, at the commit
  `ad7659bac3340c79d2a56c0818ed5ca483625542`: "A suffix block that an
  inheriting tenure's load misread and took for the tail is one that a later
  load can read, with the removals and inserts it holds".
- Behind the closed-end rule, at the commit
  `195b640307f069c5a085bd1bc4d6bdbc5259f811` of 24 December 2026: "Once a
  suffix of another session follows the block's suffix in the record, that
  suffix is closed at its certified end: the replay reads it below that end
  alone, at that load and at every later one, whether a block at or above
  the end reads whole, fails a check or cannot be read." And: "An
  acknowledged fill, REPLACE or eviction's REMOVE that such a load left out
  at or above the end therefore stays out at every later start: the filled
  key answers missing, the replaced key answers with its earlier publication
  where the rows of the cut or a whole INSERT below the end name it, and the
  evicted entry stays eligible."
- Behind this change the row says that the replay applies the suffix's
  records in full below that end alone and reads each block from the end to
  the suffix's recorded end once, for its removals alone; that a later start
  does not replay a fill left out at or above the end; that a REPLACE or an
  eviction's REMOVE left out there counts at each later start that reads its
  block whole, so the replaced key answers `Missing` and the evicted entry
  stays out; and that the replaced key can still answer its earlier
  publication at the inheriting tenure itself, at a later start whose one
  read of the block fails or returns wrong bytes, and behind a tenure that
  published a checkpoint of the older entry. The row keeps each loss that
  can still happen.

The model. `quint/suffix.qnt` keeps its rule `ClosedEndExact`, under which a
later load takes from a closed suffix what the load that established the end
took. The code leaves that rule above a closed end in two of the recorded
traces, `removedAgain` and `landBeforeRaise`, where it installs the model's
entries less the one that a whole REMOVE names
(`crates/kestrike/src/storage/volume/suffix_chain_replay_tests.rs`). The
model takes the new rule in a change of its own.

Builds of two kinds. A build without this change, started behind one with
it, reads a closed suffix below its end alone and answers the older
publication again. `docs/runbooks/failover/RB-rollback.md` holds a zone to
builds with the closed-end rule by a stop of step 1, and its text now names
this rule beside it.

The basis is a `simulation result` on the simulated device and the store
double: the cases of `crates/kestrike/src/storage/volume/suffix_closed_end_tests.rs`,
of `crates/kestrike/src/storage/recovery/delta_replay_tests.rs` and of the
takeover histories that the obligation record
`a-replay-reads-a-followed-suffix-only-below-its-certified-end` of
`verification/obligations.json` names, whose id keeps its name.
