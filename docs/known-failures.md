# What is known to fail today

Read this page before you start a program of this repository on a host,
a network card or a volume that matters to you. It lists the faults that are
known on `main` today: what you meet, who must not run it, what to do, and how
the fault is known. Each fault but the last one has an open issue in the tracker
under a title close to its heading here. A fault leaves this page when its cure
is on `main`. [SECURITY.md](../SECURITY.md) says how to report a new one.

Kestrike has no release. A default build of `kestrike-owner` refuses to serve,
as [README.md](../README.md#build) states, so the faults of an owner below
reach a lab build of it alone. The hosted client serves in a default build:
`kestrike-client`, and each service that links the client.

| Fault | Who must not run it | How it is known |
| --- | --- | --- |
| [An owner's network card does not stop, and the host gives no memory](#an-owners-network-card-does-not-stop-and-the-host-gives-no-memory) | Anyone who serves over a network card on a host whose IOMMU is not shown to hold the card to the owner's memory | By reading. No run shows it. |
| [An owner that left a device can end with status 0](#an-owner-that-left-a-device-can-end-with-status-0) | Anyone who reads status 0, or the label `stopped`, as proof that an owner's devices stopped, on a host without an IOMMU | By reading. No run shows it. |
| [A start is turned away, and the reset of its card fails](#a-start-is-turned-away-and-the-reset-of-its-card-fails) | Anyone who runs the hosted client on a host without an IOMMU and would go on using that host after a failed start | By reading, by two people. No run shows it. |
| [A start's timers or core fail, and its card stays switched on](#a-starts-timers-or-core-fail-and-its-card-stays-switched-on) | Anyone who runs an owner or the hosted client on a host without an IOMMU and would go on using that host after a failed start | By reading. What the native library then does with the memory is not settled on `main`. |
| [Nothing shows which file holds the native library's memory](#nothing-shows-which-file-holds-the-native-librarys-memory) | Anyone who serves over a network card on a host without an IOMMU and would use that host again after an owner that ended without a proven stop | By reading. No run shows it. |
| [An owner's start waits for good](#an-owners-start-waits-for-good) | Anyone who counts on a service manager or an alarm to notice an owner that never serves | By reading, and on a simulated device |
| [A takeover behind a stopped owner waits twice](#a-takeover-behind-a-stopped-owner-waits-twice) | Anyone whose origin cannot carry a shard's reads through both waits | By reading the two rules. No run is cited. |
| [An object outlives its lifetime after the host's clock was moved](#an-object-outlives-its-lifetime-after-the-hosts-clock-was-moved) | Anyone who sets the clock of an owner's host by hand, or runs a second time program on it | By reading. No run is cited. |
| [A host's records do not survive a file system that shut itself down](#a-hosts-records-do-not-survive-a-file-system-that-shut-itself-down) | Anyone who would start a program again on a host whose file system shut itself down | By reading, and by small runs of another program on XFS and on ext4. No run of Kestrike shows it. |
| [A service that is handed back opens another volume](#a-service-that-is-handed-back-opens-another-volume) | Anyone who stops a service for a bind, hands it back by step 1 of RB-bind-volume, and has the service name its volume by a kernel device | By reading. It has not occurred. |
| [One reader reports a further fault in two files](#one-reader-reports-a-further-fault-in-two-files) | Not known | One reader wrote it. Nobody has checked it. |

## An owner's network card does not stop, and the host gives no memory

**What you meet.** An owner stops its network card before it ends. Where it
cannot show that the card stopped, it asks for its host to be contained, so
that nobody else uses memory that the card may still write. If the host also
refuses the process memory at that moment, the process ends at once, and the
request may never go out. A packet that arrives later can then be written into
memory that another process of the host now uses. That process can read wrong
data or crash. Nothing on the host names the cause.

No object is lost on another host. No version has a cure today. One was written,
and it is not taken in, because its review did not come to an end.

**What to do.** Leave `no_iommu=0` in the owner's configuration, and the hosted
client at `--no-iommu refused`, which is `KESTRIKE_NO_IOMMU_REFUSED` in C
([client-host.md](client-host.md)). The process then does not start on a host
where no IOMMU holds the card. `no_iommu=1`, or `allowed`, is your own approval
for that host. With it, a card whose stop failed can go on writing into memory
that is no longer its own. A host that shows no guest IOMMU serves over no
network card under these settings.

Run no owner over a network card on a host whose IOMMU does not hold the card.
Where an owner's process ended and its log shows neither a clean end, as below,
nor a line on the card's stop, contain the host and start nothing on it.

To see which end you have, read the owner's log and the last `end` line that
`kestrike-owner status` prints for it. An owner of one volume that stopped as it
should has a last line that opens `kestrike-owner: run: ended`, with neither
`its release is held` nor `a device is left` in it. This page describes no clean
end for several owners on one drive. An owner that cannot show that its card
stopped writes a line that opens `no stop is shown of the function at`. Take
that line as
[RB-hold-device](runbooks/failover/RB-hold-device.md#an-owner-that-prints-no-stop-is-shown-of)
states. This fault can end the process before it writes any of these. Then the
`end` line holds `signal=`, and the host has to be contained.

## An owner that left a device can end with status 0

**What you meet.** You ask an owner of one volume to stop, on a host without an
IOMMU, and the owner cannot show that its network card or its drive stopped. That
device can still write memory. The last line that the owner writes to standard
error says so: it holds `a device is left in reach of memory`. But the process
ends with status 0, and the record that `kestrike-owner status` prints reads
`exit=0` and `label=stopped`, as behind a clean stop. The owner's own next start
does not go by that status: it proves the devices quiet or asks for a reboot.

**What to do.** Do not take status 0 as proof that the devices stopped. Read the
owner's last line on standard error. Where it holds those words, start nothing
else on the host until that owner's next start has proven the devices quiet, or
a platform reset has restarted the host.

## A start is turned away, and the reset of its card fails

**What you meet.** A start of the hosted client that is turned away can reset
the card that it had claimed. If that reset itself fails partway, the process
can end without asking for its host to be contained. On a host without an IOMMU
the card may then still write into memory that the host has given to another
process.

**What to do.** Hold each failed start to the rule for an unresolved stop in
["The stop timeout"](client-host.md#the-stop-timeout). Where the process is
gone and its journal holds neither its `END` line nor a line that turned it away
ahead of its first stage, contain the host or end it by hand, and start nothing
else on it.

## A start's timers or core fail, and its card stays switched on

**What you meet.** A start of an owner or of the hosted client starts the native
library first, and that switches the network card on. If the library's timers
then fail to start, or the library runs on another core than the configured one,
the start is turned away. It ends the library at once, before it has stopped the
card. The start's line holds `Environment(Timers(` or `Environment(Core {`.
Whether the library then gives memory back that the card can still write is not
shown on `main`. On a host without an IOMMU that memory could belong to another
process.

**What to do.** Where a start's line holds one of these two, contain the host or
end it by hand, and start nothing else on it.

## Nothing shows which file holds the native library's memory

**What you meet.** On a host without an IOMMU an owner takes the memory that its
devices write from named files, so that the host gives none of it to another
process when the owner ends. The queues of the card and of the drive lie in
memory of the native library. An owner asks for that memory in the same way, but
nothing checks that each page of it lies in such a file. So after an owner that
ended without a proven stop, nobody can show that the card writes no memory of
another process. A hosted client takes no named files on any host.

**What to do.** Do not serve over a network card on such a host if you have to
use the host again after an unclean end. Where an owner ended there without a
proven stop, start nothing else on the host until that owner's next start has
proven the devices quiet, or a platform reset has restarted the host.

## An owner's start waits for good

**What you meet.** An owner that holds its volume by a reservation asks the
device for a report before it serves. On a device that fails every one of these
reports for good, the start never ends. The process looks alive and serves
nothing. Its service manager starts nothing again, and no alarm fires. Clients
of that owner read from the origin. No object is lost, and no wrong byte is
served.

**What to do.** Set a time by which a start has to serve. End a start that has
not served by then by hand, and look at the device before you start the next
one.

## A takeover behind a stopped owner waits twice

**What you meet.** The instance of a volume's owner stops. On a volume of the
kind `ebs` the next owner serves only behind two waits, one behind the other:
the dwell of a stopped instance, and the settle of a detach. The zone's file
sets them as `stopped_dwell_us` and `detach_settle_us`, and each is 300 s by
default. Until the next owner serves, clients of that shard read from the
origin.

**What to do.** Plan the origin for both waits. Do not lower either value to
make a takeover faster. The dwell keeps a host that stops for a short time and
comes back from losing its volume. The settle keeps the reconciler from acting
on a listing that is older than the state of the volume.

## An object outlives its lifetime after the host's clock was moved

**What you meet.** An owner trusts the system clock while the host's clock
daemon vouches for it. If somebody sets that clock by hand, or a second time
program moves it, the clock is wrong until chronyd measures its sources again,
and the owner still trusts it. An object that the owner stores in that time gets
a wrong time of expiry in the saved state. An owner that is started later and
loads that state can serve the object past its lifetime, by as much as the clock
had been moved ahead. An owner that is started while the clock stands back can
keep the objects that it loads too long. No object is lost, and no wrong byte is
served.

**What to do.** Let chronyd alone set the clock of a host that runs an owner. If
you have to set the clock by hand, stop the owner first, and start no owner on
that host until chronyd has measured its sources again.

## A host's records do not survive a file system that shut itself down

**What you meet.** A host keeps small records in files: the hold that refuses a
later start, the mark that a device may still write in this boot, the highest
state of the store that a client has seen, and the record of `kestrike-bind`.
When the file system shuts itself down after an error, a sync of a file or of a
directory can report success for bytes that are gone. A record that a program
took for written can then be missing or old. No object of a client and no answer
to a client rests on such a file, since the volumes are raw devices.

Small runs of another program, on a disk in memory, showed this on two file
systems. A record was lost after a sync of its file or of its directory had
reported success: on XFS when the file system was shut down or its device
failed, and on ext4 when the device failed. On ext4 three later calls do not
show the loss: a read of the record, an `fstat` of it and one more sync each
passed for records that were lost. No loss of power was played. One person made
these runs, and nobody else has checked them yet. Take neither file system as
safe from this.

**What to do.** Do not trust these records after the host's file system shut
itself down. Treat the host as one whose last start is unknown, by the same rule
for [an unresolved stop](client-host.md#the-stop-timeout), and start nothing on
it before that rule is met.

One case needs more. Where the first start of an owner on a volume is turned
away after it has written to that volume, it keeps a file
`authority-refused-<digest>` in its state directory, and the next start on the
volume is refused by it. If the host's file system failed after such a start,
that file can be gone. Start nothing on that volume again, and use another one.

Where a runbook has you change a file on a host by hand, write the change out
with `sync -f` and the file's path. Where that command fails, treat the change
as not made. In one person's tries on devices whose writes fail, that command
failed each time on both file systems. A `sync` of the directory alone reported
success in some of the tries on ext4, and the new name was lost. `sync -f` is a
way to find such a loss and does not prevent it.

## A service that is handed back opens another volume

**What you meet.** You stopped a service to bind a volume's controller, and you
hand the service back by the Rollback of
[step 1 of RB-bind-volume](runbooks/failover/RB-bind-volume.md#step-1-read-the-volumes-type-and-name-the-controller-and-the-namespace).
Among its conditions, that rule has you read which kernel device each volume
that the service opens has, and then start the service. Nothing holds a volume
to its device between the two. If the volume is detached in that time and
another one takes its device name, a service that names its volume by the kernel
device opens the other volume and works on its data. This has not occurred.

**What to do.** Detach and attach no volume on that host from the first read
until the service is up. Before you give the service work, run the first block
of step 1 again in a root shell, with the ID of each volume that the service is
to open. Behind it, in the same shell, make the read of
[step 2](runbooks/failover/RB-bind-volume.md#step-2-read-the-processes-that-hold-the-namespace),
with everything that step 2 asks ahead of it. The block has to print the
volume's controller and its device lines, and no line that begins `stop:`. The
read has to print a line that begins `device confirmed:` with the service's
process. Where either is missing, stop the service. Step 2 is written for the
moment ahead of a bind, where such a line means that you must not bind. Here it
is the proof that you want.

For a service that reaches its volume through a mounted file system, the runbook
gives no such read.

## One reader reports a further fault in two files

One reader wrote that there is a further fault in each of two files:
`crates/spdk-sys/native/patches/0010-ena-keep-queues-of-a-failed-start.patch`
and `crates/kestrike/src/native/watchdog.rs`. Nobody has checked it.

## Do not do this

Do not reopen a fleet on a store that was restored from a backup. Keep every
process that opens the store's table stopped, and follow
["Store restore"](runbooks/failover/RB-store-degraded.md#store-restore).
