# 2027-01-02. The replay takes a hold only where the wrapper could have written it in that minute

The replay of `cell-writes` refuses a record whose last line states a hold
that the wrapper cannot have written at that hold's minute, in three more
forms than before. `replay_within` of
`crates/kestrike/src/storage/device/spdk/hardware_tests/gated/reading.rs`
holds the three.

- **An earlier write over the held range that was with a driver at the
  hold.** The hold, kept or landed, is refused where a write stated ahead of
  the held write shares a byte with the held range and
  - its `completed` line stands behind the held write's line, whatever the
    count of attaches; or
  - it has no terminal and names the attach of the hold. That is the held
    write's attach for a landed hold, and the record's one attach for a kept
    hold, whose write has no line. The replay reads the attach that each
    write's line names for this.
- **A hold's line that is not the header's hold.** The line's instant is the
  header's, and its `kept` is what that instant states. The replay asks this
  ahead of any use of the hold.
- **An arming's line that names no state of its kind.** An `armed` line with
  no `behind` names a state of the instant's word, and one with `behind` a
  point's state.

This replaces two limits that the section "2027-01-02. A record of one attach
states no hold over a write with no terminal" of
[the entry on the kept hold](2027-01-01-0852-kept-hold-asked-of-every-write-ahead.md)
stated: that the rule was not asked in a record of more than one attach, and
that a write whose `completed` line stands behind a landed hold's write's line
was not refused. That section keeps its rule for a record of one attach and
its reason.

Reason: the wrapper ends its arming, behind an `unheld` line, where an earlier
write over the range of the write its hold takes is still with a driver
(`HoldAt::held` of `gated/hold.rs`). A driver lets go of a write by its
refusal, by its completion, whose line the wrapper states ahead of handing it
on, or by its proven stop, behind which it takes no write and reports no
completion (I6 of `Disk`). So the record itself shows a write that was with a
driver at the hold. A completion's line behind the held write's line shows it,
since no stop leaves a completion. A write with no terminal under the attach
of the hold shows it, since the driver that took the held write had not
stopped. The rule it replaces asked the end of the record and the count of
attaches, and took two records that no run of the wrapper leaves:

- under `header-landed`, a payload write at unit 36, a payload write at unit
  40 that completes, a second write at unit 36 that the hold lands, and the
  completion of the first write behind that second write's line. The replay
  took the first write's digest as what the range held at the hold;
- the same first write with no terminal, under the held write's own attach,
  behind an attach that passed nothing on.

A hold's line whose `kept` was false under a state that keeps its write had
the replay take a write's line for the held write and then hold it to the
kept state's rule. The wrapper states the header's instant and that instant's
`kept` in every hold's line (`HoldAt::tripped`), and arms an instant with no
`behind` and a point with one (`Writes::regioned`), so a line that states
another is none of its lines.

What a reader sees: each of these records does not replay. The second start's
reading states no record and no unit, and the gated `check` reads
`check:reading`. The refusal names its cause. The control of a first driver
that stops and a second that attaches and holds still replays.

What the rule does not show:

- Behind a second attach the record does not say which driver made a kept
  hold, or whether the first driver stopped. The overlap of a kept hold with a
  write that has no terminal is not proven there, and such a record replays.
- A write with no terminal under another attach than a landed hold's write's
  is not refused: the record states no stop, and a stop of that driver lets go
  of the write with no line.
- The cases lay their records by hand, and one takes its lines from the
  wrapper over the simulated driver. No exercise on a device stands behind the
  rule.
