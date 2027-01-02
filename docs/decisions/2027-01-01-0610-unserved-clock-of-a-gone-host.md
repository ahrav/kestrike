# 2027-01-01. A last report that the loop refused does not stop the unserved clock of a shard whose owner's host is gone

`Clocks::survey` in `crates/kestrike/src/failover/zone_loop/unserved.rs`
takes the case of a gone host first, where the survey's read of the owner's
report got an answer: a report, the answer that none stands, or bytes that
the loop refused on that survey. A host is gone by the entry of 2026-12-29
on that clock: its verdict reads lost, no fresh report of it stands, and
either its instance reads down, or, at a loop time at which a read of its
report was answered and not refused, its status checks have read impaired
for at least `impaired_dwell_us` while both the report's silence and the
loop's answered time exceed the silent window. On each such survey behind
the warm-up that reads the directory, the census and the shard's own record,
the clock of such a host's shard runs, whatever the host's last report says,
while the last survey that could tell read the store table as this zone's.
Where the read of the owner's report got no answer, the clock stands still,
also where the host is retired and its instance is down. A repeated report
that the loop refuses, with no tag or with another tag than the refusal
before it, counts as such a read. The warm-up here is the plan's hold,
`holds.warm_up` of `status.json`. One of its causes is a store table that
every answered survey so far has read as another fleet's: the table can then
be one, and the host listed under the owner's number another host than the
owner. Where that cause alone holds the warm-up, and behind the warm-up
where no survey of the run could tell yet or the last that could read the
table as another fleet's, a survey still counts for the shard at a loop time
at which a read of the owner's report was answered and not refused, and at
any other it counts nothing. An answer that no report stands is such an
answer: the clock then counts for an owner of whom no report was ever seen.
A survey can tell where `Observation::answered` is set on it, that is where
it reads the census and the store answers each of its reads for a listed
shard, for the volumes of the listed shards and for its judgment of their
volumes, the lookup of a receipt whose shard has left the directory and of a
volume that no listed shard names among them, and where, of the listed
shards whose records it read whole, a live attach entry of an active
volume's record binds an instance. The reads of its separate count of
unnamed volumes, of its pass over the directory's disks and of its restart
read stand outside that value. Where such an entry binds one, the table is
this zone's where the directory lists one of those instances in the zone,
and another fleet's where it lists none. On every other survey the last such
reading stands, and a run starts with none. That is a survey none of whose
active volumes' records decodes, one whose shards have no record, one whose
live attach entries bind no instance, and one with a read that
`Observation::answered` holds left unanswered. Two limits follow. On the
zone's own table too, a survey that refused the owner's report leaves the
clock of a gone host's shard as it stands until one survey of the run has
read the table as this zone's. And where the table is another fleet's and
the last such reading ahead of a shard's listing was as this zone's, that
shard counts and can page as this zone's would, where every survey from the
listing on keeps it listed, reads the census and the shard's own record,
refuses the report of the host listed under its owner's number, finds that
host gone and gets no answer for its active volume. A failed read of the
census names no owner at all, and a failed read of a shard's own record
names none for that shard, so no clock of the kind runs on it.

Before this, a last report that the loop refused stopped the clock for as
long as nobody replaced it. A host whose instance has ended writes no later
report, so the page `shard-unserved` never fired for its shards.

**Why a refused report and a read with no answer part ways.** A refused
report shows that the source answered, and behind the end of its host it
stays the last one. It says no more and no less of the service now than an
accepted report that has grown old, behind which this clock already runs. A
read with no answer shows nothing. An active host cannot read lost through
such reads, so a retired one alone would count, on the directory and the
instance listing with no word of the report source.

A host that still runs, with its status checks impaired past the dwell, is
not gone on a survey that refused its report, active or retired. Its owner
can still serve. A refusal for the tag or the schema has a row of its own,
`report-forged` or `report-schema`. What a survey counts beside such a host
where it read the report is unchanged.

**What is given up.** Behind a refused report the page rests on the instance
listing. Where that shows an instance down whose owner serves on, or where
the second limit above holds, the page can come for a shard that is served.
And while the reads of an owner's report get no answer, a retired owner
whose instance is down can leave its shard with no server, and this page
wakes nobody. The reconciler service of this tree installs no source of host
reports, so there no clock runs at all, as before.

A failed read of an active host's report keeps its verdict short of lost for
one silent window, so through such reads the clock stands still as before.
Beside a host that is not gone, a refused report and a failed read of a
report stop the clock as before.

This narrows point (1) of the entry of 2026-12-26 that opens "The clock of a
shard that nobody serves runs only on a survey that read every record it asks
for the shard", under which a survey that did not read the owner's report
stopped the clock of every shard of that owner.
