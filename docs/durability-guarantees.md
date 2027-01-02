# Durability and failure guarantees

This record holds the durability and failure guarantees that the production code and the repository's
documents state. A grid states what a completed write, an acknowledged mutation, an acknowledged invalidation
and a published checkpoint keep across a crash, a host loss and a planned handoff. After the grid stand the
recorded removal, the losses with their recorded causes, the eligible membership, five recovery events and
the limit of a tenure's captures. A row restates what its cited places say and decides nothing: it adds no
promise that the places do not make.
The cited places were read at commit `4848d75bf247ba07e2bcdc0b73c7409e13a826fc`, for the device kind `ebs`.
The cases and functions that a note in brackets names, where the note opens with `not kept`, resolve at
commit `b2ec061a78071973e37e2efde965fd5b8659c0a6`. For every other citation below, the commit above is still
`4848d75bf247ba07e2bcdc0b73c7409e13a826fc`. A decision under `docs/decisions/` that a row links resolves in
the tree that holds the citing text.
One change adds this record, `docs/storage-assumptions.md` and the section of decisions that names them, so a
citation of one of the three resolves in the tree that holds the citing text.
Every other place resolves at the commit above. `bash scripts/tool.sh record-places pinned` holds each quotation of this record and of
`docs/storage-assumptions.md` to that rule, and `bash scripts/tool.sh record-places moved` reports each
quotation that stands on no line of its path in the working tree.

A guarantee names the assumptions it rests on by their names in `docs/storage-assumptions.md`. It carries no
class: a class belongs to the claim that a later change holds against it. Some premises that a guarantee can
rest on have no row in that record; its head names them. The preservation model's lineage registrant set is named in that
record's section on END, and a claim cites it by those words. The client's part of the boundary
UNRECORDED-INVALIDATE is stated in this record, and a claim cites it by the boundary's name. A claim takes
each as an `external assumption`. Three more premises have no row of their own in that record and stand inside
its row EXPIRY-CLOCK. A guarantee that names EXPIRY-CLOCK rests on them. One more has no row of its own and
stands inside that record's row CLOCK-PROVIDER: the clock that the host agent hands the arbiter. A claim cites
it by those words. Every guarantee here speaks of the production source as test builds compose it, since the
owner composition runs behind gates that test builds open and, beside them, only a build under the lab cfg,
which no manifest, Cargo configuration, workflow or unit file sets (DEPLOYED-COMPOSITION in
`docs/storage-assumptions.md`). The decisions that name this record stand in `docs/DECISIONS.md` under the
heading "Checkpoint and recovery correctness".

## How to read a row

- **Stating places.** A place is a path, a named item and a few of its words in quotation marks. A search of
  the path for the quoted words finds the place. A quotation belongs to the path named last before it in its
  section. No quotation follows this record's own path: its own line would hold its words, and the tool
  `record-places` reports one as a fault. A quotation never runs past the end of its source line, so
  two quotations side by side, with only a space between them, are consecutive lines of one passage. A
  quotation whose source line holds a straight quotation mark stands in curved marks. Every
  word outside quotation marks is this record's restatement. No row holds a line number.
- **Not stated.** Where no place states a guarantee, its cell reads "not stated".
- **Differences.** Where two places state one thing in different words, the row says so.
- **Resting on a decision.** A statement that rests on a decision and on no line of code is marked with the
  opening words of its decision.

## Words

- **The defined durability and failure guarantees** are the rows of this record: the grid, the recorded
  removal, the losses and the eligible membership.
- **A crash.** The owner process ends without the drain of an orderly end, and the next incarnation on the same
  host runs the same-host restart (`crates/kestrike/src/failover/restart.rs`, the module's documentation:
  "The same-host restart sequence: the one path by which a restarted process reaches the fencing boundary (FB) on"
  the volume it owns). An owner of one range of a drive that several owners share can end this way while its
  process lives: the thread that holds the drive polls the ended range's queue pairs if the drive is not
  already closing. It can lend the range again only after a successful drain with no failed write. An
  undrained range at its bound or a failed write found at the drain closes the drive to new loans. The grid,
  its rules, the opening of the boundary UNRECORDED-INVALIDATE and the other
  cells of the recovery events use the word for this end alone. The word
  stands for either unplanned end, this one or a host loss, in three places: in the statements of the first
  two recovery events; in the quoted opening of the decision on an invalidation whose outcome is unknown; and
  where the boundary speaks of the crash of its own case. An orderly end is no crash: at a requested stop, a roll
  and each other end of a tenure whose authority serves or that a planned exit withdrew, the owner's teardown
  drains its commands (`teardown` of `crates/kestrike/src/host/serve.rs`), and the section on losses says what
  it keeps of the journal. An owner that the drain keeps to the end of its patience ends as a crash.
- **A host loss.** The owner's host is lost, and the standby that the shard record names takes the tenure over
  (`crates/kestrike/src/failover/takeover.rs`, the module's documentation:
  "The same-volume takeover: the one path by which the shard record's standby acquires a new tenure on the retained"
  active volume). The column of a host loss holds for a takeover on the volume that the shard record keeps: a
  host loss replaces no volume (`crates/kestrike/src/host/exit.rs`, the module's documentation:
  "HOST-LOSS-KEEPS-VOLUME: no exit authorizes a replacement. [`Exit::Retire`] alone carries a flip request,"
  "which no automatic step serves"). The shard's active volume changes by a flip of the reconciler, and the
  reconciler has two (`crates/kestrike/src/failover/reconcile.rs`, the module's documentation:
  "removal; the gated generation flips: the flip to a replacement after actual volume loss", which is
  `Reconciler::flip_to`,
  "and the flip that serves a host's retirement request under an operator's release ([`Reconciler::flip_for`]);").
  The first is the loss route. The reconciler names a replacement volume only on the control plane's evidence
  of the loss (`crates/kestrike/src/failover/loss.rs`, the module's documentation:
  "Actual volume loss, kept apart from host loss. The reconciler names a replacement volume only on the control"
  plane's evidence that the shard's active volume is lost), which is supply S4 of
  `docs/storage-assumptions.md`. That evidence is one condition of that route's automatic decision to
  provision and performs no flip: the flip is a later gated step. The gate's documentation states a duty of
  the flip's caller: the caller invokes the flip only under the replacement receipt started on that loss. The
  gate authorizes the call and does not establish the loss, and the flip itself checks the tenure, the spare
  and the hold (`crates/kestrike/src/failover/reconcile.rs`, the documentation of `StandbyGate`:
  "`Reconciler::flip` activates a replacement after actual volume loss. Its caller invokes it only under the"
  "replacement receipt started on that loss: the gate authorizes the step, and the receipt records the loss"
  decision; `Reconciler::flip`:
  "hold the replacement receipt started on that loss; this step checks the tenure, the spare and the hold.").
  The automatic caller of the loss route, the zone loop, checks more than that duty names. On each tick it
  takes its flip for a created replacement under a receipt of cause `Loss` on a shared shard only where `evidenced` passes or `loss_kept` holds and the current judgement is complete, and its call of
  `Reconciler::fenced_flip`, of which `Reconciler::flip_to` is the public wrapper,
  follows the step's own read of the receipt, which equals the survey's receipt
  (`crates/kestrike/src/failover/zone_loop/replace.rs`, LOSS-NEEDS-EVIDENCE:
  "naming and the flip each require `plan::complete_loss` to admit the survey's `VolumeJudgement`; the hold's start"
  "needs the loss `confirmed`. The check runs on every tick, so a receipt that opened on earlier evidence advances"
  "only while the loss still reads. A lost replacement is retired only on a complete view that ends a run of";
  FLIP-ENTRY:
  "FLIP-ENTRY: `flip_to` follows the step's receipt read, which equals the survey's receipt: the spare is the"
  "receipt's created volume, unheld, at the generation after the shard record's. `flip_to` conditions its write").
  FLIP-ENTRY names the step's call by its public wrapper, `flip_to`. LOSS-NEEDS-EVIDENCE names the fresh reading of the loss alone, and the guard in `created` of the same file admits the kept evidence as well when the current judgement is complete.
  The loss flip's checks stand behind a fence. `Reconciler::flip` stands under `#[cfg(test)]`, so it is
  compiled for the crate's tests alone. The zone loop's call, `Reconciler::fenced_flip`, runs the reads,
  checks and writes that it shares with `Reconciler::flip` through `flip_over` behind
  FLIP-FENCE (`crates/kestrike/src/failover/reconcile.rs`, `Reconciler::flip_to`:
  "FLIP-FENCE: `flip_to` flips `fence.witness.shard` when the shard and listings satisfy the witness checks."
  "The shard read must equal the witness's target, active volume and spare and stand at the witness's shard"
  "version, which the flip's exact-version shard commit then expects.").
  The fence is the flip's precondition (`crates/kestrike/src/failover/zone_loop/replace.rs`, FLIP-ENTRY:
  "`Reason::Spare`. A receipt at any other later generation raises a step conflict. The flip's precondition is its"
  "fence (FLIP-FENCE in `failover::reconcile`): two clean listings of the displaced volume that `ZoneLoop::fence`"
  "kept for the receipt's attempt."). Behind a graceful detach the fence's clean listings rest on a premise
  of the provider's control plane, which `docs/storage-assumptions.md` holds as the row DETACH-RELEASE: that
  such a listing omits an instance only once the process that holds the device released it. The row
  DETACHED-STATUS of that record holds a second premise: a volume with no attachment may list no status value.
  The loss rule reads a volume in state `error` by that state and waits for no value. In another state such a
  volume reads neither lost nor available, and the flip behind the fence can then stay
  unwritten. The withdrawal of an attempt and the enrollment beside a pending receipt need the reading as well, so
  behind a detach of every host such a shard can remain without a serving owner until the volume lists a value, reads `error` or a person acts, but a loss flip that was sent earlier can still commit, and a new one can proceed sooner if `loss_kept` holds, the judgement is complete and the other flip checks pass.
  The second flip needs no evidence of a loss. It serves a retirement request that a host raised
  for the active volume, and only under an operator's release; the request alone moves nothing
  (`crates/kestrike/src/failover/reconcile.rs`, the documentation of `StandbyGate`:
  "decision. [`Reconciler::flip_for`] serves a host's retirement request under an operator's release: the request"
  "alone leaves the shard on its active volume (HOST-LOSS-KEEPS-VOLUME)."). The record that either flip writes
  names no checkpoint (`crates/kestrike/src/failover/flip.rs`, the module's documentation: `flipped`
  "clears the spare and the standby, and sets"
  "`ck := none` with no cut and no ancestry, since the suffixes they name are of the displaced volume's journal.").
  The loss route's flip stands behind `StandbyGate`, which test builds and a build under the lab cfg construct,
  and the retirement flip behind `OperatorRelease`, which test builds alone construct (STANDBY-GATE, in the
  section on the deployment assumption of `docs/storage-assumptions.md`). This record states no guarantee across either change of the
  active volume: no cell of the grid and no row of the losses speaks of what a displaced volume held.
  The loss route's fence holds the flip behind the displaced volume's detach and commits it only at the shard
  record's version its fence kept. It carries one limit where the displaced owner lists again: a flip commit
  parked across that relisting commits where it lands before the first barrier a reconciler writes behind a
  listing of the relisting and no shard write moved the version it expects. That barrier is the shard
  write-back of the step that took the listing, or the tick's post-pass where that step returned with no barrier.
  No bound of one tick holds for that window; the next clean listing and
  the reconciliation behind the flip retire the relisted instance, the reconciliation by a detach of the
  instance from the retired volume that the loop which retired it, or any loop whose survey lists the
  attachment, sends. Ahead of that detach the loop reads the volume's record, which reads retired and binds the
  instance in an entry, and behind it the shard's record, which names the volume neither active nor spare. The
  detach names the retired volume alone, so it detaches no successor's state. On the active volume, the detach
  of a relisted instance whose entry reads gone waits while another live or paired host holds that instance. A
  commit that lands behind a
  reconciler's fence step that sees the relisted instance meets the write-back that step commits and reads not
  committed; a step whose write-back does not commit leaves the window open until a write-back lands.
  A commit in that window leaves the relisted owner attached to the displaced volume until the retirement's
  detach of the instances listed on the retired volume takes effect
  (`crates/kestrike/src/failover/zone_loop/reclaim.rs`, the documentation of `ZoneLoop::leftovers`:
  "LEFTOVER-DETACH: `leftovers` detaches an instance listed on a retired displaced volume after a loss flip. It"),
  and ENDED-GRANTS-NOTHING denies it the shard once the retirement ends its entry
  (`crates/kestrike/src/failover/poll.rs`, the documentation of `Contradiction::Ended`:
  "ENDED-GRANTS-NOTHING: when [`VolumeRecord::ended`] returns `true` for the holder's host, the owner withdraws and"
  "both restart and takeover refuse admission."). Until a poll of it reads the flip's shard record or the
  retired volume record, its serving machine admits I/O on the displaced volume within its serving window, and no
  rule orders the spare's first acknowledged INVALIDATE behind the end of that window: the spare's volume holds no
  reservation of the displaced owner's. The window ends at most one Report window, delta, behind the relisted
  owner's last Report ahead of the flip
  (`crates/kestrike/src/failover/serving.rs`, the module's invariants:
  "WINDOW-IS-AVAILABILITY: a Report's belief holds on `[t_submit, t_submit + delta)`"), a bound of the window
  and none of bytes, and the provider premise DETACH-RELEASE places that Report ahead of the flip
  (`docs/storage-assumptions.md`, the row DETACH-RELEASE:
  "Behind a graceful detach of an instance, the control plane's listing of the volume keeps that instance's").
  An owner admits a reply on a clock reading inside its window
  (`crates/kestrike/src/storage/volume/authority.rs`, `ServingAuthority::admit`:
  "Admits `operation` under `token` on a serving-clock reading taken now"; `crates/kestrike/src/net/owner.rs`, the
  send round: "so the round rechecks admission and loss immediately before each `transport.send`"), and the code
  sets no bound from that reading to the datagram's leaving the host, so a reply that a former owner admitted
  inside its window can leave behind its successor's first one.
  Under DETACH-RELEASE the relisted owner's process released the device before a listing omitted it, so each
  device read of its tenure precedes the flip and the spare's first acknowledged INVALIDATE: a GET that it
  first handles behind the flip reads no device and hands out no byte; a reply that it admitted ahead of the
  flip can still arrive behind it. Where that premise fails, its Reports keep
  passing and it serves until its first poll that reads either record while its store reads answer
  (POLL-WITHIN-WINDOW, which `docs/sizing.md` states and `Periods::new` of `crates/kestrike/src/host/duties.rs`
  keeps: it admits only periods under which that poll completes inside the window), or else until
  the leftover detach takes effect, plus delta.
  A second limit stands on the settle a reconciler counts from another's detach: it reads that detach by the
  shard record's version its barrier and its write-back after the detach's return moved, never by the other's
  clock, so a reconciler that stops between its two write-backs leaves its return unread, and the settle counts
  from a tick behind the first survey that follows this reconciler's reading of the first. A fence that a
  reconciler makes counts its settle from the same place, a tick behind the first survey that follows the step that
  made it, in a restarted reconciler as well. A reconciler restarted while the loss reads unconfirmed
  ahead of the fence's first detach takes the fence's bound from its first survey, so each such restart postpones the
  alarm by at most one bound; behind that detach, whose mark the replacement receipt keeps, each wait ahead of the
  fence raises the alarm at once, in a restarted reconciler as well.
  A loss attempt and a same-volume takeover contend for one version of the displaced volume's record
  (DETACH-ENDS-FIRST). The barrier makes three writes, each at the version the fence's witness read: the shard
  record, the receipt, and the displaced volume's record (`Reconciler::bar` and `Reconciler::end_named` of
  `crates/kestrike/src/failover/reconcile.rs`). The third write ends the live entry of each host but the owner whose
  instance the step detaches, and it is the commit point. Each batch that detaches makes it, changed or not, so an
  attach entry parked at the earlier version refuses its condition as well. A takeover needs one record with the owner's mark and its
  own live entry, and the third write needs a record read ahead of that mark, so one of the two commits first and the
  other reads it. Where the mark commits first, the third write refuses and no detach goes out. Where the third write
  commits first, the parked mark refuses its condition, the takeover's fence reads the standby's entry ended in the
  record that its own writes are conditioned on, and every takeover on that entry refuses
  (ENDED-GRANTS-NOTHING). An ended entry stays ended, so that holds behind a flip, a hold, an abandon of the attempt,
  a rejection of its replacement, a reconciler that stops at any of these steps, and a detach whose reply is lost.
  The provider's `DetachVolume` names the volume and the instance alone, and no bound holds from its start to its
  effect: a detach that takes effect late finds no successor on the instance it names. That it acts on no
  attachment made behind the two listings that a new entry waits for rests on REQUEST-SETTLE and on
  DETACH-RELEASE, as the limits below say.
  The next reconciler resolves the attempt from the records. It flips over a volume that still reads lost, or it
  withdraws an attempt whose volume has read available again for the loss rule's own run of ticks, past the loss
  stage's bound. A withdrawal that stops at any of its own writes, or loses the reply of one, leaves a receipt that a
  later survey of any loop moves on by the same two counts: the created volume's record names the shard and the
  shard record names no spare. A rejected replacement ends in that way too over a volume that reads available, and
  waits for an operator over a lost one. Each of these ends writes the displaced volume's record back unchanged
  ahead of its first write of the shard record (`Reconciler::retire_spare`), so a third write still in flight then
  refuses its condition, and a planned transfer, which refuses beside a spare that awaits its flip, commits behind
  that write. A withdrawal counts toward the attempts' bound, behind which the shard waits for an operator. A shard
  whose pending receipt is unheld and has no named spare enrolls a standby over a volume that reads available. A host whose entry an
  attempt ended serves again only under a new attach entry, which a reconciler writes behind two listings without the
  host's instance. The first of them stands a settle time and a tick behind the start of the survey that follows the
  one that found the attempt's receipt moved or its spare gone, or that first read the shard behind the attempt, so
  it stands behind the request of any reconciler of the zone. No new entry of the shard is written ahead of that
  start, and one written later refuses where the receipt moved behind the survey that planned it.
  Ahead of each detach the fence reads the receipt, the shard record and last the displaced volume's record again,
  each at the version the barrier wrote (`Reconciler::barred_stands`), and then its own clock (`Budget::in_tick`): the
  last reading ahead of a request stands less than one tick past the survey's time, so less than one tick behind the
  barrier's first write, and a step without such a reading ahead of the barrier writes no fence mark, ends no entry
  and sends nothing. No check holds a thread that stands still between
  that last reading and its request.
  Six limits stand on this order. That a request acts on no attachment made behind those two listings is the row
  REQUEST-SETTLE of `docs/storage-assumptions.md`, which counts from the request's start, so it holds a request that a
  stopped thread sends late to that later start; what the listings show is the row DETACH-RELEASE of that record. No
  run proves either. The owner's
  own entry stays live through an attempt, so an owner that starts again between the barrier and the detach can lose
  its device to the detach; it retires on that loss, and the takeover's fence then ends its entry. An owner that hands
  the shard over behind the attempt is named standby on that entry again only once the settle time above has passed
  (`ZoneLoop::detach_reaches`), so a transfer back to it stands behind the request under REQUEST-SETTLE. A detach of an
  instance that a gone entry alone binds ends no entry. A volume whose attachments the attempt took and which then
  lists another state than `error` with no status value is neither flipped nor withdrawn by a reconciler that holds
  no evidence of its own detach: the
  shard waits under `Alarm(Fence)`. A loss that comes ahead of a stopped withdrawal's run of healthy ticks leaves the
  receipt over a retired spare, and the shard waits under `Alarm(Foreign)` for an operator. An owner's mark beside a named spare keeps the loss path
  closed, so where that standby is lost and the volume reads lost as well, the shard waits under `Alarm(Fence)` for an
  operator.
  The reclaim's detach, of an ended or a gone entry's instance, stands in the same order against the next attachment
  of that instance. It starts on a clock reading less than one tick past its survey's time, or is not sent
  (`Budget::in_tick`), and its witness is read behind that time. A host whose earlier entry on the volume closed takes a new entry
  one tick and a settle time behind the start of the survey that follows the one that found the entry gone, by the
  same count, in each reconciler and behind each restart. So a request of any
  reconciler acts ahead of the new attachment under REQUEST-SETTLE. Where the volume's listing shows the instance
  ahead of the reconciler's own attach request, the host takes no role until that count has passed again. Two cases
  stay outside: an attach request of another reconciler can act up to one tick behind the second of the two listings
  that a gone entry rests on, and an instance that it attaches and a detach takes again between two surveys starts no
  count.
  The gate that actuates the loss route stays closed outside tests and the lab. The change that opens it cites the case
  that runs both orders of the third write and the takeover's compare-and-swap
  (`docs/runbooks/failover/RB-activation.md`, step 2).
  An operator's hold on a created replacement counts from the commit of the shard record's write-back that the
  reconciler makes behind the receipt's hold (HOLD-BARRIER, `Reconciler::latch` in the same file). A flip that
  read the receipt ahead of the hold can commit until then. Where it does, the hold is lost: the shard stands on
  the replacement, the receipt still reads held at the shard record's own generation, and the reconciler whose
  write-back finds the flip reports the loss by name (`ReconcileError::HoldLost`). A reconciler that stops between
  the two writes reports nothing, and a later one reads the receipt as an earlier replacement's.
  At most one of the takeover's fence and the loss flip's fence runs on a shard. While the shard record names
  the spare that the replacement receipt of the next generation records as created, held or not, and the displaced
  volume's record holds no mark of the owner, the takeover's fence neither ends nor marks the attach of any
  displaced host, and its two writers read both records again ahead of their write (`reconcile::flip_pends`). The
  owner's mark closes the loss path until the takeover commits, and behind it the fence ends and marks every other
  displaced host. A naming of the spare that commits between that read and the write of the mark stands beside the
  mark: with one loop over the store the loss path then stays closed under `Alarm(Fence)` until the takeover
  commits, and no detach goes out.
- **A planned handoff.** The planned transfer of a serving tenure to its named standby: the owner drains,
  withdraws and writes the transfer (`crates/kestrike/src/failover/planned/machine.rs`, the module's
  documentation: "THE CUT RULE: the machine withdraws only on the acknowledgment of the certify it requested last, when the"
  acknowledged record meets the rule's conditions; `docs/runbooks/failover/RB-handoff.md`, the row
  Applies to / excludes: "A planned transfer of one shard to the standby its record names"). The transfer refuses
  while the shard record names a spare that awaits its flip, whose attempt detaches the named standby, and over a
  volume with a recorded modification, which the target's restart refuses (`admits_transfer` of
  `crates/kestrike/src/host/lane.rs`).
- **A recovery.** The next tenure's warm bootstrap, after a restart and after a takeover alike. It reads the
  checkpoint, the cut and the ancestry that the shard record names
  (`crates/kestrike/src/storage/volume/warm.rs`, the module's invariants:
  "SOURCE-LICENSES: a volume stages a warm bootstrap only from a [`WarmSource`], which names the checkpoint, cut and"
  "ancestry of a shard record, under the tenure's complete coverage fencing;").
- **A completed write.** A device write whose terminal is a successful completion
  (`crates/kestrike/src/storage/mod.rs`, the module's index of invariants:
  "Completed: every write of a fill's record reached a successful device terminal").
- **An acknowledged mutation.** A membership change whose record the tenure's suffix admitted: an INSERT, a
  REMOVE or a REPLACE. The suffix refuses a record before its acknowledgment where it cannot keep the promise
  that the acknowledgment would make (`crates/kestrike/src/storage/recovery/suffix.rs`, the module's
  documentation: "refuses an append before its acknowledgment when the promise it would make cannot be kept").
- **An acknowledged invalidation.** The term is defined at the owner's adoption. An INVALIDATE is acknowledged
  where the owner appended its entry to its acknowledged entries when it applied the acknowledged success of a
  coverage page write that carried the entry or committed the entry's page saturated, with that write in flight and its coverage open
  (`crates/kestrike/src/net/owner.rs`, the documentation of `Owner::cover_end`:
  "So `Done` alone does not mean an entry was acknowledged: the entries appended to `acknowledged` are the acknowledgment.";
  `NoAckBeforeAuthoritative` of the same file says it of `Owner::cover_commit`, the form of that step which a program
  calls, in words that stand in the tree that holds this record).
  The coverage layer and the owner differ on where the acknowledgment point lies. The coverage layer names
  its own point, the
  `Done` of a page write (`crates/kestrike/src/storage/cache/coverage.rs`, the module's invariants:
  "ACK-ON-COMMIT: [`Fencing::cover_page`] returns [`Progress::Done`], the INVALIDATE's acknowledgment point, only on"
  "the acknowledged success of its own compare-and-swap with the page's fence equal to the tenure's session."),
  and the owner says of that `Done` that by itself it acknowledges no entry, in the words of
  `Owner::cover_end` above. This record uses the owner's point, in the grid's row of an acknowledged
  invalidation as well.
  The store's acknowledged commit of the page write is needed and is not enough: the reply of a write that a
  drain of the mutations ended, or that a later `Owner::cover_pending` abandoned, acknowledges nothing
  (`crates/kestrike/src/net/owner.rs`, `Owner::drain`:
  "one reach [`Owner::cover_end`], acknowledges nothing, and a follow-up request it asks for, the saturated write";
  `Owner::cover_pending`: "its reply, should one reach [`Owner::cover_end`], acknowledges nothing").
  For an INVALIDATE that came over the wire the owner then attempts to queue one INVALIDATED for each session
  whose request holds the entry, for the wire asker that the session's held row retained: a same-session
  INVALIDATE for a held entry replaces that asker only with
  a higher session sequence (`crates/kestrike/src/net/owner.rs`, `hold_invalidation`:
  "Datagrams reorder, so the owner answers the same-session INVALIDATE for an entry with the highest session sequence; a wire asker also takes a local row's slot.").
  A full reply ring refuses the INVALIDATED. The ring drops an answer that it refuses
  and counts the drop (`crates/kestrike/src/net/serve.rs`, `queue_reply`:
  "a full ring, or a peer outside the core, drops it and counts the drop"). The owner keeps,
  while the asker's session is its peer's active one, an
  INVALIDATED that its asker's full reply ring refuses: it offers the answer again behind each poll's send
  until a ring takes it, and it drops the answer unsent, with each INVALIDATED a ring took and has not sent,
  where it retires the asker's peer, at a replaced session, at a withdrawn or closed authority and at its
  close; behind a latched device loss a send round withholds the answer a ring took, as it withholds every
  INVALIDATED there. The documentation of `Owner::cover_end` states the keep. The owner can also answer a wire
  INVALIDATE with an INVALIDATED and no page write. It does so only where the owner's pending rows for the
  page, including those still awaiting removal, contain no row for the same entry, the removal succeeds in
  that call, and the page value of an acknowledged page write of its tenure
  already blocks the entry, a coverage write or the fence write by which the tenure took the page over: that
  answer appends no entry, and it rests on the
  committed page value that the tenure's fencing adopted from that write's acknowledged reply, which blocks the
  versions it names whether or not an owner acknowledged an INVALIDATE that named them
  (`Owner::hold_invalidation` and
  `Fencing::acknowledged_blocks` state the rule, as COMMITTED-REPEAT). The owner also
  acknowledges, with the commit of a page write that committed its page saturated, each entry held on that
  page behind its object's removal, whether or not the write carried it: a saturated page blocks every version of every key on it, so the
  committed page covers each such entry (the documentation of `Owner::cover_end` states it).
  A page and a tenure's coverage hold intervals of one key that touch or overlap as their union, which holds the
  versions of those intervals and no other. Past four runs of one key the owner keeps their hull, and where the
  hull falls depends on the count of runs.
  An INVALIDATE that the owner made
  locally has no wire asker and takes no reply. A coverage write that committed and that the owner did not
  adopt is no acknowledged invalidation. It is the second case of the tenth entry of the decisions
  (`docs/DECISIONS.md`, the decision that opens "An INVALIDATE that was never acknowledged":
  "a coverage write that committed whether or not it was acknowledged"), which the rule on the fenced coverage
  in the section on the fifth exclusion states.
  The term does not turn on whether an INVALIDATED was sent or received.
- **A published checkpoint.** A checkpoint whose Publish committed, so the shard record names its slot
  (`crates/kestrike/src/storage/checkpoint.rs`, `VerifiedBeforePublish`: "so a published slot names the whole cut").
- **Eligible.** An entry is eligible when it belongs to the eligible membership that this record states below.

`crates/kestrike/src/storage/mod.rs`, the module's index of invariants, gives the scope of the live
acknowledgements: "Acknowledgements apply to the live storage that performed each operation". What a later
tenure keeps of them is what the grid states.

## The grid

Each cell names the invariant or the property that states the guarantee, its place, and the assumptions the
guarantee rests on. No cited place gives a cell's assumptions as a list. This record derives each list from the
premises that the cell's cited places name, from the commands that the column's sequence issues and from the
rules below, and writes it in the order of `docs/storage-assumptions.md`. The rules stand here once.

A cell's list is not the whole of what its guarantee rests on. It holds what the cell's cited places name and
what the rules on the warm load, on the volume and the published checkpoint, on a second write of one place, and on the END premises give.
What the other rules give holds beside every list it applies to and is written in no cell:
GATE-BEFORE-MEDIUM, RESTORE where the store was rolled back, the model's lineage registrant set, the three rows that a planned handoff's
rule names, and the crash column's premises for an outgoing owner's restart. The rules on the END premises also
give a cell across a crash premises that no cell holds. Where the restart takes its lineage arm, END-foreign
and NEW-EXCLUSION hold beside the list for the other host whose key that arm preempts. Where the crashed
tenure began by a takeover or by the lineage arm, the premises of that fence hold beside the list.
DEPLOYED-COMPOSITION, which the
head of this record gives to every guarantee, holds beside every list as well.

- Every recovery reads the medium behind the fence gate, so it rests on GATE-BEFORE-MEDIUM
  (`crates/kestrike/src/storage/volume/warm.rs`, SOURCE-LICENSES:
  "coverage fencing; the gate value then licenses the reads, as it licenses every medium command").
- A cell whose recovery loads entries rests on what the warm load rests on: DURABLE and S2 for the units it
  reads, STORE-CONTRACT for the shard record that names them, EXPIRY-CLOCK for the conversion of each entry's
  expiry (`crates/kestrike/src/storage/portable/mod.rs`, the module's documentation: the portable pair is one
  "which carries a binding's expiry across a crash, restart or host replacement in physical time"), and
  ONE-SLOT-COUNT for a tenure that reads another tenure's history (the row of that name in
  `docs/storage-assumptions.md`: one effective pool slot count for each such tenure, at most the volume layout's
  entry cap, which a start of the owner program checks, and two bounds for the reader: at least as many
  payload units as the writer had and no larger a clean reserve. The startup plan check does not compare these
  values with the history writer's. The planned checks in that row use the serving owner's limits to judge a
  transfer target or a proposed next start). The row EXPIRY-CLOCK of `docs/storage-assumptions.md` names three
  clock premises that the repository does not establish. The converted deadline is bounded until the host's
  first suspend: a serving tenure ends at the first deadline pass behind a suspend that its serving clock
  detects, and the next incarnation's load converts each stored pair again, while a suspend under that clock's
  detection, 1 microsecond plus the gap between its two reads, is served late by its length. That clock
  detects a suspend shorter than 50
  microseconds up to 50 microseconds behind its last reading of both clocks, and until then an object is served late
  by less than the suspend's length. The conversion grants a backward error of the
  recovering host's clock as extra life where the error is at or below the age of the youngest pair that the
  load keeps, with the widths of the two readings added: it refuses a backward step only where the reading's latest bound lies below the earliest bound
  that a pair was written from.
- A cell that rests on STORE-CONTRACT rests on RESTORE as well where the store was rolled back.
- A recovery that follows a takeover or a planned transfer reads the volume that its predecessor wrote, so its
  cell rests on SAME-VOLUME. A cell whose recovery loads a published checkpoint, alone or under a suffix chain,
  rests on PUBLISH-INTERVAL (`crates/kestrike/src/storage/checkpoint.rs`, the documentation of `publish`: a
  replacement inside the caller's interval lets
  "the write name a cut taken before the replacement, so the checkpoint may omit live members").
- A tenure writes each block of the journal and each checkpoint slot at most once, on every reach and every
  kind of device, so the cells below across a crash and across a host loss need no premise on a second write
  of one place (not kept: a journal that turns and a checkpoint slot that the settled set names no more can
  each be written again with other bytes, by reading the paths of that reuse, and no loss by it is shown;
  the change to one write a place carries it). A resend of the same bytes at their own place is no second
  write. As the code stands, a cell whose recovery reads the journal or a published checkpoint rests on
  COMPLETED-LANDS-NO-LATER. A tenure writes a unit of the journal again (`SuffixLog::turns` of
  `crates/kestrike/src/storage/recovery/suffix.rs`) and a
  checkpoint slot again (`PossiblyNamed::reuses` of `crates/kestrike/src/storage/checkpoint.rs`), each behind the
  posted success of its own earlier write there. If that earlier write landed after its completion, it could take the
  place of the newer one.
- Each road to a new tenure has its own step that ends the open writes of the tenure ahead of it, and a cell
  names the premise of its column's step. The section on END in `docs/storage-assumptions.md` holds the table of
  the roads and what a late landing costs where a premise fails. No cell names END-self, which was measured
  false.
- Across a crash that ended the owner's process the step is assumed to be the first disable of the controller behind the kill, by a start's proof
  under a mark of the running boot or else by the first connect behind the kill, each only where it finds
  the controller enabled, whether or not its start goes on to serve, and the cell names
  STOPPED-ENDS-LANDING; on a host with no IOMMU, which its configuration then lists as such, the mark of the
  boot holds the restart until a start's proofs lift the mark or the host boots again (`docs/runbooks/failover/RB-hold-device.md`, the section on
  a start that the mark of the boot refuses). Behind an orderly end the step is the ended owner's own drain, on the same premise.
  Behind the end of one owner whose process lives on beside other owners of the drive, the step is the drain of
  its range with the controller enabled, on the premise COMPLETED-LANDS-NO-LATER. The
  self preempt behind either settles who holds. It
  names the own key alone, so it preempts no other registration and the cell names no
  NEW-EXCLUSION (`crates/kestrike/src/storage/device/reservation.rs`, `ReservationCommand::PreemptAndAbort`:
  "naming the own key as both CRKEY and PRKEY"). The related property at a restart's fence is
  NoPredecessorEffectAfterFB (`crates/kestrike/src/oracle/ownership.rs`, the monitor's first rule: at restart
  "fences, the related restart property is the Tenure model's"
  "`NoPredecessorEffectAfterFB`, which bounds late landings of writes an" ended incarnation issued before the
  fence). Where the restart takes its lineage arm, that disable or that drain is still assumed to end
  the own earlier writes, and
  END-foreign and NEW-EXCLUSION hold beside the list for the host whose key the arm preempts
  (`crates/kestrike/src/failover/restart.rs`, step 5: the "restart takes the lineage arm of steps 6 to 9").
  A tenure that began by a takeover or by the lineage arm was
  fenced against another host's key, and its later same-host restarts end the writes of its own host alone. So
  across a crash of such a tenure the premises of that earlier fence still hold its deposed predecessor off,
  beside the cell's list: END-foreign and NEW-EXCLUSION, and FENCE-EXCLUSION as well where the fence was a
  takeover's.
- Across a host loss the step is the detach of the lost host's instance and two complete listings that omit it,
  ahead of the takeover's write and its preempt. The cell names FENCE-EXCLUSION, and END-foreign and
  NEW-EXCLUSION for the preempt beside it.
- Across a planned handoff the step is the outgoing owner's own wait. It sends its transfer write only behind the
  posted success of each payload and checkpoint write of its tenure (`Planned::wrote_out` of
  `crates/kestrike/src/failover/planned/machine.rs`), so the cell rests on COMPLETED-LANDS-NO-LATER for the end of
  those writes. The target's preempt of its key stands behind the wait, with END-foreign for a write and
  NEW-EXCLUSION for a later command. Where such an end is missing no transfer goes out: a tenure with a write that
  ended otherwise sets its own roll at a transfer request. A cell of this column whose recovery loads the outgoing
  owner's checkpoint or suffix rests beside its list on TRANSFER-KEEPS-MANIFEST, CUT-EVIDENCE-CURRENT and
  HANDOFF-BUILDS.
- A cell that rests on the preservation model's fence rests on the model's lineage registrant set as well, a
  premise with no row, which the section on END in `docs/storage-assumptions.md` names; the head of that record
  says how a claim cites it.
- A cell that cites a result of the preservation model or of the suffix model rests on the model's END
  (`quint/README.md`, the preservation model's premises:
  "`END` in the model is END-self and END-foreign together."). For a start of production END says that every
  attempt of an earlier tenure has ended at the fencing boundary, whichever step ended it. So such a cell takes
  END from the step of its column, and its list names that step's premises. The model also uses END at a barrier
  inside a tenure, which production does not run.
- A cell that rests on END-foreign rests on the premise whole, as its row of
  `docs/storage-assumptions.md` states it:
  "a successful Preempt-and-Abort that names the registration of another key of the lineage ends every attempt that registration submitted before it".
  The code states less of its own command, the abort of those that remain at the controller
  (`crates/kestrike/src/storage/device/reservation.rs`, `LineagePreempt`:
  "ended attach's key. The completion guarantee covers the preempted registration's earlier commands that remain at"
  "the controller."), and leaves a late landing to
  three carriers (`crates/kestrike/src/storage/volume/fence.rs`, ADMISSION-CAPABILITY:
  "so the recovery order after the boundary, the record checks and the preservation mechanism carry the residual of an earlier registration's effect that is already past the controller").
  That abort and those carriers establish neither the premise nor
  the retention that a model result carries under it (`quint/README.md`, the preservation model's premises:
  "freed unit. Without `END`, a live older attempt can revert a reused payload"
  "unit, row unit or journal block, so no design over a finite set of reused" "units retains S.";
  `QuarantineUntilBarrier` of `crates/kestrike/src/storage/checkpoint.rs` takes the next tenure's start for the
  barrier under END, so that tenure starts with an empty quarantine). The ninth decision lets no
  claim read the premise as established, and it withholds a claim where the production preempt does not carry
  the claim's path to the model's fence (`docs/DECISIONS.md`, the decision that opens
  "END-self, END-foreign and NEW-EXCLUSION stay external assumptions": "no claim reads the premise as established",
  and "a claim whose path that difference does not carry to the model's fence is withheld"). A decision of
  2026-12-28 narrows it: a claim names the premise of its road's step, and none names END-self. The row
  END-foreign of `docs/storage-assumptions.md` names the difference between the premise and the code's
  abort.
- Where the shard record still names the outgoing tenure after a refused or unknown transfer, the outgoing
  owner restarts on its own host, and that recovery rests on what the column of a crash names.
- The row of an acknowledged invalidation stands apart from the rules above on the warm load, on the volume,
  on the published checkpoint and on the END premises. It rests on the store's coverage and reads no volume,
  so its cells name STORE-CONTRACT alone, and those rules give them nothing. The repository's shard-record
  writers keep the page count set at creation (`crates/kestrike/src/failover/records.rs`, `ShardRecord`:
  "the page count `B` and cap `C_page` fixed at creation"), and the coverage writer preserves the page's prior
  blocked set on replacement (see the item on a version left out by the fenced coverage, in the section on the
  fifth exclusion); STORE-CONTRACT alone requires neither.
  Its cells cite the coverage's
  own rules, the fencing of every page and the coverage model, which are reads and writes of the store
  (`crates/kestrike/src/storage/cache/coverage.rs`, the module's invariants:
  "CARRY-FORWARD: a coverage write an earlier tenure submitted either commits before a successor's fence"
  "commits, and the fence's read carries its entry, or fails its version condition. So every INVALIDATE an"
  "earlier tenure acknowledged is in a successor's coverage once the successor fenced every page."). The rule
  on RESTORE holds for the row as for every cell that rests on STORE-CONTRACT.

The losses under a row stand in the section on losses, each with its recorded cause.

| What | Across a crash | Across a host loss | Across a planned handoff |
| --- | --- | --- | --- |
| A completed write | The write is on the volume. `crates/kestrike/src/storage/recovery/mod.rs`, the premise under NO-REISSUE: "a `Written` terminal stands for persistence under the profile's completion-without-volatile-cache assumption". `crates/kestrike/src/storage/device/profile.rs`, the landing rule: a write whose range qualifies "leaves all old or all new" "bytes in its range after a crash, a reset or an error status". Each read checks the identity and the checksums of what it hands out, and what it serves behind a write of the earlier incarnation that lands late then depends on the check of each chunk (`crates/kestrike/src/failover/restart.rs`, NoPredecessorEffectAfterFB: a landing that passes the read's checks "carries that entry's own identity and checksummed bytes"). The first two statements rest on DURABLE, STOPPED-ENDS-LANDING and S2 (not kept, as the rule above on a second write of one place says: as the code stands they rest on COMPLETED-LANDS-NO-LATER as well). The statement on a late landing rests on the read's check of an entry's identity, whose session comes from the tenure's own acknowledged write of the shard record (`crates/kestrike/src/failover/restart.rs`, NoEpochReuse: "the session comes only from the acknowledged success of this attempt's own bump"), so it rests on STORE-CONTRACT as well. | `quint/README.md`, the premise DURABLE of the preservation model: a completed write and a landed attempt "is on the volume, and host loss reverts none of them"; and `AttemptsAgree`: "Every pending attempt targets a quarantined unit or the unit its own write owns." Rests on DURABLE, END-foreign, NEW-EXCLUSION, SAME-VOLUME, FENCE-EXCLUSION and S2 (not kept, as the rule above on a second write of one place says: as the code stands the cell rests on COMPLETED-LANDS-NO-LATER as well). | "not stated" as a statement of its own for a handoff. Its ground is stated by places that speak of no one event: a completed write's persistence (`crates/kestrike/src/storage/recovery/mod.rs`, the premise under NO-REISSUE: "a `Written` terminal stands for persistence under the profile's completion-without-volatile-cache assumption"), and the target's attach of the volume that its predecessor wrote (SAME-VOLUME in `docs/storage-assumptions.md`). The planned exit machine holds the withdrawal of a transfer until each payload and checkpoint write of the tenure has a posted success (`Planned::wrote_out` of `crates/kestrike/src/failover/planned/machine.rs`, named with no quotation); that rule states nothing of what a completed write keeps. The suffix model runs one recovery after a transfer (`quint/README.md`, the suffix model: "the recovery after the transfer, the target's or the" "outgoing owner's same-host restart after a refused or unknown transfer, is" "`recover`, which then records `handoffRecover`."). No cited place carries this row's cells across a crash and across a host loss over to a handoff. |
| An acknowledged mutation | A whole record that stands before its suffix's first hole replays at the restart's recovery, whether or not its writer saw the completion of its block. The suffix model states its properties for a successor (`quint/README.md`, the suffix model: the successor's fence ends the "attempts, and its recovery replays the checkpoint and then every suffix of" the chain from the cut); this cell applies them to the restart because the restart stages the same warm bootstrap (`crates/kestrike/src/storage/volume/warm.rs`, the documentation of `WarmSource`: "A restart or takeover mints one from the record it completes on, under the session its own acknowledged write" "activated, so the value licenses the bootstrap (SOURCE-LICENSES)."). The properties, in `quint/README.md`, are `ReplayReflectsCut` ("A recovery loads only acknowledged entries, and every checkpoint entry it does not load is excluded by a whole tombstone or superseded by a later level") and `Retained` ("Every entry live at the last durable block recovers unless a whole tombstone excludes it, a later level superseded it after its removal, a block of its suffix before its insert is not intact on the medium, or a block of its own insert is not intact"). `crates/kestrike/src/storage/recovery/delta_replay.rs`, the module's documentation: "FRONTIER: In any suffix, each REMOVE, including the REMOVE half of a REPLACE, in a record that decodes whole" "excludes its identity before the suffix's first hole and behind a damage hole. An identity names one" "incarnation. A tail hole ends its suffix's exclusions." and "An INSERT applies only before its suffix's first hole." with "Replay counts the inserts it drops behind damage and drops the records behind a tail." For the exception that a REPLACE made to FRONTIER at `b36a341437d3` and `399ab7e0`, here and in the exclusion table, see the section on the recorded removal. An acknowledged record behind a hole that the replay classes as the tail is lost as the unflushed tail, which the section on losses states; the suffix bounds how many records that can be (`crates/kestrike/src/storage/recovery/suffix.rs`, REFUSE-BEFORE-ACK: "`uncertified` blocks past the certified end, so the records a replay could count as unflushed tail stay bounded"). `Retained` speaks of the entries a replay computes, and that bound of the records a replay could count as tail; neither speaks of what a load installs (`quint/README.md`, the suffix model: "damage hole, so `Retained` and the `RecoveredIntact` exception describe the" "entries a replay computes."). A warm load installs the replay's entries only where it does not refuse, and its conversion omits an entry that the fenced coverage covers, a pair that every later load judges expired too and a binding published live-only (`crates/kestrike/src/storage/volume/warm.rs`, RETAINED-OR-REFUSED: "RETAINED-OR-REFUSED: each admitted entry is retained, omitted as expired or live-only, or refused. An entry is", "`(key, version)` the tenure's fenced coverage covers, or a record of version 0 whose key the coverage", and "The omission applies alike to a checkpoint entry and to a" "certified suffix's insert."). The section on losses holds both, in the loss of an entry that the load's conversion omits and in the loss of a refused warm load. Rests on DURABLE, EXPIRY-CLOCK, STORE-CONTRACT, ONE-SLOT-COUNT, PUBLISH-INTERVAL, STOPPED-ENDS-LANDING and S2 (not kept, as the rule above on a second write of one place says: as the code stands the cell rests on COMPLETED-LANDS-NO-LATER as well). | The successor's recovery replays the suffix chain. `quint/README.md`, the suffix model: the open block does not pass to the successor. In this tree's model, between `lose` and the fence, `land` can write a pending block of the command outstanding at loss. A `load` can leave such attempts pending past its fence; under this cell's fence premise, as in `recover`, the successor's fence ends the "attempts, and its recovery replays the checkpoint and then every suffix of" the chain from the cut; `Retained`, `ReplayReflectsCut` and `UncertifiedBounded` ("The head runs at most `UNCERTIFIED` blocks past the certified end, so the acknowledged records a replay could count as an unflushed tail stay bounded") state what the model's recovery loads and bound the records a replay could count as tail. What the successor's warm load installs can be less than the entries a replay computes, as the cell across a crash says. Rests on DURABLE, END-foreign, NEW-EXCLUSION, EXPIRY-CLOCK, STORE-CONTRACT, SAME-VOLUME, FENCE-EXCLUSION, ONE-SLOT-COUNT, PUBLISH-INTERVAL and S2 (not kept, as the rule above on a second write of one place says: as the code stands the cell rests on COMPLETED-LANDS-NO-LATER as well). | `quint/README.md`, the suffix model's `HandoffCutIsExact`: "The recovery after a planned transfer loads exactly the membership at the withdrawal", the exit's checkpoint and the sealed suffix certified through the head, "unless a fault damaged a block from the cut to the head and the replay reports damage"; and `TransferAtCertifiedHead`, named with no quotation: the planned transfer needs the certified end at the head, the durable end of the sealed suffix, with no record in the open block. `crates/kestrike/src/failover/planned/machine.rs`, THE CUT RULE: "W3: the newest suffix position is settled at the certified end, and the record's own-session suffix is" certified at that end or, where the record holds no suffix, the record's cut is at that end. The section on the membership at the withdrawal names what the target's load omits beside the model's property. Rests on DURABLE, END-foreign, NEW-EXCLUSION, EXPIRY-CLOCK, STORE-CONTRACT, SAME-VOLUME, ONE-SLOT-COUNT, PUBLISH-INTERVAL, COMPLETED-LANDS-NO-LATER and S2. |
| An acknowledged invalidation | The versions that the INVALIDATE names stay out. A purge that the owner never acknowledged, sent while the owner was dark, may still read as present behind a warm return: no acknowledged invalidation is lost, and an unacknowledged one is not promised; an INVALIDATE whose coverage write may have committed is the row of an ambiguous outcome. In this record's words the purge is an INVALIDATE, the dark owner one that is down between its crash and its restart, and the warm return a restart whose warm load restores the earlier binding. The boundary UNRECORDED-INVALIDATE, in the section on the fifth exclusion, states the case with every condition, and for a host loss as well: it also requires that the recovery reads no whole record of the removal in the suffixes from the cut and that no checkpoint it loads reflects the removal. The sentence on the purge rests on the decision in `docs/DECISIONS.md` that opens "After a crash or an unplanned host loss". `crates/kestrike/src/storage/cache/coverage.rs`, the module's invariants: "ACK-ON-COMMIT: [`Fencing::cover_page`] returns [`Progress::Done`], the INVALIDATE's acknowledgment point, only on" the acknowledged success of its own compare-and-swap of the coverage page. That place names the acknowledgment point of the coverage layer, and the owner says that `Done` alone acknowledges no entry (`crates/kestrike/src/net/owner.rs`, `Owner::cover_end`: "So `Done` alone does not mean an entry was acknowledged: the entries appended to `acknowledged` are the acknowledgment."). This row uses the owner's point, which the section on words defines, and cites ACK-ON-COMMIT for the committed page write that the owner's acknowledgment follows. `crates/kestrike/src/failover/restart.rs`, step 9: `Fencing::fenced` fences "every coverage page under the new session", "so the acknowledged invalidations" precede the tenure's service. `crates/kestrike/src/storage/volume/warm.rs`, RETAINED-OR-REFUSED: the load omits a "`(key, version)` the tenure's fenced coverage covers". The owner's removal ends an object and a fill at version 0 and at every version at or below the interval's high end, and one above it that the key's coverage with the interval in it excludes, and it leaves one at a nonzero version above the high end that this coverage admits (`crates/kestrike/src/net/owner.rs`, `Owner::invalidate_interval`); a removed version outside the interval is a removed entry, under the row of an acknowledged mutation where the suffix admitted the removal's record. The acknowledgment confirms the fence of the interval and not that the key is empty. Rests on STORE-CONTRACT. | `crates/kestrike/src/storage/cache/coverage.rs`, CARRY-FORWARD: every INVALIDATE an "earlier tenure acknowledged is in a successor's coverage once the successor fenced every page". `crates/kestrike/src/failover/takeover.rs`, step 9: the takeover fences every coverage page under the new session, "so the acknowledged invalidations precede the tenure's service". `quint/README.md`, the coverage model's `FencedCoverageComplete`: "A tenure that fenced every page covers every INVALIDATE an earlier tenure acknowledged." Rests on STORE-CONTRACT. | `crates/kestrike/src/failover/planned/machine.rs`, THE CUT RULE: "W4: the newest coverage reading, fed after mutations stopped, shows no write that can still be acknowledged". The drain acknowledges nothing it still holds (`crates/kestrike/src/net/owner.rs`, `Owner::drain`: "Entering `DrainStage::Mutations` drops the held INVALIDATEs unacknowledged"), and the target fences every coverage page in its own restart, as across a crash. Rests on STORE-CONTRACT. |
| A published checkpoint | The recovery reads the slot that the store names, and that slot holds the published capture. `crates/kestrike/src/storage/checkpoint.rs`, the module's invariants: "`RootNamedByStore`: [`SlotReader`] reads only the slot `ck` names and the delta blocks of the record's ancestry"; `ReservedBeforeWrite`: "so no unit of a slot the store may name is written (`SlotNotOverwrittenWhileNamed`)"; `VerifiedBeforePublish`: "so a published slot names the whole cut". `quint/README.md`, the prefix model: `NamedSlotHoldsItsCapture` ("The slot the store names holds the units of the capture its Publish published.") and `NoStaleLoad` ("A warm recovery loads the named capture's own units."). Rests on DURABLE, EXPIRY-CLOCK, STORE-CONTRACT, ONE-SLOT-COUNT, PUBLISH-INTERVAL, STOPPED-ENDS-LANDING and S2 (not kept, as the rule above on a second write of one place says: as the code stands the cell rests on COMPLETED-LANDS-NO-LATER as well). | `quint/README.md`, the preservation model: `Retained` ("Every possibly named cut's rows and eligible payloads, and outside a store restoration the named cut's, are on the media or on a damaged unit (retention across host loss)."), `LossIsFaultLocal` ("Recovery loads every eligible entry of the cut whose row unit and payload unit are undamaged."), `NoResurrection` ("Recovery loads only entries eligible at the cut, and no entry a later fill of its key superseded.") and `RecoveredInstalled` ("Recovery installs exactly the entries it reports recovered."). The model's index states the condition: "BGR is qualified at the stated bounds, conditional on `END`, NEW-EXCLUSION," "DURABLE and EXPIRY-CLOCK, on RESTORE for the rollback cases, and on the durable" "lineage registrant set the fence reads from tenure arithmetic". The model's recovery checks each payload unit, and the warm load reads none. The model's journal holds tombstones alone, and the code's replay also applies each whole INSERT that stands before its suffix's first hole, an entry that the rows of the cut do not name. The section on the eligible membership names these differences. The preservation model's `NoResurrection` rules out the earlier entry after a later fill of its key; the model refuses a refill while the evicted entry's tombstone is pending (`quint/README.md`, Definitions: "a replacement follows its" "predecessor's frontier tombstone, invalidation or expiry."). In the code, if the later fill's REPLACE never lands and its block reads as the unflushed tail, neither half applies, so a successful takeover can restore the earlier checkpoint entry if the rest of the replay keeps it and the warm load does not omit it (not kept as the only such case: if the later fill follows an eviction and neither the eviction's REMOVE nor the fill's INSERT lands, neither record applies, and the earlier entry can come back in the same way, by refillNeitherLanded; the change that holds a fill back while the removal record of its key's former entry is not durable carries it) (`crates/kestrike/src/storage/recovery/delta_replay.rs`, CHECK-BEFORE-APPLY: "and a record" "only when whole"; `crates/kestrike/src/storage/volume/warm.rs`, RETAINED-OR-REFUSED: "Every other admitted entry restores"). Rests on DURABLE, END-foreign, NEW-EXCLUSION, EXPIRY-CLOCK, STORE-CONTRACT, SAME-VOLUME, FENCE-EXCLUSION, ONE-SLOT-COUNT, PUBLISH-INTERVAL and S2 (not kept, as the rule above on a second write of one place says: as the code stands the cell rests on COMPLETED-LANDS-NO-LATER as well). | `crates/kestrike/src/failover/planned/machine.rs`, THE CUT RULE: "W1: the tenure's possibly named set settled to the record's checkpoint" and "W2: the record names the checkpoint of this drain's acknowledged Publish". `quint/README.md`, the suffix model's `TransferNamesOwnCheckpoint`, holds that the record at every planned transfer names a checkpoint cut at the tenure's start or above, with no pass under way. The transfer write keeps what the recovery reads: `quint/README.md`, the tenure model's handoff schedule, says that it keeps the shard record's "checkpoint, cut and suffix chain, which the suffix model's recovery reads" unchanged. `TransferKeepsRecord` of `quint/suffix.qnt`, which this record names and does not quote, checks that premise for the suffix model's `transfer` over the checkpoint, the cut and the suffixes of earlier tenures, on the schedules of `drainStep`, which leaves out `landAsked`, and the transfer writer's Rust tests carry it for the code's write. Rests on DURABLE, END-foreign, NEW-EXCLUSION, EXPIRY-CLOCK, STORE-CONTRACT, SAME-VOLUME, ONE-SLOT-COUNT, PUBLISH-INTERVAL, COMPLETED-LANDS-NO-LATER and S2. |

Three notes on the grid, each from a cited place.

- The retention across a host loss is conditional, and its preservation runs stand under `blocked`.
  `quint/README.md`, the preservation model's evidence state:
  "`verification/quint/expected.json` blocks each run on the END provider" contract and on the difference
  between the runtime's holder-only preempt and the model's fence. The section on END in
  `docs/storage-assumptions.md` names those open items. The suffix model, which the cells of an acknowledged
  mutation cite, states its own premises and does not establish them (`quint/README.md`:
  "The model states and does not establish END, DURABLE and NEW-EXCLUSION, as" the preservation model does).
- The suffix model states more of a damaged suffix than a load installs. `quint/README.md`: the suffix model's
  `Retained` loses to a damaged certified block only the entries that depend on it, and the Rust warm load refuses the
  whole "slot on any damaged suffix history". In the tree that holds this sentence the model refuses such a load too,
  and `Retained` speaks of the entries that it computes. The section on losses states what the code does. A hole that the replay
  classes as the tail is no damaged history in that sense: by itself it refuses no load, as the loss of the
  unflushed tail states.
- The suffix model reads a followed suffix as the code does. In the tree that holds this sentence its load reads a
  suffix that a later tenure's suffix follows below its certified end and no further (row `suffix-closed`), and its
  property `ClosedEndExact` says that each later load that installs takes from that suffix exactly the records that the
  load which established the end took. It speaks of that suffix's records and of no answered INVALIDATE, which its
  coverage page holds. The property is
  a `bounded check` over chains of up to four tenures (record `suffix-closed-end-model`), and 26 committed traces of
  the model agree with the code through every restart of their chain, a `simulation result` (record
  `suffix-chain-trace-correspondence`).
- A recovered entry is served under the read's checks (`crates/kestrike/src/storage/mod.rs`, the module's index
  of invariants:
  "IDENTITY-BEFORE-BYTES: a volume read exposes payload bytes only as chunks whose crc32c matched the header's table").

## The recorded removal

A recorded removal excludes its identity when replay decodes its record whole (not kept: behind a hole that
ends as the tail a whole record excludes nothing, by
a_block_lost_in_a_completed_command_is_damage_under_a_later_command_and_the_tail_under_its_own_command_alone;
the change to one journal block a command carries it). As the code stands, it does so ahead of its suffix's
first hole or behind a damage hole, except that at `b36a341437d3` and `399ab7e0` a REPLACE did so only if
its new entry passed the reader's limits and session check. The
module's documentation at the commit this record cites states the rule without that exception
(`crates/kestrike/src/storage/recovery/delta_replay.rs`, the module's documentation:
"FRONTIER: In any suffix, each REMOVE, including the REMOVE half of a REPLACE, in a record that decodes whole"
"excludes its identity before the suffix's first hole and behind a damage hole. An identity names one"
"incarnation. A tail hole ends its suffix's exclusions.").
A removal whose record never reached the medium adds no tombstone, so its entry is not excluded by it: an entry
that the rows of the cut name stays eligible where no other exclusion of the membership applies
(`quint/README.md`, the preservation model's definitions: an eviction whose
"tombstone never reached the media leaves its entry in S, and its payload" "unit stays held."). An entry that a
whole INSERT of a suffix brought in is no member of the eligible membership, as the section on the eligible
membership states; what a recovery keeps of one stands in the row of an acknowledged mutation. The sentence on
the unit is the model's; the row below states when the code returns a retired slot.

The guarantee rests on a rule on when service may return a retired slot. A returned slot holds no right.
While admission is open, a slot whose position names a block of the suffix returns only once that block lies
below both the durable prefix and the certified end that the store acknowledged (not kept in every state:
the row EXCLUSION-BEFORE-REUSE below names the two in which service goes by the checkpoint's cut in the
place of that end; no slot that came back too early is shown by it); a lost reply, an
issued request and a deadline return none. Where the certifying write committed and its reply was lost, the
tenure's own later read of the shard record returns the raised end, and the tenure's next store step over that
read adopts it (`certain_end` in `crates/kestrike/src/storage/checkpoint.rs`, called by `lends` in
`crates/kestrike/src/host/duties.rs`). A slot at `NO_RECORD`, the position of a retirement while the
suffix holds no recorded removal, waits on no block and returns at any prefix, and the reserved word
`UNSTAGED` does not return (`crates/kestrike/src/storage/recovery/durable.rs`, the module's documentation:
"[`NO_RECORD`] marks a slot that waits on no block, and [`UNSTAGED`] is a reserved word that [`reusable`] refuses while admission is open").
Once its call observed admission closed, the function that applies the rule returns every slot with no right
left, whatever its position, as the row below states. The rule is no storage assumption, so
`docs/storage-assumptions.md` leaves it out.

| Rule | Stating places | Difference | Rests on |
| --- | --- | --- | --- |
| EXCLUSION-BEFORE-REUSE | `crates/kestrike/src/storage/recovery/mod.rs`, the module's invariants: "EXCLUSION-BEFORE-REUSE: a resident retirement's position is `NO_RECORD`", or the suffix position of the newest recorded removal; the same rule admits a slot whose position names a block only once that block lies below both the durable prefix and the certified end that the store acknowledged, in words that stand in the tree that holds this row (not kept where the shard record's cut stands above the certified end of the tenure's own first suffix, or where the record holds no suffix of that tenure: `certain_end` in `crates/kestrike/src/storage/checkpoint.rs` then supplies the cut; `certify_to` keeps the greater of its prior end and the cut, and slot service compares the block with the lower of that end and the durable prefix, by reading, no run, and no loss of cached data from earlier reuse is shown here; the change that holds a slot until the certified end carries it). `crates/kestrike/src/storage/recovery/durable.rs`, `reusable`: while admission is open a slot whose record is needed returns only once the block naming it lies below the bound that the caller passes, in words that stand in the tree that holds this row; the function takes a flag for closed admission, "with `closed` when the call observed admission closed under the gate". | The two agree once admission is closed. While admission is open, `reusable` compares the position with the one bound that its caller hands it, and slot service hands it the lower of the durable prefix and the end that the tenure adopted, which is the acknowledged certified end or the checkpoint's cut where that stands higher (the field `under` of `crates/kestrike/src/storage/release.rs`). The rule's text in `crates/kestrike/src/storage/recovery/mod.rs` names both bounds and holds the close clause: "once a service call observed admission closed, a slot is admitted at zero rights whatever its position". `reusable` admits every slot with no right left once its call observed admission closed, whatever the slot's position: the last clause of its contract admits a slot at zero rights where `closed` holds. The index of invariants in `crates/kestrike/src/storage/mod.rs` states the close clause and its ground in words: "and after a pool-gate holder observes close it returns held slots, since every later fill write meets the `SeqCst` cutoff". | DURABLE: a block enters the durable prefix at its `Written` terminal (`crates/kestrike/src/storage/volume/checkpoint.rs`, the module's documentation: "which the persistence profile makes the block's persistence, advances the log's durable prefix"). The caller's side of the rule is HOLD-UNTIL-DURABLE (`crates/kestrike/src/storage/recovery/suffix.rs`, the module's documentation: "HOLD-UNTIL-DURABLE, the caller's obligation: an append returns the position of its record's last block, and the" caller holds a retired slot until `reusable` admits that position). The rule speaks of a slot's return behind its removal's record. Reuse of a unit inside a tenure with no barrier is another matter: the model rests it on an in-tenure barrier, and production runs none; the row END-self of `docs/storage-assumptions.md` names that difference. |

## Losses, each with its recorded cause

An object that a recovery drops is accounted to one of the causes below. Of the names in code form in the loss table,
only labels such as `suffix-tail` from the Row column of the corruption table in
`crates/kestrike/src/storage/recovery/mod.rs` under the heading "# Corruption classes" cite rows of that table;
the rows are not copied, and the other names outside quotations are paths, a prefix of row labels, alarm rows, a documented invariant or names of the code. Here citing means naming an individual row. A refusal ahead of an acknowledgment is no loss:
`crates/kestrike/src/storage/recovery/suffix.rs` states "REFUSE-BEFORE-ACK: every refusal precedes any change",
so an append or a publication that the suffix refuses was never acknowledged and leaves the membership as it was.
An upload that is answered ahead of its shared tail page is the one exception, and the paragraph on it below gives its bound.

On every reach the suffix paces the seals of a journal that turns, near the bound of its region
(`SuffixLog::paces` and `SuffixLog::flush_due`, and the section on a tenure's end in the sizing page). An
open block there rests one charge behind its first record at the most, the time of a capture pass over three
quarters of the blocks one pass may take, and at the most the cap of its device's kind, 10 milliseconds on an EBS
volume and 50 on an NVMe device and a rotating disk (`suffix_rest_ns` in
`crates/kestrike/src/storage/device/shape.rs`), where it
rested the age of the device's kind. On an EBS volume an open block seals two milliseconds
behind its first record (`suffix_flush_ns` in the same file), or earlier where it holds a removal that an upload
waits for, in each case once its pace has passed and every block sealed ahead of it is written, or with the command
that carries the last of those blocks. A full block seals at once, and a stop, a
planned restart and a transfer seal the open block with no wait. A sealed
block then waits for its share of the
recovery's I/O ahead of its write: on an `io2` volume such a block, with
nothing ahead of it in the queue, waited 10 to 18 milliseconds, 9 of 73,189 blocks over 5 milliseconds. That is a
time seen in another session's runs and no bound. Clients that drive a volume to its full rate lengthen that
wait. With a second host attached, which held no registration and ran no program, an `io2` volume at its
full rate under many commands in flight held single journal writes many times longer than one with one host
attached. The runs below its full rate, and those at the full rate under few commands, showed no such write. That was seen in raw commands: it is no bound, and a low rate alone does not rule a held write out. A PUT is
acknowledged ahead of its block's write, so there a crash can take records that are older by that wait. The
write and the read-back of a checkpoint unit take a command place of their own beside the journal's, and they draw on
the same share of the recovery's I/O (UNIT-BESIDE-JOURNAL in `crates/kestrike/src/storage/volume/metadata.rs`). In
kills of an owner on an `io2` volume under a form in which such a read-back held the journal's place, and took 5
to 16 milliseconds, the oldest acknowledged PUT lost was 10.4 milliseconds old, which is no bound.
On an EBS volume of which the owner's configuration states no rate, or one alone, one journal command carries one block and at most
8 blocks are not yet durable, the open one counted. So a record that is not durable waits for up to eight writes, its
own block's among them: about 8 milliseconds where each write takes 1 millisecond, and 7.98 in a search at that write
time. That is a time and no bound, and where a write takes longer this page gives none.
A
crash on an EBS volume whose two rates are stated can take the PUTs acknowledged in the last two milliseconds and in up to two writes of the
volume ahead of them, some 4 milliseconds together where a write takes 1 millisecond. Where a long capture pass
paces the block, its rest of up to 10 milliseconds stands in place of the two. That is a time and no bound.
Where a write takes longer than 1 millisecond this page gives no such time: up to four journal commands, the block's
own among them, can follow one another, each for as long as the volume holds it, and the block can wait for its share.
One write that a volume holds for 50 milliseconds at its full rate can fill the queue, so a crash there can take all
that the queue holds. A lost PUT that replaced a version which no INVALIDATE named can leave that older
version to answer, where the kept history still names it and nothing excludes it. The early seal for a waiting
upload shortens the upload's wait and promises no
smaller loss. Where
the charge is longer than the cap of the device's kind,
the tenure can seal more blocks during a pass than the pass gives back, and a change that
finds the journal's room taken waits or is refused ahead of its acknowledgment: a PUT at its grant (`SuffixLog::admits_puts`) and every change
at its record (`SuffixLog::record`).
A power cut, a crash and a host loss find in the unflushed tail the acknowledged records of every
block that is not yet durable, the open block included. A full block seals at once, also while an earlier
block's write is out, so blocks gather behind a slow write until the queue is full, and the next record is then
refused (`queue_blocks` of `SuffixLimits` in `crates/kestrike/src/storage/recovery/suffix.rs`). The queue holds
32 blocks on an EBS volume whose two rates are stated and 128 on an NVMe device whose delta region holds 8,192 blocks or more, 8 on every other EBS volume and in a smaller region of either, and
1,100 on a rotating disk whose region holds 8,192 blocks or more and 256 where it holds 1,024 or more (`suffix_queue_of` in
`crates/kestrike/src/storage/device/shape.rs`, `suffix_bounds` in `crates/kestrike/src/host/plan.rs`). A
block holds about 41 publications of one extent, or 22 to 24 fills that each evict an object. This text read
22 or 23 before; the case
a_full_block_takes_22_to_24_uploads_that_each_evict_an_object_and_29_to_33_in_the_short_form shows that
false of the removal record of an owner on `ebs` or `hdd`. On `nvme` a crash costs at the most 23 such fills
with one lost block and at the most 2,900 with a full queue of 128 blocks (not kept: an owner there names an
evicted object by allocation and session, as `AttachShape::shortens_removals` has it, and 29 to 33 such
fills end in a full block, by the same case; 128 such blocks come to some 4,200 by that count, and no crash
of a full queue was run; the bound on the fills of an `nvme` owner carries it). A PUT that replaces an
object writes one record for both halves, which is shorter than those two, so more of them fit in a block;
the count of publications bounds them as well. So a cut takes at the most about 330 publications or 190
evicting fills from 8 blocks, 1,300 or 770 from 32, 10,500 or 6,100 from 256 and 45,000 or 26,400 from
1,100, and on `nvme` about 5,200 publications or at the most 2,900 evicting fills from its 128 blocks and
about 180 evicting fills from 8 (not kept for the evicting fills: by the same count some 4,200 and 260, with
no crash run; the same bound carries it). In the places of 190, 770, 6,100 and 26,400 this text read 180,
750, 5,800 and 25,000 before, by the count of 23 a block. On an NVMe device, and on an EBS volume whose two
rates are stated, one command carries up to 16 of the blocks that wait (`suffix_run` in
`crates/kestrike/src/storage/device/shape.rs`) and waits for no further block. On an EBS volume a command that takes every sealed block and has room for one more takes the open block along once that block has waited its interval and its pace (OPEN-JOINS in `crates/kestrike/src/storage/recovery/suffix.rs`). On an NVMe device a command of 16 blocks holds some 500 evicting fills, so it
carries what the owner seals while a write ends ahead of that many more fills, and a record that is not durable is then the flush interval and two writes old: the write that was out when its
block sealed, and its own command's. That is a time and no bound. Under longer writes the 128 blocks fill, and the bound is the queue of 128 blocks, as with one block a command. While a write takes below 1 ms
on an EBS volume whose two rates are stated,
an acknowledged fill whose block goes to the device as soon as it is sealed is on the volume some 2 ms and two writes
of the journal's device later. Near the region's bound the pace rests its block for up to 10 ms in place of the 2. A
write is the journal command's own time as the owner sees it, from its submission to the poll that takes its end. A
sealed block can also wait for its share of the recovery's I/O, on which a checkpoint's writes and read-backs draw
as well, so a power cut there can take a fill that is older. This is a time and no bound. On a
volume whose writes take longer this page states no such time.
On an EBS volume of which the configuration leaves out one rate or both, one block goes a command, and at most 8 blocks
are not durable, the open one counted. A record there waits for eight writes at the most, its own block's among them, or,
where that is longer, for the 2 ms its open block gathers and its own block's write: some 8 milliseconds where a write
takes 1 millisecond, and the pace near the region's bound can rest its block for up to 10 ms. That is a time and no bound,
and where a write takes longer this page states none.
On a simulated volume at that write time the oldest acknowledged fill that 40 cuts lost was 7.9 milliseconds old with the
queue kept full, and 3.0 with fills so few that each block gathered its 2 ms. On one `ebs` volume at
nine tenths of its rate, 95 of 1,408,403 journal writes took over 1 ms, 3 over 2 ms, and the longest 3.2 ms. On a
simulated volume with the queue kept full, 40 cuts an arm at 0.4 and at 1.0 ms a write, beside the load alone, beside a
pass, with one write of 3 ms and with the region's turn in the queue, lost nothing older than that
(`crates/kestrike/src/host/plan_age_tests.rs`); no device ran for it. The time holds while a write takes below 1 ms also where
the region's end cuts a command short and the queue leaves in four commands. A slower write makes the oldest record older:
at 2 ms a write a record waited 7.99 ms there on the simulated log, where 2 ms and two writes are 6. Under one block a command a block that the device
lost at the journal's end took itself alone. With 16 a command it takes up to 15 acknowledged blocks behind it, inside
the same age. A record on either device is as old as the rest of its block,
the writes ahead of it and what the block waits for its share of the recovery's I/O. A fill that such a tail holds is absent at the recovery. Where it replaced an earlier version of its key that no INVALIDATE
named, the recovery can serve that earlier version if the kept history names it, the load admits it, the
lookup finds it unexpired and its data can be read, as the loss of the unflushed tail states for an
acknowledged REPLACE. An acknowledged INVALIDATE waits on no seal and keeps its versions out. A requested
stop, and each other end of a tenure whose authority serves, is no such loss:
the teardown seals the journal's open block and, while a block is not durable, ends the tenure's mutations and waits for the writes ahead of the close (`teardown` in `crates/kestrike/src/host/serve.rs`), for half its drain bound while the device holds no write of the journal and for three quarters of it where the device holds one, so the next start finds each record of an acknowledged change in the journal, except behind three ends of that wait, each of which leaves the tail a power cut leaves: that bound runs out with a block not durable (15 seconds, or 22.5 with a journal write at the device, under the owner's drain bound of 30), the serving window of a tenure of single reach is closed at the stop or ends inside it, where the device takes no write of the journal, and the device answers the block's write with an error past its retries. The wait ends early for a lost device, a withdrawn or closed authority, a poisoned owner, failed metadata and a closed log, and such an end leaves the tail a power cut leaves. So a planned stop over a volume that ends no write waits 22.5 seconds for the journal block that holds acknowledged records, then at most 500 milliseconds for its other open commands, and asks the driver's stop inside the rest of the bound. If an unanswered device command blocks teardown, the serving call returns the owner with its original exit and no tail verdict. A tail fault is possible only if teardown returns the owner's parts and the original exit was `Stopped`: after the last poll teardown may obtain a count of the records in the log's pending blocks and of the answered fills that no record names, and where that count is above zero, or teardown obtained no count, the tenure's exit is the fault `TAIL_LEFT` with the count, or `TAIL_UNREAD` (`stopped_whole` in `crates/kestrike/src/host/serve.rs`). The count is the most that the next start can miss: a block whose write ends behind the owner's close counts though it landed. A requested stop ends stopped where that count reads zero. Two cases of `crates/kestrike/src/host/plan_ring_tests.rs` hold the two bounds of the wait: `a_stop_that_sends_no_block_inside_half_its_patience_ends_its_wait_there` and `a_stop_whose_first_block_the_device_ends_behind_three_quarters_of_its_patience_counts_what_it_left`, which reads the fault with its count.
On a simulated device, 160 power cuts on the log as it stands, each with the ring turning, lost at the most the
27 acknowledged replacements of one block, and the oldest record lost was a charge and one journal write old in
every cut: 9.2 ms under a charge of 9.45 ms and 45.0 ms under one held to 50 ms. Under the kind's age of 250
microseconds the worst of those cuts lost 4, none older than 0.8 ms. No GET behind one of 3,445 cuts of those runs
returned a version that an acknowledged INVALIDATE covers. No device ran for these figures. Cases of
`crates/kestrike/src/host/plan_ring_tests.rs` cut the power over the log as it stands and hold each
acknowledged removal: each INVALIDATE that they send names its versions from 0 on, and they find no GET
serving a version covered by an acknowledged INVALIDATE; they record no missing GET among keys that still stood
published at the cut, had no INVALIDATE pending, and had their last outcome at least 1,000 rounds earlier.

On an NVMe device whose volume shares tail pages, an upload whose last 1 to 128 bytes lie in such a page is answered
ahead of that page's write (`Volume::answer_row` in `crates/kestrike/src/storage/volume/tail.rs`). No owner of
this build has the right to write such a page (`AttachShape::shares_tails`), so none answers an upload this way. The object then stands in memory alone
until its INSERT is durable in the journal: at the most 112,250 microseconds. That is 250 for the page's wait
behind its first row, 4,000 for its write, 50,000 in which an INSERT that a busy mutex or the suffix refuses is tried
again, 50,000 for the rest of the journal's open block and 8,000 for two journal writes. The sum rests on four
conditions. The page's write is submitted in the turn in which it is due, so it waits for no share of the drive's
commands and no buffer. Each write ends within 4,000 microseconds of the instant it is due. The owner's turns read
each end as it comes. The pool's mutex is free in one turn of the 50,000 microseconds. In an ordinary turn the suffix
takes the INSERT in the turn that reads the page's end, and the sum without the second trial is 62,250. An INSERT
still refused at the end of its 50,000 is given up for good. Its object leaves the index in the first turn
behind that end in which the owner takes the capture's mutex. A GET hits the object until then, and misses
it from then on (not kept where that turn leaves the object's mapping live: giving up the INSERT and taking
the mapping out are two acts, and where the shard's gate is held at the one try, the budget of the try is
spent or the suffix takes no record of the removal, a later turn tries again; while the mapping stands a GET
can hit the object, and an INVALIDATE or a replacement can take it out ahead of the next try; by reading of
`leave_index` and no run; the change that ends the give-up inside that turn carries it).
A crash ahead of the INSERT's durable block loses the object. A recorded version that it replaced got its REMOVE in
the journal in the step of the answer, as with no shared page, so that version stays out once the REMOVE's
block is durable (not kept: behind a hole that ends as the tail the replay applies no REMOVE, by reading, no
run; the change to one journal block a command carries it). The INSERT follows behind the page's end, so a
power cut between the two durable blocks leaves the key a miss.
With no shared page both go as one REPLACE, and if the same cut loses that record, replay applies neither
half. Recovery can serve the older version if the retained history names it, the load admits it, the lookup
finds it unexpired and its data can be read. A page whose write fails turns each answered object that it
holds into a miss: 40 objects for bodies of 4,096 bytes with no metadata, and 64 at the most for shorter rows. At the
most 256 answered objects wait for their INSERT at one time. An INVALIDATE that takes one out of the index
drops its INSERT for good. One that spares it, for a version above its interval that stays admitted, leaves
the INSERT waiting. Either is acknowledged by the rule of every other object. A requested stop sends the open
page and waits for these INSERTs inside the time it gives the journal's blocks. If an answered fill is still
waiting for its INSERT when the owner closes, the next start does not recover that fill. If the exit before
teardown was `Stopped` and teardown returned the owner's parts with a count, `TAIL_LEFT` includes that fill
along with the records in pending journal blocks.

<!-- figures: bound -->
| Loss | What is lost | Recorded cause | Stating places |
| --- | --- | --- | --- |
| Damage that a recovery reader meets | By the action of the damage's row in the corruption table. | The row's label and, where the table gives the row one, its class label. The rows: the root rows, the activation rows, the `header-` rows, `unit-header`, `unit-chunk`, `unit-data-content`, `unit-count`, `unit-0-counts`, `unit-unread`, `slot-contradiction`, `slot-repeat`, `block-header`, `block-chunk`, `block-content`, `block-unread`, `suffix-damage`, `suffix-tail`, `suffix-closed`, `suffix-dropped`, `guard-refusal`, `attach-unreadable`, `attach-stale-write`, `attach-other-encoding` and `withheld-entry`. | `crates/kestrike/src/storage/recovery/mod.rs`, the corruption table's lead, states the three actions: "`recover` proceeds and loses nothing beyond what the damage destroyed", "`skip` yields nothing from the damaged unit", and "`refuse` ends the load or the attach with a typed outcome and installs nothing". |
| A checkpoint unit that fails its check | The entries with a checkpoint row on the unit. The load installs the rest and keeps the damage as its loss record. Where failed data units leave no whole entry of the slot, the attach refuses and installs nothing; a torn unit 0 loses no entry. The load reads the window of a failed unit once more, whole, or that unit alone where one command read each unit of the window, and compares each unit of that second read with its first, by the result of its checks and by the crc32c over all the unit's bytes as read. The class stands where both reads of a unit agree. A unit whose two check results or two crc32c values differ, or that either read lacks, counts as unread, and the load holds with its checkpoint named (not kept where the first reads lack a data unit, those of its window and the one of the unit alone behind them, and the next row loses it: such a unit does not hold the load by itself, by a_data_unit_the_device_cannot_read_costs_its_rows_alone_and_no_restored_slot_grants_until_the_slot_is_replaced; a confirming read that is missing is no case of that row and always holds the load, by the unit that failed its check in a_slot_whose_every_window_fails_reads_the_units_of_four_windows_alone_and_holds_at_the_fifth; the change that makes a start hold again over such a unit carries it). Equal sums do not prove that the two reads returned the same bytes. The row `slot-contradiction` is an exception: where the slot's intact units contradict each other or unit 0's counts, also by the rows that the decoded units place on a failed or unread unit, the whole slot loads cold with `StaleWrite` and the attach installs nothing, whatever entries the failed units left whole. Two units that name different forms are one such contradiction, over forms 0, 1 and 2, the forms the decode reads: a data unit that names one of them counts its form once its identity, its chunk checksum and, on an area of the `Sealed` verdict, its sector stamps pass, also where that unit then fails its own content check alike on both reads. A unit whose two check results or two crc32c values differ counts no form, and neither does a data unit that names any other form, which fails its content check under row `unit-data-content`. No build of today writes a slot of two forms: one encode writes every unit of its slot in one form, form 2 for a cut that states places and form 0 for every other. | Rows `unit-header`, `unit-chunk` and `unit-data-content`; the alarm `StaleWrite`; `WarmReport`, with `failed_units` and `first_damage`, and with `unread_units` and `disputed_units` for a unit whose two check results or two crc32c values differ. | `crates/kestrike/src/storage/recovery/mod.rs`, rows `unit-header` and `unit-chunk`: "The unit adds no row and is listed as failed, the entries with a row on it are lost, and the alarm is `StaleWrite`." and "The attach refuses `Unloadable(StaleWrite)` when the failed data units left no whole entry of the slot."; row `unit-0-counts`: "A torn unit 0 reads as row `unit-header` or `unit-chunk` and loses no entry." The exception: the same file, row `slot-contradiction`, states the contradictions of a slot's intact units with each other and with unit 0's counts, counts among them that "a data unit names another form than unit 0 or than another data unit", and says: "The slot loads cold with `StaleWrite`." Row `unit-data-content` of that file places a data unit of an unknown form among the units that fail their content check. `crates/kestrike/src/storage/recovery/checkpoint.rs`, `Context::unit`, records the form of a data unit that names form 0, 1 or 2 behind its header, chunk checksum and sector checks and ahead of its content checks ("A unit with nonzero reserved bytes still contributes to the form tally."), and the module's documentation names the form a build writes: "form 1, one row per extent of an entry, entries in capture order and extents in sequence order. The encode" and behind those words, with no quotation, form 2 for a cut that states places and form 0 for every other. `crates/kestrike/src/storage/recovery/compact_unit_tests.rs` holds the case of a data unit that names form 0 in a compact slot and fails its own checks, whose slot loads cold: "fn a_compact_slot_with_a_data_unit_naming_form_0_that_fails_its_checks_loads_cold() {". `crates/kestrike/src/storage/checkpoint.rs`, `RootNamedByStore`: such a unit "loses only the entries with a row on it (`LossIsFaultLocal`)". `crates/kestrike/src/storage/recovery/checkpoint.rs`, CONFIRM-BEFORE-COUNT: "Incorrect bytes in a device read can invalidate checks for multiple units and blocks in that read."; and the type `Seen`: "pairs a unit's first-read result with the checksum of the full unit". `crates/kestrike/src/storage/volume/warm.rs`, `stage_warm`: a load whose failed units lose "entries installs the rest and keeps its damage as the loss record, which the recovery report carries". `crates/kestrike/src/storage/volume/report.rs`, `WarmReport`: "Loss accounting for a warm bootstrap's slot and its suffix." and, for `failed_units`, "Slot units that failed their identity, crc or content check; the entries with a row on them are lost." |
| A data unit that the device fails to read | Nothing: a start over a data unit of its checkpoint that no read returns installs and serves nothing, takes no fill, writes nothing and holds with the checkpoint named, and the next start reads the unit again, however many starts that takes (not kept: a start gives up the entries with a row on the unit, by a_data_unit_the_device_cannot_read_costs_its_rows_alone_and_no_restored_slot_grants_until_the_slot_is_replaced; the change that makes a start hold again over such a unit carries it). As the code stands, the entries with a checkpoint row on the unit. The class stands for a data unit alone, at a tenure that runs capture passes, over a slot of two or more data units, where the slot's decoded units hold a whole entry: a window's first read that ends in the NVMe status Unrecovered Read Error is followed by a read of each of its units alone. A slot unit is judged by the reads of that unit alone: such a command over several units is a read of no single unit and spends nothing of a unit's count of reads. A unit, unit 0 among them, whose first read alone returns it whole is read, and it installs where it passes the checks of any first read; a unit whose own read alone failed and that then reads stays unread, and no byte of that read or of a failed command is installed. The unit is lost where one read of it alone and each of `metadata_retries` further ones end in that status and the load has classed fewer units lost than the lesser of 4 and the units of one read window. A unit that fails its check is read a second time by a command over the range of its first whole read: that unit alone where one command read each unit of the window, and the window otherwise. Where the second command fails, each unit it covers is unread and the start holds. So a lost unit beside a unit of its window with stable damage costs the rows of both, and the start goes on. Four units may be lost in a load, and no more than one read window holds; above that the units stay unread and the start holds, since a device that fails many units at once is no device with a bad unit. The number is assumed. So is the count of reads: `metadata_retries` is the setting that bounds the retries of a RESET root's write, the load takes it for these reads, and no reading of a real failing disk stands behind it. The load reads the units of at most four windows alone; a further window whose command fails stays unread, and the start holds. At 64 units a window and four retries that is at most 524 reads of a unit alone, and none of them is issued behind the first unread unit; a window of one unit at either end of the slot is an ordinary window and adds its own first and confirming read, so a load reads one unit by itself at most 528 times. These reads share one deadline, 600 s behind the attempt's begin (`PROGRESS_US` of `crates/kestrike/src/host/agent.rs`), at which the serving loop also ends the start's progress statuses: past it a unit whose read is due or under way stays unread, and the load holds with the checkpoint named once its remaining ordinary reads end. The load installs the rest and counts the unit in `unread_units`, which counts units and not the rows lost with them; `omitted` counts none of those rows. A start in which a slot command failed issues no checkpoint clear: `failed_reads` holds a mark from that command's end on and names, apart from damage, each failed command whose units then each read alone by its first unit, and a later refusal of that start holds with the checkpoint named. No restored entry is served until the tenure's Publish names another slot: a GET of one answers `Contended` meanwhile, a fill reservation refuses `Bootstrapping`, which the fill's client reads as `Contended` as well, and a store that is away keeps that state until it answers. That state lasts one whole capture pass at the least: the Publish follows a pass that walks every slot of the pool at the capture policy's pace, one run of units a command with a read-back of each unit, and for that time the shard answers no hit from the pool and takes no fill. On a simulated device, one run a cell at 128, 1,024 and 4,096 keys with a store that always answered, that state lasted the log's open and one pass: 12 to 19 ms where the store answered at once, 0.8 s at 50 ms a store call and 3.2 to 4.8 s at 200 ms, and it grew with the keys by the pass's walk alone. No device was read for these times, and no run held the store away. A tenure whose capture start is refused for every later turn, or for want of a free checkpoint slot, while that Publish is owed and no roll or accepted restart runs ends with a rerun. A start that ends before that Publish leaves the record naming the slot, and the next start reads it again, the unit among it: where the unit then reads, its rows load. The ended start took no fill, so no row that returns was superseded by a fill of its key, and it served none of the slot's entries, so no row returns beside an entry that a start served without it. Behind the Publish no start reads the slot (not kept: as the code stands a later capture can take the slot again, and a start then reads it for that capture and never for this checkpoint; the change to one write a place carries it), so no row of the unit returns: an acknowledged entry whose row was lost stays missing from every later start, also where the old unit reads again and the object's own bytes are whole. The key can be filled anew. Unit 0, a slot whose decoded units hold no whole entry, a unit past the count above, a unit whose own read alone returned bytes behind a failed one, came back short or ended in another status, and a unit at a tenure with no capture policy stay unread, and the load holds as a refused warm load does. Where another check refuses the load beside such a unit, the cold fallback counts the unit as unread and holds. | Row `unit-unread`; `WarmReport`, with `unread_units`, `failed_reads` and `first_damage`; the alarm row `retention-damage`. | `crates/kestrike/src/storage/recovery/mod.rs`, the corruption table's row `unit-unread`: "The unit adds no row, the entries with a row on it are lost, and the alarm is `Unreadable`." The row's sentences on a lost data unit are named with no quotation, and so are these names of the code: `Word::grants_recovered` and `Word::fill_refusal` of `crates/kestrike/src/storage/readiness.rs`, `SlotDecode::finish` of `crates/kestrike/src/storage/recovery/checkpoint.rs`, `SlotReader::unreadable`, `LOST_UNITS` and `SPLIT_WINDOWS` of `crates/kestrike/src/storage/checkpoint.rs`, and `Duties::start` of `crates/kestrike/src/host/duties_capture.rs`. |
| The unflushed tail of a suffix | The acknowledged records from the suffix's first hole on, where the replay classes that hole as the tail. Only the first hole of a suffix takes a class. It is the tail where it lies at or above the certified end, its block did not pass its identity and crc checks, and no block of its suffix behind it passed them (not kept: a hole with whole blocks of its own write command alone behind it ends as the tail too, and the replay then leaves what stands ahead of it for the load to install, by a_block_lost_in_a_completed_command_is_damage_under_a_later_command_and_the_tail_under_its_own_command_alone; the change to one journal block a command carries it). As the code stands, no block of its suffix that passed them and names a later command stands behind it. A block names its command by the command's first LSN: its own LSN less the distance that byte 9 of its payload states, 0 to 255, under the block's chunk checksum (BLOCK-NAMES-COMMAND in `crates/kestrike/src/storage/recovery/delta.rs`, in the tree that holds this row). It names a later command where that first LSN lies above the hole. The journal's writer sends one command at a time and starts it at the first sealed block that awaits its write (COMMAND-START in `crates/kestrike/src/storage/recovery/suffix.rs`), so such a block shows that a completed write carried the hole's block and the device lost it. On a rotating disk one command carries up to 256 blocks, on an NVMe device and an EBS volume whose two rates are stated up to 16, and on any other EBS volume one (`suffix_run` in `crates/kestrike/src/storage/device/shape.rs`). As the code stands, and against the rule at the head of this row, the blocks of the hole's own command behind it leave it the tail. The driver sends a command above one transfer as consecutive parts of at most one transfer each. On a rotating disk the driver can also split a command within one transfer into consecutive parts. Their sizes can depend on whether the command reads or writes and on the work already at the device. The driver reports one completion after all accepted parts finish (PARTS-ONE-TERMINAL in `crates/kestrike/src/storage/device/parts.rs`), so a crash inside a command can leave any of its parts on the medium, each whole or torn, and the load reads the tail at the lowest block that did not land. A block that passed its identity and crc checks and fails its content names itself. A block that failed its identity or crc check is one such block. A block that the device could not read is another: an unread first hole at or above the certified end is the tail where no block of its suffix behind it passed its checks (not kept: with whole blocks of its own write command alone behind it, it is the tail too, by reading, no run; the change to one journal block a command carries it), and the replay lists its LSN as unread under either class. An unread LSN holds the load, and so does an unread unit of the slot (not kept for a data unit that is lost by the conditions of its own row; one that fails at every try outside them still holds the load): a read that the device fails or that comes back short is not issued again in the same start, and the next start reads anew. The reads behind one failure are an exception, under the loss of a data unit that the device fails to read: where the first read of a slot window ends in an unrecovered read error, at a tenure that runs capture passes and over a slot of two or more data units, each unit of the window is read alone, for four such windows of a start at the most, and a unit's own read that ends so is issued again up to the count and under the conditions that row states. A first hole below the certified end, one in a block that passed both checks and failed its content, and one with a block of its suffix behind it that passed them are damage (not kept for a first hole at or above the certified end that failed those checks, where every block behind it that passed them decodes and names a command that starts at or below the hole, by the same case, which shows it for the hole's own command; the same change carries it): as the code stands, the last of the three asks for a later block that passed both checks and starts above the hole, by the start of its command or, where its content does not decode, by its own LSN; a later hole of the suffix takes no class of its own. On a rotating disk a tail hole can so have blocks that passed their checks up to 255 LSNs behind it, and up to 15 on an NVMe device or on an EBS volume whose writer stated both rates, each of the hole's own command: the blocks of a write command of up to 256, or of up to 16, that a crash tore, or the blocks of the last completed command behind one of its blocks that the device lost after the acknowledged write. The medium holds the same bytes in both cases, so the load reads the second as the first: a block that the device lost in the last completed command, with blocks of its own command alone behind it, reads as the tail, and replay leaves out that block's records and those of every written block behind it in the same command, with no refusal for that hole. That window is 256 blocks at the most, the lost block and 255 acknowledged blocks behind it: about 10,500 publications of one extent, or 6,100 fills that each evict an object. Replay skips both halves of a lost REPLACE. A lost eviction REMOVE does not exclude the evicted object either. Recovery can serve the earlier version or the evicted object if its entry survives, the load admits it, the lookup finds it unexpired and its data can be read. The coverage page still enforces an acknowledged INVALIDATE, as described below. The window stands apart from what a power cut or a crash takes with no block lost: the blocks of the queue that had not reached the medium, up to 1,100 on this kind, which the text above this table states. A block that a failed command left on the medium names that command's first LSN. This writer retries the failed command's full range with the same bytes or sends nothing. A completed retry rewrites every block in that range. If the first hole in the suffix is a missing block at or above the certified end, replay treats it as the tail unless a later block of that suffix passes its identity and CRC checks and names a start above the hole. So a block that names a start above a hole shows that the hole's block was written, and where no such block stands the load has no proof either way. On both kinds a fill is acknowledged ahead of its block's write, so a power cut inside the last command costs the same records, and the limit adds no loss beside that one. Two bounds hold it. No acknowledged removal comes back (not kept for each object that an acknowledged INVALIDATE removed: the first row of the section on recovery events names three that can come back; the change by which an acknowledged INVALIDATE keeps out each object that it removed carries them, and not the one on journal blocks): as the code stands, an acknowledged INVALIDATE keeps its versions out by the coverage page, as this cell states below, and the first block of the next command that passes its checks turns the hole into damage. On an NVMe device and on an EBS volume whose two rates are stated a command carries up to 16 of the blocks that wait when it is sent, on an EBS volume the open block among them where OPEN-JOINS lets it join, so by the rule at the head of this row a whole block among the 15 behind the lost one makes that one damage, and the load refuses; it brings none of their uploads back (not kept, by the case named there; the change to one journal block a command carries it). As the code stands, the limit there is the window of 15 acknowledged blocks behind a lost one: about 360 evicting fills, 435 to 495 on an NVMe device, or 615 publications of one extent, counted by how full blocks pack and by no crash run. This row read about 350 on both kinds before, and 5,800 in the place of the 6,100 above, by a count of 23 a block that a_full_block_takes_22_to_24_uploads_that_each_evict_an_object_and_29_to_33_in_the_short_form shows false of the longer record. That window stands beside what a crash takes of the queue, which the paragraphs above this table state. A block that the device reads wrong twice alike while the medium holds it whole is the same hole to the load: with a block of a later command behind it the load refuses that start on every kind, and the next start reads anew; with blocks of its own command alone behind it, it is the tail of this limit, and a warm load that completes leaves out the records from that block to the end of its suffix. The replay applies no removal and counts no dropped insert from the blocks behind a tail hole, and its report counts those blocks (`behind` of `SuffixReport` in `crates/kestrike/src/storage/recovery/delta_replay.rs`; the volume's warm report sums them as `suffix_behind`); the count latches no damage, since a crash inside a command leaves such a tail. So a removed entry can come back through that window as through any lost tail, and the next tenure's records then name it. The whole records before the hole apply, whether or not their writer saw their completion. An insert behind the hole is absent after the recovery. A removal behind it adds no tombstone, so its entry is not excluded by it: an entry that the rows of the cut name stays eligible where no other exclusion applies, and an entry that a whole INSERT of a suffix brought in recovers under the row of an acknowledged mutation. Replay applies neither half of an acknowledged REPLACE behind a tail hole. The key's earlier entry is eligible again if the rows of the cut or a whole INSERT before the hole name it and nothing else excludes it. So a key that was replaced with no INVALIDATE ahead of the replacing PUT can answer with its earlier version behind a crash, where that PUT's record lay in the last blocks that had not reached the medium; a user who may never read the earlier object again first obtains the INVALIDATED of an INVALIDATE, the purge, whose interval covers the earlier version. An eviction's REMOVE lost in the tail likewise does not exclude the evicted entry. An acknowledged INVALIDATE behind the hole keeps its versions out: its acknowledgment waits on the committed write of its coverage page, and the conversion omits the entries that the tenure's fenced coverage covers, under the loss of an entry that the load's conversion omits. The same coverage refuses a later FILL of a version it covers: the owner ends the FILL's bytes `Revoked` and its publication `Superseded`. The class stands apart from the conditions that refuse the warm install. A tail by itself refuses no load, and it does not show that the load installed: a load whose replay lists an unread LSN, or a block at or above its suffix's certified end that verifies under the other block-write encoding, refuses and installs nothing whatever tails it counts, under the loss of a refused warm load. The replay judges by what it reads: a block that landed and was damaged later reads as the tail in the same way, and the load records no damage for it. The load judges every block by its first completed read. It then issues once more, whole, the read of each suffix's first hole, of each block that verifies under the other block-write encoding, of each block of a failed record check and of the block whose passed checks first class a first hole at or above the certified end as damage, and, where no read of a block failed, each read behind a tail up to the suffix's recorded end or, for a suffix recorded longer than the delta region, the region's end. It compares the two reads of every block those reads hold by the crc32c over all the block's bytes as read, a block that passed among them. Equal sums do not prove that the two reads returned the same bytes. Where all agree, the judgment stands, and the load applies the records of its first reads and no others. A block whose two crc32c values differ, or that either read lacks, counts as unread, and the load holds with its checkpoint named. Dropping the checkpoint for a failed block check therefore requires the reread to give the same crc32c for that block as the first read. Where the replay withholds an entry of a suffix, the load issues once more each read of that suffix's blocks, so a drop of the checkpoint for such an entry needs matching crc32c values on both reads of each block the replay read from that suffix. The range behind a tail ends at the recorded end, since an acknowledged record can lie above the certified end by as many blocks as the writer's own `uncertified` allows, and the shard record does not hold that bound. The comparison rests on the premise UNWRITTEN-STABLE of `docs/storage-assumptions.md`: a block that was never written returns the same bytes at each read until it is written. Two limits stay. The same wrong bytes on both reads pass the comparison, and one lasting fault can return them: a first hole at or above the certified end that fails alike twice reads as the tail where no later block of its suffix shows it as damage, and a REPLACE or an eviction's REMOVE in it is lost. A wrong image that fits its checks on a block's only read is applied, as a load with no second read applies it; no session writes one LSN twice with other content, so such an image is a payload that changed on its way and still meets its checksum. A suffix block whose second read gives another crc32c than its first at every start holds every start. The slot of a removal in a block of the tail is still held: the hole lies at or above the certified end, and while admission is open the rule EXCLUSION-BEFORE-REUSE returns a slot only once its removal's block lies below both the durable prefix and the certified end that the store acknowledged. Behind an observed close the slot returns at zero rights, and every later fill write meets the cutoff. In a journal that a build ahead of the second bound wrote, such a slot may already have been returned, since that build returned it once the block lay inside the durable prefix. A suffix block that an inheriting tenure's load misread and took for the tail is one that a later load can read, with the removals and inserts it holds, while the block's suffix is the record's last or suffixes of its own session alone follow it (`crates/kestrike/src/storage/recovery/suffix.rs`, REFUSE-BEFORE-ACK: the warm load of such a tenure omits "entries the record keeps and mistakes a suffix block for the unflushed tail."; `crates/kestrike/src/storage/recovery/delta_replay.rs`, CLOSED-TAIL: "Replay reads the ancestry's last suffix, and a" "suffix followed by suffixes of its own session alone, over its whole range."). Where the device fails the read of such a block at that later load, the load installs nothing and holds, and the load that reads the block applies the removals and inserts it holds (not kept where the first hole of the block's own suffix stands ahead of it on that later load: behind a tail it applies neither, and behind damage it applies the whole removals, drops the inserts and refuses, by reading, no run; the change to one journal block a command carries the tail's case). An insert it applies names the units its entry held, and the inheriting tenure wrote over none of them: behind a warm load no fill takes a unit until the tenure's own journal opens in the shard record or its first Publish commits, and where a unit of the checkpoint failed its check or was lost, until that first Publish. Until then a FILL is refused `Bootstrapping` ahead of its reservation (`crates/kestrike/src/storage/readiness.rs`, in the tree that holds this row). An inheriting tenure of a build ahead of that hold could write its payload ahead of the open: behind such a tenure a read of the applied entry ends at the header or chunk mismatch it finds, and the key answers missing where the header no longer names its record; the FILL that wrote those units stands in no record. Once a suffix of another session follows the block's suffix in the record, that suffix is closed at its certified end: the replay reads it below that end alone, at that load and at every later one, whether a block at or above the end reads whole, fails a check or cannot be read. The inheriting tenure certifies the end its own load established ahead of its reservation, so the closed blocks are the ones its load left out. A later start that respects the closed end does not replay a fill, REPLACE or eviction's REMOVE left out at or above that end. That fill cannot supply a hit. The replaced key can answer with an earlier publication named by the cut or a whole INSERT below the end if the load restores it and the lookup and read succeed. The omitted REMOVE does not itself exclude the evicted entry. If a GET of the evicted key finds the restored entry unexpired, it can read the unit that entry names. If no later fill took the unit and the read succeeds, the GET returns the entry's verified bytes. The tenure that evicted the entry holds its slot, as this cell states above; a tenure of a build ahead of the second bound could give the unit to a later fill. Where a fill of another key took it, the read ends as a key mismatch at its first extent and the GET answers `Missing`. Where a later version of the same key took it, the read ends as an allocation mismatch and the GET answers `IntegrityError`. Neither mismatch delivers a byte. A fill of such a key that a later tenure admits is a publication of its own. The certified end bounds the replay and is no bound on what its writer acknowledged. An acknowledged INVALIDATE at or above the end keeps its versions out by its coverage page, as behind a tail; the page is then the one holder of that INVALIDATE, since no start reads its REMOVE, and no write of the tree shrinks a page's blocked set. The exclusion holds for the starts of a build with this rule: a build without it reads the suffix over its recorded range, and `docs/runbooks/failover/RB-rollback.md` holds a zone to builds with the rule from its first deploy. The unit capacity adds no refusal for that entry: where the REMOVE of a covered entry stands at or above the end, each later load of a build that holds its unit total to the entries it restores omits that entry again by its coverage, where it reaches the conversion, and counts no unit for it. So the omitted entry causes no `Units` refusal of a load whose successor acknowledged a fill over the freed units, and that fill recovers where the load's other checks pass; no covered version is served. A build without that rule that holds the rule of the closed end counts the entry where no applied insert of the replay shares its key, its slot or a unit of it, and can then refuse such a load; a build without either reads the suffix over its recorded range, applies the REMOVE and excludes the entry ahead of its count. `docs/runbooks/failover/RB-rollback.md` states the stop of a rollback below the unit rule as well. An evicted or replaced entry whose removal stands at or above the end and that no coverage excludes is omitted by its pair alone: a load omits it where the pair's deadline lies at or below the earliest bound of the load's reading, less one second on a stepped scale, and a later load whose bound so taken lies below that deadline restores it as a member that reads expired and holds its units (not kept where that load's replay applies a later insert of the same key, or a later insert that took the entry's slot or a unit of it: the later insert supersedes the entry, which is then no member and holds nothing; by reading, and no case of the tree that holds this row shows it; the change on an entry that a start left out by its deadline carries it). Where fills that hold none of those units stand beside it and the restored units pass the capacity, that load refuses `Units`. It installs nothing and holds with its checkpoint named. A later start whose reading omits the entry again opens and serves the fills, where the load's other checks pass. A start behind a drop opens cold, under the loss of the cold fallback: the record leaves an LSN for a suffix of the refusing tenure, the fallback's clear of the checkpoint commits, and the owner's composition calls the fallback. No deployed composition calls it at this revision (`docs/runbooks/failover/RB-blocker.md`, the section on the cold fallback). No read is served from the restored entry. The stop is a tail of its own cause, `BlockHole::Closed`: it refuses no load, and it adds nothing to the unread count and takes nothing from it. The reader issues no command over a block at or above a closed end: its first reads, their second reads and each reread end at the certified end, which the start takes from the shard record it loads under, ahead of any read. So a block at or above a closed end holds no start, whatever it returns, and stands in no count of missed or unread blocks, while a hole below the end keeps its cause and its second read and a command that fails below the end holds the start. | Row `suffix-tail`; `WarmReport`, with `suffix_tails`, with `suffix_unread` beside it for an unread first hole, and with `disputed_blocks` for a block whose two crc32c values differ. For a suffix closed at its certified end: row `suffix-closed`; `WarmReport`, with `suffix_closed`, which counts it apart from `suffix_tails`. | `docs/DECISIONS.md`, the section on recovery: "An entry that the conversion omits adds no unit". `crates/kestrike/src/storage/recovery/mod.rs`, row `suffix-tail`: "Any other hole ends the suffix's unflushed tail, and the records before it apply."; row `suffix-closed`: "When a suffix from another session follows in the ancestry, replay reads the earlier suffix only below its certified end (`BlockHole::Closed`)."; row `suffix-damage`: "On a read failure, the replay lists the LSN as unread and treats its block as a hole." and "Damage or an unread LSN blocks installation."; row `attach-other-encoding`: "When a suffix block at or above its suffix's certified end matches the other block-write encoding for the same shard, session and LSN, warm attach returns `Unloadable(OtherEncoding)` before installing data." `crates/kestrike/src/storage/recovery/checkpoint.rs`, `ReplayJob::finish`, which keeps the crc32c of each block of the reads its judgment rests on: "self.sums[from..from + count as usize].to_vec()"; and `SlotDecode::compare`, which compares them with the second read's and gives the report each block that differs as unread: "replayed.report.withhold(differing);". `crates/kestrike/src/storage/recovery/delta_replay.rs`, CLOSED-TAIL: "if a later suffix in the ancestry belongs to a different session, replay stops at the first LSN in" "the earlier suffix's range at or above its certified end."; NO-SKIP: "A hole is damage below the certified end, in a" "block that passed its identity and crc checks, or where a later block of the suffix passed them and names a" "command that starts above the hole (BLOCK-NAMES-COMMAND of `delta`, COMMAND-START of `suffix`). Every other" "hole is the tail."; `SuffixReport`, the fields `damage` and `tails`: "The first hole of each suffix that is damage." and "The first hole of each suffix that ends its unflushed tail."; and `SuffixReport::installable`, whose body asks for no unread block, no damage, no block of the other encoding and no record past the replay's bound: "self.unread.is_empty()" "&& self.damage.is_empty()" "&& self.other.is_empty()" "&& self.crowded.is_none()"; and its documentation, of tails, "Tails, exclusions, supersessions and withheld entries are the replay's" "outcome and leave the report installable; the warm install still refuses a load with a withheld entry." `crates/kestrike/src/storage/volume/report.rs`, `WarmReport`, the fields `suffix_damage` and `suffix_tails`: "Suffixes whose first hole is damage, and suffixes whose first hole ends their unflushed tail." `crates/kestrike/src/storage/recovery/suffix.rs`, `SuffixLimits`: "so the acknowledged records a replay could count as an unflushed tail stay bounded". `crates/kestrike/src/net/owner.rs`, the documentation of `Owner::cover_end`: "So `Done` alone does not mean an entry was acknowledged: the entries appended to `acknowledged` are the acknowledgment."; of `Owner::receive_fill`: "returns `ReceiveError::Revoked` before consuming input when the installed fencing's `Fencing::admits` returns `false` for `fill`."; and of `Owner::publish_fill`: "Otherwise, `publish_fill` returns `Superseded` if `coverage` is `Some` and `Fencing::admits` rejects the fill's key and version". `crates/kestrike/src/storage/cache/coverage.rs`, the module's invariants: "ACK-ON-COMMIT: [`Fencing::cover_page`] returns [`Progress::Done`], the INVALIDATE's acknowledgment point, only on". `crates/kestrike/src/storage/volume/suffix_failed_tail_tests.rs`, the case "fn a_failed_last_suffix_block_revives_no_invalidated_key_and_restores_an_evicted_or_replaced_entry()", which holds a failed last block of a suffix to each of the three ends. `crates/kestrike/src/storage/checkpoint_tests.rs`, the case "fn a_reader_issues_no_command_over_a_block_at_or_above_a_closed_end()", and `crates/kestrike/src/net/takeover_history_tests/failed_tail.rs`, the case "fn no_tenure_behind_a_failed_last_block_serves_a_version_its_acknowledged_invalidate_covers()", which hold the reader's commands and the tenures behind a closed end to those ends. `crates/kestrike/src/net/owner.rs`, `read_status`, the arm of a key mismatch at a first extent: "ReadStatus::HeaderMismatch(HeaderMismatch::Key) if !verified => Status::Missing,"; and the arm of every other header mismatch, which begins "ReadStatus::HeaderMismatch(_)" and ends "ReadStatus::ChunkMismatch { .. } => Status::IntegrityError,". `crates/kestrike/src/storage/volume/suffix_entry_cap_tests.rs`, the case "fn an_evicted_key_whose_unit_the_owners_next_fill_took_reads_as_a_key_mismatch_behind_the_closed_end()", which holds the read of an evicted key to those two mismatches. |
| An entry that the load's conversion omits | A binding published live-only, an entry whose pair is permanently expired, and a version that the tenure's fenced coverage excludes though no INVALIDATE named it: every version of a key on a saturated page, the versions inside the hull that replaces a key's intervals, and a version-0 entry whose key the coverage touches. For a key that no INVALIDATE named on a saturated page, and for a version that only the hull covers, the omission is one of the conversion that the model's definition does not name: it is subtracted at the load and does not stand under the exclusion for an acknowledged invalidation. A version-0 entry is judged by its key: where an acknowledged INVALIDATE of any interval of that key stands in the coverage, its omission stands under that exclusion, though the interval does not hold 0. `omitted` is one total that names no key and no single cause, not an audit of single objects. An object with a row on a shared tail page that no table of the loading storage counts: a load can omit that object and install others where the plan records no shortage of tables, as on `ebs`. If requested tables did not fit on `nvme` or `hdd`, adopting a piece with an uncounted member but no refusal of its own yields `Memory` without a cause. That start reports `OpenReason::SharedPages`, installs nothing and keeps the checkpoint. Without an uncounted member the load can still open. No owner of this tree writes a shared tail page, so that loss is met over a page that a later build left ([Tail pages that objects share](sizing.md#tail-pages-that-objects-share)). | When the current warm attempt has adopted all its conversion pieces without refusal, it records their omissions in two counts. Each entry skipped for an absent pair, for fenced coverage or for its row on a shared page adds one to `WarmReport.omitted`, and each entry skipped for permanent expiry alone adds one to `WarmReport.expired`; an entry that the fenced coverage excludes adds to `omitted` whatever its pair reads. An entry skipped for its row adds one to `WarmReport.omitted_places` as well, which the owner's recovery line prints at `omitted-places` and no report entry carries. The owner's report entry, where it holds a retention account, carries the two counts apart, as `entries.retention.omitted` and `entries.retention.expired`; a deploy gate halts a restart or a handoff on the first above 0 and on no count of the second. Helper completion alone does not update the report. With no destinations the attempt starts at the marks with zero omissions. | `crates/kestrike/src/storage/volume/warm.rs`, `convert`: for an entry that reaches the pair check, conversion counts the absent pair as an omission and skips the entry, as it omits and counts each other kind, and `live_only` names the live-only binding: the absent pair "stays live-only: no load can honor its deadline, so every load omits its entry." A refusal before the check does not install it or count that omission. `crates/kestrike/src/storage/cache/coverage.rs`, `Coverage::excludes`, the one rule that FILL admission and warm recovery apply: "A saturated page of `key` excludes every version."; and `Limits`: "The bounds a coverage write keeps: past `intervals` intervals of one key on a page, the key's intervals become" "their hull; past `page_bytes` encoded bytes, the page is written saturated." `crates/kestrike/src/storage/volume/report.rs`, `WarmReport`, the field `omitted`: "Entries the conversion omitted with an absent pair, with a covered `(key, version)`, or at version 0 with a" "key the coverage touches."; the field `expired`: "The conversion counts each entry it skips for permanent expiry." The expiry check by itself does not omit an entry whose pair the load's reading or sample alone judges expired. Where no other rule of the conversion omits such an entry and the warm attempt that converts it commits, the field `installed` counts it at the commit ("Entries installed at the commit. An entry whose pair the load's reading or sample alone judges expired counts" "here: it installs as a member that reads expired and holds its units."). The fenced coverage omits such an entry where it covers it, as it omits any other. And the conversion gives such an entry the whole second of the load's sample as its deadline, so where that second reaches the `u32::MAX` clamp it has no deadline to give and the pair is withheld. The conversion omits the entry first where the fenced coverage excludes it; otherwise `convert` puts the refusal `Unrestorable` in the helper's result with the cause `Clock`, for an entry of one extent and of any other extent count alike, since its body reads a withheld pair ahead of the extent count (`crates/kestrike/src/storage/portable/recovery.rs`, `Recovery::retained`: "Such a pair gets the sample's own whole second, which every later sample of this host has reached: its entry is expired here and its units stay held." and "A sample whose whole second reaches the `u32::MAX` clamp has no such deadline, and the pair is withheld `Overflow`."; `crates/kestrike/src/storage/volume/warm.rs`, RETAINED-OR-REFUSED, which names what refuses `Unrestorable`: "a sequence entry, a record length or session the tenure does not admit, a malformed pair other than the absent" "one, a pair the clock withholds, or an entry the slot decode or the suffix withheld, whatever its expiry or"; `crates/kestrike/src/storage/portable/reason.rs`, `ClockReason`: "`Other` preserves a provider cause or identifies `BackwardStep` or `Overflow` from a refused pair conversion."). The two counts: `crates/kestrike/src/storage/volume/warm.rs`, `convert`: "A fence exclusion takes precedence over deadline expiry in the omission count.". The third count: `convert` of the same file, `Recorder::warm_omits_places` of `crates/kestrike/src/storage/volume/report.rs` and `line_of` of `crates/kestrike/src/host/serve.rs`, named with no quotation; and the case `a_member_whose_unit_no_table_counts_is_left_out_and_every_fill_waits_for_a_publish` of `crates/kestrike/src/storage/volume/warm_tail_tests.rs`. The start that has no room for the tables: the case `a_start_with_no_room_for_the_tables_refuses_a_volume_with_members_and_the_start_behind_it_has_them` of the same file. |
| An entry that the replay supersedes | Among entries no record excludes, whether applied inserts or checkpoint entries of sessions the reader admits: an entry that a later entry of its key supersedes, in replay order, an earlier insert of the same suffix among them; and an entry that shares a slot or has overlapping extents with an entry of a later level, whether that later entry is itself superseded or not. Only an entry that no whole removal record excludes supersedes another. A later entry that its own whole REMOVE, or the removal half of a whole REPLACE, excludes supersedes nothing, and neither does an insert that the replay dropped behind a hole. The replay drops a superseded entry with no tombstone, and supersession by itself refuses no load. Among suffix entries the replay has not excluded, it compares each pair whose extents overlap and each earlier claimant of a slot with that slot's latest claimant. For a compared pair of one level, if the earlier entry is superseded the pair withholds neither; otherwise it withholds the earlier entry and withholds the later one unless that later entry is already superseded (`crates/kestrike/src/storage/recovery/held.rs`, `fates`, in its body: "if fate[earlier] != SUPERSEDED {" "(fate[earlier], fate[later]) = (WITHHELD, fate[later].max(WITHHELD));"). The earlier entry is withheld beside a superseded later one as well, because the later claim shows that the earlier entry had left the unit or the slot. A withheld entry refuses the load, under the loss of a refused warm load. An entry that nothing supersedes can still be omitted or refused by another check of the load. | `WarmReport`, with `slot_superseded`, for the slot's entries that a suffix entry superseded; the replay's `SuffixReport`, with `superseded`, which counts the suffixes' superseded entries. The slot's entries withheld for a session that the reader does not admit count in another field, `slot_withheld`: they are no supersession, and they refuse the load. | `crates/kestrike/src/storage/recovery/delta_replay.rs`, ONE-OWNER: "A later entry of a key supersedes earlier" "ones; an entry sharing a payload unit or a slot with an entry of a later level, superseded or not, is" "superseded, because that level's tenure allocated it only after its recovery excluded the earlier owner"; `Patch::fate` of the same file, on a checkpoint entry that no removal excludes, which is superseded where a suffix entry that no record excluded has its key ("self.keys.holds(&entry.key, &entry.key)"), its slot or one of its units ("extents.iter().any(meets)") and stands otherwise, while no checkpoint entry changes a suffix entry's fate; `crates/kestrike/src/storage/recovery/held.rs`, `Table::exclude`, which takes a standing entry out with the removal that names it ("`exclude` consumes the exclusion when it removes matching held entries."), and `Table::insert`, which takes in no entry that an earlier removal names: "return Placed::Excluded;"; `fates`, which reads the entries that then stand, those of one key from the last back and with no condition on the level: "true => fate[place(word) as usize] = SUPERSEDED," "false => kept.push(key),"; the same function, on a pair of two levels, ahead of the pairs of one level: "fate[earlier as usize] = SUPERSEDED;"; and `Rest::settle`, which counts them: "_ => report.superseded += 1,". `crates/kestrike/src/storage/volume/report.rs`, `WarmReport`, the fields `slot_superseded` and `slot_withheld`, which one comment documents together: "The slot's entries a suffix entry superseded, and those withheld for a session the reader does not admit." `crates/kestrike/src/storage/recovery/checkpoint.rs`, `SlotLoad`, gives each field its own sentence: "The slot's entries a suffix entry superseded." and "The slot's entries withheld because the reader does not admit their session." |
| An insert that the replay leaves out for its extents | The object of a whole suffix INSERT, or of the insert half of a whole REPLACE, that carries more extents than the largest record of the loading composition takes. The replay applies such an insert where it stands before its suffix's first hole and passes the reader's check of its session, incarnation, pair, slot and ranges: among entries no record excludes, whether applied inserts or checkpoint entries of sessions the reader admits, a later entry of its key supersedes the insert, and the insert supersedes an earlier entry of its key or a compared entry of an earlier level on its slot or units. The checkpoint is level zero; an entry there whose session the reader does not admit refuses the load. As the section on the recorded removal states, a REMOVE or the removal half of a REPLACE excludes the identity it names if the record decodes whole (not kept behind a hole that ends as the tail, as that section says: as the code stands, before its suffix's first hole or behind a damage hole). Where no record excludes it and no entry supersedes or withholds it, the replay keeps it off the entries it hands to the load: the conversion never judges it, and any entry it superseded stays out. A withheld entry still refuses the load. If the load installs, the key reads as a miss and no earlier version of it returns. Among applied, unexcluded suffix inserts, whatever their extent counts, the replay compares each pair whose extents share a payload unit, a shared tail page aside, and each earlier claimant of a slot with its latest claimant. Across levels the later entry, superseded or not, supersedes the earlier. In one level the pair withholds neither if the earlier is superseded; otherwise it withholds the earlier, and withholds the later unless already superseded. A withheld entry refuses the warm load. An insert of that many extents behind its suffix's first hole is no loss of this row: behind damage, row `suffix-dropped` names it only if the record decodes whole and the insert passes the reader's session, incarnation, pair, slot and range checks, and where the hole is the tail it is part of the unflushed tail. A checkpoint entry of several extents is none either: the replay may exclude or supersede it; the reader may withhold it for its session and refuse the load. If it reaches conversion and passes the bounds check, it is omitted if live-only, excluded by the tenure's fenced coverage or permanently expired. If it reaches the extent check, conversion refuses the load, under the loss of a refused warm load. No tenure that the owner starts writes such an insert, since an incarnation over a storage with a sequence arena ends ahead of its start, by the decision of 2026-12-27 that the stating places name; the crate's tests admit such a storage through a switch of their own. | `WarmReport`, with `suffix_wide`: the inserts left out so at this load, which the replay's `SuffixReport` counts in `wide`. Their extent count alone gives neither a refusal nor a `LoadCause`. An insert counted in `wide` with a present expiry pair also counts in `paired`; if the recovery clock's verdict fails and no earlier refusal stands, the load is refused as `Unrestorable` with cause `Clock`. | `crates/kestrike/src/storage/recovery/held.rs`, `fates`, which gives an insert of more extents than the limit its fate with the others, and `Rest::settle`, which knows such an insert by its extents, keeps it off the live entries and counts it where its fate is live: "0 if wide => report.wide += 1," (`wide` compares the extents of the insert, less the place of a shared page, with the limit, and is named with no quotation); `crates/kestrike/src/storage/recovery/delta_replay.rs`, `SuffixReport`, the field `wide`: "`wide` counts otherwise live INSERTs that exceed [`LoadLimits::extents`]." `crates/kestrike/src/storage/volume/composed.rs`, `load_limits`, which sets the limit from the extents of the composition's largest record. `crates/kestrike/src/storage/volume/report.rs`, `WarmReport`, the field `suffix_wide`, and `Recorder::warm_load`, which copies the count. `docs/DECISIONS.md`, the decision of 2026-12-28 that opens "A warm start is charged for every block of a suffix": "the replay installs no publication of more; one that it leaves out still supersedes what its key, its slot and its units held"; and the decision of 2026-12-27 that opens "An incarnation over a storage that holds a sequence arena ends ahead of its `Starting` status". The cases `an_insert_of_more_extents_than_the_reader_s_limit_leaves_the_records_around_it_standing`, `an_insert_of_more_extents_than_the_reader_s_limit_supersedes_by_key_slot_and_unit_and_is_no_live_entry` and `an_insert_of_more_extents_than_the_reader_s_limit_behind_a_hole_is_dropped_or_cut_and_never_counted` of the replay's tests, and `a_suffix_insert_of_two_extents_stays_out_of_an_installed_load_and_the_recovery_report_counts_it` of the host's fallback tests. |
| A refused warm load | Nothing by the refusal itself: the load installs nothing and holds, and the volume and its recovery evidence stay for a later load. A slot that loads cold, a damaged suffix history, an unread unit or block (not kept for a data unit that is lost by the conditions of its own row; one that fails at every try outside them still holds the load), a refusal of the load guard, a withheld entry and suffixes whose standing records pass the replay's bound each end this way. The replay holds each insert that stands and each removal that names no standing insert, under a bound that it counts ahead of the first block from the blocks it reads, the suffixes, the pool's slots, the entries that a checkpoint may hold and the most extents of a record. At the first record past that bound it lets go of every insert and every removal and reads on for holes alone, so no entry is installed, of a suffix or of the checkpoint, and no second read is issued for the bound. Such a load refuses `Entries` where no other check refuses it first: a refusal of the slot, an unread unit or block, a block of the other encoding and a damage hole each give their own refusal. | The typed refusal `LoadRefusal` is in `Unloadable`; the warm report leaves the cause absent except for `Limit` on a warm source refused at `Rooted` for a zero plan envelope or a check-supplied cause with a recorded load account, and in either case `LoadCause` names the class of the check that refused: `Saved`, `Limit`, `Clock` or `Later`. The replay's bound refuses with the cause `Limit`, under row `guard-refusal`. Rows `unit-count`, `unit-0-counts`, `slot-contradiction`, `suffix-damage`, `suffix-dropped`, `guard-refusal`, `attach-unreadable`, `attach-stale-write`, `attach-other-encoding` and `withheld-entry`. | `crates/kestrike/src/storage/volume/warm.rs`, RETAINED-OR-REFUSED: "A refused attempt keeps the volume and its recovery evidence for a later load". `crates/kestrike/src/storage/recovery/mod.rs`, rows `attach-stale-write`, `attach-unreadable`, `suffix-damage` and `guard-refusal`: "The attach refuses `Unloadable(StaleWrite)` and installs nothing.", "The attach refuses `Unloadable(Unreadable)` and installs nothing.", "Damage or an unread LSN blocks installation." and "Nothing loads, and the attach refuses `Unloadable` with the rule". `crates/kestrike/src/storage/recovery/load_guard.rs`, `LoadCause`: "[`LoadCause`] classifies the check that refused a warm load.", with "`Saved` classifies damaged, malformed or contradictory saved state.", "`Limit` classifies saved state that exceeds the reader's storage limits or uses an incompatible" representation, and `Clock`, "The recovery clock's verdict." For `Later`: "A slot of a later family version than this build reads." The replay's bound: `crates/kestrike/src/storage/recovery/held.rs`, `Bound`: "`pool` bounds the bytes that suffix replay can retain."; `crates/kestrike/src/storage/recovery/delta_replay.rs`, `Fold::crowd`: "self.report.crowded = Some(lsn);"; and `crates/kestrike/src/storage/volume/warm.rs`, `stage_warm`: "Some((LoadRefusal::Entries, Some(LoadCause::Limit)))". `crates/kestrike/src/storage/recovery/held_tests.rs`, the case "fn an_owner_s_log_of_four_tenures_that_each_fill_every_slot_stays_below_the_bound_and_one_with_no_remove_passes_it()", holds logs of one and of four tenures over 60 slots, with a removal for each entry that leaves within its tenure, below the bound, and a log of 80,000 inserts with no removal past it. |
| The report of the batch load guard | What `guarded_load` reports for a checkpoint whose entries fail the guard as a set: a cold start that loads none of them. At a warm attach the same refusal ends as row `guard-refusal` states, under the loss of a refused warm load. | `EvictCause::Refused` for each entry, then one alarm that names the `LoadRefusal`. The enum's other two causes, `StaleWriteLoss` and `Unreadable`, name a slot unit that failed its check or went unread, and `guarded_load` reports neither. | `crates/kestrike/src/storage/recovery/load_guard.rs`, the module's documentation ("Admission of a recovered checkpoint: a warm start loads every entry, a cold start loads none."), `LoadEvent` ("What a cold start reports: one `Evict` per checkpoint entry, in checkpoint order, then one `Alarm`.") and `EvictCause` ("Why a checkpoint entry was evicted at load.") and `guarded_load` ("otherwise `Cold` with an `Evict { cause: Refused }` for every entry in order followed by `Alarm { refusal }`"). |
| The cold fallback | What the refused checkpoint held (not kept: a cold open over the cleared record also misses an entry that only a suffix of its replay ancestry held, by the case `host::duties_capture_fallback_tests::a_cold_open_behind_the_clear_misses_an_entry_of_the_checkpoint_and_one_that_its_suffixes_alone_held`, in the tree that holds this row; the change by which a start keeps the suffixes of a checkpoint that is given up carries it). A committed fallback clear stops naming that checkpoint and its replay ancestry with one exact-version write. A bootstrap over that record takes the cold path; the clear neither erases the payloads nor ensures that a successor opens. A sound checkpoint is given up in one case: where the memory given to the cache holds the cold start and not the warm one, the load ends with the cause `Limit` ahead of every read of a checkpoint slot or a suffix block, and the clear follows where its other conditions hold. In the case named here it commits once, and the next start under the same memory opens cold (so the promise of a healthy device that opens warm when its saved state verifies, I6 of `docs/promises.md`, is not kept there, by `host::incarnation::tests::envelope::a_restart_whose_warm_plan_passes_the_budget_clears_once_and_the_next_restart_opens_cold`; the change by which such a device opens warm in that memory too carries it). Where the memory holds neither start, each start is refused and the record keeps its checkpoint. As the code stands, a cold open over the cleared record also gives up the entries that only the suffixes of that replay ancestry would recover, which the refused checkpoint did not hold. The fallback clears the checkpoint that its caller hands it and no other. That value is the checkpoint the bring-up's load was given, from a source other than the read that the clear conditions on, and none for a load that was given none. Where its caller hands none, or that read names another checkpoint, a drop that would be issued makes no store request and the record keeps the checkpoint it names. If a new suffix would start beyond `LSN_LIMIT` and the record's ancestry does not end with a suffix from the owner's session, the fallback issues no clear and leaves the checkpoint, cut and replay ancestry unchanged. | `LoadCause::Saved` or `LoadCause::Limit`, recorded with the load's refusal through `RecoveryStatus::fell_back`. The record is made on two returns of the clear and on no other: its success, and `StoreError::Log`, a failed write of the client's log behind the store's acknowledged commit. It is made only where the owner holds both the load's refusal and its cause. So the store's acknowledged commit of the clear does not by itself make the record, and the record is not atomic with the clear. An unknown reply, the regression return, and an unwind from the log write after commit produce neither a new fallback refusal-and-cause record nor a held-load status for handover. An unknown reply leaves commitment undecided (UNKNOWN-MAY-COMMIT, in the row STORE-CONTRACT of `docs/storage-assumptions.md`). The handover test arms the store before calling fallback; the clear commits and the client then returns regression. The gated caller reports the unwind as unknown and does not retry the clear. On those three ends the fallback records no cause. If the next incarnation reaches bootstrap over the cleared record, that bootstrap is cold; it can still refuse instead of opening. It can also refuse ahead of the bootstrap: the clear keeps the record's attempt count (`crates/kestrike/src/failover/flip.rs`, `dropped`: "On success, `dropped` clears `read`'s checkpoint, cut and ancestry and preserves every other field."), and a same-host restart refuses in its first step a record whose count stands at its end (`crates/kestrike/src/failover/restart.rs`, `Check::Exhausted`: "Step 1: the shard record's session counters are exhausted, at `g = 2^32 - 1` or `E = ATTEMPTS_MAX`."). A restart can also lose its bump to the clear. A request whose outcome is unknown may still commit after the client issues its next request (`crates/kestrike/src/storage/store/client.rs`, SERIAL-ISSUE: "SERIAL-ISSUE: a request whose outcome is unknown may still commit after the client issues the next request."). Where a clear of unknown reply commits between the next incarnation's read of the record and that incarnation's bump, the bump fails its version condition and the restart refuses with no session (`crates/kestrike/src/failover/restart.rs`, BumpAtOwnGeneration: "BumpAtOwnGeneration: the bump conditions on the version of the step-1 read, so it commits only at the"; NoEpochReuse: "NoEpochReuse: the session comes only from the acknowledged success of this attempt's own bump. A failed bump," "a timeout and a lost acknowledgment refuse, and no later read of the shard record licenses proceeding."). Where a clear of unknown reply did not commit, the checkpoint stays named and the attempt has still handed over no status of the held load. On a definite non-commit, fallback returns the held-load status for handover if bring-up withheld one. It does not create a missing status or publish it to the cell itself. What is absent is the fallback's record and its handover; the owner that refused still holds the account of its own load. The clear has further conditions, and every other refused load holds with the shard record unchanged: a load refused with `LoadCause::Clock` or `LoadCause::Later`, one with no recorded cause, and one of cause `Saved` or `Limit` that fails a condition of the clear. | In `crates/kestrike/src/host/fallback.rs`, the module names the decision ("[`decide`] evaluates the load's [`Account`]") and the clear ("On [`Verdict::Drop`]," "[`fall_back`] calls [`Client::drop_checkpoint`] at most once, with the refused checkpoint its caller hands it," "and calls no writer for a caller that hands none."). The documentation of `fall_back` gives the rule for a drop that reaches the clear: a "drop whose `Client::drop_checkpoint` call returns `Ok` or `Err(StoreError::Log)` records the refusal, the cause" "and the owner's tenure in `recovery` with [`RecoveryStatus::fell_back`] when the owner reports a load's refusal and" "its cause. Both results follow a clear that the store acknowledged and the client adopted in memory, and" "`Err(StoreError::Log)` reports that the client's log write failed after that adoption." The same documentation names the checkpoint that the drop clears and the two refusals: "`refused` is the caller's value: the checkpoint the bring-up's load was given, from a source other than the" "stored read, and `None` for a load that was given none. The drop clears that checkpoint alone. Where `refused`" "is `None`, a drop that would be issued calls no writer and returns [`Fallback::Refused`] with" "[`Stale::Target`]. Where the stored read names another checkpoint than `refused`, the writer refuses the drop" "ahead of its write, with [`Stale::Target`] on a client it admits. Neither refusal makes a store request, and" "the record keeps the checkpoint it names." The record is made by the helper that `fall_back` calls and not by the body of `fall_back` ("fall_back_owner(gate, owner, &unbrought.exit, decided, refused, clearing)"): `fall_back_owner` makes it on the returns `Ok` and `StoreError::Log` of the clear alone ("if matches!(dropped, Ok(_)" or "Err(StoreError::Log)) {"), and only where the load's refusal and its cause are both present ("if let Some((refusal, cause)) = refusal.zip(cause) {" "recovery.fell_back(refusal, cause, target);"; its comment: "`StoreError::Log` follows the store's acknowledged commit of the clear: the client's log write failed."). `crates/kestrike/src/host/fallback_handover_tests.rs`, `a_clear_that_did_not_commit_behind_a_verdict_of_drop_puts_the_held_status_in_the_cell`: "load's refusal and cause at the held target. A clear that commits leaves the cell empty, and so do an unanswered" "write and a log write that fails behind the commit, whose ends show no definite non-commit."; the case finds no recorded pair behind an unanswered write, committed or not, and behind a `Regression` return over a cleared record. `a_second_call_behind_a_log_write_that_unwound_releases_no_status_for_the_cleared_checkpoint` finds the checkpoint cleared and no status released behind a log write that unwound; the body of `fall_back_owner` makes its record behind the clear's return, which an unwind does not reach. `docs/DECISIONS.md`, the section on recovery: "an attempt that itself unwinds is reported as unknown and is not repeated", "A warm load refused with the recorded cause `Saved` or `Limit` clears its shard record's checkpoint, cut and ancestry by one exact-version write", "The clear is issued only where nothing of the device went unread, the tenure's authority and the device's identity stand, the tenure holds its complete coverage fencing, and the cold root decision over the same root pair would reset or format.", "Every other refused load holds with the record unchanged, a load with no recorded cause among them.", and "a cold open gives up only what the refused checkpoint held". Those last words are the promise. The entry of 2026-12-22 of the section on checkpoint and recovery correctness narrowed them for the suffixes that a clear stops naming: "A cold open behind a committed fallback clear gives up what the refused checkpoint held and the entries that only the suffixes of its replay ancestry would recover." `docs/decisions/2027-01-02-0646-the-cold-fallback-row-keeps-its-old-words.md`, named with no quotation, withdraws that sentence as a bound and keeps it as a mark of what is not kept today. `docs/DECISIONS.md`, the entry of 2026-12-24 of the section on checkpoint and recovery correctness, states the ruled bound of a load over a damaged journal history: "Whole-load refusal is the accepted bound of a damaged journal history, and the ruling states its assumption on the writer, its limit and its cost." |
| A cached object for which a read fails a header or chunk check and a second read of that range returns bytes with the same crc32c, or whose place the device fails to read, at a serving tenure | The object. A GET whose header or chunk check fails ends with the integrity status as before, and behind it the owner reads the failed command once more where it can. A first extent whose header names another key gets no second read, and a full read share, a second read of the object already under way or a missing buffer leaves it out for that GET: the object stays, and a later failing GET asks again. Where the second read returns bytes of the same crc32c, on every kind of device, a later maintenance call removes the object, one that takes its shard's gate and finds the object in its place. From then on its key answers a miss, its next fill takes other units, and the failed command's units stay out of the pool for the attach where the hold set takes them. On the kinds `nvme` and `hdd` an object leaves behind reads that the device failed as well, by the status of the second read. Where that status is the NVMe status Unrecovered Read Error, the object leaves as above and its units stay out of the pool for the attach whether or not the hold set takes them. Where the second read ends in another status or short, the object stays, and it leaves once a GET fails so at the same place four ticks of 1.05 s or more behind the first such failure; its units then rejoin the pool. The owner remembers at most 64 such places. On the kind `ebs` a read that the device failed removes nothing. A second failure counts only in the first one's class: a failed command behind a failed check, and bytes behind a failed command, remove nothing on any kind. Nothing is lost where the second read returns bytes of another crc32c, and nothing where a header check fails with at least `CHUNK_TABLE` bytes present and the header carries the record magic but matches neither version 3 with the configured chunk length nor compact version 4 with that length encoded in I/O units in its version word: that read is not repeated, and a restart under a build that reads the indicated format can serve the object if it is restored and passes its checks. A first extent's header that names another key is a lookup's false positive and removes nothing. A start behind the removal restores no such object where the journal it reads holds the removal or its checkpoint was taken behind it. A crash ahead of the write of the removal's block brings the object back from the earlier checkpoint, and each GET of it is checked again. | The journal's removal record with the cause of an eviction; no record names the failed check or the failed read. The report's count `entries.read_defects` rises once for the GET, which the alarm row `read-defect` reads, and `entries.read_failed` once for each command the device failed, which the alarm row `read-failed` reads. The storage's total of evictions counts the removal. | This cell names the rule's code with no quotation: `second_read` of `crates/kestrike/src/storage/volume/attach.rs`, `apply_read` and `verify` of `crates/kestrike/src/storage/volume/tick.rs`, `FailedWrites::record_read` of `crates/kestrike/src/storage/failed_writes.rs`, `leave_step` of `crates/kestrike/src/storage/evict.rs`, `leave_stage` of `crates/kestrike/src/storage/maintain.rs`, and `ValidRecordConfig::other_format` of `crates/kestrike/src/storage/record/header.rs`. The cases stand in `crates/kestrike/src/storage/failed_read_leaves_tests.rs`, each on the simulated device; no device ran for them. |

## The eligible membership

The eligible membership of a recovery and of a planned handoff is the preservation model's S, with its four
exclusions, less the entries to which the decision's fifth exclusion applies.
`docs/DECISIONS.md` defines it so, in the decision of 2026-12-15 that opens
"The eligible membership of a recovery and of a planned handoff". `quint/README.md`, the preservation model's
definitions, gives the set:
"S is `eligibleIn(named)`: the payloads the cut's rows name, minus the" "eligible-entry exclusions", where
"The cut is the slot the store names, read with every journal record whose" LSN is at or above the cut's LSN.
The model gives four exclusions ("An entry is excluded by an acknowledged"
"invalidation (coverage page), an expiry (the row's deadline, under"
"EXPIRY-CLOCK), a tombstone on the frontier at or above the cut's LSN, or" "accounted damage"). A decision adds
a fifth, which the section on the fifth exclusion names. The preservation model holds no saturated coverage
page (`quint/preserve.qnt`, `eligibleIn`: "and not(st.acked.contains(w))"
"and not(st.covered.contains(w)) and not(st.expired.contains(w)) and not(st.lost.contains(w))"), nor does the
suffix model in `Retained` or `HandoffCutIsExact` (`quint/suffix.qnt`, `HandoffCutIsExact`:
"recovered == prior._1"); the joint model of coverage and preservation gives each preservation key its own
page and leaves the saturated rewrite out (`quint/README.md`, `coveragePreserve`:
"State map: preservation key `k` is coverage key `k + 1` at version 1 on page" "`k`;", and
"rejection and the saturated rewrite stay with each model's own cases").

| Exclusion | What excludes the entry | Stating places beside the model's definition |
| --- | --- | --- |
| An acknowledged invalidation | The committed coverage page that blocks the invalidation's entry. | `crates/kestrike/src/storage/volume/warm.rs`, RETAINED-OR-REFUSED: the load omits a "`(key, version)` the tenure's fenced coverage covers, or a record of version 0 whose key the coverage" touches. |
| An expiry | The row's deadline, under EXPIRY-CLOCK and under the premises that the row EXPIRY-CLOCK of `docs/storage-assumptions.md` names. | `crates/kestrike/src/storage/volume/warm.rs`, RETAINED-OR-REFUSED: an entry is "omitted only on evidence that it left the retained set or never joined it: a portable pair that every later" load judges expired too. |
| A tombstone on the frontier at or above the cut's LSN | A whole removal record on the medium, in a block that the replay reads (not kept behind a hole that ends as the tail, by a_block_lost_in_a_completed_command_is_damage_under_a_later_command_and_the_tail_under_its_own_command_alone; the change to one journal block a command carries it). As the code stands, the block stands ahead of its suffix's first hole or in a suffix whose first hole is damage. An owner on `nvme` names the entry in it by its allocation and session alone (`AttachShape::shortens_removals` in `crates/kestrike/src/storage/device/shape.rs`), and the replay takes out the entry of that pair and no other, and compares no key and no version. One pair names one entry by the store's contract: a slot's incarnation is used once in a session (`crates/kestrike/src/storage/mod.rs`), and no two tenures of a shard share a session (NO-REISSUE in `crates/kestrike/src/storage/recovery/mod.rs`). As the code stands, a removal record in a block behind a hole that ends as the tail names nothing: the replay keeps a removal aside while nothing shows the hole ahead of it as damage, takes its identity out once a later block does, and lets it go where the suffix ends with that hole as its tail (`Fold::apply` of `crates/kestrike/src/storage/recovery/delta_replay.rs`: "true => self.open.waiting." with ".push(gone)," on the same line; and `Fold::leave`), as FRONTIER states. In the hole's own command, up to 255 blocks that passed their checks can stand behind it on a rotating disk and up to 15 on NVMe. On EBS the bound is 15 if the writer stated both rates and zero otherwise. A removal record at or above the certified end of a suffix that a later session's suffix follows excludes nothing (row `suffix-closed`); where it is an acknowledged INVALIDATE's, the coverage page keeps its versions out. | `crates/kestrike/src/storage/recovery/delta_replay.rs`, the module's documentation: "FRONTIER: In any suffix, each REMOVE, including the REMOVE half of a REPLACE, in a record that decodes whole" "excludes its identity before the suffix's first hole and behind a damage hole. An identity names one" "incarnation. A tail hole ends its suffix's exclusions." |
| Accounted damage | A damaged unit, which takes with it every entry with a row or its payload on it. | `quint/README.md`, the preservation model's definitions: "A damage set is the set of entries a damaged unit takes with it". The section on losses gives the code's causes. |
| An entry whose invalidation has an ambiguous outcome | The decision that the section on the fifth exclusion names. After a crash or a host loss the boundary UNRECORDED-INVALIDATE ends it. At a planned transfer the boundary's point on a planned transfer discusses an unacknowledged INVALIDATE that removed an object before withdrawal but left neither a committed coverage write carrying its entry nor a record of its removal read whole in the sealed suffix; the decision treats an ambiguous outcome as an invalidation and directs recovery to leave the object out, until a model and a conformance check establish the other reading. If the checkpoint the target loads reflects the removal and replay from the cut does not reinsert the old incarnation, that load omits it; the removal alone does not bar a later FILL. | No line of code states this exclusion; the section on the fifth exclusion gives the places that carry part of it. |

The places differ: the code's load omits three kinds of entry that the model's definition does not name. The
section on losses holds them, in the loss of an entry that the load's conversion omits.

- A binding published live-only (`crates/kestrike/src/storage/volume/warm.rs`, RETAINED-OR-REFUSED: the absent
  pair "[`PortableExpiry::ABSENT`] of a binding published live-only, whose deadline no load can honor").
- A version that the fenced coverage excludes though no INVALIDATE named it
  (`crates/kestrike/src/storage/cache/coverage.rs`, `Coverage::excludes`:
  "A saturated page of `key` excludes every version.").
- Where the plan records no shortage of tables, an object with an uncounted row on a shared tail page, which
  no owner of this tree writes.

The places differ on three more points.

- The code's recovery loads entries that the rows of the cut do not name. The model's journal holds
  tombstones alone (`quint/README.md`, the preservation model's fault model:
  "Every device write by any tenure, a payload unit, a checkpoint row or a"
  "journal tombstone, leaves a pending attempt."), so its S names no entry of a fill that followed the cut's
  capture, and its `NoResurrection`, which the cell of a published checkpoint across a host loss cites, speaks
  of a recovery that reads that journal. The code's suffix records an INSERT as well, and the replay applies
  each whole INSERT that stands before its suffix's first hole
  (`crates/kestrike/src/storage/recovery/delta_replay.rs`, the module's documentation:
  "An INSERT applies only before its suffix's first hole." and
  "Replay counts the inserts it drops behind damage and drops the records behind a tail.";
  `crates/kestrike/src/storage/volume/warm.rs`, RETAINED-OR-REFUSED, speaks of both kinds of entry:
  "The omission applies alike to a checkpoint entry and to a" "certified suffix's insert."). The definition
  names the payloads that the rows of the cut name, so the eligible membership holds no such entry. The row
  of an acknowledged mutation cites SOURCE-LICENSES for the history a restart or takeover selects. In the
  code a failed suffix block read is a hole; later inserts of that suffix in whole records that pass their
  own checks are dropped and, where that hole is damage, counted, and the unread LSN blocks installation
  (`crates/kestrike/src/storage/recovery/delta_replay.rs`, `Fold::apply`:
  "true => self.report.dropped += 1,";
  `crates/kestrike/src/storage/recovery/mod.rs`, row `suffix-damage`:
  "Damage or an unread LSN blocks installation."). The row gives the suffix model's `Retained` and
  `ReplayReflectsCut` for the modeled replay (`quint/README.md`,
  the suffix model: "`Retained` and the `RecoveredIntact` exception describe the"
  "entries a replay computes."; `ReplayReflectsCut`: "A recovery loads only acknowledged entries").
  On restart or takeover a successful warm load reads the checkpoint slot named by the shard record, replays
  the record's suffix chain from the cut, and installs only the entries left after its admission checks and
  its omissions for fenced coverage, expiry and live-only bindings
  (`crates/kestrike/src/storage/checkpoint.rs`, `RootNamedByStore`:
  "the slot `ck` names and the delta blocks of the record's ancestry";
  `crates/kestrike/src/storage/recovery/held.rs`, `Rest::settle`, which lists the suffixes' live entries in
  replay order: "words.push(u64::from(entry.order) << 32 | u64::from(at));";
  `crates/kestrike/src/storage/volume/warm.rs`, RETAINED-OR-REFUSED:
  "each admitted entry is retained, omitted as expired or live-only, or refused. An entry is"). A slot
  of checkpoint unit version 3 also states the eviction hand, its slot and session written as zero, and, for each member, a read mark: the load sets
  the restored members' marks from the marks and takes nothing from the hand, and neither decides an entry
  that the load installs or a byte that it serves. A
  change of the definition is a decision (`docs/DECISIONS.md`, the decision that defines the eligible
  membership: "A change of this definition is a decision of this file."). At a planned transfer the code stops
  fills ahead of the drain's capture pass, where the drain runs one. Before the deadline the machine returns `Step::StopFills` on its
  first record in `Received` if the shard, generation, owner and attempt counter match, that counter has room
  for both the transfer's bump and the target's restart bump and the record names the target as standby; it
  returns `Step::Capture` on a later clock input before the deadline in `FillsStopped` if it has not yet asked
  for capture (`crates/kestrike/src/failover/planned/machine.rs`, `Planned::draining`:
  "(State::FillsStopped, Input::Clock(_)) if !self.capturing =>"; `refusal`:
  "ExitKind::Transfer { target } => record.standby == Some(target),"; `budgeted`:
  "ExitKind::Transfer { .. } => 2,"; `Step::Capture`:
  "Start a capture pass with the planned-restart and fill-stopped flags set, and Publish its checkpoint.").
  A transfer that starts over a checkpoint of its own tenure, with no capture pass under way and the log's head
  at most half the delta region above that checkpoint's cut, takes that checkpoint: on that clock input the
  machine stops mutations and asks for no capture (`Planned::skips_capture` in the same file and
  `publication_stands` in `crates/kestrike/src/host/duties_roll.rs`).
  A transfer whose request meets a capture pass under way over such a checkpoint, with that pass's Publish
  unsubmitted, starts behind the pass's end: the duties abandon the pass on its next turn that holds no unit
  command at the device (`drop_for_exit` in the same file). It takes that checkpoint where the log's head has passed
  the half behind the drop as well, while the log leaves the blocks that one pass lets in or a quarter of the region.
  When a shard and volume view submitted after the ledger accepts the transfer request returns both records,
  with capture starts enabled, the duties' open state other than `Open::Stopped` and the target enrolled on the
  active volume, the duties perform the stop as a drain of the fills; on a later turn they take the capture
  step, if issued, as a request for the capture pass under way or, with none under way, as a request to start one
  (`crates/kestrike/src/host/duties_roll.rs`, `roll_start`:
  "Starts the machine of an accepted request from a view submitted after its acceptance",
  "roll.volume_read && *view > views", "Step::StopFills if !self.capture_runs()" and
  "Step::StopFills if transfers(&planned) && !roll.standby_enrolled"; `capture_runs`:
  "(self.capture.as_ref()).is_some_and(|capture| capture.start_at != u64::MAX)" "&& self.open != Open::Stopped"
  (before using the first view, `roll_start` reads the clock at that step and performs
  `Step::Resume(Resume::Deadline)` if the reading has reached the capped deadline from receipt; for the running
  drain's deadline see `crates/kestrike/src/failover/planned/machine.rs`, `Planned::draining`:
  "self.now_us >= self.deadline_at_us"); `crates/kestrike/src/host/duties_roll.rs`, `roll_turn`, which reads the
  clock once at its step and gives the machine that reading as `Input::Clock` (the two readings are
  named with no quotation); `perform`:
  "Step::StopFills => owner.drain(DrainStage::Fills, now)," "Step::Capture =>").
  The fills stage refuses a fresh PUT BEGIN at fill admission; when the drain leaves open admission after the
  volume-loss check, it ends each live upload not already draining and leaves an already queued PUT RESULT in
  place (`crates/kestrike/src/net/owner.rs`, `DrainStage`:
  "`Fills` rejects PUT BEGIN with `Status::OwnerUnavailable` and terminates unpublished uploads.";
  `Owner::drain`: "an upload that published keeps its" "queued PUT RESULT."). Besides the checks on the
  tenure, attempt budget, standby, the current limits reading (if present, it must name the target and its stated limits must hold against the owner's), deadline, floor, suffix and coverage, withdrawal for a transfer requires the
  record acknowledged by the last certify to name the checkpoint and cut of the drain's acknowledged Publish,
  or the receipt's checkpoint and cut where the drain took a checkpoint of its own tenure
  (`crates/kestrike/src/failover/planned/machine.rs`, THE CUT RULE:
  "W2: the record names the checkpoint of this drain's acknowledged Publish"; `Planned::certified`:
  "let named = record.checkpoint == Some(checkpoint) && record.cut == cut;"). No cited place of the code says
  in words that no INSERT stands above the cut at the transfer. Beside the code's order of fill stop, capture,
  Publish, certify and withdrawal, the suffix model states a
  bound on its medium: where the exit published its checkpoint at the head after fills stopped, every
  record in every block whose LSN is at or above the cut is a REMOVE at the transfer (`quint/suffix.qnt`,
  `TransferFollowsPublish`:
  “region.get(u).lsn < cut or region.get(u).recs.foldl(true, (rems, r) => rems and r.kind == "rem"))”,
  read where the ghost `drainPublished` is set).
  This rules out an INSERT there on that road; it is not a check of the Rust journal.
  On the other two roads INSERTs can stand above the cut: a transfer that takes a pass under way withdraws
  over the cut that the pass sealed ahead of the stop of fills, and one that takes a checkpoint of its own
  tenure withdraws over the receipt's checkpoint. The INSERTs that the tenure appended above that
  cut stand in its suffix, which the certify settles at the log's end ahead of the withdrawal, and the recovery
  loads them from there. The model holds `HandoffCutIsExact` on all three roads, and at each transfer a record
  that names a checkpoint cut at the tenure's start or above, with no pass under way (`quint/suffix.qnt`,
  `TransferNamesOwnCheckpoint`). A planned restart or roll can
  withdraw with no Publish of its own, as a roll raised for no free checkpoint slot does, and it then
  withdraws over the receipt's checkpoint (`crates/kestrike/src/failover/planned/machine.rs`, `ExitKind::Roll`:
  "`publish` is false for a roll raised because no"
  "checkpoint slot is free: that roll skips the capture and the Publish."; THE CUT RULE:
  "W2: the record names the checkpoint of this drain's acknowledged Publish, or"
  "the receipt's checkpoint;"). Such a drain takes the path that UNOPENED names only where,
  before any seal is issued, two conditions both hold, and the machine tests each: the drain made no Publish
  of its own, and the tenure's log stayed closed since its open (`Planned::skips_suffix`:
  "self.unopened && restarts && self.published.is_none() && !self.seal_issued"; UNOPENED:
  "UNOPENED: a restart or roll with no Publish of its own, by a tenure whose log stayed closed since its open").
  Where both hold, the next tenure replays the certified predecessor suffixes above the cut, each whole
  INSERT before a suffix's first hole among their records (UNOPENED:
  "tenure replays the checkpoint and the certified predecessor suffixes this tenure loaded (`HandoffCutIsExact`).").
  Where the log opened, the drain seals and, before it withdraws, either certifies the tenure's own suffix at
  the settled end or confirms a record with no suffix and its cut at that end (THE CUT RULE:
  "W3: the newest suffix position is settled at the certified end, and the record's own-session suffix is"
  "certified at that end, or, when the record holds no suffix at all, the record's cut is at that end.";
  `crates/kestrike/src/host/lane.rs`, `ran`: "false => checkpoint::confirm(client, &mut possible, &read, own),").
- The replay drops an entry that a later entry supersedes. The model names the half by key
  (`quint/README.md`, the preservation model's definitions:
  "`NoResurrection` also refuses a recovered entry that a later fill of its" key superseded). In the code a
  later entry of the key supersedes an earlier one in replay order, inside one suffix as well as across
  levels. The code also supersedes an entry that shares a slot or has overlapping extents with an entry of a
  later level. Both rules compare entries no whole removal record excludes: applied suffix inserts and
  checkpoint entries of sessions the reader admits (`crates/kestrike/src/storage/recovery/delta_replay.rs`,
  `Patch::fate`: a checkpoint entry that no removal
  excludes is superseded where a suffix entry that no record excluded has its key, "self.keys.holds(&entry.key, &entry.key)",
  its slot or one of its units, "extents.iter().any(meets)", and no checkpoint entry changes a suffix entry's
  fate). The section on losses holds the drop, in the loss of an entry that the
  replay supersedes.
- The model's recovery checks each payload unit (`quint/README.md`, the preservation model's section on
  barrier-gated reuse: "payload unit separately, so a damaged unit loses only its damage set."). The warm
  bootstrap reads none: its reads stay inside the records layout
  (`crates/kestrike/src/storage/volume/warm.rs`, READ-ONLY-PREFIX: the slot reader's reads stay inside
  "the records layout's slots or delta region").
  So the load can install an entry whose payload unit is damaged. A later read of that entry exposes nothing
  from the chunk that fails its check or from any later chunk, and nothing at all where the record header
  fails; the chunks verified ahead of the failed one were handed off
  (`crates/kestrike/src/storage/mod.rs`, IDENTITY-BEFORE-BYTES in the module's documentation:
  "the header's table; a failed chunk ends the read with nothing from it"
  "or any later chunk exposed. An integrity failure is the read's typed"
  "`HeaderMismatch` or `ChunkMismatch` outcome: it changes no index entry";
  `crates/kestrike/src/storage/volume/read.rs`, `ReadStatus::ChunkMismatch`:
  "Chunk `index` failed its checksum; every earlier chunk was handed off and nothing from it or later.").
  So the read's checks hold a chunk and not the object: a reader can have taken a verified prefix of the
  payload when the read ends with its typed failure, and a failure of the header or of the first chunk hands
  off nothing.

### The fifth exclusion

The exclusion of an entry whose invalidation has an ambiguous outcome rests on a decision and on no line of
code: the decision of 2026-12-15 in `docs/DECISIONS.md` that opens
"An invalidation whose outcome is unknown at a crash or at a transfer". The repository says four things of
the case:

- The model's recovery leaves out an entry whose coverage write committed, acknowledged or not. `quint/README.md`,
  the cross-model joins: a witness "reaches a recovery that loads key 1's"
  "entry and leaves out key 0's entry, whose INVALIDATE committed its page write"
  "while the reply timed out". The preservation model alone commits and acknowledges an invalidation in one
  step, so its join with the coverage model states the case.
- The warm load omits an entry that its tenure's fenced coverage covers. `quint/README.md`, the cross-model
  joins: the Rust warm "load omits an entry its tenure's fenced coverage covers" (RETAINED-OR-REFUSED of
  `crates/kestrike/src/storage/volume/warm.rs`).
- The preservation oracle's judgment is inconclusive where only an unknown outcome removes an entry, no fact row
  settles it and no earlier verdict fails the history.
  `quint/README.md`, the cross-model joins: "and `oracle::preserved` judges"
  "an entry that only an unknown outcome removes Inconclusive where no fact row settles it."
  (`crates/kestrike/src/oracle/preservation.rs`, the module's documentation:
  "An entry that leaves the set only through a cancelled or timed-out"
  "publication, replacement or invalidation, which may or may not have"
  "landed, makes the judgment inconclusive where no fact row settles it," "since the history records no evidence that the entry left.";
  `preserved`, on the order of its verdicts:
  "The verdict of `check` when it is not a pass; then a `Restart` violation"
  "naming the first member of a retained set that was neither served nor"
  "excused, in any activation; then `UnknownExclusion` naming the first"
  "captured entry that only an unknown outcome removes from a retained set.").
- The model's index settles the case for the model. `quint/README.md`, the cross-model joins:
  "A committed INVALIDATE, acknowledged or not, removes its entry from the" "model's S." The property
  `CoveredExcluded` holds the recovery to it as a `bounded check` (record
  `join-coverage-ack-recovered-membership-model`), which is no evidence about the code.

The decision reads the case as an invalidation. Fenced coverage and a whole removal record each carry what
they name; a checkpoint that recovery loads can also reflect the INVALIDATE's removal of an incarnation in
its start-of-pass membership.
UNRECORDED-INVALIDATE bounds the decision after a crash or a host loss.

- **Left out by the fenced coverage.** A version is left out after a recovery where the recovering tenure's
  fenced coverage excludes it. A coverage write that commits an invalidation's entry carries its interval
  forward, whether or not the invalidation was acknowledged, if the successor fences every page under the
  writer's shard page count and each later write of the page preserves the prior blocked set. Each page write
  in `crates/kestrike/src/storage/cache/coverage.rs` "keeps the page's fence and"
  "blocked set at least as large as the value it replaces". The decision in `docs/DECISIONS.md` that opens
  "An INVALIDATE that was never acknowledged" states the bar at the load and at a later FILL for the committed
  coverage write alone; when the successor fences every page under the writer's shard page count and this
  module makes each later write of the page, the bar follows from the quoted invariant and the fencing, load
  and FILL rules below. The module `crates/kestrike/src/storage/cache/coverage.rs` states:
  "CARRY-FORWARD: a coverage write an earlier tenure submitted either commits before a successor's fence"
  "commits, and the fence's read carries its entry, or fails its version condition".
  `crates/kestrike/src/storage/volume/warm.rs`, RETAINED-OR-REFUSED: the load omits a
  "`(key, version)` the tenure's fenced coverage covers". The same coverage refuses a later FILL of a covered
  version (`crates/kestrike/src/storage/cache/coverage.rs`, `Fencing::admits`:
  "Whether FILL admission may admit `version` of `key`: every page is fenced, the tenure is not withdrawn, and"
  the coverage does not exclude the version). The coverage model's property speaks of an acknowledged entry
  alone, so this record cites it for an acknowledged invalidation and not for a coverage write that committed
  unacknowledged (`quint/README.md`, the coverage model's `NoCoveredResidency`:
  "No resident FILL is an entry that its tenure or an earlier one acknowledged.").
- **Left out by a removal record.** As the code stands, and against the rule of the next sentence, a removal
  record in a block behind a hole that ends as its suffix's tail leaves nothing out (the row of the
  unflushed tail). An identity is left out where a whole removal record of it stands in a suffix that the
  recovery reads (not kept behind a hole that ends as the tail, as the sentence ahead of this one says; the
  change to one journal block a command carries it). A removal that finds its insert in the suffix takes
  that insert out and goes no
  further. This is enough because a checkpoint holds no entry whose insert lies at or above its cut: a pass takes its
  cut and the step it starts from under one hold of the capture's mutex and leaves out every later member, and each
  fill records its insert and joins the membership under one such hold (`crates/kestrike/src/storage/capture.rs`,
  `begin_capture`, in its body:
  "`begin_capture` reads `t0` and seals the suffix's cut while holding the `capture` mutex, so an INSERT at or"
  "above the cut has a step above `t0`."; `crates/kestrike/src/storage/volume/cut_identity_tests.rs`, the case
  "fn no_checkpoint_of_two_tenures_holds_an_identity_whose_insert_stands_at_or_above_its_cut()", over 40 histories of
  two tenures on the simulated device). Where the tenure's suffix must record every membership change, the
  invalidation of a resident object appends that record ahead of any change
  (`crates/kestrike/src/storage/remove.rs`, `clear_member`:
  "With the suffix required, the removal's REMOVE record is appended"; the module's documentation: a found
  pair's suffix record is "appended after the cutoff read and before any store"), and FRONTIER of
  `crates/kestrike/src/storage/recovery/delta_replay.rs` excludes the identity. A removal record names one
  incarnation. A short REMOVE or a short REPLACE, which an owner on `nvme` writes and each start reads, names it by its allocation and the session of the tenure that wrote it; the long removal that an owner on `ebs` or `hdd` writes names it by those two, the object's key and its cache version, which is the version of the resident
  that was removed, inside the INVALIDATE's interval or outside it
  (`crates/kestrike/src/storage/recovery/delta_replay.rs`, FRONTIER:
  "excludes its identity before the suffix's first hole and behind a damage hole. An identity names one"
  incarnation;
  `crates/kestrike/src/storage/record/header.rs`, `RecordIdentity`:
  "Who a record belongs to: the object's key, its allocation, the session `g·2^32 + a` of the tenure that wrote it and the object's cache version.").
  What the record lacks is the interval of versions that the INVALIDATE named, and any exclusion of a version
  as such. It keeps that one incarnation out of the recovery's load and by itself refuses no FILL: FILL
  admission reads the coverage, as the rule above cites, and the versions that an INVALIDATE names reach a
  successor's coverage only by a committed coverage write. So where an invalidation left a whole removal
  record and no committed coverage write, the removal record refuses no later FILL of a version that the
  INVALIDATE named at a successor. The successor's coverage refuses one from the point where it holds the
  entry of the client's resend, which is ahead of the resend's acknowledgment
  (`crates/kestrike/src/storage/cache/coverage.rs`, `Fencing::hold`:
  "Adds `entry` to the coverage with no request, so FILL admission refuses its versions while its write waits."),
  and the other checks of FILL admission hold apart from the record. The INVALIDATEs that a planned drain
  still holds are of this kind where their removal records
  stand in the sealed suffix and no coverage write of theirs committed
  (`crates/kestrike/src/net/owner.rs`, `Owner::drain`:
  "Entering `DrainStage::Mutations` drops the held INVALIDATEs unacknowledged").
- **Left out by a checkpoint that reflects the removal.** If the checkpoint this recovery loads captured the
  membership after this INVALIDATE removed the incarnation, with that removal reflected in its start-of-pass
  snapshot, the checkpoint omits that incarnation; so does the load if replay from the cut does not reinsert
  it. Neither a coverage write nor a removal record is
  needed for that result (`docs/DECISIONS.md`, the decision of 2026-12-17 that opens
  "After a crash or an unplanned host loss":
  "Where the pass whose checkpoint the recovery loads captured the membership that this removal left, the entry of 2026-12-15 on an invalidation whose outcome is unknown holds for the removed incarnation at that load.").
  A capture reproduces the membership as it stood when its pass started
  (`crates/kestrike/src/storage/recovery/capture.rs`, the module's documentation:
  "One capture pass reproduces the membership as it stood at `t0`, the `insert_step` reading when the pass started, while insertions and removals continue."),
  and the owner's removal clears the member with a removal record or with none: the record is appended only
  where the suffix must record every membership change (`crates/kestrike/src/storage/recovery/suffix.rs`, the
  documentation of `required`:
  "Whether every logical membership change must be recorded or refused: the log was required, opened or held.").
  Such a checkpoint carries the removal and nothing else of the INVALIDATE. It holds no interval of versions
  and refuses no later FILL; the coverage alone refuses one.
  `capture_unpublish` clears the slot's step at every removal, so a pass that the removing tenure starts
  behind the removal omits that incarnation if it is still absent because of the removal
  (`crates/kestrike/src/storage/capture.rs`, the documentation of `capture_unpublish`:
  "Removes `slot` from the membership without saving it: clears its step word and lowers `eligible` and `member_rows` when the word was nonzero."
  and "Every membership removal ends here"; `crates/kestrike/src/storage/recovery/capture.rs`, the module's
  documentation: "A slot belongs to the snapshot exactly when its step is nonzero and `step <= t0`."); a pass
  of a later tenure whose own load restored the incarnation, as the boundary allows, holds it again if it is
  still a member when the pass starts
  (`crates/kestrike/src/storage/capture.rs`, `begin_capture`, which refuses a start while the load runs:
  "An attached volume's unfinished bootstrap can still install restored slots at steps above any `t0` read now.").
  A removal during the pass leaves the object in the published checkpoint where the object was a member when
  the pass started; by the snapshot rule above, an object filled behind the pass's start has no row in that
  checkpoint. For a snapshot member removed during the pass, fenced coverage omits its stored version if it
  excludes that version. Independently, a whole REMOVE naming that incarnation in a suffix replayed at or
  above the cut excludes it
  (`crates/kestrike/src/storage/recovery/capture.rs`, `Capture::left`:
  "an unrecorded member of the snapshot makes the pass unpublishable. A recorded removal lies at or above the"
  "pass's cut, which every record after the start does, so a replay from the cut excludes the member and the"
  "pass stays publishable."). The absence of both does not establish installation.
- **UNRECORDED-INVALIDATE.** After a crash or an unplanned host loss, behind a successful fence of every
  coverage page and on an installable recovery, an INVALIDATE is not an invalidation where the owner never
  acknowledged it, no coverage write that carries its entry committed ahead of the successor's fence, the
  recovery reads no whole record of its removal in the suffixes from the cut, and no checkpoint the recovery
  loads reflects that removal in its start-of-pass membership. If recovery restores the earlier binding, a
  reader may again receive that version's exact published bytes. The checkpoint case concerns the snapshot at
  the start of the pass, not the time its checkpoint published. Restoration from a suffix requires the record
  that inserted the earlier binding to be whole and ahead of its suffix's first hole. The history in which an
  object joins the membership behind the start of the capture pass whose checkpoint the recovery loads, the
  INVALIDATE removes it and the recovery restores it from its INSERT record is a source reading of the owner
  as test builds compose it, not an observed history; no attach ran.
  Applying it to a deployed owner assumes DEPLOYED-COMPOSITION, an external assumption.
  - Consequence: a reader can see a miss in the old tenure and then the earlier bytes after the recovery. The
    owner removes an object that the INVALIDATE wins over ahead of the coverage write (`crates/kestrike/src/net/owner.rs`,
    `Owner::invalidate_interval`: it "removes `key`'s object and revokes its current attempt" and
    "then holds the entry in the tenure's coverage to block FILL admission").
  - The version test for a fresh resend uses the mapping current when removal is attempted. A successful
    removal drops that mapping if its version is 0, is at or below the resend's high end, or is excluded by
    the resulting coverage. A lookup before removal can still find that mapping. Removal precedes INVALIDATED.
    A page write that carries the entry is submitted after removal. A write already in flight can also answer
    the resend if it commits a saturated page. In that case removal must finish before the owner handles the
    reply for that entry, not necessarily before the store replies. An unmatched wire resend can be
    answered without a new page write if this tenure's acknowledged page already blocks the entry and removal
    does not wait. After INVALIDATED a new lookup of the key cannot return version 0 or a version in the
    acknowledged interval. Warm recovery also omits versions excluded by its fenced coverage. A new lookup
    uses the mapping then current, and only versions excluded by coverage are barred from returning by that
    coverage (`crates/kestrike/src/net/owner.rs`, `Owner::invalidate_interval`:
    "then holds the entry in the tenure's coverage to block FILL admission for versions in `interval`";
    `crates/kestrike/src/storage/cache/coverage.rs`, `Coverage::excludes`:
    "apply: a nonzero version while an interval of `key` contains it, and version 0, judged by its key, while any"
    "interval of `key` is held. A saturated page of `key` excludes every version."). A fresh hold may remove
    the mapping at once. A wire hold can instead leave the resident mapped while its record waits for the
    journal to open. It bars new covered fills immediately, and its first removal attempt can already revoke a
    fill. The wait can end unacknowledged. A successful removal, on receipt or on retry, compares the
    resident's version and the current fill's, each under the one hold of the shard gate that acts on it: it
    removes a resident and ends a fill at version 0 or at or below the interval's high end or at a higher
    version the resulting coverage excludes, and leaves one at a
    nonzero version above the high end that the key's coverage with the interval in it admits; an already held
    pair need not remove again. A version
    outside the resulting blocked set is not barred by that set. A new lookup can find it again if a later
    fill passes admission and the publication checks and is still mapped. A removed version outside the
    resulting blocked set is a hidden eviction in effect (`crates/kestrike/src/net/owner.rs`, `Owner::invalidate_interval`); the
    removal's recorded cause, when required, is `Self::Always { .. } => Some(Cause::Invalidate)`
    (`crates/kestrike/src/storage/remove.rs`, `Step::cause`:
    "Self::Always { .. } => Some(Cause::Invalidate),"). A lease that a read
    acquired on the earlier version ahead of the resend's removal keeps reading that version to its last
    terminal, as at every invalidation; the place says no more of that read, and not that it completes
    (`crates/kestrike/src/storage/remove.rs`, the documentation of `invalidate`: "A lease acquired before the"
    "invalidation keeps reading its version to its last terminal, and a new" "lookup obeys the current mapping.").
  - The client's part is an assumption: an INVALIDATE holds from its
    INVALIDATED on, and a client that received none sends it again (`crates/kestrike/src/net/client.rs`,
    `Client::invalidate`: "The client sends the frame once; retrying is the caller's." and
    "so the caller resends with a new `invalidate` call"). A resend is a new INVALIDATE. Where the owner no
    longer holds the entry of the first one and the resend's removal succeeds, that removal ends the key's object and fill at version 0
    and at every version at or below its high end or at a higher version the resulting coverage excludes, and
    leaves a newer one at a nonzero version above its
    interval that the key's coverage still admits (`crates/kestrike/src/net/owner.rs`,
    `Owner::invalidate_interval`); a removed
    version outside the interval is a removed entry, under the row of an acknowledged mutation where the suffix admitted the removal's record.
  - The boundary is a ruled reading, and its reason has three parts. A recovery rebuilds the membership from
    three things: the fenced coverage pages, the checkpoint it loads and the whole records of the suffix it
    replays. A request that reached none of the three left nothing that a recovery can honor. Dropping an
    eligible object on that
    evidence would break the invariant that every eligible object survives a recovery with its exact contents
    and that each dropped object is accounted to a cause that a stated guarantee names.
    The alternative was weighed and not taken: an invalidation with no visible effect ahead of its durable
    record, in which the owner removes the object from serving only once its removal record is inside the
    durable journal prefix or its coverage write has committed, holds the same invariants at the cost of the
    order of the invalidation path, of the coverage rule and of their models, and it serves a reader the
    version under invalidation for the length of the write.
  - A removal record counts where it stands whole at the recovery's read, and one that landed and does not
    stand whole there counts as none. The first part of the reason speaks of what a recovery reads, and not
    of a medium that stands as it would with no request. Three inputs leave the medium other than that, and
    each has its outcome:
    - A removal record whose block was damaged after it landed. A block that fails its identity or crc check
      is a hole, and its record adds no tombstone. Where that block is its suffix's first hole, lies at or
      above the certified end and has no block of its suffix behind it that passed those checks, the replay
      classes the hole as the unflushed tail. Where it lies below the certified end, or a block of its
      suffix behind it passed those checks, the hole is damage and refuses the load (not kept for a first
      hole at or above the certified end that failed those checks, where at least one later block of its
      suffix passed them and each one that did decodes and names a write command that starts at or below the
      hole: that hole stays the tail, as the blocks of its own command show in
      a_block_lost_in_a_completed_command_is_damage_under_a_later_command_and_the_tail_under_its_own_command_alone;
      the change to one journal block a command carries it); so does a block that passes
      those checks and fails its content. A damaged block behind an earlier hole of its suffix takes no class
      of its own: the first hole carries the class, and where that hole is damage the load refuses (the
      section on losses).
      The rule EXCLUSION-BEFORE-REUSE returns the slot of the removal once the block that names the removal
      lies below both the durable prefix and the certified end that the store acknowledged, so behind a hole
      classed as the tail that slot is still held. In a journal that a build ahead of the second bound wrote,
      the slot may already be returned and reused, since such a build returned it once the block lay inside
      the durable prefix. A read of the entry
      that the recovery restores over a reused unit ends at a header or chunk mismatch if one is found; if the
      bytes still verify, reuse alone does not stop it. If the entry's original record is intact and the read
      verifies it through the last chunk, the read returns the entry's own payload. No later bytes landing
      means that the later fill did not change the record; it does not ensure that the original bytes verify
      or that the read completes. The read may also end for reasons such as timeout
      before verification (`crates/kestrike/src/storage/volume/read.rs`, `ReadStatus`:
      "Every chunk verified and was handed off." and "A tick at or past the operation's deadline ended it").
      A header failure on the restored extent exposes no payload. A whole header of a different identity fails
      by the identity check if it passed the earlier checks; other bytes on the header fail only if a header
      check rejects them (`crates/kestrike/src/storage/record/header.rs`, `HeaderMismatch`:
      "The first header check that failed, in the module's verification order."). After the header verifies,
      the read hands off the verified prefix and stops at the first chunk whose computed checksum differs from
      the stored one. It need not stop at the first chunk written by another fill
      (`crates/kestrike/src/storage/volume/read.rs`, `ReadStatus::ChunkMismatch`:
      "Chunk `index` failed its checksum; every earlier chunk was handed off and nothing from it or later.").
      A fill submits its first segment, which holds its header, behind its payload's other segments
      (`crates/kestrike/src/storage/writable.rs`, the module's documentation:
      "into the first buffer and submits that buffer last: its chunk table needs every checksum."). No order
      holds between the landings of a fill's commands, so each can stand without the others. A later fill of
      the same extent whose first segment did not land leaves the entry's header standing, and the read stops at
      the first chunk whose bytes that fill changed. One whose first segment landed alone ends the read at the
      identity check with no byte handed off. The fill itself is
      never published in either state (the same file, the module's documentation:
      "publication requires every write of them to have succeeded"). The index
      describes reuse in terms of identity failure; the read checks the identity decoded from any header that
      reaches that comparison. A whole different header is one way it can fail
      (`crates/kestrike/src/storage/mod.rs`, the module's index of invariants, EXCLUSION-BEFORE-REUSE:
      "a reused extent fails the header identity a checkpoint names for it").
    - A part of a REMOVE that landed in a sealed block while its rest did not. A record can span consecutive
      blocks, and the replay applies a record only when it is whole, so the part excludes nothing
      (`crates/kestrike/src/storage/recovery/delta.rs`, the module's documentation:
      "order, and a part ends short of its block only when its record ends, so a record spans consecutive blocks.";
      `crates/kestrike/src/storage/recovery/delta_replay.rs`, the module's documentation:
      "CHECK-BEFORE-APPLY: a block applies only after its identity, crc, content and continuation checks, and a record"
      "only when whole; any failed check is a hole."). The other whole records of that block apply by the
      replay's rules. What the replay makes of the missing rest follows its rules on holes: the tail, damage,
      an unread block, or a record still open at its suffix's end, which is damage
      (`crates/kestrike/src/storage/recovery/mod.rs`, row `suffix-damage`:
      "A record still open at the suffix's end is damage.").
    - The removing tenure started a pass after the removal and published its checkpoint before the crash. If
      recovery loads that checkpoint, whose snapshot reflects the departure of the removed incarnation, the
      decision quoted above leaves that incarnation out at that load.
      A removal during the pass leaves the object in the checkpoint the pass publishes if it was a member when
      the pass started: the checkpoint alone does not exclude it by that removal, but replay of the removal's
      whole record from the cut excludes its incarnation
      (`crates/kestrike/src/storage/recovery/capture.rs`, the documentation of `CutIntact`:
      "so the cut is a recovery cut only together with that replay"). Where this INVALIDATE left no committed
      coverage write and its removal record does not stand whole, it supplies neither exclusion. Where the
      missing record's hole reads as the unflushed tail, a recovery whose load installs restores the object if
      the checkpoint reader assembles its whole entry, replay neither excludes nor supersedes it, and no rule
      of the load's conversion omits it
      (`crates/kestrike/src/storage/recovery/checkpoint.rs`, `classify`: "if misfit || fate != Fate::Kept {";
      `crates/kestrike/src/storage/volume/warm.rs`, RETAINED-OR-REFUSED:
      "Every other admitted entry restores, or the attempt refuses before any table write:"); that
      restoration is an outcome the boundary allows. Where the hole is damage, the load refuses, as
      the first of these inputs states.
  - This planned-transfer case concerns a removal by the transferring tenure or an earlier removal reflected
    in the membership it loaded: an incarnation that an unacknowledged INVALIDATE with no committed coverage
    write
    carrying its entry removed ahead of the withdrawal is out of the
    membership at the withdrawal by that removal. The case is an INVALIDATE that left no whole removal record,
    so the sealed suffix carries nothing of that removal to the target. The drain's checkpoint carries it
    where the drain's pass starts behind the removal with the incarnation still absent because of it, by the
    rule above on a checkpoint that reflects the
    removal. That removal does
    not by itself refuse a later FILL of the INVALIDATE's versions at the target: such a checkpoint refuses no
    later FILL, as the rule on it states. The target's coverage refuses such a FILL where it excludes
    the version, and it holds the entries of the INVALIDATEs that the target itself still holds, a resend
    among them, ahead of their acknowledgment (`crates/kestrike/src/storage/cache/coverage.rs`,
    `Fencing::hold`:
    "Adds `entry` to the coverage with no request, so FILL admission refuses its versions while its write waits.").
    A version that the coverage does not exclude is not admitted by that alone. `Fencing::admits` reads the
    coverage through `Fencing::coverage`, which answers only once every page is fenced and while the fencing
    holds no latched withdrawal from the coverage pages (`crates/kestrike/src/storage/cache/coverage.rs`,
    `Fencing::coverage`:
    "The coverage that FILL admission and residency check against, once every page is fenced and while the"
    "tenure is not withdrawn.", and in the body of `Fencing::shared`, which it calls,
    "(self.withdrawn.is_none() && self.complete()).then_some(&self.coverage)"; `Withdraw`:
    "Why a tenure withdraws from its shard's coverage pages. The [`Fencing`] latches every cause [`Fencing::fence`],"
    "[`Fencing::fence_all`], [`Fencing::cover_page`] and [`Fencing::cover_end`] return after a request or a read.").
    That latch is the fencing's own. It is not the planned withdrawal of serving authority, which is an event
    of the owner's authority (`crates/kestrike/src/host/duties_roll.rs`, `withdraw_planned`:
    "owner.authority_event(Event::Withdraw(Cause::Planned), now);"). With a fencing installed, the PUT core
    applies the coverage check at a BEGIN and again ahead of the index insert, and it has checks of its own
    besides, its caps among them (`crates/kestrike/src/net/put.rs`, the module's documentation:
    "The owner's PUT core bounds concurrent uploads by a global PUT cap and a per-peer PUT cap." and
    "Coverage: with a fencing installed, a BEGIN starts an attempt only while [`Fencing::admits`] its key and version, and a ready FILL reaches the index insert only when the same check passes again just before it.").
    The boundary's exception concerns a crash or an unplanned host loss. If the request's outcome is unknown
    at the planned transfer, the decision named at the start of this section treats it as an invalidation and
    directs recovery to leave the object out until a model and a conformance check establish the other
    reading. Two places
    bound the case: the withdrawal waits on the coverage
    (`crates/kestrike/src/failover/planned/machine.rs`, THE CUT RULE:
    "W4: the newest coverage reading, fed after mutations stopped, shows no write that can still be acknowledged"),
    and the drain acknowledges nothing it still holds (`crates/kestrike/src/net/owner.rs`, `Owner::drain`:
    "Entering `DrainStage::Mutations` drops the held INVALIDATEs unacknowledged").
  - The boundary rests on the decision of 2026-12-17 in `docs/DECISIONS.md` that opens
    "After a crash or an unplanned host loss" for
    the opening and checkpoint rules, and otherwise on the decision of 2026-12-15 in `docs/DECISIONS.md` that
    opens
    "An INVALIDATE that was never acknowledged". That decision is a reading of the decision on an invalidation
    whose outcome is unknown, which the head of this section names.

### The membership that was eligible at the withdrawal

For a planned handoff, the membership that was eligible at the withdrawal is S at the withdrawal, with the
five exclusions above, by the decision that defines the eligible membership. At a planned transfer with every
coverage page fenced and an installable recovery, the fifth holds for what each record names: if a coverage
write carrying the request's entry committed, the target uses the same shard page count as the coverage writer
and each later write of that page preserves the prior blocked set, the target's fenced coverage bars versions
of that key in the request's interval at the load and at a later FILL; a record of this removal read whole in
the sealed suffix excludes the incarnation it names from the load. For an INVALIDATE of a resident object, a
required suffix
must accept the removal record before the clear (`crates/kestrike/src/storage/remove.rs`, `clear_member`:
"after every check and before any store"); a cold, unrequired log permits a clear without a record, and
a required but unopened log refuses the removal. If the unacknowledged request left neither record for the
target to read, but the target loads the drain's checkpoint whose pass started with that incarnation still
absent because the owner had removed it, the snapshot omits it. On the fill-stopped drain history described
beside `TransferFollowsPublish`, replay from the cut does not reinsert it, so it stays out of the load. Over a
pass that started ahead of the stop of fills the INSERT of a removed incarnation can stand above the cut; its
suffix is open and required there, so it accepted the removal record before the clear, and the certify
through the head keeps that record beside the INSERT. The
checkpoint
does not bar a later FILL in
the interval; the boundary points to the coverage and PUT checks. If its outcome is unknown at transfer, the
decision treats the request as an invalidation, as the fifth exclusion states. On a completed, undamaged load
behind a planned handoff the successor installs the members of the withdrawal's membership less the members of
each page that its own complete fence reads saturated, whether the saturating write committed ahead of the
withdrawal or behind it, and less the other load-time omissions stated below. That is no list of all that the
successor installs or serves: on the two roads of a transfer on which INSERTs can stand above the cut, the
recovery loads them from the certified suffix, and that membership holds no such entry; and a member that the
load's reading or sample alone judges expired installs and reads expired. Here `omitted` is one total that
names no key and no single cause, not an audit of single objects. Saturation alone is no invalidation of a key
that no INVALIDATE named. The decision of 2026-12-17 in `docs/DECISIONS.md` that opens
"The omission of an eligible checkpoint member on a saturated coverage page" leaves that gap open.
`quint/README.md`, the suffix model's `HandoffCutIsExact`:
"The recovery after a planned transfer loads exactly the membership at the withdrawal", the exit's checkpoint
and the sealed suffix certified through the head,
"unless a fault damaged a block from the cut to the head and the replay reports damage".
`crates/kestrike/src/failover/planned/machine.rs`, UNOPENED, names the same property at a planned restart or
roll with no Publish of its own, by a tenure whose log stayed closed: the next
"tenure replays the checkpoint and the certified predecessor suffixes this tenure loaded (`HandoffCutIsExact`)".
The suffix model states `HandoffCutIsExact` only for recovery after a planned transfer, where the checkpoint
is cut at the tenure's start or above and no earlier tenure's suffix stands above it; when a tenure whose log never opened restarts or rolls without a
Publish of its own, the UNOPENED comment uses that name for the next tenure's replay of the checkpoint and any
certified predecessor suffixes the exiting tenure loaded, not for a model check of exact membership on that
path.
There the certified predecessor suffixes stand above the cut, and the replay applies each whole INSERT that
stands in one before its first hole. The eligible membership holds no such entry, as the section on the
eligible membership states: what the next tenure keeps of one stands in the row of an acknowledged mutation,
and `TransferFollowsPublish`, which rules out an INSERT above the cut of a checkpoint that the exit published
after fills stopped, speaks of a transfer alone.
The places differ: the model's property names no entry that the load's conversion omits, and the target's
warm load omits a binding published live-only and a version that the fenced coverage excludes though no
INVALIDATE named it, at a handoff as at every load
(`crates/kestrike/src/storage/volume/warm.rs`, RETAINED-OR-REFUSED:
"The omission applies alike to a checkpoint entry and to a"
certified suffix's insert). The target also judges expiry at its own load, which is later than the
withdrawal: an entry that was eligible at the withdrawal and whose well-formed portable pair reaches the
expiry check is omitted where its deadline lies at or below the earliest bound of the load's reading, less
one second to a floor of zero on a stepped scale. Where the load's reading or sample alone judges the entry
expired, the expiry check does not omit it: it installs as a member that reads expired where no other rule
of the conversion omits it and the warm attempt that converts it commits
(`crates/kestrike/src/storage/volume/warm.rs`, `stage_warm`:
"The attempt ends `Unloadable` with the guard's refusal when `verdict` refuses, `Unreadable` when a unit or a"
suffix block went unread), as the loss of an
entry that the load's conversion omits states
(`crates/kestrike/src/storage/volume/report.rs`, `WarmReport`, the field `expired`:
"The conversion counts each entry it skips for permanent expiry.";
the field `installed`: "here: it installs as a member that reads expired and holds its units.";
`crates/kestrike/src/storage/portable/recovery.rs`, `Recovery::retained`:
"So a deadline at or below the earliest bound, less that second, is `Expired` at every later recovery, and only that pair stays `Expired` here.").
An intact checkpoint member that was eligible at the withdrawal, that the outgoing tenure served and whose key
no invalidation named answers a miss behind the handoff when the successor's complete fence reads its valid,
committed page saturated, its conversion omits the member on that ground alone, and its warm load adopts every
piece and commits. No product figure counts these members: the load counts each once in `omitted`, one total
that names no key and no single cause, not an audit of single objects, and the census counts pages, not their
members (`crates/kestrike/src/storage/cache/coverage.rs`, `Fencing::census`:
"It counts the known values only, which an acknowledged write or a read set", and `PageCensus`:
"pub saturated: usize,").

The places differ on one more point: a target that completes its restart and its warm load can hold fewer
entries than the membership at the withdrawal. A data unit of the checkpoint that fails the same check on both
reads behind the withdrawal, with the same crc32c for the unit on both, loses the entries with a row on it.
The load installs the survivors and records the loss in `WarmReport`. For failed data units by themselves it
refuses only where they leave no whole entry of the slot.
A slot whose intact units contradict each other or unit 0's counts loads cold, whatever entries the failed
units left whole (`crates/kestrike/src/storage/recovery/mod.rs`, row `slot-contradiction`). Two units that
name different forms are one such contradiction, over forms 0, 1 and 2, the forms the decode reads
(the same row: "a data unit names another form than unit 0 or than another data unit").
A data unit that names one of them counts its
form once its identity, its chunk checksum and, on an area of the `Sealed` verdict, its sector stamps pass,
also where that unit then fails its own content check alike on both reads; a unit whose two check results or
two crc32c values differ counts no form, and neither does a data unit that names any other form, which fails
its content check under row `unit-data-content`. No build of today writes a slot of two forms:
one encode writes every unit of its slot in one form. That form is 2 where an object of the cut lies on a shared tail page, or where the owner has the right to write one, which no owner of this build has
(`encode_counted` of the same file as the next place, named with no quotation), and else form 0
(`crates/kestrike/src/storage/recovery/checkpoint.rs`, the module's documentation:
"form 1, one row per extent of an entry, entries in capture order and extents in sequence order. The encode",
and behind those words, with no quotation, form 2 for a cut that states places and form 0 for every other). A torn
unit 0 loses no entry, and an intact unit 0 whose counts or form fail refuses the slot
(`crates/kestrike/src/storage/recovery/mod.rs`, rows `unit-count` and `unit-0-counts`:
"The slot loads cold with `StaleWrite`"). The loss of a checkpoint unit that fails its check, in the section on losses, gives
the cited places (`crates/kestrike/src/storage/volume/warm.rs`, `stage_warm`: a load whose failed units lose
"entries installs the rest and keeps its damage as the loss record, which the recovery report carries").
That statement stands on two entries of `docs/DECISIONS.md`. The entry of 2026-12-15 on the eligible membership
takes out of the membership the entries that accounted damage excludes: the membership is the model's set
"less the entries that an acknowledged invalidation, an expiry, a tombstone on the frontier at or above the cut or accounted damage excludes".
The entry of 2026-12-15 on a recovery under corruption is completed by the decision of 2026-12-16 in
`docs/DECISIONS.md`:
"A recovery that meets damage keeps the behavior that the code had on 2026-12-15, by kind of damage". So this
record states the behavior of the base branch's last commit of 2026-12-15 (UTC), `b36a341437d3`, as retained
under corruption by the 2026-12-16 decision in `docs/DECISIONS.md` that opens "A recovery that meets damage",
subject to the order decided in the `docs/DECISIONS.md` entry at `d0e27e47` that opens
"The suffix replay excludes the replaced identity of a REPLACE record that decoded whole" (for that order's
replay outcomes in the production source as test builds compose it: `simulation result` on hand-packed replay
cases, `verification/obligations.json`, `whole-replace-excludes-its-old-identity-at-a-failed-new-entry`, job
`workspace`; deployment takes DEPLOYED-COMPOSITION as an `external assumption`). At `b36a341437d3`
and
at `399ab7e0`, replay skipped such a REPLACE if its new entry failed the reader's limits or session check;
under the decision it excludes the old identity first. Both orders leave the damaged history unfit to install.
In citations
to places outside the three records, the quoted words stand at that commit except for the groups named below,
which the base branch took later. The words of the close clause of EXCLUSION-BEFORE-REUSE in
`crates/kestrike/src/storage/recovery/mod.rs` stand at `399ab7e0`. The
cold fallback row's documentation of `fall_back` on a drop that reaches the clear, but for its line on a load's
refusal, and, in the point on a host
loss, the comment in `Sender::round` in `crates/kestrike/src/net/owner.rs` stand at `d0e27e47`
and not at `399ab7e0`; the quoted REPLACE
decision stands in `docs/DECISIONS.md` at `d0e27e47`.
Four groups stand at `083e88a7a736bc3fb42fefe068a1090a154e2264` and not at
`a73f6c1373601927902bfb386286198f2488ef09`: the
quotation of `crates/kestrike/src/failover/reconcile.rs` that names `Reconciler::flip` in a code span,
where the earlier commits hold a link; the documentation of `CaptureError::NoFreeCheckpointSlot` in
`crates/kestrike/src/storage/recovery/capture.rs`; in the cold fallback row, the module documentation's
last two quoted lines on the clear, the paragraph of `fall_back`'s documentation on `refused` and the call of
`fall_back_owner` quoted from the body of `fall_back`; and, in the point on a host loss, the fence sentence of
FLIP-ENTRY in `crates/kestrike/src/failover/zone_loop/replace.rs`.
Two groups stand at `b6dc9b3f22bd5035b2211219edddd0c165a8c165` and not at
`083e88a7a736bc3fb42fefe068a1090a154e2264`: in
the loss row of a checkpoint unit that fails its check and in the point above on a target that holds fewer
entries, the sentence of row `unit-0-counts` of `crates/kestrike/src/storage/recovery/mod.rs` on a torn unit 0,
and the two quotations of
`crates/kestrike/src/storage/recovery/checkpoint.rs`, on the form tally and on the rows of form 1,
with the case's name quoted from `crates/kestrike/src/storage/recovery/compact_unit_tests.rs`; and, in the
loss row of the unflushed tail of a suffix, the sentence of `Owner::receive_fill`'s documentation in
`crates/kestrike/src/net/owner.rs` on a fill that the installed fencing refuses.
Six groups stand at `d81861065cc02f5f9662d1d5e73a7bd9537af1cf` and not at
`b6dc9b3f22bd5035b2211219edddd0c165a8c165`: in
the loss rows of a checkpoint unit that fails its check and of the unflushed tail of a suffix, the three
quotations of `crates/kestrike/src/storage/recovery/checkpoint.rs` on a load's second read, from
CONFIRM-BEFORE-COUNT, the type `Seen` and `SlotDecode::compare`, and the case's name
quoted from `crates/kestrike/src/storage/volume/suffix_failed_tail_tests.rs`; in the loss row of the
unflushed tail of a suffix, the words on a block mistaken for the tail and a suffix closed at its certified end, from REFUSE-BEFORE-ACK of
`crates/kestrike/src/storage/recovery/suffix.rs`, CLOSED-TAIL of
`crates/kestrike/src/storage/recovery/delta_replay.rs` and the row `suffix-closed` of
`crates/kestrike/src/storage/recovery/mod.rs`, with the three cases' names quoted from
`crates/kestrike/src/storage/checkpoint_tests.rs`, `crates/kestrike/src/storage/volume/suffix_entry_cap_tests.rs` and
`crates/kestrike/src/net/takeover_history_tests/failed_tail.rs`; in the same row, the first quoted line of
`SuffixReport::installable`'s sentence on tails; in the loss row of an entry that the
load's conversion omits, the two quoted lines on the field `omitted` and the quotation on the field `expired`
in `crates/kestrike/src/storage/volume/report.rs` and the sentence of
`crates/kestrike/src/storage/volume/warm.rs` on the omission count, with the quotation on the field `expired`
again in the section on the membership at the withdrawal; in the grid's cell of an acknowledged
mutation across a crash, the two lines of the documentation of `WarmSource`; and, in the point on a host loss, the
three lines of `Reconciler::flip_to`'s documentation on FLIP-FENCE in
`crates/kestrike/src/failover/reconcile.rs` and the line LEFTOVER-DETACH of
`crates/kestrike/src/failover/zone_loop/reclaim.rs`.
The following groups stand at the commit this record cites and not at
`d81861065cc02f5f9662d1d5e73a7bd9537af1cf`: the words of
FRONTIER and NO-SKIP of `crates/kestrike/src/storage/recovery/delta_replay.rs`, but for "hole is the tail.";
the words of the replay that folds its suffixes, from `Fold`, the last condition of `SuffixReport::installable` and the
field `wide` of that file, from `crates/kestrike/src/storage/recovery/held.rs` and the case of
`crates/kestrike/src/storage/recovery/held_tests.rs`, from `ReplayJob::finish` of
`crates/kestrike/src/storage/recovery/checkpoint.rs` and from the refusal `Entries` of `stage_warm` of
`crates/kestrike/src/storage/volume/warm.rs`; in the item on a removal record, the comment in the body of
`begin_capture` of `crates/kestrike/src/storage/capture.rs` and the case of
`crates/kestrike/src/storage/volume/cut_identity_tests.rs`; in the section on the fifth exclusion, the words of
`quint/README.md` on a committed INVALIDATE and on the oracle's judgment, with the third and the fourth quoted
lines of the module documentation in `crates/kestrike/src/oracle/preservation.rs`; the second
line of SOURCE-LICENSES of `crates/kestrike/src/storage/volume/warm.rs` in the section on words; the words of
row `slot-contradiction` of `crates/kestrike/src/storage/recovery/mod.rs` on a second form; in the loss row of a refused warm load, the documentation of `LoadCause::Later` in `crates/kestrike/src/storage/recovery/load_guard.rs`; in the cold fallback
row, the line of `fall_back`'s documentation on a load's refusal and the two lines of `fall_back_owner`'s body
that pair the refusal with its cause; in the section on the limit of a tenure's captures, the words of
`Storage::cut_intact`'s documentation in `crates/kestrike/src/storage/capture.rs` on a storage with no attached
volume; and, where this record gives the eligible membership, the line of `eligibleIn` in `quint/preserve.qnt` on
the covered, the expired and the lost payloads.
The guarantees keep that date unless amended by
decision; the later wording of the close clause does not move it. At the end of 2026-12-15 (UTC), the date the
decisions give for the guarantees and the recovery behavior retained by the 2026-12-16 decision in
`docs/DECISIONS.md` that opens "A recovery that meets damage", the index in
`crates/kestrike/src/storage/mod.rs` already named the close case and, for a service call that observed
admission closed under the gate, `reusable` in `crates/kestrike/src/storage/recovery/durable.rs` admitted a
retired slot at any position exactly when it held no rights; on 2026-12-16 the base branch took the close
clause that EXCLUSION-BEFORE-REUSE quotes from `crates/kestrike/src/storage/recovery/mod.rs` and later reached
`399ab7e0`, `d0e27e47`, `a73f6c1373601927902bfb386286198f2488ef09`,
`083e88a7a736bc3fb42fefe068a1090a154e2264` and `b6dc9b3f22bd5035b2211219edddd0c165a8c165`.
Independently of the 2026-12-16 decision in `docs/DECISIONS.md` that opens "A recovery that meets damage", the
completed, undamaged handoff load is compared with the withdrawal membership less live-only bindings, versions
excluded by fenced coverage, and permanently expired pairs (a reading of the production source as test builds
compose it, with these external assumptions: DURABLE, END-foreign, NEW-EXCLUSION, EXPIRY-CLOCK,
STORE-CONTRACT, SAME-VOLUME, ONE-SLOT-COUNT, PUBLISH-INTERVAL, COMPLETED-LANDS-NO-LATER and S2 for the handoff cells, TRANSFER-KEEPS-MANIFEST, CUT-EVIDENCE-CURRENT and HANDOFF-BUILDS beside them, GATE-BEFORE-MEDIUM
for the reads, RESTORE on rollback, CLOCK-PROVIDER and ONE-CONTRACT for warm conversion, and
DEPLOYED-COMPOSITION for deployment). For expiry, the stored deadline
must be at or below the earliest bound, reduced by one second to a floor of zero on a stepped scale.
Versions excluded by fenced coverage include those on pages that the successor's complete fence found
saturated. The subtraction describes what the load keeps of that membership; it does not redefine the membership
at the withdrawal. A member
omitted on that account counts once under the loss of an entry that the load's conversion omits; `omitted` is
one total that names no key and no single cause, not an audit of single objects
(`crates/kestrike/src/storage/volume/report.rs`, `WarmReport`: "pub omitted: u64,").
`HandoffCutIsExact` stays the model's
property under the model's own faults, which damage blocks of the suffix alone (`quint/README.md`, the suffix
model: "block below the certified end may be damaged."), and the membership stays fixed at the withdrawal.
The property also speaks of a recovery that runs. Where the replay reports damage the model's property makes
its exception, and the warm load refuses the whole slot, as the section on losses states.

## Recovery events

Five recovery events, each with the guarantee it rests on. Where an event rests on a row of the grid, its
assumptions are that row's lists, with what the grid's rules give beside every list.

| Event | The guarantee it rests on | Assumptions |
| --- | --- | --- |
| After a crash that follows an acknowledged invalidation, the object stays invalidated across restarts and transfers (not kept for each object that the INVALIDATE removed: where the crash loses the record of a removal, a warm load can bring back an object whose key and version the fenced coverage does not exclude. By reading, three such objects: one of the requested key at a nonzero version below the interval, such as version 3 behind an INVALIDATE of versions 5 to 9; one of the requested key above the interval, which a repeat of the INVALIDATE took out while its page stood full in memory, where the write of that full page never commits and the answer to the repeat rests on the coverage that was committed ahead of it; and one of another key whose fingerprint in memory equals the requested key's. No case of the tree that holds this row shows them; the change by which an acknowledged INVALIDATE keeps out each object that it removed carries them). As the code stands, the covered versions stay out across restarts and transfers. | The row of an acknowledged invalidation. The coverage only grows (`quint/README.md`, the coverage model's `CoverageNeverDecreases`: "No page's fence or blocked set shrinks across its committed writes"), each next tenure fences every page before it serves (step 9 of `crates/kestrike/src/failover/restart.rs` and of `crates/kestrike/src/failover/takeover.rs`), and the warm load omits what the fenced coverage covers (RETAINED-OR-REFUSED). The same coverage refuses a later FILL of a covered version (`Fencing::admits`, which the section on the fifth exclusion cites). The event speaks of what the owner serves and admits behind the acknowledgment, and of no erasure: the invalidated object's bytes stand on the volume until a later fill is written over their place (`crates/kestrike/src/storage/mod.rs`, a receive writes its extent to the end, "zeroing the bytes from the record's end to the extent's end"), and a saturated coverage page stores no entries. It excludes every version of every key mapped to its page number. If the INVALIDATE's page is not saturated, it stores the key in an interval entry (`crates/kestrike/src/storage/cache/coverage.rs`, `ENTRY_LEN`: "The bytes of one encoded entry: the 32-byte key, then the interval's low and high bounds"). | Those of the row of an acknowledged invalidation. |
| An invalidation whose outcome is unknown at a crash or at a transfer is treated as an invalidation. | The fifth exclusion rests on the decision of 2026-12-15 in `docs/DECISIONS.md` that opens "An invalidation whose outcome is unknown at a crash or at a transfer". A coverage write that commits the request's entry carries its interval forward if the successor fences every page under the writer's shard page count and each later write of that page preserves the prior blocked set, as the coverage writer does (see the item on a version left out by the fenced coverage, in the section on the fifth exclusion); the load omits versions the successor's fenced coverage excludes. A record of this removal read whole in the suffixes from the cut excludes the incarnation it names. A loaded checkpoint reflects the removal if its start-of-pass snapshot omits that incarnation as a result of the removal. Neither the removal record nor the checkpoint bars a later FILL by itself. After a crash or an unplanned host loss, behind a successful fence of every coverage page and on an installable recovery, UNRECORDED-INVALIDATE ends the decision's reading for an INVALIDATE that the owner never acknowledged and that reached none of these three inputs. At a planned transfer the boundary states what happens when the unacknowledged INVALIDATE removed an incarnation before withdrawal but left neither a committed coverage write nor a whole removal record in the sealed suffix; if the request's outcome is unknown at that transfer, the decision named in this row directs recovery to leave the object out until a model and a conformance check establish the other reading. | Use the assumptions of the acknowledged-invalidation row for fenced coverage (with the shard record keeping its original page count and each later committed write of the page preserving its prior blocked set), the acknowledged-mutation row for the removal record and the published-checkpoint row for the checkpoint, in the column for the recovery event. The history in which an object joins the membership behind the start of the capture pass whose checkpoint the recovery loads, the INVALIDATE removes it and the recovery restores it from its INSERT record is a source reading of the owner as test builds compose it, not a run; no attach ran. Applying it to a deployed owner assumes DEPLOYED-COMPOSITION, an external assumption. The client's part of UNRECORDED-INVALIDATE applies. |
| Over a corrupted or unreadable checkpoint unit or journal block, recovery serves correct bytes alone and accounts each lost object to a cause that the section on losses names. | The read's checks (`crates/kestrike/src/storage/mod.rs`, the module's index of invariants: "IDENTITY-BEFORE-BYTES: a volume read exposes payload bytes only as chunks whose crc32c matched the header's table"), the locality of a failed unit's loss (`crates/kestrike/src/storage/checkpoint.rs`, `RootNamedByStore`: "loses only the entries with a row on it (`LossIsFaultLocal`)"), and the rows of the section on losses, which name the cause of each loss. `docs/DECISIONS.md` decides what a recovery keeps beside the damage in its 2026-12-16 entry that opens "A recovery that meets damage keeps the behavior that the code had on 2026-12-15, by kind of damage"; the general refusal order is a reading of the production source as test builds compose it (deployment takes DEPLOYED-COMPOSITION as an `external assumption`), and a `simulation result` is the basis for one atomic-layout case of each of that entry's twelve named corruption-table rows on the simulated device (`verification/obligations.json`, `warm-attach-counts-what-each-corruption-row-installs-and-gives-up`, job `workspace`; DURABLE for completed writes). One damaged block is accounted otherwise: where a suffix's first hole is a block at or above the certified end that did not pass its identity and crc checks, with no block of its suffix behind it that passed them (not kept: a hole with whole blocks of its own write command alone behind it is classed so too, by a_block_lost_in_a_completed_command_is_damage_under_a_later_command_and_the_tail_under_its_own_command_alone; the change to one journal block a command carries it), the replay classes the hole as the unflushed tail and not as damage, as the section on losses states. A damaged block behind an earlier hole of its suffix takes no class of its own: the first hole carries the class, and where that hole is damage the load refuses. | Those of the rows of an acknowledged mutation and of a published checkpoint, in the grid's column for the crash, the host loss or the planned handoff that the recovery follows. |
| The model's statement for a planned handoff whose transfer write lands is that the successor recovers exactly the eligible membership. A running successor installs that membership less what this row names, and nothing where its start is refused. | The cells of an acknowledged mutation and of a published checkpoint across a planned handoff: `HandoffCutIsExact`, with THE CUT RULE of `crates/kestrike/src/failover/planned/machine.rs` as the order that the withdrawal keeps. The membership is the one that the section on the membership at the withdrawal defines, with the differences it names. The transfer write preserves the checkpoint, cut and ancestry already in the certified record. The successor must still restart and load; replay, damage and conversion govern what it can install. The model permits a different recovered set only if replay reports damage and an LSN in the half-open interval from the cut to the prior head was damaged (`quint/suffix.qnt`, `HandoffCutIsExact`: "or (damage and damagedLsns.exists(l => l >= cut and l < prior._4)))"). For a target that completes restart and warm load with no failed unit or reported damage, compare the members of the fixed withdrawal membership that it installs with that membership less live-only bindings, versions excluded by fenced coverage (including those on pages its own complete fence found saturated) and permanently expired pairs. A member omitted because its page is saturated counts once under the loss of an entry that the load's conversion omits; `omitted` is one total without keys or separate causes, not an audit of single objects. The expiry bound is the earliest reading less one second on stepped time, saturating at zero, and the earliest reading itself on smeared time. Separately, a failed data unit costs its rows; only a load that can still commit installs its otherwise eligible survivors, as that section states with the two decisions it stands on. | Those of the two cells. |
| Where the transfer write is refused or its outcome is unknown, the outgoing owner reads the shard record from a view submitted after that outcome. Its next step is one same-host restart if the record names its tenure, or a deposed exit if the record names a later tenure. An alarm of the store's client on the transfer ends the incarnation withdrawn, and a withdrawal that an earlier cause began keeps the exit of that cause. | `crates/kestrike/src/host/duties_roll.rs`, TRANSFER-OFF-POLL: after a refused or unknown outcome the duties feed the machine only "the shard record of a view submitted after that outcome: a record naming this tenure ends in one same-host" "restart ([`Rerun::Planned`]), and a later tenure ends [`Exit::Deposed`]". `docs/runbooks/failover/RB-handoff.md`, the section on what the code does: "After a refused or unknown transfer the owner reads the record from a view issued after the outcome: its own" tenure restarts once. `docs/runbooks/failover/RB-unknown-write.md`, the section on what the code does: "A planned transfer write that returns unknown leaves the outgoing owner withdrawn. It reads the shard record" from a view issued after the outcome. A transfer of unknown outcome can still commit behind that read. The restart's own bump settles it where the bump is acknowledged against the transfer's version, not where it merely fails its version condition, and a bump that times out or loses its acknowledgment refuses with no session: `crates/kestrike/src/failover/restart.rs`, NoEpochReuse, says that "the session comes only from the acknowledged success of this attempt's own bump" and that "no later read of the shard record licenses proceeding", and `quint/README.md`, the tenure model's run `handoffUnknownUncommittedRestarts`, that "The reply is lost with the transfer undecided; `h1`'s restart bumps first, the transfer fails its condition on `E`". `quint/README.md`, the tenure model's `NoEmissionAfterTransfer`: "No attempt takes a command action under the tenure it transferred". | STORE-CONTRACT; for the restart's recovery, what the column of a crash names. Where the transfer of unknown outcome committed, the target's recovery is that of the event above. |

## The limit of a tenure's captures

A tenure publishes at most as many captures as the volume's recorded layout has checkpoint slots (not kept:
a tenure takes a written slot again, of single reach by
`a_tenure_of_single_reach_stages_a_slot_it_left_and_one_of_shared_reach_stages_each_slot_once` and of shared
reach by reading; the change to one write a place carries it). As the
code stands, a tenure of every reach takes a checkpoint slot again once its settled set names that slot no
more, so its slots bound the count of its captures only once that second use has ended (`docs/DECISIONS.md`,
the entry of
2026-12-28 that opens "What one bad end of a write leaves a tenure.":
"A tenure of every reach writes its journal's units and its checkpoint slots a second time behind its own completions").
The first write of the tenure's metadata area that ends without a success that the device posted ends the
second use for the rest of the tenure (the same entry:
"behind one bad end a written slot is taken no more, and a stage in such a slot is not published."). From that
write on, captures whose stages were reserved before it aside, the tenure publishes at most as many captures as the volume's recorded layout has checkpoint slots
that the tenure has not written, and every point of this section speaks of a tenure whose second use has
ended. The places of the second use are `PossiblyNamed::reuses` of
`crates/kestrike/src/storage/checkpoint.rs`, the set that `Duties::begin` of
`crates/kestrike/src/host/duties.rs` builds for a tenure of every reach, and the call of
`PossiblyNamed::stray` in `Duties::turn`, which this record names and does not quote. Refusing a
capture at the limit changes no member and is no loss: the section on losses holds no row for it, and no
object's absence is accounted to it.

- **The limit.** K is the count of checkpoint slots of the volume's recorded layout
  (`crates/kestrike/src/failover/records.rs`, `Layout`:
  "The volume's prefix layout: `M` metadata units, `K` checkpoint slots of `S` units, and the entry cap `N_max`."),
  and a tenure of K slots publishes at most K captures (not kept, as the opening of this section says). As
  the code stands, a tenure whose second use ended ahead of its first stage publishes at most K captures
  over K slots: a
  reservation of such a tenure takes no quarantined slot (`crates/kestrike/src/storage/checkpoint.rs`,
  `PossiblyNamed::free_slot` over the slots that no new reservation may take, named with no quotation).
  A tenure can publish fewer. A stage is one capture's staged checkpoint. It reserves a slot outside the
  possibly named set and outside the quarantine (`ReservedBeforeWrite`:
  "reserves one slot outside the set and the quarantine for one"), and a stage that
  `StagedCheckpoint::abandon` ends before its Publish is submitted publishes nothing: the call releases the
  reservation, and the slot is quarantined where a unit write was staged and free otherwise
  (`QuarantineUntilBarrier`:
  "and the slot of a staged checkpoint" "abandoned after a unit write, is quarantined for the rest of the tenure";
  `StagedCheckpoint::abandon`:
  "Ends the stage. An unpublished stage releases its reservation: the slot is quarantined once a unit write was"
  "staged and free otherwise."). A stage that is dropped with no such call before its Publish is submitted
  keeps its reservation, and every later reservation of the tenure is refused (`StagedCheckpoint`:
  "a stage dropped unpublished keeps its reservation, and every"
  "later reservation of the tenure refuses `Busy`.").
  A stage that ends after its Publish was submitted does not by ending change the set: the first submission
  ended the stage's reservation and entered its slot into the set, and the end of a stage acts only while the
  set holds that stage's reservation (`PossiblyNamed::consume`:
  "Ends `staged`'s reservation as its Publish is submitted; the Publish enters the slot into the set.";
  `PossiblyNamed::release_stage`:
  "Ends `staged`'s reservation when the set holds it, quarantining its slot when a unit write exposed it.").
  Apart from a tracked shard-record write that `Client::replace` refuses before calling `Store::write`, which
  `PossiblyNamed::abandon` removes as described below for a Publish and which the invariant's text leaves out,
  the set shrinks only on the acknowledged
  success of one of the tenure's own writes of the shard record, at a version at least the last settled one
  and with no own write submitted after it still unsucceeded. Until then the set holds the slot of each
  submitted Publish that the client did not so refuse, beside the slot, if any, that the store named before it
  (`PossNamedCoversStore`:
  "`PossNamedCoversStore`: [`PossiblyNamed`] holds every slot the store names or an own shard-record write whose"
  "outcome is unknown may name. Submitting a Publish adds its slot. The set shrinks only on the acknowledged success"
  "of an own exact-version write at a version at least the last one a success settled, with no own write submitted"
  "after it still unsucceeded, and then holds only the slot that write committed over."). That success
  settles the set: it leaves in the set only the slot that the committed record names, if it names one, and
  quarantines each dropped slot that the tenure wrote. It settles the set also over an earlier own write that
  has not succeeded, whatever slot that write named (`PossiblyNamed::succeeded`:
  "`version` is at least the last settled one and every own write that has not succeeded was submitted before"
  "`write`, the set becomes `named` alone and every slot it dropped is quarantined; otherwise `write` is marked").
  A tracked Publish write that `Client::replace` refuses before calling `Store::write` can never commit, and
  its slot is quarantined when the
  set no longer holds it (`PossiblyNamed::abandon`:
  "Removes `write`, which the client refused before sending any request, so it can never commit, and quarantines"
  "its slot when the set no longer holds it: the stage that wrote the slot may have left attempts on it.").
  The set still holds the slot where an earlier Publish of that slot was sent
  (`crates/kestrike/src/storage/checkpoint_tests.rs`,
  `a_retry_refused_before_sending_keeps_the_slot_an_earlier_sent_write_may_name`:
  "Set arithmetic over stages reserved directly on one slot: a later Publish of that slot that the client refuses"
  "before sending keeps the slot an earlier sent Publish may name. An exact retry of one stage is").
  A Publish's own write settles on the store's acknowledged outcome for it, or on the acknowledged success of
  a later own exact-version write of the shard record (`crates/kestrike/src/storage/checkpoint.rs`, `publish`:
  "storage from running between that read and the settlement of this Publish's write: the store's acknowledged"
  "outcome for it, or the acknowledged success of a later own exact-version write, after which it cannot commit. A").
  Such a tenure reaches K only where each stage that wrote a unit reaches its Publish and that Publish commits,
  since each slot then takes at most one reservation whose stage wrote a unit. Under
  the owner's duties, K is reached only where every capture's Publish settles, except the tenure's last, which
  can commit with its reply lost and stay unsettled (`publish`:
  "write whose outcome is unknown stays unsettled when this call returns."). After a Publish's store error
  the owner's duties settle the set before the next capture start: where the Publish was over a record that
  already named a checkpoint and no log reopen was owed at completion, no capture starts until a Confirm over
  a later view's read succeeds, and where
  it was a first Publish, over a record that named no checkpoint, or a Publish for which the log reopen was
  still owed, none starts until the open has run again from a later view and confirmed the
  shard record (`crates/kestrike/src/host/duties.rs`, the module's documentation:
  "After a Publish over a record that already named a checkpoint ends with a store error, a [`Job::Confirm`] over"
  "the next view's read settles the set before the next capture start.",
  "A first Publish over a record that named no checkpoint moves the open from `Opened` back to"
  "`Opening`, so the suffix opens, and after a store error back to `Viewing`, so the open runs again from the next"
  and "over the view's layout and named checkpoint, confirms the shard record by the tenure's own exact-version write";
  `crates/kestrike/src/host/duties_capture.rs`, `Duties::published`:
  "with the log closed runs its open again after this Publish: from `Opening` when the Publish returns"
  "`Ok(read)`, and from the view after a store error, as after a first Publish; a Publish refused before any").
  Where the store error shows the lane's client withdrawn, the tenure ends with no Confirm, so that Publish
  is the tenure's last (`crates/kestrike/src/host/duties.rs`, the module's documentation:
  "withdrawn ends the tenure with [`Rerun::Withdrawn`]: the client issues no further request, so the next").
  The rules of the set alone ask less, since a later write's success settles the set over an earlier write,
  in the words of `PossiblyNamed::succeeded` above.
- **The reason.** A slot that the tenure wrote and that leaves the possibly named set is quarantined for the
  rest of the tenure, because an earlier attempt may still land on it
  (`crates/kestrike/src/storage/checkpoint.rs`, `QuarantineUntilBarrier`:
  "a slot this tenure wrote that leaves the set" and "an earlier attempt may still land on it,"). The slot
  named at the tenure's start goes free when it leaves the set, since no attempt of the tenure reached it (the
  same rule: "and the slot named at the tenure's" "start, which no attempt of this tenure reached, leaves the set free.";
  `PossiblyNamed::quarantine_left`:
  "Quarantines each slot of `before` that the set no longer holds, except the slot named at the tenure's start,"
  "which goes free."). Against the attempts of earlier tenures, its going free rests on the step that ended them
  on the tenure's road, as the grid's rules name it, and the prefix model takes that as its END premise
  (`quint/README.md`, the prefix model:
  "shrink drops; this model adds that exception for the", "start's slot, which rests",
  "on the END premise that the tenure's fence ended" and "every earlier attempt."). The start's slot goes free once.
  The set holds it as the start's slot only while it stays in the set, and once it has left, a capture that
  writes a unit to it makes it a slot that the tenure wrote (`crates/kestrike/src/storage/checkpoint.rs`,
  `PossiblyNamed`, the field `fenced`: "The slot named at the tenure's start while it stays in the set.").
  Each slot takes at most one reservation whose stage wrote a unit, so the start's slot counts among the K
  (not kept, as the opening of this section says: as the code stands, this holds once the second use has ended)
  (`PossiblyNamed::release_stage`: "quarantining its slot when a unit write exposed it.").
- **At the limit.** A capture start with no free slot is refused before its pass starts, and so before any
  unit is submitted: the capture start asks the set for a free slot and refuses when it has none
  (`crates/kestrike/src/storage/checkpoint.rs`, `PossiblyNamed::free_slot`:
  "A capture start takes `free_slot().is_some()`"
  "as its `checkpoint_slot_free` and refuses `CaptureError::NoFreeCheckpointSlot` on `false`";
  `crates/kestrike/src/storage/recovery/capture.rs`, `Capture::start`, among the errors of the function that
  starts a pass: "`NoFreeCheckpointSlot` if `checkpoint_slot_free` is false."). The placement check refuses a
  stage in the same state before any unit is submitted (`crates/kestrike/src/storage/volume/placement.rs`, the
  module's documentation:
  "The pure checkpoint-slot placement check, which refuses a capture before any unit is submitted when every slot is unavailable or the entry count exceeds `N_max`.").
  The refusal's documentation names four causes, and the limit is the third. In the first three the caller
  reported no free slot. The fourth is a storage whose attached volume bound no layout over the storage's
  metadata units, where a capture start and a proof both refuse
  (`crates/kestrike/src/storage/recovery/capture.rs`, `CaptureError::NoFreeCheckpointSlot`:
  "No checkpoint slot can be written. The caller reported none free: a stage holds the reservation, the layout"
  "fails its floor, or every slot is possibly named or quarantined. Or the storage's attached volume bound no"
  "layout over the storage's metadata units, so it stages no checkpoint unit and opens no suffix; a capture"
  "start and a proof both refuse there."; for a proof, the documentation of `Storage::cut_intact` in
  `crates/kestrike/src/storage/capture.rs` sets a storage with no attached volume under the same refusal, which
  "covers a storage with no attached volume and an attach that carried no layout, one over other units, one that fails its floor or one with zero delta blocks").
  The duties reach the fourth cause through no start of theirs: their open stops before it builds a set
  where the volume admits no layout, by the decision of 2026-12-16 in `docs/DECISIONS.md` that opens
  "A proof is returned only behind an attach that bound a layout".
  The duties count a refused start of theirs and report it to the roll, the owner-raised same-host restart at a
  tenure bound (`crates/kestrike/src/host/duties_capture.rs`, `Duties::captures`:
  "`refused` counts refused starts"; `bound_refused`:
  "Reports a refused start or stage to the roll. `bound`, a start with no free checkpoint slot or a stage refused"
  "for placement, sets [`Duties::roll_due`] and leaves the roll unpublished."). Duties built through both the
  capture and the roll builders may start a bound roll if its guards hold and no accepted restart or transfer
  is pending; a roll that starts may resume the tenure before withdrawal
  (`crates/kestrike/src/host/duties_roll.rs`, `roll_start`:
  "if let Some((request, received_us, views, cap)) = roll.accepted {"; `perform`: "owner.resume(reason);").
  One start condition is that the duties'
  read names the viewed record's checkpoint and cut. A record that names a standby starts a roll at
  the tenure's bound. A record that names none, of any reach, starts a roll only once the duties hold a
  composition of the next start and the tenure's open is the roll's least period old. Behind a failed write of the
  metadata area such a roll waits for no age where the supervisor started the incarnation that period or more behind
  the start before it, or as its first (`crates/kestrike/src/host/duties_roll.rs`, `roll_starts` and `roll_ready`).
  `roll_starts` also asks the tenure's own suffix in the viewed record and room in that record for the
  restart's bump and for one attempt behind it. ROLL-START names the tenure that rolls
  (`crates/kestrike/src/host/duties_roll.rs`, the module's invariants:
  "ROLL-START: a roll starts only for a serving tenure with a capture policy and an idle capture pass, at `Opened`").
  A tenure whose log stayed closed rolls under a rule of its own, with the reopen still owed, and each such
  roll follows one exhaustion of the tenure's checkpoint slots (the same invariants:
  "CLOSED-LOG ROLL: a tenure whose log stayed closed since its open, with the reopen still owed, rolls when the view"
  and "roll follows one exhaustion of the tenure's checkpoint slots, a refused pass waiting one view period, and").
  A third rule meets ROLL-START's own-suffix condition for a tenure whose Publish cut at the end of its
  reserved suffix and so dropped that suffix from the record: with the handoff due, no reopen owed and a
  checkpoint named in the view, a view that names the read's checkpoint and cut and a duties' read that shows
  no suffix of the tenure's own meet that condition (the same invariants:
  "BOUND-CUT ROLL: a Publish whose cut reaches the end of the tenure's reserved suffix drops that suffix from the"
  "record, and at the tenure's bound the store step leaves the record as that Publish wrote it. With the handoff"
  "due, a view that names the read's checkpoint and cut and a duties' read that shows the dropped suffix satisfy"
  "ROLL-START's own-suffix condition."; the same file, `cut_at_handoff`:
  "&& !self.open_again" "&& record.checkpoint.is_some()").
  A roll that starts by this rule behind a start refused for no free slot publishes nothing, since that
  refusal left the roll unpublished, in the words of `bound_refused` above
  (`crates/kestrike/src/host/duties_roll.rs`, `roll_start`:
  "let publish = !self.roll_unpublished && !self.open_again;").
  So a start refused for no free checkpoint slot or a stage refused for placement makes the roll due and does
  not by itself start it. Where the conditions of none of the three
  rules hold, no such roll starts, and the flag stays set
  (`crates/kestrike/src/host/duties.rs`, the module's documentation:
  "`roll_due`, once set, stays set for the rest of the tenure."). A tenure that gets such a refusal at the
  limit while the
  record still names no checkpoint is in that state while the record it views shows no suffix of its own. That state ends with the tenure at a capture start refused for want of a slot: where the duties' read still names no checkpoint, the duties hold the set without a free slot, no attempt is unsettled, no planned exit runs and the owner is open to writes (its authority is neither withdrawn nor closed, its readiness is live, and it is neither lost nor poisoned), the refusal ends the incarnation with a rerun (`crates/kestrike/src/host/duties_capture.rs`, `Duties::first_unplaced` and `Duties::unreplaced`). The
  record as the tenure's own open left it shows none, since `Duties::begin` requires empty ancestry when no
  checkpoint is named (`crates/kestrike/src/host/duties.rs`:
  "let manifest = record.checkpoint.is_some() || record.ancestry.as_slice().is_empty();") and the open asks
  for no reservation over that record
  (`crates/kestrike/src/storage/checkpoint.rs`, `open_suffix`:
  "While `read.value().checkpoint` or `storage.block_write()` is `None`, `open_suffix` returns `read` with `false` ahead of every store request.");
  the third rule asks a checkpoint named in the view; and the tenure owes no reopen, which an open owes only
  where it settled closed on a refused reservation
  (`crates/kestrike/src/host/duties_roll.rs`, `Duties::unopened`:
  "holds certified to the end the warm load established: the open settled closed on a refused reservation, which").
  A roll raised because the tenure has no free checkpoint slot publishes nothing
  (`crates/kestrike/src/host/duties.rs`, the module's documentation:
  "Either placement condition suppresses the roll's Publish for the";
  `crates/kestrike/src/failover/planned/machine.rs`, `ExitKind::Roll`:
  "The owner-raised same-host restart at a tenure bound. `publish` is false for a roll raised because no"
  "checkpoint slot is free: that roll skips the capture and the Publish."). Until a roll starts the tenure
  serves hits, and a suffix that is open refuses mutations at its bound
  (`crates/kestrike/src/host/duties.rs`, the module's documentation:
  "Until a roll starts, the tenure keeps serving hits and its log refuses mutations at the bound."); the next
  point cites that bound and says what a log that is not open does. Duties with either builder missing start
  no such roll (the same documentation:
  "With either builder missing no bound roll starts").
- **What it costs.** Once no Publish of the tenure is unsettled and every slot but the one that the store names, if it names one, is quarantined, the
  tenure publishes no later capture: a quarantined slot stays so for the rest of the tenure, in the words of
  `QuarantineUntilBarrier` that the point on the reason quotes. A capture's Publish writes its cut into the
  shard record (`crates/kestrike/src/storage/checkpoint.rs`, `VerifiedBeforePublish`:
  "It writes the proof's suffix cut"), so no later capture of the tenure moves the cut. A suffix that still
  admits mutations can grow toward its bound in that time
  (`crates/kestrike/src/storage/recovery/suffix.rs`, `SuffixLog::record`, named with no quotation: it refuses
  a record whose last block would reach the log's capacity or the tenure's bound), and a required log that
  never opened admits none
  (the same file, `SuffixLog::require`:
  "recorded once the log opens, and refused `Closed` until then and after a close."). Each of these refusals
  precedes any change, and so any acknowledgment: the suffix's refusal of a mutation, at that bound or while
  the log is closed, and the refusal of a reservation (the same
  file, REFUSE-BEFORE-ACK: "REFUSE-BEFORE-ACK: every refusal precedes any change.";
  `crates/kestrike/src/storage/checkpoint.rs`, `ReserveRefusal`: "A refusal changes nothing."). A log that
  nothing requires is in a third state: its fills and removals can proceed with no suffix record, and none
  meets a
  refusal of the log (`crates/kestrike/src/storage/capture.rs`, `capture_membership_guard`:
  "an unrequired log's FILLs and removals proceed unrecorded, as they do with no suffix"). Once its last pass
  has ended, the log of a tenure with no free checkpoint slot is in that state where no warm install, no
  returned proof and no open required it, since a capture pass's hold of the log ends with the pass
  (`crates/kestrike/src/storage/recovery/suffix.rs`, `SuffixLog`:
  "A warm install and a proof `cut_intact` returns require the log, so every logical membership"
  "change is recorded or refused from then on, and the tenure opens it once its record names a checkpoint, which"
  and "earlier pass [holds](Self::hold) the log required while it runs, so no unrecorded change can release it.";
  `SuffixLog::hold`:
  "Ending the" "hold withdraws that requirement and leaves one that [`require`](Self::require) or an open made.");
  no later capture of the tenure names a change that proceeds so, and such a change is no acknowledged
  mutation, which the words of this record define as a change whose record the suffix admitted. The capture
  refusal itself is no loss, by the rule that opens the section on losses. A client can receive PUT RESULT for
  a later unrecorded fill, yet a restart that reaches bootstrap over a record that still names no checkpoint
  starts cold and does not restore that fill (`crates/kestrike/src/net/put.rs`, `publish`:
  "put.reply(serve, None, Kind::PutResult, None, 0);"; `crates/kestrike/src/storage/volume/warm.rs`,
  `WarmSource::new`: "record naming no checkpoint, whose tenure starts cold").
- **What lifts it.** Nothing inside the tenure: behind a write that ended without a posted success an earlier
  attempt may still land on a slot (`crates/kestrike/src/storage/checkpoint.rs`, `QuarantineUntilBarrier`:
  "and no in-tenure barrier ends such attempts."). The start of the next tenure ends those attempts by the step
  of its road, so a tenure's set starts with no slot quarantined (`PossiblyNamed::new` of the same file); its second use, which `Duties::begin` of `crates/kestrike/src/host/duties.rs` switches on, rests on COMPLETED-LANDS-NO-LATER. At a
  same-host restart the step is the first disable of the controller behind a killed process, by a start's
  proof under a mark of the running boot or else by the first connect, each only where it finds the
  controller enabled, whether or not its start goes on to serve, and the
  ended owner's own drain behind an orderly end (STOPPED-ENDS-LANDING for both), at the next tenure of one range
  in a living process of several owners the drain of that range (COMPLETED-LANDS-NO-LATER), at a
  takeover the detach of the lost host's instance (FENCE-EXCLUSION, with END-foreign beside it), at a planned
  transfer the outgoing owner's wait for its writes (COMPLETED-LANDS-NO-LATER, with END-foreign behind it), and at
  another restart's lineage arm the preempt of the other host's key (END-foreign). Each stays an
  external assumption, and the quarantine stays as the code holds it (`docs/DECISIONS.md`, the decision that
  opens "END-self, END-foreign and NEW-EXCLUSION stay external assumptions":
  "The quarantine rule of `crates/kestrike/src/storage/checkpoint.rs` and the fence gate of `crates/kestrike/src/storage/volume/fence.rs` stay as they are").
- **The standing checks.** A test of the set and of the capture start checks the refusal ahead of any unit
  in a layout of three slots, and it hands the set's own answer to the capture start
  (`crates/kestrike/src/storage/checkpoint_tests.rs`, `a_capture_with_no_free_slot_refuses_before_any_unit`:
  "A tenure that starts with a named checkpoint in a three-slot layout settles three captures, the first freeing the"
  "start's slot for the second, and then every slot is named or quarantined: a capture start refuses `NoFreeCheckpointSlot` before its pass begins, the reservation"
  "refuses, and neither the record nor any slot changes."; in its body: "possible.free_slot().is_some(),").
  A test of the duties checks the limit on a serving tenure. It asserts that no slot was staged by two
  captures, that the staged slots number the layout's slots and the duties' Publish count equals the number of
  staged slots, and that the roll is then due with no last-step signal showing a handoff and at least one
  refusal counted
  (`crates/kestrike/src/host/duties_step_tests.rs`,
  `a_tenure_that_used_every_checkpoint_slot_sets_roll_due_and_reuses_no_slot`, in its body:
  "slot {slot} staged by two captures", "the passes used every slot: {slots:?}",
  "each staged slot took a committed Publish", "assert!(duties.roll_due());",
  "assert!(!duties.suffix_due().is_some_and(|due| due.handoff));" and
  "assert!(duties.captures().refused >= Some(1));"). That count holds refused encode dispatches and stages
  beside refused starts
  (`crates/kestrike/src/host/duties_capture.rs`, `Duties::captures`:
  "one a view period while a refusal lasts, and refused encode dispatches and stages."), and a stage refused
  for placement sets the flag as a start with no free slot does, in the words of `bound_refused` above, so
  this test does not tell a refused start from a refused stage; the test above carries the refusal of the
  start.
  A test runs a roll with no free slot through its restart and checks the roll's kind, which for this trigger
  publishes nothing, and the attempt of the restart (`crates/kestrike/src/host/duties_roll_tests.rs`,
  `a_roll_with_no_free_slot_restarts_on_the_named_checkpoint_and_the_certified_suffix`:
  "assert_rolled(Trigger::Slot);"; `assert_rolled`: "let publish = trigger == Trigger::Handoff;" and
  "{trigger:?}: the restart runs at E + 1"), and the obligation record that lists the test says that such a roll skips
  the Publish (`verification/obligations.json`, the record
  `tenure-roll-restarts-at-e-plus-one-and-resumes-before-the-withdrawal`:
  "a roll for no free slot or a placement refusal skips the Publish"). The
  prefix model's section states the same limit for a set that takes no slot a second time (`quint/README.md`, the
  prefix model: "publishes at" and "most `SLOTS` captures."). The model's set that `drain` builds, as each tenure's set
  is built, takes a quarantined slot again until a unit command ends in another way than a posted success. The
  model states no count of the captures ahead of that end.
- **The pass at the open of a cold tenure.** This point states the behavior of the commit above, and not
  that of 2026-12-15. A tenure whose duties hold a capture policy and
  that opens cold, over a record that names no checkpoint,
  owes its first publication from that open: the duties' settle of that open sets the capture's
  publication due, and a due publication makes a pass's start due whatever the policy's time ceiling. Duties
  with no capture policy set none due at a cold open, start no pass and report the field unavailable
  (`crates/kestrike/src/host/duties.rs`, `Duties::settle`, the sentence of its documentation on an open that
  settles over a record that names no checkpoint and the arm of its body that sets the flag;
  `crates/kestrike/src/host/duties_capture.rs`, `Duties::capturing`, the paragraph of its documentation on what
  makes a pass due; `Duties::start`, in its body:
  "Most turns end here: no start is due until the policy's triggers, a due publication or the roll say so." and
  "A due publication counts as the byte trigger for this start, which clears it."). What that buys is the size of the pass: it is due when the open
  settles and not at the policy's time ceiling. Where its start is admitted on that turn, it captures what
  the tenure stored by then, and not what the tenure stored until the ceiling. A start that a busy capture
  mutex defers, or that is refused, leaves the publication due, and the pass captures the membership at its
  later start; a start refused on every try leaves no pass. Under a ceiling that is already due as the open
  settles, the ceiling alone can hold a ready start with a free slot until completion of a view submitted after the first check for a current checkpoint, and the rule can bring an otherwise admitted start forward. Where it
  publishes, the pass at the open is one of the K
  captures of a tenure whose second use ended ahead of its first stage, by the point on the limit. A pass at the open
  that ends unpublished behind a unit write of its stage leaves that stage's slot quarantined for the rest of
  the tenure, and one that ends ahead of its first unit write leaves the slot free
  (`crates/kestrike/src/host/duties_capture.rs`, the module's documentation:
  "a pass that ends unpublished after a unit write abandons its stage, which quarantines"). The rule holds no
  fill at the open, and that is its limit. A fill that commits while the pass at the open runs, ahead of that
  pass's first unit write, commits with no
  suffix record, as the point on what the limit costs says of a log that nothing requires, and makes the pass
  unpublishable, as does the unrecorded removal of a member that the pass's snapshot holds
  (`crates/kestrike/src/storage/recovery/capture.rs`, `Capture::joined`:
  "insertion while a pass is in flight makes the pass unpublishable. The member's step lies above the pass's";
  `Capture::left`:
  "an unrecorded member of the snapshot makes the pass unpublishable. A recorded removal lies at or above the").
  The pass ends unpublished with the publication still due. It staged no unit write, so its slot is free,
  and the retry starts at the earlier of two times:
  one view period behind that end, and the turn at which the policy's time ceiling next comes due. So under a
  ceiling shorter than one view period the retry starts no later than the ceiling alone would place it, and under a
  longer one it waits the view period unless the ceiling comes due first, in either case provided the start is otherwise admitted. From its first unit write a pass holds the closed log required until
  it ends, so the log refuses a fill and the removal of a resident object from that write on, and neither
  releases the pass (`Storage::hold_capture`, which `Duties::unit` calls ahead of each unit write).
  Where the pass at the open staged a unit write, it spent its slot,
  whether or not it published, and the retry waits for the time ceiling alone, under either ceiling: a stage
  whose unit writes fail, a Publish that is refused and a
  Publish that the store does not answer each spend a slot, and the publication that the open made due spends
  the tenure's K captures no faster than the ceiling does, one ceiling apart. That wait holds the due
  publication's own retries and no other start: a start that a planned exit asks for is not held by it and can
  spend the next slot ahead of the ceiling
  (`crates/kestrike/src/host/duties_capture.rs`, the module's documentation:
  "the slot; a Publish whose outcome is unknown leaves its slot possibly named until a later success settles it.";
  `Duties::finish`, the sentence of its documentation on a pass that staged a unit write).
  A refused start between them waits one view period more. A start that a planned exit asks for waits behind
  a held view period and behind a refused start's, and does not wait for the ceiling
  (`crates/kestrike/src/host/duties_capture.rs`, `Duties::finish`:
  "A pass that started while a publication was due and ended with it still due, its Publish refused or never"
  "submitted, holds the next start one view period, as a refused start does; a publication that came due while"
  and the sentence of its documentation on a read that names no checkpoint;
  `Duties::start`:
  "A refused start waits one view period.";
  in its body: "let due = now >= capture.start_at").
  The retry holds the closed log required while it runs, over what the tenure stored by its start, and its
  proof requires the log until the open that runs again behind a committed Publish opens it
  (`crates/kestrike/src/storage/recovery/capture.rs`, `Capture::start`, in its body:
  "Once an unrecorded change released a pass, each later pass holds the suffix required, so the changes that"
  "would release it refuse before their acknowledgment and the pass can publish.";
  `crates/kestrike/src/storage/capture.rs`, `cut_intact`, in its body:
  "A published proof makes the membership recoverable from its checkpoint, so every later change to it is"
  "recorded in the tenure's suffix or refused."), so the log refuses each
  fill while the retry runs and, where the retry reaches its proof, from the retry's start until
  that open, ahead of any
  change. A PUT's first PREPARE reads the log ahead of any claim of the storage, and reads a log that is
  required and not open as short of the journal's room: a PUT of one extent waits there ahead of its grant,
  with no payload written, and is granted where the log opens inside its wait or ends at the end of it, and a
  PUT of several extents ends at its PREPARE, each with the status `Contended` under a log that never opened
  and `ObjectPressure` under one that closed behind its open
  (`crates/kestrike/src/storage/capture.rs`, `Storage::admits_prepare`, which `reserve` of
  `crates/kestrike/src/net/put.rs` calls, the sentences of its documentation on the room it returns;
  `crates/kestrike/src/storage/recovery/suffix.rs`, `SuffixLog::admits_puts`, the sentence of its
  documentation on a required log; `crates/kestrike/src/net/put.rs`, the invariants of the module's
  documentation on the suffix log and on the journal's room, and `ReserveRefusal::status`, the two arms of
  its body that give a shortage of the journal its status). A placement of several extents that reaches
  its shard hold under a log required and never opened, as one whose log came to be required behind its
  PREPARE, ends there with the status `Contended`, with no payload written
  (`crates/kestrike/src/storage/capture.rs`, `Storage::admits_fill_record`, which `PutCore::place` of
  `crates/kestrike/src/net/put.rs` calls, the sentences of its documentation on what a placement asks and on
  its errors, and `history`, the arm of its body that gives `FillReserveError::HistoryUnready`;
  `crates/kestrike/src/net/put.rs`, `reserve_status`, the arm of its body that gives that cause the status
  `Contended`). A fill whose publication is the first to read the log, as that of a PUT whose PREPARE found the
  capture mutex held or was answered before the log was required, comes to it behind its whole record. Such a PUT
  keeps its place with its payload written: it publishes where the log opens or the retry's hold ends inside its
  wait, and otherwise ends 3 ms ahead of its deadline. A PUT answers the log's
  refusal by the log's state, as the journal's room names a shortage at a PREPARE: with the status `Contended` while
  the log is still required and has never opened and with `ObjectPressure` under one that closed behind its
  open, and a GET that joined the fill and that the fill's terminal decides reads the status of its PUT; a
  publication that expires and a GET that ends at its own deadline or admission read their own status
  (`crates/kestrike/src/storage/publication.rs`, `FillPublishError`,
  the variant `History`:
  "The tenure's suffix refused the publication's record, its log full, stalled, past its certified bound, at its",
  with the sentence of the documentation of `History` on what the refusal carries, `failure`, the two arms
  of its body that name `History`, and `install`, whose verdict on the in-bracket sample stands ahead of the
  log's answer; `crates/kestrike/src/storage/recovery/suffix.rs`, `SuffixLog::shortage`, named
  with no quotation; `crates/kestrike/src/net/put.rs`, `publish_status`, the two arms of its body that name
  `History`; `crates/kestrike/src/net/parked.rs`, the points of the module's documentation on what ends a
  parked GET, named with no quotation). A retry that ends
  ahead of its proof, as on a refused stage, ends its hold with it: fills commit with no suffix record again
  until the next retry starts, no sooner than the same rule places it, and that retry holds the log again
  (`crates/kestrike/src/storage/recovery/suffix.rs`, `SuffixLog::hold`:
  "hold withdraws that requirement and leaves one that"). Where a pass at the open that no change releases
  stages a unit write, the log refuses in the same ways each fill from that write
  until the pass ends, and where the pass reaches its proof, until the open behind a committed Publish. The tree gives a
  floor for the retry's start and no upper bound. With `e` the turn time at which the released pass ends,
  `s` the turn time at which the retry starts, `v` the view period and `c` the turn time at which the policy's
  time ceiling next comes due, `s >= min(e + v, c)`; each refused start between them sets the floor one view
  period behind its own turn (`crates/kestrike/src/host/duties_capture.rs`, `Duties::finish`, in its body:
  "capture.start_at = capture.start_at.max(now.saturating_add(view_us));"; `Duties::start`, in its body:
  "capture.start_at = now.saturating_add(view_us);"). A view period is at most half the withholding window,
  `v <= 5,000,000 / 2 = 2,500,000` microseconds (`crates/kestrike/src/host/duties.rs`, `VIEW_US`:
  "The longest view period, half the availability withhold's `W_US`.";
  `crates/kestrike/src/failover/withhold.rs`: "pub const W_US: u64 = 5_000_000;"). Where the retry reaches its
  proof, the refused span runs from
  the retry's start until the open that runs again behind a committed Publish opens the log; the tree sizes two
  parts of it in work, gives its unit writes a floor in time and gives no part of it an upper bound in time.
  The walk visits every slot of the pool, at most 41 a turn, or 410 under the plan of an instance NVMe drive, and
  none on a turn whose visit the storage answers unavailable,
  whatever the tenure stored (`crates/kestrike/src/host/duties_capture.rs`, `Pass::Walking`, named with no
  quotation: its comment gives the walk the policy's `walk_slots` slots a turn). The pass writes and reads back its units
  one command at a time, or two: while the journal presses a pass on an EBS volume, and on a rotating disk, where a
  run's read-back goes beside the write of the run behind it (the module's documentation:
  "cut's whole encode on the recovery helpers, one checkpoint-unit command at a time to write and read back every"),
  and a checkpoint of `N` entries of one extent each spans `U(N) = ceil(N / 41) + 1` units, so
  `U(4,100) = 100 + 1 = 101` (`crates/kestrike/src/storage/recovery/checkpoint.rs`, `units`:
  "The units a checkpoint of `rows` rows spans: unit 0 and one unit per [`UNIT_ENTRIES`] rows, the slot sizing of";
  `crates/kestrike/src/failover/records.rs`, `UNIT_ENTRIES`:
  "The checkpoint entries one 4 KiB unit holds after its header: `q = (4096 - 128) / 96 = 41`."). The duties
  stage each unit write once the capture policy says the unit is due, and the policy sets the next one due a
  paced interval behind the submission of a command of one unit
  (`crates/kestrike/src/storage/recovery/capture_policy.rs`, `CapturePolicy::submitted`:
  "schedules the next unit one interval after the actual submission time") and as many intervals behind a
  command of a run as the run holds units, so a pass that stages all `U(N)` units spends `U(N)` paced
  intervals, less those of its last command's units, or more on the duties' turn clock between its first and
  its last unit write. No code holds
  the time of one unit's write and read-back: that premise is unchecked, and no place of the tree states an
  upper bound of the span in time. A test of the duties checks the pass at the open on a cold tenure under
  fills from its open, on a fixture that admits the start on the open's turn: it
  asserts that no publication is due ahead of the open's settle, that the first pass starts on the turn the
  open settles and that the retry starts one view period or more behind the released pass's end, and it counts
  the fills refused `History` behind the retry's start and the span they fall in, on a scripted clock and a
  simulated device; a second test holds the same start under a time ceiling that is due at the open and
  shorter than one view period, and that the retry there starts at the ceiling; three more hold the retry
  behind a pass that staged a unit write: a cold tenure whose unit writes fail starts its passes one ceiling
  apart, and behind a first Publish that times out at the store with nothing committed the retry starts where
  the ceiling places it, on the turn the open stands opened again under a ceiling already due and one ceiling
  behind the first start under a longer one
  (`crates/kestrike/src/host/duties_capture_tests.rs`, the cases
  `a_cold_tenure_under_fills_starts_its_first_pass_when_its_open_settles`,
  `a_cold_open_under_a_time_ceiling_already_due_serves_the_owed_publication_and_retries_at_the_ceiling`,
  `a_cold_tenure_under_failing_unit_writes_spends_its_slots_one_time_ceiling_apart`,
  `a_cold_first_publish_that_times_out_uncommitted_retries_when_its_open_stands_opened_again` and
  `a_cold_first_publish_that_times_out_uncommitted_holds_its_retry_to_a_long_time_ceiling`).
