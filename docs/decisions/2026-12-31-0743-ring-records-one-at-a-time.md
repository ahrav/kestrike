# 2026-12-31. The readers of a ring round read the records of rings one at a time

`Host::rings_of` of `crates/kestrike/src/bind/rings.rs` makes one lock
for each of its calls. Each reader of the call holds it across each read
of a ring's `fdinfo` record, from the record's open to its end, a first
read and a read made again alike (`Reader::ring_names`), and lets it go
between two reads.

Reason: the kernel lists a ring's table of registered files only where
it takes the ring's lock without waiting, and it holds that lock while
it prints the record. Two processes can hold one ring, as a parent and
the child it forked do, and a round reads on several threads, each of
which takes the next listed process. A reader that read the ring through
one process while the kernel printed it for another reader was shown no
table. Its eight reads, with a yield between two, could all fall inside
that one print, whose length grows with the table, and the bind ended on
`unverifiable what=rings-reads` for a state the binder's own readers
made. Nothing asks that answer again, and a second run met the same
readers.

What it replaces: readers that shared no lock. The count of reads
`READS` and the answer `Unanswered::Reads` stay as they are.

What the lock does not hold: a reader outside the call. Another process
that reads a ring's record still shows a reader of the round no table
while the kernel prints for it, and so does a submission. A second bind
on the host is such a process: a bind holds the owner lock of its own
state directory and the locks of its own devices, and neither keeps a
bind of another state directory and other devices out of its in-use
check. `READS` bounds the reads made again for such a holder, and a
reading that meets one at each of them ends on
`unverifiable what=rings-reads`, as before. RB-bind-volume gives the act
for that line.

What it costs: a round reads the records of its rings one at a time, so
its time over them is the sum of its reads, where it was the largest
reader's share. The listing of tables, the reads of links and the
listing of threads stay on every reader, and a host with no ring pays
nothing. A closing pass has one reader and takes the lock uncontended.
The caller's `matches` runs under the lock: while it runs, no other
reader of the call reads a record, so `matches` must not wait for
another reader of the call to read one, since that reader waits on the
lock. The time it takes is part of the serial reads of the records,
which are the cost.

Forms not taken. A lock for each reader, a lock around the reads made
again alone, and a pause between two reads each leave a reader's first
read open to another reader's print. A second reading by one thread,
behind a round that ended on its reads, leaves the collision in place
and adds a second path for one read. A lock for each ring would keep the
records of different rings on several readers, and the reading has no
name for a ring to key it by: a ring's link names no file, and the inode
a number shows is one for every ring on a kernel that gives a ring no
inode of its own. It is the form to take where the serial read of the
records is measured as the bound of a bind's check.

The case `two_readers_of_a_round_read_one_ring_s_record_one_at_a_time`
of `crates/kestrike/src/bind/rings_record_tests.rs` holds the rule.

This replaces no decision.
