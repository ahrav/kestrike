# 2027-01-01. The replay holds a kept hold with no point to every write stated ahead of it

The replay of `cell-writes` refuses a record whose last line states the hold
of a kept write whose selection is preempted or ineligible. Two things
refuse it. One is a `write` line, ahead of the hold's line, that the hold's
state names ahead of the held write, whatever came of that write: a
`completed` line, a `refused` line or no terminal. The other is a held write
that the hold passes on behind the writes ahead that a driver took: a header
that does not start below the last payload write taken ahead of it, a suffix
block behind no payload write taken ahead of it, or a write of another shape
than the state's. `refuted` of
`crates/kestrike/src/storage/device/spdk/hardware_tests/gated/hold.rs`
holds the rule, and `preempted` of `gated/reading.rs` hands it every write
that the record states ahead of the hold, each with what the record states
came of it. Until now only a write with a `completed` line refused a hold.
The rule first covered the five states that keep their write in a record that
no point armed: `activation-write`, `root-slot-write`, `segment-write`,
`header-write` and `suffix-write`. The section of 2027-01-02 on the selection,
below, holds a landed hold and a point's hold to it as well.

Reason: the wrapper asks its hold at a write's submit, ahead of the write's
line and of the driver (`HoldAt::submit_write` calls `held` before
`stated`), and refuses a list of the held shape with no line. A kept write
takes no line, and its hold latches the record. So while such a hold is
armed, no write that its state names has a line ahead of the hold's line.
The wrapper's hold counts a write from the driver's acceptance of its submit
(`HoldAt::passed_on`). Ahead of a kept hold's line, a write with no terminal
is such a write: a driver's refusal has its line just behind the write's, a
line that does not sync latches the record, which then takes no hold's line,
and a submit that unwinds voids the arming, whose write passes on behind an
`unheld` line. A record that states otherwise was not written by the
wrapper, and a reader that took it could give a verdict on a cycle whose
hold the record does not show.

What a reader sees: each judgment that reads the record through
`reading::record` takes it through the replay: the second start's reading,
the gated `check`, and the judgment of a point's record. `standing` and
`pointing` of `gated/hold.rs` read the header and the `armed` line and
replay nothing. For such a record the second start's reading states no
record and no unit. The gated `check` reads `check:reading` where the cell's
own check exited 0 with a result whose `ok` is true and the check runs under
the record's instant. A cell's exit other than 0 is the check's exit unless
the witness refused the cycle, and a result whose `ok` is false keeps its
own cause. The check exits 0 where it wrote all of its lines, and the
result's `ok` then tells a pass from a printed failure. The refusal names
its cause: the hold's write is not the first its state names, and then, for
a held write that lies where its state names its write, either that a hold
that keeps its write takes a write its state names ahead of that write's
line, or that it passes the held write on. No command of the cell writes
such a record.

Choices that the rule leaves open, and what was chosen:

- The three fill states are held to the rule with the two states of the
  open. `Hold::takes` runs at the submit for each of them, so the same
  reasoning holds: a kept segment's hold takes the tenure's first payload
  write, a kept header's the first payload write below the payload write
  before it, and a kept suffix block's the first unit of the delta region
  behind a payload write.
- Ahead of a kept hold with no point, a write with no terminal counts among
  the writes a driver took, and a refused write does not. This replaces the
  first form of this rule, under which a write counted only with its
  `completed` line: that form took a record in which a write with no
  terminal stood ahead of a refused write that the hold had taken behind
  it, and one whose held header or suffix block no write ahead made the
  state's. The payload write ahead of a held header or suffix block need
  not have a `completed` line.
- The count of `completed` lines of a piece, the fold of the pieces and the
  count of publications read a write with no terminal as before.
- A hold that lands its write and a record that a point armed first kept
  their rules: a landed hold in a record with no point was asked of the
  writes with a `completed` line alone, and a point's record left a refused
  write out ahead of its count. The section of 2027-01-02 on the selection
  replaces this choice.

What the rule does not show:

- The cases lay their records by hand, and one case takes its records from
  the wrapper over the simulated driver. No exercise on a device stands
  behind the rule.

## 2027-01-02. What a completion that states `unsent` is evidence of

The reader of `cell-writes` takes a `completed` line whose status is
`{"unsent": true}`. The status states that the driver sent a prefix of the
write's parts and withheld the rest (`PartEnd::Unsent` of
`crates/kestrike/src/storage/device/parts.rs`). It states no extent: not how
many parts were sent, and not whether the device failed one of them, since the
driver gives `unsent` whatever status a sent part posted. `lined` and `folded`
of `gated/reading.rs` take from the line what that leaves certain:

- The write's last piece stands as it stood. The driver sends the parts in
  order from the write's start, each part but the last is a whole number of
  pieces, and the driver stops at the first part that it or the device
  refuses. So the last part was never sent and begins at a piece's first
  byte: no part of the write reached the write's last piece. That piece keeps
  its settled image, the unresolved writes over it and its bytes under no
  digest, and the write adds the count of bytes it names there and nothing
  else. A reading holds the piece to what it stood as, and the write's own
  image is none the piece may read as.
- Each piece ahead of the last is opened, as a piece of a write that the
  device failed and the profile does not qualify is: the device may have
  taken the piece's part and failed it, and such a write may leave any bytes
  until a successful completion. This holds whatever the write's line states
  as `qualified`. The profile qualifies a length up to the device's unit,
  which fits one command of the device, and the driver of an `hdd` attach
  can cut a write above 65,536 bytes all the same. A write that went out as
  more than one command lands by no rule of one.
- The counts stay: the write is one a driver took and its completion is a
  failed one, among the writes ahead of a hold and among the publications
  ahead of a point's hold. No rule is laid on the write as a whole.
- A write of one piece or less has no such status. It goes out as one part,
  which the driver sends or refuses, so a line that states `unsent` for it is
  none the wrapper wrote, and the record does not replay.

Reason: this unit's first form read the status as a failed completion of the
whole write and opened every piece the write names. A write of several parts
whose last part the driver never sent then took the settled image away from a
piece that no part of it can have touched, and a completed write that the
device had lost there passed unseen. The rule turns two other readings of the
line away as well: one that admits the write's own image at its last piece,
which no part carried, and one that holds a qualified write to one unit, which
fails the part that landed ahead of the part that was never sent.

What the rule does not show: under a piece ahead of the last, an earlier
completed write that the device lost is not seen, as it is not seen under a
write that the device failed. A record that stated how many parts were sent
would close that. Such a field is a change of the product's status and no part
of this unit. The cases lay their records by hand, and one takes its record
from the wrapper over the simulated driver; no exercise on a device stands
behind the rule.

## 2027-01-02. Every hold is asked at each submit, a landed hold and a point's among them

The replay asks its hold of each write that the record states ahead of the
held one, whatever came of that write, for a hold that lands its write and for
a point's hold as for a kept hold with no point. It counts each write that a
driver took, with a `completed` line or with no terminal. And it holds a
landed hold to take its own write behind those writes, as it holds a kept one.
This replaces the fourth choice of the first section, under which a landed
hold with no point was asked of the writes with a `completed` line alone and a
point's record left a refused write out ahead of its count. `refuted` of
`gated/hold.rs` holds the rule for a record with no point and `publications`
for a point's.

Reason: the wrapper's hold is one function for both kinds of hold
(`HoldAt::held`). It is asked at each write's submit, ahead of the write's
line and of the driver, and it counts a write once the driver took the submit
(`HoldAt::passed_on`). A write that the hold takes is kept, and has no line,
or lands: a refusal of it then ends the arming, and until its completion the
hold takes no other write. So no run of the wrapper leaves a line of a write
that the hold's state names ahead of the held write's line, with a `refused`
line, with no terminal or with a `completed` line. The first form took two
such records: a landed segment behind a refused payload write, which the hold
had taken at that write's submit, and a point's kept segment behind a refused
payload write behind its publication. A reader that took them could credit a
hold that the record does not show.

Ahead of a hold's write a write with no terminal is one a driver took, for a
landed hold as for a kept one, by the reasons the first section gives. With
the completed writes alone as the hold's state, the other root slot's hold
would be asked of a refused write by the width of a first slot that was not
the first a driver took, and a landed header below a fill with no terminal
would read as one behind no fill.

What a reader sees: the refusal names its cause. A write ahead of a landed
hold that the state names refuses the record with the words that such a hold
takes the write at its submit, or, where the write has a `completed` line,
with the words the replay had for it before. A landed hold's own write that
its state does not name behind the writes ahead refuses the record with the
words that such a hold takes no such write. A point's record keeps its one
reason.

The line `armed` needs no rule of its own. It is the record's first line
behind its header and stands ahead of the first attach's line, a write's line
names an attach's line ahead of it, and the replay refuses an `armed` line at
another place. So no write is stated ahead of the arming, and the replay's
hold is asked of the writes that the wrapper's hold was asked of.

What the rule does not show:

- Under an invalidation's point the replay does not ask its hold of the blocks
  ahead: that hold passes a block on that carries no removal, and the record
  does not state what a block carried.
- Most cases lay their records by hand, and some take theirs from the wrapper
  over the simulated driver. No exercise on a device stands behind the rule.

## 2027-01-02. A record of one attach states no hold over a write with no terminal

The replay refuses a record of one attach whose last line states a hold, kept
or landed, where a write stated ahead of the held write has no terminal and
shares a byte with the held range. The rule stands beside the selection in
`replay_within` of `gated/reading.rs`, for a record with no point and for a
point's.

Reason: the wrapper ends its arming, behind an `unheld` line, where an earlier
write over the range of the write its hold takes is still with a driver
(`HoldAt::held`), and a driver lets go of a write only by its refusal, its
completion or its proven stop. A record of one attach is one driver's. That
driver read the range at the hold, so it had not stopped, and a write of its
with no terminal was still with it. The first form asked what each write ahead
was and not where it lay: a write of the units 7 and 8 with no terminal ahead
of a kept hold at unit 8 replayed, where the wrapper's own answer to that
submit is an `unheld` line, and a trip record beside that record would have
been read as the cycle's held unit.

With more than one attach the rule is not asked. A proven stop lets go of a
driver's writes with no completion's line, and the record has no line for a
stop, so a write with no terminal of an earlier driver may lie under a hold
that a later driver made.

What the rule does not show:

- In a record of more than one attach, a hold over a write with no terminal
  that its own driver still held is not refused: the record does not state
  which driver stopped.
- A write ahead whose `completed` line stands behind a landed hold's write's
  line was with its driver at that write's submit too. The rule asks for a
  write with no terminal in the whole record and does not refuse that one.
- The cases take the records' lines ahead of the hold from the wrapper over
  the simulated driver, and lay the lines of the two holds that the wrapper
  does not make by hand. No exercise on a device stands behind the rule.
