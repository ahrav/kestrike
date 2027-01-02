# 2027-01-01. Behind a left device on a listed host, five ends of a single-volume run keep their status and the others turn to status 13

A `kestrike-owner run` of a single volume can end with a device left in reach of memory: its bring-up
returned its report, the release behind it shows no proven stop (`in_reach` of
`crates/kestrike-aws/src/bin/kestrike-owner/run/hold.rs`), the configuration lists the host as one that
may run with no IOMMU, and the start read no IOMMU that contains its devices (`DmaObserved::listed` of
`crates/kestrike/src/native/dma.rs`): on a host whose IOMMU contains them the process keeps its custody
and does not end, whatever the configuration lists. The arm of `left` in `run/start.rs` of that directory
then chooses the status of the process:

- An end that reads as orderly turns to `End::Left`, status 13: a stopped body (status 0), a deposal (5), a
  standby's wait (7) and a planned end (11).
- Five ends keep their own: a start that was refused (`End::Failed`, status 1), a rerun that is not planned
  (`End::Rerun`, 3), a hold (`End::Held`, 4), a fault (`End::Fault`, 6) and the end of a store cycle
  (`End::Cycle`, 9).

The run's last line names the body's own end in both forms, ahead of the words of reach. The start's files
and the mark of the boot stay for the next start's proofs, as they did.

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
core (`Core::note`, over `Status::served` of `crates/kestrike/src/host/link.rs`).

- In the place of a planned end, the next child starts behind the policy's backoff; behind a planned
  end of a run of 50 s or longer it starts with no wait. Any planned end also clears the streak of
  short runs, and status 13 clears it only behind a child of which the core received a status of a
  served tenure or that ran past the restart grace. So the next wait can be longer behind a run under
  50 s as well.
- In the place of a stop or a deposal, from a child of which the core received no status of a served
  tenure, a settled takeover carry turns unknown, and the next start's `--takeover` word reads
  `unsettled`.
- The record's `end` line holds no label in the place of `stopped`, of `deposed` and of a planned end's
  `rerun`. The next start's `--ended` word reads `none` in their place, or `takeover` where the core
  holds a takeover carry. A standby's wait named no label before.

Status 13 and the statuses beside it stand in four cases, and the five kept statuses are those of the
first case alone:

- A single volume whose bring-up returned its report: the choice above. Where a tally of a handoff is
  not whole, the one rule for an unwritten line (`written` of `run/lines.rs`) stands ahead of it:
  status 8 takes the place of 3, 4, 6 and 13, and 1 and 9 alone stand.
- A caught unwind: status 13. A single volume alone reads the tallies behind one (`left` and
  `finished` of `run/start.rs`), so status 8 takes the place of 13 where a tally is not whole, and
  several ranges read none (`contained` of `run/ranges.rs`). This stays as it was.
- A direct containment, which reads no tally, as inside the owner's stop or at a deadline: status 13
  (`Unproven::hold` of `run/hold.rs`). This stays as it was.
- The returned report of several ranges, which reads no tally either: status 9 where a store cycle of
  one of them ended, and status 13 otherwise, a refused start and a fault among them (`closed` of
  `run/ranges.rs`). This stays as it was.

The table `exited` and the supervisor are unchanged.

This narrows five entries of `docs/DECISIONS.md`, each by one exception, and changes no word of them. The
exception is the same in each: a planned end, a standby's wait, a stop or a deposal of a single volume
whose bring-up returned its report, over a device left in reach of memory on a listed host, gives status
13, with no label and no planned bit. Each exception is to the careful side: the status that asks for the
next start's proofs stands in the place of one that reads as orderly.

- The entry of 2026-12-26 that opens "A planned end of a serving tenure resets the supervisor's backoff
  streak, and the owner binary names it by an exit status of its own, 11": such a planned end is named
  by status 13 and not by 11. The core no longer gets the planned bit, so it sets the streak to zero only
  where a status of a served tenure of that child reached it or the child ran past the restart grace;
  the operator no longer gets the label `rerun` in that end's line of the record.
- The entry of 2026-12-27 that opens "The supervisor's core sets its backoff streak to zero behind the
  end of a run that stood longer than the restart grace", in its sentence "A planned end and the end of
  an incarnation that published a status of a served tenure set it to zero as before.": the core's rule
  stands for each planned end that is reported to it, and a planned end over a left device is not
  reported as one. The core no longer gets the plan as a ground of its own there: the streak goes to zero
  on a received status of a served tenure or on the grace, and otherwise counts the end.
- The entry of 2026-12-28 that opens "The supervisor's core sets a backoff of zero behind a planned end
  of a child": behind a planned end of a child that ran as long as that entry's bound (`ROLL_LEAST_US`),
  over a left device, the core keeps the backoff of the streak, the first backoff at the least. The
  operator no longer gets a next start with no wait behind that roll.
- The entry of 2026-12-25 that opens "The lab build's `run` runs no standby's wait: a host the records
  name standby ends its run at the wait's first view period, with status 7": a standby's run whose end
  leaves a device in reach ends with status 13. The operator no longer gets the waiting role's status
  for that run, nor its act by the status; the run's line still names the standby, ahead of the words of
  reach.
- The entry of 2026-12-29 that opens "An ENA function that a start put to work counts as stopped only
  behind its own reset, read back", in its sentence "Inside the incarnation's stop, at a deadline and
  behind an unwind the end's status is 13, which gives the supervisor no label, as a signal's end gives
  none.": status 13 is also the end behind a body that returned stopped, deposed, as a standby's wait or
  as planned. The operator no longer gets status 0 or 5 and the core no longer gets the label `stopped`
  or `deposed` for such an end, and status 13 alone no longer says that the process ended inside its
  stop, at a deadline or behind an unwind. One case that sentence leaves out was so before this change
  and stays: behind a caught unwind of a single volume whose line was not written whole the status is 8.
