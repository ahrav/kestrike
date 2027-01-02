# 2027-01-02. A fence premise writer tries a refused submit again eight times on end, each a turn later

The writer of the fence premise's rig keeps stamped writes in flight
over a trial's region. Where the table refuses a submit and the writer
holds no write in flight, the writer sets the unit up again in its next
round, which its loop runs one turn later. It does so at most eight
times on end, `RETRIES` of
`crates/kestrike/src/storage/device/spdk/hardware_tests/fence_premise/writer.rs`.
Behind the eighth retry that the table refuses as well, the ninth
refusal on end, the trial ends as a failure that names that refusal as
its newest write.

The count holds refusals on end alone. A round that leaves a write in
flight, or whose newest write the table took, sets it back to zero, so
a retry that is taken starts the count anew, and a trial can hold more
than eight refused writes.

The bound decides which trials count. A trial whose table refused nine
submits on end with no write in flight reads `failure` and is not
counted. A trial that was refused fewer times goes on to its fence and
reads by its meeting. Eight is a working value. No measurement chose
it, and no run holds a device's queue to a time within which it takes a
write again.

A side on hardware asks ten microseconds of sleep for a turn, so the
eight retries ask eighty microseconds of sleep in all. Those eighty
microseconds are the sleep the writer asks the host for. They are no
measured bound: the time a turn takes is the host's scheduler's, at
least the sleep that was asked and as much longer as the host makes
it, and no case and no run measures it. The cases without hardware
hold the count and the order alone, on a stepped clock: that each retry
stands one turn behind the refusal before it, and that a taken write
starts the count anew.

Reason: a writer with no write in flight whose submit the table
refused failed its trial in that round, also where the round behind it
would have set the unit up. A writer that tried again without a bound
would hold a trial that can take no write until its deadline. The
bound is written down here because it changes which trials a run
counts, and because the comment beside the constant is the one other
place that states it.
