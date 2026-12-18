# RB-bind-volume: bind a volume's controller to vfio-pci

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 17 |
| Status | DRAFT |
| Outcome | The volume's NVMe controller is on `vfio-pci`, the mappings file of `{bind_state_dir}` records it, and no process held the volume's namespace open when the controller left the kernel's `nvme` driver. |
| Applies to / excludes | A bind of a volume of kind `ebs` by `kestrike-bind --volume`, alone or with an ENI, on any host, a hardware lane's host included. The command of step 3 carries neither `--kind` nor `--serial`, and the tool binds under kind `ebs` where `--kind` is absent (`DeviceRequest::stated` in `bind/kind.rs`). Excludes a bind of kind `nvme` or `hdd`, which takes those options, the ENI's own conditions, which `kestrike-bind --help` prints, and a release. |
| Entry conditions | The volume is attached to `{bind_host}`, its controller is on the kernel's `nvme` driver, and every service that opens the volume's namespace on that host is stopped and stays stopped until step 3 returns. `{wc_manifest}`, which the operator file names for `{bind_host}`, is the write-combining manifest that the deployment approving the host's kernel and VFIO modules wrote for the kernel `{bind_host}` runs, named by an absolute path, as a file root owns and alone can write in a directory root owns and alone can write. It holds the lines whose forms `kestrike-bind --help` prints: one `kernel=<release>`, the running kernel's release as `uname -r` prints it; one `config_sha256=<hex>`, the SHA-256 of `/boot/config-<release>`; one `patch=<text>`; and one `module=<name>:<file>:<sha256>:<srcversion>` for each approved module, `vfio_pci` among them. `{bind_checkout}`, which the operator file names as well, is the checkout on `{bind_host}` of the revision `kestrike-bind` was built from, named by an absolute path, a tree root owns and alone can write on a local file system, of a type the tool trusts for its own paths (`bind/local_fs.rs`) other than overlayfs, since step 2 runs its script as root. For an owner's attach behind the bind, the volume, which this runbook binds under kind `ebs`, is a Multi-Attach io2 volume. The bind does not judge the volume type, and step 1 reads the volume's type and its Multi-Attach setting ahead of the bind: where its read prints anything but `io2` and `True`, or nothing, the procedure stops there. The owner's attach refuses a controller that reports bit 0 of CTRATT (support for a 128-bit host identifier) clear with `ExtendedReportUnsupported`, since that kind's ownership rests on NVMe reservations and its attach requires the extended form of the Reservation Report, which a controller offers where that bit is set. So the attach refuses a gp3 volume and an io2 volume without Multi-Attach, which the requirement takes to report that bit clear. A host prepared for a fault-injection profile whose attachment is `single` (`scripts/fis-profiles.json`) has a volume with Multi-Attach disabled: that volume is no Multi-Attach io2 volume, and step 1 stops there. A host bound by this runbook holds a volume with Multi-Attach enabled, and the target of a `single` profile is a volume without it: select no `single` profile on such a host (`docs/agents/ci.md`, under Hardware and FIS). |
| Global abort | Step 2 prints a line behind its two headings. Step 2's script exits with another status than 0. A process that opens the namespace starts, or is started, between step 2 and the return of step 3. |
| Required access | Root on `{bind_host}` with every capability, in the host's PID namespace and user namespace, and with the host's own `/proc` and `/sys`: the mount table of the shell names `/proc` once and as procfs with no `hidepid`, names `/sys` once and as sysfs, and names no mount at or inside a process's directory or the `block`, `class` or `devices` tree of `/sys` (steps 1, 2 and 3). The script of step 2 tests `CAP_SYS_PTRACE` and one of `CAP_SYS_ADMIN` and `CAP_CHECKPOINT_RESTORE`, and any other capability the kernel asks for shows as an error line of a scan; `{wc_manifest}` (steps 1 and 3), the checkout `{bind_checkout}` (step 2), `{bind_state_dir}` and each other owner's `{other_state_dir}` (step 3); `{ec2_read_role}`, through the profile `{ec2_read_profile}`, for step 1's read of the volume's type and its Multi-Attach setting, which runs where the operator holds that profile. |
| Decision authority | `{oncall}` |
| Highest effect and overlays | IRREVERSIBLE (step 3, where a process holds the namespace open and the tool's check and its count both miss it: what that process loses does not return; and where a process that holds the namespace open stores to it through a mapping while the tool's count sets the block size: the kernel can drop that store with no error, whatever the tool then answers); step 3 is otherwise REVERSIBLE by a release; steps 1 and 2 READ-ONLY |
| Execution ownership | `{oncall}` executes, and makes step 2's read right before step 3. |
| Verification | Step 2's last read, made right before the bind, printed no line behind its two headings, which hold step 1's device lines, and exited 0; the tool printed `bound` and exited 0; the controller's `driver` link names `vfio-pci`; the read of the record printed `1 1`. |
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
- Step 1's read of the manifest's owners and its one read of the manifest, step 2's read of the file-system
  types and its read of the script against `HEAD`, and the timeout's refusal of a relative `dir` and its
  comparison of the record with step 1's `id` and `bdf`: they ran on one aarch64 host (Linux 6.12) as an unprivileged user, step 1's block and step 3's
  read of the record under bash, and the timeout's reads under bash and dash. With the block's owner tests
  set to the user's own name and ID, the block printed the `namei` lines of the manifest's path and its
  `module=` lines from the one read; for a `module=` line outside the name grammar, its
  `manifest: malformed:` line; for an absent manifest and a FIFO at its path, its `manifest:` line, with no
  open of the FIFO; for a manifest in a directory its group can write, that directory's `namei` line with a
  `w` in the group's place and its `manifest: a name on the way is not root's alone` line, with no read;
  for a manifest the user cannot read, its `manifest: unread: status 1` line and no module line; and for a
  relative manifest path, its `manifest: no absolute path` line and no read. In a user namespace that maps the user to root, where `/` reads as the overflow user, the block printed
  `manifest: a name on the way is not root's alone` for every absolute manifest path, and so it did where
  `namei` was not found and printed no line of a name. The type read printed `58465342` for `/` and each name of a checkout on XFS, and, for paths through a relative link, a chain of two links, an absolute link and a link whose target ends in a
  newline, each name up to the link and each name of its target, that newline kept; `links: more than 40` behind the error lines of a loop of two links; `path: not absolute` for a relative path; `link: unread:` and no further line where `readlink` failed on a link, also under `set -e` and where it printed a target ending in `.` before it failed; `1021994` for a tree on tmpfs; `9fa0`, procfs's type, for a path under `/proc`; `794c7630` for each name of a checkout in an overlay mounted in a user namespace; and for a path that holds no checkout, an error line for each missing name. The `git` read printed two equal blob IDs for a checkout at its `HEAD`
  and for a script as `HEAD` holds it; two different IDs for a script edited in the working tree, also where
  its index entry was marked unchanged, for which `git diff --quiet` exits 0, and where a clean filter was
  configured; one ID for a script replaced by a link to a file of the same bytes and for a FIFO at the script's path,
  which it did not open; and an error line for each command at a path that holds no checkout. Step 3's read of the record printed `1 1` for a record of step 1's
  address and volume, `1 0` for a record of another volume, `0 1` for one of another address, `0 2` for a
  record of another address with two lines of step 1's volume, `0 0` for a record of neither, the error of
  `awk` for an absent record, and nothing, at status 124 behind 10 seconds, for a FIFO at the record's
  path. With step 1's `id` and `bdf` and the command's ENI given to the shell, the timeout's reads printed the
  record and the controller's two lines for a record of step 1's volume, in either form of its ID, and
  address, and the ENI's two lines for a record of the command's ENI; the `not the ENI of the command as run` line and no read of the ENI for a record of another ENI, for one of
  two `eni.id=` lines and for a shell given no ENI; the `record: names no one nvme.volume=` line and no read for a record of another volume, of two
  volumes, of none and for a shell without step 1's values; the `not step 1's address` line and no read of the controller or the ENI for a record of another address;
  the `nvme.bdf: none` and the `not one PCI address` lines and no read of the ENI for a record that names an
  ENI beside no controller address, beside two and beside one outside the address form; and the `record: refused:` line and no `ls`
  line for a relative `dir`. They ran 0 times as root, 0 times on a FUSE or network file system, and 0 times
  with a `find`, `head` or `ls` that passed its bound.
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
  Then, as root on `{bind_host}`, run the block under these fields. Run steps 1 to 3 in one root shell of a
  terminal session that outlives the operator's connection, such as a window of a terminal multiplexer: the
  blocks keep their names in that shell for steps 2 and 3, and a hangup ends the tool of step 3, which sets
  no handler for it, between its device writes. The first block finds the controller whose serial
  is `{volume_id}` without its hyphen, as the tool does (`Host::resolve` in `bind/identity.rs`), and keeps its
  name, its namespace's name and its PCI address in `ctrl`, `ns` and `bdf` for steps 2 and 3. Behind the
  controller's line it prints one line for the namespace, each of its partitions and each of the two
  character devices, the controller's and the namespace's, with its name, its kind and its device number in
  hexadecimal as `major:minor`, in the words and the base of step 2's second heading. Where
  `{volume_id}` is empty, stands as written in braces or is not `vol-` or `vol` and hexadecimal digits, where
  no controller carries its serial, where two or more do and where the controller lists no namespace or more
  than one, the block prints one line that begins `stop:` and says which, names the controllers where two or
  more carry the serial, and keeps no name and no address. Then, in the same shell, run the second block,
  the read of the VFIO posture and modules: it prints the mounts at `/sys` and under `/sys/bus`,
  `/sys/class` and `/sys/module` from the mount table, or `mount table: unreadable`; what
  `/sys/class/iommu` lists, whose units are the guest IOMMU the tool reads; what
  `/sys/module/vfio/parameters/enable_unsafe_noiommu_mode` holds; whether `/sys/bus/pci/drivers` lists
  `vfio-pci`; and for `vfio`, `vfio_pci_core`, `vfio_pci` and each module the manifest approves, the
  manifest's `module=` line for it and what its `initstate` and its `srcversion` under `/sys/module` hold.
  It reads the owners of the manifest and of each directory on the way to it, `LC_ALL=C namei -l "$manifest"`, and judges them by step 2's rule for the checkout. It reads the manifest once, into `mtext`, within 10 seconds, only where each of those
  names holds that rule and `{wc_manifest}` is a regular file root owns and alone can write, as the tool requires, and takes the names, the malformed lines and each module's line from that text; it prints a `manifest:` line otherwise. The tool checks the manifest's owner and mode again at its own open, on the descriptor whose bytes it parses (`WcManifest::read` in `bind/wc.rs`, which refuses with `Manifest("mode")` or `Manifest("owner")`), and each module file's owner and mode by its refusal `must be root-owned and writable by root only`. Each read of a file prints its path and its text,
  or the error of its read behind the path, in the C locale. These are the reads of the posture and the
  modules that the tool's checks take (`Host::check_wc` and `Host::check_wc_loaded` in `bind/wc.rs`, which
  refuse with `Wc(...)`, and `Binder::vfio_ready` in `bind/binder.rs`, which refuses with `Posture`). The
  controller's IOMMU group, which `Binder::vfio_ready` reads as well and refuses with `Group`, the block
  leaves to the tool, and step 3 escalates that refusal.
- **Expected invariant:** the read prints one line: `io2`, a tab and `True`. The block prints one controller
  name, one namespace name, one PCI address and a driver link that ends in `/nvme`, then one line for the
  namespace, one for each of its partitions and one for each of the two character devices, each with its
  kind and its device number. The second block prints the posture and the modules the tool accepts:
  - one mount line, `mount: /sys root / type sysfs`, and no `mount table: unreadable`;
  - with a guest IOMMU, one name or more behind `/sys/class/iommu:`, and the parameter's line ends in `N` or in
    `No such file or directory`; without one, nothing or `No such file or directory` behind
    `/sys/class/iommu:`, the parameter's line ends in `Y`, and `{bind_host}` stands on the no-IOMMU allowlist
    `{no_iommu_allowlist}`;
  - `vfio-pci driver: listed`;
  - `namei` prints the manifest's path and one line for each name on the way to it, each line but a link's,
    whose mode begins with `l`, with the owner `root` and no `w` in the group's and the others' places of its
    mode;
  - no `manifest:` line; a `module=vfio_pci:` line; and behind each `module=<name>:<file>:<sha256>:<srcversion>`
    line the line `/sys/module/<name>/srcversion: <srcversion>` with that line's last field. The tool judges
    an approved module by its `srcversion` alone: its `initstate` line judges nothing;
  - for each of `vfio`, `vfio_pci_core` and `vfio_pci` with no `module=` line, the line
    `/sys/module/<name>/initstate: No such file or directory`: the module is not loaded, and its `srcversion`
    line judges nothing.
- **Timeout:** none; the two blocks' reads return at once. No wait stands in for the line of the volume's
  read: while that line is not printed, the Deviation holds.
- **Deviation:** the read printed anything but that one line (another type, `False`, an error line, an empty
  reply) or gave no reply: stop ahead of step 2 and make no bind for an owner's attach. The volume is not
  shown to be a Multi-Attach io2 volume, and the bind does not refuse it. The volume of a host prepared for a
  fault-injection profile whose attachment is `single` stops here: its Multi-Attach setting is disabled, and
  on a host this runbook binds no `single` profile is to be selected (Entry conditions). The block: a line
  that begins `stop:`: stop there, since it kept no name and no address. For an ID that is empty, in braces
  or of another form, take `{volume_id}` from the planned bind and run this step again from its first read,
  since the provider's read named the same ID. Where no controller carries the serial, the volume is not
  attached to `{bind_host}`, or its controller has left `nvme`, as it does in a bind, and where
  `{bind_state_dir}/mappings`, read as step 3's Timeout reads the record, which opens it only where `find`
  names it a regular file root owns and alone can write and lists the entry's own line otherwise, records
  `{volume_id}` in its `vol-` form, or lists the entry's own line, escalate to `{escalation_owner}` with
  that read's output. Where two or more carry it, the tool refuses with `identity: duplicate`. A name missing, more than one of a kind, or another driver: stop. In those cases
  the tool refuses the volume as well.
  The second block: any other output than its Expected invariant: stop ahead of step 2, make no bind, and
  escalate to `{escalation_owner}` with the block's output. The host's provisioning loads the approved
  modules and sets the posture, and no line of this runbook loads a module, sets the parameter or writes the
  manifest. Each such output shows a state the tool refuses ahead of every driver write, but for a mount
  under `/sys/bus`, `/sys/class` or `/sys/module` over no path the tool reads and a second sysfs mount at
  `/sys`, which step 2's read refuses. The tool prints the refusal of its first check that meets the state,
  its kernel check, then its module check, then its posture check:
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

  A line of `namei` for the manifest with another owner than `root`, or with a `w` in the group's or the
  others' place, on any name but a link, which the block marks with its line
  `manifest: a name on the way is not root's alone` and reads no manifest behind: another user can replace
  the manifest between this read and step 3's open; make no bind, and escalate to `{escalation_owner}` with the
  lines. A `manifest: no absolute path` line: `{wc_manifest}` names a path relative to the shell's working directory,
  which `namei` does not judge; check it against the operator file and run the block again, and where the line
  stays, escalate to `{escalation_owner}` with it. A `manifest: unread:` line: the one read of the file failed or
  passed 10 seconds, and the block took
  no module line from it; run the block again, and where the line stays, escalate to `{escalation_owner}`
  with the block's output.
  A `manifest:` line: `{wc_manifest}` names no regular file root owns and alone can write, and step 3 would
  refuse with `Manifest("file")`, `Manifest("mode")` or `Manifest("owner")`; check it against the operator
  file and run the block again, and where the line stays, escalate to `{escalation_owner}` with it. A
  `manifest: malformed:` line, or one module's `module=` line printed twice: step 3 would refuse with
  `Manifest("module")`; escalate to `{escalation_owner}` with the block's output.
- **Retry or reconcile:** repeat freely.
- **Rollback or roll-forward:** none; the step changes nothing. The services stopped for an attempt that is
  abandoned here are handed back once no bind is in progress and the controller is on `nvme`; for a retry
  that is pending they stay stopped.
- **Evidence:** the read's command as run with its line, the block's printed lines, and the second block's
  output.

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
if table=$(cat /proc/self/mountinfo); then
  printf '%s\n' "$table" | awk '$5 == "/sys" || $5 ~ "^/sys/(bus|class|module)(/|$)" { print "mount:", $5, "root", $4, "type", $(NF-2) }'
else
  echo "mount table: unreadable"
fi
printf '/sys/class/iommu: %s\n' "$(LC_ALL=C ls -A /sys/class/iommu 2>&1 | sed 's/^ls: .*: //' | paste -s -d ' ')"
say /sys/module/vfio/parameters/enable_unsafe_noiommu_mode
[ -d /sys/bus/pci/drivers/vfio-pci ] && echo "vfio-pci driver: listed" || echo "vfio-pci driver: not listed"
if case $manifest in /*) false ;; *) true ;; esac; then
  echo "manifest: no absolute path"
elif ! LC_ALL=C namei -l "$manifest" | awk '{ print } NR > 1 && $1 ~ /^[-dbcps][-r]/ && ($2 != "root" || substr($1, 6, 1) == "w" || substr($1, 9, 1) == "w") { bad = 1 } END { exit bad || NR < 2 }'; then
  echo "manifest: a name on the way is not root's alone"
elif [ -z "$(find "$manifest" -maxdepth 0 -type f -user 0 ! -perm /022 2>/dev/null)" ]; then
  echo "manifest: no regular file root owns and alone can write"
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

- **Effect:** READ-ONLY
- **Precondition:** step 1's block named one controller and one namespace, in the same shell, step 1's
  second block printed its Expected invariant, and step 1's read printed `io2`, a tab and `True`.
- **Target proof:** the first two lines the read prints: the names it looks for and the device numbers are those of
  step 1's namespace, its partitions and the two character devices. The first heading holds the names of
  step 1's device lines, and the second heading holds their kinds and their numbers, in hexadecimal
  `major:minor`, as many as step 1 printed device lines; the two lists can stand in another order.
- **Action:** as root, in the host's PID namespace, from any directory, first read the owners of the script and of each directory on the way to it,
  `LC_ALL=C namei -l {bind_checkout}/scripts/bind-holders.sh`; then the type of the file system of `/` and of each name the kernel passes on the way to
  the script, one name at a time as the kernel resolves the path, the names of each link's target among them:
  `rest={bind_checkout}/scripts/bind-holders.sh; cur=; n=0; case $rest in /*) LC_ALL=C stat -f -c '%t %n' -- / ;; *) echo "path: not absolute"; rest= ;; esac; while [ -n "$rest" ]; do c=${rest%%/*}; if [ "$c" = "$rest" ]; then rest=; else rest=${rest#*/}; fi; case $c in ''|.) continue ;; esac; q=$cur/$c; LC_ALL=C stat -f -c '%t %n' -- "$q" 2>&1; if [ -L "$q" ]; then n=$((n + 1)); if [ "$n" -gt 40 ]; then echo "links: more than 40"; break; fi; if ! t=$(readlink -- "$q"; s=$?; echo .; exit $s); then echo "link: unread: $q"; break; fi; t=${t%.}; t=${t%?}; case $t in /*) cur= ;; esac; rest=$t${rest:+/$rest}; else cur=$q; fi; done`;
  then, only where those two reads hold what the Expected invariant states of them, whether the
  script's bytes equal the blob of the checkout's `HEAD`, by the blob's ID and the ID of the file's bytes as
  they stand, which no filter, attribute or index entry of the checkout changes, and that second ID only
  where the script is a regular file:
  `git -C {bind_checkout} rev-parse --verify HEAD:scripts/bind-holders.sh; find {bind_checkout}/scripts/bind-holders.sh -maxdepth 0 -type f -exec timeout 10 git -C {bind_checkout} hash-object --no-filters -- scripts/bind-holders.sh \;`;
  and run the command under these fields where the three reads hold what the Expected invariant states of
  them. Two equal lines show that the script's bytes in the working tree equal the blob that `HEAD` holds,
  and that alone: no build of `kestrike-bind` records the revision it was built from, so no read here compares `HEAD`
  with the binary's revision.
  It runs the script of the checkout `{bind_checkout}`, which the operator file names: the checkout on
  `{bind_host}` of the revision `kestrike-bind` was built from. `scripts/bind-holders.sh` is the read. It
  takes the controller's name, refuses a controller that does not list exactly one namespace, and prints
  two headings: the names and the device numbers it looks for. Behind its two headings it prints one line
  for each descriptor and each memory mapping that is open on one of those devices, by device number, with
  the process it belongs to; one line for each mapping of a file of one of those names, for each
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
- **Expected invariant:** `namei` prints the script's path and one line for each name on the way to it, each
  line but a link's, whose mode begins with `l`, with the owner `root` and no `w` in the group's and the
  others' places of its mode. The type read prints one line for `/` and one for each name on the way, the names of each
  link's target among them, and no `path:`, `links:` or `link:` line, and each opens with a type of `LOCAL` in `bind/local_fs.rs` but overlayfs, in the hexadecimal `stat`
  prints: `1021994` (tmpfs), `ef53` (ext2, ext3 and ext4), `58465342` (XFS), `9123683e` (Btrfs), `f2f52010`
  (F2FS) or `ca451a4e` (bcachefs). The tool also trusts overlayfs for its own state directory; step 2 does
  not, since an overlay reports the owner and mode of the layer that backs each entry, which its type read
  does not show, and root runs the script step 2 vouches for. The `git` read prints two lines that hold the same blob ID. The script prints no line behind the two headings: 0 processes hold the
  namespace open. The script exits 0.
- **Timeout:** none; the read ends by itself, in seconds on a host with many processes.
- **Deviation:** headings whose names or numbers differ from step 1's device lines, at exit 0 or 1: the read
  looked for other devices than step 1 named, and no line behind them shows a holder of step 1's namespace
  or its absence. Do not bind, and stop no process on such a read; run step 1 and this step again, and where
  the headings still differ, escalate to `{escalation_owner}` with both outputs. Behind headings that hold
  step 1's device lines, a line: a holder stands, or a scan could not read. Do not bind. A holder's line
  names the process by its path (`/proc/PID/task/TID/...`). Stop that process by the procedure of the service
  it belongs to, or wait for it to end, then run this step again from its start. A holder that looks idle is
  no exception: what a miss costs falls on writes the holder has already made. A holder that cannot be
  stopped: escalate to `{escalation_owner}`.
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
  A line of `namei` with another owner than `root`, or with a `w` in the group's or the others' place, on any
  name but a link: another user can change the script that runs as root, and its output shows nothing. Run
  no script, and escalate to `{escalation_owner}` with the lines.
  A line of the type read that opens with another type, as an overlay (`794c7630`), a FUSE file system
  (`65735546`) and the network file systems (NFS `6969`, CIFS `ff534d42`, SMB2 `fe534d42`) do, that holds an error, but for the missing script's below, or that says `path: not absolute`, `links: more than 40` or `link: unread:`: the
  owner and mode that `namei` printed for that name can be what a daemon, a server or an overlay's backing layer reports, and its output shows nothing. Run no script, and escalate to `{escalation_owner}` with the lines. Two `git` lines that differ: the script in the working tree differs from the blob
  of `HEAD`; one line: the script is no regular file, a link or a FIFO among them, or its hash passed
  10 seconds; an error line: `HEAD`
  holds no such blob, or the read could not compare them. Run no script, and escalate to `{escalation_owner}` with the lines and the output of `ls -lnd -- {bind_checkout}/scripts/bind-holders.sh`, which runs
  no program of the checkout's configuration. A line that says the script
  `{bind_checkout}/scripts/bind-holders.sh` does not exist, as `namei` prints it with
  `No such file or directory` and bash prints it for `sh` with exit 127
  (`sh: <path>: No such file or directory`): the script did not run, and `{bind_checkout}` names no
  checkout that holds it. Stop. Where the path differs from the checkout's path the operator file names,
  run this step again from its start with that path; where it is that path, escalate to
  `{escalation_owner}` with the line. Where `sh` is another shell, its line for a missing file differs, and
  its exit status can be 2: a line that names the script's path as missing is this case, whatever the exit
  status.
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
- **Retry or reconcile:** repeat until a read prints no line behind two headings that hold step 1's device
  lines and exits 0. Each read stands for its own moment only.
- **Rollback or roll-forward:** none; the step changes nothing.
- **Evidence:** the output of `namei`, of the type read and of the `git` read, the checkout's revision,
  `git -C {bind_checkout} rev-parse HEAD`, and each read's output, exit status and time.

```sh
sh {bind_checkout}/scripts/bind-holders.sh "$ctrl"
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
  two headings and exited 0, and its Target proof held; no service that opens the namespace has started since.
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
- **Expected invariant:** the tool prints `bound` with the mappings and exits 0,
  `readlink /sys/bus/pci/devices/$bdf/driver` then ends in `/vfio-pci`, and the record the bind wrote names step 1's address and volume:
  `v=${id#vol}; v=vol-${v#-}; LC_ALL=C timeout 10 awk -v a="nvme.bdf=$bdf" -v b="nvme.volume=$v" '$0 == a { x++ } $0 == b { y++ } END { print x + 0, y + 0 }' "{bind_state_dir}/mappings"`
  reads the record once and prints `1 1`.
- **Timeout:** `{bind_wait}`, on the operator's clock, from the start of this step's command to its return; a
  new run of this step starts it again. At its end with no return, leave the process running: press no key
  in its terminal, stop and kill no process, run no release and no second bind, and open no node of the
  namespace, since an open while the tool counts is a holder its count can miss. A return with no line of the
  tool and an exit status above 128, as a kill or a hangup leaves, and a session that ended with the tool in
  it, stand at the same place. A tool ended between its device writes can leave `driver_override` written,
  the controller unbound, or the block size set, though not every end leaves a size set, and a size left set
  beside another open file is read through by each later open and left (What has been run); with no other
  open file, the next open sets the size again, so no read shows what the tool left. From a second root shell
  on `{bind_host}`, over a connection of its own or in another window of that session, with no key sent to the tool's window, first give that shell step 1's `id` and `bdf`, as step 1's controller line and its Evidence hold them,
  and the ENI of the command as run, empty for a bind that takes no ENI:
  `id='{volume_id}'; bdf=<address>; eni='<the value of --eni>'` with the address of that line; then read the
  record the tool writes ahead of its count and of its first driver write, with
  `dir` set to the `--state-dir` of the command as run (`{bind_state_dir}` as the Action writes it,
  `/run/kestrike` where the command names none; name another directory than `{bind_state_dir}` in the
  escalation). The read opens the record once, where `find` names it a regular file root owns and alone can
  write, of no more bytes than the tool's bound for it (`MAPPINGS_BYTES`, 3276766), in a directory that, with
  each directory above it, root owns and alone can write, so that only root can replace the entry between the check and the read. The check reads
  by the path, inside that chain, as far as a shell's read reaches, and the descriptor that `head` then reads
  is not the one checked. It lists the directory's and the entry's own lines otherwise. A `dir` that is no
  absolute path it refuses with its `record: refused:` line, and lists nothing, since the second shell's
  working directory can differ from the tool's. Each `find`, the `head` and the `ls` stop at 10 seconds: a
  read of the file that fails or passes them prints its `record: unread:` line, keeps no text and shows no
  device's state, and a listing that passes them prints its `record: listing:` line:
  `dir={bind_state_dir}; rec=$dir/mappings; r=; ok=y; d=$dir; case $d in /*) ;; *) ok=; d=; echo "record: refused: $dir is no absolute path" ;; esac; while [ -n "$d" ]; do [ -n "$(LC_ALL=C timeout 10 find "$d" -maxdepth 0 -type d -user 0 ! -perm /022 2>/dev/null)" ] || ok=; [ "$d" = / ] && d= || { d=${d%/*}; d=${d:-/}; }; done; if [ -n "$ok" ] && [ -n "$(LC_ALL=C timeout 10 find "$rec" -maxdepth 0 -type f -user 0 ! -perm /022 -size -3276767c 2>/dev/null)" ]; then if r=$(LC_ALL=C timeout 10 head -c 3276766 -- "$rec"); then printf '%s\n' "$r"; else printf 'record: unread: status %s\n' "$?"; r=; fi; else r=; case $dir in /*) LC_ALL=C timeout 10 ls -lnd -- "$dir" "$rec" 2>&1; [ $? = 124 ] && echo "record: listing: passed 10 seconds" ;; esac; fi`.
  Where `ls` prints `No such file or directory` for the record, the path held no record at that read, and the
  read shows no device's state: a bind refused behind its count removes its record, and a block size it set
  can stand behind such a refusal (What the code does). A read that the kernel holds in an uninterruptible wait outlasts its bound, since no signal
  ends it: where the prompt does not return a few seconds behind the bound, leave that shell as it is and
  escalate from a third shell. Where `ls` prints the entry's line, the entry, its
  directory or one above it is not as the read requires: the read opened it not and shows no device's state.
  Then read the driver link and the override at each address the captured record names once, in the form the
  tool's record holds an address in (`canonical_bdf`), `nvme.bdf=` for the controller and, where the bind
  takes the ENI, `eni.bdf=` for the ENI, and only where the record holds one `boot=` line and it equals the running boot's ID, which the read
  prints, one `nvme.volume=` line, of step 1's `id` in its `vol-` form, and a `nvme.bdf=` of step 1's `bdf`; a key that stands twice, an empty one included, or holds another value prints its
  `not one PCI address` line and no read, and a record whose `nvme.bdf=` is absent, stands twice or holds another value
  reads neither device, and a record of another boot prints its `record:`
  line and no read:
  `h='[0123456789abcdef]'; b=$(cat /proc/sys/kernel/random/boot_id); echo "boot now: $b"; [ -n "$b" ] && [ "$(printf '%s\n' "$r" | LC_ALL=C grep -c '^boot=')" = 1 ] && [ "$(printf '%s\n' "$r" | LC_ALL=C grep -c -x "boot=$b")" = 1 ] || { [ -n "$r" ] && echo "record: of no boot or of another"; r=; }; v=${id#vol}; v=vol-${v#-}; [ -z "$r" ] || { [ "$(printf '%s\n' "$r" | LC_ALL=C grep -c '^nvme\.volume=')" = 1 ] && [ "$(printf '%s\n' "$r" | LC_ALL=C grep -c -x -F "nvme.volume=$v")" = 1 ]; } || { echo "record: names no one nvme.volume=$v, step 1's volume: no read"; r=; }; for key in nvme eni; do case $(printf '%s\n' "$r" | LC_ALL=C grep -c "^$key\.bdf=") in 0) [ "$key" = eni ] || [ -z "$r" ] || { echo "nvme.bdf: none: no read"; r=; }; continue ;; 1) ;; *) echo "$key.bdf: not one PCI address"; [ "$key" = eni ] || r=; continue ;; esac; dev=$(printf '%s\n' "$r" | LC_ALL=C sed -n "s/^$key\.bdf=//p"); case $dev in $h$h$h$h:$h$h:[01]$h.[01234567]) ;; *) echo "$key.bdf: not one PCI address"; [ "$key" = eni ] || r=; continue ;; esac; [ "$key" = eni ] || [ "$dev" = "$bdf" ] || { echo "nvme.bdf=$dev: not step 1's address $bdf: no read"; r=; continue; }; [ "$key" = nvme ] || { [ -n "$eni" ] && [ "$(printf '%s\n' "$r" | LC_ALL=C grep -c '^eni\.id=')" = 1 ] && [ "$(printf '%s\n' "$r" | LC_ALL=C grep -c -x -F "eni.id=$eni")" = 1 ]; } || { echo "eni.bdf=$dev: not the ENI of the command as run: no read"; continue; }; printf '%s driver: %s\n' "$dev" "$(LC_ALL=C readlink -v "/sys/bus/pci/devices/$dev/driver" 2>&1)"; ( printf '%s override: %s\n' "$dev" "$(LC_ALL=C cat "/sys/bus/pci/devices/$dev/driver_override" 2>&1)" ) & done`.
  Each override is read in a job of its own, since the kernel takes the device's lock to print it: an override
  line that has not printed a few seconds behind the prompt's return shows the lock held, as a driver write in
  progress holds it, and no key ends its read. Each line is a read of its own moment, and the tool can write
  between two of them: a driver line that ends in `No such file or directory` shows no driver link at its
  read, the device on no driver or no device at that address; one that ends in `/vfio-pci` or in the original
  driver shows the device there at its read, and an override of `(null)` shows none written at its read. Where the record holds no one `nvme.volume=` line of step 1's `id` in its `vol-` form, or its `nvme.bdf=`
  names another address than step 1's `bdf`, the read prints its `record: names no one nvme.volume=` line or
  its `not step 1's address` line and reads no device: the record is another bind's, or the second shell
  lacks step 1's values; say so in the escalation. Where it names `eni.bdf=` beside no `eni.id=` line or more than one, or beside one of another ENI than the
  command's, for a bind that takes no ENI
  as well, the read prints its `not the ENI of the command as run` line and reads no ENI: say so in the
  escalation as well.
  Escalate to `{escalation_owner}` with those reads and the tool's output. Where the tool returns behind the
  escalation, give its output and exit status to `{escalation_owner}`, who rules on the branch that follows.
  Each confirmation the Deviation and the Rollback wait for within `{bind_wait}`, another owner's operator's
  word that its `kestrike-bind` command returned and the owner's operator's word behind a refused attach, is
  a wait of its own, on the same clock, from the print of the refusal it answers to that operator's word.
- **Deviation:** the tool prints `kestrike-bind: identity: in-use device=` and a device's name: it found a
  use, in its check or at the count's second exclusive open, and left the controller on `nvme`; run step 2
  again, and where it prints no line behind its headings the use is a kernel-side one or one the read does not
  see: escalate to `{escalation_owner}` with the output. `kestrike-bind: Identity(OpenFile("<namespace>"))`,
  with the words that the kernel counts an open file the check's readings did not show: the kernel counted an
  open file of the namespace or of one of its partitions at the tool's last open, which the tool's check did
  not show. The controller is still on `nvme`, no driver attribute was written, the tool's record is removed
  and the device has the block size the tool found. The refusal is not without effect on that holder: the
  tool set the block size twice, and a store the holder made through a mapping meanwhile can be lost with no
  error (What the count costs a holder). Run step 2 again and, behind headings that hold step 1's device
  lines, stop what it prints, and have the data of each holder it names checked by the procedure of the
  service that holder belongs to before the service uses the volume again; for a holder whose service has no
  such procedure, escalate to `{escalation_owner}` with the output. Where it prints no
  line behind its headings, the open file is one the read does not see, a program that opened the device
  for that moment, as a probe of the device manager does, or a file the kernel has yet to release behind a
  process that ended a moment ago, as it releases a ring's registered files: run step 2 and this step again,
  and where the refusal stays, escalate to `{escalation_owner}` with the output.
  `kestrike-bind: identity: unverifiable what=canary`: the kernel refused the tool's set of the block size,
  as it does without `CAP_SYS_ADMIN`, and as a kernel that takes no block size above a page does for a
  namespace whose logical block size is the page size; nothing was set. Take the required access and run
  step 2 and this step again; where the refusal stays, escalate to
  `{escalation_owner}` with the output. `kestrike-bind: identity: unverifiable what=processes`:
  the check could
  not finish its reading of the processes, as on a host that keeps starting tasks, and the controller is still
  on `nvme`; run step 2 and this step again once the starts have stopped.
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
  and that of `ls -lind {bind_state_dir} {bind_state_dir}/bind.lock`.
  A refusal that a slip of this step's command, or of a file it names, causes prints its first line as each
  item below gives it. Behind it the tool prints `kestrike-bind: cause:` with the condition that failed, with
  the path, option, module or texts compared it holds, and `kestrike-bind: remedy:` with the tool's act for
  it. A usage line other than `choose one action` names its slip ahead of its semicolon and prints neither,
  and so do `must run as root` and `must run in the host's PID namespace`.
  Where a fix below differs from the remedy line, the fix below holds: no step of this runbook loads or
  unloads a module, sets the parameter, writes the manifest, a module file or a state directory, or boots a
  kernel. The tool wrote no driver attribute ahead of any of them, but in a bind that takes the ENI too,
  where `Posture`, `Wc(Loaded("<name>"))`, `Eni(NotFound)` and `Eni(Primary)` can come from the ENI's second
  check behind the controller's move to `vfio-pci` and its return to `nvme`: there run step 1 again ahead of
  step 2, since the controller's name can change. Make the fix, then run step 2 and this step again, with step 1's first block ahead of them where the fix
  changed `--volume`, and its second block where the fix changed `--wc-manifest`, since the command takes
  `id` and `manifest` from those blocks. Where the fix takes another
  shell, as a root shell of the host's own namespaces does, run step 1 again in that shell, in a session that
  outlives the connection, ahead of step 2, and take no name from the earlier shell. Where the same refusal
  returns behind its fix, or the fix needs a value the operator file does not hold, stop, keep the services
  stopped,
  and escalate to `{escalation_owner}` with both outputs.
  - A usage line, `kestrike-bind: <slip>; give --wc-manifest <file> with --volume <id> ...`, with exit 2: an
    argument is unknown, outside its grammar, given twice, without its value or missing, as
    `--wc-manifest is required` says, and nothing was read. Give the command as the Action writes it.
  - `kestrike-bind: choose one action; give ...`, with exit 2: the cause names `--eni` with no `--peer`,
    `--peer` with no `--eni`, a command that gives none of `--release`, `--volume` and `--eni`, or
    `--release` with an option of a bind, one of them or more. Give the command as the planned bind writes
    it, which carries no `--release`: `--eni` with a `--peer` for each peer it reaches, as the operator file
    gives them, where the bind takes the ENI, and no ENI option where it does not.
  - `kestrike-bind: must run as root` or `kestrike-bind: must run in the host's PID namespace`: take the
    Required access.
  - `kestrike-bind: <path> must be root's or the owner's, writable by them alone, on a local file system type`,
    `kestrike-bind: File exists (os error 17)` or `kestrike-bind: Not a directory (os error 20)`, with a cause
    that names the state directory or an entry on the way to it. Where `--state-dir` named another directory
    than `{bind_state_dir}`, give `{bind_state_dir}`. Where the cause names the overflow user, take a root
    shell of the host's own user namespace. Where it named `{bind_state_dir}` and the cause names no overflow
    user, the directory the operator file names fails the tool's check, which the other owners'
    `--other-state-dir` and the owner's client name as well: change nothing at the refused path, which another
    user could have written, and escalate to `{escalation_owner}` with the output.
  - `kestrike-bind: write-combining manifest <file>: Manifest("file")`: no regular file the tool can read
    stands at the path (no file, a symbolic link, a directory, an entry above it that is no directory, a
    denied open or read, bytes outside UTF-8). `Manifest("mode")` or `Manifest("owner")`: its group or
    other users can write it, or another user than root owns it. `Manifest("line")`, `Manifest("key")`,
    `Manifest("kernel")`, `Manifest("config_sha256")`, `Manifest("patch")` or `Manifest("module")`: a line is
    missing, stands twice, or is not of the forms `kestrike-bind --help` prints (Entry conditions). Where
    `--wc-manifest` named another file than `{wc_manifest}`, give `{wc_manifest}`; where it named
    `{wc_manifest}`, the manifest as provisioned fails: escalate to `{escalation_owner}` with the output.
  - `kestrike-bind: <file> must be root-owned and writable by root only`: the file an approved module's
    `module=` line names is absent or unreadable, owned by another user than root, or writable by its
    group or other users. `kestrike-bind: Wc(Module("<name>"))`: that module's file could not be read, its
    SHA-256 differs from its line's, or its first `srcversion=` entry is absent or another. Where
    `--wc-manifest` named another file than `{wc_manifest}`, give `{wc_manifest}`; where it named
    `{wc_manifest}`, the module file as provisioned fails: escalate to `{escalation_owner}` with the output.
  - `kestrike-bind: Wc(Kernel)`: the running kernel's release differs from the manifest's `kernel=`, or the
    SHA-256 of `/boot/config-<release>` from its `config_sha256=`, as the cause names with both texts; or one
    of them could not be read. Where `--wc-manifest` named another file than `{wc_manifest}`, give
    `{wc_manifest}`. For an unread release, run the command from a root shell of the host's own mount
    namespace. Where it named `{wc_manifest}` and the texts differ, or the configuration could not be read,
    the kernel as provisioned fails: escalate to `{escalation_owner}` with the output.
  - `kestrike-bind: Wc(Loaded("<name>"))`, with a cause that names the manifest the command read: where
    `--wc-manifest` named another file than `{wc_manifest}`, give `{wc_manifest}`, whatever the name. Where it
    named `{wc_manifest}` and the cause is that the manifest holds no `module=vfio_pci:` line, escalate to
    `{escalation_owner}` with the output. Where it named `{wc_manifest}` with any other cause (the manifest
    approves the module at a `srcversion` that `/sys/module/<name>/srcversion` does not read, or `vfio` or
    `vfio_pci_core` is loaded, or its `initstate` unobserved, with no `module=` line): run step 1's second
    block again: it prints the state, and its Deviation holds; where it prints its Expected invariant,
    escalate to `{escalation_owner}` with both outputs.
  - `kestrike-bind: Posture`: where the cause says the command carries no `--allow-no-iommu`, and step 1's
    second block printed no guest IOMMU and the parameter at `Y`, with `{bind_host}` on
    `{no_iommu_allowlist}`, give the option. For every other cause, run step 1's second block again: it
    prints the state, and its Deviation holds; where it prints its Expected invariant, escalate to
    `{escalation_owner}` with both outputs.
  - `kestrike-bind: Request`, with the cause that the command gives more than 65535 `--peer` addresses: give
    the peers as the operator file gives them; where those number more than 65535, drop no peer, and
    escalate to `{escalation_owner}` with the output.
  - `kestrike-bind: AlreadyBound`: an entry other than a symbolic link stands at the record's path of the
    `--state-dir` given, and the bind reads neither its contents nor its boot. Where `--state-dir` named
    another directory than `{bind_state_dir}`, give `{bind_state_dir}`. Where it named `{bind_state_dir}`,
    the record names no outcome of an earlier bind and no authority to restore its devices: leave the entry
    in place, release nothing, and escalate to `{escalation_owner}` with the output and that of
    `ls -lnd {bind_state_dir}/mappings`, which opens no entry.
  - `kestrike-bind: Mappings(Io(...))` whose words hold `kind: NotFound`, with the cause that an
    `--other-state-dir` names no directory, and `kestrike-bind: Mappings(Format("state directory"))`, with the
    cause that one names an entry that is no directory or was replaced during the check: give each
    `--other-state-dir` as the operator file names `{other_state_dir}`.
  - `kestrike-bind: identity: not-found`: no controller carries the serial of `--volume`. Where `--volume`
    named another ID than `{volume_id}`, give `{volume_id}`, the ID step 1's block named a controller for.
    Where it named `{volume_id}`, the controller step 1 named no longer carries that serial: run step 1
    again from its first block in this shell, take no name or address of its earlier run, and follow its
    Deviation, which stops where no controller carries the serial; then run step 2 and this step again.
  - `kestrike-bind: identity: duplicate`: two or more controllers carry it, and step 1's block stops for it:
    stop, and escalate to `{escalation_owner}` with both outputs.
  - `kestrike-bind: identity: kind-model kind=ebs model="<model>"` and
    `kestrike-bind: identity: kind-pci kind=ebs pci=<pair>`: the controller that carries the serial reports a
    model or a PCI pair of no `ebs` row, a device of a kind this runbook does not bind (Applies to). Where
    `--volume` named another ID than `{volume_id}`, give `{volume_id}`; where it named `{volume_id}`, stop,
    and escalate to `{escalation_owner}` with the output.
  - `kestrike-bind: identity: serial-stated` and `kestrike-bind: identity: serial-missing`: they answer
    `--serial` or `--kind`, which this step's command carries neither of. Give the command as the Action
    writes it.
  - `kestrike-bind: Eni(NotFound)`: the instance metadata lists no interface of `--eni`, or no network device
    of the host carries its MAC. `kestrike-bind: Eni(Primary)`: `--eni` names the instance's primary
    interface. `kestrike-bind: Eni(NextHop(<address>))`: the next hop toward the `--peer` addresses stayed
    unresolved through the bind's rounds of solicitation. Give `--eni` and `--peer` as the operator file
    gives them for the dataplane interface of `{bind_host}`, a secondary one; where the command gave them so,
    escalate to `{escalation_owner}` with the output.

  Any other refusal, each a refusal of the host's state that prints its first line alone, or a failed driver
  step, which prints the device's state: escalate to `{escalation_owner}` with the output.
  A return that is neither the Expected invariant nor a refusal with its first line (exit 0 with no `bound` line, `bound` with a driver link that does not end in `/vfio-pci` or with a read of the record that does not print `1 1`, or an exit with no line of the tool, at any status): the Expected invariant does not hold, and a missing line or a missing record shows no device
  unmoved; where standard output lost the `bound` line of an exit 0, the record holds the mappings
  (`kestrike-bind --help`). Take the Timeout's reads, retry nothing, release nothing, keep the services stopped, and escalate to
  `{escalation_owner}` with those reads and the output.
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
- **Evidence:** the command as run and its start time, the tool's output and exit status, the `driver` link read after it, the read
  of the record with its output, and at the timeout its reads.
