# 2027-01-01. Behind a left device on a listed host, five ends of a single-volume run keep their status and the others turn to status 13

A `kestrike-owner run` of a single volume can end with a device left in reach of memory: its bring-up
returned its report, the release behind it shows no proven stop (`in_reach` of
`crates/kestrike-aws/src/bin/kestrike-owner/run/hold.rs`), and the configuration lists the host as one that
may run with no IOMMU. The arm of `left` in `run/start.rs` of that directory then chooses the status of
the process:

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
`crates/kestrike/src/host/supervise.rs`. Nothing is built for it here:

- In the place of a planned end, the next child starts behind the policy's backoff; behind a planned
  end of a run of 50 s or longer it starts with no wait. Any planned end also clears the streak of
  short runs, and status 13 clears it only behind a child that served or ran past the restart grace.
  So the next wait can be longer behind a run under 50 s as well.
- In the place of a stop or a deposal, from a child that did not serve, a settled takeover carry turns
  unknown, and the next start's `--takeover` word reads `unsettled`.
- The record's `end` line holds no label in the place of `stopped`, of `deposed` and of a planned end's
  `rerun`. The next start's `--ended` word reads `none` in their place, or `takeover` where the core
  holds a takeover carry. A standby's wait named no label before.

Where a tally of a handoff is not whole, the one rule for an unwritten line (`written` of `run/lines.rs`)
stands ahead of this choice: status 8 takes the place of 3, 4, 6 and 13, and 1 and 9 alone stand.

The choice binds the single-volume run whose bring-up returned. The run of several ranges ends an
unproven report with status 9 where a reset is due and with status 13 otherwise, a refused start and a
fault among them (`closed` of `run/ranges.rs`), and reads no tally there. Status 13 inside the owner's
stop, at a deadline and behind an unwind stays as it was. The table `exited` and the supervisor are
unchanged.

This replaces no decision.
