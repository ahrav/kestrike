# What is known to fail today

Read this page before you start a program of this repository on a host, a
network card or a volume that matters to you. This page describes known faults
of `main`: what you meet, who must not run it, what to do, and how the fault is
known. Each fault has an open issue in the tracker. A fault leaves this page
when its cure is on `main`. Report a suspected vulnerability as
[SECURITY.md](../SECURITY.md) says, and any other new fault as an issue.

Kestrike has no release. A default build of `kestrike-owner` refuses to serve,
as [README.md](../README.md#build) states, so the faults of an owner below
reach a lab build of it alone. The hosted client serves in a default build:
`kestrike-client`, and each service that links the client.

**With the safe setting, Kestrike serves over no network card on any of the five
instance types that were looked at.** The safe setting is `no_iommu=0` for an
owner and `--no-iommu refused` for a hosted client. It asks for a host that
shows its guest an IOMMU, and none of these five does: `i9g.24xlarge`,
`i9g.48xlarge`, `r8gb.24xlarge`, `r8g.16xlarge` and `m8g.4xlarge`. Each was
looked at from inside a running guest on 1 January 2027, on aarch64 with the
kernel 6.12.115. A start on one of them is turned away. That is known
by reading the code, and no run has shown it yet.

Nobody looked at a `.metal` size, at `i9ge`, at another size of `r8gb` or at
an x86-64 type. This page recommends no instance type.

To serve over a network card with the safe setting, take a host that shows its
guest an IOMMU. Look for yourself, and look before you bind any device:
`ls /sys/class/iommu` has to print a name, and
`/sys/module/vfio/parameters/enable_unsafe_noiommu_mode` has to read `N` or not
to exist. A bound device makes an IOMMU group appear even where no IOMMU is
there. The name of such a group is `vfio-noiommu`. An IOMMU on the host does not
by itself show that it holds your card.

| Fault | Who must not run it | How it is known |
| --- | --- | --- |
| [An owner's network card does not stop, and the host gives no memory](#an-owners-network-card-does-not-stop-and-the-host-gives-no-memory) | Anyone who serves over a network card on a host whose IOMMU is not shown to hold the card to the owner's memory | By reading. No run shows it. |
| [An owner that left a device can end with status 0](#an-owner-that-left-a-device-can-end-with-status-0) | Anyone who reads status 0, or the label `stopped`, as proof that an owner's devices stopped, on a host without an IOMMU | By reading. No run shows it. |
| [A start is turned away, and the reset of its card fails](#a-start-is-turned-away-and-the-reset-of-its-card-fails) | Anyone who runs the hosted client on a host without an IOMMU and would go on using that host after a failed start | By reading. No run shows it. |
| [A start's timers or core fail, and its card can stay switched on](#a-starts-timers-or-core-fail-and-its-card-can-stay-switched-on) | Anyone who runs an owner or the hosted client on a host without an IOMMU and would go on using that host after a failed start | By reading. What the native library then does with the memory is not settled on `main`. |
| [Nothing checks which file holds a hosted client's memory](#nothing-checks-which-file-holds-a-hosted-clients-memory) | Anyone who runs the hosted client over a network card on a host without an IOMMU and would use that host again after a client that ended without a proven stop. An owner has one gap left, which stands in the same section. | By reading. The owner's check ran over ordinary files in tests, and on no device. |
| [An owner's start waits for good](#an-owners-start-waits-for-good) | Anyone who counts on a service manager or on the `shard-unserved` page to notice an owner that never serves | By reading, and on a simulated device |
| [A takeover behind a stopped owner waits twice](#a-takeover-behind-a-stopped-owner-waits-twice) | Anyone whose origin cannot carry a shard's reads through both settle times and what stands around them | By reading the two rules. No run is cited. |
| [An object outlives its lifetime after the host's clock was moved](#an-object-outlives-its-lifetime-after-the-hosts-clock-was-moved) | Anyone who sets the clock of an owner's host by hand, or runs a second time program on it | By reading. No run is cited. |
| [A host's records do not survive a file system that shut itself down](#a-hosts-records-do-not-survive-a-file-system-that-shut-itself-down) | Anyone who would start a program again on a host whose file system shut itself down | By reading, and by small runs of another program on XFS and on ext4. No run of Kestrike shows it. |
| [A service that is handed back opens another volume](#a-service-that-is-handed-back-opens-another-volume) | Anyone who stops a service for a bind, hands it back by step 1 of RB-bind-volume, and has the service name its volume by a kernel device | By reading. It has not occurred. |
| [Four faults for those who write a program of their own](#four-faults-for-those-who-write-a-program-of-their-own) | Anyone who relies on the exported watchdog in an owner of their own outside the crate, calls the bring-up directly with a hand-off, or calls the patched card driver without Kestrike's port | By reading. No run shows it. |

## An owner's network card does not stop, and the host gives no memory

**What you meet.** An owner stops its network card before it ends. Where it
cannot show that the card stopped, it asks for its host to be contained, so
that nobody else uses memory that the card may still write. If the host also
refuses the process memory at that moment, the process ends at once, and the
request may never go out. A packet that arrives later can then be written into
memory that another process of the host now uses. That process can read wrong
data or crash. Nothing on the host names the cause.

No object is lost on another host. No version has a cure today.

**What to do.** Leave `no_iommu=0` in the owner's configuration, and the hosted
client at `--no-iommu refused`, which is `KESTRIKE_NO_IOMMU_REFUSED` in C
([client-host.md](client-host.md)). If isolation of this card has not been
established, do not serve on it.

`no_iommu=1`, or `allowed`, records that your deployment has approved that host.
With it, a card whose stop failed can go on writing into memory that is no
longer its own. Under `no_iommu=0` or `refused`, a host that shows its guest no
IOMMU serves over no network card.

Run no owner over a network card on a host whose IOMMU does not hold the card.
Where an owner's process ended and its log shows neither a clean end, as below,
nor a line on the card's stop, contain the host and start nothing on it.

One end is apart. On a host that its configuration lists with `no_iommu=1`, an
owner that was killed leaves the entry `cell-unstopped` in its state directory.
The next start of that boot proves each function that its mappings record quiet,
or ends with a line that asks for a reboot. Where that entry stands, go by
["A start that the mark of the boot refuses"](runbooks/failover/RB-hold-device.md#a-start-that-the-mark-of-the-boot-refuses).

To see which end you have, read the owner's log and the last `end` line that
`kestrike-owner status` prints for it. An owner of one volume that stopped as it
should has a last line that opens `kestrike-owner: run: ended`, with neither
`its release is held` nor `a device is left` in it. This page describes no clean
end for several owners on one drive. An owner that cannot show that its card
stopped writes a line that opens `no stop is shown of the function at`. Take
that line as
[RB-hold-device](runbooks/failover/RB-hold-device.md#an-owner-that-prints-no-stop-is-shown-of)
states. This fault can end the process before it writes any of these. Then the
`end` line holds `signal=`, and the host has to be contained where no entry
`cell-unstopped` stands.

## An owner that left a device can end with status 0

**What you meet.** You ask an owner of one volume to stop, on a host without an
IOMMU that its configuration approves with `no_iommu=1`. The owner ends its
service as it should, and then it begins releasing its network card and drive.
If it cannot show in that release that one of the two stopped, that device can
still write memory. The last line that the owner writes to standard error says
so: it holds `a device is left in reach of memory`. But the process ends with
status 0, and the record that `kestrike-owner status` prints reads `exit=0` and
`label=stopped`, as behind a clean stop. The owner's own next start does not go
by that status: it proves the devices quiet or asks for a reboot.

An owner that finds the same thing earlier, inside its stop or at a deadline,
ends with status 13. That status is no clean stop, and this fault does not
change it.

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

## A start's timers or core fail, and its card can stay switched on

**What you meet.** A start of an owner or of the hosted client starts the native
library first, and that can switch the network card on. If the library's timers
then fail to start, or the library runs on another core than the configured one,
the start is turned away. It ends the library before anything has stopped the
card.

Whether the library then gives memory back that the card can still write is not
shown on `main`. On a host without an IOMMU that memory could belong to another
process.

**What to do.** Do not take a start that was turned away as proof that the card
stopped. Go by what the start says of the card.

- For **any unresolved client stop**, parked or already gone, follow
  ["The stop timeout"](client-host.md#the-stop-timeout): leave a live holder
  alone, stop/restart no unit, start nothing, run no bind/release and escalate
  now for external containment. A service that links the client keeps its own
  process alive where its start came back as contained.
- An owner that cannot show that its card stopped writes a line that opens
  `no stop is shown of the function at`. Take that line as
  [RB-hold-device](runbooks/failover/RB-hold-device.md#an-owner-that-prints-no-stop-is-shown-of)
  states. If the end cannot be identified, contain the host; do not try a start
  to find out. Where the owner's state directory holds no entry
  `cell-unstopped` behind such an end, its next start proves
  nothing. Then use the host again only behind a platform reset.

## Nothing checks which file holds a hosted client's memory

**What you meet.** On a host without an IOMMU a network card can go on writing
after its process has ended. A held owner start checks each range before
admitting it and lists each admitted range in `held-pages`. That helps only
while nobody removes or cuts a file and the pool stays mounted, as
[RB-hold-device](runbooks/failover/RB-hold-device.md#what-an-ended-owner-leaves-in-the-pool)
says.

A hosted client takes no named files on any host, and no such check is made for
it. On a host without an IOMMU, after a client that ended without a proven stop,
nobody can show that the card writes no memory of another process.

One gap is left for an owner. It asks the host about its IOMMU twice in one
start. Where the first answer says that an IOMMU holds the devices, and the
second finds no guest IOMMU and VFIO in no-IOMMU mode, the owner begins with no
named files and lays no mark of the boot. No host change was demonstrated.

**What to do.** Do not run the hosted client over a network card on such a host
if you have to use the host again after an unclean end.

For **any unresolved client stop**, parked or already gone, follow
["The stop timeout"](client-host.md#the-stop-timeout): leave a live holder
alone, stop/restart no unit, start nothing, run no bind/release and escalate now
for external containment.

Where an owner ended there without a proven stop: if the line is present, follow
its suffix, as
[RB-hold-device](runbooks/failover/RB-hold-device.md#an-owner-that-prints-no-stop-is-shown-of)
states. If the end cannot be identified, contain the host; do not try a start to
find out. Where the owner's state directory holds no entry `cell-unstopped`
behind such an end, its next start proves nothing. Then use the host again only
behind a platform reset.

## An owner's start waits for good

**What you meet.** An owner that holds its volume by a reservation asks the
device for a report before it serves. On a device that fails every one of these
reports for good, the start never ends. The process looks alive and serves
nothing. Its service manager starts nothing again. The alarm of this repository
for a shard that nobody serves, `shard-unserved`, cannot fire, since the
reconciler reads no reports of hosts yet
([RB-shard-unserved](runbooks/failover/RB-shard-unserved.md#what-the-code-does)).
Clients of that owner read from the origin. No object is lost, and no wrong byte
is served.

**What to do.** Set a time by which a start has to serve. End a start that has
not served by then by hand, and look at the device before you start the next
one.

## A takeover behind a stopped owner waits twice

**What you meet.** The instance of a volume's owner stops. On a volume of the
kind `ebs` the next owner serves only behind two settle times and two ticks of
the zone's loop, counted from the detach: 620 s at the defaults. The detection
comes ahead of them, and the next owner's start behind them. Where the loop
first has to read the host as lost, the dwell of a stopped instance comes on
top, 300 s by default. The zone's file sets the two times as `detach_settle_us`
and `stopped_dwell_us`. Until the next owner serves, clients of that shard read
from the origin.

**What to do.** Plan the origin for the whole time, as
[sizing.md](sizing.md#when-a-host-or-a-volume-is-lost) counts it. Do not lower
either value to make a takeover faster. The dwell keeps a host that stops for a
short time and comes back from losing its volume. The settle keeps the
reconciler from acting on a listing that is older than the state of the volume.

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

**What to do.** Nothing in this repository holds a volume to its device here, so
people have to. Before the first read, get the word of everybody who can attach
or detach a volume on that host that they do neither. Hold all attachment
changes, including automated ones, through verified open of every volume. The
agreements that the rule asks of other operators do not cover this: they keep
binds out, and they end on the report of hand-back or abandonment. Where you
cannot get that word, leave the service stopped.

Before starting: if there is no service-specific way to withhold work and match
each actual open to its intended volume, keep it stopped, report hand-back
abandoned and escalate. If a check fails after an idle start, stop the service
without giving it work. Step 2 of the runbook is a pre-bind holder scan, not
that check.

A service that opens its volume by an identity that another attachment cannot
reuse, verified at open, and that refuses a mismatch, does not meet this fault.

## Four faults for those who write a program of their own

One of them is in `crates/kestrike/src/native/watchdog.rs`, one in
`crates/kestrike/src/native/ena.rs`, and two are in
`crates/spdk-sys/native/patches/0010-ena-keep-queues-of-a-failed-start.patch`.
All four stand in the code. No program of this repository was found to reach
one. The reader who named them calls each one high. A second reader held them
against the code and, for the programs of this repository, calls the first two
medium and the two in the patch low.

**What you meet.** The first meets you if you write an owner in Rust outside the
crate. Your owner cannot make the watchdog's last check, so a deadline that has
passed can end with no request to contain the host.

The second meets you if you call the bring-up directly and lend it a hand-off. A
panic in the lines that report a lost card can skip the same request.

The two in the patch meet you if you call the patched card driver without
Kestrike's port. The driver's stop gives packets back, and its close frees its
queues, with no proof that the card let go of them. Kestrike's port first takes
the card's right to write to memory away, and behind the stop it shows the
card's reset.

**What to do.** Do not rely on the watchdog for an owner of your own, and let no
method of your supervisor panic. Use Kestrike's port. If bypassing it, draw no
packets from the stopped port's pool and call neither close nor
`rte_eth_dev_reset` until a separate device reset is proven. A stop returning
zero is not that proof. Read the open issues in the tracker that name these
three files before you write such a program.

## Do not do this

Do not reopen a fleet on a store that was restored from a backup. Keep every
process that opens the store's table stopped, and follow
["Store restore"](runbooks/failover/RB-store-degraded.md#store-restore).
