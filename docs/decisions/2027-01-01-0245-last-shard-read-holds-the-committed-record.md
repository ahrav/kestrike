# 2027-01-01. A takeover and a restart's lineage arm complete only on a successor of the record their own write committed, and that record is kept for their host ahead of the write.

A takeover and a same-host restart write the shard record and run device
steps. The takeover, and the restart in its lineage arm alone, then read
the record once more and complete on what that read returns; a restart's
self preempt completes on the record its own bump committed.
The read compares the tenure and the active volume and judges the named
checkpoint and the page cap. It does not hold the record to the one the
sequence's own write committed. A record that stands at the sequence's own
tenure with a lower `pages`, or with another reach, and that no writer of
the product writes as a successor of the sequence's write, completes the
sequence. With fewer pages the fence is sized from the lower count, and an
invalidation acknowledged on a page above it is in no coverage the tenure
asks.

This record rules the repair. Lines are cited at `main` commit
`1883d2c77404`. A path that does not start at the repository's top is
given below `crates/kestrike/src/`; a bare file name stands under its
`failover/`, and `client.rs` is `storage/store/client.rs`.

## The decisions

1. The last shard read of the takeover and of the restart's lineage arm
   is held to `ShardRecord::succeeds` against the record the sequence's own
   write committed, with the committed standby in the place of a standby
   that the read names. The exception is naming alone: a read that names no
   standby is judged with its own, so one that names none where the
   committed record names one breaks the tenure rule.
   The judgment stands behind the tenure compare and ahead of `completable`,
   whose refusal still names a record that fails there, so each refusal
   those two give today keeps its check.
2. A break of the rule turns the sequence down as the failed read it is,
   with `StoreError::Successor` of the rule, the tenure's rule at an
   unchanged `(g, owner, E)` and active volume among them. `Superseded`
   names a record of another `(g, owner, E)` or another active volume and
   nothing else. The turn-down names the own tenure and no flip. The
   takeover's next step is the same-host restart, as for every refusal
   that names a recovery tenure, and the arm holds.
3. The record that the sequence's write would commit is kept for its host
   ahead of that write, in the store client's watermark and durably. The
   next start of the host is held by it while the store's record stands at
   the kept tenure and is no successor of it. Section 3 gives the order of
   the keep and its cost, what releases the kept record, what it holds and
   what it does not.
4. The page count is not closed here. A fence sends the requests it sends
   on `main`, and no sequence reads a key past the record's count. A start
   of a host that kept nothing completes over a lowered count, as on
   `main`. Section 4 names the cases that state it and the unit that
   cures it.
5. The fresh path's confirmation takes its comparison in a follow of its
   own.
6. The invariant is stated under LAST-READ-JUDGED in `takeover.rs` and
   `restart.rs` and under TURN-DOWN-KEPT in
   `crates/kestrike/src/storage/store/watermark.rs`.

## 1. What each sequence holds of its own write

**The takeover.** `Client::take_over` returns a `Bumped`
(`client.rs:1975`), and `Bumped::committed` is the shard record at the
version the compare-and-swap committed (`client.rs:549`).
`Takeover::run_vetted` binds it as `taken` (`takeover.rs:475`) and moves it
into `Session::activate` (`takeover.rs:481`), so the function holds it no
longer when the last read returns (`takeover.rs:537`). The cure keeps the
committed read ahead of the activation, as `Restart::run` does
(`restart.rs:787`). The last read compares `(g, owner, E)` and the active
volume (`named_tenure`, `restart.rs:1179`) and judges the LSN bound, the
named checkpoint against the layout and the cap's floor (`completable`,
`takeover.rs:695`, called at `takeover.rs:539`).

**The restart's lineage arm.** `committed` is the bump's own record
(`restart.rs:787`) and is at hand to the end of `run`: the self preempt
completes on it (`restart.rs:864`). The arm reads again
(`restart.rs:854`) and compares the same members by the same two functions
(`restart.rs:858`, `restart.rs:1233`).

**The fresh path.** `serve_from` holds the bump's read as `committed` and
hands it to `confirm` (`fresh.rs:710`, `fresh.rs:838`). Where the bumped
record names no checkpoint, the Confirm is first an exact-version write of
the bumped value at the bumped version (`fresh.rs:853`), which commits
only over the bumped record. Behind a failed condition, and at once where
the bumped record names a checkpoint, it reads the record and compares
`(g, owner, E)`, the active volume and whether a checkpoint is named
(`fresh.rs:862`, `fresh.rs:868`), writes the read record back
(`fresh.rs:871`), and the path fences from it (`fresh.rs:714`).

## 2. Who may rightly replace the record between the write and the last read

Each writer below was read in the tree. "Passes" and "breaks" are
`succeeds` of the replaced record against the committed one
(`records.rs:1626`).

- **The reconciler's designation of a standby.**
  `Reconciler::designate_over` (`reconcile.rs:3057`) writes through
  `Client::designate` (`client.rs:2035`) the record `flip::designated`
  computes (`flip.rs:272`): the standby named, every other field kept. It
  conditions on the record's `(g, owner, E)` (`reconcile.rs:3070`), so it
  commits at the sequence's own tenure once the zone loop has read that
  tenure. It breaks the tenure rule by the standby (`records.rs:1631`). The
  break is not right: the designation is a tenure writer that the client
  passes by the rule on purpose (`Client::shard_write`, `client.rs:2122`).
  This is the one rightful successor that a bare `succeeds` turns down. The
  cure lets it through: where the read names a standby, it is held to the
  rule with the committed standby in the place of its own, so a named
  standby is the one member the comparison leaves to its writer. The
  exception is naming alone. `flip::designated` writes `Some` of a host and
  nothing else, so no writer of the product clears a standby at an
  unchanged `(g, owner, E)`: a read that names none where the committed
  record names one is judged with its own standby and breaks the tenure
  rule. The takeover's own committed record names no standby
  (`flip::taken_over`), so the takeover cannot meet the clear; the lineage
  arm, whose bump keeps the standby, can.
- **The reconciler's spare.** `Reconciler::add_spare`
  (`reconcile.rs:3896`) names a spare through `Client::replace`, and
  `Client::retire` drops one (`client.rs:1896`). `succeeds` reads no spare.
  Passes.
- **A write of the value a read returned.** The reconciler's steps write
  the tenure's record back at its own value (`reconcile.rs:1130`, `1794`,
  `2118`, `3466`, `4179`, `4596`), and a waiting host owes the same write
  for its enrolled pair (`write_back`,
  `crates/kestrike/src/host/recover.rs:1507`). The version moves and the
  value stands. Passes, because the comparison is of values and never of
  versions. One sequence still ends on such a write, as it did before: a
  lineage restart whose step-1 record names no checkpoint closes by a
  write conditioned on the version of its own bump (`restart.rs:873`),
  which any replacement in the window refuses, a rightful one among them,
  and the restart refuses `Confirm`. The comparison changes nothing there.
- **A flip, a replacement, a later takeover, a bump of the same host, a
  planned transfer.** Each moves `(g, owner, E)` or the active volume
  (`flip.rs:96`, `122`, `198`, `223`, `245`). `named_tenure` returns none
  ahead of the rule, and the sequence ends `Superseded` as it does today.
- **The owner's own writes.** A checkpoint's naming, a certify and a
  confirm hold the record to the tenure's own target
  (`crates/kestrike/src/storage/checkpoint.rs:1706`), and the drop of a
  refused checkpoint and the label writes take the tenure's session
  (`crates/kestrike/src/host/fallback.rs:338`,
  `crates/kestrike/src/host/renewal.rs:48`). That session comes from the
  sequence's own write alone and leaves the sequence only with its
  capability, so no such write stands in the window. A write of an earlier
  tenure conditions on a version below the sequence's write and fails its
  condition. Where a record at the own tenure names a later checkpoint, the
  rule judges it as it judges any successor, and `completable` has judged
  it against the layout.

**The mapping.** The single-reach reread judges the read against its own
bumped record and maps the break (`single_reach.rs:776`): the tenure rule
to `Superseded`, ancestry over a named suffix to `SuffixOnly`, every other
rule to its failed reread, `Reread(StoreError::Successor(rule))`, with
`Named` ahead of the rule. The takeover and the arm take the last of
these for every rule: `Check::Records` in the takeover and
`Lineage::Reread` in the arm, each of `StoreError::Successor(rule)`. The
read returned a record, and the record is none the sequence can stand on.
The tenure rule reads so as well. The generation, the volume, the
owner and `E` were compared ahead of it, and a standby that the read names
is set aside, so what
the rule still holds is the reach, the label, the binding and a standby
that the read clears, none of which a
writer changes on a shared-reach record at an unchanged `(g, owner, E)`.
A record that differs there stands at the sequence's own tenure and is a
write from outside the product, as every other break is, so it is turned
down with them; `Superseded` is left to a record whose
`(g, owner, E)` or active volume moved, which `named_tenure` returns none
for. The breaks do not take `Named` and `SuffixOnly`: a shared-reach
sequence
completes on a named checkpoint and on its suffixes, and `completable`
judges them. A record with two defects refuses by `completable`
where it fails there, so a cap below the empty page still reads `Coverage`
and parks as it does today (`crates/kestrike/src/host/recover.rs:1839`).
The comparison itself stands ahead of `completable`, and the record it
compares with stays kept whichever check names the refusal.

## 3. What a turn-down is

**In the takeover.** The check is `Check::Records` of
`StoreError::Successor(rule)`, for the tenure's rule as for every other.
The recovery hint is the own tenure, as for every refusal behind the
compare-and-swap (`takeover.rs:483`). A takeover requests no flip
(`takeover.rs:249`). No device command stands behind the refusal, no page
is fenced and no warm source is built; the reservation stays with the own
pair, as Report #2 showed it.

Behind a turn-down by any rule that reaches the comparison the restart of
the next incarnation holds, which is the third column.
The second column turns on a restart that holds no earlier record, which
is one whose host holds no kept record: a restart that does is judged
against that record ahead of its first device command (`turned_down` in
`restart.rs`), as the text behind the table states. The first read of a
restart that holds none is
`Restart::records`, `Restart::judge` and `completable` in `restart.rs`
and `takeover.rs`, and the client's read under them. The sequence's own
checks judge a record by itself and never against another. The client's
read holds it to the marks that this host's watermark log kept of the
shard, which are its version, its generation, `E` and its checkpoint
(`client.rs`, `storage/store/watermark.rs`), and to nothing else of an
earlier record. The rules of `SuccessorRule`, each by that code, with the
function that is its place and with what a first read cannot tell:

| Rule | A restart's first read judges it | The restart behind the takeover's turn-down |
| --- | --- | --- |
| `Ancestry` | No. `Restart::judge` refuses a suffix beside no checkpoint (`Check::SuffixOnly`) and compares no suffix with an earlier record. | holds |
| `Checkpoint` | In part. `completable` judges the named checkpoint against the layout and the writer's bound, ahead of the rule in the takeover as well. The client's read holds the checkpoint to the one that this host's log kept: it refuses as a regression a record at that generation that names an earlier checkpoint, or the same one with another slot or unit count (`Watermark::check_checkpoint` in `storage/store/watermark.rs`, beside `check_presence`, which holds the record to the checkpoint that the last read named), for the takeover's own last read as well. What a first read cannot tell: a lowered cut, which no mark keeps, and a checkpoint that differs from one this host's log never held. | holds |
| `Pages` | No. No first read reads a count, and no mark keeps one. No step refuses a lowered count: the fence behind the restart's bump fences the pages that the count names, and the restart completes over it (section 4). No step refuses a raised count as a count: where a key below it holds no page, the fence withdraws at that page's read, as it does for a page that is absent or misplaced under a rightful count, and where blank pages stand at every key below it, the raise passes. | holds |
| `PageCap` | No. `completable` refuses a cap below the empty page, ahead of the rule in the takeover as well; another cap is compared with nothing. | holds |
| `Namespace` | Yes. The client's read refuses a record of another store instance and withdraws (`Client::namespaced` in `client.rs`), for the takeover's own last read as well. | holds; not reachable at the rule |
| `Identity` | Yes. The client's read decodes the bytes as the record of its key (`Client::read` in `client.rs`). | holds; not reachable at the rule |
| `Tenure` | In part. Behind the tenure compare it holds the reach, the label, the binding and a standby that the read clears. `Restart::records` judges the reach (`Check::Reach`). A label and a binding stand in a record of single reach alone (`ShardRecord::decode` in `records.rs` reads neither from a record of shared reach), so a record that changed either is of another reach and refuses there. What a first read cannot tell is a standby that the read clears. | holds |
| `Shard`, `Source`, `Lineage`, `Layout`, `Events`, `State`, `Modification`, `Pairs` | A volume record's rules: the last read judges a shard record. | none |
| `Fence`, `Saturation`, `Blocked` | A coverage page's rules. | none |

`Takeover::next` gives the same-host restart for each `Records` of
`StoreError::Successor` behind the compare-and-swap, as over every other
refusal with a recovery hint (`Next::Restart`). The takeover sends no
further store request and no device command, and its incarnation ends as
a rerun. The restart of the next incarnation is held by the kept record
ahead of its device and its bump, and the host ends that incarnation
`Exit::Held` at the tenure it read. The second column says what a start
judges where its host holds no kept record.

**The keep stands ahead of the write.** The takeover keeps the record
that its compare-and-swap would commit (`flip::taken_over` of its first
read) before it sends the compare-and-swap, and the lineage arm keeps the
record that its bump would commit (`flip::bumped` of its first read)
before it sends the bump. The store client's watermark holds the record
by shard, and the watermark's file log writes it into a second file
beside the log, the log's name with `.turned`, durably and ahead of the
call's return: the record in the stored form of a shard record under a
seal, behind a head that states the file's own version (TURN-DOWN-KEPT in
`crates/kestrike/src/storage/store/watermark.rs`; `Client::turn_down` in
`storage/store/client.rs`, tried at most `FENCE_ROUNDS` times). The order
in each of the two sequences is: the first read and its checks, the
judgment of that read against a record kept earlier, the keep, the write.
No write of these sequences therefore stands in the store without its
kept record, whatever becomes of the reply, of the process or of a later
step. The restart that preempts its own pair judges no last read against
its bump and keeps nothing, and the fresh first acquisition keeps nothing.

What the order costs: every takeover and every run of the lineage arm
writes its host's log one whole record, and the turn-down file with it,
ahead of its write of the shard record. A keep made behind a failed last
read would write on a turn-down alone, and would leave a landed write
with no kept record wherever the process ended ahead of that read. The
write is local to the host, and a case counts it: a takeover that
completes writes its log the keep's one whole record and no other, and
the release behind its last read writes nothing. A keep that no try made
durable sends no write of the shard record. The client is withdrawn with
the watermark alarm `log`, the takeover refuses `Check::TakeOver` of
`StoreError::Withdrawn` with no recovery tenure, so its next step is the
stop, and the arm's bump refuses `Withdrawn` the same way.

**What takes the kept record away.** Three things do, and nothing else:

- The sequence's last read passes the comparison. The sequence releases
  the record in its client, with no write, and the log drops it at its
  next write.
- The store answers the write with a definite no, which means that no
  attempt of this write can have landed. `Client::take_over` is one
  attempt, outside `Client::again` and `Client::asking` (step 3 of
  `Takeover::run_vetted`), so its `StoreError::Refused` is such a no. The
  arm's bump runs under `Client::again` with `THROTTLE_HOLDS`, which asks
  a throttled write again, and the client returns `Refused` for a single
  ask alone: a refusal of a later ask returns `Unknown`, since the
  earlier ask may have landed (`judge_asked` in `client.rs`). On
  `Refused` the sequence drops the kept record and makes the drop durable
  ahead of its return, with one whole record more
  (`Client::release_durably`). The drop names the record it drops: no
  mark falls, a record kept for another shard stays, and so does a record
  kept for the shard that is not the named one.
- A later start reads the repair or a later tenure, as the starts' rule
  below has it.

Every other end leaves the record kept: an outcome that is unknown, a
failed step behind the write, and a last read that fails the comparison,
whichever check names the refusal. The comparison stands ahead of
`completable`, so a turn-down that the named checkpoint's or the page
cap's check names leaves the same kept record. A read that holds a suffix
and names no checkpoint always fails the comparison, since step 1 refuses
such a record and the committed record is therefore none, so a turn-down
named for it leaves the record kept as well.

Two refusals leave the record kept where the write did not land. Both
stand NOT KEPT, each with its case in `takeover::starts_tests`:

- **A drop that was not recorded.** Where no try records the drop, or
  the process ends ahead of it, the log still holds the record of a write
  that never landed, and the client is withdrawn with the watermark alarm
  `log`. While another owner stands at that `(g, E)`, a takeover of this
  host refuses `records` with the store class `successor` and the next
  step `stop`, which no alarm row reads. What is lost: a healthy standby
  stays out until the tenure moves. No state of the host tells this
  history from a write of its own that landed unanswered and was then
  replaced, which the same refusal is for, so nothing narrower is built.
- **A refusal behind an earlier kept attempt.** Inside one call a refusal
  behind an earlier ask reads `Unknown`. Across two processes a lost
  condition can be the first attempt's own doing: where a record stood
  kept for the shard ahead of the sequence's own keep, an earlier process
  of this host sent the same write and ended with its fate unknown, and
  that attempt may still land. So the sequence drops nothing on `Refused`
  there, and the next start's first read decides, by the starts' rule.
  Where the earlier write landed ahead of the second, the next start
  reads the kept record at its tenure and goes on. Where a rightful
  writer took the tenure, the earlier write never landed and the same
  standby is lost: its takeover is turned down ahead of its
  compare-and-swap, and the host serves nothing.

In both, the host prints `records` with the store class `successor` and
the next step `stop` in its standby's status at each attempt, and its
standby stays out until the tenure moves. The owner's next bump, a flip
and another host's takeover move it. No text of today names an act whose
purpose is to move it, and nobody removes the kept record by hand.

**The starts behind a kept record.** The child that the supervisor starts
behind the turn-down reads the restart role, and its client opens over
the same log and holds the kept record ahead of its first request. The
restart judges its first shard read against it behind its own record
checks and its local record, ahead of its first device command and its
bump (`turned_down` in `restart.rs`, called once in `Restart::run`). The
kept record is the record of an intended write, so it binds a read at its
own tenure and no other:

- **At the kept `(g, E)`, no successor of the kept record.** The restart
  refuses `Check::Records` of `StoreError::Successor(rule)` and holds at
  the tenure it read: no bump, no fence, no read of a warm source. The
  host ends that incarnation `Exit::Held`, and each later child holds the
  same way at the supervisor's backoff. Another owner or another active
  volume at that `(g, E)` holds so, by the tenure's rule.
- **At the kept `(g, E)`, the kept record or a successor of it.** The
  write landed and the store holds it, or the record was repaired. The
  start releases the kept record and goes on.
- **A tenure above the kept one's**, a higher generation or the same
  generation with a higher `E`. Each writer of the product that changes
  the owner or the active volume writes such a tenure, a flip a new
  generation and a takeover a higher `E`, so another sequence completed
  over the shard, which is the first limit below. The start releases the
  kept record and goes on.
- **A tenure below the kept one's.** The kept write never landed. The
  start goes on over the read and leaves the kept record in place, and
  the keep of a takeover or of the arm then takes that place.

A released record leaves the log at its next write. A new process, a
later version of the stored item and the passing of time release nothing:
the judgment reads the kept record and the first read alone. A turn-down
file that stands and cannot be read, whose seal fails or whose version
the build does not know turns the start down as a damaged log does:
`Client::open` returns the log's `InvalidData`, and no sequence runs.

A read below the kept tenure is no sign of a write that never landed
where the write did land and the store then went back. Where this host
saw the write's reply, or read the record at the kept tenure, its log
holds a mark of the shard record at that tenure, and the client refuses a
read below it ahead of the judgment, as a regression (`Watermark::check`
in `watermark.rs`; the row `store-regression`). Where the write landed
with no reply and the host ended ahead of its next read, the log holds no
such mark, and a store that then went back below the write is taken for a
write that never landed: the start goes on over it. That stands NOT KEPT,
beside every other store that goes back below what no log of the host
marked, and it is open. Nothing that a build before this one held is lost
by passing a read below a kept tenure: a write that the store
acknowledged left its mark, and the mark turns such a read down first;
where the mark's own write failed, no build before this one kept a record
either. The case of a write that lands while its mark does not, a process
that starts anew and a store that reads below shows the second half, and
it is named `not_kept`.

The sequences of the kept record's host, each judged at its first shard
read by the one function `turned_down`:

| Sequence | Against a kept record |
| --- | --- |
| Restart by its own preempt | compared, in `Restart::run` ahead of its first device call and its bump; holds at the tenure it read |
| Restart's lineage arm | compared at the same place; the two roads part at Report #1 |
| Takeover by the same host | compared, in `Takeover::run_vetted` ahead of its keep and its compare-and-swap, over a record that names the host its standby again; refuses `Records` of the rule with no recovery tenure, so the standby's wait goes on (`Next::Stop`). A record that names the host owner is the restart's (`takeover::Check::Restart`) |
| Fresh first acquisition | compared, in `Fresh::attempt` ahead of its host-local write, its enrollment and its bump; refuses `Records` of the rule, which the host reruns (`fresh_exit` in `host/recover.rs`) |
| Resumed first acquisition | cannot meet it: it starts behind the restart's `Unheld`, which stands behind the comparison |
| Single-reach restart and first acquisition | cannot meet it: a kept record is of shared reach, and a record of another reach than the host serves is refused ahead of every sequence (`begin` in `crates/kestrike/src/host/incarnation.rs`) |

What is left is not kept. The product's promise reads "an acknowledged
invalidation holds across restarts, ownership changes, device replacement
and the return of an old device", and the kept record is state of one
host. Each line names what a start meets there and what an operator does:

- **Another host's takeover.** A standby on another host reads the
  shortened record as its first read, commits over it and completes, with
  no kept record of its own (`Takeover::records` in `takeover.rs` reads
  the store alone). The product moves the shard there by itself: while
  the owner's host reports the hold the loop still plans a standby for a
  record that names none (`assess` in `failover/zone_loop/plan.rs`, whose
  device guard reads another host's device hold and not the owner's own),
  and the held status turns the host's health bit, on which the standby's
  detector nominates (`Agent::healthy` in `host/agent.rs`). The operator
  paged by `hold-store` compares the stored record with the kept one and
  has the record repaired before a standby is named, or escalates.
- **A replaced state directory.** The kept record is gone with the log.
  A directory that holds no log opens no client (`Client::open` returns
  the reload's `NotFound`), and a log recorded anew holds no kept record,
  so a restart that passes its local record's step (`bound` in
  `restart.rs`) is judged by its first read alone. The operator carries
  the turn-down file with the log where he moves a host's state.
- **A replaced device.** A flip names another active volume in a later
  generation, which releases the kept record (`turned_down`, the tenure
  above), and the new volume
  starts cold from a first acquisition. The operator reads the record's
  page count before he authorizes the flip, since a flip keeps it.
- **A build that does not read the file.** Behind a rollback to a build
  from before this record, the log loads without the file and the restart
  completes as it did. No family of the deploy gate's format table names
  the file, so the gate does not refuse that build. What closes this is
  a family of its own for the file in that table
  (`crates/kestrike/src/failover/rollout/formats.rs`), under which the
  gate refuses a build that does not read the file; that family is not
  built here. The operator rolls no
  host back while its `hold-store` entry of this hold stands.
- **A file that was removed while the log stands.** An absent file is no
  turn-down (`FileLog::turned`), and the code cannot tell it from a host
  that kept nothing. The operator removes, renames and edits
  nothing in the log's directory.
- **A takeover that the kept record turns down.** A takeover of the kept
  record's host that `turned_down` refuses ahead of its compare-and-swap
  reports `records` with the store class `successor` and the next step
  `stop` in its standby's status, and no row of
  `crates/kestrike/src/failover/report/alarms.json` reads that entry:
  `hold-store`, the one row that lists `successor`, reads the next step
  `hold` alone, `fresh-refused` reads the kind `fresh`, and no other row
  on an entry's recovery lists the check `records`. Nothing pages for
  that refusal. Behind a turned-down last read, the hold was told by
  `hold-store` on the held entry of the restart that followed, and the
  operator acts on that page. Behind a drop that was not recorded no
  hold was told: the watermark alarm `log` of that host fired when the
  drop failed, and the operator who reads it beside a standby that stays
  out at `stop` compares the stored record with the turn-down file.

A start that holds no kept record judges the record by its own first
read. What it meets there:

- for a lowered page count, a record it has no earlier count for. It passes
  its record steps, finds its own pair holding, bumps, preempts itself,
  fences the pages that the lowered count names and completes over it, as
  on `main` (section 4).
- for another reach, `Check::Reach` at its first step, with no bump, no
  flip and no device command (`restart.rs:941`). That result is the
  sequence's, as the cases that call the sequence show it. A host's next
  incarnation turns such a record down ahead of the sequence: it compares
  the record's reach with the reach the host serves and ends refused as
  `SingleReachCheck::Reach` (`begin` in
  `crates/kestrike/src/host/incarnation.rs`, where it compares the
  record's reach with the served one).
- for a suffix beside no checkpoint, `Check::SuffixOnly` at its first step.
- for a checkpoint, the marks of its own log: the client's read holds the
  record's checkpoint to the checkpoint it adopted and to the presence it
  last observed (`Watermark::check_checkpoint` and
  `Watermark::check_presence`), and withdraws on a regression.

A break of the tenure rule at an unchanged `(g, owner, E)` and active
volume, by a reach, a label, a binding or a cleared standby, reads as
every other break and leaves the record kept with them.

**In the lineage arm.** The check is `Check::Lineage` of
`Lineage::Reread(StoreError::Successor(rule))` for every rule, the
tenure's among them; `Lineage::Superseded` is left to a record of another
tenure or another active volume. It holds: no flip, the bumped
tenure as the hint (`restart.rs:1381`, `restart.rs:1407`). The arm keeps
the record of its bump ahead of the bump as the takeover keeps its own,
and the rerun, which finds its own pair holding at Report #1, is held by
it ahead of its device as above.

This is what LAST-READ-JUDGED and DEVICE-FAILURE-HOLD rule already for a
refusal behind the write: the own tenure as the hint, no flip, no further
device command, and a failed reread of the arm held as every refusal
behind the arm's bump but a deposition.

**Labels.** No label is new, and the report contract and the alarm
catalog stand as on `main`. The takeover's turn-down reads `records` with
the store class `successor` and next `restart` for every rule; for the
tenure's rule it read `superseded` with the same next step
(`failover/report/recovery.rs`, `From<&takeover::Refused>`). The arm's
reads `recorded-holder` with next `hold` and the store class `successor`
for every rule. The start that a kept record holds reads kind `restart`,
`records`, `successor` and next `hold`, a combination no restart gave
before. A takeover that the kept record refuses ahead of its
compare-and-swap reads `records`, `successor` and next `stop` in its
standby's status, which `hold-store` does not read, and a fresh first
acquisition that it refuses reads the same three under kind `fresh`,
the shape that the row `fresh-refused` names. A takeover whose keep
failed reads `take_over` with the store class `withdrawn` and next
`stop`, beside the watermark alarm `log` of its host. The held restart
and the arm's turn-down each page `hold-store`, whose row reads next
`hold` and lists `successor` (`failover/report/alarms.json`, row
`hold-store`), as a failed reread of the arm does;
`hold-recorded-holder` stays silent for the arm's
(`failover/report/recovery.rs`, `lineage_device`). The takeover's own
turn-down pages nothing by itself: its incarnation ends as a rerun, and
the page comes with the held restart behind it. The runbook is
`docs/runbooks/failover/RB-blocker.md`, which the index gives for
`RB-hold-store`. Its section on a store hold says what the hold names, a
record that broke a successor rule against what the sequence's own write
committed, that the host's next starts are held by the kept record until
a repair or a later tenure, and what the kept record does not reach.

## 4. The page count is not closed

No step of a sequence refuses a page count as a count. The shard record
holds the count and no other stored item names the count that a shard's
pages were written under, so a first read has nothing to hold a lowered
count to.

What this change holds: a host that kept the record of its own write is
turned down at its last read over a count lowered at its tenure, by the
rule `Pages`, and its next starts are held by the kept record, ahead of
any fence. The cases of the takeover and of the arm over a lowered count
show the turn-down, and the cases of the start behind each show the hold.

What it does not hold, NOT KEPT: a start of a host that kept nothing, a
restart behind a replaced state directory and another host's takeover
among them, passes its record steps over the lowered count, fences the
pages that the count names and completes, as on `main`. A page above the
lowered count then stands in no coverage the tenure asks, and an
invalidation acknowledged on it is lost to that tenure. Two cases state
it, named `not_kept` in `takeover::tests` and in `restart::lineage_tests`:
each asserts the completion over one page on a host that kept nothing and
says in its text what is lost and which assertion turns when the count is
cured.

A read of the key one past the record's count is not built. With it,
`Fencing::fenced` would ask that key behind its last page write and refuse
a count whose next key holds a page that a tenure wrote. The
cases of `main` count and list the requests of a fence and of a whole
start, and the fleet's histories are judged by a table of the requests
that an incarnation intends. A read more in the fence changes what each
of them counts, and the rule of this change is that a landed case loses
no assertion and that a count is not raised to fit. So the fence sends
the requests it sends on `main`, and `Fencing::fenced` keeps its
interface.

The cure belongs to a unit of its own, in which a stored item names the
count that the pages were written under. The places the tree has for that
each move a format: the volume record, which every sequence's first step
reads and whose successor rule keeps the layout; a coverage page's own
bytes; the host-local record; and the store client's watermark. The last
two hold one host's first reading and no more.

## 5. The fresh path's confirmation

It stands in a follow of its own. Reason, from the code: the fresh
Confirm is no reread of the kind the other two make. Over a bumped record
that names no checkpoint it is an exact-version write that proves the
bumped record by committing (`fresh.rs:853`), and it reads only behind a
failed condition; over one that names a checkpoint it reads at once. Its
refusals also split otherwise: a store error of the class `successor`
requests the flip of the fresh volume (`confirm_flips`, `fresh.rs:923`),
while a record defect that a replacement volume would read unchanged
requests none (`fresh.rs:711`). A turn-down there needs its own ruling on
that split, on the resumed first acquisition (`fresh_resume.rs`), and its
own cases. What this change gives the fresh path: the judgment of its
first read against a record its host keeps (section 3). What it leaves:
the lowered page count, and a record of another reach, which the fresh
Confirm writes back as it read it.

## 6. The invariant

A takeover and a restart's lineage arm fence the pages and read the warm
source only of a shard record that `ShardRecord::succeeds` admits, with
a standby that the read names set aside, as a successor of the record
their own acknowledged write committed.

A second part holds the first across the starts of a host. The takeover
and the arm keep the record that their write would commit ahead of the
write. A restart starts its device and takes its bump, a takeover sends
its compare-and-swap and a fresh first acquisition writes its host-local
record only over a shard record that, where it stands at the tenure of a
record their host's store client keeps, passes the same comparison
against that kept record.

The first part is stated under LAST-READ-JUDGED in the module texts of
`takeover.rs` and `restart.rs`, which name what the last read holds
today, and the second there and under TURN-DOWN-KEPT in
`storage/store/watermark.rs`. The obligation catalog takes a record of
its own for each part. The record of the sequences that refuse a record
they cannot complete on said that the later read's page count and reach
are not held to the committed record; it now says that they are. The
records of the restart's and of the takeover's store faults stand as on
`main`.

## Left for a follow

- **The fresh path's comparison**, for the reason section 5 gives.
- **The page count**, for the reason section 4 gives: a start of a host
  that kept nothing completes over a lowered count, and the cure is a
  stored item that names the count the pages were written under.
- **The kept record beyond its host.** Section 3 names what the kept
  record does not reach: another host's takeover, a replaced state
  directory, a build that does not read the file behind a rollback, and a
  file that was removed beside a log that stands. Two homes
  would reach further and are no part of this change. A mark in the
  store, a member of the shard record or a key of its own, is read by
  every host; it is a stored format with its rows, one more read at each
  start of each sequence and one write ahead of each write of the two
  sequences, which can fail.
  The watermark's own file is the cleaner host-local home; a slot holds
  no record, so it is a format of the log with its landed table. Neither
  is promised here.
- **A store that went back below a write that landed unanswered**, on a
  host that ended ahead of its next read. Section 3 names it: the next
  start takes the read for a write that never landed. What closes it is a
  mark of the intended write that a read below refuses, which would turn
  down every start behind a write that did not land; it is open.
- **A standby that a kept record of no write holds out.** Section 3 names
  the two ways: a drop that was not recorded, and a refusal behind an
  earlier kept attempt. What closes the second is one read of the record
  behind such a refusal, which drops the kept record where another record
  stands in its place and goes on as for a landed write where the kept
  one does; it is a read and a changed refusal in the refusal's path and
  is not built.
- **A page count raised from outside.** Over empty pages that a cut
  creation left, a raised count finds a page at each index below it, so
  the fence's standing guard of an absent page does not see it, and the
  keys then fall on other pages than the ones that hold their
  invalidations. This change does not cure it.

Declined: a comparison of versions, which turns down each write-back of an
equal value; a comparison against the first read in the place of the
committed record, which differs from every completed sequence's record by
the tenure the sequence's own write made; a bare `succeeds`, which turns
the designation down; a repair of the record by the sequence, which is
a write no successor rule admits; a keep behind the last read, which
leaves a landed write with no kept record where its process ends ahead of
that read; a kept record that every refusal of the store drops, which
drops the record of a write that landed behind an unknown outcome; and a
kept record that holds against no other owner, which is no hold.
