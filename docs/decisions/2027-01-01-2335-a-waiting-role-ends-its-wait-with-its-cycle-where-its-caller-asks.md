# 2027-01-01. A waiting role ends its wait with its store cycle where its caller asks, and a lab owner asks

`stand_by` of `crates/kestrike/src/host/recover.rs`, the wait of a host that
the records name standby or name in no role, has two behaviours by its
caller's word. The word is a builder of the wait's inputs,
`Inputs::ending_with_cycle` in `crates/kestrike/src/host/inputs.rs`, which
`Inputs::new` leaves unset.

- **A caller that asks ends its wait with its store cycle**
  (CYCLE-ENDS-THE-WAIT). The wait reads its client's own tally by
  `CycleEnd::of` (`crates/kestrike/src/host/cycle.rs`) behind each role read,
  ahead of the one call of the shard write-back, and behind each period's acts
  where the wait would go on. An end that the tally names ends the wait as
  `Exit::Fault` with the end's words (`CycleEnd::exit`), in the period whose
  request made it. Behind a write of unknown outcome no second write of it
  follows, and behind a role read that failed as unavailable no further
  request follows.
- **A caller that does not ask waits on,** as before this entry. Its next role
  read settles a reply that was lost: where an enrollment's write committed it
  writes the shard record back, where the write was lost it enrolls again, and
  a write-back that stays owed is sent again.

The lab owner asks, in the one place where its start builds its inputs
(`crates/kestrike-aws/src/bin/kestrike-owner/run/start.rs`). No other
construction of inputs asks.

The reading is the one the owner program already makes at the start of its
store lane, in its serving turns and at an incarnation's end (`lane_behind`,
`vetted` and `Cycle::read` of `run/tenure.rs`): no second reading of a tally is
written. The wait judges no record by it and calls no step of its caller's, so
the vetting step stands where the entry of 2026-12-27 in `docs/DECISIONS.md`
that opens "A standby holds its plan to the records at three places" put it: in
the period that enrolls and in the period that starts a takeover.

Reason, for a lab owner: its store ties a value to no cycle (CYCLE-RESET of
`docs/storage-assumptions.md`). Behind a write whose outcome is unknown or a
read that failed as unavailable, such an owner can no longer say which values
of the store its cycle's own acknowledged writes made, and its cycle ends
there. A serving owner of the lab ended its run at such a request already; a
waiting one read the end only when its incarnation returned, and until then
it sent a write-back of unknown outcome again at the next read of the same
version and could wait with no end.

Reason, for a caller that does not ask: the wait's own protocol recovers from a
lost reply by its next role read, and the tree holds that recovery by cases
(`a_lost_enrollment_reply_is_settled_by_the_next_role_read` and
`a_write_back_owed_behind_a_lost_reply_is_settled_by_the_next_read_of_the_shard_record`
of `crates/kestrike/src/host/standby_tests.rs`). The premise of a cycle's end is
the store's, and the library's wait does not know its caller's store. The tree
ships no composition of an owner: a default build of the owner program is no
owner, since the gates' lab constructors compile under the lab cfg alone, so
the callers that do not ask are the library's cases, the simulated fleets and
the owners of the ranges of a shared drive, whose inputs the library builds.
Whether a composition that is shipped later asks is decided with that
composition, by whether its store ties a value to a cycle.

What it costs: the wait carries one word of its caller and two behaviours. A
lab standby now ends its run, with the status of a cycle's end, behind a
request that an unasked wait would have settled by itself.

Not shown: the lab owner's own statement stands under the lab cfg and is held
as code by a case of the owner program's lab cases, which a lane runs; no case
starts a lab owner that waits over a store whose request ends unknown. The
reading ahead of the shard write-back is reached only behind an act of the same
period, a takeover that was refused, and has no row of its own.

Not shown either, and left as it is: an owner of a range of a shared drive
takes its inputs from the library, outside the lab cfg, at line 253 of
`crates/kestrike/src/host/range_serves.rs`
(`let inputs = ranges::inputs(plan, &mut client, (shard, holder), mapped, seat.head());`).
That site does not ask, so a range's role that waits goes on as before this
entry. It is a lab owner by its gates, and its store ties a value to no cycle
as the single owner's does, so the reason recorded here for the lab owner
holds for it too. Whether a range's waiting role takes the same end is decided
with the ranges' own cases, which this change does not run.

Rejected:

- The vetting step called behind each role read and ahead of the write-back,
  with the owner program's step reading the tally there. It makes a standby
  compare its plan in a view period that neither enrolls nor starts a takeover,
  against the entry of 2026-12-27 named above, a standing case and an invariant
  of the obligation catalog.
- A reading of the tally for every caller. It ends the wait of each caller
  whose protocol settles a lost reply by the next role read, and the two cases
  named above reject it.
- A step lent by the caller through the wait's signals. It travels through
  three public structures and each of their construction sites, for one word.

This replaces no decision.
