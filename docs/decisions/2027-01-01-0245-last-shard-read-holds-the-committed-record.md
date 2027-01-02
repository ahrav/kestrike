# 2027-01-01. A takeover and a restart's lineage arm complete only on a successor of the record their own write committed, and a fence refuses a page count whose next key holds a page that a tenure wrote.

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
   nothing else. The turn-down holds with the own tenure and no flip and
   names no restart: it ends the incarnation held. The sequence keeps the
   record its own write committed, and the next start of its host is held
   by that record until the store's record is a successor of it again or
   stands at a tenure above it. Section 3 gives what a turn-down is, what the hold
   holds and what it does not.
3. The page count stands, outside the shard record, in the shard's own page
   keys: behind its last page write `Fencing::fenced` reads the key one
   past the record's count and withdraws where the store holds a record
   there that is not the empty page at its first version. No record's
   format moves. One fence asks that key ahead of a write as well: the
   one that would store in format 2 a page of format 1 that holds an entry
   or is saturated, so that a count turned down there leaves that page in
   the format it was stored in.
4. The fresh path's confirmation takes its comparison in a follow of its
   own. The page count is closed for it here, by decision 3.
5. `Fencing::fenced` keeps its interface.
6. The invariant is stated under LAST-READ-JUDGED in `takeover.rs` and
   `restart.rs` and under a new name, PAGE-COUNT, in
   `crates/kestrike/src/storage/cache/coverage.rs`.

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
down and held with them; `Superseded` is left to a record whose
`(g, owner, E)` or active volume moved, which `named_tenure` returns none
for. The breaks do not take `Named` and `SuffixOnly`: a shared-reach
sequence
completes on a named checkpoint and on its suffixes, and `completable`
judges them. A record with two defects refuses by `completable`
where it fails there, so a cap below the empty page still reads `Coverage`
and parks as it does today (`crates/kestrike/src/host/recover.rs:1839`).
The comparison itself stands ahead of `completable`, and the record is
kept by the comparison, whichever check names the refusal.

## 3. What a turn-down is

**In the takeover.** The check is `Check::Records` of
`StoreError::Successor(rule)`, for the tenure's rule as for every other.
The recovery hint is the own tenure, as for every refusal behind the
compare-and-swap (`takeover.rs:483`). A takeover requests no flip
(`takeover.rs:249`). No device command stands behind the refusal, no page
is fenced and no warm source is built; the reservation stays with the own
pair, as Report #2 showed it.

Every rule that reaches the comparison holds, which is the third column.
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

| Rule | A restart's first read judges it | The takeover's turn-down |
| --- | --- | --- |
| `Ancestry` | No. `Restart::judge` refuses a suffix beside no checkpoint (`Check::SuffixOnly`) and compares no suffix with an earlier record. | holds |
| `Checkpoint` | In part. `completable` judges the named checkpoint against the layout and the writer's bound, ahead of the rule in the takeover as well. The client's read holds the checkpoint to the one that this host's log kept: it refuses as a regression a record at that generation that names an earlier checkpoint, or the same one with another slot or unit count (`Watermark::check_checkpoint` in `storage/store/watermark.rs`, beside `check_presence`, which holds the record to the checkpoint that the last read named), for the takeover's own last read as well. What a first read cannot tell: a lowered cut, which no mark keeps, and a checkpoint that differs from one this host's log never held. | holds |
| `Pages` | No. No first read reads a count, and no mark keeps one. The fence behind the restart's bump, with one `E` taken, refuses a lowered count at the key one past it where that key holds a page that is not the empty page at its first version. No step refuses a raised count as a count: where a key below it holds no page, the fence withdraws at that page's read, as it does for a page that is absent or misplaced under a rightful count, and where blank pages stand at every key below it, the raise passes. | holds |
| `PageCap` | No. `completable` refuses a cap below the empty page, ahead of the rule in the takeover as well; another cap is compared with nothing. | holds |
| `Namespace` | Yes. The client's read refuses a record of another store instance and withdraws (`Client::namespaced` in `client.rs`), for the takeover's own last read as well. | holds; not reachable at the rule |
| `Identity` | Yes. The client's read decodes the bytes as the record of its key (`Client::read` in `client.rs`). | holds; not reachable at the rule |
| `Tenure` | In part. Behind the tenure compare it holds the reach, the label, the binding and a standby that the read clears. `Restart::records` judges the reach (`Check::Reach`). A label and a binding stand in a record of single reach alone (`ShardRecord::decode` in `records.rs` reads neither from a record of shared reach), so a record that changed either is of another reach and refuses there. What a first read cannot tell is a standby that the read clears. | holds |
| `Shard`, `Source`, `Lineage`, `Layout`, `Events`, `State`, `Modification`, `Pairs` | A volume record's rules: the last read judges a shard record. | none |
| `Fence`, `Saturation`, `Blocked` | A coverage page's rules. | none |

`Takeover::next` gives
`Next::Hold` at the own tenure and no
restart for each `Records` of `StoreError::Successor`
(`Refused::held` in `takeover.rs`), the host ends the incarnation
`Exit::Held` at that tenure, and no store request and no device command
stand behind the turn-down. The second column says what a start judges
where its host holds no kept record. Over every other refusal with a
recovery hint `Takeover::next` gives the same-host restart, as before.

**What the hold does not hold.** First what it holds now. Where the last
shard read of a takeover or of a lineage arm is no successor of the record
the sequence's own write committed, the sequence keeps that record. The
store client's watermark holds it by shard, and the watermark's file log
writes it into a second file beside the log, the log's name with
`.turned`, durably and ahead of the sequence's return: the record in the
stored form of a shard record under a seal, behind a head that states the
file's own version (TURN-DOWN-KEPT in
`crates/kestrike/src/storage/store/watermark.rs`; `Client::turn_down` in
`storage/store/client.rs`, one call that takes the committed record and
is tried at most `FENCE_ROUNDS` times). The file is written at a
turn-down and at no other time. The keep is by the comparison and not by
the refusal's name: the comparison stands ahead of `completable`, so a
turn-down that the named checkpoint's or the page cap's check names leaves
the same kept record. A read that holds a suffix and names no checkpoint
always fails the comparison, since step 1 refuses such a record and the
committed record is therefore none, so a turn-down named for it keeps the
record as well.

The child that the supervisor starts behind the turn-down reads the
restart role, and its client opens over the same log and holds the kept
record ahead of its first request. The restart judges its first shard
read against it behind its own record checks and its local record, ahead
of its first device command and its bump (`turned_down` in `restart.rs`,
called once in `Restart::run`). While the record stands at the kept
record's `(g, E)` or below it and is no successor of it, the
restart refuses `Check::Records` of `StoreError::Successor(rule)` and
holds at the tenure it read: no bump, no fence, no read of a warm source.
The host ends that incarnation `Exit::Held` as well, and each later child
holds the same way at the supervisor's backoff. Two things release the
hold and nothing else does:

- a repair: a record at the kept record's `(g, E)` that passes the same
  comparison against the kept record;
- a later tenure: a record of a higher generation, or of the same
  generation with a higher `E`. Each writer of the product that changes
  the owner or the active volume writes such a tenure, a flip a new
  generation and a takeover a higher `E`, so another sequence completed
  over the shard, which is the first limit below.

In both the start goes on, and the log takes the kept record out at its
next write. At the kept record's `(g, E)` another owner or another active
volume holds, by the tenure's rule, and so does every tenure below the
kept one: no writer of the product puts an earlier record back. The
client refuses a read below the kept tenure ahead of the judgment, as a
regression below the mark that the sequence's own write raised in the
same log (`Watermark::check` in `watermark.rs`; the row
`store-regression`), so the judgment meets such a read only where the
log holds no mark of the record.

A new process, a later version of the stored item and the passing of time
release nothing: the judgment reads the kept record and the first read
alone. A turn-down file that stands and cannot be read, whose seal fails
or whose version the build does not know turns the start down as a
damaged log does: `Client::open` returns the log's `InvalidData`, and no
sequence runs.

The sequences of the kept record's host, each judged at its first shard
read by the one function `turned_down`:

| Sequence | Against a kept record |
| --- | --- |
| Restart by its own preempt | compared, in `Restart::run` ahead of its first device call and its bump; holds at the tenure it read |
| Restart's lineage arm | compared at the same place; the two roads part at Report #1 |
| Takeover by the same host | compared, in `Takeover::run_vetted` ahead of its compare-and-swap, over a record that names the host its standby again; refuses `Records` of the rule with no recovery tenure, so the standby's wait goes on (`Next::Stop`). A record that names the host owner is the restart's (`takeover::Check::Restart`) |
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
  that turned nothing down. The operator removes, renames and edits
  nothing in the log's directory.
- **A keep that failed through its bound, or a process that ended between
  the read and the keep.** The refusal stands as it is, the client is
  withdrawn with the alarm `log` where the log refused each try, and the
  next start meets no kept record. The operator who reads `hold-store`
  beside a watermark alarm of the same host treats the hold as not kept.
- **A takeover that the kept record turns down.** A takeover of the kept
  record's host that `turned_down` refuses ahead of its compare-and-swap
  reports `records` with the store class `successor` and the next step
  `stop` in its standby's status, and no row of
  `crates/kestrike/src/failover/report/alarms.json` reads that entry:
  `hold-store`, the one row that lists `successor`, reads the next step
  `hold` alone, `fresh-refused` reads the kind `fresh`, and no other row
  on an entry's recovery lists the check `records`. Nothing pages for
  that refusal. The hold of the turn-down itself was told by `hold-store`
  when it was made, by the final held entry of the sequence that kept the
  record, and the operator acts on that page.

A start that holds no kept record judges the record by its own first
read. What it meets there:

- for a lowered page count, a record it has no earlier count for. It passes
  its record steps, finds its own pair holding, bumps, preempts itself and
  reaches its fence, which fences the pages below the count and then
  refuses the count by decision 3:
  `Check::Coverage` of `FenceRefused::Fence(Withdraw::Malformed)` at the
  page one past the count, a hold with the bumped tenure and no flip
  (`restart.rs:872`, `restart.rs:465`). The host parks it with the damaged
  pages (`crates/kestrike/src/host/recover.rs:2219`), so no further `E` is
  taken. Where no page above the lowered count was written, the fence
  passes it and the start completes.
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
every other break and is kept and held with them.

**In the lineage arm.** The check is `Check::Lineage` of
`Lineage::Reread(StoreError::Successor(rule))` for every rule, the
tenure's among them; `Lineage::Superseded` is left to a record of another
tenure or another active volume. It holds: no flip, the bumped
tenure as the hint (`restart.rs:1381`, `restart.rs:1407`). The arm keeps
the record its bump committed as the takeover keeps its own, and the
rerun, which finds its own pair holding at Report #1, is held by it ahead
of its device as above.

This is what LAST-READ-JUDGED and DEVICE-FAILURE-HOLD rule already for a
refusal behind the write: the own tenure as the hint, no flip, no further
device command, and a failed reread of the arm held as every refusal
behind the arm's bump but a deposition.

**Labels.** No label is new, and the values of two entries move. The
takeover's turn-down reads `records` with the store class `successor` and
next `hold` for every rule; for the tenure's rule it read `superseded`
and next `restart`. Over each other refusal with a recovery hint the
takeover reads next `restart` as before
(`failover/report/recovery.rs`, `From<&takeover::Refused>`). The arm's
reads `recorded-holder` with next `hold` and the store class `successor`
for every rule. The start that a kept record holds reads kind `restart`,
`records`, `successor` and next `hold`, a combination no restart gave
before. A takeover that the kept record refuses ahead of its
compare-and-swap reads `records`, `successor` and next `stop` in its
standby's status, which `hold-store` does not read, and a fresh first
acquisition that it refuses reads the same three under kind `fresh`,
the shape that the row `fresh-refused` names. The takeover's own incarnation now hands its host a final status
of the hold (`held_status` in `host/recover.rs`, from the standby's arm
of `begin`), whose diagnostic entry stands at the tenure of the
takeover's own write, and the report admits that shape: kind `takeover`
at the check `records` with the store class `successor`
(`Recovery::held` in `failover/report.rs`; the sentence
`unavailable.held_restart` of the report contract, whose schema stands).
The alarm catalog's rows do not change, and its head takes the digest of
the report contract's changed sentence. Each of the three entries pages
`hold-store`, whose row reads next `hold` and lists `successor`
(`failover/report/alarms.json`, row `hold-store`), as a failed reread of
the arm does; `hold-recorded-holder` stays silent for the arm's
(`failover/report/recovery.rs`, `lineage_device`). The runbook is
`docs/runbooks/failover/RB-blocker.md`, which the index gives for
`RB-hold-store`. Its section on a store hold says what the hold names, a
record that broke a successor rule against what the sequence's own write
committed, that the host's next starts are held by the kept record until
a repair or a later tenure, and what the kept record does not reach.

## 4. The page count across a rerun

A comparison inside one run does not reach the rerun: the restart that
follows reads the lowered count at its first step and has no other. The
places the tree has:

- **The shard's page keys in the store. Taken.** `Client::create_shard`
  creates the shard's `B` pages, keys `0..B`, ahead of the record
  (`client.rs:1465`). The store's writes are a create and an exact-version
  write and no delete
  (`crates/kestrike/src/storage/store/contract.rs:67`), a flip keeps `B`
  (`flip.rs:96`), and no other writer creates a page. A shard made in one
  creation therefore holds a page at each index below `B` and none at `B`.
  Two histories of the creation leave more. A creation under a higher
  count that was cut ahead of its shard record leaves its pages, and the
  act run whole again under a lower count, on another volume as the
  runbook has it, finds them empty at their first version and passes them
  (`client.rs:1473`); and a creation under a higher count that loses its
  record's create to one under a lower count has made its pages first,
  since the record is written last (`reconcile.rs:1439`). Each leaves, past
  the count of a rightful record, pages that are empty at their first
  version: no tenure fences a page at or past its record's count
  (`storage/cache/coverage.rs:2315`), and no other writer writes a page.
  A page below a shard's true count is another matter once the shard has
  lived. A tenure hands its coverage out only with every page fenced
  (`storage/cache/coverage.rs:2475`) and sends the write that acknowledges
  an INVALIDATE only behind that (`storage/cache/coverage.rs:2950`), each
  fence is a write of the page under the tenure's session
  (`storage/cache/coverage.rs:2844`), and the store has no delete. So on a
  shard where an invalidation was acknowledged, every page below the count
  that the acknowledging tenure fenced under stands above its first
  version, with a fence.
  The fence already refuses a count above the pages: a page it reads
  absent withdraws it (`storage/cache/coverage.rs:2564`) and the host parks
  (`host/recover.rs:2230`). The cure gives it the other side:
  `Fencing::fenced` reads the key at index `pages` and withdraws
  `Malformed` at that page where the store holds a page there that is not
  the empty page at its first version. It passes an absent key and the
  empty page at its first version, by the one judgment the client makes of
  a page that a creation finds (`client.rs:1496`), which both then call.
  That closes the fault's first input: a count lowered below the count
  that the acknowledging tenure fenced under is refused, since the page
  one past the lowered count then stands above its first version. The
  predicate is
  of that one key, and it rests on the premise above: a tenure
  acknowledges an INVALIDATE only behind a whole fence. Two counts pass.
  One is passed on purpose: a count lowered on a shard that no tenure ever
  fenced. The other is the limit of a read of one key: a fence that was
  cut can leave a page written above one it did not reach, and a count
  that ends at the unreached page passes over the written one. No tenure
  served behind either, so no acknowledged invalidation exists there to
  lose. A third count is not turned down, and it is the limit that
  stands: a count that was lowered ahead of the shard's first whole fence
  and raised again behind an acknowledgment. The tenure that acknowledged
  fenced under the lowered count, so the pages between the two counts
  stand at their first version, and a fence under the raised count passes
  them. Where the acknowledgment saturated a page below the lowered count,
  a key that the raised count places on a page above it is then admitted.
  The cure of the raised count is not this change's. Every tenure sizes
  its coverage in that function and nowhere else (`restart.rs:621`,
  `fresh.rs:880`, `single_reach.rs:708`), so no later read sizes a coverage
  from a count lowered below a page that holds an acknowledged
  invalidation. A standing deployment holds
  the pages today. No format
  moves, no writer is added, and the refusal takes a check, a label and a
  park that stand. The runbook section it leads to, the section of
  `docs/runbooks/failover/RB-blocker.md` on a coverage fencing refusal,
  covers with this change a sound page at the key one past a lowered
  count: the page is kept, and the record's count goes to the escalation.
  Its price: no sequence's first step reads the pages, so the check stands
  at the fence. A rerun over a lowered count takes one `E` and repeats its
  device steps before it parks, and a takeover over a record lowered ahead
  of its first read deposes a fenced predecessor before it refuses. And it
  adds a store read, which is named below.
  At the largest count a record's field holds, 65,535, the key one past it
  is the page key's last index (`storage/store/contract.rs:30`), so the
  fence asks it as it asks any other; a creation admits no count near it
  (`client.rs:747`).
- **The volume record.** Every sequence's first step reads it, and its
  successor rule keeps the layout (`records.rs:1884`), so a count beside
  the layout could be judged with no new read. It holds no count today,
  and no writer sets one.
  Its price: a new volume format with its deploy order, a record that
  already fills its size bound (`records.rs:879`), a writer that sets the
  count, and a rule for the standing records that hold none, which must
  take the count from the shard record once and so adopt whatever stands
  there that day.
- **A coverage page's own bytes.** A page holds its fence, its saturation
  and its entries and no count (`records.rs:884`), and the page of a key is
  no byte of it (`storage/cache/coverage.rs:305`). No first step reads a
  page. A count in the page is a new page format and a write of every
  page.
- **The host-local record.** The restart and the takeover read it in their
  second step. It is one sector of a binding and a pair
  (`record.rs:1`), written once for an attachment. A count there is a new
  local format, and each host would hold the count it first read, so a host
  enrolled behind the lowering holds the lowered one.
- **The store client's watermark.** Every read checks it, and it holds the
  version, the generation, `E` and the checkpoint of a shard record
  (`client.rs:777`). A count there is a new format of the host's log, it is
  one host's memory as well, and a mismatch would withdraw the client as a
  regression, which is another fault's exit.

Reason for the choice: it is the one place that holds the count with no
format moved and that a standing deployment already holds, and it guards
the coverage where the count is used. The other four each move a format;
two of them, the local record and the watermark, hold one host's first
reading and no more.

**The read this adds, and the measured path.** The comparison of
decisions 1 and 2 adds no read, no write and no device command: it judges
two values the sequence holds, in the takeover and in the restart's
lineage arm alone. The fence's check adds one store read to each call of
`Fencing::fenced` that fenced every page: of the key one past the count,
sent behind the fence's last page write, on the success path alone. It is
the client's read of a page that a creation finds, so it raises no
watermark mark and writes no log. That read is a step of the fence as a
page's read is. One that returns no value is asked again at the fence's
own wait. Under a store with a clock it is asked while both bounds of the
fence hold: its span, which counts from the fence's last gain, where the
pass that fenced the last page is a gain and the span so counts from the
end of that pass, and its limit, which counts from the fence's start.
Under a store with no clock it is asked at most as often as the fence has
rounds. The key is asked once whatever the clock reads: a limit that the
last pass overran turns no complete fence down, and the bounds end the
asks behind the first. Where a store with a clock returns no instant for
the pause at the read's start, the fence asks once and goes on by no
count of rounds. Where a bound ends the reads, the fence ends unresolved at that
page, and the start is turned down as it is for a page that stays unread.
So a store that returns no value for a few reads right behind the last
page write, a throttled table among them, turns down no start whose
every page is fenced, while the fence's bounds hold.

The fence tells its client's watch of that last gain ahead of these asks,
by the one reading of the clock from which their span counts
(`Fencing::fenced`, ahead of its branch on a complete fence). A host
publishes its status at a gain (`gaining` in `host/recover.rs`), and its
agent reads a process silent past the restart grace, which is two spans
(`host/agent.rs`). A fence that asked the key ahead of telling the gain
left the pass that fenced the last pages and the asks behind it as one
silence, and two spans and a little pass that grace. Told ahead, the
pass and the asks are two silences: the asks end a span, one store call
and one wait behind the gain at the latest, and the pass is as long as it was.
An ask of the key that returned no value is no gain and tells the
watch nothing.

The read stands behind the last page write for three reasons. The
coverage leaves `Fencing::fenced` only with its `Ok`, so the coverage of
a count refused there is handed to nobody. The fence's own requests keep their order, so
a standing case that scripts a fence still shows what it showed. And the
standing cases that do move change no assertion of what they show. They
are 114 in twelve files. Seventy-six are fleet histories that one oracle
judges by its table of the requests an incarnation intends; the table
gains one row, the key one past the page count, never written and read at
most as often as the fence has rounds, since the fleet's store has no
clock. The table grants that key, and the pages below the count, only to
an incarnation whose ending shows that it reached its fence, and the key
only beside a write of every page below the count. The row is of the
page forms that those histories seed: every page of the fleet stands in
the present format, and a fence over such pages reads the key behind its
last page write alone. The fence that asks the key ahead of a write, over
a page of format 1 that blocks a key, is outside the row: a turn-down
there sends reads of the key and no page write, and no fleet history
seeds such a page. Thirty-three count or
list the
store requests of a fence or of a whole start and take one more read in
each count or list. One arms a fault behind the fence's last request,
which is now that read. Three replay the committed traces of the joint
model of the coverage and the preservation. That model holds the pages of
the count and does not take the fence's new read: the replay's driver
passes over a read of the key one past the count that finds no record or
the empty page at its first version, and over no other read, and a page
count lowered below a page that a tenure wrote is outside the model. One
is a control whose store double commits a takeover's write without the
predecessor's suffix. The takeover now refuses that record at its last
read, which a case of the takeover's own shows, so the double answers the
takeover's reads with the record as it sent it, and the control keeps
showing what the history's reading catches behind a takeover that
completed. The price of the place: the pages below a
lowered count carry the refused tenure's fence, which a later tenure's
fence carries forward as it carries any predecessor's. While the refused
tenure is parked, a deposed predecessor that still runs can commit a
coverage write on a page at or above the lowered count, whose version the
refused tenure did not move; the next tenure's fence reads that page and
carries the entry. That is no more than such a predecessor can do today
on every page between a successor's write of the shard record and its
fence of the page.

**The one write that waits for the key.** The stored pages keep nothing of
a refused count but the refused tenure's fence, with one exception that a
read behind the last page write alone left open. The table of the page
formats (`keeps_meaning`) takes a page of format 1 that holds an entry or
is saturated under a count of one alone, since both formats place every
key of a one-page shard on page 0, and a fence write stores the page in
format 2, where it blocks other keys under every other count. A fence
under a count lowered to one wrote that page in format 2 and was then
turned down at the key one past the count; under the shard's own count a
later tenure took the page and admitted a version that the stored page
had blocked. So a pass that would write such a page asks the key first,
under the fence's bounds and by the answers of the read behind the last
page write, and writes only behind an absent key or the empty page at its
first version. A count turned down there leaves the page as it was
stored, in the format under which the table refuses it for every other
count. That fence asks the key again behind its write, as every fence
does: the ask ahead holds the stored format, and the ask behind the last
page write holds what it holds for every fence. Where the first pass
that writes the page succeeds, that is one store read more, once for each
such shard, whose page stands in format 2 afterwards. It is no bound on a
fence that goes again: a pass whose write of the page did not commit is
followed by a pass that asks the key ahead of its write once more, and a
turn-down at the key sends reads of it and no write.
Every other fence keeps its one read behind its last page write; the
write of an empty page of format 1 changes no key that the stored page
blocks. What the two asks leave unestablished: a page written at the key
between them turns the fence down with page 0 already in format 2. No
writer of the product writes there under the record's count.

Every start that reaches its fence runs the read,
the restart of a measured warm recovery among them, so this is a diff that
adds a read to a recovery, and it lands as `AGENTS.md` rules for one under
"What gets committed": on a before-and-after pair of the restart rows
with the frame's receipt. That pair is owed and is not made by this
change, which runs no device; the change waits for it at its landing.
No figure stands in this record.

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
own cases. What this change closes for it: the page count, since its
fence is `Fencing::fenced` (`fresh.rs:880`). What it leaves: a record of
another reach, which the fresh Confirm writes back as it read it.

## 6. The interface of the fence

`Fencing::fenced` takes the store client and a plain shard record
(`storage/cache/coverage.rs:2335`) and keeps that interface. The cure does
not carry the committed count to the fence. The fence asks the store,
through the client it is given, whether the key one past the record's
count holds a record that is not the empty page at its first version,
and that answer holds for whichever record a caller hands it, and on a
rerun, where no committed count older than the first read exists. A count
carried beside the record would be a parameter that three callers forward
and one sequence fills, and it would guard the run at hand alone.

## 7. The invariant

A takeover and a restart's lineage arm fence the pages and read the warm
source only of a shard record that `ShardRecord::succeeds` admits, with
a standby that the read names set aside, as a successor of the record
their own acknowledged
write committed, and a tenure sizes its coverage only from a page count
whose next key holds no record or the empty page at its first version,
and stores in format 2 a page of format 1 that blocks a key only behind
a passed read of that key.
Under the premise that a tenure acknowledges an INVALIDATE only behind a
whole fence, the second half refuses every count below the count that
the acknowledging tenure fenced under.

A third part holds the first across the starts of a host: a restart
starts its device and takes its bump only over a shard record that, at
the tenure of a record its host's store client keeps behind a turned-down
last read, passes the same comparison against that kept record.

The first half is stated under LAST-READ-JUDGED in the module texts of
`takeover.rs` and `restart.rs`, which name what the last read holds today,
and the third part there and under TURN-DOWN-KEPT in
`storage/store/watermark.rs`.
The second half is stated as PAGE-COUNT in the module text of
`storage/cache/coverage.rs`, beside PAGE-CAP. The obligation catalog takes
a record of its own for the invariant, and three records it held change
theirs. The third part has a record of its own as well, for the kept
record and the starts it holds. The record of the sequences that refuse a record they cannot
complete on said that the later read's page count and reach are not held
to the committed record; it now says that they are. The records of the
restart's and of the takeover's store faults bound an incarnation's
requests to the pages below the page count; they now name the key at the
count, which a fence reads and never writes, and grant the page keys only
to an incarnation whose ending shows that it reached its fence, the key at
the count only beside a write of every page below it.

## Left for a follow

- **The fresh path's comparison**, for the reason section 5 gives.
- **A read of the page count in a sequence's record step**, ahead of its
  bump or its compare-and-swap. It would save a rerun its `E` and its
  device steps and keep a takeover from deposing over a lowered count. It
  is a further read in each sequence's first step, and the repair does not
  need it: the rerun does not complete over a count lowered below the
  count that the acknowledging tenure fenced under, which under the
  premise of section 4 is every lowered count that loses an acknowledged
  invalidation.
- **The kept record beyond its host.** Section 3 names what the kept
  record does not reach: another host's takeover, a replaced state
  directory, a build that does not read the file behind a rollback, a
  file that was removed beside a log that stands, and a keep that failed
  through its bound or that its process did not live to make. Two homes
  would reach further and are no part of this change. A mark in the
  store, a member of the shard record or a key of its own, is read by
  every host; it is a stored format with its rows, one more read at each
  start of each sequence and one write at a turn-down, which can fail.
  The watermark's own file is the cleaner host-local home; a slot holds
  no record, so it is a format of the log with its landed table. Neither
  is promised here.
- **A page count raised from outside.** Over empty pages that a cut
  creation left, a raised count finds a page at each index below it, so
  the fence's standing guard of an absent page does not see it, and the
  keys then fall on other pages than the ones that hold their
  invalidations. A count that was lowered ahead of the shard's first
  whole fence and raised again behind an acknowledgment is the same
  fault: section 4 names it as the limit that stands. The fault this
  record repairs is the lowered count, and this change does not cure the
  raised one.

Declined: a comparison of versions, which turns down each write-back of an
equal value; a comparison against the first read in the place of the
committed record, which differs from every completed sequence's record by
the tenure the sequence's own write made; a bare `succeeds`, which turns
the designation down; and a repair of the record by the sequence, which is
a write no successor rule admits.
