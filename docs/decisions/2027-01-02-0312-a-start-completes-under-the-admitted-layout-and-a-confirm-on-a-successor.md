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
   - The restart refuses `Records` and holds with no flip: ahead of the
     bump with the tenure step 1 read and no write sent, behind the self
     preempt's Report #2 with the bumped tenure. `disposition` holds that
     one `Records` answer and no other, and the host's `restart_exit`
     sends it to the sequence's split, so the incarnation ends held where
     a failed record read reruns.
   - The lineage arm refuses `Lineage::Reread` ahead of the preempt and
     `Lineage::Confirm` of `Records` behind Report #2, each with the
     bumped tenure.
   - The resume refuses `Confirm` with no flip request and no refusal
     marker, ahead of its look at the volume.
3. The Confirm of a first acquisition, which its resume shares, accepts
   the record it read only as a successor of the record its own bump
   committed, by `restart::succeeds_own`, with the committed standby in
   the place of a standby that the read names. The comparison stands
   behind the checks of the tenure, of the active volume and of the named
   checkpoint. A break of the tenure's rule ends `Superseded`. Any other
   break ends `Confirm` of `StoreError::Successor`, with no flip request,
   no refusal marker and no page fenced. `confirm_flips` no longer names
   a broken successor rule: the Confirm's writes each write the value
   they read, so the store client refuses none of them by that rule.
4. The takeover's two checks of a record it could not complete on are the
   restart's, `restart::record_fits`, called and translated at the
   caller. The takeover keeps its own check of the journal's limit ahead
   of them.
5. Each turn-down of decisions 2 and 3 hands the sequence's caller what a
   keep needs: the layout that was admitted and the shard record the
   sequence's own write committed, or ahead of the restart's bump the
   record step 1 read. `Restart::run_kept` and `Takeover::run_kept`
   return it beside the refusal, and a first acquisition and its resume
   leave it in `Refusals::kept`. Nothing calls a keep in this change.

## Reasons

- A hold, and no flip, for the Confirm. A flip carries the shard record
  as it reads to the spare. The spare's first acquisition has that record
  as its first read, confirms against its own bump and fences the count
  the record states. The fence refuses a lower count only where the page
  one past it stands above its first version, so on a shard that no
  tenure fenced whole, and for a raised count or another page cap,
  nothing refuses.
- A hold, and no rerun, for the layout. A rerun starts at once and has
  the replaced record as its first read.
- The comparison stands first behind the read, so a record that is both
  relaid and refused on another ground holds, and the turn-down costs no
  further store request.
- `attached` is held as the other rereads are, since a device command,
  the preempt, follows its read.

## What this does not hold

The next start is not held yet. That is true of each turn-down: the
takeover's hold over the layout, the restart's hold over the layout ahead
of its bump and behind it, the lineage arm's two refusals, the resume's
refusal over the layout, and the Confirm's refusal of a first acquisition
and of its resume. The comparison reaches one run. The incarnation ends,
the supervisor starts the next one, and that start is a restart with the
record that was turned down as its first read. Its first read of the
volume record admits a layout by the layout's floor and by the checkpoint
the shard record names, and no first read compares a layout, a page count
or a page cap with an earlier record. It finds its own pair holding, bumps
and completes on the record where its own checks pass. The host's
comparison of the recorded layout with its plan's stands ahead of each
sequence's first write and judges the record as that start read it.

## Limits

The cases run over the store double and a scripted device, each
replacement a raw exact-version write of the double. No case runs against
a store service or a device.
