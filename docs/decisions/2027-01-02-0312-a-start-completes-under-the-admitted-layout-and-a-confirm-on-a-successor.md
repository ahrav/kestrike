# 2027-01-02. A start completes only under the layout that its first read of the volume record admitted, and a first acquisition confirms only a successor of the record its bump committed.

A takeover, a same-host restart and a resumed first acquisition read the
volume record again behind their first read of it, and complete under the
layout of the last read. A first acquisition whose Confirm lost its
condition reads the shard record again and confirms what it read. Neither
read was held to what the sequence itself had admitted or written. A
volume record replaced with another layout completed the sequence under
it: the tenure's checkpoint units and suffix blocks take their addresses
from the layout, and no check had judged the shard record's checkpoint
against the replaced one. A shard record replaced at the bumped tenure
with another page count or page cap was confirmed and its pages fenced,
and a coverage sized from another count leaves acknowledged invalidations
outside it.

This record rules the repair. It amends and replaces no entry. Paths are
given below `crates/kestrike/src/`.

## The decisions

1. One comparison, `keeps_layout` in `failover/restart.rs`, holds a
   volume record that a sequence read again to the layout its first read
   admitted. It stands directly behind the read, ahead of every other
   judgment of the record, of every further store request and of every
   device command, and makes no store request. These reads call it: the
   takeover's reread behind each Report (`Takeover::reread`), the
   restart's reread behind each Report (`Restart::admit`), the lineage
   arm's read ahead of its preempt (`Restart::attached`), and the resume's
   reread behind its fresh Report (`Fresh::rebound`).
2. A reread of another layout turns the sequence down by the store's own
   rule for a volume record's layout, `StoreError::Successor` of
   `SuccessorRule::Layout`, with no page fenced and no warm source read.
   - The takeover refuses `Records` with its own tenure as the recovery
     hint and holds there (`Refused::held`, one arm of its own).
   - The restart refuses `Records` and asks for the flip with no recovery
     hint: ahead of the bump with the tenure step 1 read and no write sent,
     behind the self preempt's Report #2 with the bumped tenure.
     `disposition` answers `Flip` for the three forms that `relaid` tells
     and for no other `Records` answer, and the host's `restart_exit` sends
     them to the sequence's split, so the incarnation ends as a retirement
     where a failed record read reruns.
   - The lineage arm refuses `Lineage::Reread` ahead of the preempt and
     `Lineage::Confirm` of `Records` behind Report #2, each with the flip
     of the bumped tenure.
   - The resume refuses `Confirm`, asks for the flip of the bumped tenure
     and writes the refusal marker (`retained`), ahead of its look at the
     volume and of every command to the medium.
3. The Confirm of a first acquisition, which its resume shares, accepts
   the record it read only as a successor of the record its own bump
   committed, by `restart::succeeds_own`, with the committed standby in
   the place of a standby that the read names. The comparison stands
   behind the checks of the tenure, of the active volume and of the named
   checkpoint. A break of the tenure's rule ends `Superseded`. Any other
   break ends `Confirm` of `StoreError::Successor` with the flip of the own
   tenure, which `served` retains by the refusal marker, and with no page
   fenced. `confirm_flips` names a broken successor rule with the other
   store answers of a Confirm that ask for the flip. The Confirm's writes
   each write the value they read, so the store client refuses none of
   them by that rule: the answer is the Confirm's own comparison.
4. The takeover's two checks of a record it could not complete on are the
   restart's, `restart::record_fits`, called and translated at the
   caller. The takeover keeps its own check of the journal's limit ahead
   of them.
5. Each turn-down of decisions 2 and 3 hands the sequence's caller what a
   keep needs: the layout that was admitted and the shard record the
   sequence's own write committed, or ahead of the restart's bump the
   record step 1 read. `Restart::run_kept` and `Takeover::run_kept`
   return it beside the refusal, and a first acquisition and its resume
   leave it in `Refusals::kept`, also where the write of the marker
   failed. Nothing calls a keep in this change.
6. A refusal that this attachment retained is read ahead of the answer
   that a restart's step 1 gives a shard record with suffixes and no
   checkpoint. The restart refuses `Local::Retained` there and keeps the
   flip. `bound_record` gives `Retained` only for a local record that the
   holder binds and the volume record enrolls, so a marker of another
   attachment or host is not taken, and every other answer of the local
   record leaves `SuffixOnly` as it stood. A record whose cut or suffix
   end lies past the journal's limit still parks ahead of the local
   record. The takeover is left as it stood: its step 1 answers
   `SuffixOnly` ahead of its local record, since the runbook's page for
   such a record, the row `suffix-only`, comes from the standby's attempt
   and from nowhere else.

## Reasons

- The flip for the Confirm, for the resume's reread and for the restart's
  reread of another layout. The landed records
  `fresh-first-acquisition-order-and-crash` and
  `restart-sequence-refuses-at-each-check` promise the request for a
  Confirm's store answer of this class and for a restart's refusal behind
  a shard record that names its host, and the code is brought to them.
- Who serves the request. A flip carries the page count and the page cap
  to the spare's generation as the shard record reads (`flipped` in
  `failover/flip.rs`), and the spare's first acquisition sizes its
  coverage from them. So such a request is one to serve only over a shard
  record and a volume record that are shown to be the committed ones or
  are repaired, and the danger is answered where the request is served:
  `Reconciler::flip_for` takes an `OperatorRelease`, whose one constructor
  is compiled for tests alone, the zone's loop plans no step for a shard
  in `RetirementRequested` (`requests_retirement` in
  `failover/zone_loop/plan.rs`), and the retirement runbook holds the
  request at no exit until the two records are shown. Neither the loop
  nor the reconciler serves such a request with no act of a person.
- A hold, and no restart, for the takeover's turn-down over the layout. A
  restart starts at once and has the replaced record as its first read.
- The comparison stands first behind the read, so a record that is both
  relaid and refused on another ground is turned down for its layout, and
  the turn-down costs no further store request.
- `attached` is held as the other rereads are, since a device command,
  the preempt, follows its read.

## What this does not hold

What the marker holds. The Confirm's turn-down of a first acquisition and
of its resume, and the resume's turn-down over the layout, write the
refusal marker beside the host-local record. Each later start of that
attachment ends at or before its local-record step while the local record
stands: a restart refuses `Local::Retained` and asks for the flip of the
same tenure, over a record with a suffix and no checkpoint as well, and a
fresh rerun ends `Restart`. None completes on the record that was turned
down. The
cases
`the_starts_behind_a_confirm_s_turn_down_end_at_its_marker_and_serve_nothing`
and
`the_starts_behind_a_resume_s_turn_down_end_at_its_marker_and_serve_nothing`
play the second start and the third.

Of a takeover the landed record `fresh-first-acquisition-order-and-crash`
says behind a retained refusal: "a later takeover refuses at its
local-record step with no flip and leaves the shard record as it stood".
NOT KEPT in one case: a standby with a retained marker over a shard
record that names suffixes and no checkpoint. It ends `SuffixOnly`, at
its step 1 and ahead of its local record, with no flip, no write and the
record as it stood, and the row `suffix-only` pages on that attempt. The
second row of the case
`not_kept_over_suffixes_a_takeover_with_a_retained_marker_ends_suffix_only_ahead_of_its_local_record`
shows it, and its first row shows the sentence kept over a record that
step 1 passes.

What the marker does not hold. A start of another attachment or host
reads the records as they stand: the spare's first acquisition behind a
flip, which is why the request is held where it is served. A restart
over a record whose cut or suffix end lies past the journal's limit parks
ahead of its local record and reads no marker.

NOT KEPT: the restart's turn-down over another layout. The restart writes
no marker. Its request parks the incarnation, and a park ends with its
process. The host's next process starts a restart that has the replaced
record as its first read of the volume record, admits its layout by the
layout's floor and by the checkpoint the shard record names, finds its
own pair holding, bumps and completes under the replaced layout. The case
`not_kept_a_restart_behind_a_turn_down_over_another_layout_completes_under_that_layout`
states that as the tree reads today. The turn-down hands its caller what
a keep needs (decision 5), and the change that calls the keep turns the
case round.

NOT KEPT: no alarm row reads the restart's request. A restart's own
request publishes no report entry: its incarnation hands the request to
the caller of the driver (RETIRE-HANDED in `host/incarnation.rs`), and
the read of a kept handover is not built. While the turn-down was a hold,
its final status was handed over and the row `hold-store` paged on its
store class `successor`; as a request it is read by no row. Both
runbooks say so. This branch lands behind the row that reads such a
request: the host gives the request its parked status, one row of
`failover/report/alarms.json` reads it, and the two NOT KEPT sentences of
the runbooks go out with that change.

The takeover's hold over the layout reaches its incarnation alone, as
before: the restart that a later incarnation starts admits the replaced
layout as its first read. The host's comparison of the recorded layout
with its plan's stands ahead of each sequence's first write and judges
the record as that start read it.

## Limits

The cases run over the store double and a scripted device, each
replacement a raw exact-version write of the double. No case runs against
a store service or a device.
