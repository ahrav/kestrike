# 2027-01-02. The batch measure can read back what its timed fills stored

With `KESTRIKE_CELL_HITS=each`, a run of row `fill` of the batch measure
(`crates/kestrike/src/storage/device/spdk/hardware_tests/batch/`) reads
its own fills back. It prints two lines beside `BATCH` and `WORK`.
`BLANK` stands ahead of them. `READ` stands behind them, with the digest
of one get of each filled key and three numbers of what the fills sent
the device between `BATCH` and `WORK`: the bytes written into the
payload, the bytes written below it, and the reads. Such a run is cut,
with no `READ` and no record, unless each of these holds:

- Ahead of its cold open, the run writes zeroes over the places that its
  keys' records take, by the units of the record format, and each byte
  there reads back zero.
- Its fills wrote as many bytes into the payload as those records take,
  none below it, and read nothing.
- Directly behind `WORK`, ahead of any turn of the owner's volume, the
  run reads the blanked places once through the fills' own driver. Each
  record of its keys stands there whole: a header that verifies for the
  key, the key's bytes, and checksums in the header that are those
  bytes' own. No two places show one record.
- Behind a clean stop and a warm open, each key's get is a hit
  with that key's bytes, and no read ends behind the places that were
  blanked.

A `WORK` with no `READ` is no result of such a run. The record names the
word, both opens and the two further lines. The checker holds the warm
open, a depth above zero in the `BLANK` line, and in the `READ` line a
count of bytes that is whole units, one or more for each fill. It cannot
sum the units that the keys take, as the run does: the record holds the
digest of the workload file and none of its classes. A run of row `fill`
with a count, and every run of row `hit`, prints and records what it did.

Reason: a fill that leaves a device command out is faster, and the timed
run alone did not show it. A volume that earlier runs of one seed filled
holds the same bytes in the same places, so a read behind such a fill
finds them right. The zeroes take those bytes away, and the count
refuses what no read can show: a byte that was sent twice, whose second
write may be left out.

The count and the gets alone pass a timed part that was no fill: one that
writes as many zeroes over the places, and whose records reach the device
in the clean stop or in the warm open, at their places or below the
payload. The reading behind `WORK` ends such a run. It takes the place of
a second count of the payload's bytes at the gets: that count sees no
record that lies below the payload, and it adds nothing where the volume
gets no turn between `WORK` and the last byte of the reading.
`READ` is withheld at its own place and not at the reading, so a get that
misses a record still names its key.

The blanking goes through the zeroing's driver, which such a run alone
asks for a longer queue: 24 commands, or what the run's shape asks where
that is more. It runs at the fewer of the commands that this driver
grants, less the slots that its reservation limits keep, and the receive
buffers that the arena has free, and `BLANK` states that depth. Between
its last command and the first timed fill stand the stop of that driver,
the removal of the soak store, the draw of the sessions, the start of the
next driver and the cold open. No command of the blanking is open then,
and the run takes no rest there: a volume that grants a short burst can
have spent it on the blanking. The reading behind `WORK` goes through the
fills' own command table, whose depth the run leaves as it is. So such a
run reads its blanked bytes once more, outside the timed part, and that
reading counts against the run's limit as the blanking does.

A write whose every byte is zero could be left out unseen, since the
blanked place reads right then. Ahead of any act, such a run therefore
refuses a class whose record's last unit holds fewer than 23 bytes of the
body. A record's bytes are words of 8 bytes that the seed draws, no two
of them equal, so at most one is zero, and any 23 bytes in a row hold two
whole words.

What a run shows, it shows for its own tree and its own seed. These
limits stand:

- A tree whose fills send a byte twice, a read, or a write below the
  payload gets no verdict here.
- The count takes the commands of the run's own thread through the
  harness's capped drivers, and no reservation command. A command that
  another thread or another driver sends among the fills is not counted.
  Where it leaves wrong bytes at the places, the reading ends the run.
- The session and the allocation that a record's header names, and the
  rest of a record's last unit, are not held.
- The zeroing and the two opens each have a driver of their own. A tree
  that places one block differently from open to open, and that leaves a
  write out besides, is two faults and is not shown.

This changes [the decision on the word](2026-12-31-1120-batch-hits-read-each-key-once.md)
in one point: the word has a meaning for row `fill` too. The entry of
2026-12-15 in [Decisions](../DECISIONS.md) that commits the measure
stands as written: no figure of a run is a target, a baseline or a limit.
