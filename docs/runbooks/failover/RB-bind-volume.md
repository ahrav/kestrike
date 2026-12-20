# RB-bind-volume: bind a volume's controller to vfio-pci

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 24 |
| Status | DRAFT |
| Outcome | The volume's NVMe controller is on `vfio-pci`, the mappings file of `{bind_state_dir}` records it, and no process held the volume's namespace open when the controller left the kernel's `nvme` driver. |
| Applies to / excludes | A bind of a volume of kind `ebs` by `kestrike-bind --volume`, alone or with an ENI, on any host, a hardware lane's host included. The command of step 3 carries neither `--kind` nor `--serial`, and the tool binds under kind `ebs` where `--kind` is absent (`DeviceRequest::stated` in `bind/kind.rs`). Excludes a bind of kind `nvme` or `hdd`, which takes those options, the ENI's own conditions, which the tool's help text states, and a release. |
| Entry conditions | `{bind_state_dir}` stands on a file system that takes `O_TMPFILE`, with procfs mounted at `/proc`: the tool stages each record of the directory in a file with no name and links it at the record's staging name once it is synced, and where the file system refuses `O_TMPFILE` the bind refuses with a text that names it. Each acquisition of the directory's owner lock removes a whole or empty staging file of the directory's records, and the tool prints one line `kestrike-bind: owner lock: kept the staging entry "<name>": <cause>` for each other entry it finds at a staging name; such an entry refuses the write of its record until an operator removes it. A record that an earlier build published under the staging name of one of the directory's records (`mappings.tmp`, `authority.tmp`, `authority-refused-<digest>.tmp` or `authority-unconfirmed-<digest>.tmp`) is removed as a staging file where it is empty or whole, and that removal prints no line. Move such a file to a name that ends in `.legacy`, such as `mappings.legacy`, before an upgraded process first takes the directory's owner lock: a bind or a release over the directory, a `kestrike-client` start whose `--mappings` names the directory's mappings file or whose `--state` is the directory, a `kestrike-client check` whose `--state` is the directory, and a `kestrike-soak` run whose mappings file stands in the directory each take it, and each sweeps the directory first. `{bind_state_dir}` stands on XFS or on ext4 with its journal, which `findmnt -no FSTYPE,OPTIONS --target {bind_state_dir}` and, for ext4, `dumpe2fs -h` of its device (the `has_journal` feature) show: the record writer's crash claim covers those two file systems alone, as the entry of 2026-12-17 on the record staging scheme in `docs/DECISIONS.md` states, and the tool also admits a state directory on another local file system, whose records carry no claim across a power cut. Where the state directory stands on another file system, the procedure stops here. The volume is attached to `{bind_host}`, its controller is on the kernel's `nvme` driver, and every service that opens the volume's namespace on that host is stopped and stays stopped until step 3 returns. For an owner's attach behind the bind, the volume, which this runbook binds under kind `ebs`, is a Multi-Attach io2 volume. The bind does not judge the volume type, and step 1 reads the volume's type and its Multi-Attach setting ahead of the bind: where its read prints anything but `io2` and `True`, or nothing, the procedure stops there. The owner's attach refuses a controller that reports bit 0 of CTRATT (support for a 128-bit host identifier) clear with `ExtendedReportUnsupported`, since that kind's ownership rests on NVMe reservations and its attach requires the extended form of the Reservation Report, which a controller offers where that bit is set. So the attach refuses a gp3 volume and an io2 volume without Multi-Attach, which the requirement takes to report that bit clear. A host prepared for a fault-injection profile whose attachment is `single` (`scripts/fis-profiles.json`) has a volume with Multi-Attach disabled: that volume is no Multi-Attach io2 volume, and step 1 stops there. A host bound by this runbook holds a volume with Multi-Attach enabled, and the target of a `single` profile is a volume without it: select no `single` profile on such a host (`docs/agents/ci.md`, under Hardware and FIS). |
| Global abort | Step 2 prints a line behind its two headings. Step 2's script exits with another status than 0. A process that opens the namespace starts, or is started, between step 2 and the return of step 3. |
| Required access | Root on `{bind_host}` with every capability, in the host's PID namespace and user namespace, and with the host's own `/proc` and `/sys`: the mount table of the shell names `/proc` once and as procfs with no `hidepid`, names `/sys` once and as sysfs, and names no mount at or inside a process's directory or the `block`, `class` or `devices` tree of `/sys` (steps 1, 2 and 3). The script of step 2 tests `CAP_SYS_PTRACE` and one of `CAP_SYS_ADMIN` and `CAP_CHECKPOINT_RESTORE`, and any other capability the kernel asks for shows as an error line of a scan; `{wc_manifest}`, `{bind_state_dir}` and each other owner's `{other_state_dir}` (step 3); `{ec2_read_role}`, through the profile `{ec2_read_profile}`, for step 1's read of the volume's type and its Multi-Attach setting, which runs where the operator holds that profile. |
| Decision authority | `{oncall}` |
| Highest effect and overlays | IRREVERSIBLE (step 3, where a process holds the namespace open and the tool's check and its count both miss it: what that process loses does not return; and where a process that holds the namespace open stores to it through a mapping while the tool's count sets the block size: the kernel can drop that store with no error, whatever the tool then answers); step 3 is otherwise REVERSIBLE by a release; steps 1 and 2 READ-ONLY |
| Execution ownership | `{oncall}` executes, and makes step 2's read right before step 3. |
| Verification | Step 2's last read, made right before the bind, printed no line behind its two headings and exited 0; the tool printed `bound` and exited 0; the controller's `driver` link names `vfio-pci`. |
| Escalation | `{escalation_owner}` |
| Entry points | A planned action: a bind of a volume. |
| Evidence | Step 1's read of the volume as run, with its line, step 1's controller and namespace, each read of step 2 with its time, output and exit status, the tool's output and exit status, in `{evidence_store}`. |

## The precondition

Ahead of a bind, 0 processes hold the volume's namespace open. The operator establishes that, by stopping what
uses the volume, and shows it, by step 2's read. The tool's own check is a second guard and no proof: it can
answer that the namespace is unused while a process holds it. Behind the check the tool has the kernel count
the namespace's open files and refuses where one stands. That count judges one instant: a process that opens
the namespace afresh in the tool's last calls is not counted. It does not read the namespace's two character
devices, and a set of the block size by another process in that instant hides an open file from it. Nor is the
count free for a holder it finds: its
set of the block size can drop a store that holder makes meanwhile (What the count costs a holder).

## What the code does

A bind of a volume checks the volume twice (`Binder::bind` in `bind/binder.rs`). Each check
(`Host::check_unused` in `bind/identity.rs`) refuses a namespace that is mounted, a swap area, held by another
block device or used by one of the kernel-side users that function lists. It then reads the processes:

- the descriptor table of every thread of every process (`Host::opened_through` in `bind/walk.rs`). A descriptor
  counts when it is open on the namespace's block device, on one of its partitions, or on the character device of
  the controller or of the namespace, each by its device number;
- the files registered with each io_uring instance that some task holds as a descriptor
  (`Host::registered_through` in `bind/rings.rs`). A registered file counts by the last part of its name.

The check ends with an exclusive open of the namespace. From that open until the controller has left `nvme` the
tool holds an exclusive open of the namespace, but for one instant: the count, below, closes the check's open
and takes the exclusive open again. While it stands, an exclusive open keeps out a later mount, swap area or
exclusive open. It does not keep out a plain open. In the instant between the two, nothing keeps out a mount, a
swap area or an exclusive open.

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
the size it found again. A process that holds the namespace open through a set can lose a store to it (What
the count costs a holder).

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
  a node of another name;
- a process mapped the namespace into its memory and closed the descriptor: the check reads no mapping;
- a descriptor on the namespace is in flight between two processes over a socket, in no table.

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

## What has been run

No bind has been made by this runbook, and nobody other than its author has executed it. What stands behind its
statements, and what does not:

- The volume type (Entry conditions): that the owner's attach refuses a controller that reports bit 0 of CTRATT
  clear is the attach's code, which scripted cases of the storage tests hold. The repository records 0 attaches
  and 0 device captures of a gp3 volume, an io2 volume without Multi-Attach or a Multi-Attach io2 volume: no
  record shows what a volume of one of those types reports. Step 1's read of the type and the Multi-Attach
  setting ran 2 times, on 2026-12-16, by the holder of the volumes and outside a run of this runbook, in the
  form step 1 gives, with aws-cli 2.38.0. 1 run against a Multi-Attach io2 volume printed one line, `io2`, a
  tab and `True`; 1 run against a gp3 volume printed one line, `gp3`, a tab and `False`. Each printed nothing
  on standard error and exited 0. The read ran 0 times against an io2 volume without Multi-Attach, 0 times
  against a volume the provider does not hold or under a profile it denies, and 0 times ahead of a bind.
- What a miss costs: a reading of the kernel's source, as that section says. 0 runs on a controller.
- What the count costs a holder: a reading of the kernel's source, as that section says. 0 runs: the count's
  one run as root, below, was on a device attached read-only, which takes no store.
- That the check reads no mapping: the check's code, which reads descriptor tables and ring listings and no
  mapping, and one run of the walk a bind makes ahead of the driver move, over a fixture file. Beside a process
  that held the file by a shared mapping and no descriptor the walk answered that no process holds it, after it
  had reported the same file held by a descriptor. 0 cases ran on a block device.
- The readings' budget and labels (step 3): the bound of 300 windows is the check's code, which scripted cases
  of the bind tests hold with the count of started tasks and the wait supplied by the case. The cause behind
  each label is the check's code as well, which cases over scripted process tables and over fixture trees
  shaped as `/proc` hold. 0 binds have run on a host that starts tasks through a reading, and no run has
  measured a host's rate of task starts, so no run shows which label a loaded host prints or whether 300
  windows hold a quiet one there. No run has measured the time of a closing pass on a host, so no figure
  stands behind how long a bind can run beyond its waits. No run has shown the label a caller without
  `CAP_SYS_PTRACE` prints on a
  host: that it is `processes-capability` is the check's code, which tests the caller's capability and user
  namespace ahead of its first reading of the rings, and which a case over a fixture tree holds.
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
  wrote `unbind`. 0 runs of the count on an NVMe namespace, on a device of 4,096-byte blocks or ahead of a
  controller's move.
- Step 2's read: its scans ran on one aarch64 host (Linux 6.18.62) as an unprivileged user, against three scratch
  holders of `/dev/zero`, by descriptor, by mapping alone and by registered file alone, and printed all three;
  step 1's block ran against the sysfs of that host's own controller. Those scans dropped their errors. The scans as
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
- The read of the lock file's descriptors (step 3's Deviation): it ran on one aarch64 host (Linux 6.12) as an
  unprivileged user, against a scratch file of that user. Beside one process of that user that held the file
  by a descriptor it printed that descriptor's line and no other, alone and at the head of a pipeline; with
  no holder it printed no line. It ran 0 times as root, 0 times on the lock file of a state directory and 0
  times beside a process of another user.
- The read of the lock's holder (step 3's Deviation): its three commands ran on that host as an unprivileged
  user, against a scratch file on XFS. Beside one process that held the file's lock it printed that
  process's line, with the device's two numbers and the inode; with no holder it printed no line. It ran 0
  times on the lock file of a state directory, 0 times beside a lock of a file with the same inode number
  on another file system, and 0 times on a file system that lists its locks under another device number.
  The reads of a client ran 0 times: no run has read a parked client's journal, a unit's `Result` behind a
  stop, or a client's two records behind one.

### Step 1: Read the volume's type and name the controller and the namespace

- **Effect:** READ-ONLY
- **Precondition:** the entry conditions.
- **Target proof:** `{volume_id}` is the volume this bind is planned for, and `{bind_host}` the host it is attached
  to.
- **Action:** first, where the operator holds the profile `{ec2_read_profile}`, read the volume's type and its
  Multi-Attach setting:
  `aws ec2 describe-volumes --profile {ec2_read_profile} --region {region} --volume-ids {volume_id} --query 'Volumes[0].[VolumeType,MultiAttachEnabled]' --output text`.
  Then, as root on `{bind_host}`, run the block under these fields. It finds the controller whose serial
  is `{volume_id}` without its hyphen, as the tool does (`Host::resolve` in `bind/identity.rs`), and keeps its
  name, its namespace's name and its PCI address in `ctrl`, `ns` and `bdf` for steps 2 and 3.
- **Expected invariant:** the read prints one line: `io2`, a tab and `True`. The block prints one controller
  name, one namespace name, one PCI address and a driver link that ends in `/nvme`.
- **Timeout:** none; the block's reads return at once. No wait stands in for the line of the volume's read:
  while that line is not printed, the Deviation holds.
- **Deviation:** the read printed anything but that one line (another type, `False`, an error line, an empty
  reply) or gave no reply: stop ahead of step 2 and make no bind for an owner's attach. The volume is not
  shown to be a Multi-Attach io2 volume, and the bind does not refuse it. The volume of a host prepared for a
  fault-injection profile whose attachment is `single` stops here: its Multi-Attach setting is disabled, and
  on a host this runbook binds no `single` profile is to be selected (Entry conditions). The block: a name
  missing, more than one of a kind, or another driver: stop. In those three cases the tool refuses the
  volume as well.
- **Retry or reconcile:** repeat freely.
- **Rollback or roll-forward:** none; the step changes nothing. The services stopped for an attempt that is
  abandoned here are handed back once no bind is in progress and the controller is on `nvme`; for a retry
  that is pending they stay stopped.
- **Evidence:** the read's command as run with its line, and the block's printed line.

```sh
serial=$(printf %s '{volume_id}' | tr -d -)
ctrl=$(grep -lx "$serial *" /sys/class/nvme/nvme*/serial | sed 's,/serial$,,; s,.*/,,')
ns=$(ls /sys/class/nvme/$ctrl | grep -x "${ctrl}n[0-9]*")
bdf=$(readlink -f /sys/class/nvme/$ctrl/device | sed 's,.*/,,')
echo "controller: $ctrl namespace: $ns address: $bdf driver: $(readlink /sys/bus/pci/devices/$bdf/driver)"
```

### Step 2: Read the processes that hold the namespace

- **Effect:** READ-ONLY
- **Precondition:** step 1's block named one controller and one namespace, in the same shell, and step 1's
  read printed `io2`, a tab and `True`.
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
  `{escalation_owner}` with the read's output. A line that ends `Permission denied` or
  `Operation not permitted` is a refusal of the kernel that the script's tests do not name: the shell lacks a
  capability, or a security module of the host denies the read. Take a root shell with every capability and run
  this step again.
  A holder that was stopped counts as gone once its `/proc/PID` is gone, or its `status` there reads a zombie
  (`State:` with `Z`) and `Threads:` 1: until then it can still hold the namespace open, a zombie leader whose
  other threads run included.
  Exit 2: the script read nothing, and its one line says why. For a line on the name or on the count of
  namespaces, return to step 1. For `must run as root`, `must run in the host's PID namespace`,
  `must run in the host's user namespace`, `must hold CAP_SYS_PTRACE` or
  `must hold CAP_SYS_ADMIN or CAP_CHECKPOINT_RESTORE`, take the required access and run this step again from its
  start. For a line on the mount table (`cannot read the mount table`,
  `the mount table must name /proc once, as procfs`, `/proc must be mounted without hidepid`,
  `the mount table must name /sys once, as sysfs`, or
  `no mount may stand at or inside a process's directory or the block, class or devices tree of /sys`), the
  shell does not show the host's own `/proc` and `/sys`: run this step again from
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

- **Effect:** IRREVERSIBLE where a process holds the namespace open and the tool's check and its count both miss
  it, and where a process that holds the namespace open stores to it through a mapping while the tool's count
  sets the block size; otherwise REVERSIBLE by a release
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
- **Timeout:** `{bind_wait}`, the point at which a bind that has printed no line is escalated, and no proof
  that the tool has ended. Each of the second check's three
  readings of the processes waits for a window in which the host starts no task, through 300 windows of one
  pass over the process table and 100 ms each (`CLOSINGS` and `ENTRY` in `bind/walk.rs`): the waits alone are
  30 seconds for a reading and 90 seconds for the three, and the time of up to 900 passes comes on top, which
  the check's code does not bound and no run has measured. The tool prints nothing while its readings wait,
  and it holds its owner lock, its device locks and its record that long.
- **Deviation:** the tool prints `kestrike-bind: identity: in-use device=` and a device's name: it found a
  use, in its check or at the count's second exclusive open, and left the controller on `nvme`; run step 2
  again, and where it prints no line behind its headings the use is a kernel-side one or one the read does not
  see: escalate to `{escalation_owner}` with the output. `kestrike-bind: Identity(OpenFile("<namespace>"))`,
  with the words that the kernel counts an open file the check's readings did not show: the kernel counted an
  open file of the namespace or of one of its partitions at the tool's last open, which the tool's check did
  not show. The controller is still on `nvme`, no driver attribute was written, the tool's record is removed
  and the device has the block size the tool found. The refusal is not without effect on that holder: the
  tool set the block size twice, and a store the holder made through a mapping meanwhile can be lost with no
  error (What the count costs a holder). Run step 2 again and stop what it prints, and have the data of each
  holder it names checked by the procedure of the service that holder belongs to before the service uses the
  volume again; for a holder whose service has no such procedure, escalate to `{escalation_owner}` with the
  output. Where it prints no
  line behind its headings, the open file is one the read does not see, a program that opened the device
  for that moment, as a probe of the device manager does, or a file the kernel has yet to release behind a
  process that ended a moment ago, as it releases a ring's registered files: run step 2 and this step again,
  and where the refusal stays, escalate to `{escalation_owner}` with the output.
  `kestrike-bind: identity: unverifiable what=canary`: the kernel refused the tool's set of the block size,
  as it does without `CAP_SYS_ADMIN`, and as a kernel that takes no block size above a page does for a
  namespace whose logical block size is the page size; nothing was set. Take the required access and run
  step 2 and this step again; where the refusal stays, escalate to
  `{escalation_owner}` with the output. A line `kestrike-bind: identity: unverifiable what=` with a label that
  starts with `processes-` or `rings-`: one of the check's readings of the processes had no answer, and the
  controller is still on `nvme`. A `processes-` label names the reading of open descriptors or a cover of
  `/proc`, a `rings-` label a reading of the files registered with rings, and the list of labels is closed.
  The check reads the rings first, so a failure that both readings meet prints the `rings-` label, and the
  line names no process. Ahead of its first reading the check tests the tool's capability and user
  namespace, so a tool without them prints the capability's label and no reading's.
  `kestrike-bind: identity: unverifiable what=processes-moving` and
  `kestrike-bind: identity: unverifiable what=rings-moving`: the host started a task in every one of the
  reading's 300 windows. Run step 2 and this step again once the starts have stopped; where the host's
  ordinary load keeps starting tasks, escalate to `{escalation_owner}` with the output, the time the refused
  command ran and a series of readings of the `processes` line of `/proc/stat` taken 100 ms apart, the wait
  behind each pass, over a stated span. A window of the check is one pass and the wait behind it, so it lasts
  100 ms and the pass's time: the share of the series' intervals with no start is an upper bound on the share
  of the check's windows with no start, and the time the command ran, divided by the 300 windows of the
  reading that refused, is an upper bound on a window's mean length. The check judges each window and ends
  at the first with no start, so two readings a span apart, which give a mean rate alone, cannot tell a host
  whose starts come in clusters, which passes, from a host with a start in every window, which never does.
  `kestrike-bind: identity: unverifiable what=processes-listing` and
  `kestrike-bind: identity: unverifiable what=rings-listing`: every listing of the process table the reading
  allows found a process no earlier one listed, or, for the descriptors, followed a fall of the last task ID;
  run step 2 and this step again once the starts have stopped.
  `kestrike-bind: identity: unverifiable what=processes-threads` and
  `kestrike-bind: identity: unverifiable what=rings-threads`: a process started or ended threads through
  every listing of its threads the reading allows; run step 2 and this step again.
  `kestrike-bind: identity: unverifiable what=processes-descriptors`,
  `kestrike-bind: identity: unverifiable what=rings-reads` and
  `kestrike-bind: identity: unverifiable what=rings-passes`: a process opened, closed or moved descriptors
  through every listing of its table the reading allows; a ring showed no whole listing of its registered
  files at every read, as a ring busy with submissions can; or a task's table showed a sign
  of a moved ring in every pass, a descriptor that vanished, rings at other numbers, or a ring whose
  `fdinfo` entry was missing while its descriptor stood. Run step 2 and this
  step again. On a host whose release (`uname -r`) is a release candidate of Linux 6.15, the tool takes a
  count of registered files with no slot line behind it for a listing that may be short, so a ring whose
  table holds empty slots alone refuses each run under the reads label while it stands: escalate to
  `{escalation_owner}` with the output and the release.
  `kestrike-bind: identity: unverifiable what=processes-capability`: the tool lacks `CAP_SYS_PTRACE` or runs
  outside the host's user namespace, or `/proc` does not show which; take the required access and run step 2
  and this step again.
  `kestrike-bind: identity: unverifiable what=processes-covered`: the shell's mount table names a mount at or
  inside a process's directory, or over an entry of `/proc` the readings judge, or the tool could not tell
  where `/proc` stands in that table; take the required access, a
  shell with the host's own `/proc`, and run step 2 and this step again.
  `kestrike-bind: identity: unverifiable what=processes-walker`: a thread of the reading failed to start or
  panicked; escalate to `{escalation_owner}` with the output.
  `kestrike-bind: identity: unverifiable what=processes-unread` and
  `kestrike-bind: identity: unverifiable what=rings-unread`: another read of the process table failed, as an
  unreadable count of entered tasks does;
  take the required access, which step 2 tests, and run step 2 and this step again. These two lines also
  stand for a wait between two passes that the host refused the tool, as a system call policy over it can,
  and for a wait that eight interrupts in a row each left no shorter, as a policy that interrupts the
  tool's sleep and runs none can. The rings' line of the two also stands for a ring's registered file
  whose last path component is above 4,096 bytes as the kernel prints it, which a FUSE mount allows:
  while that ring lives, each bind that meets it refuses.
  Under each of these
  labels, where the refusal stays, escalate to `{escalation_owner}` with the output.
  `kestrike-bind: identity: unverifiable what=loops` behind a bind whose readings waited: the host may have
  sent a device event between the check's two readings of the loop devices, which stand ahead of the three
  readings of the processes and behind them. The tool prints the same line with no event where a read of the
  loop devices failed: the host's count of device events was unreadable or moved across every pass over the
  loop devices, the listing of block devices or a loop device's backing file was unreadable or stood under
  a mount, or a loop device's backing path read as deleted or named no file that can back one. Under each
  cause the line is a refusal: the check had no answer, the controller is still on `nvme`, and no later step
  follows it. Run step 2 and this step again, and where the refusal stays escalate to
  `{escalation_owner}` with the output.
  The tool has printed no line by `{bind_wait}`: it can still be waiting in a reading, with its locks held,
  and can still move the controller. Leave it running, signal no process, start no new bind and no release,
  keep the services stopped and escalate to `{escalation_owner}` with the time waited.
  A bind ended with no line, as one that a signal or a lost session ended: its record can stand with the
  controller still on `nvme`, and a new bind then refuses for that record. Run no bind and no release on the
  record alone: read `readlink /sys/bus/pci/devices/$bdf/driver`, confirm that no `kestrike-bind` process of
  this owner runs, keep the services stopped and escalate to `{escalation_owner}` with both.
  `kestrike-bind: RecordChanged { state_dir: "<directory>" }`: a lookup of the mappings record of the other
  owner whose `--other-state-dir` is that directory found an entry and the tool's read of that record answered
  `NotFound`, as happens while that owner's bind or release runs, and the tool refused before any device write;
  run step 2
  and this step again, with the same `--other-state-dir` arguments, once the other owner's operation has
  ended, as that owner's operator confirms when its `kestrike-bind` command returns. Where no bind or release
  of that owner was running, where its end is not confirmed within `{bind_wait}`, or where the refusal stays,
  escalate to `{escalation_owner}` with the output.
  `kestrike-bind: Lock(Kind(WouldBlock))`:
  another holder has a lock the tool takes. The first is the lock of `{bind_state_dir}`, the file
  `bind.lock` in that directory, which a bind and a release take ahead of their checks of the devices and
  of every driver write: a bind or a release of
  this owner that still runs holds it, and so does a hosted client started with this directory's mappings
  file, which keeps the lock until its process exits. Read its holder by the lock file's device and inode,
  as `/proc/locks` lists a lock: first `lock={bind_state_dir}/bind.lock; dev=$(stat -c %d "$lock")`, then
  `key=$(printf '%02x:%02x' $(( (dev >> 8 & 0xfff) | (dev >> 32 & ~0xfff) )) $(( (dev & 0xff) | (dev >> 12 & ~0xff) )))`
  and `grep " $key:$(stat -c %i "$lock") " /proc/locks`. The read prints a line
  `FLOCK  ADVISORY  WRITE <pid> <major>:<minor>:<inode> 0 EOF` for each lock on that file: the two
  hexadecimal numbers are the major and minor numbers of the file's device, which the arithmetic takes
  out of the device number `stat` prints, so the lock of a file with the same inode number on another
  file system does not match. `<pid>` is the
  process that took the lock, and an open file it passed to another process keeps the lock after it has
  ended. Confirm the process ahead of any act on it: `ps -o pid,user,lstart,args -p <pid>` shows a bind or
  a release as `kestrike-bind` with this `--state-dir`, and a client as `kestrike-client` with `serve` or
  `start-fail` and `--mappings {bind_state_dir}/mappings`; `systemctl status <pid>` names the unit a
  client runs under. A process that is neither is not shown to be this lock's holder: stop nothing, and
  escalate to `{escalation_owner}` with the line and that output.
  Where the holder is a bind or a release, wait for its return, then run step 2 and this step again.
  Where it is a client, stop no process as a way to this bind. A hosted client keeps this directory's
  lock only where the directory's mappings file stands: a start that finds none ends at once and gives
  the lock back. And a bind of a directory whose mappings file stands refuses with
  `kestrike-bind: AlreadyBound`, whoever holds the lock. So behind a stopped client this step would
  refuse all the same: the directory records a bound device, and a new bind there follows a release of
  that binding, whose retry behind a client the Rollback states. Leave the client as it is and escalate
  to `{escalation_owner}` with the line, the reads
  above and the output of `ls -ln {bind_state_dir}`. A client whose journal holds the line
  `kestrike: a stop of the client's dataplane stayed unproven or passed its deadline; custody stays held until the host is contained`
  is parked behind a stop its device did not prove: it keeps its memory and both its locks, so that no
  other process takes memory the device may still write. Leave that process as it is, and do not stop
  its unit: the unit's stop timeout would end the process and free the lock with the device
  uncontained. Start nothing on `{bind_host}`, run no bind and no release, and escalate to
  `{escalation_owner}` for the host's containment, with the journal's line and the reads above.
  Where the lock is held with no client up and no
  bind or release running, do not remove or replace `bind.lock`: the next command would then lock a new
  file while the holder keeps the old one. Escalate to `{escalation_owner}` with the line and the output of
  `ls -ln {bind_state_dir}/bind.lock` and `ps -o pid,user,lstart,args -p <pid>`. Where the read prints no
  line, it settles nothing: the refused lock can be a device's, which the tool takes under
  `/run/kestrike-bind` behind this one, the file system can list its locks under another device number
  than `stat` reads, or the holder let go between the refusal and the read. Stop no process on it, and
  escalate to `{escalation_owner}` with the output.
  `kestrike-bind: Lock(Custom { kind: PermissionDenied, error: LockOwnerRefusal { owner: <n>, directory: <m> } })`:
  the file `bind.lock` of `{bind_state_dir}` belongs to user `<n>` and the directory to user `<m>`. The
  tool takes only a lock file that its directory's owner owns, whoever runs it; it took no lock, and the
  refusal comes ahead of the checks of the devices and of every driver write. Escalate to `{escalation_owner}` with the output of
  `ls -lnd {bind_state_dir} {bind_state_dir}/bind.lock`.
  The tool makes `bind.lock` with mode `0600`, where the directory holds none and the tool runs as the
  directory's owner. A lock file that an earlier build left at a wider mode, as
  `-rw-r--r--`, refuses nothing: the first bind, release or client start that opens the lock file sets it to
  `-rw-------`, ahead of its attempt at the lock, and goes on; one that finds the lock held has set the mode
  too. That change keeps out later opens only. A process of another user that opened the file while it
  stood at the wider mode keeps its descriptor, and through it can still take the lock for as long as it
  runs: a bind, a release and a client's start are then refused with `Lock(Kind(WouldBlock))`, and a
  client's `check` answers `check:running` with no start up. So where `ls -ln {bind_state_dir}/bind.lock`,
  read ahead of the first bind, release or client start by this build, showed another mode than
  `-rw-------`, or where the mode the file stood at is not known, show behind that first command that no
  other process has the lock file open. As root, in the host's PID namespace, with no bind, release or
  client of this directory running:
  `set -- /proc/[0-9]*/task/[0-9]*/fd; find -L "$@" -maxdepth 1 -samefile {bind_state_dir}/bind.lock 2>/dev/null`
  prints one line `/proc/<pid>/task/<tid>/fd/<n>` for each descriptor that a task holds on the lock file,
  and no line where none does. The `set` expands the pattern ahead of the read's start, so the read's own
  `find`, which holds the file while it runs, is not among the tasks it reads. For a line, read the process
  with `ps -o pid,user,lstart,args -p <pid>`, stop it by the procedure of the service it belongs to, and
  run the read again; where a line stays, or the process belongs to no service the operator can name,
  escalate to `{escalation_owner}` with the lines and that output, and do not remove or replace `bind.lock`.
  The read sees the descriptor tables of the tasks that stand at its instant, as step 2's read does: a
  descriptor in flight between two processes, a task the host is still starting and a ring's registered
  file it does not see.
  `kestrike-bind: Lock(Custom { kind: PermissionDenied, error: ... })` with one of five texts, each ahead of
  the checks of the devices and of every driver write, and each with no lock held behind it. The first is
  `the directory of user <m> holds no lock file bind.lock, and user <n> makes none there`:
  the directory holds no lock file and belongs to another user than the one the tool runs as, and the
  tool made none; only the directory's owner makes the lock file, by a bind, a release or a client's
  start of its own.
  `the lock file bind.lock has <k> names, and a lock file has one`: `bind.lock` is a second name of another
  file, whose mode the tool left as it stood.
  `the lock file bind.lock stands on another mount than its directory`: a mount covers the entry.
  `the lock file bind.lock reads mode <mode> behind its change to 600`:
  the file system took the change of mode without an error and did not make it, and the tool gave the
  lock back. A text that ends `is the kernel's overflow user ID`: the directory's owner reads as the ID
  under which the kernel shows every user that the shell's user namespace does not map, and the tool
  opened no lock file. For each of the
  five, do not remove, replace or give away `bind.lock`: escalate to `{escalation_owner}` with the output
  and that of `ls -lind {bind_state_dir} {bind_state_dir}/bind.lock`. Any other refusal, or a failed driver
  step, which prints the device's state: escalate to `{escalation_owner}` with the output.
  Behind a bind that printed `bound`, an owner's attach that refuses with `ExtendedReportUnsupported`: the
  attach found bit 0 of CTRATT clear on the controller. The refusal is the attach's, and the bind stands:
  the controller stays on `vfio-pci` until the release of this step's Rollback, with the same
  `--other-state-dir` arguments as the bind, returns it to `nvme`. Where the owner also printed
  `kestrike: the refused attach kept the controller attached; custody stays held until the host is contained`,
  the attach's own detach failed: that process does not end by itself and keeps the controller. Leave the
  process and the bind as they are, run no release, and escalate to `{escalation_owner}` at once, whatever
  step 1's read had printed, with that read as recorded and the owner's lines. Where the owner printed no
  such notice, the controller is not shown detached: the attach returns the same refusal where its own
  detach failed, and only an owner that attaches through the wrapper that holds custody (`attach_or_hold`)
  prints the notice, once, with a failed write dropped. Run that release only where the owner's operator
  confirms both: that the refused attach returned through a path that detached the controller, as that
  wrapper's return of the refusal to its caller shows, and that the owner's process then ended normally, by
  its own exit: while that process runs, the release refuses and restores nothing. Where the owner's process
  ended by a panic or was killed, where the owner recorded a stop as unproven, where the owner attaches
  outside that wrapper, as a case of the hardware lane does, where the detach is not known, or where the two
  are not confirmed within `{bind_wait}`: run no release, start no new bind, leave the bind and a process
  that still runs as they are, and escalate to `{escalation_owner}` with the owner's full output and step 1's
  read as recorded, whatever that read had printed; the services stay stopped. Where the release prints
  anything but `released` or exits with another status than 0, leave the bind as it is, start no new bind
  and escalate to `{escalation_owner}` with the output, whatever step 1's read had printed; a release that
  prints `RecordChanged` follows the Rollback. Behind a release that printed `released` and exited 0: where
  step 1's read had printed `io2` and `True`, escalate to `{escalation_owner}` with that read as recorded and
  the attach's refusal. Where it had not, the bind was made past step 1's stop: the release ends the
  procedure, and a new bind starts at step 1.
- **Retry or reconcile:** each run of this step follows a fresh read of step 2.
- **Rollback or roll-forward:** `kestrike-bind --release --state-dir {bind_state_dir}`, with
  `--other-state-dir {other_state_dir}` for each other owner as in the bind, returns the controller to `nvme`. A
  release reads the other owners' records by the same check (`Binder::release` in `bind/binder.rs`). It returns
  nothing that a process lost to a miss. Nor does it return a store that the count's set of the block size
  dropped. A release that prints `kestrike-bind: RecordChanged { state_dir: "<directory>" }` refused before
  any restore, for the cause the Deviation states: run it again with the same `--other-state-dir` arguments
  once the other owner's operation has ended, as that owner's operator confirms when its `kestrike-bind`
  command returns. Where no bind or release of that owner was running, where its end is not confirmed within
  `{bind_wait}`, or where the refusal stays, escalate to `{escalation_owner}` with the output. A release
  that prints `Lock(Kind(WouldBlock))`, or one of the other refusals the Deviation states for the lock of
  `{bind_state_dir}`, refused ahead of every restore. It follows the Deviation's reads of the holder and
  its branches, with two differences. First, where the Deviation's retry is step 2 and this step again,
  a release's retry is the release itself, run again with the same arguments. Step 2's read and this
  step's bind belong to a bind, and a refused release runs neither. Second, a release needs the end of
  a client that holds the lock, and reads that end ahead of its retry. A parked client is left as the
  Deviation says, and no release runs beside it. A client that is not parked is stopped by its unit,
  `systemctl stop {client_unit}`, by the procedure of the service it belongs to. Run the release again
  only where both hold. One: the client's
  process ended by its own exit inside the unit's stop timeout, so `systemctl show -p Result {client_unit}`
  does not read `Result=timeout`. Two: the client's state directory holds an `end` record of the `ready`
  record's run with nothing held, so `grep -x 'run=.*' {client_state_dir}/ready {client_state_dir}/end`
  prints one line for each record with one value, and `grep -x 'held=.*' {client_state_dir}/end` prints
  `held=none`. Where the stop did not return inside the stop timeout, the service manager ended the
  process, the `end` record is absent or names another run, `held` reads another value, or the journal
  holds the line of the park: the stop is unproven. The lock can be free by then, and the device is not
  contained. Run no release and no bind, start no client on `{bind_host}`, leave a process that still
  runs as it is, and escalate to `{escalation_owner}` for the host's containment, with the unit's journal
  and the reads above.
- **Evidence:** the tool's output and exit status, and the `driver` link read after it.
