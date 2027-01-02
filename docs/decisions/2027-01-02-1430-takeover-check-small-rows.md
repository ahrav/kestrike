# 2027-01-02. The check of a takeover: the pending record names its launch, the boundary says when the end was not read, and a later form opens warm

Five readings of the check of a takeover from a former that still serves
are closed. Files are under
`crates/kestrike/src/storage/device/spdk/hardware_tests/`, and
`gated/guide.md` states each rule. This entry stands beside
[the tighter readings](2026-12-31-0530-takeover-check-tighter-readings.md)
and [the launch of an end record](2027-01-01-2010-an-end-record-names-its-launch.md).
No cycle that runs by the exercise's steps leaves a record that is refused
here: each rule takes a record that a hand restored or changed, a fault
between two readings, or a form that does not exist yet.

- In the forms `foreign` and `refused` the former's pending record,
  `cell-pending.<start>`, states `launch`: the launch of the owner whose
  disk writes it. `mark` refuses a pending record that states another
  launch than the start's open record. The check reads a carried pending
  record of another launch than the boundary's as `check:former`, and its
  `RESULT` states `former_launch` as `compared` or `not-compared`.
  Reason: no other record of a start holds the digest of its start record
  beside its launch. So an open record and an end record of another launch
  of one ordinal and session agreed with each other beside the former's
  start record and pending record, `mark` joined that start's digest with
  the other launch, and each later comparison held one half. A pending
  record that states no launch, as a disk of an earlier build wrote it, is
  taken as before, and the word says that nothing was compared.
- A boundary record of a preempt takes one optional member,
  `former_end_refused`: the reason for which `probe` stated no end behind
  the replies that it kept. The check gives no pass over a record that
  holds it: it withholds its verdict, and a finding still stands ahead.
  The reader refuses the member in every other record.
  Reason: `probe` exits 1 where the entry at the end record's name is
  another launch's or does not read, and the record that it had published
  held two replies that pass the check of the second host, which sees the
  record and no exit.
- Behind a detach `probe` states no end for an end record of another
  launch than the start's open record, as it states none for an end of
  another start. Reason: it read the cause and dropped the launch, so the
  lost device of another launch passed a former that fell silent. One
  function now compares the launch for `mark` and for `probe` on both of
  its roads.
- The check gives no pass over a pending record of a further stream of
  its tenure. Reason: `mark` refuses such a stream, since the second host's
  start waited on the first one's answer, and a boundary that an older
  `mark` wrote can still name one.
- `successor` and the check ask for a warm open ahead of the choice of the
  fence's road, for each form that is not named as one whose taking start
  may open cold (`Form::cold`). The three forms of today are named: in
  `self` the restart's open stays the crash exercise's to judge. Reason:
  the entry of 2026-12-31 holds a later form to a warm open, and the code
  asked that on the second host's road alone, which a later form does not
  take unless it is also named there.

What it costs: the pending record of the two forms and the check's `RESULT`
gain a member each, and the boundary record can hold one more. Nothing
tells two builds apart, so one build's commands run over one cycle: an
older check takes a pending record with a launch for no pending record,
and a boundary with `former_end_refused` for no boundary record.

Not shown: no start was run on a device for this decision. Where the
pending record states no launch, an open record and an end record of
another launch beside the former's start record and pending record are
still taken, and the check's word says so.
