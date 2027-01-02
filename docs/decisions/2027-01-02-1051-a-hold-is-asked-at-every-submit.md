# 2027-01-02. The replay of the writes record asks a hold at every submit stated ahead of it

The replay of `cell-writes` holds a record whose last line states a hold to
five points, of which the first four refuse a record that replayed before.
`replay_within` of
`crates/kestrike/src/storage/device/spdk/hardware_tests/gated/reading.rs`
holds them, with `refuted` and `publications` of `gated/hold.rs`.

1. The hold is asked at every write stated ahead of its own, a write with a
   `refused` line and one with no terminal included, and the record does not
   replay where an earlier write is the one that the hold's state names, or
   where the held write is none that the state names behind the writes ahead
   that have no `refused` line.
2. A `held` line states the header's instant and the `kept` of that instant,
   and a line that states another refuses the record.
3. A write stated ahead of a landed hold's write that shares a byte with the
   held range, and whose `completed` line stands behind the held write's
   line, refuses the record, whatever the count of attaches.
4. A write with no terminal that shares a byte with the held range and names
   the attach of the hold refuses the record: that attach is the held
   write's for a landed hold, and the one attach of a record of one attach
   for a kept hold.
5. The record of a driver that stopped with a write over the held range, and
   of a hold by the driver of the next attach, replays as it did: it states
   no write of the fourth point.

The points add refusals alone. A record that did not replay before does not
replay now, and a record that replays now replayed before.

Two writes over the held range still replay, as they did. Each is given
with one record that states it, under regions whose payload begins at unit
32:

- a write with no terminal under another attach than the held write's.
  Under `header-landed`, attach 0 passes on a write at unit 36, which gets
  no terminal, and a write at unit 40; attach 1 passes on the held write at
  unit 36; and attach 0's completion of the write at unit 40 stands behind
  the held write's line, which shows that the driver of attach 0 had not
  stopped at the hold;
- a write with no terminal ahead of a kept hold in a record of more than
  one attach. Under `activation-write`, each of two attaches passes on a
  write of the units 7 and 8, neither write gets a terminal, and the last
  line keeps unit 8, so a write over the range is in flight on every
  attach.

Under an invalidation's point a refused write of the held block replays as
well, as it did: `publications` refuses an invalidation's hold behind no
write ahead. Behind a publication, a write of one unit at unit 24 that the
driver refused and the landed write of the same bytes at unit 24 state it.

Reason: the wrapper asks its hold at each write's submit, ahead of the
write's line and of the driver (`HoldAt::submit_write` calls `held` ahead
of the line), and counts a write once its driver took the submit
(`HoldAt::passed_on`). It states the header's instant and that instant's
`kept` in each hold's line. It ends its arming behind an `unheld` line
where an earlier write over the range of the write its hold takes is still
with a driver, and a driver lets go of a write by its refusal, by its
completion, whose line the wrapper states ahead of handing it on, or by its
proven stop. The replay asked a hold of the writes with a `completed` line
alone and asked nothing of a write over the held range, so it took records
that the wrapper does not write.

What a reader sees: a record that one of the first four points refuses
does not replay. The second start's reading states no record and no unit,
and the gated `check` reads `check:reading` where the cell's own check
passed. The refusal names its point.

This replaces no decision. It replaces the rule of the gated guide that
only a write with a `completed` line refuses a hold, and the guide's rule
for `root-slot-landed` over the completed writes of the held write's width,
which the first point holds in the one loop of `refuted`.
