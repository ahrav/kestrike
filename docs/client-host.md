# A client host

One hosted client's dataplane runs as a unit of the service manager over
`kestrike-client`. The head comment of
`crates/kestrike/src/bin/kestrike-client.rs` states each step's rule. This
page gives what a host needs to run the unit.

## The unit

```ini
[Service]
Type=notify
User=root
LimitMEMLOCK=infinity
LimitCORE=1
TimeoutStopSec=180
ExecStart=/usr/local/bin/kestrike-client serve --state /var/lib/kestrike/client/state --mappings /var/lib/kestrike/client/mappings --peer 10.0.2.7:7000 --shard 7 --principal 3089 --endpoint 14745601 --key-file /var/lib/kestrike/client/principal.key --slots 2 --idle-sleep-us 0 --pool packet-receive:1024x16384 --pool packet-header:508x4096 --pool read-response:32x16384 --page 2M --node 0 --reserve 600 --descriptors 256 --batch 8 --port 9000 --hugepage-dir /dev/hugepages --engine-bytes 67108864 --recovery-ms 30000 --teardown-ms 60000 --no-iommu refused
```

`serve` sends `READY=1` once the dataplane is up, so the unit is
`Type=notify`. It runs as root with unlimited locked memory. The values of
`--peer`, `--shard`, `--node` and `--port` above are examples, and so are
the identity values `--principal`, `--endpoint`, `--key-file` and `--slots`:
each host states its own.

The unit sets `LimitCORE=1`: `serve` holds the principal's key of
`--key-file`, and a dump of the process holds that key. The value is 1 byte
since zero bounds a core file alone: where the host's core pattern pipes to
a collector, the kernel starts the collector under a limit of zero and
aborts the dump ahead of that start under 1 byte
([the reconciler guide](agents/reconciler.md#deployment) gives the rule and
the host it was read on). A start sets the same limit for itself ahead of
its read of the key file, so a `serve` started by hand, or by a unit that
lacks the line, holds it too. Where the hard limit is zero and the start
may not raise it, as a start without `CAP_SYS_RESOURCE` may not, the limit
stays zero, under which the kernel writes no core file and still starts a
collector that the core pattern pipes to. The start then writes one line
on standard error,
`kestrike-client: the core limit: the hard limit of 0 bytes stays, since this process may not raise it: where the core pattern pipes to a collector, the kernel still hands it this process's memory`,
and goes on. `/proc/<pid>/limits` shows the limit that a running client
holds. A dump that a host holds of this process
stays on that host and is sent to nobody.

`--peer` and `--endpoint` name one owner process: its address, its base port
and its endpoint identifier. A unit names its shard's owner alone, as the
unit above does, or the owner and its standby, with a second `--peer` and a
second `--endpoint`: each `--endpoint` is the identifier of the owner at the
`--peer` of the same place, the first for the first and the second for the
second, whatever words stand between them. Either of the two may be the
standby: the
unit's one slot lists both in the order of the `--peer` words, a request is
offered to the first one first, and the shard's route, which moves to the
owner of the higher tenure, says which of them takes it. `--shard`,
`--principal`, `--key-file` and `--slots` are given once and hold for both
owners. A third `--endpoint` is refused with the usage, at 2, and so is a
line with no `--endpoint`, as any missing word is: neither writes a record.
Where every word stands and reads, one `--endpoint` for two `--peer` words,
two for one, and a third `--peer` are words the configuration's checks
refuse: the start ends at 1 with an `end` record whose `failed` reads
`unstarted`.

A shard that moves to its standby, behind a
takeover, a planned handoff or a drain of its owner's host, answers at the
standby's address from then on, and the unit keeps the words it was started
with. A unit that names both owners can follow the move with no restart. Its
driver attempts a session with each owner it names by itself, at the start
and, while that owner does not answer, again inside the session policy's
backoff. An owner's READY binds the shard's route only where it answers the
opening that is pending and the route admits its tenure, and the slot's next
request then goes to that owner. Where an owner's session reads up at a
tenure the route no longer admits, the driver opens it anew behind the
leaving of the owner that served or behind a request, and while no owner of
the slot holds the route a request ends `OwnerUnavailable` with nothing
sent. A get in flight at the former owner that the route's move decides
ends `Failed`, and a put `Unknown` where a frame of it was handed to a send
call and `NotStarted` where none was; a request whose deadline comes first
ends `Expired`. None is sent to the other owner, and an object that owner
does not hold reads `Missing`; the program's word `put` submits the same
object again as a new write, which goes to the owner that then holds the
route. Such a unit needs of each owner's host what a
unit of one owner needs of its one: a next hop for each owner's address in
the mappings, which the bind writes from its own `--peer` words, so the bind
ahead of the start names both addresses; the client's own address on a
`client.<n>` line of each owner's configuration at that owner's start, with
the unit's principal and the client's base port, and the principal's key in
the key file that configuration names; and each owner's endpoint identifier
as the `--endpoint` of its `--peer`'s place. A `--peer` with no
next hop in the mappings fails the start at its stations stage, and a client
under an identifier that is not its owner's opens no session there, which no
outcome tells from an owner that does not answer. The runbooks' steps that
read a unit's `--peer` are written for a unit that names one owner, and no
runbook covers a unit that names two.

A unit that names one owner stays with it. Where the former owner is gone or
has closed its endpoint, the unit's
requests for the shard fail until the shard returns to the owner at `--peer`,
or the unit is started again with the successor's `--peer` and `--endpoint`
over mappings that record a next hop for that address. A second unit of the
same service, started toward the standby as one more client process with a
network interface of its own, bound ahead of the host's first client start in
the boot, and with a `client.<n>` line of its own in the standby's
configuration, stands ready for that one move:
its requests end `OwnerUnavailable` until the standby serves as the shard's
owner. `docs/runbooks/failover/RB-handoff.md` lists under step C1 what a
start toward a successor needs and which of it this tree gives no place for.

`--mappings` names the file `kestrike-bind` wrote on this instance during
the present boot. A start refuses mappings of another instance and of
another boot. Over a file of mappings format 5 it also refuses, with
`Inventory("function")` and ahead of every open of the function, an
interface that was exchanged at the recorded address inside the boot: the
file states the inode number of the bound function's directory under
`/sys/bus/pci/devices`, and the function there shows another. The way on is a
reboot and a bind behind it: this start bars every release and bind on this
boot. Its line for another boot clears no release and no bind: the
Entry conditions of `docs/runbooks/failover/RB-bind-volume.md` say when this
host may take either. The unit `crates/kestrike/kestrike-bind.service` binds
an owner's volume, and its ENI with it, again at each boot, as that
runbook's section The bind at boot states, on a host whose configuration
gives the ENI at each boot the network state a bind takes; it binds no ENI
alone, so on a client host the bind behind a reboot is an operator's act.
A client unit that starts by itself at a boot, ahead of that bind, counts as
a hosted client that ran on the boot and bars the bind until the next
reboot, so enable the unit only where each of its starts stands behind a
bind of the same boot, or leave it disabled and start it by hand behind the
bind.

A start reads this instance's ID and the boot's ID as `kestrike-bind` stamps
them: from `/sys/devices/virtual/dmi/id/board_asset_tag` and
`/proc/sys/kernel/random/boot_id`, each only where no mount covers the file
by the mount table of the unit's mount namespace. A unit whose mount
namespace puts a mount over either file, or whose start cannot read that
table or reads one that fails the bind's check of it, is refused ahead of
its first stage.

On AArch64 the executable's CPU check runs ahead of `serve`
(`crates/spdk-sys/src/lib.rs`, under "CPU check"). On a host whose CPU
lacks a feature the check compares, the start writes the check's line on the
error stream and exits 126 with no `READY=1`. The unit then runs on a host
whose CPU has the features the line names, or from a build made for this
host's CPU.

`--no-iommu` reads `refused` unless this host is on the deployment's
no-IOMMU allowlist. `allowed` states that approval: on a host with no guest
IOMMU the device then runs with no DMA isolation, and on a host with one
the word changes nothing. A host with no guest IOMMU cannot start under
`refused`.

## The size words

The `--pool` and `--page` words above back the arena with ten pages of
2 MiB: 1,024 receive buffers of 16,384 bytes, 508 header buffers of 4,096
bytes and 32 response buffers of 16,384 bytes are 19,382,272 bytes, and
ten times 2,097,152 are 20,971,520. A case of the crate reads the
`ExecStart` line of this page and holds its pools and their ten pages.

The response buffers are the client's source slots: a put copies each
fragment into one and holds it until the owner receipts it. The unit lends 32
for its one owner, 524,288 bytes. The largest object is 31 full fragments, and 32
where the owner asks a short first one, so a put that is alone never waits for a
slot. All puts of a client share its slots: a service that keeps several large
puts in flight can lend 32 for each, and then none waits for a slot of another's.
How much of a put may be under way at once is a limit of its own. A unit of an
owner and its standby divides the pool equally between
its two clients, one for each owner, so it lends 32 for each with
`--pool read-response:64x16384` in the place of the unit's 32, which the ten
pages and the unit's `--engine-bytes` still hold. A pool of one buffer for
two owners is refused ahead of every stage, as the other words the
configuration's checks refuse are. Under four slots an endpoint
the client sends no fragment ahead of READY; from four on, `k` puts of one
fragment go ahead at once with `k + 1` slots. A put of two fragments or more
toward an owner on `nvme` sends up to 16 ahead until it reads READY, and its
count is at most what the client's other puts leave of half of its slots: 16 of
the unit's 32. With one slot the puts in flight leave one behind another:

| Source slots a client | 1 | 2 | 4 | 6 | 8 | 16 |
| --- | --- | --- | --- | --- | --- | --- |
| `ebs` at a stated rate, 16 puts a client in flight | 9,953 | 19,753 | 34,542 | 35,015 | 34,731 | 34,713 |
| `nvme`, 11 puts a client in flight | not read | 19,993 | 27,490 | 27,492 | 27,492 | 25,201 |

The cells are puts of 4,096 bytes published a second by a planned owner of
1,024 keys under two clients, over 2 s, each fragment behind READY. They come
from the crate's simulated link and device in virtual time, one run a cell,
and state no host's rate.

The program's window is 32 fragments, for its session and for each get: one
more than the 31 fragments of the largest object, so that an owner sends a
whole object ahead of the client's first receipt. Its gets may hold 32
receive buffers for each of the `--slots` at once: 64 here, 1,048,576 bytes
of the ten pages. They come from the receive buffers that `--reserve`
leaves, 424 of the 1,024, so these pools take 13 slots at the most, and a
start with more is refused at load as `Config(Boxes)`, ahead of every stage. A unit
of an owner and its standby holds as many at each of the two: 32 receive
buffers for each of the
`--slots` at each owner, so these pools take 6 slots at the most for a unit of
two owners, 384 of the 424 buffers, and a seventh is refused the same way.
A build
ahead of this window took 16 buffers for each slot and 26 slots from the same
pools: a unit of 14 slots or more needs a larger pool ahead of the new build.
Beside the 600 of `--reserve` the pool of a unit of one owner takes 32 buffers more for each slot, up
to 45 slots with `--pool packet-receive:2040x16384`. The reserve also holds
the port's receive ring and a batch, and the port asks for a ring of the
largest power of two that is at most half the pool's count: 512 below 2,048
buffers, 1,024 from there to 4,095 and 2,048 from 4,096 to 8,191, within the
device's maximum. A pool of 4,096 to 8,191 buffers therefore takes a
`--reserve` of 2056 under `--batch 8` and one of 2,048 to 4,095
takes a `--reserve` of 1032 under `--batch 8`, and a smaller reserve is
refused at the driver's stage, behind every stage of the bring-up, where it
lies below the ring in use plus the batch. A device whose maximum holds the
ring smaller admits a reserve as much smaller.

A short hit whose frames arrive behind the train of a large one waits in the
client's receive ring: its wait is the bytes ahead of it, up to a whole object
for each large hit, over the bytes a second that the client's thread reads.

An owner whose configuration states its volume's rates gives a session more
slots than these pools take
([Under a stated rate](sizing.md#under-a-stated-rate)): 112 for an io2 volume
of 32,000 operations a second or more
on a driver that keeps 192 commands, 96 of them a client's gets. A client
uses what it asks with `--slots`, and each slot it asks takes 32 receive
buffers, whatever the owner offers. So `--slots 80` takes 2,560, which
`--pool packet-receive:3592x16384` holds beside a `--reserve` of 1032, and
not an 81st slot: 58,851,328 bytes of receive buffers where the pools above
hold 16,777,216. Such a start charges more than the `--engine-bytes` of the
unit holds, and 134217728 holds it. A client that keeps `--slots 2` under
such an owner holds 2 requests in flight, whatever the owner's table. Over a
volume of 98,304 slots the session holds 120, 24 of them a client's puts.

Those are the slots of an owner with two clients. The one client of an owner
at that rate gets 144 slots, 128 of them for gets, and reaches them all with
`--slots 144`, which takes 4,608 receive buffers beside a `--reserve` of 2056:
`--pool packet-receive:6664x16384`, 109,182,976 bytes. That start charges more
than 134217728 holds, and `--engine-bytes 268435456` holds it. An owner
with more gives each client gets of its own and holds the others in common for
whichever client asks: each of two clients gets 112 slots, 96 of them for
gets, and each of five clients gets 82, 76 of them for gets, of which 13 are
its own ([What a client reaches](sizing.md#what-a-client-reaches)). A client
has more than its own gets in flight only where it asks for the slots:
`--slots 82` takes 2,624 receive buffers, 42,991,616 bytes.
A client that asks more slots than the owner gives holds the owner's count in
flight, and its receive buffers stay sized by what it asked.

A pool's buffer length is a power of two of at least 4,096 bytes that divides
the page size. A start refuses any other length ahead of its first stage.

## Hugepages

The arena takes ten pages of the `--page` size on `--node`. The native
environment takes more, from the pool of the `--hugepage-dir` mount, and
this page states no figure for it. One device run, whose arena took nine
pages, read 2,112 free 2 MiB pages ahead of a start and 2,101 with the
dataplane up: a drop of eleven on the host. That is one run on one host and no peak. A start
records the drop across its environment's stage as `share` in its `end`
record.

On a host with no guest IOMMU the network device keeps the physical address
of each of these pages. A running client pins each page, and the kernel ends
every pin where the process ends: behind a kill the pages keep their frames
by the host's two settings alone. Such a host runs with two
settings, under which its kernel moves no huge page by itself. A start
refuses the host without them, at exit status 1 and ahead of every stage.
The program writes the refusal on standard error as one line, which starts
`kestrike-client: the start failed: Dma(` and holds
`no IOMMU pins a huge page here`, what stood and the act. A service that
links the hosted client reads the same words in the `cause` of its start's
error, with no `kestrike-client: the start failed: ` ahead of them, and a
caller of the C library reads the number `KESTRIKE_START_STAGE_THREAD` and
no words. The two settings, each with its act:

- the kernel has no contiguous memory: take `numa_cma=` off the kernel's
  command line, add `cma=0` there and boot the host. `CmaTotal` of
  `/proc/meminfo` then reads `0 kB`;
- the kernel offlines no page softly: `vm.enable_soft_offline = 0` in a file
  under `/etc/sysctl.d`, and `sysctl -w vm.enable_soft_offline=0` for the
  boot that runs.

A line that says a setting `gives no reading` shows no open road: the start
did not read the kernel's own file, and the line names the cause. A mount
stands over `/proc/meminfo` or over a file of `/proc/sys/vm`, as a container
that lays a file of its own there makes, or the text is malformed, or the
read failed. Neither act above lifts that refusal. Lift the cause that the
line names, and start the client where the kernel's own file reads.

A start also needs to read whether the host has an IOMMU and whether VFIO runs
without one. Where it cannot, no act on the two settings above helps. The line
then holds `guest_iommu: None`: the start could not list `/sys/class/iommu`,
or a mount stands over it. Or it holds `vfio_no_iommu: None`:
`/sys/module/vfio/parameters/enable_unsafe_noiommu_mode` stands and did not
open, or gave no byte. A caller of the C library reads
`KESTRIKE_START_STAGE_THREAD` here too. Let the client's own user list the
directory and read the file on the host: `ls /sys/class/iommu` and
`cat /sys/module/vfio/parameters/enable_unsafe_noiommu_mode`. An empty or
absent class and an absent parameter are readings and refuse no start by
themselves. Then start the client where both read. The start touched no device.

The environment reads the two once more behind the arena. A reading that fails
only then prints `PinError { step: Posture, code: 0, cause: ... }`, whose cause
names the same two paths, and the C library returns
`KESTRIKE_START_STAGE_ENVIRONMENT`. The act is the same.

"A host whose kernel can move its huge pages" in
`docs/runbooks/failover/RB-bind-volume.md` holds the order for a host that
already stands. A host with a guest IOMMU needs neither setting.

The counts are the host's. They show a start's own pages only while each
pool keeps its size (`nr_hugepages`), holds and allows no surplus page
(`surplus_hugepages` and `nr_overcommit_hugepages` of 0), and no other user
of hugepages takes, returns or reserves a page between the start's first
count and its `check`.

A second hosted client on the host is such a user. A host runs one client
for each shard its service reaches (`docs/agents/hosted-client.md`, under
"One owner a process, and what one owner holds"), and each takes its
arena's pages and its environment's share from the same pools. Where
another client takes or returns its pages between a start's first count and
its `check`, that `check` answers `check:unequal`, and the start ends at 1
where those pages moved a count its rule reads:

| The other client | The start's fact | The host's count at `check` |
| --- | --- | --- |
| comes up behind this start's ready and is up at its release | `the third count is lower than the first less the environment's share` | below the first while the other is up |
| was up at this start's first count and exited ahead of its release | `the third count is above the first`, where the other's pages are more than this start's share | above the first |
| maps its arena while this start maps its own | `the count behind the arena's stage is not the first less the arena's backing pages` | below the first while the other is up |

Each row is the host's count and no page of this start's: a start in any of
them can have come up, served and released every stage. So where a start
ends at 1 or its `check` answers `check:unequal` on a host of several
clients, read `held` in its `end` record and the other units' `READY` and
`END` lines for the span from this start's first count to its `check`.
With `held=none` and another client's start or exit inside that span, the
counts do not show a page of this start's kept: they are the host's, and
the other client moved them. The stop is then not unresolved for the count
alone, and no unit is stopped or started again to change the count. An `end`
record that names a held stage, and a start with no `end` record, are read
as "The stop timeout" says, whatever the other client did.

The counts are a start's own under one order of the host's client units.
They start one behind another, each behind the `READY` of the one before.
They stop in the reverse order. Each unit's `check` runs behind its exit
and ahead of the next unit's stop. The client started last is then stopped
and checked while every earlier one stands between its ready and its
release, where the start's rule takes a client's pages to stand still. Two
units stopped in the order of their starts each end at 1, by the first two
rows, and two whose arena stages run together, as at a boot that starts
them at one moment, can each end at 1 by the third.

## The stop timeout

`TimeoutStopSec` is how long the service manager waits, from the stop's
signal, before it kills the process. It bounds no stop of the program: the
port's stop and the pools' release run under no deadline, `--teardown-ms`
covers the watched steps behind them alone, and a stop that reaches a start
behind its signal guard and ahead of ready first waits out the rest of the
bring-up. `--teardown-ms` and `--recovery-ms` each take 1000 to 86400000,
and a value outside that range is refused with the usage, at 2, ahead of
every lock and record. Each number of the client's words is decimal digits
with no sign and no leading zero, so `07000` and `+7000` are refused the
same way. A unit whose words hold a deadline below 1000, or a number in
another spelling, ends at 2 at its next start until its words are
corrected. Stops of a served client on one
device host took 0.26 to 0.27 s; that reading sizes nothing.

Behind its signal guard a SIGINT or a SIGHUP stops a client as the service
manager's SIGTERM does, each where the client was not started with that
signal ignored, until the client must keep its custody, as the end of this
paragraph says. Ahead of the guard each keeps the action the client was
started with. A client prints nothing at the signal: its next line is its
`END` line, behind the release, and a stop ahead of ready first waits out
the bring-up. SIGQUIT, the terminal's quit key, keeps its default action
until then as well: it ends the client where it stands, with the device
in use and no `end` record. A client that must keep its custody sets SIGINT,
SIGHUP and SIGQUIT ignored ahead of its park: a client asked to contain, by
its port behind a stop the device does not prove or by a watchdog whose
deadline passed, sets them ahead of its write of the native log, which the
next paragraph names, and a client that holds behind its release with its
network function in reach sets them ahead of its attempt at its `end` record.

A client parks, in place of exiting, where its custody of the device may not
end. The parked process is that custody and does not exit by itself. The
service manager ends it with no operator act where the park stands inside a
stop that the service manager started, at the stop timeout, and where it
stands ahead of `READY=1`, at the unit's start timeout and then its stop
timeout. The unit above states no start timeout and takes the service
manager's default; under a start timeout of `infinity` the service manager
ends a park ahead of `READY=1` only behind a stop of the unit, at the stop
timeout. A served client also stops by itself, behind the word `loaded-stop`
and behind a listener that failed: the service manager runs no stop job for
that stop, so no stop timeout ends a park inside it. A stop or a restart of
the unit ends a park while serving, and one inside the client's own stop, the
same way. None of these
contains the device. A client asked to contain first writes the native log
of its environment's initialization, the drivers' probe report, on the error
stream, as a best effort of at most two seconds: the journal can hold that
log whole, in part or not at all, one line of it can stand behind the park's
lines or inside them, and the park follows in each case. As it parks, the client makes at most one attempt at a
line that ends `custody stays held until the host is contained`, so a
journal without that line shows nothing, and a client that a quit did not
end need not have parked yet. The same attempt writes a second
line:
`kestrike: SIGKILL, another fatal signal or a unit's stop timeout ends this custody, and none of them proves the device contained`.
A parked client ignores SIGINT, SIGHUP and SIGQUIT, so the terminal's interrupt, hangup and
quit end no park, and neither does SIGTERM, which its guard holds.

This warning is of the end that the decision of 2027-01-02 names, "A hosted start whose native
initialization was entered and failed ends contained, whatever its network function reads".
This warning applies when the hosted start claimed its function, entered native initialization,
and its environment stage failed without handing back an environment. The probe ran or may have
run; no port of this start shows control and no subsequent reset was read back. A missing probe
line, even in a nonempty log, is not proof that the probe did not run. The native call may itself
have failed, or it may have succeeded before the timers or core check failed.
NOT KEPT for this end: an environment-stage refusal does not establish that the process may
safely end. On the quiet pair of readings the guide (`docs/agents/hosted-client.md`) promises the
ordinary refusal. At this end the changed linked Rust start returns
`StartError::Contained { held }`; the C call returns `KESTRIKE_START_CONTAINED` (4) and writes the
completed stages and no usable token. This is a return, but not the promised refusal on those
readings. Where the earlier check failed, containment was required already. Both the refusal and
safe leave to end remain owed; neither promise is withdrawn. If this end cannot be ruled out,
keep the process and its remaining memory alive until the host or the device is confirmed
contained from outside. The return is not that confirmation.
Through the C interface the environment stage's number is 202. At this end the ordinary refusal
is promised on the quiet pair of readings. When the affected earlier library checked the
function, it returned this stage's number only if a valid command-register read showed bus
mastering off and Transactions Pending then read clear. It could also return the number without
either stop reading: the native call had failed, no page hold had been refused in that call, and
the nonempty captured log lacked a probe line for the claimed function. An empty log did not
select that path. On the unchecked path the number established neither non-entry into native
initialization nor the readings stated above.
As the decision of 2026-12-26, amended 2026-12-29, records, an owner's ENA on a host without an
IOMMU kept writing the owner's memory after its bus-master clear read back, until its own reset.
No device run recorded by this project shows those writes at a hosted client's failed environment
stage with no environment returned; that history rests on the code and a scripted card.
The changed `kestrike-client` program does not exit at this end: its starter attempts the `end`
record unless it unwinds before the attempt, and parks whether or not a record was published. The
park makes at most one best-effort attempt at its two lines; neither line need appear. At this
end this library's stop check writes nothing to the function. It attempts one read of the command
register and, if that read shows bus mastering off, waits for Transactions Pending to read clear.
The boot mark and the mappings' directory lock stay, even behind a completed release. The
paragraph beginning "A start that its registration or its port's attach refuses" describes a live
environment. Its held `PortStop` and mapped arena do not describe this end. Here a published
`end` record names the environment stage as refused; that record does not clear the host. The
stop is unresolved. Leave a running process as it is. Follow "A client's stop is unresolved where
it parked" and the reads and escalation of RB-bind-volume step 3. A refusal before entry into
native initialization is unchanged.

A start that its registration or its port's attach refuses, or whose
environment a refused page hold left live and not ready, has its network
function shown stopped, and then reset through its port with the reset read
back, ahead of everything its release gives back. A clear of bus mastering
alone returns no such start. Where
that stop or that reset is not shown, and so where the function has no port
in the start's environment, also where it reads quiet, the start parks with its arena mapped and its
registration standing where one was made, and its `end` record names
`PortStop` as held where the record was published: the reading of the two
records below then refuses a later start in that state directory until the
record is removed. That start ends held, and the host then wants a reboot by
a platform reset: the process stays until the host or the device is
confirmed contained from outside.

A client's stop is unresolved where it parked, where its process is gone
with neither an `END` line of its run nor a refusal ahead of its first stage
in that boot's journal, where its `END` line or its `end` record names a
held stage, and where it stays alive behind a stop. Then leave a process
that still runs as it is, stop and restart no unit, start no hosted client
on the host (`serve`, `start-fail` or a service that links the library;
`check` starts none), and run no bind and no release. This page clears
nothing. For a bind and a release the rule of
`docs/runbooks/failover/RB-bind-volume.md` decides, in its Entry conditions,
and it is wider than the list above: there every hosted client that ran on
the present boot leaves its stop unresolved, a start refused for its words
or its mappings and one that ended by its own exit with nothing held among
them. Its step 3 has the reads and the escalation for the host's
containment, and the owner of that escalation lifts the bar.

One reading of the two records refuses a start. A `serve` or a `start-fail`
whose state directory holds a whole `end` record that names a held stage
is refused under its locks, at status 1, with one line that names the
record's `run` and the stage. It removes nothing of the records: `end`,
`ready` and their staged files `end.tmp` and `ready.tmp` stand, whichever
boot wrote them, so no start removes an `end` record that it reads as
whole with a held stage. The owner of that escalation removes the `end`
record and, with it, the `ready` record of the same run, once the host is
contained, and a start begins in that directory only then. A `ready`
record left alone is itself read as an unresolved stop. A start whose
read of the `end` entry fails for another cause than the entry's absence,
as it does over an entry that is a symbolic link, cannot tell whether that
record names a held stage. It is refused the same way, with one line that
holds the read's error, and removes nothing; a start begins in that
directory once the record reads or is gone. No other reading
of the two records refuses a start, so the rest of the list is the
operator's to hold. The records are not all a start reads there: a kill of
a served client, the one at the unit's stop timeout among them, also leaves that
client's mark of the boot in the directory of `--mappings`, and the mark
refuses each start over that mappings' directory until the reboot, with
the line of `cell-unstopped` that "The day's lines" has. So a start goes
on over a `ready` record with no `end` record, which every kill of a
served client leaves, only where no mark of the boot stands in its
mappings' directory, and over an `end` record that reads as none the same
way. It sweeps a whole staged `end.tmp`, whatever
its `held` reads. It reads no journal and no other client's directory,
and a service that links the library has no state directory.

## The directories

`--state`, the directory of `--mappings` and every directory above them are
root's or the unit's user's and writable by them alone. Each stands on one of
these file system types, by the `f_type` that `fstatfs` reports, and so does
the `mappings` file itself, which a start (`serve`, `start-fail`) judges by
its own file system under the lock of its directory:

| File system | `f_type` |
| --- | --- |
| tmpfs | `0x1021994` |
| ext2, ext3, ext4 | `0xef53` |
| XFS | `0x58465342` |
| Btrfs | `0x9123683e` |
| F2FS | `0xf2f52010` |
| bcachefs | `0xca451a4e` |
| overlayfs | `0x794c7630` |

A refusal names the entry and the check it failed, with the owner, the mode
or the `f_type` the step read. The table is that check alone: the records
are also staged in a file with no name, so the state directory's file system
takes `O_TMPFILE`, with procfs mounted at `/proc`. A start also writes in the
directory of `--mappings`: it lays its mark of the boot there as a file with
no name that it links, and lifts it by a rename and a removal. So that
directory's file system takes `O_TMPFILE` as well, and the unit's mount
namespace lets the start create, link, rename and remove an entry there.

Put neither `--state` nor the directory of `--mappings` back from a copy
while the boot runs in which one of their processes ended, since a copy
from ahead of that process's start holds no mark of the boot and the next
start is admitted, and behind a restore of either reboot the host ahead of
the first start.

A step works in the directory that check judged and holds it open from the
check on. `serve`, `start-fail` and `check` take their lock in that
directory, and refuse a path that leads to another directory once they hold
the lock, as after a rename of the directory, a change of a link on its
path or a mount placed on the path. The line names the path and the device
and inode of both directories, or both mounts where the path leads to the
same directory through another mount.
The step removes and reads none of its records and gives the lock back. A
start that already held the mappings' lock has run that lock's sweep of the
bind's staging names in the mappings' directory, as every start does. `stop`
takes no lock: it reads the records of the directory it checked.

## The day's lines

`READY`, `END` and `RESULT` go to standard output. Lines that open with
`kestrike-client:` or `kestrike:` go to the error stream. A start writes its
last lines as a best effort, so its exit status and its records hold the
verdict. The table holds the common lines of a start that reached its first
count and of `check`, and it is no full list. The head comment of
`kestrike-client.rs` states the rule of `stop` and of a start refused ahead
of its first count. A line that ends
`see RB-bind-volume step 3` goes to that step's item on a kept staging
entry, behind the rule of "The stop timeout": an unresolved stop stands
ahead of that item's restart. A line of `check` that names a `run` speaks of
that run alone: hold it against the `READY` or `END` line of the start you
ran.

| Line | What it asks |
| --- | --- |
| `READY ... run=<id>` | Nothing. `run` is this start's identity: keep it. |
| `END ... run=<id> ... ok=true` | Read the unit's exit status. `ok=true` states the start's and the release's facts. The status is 0 only where the `end` record's publication was confirmed as well and the start's mark of the boot was lifted. With status 1 the record may be absent or may stand unconfirmed, and a line `the end record: <error>`, where it went out, says why; or the record stands and the mark was not lifted, which the row of `the mark of the boot was not lifted` below has. |
| `END ... ok=false`, behind `the start ended otherwise than at 0: <fact>` | Read the fact. Where the lines name a release that held, the stop is unresolved (see "The stop timeout"). Run `check` once the process has exited. |
| `check: ok: the end record names run=<id> word=<word> ok=<bool> ...` | `check` judged the record that stands, with the host's count in the third count's place, and exits 0 for either answer once `RESULT` went out. Hold `run` against the `READY` or `END` line of the start you ran. With another `run`, or with no such line to hold it against, the answer says nothing of your start: read the lines that start printed. `ok=false (<fact>)` is the record's own verdict, which the start's exit status keeps. The answer is about pages and does not show the device contained. |
| `check:record: no end record stands, and the ready record names run=<id>` | No `end` record stands for that run, and the records do not say why. Read the unit's journal. The stop is unresolved unless the journal holds that run's `END` line with no held stage. |
| `check:record: no end record and no ready record stand` | No record stands, and that does not say why: a start that is refused behind its removal of the records, as one refused for its mappings is, has removed an earlier start's. A whole `end` record that names a held stage, an `end` entry whose read failed, a mark of the boot that refuses the start under its locks, a listing of the mappings' directory that fails in the same read and an entry of that directory that the same read could not read are the exceptions: each refuses the start ahead of the removal, and the records stand. Read the lines of the start you ran. Where its process is gone with neither an `END` line nor a refusal, its stop is unresolved. |
| `check:record: the end record ...`, `check:record: no end record stands, and the ready record is ...` | The entry is no record the program wrote, or it could not be read, and the line names the rule it fails or the read's error. Leave the entry for whoever reads the fault, and read the journal of the start you ran. A start is refused over an `end` entry it could not read and leaves it; it goes on to its removal over one that is no record the program wrote. |
| `check:running ...` | Another process holds the state directory's lock, and the line does not say which: a start that has not exited holds it, a parked one among them, and so does another `check` at that moment. Where the state directory is also the directory `kestrike-bind` wrote, a bind or a release of that directory holds the same lock while it runs, and so does any other program that locks the directory. Run one `check` at a time. Stop no unit to free the lock (see "The stop timeout"). |
| `check:state: --state: <path> <check>` | Correct what the line names: the entry's owner, its mode, its file system or the path itself. |
| `the state directory <state> and the mappings' directory <directory> are one directory on two mounts ...` | `--state` and the directory of `--mappings` reach one directory through two mounts, as a bind mount of the directory gives. The start took no lock and removed no record. Give both words paths that reach the directory through one mount: `findmnt -T <path>` prints the mount each path leads through. |
| `... <path> came to lead to another directory between this step's walk of the path and its lock ...`, from a start or behind `check:state: --state:` | The directory was renamed, or a link on its path changed its target, while the step ran. The step locked the directory it had checked, found another at the path, removed and read none of its records and gave the lock back. The line names both directories by device and inode. Where a mount came to stand on the path and shows the same directory, the line names the inode once with both mount IDs, and `findmnt -T <path>` prints the mount the path leads through now. Before the step runs again, read which directory the path leads to (`stat -L <path>` prints its device and inode) and hold it against the directory this client's records stand in: a step that runs again works in the directory the path names then. |
| ``the start failed: the host: its instance and boot identities could not be read as `kestrike-bind` reads them ...`` | The start could not read the two IDs the way the bind stamps them: one of the two files named under "The unit" is unreadable or stands under a mount, or the mount table is unreadable or fails its check. A table whose records all read can fail the check: it asks each mount ID once, no cycle of parents, each mount point at or below its parent's, at most one parent that the table leaves out, and a root mount the reading can verify. Read the unit's mount namespace. The mappings and the state directory are not at fault. |
| ``check:state: --state: taking the lock `bind.lock`: <error>`` | Do not remove, replace or give away the lock file. Step 3's Deviation of the bind runbook has the reads of a lock. |
| `check:state: --state: this thread's user: ...`, `... the rule of owner: ...` | The step could not read the host. No entry of the state directory is at fault. |
| `check:count ...` | The host's counts could not be read. The line's tail says what was read of the records. Where the tail begins `the end record names run=`, read `held` in that record as well. |
| `check:first ...`, `check:unequal ...` | Read the fact the line names. Each stands ahead of `check:release`, so read `held` in the `end` record as well. On a host that runs another hosted client, read "Hugepages" for `check:unequal`. |
| `check:release ... the release held at <stage>` | The release did not run to its end: the stop is unresolved (see "The stop timeout"). |
| `check:start ...` | The start did not meet its rule with the host's count as its third count. Read the fact the line names. |
| `the state directory: its end record names run=<id>, whose release held at <stage>: that stop is unresolved ...` | The start was refused under its locks, at status 1, and removed no record: the `end` record of that run names a held stage, so its stop is unresolved (see "The stop timeout"), whichever boot wrote the record. Start no client again and leave both records where they are: the owner of the escalation of the bind runbook's step 3 removes the `end` record and, with it, the `ready` record of the same run, once the host is contained. A `ready` record left alone is itself read as an unresolved stop. `check` judges the same record. |
| `the state directory: the end record could not be read: <error>: this start removes nothing ...` | The start was refused under its locks, at status 1, and removed no record: its read of the `end` entry failed for another cause than the entry's absence, as it does over an entry that is a symbolic link, so the start could not tell whether that record names a held stage. The line holds the read's error. Leave both records where they are for whoever reads the fault. A start begins in that directory once the record reads or is gone; where it reads and names a held stage, the row above holds. `check` answers `check:record: the end record could not be read: ...` over the same entry. |
| `--key-file: Ring(Unknown { principal: <p> }): the file holds a line of principal <p>, and --principal names <q>` | The key file is another principal's, or `--principal` is wrong. Give the file and the number of one principal. |
| `the start failed: --shard 0 is no shard number: Config(Slots)` | Shard numbers begin at 1. Give the owner's shard to `--shard`. |
| `the start failed: the mappings: <file>: the file was written on another instance ...` | The file records another instance than this host. Check that `--mappings` names the file this host's bind wrote. |
| `the start failed: the mappings: <file>: the boot identity the record names differs from the one this host reads now ...` | The boot identity in the file is another text than the one this host reads now, as a reboot behind the bind leaves it. The start compares the two texts and does not tell which boot came first. The line clears no release and no bind. Read the Entry conditions of `docs/runbooks/failover/RB-bind-volume.md`: they say when this host may take either, and they count a start refused for its mappings among the boot's hosted client starts. |
| `the mappings' directory: cell-unstopped ...; reboot the host before the next start` | The mark of the boot refused the start under its locks: an earlier start over this mappings' directory kept memory its network device may still reach in this boot, or the mark holds no boot's ID, or the host's boot ID is malformed or does not read while a mark stands. The start removed no record, read no count and called no stage. Start no hosted client on the host, over this directory or another, and run no bind and no release, as "The stop timeout" has it for an unresolved stop: the program itself refuses only the starts that name this mappings' directory. Do not remove the file to pass it: no word of the program lifts the mark. Step 3's Deviation of the bind runbook has the reads of a parked client and the escalation for the host's containment. A start in the next boot removes a mark that holds this boot's ID at the name `cell-unstopped`. One that the line names at `cell-unstopped.<pid>.aside` is stale in the next boot: it gives no refusal of its own there, and no start removes it; while it stands, a start whose process ID is that `<pid>` can take no entry aside, so its removal of another boot's mark and its lift are refused. A mark that holds no boot's ID refuses every start, at either name, until it is removed behind the reboot. |
| `the mark of the boot was not lifted from the mappings' directory: ...; reboot the host before the next start`, and `the start failed: ... cell-unstopped ...` | The first: the start released, and its mark could not be lifted, so the start ended at 1. Its `end` record holds no word of the mark, so `stop` and `check` answer from that record as they do behind a lifted mark. The mark can stand at its name or at the name `cell-unstopped.<pid>.aside`, and at either it refuses the next start over that directory in this boot. The second: the start's polling thread was refused at the mark and the start took nothing: it could not lay its mark, its own read of the mark refused as the row above has it, it could not list the mappings' directory, the fault that the row of `the mappings' directory: cell-unstopped: listing: <error>` below has, or it could not read an entry there as the directory's own regular file, the fault that the row of `the mappings' directory: cell-unstopped: read: <error>` below has. Each of those rows speaks of a start that removed no record and read no count; the thread's refusal stands behind the removal of the earlier run's records and the first count. Read what the line names in the mappings' directory. A lay that failed behind its link removes the mark it linked, except behind a look that found the entry at the mark's name on another mount, where it removes nothing; where the mark it linked stands, as where that removal failed too, it refuses the next start over that directory in this boot. Hold the first as the row above has it. |
| `the mappings' directory: cell-unstopped: listing: <error>` | The start was refused under its locks, at status 1, and removed no record, read no count and called no stage: it could not list its mappings' directory, which it does to find a mark that a removal set aside. The line holds the listing's error and names no reboot: the listing was not made, so it shows neither a mark nor that none stands. A directory whose mode keeps its read from the unit's user is refused at the lock, by another line, so this one is a fault behind the lock, as a limit on the process's open files is. The next start does not meet the line again once the fault has passed. |
| `the mappings' directory: cell-unstopped: read: <error>`, `the mappings' directory: cell-unstopped.<pid>.aside: read: <error>` | The start was refused under its locks, at status 1, and removed no record, read no count and called no stage: the entry that the line names in its mappings' directory, at which a mark of the boot can stand, did not read as the directory's own regular file. That is the entry at the mark's name or one at a name of the form a removal takes the mark aside to; the start reads that form in any ASCII case, and the line gives the name as the directory lists it. The line holds the read's error: the entry is no regular file or does not read, it stands on another mount than its directory, as a file mounted over the name does, the kernel gives no mount ID for it or for the directory, or the mount of either does not read. Where the mounts differ, the line holds both mount IDs. The line names no reboot: the read gave the start no bytes to judge, so it shows neither a mark of this boot nor that none stands. The row of `the mappings' directory: cell-unstopped ...; reboot the host before the next start` has another refusal, which stands behind a read of the entry: a mark of this boot, a mark that holds no boot's ID, and any mark while the host's boot ID is malformed or does not read. A later start that reads the entry judges it by the boot ID it holds, as that row has it. The refusal left the entry as it stood. Leave it so for whoever reads the fault: under a file mounted over the name stands the directory's own entry, which the start did not read and which can be a mark of this boot. Such a mount can stand in the unit's mount namespace alone, and a mount listing made in another mount namespace, as from an operator's shell, does not show it. |
| Lines of `stop` | `stop` attempts the words behind `--` ahead of every line it writes, so its refusal does not show that no stop was sent. Two calls attempt no stop. Words the program refuses end at 2 with the usage. `--version` or `-V` ahead of `--` prints the build's revision and formats and ends at that answer's status: 0 where the text went out and the build recorded its revision, 1 otherwise. Read the unit's state, and send no second stop while the first one's outcome is unresolved. |
| `kestrike: ... custody stays held until the host is contained` | The client parked and keeps custody. Neither reason that line can give, a network function that may still reach memory or a stop that stayed unproven or passed its deadline, shows that the device failed to prove its stop. See "The stop timeout". |

`kestrike-client --version` prints the frame version that the program reads
and writes, in its line `family=Frame reads=<low>-<high> writes=<low>-<high>`,
and the client and an owner whose build reads and writes another frame
version take no frame of each other.

## Requests across an owner's restart

A client's requests meet each restart of its owner. The hosted client's
guide states the rules (`docs/agents/hosted-client.md`, "Sessions and
recovery"). Three of them shape a caller that reads at a low rate:

- **Set a deadline on each get.** A get sent to an owner that is away draws
  no answer. It ends `Failed` with status 19 once its resends are spent,
  693 ms behind its first send under this program's fetch values, or
  `Expired` at its deadline where that comes first. A client that has had no
  session since its start sends nothing: its request ends `OwnerUnavailable`.
  The deadline is the one
  bound the caller sets on that wait, and `--limit-ms` sets it for a request
  word.
- **`Busy` and `Unknown` say nothing of the owner.** `Busy` refuses a submit
  while the client's table has no free entry, as when gets that wait on an
  absent owner hold every entry, and it starts no request. `Unknown` ends a
  put of which a frame may have reached the owner: the put may have
  published, and the client sends it no second time. A caller that still
  wants the change submits it as a new write, in order with the key's other
  writers. The program's word `put` is such a caller, and the one writer of
  its keys: behind an attempt that ended otherwise than `Published`,
  `Stopped` or `Contained` it rests 5 ms and submits the same key, version
  and bytes again. It also puts again behind an attempt that ended
  `Published` and whose two reads of the deciding endpoint's row differ,
  since a session that came between them need not have published the put.
  It ends at the first attempt that ends `Published` with the same session
  at both of its reads, at an attempt that ends `Stopped` or `Contained`,
  at a submit that the table refuses for another cause than `Busy`, or
  where `--limit-ms` leaves no time for a further one, and its reply
  states the count of its attempts.
- **The first request behind a pause can fail while the owner serves.** A
  client with no request in flight sends no probe, and a unit of one owner
  opens a session
  again only behind a request of its own that drew no answer or found no
  session (`crates/kestrike/src/net/driver/policy.rs`); a unit of two owners
  also opens one behind the leaving of the owner that served, toward its
  other owner. Where the owner
  restarted during the pause, the first get behind it goes out on a session
  the owner no longer holds and ends as the first item states, however long
  the owner has served again. A get in flight when the new session arrives
  ends `Failed` with status 20. The caller reads each as a miss and submits
  again.

What a caller can count on from an INVALIDATE that the owner acknowledged:

- **`0..=high` keeps every version up to `high` out,** through a crash, a
  restart and a takeover. A caller who sends `v..=v` behind the PUT of `v`
  can read version `v-1` behind a cut while that PUT's block rested; to keep
  every earlier version out through a crash it sends `0..=high`.
- **An interval keeps out every version it names, and it can keep out
  more.** One interval of a key keeps out version 0 of that key as well. A
  coverage page holds 4 intervals of one key: a fifth that neither meets nor
  touches the four makes the page hold one interval from their lowest
  version to their highest, which keeps out the versions between them too.
  A coverage page is written saturated where one more entry would take it past
  its largest size, or where the store refuses it for its size. Just that size does not
  by itself saturate a page: an unsaturated page of it still takes PUTs of the keys
  that no INVALIDATE named.
  A saturated page holds for every key on it, those keys among them: from then on
  the owner takes no PUT of any of
  them, and from its next restart or a standby's takeover on each of them
  reads missing. Until then an object of a key that no INVALIDATE named can
  still be served
  ([Invalidated keys](sizing.md#invalidated-keys)).
- **So a PUT of a version that no INVALIDATE named can be refused,** for the
  shard's life: it ends `Failed` with status 30, and with status 27 where the
  owner knows the page saturated when the PUT begins
  (`docs/agents/hosted-client.md`, "Status and endpoint"). The same version
  sent again is refused again. A version above every interval that was sent
  for its key meets that refusal on a saturated page alone.
