# RB-bind-volume: bind a volume's controller to vfio-pci

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 1 |
| Status | DRAFT |
| Outcome | The volume's NVMe controller is on `vfio-pci`, the mappings file of `{bind_state_dir}` records it, and no process held the volume's namespace open when the controller left the kernel's `nvme` driver. |
| Applies to / excludes | A bind of a volume of kind `ebs` by `kestrike-bind --volume`, alone or with an ENI, on any host, a hardware lane's host included. The command of step 3 carries neither `--kind` nor `--serial`, and the tool binds under kind `ebs` where `--kind` is absent (`DeviceRequest::stated` in `bind/kind.rs`). Excludes a bind of kind `nvme` or `hdd`, which takes those options, the ENI's own conditions, which the tool's help text states, and a release. |
| Entry conditions | The volume is attached to `{bind_host}`, its controller is on the kernel's `nvme` driver, and every service that opens the volume's namespace on that host is stopped and stays stopped until step 3 returns. |
| Global abort | Step 2 prints a line behind its two headings. A process that opens the namespace starts, or is started, between step 2 and the return of step 3. |
| Required access | Root on `{bind_host}`, in the host's PID namespace, with the host's own `/proc` and `/sys` (steps 1, 2 and 3); `{wc_manifest}`, `{bind_state_dir}` and each other owner's `{other_state_dir}` (step 3). |
| Decision authority | `{oncall}` |
| Highest effect and overlays | IRREVERSIBLE (step 3, where a process holds the namespace open and the tool's check misses it: what that process loses does not return); step 3 is otherwise REVERSIBLE by a release; steps 1 and 2 READ-ONLY |
| Execution ownership | `{oncall}` executes, and makes step 2's read right before step 3. |
| Verification | Step 2's last read, made right before the bind, printed no line behind its two headings; the tool printed `bound` and exited 0; the controller's `driver` link names `vfio-pci`. |
| Escalation | `{escalation_owner}` |
| Entry points | A planned action: a bind of a volume. |
| Evidence | Step 1's controller and namespace, each read of step 2 with its time and output, the tool's output and exit status, in `{evidence_store}`. |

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
  error lines, if any, a read as root prints on a host at rest, and no run has followed `map_files`. The read
  ran 0 times on an NVMe namespace.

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
- **Action:** as root, in the host's PID namespace, run the block under these fields. Behind its two headings it
  prints one line for each descriptor and each memory mapping that is open on one of those devices, by device
  number, with the process it belongs to; one line for each mapping of a file of one of those names, for each
  thread; and one line for each file of one of those names that a ring holds registered. Behind those it prints
  one line for each error of a scan, which starts with the name of the program that failed (`find:`, `stat:`,
  `grep:`, `sed:` or `xargs:`). It leaves out the two errors that a process which ended during the read
  produces under its own `/proc/PID`: no such file or directory, and no such process. No scan opens a
  directory named `net`: no scan reads one, and the kernel refuses the listing of the `net` directory of a
  process that has ended and is not yet reaped, and of one whose first thread has exited.
- **Expected invariant:** no line behind the two headings: 0 processes hold the namespace open.
- **Timeout:** none; the read ends by itself, in seconds on a host with many processes.
- **Deviation:** a line: a holder stands, or a scan could not read. Do not bind. A holder's line names the
  process by its path (`/proc/PID/task/TID/...`). Stop that process by the procedure of the service it belongs
  to, or wait for it to end, then run this step again from its start. A holder that looks idle is no exception:
  what a miss costs falls on writes the holder has already made. A holder that cannot be stopped: escalate to
  `{escalation_owner}`.
  An error's line names what a scan could not read, and the read shows nothing for it: a process the read
  could not see into is not shown to hold nothing. Check the required access, root in the host's PID namespace
  with the host's own `/proc`, and run this step again from its start; where the line stays, escalate to
  `{escalation_owner}` with the read's output.
- **Retry or reconcile:** repeat until a read prints no line behind its two headings. Each read stands for its
  own moment only.
- **Rollback or roll-forward:** none; the step changes nothing.
- **Evidence:** each read's output and time.

```sh
want=$(cat /sys/block/$ns/dev /sys/block/$ns/$ns*/dev 2>/dev/null | while IFS=: read -r major minor
  do printf 'block special file %x:%x /proc\n' $major $minor; done
  cat /sys/class/nvme/$ctrl/dev /sys/class/nvme/$ctrl/ng*/dev 2>/dev/null | while IFS=: read -r major minor
  do printf 'character special file %x:%x /proc\n' $major $minor; done)
names=$(ls -d /sys/block/$ns /sys/block/$ns/$ns* /sys/class/nvme/$ctrl /sys/class/nvme/$ctrl/ng* 2>/dev/null |
  sed 's,.*/,,' | paste -s -d '|')
echo "looks for: $names"; echo "$want" | sed 's, /proc$,,' | paste -s -d ';'
{ errors=$( export LC_ALL=C
    { ( find /proc -maxdepth 5 -name net -prune -o -path '/proc/[0-9]*/task/[0-9]*/fd/*' -print0
        find /proc -maxdepth 3 -name net -prune -o -path '/proc/[0-9]*/map_files/*' -print0 ) |
        xargs -0 -r stat -L -c '%F %t:%T %n' | grep -F "$want"
      find /proc -maxdepth 4 -name net -prune -o -path '/proc/[0-9]*/task/[0-9]*/maps' -print |
        xargs -r grep -H -E "[ /]($names)( \\(deleted\\))?\$"
      find /proc -maxdepth 5 -name net -prune -o -path '/proc/[0-9]*/task/[0-9]*/fd/*' \
        -lname 'anon_inode:\[io_uring\]' -print |
        sed 's,/fd/,/fdinfo/,' | xargs -r grep -H -E "^ *[0-9]+: (.*/)?($names)(\\\\040\\(deleted\\))?\$"
    } 2>&1 >&3 | grep -v -E "/proc/[0-9]+.*: No such (file or directory|process)\$" ); } 3>&1
[ -z "$errors" ] || printf '%s\n' "$errors"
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
  refuses.

### Step 3: Bind

- **Effect:** IRREVERSIBLE where a process holds the namespace open and the tool's check misses it; otherwise
  REVERSIBLE by a release
- **Precondition:** step 2, made by the operator who binds, right before this step, printed no line behind its
  two headings; no service that opens the namespace has started since.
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
  the check could
  not finish its reading of the processes, as on a host that keeps starting tasks, and the controller is still
  on `nvme`; run step 2 and this step again once the starts have stopped. Any other refusal, or a failed driver
  step, which prints the device's state: escalate to `{escalation_owner}` with the output.
- **Retry or reconcile:** each run of this step follows a fresh read of step 2.
- **Rollback or roll-forward:** `kestrike-bind --release --state-dir {bind_state_dir}`, with
  `--other-state-dir {other_state_dir}` for each other owner as in the bind, returns the controller to `nvme`. A
  release reads the other owners' records by the same check (`Binder::release` in `bind/binder.rs`). It returns
  nothing that a process lost to a miss.
- **Evidence:** the tool's output and exit status, and the `driver` link read after it.
