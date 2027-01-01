# 2027-01-01. The replay holds a kept hold with no point to every write stated ahead of it

The replay of `cell-writes` refuses a record whose last line states the hold
of a kept write behind a `write` line that the hold's state names ahead of
the held write, whatever came of that write: a `completed` line, a `refused`
line or no terminal. `refuted` of
`crates/kestrike/src/storage/device/spdk/hardware_tests/gated/hold.rs`
holds the rule, and `preempted` of `gated/reading.rs` hands it every write
that the record states ahead of the hold. Until now only a write with a
`completed` line refused a hold. The rule covers the five states that keep
their write in a record that no point armed: `activation-write`,
`root-slot-write`, `segment-write`, `header-write` and `suffix-write`.

Reason: the wrapper asks its hold at a write's submit, ahead of the write's
line and of the driver (`HoldAt::submit_write` calls `held` before
`stated`), and refuses a list of the held shape with no line. A kept write
takes no line, and its hold latches the record. So while such a hold is
armed, no write that its state names has a line ahead of the hold's line.
A record that states one was not written by the wrapper, and a reader that
took it could give a verdict on a cycle whose hold the record does not
show.

What a reader sees: each reader of the record takes it through the replay.
For such a record the second start's reading states no record and no unit,
and the gated `check` reads `check:reading`. The refusal names the cause:
the hold's write is not the first its state names, since a write stated
ahead of it is one the state names and a hold that keeps its write takes
such a write ahead of its line. No command of the cell writes such a
record.

Three choices that the rule leaves open, and what was chosen:

- The three fill states are held to the rule with the two states of the
  open. `Hold::takes` runs at the submit for each of them, so the same
  reasoning holds: a kept segment's hold takes the tenure's first payload
  write, a kept header's the first payload write below the payload write
  before it, and a kept suffix block's the first unit of the delta region
  behind a payload write.
- A write counts among the writes a driver took only with its `completed`
  line, as before. The replay's hold so counts a part of the writes that
  the wrapper's hold counted. Where it would take a write stated ahead, the
  wrapper's hold had taken that write or one ahead of it, so the rule
  refuses no record that the wrapper wrote. Limit: under `header-write` and
  `suffix-write` the payload write that makes a later write the state's
  must have a `completed` line. A record in which that payload write has no
  terminal still replays.
- A hold that lands its write and a record that a point armed keep their
  rules. A landed hold is asked of the writes with a `completed` line
  alone, and a point's record is held by `publications`. Limit: a refused
  or unterminated write that the state names ahead of a landed hold still
  refuses nothing.
