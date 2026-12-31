# 2026-12-31. The quarantine lane reads an artifact record with no wait for a writer and within a bound

`executable` of `crates/kestrike-tools/src/tools/lane_quarantine/lane.rs`
reads the artifact record that a quarantine row's run names through
`record` of `crates/kestrike-tools/src/red_green/evidence.rs`, the read
that `red-green` makes of the same record: it opens by the crate's
opener, `open_regular` of `crates/kestrike-tools/src/ownership.rs`, and
reads one byte past its bound, 16 MiB (`ARTIFACT_BYTES` of
`crates/kestrike-tools/src/red_green/runner.rs`), the number the plant
runner holds for the same record. The lane builds on every system, so
it reads through no module that builds on Linux alone.

Reason: the record was read by a plain read. A read that fails gives no
line of the summary, so the lane needs no error of the open; but a FIFO
at the record's name, which the row's run or the test it ran can leave
in the evidence directory, held the lane and its summary until a writer
came, under no deadline of the tool, and a record of any length was
read whole. The runner's record of one attempt holds under 64 KiB.

What a user of the lane reads differently:

- A record that is a FIFO gives no line of the executable, at once,
  where the lane waited for a writer and read what it wrote.
- A device at the record's name gives no line, where it was read.
- A record longer than 16 MiB gives no line, where it was read whole
  and judged. A record of exactly the bound reads as before.
- A directory, a socket and an absent file at the record's name give no
  line, as they did.

The lane's ending does not change with any of these: a record that
cannot be read is no refusal and makes no row red.
