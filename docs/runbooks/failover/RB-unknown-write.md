# RB-unknown-write: an ownership write of unknown outcome

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 12 |
| Status | DRAFT |
| Outcome | The operator knows which tenure the shard record names, and the writer reaches the step that record decides: its same-host restart when its next incarnation reads its volume active and itself owner at `E > 0`, or its standby wait on that volume when it still reads the predecessor owner and itself standby after a takeover write; after a transfer write the target that reads itself owner on the active volume reaches its restart on rerun, or the withdrawn owner's transfer calls for one rerun if a view issued after the unknown outcome still names its tenure (the next incarnation reads its role again); a fresh acquisition's unknown bump on a shard record of shared reach is handed to [RB-retirement](RB-retirement.md) while its request covers the record's tenure; on a shard record of single reach (`Reach::Instance` or `Reach::Attached`) it opens no retirement, and the writer reaches its fresh acquisition again on a rerun as owner of the active volume at `E = 0`, continues a fresh acquisition on its own acknowledged bump to `E = 1` while that incarnation runs, or reaches its same-host restart on a new incarnation as owner of the active volume at `E > 0`; where no evidence names the writer of a held restart, the recorded owner's entry for the shard and active volume reads `entries.phase` `serving` at the record's tenure; or step 3 records its later-tenure deviation and stops, or the procedure stops at the indicated handoff or escalation, including the [recovery blocker procedure](RB-blocker.md). No write is retried. |
| Applies to / excludes | A restart's attempt bump, a takeover's compare-and-swap, a fresh first acquisition's writes or a planned transfer write whose store reply was lost or timed out. Excludes a write the store refused (see [RB-hold-store](RB-blocker.md#a-restart-held-on-a-store-error)). |
| Entry conditions | Alarm `unknown-recovery-write`, the blocker `RestartHeld` on a shard's row, or a planned exit that reads `restarting-transfer-unknown`. |
| Global abort | A step would retry the write, issue a device command, or act on a record read issued before the unknown reply. Stop and escalate. |
| Required access | Read access to the host reports (`{report_viewer}`) and to the store table `{store_table}` (`{store_read_role}`). |
| Decision authority | `{oncall}` decides every step; every step is READ-ONLY. |
| Highest effect and overlays | READ-ONLY |
| Execution ownership | `{oncall}` executes; a second engineer may observe. |
| Verification | A shard-record read issued after the unknown reply, and a later host report that shows the end the record decides: the restart's outcome; after a restart's bump or coverage fence whose held shard the former standby took over, the record naming that host owner and its entry reading `serving`; after a takeover write that did not commit, the writer in its standby wait; for a fresh acquisition's unknown first bump on a shard record of shared reach, the handoff to [RB-retirement](RB-retirement.md) with the entry still parked on its request, or, for a `retention` refusal whose bump committed, the restart of step 4's first branch or its `local` refusal; for a fresh acquisition's unknown first bump on a shard record of single reach, a record read that holds `E = 0` beside the outcome of the fresh acquisition the host runs again, or a record read that names this host owner at `E = 1` or above beside the outcome of its same-host restart, which bumps again, with no retirement request in either case; for a fresh acquisition's unknown enrollment write, the outcome of the fresh acquisition the host runs again; for a later tenure (step 3's deviation), the record read that names a third host or a later generation, and the writer's entry in its standby wait (`entries.phase` `standby`) under a third host, reading `entries.ended` `retired` under a later generation, still parked where a fresh acquisition parked on its request, or reading `entries.ended` `deposed` where one of its sequences was already running or its tenure had withdrawn for a transfer of unknown outcome. A path that ends at an act marked `TBD - BLOCKS EXECUTION` or at an escalation: the record read stands as evidence, the entry reads as step 1 read it, and the handoff to [RB-blocker](RB-blocker.md) or the escalation is recorded. |
| Escalation | `{escalation_store}` |
| Entry points | `unknown-recovery-write` (page); the blocker `RestartHeld` in `status.json`, a held restart's diagnostic entry; `entries.exit.status` `restarting-transfer-unknown` (seen through `exit-restarting`, the deploy route's row). |
| Evidence | What opened the procedure, as it was read (the alarm record, the blocker's row or the report entry that was seen); the shard record's raw item with its `ver` and its read time, for each read of it, or the reply as it came with its read time and any `ver` where it held no usable item; and the host report entry where it was read, kept in `{evidence_store}`. |

The recorded-holder exit in [step 4](#step-4-follow-the-record-to-its-host) rests on the restart's lineage arm
(`failover/restart.rs`, `Check::Lineage`). The index entry anchors `pub enum Lineage`: `check` refuses the index
when the symbol is renamed or removed, and once a rehearsal records the action digests, a change of
`failover/restart.rs` reads the entry STALE.

## What the code does

The store client adopts a value only from its own acknowledged write, and a request whose outcome is unknown may
still commit after the client issues the next request (SERIAL-ISSUE in `storage/store/client.rs`). Each sequence
acts on that rule without an operator:

- A restart whose attempt bump returns unknown holds (`Check::Bump`, `next = hold`). The driver start, the ready
  wait, the host ID set and Report #1 run before the bump; the refusal issues no later device command, so the
  attempt sends no preempt, Register or Report #2, and the reservation stays as Report #1 showed it. No later read of the shard record licenses the bump's session (NoEpochReuse in `failover/restart.rs`): the
  next incarnation's restart takes a session only from its own acknowledged bump.
- A takeover whose compare-and-swap returns unknown ends the attempt with no device command
  (CAS-BEFORE-DEVICE in `failover/takeover.rs`). `Takeover::next` returns the same-host restart, so the host
  ends the incarnation `Rerun::Takeover`. The next incarnation reads its role from the record: while the record
  names the predecessor it enters the standby wait, and while the record names this host it runs the same-host
  restart (`host/exit.rs`).
- A planned transfer write that returns unknown leaves the outgoing owner withdrawn. It reads the shard record
  from a view issued after the outcome: a record at its own tenure restarts once (`restarting-transfer-unknown`),
  a record at a later tenure ends it `Deposed` (TRANSFER-OFF-POLL in `host/duties_roll.rs`).

The owner process starts these sequences: `recover` in `host/recover.rs` runs the restart or the fresh acquisition
by the role it read, and `stand_by` runs a waiting host's takeover. On this tree only tests call the two, and no
production binary runs an owner process ([reading a host report](README.md#reading-a-host-report)): no entry
this runbook reads exists before the change that ships one ([RB-activation](RB-activation.md)).

**A restart held on an attempt bump with an unknown reply does not clear by itself.** The owner's restart refuses
with check `bump`, next `hold`, store class `unknown`, and holds. Nothing in the host or the reconciler runs the
restart again: the rerun is the supervisor's, and no supervisor ships on this tree
([RB-activation](RB-activation.md)). The host agent latches the held incarnation's final status
(HELD-RESTART-LATCH in `host/agent.rs`): each host report seals one diagnostic entry for it, with `entries.phase`
held, `entries.ended` `held` and the refused recovery part, so `unknown-recovery-write` pages on it, and while the
owner reads live the reconciler shows the blocker `RestartHeld` on the shard's row (HELD-RESTART in
`failover/zone_loop/plan.rs`). The entry's tenure is the `(g, 2E)` of the record the restart read and names no
session. Where the shard record names a standby on another host, the host-health rule reads the latched process
held, the host's health bit reads false, and that standby takes the shard over once
([RB-blocker](RB-blocker.md#a-held-owner-on-a-live-host);
`a_restart_held_after_an_unanswered_bump_is_taken_over_by_its_named_standby` in `host/agent_composed_tests.rs`).
The record then names the writer's former standby owner at a later `E` with no standby, and step 3 routes it to
step 4's branch for that successor. The agent keeps the latch in memory only, so a restarted agent reports no entry
for the held incarnation: treat the shard as unserved until an entry of the host the record names owner reads
`entries.phase` `serving`, and read the absence of this alarm as no evidence that no restart is held.

So the operator's job is to read, confirm that the record decides, and not to write.

### Step 1: Identify the write

- **Effect:** READ-ONLY
- **Precondition:** an `unknown-recovery-write` alarm, a shard row whose blocker reads `RestartHeld`, or a report
  entry whose `entries.exit.status` reads `restarting-transfer-unknown`.
- **Target proof:** the alarm's series names the writer host, the shard and the volume; for the blocker, the
  shard's row names the shard, and the host and volume are the owner and active volume its shard record names;
  for a planned transfer seen in a report entry with no alarm, the entry names the shard (`entries.shard`) and
  the volume (`entries.volume`), and its report names the writer host.
- **Action:** this step reads the record, then the report entry, then the record again. First read the record
  of the shard that the alarm's series names (for the blocker, the shard its row names; for a planned transfer
  seen in a report entry with no alarm, `entries.shard` of that entry), strongly consistent, by the command of
  [reading a store record](README.md#reading-a-store-record) with the key `shard#<shard>`. Save the item raw,
  with its `ver` and the time of the read, before any other read or act; step 2 decodes it. Then read the host
  report entry of that series ([reading a host report](README.md#reading-a-host-report)). For the blocker the
  series is the owner's host and the active volume that the decoded record names: read that entry after step
  2's decode.
  For the alarm: `entries.recovery.kind` (`restart`, `lineage`, `takeover` or `fresh`), `entries.recovery.check`,
  `entries.recovery.store` and `entries.recovery.next`. For a planned transfer: `entries.exit.status` and the
  exit's operation; a planned transfer's unknown outcome lives in the exit, and its entry sets no
  `entries.recovery.store`. Where the transfer was seen in a report entry with no alarm, keep that entry and
  its `entries.exit.operation` as they were seen: an entry read behind the record whose exit names another
  operation, or that holds no exit, is another observation. Record it apart; it is no evidence of the write
  that was seen, and the step goes on with the entry as first seen and the record. Behind the entry's read,
  read the record again, strongly consistent, and save that
  item as well, whatever time the report states: that time is its writer's best-effort wall clock and does not
  order against the time of the operator's read. The reread follows the entry read; where the opening evidence
  or the entry showed this write's unknown reply, it follows that observation. A record read issued before the unknown reply is no
  evidence. Step 2 decodes each saved item, and the item saved last decides the tenure. Where a later item's
  `ver` is below an earlier saved item's
  `ver`, or equals it over other bytes of `val`, or where step 2's decode of a later item names a lower
  generation, or a lower attempt count at the same generation, than an earlier item's decode, the table went
  back: keep every item, decide no tenure from
  them, and follow [RB-store-degraded](RB-store-degraded.md), whose restore section reads such a table. For the
  blocker, where an item read again, in this step or in a repeat of step 2, names another owner or another
  active volume than the item that chose the entry, or a tenure that the entry cannot stand at (a held
  restart's entry matches at the record's `(g, 2E)` or one attempt below it), keep what that entry read showed
  as evidence and read the entry of the owner's host and active volume that the later item names. Judge
  this step's Deviation on that entry, again where it was judged before, ahead of step 3. The former-standby
  branch requires evidence that the record names the held writer's former standby owner at a later `E`.
  Selecting the entry asks no further record read for the original attempt; the saved read is not thereby
  known to follow a different unknown reply first seen in that entry.
  Neither the record's read nor the entry's read leads to a write by hand or to a retry of the write: the
  record decides (step 3), and the operator writes nothing.
- **Expected invariant:** the record read, issued after the unknown reply, returns one item with its `ver`;
  the alarm's entry reads `entries.recovery.store` `unknown`, and its kind names the
  sequence whose write is unknown; the transfer's entry reads `restarting-transfer-unknown`.
- **Timeout:** the record read: step 2's Timeout, its one repeat after a store error included. The report
  entry's read: none.
- **Deviation:** the record read fails: step 2's Deviation applies, and this step starts again at that read.
  A record read answers with no item, or with an item that holds no `ver` or no `val`: the reply names no
  tenure. Save the reply as it came, decide nothing from it, and follow
  [RB-store-degraded](RB-store-degraded.md) as for a table that went back.
  The alarm's `entries.recovery.store` reads another class: leave this runbook for the
  [store hold](RB-blocker.md#a-restart-held-on-a-store-error). For the blocker: the owner the shard record names
  holds no held restart's entry and reads `entries.recovery.kind` `takeover` at a later `E`: the named standby
  took the held restart's shard over before this read, and the record's owner is that successor, not the writer.
  Record the row as it was read and the record's `(g, owner, E)`, and take step 3's branch for
  the former standby. The shard's row, read again, no longer reads `RestartHeld` while the record's owner reads no takeover.
  Possible causes: the agent's latch cleared (an agent restart, or a new incarnation's start),
  the record names another owner, the owner no longer reads live,
  or a blocker the plan prints first hides this one. Record the current owner from the shard record.
  Name the writer only from evidence of that held attempt: the held restart's entry or the alarm's series.
  Where that evidence names the writer, take a writer-relative branch of step 3 only if its required roles are identified;
  otherwise record the tenure without attributing a change to the write. If the writer is unidentified, record
  the writer as unknown and attribute the write to no host: steps 3 and 4 each state the branch for an
  unknown writer, which compares the record with no write and watches the host the record names owner.
- **Retry or reconcile:** the record read repeats as step 2's Retry or reconcile states. The report entry's
  read: none.
- **Rollback or roll-forward:** none; nothing changed.
- **Evidence:** the shard record's raw item with its `ver` and the time of its read, for each read of it, then,
  where the entry was read, the report entry's fields, its sequence number and the time its report states.
  Where the procedure stops before the follow-up entry is read, as at step 2's decode for the blocker, what opened the
  procedure as it was read (the alarm record, the blocker's row or the report entry that was seen) and a note
  that no follow-up entry was read. A reply with no usable item is kept as it came, with its read time and with its
  `ver` where it holds one.

### Step 2: Read the shard record

- **Effect:** READ-ONLY
- **Precondition:** step 1 named the shard and saved the item of each read of its record.
- **Target proof:** the item key is `shard#<shard>` (`storage/store/dynamo.rs`, `fn text`), the shard of
  step 1.
- **Action:** decode each item that step 1 saved, as [reading a store record](README.md#reading-a-store-record)
  states. The decode step reads `TBD - BLOCKS EXECUTION`.
  Step 1 made the first read of the record, so this step makes no first read. It decodes each saved item, not the last alone: step 1's comparison of
  generation and attempt count needs the decode of the earlier item and of the later one. The final record read behind step 1's initial entry read
  decides the tenure if it was issued after this write's unknown reply, its item is usable and decodes, and
  the comparison in step 1 does not show that the table went back. An earlier item decides none; for the blocker, the decode of the first item chooses the
  entry that step 1 reads. A read this step repeats (Retry or reconcile) is the same strongly
  consistent read. Save a usable item raw with its read time and `ver`. If the reply holds no usable item,
  save it as it came with the read time and any `ver`, and take this step's Deviation. A usable item, once
  decoded, decides in place of the previous item if the read follows step 1's initial entry read, was issued
  after this write's unknown reply, and step 1's comparison of `ver`, `val` and the decoded tenures does
  not show that the table went back. For the blocker, step 1's Action
  reads the entry again where the repeat's item names another owner, another active volume or a tenure that
  the entry cannot stand at, and step 1's Deviation is judged on that entry again.
- **Expected invariant:** the record names one `(g, owner, E)` and at most one standby.
- **Timeout:** the read's own deadline; repeat once after a store error.
- **Deviation:** the read fails: the store is unavailable; follow [RB-store-degraded](RB-store-degraded.md) and
  return here when reads succeed. A read this step repeats answers with no item, or with an item that holds no
  `ver` or no `val`: step 1's Deviation for such a reply applies. The reply replaces no saved item, and no
  earlier item decides a tenure behind it.
- **Retry or reconcile:** a later read is allowed and preferred; a read issued before the unknown reply is no
  evidence.
- **Rollback or roll-forward:** none.
- **Evidence:** the read time of each saved item or reply with no usable item, its `ver` where present and, for each item
  that was decoded, its `(g, owner, E)` and standby.

### Step 3: Decide what the write did

- **Effect:** READ-ONLY
- **Precondition:** step 2's record.
- **Target proof:** the record's shard is the shard of step 1.
- **Action:** for a coverage fence (`check` `coverage` of a restart or a takeover, `check` `fence` of a fresh
  acquisition), compare nothing with the write: the unknown request is a coverage-page write that followed the
  sequence's acknowledged ownership write. It carries the sequence's session as the page's fence and leaves the
  shard record's `(g, owner, E)` as that ownership write left it. Read whom step 2's record names owner:
  - the writer, at the attempt that ownership write acknowledged: record it and go to step 4's first branch. The
    rerun bumps from the next `E` and fences the pages again (NoEpochReuse;
    [RB-blocker](RB-blocker.md#a-coverage-fencing-refusal));
  - the writer's former standby, at a later `E`: a restart that holds on its coverage fence ends its incarnation
    and latches no entry, the host's health bit reads false once that process is silent past the restart grace
    (`host/agent.rs`), and a standby the record named on another host then takes the shard over. Go to step 4's
    branch for the former standby;
  - a third host, or a later generation: this step's deviation.

  For every other check, compare the record with the tenure the write named. The record shows which tenure
  exists now, not which request wrote it: a takeover, a planned transfer over the same read, or a rerun's bump
  can each write the same successor. Record the current `(g, owner, E)`, standby and `ver`, and go to step 4 by
  the role the record names:
  - the record still names the write's starting tenure: the write has not taken effect yet and may still commit;
  - the record names the write's target tenure, or the same owner at a later attempt: a successor exists; do not
    record which request wrote it;
  - after a restart's bump, the record names the writer's former standby owner at a later `E`, with no standby
    right after the takeover or with the standby the loop designated since: that standby took the held restart's
    shard over; go to step 4's branch for the former standby.

  Exception to the comparison above: where step 1 recorded the writer as unknown, the opening `RestartHeld` row identifies the `bump` check but not the tenure the writer read:
  compare the record with no write. Record the current `(g, owner, E)`, standby and `ver` and that the write
  stays unattributed, and go to step 4's branch for an unknown writer.

  For a fresh acquisition on a shard record of shared reach: an unknown first bump (`check` `bump`, `next` `flip`)
  keeps its refusal and parks with a retirement request that holds whether or not the bump committed; open [RB-retirement](RB-retirement.md) and do
  not wait for a same-host restart. Where the write of the local retention marker failed too (`check`
  `retention`, `next` `flip`), the request names the tenure the bump read and no later one
  (`Refused::retirement` in `failover/fresh.rs`), so the record of step 2 decides: while it still holds that `E`,
  open RB-retirement; once it names this host owner at `E + 1` the bump committed and the request is stale, so go
  to step 4's first branch, whose restart can refuse `local`
  ([RB-blocker](RB-blocker.md#a-record-read-failed-or-a-host-local-refusal)). A `retention` refusal with `next`
  `restart` is another case: the confirm or the fence that followed the acknowledged bump returned unknown, and
  the release of the retention marker failed too (`Fresh::run` in `failover/fresh.rs`). It carries no retirement
  request and ends the incarnation `Rerun::Unactivated` (`host/exit.rs`), so do not open RB-retirement on it:
  read the record's owner as for a coverage fence above, and where it names this host at the bumped `E` go to
  step 4's first branch. Its restart refuses `local` with `next` `flip` where the marker stayed
  ([RB-retirement](RB-retirement.md)) and `local` with `next` `stop` where the local record is gone or cannot be
  read ([RB-blocker](RB-blocker.md#a-record-read-failed-or-a-host-local-refusal)). An unknown enrollment write
  (`check` `enroll-write`) leaves the shard record at `E = 0`; read the volume record (`volume#<volume id>`) for
  this host's enrollment, and the host runs its fresh acquisition again. Its confirm and fence follow the bump
  and end in a same-host restart: step 4 applies.

  For a shard whose record states single reach (`Reach::Instance` or `Reach::Attached`): no sequence of such a
  shard requests a flip (`single_exit` in `host/recover.rs`), so open RB-retirement on none of its refusals. An
  unknown bump of its restart (`check` `bump`, `next` `hold`) holds as a restart's bump does: compare the record
  as above. An unknown first bump of its fresh acquisition (`check` `bump`, `next` `stop`) ends the incarnation
  `Rerun::Unactivated` (`host/exit.rs`) with no request, and the record of step 2 decides. While it holds
  `E = 0`, the next incarnation runs the fresh acquisition again, and its bump commits only at the version it
  read. Once it names this host owner at `E = 1`, a bump committed, and the read shows the tenure that exists
  now, not which request committed: the record's binding names the incarnation whose bump committed. A read of
  `E = 1` is no proof that a restart follows. Where the bump is a fresh rerun's own and that incarnation still
  runs, it goes on to its connect and its confirm and serves as the fresh acquisition: watch its entry for kind
  `fresh` and `serving`. Where the incarnation whose bump committed has ended, the next incarnation finds
  `E = 1` and runs the same-host restart, which bumps again: go to step 4's first branch. An unknown
  enrollment write (`check` `enroll-write`, `next` `stop`) leaves the shard record at `E = 0`, as above. An
  unknown confirm of the fresh acquisition (`check` `confirm`, `next` `restart`) followed its acknowledged
  bump: read the record's owner as for a coverage fence above. An unknown coverage write reaches this step as
  no entry of its own: the fencing loop reads it as an unresolved page (`check` `coverage` with no store
  class), so `unknown-recovery-write` does not fire for it. The branches above for the shared sequences name a
  coverage fence in the same form and stand as they are. A `confirm` that parks
  (`entries.ended` `refused`, `next` `stop`) is another case: the acquisition's read of the shard record behind
  that write failed, or read a record of its own tenure that breaks a successor rule, and
  [RB-blocker](RB-blocker.md#a-single-reach-sequence-that-refused) carries it.
- **Expected invariant:** whatever the record shows, no session exists from the unknown write; a session comes
  only from an acknowledged bump of the host's next restart or, for a shard record of single reach at `E = 0`,
  of its next fresh acquisition.
- **Timeout:** none.
- **Deviation:** the record names a third host or a later generation: a later tenure exists. Where the unknown
  end ended the writer's incarnation, the next one reads its role from the records (`classify` in
  `host/recover.rs`): a third host owner on the same active volume leaves the writer unnamed, in the standby wait
  (`entries.phase` `standby`), and a later generation, whose record names another active volume, parks it with
  `entries.ended` `retired`. A fresh acquisition that parked on its request rereads its role each view period:
  under a third host it leaves the park for that standby wait, and under a later generation it stays parked on
  the request. Only a sequence that was already running refuses `Deposed`, and a tenure withdrawn for a transfer
  whose write returned unknown ends `Deposed` at its first view issued after that outcome (step 4). Record it
  and stop.
- **Retry or reconcile:** do not ask the writer to repeat the write. Never write the record by hand.
- **Rollback or roll-forward:** none.
- **Evidence:** the decision and the fields that support it.

### Step 4: Follow the record to its host

- **Effect:** READ-ONLY
- **Precondition:** step 3's decision.
- **Target proof:** the roles the record of step 2 names: its owner, and the writer's place in it, or its
  owner alone where step 1 recorded the writer as unknown.
- **Action:** watch the next host reports for the shard, by what the record names; the operator issues nothing.
  - The record names the writer owner at `E > 0`: watch the writer's entry. The code runs the same-host restart
    for the host the record names owner (`Restart::run`; on a shard record of single reach the single-reach
    restart). Read `entries.recovery.kind`,
    `entries.recovery.outcome` and `entries.ended` on the following reports. Where the writer is the target of a
    planned handoff whose action the
    deploy gate still holds and the record shows that its bump committed, the rerun completes its recovery one
    `E` above the count the gate reads. Unless a tick of the gate made the reading of condition 6 before that
    bump, this leaves the gate no release of the action: after this procedure go
    to [RB-handoff](RB-handoff.md#step-4-verify-the-target-serves) step 4, condition 6.
    A warm load refused with a cause the cold fallback covers reopens cold at the next incarnation ([RB-blocker](RB-blocker.md#the-cold-fallback-behind-an-unloadable-warm-load)): the refusing tenure clears the named checkpoint and the next restart's record names none.
  - The record names the writer owner at `E = 0`, which a fresh acquisition's unknown bump or enrollment write
    leaves: no restart follows. On a shard record of single reach the next incarnation runs the single-reach
    fresh acquisition again, with no retirement request: watch the
    writer's entry for kind `fresh`, and read the shard record again on each report read, since the unknown bump
    may still commit and the record then reads `E = 1` (the branch above). On a shard record of shared reach an
    unknown first bump parked the acquisition with its retirement request
    ([RB-retirement](RB-retirement.md), step 3), and an unknown enrollment write is followed by the fresh
    acquisition the host runs again.
  - After a takeover write, the record still names the predecessor owner and the writer standby: the write did
    not commit, or has not yet. Watch the writer's entry: its next incarnation reads `Role::Standby` and enters
    the standby wait (`entries.phase` `standby`), and a repeated nomination starts the takeover again
    (`host/recover.rs`). No restart of the writer follows. The predecessor is the host the nomination declared
    failed; read its entry as the alarm that named it left it.
  - After a transfer write, the record names the target: watch the target's entry for its own restart. The
    withdrawn tenure ends `Deposed` when its first view issued after the unknown outcome shows that later tenure
    (TRANSFER-OFF-POLL, `perform` in `host/duties_roll.rs`); the withdrawn owner's next incarnation reads
    `Role::Unnamed` and waits (`entries.phase` `standby`), and a restart of it that was already running refuses
    `Deposed`. The record still names the withdrawn owner: watch its one restart (`restarting-transfer-unknown`).
  - After a restart's bump or coverage fence, the record names the writer's former standby owner: the standby's
    takeover ended the hold. Watch that host's entry for the shard until it reads `entries.phase` `serving` at the
    record's tenure. After a bump, the writer's latched entry can stand beside it until its agent's sync lists the
    moved record (HELD-RESTART-LATCH in `host/agent.rs`); a coverage hold latches none. The writer's next
    incarnation, which the record no longer names owner, takes no tenure.
  - While watching the writer's restart in the first branch, read the shard record again on each report read: once
    it names the writer's former standby owner at a later `E`, leave the first branch for the branch above.
  - Step 1 recorded the writer as unknown: watch the entry for the shard and active volume on the host the record names owner, and treat the
    shard as unserved until that entry reads `entries.phase` `serving` at the record's tenure. Read the shard
    record again on each report read, and watch the owner it names then.
- **Expected invariant:** one read is a snapshot: an unknown write may still commit after it, so read again before
  acting on a role. Only the host the record names owner starts a tenure. A host the record names standby
  enters its standby wait; a former owner the record no longer names reads `Role::Unnamed` and runs no restart,
  a restart already running refuses `Deposed`, and a tenure withdrawn for a transfer of unknown outcome ends
  `Deposed` once its view shows the later tenure. When the
  predecessor's recorded registration still holds the reservation, the record-named owner's restart takes the
  lineage arm: it bumps, registers its own pair when Report #1 did not list it, preempts the holder's key and
  confirms with Report #2, with no operator step. At a full registrant table with its own pair unlisted the arm
  refuses before its bump (`Lineage::Full`, REGISTER-ROOM in `failover/restart.rs`).
- **Timeout:** `{restart_wait}`, a parameter of the operator file: `TBD - BLOCKS EXECUTION` until the owner sets the
  supervisor's rerun period (no supervisor ships on this tree; see [RB-activation](RB-activation.md)).
- **Deviation:** the successor of the branch for the former standby, or the owner of the branch for an unknown
  writer, shows no owner entry for the shard and active volume with `entries.phase` `serving` at the record's
  tenure past the timeout: read the shard record again. If it still names that host, volume and tenure, open
  [RB-blocker](RB-blocker.md) at step 1 for the shard; otherwise follow the record as it reads now. The fresh
  acquisition of the `E = 0` branch refuses or parks: route its entry through
  [RB-blocker step 3](RB-blocker.md#step-3-open-the-section-of-the-check), whose single-reach row carries a
  record of single reach. The restart
  refuses: route its entry through [RB-blocker step 3](RB-blocker.md#step-3-open-the-section-of-the-check) by its
  check and `next`. That table sends a refusal that holds to its check's section, one with `next` `flip`
  (`exhausted` at `ATTEMPTS_MAX`, a volume-record trigger or a retained refusal), which parks with a retirement
  request, to [RB-retirement](RB-retirement.md), and `records`, `fresh` or `local` with `next` `stop` to its
  record-read section. A failed Register, preempt or Report #2 of the lineage arm, or its refusal at a full
  table, pages `hold-recorded-holder`: open [RB-hold-device](RB-hold-device.md#the-lineage-arm-refused).
- **Retry or reconcile:** the supervisor reruns the host's incarnation; the operator does not.
- **Rollback or roll-forward:** none.
- **Evidence:** the report entries that show the restart's outcome.

### A reading that looks like a volume fault

A takeover that registered its own pair and then failed can leave one registrant over `owner.registrant_max` on
the device: the takeover's Register has no room check (`failover/takeover.rs`), while the restart's lineage arm
refuses before its Register at a full table. A later Report then reads
`Excess` (`entries.registrants` `excess`), and a serving owner asks for the volume's retirement on it.
That reading comes from the failed takeover's own registration, not from a fault of the volume. Treat a
retirement request with `entries.registrants` `excess` after a failed takeover as this case in
[RB-retirement](RB-retirement.md#step-2-read-the-cause), and do not declare the volume lost on it.

The failed takeover's own restart reads that table as its own Register beside the full table and completes. A
fresh host designated over that tenure holds on `Lineage::Full` with no retirement request and pages
`hold-recorded-holder`
([RB-hold-device](RB-hold-device.md#step-f0-tell-a-table-at-the-bound-from-one-above-it)). The predecessor
designated over that tenure while its own pair still holds refuses `unobserved` with no retirement request and
pages `hold-device`.

A restart asks for retirement on `Excess` at two or more registrants over the bound. At one over the bound its
parse of Report #1 (`parse_above_bound`) refuses each of these tables, and the restart asks for retirement on
`Excess`:

- one row of its own host ID under another key, whether or not that row holds;
- more than one row of its own host ID, whether the second row carries its own key or another key;
- a Report whose rows the parse cannot read whole: a row that fails decoding, one key under two host IDs, a
  reservation type other than none and Exclusive Access, or fewer bytes than the rows the header counts.

One failed takeover's registration accounts for none of these tables: it adds one row, under that takeover's own
key, that holds nothing. A restart's entry shows the request as `entries.recovery.check` `not-holding`,
`entries.recovery.next` `flip` and `entries.ended` `retire`, with `entries.registrants` null. The label `excess`
stands on a serving owner's entry alone, so a restart's entry does not say which table its Report #1 showed.

A restart's request is a false sign of a volume fault, as the serving owner's above is, only beside a table whose
rows [RB-hold-device step F1](RB-hold-device.md#step-f1-find-the-registration-under-an-ended-key) classes as
recorded or ended, as [RB-hold-device](RB-hold-device.md#a-full-registrant-table) states. The registrations that
stopped takeovers left under recorded pairs are such rows. Beside such a table the volume shows no fault: do not
declare the volume lost on the request. The restart's parse does not make that reading: it refuses a count two or
more over the bound before it reads a row, and at one over the bound it refuses a row of its own host ID under
another key without reading the volume record, so an ended attach's key refuses there as an unknown one does.
Step F1's read of the device is `TBD - BLOCKS EXECUTION`. Until that read exists the request stands, and the
operator escalates it as [RB-retirement](RB-retirement.md#step-2-read-the-cause) step 2 states.

## Tabletop

The facilitator reports a lost acknowledgment and a reread that shows the old record. The expected decision is no
retry of the write and a same-host restart only if the record names the host. Any other decision is a finding.
Game day `GD-11` walks this runbook.
