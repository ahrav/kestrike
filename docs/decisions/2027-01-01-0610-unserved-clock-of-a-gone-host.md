# 2027-01-01. A last report that the loop refused or could not read does not stop the unserved clock of a shard whose owner's host is gone

`Clocks::survey` in `crates/kestrike/src/failover/zone_loop/unserved.rs`
takes the case of a gone host first, whether or not the survey read the
owner's report. A host is gone by the entry of 2026-12-29 on that clock: its
verdict reads lost, no fresh report of it stands, and either its instance
reads down, or its status checks have read impaired for at least
`impaired_dwell_us` while both the report's silence and the loop's answered
time exceed the silent window. On each survey behind the
warm-up that reads the directory, the census and the shard's own record, the
clock of such a host's shard runs, whatever the host's last report says,
while the last survey that could tell read the store table as this zone's.
The warm-up here is the plan's hold, `holds.warm_up` of `status.json`. One
of its causes is a store table that no survey has tied to the zone's
directory: the table can be another fleet's, and the host listed under the
owner's number another host than the owner. Where that cause alone holds the
warm-up, and behind the warm-up where the last survey that could tell read
the table as another fleet's, a survey whose read of the owner's report was
answered still counts for the shard, and one whose read failed or was
refused counts nothing. An answer that no report stands is an answer: the
clock then counts for an owner of whom no report was ever seen. A survey on
which the census, or a record that it asks for a shard, stays unanswered
cannot tell, and the reading ahead of it stands. Where that was this zone's,
the clock of another fleet's shard runs until a survey can tell. A survey
that can tell can also be wrong: where no active volume's record that it
reads holds a live attach entry that binds an instance, it reads the table
as this zone's. Where this build decodes none of another fleet's volume
records, that fleet's shard pages as this zone's would.

Before this, a last report that the loop refused stopped the clock for as
long as nobody replaced it. A host whose instance has ended writes no later
report, so the page `shard-unserved` never fired for its shards.

Two cases more come with it:

- That of a shard whose owner's host is retired and has ended, and whose
  report fails to read. A retired host reads lost whatever its reads say.
- That of a shard whose owner's host is active and still runs, with its
  status checks impaired past the dwell, while the loop refuses its reports
  for their tag or their schema. Its owner can still serve. The loop's own
  verdict on that host is lost, and the clock follows that verdict.

A failed read of an active host's report keeps its verdict short of lost for
one silent window, so through such reads the clock stands still as before.
Beside a host that is not gone, a refused report and a failed read of a
report stop the clock as before.

This narrows point (1) of the entry of 2026-12-26 that opens "The clock of a
shard that nobody serves runs only on a survey that read every record it asks
for the shard", under which a survey that did not read the owner's report
stopped the clock of every shard of that owner.
