# 2026-12-31. The batch measure's hits can read each filled key once

`KESTRIKE_CELL_HITS` of the batch measure
(`crates/kestrike/src/storage/device/spdk/hardware_tests/batch/`) takes
the word `each` beside a count. With the word, a run of row `hit` sends
one get of each filled key, in key order from 0 up, in place of the
seed's draws. Its count of hits is then its count of fills: the `BATCH`
line, the digest of the `WORK` line and the record state that count,
the record names the word in its member `hit_keys`, and the checker's
`RESULT` line states that member. A run with a count keeps its draws,
its two lines and its record.

Reason: a caller that has to show that every filled key is served needs
one get of each key. The seed's draws repeat keys. As many draws as
there are filled keys leave about 37 in 100 of them read by none, and
for 45,000 keys the draws name every key only after about eleven gets a
key in the mean. With the word the same proof takes one get a key, and
a filled key that is not served cuts the run by its name.

The checker holds the record's mode and its counts, and does not hold
which keys the run read; the cases of the run hold that.

This replaces no decision. The entry of 2026-12-15 in
[Decisions](../DECISIONS.md) that commits the measure stands as
written: no figure of a run is a target, a baseline or a limit.
