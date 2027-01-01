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
The rule covers the five states that keep their write in a record that no
point armed: `activation-write`, `root-slot-write`, `segment-write`,
`header-write` and `suffix-write`.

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
- A hold that lands its write and a record that a point armed keep their
  rules. A landed hold in a record with no point is asked of the writes with
  a `completed` line alone. A point's record is held by `publications`,
  which counts each write that has no `refused` line, with a `completed`
  line or with none, and takes a publication only by its block's whole
  completion.

What the rule does not show:

- A refused or unterminated write that the state names ahead of a landed
  hold with no point still refuses nothing, and a landed hold's write is
  not asked what the writes ahead make of it.
- The replay does not ask whether a write with no terminal overlaps a held
  write's range; the wrapper's hold ends its arming where an overlapping
  write is still with a driver.
- The cases lay their records by hand, and one case takes its records from
  the wrapper over the simulated driver. No exercise on a device stands
  behind the rule.
