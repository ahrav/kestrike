# 2027-01-02. A record that states an `unsent` write earns no pass, and its attach must be one that cuts

The replay of `cell-writes` reads a record that states a write whose
`completed` line has the status `{"unsent": true}` to its end, and the gated
`check` gives the cycle no pass: it prints `ok` false with
`check:unsent-write` where no other fact fails. A line that states the status
for a write that the driver of its attach sends as one command refuses the
record.

This replaces three statements of the section "2027-01-02. What a completion
that states `unsent` is evidence of" in
[the entry on the kept hold](2027-01-01-0852-kept-hold-asked-of-every-write-ahead.md):
that a piece ahead of the write's last may hold any bytes, that a reading of
such a record can pass, and that the status stands for every write of more
than one piece. That section keeps its rule for the pieces, its counts and
its refusal for a write of one piece or less.

What holds, in `crates/kestrike/src/storage/device/spdk/hardware_tests/gated/`:

- The images stay as that section states them (`folded` of `reading.rs`).
  The write's last piece, which no part reached, is held to the image it
  stood as, so a loss there reads `check:completed-write`. Each piece ahead
  of it is read and judged by nothing.
- The verdict. `replay_within` of `reading.rs`, which the second start's
  reading, the check's own replay and the proof of a cut start all go
  through, states in its `Replay` whether a write of the record ended
  `unsent`. `Report::verdict`, the one composition of the check's codes,
  gives `check:unsent-write` as its last fact, whatever a later write settled
  over that write's range. A fact that fails ahead of it keeps its own code,
  and a result of the cell's check that fails keeps its own reason.
- The attach. `lined` of `reading.rs` takes the status only for a write that
  its attach's driver can have sent as more than one part, by the `kind`, the
  `command` and the `boundary` of the facts that attach's line states
  (`cuts_above`). The rule is the driver's own, of
  `crates/kestrike/src/storage/device/spdk/disk.rs`: it cuts a write over its
  kind's software part, which `AttachShape::write_part_bytes` gives the kind
  `hdd` alone, or above its largest command, which it admits for that kind
  alone, and each only where the namespace states no boundary. So the status
  stands for a write on an `hdd` attach with no boundary that is longer than
  65,536 bytes or than the largest command, whichever is less. Every other
  line of that status is none of the wrapper's.
- The counts stay, and the proof that a start was cut at its point's hold
  (`met` of `point.rs`) gives the answer that it gives for a failed `nvme`
  completion in that place.

Reason: a reading passes a medium only where some history that the record
admits gives it. The status states no count of the parts that went out and not
which of them the device failed (`PartEnd::Unsent` of
`crates/kestrike/src/storage/device/parts.rs`), so the record does not tell
which images a piece ahead of the last may hold. The landing rule is of each
command the driver issues (`crates/kestrike/src/storage/device/profile.rs`):
a part that went out as one qualified command left the old bytes or the new,
and a part that never went out left the old. A reader that opens those pieces
and goes on passes media that no history gives:

- A write of two pieces completes, and a second write of them goes out as two
  parts of one piece, of which the second is refused. Where the profile
  qualifies a write of that one piece, it holds the first write's bytes or
  the second's, and a third image there passed.
- A write of four pieces completes, and a second write of them goes out as two
  parts of two pieces, of which the second is refused. The third piece lies
  in the part that never went out, and the loss of the first write's bytes
  there passed.

A finer rule needs the range and the end of each part, which the status does
not state. Until a record states them, such a cycle reads as none and not as
good.

A write of two pieces on an `ebs` attach whose largest command is 262,144
bytes goes out as one command. A refusal of the only part is a refusal of the
submit and no completion, so that attach writes no `unsent` line, and a record
that states one was not written by the wrapper. The facts state neither the
queue's depth nor a shared lane, which decide whether an `hdd` attach does cut
a write above that count. There the record does not show whether a cut
happened: it is read, and earns no pass.

What stays whole: the rule that every pass rests on. Its words in the guide's
section on the reading, `EITHER-WHOLE` in the text of `reading.rs` and the
record `COMPLETED-READS-BACK` of `verification/obligations.json` keep every
byte. A failed `nvme` or `kernel` completion is judged as before: a qualified
write as one unit, and any other by its open pieces.

What a reader sees: before this unit a record with such a line did not replay,
the check read `check:reading`, and the refusal named no cause. No run passed
over such a write then, and none passes now. Where the attach can have cut the
write, the check reads the record to its end and names the cause. Where it
cannot, the record does not replay, as before.

What the rule does not show:

- A cycle whose owner saw one withheld part gets no pass, also where the
  medium is one that the device could have left. A count of the sent parts in
  the status, with each part's end, would let a reader judge such a write.
  That is a change of the product's status and no part of this unit.
- The simulated driver cuts a write by a part size of its own that its facts
  do not state. Its record replays only where its facts are those of an
  attach that cuts.
- The cases lay their records by hand, and one takes its record from the
  wrapper over the simulated driver. No exercise on a device stands behind
  the rule.
