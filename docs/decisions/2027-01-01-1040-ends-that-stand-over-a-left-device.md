# 2027-01-01. Behind a left device on a listed host, five ends of a single-volume run keep their status and the others turn to status 13

A `kestrike-owner run` of a single volume can end with a device left in reach of memory: its bring-up
returned its report, the release behind it shows no proven stop (`in_reach` of
`crates/kestrike-aws/src/bin/kestrike-owner/run/hold.rs`), the configuration lists the host as one that
may run with no IOMMU, and the start read no IOMMU that contains its devices (`DmaObserved::listed` of
`crates/kestrike/src/native/dma.rs`): on a host whose IOMMU contains them the process keeps its custody
and does not end, whatever the configuration lists. The arm of `left` in `run/start.rs` of that directory
then chooses the end of the run:

- An end that reads as orderly turns to `End::Left`, status 13: a stopped body (status 0), a deposal (5), a
  standby's wait (7) and a planned end (11).
- Five ends keep their own: a start that was refused (`End::Failed`, status 1), a rerun that is not planned
  (`End::Rerun`, 3), a hold (`End::Held`, 4), a fault (`End::Fault`, 6) and the end of a store cycle
  (`End::Cycle`, 9).

The status is that end's where every line of the run was written whole. Where one was not, status 8 takes
the place of 3, 4, 6 and 13, by the one rule for an unwritten line (`written` of `run/lines.rs`). The run's
last line names the body's own end in both forms, ahead of the words of reach. The case
`an_end_with_an_unproven_stop_leaves_its_files_and_the_mark_on_a_listed_host` of `run/tests.rs` holds a
row for each of the nine ends, and the first row of the table under
[An owner that prints no stop is shown of](../runbooks/failover/RB-hold-device.md#an-owner-that-prints-no-stop-is-shown-of)
holds the operator's account.

The four ends turn from commit `b4d3e528ead751927795ac460c993abb620d1751` on.

Reason: no status of an orderly end stands over a device that may still write memory. Such a run ended
with the status of its incarnation alone, so a stopped body gave status 0 under a last line that says
`a device is left in reach of memory`, and a reader of the status took the devices as proven stopped.
The five that stay, each for its own ground:

- Statuses 3, 4 and 6 name the labels `rerun`, `held` and `fault` in the starter's record, and the table
  of the statuses (`exited` of `run/exits.rs`) gives status 13 no label. Readers act on each of the
  three: the supervisor's fault latch on a served tenure's rerun with no plan, the host agent and the zone
  loop on a hold, an alarm and the rollout gate on a fault. Behind 13 the record would hold none.
- Status 9 asks the operator's reset ahead of the next start, and the supervisor starts no child
  behind it.
- Status 1 is the start that was refused: no body that returned ends so.

What still differs behind status 13 for the four ends that turn, each in `Core::end` of
`crates/kestrike/src/host/supervise.rs`, stands below. Nothing is built for it here. Three things are
told apart in it: the end of the body, which the run's line names; the end that the child reports, its
exit status; and what the core receives, a label and a planned bit that the starter reads from that
status (`exited` of `run/exits.rs`), with whether a status of a served tenure of that child reached the
core (`Core::note`, over `Status::served` of `crates/kestrike/src/host/link.rs`). The differences of the
streak, the carry, the backoff and the next start hold while the core holds the child as running
(`State::Running`): behind a forwarded stop request the core
exits at the child's end and starts no child, whatever the status (`State::Stopping`). What the record
holds differs behind a forwarded stop request too. Status 8 gives the
core what status 13 gives it, no label and no planned bit.

- A planned end of a run of 50 s or longer gets a backoff of zero from the core, and any planned end sets
  the streak of short runs to zero. Status 13 in its place gets the backoff of the streak, and sets the
  streak to zero only behind a child of which the core received a status of a served tenure or that ran
  past the restart grace. So the wait that the core owes can be longer behind a run under 50 s as well.
- In the place of a stop or a deposal, from a child of which the core received no status of a served
  tenure, a settled takeover carry turns unknown, and the next start's `--takeover` word reads
  `unsettled`.
- The record's `end` line holds no label in the place of `stopped`, of `deposed` and of a planned end's
  `rerun`. The next start's `--ended` word reads `none` in their place, or `takeover` where the core
  holds a takeover carry. A standby's wait names no label under status 7 either.

This narrows five entries of `docs/DECISIONS.md` and changes no word of them. The case is the same in
each: a planned end, a standby's wait, a stop or a deposal of a single volume whose bring-up returned its
report, over a device left in reach of memory on a listed host. From the commit above such an end gives
status 13 where every line of the run was written whole and status 8 otherwise, with no label and no
planned bit. Three guarantees are gone for it:

- To the supervisor: the planned bit of a planned end, and with it the streak's zero by the plan and the
  backoff of zero behind a run of 50 s or longer.
- To the operator: the status of the waiting role behind a standby's run, and the act that this status
  names.
- To the operator and to the supervisor: the label of the end, `stopped`, `deposed` or `rerun`, in the
  record's `end` line and in the next start's `--ended` word, and a settled takeover carry behind a stop
  or a deposal of a child of which the core received no status of a served tenure.

What somebody who relied on each entry gets now:

- The entry of 2026-12-26 that opens "A planned end of a serving tenure resets the supervisor's backoff
  streak, and the owner binary names it by an exit status of its own, 11": such a planned end is named
  by status 13, or by 8, and not by 11. While the core holds the child as running it gets no planned
  bit, so it sets the streak to zero only where a status of a served tenure of that child reached it or
  the child ran past the restart grace, and the record's `end` line holds no label `rerun`.
- The entry of 2026-12-27 that opens "The supervisor's core sets its backoff streak to zero behind the
  end of a run that stood longer than the restart grace", in its sentence "A planned end and the end of
  an incarnation that published a status of a served tenure set it to zero as before.": the core's rule
  stands for each planned end that is reported to it, and such a planned end is not reported as one.
  While the core holds the child as running, the streak goes to zero on a received status of a served
  tenure or on the grace, and otherwise the end counts.
- The entry of 2026-12-28 that opens "The supervisor's core sets a backoff of zero behind a planned end
  of a child": behind such a planned end of a child that ran as long as that entry's bound
  (`ROLL_LEAST_US`), while the core holds the child as running, the core sets the backoff of the streak,
  the first backoff at the least, and not zero.
- The entry of 2026-12-25 that opens "The lab build's `run` runs no standby's wait: a host the records
  name standby ends its run at the wait's first view period, with status 7": such a standby's run ends
  with status 13, or with 8, and not with 7. Somebody who read the waiting role from the status reads it
  from the run's line, which names the standby ahead of the words of reach, where that line is whole.
  The core receives what status 7 gives it, no label and no planned bit.
- The entry of 2026-12-29 that opens "An ENA function that a start put to work counts as stopped only
  behind its own reset, read back", in its sentence "Inside the incarnation's stop, at a deadline and
  behind an unwind the end's status is 13, which gives the supervisor no label, as a signal's end gives
  none.": the sentence names three ends with status 13 and does not say that no other end has it. From
  the commit above status 13 is also the end of such a stop, deposal, standby's wait and planned end.
  Somebody who relied on status 0 or 5, or on the label `stopped` or `deposed`, behind a body that
  returned stopped or deposed gets status 13, or 8, and no label.
