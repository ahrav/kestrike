A bind writes `unbind` for a volume's controller only behind a claim of
the namespace that read the size a first open sets: but for an open
afresh between the binder's two claims, or a set of that size by another
process there, that claim's open found no open file of its block device,
nor of a partition, outside the binder, and the kernel judges that at
the open.
The kernel counts those open files on the device and sets the device's
soft block size at an open that finds the count at 0, and at no other
open. So `recount` of `crates/kestrike/src/bind/count.rs`, which
`Binder::move_recorded` calls behind the second check and ahead of the
first driver write, sets another size through the check's exclusive
claim (the logical block size where a first open sets a larger one,
twice it otherwise), reads it back through a control open, closes both,
takes the claim again and reads the size. The first open's size means
that no open file stood at that open, unless a file was opened afresh
or another process set that size between the two claims, and the bind
syncs the device and
moves. The size it had set means that one did: the bind sets the size it
found again, refuses with `Identity(OpenFile)` before any driver write
and prints that the kernel counts an open file the check's readings did
not show.
The walk and its readings stay as they are, ahead of the count: they
refuse early, name the device a holder uses, and are the only guard of
the namespace's two character devices. The calls go through five
methods added to the `Kernel` trait, and the fixture's kernel sets the
size from a count of open files, so a case stands an open file that no
table shows and reads the refusal, fails each call, and kills the binder
at each. This is the count alone, the first of three steps. It leaves
open, each for a change of its own: a process that opens the namespace
afresh between the binder's close of its first claim and the kernel's
removal of the disk, which a gate on new opens of the device number
closes; an open file beside which another process sets the device's
size between the binder's two claims, which the count reads as none;
the walk's closing passes and their waits, which the count makes
unneeded for the block device and which stay until that gate stands; a
program that holds the device open for the instant of the second claim,
as a probe does, which refuses the bind where the walk saw it only when
a read met it; a namespace of 4,096-byte logical blocks and a multipath
head, which no run has covered; and the loss itself on an NVMe
controller, which is still a reading of the kernel's source. Two things
the count does to a holder it finds stay as the design states them: the
set of the size and the set of the size as found each make the kernel
write the device's dirty pages back and then drop its page cache, so a
store that holder makes through a shared mapping behind the write-back
of its page and ahead of that page's drop is lost with no error, as is
a buffered write in that span on a kernel before v6.15, which takes no
lock around the write and the set (a reading of the kernel's source at
v6.18, v6.14 and v6.12, which no run has shown); and a binder that dies
behind its set leaves the size it set on the device until an open finds
no open file. Reason: a walk of process tables reads
each table at one moment, so a table the kernel copied for a task the
host has yet to enter, a copy an `unshare` has yet to install, a ring's
registered file, a descriptor in a socket's queue and a mapping can each
hold the namespace behind every reading, and the controller's removal
then drops that holder's accepted, unwritten writes with no error. The
kernel's count moves only at an open and at an open file's release, so
none of those hand-offs hides a holder from it, and the kernel acts on
the count under the lock every open and release takes. The count needs
`CAP_SYS_ADMIN` and three block device requests and no new dependency,
where a count read through a tracing program needs a loader, and a
freeze of every other task stops a host whose work is to serve. The
count goes first and alone because it removes every miss of a holder of
the block device whose open file stands from the canary's set to the
second claim's open, but for the set of the size it leaves open, with
tests on the fixture and a run on a loop
device behind it, while the gate brings a device program on the root
control group into the tool and waits on runs that are not yet made.
