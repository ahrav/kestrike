# RB-bind-volume: bind a volume's controller to vfio-pci

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 193 |
| Status | DRAFT |
| Outcome | The volume's NVMe controller is on `vfio-pci`, the mappings file of `{bind_state_dir}` records it, and no process held the volume's namespace open when the controller left the kernel's `nvme` driver. |
| Applies to / excludes | A bind of a volume of kind `ebs` by `kestrike-bind --volume`, alone or with an ENI, on any host on which the volume's controller reports the PCI pair `1d0f:8061`, a hardware lane's host included. Under kind `ebs` the tool binds a controller of the EBS model on that pair and on no other, and refuses one on another pair with `identity: kind-pci`, whose item in step 3's Deviation gives the stop: a virtualized instance showed `1d0f:8061`, and one bare-metal instance showed `1d0f:0065` on its data volume and `1d0f:0061` on its root volume. The entry conditions read that pair ahead of the stop of every service that opens the volume's namespace. The command of step 3 carries neither `--kind` nor `--serial`, and the tool binds under kind `ebs` where `--kind` is absent (`DeviceRequest::stated` in `bind/kind.rs`). A bind of an instance's NVMe disk, kind `nvme`, takes both options and has a section of its own, [The bind of an instance's NVMe disk](#the-bind-of-an-instances-nvme-disk), apart from step 3. Excludes a bind of kind `hdd`, which takes those options, the ENI's own conditions, which `kestrike-bind --help` prints, beyond the act that step 3's Deviation gives for each of the ENI's refusals and the section on an ENI that the image's network service configures, and a release, whose procedure this runbook does not hold. The release of a host's build change across a mappings format step is item 6 of [RB-wave](RB-wave.md) step 9, made under the conditions of step 3's Rollback. One item of step 3's Deviation, the item on a kept staging entry, applies beyond a bind: it serves a line that ends `see RB-bind-volume step 3`, which `kestrike-bind` prints for a bind and for a release and which `kestrike-soak` and `kestrike-client` print as well. For a release, a `kestrike-soak` run, a client and a bind that this runbook excludes, that item holds its command alone, and none of step 1, step 2 or the bind of this runbook. Step 1's read of the volume's type and its Multi-Attach setting serves a bind of kind `hdd` of an EBS volume as well, with that kind's own line, and beside the stop that follows no other part of this runbook serves that bind. A custody notice that an owner printed behind a refused attach takes step 4's stop under each kind, `ebs`, `nvme` and `hdd`: leave the process and the bind as they are, run no release and escalate to `{escalation_owner}` with the owner's lines. Under `nvme` and `hdd` step 4 gives that stop alone, and no bind and no release of this runbook. Step U1 applies ahead of an upgrade of the binaries and holds no bind. The section The bind at boot serves a bind of each kind that the unit `crates/kestrike/kestrike-bind.service` makes again behind a reboot, by `kestrike-bind --earlier-boot`: it states the unit's install, its read-back, its ends and its removal, and it sends a line of a bind of kind `ebs` to step 3's Deviation; for a unit of kind `nvme` or `hdd` that ends `failed` it gives the escalation and no read or act of steps 1 to 3. The section A hold that RB-hold-device routed here serves a restart of the owner that holds behind a mappings record of another boot or instance or behind a controller off `vfio-pci`: for each it holds reads and an escalation, and it runs no bind and no release. |
| Entry conditions | Each line of [the entry conditions](#the-entry-conditions) holds: each read of that list whose line states a print printed it, and no read of a hosted client bars. A record that an earlier build published under a staging name is moved by [step U1](#step-u1-move-an-earlier-builds-record-before-an-upgraded-process-first-takes-the-directorys-lock) before an upgraded process first takes the directory's owner lock. |
| Global abort | Step 2 prints a line behind its two headings. Step 2's script exits with another status than 0. A process that opens the namespace starts, or is started, between step 2 and the return of step 3. A stop of a hosted client reads unresolved on the present boot of `{bind_host}`, by the Entry conditions' rule, or the client use of the host since the boot began cannot be established, at any step. |
| Required access | Root on `{bind_host}` with every capability, in the host's PID namespace and user namespace, and with the host's own `/proc` and `/sys`: the mount table of the shell names `/proc` once and as procfs with no `hidepid`, names `/sys` once and as sysfs, and names no mount at or inside a process's directory or the `block`, `class` or `devices` tree of `/sys` (steps 1 to 4). The script of step 2 tests `CAP_SYS_PTRACE` and one of `CAP_SYS_ADMIN` and `CAP_CHECKPOINT_RESTORE`, and any other capability the kernel asks for shows as an error line of a scan; `{wc_manifest}` (steps 1 and 3), the checkout `{bind_checkout}` (step 2), `{bind_state_dir}` (steps 3, 4 and U1), each other owner's `{other_state_dir}` (steps 3 and 4) and the units `{lock_units}` (step U1); the owner's error stream or its unit's journal, through the owner's operator (step 4); `{ec2_read_role}`, for step 1's read of the volume's type and its Multi-Attach setting: through the profile `{ec2_read_profile}` for the read's first form, which runs where the operator holds that profile, and without that profile for its second form, which runs where the operator holds the role and not that profile. |
| Decision authority | `{oncall}` |
| Highest effect and overlays | IRREVERSIBLE (step 3, where a process holds the namespace open and the tool's check and its count both miss it: what that process loses does not return; and where a process that holds the namespace open stores to it through a mapping while the tool's count sets the block size: the kernel can drop that store with no error, whatever the tool then answers); step 3 is otherwise REVERSIBLE by a release, which is made only while the Entry conditions' rule still admits one: a hosted client that runs on `{bind_host}` behind the bind bars every release on that boot, and a release of a record of an earlier boot restores no device: it clears the record only where each device the record names stands on its kernel driver or, for a release with `--detached`, the recorded controller has left the host; step U1 REVERSIBLE; steps 1 and 2 READ-ONLY; step 4 reads, and makes at most one release, by step 3's Rollback |
| Execution ownership | `{oncall}` executes, and makes step 2's read right before step 3. |
| Verification | Step 2's last read, made right before the bind, printed no line behind its two headings, which hold step 1's device lines, and exited 0; the tool printed `bound` and exited 0; the read of the record and its devices, `kestrike-inspect bind-record`, printed the lines of step 3's Expected invariant, each `driver:` line ending in `/vfio-pci`. |
| Escalation | `{escalation_owner}` |
| Entry points | A planned action: a bind of a volume. A planned action behind that bind, the owner's attach of the bound volume: every refusal of an owner's attach that is known behind a bind of `{bind_state_dir}`, whatever that bind printed, opens step 4 for its reads and its escalation, and that step makes a release only behind a bind that printed `bound` and exited 0, with step 3's verification. A hold that [RB-hold-device step D2](RB-hold-device.md#step-d2-watch-the-hold-end) routed here, a restart of the owner that holds on every rerun behind a mappings record of another boot or instance or behind a controller off `vfio-pci`, as that step's read confirmed: it opens the section A hold that RB-hold-device routed here, which holds reads and an escalation and runs no bind and no release, and to whose reads step 4 refers the two refusals. A line that ends `see RB-bind-volume step 3`, printed by `kestrike-bind` for a bind or a release, by `kestrike-soak` or by `kestrike-client`: it opens the item on a kept staging entry in step 3's Deviation, which asks a release, a `kestrike-soak` run and a client for no other step of this runbook. A planned action: an upgrade of the binaries over a state directory that holds an earlier build's record under a staging name, which opens step U1 alone. A planned action: the install or the removal of the unit `kestrike-bind.service`. That unit in a state other than `active` behind a boot of `{bind_host}`, as `failed`, or `inactive` where the tool made no run, which the deployment's monitoring reports, or a run of that unit that the monitoring reports whatever state the unit reads (the install's item 6). Each of the three opens the section The bind at boot. A refusal of an owner, of `kestrike-client` or of `kestrike-soak` whose line holds `no IOMMU pins a huge page here`, or the install of a build that refuses so on a host with no guest IOMMU: it opens the section A host whose kernel can move its huge pages. |
| Evidence | Step 1's read of the volume as run, with its line, step 1's controller and namespace, the Entry conditions' reads of a hosted client as run, with their output and time, a `kestrike-client` process kept by its line with no argument, its executable and its verb, a line with its arguments kept up to its `--` and the journal read kept by the time, the unit and the kind of each line that bars, as the Entry conditions state, the operator's account of the client use of the host since the boot began, the Entry conditions' read of the controller's pair as run, with its output, each read of step 2 with its time, output and exit status, the tool's output and exit status, for a hand-back by step 1's Rollback each service, each volume's ID beside its block's lines, each other owner's operator's agreement with its time and the time of the report that discharged it, for an owner's refused attach what step 4's Evidence names, and for a hold that RB-hold-device routed here the reads that its section names, each with its time, and its escalation, in `{evidence_store}`. |

## The precondition

Ahead of a bind, 0 processes hold the volume's namespace open. The operator establishes that, by stopping what
uses the volume, and shows it, by step 2's read. The tool's own check is a second guard and no proof: it can
answer that the namespace is unused while a process holds it. Behind the check the tool has the kernel count
the namespace's open files and refuses where one stands. That count judges one instant: a process that opens
the namespace afresh in the tool's last calls is not counted. It does not read the namespace's two character
devices, and a set of the block size by another process in that instant hides an open file from it. Nor is the
count free for a holder it finds: its
set of the block size can drop a store that holder makes meanwhile ([What the count costs a holder](#what-the-count-costs-a-holder)).

## What the code does

A bind of a volume checks the volume twice (`Binder::bind` in `bind/binder.rs`). Each check
(`Host::check_unused` in `bind/identity.rs`) refuses a namespace that is mounted, a swap area, held by another
block device or used by one of the kernel-side users that function lists. It then reads the processes:

- the descriptor table of every thread of every process (`Host::opened_through` in `bind/walk.rs`). A descriptor
  counts when it is open on the namespace's block device, on one of its partitions, or on the character device of
  the controller or of the namespace, each by its device number;
- the files registered with each io_uring instance that some task holds as a descriptor
  (`Host::registered_through` in `bind/rings.rs`). A registered file counts by the last part of its name.

Each check ends with an exclusive open of the namespace. The tool keeps the first check's open while it takes
its device locks and writes its record, and closes it as the second check begins (`Binder::move_recorded`).
Through the second check's readings, each check it makes again and each wait between them, the tool holds no
open of the namespace: its owner lock, the controller's device lock and its record stand, and nothing keeps out
a mount, a swap area or an exclusive open. One that comes in there and still stands is found by the second
check, which reads the mount table, the swap areas and the holders afresh in each check it makes and whose own
exclusive open the kernel refuses beside it. From the second check's open until the controller has left `nvme`
the tool holds an exclusive open of the namespace, but for one instant: the count, below, closes the check's
open and takes the exclusive open again. While it stands, an exclusive open keeps out a later mount, swap area
or exclusive open. It does not keep out a plain open. In the instant between the two, nothing keeps out a
mount, a swap area or an exclusive open.

Once the second check has answered, the tool has the kernel count the namespace's open files (`recount` in
`bind/count.rs`, which `Binder::move_recorded` in `bind/binder.rs` calls). The kernel counts the open files of
the namespace's block device and of its partitions on the device, and sets the device's soft block size at an
open that finds that count at 0, and at no other open. The tool sets another size through its exclusive open
(512 bytes on a volume of 512-byte blocks), reads that size back through a second open, closes both, takes the
exclusive open again and reads the size. The size a first open sets shows that no open file stood at that open,
unless a process opened the namespace afresh, or another process set that size, in the instant between the two
exclusive opens (below).
The size the tool had set shows that one did: the tool sets the size it found again, refuses with
`Identity(OpenFile(...))` and writes no driver attribute. An open file counts wherever its references stand: in a
descriptor table, in a table the kernel copied for a task the host has yet to enter, among a ring's registered
files, in a socket's queue or in a mapping. The set of the size takes `CAP_SYS_ADMIN`, and it makes the kernel
write the device's dirty pages back and drop its page cache, once at the set and once more where the tool sets
the size it found again. A process that holds the namespace open through a set can lose a store to it
([What the count costs a holder](#what-the-count-costs-a-holder)).

A mount, a swap area or an exclusive open that came in the count's instant without an exclusive open and still
stands at the second one refuses the bind: the kernel refuses the tool's second exclusive open, and the tool
answers `Identity(InUse(...))` and writes no driver attribute. It holds no open of the device then and sets no
size again: where another open file stood beside that use, the device can keep the size the tool set until an
open finds no open file. One that came and ended inside the instant is the open afresh that the count does not
judge, below.

Behind a count that read the size a first open sets the tool syncs the device, and then writes `vfio-pci` to the
controller's `driver_override` and the controller's address to the `unbind` file of `nvme`
(`Binder::move_to_vfio` in `bind/binder.rs`). Nothing between the count's last open and that write reads a
process or the count again.

The tool compares the logical block size and the size that the count read with those the second check resolved,
and refuses with `Changed` on a difference, ahead of every driver write. The comparison stands behind a count
that ended: a count that refuses answers its own refusal. A size that grows behind the count's read is recorded
as the count read it, and an attach under that record refuses it (the item on a grown volume in step 3's
Deviation). From ahead of the second check's last
resolution the tool holds the directory of the controller's PCI function open (`Binder::preflight`). It writes
`driver_override` through that directory, so the write reaches the function that the check resolved or fails.
Behind its bind to `vfio-pci`, and once more ahead of its return, it refuses with `Changed` unless the
controller's address still names that directory. The rollback of a bind that fails writes to the controller
only while its address names that directory: where the address names another function or none, the rollback
writes nothing there, the tool prints `Unrestored` with `Changed` as its second code, and the record stays.
The rollback compares ahead of each write, and its `unbind` and `bind` writes behind a comparison that held go
by the address.
Behind its write of the override and behind its write of the unbind the tool compares the same way and refuses
with `Changed`, so a function that took the address ahead of either comparison gets no `unbind` and no `bind`
write.
One limit stands: the `unbind` and `bind` files of a driver take an address. A function that takes the
controller's address between a comparison and the write behind it, two calls that
follow each other, and that `nvme` holds by then, loses that driver to the tool's unbind. The tool then refuses
with `Changed` ahead of its `bind` write. Its rollback
writes nothing to that function, which stays off `nvme` until it is bound again. A bind that takes an ENI
holds the ENI's function the same way, from ahead of the ENI's second check (`Binder::move_recorded`): it
writes the ENI's `driver_override` through that directory, compares behind the ENI's bind and ahead of its
return, and rolls the ENI back under the same rule.

The count does not judge:

- a process that opens the namespace afresh behind the tool's close of its first exclusive open. Between that
  close and the second exclusive open such an open is the device's first: the kernel sets the size for it, and
  the tool reads the size of an unused device. Behind the second exclusive open nothing reads again;
- the character devices of the controller and of the namespace, which are no open files of the block device.
  The check's readings are their only guard;
- an open file that stood throughout, where another process sets the device's block size in the instant
  between the tool's two exclusive opens to the size a first open sets, as a privileged set of the block size
  can and as a mount's attempt can that ends before the second exclusive open. The tool then reads the size
  of an unused device beside that open file.

The check alone answers without a holder in the cases below. Where what the holder holds is one of the two
character devices, the count refuses none of them. Where it is an open file of the block device or of a
partition, the count refuses each of them but the first while the holder's open file stands at the count's
last open, unless another process set the block size in the instant between the two exclusive opens:

- a process opens the namespace, or is passed a descriptor on it, behind the check's last read of its table;
- one thread closes the descriptor while another thread on the same table forks, and the host enters the child
  in its process table later than 100 ms after it copied the table for it, as it does for the fork of a process
  with several gigabytes of memory; or a task moves onto a copy of its table by `unshare` behind the check's last
  read of that task;
- a ring holds the file registered and no task holds the ring as a descriptor, or the file was registered through
  a node that the kernel prints under another name than the device's: a node made under another name, on every
  kernel, and, from Linux 6.14, the device's own node bound over a file of another name and opened there, for
  which that kernel prints the file's path while the mount stays attached. Through Linux 6.13 the kernel prints
  such a bound node by the node's own name, where the name fits the kernel's buffer, and the check reports it.
  The count stands behind the block device and its partitions alone: no count stands behind the two character
  devices;
- a process mapped the namespace into its memory and closed the descriptor: the check reads no mapping;
- a descriptor on the namespace is in flight between two processes over a socket, in no table.

## The entry conditions

Each line below holds before step 1. A line that holds a command is a read and changes nothing. Where a line states what its read prints, the procedure goes on only at that print. The reads of a hosted client, the first four items, can bar the procedure, at the prints their lines name, and clear nothing.
[What the entry conditions rest on](#what-the-entry-conditions-rest-on) holds, in the same order, what explains each line and what stops the procedure.

- **No hosted client ran on this boot.**
  Make a bind or a release only where no hosted client ran on the present boot of `{bind_host}`.
  This rule stands ahead of the first bind and ahead of every release of step 3's Rollback, the first release among them and not a retry alone.
  Apply it ahead of every stop of a service that opens the volume's namespace: where it bars, stop none of them.
  From the reads of this rule until step 3 returns, no hosted client is started on `{bind_host}`: a unit's start, a timer, a run in the foreground and a service that hosts the client through the library are each excluded.
  Where that cannot be kept, stop no service, run no bind and escalate to `{escalation_owner}`.
  A stop of a hosted client is resolved only where no client start ran on the present boot.
  A hosted client that ran on this boot leaves its stop unresolved, whatever its end reads, an invocation that ended by its own exit with nothing held among them: this runbook reads no client's end, and no line of a journal, no record and no state of a unit clears one.
  The evidence that no hosted client ran on this boot is the operator's own account of the boot, recorded in `{evidence_store}` with what it rests on: no unit of a hosted client was started on the host since the boot began, no service that hosts the client through the library ran on it, and nobody ran `kestrike-client` with `serve` or `start-fail` on it.
  Where the history, the boot of a record, or a relevant stop cannot be established, make no bind or release, start nothing on `{bind_host}`, leave any holder running and escalate to `{escalation_owner}`.
  An unresolved stop is escalated the same way, for the host's containment and with the reads: stop nothing.
- **The read of the processes.**
  The stop is unresolved as well, whatever the account states, where a `kestrike-client` process stands whose verb reads `serve` or `start-fail`, whatever its unit and its directories, since no read tells a `serve` that is up from one that parked with no line written; where its verb reads `stop`, which runs the words it was given, as a client unit's stop is given; where its program or its verb is not read as the next sentences require; and where a read cannot be made.
  A read that does not return within `{bind_wait}` is a read that cannot be made.
  The processes are read with no argument, by `ps -ww -C kestrike-client -o pid,user,lstart,comm`, which prints a heading and one line for each process of that name.
  For each line, first `readlink /proc/<pid>/exe` names the process's executable: where it prints no path whose last name is `kestrike-client`, the process is not shown to be the program, and that leaves the stop unresolved.
  Then the verb is read from the process's own argument list, argument by argument: `LC_ALL=C sed -z -n '2{l;q}' /proc/<pid>/cmdline; echo` prints the second argument as the kernel holds it, in a form that shows every byte, with `$` at its end, as `serve$`.
  The verb is read only where that read prints one line and the line is `serve$`, `start-fail$`, `stop$`, `check$` or a request word of `kestrike-client` (`fill`, `put`, `get`, `miss`, `concurrent-gets`, `loaded-stop` or `status`) with `$` behind it: any other print, as two lines, a line with a blank, a backslash or another word, an empty line or an error, is a verb that is not read.
  Of a `kestrike-client` process the evidence and an escalation carry its line of the read with no argument, the output of the `readlink` and the verb as it printed, and no other word of its command line: an argument can hold a credential.
  Where a step reads a `kestrike-client` process with its arguments, as step 2's and step 3's Deviations do for a holder, the evidence and an escalation carry of that line the words up to and including `--` and none behind it: the words behind `--` are another program's command line.
  The copy that is saved or sent is that read's output through `sed 's/ -- .*/ --/'`, which cuts each line behind its first `--` that stands as a word of its own.
- **The read of a client unit's journal.**
  Where the operator file names a client unit `{client_unit}`, the unit's journal of the present boot is read as root, by `journalctl -b --no-pager -u {client_unit}`: every line of an entry that the read prints leaves the stop unresolved, whatever the account states.
  That holds for each line of the service manager about the unit, a start, a stop, a deactivation and a failed result among them, for the two lines of a park that step 3's Deviation quotes and for a line of the client's own, its line of an end among them, which begins `END`.
  Of that read the evidence and an escalation keep, for each line that bars, its time, the unit and its kind, a start, a stop, a result or another line of the service manager, a park or a line of the client's own, and no other word of a line: a line of the unit's journal can hold whatever a program of the unit wrote to its error stream.
- **The reads of a client's state directory.**
  Where the operator file names a client state directory `{client_state_dir}`, the directory is listed first, as root, by `LC_ALL=C ls -la {client_state_dir}`, which follows no link, and each of its two records, `ready` and `end`, is read only where the listing's line of its name begins with `-`, as a regular file's does: by `LC_ALL=C grep -x 'run=.*' {client_state_dir}/ready {client_state_dir}/end`, with the name of a record that is not read left out, by `LC_ALL=C grep -x 'held=.*' {client_state_dir}/end`, and by the read of each record's last 64 bytes, `LC_ALL=C tail -c 64 {client_state_dir}/end` through `LC_ALL=C cat -A`, and the same for `ready`: it prints those bytes with `$` in the place of each line feed and every other byte outside printable ASCII in a visible form.
  No read binds a record to a boot: a `ready` record with no `end` record of its `run`, and an `end` record that reads another value than `held=none`, leave the stop unresolved whichever boot wrote them.
  An `end` record that the program's own reader takes as whole and that reads another value than `held=none` also refuses every `kestrike-client` start of its directory, which removes no record there, so that record stands until it is removed by hand: `{escalation_owner}`, the owner of step 3's escalation, removes it and, with it, the `ready` record of the same `run`, once the host is contained, since a `ready` record left alone is itself read as unresolved.
  A start is refused as well, and removes no record there, where its own read of an `end` entry fails with an error of the system, as over a symbolic link.
  A start is not refused over an `end` entry that its reader reads and rejects, as a record with no line of `ok=`, or over a FIFO, a socket or a device: it removes that entry, so copy what the listing and the reads show ahead of any start.
  A record is absent only where its name is no entry of the directory: the listing prints the line of `.` and no line of that name.
  A name that the listing shows as anything but a regular file, as a symbolic link, to a file or to nothing, a FIFO, a socket, a device or a directory, is an entry whose read cannot be made, and it is not read.
  A record's reader requires its last pair and the line feed behind it: `ok=true` or `ok=false` in an `end` record, and `us.Burst=` with digits in a `ready` record.
  So for a record that the listing shows as a regular file, a read of the last bytes that does not end in the line `ok=true$` or `ok=false$`, for an `end` record, or in a line of `us.Burst=`, digits and `$`, for a `ready` record, is a read that cannot be made: a read that prints nothing, a last line with no `$` and a last line of other words among them.
  Where both records are absent, they bar nothing and show nothing of a client.
  The listing counts only where it prints no error line and exits 0, as `; echo "exit $?"` behind it on its line shows: a listing that prints an error line, exits with another status or prints no line of `.` is a read that cannot be made, whatever lines it printed, and the stop then stays unresolved.
- **The controller's pair.**
  Ahead of every stop of a service that opens the volume's namespace, read the PCI pair of the controller that carries the volume's serial, as root on `{bind_host}`, in the shell that Required access asks for steps 1 to 4: `for s in $(grep -lx "$(printf %s '{volume_id}' | tr -d -) *" /sys/class/nvme/nvme*/serial); do cat "${s%serial}device/vendor" "${s%serial}device/device"; done`.
  The read prints two lines, the two halves of the pair `1d0f:8061`, the vendor first and the device behind it, each as four hexadecimal digits behind `0x`.
  It finds the controller as step 1's first block does, by the serial that a controller of the EBS model reports, `{volume_id}` without its hyphen, among the names of `/sys/class/nvme`, and it keeps no name: step 1 names the controller.
  `{volume_id}` is the planned bind's volume ID as step 1 takes it, and step 1's block holds it to its form.
  For a bind that follows a release, as in [RB-wave](RB-wave.md) step 9, whose item 3 stops the services while the controller stands on `vfio-pci`, the read is made behind that release, where the controller stands on `nvme` again, and ahead of step 1.
  Where the read prints anything else, stop no service and run no bind.
  Two lines with another value: the controller reports another pair, so `{bind_host}` stands outside this runbook (Applies to), and step 3 would refuse a controller of the EBS model there with `identity: kind-pci`; escalate to `{escalation_owner}` with the read's output.
  No line, with or without a `grep:` line that ends `No such file or directory`: no controller on `nvme` carries that serial, and step 1's Deviation states that case, with its two reads and its escalation. First compare the ID with the planned bind's: an empty ID and one in braces print no line as well.
  More than two lines: two or more controllers carry the serial, for which the tool refuses with `identity: duplicate`; escalate to `{escalation_owner}` with the read's output.
  Any other print: escalate to `{escalation_owner}` with it.
- **The volume and its services.**
  The volume is attached to `{bind_host}`, its controller is on the kernel's `nvme` driver, and every service that opens the volume's namespace on that host is stopped and stays stopped until step 3 returns; where an owner's attach then refuses, through step 4; and where the attempt is abandoned, or step 4 ended it with a release that printed `released` and exited 0 and with no escalation, until step 1's Rollback hands the service back.
  Where step 4 ended in an escalation, the service stays stopped, and its hand-back is `{escalation_owner}`'s.
  A hosted client opens no device of the namespace and is stopped by no part of this runbook.
- **The manifest.**
  `{wc_manifest}` is a regular file that root owns and root alone can write, on a local file system type: tmpfs, ext2, ext3, ext4, XFS, Btrfs, F2FS, bcachefs or overlayfs.
- **The state directory.**
  Where a soak follows the volume, `{bind_state_dir}` is a directory of mode 0700 that belongs to the user that runs the soak, under ancestors that only root or that user can write, outside `/run` and `/var/run`: a reboot empties those two, and the soak refuses a state directory under them.
  `{bind_state_dir}` stands on a file system that takes `O_TMPFILE`, with procfs mounted at `/proc`: the tool stages each record of the directory in a file with no name and links it at the record's staging name once it is synced, and where the file system refuses `O_TMPFILE` the bind refuses with a text that names it.
  `{bind_state_dir}` is an absolute path: with `dir='{bind_state_dir}'` as one shell-quoted word, `case "$dir" in /*) printf 'absolute\n' ;; *) printf 'relative\n' ;; esac` prints `absolute`.
- **The state directory's file system.**
  `{bind_state_dir}` stands on XFS or on ext4 with its journal, on a mount that replays the journal and, on ext4, keeps its write barriers on.
  `findmnt --nofsroot -no SOURCE,FSTYPE,OPTIONS,MAJ:MIN --target {bind_state_dir}` prints one line that holds the file system's device, its type, its mount options and the mount's device number: the type reads `xfs` or `ext4`, and the options hold none of `norecovery`, `noload`, `nobarrier` and `barrier=0`.
  For ext4 that line shows no option that the superblock's defaults set, so three more reads follow.
  `dumpe2fs -h <device>`, with the device that line names, prints a line `Filesystem features:` that holds `has_journal`.
  `lsblk -dno KNAME,MAJ:MIN <device>`, with the same device, prints one line: the device's name in the kernel, as `nvme1n1p1` or `dm-0`, and the device number that the first read printed for the mount.
  `cat /proc/fs/ext4/<kernel name>/options`, with that name, prints the options the mount has in force, one a line, those of the defaults among them: it holds the line `barrier` and none of the lines `nobarrier`, `barrier=0`, `norecovery` and `noload`.
- **An earlier build's record.**
  A record that an earlier build published under a staging name of `{bind_state_dir}` is moved by [step U1](#step-u1-move-an-earlier-builds-record-before-an-upgraded-process-first-takes-the-directorys-lock) before an upgraded process first takes the directory's owner lock.
  A build that does not read the mappings format of the record of `{bind_state_dir}` is installed over a bound host only behind a release by a build that reads it: the other build's `kestrike-bind --release` refuses the record (step 3's Deviation), and [RB-wave](RB-wave.md) step 9 states that crossing and the hosts it withholds.
  A build that reads the record's format is installed over the standing binding with no release, by the order that step U1 states for an upgrade.
- **The other owners' state directories, ahead of an upgrade.**
  Ahead of the install of a build of `kestrike-bind` over a host, this read is made for each other owner's state directory that the operator file names: `LC_ALL=C stat -f -c '%t %n' -- {other_state_dir}`.
  The read prints one line, the file system type in hexadecimal and the name, and the type is one of `1021994` (tmpfs), `ef53` (ext2, ext3 and ext4), `58465342` (XFS), `9123683e` (Btrfs), `f2f52010` (F2FS), `ca451a4e` (bcachefs) and `794c7630` (overlayfs).
  A build whose help text holds an `--other-state-dir` to a local file system type refuses a bind and a release that name a directory on another type, ahead of that directory's record and of every driver write (step 3's Deviation): a release of `{bind_state_dir}` among them, and also where the other directory holds no record.
  Where a read prints another type, or prints no such line, install nothing over the host. The other owner's operator releases that owner's binding with the installed build and gives the owner a state directory on a file system of a listed type; the operator file then names that directory as `{other_state_dir}` in the earlier one's place, and the read is made again for it.
- **The checkout.**
  `{bind_checkout}`, which the operator file names as well, is a checkout on `{bind_host}` that holds the commit `kestrike-bind` was built from, with `scripts/bind-holders.sh` as that commit holds it, named by an absolute path, a tree root owns and alone can write on a local file system, of a type the tool trusts for its own paths (`bind/local_fs.rs`) other than overlayfs, since step 2 runs its script as root.
- **A bind that takes the ENI.**
  A bind that takes the ENI reads the instance metadata service from the shell it runs in, through a session of IMDSv2 (`Imds::connect`), so it needs three things of the instance: the service's endpoint enabled, an answer to the `PUT` that asks the service for a session token, and a hop limit of that answer that reaches the shell, which is 1 for a shell in the host's own network namespace and one more for each routed hop between the two, as a container's network adds.
  Step 1 reads the three ahead of the bind.
- **The volume's type.**
  For an owner's attach behind the bind, the volume, which this runbook binds under kind `ebs`, is a Multi-Attach io2 volume.
  The bind does not judge the volume type, and step 1 reads the volume's type and its Multi-Attach setting ahead of the bind: where its read prints anything but `io2` and `True`, or nothing, the procedure stops there.
- **A bind of kind `hdd` of an EBS volume.**
  A bind of kind `hdd` of an EBS volume, which this runbook otherwise excludes, is held to its own read of the volume.
  For that bind the volume is an `st1` volume with Multi-Attach off: step 1's read prints `st1`, a tab and `False`, and where it prints anything else, `sc1` among it, or nothing, the procedure stops there with `{bind_host}` blocked.

## Steps

Steps 1 and 2 read, step 3 binds, and step 4 routes an owner's attach that refuses behind the bind. Step U1 stands apart, for an upgrade of the binaries. A `kestrike-soak` run behind
the bind has its inputs, its refusals and its verdict in
[The soak's inputs, refusals and verdict](#the-soaks-inputs-refusals-and-verdict), behind the steps.

### Step 1: Read the volume's type and name the controller and the namespace

- **Effect:** READ-ONLY
- **Precondition:** the entry conditions, their rule on a hosted client among them: for the present
  boot, the operator's recorded account shows that no hosted client ran, and no read of the rule bars.
- **Target proof:** `{volume_id}` is the volume this bind is planned for, and `{bind_host}` the host it is attached
  to. The planned ID has the form `vol-` and hexadecimal digits: the read takes it as given, the block finds the
  controller by it without its hyphen, which is the controller's serial, and `kestrike-bind --volume` takes it
  with its hyphen or without it.
- **Action:** first, where the operator holds the profile `{ec2_read_profile}`, read the volume's type and its
  Multi-Attach setting:
  `aws ec2 describe-volumes --profile {ec2_read_profile} --region {region} --volume-ids {volume_id} --query 'Volumes[0].[VolumeType,MultiAttachEnabled]' --output text`.
  Then, as root on `{bind_host}`, run the block under these fields. Run steps 1 to 3 in one root shell of a terminal
  session that outlives the operator's connection, such as a window of a terminal multiplexer: the blocks keep their
  names in that shell for steps 2 and 3, and a lost connection takes the tool's lines with it. The tool of step 3
  ignores a hangup, SIGINT and SIGTERM from ahead of its first check, so behind a lost connection it goes on to its
  own outcome, and a kill alone ends it between its device writes. The first block finds the controller whose serial is `{volume_id}` without its hyphen, as the
  tool does (`Host::resolve` in `bind/identity.rs`), and keeps its name, its namespace's name and its PCI address in
  `ctrl`, `ns` and `bdf` for steps 2 and 3. Behind the controller's line it prints one line for the namespace, each
  of its partitions and each of the two character devices, the controller's and the namespace's, with its name, its
  kind and its device number in hexadecimal as `major:minor`, in the words and the base of step 2's second heading.
  Where `{volume_id}` is empty, stands as written in braces or is not `vol-` or `vol` and hexadecimal digits, where
  no controller carries its serial, where two or more do and where the controller lists no namespace or more than
  one, the block prints one line that begins `stop:` and says which, names the controllers where two or more carry
  the serial, and keeps no name and no address. A controller on `vfio-pci` stands under no name of
  `/sys/class/nvme`, so for a volume that is bound already the block prints
  `stop: no controller carries the serial` and keeps no name and no address, behind a `grep:` line that ends
  `No such file or directory` where no controller of the host is on `nvme`. A controller's line with empty
  fields and the word `device` as its address, `controller:  namespace:  address: device driver: `, is what the
  block's `echo` line prints where it is run apart from the block: it names no controller. Where the block kept a namespace's name, read next what the
  namespace holds, in the same shell and while the block's driver link ends in `/nvme`, since step 3's bind takes
  the namespace from the kernel: `lsblk -f "/dev/$ns"; blkid -p "/dev/$ns"; echo "exit $?"`. Then, in the same shell, run the second block, the read of the VFIO
  posture and modules: it prints the mounts at `/sys` and under `/sys/bus`, `/sys/class` and `/sys/module` from the
  mount table, or `mount table: unreadable`; what `/sys/class/iommu` lists, whose units are the guest IOMMU the tool
  reads; what `/sys/module/vfio/parameters/enable_unsafe_noiommu_mode` holds; whether `/sys/bus/pci/drivers` lists
  `vfio-pci`; what `/proc/meminfo` says of the kernel's contiguous memory, and what
  `/proc/sys/vm/enable_soft_offline` and `/proc/sys/vm/memory_failure_recovery` hold, which the tool reads none
  of and a start with no guest IOMMU refuses a host by; and for `vfio`, `vfio_pci_core`, `vfio_pci` and each module the manifest approves, the manifest's
  `module=` line for it and what its `initstate` and its `srcversion` under `/sys/module` hold. It reads the owners
  of the manifest and of each directory on the way to it, `LC_ALL=C namei -l "$manifest"`, and judges them by step
  2's rule for the checkout. It then reads the type of the file system of `/` and of each name the kernel passes on
  the way to the manifest, the names of each link's target among them, by the walk of step 2's type read, prints
  each as a `type:` line, and holds each to step 2's list, which leaves overlayfs out for step 2's reason: an
  overlay, a served file system and a FUSE daemon can report any owner and mode. That read is this step's own: the
  tool holds the manifest's own file system to its list, which admits overlayfs, and reads no type of a name on the
  way to it. The block reads the manifest once, into `mtext`, within 10 seconds, only
  where each of those names holds that rule, each type stands on that list and `{wc_manifest}` is a regular file
  root owns and alone can write, as the tool requires, and takes the names, the malformed lines and each module's
  line from that text; it prints a `manifest:` line
  otherwise. The tool checks the manifest's owner and mode again at its own open, on the descriptor whose bytes it
  parses (`WcManifest::read` in `bind/wc.rs`, which refuses with `Manifest("mode")` or `Manifest("owner")`), and
  each module file's owner and mode by its refusal `must be root-owned and writable by root only`. Each read of a
  file prints its path and its text, or the error of its read behind the path, in the C locale. These are the reads
  of the posture and the modules that the tool's checks take (`Host::check_wc` and `Host::check_wc_loaded` in
  `bind/wc.rs`, which refuse with `Wc(...)`, and `Binder::vfio_ready` in `bind/binder.rs`, which refuses with
  `Posture`). The controller's IOMMU group, which `Binder::vfio_ready` reads as well and refuses with `Group`, the
  block leaves to the tool, and step 3 escalates that refusal. Then, for a bind that takes the ENI too, read the
  metadata service from the same shell, as the tool's session does:
  `t=$(curl -q -sS -f -m 6 --noproxy '*' -X PUT -H 'X-aws-ec2-metadata-token-ttl-seconds: 60' http://169.254.169.254/latest/api/token) && printf 'X-aws-ec2-metadata-token: %s\n' "$t" | curl -q -sS -m 6 --noproxy '*' -o /dev/null -w '%{http_code}\n' -H @- http://169.254.169.254/latest/meta-data/network/interfaces/macs/; echo "exit $?"; unset t`.
  The first request asks for a session token of 60 seconds, and the second reads with it the listing of the
  instance's interfaces, which the tool reads first. The shell's own `printf` hands the token's header to the second
  `curl` on its standard input, so the token stands in no process's arguments; both requests go to the service with
  no proxy and no configuration file of `curl`, and the command prints the second request's status and no token. A
  shell that traces its commands prints the token on its standard error: run the read with tracing off. Where the
  operator holds `{ec2_read_role}` and not that profile, the read of the volume's type and its Multi-Attach setting
  has a second form, made in the first form's place: one `DescribeVolumes` request over HTTPS to the provider's
  query interface in `{region}`, with the server's certificate and host name verified, for the one volume
  `{volume_id}`, under `{ec2_read_role}`. The reply is read as that interface sent it: its HTTP status and its XML
  document. For a bind of kind `hdd` of an EBS volume the read has no second form: where the operator holds no
  profile `{ec2_read_profile}`, the read is not made, as the Deviation states.
- **Expected invariant:** the read prints one line: `io2`, a tab and `True`. The block prints one controller name,
  one namespace name, one PCI address and a driver link that ends in `/nvme`, then one line for the namespace, one
  for each of its partitions and one for each of the two character devices, each with its kind and its device
  number. The read of the namespace prints the header line of `lsblk`, one line that holds the namespace's name
  and nothing behind it, no line of `blkid` and `exit 2`: no file system, partition table or other signature
  that these two reads know. For a bind that takes the ENI, the metadata read prints `200` and `exit 0`: the endpoint is enabled, it
  answered the request for a token, and that answer reached this shell. For a bind of kind `hdd` of an EBS volume,
  the read prints `st1`, a tab and `False` in the place of that line. The second block prints the posture
  and the modules the tool accepts:
  - one mount line, `mount: /sys root / type sysfs`, and no `mount table: unreadable`;
  - with a guest IOMMU, one name or more behind `/sys/class/iommu:`, and the parameter's line ends in `N` or in
    `No such file or directory`; without one, nothing or `No such file or directory` behind
    `/sys/class/iommu:`, the parameter's line ends in `Y`, and `{bind_host}` stands on the no-IOMMU allowlist
    `{no_iommu_allowlist}`;
  - `vfio-pci driver: listed`;
  - with no guest IOMMU, `CmaTotal:` and a count of `0 kB` behind `/proc/meminfo:`, or `Hugepagesize:` and a count
    alone there, as under a kernel built without contiguous memory; and `/proc/sys/vm/enable_soft_offline: 0`, or
    `No such file or directory` behind both files of `/proc/sys/vm`, as under a kernel built without the handling
    of memory failures. With a guest IOMMU the three lines judge nothing;
  - `namei` prints the manifest's path and one line for each name on the way to it, each line but a link's,
    whose mode begins with `l`, with the owner `root` and no `w` in the group's and the others' places of its
    mode;
  - one `type:` line for `/` and one for each name on the way to the manifest, the names of each link's target among
    them, each with a type of step 2's list behind `type:`: `1021994`, `ef53`, `58465342`, `9123683e`, `f2f52010`
    or `ca451a4e`;
  - no `manifest:` line; a `module=vfio_pci:` line; and behind each `module=<name>:<file>:<sha256>:<srcversion>`
    line the line `/sys/module/<name>/srcversion: <srcversion>` with that line's last field. The tool judges
    an approved module by its `srcversion` alone: its `initstate` line judges nothing;
  - for each of `vfio`, `vfio_pci_core` and `vfio_pci` with no `module=` line, the line
    `/sys/module/<name>/initstate: No such file or directory`: the module is not loaded, and its `srcversion`
    line judges nothing.

  For the second form, the reply meets five expectations: its HTTP status is 200; its `volumeSet` holds exactly one
  item, and that item's `volumeId` is `{volume_id}`; that item's `volumeType` reads `io2`; its `multiAttachEnabled`
  reads `true`; and the reply holds no error element. A reply of the second form that meets every expectation
  stands for the first form's one line, here and wherever this runbook names what step 1's read printed. Every
  other outcome of the second form, a reply that misses an expectation, an error and no reply among them, stands
  for a line that is not printed, so the Timeout's sentence and the Deviation hold for the second form as they
  stand. For a bind of kind `hdd` of an EBS volume no reply of the second form stands for that kind's line,
  whatever the reply holds.
- **Timeout:** none; the two blocks' reads return at once, and each request of the metadata read ends at 6 seconds.
  No wait stands in for the line of the volume's read: while that line is not printed, the Deviation holds. A
  block that the Rollback's hand-back runs is a wait of `{bind_wait}`, as that rule states.
- **Deviation:** the read printed anything but that one line (another type, `False`, an error line, an empty reply)
  or gave no reply: stop ahead of step 2 and make no bind for an owner's attach. The volume is not shown to be a
  Multi-Attach io2 volume, and the bind does not refuse it. The volume of a host prepared for a fault-injection
  profile whose attachment is `single` stops here: its Multi-Attach setting is disabled, and on a host this runbook
  binds no `single` profile is to be selected ([What the entry conditions rest on](#what-the-entry-conditions-rest-on)). The block: a line that begins `stop:`: stop there,
  since it kept no name and no address. For an ID that is empty, in braces or of another form, take `{volume_id}`
  from the planned bind and run this step again from its first read, since the provider's read named the same ID.
  Where no controller carries the serial, the volume is not attached to `{bind_host}`, or its controller has left
  `nvme`, as it does in a bind. Two reads tell a volume that a record of `{bind_state_dir}` names as bound, and
  their output goes with the escalation. The addresses on `vfio-pci`, from sysfs alone:
  `for d in /sys/bus/pci/drivers/vfio-pci/*:*:*.*; do [ -e "$d" ] || continue; printf '%s on vfio-pci\n' "${d##*/}"; done`.
  No line: no device of this host is on `vfio-pci`. Then the record, through the tool's own reader and by no
  other open of it, by step 3's Timeout read, with `0000:00:00.0` as its address, since this step named none:
  `kestrike-inspect bind-record --state-dir {bind_state_dir} --volume {volume_id} --address 0000:00:00.0`. A last
  line `record: names address <address>, not 0000:00:00.0: no read of a device`: a record of this instance and
  this boot names `{volume_id}` at `<address>`, and where the first read printed `<address> on vfio-pci`, that
  address is on `vfio-pci`: the volume reads as bound already under that record. The two read no serial of the
  device at that address. Any other print shows no such bind and rules none out, since a record of another
  state directory stays unseen, and an error line is a read that was not made. Where the read's
  `record:` line holds `nvme.volume=` with `{volume_id}` in its `vol-` form, or where it prints `record: refused:`
  or `record: unread:`, escalate to `{escalation_owner}` with that read's output. Where two or more carry it, the
  tool refuses with `identity: duplicate`. A name missing, more than one of a kind, as behind the line
  `stop: controller <name> lists <n> namespaces, not 1`, or another driver: stop, and escalate to
  `{escalation_owner}` with the block's output. In
  those cases the tool refuses the volume as well. The read of the namespace: a value behind the namespace's
  name, a line for a partition, a line of `blkid` or another exit than 2: stop ahead of step 2 and make no bind.
  The namespace holds a file system, a partition table or another signature, which a first format destroys, as
  another owner's volume does where `{volume_id}` was mistyped: compare `{volume_id}` with the volume meant, and
  escalate to `{escalation_owner}` with the read's output. The output of the Expected invariant shows no empty
  volume: a volume this cache formatted reads so, and so does a volume of a format that these two reads do not
  know. The second block: any other output than its Expected invariant:
  stop ahead of step 2, make no bind, and escalate to `{escalation_owner}` with the block's output. The host's
  provisioning loads the approved modules and sets the posture, and no line of this runbook loads a module, sets the
  parameter or writes the manifest. One output has an act of its own in the place of that escalation: with no
  guest IOMMU, a count above 0 behind `CmaTotal:`, another text than `0` behind
  `/proc/sys/vm/enable_soft_offline:`, that file absent beside a `memory_failure_recovery` that reads, or an error of
  the read of `/proc/meminfo` or of the switch. Make no bind, and take
  [the act for a host whose kernel can move its huge pages](#a-host-whose-kernel-can-move-its-huge-pages): the tool
  would bind on such a host, and each start behind the bind would refuse it. Behind `/proc/meminfo:` neither
  `CmaTotal:` nor `Hugepagesize:` shows a read that ended early and no absent memory, and a start refuses it as well:
  run the block again, and escalate where it reads so once more. Each other such output shows a state the tool refuses ahead of every driver write, but
  for a mount under `/sys/bus`, `/sys/class` or `/sys/module` over no path the tool reads and a second sysfs mount
  at `/sys`, which step 2's read refuses, and but for the block's lines on the manifest's path: the tool judges the
  owner and mode of the manifest it opens and the type of the file system it stands on, and neither the names on
  the way to it nor the types of theirs. The tool
  prints the refusal of its first check that meets the state, its
  kernel check, then its module check, then its posture check:
  - the mount table unreadable, a posture state of its own: `Wc(Kernel)`, whose cause names the mount table;
  - `/sys/class/iommu` with another error than `No such file or directory`, or under a mount:
    `Wc(Interface("iommu"))`;
  - no `module=vfio_pci:` line; an approved module's `srcversion` with another value or any error, as a
    module not loaded reads, and a loaded module with no `srcversion`, whose `initstate` then reads `live`;
    a `srcversion` under a mount, or read beside a mount table that turned unreadable behind the kernel
    check; a module of the three with no `module=` line whose `initstate` reads a state, as a loaded
    module's does, or another error than `No such file or directory`, or was read under a mount or beside
    such a table:
    `Wc(Loaded("<name>"))`, with `vfio_pci` for a manifest that lacks its line;
  - the parameter with another error than `No such file or directory`, or under a mount; a guest IOMMU
    with the parameter at `Y`; none, with the parameter not at `Y` or a command with no `--allow-no-iommu`,
    which the command lacks for a host off the allowlist; and `vfio-pci driver: not listed` beside a loaded
    `vfio_pci`: `Posture`.

  A line of `namei` for the manifest with another owner than `root`, or with a `w` in the group's or the others'
  place, on any name but a link, which the block marks with its line `manifest: a name on the way is not root's alone`
  and reads no manifest behind: another user can replace the manifest between this read and step 3's open; make no
  bind, and escalate to `{escalation_owner}` with the lines. A `type:` line with another type than step 2's list
  behind it, as an overlay, a FUSE file system and the network file systems give, or with an error, a `links:` or a
  `link:` line behind it, which the block marks with its line
  `manifest: a name on the way stands on a file system outside step 2's list` and reads no manifest behind: the owner
  and mode that `namei` printed for that name can be what a daemon, a server or an overlay's backing layer reports.
  The tool holds the manifest's own file system to its list, which admits an overlay, and reads no type of a name on
  the way, so this stop is the step's own; make no
  bind, and escalate to `{escalation_owner}` with the lines. A `manifest: no absolute path` line: `{wc_manifest}`
  names a path relative to the shell's working directory, which `namei` does not judge; check it against the operator
  file and run the block again, and where the line stays, escalate to `{escalation_owner}` with it. A
  `manifest: unread:` line: the one read of the file failed or passed 10 seconds, and the block took no module line
  from it; run the block again, and where the line stays, escalate to `{escalation_owner}` with the block's output. A
  `manifest:` line: `{wc_manifest}` names no regular file root owns and alone can write, and step 3 would refuse with
  `Manifest("file")`, `Manifest("mode")` or `Manifest("owner")`; check it against the operator file and run the block
  again, and where the line stays, escalate to `{escalation_owner}` with it. A `manifest: malformed:` line, or one
  module's `module=` line printed twice: step 3 would refuse with `Manifest("module")`; escalate to
  `{escalation_owner}` with the block's output. The metadata read, for a bind that takes the ENI: any other output
  than `200` and `exit 0`: make no bind that takes the ENI. A `curl: (22)` line that names the status `403`, with
  `exit 22`: the service refused the request for a token, as it does where the instance's metadata endpoint is
  disabled. A `curl: (28)` line, with `exit 28`: no answer came within 6 seconds, as where the hop limit of the
  instance's metadata options is under the count of hops to this shell, or where this shell's network namespace has no
  route to the service; take a root shell in the host's own network namespace, run this step again from its first
  block there, and where the line stays, the hop limit or the route is the cause. A `curl: (7)` line, with `exit 7`:
  the connection was refused or had no route. A status of `401` or another than `200` beside `exit 0`: the service did
  not take the token it gave, or does not serve that listing. In each case the tool's session would fail the same way,
  and step 3 would refuse with `kestrike-bind: instance metadata:` or with `Eni(Metadata("<path>"))`. The endpoint,
  the tokens and the hop limit are the instance's metadata options, which the provider holds and no line of this
  runbook changes: escalate to `{escalation_owner}` with the read's output. The read of the volume's type, for a bind
  of kind `hdd` of an EBS volume: the read printed anything but one line of `st1`, a tab and `False` (another
  type, `sc1` among them, `True`, an error line, an empty reply) or gave no reply: stop ahead of the bind with `{bind_host}` blocked,
  make no bind of that kind and start no owner of the volume on it. The volume is not shown to be an `st1` volume that
  one host alone can attach, the bind does not judge the volume's type, and that kind's owner sends no reservation
  command that would keep a second host off it. Where the operator holds no profile `{ec2_read_profile}`, the read is
  not made, and the same stop holds.
- **Retry or reconcile:** repeat freely.
- **Rollback or roll-forward:** none; the step changes nothing. The services stopped for an attempt are handed
  back by this rule and by no other, one service at a time, and the rule serves two ends of an attempt. The
  first is an attempt that is abandoned. An attempt is abandoned only
  where no `kestrike-bind` command of it runs: none was started, or the one that was started returned with the
  controller on `nvme`. The second is an attempt that step 4 ended with a release that printed `released` and
  exited 0 within its wait, and with no escalation: the handoff and the three proofs below hold for it as they stand. Where
  step 4 ended in an
  escalation, the services stay stopped, and their hand-back is `{escalation_owner}`'s. An item of step 3's
  Deviation that keeps the services stopped holds over this rule until
  `{escalation_owner}` has ruled on it. What this rule hands back is the use of the local controller: it shows
  the controller on `nvme` on `{bind_host}` and this host's binds kept out, and nothing of the volume on
  another host. A Multi-Attach volume can be served from another host under that host's reservation while this
  host's attempt is abandoned, and no read of this host shows that owner gone. So the start of a service that
  opens the volume is a second act, which needs, for each volume the service opens, what the deployment's
  handoff of that volume asks: for a shard's planned move that is the runbook RB-handoff, and this runbook
  names no proof and no procedure of its own for it. Where nobody vouches that no other host serves the
  volume, the service stays stopped and the operator escalates to `{escalation_owner}`. A stopped service is
  handed back only where that handoff stands and these three are shown. First, the
  controller of every volume the service opens on `{bind_host}`, this attempt's volume among them, is on `nvme`
  by its driver link: for each such volume this step's first block, run in a root shell of its own with that
  volume's ID in the place of `{volume_id}`, prints what it prints for a volume on `nvme` and nothing else:
  exactly one `controller:` line, whose `driver:` part ends in `/nvme`, and behind it the device lines the
  Action names, one for the namespace, one for each of its partitions and one for each of the two character
  devices. A `stop:` line, an error of a read, any other line and a `driver:` part that ends otherwise do not
  show it. No two blocks of one hand-back name one controller: two that do were run with one volume's ID, and a
  volume stands unread. Each block is a wait of its own, on the operator's clock, of `{bind_wait}` from its
  start to its return. Second, the agreement of every
  affected operator, in force through the hand-back: for each other owner on `{bind_host}` whose volume's
  namespace the service opens, that owner's operator states that nothing of that owner needs the service
  stopped, and agrees to start no step 2 of that owner until this operator reports
  the hand-back made or given up. Nothing of an owner needs the service stopped only where no bind of that
  owner stands between its step 2 and the return of its step 3, no release of that owner runs, no step 4 of
  that owner stands open, and no escalation of that owner holds the service or reserves its hand-back to
  `{escalation_owner}`. A bind that has returned is no such clearance: a release can have put a controller
  back on `nvme` and not have returned, and a release that passed its wait stands with its escalation. The
  same holds for this owner's other attempts on the host. A statement about one instant is not
  enough: a bind that owner starts or
  finishes behind its word and ahead of the service's start is the hazard itself. A look for a running
  `kestrike-bind` does not show it either: an operator who stands behind step 2's read has started no tool
  yet, and a service handed back then can open that owner's namespace behind the read that showed it unheld.
  Third, which volume each device name of the service now means. The kernel gives a controller that comes back
  to `nvme` the name that is free then, so `/dev/nvme1n1` can name another volume than it did ahead of the
  stop, with every block whole: a service that opens its data and its journal by two such names can open them
  changed for one another, and it then writes the one over the other. So for each device that the service's
  configuration, its unit or its mounts name, the operator writes down its role, the volume ID that holds that
  role's data by the service's own record, and the volume whose block printed that name among its device
  lines. A name that is itself made from the volume's serial, a file system's UUID or its label is followed
  with `readlink -f` or `blkid` to the device it means now, and that device stands in the same way. The two
  volume IDs of each role are equal, or the service is not started.
  The hand-back keeps one order. Every agreement is in force, with each clearance it states, the handoff of
  each volume the service opens is vouched, and no stop of
  step 3's Deviation and no pending
  retry holds the service; then every block is run; then each role's two volume IDs are held beside each other
  over those same lines; then the service is started; then this operator reports
  the start to each operator that agreed, which discharges the agreements. Each agreement is a wait of
  its own, on the operator's clock, from the request to that operator's word. Where the volumes a service
  opens or their owners cannot be
  named, where the handoff of a volume the service opens is not vouched for, where the volume that holds a
  role's data is not known or a role's two volume IDs differ, where a block prints anything
  else than those lines or has not returned within `{bind_wait}` of its
  start, where two blocks name one controller, where an agreement or a clearance it states has not come within
  `{bind_wait}`, or where one cannot be kept until the service is started, the service stays stopped: start
  nothing, report to each operator that agreed that the hand-back is given up, and escalate to
  `{escalation_owner}` with each service, each volume's ID beside its block's lines, the agreements asked and
  those given. For a retry
  that is pending the services stay stopped; where a stop of a hosted client reads unresolved, or the client
  use of the host since the boot began cannot be established, start nothing, as the Entry conditions state.
- **Evidence:** the read's command as run with its line, the block's printed lines, the read of the namespace as
  run with its output, and the second block's output.
  The Entry conditions' reads of a hosted client as run, with their output and time, kept as the Entry conditions
  state, and the operator's account of the client use of the host since the boot began. For the second form, in the
  place of the command and its line:
  the request as made, which is its action, the program that sent it with that program's version, that it went over
  HTTPS with the server's certificate and host name verified, the region, the volume and the role's name, with the
  reply's HTTP status, the `volumeId` of each item of its `volumeSet`, `volumeType` and `multiAttachEnabled` as the
  reply holds them, and whether it holds an error element, with that element's code alone; where no reply came,
  that none came. The kept form holds no credential, signature, token, account or endpoint.

```sh
id='{volume_id}'; ctrl=; ns=; bdf=
case $id in
  '') echo "stop: the volume ID is empty" ;;
  *[{}]*) echo "stop: the volume ID stands as written in braces" ;;
  *) d=${id#vol}; d=${d#-}
     case $id:$d in
       vol*:?*) case $d in *[!0-9a-fA-F]*) d= ;; esac ;;
       *) d= ;;
     esac
     if [ -n "$d" ]; then
       serial=$(printf %s "$id" | tr -d -)
       found=$(grep -lx "$serial *" /sys/class/nvme/nvme*/serial | sed 's,/serial$,,; s,.*/,,')
       case $(printf '%s\n' "$found" | grep -c .) in
         0) echo "stop: no controller carries the serial $serial" ;;
         1) ctrl=$found ;;
         *) echo "stop: the controllers" $found "carry the serial $serial" ;;
       esac
     else
       echo "stop: the volume ID is not vol- or vol and hexadecimal digits"
     fi ;;
esac
if [ -n "$ctrl" ]; then
  ns=$(ls /sys/class/nvme/$ctrl | grep -x "${ctrl}n[0-9]*")
  if [ "$(printf '%s\n' "$ns" | grep -c .)" -ne 1 ]; then
    echo "stop: controller $ctrl lists $(printf '%s\n' "$ns" | grep -c .) namespaces, not 1"; ctrl=; ns=
  else
    bdf=$(readlink -f /sys/class/nvme/$ctrl/device | sed 's,.*/,,')
    echo "controller: $ctrl namespace: $ns address: $bdf driver: $(readlink /sys/bus/pci/devices/$bdf/driver)"
    for node in /sys/block/$ns /sys/block/$ns/$ns*; do
      [ -e "$node/dev" ] && echo "${node##*/} $(awk -F: '{ printf "block special file %x:%x", $1, $2 }' "$node/dev")"
    done
    for node in /sys/class/nvme/$ctrl /sys/class/nvme/$ctrl/ng*; do
      [ -e "$node/dev" ] && echo "${node##*/} $(awk -F: '{ printf "character special file %x:%x", $1, $2 }' "$node/dev")"
    done
  fi
fi
```

```sh
manifest='{wc_manifest}'; names=; mtext=
say() { printf '%s: %s\n' "$1" "$(LC_ALL=C cat "$1" 2>&1 | sed 's/^cat: .*: //')"; }
types() {
  rest=$1; cur=; n=0; LC_ALL=C stat -f -c '%t %n' -- / 2>&1
  while [ -n "$rest" ]; do
    c=${rest%%/*}; if [ "$c" = "$rest" ]; then rest=; else rest=${rest#*/}; fi
    case $c in ''|.) continue ;; esac
    q=$cur/$c; LC_ALL=C stat -f -c '%t %n' -- "$q" 2>&1
    if [ -L "$q" ]; then
      n=$((n + 1)); if [ "$n" -gt 40 ]; then echo "links: more than 40"; break; fi
      if ! t=$(readlink -- "$q"; s=$?; echo .; exit $s); then echo "link: unread: $q"; break; fi
      t=${t%.}; t=${t%?}; case $t in /*) cur= ;; esac; rest=$t${rest:+/$rest}
    else
      cur=$q
    fi
  done
}
if table=$(cat /proc/self/mountinfo); then
  printf '%s\n' "$table" | awk '$5 == "/sys" || $5 ~ "^/sys/(bus|class|module)(/|$)" { print "mount:", $5, "root", $4, "type", $(NF-2) }'
else
  echo "mount table: unreadable"
fi
printf '/sys/class/iommu: %s\n' "$(LC_ALL=C ls -A /sys/class/iommu 2>&1 | sed 's/^ls: .*: //' | paste -s -d ' ')"
say /sys/module/vfio/parameters/enable_unsafe_noiommu_mode
printf '/proc/meminfo: %s\n' "$(LC_ALL=C grep -e '^Cma' -e '^Hugepagesize:' /proc/meminfo 2>&1 | paste -s -d ' ')"
say /proc/sys/vm/enable_soft_offline; say /proc/sys/vm/memory_failure_recovery
[ -d /sys/bus/pci/drivers/vfio-pci ] && echo "vfio-pci driver: listed" || echo "vfio-pci driver: not listed"
if case $manifest in /*) false ;; *) true ;; esac; then
  echo "manifest: no absolute path"
elif ! LC_ALL=C namei -l "$manifest" | awk '{ print } NR > 1 && $1 ~ /^[-dbcps][-r]/ && ($2 != "root" || substr($1, 6, 1) == "w" || substr($1, 9, 1) == "w") { bad = 1 } END { exit bad || NR < 2 }'; then
  echo "manifest: a name on the way is not root's alone"
elif [ -z "$(find "$manifest" -maxdepth 0 -type f -user 0 ! -perm /022 2>/dev/null)" ]; then
  echo "manifest: no regular file root owns and alone can write"
elif ! types "$manifest" | awk '{ print "type:", $0 } $1 !~ /^(1021994|ef53|58465342|9123683e|f2f52010|ca451a4e)$/ { bad = 1 } END { exit bad || NR < 2 }'; then
  echo "manifest: a name on the way stands on a file system outside step 2's list"
elif mtext=$(LC_ALL=C timeout 10 cat -- "$manifest"); then
  names=$(printf '%s\n' "$mtext" | LC_ALL=C sed -n 's/^module=\([A-Za-z0-9_]\{1,\}\):.*$/\1/p')
  printf '%s\n' "$mtext" | LC_ALL=C grep -a '^module=' | LC_ALL=C grep -a -v -E '^module=[A-Za-z0-9_]+:' | sed 's/^/manifest: malformed: /'
else
  echo "manifest: unread: status $?"; mtext=
fi
for name in $(printf '%s\n' vfio vfio_pci_core vfio_pci $names | sort -u); do
  [ -n "$names" ] && printf '%s\n' "$mtext" | LC_ALL=C grep -a "^module=$name:"
  say "/sys/module/$name/initstate"
  say "/sys/module/$name/srcversion"
done
```

### Step 2: Read the processes that hold the namespace

This step's one command, which the Action runs behind its four reads and no earlier:

```sh
sh {bind_checkout}/scripts/bind-holders.sh "$ctrl"
```

- **Effect:** READ-ONLY
- **Precondition:** step 1's block named one controller and one namespace, in the same shell, step 1's
  second block printed its Expected invariant, and step 1's read printed `io2`, a tab and `True`.
- **Target proof:** the first two lines the read prints: the names it looks for and the device numbers are those of
  step 1's namespace, its partitions and the two character devices. The first heading holds the names of
  step 1's device lines, and the second heading holds their kinds and their numbers, in hexadecimal
  `major:minor`, as many as step 1 printed device lines; the two lists can stand in another order.
- **Action:** as root, in the host's PID namespace, from any directory, first make the revision read:
  `kestrike-bind --version`, by the name step 3 runs the tool by. Step 3 names the tool again, and no read of
  this runbook records the path or the digest of the file that name finds. The tool's answer opens no file
  and starts no program of the checkout, and no `git` command runs in the checkout ahead of the two reads below.
  The first line of the answer holds the revision the tool's build recorded, which is its builder's statement, as
  `kestrike-bind --help` says of it, or the word `unrecorded`. Then, only where the revision read holds what the
  Expected invariant states of it, read the owners of the script and of
  each directory on the way to it, `LC_ALL=C namei -l {bind_checkout}/scripts/bind-holders.sh`; then the type of the
  file system of `/` and of each name the kernel passes on the way to the script, one name at a time as the kernel
  resolves the path, the names of each link's target among them:
  `rest={bind_checkout}/scripts/bind-holders.sh; cur=; n=0; case $rest in /*) LC_ALL=C stat -f -c '%t %n' -- / ;; *) echo "path: not absolute"; rest= ;; esac; while [ -n "$rest" ]; do c=${rest%%/*}; if [ "$c" = "$rest" ]; then rest=; else rest=${rest#*/}; fi; case $c in ''|.) continue ;; esac; q=$cur/$c; LC_ALL=C stat -f -c '%t %n' -- "$q" 2>&1; if [ -L "$q" ]; then n=$((n + 1)); if [ "$n" -gt 40 ]; then echo "links: more than 40"; break; fi; if ! t=$(readlink -- "$q"; s=$?; echo .; exit $s); then echo "link: unread: $q"; break; fi; t=${t%.}; t=${t%?}; case $t in /*) cur= ;; esac; rest=$t${rest:+/$rest}; else cur=$q; fi; done`;
  then, only where those two reads hold what the Expected invariant states of them, whether the script's bytes equal
  the blob of the recorded revision, by the blob's ID and the ID of the file's bytes as they stand, which no filter,
  attribute or index entry of the checkout changes, and that second ID only where the script is a regular file.
  The lookup of the blob reads the commit as the checkout stores it: it follows no replacement ref, fetches no
  object and ends at 10 seconds.
  `<revision>` stands for the 40 or 64 digits of the tool's first line, and for `HEAD` where that line holds `unrecorded`:
  `GIT_NO_LAZY_FETCH=1 GIT_ALLOW_PROTOCOL= timeout 10 git --no-replace-objects -c core.useReplaceRefs=false -C {bind_checkout} rev-parse --verify <revision>:scripts/bind-holders.sh; find {bind_checkout}/scripts/bind-holders.sh -maxdepth 0 -type f -exec timeout 10 git -C {bind_checkout} hash-object --no-filters -- scripts/bind-holders.sh \;`;
  and run the command at this step's head where the four reads hold what the Expected invariant states of them. The
  run opens the script anew behind these reads, and so does each further run of it in this step: keep
  `{bind_checkout}` unchanged from the first read until the script has returned. Two
  equal lines show that the script's bytes in the working tree equal the blob of the script at the revision
  the build of `kestrike-bind` recorded, and at the checkout's `HEAD` where it recorded none. They show that of the
  script alone: a checkout whose `HEAD` is another commit, or whose other files differ, prints the same two lines.
  It runs the script of the checkout `{bind_checkout}`, which the operator file names.
  `scripts/bind-holders.sh` is the read. It takes the
  controller's name, refuses a controller that does not list exactly one namespace, and prints two headings: the
  names and the device numbers it looks for. Behind its two headings it prints one line for each descriptor and each
  memory mapping that is open on one of those devices, by device number, with the process it belongs to; one line
  for each mapping of a file of one of those names, for each thread; one line for each file of one of those
  names that a ring holds registered; and one line for each slot of a ring's table of registered files that shows
  no name to match, for each thread. Each of those lines starts with a mark, by the scan that printed it. A line of
  the scan by device number starts `device confirmed: `: the descriptor or the mapping is open on one of the device
  numbers of the second heading. A line of the two scans by name, of a thread's mappings and of a ring's registered
  files, starts `name match only: `: in `maps` the line ends in a name of the first heading behind a `/` or a space,
  with or without ` (deleted)` behind it. In a ring's slot the path is that name alone or ends in `/` and that name,
  with or without `\040(deleted)` behind it. The tool of step 3 does not count a slot whose path is that name alone
  with `\040(deleted)` behind it: the kernel appends that mark to a path, which holds a `/`, so the mark there is a
  part of the printed name, and that name is not the device's. The text does not show which file the ring holds. The
  script prints that slot behind `name match only: ` all the same, and its line ends this step as
  every line does. Both scans compare text, not link state or device number, so a file of
  that name on another device can print with the same mark. A line of a ring's slot that shows no name to match
  starts `no name shown: `: the slot's text is `/` and no more, or `/\040(deleted)` and no more, as the kernel
  prints a root. The file of such a slot can be
  any, a node of the volume among them, and step 3's tool refuses each bind beside it under `rings-unread`,
  whichever volume the bind names. The tool passes over a slot whose last part, behind its last `/`,
  is longer than 4,096 bytes, as it passes a file under another name than the device's, and the script prints no
  line for that slot. Behind the mark of a line of the scans
  by text, each byte outside printable ASCII
  prints as `?`; each run of spaces is first reduced to one space, then `device confirmed:`, `name match only:`
  and `no name shown:` print as `device?confirmed:`, `name?match?only:` and `no?name?shown:`. A process can choose
  a file's name. The script makes no read
  of its own to confirm a name match, and a line of any of the three marks ends it with exit 1. Behind those it prints one line
  for each error of a scan, which carries no mark and starts with the name of the program that failed (`find:`,
  `stat:`, `grep:`, `sed:` or `xargs:`). It leaves out the two errors that a process which ended during the read
  produces under its own `/proc/PID`: no such file or directory, and no such process. No scan opens a directory
  named `net`: no scan reads one, and the kernel refuses the listing of the `net` directory of a process that has
  ended and is not yet reaped, and of one whose first thread has exited. The script exits 0 where it printed no line
  behind its two headings: its four passes, each over one listing of the process table, matched nothing, and no scan
  printed an error that the filter keeps. It reads no program's exit status. It exits 1 where it printed a line, and
  every refusal of the kernel that its tests do not name ends there, as a scan's error line beside the holders
  found. It exits 2, with no scan run, where it does not run as root, where `/proc/self/ns/pid` does not name the
  initial PID namespace, where `/proc/self/ns/user` does not name the initial user namespace, where the `CapEff` of
  `/proc/self/status` lacks `CAP_SYS_PTRACE`, where that `CapEff` holds neither `CAP_SYS_ADMIN` nor
  `CAP_CHECKPOINT_RESTORE`, where the mount table of `/proc/self/mounts` cannot be read, does not name `/proc` once
  and as procfs with no `hidepid` or `/sys` once and as sysfs, or names a mount at or inside a process's directory
  or the `block`, `class` or `devices` tree of `/sys`, where the name it was given is no controller of this host
  with exactly one namespace, where the namespace's or controller's `dev` is not readable, or where the counts of
  names and device numbers read from sysfs for the namespace, its partitions and the two character devices differ or
  are both zero. The five refusals for the access and the refusal by the mount table stand ahead of every scan. In
  another PID namespace the kernel lists that namespace's processes alone, and on a `/proc` mounted to hide
  processes it lists no entry for a process the caller may not trace, which another user than root, a user of
  another user namespace and a root without `CAP_SYS_PTRACE` may not. A holder that is not listed gives no error,
  and a read there would print no line beside it. `kestrike-bind` tests the same four and binds nothing where one
  fails. The fifth is the script's own: an entry under `map_files` is a link that the kernel lets a caller follow
  only with `CAP_SYS_ADMIN` or `CAP_CHECKPOINT_RESTORE`, so without one the scan of mappings by device number would
  print an error for each mapped file of each process and the read could not exit 0; the tool reads no mapping. The
  refusal by the mount table is for the view: a root in the initial PID and user namespaces can stand in a mount
  namespace of its own, where a mount over a process's directory hides that process with no error and a mount over a
  tree of `/sys` changes the names and numbers the read looks for. `kestrike-bind` judges the paths it reads against
  its own mount table, by its own rules.
- **Expected invariant:** the revision read: `kestrike-bind --version` prints a first line of `kestrike-bind`, a
  blank and a revision of 40 or 64 hexadecimal digits with no `-dirty` behind them, and exits 0. Or the tool's
  first line holds the word `unrecorded` in the revision's place and it exits 1: its build recorded no revision,
  and the blob read compares the script with the `HEAD` of the checkout the operator file names.
  `namei` prints the script's path and one line for each name on the way to it, each
  line but a link's, whose mode begins with `l`, with the owner `root` and no `w` in the group's and the
  others' places of its mode. The type read prints one line for `/` and one for each name on the way, the names of each
  link's target among them, and no `path:`, `links:` or `link:` line, and each opens with a type of `LOCAL` in `bind/local_fs.rs` but overlayfs, in the hexadecimal `stat`
  prints: `1021994` (tmpfs), `ef53` (ext2, ext3 and ext4), `58465342` (XFS), `9123683e` (Btrfs), `f2f52010`
  (F2FS) or `ca451a4e` (bcachefs). The tool also trusts overlayfs for its own state directory; step 2 does
  not, since an overlay reports the owner and mode of the layer that backs each entry, which its type read
  does not show, and root runs the script step 2 vouches for. The `git` read prints two lines that hold the same blob ID. The script prints no line behind the two headings: 0 processes hold the
  namespace open. The script exits 0.
- **Timeout:** none for the script. Each
  read the Deviation asks for a line by name has `{bind_wait}`: one that does not return within it is a
  read that cannot be made.
- **Deviation:** headings whose names or numbers differ from step 1's device lines, at exit 0 or 1: the read looked
  for other devices than step 1 named, and no line behind them shows a holder of step 1's namespace or its absence.
  Do not bind, and stop no process on such a read; run step 1 and this step again, and where the headings still
  differ, escalate to `{escalation_owner}` with both outputs. Behind headings that hold step 1's device lines, a
  line behind the two headings: a scan by device number matched, a scan by name matched, a ring's slot showed no
  name to match, or the error filter kept a
  line. Do not bind. A holder's line starts with its mark and names the process by its path
  (`/proc/PID/task/TID/...`, or `/proc/PID/map_files/...` for a mapping by device number). A mark counts at the
  start of a line of the script's output alone, and a terminal can wrap a line that is longer than its row. No
  file's name puts a mark at the start of a wrapped row: behind its own mark, a line of the two scans by name holds
  the words of a mark with `?` in the place of each space between them, as `device?confirmed:`, and no two spaces in
  a row. Where a line wraps, first read the owner and mode of `/run`: `LC_ALL=C stat -c '%u %a' /run`. Where it
  succeeds and prints `0 755` and you can keep `/run` the same directory and the new file private to root, with
  nothing outside the capture changing its entry or contents from creation through the read, run this step again
  with its output written to a new file there, first `out=$(mktemp -p /run bind-holders.XXXXXX)`, then, if that
  succeeds, `{ date -u; sh {bind_checkout}/scripts/bind-holders.sh "$ctrl"; echo "exit $?"; } >| "$out" 2>&1`, and
  read that file with wrapping off, `less -S "$out"`. Otherwise, make no capture: keep the bind blocked and escalate
  to `{escalation_owner}` with this step's output and any output of that read. The file is new and root's alone: the
  capture opens no name that stood before it and writes over no earlier read's output. Its first line is the read's
  time, and its last line is `exit` and the script's own exit status, behind every line the script printed on either
  stream. Where `mktemp` printed an error, or the file's last line is no `exit` line, the capture is not whole:
  route nothing from the file, and run the commands once more. Where the second capture ends the same way, make no
  third: keep the bind blocked and escalate to `{escalation_owner}` with this step's output. Once a capture's
  content is kept in `{evidence_store}`, remove its file: `rm -f -- "$out"`, and for a capture that is not
  whole do both ahead of the second capture's `mktemp`, which gives `out` another name. This step stops no
  process. A line that starts `device confirmed: ` shows a process that holds a device of the namespace, by its
  device number: the entry condition that every service that opens the namespace is stopped does not hold. Keep the
  bind blocked, stop nothing and escalate to `{escalation_owner}` with the line and the output of
  `ps -o pid,user,lstart,comm -p <pid>` and of `readlink /proc/<pid>/exe`: the process's PID, its user, its start
  time and its program's name and path. Where that program is `kestrike-bind`, `kestrike-client` or `kestrike-soak`,
  add the output of `ps -ww -o pid,user,lstart,args -p <pid>`, a `kestrike-client` line up to its `--` alone, as the
  Entry conditions state. Of a process of another program the escalation and the evidence carry no other word of its
  command line: such a program's arguments can hold a credential. A holder that looks idle is no exception: what a
  miss costs falls on writes the holder has already made. This step's read is no test of a client's state. Where it
  prints a line of a `kestrike-client` process, keep the bind blocked and stop no client: a hosted client is read by
  the client branch of step 3's Deviation. A line that starts `name match only: ` shows a mapping or a ring's
  registered file by a name alone: in `maps` the line ends in a looked-for name behind a `/` or a space, with or
  without ` (deleted)` behind it. In a ring's slot the path is the name alone or ends in `/` and the name, with or
  without `\040(deleted)` behind it. A slot whose path is the name alone with `\040(deleted)` behind it is one the
  tool of step 3 does not count, and its line ends this step as every line does. The scan compared no device number.
  A file of that name on another device can
  print with the same mark, and in `maps` so can a file whose own name ends in a looked-for name behind a space. The
  line alone shows neither that its process holds a device of the namespace nor that it holds none, and another
  holder's line of the same process is read by its own mark. Stop nothing on that line alone. The line names a task,
  the `/proc/PID/task/TID` behind its mark, and a path, which runs up to the line's end. In a line of `maps` the
  path stands behind the blank that follows the fifth field behind `maps:` (the range, the permissions, the offset,
  the device and the inode). In a line of a ring's `fdinfo`, behind `fdinfo/<descriptor>:` stand zero or one blank,
  the slot's number, a colon and one blank, and the path is the text behind that blank. The path is the kernel's
  text for the file of that mapping or slot as the script printed it, and a process can choose a file's name. Where
  `readlink /proc/PID/task/TID/ns/mnt` prints nothing, look for the task's directory:
  `LC_ALL=C ls -d /proc/PID/task/TID`. Where that prints an error that ends `No such file or directory`, the
  directory was not found: run this step again from its start. Where it prints the directory or another error, the
  task's mount namespace was not read: make no read of that line's path, as below. For a line of `maps`, first read
  the mapping itself, as root in the same shell: `LC_ALL=C stat -L -c '%F %t:%T' /proc/PID/map_files/<range>`, with
  the range that follows `maps:`, each of its two numbers without leading zeros. The `LC_ALL=C` of this read and of
  the read of a path has `stat` print a block or character device's type in the words of the script's second
  heading, whatever the shell's locale. Where that read prints a type and a number, they are those of the file the
  task holds, and no read of the path is made. Where it prints one of the entries of the script's second heading, as
  `block special file 103:7`, the file of the mapping at that read has the listed type and device number: treat the
  line as confirmed for that mapping, keep the bind blocked, stop nothing and escalate to `{escalation_owner}` with
  this step's output and the reads' output. Only this read confirms a line. Where it prints another type or number,
  the file of the mapping at that read does not match an entry of the second heading. Where it prints an error, the
  line stays unconfirmed: the read shows neither the file the task holds nor that the task still maps one, and no
  read of a path stands in for it. A ring's line has no read of this kind and stays unconfirmed as well. For a line
  that stays unconfirmed, any read of its path is evidence for the escalation and asks no stop. Make no read of the
  path where one of these holds: the read of the mapping printed a type and a number; the path does not start with
  `/`; the path holds a character other than a letter, a digit, `/`, `.`, `_` or `-`, as a path ending in
  ` (deleted)` or `\040(deleted)` does, and as a path with a blank, a `?` or a backslash does; or
  `readlink /proc/PID/task/TID/ns/mnt` and `readlink /proc/self/ns/mnt` do not both succeed and print the same
  nonempty value. A path with such a character is typed into no shell, and the path of a task in another mount
  namespace is a path of that namespace's tree, where the shell's tree can hold another file or none. Otherwise read
  the device type and number of the entry at the path, as root in the same shell, with the path between single
  quotes: `LC_ALL=C stat -c '%F %t:%T' '<path>'`. That read follows links above the path's last name, but not a link
  at the last name, and shows the entry found there at that instant: a file opened in another mount namespace and
  then handed to the task, an entry replaced or mounted over since the task opened its file, or a directory above it
  replaced by a link can leave that path naming another file than the one the task holds, and the read does not show
  which file the task holds. So where the read of a path prints one of the entries of the second heading, the entry
  at that path has a type and number the script listed for the namespace and is not shown to be the file the task
  holds: stop nothing on it. Where it prints another type or number, the entry matches no device in the second
  heading; a path that reads `symbolic link` has a link at its last name at the time of the read. Where no read
  printed a type and a number, because the task's mount namespace was not read, one of the conditions above rules
  the read of the path out, a read prints an error, or a read does not return within `{bind_wait}`, the read cannot
  be made. For every line by name that the read of its mapping did not confirm, whatever a read of its path printed:
  stop nothing, keep the bind blocked and escalate to `{escalation_owner}` with this step's output and the reads'
  output. A line that starts `no name shown: ` shows a slot of a ring's table whose text shows no name to match,
  in the ring that the line's `/proc/PID/task/TID/fdinfo/<descriptor>` names. The slot's file can be any file: the
  line shows neither that the ring holds a device of the namespace nor that it holds none. Step 3's tool refuses
  each bind on the host beside that slot under `rings-unread`, until the ring's table no longer holds the file or
  the slot prints a name the tool reads: the process unregisters the file, closes the ring or exits. On that line
  alone stop nothing, keep the bind blocked and escalate to `{escalation_owner}` with the line and the output of
  `ps -o pid,user,lstart,comm -p <pid>` and of `readlink /proc/<pid>/exe`, as for a line by device number. Which
  of the three the process is brought to is the escalation's to decide, and this step is run again from its start
  behind it. An error's line names what a scan could not read, and the read shows nothing for it: a process the read
  could not see into is not shown to hold nothing. Check the required access, root in the host's PID namespace with
  the host's own `/proc`, and run this step again from its start; where the line stays, escalate to
  `{escalation_owner}` with the read's output. A line that ends `Permission denied` or `Operation not permitted` is
  a refusal of the kernel that the script's tests do not name: the shell lacks a capability, or a security module of
  the host denies the read. Take a root shell with every capability and run this step again. A holder that was
  stopped counts as gone once its `/proc/PID` is gone, or its `status` there reads a zombie (`State:` with `Z`) and
  `Threads:` 1: until then it can still hold the namespace open, a zombie leader whose other threads run included.
  A revision that ends `-dirty`: at the build a tracked file of the tree differed from the commit, and the answer
  does not say which file. Run no script, and escalate to `{escalation_owner}` with the
  revision read's output. Any other output of the revision read, as a first line of another form, the usage
  refusal with exit 2 that a build older than the answer gives, or an exit status
  of the tool other than 0 behind a revision or other than 1 behind `unrecorded`: the read shows no revision. Run
  no script, and escalate to `{escalation_owner}` with the output. The older build's refusal is a read with no
  answer, where `unrecorded` at exit 1 is the tool's own statement that its build was given no value. A
  line of `namei` with another owner than `root`, or with a `w` in the group's or the others' place, on any name but
  a link: another user can change the script that runs as root, and its output shows nothing. Run no script, and
  escalate to `{escalation_owner}` with the lines. A line of the type read that opens with another type, as an
  overlay (`794c7630`), a FUSE file system (`65735546`) and the network file systems (NFS `6969`, CIFS `ff534d42`,
  SMB2 `fe534d42`) do, that holds an error, but for the missing script's below, or that says `path: not absolute`,
  `links: more than 40` or `link: unread:`: the owner and mode that `namei` printed for that name can be what a
  daemon, a server or an overlay's backing layer reports, and its output shows nothing. Run no script, and escalate
  to `{escalation_owner}` with the lines. Two `git` lines that differ: the script in the working tree differs from
  the blob of the recorded revision; one line: the script is no regular file, a link or a FIFO among them, its hash
  passed 10 seconds, or the lookup of the blob passed 10 seconds; an error line: the checkout holds no such blob at
  that revision, as a checkout that lacks the commit or, in a partial clone, its trees does, or the read could not
  compare them. Run no script, and escalate
  to `{escalation_owner}` with the lines and the output of `ls -lnd -- {bind_checkout}/scripts/bind-holders.sh`,
  which runs no program of the checkout's configuration. A line that says the script
  `{bind_checkout}/scripts/bind-holders.sh` does not exist, as `namei` prints it with `No such file or directory`
  and bash prints it for `sh` with exit 127 (`sh: <path>: No such file or directory`): the script did not run, and
  `{bind_checkout}` names no checkout that holds it. Stop. Where the path differs from the checkout's path the
  operator file names, run this step again from its start with that path; where it is that path, escalate to
  `{escalation_owner}` with the line. Where `sh` is another shell, its line for a missing file differs, and its exit
  status can be 2: a line that names the script's path as missing is this case, whatever the exit status. Exit 2:
  the script read nothing, and its one line says why. For a line on the name or on the count of namespaces, return
  to step 1. For `must run as root`, `must run in the host's PID namespace`,
  `must run in the host's user namespace`, `must hold CAP_SYS_PTRACE` or
  `must hold CAP_SYS_ADMIN or CAP_CHECKPOINT_RESTORE`, take the required access and run this step again from its
  start. For a line on the mount table (`cannot read the mount table`,
  `the mount table must name /proc once, as procfs`, `/proc must be mounted without hidepid`,
  `the mount table must name /sys once, as sysfs`, or
  `no mount may stand at or inside a process's directory or the block, class or devices tree of /sys`), the shell
  does not show the host's own `/proc` and `/sys`: run this step again from a root shell in the host's own mount
  namespace; where the host itself mounts so, escalate to `{escalation_owner}` with the line and the mount table.
  For a device number that could not be read, run this step again from its start; where the line stays, escalate to
  `{escalation_owner}` with the line. Do not bind on an exit 2.
- **Retry or reconcile:** repeat until a read prints no line behind two headings that hold step 1's device
  lines and exits 0. Each read stands for its own moment only.
- **Rollback or roll-forward:** none; the step changes nothing.
- **Evidence:** the revision read: the first line of `kestrike-bind --version` with its exit status; where that
  first line holds `unrecorded`, the evidence says that the script was compared with the checkout's `HEAD` and
  that the checkout is the operator file's word alone. The output of `namei`, of the type read and of the `git` read of the
  script, and each read's output, exit status and time. For a line by name, also
  each read the Deviation asks for it, the `readlink`, the `ls -d`, the read of the mapping and the read of the
  path: the command as run, its output, its exit status where it returned, or the time it was given up where it did
  not return within `{bind_wait}`, and the line it was made for, kept in `{evidence_store}` ahead of an escalation.
  For a read whose output the Deviation captured, the capture's file, the new private file `"$out"` under
  `/run`, with its content as the capture saved it.

What the read does not see:

- a process that opens the namespace after the read. Nothing holds the read's answer, so the entry conditions
  keep every user of the volume stopped until step 3 returns;
- a hosted client, parked or not: a client binds its network interface alone and opens no device of the
  namespace, so the read prints no line for one. The Entry conditions' rule holds the reads of a
  client's stop, and this step's read stands in for none of them;
- a task the host is still starting, which has its copy of a table and is not yet listed;
- a ring that no task holds as a descriptor, a file a ring holds registered through a node that the kernel
  prints under another name than the device's, and the files of a ring that is submitting while the read runs,
  which can print its count alone. The kernel prints another name for a node made under one, on every kernel,
  and, from Linux 6.14, for the device's own node bound over a file of another name and opened there: it prints
  that file's path while the mount stays attached, whose last part the read does not match. Through Linux 6.13
  it prints such a bound node by the node's own name, where the name fits the kernel's buffer, and the read
  prints its line. The tool's count stands behind the block device and its partitions alone, and no count stands
  behind the two character devices;
- a mapping made through a node of another name, in a process whose first thread has exited while others run;
- a descriptor in flight between two processes over a socket;
- a mount, a swap area, a holding device and the other kernel-side users. The tool's check reads those and
  refuses;
- a close or an exit that has not finished its release: a process that closed its descriptor, or that is
  exiting, can hold the namespace a moment longer than its entries show;
- a process that enters the table while a pass runs: each of the four passes reads one listing, and none reads
  a second;
- what a scan's program left unread where a signal ended it: the script reads no program's exit status, and a
  killed program prints no error;
- anything, on a host without the GNU tools: the patterns rest on the GNU forms of `find`, `stat`, `grep`, `sed`,
  `xargs` and `paste`;
- an error that the filter drops: it drops every error line under a `/proc/PID` that ends in one of its two
  texts, whatever raised it;
- a name without its number: the check of the device numbers compares two counts and pairs no name with its
  number;
- a mount table that is another file system's text: the script reads `/proc/self/mounts` as the shell's mount
  namespace shows it, and it tests the table by its conditions alone. It judges no path it reads against the
  table, as the tool's check does for each path it takes as evidence.

### Step 3: Bind

- **Effect:** IRREVERSIBLE where a process holds the namespace open and the tool's check and its count both miss
  it, and where a process that holds the namespace open stores to it through a mapping while the tool's count
  sets the block size; otherwise REVERSIBLE by a release, which is made only while the Entry
  conditions' rule still admits one: a hosted client that runs on `{bind_host}` behind the bind
  bars every release on that boot, and a release of a record of an earlier boot restores no device: it clears
  the record only where each device the record names stands on its kernel driver or, for a release with `--detached`, the recorded controller has left the host
- **Precondition:** step 2, made by the operator who binds, right before this step, printed no line behind its two
  headings and exited 0, and its Target proof held; no service that opens the namespace has started since. Right
  before this step, apply the Entry conditions' rule on a hosted client with its reads made afresh: no stop of a
  hosted client reads unresolved on the present boot. The exclusion of a client's start stands since the Entry
  conditions' reads and is kept until this step returns: no hosted client is started on `{bind_host}`, and a unit's
  start, a timer, a run in the foreground and a service that hosts the client through the library are each excluded.
  Where that cannot be kept, run no bind and escalate to `{escalation_owner}`.
  Attach and detach nothing on `{bind_host}` from the start of this step's command to its return, and from the
  start of a release to its return: between the tool's last look at an address and the kernel's own read of it,
  in the tool's write to a driver's `unbind` or `bind` file, another device can take the address, and no program
  holds the slot. Behind an exchange in that span the other device can end on no driver: `lspci -k -s <address>`
  then prints no `Kernel driver in use:` line for it, and `kestrike-inspect bind-record` prints
  `function: another one than the bind moved` for the address where the record stands. A record of format 4 prints `unstated` there and
  a mark that cannot be read `unread`, which name no exchange. Keep the exclusion of attachment changes until the
  repair and its read-back have ended, since the write goes by the same address. First show which volume or
  interface stands at this address of this host, by evidence that ties its ID to the address, and that its driver is the
  one named here. The provider's attachment names the host and no address, and a controller on no driver shows no serial.
  Where the ID, the mark or the exclusion is not shown, write nothing and escalate to `{escalation_owner}`. The act that puts it
  back is one write as root, of the address to the `bind` file of that device's kernel driver,
  `/sys/bus/pci/drivers/nvme/bind` for a volume's controller and `/sys/bus/pci/drivers/ena/bind` for an
  interface, read back by the same `lspci -k -s <address>`; where the write fails or the line stays absent,
  escalate to `{escalation_owner}` with the two outputs. No run on a host has made that exchange or that write.
- **Target proof:** `{volume_id}`, as in step 1.
- **Action:** as root, in the host's PID namespace:
  `kestrike-bind --wc-manifest "$manifest" --volume "$id" --state-dir {bind_state_dir}`, with
  `--other-state-dir {other_state_dir}` once for each other owner's state directory on `{bind_host}`, with the
  ENI's options where the bind takes the ENI too, and with `--allow-no-iommu` where `{bind_host}` is on the
  no-IOMMU allowlist `{no_iommu_allowlist}`. The tool reads another owner's records only in the directories
  this command names (`Binder::check_unrecorded` in `bind/binder.rs`): with one left out, a controller that
  owner's mappings file records no longer refuses with `OtherOwner`. On a host with no guest IOMMU the tool
  refuses with `Posture` unless `/sys/module/vfio/parameters/enable_unsafe_noiommu_mode` reads `Y` and the
  command carries `--allow-no-iommu`; on a host with a guest IOMMU it refuses with `Posture` while that
  parameter reads `Y`, with the option or without it (`Binder::vfio_ready` in `bind/binder.rs`). Run the command in the shell of steps 1 and 2, in the session step 1's Action names. There `manifest` and `id`
  hold `{wc_manifest}` and `{volume_id}` as step 1's blocks read and checked them, and `bdf` the controller's
  address that step 1 printed: the command takes the manifest and the volume from the shell, and the operator
  types neither.
- **Expected invariant:** the tool prints `bound` with the mappings and exits 0, and the read of the record and its
  devices, made as root in this shell with the inspector of the build that the bind runs (the first line of
  `kestrike-inspect --version` holds, behind the program's name, the revision that step 2's revision read printed
  behind `kestrike-bind`; an inspector that prints another revision is of another build, and this read is made
  with the bind's; `unrecorded` in both lines shows nothing of either build),
  `kestrike-inspect bind-record --state-dir {bind_state_dir} --volume "$id" --address "$bdf"`, with `--eni` and the
  command's `--eni` value where it gave one, exits 0 and prints five lines and no other: a `record:` line, a
  `boot now:` line, and for step 1's address a `driver:` line that ends in `/vfio-pci`, an `override:` line and a
  `function:` line that reads `the one that the bind moved`. For
  a bind that took the ENI it prints eight: behind those five, the `driver:` line of the ENI's address, which ends in
  `/vfio-pci` as well, its `override:` line and its `function:` line, which reads the same. The word prints a device's lines only for a record that the tool's
  reader took, of this instance and this boot, that names the volume and the address given, and the ENI's lines only
  for a record that names the ENI given. So the lines show a record the reader takes, each device on `vfio-pci`
  at the moment of its read and, by its `function:` line, at each address the function whose mark the bind
  recorded; they show nothing of who wrote the record or of a later moment. The word exits 0 behind
  a record it refuses as well: the lines judge, and the exit status alone judges nothing.
- **Timeout:** `{bind_wait}`, on the operator's clock, from the start of this step's command to its return; a new
  run of this step starts it again. Wait for the tool's `bound` line or a refusal's first line. The tool
  prints nothing while its readings wait. It holds its owner lock through both checks and their waits, and its
  device locks and its record through the second check alone. A
  bind that takes the ENI also prints nothing while it waits for the host's route-step lock, the entry
  `route-step.lock` of `/run/kestrike-bind`, for 180 seconds at the most in each acquisition: it takes that lock
  ahead of the ENI's second check, behind the controller's move, and holds it through the ENI's move
  (`Binder::move_recorded` in `bind/binder.rs`), and a release, a failed bind's rollback or such a bind of another
  owner on `{bind_host}` can hold it meanwhile. A bind whose move of the ENI then fails takes the lock once more
  in each replay of its rollback, and can wait for it again. At
  `{bind_wait}` with no return, and where the tool or its session ended with no line: leave the process as it is,
  press no key in its terminal, signal nothing, run no release and no second bind, and open no node of the
  namespace. From a second root shell, read the record and its devices with the inspector of the build that the bind
  runs:
  `kestrike-inspect bind-record --state-dir {bind_state_dir} --volume {volume_id} --address <step 1's address>`,
  with `--eni` and the command's `--eni` value where it gave one, and with the command's own `--state-dir` where it
  named another. Escalate to `{escalation_owner}` with that output, the tool's output and the time waited. The
  Deviation states what each line of the read shows.
- **Deviation:** each line the tool prints, and each end with no line, has one item below.
  The first line of a `Lock(..)` and of a `Mappings(Io(..))` refusal carries a colon and the error's own text behind the code that its item quotes.
  The tool's exit status names the kind of its end, as its help states. Status `0`: the bind or the release
  completed, or a release with neither `--volume` nor `--record` found no mappings record, at its read under the state directory's lock or, in a
  directory that holds no `bind.lock`, at its lookup of the record's name, where it takes no lock and makes no
  file, and printed
  `nothing to release: the state directory "<directory>" holds no mappings record` on standard output. That line
  shows that the directory recorded no binding at that read, and it shows no device's driver. A release is
  complete by the line that the item or the Rollback that makes it names, `released` or the cleared line, with
  exit 0: exit 0 with the skip's line of this step's Rollback, or with the `nothing to release` line, goes
  where that item sends every other end of its release.
  Status `75`: a bind was refused ahead of every record and driver write, by
  `Lock(Kind(WouldBlock))`, by `Lock(Custom { kind: WouldBlock, error: DirectoryLockRefusal })` or by an
  `instance metadata:` line of a service out of reach, and the same command
  may pass later. A bind with `--earlier-boot`, which this step's command is in the item on `AlreadyBound`
  alone, ends at `75` behind
  `identity: not-found`, `identity: namespaces count=0` and the causes `rings-listing`, `processes-listing`,
  `rings-moving` and `processes-moving` as well, and behind a `mappings failed` or a `Lock(..)` line whose cause names a file and no storage space, a
  quota or a read-only file system ([The bind at boot](#the-bind-at-boot)). Status `75` is necessary for a new start and does not permit one by itself: follow the line's
  item below, and start the command again only as that item states. Status `1`: no caller starts a bind or a
  release again on the status, and the line's item below names the check or the repair. Status `2`: the request was
  refused with the usage line, and the tool read nothing. A unit or a script starts the tool again on no status
  alone, but for the unit of the bind at boot, which starts again behind status `75` under the conditions of
  its install. A `--move-kept` run ends at 0, 1 or 3, as the item on a kept staging entry states: its status 1
  behind `Lock(Kind(WouldBlock))` is the one status 1 that is run again, once the lock's holder has ended.
  Each line of the tool that names the state directory, an entry on the way to it, its record or an
  `--other-state-dir` prints each byte of the name outside printable ASCII escaped, as `\xc2\xa0` for a
  non-breaking space, the line of a kept or a removed staging entry among them. Where a line
  shows such an escape, compare the directory it shows with `{bind_state_dir}` as the operator file gives it,
  byte for byte, ahead of every act of the line's item: where the two differ, the command named another
  directory.
  - `kestrike-bind: write-combining manifest {wc_manifest}: Manifest("file system")`: the manifest stands on a
    file system type outside the Entry conditions' list, as an NFS mount is. The tool read no line of the
    manifest, wrote no driver attribute and no mappings record, and the controller is still on `nvme`.
    `{wc_manifest}` is the operator file's, so this step places the manifest at no other path: escalate to
    `{escalation_owner}` with the output. The path the operator file names meets these conditions: it is
    absolute; `/` and every name on the way, the names of each link's target among them, stand on a file
    system of step 2's list; each directory on the way is one that root owns and root alone can write; and the
    file is a regular file that root owns and root alone can write. Once the operator file names such a path,
    run step 1 whole, step 2 and this step again, in one shell. The first block of step 1 names the controller,
    the namespace and the address anew: the names the first attempt kept can stand for another device by then,
    or for none in a new shell. The command takes `manifest` from step 1's second block. That
    block holds each of those names to step 2's list, which leaves overlayfs out: the
    Entry conditions' list is the tool's own and admits a manifest on overlayfs, and the block refuses one.
    The same line with
    `Manifest("file")`: the path names a symbolic link, a FIFO, a socket, a directory or a device, or the tool's open,
    its read of the file system type, its `fstat` or its read of the file failed, or the tool opened the file and
    a read of an identity behind the open failed; the tool wrote nothing there either. The last has a `cause:`
    line of its own, which opens `the tool opened`, says that the tool could not read the device, the inode or
    the mount ID of the opened file or of its pin, and names the kind of the failed read's error. That cause
    names a read of the host and no fault of the path, so the path the operator file names stays: run step 1
    whole, step 2 and this step again, in one shell, as behind the refusal above. Where the line stands with
    that cause behind that run as well, escalate to `{escalation_owner}` with both outputs, as a failed read of
    the host. Under every other cause, escalate to `{escalation_owner}` with the output. Once the operator file names the regular
    file itself, by a path that meets the conditions above, run step 1 whole, step 2 and this step again, in
    one shell, as behind the refusal above.
    Where the refused run was a start of the unit `kestrike-bind.service` ([the bind at boot](#the-bind-at-boot)),
    each retry of this item runs step 1 whole and step 2 and then starts the unit by hand, as that section's
    paragraph on a start by hand gives it, in the place of this step's command. This step's command carries no
    `--earlier-boot` outside the item on `AlreadyBound`: over the record of the earlier boot, which the unit
    binds over, it answers `AlreadyBound`, and that item holds the bind over the record and the release that
    clears it. A
    bind by hand behind it is an operator's, the unit makes no run that exits 0 in that boot, and no unit of
    `{namespace_units}` starts until a boot whose run does.
  - the tool prints `kestrike-bind: identity: in-use device=` and a device's name: it found a use, in its check
    or at the count's second exclusive open, and left the controller on `nvme`. The line does not say which of
    the two it was. Where the use came at the count's second exclusive open, the tool had set the block size and
    did not set it back, and a store that a holder of the namespace made through a mapping meanwhile can be lost
    with no error ([What the count costs a holder](#what-the-count-costs-a-holder)). So ahead of the next read of step 2, send the refusal to
    `{escalation_owner}` with the tool's output and the request that each service that opens the namespace check
    its data by its own procedure. Then run step 2 again, and where it
    prints no line behind its headings the use is a kernel-side one or one the read does not see: escalate to
    `{escalation_owner}` with the output.
  - `kestrike-bind: Identity(OpenFile("<namespace>"))`, with the words that the kernel counts an open file the
    check's readings did not show: the kernel counted an open file of the namespace or of one of its partitions
    at the tool's last open, which the tool's check did not show. The controller is still on `nvme`, no driver
    attribute was written, the tool's record is removed and the device has the block size the tool found. The
    refusal is not without effect on that holder: the tool set the block size twice, and a store the holder made
    through a mapping meanwhile can be lost with no error ([What the count costs a holder](#what-the-count-costs-a-holder)). Ahead of the next read
    of step 2, send this refusal to `{escalation_owner}` with the tool's output and the request that each service
    that opens the namespace check its data by its own procedure: a store that the count can lose is lost at that
    count, whoever held the file and whatever the next read prints. Then run step 2 again and
    follow its Deviation, which stops nothing: each confirmed holder goes to `{escalation_owner}` with this
    refusal, and the escalation carries the request that the holder's data be checked by the procedure
    of the service it belongs to before that service uses the volume again.
    A name match that step 2's
    Deviation sends to escalation goes there with this refusal as well: the kernel counted an open file, and
    that match can be its holder. That Deviation asks no stop of it here either, and the escalation carries the
    request that its data be checked by the procedure of the service it belongs to. Where step 2 prints no line
    behind its headings, the open file is one the read does not see, a program that opened the device for that
    moment, as a probe of the device manager does, or a file the kernel has yet to release behind a process that
    ended a moment ago, as it releases a ring's registered files. Run no bind on that read alone: run step 2 and
    this step again only on the word of `{escalation_owner}` that each service that opens the namespace has
    accounted for the open file, and where the refusal then stays, escalate to `{escalation_owner}` with the
    output.
  - `kestrike-bind: identity: unverifiable what=canary`: the kernel refused the tool's set of the block size, as
    it does without `CAP_SYS_ADMIN`, and as a kernel that takes no block size above a page does for a namespace
    whose logical block size is the page size; nothing was set. Take the required access and run step 2 and this
    step again; where the refusal stays, escalate to `{escalation_owner}` with the output.
  - A line `kestrike-bind: identity: unverifiable what=` with a label that starts with `processes-` or `rings-`:
    one of the check's readings of the processes had no answer, and the controller is still on `nvme`. A
    `processes-` label names the reading of open descriptors or a cover of `/proc`, a `rings-` label a reading
    of the files registered with rings, and the list of labels is closed. The check reads the rings first, so a
    failure that both readings meet prints the `rings-` label, and the line names no process. Ahead of its first
    reading the check tests the tool's capability and user namespace, so a tool without them prints the
    capability's label and no reading's.
  - `kestrike-bind: identity: unverifiable what=processes-moving` and
    `kestrike-bind: identity: unverifiable what=rings-moving`: the host started a task in every one of the reading's
    300 windows. A window of the check is one pass and the wait behind it, so it lasts 100 ms and the pass's time,
    and the time the refused command ran, divided by the 300 windows of the reading that refused, is an upper bound
    on a window's mean length. That time also holds the bind's first check and each check that the tool made again
    ahead of the reading that refused, with their waits, so the bound is the looser by them; the `asked again`
    lines ahead of the refusal count those checks. Note the time the refused command ran, in seconds. Then take a series of the host's
    starts, with no bind running and nothing else started on `{bind_host}` meanwhile, since a bind's own check
    starts tasks, which a series taken beside it counts: Read: `kestrike-inspect bind-starts --ran <seconds>` with that
    time, the inspector of the build that the bind runs. The word takes a time from 30 seconds, the least that the
    300 waits of a refused reading take. It reads the `processes` line of `/proc/stat` each 10 ms for 20 seconds, or
    for the whole seconds `--span` gives, starts no task while it reads, and prints the longest span it measured
    with no start, the window, which is that time over 300, and one `span:` line that holds the two against each
    other. It reads the clock ahead of each reading and behind it, and a span runs from behind the reading that
    first gave a count to ahead of the last reading that gave that count again: the printed span is a lower bound on
    a time with no start, short of it by the two readings at its ends and the wait beside each. A reading takes
    `/proc/stat` only where the shell's mount table shows no mount over it, as a regular file, and no more than 16
    MiB of it. Where it exits 2 with a line that ends `no series`, it printed no `span:` line, and the line says
    why: no count at the first reading, a count lost behind a number of readings, or a wait between two readings
    that failed; escalate with the tool's output and that time. Where it has not returned one minute behind the end
    of its span, leave it as it is and escalate the same way from another shell.
    `span: at twice the window or above`: a span of that length holds a whole window of that mean length wherever
    the windows fall; run step 2 and this step again. `span: below the window`: the series measured no span of a
    window's length. The measure is a lower bound and the window an upper bound on a window's mean length, so the
    line shows no more than that, and a host with a longer gap can print it; run no bind again on this line, and
    escalate to `{escalation_owner}` with the tool's output, the time the refused command ran and the series'
    output. What can change it is a host that starts fewer tasks or holds fewer processes and open descriptors,
    which shortens the window ([What has been run](#what-has-been-run)), and that is `{escalation_owner}`'s to order, by the procedure of
    the service that makes the starts or holds the descriptors. `span: between the window and twice the window`: the
    check may answer; run step 2 and this step again, with a wait for that run of at least the time the refused
    command ran, so that the wait holds a refusal, and where it refuses again, escalate to `{escalation_owner}` with
    both outputs and the series' output. The rule is measured on 12 rows, of which it decided 4 ([What has been run](#what-has-been-run)),
    and the share of the series' readings with no start bounds nothing: a host whose starts come in clusters passes,
    and a host with a start in every window never does.
    At the bind at boot each of these two lines ends its run at `75`, and the unit makes the check again, four
    starts in all. A scan of the host that starts behind the boot, as a daily security scan can, may outlast the
    four runs: the unit then reads `failed` with nothing bound. Wait for the scan to end, then start the unit by
    hand as [The bind at boot](#the-bind-at-boot) states. Ask `{escalation_owner}` to order the scan to another
    hour, or to except the time behind a boot from it: until then the next boot can meet it again.
  - `kestrike-bind: identity: unverifiable what=processes-listing` and
    `kestrike-bind: identity: unverifiable what=rings-listing`: every listing of the process table the reading
    allows found a process no earlier one listed, or, for the descriptors, followed a fall of the last task ID.
    The tool asks these two causes again by itself: where a reading ended so and no reading of the check found
    the volume in use, it waits 10 seconds (`LISTING_PAUSE` in `bind/identity.rs`) and makes the whole check again
    from its first reading, over a fresh mount table. A check is made four times in all at the most for each of a
    bind's two checks (`UNUSED_TRIES`), whatever mix of these two causes and of the device event of the item on
    `what=loops` below ended its tries, so three waits at the most stand inside one check. A check whose reading
    ended on a listing makes its other readings: where they find a use it ends as
    `kestrike-bind: identity: in-use device=`, and so it does where the reading that ended on the listing had
    itself matched the volume in a round it finished; where a target's or a gadget's listing names another node
    than the volume's it ends as `what=targets` or `what=gadgets` ahead of the use of an NVMe target passthrough
    or of an open character node; and where one of the other readings has no answer for another cause it ends on
    that cause's line, each with no check made again. The tool reads its clock behind each wait, and where the
    wait ended ahead of its 10 seconds, as where the host refuses the tool's `poll`, it makes no further check
    and ends on the listing's line. So one of these two lines stands behind a check whose last try ended on a
    listing: behind four whole checks, or behind fewer where a wait ended early, and the `asked again` lines ahead of it (the item on `what=loops`) name
    the cause that ended each earlier check: the host still started a process inside every listing of a reading,
    or its last task ID fell ahead of each listing of the descriptors, the check had no answer, the tool wrote no
    driver attribute and removed its record where it had written one, and no later step follows it. Run step 2 and this
    step again once the starts have stopped.
  - `kestrike-bind: identity: unverifiable what=processes-threads` and
    `kestrike-bind: identity: unverifiable what=rings-threads`: a process started or ended threads through every
    listing of its threads the reading allows; run step 2 and this step again.
  - `kestrike-bind: identity: unverifiable what=processes-descriptors`,
    `kestrike-bind: identity: unverifiable what=rings-reads` and
    `kestrike-bind: identity: unverifiable what=rings-passes`: a process opened, closed or moved descriptors
    through every listing of its table the reading allows; a ring showed no whole listing of its registered
    files at every read, as a ring busy with submissions can; or a task's table showed a sign of a moved ring in
    every pass, a descriptor that vanished, rings at other numbers, or a ring whose `fdinfo` entry was missing
    while its descriptor stood. Run step 2 and this step again. From Linux 6.14 a whole printing of a ring whose
    registered files are empty slots alone and whose table of registered buffers holds no slot shows a count of
    registered files above zero with no slot line behind it. The tool takes that record for a listing that may
    be short, and refuses each run under the reads label while the ring stands, on a host whose release
    (`/proc/sys/kernel/osrelease`, which the tool reads with white space cut at both ends) is Linux 6.14, is
    Linux 6.15 with `6.15.0` at its start, as `6.15.0-rc4`, `6.15.0` and `6.15.0-1-generic`, or with no ASCII
    digit directly behind a `6.15.` at its start, or with a number there above 4294967295, or is Linux 6.15 and
    holds `rc` directly ahead of an ASCII digit, as `6.15.3-rc1`: escalate to `{escalation_owner}` with the
    output and the release. A released build of 6.15 that keeps patch level 0, the `0` behind `6.15.`, a
    distribution's among them, takes that route as a release candidate does, since the release does not tell it
    from a build of a candidate's sources. A kernel that prints the count only under the ring's lock prints no
    count at a read that finds the ring busy, and the tool takes that record for no whole listing as well.
  - `kestrike-bind: identity: unverifiable what=processes-capability`: the tool lacks `CAP_SYS_PTRACE` or runs
    outside the host's user namespace, or `/proc` does not show which; take the required access and run step 2
    and this step again. No line of this runbook obtains that access: the act is to run step 1 again in a root
    shell that holds it, in a session that outlives the connection, then step 2 and this step, and to take no
    name from the earlier shell. Step 2's script tests the same access ahead of its scans, and its
    exit 2 line names what the shell lacks.
  - `kestrike-bind: identity: unverifiable what=processes-covered`: the shell's mount table names a mount at or
    inside a process's directory, or over an entry of `/proc` the readings judge, or the tool could not tell
    where `/proc` stands in that table; take the required access, a shell with the host's own `/proc`, and run
    step 2 and this step again. No line of this runbook enters such a shell: the act is to run step 1 again in
    a root shell in the host's own mount namespace, in a session that outlives the connection, then step 2 and
    this step, and to take no name from the earlier shell. Step 2's script tests the mount table ahead
    of its scans, and its exit 2 line names what it refused.
  - `kestrike-bind: identity: unverifiable what=processes-walker`: a thread of the reading failed to start or
    panicked; escalate to `{escalation_owner}` with the output.
  - `kestrike-bind: identity: unverifiable what=processes-unread` and
    `kestrike-bind: identity: unverifiable what=rings-unread`: another read of the process table failed, as an
    unreadable count of entered tasks does; take the required access, which step 2 tests, and run step 2 and
    this step again. These two lines also stand for a wait between two passes that the host refused the tool, as
    a system call policy over it can, and for a wait that eight interrupts in a row each left no shorter, as a
    policy that interrupts the tool's sleep and runs none can. The rings' line of the two also stands for a read of
    a ring's record that the host interrupted eight times in a row with no byte read between them, as such a policy
    can. The rings' line of the two stands as well for a
    ring's record that the tool cannot read as a table: a record that is no regular file, which the tool does
    not read, and a malformed one, whose count of registered files is no number the tool reads or which ends
    inside a line, ahead of that count or behind it, which is a part of a record and shows the tool no table.
    The rings' line of the two also stands for a slot
    of a ring's table that shows the tool no name to tell the volume's node by: a slot the
    kernel prints as `/` or as `/\040(deleted)` and no more. Through Linux 6.13 the kernel prints `/` for a file
    system's root directory, for a namespace's file and, from Linux 6.9, for a pidfd, and an empty text for an
    unnamed pipe, which does not refuse; from Linux 6.14, by the kernel's source, it prints `/` for what stands
    at the root of a detached mount, which can be a device's node. So a registration that has nothing to do with
    the volume refuses too, whichever volume the bind names: through Linux 6.13 a ring that holds a file
    system's root directory or a namespace's file registered, on Linux 6.9 to 6.13 one that holds a pidfd, and
    from Linux 6.14 one that holds the root directory the tool itself runs under,
    refuses every bind on the host until the ring's table no longer holds that file or the slot prints a name
    the tool reads. Step 2 prints a line for a slot printed as `/` or as `/\040(deleted)` behind `no name shown: `,
    with the ring's process: run
    step 2, follow its Deviation for that line, and run this step again once step 2 prints no line. A registered
    file whose last path component is above 4,096 bytes as the kernel prints it,
    which a FUSE mount allows, does not refuse: the tool passes it over as it passes a file under another name
    than the device's, and step 2 prints no line for it.
  - Under each of these labels, where the refusal stays, escalate to `{escalation_owner}` with the output.
  - `kestrike-bind: identity: unverifiable what=loops` behind a bind whose readings waited: the host may have
    sent a device event between the check's two readings of the loop devices, which stand ahead of the three
    readings of the processes and behind them. The tool asks that cause again by itself, as it asks the two
    listing causes of the item above: where the count of device events differs between the two readings and no
    reading found the volume in use, it makes the whole check again from its first reading, over a fresh mount
    table and with no pause, through four whole checks in all for each of a bind's two checks (`UNUSED_TRIES` in
    `bind/identity.rs`), a bound that the three causes share. A check whose two loop readings read two counts
    and that found a use ends as `kestrike-bind: identity: in-use device=`, with no check made again; where a
    target's or a gadget's listing names another node than the volume's, such a check ends as `what=targets` or
    `what=gadgets` ahead of the use of an NVMe target passthrough or of an open character node, with no check
    made again either. A check that read two counts and whose reading of the processes also ended on a listing
    is made again as that listing, behind its wait of 10 seconds, and where it is the fourth it refuses under the
    listing's label and not under `what=loops`. Behind the bind, ahead of
    a refusal's line and beside `bound`, the tool prints
    `kestrike-bind: identity: asked again what=<cause> count=<n>` on standard error once for each check it made
    again, where `<cause>` is `loops`, `rings-listing` or `processes-listing`, the cause that ended the check
    before it, and `<n>` counts them through both of the bind's checks, six at the most; the lines decide
    nothing, and `bound` or the refusal's line with the exit status decides.
    This line behind three or more `asked again` lines can mean that one of the three causes ended each of four
    whole checks and that the count moved in the last of them, as where the host still sends device events behind
    a boot. The tool prints the same line with no
    check made again for it where a read of the loop devices failed: the host's count of device
    events was unreadable or moved across every pass over the loop devices, the listing of block devices or a
    loop device's backing file was unreadable or stood under a mount, a loop device's backing path read as
    deleted or named no file that can back one, the kernel's record of a loop device was unreadable or named
    another node than that path, or the mount table, which the check reads a second time at its end, showed a
    mount over an entry that a loop reading had read. A process needs no privilege to move the count of device
    events on a host that lets it make a user namespace: the kernel sends an event for each device it adds, the
    loopback device of a new network namespace among them, so this line can stand where no device of the cache
    changed. Under each cause the line is a refusal: the check had no
    answer, the tool wrote no driver attribute and removed its record where it had written one, and no later step follows it. Run step 2 and this step again,
    and where the refusal stays escalate to `{escalation_owner}` with the output.
  - `kestrike-bind: identity: inotify-instance bound=fs.inotify.max_user_instances error=<error>`: the kernel
    granted the tool no inotify instance, which its check of the volume's use watches its configfs readings
    with, and `<error>` is the kernel's. The line is a refusal ahead of every driver write: the check had no
    answer, the controller is still on `nvme`, and no later step follows it.
    `Too many open files (os error 24)` stands for the bound the line names, which the kernel holds across all
    the processes of one user, and for the tool's own descriptor limit, and the error does not tell the two
    apart. Under it, read the bound, Read: `cat /proc/sys/fs/inotify/max_user_instances`, and the processes of root
    that hold an instance, each by a descriptor whose link reads `anon_inode:inotify`:
    Read: `find /proc/[0-9]*/fd -lname anon_inode:inotify -user root | cut -d/ -f3 | sort | uniq -c | sort -rn`
    prints a count of such descriptors beside each process ID, the largest first, and an error line for each
    process it could not list. The listing shows which processes hold instances. It is no count of the
    instances the kernel charges the user: a descriptor that a process inherited names an instance a second
    time, and the kernel charges an instance to the user that made it. Leave each of those processes as it is,
    and run step 2 and this step again once: a further bind is the act once instances are free. Where the
    refusal stays, escalate to `{escalation_owner}` with the output and the two reads.
    `Too many open files in system (os error 23)`, `Cannot allocate memory (os error 12)` and any other error
    are states of the host and no count of instances: escalate to `{escalation_owner}` with the output.
  - The tool has printed no line by `{bind_wait}`: it can still be waiting in a reading, with its locks held, and
    can still move the controller. Where it takes the ENI it can also be waiting for the host's route-step lock:
    the controller of a bind that takes both has moved by then, and the tool can still move the ENI, or return
    the controller to `nvme`. A bind whose move of the ENI failed can be waiting for that lock in its rollback
    as well: by then the tool has returned the controller to `nvme` or failed to, and has returned the ENI to
    `ena`, and what is left to it is the ENI's routes and its record. `{bind_wait}` is the point at which a
    bind that has printed no line is escalated,
    and no proof that the tool has ended. Each of the second check's three readings of the processes waits for a
    window in which the host starts no task, through 300 windows of one pass over the process table and 100 ms each
    (`CLOSINGS` and `ENTRY` in `bind/walk.rs`): the waits alone are 30 seconds for a reading and 90 seconds for the
    three, and the time of up to 900 passes comes on top, which the check's code does not bound. A pass's time
    follows the host's table: in the rows of What has been run a ring pass, which the first and the third reading
    make, took about 10 microseconds for each process and 4.7 for each open descriptor, and the walk's pass about 40
    for each process. By the later run recorded there, the walk's closing pass over processes of one thread follows
    the descriptors as well: it took 26.3 ms on 405 processes with 8,800 descriptors and 193.6 ms on 1,005 with
    70,000, where 40 microseconds a process give 16.2 ms and 40.2 ms. So on a host that holds many open descriptors the passes outweigh the waits, and by the fit of
    those rows a check whose three readings each run to their last window takes 122 s on 400 processes with 8,800
    descriptors, 307 s on 1,000 with 70,000 and 522 s on 2,000 with 140,000. With the walk's 300 passes at the
    later run's times, the first two of those are 3 s and 46 s longer; the later run did not time the third
    table and gives no rate for a table beyond those two. The tool makes that check again
    where a device event fell between its two loop readings or a reading of the processes ended on a listing,
    through four whole checks in all, and it waits 10 seconds ahead of each check that follows a listing, three
    waits at the most (the items on the two listing labels and on `what=loops` above). So the fit of the second
    check's closing windows, where each of its four checks runs to its last window, is four times those times,
    488 s, 1,228 s and 2,088 s, and with its three waits 518 s, 1,258 s and 2,118 s; with four times the 3 s and
    46 s that the later run's times for the walk add, the first two are 530 s and 1,442 s. The first check, which makes
    no closing pass and can be made four times with three waits of its own as well, 30 s, the rounds of each
    reading and the bind's other steps come on top, and no run timed them apart. Whole binds were timed on
    a host in the runs of 2026-12-28 (What has been run): three took 14.2 s, 25.1 s and 8.7 s from their
    start to `bound`, and eleven others took under 4 s. In the windows of
    the three the host's journal showed 273, 510 and 168 sessions that an agent of the image started, which
    fits a reading's wait for a moment in which the host starts no process; nobody traced the tool. For a
    bind that takes the ENI the
    waits for the host's route-step lock come on top as well. 180 s is the bound of one acquisition: the bind
    takes the lock ahead of the ENI's second check, and a bind whose move of the ENI fails takes it again in
    each replay of its rollback that reaches its routes. A rollback makes one replay, and makes another only
    where a replay failed and the ENI's device stands under another name by then, as udev can rename it on
    its return to `ena`: a rename alone adds no replay and no wait. The tool bounds none of the three driver
    writes of a device's move, to `driver_override`,
    `unbind` and `bind`: each returns when the
    kernel has made it. The ENI's three are made under the route-step lock, so a bind whose write to `unbind`
    does not return keeps that lock, and each release of another owner on `{bind_host}` that restores an ENI
    then waits its 180 s and fails its `network` step with its record kept, as each bind of an ENI by another
    owner fails that step with its ENI unmoved. A site sets `{bind_wait}` at or above
    the fit of the second check's four checks and three waits, with what the later run's times for the walk add
    to it, for the largest table of its
    hosts, with the 30 s of the first check's three waits on top, and 360 s above that where its binds take the
    ENI, for the lock's wait ahead of the ENI's second check and the wait of one replay of a rollback, since a
    shorter wait escalates a bind that can still answer. For a table beyond the first two the later run gives no
    such addition, and a site measures the check's time on a host of that table before it sets the wait. The fit
    holds no reading of the first check, it is no run,
    no run timed a check made again, and the longest refusal timed took 232.7 s. The 360 s cover no further replay of a rollback: a
    replay that fails behind its lock runs again where the ENI's device stands under another name by then, and
    can then wait 180 s for the lock again. Read: `ls -d /proc/[0-9]* | wc -l` prints the host's count
    of processes, and the first number of Read: `cat /proc/sys/fs/file-nr` the kernel's count of open files. That count
    bounds the descriptors a ring pass reads on neither side: many descriptors can name one open file, and the
    count holds files that no descriptor names, as a mapping's and the kernel's own. It is the nearest figure the
    host prints, and the fit takes it as that. Leave it running, signal no
    process, start no new bind and no release, keep the services stopped, take the Timeout's read and escalate to
    `{escalation_owner}` with its output, the tool's output and the time waited. Where the tool returns behind the
    escalation, give its output and exit status to `{escalation_owner}`, who rules on the item that follows.
  - **A bind that ended with no line.** A bind ended with no line, as one that a kill ended or whose lines a lost session took, or returned with no line
    of the tool and an exit status above 128, as a kill leaves: its record can stand with the controller still on
    `nvme`, and a new bind then refuses for that record. A tool ended between its device writes can leave
    `driver_override` written, the controller unbound, or the block size set, though not every end leaves a size
    set, and a size left set beside another open file is read through by each later open and left
    ([What has been run](#what-has-been-run)); with no other open file, the next open sets the size again, so no read shows what the tool left. Run no
    bind and no release on the record alone: take the Timeout's read, confirm that no `kestrike-bind` process of
    this owner runs, keep the services stopped and escalate to `{escalation_owner}` with both and the tool's output.
    Where the command named an ENI, change no address, route, MTU or link state of its interface until
    `{escalation_owner}` has read that no `ip` process of the bind runs, ahead of the release that he orders, then that
    release's end and that no `ip` process of its own runs, and behind them the driver and the network settings: a release writes the record's values back, and its return alone does not show
    that it did.
  - The Timeout's read, `kestrike-inspect bind-record`, is made from a second root shell on `{bind_host}`, over a
    connection of its own or in another window of the session, with no key sent to the tool's window. It is a word
    of the inspector and no word of `kestrike-bind`: it changes nothing, takes no lock, and runs beside a bind that
    waits. Its `--state-dir` is the `--state-dir` of the command as run, `{bind_state_dir}` as the Action writes it
    and `/run/kestrike` where the command named none; name another directory than `{bind_state_dir}` in the
    escalation. An argument that is missing or outside its form ends the word with exit 2 and one line that names
    it, ahead of every read. Each other line is a read's, and the word exits 0 behind them. `record: refused:` with
    a path: the state directory is no absolute path, or it or a directory above it fails the check the tool holds
    its own state directory to, of owner, mode and file system; the word read no record, since the second shell's
    working directory can differ from the tool's and another user could have written the entry. A
    `record: refused:` line that ends in `could not be examined:` and an error names a path that a call of that
    check failed to read, as a state directory that does not exist. `record: none:`: the
    directory held no record at that read, and the read shows no device's state: a bind refused behind its count
    removes its record, and a block size it set can stand behind such a refusal ([What the code does](#what-the-code-does)).
    `record: unread:` with the reader's refusal: the word reads the record through the tool's own reader, and that
    reader refused it, as it refuses an entry that is no regular file, one above the tool's bound for a record
    (`MAPPINGS_BYTES`, 3276766), one that another user than root or the caller owns or that its group or others can
    write, whose line holds `Unruled` with the record's path, its owner and its mode, and a text the tool's
    parser refuses, a key on two lines among them; for a record that names
    one other format than this build reads, the line reads
    `record: unread: OtherVersion { record: <n>, build: <m> }`; a
    `kestrike-bind` that writes format `<n>` and answers `--version` prints `family=Mappings` with
    `writes=<n>-<n>`, a build from before that answer refuses `--version` with a usage line and exit status 2,
    and the binding's owner names the build that wrote the record; `record: unread: opening` with the
    directory names the open of the state directory, which failed behind the check of its path. The word then makes
    no further read. `record:` with `instance=`, `boot=`, `nvme.volume=`, `nvme.bdf=`, `eni.id=` and `eni.bdf=`: the
    reader took the record, and the line holds what it names, with `none` for a device it does not record.
    `boot now:` holds the running boot's ID; a `host:` line in its place says that the instance ID or the boot ID
    could not be read as the kernel's own, and the word reads no device behind it. The word then reads the
    controller's `driver` link and its `driver_override`, one line each, only where the record is of the running
    instance and boot and names the volume and the address given. For any other record it prints one line,
    `record: of another boot`, `record: of another instance`, `record: names no volume`, `record: names volume` or
    `record: names address`, which ends `no read of a device`: the record is another bind's or another boot's, or
    the arguments are not step 1's values; say so in the escalation. It reads the ENI's two lines only where the
    record names the ENI that `--eni` gave, and prints `record: names ENI` with `no read of its device` otherwise,
    for a bind that takes no ENI as well, and `record: names no ENI` with that ending where `--eni` was given and
    the record names none: say so in the escalation as well. The ENI's two lines are reads at the address the record
    names for it, and show the function that stands there at the read. Behind a device's two lines the word
    prints that device's `function:` line, which holds the mark that the record states for the device, the inode
    number of its function's directory as the bind read it, to the one the host shows at the address:
    `the one that the bind moved` where the two are equal, `another one than the bind moved` where they differ,
    as behind a detach and an attach inside the boot that gave the address to another function,
    `unread: the host shows no mark` where the word read none, as at an empty address or under a mount, and
    `unstated: the record states no mark` for a record of format 4. The word compares the marks only behind
    its check of the record's instance and boot, since a mark holds within its boot alone. Each line is a read of its own moment, and
    the tool can write between two of them: a `driver` line that holds `unread:` and ends in
    `No such file or directory` shows no driver link at its read, the device on no driver or no device at that
    address; one that ends in `/vfio-pci` or in the original driver shows the device there at its read, and an
    `override` line of `(null)` shows none written at its read. A line that holds
    `unread: a mount covers the entry`, or `unread:` with the mount table, is no read: the word reads a device's
    entry only where the shell's mount table shows no mount over it. A value that holds a blank, a control
    character, `=` or a quote prints inside double quotes with its control characters escaped, so `"(null) "` is an
    override of `(null)` and a blank behind it, and none of `(null)`. The kernel takes the device's lock to print an
    override, and a device that is stuck can hold that lock, so each of the two reads of a device runs in a process
    of its own inside the tool runner's bound of 30 seconds, with 5 more for its end: a line that holds
    `no answer inside the read's bound` names a read that was asked and did not return, as while a driver write in
    progress holds the lock, and the word goes on to its next line and ends. Where the word has not returned three
    minutes behind its start, leave that shell as it is and escalate from a third shell.
  - Each confirmation this Deviation waits for within `{bind_wait}`, another owner's operator's word that its
    `kestrike-bind` command returned, is a wait of its own,
    on the same clock, from the print of the refusal it answers to that operator's word. Step 4 states the
    waits behind an owner's refused attach.
  - `kestrike-bind: RecordChanged { state_dir: "<directory>" }`: a lookup of the mappings record of the other
    owner whose `--other-state-dir` is that directory found an entry and the tool's read of that record answered
    `NotFound`, as happens while that owner's bind or release runs, and the tool refused before any device
    write; run step 2 and this step again, with the same `--other-state-dir` arguments, once the other owner's
    operation has ended, as that owner's operator confirms when its `kestrike-bind` command returns. Where no
    bind or release of that owner was running, where its end is not confirmed within `{bind_wait}`, or where the
    refusal stays, escalate to `{escalation_owner}` with the output.
  - `kestrike-bind: Lock(Kind(WouldBlock))`: another holder has a lock the tool takes. Behind the line the tool
    prints `kestrike-bind: cause:`, which names the file `bind.lock` of the `--state-dir` and the commands that
    keep that lock until their process exits, and `kestrike-bind: remedy:`, which leaves `bind.lock` in place,
    names a further bind only behind a holder that is a bind or a release, and names no further release; where
    this item's acts differ from the remedy line, this item holds. The reads of this item,
    in the order in which they are typed, each with the answer that lets the reader go on; the sentences behind
    the list state what each answer shows:

    1. Read: `lock={bind_state_dir}/bind.lock`. It prints nothing.
    2. Read: `key=$(printf '%02x:%02x' $(findmnt -no MAJ:MIN --target "$lock" | tr : ' '))`.
       It prints nothing.
    3. Read: `grep " $key:$(stat -c %i "$lock") " /proc/locks`. One line
       `<n>: FLOCK  ADVISORY  WRITE <pid> <major>:<minor>:<inode> 0 EOF`, with `FLOCK` as the first word behind
       the line's number: go on with its `<pid>`. A line with `->` in that place is a request that waits for the
       lock and names no holder. More than one line of that form, or a line that fits none of these: the holder
       is unknown; read no process for it, stop no process and escalate with the output. No line of that form:
       the read settles nothing; stop no process and escalate with the output.
    4. Read: `ps -o pid,user,lstart,comm -p <pid>` and Read: `readlink /proc/<pid>/exe`. A program other than
       `kestrike-bind`, `kestrike-client` or `kestrike-soak`: the holder is not shown to be a bind, a release
       or a soak run; stop nothing, and escalate with the lock's line and their output.
    5. For one of those three programs alone, Read: `ps -ww -o pid,user,lstart,args -p <pid>`. A `kestrike-bind`
       line: wait for its return within
       `{bind_wait}`, then run step 2 and this step again. A `kestrike-soak` line: take
       Read: `grep -z -a '^KESTRIKE_MAPPINGS=' /proc/<pid>/environ | tr '\0' '\n'` for the escalation, wait for the
       run's return within `{bind_wait}`, then run step 2 and this step again, which end at the item on
       `AlreadyBound`. A `kestrike-client` line with `serve` or
       `start-fail`: stop nothing and go on at 6. Any other line: stop nothing, and escalate with the lock's
       line and the output of 4.
    6. Read: `ps -o unit= -p <pid>`. It prints the unit a client runs under.
    7. Read: `journalctl -b --no-pager -u {client_unit}`. Whatever it prints, the client's stop is unresolved:
       leave the process as it is, stop no unit, run no bind and no release, and escalate for the host's
       containment with the journal's line and the reads above.
    8. For a client whose `--mappings` names this directory's mappings file, and for a client whose `--state`
       is this directory and whose mappings stand in another one:
       Read: `ls -ln {bind_state_dir}`. Its output goes with the escalation.
    9. Where the lock is held with no client up and no bind or release running:
       Read: `ls -ln {bind_state_dir}/bind.lock`. Its output goes with the escalation: do not remove or replace
       `bind.lock`.

    The lock the tool takes first is that of
    `{bind_state_dir}`, the file `bind.lock` in that directory, which a bind and a release take ahead of their
    checks of the devices and of every driver write: a bind or a release of this owner that still runs holds it,
    and so does a hosted client of this directory, which keeps the lock until its process exits. `bind.lock`
    stays in its place while a process that may hold it runs: nobody and no cleanup removes it, moves it aside or
    replaces it then. The tool compares the name with the file it locked only while it takes the lock, so behind
    such a change the next bind, release or client start locks the file the name then holds. Each of them takes
    the lock of `{bind_state_dir}` itself behind the file's, so that start is then refused with the line of
    `DirectoryLockRefusal` below, while the holder keeps the directory's lock.
    A hosted client
    of `{bind_state_dir}` is a `kestrike-client` process with `serve` or `start-fail` whose state directory or
    whose mappings' directory is `{bind_state_dir}`: a start takes the lock of its mappings' directory and,
    where its state directory is another directory, that directory's lock as well. Read its holder by the
    device of the lock file's mount and the file's inode, as `/proc/locks` lists a lock: first
    Read: `lock={bind_state_dir}/bind.lock`, then
    Read: `key=$(printf '%02x:%02x' $(findmnt -no MAJ:MIN --target "$lock" | tr : ' '))`
    and Read: `grep " $key:$(stat -c %i "$lock") " /proc/locks`. The read prints each line of `/proc/locks`
    that holds that device and inode: the two hexadecimal
    numbers are the major and minor numbers of the device of the lock file's mount, which `findmnt` prints in
    decimal and `printf` writes as the listing does, so the lock of a file with the same inode number on another
    file system does not match. The listing names a lock under its mount's device: on an overlay mount over two
    file systems `stat` prints another device number for the file, and a key built from that number matches no
    line beside a live holder. A lock that a bind, a release or a client holds prints as
    `<n>: FLOCK  ADVISORY  WRITE <pid> <major>:<minor>:<inode> 0 EOF`, with `FLOCK` as the first word
    behind the line's number. Keep the lines of that form alone. A line with `->` in that place is a
    request that waits for the lock: its `<pid>` is the waiter's and names no holder.
    Where the read prints one line of that form, `<pid>` is the process that took the lock, and an open file
    it passed to another
    process keeps the lock after it has ended. Where it prints more than one line of that form, or a line
    that fits none of these, the holder is unknown: read no process for it, stop no process, and escalate to
    `{escalation_owner}` with the output. Read the process the listing names, its program first:
    Read: `ps -o pid,user,lstart,comm -p <pid>` and Read: `readlink /proc/<pid>/exe` print its PID, its user, its
    start time and its program's name and path, and no argument. Read it with its arguments only
    where that program is `kestrike-bind`, `kestrike-client` or `kestrike-soak`:
    Read: `ps -ww -o pid,user,lstart,args -p <pid>` then shows a bind or a release as `kestrike-bind`, a soak run as
    `kestrike-soak`,
    and a client as `kestrike-client` with `serve` or `start-fail` and its two options, `--state`
    for its state directory and `--mappings`
    for its mappings file. The options print as
    the command wrote them and establish no directory: a path of another spelling, a relative path, an option
    left out, a path that cannot be read and the path of a process in a mount namespace of its own can each name
    `{bind_state_dir}`, and `stat` reads a path in the operator's shell and not in the process that opened it.
    A soak run takes its state directory from its environment, so no word of its command line names it:
    Read: `grep -z -a '^KESTRIKE_MAPPINGS=' /proc/<pid>/environ | tr '\0' '\n'` prints the one variable that names the
    mappings file the run was started with, whose directory is its state directory, and no other variable of the
    process. The print is context for the escalation and settles no holder: the listing does. A soak run holds
    that directory's lock from its start to its exit.
    The listing names its process by the lock file's own mount and inode, so that process counts as a holder of
    this directory's lock whatever its options or its environment print.
    Read: `ps -o unit= -p <pid>` prints the unit a client runs under; a `start-fail` run in the foreground has
    no unit of its own and no unit journal. The lock has other holders than a bind, a release, a soak run and a
    `kestrike-client`: a service that hosts the client through the library holds the lock of its mappings'
    directory, and an owner's process holds the lock of its state directory. A holder that is
    not
    shown to be a bind, a release or a soak run is left as it is: stop nothing, and escalate to
    `{escalation_owner}` with
    the line and, of the process, what the next two sentences give. An escalation of this Deviation and the
    evidence carry that
    output for a process of `kestrike-bind`, `kestrike-client` or `kestrike-soak` alone, and of a
    `kestrike-client` line the words up to its `--` alone, as the Entry conditions state. Of a process of
    another program they carry the output of Read: `ps -o pid,user,lstart,comm -p <pid>` and of Read: `readlink /proc/<pid>/exe`,
    which are its PID, its user, its start time and its program's name and path, and no other word of its
    command line: such a program's arguments can hold a credential. Where the holder is a bind or a release,
    wait for its return within `{bind_wait}`, then run step 2 and this step again; where it has not returned,
    leave it running and escalate to `{escalation_owner}` with the line and that output.
    Where the holder is a soak run, wait for its return within `{bind_wait}` as well; where it has not returned,
    leave it running and escalate to `{escalation_owner}` with the line and that output. A soak that ran did so
    on the volume this directory's record binds, and that record
    stands behind its end: step 2 and this step, run again behind its return, then end at the line that starts
    `kestrike-bind: AlreadyBound: a mappings record exists in`, and that item holds. The soak's exit shows
    neither its verdict nor a clean detach; those go by the section on the soak's inputs, refusals and verdict.
    Where it is a client, stop no process as a way to this bind. A client whose `--mappings` names this
    directory's mappings file keeps the lock behind its admission only where that file records a network
    interface and no storage
    controller, as the record of a bind of an ENI alone does. A start refuses mappings that record a storage
    controller, as the record of a volume's bind does, ahead of every native stage, and gives the lock back; a
    start that finds no mappings file ends the same way. Ahead of its read of the mappings a start holds the
    lock as well, whatever they record, for as long as it waits for its state directory's lock, and no read
    from outside the process tells that hold from the hold of a client behind its admission. So the lock does
    not establish the directory's record. And a bind
    refuses with a line that starts
    `kestrike-bind: AlreadyBound: a mappings record exists in`, if it holds the directory's lock and finds an
    entry named `mappings` that is not a symbolic link. So behind the end of a client that stood behind its
    admission this step would
    refuse all the same: the directory's record is then that client's network
    interface, and a release there would restore that interface, remove its record and touch no volume. Run no
    release there, and escalate to `{escalation_owner}` for the host's containment, with the line, the reads
    above and the output of Read: `ls -ln {bind_state_dir}`, as a target that is not established. A client whose `--state` is this directory and
    whose mappings stand in another directory keeps the lock whatever this directory's mappings file records,
    and where none stands: the directory is then a client's state directory, and that client's end licenses no
    bind here either. Leave the client as it is and escalate to `{escalation_owner}` with the line, the reads
    above and the output of Read: `ls -ln {bind_state_dir}`. A client parks, in place of exiting, where its custody
    may not end: it keeps its memory and its locks, so that no other process takes memory the device may still
    write. As it parks it makes at most one attempt at one of two lines on its error stream, which a unit's
    journal can hold where the attempt was made and the stream took it. Each line is best effort, and even a
    write that the error stream took need not appear in the unit's journal. Behind either line the same attempt
    writes `kestrike: SIGKILL, another fatal signal or a unit's stop timeout ends this custody, and none of them proves the device contained`,
    and a parked client ignores SIGINT, SIGHUP and SIGQUIT, so the terminal's interrupt, hangup and quit end no
    park. The first,
    `kestrike: a stop of the client's dataplane stayed unproven or passed its deadline; custody stays held until the host is contained`,
    is the line of a client asked to contain: by its port behind a stop that stayed unproven, by a recovery of
    its transport that passed its deadline, or by the release's watchdog at a passed deadline. That client
    publishes no `end` record. Ahead of that line `kestrike-client` writes the native log of its
    environment's start, the drivers' probe report, on the error stream, as a best effort of at most two
    seconds: the journal can hold that log whole, in part or not at all, and the park follows in each
    case, with its one attempt at that line. The client begins no line of the log past those two seconds;
    the one line the stream was taking then can stand behind the park's line or inside it. The second,
    `kestrike: the client's network function may still reach memory: no stop of its port is proven, and the function is not shown stopped, which takes its bus mastering off and no request of its own pending; custody stays held until the host is contained`,
    is the line of a client that ended with no stop of its port proven and could not show its network
    function's bus mastering off and, read behind that, no request of the function's own pending.
    `kestrike-client` attempts its `end` record ahead of this park where its
    starter did not unwind, and the park stands also where the record's publication failed; a starter that
    unwinds parks with no attempt at the record. So a missing record shows either no attempt or a failed
    publication, and the custody is the same. In that record `failed=none` says that the start came
    up and `held=none` that the release ran to its end; neither says that the process ended. Each line is a
    reason to keep custody. The first does not show that the device
    failed to prove its stop: the release arms its watchdog behind the port's proven stop, so the first line can
    follow a proven stop. The second does not show a broken host: the start may not have been shown to control
    the function, in which case its own check read the function's command register and wrote nothing, though
    the environment's probe may have written to the function before it, a read of that register may have
    failed, or the function's bus mastering read off while a request of its own stayed pending or its
    pending requests could not be read.
    A release that holds ahead of the undo behind the port's own
    stop, where a pool refuses its release or the watchdog cannot be armed, ends with status 1 and neither line
    where the client's own clear of the function reads back and the function then shows no request
    pending. Where it does not, the client parks, with the
    second line as a best effort: behind its attempt at its `end` record where its starter did not unwind, and
    with no attempt at the record where it did. Each line is written at most once and possibly not at
    all: the parking thread skips its attempt where it cannot block `SIGXFSZ`, `SIGPIPE` and `SIGTTOU`, a line the
    error stream refuses is dropped, and a `start-fail` run in the foreground has no unit journal. So a journal that holds neither
    line shows nothing: silence does not show a client that is not parked. Read the unit's journal of
    the present boot,
    Read: `journalctl -b --no-pager -u {client_unit}`,
    so that a line kept from an earlier, contained boot is not read as an unresolved hold of this one. A client
    with either line in that read wrote that it keeps custody. A line of a park, or an `end` record of the
    client's run whose `held` names a stage, has the operator leave the holder alone and run no release; a
    `held` stage alone does not prove a park, since a `kestrike-client` start which returns with its release
    held ends its process with status 1 whatever stage its release held at. In each case the
    client's stop is unresolved.
    Leave that process as it is, and stop no unit: a stop of the unit can end the process at the unit's stop
    timeout
    with the device uncontained. Start nothing on `{bind_host}`, run no bind, run no release, and escalate
    to `{escalation_owner}` for the host's containment, with the journal's line and the reads above. A client
    whose state is not established is left the same way: this Deviation stops no client. By the Entry
    conditions' rule, the state of a client that runs is not established.
    A hosted client's start lays a mark of the boot, the entry `cell-unstopped` of `{bind_state_dir}`, ahead
    of its arena, and lifts it only behind a release that ran to its end with its network function out of
    reach. A client that parked, one whose release held and one whose process ended ahead of its release each
    leave that mark, and it stands once the process is gone. A later `kestrike-client` start that names
    `{bind_state_dir}/mappings`, under any state directory, then ends with status 1 and the line
    `kestrike-client: the mappings' directory: cell-unstopped holds this boot's id: a process may have taken this state directory's device in this boot, and no stop of it was proven; reboot the host before the next start`,
    with no record removed, no count read and no stage called, and a service that hosts the client through
    the library reads the same refusal from its start. That line is a reason to keep custody and lifts
    nothing: do not remove the file, which a start in the next boot removes itself.
    Where the line names `cell-unstopped.<pid>.aside` in the mark's place, hold it the same way: that
    entry stays in the next boot and no start removes it.
    A start there that reads it as another boot's id is refused by it only at a removal by a process of
    the same id; a start that cannot read the entry as such an id, or reads no boot id of the host, is
    refused by a line that names it.
    Put neither `{bind_state_dir}` nor a client's state directory back from a copy while the boot runs in
    which one of their processes ended, since a copy from ahead of that process's start holds no mark and the
    next start is admitted, and behind a restore of either reboot the host ahead of the first start.
    A start whose own state directory holds an `end` record that names a held stage, as the same unit's next
    start does where the held release published its record, ends first with that record's line,
    `kestrike-client: the state directory: its end record names run=<run>, whose release held at <stage>: that stop is unresolved, and a start begins here only once that record is gone`,
    which names no reboot; once that record is gone the mark still refuses the start, until the reboot.
    The mark refuses the starts that name this directory alone, so a host with clients under two such
    directories stays under the operator's rule: the host is rebooted before a further start.
    Where the lock is held
    with no client up and no bind or release running, do not remove or replace `bind.lock`: the next command
    would then lock a new file while the holder keeps the old one. Escalate to `{escalation_owner}` with the
    line and the output of Read: `ls -ln {bind_state_dir}/bind.lock` and, of the process, what this Deviation lets an
    escalation carry. Where
    the read prints no line of a held `FLOCK`, it settles nothing: the refused lock can be a device's, which the
    tool takes under
    `/run/kestrike-bind` behind this one, the listing can name the lock under another device or inode number than
    the read's key holds, or the holder let go between the refusal and the read. Stop no process on it, and
    escalate to
    `{escalation_owner}` with the output.
  - `kestrike-bind: Lock(Custom { kind: Other, error: LockNameRefusal { tries: 4 } })`: in each of its four
    tries the tool locked the file it had opened at `bind.lock` and then found another file, or none, under that
    name, so something on `{bind_host}` removes, moves or replaces the lock file again and again. The tool gave
    each lock back, holds none, and refused ahead of the checks of the devices and of every driver write. Do not
    remove or replace `bind.lock`, run no bind and no release, and escalate to `{escalation_owner}` with the line
    and the output of `ls -lind {bind_state_dir} {bind_state_dir}/bind.lock`, read twice.
  - `kestrike-bind: Lock(Custom { kind: WouldBlock, error: DirectoryLockRefusal })`: the tool took the lock of
    the file at `bind.lock` and then read another holder of the lock of `{bind_state_dir}` itself, a lock that
    a bind, a release and a client each place on the directory behind the file's. So the holder this line meets
    holds no lock of the file that `bind.lock` names now: the lock file was removed, moved aside or replaced
    under it, or it is a holder at its end, which gives the file's lock back a moment ahead of the
    directory's, or it is a second start that took another lock file at the same moment, in which case both
    gave way. The tool gave both locks back, holds none, and refused ahead of the checks of the devices and of
    every driver write. Run the command once more. Where the line repeats, do not remove or replace
    `bind.lock`, and read the holder by the device of the directory's mount and the directory's inode: with
    `dir={bind_state_dir}` and
    `key=$(printf '%02x:%02x' $(findmnt -no MAJ:MIN --target "$dir" | tr : ' '))`, as the item on
    `Lock(Kind(WouldBlock))` takes its key,
    `grep -lE "OFDLCK +ADVISORY +READ +-1 +$key:$(stat -c %i "$dir") 1 1" /proc/[0-9]*/fdinfo/*` prints a path
    `/proc/<pid>/fdinfo/<fd>` for each descriptor that holds the lock, and `<pid>` is a process that holds it.
    `/proc/locks` lists the same lock with `-1` in the place of a process, since the lock belongs to an open
    file and to no process. Where the holder is a bind or a release, wait for its return
    within `{bind_wait}`, then run step 2 and this step again. Every other holder is left as it is:
    escalate to `{escalation_owner}` with the line, the output of
    `ls -lind {bind_state_dir} {bind_state_dir}/bind.lock` and, of the process, what that item lets an
    escalation carry.
  - `kestrike-bind: Lock(Custom { kind: PermissionDenied, error: LockOwnerRefusal { owner: <n>, directory: <m> } })`:
    the file `bind.lock` of `{bind_state_dir}` belongs to user `<n>` and the directory to user `<m>`. The tool
    takes only a lock file that its directory's owner owns, whoever runs it; it took no lock, and the refusal
    comes ahead of the checks of the devices and of every driver write. Escalate to `{escalation_owner}` with
    the output of Read: `ls -lnd {bind_state_dir} {bind_state_dir}/bind.lock`.
  - The tool makes `bind.lock` with mode `0600`, where the directory holds none and the tool runs as the
    directory's owner. A lock file that an earlier build left at a wider mode, as `-rw-r--r--`, refuses nothing:
    the first bind, release or client start that opens the lock file sets it to `-rw-------`, ahead of its
    attempt at the lock, and goes on; one that finds the lock held has set the mode too. That change keeps out
    later opens only. A process of another user that opened the file while it stood at the wider mode keeps its
    descriptor, and through it can still take the lock for as long as it runs: a bind, a release and a client's
    start are then refused with `Lock(Kind(WouldBlock))`, and a client's `check` answers `check:running` with no
    start up. So where Read: `ls -ln {bind_state_dir}/bind.lock`, read ahead of the first bind, release or client
    start by this build, showed another mode than `-rw-------`, or where the mode the file stood at is not
    known, show behind that first command that no other process has the lock file open. Make the read as root,
    in the host's PID namespace, with no bind, no release, no client and no soak run of this directory running,
    and first read which processes of the three programs run:
    Read: `ps -ww -C kestrike-bind,kestrike-client,kestrike-soak -o pid,user,lstart,args` prints one whole line for
    each. No line's directory is established from outside the process: an option prints as the command wrote it,
    and a path names what stands there for the shell and not what the process opened. So
    each line counts, whatever its options print. For a `kestrike-bind` line, wait for its return within
    `{bind_wait}` and run the read again; where it has not returned, escalate to `{escalation_owner}` with
    the line.
    A `kestrike-client` line with `serve`, `start-fail` or `stop`, or one whose words cannot be read, is read as
    the Entry conditions read it, whatever its directories: make no read of the lock file's descriptors, leave
    the process as it is and escalate the host to `{escalation_owner}` for containment, as the client branch of
    this Deviation states. A `stop` line runs the words it was given, as a client unit's stop is given. For a
    `check` line, wait for its return within `{bind_wait}` and run the read again;
    where it has not returned, escalate to `{escalation_owner}` with the line,
    and stop nothing. A `kestrike-client` line with a request word is read as a `check` line is, and a
    `loaded-stop` among them asks the served start of its `--state` for its stop: that start's own `serve`
    line is read as the Entry conditions read it. A
    `kestrike-soak` line is escalated to `{escalation_owner}` with the line: a soak
    run takes its mappings file from its environment. This passage stops no client and no other holder. Where
    the read of the
    processes prints its heading alone, with exit status 1, as it does where no process of the three programs
    stands,
    the read is
    Read: `set -- /proc/[0-9]*/task/[0-9]*/fd; find -L "$@" -maxdepth 1 -samefile {bind_state_dir}/bind.lock; echo "exit $?"`:
    it prints one line `/proc/<pid>/task/<tid>/fd/<n>` for each descriptor that a task holds on the lock file,
    and behind them the line `exit 0` where the scan read each table it listed with no error. An error line of
    `find` that names a path under `/proc/<pid>/` and ends `No such file or directory` is of a task or a
    descriptor that ended between the shell's listing and the scan, and says nothing against the read: where
    every error line is of that form, the last line reads `exit 1`, and the read is made. A read that prints
    `exit 0` alone, or such error lines and `exit 1` alone, shows no descriptor in the tables it read, each as it
    stood when the scan reached it, and clears no client. Any other error line, another status than those two or no `exit` line leaves
    the read unmade: run it once more, and where it ends so
    again, escalate to `{escalation_owner}` with the output. The scan reads the status of each file that a task
    holds open, so one file on a mount that does not answer holds it: a read that has not returned within
    `{bind_wait}` is a read that cannot be made, and it is run no second time; escalate to
    `{escalation_owner}` with what it printed. The printed status is the scan's own, and the scan
    covers the task directories that the shell could list: one that the shell cannot list drops out of the
    pattern with no word. So make the read behind Read: `ls /proc/[0-9]*/task > /dev/null; echo "exit $?"`, which
    lists each process's task directory and prints an error for one it cannot list. That listing shows that
    each task directory could be listed and nothing more: a task whose own directory the shell cannot enter,
    as under a security policy of the host, drops out of the scan's pattern with no word while
    both commands exit 0. An error line there that names a `/proc/<pid>/task` and ends
    `No such file or directory` is the line of a process that ended between the pattern's
    expansion and the listing, and where each error line is of that form the listing stands, with
    its `exit 2`. Any other error line, and another status than 0 with no error line, makes
    the read of the descriptors one that cannot be made, and the direction for an
    unmade read applies. The `set` expands the pattern ahead of the read's start, so the read's own
    `find`, which holds the file while it runs, is not among the tasks it reads. For a line, read the
    process's program first, with Read: `ps -o pid,user,lstart,comm -p <pid>` and Read: `readlink /proc/<pid>/exe`,
    and read it with its arguments, by Read: `ps -ww -o pid,user,lstart,args -p <pid>`, only where that
    program is `kestrike-bind`, `kestrike-client` or `kestrike-soak`. This read
    stops no holder, whatever program it runs. Keep each line it prints, other than the line of a
    `kestrike-bind`, with what this Deviation lets an escalation carry of the process, and
    escalate to `{escalation_owner}`; do not remove or replace `bind.lock`. A holder under another name than the
    three programs can keep a device, as a service that hosts the client through the library and an owner's
    process do, and the end of such a process can free memory that its device still reaches. For the line
    of a `kestrike-bind`, wait for its return within `{bind_wait}`
    and run the read again; where it has not returned,
    escalate to `{escalation_owner}` with the line.
    The read visits the descriptor tables of the tasks one after another, each as it stands when the
    scan reaches it, and not all at one instant: a descriptor that moves from a table the scan has yet
    to read into one it has read is not seen. As step 2's read, it does not see a
    descriptor in flight between two processes, a task the host is still starting or started behind
    the pattern's expansion, the child of a task that ended during the scan among them, and a ring's
    registered file.
  - `kestrike-bind: Lock(Custom { kind: PermissionDenied, error: ... })` with one of five texts, each ahead of
    the checks of the devices and of every driver write, and each with no lock held behind it. The first is
    `the directory of user <m> holds no lock file bind.lock, and user <n> makes none there`: the directory holds
    no lock file and belongs to another user than the one the tool runs as, and the tool made none; only the
    directory's owner makes the lock file, by a bind, a release or a client's start of its own.
    `the lock file bind.lock has <k> names, and a lock file has one`: `bind.lock` is a second name of another
    file, whose mode the tool left as it stood.
    `the lock file bind.lock stands on another mount than its directory`: a mount covers the entry.
    `the lock file bind.lock reads mode <mode> behind its change to 600`: the file system took the change of
    mode without an error and did not make it, and the tool gave the lock back. A text that ends
    `is the kernel's overflow user ID`: the directory's owner reads as the ID under which the kernel shows every
    user that the shell's user namespace does not map, and the tool opened no lock file. For each of the five,
    do not remove, replace or give away `bind.lock`: escalate to `{escalation_owner}` with the output and that
    of Read: `ls -lind {bind_state_dir} {bind_state_dir}/bind.lock`.
  - `kestrike-bind: AlreadyBound: a mappings record exists in "<directory>"; the requested bind of volume "<volume>" was not performed`:
    the state directory holds a mappings record, its file `mappings`, and the tool refused ahead of its checks of
    the devices and of every driver write (`Binder::bind` in `bind/binder.rs`). `<directory>` is the `--state-dir`
    this command named and `<volume>` its `--volume`; the line of a bind of an ENI alone names no volume. The
    refusal shows that a record stands there and that this bind was not made. The tool read no record for it, so the
    refusal does not show which device the record names, which driver that device is on, or that the bind which
    wrote the record ran to its end. Where `--state-dir` named another directory than `{bind_state_dir}`, give
    `{bind_state_dir}`. The reads, the bind over the record and the two releases of this item, in the order in which they are typed, each
    with the answer that lets the reader go on; the sentences behind the list state what each answer shows:

    1. First read whether a bind of `{bind_state_dir}` on this boot ended with no line or passed
       `{bind_wait}`. This step's Evidence in `{evidence_store}` and each escalation that stands open show
       such a bind by hand, and where the unit `kestrike-bind.service` is installed,
       `journalctl -b --no-pager -u kestrike-bind.service` shows each run of this boot, a killed one among
       them (What each end means). Such a bind shows: the entry counts as one of a bind that ended with no
       line, and the item **A bind that ended with no line** of [this Deviation](#step-3-bind) holds,
       whatever a read prints. None shows: make item 2's read, and take the first of the three cases
       below that holds.
       The read ends `record: of another boot: no read of a device`: this entry asks for no kept output,
       since the reboot returned each device to its kernel driver, whatever ended the bind that wrote the
       record. Go on at 2.
       The last bind or release of `{bind_state_dir}` in this boot, one that refused with `AlreadyBound` or
       `EarlierRecord(ThisBoot)` apart, printed a line that opens `kestrike-bind: mappings failed:`: each
       device that is present stands on its kernel driver, and the record alone is left. Make item 2's
       read with the `nvme.bdf=` address of its `record:` line, and with `--eni` and that line's `eni.id=`
       where it names one. `record: none:`: begin this step again at step 1. Each address shows one of
       three, a `driver:` line that ends in `/nvme` or `/ena` beside a `function:` line that reads
       `the one that the bind moved`, a `function:` line that reads `another one than the bind moved`, or
       a `driver:` and an `override:` line that both hold `unread:` and end in
       `No such file or directory`: run item 3's command once, under its two prerequisites and with item
       2's hold. `released`, or the skip's line of the Rollback, and exit 0: begin this step again at step
       1. Any other read or end, `mappings failed` once more among them: make no further release, start no
       bind in that directory, and escalate.
       Otherwise read the kept output of the bind that wrote the record, in this step's Evidence.
       Where a run of the unit `kestrike-bind.service` wrote the record, that output is the run's lines in
       the journal of its boot: `journalctl --list-boots` numbers the boots, and
       `journalctl -b <number> --no-pager -u kestrike-bind.service` prints the lines. Keep them in this
       step's Evidence first. A journal that does not reach back to that boot is an output that nobody
       holds.
       The kept output holds that bind's `bound` line, whose `nvme` binding names the volume that this bind asked for, or
       the volume that stood in this directory ahead of it: the entry is from a bind that ended with a
       line; go on at 2.
       Nobody holds that output: the entry counts as one of a bind that ended with no
       line, and the item **A bind that ended with no line** holds.
    2. Read: `kestrike-inspect bind-record --state-dir {bind_state_dir} --volume "$id" --address "$bdf"`, with
       `--eni` and the refused command's `--eni` value where it gave one. Where `id` or `bdf` is empty in this
       shell, give `{volume_id}` and the address of the kept `bound` line, the `bdf` of its `nvme` binding;
       where that line holds none, escalate. Keep every other bind, release and client start off
       `{bind_state_dir}` from this read until the bind over the record, or item 3's release, and item 4's
       where it is made, has returned;
       where that cannot be kept, make
       no release and escalate. Exit 0 with the Expected invariant's
       five lines, or eight with `--eni`, each `driver:` line ending in `/vfio-pci` and each `function:` line
       reading `the one that the bind moved`: the record's bind is in place; go on as
       behind a bind that met its Expected invariant. Exit 0 with five lines, or eight with `--eni`, where a
       `function:` line reads `another one than the bind moved`, whatever the `driver:` line of that address
       holds: the bind does not stand, since the function that it moved left that
       address and another stands there. Under item 3's two prerequisites and its hold, run item 3's command:
       the release writes nothing at that address, prints for it the skip's line, which ends
       `and whose address another PCI function holds, and removed the record`, beside a skip's line for
       the record's other address where its function left as well, and exits 0; then begin this
       step again at step 1. Any other end of that release: make no further release, start no bind in that
       directory, and escalate. Exit 0 with a last line
       `record: names address <address>, not <the address given>: no read of a device`, where step 1 of
       this run named the volume's controller at the address given: the volume left the recorded address
       inside the boot and stands at another. Make the read once more with `<address>`. Its `function:`
       line reads `another one than the bind moved`: as above. Its `driver:` and its `override:` line of
       that address both hold `unread:` and end in `No such file or directory`: the function that the bind
       moved left the host. Run item 3's command as behind `another one than the bind moved`; the skip's
       line then ends `has left the host, and removed the record`. Any other answer of the second read:
       escalate. A `function:` line that reads `unstated: the record states no mark` is the
       line of a record of format 4: the read does not show whose function stands at the address, and the
       `driver:` lines alone decide, as above. Exit 0 with three lines, the last
       `record: of another boot: no read of a device`: where the `nvme.volume=` of the `record:` line is
       `{volume_id}` in its `vol-` form, its `eni.id=` is this bind's ENI, or `none` for a bind that takes
       none, and the volume is attached to `{bind_host}`, bind over the record, as the sentences behind
       this list state, in the place of items 3 and 4. Otherwise go on at 3. Any other answer: make no
       release, start no bind in that directory, and escalate.
    3. First meet the two prerequisites of this release, and run no release without both: the checks of the
       unit `kestrike-bind.service`, where `/etc/kestrike/bind.env` names `{bind_state_dir}`, which the
       sentences behind this list state, and
       the vouch for the directory that the Rollback sets ahead of every release, which runs here from item
       2's read.
       Only under the conditions the Rollback sets ahead of every release, with the hold of item 2 kept, and
       as the next command of this shell:
       `kestrike-bind --release --state-dir {bind_state_dir}`, with `--other-state-dir {other_state_dir}` for
       each other owner's state directory that the operator file names now.
       `cleared the record of the earlier boot <boot>`, with the `boot=` value of item 2's `record:` line, and
       exit 0: take each kept staging entry through its
       item, then run step 2 and this step's bind again, but for a `{volume_id}` that was detached and
       stays detached: make no bind then, as item 4 states. Any other end, `released` among them: make no further
       release, start no bind in that directory, and escalate, but for the one refusal of item 4.
    4. Only behind item 3's release where it printed `kestrike-bind: Mappings(Boot)` and a `cause:` line that
       reads `no PCI pair that could be read` for the device at the `nvme.bdf=` address of item 2's `record:`
       line, and only for a record whose volume, the `nvme.volume=` of that line, was detached from
       `{bind_host}` and stays detached: the attachment listing,
       `aws ec2 describe-volumes --profile {ec2_read_profile} --region {region} --volume-ids <that volume's ID>`,
       shows no attachment of it to the instance of `{bind_host}`, or the call ends with
       `InvalidVolume.NotFound` and `{escalation_owner}` confirms that the volume was deleted. An operator
       without the profile runs the call as the second form of step 1's read does. Under item 3's two
       prerequisites and its hold, as the next command of this shell:
       `kestrike-bind --release --volume <that volume's ID> --detached --state-dir {bind_state_dir}`, with
       the `--other-state-dir` values of item 3. `cleared the record of the earlier boot <boot>` and exit 0:
       take each kept staging entry through its item. Where this step binds another volume than the
       detached one, run step 2 and this step's bind again. Where it names the detached volume, make no
       bind: the directory is free for another volume, which `{escalation_owner}` names. Any other end:
       where the cause names the address of a controller that carries the recorded serial, the volume is
       on the host: run no release, and where it is to be bound, run step 2 and this step's command with its
       `--other-state-dir` values, with `--earlier-boot` and with the record's devices. Where it is not
       to be bound, and behind every other end, make no further release, start no bind in that directory,
       and escalate.

    A release of this list with no confirmed return within `{bind_wait}` of its start, on the operator's
    clock, has no end to read: leave its process as it is, signal nothing, run no second release, start no
    bind in that directory and keep item 2's hold. Take this step's Timeout read from a second root shell,
    and escalate to `{escalation_owner}` with the command as run, its start time, the time waited and that
    read's output. Give a result that comes later, with its output and exit status, to
    `{escalation_owner}`, who rules on it: it takes no answer of this list, `released`, the skip's line and
    `cleared the record of the earlier boot <boot>` at exit 0 among them, and opens no bind.

    The entry is from a bind that ended with a line where that bind's kept output, in this step's Evidence,
    holds its `bound` line: the tool writes `bound` behind its last device write alone
    (`Binder::bind` in `bind/binder.rs`). Where nobody holds that output and neither of entry 1's two cases
    ahead of it holds, the entry counts as one of a bind that ended with no line, and so it does, whatever a
    read prints, where this step's Evidence, an escalation that stands open or the unit's journal of this
    boot shows a bind of
    `{bind_state_dir}` on this boot that ended with no line or passed `{bind_wait}`: the record can be that bind's,
    the items above on a bind with no line hold, and their escalation rules on the record. Where that output is
    held, make this step's read of the record and its devices, as its Expected invariant gives it, as root in step
    1's shell: Read: `kestrike-inspect bind-record --state-dir {bind_state_dir} --volume "$id" --address "$bdf"`, with
    `--eni` and the refused command's `--eni` value where it gave one. Where `bdf` is empty in that shell, as it
    is where step 1 ran behind the bind or the shell of steps 1 to 3 is gone, take the address from the kept
    `bound` line of that bind, the `bdf` of its `nvme` binding, and make the read with `{volume_id}` and that
    address; where that line holds no address, escalate to `{escalation_owner}` with the refusal. The record
    is no source of the address the read holds it to, but in entry 1's read behind `mappings failed` and in
    entry 2's second read, which show what stands at the recorded address and not that a bind stands. Make no release and start no bind in that
    directory on this refusal, whatever the read prints, but for the bind over the record of another boot
    and the releases of this list: entry 1's behind `mappings failed`, the one of a record whose
    `function:` line reads `another one than the bind moved` or whose function left the host behind a
    volume that stands at another address, and the two of a record of another
    boot. Where the read exits 0 and prints the Expected invariant's
    lines and no other, five for a command without `--eni` and eight for one with it, each `driver:` line ending in
    `/vfio-pci` and each `function:` line reading `the one that the bind moved`, the bind stands: the record is one the tool's reader takes, of this boot of this instance, it names
    the volume, the address and the ENI that this command asked for, each device it names is on `vfio-pci`, and
    the function at each address is the one whose mark the bind recorded.
    Keep the refusal and the read's output in this step's Evidence beside the bind's kept output, and go on as
    behind a bind that met its Expected invariant.
    Where the read exits 0 and a `function:` line reads `another one than the bind moved`, whatever the
    `driver:` line of that address holds, the
    bind does not stand: the function that the bind moved left its address, as a volume that was detached
    inside the boot does, and another function stands there, which another owner's bind or another program
    can have moved to `vfio-pci`. The release of this record passes over that address by the rule that the
    Rollback states for a record of format 5: it takes no device lock there, asks no other owner's record
    about it, writes nothing at it, restores each other recorded device and removes the record. Behind its
    skip's line and exit 0 this step begins again at step 1, with no name or address of its earlier run.
    A `function:` line that reads `unread:` shows no mark at its read and is no answer of this list: escalate.
    Where the read exits 0 and prints three lines and no other, its `record:` line with the record's fields,
    `boot now:` and `record: of another boot: no read of a device`, the record is one the tool's reader takes, of
    this instance and of another boot than the running one, as a reboot leaves it in a state directory that it
    keeps, whichever volume, address or ENI it names. A bind of this boot can have written it: a run of
    `kestrike-bind --earlier-boot` that refused behind its own record puts a record of the earlier boot's ID in
    its place, at the addresses it resolved (The bind at boot). No bind of this boot stands behind it either
    way. Where the record names this bind's devices and the volume is attached, the way on is the bind over
    the record: run step 2, and then this step's command with `--earlier-boot` and each other option as this
    step gives it, `--other-state-dir` among them. That bind finds each device by its serial or its ENI ID,
    at whatever address it stands, and puts its own record in the place of the earlier boot's ahead of its
    first driver write (`Binder::bind_earlier` in `bind/binder.rs`). It prints
    `cleared the record of the earlier boot <boot>` and then `bound`, and exits 0: go on as behind a bind
    that printed `bound`. With the option, six refusals of the identity exit 75 where the plain bind exits
    1, `identity: not-found` among them, as for a volume that is not attached: each wrote no driver file and
    left a record of the earlier boot, and the same command can pass later (`kestrike-bind --help` lists the
    six). `EarlierRecord(Devices)` at exit 1: the record names another kind, another serial source or
    another ENI than the command; go on at item 3. Every other refusal has its item in this Deviation.
    Where the unit `kestrike-bind.service` is installed for `{bind_state_dir}`, make that bind as a start of
    the unit by hand (The bind at boot). A run of the command by hand in its place stands under the unit's
    checks below and leaves a record of this boot: each later start of the unit in this boot refuses it
    with `EarlierRecord(ThisBoot)`, and no unit of `{namespace_units}` takes a start until a boot whose run
    of the unit exits 0. Where the record names other devices, or its volume was detached and stays
    detached, a release is the way on: over such a record the Rollback's command restores no device and
    writes no driver, override or network
    state. Where the unit `kestrike-bind.service` is installed and `/etc/kestrike/bind.env` names
    `{bind_state_dir}` as `KESTRIKE_BIND_STATE_DIR`, run that command only while
    `systemctl show kestrike-bind.service -p ActiveState` prints `failed` or `inactive` and
    `systemctl list-jobs kestrike-bind.service` prints `No jobs running.` or `No jobs listed.`: under
    `activating` a run of it is in progress or pending, and a unit whose start job waits reads `inactive` as
    well (The bind at boot). A run that binds in between writes a record of this boot, whose devices that
    command would return to their kernel drivers. For every other directory the unit's state sets no
    condition: a run of the unit binds in the directory of its file alone, so on a host whose unit bound the
    first owner and reads `active`, a second owner's bind over its record and its release go on. Ask first for the vouch for the directory that the Rollback
    sets ahead of every release: it runs here from the read of the record, and the Rollback states its reason
    and what follows where it is not given.
    Keep every other bind, release and client start off `{bind_state_dir}` from the read until that command
    has returned, and run it under the conditions the Rollback sets ahead of every release, as the next command of
    that shell:
    `kestrike-bind --release --state-dir {bind_state_dir}`, with `--other-state-dir {other_state_dir}` for each
    other owner's state directory that the operator file names now. Where it prints
    `cleared the record of the earlier boot <boot>` on standard output,
    with the `boot=` value of the read's `record:` line, and exits 0, the record is gone and the directory's
    `bind.lock` and `soak-store` stand: take each staging entry that it printed a kept line for through the item
    on a kept staging entry, and then run step 2 and this step's bind again. The release clears the record only
    where the record's boot ID and the host's have the kernel's form and each device the record names stands at its
    recorded address on its kernel driver, `nvme` for a controller and `ena` for an ENI, with PCI IDs the record
    admits. A release that refuses with `Mappings(Boot)` kept the record byte for byte, and its cause names the
    boot ID's form or the device with the PCI IDs and the driver the release read, as for a device bound to
    `vfio-pci` again. A cause that reads `no PCI pair that could be read` at the controller's address shows
    that the release read no function there, as behind a detach of the record's volume ahead of the reboot,
    and no release without `--detached` clears such a record while the address stays empty. Item 4's
    release is the act for it. With `--volume` and `--detached` the release takes the operator's word that
    the volume is detached and holds it to the host: it clears the record, with no driver write and with the
    same cleared line, where the kernel's listing of PCI functions holds no entry of the recorded address,
    certified as for a controller that left inside the boot (the Rollback), and the look that a bind makes
    for a serial finds no controller of the recorded serial among the host's controllers, each read for its
    serial under a whole `/sys` (`check_clear` in `bind/binder.rs`). It refuses with `Mappings(Boot)` and
    keeps the record where a controller carries that serial: the cause names that controller's address, the
    volume stands on the host and is not detached, and where it is to be bound again, step 2 and this step's
    bind with `--earlier-boot` bind it where it stands, over the record. Where that controller fails a later
    check of the look, the cause names the look's end, and that bind refuses at the same check: escalate.
    It refuses the same way where the
    look ended otherwise than with `not-found`, as under a mount over the controller listing or beside a
    controller whose serial does not read, and where a function that the clear does not admit stands at the
    address. The look reads the controllers on `nvme` alone: a controller on `vfio-pci` or on no driver shows
    no serial, which is why item 4 asks the attachment listing first. A controller of the recorded PCI IDs
    that the provider places at the recorded address, whichever volume it serves, lets item 3's release
    clear the record with no `--detached`: in the runs of 2026-12-28 ([What has been run](#what-has-been-run))
    each attach to the running instance took the first free address of one row of addresses, whatever its
    device name, so a volume attached while the recorded address stood free took it,
    and the release of the first volume then printed the cleared line and exited 0 with no driver write.
    Which address an attach takes is the provider's, and this item attaches no volume for it.
    The release reads the record anew under its own lock, and the read ahead of it holds nothing
    at that moment: where a bind of this boot put its record there in between, the release restores that record's
    devices and prints `released`. So where the other binds, releases and client starts cannot be kept off the
    directory, make no release and escalate to `{escalation_owner}` with the read's output; and where the release
    of item 3 or of item 4
    ends any other way than with the cleared line and exit 0, `released` among them, make no further release, start
    no bind in that directory, and escalate to `{escalation_owner}` with the read's output, the release's output
    and the bind's refusal; item 4's release behind item 3's refusal is the one further release.
    Outside entry 1's read behind `mappings failed` and entry 2's second read, any other result of the read licenses nothing: a `record:` line that ends `no read of a device` or
    `no read of its device`, as for a record of another volume, another address, another ENI or
    another instance; `record: unread:`, as for a record that holds a key twice; `record: refused:` or
    `record: none:`; a `host:` line; a `driver:` line that holds `unread:` or `no answer inside the read's bound`,
    or that ends otherwise than in `/vfio-pci`, as for a device on `nvme`, on `ena` or on no driver; a count of
    lines other than three, five or eight; another exit status than 0; or a word that has not returned three minutes
    behind its start. Make no release, start no bind in that directory, and escalate to `{escalation_owner}` with
    the bind's refusal and the read's whole output, which holds both reads, of the record and of each device's
    driver; behind a word that has not returned, leave its shell as it is and escalate from another. A record
    of this boot whose controller's `driver:` line holds `unread:` is what a detach of the volume inside the
    boot leaves, among other states: but for entry 2's second read, behind which step 1 named the volume at
    another address, this step makes no release over it, and where a detach of
    [RB-retirement step 7](RB-retirement.md#step-7-detach-a-stray-attachment-that-no-entry-binds) stands behind
    it, that step names the release, which `{oncall}` requests and `{approver}` approves apart from the
    detach, and runs it over a record that names no ENI alone: over a record that names an ENI its mark
    stands. Behind this
    refusal the
    tool prints a `remedy:` line that names a release, `kestrike-bind --release` with this directory and with
    `--other-state-dir` for each other owner's state directory, for a record that names this bind's devices and no
    other with their dataplane stopped. This step runs that release in the cases that entries 1 and 2 of
    the list name and in no other, and its fix holds over the remedy line:
    that release names no volume: it takes the directory alone, reads the record that stands there under its own lock
    and attempts to restore the devices that record names, and no read a person makes ahead of it holds at that moment.
    Whether that
    release is made in any other case is the escalation's to rule, except behind a detach of RB-retirement step 7, where that
    step's request, approval and mark hold. The other releases this step runs behind `AlreadyBound` are the two
    above, of a record of another boot, which the same remedy line names for a binding of an earlier boot,
    beside the bind with `--earlier-boot` for a record that names this bind's devices, and
    which restore no device.
  - **A kept staging entry.** A line
    `kestrike-bind: owner lock: kept the staging entry "<name>" in <directory>: <cause>; see RB-bind-volume step 3`
    on standard error, also behind `kestrike-soak:` or `kestrike-client:`: a sweep left an entry at a
    staging name ([step U1](#step-u1-move-an-earlier-builds-record-before-an-upgraded-process-first-takes-the-directorys-lock)), which refuses each later write of its record. A bind or a release is
    judged by its `bound` or `released` line, by the skip's line of this step's Rollback, or by its
    refusal's line, with its exit status, wherever a
    kept line stands among its lines. A line `removed the staging entry "<name>" in <directory>: <proof>`
    beside it reports an entry the sweep removed and is not this item's line: the entry is gone and nothing
    is moved for it. Neither is a kept line of `mappings.tmp` that ends at `its read failed: ` with one of
    the three texts of a mount behind it,
    `the file mappings stands on another mount (mount ID <m>) than its directory (mount ID <n>)`,
    `the kernel reports no mount ID for the file mappings or for its directory` or
    `the mount of the file mappings or of its directory could not be read: <error>`: the `mappings` beside
    the entry was not shown to stand on the directory's mount. Where a report of the refused command holds
    such a cause for an entry, at its end or ahead of another entry's cause, run this item's command for no
    entry of that directory or of its `soak-store`, start no process that takes the directory's owner lock
    ([step U1](#step-u1-move-an-earlier-builds-record-before-an-upgraded-process-first-takes-the-directorys-lock)), and escalate to `{escalation_owner}` with the line and the tool's whole output. A
    kept line that ends at its cause, `its open failed:` and then
    `the file <name> stands on another mount (mount ID <m>) than its directory (mount ID <n>)`,
    `the kernel reports no mount ID for the file <name> or for its directory` or
    `the mount of the file <name> or of its directory could not be read: <error>`, names no step: the sweep
    holds an entry to its directory's mount ahead of every read of its bytes, and this entry, or the file
    that its open for reading reached, was not shown to stand there, as where a mount covers the entry's
    name. Run this item's command for no entry of that directory or of its `soak-store` and escalate to
    `{escalation_owner}` with the line. Read a kept line behind `kestrike-soak: soak watermark:` by its end
    ahead of this item's command: the passage below on a kept `watermark.tmp` of `soak-store` gives the four
    ends, and three of them take no run of the command. For any other, with its
    binary ended, run as root or as the directory's owner `kestrike-bind --move-kept --state-dir <dir>`,
    where `<dir>` is the absolute path of the directory that the line's opening names, taken from that
    command's own arguments: `{bind_state_dir}`, also for its `soak-store`; the directory of the client's
    `--mappings` file behind `kestrike-client: the mappings' directory:`; or the client's `--state` behind
    `kestrike-client: the state directory:` and `kestrike-client: --state:`.
    The command holds the directory's lock from its first read to its last sync, so nothing is masked or
    stopped, and moves each entry at a staging name, a whole staged `watermark` apart, to a `.legacy` name
    (`kestrike-bind --help`). A kept line whose cause reads
    `a whole record of another volume than the record beside it` names a whole `mappings.tmp` of another
    volume than the directory's `mappings`: it goes through this item as every kept entry does, and its
    output goes to `{escalation_owner}` as well, with the volume each of the two files states. Where the
    cause reads `bytes its record's proof refuses` or `<n> bytes, past its record's bound` and the entry's
    `moved` line reads `regular file`, the binary's user and `names 1`, the entry is a file of that user
    with one name, which a write cut by a power loss under an earlier build leaves. A
    `watermark.tmp` of `soak-store` with the first cause is such a cut file, a file of a watermark format that
    the binary does not read, or a whole watermark whose layout or whose `watermark` beside it the sweep's proof
    refuses. A whole `watermark.tmp` that a build of either watermark format the binary reads left between its
    link and its rename prints no kept line where the sweep removes it: a table with no mark beside a
    `watermark` that loads, is missing or is refused for what it is or holds, with nothing written back; a record's table beside a `watermark`
    that loads, and a conversion's table beside a `watermark` that holds its marks in its slot count, each once
    the `watermark` is written back and synced. A table with no mark beside a `watermark` of a version the
    binary does not read is kept with the first cause. Beside a `watermark` whose read failed it is kept with
    the cause `its read failed: the log "watermark" beside it was not read: <error>`, and beside one that the
    binary did not hold to its directory's mount with `its read failed:` and the mount's text, as
    `the file watermark stands on another mount (mount ID <m>) than its directory (mount ID <n>)`. A `watermark.tmp`
    that holds bytes at another mode than 0600 is kept with the cause `its read failed: invalid data`, whatever it
    holds: the record writer links a stage at mode 0600 alone. Behind a kept `watermark.tmp` of
    `soak-store` the run loads the `watermark` beside it once, and that one load picks the end of the kept
    line behind `kestrike-soak: soak watermark:`. Where the step behind the entry's cause is
    `see RB-bind-volume step 3` alone, as in `bytes its record's proof refuses; see RB-bind-volume step 3`,
    the build read the `watermark`'s state (it loads, it is missing, or the build refuses it for what it is
    or holds), and the entry goes through this item's command, also where the cause names a `watermark` that
    is missing, does not load or failed its write-back or its sync. Where the step reads
    `the watermark beside it states format version <found>, this build reads versions 2 and 3: keep both files in place and run the binary that wrote the watermark; where that binary keeps the entry as well, see RB-bind-volume step 3`,
    the header of the `watermark` states a version that this build does not read, which shows nothing of
    the rest of the file: make no move, keep both files in place and run first the binary
    that wrote the `watermark`, which reads it or names its damage. The deployment's record of the builds
    run over `{bind_state_dir}` names that binary; where it names none, or that binary refuses the
    `watermark`, escalate to `{escalation_owner}` with the line. Only an entry that that binary's own run
    keeps as well, by its own kept line, goes through this item's command, and the binary of the refused
    run is started again only behind that. Where the line ends
    `keep both files in place: the read of the watermark beside it failed and told no format version: <error>`,
    the run could not read the `watermark`, which shows neither damage nor another build's file: make no
    move, change no mode, restore nothing, start the binary no further and escalate to
    `{escalation_owner}` with the line. Where the line names a mount, the `watermark`'s behind the entry's
    cause, as `the file watermark stands on another mount (mount ID <m>) than its directory (mount ID <n>)` does, or the entry's own in
    its cause, as `its open failed: the file watermark.tmp stands on another mount (mount ID <m>) than its directory (mount ID <n>)`
    does, and ends with the words on `findmnt`, the run did not hold that file to its directory's mount:
    make no move and escalate to `{escalation_owner}` with what the line asks for. The
    command reads no format version of the `watermark` and moves an entry beside a `watermark` of a version
    it does not read as it moves any other: the reading of the line's end is this item's. A lab build's `reset` removes each regular file of `soak-store`
    and each regular file of the state directory whose name opens with `authority-refused-` or
    `authority-unconfirmed-`, a `.legacy` file among them, and removes nothing where such an entry is no
    regular file. It lists
    `soak-store` by each name's bytes, so it takes a `.legacy` name that keeps a byte outside UTF-8. A `reset`
    that refused over a kept entry of `soak-store` removed no record of the store and no local record: they
    stand as they stood. Its acquire of the owner lock swept the state directory, and
    printed a line for each staging file that sweep removed. Behind the move of such an entry, a
    `kestrike-soak` run takes a store with no shard record for a first run beside the local records that
    stand, and a `reset` removes a moved entry that is a regular file with the store's records and ends with
    status 0: where the start of a lab cycle is meant, run the `reset` behind the move and ahead of the run.
    Put
    nothing at the name `watermark`: a missing one goes to `{escalation_owner}`. Put the output in
    `{evidence_store}`, and go by the exit status and last line:
    - 0 and `move-kept: <count> moved; "<dir>" synced`: behind `bound` or `released` and exit 0, run
      nothing again. Behind the skip's line of this step's Rollback and exit 0, run nothing again
      either: that line goes where the item or the step that ran its command sends it. Behind
      `mappings failed: the staging name "mappings.tmp" holds an entry this write did not make`, run step 2
      and this step again where its state line names step 1's driver, and escalate where it names
      another. A soak or a client that the entry refused is started again. Any other refusal goes by its
      own item. Where a `moved` line reads another type than `regular file`, another user than the
      binary's or `names` above 1, send the output to `{escalation_owner}` as well.
    - 1 and `move-kept: refused, nothing moved`: behind `Lock(Kind(WouldBlock))`, run the command again
      once the lock's holder has ended; behind any other line, start no process that takes the lock and
      escalate to `{escalation_owner}`.
    - 3 and `move-kept: stopped after`: start nothing and escalate to `{escalation_owner}`; a later exit
      0 clears nothing.
    - Any other end, as a run that a signal or a power cut ended or whose status did not arrive: start no
      process that takes the lock, and once no run of the command is left on the host, run the command
      again and go by that run's end. Where it cannot be shown that no run is left, escalate to
      `{escalation_owner}`.
  - Behind a bind that printed `bound`, a `kestrike-soak` run, or another attach of the owner, that prints
    `device kind=ebs serial=<serial> volume=<volume> verdict=refused reason=SpdkAttachError::Geometry`: the attach
    refused the record's own `nvme.sector_size` and `nvme.capacity` lines ahead of its connect, with no read of the
    namespace, as a geometry no attach accepts (a sector size below 512 bytes or one that does not divide 4,096
    bytes, or a capacity below 4,096 bytes or of no whole number of its sectors), or the attach
    read from the namespace another sector size or another capacity than the bind recorded, the record's
    `nvme.sector_size` and `nvme.capacity` lines. A volume that grew behind its bind reads so: the provider enlarged
    it while its controller stood on `vfio-pci`, the record keeps the size the bind read, and each attach under that
    record refuses with this line. An owner that served while its volume grew states it ahead of that refusal:
    `entries.grown_bytes` of its host report holds the new capacity. The refusal is the attach's, and the bind stands. Step 4 routes this refused
    attach, with its reads of custody and its escalation, also where this item makes no release, and this item
    alone sends it there: the last item of this Deviation routes every other refusal and none that printed
    this line. A release and a new bind put
    the record right, and neither writes a byte of the namespace: the release returns the controller to `nvme`, and
    the new bind reads the size the namespace then has and records it. Where the record's own `nvme.sector_size` and
    `nvme.capacity` lines are a geometry no attach accepts, make no release from this item and escalate to
    `{escalation_owner}` with the record's two lines, since a new bind puts the record right only if the namespace
    then shows a geometry an attach accepts. Where those two lines were not read whole from this binding's
    record, the mappings file of `{bind_state_dir}`, or cannot be told to be this binding's, make no release
    either and escalate the same way: the refusal's line alone does not tell a recorded geometry no attach
    accepts from a namespace that changed. Only where the two lines were read and state a geometry an attach
    accepts, make the release as step 4 makes the
    release behind a refused attach, under each of its conditions, with this line in the place of
    `ExtendedReportUnsupported`: a custody notice of the owner, or an owner process that still runs, bars it, as
    step 4's Deviation states, the owner's operator's confirmation and account, and the vouch for the
    directory, come as step 4 asks them, inside its clock's bound, and every result of the release goes
    where that step sends it, by the confirmed time of its return first. Where the release
    prints `RecordChanged`, run no release again from this item and escalate to `{escalation_owner}` with its
    output, since another bind's record may stand in the directory by then. Only behind a release that
    returned within step 4's wait, printed `released` and exited 0, start again at step 1, whatever its read
    had printed: that release and the new bind act on the devices of this host's binding, the ENI included
    where one is recorded, and show nothing of another
    host that serves the volume, as step 4 states. A release with no confirmed return within that wait starts
    nothing, also where it prints
    `released` and exits 0 later, and stands with step 4's escalation. Where the attach behind the new bind prints
    this line again, run no second release and escalate to `{escalation_owner}` with both outputs.
  - `kestrike-bind: instance metadata: <error>`, with exit 75 where the connection for the token request timed out,
    was refused, found the host or the network unreachable or found the network down, and with exit 1 for
    every other error, for a bind
    that takes the ENI: the tool could not open
    its session with the instance metadata service, ahead of the bind's checks and of every device write.
    `kestrike-bind: Eni(Metadata("<path>"))`: the session stood, and the service gave no answer for that path;
    with `api/token` as the path, the tool asked the service for a new session ahead of its first driver write,
    as it does where the session in hand would end within 300 seconds, the request failed, and no device was
    moved. Run
    step 1's metadata read again in this shell and follow its Deviation; where it prints `200` and `exit 0`, run
    step 2 and this step again, and where the refusal stays, escalate to `{escalation_owner}` with both outputs.
    In a bind that takes the volume too, `Eni(Metadata("<path>"))` can come from the ENI's second check behind the
    controller's move to `vfio-pci` and its return to `nvme`: there run step 1 again from its first block ahead
    of step 2, and take no name from the earlier run.
  - `kestrike-bind: network failed: the route-step lock in <directory>: <error>; device now <state>`, for a bind
    without `--earlier-boot` that takes the ENI: the tool could not take the host's route-step lock, the entry
    `route-step.lock` of the device lock directory that the line names, which a bind takes ahead of the ENI's
    second check and holds through the ENI's move. The tool made no driver write for the ENI. `<state>` is the
    tool's read of the ENI's driver and override behind the refusal: it names the ENI on `ena` unless another
    actor moved the ENI meanwhile, and where it names another driver or none, escalate to `{escalation_owner}`
    with the output. The controller had moved to `vfio-pci` by then, and the tool returned it to `nvme` ahead of
    this line and removed its record. Where the record's removal failed the tool prints, in this line's place,
    `mappings failed: <error>, in the removal of the bind's record behind: network failed: ...`, as it does
    behind every other refusal of a bind that returned a device it had moved: where the unlink failed the
    record stays, and the next bind in
    the directory without `--earlier-boot` refuses with `AlreadyBound`; where the removal
    failed behind the unlink the record is gone. Entry 1 of the item on `AlreadyBound` holds behind that
    line, with no bind ahead of it: its read tells the two, and its one release ends a record that stays. Where the record is gone, start no bind of a device that the removed record named, from any state directory of `{bind_host}`, until a release of `{bind_state_dir}` with neither `--volume` nor `--record` has exited 0: that release finds no record and syncs the directory, as this step's Rollback states behind `mappings failed` of a release. This item does not hold for a
    bind with `--earlier-boot`, which the unit of The bind at boot runs: What each end means there rules that
    run, by the `; device now` that its line holds. Where `<error>` reads
    `its holder kept it past the wait's bound of 180s`, the lock was held through the tool's one wait of 180
    seconds, by one holder or by several in turn: a release, a failed bind's rollback or a bind of an ENI by
    another owner on `{bind_host}`, or an `ip` that such a command started and that still writes its routes
    behind the command's return. The error names no holder. Run step 2 and this step again, with step 1 from
    its first block ahead of them, and take no name from the earlier run, once the operator of each other owner
    on `{bind_host}` confirms that its `kestrike-bind` command has returned and
    `ps -ww -C ip -o pid,user,lstart,args` prints no line that holds `-batch`, the word each `ip` that writes
    for the tool is started with. Where no
    such command was running, where those two are not confirmed within `{bind_wait}`, where `<error>` reads
    anything else, as for a lock directory that fails the tool's checks or an entry that has a second name, or
    where the refusal stays, escalate to `{escalation_owner}` with the output and that of
    `ls -lna <directory>`.
  - A refusal that a slip of this step's command, or of a file it names, causes prints its first line as each item
    below gives it. Behind it the tool prints `kestrike-bind: cause:` with the condition that failed, with the path,
    option, module or texts compared it holds, and `kestrike-bind: remedy:` with the tool's act for it. A usage line
    other than `choose one action` names its slip ahead of its semicolon and prints neither, and so do
    `must run as root` and `must run in the host's PID namespace`. Where a fix below differs from the remedy line,
    the fix below holds: no step of this runbook loads or unloads a module, sets the parameter, writes the manifest,
    a module file or a state directory, or boots a kernel, and none makes a release that a remedy line names, as the
    remedies of `AlreadyBound` and of `identity: not-found` do, but the releases that the
    item on `AlreadyBound` gives. The tool wrote no driver attribute ahead of any of
    them, but in a bind that takes the ENI too, where `Posture`, `Wc(Loaded("<name>"))`, `Eni(NotFound)`,
    `Eni(Primary)`, `Eni(Management)`, `Eni(Attribute("local-ipv4s"))` and each word of
    `Eni(Unverifiable("<what>"))` but `neighbors`, `network` and `version`
    can come from the ENI's second check behind the controller's move to `vfio-pci` and its return to
    `nvme`: there run step 1 again ahead of step 2, since the controller's name can change. The tool reads
    the version of `ip` in the ENI's first check alone, ahead of every device lock and driver write, so behind
    `Eni(Unverifiable("version"))` the controller has not moved and step 1 is not run again on its account. Make the fix, then run
    step 2 and this step again, with step 1's first block ahead of them where the fix changed `--volume`, and its
    second block where the fix changed `--wc-manifest`, since the command takes `id` and `manifest` from those
    blocks. Where the fix takes another shell, as a root shell of the host's own namespaces does, run step 1 again
    in that shell, in a session that outlives the connection, ahead of step 2, and take no name from the earlier
    shell. Where the same refusal returns behind its fix, or the fix needs a value the operator file does not hold,
    stop, keep the services stopped, and escalate to `{escalation_owner}` with both outputs.
    - A usage line, `kestrike-bind: <slip>; give --wc-manifest <file> with --volume <id> ...`, with exit 2: an
      argument is unknown, outside its grammar, given twice, without its value or missing, as
      `--wc-manifest is required` says, and nothing was read. The line ends
      `; --help prints the usage and requirements`. Give the command as the Action writes it.
    - `kestrike-bind: choose one action; give ...`, with exit 2: the cause names `--eni` with no `--peer`, `--peer`
      with no `--eni`, a command that gives none of `--release`, `--volume` and `--eni`, or `--release` with an
      option that a bind alone takes, one of them or more. Give the command as the planned bind writes it, which carries no
      `--release`: `--eni` with a `--peer` for each peer it reaches, as the operator file gives them, where the bind
      takes the ENI, and no ENI option where it does not.
    - `kestrike-bind: must run as root` or `kestrike-bind: must run in the host's PID namespace`: take the Required
      access.
    - `kestrike-bind: <path> must be root's or the owner's, writable by them alone, on a local file system type`,
      `kestrike-bind: <path>: <error>`,
      `kestrike-bind: File exists (os error 17)` or `kestrike-bind: Not a directory (os error 20)`, with a cause
      that names the state directory or an entry on the way to it. The line `<path>: <error>` is that of an entry
      which a call of the tool could not examine, with that call's error, and its cause repeats the error: the tool
      takes a level as one to create only where its lookup answers `No such file or directory`, and refuses a level
      whose lookup answers another error ahead of every creation. Where `--state-dir` named another directory than
      `{bind_state_dir}`, give `{bind_state_dir}`. Where the cause names the overflow user, take a root shell of the
      host's own user namespace. Where it named `{bind_state_dir}` and the cause names no overflow user, the
      directory the operator file names fails the tool's check, which the other owners' `--other-state-dir` and the
      owner's client name as well: change nothing at the refused path, which another user could have written, and
      escalate to `{escalation_owner}` with the output.
    - `kestrike-bind: <path> must be root's or the owner's, writable by them alone, on a local file system type`
      or `kestrike-bind: <path>: <error>`, with a cause that names an `--other-state-dir`: the directory the tool
      opened for that option stands on a file system type outside the tool's list, or the read of its type failed,
      or its mode gives its group or other users a write bit, or its owner reads as the overflow user ID,
      and the tool read no record in it. Give each `--other-state-dir` as the operator file names
      `{other_state_dir}`. Where the command gave it so, change nothing at that path, its owner and its mode
      included, and escalate to `{escalation_owner}` with the output, and behind a cause that names the mode
      or the owner with that of `ls -lan -- {other_state_dir}` as well. The tool takes the directory's owner
      as the other owner's user, so a record in a directory that another user can write is not that owner's
      word on its devices, and a changed mode shows nothing of who wrote there.
    - `kestrike-bind: Mappings(Io(Custom { kind: InvalidData, error: Unruled { path: "<file>", owner: <uid>, mode: <mode> } }))`:
      another user than root and the owner of its state directory owns the mappings record `<file>`, or its
      group or other users can write it; the tool writes a record with mode 0600. `<file>` is the record of
      an `--other-state-dir` or, at a bind with `--earlier-boot` and at a release, that of `{bind_state_dir}`,
      and the cause line says which. The tool read no device as free or as held from it, wrote no driver
      file, changed no address and no route, and changed no record. Change neither the owner nor the mode of
      `<file>` and edit no line of it: another user could have written what it holds, and a changed mode
      shows nothing of that. Read `stat -- <file>`, whose `Access:`, `Uid:`, `Modify:` and `Change:` lines
      show who holds the file and when its bytes and its mode last changed, make no bind and no release in
      `{bind_state_dir}` or beside that record, and escalate to `{escalation_owner}` with the output and that
      read, and with the `bound` line of the bind that wrote the record where a journal kept it: that line
      holds what the bind recorded.
    - `kestrike-bind: the state directory "<directory>" does not stand, and a release makes none`, or
      `kestrike-bind: the directory "<parent>" above the state directory "<directory>" does not stand, and a bind makes the state directory alone`,
      with a cause that names the path at which no entry stands:
      the tool made no directory and took no lock. The line prints the name between quotes with each byte outside
      printable ASCII escaped, so a blank at its end and a byte such as `\xc2\xa0` show. For the bind of this
      step, where the printed name differs from `{bind_state_dir}` as the operator file gives it, run step 2 and
      this step again with that directory; where the two agree, escalate to `{escalation_owner}` with the output
      and that of `ls -lnd -- {bind_state_dir}` and of the same read of the directory above it. For a release, run
      no release under another name: escalate to `{escalation_owner}` with the output and those two reads.
    - `kestrike-bind: write-combining manifest <file>: Manifest("file")`: no regular file the tool can read stands
      at the path (no file, a symbolic link, a directory, a FIFO, a socket, a device, an entry above it that is no directory, a denied open or
      read, bytes outside UTF-8, more than 1,048,576 bytes, or another error of the open, the file system type
      read, the `fstat` or the read,
      which the cause names with the call). A cause that opens `the tool opened` is the failed identity read of this
      Deviation's first item, which gives its retry. `Manifest("mode")` or `Manifest("owner")`: its group or other users can write it,
      or another user than root owns it. `Manifest("line")`, `Manifest("key")`, `Manifest("kernel")`,
      `Manifest("config_sha256")`, `Manifest("patch")` or `Manifest("module")`: a line is missing, stands twice, or
      is not of the forms `kestrike-bind --help` prints ([What the entry conditions rest on](#what-the-entry-conditions-rest-on)). Where `--wc-manifest` named another file
      than `{wc_manifest}`, give `{wc_manifest}`; where it named `{wc_manifest}`, the manifest as provisioned fails:
      escalate to `{escalation_owner}` with the output.
    - `kestrike-bind: <file> must be root-owned and writable by root only`: the file an approved module's `module=`
      line names is absent or unreadable, owned by another user than root, or writable by its group or other users.
      `kestrike-bind: Wc(Module("<name>"))`: that module's file could not be read, its SHA-256 differs from its
      line's, or its first `srcversion=` entry is absent or another. Where `--wc-manifest` named another file than
      `{wc_manifest}`, give `{wc_manifest}`; where it named `{wc_manifest}`, the module file as provisioned fails:
      escalate to `{escalation_owner}` with the output.
    - `kestrike-bind: Wc(Kernel)`: the running kernel's release differs from the manifest's `kernel=`, or the
      SHA-256 of `/boot/config-<release>` from its `config_sha256=`, as the cause names with both texts; or one of
      them could not be read. Where `--wc-manifest` named another file than `{wc_manifest}`, give `{wc_manifest}`.
      For an unread release, run the command from a root shell of the host's own mount namespace. Where it named
      `{wc_manifest}` and the texts differ, or the configuration could not be read, the kernel as provisioned fails:
      escalate to `{escalation_owner}` with the output.
    - `kestrike-bind: Wc(Loaded("<name>"))`, with a cause that names the manifest the command read: where
      `--wc-manifest` named another file than `{wc_manifest}`, give `{wc_manifest}`, whatever the name. Where it
      named `{wc_manifest}` and the cause is that the manifest holds no `module=vfio_pci:` line, escalate to
      `{escalation_owner}` with the output. Where it named `{wc_manifest}` with any other cause (the manifest
      approves the module at a `srcversion` that `/sys/module/<name>/srcversion` does not read, or `vfio` or
      `vfio_pci_core` is loaded, or its `initstate` unobserved, with no `module=` line): run step 1's second block
      again: it prints the state, and its Deviation holds; where it prints its Expected invariant, escalate to
      `{escalation_owner}` with both outputs.
    - `kestrike-bind: Posture`: where the cause says the command carries no `--allow-no-iommu`, and step 1's second
      block printed no guest IOMMU and the parameter at `Y`, with `{bind_host}` on `{no_iommu_allowlist}`, give the
      option. For every other cause, run step 1's second block again: it prints the state, and its Deviation holds;
      where it prints its Expected invariant, escalate to `{escalation_owner}` with both outputs.
    - `kestrike-bind: Request`, with the cause that the command gives more than 65535 `--peer` addresses: give the
      peers as the operator file gives them; where those number more than 65535, drop no peer, and escalate to
      `{escalation_owner}` with the output. With the cause that `--peer` addresses name no single station, each
      being the unspecified address, a loopback address, a multicast address or the limited broadcast address:
      give the peers as the operator file gives them; where the file gives an address the cause names, drop no
      peer and change none, and escalate to `{escalation_owner}` with the output.
    - `kestrike-bind: Mappings(Io(...))` whose error is of kind `NotFound`, printed as `Kind(NotFound)` or with
      `kind: NotFound` among its words, with the cause that an `--other-state-dir` names no directory, and
      `kestrike-bind: Mappings(Format("state directory"))`, with the cause that one names an entry that is no
      directory or was replaced during the check: give each `--other-state-dir` as the operator file names
      `{other_state_dir}`.
    - `kestrike-bind: Mappings(Io(...))` whose error is of kind `Other`, with the words
      `no record stands in <directory> and that directory's sync failed`, at a bind and at a release: an
      `--other-state-dir` holds no mappings record, and the tool's sync of that directory failed. The tool asks
      that sync ahead of its own record, so that a record removed there with no sync behind it cannot come back
      behind a power cut beside the record of this run. A bind that prints the line wrote no driver file, no
      network state and no record; a release that prints it restored no device and kept its record. Run the same
      command once more, and where it prints the line again escalate to `{escalation_owner}` with the output.
    - `kestrike-bind: Mappings(OtherVersion { record: <n>, build: <m> })`, at a release and, for the record of
      an `--other-state-dir`, at a bind: a record holds no `format=` line of a format this build reads and one
      `format=` line whose value is the number `<n>`, from 1 to 4294967295 in digits alone with a nonzero
      first digit, and this build writes the format `<m>`. The cause names the record, or
      the directories given, with the record's format and the formats this build reads and writes, and neither
      number names the build that wrote the record.
      Where a record's first line states its format, the cause ends
      `the first line of <record> states format <n>, and this build writes format <m>`, and the remedy names
      the check of a build,
      `a kestrike-bind that writes format <n> and answers --version prints family=Mappings with writes=<n>-<n>`,
      and ends
      `a build from before that answer refuses --version with a usage line and exit status 2, and the binding's owner names the build that wrote a record`.
      A release that names a volume with `--volume`, or a record's identity with `--record`, is sent to the
      escalation: this build could not compare what the command names with the record whose format it refused,
      and its remedy names no build and no check of one.
      `kestrike-bind: Mappings(Version)` at the same requests: a record holds no `format=` line of a
      format this build reads and names no one other format, as a record with no such line, with several, or with
      another value. A record that holds a line of a format this build reads and a second `format=` line prints
      `Mappings(Format("format"))`. A build before this refusal prints `Mappings(Version)` for a whole record
      of another format as well. The tool moved no device, and the record stands. Where it took the owner
      lock of the record's directory, as a release of that directory does, it can have removed a staging
      entry there, with one line printed for each removal (Entry conditions): keep a listing of the directory with the output.
      Make no release and no bind with this build over that record, and remove and edit no record. At a release with neither `--volume` nor `--record` and at a bind with `--earlier-boot` the remedy says so of step 9 of RB-wave: `this build did not write the record, and that step withholds a host whose installed build is not the writer: release nothing, install nothing and escalate with this output and a listing of the state directory to the owner of the host's bindings`. Behind
      `OtherVersion` the binding is another build's, and its release is the act of a build that reads the
      record's format: a host's build change across that step goes by [RB-wave](RB-wave.md) step 9, which states
      that release, the install, this step's bind and the hosts it withholds. Behind `Version`, and where
      what wrote a record cannot be confirmed, escalate to `{escalation_owner}` with the output.
    - `kestrike-bind: Unmarked { bdf: "<address>" }`: the tool read no inode number of the function's directory
      at `/sys/bus/pci/devices/<address>`, the mark that its record states for the device, and wrote no record
      and no driver file. Run step 1 again from its first block in this shell, then step 2 and this step
      again; where the line comes again, stop, and escalate to `{escalation_owner}` with both outputs.
    - `kestrike-bind: Exchanged { bdf: "<address>" }`: behind a check of the bind or behind its move the
      address showed another mark
      than the bind recorded, or none: the bind could not confirm that the function it checked still stands
      at the address. The tool restored each device it moved and its record is gone, or, for a bind with
      `--earlier-boot`, the record of the earlier boot stands again. Run step 1 again from its first block in
      this shell, take no name or address of its earlier run, and follow its Deviation; then run step 2 and
      this step again.
    - `kestrike-bind: Marked: cell-unstopped holds this boot's id: a process may have taken this state directory's device in this boot, and no stop of it was proven; reboot the host before the next start`,
      or the same line with `cell-unstopped.<pid>.aside` in the place of `cell-unstopped`: the mark of the boot
      stands in `{bind_state_dir}` and holds the running boot's ID. The owner or the soak of that directory ended
      in this boot with no stop of its devices proven, as a killed one does, and its devices can still write its
      memory. The tool read the mark under the directory's lock, ahead of the record and of every device: it
      took no device lock and wrote no driver file, no network state and no record. A release answers the
      same line, with `--detached` or without. Run no bind and no release of `{bind_state_dir}` in this boot,
      and remove no entry `cell-unstopped` and none at a name `cell-unstopped.<pid>.aside`. The way on is a
      reboot of `{bind_host}` and, behind it, the bind with `--earlier-boot`
      ([The bind at boot](#the-bind-at-boot)), or one start of that directory's owner whose line ends
      `the next start goes on`, behind which a bind and a release are open again: stop, and escalate to
      `{escalation_owner}` with the output for the reboot, which
      [RB-hold-device](RB-hold-device.md#a-start-that-the-mark-of-the-boot-refuses) asks for by its step M1. Where the newest end of that directory's supervisor reads `exit=9`, take neither way and ask for no reboot: stop, and end this step by that step M1's row of `exit=9`, which says what to escalate.
      Every other line that opens `kestrike-bind: Marked:` names an entry that does not read as the mark of
      another boot and carries the line that an owner's start prints for it: the table of that step M1 gives
      what the line asks, and the tool wrote nothing.
    - `kestrike-bind: identity: not-found`: no controller carries the serial of `--volume`. Where `--volume` named
      another ID than `{volume_id}`, give `{volume_id}`, the ID step 1's block named a controller for. Where it
      named `{volume_id}`, the controller step 1 named no longer carries that serial: run step 1 again from its
      first block in this shell, take no name or address of its earlier run, and follow its Deviation, which stops
      where no controller carries the serial; then run step 2 and this step again.
    - `kestrike-bind: identity: duplicate`: two or more controllers carry it, and step 1's block stops for it: stop,
      and escalate to `{escalation_owner}` with both outputs.
    - `kestrike-bind: identity: kind-model kind=ebs model="<model>"` and
      `kestrike-bind: identity: kind-pci kind=ebs pci=<pair>`: the controller that carries the serial reports a
      model or a PCI pair of no `ebs` row, a device of a kind this runbook does not bind (Applies to). Where
      `--volume` named another ID than `{volume_id}`, give `{volume_id}`; where it named `{volume_id}`, stop, and
      escalate to `{escalation_owner}` with the output. A `kind-pci` line whose remedy opens `stop, and escalate`
      is of a controller of the EBS model on a pair that no row of any kind names, as one bare-metal instance
      showed `1d0f:0065` on its data volume: this build binds that model under kind `ebs` on the pair `1d0f:8061`
      alone, no `--kind` and no other option changes that, and where `--volume` named `{volume_id}` the act is
      the same stop and escalation, with the output. No command ends a record that an earlier boot left in
      `{bind_state_dir}` there, and the record is right to stay: the unit, once it is enabled again, binds over
      it on the former type. A `kind-model` line whose remedy opens `stop, and escalate`
      is of a controller whose model no row of any kind names: no option binds it, and where `--volume` named
      `{volume_id}` the act is the same stop and escalation.
    - `kestrike-bind: identity: serial-stated kind=<kind>` and
      `kestrike-bind: identity: serial-missing kind=<kind>`: they answer `--serial` or `--kind`, which this step's
      command carries neither of. Give the command as the Action writes it.
    - `kestrike-bind: Eni(NotFound)`: the instance metadata lists no interface of `--eni`, or no network device of
      the host carries its MAC. `kestrike-bind: Eni(Primary)`: `--eni` names the instance's primary interface.
      `kestrike-bind: Eni(NextHop(<address>))`: the next hop toward the `--peer` addresses stayed unresolved through
      the bind's rounds of solicitation. Give `--eni` and `--peer` as the operator file gives them for the dataplane
      interface of `{bind_host}`, a secondary one; where the command gave them so, escalate to `{escalation_owner}`
      with the output.
    - `kestrike-bind: Wc(Interface("<symbol>"))`: the cause names the rule of the kernel's configuration that the
      symbol stands for, with `/boot/config-<release>`. For `iommu` the tool could not read the IOMMU class: take
      a root shell of the host's own mount namespace. For every other symbol the kernel as provisioned fails the
      rule `kestrike-bind --help` states: escalate to `{escalation_owner}` with the output.
    - `kestrike-bind: Eni(Management)`, `kestrike-bind: Eni(Unverifiable("routes"))` and
      `kestrike-bind: Eni(Unverifiable("rules"))`, for a bind that takes the ENI: the cause lists, as the `ip`
      listings of this run read them, the interface's main-table default routes, its routes of other tables and
      the rules that name it, each in the forms `kestrike-bind --help` states: its entries, `none` or `unread`.
      Remove no route and no rule. Where `--eni` named another interface than the operator file gives for
      `{bind_host}`, give that one with the `--peer` values the file gives for it. Otherwise escalate to
      `{escalation_owner}` with the output: the tool takes the interface only while no class holds an entry, and
      entries taken away by hand come back, since the image's network service writes them again until the
      deployment takes the interface out of that service ([An ENI that the image's network service configures](#an-eni-that-the-images-network-service-configures));
      one run recorded here shows that of an ENI's main-table default route ([What has been run](#what-has-been-run)). Where all three read `none`, this run's
      listings held no entry of them; the escalation is the same.
    - `kestrike-bind: Eni(Attribute("local-ipv4s"))`: the cause states the rule of the ENI's one address, which
      the instance metadata names and the interface holds, with the `ip` listing of the interface's addresses.
      An interface that no network service configures holds no address until the deployment sets it. Set no
      address in this step. Where `--eni` named another interface than the operator file gives, give that one
      with the `--peer` values the file gives for it; otherwise escalate to `{escalation_owner}` with the output.
    - `kestrike-bind: Eni(Unverifiable("<what>"))` with any other word: the cause names the condition the word
      stands for. Where `--eni` named another interface than the operator file gives, give that one with the
      `--peer` values the file gives for it; otherwise escalate to `{escalation_owner}` with the output.
  - `kestrike-bind: OtherOwner { bdf: .., state_dir: .. }`: another owner's record holds a device of this
    command. The item on `OtherOwner` under [The bind at boot](#the-bind-at-boot) states its `cause:` line,
    each record that it names and the act, with this step's command in the place of the unit's start.
  - `kestrike-bind: Root(<rule>) { state_dir: .. }`: a rule of
    [a drive that several owners share](#the-root-of-a-drive-that-several-owners-share). The tool took no device lock
    and wrote no driver file and no record. `DriveAlone`: the root's record or the command names an interface beside
    the drive. `FunctionAlone`: an `owner.<k>` or the command for it names a volume. `Inside`: the state directory
    lies inside the directory that the line names, which holds a record. Where `--state-dir` was mistyped, give the
    operator file's; otherwise escalate to `{escalation_owner}` with the output.
  - Any other refusal, each a refusal of the host's state that prints its first line alone, or a failed driver step,
    which prints the device's state: escalate to `{escalation_owner}` with the output.
  - A return that is neither the Expected invariant nor a refusal with its first line (exit 0 with no `bound` line,
    `bound` with a read of the record and its devices that prints anything but the Expected invariant's lines, or an
    exit with no line of the tool, at any status): the Expected invariant does not hold, and a missing
    line or a missing record shows no device unmoved; where standard output lost the `bound` line of an exit 0, the
    record holds the mappings (`kestrike-bind --help`). Take the Timeout's reads, retry nothing, release nothing,
    keep the services stopped, and escalate to `{escalation_owner}` with those reads and the output.
  - Behind a bind that printed `bound`, an owner's attach that refuses, whatever its refusal but for the line
    of the item above on `SpdkAttachError::Geometry`: the refusal is the
    attach's, and the bind stands. The controller stays on `vfio-pci` until a release of this step's Rollback
    returns it to `nvme`, and no release is run on this item's word: step 4 routes the refused attach, and
    this item is the one that sends it there. An attach that printed that line is sent to step 4 by the item
    on it alone.
- **Retry or reconcile:** each run of this step follows a fresh read of step 2.
- **Rollback or roll-forward:** `kestrike-bind --release --state-dir {bind_state_dir}`, with
  `--other-state-dir {other_state_dir}` for each other owner's state directory that the operator file names
  now, returns the controller to `nvme`. Where a directory was taken away since the bind, its name goes out
  of the command as it goes out of the file (The bind at boot).
  Attach and detach nothing on `{bind_host}` while the release runs, as this step's Precondition states with
  the read and the write for a device that such an exchange left on no driver.
  Where the record names an ENI, change no address, route, MTU or link state of its interface until the release
  has returned: once `ena` holds the interface again, the release writes the record's values to it
  (`Binder::restore_net_at` in `bind/binder.rs`).
  The same command takes `--volume {volume_id}` behind `--release`: the release then compares that ID with the
  volume the record names, behind its checks of the record's instance and boot and ahead of every device lock, and
  where the record names another volume, or none, as the record of an ENI alone does, it prints
  `kestrike-bind: OtherVolume { expected: "<volume>", recorded: Some("<volume>") }`, with `recorded: None` for a
  record that names none, restores and clears nothing and keeps the record; behind that print, and over the tool's
  remedy line, make no further release and escalate to `{escalation_owner}` with the output.
  Where the recorded controller's PCI function has left `{bind_host}`, as behind a detach of the volume inside
  the boot, the same command returns no controller: it writes nothing at the recorded address, restores the
  record's ENI where it names one, removes the record, prints
  `skipped the controller <address>, whose PCI function has left the host, and removed the record`, with the
  recorded address, and exits 0. A recorded ENI whose PCI function has left is passed over the same way,
  with `network interface` in the line and no network command for it. It takes the function as
  gone where the recorded address fails the release's device check, an identity row of the host admits
  the recorded kind and PCI pair, and the kernel's listing of PCI functions holds no entry of the recorded
  address, by its read to its end and by a lookup of the name: `/sys/bus/pci/devices` under a whole `/sys`,
  with no mount over the listing, inside it or under `/sys/devices` (`Host::function_left` in
  `bind/identity.rs`). Under a record of mappings format 5, which states for each device the inode number of
  its function's directory, it takes the function as gone as well where such a row admits the device and the
  function at the recorded address shows another number: another function took the address, as a volume
  that came back at its address did, and the line reads
  `has left the host and whose address another PCI function holds`. Over such a record the release takes a
  function as gone ahead of its device locks and asks no other owner's record about that address, so it
  passes while another owner serves there. Where the listing shows a function that
  no such mark tells from the recorded one, or was not certified so, the release refuses with
  `NotRecorded(...)` and keeps the record, so that refusal does not show that a function stands at the
  address. Under a record of format 4, which states no mark, a controller of the recorded PCI pair that stands at the address on `nvme`, on `vfio-pci` or on no
  driver passes the device check, whichever volume it serves: the release reads no serial, restores it as the
  record's own and prints `released`; under a record of format 5 it compares the mark that the function at the
  address shows with the recorded one and holds that function's directory, compares the address with that
  directory ahead of each write, and then writes by the address: a function that takes the address between a
  compare and the write behind it is in the span that this step's Precondition states, with its read and its
  write. So the two lines tell the two ends apart: `released` shows a restore at
  each recorded address, and a skip's line shows that the release wrote nothing at the address it names. This
  runbook runs such a release in the Deviation's item on `AlreadyBound` alone, behind the reads of its
  entries 1 and 2; behind a detach,
  [RB-retirement step 7](RB-retirement.md#step-7-detach-a-stray-attachment-that-no-entry-binds) names the
  release, its approval, its target proof and its wait, beside the conditions this field sets
  ahead of every release.
  Over a record of another boot of this instance, which the Deviation's item on `AlreadyBound` tells by the
  read's line `record: of another boot`, the same command restores no device: it clears the record, prints
  `cleared the record of the earlier boot <boot>` and exits 0, or refuses and keeps it, as that item states; with
  `--volume` and `--detached` it clears such a record as well where no function stands at the recorded
  controller's address and no controller on `nvme` carries the recorded serial, as that item's fourth
  entry states; where
  it prints `mappings failed`, the unlink can have removed the record ahead of a directory open or sync that
  failed, and that item's escalation holds with no further release. Behind `mappings failed` of any release,
  start no bind of a device that the record named, from any state directory of `{bind_host}`, until a later
  release of `{bind_state_dir}` with neither `--volume` nor `--record`, run on the escalation's word, has exited 0: a release that
  finds no record syncs the directory ahead of its answer and refuses with `Mappings(Io(...))` of kind `Other`
  where that sync fails, and until a sync has answered, a power cut can bring the removed record back beside
  another owner's record of the same device. Where `{bind_state_dir}` holds no mappings
  record at the release's read, the command with neither `--volume` nor `--record` prints
  `nothing to release: the state directory "<directory>" holds no mappings record` and exits 0: it restored no
  device and removed no record, the controller is where the last bind or release left it, and the directory named
  between the quotes is the one the command read, so compare it with `{bind_state_dir}` byte for byte and
  escalate to `{escalation_owner}` with the output where a release was owed. With `--volume` the command prints
  no such line there: it compared no volume, refuses with `kestrike-bind: Mappings(Io(...))` of kind `NotFound`
  and exits 1, and its cause line names the directory it read, which the same compare and escalation take. No
  command of this runbook gives `--record`; such a release refuses a directory that holds no record, as one with
  `--volume` does. A release with `--volume` that is typed a second time behind one that removed the record ends at that
  refusal as well, so where the first run's line was lost it shows a directory that holds no record, and by
  itself no wrong directory. In a command that names an `--other-state-dir` the cause line names a second
  case, an `--other-state-dir` that names no directory, and the refusal then shows no removed record: behind
  a directory that was taken away the record stands and its devices stay bound, with `--volume` and
  without it. A
  release reads the other owners' records by the same check (`Binder::release` in `bind/binder.rs`). It returns
  nothing that a process lost to a miss. Nor does it return a store that the count's set of the block size
  dropped. An unresolved stop of a hosted client on the present boot of `{bind_host}` is a stop
  condition ahead of every release, the first among them and not a retry alone: apply the Entry
  conditions' rule right before the release, with its reads made afresh, and where a stop reads
  unresolved or a read cannot be made, run no release, stop no unit, and escalate to
  `{escalation_owner}` for the host's
  containment with the reads. From those reads until the release returns, no hosted client is
  started on `{bind_host}`, as this step's Precondition states for a bind; where that cannot be
  kept, run no release and escalate the same way. A vouch for the directory is a condition ahead of
  every release as well: whoever can restore or maintain the state directory the release names vouches
  that the directory, its record and the device's assignment stand unreplaced from the start of the bind that
  wrote the record through the release's return, and not from the read of the record alone, with no restore and no maintenance of the
  directory or of its mappings file, no other write of them, and no change of the device attached at the
  recorded address. The release names the directory and acts on the record it then finds,
  which a restore can have put there with no bind and no release. Where that vouch is not given, leave the
  record as it stands, run no release and escalate to `{escalation_owner}` with the read's output. A
  release that prints
  `kestrike-bind: RecordChanged { state_dir: "<directory>" }` refused before any restore, for the cause the
  Deviation states. Run no release again on that print: a release takes the record that `{bind_state_dir}` then
  holds, and while the other owner's operation ran, another bind or release can have changed it. Escalate to
  `{escalation_owner}` with the output. A release that prints `kestrike-bind: Mappings(Io(..))` whose error
  holds `Unruled` refused the record that the line names, its own or that of an `--other-state-dir`, before
  any restore, and kept each record: the Deviation's item on that line holds, with its read and its
  escalation, and no release follows a change of the record's mode. A release that prints
  `kestrike-bind: Mappings(Instance)`,
  `kestrike-bind: Wc(Kernel)`, `kestrike-bind: Wc(Loaded("<name>"))` or
  `kestrike-bind: Wc(Interface("<symbol>"))` refused before any restore. This sentence holds over the tool's
  remedy line: run no bind and no release again, leave the record in place, and escalate to
  `{escalation_owner}` with the output. Under `Mappings(Instance)` the record names another instance, whose
  binding can be live where the directory is shared, so the record stays, and this instance takes a new state
  directory. A state directory never moves to another host: a carried directory refuses its own owner's bind
  and release there, and, named as `--other-state-dir`, it refuses another owner of that host whose volume
  comes to the recorded address. A release
  that prints `Lock(Kind(WouldBlock))`, or one of the other refusals the Deviation states for the lock of
  `{bind_state_dir}`, refused ahead of every restore. It follows the Deviation's read of the lock's
  holder, which reads `/proc/locks` and takes no lock, and the Deviation's branches, with one
  difference: where the Deviation's retry is step 2 and this step again, a refused release has no
  retry behind a holder. Step 2's read and this step's bind belong to a
  bind, and a refused release runs neither. Where the holder is a bind or a release, run no
  release, on that holder's return either: a release takes the record the directory then holds,
  and that holder can have changed it. Escalate to `{escalation_owner}` at once with the line and
  the holder's output. A release needs the end of a client that holds the lock, and
  this runbook stops no client: a stop of a client's unit can itself end in a park, which the
  unit's stop timeout can end with the device uncontained. The Rollback stops no hosted client's
  unit: where a client holds the lock, leave it as it is, run no release, stop no unit, and escalate
  to `{escalation_owner}` for the host's containment with the reads. A holder that is not shown to
  be a bind or a release is left the same way: stop no process, and run no release; of a process
  of another program its escalation carries what the Deviation lets an escalation carry. A client whose
  `--mappings` names this directory's mappings file, and no other client, keeps the lock behind
  its admission only where the directory's record is an inventory of a network
  interface alone and not the volume's binding: a start refuses mappings that record a storage
  controller. Ahead of its read of the mappings such a start holds the lock as well, whatever they
  record, and no read from outside the process tells the two holds apart: the lock does not
  establish the directory's record. A release there, behind the end of a client that stood behind
  its admission, would restore the client's network
  interface, remove its record and touch no volume. Escalate that case to `{escalation_owner}` for
  the host's containment, with the line, the reads and the output of `ls -ln {bind_state_dir}`, as
  a target that is not established, and run no later release in this
  directory. A client whose `--state` is this
  directory and whose mappings stand in another directory keeps the lock whatever this
  directory's record holds, and that client's end licenses no release here either: leave the
  client as it is, stop nothing, run no release and no later release in this directory, and
  escalate to `{escalation_owner}` with the line, the reads and the output of
  `ls -ln {bind_state_dir}`. The two lines of a
  park are read as the Deviation reads them. The first is
  `kestrike: a stop of the client's dataplane stayed unproven or passed its deadline; custody stays held until the host is contained`,
  and the second is
  `kestrike: the client's network function may still reach memory: no stop of its port is proven, and the function is not shown stopped, which takes its bus mastering off and no request of its own pending; custody stays held until the host is contained`.
  Each line is a reason to keep custody. A line of a park, or an `end` record whose `held` names a
  stage, has the operator leave the holder alone and run no release; a `held` stage alone does not
  prove a park. Each line is best effort: it is written at most once and possibly not at all, even
  a write that the error stream took need not appear in the unit's journal, and a `start-fail` run
  in the foreground has no unit and no unit journal. So a journal that holds neither line shows
  nothing. A custody notice that an owner printed behind a refused attach, read as step 4 reads it, bars a
  release as well, and so does an owner process that step 4's read of the processes shows running: leave that
  process and the bind as they are, run
  no release and escalate to `{escalation_owner}` with the owner's lines.
  A release that prints a kept staging entry's line stands, or is refused, by its `released` line, its
  skip's line or its
  refusal's line with its exit status, as this field reads them, wherever the kept line stands among its
  lines: the entry goes through the Deviation's item on a kept staging entry, and the kept line is no
  reason to run the release again.
  Behind every line of a release that neither this field nor the item that made the release names, as
  `kestrike-bind: Changed`, `Network(..)`, `Eni(Names(..))`, `restore did not take effect` and
  `network failed` are, run no release again, and escalate to `{escalation_owner}` with the output.
- **Evidence:** the command as run and its start time, the tool's output and exit status, the read of the record
  and its devices behind it with its output and its exit status, and at the timeout its reads. Of the bind
  and of each release, also the Entry conditions' reads of a hosted client made right before it, as
  run, with their time, kept as the Entry conditions state.

### Step 4: Route an owner's refused attach

- **Effect:** REVERSIBLE. The step reads, and it makes at most one release, by step 3's Rollback: the release
  returns the controller to `nvme`, and a new bind from step 1 returns it to `vfio-pci`. Its reads change
  nothing.
- **Precondition:** an owner's attach of the volume refused on the present boot of `{bind_host}`, behind a bind
  of `{bind_state_dir}`, whatever its refusal. That alone opens the step, and a custody notice is
  routed on it at once. A release needs step 3's verified result as well, as the Action states: `bound` and
  exit 0 clear no stop that step 3 set. The services stay stopped through this
  step, and no new bind and no further attach of the owner is started while it runs.
- **Target proof:** the owner's operator names the invocation that printed the refusal: its program, its PID
  and its start time, and whether it attaches through the wrapper that holds custody, as the Action states;
  the state directory it was started with is `{bind_state_dir}`; the refusal's line is kept as
  printed.
- **Action:** read the owner's lines at once, and at the same minute ask the owner's operator for the
  confirmation and the account below and to hold new starts of the owner from that request, whatever the
  refusal, and, for a refusal that this step can make a release for, ask whoever
  can restore or maintain `{bind_state_dir}` for the vouch below and to hold the directory from that request;
  for every refusal that this step can make no release for, the vouch and the directory's hold are recorded
  as `not applicable`:
  the step has one
  clock, which runs from the print of the refusal, and
  the words are asked beside the reads and not behind them. A custody notice in the lines ends the step at
  once, by the Deviation's first clause, with what is in hand: no second read is waited for, and the record
  reads `not taken, custody notice` in the place of each read that was not made. An entrant that
  [RB-hold-device step D2](RB-hold-device.md#step-d2-watch-the-hold-end) routed is held to that step's read
  of the record and its devices at a first read of the lines that counted and holds no custody notice,
  ahead of every clause on a refusal, by one test: where that read of the lines does not positively show a
  refusal of this invocation that names the cause that step's read shows, the Deviation's clause on such an
  entrant holds, and a line of this invocation that names no cause falls under it. Behind a
  first read that
  counted and holds no custody notice, make the timed reads below, and one release only on the word of all of
  them; the reads of
  the processes and the release are made as root on `{bind_host}`, in the host's PID namespace. A read that
  was not made is no read that found nothing. A read counts only where it was started no earlier than it is
  due and completed inside its bound of the step's clock, as the Timeout states them, with an output that is
  whole and is this owner's: a read that was
  not made, that was started early or has not completed by its bound, that printed an error or a diagnostic or
  printed in part, or whose
  target is not shown to be the invocation the Target proof names, shows nothing, and the Deviation's clause on
  such a read holds. First, the
  owner's lines: its whole error stream from its start, or its unit's journal of the present boot, read at the
  refusal and, behind a first read that holds no custody notice, again once `{bind_wait}` has passed behind
  it. Lines that were not kept from the invocation's
  start, as of an owner run in the foreground of a session that has closed or of a journal that does not hold
  the owner's lines, are a read that shows nothing. A custody notice is any line of the owner that ends
  `custody stays held until the host is contained`. The refused attach's own notice is one of three lines,
  `kestrike: the refused attach kept the controller attached with its stop unproven; custody stays held until the host is contained`,
  `kestrike: the refused attach kept the controller attached behind a refused detach; custody stays held until the host is contained`
  or
  `kestrike: the refused attach kept the controller attached; custody stays held until the host is contained`,
  and a line that a failed write cut short behind their opening words,
  `kestrike: the refused attach kept the controller attached`, is a custody notice as well, read as the third
  line. An attach that unwound writes a fourth line,
  `kestrike: the attach unwound with its controller's stop unproven; custody stays held until the host is contained`,
  and it is read as the first: no read showed the controller disabled, and the line does not say whether the
  attach had reached one. Behind each notice of a park the same attempt writes a second line,
  `kestrike: SIGKILL, another fatal signal or a unit's stop timeout ends this custody, and none of them proves the device contained`,
  and that line is a custody notice as well, wherever the owner's lines hold it. A line of a lab build of
  `kestrike-owner` that ends
  `the process keeps its custody: the host's IOMMU contains its devices, so end the process` is a custody notice as well: that program's
  `run` writes it, once, as it parks, by a park of its own and not through the storage side's `hold`.
  Its act is the line's own and stands in the place of step 4's stop: end that process, as
  [RB-hold-device](RB-hold-device.md#an-owner-that-prints-no-stop-is-shown-of) states.
  The soak's line of its park's act,
  `kestrike-soak: remedy: this process is parked and still holds the device's commands: send it no signal, start no run, release, bind or zeroing on this host, keep the receipt as it stands, and escalate with these lines and the receipt`,
  is a custody notice as well: the soak leaves it for its park, which writes it ahead of the park's own
  notice, and a stream can take it and refuse the notice behind it. So is the line of a soak or of a device
  acceptance step whose device memory stands in files,
  `kestrike-soak: remedy: this process is parked and still holds the device's commands, and files under the mark of the boot keep its device memory once it has ended: start no run, release, bind or zeroing on this host, keep a soak's receipt as it stands, end this process with SIGKILL, then start this state directory's owner once, whose proofs lift the mark, or reboot the host where no owner is set up here or that start is refused, and escalate with these lines`:
  its act is the line's own.
  A thread that parks through `hold` (`storage/device/spdk/connect.rs`) attempts its notice at once, and
  again one period of 60 seconds behind the return of each attempt, a refused one among them, for as long as
  its process lives. A write that never returns holds the thread at that attempt, and the thread keeps the
  custody all the same; a line the stream took need not stand in a unit's journal.
  Where the host refuses the thread's timed wait, the thread keeps its custody and makes no later attempt
  until its park returns, and this step's read of the processes still bars the release there.
  So lines that hold no
  notice do not show that no thread parked: the read of the processes, the confirmation and the account stand
  beside them. Second, the owner's processes, once `{bind_wait}` has passed
  behind the refusal: `ps -o pid,user,lstart,comm -p <pid>`, with the PID the owner's operator named, prints
  its heading and that process's line and exits 0 while the process runs, and its heading alone, at status 1,
  once it has ended; an output with no heading, as an `error:` line of `ps`, is a read that shows nothing. The
  read of the holder of the
  lock of `{bind_state_dir}` is step 3's read for `Lock(Kind(WouldBlock))`, with one difference: each input of
  its key is read by a command of its own, ahead of the lookup, that prints its status and its value. The key
  is step 3's, from the device of the lock file's mount: on an overlay mount `stat` prints another device
  number for the file than the listing names its lock under. The device:
  `lock={bind_state_dir}/bind.lock; mnt=$(findmnt -no MAJ:MIN --target "$lock"); echo "findmnt $? $mnt"`
  prints `findmnt 0` and one pair of whole decimal numbers with a colon between them, as `findmnt 0 259:1`
  reads, where it succeeded. The inode:
  `id=$(stat -c %i "$lock"); echo "stat $? $id"`
  prints `stat 0` and one whole decimal number where it succeeded. The key is built from the pair by step 3's
  `printf`, `key=$(printf '%02x:%02x' $(echo "$mnt" | tr : ' '))`, and the number stands in the lookup in the
  place of its inner `stat`: `grep " $key:<inode> " /proc/locks`.
  The key is printed ahead of the lookup, `echo "key $key:<inode>"`, and counts only where it stands whole:
  the device's two hexadecimal numbers and the decimal inode, with a colon behind each of the two, as
  `key 103:01:50991902` reads. An empty or a partial key makes the lookup a read that shows nothing, at
  either of its statuses. The lookup reads the host's own lock table only where the shell's mount table shows
  it:
  `awk '$5 == "/proc" || $5 == "/proc/locks" { print $5, $(NF-2) }' /proc/self/mountinfo && cat /proc/locks > /dev/null; echo "locks $?"`
  prints one line, `/proc proc`, and then `locks 0`. The status is that of the scan and the read together:
  the read of the lock table runs only behind a scan of the mount table that ended at status 0, so `locks 0`
  stands only where both succeeded. A second line, a line of `/proc/locks`, another type, an error line or
  another status shows a table that a mount covers, that is not the host's one procfs or that cannot be read,
  or a scan that did not reach the table's end, and the lookup is then a read that shows nothing.
  The lookup prints a line for
  each process that holds that lock, as an owner's process and a soak run do, and exits 0 with such a
  line and 1 with none. Only behind `findmnt 0` with one whole pair, `stat 0` with one whole number and a
  whole key is the lookup's status read: a `findmnt` or a `stat` that
  printed another status, an error line, a second line, a value in part or none makes the read one that shows
  nothing, whatever
  the lookup printed, since `printf` writes the device `00:00` where it is given no pair, and a lookup with
  such a key or with no inode prints no line and exits 1 over a held lock as well. A
  lookup that exits with another status than 0 or 1 shows nothing either. Both reads are vetoes and no
  inventory: a line of `ps` behind its heading, and a line of a lock's holder, is custody, and their absence
  does not show the shard without an owner process. The named PID can have ended and its number gone to
  another process, the lock's listing holds the locks of one file, and a process that a supervisor started
  again can stand ahead of its lock and of its attach. A refused attach that detached its
  controller, and one that refused ahead of any connect, returns to its caller, and the owner then ends by its
  own exit; one that kept its controller parks for good. So an owner process that still runs `{bind_wait}`
  behind the refusal is read as holding custody, whatever it printed. A supervised owner that was started
  again behind an exit refuses again as a new process: this step does not tell the two apart, and reads every
  owner process of the shard on `{bind_host}` as custody. The path of the attach is judged ahead of any
  release, and one path alone admits one. The invocation that printed the refusal attaches through the wrapper
  that holds custody (`attach_or_hold` in `storage/device/spdk/connect.rs`), as `kestrike-soak` and a program
  that attaches by the storage connect of this checkout do: that wrapper parks, in the place of returning,
  wherever a refused attach left its controller attached, so its return of the refusal to its caller shows the
  controller detached or never connected, for that attach alone: a controller that the invocation took by
  another attach is shown given up only by its own stop and detach. A detach that returned 0 shows that the
  driver gave the controller up, and does not show that VFIO has released the function: a process that still
  holds the function's VFIO group file or a device of that group holds it, and a release is then refused with
  `VfioInUse`. A caller outside that wrapper, as a case
  of the hardware lane is, can
  be handed the same refusal behind a rollback that failed, with no notice, and can then exit. So an
  invocation outside the wrapper, one whose path is not known, an end by a panic or a kill, and a detach that
  is not known are each a veto on the release, whatever the process's exit looks like.
  Third, the owner's operator's confirmation of both:
  that the refused attach returned to its caller through that wrapper, by a path that detached the controller
  or ahead of any
  connect, and that the owner's process then ended by its own exit, with no owner process of the shard running
  on `{bind_host}`. Fourth, the owner's operator's account of this binding since the bind: every invocation
  of the owner on it, each with its start, its end and the evidence that its custody ended: for each attach
  it made, that the attach took no
  controller, since it refused ahead of any connect or returned its refusal through the wrapper, or
  that the stop and the detach of the controller it took completed. A refusal that returned through the
  wrapper accounts for that one attach and for no other attach of the invocation. A process's own exit is not
  that evidence: a caller outside the
  wrapper returns behind a refused detach and exits by itself, and a soak that exits 2 behind a refused stop,
  unregistration or detach has ended abruptly. An escalation of custody that stands open from an earlier
  invocation carries forward and bars the release. The account names as well what starts the owner, a
  unit's supervisor and a launcher among them; and that no owner of the shard is started on `{bind_host}`, by
  a supervisor either, from this operator's request at entry until this operator reports a release that
  printed `released` and exited 0 within its wait. Where the step ends in any other way, the hold on new
  starts stays in force behind this operator's report, and a word of `{escalation_owner}` alone ends it, which
  names what shows the controller stopped and detached. The end of the owner's process does not end it: a start
  needs no release and no bind, since the record and the binding still stand, and the locks of a dead owner are
  free, so a new owner would attach a controller that can still write into the memory of the dead one. A start
  between the refusal's print and that request is an invocation of the account. An earlier
  invocation whose custody is not shown ended, as a parked invocation that was killed,
  a launcher that
  is not accounted for and a hold on new starts that cannot be kept are each a veto on the release.
  One item of step 3's Deviation, and no second, sends a refused attach to this step, whichever way the step
  is entered, from the Entry points row or on the word of that Deviation's last item among them: an attach
  that printed the line of the item on `SpdkAttachError::Geometry` is sent by that item, and every other
  refusal by the Deviation's last item, which routes none that printed that line.
  A release needs step 3's verified result for this binding as well: on the present boot
  the bind of `{bind_state_dir}` printed `bound` and exited 0, its read of the record and its devices printed
  the lines of step 3's Expected invariant for this volume and this address, each with the value it read, no
  item of step 3's Deviation other than the one that sent the refused attach here
  stands open on the binding, and no bind and no release of `{bind_state_dir}` ran since that read. A line of that
  read that holds `no answer inside the read's bound` or `unread:` in a value's place is a read that was not
  made, under its `driver:` or `override:` label and at the inspector's exit 0 as well. It needs as well
  the vouch for the directory that step 3's Rollback sets ahead of every release, which runs here from the
  start of the bind that printed `bound`, and not from that read alone: the read shows no saved setting of the
  ENI, so a record restored between the bind and the read prints the same lines. Whoever can restore or maintain
  the directory is asked for that vouch at entry, gives it inside the clock's bound, and holds the directory
  so from the request until this operator reports the release
  returned or the step ended with none. Where it is not given inside that bound, the Deviation's clause on
  step 3's verified result holds; a volume that was detached inside the boot is such a case, and step 3's
  Rollback names the runbook that holds its release. A second read of the
  record is no cure, since nothing holds the interval behind it. `bound` and exit 0
  do not show it: where the inspector could not read the record or show each of its devices, step 3 released
  nothing, and neither does this step. The release names a directory and no volume, and it acts on the record
  it finds there; the release with `--volume {volume_id}` behind `--release`, which step 3's Rollback states,
  is not this step's command. The release, and a new bind behind it, act on the devices of this host's binding, the ENI
  included where one is recorded: the release
  gives up this host's custody of the controller and restores the recorded ENI, the bind takes both again,
  and neither shows anything of
  another host that serves the volume. What the start of a service asks of the volume's own handoff stands in
  step 1's rule, and this step adds no proof of it. The release is run only where the refusal is
  `ExtendedReportUnsupported`, or one whose item
  of step 3's Deviation sends its release here, as the item on `SpdkAttachError::Geometry` does in the cases
  it names, where step
  3's verified result stands and the vouch for the directory is given, where each read counted, where neither
  read of the owner's lines holds a custody notice, where the second read prints the heading alone and no line
  of a lock's holder, each at status 1, and where the confirmation and the account came inside the clock's
  bound,
  each whole and
  with no veto: apply the Entry
  conditions' rule
  right before it, as step 3's Rollback states, and run
  `kestrike-bind --release --state-dir {bind_state_dir}`, with `--other-state-dir` for each other owner's
  state directory that the operator file names now.
- **Expected invariant:** step 3's verified result stands for this binding, each read counts, neither read of
  the owner's lines
  holds a custody notice, the second read shows no
  owner process of the shard, the owner's operator's confirmation and account come inside the clock's bound
  with
  no veto, the vouch for the directory comes inside that bound, and the release prints
  `released` and exits 0 within `{bind_wait}`.
- **Timeout:** one clock, the operator's, anchored at the time of the refusal's print, with `{bind_wait}` as
  its unit. At entry: the first read of the lines, the requests for the confirmation and the account,
  whatever the refusal, and the request for the vouch for the directory where the refusal is one that this
  step can make a release for; for every refusal that it can make no release for, the vouch and the
  directory's hold are recorded as `not applicable`, and a vouch that was not asked is no word that did not
  come.
  At one `{bind_wait}` behind the print, and not before: the second read of the lines and the read of the
  processes, which are made only behind a first read that holds no custody notice. By twice `{bind_wait}`
  behind the print: the first read, the second read and the read of the processes complete, and the
  confirmation and the account given, and the vouch where it was asked. A bound that is missed, a read
  started ahead of its due time
  and a
  print whose time is not known end in no release, by the Deviation's clauses on a read that shows nothing
  and on a word that did not come. The hold on new starts, which the request at entry asks for, stays in
  force through the
  release's return, whatever the clock reads, and behind an end with no release, or with one that did not print
  `released`, until the word of `{escalation_owner}` that the Action names. The release has a wait of its own: `{bind_wait}` from the start
  of its
  command to its confirmed return.
- **Deviation:** each outcome of the reads and of the release has one clause below, and none has two. A clause
  that names no custody notice and no owner process holds only where every read counted, as the Action states.
  For an entrant that RB-hold-device step D2 routed, the clause on that step's read stands ahead of every
  clause but the first, and a clause behind it that names a refusal holds only for a refusal that names the
  cause that step's read shows, as the Action's test states.
  - A custody notice in the owner's lines, at either read of them, or an owner process of the shard that the
    second read shows, by a line of `ps` behind its heading or by a line of a lock's holder: the attach kept
    its controller, or is not shown to have given it up. Under the first of the three lines the controller's
    registers did not show it disabled within the attach's bound, so the controller can still reach the memory
    of that process. Under the second the registers showed it disabled and the attach's own detach then
    failed. The third line names no cause and does not show the controller disabled, and neither does any
    other custody notice. Under each of them that process does not end by itself and keeps the controller.
    Leave the process and the bind as they are, send the process no signal, run no release, start no new bind,
    and escalate to `{escalation_owner}` at once, whatever step 1's read had printed, with what is in hand:
    that read as recorded, the owner's lines, and the second read's output where that read was made. Behind a
    notice at the first read no second read is waited for, and the record reads `not taken, custody notice`
    in its place.
  - No custody notice in a first read of the owner's lines that counted, an entrant that RB-hold-device
    step D2 routed, and those lines do not positively show a refusal of this invocation that names the
    cause that step's read shows, as where its refusal names another cause or none, or nobody can identify
    one as this invocation's: the read confirmed a cause that the owner's lines do not name. Leave the bind
    and every process and every file of its device memory as they are, run no release, start no new bind,
    and escalate to `{escalation_owner}`
    at once with both, the read's whole output and the owner's lines. The reads of the owner's custody and
    the requests that are still due are made on the step's clock all the same, and custody found there is
    reported under the first clause.
  - Neither a custody notice nor an owner process in what was read, and a read that shows nothing: a read of
    the lines or of the processes that was not made, was started ahead of its due time, did not complete
    inside its bound of the step's clock, has a bound that cannot be told since the time of the refusal's
    print is not known,
    printed an error, a diagnostic or a part, or whose target is not shown, as where the owner's operator
    cannot name the invocation's PID and start time or the lines were not kept. Nothing is shown given up.
    Leave the bind and every process and every file of its device memory as they are, run no release, start no new bind, and escalate to
    `{escalation_owner}` with what is in hand.
  - No custody notice and no owner process, and a refusal other than `ExtendedReportUnsupported`, those
    whose item of step 3's Deviation sends its release here and the two of the next clause: this step makes
    no release for it. Leave the
    bind and every process and every file of its device memory as they are, start no new bind, and escalate to
    `{escalation_owner}` with the owner's lines; a line of `kestrike-soak` that names its own act is followed
    as its section states (The soak's inputs, refusals and verdict).
  - No custody notice and no owner process, and a refusal `SpdkAttachError::Stale` or
    `SpdkAttachError::KernelBinding`, the two behind a hold that RB-hold-device routes to this runbook: this
    step makes no release for either, records the vouch and the directory's hold as `not applicable`, as
    for every refusal that it makes no release for, and refers
    both to the reads of
    [A hold that RB-hold-device routed here](#a-hold-that-rb-hold-device-routed-here). That section adds no
    release to this step and lifts none of its vetoes: each of the two ends there in reads and an
    escalation, with no bind and no release. Where this step
    was entered with no read of RB-hold-device step D2,
    as behind a single refused attach that no held restart stands behind, that read is made now, as
    that section states it, with `{volume_id}` and the address of the kept `bound` line, and no earlier
    read stands in its place: step 3's read of the record and its devices showed the controller ahead of
    the refusal. Where one of the two inputs is not in hand, or the read does not count there, run no
    release and no bind, and escalate to `{escalation_owner}` with the owner's lines and what the read
    printed.
  - No custody notice and no owner process, a refusal this step makes a release for, and step 3's verified
    result does not stand for this binding: its read of the record and its devices was not made on the present
    boot, printed other lines than the Expected invariant's or a line of no answer in a value's place, an item
    of step 3's Deviation other than the one that sent the refused attach here stands open on the binding,
    a bind or a release of `{bind_state_dir}` ran since that read, or the vouch for the directory was not
    given inside the clock's bound. Run no
    release, start no new bind, leave
    the bind and every process and every file of its device memory as they are, and escalate to `{escalation_owner}` with what is in hand: the
    owner's lines, the reads of this step and what step 3 recorded.
  - No custody notice and no owner process, a refusal this step makes a release for, step 3's verified result,
    and a veto, or a confirmation or an account that did not come whole
    inside the clock's bound: the owner attaches outside the wrapper that holds custody (`attach_or_hold`),
    as a case of the hardware lane does, or its path is not known; the owner's process ended by a panic or was
    killed; the owner recorded a stop as unproven; the detach is not known; an earlier invocation's custody is
    not shown ended, whatever its exit, or an escalation of its custody stands open; a launcher is not
    accounted for; the hold on new starts cannot be kept; or the word did not
    come. An exit
    of the process, at whatever status, lifts none of them. Run no release, start no new
    bind, leave the bind and every process and every file of its device memory as they are, and escalate to `{escalation_owner}` with the owner's
    full output and
    step 1's read as recorded, whatever that read had printed.
  - A release is judged first by the time of its return, which the operator confirms on its clock where the
    command's shell takes the next command, and only then by what it printed. A release with no confirmed
    return within `{bind_wait}` of its start takes the clause below on a release that has not returned,
    whatever it has printed by then, `released` and the `RecordChanged` line among it. The three other
    clauses on a release hold for a release whose return within `{bind_wait}` is confirmed.
  - The release returned within `{bind_wait}`, printed `released` and exited 0. Behind
    `ExtendedReportUnsupported`, where
    the attach found
    bit 0 of CTRATT clear on the controller: where step 1's read had printed `io2` and `True`, escalate to
    `{escalation_owner}` with that read as recorded and the attach's refusal; where it had not, the bind was
    made past step 1's stop: the release ends the procedure, and a new bind starts at step 1. Behind a refusal
    whose item of step 3's Deviation sent its release here, that item states what follows. The services stay
    stopped behind this clause as well: where it escalates, their hand-back is `{escalation_owner}`'s, and
    where it does not, step 1's Rollback hands them back, by its rule for an attempt that step 4 ended with
    this release.
  - The release returned within `{bind_wait}` and printed
    `kestrike-bind: RecordChanged { state_dir: "<directory>" }`, at
    whatever status: it refused before any
    restore. Run no release again and escalate to `{escalation_owner}` with the output: a release takes the
    record that `{bind_state_dir}` then holds, and another bind or release can have changed it.
  - The release has no confirmed return within `{bind_wait}` of its start: leave its process as it is, signal
    nothing, run no
    second release, start no new bind and leave the bind. Take step 3's Timeout read from a second root shell,
    and escalate to `{escalation_owner}` with the command as run, its start time, the time waited and that
    read's output. Where the release returns behind that, give its output and exit status to
    `{escalation_owner}`, who rules on it: a late result takes no other clause of this step, `released` at
    status 0 among them, and opens no new bind.
  - Any other result of a release that returned within `{bind_wait}`, which is another line than those two, no
    line, or
    `released` beside another status than 0: leave the bind as it is, start no
    new bind, run no release again, and escalate to `{escalation_owner}` with the output, whatever step 1's
    read had printed. Step 3's Rollback states what each refusal of a release shows. A release judges no
    process's life. It refuses with `Lock(Kind(WouldBlock))` while another process holds the lock of
    `{bind_state_dir}` or of a recorded device, and with `VfioInUse` while a process holds the VFIO group file
    of a recorded device or a device of that group, as an owner that keeps its controller does
    (`kestrike-bind --help`). An owner process that holds none of them refuses no release, so neither a
    refused release nor one that printed `released` shows whether the owner ended: this step's reads, the
    confirmation and the account bear on that.
- **Retry or reconcile:** the reads repeat freely, and a later read that holds a custody notice or shows an
  owner process takes its clause. A read that shows nothing is made again only inside its bound of the step's
  clock; behind that bound its clause holds, and a later read lifts it no more than it lifts a
  veto. The release is run once: behind each of its outputs this step runs no second
  release.
- **Rollback or roll-forward:** where no release was run, the step changed nothing. Behind a release that
  returned the controller to `nvme`, a new bind from step 1 returns it to `vfio-pci`; the release returns
  nothing that a process lost to a miss of the bind. No end of this step starts a service. Behind a release
  that printed `released` and exited 0 within its wait, where this step escalated nothing, step 1's Rollback
  hands the services back, by its rule;
  behind every escalation of this step they stay stopped, and their hand-back is
  `{escalation_owner}`'s.
- **Evidence:** the refusal's line and the time of its print, from which the step's waits run; the invocation
  the owner's operator named, with its PID and its start time; the owner's lines at each read that was made,
  with its time, and
  `not taken, custody notice` for each read that a notice at the first made needless; the second read's
  commands as run, with their output, their exit statuses and their start and end times; the owner's
  operator's confirmation and account, each with its
  time and who gave it, or that none came, and the report or the word of `{escalation_owner}` that ended the
  hold on new starts, with its time, or that the hold stands;
  the vouch for the directory where it was asked, with its time and who gave it, or that none came, and the
  report that ended the hold on the directory, with its time, and `not applicable` for the vouch and for the
  directory's hold behind every refusal that this step can make no release for;
  each decision of this step with the clause it rests on; and, where a release was run,
  its command as run with its start time, the time of its return as the operator confirmed it, its output and
  its exit status, and, where it did not return within
  its wait, step 3's Timeout read with the time waited. Of a process of another program than
  `kestrike-bind`, `kestrike-client` and `kestrike-soak` the evidence carries what step 3's Deviation lets an
  escalation carry.

### Step U1: Move an earlier build's record before an upgraded process first takes the directory's lock

- **Effect:** REVERSIBLE
- **Precondition:** an upgrade of the binaries of `{bind_host}` is planned, no upgraded binary is installed yet, and a state directory of the host holds a record that an earlier build published under a staging name.
  That no upgraded binary is installed is the upgrade's plan and the operator's account of it: no read of this step shows it.
  A record that an earlier build published under the staging name of one of the directory's records (`mappings.tmp`, `authority.tmp`, `authority-refused-<digest>.tmp` or `authority-unconfirmed-<digest>.tmp`, each spelled exactly so, with `<digest>` as 64 lowercase hexadecimal digits) is removed as a staging file where it is a regular file of the tool's user with one name that is empty or whole, and that removal prints the one line of a removal, behind which the file is gone.
  An installed build whose lock already sweeps counts as upgraded: its first acquisition removed a whole record, and a move that ends at exit 0 with 0 moved does not show that none stood.
- **Target proof:** `{bind_state_dir}` is the state directory the upgrade is planned for, and the read of [the entry conditions](#the-entry-conditions) printed `absolute` for it.
  Ahead of the move the operator lists `{bind_state_dir}` and its `soak-store` and records the number of entries at a staging name, the Precondition's record among them, and the move's last line then prints no lower count: a lower one, `0 moved` among it, over a directory that was to hold such a record shows a move made on another directory, as another owner's state directory, or a record that was gone ahead of it, so install nothing, start none of those processes and escalate to `{escalation_owner}` with the line and the listing.
- **Action:** Move such a file to an unused name that ends in `.legacy`, such as `mappings.tmp.legacy` for `mappings.tmp`, before an upgraded process first takes the directory's owner lock: a bind or a release over the directory, a `kestrike-client` start whose `--mappings` names the directory's mappings file or whose `--state` is the directory, a `kestrike-client check` whose `--state` is the directory, a start of the client inside a service that hosts it through the library, whose mappings file stands in the directory, a `kestrike-soak` run whose mappings file stands in the directory, a case of the hardware lane or a `kestrike-measure` command whose state directory is the directory, and the `init`, the `reset` or the `run` of a lab build of `kestrike-owner` whose configuration names the directory as its `state` each take it, and each sweeps the directory first.
  A bind, a release, a `kestrike-soak` run, a `kestrike-client` start and `check`, and a lab build's `init` and `reset` print the lines of that sweep on standard error, each under its own name: `kestrike-soak: owner lock: `, `kestrike-client: the mappings' directory: `, `kestrike-client: the state directory: `, `kestrike-client: --state: ` for a `check`, and `kestrike-owner: init: ` or `kestrike-owner: reset: ` open the line in the place of `kestrike-bind: owner lock: `.
  A case of the hardware lane, a `kestrike-measure` command, a lab build's `run` and a service that hosts the client through the library print no line of their sweep, for an entry it removes as for one it keeps.
  The second form of that word, `kestrike-client check requests`, and a request word of `kestrike-client` (`fill`, `put`, `get`, `miss`, `concurrent-gets`, `loaded-stop` or `status`) take no lock of the directory and sweep nothing: each asks the served start of its `--state` over that directory's socket `requests`, and that exchange ends inside its own bound.
  The line each then writes is not bounded: it can wait on a full output pipe, with no lock held.
  So neither is a client, neither bars a bind, and neither is one of the processes that take the lock.
  Make that move with the upgraded `kestrike-bind` alone, run from the place its build left it, ahead of the install of an upgraded binary at a path that a unit, a timer or an operator starts: `kestrike-bind --move-kept --state-dir {bind_state_dir}`, the command of step 3's item on a kept staging entry, which states its three ends.
  The command takes the directory's owner lock, sweeps nothing, and moves each entry at a staging name of the directory and of its `soak-store` to a name that ends in `.legacy`, an earlier build's record among them and a whole staged `watermark` apart, which the store's next open removes, so it needs no unit masked and no process stopped.
- **Expected invariant:** The order is fixed: an upgraded binary is installed, and the upgraded `kestrike-bind` binds or releases, only behind a move that ended at exit 0 with its last line `move-kept: <count> moved; "<dir>" synced`.
  An upgraded process that takes the lock ahead of that move removes the record with the move never made.
  A service that hosts the client through the library over this directory is such a process, and its start prints no line: the upgrade's plan stops it ahead of the move and starts its upgraded build only behind a move that ended at exit 0.
  This runbook stops no hosted client, and a service of the earlier build that still runs holds the directory's lock, so the move ends at status 1 behind `Lock(Kind(WouldBlock))` until that service has ended.
- **Timeout:** none of this step's own: the command's ends, a run whose status did not arrive among them, are those of [the item **A kept staging entry**](#step-3-bind) of step 3's Deviation.
- **Deviation:** Behind every other end, install nothing and follow that item.
  Where an upgraded binary is installed already, the Precondition does not hold: start none of those processes, move nothing, and escalate to `{escalation_owner}`.
- **Retry or reconcile:** [the item **A kept staging entry**](#step-3-bind) states which end of the command is run again, and behind every other end the command is run again on the word of `{escalation_owner}` alone.
- **Rollback or roll-forward:** none: the record stays under its `.legacy` name, and no line of this runbook moves it back.
- **Evidence:** the command's output and its exit status in `{evidence_store}`, as [the item **A kept staging entry**](#step-3-bind) states.

## The soak's inputs, refusals and verdict

`kestrike-soak` runs the owner's attach of a volume this runbook bound, and its lines name what it refused and
what to do. What follows states the soak's inputs and lines as its code holds them. Beside the receipt, the
run's entry in `{evidence_store}` holds two things: the UTC time at which the run started, as the operator read it, and its
exit status, which the receipt does not hold. A receipt that ends `passed` is a pass only beside exit status 0.

- Its command line: `--help` or `-h` as the one word prints the soak's inputs and exit statuses, `clock-reading` as
  the one word prints one reading of the owner reader's clock, `format-set` as
  the one word prints the format set the build declares under the SHA-256 of the file the kernel started, which is the program's executable where it is started by its path, and exits 0,
  or 2 where the executable could not be read, with no set, or the set could not be written, and `--version` or `-V` at any
  place among the words prints the build's revision and one line for each format the soak reads or writes. Any
  other word exits 2 on a line that names it, ahead of either mode.
- Its two paths: `KESTRIKE_MAPPINGS`, the `mappings` file of the state directory of this bind, named by that
  last component with no slash behind it, and `KESTRIKE_SOAK_RECEIPT`, a file outside every soak store, every
  copy of one and every hugepage pool, under a name no record of a state directory takes. The soak tells both by the entries beside the
  receipt: where `watermark` or `shard-1` names anything but a directory it refuses every name, with
  `KESTRIKE_SOAK_RECEIPT names the soak-store/<name> record` whatever the directory is called, and where
  `bind.lock` does it refuses a record's name, with `names the <name> record`; behind either line, put the
  receipt in a directory outside the state directory that holds none of the three.
  It refuses the names `watermark` and `shard-1` in every directory, an empty one too, with the first line: give
  the receipt another name.
- Its eight required bounds: `KESTRIKE_N_REG`, a count of registrants from 1 to 4,094, so the Extended Report
  of `64 + 64 * (N_REG + 1)` bytes fits the driver's largest command of 262,144 bytes, and 8 or more for a
  Report that is conclusive for a volume record's pairs; `KESTRIKE_N_RESV`, exactly 2; `KESTRIKE_T_REPORT`, `KESTRIKE_T_PA`,
  `KESTRIKE_N_RETRY` and `KESTRIKE_REPORT_PERIOD_US`, 1 or more each; `KESTRIKE_CLOCK_ERROR_US`, 0 or more;
  `KESTRIKE_SERVING_WINDOW_US`, above the larger of the period and `T_REPORT`, plus `T_REPORT` plus the clock
  error. One Report is pending at a time, so a Report that takes longer than the period delays the next
  submission until it completes. The bound assumes each Report reaches certification within `T_REPORT`, the
  next submission occurs as soon as both the period has elapsed and the pending Report has completed, and the
  clock error stays within `KESTRIKE_CLOCK_ERROR_US`. A scheduling stall of arbitrary length delays a
  submission past that point, and the window can then close between two Reports that each meet their deadline.
  The bound leaves no room for the run's own turn between a Report's completion and the next submission, for a
  full device queue, or for a refused submit, which waits one more period: choose a window above the bound by
  more than those.
  No run on a device has measured a Report's time on an `ebs` volume. The five times are
  microseconds of the boot clock (`CLOCK_BOOTTIME`), which counts suspended time and never steps back;
  `T_PA` counts from the serving clock's reading ahead of a Register's or an Acquire's submit, and a missing
  or falling reading defers the step. A value outside its bound exits 2 ahead of the owner lock on a line that
  names the input and its bound. A second limit on `KESTRIKE_N_REG` is read later: the attach of an `ebs`
  volume, ahead of the soak store's attempt, refuses a Report above the driver's largest usable transfer,
  at most 262,144 bytes, which holds 4,094 registrants. That refusal reads `kestrike-soak: attach: SpdkAttachError::ReservationLimits`, as
  does the refusal of a queue that grants 2 commands or fewer; it prints that one line and exits 2. The optional inputs and their defaults: `KESTRIKE_SOAK_SECONDS` 60,
  `KESTRIKE_SOAK_SEED` 1, and `KESTRIKE_ALLOW_NO_IOMMU` off unless it reads `1`. The gated owner case's
  values are the starting values (`N_REG` 2, `N_RESV` 2, `T_REPORT` and `T_PA` 1,000,000, `N_RETRY` 1, a
  window of 10,000,000, a period of 100,000, a clock error of 0); six runs of 60 s passed under them on
  one `io2` volume of one host.
- A name within two edits of one of the soak's fourteen inputs, and `KESTRIKE_DEVICE_ACCEPTANCE` beside one of
  the soak run's own inputs, are usage errors that exit 2 ahead of every input and every file. Once its receipt
  has opened, a run prints `inputs in force:` on standard error, with each input marked `given` or `default`;
  a standard error that takes no byte loses that line. The same keys are its receipt's first line, of section
  `inputs`, written with the soak's first record. A run refused before its first receipt write leaves the
  bytes of an earlier receipt as they stood; for a receipt that takes its lines in place the open's request for room can move that file's times, and the
  run sets them back only where the caller may set them. A receipt that is a regular file at its own name keeps its bytes until the run
  concludes: the run's lines go to a partial receipt beside it, the receipt's path with `.partial` behind it, a new
  file that the run's first line creates and locks. The run replaces no entry at that name: where one stands the
  open refuses the run with `.partial exists`, and where one appears behind the open the first line fails; the
  entry keeps its bytes either way. Give the receipt no name that ends in `.partial`: the open refuses a regular file
  and a receipt that does not stand yet under such a name, where a killed or parked run's lines can stand, which
  a receipt published there would replace. Behind the `concluded` line the run syncs
  the partial receipt, renames it over the receipt's name and syncs the directory, so the receipt's name holds
  a whole receipt, one that ends in its `concluded` line, or the empty file the open made where none stood. A
  run that is killed, that parks or whose receipt line fails ahead of the rename leaves the lines it wrote in
  the partial receipt and the receipt's name as it stood. A next run at that path is refused while the partial
  receipt stands, and the refusal's line gives its rule: a partial receipt of a run that was killed or parked,
  or that ended on an error or on a failure whose act keeps the volume, is evidence, so start no run and escalate to
  `{escalation_owner}` with it; only where that run's act was a rerun, or the entry is no run's, move it to
  another name, which keeps its lines, and run again. Across a power cut only what a
  sync covered is kept: the run syncs the partial receipt once, ahead of the rename, so a partial receipt can
  come back short or absent. The published receipt is a new file with the owner, the group, the access ACL and
  the permission bits of the receipt that stood, and a hard link to the earlier receipt keeps the earlier
  receipt; a run that is neither root nor the receipt's owner is refused at the open, and so are a run that
  cannot give that access to a new file in the receipt's directory, a receipt whose directory takes no new
  file, and a receipt that is a mount point, over which a rename fails. The run renames
  only where the receipt's directory, its name and the partial receipt's name led to what it opened at its last
  look ahead of the rename; where one leads elsewhere there the `concluded` line fails with `Stale file handle`
  and each entry stays. The look and the rename are two calls: let no other program move, create or remove
  those names while a run is at work. The rename starts only while the run still waits for its `concluded`
  line, and a failure behind the rename leaves this run's whole receipt at the receipt's name and no partial
  receipt. A regular
  receipt's name holds at most 247 bytes. A receipt reached through a symbolic link, `/dev/stdout`,
  `/dev/stderr` and a descriptor's path among them, takes its lines in place, as a pipe or a terminal does, and
  its first write empties a regular file the link leads to: give each run a receipt path of its own where an
  earlier receipt is evidence to keep. Each receipt line has 30 seconds from the start of its own write. The
  opening of the partial receipt, the `inputs` line and the first record share one such bound, which does not
  cover the open, and the `concluded` line shares one with the sync and the rename behind it. A line that fails or
  outlasts its bound is a failed receipt write, exit 1, and the run's last line names the receipt: it is not
  confirmed as this run's whole receipt, and the lines the run wrote stand in the partial receipt where that
  file stands, or in a receipt that took its lines in place or whose rename had begun; where the first line
  failed with `File exists`, the line says that neither file holds a line of the run. The soak polls
  the volume while a cut's line is being
  written, so a slow receipt takes no time from a read's or a fill's patience. A write that outlasts its bound
  keeps the state directory's owner lock until the write ends, and a next run is refused until then.
  A receipt that is a regular file is locked for its run, so a run on another state directory that names the
  same file exits 2 with `another run holds this receipt`.
- The receipt's lines, in their order: the `inputs` line; the run line, the first line of section `soak`,
  written behind the attach that serves, which names the seed, the seconds, the workload's six constants, the
  device's kind, volume, serial, PCI address and reach, the mappings record's instance and boot, the
  session the run took from the soak store and the shape of the attach that serves, as `attach` with
  `buffer_bytes`, `table_depth` and `read_ahead`, and holds the host's wall clock at the run's start as
  `own_wall_clock_unix_seconds`, which is the host's own reading, attested by no other party, and no evidence
  of the order of two runs or of a run and another event; one cut line for each window; the
  lifecycle line, whose `metadata_failed` counts the metadata commands that ended failed, a write the volume
  then wrote again among them, so that a count above 0 beside a pass says the device failed a write; and last, behind the teardown, the `concluded` line, which reads `passed`, `failed` with the
  failure, or `error` with the error. A run may attach twice: under a largest transfer below the buffer
  of the volume's kind, 131,072 bytes on `nvme` and 262,144 on `ebs` and `hdd`, whose own buffer holds the record
  chunk it stops its first controller and attaches again under the shape that
  transfer selects, writes one run line, behind the second attach, and writes none where it is refused ahead
  of that line, between the two attaches or behind the second. A receipt of a build that wrote no `attach` member holds the other members alone. A line
  `kestrike-soak: identity:` says that the second attach did not name the serial and the namespace that the
  first named: the run served nothing and exits 2; start no further run, keep the line and escalate to
  `{escalation_owner}`. A run refused ahead of its run line writes nothing to its receipt, and a
  parked run writes no `concluded` line. Read a receipt by its last line and the exit status together: an
  empty file is a receipt that a run opened and no run concluded; a whole receipt ends in its `concluded` line,
  and `passed` goes with exit 0, `failed` with exit 1 and `error` with exit 2; a partial receipt,
  the path with `.partial` behind it, holds a run whose receipt was not published, which is a run still at work or a park, a
  kill or a receipt line that failed, and no pass. Where a partial receipt, or a receipt that takes its lines in place, holds a run line and
  no `concluded` line and the reader holds neither the exit status nor the park's lines, read whether the
  run's process still stands ahead of any stop: by the unit that started it,
  `systemctl show -p ActiveState -p MainPID <unit>`, and by `ps -ww -C kestrike-soak -o pid,user,lstart,args`.
  A process that still stands can be parked, and a parked process holds the controller: stop no
  unit, and ahead of any signal take the rule of a parked soak below. A last line whose write outlasts
  its bound can still land whole, so a receipt can end `passed` beside exit 1 with `Receipt`: that is no pass. A receipt that refuses the
  `concluded` line turns a run with no failure into exit 1. At its open the run asks for room for one block of
  4,096 bytes: for a regular receipt at its own name it makes a file with no name in the
  receipt's directory, gives it the access of the receipt that stood, writes the block to it and drops that
  file, and for a regular file that takes its lines in place it reserves
  the block behind the file's end, with no byte written and the
  length kept,
  and reads the file size limit; where the file system has no room for it, the run exits 2 with
  `has no room for a first line`, ahead of the soak store's attempt, and an earlier receipt keeps its bytes.
  A file system with no call that reserves a block, or that makes no file with no name, opens a standing
  receipt with its room unread, and so
  does a pipe, a terminal or another character device that stands as the receipt.
  The receipt grows by one cut line a window with no cap and no rotation: a test build over the simulated
  device wrote about 22 kB a second (79 MB an hour), and six runs of 60 s on one `io2` volume wrote 51 to
  53 kB a second (184 to 189 MB an hour).
- A failed run prints three lines on standard error: the failure, `kestrike-soak: cause:` with the sentence
  that states why the run failed, and `kestrike-soak: remedy:` with the one act the failure asks for. The act
  is one of three. The run proves nothing and runs again (`Inconclusive`, `Interrupted`, `NeverServing`),
  once this process has exited and with a receipt path of its own, since a run that concludes at the same
  receipt path replaces the receipt. A
  named step comes first: a format mismatch, a blank device under a committed label, a stale session, whose
  act is to restore the `soak-store` of the state directory that last attached the volume or to bind a
  replacement, a volume of shared reach that the store's label refuses (`OtherDevice`), whose act the label's
  item below states, and a failed receipt line with no withdrawal beside it, whose act is to clear the cause its
  line names (room on the receipt's file system, a receipt that is writable, a reader on the receipt's pipe)
  and to run again once the process has exited, with a receipt path of its own where the receipt is a file: a
  run at the same path replaces what this run wrote, and it is refused while the partial receipt stands. A
  failed receipt line beside a withdrawal keeps the volume, as every other
  failure does. For every other failure the receipt and the volume stay as they stand until someone has read them,
  and so does a partial receipt beside the receipt:
  start no run, release, bind or zeroing on the volume, and escalate to `{escalation_owner}` with the three
  lines, the receipt and that partial receipt. A root slot whose read failed, `SlotUnreadable`, is such a
  failure, and the step of a blank device names no run: neither run compared a root of the volume with the
  session it took from its `soak-store`, and under a store one attempt behind the volume the next run can pass
  that comparison and rewrite both root slots. A partial receipt that the run made holds the run's lines, and
  the receipt's name then holds what stood before the run: a line
  `kestrike-soak: this run's receipt is not confirmed as its whole receipt`,
  ahead of the three lines of such a failure or of an error, says that the
  run's last receipt line or an earlier one did not reach the receipt. A failure raised behind a withdrawal on a volume that served, an operation it refused
  or the close's own reading of it, reads `Withdrawn`
  with the withdrawal's cause, where the run recorded no other failure or one whose act is a rerun.
- A second failure inside the close: the first failure a run records is the run's, with two rules for its
  close. Where the recorded failure's act is a rerun (`Interrupted`, `Inconclusive`, or a failed receipt line
  with no withdrawal beside it) and the close then meets a failure whose act names a step or keeps the volume,
  the later failure is the run's, and its act is the one to follow. Where the recorded failure is a format
  mismatch or a stale session (`Metadata` with `FormatMismatch` or `StaleSession`), whose act names a step,
  and the run's authority withdrew by the end of the volume's close, the run fails `Withdrawn`, and its act,
  which keeps the volume, is the one to follow. The lifecycle line names the earlier one
  under `replaced`, and a fourth line, `kestrike-soak: replaced:`, names it with its cause ahead of the three
  lines of the failure. A failure that a volume that never served explains replaces nothing, and as the
  recorded failure it gives way as a rerun does. Ahead of the
  close, and for two failures whose acts are of one kind, the first failure stands.
- What a pass covers: ahead of its last cut the close reads back, once, each record the soak holds, and
  judges each read as every read of the run. Exit 0 with `concluded: passed` therefore states that the run
  recorded no failure, that every record the soak held at its close read back whole, and that the teardown
  ended. It shows nothing of a record that was evicted, expired or invalidated earlier, of a power cut, or of
  an earlier run on the volume. A run's storage spans the first 64 MiB of the volume, which its run line states
  as `occupied_bytes` beside the volume's size, `volume_bytes`, and holds at most 32 records of up to 200,000
  bytes there at a time: a pass shows nothing of a byte that no record and no metadata of the run took, inside
  that span or behind it, and of its speed only that each fill the run published took at most 30 seconds and
  that each read had its verdict by the end of the deadline collection behind its 30 seconds. A run whose authority withdrew
  by the end of the volume's close fails `Withdrawn`, whether it served or not, where it recorded no other
  failure, one whose act is a rerun, one that a volume that never served explains, or a format mismatch or
  a stale session, and whether the
  withdrawal came ahead of the read-back, inside
  it, in the cut or the drain behind it, or in the volume's close; beside a failed receipt line the withdrawal
  joins that failure, and the run's act then keeps the volume. A run whose record window closed ahead of the
  read-back's end fails
  `Unrenewed`. The read-back and the drain share one patience from the read-back's first submit attempt: a
  read-back read still live at its end fails the run `Stalled`, whether or not another record is still unread,
  and where no read-back read is live there and a record is still unread, the run fails `Inconclusive`.
  A read's deadline is judged in a deadline collection: the first poll at or behind a read's 30 seconds, the
  takes behind that poll and the judgment behind the last take. The poll is one whole poll and may dispatch:
  it gives a waiting read its command and submits what any poll submits. Behind it the soak takes the
  completions the device hands over, of any command, and checks what is verifiable of each read it took. The
  takes release no submission that waits: until it has judged, the soak gives no read its next command and
  advances no fill, and a take reaps the device's completions through a pick that leaves each command the
  driver accepted and has not yet released to the device unreleased, one the poll wrote among them. A take can
  write one kind of command: the second read of a read that failed its check or, on the kinds `nvme` and
  `hdd`, that the device failed or cut short. The shipped driver defers each command it accepts. On the kinds
  `ebs` and `hdd` its submit writes the read to its queue, whose submission doorbell the driver's next
  ordinary poll of that queue rings. On kind `nvme` it keeps the read, written to no queue, until a pick with
  room or the driver's ring behind a fill's write puts it on its queue, where it waits for the same doorbell.
  A take's pick rings no submission doorbell and a take advances no fill, so no take releases that read: it
  waits, accepted and not released to the device, for a later whole poll. A driver that hands a command to
  its device at the submit sends that read within the take, and its completion can come within the takes. A
  take is
  idle where it takes no completion from the device, applies none and leaves no read it took waiting for its
  check. The taking has three exits: an idle take, a ledger with no read left to judge, and a bound. The
  bound: the soak makes at most one take more than the commands the volume held behind the poll, the
  cancelled ones among them. Under a driver that defers, no other command can end within the takes. Under one
  that does not, the second read can: the bound counts no command for it, and a take that takes its
  completion and no other spends one of the bound as a take that ends no command does. A take spends one of
  that bound however many completions it takes, and a take
  that takes only completions which end no command spends one and ends none: a completion of no command, one
  part of a read or a write that the driver itself split, whose end pushes nothing until the command's last
  part, and a completion that the library answers by writing its command again, which it does on no controller
  the shipped driver connects, since that connect asks for no retry. The bound leaves room for one such take,
  so two of them can end the taking while a read's completion still stands posted at the device, and a
  device of kind `hdd` whose reads or writes the driver splits is a sound device that can bring a run
  there. The
  judgment reads the clock behind the last take: a read that then has no verdict and has reached its 30
  seconds fails the run `Stalled`. A record that takes two commands ends `Stalled` there where its second
  command still waited for the soak to give it, and so do a read that waited for a free command and a read
  whose command the poll wrote and the driver deferred. The read-back judges so at its patience and the close
  ahead of its cancels, a read of the workload that is still out as a read of the read-back. The receipt
  witnesses a verdict by the end of the deadline collection and no time of arrival: the soak holds no time at
  which a completion arrived, and a completion handed over while it takes is credited though it may have
  arrived behind the 30 seconds. Two things leave at the device a completion that stood posted while the soak
  took: a taking that ends at its bound, and a driver whose take is idle while a completion waits, one that
  takes no completion from the device, applies none and leaves none waiting, which ends the taking as an idle
  device does. The read then fails `Stalled` though its completion stood posted, or the close cancels it with
  its bytes unchecked, which records no failure, and the printed lines cannot tell such a read from a real
  stall. `Stalled` keeps its act
  either way: keep the volume, start no run and escalate to `{escalation_owner}`. The patience ends
  the wait for a read that does not come, and the read-back submits no read behind
  it.
- The state directory stands on XFS or on ext4 with its journal, as the entry conditions state. Both of its
  checks refuse a tmpfs or a ramfs state directory by the file system type `fstatfs` reports, the path's
  check ahead of the owner lock and the held directory's ahead of the mappings read and the soak store's
  open; a lock directory under `/run` keeps its own rule. A type read sees the file system that holds the
  directory: an overlay over a tmpfs and a disk file system on a RAM block device read as their own types, so
  the operator verifies two premises before the first run: the mount, that the state directory is on that
  disk's XFS or journaled ext4 at every boot, and the disk, that the device under the state directory writes a
  sector whole or not at all (SECTOR-ATOMIC in `docs/storage-assumptions.md`). The party that establishes the
  second is the deployment, the operator who chooses the device and its file system: the device's vendor states
  it for a write that a power loss cuts, and neither the file system's type nor the acceptance mode's capture
  of the cache volume shows it. Where no such statement stands: `TBD - BLOCKS EXECUTION`, and escalate to
  `{escalation_owner}` ahead of the first soak.
- The pages: the soak's arena maps three 2 MiB hugepages on NUMA node 0 on kind `nvme`, six on `ebs` and eleven on `hdd`,
  at every `KESTRIKE_N_REG` the run admits;
  its registration needs a memlock limit of at least the arena's extent, 6 MiB, 12 MiB or 22 MiB, with room beside
  it for the memory DPDK itself locks for the device, in IOMMU mode and without an IOMMU alike: there the process pins
  the arena through `io_uring`, which the kernel holds to the same limit. That limit is the soft `RLIMIT_MEMLOCK` of the running
  thread, and a thread that holds `CAP_IPC_LOCK` effective in the initial user namespace has none; the
  capability in a child user namespace keeps the soft limit. DPDK's own allocations draw from the same
  hugepage pool: six runs on one `io2` volume, under an arena of four pages, had six 2 MiB hugepages in use at the
  most. No run has read the pool under the present arena, and none has measured
  the memlock limit of IOMMU mode, since that host has no IOMMU. An `arena:` line whose `Map` failed for lack of memory, or whose
  `Populate` failed with a bad address, names the pages asked for, their size, the nodes and the error, and,
  unless it holds the words `arena rollback retained`, the act: reserve that many free pages of that
  size on those nodes beyond the environment's draw, or raise the limit of the process's hugetlb control group
  (behind the first its reservation limit, `hugetlb.2MB.rsvd.max`, which the line names; behind the second its
  limit), and run again. Where the start keeps its memory in files, the line goes on with the pool's free pages and
  the files that stand in it, and, where those are this state directory's own, with the reboot that frees them:
  remove none by hand. Every other `arena:` line states its failure with no act: escalate
  with it, and with a line that holds those words as well. A `registration:` line with `Capacity`
  names each cause that held: no free external memseg list (escalate) or, in IOMMU mode, a memlock limit below
  the extent (raise it to the extent and run again); where both held, run again only once a list is free as
  well. One with `Pin` on a host with no IOMMU words its cause: where that is the limit on locked memory, raise it to
  the extent and run again, and escalate with any other. Where the soak's DMA policy and the host's IOMMU and VFIO modes admit no address mode, a run and the
  acceptance mode that reach that check each end there, with no storage and no arena built and the native
  environment not started, on a line that names the policy and the posture the host showed. A run has opened
  its receipt and its `soak-store` by then, so the copy of the store behind each run is owed behind this one as
  well. On a host with no guest IOMMU and VFIO in no-IOMMU mode, started without `KESTRIKE_ALLOW_NO_IOMMU=1`,
  the line reads
  `kestrike-soak: DMA policy: DmaPolicy { allow_no_iommu: false } admits no address mode for DmaObserved { guest_iommu: Some(false), vfio_no_iommu: Some(true), movable: None }`.
  `allow_no_iommu` reads `true` where the command gives that word. `guest_iommu` says whether the kernel's IOMMU
  class lists a guest IOMMU unit and `vfio_no_iommu` whether VFIO runs in no-IOMMU mode, each `None` where the
  host gave no reading. `movable` is `None` on this line whatever the kernel's two settings are, so the line
  says nothing of the roads on which the kernel moves a huge page, neither that one stands open nor that both
  are closed: [A host whose kernel can move its huge pages](#a-host-whose-kernel-can-move-its-huge-pages) holds
  the two settings, which a host of the no-IOMMU allowlist needs closed ahead of a start with the word. A cause
  line and a remedy line follow the policy's line in the words that `kestrike-bind` prints behind `Posture`,
  with `KESTRIKE_ALLOW_NO_IOMMU=1` in the place of `--allow-no-iommu`: give that word only on a host of the
  no-IOMMU allowlist, and change the module's parameter only once every binding of the host is released.
  `kestrike-soak: registration: Mode` is the later refusal, behind a posture that passed that check: DPDK chose
  an address mode that the posture does not take, or the posture changed since the check. The same two lines
  follow it. This page gives it one act, the one its remedy line ends on, to escalate with the output: a
  posture that changed between the check and the registration changed under a standing binding, which the rule
  above forbids, so the page gives no remedy by hand there, and the remedy that the line prints for each listed
  cause is for a host ahead of its binding. The escalation goes to `{escalation_owner}`.
- A run names one CPU to the native environment, which takes a CPU below 128 alone. A start that stands on a
  higher CPU takes an allowed one below 128. Where its thread is allowed none, the line
  `kestrike-soak: environment core: this thread runs on CPU <n> and may use no CPU below 128` ends with the act:
  allow the run a CPU below 128 and one CPU more, and run again. A line `kestrike-soak: environment: <error>`,
  with no `core` behind `environment`, names no act: keep it and escalate to `{escalation_owner}`.
- An `attach shape:` line words a largest transfer of the driver's whose buffer is below the record chunk, and an
  effective queue that takes fewer commands than the selected shape's table, which holds 24 on
  `nvme`, and on `ebs` and `hdd` 16 at a largest transfer of 262,144 bytes or more and 24 at a smaller one whose
  buffer holds the record chunk; where both hold, the
  transfer's line stands. No input changes the
  shape, and each run spends a soak store attempt: stop soaking this volume, keep the line and escalate to
  `{escalation_owner}`.
- A start refused at the state directory or at its record names the path and the act.
  `kestrike-soak: cell-unstopped holds this boot's id: a process may have taken this state directory's device in this boot, and no stop of it was proven; start this state directory's owner once, whose proofs lift the mark, or reboot the host where no owner is set up here`
  is the mark of the boot, which a run and an acceptance under `KESTRIKE_ALLOW_NO_IOMMU=1` read on a host with no
  guest IOMMU ahead of the receipt: an earlier soak or owner of the directory ended with its devices not shown
  stopped, so take the rule of an abrupt end, below. On such a host both modes keep their memory in files under
  `/dev/hugepages`. A line `kestrike-soak: the start's directory under the hugepage pool /dev/hugepages: <error>`,
  or one that says that the pool is a mount of another page size or stands on another file system, refuses that
  pool ahead of the environment's start: give the pool's directory the owner and the mode that
  [RB-hold-device](RB-hold-device.md#a-start-that-the-mark-of-the-boot-refuses) states, or mount a pool of 2 MiB
  pages there. A line that opens `kestrike-soak: the native library made no file in` ends a start whose library's
  memory no file holds: it attached nothing, so keep the line and escalate to `{escalation_owner}`.
  Two lines can follow a run whose controller was shown stopped, and its result and exit status
  stand beside them. `kestrike-soak: the start's files stay in <directory>: <error>` says that the run's pages stay
  taken until the host restarts. A line that opens `kestrike-soak: cell-unstopped:` says that the mark could not be
  lifted: where the entry stands, the directory's next soak, bind and release in that boot are refused. Start the
  owner whose configuration names the state directory once: its proofs lift the mark, and its line ends
  `the next start goes on`. Restart the host only where no owner's configuration names the directory or that start
  is refused.
  `kestrike-soak: owner lock: operation would block` names none: a run, a bind, a release or an owner holds
  the directory's lock, so wait for its end and run again.
  `kestrike-soak: owner lock: No such file or directory (os error 2)` is followed by
  `kestrike-soak: cause: no directory stands at <directory>, the state directory that KESTRIKE_MAPPINGS names`,
  and `kestrike-soak: mappings: Io(Os { code: 2, kind: NotFound, message: "No such file or directory" })` by
  `kestrike-soak: cause: the state directory <directory> holds no record named mappings`. Behind either cause
  stands
  `kestrike-soak: remedy: give KESTRIKE_MAPPINGS the mappings path of the state directory that the bind of this volume was made with, the bind's --state-dir; where no bind was made with it, make the bind first: see RB-bind-volume step 1`.
  `kestrike-soak: mappings: OtherVersion { record: <n>, build: <m> }` names a record of another mappings format.
  A second line follows, which opens `kestrike-soak: remedy: the record holds mappings format <n> in its format= line`
  and ends
  `the record is <record>, and a kestrike-bind that writes format <n> and answers --version prints family=Mappings with writes=<n>-<n>, and a build from before that answer refuses --version with a usage line and exit status 2`.
  `kestrike-soak: mappings: Version` stands alone, for a record that names no one other format. With either
  line, the rule is step 3's for `Mappings(OtherVersion ...)` and `Mappings(Version)`: start no soak, bind or release
  over that directory, leave the record in place, and escalate to `{escalation_owner}` with the lines. The
  release that the remedy names is run with the build that wrote the record, by the binding's owner, and this
  runbook holds no step for it: [RB-wave](RB-wave.md) step 9 states that crossing and the hosts it withholds. The remedy of `kestrike-soak: mappings: Boot`
  names the release of a record of an earlier boot. This runbook runs that release in one place, items 3 and 4 of
  step 3's `AlreadyBound` item, behind that item's reads and under its conditions. The remedy says that a
  release is not the act where a hosted client ran on this boot, as the Entry conditions state: release
  nothing there and escalate with the output.
  `kestrike-soak: mappings: Instance` names a record of another instance, as a host made from an image of a bound
  host holds one. Its cause line names the record and its remedy line the act: give `KESTRIKE_MAPPINGS` the
  mappings path of this host's own binding, or leave the record in place and escalate with the output.
- The `attach:` line keeps its code, and behind a refusal of the attach's authority a second line names the
  state file at fault: `host.key` (the key
  that verifies the assignment), `assignment` (signed by that key for this instance, volume and attachment) or
  `authority` (this attachment's local record), or the metadata read with no answer, a refused session token
  or another instance. The soak needs the instance metadata service on, session tokens (IMDSv2) and a response
  hop limit that reaches its process.
- Behind `kestrike-soak: attach: SpdkAttachError::Identity part=instance` a second line follows,
  `kestrike-soak: attach: the function at the recorded address shows another mark than the record states, or none; keep the record as it is, release nothing by address, and compare the attachment with the record by kestrike-inspect bind-record`.
  The line is the refusal of the run's claim of the device, ahead of the run's environment, or of the attach's
  own read of the function's mark, behind the environment and ahead of its connect. Both stand ahead of the
  connect, so the run reset no controller.
  Keep the record, start no further
  run and make no release on this line's word: read the record and its devices by `kestrike-inspect bind-record`,
  whose `function:` line step 3's Expected invariant states, and escalate to `{escalation_owner}` with both
  outputs.
- Beside a gate's refusal `ForeignRegistrant` or `CommandFailed(Acquire)`, a run prints one line on standard error
  for each other registrant that the serving authority's last Report lists, whether or not it holds the
  reservation, in this form with made-up values:
  `kestrike-soak: the serving authority's last Report beside ForeignRegistrant lists another registrant: host ID 0123456789abcdeffedcba9876543210, key 0x0000000300000009`.
  The host ID is the registrant's 128-bit host identifier and the key its reservation key: keep both with the
  line and escalate to `{escalation_owner}`. No such line shows no absence: a Report that did not parse, or that
  had not come back by the run's end, prints none. The receipt holds neither value.
- The soak store's lines name the volume IDs, a regression below the watermark's mark, a record or a
  watermark that opens and has another owner or mode, a record that is a FIFO or another file that is not
  regular, a record cut short, zeroed or too long, and a store directory that is not private, each with its
  act. A line that ends at an open's own error, as for a symbolic link at a record's name or a file this user
  cannot open, carries no act: change no mode and restore nothing on it alone, and escalate with it. On a line
  `kestrike-soak: soak store: Refused(Condition)` and on a line
  `kestrike-soak: soak watermark: the record's name is taken, and the entry under it stands as it stood`, keep
  `soak-store` as it stands, start no run, and escalate to `{escalation_owner}` with the line. A line
  `kestrike-soak: soak store: <word>: <file>: <error>`, with `Unavailable`, `Unknown`, `Log` or `Refused(Unsent)` as
  its word, names the store's file whose read or write failed and the system's error: behind
  `No space left on device` give that file system room and run again, and behind any other error keep
  `soak-store` as it stands and escalate with the line. The store
  stays with the volume for its whole life: copy `soak-store` with `cp -a` behind each run, and restore only
  the last copy. Make and restore a copy with no run, bind or owner at work on the state directory, whole,
  into an absent `soak-store`. Behind each copy and each restore run `sync -f` on the directory written, and
  start no run until it exits 0. Where it exits otherwise, run it no second time on that directory, since an exit 0
  there does not show the write that was lost: set the directory aside and copy or restore the whole again, and
  escalate where that one's `sync -f` fails too. A power loss ahead of an exit 0 can leave a restored `soak-store` empty, and the
  next run takes an empty store for a first run's and counts its attempts from the start again. A run bumps its attempt counter behind its last attach, the comparison of the
  two attaches' identities where the shape changed, and the steps that ready the controller for reservation
  commands; a run refused behind its store's open and ahead of the bump can still have written the store, as a
  first run writes its records, so the copy behind every run is the last one too, but for a run that the store's label refused, whose copy the label's item below sets aside. Where the last copy is damaged, or the restored store refuses again, restore no older copy:
  bind a replacement volume into a new state directory, or escalate. A line
  `kestrike-soak: soak watermark <path>: format version <found>, this build reads versions 2 and 3; run the binary that wrote it; the log stands as it was written`
  names a watermark log whose header another build wrote. The line rests on the file's first 64 bytes
  alone, so it shows no damage in the rest of the file and rules none out. Restore
  nothing over the log and bind no replacement volume for it: run the binary that wrote the log, which reads
  it or names its damage.
- A soak run's line that begins `soak store:` or `soak watermark:` and holds
  `the file <name> stands on another mount (mount ID <m>) than its directory (mount ID <n>)`,
  `the kernel reports no mount ID for the file <name> or for its directory` or
  `the mount of the file <name> or of its directory could not be read` is a placement refusal, and so is a line
  that begins `receipt:` and ends `a mount point stands at this entry`, which the receipt's scan of the state
  directory and of `soak-store` prints for an entry that a mount covers. The soak opens
  a record and the watermark only on the mount of the store directory it holds: the first text names a file
  that a mount covers at that name, as a bind mount of another file there does, and the third also names the
  state directory or the store directory where its path led to another directory than the one the run holds.
  The two numbers in the first text are the mount IDs of the file and of its directory, in that order, and
  `/proc/self/mountinfo` names each mount by the first field of its line. Where the run was started from
  this shell, look the two up in the shell's `/proc/self/mountinfo` while the mount stands. Behind a run that a
  unit started, whose mount namespace can have ended with it, send the numbers with the line and look them up
  in no shell.
  On a placement refusal keep each file at that
  name and beneath a mount on it as it stands, restore nothing and start no further run, and escalate to
  `{escalation_owner}` with the line, the kernel release (`uname -r`) and what `findmnt` prints for that name.
- **What the run leaves on the volume.** One host and one state directory serve a volume, as the crate's
  registrant table models it. On one `io2` volume the controller read one registrant that holds type 2 behind
  six soaks that ended with exit 0, each of a build that sent no unregister; no run on a controller has shown a
  second host, a second state directory, an exit 1 or the unregister that this item states. A second start's
  Register can end the first soak.
  A run on a shared reach that ends with exit 0 leaves no registration of its own. Ahead of its volume's close
  it polls until each of its commands returned, a renewal Report among them, for at most `T_REPORT`. Behind the
  close it reads a Report, sends one Reservation Register with the action Unregister under its own key, reads a
  second Report that lists no registration of its host ID, and only then stops and detaches the controller. The
  pair is the measure: the host ID of the state directory's `authority` record and the key of its assignment. So
  a clean end also takes away the registration that an earlier run from the same state directory left, and it
  ends no registration under another host ID or another key, whatever that key's value. A run from a new state
  directory registers under a new host ID: it removes the old pair in no end, and the old pair stays until a
  clean end of a run from its own state directory removes it; where that directory is gone, the steps below
  end in an escalation. The run holds the state directory's lock from ahead of its Register until behind that
  second Report. A volume of single reach takes none of these commands.
  A run that recorded a failure ahead of the release sends no unregister: a signal that ended the run and a
  last write with no answer are such failures. A run that ended on an error ahead of its close sends none
  either. Both leave what they registered: a run that passed its gate leaves its registration holding a type-2
  reservation where no other host took it, and a run that ended `Withdrawn` can have seen another holder. A run
  whose Acquire the controller refused leaves its registration alone. An Acquire still pending at `T_PA` ends
  in the same `CommandFailed(Acquire)` with its outcome unknown, and the controller can still grant it: that
  line is no ground for a release or a new bind. The run looks for a signal once a step ahead of its close, so
  one that comes inside the close or the release changes neither.
  A failure behind the second Report leaves the registration removed, and the run says so. A receipt that
  refuses its last line ends it with exit 1 and the line
  `kestrike-soak: the receipt's last line failed behind a run that recorded no failure: a run on a shared reach had removed its registration by then`.
  A refused stop, unregistration or detach ends it with exit 2, and the error ends
  `ahead of this stop a Report showed the run's registration removed`. A drain, environment finish or arena
  release error behind that stop exits 2 with the registration removed and names itself alone.
  A park of the release or of the driver behind the second Report returns no exit status, and ahead of its
  notice the run prints
  `kestrike-soak: the soak recorded no failure ahead of this park, and a Report showed the run's registration removed`.
  A run that recorded no failure and could not show its registration removed exits 2, its receipt ends
  `"concluded": "error"`, and standard error holds one line of the release, in this form with made-up values:
  `kestrike-soak: release: the run sent its unregister, and no Report shows its registration removed: the Report behind the unregister shows reservation type 2 and this registration holding the reservation. The run registered as host ID 0123456789abcdeffedcba9876543210 under key 0x0000000100000001; RB-bind-volume, "What the run leaves on the volume", states the steps`.
  The line says what this run sent and what it read, and it is no word on what other hosts did. Where the stop
  behind the release is refused as well, the stop's error stands ahead of `release:` on that line; where the
  receipt refuses its last line as well, a second line says that the receipt is not confirmed.
  The line starts `release: the run sent no unregister:` where the run sent none: its close stopped the
  controller with a command outstanding, the Report ahead of the unregister had no answer within `T_REPORT`,
  failed or did not pass the driver's check, or that Report showed another state than this registration as the
  one holder of a reservation of type 2, a second row marked as holder and another reservation type among them.
  A close stops the controller where a command stayed out through the wait ahead of it, which ends at
  `T_REPORT` or at the soak's patience of 30 seconds, whichever is shorter. The run ends its renewal Reports
  ahead of that wait, so the renewal Report that is out then is the last one, also where it takes longer than
  `KESTRIKE_REPORT_PERIOD_US`.
  Each command of the release has a bound of its own: `T_REPORT` for the Report ahead of the unregister, `T_PA`
  for the unregister and `T_REPORT` for the Report behind it. The bound begins ahead of the command's submit. The
  run reads the host's boot clock, which also counts the time that the host sleeps, behind each poll and ahead of
  its judgment of an answer. A success that it takes past the bound, or beside a clock that gives no reading,
  counts as no answer, and the line says so. An answer of another status is told by that status, late or not.
  It starts `release: the run sent its unregister, and no Report shows its registration removed:` where the
  unregister failed or had no answer within `T_PA`, or the Report behind it failed, had no answer within
  `T_REPORT`, names a reservation type that NVMe reserves or still lists the host ID.
  The steps behind an end other than exit 0, for a volume that goes to another host or another state directory,
  start with a condition, since a further run registers on the volume and can end the service of a host that has
  begun to serve it. Start a further run only where three things are shown: the volume is still given to this
  soak; no other owner of it runs or may start; and its registrants, read first, are none or this run's pair
  alone, the host ID and the key of the line. That read is a Reservation Report and no other reservation
  command, from a host whose kernel `nvme` driver holds the volume; no program of this repository makes it.
  Where one of the three cannot be shown, start nothing and escalate to `{escalation_owner}` with the lines and
  the receipt. Where they are shown, keep the run's lines and its receipt and start one soak from the same
  state directory with a receipt path of its own, whose exit 0 shows the pair removed; where that state
  directory is gone, or the further run ends other than 0 as well, start no run from a new state directory for
  this volume and escalate to `{escalation_owner}` with the lines. This runbook holds no step that removes a
  registration of another state directory. The unregistration that the soak's teardown names in its errors is
  the DMA arena's.
- A first soak formats the volume and so destroys what it holds, and the bind checks a volume's use and not its
  contents: step 2 and the tool's count read who holds the namespace open, and step 1's read of the namespace
  is the one read of this runbook's steps that looks at what the namespace holds. The operator identifies the namespace in step 1 and reads it there, under the
  kernel's `nvme` driver and ahead of the bind, with `lsblk -f` and `blkid -p`; a read that finds no signature
  shows no empty volume. The soak holds its first format back with no byte written, and fails
  `Metadata { outcome: Unformatted }` at exit 1, in three cases: a 4,096-byte block of a root slot that is
  neither zero nor this build's reset root holds one byte value more than 64 times, or more than 24 times in
  one of its eight 512-byte sectors; a Btrfs or ZFS signature stands at its published place in the volume's
  first 262,144 bytes; or a read of one of those signature places does not complete. A line on standard error
  that begins `kestrike-soak: the first format was held back:` names the slot, the block and the count, or the
  signature or the read, and holds no byte of the volume. The counts read every block of both root slots at
  the unit in force: two blocks under a unit of 4,096 bytes and eight under a unit of 16,384. A 512-byte sector
  that is all zeros is left out of both counts: it adds nothing to the block's 64 and is not itself held to
  the 24. A failed read of a root slot
  ends `SlotUnreadable`, and a read of a signature place that stays pending past 30 seconds ends the bootstrap
  held, with the volume's readiness withheld and no byte written. A block without such a count is no proof
  that a volume is empty. These pass the three checks and are formatted: data that is compressed or encrypted,
  a short text over random bytes, data that fills whole 512-byte sectors densely and is followed by zeros, as
  a few sectors of encoded text or a boot sector of dense code with no partition table does, and data that
  leaves the root slots zero or untouched or lies behind byte 262,144, as an
  ISO 9660 image does where its first 32,768 bytes are zero. `blkid -p` may name none of them, so step 1's read
  and the operator's knowledge of the volume stay the first guard. A new volume whose unwritten bytes are
  independent and uniform is held back with a chance of about 8 in 10^16 under a unit of 4,096 bytes and 3 in
  10^15 under a unit of 16,384. The refused run wrote no byte, and on a volume of shared reach it left its
  registration holding a type-2 reservation, as every run that passed its gate and recorded a failure does:
  where the volume is
  another owner's, the controller refuses the reads and writes of that owner's hosts from then on. For that
  refusal an escalation can order a zeroing: keep the
  receipt, the volume and its binding as they stand, start no run, release, bind, zeroing or reboot for the
  volume, and escalate to `{escalation_owner}` with the failure's lines, the line that names the check and the
  receipt. A read that did not complete says nothing of the volume's bytes: a further run, which the escalation
  can order in place of a zeroing, reads the place again and formats the volume where all three checks pass.
  A zeroing that the escalation orders covers the volume's first 262,144 bytes, which hold every place
  the three checks read. A store that stopped inside
  its own first format asks for none: its next run formats again. Its pending label, in the shard record of a
  volume of single reach and in `soak-store/label` of a volume of shared reach, lets the counts of root slot A
  pass over the sectors of its own reset root, where that format can have torn; a sector of another kind in
  slot A, and every block of slot B, is counted as under no label. An owner's bring-up on a volume of shared
  reach holds no such label: its guard rests on the volume's atomic unit, under which a root slot lands whole
  or keeps its earlier bytes. Where a device breaks that unit, a slot A whose first sector landed beside a later
  sector of its first 4,096-byte block that kept bytes other than zeros is held back at the next start, with the
  alarm `first-format-held`, and takes this escalation; a tear that landed the reset root's sectors of zeros
  alone formats again.
  The cases of the refusal run on the simulated device alone.
- The soak store of a volume of shared reach keeps a label record, `soak-store/label`, with the format ID that
  store wrote: pending ahead of the format and committed at the replay. A store whose label names another
  format ID than the volume's roots, or states that it formatted nothing, fails
  `Metadata { outcome: OtherDevice }` at every run with no byte written, and a further run under it is no
  remedy. That store can be another volume's, an older copy of the store that formatted this volume, as a
  restore of the state directory's disk leaves it, or a store that ended `StaleSession` at an earlier run,
  which marks its label as one that formatted nothing. For an older copy and for a marked store, restore whole,
  into an absent `soak-store`, the copy made behind the last run that opened the volume; a copy made behind a
  refused run holds the refusal's label and is none to restore. For another store's volume, run the soak under
  the state directory whose store formatted it. Where neither can be done, or the restored store is refused
  again, bind a replacement volume into a new state directory. A run whose mark did not reach the label record
  prints `the label record could not be marked behind this refusal` with the error: start no run under that
  state directory while its `soak-store/label` reads otherwise than `none`, and escalate to
  `{escalation_owner}` with the line. A store that an earlier build made holds no label record. Its first run
  under this build adopts the volume's roots where its earlier sessions cover them, writes the label ahead of
  any device write, and names the adopted format ID on standard error and in the receipt's lifecycle line; a
  store that was refused once is refused from then on. Where two state directories were ever used on one
  volume, run the right one first under this build and move the other aside: the first to run keeps the volume.
- The soak reads a mappings file that is a regular file which root or the running user owns and no other user
  can write, and refuses any other file at exit 2, ahead of its receipt's open, its store and every device
  step. A record of another format ends the run at exit 2 with
  `kestrike-soak: mappings: OtherVersion { record: <n>, build: <m> }` and a remedy line that names step 9 of
  [RB-wave](RB-wave.md), and the record stays as it stands.
- The stop: SIGTERM asks a run to stop in order once the run has printed `owner serving until`; ahead of that
  line it can end the process where it stands. SIGINT and SIGHUP ask the same from that line on, each where the
  run was not started with it ignored, as under `nohup`: the line names each of the two that the run took, as
  `owner serving until 60s or SIGTERM, SIGINT, SIGHUP`, and the notice
  `soak: close requested by <signal> after <time>` names the first signal that asked. That order holds until the write of the receipt's `concluded`
  line has returned or that line's bound of 30 seconds has passed; the run's last lines on standard error follow it under each signal's inherited action.
  The receipt's lifecycle line is written ahead of the controller's
  stop, the unregistration and the detach. Where these succeed, a drained stop exits 1, its
  receipt's soak line reading `lifecycle: drained`. Its failure is `Interrupted`, whose act is a rerun, or the
  failure that its close met where that failure's act names a step or keeps the volume: the run then prints
  that failure's three lines, names `Interrupted` on its `replaced:` line, and the failure's act is the one to
  follow. Where one of the three fails, the run exits 2 behind the same receipt
  line, and it takes the rule of an abrupt end. Where the teardown succeeds, the receipt's last line, where the
  receipt takes it, reads
  `concluded: failed` and the run exits 1; where the stop, the unregistration or the detach is refused, the last
  line, where the receipt takes it, reads `concluded: error` and the run exits 2; a stop that is refused behind
  a failure the run recorded prints one line, the stop's error with
  `ahead of this stop the run recorded the failure` and that failure behind it, and no cause line and no act,
  and a stop that is refused behind an error of the run prints one line as well, the stop's error with
  `ahead of this stop the run ended with:` and that error behind it: each takes the rule of
  an abrupt end; a refused stop of the first controller, where a start attaches twice, writes no line, since it comes ahead of the run line; a build that writes no
  `concluded` line ends its receipt at the lifecycle
  line. A request that stands when the run comes to an attach ends the run there, with that attach not made: the
  run exits 2 behind the line `kestrike-soak: <signal>: the soak run stopped ahead of an attach`. No
  controller is attached there: ahead of the first attach the run attached none, and ahead of the second it had
  stopped and detached the first.
  SIGQUIT ends a run where it stands, and a SIGINT or a SIGHUP that the run was started with ignored does
  nothing. The run's `soak:` notices and its line
  `owner serving until` have one second each on standard error; a notice whose bound passes can be lost, and
  the receipt's lifecycle and `concluded` lines then name the close. The native log of the environment's start
  has one such second as well, behind that start, so a standard error that takes nothing holds the start, and
  the locks it has taken, for that second. A parked soak, whose stop the device did not prove, holds
  its mappings and commands and ignores SIGTERM; ahead of the park's notice it prints the failure it recorded
  with its cause, or that it recorded none, and then the park's own act. Where the run kept its device
  memory in files, on a host with no guest IOMMU under `KESTRIKE_ALLOW_NO_IOMMU=1`, the act is: start no run,
  release, bind or zeroing on the host, keep the receipt as it stands, end the process with SIGKILL, and take the
  rule of an abrupt end below. On every other host it is: send the process no signal, start no
  run, release, bind or zeroing on the host, keep the receipt as it stands, and escalate with the lines and the
  receipt. That print stands at the volume's two
  parks, where its stop stayed unproven or the quiesced volume kept its driver, at the release's two parks,
  where its command table stayed unquiesced or still owned a command, and at the driver's parks: a
  controller whose stop stays unproven or gives no proof, a refused attach that keeps its controller, a run
  that panics between its attach and its proven stop, and a
  teardown that outlasts its watchdog. At the release's parks and the driver's, a run that ended on an error
  names that error in the failure's place, and the line of the release is such an error. At the same parks, a
  run on a shared reach that recorded no failure and whose second Report lacked its registration says as well
  that a Report showed the registration removed. Behind a panic, the panic's text stands ahead of the park's notice, and that notice reads
  `kestrike: the run unwound with its controller's stop unproven; custody stays held until the host is contained`,
  or, in the device acceptance mode, which prints no failure ahead of it, and the act alone where its device memory
  stands in files,
  `kestrike: the step unwound with its controller's stop unproven; custody stays held until the host is contained`. The notice is two lines, `kestrike: <reason>; custody stays held until the host is contained`
  and `kestrike: SIGKILL, another fatal signal or a unit's stop timeout ends this custody, and none of them proves the device contained`;
  the notice is attempted again 60 seconds behind the return of each attempt.
  Where the host refuses the thread's timed wait, the thread keeps its custody and makes no later attempt
  until its park returns.
  A parked soak ignores SIGINT, SIGHUP and SIGQUIT as well, so the terminal's interrupt, hangup and quit do not
  end it. SIGKILL, another fatal signal or a unit's stop timeout ends its
  custody, and none of them proves the device contained, so no timeout fences a park. A proven stop can end in a park as well: the unregistration, the detach
  and the environment's finish run under one deadline of 30 seconds, and a teardown that passes it parks the
  process, which returns no exit status. A refused attach whose rollback left the controller attached parks
  the process as well. A next run's pass behind a stop is shown on the simulated device alone.
  An abrupt end takes step 4's rule for a killed owner: no release, no new bind, and an escalation to
  `{escalation_owner}`. A soak that ends so with commands open leaves the volume's controller enabled, and nothing
  stops those commands until a later start's connect disables it. On a host without an IOMMU they go on over the
  memory that the soak held: an open read overwrites that memory, and an open write puts its bytes on the volume.
  Device runs on one such host showed both, of a build that gave the memory back at the kill. This build takes that
  memory from files under `/dev/hugepages/kestrike-held-<device>-<inode>`, named by the numbers of the state
  directory, and the kernel gives the pages of a standing file to no other process. The mark of the boot, the entry
  `cell-unstopped` of the state directory, stands beside them and refuses the directory's next soak, bind and
  release in that boot ([RB-hold-device](RB-hold-device.md#a-start-that-the-mark-of-the-boot-refuses)). On one
  host five kills of a soak changed no page outside those files. Remove neither the files nor the mark, and start no
  other program on the host. Ask in the escalation for one start of the owner whose configuration names the state directory, whose line
  holds `the next start goes on` where its proofs lifted the mark, or, where no owner's configuration names it or
  that start is refused, for a restart of the host ahead of any other use of it. A parked soak stands under the
  same rule once its process has ended: while it lives it holds the controller's device file, so the proof of that
  start is refused.
- The verdict's reach: the device acceptance mode judges S1 and S2, and neither S3, whose line prints
  `reservations=`, nor S4, which holds no reading at attach. Its
  own attach has checked bit 0 of CTRATT, and the reservation share for two registrants. An inspection passes
  where its last line, the `device` line, reads `verdict=accepted` and the process exits 0. On `ebs`, that
  verdict can stand beside `reservations=false` or an atomic unit below 4,096 bytes (`unit=` counts logical
  blocks, so the unit's bytes are `unit=` times `sector_size=`), and an owner's attach can then still refuse at
  the reservation share for its own `N_REG`, the first Register or the layout's unit, and `verdict=accepted`
  does not judge the attach shape.

## The bind of an instance's NVMe disk

An instance's own NVMe disk is bound under kind `nvme`. Its controller reports the model
`Amazon EC2 NVMe Instance Storage` and the PCI pair `1d0f:cd01`. This section holds that bind apart from step 3,
whose command carries neither `--kind` nor `--serial`. The command, as root on `{bind_host}`:

`kestrike-bind --wc-manifest {wc_manifest} --volume {disk_name} --kind nvme --serial {disk_serial} --state-dir {bind_state_dir}`

with `--other-state-dir {other_state_dir}` for each other owner's state directory on the host.

- `--serial` takes `{disk_serial}`, the serial as the disk's controller reports it. The bind finds the controller by
  that serial among the controllers on the kernel's `nvme` driver. It refuses `identity: serial-missing kind=nvme`
  where the option is absent, and it refuses a controller whose model or PCI pair is another than the kind's, so
  the serial of an EBS volume's controller does not bind under this kind.
- `--volume` takes `{disk_name}`, a name that the operator gives the disk: `vol-` and 1 to 17 lowercase hexadecimal
  digits. A new name has exactly 14 digits. The name of a range of a disk is the disk's name and two digits behind
  it, the count of the disk's ranges and the range's index: 16 digits, where the ID of an EC2 volume has 8 or 17. The
  bind of the kind `nvme` refuses a name that reads as a range with `identity: volume-id`: 14 digits, then a count of
  2 to 8 and an index below the count. It holds no other name to a length. A disk that an earlier bind took under a
  name that reads as a range is bound under a new name of 14 digits. A disk under a name of another length is not split
  into ranges until it is bound under a new name of 14 digits. A new name changes none of the disk's bytes: the soak
  store of the old name refuses the new one, and under a new store the start finds the old roots and ends
  `other-device`, with no write to the disk. A disk whose content has to stay keeps its name. A new name goes with a
  disk whose content may go, and its root area is then zeroed ahead of the first start, as for the split in the next
  item: that ends the old volume for good, so it is no act of this step and takes the approval of two persons for that
  one disk, by its serial ([README](README.md)). The provider
  gives an instance's disk no volume ID, so the name stands for no object of the provider. The mappings record
  holds the name, and a soak names the volume of its shard record by it. A disk that several owners share is
  bound once, under the disk's name: the mappings record holds that name and no range's, and each owner's plan forms
  its range's name from it, the count and the owner's index.
- A disk that served whole and is then split has its root area zeroed first, its first 32,768 bytes, ahead of the
  first start of a range. The whole disk's roots stand there. The first range reads them in its own two root slots
  and each later range in the drive's first two, and each such start ends `other-device`. The zeroing ends the
  whole disk's volume for good, and no program of this repository makes it.
- A disk that was split before, by another count or under another name, has the first 32,768 bytes of each new range
  and of each old one zeroed ahead of the next bind: a range whose own first slots, or the disk's first two, hold an
  old root ends `format-mismatch` or `other-device` with no write. An old range that starts at no new one's place keeps
  its roots under the new split. A later split that puts a range there again finds them, and they read as valid: of
  four ranges that become two, the second and the fourth at the least. Range k of n starts at k times L, where L is the disk's bytes
  divided by n and rounded down to whole GiB (`Split::span` in `failover/identity.rs`). As root, for each k below n,
  once with the new count as n and once with each count that the disk was split by before:
  `dd if=/dev/zero of=/dev/{disk_controller}n1 bs=32768 count=1 seek=<k times L divided by 32768> oflag=direct conv=notrunc,fsync`.
  This ends the old ranges' volumes for good, so it takes the same approval of two persons for that one disk, by its
  serial. The new split takes a new state root. Each `owner.<k>` of the old root keeps an assignment that names its old
  range: a lab build's `init` refuses that assignment under the new count and leaves it in place, and no command removes
  it. Release the old root's binds, then bind the disk and each interface in the new root and name that root in the
  configuration's `state`.
- The bind compares no name across state directories. Its read of each `--other-state-dir` compares the device:
  it refuses a device at a PCI address that another directory's record holds, and where that record is of an
  earlier boot of the instance it compares the controller's serial in the address's place, so it refuses the disk
  whose serial that record holds at whatever address the disk stands now (`OtherRecord` in `bind/binder.rs`). It
  compares no volume name there and no mark of a record of format 5. Two disks
  bound under one name in two directories are told apart by their serials alone, so the operator keeps each name
  to one disk.
- The read that shows the disk is the intended one is the read of the controller's serial. Ahead of the bind,
  `cat /sys/class/nvme/{disk_controller}/serial /sys/class/nvme/{disk_controller}/model` prints the serial to
  state and the model above, for the controller `{disk_controller}` that the operator means, and
  `cat /sys/class/nvme/{disk_controller}/device/vendor /sys/class/nvme/{disk_controller}/device/device` prints
  the two halves of the pair `1d0f:cd01`, each as four hexadecimal digits behind `0x`. Behind the bind, step 3's read of the record with the name in the
  volume's place, `kestrike-inspect bind-record --state-dir {bind_state_dir} --volume {disk_name} --address <address>`,
  prints the record's lines for the name and the address given. Neither read shows what the disk holds.
- The precondition of this runbook holds for the disk as for a volume: ahead of the bind, 0 processes hold the
  disk's namespace open, and a file system mounted from the disk is such a holder. Step 1's block finds a
  controller by a volume ID and step 2's read takes step 1's names, so this section gives no read of the holders:
  an operator who cannot show 0 holders of the namespace does not bind, and escalates to `{escalation_owner}`.
- A soak of the disk needs three files in `{bind_state_dir}` beside the bind's record: `host.key`, `assignment`
  and `authority`, which `kestrike-bind --help` describes. The assignment names the instance, `{disk_name}` and
  the attachment. No shipped program writes `authority` for a disk of this kind, so the three files reach the
  directory from the deployment, and a soak without `authority` ends
  `kestrike-soak: attach: SpdkAttachError::Authority error=Record` ahead of the connect.
- A stop of the instance erases the disk. The provider states that the data of an instance store volume persists
  across a reboot of the instance and does not persist where the instance is stopped, hibernated or terminated,
  and that every block of the volume is then cryptographically erased
  ([Data persistence for Amazon EC2 instance store volumes](https://docs.aws.amazon.com/AWSEC2/latest/UserGuide/instance-store-lifetime.html),
  read on 26 December 2026). The soak store in `{bind_state_dir}` outlives such a stop and the disk's bytes do
  not. No run recorded here shows what a soak under the standing store then reads on the erased disk; the soak's
  own line names its refusal and its remedy.

## The root of a drive that several owners share

No shipped program starts several owners over one drive, so make no bind of this section on a host that serves. It
states what the binds take and leave for the day a start of that form ships.

One process of n owners, 2 to 8, takes one drive and one network interface for each owner. Its state root is
`{bind_state_dir}`: the drive's record stands in the root, and the record of owner k's interface in `owner.<k>` below
it, k from 0. Each directory has its own lock and its own record. The process lays its one mark of the boot in the
root, and a mark there bars the binds and the releases of each `owner.<k>` as it bars the root's.

The owners draw their queues' rings from one heap, so a process of several owners starts none over a driver whose stop can free a ring that a card still addresses: it ends with `a process of several owners starts none: the linked ENA driver lacks ena_start_and_stop_keep_held_queues`. An IOMMU changes nothing there, since both cards use the one map of the process. Build the binary again over a new native install, as [RB-activation](RB-activation.md) says for that line.

1. Bind the drive in the root by the command of the section above, under a name of 14 digits, with no `--eni`.
2. Bind each interface, one behind the other:
   `kestrike-bind --wc-manifest {wc_manifest} --eni <ENI of owner k> --peer <address> --owner-file <the owners' configuration> --state-dir {bind_state_dir}/owner.<k>`,
   with one `--peer` for each client of that owner and no `--volume`. Give `--other-state-dir` the root, each `owner.<k>`
   that stands by then and each other owner's directory on the host. A directory that is not made yet refuses the
   bind as one that could not be read.
3. Read each interface's record by
   `kestrike-inspect bind-record --state-dir {bind_state_dir}/owner.<k> --address <address> --eni <ENI of owner k>`,
   which takes no `--volume` over a record of an interface alone.
4. Ahead of the first start with a second owner, state the unit's stop time for the count of owners in a drop-in of
   that instance, `TimeoutStopSec=` of `kestrike-owner@<instance>.service`, above the longest road in
   [the stop of several owners](RB-hold-device.md#the-stop-of-several-owners). The unit file's own value is one
   owner's, and a stop that outlasts it is ended by a kill.

- `--owner-file` names the configuration that the drive's owners start from, by an absolute path. By it the bind judges
  the host for all of them at once, ahead of its first read of a device, and refuses at exit 1 with one line that opens
  `kestrike-bind: owners:` and names the sum asked and what the host has: memory, processors or free pages of 2 MiB,
  the native environment's own among them. It judges the processors that the shell of the command may run on. Mend
  what the line names and run the bind again; where the line names the file or its place, give the operator file's.
  A bind that passed holds no page and no processor for the later start.
- The bind reads the other records of the root itself, named or not (`bind/owners_root.rs`), and refuses with
  `Root(DriveAlone)`, `Root(FunctionAlone)`, `Root(Inside)` or, for one ENI in two owners' directories, `OtherOwner`.
  Step 3's Deviation has their act. Two binds of one root at once can each miss the other's record.
- A further client of owner k is a further `--peer`, which a bind alone records. Stop the process, release
  `owner.<k>` and bind it again with every peer. The other directories keep their records.
- **The release.** Stop the process first: its end is the end of every owner of the drive. Release each `owner.<k>`,
  then the drive. A release acts on its own directory alone: that of one interface returns it to `ena` and leaves the
  drive and the other interfaces on `vfio-pci`. The tool also takes the drive's release first. The interfaces' records
  then read as clients' records, so release those next and start no client over one.
- Behind a reboot each directory is bound again over its own record with `--earlier-boot`, the drive first. Behind it
  and ahead of the start, release each `owner.<k>` that the process does not serve, and remove any other entry of such
  a name: either one refuses the start that would lift the mark behind each later kill.
- The first start makes each range's first shard record and volume record, and a start behind one that was cut there
  makes what is missing.
- A second start of the process in one boot is not refused by name. Where the first left the mark of the boot, the
  second asks for the proof of each function. Where each proof passes it lifts the mark and ends with status 10, and
  the start behind it finds none. Where one fails it is refused with status 10 too, and the act is the reboot. Behind a
  first start that ended with every stop proven no mark stands, and the second lifts none. Where a run is to be the only
  one of its boot, start it once and reboot the host behind it.
- An owner that served from its `owner.<k>` by itself, or a client there, can leave a mark of the boot in that
  directory. The process then refuses to start and names the directory; the act is the reboot.
- Where a start's line says that files of earlier starts stay under a directory of the huge page pool and the host is
  too short of pages for the next start, a restart of the host gives them back
  ([what an ended owner leaves](RB-hold-device.md#what-an-ended-owner-leaves-in-the-pool)). Copy nothing into that
  directory and change no mode there: a lift reads from a directory's mode whether its start took a lock.
- For one owner of the process that ended on hold, see
  [RB-hold-device](RB-hold-device.md#one-owner-of-several-that-share-a-drive).

The binds, the refusals, the release of one interface and the binds behind a reboot ran over the test build's
simulated host, with one drive and up to four interfaces. No host ran them.

## An ENI that the image's network service configures

A bind takes an ENI only while the interface holds no default route of the main table, no route that lists
another table but the kernel's own entries of its addresses, and no rule that names it (`kestrike-bind --help`).
An image whose network service configures
every device of the `ena` driver writes all three for a secondary ENI, and a bind of that ENI refuses: with
`Eni(Management)` by its default routes, and behind them with `Eni(Unverifiable("routes"))` or
`Eni(Unverifiable("rules"))`. On Amazon Linux 2023 that service is the package `amazon-ec2-net-utils` with
`systemd-networkd`, and three of its files take the device:

- `/usr/lib/udev/rules.d/99-vpc-policy-routes.rules` enables and starts `policy-routes@<name>.service` at each
  `add` of a network device of the `ena` driver: at boot, at an attach, and each time a release returns the
  device from `vfio-pci` to `ena`.
- `/usr/lib/systemd/network/80-ec2.network` matches every device of that driver and sets `DHCP=yes`, so
  `systemd-networkd` takes the device's address and a default route from the subnet's lease and renews them.
- `/usr/share/amazon-ec2-net-utils/lib.sh`, which that unit runs through `setup-policy-routes`, links
  `/run/systemd/network/70-<name>.network` to `80-ec2.network` and writes drop-ins beside it: a route metric for
  the device, the routes of a table of its own and, for a secondary ENI, a rule for each of its local addresses.
  `refresh-policy-routes@<name>.timer` runs it again 30 seconds behind the unit's start and 60 seconds behind
  each run.

Entries taken away by hand come back: a renewal of the device's lease writes its default route again, and a
release returns the device by an `add`, which starts the service's unit for it again. The deployment takes a
dedicated ENI out of that service ahead of its first bind, and keeps it out, by two acts. One `.network` file in
`/etc/systemd/network/`, named to sort ahead of `70-<name>.network` and of `80-ec2.network`, as
`10-kestrike-eni.network` does, matches the ENI by its MAC (`MACAddress=` under `[Match]`, with the `mac` the
instance metadata lists for the ENI, which stays the ENI's where its device name changes) and holds
`Unmanaged=yes` under `[Link]`: `systemd-networkd` then leaves the device as a bind and a release leave it. One
file serves one ENI: a second owner's ENI written under the same name takes the first one's entry away, and at
the next boot the first one's bind refuses with `Eni(Management)`. The user `systemd-network` has to be able to
read the file (mode 0644), and `networkctl reload` makes the service read it. That command exits 0 also where
the service could not open the file, so read `networkctl list` behind it: the device reads `unmanaged`, and
`systemd-networkd` has taken away the address and every route that it had set there. Where it still reads
`configured`, the journal of `systemd-networkd` says why, and the second act waits.

And the udev rule's `policy-routes@<name>.service`, with its timer, is kept off that device by a mask of the
device's three units behind that reading:
`systemctl mask --now policy-routes@<name>.service refresh-policy-routes@<name>.timer refresh-policy-routes@<name>.service`.
`--now` stops them, and a mask alone leaves them at work. Behind it
`systemctl show --property LoadState --property ActiveState` of each of the three reads `masked` and `inactive`,
and `ip route show table all` and `ip rule show`, with `ip -6` as well, each read whole, show no entry of the
three classes: an `unmanaged` device can still hold a rule that the units had written, and the deployment takes
such an entry away ahead of the first bind, which refuses it. At each `add` of the device, a release's among
them, the rule's own start then fails, and the journal holds a line of the udev worker that says so. The mask
goes by the device's name and does not hold a device that returns under another one. One run on one host played
both acts ([What has been run](#what-has-been-run)).

The deployment then sets what the service set: the device's one address, which is the `local-ipv4s` address the
instance metadata names for the ENI, under a `metric` of its own (`kestrike-bind --help`), with its routes to
the peers. For peers inside the ENI's subnet the kernel's own route of that address is the route to them. A
release sets the recorded address, its metric, the MTU and the link's state again. A reboot leaves a device that
is out of the service down, with no address and with the driver's own MTU: each boot sets the link up, its MTU
and the address, ahead of the bind. The service's alternative names of the link, `eni-<id>` and
`device-number-<n>`, are gone behind a release and behind a reboot, so a unit that sets the device up finds it
by the ENI's MAC and by neither name. A bind of a device that does not hold that address refuses with
`Eni(Attribute("local-ipv4s"))`. None of these acts is an act of step 3: an operator who meets one of the
refusals escalates, as step 3's Deviation states.

On a host whose network service still configures an ENI that a release gives back, two releases stand apart: start
the next release of an ENI no sooner than 5 seconds behind the moment at which `ip -4 -br addr show dev <name>`
shows the address of the one given back. In each return that was watched the service took the address with its
routes, gave them up and took them again, twice within a few seconds and the last time under another metric. A
release reads the routes of the whole host and wants two reads that agree and hold every route of the reads before
them. One that reads in that time can refuse with `network failed: no two runs of the settled listing run ...`, and
its own ENI then stands on `ena` with its record kept. The wait is no bound of the service: a release that still
refuses so runs again 5 seconds later. An ENI that the service leaves alone has no such time.

## A host whose kernel can move its huge pages

With no guest IOMMU a device keeps the physical address that the start read of a huge page once. A running
owner, `kestrike-client` or `kestrike-soak` pins each such page, and the kernel ends every pin where the process
ends. A killed owner's pages are held at their frames by the two settings below alone, which is why the settings
stay on a host whose owners pin. The kernel moves an unpinned huge page by itself on two roads:

- **Contiguous memory (CMA).** A kernel driver that asks for more than one page of device memory can be given them
  from such an area, and the kernel first moves what stands there. On a host with two memory nodes, a change of a network
  card's rings moved two huge pages of a running pool. An image of Amazon Linux 2023 for aarch64 with kernel
  6.12 has two such areas on a host with a memory node 1: the kernel's default one, and the one that `numa_cma=1:64M`
  on its kernel's command line makes on that node. `CmaTotal` counts both.
- **Soft offline.** The firmware reports a page with many corrected memory errors, and
  `vm.enable_soft_offline` is 1, its default.

Behind such a move the device can read and write memory of another owner. So the start of an owner, of
`kestrike-client` and of `kestrike-soak` refuses such a host, ahead of every device. Where the start's policy
allows a host with no IOMMU, the line of the refusal holds `no IOMMU pins a huge page here`, what stood and the
act. A start of `kestrike-soak` under that policy over a state directory in which the mark of the boot holds the
running boot's ID ends ahead of that line, on the line of the mark, which
[The soak's inputs, refusals and verdict](#the-soaks-inputs-refusals-and-verdict) gives: the soak looks at the
mark where its first reading of the posture shows no guest IOMMU and VFIO in no-IOMMU mode. Where its policy forbids
such a host, the start is refused for its policy, and that refusal names no road and no act that closes one,
whatever the two settings are. A host with a guest IOMMU needs none of this.

A line that says `CmaTotal of /proc/meminfo` or `vm.enable_soft_offline` `gives no reading` shows no open road. The
start did not read the kernel's own file, and the line names the cause: a mount stands over `/proc/meminfo` or over
a file of `/proc/sys/vm`, as a container that lays a file of its own there makes, or the text is malformed, or the
read failed. No item of the act below lifts that refusal, and `cma=0` with a boot does not. Lift the cause that the
line names, and start the process where the kernel's own file reads. Take the act below for the readings that show
an open road: a count behind `CmaTotal:`, `vm.enable_soft_offline = 1`, and a kernel that has no such switch.

Run the second block of [step 1](#step-1-read-the-volumes-type-and-name-the-controller-and-the-namespace) on each host
with no guest IOMMU ahead of the install of a build that asks: an upgrade makes no bind and reads neither setting, and
behind it each start on a host with an open road is refused until the act below is done. A host whose block prints both
readings as its Expected invariant states them has no open road and needs no act. A kernel with neither file of
`/proc/sys/vm` is such a one: it offlines no page, and it has no switch to write.

A start of an owner or of `kestrike-client` on such a host is refused as well where its program was linked over a
native install without the patch `0011-eal-hold-each-page-ahead-of-its-frame-read.patch`: its line holds
`step: Library, code: 38`. No setting and no boot lifts that refusal. Make the native install again with
`crates/spdk-sys/native/install.sh build`, build the program over it, and install that build.

The act for a host that already stands is one, and it ends with a boot. Where `CmaTotal` reads 0 or has no line, and the
switch exists, item 1 is the whole act: behind it, stop and start each process of this cache on the host. A running owner is no reason to skip the
boot: such an owner is of a build that did not ask, or a setting changed behind its start, and its pages can move
while it serves.

1. As root, keep the switch across boots, with the file and its directory on the disk, and set it now:
   `f=/etc/sysctl.d/90-kestrike-huge-pages.conf; printf 'vm.enable_soft_offline = 0\n' > "$f" && sync "$f" /etc/sysctl.d && sysctl -w vm.enable_soft_offline=0`.
   Then `grep -ls enable_soft_offline /etc/sysctl.conf /etc/sysctl.d/*.conf /run/sysctl.d/*.conf /usr/lib/sysctl.d/*.conf`
   names this file alone. Where it names another as well, a boot can take that one's value: give that file's line the
   value 0 too, or take the line out.
   Where `/proc/sys/vm/enable_soft_offline` is absent beside a `memory_failure_recovery` that reads, the kernel
   offlines such pages and has no switch: Linux 6.11 is the first release with one. Boot a kernel that has it in
   item 4.
2. By the distribution's own tool for the kernel's command line, take `numa_cma=` off it and add `cma=0`, for the
   kernel the host boots next and for each kernel installed later. `cma=0` alone removes the default area and leaves
   the one that `numa_cma=` makes. `cma_pernuma=` and `hugetlb_cma=` make areas as well: take each off that stands.
3. Stop each owner, client and soak of the host by a stop that proves its controllers quiet: its own stop, behind
   which the process exits and prints no line that it keeps its custody. An owner's shards leave the host first, by
   [RB-handoff](RB-handoff.md). A shard of single reach has no standby, and RB-handoff sends it to an escalation:
   the shard stays with its owner, which keeps running, until `{escalation_owner}` accepts on record that the shard
   is without service across the boot. Stop that owner behind that record and no earlier. A process that a signal
   killed, or that keeps its custody, has proven no stop: escalate to `{escalation_owner}` ahead of the boot.
4. Boot the host: a reboot of the instance, which keeps the host's local disks and its attachments. A stop and a
   start of the instance is another act, and so are its termination and its replacement: each loses the bytes of
   a disk that leaves with its instance, as the disk of a shard of reach `Reach::Instance` does
   ([RB-hold-device, step M1](RB-hold-device.md#step-m1-read-the-refused-start-and-ask-for-the-reboot) has the
   words for the request).
5. Run the second block of [step 1](#step-1-read-the-volumes-type-and-name-the-controller-and-the-namespace) again.
   Its Expected invariant states both readings. Where `CmaTotal` still counts above 0, `cat /proc/cmdline` shows
   whether the host booted with the changed command line; where it did, another argument or the platform made the
   area: keep the host out of service and escalate to `{escalation_owner}` with both outputs. Where the block prints
   both readings as its Expected invariant states them and a start still refuses with `gives no reading`, that
   start reads another file than this shell does, under a mount of its own: no further boot lifts that. Read the
   cause in the start's line, and start the process where the kernel's own file reads.

The boot ends each bind of the host, so a bind behind it is made again, by step 3 or by the unit of
[The bind at boot](#the-bind-at-boot).

These settings close the two roads that the kernel takes by itself. Root moves a huge page as well: by memory taken
offline, by a change of the memory nodes of a service's control group, as a unit's `AllowedMemoryNodes` makes, and by
`move_pages`. Make none of these on a host with no guest IOMMU while a process of this cache runs there.

## The bind at boot

A stop and a start of an owner inside a boot keep the bind: no bind is made again for them.
A reboot returns each bound device to its kernel driver and keeps the record in a state directory that it
keeps. The unit `crates/kestrike/kestrike-bind.service` binds those devices again at each boot, by one run of
`kestrike-bind --earlier-boot` with the options of the bind. That run binds only over the record of an earlier
boot of this instance that names the devices of its command (`Binder::bind_earlier` in `bind/binder.rs`), for
each kind, `ebs`, `nvme` and `hdd`, and with the ENI where the record names one and the host gives the ENI the
network state a bind takes (the install's item 3). One unit serves one state directory, `{bind_state_dir}`:
the devices of another owner's directory on `{bind_host}` stay an operator's bind behind each boot, by steps
1 and 2 and the bind over the record that the item on `AlreadyBound` in [step 3](#step-3-bind)'s Deviation
states.
The run makes every check of a bind, and it finds each device by its identity, as every bind does: a
controller that came back at another address than the record's binds. The bind's
consult of another owner's record (`--other-state-dir`) reads a record of an earlier boot by the serial and
the ENI ID that it names, and a record of the running boot by its addresses (`Binder::check_unrecorded` in
`bind/binder.rs`). So a controller that came back at an address which another owner's record of an earlier
boot names for another device binds, and two owners whose volumes took each other's address behind a stop
with a start both bind. A device whose serial or ENI ID such a record names is refused with
`OtherOwner` wherever it stands (What each end means).
The record stands until the bind's own record takes its name, and each record write of the run replaces the
entry at the record's name by one rename, so the directory holds a record at every moment of a run. A run that
refuses with its devices on their kernel drivers leaves a record of the earlier boot for the next run: the
record it read, or one it wrote in the place of its own, with the earlier boot's ID and the devices at the
addresses it resolved. Three ends leave a record of this boot, which each later start of the boot refuses: a
run that ended `Unrestored`, a run that was killed behind its record, and a run whose write of the earlier
boot's record failed ahead of that write's rename and behind the bind's own record, which prints
`mappings failed` with that failure and the bind's refusal. Where that write failed behind its rename, the
earlier boot's record stands at the name beside the same line. Where the bind's own record and the write
that puts the earlier one back both failed ahead of
their rename, the earlier boot's record still stands, and the next start binds over it.

The unit makes no read of step 2: at a boot no person reads the holders, and the tool's check and its count are
the only guard, with the limits that What the code does states. So the unit rests on the host's order. Each unit
of `{namespace_units}`, the units of `{bind_host}` that start the owner of `{bind_state_dir}`, a hosted client,
whatever its state directory, or another process that opens the namespace of `{volume_id}`, names this unit in
`Requisite=` and in `After=`, and none of them takes a start ahead of a run that exited 0. No other unit that
uses the devices of another state directory names it. On systemd 252 one job passes that order (What has been
run): a restart of a unit
of `{namespace_units}` that is active, queued while a run of this unit is in progress, starts that unit again
where the run ends with exit 2 while the unit is still stopping. It needs a unit of the list that is active
while this unit runs, as one that was started ahead of the install or with its dependencies ignored.
On systemd 252 such a unit is also stopped by this unit's own restarts: the restart that the service manager
makes behind a
run that exited 75 stops each unit that names this one in `Requisite=` and is active then, and that unit's
start then fails until a run exits 0 (What has been run). So no start of this unit is made, by hand either,
while a unit of the list runs that is to keep running.

These stay an operator's acts: the first bind of a state directory and a bind behind a release (step 3), every
release (step 3's Rollback), a bind behind the unit's last refused start, a bind of a disk whose serial
changed, and each start of the unit by hand. In a boot whose bind an operator made, this unit made no run that
exited 0: it reads `inactive` or `failed`, a run of it refuses the record of this boot, and no unit of
`{namespace_units}` takes a start or a restart until a boot whose run exits 0. A unit of the list that runs
keeps running; a restart stops it, and its start then fails on `Requisite=`. The two ways out are a planned
reboot, behind which the unit binds over the record, and the removal below, which takes the lines out.

When another owner's state directory on `{bind_host}` is added, moved or taken away, change
`KESTRIKE_BIND_OPTIONS` of `/etc/kestrike/bind.env`, and each `RequiresMountsFor=` of the drop-in that names it,
in the same act, once the new directory stands and ahead
of the next reboot. A name that is left behind refuses each run of the unit at exit 1, with no second start:
`Mappings(Io(..))` of kind `NotFound` for a directory that is gone, and `Mappings(OtherVersion { .. })` for
one whose record is of another format. A name that is left out lets a run bind beside a record that its
consult does not read. The directory of an owner who left `{bind_host}` for good is taken away once a
release has removed its record, or in a later boot than the one its record names, where each device that the
record names is back on its kernel driver or gone. Where a soak ran in it, copy its `soak-store` first, as The
soak's inputs, refusals and verdict states: the store goes with the volume. Its name leaves the operator file in
the same act,
and with it each bind and each release that is typed by hand: a release that names a directory which is
gone refuses with `Mappings(Io(..))` of kind `NotFound` and keeps its own record, with its devices as they
stood. Once no other owner's directory stands on `{bind_host}`, the fourth condition holds no client back, and
each that is to start at a boot takes item 4's three lines and its enablement.

A planned leaving follows the order in the Action of
[RB-retirement step 7](RB-retirement.md#step-7-detach-a-stray-attachment-that-no-entry-binds), which begins with
this unit. Where the owner whom this unit serves leaves `{bind_host}`, his volume to be detached for good or
bound on another host, take the unit off (Taking the unit off) ahead of his release and of the detach; where he
has left already, take it off in the boot in which that is found. Left as it was, it ends `failed` at each later
boot behind the release or the detach, and no hosted client of the host takes a start, by itself or by hand; at
a boot ahead of both it binds the volume here again and starts his owner.

Where another owner stays, pass the unit to him instead, at the same place of that order and ahead of the next
reboot, by neither the removal nor
the install, and only where the unit reads `active`, `failed` or `inactive` with no job listed, as for the
removal. First `{oncall}` answers the five conditions of the install anew for his directory and his volume, his
directory stands on storage that a reboot keeps, and item 3 holds for his mounts, his manifest and his ENI;
where one of these is answered no, take the unit off instead. Then write the seven lines of
`/etc/kestrike/bind.env` for his bind and hold them against his record as the install's item 2 does (over a
record of an earlier boot the read ends `record: of another boot: no read of a device`, and the volume and the
ENI of its `record:` line are what is compared), write item 4's lines into the units that start his owner and
run `systemctl reenable` for each that is to start at a boot,
take the lines out of the units of the one who left and run `systemctl disable` for each of those, take out of
the drop-in each `Wants=` of a unit of the one who left and, once that directory is taken away, each
`RequiresMountsFor=` that names a directory of his, name the unit in his `{lock_units}`, and run
`systemctl daemon-reload`;
`systemctl show kestrike-bind.service -p Wants` then names no unit of the one who left. Where the unit reads
otherwise than `active` in this boot and his bind stands, write the lines into his units as the last act ahead
of a planned reboot:
from then on a unit of his that stops takes no start until a boot whose run exits 0. Each hosted client keeps
its lines and its enablement, which the removal would take and the install's item 4 would not give back: it
enables a unit only where it was enabled ahead of the change. The unit's state of this boot stays what its last
run made it, as `active` or
`failed` with that run in the journal, where the read-back expects `inactive` and no run for the boot of an
install. Start the unit in no way in a boot in which his bind stands, since it refuses the record of this boot.
Where the unit reads `failed` or `inactive` at a boot that followed the leaving and his record is of an earlier
boot, bind him
by a start of the unit by hand (A start by hand): a bind by step 3 there keeps each hosted client from a start
until the next boot.

The reads and the acts of this section that go through step 1, step 2 and step 3 serve a unit of kind `ebs`
alone: step 1's first block looks up the serial of the volume ID, step 2's Precondition asks for `io2`, and
step 3's command carries neither `--kind` nor `--serial`. For a unit of kind `nvme` or `hdd`, use none of
them. Where the unit of such a kind ends `failed`, start it in no way and escalate to `{escalation_owner}`
with the journal, the file and the record.

**The conditions of the install.** `{oncall}` answers each of the five ahead of the install's item 5 and keeps
each answer with its reason in `{evidence_store}`. Where one of them is answered no, or cannot be answered,
leave the unit disabled and bind by hand behind each reboot, by steps 1 and 2 and the bind over the record
that the item on `AlreadyBound` in step 3's Deviation states. Where that answer comes behind
the install's item 4, take that item's lines out of each unit of `{namespace_units}` again, return each unit to
the enablement the install recorded and run `systemctl daemon-reload`: a unit that names a disabled unit in
`Requisite=` takes no start.

1. From the start of each boot until `systemctl show kestrike-bind.service -p ActiveState` prints
   `ActiveState=active`, nothing outside the units of the install's item 4 opens the volume's namespace, a
   partition of it, or the character device of its controller or of its namespace: no foreground run, no timer,
   no job of a scheduler and no unit that item 4 leaves out, through the pauses between the unit's starts as
   well. The unit makes no read of step 2, and this condition stands in that read's place. For itself the tool
   has its check, which it makes up to four times for each of a bind's two checks where a reading has no
   answer, and its count (What the code does). All three miss a process that opens the namespace behind the
   count's last open, and a process that holds a character device of the controller or of the namespace where
   the check's readings do not show it. The count finds a holder whose open file stands in a mapping alone,
   which the check does not read, and the run refuses; the count's set of the block size can still drop a store
   that this holder makes meanwhile (What the count costs a holder), at each start that reaches the count. The
   unit starts again behind exit 75 alone of the tool's exit statuses, the status for a refusal that the same
   command may pass later (`kestrike-bind --help` holds the table). A run that the service manager killed at
   its time bound, and a start that ended at a status outside the tool's table, as `status=203/EXEC`, take a
   restart as well. A refusal for such a holder exits 1, and the unit makes no further start behind it. Behind runs
   that exit 75 four starts is the bound
   until a `systemctl daemon-reload` or a `systemctl reset-failed` of that boot, behind which up to four more
   starts follow.
   No hosted client starts in that time either, as a unit outside item 4, in the foreground or inside a service
   that hosts it through the library, whatever its state directory: the Entry conditions make a bind only where
   no hosted client ran on the boot, and no run of the unit reads one. The answer is yes only where the host's
   order keeps each such start behind this unit's `active`, through the pauses between its starts.
2. Every directory on the path of the unit, the tool, `/etc/kestrike/bind.env`, the drop-in and `{wc_manifest}`
   is root's and writable by root alone, as each of those files is. The service manager reads the unit, the
   drop-in and the environment file as root ahead of the tool's first instruction, and the tool checks the
   paths of its manifest and of its state directory alone. Read them with one command:

   ```sh
   LC_ALL=C namei -l /usr/local/lib/systemd/system/kestrike-bind.service /usr/local/bin/kestrike-bind /etc/kestrike/bind.env /etc/systemd/system/kestrike-bind.service.d/order.conf {wc_manifest}
   ```

   It prints one line for each name on each path, with its mode, its owner and its group, and follows each
   link. The answer is yes where every line names `root` as the owner and holds no `w` in the group's place or
   in the others' place, the line of a link apart, whose mode begins with `l`. On a host that needs no drop-in,
   leave its path out of the command. Where a directory is another user's, or group or others can write it,
   change nothing of it under this runbook: its owner rules, and the answer is no until then.
   An overlay, a served file system and a FUSE daemon can report any owner and mode, so the answer also takes the
   type of the file system of `/` and of each name on the same paths, by the walk of step 2's type read:

   ```sh
   for p in /usr/local/lib/systemd/system/kestrike-bind.service /usr/local/bin/kestrike-bind /etc/kestrike/bind.env /etc/systemd/system/kestrike-bind.service.d/order.conf {wc_manifest}; do rest=$p; cur=; n=0; case $rest in /*) LC_ALL=C stat -f -c '%t %n' -- / ;; *) echo "path: not absolute"; rest= ;; esac; while [ -n "$rest" ]; do c=${rest%%/*}; if [ "$c" = "$rest" ]; then rest=; else rest=${rest#*/}; fi; case $c in ''|.) continue ;; esac; q=$cur/$c; LC_ALL=C stat -f -c '%t %n' -- "$q" 2>&1; if [ -L "$q" ]; then n=$((n + 1)); if [ "$n" -gt 40 ]; then echo "links: more than 40"; break; fi; if ! t=$(readlink -- "$q"; s=$?; echo .; exit $s); then echo "link: unread: $q"; break; fi; t=${t%.}; t=${t%?}; case $t in /*) cur= ;; esac; rest=$t${rest:+/$rest}; else cur=$q; fi; done; done
   ```

   The answer is yes only where every line it prints opens with a type of step 2's list and a blank:
   `1021994`, `ef53`, `58465342`, `9123683e`, `f2f52010` or `ca451a4e`.
3. While the unit is enabled, the deployment holds the type and the Multi-Attach setting of `{volume_id}` fixed
   at the values that step 1's read printed for the record's bind, and it disables the unit ahead of a change of
   either. Step 1 reads both at the provider ahead of each bind by hand, and no run of the unit reads the
   provider: a volume whose type or setting changed binds at the next boot as before. A deployment that cannot
   state this leaves the unit disabled. An instance storage disk has neither, and the answer for it is yes.
4. Where `{bind_host}` holds another owner's state directory, no hosted client starts by itself. Each unit of
   `{namespace_units}` that starts one takes the two `[Unit]` lines of the install's item 4 alone, stays
   disabled, and is started by hand once the last owner's bind of the boot has passed its read-back. A hosted
   client that starts behind this unit's bind stands in the journal of the boot, and the Entry conditions
   then allow no bind by hand in that boot: the other owner stays unbound, also where the client is its own.
   The answer is yes where no other owner's directory stands on `{bind_host}`, or where each such unit is
   disabled.
5. While the unit is enabled, the deployment holds the instance type of `{bind_host}` fixed, and it disables
   the unit ahead of a change of the type. Behind a change, and ahead of a bind on the new type, a person
   reads the PCI pair of the volume's controller (the Entry conditions' read), what `/sys/class/iommu` lists
   beside the module option (step 1's second block), the free huge pages, the number of processors, whether
   `/dev/vmclock0` stands, and the roles and the disks that the zone's directory file states for the host. A
   deployment that cannot state this leaves the unit disabled. Each answer is held against the one kept for the
   former type: ahead of the install's item 5 `{oncall}` makes the same six reads and keeps what each prints in
   `{evidence_store}` with this condition's answer. The pair reads `1d0f:8061`, the second block prints what
   step 1's Expected invariant states, and
   where another answer differs, bind nothing and escalate to `{escalation_owner}` with the reads. For a unit of
   kind `nvme` or `hdd` no read of steps 1 to 3 serves: a change of the type goes to that escalation. The unit is
   enabled again by the install's item 5.

**The install.** As root on `{bind_host}`, under `{oncall}`, on a host whose state directory stands on storage
that a reboot keeps, outside `/run` and `/var/run`, and holds the record of a bind that an operator made, by
step 3 for a volume of kind `ebs`. Make the install where no unit of `{namespace_units}` is due a start or a
restart ahead of the next planned reboot: from item 4 until a boot whose run exits 0, a unit of the list that
is stopped stays down.

1. Copy the unit, as the commit that `kestrike-bind` was built from holds it, to
   `/usr/local/lib/systemd/system/kestrike-bind.service`, and the tool to `/usr/local/bin/kestrike-bind`, each
   as a file root owns and alone can write. Where the host lacks that unit directory, make it as root's with
   mode 0755. That directory stands on the root file system:
   `findmnt -no TARGET --target /usr/local/lib/systemd/system` prints `/`. Where the boot's own transaction
   mounts it, as a `/usr/local` of its own from `/etc/fstab`, the service manager finds no file when it forms
   the target and drops the want, with no run and no restart, so the unit is not installed there. The unit's
   name under `/etc/systemd/system` stays free, where `systemctl mask` sets its link
   ([RB-wave](RB-wave.md) step 9). The unit starts a process that takes the owner lock of
   `{bind_state_dir}`, so it is a unit of `{lock_units}`: name it in that list of the operator file. That
   step sets a mask where each unit of the list reads `inactive`, or `failed` beside `MainPID=0`; this
   unit reads `active` behind a run that exited 0, with `SubState=exited` and `MainPID=0`, which that read does
   not admit, so on such a boot that step ends in its escalation. A kept staging entry of `{bind_state_dir}`,
   which a line `owner lock: kept the staging entry` of a run's journal names, takes no mask and no stop of
   this unit: the item on a kept staging entry in step 3's Deviation moves it with
   `kestrike-bind --move-kept --state-dir {bind_state_dir}`, which takes the directory's owner lock, whatever
   this unit reads.
2. Write `/etc/kestrike/bind.env`, as a file root owns and alone can write, with these seven lines, each value
   as that bind gave it:

   ```text
   KESTRIKE_BIND_STATE_DIR={bind_state_dir}
   KESTRIKE_BIND_WC_MANIFEST={wc_manifest}
   KESTRIKE_BIND_VOLUME={volume_id}
   KESTRIKE_BIND_KIND=ebs
   KESTRIKE_BIND_SERIAL=
   KESTRIKE_BIND_ENI=
   KESTRIKE_BIND_OPTIONS=
   ```

   `KESTRIKE_BIND_KIND` reads `ebs`, `nvme` or `hdd`. `KESTRIKE_BIND_SERIAL` stays empty for a volume whose
   controller reports the volume ID as its serial, and reads `--serial <text>` for an instance storage disk.
   `KESTRIKE_BIND_ENI` stays empty for a bind of the volume alone, and reads `--eni <id> --peer <ipv4>`, with one
   `--peer` for each peer, where the bind takes the ENI. `KESTRIKE_BIND_OPTIONS` holds
   `--other-state-dir <dir>` for each other owner's state directory, and `--allow-no-iommu` where that bind's
   command carried it. A line of the first four that is absent, or whose value is empty, ends each run with
   exit 2; an empty value of the last three gives the command no word. Write all seven lines: for a name
   that the file lacks, the command takes the value that the service manager's own environment holds for
   it, where `systemctl show-environment` prints one (What has been run). Write each path of the file as an
   absolute path, each `--other-state-dir` among them: the service manager starts the tool in `/`, the tool
   takes a relative path from its working directory, and a relative `--other-state-dir` would name another
   directory than it named in the shell of the bind by hand. The tool refuses such a one with exit 2.

   Each line also reaches the tool as one string of its environment, the name, `=` and the value, and on a host
   of 4,096-byte pages the kernel takes no such string above 131,072 bytes with its end byte: a longer line ends
   each start with `status=203/EXEC` and `Argument list too long`, ahead of the tool (What has been run). For
   `KESTRIKE_BIND_ENI` that leaves the value 131,053 bytes, which hold `--eni <id>` and 5,696 peers at the
   longest spelling of an address, 23 bytes each with the blank ahead of `--peer`. A longer list of peers has no
   line in this file, and its bind stays an operator's behind each reboot.

   The service manager rewrites a value twice. As it reads the file, it takes a pair of quotes around a value
   out and reads a backslash as an escape, so of two backslashes one is left. As it builds the command, it
   hands the tool each of the first four values as one word, with its spaces, and splits the other three at
   white space: there a quote joins the words up to the next quote and is taken out, and a backslash is taken
   out as well. So write no `"`, no `'` and no backslash into a value, no space into a path of
   `KESTRIKE_BIND_OPTIONS`, and no comment behind a value,
   whose words the tool is handed. A serial or a path that holds one of them has no line in this file, and its
   bind stays an operator's behind each reboot. On systemd 252 the value `--serial AB"CD` reached the program
   as the words `--serial` and `ABCD`, and `--other-state-dir /var/lib/kestrike/it's --allow-no-iommu` as
   `--other-state-dir` and the one word `/var/lib/kestrike/its --allow-no-iommu` (What has been run).

   Then hold the file against the record, with each value taken from the file itself.
   `kestrike-inspect bind-record --state-dir <its KESTRIKE_BIND_STATE_DIR> --volume <its KESTRIKE_BIND_VOLUME> --address <address>`,
   with the controller's address from the bind's `bound` line and with `--eni <id>` where `KESTRIKE_BIND_ENI`
   holds one, prints the lines of step 3's Expected invariant. As root,
   `grep -e '^nvme.kind=' -e '^nvme.serial=' -e '^eni.id=' <its KESTRIKE_BIND_STATE_DIR>/mappings` prints the
   record's kind, serial and ENI: the kind is the file's `KESTRIKE_BIND_KIND`; the serial is the file's
   `--serial`, or, where `KESTRIKE_BIND_SERIAL` is empty, the volume ID without its hyphen; and the ENI is the
   file's `--eni`, with no `eni.id=` line where `KESTRIKE_BIND_ENI` is empty. `KESTRIKE_BIND_WC_MANIFEST` and
   `KESTRIKE_BIND_OPTIONS` hold the manifest of that bind's command and its `--allow-no-iommu`, and
   `--other-state-dir` for each other owner's state directory that the operator file names now. Where a value differs,
   correct the file ahead of item 5: a slip shows at the next boot alone, as a refusal or as exit 2.
3. The unit starts behind the mounts of `/var/lib/kestrike` and `/etc/kestrike` (`RequiresMountsFor=`), behind
   `systemd-modules-load.service` and behind `network-online.target`. Where `{bind_state_dir}`, `{wc_manifest}`,
   an approved module file or a directory that `KESTRIKE_BIND_OPTIONS` names as `--other-state-dir` stands
   under another mount, name its directory in a drop-in,
   `/etc/systemd/system/kestrike-bind.service.d/order.conf`, as `RequiresMountsFor=<directory>` under `[Unit]`:
   a run that meets another owner's directory ahead of its mount refuses, or reads the empty mount point and
   misses that owner's record.
   Where a unit of the deployment loads the approved VFIO modules, name that unit as `After=<unit>` in the same
   drop-in. The unit's `TimeoutStartSec=1800` is a chosen value, with no timed bind behind it. `{bind_wait}`
   is the point at which a bind by hand is escalated with its process left as it is (step 3's Timeout), and
   this bound ends a run by a kill, so `{bind_wait}` is the bound's floor and not its size. Have `{oncall}`
   set `TimeoutStartSec=` under `[Service]` in the same drop-in to the longest time that a run on
   `{bind_host}` is left to wait in its readings and for the route-step lock before a kill is the better
   end, at `{bind_wait}` or more, and keep the value with its reason in `{evidence_store}`,
   since a run that is killed behind its record leaves a record of this
   boot, which each later start refuses, as does a run that passes the bound and exits 0 inside the 90 seconds
   of `TimeoutStopSec=`: the unit then reads `Result=timeout` and starts again over the record of that bind
   (What has been run). The start limit needs no change with it: its interval has no end.
   Where the record names an ENI, install the unit only on a host whose configuration, at each boot and ahead
   of this unit, gives the ENI its address and writes no main-table default route, no route of another table
   and no rule that names it: a bind takes the ENI only while none of the three classes holds an entry
   (`kestrike-bind --help`), `network-online.target` shows neither, and the section on an ENI that the image's
   network service configures states what keeps that service from writing them again. Where a unit of the
   deployment configures the ENI, name it as `After=<unit>` in the same drop-in. A bind of the volume alone
   needs no state of an ENI.
4. In each unit of `{namespace_units}` write `Requisite=kestrike-bind.service` and `After=kestrike-bind.service`
   under `[Unit]` and
   `WantedBy=kestrike-bind.service` under `[Install]`, and enable that unit, where it was enabled ahead of the
   change and the fourth condition leaves it so. It then starts only behind a run of this unit that exited 0, and each start of this unit queues its
   start again. A unit that was not enabled takes the two `[Unit]` lines alone and stays disabled: they order
   and gate its start, and no line of the install starts it at a boot. Where another unit's dependency starts
   such a unit at a boot, as a target that pulls in a `static` unit, that start fails at a first run of this
   unit that refuses, no later start of this unit queues it again, and the unit stays `inactive` behind a run
   that binds, with no report of item 6 (What has been run). For such a unit write `Wants=<unit>` under
   `[Unit]` in the drop-in of item 3, which queues its start at each start of this unit as the `WantedBy=`
   line does. A unit that names this one in
   `Requires=` beside that `WantedBy=` takes two of this unit's four starts at each of them on systemd 252 (What
   has been run), so write `Requisite=`. Keep the list, its count, each unit file as changed and each unit's
   enablement ahead of the change in `{evidence_store}`; a unit that later comes to open the namespace joins
   the list by the same lines.
5. Where each condition of the install is answered yes: run `systemctl daemon-reload`, then
   `systemd-analyze verify /usr/local/lib/systemd/system/kestrike-bind.service`, which prints no line that names
   `kestrike-bind.service`, then `sync -f <path>` for each file that item 4 changed, each of which has to exit 0
   (a `sync` without a path ends with 0 also where a write failed), then `systemctl enable kestrike-bind.service`.
   This puts the lines of item 4 on their disks first: a power cut behind an enablement alone can keep the unit's
   link and lose those lines, and at the next boot a consumer then starts beside the bind. Start the unit in no
   way in the boot of its install: the record there is of this boot, and a start refuses it.
6. Have the deployment's monitoring report to `{oncall}` each boot of `{bind_host}` behind the boot of the
   install in which this unit makes no
   further start and has not reached `ActiveState=active`: it reads `failed`, behind its first run as behind its
   fourth, or `inactive` with no job of the unit listed, as a unit that a failed mount left, and each boot in
   which a run of this unit was killed, ended with no line of the tool, or printed a
   refusal that reads `Unrestored` or `Identity(OpenFile(..))` or holds `; device now`, whatever the unit's state
   reads then: such a run wants a person also behind a later run that exited 0 (What each end means). In the
   boot of the install the unit reads `inactive` with no job listed, as item 5 leaves it, and that boot takes
   no report. Keep one
   test of each report in `{evidence_store}`. The unit sends nothing off the host by
   itself: a unit that gave up shows in its state and in the journal alone.

**The read-back.** `systemctl is-enabled kestrike-bind.service` prints `enabled`. For each unit of
`{namespace_units}`, `systemctl show <unit> -p Requisite -p After -p UnitFileState` names
`kestrike-bind.service` in the first two values. For a unit that item 4 enabled it prints
`UnitFileState=enabled`, and `systemctl show kestrike-bind.service -p Wants` names that unit, as it names
each unit of a `Wants=` line of the drop-in.
`systemctl show kestrike-bind.service -p LoadState -p ActiveState -p SubState -p Result -p ExecMainCode -p ExecMainStatus -p NRestarts`
prints the unit's state, and `journalctl -b --no-pager -u kestrike-bind.service` prints the lines of each run of
this boot. In the boot of the install the state reads `LoadState=loaded`, `ActiveState=inactive` and
`ExecMainStatus=0` with no run in the journal. Behind a boot whose run exited 0, take the controller's address
from that run's `bound` line, or from the record:
`kestrike-inspect bind-record --state-dir {bind_state_dir} --volume {volume_id} --address 0000:00:00.0` prints a
`record:` line whose `boot=` value is the value of its `boot now:` line and whose `nvme.bdf=` value is the
address. Step 1's first block names no address then: it lists the controllers on `nvme`, and the controller
has left that driver. Step 3's read of the record and its devices, `kestrike-inspect bind-record`, with that
address and with `--eni <id>` where the file holds one, prints the lines of step 3's Expected invariant, each
`driver:` line ending in `/vfio-pci`. The address is the record's own, so the read shows the record of this
boot and the driver at that address, and the device's identity rests on the bind's check.

**What each end means.** Read every run of this boot in the journal, behind an `active` unit as well, and take
each run's refusal line, which stands behind that run's `owner lock:` and `identity: asked again` lines. Three
kinds of run rule over every later run of the boot, whatever that one printed. A run that was killed or that
ended with no line of the tool, and a run whose refusal reads `Unrestored` or holds `; device now`, a
`mappings failed` line apart, which its items below route: start the
unit in no way and escalate to `{escalation_owner}` with the journal. A run whose refusal reads
`Identity(OpenFile(..))`: step 3's item on that line holds, with its escalation and its request for a check of
the holder's data, also where a later run exited 0, with two differences. Where that item says that the tool's
record is removed, a run of this unit left a record of the earlier boot, as this section's opening states. And
where that item runs step 2 and step 3 again, the act here is step 2's read and a start of the unit by hand,
where the unit reads `failed`. Otherwise the unit's state and the last run's refusal line
route:

- `ActiveState=active`, `SubState=exited` and `Result=success`: a run of this boot exited 0. Its last two lines
  on standard output are `cleared the record of the earlier boot <boot>` and the `bound` line. The state is
  that run's result and no read of the devices: the unit stays active until the host shuts down, a second start
  of it runs nothing, and a release in the same boot returns the devices and removes the record while the unit
  still reads active and still admits each unit of `{namespace_units}`. The read-back's read of the record and
  its devices shows the binding. Ahead of a release, and ahead of the first stop for it, apply the Entry
  conditions' rule on a hosted client: where one ran on this boot, as a unit of `{namespace_units}` that hosts
  one and started behind this run did, or where that cannot be established, stop no unit, run no release and
  escalate to `{escalation_owner}`. Only where the rule admits the release, stop each unit of
  `{namespace_units}` and keep it from a start until a new bind's read-back has passed, or, where that owner
  leaves the host, until the unit has passed to the one who stays. Make no stop of this
  unit for that.
- `ActiveState=activating` and `SubState=auto-restart`: a run ended, and the unit starts again 60 seconds
  behind the end of that run, four starts in all. Read that run's end with
  `systemctl show kestrike-bind.service -p Result -p ExecMainStatus`. `Result=timeout` goes by the item below
  on a run that passed the unit's 1,800 seconds, and a reading other than `Result=exit-code` beside
  `ExecMainStatus=75` by the rule above on a run that ended with no line of the tool. Exit 75 is the tool's
  status for a refusal that the same
  command may pass later: `Lock(Kind(WouldBlock))` or
  `Lock(Custom { kind: WouldBlock, error: DirectoryLockRefusal })`, where another holder has a lock the tool takes,
  `instance metadata: <error>`, where the service gave the token request no answer, and, at this unit's bind
  with `--earlier-boot`, `identity: not-found`, `identity: namespaces count=0` and the causes `rings-listing`,
  `processes-listing`, `rings-moving` and `processes-moving`, and a `mappings failed` or a `Lock(..)` line whose cause names a file and no storage
  space, a quota or a read-only file system. A volume that
  is attached late is waited for through three such pauses and the time of the runs, and no longer: a run
  that finds no controller of the serial ends at `identity: not-found`, and a run that finds the controller
  with no namespace listed ends at `identity: namespaces count=0`. A host
  that starts programs without a pause can keep a run from its check of the device's users: the run refuses on
  the cause `rings-listing`, `processes-listing`, `rings-moving` or `processes-moving` of step 3's Deviation, and
  the unit's next start makes the check again. Where the host goes on so through all four runs, the unit ends
  `failed` with nothing bound, and step 3's item on `rings-moving` says what to do. Behind
  each of these six refusals the run made no driver write and no count, and the record of the earlier boot
  stands. The same holds behind a `mappings failed` line at exit 75, and a `Lock(..)` line there tells of
  the owner lock, ahead of every read of the record, or of a device's lock, behind the read of the earlier record. A file that names a volume which is never attached ends each run at `identity: not-found`, so the
  unit runs its four starts and ends `failed`. Every other refusal of a bind exits 1, one that an operator has
  to rule on among them, and the unit makes no further start behind it. A network interface that is attached
  late is among them: its run ends at `Eni(NotFound)`, and the unit ends `failed` at that run.
  A volume that is attached while a run makes its check can end that run at `unverifiable what=loops` or at
  `in-use device=<name>`, and the unit ends `failed` at that run.
- `Result=exit-code` beside `ExecMainStatus=2`: the tool refused its command line, as where one of the first
  four values of `/etc/kestrike/bind.env` is absent, empty or outside its grammar, or where the file gives a
  help or a version word, and the unit made no further start. Correct the file, and start the unit by hand as
  below. `Result=signal` beside `ExecMainStatus=2` is a run that `SIGINT` ended: it is a bind that ended with
  no line, and the rule above holds.
- `Result=exit-code` beside `ExecMainStatus=126`: the CPU check of the tool's native layer refused this build
  on the host's processor, ahead of the tool's first instruction, with one line that holds
  `refused: this host's CPU lacks`, and the unit made no further start. No later start reads otherwise: install
  a build made for the host's CPU, and start the unit by hand as below.
- `ActiveState=inactive` behind a boot, or `failed` with no line of the tool in the journal: the tool made no
  run, nothing was bound, and `Result` and `ExecMainStatus` show nothing of a bind. Read
  `systemctl list-jobs kestrike-bind.service` first: where it prints a job of the unit, its start still waits
  behind the network or a mount, and this item holds only once that job has ended. Read
  `systemctl is-enabled kestrike-bind.service` and the service manager's lines in the journal: a mount of
  `RequiresMountsFor=` that failed, an environment file that is absent or unreadable, or a program that did
  not start. Correct the cause and start the unit by hand as below. Where the journal names no such cause,
  start nothing and escalate to `{escalation_owner}` with the journal.
- A journal line `start operation timed out. Terminating.`: a run passed the unit's 1,800 seconds, the service
  manager sent it `SIGTERM`, which the tool ignores, and killed it 90 seconds later where it still ran
  (`TimeoutStopSec=90`). Behind a killed run the unit starts again, inside its four starts, as behind a run that
  exited 75, and so it does behind a run that exited 75 by itself inside those 90 seconds. A run that ended by
  itself inside those 90 seconds at exit 1, 2 or 126 takes no further start (`RestartPreventExitStatus=1 2 126`):
  the unit reads `failed`, the item below on a run that exited 1 routes it by its refusal line, and the items
  above on 2 and on 126 give those two ends their remedy. That end is read from the unit's directives, and no run of it is recorded below. A killed run leaves one of two
  records, and the next start shows which. The record of the earlier boot stands where the kill came ahead of
  the run's own record, or behind the write that put the earlier boot's record in its place: the next start
  binds over it. A record of this boot stands where the kill came between the two, and each later start refuses
  with `EarlierRecord(ThisBoot)`. In each case the killed run is a bind that ended with no line, and step 3's
  item on that end holds, with its escalation. Run no bind and no release on the record alone.
  A run that exited 0 inside those 90 seconds was not killed: its last two lines are
  `cleared the record of the earlier boot <boot>` and the `bound` line, the unit reads `Result=timeout` beside
  `ExecMainStatus=0`, and each later start refuses with `EarlierRecord(ThisBoot)`. The item on that refusal
  below reads whether its bind stands. The unit ends `failed` beside that bind, no unit of `{namespace_units}`
  starts in that boot, and the ways out are those of a boot whose bind an operator made: a planned reboot,
  behind a higher `TimeoutStartSec=` (the install's item 3), or the removal below.
- `ActiveState=failed` behind a run that exited 1, or behind a fourth run that exited 75: no run exited 0, and
  no unit that names this one in `Requisite=` started. Route by the refusal line of the last run:
  - `Mappings(Io(..))` with a cause line that opens
    `the state directory <directory> holds no record named mappings`: where `<directory>` is another than
    `{bind_state_dir}`, `KESTRIKE_BIND_STATE_DIR` is wrong: correct the file and start the unit by hand as
    below. Otherwise read the record, by
    `kestrike-inspect bind-record --state-dir {bind_state_dir} --volume {volume_id} --address 0000:00:00.0`.
    Where it prints `record: of another boot`, the record stands now. Either it did not at the run, since the
    mount that holds `{bind_state_dir}` came behind the run, where no `RequiresMountsFor=` names it, or a
    directory that `KESTRIKE_BIND_OPTIONS` names, or its mount, was absent at the run. Name the directory in
    the drop-in of the install's item 3, or correct the file, and start the unit by
    hand as below. Where it prints `record: none:`, nothing licenses a bind at this boot: the directory was
    never bound, a release removed its record, or a reboot emptied the directory, as it empties each one
    under `/run` and `/var/run`. The bind is step 3, an operator's act. Where the owner of that directory left
    `{bind_host}`, the unit passes to the owner who stays or is taken off, as this section states above. Any
    other line: escalate to
    `{escalation_owner}` with the output.
  - `EarlierRecord(ThisBoot)`: the record is of this boot, and the run left it and the devices as they stood.
    Read the journal of every run of this boot and the escalations that stand open first. Where a run was
    killed or ended with no line of the tool, the record can be that run's: step 3's item on that end holds,
    with its escalation, whatever a read prints. Where a run ended `Unrestored`,
    escalate to `{escalation_owner}` with its lines. Where a run printed `mappings failed`, take entry 1 of
    step 3's item on `AlreadyBound`, whose case of that line gives its read and its one release. Where they show none of these, as behind a bind by hand in
    this boot, make the read-back's two reads of the record and its devices. Where the second prints the
    Expected invariant's lines, the bind of this boot stands; otherwise the escalation of step 3's item on
    `AlreadyBound` holds. Run no bind on this refusal, and no release but that entry's. The refusal compares no device of the
    command with the record, so hold the file against the record as the install's item 2 does, and correct
    the file where it differs. The unit stays `failed` for that boot, and a unit that names it in `Requisite=`
    starts at the next boot whose run exits 0.
  - `EarlierRecord(Devices)`: the record of the earlier boot names other devices than `/etc/kestrike/bind.env`:
    another volume or kind, another serial than the one the bind looks up, which is the file's `--serial` or,
    with none, the volume ID without its hyphen, a controller whose serial comes from the other of those two
    sources, as a directly attached `hdd` disk beside a file with no `--serial` or an EBS volume beside a file
    that gives one, another ENI, or a volume or an
    ENI on one side alone.
    Where the file is wrong, correct it and start the unit by hand as below; otherwise escalate to
    `{escalation_owner}` with the journal.
  - `Mappings(Boot)`: the record's boot ID or the host's is not of the kernel's form, as its cause line
    states. Escalate to `{escalation_owner}` with the journal.
  - `Mappings(Io(..))` of kind `InvalidData`: the record is no regular file that root owns and root alone can
    write, or it is longer than a record or holds bytes outside UTF-8. The run kept it. Escalate to
    `{escalation_owner}` with the journal and `ls -l` of the record. A line that holds `Unruled` names the
    record it refused, with its owner and its mode, and that record can be another owner's, in a directory
    that `KESTRIKE_BIND_OPTIONS` names: step 3's item on that line gives the read.
  - `OtherOwner`: the record of the directory that the line names holds a device of this command, and the
    `cause:` line says which record, of which boot, and what it names. A record of the running boot names
    the address of the device: that owner bound a device there in this boot, and its release, with each
    other owner's directory that the operator file names now, is its operator's act. A record of an earlier boot names the
    serial of this command's controller or the ID of its ENI, at whatever address: two state directories
    name one device, `{escalation_owner}` rules which one binds it, and that owner's operator then binds
    over that record or releases it. A record that is neither, as one of another instance, names the
    address, and a release in its directory refuses it: escalate. A record of an earlier boot that names
    the address for another device refuses no bind.
    It refuses a release of a record of the running boot only where that record is of format 4, which
    states no mark, and that release does not hold what
    stands at the address to its own record: the address is empty, or its function carries no `vfio-pci`
    override and is on no driver, on a
    driver that is neither `vfio-pci` nor the kernel driver of its kind, or a controller on `nvme` that
    the host does not show under the recorded volume's serial.
    A release of a record of format 5 holds each device by the record's mark, so no record of an earlier
    boot refuses it.
    That release's `remedy:` line names what ends the refusal: the other owner's bind with
    `--earlier-boot` where its volume or ENI stands at another address, the same release with `--volume`
    and `--detached` where its own volume was detached and the controller's address is empty, and
    otherwise `{escalation_owner}`, who rules on a reboot of the instance.
    Where a controller of the recorded PCI IDs with another serial stands on `nvme` at the address,
    `{escalation_owner}` has a second act: the other owner's release clears its record, the refused
    release then passes, and the other owner's next bind is step 3's.
    A record of an earlier boot refuses no release for a device that it names by the release's own
    serial or ENI ID: where
    two directories name one device and one of the two records is of the running boot, that owner's
    release comes first, and the clear of the other record or its owner's bind with `--earlier-boot`
    follows it.
    A release that clears a record of an earlier boot passes every other record of an earlier boot,
    so where two such records name one device `{escalation_owner}` can order the clear of one of them.
    A record of the running boot refuses such a release only where it names the release's own serial
    or ENI ID at the release's own address: one that names its address for another device refuses no
    clear, and the
    clear's own check keeps the record while a function on `vfio-pci` stands at that address.
    So the record of a disk that is gone is cleared ahead of the other owner's bind at its address, or
    behind that owner's next planned release, and no serving owner is stopped for it. Keep every
    `--other-state-dir` in the file, and behind the other owner's act start the unit by hand as below.
    Where that owner cannot be reached or its command refuses as well,
    escalate to `{escalation_owner}` with the journal.
  - `identity: not-found`: no controller on `nvme` carries the serial of the command, at the unit's fourth run
    as at its first. The volume was attached
    later than the unit waited, it is not attached, or a stop of the instance replaced an instance storage
    disk, whose serial is another. Where the owner of that directory left `{bind_host}`, the unit passes to the
    owner who stays or is taken off, as this section states above. Where step 1's first block names the volume's
    controller on `nvme`, start
    the unit by hand as below. The unit binds no other serial than its file's, and the record of the earlier
    boot stands. For a volume that was detached and stays detached, the release of that record is the one
    of the item on `AlreadyBound` in [step 3](#step-3-bind)'s Deviation, by its reads and under its
    conditions, with the record's volume in the place of `{volume_id}`: its fourth entry clears a record
    whose controller's address stands empty. Behind that release the directory holds no record, so each
    start of the unit ends at `Mappings(Io(..))` with exit 1, whatever volume its file names, and also
    where the volume is attached again: the unit binds only over a record of an earlier boot. The next
    bind in the directory is step 3, an operator's act. Ahead of the next reboot the file names the volume
    of that bind, by the install's item 2. Which volume that is, and a disk of another serial, are
    `{escalation_owner}`'s to rule: escalate with the journal. The bind of the new disk and the file's
    new serial are that escalation's to rule. The record of a replaced disk names a serial that no
    controller carries. It bars no other owner's bind, and its end is `{escalation_owner}`'s to order,
    since this section's reads serve kind `ebs`: a release with no option clears it where a controller of
    the recorded PCI IDs stands at the recorded address on `nvme`, the new disk among them, and the
    release with `--volume` and `--detached` clears it where that address stands empty, with the stop
    that replaced the disk in the place of the attachment listing. While a function of other PCI IDs
    stands at that address, as another owner's EBS volume, no release ends it and the directory takes no
    bind: it waits for the address to stand free.
  - `mappings failed: <error>` or `Lock(<error>)` beside `ExecMainStatus=75`, with a cause that names a file and
    no storage space, a quota or a read-only file system: that file system took no write at the unit's fourth
    run. Give it room, or mount it for writing, and start the unit by hand as below. Beside
    `ExecMainStatus=1` a `mappings failed` line can stand over a record of this boot: start the unit in no
    way, and take entry 1 of step 3's item on `AlreadyBound`, as the item on `EarlierRecord(ThisBoot)`
    above does.
  - `identity: in-use device=<name>`: a process held the namespace, and the run wrote no driver attribute.
    Step 3's Deviation states the line, and step 2's read, by an operator, names the holder.
  - `Request`: the cause line names the `--peer` addresses of `KESTRIKE_BIND_ENI` that name no single station,
    each being the unspecified address, a loopback address, a multicast address or the limited broadcast
    address, or it gives their count where they number more than 65535. The run left the record of the
    earlier boot and the devices as they stood. Correct the `--peer` values of `KESTRIKE_BIND_ENI` in
    `/etc/kestrike/bind.env` to the ones the operator file gives, and start the unit by hand as below. Where
    the operator file itself gives an address the cause names, or more than 65535 peers, drop no peer and
    change none, and escalate to `{escalation_owner}` with the journal.
  - Any other refusal line: step 3's Deviation states it for a volume of kind `ebs`, and `kestrike-bind --help`
    for each kind. Where that item's act is to run step 2 and step 3 again, the act here is step 2's read and a
    start of the unit by hand.

**A start by hand.** For a unit of kind `ebs`. Ahead of step 2's read, hold the unit to the bind that steps 1
and 2 read. First `systemctl show kestrike-bind.service -p NeedDaemonReload` prints `NeedDaemonReload=no`: a
start runs the command that the service manager loaded, `systemctl cat` prints the files as they stand, and
the two differ where it prints `yes` (What has been run). Where it prints `yes`, run `systemctl daemon-reload`
and read again, and start only at `no`. Then
`systemctl cat kestrike-bind.service` prints the unit as installed and its drop-ins, with one
`ExecStart=` and one `EnvironmentFile=`, and `/etc/kestrike/bind.env` names `{bind_state_dir}`,
`{wc_manifest}`, `{volume_id}` and the kind, the serial and the ENI of the planned bind. Where one differs or
cannot be read, start nothing and correct it first, and change neither between that read and the start. Then
`systemctl reset-failed kestrike-bind.service`, which returns the unit's four starts, and
`systemctl start kestrike-bind.service`. It is a bind by an operator, and it is up to four binds: behind a run
that exits 75 the unit starts again by itself 60 seconds later, up to three times, with no read of step 2
ahead of those runs, and it refuses `systemctl stop` and `systemctl restart` (`RefuseManualStop=yes`), since a
stop of it stops each unit that names it in `Requisite=`. No act that this runbook gives ends those starts
ahead of the unit's last run: the unit refuses a stop, and a `systemctl daemon-reload` and a
`systemctl reset-failed` return starts and end none (What has been run). So start the unit only where the
conditions below can be kept through four runs and their three pauses;
where they cannot, leave the unit `failed` and bind by step 3, whose item on `AlreadyBound` states the
release of the earlier boot's record. The return of `systemctl start` does not end the
act. From step 2's read until `systemctl show kestrike-bind.service -p ActiveState` prints `active` or
`failed`, the Entry conditions and step 3's Precondition hold: each service that opens the namespace stays
stopped, no hosted client is started, and no node of the namespace is opened. Step 2's read stands for the
moment ahead of the first run alone, and each later run that reaches the count sets the block size again
(What the count costs a holder).

**Taking the unit off.** Only where `systemctl show kestrike-bind.service -p ActiveState` prints `active`,
`failed` or `inactive`: `activating` is a run in progress or a start that is pending, and the removal waits
for its end. A unit reads `inactive` as well while its start job waits behind the network or a mount, so
`systemctl list-jobs kestrike-bind.service` prints `No jobs running.` or `No jobs listed.` too, ahead of the
first line taken out of a unit: the second is its line while another unit of the host has a job. Ahead of the
first act, name each start that a unit of `{namespace_units}` takes at a boot from elsewhere than its own
`[Install]` lines, as another unit's dependency, a timer, a socket or a job of the deployment:
`systemctl disable` takes away the start that the unit's own `[Install]` lines give at a boot and no other.
Where one of those starts cannot be taken away in the same act, leave this unit installed and make none of the
acts below. A leaving that waits for this removal makes no release and no detach, and goes to
`{escalation_owner}`. Run `systemctl disable kestrike-bind.service`, then `sync -f /etc/systemd/system`, which has
to exit 0 ahead of the next act, for the reason of the install's item 5. Then take the `Requisite=`, `After=` and
`WantedBy=` lines of the install's item 4 out of each unit of `{namespace_units}` and disable each such unit. Run
`sync -f <path>` for each file so changed, then `sync -f /etc/systemd/system` once more, each of which has to exit 0
ahead of the removal below: a power cut that loses a changed line and keeps the removal leaves a unit that
requires one the host no longer has. Read
back that `systemctl show <unit> -p Requisite -p After` names `kestrike-bind.service` in neither value. Remove
`/usr/local/lib/systemd/system/kestrike-bind.service`, its drop-in directory
`/etc/systemd/system/kestrike-bind.service.d` and
`/etc/kestrike/bind.env`, take the unit out of `{lock_units}`, and run `systemctl daemon-reload`. Make no stop
of the unit. The devices stay bound and the record stays. At the next boot nothing binds them, and a bind by
hand then meets `AlreadyBound`, whose item in step 3's Deviation states the release of a record of another
boot. Keep each unit of the list from every start until then, and take each start named above away in the
same act. A unit of the list that starts ahead of the operator's bind meets the
devices on their kernel drivers, and a hosted client that starts there bars the bind and the release for that
boot (Entry conditions). Start each of them by hand behind a bind whose read-back has passed, and return a
unit to the enablement the install recorded only where the deployment holds it behind that bind by other means.
Where no owner stays on the host, no owner's bind follows and none is waited for: once his release has printed
`released` and the listing confirms the detach, or, where no release was made, behind the next reboot, each
hosted client takes back the enablement that the install recorded and starts behind the bind of its own
interface, as it did ahead of the install.

Keep in `{evidence_store}`: the five conditions' answers, the unit, the drop-in and the file as installed, the
list of `{namespace_units}` with each unit file as changed, the read-back's output, the tests of the
monitoring's reports, and behind each boot that this section is opened for, the unit's state and its journal.

## A hold that RB-hold-device routed here

[RB-hold-device step D2](RB-hold-device.md#step-d2-watch-the-hold-end) sends here a restart of the owner that
holds on every rerun at check `driver` or `ready`, once its read of the record and its devices,
`kestrike-inspect bind-record`, showed one of two states on `{bind_host}` that can cause the refusal: a
mappings record of another boot or of another instance, which an owner's attach refuses as stale
(`SpdkAttachError::Stale`), or a record of the running boot whose recorded controller address stands off
`vfio-pci`, which an attach refuses as a kernel binding (`SpdkAttachError::KernelBinding`). The read replays
no attach. It holds the record's stamps to the instance and the boot that its own shell shows, and only for
a record of the running boot that names the volume and the address it was given does it read the driver
link at that address: it shows a state that can cause the refusal, and neither the check at which the
owner's attach refused nor which volume stands at the address. This section runs no bind, no start of the
unit `kestrike-bind.service`, no release in any directory, no move of a staging entry and no removal by
hand, whatever a linked text or a `remedy:` line of the tool says: each part ends in reads that are kept
and an escalation to `{escalation_owner}`, with the record left as it is, and the supervisor and the owner
rebind nothing. Where an owner's attach refused, [step 4](#step-4-route-an-owners-refused-attach) holds for
that refusal as for every other: its reads of the owner's custody, its confirmation, its account and its
vetoes stand ahead of whatever the escalation decides, and this section adds no release to that step. A
stale refusal at the install on a withheld attach, which no build of this tree reaches from the mappings
that a bind writes, is no
refused attach: it hands the driver back with its controller attached, and that invocation's own stop and
detach alone give the controller up. Keep
the whole output of the read that RB-hold-device made. Where step 4 referred here a refusal that no read of
RB-hold-device step D2 stands behind, as a single refused attach behind a bind and no held restart is, make
that read now, ahead of the parts below: `kestrike-inspect bind-record` as step 3's Expected invariant gives
it, with `{volume_id}` and the address of the kept `bound` line of the bind that wrote the record, counted
only where it returned at exit 0 inside three minutes of its start and its whole output is kept. No earlier
read stands in its place: step 3's read of the record and its devices showed the controller ahead of the
refusal. A read that does not count, and one that was not made because the volume's ID or that address is
not in hand, shows neither part below. A read that was given `--eni` prints the ENI's `driver:` line only
where it went on to the ENI, behind its lines of the controller, and the record's ENI ID is the one given:
the parts below read the line that opens with the controller's address, the `nvme.bdf=` of the `record:`
line, and not the ENI's. Ahead of either part, hold the read to the owner's refusal of this invocation as
the owner's lines show it, as RB-hold-device step D2 holds its read and as step 4 holds it at its first
read of those lines: a refusal that names another cause than the read shows, or that names a stale record
or a kernel binding where the read shows neither, disagrees with the read. Where the two disagree,
escalate to `{escalation_owner}` with both.

**A record of another boot.** The read ended `record: of another boot: no read of a device`: the record
names another boot than the running one, and the read looked at no device. A reboot that kept the record
leaves such a one, and so does a run of the bind at boot on this boot that refused behind its own record
and put a record of the earlier boot's ID in its place, as the item on `AlreadyBound` states, so the line
shows neither when the file was written, nor where a device it names stands, nor that its volume is
attached. Keep three reads, each with its time: the read itself, whole; where the unit
`kestrike-bind.service` is installed, the journal of its runs of this boot,
`journalctl -b --no-pager -u kestrike-bind.service`; and the listing of the state directory,
`LC_ALL=C ls -la {bind_state_dir}`, for each entry that is named `cell-unstopped` or
`cell-unstopped.<pid>.aside` in any ASCII case. The record stays as it is: escalate to
`{escalation_owner}` with the reads that were made, with the owner's lines where they are in hand and with
step 4's evidence of the owner's custody where that step applied, and note in it what is not in hand and
why. No service counts as restored.

One road leads on, and it is not this section's: a planned bind behind a reboot, which follows
`{escalation_owner}`'s word and no judgement of `{oncall}` alone, and which is not the bind at boot: the
service manager starts that one at a boot, with no operator's request, where the unit
`kestrike-bind.service` is enabled for `{bind_state_dir}`, and an operator starts the planned one by hand,
on `{escalation_owner}`'s word. It enters at
[the entry conditions](#the-entry-conditions) with none waived, the item on `AlreadyBound` of
[step 3](#step-3-bind)'s Deviation owns its conditions and its ends, and the bar of
[RB-hold-device](RB-hold-device.md#a-start-that-the-mark-of-the-boot-refuses) on a bind while a mark holds
the running boot's id holds for it.

**A record of the running boot whose controller is off `vfio-pci`.** The read printed the record's line, its
`boot now:` line and, for the address of the record's `nvme.bdf=`, a `driver:` line that names another
driver than `vfio-pci`, or that holds `unread:` and ends in `No such file or directory`. Save three reads,
each with its time, ahead of any other act: the read
itself, for the record's lines; the volume's address now, by its serial, which the first block of
[step 1](#step-1-read-the-volumes-type-and-name-the-controller-and-the-namespace) prints in its controller's
line, or that block's `stop:` line; and what can be read at the recorded address, the read's `driver:` and
`override:` lines. A `driver:` or an `override:` line alone proves neither an empty slot nor which device
stands at the address: the controller's `driver:` line that holds `unread:` and ends in
`No such file or directory` shows no driver link at its read, the device on no driver or no device there; a
`driver:` line that holds `unread:` behind any other error is a read that was not made, and leaves the
driver unknown; an `override:` line shows nothing of the driver, whatever it holds; and a line that names a
driver shows a function there and not its volume. Whatever the
three reads show, the record stays as it is: run no release and no new bind, remove nothing by hand, and
escalate to `{escalation_owner}` with the three reads and the state they show, and with the unit's state
and its journal of this boot where the unit `kestrike-bind.service` is installed. No service counts as
restored. Three states, and what the escalation rules on in each:

- The block's line names the recorded address for the serial, with a driver link that ends in `/nvme`: the
  volume's controller stands at the recorded address on its kernel driver. The release that the escalation
  rules on is `kestrike-bind --release --volume {volume_id} --state-dir {bind_state_dir}`, with
  `--other-state-dir {other_state_dir}` for each other owner's state directory that the operator file names
  now, under the conditions that step 3's Rollback sets
  ahead of every release. That release compares the ID with the volume the record names and reads no serial
  at the address, so it does not show which volume stands there at its run, and it restores a recorded ENI as
  well.
- The read's `driver:` line holds `unread:` and ends in `No such file or directory`: the recorded address
  shows no driver link, as an address whose function has left the host does. This runbook runs no release
  there:
  [RB-retirement step 7](RB-retirement.md#step-7-detach-a-stray-attachment-that-no-entry-binds) names the
  release behind a detach, its approval, its target proof and its wait, and this section is no leave to run
  that step.
- The read's `driver:` line names a driver while the block names another address for the serial, or prints
  `stop: no controller carries the serial`: a function that is not shown to be the volume's controller stands
  at the recorded address. A release would restore a controller of the recorded PCI pair there as the record's
  own, whichever volume it serves, only where the function also passes the release's check of its driver,
  which admits `nvme`, `vfio-pci` and no driver, and would refuse a function of that pair on another driver,
  as one of another pair, with `NotRecorded(...)` (step 3's Rollback): none is run.

A read that shows neither part, a record of another instance and a `host:` line among them, and a read
that the owner's refusal disagrees with end the same way: the record stays as it is, and the escalation to
`{escalation_owner}` carries the reads that were made, the owner's lines where they are in hand and
step 4's evidence of the owner's custody where that step applied, with a note of what is not in hand and
why.

## What a miss costs

A miss is a bind that writes `unbind` while a process still holds the namespace open: the check answered, and
the count did not judge that holder. Either the process opened the namespace afresh behind the count's reach,
or it holds one of the two character devices, which the count does not read, or another process set the block
size in the count's instant between its two exclusive opens. The kernel then sets the
namespace's size to zero and deletes its disk under the open descriptor. For the process that holds the block
device or a partition:

- every buffered write that had returned success and that the kernel had not yet written to the volume is
  dropped. The `write` reported no error. A later `fsync` on the same descriptor reports an I/O error; a process
  that never calls `fsync` is told nothing. A store through a mapping is dropped the same way;
- every later write through the descriptor fails, and a read returns no bytes;
- the volume, with all that the process wrote to it earlier, passes to the process that drives the controller
  through `vfio-pci`, which writes the volume as its own.

For a process that holds one of the two character devices the last point holds as well. What its own commands
to the controller answer behind the removal was not read in the kernel's source.

This is by a reading of the kernel's source, Linux v6.18: the removal of an NVMe namespace sets its capacity to
zero before it deletes the disk, so the write-back that the removal attempts fails for every unwritten page. No run
on a controller has shown it, and a kernel that orders those two steps the other way writes the pages back.

## What the count costs a holder

The count is not free for a process that holds the namespace open while it runs. At each set that changes the
block size the kernel first writes the device's dirty pages back and then drops every page of the device's page
cache. The
tool sets the size once in every bind that reaches the count, and once more where it then refuses with a
descriptor of the device in hand, as it does for `Identity(OpenFile(...))`. For a process that holds the
namespace open through a set:

- a store through a shared mapping that lands behind the write-back of its page and ahead of that page's drop
  is dropped with the page. Nothing reports it: a later `msync` or `fsync` returns no error, and the mapping
  then reads what the volume holds, without the store;
- a buffered `write` is kept on Linux v6.18, where the kernel holds the device's inode lock around the write
  and around the set: the write is whole ahead of the write-back or whole behind the drop. A kernel before
  v6.15 takes that lock in neither, and there a buffered `write` that returned success in that span can be
  dropped the same way.

So a holder that the operator did not stop and the check did not show can lose a store to the count, whether
the tool then refuses or, where that holder closed before the count's last open, binds. A release returns
nothing of it.

This is by a reading of the kernel's source: Linux v6.18 for the set (`set_blocksize` and `kill_bdev` in
`block/bdev.c`), the drop (`truncate_cleanup_folio` in `mm/truncate.c`), the store (`filemap_page_mkwrite` in
`mm/filemap.c`) and the write (`blkdev_write_iter` in `block/fops.c`), and v6.12 and v6.14 for the kernels
before v6.15. No stable branch was read for a backport of that lock. No run has shown a dropped store.

## What the entry conditions rest on

What explains each line of [the entry conditions](#the-entry-conditions), in that list's order, and what stops the procedure.

- **No hosted client ran on this boot.**
  A client that runs, an invocation that the journal of this boot shows failed, with whatever result, or ended by a signal, and an invocation whose end cannot be read are unresolved, whatever a later start left in the records.
  A death by any signal, a failed result of any kind, a run in the foreground and an invocation whose journal or record cannot be read each stop the bind and the release.
  Account for client use of `{bind_host}` since this boot began, including former units and foreground starts.
  Use the no-client exception only on evidence that no hosted client ran on this boot.
  The current operator file and an empty process list alone are not that evidence.
  No silence clears a client: a read that prints nothing, a journal with no line of a park and a list of processes with its heading alone each show nothing, and a lack of evidence blocks.
  A hosted client is every process that starts the hosted runtime: a `kestrike-client` process whose verb is `serve` or `start-fail`, the verb being the process's second argument, and a service that hosts the client through the library under its own program name.
  A `kestrike-client` process with `check` is no client and bars nothing: it brings no dataplane up and gives its lock back ahead of its line.
  No read shows a run that nobody recorded.
  Where a hosted client ran on this boot, as a unit such as `{client_unit}`, in the foreground or inside a service that hosts it through the library, no read of this runbook is made to clear it: the stop is unresolved.
  The unit timeout can end a parked client without further action.
  Check what happened to this invocation and process; neither the timeout settings nor process exit establish containment.
  File time alone does not establish a record's boot.
- **The read of the processes.**
  The read of the processes is made on every host.
  It can bar and it clears nothing: its heading alone shows nothing of a client that ran and ended.
- **The read of a client unit's journal.**
  That read can bar and it clears nothing: it shows nothing of a client only where it prints no line of an entry, and its own line `-- No entries --` is none.
- **The reads of a client's state directory.**
  Every error of a read of a record that is not absent is a read that cannot be made.
  The reads of the records can bar and they clear nothing.
  Some of these cases are ordinary, and they escalate because this runbook reads no client's end and not because the host is shown faulty: a client that ran once on the boot and ended by its own exit with nothing held; a start refused for its words or its mappings; a unit that started more than once on the boot; a client of another directory; and a held record of an earlier boot.
- **The controller's pair.**
  Under kind `ebs` the tool binds a controller of the EBS model on the pair `1d0f:8061` and on no other (Applies to), and in this procedure it first reads the pair in the bind of step 3, behind the stop of the services: this read shows the pair while they still run.
  The read judges the pair alone: it reads no model, so a refusal with `identity: kind-model` stays step 3's, and it reads once, so step 3's refusal stays the guard at the bind.
  It shows the `/sys` of the shell it runs in, and for an ID that is another attached volume's it prints that volume's pair.
- **The volume and its services.** The list holds the whole of this condition.
- **The manifest.**
  The tool refuses a manifest on another type, as on an NFS mount, with `Manifest("file system")`, ahead of any driver write (step 3's Deviation).
  `{wc_manifest}`, which the operator file names for `{bind_host}`, is the write-combining manifest that the deployment approving the host's kernel and VFIO modules wrote for the kernel `{bind_host}` runs, named by an absolute path, as a file root owns and alone can write in a directory root owns and alone can write, each name of that path on a local file system of step 2's list.
  It holds the lines whose forms `kestrike-bind --help` prints: one `kernel=<release>`, the running kernel's release as `uname -r` prints it; one `config_sha256=<hex>`, the SHA-256 of `/boot/config-<release>`; one `patch=<text>`; and one `module=<name>:<file>:<sha256>:<srcversion>` for each approved module, `vfio_pci` among them.
- **The state directory.**
  The bind admits a directory that root owns and alone can write, so one directory passes both where the soak runs as root.
  The file `bind.lock` of `{bind_state_dir}` stays in its place from before a bind or a release starts until no process that may hold it runs: nobody and no cleanup removes it, moves it aside or replaces it, and nobody renames, links or mounts over `{bind_state_dir}` meanwhile.
  The tool makes `bind.lock` itself where the directory holds none, and it compares the name with the file it locked only while it takes the lock.
  Where `bind.lock` or the directory is found removed, moved or replaced while such a process may run, with a refusal line or with none, run no bind and no release, start no process that takes the lock, leave every running process as it is, and escalate to `{escalation_owner}`.
  Each acquisition of the directory's owner lock removes a whole or empty staging file of the directory's records and prints one line for each removal, `kestrike-bind: owner lock: removed the staging entry "<name>" in <directory>: a file of user <uid> with one name, empty`, or with `<n> bytes that its record's proof accepts` in the place of `empty`.
  That line reports a removal that is made and asks no act.
  A whole `mappings.tmp` that names another volume than the directory's `mappings` is kept, with the cause `a whole record of another volume than the record beside it`, and so is one beside a `mappings` that does not read or parse, that another user than the directory's owner or root owns, that its group or others can write, that stands on another mount than the directory, or whose volume is no volume ID in the `vol-` form; a whole `mappings.tmp` in a directory with no `mappings` is removed.
  Two files that each name an ENI and no volume are held to one ENI in the same way, with the cause `a whole record of another ENI than the record beside it`, and a file with a volume beside one with none, or with none beside one with a volume, is kept.
  The tool prints one line `kestrike-bind: owner lock: kept the staging entry "<name>" in <directory>: <cause>; see RB-bind-volume step 3` for each other entry it finds at a staging name or under another spelling of one: another ASCII case of the name, periods behind it, or bytes outside ASCII in or behind its `.tmp` ending.
  Where the tool did not hold an entry it kept to its directory's mount, that entry's line ends at its cause, `its open failed:` and then `the file <name> stands on another mount (mount ID <m>) than its directory (mount ID <n>)`, `the kernel reports no mount ID for the file <name> or for its directory` or `the mount of the file <name> or of its directory could not be read: <error>`, and names no step; step 3's Deviation sends that line to an escalation and moves nothing.
  An entry at a record's own staging name refuses each write of that record until an operator moves it aside as step 3's Deviation states.
  An entry under another spelling is kept and reported, and refuses no write in a directory that matches names byte for byte.
- **The state directory's file system.**
  The record writer's crash claim covers those two file systems alone, as the entry of 2026-12-17 on the record staging scheme in `docs/DECISIONS.md` states, and rests on the journal: a mount with `norecovery` or `noload` replays no journal and is outside the claim.
  A mount with `nobarrier` or `barrier=0` commits its journal with no flush of the device's write cache: where that cache is volatile, a power cut can lose or reorder the writes the claim rests on, and a journal that is present and replayed does not prevent that, so this runbook takes every such mount as outside the claim, whatever its device.
  The tool also admits a state directory on another local file system and under those mount options, whose records carry no claim across a power cut.
  Where the state directory stands on another file system, where the options of either read hold `norecovery`, `noload`, `nobarrier` or `barrier=0`, where an ext4 file system's features hold no `has_journal`, where its options file holds no line `barrier`, or where one of these reads fails, prints an error or prints another form than stated, as where `lsblk` prints another device number than the mount's or `/proc/fs/ext4` holds no entry of that name, the procedure stops here: a read with no answer shows nothing about the mount.
- **The volume's type.**
  The owner's attach refuses a controller that reports bit 0 of CTRATT (support for a 128-bit host identifier) clear with `ExtendedReportUnsupported`, since that kind's ownership rests on NVMe reservations and its attach requires the extended form of the Reservation Report, which a controller offers where that bit is set.
  So the attach refuses a gp3 volume and an io2 volume without Multi-Attach, which the requirement takes to report that bit clear.
  A host prepared for a fault-injection profile whose attachment is `single` (`scripts/fis-profiles.json`) has a volume with Multi-Attach disabled: that volume is no Multi-Attach io2 volume, and step 1 stops there.
  A host bound by this runbook holds a volume with Multi-Attach enabled, and the target of a `single` profile is a volume without it: select no `single` profile on such a host (`docs/agents/ci.md`, under Hardware and FIS).
- **A bind of kind `hdd` of an EBS volume.**
  The owner of that kind takes the volume with no reservation command, on the driver's claim that one host alone reaches it, so no command of the owner keeps a second host off a volume that two can attach.
  Of the provider's HDD types the bind takes `st1` alone: a tenure writes its journal's units and its checkpoint slots a second time behind its own completions, the one run behind that on a provider's HDD volume read an `st1` volume (the row COMPLETED-LANDS-NO-LATER of [the storage assumptions](../../storage-assumptions.md)), and no `sc1` volume was attached in any run.
  The owner reads no volume type, so step 1's read is the one place that holds this.

## What has been run

No bind has been made by this runbook, and nobody other than its author has executed it. What stands behind its
statements, and what does not:

- The rule of owner and mode on a mappings record (step 3's Deviation, the item on an `--other-state-dir` and
  the item on `Unruled`): the tool has run as root on no host with that rule. On 2026-12-29, on one aarch64
  host, the library's cases ran as a user other than root over a fixture tree, once each. A release refused its
  own record of format 5 at modes 0666, 0620 and 0602 and its record of format 4 at 0666, and released each at
  0600. A release and a bind refused beside another owner's record at 0666, once where it named their device
  and once where it did not. A release refused beside another owner's directory at 0775 and at 0757, and one
  refused a record that was exchanged around its open. Each refusal wrote no driver file. The cases made no file
  of a second user: a stand-in for the overflow user ID made a record's owner one that the rule does not admit,
  and the rule for a directory of another user was read on the rule's function, with user IDs as numbers. The
  item's `stat` read ran once, with GNU coreutils 8.32, on a file of that host that was no record, and printed
  its `Access:`, `Uid:`, `Modify:` and `Change:` lines.
- The other owners' state directories ahead of an upgrade ([Entry conditions](#the-entry-conditions)): one run of
  the `stat` read, with GNU coreutils 8.32 on an aarch64 host, printed `58465342` and the name for a directory on
  XFS, `1021994` and the name for one on tmpfs, and an error line with exit 1 for a name with no entry. The
  repository records 0 runs of it on another owner's state directory and 0 installs behind it.
- The state directory's file system ([Entry conditions](#the-entry-conditions)): the repository records 0 runs of the `findmnt` read, of
  the `dumpe2fs` read, of the `lsblk` read and of the read of `/proc/fs/ext4/<kernel name>/options` on the state
  directory of a bound volume, and 0 runs on an ext4 mount with its barriers off, with no replay of its journal
  or with a superblock whose defaults set either. No run recorded here shows what the options file holds on such
  a mount.
- The bind of an instance's NVMe disk (its own section): the command ran 0 times, and no soak of such a disk is
  recorded here. No run recorded here starts an owner on a range of a disk, so no run shows a split or what a name
  of another length than 14 digits ends in. The two `cat` reads of that section ran once on one aarch64 host (Linux 6.12), as an unprivileged
  user, on the controller of an EBS volume: they printed the volume's serial, `Amazon Elastic Block Store` and
  the two halves of the pair `1d0f:8061`. They ran 0 times on an instance's NVMe disk, so no run shows the model and the pair that
  the section states for it; those are the identity row's values in the code.
- The pair of kind `ebs` (Applies to, step 3's Deviation): that the tool binds a controller of the EBS model
  under kind `ebs` on the pair `1d0f:8061` and on no other is the identity table's code, which a case of the
  crate's integration tests holds over a fixture tree that gives that model the pair `1d0f:0065`, and the remedy
  of that refusal is the tool's code, which a case of the tool's own tests holds. `kestrike-bind` ran once with
  `--kind ebs` against a controller of another pair, on 2026-12-26, on one bare-metal instance of the m5zn
  family: it refused with the cause
  `the controller's PCI pair 1d0f:0065 is no pair of --kind ebs`, and the controller of that host's root volume
  showed the pair `1d0f:0061` with the same model. That run was of a build at `8e52c74198`, ahead of this
  remedy: its remedy line named the four rows of the table and the `--volume` of the controller
  meant. The repository records 0 binds, 0 releases and 0 device acceptances on a controller of the EBS model on
  another pair than `1d0f:8061`, so no run shows whether a bind, an attach and a soak hold there, and 0 runs on
  a host of the remedy that this build prints for such a pair.
- The read of the controller's pair ([Entry conditions](#the-entry-conditions)): the read ran 12 times, on
  2026-12-27, on one aarch64 host (Linux 6.12), a virtualized instance, as an unprivileged user, in a user
  namespace and a PID namespace of that user's session, outside a run of this runbook and with no bind behind
  it: over each of four IDs under bash, under bash started as `sh` and under dash 0.5.12. With the ID of that
  host's own root volume, whose controller reports the EBS model, each of the three runs printed two lines,
  the two halves of the pair `1d0f:8061`, each as four hexadecimal digits behind `0x`, and exited 0. With an
  ID that no controller of that host carries, with an empty ID and with the placeholder as written in braces,
  each of the nine runs printed no line and exited 0. The read ran 6 times as root, on 2026-12-28, on two
  x86-64 hosts of the hardware lane (Linux 6.1.193), outside a run of this runbook and with no bind behind
  it, each time as the Entry conditions' line under `sh`, which was bash on both hosts: over three IDs on
  each host. Each run with the ID of a volume printed two lines, the two halves of a pair, each as four
  hexadecimal digits behind `0x`, in 14 bytes: the vendor, a line feed, the device, a line feed. On a
  virtualized instance, a `c7i.8xlarge`, the pair was `1d0f:8061` for the root volume and for a second
  volume. On a bare-metal instance, an `m5zn.metal`, it was `1d0f:0061` for the root volume and `1d0f:0065`
  for a second volume: two lines with another value, on the two other pairs that the item above names. On
  each host the run with an ID that no controller carries printed no line, and each of the six runs
  exited 0. The read ran 0 times ahead of a bind inside a run of this runbook, 0 times on a host with no
  controller on `nvme` or with two controllers of one serial, and 0 times under dash as root: no run shows
  a `grep:` line or more than two lines.
- The volume type for a bind of kind `hdd` (Entry conditions, step 1): step 1's read ran 0 times against an `st1`
  volume, so no run shows the line step 1 expects for that bind. That the owner of kind `hdd` sends no
  reservation command is the acceptance table's code, which gives that kind the mechanism of a single reach in the
  place of NVMe reservations.
- The volume type ([Entry conditions](#the-entry-conditions)): that the owner's attach refuses a controller that reports bit 0 of CTRATT
  clear is the attach's code, which scripted cases of the storage tests hold. The repository records 0 attaches
  and 0 device captures of a gp3 volume or an io2 volume without Multi-Attach, and the one capture of a
  Multi-Attach io2 volume below: no record shows what a volume of the first two types reports. Step 1's read of the type and the Multi-Attach
  setting ran 2 times, on 2026-12-16, by the holder of the volumes and outside a run of this runbook, in the
  form step 1 gives, with aws-cli 2.38.0. 1 run against a Multi-Attach io2 volume printed one line, `io2`, a
  tab and `True`; 1 run against a gp3 volume printed one line, `gp3`, a tab and `False`. Each printed nothing
  on standard error and exited 0. The read ran 0 times against an io2 volume without Multi-Attach, 0 times
  against a volume the provider does not hold or under a profile it denies, and 0 times ahead of a bind. The
  second form of that read, the one `DescribeVolumes` request to the provider's query interface, ran 2 times, on
  2026-12-20, inside one minute, outside a run of this runbook and against one Multi-Attach io2 volume. Each
  ended with status 200, one volume in the reply and that the asked one, `volumeType` `io2`,
  `multiAttachEnabled` `true` and no error element. The two prints are held by their SHA-256,
  `2c2c097225e3bc61336ebbeb74eab77ff9a096e7a37fdc21077b2860a689170b` and
  `aa74ed7f4f4f6b5ef60bc70a4ce6ae7e815eb6ab332d0ad3b5b2187abde895e7`. 0 runs recorded here show the program
  that sent a request of the second form or the request's transport: that such a request goes over HTTPS with
  the server's certificate and host name verified rests on step 1's words. The second form ran 0 times against
  a gp3 volume, 0 times against an io2 volume without Multi-Attach, 0 times against a volume the provider does
  not hold or under a role it denies, and 0 times ahead of a bind.
- The Multi-Attach io2 capture: the device acceptance mode ran once against a Multi-Attach io2 volume, on
  2026-12-18, under a build at `daf8fe0c7a`, and read:
  `model="Amazon Elastic Block Store" pci=1d0f:8061 sector_size=512 capacity=17179869184`,
  `volatile_write_cache=false`,
  `sector_size=512 awupf=0 nawupf=31 namespace_atomics=true unit=32 unit_source=both`,
  `extended_host_id=true reservations=true share_fits=true shared_namespace=true` and
  `reading=nothing-at-attach`. Its atomic unit of 32 blocks of 512 bytes is 16,384 bytes. It is the
  repository's one capture of that type.
- What a miss costs: a reading of the kernel's source, as that section says. 0 runs on a controller.
- What the count costs a holder: a reading of the kernel's source, as that section says. 0 runs: the count's
  one run as root, below, was on a device attached read-only, which takes no store.
- That the check reads no mapping: the check's code, which reads descriptor tables and ring listings and no
  mapping, and one run of the walk a bind makes ahead of the driver move, over a fixture file. Beside a process
  that held the file by a shared mapping and no descriptor the walk answered that no process holds it, after it
  had reported the same file held by a descriptor. 0 cases ran on a block device.
- The readings' budget and labels (step 3): the bound of 300 windows is the check's code, which scripted cases of
  the bind tests hold with the count of started tasks and the wait supplied by the case. The cause behind each label
  is the check's code as well, which cases over scripted process tables and over fixture trees shaped as `/proc`
  hold. 0 binds have run on a host that starts tasks through a reading. The figures of this item are no bind's: they
  are the crate's two readings, `Host::registered_through` and `Host::opened_through`, with their closing passes, in
  a test build, called in the order of `Host::check_unused`, a ring pass, the walk and a ring pass, ended at the
  first with no answer, on one aarch64 host (Graviton4 with 32 vCPUs, Amazon Linux 2023, Linux 6.12). None ran as
  root: each timed row read the process table of a PID namespace made for it, planted with sleeping processes whose
  descriptors stood on `/dev/null` and with no ring, and the capability test was planted to pass for those rows. The
  host's count of started tasks is one count in every namespace, so each row held that host's own starts, 17 to 25 a
  second, beside it. The rows read one kernel and one core type, one run a row but for the sets named below, and no
  row read a cache host's table or the first check, the count or the move of a bind. A pass over the table: the
  walk's closing pass took about 40 microseconds a process, whatever the descriptors, 4.1 ms at 100 processes, 39.9
  ms at 1,000 and 83.3 ms at 2,000. A ring pass took about 10 microseconds a process and 4.7 a descriptor, by the
  descriptors and not by the threads: 5.8 ms at 100 processes with 1,000 descriptors, 46.5 ms at 400 with 8,800, 340
  ms at 1,000 with 70,000, where the walk's pass took 43 ms, and 672 ms at 2,000 with 140,000. That fit read within
  5 in a hundred of the row at 12 tables, and the ring pass was the longer at every table. The check on a table of
  400 processes with 8,800 descriptors, where a ring reading's window lasted 146 to 148 ms: beside the host's own
  starts alone it answered in 0.6 to 2.0 s, 10 rows of 10; beside one more start each 150 ms it answered in 13.1 to
  39.1 s, 5 rows; beside one more each 140 ms or closer it was refused, 11 rows of 11, and beside 50 more a second
  at random, 4 rows of 4; and the 13 refusals timed on that table took 43.8 to 45.0 s, the 30 s of one reading's
  waits and its 300 ring passes. Beside the host's own starts alone, on 1,000 processes with 70,000 descriptors it
  answered in 11.5, 24.2 and 39.3 s, 3 rows of 3, and on 2,000 with 140,000 it was refused at 231.5 and 232.7 s, 2
  rows of 2. Each of the 20 refusals read `rings-moving` and none `processes-moving`: the rings are read first, and
  their window is the longer. A caller without the access read `processes-capability`, 3 callers of 3, with no
  plant: a user that is not root, the root of a user namespace in a PID namespace of its own, and the root of a user
  namespace over the host's own table. For `{bind_wait}`, by the fit of those passes, a check whose three readings
  each run to their last window takes its 90 s of waits, 600 ring passes and 300 passes of the walk: 122 s at 400
  processes with 8,800 descriptors, 307 s at 1,000 with 70,000 and 522 s at 2,000 with 140,000, about 18 s for each
  1,000 processes and 282 s for each 100,000 descriptors above the 90. That is a fit and no run: the longest row
  that answered took 83.5 s, and the longest refusal 232.7 s. The two counts step 3 names for it,
  `cat /proc/sys/fs/file-nr` and `ls -d /proc/[0-9]* | wc -l`, ran once each on one aarch64 host (Linux 6.12) as an
  unprivileged user and printed `1632 0 9223372036854775807` and `411`; they ran 0 times on a cache host. A later
  run timed one closing pass of each reading with the check's code as it stands in the revision that adds this
  sentence, and no wait and no
  bind: on one aarch64 host with 16 vCPUs (Linux 6.12), as an unprivileged user, over the process table of a PID
  namespace of that user's session planted with sleeping processes of one thread whose descriptors stood on
  `/dev/null`, with no ring, 20 passes a row. At 405 processes with 8,800 planted descriptors a ring pass's closing
  pass took 43.1 ms at the middle of its 20 passes, 42.7 to 47.0, and the walk's 26.3 ms, 26.2 to 26.4; at 1,005
  with 70,000 they took 315.1 ms, 312.9 to 325.2, and 193.6 ms, 188.7 to 196.1. The ring pass's 43.1 ms and
  315.1 ms stand under the fit above, 45.4 ms and 339.1 ms, and the first row's longest pass, 47.0 ms, above it.
  The walk's stand
  above it: a closing pass of the walk reads the table under the ID of a process that shows no thread from before
  the walk once more, so over processes of one thread its time follows the descriptors too, which the fit's 40
  microseconds a process leave out.
- The count: the tool's own sequence (`recount` in `bind/count.rs`, through the kernel's block device requests)
  ran as root on one loop device of 64 MiB with 512-byte blocks and one partition, attached read-only, on one
  aarch64 host (Linux 6.18.62): 31 steps, each with its expected line written ahead of it, 31 as expected.
  Alone it answered and left the size a first open sets, 4,096 bytes. Beside an open file held by a fork
  child's descriptor, by a socket's queue, by a ring's registered file, by a mapping after its close and by an
  open partition it refused with `OpenFile` and left the size as found. Once the holder had ended it answered
  at the first try, and behind the ring's holder at the third try, the tries 100 ms apart: the kernel releases
  a ring's registered files from a worker of its own, behind the end of the ring's process. Killed before each
  of its eight device calls, it left a device the next count answered for. Killed behind its set of the size
  beside another process's open file, it left 512 bytes on the device while that file stood, each later count
  refused and left 512 bytes, and the first open behind the file's release read 4,096 bytes again. No step
  wrote `unbind`. On an NVMe namespace the count ran inside six binds of one `io2` volume that no process held,
  each ahead of the controller's move. 0 runs on a device of 4,096-byte blocks or beside a holder of an NVMe
  namespace.
- Step 2's read: its scans ran on one aarch64 host (Linux 6.18.62) as an unprivileged user, against three scratch
  holders of `/dev/zero`, by descriptor, by mapping alone and by registered file alone, and printed all three;
  step 1's block ran against the sysfs of that host's own controller. Those scans dropped their errors. The scans as
  they stand here, under the C locale, with the ring scan's suffix and with their errors printed, ran the same
  way under a German locale: they printed a holder by descriptor and a ring's unlinked registered file, and
  behind them 8,050 error lines, each a refusal the kernel gives an unprivileged user, the `map_files` follow
  among them, and none the error of an ended process. In that run a process had ended and was not reaped: the
  scans printed no line for its `net` directory, where scans that walked into it printed 6. The `sed` stages
  behind the scans came behind that run: the marks, the `?` in the place of a byte outside printable ASCII,
  the one blank for a run of blanks and the `?` between the words of a mark ran in C over the cases' trees
  alone in the session's probe; with the caller's `LC_ALL` set to `C.UTF-8`, to `en_US.UTF-8` and
  to `de_DE.UTF-8`, on one aarch64 host (Linux 6.12) as an unprivileged user, the script printed for
  each tree the lines the table expects with no locale set, and exited with the expected status. As root the
  script ran ahead of six binds of one `io2` volume, on a host at rest: each run printed its two headings, no
  holder and no error line, and exited 0. No read has shown a holder of an NVMe namespace.
- The script of step 2, `scripts/bind-holders.sh`, whose scans are those scans: its cases ran on that host as
  an unprivileged user, and as `crates/kestrike-tools/tests/readiness_words_waves/bind_read.rs` holds them on
  one x86-64 host (Linux 6.12) as an unprivileged user. The cases answer the script's reads
  of its access themselves, except in the refusals and in one case that leaves them to the host: `id -u` by a
  shell function, and the links `ns/pid` and `ns/user` and the file `status` of `/proc/self` by a directory of
  their own, which the script's own `readlink` and `sed` read. Over trees shaped as `/proc` and `/sys`
  it exited 0 with no line behind its headings and 1 with the line of a descriptor, of a mapping by device
  number, of a mapping by name, of a ring's registered file and of a scan's error, and exited 2 ahead of its
  headings for a name that is no controller with one namespace, for a partition and a character device whose
  device number could not be read, for another user than root, for another PID namespace, for another user
  namespace and for a root without `CAP_SYS_PTRACE`. (The session reports a separate run as an unprivileged user on
  one aarch64 host running Linux 6.12: when the case moved its block and class trees at the first device-number read,
  the script exited 2 with empty standard output and one line on standard error:
  `bind-holders.sh: no node of nvme7n1 and nvme7 has a device number that could be read`.)
  The refusal of a root that holds `CAP_SYS_PTRACE` and
  neither `CAP_SYS_ADMIN` nor `CAP_CHECKPOINT_RESTORE`, and the refusal by the mount table, came behind those
  runs: their rows stand in the cases and have run on neither host. From the host's
  own `/proc` it printed a
  process that held `/dev/zero` by a descriptor, one that had mapped a regular file named as the namespace and
  closed its descriptor, and one whose ring held that file registered; on the x86-64 host one process, the
  case's own, held all three, and the read printed each for that process's first thread. No case opened a
  block device. The mark at the start of a holder's line came behind those runs as well. The cases as they
  stand, the rows of those two refusals among them, ran on one aarch64 host (Linux 6.12) as an unprivileged
  user, in a user namespace and a PID namespace of that user's session, whose `/proc` lists that session's
  processes alone. Over the trees the read printed the line of a descriptor and of a mapping by device number
  behind `device confirmed: `, the line of a mapping by name and of a ring's registered file behind
  `name match only: `, and a scan's error with no mark. A `maps` line whose name was linked to a node of a
  looked-for number printed behind `name match only: `, and one whose name held a carriage return and an
  escape character printed with `?` in their places. A `maps` line and a ring's listing whose name held
  runs of 200 and 201 blanks and the words of both marks printed with one blank for each run and with
  `name?match?only:` and `device?confirmed:` for those words. In a tree, beside one process's entry with a descriptor
  on the node whose number the tree's sysfs gives the namespace's character device and a second's whose
  `maps` named a file of the namespace's name on another
  device it printed one line of each mark and exited 1, and it exited 1 beside either entry alone. From
  that session's `/proc` it printed the case's own process by its descriptor on `/dev/zero` behind
  `device confirmed: `, and by its mapping and by its ring's registered file behind `name match only: `.
  The line of a ring's slot that shows no name to match came behind those runs. Its rows ran over the trees
  alone, on one aarch64 host (Linux 6.12) as an unprivileged user in a user namespace and a PID namespace of
  that user's session: behind `no name shown: ` the read printed a slot whose text was `/` and one whose text was
  `/\040(deleted)`, and exited 1 beside each; it printed no line
  for a file under a root, for that mark of an unlinked file with a byte behind it and for a last part of
  4,097 bytes, and it printed a ring's file whose path held the words `no name shown:` twice behind
  `name match only: `, with `no?name?shown:` for those words at both places. The read printed a line behind
  `no name shown: ` from a real ring's record 0 times.
  Before
  the script refused another user than root, it ran once for an NVMe namespace, the root volume of that host,
  as an unprivileged user: it printed its two headings, 6,429 error lines and no holder's line, and exited 1.
  As it stands it ran once for that namespace as that user and exited 2 with `must run as root`. It ran 0 times
  as root and 0 times ahead of a bind.
- Step 1's two blocks, step 2's `namei` read and command, and the timeout's reads, as revision 17 writes
  them: they ran on one aarch64 host (Linux 6.12) as an unprivileged user, under bash and, for step 1's
  blocks and the timeout's reads, under dash. The first block, for the volume of that host's own controller,
  printed the controller's line and five device lines, whose names, kinds and hexadecimal numbers equal those
  of step 2's two headings for that controller as the script's heading code prints them; for an absent serial,
  an empty ID, the placeholder as written, an ID of another form and an ID of two lines it printed its `stop:`
  line, and with its paths moved to fixture trees, its `stop:` lines for two controllers of one serial and for
  a controller of two namespaces. The second block, on a host with no guest IOMMU and no VFIO module loaded,
  printed an
  empty class, no parameter, no `vfio-pci` driver and `No such file or directory` for each module's two
  files, under a German locale as well; in a user namespace that maps the user to root, for a manifest that
  approves a loaded module, that module's line, `initstate` and `srcversion`, and for a `module=` line
  outside the name grammar, its `manifest: malformed:` line; for an absent manifest, a manifest of another
  owner and a link to a FIFO, its `manifest:` line, with no open of the FIFO; and in a mount namespace of its
  own with mounts over `/sys/class/iommu` and over a module's directory, one mount line for each, beside the
  planted entry and `srcversion` those mounts show. `namei -l` printed a line of the user's own for each
  directory of a checkout under that user's home. Step 2's command with `{bind_checkout}` at a path that
  holds no checkout printed `sh: <path>: No such file or directory` and exited 127 under bash. The timeout's
  reads printed, for an absent record, the line of `ls` that ends `No such file or directory`, and for a
  record of the user's own, a FIFO, a link and a directory at the record's path, the directory's and the
  entry's own lines, with no open of the FIFO; with the owner tests set to the user's own ID and, under dash
  in a user namespace, the overflow ID as well, for a record of the running boot that names the host's own
  controller, its lines and that controller's `driver` link and `(null)` override; for a record that also
  names an ENI address of no device, that address's two `No such file or directory` lines; for a key of two
  lines, one of them empty, and for values outside the address form, a `not one PCI address` line and no read;
  for a record of another boot, of none or of two `boot=` lines, its `record:` line and no read; for a record
  the user cannot read, its `record: unread:` line and no read; and for a record one byte over the bound and for one in a directory its group can write, the two `ls`
  lines. The blocks ran 0 times
  as root, 0 times with a guest IOMMU, a VFIO module loaded or an unreadable mount table, and 0 times ahead of
  a bind; the timeout's reads ran 0 times beside a running bind, so no run shows an override read held by a
  driver write. The timeout's reads ran 0 times as root, on a record root owns, and for a device on no driver,
  on `vfio-pci` or with an override written.
- Step 1's read of the manifest's owners and its one read of the manifest, and step 2's read of the file-system
  types and its read of the script against `HEAD`: they ran on one aarch64 host (Linux 6.12) as an unprivileged
  user, step 1's block under bash. With the block's owner tests set to the user's own name and ID, the block printed
  the `namei` lines of the manifest's path and its `module=` lines from the one read; for a `module=` line outside
  the name grammar, its `manifest: malformed:` line; for an absent manifest and a FIFO at its path, its `manifest:`
  line, with no open of the FIFO; for a manifest in a directory its group can write, that directory's `namei` line
  with a `w` in the group's place and its `manifest: a name on the way is not root's alone` line, with no read; for
  a manifest the user cannot read, its `manifest: unread: status 1` line and no module line; and for a relative
  manifest path, its `manifest: no absolute path` line and no read. In a user namespace that maps the user to root,
  where `/` reads as the overflow user, the block printed `manifest: a name on the way is not root's alone` for
  every absolute manifest path, and so it did where `namei` was not found and printed no line of a name. The type
  read printed `58465342` for `/` and each name of a checkout on XFS, and, for paths through a relative link, a
  chain of two links, an absolute link and a link whose target ends in a newline, each name up to the link and each
  name of its target, that newline kept; `links: more than 40` behind the error lines of a loop of two links;
  `path: not absolute` for a relative path; `link: unread:` and no further line where `readlink` failed on a link,
  also under `set -e` and where it printed a target ending in `.` before it failed; `1021994` for a tree on tmpfs;
  `9fa0`, procfs's type, for a path under `/proc`; `794c7630` for each name of a checkout in an overlay mounted in a
  user namespace; and for a path that holds no checkout, an error line for each missing name. The `git` read printed
  two equal blob IDs for a checkout at its `HEAD` and for a script as `HEAD` holds it; two different IDs for a
  script edited in the working tree, also where its index entry was marked unchanged, for which `git diff --quiet`
  exits 0, and where a clean filter was configured; one ID for a script replaced by a link to a file of the same
  bytes and for a FIFO at the script's path, which it did not open; and an error line for each command at a path
  that holds no checkout. The block's read of the manifest's file-system types came behind those runs. In the
  block's present form it ran 5 times on that kind of host, as that user, under bash: for `/proc/version`, a regular
  file of root's with mode 444 on procfs, it printed `type: 58465342 /`, two `type: 9fa0` lines and
  `manifest: a name on the way stands on a file system outside step 2's list`, and read no byte of the file; for a
  regular file of root's with mode 644 on XFS it printed one `type: 58465342` line for `/` and for each name and
  read the file; and for a link at the manifest's own name, an absent manifest and a relative path it printed the
  `manifest:` line of each and no `type:` line. They ran 0 times as root and 0 times on a FUSE or network file
  system.
- Step 2's revision read and its blob read of the recorded revision, as revision 39 writes them: they ran once on
  one aarch64 host (Linux 6.12, git 2.50.1) as an unprivileged user, with a clone of the repository as
  `{bind_checkout}` and a `kestrike-bind` built there by the build command of the tool's help. The tool printed
  `kestrike-bind` and the clone's commit and exited 0, and the blob read with that commit printed two equal lines.
  With a revision the clone lacks, the blob read printed `fatal: Needed a single revision` and the file's one
  line. The tool's cases hold its answer, that of a build given no value among them: `unrecorded` in the commit's
  place and exit 1. A case of the readiness words takes the blob read from step 2's Action and runs it as an
  unprivileged user over a repository of its own with inert scripts: it prints two equal lines for the script of
  the revision it is given, and two that differ for the script of another commit and for the script of a commit
  that a replacement ref puts in the given one's place; an error line and the file's one line for a revision the
  repository lacks; and, in a partial clone that lacks the commit's trees, an error line and the file's one line
  with no object fetched. The reads ran 0 times as
  root, 0 times on a host with a bound volume and 0 times ahead of a bind.
- Step 3's read of the inspector's revision, `kestrike-inspect --version`: it ran once on one aarch64 host
  (Linux 6.12) as an unprivileged user, on a `kestrike-inspect` and a `kestrike-bind` of one build by the build
  command of the tool's help, its build line naming both. Each printed its name and the checkout's commit in its
  first line and exited 0. The inspector's cases hold its answer, that of a build given no value among them:
  `unrecorded` in the commit's place and exit 1. It ran as root ahead of the first bind of each of the two runs of 2026-12-28 that the item below on a release of a record whose controller's function has left states, and 0 times behind a bind.
- The Timeout's read, `kestrike-inspect bind-record`, which holds the reads that revision 17 wrote into step 3's
  Timeout: its code stands under `bind/` with its cases, which run it over a planted root and a record that the
  tool's own writer wrote. In those cases a record of the root's boot and instance that names the volume and the
  address given gets the controller's `driver` and `override` lines, and a recorded ENI its two lines only for the
  ENI given; a record of another volume, address, boot or instance, and a record of an ENI alone, get one line and
  no read of a device; a record that lacks a field, one its group can write and an absent one get `record: unread:`
  or `record: none:` and no further read; a state directory its group can write and a relative one get
  `record: refused:`; and a device read that answers as passed its bound gets its
  `no answer inside the read's bound` line, with the reads behind it made. The word ran 16 times on one aarch64 host
  (Linux 6.12, GNU coreutils 8.32) as an unprivileged user, over scratch directories and a scratch record in the
  writer's form that named that host's own NVMe controller. For that record it printed the `record:` line,
  `boot now:`, `0000:00:04.0 driver: ../../../bus/pci/drivers/nvme` and `0000:00:04.0 override: (null)`, the two
  device lines through the tool runner's `readlink` and `cat`, and exited 0; for another volume, another address and
  another boot its one line and no device line; for a record of another format than the build writes,
  `record: unread: Version`; for a record and for a state directory that the group can write, for a FIFO at the
  record's path, which it did not open for its bytes, for a directory with no record and for a relative directory,
  the `record:` line of each; and for a missing option, a volume, an address and an ENI outside their forms and a
  bare word it exited 2 with one line on standard error. Those 16 runs were of the word's first form, which read a
  device's entry with no look at the mount table. In its form from before the `function:` line it ran 10 times on that kind of host, as that
  user, over scratch directories and that scratch record. It printed the same four lines for that record and, where
  an ENI was given, `record: names no ENI: no read of its device` behind them; its one line for another volume and
  for another address; `record: unread: Format("nvme.bdf")` for the record with a second address line of another
  value; `record: none:` for a directory with no record; and `record: refused:` for an absent directory and for one
  its group can write; 2 runs with an argument outside its form exited 2. It ran as root on one host, in those two runs of 2026-12-28, where reads behind a bind printed a `driver:` line that ends in `/vfio-pci`. It ran 0 times beside a running bind, 0 times under a mount over a device's entry and 0 times for a device whose lock a driver write held, so no run shows a cover's `unread:` line or a read that passed its bound on a host. In the form that names a record's format, the word ran in one case of the
  crate's CLI cases on one aarch64 host, over a scratch record whose one line named the format behind the
  formats the build reads: it printed `record: unread: OtherVersion { record: 6, build: 5 }`.
- The series of starts and its rule (step 3's Deviation): the rule's rows are the crate's two readings,
  `Host::registered_through` and `Host::opened_through`, in a test build, called in the order of
  `Host::check_unused`, on one aarch64 host (Graviton4 with 32 vCPUs, Amazon Linux 2023, Linux 6.12), over a planted
  table of 400 sleeping processes with 8,800 descriptors in a PID namespace made for each row, where a ring
  reading's window lasts 146 to 148 ms. No row is a bind, and none ran as root: the capability test was planted to
  pass. A sampler that starts no task read the `processes` line each 10 ms over 20 s ahead of each of 12 rows, with
  other work on the host beside 3 of them. With a longest span with no start of 290 ms and above the check answered,
  2 rows of 2; below 140 ms it was refused, 2 of 2; between them it answered in 7 rows of 8, in 2 to 38 s. So the
  rule decides 4 of its 12 rows. The share of readings 100 ms apart with no start sorted none of them: the three
  refused rows read 0.015, 0.175 and 0.185, and answered rows read 0.000, 0.035, 0.055 and 0.140; beside 10 starts
  at once each 200 ms the share read 0 of 200, and the check answered in 2.1 to 3.5 s, 3 rows of 3. One check moved
  the host's count of starts by 388 to 490 on that table with no starter beside it. The word,
  `kestrike-inspect bind-starts`, in its present form, which reads the clock on both sides of each reading and holds
  `stat` to the mount table at each, ran 5 times on one aarch64 host (Linux 6.12) as an unprivileged user, beside
  that host's own starts, each with `--ran 44.1 --span 5`. Each run took 494 readings over 5,000 to 5,005 ms. Alone,
  in 3 runs, it counted 84 to 100 starts, and printed longest spans of 890 to 992 ms and
  `span: at twice the window or above` against a window of 147 ms. Beside a shell loop that started a task each 130
  ms it printed 121 ms and `span: below the window`, and beside one each 250 ms, 242 ms and
  `span: between the window and twice the window`, 1 run each. With a time under 30 seconds, a span of 0 and no
  time, in 4 runs, it exited 2 with one line on standard error. In its first form, which read the clock behind each
  reading alone and `stat` with no look at the mount table, it ran 5 times the same way, with 497 readings over
  5,009 ms in each. Its cases run the series over a planted `stat` with a scripted clock: an unchanged count gives a
  span of the series' whole length; a count that moves at two readings gives the starts between them and the longest
  span up to the reading ahead of each move; the time the clock shows between a count and the reading of the clock
  behind it is in no span; a `stat` under a mount, above 16 MiB or at a FIFO gives no count; and a wait that fails
  ends the series with the wait's own error. It ran 0 times as root, 0 times on a cache host, 0 times with its
  default span and 0 times behind a refused bind: no row pairs the word's span with a bind's answer, and the rule's
  rows used another sampler than the word.
- The metadata read (step 1): its command ran once on one aarch64 host (Linux 6.12, curl 8.21.0, bash 5.2), an
  instance of the provider, as an unprivileged user in the host's own network namespace, and printed `200` and
  `exit 0`. Its second request, sent with another token than the service gave, ran once there and printed `401`. In
  its first form, which gave the token's header to the second `curl` as an argument, it ran once there and printed
  the same two lines. It ran 0 times as root, 0 times on an instance whose metadata endpoint is disabled, 0 times
  from a shell behind more hops than the hop limit and 0 times ahead of a bind: no run shows the `curl: (22)`,
  `curl: (28)` or `curl: (7)` line that step 1's Deviation names, and that a disabled endpoint answers `403` and
  that an answer past its hop limit is not delivered is the provider's documented behavior, with 0 runs here.
- The grown volume (step 3's Deviation): that an attach refuses with `SpdkAttachError::Geometry` where the
  namespace's sector size or capacity differs from the record's, and ahead of its connect, with no read of the
  namespace, where the record's own sector size and capacity are a geometry no attach accepts, is the driver's
  code, which scripted cases of the
  storage tests hold, and the line a `kestrike-soak` run prints for it is the report's code, which its cases hold
  for other refusals. That a release compares neither of the two is a reading of the binder's code. The repository
  records 0 volumes grown behind a bind, 0 such refusals read on a host, and 0 releases or binds behind one.
- The held directory, the guarded rollback, the count's comparison, the session's renewal and the wait's clock
  (What the code does, and the items on the two listing lines and on the metadata in step 3's Deviation): each
  is the binder's code, which cases of the bind tests hold on a fixture whose sysfs is a directory tree, whose
  kernel is a stand-in and whose metadata service is a table or a loopback server. There a directory renamed out
  of the tree stands for a function that left the bus. The repository records 3 binds on a host by a build that
  holds the five, in the run of 2026-12-28 that the item below on a release of a record whose controller's
  function has left states, and that run read none of the five apart. It records 0 writes through the directory
  of a function that a host removed, 0 sessions renewed against the instance metadata service and 0 hosts that
  ended the tool's wait early. That a process with no privilege moves
  the count of device events ran three times on one aarch64 host (Linux 6.12): `unshare -Urn true` as a user
  with no capability moved `/sys/kernel/uevent_seqnum` by 3 each time, and two seconds with no command moved it
  by 0.
- The custody notices (step 4; step 3's Rollback): that an owner's refused attach parks under
  one of the three lines, and an attach that unwinds under the fourth, is the code of `attach_or_hold`, which scripted cases of the storage tests hold. That
  a park of the storage side attempts its notice again 60 seconds behind the return of each attempt, a
  refused one among them, is the code of `hold`, which one scripted case holds over a stream that refuses its
  first write, with
  no real wait: no case waits a period, and none reads a later attempt on a process's own error stream. The
  repository records 0 runs on a device in which an owner printed one of the three lines, 0 runs in which
  a failed write cut one short, 0 runs in which a second notice of a parked owner was read, 0 runs of step 4
  and 0 hand-backs by step 1's Rollback. Step 4's read of the lock's holder, in its present form, which reads
  the device of its key from the lock file's mount and prints the status of each of its two reads, ran on one
  aarch64 host (Linux 6.12, util-linux 2.37.4, GNU coreutils 8.32, bash 5.2) as an unprivileged user, against
  two scratch files on one XFS file system. Over a file that stands the two reads printed `findmnt 0 259:1`
  and `stat 0` with one number, and the key printed whole, as `103:01` and the inode. Over a path that does
  not stand they printed `findmnt 1` with no pair, and an error line and `stat 1` with no number, and the key
  then printed as `00:00:`. The lookup printed no line and exited 1 while no process held the file's lock, and
  one line, of the process that held it, at status 0 while a background `flock` held it. Its check of the
  lock table, in its present form, whose one status is that of the scan of the mount table and the read of
  the lock table together, ran on one aarch64 host (Linux 6.12, GNU Awk 5.1.0, GNU coreutils 8.32, bash 5.2)
  as an unprivileged user, in refusing outcomes alone. That host's mount table names `/proc` twice, so the
  check printed two lines of `/proc proc` and `locks 0`. Over a path that does not stand, in the mount
  table's place, the scan printed an error line and the check `locks 2`. With `exit 1` behind the print in
  the `awk` program, which makes a scan that ends at status 1 behind its first row with no error line, the
  check printed one line of `/proc proc` and `locks 1`. Over a path that does not stand, in the lock table's
  place, behind a scan that succeeded, it printed an error line and `locks 1`. The check's earlier form,
  whose status was the read's alone, printed `locks 0` over each of those two failed scans on that host.
  That earlier form had run on the hosts of the read's two forms, each time in
  one outcome, the refusing one: each host's mount table names `/proc` twice, so the check printed two lines
  of `/proc proc` and `locks 0`, by which those lookups are reads that show nothing. No run shows the check's
  one line and `locks 0` of a host's own table, and none a covered
  `/proc/locks`: the host of the present form refuses a user namespace, so no table that names `/proc` once
  was made there. The check ran 0 times as root. The read ran 0 times as root, 0 times on the lock file of a state directory, 0 times beside
  an owner's process or a soak run, and 0 times on an overlay mount. In its earlier form, which took the
  device and the inode from one `stat` and built the key from that device number, the `stat` ran on one
  aarch64 host in both outcomes, and its key printed whole there. The forms step 4
  names for `ps`, its heading alone at
  status 1 for a PID that is gone and no heading for a PID list it cannot parse, ran on the host of that
  earlier form
  (procps-ng 3.3.17).
- The read of the lock file's descriptors (step 3's Deviation): it ran on one aarch64 host (Linux 6.12) as an
  unprivileged user, against a scratch file of that user. Beside one process of that user that held the file
  by a descriptor it printed that descriptor's line and no other, alone and at the head of a pipeline; with
  no holder it printed no line. Those runs dropped the read's errors and printed no status. As it
  stands here, with its errors kept and its status printed, it ran 6 times on aarch64 hosts
  (Linux 6.12, GNU findutils 4.8.0) as an unprivileged user, in a PID namespace of that user's
  session, against a scratch file of that user and on no host of the product: beside one process that held the file by a
  descriptor it printed that descriptor's line and `exit 0`, with no holder it printed `exit 0`
  alone, and for a file with no entry it printed an error that ends `No such file or directory`
  and `exit 1`. With one more start behind the pattern, the `fd` directory of a PID that no
  process held, it ran 3 times on one of those hosts: it printed an error of `find` that names
  that start and ends `No such file or directory`, the holder's line where one stood, and
  `exit 1`. With
  `-ignore_readdir_race` ahead of its tests, in 2 runs there, `find` printed the same error and
  `exit 1` for such a start, so the read keeps its form and the text says which error lines
  leave it made. It ran 0 times as root, 0 times on the lock file of a state directory and 0
  times beside a process of another user. The listing ahead of it,
  `ls /proc/[0-9]*/task > /dev/null; echo "exit $?"`, ran 4 times on those hosts as an
  unprivileged user and printed `exit 0` alone, 2 times with one more path, the task directory
  of a PID that no process held, where it printed an error that ends
  `No such file or directory` and `exit 2`, and 2 times in its form over a scratch tree of
  two process directories: with the task directory of one made unlistable, the pattern expanded
  to the other's descriptor directory alone, with no word, and the listing printed an error
  that ends `Permission denied` and `exit 2`; with both listable it printed `exit 0` alone. It
  ran 0 times as root. Beside a loop that started one process behind another, the read ran in 3 series of 40
  on one aarch64 host (Linux 6.12, GNU findutils 4.8.0) as an unprivileged user, in a PID namespace of that
  user's session, against a scratch file that one process held: 9, 10 and 9 reads printed no error line and
  `exit 0`; 31, 30 and 31 printed error lines of `find` that each named a path under `/proc/<pid>/` and ended
  `No such file or directory`, and `exit 1`; 0 printed another error line; each printed the holder's
  descriptor. The read of the three programs, with no such process on that host, printed its heading alone
  and exited 1.
- The two reads of a volume that a record names as bound (step 1's Deviation): the first, the addresses on
  `vfio-pci`, ran on one aarch64 host (Linux 6.12) as an unprivileged user, under bash and under bash started
  as `sh`, over a staged tree shaped as `/sys`, on no host of the product. With one address under `vfio-pci`
  it printed that address and `on vfio-pci`; with no address under `vfio-pci`, and with no `vfio-pci`
  directory, it printed no line, each time with status 0. The second is the inspector's read: its line
  `record: names address <address>, not <address>: no read of a device` behind a record of this instance and
  boot that names the volume is the one its case holds (`bind::record_reads_tests`), and no run made that
  read over a record of a bind. Step 1's first block ran over
  the same tree: for a volume whose controller stood under no name of `/sys/class/nvme` it printed
  `stop: no controller carries the serial`, behind a `grep:` line where the tree held no controller, and its
  `echo` line run apart from the block printed `controller:  namespace:  address: device driver: ` with exit
  status 0. The reads ran 0 times as root and 0 times on a host with a bound volume.
- The read of the lock's holder (step 3's Deviation): in its present form, which takes the device of its key
  from the lock file's mount, its three commands ran on one aarch64 host (Linux 6.12) as an unprivileged user,
  once each against a scratch file on XFS, on tmpfs and on an overlay mount over a lower directory on XFS and
  an upper directory on tmpfs, the overlay made in a user namespace of that user. Beside one open file that
  held the file's lock it printed that lock's line in each of the three, with the device's two numbers and the
  inode; for a second file of each that no process locked it printed no line. On the overlay mount the key of
  the read's earlier form, built from the device number `stat` prints, matched no line beside that holder; on
  XFS and on tmpfs it matched the same line. The read of a soak run's environment, in its present form, which
  selects the variable ahead of the line breaks, ran once on that host as that user, against a process started
  with `KESTRIKE_MAPPINGS` and a second variable whose value holds a line feed and the same name behind it: it
  printed the one line, where the earlier form printed two. In its earlier form, with the key built from the
  device number `stat` prints, the three commands ran 5 times more on one aarch64 host (Linux 6.12), as an
  unprivileged user, against a scratch file on XFS: with no holder they printed no line, beside one holder its
  line, which begins with a number, a colon and `FLOCK`, and beside that holder and a second process that
  waited for the lock the holder's line and a second line with `->` between the number and `FLOCK`, which bore
  the waiter's PID. The reads ran 0 times as root, 0 times beside a lock of another kind, 0
  times on the lock file of a state directory, 0 times on a `kestrike-soak` process and 0 times beside a lock
  of a file with the same inode number on another file system.
  The listing that an escalation of a client's hold carries, `ls -ln` of the directory, ran 2 times
  on that host, as that user, over a scratch directory, and printed a line for each entry with its
  owner and its group as numbers. It ran 0 times on a state directory and 0 times as root.
- The read of the user's inotify instances (step 3's Deviation): its `find` ran once on one aarch64 host
  (Linux 6.12), as an unprivileged user with that user's name in place of `root`, and printed a count beside
  each of that user's three processes that held an instance, with an error line for each process of another
  user; with `root` it printed no count there, since that
  user lists no descriptor of a root process. It ran 0 times as root and 0 times behind a refused bind. The
  line itself is held by a case that has the kernel refuse the instance with each of the three errors, where
  the bind wrote no driver attribute.
- The reads of a client (Entry conditions; step 3's Deviation and Rollback): they ran 0 times on a
  client. No run has read a client's journal or a line of a park, and no run has applied the Entry
  conditions' rule on a host that runs a client. That a start takes the lock of its mappings'
  directory ahead of its read of the mappings, that a
  start refuses mappings that record a storage controller, that a park follows at most one attempt
  at its line, that the second line follows an attempt at the `end` record where the starter did not unwind, that a
  `kestrike-client` start which returns with its release held ends its process with status 1, that
  the first line does not show a device that failed to prove its stop and that the second does not
  show a broken host are a reading of the program's code. 0 parks were
  read on a host. The forms of the reads ran on aarch64 hosts (Linux 6.12, systemd 252), as an
  unprivileged user, on no client. `ps -C` with
  `-o pid,user,lstart,args` ran 9 times, 5 of them with `-ww`: beside a process of a named program
  it printed that process's line and exited 0, for a process started under another argument 0 it
  printed the line by the executable's name, for a process that had ended and was not reaped it
  printed the program's name in brackets, and with no such process it printed
  its heading alone and exited 1. `ps -C` with `-o pid,user,lstart,comm`, the read of the
  processes with no argument, ran 9 times, 4 of them with `-ww`, on one aarch64 host (Linux 6.12,
  procps-ng 3.3.17), as an unprivileged user in a user namespace and a PID namespace of that
  user's session: beside a process of a named program it printed its heading and that process's
  line, which ends in the program's name with no argument, and exited 0, for a process that had
  ended and was not reaped it printed the program's name and `<defunct>`, and with no such
  process it printed its heading alone and exited 1. `ps -ww -o pid,user,lstart,args -p` ran 4
  times, for processes of that user, and printed each line: for a process started under an
  argument 0 that held a blank and the word `check`, with `serve` as its second argument, it
  printed that argument 0 and then `serve`, so `check` stood as the first word behind the
  program's name. The read of a process's verb,
  `LC_ALL=C sed -z -n '2{l;q}' /proc/<pid>/cmdline; echo`, ran 9 times on that
  host (GNU sed 4.8), as that user, on a copy of `tail` under a scratch name and on no client:
  for a process whose second argument was `serve` it printed `serve$`, 3 times, one of them for
  the process whose argument 0 held the word `check`; for `check` it printed `check$`; for a
  second argument that held a blank it printed both words on one line; for one that held a line
  feed it printed one line with `\n` between the two words, and for one that held a carriage
  return one line with `\r` there; for a process that had ended and was not reaped it printed an
  empty line; and for a PID that no process held it printed an error that ends
  `No such file or directory` and an empty line. Behind the `$` the read writes a NUL byte,
  which a terminal does not show. `ps -o pid,user,lstart,comm -p` ran 3 times on one aarch64
  host (Linux 6.12, procps-ng 3.3.17), as an unprivileged user: for a process of that user it
  printed its heading and one line that ends in the program's name with no argument, and for a
  PID that no process held it printed its heading alone and exited 1. The journal read by unit
  ran 5 times, for other unit names, as an unprivileged
  user, who may not read the system journal: each run printed `-- No entries --` and exited 0, 2 of
  them behind a hint on the error stream that such a user sees no line of the system, so no
  run has shown a line of a unit. The two reads of the records ran 3 times each without
  `LC_ALL=C`, over scratch
  records in the writer's form. Beside a `ready` record alone the first printed that record's
  `run` line behind its path, and each printed an error that ends `No such file or directory` for
  the `end` record; beside both records the first printed one line for each, and the second
  printed `held=none`, and `held=HeaderPool` for a record that named that stage.
  As they stand here, under `LC_ALL=C`, the first ran 7 times and the second 7 times on one
  aarch64 host (Linux 6.12, GNU grep 3.8), as an unprivileged user, over scratch records, one
  of the second's runs with `LANG=de_DE.UTF-8` in its environment: they printed the same lines,
  and for a name that was a link to no file the first printed the error that ends
  `No such file or directory`, as it does for a name with no entry. The read of a record's last
  bytes, `LC_ALL=C tail -c 64 <record>` through `LC_ALL=C cat -A`, joined by a pipe, ran 16 times on one aarch64 host
  (Linux 6.12, GNU coreutils 8.32), as an unprivileged user, over scratch records in the
  writer's form, one run with `LANG=de_DE.UTF-8` in its environment. For an `end` record with
  its last pair it ended in the line `ok=true$`, or `ok=false$`, and for a record of the one
  line `ok=true` it printed that line alone. For one cut behind an earlier pair it ended in that
  pair's line; for one with no line feed behind its last pair, and for one cut inside that pair,
  the last line bore no `$`; for one with a pair behind `ok`, with a carriage return ahead of
  the line feed, or with `ok=true` at the end of a longer line, the last line was another than
  `ok=true$`; for a last line longer than 64 bytes it printed that line's last 63 bytes and
  `$`; and for an empty record it printed nothing. For a `ready` record it ended in the line
  `us.Burst=88$`, for one cut behind an earlier pair in that pair's line, and for one with no
  line feed in a line with no `$`. For a name with no entry it printed an error that ends
  `No such file or directory`.
  `LC_ALL=C ls -la` ran 8 times there (GNU coreutils 8.32): for a directory it printed the line
  of `.` and one line for each entry, a regular file by a line that begins with `-`, a FIFO by
  one that begins with `p`, a link by its own name with `->` and its target, whether
  or not the target stood, and for a path with no entry an
  error that ends `No such file or directory`, with exit 2. With its status printed behind it,
  by `; echo "exit $?"`, it ran 7 times on one aarch64 host (Linux 6.12, GNU coreutils 8.32),
  as an unprivileged user in a user namespace and a PID namespace of that user's session, over
  scratch directories: for a directory with two records and for one with none it printed the
  line of `.`, a line for each entry and `exit 0`; for a directory that its user could list and
  whose entries it could not read it printed an error that ends `Permission denied` for each
  name, a line for each name with `?` in the place of every field, a record's line still
  beginning with `-`, and `exit 1`; and for a path with no entry it printed an error and
  `exit 2`. The filter `sed 's/ -- .*/ --/'`
  ran 2 times there (GNU sed): over four sample lines it cut the one line that held words
  behind `--` to end in `--` and left the others as they were, and behind the read of the
  processes, with no client on the host, it printed the heading alone.
  `readlink` of a process's `exe` link ran 9 times: 7 runs printed
  a program's path, and for a process that had ended and was not reaped and for a PID that no
  process held it printed nothing and exited 1. `ps -o unit= -p` of a process ran 9 times there (procps-ng 3.3.17): for process 1 it
  printed `init.scope`, for a shell that a service started that service's unit, and for a number with no
  process nothing, with exit status 1. Each of these reads ran 0 times as root.
- The reads of a name match (step 2's Deviation): `stat -c '%F %t:%T'` ran 8 times on one aarch64
  host (Linux 6.12), as an unprivileged user. On the node of that host's own NVMe namespace, whose `dev` in
  sysfs reads `259:0`, it printed `block special file 103:0`, the entry the script's second heading holds for
  such a node, and on a loop device's node `block special file 7:0`. On `/dev/zero` and on `/dev/full` it
  printed `character special file 1:5` and `character special file 1:7`, on a regular file named as a
  namespace, by a relative path and by a path from `/`, `regular file 0:0`, on a link `symbolic link 0:0`,
  and on a path that leads to no file an error, with exit 1. It ran 0 times as root, 0
  times on a path taken from a line of the read, and 0 times for a file that a process in another mount
  namespace holds. The read of a mapping itself, `stat -L -c '%F %t:%T'` on an entry of `map_files`, ran
  once on that host, as that user, on a mapping of a process of that user: the kernel refused it with
  `Operation not permitted`, as it refuses a caller without `CAP_SYS_ADMIN` and `CAP_CHECKPOINT_RESTORE`,
  and the entry's name was the range as `maps` printed it. It ran 0 times as root. Those reads carried no
  `LC_ALL=C`. With it, in a shell whose locale was German, `LC_ALL=C stat -c '%F %t:%T'` ran 5 times on an
  aarch64 host (Linux 6.12), as an unprivileged user. On that host's own NVMe namespace node, on
  `/dev/zero` and on a regular file it printed `block special file 103:0`, `character special file 1:5`
  and `regular file 0:0`, where the same three reads without it printed each type in German words. On a
  path whose directory was a link to another directory it printed `regular file 0:0`, the type of the
  file under that other directory, and on that link itself `symbolic link 0:0`: the read follows a link
  in a directory above the path's last name, and none at the last name. In that
  shell `LC_ALL=C stat -L -c '%F %t:%T'` on an entry of `map_files` ran once, on a mapping of a process of
  that user: the kernel refused it, and the error ended `Operation not permitted`. The read of a task's
  mount namespace ran on that host, as that user: for two tasks of
  that user's session each `readlink` of the task's `ns/mnt` printed the value that
  `readlink /proc/self/ns/mnt` printed, for one task in a mount namespace that `unshare` made for that user
  it printed another value, and for a task that had ended it printed nothing and exited 1. It ran 0 times
  as root. The read of whether a task stands ran on an aarch64 host (Linux 6.12), as an unprivileged user:
  for a task that had ended, whose `readlink` printed nothing, `ls -d` of its directory printed an error
  that ends `No such file or directory`, and for a task that stood it printed the directory. No run has
  read a task that stands and whose `ns/mnt` the kernel refused. The read of a wrapped line from a file of the step's output ran 0 times.
  The read of `/run`'s owner and mode ahead of it, `LC_ALL=C stat -c '%u %a' /run`, ran once on an
  aarch64 host (Linux 6.12), as an unprivileged user in a user namespace of that user's session, where
  it printed `65534 755`. It ran 0 times as root.
- The read behind `AlreadyBound` (step 3's Deviation): no run has made it behind that refusal. That the refusal
  comes ahead of the checks of the devices, names the state directory and the requested volume and leaves the
  record's bytes as they stood is the binder's code, which cases of the binder's tests hold over a fixture; 0
  refusals were read on a host. The read is the Timeout's read, whose runs stand above: reads of the two runs of 2026-12-28 stood behind a bind and printed the four lines of a bind that stands in the form from before the `function:` line; none was behind this refusal, and none shows the six lines that a bind with an ENI had in that form. The release of a record of another boot, which
  that item names behind the read's line `record: of another boot`, ran in the binder's cases over a fixture host,
  where it cleared the record of a volume, of an ENI and of both and kept the record under each failed condition,
  and on one host, in the two runs of 2026-12-28 that the item below on a release of a record whose
  controller's function has left states, where it refused and where it cleared the record. Entry 1's
  release behind a kept `mappings failed` line, its reading of a record of another boot with no kept output
  and entry 2's second read rest on the binder's code alone: the repository records 0 runs of them on a
  host.
- The kept staging entry (step 3's Deviation) and the upgrade's move ([step U1](#step-u1-move-an-earlier-builds-record-before-an-upgraded-process-first-takes-the-directorys-lock)): the repository
  records 0 runs of `kestrike-bind --move-kept` on the state directory of a bound volume, on a `soak-store`
  that a soak wrote or on a client's state directory, 0 runs as root, 0 runs over an entry of another user,
  0 runs across a power cut and 0 runs of an install of upgraded binaries behind it. Its cases ran as an
  unprivileged user on scratch directories of one aarch64 host (Linux 6.12): over the library's entry and
  through the built binary they hold the three exit statuses and their lines, a name with a byte outside
  UTF-8, an empty file, a directory, a FIFO with no writer, a socket and a link, a taken `.legacy` name, a
  lock that a second process holds, an entry replaced behind its pin, a rename and a sync that fail, and a
  kill ahead of the rename, ahead of the sync and behind it, and that a staged watermark which the store's
  own sweep removes stays for that sweep. The case of an entry of another user needs a
  user that can give a file away, and did not run. The cases of the kept line hold the line that
  `kestrike-bind`, `kestrike-soak` and `kestrike-client` print. That no staging sweep removes an entry
  under a name that ends in `.legacy`, and that no open of `kestrike-bind` or `kestrike-client` refuses for
  one, is a reading of the staging-name match (`staged_record`) and of the sweep that acts on its matches
  alone (`swept`); a case holds that a second run of the command leaves such an entry.
  That a `kestrike-soak` run's receipt check follows a link at every name of `soak-store` and under the two
  prefixes is a reading of the check's code (`Locked::open_receipt`); 0 such refusals were read on a host. The
  order of a kept line and the tool's `bound` or `released` line is the code of the tool's `ended`, which
  cases beside it hold; 0 kept lines were read on a host. That a kept line ends at its cause and names no
  step where the tool did not hold the entry to its directory's mount is the code of the kept line's display
  (`Located`), which cases of the sweep's and of the soak store's tests hold: for the sweep of a staged
  watermark whose log a mount covers and of a file mounted at the watermark's staging name, each in a user
  and mount namespace on a host that admits one, and for an entry whose mount comparison fails with a
  planted error; the repository records 0 such lines of `kestrike-bind`. The four ends of a kept line behind
  `kestrike-soak: soak watermark:` are held by cases of the soak store's tests, which read the printed line
  and the unchanged bytes of both files over a version 4 header, a planted error of the watermark's read and
  a planted failure of its mount comparison. The repository records 0 failed reads of a `watermark` on a
  device, 0 runs of a binary of another watermark version over a kept stage, and 0 of the operator's acts on
  such a line. No run recorded here shows the processes that the
  Entry conditions name taking the directory's owner lock, or a kept line of `kestrike-soak` or of
  `kestrike-client`, on a host.
- The classes of a configured ENI (step 3's Deviation): the repository records 1 run in which an ENI that a
  network service had configured, taken out of that service, stayed free of the three classes. It was made on
  2027-01-01, on one virtualized `i9g.24xlarge` instance (aarch64, Linux 6.12.115, no IOMMU shown to the guest)
  under Amazon Linux 2023 with `amazon-ec2-net-utils` 2.7.7 and systemd 252, on a host that served no binding,
  with a `kestrike-bind` built at the commit `a131ec793089` from a tree with local changes. The ENI held one
  IPv4 address, its peers stood in its subnet, and no owner ran. The two acts of the section on an ENI that the
  image's network service configures kept the classes away. The service's work counted as finished behind an act
  once `udevadm settle` had exited 0 and two periods of the refresh timer had passed; `networkctl list` then
  read `unmanaged` for the device behind the file, and the three units read `masked` and `inactive` behind the
  mask. The file was written first with a mode that the service could not read: the reload exited 0 and the
  device stayed `configured`. Behind both acts 3 binds and 3 releases of the ENI exited 0, each at one try and
  with no entry removed ahead of it, one pair of them behind a reboot, and every read of
  `ip route show table all` and `ip rule show` of both families found the three classes empty.
  `networkctl renew` exited 1, since the service holds no lease of such a device, and `networkctl reconfigure`
  wrote nothing. The run had asked ahead that every bind exits 0, and one did not: the first one behind the
  reboot was refused ahead of any claim with `Eni(NextHop(..))` and four peers whose hosts were being stopped.
  The same bind with two of the peers, on a host that was up, exited 0; the cause was not traced. The run shows
  nothing of an owner over such an ENI, of an ENI with several addresses, of a subnet with IPv6, of a peer
  behind the subnet's router, of a device that returns under another name or of an upgrade of the package. A
  further run is a validation that `{escalation_owner}` orders on a host that serves no binding, and no act of
  step 3 on the host that refused, with the two acts and the same readings behind each bind, each release and a
  `networkctl reconfigure`. The account of the package's three files in that section is a reading of
  `amazon-ec2-net-utils` 2.7.7 on an aarch64 host under Amazon Linux 2023 (systemd 252). While the interface is
  on `vfio-pci` it has no network device, and a listing that fails there shows nothing. A pass of it, in which
  the bind and the release succeed and every class reads whole and empty at each read, bears on a refusal that a
  class explains, for that image, package, service and configuration alone, and takes effect through a revision
  of step 3. A returned entry, an unread class or a failed act leaves the escalation open.
- A release of a record whose controller's function has left (step 3's Rollback), which
  [RB-retirement step 7](RB-retirement.md#step-7-detach-a-stray-attachment-that-no-entry-binds) names with
  `--volume` and `--detached`: it ran once on a host, on 2026-12-28, as a rehearsal outside a run of either
  runbook, on one virtualized `r8g.2xlarge` instance (aarch64, Linux 6.12.115, `/sys/class/iommu` with no
  entry) that served no shard, with `kestrike-bind` and `kestrike-inspect` of the commit `2840c33ef7b7`, which stands on a branch and not in this file's history: this revision's skip makes further checks, among them that the mount table's parent links place the `sysfs` mount at `/sys` above every other mount there (`Host::whole` in `bind/identity.rs`), and the run shows nothing of it. `{runbook_owner}` approved the run. The one who ran it wrote neither runbook nor the list of the run's
  commands, and nobody observed it beside him: its record is two logs, of the provider's calls and of the
  instance's shell, kept outside this repository. The volume was one gp3 volume of 1 GiB, whose controller
  showed the model `Amazon Elastic Block Store` and the pair `1d0f:8061` at `0000:23:00.0`. The bind took no
  ENI, was made with `--allow-no-iommu`, printed `bound` and exited 0, and the record's read printed
  `eni.id=none` and the controller on `vfio-pci`. The volume's listing showed one attachment, `attached`,
  ahead of the detach, and `available` with no attachment 12.3 seconds behind the call, read every 5
  seconds; the detach took no force. Behind it the record condition's read of RB-retirement step 7 exited
  0 and printed the `record:` line of the running boot and, for the address, a `driver:` and an `override:`
  line that each held `unread:` and ended in `No such file or directory`. A second volume then stood at the address and was detached as well, as the refusals below state: the address that the release met was last left by a controller on `nvme`, 17 seconds ahead of the release by that volume's listing, and the same read, made again behind that detach, printed the same lines. The release printed `skipped the controller 0000:23:00.0, whose PCI function has left the host, and removed the record` on
  standard output and exited 0, 9 milliseconds behind its start, and the state directory then held
  `bind.lock` and no `mappings`. Ahead of it 2 releases of the same command refused, each with exit status 1
  and the one line `kestrike-bind: NotRecorded(...)` on standard error, with no `cause:` and no `remedy:`
  line, and each left the record's SHA-256 as it was: 1 ahead of the detach, over the bound controller,
  which stayed on `vfio-pci`, and 1 behind the detach, once a second volume was attached and the provider
  placed its controller at the same address, where it stayed on `nvme` with the override `(null)`. Behind
  the skip, 1 bind of the volume attached again and 1 release with no `--detached` over its record printed
  `bound` and `released`, and the controller stood on `nvme` again. The run then left a record behind a
  reboot: a bind, a detach with no release, one `sync` and one reboot, behind which the record stood with
  the same SHA-256 and the address was empty. There 2 releases, 1 with `--detached` and 1 without, each
  printed `kestrike-bind: Mappings(Boot)` and exited 1, with a `cause:` line that the release read no PCI
  pair and no driver at the address and a `remedy:` line that leaves the record in place, and
  `kestrike-inspect` printed `record: of another boot: no read of a device` at exit 0. The second volume,
  attached then, took the same address on `nvme`, and 1 release of the first volume with `--detached`
  printed `cleared the record of the earlier boot <boot>` and exited 0, with the record gone and the second
  volume's controller on `nvme` with the override `(null)`. In the whole run: 3 binds, each `bound`; 7
  releases, of which 1 skipped, 1 printed `released`, 1 cleared and 4 refused; 4 attaches, each under one
  device name and each at `0000:23:00.0`; and 4 detaches, 2 of them with the controller on `vfio-pci`. The
  repository records 0 runs of that release over a record that names an ENI, 0 with a function on `vfio-pci`
  or on no driver at the address behind the detach, 0 behind a forced detach, 0 on a host with a guest
  IOMMU, on a bare-metal instance or of another kind than `ebs`, 0 beside an owner, a client or a soak, and
  0 by RB-retirement step 7's own text: its detach, its two persons and its session of the instance were
  no part of the run, and neither were steps 1 and 2 of this runbook. In that run no attach under another
  device name was made, and
  `kestrike-bind --earlier-boot` ran 0 times over the record that the reboot left. One `sync` stood ahead
  of the reboot, so the run shows nothing of a record that had not reached the disk. That run's build
  refused at the empty address behind the reboot. A second run on the same instance that day, with both
  tools of the commit `4c7ce759dede`, which stands on a branch as well, lacks the same check, clears such a record under `--detached` and prints an earlier
  wording of the `remedy:` lines than this revision states, ran the clear once and
  its refusal once. For the clear: a
  bind, a detach with no release and a reboot, behind which the address was empty and the record's SHA-256
  as before; a release with no `--detached` printed `kestrike-bind: Mappings(Boot)` and exited 1 with the
  record kept, and the release with `--volume` and `--detached` printed
  `cleared the record of the earlier boot <boot>` on standard output and exited 0, 9 milliseconds behind its
  start, with `bind.lock` and no `mappings` behind it. For the refusal: over a record of the boot before,
  with the recorded address empty and the record's volume on `nvme` at another address, the release with
  `--detached` printed `kestrike-bind: Mappings(Boot)` and exited 1, its `cause:` line named that other
  address as the controller that carries the recorded serial, its `remedy:` line named `--earlier-boot`,
  and the record's SHA-256 and that controller's driver stayed as they were. One bind with `--earlier-boot`
  and the record's volume then printed the cleared line and `bound`, exited 0 and left a record of the
  running boot at that address, and one release with no option printed `released`. That run then bound
  two volumes for two owners, each command with the other's directory. Behind one stop with a start of the
  instance each volume stood at the other's address. Each owner's bind with `--earlier-boot` refused with
  `OtherOwner`, with its first line alone, and kept both records; one owner's release then printed the
  cleared line, and both owners bound. That build's consult compared addresses. The consult by serial and
  ENI ID (The bind at boot) ran on that instance later that day, with both tools of the commit
  `a2b876ed63a0`, which stands on a branch and not in this file's history: 10 binds, of which 7 printed `bound` and 3 refused, 4 releases, each `released`, and 2
  reboots. Two owners bound a volume each, and a reboot with two attaches in the other order left
  each volume at the other's address. Each owner's bind with `--earlier-boot`, with the other's directory
  listed, then printed the cleared line and `bound` and exited 0, with no release ahead of it and the
  other's record as it was. Ahead of them a bind of the first owner's volume in a third, empty directory
  that listed that owner's directory printed `kestrike-bind: OtherOwner { .. }` with the address the volume
  stood at and exited 1, with a `cause:` line that named that owner's record as one of the earlier boot, a
  `remedy:` line, and no record in the third directory. The same bind refused with `identity: not-found`
  while that volume stood bound, and with `OtherOwner` and a `cause:` line that named the record as one of
  the running boot once the bound volume was detached and attached again and stood on `nvme` at the
  recorded address. Behind the second reboot the second owner bound its volume at the address that the
  first owner's record of the earlier boot named and released it with that directory listed, each at exit
  0 with the first owner's record as it was, and the first owner then bound over its record at another
  address. No run on a host shows a release that the address of such a record refuses, a release that
  passes such a record with its device back on its kernel driver, a release beside an earlier record
  of its own device, a clear beside a record of the running
  boot, a swap that a stop with a start made under this build, an ENI or a
  record of another instance; cases of `bind/attachment_change_tests.rs` hold the first four on the
  bind module's fixture. In that
  day's runs each of 20 attaches to the running instance took the first free of two addresses, whatever
  its device name: 14 took `0000:23:00.0` with no other spare volume attached, and
  6 took `0000:22:00.0` while `0000:23:00.0` was held. Two reboots, with three and with two volumes
  attached, moved no address. A stop with a start moved an address in 3 of 3 stops, and in 2 of them two volumes took each
  other's address. Each other end of that
  release rests on the cases of `bind/attachment_change_tests.rs`, which run it on the bind module's
  fixture, a file tree and a fake kernel. The rows DETACH-RELEASE and FENCE-EXCLUSION of
  `docs/storage-assumptions.md` record detaches of a volume whose device a process held through `vfio-pci`, by
  the volume's listing and the holder's commands, and neither states what the kernel left at the function's
  address; in this run's 2 such detaches the address stood empty at the next read.
- A hold that RB-hold-device routed here: no run on a host has taken either part of that section, and no run
  has made its reads behind a held restart. Neither part runs a bind or a release.
- The bind at boot: the unit `kestrike-bind.service` and the tool of the commit `7e83afccb7` ran under the
  system's service manager on one AArch64 host with one io2 volume bound under kind `ebs`, through each of these
  once: a kernel reset, behind which the unit bound at its first start, 9.6 seconds into the boot; the
  provider's stop and start of the instance; a volume that was attached 33 seconds behind the unit's first
  start, where that start refused with `identity: not-found` and the second start bound; a usage word, behind
  which the unit made no restart; and a bind that was killed behind its record. That list is of one host, one
  volume and kind `ebs` alone, with no ENI. Each run of this item ahead of 2026-12-27 is of the unit as it
  stood then, with `RestartPreventExitStatus=2 126`, under which a run that exited 1 took a restart, and of a
  tool that ended `identity: not-found` at exit 1. The binder's fixture cases
  hold the bind over a record of an earlier boot for each kind, the refusals of a record of this boot, of a
  record of other devices and of an absent record, and the record that a refused or a cut run leaves. On
  2026-12-26, on one Amazon Linux 2023 host with systemd 252, a copy of the unit ran under a user's service
  manager with a stand-in program in the tool's place, `RestartSec=1` and a shorter interval. Where every run
  exited 1, the unit made 4 starts and read `failed`, in 8 runs, 4 of them beside a unit that named it in
  `Requisite=` and held `WantedBy=` it, and `systemctl reset-failed` returned the 4 starts, in 1 run. Where the
  runs exited 1, 1 and 0, that unit started behind the third run and behind no earlier one, in 4 runs. A unit
  that named it in `Requires=` beside the same `WantedBy=` left it 2 starts, in 5 runs where every run exited 1
  and in 4 runs with the exits 1, 1 and 0, in which the run that exits 0 never started. A unit that named it in
  `After=` alone started behind a run that exited 1, in 1 run. A unit that named it in `Requires=` and
  `After=` with no `WantedBy=` failed its start at the first run that exited 1 and stayed down behind the third
  run, which exited 0, in 1 run. Exit 2 made 1 start, a stop and a restart by hand
  were refused, and a second start of the active unit ran nothing, each in 1 run. A run that ignored `SIGTERM`
  past `TimeoutStartSec=` was killed once `TimeoutStopSec=` had passed as well, and a new start followed it, in
  1 run. A stop of the unit, admitted once its file was moved away, stopped the
  unit that named it in `Requisite=`, in 1 run. `systemd-analyze verify` printed no line on the unit, in a root
  that held that host's own units and an executable at the tool's path. On the same day and host, with
  `StartLimitIntervalSec=infinity` beside `StartLimitBurst=4`, the copy made 4 starts where every run exited 1
  and read `failed`; a start 27 seconds later ran no program; a `systemctl daemon-reload` returned 4 starts,
  and so did `systemctl reset-failed`; each in 3 runs. `TimeoutStartSec=0` and `TimeoutStopSec=0` each read
  `infinity` in `systemctl show`, in 1 read. An absent line and an empty value of a braced variable each handed
  the program one empty word, in 1 run each. Of values with quotes and backslashes, 1 run each: quotes around
  a braced value were taken out; of two backslashes in a value one reached the program through a braced
  variable and none through an unbraced one; `--serial AB"CD` reached it as `--serial` and `ABCD`;
  `--serial 'AB CD'` as `--serial` and `AB CD`; and `--other-state-dir /var/lib/kestrike/it's --allow-no-iommu`
  as `--other-state-dir` and the one word `/var/lib/kestrike/its --allow-no-iommu`. Exit 2 read
  `Result=exit-code`, `ExecMainCode=1` and `ExecMainStatus=2`, and a oneshot run that `SIGINT` ended read
  `Result=signal`, `ExecMainCode=2` and `ExecMainStatus=2`, in 1 run each. Jobs on a unit that named the copy
  in `Requisite=` and `After=`: while the copy read `inactive` or `failed`, `systemctl start`, `restart` and
  `reload-or-restart` of that unit, which was inactive, each failed on the dependency and the unit did not
  run, in 36 jobs, and `try-restart` ran nothing, in 12. A restart of that unit queued while a run of the copy
  was in progress did not start it where it was inactive, behind a run that exited 2 and behind four that
  exited 1, in 3 runs each. Where that unit was active, started with its dependencies ignored, and took 4
  seconds to stop, the restart started it again behind a run that exited 2, in 3 of 3 runs, and not behind
  four runs that exited 1, in 3 of 3. The read-back's `systemctl show` reads printed the copy in the
  `Requisite=` and `After=` values of an enabled unit that named it, and that unit in the copy's `Wants=`
  value, in 1 run. On the same day and host, a line of the environment file whose name, `=`, value and end byte
  made 131,072 bytes, `--eni <id>` with 5,696 peers of the longest spelling and one of 10 bytes, started the
  stand-in, and a line one byte longer ended the start with `status=203/EXEC` and `Argument list too long`, in
  1 run each. A unit under that manager that read `failed` and whose file then changed read
  `NeedDaemonReload=yes`, while
  `systemctl cat` printed the changed file and a start ran the loaded command; behind `systemctl daemon-reload`
  it read `no` and a start ran the changed one; in 3 runs. With `RestartPreventExitStatus=2 126` a stand-in that
  exited 126 made 1 start and read `Result=exit-code` beside `ExecMainStatus=126`, as one that exited 2 did with
  its status, and one that exited 1 made 4 starts, in 3 runs each. A unit whose start job waited behind
  another unit's start read `inactive` while `systemctl list-jobs <unit>` printed that job as `start waiting`,
  and `No jobs running.` behind it, in 3 runs. While another unit alone had a job, `systemctl list-jobs <unit>`
  printed `No jobs listed.`, in 3 runs. A unit with no `[Install]` section that a target pulled in and that
  named the copy in `Requisite=` and `After=` stayed `inactive` where the copy's runs exited 1 and 0, and
  `systemctl --failed` listed no unit; with `Wants=<unit>` in a drop-in of the copy it started behind the
  second run; in 3 runs each. A run that ignored `SIGTERM` past `TimeoutStartSec=` and exited 0 inside
  `TimeoutStopSec=` read `Result=timeout` beside `ExecMainStatus=0`, and three more starts followed it, in 3
  runs. An active unit that named the copy in `Requisite=` and `After=`, started with its dependencies
  ignored, read `inactive` behind the copy's first restart by the service manager, which followed a run that
  exited 1, and stayed so behind the copy's four runs, in 3 runs. While the copy waited for a restart behind
  a run that exited 1, a stop was refused and the copy made its 4 runs, a `systemctl kill` left it to its 4
  runs, and a `systemctl reset-failed`, a `systemctl daemon-reload` and a `systemctl mask --runtime` each
  left it to 5 runs, in 3 runs each. A copy whose environment file lacked one
  name ran its command with the value that `systemctl set-environment` had given that name, and a file that
  held the name with an empty value gave the command no word of it, in 3 runs each. On 2026-12-27, on one
  Amazon Linux 2023 host with systemd 252, a copy of the unit's restart lines as they stand,
  `Restart=on-failure` beside `RestartPreventExitStatus=1 2 126`, ran under a user's service manager with a
  stand-in program and `RestartSec=1`. A run that exited 1, 2 or 126 made 1 start and the copy read `failed`,
  a run that exited 75 made 4 starts, and a run that ignored `SIGTERM` past a `TimeoutStartSec=` of 2 seconds
  and was killed one second later made 4 starts, in 3 runs each. An active unit that named the copy in
  `Requisite=` and `After=`, started with its dependencies ignored, read `inactive` behind the copy's first
  restart, which followed a run that exited 75, in 3 runs. In each pause behind a run that exited 75 the copy
  read `ActiveState=activating` and `SubState=auto-restart` with `Result=exit-code` beside `ExecMainStatus=75`,
  in 3 reads of 1 run. A copy that held `RestartForceExitStatus=75` in the
  list's place was refused at its load, with
  `Service has RestartForceExitStatus= set, which isn't allowed for Type=oneshot services`, in 2 starts. The
  tool ran in none of these: the case of its table of exit statuses holds exit 75 to `identity: not-found`,
  to `identity: namespaces count=0` and to the causes `rings-listing`, `processes-listing`, `rings-moving` and
  `processes-moving` under
  `--earlier-boot`, and a second case holds it to a record and a lock's file that found no room or a read-only
  file system. The repository records no boot that met a controller with no namespace listed. No run
  stands behind the
  install's statement on a unit
  directory that the boot mounts. The walk of the install's second condition ran once,
  over four paths of that host, one through a link. The runs under the user's service manager show nothing of
  the system's service manager at a boot, and no run shows the order against a host's mounts, modules and
  network where one of them comes up late, or a power cut.
- The act for a host whose kernel can move its huge pages
  ([its section](#a-host-whose-kernel-can-move-its-huge-pages)): it has run on no host, and neither have the three
  lines that step 1's second block prints for it, of `/proc/meminfo`, of `/proc/sys/vm/enable_soft_offline` and of
  `/proc/sys/vm/memory_failure_recovery`. No reading recorded here shows a host's network card and its volumes
  behind a boot with the contiguous memory off.
- The soak's unregister at a clean end and its two Reports
  ([the soak's item](#the-soaks-inputs-refusals-and-verdict) "What the run leaves on the volume"): no run on a
  controller. On 2026-12-29, on one aarch64 host, the crate's cases ran the order, each refusal, the line and
  five whole soaks over a scripted controller and a modeled medium. No run shows a controller's answer to the
  unregister, what an `io2` volume lists behind its holder's unregister, or a second host's start behind a clean
  end.
