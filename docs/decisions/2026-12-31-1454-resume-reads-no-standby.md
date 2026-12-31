# 2026-12-31. The resume of a first acquisition reads no standby in the shard record

`Fresh::resume` (`crates/kestrike/src/failover/fresh_resume.rs`) finishes a
first acquisition over a shard record that names a standby as it does over
one that names none, and its bump keeps the name (`bumped` in
`crates/kestrike/src/failover/flip.rs`). The admission, `Fresh::admitted`,
gains no term for the member `standby`. The choices were this one and an
admission that holds on a record that names a standby.

Reason: the name gives the named host no way to the reservation and no way
to serve. What gives a host either is its attach, and the admission refuses
each form an attach takes.

A standby whose host holds no attach entry in the volume record can do
neither:

- It has no attachment that this system made. The reconciler appends the
  standby's attach entry to the volume record before it asks the control
  plane for the attach (STANDBY-WRITE-ORDER of `Reconciler::record_standby`
  in `crates/kestrike/src/failover/reconcile.rs`), and it writes that entry
  only over a page 0 that holds a fence of the shard record's generation,
  which the resume's admission refuses.
- It has no pair and no local record, so it registers nothing.
  `enroll_standby` refuses `Unattached` ahead of the local record where the
  volume record holds no live attach of the host, and the standby's wait
  starts no takeover while the volume record enrolls no pair for it
  (`stand_by` in `crates/kestrike/src/host/recover.rs`).
- The takeover is the one sequence by which the record's standby takes the
  reservation. Its step 1 judges the volume record by OWNER-EVENTS, which
  asks for a live attach of the host itself, and refuses `Volume(Events)`
  ahead of its compare-and-swap and of every device command
  (`Takeover::step_one` in `crates/kestrike/src/failover/takeover.rs`,
  `owner_events` in `crates/kestrike/src/failover/poll.rs`).
- Every other start of that host ends at the shard record, which names
  another owner: a first acquisition and a restart read `Deposed`, and a
  resume holds `Tenure`. A serving owner's planned transfer to it is refused
  while the volume record enrolls no pair for it.
- A host serves only under the boundary value that one of these sequences
  returns.

What the admission refuses, with or without the name: an attach event of
another host in the volume record (`VolumeRecord::attached_once` through
`poll::resumed`), a second attachment in the control plane's listing, and at
its own Report a registrant other than the own pair or any holder. The
volume record that the resume reads again behind its fresh Report refuses an
attach recorded in between.

No step of this system writes a record that names a standby beside a volume
record that holds the owner's one attach as its whole history.
`Reconciler::designate` names a host only over the pair enrolled for its
live attach, and that entry stays in the volume record's history, live,
ended, gone or as a gap in the numbers, each of which the admission
refuses. A flip, a takeover and a planned transfer clear the name. So the
rule decides a record that a person or a writer outside this system left.

An admission that holds on the name would park a volume that nobody serves
on a member that grants nothing, and it would state the standby's reach in a
second place beside the attach terms.

Case:
`failover::fresh::tests::resume::a_standby_that_the_shard_record_names_changes_no_judgment_of_the_resume`.
Over a record that names a standby the resume activates and the bumped
record keeps the name. Over that record, the rows of the admission's table
that give a second host an attach event, a listed attachment, a
registration or the reservation hold the resume as they do over a record
that names none, with no write and no Register or Acquire.

Limits: the case runs over the store double and the reservation double and
starts no takeover; that a takeover refuses at step 1 over a volume record
with no attach of its host is read from the code and held, over the store
double, by the row of
`failover::takeover::tests::volume_contradictions_refuse_before_the_cas`
whose volume record holds the owner's attach alone. An attachment made outside
this system is seen only where the listing or a Report shows it.

Reopened by a writer of the shard record that names a standby over no
enrolled pair, by a sequence other than the takeover that lets a host other
than the owner register or acquire, or by an attach request that goes out
ahead of its entry.
