# 2027-01-01. A last report that the loop refused or could not read does not stop the unserved clock of a shard whose owner's host is gone

`Clocks::survey` in `crates/kestrike/src/failover/zone_loop/unserved.rs`
takes the case of a gone host first, whether or not the survey read the
owner's report. A host is gone by the entry of 2026-12-29 on that clock: its
verdict reads lost, no fresh report of it stands, and its instance reads down
or its status checks impaired past the dwell. On each survey behind the
warm-up that reads the directory, the census and the shard's own record, the
clock of such a host's shard runs, whatever the host's last report says.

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
