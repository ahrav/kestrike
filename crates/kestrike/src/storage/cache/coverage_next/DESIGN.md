# A stored form for a shard's coverage: a head, segments, bases and one floor

A start on 1,024 coverage pages with 65,536 entries standing sends 11 store requests in this form and writes
one unit. The page form of today sends 2,048 and writes 4,096 units. A purge is committed by one store call
whatever pages its keys lie on. Under a floor that follows the service's clock the entries a shard stores stay
at the purges of one time to live.

This directory holds the design, the model that checks it and two prototypes. No production path reads it, and
the coverage page of `storage/cache/coverage.rs` keeps its form. A writer who changes that form starts here.

## What stands today, and the four costs this form removes

A coverage page holds a fence and every entry, a key with a version interval, that its shard ever acknowledged
for the keys that hash to it. An INVALIDATE is acknowledged when the exact-version write of its page commits. A
start fences every page by a write of the page and reads it. A page past its cap is written saturated, and then
it blocks every version of every key on it for the shard's life.

1. A purge waits for the write of its own page. One store call carries 16 pages, so purges whose keys spread
   wait toward a round of the pages.
2. A change rewrites its page whole.
3. A start writes and reads every page.
4. A page only grows, and at its cap it ends.

## What a page is in this form

Three kinds of record stand for a shard.

- **The head,** one a shard. It holds the fence, a version, a floor, the mark `folded`, the names of the
  segments a start must read, and the batches whose segment write the tenure has not seen acknowledged.
- **A segment.** One committed batch of entries of any pages, created once under a key of its writer's tenure
  and a number that the tenure uses once.
- **A base,** one a page. It holds the entries that a fold moved out of segments. It is the present page record
  without a fence of its own.

So a page is the folded tier of the log. A fold writes it. A start reads it only where the head's `folded`
stands above the head's floor. A later write of it leaves out what the floor has passed, which is how a page
gives its room back.

## The rules

Six carry the log.

1. **HEAD-FENCE.** A tenure fences the shard by one compare-and-swap of the head. The write keeps the floor,
   `folded`, every name and every inline batch.
2. **COMMIT-AT-HEAD.** One store call sends the head, on its version, with the batch inline under a new name,
   and the batch as a segment. Every INVALIDATE of the batch is acknowledged at the head's acknowledged write
   and at no other point.
3. **SPILL-ORDER.** A batch leaves the head's inline part only behind the acknowledged write of its segment. A
   create that finds the segment counts as that write, since the key holds the writer's tenure.
4. **FOLD-ORDER.** A segment's name leaves the head only once the bases that the tenure knows hold its
   entries, or the head's floor blocks them. A merge of segments follows the same order: the merged segment is
   written ahead of the head write that names it.
5. **BASE-UNION.** A base is written on its version as the union of the base the tenure knows and the folded
   entries. A refused write re-reads the base.
6. **READ-BEHIND-FENCE.** A tenure reads segments and bases only behind its acknowledged fence.

Six carry the floor.

7. **HEAD-FLOOR.** The head's floor blocks every version at or below it, of every key of the shard. A head
   write may raise it and none lowers it.
8. **DROP-BELOW.** The head write that raises the floor drops the name, and the inline batch, of each segment
   whose every entry ends at or below the new floor. It drops no other name.
9. **FOLDED-MARK.** `folded` is the highest version of an entry whose name left the head by a fold. The head
   write that drops a folded name raises it in the same write.
10. **SKIP-BASES.** A tenure whose fence write returns a head with `folded` at or below the floor is ready
    behind its segment reads. It reads a base before its first write of that base and not earlier.
11. **BASE-UNDER-HEAD.** A base write leaves out an entry only at or below the floor of the head that the
    tenure holds from its own acknowledged write or from a re-read of the head.
12. **FLOOR-BEFORE-SUBMIT.** A raise enters the tenure's coverage, and removes what the tenure caches at or
    below it, before its write is submitted. An INVALIDATE at or below the floor of the tenure's own
    acknowledged head is answered from that head and writes nothing.

An acknowledgment rests on a committed head write in every rule. Nothing is acknowledged ahead of a write that
a successor's fence reads.

## What a successor reads between its fence and its reads

Its fence write returns the head: the floor, `folded`, the names and the inline batches. It reads each named
segment that the head does not hold inline, and every base where `folded` stands above the floor. Those reads
may fall at any time behind the fence. Whatever lands in between is one of three things:

- A deposed tenure's head write fails its condition. It adds no name, drops none, raises nothing and
  acknowledges nothing.
- A deposed tenure's segment write lands under its own tenure's key, which no head names.
- A deposed tenure's base write lands as a union of entries that named segments already hold, less entries at
  or below a floor that was committed when it held the head.

An entry that a base holds above the floor is therefore either still named by the head or at or below
`folded`. A successor that skips the bases loses nothing in the first case, and the head tells it to read them
in the second. The model states this as `FenceRead` and `ReadyCoverageComplete`.

## How a service numbers its versions

A floor blocks every key at or below one version, the keys nobody purged among them. What that costs depends
on what a version is. `floor_tests.rs` holds the count, `floor_service`: one page with room for 8,532 entries,
34,128 keys, 85,320 saves, each save a purge of the key's earlier versions and a removal of its cached object,
and a put on every read that misses.

| the way | what a version is | hits at 10 reads a save | puts refused in the last tenth | hits at 1,000 reads a save |
|---|---|---|---|---|
| no cap at all | | 0.876 | 0 | 0.9986 |
| saturation, any way | | 0.073, and 0 in the last tenth | 1.000 | 0 in the last tenth |
| C | a count a key from 1 | 0.363 | 0.904 | 0.464 |
| Q | the store's sequence at the key's last save | 0.478 | 0.837 | 0.598 |
| N | the sequence of the snapshot a put's bytes were read at | 0.647 | 0 | 0.9934 |
| J | C, where a refused put learns the floor and jumps above it | 0.545 | 0.350 | 0.9932 |

- **The floor needs N.** A put then carries a sequence that lies above every purge already made, so above
  every floor, and no put of a current version is refused. A save at sequence `s` purges the key from 1
  through `s - 1`. Both numbers come from one source that the origin's commits follow.
- **Under C and Q the floor refuses the keys that do not change:** 0.46 to 0.60 of the keys in that table, at
  every put from the first raise on. C is the recipe of `docs/agents/hosted-client.md` today ("Writers and
  invalidators of a key share its versions, counted from 1"), so that paragraph changes with the form.
- **What N loses to a raise** is one miss for each cached object older than the floor.
- **A floor that follows the service's clock loses nothing.** Where a cached object lives `T` saves and each
  raise sets the floor `T + 1` below the save's sequence, every object below the floor has expired. The same
  case with a time to live of 4,266 saves and 100 reads a save gives 0.9198 hits with the floor and 0.9198
  with no cap. The standing entries are then the purges of one time to live.
- These rows were measured on a floor of one page. A floor of the shard blocks the same versions on every
  page at once, so under N it loses the same objects, and under C or Q it refuses the unchanged keys of every
  page.

## What a start pays

`log_floor_start` in `log_tests.rs` seeds a store and counts a successor's start: the fence, the reads, and
the first purge behind them. A write unit is one for each KB of an item, a read unit one for each 4 KB. The
store is the crate's double; no price in money is stated. On 1,024 pages:

| entries standing | the page form of today | head and bases, `folded` above the floor | head and segments, `folded` at or below the floor |
|---|---|---|---|
| 0 | 2,048 requests in 128 calls, 1,024 units written | 1,026 in 66, 1 unit | 2 requests, 1 unit |
| 65,536 | 2,048 in 128, 4,096 units, 3.2 MB each way | 1,026 in 66, 1 unit, 3.2 MB read | 11 in 3, 1 unit, 3.1 MB read |
| 360,000 | 2,048 in 128, 17,408 units, 17.3 MB each way | 1,026 in 66, 1 unit, 17.3 MB read | 47 in 5, 1 unit, 17.3 MB read |
| 512,000 | | | 66 in 6, 1 unit, 24.6 MB read |
| 3,668,992, every page full | 2,048 in 128, 172,032 units, 176.1 MB each way | 1,026 in 66, 1 unit, 176.1 MB read | more than 64 segments of 8,000 entries hold |

- **With nothing folded above the floor a start is the fence and one read for each named segment.** It is the
  same on 64, 1,024 and 2,400 pages: 11 requests at 65,536 standing entries and 47 at 360,000. On 2,400 full
  pages the page form's start is 4,800 requests, 403,200 units written and 412.8 MB each way.
- **The fence is one write of the head** in both columns of the log, 67 to 115 bytes here.
- **The first purge behind a start** is two requests and two units, the head and the segment. In the page
  form it is one write of the key's page: 4 units at 64 entries a page, 17 at 351, 169 on a full page.
- **Where the standing entries pass what the named segments hold,** a fold moves them into bases, `folded`
  rises above the floor, and a start reads every base until the floor passes `folded` again.

## What a change, a raise and a life pay

`log_floor_life` runs purges of distinct keys through one tenure, each commit at the next sequence, with a
raise every 16 to 256 commits to the sequence one window below the clock. The window stands for the purges of
one time to live. A successor then starts. Write units a change, on 1,024 pages:

| form | window, entries | entries a commit | units a change | of them commit, merges, raises, folds | base writes | a successor's start |
|---|---|---|---|---|---|---|
| floor | 65,536 | 16 | 0.37 | 0.25, 0.12, 0.003, 0 | 0 | 49 requests in 5 calls, 3.2 MB read |
| floor | 65,536 | 64 | 0.19 | 0.14, 0.05, 0.003, 0 | 0 | 34 in 4, 3.1 MB |
| floor | 16,384 | 1 | 3.26 | 3.00, 0.26, 0.007, 0 | 0 | 60 in 6, 0.9 MB |
| floor | 360,000 | 16 | 0.67 | 0.30, 0.37, 0.003, 0 | 0 | 64 in 6, 17.4 MB |
| floor | 1,000,000 | 16 | 0.91 | 0.27, 0.56, 0.001, 0.08 | 3,072 in 3 folds | 1,068 in 69, 55.9 MB |
| the log with no floor | every entry stands | 16 | 0.63 | 0.24, 0.12, none, 0.27 | 10,240 in 10 folds | 1,026 in 66, 31.5 MB |
| the page form of today | every entry stands | 16 | 4.0 at 64 entries a page, 30.8 at 640, 167.8 on a full page | | one a page a change | 2,048 in 128, and 4,096, 31,744 and 172,032 units written |

- **A raise is one write of the head:** 2 to 5 units here, for a shard of any page count. The rows at 64 and
  2,400 pages print the figures of the row at 1,024. The prototype sends a raise as a write of its own; a
  commit's head write could carry it.
- **With the floor the stored entries and a start's read stay at the window.** 655,360 purges through a
  window of 65,536 leave 65,536 entries above the floor, at most 73,984 named at once, and no base is written.
  Without a floor the same purges leave 655,360 entries and a start reads all of them, 31.5 MB, and the page
  form's change costs its page's size, which only grows.
- **A window larger than the named segments hold spills into bases.** At 1,000,000 entries three folds wrote
  3,072 bases, and the successor read them.
- **A commit at one entry costs three units,** the head of up to 2 KB and the segment. The head's size is the
  names it carries, at most 64 here.
- **The merge rule is a first one.** At 64 named segments it merges the run of neighbours in version order
  with the least entries, at most 8,000 in a segment, and prefers a run in which no segment holds more than
  half. A merge that takes neighbours keeps a segment's versions close, so a raise can drop the segment whole.
  A merge of the smallest segments wherever they lie left 312,432 entries named for a window of 65,536.

## Moving a shard: the readers-first step

`failover/records.rs` states the rule for a stored form: every reader of a new format is deployed before its
first writer. A reader of coverage is a tenure, and a tenure's first read is a fence, which is a write. So the
step has two builds and one conditional write.

1. **The readers' build fences the head first, in either form.** A shard's head record stands from this
   build on. While it holds no body, the pages hold the coverage: a tenure sets its fence in the head, then
   fences and reads every page as today, and acknowledges at a page's write. Once the head holds a body, the
   tenure follows the rules above. This build writes whichever form it finds and never changes it.
2. **The writers' build moves a shard by one compare-and-swap of the head,** from no body to a body with no
   name, no floor and `folded` at the highest version the pages hold. The tenure that sends it holds the
   head's fence and every page fenced. The pages become the bases as they stand.

- **Why the head first.** The move is a write of the head on its version, and a later tenure's fence is a
  write of the same record. One of them fails. A tenure that found pages has fenced every page, so an earlier
  tenure's page write fails wherever it lands behind the move.
- **Between a successor's head fence and its page fence** an earlier tenure of the page form can still commit
  a page write and acknowledge it. The successor's page fence reads it. That window is today's.
- `shard_log_move_sweep` cuts a tenure behind every store request of a history of page commits, the move and
  log commits, with three arms a cut, a successor of either build and a third tenure behind it: 708 runs,
  156 of them cut in the page form and 552 behind the move. No acknowledged entry is lost, a deposed tenure
  moves nothing, and the third tenure reads the form the second left.
- A saturated page is not in the sweep. A move over one would set `folded` at the last version, so every
  start reads the bases.
- **A build older than the readers' build must be kept off a moved shard.** It fences and reads pages alone, so
  it would start with the bases as its whole coverage. The head does not stop it. A record that such a build
  reads and refuses has to change with the move, and the shard record in a format it does not decode is the
  candidate. This is a reading; no run holds it.

## The wrong forms

Each is a switch of the model (`WRONG`) or a plant of a prototype (`plant`), and each fails.

| | the form | in the model | in the sweeps |
|---|---|---|---|
| 1 | acknowledges at the segment's write | TLC, 3 steps | fails |
| 2 | drops a batch from the head once its segment write is sent | TLC, 5 steps | fails where a segment write is lost |
| 3 | drops a name once its base write is sent | TLC, 6 steps | fails |
| 4 | keys a segment by its number alone | directed run | fails where no fold stands between |
| 5 | writes a base as the folded entries alone | TLC, 13 steps | fails |
| 6 | reads a base ahead of the fence | TLC, 9 steps | fails |
| 7 | numbers a segment from the head | TLC, 10 steps | not planted |
| 8 | names a merged segment ahead of its write | not in the model | fails (plant 7) |
| 11 | a raise drops a name whose segment holds an entry above the new floor | TLC, 5 steps | fails |
| 12 | a fence write carries the names and not the floor | TLC, 3 steps | fails |
| 13 | an admission reads the entries and not the floor | TLC, 1 step | no admission in the sweeps |
| 14 | a raise enters the coverage at its reply | TLC, 4 steps | no admission in the sweeps |
| 15 | a base write leaves out entries below a floor that is only sent | TLC, 3 steps | fails |
| 16 | a fold's trim leaves `folded` as it was | TLC, 5 steps | fails |
| 17 | a start skips the bases whatever the head says | TLC, 4 steps | fails |
| 18 | a repeat is answered from a floor that is only sent | TLC, 2 steps | no repeat in the sweeps |
| 21 | a start of the page form leaves the head unfenced | not in the model | fails |
| 22 | a move by a tenure that has not fenced every page | not in the model | fails |
| 23 | a move that writes `folded` as 0 | not in the model | fails |

The steps are those of the trace TLC printed, which need not be the shortest.

## The model

`model/shardfloor.qnt` is an asynchronous store that applies each write later, once or never, and a host that
learns success, failure or nothing. It derives from `quint/coverage.qnt`. It holds two keys, two versions, 12
requests and one entry a commit. Its constants are the steps (`BOUND`), the tenures, the pages, the last
version (`TOP`), the floor's switch (`FLOOR`), the start state (`START`) and the wrong form (`WRONG`). A start
state lets a short run begin behind a commit, a fold or a raise.

Six properties, together `safety`:

- `NoAckBeforeAuthoritative`: every acknowledgment rests on the tenure's own head write, learned from its
  reply, that committed with the tenure's fence and either carries the entry inline or holds a floor at or
  above the entry's version.
- `StoredUnion`: the floor, the inline batches, the named segments and, where `folded` stands above the floor,
  the bases hold every acknowledged entry.
- `StoredNeverDecreases`: what a start reads by the head's word never shrinks in a step; the fence and the
  floor never fall.
- `ReadyCoverageComplete`: a ready tenure covers every INVALIDATE that it or an earlier tenure acknowledged.
- `NoCoveredResidency`: no fill is resident for a version that an acknowledged INVALIDATE or raise names.
- `FenceRead`: a ready tenure's coverage holds everything a start read by the head's word at the instant its
  fence committed, wherever its reads fell.

TLC, every state to the bound, no violation. The first two rows are the control: with one version and the
floor off the model is the log alone, and it visits the counts that the log's model gave before the floor was
written into it. The eleven rows with the floor on hold 240.7 million distinct states.

| tenures | start | pages | versions, floor | steps | distinct states | states generated |
|---|---|---|---|---|---|---|
| 2 | tenure 1 ready | 1 | 1, off | 11 | 2,375,319 | 7,194,039 |
| 2 | tenure 1 ready | 2 | 1, off | 10 | 675,143 | 1,932,856 |
| 1 | tenure 1 ready | 1 | 2, on | 12 | 16,127,101 | 54,127,778 |
| 2 | every record empty | 1 | 2, on | 11 | 1,450,440 | 4,350,033 |
| 2 | tenure 1 ready | 1 | 2, on | 11 | 35,948,145 | 122,216,738 |
| 2 | an acknowledged entry inline, its segment unwritten | 1 | 2, on | 10 | 70,372,052 | 229,959,469 |
| 2 | an acknowledged entry folded, its name trimmed | 1 | 2, on | 11 | 22,371,884 | 72,010,931 |
| 2 | an acknowledged raise to 1 | 1 | 2, on | 11 | 14,100,311 | 59,158,825 |
| 2 | tenure 1 ready | 2 | 2, on | 10 | 9,789,400 | 32,343,738 |
| 2 | an acknowledged entry folded, its name trimmed | 2 | 2, on | 10 | 5,420,669 | 16,439,546 |
| 3 | an acknowledged entry inline, its segment unwritten | 1 | 2, on | 9 | 54,973,943 | 161,444,773 |
| 3 | an acknowledged entry folded, its name trimmed | 1 | 2, on | 9 | 5,648,934 | 16,157,404 |
| 3 | an acknowledged raise to 1 | 1 | 2, on | 9 | 4,490,613 | 16,344,987 |

- **Each witness is reached,** as the broken negation of its statement: a successor that is ready with no base
  read and covers an earlier tenure's entry; an acknowledged entry that the floor alone holds, its name gone by
  a raise; a successor that read the bases for an entry a base alone holds; a repeat answered from a fence's
  reply; a fill admitted above a raised floor and one refused below it; a base written with an entry left out;
  a deposed tenure's fold that lands late.
- **Directed runs,** `model/runs.qnt`: three of the rule, two histories of a wrong form run under the rule, and
  one for each of the fifteen wrong forms that ends in its breach. All twenty pass.
- **To run it,** with Quint 0.33.0 and the TLC of Apalache 0.62.1, the versions that
  `verification/quint/expected.json` pins:

```sh
quint verify --backend tlc --main f2a --invariant safety i-f2a.qnt
quint test --backend typescript --max-samples 1 --match '^raiseDropsBelowAndSkips$' --main ruleRuns runs.qnt
```

where `i-f2a.qnt` is one instance:

```
module f2a {
  import shardfloor(BOUND = 10, TENURES = 2, START = 1, NPAGES = 1, TOP = 2, FLOOR = true, WRONG = 0).* from "./shardfloor"
}
```

## The prototypes

Both are test-only modules over the production store client and the store's double. A case takes its fields
from one environment variable, `name=value` pairs joined by commas. With no variable set the sweeps run at a
small size in every run of the target, and a measuring case returns at once:

```sh
OEIC_SWEEP='pages=4,batch=2,commits=12,fold=3,later=6,floor=1,raise=4,lag=6' \
  cargo test -p kestrike --test storage_unit -- --exact --nocapture \
  storage::cache::coverage_next::log_tests::shard_log_kill_sweep
```

`log_tests.rs`, the head, the segments, the bases and the floor:

- `shard_log_kill_sweep` (`OEIC_SWEEP`) cuts a tenure behind each of its store requests, with three arms a
  cut: the tenure dead; deposed and going on behind the successor's start; deposed and going on between the
  successor's fence and its reads. `floor=1` switches the floor on, `raise` is the commits between raises and
  `lag` the versions a raise stays below the clock. It panics where an acknowledged entry is not in what a
  start reads by the head's word, where the successor's coverage differs from that at its fence, or where the
  stored union shrinks. `plant` names a wrong form of the table above.
- `shard_log_chain_sweep` (`OEIC_CHAIN`) is three tenures, with a cut in the first and behind each request of
  the second. `shard_log_lost_segment` (`OEIC_LOST`) loses each segment write once.
- `shard_log_move_sweep` (`OEIC_MOVE`) is the move from pages: `paged` page commits, the move, `logged` log
  commits; `build=1` is a successor of the readers' build and `build=2` one that moves.
- `log_floor_start` (`OEIC_START`), `log_floor_life` (`OEIC_LIFE`) and `shard_log_price` (`OEIC_LOG`) print
  the tables above. `form=0` of the first and the last is the page form of today, counted in the same harness.
- `shard_log_wait` (`OEIC_WAIT`) is a lane model with no store: purges arrive at a rate, and one store call
  is out at a time.

`floor_tests.rs`, a floor on one page in the present record:

- `floor_sweep` (`OEIC_FLOOR`) runs seeded histories of two to four tenures with a cut in each;
  `floor_life` one page through ten times its room; `floor_service` the table by the way a service numbers
  its versions.

What the sweeps counted, each list twice with the same lines:

| sweep | cases | runs | result |
|---|---|---|---|
| kill sweep with the floor | 12 | 2,313 | no entry lost; 1,290 starts read no base, 1,023 read every base; at a start the floor alone held 30,516 acknowledged entries |
| chain sweep with the floor | 5 | 3,544 | no entry lost; 2,477 third tenures read no base |
| move sweep | 7 | 708 | no entry lost |
| kill and chain sweeps with the floor off | 17 and 9 | 7,143 and 7,014 | the lines of the log's prototype before the floor joined it |
| plants, floor on | 15 cases of 10 forms | | each fails |
| plants of the move | 6 cases of 3 forms | | each fails |
| the page floor's sweep | 2,000 histories | 3,078 cuts | none fails; 1,999, 1,610 and 2,000 fail under its three plants |

## What is not shown

- **The form inside the owner.** No `Fencing`, no duties, no wire. The prototypes are the store side alone,
  and the model's fills stand for the owner's admission.
- **The model's bounds:** two keys, two versions, 12 requests, the steps and tenures of its table, one entry
  a commit, no merge, no saturated page, no move. Past them nothing is shown.
- **The sweeps' faults** are a tenure cut dead between two requests and one lost segment write. A lost reply
  of a head write, a throttled write and a late answer are in the model alone.
- **A store of a provider.** A create that commits where no record stands, a write on an exact version and 16
  requests of mixed keys in one call are read from `storage/store/contract.rs`. Units are counts of item
  sizes.
- **Time.** Nothing here measures a wait. The lane model's waits are virtual.
- **The cap on names.** 64 named segments of at most 8,000 entries is this prototype's choice. More names
  make a commit's head write larger and a start's reads more.
- **Version 0.** No run and no model state holds it. A stored floor should be the least version the shard
  admits, so that 0 says no floor.
- **What the owner does at a raise** with a resident or an upload at or below the new floor, and its answer
  to a put that the floor refuses.
- **The texts that change with the form:** the paragraphs "A page that fills" and "Versions" of the hosted
  guide, the page alarm, the proof inventory's rows on the coverage file, and `quint/coverage.qnt`.
