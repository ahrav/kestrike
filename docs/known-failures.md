# What is known to fail today

Read this page before you start a program of this repository on a host, a
network card or a volume that matters to you. Its limits stand beside the guides
and above them: where a guide allows what this page tells you not to do, keep to
this page. Report a suspected vulnerability as [SECURITY.md](../SECURITY.md)
says, and any other new fault as an issue.

`main` ships no owner that serves. A default build of `kestrike-owner` opens no
device ([README.md](../README.md#build)), so what this page says of an owner
holds for a lab build, and the page leads to no start in production. A default
build does hold a hosted client: `kestrike-client serve`, and a runtime that a
service of yours can start through the library. Neither brings an owner to talk
to.

## No device without an IOMMU that holds it

**Run no owner and no hosted client over a network card on a host that is not
shown to hold each device of the run behind an IOMMU:** every network card, and
for an owner the controller of its drive as well. Set `no_iommu=0` in an owner's
configuration and `--no-iommu refused` at `kestrike-client`
([client-host.md](client-host.md)). A service that starts the client through the
library sets `allow_no_iommu` to `false`, or through the C interface `no_iommu`
to `KESTRIKE_NO_IOMMU_REFUSED`. On a host without an IOMMU, a device whose stop
failed can go on reading and writing memory that the host has given to another
process.

Settle three things before you start, and where one of them has no answer, start
nothing:

- Who can contain the host from outside. Count on no program of this repository
  to call them.
- How a process that has to stay is kept from a service manager's time limit
  until they have.
- How every further start is kept off until they have: a unit's restart, the
  next child of each supervisor that is affected, and the next owner that a
  process of
  [several owners](runbooks/failover/RB-hold-device.md#one-owner-of-several-that-share-a-drive)
  starts inside itself. Ending a supervisor is no way to do it, since its stop
  goes on to the process that has to stay. Where it cannot be done without
  ending that process, do not start this configuration.

Do not run the lab `kill` exercise of
[RB-activation](runbooks/failover/RB-activation.md) on a host with another
measured owner, any other job, or any process whose memory matters, even if you
are its only user and it has an IOMMU. Take no counted run after a kill while
its boot mark stands. This is not permission to kill a holder or start an owner
to clear a mark.

Look before you bind any device: `ls /sys/class/iommu` has to print a name, and
`/sys/module/vfio/parameters/enable_unsafe_noiommu_mode` has to read `N` or not
to exist. Both are needed, and neither shows that the IOMMU holds your devices.
A line in which a program says that an IOMMU contains them does not show it
either. Where whoever holds the platform cannot give you evidence for each
device itself, do not run. Count it as not contained until you have it, also
behind a start that failed and at a process that stays alive.

On a running guest of each of five instance types both `/sys/class/iommu` and
`/sys/kernel/iommu_groups` stood empty, so neither showed an IOMMU:
`i9g.24xlarge`, `i9g.48xlarge`, `r8gb.24xlarge`, `r8g.16xlarge` and
`m8g.4xlarge`. Each was looked at on 1 January 2027, on aarch64 with the kernel
6.12.115. That look took in no `.metal` size, no `i9ge`, no `r8gb.16xlarge`, no
`r8gb.48xlarge` and no x86-64 type. Look at your own guest. A group below
`/sys/kernel/iommu_groups` whose file `name` reads `vfio-noiommu` is no IOMMU:
the kernel makes it for a device that is bound without one. This page recommends
no instance type.

## No bind and no release behind a hosted client

On every host, with an IOMMU or without: bind no device and release none in a
boot in which any program started a hosted client, `kestrike-client`,
`kestrike-end-to-end` and a service of yours among them. That holds also where
the client ended cleanly or was turned away, and where you cannot account for
the whole boot. Let none start until the bind or the release has returned.

Make and record the checks for a hosted client, the first four of
[the entry conditions](runbooks/failover/RB-bind-volume.md#the-entry-conditions),
also where no service is to be stopped, and ahead of stopping one. They can bar
a bind for a client of an earlier boot as well. Make them again right ahead of
each bind and each release. The four client checks can veto a bind or a release;
they authorize neither. For the runbook's ordinary EBS bind, read the controller
pair before stopping any service that opens the namespace. For the bind
following [RB-wave](runbooks/failover/RB-wave.md)'s separately authorized
release, read the pair back on `nvme`, before bind step 1. Meet all applicable
entry conditions before step 1 and repeat checks where the steps require. Other
device kinds and releases follow their own procedures. Where a check bars the
act or cannot be made, start nothing, stop no service, leave each process as it
is, and escalate as they say.

## The known faults

These are selected faults. Others stand as open issues in the tracker. "By
reading" means that the fault was read from the code and that no run that shows
it is cited here.

| What fails | Who must not run it | How it is known |
| --- | --- | --- |
| An owner or a hosted client that cannot stop its network card, and gets no memory from the host in that moment, can end before it asks for its host to be contained. | Anyone who runs one of them over a network card on a host whose IOMMU is not shown to hold the card to the memory of that process; and anyone who relies on that process to live on or to ask for help, on every host | By reading |
| A run of an owner of one volume that leaves a device in reach of memory can end with status 0. The supervisor can record status 0 and label `stopped` even then. A build from the change on that [the decision on the ends that stand over a left device](decisions/2027-01-01-1040-ends-that-stand-over-a-left-device.md) records ends such a run with status 13, or with status 8 where a line of the run was not written whole, on a host that its configuration lists as one that may run with no IOMMU, where its bring-up returned its report; for a build ahead of that change the account above holds. Read the run's entire final line for this boot and incarnation; the status and label do not report what its release held. | Anyone who takes status 0, or the label `stopped`, for the whole record of an owner's stop, on every host | By reading |
| A lab owner whose store request ended unknown, or failed as unavailable, can be started again ahead of the reset. The supervisor that saw it starts another child behind every status but 2 and 9, and it waits while the process is parked. A request ahead of the incarnation can be status 1. A supervisor started anew reads no earlier reset obligation. A status, a missing line and a unit that is down are none of them that bar. These are not all the roads. | Anyone who takes the end of a store cycle, a status or a unit that is down for a bar on that owner's next start, on every host | By reading |
| A start of the hosted client that is turned away can end before it asks for its host to be contained, where the reset of its card fails partway. | Anyone who runs the hosted client on a host whose IOMMU is not shown to hold the card, where memory that the card can reach matters, also that of processes that run already; and anyone who relies on that process to live on or to ask for help, on every host | By reading |
| A start that fails once the native library has begun can leave the network card switched on. An owner or a hosted client can take a missing line of the library, a card that reads quiet, or a card that is gone or that another driver holds for a stop, and none of these shows one. It can then take its mark of the boot away and end. | Anyone who runs an owner or the hosted client on a host whose IOMMU is not shown to hold the card, where memory that the card can reach matters, also that of processes that run already; and anyone who takes such an end for proof that the card was reset, on every host | By reading |
| Nothing checks which file holds the memory of a hosted client, or of an owner that reads an IOMMU on its host. An owner that reads none checks the file of each range that is pinned when it sets that check up, and of each further range as it takes it. That check is no account of every address a device was given. It isolates nothing, and it does not show that the range still stands in its file once the owner has ended. It also has a known gap: where the first look of a start says that an IOMMU contains the devices, and a later look in the same start gives a device frames, the start can go on into the native library with neither named files nor a mark of the boot. | Anyone who runs one of them over a network card on a host whose IOMMU is not shown to hold its devices, where memory that they can reach matters, also that of processes that run already | By reading. The owner's check ran over ordinary files in tests, and on no device. No host was seen to change between two looks. |
| In the ordered release of an owner or a hosted client, a stop of the network card that does not return, or a return of its buffers behind that stop that does not, runs ahead of the watchdog of the teardown. The process waits, and that watchdog tells nobody. | Anyone who runs an owner or the hosted client over a network card and counts on `--teardown-ms`, or on the teardown time of a plan or of a service's own configuration, to end such a wait or to tell somebody | By reading |
| A start of the hosted client that gets no memory for its own records, behind the start of its card, ends the process with the card up. | Anyone on whose host an allocation can fail while the client starts. `--engine-bytes` limits what the engine charges and sets no memory aside. | By reading |
| The controller supervisor does not set SIGINT, SIGHUP and SIGQUIT to be ignored while its request waits for the controller's answer, nor behind a valid answer; another part of the process that parks can. The header of the C interface says that they are ignored. While the request waits, one of them can end a process that has to stay alive. Through the C interface such a start can also take a closed descriptor for the acknowledgements and go on with a channel that hears no answer. | Anyone who starts the hosted client with the controller supervisor, in Rust or through the C interface with `KESTRIKE_SUPERVISOR_CONTROLLER` | By reading |
| The header of the C interface has changed what it says of when a process may end behind a failed start or a stop. An older copy lets the process end behind every `kestrike_stop` that returned `KESTRIKE_OK`. A stop that returned on the notice of a containment returns that number too, and its process has to stay alive. | Anyone whose program was written to another copy of `kestrike.h` than the one that it is built with, or that carries forward the older rule that any `KESTRIKE_OK` stop permits exit | By comparing the copies of the header |
| An owner that holds its volume by a reservation can stay in its start for good, where the device accepts each periodic reservation report and then fails it. The process looks alive and serves nothing. | Anyone who needs that volume served, or who counts on a service manager or on the alarm `shard-unserved` to notice an owner that never serves | By reading, and on a simulated device |
| No other host takes over the shard of an owner that stopped. See [No takeover begins by itself](#no-takeover-begins-by-itself). | Anyone who counts on a standby to serve that shard | By reading |
| An object that a put stored can live past the put's deadline plus its life, where the put's first frames came late. | Anyone who takes the caller's deadline plus `ttl_ms` as the time by which an object is gone | By reading |
| An object can outlive its lifetime behind a restart, or end too early, where somebody had moved the host's clock. | Anyone who sets the clock of an owner's host by hand, or runs a second time program on it | By reading |
| A host's own records, its holds and its mark of the boot among them, can be missing or old behind a shutdown of their file system, also where a sync had reported success. | Anyone who would start a program again on a host whose file system shut itself down, with an IOMMU or without | By reading, and by small runs of another program on XFS and on ext4. No run of Kestrike shows it. |
| A service that is handed back behind a try to bind, also behind one that was given up, can open another volume, where a volume changed its device name in that time. A release can put back the settings of an earlier bind, where its record was replaced ahead of the first read. | Anyone who hands a service back by step 1 of RB-bind-volume behind a try to bind, also one that was given up before a bind ran, whoever stopped the service, and has it name its volume by a kernel device; and anyone who releases a binding | By reading |
| An owner written outside the crate cannot make the watchdog's last check, and where it drops a watchdog that is overdue, the request to contain can be lost. Apart from that, a panic in the lines that report a lost port skips that request. | Anyone who writes an owner of their own, or calls the bring-up directly with a hand-off | By reading |
| The patched card driver gives packets back at its stop, and frees its queues at its close, with no proof that the card let them go. | Anyone who calls that driver without Kestrike's port | By reading |

**For a service that goes through the C interface:**
Use the header matching the library the service loads. Do not carry forward the
older rule that any `KESTRIKE_OK` stop permits exit. Read a stop report only on
`KESTRIKE_OK`: `stages_present == KESTRIKE_PRESENT` means no release was read.
Keep the process alive until external containment is confirmed. A failed start
writes no result except on `KESTRIKE_START_CONTAINED`, which also requires that
hold. Follow the matching header's "When the process may end" table for each
call and this page's stricter clean-stop rule. If the service's build or its
handling of these returns cannot be established, do not start it.

## No takeover begins by itself

The reconciler service runs its survey alone: no production path of this tree
reaches a write of the reconciler
([RB-activation](runbooks/failover/RB-activation.md)). It also installs no
source of host reports, so no candidate for a takeover is ever chosen
([step 4](runbooks/failover/RB-activation.md#step-4-the-service-has-a-report-source)).
The alarm for a shard that nobody serves, `shard-unserved`, needs the same
reports, and it cannot fire
([RB-shard-unserved](runbooks/failover/RB-shard-unserved.md#what-the-code-does)).

While nobody serves a shard, the cache gives no hit for it. The client does not
read the origin. Your service has to read its own origin then, or handle the
failure.

## Change no shard record from outside the product

The page count of a shard's record is fixed when the shard is created, and the
product's own writers keep it
([durability-guarantees.md](durability-guarantees.md)). Do not change it from
outside the product. Where somebody has changed it, leave it as it stands,
escalate to whoever holds the store, and until they have settled it do not rely
on what the cache serves for that shard. A count that is put back can let a fill
past an invalidation that was acknowledged.

## When a clean stop is not shown

**The rule.** An owner or a hosted client is unresolved from the moment in which
its start or its stop goes wrong or it no longer serves, and until its clean
stop is shown. It does not matter who started it or what else still works. A
process that is gone without that proof is unresolved, and so is a runtime that
answers as contained inside a service that works on. Act at once: wait for no
exit, no line in a log and no time limit.

To ask for an orderly stop is no fault by itself. While it goes on, keep every
start off and the process as it is. Where you cannot see that it gets on, or it
is held, parked or gone without its proof, it is unresolved now. Do not wait for
the time limit of a service manager.

**What shows a clean stop** is what the guide of that program names as its
proof, for this boot and for this very run, with nothing held:

- for an owner, [RB-activation](runbooks/failover/RB-activation.md) and
  [RB-hold-device](runbooks/failover/RB-hold-device.md#an-owner-that-prints-no-stop-is-shown-of);
- for `kestrike-client`, ["The stop timeout"](client-host.md#the-stop-timeout);
- for a service that starts the client through the library, the report of its
  own stop
  (["Containment and the boot"](agents/hosted-client.md#containment-and-the-boot));
- for `kestrike-end-to-end`, nothing: neither its samples, its report nor its
  exit status is a proof.

Keep to this page where a guide takes less. Read a message to its last word,
since one that begins like a clean stop can go on with something that is still
held. Status 0, the label `stopped` and the absence of a mark of the boot show
no stop, alone or together. Where a start failed and may have reached a device,
take nothing that it says of its devices for a stop, also where a guide does.

**Two cases need no act of their own,** each only with its proof in hand:

- A start that says that it was turned away for its words or its configuration,
  ahead of its first device. A line that holds the word `Unprobed`, the bare
  number of an environment's stage and a missing line of the library do not say
  that.
- A service that stopped its client, holds the report of a whole stop, and lives
  on: the outcome is stopped, and the release came to its end with nothing held.
  Through the C interface the stop has returned `KESTRIKE_OK`, `outcome` reads
  `KESTRIKE_OUTCOME_STOPPED`, and `stages_present` and `held_present` both read
  `KESTRIKE_ABSENT`.

Neither says anything of another run, and neither lifts the bar on a bind. A
mark of the boot, a record of a held end, or a record of a start with no end can
speak of an earlier run that nobody resolved. That run is then unresolved now,
also where yours was turned away. A mark that cannot be judged clears nothing,
and another directory is no way around it. Where the file system that holds the
host's own records shut itself down, every owner and every client of the host is
unresolved, whatever its end said.

**On every host,** also on one that is shown to hold its devices: leave a
process that still runs as it is, start no owner again, reset none, and escalate
to whoever is on call, who says what becomes of it. Judge each owner of a
process by itself, and do nothing to the process or its drive on the proof of
one.

**Have the host contained as well,** on every host, behind a hosted client,
behind an earlier run that may have been one, behind an owner that is gone with
no line that shows its card stopped, and behind a file system that shut itself
down. Do so behind every other owner on each host that is not shown to hold each
of its devices behind an IOMMU:

- Whoever your deployment names contains it from outside, now. Tell them that a
  service manager may end the process or start it again by itself. A kill, or
  the timeout of a service manager, contains nothing.
- Start nothing on the host, stop and restart no unit, and bind, release and
  reset nothing.
- Leave the hugepage pool mounted, and its files, the state directories and the
  marks as they are. Put no old copy back.
- A service whose client is contained, or whose report shows no release, keeps
  its process alive until the host or the device is confirmed contained from
  outside. A return from `main` ends that hold.

**To let a process go, to end the case and to use the host again are three
decisions.**
External confirmation covering the affected host or device can end that process
hold, not an incident or a host-use bar. Refer those decisions to the
deployment's on-call and the applicable runbook authorities. A client start held
for lack of a proven card reset requires a platform reset before reuse. If the
report does not distinguish that case, keep the host out of use and escalate.
Where a platform reset is required, request it in
[M1's form](runbooks/failover/RB-hold-device.md#step-m1-read-the-refused-start-and-ask-for-the-reboot); a request, or an
acknowledgment for one endpoint, is not approval to reboot or resume. If the
required authority or evidence is missing, the host stays out of use. Start no
hosted client in a boot in which a client's stop was not proven.

Before returning the host to use, meet the platform-recovery requirements for
this incident. Do not run `kestrike-owner reset` to release a hold, recover the
host or restart an owner. That command destroys records and belongs only to a
separately authorized new lab store cycle.

Do not reboot the host yourself, also where a line of a program asks for it: a
reboot from inside ends the process that holds the memory, and a kexec is no
platform reset and no proof that a device was reset. A platform reset takes down
every owner of the host and repairs no record. A stop and start of the instance,
its termination or its replacement is another act, and it loses the bytes of a
disk that leaves with its instance.

Before the reset, arrange a boot in which automatic binds, owners and clients
cannot run ahead of the checks. If that order cannot be enforced, keep the host
out of service. Obtain the platform's confirmation of the reset of this instance
as well as the new boot ID. Have the operator judge the records before any bind
or start; if their history cannot be established, stop there. Complete and
verify all authorized binds **and required releases**, in runbook order, before
admitting even the first attempted hosted-client start. While the host has
another owner's state directory, keep units that start hosted clients disabled
and allow no automatic hosted-client start. Start such a unit by hand only after
that boot's work is verified and the start is authorized.
