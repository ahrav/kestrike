# RB-bind-volume: bind a volume's controller to vfio-pci

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 34 |
| Status | DRAFT |
| Outcome | The volume's NVMe controller is on `vfio-pci`, the mappings file of `{bind_state_dir}` records it, and no process held the volume's namespace open when the controller left the kernel's `nvme` driver. |
| Applies to / excludes | A bind of a volume of kind `ebs` by `kestrike-bind --volume`, alone or with an ENI, on any host, a hardware lane's host included. The command of step 3 carries neither `--kind` nor `--serial`, and the tool binds under kind `ebs` where `--kind` is absent (`DeviceRequest::stated` in `bind/kind.rs`). Excludes a bind of kind `nvme` or `hdd`, which takes those options, the ENI's own conditions, which the tool's help text states, and a release, whose procedure this runbook does not hold. One item of step 3's Deviation, the item on a kept staging entry, applies beyond a bind: it serves a line that ends `see RB-bind-volume step 3`, which `kestrike-bind` prints for a bind and for a release and which `kestrike-soak` and `kestrike-client` print as well. For a release, a `kestrike-soak` run, a client and a bind that this runbook excludes, that item holds its reads, its move and its sync alone, and none of step 1, step 2 or the bind of this runbook. |
| Entry conditions | `{bind_state_dir}` stands on a file system that takes `O_TMPFILE`, with procfs mounted at `/proc`: the tool stages each record of the directory in a file with no name and links it at the record's staging name once it is synced, and where the file system refuses `O_TMPFILE` the bind refuses with a text that names it. Each acquisition of the directory's owner lock removes a whole or empty staging file of the directory's records, and the tool prints one line `kestrike-bind: owner lock: kept the staging entry "<name>" in <directory>: <cause>; see RB-bind-volume step 3` for each other entry it finds at a staging name or under another spelling of one: another ASCII case of the name, periods behind it, or bytes outside ASCII in or behind its `.tmp` ending. An entry at a record's own staging name refuses each write of that record until an operator moves it aside as step 3's Deviation states. An entry under another spelling is kept and reported, and refuses no write in a directory that matches names byte for byte. A record that an earlier build published under the staging name of one of the directory's records (`mappings.tmp`, `authority.tmp`, `authority-refused-<digest>.tmp` or `authority-unconfirmed-<digest>.tmp`, each spelled exactly so, with `<digest>` as 64 lowercase hexadecimal digits) is removed as a staging file where it is a regular file of the tool's user with one name that is empty or whole, and that removal prints no line. Move such a file to an unused name that ends in `.legacy`, such as `mappings.tmp.legacy` for `mappings.tmp`, before an upgraded process first takes the directory's owner lock: a bind or a release over the directory, a `kestrike-client` start whose `--mappings` names the directory's mappings file or whose `--state` is the directory, the start of a service that hosts the client through the library over that mappings file, a `kestrike-client check` whose `--state` is the directory, a `kestrike-soak` run whose mappings file stands in the directory, a case of the hardware lane or a `kestrike-measure` command whose state directory is the directory, and the `init` or the `reset` of a lab build of `kestrike-owner` whose configuration names the directory as its `state` each take it, and each sweeps the directory first. Make that move with each of those processes stopped and each unit of `{lock_units}`, the units of `{bind_host}` that start one, masked, so that neither a boot nor another unit's dependency starts one, under the guard and by the sequence of step 3's item on a kept staging entry: that item's reads of the units and of their settings, its masks under each unit's `Id` in `/etc/systemd/system.control`, their read-back as `LoadState=masked` with no process left, and their sync ahead of the first listing; its read that `dir` is absolute and its one resolution of `dir`, with `dir='{bind_state_dir}'` as one shell-quoted word; and for each entry its first read, its digest read, its read that `kept` is unused, its `mv -nT`, its reads behind the move and its `sync -- "$dir"`. The order is fixed: the upgraded binaries are installed only behind the masks' sync, which exits 0, and behind each move, whose sync of the directory has returned 0, and the masks stay until the last such return. An upgraded binary that is installed ahead of the masks' sync can start at a boot behind a power cut that took a mask away, and its first acquire removes the record with the move never made. The upgrade takes its entries by four patterns, one family at a time, in the one shell that holds `dir`, `digits` and `found`. Build the pattern of a digest's 64 lowercase hexadecimal digits with the shell alone and read its length there: `digits=; for ((i = 0; i < 64; i += 1)); do digits+='[0-9a-f]'; done; printf '%s\n' "${#digits}"` prints `512`. Where it prints anything else, make no listing and no move. For each of `pattern='mappings.tmp'`, `pattern='authority.tmp'`, `pattern="authority-refused-$digits.tmp"` and `pattern="authority-unconfirmed-$digits.tmp"` in turn, run that item's listing, read its status as `0`, and take every entry it names through that item's sequence and its directory's sync ahead of the next pattern's listing, which fills `found` anew: with `n` set to the entry's place in the listing, counted from 0, as `n=0` for the first, `name=${found[n]##*/}` and `kept="$dir/$name.legacy"`, with no name typed, and `printf '%s\n' "$name"` prints a name that the pattern takes. Where it prints an empty line or another name, `n` names no entry of the listing: set `n` again, and make no read of the sequence under that name. A count of `0` ends no upgrade, where the item ends on it for a kept line: a family with no entry has nothing to move. Move an entry only where its first read's mode opens with `8`: the upgraded sweep removes a regular file alone, so an entry of another type, a symbolic link among them, stays where it stands for that item, which the upgraded tool's kept line opens. Behind the last move's sync, and ahead of the hand-back and of the install, run the four listings once more in that shell: each prints status `0`, and each entry one still names is an entry of another type that was left, by its first read made again. The move stands across a power cut only behind that sync of the directory: until it has returned 0, a power cut can put the record back under its staging name, where the first upgraded acquire removes it. No mask is lifted ahead of the last such return: the item states the hand-back of the units. Where the read of the path prints `relative`, where the pattern's length reads another number than `512`, where a listing's status reads anything else than `0`, where a read prints anything else than stated, where the `mv` or a `sync` prints an error or exits with another status than 0, where one of them does not return within `{bind_wait}`, where the shell that holds `dir`, `digits` and `found` is lost, or where the sequence was interrupted ahead of a directory sync's return, stop: move nothing further, start none of those processes, install no upgraded binary, keep those units masked, and escalate to `{escalation_owner}` with the reads and the outputs. The masks of that pass stay until that item's hand-back lifts them, as that item states. `{bind_state_dir}` stands on XFS or on ext4 with its journal, on a mount that replays the journal and, on ext4, keeps its write barriers on. `findmnt --nofsroot -no SOURCE,FSTYPE,OPTIONS,MAJ:MIN --target {bind_state_dir}` prints one line that holds the file system's device, its type, its mount options and the mount's device number: the type reads `xfs` or `ext4`, and the options hold none of `norecovery`, `noload`, `nobarrier` and `barrier=0`. For ext4 that line shows no option that the superblock's defaults set, so three more reads follow. `dumpe2fs -h <device>`, with the device that line names, prints a line `Filesystem features:` that holds `has_journal`. `lsblk -dno KNAME,MAJ:MIN <device>`, with the same device, prints one line: the device's name in the kernel, as `nvme1n1p1` or `dm-0`, and the device number that the first read printed for the mount. `cat /proc/fs/ext4/<kernel name>/options`, with that name, prints the options the mount has in force, one a line, those of the defaults among them: it holds the line `barrier` and none of the lines `nobarrier`, `barrier=0`, `norecovery` and `noload`. The record writer's crash claim covers those two file systems alone, as the entry of 2026-12-17 on the record staging scheme in `docs/DECISIONS.md` states, and rests on the journal: a mount with `norecovery` or `noload` replays no journal and is outside the claim. A mount with `nobarrier` or `barrier=0` commits its journal with no flush of the device's write cache: where that cache is volatile, a power cut can lose or reorder the writes the claim rests on, and a journal that is present and replayed does not prevent that, so this runbook takes every such mount as outside the claim, whatever its device. The tool also admits a state directory on another local file system and under those mount options, whose records carry no claim across a power cut. Where the state directory stands on another file system, where the options of either read hold `norecovery`, `noload`, `nobarrier` or `barrier=0`, where an ext4 file system's features hold no `has_journal`, where its options file holds no line `barrier`, or where one of these reads fails, prints an error or prints another form than stated, as where `lsblk` prints another device number than the mount's or `/proc/fs/ext4` holds no entry of that name, the procedure stops here: a read with no answer shows nothing about the mount. Make a bind or a release only where no hosted client ran on the present boot of `{bind_host}`. This rule stands ahead of the first bind and ahead of every release of step 3's Rollback, the first release among them and not a retry alone. Apply it ahead of every stop of a service that opens the volume's namespace: where it bars, stop none of them. From the reads of this rule until step 3 returns, no hosted client is started on `{bind_host}`: a unit's start, a timer, a run in the foreground and a service that hosts the client through the library are each excluded. Where that cannot be kept, stop no service, run no bind and escalate to `{escalation_owner}`. A stop of a hosted client is resolved only where no client start ran on the present boot. A hosted client that ran on this boot leaves its stop unresolved, whatever its end reads, an invocation that ended by its own exit with nothing held among them: this runbook reads no client's end, and no line of a journal, no record and no state of a unit clears one. A client that runs, an invocation that the journal of this boot shows failed, with whatever result, or ended by a signal, and an invocation whose end cannot be read are unresolved, whatever a later start left in the records. A death by any signal, a failed result of any kind, a run in the foreground and an invocation whose journal or record cannot be read each stop the bind and the release. Account for client use of `{bind_host}` since this boot began, including former units and foreground starts. Use the no-client exception only on evidence that no hosted client ran on this boot. The current operator file and an empty process list alone are not that evidence. Where the history, the boot of a record, or a relevant stop cannot be established, make no bind or release, start nothing on `{bind_host}`, leave any holder running and escalate to `{escalation_owner}`. An unresolved stop is escalated the same way, for the host's containment and with the reads: stop nothing. No silence clears a client: a read that prints nothing, a journal with no line of a park and a list of processes with its heading alone each show nothing, and a lack of evidence blocks. A hosted client is every process that starts the hosted runtime: a `kestrike-client` process with `serve` or `start-fail`, read as the first word behind the program's name, and a service that hosts the client through the library under its own program name. A `kestrike-client` process with `check` is no client and bars nothing: it brings no dataplane up and gives its lock back ahead of its line. The evidence that no hosted client ran on this boot is the operator's own account of the boot, recorded in `{evidence_store}` with what it rests on: no unit of a hosted client was started on the host since the boot began, no service that hosts the client through the library ran on it, and nobody ran `kestrike-client` with `serve` or `start-fail` on it. No read shows a run that nobody recorded. Where a hosted client ran on this boot, as a unit such as `{client_unit}`, in the foreground or inside a service that hosts it through the library, no read of this runbook is made to clear it: the stop is unresolved. The unit timeout can end a parked client without further action. Check what happened to this invocation and process; neither the timeout settings nor process exit establish containment. File time alone does not establish a record's boot. The stop is unresolved as well, whatever the account states, where `ps -ww -C kestrike-client -o pid,user,lstart,args` prints a line with `serve` or `start-fail`, whatever its unit and its directories, since no read tells a `serve` that is up from one that parked with no line written; where that read prints a line with `stop`, which runs the words it was given, as a client unit's stop is given; where that read prints a line whose words cannot be read, as one that shows the program's name in brackets; and where a read cannot be made. A read that does not return within `{bind_wait}` is a read that cannot be made. The read of the processes is made on every host. It can bar and it clears nothing: its heading alone shows nothing of a client that ran and ended. Of a `kestrike-client` line the evidence and an escalation carry the words up to and including `--` and none behind it: the words behind `--` are another program's command line, and such arguments can hold a credential. The copy that is saved or sent is the read's output through `sed 's/ -- .*/ --/'`, which cuts each line behind its first `--` that stands as a word of its own; the operator routes by the first word behind the program's name, on the read as it printed. Where the operator file names a client unit `{client_unit}`, the unit's journal of the present boot is read as root, by `journalctl -b --no-pager -u {client_unit}`: a line of a start of the unit, the service manager's line of a failed result, one of the two lines of a park that step 3's Deviation quotes or a line of the client's own, its line of an end among them, which begins `END`, leaves the stop unresolved, whatever the account states. That read can bar and it clears nothing: a journal that holds no line of the unit's start, result or park and no line of the client shows nothing of a client. Where the operator file names a client state directory `{client_state_dir}`, the directory is listed first, as root, by `LC_ALL=C ls -la {client_state_dir}`, which follows no link, and each of its two records, `ready` and `end`, is read only where the listing's line of its name begins with `-`, as a regular file's does: by `LC_ALL=C grep -x 'run=.*' {client_state_dir}/ready {client_state_dir}/end`, with the name of a record that is not read left out, by `LC_ALL=C grep -x 'held=.*' {client_state_dir}/end` and by `LC_ALL=C grep -x 'ok=.*' {client_state_dir}/end`. No read binds a record to a boot: a `ready` record with no `end` record of its `run`, and an `end` record that reads another value than `held=none`, leave the stop unresolved whichever boot wrote them. A record is absent only where its name is no entry of the directory: the listing prints the line of `.` and no line of that name. A name that the listing shows as anything but a regular file, as a symbolic link, to a file or to nothing, a FIFO, a socket, a device or a directory, is an entry whose read cannot be made, and it is not read. An `end` record that the listing shows as a regular file and whose read prints no line of `ok=`, the field that the record's reader requires as its last, is a read that cannot be made. Where both records are absent, they bar nothing and show nothing of a client. Every error of a read of a record that is not absent is a read that cannot be made, and so is a listing that prints no line of `.`. The reads of the records can bar and they clear nothing. Some of these cases are ordinary, and they escalate because this runbook reads no client's end and not because the host is shown faulty: a client that ran once on the boot and ended by its own exit with nothing held; a start refused for its words or its mappings; a unit that started more than once on the boot; a client of another directory; and a held record of an earlier boot. The volume is attached to `{bind_host}`, its controller is on the kernel's `nvme` driver, and every service that opens the volume's namespace on that host is stopped and stays stopped until step 3 returns. A hosted client opens no device of the namespace and is stopped by no part of this runbook. For an owner's attach behind the bind, the volume, which this runbook binds under kind `ebs`, is a Multi-Attach io2 volume. The bind does not judge the volume type, and step 1 reads the volume's type and its Multi-Attach setting ahead of the bind: where its read prints anything but `io2` and `True`, or nothing, the procedure stops there. The owner's attach refuses a controller that reports bit 0 of CTRATT (support for a 128-bit host identifier) clear with `ExtendedReportUnsupported`, since that kind's ownership rests on NVMe reservations and its attach requires the extended form of the Reservation Report, which a controller offers where that bit is set. So the attach refuses a gp3 volume and an io2 volume without Multi-Attach, which the requirement takes to report that bit clear. A host prepared for a fault-injection profile whose attachment is `single` (`scripts/fis-profiles.json`) has a volume with Multi-Attach disabled: that volume is no Multi-Attach io2 volume, and step 1 stops there. A host bound by this runbook holds a volume with Multi-Attach enabled, and the target of a `single` profile is a volume without it: select no `single` profile on such a host (`docs/agents/ci.md`, under Hardware and FIS). |
| Global abort | Step 2 prints a line behind its two headings. Step 2's script exits with another status than 0. A process that opens the namespace starts, or is started, between step 2 and the return of step 3. A stop of a hosted client reads unresolved on the present boot of `{bind_host}`, by the Entry conditions' rule, or the client use of the host since the boot began cannot be established, at any step. |
| Required access | Root on `{bind_host}` with every capability, in the host's PID namespace and user namespace, and with the host's own `/proc` and `/sys`: the mount table of the shell names `/proc` once and as procfs with no `hidepid`, names `/sys` once and as sysfs, and names no mount at or inside a process's directory or the `block`, `class` or `devices` tree of `/sys` (steps 1, 2 and 3). The script of step 2 tests `CAP_SYS_PTRACE` and one of `CAP_SYS_ADMIN` and `CAP_CHECKPOINT_RESTORE`, and any other capability the kernel asks for shows as an error line of a scan; `{wc_manifest}`, `{bind_state_dir}` and each other owner's `{other_state_dir}` (step 3); `{ec2_read_role}`, through the profile `{ec2_read_profile}`, for step 1's read of the volume's type and its Multi-Attach setting, which runs where the operator holds that profile. |
| Decision authority | `{oncall}` |
| Highest effect and overlays | IRREVERSIBLE (step 3, where a process holds the namespace open and the tool's check and its count both miss it: what that process loses does not return; and where a process that holds the namespace open stores to it through a mapping while the tool's count sets the block size: the kernel can drop that store with no error, whatever the tool then answers); step 3 is otherwise REVERSIBLE by a release, which is made only while the Entry conditions' rule still admits one: a hosted client that runs on `{bind_host}` behind the bind bars every release on that boot, and a release refuses a record of an earlier boot; steps 1 and 2 READ-ONLY |
| Execution ownership | `{oncall}` executes, and makes step 2's read right before step 3. |
| Verification | Step 2's last read, made right before the bind, printed no line behind its two headings and exited 0; the tool printed `bound` and exited 0; the controller's `driver` link names `vfio-pci`. |
| Escalation | `{escalation_owner}` |
| Entry points | A planned action: a bind of a volume. A line that ends `see RB-bind-volume step 3`, printed by `kestrike-bind` for a bind or a release, by `kestrike-soak` or by `kestrike-client`: it opens the item on a kept staging entry in step 3's Deviation, which asks a release, a `kestrike-soak` run and a client for no other step of this runbook. |
| Evidence | Step 1's read of the volume as run, with its line, step 1's controller and namespace, the Entry conditions' reads of a hosted client as run, with their output and time, a `kestrike-client` line kept up to its `--` as the Entry conditions state, the operator's account of the client use of the host since the boot began, each read of step 2 with its time, output and exit status, the tool's output and exit status, in `{evidence_store}`. |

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

- The state directory's file system (Entry conditions): the repository records 0 runs of the `findmnt` read, of
  the `dumpe2fs` read, of the `lsblk` read and of the read of `/proc/fs/ext4/<kernel name>/options` on the state
  directory of a bound volume, and 0 runs on an ext4 mount with its barriers off, with no replay of its journal
  or with a superblock whose defaults set either. No run recorded here shows what the options file holds on such
  a mount.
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
  scans printed no line for its `net` directory, where scans that walked into it printed 6. The `sed` stages
  behind the scans came behind that run: the marks, the `?` in the place of a byte outside printable ASCII,
  the one blank for a run of blanks and the `?` between the words of a mark ran in C over the cases' trees
  alone in the session's probe; with the caller's `LC_ALL` set to `C.UTF-8`, to `en_US.UTF-8` and
  to `de_DE.UTF-8`, on one aarch64 host (Linux 6.12) as an unprivileged user, the script printed for
  each tree the lines the table expects with no locale set, and exited with the expected status. The read ran 0 times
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
  Before
  the script refused another user than root, it ran once for an NVMe namespace, the root volume of that host,
  as an unprivileged user: it printed its two headings, 6,429 error lines and no holder's line, and exited 1.
  As it stands it ran once for that namespace as that user and exited 2 with `must run as root`. It ran 0 times
  as root and 0 times ahead of a bind.
- The read of the lock file's descriptors (step 3's Deviation): it ran on one aarch64 host (Linux 6.12) as an
  unprivileged user, against a scratch file of that user. Beside one process of that user that held the file
  by a descriptor it printed that descriptor's line and no other, alone and at the head of a pipeline; with
  no holder it printed no line. Those runs dropped the read's errors and printed no status. As it
  stands here, with its errors kept and its status printed, it ran 3 times on one aarch64 host
  (Linux 6.12, GNU findutils 4.8.0) as an unprivileged user, in a PID namespace of that user's
  session, against a scratch file of that user and on no host of the product: beside one process that held the file by a
  descriptor it printed that descriptor's line and `exit 0`, with no holder it printed `exit 0`
  alone, and for a file with no entry it printed an error that ends `No such file or directory`
  and `exit 1`. It ran 0 times as root, 0 times on the lock file of a state directory and 0
  times beside a process of another user. The listing ahead of it,
  `ls /proc/[0-9]*/task > /dev/null; echo "exit $?"`, ran 2 times on that host as an
  unprivileged user and printed `exit 0` alone, and 2 times in its form over a scratch tree of
  two process directories: with the task directory of one made unlistable, the pattern expanded
  to the other's descriptor directory alone, with no word, and the listing printed an error
  that ends `Permission denied` and `exit 2`; with both listable it printed `exit 0` alone. It
  ran 0 times as root.
- The read of the lock's holder (step 3's Deviation): its three commands ran on that host as an unprivileged
  user, against a scratch file on XFS. Beside one process that held the file's lock it printed that
  process's line, with the device's two numbers and the inode; with no holder it printed no line. It ran 0
  times on the lock file of a state directory, 0 times beside a lock of a file with the same inode number
  on another file system, and 0 times on a file system that lists its locks under another device number.
- The reads of a client (Entry conditions; step 3's Deviation and Rollback): they ran 0 times on a
  client. No run has read a client's journal or a line of a park, and no run has applied the Entry
  conditions' rule on a host that runs a client. That a start takes the lock of its mappings'
  directory ahead of its read of the mappings, that a
  start refuses mappings that record a storage controller, that a park follows at most one attempt
  at its line, that the second line follows an attempt at the `end` record, that a release which
  held at the port's close or a later stage ends its process with status 1 and that neither line
  shows a device that failed to prove its stop are a reading of the program's code. 0 parks were
  read on a host. The forms of the reads ran on aarch64 hosts (Linux 6.12, systemd 252), as an
  unprivileged user, on no client. `ps -C` with
  `-o pid,user,lstart,args` ran 9 times, 5 of them with `-ww`: beside a process of a named program
  it printed that process's line and exited 0, for a process started under another argument 0 it
  printed the line by the executable's name, for a process that had ended and was not reaped it
  printed the program's name in brackets, and with no such process it printed
  its heading alone and exited 1. `ps -ww -o pid,user,lstart,args -p` ran once, for a process of
  that user, and printed its line. `ps -o pid,user,lstart,comm -p` ran 3 times on one aarch64
  host (Linux 6.12, procps-ng 3.3.17), as an unprivileged user: for a process of that user it
  printed its heading and one line that ends in the program's name with no argument, and for a
  PID that no process held it printed its heading alone and exited 1. The journal read by unit
  ran 3 times, for other unit names, as an unprivileged
  user, who may not read the system journal: each run printed `-- No entries --` and exited 0, so no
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
  `No such file or directory`, as it does for a name with no entry. The third read,
  `LC_ALL=C grep -x 'ok=.*'`, ran 2 times there: for an `end` record with its last field it
  printed `ok=true`, and for one cut behind `held=none`, for which the first two reads printed
  the lines of a whole pair, it printed nothing and exited 1.
  `LC_ALL=C ls -la` ran 8 times there (GNU coreutils 8.32): for a directory it printed the line
  of `.` and one line for each entry, a regular file by a line that begins with `-`, a FIFO by
  one that begins with `p`, a link by its own name with `->` and its target, whether
  or not the target stood, and for a path with no entry an
  error that ends `No such file or directory`, with exit 2. The filter `sed 's/ -- .*/ --/'`
  ran 2 times there (GNU sed): over four sample lines it cut the one line that held words
  behind `--` to end in `--` and left the others as they were, and behind the read of the
  processes, with no client on the host, it printed the heading alone.
  `readlink` of a process's `exe` link ran 4 times and printed
  a program's path. `systemctl status` of a process ran
  0 times, and each of these reads ran 0 times as root.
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
- The compare behind `AlreadyBound` (step 3's Deviation): no run has made it. That the refusal comes ahead of
  the checks of the devices, names the state directory and the requested volume and leaves the record's bytes
  as they stood is the binder's code, which cases of the binder's tests hold over a fixture; 0 refusals were
  read on a host. The `readlink` of a controller's driver link ran once on that aarch64 host, as that user,
  for the host's own NVMe controller, and printed a link that ends in `/nvme`. The read of the entry's
  type, `LC_ALL=C stat -c %F`, ran 4 times on an aarch64 host (Linux 6.12), as an unprivileged user, on
  scratch entries: it printed `regular file`, `fifo` and `symbolic link` for a file, a FIFO and a link to
  a file, and an error for a name with no entry. It ran 0 times on the record of a state directory. The
  four counts ran on that host, as that user, over scratch files in the writer's form. Over a file with
  one line of each key and the looked-for values each count was `1`. With the address line twice both
  counts of the address were `2`, and with a second address line of another value the count of address
  lines was `2`. With a carriage return, a blank, or a NUL and more bytes behind the address the count of
  whole lines was `0`, where the same count without `-a` over the file with the NUL was `1`;
  with no address line both counts of the address were `0`, with another volume the count of whole lines
  of the volume was `0`, and over the record of an ENI alone all four were `0`. Over such a file `cat -v`
  printed a carriage return as `^M` and an escape character as `^[`. The counts and the `cat -v` ran 0
  times on a record that a bind wrote and 0 times as root, and no release has run behind a compare.
- The kept staging entry (step 3's Deviation) and the upgrade's move (Entry conditions): the repository records
  0 runs of the sequence, the reads ahead of the move, `mv -nT`, the reads behind it and the `sync` of the
  directory, on the state directory of a bound volume, on a `soak-store` or on a client's state directory, and 0
  runs across a power cut.
  It records 0 runs of the guard on the system manager of a host, 0 runs of it as root, 0 runs of its reads on a
  unit of `{lock_units}`, and 0 runs of it across a boot or a power cut. What a mask does to a unit in a stop state
  is a reading of systemd 252's source, with 0 runs. That the system manager's default search path opens with
  `/etc/systemd/system.control`, ahead of `/etc/systemd/system`, that the manager takes a unit's file from the first
  directory of its path that holds the unit's name, that `systemctl mask` refuses a name at which a file stands in
  the directory it writes, and that `systemctl unmask` reads a unit's name in `/etc/systemd/system` alone and
  removes, with a mask that stands there, the links of that directory that lead to it are a reading of systemd 252's
  source (`lookup_paths_init` in `src/basic/path-lookup.c`; `unit_file_build_name_map` in `src/basic/unit-file.c`;
  `unit_file_mask`, `create_symlink`, `unit_file_unmask` and `remove_marked_symlinks_fd` in `src/shared/install.c`).
  By the same reading a manager whose environment sets `SYSTEMD_UNIT_PATH` searches the directories that variable
  names in the place of the default path, or ahead of it where the variable ends in a colon.
  One read of a system manager stands beside that reading, and it is no run of the guard:
  `systemctl show -p UnitPath --value` ran once, as an unprivileged user, on one aarch64 host (Linux 6.12,
  systemd 252), and printed twelve directories, `/etc/systemd/system.control` first and `/etc/systemd/system` fifth.
  The guard's forms ran 3 times, in one session, on the user manager of one aarch64 host (Linux 6.12, systemd 252,
  coreutils 8.32, findutils 4.8), as an unprivileged user, on scratch units that start none of those processes; that
  manager's directories `user.control` and `user` under the user's configuration directory stood for
  `/etc/systemd/system.control` and `/etc/systemd/system`, and its data directory for a directory behind both. The
  third run had the present forms: the second read ahead of the reload printed each unit's record again, the
  read-back printed `MainPID=0` and an empty `ControlGroup=` line beside `LoadState=masked` for each `Id`, the read
  of the directory's mode printed `41ed`, `systemctl cat` printed a unit's file, and `LC_ALL=C stat` of a link
  behind its removal printed an error that ends `No such file or directory`.
  In
  each run the record's read printed `LoadState=loaded`, `ActiveState=inactive`, `MainPID=0` and an empty
  `ControlGroup=` line for a service whose file stood in the configuration directory, the same beside the `Id` of
  the unit's own name for an alias, `ActiveState=failed` beside `MainPID=0` for a service whose process had exited
  with status 1, no `MainPID` and no `ControlGroup` line for a timer, and `LoadState=not-found` for a name with no
  unit. `ln -sT` exited 0 for three names, and for a name that held a link it printed an error that ends
  `File exists` and exited 1. Behind the reload the read-back under each `Id` printed `LoadState=masked` beside the
  recorded `ActiveState`, and a start of each unit, the one whose file stood in the configuration directory among
  them, was refused with `is masked`; under the alias the same read printed `LoadState=error`, and a start under the
  alias was refused. Behind the hand-back's removals and its reload the read-back printed `LoadState=loaded` and the
  recorded `ActiveState` for each `Id`, the read of the links printed the one line it had printed ahead of the first
  mask, a dependency link of the configuration directory, and `exit 0`, and each `sync -f` of the control directory
  exited 0. Single probes on that manager, ahead of those runs, showed what the guard answers: `systemctl mask` of a
  unit whose file stood in the configuration directory printed `Failed to mask unit: File`, that file's path and
  `already exists.` and exited 1, with `--force` as well; a mask on an alias left the unit startable under its own
  name; a link in the control directory read `LoadState=loaded` ahead of the manager's reload and `LoadState=masked`
  behind it; `systemctl unmask` removed, with the mask, a dependency link and an alias link of the configuration
  directory that led to the unit's name there; and a service with `KillMode=process` that had left two processes
  behind its stop read `ActiveState=inactive` and `MainPID=0` beside a `ControlGroup=` line that named its group.
  The read of the mount view ran in its form on two tasks of that user and printed one line twice; with
  `/proc/1/ns/mnt` as its second word it printed one line and exited 1, as an unprivileged user. The read of the
  file system ran on that host: for a directory that stood it printed one line whose type read `xfs`, and for a path
  with no entry it printed nothing and exited 1.
  In a second session the guard's present forms ran 3 more times, on the user manager of a second aarch64 host of
  those versions, as an unprivileged user, on scratch units of its own under the same three directories, and the
  three runs printed the same lines.
  The record's read printed the lines stated above for each kind of unit, and `LoadState=loaded` beside
  `ActiveState=inactive` for a service whose file stood in the data directory.
  `ln -sT` exited 0 for four names, those of that service, of the service whose file stood in the configuration
  directory, of the failed service and of a timer, and for a name that held a link it printed an error that ends
  `File exists` and exited 1. The second read printed each unit's record again.
  Behind the reload the read-back printed `LoadState=masked` beside the recorded `ActiveState` under each of the
  four, with `MainPID=0` and an empty `ControlGroup=` line for each service, and a start of each was refused with
  `is masked`. Under the alias the read-back printed the unit's own `Id` beside `LoadState=masked`, where the first
  session read `LoadState=error`, and a start under the alias was refused.
  Behind the hand-back's removals and its reload the read-back printed `LoadState=loaded` and the recorded
  `ActiveState` for each `Id`, the read of the links printed the two lines it had printed ahead of the first mask,
  an alias link and a dependency link of the configuration directory, and `exit 0`, and each `sync -f` of the
  control directory exited 0.
  The first session's single probes ran once more on that manager and printed what is stated above.
  Three more probes there showed what `systemctl unmask` by another hand does to the guard's link.
  With the link in the control directory and no mask in the configuration directory, in 2 runs, one for a unit
  whose file stood in the configuration directory and one for a unit whose file stood in the data directory,
  `systemctl unmask` printed no line, exited 0 and removed no link, the unit read `LoadState=masked` behind it and a
  start of the unit was refused.
  With a mask of `systemctl mask` in the configuration directory beside the guard's link, in 1 run, it removed that
  mask, a dependency link and an alias link that led to it, and left the guard's link, and the unit read
  `LoadState=masked` behind it.
  The read of an entry's mode, `LC_ALL=C stat -c '%f %u %h %s %d %i'`, ran once on each of 8 entries on one aarch64
  host (Linux 6.12, coreutils 8.32), as an unprivileged user: its line opened with `81a4` for an empty regular file
  and for one that held 2 bytes, with `11a4` for a FIFO, `a1ff` for a symbolic link, `41ed` for a directory and
  `c1ed` for a socket, each a scratch entry, and with `21b6` and `61b0` for a character device and a block device of
  the host. For that empty file `LC_ALL=C stat -c %F` printed `regular empty file`, and for the other
  `regular file`. The read ran 0 times on an entry of a state directory and 0 times as root.
  In the form it had with
  no `-H` and no read of `find`'s exit status, the item's listing ran 8 times and its sequence once, in one
  pass on one aarch64 host (Linux 6.12, bash 5.2, findutils 4.8, coreutils 8.32), as an unprivileged user, on
  scratch directories and on no state directory. For a pattern that was a plain name that listing printed the
  count `1` in 3 runs
  and `0` in 1 run, where no entry had the name. For the pattern `mappings.tmp*` it printed `1` in 2 runs, where
  the one entry was `mappings.tmp` with a byte 0xFF behind it, beside a `.legacy` entry; `2` in 1 run, where an
  entry whose name holds the four characters backslash, `x`, `F` and `F` behind `mappings.tmp` stood beside that
  one; and `3` in 1 run, with `mappings.tmp` beside both. Behind one run that printed `1`, the sequence moved
  the entry with the byte: each read, the `mv -nT` and the `sync` printed and exited as the item states, and
  `LC_ALL=C ls -b` then printed that entry's name with `\377` for the byte and `.legacy` behind it. In the
  form it had with `-H` and the start `"$dir"`, the listing ran 6 times and the sequence once, in one pass on one
  aarch64 host (Linux 6.12,
  bash 5.2, findutils 4.8, coreutils 8.32), as an unprivileged user, on scratch directories and on no state
  directory. Through a link to a directory it printed `0 1` in 2 runs, where the directory held one entry of
  the name, and `0 0` in 1 run, where no entry had the name; on that directory itself it printed `0 1` in 1
  run; and it printed `1 0` behind an error line of `find` in 2 runs, one for a name with no directory and one
  for a directory the user could not read. The first form, with no `-H` and the start `"$dir"`, printed the count
  `0` in 1 run through that
  link, over the entry that the form with `-H` listed. `LC_ALL=C ls -lab` printed the link's own line for the
  link's name, and the directory's entries for that name with `/.` behind it. Behind one run through the link
  that printed `0 1`, the sequence moved the entry: each read, the `mv -nT` and the `sync` printed and exited
  as the item states. In the form it had with no time limit and the start `"$dir/."`, the listing ran 12 times and the
  sequence once, in one pass on one aarch64 host (Linux 6.12, bash 5.2, findutils 4.8, coreutils 8.32), as an
  unprivileged user, on scratch entries and on no state directory. It printed `0 1` in 3 runs, 1 on a
  directory that held one entry of the name and 2 through a link to that directory, and `0 0` in 2 runs, 1 on
  a directory with no entry of the name and 1 through the link behind the move. It printed `1 0` behind an
  error line of `find` in 7 runs: for a link with no target, for a regular file, for a link to a regular file,
  for a name with no entry, for a directory the user could not read, and for the relative names `-true` and
  `-delete` in a working directory that held `-true/mappings.tmp` and one more file, both of which stood
  behind the two runs. The form with `-H` printed `0 0` with no error line in 3 runs, for that link with no
  target, that regular file and that link to it. The read of an absolute path ran 6 times: it printed
  `absolute` for 1 path that opens with `/` and `relative` for 5 words, `-true`, `-H` and the empty word among
  them. `LC_ALL=C ls -lab -- "$dir/."` printed an error and exited 2 in 2 runs, for the link with no target
  and for the regular file. Behind one run through the link that printed `0 1`, the sequence moved the entry:
  each read, the `mv -nT` and the `sync` printed and exited as the item states.
  In its present form, under `timeout 30`, the listing ran 9 times, 8 with a pattern that is a whole name or one of
  the upgrade's four and 1 with the earlier pattern `authority-refused-*.tmp`, in one pass on one aarch64 host
  (Linux 6.12, bash 5.2, findutils 4.8, coreutils 8.32), as an unprivileged user, on scratch entries and on no state
  directory.
  It printed `0 1` in 3 runs: for the name
  `mappings.tmp` in a directory that held that entry beside one whose name holds a byte 0xFF behind `mappings.tmp`
  and beside a `.legacy` entry, where the name it listed was `mappings.tmp` byte for byte; for the same name through
  a link to that directory, behind the resolution; and for the pattern of the refused family in a directory that
  held one name of 64 lowercase hexadecimal digits beside one of 1 character, one of 65 digits and one with a
  capital letter among its digits, where it listed the first. It printed `0 0` in 2 runs, for a name and for a
  family with no entry, and `0 4` in 1 run with the earlier pattern `authority-refused-*.tmp` over those four names.
  It printed `1 0` behind an error line of `find` in 2 runs, for a link with no target and for a regular file, and
  `124 0` in 1 run, 30 seconds behind its start, with a `find` on the path that did not end.
  The resolution ran 3 times in its present form: for a link to a directory whose name ends in a line feed, beside a
  directory of that name without the line feed, it printed the first in the shell's quoted form, with `\n` at its
  end; for a directory it printed that directory's path; and for a link with no target it printed an error and left
  `dir` as it stood.
  `LC_ALL=C ls -lab` ran once over nine scratch
  names: it printed `\377` for a byte 0xFF, `\001` for a byte 0x01, `\177` for a byte 0x7F, `\n` for a line feed,
  `\t` for a tab, a backslash and a blank for a blank, and two backslashes for a backslash.
  The pattern's builder ran once and printed `512`. The digest read ran 4 times: it printed a digest and `exit 0`
  for a file of 2 bytes and for an empty file, the digest of no bytes and `exit 0` at once for a FIFO with no
  writer, and an error of `dd` and `exit 1` for a link. The three runs of the sequence recorded above used the
  item's forms of their time, the first read by `stat -c %F` and the digest by `sha256sum` among them, and the first
  of them moved an entry that the present item gives no `.legacy` name: outside the cases named below, the sequence
  has run 0 times in its present form.
  Eight cases take commands from this runbook as they stand, the listing's two in each, and run them with `bash`
  over scratch directories (`crates/kestrike-tools/tests/readiness_words_waves/kept_listing.rs`).
  On one aarch64 host (Linux 6.12, bash 5.2, findutils 4.8, coreutils 8.32), as an unprivileged user, they printed
  `0 1` and the name `mappings.tmp` in a directory that held three more names that open with it, one with a byte
  0xFF behind it among them, and an entry of that name one directory down, and `0 0` with the listed entry removed;
  `0 3` and three names byte for byte, with a byte 0xFF, a line feed and a blank at their ends, for a pattern that
  takes the three; `1 0` behind an error line of `find` for a link with no target and for a regular file; `124 0`,
  30 seconds behind the start, with a stand-in `find` that sleeps 60 seconds; `2 1` with a stand-in `find` that
  prints one name and exits 2; the resolved path of a directory whose name ends in a line feed, reached through a
  link, with that line feed kept; and, with the Entry conditions' builder run under an empty `IFS`, `512` and then
  `0 1` with the one name of 64 lowercase hexadecimal digits for each of the two authority families, beside names of
  63 and of 65 digits, one with a capital letter, one with a letter outside hexadecimal and one with `.legacy`
  behind it; and, behind the pattern's builder, which left `n` unset, the names of the two entries of a family for
  `n=0` and `n=1`, and an empty line for `n=2`.
  Ten more cases take the other commands of the item, of the upgrade's move and of RB-activation's lab recovery
  as the runbooks hold them (`crates/kestrike-tools/tests/readiness_words_waves/kept_sequence.rs`). A command that
  names `/etc/systemd/` runs there with a scratch directory's path ahead of that name and no other byte changed, and
  no case runs a `systemctl` form.
  On one aarch64 host (Linux 6.12, bash 5.2, findutils 4.8, coreutils 8.32, util-linux 2.37), as an unprivileged
  user, the sequence from the read of the path to the directory's `sync` moved an empty stage and one of 3 bytes to
  their `.legacy` names, in a directory whose name holds a blank, a line feed and a byte 0xFF, and each read printed
  what the item states.
  The first read opened with `8` for an empty file and for one of 3 bytes, with `1` for a FIFO, `a` for a link, `4`
  for a directory and `2` for `/dev/null`.
  The digest read printed the digest of no bytes and `exit 0` inside 20 seconds for a FIFO with no writer, and an
  error of `dd` and `exit 1` for a link.
  `mv -nT` left a file, a directory and a link to a directory that stood at the `.legacy` name as they stood, and the
  move to the `.2.legacy` name then took the entry.
  The read of the path printed `absolute` for 2 words that open with `/` and `relative` for 5 others.
  `LC_ALL=C ls -lab` printed six names with their bytes outside printable ASCII behind a backslash, on the directory
  and through a link to it.
  The mask's `ln -sT` exited 0 for a name with no entry and printed an error that ends `File exists` for its own
  link and for a directory at the name, and the hand-back's `readlink`, `rm` and `stat` and the two reads of the
  links printed what the item states.
  The read of the file system printed one line of four values for a directory that stood, and nothing with exit 1
  for a path with no entry. The read of the mount view printed the shell's own view and exited 1.
  The lab recovery's `name` was the key file's last component with `.tmp` behind it, for a name with a blank, a line
  feed and a byte 0xFF and for one of 251 bytes, and the read of that name's `.legacy` name printed an error that
  ends `File name too long`.
  The repository records 0 runs
  of an install of upgraded binaries behind the masks' sync and the move. The cases of the kept line hold the
  line that `kestrike-bind`, `kestrike-soak` and
  `kestrike-client` print, and make none
  of the operator's reads, the move or the sync. That no staging sweep removes an entry under a name that ends
  in `.legacy`, and that no open of `kestrike-bind` or `kestrike-client` refuses for one, is a reading of the
  staging-name match (`staged_record`) and of the sweep that acts on its matches alone (`swept`), with no case.
  That a `kestrike-soak` run's receipt check follows a link at every name of `soak-store` and under the two
  prefixes is a reading of the check's code (`Locked::open_receipt`); 0 such refusals were read on a host. The
  order of a kept line and the tool's verdict or refusal line is the code of the tool's `ended`, which cases beside it hold; 0
  kept lines were read on a host. No run recorded here shows the processes that the Entry conditions name taking
  the directory's owner lock, or the lines and exit statuses that step 3's item gives for `kestrike-soak` and
  `kestrike-client`, on a host.

### Step 1: Read the volume's type and name the controller and the namespace

- **Effect:** READ-ONLY
- **Precondition:** the entry conditions, their rule on a hosted client among them: for the present
  boot, the operator's recorded account shows that no hosted client ran, and no read of the rule bars.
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
  that is pending they stay stopped; where a stop of a hosted client reads unresolved, or the client
  use of the host since the boot began cannot be established, start nothing, as the Entry conditions state.
- **Evidence:** the read's command as run with its line, and the block's printed line. The Entry
  conditions' reads of a hosted client as run, with their output and time, and the operator's
  account of the client use of the host since the boot began.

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
  thread; and one line for each file of one of those names that a ring holds registered. Each of those lines
  starts with a mark, by the scan that printed it. A line of the scan by device number starts
  `device confirmed: `: the descriptor or the mapping is open on one of the device numbers of the second
  heading. A line of the two scans by name, of a thread's mappings and of a ring's registered files, starts
  `name match only: `: in `maps` the line ends in a name of the first heading behind a `/` or a space,
  with or without ` (deleted)` behind it. In a ring's slot the path is that name alone or ends in `/`
  and that name, with or without `\040(deleted)` behind it. Both scans compare text, not link state
  or device number, so a file of that name on another device can print with the same mark. Behind its mark,
  each byte outside printable ASCII prints as `?`; each run of spaces is first reduced to one space,
  then `device confirmed:` and `name match only:` print as `device?confirmed:` and `name?match?only:`.
  A process can choose a file's name. The
  script makes
  no read of its own to confirm a name match, and a line of either mark ends it with exit 1. Behind those it
  prints one line for each error of a scan, which carries no mark and starts with the name of the program that
  failed (`find:`, `stat:`, `grep:`, `sed:` or `xargs:`). It leaves out the two errors that a process which
  ended during the read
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
  the name it was given is no controller of this host with exactly one namespace, where the namespace's or
  controller's `dev` is not readable, or where the counts of names and device numbers read from sysfs for
  the namespace, its partitions and the two character devices differ or are both zero.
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
- **Timeout:** none for the script. Each
  read the Deviation asks for a line by name has `{bind_wait}`: one that does not return within it is a
  read that cannot be made.
- **Deviation:** a line behind the two headings: a scan by device number matched, a scan by name matched,
  or the error filter kept a line. Do not
  bind. A holder's line starts with its mark and names the process by its path (`/proc/PID/task/TID/...`, or
  `/proc/PID/map_files/...` for a mapping by device number). A mark counts at the start of a line of the
  script's output alone, and a terminal can wrap a line that is longer than its row. No file's name puts a
  mark at the start of a wrapped row: behind its own mark, a line of the two scans by name holds the words
  of a mark with `?` in the place of each space between them, as `device?confirmed:`, and no two spaces
  in a row. Where a line wraps, first read the owner and mode of `/run`:
  `LC_ALL=C stat -c '%u %a' /run`. Where it succeeds and prints `0 755` and you can keep `/run`
  the same directory and the new file private to root, with nothing outside the capture changing its entry
  or contents from creation through the read, run this step again with its output written to a new file there,
  first `out=$(mktemp -p /run bind-holders.XXXXXX)`, then, if that succeeds,
  `{ date -u; sh scripts/bind-holders.sh "$ctrl"; echo "exit $?"; } >| "$out" 2>&1`, and read that file
  with wrapping off, `less -S "$out"`. Otherwise, make no capture: keep the bind
  blocked and escalate to `{escalation_owner}` with this step's output and any output of that read. The file is new and root's alone: the capture opens no name that
  stood before it and writes over no earlier read's output. Its first line is the read's time, and its
  last line is `exit` and the script's own exit status, behind every line the script printed on either
  stream. Where `mktemp` printed an error, or the file's last line is no `exit` line, the capture is
  not whole: route nothing from the file, and run the commands once more. Where the second capture
  ends the same way, make no third: keep the bind blocked and escalate to `{escalation_owner}` with
  this step's output. This
  step stops no process. A
  line that starts `device confirmed: ` shows a process that holds a device of the namespace, by its device
  number: the entry condition that every service that opens the namespace is stopped does not hold.
  Keep the bind blocked, stop nothing and escalate to `{escalation_owner}` with the line and the
  output of `ps -o pid,user,lstart,comm -p <pid>` and of `readlink /proc/<pid>/exe`: the
  process's PID, its user, its start time and its program's name and path. Where that program
  is `kestrike-bind`, `kestrike-client` or `kestrike-soak`, add the output of
  `ps -ww -o pid,user,lstart,args -p <pid>`, a `kestrike-client` line up to its `--` alone, as
  the Entry conditions state. Of a process of another program the escalation and
  the evidence carry no other word of its command line: such a program's arguments can hold a
  credential. A holder that looks idle is no exception:
  what a miss costs falls on writes the holder has already made. This step's read is no test of a client's state. Where it prints a line of a
  `kestrike-client` process, keep the bind blocked and stop no client: a hosted client
  is read by the client branch of step 3's Deviation.
  A line that starts `name match only: ` shows a mapping or a ring's registered file by a name alone: in
  `maps` the line ends in a looked-for name behind a `/` or a space, with or without ` (deleted)` behind
  it. In a ring's slot the path is the name alone or ends in `/` and the name, with or without
  `\040(deleted)` behind it. The scan compared no device number. A file of that name on another device
  can print with the same mark, and in `maps` so can a file whose own name ends in a looked-for name
  behind a space. The
  line alone shows neither that its process holds a device of the namespace nor that it holds none, and
  another holder's line of the same process is read by its own mark. Stop nothing on that line alone. The line names a task, the
  `/proc/PID/task/TID` behind its mark, and a path, which runs up to the line's end. In a line of `maps` the
  path stands behind the blank that follows the fifth field behind `maps:` (the range, the permissions, the
  offset, the device and the inode). In a line of a ring's `fdinfo`, behind `fdinfo/<descriptor>:` stand
  zero or one blank, the slot's number, a colon and one blank, and the path is the text behind that blank. The path is
  the kernel's text for the file of that mapping or slot as the script printed it, and a process can
  choose a file's name. Where `readlink /proc/PID/task/TID/ns/mnt` prints nothing, look for the
  task's directory: `LC_ALL=C ls -d /proc/PID/task/TID`. Where that prints an error that ends `No such file or directory`,
  the directory was not found: run this step again from its start. Where it prints the directory or another error, the task's mount
  namespace was not read: make no read of that line's path, as below. For a line of `maps`, first read the mapping itself, as root
  in the same shell: `LC_ALL=C stat -L -c '%F %t:%T' /proc/PID/map_files/<range>`, with the range that follows
  `maps:`, each of its two numbers without leading zeros. The `LC_ALL=C` of this read and of the read of a
  path has `stat` print a block or character device's type in the words of the script's second heading,
  whatever the shell's locale. Where that read prints a type and a number, they
  are those of the file the task holds, and no read of the path is made. Where it prints one of the
  entries of the script's second heading, as `block special file 103:7`, the file of the mapping at that
  read has the listed type and device number: treat the line as confirmed for that mapping, keep the
  bind blocked, stop nothing and escalate to `{escalation_owner}` with this step's output and the reads' output. Only
  this read confirms a line. Where it prints another type or number, the file of the mapping at that read
  does not match an entry of the second heading. Where it prints an error, the line stays unconfirmed: the read shows neither the file
  the task holds nor that the task still maps one, and no read of a path stands in for it. A ring's line
  has no read of this kind and stays unconfirmed as well. For a line that stays unconfirmed, any read of
  its path is evidence for the escalation and asks no stop. Make no read of the path where one of these holds: the read of the mapping printed a type and a
  number; the path does not start with `/`; the path holds a character other than a letter, a digit,
  `/`, `.`, `_` or `-`, as a path ending in ` (deleted)` or `\040(deleted)` does, and as a path with
  a blank, a `?` or a backslash does; or `readlink /proc/PID/task/TID/ns/mnt` and
  `readlink /proc/self/ns/mnt` do not both succeed and print the same nonempty value. A path with
  such a character is typed into no shell, and the path of a task in another mount namespace is a path of
  that namespace's tree, where the shell's tree can hold another file or none. Otherwise read the device
  type and number of the entry at the path, as root in the same shell, with the path between single
  quotes: `LC_ALL=C stat -c '%F %t:%T' '<path>'`. That read follows links above the path's last name, but not a link at the last name, and shows the
  entry found there at that instant: a file opened in another mount namespace and then handed to the
  task, an entry replaced or mounted over since the task opened its file, or a directory above it
  replaced by a link can leave that path naming another file than the one the task holds, and the read
  does not show which file the task holds. So where the read of a path prints one of the entries of the second heading, the entry at that path
  has a type and number the script listed for the namespace and is not shown to be the file the task
  holds: stop nothing on it. Where it prints another type or number, the entry matches no device in the second heading; a path
  that reads `symbolic link` has a link at its last name at the time of the read. Where no read printed a type and a number, because the task's
  mount namespace was not read, one of
  the conditions above rules the read of the path out, a read prints an error, or a read does
  not return within `{bind_wait}`, the read cannot be made. For every line by name that the read of its
  mapping did not confirm, whatever a read of its path printed: stop nothing, keep the bind blocked and escalate to `{escalation_owner}` with this step's output
  and the reads' output.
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
- **Evidence:** each read's output, exit status and time. For a line by name, also each read the Deviation
  asks for it, the `readlink`, the `ls -d`, the read of the mapping and the read of the path: the command
  as run, its output, its exit status where it returned, or the time it was given up where it did not
  return within `{bind_wait}`, and the line it was made for, kept in `{evidence_store}` ahead of an
  escalation.

```sh
sh scripts/bind-holders.sh "$ctrl"
```

What the read does not see:

- a process that opens the namespace after the read. Nothing holds the read's answer, so the entry conditions
  keep every user of the volume stopped until step 3 returns;
- a hosted client, parked or not: a client binds its network interface alone and opens no device of the
  namespace, so the read prints no line for one. The Entry conditions' rule holds the reads of a
  client's stop, and this step's read stands in for none of them;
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
  sets the block size; otherwise REVERSIBLE by a release, which is made only while the Entry
  conditions' rule still admits one: a hosted client that runs on `{bind_host}` behind the bind
  bars every release on that boot, and a release refuses a record of an earlier boot
- **Precondition:** step 2, made by the operator who binds, right before this step, printed no line behind its
  two headings and exited 0; no service that opens the namespace has started since. Right before this
  step, apply the Entry conditions' rule on a hosted client with its reads made afresh: no stop of a
  hosted client reads unresolved on the present boot. The exclusion of a client's start stands
  since the Entry conditions' reads and is kept until this step returns: no hosted client is
  started on `{bind_host}`, and a unit's start, a timer, a run in the foreground and a
  service that hosts the client through the library are each excluded. Where that cannot be kept,
  run no bind and escalate to `{escalation_owner}`.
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
- **Deviation:** each line the tool prints, and each end with no line, has one item below.
  - the tool prints `kestrike-bind: identity: in-use device=` and a device's name: it found a use, in its check
    or at the count's second exclusive open, and left the controller on `nvme`; run step 2 again, and where it
    prints no line behind its headings the use is a kernel-side one or one the read does not see: escalate to
    `{escalation_owner}` with the output.
  - `kestrike-bind: Identity(OpenFile("<namespace>"))`, with the words that the kernel counts an open file the
    check's readings did not show: the kernel counted an open file of the namespace or of one of its partitions
    at the tool's last open, which the tool's check did not show. The controller is still on `nvme`, no driver
    attribute was written, the tool's record is removed and the device has the block size the tool found. The
    refusal is not without effect on that holder: the tool set the block size twice, and a store the holder made
    through a mapping meanwhile can be lost with no error (What the count costs a holder). Run step 2 again and
    follow its Deviation, which stops nothing: each confirmed holder goes to `{escalation_owner}` with this
    refusal, and the escalation carries the request that the holder's data be checked by the procedure
    of the service it belongs to before that service uses the volume again.
    A name match that step 2's
    Deviation sends to escalation goes there with this refusal as well: the kernel counted an open file, and
    that match can be its holder. That Deviation asks no stop of it here either, and the escalation carries the
    request that its data be checked by the procedure of the service it belongs to. Where step 2 prints no line
    behind its headings, the open file is one the read does not see, a program that opened the device for that
    moment, as a probe of the device manager does, or a file the kernel has yet to release behind a process that
    ended a moment ago, as it releases a ring's registered files: run step 2 and this step again, and where the
    refusal stays, escalate to `{escalation_owner}` with the output. Ahead of that second run, send the first
    refusal to `{escalation_owner}` with the tool's output and the request that each service that opens the
    namespace check its data by its own procedure: a store that the count can lose is lost at that count,
    whoever held the file.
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
    `kestrike-bind: identity: unverifiable what=rings-moving`: the host started a task in every one of the
    reading's 300 windows. Run step 2 and this step again once the starts have stopped; where the host's
    ordinary load keeps starting tasks, escalate to `{escalation_owner}` with the output, the time the refused
    command ran and a series of readings of the `processes` line of `/proc/stat` taken 100 ms apart, the wait
    behind each pass, over a stated span. A window of the check is one pass and the wait behind it, so it lasts
    100 ms and the pass's time: the share of the series' intervals with no start is an upper bound on the share
    of the check's windows with no start, and the time the command ran, divided by the 300 windows of the
    reading that refused, is an upper bound on a window's mean length. The check judges each window and ends at
    the first with no start, so two readings a span apart, which give a mean rate alone, cannot tell a host
    whose starts come in clusters, which passes, from a host with a start in every window, which never does.
  - `kestrike-bind: identity: unverifiable what=processes-listing` and
    `kestrike-bind: identity: unverifiable what=rings-listing`: every listing of the process table the reading
    allows found a process no earlier one listed, or, for the descriptors, followed a fall of the last task ID;
    run step 2 and this step again once the starts have stopped.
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
    and this step again.
  - `kestrike-bind: identity: unverifiable what=processes-covered`: the shell's mount table names a mount at or
    inside a process's directory, or over an entry of `/proc` the readings judge, or the tool could not tell
    where `/proc` stands in that table; take the required access, a shell with the host's own `/proc`, and run
    step 2 and this step again.
  - `kestrike-bind: identity: unverifiable what=processes-walker`: a thread of the reading failed to start or
    panicked; escalate to `{escalation_owner}` with the output.
  - `kestrike-bind: identity: unverifiable what=processes-unread` and
    `kestrike-bind: identity: unverifiable what=rings-unread`: another read of the process table failed, as an
    unreadable count of entered tasks does; take the required access, which step 2 tests, and run step 2 and
    this step again. These two lines also stand for a wait between two passes that the host refused the tool, as
    a system call policy over it can, and for a wait that eight interrupts in a row each left no shorter, as a
    policy that interrupts the tool's sleep and runs none can. The rings' line of the two also stands for a slot
    of a ring's table that shows the tool no name to tell the volume's node by: a registered file whose last
    path component is above 4,096 bytes as the kernel prints it, which a FUSE mount allows, and a slot the
    kernel prints as `/` or as `/\040(deleted)` and no more. Through Linux 6.13 the kernel prints `/` for a file
    system's root directory, for a namespace's file and, from Linux 6.9, for a pidfd, and an empty text for an
    unnamed pipe, which does not refuse; from Linux 6.14, by the kernel's source, it prints `/` for what stands
    at the root of a detached mount, which can be a device's node. So a registration that has nothing to do with
    the volume refuses too, whichever volume the bind names, and step 2 prints no line for such a slot: each
    bind that reads the slot refuses until the ring's table no longer holds the file or the slot prints a name
    the tool reads.
  - Under each of these labels, where the refusal stays, escalate to `{escalation_owner}` with the output.
  - `kestrike-bind: identity: unverifiable what=loops` behind a bind whose readings waited: the host may have
    sent a device event between the check's two readings of the loop devices, which stand ahead of the three
    readings of the processes and behind them. The tool prints the same line with no event where a read of the
    loop devices failed: the host's count of device events was unreadable or moved across every pass over the
    loop devices, the listing of block devices or a loop device's backing file was unreadable or stood under a
    mount, or a loop device's backing path read as deleted or named no file that can back one. Under each cause
    the line is a refusal: the check had no answer, the controller is still on `nvme`, and no later step follows
    it. Run step 2 and this step again, and where the refusal stays escalate to `{escalation_owner}` with the
    output.
  - The tool has printed no line by `{bind_wait}`: it can still be waiting in a reading, with its locks held,
    and can still move the controller. Leave it running, signal no process, start no new bind and no release,
    keep the services stopped and escalate to `{escalation_owner}` with the time waited.
  - A bind ended with no line, as one that a signal or a lost session ended: its record can stand with the
    controller still on `nvme`, and a new bind then refuses for that record. Run no bind and no release on the
    record alone: read `readlink /sys/bus/pci/devices/$bdf/driver`, confirm that no `kestrike-bind` process of
    this owner runs, keep the services stopped and escalate to `{escalation_owner}` with both.
  - `kestrike-bind: RecordChanged { state_dir: "<directory>" }`: a lookup of the mappings record of the other
    owner whose `--other-state-dir` is that directory found an entry and the tool's read of that record answered
    `NotFound`, as happens while that owner's bind or release runs, and the tool refused before any device
    write; run step 2 and this step again, with the same `--other-state-dir` arguments, once the other owner's
    operation has ended, as that owner's operator confirms when its `kestrike-bind` command returns. Where no
    bind or release of that owner was running, where its end is not confirmed within `{bind_wait}`, or where the
    refusal stays, escalate to `{escalation_owner}` with the output.
  - `kestrike-bind: Lock(Kind(WouldBlock))`: another holder has a lock the tool takes. The first is the lock of
    `{bind_state_dir}`, the file `bind.lock` in that directory, which a bind and a release take ahead of their
    checks of the devices and of every driver write: a bind or a release of this owner that still runs holds it,
    and so does a hosted client of this directory, which keeps the lock until its process exits. A hosted client
    of `{bind_state_dir}` is a `kestrike-client` process with `serve` or `start-fail` whose state directory or
    whose mappings' directory is `{bind_state_dir}`: a start takes the lock of its mappings' directory and,
    where its state directory is another directory, that directory's lock as well. Read its holder by the lock
    file's device and inode, as `/proc/locks` lists a lock: first
    `lock={bind_state_dir}/bind.lock; dev=$(stat -c %d "$lock")`, then
    `key=$(printf '%02x:%02x' $(( (dev >> 8 & 0xfff) | (dev >> 32 & ~0xfff) )) $(( (dev & 0xff) | (dev >> 12 & ~0xff) )))`
    and `grep " $key:$(stat -c %i "$lock") " /proc/locks`. The read prints a line
    `FLOCK ADVISORY WRITE <pid> <major>:<minor>:<inode> 0 EOF` for each lock on that file: the two hexadecimal
    numbers are the major and minor numbers of the file's device, which the arithmetic takes out of the device
    number `stat` prints, so the lock of a file with the same inode number on another file system does not
    match. `<pid>` is the process that took the lock, and an open file it passed to another process keeps the
    lock after it has ended. Read the process the listing names:
    `ps -ww -o pid,user,lstart,args -p <pid>` shows a bind or a release as `kestrike-bind`,
    and a client as `kestrike-client` with `serve` or `start-fail` and its two options, `--state`
    for its state directory and `--mappings`
    for its mappings file. The options print as
    the command wrote them and establish no directory: a path of another spelling, a relative path, an option
    left out, a path that cannot be read and the path of a process in a mount namespace of its own can each name
    `{bind_state_dir}`, and `stat` reads a path in the operator's shell and not in the process that opened it.
    The listing names its process by the lock file's own device and inode, so that process counts as a holder of
    this directory's lock whatever its options print.
    `systemctl status <pid>` names the unit a client runs under; a `start-fail` run in the foreground has
    no unit of its own and no unit journal. The lock has other holders than a bind, a release and a
    `kestrike-client`: a service that hosts the client through the library holds the lock of its mappings'
    directory, and an owner's process and a soak run hold the lock of their state directory. A holder that is
    not
    shown to be a bind or a release is left as it is: stop nothing, and escalate to `{escalation_owner}` with
    the line and, of the process, what the next two sentences give. An escalation of this Deviation and the
    evidence carry that
    output for a process of `kestrike-bind`, `kestrike-client` or `kestrike-soak` alone, and of a
    `kestrike-client` line the words up to its `--` alone, as the Entry conditions state. Of a process of
    another program they carry the output of `ps -o pid,user,lstart,comm -p <pid>` and of `readlink /proc/<pid>/exe`,
    which are its PID, its user, its start time and its program's name and path, and no other word of its
    command line: such a program's arguments can hold a credential. Where the holder is a bind or a release,
    wait for its return within `{bind_wait}`, then run step 2 and this step again; where it has not returned,
    leave it running and escalate to `{escalation_owner}` with the line and that output.
    Where it is a client, stop no process as a way to this bind. A client whose `--mappings` names this
    directory's mappings file keeps the lock behind its admission only where that file records a network
    interface and no storage
    controller, as the record of a bind of an ENI alone does. A start refuses mappings that record a storage
    controller, as the record of a volume's bind does, ahead of every native stage, and gives the lock back; a
    start that finds no mappings file ends the same way. Ahead of its read of the mappings a start holds the
    lock as well, whatever they record, for as long as it waits for its state directory's lock. And a bind
    refuses with a line that starts
    `kestrike-bind: AlreadyBound: a mappings record exists in`, if it holds the directory's lock and finds an
    entry named `mappings` that is not a symbolic link. So behind the end of such a client this step would
    refuse all the same, and the directory is not shown to be this bind's: its record is that client's network
    interface, and a release there would restore that interface, remove its record and touch no volume. Run no
    release there, and escalate to `{escalation_owner}` for the host's containment and as a wrong target, with
    the line and the reads above. A client whose `--state` is this directory and
    whose mappings stand in another directory keeps the lock whatever this directory's mappings file records,
    and where none stands: the directory is then a client's state directory, and that client's end licenses no
    bind here either. Leave the client as it is and escalate to `{escalation_owner}` with the line, the reads
    above and the output of `ls -ln {bind_state_dir}`. A client parks, in place of exiting, where its custody
    may not end: it keeps its memory and its locks, so that no other process takes memory the device may still
    write. As it parks it makes at most one attempt at one of two lines on its error stream, which a unit's
    journal can hold where the attempt was made and the stream took it. Each line is best effort, and even a
    write that the error stream took need not appear in the unit's journal. The first,
    `kestrike: a stop of the client's dataplane stayed unproven or passed its deadline; custody stays held until the host is contained`,
    is the line of a client asked to contain: by its port behind a stop that stayed unproven, by a recovery of
    its transport that passed its deadline, or by the release's watchdog at a passed deadline. That client
    publishes no `end` record. The second,
    `kestrike: the release of the client's dataplane held with its port's stop unproven; custody stays held until the host is contained`,
    is the line of a client whose release held at or ahead of the registration's undo. It follows an attempt at
    the `end` record: where that record stands, its `held` names the stage, and the park stands also where the
    record's publication failed. Each line is a reason to keep custody. Neither shows that the device failed to
    prove its stop: the release arms its watchdog behind the port's proven stop, so the first line can follow a
    proven stop, and a release holds ahead of the undo with that stop proven where a pool refuses its release or
    the watchdog cannot be armed, which gives the second. Each line is written at most once and possibly not at
    all: the parking thread skips its attempt where it cannot block `SIGXFSZ`, a line the error stream refuses
    is dropped, and a `start-fail` run in the foreground has no unit journal. So a journal that holds neither
    line shows nothing: silence does not show a client that is not parked. Read the unit's journal of
    the present boot,
    `journalctl -b --no-pager -u {client_unit}`,
    so that a line kept from an earlier, contained boot is not read as an unresolved hold of this one. A client
    with either line in that read wrote that it keeps custody. A line of a park, or an `end` record of the
    client's run whose `held` names a stage, has the operator leave the holder alone and run no release; a
    `held` stage alone does not prove a park, since a release that held at the port's close or a later stage,
    behind the registration's undo, and the held release of a start refused ahead of the port's attach each end
    the process with status 1. In each case the client's stop is unresolved.
    Leave that process as it is, and stop no unit: a stop of the unit can end the process at the unit's stop
    timeout
    with the device uncontained. Start nothing on `{bind_host}`, run no bind, run no release, and escalate
    to `{escalation_owner}` for the host's containment, with the journal's line and the reads above. A client
    whose state is not established is left the same way: this Deviation stops no client. By the Entry
    conditions' rule, the state of a client that runs is not established. Where the lock is held
    with no client up and no bind or release running, do not remove or replace `bind.lock`: the next command
    would then lock a new file while the holder keeps the old one. Escalate to `{escalation_owner}` with the
    line and the output of `ls -ln {bind_state_dir}/bind.lock` and, of the process, what this Deviation lets an
    escalation carry. Where
    the read prints no line, it settles nothing: the refused lock can be a device's, which the tool takes under
    `/run/kestrike-bind` behind this one, the file system can list its locks under another device number than
    `stat` reads, or the holder let go between the refusal and the read. Stop no process on it, and escalate to
    `{escalation_owner}` with the output.
  - `kestrike-bind: Lock(Custom { kind: PermissionDenied, error: LockOwnerRefusal { owner: <n>, directory: <m> } })`:
    the file `bind.lock` of `{bind_state_dir}` belongs to user `<n>` and the directory to user `<m>`. The tool
    takes only a lock file that its directory's owner owns, whoever runs it; it took no lock, and the refusal
    comes ahead of the checks of the devices and of every driver write. Escalate to `{escalation_owner}` with
    the output of `ls -lnd {bind_state_dir} {bind_state_dir}/bind.lock`.
  - The tool makes `bind.lock` with mode `0600`, where the directory holds none and the tool runs as the
    directory's owner. A lock file that an earlier build left at a wider mode, as `-rw-r--r--`, refuses nothing:
    the first bind, release or client start that opens the lock file sets it to `-rw-------`, ahead of its
    attempt at the lock, and goes on; one that finds the lock held has set the mode too. That change keeps out
    later opens only. A process of another user that opened the file while it stood at the wider mode keeps its
    descriptor, and through it can still take the lock for as long as it runs: a bind, a release and a client's
    start are then refused with `Lock(Kind(WouldBlock))`, and a client's `check` answers `check:running` with no
    start up. So where `ls -ln {bind_state_dir}/bind.lock`, read ahead of the first bind, release or client
    start by this build, showed another mode than `-rw-------`, or where the mode the file stood at is not
    known, show behind that first command that no other process has the lock file open. Make the read as root,
    in the host's PID namespace, with no bind, no release, no client and no soak run of this directory running,
    and first read which processes of the three programs run:
    `ps -ww -C kestrike-bind,kestrike-client,kestrike-soak -o pid,user,lstart,args` prints one whole line for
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
    and stop nothing. A
    `kestrike-soak` line is escalated to `{escalation_owner}` with the line: a soak
    run takes its mappings file from its environment. This passage stops no client and no other holder. Where
    the read of the
    processes prints no line of a process,
    the read is
    `set -- /proc/[0-9]*/task/[0-9]*/fd; find -L "$@" -maxdepth 1 -samefile {bind_state_dir}/bind.lock; echo "exit $?"`:
    it prints one line `/proc/<pid>/task/<tid>/fd/<n>` for each descriptor that a task holds on the lock file,
    and behind them the line `exit 0` where the scan read each table it listed with no error. A read that prints
    `exit 0` alone shows no descriptor in the tables it read at its instant and clears no client. A line of an
    error, another status or no `exit` line leaves the read unmade: run it once more, and where it ends so
    again, escalate to `{escalation_owner}` with the output. The printed status is the scan's own, and the scan
    covers the task directories that the shell could list: one that the shell cannot list drops out of the
    pattern with no word. So make the read behind `ls /proc/[0-9]*/task > /dev/null; echo "exit $?"`, which
    lists each process's task directory and prints an error for one it cannot list. An error line or another
    status than 0 there makes the read of the descriptors one that cannot be made, and the direction for an
    unmade read applies. The `set` expands the pattern ahead of the read's start, so the read's own
    `find`, which holds the file while it runs, is not among the tasks it reads. For a line, read the process
    with `ps -ww -o pid,user,lstart,args -p <pid>` and its program with `readlink /proc/<pid>/exe`. This read
    stops no holder, whatever program it runs. Keep each line it prints, other than the line of a
    `kestrike-bind`, with what this Deviation lets an escalation carry of the process, and
    escalate to `{escalation_owner}`; do not remove or replace `bind.lock`. A holder under another name than the
    three programs can keep a device, as a service that hosts the client through the library and an owner's
    process do, and the end of such a process can free memory that its device still reaches. For the line
    of a `kestrike-bind`, wait for its return within `{bind_wait}`
    and run the read again; where it has not returned,
    escalate to `{escalation_owner}` with the line.
    The read sees the descriptor tables of the tasks that stand at its
    instant, as step 2's read does: a descriptor in flight between two processes, a task the host is still
    starting and a ring's registered file it does not see.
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
    of `ls -lind {bind_state_dir} {bind_state_dir}/bind.lock`.
  - `kestrike-bind: AlreadyBound: a mappings record exists in "<directory>"; the requested bind of volume "<volume>" was not performed`:
    the state directory holds a mappings record, its file `mappings`, and the tool refused ahead of its checks
    of the devices and of every driver write (`Binder::bind` in `bind/binder.rs`). `<directory>` is the
    `--state-dir` this command named and `<volume>` its `--volume`; the line of a bind of an ENI alone names no
    volume. The refusal shows that a record stands there and that this bind was not made. The tool read no
    record for it, so the refusal does not show which device the record names, which driver that device is on,
    or that the bind which wrote the record ran to its end. Where this entry may be from a bind that ended with
    no line, follow the no-line instructions above instead. Otherwise compare the recorded device and its driver
    with step 1's evidence, and release nothing without that compare: if its checks pass, a release attempts to
    restore the devices its record names, whichever they are. As root in step 1's shell, before the first type
    read, put the exclusion in force: the release reads under its own lock, not from this compare. Keep the
    record unchanged and exclude another bind, release or client start in this directory until the release takes
    its lock. Keep the directory, its mappings entry and step 1's controller driver free of other changes and of
    other root or directory-owner commands on them through release. Otherwise release nothing and escalate. Then
    set `source='{bind_state_dir}/mappings'`, giving the path as one shell-quoted word. On each compare,
    including a retry, require that this path can be kept naming the same unchanged entry from the first type
    read through the copy. Read its type and byte size, following no link at its last name:
    `LC_ALL=C stat -c '%F %s' -- "$source"`. Require `regular file` and a size at most 3276766. For the copy and
    byte check below, every repeated compare follows the retry instructions. On a retry first save the previous
    private copy's name: `prior=$record`. Require `/run` to be outside the state directory and
    `LC_ALL=C stat -c '%u %a' /run` to print `0 755`. Take one new private copy for this print and all its
    counts, and keep it unchanged for comparison on a retry. Proceed from each copy command to the next only on
    success within `{bind_wait}`: first `record=$(mktemp -p /run mappings.XXXXXX)`, then
    `dd if="$source" of="$record" bs=64K count=3276767 iflag=nofollow,nonblock,fullblock,count_bytes status=none`.
    Require the byte size from `LC_ALL=C stat -c %s -- "$record"` on that private copy to equal the admitted
    size. On failure of any requirement take no record, release nothing, start no bind and escalate with any
    available type/size result or error and bind output, without entry contents. Where the type is
    `regular file`, first require the NVMe and applicable ENI counts below to pass. On a retry also require
    `cmp -s -- "$prior" "$record"` to exit 0 against the previous private byte copy. Then make the record print
    in private, afresh for each compare: with `/run` checked as in step 2,
    `shown=$(mktemp -p /run bind-print.XXXXXX)` and, on success, `LC_ALL=C cat -v -- "$record" >| "$shown"`. Do
    not display, send or put the entry or this print in `{evidence_store}`. For evidence from the compare keep
    or send the type read, available counts, step 1's line, the driver-link result if available and the bind's
    refusal. If any requirement fails, including a missing previous copy, a failed print or a read overdue by
    `{bind_wait}`, release nothing, start no bind there and escalate with those items. In a record of a volume
    the lines `nvme.volume=` and `nvme.bdf=` name the recorded volume and its PCI address. Type no text of the
    record into a shell: the tool read no record, so no reader has checked what its lines hold. Compare the
    recorded volume and address by counts of whole lines, in step 1's shell, and not by eye: the tool's writer
    starts each line with its key and `=`, with no blank, and ends the value at the line's end
    (`Mappings::encoded`). `LC_ALL=C grep -a -c -- '^nvme\.volume=' "$record"` and
    `LC_ALL=C grep -a -c -- '^nvme\.bdf=' "$record"` count the lines that start with the respective key and `=`,
    and `LC_ALL=C grep -a -c -x -F -- 'nvme.volume={volume_id}' "$record"` and
    `LC_ALL=C grep -a -c -x -F -- "nvme.bdf=$bdf" "$record"` count the whole lines equal to those strings, byte
    for byte: with `-a` and under the C locale, `grep` supplies a line feed after a nonempty final line that
    lacks one and takes every other byte, a NUL among them, as data on the line. The lines for `{volume_id}` and
    step 1's address pass this byte comparison where each of the four counts on the same record is `1`, and with
    any other count they do not: either of those lines missing, either key and `=` repeated at the start of
    another line, or another byte behind either value, as a blank, a carriage return or a NUL, gives another
    count. Read the driver by step 1's own variable: `readlink "/sys/bus/pci/devices/$bdf/driver"` prints the
    target of the driver link at that address if it can read the link. A release that reaches restore with a
    recorded ENI attempts to restore its driver. If that succeeds and the leader-network check passes, it
    attempts to restore the recorded network state. For each ENI judgment below, count
    `LC_ALL=C grep -a -c -- '^eni\.' "$record"`. A `0` with exit 1 passes. For a positive count with exit 0,
    require the refused command's `--eni` argument; set `eni` to that argument, not to text from the entry. This
    case passes if `LC_ALL=C grep -a -c -- '^eni\.id=' "$record"` and
    `LC_ALL=C grep -a -c -x -F -- "eni.id=$eni" "$record"` each print `1` and exit 0. On any other result or a
    required argument missing or unknown, take the failed-compare stop below. Where the four NVMe counts each
    print `1` and exit 0, the ENI comparison passes, and the driver link reads as it did in step 1's line and
    ends in `/nvme`, keep the type read, the counts with their statuses and the link's output in
    `{evidence_store}`, run the release of this step's Rollback with the same `--other-state-dir` arguments as
    the bind, and behind a release that printed `released` and exited 0 start again at step 1. The compare
    stands for the record as it was printed and counted, and for no later one, if it stood unchanged through
    those reads: a release takes the directory and any `--other-state-dir` arguments, reads the record under the
    directory's lock and, if its checks pass, attempts to restore the devices it names, compared or not. No read
    of this step holds the record between the compare and that lock. So run that release right behind the
    compare where the operator who makes both can keep the record unchanged and exclude another bind, release or
    start of a client of `{bind_state_dir}` from the first read of the record's type until the release takes the
    directory's lock, with nothing else changing that directory, its entry `mappings` or the driver of the
    controller at step 1's address and no other command of root or of the directory's owner on one of the three
    from that first read through the release; otherwise release nothing and escalate. Ahead of each retry of it,
    the retries the Rollback states among them, and wherever another command touched one of the three since the
    first type read of that compare, start the same exclusion anew before the repeated type read. If it cannot
    be kept for both intervals stated above, release nothing and escalate. Otherwise repeat the type read from
    the original name and, where the fresh entry passes the same checks and a new private copy has been made as
    above, make the four NVMe counts, repeat the ENI comparison for the same refused command, make the fresh
    private print after those checks and read the driver link again. A record that then cannot be read or reads
    otherwise, or a driver link that then cannot be read, differs from the target in step 1's line or does not
    end in `/nvme`, licenses no release: release nothing, start no bind in that directory, and escalate to
    `{escalation_owner}` with the available type reads and counts, step 1's line, the driver-link results if
    available and the bind's refusal. Where it cannot be told whether the record has stood unchanged since the
    first read of its type, with `{bind_state_dir}`, its entry `mappings` and the driver of the controller at
    step 1's address also unchanged, or whether another bind, release or start of a client of that directory ran
    in that time or another command touched one of the three in that time, release nothing and escalate the same
    way. A release that ends any other way, with another print or another exit status, follows the Rollback, and
    where the Rollback states no path for that result, or the result is not known, run no release again, start
    no bind in that directory, and escalate to `{escalation_owner}` with the output. Where a count reports an
    error, prints no number or does not return within `{bind_wait}`, or one of the four NVMe counts is not `1`,
    as for a record that names another volume or another address, that names one twice, or that holds no `nvme.`
    line; where the ENI comparison fails or the record cannot be read; or where the driver link cannot be read
    or reads otherwise than in step 1's line: release nothing, start no bind in that directory, and escalate to
    `{escalation_owner}` with the type read, available counts, step 1's line, the driver-link result if
    available and the bind's refusal.
  - A line
    `kestrike-bind: owner lock: kept the staging entry "<name>" in <directory>: <cause>; see RB-bind-volume step 3`
    on standard error, one for each entry: the owner lock's sweep found an entry at a staging name of one of the
    directory's records and left it there (Entry conditions). The line names the entry's directory, here
    `{bind_state_dir}`. The tool writes these lines to standard error ahead of a refusal's line, which follows
    them on that stream, and ahead of its write of `bound` or `released` to standard output; where one pipe
    carries standard output and standard error, it writes `bound` or `released` first and these lines behind it,
    and a refusal's line still follows them. That is the order of the tool's writes and no more: two separate
    streams show no order between them, and each write waits a bounded time for its stream, so a stream that
    stalls can show fewer lines than the tool wrote. A kept line reports what the sweep found and decides
    nothing about the run. The tool's verdict or refusal line and its exit status do: wherever this runbook names a run that
    printed `bound` or `released` and exited 0, or a refusal's line, a run that printed kept lines beside it is
    such a run. Behind each of those outcomes the entry goes through the reads, the move and the sync below.
    Behind `bound` and exit 0 the bind stands and no second bind follows; the entry refuses the next write of
    the record whose staging name it holds, so take it through this item before an owner or a client starts over
    the directory. Behind
    `kestrike-bind: mappings failed: the staging name "mappings.tmp" holds an entry this write did not make`,
    with the device's state behind it, the tool wrote no record and no driver attribute, and the state it prints
    names the controller's driver as step 1's line read it; where it names another driver, escalate to
    `{escalation_owner}` with the output. Where it names that driver, and once the reads behind the move and the
    sync below have passed for `mappings.tmp`, run step 2 and this step again. Behind any other refusal's line,
    take the entry through this item and then follow the item of that line, to escalation where that item sends
    it: the kept line is no cause of that refusal and no reason to run the bind again. Behind `released` and
    exit 0 the release stands and no second release follows. Behind a refused release, take the entry through
    this item and then follow the Rollback for the line the release printed, which states the refusals behind
    which the release is run again with the same arguments: the kept line is none of them. A release, a
    `kestrike-soak` run, a client and a bind that this runbook excludes take from this item its reads, its move
    and its sync alone, and none of step 1, step 2 or the bind.
    Take each kept entry through this sequence with the binary ended and under this guard.
    Until the sequence's sync has returned 0, start no process that takes the directory's owner lock (Entry
    conditions), a bind and a release among them, and keep each unit of `{lock_units}` masked, so that neither a boot
    nor another unit's dependency starts one: a unit that is disabled still starts where another unit wants or
    requires it.
    `{lock_units}` holds every unit of `{bind_host}` whose start runs a process that takes the directory's owner lock,
    under whatever name the unit is started: a unit that runs `kestrike-bind`, `kestrike-client` or `kestrike-soak`,
    and a unit of a service that hosts the client through the library under its own program name, whose start takes
    the lock of its mappings' directory.
    A command of this item that has not returned within `{bind_wait}` is a step that failed, and its effect is
    unknown: the operator's wait ends there, the command may still run, and the disk and the manager are read again
    before anyone repeats or undoes the step.
    From ahead of the record of the units until their read-back as masked, no unit of `{lock_units}` is started: a
    timer, a socket, a path, another unit's dependency and an operator's start are each excluded. Where that cannot be
    kept, set no mask and escalate to `{escalation_owner}`.
    Make the guard from a shell in the service manager's own mount view: `readlink /proc/self/ns/mnt /proc/1/ns/mnt`
    prints the same line twice and exits 0.
    Where it prints anything else, the shell's `/etc` can be another directory than the one the manager reads: set no
    mask, make no move, and escalate to `{escalation_owner}` with the read.
    Read each unit's settings ahead of the first mask, since a masked unit loads with none of them:
    `systemctl cat <unit>` prints the unit's file and its drop-ins. Where a setting gives the unit's process another
    root, or puts another directory at the path that `dir` names below, as `RootDirectory=`, `RootImage=`,
    `BindPaths=`, `BindReadOnlyPaths=` or `TemporaryFileSystem=` over that path does, the process read another
    directory than this shell reads there: set no mask, make no move, and escalate to `{escalation_owner}` with the
    read. The same holds for a run that no unit started and whose root and mount view the operator cannot state, as a
    run inside a container.
    A mask of this guard is a link to `/dev/null` at `/etc/systemd/system.control/<Id>`, under the unit's `Id`.
    systemd 252 reads that directory ahead of `/etc/systemd/system` and of each directory behind it in the manager's
    default search path. So the link masks a unit whose file stands in `/etc/systemd/system`, for which `systemctl mask` exits
    1 with a line that ends `already exists.`, as it masks a unit whose file stands in `/usr/lib/systemd/system`, and
    it outlasts a boot.
    The hand-back lifts a mask by the removal of that one link, and this item runs neither `systemctl mask` nor
    `systemctl unmask`.
    A `systemctl unmask <Id>` by another hand leaves this guard's link in place: on systemd 252 it reads the entry at
    `/etc/systemd/system/<Id>` alone, removes a mask that stands there with each link of `/etc/systemd/system` that
    leads to it, an alias and a dependency link among them, and removes no entry of `/etc/systemd/system.control`.
    It prints no line for this guard's link and exits 0, and the unit stays masked until the hand-back.
    Make the directory where the host has none, and hold its file system to the Entry conditions' reads of the state
    directory's file system, made with `/etc/systemd/system.control` in the place of `{bind_state_dir}`:
    `mkdir -p -m 0755 -- /etc/systemd/system.control` exits 0;
    `findmnt --nofsroot -no SOURCE,FSTYPE,OPTIONS,MAJ:MIN --target /etc/systemd/system.control` prints one line, whose
    type reads `xfs` or `ext4` and whose options hold none of `norecovery`, `noload`, `nobarrier` and `barrier=0`; and
    for ext4 the `dumpe2fs`, `lsblk` and options reads of the Entry conditions pass for that line's device.
    That file system is the one the masks' sync flushes. Where one of those reads does not pass, as for `tmpfs` or
    `overlay`, for an error or for no line, nothing here shows that a link there stands across a power cut: set no
    mask, make no move, and escalate to `{escalation_owner}` with the reads.
    The directory itself is no link: `LC_ALL=C stat -c %f -- /etc/systemd/system.control` prints a mode that opens
    with `4`. Those reads show the mount that holds the directory at the time of the read: that the host puts no other
    file system over `/etc/systemd` later in its boot than the manager's first read of its units is the operator's
    account, and a limit of this guard.
    Ahead of the first mask, record the links that stand:
    `LC_ALL=C find /etc/systemd/system /etc/systemd/system.control -type l -printf '%p -> %l\n' | LC_ALL=C sort; printf 'exit %s\n' "${PIPESTATUS[0]}"`
    prints each link of the two directories with its target, the masks and the alias and dependency links that stand
    ahead of this pass among them, and `exit 0`.
    Record the state of each unit of `{lock_units}` as well:
    `systemctl show -p Id -p LoadState -p ActiveState -p MainPID -p ControlGroup <unit>` prints the unit's values, and
    its `Id` line names the unit that the manager loads for that name, which is another name than `<unit>` where
    `<unit>` is an alias.
    A mask on an alias leaves the unit startable under its own name, so each mask of this guard goes on the `Id`.
    Set a mask only where every unit reads `LoadState=loaded`, names no control group, by an empty `ControlGroup=`
    line or by none, and reads `ActiveState=inactive`, or `ActiveState=failed` beside `MainPID=0`: where a unit reads
    any other state, `deactivating` among them, reads `failed` beside another `MainPID` line or none, reads another
    `LoadState`, or names a control group, set no mask on any unit, make no move, and escalate to `{escalation_owner}`
    with the reads.
    A unit that reads `inactive` and names a control group keeps a process there, as a service with `KillMode=process`
    leaves one when it ends, and that process can take the lock; `ActiveState` and `MainPID` show nothing of it.
    A unit that reads `LoadState=masked` is masked by another hand, as by a pass of this item that has not handed
    back: this pass cannot keep that mask in place, so the rule above holds for it as for every other `LoadState`.
    A unit that reads `failed` beside `MainPID=0` has no main process, as the unit of a run that ended on a kept entry
    has none, and this item runs no `systemctl reset-failed`.
    On systemd 252, behind the manager's reload a masked unit loads with none of its unit file's settings, and a
    service in a stop state gets its stop timer again from the manager's default with `SendSIGKILL` on, so a client
    parked on its unit's stop can be killed.
    Behind those reads, write the `Id` of each unit, each `Id` once, into this pass's record in `{evidence_store}`:
    the record names each mask this pass is to set, ahead of the first of them. An `Id` at which the read of the links
    shows an entry is no mask of this pass: set no mask, make no move, and escalate to `{escalation_owner}` with the
    reads.
    Then, for each `Id` of the record, with `id` set to it as one shell-quoted word, set the mask:
    `ln -sT -- /dev/null "/etc/systemd/system.control/$id"` exits 0 and replaces no entry.
    Right ahead of the reload, read each unit again by the record's read. Where a unit's lines differ from its record,
    a start came between the record and the masks: make no reload, remove each link this pass set by the hand-back's
    read and removal, sync that directory's file system as the hand-back does, and escalate to `{escalation_owner}`
    with both reads. That second read narrows the time in which a start goes unseen and does not close it.
    Then `systemctl daemon-reload` exits 0, and each `Id` of the record is read back from the manager:
    `systemctl show -p Id -p LoadState -p ActiveState -p MainPID -p ControlGroup "$id"` prints that `Id`,
    `LoadState=masked`, the recorded `ActiveState`, `MainPID=0` or no such line, and an empty `ControlGroup=` line or
    none.
    Where that read names a main process or a control group, a process of the unit runs behind the mask: make no move,
    keep the masks, and escalate to `{escalation_owner}` with the reads.
    A link on disk alone shows nothing of the manager, which reads it at its reload: `LoadState=masked` is the
    manager's own reading of the unit.
    This item stops no process and no unit.
    A process of those that no unit starts, as a lane's case, a `kestrike-measure` command or the `init` or the
    `reset` of a lab build of `kestrike-owner`, is held off by its operator until the hand-back below.
    Where a mask cannot be set, as where `ln` prints an error that ends `File exists` for an entry that another hand
    left at that name, where the reload exits with another status than 0, or where a read of the guard prints anything
    else than stated, make no move and escalate to `{escalation_owner}` with the reads. An `Id` whose `ln` failed is
    marked in the record as no mask of this pass.
    Wherever this item ends behind its first mask, the masks of this pass's record stay in place, and the hand-back
    below alone lifts them: behind the last entry's sync, or, where the item ended in escalation, on
    `{escalation_owner}`'s word. That word rests on one of two states, each shown by reads made afresh: no entry moved
    in this pass; or each entry this pass moved stands under its `.legacy` name and under no staging name, behind a
    sync of its directory that returned 0. Where it ends ahead of the first mask, no mask is left to hand back.
    The directory `/etc/systemd/system.control`, where this item made it, stays behind every end and behind the
    hand-back: with no link of this pass in it, it masks no unit.
    Behind the read-back of each unit and ahead of the first listing, read or move, make the masks durable:
    `sync -f -- /etc/systemd/system.control` exits 0.
    A mask is a link in that directory and stands across a power cut only behind that sync of the directory's file
    system: until it has returned 0, a power cut can take a mask away, and a boot behind it starts the unit.
    Where that sync prints an error, exits with another status than 0 or does not return within `{bind_wait}`, make no
    move, keep those units masked, and escalate to `{escalation_owner}` with the reads and the sync's output.
    Set `dir` to the directory the process used, as one shell-quoted word, here `dir='{bind_state_dir}'`, the word of
    the command's `--state-dir`: take it from the command as it was started and never from the line, which prints each
    byte of it outside UTF-8 as a replacement character.
    That word names the process's directory in this shell only where the process resolved it in this shell's root and
    mount view, which the read of the unit's settings above and the operator's account of the run show, and no read of
    this sequence.
    Ahead of the first listing, hold `dir` to an absolute path:
    `case "$dir" in /*) printf 'absolute\n' ;; *) printf 'relative\n' ;; esac` prints `absolute`.
    Where it prints `relative`, make no listing and no move, and escalate to `{escalation_owner}` with the tool's
    lines and the command's arguments: `find` reads a start that opens with `-` as an option or an expression, and a
    relative path is read from the shell's working directory, which can be another than the binary's.
    Then resolve `dir` once, so that each later command of the sequence names the directory by a path that holds no
    link: `real=$(realpath -e -- "$dir" && printf x) && real=${real%$'\n'x} && dir=$real && printf '%q\n' "$dir"`
    prints one line, the directory's path with each link on it resolved, in the shell's quoted form, which shows a
    line feed and each other byte outside printable ASCII in the path.
    Where it prints an error or no line, `dir` is as it stood: make no listing and no move, and escalate to
    `{escalation_owner}` with the output.
    Take the entry's name from a listing of that directory, and from the line only where the line gives it byte for
    byte: the text between the kept line's quotation marks is a display of the name, which shows a byte outside UTF-8
    as `\x` and two hexadecimal digits, some characters as `\u{`, hexadecimal digits and `}`, and a quotation mark or
    a backslash behind a backslash, and a shell reads none of those back.
    Where that text holds ASCII letters, digits, periods, hyphens and underscores alone, it is the name byte for byte:
    set `pattern` to it, as one shell-quoted word.
    Where it holds any other character, the line identifies no entry byte for byte, and this item gives such an entry
    no `.legacy` name: a lab build's `reset` lists `soak-store`, and it ends on a name there that is no UTF-8 text.
    Make no listing and no move for that line, and escalate to `{escalation_owner}`, on whose word the entry leaves
    the directory, with the tool's lines and the output of `LC_ALL=C ls -lab -- "$dir/."`, which lists the directory
    that `dir` names and prints a byte outside printable ASCII behind a backslash: as three octal digits, or as the
    letter that C gives it, `\n` for a line feed and `\t` for a tab among them, with a blank and a backslash behind a
    backslash as well.
    Then list the entry of that name with each byte kept:
    `mapfile -d '' -t found < <(LC_ALL=C timeout 30 find "$dir/." -mindepth 1 -maxdepth 1 -name "$pattern" ! -name '*.legacy' -print0) && wait $!; listed=$?`,
    where the start `"$dir/."` has `find` list the directory that `dir` names and `timeout 30` sends that `find` a
    `SIGTERM` 30 seconds behind its start, and `printf '%s %s\n' "$listed" "${#found[@]}"` prints the listing's status
    and the entries' count, `0 1`.
    `listed` reads `0` only where `mapfile` read the list to its end and `find` exited 0 inside that limit: it reads
    `124` where the limit's signal ended `find`, the status of `find` where `find` failed, and the status of `mapfile`
    or of `wait` where one of those failed.
    Where `dir` names no directory, as a link with no target, a regular file or a link to one does, `find` prints an
    error and that status is another than `0`.
    Where the status is anything else than `0`, the listing failed and its count shows nothing; where the count is
    `0`, no entry stands under that name any longer.
    In either case make no move, and escalate to `{escalation_owner}` with the tool's lines, the listing's output and
    the output of that `ls`.
    Where the listing printed `0 1`, set `name=${found[0]##*/}` and `kept="$dir/$name.legacy"`: the pattern holds no
    character that `find` reads as a wildcard, so `name` is the line's name byte for byte.
    First read the entry itself, with a read that follows no link:
    `LC_ALL=C stat -c '%f %u %h %s %d %i' -- "$dir/$name"` prints one line, the entry's mode in hexadecimal, its user,
    its count of names, its size, its device number and its inode number.
    The mode's four digits open with the entry's type: `8` for a regular file, an empty one as one that holds bytes,
    `a` for a symbolic link, `4` for a directory, `1` for a FIFO, `c` for a socket, and `2` or `6` for a device.
    Where that line opens with `a`, a symbolic link, and the entry stands in `soak-store`, or its name opens with
    `authority-refused-` or `authority-unconfirmed-`, read in any ASCII case and past bytes outside ASCII, make no
    move: a `kestrike-soak` run's receipt check follows a link at every name of `soak-store` and at each such name of
    the state directory, a name that ends in `.legacy` among them, and refuses the run where the link's target cannot
    be read, whatever the cause (a missing target, a loop of links, a refused search), so a move to a `.legacy` name
    leaves that refusal standing.
    Leave the link where it stands, start none of those processes, and escalate to `{escalation_owner}`, on whose word
    the link is moved out of the directory, with the tool's lines and the read.
    For every other entry go on.
    Where the mode opens with `8`, read the file's digest through one open that follows no link and does not wait:
    `dd if="$dir/$name" bs=64K iflag=nofollow,nonblock status=none | sha256sum; printf 'exit %s\n' "${PIPESTATUS[0]}"`
    prints the digest's line and `exit 0`, and the first read, made again behind it, prints the line it printed. No
    digest is read of an entry of another type.
    Then read that the name the entry moves to is unused: `LC_ALL=C stat -- "$kept"` prints an error that ends
    `No such file or directory`.
    Where it prints an entry's status, as behind an earlier pass of this item for the same staging name, leave that
    entry as it stands and set `kept="$dir/$name.2.legacy"`, or the first of `.3.legacy`, `.4.legacy` and so on for
    which the read prints that error.
    Then move the entry, whatever its type, inside its directory: `mv -nT -- "$dir/$name" "$kept"`.
    With `-n` and `-T` the move replaces no entry and enters no directory, and no link to one, that stands at the
    second name, and `mv` can exit 0 with nothing moved, so its exit status does not show the move.
    The reads behind it do: `LC_ALL=C stat -- "$dir/$name"` prints an error that ends `No such file or directory`,
    `LC_ALL=C stat -c '%f %u %h %s %d %i' -- "$kept"` prints the line the first read printed, with the same device and
    inode numbers, and for a regular file
    `dd if="$kept" bs=64K iflag=nofollow,nonblock status=none | sha256sum; printf 'exit %s\n' "${PIPESTATUS[0]}"`
    prints the two lines the digest read printed ahead of the move.
    Then sync the directory that holds both names: `sync -- "$dir"` exits 0.
    The move stands across a power cut only behind that sync: until it has returned 0, a power cut can put the entry
    back under its staging name.
    Where a read prints anything else than stated, where the `mv` or the `sync` prints an error or exits with another
    status than 0, where one of them does not return within `{bind_wait}`, or where the sequence was interrupted ahead
    of the sync's return, stop: move and remove nothing further, leave each entry where it stands, start none of those
    processes, keep those units masked, and escalate to `{escalation_owner}` with the tool's lines, the reads and the
    outputs.
    Behind a sync that returned 0 for each kept entry of the directory, with every read as stated, hand the units
    back: for each `Id` of this pass's record that is a mask of this pass, and for no other, with `id` set to it,
    `readlink -- "/etc/systemd/system.control/$id"` prints `/dev/null` and `rm -- "/etc/systemd/system.control/$id"`
    exits 0.
    Where the hand-back is made again, as behind a power cut, an `Id` whose link is gone is passed over:
    `LC_ALL=C stat -- "/etc/systemd/system.control/$id"` prints an error that ends `No such file or directory`. An
    entry that is no link to `/dev/null`, and every other error, ends the hand-back in escalation.
    Behind the last removal, `systemctl daemon-reload` exits 0,
    `systemctl show -p Id -p LoadState -p ActiveState "$id"` prints for each `Id` of the record that `Id`,
    `LoadState=loaded` and the recorded `ActiveState`, or behind a boot the state that boot gave the unit, the read of
    the links prints the lines it printed ahead of the first mask, and `sync -f -- /etc/systemd/system.control` exits
    0. A hand-back that is made again runs these four as well, whatever it removed.
    Until that sync has returned 0, a power cut can put a link back, and the unit then stays masked behind the boot
    until this hand-back is made again.
    Where a step of the hand-back prints anything else than stated, remove nothing further and escalate to
    `{escalation_owner}` with the reads and this pass's record.
    The hand-back removes the links of this pass's record alone: it lifts no mask that another hand set, enables no
    unit and starts none.
    A name that ends in `.legacy` is no staging name: no staging sweep removes an entry under such a name, and no open
    of `kestrike-bind` or `kestrike-client` refuses for one.
    The move clears the staging name and shows nothing more: it does not show that a later run of `kestrike-soak`
    passes its receipt check or starts.
    A lab build's `reset` removes each regular file of `soak-store` and each regular file of the state directory whose
    name opens with `authority-refused-` or `authority-unconfirmed-`, a `.legacy` file among them, and removes nothing
    where such an entry is no regular file.
    Put the tool's lines, each read with its output, the guard's among them (the read of the mount view, the reads of
    the file system, each unit's settings, the links that stood, each unit's recorded state and its second read, this
    pass's record of its masks, each unit's lines behind the mask and behind the hand-back, and the links behind the
    hand-back), and the exit statuses of the two reloads, of the masks' two `sync` runs, of the `mv` and of the
    directory's `sync` in `{evidence_store}`; the entry's bytes stay in the directory.
    Where the cause reads `bytes its record's proof refuses` or `<n> bytes, past its record's bound` and the first
    read's line opens with `8` and holds, as its second and third values, the number of the user the binary runs as
    (`0` for `kestrike-bind`) and `1`, the entry is a regular file of that user with one name, which a write cut by a
    power loss under an earlier build leaves.
    Every other cause or read (a file of another user or of two names, a symbolic link, a directory, a FIFO, a socket,
    a special file, another spelling of a staging name) is an entry that no write of the tool leaves: send the
    evidence to `{escalation_owner}` as well, and go on.
    `kestrike-soak` prints the same line behind `kestrike-soak: owner lock:` for an entry of `{bind_state_dir}`, and
    behind `kestrike-soak: soak store:` and `kestrike-soak: soak watermark:` for an entry of
    `{bind_state_dir}/soak-store`, the directory of its store; it ends at exit 2 behind the watermark's line, and
    behind `kestrike-soak: soak store: Unknown` where the entry holds the staging name of a record the run creates.
    `kestrike-client` prints the line behind `kestrike-client: the state directory:` for `ready.tmp` and `end.tmp` of
    its `--state` directory and ends at exit 1.
    The same sequence applies with the binary ended and with `dir` set from that command as it was started and never
    from the line, so that the sync is of the directory that holds both names. A `kestrike-soak` run takes no
    directory as an argument: its directory is the one that holds the mappings file that `KESTRIKE_MAPPINGS` names in
    the run's environment, as its unit or its caller set it, behind `kestrike-soak: owner lock:`, and `soak-store` in
    that directory behind `kestrike-soak: soak store:` and `kestrike-soak: soak watermark:`. A client's is the
    directory that its `--state` option names, behind `kestrike-client: the state directory:`.
    The same command is started again only behind one of those three ends, each a refusal for the kept entry, and only
    once the reads behind the move and the sync have passed.
    A run that ended on any other line is not started again on this item's word: that line goes by the procedure of
    the service the binary belongs to, or to `{escalation_owner}` where none names it.
    Put nothing at the name `watermark`: a `watermark` that is missing behind the move, or a second refusal, goes to
    `{escalation_owner}`.
  - Any other refusal, or a failed driver step, which prints the device's state: escalate to
    `{escalation_owner}` with the output.
  - Behind a bind that printed `bound`, an owner's attach that refuses with `ExtendedReportUnsupported`: the
    attach found bit 0 of CTRATT clear on the controller. The refusal is the attach's, and the bind stands: the
    controller stays on `vfio-pci` until the release of this step's Rollback, with the same `--other-state-dir`
    arguments as the bind, returns it to `nvme`. Where the owner also printed
    `kestrike: the refused attach kept the controller attached; custody stays held until the host is contained`,
    the attach's own detach failed: that process does not end by itself and keeps the controller. Leave the
    process and the bind as they are, run no release, and escalate to `{escalation_owner}` at once, whatever
    step 1's read had printed, with that read as recorded and the owner's lines. Where the owner printed no such
    notice, the controller is not shown detached: the attach returns the same refusal where its own detach
    failed, and only an owner that attaches through the wrapper that holds custody (`attach_or_hold`) prints the
    notice, once, with a failed write dropped. Run that release only where the owner's operator confirms both:
    that the refused attach returned through a path that detached the controller, as that wrapper's return of
    the refusal to its caller shows, and that the owner's process then ended normally, by its own exit: while
    that process runs, the release refuses and restores nothing. Where the owner's process ended by a panic or
    was killed, where the owner recorded a stop as unproven, where the owner attaches outside that wrapper, as a
    case of the hardware lane does, where the detach is not known, or where the two are not confirmed within
    `{bind_wait}`: run no release, start no new bind, leave the bind and a process that still runs as they are,
    and escalate to `{escalation_owner}` with the owner's full output and step 1's read as recorded, whatever
    that read had printed; the services stay stopped. Where the release prints anything but `released` or exits
    with another status than 0, leave the bind as it is, start no new bind and escalate to `{escalation_owner}`
    with the output, whatever step 1's read had printed; a release that prints `RecordChanged` follows the
    Rollback. Behind a release that printed `released` and exited 0: where step 1's read had printed `io2` and
    `True`, escalate to `{escalation_owner}` with that read as recorded and the attach's refusal. Where it had
    not, the bind was made past step 1's stop: the release ends the procedure, and a new bind starts at step 1.
- **Retry or reconcile:** each run of this step follows a fresh read of step 2.
- **Rollback or roll-forward:** `kestrike-bind --release --state-dir {bind_state_dir}`, with
  `--other-state-dir {other_state_dir}` for each other owner as in the bind, returns the controller to `nvme`. A
  release reads the other owners' records by the same check (`Binder::release` in `bind/binder.rs`). It returns
  nothing that a process lost to a miss. Nor does it return a store that the count's set of the block size
  dropped. An unresolved stop of a hosted client on the present boot of `{bind_host}` is a stop
  condition ahead of every release, the first among them and not a retry alone: apply the Entry
  conditions' rule right before the release, with its reads made afresh, and where a stop reads
  unresolved or a read cannot be made, run no release, stop no unit, and escalate to
  `{escalation_owner}` for the host's
  containment with the reads. From those reads until the release returns, no hosted client is
  started on `{bind_host}`, as this step's Precondition states for a bind; where that cannot be
  kept, run no release and escalate the same way. A release that prints `kestrike-bind: RecordChanged { state_dir: "<directory>" }` refused before
  any restore, for the cause the Deviation states: run it again with the same `--other-state-dir` arguments
  once the other owner's operation has ended, as that owner's operator confirms when its `kestrike-bind`
  command returns. Where no bind or release of that owner was running, where its end is not confirmed within
  `{bind_wait}`, or where the refusal stays, escalate to `{escalation_owner}` with the output. A release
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
  `--mappings` names this directory's mappings file, and no other client, shows by the lock it
  keeps behind its admission that the directory's record is an inventory of a network
  interface alone and not the volume's binding: a start refuses mappings that record a storage
  controller. Ahead of its read of the mappings such a start holds the lock as well, whatever they
  record. A release there, behind that client's end, would restore the client's network
  interface, remove its record and touch no volume. Escalate that case to `{escalation_owner}` for
  the host's containment and as a
  wrong target, and run no later release in this directory. A client whose `--state` is this
  directory and whose mappings stand in another directory keeps the lock whatever this
  directory's record holds, and that client's end licenses no release here either: stop nothing,
  run no release and no later release in this directory, and escalate to `{escalation_owner}`
  for the host's containment. The two lines of a
  park are read as the Deviation reads them. The first is
  `kestrike: a stop of the client's dataplane stayed unproven or passed its deadline; custody stays held until the host is contained`,
  and the second is
  `kestrike: the release of the client's dataplane held with its port's stop unproven; custody stays held until the host is contained`.
  Each line is a reason to keep custody. A line of a park, or an `end` record whose `held` names a
  stage, has the operator leave the holder alone and run no release; a `held` stage alone does not
  prove a park. Each line is best effort: it is written at most once and possibly not at all, even
  a write that the error stream took need not appear in the unit's journal, and a `start-fail` run
  in the foreground has no unit and no unit journal. So a journal that holds neither line shows
  nothing.
  A release that prints a kept staging entry's line stands by `released` and exit 0, or is refused by its refusal's
  line, as this field reads them, wherever the kept line stands among its lines: the entry goes through the
  Deviation's item on a kept staging entry, and the kept line is no reason to run the release again.
- **Evidence:** the tool's output and exit status, and the `driver` link read after it.
