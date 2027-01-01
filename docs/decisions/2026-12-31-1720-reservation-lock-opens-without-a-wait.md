# 2026-12-31. The host reservation opens its lock file with no wait and takes a regular file alone

`reserve_host` of
`crates/kestrike-tools/src/hardware_host/reservation.rs` opens
`<custody>/fis.lock` through `lock_file` of that file, which holds the
rule of the crate's opener for an open that writes: `O_NONBLOCK`,
`O_NOCTTY`, the `O_NOFOLLOW` it had, and a look at the opened
descriptor, as `output` of
`crates/kestrike-tools/src/test_run/supervise.rs` and the fault
controller's open of its case log hold it. The open is the sixth of the
six that keep flags and a look of their own in the opener's row of
[Rules held twice](../agents/tools.md#rules-held-twice), which
[the decision on the lane's one opener](2026-12-31-0652-lane-one-opener.md)
lists, and a case holds it to the row's helper.

Reason: the open carried `O_NOFOLLOW` alone. Where another process held
a lease on the lock file, a read lease or a write lease, the open
waited for the lease's end ahead of the lock attempt, which itself
never waits: a sweep and the fault controller take the reservation once
they have made, listed and checked the custody directory, ahead of
their read of the markers there, and say at once that another holder
has it. And an open for reading and writing takes a FIFO with no other
end, so a FIFO at the lock's name, in a directory that a case which
runs as the lane's user can write, was opened and locked as the lock
file.

What a user of the lane reads differently:

- A lease that another process holds on `fis.lock` fails the
  reservation at once with the open's error, `EWOULDBLOCK`, which a
  sweep and the fault controller report as the system error that names
  the lock file. The open waited for the lease's holder there, and then
  took the lock or found it held. The open reads and writes, so a read
  lease refuses it as a write lease does.
- A FIFO at the lock's name fails the reservation, `the entry is no
  regular file`, where the lock was taken on it. A device there that
  opens fails the reservation with the same sentence, where the lock
  could be taken on it; a device whose open fails gives the open's own
  error, as it did.
- A terminal at the lock's name does not become the controlling
  terminal of a sweep or a fault controller that leads a session and
  has none: the open carries `O_NOCTTY`. The terminal is refused as no
  regular file, as every device that opens is.
- The open asks the status of the descriptor it opened. An error of
  that call fails the reservation and is handed on as the open's error
  is, reported as the system error that names the lock file; the open
  made no such call before.
- `O_NONBLOCK` stays set on the open file description that a child
  started with the reservation inherits. The descriptor names a regular
  file, which locks, reads and writes the same with the flag.

A link at the lock's name, an absent directory and a lock that another
holder has are answered as before.
