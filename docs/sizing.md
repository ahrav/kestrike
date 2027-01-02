# Sizing a zone

This page is for the person who has to say how many owners, volumes and hosts
a workload needs. The first two parts give the answer. Each part behind them
says more of one bound.

An **owner** is a program that keeps one part of your objects, a **shard**, on one
volume or one local drive, and answers for them. A PUT stores an object there and
a GET reads it. The owner writes each change into its **journal**, a region of the same
volume. From time to time it writes down the table of all its objects. That is a
**pass**, and it gives the journal its room back.

**No default build of this tree starts an owner**
([What stands behind this page](#what-stands-behind-this-page)). Size by this
page, and put no service on it yet.

## What to buy

Bring four numbers: how many objects you keep, how large they are, and how many
PUTs and how many GETs come a second. They give the count of owners. The owners
give the volumes, and both give the hosts.

1. **Choose the device.** `ebs` is an `io2` volume with Multi-Attach. Its owner
   can have a standby on a second host, which takes the shard over when the first
   is lost. `nvme` is an instance's own drive, and `hdd` is an instance's own
   rotating disk or an `st1` volume. These two take no standby. No kind takes a
   `gp3` or an `sc1` volume.
2. **Count the owners.** Ask the plan about one of them, with the command that
   [the README](../README.md) builds:

   ```sh
   kestrike-inspect plan --kind ebs --volume-bytes 68719476736 --keys-max 1817671 --object-bytes 20000
   ```

   `--volume-bytes` is the volume that you would buy, and `--keys-max` the count of
   objects that you mean to give the owner. `--object-bytes` is your largest object,
   253,888 bytes at the most. For `ebs` add the two rates of the volume as
   `--volume-iops` and `--volume-bytes-per-sec`. Where the plan refuses the count of
   objects, `--engine-bytes` admits more ([A larger owner](#a-larger-owner)).

   - **By your objects.** The line `rest` prints `held_objects`, the most that the
     owner keeps when each has the largest size, and `carried_objects`, the most
     with which it keeps up at any rate of PUTs. Divide your objects by the lesser
     of the two. Where you mostly read, divide by the first.
   - **By your PUTs.** The line `journal` prints `small_puts_a_second`, and
     `largest_puts_a_second` for objects of the largest size. Divide your PUTs a
     second by the one that fits.

   Take the larger of the two counts, and some owners more where your keys spread
   unevenly.
3. **Count the volumes.** Each owner takes a volume of its own, or on `nvme` a local
   drive of its own. A volume has to carry one command for each GET of a small
   object and up to two for each change
   ([What each owner and each standby takes](#what-each-owner-and-each-standby-takes)).
4. **Count the hosts.** Each owner and each standby takes one network interface of
   its host and one processor, and an owner on `nvme` takes five processors. The
   host keeps one of each for itself. A host takes ten owners and standbys by
   default. On `ebs` the instance type also has to pass what all its owners ask of
   their volumes.

Two answers, both counted by the plan:

- **200,000,000 objects of 20,000 bytes on `ebs`** take 111 owners. With their
  standbys those are 222 processes on 111 volumes of 64 GiB, and they take 23 hosts
  or more. Buy a type with 11 network interfaces, 11 processors and 15 volume
  attachments ([A worked example](#a-worked-example)).
- **200,000,000 objects of 1,000 bytes on `nvme`** take 35 owners on 35 drives, at
  any rate of PUTs that they take. Each plans 5,749,423 keys on 64 GiB, with an
  `engine_bytes` of 1,073,741,824. Buy 35 hosts of the type i9g.2xlarge, with one
  drive each, or 5 of the type i9g.16xlarge, with eight. By interfaces and
  processors each type of
  [the i9g table](#what-a-host-needs-for-several-owners-of-one-drive) carries one
  owner on each of its drives. The text below that table says what it leaves out.

**For many PUTs take an i9g and not an i9ge.** Over one drive an owner takes the same
PUTs a second on both, and on the i9ge each waits several times longer. That drive is
late with a write that begins or ends off a border of 8 KiB where something was
written before, and the records of a cache do so. This says nothing about GETs. It
was measured on one i9ge instance and two i9g (SHA-256 of the record's file:
`1239dd5ab15c613533b4577d36057003e69615dd7e845b405d9e79c44dd1cc23`).

## What bounds one owner

Eleven lines, in the order in which you meet them:

1. **The journal is the ceiling of an owner that takes PUTs, and not its drive.**
   Two passes have to fit its region. `kestrike-inspect plan` prints the most
   objects as `carried_objects`
   ([How many objects an owner keeps up with](#how-many-objects-an-owner-keeps-up-with)).
2. **A PUT into a full volume writes two records,** its own and that of the object
   that leaves. A full block holds 22 to 24 such PUTs, and 29 to 33 on `nvme`. The
   line `journal` counts with them
   ([What a region carries](#what-a-region-carries)).
3. **A pass gives the room back, and it takes longer the more objects there are.**
   The part that line 1 names gives its pace on each kind. Each pass prints its time
   as `began_us_ago=`.
4. **The longest region needs a large volume:** 64 GiB on `nvme` and on `ebs`, and
   4,370 GiB on `hdd`. On `ebs` it also needs 178,956,971 stated bytes a second. The
   line `layout` prints the region as `delta_blocks`. A volume keeps the region of
   its first start ([The delta region of a volume](#the-delta-region-of-a-volume)).
5. **A planned restart has 10 seconds.** A whole pass does not fit them above
   3,358,679 objects on `ebs` and on `hdd`, nor above 10,009,740 on `nvme`. A restart
   that needs one then ends `resumed-deadline`, the owner serves on, and you ask
   again ([A larger owner](#a-larger-owner)).
6. **One owner a volume.** The key `owners` lets up to 8 share a local drive, and no
   shipped program starts more than one there
   ([How many owners a local drive takes](#how-many-owners-a-local-drive-takes)).
7. **A PUT that finds the journal full is held first and refused last.** It waits
   while its client asks, until 3 ms ahead of its deadline. Then it ends with the
   status `ObjectPressure`, and the cache keeps nothing of it
   ([A put refused with status 5](client-host.md#a-put-refused-with-status-5)).
8. **No start refuses an owner past its edge.** Where an owner can seal more blocks a
   second than its region carries, its start prints one line with both rates, and the
   line `journal` has them as `blocks_a_second` and `sealed_blocks_a_second`.
9. **What to watch** in the host's report: `entries.put_refusals.journal`, the PUTs
   refused for the journal; `entries.fills_waiting`, the PUTs that wait for room now;
   `entries.holdings.free_slots` and `entries.holdings.free_units`, which fall toward
   zero where the room of removed objects comes back too late
   ([On a local NVMe device](#on-a-local-nvme-device)).
10. **This page gives no speed of your drive.** An owner gives no more than its
    volume's operations and bytes a second. Read them on a host of your own ahead of
    the purchase ([What stands behind this page](#what-stands-behind-this-page)).
11. **A rotating disk can be full in seeks while it has room in bytes.** This page
    counts bytes, and a GET of a small object at a random place of a rotating
    disk of the kind `hdd` costs a seek. A disk gives only so many of those a
    second, whatever it holds. To reckon your own, take the random reads a second
    that your disk gives and divide them by the reads that a GET needs, one for a
    small object ([What to buy](#what-to-buy), step 3). That is the most GETs a
    second of such objects that the disk gives while nothing else reads or writes
    there.

## What stands behind this page

Each figure
is the start plan's (`crates/kestrike/src/host/plan.rs`) or a constant that
the text names, but for the three shares of
[Invalidated keys](#invalidated-keys), which are counts of evenly spread
keys, and its two projections, whose rates are assumed, the two workloads
of [How many owners a rate of changes takes](#how-many-owners-a-rate-of-changes-takes),
which are assumed as well, the runs that the text names, on a simulated
device, and the provider's quota for one table. The case
`host::plan::sizing::tests::the_sizing_page_states_the_plan_s_figures` of the
test target `failover_unit` reads this page. It fails for a figure of three
digits or more that the case does not state, and for a sentence that the
case builds from the code and the page does not hold.

**What exists today: no default build of this tree starts an owner.**
`kestrike-owner` refuses every invocation with exit status 2 unless it is
built under the cfg `kestrike_lab`, which no manifest, Cargo configuration,
workflow or unit file sets
(`crates/kestrike-aws/src/bin/kestrike-owner/main.rs`). Under that cfg its
word `run` takes the bound claim of its mapped device ahead of the dataplane
(`crates/kestrike-aws/src/bin/kestrike-owner/run/mod.rs`): the claim holds the
function at the recorded address to the mark that a record of mappings format
5 states, and it is refused over a record of format 4, which states none. On
one host of the kind `ebs` an owner of a lab build answered a client's
requests this way, over first shard and volume records that a program outside
this tree had made. The takeover and
the volume replacement that this page describes run in the crate's test builds
alone, and the reconciler service observes and plans with no store write and
no mutating provider call ([the reconciler guide](agents/reconciler.md)).
[What production use still needs](agents/hosted-client.md#what-production-use-still-needs)
lists the gates. So this page sizes a zone that no program starts. The page
states no figure of a run on a device or on a host, and no throughput and no
latency of a request. Where such a run decided a rule, the text says which
form was later or whether a bound was met. It says the same of a simulated run, and
gives a figure of one only where it names the case that gives it.

**`measure-host run` destroys all data on each drive that it is given.** It writes
over the drives ahead of its measuring, so name only drives that hold nothing you
keep. With such drives, `bash scripts/tool.sh measure-host run` gives the rate of
your own host: it measures raw drives and the cache on them in pairs, and
`bash scripts/tool.sh measure-host share` judges the cache's share of the drives'
ceiling. Each prints its text when it is given no further word.

The time this page gives for a lost host is a
sum of the zone loop's constants
([When a host or a volume is lost](#when-a-host-or-a-volume-is-lost)).

An order of machines asks these first:

| What you ask | Where it stands |
| --- | --- |
| How many of your objects rest on one owner | [What one owner holds](#what-one-owner-holds) |
| How much of a volume one object takes, and in how many commands | [The commands of one record](#the-commands-of-one-record) |
| How many owners and standbys one host takes | [What each owner and each standby takes](#what-each-owner-and-each-standby-takes) |
| How many owners one local NVMe drive takes; a rotating disk takes one | [How many owners a local drive takes](#how-many-owners-a-local-drive-takes) |
| How long a shard lasts under your deletes | [Invalidated keys](#invalidated-keys) |
| What a lost host costs | [When a host or a volume is lost](#when-a-host-or-a-volume-is-lost) |
| How long a new build takes to reach every owner | [How long a deploy takes](#how-long-a-deploy-takes) |

## What one owner holds

An owner's start is planned from three keys of its configuration:
`volume_bytes`, `keys_max` and `object_bytes`. `keys_max` is the key count
the owner is sized for: the layout's entries, its delta blocks and the floor
of free slots follow from it. Maintenance evicts down to the lesser of the
slots the free-slot floor leaves and the objects that the volume's units
hold. The layout's `entries` are `keys_max`, 64 more and, above those, 68 at
1,024 keys, 260 at 4,096 and 7,016 from 112,192 keys on: one slot for each
16 of the first two, for removed objects, whose slots wait until the store
has acknowledged a certified end above their removal. Those slots and the
64 stay free, so a full cache of 4,096 keys rests 4,096 objects. A sizing
whose entry cap, volume or engine budget does not hold those slots is laid
out without them, as the most keys of the table below are and as every
volume of an earlier build is: its `entries` are `keys_max` and 64 more, and
the slots of its removals stand among them.

**One rule gives the objects that rest where the slots bind: the `entries`,
less the slots that maintenance keeps free.** Those are the slots above
`keys_max`, or where that is more, the device kind's share of `keys_max` and
64 with the slots that removals hold on top (`free_slots` in
`crates/kestrike/src/host/plan.rs`). The share is one slot in 1,024, up to
1,024, on an EBS volume. On an NVMe device and a rotating disk it is one slot
in 256, up to 4,096: 3,906 at 1,000,000 keys, where the removals of a full
journal queue of 128 blocks on `nvme` hold 4,224 slots at 33 fills a block and
those of 1,100 blocks on a rotating disk 26,400 at 24, each above the share
(`free_slot_share` in `crates/kestrike/src/storage/device/shape.rs`). A
PUT takes a free slot while the slot of
the object it evicts waits for the journal's block. On `nvme` the mark is higher
while small fills come faster than the kind's rate
([What small fills ask of a local drive](#on-a-local-nvme-device)). The start of
an owner over its mapped volume of 64 GiB, with objects of 1,000 bytes, rests:

| `keys_max` | `ebs`, no stated rate | `ebs`, 4,000,000,000 stated bytes a second | `nvme` | `hdd` |
| --- | --- | --- | --- | --- |
| 410,000 | 406,622 | 403,866 | 400,395 | 408,463 |
| 1,048,576 | 1,044,574 | 1,036,056 | 1,036,476 | 1,044,544 |
| 4,000,000 | 3,995,998 | 3,987,480 | 3,987,900 | 3,995,968 |

An owner that is sent `keys_max` objects evicts the rest, and each of those
costs a client a read of the source. The most keys of the table below leave no
slots above them, and an owner on `ebs` with no stated rate holds 10,058 slots for
removals beside the share. So an owner of 1,048,576
entries or more rests `keys_max` less 11,018 objects there.

Size `keys_max` for the smallest objects that the volume may come to hold.
A count sized for larger objects leaves the units past the last slot empty
once smaller objects arrive: the owner evicts a resident for each new key's
slot and refuses no PUT for it, so the hits that the empty units would have
served are lost. The alarm `volume-slot-bound` tells such a volume once a
tenth of its units is free
([RB-route-device](runbooks/failover/RB-route-device.md)). The key is set at the volume's first format: another
`keys_max` plans another layout, which a start refuses against the volume
record.

A fourth key, `engine_bytes`, sets the engine budget that the plan judges the
storage's memory against. A configuration that omits it plans under
268,435,456 bytes, and the table below is for that value. On `nvme` and `hdd`
the bytes of [the tables of shared tail pages](#tail-pages-that-objects-share)
come on top of it.
[A larger owner](#a-larger-owner) gives what a higher value admits and what
it costs the owner's host.

```sh
kestrike-inspect plan --volume-bytes 68719476736 --keys-max 1817671 --object-bytes 20000
```

The command builds the plan of the three values and opens no device. Its
line `rest` gives two counts of objects: what the owner holds
(`held_objects`), the most objects that rest, each counted at
`placed_bytes`, and what it carries while PUTs go on (`carried_objects`,
[How many objects an owner keeps up with](#how-many-objects-an-owner-keeps-up-with)).
It gives as
`fills_a_second` the fills a second whose removals the
free slots of a full table hold for 132 ms
([What small fills ask of a local drive](#on-a-local-nvme-device)). That is a bound by
the free slots alone, and no rate that the owner carries: the journal of a large table
often carries fewer, and the line `journal` says how many
(`small_puts_a_second`). Take the lesser of the two. Its line `engine` gives the engine
charge beside its budget, and its line `layout` the `units`, `slots`,
`slot_units` and `entries` of the volume record's layout with its delta
blocks. Its line `journal` gives the blocks a second of the journal that two
passes over these keys leave room for, the most that the owner seals, and the
PUTs a second that the lesser of the two carries. For a sizing that the plan refuses it prints the plan's refusal and
exits 1. It holds every other key of an owner's configuration at the values
of an owner of one client, so its exit status 0 judges the three values
alone. Without `--kind` its plan is of a volume of kind `ebs`. For each kind the
line `rest` gives the objects that an owner's first start over the new volume leaves
at rest by the marks with which it begins. On `nvme` the mark of free slots moves:
small fills that take more slots in 132 ms than it keeps raise it, and fewer
objects then rest. At 956,874 keys on 24 GiB with objects of 1,000 bytes a start
begins with a mark of 18,822 slots and rests 945,132 objects. At 250,000 fills a
second it keeps 33,000 slots free and rests 14,178 fewer, 1.5 in 100
([What small fills ask of a local drive](#on-a-local-nvme-device)). The mark falls
back once the fills slow down, and the objects that left return only as clients
put them again. An owner's start plans on the kind that its host's mappings file records
(`Plan::of` in `crates/kestrike/src/host/plan.rs`), whose command table and
queue pairs are that kind's, so for an owner of kind `nvme` or `hdd` give
`--kind` with that word: the command then prints the figures of a start on
that kind, and refuses the volume's two rates, which such a start refuses as
well. For kind `hdd` a last line `queue` gives the most writes that the owner
holds open (`open_writes`), and that count on a host whose EBS controller gives
a queue pair 64 entries (`open_writes_at_64_entries`). With `--config FILE` in the place of the
values, the command reads an owner's configuration and the mappings file of its
state directory, plans as that owner's start does, and prints one line: the
bounds that the plan asks of the volume (`shape=`), the kind, the checking
threads, the bytes that the tables of shared tail pages lack
(`tails_lack_bytes=`) and, for kind `hdd`, `open_writes_at_64_entries=`. For a file
of several owners add `--owner K`, the number in the name of its directory
`owner.<k>`: the line is then the plan of that owner's range and ends in the
range's name and its bytes of the device. Without
`--layout` the plan is over a new volume or a new range. With it the plan is held to the
layout that the option states, and to no other record of a volume that stands. It shows
no fit with the host either way. An owner alone on
its device prints the bounds it runs under the same names once it is open. They are lower where its driver keeps fewer commands than the plan asks.
The kind is its operator's statement of
the device, and an owner reads no volume type: `ebs` states an `io2` volume
with Multi-Attach, `nvme` an instance drive, and `hdd` the instance's own
rotating disk or, of the provider's volume types, an `st1` volume alone. A
`gp3` volume is stated under no kind, and never as `hdd`: under each kind a
tenure writes its journal's units and its checkpoint slots a second time
behind its own completions ([How a tenure ends](#how-a-tenure-ends)), and no
run on a `gp3` volume stands behind that (the row COMPLETED-LANDS-NO-LATER
of [the storage assumptions](storage-assumptions.md)). An `sc1` volume is
stated under no kind either: none was attached in any run, and the run
behind a second use on a provider's HDD volume read an `st1` volume. The volume's type is
read from the provider, as step 1 of
[RB-bind-volume](runbooks/failover/RB-bind-volume.md) reads it; no field of
a controller's Identify data is recorded that tells the types apart.
With `--engine-bytes <n>` the command plans under that engine budget
in place of the absent key's, and prints the value on its first line. Its line
`budgets` gives the start's allowance, the capture's headroom and their sum
with the engine budget. With `--volume-iops <n>` and
`--volume-bytes-per-sec <n>`, both or neither, it plans an owner whose file
states those two rates ([Under a stated rate](#under-a-stated-rate)), and its
line `arena` gives the huge pages that the owner's arena maps, their size and
their bytes.

For an `ebs` owner whose file states its volume's two rates, give both:
`--volume-iops <n>` and `--volume-bytes-per-sec <n>`. The line `layout` then
holds the delta region that the owner's start gives a new volume
([The delta region of a volume](#the-delta-region-of-a-volume)), and the lines
`budgets`, `rest` and `journal` follow the rates. On 64 GiB, 600,000 keys of
1,024 bytes take 16,387 delta blocks with no rate stated and 262,147 at
256,000 operations and 4,000,000,000 bytes a second. The command refuses one
rate without the other and exits 2.

The table gives, for a volume size, the largest `keys_max` that the plan
admits and, at that count, the most objects that rest for four values of
`object_bytes`. One key more is refused at the engine budget. The counts
are those of an owner's first start over a new volume of the kind `ebs` with no
stated rate, and `kestrike-inspect plan` prints them. That owner holds 4 large
puts, and in the rows from 16 GiB on 26 small ones beside them. One object more
costs a resident. A workload's objects over such a count, rounded up, are the
least number of its owners: the fullest shard has to fit its owner as well
([How many owners a rate of changes takes](#how-many-owners-a-rate-of-changes-takes)).
Each row is of a new volume, whose delta region follows
its keys: at these counts a volume of 16 GiB to 256 GiB lays out 65,539 delta
blocks, and one of 4 GiB or of 1 TiB 16,387.

`object_bytes` is the largest body an owner takes, and no mean of the
bodies. Each count of objects is for objects that are all of that size. An
object of that size takes 2, 5, 17 and 63 units of 4,096 bytes in the four
columns. A smaller object takes fewer units, so more of them rest, up to
the slots the floor leaves. Each count is the rule's upper bound, which a fresh
volume reaches: free space in separate runs holds fewer, and no volume was
filled for this page.

Set `object_bytes` to the largest body that arrives and no higher. The owner
keeps one free run, of the longest object that stood at its load or that a
PUT found no run for, and makes it by evicting the residents of one window,
first beside its longest free run. A volume of the kind `hdd` takes its
victims in the order of place, and while all but a thirty-second of it is
full those victims make the run.

On a fast volume of the kind `ebs` the setting also decides how many small
puts the clients hold open. Where the file states 172,856 operations and
1,416,036,352 bytes a second or more, they hold at most 128 in all with an
`object_bytes` of 8,128 or less and at most 64 with a larger one, whatever size the
bodies then have ([Under a stated rate](#under-a-stated-rate)). On a simulated
volume of 256,000 operations a second the first count published more puts of
1,000 bytes a second than the second, with 1, 2, 4 and 16 clients.

A put that finds no free run for its object waits for one, 60 ms at the
most, and each of the owner's puts, 4 on `ebs`, may wait at once. A client's waiting
puts hold places of that client's own share, so they refuse no put of
another client. Once the first put that waits has waited 30 ms, no put
behind it takes a free run until it has its run or ends, so a put behind it
can end at its own 60 ms; while the owner finds no object to evict for the
run, the puts behind it take free runs again. Where the pool's window makes
the run, it reads the slots that start in one stretch of the volume, at most
512 a turn, whatever the count of the slots: a plan with the most keys has
1,835,008. A put that has no run inside its 60 ms ends `StoragePressure`. The
writes of the evicted objects come on top.

<!-- figures: input -->
Maintenance runs once in each turn of the owner, and a turn's call takes at
most 4 times the storage's least work on `nvme` and on `ebs` and 6 times on
`hdd`. On `nvme` a call takes that most only under need: while the volume's
free slots stand under one part in 2 of their mark or its free units under
one part in 2 of theirs, behind a call whose hand ended on marked objects
with no victim, or while a put waits for room. A call of a volume with room
takes the least, and on `ebs` and on `hdd` every call takes the most. A call
with nothing to do spends nothing. The most matters where
readers come back to most of what is stored. A get marks the object it
reads. The eviction hand clears a mark and passes on, so an object that was
read since the hand's last round stays for one more round, and the hand
evicts nothing while it crosses a run of marked objects. That holds until the
volume lacks more than one part in 8 of its free-slot or its low-unit mark,
with the evictions in flight counted as done: the hand then takes the 64th
marked object in a row, and each 64th behind it until the volume lacks one
part in 8 or less. On `hdd` the hand takes objects in the order of place and
reads no mark. Simulated cases hold the most to a full owner whose every
object was read: on `nvme` one of 1,000,000 objects and one of 1,780,000 make room
for 4 puts a turn with none that waits, and on `hdd` one of 1,000,000 makes room
for 34 fills in ten turns of 100 microseconds (`host::plan::tests`). At the
storage's least work a turn a put there waits past its 60 ms. A put of one unit that finds no
slot in such a stop ends `StoragePressure` at its start and stores nothing.

A lookup costs more the more objects the owner holds, since its tables outgrow
the processor's caches. Tables in pages of 2 MiB shorten it, and by more over
tens of millions of objects than under a million. The start's line
`bytes in 2 MiB pages:` says whether an owner has them.

### How many objects an owner keeps up with

A checkpoint pass writes the whole table of the owner's objects. It gives back
the journal's blocks that were written ahead of its begin, and no others, so the
journal's region has to hold the blocks of two passes. An owner keeps up with its
PUTs while

**the blocks a second of its journal × the seconds of one of its passes ≤ half of
its delta blocks.**

`kestrike-inspect plan` does this sum, and an owner's start does it by the same
rule. On the line `rest`, `carried_objects` is the most objects for which it holds
at the most blocks a second that the owner seals. For a new volume that is over
the region that it lays out for so many keys, and with `--layout` over the
recorded one. On the line `journal`, `blocks_a_second` is the most blocks for the
`keys_max` that you gave, and `sealed_blocks_a_second` the most that the owner
seals.

- **Half of the delta blocks.** The line `layout` gives them as `delta_blocks`.
  The longest region of a new volume is 262,147 blocks, and half of it 131,073. A volume keeps the
  region of its first start
  ([The delta region of a volume](#the-delta-region-of-a-volume)).
- **Blocks a second.** A PUT's publication, an invalidation, an eviction and an
  expiry are each a change. Where changes come fast they fill the blocks: a full
  one holds 22 to 24 PUTs that each evict an object, and 29 to 33 on `nvme`. A PUT
  that evicts nothing writes one record of the two and takes less. Where changes
  come slowly, a block goes out once its oldest record has the age of the kind:
  two milliseconds on `ebs`, 250 microseconds on `nvme`, and on `hdd` the poll
  behind its first record. Such a block carries one to five records, so the blocks
  a second fall less than the PUTs do.
- **Seconds of a pass.** A pass writes and reads back one unit for each 41 objects
  at the pace of the kind. It is longer by its work beside the units, for which the
  plan counts 840 nanoseconds an object, and 4,250 on `nvme`. The plan counts the
  units at the pace of a pressed pass, on `ebs` at the upper of its two, on `nvme`
  at less than that, and on `hdd` at 64 MiB a second at every length.

| Kind | A unit while the journal presses the pass | A unit of any other pass | What makes a pressed pass faster |
| --- | --- | --- | --- |
| `nvme` | each 15,360 nanoseconds, 533 MB a second | each 40,960 nanoseconds | nothing |
| `ebs` | at 128 MiB a second once the journal has less than half of its region left, and at 256 once it has less than a quarter left or at most the blocks that a paced pass lets in. Where the volume states its bytes a second, the upper pace is an eighth of them if that is more, and the lower one half of the upper | each 122,071 nanoseconds, 64 MiB a second | a volume that states more bytes a second |
| `hdd` | each 122,071 nanoseconds, 64 MiB a second, on a volume of up to 9,309 GiB, and faster with the length from there on, at 88 MiB a second from 12,800 GiB on | each 3,906,250 nanoseconds, 2 MiB a second | a longer volume, from 9,310 GiB on |

Once an owner on
`nvme` or `ebs` has published a checkpoint and while changes go on, the journal's
room asks the next pass when half of the region is left, 131,073 blocks of a
region of 262,147, where no pass runs. Another trigger can come first under a steady
load as well, and its pass begins with more room or with less: the capture
ceiling of 60 seconds asks one over more than a quarter of the region, a pass that
lets in more than the half can be due earlier, and a roll or a restart asks one
when it comes ([How a tenure ends](#how-a-tenure-ends)). A start with no
checkpoint owes its first pass at once. On a local drive an owner alone took
uploads of 1,000 bytes as fast as it could, each of which evicted one object, over
15.1 million slots: each pass ended while the region had room, and no upload was sent again.
Where a pass outlasts that half PUTs wait for room. In simulation that comes with more
slots, and with a longer walk of them.

**On `nvme` the count is a careful one.** The start of an owner of 15.1
million slots prints 1,828 blocks a second. The plan's rule reckons a pass there
at 400 MB a second and 4,250 nanoseconds a slot. Passes measured since take less. So
both programs name less than such an owner carries, and the count is no reason alone
to take more owners.

Over many more objects the edge is real. On a local drive full of small objects one
pass can take longer than half of the region lasts while PUTs come fast. PUTs then
wait for room for a part of each pass, as the next paragraph tells, and the owner
takes fewer a second than `small_puts_a_second` says. Before you fill a drive with
small objects and go on writing fast, plan by `carried_objects`, or play your own
rate on a full drive.

**What an owner past its edge shows.** Its passes follow each other with no rest
between them, and for a part of each the journal has no room. A PUT that comes then
is held first. It waits for the room that a pass gives back, while its client asks,
until 3 ms ahead of its own deadline, with none of its bytes sent but those ahead of
READY. Where no room comes it is refused with the status `ObjectPressure`. Nothing
acknowledged is lost, and the caller sends it again. Other shortages of an owner
give that status as well
([A put refused with status 5](client-host.md#a-put-refused-with-status-5)). The
host's report counts the refusals for the journal by themselves, as
`entries.put_refusals.journal`. Once a pass has ended and given its blocks back,
PUTs go on.

Each checkpoint pass ends with a line `kestrike-owner: run: pass:` on the owner's
standard error. Its `began_us_ago=` is the pass's time, and its `head=` less the
`cut=` of the published pass ahead of it counts the blocks that the region had to
hold ([RB-activation](runbooks/failover/RB-activation.md)).

**What helps an owner past its edge:**

- **Fewer objects.** Lower its `keys_max` to `carried_objects` or less.
- **More owners.** Each has a region of its own, and takes its part of the objects
  and of the PUTs.
- **Fewer PUTs a second.** Hold the journal's blocks to the lesser of
  `blocks_a_second` and `sealed_blocks_a_second`. At a moderate rate the blocks run
  out at fewer PUTs than `small_puts_a_second` says, since that count takes each
  block full.
- **A longer region,** where the volume holds a shorter one than a new volume takes
  now.
- **On `ebs`, more stated bytes a second, and on `hdd` a longer volume,** from 9,310 GiB
  on. On `nvme` nothing makes a pressed pass faster.

Fewer objects, more owners and a longer region each take a new volume, which starts
cold.

### What a full volume keeps

An owner on `hdd` that starts on an empty disk can stay in a worse state than
one whose volume was filled in the order its keys were first written. The
case is a list of the newest keys that holds more than half as many objects
as the volume keeps, whose readers store a missed key again. On the volume
filled in order the hand reaches a key once it has left the list, and the
readers miss none for as long as the volume holds more objects than the list
has keys. The count of objects moves with their sizes, so keep the list short of
the least count. On the empty volume the
keys are stored in the order they are asked, and the hand takes each again
while it is still asked. In simulation a part of the gets then went to the origin
for as long as the readers stayed, and a reader with few gets on the older half of
the list came back by itself. The state ends where the clients
store no missed key again for one round of the hand, which is as many new
keys as the volume keeps objects; half a round does not end it. Under readers of a
fixed set of keys the same pause costs gets and ends nothing. No case of this
repository holds this, and no figure of it stands here.

A full volume on `nvme` or `ebs` first gives up an object that is older than its
gets, where a filling of the volume brings 262,144 gets or more. An object's age
is the count of puts since its own, and one get in 1,024 finds an object older
than the age that the volume keeps. In simulation gets of the newest objects then
found them all while the list was shorter than the objects at rest, where a volume
that goes by the marks alone missed some of them. A list as long as the volume's
objects missed under both.

How long a list the volume keeps hangs on its size, since the count of the
objects at rest moves with their sizes: the list and a 64th of it have to stay
under the least count. A longer list goes over by
itself, and a part of the gets then misses for as long as the list is read. The
state ends where missed objects are not put again for one filling. Which share of
the volume a list of your sizes may hold is not known here.

With fewer gets the volume goes by the marks alone. In simulation the age kept a
list that the marks alone lost at 5 gets a put, and at 3 gets a put the two read
alike. A volume that had run without the age, and so had lost and stored again
objects of the list, held a shorter list again behind one filling.

A warm start orders the objects by the clock readings of their puts, so a restart
or a kill keeps this. In simulation such a start missed next to none of the gets of
the list behind the restart, and a start that left the objects in no such order
missed more, for as long as it ran where the list was long.

A restart keeps less of the gets. It keeps an object's mark as the tenure's last
checkpoint pass met it, and a get behind that pass leaves nothing that the next
owner reads. The eviction of a full volume also begins again at the oldest object.
So behind each restart, a planned one as well, a full owner on `nvme` or `ebs`
can evict objects that readers came back to, and their next gets miss. A planned
restart loses no object by itself where the host's clock read trusted at the
object's put, and the order that the gets had made returns as they come again. Plan
for more misses at each owner behind a roll of a zone.

An object that was put while the clock read untrusted is served as any other until the
tenure ends, and the next start leaves it out. On a host that never ran a clock daemon
that is every object, so each start there begins with none. A start with no trusted
clock over a volume that holds one object put under a trusted one is held until the
clock reads trusted, and then keeps the objects that were put under a trusted one. The
owner counts the puts under an untrusted clock in `entries.absent_pairs` of its report,
and step 12 of [the activation runbook](runbooks/failover/RB-activation.md) holds a
host back until its clock reads trusted.

Inside a group of puts of about one age, one in a thousand of the objects at
rest, a warm start orders the objects by their places on the volume. What the
volume then gives up adjoins, and small puts that take the units share write
commands. In simulation a put behind a warm start took fewer write commands so than
with each group in the order of its slots, on `ebs` and on `nvme`.

Gets that come back to more than nine tenths of a full volume's objects lose
some of them to eviction, but for the newest objects above. Size a volume so that
what is read again and again stays below nine tenths of its objects.

### The most keys of each volume size

| Volume | Most `keys_max` | 4,096 | 20,000 | 65,536 | 253,888 |
| --- | --- | --- | --- | --- | --- |
| 4 GiB | 1,834,944 | 399,144 | 159,348 | 46,858 | 12,569 |
| 16 GiB | 1,831,881 | 1,820,863 | 756,276 | 222,353 | 59,916 |
| 20 GiB | 1,830,688 | 1,819,670 | 966,014 | 284,041 | 76,562 |
| 64 GiB | 1,817,671 | 1,806,653 | 1,806,653 | 962,606 | 259,667 |
| 256 GiB | 1,760,939 | 1,749,921 | 1,749,921 | 1,749,921 | 1,058,670 |
| 1 TiB | 1,533,878 | 1,522,860 | 1,522,860 | 1,522,860 | 1,522,860 |

- **Under the absent `engine_bytes` the plan admits a `keys_max` under two
  million, and a lower one on a larger volume.** The storage's memory, with
  its index, is charged to the engine budget, which is 268,435,456 bytes
  where the configuration omits the key, and the bytes of the tables of
  shared tail pages on `nvme` and `hdd` beside them. The charge grows
  with the keys and with the volume's units, so a larger volume leaves room
  for fewer keys.
- **On `ebs` and `nvme` an owner keeps the last bytes of some records in
  memory.** A record is a header, the metadata and the body, so a body of a
  whole number of 4,096-byte units ends a few bytes past a unit. Where a
  record's last unit holds 176 bytes or fewer on `ebs`, or 128 on `nvme`, the
  owner keeps those bytes and a hit reads the units ahead of them. On `ebs`,
  with 48 bytes of metadata, these are the bodies of 4,096 to 28,672 bytes.
  The plan gives a place to each object slot, from the lowest, as far as the
  engine budget reaches behind every other charge. A slot with no place serves
  the same hits and reads one more block. At 978,469 keys of 241,011 bytes on
  64 GiB the absent `engine_bytes` gives 572,842 of 985,549 slots a place of
  184 bytes, and an `engine_bytes` of 344,373,448 gives each slot one. The
  line `engine` of the command prints the count as `kept_places`, and its
  `charge_bytes` stands ahead of them. A start keeps no place from the tenure
  before: the first hit of such an object reads its last block and fills its
  place. Where gets fall evenly on the objects, half of the places are full
  behind 0.7 gets an object, nine tenths behind 2.3 and 99 in 100 behind 4.6.
- **A larger volume holds no more objects once the keys bind.** In the column
  of 20,000 bytes the units bind on 4 GiB, on 16 GiB and on 20 GiB. From
  64 GiB on the count is `keys_max` less 11,018, and the rest of the volume
  stays empty.
- **A plan holds the keys to no rate of the journal.** An `engine_bytes` above
  the absent one admits more keys, and an owner of that many can lie past the
  edge at which its passes still give the journal room at the kind's rate. At
  20,000,000 keys that edge is some 1,400 blocks a second on `nvme`, where the
  plan counts 4,800 for a drive at its rate. No start refuses such a plan, and
  past its edge the owner holds PUTs back under load and refuses some. Hold the
  objects of an owner
  against `carried_objects`, which `kestrike-inspect plan` prints beside what
  the owner holds
  ([How many objects an owner keeps up with](#how-many-objects-an-owner-keeps-up-with)).
- **The plan holds units free for the objects an owner removes.** The units
  of an evicted or invalidated object return once the journal block that
  holds its REMOVE record is durable and lies below the end that the record
  store has acknowledged, and until then they count against the
  retired allowance, at which every fill is refused. The allowance is the
  units of 8 objects of the largest size and one unit, or one payload unit in
  128 where that is more, up to the units of 110 such objects and one unit:
  two journal blocks hold the REMOVE records of 110 objects. Where the
  largest object is 253,888 bytes the allowance reaches that value from
  887,168 payload units on. Above the allowance the plan holds units for what the
  volume removes in 172 ms. On `ebs` with no rate stated those are 167,968 units, and
  at most one part in 16 of the payload. The low-unit mark holds
  both free, so
  the counts of the table where the units bind are lower by it. Both stand
  whole in the column of 253,888 bytes from 16 GiB on, where the mark is 175,256
  units, of which 6,931 are the allowance and 167,968 the units of the rate, so its
  larger part is held for removed objects and not for a free run. A plan of 1,024
  keys on 1 TiB holds no small put, and its mark is 175,152. On `nvme` the allowance
  counts two journal blocks of up to 159 removed objects each, so there it
  goes up to 20,035 units, 82 MB, from 2,564,480 payload units on.
- **Each kind keeps a room of its own for removals,** and a volume that states
  its bytes a second keeps more where they ask it. At 1,831,821 keys on 16 GiB with objects of
  1,000 bytes 1,820,803 rest on `ebs` with no stated rate, 1,812,705 on
  `nvme` and 1,820,773 on `hdd`. So count the owners of a workload by the plan of
  its volumes, with `--kind` and the rates that the owners' files state. Where this
  page names a plan that maps no device, that plan has the layout, the budgets, the
  arena and the counts of requests of a start, and keeps less room for removals
  where the start's own room fits the volume. Where it does not fit, the start goes
  without one and can rest more: 5 objects of 253,888 bytes beside 2, at 1,024 keys on
  43,532,288 bytes with 64,000 operations and 4,194,304,000 bytes a second stated.
- **A volume as large as a drive plans.** The warm load's guard holds one
  bit for each object slot and each unit of 4 KiB, and the start's
  allowance counts it in the recovery's input bytes and in the slot's
  decode. A drive of 5,624,999,997,440 bytes, the whole units of 5,625 GB,
  plans at 1,024 keys with a guard of 171,661,008 bytes and an engine
  charge of 196,410,736 bytes. Under the absent `engine_bytes` a volume of
  7,690,390,585,344 bytes plans at 1,024 keys, and one of 4,096 bytes more
  is refused at the engine budget. On that drive the absent key admits
  458,688 keys of 1,024 bytes, and the start's allowance there passes
  1,073,741,824 bytes. On `hdd` the largest volume that plans at 1,024 keys under
  the absent key is 7,690,273,144,832 bytes. The storage places at most
  137,438,953,472 units in a volume.
- **The largest object an owner stores is 253,952 bytes, metadata and body
  together,** which is one extent's payload. An `object_bytes` of 253,888
  leaves room for the 64 bytes of the metadata cap. The plan refuses a
  larger `object_bytes`, and its refusal names the limit. The command prints
  the size the storage places as `placed_bytes`. The owner refuses a larger body
  as too large and stores nothing of it, so a piece of 256,000 or of 262,144
  bytes does not fit. A service with such pieces leaves them at its origin, or it
  cuts each into parts under keys of their own. Each part then takes a slot, its
  units and a request, and the service puts the piece together.
- **A volume is full by its slots as well as by its bytes.** Each object
  that rests takes one object slot and the units of its bytes, and the owner
  evicts down to the lesser of the two. Size a volume by both: `keys_max` for the
  count of its objects and `volume_bytes` for their bytes. A volume sized by
  its bytes alone runs out of slots where its objects are smaller than that
  sizing took them to be, and the units past the last slot stay empty. The
  host report shows such a volume: `entries.holdings` states its members,
  its free slots and its free units, and the alarm `volume-slot-bound` tells
  one whose free slots stand at their floor while a tenth or more of its
  units is free ([RB-route-device](runbooks/failover/RB-route-device.md)).
  Its next format takes a larger `keys_max`. A
  restart reads by the slots as well, in both of its parts: the checkpoint
  grows with the objects that rest and the delta blocks with `keys_max`, up to
  16,387, 65,539 or 262,147 by the volume's kind, bytes and rate
  ([The delta region of a volume](#the-delta-region-of-a-volume)).

A workload of more objects than one owner rests under that budget takes a
larger `engine_bytes` or more owners, whatever the volume size. Neither
lifts the largest object.

On local NVMe drives those two ways buy two zones of different size:
200,000,000 objects of 1,000 bytes take 111 owners of 1,831,821 keys on 111
drives, with 555 CPUs and 402 GB of memory for their starts, or 21 owners of
10,004,096 keys on 21 drives, with 105 CPUs and 259 GB. The first owner lays
out a volume of 16 GiB, and the second one of 64 GiB under an `engine_bytes`
of 1,557,237,088. No device has run an owner of 10,004,096 keys. On a
simulated drive one filled, served 20,000 gets a second and published 1,000
changes a second beside them. A restart request that ran a pass of its own
ended `resumed-deadline` there: its 10,011,176 entries stand above the count
that [A larger owner](#a-larger-owner) gives for such a request.

Both counts are of what the owners hold. Where they take PUTs at any rate, divide the
objects by `carried_objects` ([What to buy](#what-to-buy)).

## Tail pages that objects share

**An owner on `nvme` or `hdd` holds the tables that read shared tail pages,
and no owner writes such a page.** An owner on `ebs` holds no table. Every
figure of this page counts whole units for each object. An owner with the
tables serves the pages that a later build left on a volume
([the forms of a shared page](runbooks/failover/RB-rollback.md#the-forms-of-a-shared-page)).
This part says what such a page holds, what it costs and when its room comes
back.

A tail page is one unit of 4,096 bytes with a row for each of up to 64
objects. An object whose record ends 1 to 128 bytes behind its last whole
unit can keep those bytes in a row, where it has at most 15 whole units. So
a body of 4,096 bytes whose header and metadata fit in 128 takes one unit
and a row in the place of two units. The tables take 8 bytes a slot and one
byte a unit of the engine budget, for at most 64 units a slot. A warm start
needs more for them while it loads. Where `engine_bytes` has no room for that,
the plan leaves the tables out, and `kestrike-inspect plan` prints the bytes
it lacks at `tails_lack_bytes`. A configuration that omits
`engine_bytes` gets the tables on top of the 268,435,456 bytes, so they take no
room from anything else. A stated `engine_bytes` is the whole limit, and the
tables come out of it ahead of the places in memory for the last bytes of each
object. At 978,469 keys of 4,096 bytes on 64 GiB an owner on `nvme` with the
absent key keeps a place for 775,474 of 985,549 slots. A stated 268,435,456
gives 596,755 slots one, and a stated 321,311,320 gives each slot one.

- **The page's room comes back with its last object.** An object that leaves
  gives its own units back once its removal is certified. The page stays
  taken until every object on it has left that way, and nothing moves an
  object to another page. After many removals a page can hold one object.
  That object then takes no more units than it takes without the form. So a
  full volume whose every page holds one object of 4,096 bytes loses half of
  its units to such pages, holds as many objects as without the form, and
  gets each page's unit back with the removal of its last object.
- **A page whose write failed is held** as each extent of a failed write is
  ([RB-route-device](runbooks/failover/RB-route-device.md), the row
  `holds-refused`). Where the hold set refuses it, its unit stays taken and
  the owner takes no more fills.
- **Behind a warm start some pages wait.** The start leaves some objects
  out, an expired one among them. The page of such an object stays taken at
  least until the store has acknowledged the new tenure's first Publish.
- **A start whose plan left the tables out refuses a volume whose objects
  have rows.** A file with more keys or a smaller `engine_bytes` than the one
  before it can end there. The start ends `OpenReason::SharedPages` with the
  bytes that lack, ahead of any object, and keeps the checkpoint
  ([what ends it](runbooks/failover/RB-blocker.md#a-plan-with-no-room-for-the-tables-of-shared-pages)).
  A volume with no such object opens under the new file. A planned restart
  asks ahead of its drain. It is refused there while an object of the volume
  has a row, and the owner serves on.
- **An owner on `ebs` leaves such objects out.** It opens warm with every
  other object, counts the ones it leaves out at `omitted-places` in its
  recovery line, and takes no fill until its first Publish.

The rest of this part is for a maintainer of
`crates/kestrike/src/storage/tail_page.rs`. The entry of 2026-12-29 in
[the decisions](DECISIONS.md) that opens "The unit of a shared tail page
belongs to every object with a row in it" gives the reasons.

- **The holds.** `open_tail_unit` takes a unit for a page of 1 to 64 rows. It
  counts one hold for the writer and one for each row. It refuses what a
  fill's claim of one unit refuses, and ends `PayloadFull` also where each
  free unit lies at or past `TailUnits::bound`. An object that joins takes
  its row's hold over, and leaves it in the hold of the pool gate that
  returns its extent. `settle_tail_unit` runs once, under that gate, when
  the page's write has ended. The writer's hold leaves there with the holds
  of the rows that no object joined. Where the write failed and the record
  of failed writes is full, the writer's hold stays, and the unit with it. A
  unit from which more holds leave than it counts panics.
- **The writers of a count.** Eight units share one word. `adopt` adds a hold
  by an atomic update, since the workers of an install call it side by side.
  Every other writer rewrites the word whole and holds the pool gate.
  `adopt` refuses an object past the 64th of a page, and the load ends
  refused `Overlap` with the cause `Saved`.
- **The units a load left out.** `ReadPlaces` keeps the unit that a
  checkpoint row names in one word a slot. It keeps those of the journal's
  records in a list by slot, incarnation and session, since an object of a
  later tenure can carry the slot and the incarnation of one that an earlier
  load left out. The replay hands it each INSERT that it read whole and that
  no record it read excludes. A unit that was read and not installed gets a
  mark, and a marked unit with no hold stays taken until
  `TailUnits::confirm`. Its caller has read the store's acknowledgment of a
  Publish of its own tenure. Such a Publish cuts at or above the start of
  the tenure's own suffix, so the record names no earlier suffix that could
  bring the object back. The slot service then clears the marks and returns
  each unit with no hold. It pays one visit for a cache line of counts and
  stops ahead of a step that its budget does not hold.
- **The order of a warm load's checks.** `convert` in
  `crates/kestrike/src/storage/volume/warm.rs` first refuses `Bounds`: for
  an extent or a slot outside the storage's geometry, for a chunk or a place
  in it that 32 bits cannot name, and for a tail field that is 4,096 or lies
  more than 128 above it. The field of an object with a row is 4,096 plus
  the bytes in its row. It then leaves out an entry with the absent pair, one
  that the coverage covers and an expired one. It then refuses
  `Unrestorable` for an entry it cannot restore, and last it leaves out an
  object whose page it does not know.

## A larger owner

`engine_bytes` lifts the first ceiling. A sizing plans where its engine
charge fits the key's value, and the plan then sizes two further budgets
from the layout's entries:

- **The start's allowance** is the larger of 1,073,741,824 bytes and a warm
  start's charges: the storage's estimate of the checkpoint slot's decode
  and of the replay of a full delta region in four suffixes, 136 bytes an
  entry for the warm attach, the recovery's input bytes twice, the capture
  policy's side list, the arena's backing, the pool's lists of slots by
  place, 4,096 bytes for each block of the journal's queue, a fifth of
  1,073,741,824 bytes for the shard's coverage, and a thirty-second of that
  sum. The queue is 8 blocks on an EBS volume and 32 where both of its
  rates are stated and its delta region holds its row, 256 on a rotating disk whose
  delta region holds 1,024 blocks or more and 1,100 where it holds its row,
  and 128 on an NVMe device whose delta region holds its row
  (`suffix_queue` in `crates/kestrike/src/storage/device/shape.rs`). The
  lists take 8 bytes an entry
  and 4 bytes for each 256 payload units, and the volume's attach allocates
  them. A warm load of a volume of the kind `hdd` reads the order of
  its eviction list from these lists, 262,144 members a tick, and asks no
  further memory for that order. The recovery's input bytes hold the warm load's guard, so this
  budget follows the volume's units as well.
- **The capture's headroom** is the larger of 1,073,741,824 bytes and a
  pass's charges: 88 bytes an entry for its copy of the cut, 4,105 bytes for
  each unit of the checkpoint slot, and a thirty-second of that sum.

A full delta region in four suffixes is 340,216,716 bytes of a warm start's
charges at 1,000,000 keys, and the coverage's share 214,748,364. An earlier build charged a
start the records of 1,027 blocks a suffix and no coverage, and its
allowance stood at 1,073,741,824 bytes for every sizing the absent
`engine_bytes` admits.
On a volume of 64 GiB with objects of 1,024 bytes the allowance is
1,073,741,824 bytes at 4,096 keys and at 1,000,000, and 2,085,548,423 at
1,817,671, the most keys the absent `engine_bytes` admits there. An owner of
1,000,000 keys or fewer that states no rate asks what it asked under the
earlier charge. The command can print an allowance some bytes under this page's figure.

The replay of the suffixes applies each removal as it reads the removal's
block and keeps no block behind it, so its memory follows the objects. A
replay is charged for what the records of its blocks can leave standing:
56 bytes for a removal that names an entry of the checkpoint, at most one for
each of its entries, 262,144 extents of 48 bytes for publications of more
extents than one, then 300 bytes for a publication of one extent that can
live, at most one a slot, 212 for a publication past the slots that no
removal names, at most the slots again for each suffix behind the first, and
80 more for a removal that states a whole identity. It counts them in that
order as far as the blocks' payload holds them, 8 bytes of it a removal and
an extent, 65 a publication and 49 more a whole identity, and adds 192 bytes
a block and 13,937,920 bytes. A publication past the slots stands where a
takeover's load left an expired entry out: the next tenure fills that slot
again and writes no removal. A removal that names its entry by allocation and
session alone takes 8 to 17 bytes of the payload and is charged at 56: it
holds 56 bytes until the replay ends and 20 from then on, so each log of such
removals that an owner can write stays below the same count. A suffix whose standing records pass that count
is no owner's, and the start refuses it `Entries` with the cause `Limit`.

The start's allowance on 64 GiB with objects of 1,024 bytes under an
`engine_bytes` of 1,073,741,824, and the replay's part of it for the region
of each length:

| `keys_max` | `ebs` | `nvme` | `hdd` | 16,387 blocks | 65,539 blocks | 262,147 blocks |
| --- | --- | --- | --- | --- | --- | --- |
| 480,000 | 1,073,741,824 | 1,236,685,250 | 1,218,803,969 | 292,976,180 | 561,254,080 | 599,002,816 |
| 1,834,944 | 2,104,042,470 | 3,574,502,648 | 2,294,694,259 | 356,144,980 | 1,100,209,924 | 2,051,502,784 |

Each cell is of a new volume. The `ebs` column is of the first region at
480,000 keys and of the second at 1,834,944, the `nvme` column is of the third
and the `hdd` column of the second.

An owner's process allocates a pass's memory and writes each page of it ahead
of its read of its role, and a tenure keeps it from pass to pass: the copy in
chunks of 65,536 bytes, which hold 744 entries each and take 24 bytes of a
list, and 88 bytes an entry for the side list. The headroom and the allowance
charge these bytes already, so no budget and no largest `keys_max` moves with
them. What moves is the memory in use, which stands at its most from the
start, on a waiting standby as well: 232,848 bytes at 1,024 keys,
177,391,280 at 1,000,000 and 320,189,320 at 1,817,671, of which the copy
takes 160,228,640. An owner of an earlier build allocated the copy as
its residents grew, and the side list at each pass for the residents of that
pass.

The line `budgets` of the command prints both with their sum, and an owner's
start ends with status 1 on a host whose available memory is below that sum.
At 20,000,000 keys of 1,024 bytes on 128 GiB, under an `engine_bytes` of
4,294,967,296 and with 64,000 operations and 4,000,000,000 bytes a second
stated, the engine charge is 3,110,305,136 bytes, the start's allowance about
13,264 MB, the capture's headroom 3,881,394,861 bytes and the sum about
21,440 MB. With no rate stated the allowance is about 9,403 MB and the sum
about 17,579 MB.

**A volume that stands keeps its layout under a changed `engine_bytes`:** its
owner's start plans by the layout in the volume's record, and is refused where the
new value does not hold that layout's charge. A new
volume can take another layout under that value: one too small for the slots of
removed objects above `keys_max` lays none of them out. So plan the changed file over
the recorded layout ahead of the restart. `kestrike-record` decodes the record's `val`
bytes that a read of the store gave, here from the file `volume-record.val`, and reads no store
([reading a store record](runbooks/failover/README.md#reading-a-store-record)):

```sh
kestrike-record 'volume#<volume id>' < volume-record.val
kestrike-inspect plan --config <file> --layout '<words>'
```

The first prints the layout behind `layout:`, and the second takes those words. It
exits 1 with the refusal where the changed file does not hold the layout. Exit 0
says that the plan admits the recorded layout, and not yet that the volume opens
warm. On `nvme` and `hdd` a smaller `engine_bytes` can leave the tables of shared tail pages
out of an admitted plan. The load is then refused if it would otherwise restore an
object that needs such a page. So read `tails_lack_bytes` in the second command's line
as well: `-` says that the tables are there, or that this kind asks for none
([Tail pages that objects share](#tail-pages-that-objects-share)).

On a simulated device, owners of 8,000,000 and of 20,000,000 keys started cold,
loaded a checkpoint of every key, wrote a checkpoint of their own and started
warm from it. No device has run an owner above the first table's keys. The
plan's times stand as they were: the delta region's blocks, the roll cap and
the capture ceiling are constants, and the pace of a capture pass's unit writes
is a constant of the device kind, so a pass over more entries takes longer in
proportion. A unit's write and its read-back take 8,192 bytes of the recovery
share, and the share sets the interval between unit writes. A pass on an EBS
volume and on a rotating disk writes one unit of 41 entries each 122,071
nanoseconds, under a share of 64 MiB a second. On a rotating disk it does so
while the journal presses it, while a stop, a roll or the tenure's first
publication waits for it, and where a slower pass would let in half the delta
region or more at the tenure's own pace. Any other pass there takes 2 MiB a
second, one unit each 3,906,250 nanoseconds: 39 s for 410,000 entries, and
above 629,760 entries longer than the capture ceiling. Above 3,358,679 entries
its paced writes alone pass the roll cap of 10 seconds. Above 20,152,197
entries the paced writes alone pass the capture ceiling of 60 seconds, and
passes run back to back where each lets in more than a quarter of the region's
blocks. A pass of just 60 seconds does so from 69 blocks a second on over the
16,387 of a volume that an earlier build laid out, from 274 on over a region of
65,536 and from 1,093 on over one of 262,144, and a longer pass at fewer; an
owner of fewer changes starts a pass once for each quarter of the region ([How
a tenure ends](#how-a-tenure-ends)). A pass started ahead of the journal's
bound reads the publication owed until it ends. Where its host reports each 10
s, a pass of 60 seconds or more stands in six reports in a row, on which the
ticket `publication-stuck` names a sound owner
([RB-route-recovery](runbooks/failover/RB-route-recovery.md)): over more than
20,152,197 entries the paced writes alone take that long. On an NVMe device a
unit of such a pass comes each 40,960 nanoseconds, so the two counts are
10,009,740 and 60,058,563.

Those counts hold the writes alone. The plan reckons a pass with its walk over
the keys as well, 840 nanoseconds a key on an EBS volume and on a rotating disk
and 4,250 on an NVMe device (`pass_ns` in `crates/kestrike/src/host/plan.rs`). By
that rule a pass reaches the 60 seconds from these counts of keys on:

| Kind | Paced | While the journal presses |
| --- | --- | --- |
| `ebs`, 2,147,483,648 stated bytes a second or fewer, or none | 15,717,693 | 37,870,594 |
| `ebs`, 4,194,304,000 stated bytes a second | 15,717,693 | 49,136,105 |
| `nvme` | 11,430,681 | 12,973,996 |
| `hdd` | 15,717,693 | 15,717,693 |
| `hdd`, a pass that nothing waits for | 624,185 | |

A pass that outlasts the ceiling goes on to its end. The ceiling counts from a
pass's start and is read only while no pass runs (`CapturePolicy::due` in
`crates/kestrike/src/storage/recovery/capture_policy.rs`), so it ends no pass and
starts none anew inside one.

On an EBS volume and on a rotating disk the same pace bounds the fills
beside a pass. A tenure of 8,000,000 keys holds at most the 65,539 blocks
of its delta region above its last settled cut ([How a tenure
ends](#how-a-tenure-ends)), past that room each PUT waits for room in the
journal, ahead of its grant up to a bound of its own (`journal_until` in
`crates/kestrike/src/net/put.rs`), and behind its upload up to the
deadline that it has then less a fixed allowance for its answer
(`ANSWER_WAY_US`); it ends failed where it has none by then. A pass's
publication, a suffix step, a journal write that completes and another PUT
that gives its grant back can each free some. At the bound of the tenure
itself a PUT ends failed at once, and the next tenure takes a new one. A
roll starts only while no pass runs (`Duties::roll_starts` in
`crates/kestrike/src/host/duties_roll.rs`). So where the region itself is
full, the fills past it wait for the log's floor to move: a suffix step,
or the next open of the log, takes over the cut of a pass whose Publish
the store has acknowledged. A pass that is given up ahead of its Publish
moves nothing, and neither does a refused one. Where the answer to a
Publish was lost, a store that shows the new checkpoint moves nothing by
itself: the write that confirms it has to be acknowledged first. Those
whose wait ends first end failed. A pass spans as many blocks of the room
as the log writes in its time, and it spans half the room, 32,769 blocks,
from that count over the pass's time: 1,375 blocks a second at 8,000,000
keys, whose pass takes 23.8 s, which is 1,375 fills a second where each
fill takes a block of its own. Over the 16,387 blocks of a volume that an
earlier build laid out it is 344, and over the 262,147 of a new rotating
disk of 4,370 GiB or more 5,499. From that rate on, every pass that starts
in the second half of the room is still open at the room's end. The figure
is arithmetic over the plan's values, and no run on a drive or on a
simulated device stands behind it.

A requested exit takes the time of the passes it meets, and its cap of 10
seconds counts from the request's receipt (`Duties::roll_start` and
`publication_stands` in `crates/kestrike/src/host/duties_roll.rs`):

- **No pass.** Asked while no pass runs, over a checkpoint of the tenure
  whose cut lies at most half the delta region under the log's head, the
  exit runs no pass and ends behind one certify of the store. A restart
  takes such a checkpoint past the half as well, while the log leaves the
  blocks that one pass lets in and the log's margin, or a quarter of the region
  (`Duties::reach_of`). The next start is planned for a replay of the whole
  region ([the start's allowance](#a-larger-owner)), and what a restart leaves
  of it is the room of that start's first pass. On the turn behind a pass's end
  the count is what that pass let in.
- **The pass under way.** Asked inside a pass whose Publish is unsent, over
  such a checkpoint, the exit drops that pass and runs none: the pass ends
  on its next turn with no command of it at the device, and the exit starts
  behind that end (`Duties::drop_for_exit`). Over any other checkpoint a
  restart waits for the pass with its fills open for four fifths of its
  deadline, 8 of the 10 seconds (`Deadline::waits` in
  `crates/kestrike/src/failover/planned/machine.rs`). Then it drops a pass
  that is unpublished and takes the checkpoint that the record names, while
  the log leaves the blocks that one pass lets in and the log's margin, or a quarter of the
  region. That checkpoint may be the one that the tenure's start loaded,
  where the record holds fewer than four suffixes: the next tenure adds one.
  Past that reach, over four suffixes and behind a pass's Publish the
  request waits on, and it ends `resumed-deadline` with no fill stopped where
  the pass has more than the cap left. Fills go on while a
  dropped pass ends and the start is admitted, so the head can pass the half
  meanwhile. The exit takes the checkpoint within that same reach.
- **A pass of its own.** Past that reach, which is the half for a roll and a
  transfer that dropped no pass, the exit stops fills and runs a pass. A pass that
  has not published at the cap resumes the tenure in place and runs on.
- **No room and no time.** A restart past that reach over a checkpoint of its
  tenure, whose last pass took longer than the request has left, stops no
  fill. It ends `resumed-deadline` on that turn, and the next pass starts. The
  owner prints a line that names the stage `replay`, the two counts of blocks
  and the seconds of the last pass
  ([RB-blocker](runbooks/failover/RB-blocker.md#a-planned-restart-held-on-the-next-starts-composition)).
  That next pass begins with less than a quarter of the region left and lets in no
  more, so a restart sent again behind it ends planned.

So a request ends inside its cap where the units that the pass under way
has left, and the units of one pass more behind a cut outside that reach,
are written inside 10 seconds, beside the walk of the pool's slots. Above
the first count of its device kind a pass's paced writes alone take longer,
so a request that runs such a pass of its own ends `resumed-deadline`, and so
does one that meets it early over a cut outside every reach of the list. The walk and the publication take their part
of the same 10 seconds, so a request that runs a pass of its own ends inside
its cap under a lower count: on an NVMe device, whose walk visits 410 slots
a turn of the owner there, some 9.7 million entries at a turn of 10
microseconds and some 8.0 million at 100. On a simulated NVMe device at a turn of
10 microseconds a request over 10,004,160 entries ended `resumed-deadline`, and one
over 8,010,064 ended planned. An
operator reads that status in the owner's `entries.exit.status` and sends
the request again, and a wave halts `resumed-twice` where the second
resumes too
([RB-wave step 6](runbooks/failover/RB-wave.md#step-6-resume);
[RB-handoff step 2](runbooks/failover/RB-handoff.md#step-2-request-the-handoff)
gives the time a request needs).

<!-- figures: input -->
The first pass behind a start is the one that a restart soon behind it meets.
On a simulated rotating disk of 2,000,000 objects, under 7,150 fills a second, a
restart ended planned inside its 10 seconds where it was asked at the pass's first
turn, at its first unit and at half of its units:
`host::plan::tests::first_pass::a_restart_asked_at_any_instant_of_the_first_pass_behind_a_start_ends_planned_inside_its_10_seconds_at_2_000_000_objects`.
The case asks at no other instant. The rate of fills bounds it. Where a pass lets in
nearly half the region, a restart asked at the middle of the walk or at the first unit ended `resumed-deadline` in
simulation. The third restart in a row that is asked inside the first pass of its
tenure meets a record of four suffixes, and it waits for that pass at each load.

A restart that starts between two passes stops fills for its certify alone where
the log stands within the restart's reach of the checkpoint that the record names.
The owner counts that reach in blocks when the restart is to begin (`Duties::reach_of`,
with the checkpoints that the list above admits), and prints it only where it
refuses the restart: in the line that names the stage `replay`, behind `at most`.
The more blocks one pass lets in at the tenure's pace, the shorter it is. It is
shortest where a pass lets in a quarter of the region or more, and where the tenure
has no usable projection of a pass. It can lie past half of the region, and being past the
half shows nothing by itself: past the reach the restart runs a pass of its own or ends
`resumed-deadline`, as the list states. The simulated case
`host::plan::tests::first_pass::a_restart_at_rest_past_half_of_the_region_ends_planned_with_no_fill_stopped_on_each_kind_at_its_plan`
reads the log at the last sample ahead of the exit, once on each kind: it stands past
the half there, and the exit runs no pass. On `nvme` and `ebs` a pass published
between the request and the end. A pass of the restart's
own would hold the fills for the
pass's length. The next start reads the blocks above the cut, and a start answers
nothing meanwhile.

On an `ebs` owner whose first pass lets in more than the reach of 49,154 blocks, a
restart that waited for the pass was refused at its end with no fill stopped, and a
second one asked soon behind it ended planned, in simulation. One asked at the begin
of a pass waits past its deadline with its fills open where passes run back to back.

A restart request that the owner receives inside 60 seconds of a restart's
`resumed-deadline` reads a wider reach (`Duties::stands_apart` in
`crates/kestrike/src/host/duties_roll.rs`): twice the half, 16,386 blocks,
less the blocks that one pass lets in at the tenure's pace and the log's
margin, 1,024 in a region of 8,192 blocks or more, and never less than the
half. Over a checkpoint of the tenure inside
that reach it drops a pass whose Publish is unsent and runs none, as the
list's second entry states for the half; with no pass under way it runs
none. The start behind it reads the blocks above that cut again. The next
tenure opens with the region less those blocks and starts a pass at its
open, and past its room each PUT fails until that pass publishes: the reach
is the widest at which that pass fits the room at the pace the tenure
measured, so no PUT fails for the room while that pace holds. Past the
reach, and behind a pass's Publish, the
request waits as a first request does. On a rotating disk an exit that meets a
slow pass whose Publish is unsent reads that wider reach at its first request,
less what a pass at 64 MiB a second lets in: beside a slow pass the log can
pass the half on a tenure of a few hundred blocks a second, and the rest of
the pass can outlast the cap on a loaded volume. Beside any other pass a transfer and a roll read the
half, and so does a restart request 60 seconds or more behind the resume for the
first four fifths of its deadline.

<!-- figures: input -->
The projection reads the fastest of the tenure's last windows
and its last pass's measured time, so it can count more than the pace of the moment
and leave a narrower reach. For a table whose pass lets in nearly half the region
the wider reach is little above the half. In simulation an owner of 7,142,858
objects on an EBS volume, under 300 changes a second and with every request reading
the half, ended both a request and one sent 22 s behind it `resumed-deadline` at
some instants of its passes: there a restart drops the pass at four fifths of its
deadline alone. A slower pace widens the reach. No run of the wider reach on an
owner of that size stands behind this.

The time of a pass that an exit waits for holds a turn of the owner for each
41 key slots of its walk on `ebs` and on `hdd`, and for each 410 on `nvme`
([How a tenure ends](#how-a-tenure-ends)), so it grows with the time of a
turn. A request that waits for a whole pass waits the pass's units and those
turns, so hold the turn of a loaded owner short.
A request asked inside a pass whose Publish is unsent, over a checkpoint
within half the region, now drops that pass and waits for none of it. The
rule holds for the two other acts of the list above: a request that runs a
pass of its own, and one that waits for the pass under way over any other
checkpoint or behind that pass's Publish.

In simulation, on an owner of single reach on an NVMe device and under the rule
ahead of the drop, where a request waited for the pass under way over every
checkpoint, each request at 8,000,000 keys ended inside its cap. At 20,000,000 a
request ended where no pass was owed or the pass's rest fitted. Where it did not,
the request ended `resumed-deadline`, the shard went on, and the request sent again
ended planned. The start behind each exit
opened warm, and so did the start behind a kill of the owner at a resume
and inside an exit's own pass: it read the checkpoint that the record named
and at most the delta region's blocks.

Every host that owns or stands by for a volume states the same
`engine_bytes`: a standby whose file omits the key refuses a sizing past
the default at its plan, ahead of the volume. A build from before the key
refuses a file that states it, so the line is added behind the build and
taken out ahead of an earlier one, and a volume of more keys than
268,435,456 bytes admit has no plan under an earlier build.

State an `engine_bytes` above the least value that holds. The refusal at
the engine budget prints the charge it asked as `requested`, and that count
is exact to the byte for the build that printed it. A later build can charge
the same sizing more: two builds of 27 and 28 December 2026 moved the charge
that the plan's cases hold for one sizing from 268,438,792 to 268,438,800
and to 268,438,816 bytes, by 8 and by 16 bytes, and a third
took the 16 bytes off again, and a fourth, which paces the journal's seals,
added 24, to 268,438,824. An owner whose file states
the least value of the build before such a move is refused at its next
start, which ends with status 2, and its supervisor starts it no more. The
charge that an admitted plan prints is that of the layout it chose, and under
a smaller `engine_bytes` the plan can choose a layout of fewer entries: the
`requested` of a refusal is the least value that holds. Without
`--layout`, `plan` plans a new volume, and its exit says nothing of one that
stands. With it, and the words that `kestrike-record` prints behind `layout:`
of the volume's record, it plans as the owner's start does, by the record:
the charge and the start's allowance are those of the recorded layout, the
objects at rest are those of a start on a mapped device, and a
`keys_max`, an `object_bytes` or an `engine_bytes` that does not hold that
layout is refused. Leave
1,048,576 bytes above the `requested` that a refusal printed: that holds
65,536 moves of 16 bytes, and the host holds that much more for the owner. A build that changes
what it charges for an entry moves the charge by that change for each entry,
which no fixed room holds, and a file that omits the key at the most keys of
the table above has no room at all. So ahead of a wave the target build's
`kestrike-inspect plan` runs over each owner's values
([RB-wave](runbooks/failover/RB-wave.md) step 1).

**Where one owner ends.** Two costs grow with the objects of one owner, and a
faster volume ends neither. A pass writes a row for each object, and passes
follow the blocks that the journal takes, so with twice the objects each PUT
pays twice for its passes. A start reads a row for each object and makes an
entry of it. So where your rate lies above the rate that the line `journal` of
`kestrike-inspect plan` prints for your `keys_max`, take more owners, each with
its part of the objects, and no larger table.

## What each owner and each standby takes

A shard has one owner and, for a takeover, one named standby on another
host. Each of the two is an owner process of its own
(`crates/kestrike/src/lib.rs`), which derives its role from the records, and
each takes:

- one dataplane network interface, bound to that process;
- one CPU that its thread polls on, and a second permitted CPU for its recovery
  helpers and its store lane, which the roles of one host can share; an owner
  of a local `nvme` drive asks three permitted CPUs more, one for each of its
  body-check threads ([On a local NVMe device](#on-a-local-nvme-device)), and
  an owner of an `ebs` volume with stated rates above 2,980,000,000 bytes and
  of at least 64,000 operations a second asks one more ([Under a stated
  rate](#under-a-stated-rate));
- an attachment of the shard's volume, a Multi-Attach io2 volume that both
  hosts attach;
- memory: an engine charge inside the engine budget; a start budget of
  1,073,741,824 bytes, which bounds what the start's stages, the volume's
  attach and the endpoint charge; for each tenure a second budget of the
  same size, the capture's headroom, which bounds a checkpoint pass's copy
  of its cut and its stage's units apart from the start budget; and
  hugepages for an arena of 44,040,192 bytes, 21 pages of 2 MiB at a
  `registrant_max` of 8 and with no stated rate. On a volume of 64 GiB with
  objects of 1,024 bytes the arena takes 22 pages from 327,616 keys on, up to
  24 where the owner holds more small puts, and 21 again at the most keys. A
  rated owner's arena is larger ([Under a stated rate](#under-a-stated-rate)),
  and the line `arena` of `kestrike-inspect plan` prints a role's own pages.
  Where the configuration of an owner on `ebs` omits `engine_bytes` and
  the start budget stands at that size, the engine budget and the two
  budgets
  bound a role's charges at 2,415,919,104 bytes together, and the hugepages
  stand beside that sum. Near the most keys of the first table a warm
  start's charges pass the start budget: at 1,834,944 keys of 1,024 bytes
  on 1 GiB the start's allowance is 1,327,343,622 bytes and the three
  budgets hold 2,669,520,902 bytes. A larger owner's three budgets are larger, and so
  is the start budget of an owner whose entries, beside a full delta region
  and the coverage's share, lift a warm start's charges
  past that size ([A larger owner](#a-larger-owner)). An owner's coverage stands beside both: at most
  208 bytes for each entry of its shard's pages (56 more while its table
  grows), which no budget holds
  ([Invalidated keys](#invalidated-keys)).

The 21 pages are the arena's alone. The native environment takes hugepages
beyond them, and no document states their count for an owner's host;
[Hugepages](client-host.md#hugepages) says the same of a client's host.

No program runs a standby's wait today. A lab build of `kestrike-owner`
whose records name its host standby, or name it in no role, ends with exit
status 7 (`crates/kestrike-aws/src/bin/kestrike-owner/run/exits.rs`). The
list is what the host composition gives a waiting standby
(`crates/kestrike/src/host/mod.rs`), whose wait runs in the crate's test
builds.

A directory's `host_roles_max` bounds the roles of one host, its owned shards
and its standby entries together. `HOST_ROLES_MAX` gives it as 10, and
`standbys_per_host_max` bounds the standby entries at 10 by default
(`crates/kestrike/src/failover/zone_loop/config.rs`), so a host that owns no
shard, as one that replaced another, can fill each of its roles. The zone loop counts
roles and reads nothing of what a role takes. Each role can come to be an
owner's: a takeover makes an owner of a standby, and no step of the loop moves
an owner back. So restarts of one host after another gather the owners: in a
simulated zone each host's owners moved to the hosts that came back ahead of it,
until some hosts stood at the bound and others owned none. A higher bound does not
spread the owners, and left more of them on one host.

The order of the hosts is a choice of whoever restarts them. With each host
drained first, taking the host that owns the fewest shards next made fewer
handoffs than a fixed order in simulation. At a bound of 10 it left the shards
without a standby for longer, and at a bound of 8 for a shorter time, since a host
that owns nothing holds the most standbys. Going up the hosts in one round and
down in the next made fewer handoffs than the fixed order as well, and at the bound
of 10 it too left the shards without a standby for longer.

So set `host_roles_max` no higher than each of the five allows on the host:

- the network interfaces of the instance type, less the one the host keeps
  for itself;
- its CPUs, less one: each role polls on a CPU of its own, which an owner's
  start takes in the host's table of owner budgets, and its helpers run on
  the permitted CPUs that no running owner's entry named at its start and
  that no owner's body-check threads took
  (`OwnerBudgets::enter` in `crates/kestrike/src/bind/owner_budgets.rs`); a
  later owner can take one of them. A start that finds one such CPU takes it
  and runs its helpers on the permitted CPUs that running owners poll on,
  and a start that finds none is refused. With a role for each CPU the last
  role's helpers share polled CPUs, so keep one CPU more than roles. A role
  whose owner asks a body-check thread on `ebs`
  ([Under a stated rate](#under-a-stated-rate)) takes one CPU more if that
  thread is to run: 21 CPUs for 10 such roles under one permitted set. The
  roles start on fewer, and an owner that finds no CPU for the thread checks
  each body on its own;
- the volume attachments of the instance type, at three for each two roles. A
  shard's volume holds one attachment for its owner and one for its standby,
  and a planned handoff off a host that stays `active` can leave a third: the
  zone loop ends that host's attach only where the host reads lost, is
  `active` in the directory no longer, or is stuck. So a handoff of every shard can
  leave more attachments on one host than its roles. The drain of a host
  ([RB-handoff](runbooks/failover/RB-handoff.md#step-5-drain-a-host)) leaves
  none;
- its memory, at what the list above gives one role;
- the device commands and the bytes a second that the instance type passes
  to its volumes, over what one owner asks of its volume.

**What an owner asks of its volume.** Where each object fits one command, an
owner asks in commands a second its hits, at most twice its changes, and a
pass's own commands in the seconds of a checkpoint pass. A hit is one read
command there, and a fill one write command for its body and one for its
journal block. A larger object is read and written in several commands that
adjoin, so count the parts of a hit's read and of a fill's write alike, by
[the table of a record's commands](#the-commands-of-one-record). A volume can join
commands that adjoin, and then counts fewer than reach it. A removal is the
block's write alone, and changes that arrive
together share a block. A pass's own commands are a write and a read-back for
each run of its units, one command at a time at the pass's pace, or two on
`hdd` and on an EBS volume while the journal presses the pass
([How a tenure ends](#how-a-tenure-ends) gives the run and the pace). In
bytes a second the owner asks the bodies of its hits and of its fills, one
unit of 4 KiB for each journal block, and a pass's unit writes and
read-backs, which the recovery share admits at 64 MiB a second together, on a
rotating disk at up to 88 by the volume's length while the journal presses, and
on an NVMe device at 200 MB a second, or at its pressed pace while the journal presses. A
warm start asks its read commands sixteen at a time. The counts are those of
the commands as the storage issues them, and no device ran them. No program
of this tree checks a host's owners against its instance's limits:
`crates/kestrike/src/net/envelope.rs` holds a host budget of `ebs_iops` and
`ebs_bytes_per_s` that test code alone builds. An owner on an EBS volume
reports behind the fact what was held back: `entries.exceeded` of its host
report holds four times in microseconds, two for the volume's limits and two
for the instance's, each counted from the volume's attachment. The
difference between two reports of one tenure that stand two seconds or more
apart is the time that I/O was held
back between them. No alarm row reads it.

By that rule an owner of the session store's 28
([How many owners a rate of changes takes](#how-many-owners-a-rate-of-changes-takes))
that serves 20 hits for each change, 3,571 hits and 178.6 changes a second,
asks 3,928 commands a second, and a checkpoint pass at 64 MiB a second asks 256
more in its seconds. Seven such owners ask 27,496 commands a
second, so an instance type that passes 20,000 to its volumes
carries five of them, and four where their passes fall in the same seconds,
whatever its network interfaces admit. In simulation an owner held to a seventh of
20,000 lost a large part of its GETs, which found no place at their client, and one
held to 4,200 completed nearly each. The even
share of an instance's rate among its owners is an assumption,
as is a device that answers its rate's commands a second with the oldest
first, and no device ran.

<!-- figures: input -->
A warm start on an EBS volume asks for more than an owner that serves. It
keeps sixteen reads of 262,144 bytes out, 4 MiB, as fast as they are
answered, and nothing in this tree holds it back: the recovery share charges
a start's reads only where owners divide one device. So one start can fill an
instance type that passes 625,000,000 bytes a second to its volumes, and
several starts together, as behind the loss of another host, do so for longer.
In runs on simulated devices behind one such bound, seven starts of 8,000,000
keys each had read their checkpoints no later than one behind the other. Meanwhile
an owner that served 3,571 GETs a second beside them answered a part of them, the
least where the bound let the oldest command pass first and the most where each
volume had an even share of the bytes. It refused the rest with `RequestPressure`, so its
callers read their origin, and no tenure ended. The provider states the bound
and no order among volumes. Held to 64 MiB a second each, the seven starts
took longer, and the owner answered more than where the oldest command passed
first. So count the starts that can land on a host
together against its bytes a second, and plan the origin for the GETs of the
owners beside them.

An owner states the memory policy of its own threads and writes nothing to
the host. Where its polling thread takes its CPU, the thread sets that policy
to `MPOL_LOCAL` (`CpuSet::seat_current` in
`crates/kestrike/src/storage/volume/cpus.rs`), and each thread it starts
afterwards, its recovery helpers among them, inherits that policy. The
kernel's automatic NUMA balancing walks a process's memory on that process's
threads, and under this policy the walk skips every mapping that has no
policy of its own; the hugepages an owner binds to its node keep that
binding. So `kernel.numa_balancing` may stay as the image has it, and no
`sysctl` is written for an owner. A start whose kernel refuses the policy
says so in one line on standard error and serves under the policy it had.

This page sizes a host's network interfaces and no bandwidth: no document
states a figure for the network traffic of a role.

### The commands of one record

A record is a body with its metadata and a header. The header takes 112 bytes
and 4 more for each 8,192 bytes of metadata and body begun. So a body of 3,980
bytes with no metadata takes one unit of 4,096 bytes, and one of 3,981 takes
two: where the volume's room and not its slots is the limit, it holds half as
many of such objects. The record's length and the volume give the commands that
a hit reads it in and a fill writes it in, as they reach the device. The table is of an ordinary record, one extent of its
own. A read goes up to the end of the device's block that holds the record's
last byte, and a write up to the end of its unit of 4,096 bytes: the lengths of
the table are those. On `nvme` a record inside one unit is read as 4,096 bytes,
whatever the device's block. Last bytes that the owner keeps in memory are not
read, and those on a shared tail page can take a command of their own ([Tail
pages that objects share](#tail-pages-that-objects-share)). Each row is of one
record alone. Small records that are written side by side can leave in one
command ([On a local NVMe device](#on-a-local-nvme-device)).

| The volume | A hit reads a record in | A fill writes a record in |
| --- | --- | --- |
| `ebs` with no rate stated, or under 2 stated operations for each 262,144 stated bytes | 1 | 1 |
| `ebs`, from 2 of them on | 1 up to 131,072 bytes, 2 above | 1 up to 131,072 bytes, 2 above |
| `ebs`, from 4 of them on | 1 for each 65,536 bytes begun | 1 up to 131,072 bytes, above that 1 for each 65,536 begun |
| `ebs`, from 8 of them and 172,856 operations a second on | 1 for each 65,536 bytes begun, above 196,608 bytes 1 for each 32,768 begun | 1 up to 131,072 bytes, above that 1 for each 32,768 begun. 1 for each 65,536 begun where more than 16 other write commands are open or the free write slots are too few, and 1 where the volume has stood full of writes |
| `nvme` | 1 up to 131,072 bytes, 2 above | 1 up to 131,072 bytes, 2 above |
| `hdd`, on a queue pair of 256 entries or more | 1 under 61,440 bytes, up to 8 from there on | 1 up to 65,536 bytes, up to 4 above, or up to 8 with no other write open |

On an `ebs` volume of 64,000 operations and 4,194,304,000 bytes a second a hit of
253,888 bytes takes 4 read commands, and a fill of it 4 write commands and one for
its journal block. [Under a stated rate](#under-a-stated-rate) says when a fast
volume's write leaves in each of its three forms.

## What a client reaches

A client process reaches the hosts its one slot lists, an owner and where
listed its standby, of one shard
([One owner a process](agents/hosted-client.md#one-owner-a-process-and-what-one-owner-holds)).
An owner's plan divides its puts among the `client.<n>` lines of its file and
gives each client gets of its own, and each client holds at least one get and
one large put. So the
smaller of the two counts is the most client processes that read one owner:

| Owner | Gets | Large puts | Most clients |
| --- | --- | --- | --- |
| `ebs` with no stated rate | 8 | 4 | 4 |
| `ebs` at 16,000 operations a second | 61 | 32 | 32 |
| `ebs` at 64,000 operations a second | 128 | 32 | 32 |
| `ebs` at 64,000 operations a second, from 98,304 slots on | 128 | 48 | 48 |
| `nvme` | 159 | 32 | 32 |
| `hdd` | 8 | 32 | 8 |

The gets and the puts of a row are those of an owner with the most clients.
The plan keeps a write command for each client. On `ebs` at 16,000 operations
a second an owner of up to 23 clients holds 70 gets and 23 puts. On `nvme` an
owner of up to 23 clients holds 168 gets and 23 puts. On both, each further
client adds a put and takes a get.

The most clients is a limit of this plan, which gives each client a get and a
put that no other client takes. The owner file's loader takes 862 `client.<n>`
lines, and the plan
refuses a client past the table ahead of the owner's start:

```text
the values of client are refused: 5 clients pass the 4 large PUTs of an owner that holds 8 GETs, 4 large PUTs and 0 small PUTs: each client holds a place of each class, so these counts admit 4 clients; the configuration's `client.<n>` lines are the clients, and on `ebs` its `volume_iops` and `volume_bytes_per_sec` set the GETs and the large PUTs
```

A driver that keeps fewer commands than the plan asked lowers the gets and
the puts, and the start ends with the same words where the lower counts leave
a client no place.

A client process has one polling thread, and that thread bounds what the
process reads. What a process may have open is set by its own `--slots`, with a
`--pool packet-receive:` of 32 buffers for each slot and each owner that it names,
beside its `--reserve`: 64 a slot for an owner and its standby
([the client's pools](client-host.md#hugepages)), and by the slots that the
owner's plan gives a session. No figure stands here for what one thread carries.
A process that has fallen behind on large bodies can stay behind for as long as
that rate is asked: fragments then arrive twice, and the thread reads each. At
a lower rate it catches up by itself. A service whose process falls behind the
rate that it is asked, with slots free, runs a second client process, with a
network function of its own.

The same thread seals and sends each body that the process uploads, so large
uploads and large hits share it. Where it falls behind, an upload leaves later
than the service asked for it, while the owner has places free. The service
sees the whole delay by its own clock. At the owner the part behind its READY
answer lengthens `ready_to_published_us`, which holds the owner's own work as
well, and no field of its report names it alone. No figure stands here for that
either: a service reads it as uploads that end later at a higher
rate while the owner has places free, and runs a second client process then too.

**What a client may have open.** Of two or more clients each has gets of its
own: half of an even share of the owner's gets, rounded up. No other client
takes them, also while their client is quiet. Every other get is common: a
client that holds its own gets takes a common one while one is free, and the
place is free again once the get that held it has ended. A get that finds no
place waits at the owner for one that ends, ahead of each fresh get, where its
client has fewer gets waiting than gets that read or still leave the card. Of
those that wait, one of the client whose get ended goes first, and then the one
whose deadline is nearest. The client's first repeat, 3 ms behind the send,
ends that wait: the owner refuses the get then with status 7. One past that
count is refused at once, and so is each further get of a client whose gets all
wait behind a fill. A finished hit keeps its place until its client's receipt
or that client's next get, and a hit of one fragment, 8 KiB at the most, gives
it to the next get that would else be refused. A finished hit of two fragments
or more keeps it, for up to 500 microseconds where its client is not held up.
Hits of 8,076, 8,192, 15,743 and 241,059 bytes in equal shares, at nine tenths
of 4,194,304,000 bytes a second, hold 14 of 128 places so at the most: a figure
worked out and not measured. At 64,000 operations each of five clients holds 13
gets of its own and 63 are common, so one client reaches 76. Of two busy
clients the one that asks first takes the common gets, and the slower one keeps
its own 13 at the least. Clients that each stay at an even share, 25 of 128
gets, are refused none. An owner's one client holds every get. The puts are
divided evenly and rounded down: each of the five holds 6, and 2 belong to no
client.

An owner's one client holds every get, over one session, and half the puts.

The counts of this section are those of an owner on `ebs` with no stated
rate and with one client or two; [Under a stated rate](#under-a-stated-rate)
gives a rated owner's, and the sections on `nvme` and on `hdd` below give
those kinds' own.
The session of an owner's one client gets 10 request slots, that of each of two
clients 8 and that of each of four 6. An owner that holds small puts adds a slot for each that one
client can hold: from 581,568 keys on a session of one client gets 136 slots on `ebs` and that of
each of two 134, and from 196,544 keys on 200 and 198 on `hdd`.
A client that asks more slots keeps the owner's count: its further
operations wait at the client, and each ends by its deadline. The owner holds a client's gets
and its puts on places apart: 2 places for the gets of each of two
clients beside 4 common ones, 8 for the gets of an owner's one client, and 2 for a client's
large puts. The owner holds 4 large puts, and at the most keys of a volume of 16 GiB or more
26 small ones beside them, so two clients that each hold 2 large ones fill
that cap. A get past its client's own places that finds no common one waits for a place or ends
in pressure with status 7, as the section above says, whatever its client's puts hold. A put
past its client's places waits at the client,
since the owner's READY states their count. Toward an owner on `hdd`, which states none, and at
a client of an earlier build it ends `Failed` with status 7. A get
that ended keeps its place until the owner's port has returned the buffers
its bytes left in, so a client whose gets end faster than those buffers
return meets that pressure with fewer gets in flight than its places.
On a disk of the kind `hdd` that stands on the instance's own controller,
whose reads and writes share one queue, the storage holds a fill's write
back while a get's read command stands at the device: one held write goes
for each 8 such commands that end, and every held write goes once 1,000 ms
have passed since the first was held. An `hdd` volume of the EBS
controller, as an `st1` volume is, holds no write back: a fill's write goes
beside a standing read. The attach refuses a disk that reports a volatile
write cache, as the captured disk of that controller does. On the disk a put
keeps its place and its READY
through that wait and ends by its own deadline. The count and the time start
again behind each write that the count lets go, and held puts go in the
order of their BEGINs, so where reads end at about 8 a second the last of
32 held puts would wait close to 32,000 ms, past the 30,000 ms at which the
owner ends a put, and the last of them end unpublished; at fewer, every held
put goes at 1,000 ms. A put of an object with no byte meets no such wait: its one write
goes beside a standing read. While as many runs wait held as a turn's write
allowance has commands, the owner sends no READY, to such a put as to every
other. A put holds its place from its BEGIN until the
owner releases its record behind the put's end. A BEGIN that arrives at one
of those limits ends `Failed` with status 7: the attempt did not publish,
and the status names a limit on live requests and nothing of the volume
([A put that ends `Failed`](agents/hosted-client.md#a-put-that-ends-failed)).
The plan's index holds 4 fill records, one for each put of the widest cap,
and a BEGIN that found none free would end `Failed` with status 9: in the
plan's cases two clients that keep 4 fills in flight meet none.

A put whose object finds no free run of units waits for one, at most 60 ms,
and keeps its place through the wait. The plan gives each put a waiting
place, 4 on `ebs` with no stated rate, so no put ends for the count of the
puts that wait.

On a volume that starts with no checkpoint, as a fresh one does, give each put
a deadline longer than the owner's first checkpoint pass: from that pass's
first write until the owner's journal opens behind it, a put waits for the open,
and it ends `Failed` when its own deadline comes first.

A get's window is 32 fragments of 8,192 bytes, one more than the 31 of the
largest object, so an owner sends a whole object ahead of the client's first
receipt. A put's window is 32 fragments on `nvme`, a whole object
too, and 16 on `ebs` and `hdd`, 131,072 bytes. Each holds where both ends
advertise 32: a session takes the lesser of its two ends' windows, so a
client that advertises 16 keeps 16
([Sizing a get](agents/hosted-client.md#sizing-a-get-the-window-and-the-boxes)).
The owner takes 16 datagrams in a poll and sends as many.

So a service whose hosts each read every key does not fit. The service
routes each key to a process of that key's owner: which owner holds a key
is the service's to decide, and the shard number a client declares places
no key ([a change of the count of
shards](agents/hosted-client.md#a-change-of-the-count-of-shards) moves
keys, and states what the service does with them). A zone of N owners with no
stated rate is read by at most 4 client processes for each owner, each on one owner's
share of the keys. A host that reads N shards runs N client processes, each
with a network interface, an arena and a polling CPU of its own, and no
more than 4 hosts read a whole zone that way.

## The serving bounds of an owner

An owner's file states five keys of its serving bounds beside
`registrant_max`, and its loader refuses a file that lacks one: four times
in microseconds and the count `retry_max`. The set below passes
`Bounds::new`, and the example of the reconciler's guide repeats it. An
owner of a shared volume serves under its four times while the volume
answers each reservation Report inside 100 ms:

| Key | Value | What it decides |
| --- | --- | --- |
| `window_us` | 10,000,000 | The owner serves for this long behind the submission of the last Report that showed it holding, and admits nothing outside that window. A shard of single reach starts only at 10,000,000 or below (`WINDOW_MAX_US` in `crates/kestrike/src/failover/single_reach.rs`). |
| `report_period_us` | 1,000,000 | A serving owner of a shared volume submits its next Report this long behind the one before it, whatever it serves. It holds one Report pending, so under a period shorter than a Report takes the next one leaves when the one before returns, and the volume's answer time sets the rate. The loader refuses a period below 10,000 (`DEVICE_REPORT_PERIOD_FLOOR_US` in `crates/kestrike/src/host/config.rs`): twice the 5 ms the plan takes for one Report's service (`REPORT_SERVICE_US`), which holds an owner to 100 Reports a second. An owner of single reach sends no Report: its bring-up reads its shard record at this period, and once it serves, each view's read of that record renews its window ([On a local NVMe device](#on-a-local-nvme-device)). |
| `report_deadline_us` | 100,000 | A Report that is not certified this long behind its submission renews no window, and the owner gives it up. |
| `clock_error_us` | 1,000 | The host's clock error, which the loader's rule adds to what the window has to pass. No code enforces it. |
| `retry_max` | 2 | A bring-up whose driver refuses its periodic Report as unverified, out of range or unsupported more than this many times in a row ends held. |

The loader holds the window to the other times: `window_us` is above the
larger of `report_period_us` and `report_deadline_us`, plus
`report_deadline_us` and `clock_error_us` (`Bounds::new` in
`crates/kestrike/src/failover/bounds.rs`), and above `report_deadline_us`,
`view_us`, twice `store_deadline_us` and the longer of
`listing_deadline_us` and twice `store_deadline_us` together
(`Periods::within` in `crates/kestrike/src/host/duties.rs`). The loader
also refuses a `window_us` of 75,758,565 or more, which could reach the
lowest `detach_settle_us` that a zone's file can state, by the constant and
the clock rates of the zone's own check (`WindowFloor`), and a `registrant_max` of 1 or 2
(`PairCap`), which leaves a standby no room beside an owner and an ended
pair. It refuses a `report_period_us` below 10,000 by its key, its value
and the floor: a file that states 9,999 ends the start with
`the configuration is refused: DeviceReportPeriod { key: Field("report_period_us"), value: 9999, floor: 10000 }`.
A file with a shorter period that an earlier build loaded is refused so at
its next start; raise the period in the file before the new executable
starts. The zone's file repeats the four times and the two counts under
`owner`
([Configuration file](agents/reconciler.md#configuration-file)).

A Report leaves once a period, or where a Report takes longer than the period, as
the one before it returns. So a period of 10,000, the shortest that the loader takes,
gives at most 100 Reports a second, at rest and beside hits. At rest the owner sends
its volume no other command.

The sum with `view_us` is the rule POLL-WITHIN-WINDOW. The serving authority
defers a registrant that no record names for one serving window from the
submission of the first Report that lists it, and the poll of a view whose
volume record enrolls the pair ends the deferral. `Periods::new` admits only
periods under which that poll completes inside the window. The Report can be
submitted its deadline ahead of the registration, and the first view that
reads the enrollment is due one view period behind the submission of the last
view that missed it. The store calls of a job under way delay that view by two
store calls at most, and it then makes two store calls of its own. A listing
runs on a thread beside the store lane and delays no view; the check takes the
longer of its deadline and two store calls all the same. A standby registers only
behind its takeover write on the shard record. A Confirm, an Open or a journal
step of the former owner expects that record's earlier version, so behind the
takeover write such a job ends inside the deadline of its next write's first
ask. A write that the store throttles is asked again inside that same deadline
(AGAIN-BEHIND-THROTTLE in `crates/kestrike/src/storage/store/client.rs`), and
the view period is longer than two store calls and the call or the listing
ahead of them (`PeriodRefusal::Deadlines`). The rule holds while each Report
certifies inside its deadline, each store call returns inside the store
deadline, and the owner's lane and its own thread run.

The edge of this set is the Report deadline against the time in which the
volume answers a command. A volume that answers
every command later than the deadline returns no Report in time. The owner
then serves until the window of its last Report in time runs out,
`window_us` behind that Report's submission, and from there it serves
nothing, whatever the volume could still read. So a stretch of late
answers that lasts `window_us` always ends so, and a shorter one can, since the
last Report in time left up to a period ahead of the stretch. Behind the window's end the owner's
entry goes on reading `serving`, with the refusal `report-timeout`; the
owner sends no answer, so a get ends at its client, and it keeps its tenure and its
state, and the first Report that returns inside the deadline opens the
window again
([A serving owner whose Report has aged past the bound](runbooks/failover/RB-route-device.md#a-serving-owner-whose-report-has-aged-past-the-bound)).

<!-- figures: input -->
In simulation the session store's owner of 28
([How many owners a rate of changes takes](#how-many-owners-a-rate-of-changes-takes))
on a shared `ebs` volume ran under a window of 10,000,000 and a Report period
of 1,000,000, with a device that answers each command, a Report among
them, in the stated time for 30 s:

<!-- figures: input -->
| `report_deadline_us` | The device answers each command in | The owner |
| --- | --- | --- |
| 1,000 | 1.0 ms | served through |
| 1,000 | 1.1 ms | served to its window's end |
| 100,000 | 2 ms | served through |
| 100,000 | 150 ms | served to its window's end |

In the two rows where the window ran out the owner served again behind the
stretch's end, under the same tenure, and no cell lost a key. A volume that answers
some Reports in time and others late
renews its window with each one in time, and no cell held such a volume.

## Under a stated rate

An owner's file may hold the two rates its volume is provisioned for,
`volume_iops` and `volume_bytes_per_sec`, both or neither, and the loader
reads them. An owner on an `ebs` volume starts from them, and
`kestrike-inspect plan`, given the two or a file by `--config`, plans through the same function
(`Plan::starting`). An owner on `hdd` or on `nvme` whose file states either key
is refused at its start, by both keys: the two keys move no count of a plan
on those kinds, so the start refuses the statement. The rest of this section
states what the plan's rule derives from the two rates.

With both,
the plan takes its command table, its request slots and its buffers from one
rule: from the commands its driver keeps accepted at once, from the buffers
the plan grants and from those rates. State the provisioned figures and none
that the provider does not guarantee, and state them again where the volume
or its rate changes. One key without the other is refused by both keys. The
zone's adapter creates each volume as io2 with the IOPS of its spec, and the
spec gives the two figures for that volume's owner (`VolumeSpec::rates`):
the IOPS, and 0.256 MiB a second for each of them up to 4,000 MiB a second.

For an io2 volume of 64,000 operations and 4,194,304,000 bytes a second,
under a `report_deadline_us` of 100,000, the plan asks its driver for a table
of 192 commands: 128 for reads, 61 for writes, 1 for the metadata command and
2 for the reservation commands. It holds 128 gets and 32 puts, 160 request
slots, gives each of two clients 48 slots of its own, 16 of them for its puts,
and a session 112 with the 64 common gets.
At most 62 writes stand open at the device at once: the 61 write slots and
the metadata slot. Its
arena holds 1,024 read buffers of 65,536 bytes and 96 write buffers of
262,144 bytes, 16 maintenance buffers and 1,624 receive buffers: 125,829,120
bytes, 60 pages of 2 MiB.

A read command fills one read buffer at the most, and a read holds its
further commands at the device beside its first. The plan cuts the 262,144
bytes of a buffer into 1, 2 or 4 read buffers: the most of those counts that
the stated operations give for each 262,144 bytes of the stated bytes. The
commands that move the volume's stated bytes then number at most its stated
operations. This volume's 64,000 operations are 4 for each 262,144 of its
4,194,304,000 bytes, so its 64 MiB of read buffers are 1,024 of 65,536 bytes
and a read holds 3 commands ahead of its first: the record of the largest
object leaves in four commands at once, and a record of
65,536 bytes or fewer in one. A volume of 32,000 operations and the same
bytes reads it in two commands of 131,072 bytes. A volume of 16,000
operations and 4,000,000,000 bytes has 1.05 operations for each 262,144
bytes and reads it in one command, as an owner with no stated rate does. The
table's shares, the gets and the puts are those of whole buffers at each
count, so a read's commands take read commands that stand free. On `ebs` a
read that finds fewer free than it has commands waits until it finds them all,
the reads that come later wait behind it, and its commands then leave
together, ahead of each of them.

A volume of 256,000 operations and the same bytes has 16 for each 262,144. A
read there holds 7 commands ahead of its first, over the same 1,024 buffers. A
record of more than 196,608 bytes, which reaches its fourth buffer, leaves in
commands of 32,768 bytes, the largest object in eight. Every shorter one leaves
as on the volume above. Sixteen such reads take the 128 read commands, and a
further one waits for eight that stand free. At 128 gets of the largest object
no read buffer is spare: each get holds eight of the 1,024 until its client's
receipt, and a command that fails its check is read a second time only where a
buffer is free. Hits of 8,076, 8,192, 15,743 and 241,011 bytes in equal
parts at nine tenths of that volume ask 151,300 read commands a second, so the
128 carry them while a command takes 0.84 ms in the mean. Cut in four they ask
96,200, and 1.32 ms. Where commands take longer, waiting gets fill the 128
places and a further get ends `Pressure`; the program that asked may submit it
again.

The volume of 64,000 operations cuts a put in four at the most: a record of more
than 131,072 bytes leaves in write commands of 65,536 bytes on this volume, each
once its own fragments are in and checked, and the one with the record's header
leaves last. A body of 253,888 bytes arrives in 32 fragments, 8 to a command: its
first write leaves with fragment 16 and its last with fragment 32, where its one
write would leave. So each command of a get lies inside one write command. The writes
take no read slot, and a turn of the owner submits at most 16 of them where
one command carries a whole record and a turn submits 8.

On a volume that states 172,856 operations a second or more, and whose two rates
afford eight, a put of such a record that finds at most 16 other write commands
open leaves in eight: commands of 32,768 bytes, each in a write slot of its own.
The owner reads the count once for a put, as its second 32,768 bytes begin, and
counts the commands that other puts in eight have still to send. Beside 17 or
more, or with fewer than eight slots free, the put leaves in four. On an `io2`
volume of 256,000 operations, at nine tenths of its rate with one put in twenty
requests of four sizes, the 99th percentile of a put was lower with every large
put in eight than in four. With puts alone at that rate it was higher in eight: eight
fill the write slots, so the count of open writes decides. A put in eight that
this count chose was not read. One run each, by builds that cut every large put
alike.

Where such a volume has stood full of writes for a time, a put of such a record
leaves in one command in place of four: where at most one in 13 of the owner's
write slots is free, 4 of its 62, and the volume's score of full time stands at
16,000 or more. Each turn of the owner that begins with that few slots free adds
to the score 4 times the microseconds since the turn before it, each other turn
takes them away once, and one turn counts 1,000 of them at the most. The score
stays between 0 and 64,000. So where neither end cuts a turn short, it rises while
more than one part in 5 of the counted time begins full, falls under that part and
keeps its place at it. It moves over a pause of the owner as over 1,000
microseconds. Every part of the put would wait there for a slot of its own. A
burst that finds a low score leaves each put its parts, since the volume ends one
long command later than it ends short ones. The owner reads the free slots and the
score at the same place in a put, where it counts the commands that puts in eight
have still to send as taken, and the put keeps the form. A client's part of the
write slots counts commands, so one that sends large bodies to a full volume holds
241,664 bytes in a slot for 65,536.

An owner whose file states more than 2,980,000,000 bytes and at least 64,000
operations a second checks the bodies of its uploads and of its hits on one
thread beside its own, bound to a CPU on which it polls without rest
(`AttachShape::body_checkers` in
`crates/kestrike/src/storage/device/shape.rs`). Else the plan leaves
the checks to the owner's own thread. The thread beside it
holds its CPU at every load, so an owner whose file states fewer operations asks
none, whatever bytes it states. It checks each body on its own thread, which is
then its limit where large bodies fill the volume. Permit an owner that asks the
thread three CPUs: its own, one for recovery and one for the checks. The start takes the
thread's CPU in the host's table of owner budgets, as on `nvme`
([On a local NVMe device](#on-a-local-nvme-device)): one that no running
owner polls on and no running owner's check file names. So owners of such
volumes that start under one set of permitted CPUs take CPUs for their
checks that do not meet, while the set holds them. An owner that finds none,
with two CPUs or where other owners hold the rest, runs no body-check thread
and shares no CPU: it checks each body on its own thread and starts as
before, and its start and its plan name what it lacks. Permit the set three
CPUs for each owner that asks the thread and two for each other one. A start
that finds every CPU named takes one on which another owner checks. An owner
of an earlier build names its own CPU alone: while one runs on the host, give
each owner that asks the thread a set that no other owner is permitted.

It keeps free what its stated bytes fill in 172 ms: 40 ms until a step of the
store is asked and three calls of a store of 44 ms, the one that is out, the
view or publication that goes next and the step's own. Those are 721,420,288
bytes, which are 176,128 units and 10,547 objects of 68,400 bytes, and at most one part in 32 of the volume's own
units and object slots, 8,059 units on this volume of 1 GiB. Its
retired allowance is 12,092 units and its low-unit mark 14,109. These two are of
a plan that maps no device, and so is each mark
of this section that names no mapped volume. An owner's start over its mapped
volume keeps at the least what it keeps with no rate stated: on this volume an
allowance of 20,152 units and a mark of 22,169. The free-slot
mark holds the rest's slots above its share of the slots where that passes
the slots above the keys: one slot for each object of the rest. In a plan
with small places it is one for each unit of it, up to the 18,576 removals of
an owner that takes 108,000 fills a second, and at most one slot in 32 or the
7,016 slots above the keys where those are more. At 4,000,000,000 stated bytes
a second the figures are 688,000,000 bytes, 167,968 units and 10,058 objects, and
a volume of 21 GiB or more holds the units whole: 2,666 fewer objects of 253,888
bytes rest on it for that room alone. A plan of 200,000 keys there holds small
places, so its free-slot mark is 7,211, the share of 195 and 7,016 slots. Where
the same rates lay out a longer delta region
([The delta region of a volume](#the-delta-region-of-a-volume)), its units come
from the payload as well: on 64 GiB 823 fewer rest at 300,000 keys, over
65,539 delta blocks, and 3,954 at 956,874, over 262,147. A plan with no
stated rate keeps what 83,886,080 bytes a second fill in 80 ms, 1,638 units
and 98 objects, under the same bound of one part in 32. A stated rate
raises what an owner keeps free with none stated and never lowers it, units and
slots each. A mapped `ebs` volume therefore keeps 167,968 units, or one part in 16 of
its payload where that is less, under every
rate below 3,999,982,140 bytes a second. Where its file states
none, the volume can be of any speed, and its owner keeps what 4,000,000,000
bytes a second retire in 172 ms: 167,968 units and 10,058 objects, at most one
part in 16. Where a volume does not hold its marks with that room beside one largest
object, the plan tries again without the room, and can still refuse the volume.

<!-- figures: bound -->
That room has a cost and a limit. An owner of 956,874 keys that states
4,194,304,000 bytes a second rests 11,560 fewer objects than with a room of
80 ms where its slots bind, 12.1 in 1,000. Where its units bind it has 94,208
fewer, 5.7 in 1,000 of the payload of a volume of 64 GiB. The room is no bound
beside a slower store. The 172 ms hold the store's calls alone: the owner's
listing of the volume's attachments, one `DescribeVolumes` call each
`listing_us`, runs on a thread beside the store lane, and no step and no page
write waits for it. In simulation with a smaller room, beside a store slower than
the room counts, some PUTs found no free slot in the 60 ms that a PUT waits for one,
and were refused.

The units kept free cost hits where they are a large part of a volume: in simulation
a volume of 10 GiB that kept 78,125 units, 3 in 100 of its units, found fewer keys
than one that kept none, and one that kept the 0.47 in 100 of a volume of 64 GiB
found as many.

<!-- figures: input -->
The puts follow the volume's free slots as well. Here a volume's slots are
those of its keys and its spare ones: the slots above them wait for removals
and back no put. The plan holds one put for
each two object slots that the volume keeps free, 48 at the most, and a
volume keeps free the larger of its 64 spare slots and one slot in 1,024.
The figures above are those of a volume of 1,024 keys, which keeps 64 slots
free and so holds 32 puts. A volume of 98,304 slots, 98,240 keys, keeps 96
free and takes 48 puts. Its table is 179 commands: 128 for reads, 48 for
writes, 1 for the metadata command and 2 for the reservation commands,
since its 48 puts take 48 of the 96 write buffers and leave the write
commands the other 48. It holds 176 request slots, gives each of two
clients 56 slots of its own, 24 of them for its puts, and a session 120 with
the 64 common gets, and at most 49 writes stand open at the device at once. Its arena
holds 2,136 receive buffers where the smaller volume's holds 1,624:
134,217,728 bytes, 64 pages of 2 MiB. From 172,856 stated operations a second on
the owner holds a write command for each slot that its reads leave: over these
98,304 slots its table is the 192 commands of the driver's queue, 61 of them for
its writes, at most 62 writes stand open at the device at once, and its arena
holds 109 write buffers, 138,412,032 bytes, 66 pages of 2 MiB. The 61 are what
the queue holds beside the 128 reads, the metadata command and the 2
reservation commands. An owner of more keys also holds small puts and takes
more pages: over 600,000 keys of 1,024 bytes on 64 GiB 70 at 16,000
operations a second, 69 at 64,000 and 71 at 256,000, and as many at that
volume's most keys. On a full `io2` volume of 256,000 operations a second, at
nine tenths of its rate over objects of four sizes, the 99th percentile of a put
was higher with 48 write commands than with 61, one run each. The retired
allowance of either is the
units of two objects of the largest size for each put, and one unit, beside
the units of a plan with no stated byte rate. Its low-unit mark is that
allowance, one such object for each put and one unit. From 67,584 slots on a
volume keeps more than its 64 spare slots free, and the count rises with them, a put for
each 2,048 slots, to the 48 of 98,304 slots. A volume's layout is the same
under each count: every layout holds its 64 spare slots. Where the table
leaves the writes fewer commands than that, the commands bind. The 48 puts
take a table of 179 commands, which the need below gives a volume of 29,834
operations a second or more. A volume of 16,000 operations a second holds a
table of 96 commands, with 23 commands for its writes, and it holds 23 puts
at every count of free slots. A volume of 3,000 operations a second holds a
table of 18 commands, 5 of them for its writes, and 5 puts.

Where the driver keeps 48 of them, the same owner attaches once and serves
over the same arena with a table of 48: 34 reads and 11 writes, 34 gets and
11 puts. Four hits of eight commands take 32 of those 34 reads, where eight of
four do. A host whose volume gives a shorter queue therefore starts with
fewer requests in flight and the same memory, where that queue still holds
the 16 commands of the table of an owner with no stated rate; under a queue
below them the attach refuses.

The table is at most what the volume ends, at the lesser of its two rates, in
half the Report deadline less the 5 ms that a Report takes for its own
service, so that a reservation Report behind a full table returns inside that
half where the volume completes at its stated rates. That half is the rule's
target, and the rule promises no time of a Report. The 5 ms are a constant of
the code (`REPORT_SERVICE_US` in `crates/kestrike/src/storage/device/shape.rs`).
Each Report that was read on an idle `io2` volume returned inside them, and the
provider guarantees no such time.
Under the deadline of 100 ms
the table has 45 ms, and under a deadline of 10 ms or less it has none, so
the plan refuses every stated rate there. A volume of 4,000
operations and 131,072,000 bytes a second ends 22 commands of 262,144 bytes
in those 45 ms, and its table is 22. That table stands where the volume's
other rate, its need, the driver's queue and the plan's buffers hold as many
commands. A rate whose bound is under the table of an
owner with no stated rate is refused at the plan, with both numbers: under
that deadline the least rates that plan are 356 operations and 93,323,264
bytes a second, which end the 16 commands of that table. The bound holds for a volume that
completes at its stated rates: a Report that returns late renews no serving
window, so an owner whose Reports stay late serves to its window's end and
nothing behind it until a Report certifies, and keeps its state
([The serving bounds of an owner](#the-serving-bounds-of-an-owner)).

<!-- figures: input -->
The table is also at most what the volume needs to reach its rate: the
commands of 6 ms of its stated operations, rounded down, and no fewer than
the 16 commands of an owner with no stated rate. A volume of 16,000
operations and 4,194,304,000 bytes a second takes a table of 96 commands: 70
for reads and 23 for writes, 70 gets and 23 puts. A volume of 32,000
operations a second or more takes the 192 commands of the driver's queue, and
one of 2,833 or fewer the 16 of an owner with no stated rate. The need counts
the stated operations where the bound counts the lesser of the two rates,
since a volume ends small commands at its operation rate. The 6 ms are a
constant of the code (`RATE_NEED_US` in
`crates/kestrike/src/storage/device/shape.rs`): `io2` volumes of 16,000 operations
a second reached that rate in large commands with fewer open than the table
holds. The provider guarantees no such depth. Beside a full table of the plan's
shape each Report that was read, at stated rates from 356 to 32,000 operations a
second, returned inside half the deadline, and at 356 it left the least room. The
provider guarantees no such time. For commands of one
size that the volume did not join, a deeper table added no throughput on such a
volume, and it lengthens a Report's
wait on a volume that gives less than its rate: on one such volume a Report behind
a nearly full table waited past half the deadline
and returned inside the whole.

The rated plan of the example above keeps more of the volume free for its 32
puts than the plan of no stated rate keeps for its 4: its low-unit mark is
14,109 units, 57,790,464 bytes. The mark counts the plan's requests and puts,
so a rated plan of other counts holds another mark. A volume too small to hold an object of the largest size beside that
mark is therefore refused under those rates, by the sizing keys, and plans
with no rate where it holds that plan's layout and its lower mark. With 1,024
keys and objects of 253,888 bytes that is a volume under 42,323,968 bytes. A
plan of 48 puts keeps more free again: with 98,240 keys and objects of
253,888 bytes on a volume of 1 GiB it may hold 13,410 units retired, where the
plan of 32 puts may hold 12,092, and its low-unit mark is 16,435 units,
67,317,760 bytes.

With neither key the plan is the one this page states above: a table of 16
commands, 8 gets and 4 puts. **A volume that stands keeps its layout under every
rate and every queue:** its owner's start plans by the volume's record. So the plan admits
a volume laid out before a rate was stated under one, and the other way,
wherever the plan with the rate holds that layout and its marks, and a volume
under the least size above is refused under the example's rates. A new volume's
delta region follows the two rates
([The delta region of a volume](#the-delta-region-of-a-volume)), so a replacement
under a changed rate can take another layout. Plan the changed file over the
recorded layout ahead of the restart here as well, with
`kestrike-inspect plan --config <file> --layout '<words>'`
([A larger owner](#a-larger-owner) says where the words stand).

## What ends a full EBS volume first

This section is for the person who picks a volume for an owner whose cache is
full, so that each PUT of a new key evicts. Five things can bind, each in a
unit of its own. Work out your load in each row: the figure that it reaches
first is the one that the volume ends on.

<!-- figures: bound -->
| What binds | Its figure | What a full cache asks of it | More |
| --- | --- | --- | --- |
| The volume's bytes | The stated bytes a second. 4,194,304,000 are 16,253 PUTs of 253,888 bytes | The units of each PUT and the bytes of each hit, one unit for each journal block, and a pass's units | [Under a stated rate](#under-a-stated-rate) |
| Its operations | The stated operations a second, 64,000 on that volume | One for each command of a hit's read and of a PUT's write, 4 and 4 for a body of 253,888 bytes there, one for each PUT's journal block, and a pass's commands. A volume that joins commands that adjoin counts fewer | [The commands of one record](#the-commands-of-one-record) |
| The journal's room | The blocks of two passes. By the start's count for a volume that states no rate, which takes in the walk of the slots, two passes over 1.53 million objects fill 16,387 blocks at 3,380 a second, and a new volume takes up to 262,144 ([The delta region of a volume](#the-delta-region-of-a-volume)). The line `journal` of `kestrike-inspect plan` counts by the same rule | Two records for each PUT that evicts, in blocks that leave before they are full at a moderate rate | [How a tenure ends](#how-a-tenure-ends) |
| The certified end | 2,048 blocks above the end that the store last recorded: 0.85 s at 2,400 blocks a second | The same blocks, for as long as the store takes to record a new end | The passage on a slow store, below |
| The owner's one thread | The plan keeps free slots for up to 108,000 PUTs of 4,096 bytes a second, which is no measured limit of this volume. The plan asks a second thread for the checks of the bodies where the file states more than 2,980,000,000 bytes and at least 64,000 operations a second. What one thread carries of large bodies is not known here | Each PUT | [Under a stated rate](#under-a-stated-rate) |

Past the first two a request takes longer. Past the journal's room and past
the certified end a PUT waits and then ends refused, with none of its bytes
sent but those ahead of READY, and the caller sends it again.

**On a volume of 16,000 operations a second with a standby, one operation a body
is the most and no plan.** A standby's host is attached to the volume beside the
owner's. The bodies, the hits, the journal's blocks and the passes take from the
same stated operations. One `io2` volume of that rate was read full and evicting,
with PUTs of 8,076, 8,192, 15,743 and 241,011 bytes in equal parts by count and
the second host attached and idle. A bare program sent each large body in four
pieces and each small body alone, and the owner was held to nine tenths of that
program's rate: not met, in each of three readings. The client of these readings
sent the three larger sizes behind the owner's answer to each, where the product's
client sends their first fragments ahead of it, so the product may stand lower. No
burst was read. With one host attached, a bare program whose writes the volume
joins wrote more than the one above; it was not read with two. No volume stated
between 16,000 and 256,000 operations was read with two hosts. Read your own
volume while it is full and evicts, with the second host attached, and plan below
that reading. Do not use `measure-host run` for this: it writes over the whole drive
and evicts nothing.

**A new network volume can be slower than its neighbour.** Of `io2` volumes of one
size and one stated rate, made in the same minute for the same host, some took
much longer for a single write than others, and with the same number of commands
open gave fewer operations. Some of the slow ones turned fast within one minute, a
while after they were made. Others stayed slow for as long as they were watched, and writing
the whole volume once did not change that. This is what was seen and no promise of
the provider. To see it, divide the time of the writes by their count in the
provider's minutes (`VolumeTotalWriteTime` over `VolumeWriteOps`) where it states
both, or time single writes at a low rate ahead of the owner's first start. In the
minute in which a volume turned fast the provider also stopped stating its
`VolumeQueueLength` and its `VolumeIdleTime`. What helps is a second volume: make
more than you need, let them stand for some hours, and give the owner the
fastest.

**A slow store ends such a volume while its journal has room.** The bound of 2,048
blocks above the certified end is the same on every volume of 2,048 keys or more. At
2,400 blocks a second an owner fills it in 0.85 s, and it asks its next step 1,024
blocks ahead, 0.43 s. In simulation an owner at that rate had PUTs refused once a
call of the store took longer than its steps left it, with blocks of the region
free. So
neither a shorter pass nor a larger volume mends it. A store that answers
sooner does, or fewer blocks a second.

<!-- figures: input -->
**A step of load can be refused in part while the pass is late.** In the simulated
cases of `host::plan::tests::pace` the journal took the records of each fill through
a step of 4 s from 900 blocks a second to 3,960 over 1,532,000 objects, and to 6,000
over 968,000. The objects are a count that the case gives the pass, which walks the
slots faster than the plan does. No client's PUT ran there, and no case holds a higher
step.

## On a local NVMe device

On a device of the kind `nvme` the plan takes the same rule with neither
rate key: a local drive sends no reservation Report, so the commands its
driver keeps are the one bound on its table. The plan asks the driver for 2
queue pairs and a table of 192 commands: 168 for reads, 23 for writes and 1 for
the metadata command. An owner of one range of a drive asks 2 pairs as well, at
every count of ranges. The drive gives half of its rate to its queues of odd
number and half to those of even number, and an owner's two pairs are one of
each, so each owner reaches the whole drive. With one pair each, the owners on
queues of one parity fell short of the operations asked of them where more owners
stood on that parity than on the other; with two pairs each, all did alike. An
owner
alone on its drive starts each read and each fill over the pair with fewer
commands out, so it uses both halves from the first command. An owner of one
range does the same, but for a read of at most 4,096 bytes, which a hit of up to
4,096 bytes asks while the owner keeps the record's last bytes in memory: it goes
over the first of the two pairs, and over the other only while 72 commands stand
out on the first. The first pairs of a drive's ranges are odd and even by turns,
and a read or a fill that finds both pairs alike takes the first, so owners that
each have few commands out share both halves of the drive. A busy owner of
small objects beside idle ones pays for that, since the other half stands idle
until 72 commands are out: in one reading of an owner alone under this rule, its
hits of one page came later than over both pairs. It holds
168 gets and 23 puts, 191 request slots, gives each of two clients 53 slots of
its own, 11 of them for its puts, and a session 137 with the 84 common gets. At
most 24 writes stand open at the device at once: the
23 write slots and the metadata slot. Its arena holds 288 read buffers and 64
write buffers of 131,072 bytes, 16 maintenance buffers and 2,048 receive
buffers: 85,983,232 bytes, 41 pages of 2 MiB. On `nvme` the owner takes 32
datagrams in a poll and sends as many.

Of those receive buffers 992 hold the bytes of puts. A client sends up to 16
fragments of a put of two fragments or more ahead of READY, so the 23 puts take
at most 368 buffers with them. They are part of the 32 fragments of each put's
window, so they add no buffer. The port asks for a receive ring of up to
1,024 datagrams.

A record of one page, as an object of 1,000 bytes gives, shares its write
command with others. Such records take adjoining units of one part of the
payload, up to 32 in a row, and those that wait together go out as one command
of at most 131,072 bytes. The newest command stays open for more pages while
three joined commands stand at the device; with fewer it goes in the turn that
opened it. A record of two pages or more is a command of its own, or two past
131,072 bytes. A get reads a record by the cut its put wrote: each of its
commands begins and ends where a write command did, or at the record's end.
Both write commands of a record past 131,072 bytes hold for the body's last
fragment and go in the turn that takes it, where the table has room for two.
The count of three is that of an owner alone on its drive: each
of two owners keeps 2 out and each of three or four 1, by its own commands alone.
An owner whose neighbours rest keeps its count until it starts again.
With its count out and fewer than three, such an owner keeps the newest command
open until it holds four pages or 25 us have passed since it opened, and then
sends it, so one slow write does not hold the owner's later pages back.

An owner of this kind writes its new records in 8 places of its payload at
once from a payload of 48 GiB, in 4 from 24 GiB, in 2 from 12 GiB and in one
below (`part_count` in `crates/kestrike/src/storage/extent/parts.rs`), and its
start names the count on its error stream. A drive takes writes in two halves
that alternate every 1 GiB, and the fewer places its owners write in, the more
often all of them stand in one half: on one drive, the 99th percentile of raw
writes was higher in three places than in eight. So give an owner of a shared
drive 48 GiB of payload where the tail of its uploads matters.

The gets of this kind are counted by bytes. A get reads once its record's
bytes fit under the 7,300,000 bytes of records that the drive reads for the
owner at once, and while fewer than 168 gets hold a read. The kind's row holds the
7,300,000 bytes for the drive, and the rule divides them among the owners that
share the drive: 3,650,000 for each of two, 2,433,333 for each of three and
1,460,000 for each of five. One drive of this kind, shared by three owners, read
nearer to its own rate at 4,096 bytes under this rule than with 72 gets an owner.
A get
that fits no more keeps its request slot and waits with its deadline running,
a get of at most 16,384 bytes of record in one list and a larger one in
another, each list in order of arrival. It starts when the reads that end
leave it room, and a get whose record passes the whole limit starts when the
drive reads no record. A get that joined a fill and waits in a list behind the
fill's end reads only the version it joined: where the owner finds no live
object for the key when room comes the get ends `Missing`, and where it finds
another object than that version, a later put's or another key's under the
same 64-bit fingerprint, the get reads nothing: it ends in pressure with
status 7 where the owner's read reaches its comparison of the version, and
otherwise as the owner's limit or failure that ended the read first ends any
get.
A get gives its bytes back when the drive has delivered
its record. It keeps its place and its read buffers until its client's receipt,
up to 500 microseconds behind the last fragment where its client is not held
up. So a client that answers late holds places and buffers of the owner and
none of the drive's bytes. The table's 96 commands beyond the 96 of one queue
pair are read commands, so the 23 writes and the 23 puts are those of a table of 96. A get
of one read command keeps one read buffer and a get of more keeps up to 3. The
largest object is read in two commands, and the 288 buffers hold 168 gets of
which 120 read two. A get that finds too few buffers free waits in its list as
one that finds no bytes does. The 32 read buffers above the 256 of the earlier
plan add 4,194,304 bytes to an owner's arena, and 12,582,912 to those of three
owners of one drive.

A drive that stops or slows costs the owner hits by that same count.
While it answers no command, 168 hits wait for it. At most as many again wait
for a place, each for 3 ms, and are refused then (status 7), and each further
one is refused at once, so no queue older than 3 ms stands behind the stop. While it
answers each command in a time `t`, the owner
serves at most 168 hits in each `t`: 98,800 a second at 1.7 ms and 70,000 at 2.4.
In simulation at half of the drive's rate no hit was refused at either time, and
at nine tenths some were. A drive under a stated load of a half keeps
room for such a time. INVALIDATEs wait for no drive.

An owner on `ebs` holds fewer INVALIDATEs through a stop. Its journal keeps 8
blocks in all that are not yet durable, the open one and those of the write under way
among them. Where the volume states both of its rates and its delta region holds
8,192 blocks or more, as from 2,048 keys on, it keeps 32. While the
volume takes no write
the INVALIDATEs fill those blocks, and one past them gets no answer until it is
asked again behind the stop. A volume with 32 blocks answers more of them through a
stop than one with 8. State
both rates of a volume whose service purges, and give it 2,048 keys or more.

Each of the 23 puts has a waiting place for a free run of units, as each of
the 4 puts has on `ebs`.

An owner on a local drive puts the store's table into the path of its
reads. Its shard record is of single reach, and its serving window is the
one that each view's read of that record opens (`Duties::viewed` in
`crates/kestrike/src/host/duties.rs`; RECORD-WINDOW in
`crates/kestrike/src/failover/serving.rs`). A view whose read of the shard
record fails closes the window at the instant the read was sent. The owner
sends its next view 1 ms later (`VIEW_RETRY_US` in
`crates/kestrike/src/host/duties.rs`), and behind a second failed view in a
row it waits for the view period. So a lone failed
view costs little more than 1 ms of reads, a second one behind it a view
period, 50 ms at a `view_us` of 50,000, and an outage of the table costs its
own length and up to a view period more. `window_us` adds nothing
against a failed read: it counts only where the store answers nothing at
all. An owner on `ebs`, whose window its reservation Reports renew, answers
its hits through the same outage
([The serving bounds of an owner](#the-serving-bounds-of-an-owner)).

In simulation the session store's owner of 28 on `nvme` served nothing until the next
view behind each lone view that failed, and for the length of an outage of the
table, in which it published next to none of the changes that it was offered. The
same owner on `ebs` completed every GET of an earlier run of each. Each owner kept
its tenure and its keys. No device and no provider's table ran, and no row
held an owner of reach `Attached`.

An owner of this kind checks the bodies of its uploads and of its hits on three
threads beside its own, each bound to a CPU of its own, on which it polls
without rest. The kind asks the three (`AttachShape::body_checkers` in
`crates/kestrike/src/storage/device/shape.rs`), and the start takes their
CPUs in the host's table of owner budgets, under the lock it takes its own
CPU under (`OwnerBudgets::enter` in
`crates/kestrike/src/bind/owner_budgets.rs`). Of the CPUs the owner is
permitted that no running owner polls on and no running owner's check file
names, the lowest stays with the recovery helpers and the store lane, and
the three highest of the owner's node take one body-check thread each. The
start writes the three into a file `budgets.<n>.checks` beside its entry, so
owners that start under one set of permitted CPUs take CPUs that do not
meet while the set holds them: two owners of a local drive under a set of
ten take four each, and their helpers run on the other two. So permit an
owner of a local drive five CPUs: its own, one for recovery and three for
the checks. Three such owners on one host take nine CPUs for their checks.
An owner that finds four runs two body-check threads, one that finds three
runs one, and one that finds two runs none and checks each body on its own
thread, as an owner of `hdd` does. An owner that finds a CPU for its helpers
and none for its three threads, where other owners' check files name the
rest, runs one thread on the CPU that the fewest of those files name. The more of
the three threads an owner runs, the sooner the last verdict of a fill stands
behind the hand-over.
An owner with fewer CPUs starts as before. Its start names what it has on
its error stream, as
`body checks: 2 of 3 threads on processors of their own, [5, 6]: no further processor is free beside the owner's and the one of its recovery helpers`,
its plan names the same (`Plan::body_check_shortfall`), and each thread
that runs carries the name `body-check`, or `body-check-<k>` for owner k of a
process of several. Such a process gives each of its owners a share of its
permitted CPUs, and its start is refused where a share holds fewer than five
that no running owner polls on and no check file names. An upload of one fragment is checked on
the owner's own thread, in the turn that takes it. Each fragment of a longer upload goes to
the thread that owes fewer bytes of bodies. The threads check the hits as well,
one part of a hit ahead of each fragment, and two idle threads can take one
large read in halves. An owner of a build
that writes no check file names no check CPU, and a start beside it says so
and counts none for it: until each owner of a host runs a build that writes
the file, give each owner of a local drive a set of five that no other owner
is permitted.

Its low-unit mark is 20,468 units where the mark of an owner of 4 puts is 18,386,
both under an `object_bytes` of 253,888. Each holds the 16,119 units that a mapped
kind keeps over a volume of this size for removals that wait for their certified
end, one part in 16 of the payload. That part is the whole reserve of a table
under 241,344 slots on `nvme`, 160,928 on `ebs` and 21,712 on `hdd`, and of a
payload under 4,031,248, 2,687,488 and 362,800 units. A larger volume keeps
what its kind's rate retires in 172 ms: 15,084, 10,058 and 1,357 slots and
251,953, 167,968 and 22,675 units. What an `ebs` volume keeps whose file states its
bytes stands in one place, [Under a stated rate](#under-a-stated-rate). The mark falls with `object_bytes`,
since the plan builds it from the units of the largest object. So fewer
objects rest on the volume than the table above gives, and the plan refuses a
volume whose units do not hold the mark and one largest object beside it.

**What a slow drive costs an owner's puts.** A put holds its place at the
owner from its BEGIN until its object is published, and that waits for the
write of its body. So a drive whose writes are slow and do not fail slows the
puts and by itself refuses none: in one write time a client publishes at most its
11 puts, and two clients together 22 of the owner's 23. The ceiling of an owner with
two clients is so 1,100 a second at 20 ms a write, 440 at 50 ms and 110 at 200 ms.
In simulation none was refused so. With the journal full beside them a put took up to
two write times. A client's further put waits at the client, and ends `NotStarted`
where its deadline comes first. The same rule holds on `ebs` and on `hdd` at their
own counts of puts, and on `hdd` a put past the client's count ends `Failed` with status 7. Act on the drive: a restart of
the owner meets the same one.

**What a slow store costs an owner.** What a removal frees returns once the
store has acknowledged a certified end above it, so the reserve has to last
through the store's calls. An owner asks for the step at 40 ms of removals,
and three calls can pass before it ends, so 172 ms carry a store that answers
a call in up to 44 ms at the kind's rate. An owner on `nvme` keeps 8,068 slots
and 134,766 units more for it than for the 80 ms it is told, 526 MiB of a
drive. Beside a slower store a full owner runs out of free slots or units: its
PUTs stand together, each up to 60 ms, and then end failed with none of their
bytes sent but those ahead of READY. At nine tenths of the kind's rate that wait carries a store of up
to 69 ms a call, and beside a slower one a full owner refuses fills. So does
an owner whose reserve is one part in 16 of a smaller volume, sooner the
smaller the volume is. An operator sees it in the host's
report, where the entry's `holdings.free_slots` or `holdings.free_units` falls
toward zero, and at the clients, as uploads that take up to that wait or end
`StoragePressure`. The recovery line's `slow-store-calls` counts calls above
150 ms alone, so it says nothing of such a store. No period of the configuration refuses such a
store: a longer `view_us` admits a longer `store_deadline_us` (`Periods::new`
in `crates/kestrike/src/host/duties.rs`), and the reserve follows neither. An
`ebs` volume that is mapped to no kind and whose file states no rate keeps the
removals of 80 ms.

**What small fills ask of a local drive.** The mark counts the kind's rate in
objects of 68,400 bytes, 87,700 a second. A local drive takes small fills
faster, and each fill on a full table takes a free slot. So on `nvme` the
free-slot mark follows the fills. The owner reads their
rate each 20 ms, and maintenance keeps free the slots that they take in 132 ms,
three calls of a store of 44 ms, where those are more than the mark. It keeps at
most one slot in 16. At 250,000 fills a second those are 33,000 slots, and a
table under 528,000 slots meets the one in 16 first. At the kind's rate the
mark stands as the plan sets it, and it falls back to that within two readings
once the fills slow down. The bound of one part in 8, past which the hand takes
marked objects, goes by the plan's mark alone. On `ebs` and on `hdd` the mark never
moves, and on no kind do the free units follow.

Beside a store of 40 ms a call a full simulated owner of 956,874 keys takes 250,000
fills of 1,000 bytes a second and refuses none
(`host::plan::tests::limit::a_full_drive_at_250_000_small_puts_a_second_beside_a_store_of_40_milliseconds_refuses_none`).
While that rate stands the owner rests fewer objects, which costs it some hits.

The line `rest` of `kestrike-inspect plan` prints the limit as
`fills_a_second`: 453,090 for an `nvme` owner of 956,874 keys on 24 GiB. Above
that rate, or beside a slower store, a full owner refuses fills: a put that finds
no free slot waits for one, up to 60 ms, and ends `StoragePressure`. The
first removals of a burst are not back for two calls or more, so until then it
has the mark's own slots alone: 18,822 on that table, 75 ms at 250,000 fills a
second.

On `nvme` that room is a sixteenth of a payload under 15.38 GiB and 984 MiB of
a larger one: 1.53 in 100 of a volume of 64 GiB and 0.26 of one of 400 GB. A
reader that spreads its gets evenly over keys of 253,888 bytes loses the most
where those keys just fill the volume: 1.51 in 100 of its hits at 64 GiB and
0.26 at 400 GB, by the same count. It loses none
where they take 98 in 100 of the volume or less. An owner that kept no such room would come to hold
more small bodies beside large ones.

Bodies that step up in size meet that wait. In simulation an `nvme` volume near full
whose bodies stepped from one unit to four by turns with bodies of one unit
published less than it was offered. No PUT was refused: each waited at
its place for a free run. While bodies of one unit still come, the low-unit
mark does not mend it. Where the bodies of four units came alone the mark made
their room.

One client that keeps every get of its session under way takes the volume's
rate, and the hits of the others wait behind those commands: their count over
the rate. The plan's commands bound that
wait at 4.3 ms on a volume of 16,000 operations a second. In simulation no request
of another client was refused, and while all loads
together stayed under the volume's rate the others' hits took little longer. On
`nvme` the others wait for the owner's turn instead.

Where the driver keeps 48 commands, the same owner attaches once and serves
over the same arena with a table of 48: 36 reads and 11 writes, 36 gets and
11 puts. Where it keeps 24, the table is 24: 16 reads and 7 writes, 16 gets
and 7 puts. A driver that keeps fewer is refused at the serving gate.

A client that uses a session's slots asks for them and holds the receive
buffers they take
([the receive buffers of a session's gets](client-host.md#hugepages)). An
earlier build refuses a configuration that holds either key, so take both
out before one starts
([the way back](agents/hosted-client.md#the-way-back-from-a-stated-rate)).

An owner's file may state the key `owners`, a count of the owners that share
its drive. A file without the key names one owner, and the plan admits at
most 8 on `nvme` and 1 on `ebs` and `hdd`. With n owners above one, one
process runs them (`crates/kestrike/src/host/owners.rs`): one thread holds
the drive's controller, and owner k serves range k of n of the drive on a
thread of its own, under the state directory `owner.<k>` and at the
endpoint number plus k. `volume_bytes`, `keys_max` and `engine_bytes` are
one owner's, so n owners take n times the arena, the engine's budget and the
five processors of one owner: its thread's, its recovery helpers' and its three
body-check threads'. The process's permitted CPUs are dealt out in turn, so
owner k holds the k-th of each n in their sorted order
(`share` in `crates/kestrike/src/bind/owner_budgets.rs`), and a start whose
share holds fewer than five free ones is refused by the owner's index. Each
owner's `volume_bytes` lies inside its
range. The recovery share is n times the kind's over the n owners. Behind a
kill that left the mark of the boot in the drive's directory, start with the
old count of owners first, until a start's line ends
`the next start goes on`, and change the count then: a start with the count
lowered to one asks the host's table ahead of its lift, and on a host short of
memory the ended owners' files refuse it there each time. The
plan's 8 is a bound, and
[How many owners a local drive takes](#how-many-owners-a-local-drive-takes)
gives the counts to take for a drive. A program that plans one owner over the
whole drive refuses a file that states more.

### How many owners a local drive takes

Take the count of the smallest objects that carry the load. In trials on local
drives one owner more than the count of a row added nothing, but for the 8, which
is the most that the plan admits:

| What the drive serves | Owners | What limits the row at that count |
| --- | --- | --- |
| Hits of 1,000 and of 4,096 bytes | 4 | The drive's own command time |
| Hits of four sizes from 8,076 to 241,011 bytes | 2 | The drive |
| Fills of the same four sizes, alone or 5 in 100 beside hits | 3 | The owner's own work beside a body's fragments, which takes longer than the bar leaves. The 99th percentile misses the bar at every count |
| Fills of 1,000 bytes, as many as the drive takes | 8, where the host's network interfaces admit them | The owner's thread. The 90th and the 99th percentile miss the bar |

The row on fills of 1,000 bytes speaks of a drive at its full rate. For fewer fills a
second count the owners by the line `journal` of the plan
([What to buy](#what-to-buy)).

For small hits take no odd count above one: with five owners three of them
waited longer for the drive than the other two. The counts rest on trials of
one pair of runs each, owners beside the raw drive. Hits of 4,096 bytes with four
owners were also read in ten pairs. The entry of 2026-12-30 in
[the decisions](DECISIONS.md) that opens "Small hits of a local NVMe drive take
four owners" holds the decision. A drive of
small objects can need more owners for its keys than for its rate:
`carried_objects` of the plan is the most objects of one `nvme` owner that takes
PUTs at any rate
([How many objects an owner keeps up with](#how-many-objects-an-owner-keeps-up-with)).

### What a host needs for several owners of one drive

No shipped program starts more than one owner over a drive, so size no host
in service by this section. It states what the plan and the binds of this
tree take for each owner of one `nvme` drive:

| For one drive | 2 owners | 4 owners | 8 owners |
| --- | --- | --- | --- |
| Network interfaces, the host's own among them | 3 | 5 | 9 |
| IPv4 addresses, the host's own among them | 3 | 5 | 9 |
| Processors, one for the thread that holds the drive | 11 | 21 | 41 |
| Pages of 2 MiB for the arenas | 82 | 164 | 328 |
| Pages of 2 MiB with the page of the thread that holds the drive and the native environment's heap | 85 | 168 | 333 |
| Bytes of the three budgets of all owners, on a drive of 5,625 GB with no `engine_bytes` stated | 8,009,837,006 | 18,072,855,292 | 38,198,867,280 |

- **Interfaces and addresses.** Each owner takes one interface with one
  address, bound in a directory of its own
  ([the state root](runbooks/failover/RB-bind-volume.md#the-root-of-a-drive-that-several-owners-share)).
  The owners share one base UDP port, so a client tells them apart by
  address. Behind these binds one `init` of a lab build over the owners'
  configuration writes the host key and the assignment of each owner's range
  into each `owner.<k>`.
- **Processors.** An owner of a local drive asks five: one to poll on, one for
  recovery and three for its body checks. The check of a process of several
  owners asks the same five of each owner's share (`OWNER_PROCESSORS` in
  `crates/kestrike/src/bind/owner_budgets.rs`), and no two owners of the
  process share one. The thread that holds the drive takes the processor that
  the process stands on, by an entry in the host's table, and the threads of
  the process's lines share it. A host that keeps a processor for its own
  threads needs one more than the row states.
- **Pages.** 41 for each arena, at the sizes this page gives for `nvme`. Each
  arena stands whole on one memory node. The thread that holds the drive maps
  one page more, on node 0. The native environment's heap takes
  1,974,208 bytes for its probe and 622,016 for each owner's port: 2 pages
  for 2 owners, 3 for 4 and 4 for 8. The bind of each owner's interface refuses a host
  with fewer free pages than the sum
  (`crates/kestrike/src/host/owners_fit.rs`).
  A killed owner's files keep its pages until a start of that owner lifts its
  mark or the host boots, so each start of a neighbour asks its own of what
  those files leave free. Its budgets count for the host's memory as long, and
  its processors are free at once.
- **Memory.** The bytes are the plan's at the most keys that each range
  admits: the engine budget, the start's allowance and the capture's headroom
  of each owner. The allowance holds what a replay of the whole delta
  region can leave standing, and that region has its full length from 16,384
  keys on
  ([The delta region of a volume](#the-delta-region-of-a-volume)).
  The start of several owners holds the sum against the memory that the host has
  in all, less what running owners entered. It does not read what other
  processes hold (`MemAvailable`), so on a host that runs more than its owners
  leave room for them.
- **Queue pairs.** The owners share the pairs that the drive's controller grants
  in equal parts, and a drive that grants fewer than one an owner is refused.
- **Restarts of one owner.** On a host with no IOMMU an owner starts once in
  a process, since the file of its arena stands until the drive closes. Behind
  its first end, a planned roll among them, its range serves nothing until the
  process starts again, and that ends every owner of the drive
  ([one owner of several](runbooks/failover/RB-hold-device.md#one-owner-of-several-that-share-a-drive)).
- **An unanswered command.** One owner's command that the drive leaves
  unanswered ends its neighbours' service too, 30 s behind that owner's end,
  since only the disable of the drive's controller ends the command.
- **Room for its writing places.** An owner of a local drive lays new records by
  turns at eight places of its range where the range holds 48 GiB of payload or
  more, at four from 24 GiB, at two from 12 GiB and at one below (`part_count` in
  `crates/kestrike/src/storage/extent/parts.rs`). The plan admits each. Give each
  owner that fills hard the larger range. On a full drive, at nine tenths of the
  fills that it takes, the drive stood still again and again under three owners of
  40 GiB that wrote at one place each, and every owner's fills waited. It stood
  still less often under two owners of 60 GiB at eight places each, and under three
  of 40 GiB at four places each. A fill's 99th percentile was lower with four places
  than with one. One run with four places and one with one also met a long wait of
  the drive, which does not hang on the places. Owners of 12 to 24 GiB, at two
  places each, were not read. At half of the drive's fills a drive stood still under
  three owners at one place each as well, and a lower rate was not read.
- **Reads of the store at a start.** A first start reads the volume record of
  every other layout of the drive, one behind the other: 34 for a range of two,
  28 for a range of eight and 35 for a whole drive whose name has 14 digits. A
  restart makes those reads only where the local records in the drive's root
  directory and in each `owner.<k>` below it do not show its own layout alone.
  It does not see an owner of another layout that kept its state under another
  root directory; that owner's own first start read this layout's records.

The instance types bound the count twice, by interfaces and by processors.
The last column is the lesser of the interfaces less one and of the
processors less one over five. The column counts no drive: one drive takes 8 owners
at most, so a host of a larger count divides them among its drives.

| Type | Interfaces | vCPUs | Drives | Owners that the host's interfaces and processors carry, at most |
| --- | --- | --- | --- | --- |
| i9g.2xlarge | 4 | 8 | 1 | 1 |
| i9g.4xlarge | 8 | 16 | 2 | 3 |
| i9g.8xlarge | 8 | 32 | 4 | 6 |
| i9g.12xlarge | 12 | 48 | 2 | 9 |
| i9g.16xlarge | 15 | 64 | 8 | 12 |
| i9g.24xlarge | 15 | 96 | 4 | 14 |
| i9g.48xlarge | 24 | 192 | 8 | 23 |

The first three figures are the provider's
([Specifications for Amazon EC2 storage optimized instances](https://docs.aws.amazon.com/ec2/latest/instancetypes/so.html),
read on 29 December 2026). So 2 owners of one drive fit from an i9g.4xlarge
on, 4 from an i9g.8xlarge on and 8 from an i9g.12xlarge on. Where every drive
of a host is divided the interfaces end the count: the 4 drives of an
i9g.24xlarge take 3 owners each and leave 2 interfaces, and the 8 of an
i9g.48xlarge take 2 each and leave 7. The table is arithmetic: it bounds
neither memory nor network traffic, and no run on such a host stands behind
it.

With no `engine_bytes` stated 2, 4 and 8 owners of a drive of 5,625 GB hold at
most 1,062,757, 1,449,930 and 1,643,512 keys each, and that many objects of
1,000 bytes fill under 1 in 100 of the drive. So state the key for the share
of its range that small objects are to fill. Each owner more adds its fixed
bytes, so the same share asks more memory in all of 8 owners than of 2. The shares
are of the 8 ranges, or of the 2, and not of the drive as it is sold: a range is a
whole count of GiB, so the ranges leave a part of the drive. The budgets are those at
the least engine budget. The file below states 1,048,576 bytes more for each owner,
and each owner's three budgets are larger by that at the least:

| Objects of 1,000 bytes at rest on, of the ranges | `keys_max` of each of 8 | The least engine budget of each | Three budgets of each at it | Of all 8 | Of 2 owners in all |
| --- | --- | --- | --- | --- | --- |
| 10 in 100 | 17,156,318 | 2,769,665,392 | 18,241,225,828 | 145,929,806,624 | 113,900,526,416 |
| 50 in 100 | 85,733,188 | 13,170,060,656 | 68,833,323,051 | 550,666,584,408 | 510,703,764,910 |

A file for the 8 owners states `owners` as 8, `volume_bytes` as 702,227,152,896,
`object_bytes` as 1,000, the row's `keys_max`, the least at which the owner's start
rests one object on each 4,096 bytes of the share, and an `engine_bytes` 1,048,576
bytes above the row's, the
room that [A larger owner](#a-larger-owner) asks above a least value. That is
12,100 keys above the objects, for the slots that the plan keeps free. Where small
fills ask more slots within 132 ms than the plan keeps free, the owner keeps more
and rests fewer objects. In both
rows an owner of the 8 holds more entries than the 10,009,740 whose paced writes
fit the roll cap, and in the second more than the 60,058,563 of the capture
ceiling, by the counts of that section.

An owner of the second row fits no i9g.2xlarge, alone on it or not: its three
budgets are 68,833,323,051 bytes, and that type has 65,536 MiB, 68,719,476,736
bytes, of which its kernel and the hugepages of the owner's arena take their
part first (the sizes are the provider's, by `describe-instance-types`).
An earlier build, whose charge counted no runs of a journal block
([The runs of a journal block](runbooks/failover/RB-rollback.md#the-runs-of-a-journal-block)),
asked about 65,543 MB for it. Give an owner of so many keys an
i9g.4xlarge, of 131,072 MiB, or fewer keys. Ahead of the first start of this
build on a host that an earlier one served from, hold the sum that
`kestrike-inspect plan` prints against the host's `MemAvailable` with its owners
stopped.

A local drive reads a stretch of its bytes more slowly once its reads have
touched the stretch often enough since the bytes were written, and more slowly
again past a second, higher count. The count that fits the falls read so far is
one of 64 KiB blocks touched, whatever the length of a read. Pages at rest in the
stretch fall with the pages that are read. With hits of one and two pages requests
also waited past the count, where one-page reads of the raw
drive kept their rate. A write of the bytes, at the same place or another,
brought the full rate back for what was written and for nothing else, and a
volume that lay idle kept its rate. This was read on two drive types.
What the drive does inside is not known, nor is the count of another drive type.

On `nvme` a volume can write a much-read object once more in place. It starts
with these rewrites off, no owner program turns them on, and an owner whose
rewrites are off counts no read and holds no table for it. None may turn them on
before the three conditions hold that stand at `Volume::rewrite_in_place` in
`crates/kestrike/src/storage/volume/rewrite.rs`. The pages of a rewrite that the
drive fails take no further put while the volume stays attached. While they are on,
the owner counts, for each object, the 64 KiB blocks that its read commands
crossed since the object's bytes were written, repeats and its own second
reads of a failed command included. It is a count of reads and protects no
cell of the drive. The count begins at the call that turns the rewrites on.
Where the volume had ended a read or loaded an object warm by then, the owner
reports the touches before the call as unknown and never as zero.

At 14 touches for each page of its extent (`PAGE_TOUCHES` in
`crates/kestrike/src/storage/volume/touches.rs`), under the count at which a
drive's rate fell, an object
is written once more in place, and again behind each further 14. The first time
behind its fill, or behind a start, can come sooner: its slot and the tenure draw a
count below the whole that is taken off, so that objects laid together do not come
due together. At a rewrite the owner sends the record that a hit has just
read and verified back over the same range. Nothing else changes:
no index entry, journal record, checkpoint or place. That holds a stretch
below its count however the reads are spread, since no object gives its
stretch more than its share. Four kinds of hits stay without it and get the
count alone:

- A hit that reads one page. Its rewrite would write 7 in 100 of the bytes
  it reads.
- A hit that takes its record's last unit from memory, which a record whose
  last unit holds 128 bytes or fewer does where the volume keeps tails. An
  object of 4,096 bytes falls here: its hit reads one page from the drive.
- A hit of a record longer than one command of 131,072 bytes, so the
  largest objects stay uncured.
- Every hit of a volume whose reads move under 7,500 bytes for each block
  they touch, which is a volume of mostly one-page hits.

Hits that stay without it count into their stretch all the same, and they
carry their neighbours past the count. So plan a volume of one-page hits by its
blocks touched. The 14 touches a page come to 58,720,256 blocks of 64 KiB over a
stretch of 16 GiB, and a rate of small hits holds for objects read under that
many blocks a stretch since their laying. State a hit rate of a local drive with
its blocks touched a stretch since the laying, or say that the count is not known.
How much of its rate a drive keeps past the count is not known here. To read it on
your own drive, use data whose reads since the laying are known, and leave that data
as it lies: data that is written anew starts its count anew.

An owner starts with the rewrites off, and then its stretches come to the
count by what is read. Five things to plan by. The second was read on
drives. The others rest on the readings of the two drive types above and on
counts over the recorded requests of a media cache and of a photo store, for which
no drive ran and no figure stands here.

- **A load well under the drive's read rate loses no rate.** The more of its reads
  fall on worn stretches, the less a volume reads of the drive's rate, so plan a
  drive that is read for weeks below the rate it gives when new.
- **A stretch that is read evenly slows once, and for some seconds each read of
  the drive then takes longer.** Bare programs read fresh and worn stretches on
  drives, and each stretch slowed as it came to its count. Under a high load each
  read, wherever it fell, then took longer in the drive for some seconds, and a
  program that held too few reads open for that had its requests queue in front of
  the drive. On one drive requests waited so under a low load as well, so
  no load is named here as safe. One owner came to the count at the drive's full
  rate and gave less in its worst second. None was read through it at a
  steady rate, and an owner refuses a hit that finds all its read places
  taken. Behind the count the loss stays. The
  last of these five keeps each stretch under its count.
- **No rate of fills keeps a read stretch under its count.** By its code the
  eviction of `nvme` leaves an object that is read where its fill wrote it
  (`crates/kestrike/src/storage/evict.rs`), and its rule of age takes only
  objects older than those that the gets ask, so the fills write anew what
  nobody reads. Over the recorded requests most hits fell in a stretch past the
  count behind the second week, at each size of the volume.
- **The hour of the first stretch** follows from two figures: the blocks that
  the volume's reads touch in a day, and the share of them that falls on the
  16 GiB read most. A stream that asks its popular objects first has them
  written side by side, so that share is high, and more requests bring the hour
  sooner in proportion. Where objects fade, as on the photo store, the share is
  low, and the first stretch stood short of the count when the record ended.
  An owner whose rewrites are off states neither figure.
- **What a service can do.** A lifetime at each fill keeps every stretch under
  the count where it is shorter than that hour, for more bytes filled and fewer
  requests hit. A put of its most read keys each day does so where the keys are
  many, and moves the hour little where they are few. A volume laid anew holds about
  as long as its first filling did, for reads of the origin, since the popular
  objects are asked first again.

The rewrites cost writes: 3.8 in 100 of the bytes read for objects of two
pages, 2.1 at 16 KiB and under 1 from 64 KiB on. The volume counts the bytes
it wrote so as a figure of their own, beside the blocks touched, the most
of one stretch, the rewrites it gave up and the rewrites it abandoned at a
hit's deadline (`Volume::read_count`); set the
bytes against the drive's for drive-writes a day. The owner does not read
the drive's rated writes, so that rating stands as unknown until a person
reads it from the vendor. For each 1,000 MB a second that hits read from the drive the
shares come to 96 GB written an hour for bodies of 8 KiB, whose records take three
pages, and to 30 for 64 KiB. For drive writes a day, take those gigabytes times your
own rate of such reads in 1,000 MB a second, times 24 hours, over the drive's
gigabytes: 2,000 MB a second read for bodies of 8 KiB write a drive of 3,750 GB 1.2
times a day. A hit of such a body reads all three pages, 12 KiB. No run gave
these figures. They hold for records that start equally often at each page of a block
of 64 KiB, and hits that ask again and again for records that lie across two blocks
write more. They count a rewrite behind each full 14 touches a page. The first one
of an object can come sooner, so a volume whose objects are replaced often, or whose
owner starts often, can write more than they say, where hits bring those objects to
that count before they leave. Read `percentage_used` of the
drive's own health log ahead of
a long run and behind it. A rewrite goes only while a write slot beyond the
fills' next is free and no fill waits, and at most two stand at once. The
volume's switch turns them on and off (`Volume::rewrite_in_place`). Turning
them on takes the count's table, two bytes for each entry of the volume and
eight for each 16 GiB, and charges it to the budget the caller gives. Turning
them off gives the table up with its figures, so read those first, and the
rewrites then stay off until the volume's next start: the table is where the
places of failed rewrites are kept. The owner's status and its configuration
carry neither the figures nor the switch yet, so an owner started from its
configuration counts and rewrites nothing. While an object's rewrite is due, new hits of that object
wait for it: for the reads of the object that are out, at most 2,000
microseconds, and then for the one write. A rewrite whose wait runs out is
given up and counted, its hits go on, and it is tried again a few readings
later; an object whose reads always take longer is not rewritten. A rewrite that the device fails or
ends short takes its object out of the index, as a read that fails twice
does, and the next get fills it anew. From that end the object's place takes
no second rewrite, since the write that failed may still land there. A hit
whose deadline passes while its rewrite is out ends at that deadline: the
owner cancels the write, counts the rewrite as abandoned and takes the
object out of the index the same way, so a drive that writes slowly shows in
that figure and in misses. Behind the first rewrite that fails or is
abandoned the volume begins no further rewrite until its next start, so a
drive that fails its writes and still reads costs the objects whose rewrites
stood at that moment, two at most, and every other hit goes on. The count
goes on as well, and the read wear stays uncured until a planned restart,
which gives the rewrites back. A hit that was held for its object's rewrite is
answered while the object is in the index. Where an invalidation, a
replacing upload or an eviction took the object out while the hit was held,
the hit ends with no byte and its get is answered `Closed`. The tests cut a
rewrite by a failed,
a short and a torn command. A process that is killed under a rewrite can
leave other bytes on a block of a published object. The next read of that
object finds them by the header or by a block's checksum and serves no byte
of it, and the object leaves the index as after a read that fails twice;
where the drive's own unit of update spans two places, the neighbour is lost
the same way. What a loss of the host's power under a rewrite
leaves has not been read.

A rate that a document of this tree gives for small hits on `nvme` holds for
objects on a unit of 16 GiB of the drive, in writing order, that has not
been read past 58,720,256 blocks of 64 KiB since it was written, 14 for each page.
Past a higher count the drive itself reads that unit slower, in a
raw read as well.

## On a device of the kind hdd

On a device of the kind `hdd` that sends no reservation Report the plan
takes the same rule with neither rate key, under the kind's row: at most 8
read commands at the device. The plan asks the driver for a table of 48
commands: 8 for reads, 39 for writes and 1 for the metadata command. Its
writes join in commands of up to 262,144 bytes. It holds 8 gets and 32 puts,
40 request slots, gives each of two clients 18 slots of its own, 16 of them
for its puts, and a session 22 with the 4 common gets. At most 29 writes stand open at the
device at once, under the 39 write slots and the metadata slot. Its arena holds 64 read buffers and 96 write buffers of 262,144 bytes,
16 maintenance buffers and 1,112 receive buffers: 79,691,776 bytes, 38 pages
of 2 MiB. Each maintenance buffer holds 1,048,576 bytes, the 256 blocks of
one journal command, where it held 262,144: the arena of an owner on `hdd`
grows by 12,582,912 bytes, 6 pages of 2 MiB. With one client, 1,024 keys and an `object_bytes` of 253,888 on a
volume of 1 GiB, an owner on `hdd` charges 95,114,188 bytes inside its
start's allowance for the arena, a cold attach, the endpoint, the native
stages and the capture's side list, where one on `ebs` charges 58,698,884;
the charge grows with `keys_max`.

Each of the 32 puts on `hdd` has a waiting place for a free run of units and
a fill record.

From 17,344 keys on an owner on `hdd` also holds small puts, each of a
record of at most 16,384 bytes: one for each two object slots that its
maintenance keeps free past 64, and 352 of them from 196,544 keys on, 176
for each of two clients. Its arena then holds a small buffer of 16,384
bytes for each small put and 1,816 receive buffers in all and takes 96,468,992
bytes, 46 pages of 2 MiB, and its low-unit mark is 21,319 units.
An owner on `ebs` holds small puts by the same rule beside its 4: 252 of them from 581,568 keys on, where
its arena holds 1,232 receive buffers and takes 50,331,648 bytes, 24 pages
of 2 MiB. A plan that states its rates holds them beside its puts, one for
each two free slots past the 64 spare ones and past those its puts take, up
to 256 puts in all. Beside the 48 puts of the driver's whole queue that is
none on a volume of 98,304 slots, which keeps 96 free, 2 from 102,400 slots
on and 208 from 524,288 slots on. Beside the 23 puts of a volume of 16,000
operations a second it is 16 on a volume of 98,304 slots and 233 from
542,720 slots on.
Where a file states 54,000 operations and 884,736,000 bytes a second or more,
a put past a count only waits, at the volume or at the owner's thread. There
the slots of all sessions hold 64 puts beside their gets, 32 for each of two
clients, while the owner keeps 128 places for the puts of each. From 172,856
operations and 1,416,036,352 bytes a second on, one command for each put that
the owner's thread takes, they hold at most 128 where `object_bytes` is 8,128 or less,
which one fragment carries with its metadata: 64 for each of two clients. A
volume under 360,448 slots has fewer small places than that: it holds as many
puts as its clients have small places, and 64 at the least. A client holds the
whole puts of an even share of that count and no more than its own places, so all
of them can hold fewer. With a larger
`object_bytes` they hold 64 at every such rate, since a put of a large body
takes the thread for several small ones. In simulation on such a volume more puts
held open published more a second and ended later. The case
`host::plan::tests::clients::clients_that_offer_128_uploads_each_to_a_fast_volume_publish_as_many_as_with_64_and_none_is_refused`
holds two clients that offer 128 each to no refusal. A client that offers more keeps the rest in its own queue, its
gets among them, in the order of their submit.
With no stated rate a session has slots for every place of its puts, and the
count is the caller's to choose. In simulation two clients that each offered 128
puts of 4,096 bytes published fewer a second than with 32 each, and the gets beside
them ended later.
A plan with small puts rests a slot for each unit its kind rests, up to
the slots above its keys: a small record can hold one unit.
A plan holds as many small puts as its engine budget leaves fill records
for: 26 on `ebs` at the most keys of the
table's rows from 16 GiB on. It holds none where they number fewer than its
clients, or fewer than two, and the owner then starts without them and prints
no refusal. An owner on `hdd` with 17,344 keys has places for 2, so it holds
none from the third client on. The 352 of an owner on `hdd` and the 252 of one on
`ebs` stand at every count of clients that those plans admit.
The low-unit mark of a plan with small puts stands higher by their units
and their retired allowance, so a volume that such a plan opens again rests
a few objects fewer than it held, 20 of 20,000 bytes at the most keys on
16 GiB, and its maintenance evicts down to the mark.

On `hdd` the 32 large puts raise the low-unit mark, so fewer large objects rest
than on `ebs` also where both lay out as many delta blocks. At 4,096 keys on
1 GiB both lay out 16,387, and 3,554 objects of 253,888 bytes rest on `hdd` and
3,616 on `ebs`, 62 fewer. A new `hdd` volume of more keys lays out more of them
and rests fewer again: 475 fewer at 300,000 keys on 64 GiB. The
smallest volume of whole MiB that plans at 1,024 keys and that
`object_bytes` is 41 MiB, where 20 MiB plan on `ebs`.

Where the driver of an `hdd` device keeps 24 commands at a transfer of
262,144 bytes, the owner serves over the same arena with a table of 24: 8
reads and 15 writes, 8 gets and 15 puts. Where it keeps 16, the table is 16:
8 reads and 7 writes, 8 gets and 7 puts. A driver that keeps fewer than 16 is
refused at the start.

An owner on `hdd` that starts on an empty disk can miss gets of the newest keys
for as long as they are read
([What one owner holds](#what-one-owner-holds) gives the case and what ends it).

<!-- figures: input -->
A large get of an owner on `hdd` is as fast as the queue that the host type's
EBS controller gives. A queue pair of 256 entries or more takes a read of
61,440 bytes or more in up to 8 parts, the first of 32,768 bytes or more and
the others of 28,672 or more, and a write above 65,536 bytes in up to 4. It
holds 192 commands or more: 72 for the reads of 8 gets and of a checkpoint
pass, 4 for the journal's longest command, and 116 for 29 writes. So at most
29 writes stand open there. A write that finds no other open at the device
leaves in up to 8: parts of 32,768 bytes and a shorter last one. The count
holds every write of the owner, so a put beside a write of the journal or of a
checkpoint pass leaves in 4, and a write of either above 65,536 bytes and up to
262,144 leaves in up to 8 where it is alone. The 4 further commands of the one
write in 8 stand in the room of the reads, of which at most 5 leave in 8 parts
at once. At half of the rate of an `st1` volume the 99th percentile of raw writes of
four sizes beside raw reads was lower in 8 pieces than in 4. Alone at nine tenths of
it they ended later in 8, so a write beside another keeps its 4. Small puts join in runs of up to 262,144 bytes,
and each run is one of the 29 from its first put on. With 29 open, a put
whose place adjoins a run that still waits at the owner joins it, and every
other put waits for the end of a write. On one `st1` volume the 90th percentile of
raw reads of 241,011 bytes was lower in 8 pieces than in 4, at half of its rate and
at nine tenths. The pieces of
a read adjoin. That volume carried its rate in 8 pieces of some 30 KB. In
16 of 15 KB it did not, since it counts each such piece as an operation
of its own. A volume that joins no pieces counts up to 8 operations for a
large get. The longer parts go first: on that volume when it was full, with gets
asked without a limit, an owner carried more bytes with the longer parts first
than with the shorter ones first. A large get
that finds 5 other reads at the device leaves as one command. With gets and
puts asked without a limit, an owner on that volume then carried more bytes than
with every large get in 8 parts. With
3 in the place of 5 the gets at nine tenths stayed in whole commands, and
their 90th percentile was higher. Behind a small get that leaves the volume idle
the owner may read once more: 196,608 to 262,144 bytes, as many as a read buffer
and a transfer hold. That read starts at the get's first byte, or at a lower
offset where it would pass the end of the payload area. On such a queue pair it
leaves as one command beside any others, since the volume answers a small get
soon behind such a command and late behind parts of 32,768 bytes. It is none of
the 5 other reads of the rule above. A warm start reads
its checkpoint and its journal in up to 4 parts a command.

A shorter queue pair cuts its reads and the writes of fills into the
parts that stand free. A queue pair of 64 entries holds 48 commands. Of
these, 12 stay for the journal's longest command and the read-back and
the write that a checkpoint pass has out at once, up to 4 each, and gets
and fills share 36. Eight large gets at once leave in 4 parts each, and
the write of 1 fill beside them. A write leaves 4 commands for each of
as many gets as stand at the device and one more, and one command for
each further get. So with no get at the device 6 large writes leave in 4
parts each, and the next 4 as one command. At most 16 writes stand open.
While a write of the journal in 4 parts is out, 5 of them leave in 4 parts
and the next 4 as one command, and a further one waits until one of those
commands ends.
A queue pair of 46 entries or fewer cuts none. On
one `st1` volume behind 64 entries, at half of its rate,
the 99th percentile of fills was lower with their large writes in parts than with
each write as one command, and higher than that of raw writes in 4 parts. The gets of
a mix beside them ended as before. That driver kept 8 commands in the place of 12. Uncut
gets wait as long as one command of their length: on such a volume, at nine
tenths of its rate, the 90th percentile of gets of four sizes was higher than that of
raw reads in 4 parts. The
owner's start prints `read_part_bytes=` and `write_part_bytes=`.

In simulation objects of one lifetime keep the rate of long-lived ones on a rotating
disk and on an `ebs` volume. Lifetimes that alternate between seconds and a day keep
less of it on both, since two streams share a write command's bytes.

## The delta region of a volume

A new volume lays out four delta blocks a key, at least 256, up to 16,384,
65,536 or 262,144 blocks: 16,387, 65,539 or 262,147 with the three by which
the root's unit rounds its prefix up. On the kinds `nvme` and `hdd` the limit
is 65,536 at the least, and on `ebs` 16,384. The figures of this page that
name 16,387 delta blocks are those of an EBS volume.

A volume takes the least of the three limits that holds the journal's blocks
of two capture passes over its `keys_max` objects, and the greatest where
none does. A pass gives back the blocks written ahead of its begin alone, so
the region holds two. A pass is counted at the kind's pressed share, on `ebs`
at an eighth of the stated bytes a second where that is more, and at 840
nanoseconds an object beside its units, 4,250 on `nvme`. On `nvme` that count
takes 400 MB a second, where a pressed pass goes faster. The journal is
counted so:

- On `ebs`, at the lesser of two: nine tenths of the stated operations and at
  most 3,300 commands a second, of 16 blocks each where both rates are stated
  and of one block where either is left out; and nine tenths of the stated
  bytes.
- On `nvme`, at 4,800 blocks a second.
- On `hdd`, at 5,818 blocks a second: fills of one unit at the 500 MiB a second
  of a large `st1` volume, 22 of them to a block.

On `nvme` and on `hdd` a new volume also takes the next limit while one pass
writes more than a quarter of the log that half of the region holds. Each half
region of log asks one pass, and a pass writes the table once, so on a full
drive at its own rate the passes take that share from the fills. At 900,000
keys a pass writes 90 MB: 67 bytes for each 100 of the log over 65,536 blocks,
and 17 over 262,144. The bytes that a pass reads back count on a rotating
volume as well. The start's line says which of the two rules asked the region: the
volume's block rate, or the writes of one pass.

Two bounds hold a limit above the kind's least. It takes at most a 64th of
the volume, so 65,536 blocks ask 16 GiB and 262,144 ask 64 GiB. And the volume
carries the whole of it in 6 s, which is more than a planned restart leaves
its next start to read: at the stated bytes, at 83,886,080 a second on `ebs`
where none are stated, at the pressed share on `nvme`, and on `hdd` at the 40
MiB a second that an `st1` volume sustains for each TiB, 500 MiB at the most.
No share bounds the reads of a start on `hdd`. So 65,536
blocks ask 44,739,243 stated bytes a second and 262,144 ask 178,956,971, which
an `st1` volume sustains from 4,370 GiB on. On a volume of 64 GiB, and of
12,800 GiB in the last row:

| A new volume | Blocks a second | 65,536 blocks from | 262,144 blocks from |
| --- | --- | --- | --- |
| `ebs`, 16,000 operations and 1,000,000,000 bytes | 52,800 | 97,909 keys | 391,686 keys |
| `ebs`, 3,000 operations and 125,000,000 bytes | 27,465 | 188,238 keys | none |
| `ebs`, no rate stated | 3,300 | 1,566,915 keys | none |
| `nvme` | 4,800 | 16,384 keys | 335,832 keys |
| `hdd` | 5,818 | 16,384 keys | none |
| `hdd`, 12,800 GiB | 5,818 | 16,384 keys | 335,832 keys |

An `ebs` volume under 16 GiB keeps the least region whatever rate it states.
On a simulated volume of 15 GiB that stated 16,000 operations the passes
filled that region, and PUTs waited until they ended. Make such a volume 16 GiB or
more.

The start prints a line with the region and the blocks a second at which two
passes over `keys_max` objects fill it. It prints the line where the rule asks
more than the kind's least, and where the owner can seal more blocks than that
([What a region carries](#what-a-region-carries)). Every other
table and figure of this page for an EBS volume is of a volume of 16,387
blocks, but for those of a new volume at the most keys of its size: the table
of the objects that rest, the table of a start's allowance, and the figures of
an owner of 1,817,671 keys on 64 GiB. On 64 GiB of `ebs` with objects of 1,024
bytes and no rate stated the
three regions compare so:

| `keys_max` | A start's allowance over 16,387 blocks | 65,539 | 262,147 | Blocks a second of two passes, 16,387 | 65,539 | 262,147 |
| --- | --- | --- | --- | --- | --- | --- |
| 1,000,000 | 1,073,741,824 | 1,691,724,204 | 1,851,157,797 | 5,171 | 20,682 | 82,727 |
| 4,000,000 | 2,185,241,946 | 3,126,053,883 | 5,843,957,515 | 1,292 | 5,170 | 20,682 |
| 12,000,000 | 5,241,661,200 | 6,261,298,632 | 9,794,556,075 | 430 | 1,723 | 6,894 |

A start asks its host for that allowance, the engine's bytes and the
headroom of a capture pass together. The engine's own bytes stay the same but
for a few pages. The allowance grows since the records of more blocks can
leave more publications and removals standing
([A larger owner](#a-larger-owner)). It is the bound of a warm start behind a
full region. The blocks a second are a count from the pass's units and 840
nanoseconds an object (`pass_slot_ns` in
`crates/kestrike/src/storage/device/shape.rs`): two passes over 1.53 million
objects fill 16,387 blocks at 3,380 blocks a second. On an `io2` volume an owner
of 12,000,000 keys was live again later behind a clean stop over 262,147 blocks
than over 65,539, and it took more evicting fills a second over the longer region.
A start of 12,000,000 keys
reads 2,272,587,776 bytes behind a full region of 262,147 blocks, 0.6 s at
4,000,000,000 bytes a second and 4.5 s at the 500,000,000
of a large `st1` volume. It reads 1,467,281,408
behind 65,539 blocks: 11.7 s at 125,000,000 bytes
a second and 2.9 s at 500,000,000. Those are times of the reads alone, and no
such start ran on a rotating disk.

The rows below are of a simulated owner over 64 GiB that states 256,000 operations
and 4,000,000,000 bytes. Its load, 108,000 fills a second for a minute, is an input:
the count of fills of 4,096 bytes for which the plan keeps free slots. One run
each, with 0.5 ms a unit command and 20 ms a store call, over
the region that a new volume took by one block a command and over the rule's:

<!-- figures: input -->
| Objects | Region | Refused |
| --- | --- | --- |
| 1,000,000 | 16,387 | none |
| 1,000,000 | 262,147 | none |
| 4,000,000 | 65,539 | none |
| 4,000,000 | 262,147 | none |
| 12,000,000 | 65,539 | a part of them |
| 12,000,000 | 262,147 | none |

The journal's room asks a pass with half of the region left and presses it
later in a longer one, so such a pass takes longer there.

<!-- figures: input -->
On a rotating disk the longer region carries more fills over the same objects, and
the gain grows with their count. The simulated case
`host::plan::tests::spread::an_owner_on_a_new_rotating_volume_of_12_800_gib_takes_125_000_small_fills_a_second_over_3_000_000_objects_and_refuses_none`
ran over 3,000,000 objects: for a minute the journal took the records of 125,000
fills of one unit a second and refused none. No client's PUT ran there.

The longer region costs such an owner a longer start behind a crash. On 12,800
GiB with objects of 1,024 bytes and an `engine_bytes` of 8,589,934,592, the
allowance of a start of 8,700,000 keys is 10,582,490,760 bytes over 262,147
blocks and 7,114,489,525 over 65,539. With the engine's bytes and the headroom
of a capture pass that start asks its host for 20,861,610,567 bytes over the
longer region. How long it takes behind a full region is not known: no
rotating volume was started so. The bytes of the checkpoint and of the region over
the volume's bytes a second are the least time that the reading takes, and the rest of
the start comes on top. The plan knows no limit of the host, since an owner's
file states no rate for `hdd`: a host that carries 125,000,000 bytes a second
to its volume reads the 1,073,754,112 bytes of the region in 8.6 s.

A start behind a crash reads at most the whole region. Of 262,147 blocks that is
1,073,754,112 bytes in 4,097 commands of 262,144 bytes: 0.3 s where the device
answers a command in 1 ms and 2.6 s where it takes 10 ms, sixteen at a time, and
1.0 s at the least on a volume of 1,048,576,000 bytes a second. A planned
restart leaves at most its reach of them ([A larger owner](#a-larger-owner)): where a
pass lets in a quarter of the region or more that is 196,610 blocks in 3,073
commands, 0.2 s and 1.9 s. No new volume takes 1,048,576 blocks. At 125,000,000 bytes
a second a start behind a crash reads such a region once at the most, in 34.4 s, and
a first open reads it twice.

A second restart can find more than that, and at the worst all of the
region. A checkpoint pass is what shortens the blocks a start reads. An owner
that ends by a fault ahead of its first pass leaves the blocks that its own
start found and those it has written since. So allow a second restart the time
of the whole region.

A first open of an `ebs` volume reads the 65,539 blocks twice as well, in 2,050
commands: up to 16 at once where both rates are stated, and 9 where one is left
out. At 125,000,000 bytes a second the volume carries both readings in 4.3 s, and
at 1,048,576,000, the rate of 4,000 operations, in 0.5 s.

A standing volume keeps its region. To move an owner to a longer one, give it
a new volume, which starts cold and fills anew.

The region stands in the volume's record for the volume's life, and an owner's
start over a whole volume plans by it (a start over one range of a drive plans by
its file alone): it reads the layout of its volume's record ahead of its plan
and plans the region that layout states. On every kind it plans a record of
each of the three limits, and one of 1,048,576 blocks, which it gives to no new
volume. Where no record stands it plans a new volume. A
record of another layout ends the start refused ahead of every write, with
both layouts and the record's delta blocks in its words.

The same reading tells a start where the slots of its removals stand. A
record that holds them above its `keys_max` and 64 plans them there, and a
record of `keys_max` and 64 entries plans them among its keys, so a volume
keeps the layout of its first start and no start lays one out again. A
build from before those slots lays out `keys_max` and 64 entries alone.
Over a volume that holds the slots above them its start ends refused ahead
of every write. Its words name a `keys_max` of the record's entries less
64 where the record's delta region stands at a limit that build admits:
on `nvme` and `hdd` at 4,096 keys and from 16,384 on, and on `ebs` from
4,096 on. With that
key it starts over the volume and keeps the slots of its removals among
its keys. At the other counts of 58 keys or more its words say that no
`keys_max` plans the
record, so a return to that build takes a new volume, which starts cold.

- **What it costs in bytes.** The longer region adds 201,326,592 bytes to the
  prefix, and a warm start is charged for what the records of a full region
  can leave standing: for an owner of 1,000,000 keys of 1,024 bytes on 64 GiB
  a start's allowance is 1,856,900,487 bytes at the most on `hdd` over 65,539
  blocks where 16,387 take 1,105,738,243, and on `nvme` over 262,147 blocks
  2,133,891,358 where they take 1,084,887,160. The three budgets of an owner
  of 16,384 such keys sum to 2,417,176,576 bytes on `hdd` and 2,417,176,576 on
  `nvme`, where 2,417,180,672 on `hdd` and 2,417,180,672 on `nvme` held a
  region of 16,387 blocks. A start whose host reports less memory available
  than that sum ends ahead of its storage, with both counts in its line.
- **What a restart reads.** A restart behind a tenure that filled the longer
  region reads 268,447,744 bytes of delta blocks, in 1,025 commands of 262,144
  bytes on `hdd` and 2,049 of 131,072 on `nvme`, sixteen outstanding. With the
  1,025 commands behind the checkpoint's, at 10 ms a command the two reads take
  more than 60 seconds from 249,216,615 objects on.
- **What a first open reads.** A first open reads the whole region twice ahead
  of its two roots: 2,050 commands on `hdd`, up to 9 at the device at once, and
  4,098 on `nvme`, up to 16. A start that finds a block of its shard at or above
  its session in the region zeroes each run of such units in one command of up
  to its buffer, as many at once, and reads the region again. It ends with the
  volume closed, and the start behind it opens as a first open does. Over a
  region whose every unit holds such a block the first start sends 3,075
  commands on `hdd` and 6,147 on `nvme`, 805,343,232 bytes, and the second 2,050
  and 4,098. Where the device answers a command in 1 ms, the open over a region
  with no such block takes 0.23 s on `hdd` and 0.26 s on `nvme`, and the start
  that zeroes 0.34 s and 0.39 s; at 10 ms a command they take 2.3 s and 2.6 s,
  and 3.4 s and 3.9 s. An `nvme` region of 262,147 blocks is 8,193 commands
  for each reading: the open takes 1.0 s and the start that zeroes 1.5 s at
  1 ms a command, and 10.3 s and 15.4 s at 10 ms. On `hdd` it is 4,097: 0.9 s
  and 1.4 s, and 9.1 s and 13.7 s. These are counts of the
  commands, and a device that carries fewer bytes a second takes longer.
- **What waits for it.** No wait of a start ends such an open. The
  supervisor gives a start 10 s to its first status, which the incarnation
  publishes ahead of its attach. A bootstrap command has 30 s. While the
  device answers the bootstrap's commands the owner renews its status each
  second, for 600 s from its start, and the agent reads a process silent 60
  s behind its last status.
- **The way back.** A build from before the kinds' regions lays out at most
  16,384 delta blocks on every kind. Over a volume that holds more, its
  start ends as a fault at the vetting of the volume record, ahead of every
  write, and its words say that no `keys_max` plans the recorded layout and
  that its delta region holds 65539 blocks, or four a key and three more
  under 16,384 keys. A zone goes back to such a build with its `ebs` volumes
  of 16,387 blocks or fewer
  and with each local volume of 4,096 keys or fewer as they are, and with a
  larger local volume only over a new one, which starts cold. A
  build that lays out no 262,144 delta blocks refuses a volume that holds
  262,147 in the same way, on every kind, and a return to it takes a new
  volume.

### What a region carries

Two passes have to fit the region
([How many objects an owner keeps up with](#how-many-objects-an-owner-keeps-up-with)
gives the rule and what an owner past it shows). On an `ebs` volume that states
256,000 operations and 4,194,304,000 bytes a second the plan counts:

| `keys_max` | Blocks a second over 65,539 blocks | Over 262,147 |
| --- | --- | --- |
| 1,000,000 | 26,835 | 107,338 |
| 4,000,000 | 6,709 | 26,835 |
| 12,000,000 | 2,236 | 8,945 |
| 14,500,000 | 1,850 | 7,402 |
| 15,000,000 | 1,789 | 7,156 |

The plan takes 7,300 blocks a second as the most that one owner's thread seals.
The start's line holds a region
to that estimate, or to the journal's rate of the volume where that is less: 3,300
on `ebs` with no rate stated, 4,800 on `nvme` and 5,818 on `hdd`. So 262,147
blocks carry the thread's limit up to 14,704,195 keys on the volume above, and
65,539 blocks up to 3,676,157. On `nvme` 262,147 blocks carry its 4,800 up to
5,749,423 keys. Past the count the start's line names both rates and says that
a PUT past the lesser one can wait until a pass ends. Such a PUT is held first, and it
is refused where no room comes ahead of its deadline.

With those rates a new volume of 64 GiB or more takes 262,147 blocks at each
count of this table. A smaller one takes 65,539 at the most, so the table's second
column bounds it at any rate that the volume has. A volume keeps the region of its first start, so one that
holds 65,539 blocks carries more only as a new volume. No new volume takes more than
262,147 blocks: past its count, divide the keys of an `ebs` or `hdd` owner between two
owners, or keep its PUTs under the count.

A region of 65,539 blocks bears the thread's rate over few objects, up to the
3,676,157 above. Over many, as the 12,000,000 of the table, an owner that seals at
that rate starts one pass almost directly behind another, and PUTs wait for room.

<!-- figures: input -->
In simulation owners of 12,000,000 objects were offered nine tenths of 7,300 blocks
a second for ten minutes. Over 262,147 blocks no fill was refused. Over 65,539 the
journal stood full for a part of each pass.

**What an owner holds and what it carries are two counts.** What it holds
follows from its units, its object slots and its memory. What it carries while
PUTs go on follows from its journal. A GET writes no journal block,
so for reads alone the second count does not bind. A volume that is really full
of everyday sizes can stand past the second by its count of objects, and no
start refuses it.

<!-- figures: bound -->
An `ebs` owner of 12,000,000 keys of 1,000 bytes on 60 GiB, with an
`engine_bytes` of 8 GiB and a file that states 256,000 operations and
4,194,304,000 bytes a second, holds 11,987,480 objects. While its PUTs seal all
the blocks that it can, it carries 3,676,157. Both are counted from these inputs
by the plan.

**How fast an owner of a local drive may run.** A checkpoint pass and the PUTs
share one thread and one journal, so leave a part of both free.

- **A volume with room.** An owner that was offered at most eight tenths of the
  small PUTs that it takes flat out let none of them wait for a pass. That was
  played up to some twenty-seven million objects of one page; above, some runs
  let PUTs wait. With more objects, or nearer to its flat rate, a PUT can wait
  while a pass goes, many times as long as its answer takes otherwise.
- **A full volume.** No share of a flat rate is safe there by itself. Each PUT
  also evicts an object, and the journal takes a record for each. An owner that
  runs out of journal stores nothing until a pass has given blocks back, so for
  that part of the pass every PUT waits. Keep two passes inside the region, as
  above, and count the pass at its slower time: a pass that began under a light
  load keeps that pace when the load rises behind it.
- **What to read.** An owner past its edge ends PUTs with `ObjectPressure`, or
  holds them back while its passes go. Its report counts the refused ones by
  themselves.

All of this is measured; the record has the SHA-256
`9aa9875a3a22707e34b438ef833eeaa4b7022286dac76c6c12ccda09c304485e`.

## How a tenure ends

A roll is a planned restart of the owner, which ends its tenure. Two things
make a roll due once a write of the tenure's metadata area ended without a
completion that the device posted with a success status, on a shard of
every reach:

- **The checkpoint slots.** The layout holds 4 checkpoint slots, and a
  tenure publishes each checkpoint into a slot it has not named before. A
  start that finds no free slot makes the roll due. The capture ceiling of
  60 seconds starts a pass once a restart would replay more blocks from the
  tenure's own checkpoint than the delta region holds for each slot, a
  quarter of the layout's delta blocks (`serving` in
  `crates/kestrike/src/host/plan.rs`): 4,096 of 16,387 blocks, 16,384 of
  65,539 and 65,536 of 262,147, 256 at 256 keys and 64 at 64 keys. Four passes that far apart span the region, so
  the delta blocks end a tenure and its slots outlast them. A tenure on an
  empty volume publishes at its open, and so does one that opens with its
  capacity more than 1,024 blocks under its last block. In a delta region of
  1,024 to 8,191 blocks that distance is 128 blocks, and in a smaller one 32.
  A tenure that starts
  warm on fewer publishes at its first ceiling, over its predecessor's
  checkpoint, where its load restored every entry of that checkpoint. A
  tenure whose load omitted an entry publishes at its open, and that
  Publish returns the omitted entries' units to the free set. A pass that
  the suffix asks takes a slot as well. An owner with no change behind its
  last checkpoint starts no pass, apart from that pass at an open.
  Over a region of 16,387 blocks and at changes of a block each a tenure
  ends 15,362 blocks behind its open, 2,560.3 s at 6 blocks a second.
  A tenure whose passes start at the ceiling ends by its blocks, and one whose
  passes start behind every change ends by its slots. A tenure rolls with
  no publication, and the next start replays the blocks behind its last
  checkpoint. A power cut replays at
  most a quarter of the region, one ceiling's blocks and the blocks that
  come while the pass runs and publishes.
- **The delta blocks.** A tenure records its changes in the layout's delta
  blocks, four for each key of `keys_max`: 259 for a sizing of 64 keys,
  1,027 for one of 256 keys and 16,387 for one of 4,096 keys or more. A
  region goes on to 65,539 blocks on `nvme` and on `hdd`, and to 65,539 or
  262,147 where a volume's rate or its passes ask for it
  ([The delta region of a volume](#the-delta-region-of-a-volume)). A
  PUT's publication, an invalidation, an eviction and an expiry are each a
  change. The log seals a block when the next record no longer fits it. It
  also seals a block whose oldest record has reached the age the plan gives
  the device's kind, once every block sealed before it is written
  (`flush_due` in `crates/kestrike/src/storage/recovery/suffix.rs`,
  `suffix_flush_ns` in `crates/kestrike/src/storage/device/shape.rs`), so
  the changes that arrive behind a journal write share the next block. On
  an EBS volume that age is two milliseconds: the records that arrive
  within two milliseconds of a block's first record share it, a later
  record leaves the block's time as it stands, and a removed object's
  units return that much later. A block that is full is sealed at once,
  and a pass's cut, a planned exit, a roll, a handoff and the drain of a
  teardown seal the open block with no wait. Behind sealed blocks an open
  block that is two milliseconds old goes with the command that carries
  the last of them (`joins` in the same file). While a PUT waits for
  a free run, the open block that holds the run's removals is sealed ahead
  of its two milliseconds, once the blocks ahead of it are written. Beside
  small uploads a large one may wait a little longer for
  its room than with blocks sealed at once. While no block fills, an
  owner on an EBS volume writes 500 blocks a second at the most, so a
  region of 16,387 blocks lasts about 33 s. Behind a crash the
  changes acknowledged inside the last two milliseconds and up to two
  journal writes can be gone, inside the last 10 milliseconds where the
  pace of a long pass holds the block, as the entry on a block that gathers
  states below, and more where a write takes longer than a millisecond; the
  durability record states what a lost replacement serves. On a rotating
  disk the age is one nanosecond: the block is sealed at the poll behind
  its first record, so behind the log's opening one client's changes, a
  round trip apart, take a block each. On
  an NVMe device the age is 250 microseconds: the records that arrive
  within 250 microseconds of a block's first record share it, and a
  removed object's units return that much later.
  The plan gives each kind of device a row of two bounds
  (`suffix_uncertified` and `suffix_queue` in
  `crates/kestrike/src/storage/device/shape.rs`, `suffix_bounds` in
  `crates/kestrike/src/host/plan.rs`): the blocks a tenure stands above its
  certified end, and the blocks whose write has not ended, the open one and those
  of a write under way among them. A step
  reserves as many blocks as the first, and the store steps and the roll
  are asked half as many ahead of each bound. An NVMe device holds 2,048 and 128
  where its delta region holds 8,192 blocks or more, a sizing of 2,048 keys
  or more: it reserves 2,048 blocks at a step, asks its store steps 1,024
  blocks ahead of each bound, and its roll is due 1,024 blocks ahead of the
  last. A rotating disk holds 2,048 and 1,100 over such a region, with the
  step and the margin of an NVMe device, and 256 and 256 over a smaller one
  of 1,024 blocks or more. An EBS volume holds 2,048 and 8 over such a
  region, with the step and the margin of an NVMe device, and 256 and 8 over
  a smaller one of 1,024 blocks or more. An EBS volume whose two rates
  are both stated queues 32 over a region of 8,192 blocks or more. A region that does not hold its kind's row keeps
  256, 256 and 128 from 1,024 blocks (`SUFFIX`), with a queue of 8 and on a
  rotating disk of 256, and 64, 64 and 32 below,
  a sizing of fewer than 256 keys (`SUFFIX_SMALL`), so
  the layout of a volume in service stands as it is. The blocks above the
  certified end are those a
  restart may read as the unflushed tail: a block there that the device
  lost, with no whole block of a later write command behind it, costs the tenure's
  records from that block on and holds no load, so a plan can lose the
  records of 2,048 blocks that way where its region holds its kind's row,
  of 256 over a smaller region of 1,024 blocks or more
  and of 64 in the smallest region. A start reads those blocks beside
  its replay: 2,048 blocks are 8,388,608 bytes, read at the device's
  pace, and in 42 ms under a part of 200 MB a second where owners divide a
  drive. A step that certifies raises the reserved end to the plan's step past
  the head of its sample, 2,048 blocks, or 256 and 64 in the smaller regions,
  where four such steps and four margins of half a step lie between that head
  and the capacity. A start behind a crash or a clean stop reads at most the
  plan's step past the head, and close to it behind an owner with few changes,
  on every kind. On a rotating disk the wider bound
  changes nothing of what a cut takes: a sealed block's command is due 215
  milliseconds behind the block's first record at the latest, and the next
  start reads each written block above the certified end.
  The queue is what a cut finds unwritten. While one block's write is
  stalled the log goes on taking records until the queue is full, and a
  power cut or a killed process then loses the queue's blocks: at most 128
  on an NVMe device, 4,224 fills where a block holds 33, 1,100 on a rotating
  disk, 26,400 fills where a block holds 24, and 8 blocks on
  an EBS volume, 192 fills, or 32 and 768 where both of its rates are stated and its
  region holds 8,192 blocks or more. These
  are fills of a full store, each of one extent and each with an eviction of its
  own; a block of fills into free slots holds more of them. Each lost fill is a
  cached object that the next start reads missing, or, where it replaced a version that no INVALIDATE named, one that
  it can serve in that older version. An acknowledged INVALIDATE is not among them: its coverage
  write commits in the store ahead of its acknowledgment, and the
  successor's fenced coverage leaves the version out. A PUT that finds the
  queue short of a record of the widest body waits ahead of its grant, as
  it does at the reserved end, and ends `ObjectPressure` with no byte sent but those ahead of READY
  where the queue has not drained at the end of its wait.

  <!-- figures: input -->
  Simulated cases of `host::plan::tests::flush` hold the row of an NVMe device at
  97,000 fills a second, a REMOVE and an INSERT each with blocks
  sealed at 250 microseconds. One block write of 5 ms or of 20 ms refuses no fill,
  and neither does a store that answers in 20 or in 50 ms. A queue of 8 blocks
  refuses fills behind the write of 5 ms, and a row of 256 blocks beside the store of
  20 ms.

  <!-- figures: simulated host::plan::tests::flush::changes_twenty_microseconds_apart_share_a_block_by_fourteen_on_nvme_by_two_on_hdd_and_fill_each_block_on_ebs -->
  Removals alone, 20 microseconds apart, share a block by 14 on `nvme` and by 2 on
  `hdd`, and on `ebs` each full block holds 54 of them.

  Where the store takes time, the certified end and the reserved end move
  one store step at a time, and the log refuses the records past them. The
  smaller bounds refuse sooner: beside a store of 10 ms a call the bounds of a region
  under 1,024 blocks refuse records at a pace at which those of an NVMe device
  refuse none. On an EBS volume the row of 2,048 bounds the store's time too
  ([What ends a full EBS volume first](#what-ends-a-full-ebs-volume-first)).
  Where the device answers a block's write in 500 microseconds the
  records gather behind the write in flight at either age, so the rotating disk keeps
  its age. On an EBS
  volume the age of two milliseconds holds the log to 500 blocks a second
  where such a write holds it to 2,000.
  On a rotating disk one write command carries up to 256 sealed blocks
  (`suffix_run` in `crates/kestrike/src/storage/device/shape.rs`). A sealed
  block waits up to 215 milliseconds for more and goes at once when 256
  blocks wait, at a pass's cut, at a planned exit, when half the queue's
  blocks wait, when the Headroom stage waits for a retired extent and when
  it finds no free slot while an evicted slot awaits its block. On an NVMe device, and
  on an EBS volume where both of its rates are stated, one write command carries up to 16
  sealed blocks, and a sealed block waits for no further block: a command goes when the one before it
  ends, with the blocks that are sealed then. An EBS volume with a rate left out
  carries one block a command (`suffix_run_of` in
  `crates/kestrike/src/storage/device/shape.rs`), since longer commands carry
  more blocks than its pass gives back. On an EBS volume a command that takes
  every sealed block and has room for one more takes the open one along once
  that block has waited its interval and its pace. A
  plan on a rotating disk whose delta region holds 8,192 blocks or more
  lets 1,100 sealed blocks await their write, and 256 where it holds 1,024
  or more, where a plan on an EBS
  volume lets 8, and 32 where both of its rates are stated and its region holds 8,192
  blocks or more. There a pass's command goes only where the
  recovery share holds its own charge and 16 blocks more (JOURNAL-ROOM in
  `crates/kestrike/src/storage/volume/metadata.rs`). At a load above what
  that share drains the head can then reach the capacity while a pass runs,
  and the log refuses fills there. On a rotating disk, where a command takes
  milliseconds, commands of one block would hold the journal to the disk's rate of
  commands, and longer ones do not. In simulation the bounds of 64 blocks failed
  more PUTs behind their bytes than those of 256, and refused more removals beside
  GETs. In the runs with a power cut under either, each run that lost objects had
  a block that waited for its write, and no key behind an acknowledged INVALIDATE
  returned bytes.
  Those cells ran on a build that also held a tenure's records to the room
  of 1,027 blocks.
- **The records of a tenure.** Changes that arrive together share a block,
  and the delta blocks are the one bound of what a tenure records above the
  cut of its last settled checkpoint. A block holds 3,980 bytes of records
  with their part headers: a publication takes 96 of them, a removal 73 and
  a replacement 153. A warm start is charged for what the blocks above
  the cut it loads can leave standing ([A larger owner](#a-larger-owner),
  `Bound::bytes` in `crates/kestrike/src/storage/recovery/held.rs`). A
  replay keeps the publications of up to as many extents as the storage's
  largest object takes, which is one for every plan. It counts a
  publication of more extents, keeps no entry of it and supersedes by its
  key, slot and units, and it applies the records around it. An
  earlier build held a tenure's records above one cut to the room of 1,027
  blocks and charged a suffix the records of that many blocks alone, while it
  reads every block: over a suffix of this build that holds more it would
  start warm and hold memory it did not charge, so the deploy gate refuses
  that pair by the row `SuffixBound` of the format set, which this build
  writes at version 2 and such a build reads at version 1 alone
  (`crates/kestrike/src/failover/rollout/formats.rs`).
  A checkpoint pass is due ahead of the blocks, as the paragraphs on the
  end of a tenure state below, and the settled
  publication of that pass gives the tenure the blocks below its cut again.
  While the pass runs the tenure takes the blocks that were left and refuses
  each change past them, until the publication settles. In simulation such a tenure
  starts fewer passes a minute than one that holds its records to the room of 1,027
  blocks, takes more fills a second and refuses fewer.
  A tenure whose four checkpoint slots are spent starts no such pass: at the
  bound each PUT then ends failed, and each removal that needs a record is
  refused, and the tenure's roll is due.

A due roll starts at once where the shard record names a standby. Where the
record names none it starts 50 seconds or more behind the tenure's open, or
sooner behind a failed write of the tenure's metadata area (the entry on
single reach below), and
only on an owner that holds a composition of its next start that admits: on a
shard of single reach (`Instance` or `Attached`), which takes no standby, and
on a shard of shared reach until the zone loop names one, as behind every
takeover. The owner that the start plan builds composes its own next start:
the same plan again, over one reading of its host's clock and the budget
its own start was handed (`Plan::serving`). Ahead of the roll, and again at
the withdrawal, its duties ask the plan's part of what that start checks:
the plan's storage, index and arena, the attach under
the start's budget with the owner's and the capture policy's bytes charged
and the warm load of the record's checkpoint and suffixes beside them, the
record's coverage pages, and the clock's reading. The start asks the rest
behind the exit: the host's available memory and its table of owner
budgets, the owner lock, the mark of the boot, the mappings and the
assignment. Where the record names no standby, the lab owner program also
has its configuration file read again ahead of the roll and judged as a
start judges it: the loader, then the plan (`judged` in
`crates/kestrike/src/host/plan.rs`). A thread on the recovery CPUs reads
the file. The owner's thread asks it and takes its answer with no wait,
and the answer that let a roll start stands at that roll's withdrawal. A
file that loads and plans lets the roll go on, also where it differs from
the file the process loaded. The judgment compares the file with no volume,
so a change of three keys passes it and can be refused behind the exit.
Another `keys_max` plans another layout, which the start refuses against the
volume record. A lower `object_bytes` or a smaller `volume_bytes` can make
the warm load meet a stored object that it refuses: the start then holds, or
the cold fallback drops the checkpoint and the cache. The judgment covers the
file alone. The executable at the unit's path is not judged:
the next start runs what stands there. The key file, the admission of the
file's places and the endpoint's caps are the start's as well, and so is a
file written between the read and the start. A start that refuses one of
those ends the supervisor and its unit with status 2, and with no standby
named the shard then stays down until a person corrects the file and
starts the unit. A start that is refused ahead of the exit
holds the roll, which asks again one view period later, and a refused file
holds it under the stage `configuration` with the start's words for the
file: at the last
block each PUT ends failed, and each removal that needs a record is
refused, until the start is admitted, a standby is named or the process
stops.
A roll ends the owner's process with the status of a planned end. The lab
build's supervisor, the one process of the owner's unit, reads that end and
starts the next incarnation by its rule for a planned end (`POLICY`, module
`bind::supervise`), so the unit restarts nothing for a roll and its start
limit, which is off, counts none.
The next incarnation holds the delta blocks again
(`host::plan::tests::a_tenure_at_its_journals_bound_refuses_puts_and_restarts_warm_on_its_objects`;
behind a roll with no standby named, on a volume of shared reach,
`host::plan::tests::roll::the_plan_s_owner_rolls_at_its_journals_end_with_no_standby_named_and_takes_changes_behind_it`).
On a disk of one host the journal's end starts no roll
(`host::plan::tests::roll::the_plan_s_owner_on_a_disk_of_one_host_goes_past_its_journals_end_with_no_roll_and_restarts_warm`).

The end of a tenure takes the time of one checkpoint pass or of none. A pass
writes one unit and one more for each 41 residents and reads each back, one
command at a time, in commands of up to 64 units on an EBS volume: 4 commands
for 4,096 residents, 100 for 131,072 and 700 for 917,504. The recovery share
of 64 MiB a second admits the units of the larger two in 0.4 and 2.7 seconds,
beside the walk of the pool's slots. On an NVMe device a command carries up
to 32 units and the share is 200 MB a second, which admits the units of the
larger two in 0.1 and 0.9 seconds. The journal presses a pass once its
blocks left to the capacity are at most the blocks a paced pass lets in and
the margin: the pass then goes on at its pressed pace, under 0.1 and 0.3 seconds
for the same units, and a journal block is charged three eighths of its bytes,
the part that a unit is charged. On a rotating disk a command carries up to 256 units, 1 MiB, which
an `st1` volume counts as one operation. A pressed pass there goes at 64 MiB a
second on a volume of up to 9,309 GiB and faster with the length from there on,
at 88 from 12,800 GiB on. One that nothing presses or waits for goes at 2: one
write and one read-back a second. Each read-back but the last leaves in one turn
with the write of the run behind it. The two lie side by side on the disk, so a
pass comes between the fills once for each run and not twice, and a command
behind it waits for up to 2 MiB. A long load of uploads stops when two passes
over its table, one behind the other, outlast the journal. Many small objects
come there first. A volume that is full and evicts comes there with objects of
every size, since each eviction writes a record to the journal as well. A
pressed pass on a longer volume carries more of such a load. Behind that point
PUTs wait for seconds at a time and some are refused (measured; the records have
the SHA-256 `726b2abf7ad6209ad29c28ff509a7e8cba50aac5f04508e64b458c518f7145cf`
and `68524d433a256b40bfbfa76a7164a5e7eac7656dce1d1f65f3af34ce9a00f53f`). The
line `journal` of `kestrike-inspect plan` gives the blocks a second that two
passes over a full table of your keys leave room for. On a rotating disk a block
holds 22 to 24 uploads of one extent each where each evicts an object, so a full
volume takes 22 times the line's blocks in uploads a second. That is the edge
where each upload evicts one object. A large upload that meets older small
objects evicts many of them, and each writes a record of its own. Where many
small objects lie together in the log, as an import of them leaves them, uploads
wait and some are refused far below that edge. The same objects spread among the
large ones did not come there (measured; the record has the SHA-256
`d015e2914ce16ac327dbf3e668f80b757aaf70fe087545d3cb0637b2fcbab29c`). For `hdd`
the line
counts a pressed pass at 64 MiB a second at every length, and it leaves the wait
for each unit command out, so a volume carries less than the line says where the
pass goes at that pace. On an EBS volume a pass goes on at twice its share once the
journal has less than half of its region left to its capacity, and at 256 MiB a
second, four times its share, once it has less than a quarter left or at most
the blocks a paced pass lets in. On a volume that states its bytes a second the
upper of the two rates is an eighth of them where that is more than 256 MiB, and
the lower one half of the upper: 524,288,000 and 262,144,000 bytes a second on a
volume of 4,194,304,000. While such a pass is pressed, the journal's blocks and
the pass's units are charged alike, so the two together stay within the pressed
rate. Outside a pressed pass a block is charged its whole bytes. At either
rate the write of each run goes beside the read-back of the run ahead of it,
so the pass has two commands out: where a command takes 2.2 ms, the 584 runs
of 1,532,000 objects take 1.3 seconds, and 2.6
one command at a time. The second command takes a place of the fills' writes
while it is out. A pressed pass asks up to 1,024 commands of 262,144 bytes a
second. Under some 2,000 stated operations a second the pass and the uploads
together can ask more than the volume carries, and the pass holds uploads back,
in simulation the more the fewer operations the volume states.
Where one pass follows another, two pressed passes fill the
16,387 blocks of a table of 960,920 keys at 5,381 blocks a second on a
volume that states no rate, by a count of the pass's units and 840
nanoseconds an object
(`Plan::region_blocks_a_second` in `crates/kestrike/src/host/plan.rs`). The
entry below on the journal's region holds what a simulated owner took. A
tenure publishes a checkpoint ahead of the end that comes first, while PUTs
go on. A tenure that opens with its capacity more than 1,024 blocks under its
last block, because its predecessor's roll took a checkpoint that far
behind, has published nothing of its own and starts a pass at its open,
which gives it its whole region. Ahead of its last block a tenure whose own
checkpoint lies more than half the delta blocks behind starts a pass where
the blocks left are 1,024 and twice what a pass lets in, and at most half the
delta blocks; a tenure that has published nothing of its own counts the
first of the two to its capacity.
In a delta region of 1,024 to 8,191 blocks each 1,024 of this paragraph reads
128, and in a smaller one 32. What a pass lets in is its
time at the tenure's own pace, the highest of
the last two view periods in which a change came and the one that runs, which
counts once a quarter view period has passed since the turn before its first
block and is read over that time. A view period with no change
is not counted, so a tenure that rests keeps the pace of its last changes,
however long it rests. The time of a pass's units
is the longest of three: the paced interval of the device kind for
each run but the last, 122,071 nanoseconds a unit on an EBS volume and a
rotating disk and 40,960 on an NVMe device, each counted up to a whole microsecond; the units' writes and read-backs above the share's
bulk room, at what the recovery share leaves beside the journal's blocks at
the fastest of those three paces; and, behind a tenure's first pass, that
pass's measured time a run for each run. A slow pass on a rotating disk counts
3,906,250 nanoseconds a unit for the first, and its measured time a run leaves
out the wait between runs. Beside its units a pass takes, ahead
of a tenure's first pass, a turn of the owner for each 41 key slots of the
walk, or ten times as many on an NVMe device, or twenty times the time the
batches of the tenure's last whole walk took where that is longer, and the publication's two store calls, and behind it the time the last
pass measured beside its units, multiplied by the table's units over that
pass's units where the table has grown, and by two at the most. Where the
last measured pass ran while the storage evicted nothing, or began so and met
the first eviction on its way, and an eviction has
come since, its time a run and its time beside its units count one and a half
times: on an NVMe device a pass over a full table took longer a unit than the pass
ahead of it. The walk
of a pass takes a twentieth of the owner's thread: it visits at most 64 slots,
reads the storage clock ahead of them and behind them, and then rests 19
times the time between the two readings, a millisecond at the most. Where
the owner's turn outlasts that rest, the time beyond it pays for further
batches of 64 on the next turn, a nanosecond of walking for each 19, up to
the 41 slots of the device kind, or ten times as many on an NVMe device, so
an owner whose turns are long walks the device kind's count of slots a turn.
A walk goes at that count of slots on
every turn, with no reading and no rest, while a planned exit runs, is
accepted or has asked its pass, while a roll is due at the tenure's last
block, once the blocks left to the capacity are at most the margin and half
of what the pass lets in, and where the clock gives no
reading. While a walk rests, each removal of a resident that it has yet to
reach takes an entry of the pass's side list, which holds one for every key
slot. Its
roll then takes that checkpoint and runs no pass: it stops changes, seals
the open block and certifies the journal's end in the store
(`host::plan::tests::roll::a_tenure_publishes_while_fills_go_on_and_its_roll_starts_no_capture_pass`).
A roll that finds no checkpoint of its tenure within half the delta blocks of
the journal's head, 8,193 of a region of 16,387, runs the pass itself and
refuses each PUT for its length. A tenure whose pass lets in more changes
than those blocks hold, and no more than the whole region, starts it where
its cut lies half the delta blocks
under the bound: its roll waits for that pass's end and takes its checkpoint,
and each PUT from the last block to that end is refused, the pass's length
less the time those blocks take
(`host::plan::tests::roll::a_roll_that_comes_due_over_a_running_pass_waits_for_it_and_takes_its_publication`).
A tenure whose pass lets in more than the whole region starts none ahead of
its last block, and its roll runs the pass.
No device was read for these figures.

The end of a tenure costs a client two stops: the changes refused while a
pass runs at the end, and the time the next start answers nothing while it
replays the changes above the checkpoint it loads. A roll that takes a
standing checkpoint removes the first and lengthens the second by the blocks
between that checkpoint's cut and the journal's end. A tenure of a record
that names a standby and has no stop runs two passes, the first in the
blocks ahead of its capacity and the second in the blocks ahead of its last block within the roll's reach; half
the delta blocks give both the same room, so that reach admits the longest
pass. Behind a roll the next start replays at most half a region more, inside the
start's budget. With no standby named the roll starts 50 seconds behind the open at
the least where no write of the tenure's metadata area failed, and a tenure
whose blocks end sooner takes no change from its last
block until then.

So the delta blocks bound what an owner takes in the long run. The first
two entries hold for a tenure that takes each block once, which is a tenure
behind such a write:

- **With a standby named** a tenure's blocks bound no rate. The owner takes
  changes at the pace of its device and its store, and each 15,363 blocks
  of a region of 16,387 end a tenure in a restart, which fences every page of the shard's
  coverage again.
- **With no standby named**, on a shard of shared reach whose owner holds a
  composition of its next start, a tenure's blocks are all the
  owner records in 50 seconds: 327 blocks a second over 16,387 blocks, 81 at
  1,024 keys and 20 at 256 keys. A change of a cached key whose refill takes
  a block of its own takes two, so such an owner acknowledges 163, 40 and
  10 of those changes a second. Changes that share a block raise those
  counts, as the records within 2 milliseconds of a block's first do on
  an EBS volume.
  Past that pace the tenure reaches its last
  block, and until its roll each PUT ends failed and each removal that
  needs a record is refused.
- **On a shard of every reach** a tenure takes each delta block and each
  checkpoint slot again once its own settled checkpoint no longer needs it,
  so neither the blocks nor the slots end the tenure. A checkpoint pass is
  due 1,024 blocks, 128 in a delta region of 1,024 to 8,191 blocks and 32 in
  a smaller one, and the blocks that a pass lets in ahead of the last block
  the settled cut allows, and the
  settled publication of that pass gives the tenure the region's blocks
  above its cut. A pass that lets in the whole region or more is due that
  margin of 1,024, 128 or 32 blocks ahead of that last block alone: the log fills during
  such a pass wherever it starts, and the cut of a pass that starts there
  gives the tenure the region less those blocks. That holds while the
  log's head rises: once the head has stood for a view period such a pass
  is due as every other is, by the blocks it lets in, so a burst that ends
  short of those last blocks gets its pass in the quiet behind it and the
  next burst finds the region whole. On an EBS volume and on an NVMe device a
  pass that begins while the log's head rises is due half the region's blocks
  ahead of that last block at the latest. A load that steps up beside the pass
  lengthens it, and the passes behind it do not tell that ahead. On an NVMe
  device a pass that lets in more than that half is due as soon as the one ahead
  of it has ended. On an EBS volume none is due earlier than that half: a pass is
  counted there at its paced share and runs at twice and at four times that share
  once under half the region is left. The log keeps room through a pass that
  lets in no more than that half, 7.9 s at 4,150 blocks a second on an NVMe
  device over a region of 65,536 blocks and 31.6 s over one of 262,144, and no
  new volume takes a longer one. The price falls on a load under the
  limit, which begins more passes a minute. In
  a region of fewer than 1,024 blocks, which a table of up to 255 objects has, a
  pass behind the first one that the tenure timed is due by the blocks it lets
  in and the margin, and begins fewer passes than that half would. On a simulated
  volume of 2.2 ms a unit command an owner of 1,532,000 objects that writes 2,400
  blocks a second has room for a volume that stalls for a second beside the pass
  (`host::plan::tests::pace`). The first pass that a tenure starts
  while its log's head rises is due half the region's blocks ahead of that
  last block, where the blocks it lets in and the margin are fewer: the
  tenure has measured no pass beside its changes until that pass ends, and
  half the region is the most a pass lets in while a second pass can follow
  it. A pass at the tenure's open starts ahead of every change and does not
  count as that pass. A pass over more than twice the units of the last
  measured pass is due there as well. A tenure that opens with the settled cut more than that
  margin under its first block has published nothing of its own
  and starts a pass at its open. This rests on the premise
  COMPLETED-LANDS-NO-LATER of
  [the storage assumptions](storage-assumptions.md), which is taken for the
  owner's own writes on a drive of its host and on an `io2` volume that a
  second host can attach, and it ends for a
  tenure with the first write of its metadata area that ends without a
  completion the device posted with a success status, a posted error among
  those ends: that tenure takes no block and no slot a
  second time from there on. Its last block is the last one that its settled
  checkpoints had given it by that write: the last of the region's blocks
  from its first or, where it had taken blocks again, the block one region
  above the cut of its last settled checkpoint, so the blocks it was given
  ahead of that write stay its own. A block whose write ended so is written
  again at its own place, with the same bytes, where the device posted an
  error status for it, and its place takes no other block in that tenure.
  The tenure's roll is due that margin ahead of its last block.
  A due roll of such a tenure starts whatever
  the tenure's age where the supervisor started its incarnation 50 seconds
  or more behind the start before it, or as its first: one failed write then
  costs the roll, the supervisor's wait of 1 second behind an incarnation
  that ran under 50 seconds, and the next start. A second such tenure in a
  row was started inside those 50 seconds, so its roll starts 50 seconds or
  more behind its open, and until then it serves hits and takes no change
  past its last block. A device that fails such a write in every tenure
  therefore restarts its owner twice in 50 seconds and the first tenure's
  age, where a tenure that fills its blocks restarts once in 50 seconds.
  Each restart costs its start, and a pass of its own where the failed write
  was a checkpoint unit's. At such a roll the owner writes one line to its
  standard error, which the unit's journal keeps: it names the cause,
  `journal-write-failed`, and says whether the roll starts with no wait or
  once the tenure is 50 seconds old. No alarm row counts restarts. The row
  `handoff-due` fires for the tenure that waits at its bound through three
  reports. An owner whose supervisor gives its start no such word, an
  earlier build's among them, rolls 50 seconds or more behind its open as
  before. Such a
  tenure acknowledges changes at the pace of the entry above.
  On the plan's simulated device a tenure of 64 keys, one of 256
  and one of 1,024 took 200 changes a second, a block each, through 2,072,
  3,081 and 6,099 blocks with no change refused and no roll
  (`host::plan::tests::ring`). A tenure of a shared record that names no
  standby, as an owner of kind `ebs` holds behind a takeover, took the same
  three loads through the same blocks with no change refused and no roll,
  where a tenure that wrote each block once took 20, 81 and 327 blocks a
  second at the most. Such an owner now takes changes at the pace of its
  device and its store, and it rolls where a write of its metadata area ends
  without a success that the device posted, where a restart is asked of it,
  and where its process ends. No device ran for these figures, and a pass
  beside fills at a drive's pace is not in them.
- **Near that bound a block gathers.** A tenure that turns takes its
  region's blocks, less the 1,024 that a pass starts ahead, over the time of
  two passes: a pass cuts at the log's head, and its settled publication
  gives the tenure the region's blocks above that cut. Sealed at the kind's
  age a block carries about one change of a cached key, its removal and its
  refill, so such an owner was acknowledged about as many changes a second
  as that bound has blocks. The log paces the seals of a tenure that turns
  (`paces` and `flush_due` in `crates/kestrike/src/storage/recovery/suffix.rs`). The
  duties give it the time of one pass as they count it for a pass's start,
  and the log charges each block it seals that time over three quarters of
  the blocks one pass may take. While the charges lie less than a quarter of
  a pass ahead of the clock a block seals at the kind's age, as before; past
  that one block seals for each charge, and the records that arrive
  meanwhile share it. A block rests one charge behind its first record at
  the most, and at the most the cap of its device's kind: 50 milliseconds on
  an NVMe device and a rotating disk, 10 on an EBS volume. A block that is full, a pass's
  cut and a planned exit seal at once, and an INVALIDATE is acknowledged
  behind its stored page as before. By the paced writes of its units alone,
  over a region of 65,539 blocks an owner of 8,000,000 keys, whose pass of
  195,122 units is counted at 7.99 s, is charged 330 microseconds a block,
  and one of 20,000,000 keys, 487,805 units and 19.98 s, is charged 825:
  3,027 and 1,210 blocks a second, where the age of 250 microseconds seals
  4,000. Over the 262,147 blocks that a new volume of 64 GiB or more lays
  out for either, both are charged less than the age. An owner whose pass is
  counted under 6.04 s over the shorter region, or under 24.48 s over the
  longer, is charged less than the kind's age and seals as before.
  On an EBS volume, whose age is two milliseconds, an owner over 16,387
  blocks whose pass is counted under 11.52 s is charged less than that age
  and seals as before, and one whose pass is counted at 57.61 s is charged
  the cap of 10 milliseconds. From that pass on the charge is longer than
  the cap, and a block that is not full seals at the cap: the tenure seals
  up to 100 blocks a second, more than its pace counts for a pass, and where
  its changes outrun the blocks that its settled passes give back, the owner
  sheds load. A PUT that finds the journal's room short waits for it and
  then ends failed with none of its bytes sent but those ahead of READY, and a removal that needs a
  record is refused, each ahead of its acknowledgment. The cure is a shorter
  pass or fewer keys. Both passes are calculated from the region's blocks;
  no owner ran for them.
  **What the journal's region of an `ebs` owner carries.** A checkpoint pass gives
  back only the blocks written ahead of its begin, so the region has to hold
  the blocks of two passes. The figures here are of a region of 16,384
  blocks; a new volume can hold a longer one
  ([The delta region of a volume](#the-delta-region-of-a-volume)). A pass writes and
  reads back one unit for each 41 objects, so its length follows the objects
  that the volume holds. The start's line and the table of
  [The delta region of a volume](#the-delta-region-of-a-volume) give the count for
  your keys.

  <!-- figures: input -->
  In simulated cases of `host::plan::tests::pace` the journal took the
  records of each fill for 20 seconds at these rates over this region, beside a store
  of 20 ms a call. The objects are a count that the case gives the pass, which walks
  the slots faster than the plan does. No client's PUT ran there:

  <!-- figures: input -->
  | Objects given to the pass | Blocks a second |
  | --- | --- |
  | 1,500,000 | 3,500 |
  | 1,532,000, with unit commands of 2.2 ms | 3,400 |
  | 3,000,000, with unit commands of 0.5 ms, on a volume that states 256,000 operations and 4,194,304,000 bytes a second | 3,200 |

  A pass on a device can take longer. On one volume under a high load,
  beside passes over 1.53 million objects, the journal had no room for some of the
  PUTs, and at half of the volume's rate none was refused: one run each, under a
  build whose pass sent one command at a time.
  The first two rows are of a journal that sends one block a command. An owner that
  states both rates, as in the third, sends up to 16, and what such a journal carries
  stands under [What a region carries](#what-a-region-carries).

  Past the rate that the region carries it fills, and a PUT is held first and then
  refused
  ([How many objects an owner keeps up with](#how-many-objects-an-owner-keeps-up-with)).

  **What the journal's region of an `nvme` owner carries.** The region is 65,536
  blocks, or 262,144 on a new volume of 64 GiB or more from 335,832 keys on,
  and two passes have to fit it here as well. The plan counts a pass at 400 MB a
  second and 4,250 nanoseconds an object. By that count the millions of objects
  times the blocks a second stay under 6,900 over 65,536 blocks and under 27,600
  over the longer region:

  | Blocks a second of one owner | Most objects over 65,536 blocks | Over 262,144 |
  | --- | --- | --- |
  | 1,200 | 5.7 million | 22.9 million |
  | 2,400 | 2.8 million | 11.4 million |
  | 4,800, what the plan counts for a drive at its rate | 1.4 million | 5.7 million |

  Plan by this one price of an object, at each size of the table. Over a large table
  a pass took less than it: over 65,536 blocks an owner of 14.5 million
  objects had no fill refused at a quarter of its drive's rate, and some refused at
  half of it. Near the drive's rate a pass took longer for each object than at half of
  the rate, so a small table does not free an owner there.

  Past the edge a deployer takes more owners or larger objects. Each owner has a
  region of its own, and near its edge the log gathers more records in a block,
  so its blocks fall with its part of the fills. At nine tenths of a drive's rate
  one owner of 14.5 million objects had fills refused over 65,536 blocks, and two
  owners of as many each, which shared the rate, had none. Over 262,144 blocks one
  such owner had none refused up to the drive's rate. A drive that holds 79 million
  objects and takes 4,800 blocks a second asks eight owners by the plan's count,
  which is on the safe side, over the shorter region and four over the longer,
  each with an equal part of both, and a drive takes eight ranges at the most
  (`Split::new` in `crates/kestrike/src/failover/identity.rs`). A host may have no
  room for so many. Each owner takes a network interface, so each of the eight
  drives of an i9g.48xlarge takes two owners and each of the four of an
  i9g.24xlarge three
  ([What a host needs for several owners of one drive](#what-a-host-needs-for-several-owners-of-one-drive)).
  At 4,800 blocks a second for the drive two owners over the longer region carry
  22.9 million objects by the same count, and three carry 51.7 million. A drive
  that is to hold more takes larger objects or fewer fills a second. No drive was
  read with four owners at that rate. A start reads up to 1,074 MB of the longer region back
  at the drive's pace, and in 5.4 s under a part of 200 MB a second where
  owners divide the drive.

  **What the journal's region of an `hdd` owner carries.** Its region is 65,536
  blocks too, and 262,144 on a new volume of 4,370 GiB or more from 335,832 keys
  on. The units of a pass take 2.98 s for each million objects once the journal
  or a roll waits for it, and the plan counts 0.84 s beside them. So the millions of
  objects times the blocks a second stay under 8,500 over the first and 34,300
  over the second. Where nothing waits for a pass its units take 95 s.

  At 9.45 million objects a pass that nothing waits for takes some 900 s. The
  ticket `checkpoint-stale` fires where the checkpoint that the record names has
  stood for more than 900 s, so an owner of that many objects or more can fire it
  inside a sound pass
  ([RB-route-recovery](runbooks/failover/RB-route-recovery.md)).

  By the plan's count two passes stop fitting the region named at these counts of
  objects, which are `carried_objects` of such a volume:

  | Kind | Region, blocks | Blocks a second | Objects |
  | --- | --- | --- | --- |
  | `nvme` | 65,536 | 4,800, what the plan counts for a drive | 1.4 million |
  | `ebs`, no rate stated | 16,384 | 3,300, the most that the plan counts | 1.5 million |
  | `hdd` | 65,536 | 5,818, what the plan counts for a large volume | 1.4 million |

  A new volume that is large enough and has the bandwidth lays out the next longer
  region for these counts
  ([The delta region of a volume](#the-delta-region-of-a-volume)), which fits
  four times the objects at the same blocks a second: 5.7 million on
  `nvme`, 6.2 million on `ebs` and 5.9 million on `hdd`.

  `kestrike-inspect plan` prints the plan's count for the keys it is given, on
  its line `journal`: the blocks a second that two passes over a full table
  leave room for (`blocks_a_second`), and the most that the owner seals
  (`sealed_blocks_a_second`). It counts a pass's units at the kind's pressed
  share, on `nvme` at 400 MB a second and on `ebs` at an
  eighth of the stated bytes a second where that is more, and the walk of the
  slots beside them: with no stated rate, 5,171 blocks a second for
  1,000,000 keys on 64 GiB, and on `nvme` 1,903 for 14,500,000 keys over
  262,147 blocks. The wait for each unit command comes on top, so a
  device can carry less.

  <!-- figures: input -->
  **A volume that clients drive to its full rate for minutes holds single
  commands back, and longer under a deeper table.** An `ebs` owner that states
  16,000 operations a second keeps up to 96 commands in flight. On such a
  volume with two hosts attached, a read's 99th percentile at the full rate rose
  with each step from 16 commands in flight to 96, and the volume carried the same
  rate each time. At nine tenths of the rate it was as low with 96 as with 24.
  Where the tail of a hit
  counts, plan a volume's load at nine tenths of its stated rate or less. This was
  seen on one volume, in raw commands, and is no bound.

  **An owner's uploads wait there as well.** Its journal has one write command
  out at a time, and on a volume that states both rates and over a delta region of
  8,192 blocks or more its queue holds 32 blocks
  in all, the open one and those of the write under way among them: behind a command
  of 16 blocks it takes 16 more. On a volume with a second host attached that was
  driven past its rate, that command stood long enough for the queue to fill.
  Uploads whose bytes were written then waited for the journal's next block,
  some were declined and sent again, and the slowest ended later than with one
  host. No upload was lost and no wrong byte was served. Just under the
  volume's rate and below it the owner served its uploads alike with one host
  and with two. So plan the uploads of a volume with a standby at nine tenths
  of its stated rate or less, as its hits.

  In simulation an owner so paced was acknowledged nearly each change offered, also
  under a pass longer than the cap counts for, where one that seals at the kind's
  age was acknowledged a part of them.

A PUT is granted, and its client sends its bytes, while the journal has room
ahead of its reserved end for a record of the widest body, 5 blocks, for each
PUT that holds a grant and for itself, and one block more. The last 5 blocks
ahead of each end of a tenure's journal therefore record removals alone.
A PUT that finds that room short waits for it while its client asks, until 3 ms
ahead of its own deadline, and then ends failed with none of its bytes sent but those ahead of READY; where one step of the store can record
the room, the wait makes that step due. A step of 64 blocks holds 12 grants
at once, a step of 256 blocks 51 and a step of 2,048 blocks 409, so an owner whose plan has more PUTs
than its step holds grants keeps the others waiting for a publication ahead
of them.

A grant that no byte follows holds its room until the PUT's deadline, which the
owner caps at 30 s (`max_wait_us` in `crates/kestrike/src/host/plan.rs`), or
until its client opens a session again. Under 256 keys the step is 64 blocks,
so one client that dies with its share of the 23 grants of an `nvme` owner can
stop the PUTs of every other client for that long. Each PUT that waits
meanwhile ends failed at its own deadline with none of its bytes sent but those
ahead of READY. On a simulated drive the PUTs of one client stood still for 28 s
beside one dead client of two, and for 29 s beside two of three, up to the
thirtieth second.
Set `keys_max` to 256 or more on a drive with more than one client: the step
is then 256 blocks, and no PUT of the same runs waited
(`host::plan::tests::flush::clients_that_die_with_grants_stop_the_others_until_30_s_under_256_keys_and_at_256_do_not`).
No device ran for these figures.

A checkpoint pass alone raises the journal's capacity. Ahead of it a PUT's
grant also leaves one block in 128 of the region for INVALIDATEs, 32 at the
most, and an eviction or an expiry is refused where it would take one of
those or a granted PUT's 5. A region of fewer than 128 blocks leaves none.
In a larger one, while the journal has no more blocks below its capacity than
those and 5, the flush interval alone seals no open block that holds
INVALIDATEs alone. 32 full blocks take at least 1,728 INVALIDATEs. On `nvme`
they take at least 5,056 where the running session stored each object, and at
least 3,840 where an earlier one did, as behind a restart or a roll.
On `nvme` and `hdd` a device whose atomic unit is below 4,096 bytes gets a tag
in each sector of a block behind the first, so 32 full blocks take fewer: at
least 1,664 on `hdd`, and on `nvme` at least 4,928, or 3,712 where an earlier
session stored each object. Plan a mix of the two sessions with the count of
the earlier one
(`storage::recovery::suffix_invalidate_room_tests::the_kept_blocks_take_54_invalidates_each_and_158_or_120_in_the_short_form_and_a_replay_reads_each`).
A block that is sealed before it is full takes fewer. A checkpoint pass and a
planned exit seal the open block, and so does the flush interval once the block
also holds the record of a PUT, an eviction or an expiry. The journal takes no
record, an INVALIDATE's included, while the oldest block that is not yet
durable took its first record longer ago than the stall bound of
`1 << 40` nanoseconds, about eighteen minutes (`Stalled`).

A journal that is closed while its tenure requires it has no room for a
PUT. A tenure that opens on a volume with no checkpoint requires its closed
journal from the first unit write of its first checkpoint pass until the
journal opens behind that pass's publication. A PUT that arrives in that
span waits in the same way: it is granted where the journal opens inside its
wait, and it ends failed with status 3 (`Contended`) and none of its bytes
sent but those ahead of READY where the wait ends first. A PUT of several extents ends so at its
PREPARE there. The span
lasts the pass's unit writes and the store's calls for its publication and
for the open. On the plan's simulated device a PUT that arrived at the
span's start was published at a store call of 10 ms and at one of 20 ms
(`host::plan::tests::a_put_behind_a_fresh_tenure_s_first_unit_write_waits_for_the_open_ahead_of_its_grant`).
No device and no store ran for that case.

A restart behind a tenure that filled 16,387 blocks reads them again, on an EBS
volume in 257 reads of 262,144 bytes, sixteen outstanding. No device was read
for this page. The agent calls an owner unhealthy once its last status is older
than 60 seconds. A start renews that status while its commands complete, for 600
s at the most. Behind repeated starts that ended ahead of serving it renews
nothing.

An owner whose tenures take their blocks and slots again restarts for no
load of its own, and one such write costs it one roll. The next sentence
holds for an owner whose every tenure meets such a write.
So an owner that rolls under a steady load restarts once for each region of
delta blocks that its changes fill ([How a tenure ends](#how-a-tenure-ends)):
each 43 minutes at 6 blocks a second over 16,387 blocks, and about every
50 seconds where no standby is named and each tenure fills its blocks. No
document bounds the whole time an owner is dark across a restart. Read it on your
own host as the time from the stop to the next answered GET.
[Silence does not name a successor](agents/hosted-client.md#silence-does-not-name-a-successor)
promises a client no time to service.

Behind a planned end of an incarnation that ran 50 seconds or longer the
supervisor starts the next one with no wait. Behind a planned end of a shorter
run it waits 1 second, and behind every other end 1 second that doubles to 8
over ends in a row
(BACKOFF-FIRST in `crates/kestrike/src/host/supervise.rs`). So the
supervisor's backoff is no part of that time for a roll that comes 50 seconds
or more behind its incarnation's start. The 50 seconds are
the least time a roll over a record that names no standby stands behind its
tenure's open where no write of its metadata area failed, so a planned end that
comes sooner is held as one that can repeat at
once: a roll that a shard with a standby starts inside 50 seconds, a roll
behind a failed write of the metadata area in a tenure under 50 seconds, a
requested restart and a transfer that soon wait the second.

How long a roll with no standby named leaves GETs unanswered is not known for a
device. It holds the roll's own time, the next start's, and the supervisor's wait
where one applies.

One part of that time follows from the plan. A warm start reads its
checkpoint slot and the delta blocks behind it before it serves, in commands
of the attach shape's length, 262,144 bytes on an EBS volume and a rotating
disk and 131,072 on an NVMe device, sixteen outstanding at the most, one for
each maintenance buffer (`pools` and `recovery` in
`crates/kestrike/src/host/plan.rs`). The plan's recovery share of 64 MiB a
second is its one owner's, and these reads run outside a share of one owner
(`IoShare::charges_load` in
`crates/kestrike/src/storage/recovery/io_share.rs`): the owner serves its
first request behind its load, so the read takes the device's time. The
share goes on pacing the serving owner's capture pass and journal blocks. A
slot holds 41 entries in each unit of 4 KiB behind its first unit, so a
checkpoint of 131,072 objects is 13,099,008 bytes in 51 commands, and one of
1,835,008 objects, about the most under the absent `engine_bytes`, is
183,328,768 bytes in 700 commands. A larger `engine_bytes` admits more, and
the read grows with them.

On a device that serves sixteen commands side by side the read takes the count
of commands times the answer time, over sixteen, and no less than its bytes
over the volume's rate: for the 700 commands 0.04 s where the device answers
262,144 bytes in 1 ms, 0.44 s where it takes 10 ms, and 0.2 s at the least at
1,000,000,000 bytes a second. A share that its host divides over more than one
owner charges these reads. The plan divides one on `nvme` alone, where an
owner's part of 200,000,000 bytes a second admits the 183,328,768 bytes in
0.9 s. Sixteen commands keep up with that part on a
device that answers 131,072 bytes inside 10.4 ms, so the charge lengthens the
read on such a device and leaves it as it is on a slower one. A region of
16,387 delta blocks adds at most 67,121,152 bytes in 257 commands of the same
kind, and one of 262,147 blocks 1,073,754,112 in 4,097. The
commands at and behind the journal's first unwritten block are issued a second
time.

For a larger owner the rule is the same. A slot is 4,096 bytes for each 41
objects that rest and one unit more: one of 8,000,000 objects is 799,223,808
bytes in 3,049 commands, 0.2 s where the device answers a command in 1 ms and
1.9 s where it takes 10 ms, and one of 20,000,000 objects is 1,998,053,376 bytes
in 7,623 commands, 0.5 s and 4.8 s. A volume of 1,000,000,000 bytes a second
takes 0.8 s and 2.0 s at the least. With the 4,097 commands of the longest delta
region, full, behind it, at 10 ms a command the two reads take more than 60
seconds from 241,155,687 objects on. The owner renews its status while their
commands complete, for 600 s from its start at the most. Under a share that its
host divides, the same bytes go over the part: 4.0 s and 10.0 s at a part of
200,000,000 bytes a second, and more than 60 seconds from 109,369,100 objects
on.

`host::plan::tests::a_warm_start_of_the_plan_reads_its_checkpoint_slot_in_commands_of_256_kib_sixteen_at_a_time`
holds the commands' count and the sixteen outstanding for 131,072 objects on a
simulated device that holds each command 1 ms and 10 ms, and
`host::plan::tests::a_warm_start_of_the_plan_s_one_owner_reads_in_its_commands_time_on_the_device`
holds that the read ends inside the time its commands take one behind
another at 1 ms each. No run on a device stands behind these figures, and the stages behind
the read, which convert, install and publish the entries, are not in them.

Where the device cannot read a command, the load reads the command's units
one at a time. It opens without the units that stay unreadable, up to 4 in a
load on either device, and holds the start above that
([the durability record](durability-guarantees.md) states the rule).

Another part of that time is the fence of the coverage. A start reads and then
writes each of the shard's `B` pages ahead of its first answer
(`Fencing::fenced` in `crates/kestrike/src/storage/cache/coverage.rs`), in
store calls of 64 pages, and of fewer where 64 pages of `C_page` bytes pass
sixteen times the 409,600 bytes of the store's item: as many pages as
those bytes hold, sixteen at the least. That is two store round trips for
each such call, so 32 round trips for 1,024 pages where a call carries 64,
and up to 30 s on a table sized by
[the store guide's rule](agents/reconciler.md#store-reads) for one start.
Where starts share what the table admits, a fence goes on for as long as
it fences a page inside each 30 s, to 600 s, and its host reads healthy
for that time.

<!-- figures: input -->
A start beside owners whose purges ask the table's whole figure shares the
table with them, write by write. A start asks a page whose write the table
throttled again 1 ms behind the pass, and 100 ms behind a pass with a read
that returned no value, and an owner asks its own throttled page again a
thirty-second of its view period later. So such a start takes longer than alone, and
in a model of the table it took longer again under a wait of 100 ms behind each
throttled pass. The purges and a start that is to fence its pages in 30 s ask the
table on average for
`N x r x U + P x U / 30` write units a second, for `N` owners at `r`
INVALIDATEs a second each on pages of their own, `U` write units a page write and `P` pages of the starting shard. For
the 28 owners of 5 INVALIDATEs a second each, beside a start of 430 pages at 301
write units a page write, that is 46,455 write units a second. This is the
demand on writes alone, and the start's reads come beside it
([Store reads](agents/reconciler.md#store-reads)). A table that admits fewer falls
behind that demand. One that admits as many ends the start in 30 s only where its
units reach each page as it asks and its calls are answered in time: with units to
spare, a page whose partition of the table is at its limit, or whose calls are
slow, stays unfenced. An incomplete pass that the store held, by a throttled write or
a read with no value, gets no further retry where its check finds 30 s with no page
fenced, and the start then ends without serving. A pass of slow calls is
not cut short, so a start can fence its last page later than that and serve. No
provider's store was called for
these figures.

Two rules for a planner follow from the two bounds:

- **Size an owner of 4,096 keys or more by its keys times its changes.** A
  tenure that its delta blocks end takes about as many changes that arrive
  apart as its layout holds delta blocks. Where the roll that ends it runs
  a checkpoint pass, the pass covers every resident; a roll runs none where
  a publication of its tenure stands near the log's head
  (`publication_stands` in `crates/kestrike/src/host/duties_roll.rs`). Over
  `n` residents the pass writes and reads back
  `1 + ceil(n / 41)` units in runs of the attach shape's command length,
  one command in flight, which is `2 * ceil((1 + ceil(n / 41)) / 64)`
  commands on an EBS volume (`CapturePolicy::in_runs` in
  `crates/kestrike/src/storage/recovery/capture_policy.rs`; `UNIT_ENTRIES` in
  `crates/kestrike/src/failover/records.rs`). The roll stops fills while
  its pass runs. The least region of an EBS volume holds 16,387 delta
  blocks from 4,096 keys on, that of the other kinds 65,539 from 16,384 keys
  on, and a longer one stands where the volume's rate or its passes ask for
  it ([The delta region of a volume](#the-delta-region-of-a-volume)). Over a
  region of one length the share of changes that an owner refuses for its
  passes grows with its keys times its changes a second times the device's
  answer time, and a longer region lowers it. While the blocks still grow
  with the keys, the share does not grow with them. This page gives a pass no
  length in seconds, since the plan holds no answer time of a device. A roll
  that has not withdrawn the tenure inside 10 seconds resumes it in place.
- **The time a suffix step takes bounds the changes a second.** A suffix
  step reserves the log 2,048 blocks above its head, and
  the owner sends a step ahead of its period once the head stands within
  1,024 blocks of the reserved end (`suffix_bounds` in
  `crates/kestrike/src/host/plan.rs`; `Duties::needed` in
  `crates/kestrike/src/host/duties.rs`). Those are the counts of a delta
  region of 8,192 blocks or more. In a smaller one of 1,024 blocks or more
  the two are 256 and 128 (`SUFFIX`), in one of fewer 64 and 32
  (`SUFFIX_SMALL`), and each 1,024 below reads the second of the two. A
  change that arrives alone takes
  a block, and the log admits a change only up to the reserved end. So
  from that step's submit until the log takes its new end the log admits at
  most 1,024 such changes. That time holds the wait for the store lane, the
  step's store request and the apply behind its commit, and an owner whose
  changes arrive apart faster than about 1,024 in that time has the rest
  refused until the log takes the new end. `view_us` paces the steps where the step by need is held: behind
  an early step that stored nothing, and behind the second store error of a
  run, the next step waits for its period (`Duties::stepped`). No case
  holds a figure of this rate on a device or against a real store.

A row of restarts takes no room that adds up. In simulation an owner restarted by
clean stops over and over left the store as many records and bytes as behind the
first, and the volume record stood as it was. Each restart wrote each coverage page
once and raised the attempt count of the shard record by one. A slot that a tenure
retires in its last turns keeps its unit until the next start frees it. The
run is one of small parts, so it shows nothing of a cost that grows with the
objects at rest.

## Invalidated keys

A shard's coverage keeps the key and the version interval of each
acknowledged invalidation as an entry of 48 bytes (`ENTRY_LEN` in
`crates/kestrike/src/storage/cache/coverage.rs`) in one of its `B` store
pages, each of at most `C_page` bytes. Coverage never shrinks, and a page
past `C_page` is written saturated, which refuses every version of every key
on it. Both values are fixed when the shard is created
(`crates/kestrike/src/failover/records.rs`), so they are chosen once, for the
shard's life.

Three bounds hold the distinct keys that a shard invalidates over its whole
life, and the lowest one binds:

- **The pages.** They hold at most `B x C_page / 48` such keys before they
  saturate, fewer where a key holds several intervals. The creation of a
  shard record refuses a `B` above 2,400, the most pages whose fence pass
  the rule holds inside 30 s (`fence_fits` in
  `crates/kestrike/src/storage/cache/coverage.rs`).
- **The store's limit on a page.** The creation of a shard record refuses
  a `C_page` above the largest value that its store class commits under
  one of the shard's page keys, and names both sizes
  (`CodecError::PageCap`; `Store::limit` in
  `crates/kestrike/src/storage/store/contract.rs`). The production class
  commits a page of at most 409,600 bytes less 38 and the length of its
  key `page#<shard>#<page>`, 409,554 bytes at the most, so a page holds at
  most 8,531 entries whatever `C_page` a creator asks for: `B` pages take at
  most `B x 8,531` entries, and the next bound is the lower one only from
  431 pages on.
- **The create's ceiling.** The creation of a shard record refuses pages
  that take more than 3,670,015 entries, whatever `B` and `C_page` give
  them (`coverage_ceiling` in `crates/kestrike/src/host/plan.rs`): `B` times
  the entries of a full page, `(C_page - 19) / 48` rounded down, stays at
  or under it, so 2,400 pages hold at most 1,529 entries each.

**The room, and what uses it.** A shard's room is the entries that its
pages take, `B` times the entries of a full page. Under the production
class a page takes at most 8,531, the most that the store's item holds, so
the largest room that the three bounds leave is 3,670,014 entries. Each
acknowledged invalidation of a key that its page does not hold takes one
entry of that room for the shard's whole life. A key takes one entry, and
up to 4 where its intervals lie apart (`INTERVALS` in
`crates/kestrike/src/host/plan.rs`). A page's store key names the shard and
the page number alone, so a restart, a takeover by another owner, a
replacement volume and a new generation each read the pages as the store
holds them, and none of them gives an entry back
([a shard's coverage room](runbooks/failover/RB-route-store.md#a-shards-coverage-room)).

**A full page.** A page that one more entry would take past `C_page` is
written saturated. From then on the owner takes no PUT of a key on that
page, the keys that no invalidation named among them, and from the owner's
next restart or a standby's takeover on each of those keys reads missing: a
warm load restores no object of a saturated page. The invalidation that
fills the page is acknowledged as every other is. No step of this tree
brings a saturated page back.

**The fullest page.** A key's page is a fixed hash of its 32 bytes, modulo
`B` (`page_of` in `crates/kestrike/src/storage/cache/coverage.rs`; a page
stored in page format 1 placed a key by its first eight bytes), and a page
is full at its own count whatever room the others have. In about one count in 1,000 of
evenly spread keys of one entry each, the first page is full ahead of 0.95
of the room on 430 pages of 8,531 entries, ahead of 0.88 on 2,400 pages of
1,529 and ahead of 0.56 on 2,400 pages of 85. The share that a creator holds
is the one of
[RB-activation step 8](runbooks/failover/RB-activation.md#step-8-a-retirement-proves-that-its-volume-is-its-shards):
three quarters of the room, on pages of 426 entries or more for each entry
that a key takes.

**What the page count costs a purge.** A purge is acknowledged behind the
write of its key's page, and one store call carries 16 of the pages that hold
a waiting purge. While a store call brings 16 keys or fewer, up to 1,600
purges a second at a call of 10 ms and 800 at one of 20 ms, the page count
costs a purge nothing. Above that rate the pages that wait grow with `B`, up
to the round of `B / 16` store calls that [a purge the owner
declines](agents/hosted-client.md#a-purge-the-owner-declines) states, 27 calls
for 430 pages and 150 for 2,400. In simulation the longest wait grew with the page
count and with the store's time a call. A shard that takes storms of purges above those rates wants the
fewest pages that hold its room, and a client's deadline for a purge stands
above that round, well above it where the pages are few. The store's bill goes the other
way. While purges arrive, each store call writes every page that holds a new
one, whole, so a burst writes few pages many times.

**How long a room lasts.** At `D` new entries a second on one shard, one for
each invalidation of a new key and one for each interval that lies apart
from the key's others, three quarters of a room of `R` entries are used in
`3 x R / (4 x D)` seconds. Two projections, of no measured service and no
measured owner: a service of 5,000 changes a second over 28 owners, half of
them deletes of distinct keys, sends each owner 89 such deletes a second,
and three quarters of the largest room, 2,752,510 entries, are used in
about 8.6 hours; at one delete in a hundred of the same changes they are
used in about 18 days. No document names the rate at which a service
invalidates distinct keys: whoever creates a shard needs that figure first.
Count it in the service's own log of deletes. A key counts once for the
shard's whole life, however often it is deleted, where the versions that its
deletes name meet. Where they lie apart it counts once for each run of versions
that meet, up to 4. One run more folds the key's runs into one entry, which
covers the versions between them as well, and the count starts again from there.
A later delete can join two runs, and the entries that stand are then fewer than
this count, so the date below comes no later than the need.
At a shard's creation, where the service's rate stands above 0, write down
the date on which three quarters of its room are used at that rate,
`3 x R / (4 x D)` seconds behind the creation, and create the successor
shard by that date
([a shard's coverage room](runbooks/failover/RB-route-store.md#a-shards-coverage-room)).

**What the entries cost at each start.** An entry is paid for when its
invalidation commits, and again at every start for the shard's whole life.
A start reads and then writes each of the `B` pages whole, whatever the
tenure before it changed (`Fencing::fenced` in
`crates/kestrike/src/storage/cache/coverage.rs`), so its price follows the
pages' size and not the changes. Under the production class a page write
costs one write unit for each started 1,024 bytes of its item, and a page
read one read unit for each started 4,096. A tenure takes its checkpoint
slots and its delta blocks again ([How a tenure ends](#how-a-tenure-ends)),
so an owner whose device posts a success for each write of its metadata area
starts where a restart is asked of it or its process ends, and its changes
set no count of starts a day. A write of that area that ends otherwise ends
the second use for its tenure, which rolls once: by its slots, or by the
blocks that its settled checkpoints had given it.
The tenure behind that roll takes them again. The figures below are of an
owner whose every tenure meets such a write, and they bound what such
writes can cost. A tenure behind such a write ends by its delta
blocks ([How a tenure ends](#how-a-tenure-ends)), so an owner starts once
for each region of blocks that its changes fill: 15,362 blocks of a
region of 16,387. The two rules multiply: `B` page writes of the pages' size
for each region.

At 6 blocks a second, which is 3 changes of a cached key a second where the removal
and the refill take a block each, a tenure lasts 2,560.3 s and a day holds 33
starts. The price of a longer tenure is a longer replay at a start
([How a tenure ends](#how-a-tenure-ends)). By the two unit rules, on pages
of equal counts, at 33 starts a day:

- 430 pages of 233 entries, 100,190 entries: 4.8 MB and 4,730 write units
  a start, 0.16 GB and 0.16 million write units a day.
- 430 pages of 2,326 entries, 1,000,180 entries: 48.0 MB and 47,300 write
  units a start, 1.6 GB and 1.6 million write units a day.
- 430 pages of 6,401 entries, 2,752,430 entries: 132.1 MB, 129,430 write
  units and 32,680 read units a start, 4.4 GB and 4.3 million write units
  a day.
- 1,024 pages of 2,688 entries, 2,752,512 entries: 132.1 MB and 130,048
  write units a start, 4.4 GB and 4.3 million write units a day.

A shard whose 430 pages are full, 8,531 entries each and 3,668,330 in all,
takes 176.1 MB and 172,000 write units a start.

The starts follow the blocks: 5 a day at 1 block a second, 56 at 10, 303
at 54 and 562 at 100, and up to 1,728 times a day on a shard of shared
reach with no standby named,
52 times these figures.

An entry of the third row costs 1.6 write units for each day it stands.
Its commit, alone in a page write, costs the 301 units of its page once, so
the starts pass the commit's price after 193 days. The pages' shape sets that
price: at three quarters of its entries a page write costs 301 write units
on 430 pages, 127 on 1,024 pages and 54 on 2,400 pages. Where each delete
takes a page write of its own, the 2,500 deletes a second of the first
projection cost 752,500, 317,500 and 135,000 write units a second on those
shapes. The starts write more
page bytes than the changes of their tenures wherever fewer than `B` of a
tenure's 15,362 blocks each take a page write: 1 block in 36 on 430 pages
and 1 in 15 on 1,024. No store of a provider was called for these figures, and a
start's store calls took no time in the runs.

A warm start charges its budget nothing for the coverage: it reads the
table through its fencing's own pointer (`WarmSource::new` in
`crates/kestrike/src/storage/volume/warm.rs`), so a restart and a takeover
load warm whatever keys the pages hold.

The ceiling bounds memory that no budget holds. Behind its fence an owner
keeps each entry of its pages in the page's value, in the coverage's table
and as a mark, and a page that the tenure wrote adds an index of its keys:
at most 208 bytes an entry by the sizes of those types, 763,363,120 bytes
at the ceiling, beside the budgets above. A table that grows holds its old
form beside the new one, up to 56 bytes an entry more. The copy runs with
the coverage's later changes, at most 64 entries for each entry a change
adds, and the old form's slots are released as they are copied. Where the
changes stop, both forms stay until the tenure ends. The figure at the
ceiling holds both. Inside a start the coverage can stand a little above the 208
bytes an entry, and at the ceiling each start that was read stood under the
ceiling's bytes.

## When a host or a volume is lost

- **A host.** The shard's named standby takes the shard over on the same
  volume. [The durability guarantees](durability-guarantees.md) state what a
  write keeps across it, and the successor's start can lose what each next
  start loses: an object that was put while the clock read untrusted, and what
  the gets had marked since the last checkpoint pass
  ([What a full volume keeps](#what-a-full-volume-keeps)). The shard then has
  no standby until the zone loop
  designates one, and until then the successor's tenure ends as a tenure
  with no standby does
  ([How a tenure ends](#how-a-tenure-ends)). The loop admits 16 new attach starts in 600 s, and a shard
  that has no standby for 600 s is meant to raise the alarm
  `no-standby-past-target`. On this tree that alarm stays quiet behind the
  warm-up hold for a run whose every directory lists a host in the zone
  ([RB-route-standby-capacity](runbooks/failover/RB-route-standby-capacity.md),
  last paragraph).

  Until the standby serves, the shard has no serving process, for a sum of
  four times. Size the origin, or the limit in front of it, for that time:
  at nine hits in ten gets it meets ten times its load, and at ninety-nine in a
  hundred, a hundred times. The standby's detector reads the host silent
  behind its onset count of empty windows and the votes of one probe round. The caller of the
  host agent sets the window and the count (`DetectBounds` in
  `crates/kestrike/src/failover/detect.rs`), and test code alone builds an
  agent, so this page has no figure for that span. Where the owner's
  process ends and its host's agent goes on, the span starts one restart
  grace later: the agent calls the owner healthy until the process's last
  status is 60 s old (`RESTART_GRACE_US` in
  `crates/kestrike/src/host/agent.rs`), so a restart in place has that
  time. A process that reports `Held` is called unhealthy at the agent's
  next turn. The standby's refused
  takeover reaches the zone loop in its host's next report, the loop ends the
  owner's attach on the tick that reads it and calls the detach on the next
  tick: from the detector's reading to the detach, one tick at the least and
  at the most one report period and two ticks. The loop marks the owner's
  entry two settle times and two ticks behind the detach, 620 s at a
  `detach_settle_us` of 300 s and a `tick_us` of 10 s
  (`crates/kestrike/src/failover/zone_loop/config.rs`). So at those values
  and a report period of 10 s the mark stands 630 to 650 s behind the
  detector's reading. That holds while the loop runs, for the first 8
  detaches of a tick (`calls_per_tick`), and where the volume's listing omits
  the owner's instance from one settle time and one tick behind the detach
  on. While the listing keeps the instance, no mark comes, and a person
  first finds out why
  ([RB-retirement step F1](runbooks/failover/RB-retirement.md#step-f1-find-what-stops-the-fence)).
  Only that runbook, with its proof and its approval, leads to a forced detach.
  The standby's agent sends its nomination once in each detector window, and
  the takeover that the first one behind the mark starts writes the shard
  record. The successor's start follows, and no document gives its time.
  A host that stays silent through the detector's
  span and the seal of the standby's next report loses its shards the same
  way, whatever is heard of it behind that seal: the loop ends the owner's
  attach on that report
  ([the reconciler guide](agents/reconciler.md#a-tick-that-runs-over)), an
  owner that reads its attach ended withdraws
  (`crates/kestrike/src/failover/poll.rs`), and no takeover writes ahead of
  the mark. The page `shard-unserved` counts a shard that nobody serves to
  1,083 s at that configuration, so it stays quiet through a takeover whose
  successor serves inside that bound
  ([RB-shard-unserved](runbooks/failover/RB-shard-unserved.md#what-the-code-does)).

  From the takeover on the shard answers at its standby's address, and so it
  does behind a planned handoff and a drain of its owner's host. A client
  process whose slot lists the standby reads on there, with what step C1 of
  RB-handoff states it needs. A client process whose slot lists the owner
  alone reads nothing until the shard returns, the process is started again
  toward the successor, or a second client process stood ready toward the
  standby; no record prints the successor's address
  ([RB-handoff](runbooks/failover/RB-handoff.md), step C1).
- **A volume.** The zone loop replaces it, 1 replacement at a time in the
  zone, and the shard starts cold on the new volume: the objects of the lost
  volume are gone. The new volume takes the shard's `layout` of the
  directory file ([Directory file](agents/reconciler.md#directory-file)). An
  owner refuses a volume whose layout differs from its plan's, so change the
  two together. Shards of one zone may differ.

  How soon the new owner is full is reckoned here as a lower bound, and no run
  gave it. Its start first opens the journal, and reads up to 1,074 MB of the
  longest region back. Then every object has to reach the volume, where it takes
  its own bytes at the least: the keys that you give the owner times their
  bytes, over the bytes a second that the volume states. One worked row: the
  owner of the command under [What to buy](#what-to-buy), with
  `--keys-max 1817671` and `--object-bytes 20000`, on an `ebs` volume that
  states 178,956,971 bytes a second. The read takes up to 6 s at that rate, and
  some 36 GB of objects take 3 minutes and 23 seconds at the least, so the owner
  is full no sooner than that behind the journal's read. Your clients set the
  true time: it is your keys over the PUTs a second that they send, and no
  shorter than this row.

[The failover runbooks](runbooks/failover/README.md) hold the operator's
steps for both.

## How long a deploy takes

A deploy restarts each owner of the zone once, under the deploy gate of the
zone loop, which admits at most one restart a tick
([RB-wave](runbooks/failover/RB-wave.md)). With one host restarting at a
time (`{wave_hosts}` 1) each owner takes the longer of two times:

- two ticks and the time in which the owner answers nothing across its
  restart: one tick until the request leaves, and about one until a report
  shows the new tenure;
- the wave's observation window (`{wave_window_us}`), from the restart to the
  report that ends it.

The first checkpoint of a new tenure comes on top, about 63 s at this plan's
capture ceiling, once behind the first restart of the wave and once at the end
of each color. So a deploy takes that longer time once for each
owner of the zone, and those checkpoints. A `{wave_hosts}` of `c` divides the
owners' part by at most `c`, and never below one tick an owner. The spacing
between two restarts of one host (`{wave_spacing_us}`) takes the place of both
times where it is longer.

**Keep `{wave_hosts}` at 2 or under, and at 1 while a host of the zone reports
itself unhealthy.** Three hosts that report themselves unhealthy at once stop
every takeover that rests on such a report (`SELF_SUSPECT` in
`crates/kestrike/src/host/agent.rs`). A build that fails behind its first
restart at 3 hosts a time then leaves each shard it reached with no owner until
a person acts.

What a bad day adds:

- **A lost host** holds the wave until a person retires that host in the
  directory, since the gate admits no restart while a host of the zone has no
  fresh report (`Gate::unknown_build` in
  `crates/kestrike/src/failover/rollout/gate.rs`). Where the lost host still
  owed a restart, the wave needs a new release id, which restarts every owner of
  each color that it names.
- **A rollback** carries a new release id as well, so it takes as long as the
  whole of each color that the wave has begun, whatever share of it had moved.
- **The zone's own rolls** take no place under `{wave_hosts}`, but each holds the
  restarts of the owners that share a shard with its host. So a wave takes longer
  the shorter the tenures are, and much longer at tenures of 300 s than at 600 s or
  more in simulation.

The effect of the rolls was read from the zone loop and its gate over simulated hosts,
volumes and store, on a simulated clock; the rest is counted by the gate's
rules. No deploy of a real zone was timed, and no document gives the time in
which an owner is dark across a restart.

## What a zone cannot do

- Serve a service as one cache: a client process reaches the hosts of one
  shard, and the service places each key.
- Serve more client processes from one owner than its plan admits, 4 on `ebs`
  with no stated rate, so no more than 4 hosts read a whole zone of such owners.
- Hold an object above 253,952 bytes with its metadata, whatever the count
  of owners.
- Rest more objects on a larger volume once the keys bind.
- Record more blocks of changes than its delta region holds, 16,387, 65,539
  or 262,147 by the volume, in a tenure that takes each block once, as a
  tenure does behind a write of its metadata area that ended without a
  success the device posted
  ([How a tenure ends](#how-a-tenure-ends)).
- Release an invalidated key's entry: coverage never shrinks, and a
  saturated page refuses its keys for the shard's life.
- Move a shard to a standby or replace a volume in a program of this tree:
  both run in the crate's test builds alone.
- Keep a client that names its old owner alone reading across a takeover, a
  handoff or a drain: the shard then answers at another address. A client that names
  both owners sends its next requests to the new one with no restart
  ([the client host's unit](client-host.md#the-unit)), and a request in flight at the move
  can fail.

## How many owners a rate of changes takes

A workload's keys count its owners: its objects over those that rest at one
owner's start ([What one owner holds](#what-one-owner-holds)). A rate of
changes adds no owner to that count by an owner's restarts: a tenure takes
each delta block and each checkpoint slot again, so an owner ends no tenure
under its own load ([How a tenure ends](#how-a-tenure-ends)). In simulation
the session store's owners of 28 and of 56
below, each with a standby named, ran one tenure to the run's stop, with no roll.
Such an owner restarts
where a restart is asked of it, where a write of its metadata area ends
without a success that the device posted, and where its process ends. Its
host report shows changes that wait: `entries.fills_waiting` is the count of
admitted PUTs that wait, as the entry is built, for room in the journal, for
an object slot, for free units or for room for their record. It is a level
and no count of a tenure.

The rule below counts what such writes can cost. It is of an owner whose
every tenure meets one at its open and so takes each block once, on a shard
on an EBS volume whose record names a standby. It gives two counts: the
share of the time in which that owner answers nothing across its restarts,
and what the zone's store table pays for its starts
([A worked example](#a-worked-example)). Both follow from one rule over
four terms of the plan, and the figures under the rule are its arithmetic at
the terms' values. An owner that meets no such write pays none of it.

**The terms.**

- **The changes that end a tenure that takes each block once:** 15,363 over
  a region of 16,387, one for each delta block ahead of the roll's 1,024,
  where each change takes a block of its own, and 64,515 over one of 65,539.
- **The slots:** they end no such tenure. The capture ceiling starts a pass
  once a quarter of the delta blocks stands above the tenure's checkpoint,
  and four such passes span the region
  ([How a tenure ends](#how-a-tenure-ends)).
- **The read of a warm start:** one command for each 64 units of the
  checkpoint slot, at 41 residents a unit, and up to 257 commands more for
  the delta blocks, sixteen outstanding: the count of commands times the
  device's answer time, over sixteen.
- **The supervisor's wait:** none behind a tenure of 50 seconds or longer,
  and 1 second behind a shorter one, which an owner of more than 307
  changes a second has.

**The rule,** for such an owner of `r` residents that takes `c` changes a
second:

1. Its tenure lasts the changes that end it over `c`.
2. Its restart answers nothing for the supervisor's wait and the start's
   read.
3. So the share of the time with no answer is the wait and the read over
   the tenure, the wait and the read together.
4. It refuses no change while two checkpoint passes fit in its tenure, one
   in the blocks ahead of its capacity and one ahead of its last block
   ([How a tenure ends](#how-a-tenure-ends) gives a pass's time).

**Two workloads,** of no measured service. A session store of 50,000,000
objects of 2,048 bytes takes 5,000 changes a second, and a feature store
of 400,000,000 objects of 200 bytes takes 2,000. By their keys they take
28 and 220 owners on volumes of 16 GiB of the kind `ebs` with no stated rate.
The start of such an owner over its mapped volume rests `keys_max` less 11,018
objects, 1,820,863 of them at the most keys, and with one owner fewer neither
workload rests whole. An even share leaves each owner room for 35,148 objects
more in the session store and for 2,681 in the feature store: take more owners
where the keys spread less evenly. Each row spreads the workload evenly over its
owners, and no row gives an owner more objects than that start rests. The two
last columns give the time with no answer, in 100 of the time, where the
device answers a read command in 1 ms and in 10 ms.

| Owners | Residents an owner | Changes a second an owner | Tenure, s | Restarts an hour | Read commands | At 1 ms | At 10 ms |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 28 | 1,785,715 | 178.6 | 86.0 | 41.8 | 681 | 0.05 | 0.49 |
| 44 | 1,136,364 | 113.6 | 135.2 | 26.6 | 434 | 0.02 | 0.20 |
| 56 | 892,858 | 89.3 | 172.1 | 20.9 | 341 | 0.01 | 0.12 |
| 70 | 714,286 | 71.4 | 215.1 | 16.7 | 273 | 0.01 | 0.08 |
| 100 | 500,000 | 50.0 | 307.3 | 11.7 | 191 | 0.00 | 0.04 |
| 220 | 1,818,182 | 9.1 | 1689.9 | 2.1 | 694 | 0.00 | 0.03 |
| 300 | 1,333,334 | 6.7 | 2304.5 | 1.6 | 509 | 0.00 | 0.01 |
| 438 | 913,243 | 4.6 | 3364.5 | 1.1 | 349 | 0.00 | 0.01 |

The first five rows are the session store's and the last three the feature
store's. Whether the device answers in 1 ms or in 10 ms, the count by keys
answers nothing for under 1 in 100 of the time on both workloads. The read
commands are the checkpoint slot's, and the restarts an hour are those at 1 ms.
Each row is over a region of 16,387 blocks. The owners of the two counts by
keys hold more keys than the plan gives that region: over their own 65,539
blocks their tenures last 361.3 s and 7,096 s, and their shares are a fourth
of the row's.

**What the rule leaves out.**

- The time with no answer is the wait and the read alone. The stages behind
  the read, the process's start, the fence of the coverage and a client's
  way back to a restarted owner stand beside it
  ([How a tenure ends](#how-a-tenure-ends)), and the table holds none of
  the delta blocks' commands.
- The answer time is that of a command with sixteen out. Where the volume's
  bytes a second are the limit, the read takes the slot's bytes over that rate:
  at 125,000,000 bytes a second the session store's owner of 28 reads for 1.43
  s and answers nothing for 0.39 in 100 of the time over its own region, and
  its owner of 44 for 0.67.
- A change takes a block of its own where one client's changes come a round
  trip apart. Changes that share a block lengthen the tenure, and an
  eviction that takes a block of its own shortens it.
- An owner whose objects have a lifetime needs room for the new keys of one
  tenure beside the objects that live at once: 15,363 keys over a delta region
  of 16,387 blocks, 64,515 over 65,539 and 261,123 over 262,147. With less it
  takes an ended object for each new key, and each removal takes a share of a journal
  block. It takes them ahead of the living where its PUTs ask for up to
  five lifetimes: fewer than 20 of 1,000 evicted living objects leave beside an ended
  one at one, two and five lifetimes in the simulated case of
  `host::plan::tests::ended_first`.
- The rule has no row for deletes, for an owner whose record names no
  standby, for the first tenure behind a takeover, for a cold start, or for
  a rate that changes inside a tenure.
- The rule counts no deploy wave. The deploy gate restarts no owner beside a
  roll of its standby's host, nor on a host that stands by for an owner in
  its roll, and where an owner's host and its standby's host stand in their
  rolls together on most ticks no cap gives the wave its admissions
  ([RB-wave](runbooks/failover/RB-wave.md), What the code does, gives the
  rule at the host cap).
- No device ran, and a device's answer times are its own.

## How many hosts a rate of requests takes

The rest of this page sizes by what an owner holds. A service that asks for a
rate of requests can need more hosts than that, and **this page names no rate at
which the 99th percentile of a hit or of an upload stays under a bound, for no
kind of device.** The rate hangs on the sizes of your objects, on how full the
volume is and on the host's network. Read it on one host of the type you mean to
buy, and divide by what you read.

First find what ends the load, since that says what to buy:

| Load | What ends it first | What carries more |
| --- | --- | --- |
| Hits and uploads of up to 4,096 bytes on a local drive | The one thread of the owner | Another drive with its owner, since no shipped program starts a second owner over one drive |
| Large objects on a local drive | The drive | Another drive with its owner |
| Hits of large objects on every drive of a host | The network, where the provider's figure for the type's network is below the sum of its figures for the drives, as on the i9g types | Another host |
| Any load on a network volume | The operations or the bytes that the volume is provisioned for, or the owner's thread on a fast volume | A higher provisioned figure, or another volume with its owner |

The first two rows are what trials on local drives showed, at objects of up to
4,096 bytes and of some hundreds of kilobytes. Between those sizes, find it out.

**Nobody has read what one host holds with several owners while its percentiles
stay under a bound.** Trials with one owner a drive, on up to eight local drives of
a host, read the most bytes that those owners carry, with no network between client
and host, and no percentile. So read your host with as many owners as you mean to
give it, and multiply no single owner's rate by their count.

Then read the rate so that it holds in service:

- **Offer the requests by a clock,** at a fixed rate, and count each answer's
  time from the instant at which its request was due. A caller that sends its next
  request when one returns shows the most that an owner carries. It hides the
  wait of a request that came early, so its percentiles are no user's.
- **Fill the volume first, and go on while it evicts.** In the same trials the 99th
  percentile of a small upload grew from microseconds to milliseconds below the
  rate that such a caller reached, and on a full volume sooner.
- **Hold each rate across several checkpoint passes, in more than one run.** Take
  the highest rate whose 99th percentile stayed under your bound in every run.
- **Put the caller on another host,** behind the network that the service uses.
- **Count the hosts that stay when one is away.**

**A local drive has no standby.** It belongs to one host, so no other host can
serve its shards while that host is away: each of their gets goes to the origin. A
stop at the provider takes the drives themselves, and the host comes back with
others that hold nothing of the cache. Give local drives to objects that the
origin can supply at the shard's whole rate for that time. On a network volume the
standby takes the shard over with what the volume holds. At the values of
[When a host or a volume is lost](#when-a-host-or-a-volume-is-lost) more than ten
minutes stand between the lost host and that takeover. The successor's own start
follows ahead of its first hit, and no document gives its time. The shard is dark
for both.

## A worked example

For 200,000,000 objects of 20,000 bytes: the start of an owner over its mapped
`ebs` volume of 64 GiB with no stated rate rests 1,806,653 of them, so the
workload takes 111 owners. An even share is 1,801,802 objects, so each owner has
room for 4,851 more, under 3 in 1,000 of skew. That is 111 volumes of 64 GiB and
222 processes with a standby for each shard, on 23 hosts or more at a
`host_roles_max` of 10. The starts of 4 owners over volumes of 1 TiB rest
6,091,440 objects, under 4 percent of the workload.

- **Hosts.** 23 hosts leave 8 roles free. A shard's owner and its standby
  stand on hosts of two colors, so where the hosts have two colors each color
  holds one role of every shard and takes 12 hosts for the 111 shards: 24
  hosts in all, or 26 to keep a standby for each shard with one host lost.
  Where they have three colors, 23 hosts and 24 are enough. A host of 10
  roles takes 11 network
  interfaces, 11 CPUs, 10 volume attachments, 34,277,257,030 bytes of memory
  and 210 hugepages of 2 MiB, beside what the native environment takes. Keep
  15 attachments free for it where its shards are handed off without a drain.
  Where the owners' files state 64,000 operations and 4,000,000,000 bytes a
  second, the 10 roles take about 44,887 MB of memory and 690 hugepages,
  and each owner a CPU more for the thread that checks its bodies
  ([The delta region of a volume](#the-delta-region-of-a-volume)). The start of
  such an owner over its mapped volume rests 1,798,135 objects over its 262,147
  delta blocks, so the workload takes 112 of them. The
  coverage of 10 owners adds at most 7,633,631,200 bytes where each shard's
  pages stand at the create's ceiling.
- **Volumes.** An `io2` volume is created with a provisioned IOPS count
  from 100 to 256,000 and at most 1,000 for each GiB
  (`crates/kestrike-aws/src/ec2/actions.rs`), so at most 64,000 on 64 GiB.
  An object of 20,000 bytes is one command, so an owner asks its volume its hits
  a second, at most twice its changes and a pass's commands
  ([What each owner and each standby takes](#what-each-owner-and-each-standby-takes)),
  and the host's instance passes the sum over its owners.
- **Clients.** At most 444 client processes read the zone, 4 for each
  owner. A host that reads every owner runs 111 client processes, with 111
  network interfaces and 111 polling CPUs, and no more than 4 hosts do. A
  service of more hosts routes each key to a process of its owner.
- **First protection.** The loop admits 16 new attach starts in 600 s, so
  the first standbys of 111 shards take at least 7 such windows.
- **Filling.** A tenure takes its delta blocks again, so an owner fills in
  one tenure. Where each tenure takes each block once, as behind a write of
  its metadata area that ended without a success the device posted, and one
  client fills it behind the log's opening, an owner of
  1,806,653 objects takes at least 28 tenures over its 65,539 delta blocks,
  and 29 where each rolls 1,024 blocks ahead of the last. On a full owner each PUT also brings an
  eviction. In simulation the two records shared a block
  where no read fell between the PUTs, so a tenure took one PUT for each
  block it wrote. Where reads fell between PUTs sent as fast as the owner
  took them, evictions took blocks of their own, and a tenure took fewer PUTs than
  its blocks.
- **The store table.** [Store reads](agents/reconciler.md#store-reads)
  gives the reads that each shard adds to a tick of the reconciler, what
  the owners ask of the table while objects change, and the capacity of one
  start. An owner whose tenure takes its blocks again starts at no pace of
  its changes. The count here is of owners whose every tenure meets a failed
  write of its metadata area and so takes each block once. Each
  start writes every page of its shard
  ([Invalidated keys](#invalidated-keys)), so `N` owners whose tenures
  last `T` seconds ask the table `N x U / T` write units a second for
  their starts, where `U` is the write units of one start: 172,000 on 430
  full pages and 129,430 at three quarters. For the 111 owners at 6 blocks a
  second over their 65,539 delta blocks, tenures of 10,752.5 s, that is 1,776 write
  units a second on full
  pages and 1,336 at three quarters, beside the writes of their changes. The
  provider's default quota for one table is 40,000 write units a second,
  by its quotas page of 28 December 2026, and it is adjustable: it
  carries the starts of 2,500 such owners on full pages and of 3,323 at three
  quarters. Their starts follow the
  blocks, and at 54 blocks a second they ask
  nine times as much, 15,980 write units a second on full pages
  ([Invalidated keys](#invalidated-keys)).
  No store of a provider was called for these figures.
