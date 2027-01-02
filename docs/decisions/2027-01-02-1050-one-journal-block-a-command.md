# 2027-01-02. An owner sends one journal block a write command, each behind the durable end of the one ahead

On every kind of device, and under every stated rate, one write command of a
tenure's journal carries one block of 4 KiB. The log hands out the next block
once the write of the one ahead has ended durably (BLOCK-A-COMMAND in
`crates/kestrike/src/storage/recovery/suffix.rs`). A block whose write failed
goes again ahead of every later one, with the same bytes. The command of several
blocks is gone with everything that only it needed: its length by the kind and
the stated rates, the wait for more blocks, the join of the aged open block, and
the room that a pass left for it.

**Reason.** Commands of several blocks had loosened two promises. A crash can
tear such a command, so a whole block behind a lost one showed no damage there,
and a start took the lost block for an ordinary tail. It then dropped the whole
removals behind it, and an object that had been put out could come back. With
one block a command a whole block shows that every block below it was written.
So a lost block with a later whole block of the same journal behind it is damage,
each removal that decodes whole takes its entry out, and a start behind an
ordinary crash still opens by itself.

**What the change costs.** A journal carries one block for each write that its
device ends, and no more.

- The plan counts 3,300 blocks a second on `ebs`, 4,800 on `nvme` and 500 on
  `hdd` (`AttachShape::journal_blocks`).
- Five loads of simulated cases are not kept. [The sizing
  page](../sizing.md#loads-that-one-block-a-command-does-not-keep) names each
  with its case, which stays in the tree with its load and its assertions,
  ignored with its reason. A case at a rate that is kept stands beside each.
- Above its rate an upload waits for the journal's room ahead of its grant, and
  one whose wait ends first is refused, unacknowledged.

Cost was weighed and was no ground against the promise. Two rulings of the day,
each by three judges of three makers, hold this for the rotating disk and for the
local drive: where both cannot be kept, the load gives way and the removal does
not.

**The queue.** An upload enters the log with room for the widest record alone.

- On `nvme` the queue holds 7 blocks, so one sealed block goes ahead of an
  upload's own. Its record is on the drive within the flush interval and two writes
  while a write takes no longer than that interval. With 8 blocks a record split
  over two blocks could wait for four writes.
- On `ebs` and `hdd` it holds 8. With 7 a wave of uploads whose room comes in one
  moment meets a turn that grants none of them
  (`host::plan::tests::ahead::uploads_whose_room_comes_at_once_are_granted_32_a_turn_and_each_is_published`).
- Behind a late write the queue of an `nvme` owner lengthens (LATE-WRITE). A
  write that is out for twice its usual time lends one block, and one more for
  each further usual time, up to 128 in all. Each block written behind it takes
  half a block back. The usual time is the one at which the plan counts a drive,
  208 microseconds. So one write of 5 or of 20 ms refuses no fill, and behind it a
  power cut can take up to 128 blocks. The gathered blocks leave one by one, so that
  time is some milliseconds longer than it was. In a spell in which every write is
  late the queue stands at 128, as it did.

**The rotating disk.** The open block gathers records for up to 215 ms, since
each journal write is a visit to another place. It goes sooner once it is full,
and where the Headroom stage waits for a slot whose record it holds.

**New volumes.** A new volume's delta region follows the journal's rate. An `ebs`
volume that states both rates now takes a longer region from about 2,000,000 keys
on, where it took one from about 125,000 on. A volume that stands keeps its region
by its record. At the most keys that the absent `engine_bytes` admits, a new volume
with both rates admits some 60 keys fewer, since a shorter region leaves the
payload more units to charge.

**The fence.** The rule is version 8 of the family `SuffixRun` in the format set.
It is a rule of the writer and no new form of a record. A zone crosses it in two
waves. The first build sends one block a command, reads versions 0 to 8 and
writes up to 7. The second writes 8 alone, and the deploy gate refuses it beside
every build that can send several blocks, in both directions. A journal that such a
build wrote keeps the recovery that it has, and the two promises hold for a shard
once its checkpoint was published and read back behind its first tenure under the
second build.

**What this replaces**, of the entry of 2026-12-30 in
[Decisions](../DECISIONS.md) on the journal blocks that one write command
carries: the points "Journal blocks a command" and "Reason of the counts", and
what "What this replaces" there says of them. Of 2026-12-28 there: the entries
on up to 64 blocks in one journal command, on a rotating disk's journal command
and on `Family::SuffixRun`. The classes of a suffix's first hole stay as they
are, for the journals that earlier builds wrote.

**Rejected.**

- A larger block under one checksum on the rotating disk. It loses more with one
  block, and it is a new form on the medium that every reader has to learn.
- The later blocks of a command first. A start would still read a torn command, and
  it needs two visits of the disk.
- A queue of 128 blocks at all times on `nvme`. Under plain load an upload could
  then wait for 120 writes behind its acknowledgement.
- A condition beside the sentence on two writes. The queue gives way and not the
  sentence.

**Limits.** No device ran for this change. The cases run over the simulated device
and, for each crash of a small journal, over an enumeration that judges by a rule
of its own. No model holds the sentence that the first lost block is damage: the
enumeration alone carries it.
