# RB-bind-volume: bind a volume's controller to vfio-pci

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 8 |
| Status | DRAFT |
| Outcome | The volume's NVMe controller is on `vfio-pci`, the mappings file of `{bind_state_dir}` records it, and no process held the volume's namespace open when the controller left the kernel's `nvme` driver. |
| Applies to / excludes | A bind of a volume of kind `ebs` by `kestrike-bind --volume`, alone or with an ENI, on any host, a hardware lane's host included. The command of step 3 carries neither `--kind` nor `--serial`, and the tool binds under kind `ebs` where `--kind` is absent (`DeviceRequest::stated` in `bind/kind.rs`). Excludes a bind of kind `nvme` or `hdd`, which takes those options, the ENI's own conditions, which the tool's help text states, and a release. |
| Entry conditions | The volume is attached to `{bind_host}`, its controller is on the kernel's `nvme` driver, and every service that opens the volume's namespace on that host is stopped and stays stopped until step 3 returns. |
| Global abort | Step 2 prints a line behind its two headings. Step 2's script exits with another status than 0. A process that opens the namespace starts, or is started, between step 2 and the return of step 3. |
| Required access | Root on `{bind_host}` with every capability, in the host's PID namespace and user namespace, and with the host's own `/proc` and `/sys`: the mount table of the shell names `/proc` once and as procfs with no `hidepid`, names `/sys` once and as sysfs, and names no mount at or inside a process's directory or the `block`, `class` or `devices` tree of `/sys` (steps 1, 2 and 3). The script of step 2 tests `CAP_SYS_PTRACE` and one of `CAP_SYS_ADMIN` and `CAP_CHECKPOINT_RESTORE`, and any other capability the kernel asks for shows as an error line of a scan; `{wc_manifest}`, `{bind_state_dir}` and each other owner's `{other_state_dir}` (step 3). |
| Decision authority | `{oncall}` |
| Highest effect and overlays | IRREVERSIBLE (step 3, where a process holds the namespace open and the tool's check misses it: what that process loses does not return); step 3 is otherwise REVERSIBLE by a release; steps 1 and 2 READ-ONLY |
| Execution ownership | `{oncall}` executes, and makes step 2's read right before step 3. |
| Verification | Step 2's last read, made right before the bind, printed no line behind its two headings and exited 0; the tool printed `bound` and exited 0; the controller's `driver` link names `vfio-pci`. |
| Escalation | `{escalation_owner}` |
| Entry points | A planned action: a bind of a volume. |
| Evidence | Step 1's controller and namespace, each read of step 2 with its time, output and exit status, the tool's output and exit status, in `{evidence_store}`. |

## The precondition

Ahead of a bind, 0 processes hold the volume's namespace open. The operator establishes that, by stopping what
uses the volume, and shows it, by step 2's read. The tool's own check is a second guard and no proof: it can
answer that the namespace is unused while a process holds it.

## What the code does

A bind of a volume checks the volume twice (`Binder::bind` in `bind/binder.rs`). Each check
(`Host::check_unused` in `bind/identity.rs`) refuses a namespace that is mounted, a swap area, held by another
block device or used by one of the kernel-side users that function lists. It then reads the processes:

- the descriptor table of every thread of every process (`Host::opened_through` in `bind/walk.rs`). A descriptor
  counts when it is open on the namespace's block device, on one of its partitions, or on the character device of
  the controller or of the namespace, each by its device number;
- the files registered with each io_uring instance that some task holds as a descriptor
  (`Host::registered_through` in `bind/rings.rs`). A registered file counts by the last part of its name.

The check ends with an exclusive open of the namespace, which the tool holds until the controller has left `nvme`.
That open keeps out a later mount, swap area or exclusive open. It does not keep out a plain open.

Once the second check has answered, the tool writes `vfio-pci` to the controller's `driver_override` and the
controller's address to the `unbind` file of `nvme` (`Binder::move_to_vfio` in `bind/binder.rs`). Nothing between
that answer and that write reads a process again. The check answers without a holder in these cases:

- a process opens the namespace, or is passed a descriptor on it, behind the check's last read of its table;
- one thread closes the descriptor while another thread on the same table forks, and the host enters the child
  in its process table later than 100 ms after it copied the table for it, as it does for the fork of a process
  with several gigabytes of memory; or a task moves onto a copy of its table by `unshare` behind the check's last
  read of that task;
- a task that holds the descriptor only in such a copy of a table, a new thread of a listed process or a task
  that moved onto the copy by `unshare`, copies its table again for a new task and closes the descriptor, and
  the host enters that new task behind the check's last listing of the process table. The last reading of the
  check lists the process table once behind its rounds (`closing` in `bind/walk.rs`, `ring_closing` in
  `bind/rings.rs`) and does not list it again: behind that listing the closing pass reads the start ticks and
  the tables of the processes it listed, and the reading for descriptors reads the host's last task ID once
  more. Where the first of the two copies is a new process,
  that listing names it and the check refuses, as step 3's deviation states; it misses that hand-off too where
  the process ends before the listing reaches it and its child took a task ID the listing had passed, below
  its parent's. The reading for descriptors reads the host's last task ID and refuses where it fell behind
  its rounds, so it misses this only where the host's task IDs wrapped before its rounds last read them
  (the module documentation of `bind/walk.rs`). The two readings for rings, one ahead of the reading for
  descriptors and one behind it, read no task ID (`ring_runs` and `ring_closing` in `bind/rings.rs`), so
  each misses such a hand-off of a ring wherever the child's ID lies below its parent's (the module
  documentation of `bind/rings.rs`). A ring handed on under the first one's closing listing sits in a task
  that the second one's rounds list and read: on the check's premise the host enters that task within
  100 ms of the copy, and the reading for descriptors, which waits that long, lies between the two. So the
  check as a whole answers
  without the holder where the second reading for rings misses the hand-off, unless the IDs wrapped inside
  the span the reading for descriptors compares, from its rounds' last reading of the ID to the end of its
  closing listing: there the check refuses for the fall;
- a ring holds the file registered and no task holds the ring as a descriptor, or the file was registered through
  a node of another name;
- a process mapped the namespace into its memory and closed the descriptor: the check reads no mapping;
- a descriptor on the namespace is in flight between two processes over a socket, in no table.

## What a miss costs

A miss is a bind whose check answers while a process still holds the namespace open. The kernel then sets the
namespace's size to zero and deletes its disk under the open descriptor. For the process that holds it:

- every buffered write that had returned success and that the kernel had not yet written to the volume is
  dropped. The `write` reported no error. A later `fsync` on the same descriptor reports an I/O error; a process
  that never calls `fsync` is told nothing. A store through a mapping is dropped the same way;
- every later write through the descriptor fails, and a read returns no bytes;
- the volume, with all that the process wrote to it earlier, passes to the process that drives the controller
  through `vfio-pci`, which writes the volume as its own.

This is by a reading of the kernel's source, Linux v6.18: the removal of an NVMe namespace sets its capacity to
zero before it deletes the disk, so the write-back that the removal attempts fails for every unwritten page. No run
on a controller has shown it, and a kernel that orders those two steps the other way writes the pages back.

## What has been run

No bind has been made by this runbook, and nobody other than its author has executed it. What stands behind its
statements, and what does not:

- What a miss costs: a reading of the kernel's source, as that section says. 0 runs on a controller.
- That the check reads no mapping: the check's code, which reads descriptor tables and ring listings and no
  mapping, and one run of the walk a bind makes ahead of the driver move, over a fixture file. Beside a process
  that held the file by a shared mapping and no descriptor the walk answered that no process holds it, after it
  had reported the same file held by a descriptor. 0 cases ran on a block device.
- Step 2's read: its scans ran on one aarch64 host (Linux 6.18.62) as an unprivileged user, against three scratch
  holders of `/dev/zero`, by descriptor, by mapping alone and by registered file alone, and printed all three;
  step 1 ran against the sysfs of that host's own controller. Those scans dropped their errors. The scans as
  they stand here, under the C locale, with the ring scan's suffix and with their errors printed, ran the same
  way under a German locale: they printed a holder by descriptor and a ring's unlinked registered file, and
  behind them 8,050 error lines, each a refusal the kernel gives an unprivileged user, the `map_files` follow
  among them, and none the error of an ended process. In that run a process had ended and was not reaped: the
  scans printed no line for its `net` directory, where scans that walked into it printed 6. The read ran 0 times
  as root, so no run shows which
  error lines, if any, a read as root prints on a host at rest, and no run has followed `map_files`. No read
  has shown a holder of an NVMe namespace, or shown a namespace that no process holds.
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
  namespace and for a root without `CAP_SYS_PTRACE`. The refusal of a root that holds `CAP_SYS_PTRACE` and
  neither `CAP_SYS_ADMIN` nor `CAP_CHECKPOINT_RESTORE`, and the refusal by the mount table, came behind those
  runs: their rows stand in the cases and have run on neither host. From the host's
  own `/proc` it printed a
  process that held `/dev/zero` by a descriptor, one that had mapped a regular file named as the namespace and
  closed its descriptor, and one whose ring held that file registered; on the x86-64 host one process, the
  case's own, held all three, and the read printed each for that process's first thread. No case opened a
  block device. Before
  the script refused another user than root, it ran once for an NVMe namespace, the root volume of that host,
  as an unprivileged user: it printed its two headings, 6,429 error lines and no holder's line, and exited 1.
  As it stands it ran once for that namespace as that user and exited 2 with `must run as root`. It ran 0 times
  as root and 0 times ahead of a bind.

### Step 1: Name the controller and the namespace

- **Effect:** READ-ONLY
- **Precondition:** the entry conditions.
- **Target proof:** `{volume_id}` is the volume this bind is planned for, and `{bind_host}` the host it is attached
  to.
- **Action:** as root on `{bind_host}`, run the block under these fields. It finds the controller whose serial
  is `{volume_id}` without its hyphen, as the tool does (`Host::resolve` in `bind/identity.rs`), and keeps its
  name, its namespace's name and its PCI address in `ctrl`, `ns` and `bdf` for steps 2 and 3.
- **Expected invariant:** one controller name, one namespace name, one PCI address and a driver link that ends in
  `/nvme`.
- **Timeout:** none; the reads return at once.
- **Deviation:** a name missing, more than one of a kind, or another driver: stop. The tool refuses such a volume
  as well.
- **Retry or reconcile:** repeat freely.
- **Rollback or roll-forward:** none; the step changes nothing.
- **Evidence:** the printed line.

```sh
serial=$(printf %s '{volume_id}' | tr -d -)
ctrl=$(grep -lx "$serial *" /sys/class/nvme/nvme*/serial | sed 's,/serial$,,; s,.*/,,')
ns=$(ls /sys/class/nvme/$ctrl | grep -x "${ctrl}n[0-9]*")
bdf=$(readlink -f /sys/class/nvme/$ctrl/device | sed 's,.*/,,')
echo "controller: $ctrl namespace: $ns address: $bdf driver: $(readlink /sys/bus/pci/devices/$bdf/driver)"
```

### Step 2: Read the processes that hold the namespace

- **Effect:** READ-ONLY
- **Precondition:** step 1 named one controller and one namespace, in the same shell.
- **Target proof:** the first two lines the read prints: the device numbers and the names it looks for are those of
  step 1's namespace, its partitions and the two character devices.
- **Action:** as root, in the host's PID namespace, in a checkout of the revision `kestrike-bind` was built
  from, run the command under these fields. `scripts/bind-holders.sh` is the read. It takes the controller's
  name, refuses a controller that does not list exactly one namespace, and prints two headings: the names and
  the device numbers it looks for. Behind its two headings it
  prints one line for each descriptor and each memory mapping that is open on one of those devices, by device
  number, with the process it belongs to; one line for each mapping of a file of one of those names, for each
  thread; and one line for each file of one of those names that a ring holds registered. Behind those it prints
  one line for each error of a scan, which starts with the name of the program that failed (`find:`, `stat:`,
  `grep:`, `sed:` or `xargs:`). It leaves out the two errors that a process which ended during the read
  produces under its own `/proc/PID`: no such file or directory, and no such process. No scan opens a
  directory named `net`: no scan reads one, and the kernel refuses the listing of the `net` directory of a
  process that has ended and is not yet reaped, and of one whose first thread has exited. The script exits 0
  where it printed no line behind its two headings: its four passes, each over one listing of the process
  table, matched nothing, and no scan printed an error that the filter keeps. It reads no program's exit
  status. It exits 1 where it printed a line, and every refusal of the kernel that its tests do not name ends
  there, as a scan's error line beside the holders found. It exits 2, with no scan run, where
  it does not run as root, where `/proc/self/ns/pid` does not name the initial PID namespace, where
  `/proc/self/ns/user` does not name the initial user namespace, where the `CapEff` of `/proc/self/status`
  lacks `CAP_SYS_PTRACE`, where that `CapEff` holds neither `CAP_SYS_ADMIN` nor `CAP_CHECKPOINT_RESTORE`, where
  the mount table of `/proc/self/mounts` cannot be read, does not name `/proc` once and as procfs with no
  `hidepid` or `/sys` once and as sysfs, or names a mount at or inside a process's directory or the `block`,
  `class` or `devices` tree of `/sys`, where
  the name it was given is no controller of this host with exactly one namespace, or where sysfs lists the
  namespace, a partition of it or one of the two character devices and its device number could not be read.
  The five refusals for the access and the refusal by the mount table stand ahead of every scan. In another
  PID namespace the kernel lists that
  namespace's processes alone, and on a `/proc` mounted to hide processes it lists no entry for a process the
  caller may not trace, which another user than root, a user of another user namespace and a root without
  `CAP_SYS_PTRACE` may not. A holder that is not listed gives no error, and a read there would print no line
  beside it. `kestrike-bind` tests the same four and binds nothing where one fails. The fifth is the script's
  own: an entry under `map_files` is a link that the kernel lets a caller follow only with `CAP_SYS_ADMIN` or
  `CAP_CHECKPOINT_RESTORE`, so without one the scan of mappings by device number would print an error for each
  mapped file of each process and the read could not exit 0; the tool reads no mapping. The refusal by the
  mount table is for the view: a root in the initial PID and user namespaces can stand in a mount namespace of
  its own, where a mount over a process's directory hides that process with no error and a mount over a tree
  of `/sys` changes the names and numbers the read looks for. `kestrike-bind` judges the paths it reads against
  its own mount table, by its own rules.
- **Expected invariant:** no line behind the two headings: 0 processes hold the namespace open. The script
  exits 0.
- **Timeout:** none; the read ends by itself, in seconds on a host with many processes.
- **Deviation:** a line: a holder stands, or a scan could not read. Do not bind. A holder's line names the
  process by its path (`/proc/PID/task/TID/...`). Stop that process by the procedure of the service it belongs
  to, or wait for it to end, then run this step again from its start. A holder that looks idle is no exception:
  what a miss costs falls on writes the holder has already made. A holder that cannot be stopped: escalate to
  `{escalation_owner}`.
  An error's line names what a scan could not read, and the read shows nothing for it: a process the read
  could not see into is not shown to hold nothing. Check the required access, root in the host's PID namespace
  with the host's own `/proc`, and run this step again from its start; where the line stays, escalate to
  `{escalation_owner}` with the read's output. A line that ends `Permission denied` or `Operation not
  permitted` is a refusal of the kernel that the script's tests do not name: the shell lacks a capability, or a
  security module of the host denies the read. Take a root shell with every capability and run this step again.
  A holder that was stopped counts as gone once its `/proc/PID` is gone, or its `status` there reads a zombie
  (`State:` with `Z`) and `Threads:` 1: until then it can still hold the namespace open, a zombie leader whose
  other threads run included.
  Exit 2: the script read nothing, and its one line says why. For a line on the name or on the count of
  namespaces, return to step 1. For `must run as root`, `must run in the host's PID namespace`, `must run in the host's
  user namespace`, `must hold CAP_SYS_PTRACE` or `must hold CAP_SYS_ADMIN or CAP_CHECKPOINT_RESTORE`, take the required access and run this step again from its start. For a line on the mount table (`cannot read the mount table`,
  `the mount table must name /proc once, as procfs`, `/proc must be mounted without hidepid`, `the mount table
  must name /sys once, as sysfs`, or `no mount may stand at or inside a process's directory or the block, class
  or devices tree of /sys`), the shell does not show the host's own `/proc` and `/sys`: run this step again from
  a root shell in the host's own mount namespace; where the host itself mounts so, escalate to
  `{escalation_owner}` with the line and the mount table. For a device number that could not be read, run
  this step again from its start; where the line stays, escalate to `{escalation_owner}` with the line. Do
  not bind on an exit 2.
- **Retry or reconcile:** repeat until a read prints no line behind its two headings and exits 0. Each read
  stands for its own moment only.
- **Rollback or roll-forward:** none; the step changes nothing.
- **Evidence:** each read's output, exit status and time.

```sh
sh scripts/bind-holders.sh "$ctrl"
```

What the read does not see:

- a process that opens the namespace after the read. Nothing holds the read's answer, so the entry conditions
  keep every user of the volume stopped until step 3 returns;
- a task the host is still starting, which has its copy of a table and is not yet listed;
- a ring that no task holds as a descriptor, a file a ring holds registered through a node of another name, and
  the files of a ring that is submitting while the read runs, which can print its count alone;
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
- anything, on a host without the GNU tools: the patterns rest on the GNU forms of `find`, `stat`, `grep`,
  `xargs` and `paste`;
- an error that the filter drops: it drops every error line under a `/proc/PID` that ends in one of its two
  texts, whatever raised it;
- a name without its number: the check of the device numbers compares two counts and pairs no name with its
  number;
- a mount table that is another file system's text: the script reads `/proc/self/mounts` as the shell's mount
  namespace shows it, and it tests the table by its conditions alone. It judges no path it reads against the
  table, as the tool's check does for each path it takes as evidence.

### Step 3: Bind

- **Effect:** IRREVERSIBLE where a process holds the namespace open and the tool's check misses it; otherwise
  REVERSIBLE by a release
- **Precondition:** step 2, made by the operator who binds, right before this step, printed no line behind its
  two headings and exited 0; no service that opens the namespace has started since.
- **Target proof:** `{volume_id}`, as in step 1.
- **Action:** as root, in the host's PID namespace:
  `kestrike-bind --wc-manifest {wc_manifest} --volume {volume_id} --state-dir {bind_state_dir}`, with
  `--other-state-dir {other_state_dir}` once for each other owner's state directory on `{bind_host}`, with the
  ENI's options where the bind takes the ENI too, and with `--allow-no-iommu` where `{bind_host}` is on the
  no-IOMMU allowlist `{no_iommu_allowlist}`. The tool reads another owner's records only in the directories
  this command names (`Binder::check_unrecorded` in `bind/binder.rs`): with one left out, a controller that
  owner's mappings file records no longer refuses with `OtherOwner`. On a host with no guest IOMMU the tool
  refuses with `Posture` unless `/sys/module/vfio/parameters/enable_unsafe_noiommu_mode` reads `Y` and the
  command carries `--allow-no-iommu`; on a host with a guest IOMMU it refuses with `Posture` while that
  parameter reads `Y`, with the option or without it (`Binder::vfio_ready` in `bind/binder.rs`).
- **Expected invariant:** the tool prints `bound` with the mappings and exits 0, and
  `readlink /sys/bus/pci/devices/$bdf/driver` then ends in `/vfio-pci`.
- **Timeout:** `{bind_wait}`.
- **Deviation:** the tool prints `kestrike-bind: identity: in-use device=` and a device's name: it found a
  use and left the controller on `nvme`; run step 2
  again, and where it prints no line behind its headings the use is a kernel-side one or one the read does not
  see: escalate to `{escalation_owner}` with the output. `kestrike-bind: identity: unverifiable what=processes`:
  the check has
  no answer over the processes, and the controller is still on `nvme`, with the tool's record removed and its
  locks released. In the check before the move, each of the three readings of the processes waits 100 ms
  behind its rounds and lists the process table once more; the tool refuses so where that listing names a
  process the rounds did not, one that started meanwhile, whether it is still alive or has ended when the
  listing reads its start tick (`taken` in `bind/walk.rs`), where a process the rounds read
  has ended when the listing reads its start, and where the host's last task ID fell behind the rounds of
  the reading for descriptors, the one reading that reads it (`closing` in `bind/walk.rs`, `ring_closing`
  in `bind/rings.rs`, `Host::check_unused_through` in `bind/identity.rs`). Tasks that start and are gone before that listing do not refuse it. Run step 2 and
  this step again; the refusal does not wait on the host's starts to stop. Beside one new process a second
  that stayed alive for five seconds, 37 of 100 binds were refused so, and each refused bind succeeded within
  five runs (one measurement of this check's change, made outside this repository; no run of it was made
  here). Where the refusal stays, escalate to `{escalation_owner}`
  with the output. Any other refusal, or a failed driver
  step, which prints the device's state: escalate to `{escalation_owner}` with the output.
- **Retry or reconcile:** each run of this step follows a fresh read of step 2.
- **Rollback or roll-forward:** `kestrike-bind --release --state-dir {bind_state_dir}`, with
  `--other-state-dir {other_state_dir}` for each other owner as in the bind, returns the controller to `nvme`. A
  release reads the other owners' records by the same check (`Binder::release` in `bind/binder.rs`). It returns
  nothing that a process lost to a miss.
- **Evidence:** the tool's output and exit status, and the `driver` link read after it.
