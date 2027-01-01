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
   write committed, with the committed standby in the place of the read's.
   The judgment stands behind the tenure compare and behind `completable`,
   so each refusal those two give today keeps its check.
2. A break of the rule turns the sequence down by the mapping of the
   single-reach reread: the tenure rule reads `Superseded`, and every other
   rule reads as the failed read it is, with `StoreError::Successor` of the
   rule. Both hold with the own tenure and no flip.
3. The page count stands, outside the shard record, in the shard's own page
   keys: behind its last page write `Fencing::fenced` reads the key one
   past the record's count and withdraws where the store holds a record
   there that is not the empty page at its first version. No record's
   format moves.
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
  cure lets it through: the read is held to the rule with the committed
  standby in the place of its own, so the standby is the one member the
  comparison leaves to its writer.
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
`Named` ahead of the rule. The takeover and the arm take the first and the
last of these. The tenure rule reads `Check::Superseded` in the takeover
and `Lineage::Superseded` in the arm: the generation, the volume, the
owner and `E` were compared ahead of it, the standby is set aside, so what
the rule still holds is the reach, the label and the binding, which no
writer changes on a shared-reach record at an unchanged `(g, owner, E)`,
and a record that differs there is past the sequence's write. Every other
rule reads `Check::Records` in the takeover
and `Lineage::Reread` in the arm, each of `StoreError::Successor(rule)`:
the read returned a record, and the record is none the sequence can stand
on. They do not take `Named` and `SuffixOnly`: a shared-reach sequence
completes on a named checkpoint and on its suffixes, and `completable`
judges them first. A record with two defects refuses by `completable`
where it fails there, so a cap below the empty page still reads `Coverage`
and parks as it does today (`crates/kestrike/src/host/recover.rs:1839`).

## 3. What a turn-down is

**In the takeover.** The check is `Check::Records` of
`StoreError::Successor(rule)`, or `Check::Superseded` for the tenure rule.
The recovery hint is the own tenure, as for every refusal behind the
compare-and-swap (`takeover.rs:483`). A takeover requests no flip
(`takeover.rs:249`). No device command stands behind the refusal, no page
is fenced and no warm source is built; the reservation stays with the own
pair, as Report #2 showed it. `Takeover::next` gives the same-host restart
(`takeover.rs:408`). That restart meets:

- for a lowered page count, a record it has no earlier count for. It passes
  its record steps, finds its own pair holding, bumps, preempts itself and
  reaches its fence, which fences the pages below the count and then
  refuses the count by decision 3:
  `Check::Coverage` of `FenceRefused::Fence(Withdraw::Malformed)` at the
  page one past the count, a hold with the bumped tenure and no flip
  (`restart.rs:872`, `restart.rs:465`). The host parks it with the damaged
  pages (`crates/kestrike/src/host/recover.rs:2219`), so no further `E` is
  taken.
- for another reach, `Check::Reach` at its first step, with no bump, no
  flip and no device command (`restart.rs:941`). That is stable today and
  stays so.

**In the lineage arm.** The check is `Check::Lineage` of
`Lineage::Reread(StoreError::Successor(rule))`, or of
`Lineage::Superseded` for the tenure rule. It holds: no flip, the bumped
tenure as the hint (`restart.rs:1381`, `restart.rs:1407`). The rerun meets
what the restart above meets, with its own pair holding at Report #1.

This is what LAST-READ-JUDGED and DEVICE-FAILURE-HOLD rule already for a
refusal behind the write: the own tenure as the hint, no flip, no further
device command, and a failed reread of the arm held as every refusal
behind the arm's bump but a deposition.

**Labels.** No label moves, and neither contract nor the alarm catalog
changes. The takeover's turn-down reads `records` with the store class
`successor`, or `superseded`, with next `restart`
(`failover/report/recovery.rs:500`, `521`; `report.rs:1445`). The arm's reads
`recorded-holder` with next `hold`, and with the store class `successor`
for a broken rule (`failover/report/recovery.rs:469`, `471`). That pair pages
`hold-store`, whose row lists `successor`
(`failover/report/alarms.json`, row `hold-store`), as a failed reread of the arm
does today; `hold-recorded-holder` stays silent for it
(`failover/report/recovery.rs:334`). The runbook is
`docs/runbooks/failover/RB-blocker.md`, which the index gives for
`RB-hold-store`: it sends a failed reread of the arm to the store hold
(line 1029), and its act for `successor` there, to read the shard record
and escalate to the store's owner, is the right act for this turn-down.
Its gloss of the class, "the value to write breaks a record rule" (line
942), names a write alone. It is already short for the single-reach
reread, and it stays as it is here, since no label moves; it is named
below as a follow.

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
  shard where any invalidation was ever acknowledged, every page below the
  true count stands above its first version, with a fence.
  The fence already refuses a count above the pages: a page it reads
  absent withdraws it (`storage/cache/coverage.rs:2564`) and the host parks
  (`host/recover.rs:2230`). The cure gives it the other side:
  `Fencing::fenced` reads the key at index `pages` and withdraws
  `Malformed` at that page where the store holds a page there that is not
  the empty page at its first version. It passes an absent key and the
  empty page at its first version, by the one judgment the client makes of
  a page that a creation finds (`client.rs:1496`), which both then call.
  That closes the fault's first input: a count lowered below a page that
  holds an acknowledged invalidation is refused, since the page one past
  the lowered count then stands above its first version. The predicate is
  of that one key, and it rests on the premise above: a tenure
  acknowledges an INVALIDATE only behind a whole fence. Two counts pass.
  One is passed on purpose: a count lowered on a shard that no tenure ever
  fenced. The other is the limit of a read of one key: a fence that was
  cut can leave a page written above one it did not reach, and a count
  that ends at the unreached page passes over the written one. No tenure
  served behind either, so no acknowledged invalidation exists there to
  lose. Every tenure sizes
  its coverage in that function and nowhere else (`restart.rs:621`,
  `fresh.rs:880`, `single_reach.rs:708`), so no later read sizes a coverage
  from a count lowered below a page that holds an acknowledged
  invalidation. A standing deployment holds
  the pages today. No format
  moves, no writer is added, and the refusal takes a check, a label and a
  park that stand. The runbook section it leads to does not state its
  cause: the section of `docs/runbooks/failover/RB-blocker.md` on a
  coverage fencing refusal reads `Malformed` as a damaged page whose
  remedy is the page's rewrite, and this turn-down names a sound page
  under a lowered count, a cause the section does not state. That
  paragraph is a follow of its own, named below.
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
rounds. Where a bound ends the reads, the fence ends unresolved at that
page, and the start is turned down as it is for a page that stays unread.
So a store that returns no value for a few reads right behind the last
page write, a throttled table among them, turns down no start whose
every page is fenced, while the fence's bounds hold.

The read stands behind the last page write for three reasons. The
coverage leaves `Fencing::fenced` only with its `Ok`, so a count refused
there is adopted by nobody. The fence's own requests keep their order, so
a standing case that scripts a fence still shows what it showed. And the
standing cases that do move change no assertion of what they show. They
are 114 in twelve files. Seventy-six are fleet histories that one oracle
judges by its table of the requests an incarnation intends; the table
gains one row, the key one past the page count, never written and read at
most as often as the fence has rounds, since the fleet's store has no
clock. The table grants that key, and the pages below the count, only to
an incarnation whose ending shows that it reached its fence, and the key
only beside a write of every page below the count. Thirty-three count or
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
the standby set aside, as a successor of the record their own acknowledged
write committed, and a tenure sizes its coverage only from a page count
whose next key holds no record or the empty page at its first version.
Under the premise that a tenure acknowledges an INVALIDATE only behind a
whole fence, the second half refuses every count below a page that holds
an acknowledged invalidation.

The first half is stated under LAST-READ-JUDGED in the module texts of
`takeover.rs` and `restart.rs`, which name what the last read holds today.
The second half is stated as PAGE-COUNT in the module text of
`storage/cache/coverage.rs`, beside PAGE-CAP. The obligation catalog takes
a record of its own for the invariant, and three records it held change
theirs. The record of the sequences that refuse a record they cannot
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
  need it: the rerun does not complete over a count lowered below a page
  that holds an acknowledged invalidation, which under the premise of
  section 4 is every lowered count that loses one.
- **The runbook's gloss of the store class `successor`**
  (`docs/runbooks/failover/RB-blocker.md`, line 942), which names a write
  alone. No label moves here, so the runbook keeps its revision.
- **The runbook's paragraph for a sound page under a lowered count.** The
  section of `docs/runbooks/failover/RB-blocker.md` on a coverage fencing
  refusal reads `Malformed` as a damaged page and gives the page's
  rewrite as its remedy. The fence's turn-down of the key one past a
  lowered count names a page that is sound, and the section does not
  state that cause.
- **A page count raised from outside.** Over empty pages that a cut
  creation left, a raised count finds a page at each index below it, so
  the fence's standing guard of an absent page does not see it, and the
  keys then fall on other pages than the ones that hold their
  invalidations. The fault this record repairs is the lowered count, and
  this change does not cure the raised one.

Declined: a comparison of versions, which turns down each write-back of an
equal value; a comparison against the first read in the place of the
committed record, which differs from every completed sequence's record by
the tenure the sequence's own write made; a bare `succeeds`, which turns
the designation down; and a repair of the record by the sequence, which is
a write no successor rule admits.
