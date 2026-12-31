# 2026-12-31. The host reservation opens its lock file with no wait and takes a regular file alone

`reserve_host` of
`crates/kestrike-tools/src/hardware_host/reservation.rs` opens
`<custody>/fis.lock` through `lock_file` of that file, which holds the
rule of the crate's opener for an open that writes: `O_NONBLOCK`,
`O_NOCTTY`, the `O_NOFOLLOW` it had, and a look at the opened
descriptor, as `output` of
`crates/kestrike-tools/src/test_run/supervise.rs` and the fault
controller's open of its case log hold it. The open is the sixth that
keeps flags and a look of its own in the opener's row of
[Rules held twice](../agents/tools.md#rules-held-twice), beside the
five of [the decision on the lane's one opener](2026-12-31-0652-lane-one-opener.md),
and a case holds it to the row's helper.

Reason: the open carried `O_NOFOLLOW` alone. Where another process held
a lease on the lock file, the open waited for the lease's end ahead of
the lock attempt, which itself never waits: a sweep and the fault
controller take the reservation as their first act on a host and say at
once that another holder has it. And an open for reading and writing
takes a FIFO with no other end, so a FIFO at the lock's name, in a
directory that a case which runs as the lane's user can write, was
opened and locked as the lock file.

What a user of the lane reads differently:

- A lease that another process holds on `fis.lock` fails the
  reservation at once with the open's error, `EWOULDBLOCK`, which a
  sweep and the fault controller report as the system error that names
  the lock file. The open waited for the lease's holder there, and then
  took the lock or found it held.
- A FIFO and a device at the lock's name fail the reservation, `the
  entry is no regular file`, where the lock was taken on them.
- `O_NONBLOCK` stays set on the open file description that a child
  started with the reservation inherits. The descriptor names a regular
  file, which locks, reads and writes the same with the flag.

A link at the lock's name, an absent directory and a lock that another
holder has are answered as before.
