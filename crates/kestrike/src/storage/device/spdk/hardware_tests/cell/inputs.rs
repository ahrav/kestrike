//! What `measure` is given: the `KESTRIKE_CELL_*` variables and the keys of the workload file this crate reads.

use std::collections::HashSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use super::json::{self, Field, Value};
use super::ops::{Class, Request, STAGED_LIMIT, overstaged};
use super::owner::{Overlap, Shape};
use super::phases::Plan;
use super::tape::Tape;
use super::timed::Row;
use crate::storage::layout::ObjectGeometry;

pub(crate) const USAGE: &str = "\
measure: one workload file against a bound EBS volume in five phases.
The owner runs from the kestrike test build or from the measure binary kestrike-measure, under a fixture
authority with harness-saved coverage; no product binary serves here. A run overwrites the volume's metadata units and writes the workload's
objects inside KESTRIKE_CELL_BYTES, and removes the state directory's owner file and soak store: name a
disposable volume and a state directory of this cell alone. An admitted run removes the state directory's
cell-record and cell-samples of an earlier run ahead of the bind: save them before a retry.
Each tenure attaches with the bounds of the shape record KESTRIKE_CELL_SHAPE names. Where the variable is
unset, the tenure attaches with the shape that the product selects for the workload's kind. The run holds in
flight what rates.concurrency says under either, and RECORD states that count under concurrency. The selected
shape passes the checks a record passes: a workload whose rates.concurrency is above the shape's read
operations is refused at the input check, with both counts, and so is a population whose attach passes the
kind's attach budget, at the input check or, on the plan sized from the tape, behind the bind with exit 1.
Such a run takes a smaller count or population, or names a record.
A run for a row that an earlier seal holds names KESTRIKE_CELL_CLOCK=scripted and its shape record. Where such
a row ran with no record, it ran with the harness's bounds: a command table of 8
over a requested SPDK queue depth of 10, 4 read commands, 1 metadata command, 2 reservation commands, a read-ahead
of 0 and buffers of 16384 bytes, whatever rates.concurrency reads, and read operations of the larger of
rates.concurrency and 2. As a record those bounds are read_ops the larger of rates.concurrency and
2, read_commands 4, read_ahead 0, buffer_bytes 16384, table_depth 8 and metadata_commands 1.
RECORD states under io the bounds the run's last volume attach was tried with, also
where that attach was refused, and null where the run tried no volume attach; under shape it states the record
that was read: null where the variable is unset, else an object of the file's sha256 and its members, write_join
among them where it is nonzero; and under shape_selected whether the product's own shape check admitted every
volume attach of the run over the attached drive: true, false, or null where the run attached no volume; under
shape_run the bounds the owner ran the attached volume under, read from that volume, and under shape_product the
same members of the host's plan for the attached device, both null where the run attached no volume: a run whose
two objects differ in a member is no run of the product. The three members cover the attach alone, and the
RECORD of a run that states its volume's rates says so under shape_scope. Of the host's plan a run with no
shape record takes the command table, its read and
write shares, the read-ahead, the storage poll, the buffers and the bound on open writes. Under every shape the
run keeps its own requests in flight, which rates.concurrency gives, its own fills in flight, which
KESTRIKE_CELL_FILLS_IN_FLIGHT states below, its own index, with a fill record for each of those fills, its own
marks on the storage, which are none, and its own end for a fill that the storage refuses for want of a run: a
true shape_selected beside two equal objects states the product's attach, and the rest of the owner is the
cell's. A device whose driver grants fewer commands than the run's table asks is refused in two places, where
a shipped owner lowers its plan to the grant: the run's first zeroing reads the grant ahead of its first write
and cuts the run as `table DepthExceedsDevice`, with no open entry, and an open's attach is refused with the
attach's variant Table and the run ends with that open refused. Two
runs compare by the members of io and shape; the digest names the file.
A recovery helper pool of the test build waits up to 60 seconds at each receive of a running job's terminal,
and one poll of the owner makes up to 34 such receives back to back, the tenure's adoption bound, where a
shipped build's receive returns at once: the warm load of restart reaps the device's completions once in each
poll of the owner, ahead of those receives, and the restart's figures hold for this composition.
The recovery helpers and the warm load's scoped workers are placed on the CPUs the invoking thread may use, less
the CPU it runs on at the input check, which the driver's environment pins the owner to; a scoped worker's
placement is best effort. A thread that may use that CPU alone is refused with recovery-cpus at the input check,
ahead of the state directory's creation, and RECORD states that CPU and the count of the others under cpus.
RECORD states there too the memory node that the host states for that CPU, or null, and the nodes that the
arena and the storage are bound to: that node, and 0 where the host states none.
The driver's environment starts on a CPU below 128, its lcore bound: a thread that runs on CPU 128 or above at the input
check is refused there with recovery-cpus, ahead of the state directory's creation.
RECORD's warm.install_run is the warm load's install tick the executable was built with: the entries a
lane installs, and the pairs a destination publishes, in one tick.
A measured run of the start form starts the cell recipe's measure executable, built with
KESTRIKE_MEASURE_INSTALL_RUN=shipped, whose RECORD reads 1048576 there; the publication's run of 4 and the
group bits of 2 stay the test build's, so that result is no timing of a shipped build.
A measured run of a later build starts the recipe's copy of the binary as <binary> measure: the binary is built
outside tests with the shipped tick, publication run and group bits, and its RECORD reads 1048576 there.
Each MEASURE line carries the same number as members.warm_install_run, its last member: 1048576 from the
measure executable or the binary and 16 from any other test executable.
Run the command as root in the host's PID namespace, as the ignored case or as the binary's subcommand:
  <test executable> --ignored --exact storage::device::spdk::hardware_tests::cell::measure::measure --nocapture
  <binary> measure
Required variables:
  KESTRIKE_CELL_RUN          the run's name: 1 to 64 of A-Z a-z 0-9 . _ -
  KESTRIKE_CELL_CYCLE        the cycle, a whole number
  KESTRIKE_CELL_DEVICE       the volume's block node, /dev/<name> with a name of letters and digits
  KESTRIKE_CELL_BYTES        the bytes the owner may write: a multiple of 4096, sizes.volume_gib * 2^30,
                             and at least 4096 below the device's size
  KESTRIKE_CELL_STATE        the state directory, an absolute path with no .. component (a path with one is
                             refused by the variable's name, the path and that rule): mode 0700 under
                             root-only ancestors,
                             outside /run, on a file system that gives an unnamed file (O_TMPFILE) with
                             /proc mounted, since the identity record is linked from such a file; the
                             measure of the cell and of io2 also hold it, behind the owner lock and ahead of
                             the device probe, to the soak store's rule for its state directory: owned by
                             the command's user under ancestors only root or that user can write, outside
                             /run and /var/run by path and by identity, on a file system whose type reads
                             other than tmpfs and ramfs (io2's characterize applies no such rule)
  KESTRIKE_CELL_LIMIT_S      seconds of CLOCK_MONOTONIC the command may take, 1 to 604800
  KESTRIKE_CELL_WC_MANIFEST  the write-combining manifest a bind checks, an absolute path: a regular file
                             owned by root and writable by root alone, its last name no symbolic link
  KESTRIKE_CELL_WORKLOAD     the workload file, an absolute path: a regular file, its last name no symbolic link
  KESTRIKE_CELL_SEED         one of the workload's seeds
  KESTRIKE_CELL_COMMIT       the commit the executable was built from, 40 lowercase hexadecimal digits
  KESTRIKE_CELL_TOOLS        the kestrike-tools binary, an ELF executable of at most 1 GiB, an absolute path:
                             a regular file that root or the command's user owns, with no write right for
                             its group or for others, read from the status of the descriptor that is copied;
                             a build with both `measure-tape tape` and `measure-judge samples`,
                             whose judge prints GETS lines only under its flag --gets; the judge first
                             runs behind the phases and the release
  KESTRIKE_CELL_TOP          the checkout the tools binary runs on, an absolute path
  KESTRIKE_CELL_CLASS        baseline, noise, characterization or candidate
  KESTRIKE_CELL_TARGETS      the targets file, an absolute path, with the class candidate and no other:
                             a regular file, its last name no symbolic link
The command refuses, by its variable's name, the first of the six input paths, in the order KESTRIKE_CELL_WC_MANIFEST,
KESTRIKE_CELL_WORKLOAD, KESTRIKE_CELL_TOOLS, KESTRIKE_CELL_TOP, KESTRIKE_CELL_TARGETS and KESTRIKE_CELL_SHAPE, that
stands at or below a name this command keeps in the state directory. The check walks the longest leading part of
the path whose entries it reads, with each symbolic link that part crosses, and joins the rest of the path by its
spelling to that part's resolved path; it refuses a path where an entry that walk visits, or the joined path, stands
at or below such a name, and a path where that walk or that resolution fails. The check compares each path's spelling
with the state directory's resolved path; an input that reaches an entry at or below such a name through another
mount of the state directory, of a directory above it or of an entry under it, or through a hard link to a file
under it, is the operator's to keep out of a run.
The comparison is by bytes: on a state directory that folds case, a kept name spelled in another case passes the
check and is the operator's to keep out as well. A kept name's staging suffix .tmp is read as the build's
record writer reads a staging name: in any ASCII case, past bytes outside ASCII and ahead of trailing periods
in a build of the later tree, and as the literal .tmp in the start form, whose writer stages at that name alone.
A staging name at which the acquisition of the owner lock removes a file is a kept name as well, compared byte
for byte as it is spelled: mappings.tmp, authority.tmp, and authority-refused- or authority-unconfirmed- with 64
lowercase hexadecimal digits and .tmp. The start form holds none by that rule, since its acquisition removes no
file at one; mappings.tmp stays a kept name in it, as the staging name of mappings.
Limits, the judge's own: a samples file of at most 8 GiB; a workload or targets file of at most 1 MiB;
at most 2^25 rows of one measure. A workload is refused here where sizes.population_objects, or
rates.requests_per_second times durations.steady_s or times durations.restart_span_s, is above 2^25,
or where rates.concurrency times the largest record of a class, weighted or not, is above 2^30 bytes,
the owner's bound on the bytes of the fills in flight.
The saturation's count of hits depends on the measured throughput and is not checked ahead of the run. A run
that counts more than 2^25 hits in its saturation, the judge's limit of rows of one measure, ends at the judge
with exit 1 behind all five phases, unless the samples file of all phases would first pass 8 GiB: that run is
cut at the line that would pass it, with exit 1 and no judge.
The tape's rows stay in memory for the five phases at 48 bytes a row: at most 4.5 GiB where the load,
open and saturation sections each hold 2^25 rows. The tape's text is read a line at a time.
The tools binary is copied once, ahead of the bind, into a memory file that the kernel seals against every
write. Both tools run from that copy, and RECORD's tools_sha256 is the copy's digest. Behind each tool's run
the file that was opened for the copy is read again through that descriptor, under the limit: another length,
other bytes or a failed read ends that step, and a file put at KESTRIKE_CELL_TOOLS behind the copy is not read.
The targets file is read once, ahead of the bind, into a memory file that the kernel seals against every write.
The judge reads that copy, and a file put at KESTRIKE_CELL_TARGETS behind the copy is not read.
RECORD's targets_sha256 is the SHA-256 of the copy's bytes, null for a run with no targets file, and a copy that
cannot be made or sealed refuses KESTRIKE_CELL_TARGETS as an unreadable targets file does.
RECORD states the native library's two patch sets: install_patches, the digest that the build record of the
linked install states, null where the build read none, and commit_patches, the digest of the patch set the
build read. A run of the class candidate asks for a sealed row, which a run takes over the commit's library
alone: where install_patches is null or differs from commit_patches, the input check refuses
KESTRIKE_CELL_CLASS with both, ahead of the state directory's creation. Every other class runs on, and its
RECORD shows the difference. A build of the start commit's form, whose binding crate states no patch set,
writes the word start-form in both members and refuses no class by them.
Optional: KESTRIKE_CELL_SHAPE, the shape record, an absolute path in UTF-8 (a value that is not UTF-8 is refused
by its variable's name, the value's lossy decoding and that rule, for this and each other KESTRIKE_CELL variable):
a regular file of at most 1 MiB,
its last name no symbolic link, that holds one JSON object
with exactly the members read_ops, read_commands, read_ahead, buffer_bytes, table_depth and metadata_commands,
and optionally write_join, each a whole number of digits inside its type (u32, u32, u8, u32, u16, u32, u32); an
absent write_join reads 0; and optionally best_fit and hold_full, each true or false, an absent one false. A
tenure's plan takes read_ops, read_commands, read_ahead, metadata_commands,
write_join, best_fit and hold_full, and each of its recovery limits holds at least one read window:
buffer_bytes, at most 256 KiB, in, and 24 times that out; a warm plan's limits hold the smaller of 16 and
table_depth such windows, beside two guards in. The read, receive and maintenance pools hold buffers of
buffer_bytes, the read pool the larger of read_ops * (1 + read_ahead) and 4, plus 4, the receive pool twice that,
and the maintenance pool the larger of metadata_commands and the smaller of 16 and table_depth. A clean stop writes
its checkpoint in runs of consecutive units, one
command a run of at most the volume's checkpoint run: one unit at write_join 0, and otherwise the least of
write_join, buffer_bytes and the recovery I/O share's bulk room, in 4096-byte units, at least one. Each attach's
command table is table_depth deep over a requested SPDK
queue of the larger of 10 and table_depth. Each get asks the volume for read_ahead grants ahead, at its start and
again behind each turn's deliveries, until the volume has added them or the read's last command is submitted.
The get asks once more for each chunk whose grant merged into a kept grant, up to read_ahead grants ahead.
The input check runs the build's attach checks on the selected shape, the default one included, with this
harness's reservation limits, a heap arena and no device.
Exit 2 with the reason `shape-record: ` and the attach's variant, or the text of the plan's or the pools' check:
a shape those checks refuse (a table_depth below 8, or above the 192 commands that the pinned driver's default
I/O queue of 256 entries holds (Table), a write_join that is no multiple of 4096 or above the bytes one write
command carries (WriteJoin), or a zero in a member other than read_ahead and write_join), read_ops below
rates.concurrency, pools whose records take more than 2^28 bytes or whose backing is over 32 GiB, or a dry
charge that leaves under one hundredth of a tenure's attach budget (Envelope, with the
charge, the bytes the check admits, the budget and the units of the checkpoint that a warm attach is charged
over). The attach budget is 2^28 bytes, and 2^30 bytes for a workload of the kind nvme; a build of the start
commit's form holds 2^28 bytes for every kind. A shape has a warm guard where the bitmaps a
warm load keeps take at most 2^26 bytes: 8 bytes for each 64 key slots, one more than the keys, and 8 for each 64
of the payload's 4096-byte units, the payload being KESTRIKE_CELL_BYTES less its metadata prefix, each count rounded up
to a multiple of 64; a tenure of such a shape can open warm. The dry charge is what the build's attach
charge computes for the plan at the workload's population over the heap arena and no device: the cold plan's
where the shape has no warm guard.
The input check refuses pool backing over 32 GiB before creating storage or the heap arena; at or below that cap,
if the other early checks pass, it builds the heap arena before calling the product's attach checks.
Where the shape has a warm guard the input check charges the warm attach of the restart: the attach behind a
clean stop whose checkpoint holds one unit and one more for each 41 keys of the plan, rounded up, the units a
clean stop writes for that many objects of one extent each. The check runs once more behind the bind, on the
plan sized for the tape, whose keys hold the tape's new keys, and a refusal there ends the run ahead of its
first open with exit 1 and its cut. The clean stop charges the checkpoint it wrote, by the function the input
check charges with, ahead of the restart, against that attach
budget, before the stop writes or publishes anything: a shape that fails there cuts the run at that stop
with `warm-envelope` and the refusal named, ahead of the restart's first reading, and emits no MEASURE line.
A clean stop publishes cell-owner-scope, one line that holds the run, the cycle, KESTRIKE_CELL_BYTES and the SHA-256
of the owner line, ahead of the owner file cell-owner. The owner line holds 128 bits drawn at that stop: a later
clean stop draws its own 128 bits, so its owner line differs from an earlier one's unless the two draws are equal.
A failed draw cuts the stop with `owner-nonce` ahead of the warm-envelope charge and of the checkpoint's writes:
the owner file, its scope line and the authorization stay as they stood. The stop still runs the volume's shutdown.
For an owner file that is not canonical or names another
device, an open goes on to a cold attach and removes the file ahead of it. An open refuses a canonical owner file
naming this device whose cell-owner-scope is absent or not canonical (owner-unbound), cannot be read (owner-file)
or names another digest, run, cycle or byte count (owner-scope), with nothing attached, the owner file kept and
cell-owner-scope kept where it stands. The
run zeroes ahead of its serve stretch and its refill, and each zeroing removes the owner file, so a measured run
meets no such file. No exercise command zeroes: there such a file stands until the operator empties the state
directory. A clean stop also publishes, ahead of cell-owner-scope,
the device's authorization of its warm open: one line in the device directory /var/lib/kestrike-cell, outside every
state directory, under the hex SHA-256 of the volume's serial, holding the serial and the SHA-256 of the owner line.
An open loads an owner file only where that line names it; any other owner file that passes those checks and fits
the shape's layout opens cold as the fallback with the reason Unauthorized, and an unreadable line refuses the
open (owner-file). A device directory that is no directory of mode 0700 of the cell's user refuses an open, a
clean stop and a zeroing alike (device-directory). A state directory
at, inside or holding the device directory is refused (state-directory), by its spelling or by its resolved
path, or by its device and inode where a bind mount gives one directory two names, as is one at or inside a staging
name /var/lib/.kestrike-cell.staging.<pid>, and the run refuses such a KESTRIKE_CELL_STATE as it reads its inputs,
ahead of any act. These checks read the two directories and their ancestors alone: a mount of the device directory
below the state directory is read by none of them, and the host's layout must not make one. Where a check cannot
read the device directory or /var/lib, for a cause other than an absent entry, the run is refused as it reads its
inputs (`device-directory view <kind>`). Every tenure
must see the host's device directory: an open, a clean stop or a zeroing whose mount namespace, root, /var/lib or
/var/lib/kestrike-cell is not the one process 1 of the host sees, or cannot be compared with it, or whose
/var/lib or an ancestor of it is owned by a user other than root or writable by its group or others, is refused
(device-directory) ahead of any use of the device directory; the caller's root must be the same mount as process
1's root, by its mount id. A device directory that is a symbolic link, or that holds an entry that is itself a
directory, is refused the same
way (device-directory). An open, a clean stop and a zeroing each open the device directory once, with no link
followed at its name, read its type, owner and mode on that descriptor, and read, remove and write the line
through it. The open's descriptor lives as long as its tenure, and the tenure's first fill or invalidation
revokes the line through it. A directory put at /var/lib/kestrike-cell behind such an open answers no read and
takes no removal and no write of that open, stop or zeroing. A device directory that is moved away between two
tenures takes its line along, and the next open goes cold (Unauthorized). A directory that was moved away or
replaced must not be put back once a tenure or a zeroing ran without it: that tenure or zeroing revoked nothing
in it, and the line it kept would name an owner file of an earlier tenure again. The holds cover an exchange
during one open, clean stop, zeroing or tenure, and no time between two tenures. One that is moved away or replaced
between a tenure's open and its clean stop cuts the stop (`device-directory moved`) ahead of the owner file's
retirement and of the checkpoint's writes: the owner file, its scope line and the line stay as they stood, and
the stop writes no line elsewhere. A run cut there ends with exit 1 and that cut in RECORD: the rows of load,
steady and saturation stay in its samples file as measured, and it holds no restart and no refill row, so no warm
row of that run counts. A clean stop makes the device directory only where its tenure's open found none and none
stands at the stop. The operator's precondition: /var/lib and its ancestors stay in place and visible during each
tenure and between successive tenures of the device, across reboots too, with no host mount that redirects or
hides /var/lib or the device directory. The cell does not detect a breach of that precondition, and the claim
holds only while it is kept. Every build that runs a tenure on the device must hold the
authorization: a tenure that a build without it runs in another state directory revokes nothing, and the first
directory's next open then attempts a warm load behind it; the load's own checks of the session and of the
checkpoint it reads from the medium decide whether that open is warm, with its check of the format's ID. A clean
stop writes into the owner line the ID of its volume's format, 16 random bytes that each format draws and writes
into both root blocks, and a warm open compares that ID with the one its volume read. Another ID, or a device
that holds none, shuts the warm volume and opens cold as the fallback with the reason OtherDevice, on a volume of
the kind ebs as on nvme and hdd, whose root gate answers that word for another label. The ID states which format
of the volume wrote the line, and so which run, since each measured run zeroes its device first; the session and
the checkpoint state which tenure of that format. An owner line without the ID, as an earlier build wrote it,
opens cold once with the reason Unauthorized, and the clean stop behind it writes a line with the ID. A build of
the binding file's start form writes no ID and compares none; it loads a line that states one by the line's
digest, which holds the ID. A load that its root gate or its checkpoint refuses keeps that refusal's reason,
whatever ID its volume read. A build ahead of the ID reads a line that states one as no canonical owner line
and opens cold as the fallback with the reason OwnerFile. The first clean stop creates the device
directory at the staging name /var/lib/.kestrike-cell.staging.<pid> of its own process, while it holds the lock of
the file /var/lib/.kestrike-cell.staging.lock, which it creates with mode 0600 and leaves in place, and removes
only that staging name, where it is an empty directory of the cell's user; a file or a non-empty directory there,
or a lock file that is no private regular file of the cell's user, cuts the stop (owner-authorization). A creator
tries the lock up to 100 times and pauses 10 ms between a try that finds it held and the next; where the
hundredth try still finds it held, the clean stop is cut with `owner-authorization WouldBlock`. A
staging directory a process left when it ended stays until the
operator removes it with `rmdir /var/lib/.kestrike-cell.staging.<pid>`, or until a later process given the same ID
removes it at a first creation of its own, while it stands empty. A cold open, a tenure's first fill
or invalidation, a clean stop and a zeroing revoke the line durably ahead of their first write. The state
directory's owner lock holds one user of the device from the line's read through each revocation inside that
directory; no lock spans two state directories, so the claim covers tenures of one device that run one after
another and none that overlap. A tenure on another host revokes nothing here, and a medium and line rolled back
together, or a line restored from a copy, lie outside the claim. Read behind the bind: the keys the tape adds, at the
plan's sizing, the sized plan's dry charge and the hugepages that back the pools, each ending the run ahead of its first open with exit 1 and
its cut. Zeroing checks the live driver's grant against the shape's table depth ahead of its first write, a
grant below it cut as `table DepthExceedsDevice`, then its own four-command table, the device transfer limit for
its writes, and the persistence profile and prefix area. Each volume attach checks that depth against the live
grant again and checks the plan against the device's transfer and atomic-write geometry, starting with the
load's first open after zeroing. A
refusal at zeroing before the load ends the run with exit 1 and its cut but no open entry; a refusal at open
ends it with exit 1, its cut and that open's entry.
The restart's open gives its warm load the restart's span: each turn of the load's wait starts with a reading of
the run's clock, and the load is polled in that turn while the reading stands under the reading ahead of the
open's first attach, which the samples file's restart line states as command_us, plus durations.restart_span_s.
At a reading at or past that instant and under the command's limit with the load still running, the open shuts
the warm volume and, where the reading ahead of the fallback's attach stands under the limit too, attaches cold
as the fallback with the reason Bootstrapping; the span has then passed, and the restart is cut with limit where
the first reading of its replay stands at or past the command's limit, and as replay-behind where that reading
stands under the limit and a row was due the slack or more before the span's end. Where the reading ahead of the
fallback's attach stands at or past the limit, the open starts no cold attach, the run is cut with limit, and
that open's entry reads refused with the reason attach. A failed reading in that wait, or one at or past the
command's limit, shuts the warm volume and cuts the run with clock or limit, and that open's entry reads refused
with the reason warm-wait.
Optional: KESTRIKE_CELL_STEP, the gate of a unit. A unit is one measure command of N on one host, each with a
device, a state directory and a CPU set of its own, stepped by one starter. The value is <go>,<ready>: two
distinct descriptor numbers of 3 or above that the starter left open, go the read end of a pipe and ready the
write end of another pipe. Another form, a descriptor that is not open or not such a pipe end (one opened with
O_PATH among them), or the two ends of one pipe is refused at the input check, ahead of the state directory's
creation. The starter hands both numbers to the command, which works through close-on-exec copies of them,
sets those non-blocking and closes the two numbers behind that check. A thread of the command's own makes every
write to ready and every read of go and closes go, and a second one closes ready, so a peer that stalls inside
the kernel's copy of a pipe write or read holds those threads and not the owner's. At each of five
points it writes a word and a line feed to ready and waits until go holds the same line: load behind the first
zeroing and ahead of the load's open; steady and saturation ahead of their opening readings, with the tenure
open and the rig stepped between looks; restart behind the clean stop and ahead of its first reading; refill
behind the second zeroing and ahead of its first reading. No wait stands inside a timed span. RECORD's
restart_wait_us holds the restart's wait in microseconds, from the wait's first reading behind the clean stop to the
restart's first reading: the clean stop's time is the saturation's end_us to the restart's begin_us in
cell-samples less restart_wait_us. It is null where the gate is unset and on a run cut ahead of that reading.
Each turn of a
wait reads the run's clock and, where no look is pending, asks one look at go: on an empty pipe whose writer
stands open the look waits
up to 5 ms, and it returns at once where the pipe holds a byte or its writer has closed. A turn asks to wait
up to 1 s for its look's answer, and no longer than its reading left of the command's limit or 20 ms,
whichever is more; behind a look unanswered that long the same look stays pending and the wait turns on, each
turn asking to wait up to 5 ms for that same answer, to its limit. These bounds hold the time a turn asks to
wait for an answer; they bound neither the thread's scheduling nor the rig's step in a turn, so a wait can
return later than its limit by more than them. Behind the answer that ends a wait the command reads the clock
once more,
and a failed reading or one at the limit ends the wait with clock or limit. Each read of go has room for the
pipe's whole size, which the thread reads ahead of it, so a packet of a packet-mode pipe is taken whole
whatever stream bytes stand ahead of it; the command keeps the bytes behind a word for the next wait, which
compares them ahead of its look. A wait ends with the cut
step at other bytes, at the end of go, at a go whose pipe holds more than 1 MiB, at a read of more bytes than the
size read ahead of it, where the pipe grew behind that reading and a packet can be cut, or at a refused write or
read, a ready with no room for the word among
them; with clock at a failed reading; and with limit at the command's limit. A cut with the tenure open stops
the tenure. Behind the refill, or behind the cut and the tenure's stop, the command ends its gate: it waits up
to 1 s on the monotonic clock, past its own limit where that is reached, for the two threads to close go and
ready. A command that is refused ahead of its first phase and writes a record ends its gate the same way, behind
the device's release and ahead of the record. A thread that a stalled peer still holds inside a pipe call passes
that bound. The run's cut is then step-held where the run had no cut, and else its cut with `; stop step-held`
behind it. ready stays open where the held call is the write to it or its close, and the command goes on to its
teardown, its record and exit 1; the kernel keeps the process, behind a SIGKILL too, until the peer's copy ends.
The starter keeps one pipe pair a unit: it holds the write end of each unit's go and the read end
of its ready, and no other process holds a copy of a unit's go reader or ready writer, so that a closed go and
the end of a unit's gate each end their pipe. It releases a phase by writing its word to every unit's go once every
unit's word stands on its ready, and closes every go where one ready ends early; the rig signals no unit.
Unset, the run makes no wait and writes to no descriptor.
Optional: KESTRIKE_CELL_HUGEPAGES, the unit's share of the host's 2 MiB hugepages, a whole number of 1 or more.
At the input check, behind the CPU read, the command takes the arena's pages from the pools' validated
configuration and reads the kernel's count of free 2 MiB pages once
(/sys/kernel/mm/hugepages/hugepages-2048kB/free_hugepages), and then the count of each node that the
configuration binds the arena to, which is the node N that the host states for the owner's CPU, and node 0
where it states none (/sys/devices/system/node/nodeN/hugepages/hugepages-2048kB/free_hugepages). It
refuses, with a reason that
starts with hugepages, an arena above the share, fewer free pages than the share, fewer free pages on the
arena's nodes than the arena takes, or a count it cannot read. RECORD states share, arena and free, the
host-wide count, under hugepages, and null where the variable is unset. The share bounds the arena alone:
the driver's own allocations draw on the same pool. Beside KESTRIKE_CELL_OWNER the arenas of the product's owners
count with the command's own against the share, and one owner's arena against the free pages of those nodes too.
The check holds that node's count to this unit's arena
alone: on a host of several nodes the starter gives the units it starts together shares that sum to no more
than the free pages of the node their arenas lie on.
Optional: KESTRIKE_CELL_ADMITTED_SERIAL, the serial the caller admitted for the volume: 1 to 20 printable
ASCII characters with no space and no =. The device probe refuses, under KESTRIKE_CELL_DEVICE and ahead of
the identity record and the bind, a node whose serial reads otherwise and a bound volume of this boot whose
mappings record holds another serial. Unset, the probe takes the serial it reads under the node's name.
Optional: KESTRIKE_CELL_VOLUME_IOPS, the operations a second the volume is provisioned for, a whole number of 1
or more: the volume_iops of an owner's configuration. It is set beside KESTRIKE_CELL_VOLUME_BYTES_PER_SEC or not
at all.
Optional: KESTRIKE_CELL_VOLUME_BYTES_PER_SEC, the bytes a second the volume is provisioned for, a whole number
of 1 or more: the volume_bytes_per_sec of an owner's configuration. One of the two without the other is refused
by both names, and so is one of another form, a value that is not UTF-8, a 0 and a count past
18446744073709551615 among them, with the rule its value breaks. Where both are set, the input check asks the
host's plan for an owner's start on the workload's
kind at these rates, under the reservation limits the command's owner serves under, and refuses, ahead of the
state directory and in the plan's words, a rate that an owner's start refuses and a table that the rates and
the Report deadline do not hold. A plan that stands gives the run its attach: where KESTRIKE_CELL_SHAPE is unset
the tenure attaches with the shape, the storage poll, the buffers and the bound on open writes that plan derives
from the rates, and under either shape_selected, shape_run and shape_product are judged against that plan. A kind
the product plans no start for takes no rate. RECORD states the two under volume_rates, as operations and
bytes_per_s, beside shape_scope; unset, a run plans, attaches and records as it did, and its RECORD holds
neither member.
Optional: KESTRIKE_CELL_OWNER, the owner that the run turns: product, its one word. Another word, an empty one
included, is refused at the input check, and so is product in a build that is neither a test build nor one with
the lab cfg, and beside a workload of another kind than ebs, nvme and hdd. Unset, the command turns the cell's own
owner, and every word of the table below is refused by its name. The kinds' prepare command holds the words to
the same rules.
The start form of the cell starts no owner of the product's: it refuses product in every build.
Under product the command starts the product's owner over the bound device by the product's plan and start, with
its record store in memory and rings in memory in the network card's place. The first life opens fresh, lays the
tape's load section and runs the phases that the words name. It stops, and a second life opens warm and sends hits.
The words are read ahead of the workload file, and the product's plan of them is made ahead of the state
directory. The words KESTRIKE_CELL_SHAPE, ENDS, FILLS_IN_FLIGHT, GETS_IN_FLIGHT, JOURNAL and BODIES, each behind
KESTRIKE_CELL_, are the cell's own owner's and are refused beside product. KESTRIKE_CELL_VOLUME_IOPS and
KESTRIKE_CELL_VOLUME_BYTES_PER_SEC reach the configuration of the product's owner.
KESTRIKE_CELL_COMPARE takes the same two words here and reads edges where it is unset: the peer compares the first and
the last 64 bytes of each hit and every byte of one hit in 64. Under whole it compares every byte of every hit. Beside
PLAYS=sealed:<gets> it reads whole where it is unset, and edges is refused. The words of a run under product:
    KESTRIKE_CELL_SINCE_TRIM_BYTES  required: the bytes written to the device since its last trim
    KESTRIKE_CELL_STORE_MS          the store's time for a call in milliseconds, 20 where unset
    KESTRIKE_CELL_LISTING_MS        the time of the listing of the volume's attachments in milliseconds, 0 to 1000 and
                                    0 where unset
    KESTRIKE_CELL_SENDS             the sends of each phase that no other word counts, 1 to 268435456, 20000
                                    where unset
    KESTRIKE_CELL_LOADS             the phases behind the lay, apart by commas: hits:<pace>:<sends>,
                                    fills:<pace>:<sends>:<passes> or mix:<pace>:<sends>:<lead>, with closed,
                                    half:<rate> or nine-tenths:<rate> as the pace. Unset, SENDS hits and then
                                    SENDS fills, both closed
    KESTRIKE_CELL_PLAYS             a road in place of those phases; SENDS and LOADS are refused beside it.
                                    restart:<fills> runs two lives: the lay, so many fills of new keys and a get of
                                    each key, a planned stop, and behind it as many fills and the keys that had hit.
                                    tape:<gets> or flood:<gets> plays the tape's three sections in one life, with
                                    the raw program's hits a second as gets. The fill of a new key begins
                                    behind its get's miss, and a tape whose open section asks no laid key plays
                                    its fills alone; the record counts those gets as gets_left_out.
                                    sealed:<gets> plays the sealed order in three lives and states the measures of
                                    the file that KESTRIKE_CELL_TARGETS names, with the gets a second that its
                                    saturation plans as gets. It requires that word and KESTRIKE_CELL_KEYS_ABOVE
    KESTRIKE_CELL_YOUNG_KEYS        the gets of each owner ask the last so many keys laid, every laid key where unset
    KESTRIKE_CELL_CHANGED_BYTE      1, where one fill of each paced phase carries one changed byte in the body laid
                                    ahead of it. Each phase states how the owner dropped it and is no row
    KESTRIKE_CELL_KEYS_ABOVE        the keys that the plan holds above the population, 0 where unset. PLAYS=sealed
                                    requires it
    KESTRIKE_CELL_TTL_S             the life of each object that the peers put, in seconds, 1 to 4294967 and 3600 where
                                    unset. A run that reads its keys for longer names a longer one
    KESTRIKE_CELL_ENGINE_BYTES      the owner's engine memory, 268435456 where unset
    KESTRIKE_CELL_PEER              ahead, which an unset variable reads, where the peer lays each body ahead of
                                    its fill, or client, where it runs the product's client
    KESTRIKE_CELL_WATCH             who hands each datagram of the peers over at its instant: none, which an unset
                                    variable reads, for the session's own thread, second for a thread on the second
                                    peer's processor, or the number of a processor for a thread there
    KESTRIKE_CELL_CAPACITY_BYTES    the volume's size, and
    KESTRIKE_CELL_ATTACHED_HOSTS    the hosts it is attached to, 1 or more. A run of the kind ebs states both beside
                                    KESTRIKE_CELL_ADMITTED_SERIAL
    KESTRIKE_CELL_OWNERS            2 to 8 owners of one local drive in this process, 1 where unset, with
    KESTRIKE_CELL_OWNERS_STATE      an absolute path from which each owner's state directory is named,
    KESTRIKE_CELL_OWNERS_SEATS      each owner's processors, <turn>/<lane, recovery and checks>/<peers>, parted by
                                    semicolons, and
    KESTRIKE_CELL_OWNERS_RECORD     the file of the process's record, which the line cell-owners prints too. PLAYS
                                    is refused beside several owners
    KESTRIKE_CELL_ANSWERS           an existing directory with no entry life-1 or life-2: each life makes its
                                    own there and writes one file of answers a phase
    KESTRIKE_CELL_ZEROED            a count that the record repeats as zeroed_prefix_bytes
    KESTRIKE_CELL_BESIDE_RELEASE    a JSON value that the record repeats as beside_release
The kinds' measure command moves its thread to the processor that KESTRIKE_CELL_TURN_CPU names, 0 to 127, ahead of
the input check, and the owner turns there. A processor that the thread may not run on is refused. Beside it
every other processor that a run of one owner may use lies on the turn's memory node, or the check refuses the word.
Each life ends in one line cell-shipped and its record, printed behind the release of the device, and cell-record
holds those records, one a line. No RECORD line is printed, and a judge starts under PLAYS=sealed alone. A record's
exit is 1 where a phase failed or the life was cut, and the command exits 1 where one record's exit is 1. A refused
release, a failed teardown and the command's limit stand as the last life's cut. A run that ends ahead of its first life
prints the RECORD of a run that was cut.
Optional: KESTRIKE_CELL_COMPARE, the source of a fill's body and the compare of a hit's bytes: whole or edges,
and whole where the variable is unset. Another word, an empty one included, is refused at the input check.
RECORD states the word under compare.
Under whole the owner's thread draws each fill's body ahead of the fill's start and compares every byte of
every hit with a stream it draws again. Under edges the command draws a pool of bytes from the seed once,
behind the bind and ahead of the first zeroing, and makes no byte of a body in a phase: the pool holds 8192
blocks of 64 bytes and a run of 2147483648 bytes more than the largest record less 64, so that the fills of a
population whose records together pass the host's shared cache read their bodies from memory outside it;
RECORD states the run's length under pool_bytes, and null under whole. The draw takes about 1 second, and
its 2 GiB are ordinary memory beside the arena's huge pages: the command reads MemAvailable of /proc/meminfo
ahead of the draw and ends the run with a cut of pool where it reads less than the pool's bytes or gives no
reading. An object of a key and a
version is one of the blocks and then a slice of the run that starts at a multiple of 8192 bytes. Keys in a
row take starts the largest record or more apart, every start of the run is taken once before one is
taken again, and the four versions of a key start a quarter of the run apart. The pair of the
block and the slice's start is one of 2147483648, by the key and the version's remainder by 4, so two
objects of keys below 536870912 whose keys differ, or whose versions differ by 1 to 3, hold different pairs.
Every record of the workload holds 128 bytes or more, a block and 64 bytes of the run: a workload with a
shorter record is refused under edges behind the bind, with the cut pool. A fill hands the product those two
pieces of the pool.
The compare of a get reads, for every get, the first 64 bytes and the last 64 bytes that the read hands off
against the object of the asked key, of the version of the read's first chunk and of the asked class's length,
and for about one get in 64, each drawn from the seed and the get's number in its phase's loop, every byte. The key, the
split and the length that the read completes with are held to the asked ones, and the version to the one of
the read's first chunk and to the get's own, under either word; the capture arm of the io2 measure holds it
to the first chunk's alone;
and the product verifies each byte it hands off against its own checksums under either word. The edges
compare does not read the bytes between a get's first and last 64 on the other gets: a read that hands off
other bytes there with both ends and the length right ends hit on those gets, where the whole compare ends it
mismatched.
Under edges the generator's reading is of the edges compare, and no pattern is compared behind the last
phase: the saturation's loop reads CLOCK_MONOTONIC in nanoseconds ahead of and behind each chunk's compare
that reads a byte, and sums the differences.
compared_bytes is the count of the bytes that the compare read for the saturation's
gets, the two ends of each and every byte of about one in 64, which can stand below hit_bytes; pattern_us is the time
that 67108864 bytes take at that rate, in whole microseconds rounded up and at least 1, and share_ppm is the
stated quotient. A reading that fails, or a sum past 64 bits, leaves generator null.
A run of the class candidate, baseline or noise takes the whole compare and five phases alone, since the
runs of those classes give a sealed row its values and a MEASURE line states no compare: edges beside one of
them, and KESTRIKE_CELL_ENDS beside one of them, is refused at the input check. The class characterization
takes both words.
Optional: KESTRIKE_CELL_ENDS, the phase a run ends behind: saturation, its one value, and the refill where
the variable is unset. Another word, an empty one included, is refused at the input check. Under saturation
the run is load, steady and saturation: it stops its tenure behind the saturation's closing line with the
clean stop, releases the volume, and runs no second zeroing, no restart and no refill; the step gate asks
three words and ends behind the third; and no judge starts, which takes a file of five phases: beside no end
of exit 1 the command ends with exit 0, no MEASURE line, its BUSY and FILL-BUSY lines and a RECORD whose measures is 0 and
whose verdict is none. A run of three phases in which a get ended mismatched ends with exit 1, and RECORD
states under judge the count of those gets. Such a run leaves the owner file of its clean stop in the state
directory, where a full run's second zeroing removes it. No figure of such a run shows anything of a
restart or a refill. The trace tool measure-trace takes a run of five phases: under
KESTRIKE_CELL_ENDS=saturation the measure ends well and the trace tool then fails for the judge that did not
run. RECORD
states under phases the names of the phases whose timed loop ran to its closing line, in their order: the
five of a run that ran to its end, load, steady and saturation of a run that ended behind its saturation,
and fewer for a run that was cut ahead of a phase's closing line; in the record of a run under
KESTRIKE_CELL_ENDS=saturation,
gets_reported_from_draining, payload_writes and drive_seconds hold those three phases' keys and no key of restart
or refill.
Optional: KESTRIKE_CELL_CLOCK, the clock provider of each tenure's volume: segment, which is also what an
unset variable reads, or scripted. Another word, an empty one included, is refused at the input check. Under
scripted the volume attaches the cases' clock, which reports each reading trusted, its storage's tick stands
and each poll's time is 0. Under segment the volume attaches the shipped provider, the reader of the
bounded-clock daemon's segment over the host's default segment path and /dev/vmclock0 with a shipped start's
arguments (smeared UTC, 4 read attempts, a bracket of 1 ms), and its storage takes that start's clock contract
(10 ms, 200 ppm); each turn of the owner reads CLOCK_MONOTONIC once, hands the reading to the storage as its
tick and polls the volume with it in microseconds. Each reader is opened and read once at the draw of its
session, ahead of the phase that opens its tenure, two readers an open. A reader waits until the daemon has
written once more, about a second where the files stand and no writer shows, and ends that wait at the
command's limit; a draw behind the limit cuts the run as limit. Each open of RECORD states under
clock_wait_us the wait of the reader whose attach stands, in microseconds on CLOCK_MONOTONIC around its opening
and first read, and null under scripted. A shipped start pays that wait inside its restart: read a restart's
row with that figure beside it.
RECORD states under clock the word scripted, or, under the shipped provider, segment where the volume's clock
report behind every phase states the provider's last reading trusted and counts no publication without a
portable deadline, and segment-untrusted where one phase's report does not, where an open refused its warm
load for its clock, or where the run closed no phase.
clock_cause is null beside scripted and segment, and beside segment-untrusted the first such cause: unread, the
reader's cause, absent and the cause of the count, or warm load and that load's clock reason.
Under the shipped provider a run of the class candidate, baseline or noise reads the provider once ahead of
its first command to the device. A reading that is not trusted, or a provider that does not open, ends the
command there with exit 2, the variable's name and the reader's cause, and nothing is laid.
A run of the class candidate, baseline or noise whose RECORD reads segment-untrusted starts no judge: it ends
with exit 1 and no MEASURE line, and where it ran to its end it states the cause under judge, since the runs
of those classes give a sealed row its values and a MEASURE line states no clock. Such a run takes a trusted
provider or KESTRIKE_CELL_CLOCK=scripted.
A run of the class characterization is judged under either reading.
A run that reads segment-untrusted serves for tuning and gives no restart figure of a shipped owner. Where
the fills ran under an untrusted reading, each is stored with no portable deadline, the warm load of restart
omits each such entry, and the open falls back to a cold one with the code Installed, so first-recovered-hit
reads the whole restart span; where the restart's reader alone is untrusted, the warm load is refused for its
clock and the open falls back the same way.
The provider reads trusted on a host whose bounded-clock daemon writes the segment: on AArch64 the daemon of
crates/kestrike/clock-daemon, installed as /usr/local/bin/kestrike-clockbound under the units
kestrike-clock.service and kestrike-clock-record.service, with /dev/vmclock0 and chrony's maxclockerror 50; on
x86-64 the vendor's clockbound daemon. kestrike-inspect clock-probe with the reader's arguments (--scale
utc-smeared --read-attempts 4 --bracket-limit-ns 1000000 --max-uncertainty-ns 10000000 --wait-ms 30000) shows
that it stands: it prints a reading of trust=trusted and exits 0, on AArch64 with writer=admitted.
Each open of RECORD states under label the label that the open stood under: shared where the tenure holds the
shared reach's session alone, else committed or pending by the enrolled record's label, or unlabeled; a
refused open states null.
Optional: KESTRIKE_CELL_FILLS_IN_FLIGHT, the fills that a run holds in flight: the word plan, or a whole
number of digits alone, 1 to 1024. plan is the PUTs that the host's plan admits for the workload's kind, read
from the plan with no rate stated; a run of the kind ebs, whose plan admits its PUTs by the volume's rates,
names its count by number. Unset, a run of the class characterization
that attaches the shape of the host's plan for its kind holds the lesser of rates.concurrency and the PUTs
that plan admits in load and refill, the two phases whose rows are fills alone. Every other run holds
rates.concurrency there where the variable is unset: a run that names a
shape record, a workload of a kind the product plans no shape for, and a run of the class candidate,
baseline or noise, since the runs of those classes give a sealed row its values and a sealed row is read
from fills at the file's count. With this variable and KESTRIKE_CELL_GETS_IN_FLIGHT both unset, steady,
saturation and restart hold rates.concurrency requests in flight, of either kind. With either set, the run
holds its gets and its fills in flight apart in every phase, as the next variable states. Each tenure's
storage holds a fill record for each of those fills, and leases and object rights for
the larger of that count and the gets in flight, which are rates.concurrency where no count of gets is
stated. A run that holds more fills than its write buffers less
one is refused at the input check as ReceiveBuffersBelowFills. The
input check refuses a set variable beside the class
candidate, baseline or noise; beside a workload whose kind the product selects no shape for and that names
no shape record; the word plan beside a named shape record; above the PUTs of the host's plan, where the run
attaches that plan's shape; where the
count times the largest record of a class is above 2^30 bytes, the owner's staged bound; and where the
storage sized for the count is above the tenure's engine budget. The last two are checked again on the plan
sized from the tape, behind the bind with exit 1.
RECORD states the count under fills_in_flight.
Optional: KESTRIKE_CELL_GETS_IN_FLIGHT, the gets that a run holds in flight, in the form of the variable
above: plan is the GETs that the host's plan admits for the workload's kind. With either variable set the run
holds two bounds in every phase whose loop serves requests, load, steady, saturation, restart and refill: at
most the gets' count of gets and at most the fills' count of every other request in flight, an invalidation
with the fills. The unset one of the two reads what it reads above: the fills the count of load and refill,
the gets rates.concurrency. A request that ends at its start, as a get that misses, takes no place.
In a paced phase, steady and restart, a due request whose kind is full waits in its kind's order, and a due
request of the other kind starts where that kind has a place; a fill that a miss asks for waits in the fills'
order. A request's latency counts from the instant the tape gives, its wait for a place included. A request
that still waits at the end of the restart's span counts as unstarted there.
In a closed phase, load, saturation and refill, the tape's order rules: the tape's next request starts when a
place of its kind is free, and no request behind it starts ahead of it. The started requests are a prefix of
the tape, so a mix keeps the tape's share of each kind. Where one kind is full and the other is not, a next
request of the full kind holds the requests behind it, and the other kind's free places stand idle until it
starts. So in a closed mix of 95 hits to 5 fills at 8 gets and 32 fills the hits are the full kind, the fills
in flight stay near one, and the mix runs at the hits' rate over their share. The fills' bound is reached in
a paced phase and in a closed phase of fills alone.
Each tenure's storage follows the two counts: a fill record for each fill in flight and write buffers of one
more than the fills, as above; read operations for the gets; lease credits of twice the larger count and 16,
and object rights of one more than the larger count. A get in flight holds one lease credit and a fill two,
so the input check refuses two counts whose gets and twice whose fills pass those credits together. It
refuses a count of gets above the read_ops of the run's shape, each by the name of a set variable, and it
refuses a set variable beside the class candidate, baseline or noise and beside a workload whose kind the
product selects no shape for and that names no shape record.
RECORD states under bounds the gets and the fills, and under in_flight, for each phase whose loop ran to its
end, for gets and for fills: most, the most in flight at once; waited, the requests that started behind a
reading at which the loop found them startable but for a place of their kind; and wait_p99_us, the 99th
percentile of their waits from that reading to their start, read from counts in steps of an eighth, so it
states a value at or above the percentile and less than an eighth above it, and null where none waited. A run
with both variables unset states neither member.
A raw arm that stands beside such a run holds the same two bounds: at most the gets' count of reads and at
most the fills' count of writes in flight, each kind in its own order in a paced job, and the next request by
the file's order in a closed job of a mix.
Optional: KESTRIKE_CELL_JOURNAL, the journal of each tenure: closed, which is also what an unset variable
reads, or plan. Another word, an empty one included, is refused at the input check, and plan is refused beside
KESTRIKE_CELL_CLOCK=scripted, since under the scripted clock no block ages and the recovery share never refills.
Under closed the measured owner acknowledges a fill with no suffix log open. A shipped owner writes a block of
its journal for its fills, so no fill figure and no mixed figure of a closed run is a shipped owner's.
Under plan the volume's layout holds the plan's four checkpoint slots and its journal region, four blocks a key
between 256 and the most of the workload's kind, 65536 on nvme and 16384 on ebs and hdd, and rounded up to the
root's unit, which gives 259 to 65539 blocks, and the volume's
recovery I/O share is the plan's. A record holds at most 253952 bytes,
one extent, since a warm load installs no object of more. A
workload's durations.restart_span_s is at least twice the time that the plan's share takes to read a checkpoint
of the population, 41 objects a unit of 4096 bytes, rounded up to a second. Each cold tenure opens its journal
behind its open and ahead of its first request: one capture pass over its membership, its checkpoint published
to a store in memory, and the product's opening of the suffix under the plan's bounds. In the refill the
opening stands inside the timed span. A fill is acknowledged once the journal admitted its record. An
invalidation is acknowledged once the store committed the write of its coverage page, the point at which a
shipped owner names an INVALIDATED: its latency holds that store call, and a later open omits each version
that the pages cover, whether or not the removal's block was written. Behind each
settle the owner runs the product's store step, which certifies the written blocks and extends the reserved
end, and then one step of a capture pass that runs beside the requests, one pass at a time: the slots of a
turn of the walk under the kind (410 on nvme, 41 on ebs and hdd), the encode on a recovery helper, one command of as
many checkpoint units as a maintenance buffer holds, its read-back, the proof, or the publication to the store. A pass begins where the store step names a
publication due; where the owner's own rule for a pass ahead of the log's capacity and bound answers so while a
second slot is free, fed with the blocks that entered the log over windows of 50 ms and with the time of the
tenure's last pass; or at the capture policy's time ceiling over a log that changed. It stages into a free slot
of the tenure's set, never into the one that the store's record names, at the pace of the device's kind and
under the recovery share, and at the kind's faster pace while the log has no more blocks left than such a pass
lets in. A pass that fails behind a unit write leaves its slot quarantined, and the tenure serves on. On a kind
of device that one host alone reaches, nvme and hdd, the journal is a ring: a publication frees the blocks below
its cut. On ebs a tenure writes each block of the region once.
A fill that the journal refuses is counted by its cause, read from the log on the same turn: queue,
certificate, capacity, or full where the journal's region is spent. A capacity that a pass can free counts as
capacity, and the fill waits for that pass. In the load and the refill a refused fill is offered again at each
later turn, and an offer that the owner's start refuses stays pending; in the other phases it is a refused row.
Under plan a fill of the refill that ends other than acknowledged ends the run with a cut that names its key,
as in the load, and a cut that finds a refused fill pending names that key behind its own word. An invalidation
that the owner admits ends its key's refused fill as an error. A
full journal that no pass can free ends the run with the cut journal-full and the word region, capacity or room.
The room is the word where the log refuses below every other bound and the product's own reading says that the
tenure's handoff is due. A phase's counts end at its last acknowledgment. Behind it the owner writes the journal's
remaining blocks out and ends a pass in flight, and RECORD states that drain apart, so a rate over the phase's
span takes the phase's blocks alone. The clean stop writes the journal's blocks and publishes a last checkpoint; a stop whose last
pass publishes none ends the run with the cut journal-stop and the pass's outcome. The restart loads the
checkpoint that the store's record names, replays the blocks above its cut and opens its journal again. A
restart whose warm load is refused opens cold and opens a new journal: RECORD's opens state it, and the merge
takes such a unit under the class characterization alone.
RECORD states under recovery_share the recovery I/O share that each tenure's storage stood under, as bytes,
interval and owners, and a run in which no tenure opened states none. With no shape record and the shipped
clock provider it is the share of the host's plan
for the workload's kind, against which checkpoint writes are charged as the product's are. Under the
scripted clock, whose polls read tick 0, and beside a shape record it is the fixture's share of 1099511627776
bytes a tick, which never binds. Under an open journal it is the share of the journal's plan, beside a shape
record too, and journal_opening states the same bytes and interval.
RECORD states under journal the word closed or open. Beside open it states store, the word memory, since a
slower store lowers a journal's pace; under journal_opening the region's blocks, the recovery share's bytes
and interval, the pass's pace in nanoseconds a unit and its run in units a command, of the run's last opening;
and under journal_phases, for each phase of a tenure that held a journal, the blocks written, the records of
acknowledged operations, the publications, the passes, the time of the passes that ended beside the requests in nanoseconds, the bytes that
passes wrote and read back, the quarantined slots, the store steps with their time on the owner's thread in
nanoseconds, which holds the steps of the pass, the coverage page commits, the refusals by cause, and the bytes
of the fills that reserved storage (fill_bytes_staged) beside the bytes of those it acknowledged
(fill_bytes_acknowledged), each fill by its metadata and body, where a samples row counts the body alone. A
fill that the journal refuses has reserved and written its bytes, each later offer of it that reserves storage
counts again, and a fill whose payload write fails has reserved its bytes too, so the first figure passes the
second by those fills, and a share of the raw drive is formed from the second. Each phase states its drain
apart: under drain the word whole, partial where a cut ended the drain or none where a cut ended the phase
ahead of it; under drain_us the drain's time on the run's clock, null unless whole; and under the names that
begin drain_ the blocks it wrote, the store steps it ran with their time, and the publications, the passes, the
quarantined slots, the pass time and the pass bytes of a pass that ended in it. A phase whose drain reads other
than whole holds partial counts. The records of a phase over its blocks are the records a block of 4096 bytes carried; in a phase of
fills alone those are the fills a block.
Optional: KESTRIKE_CELL_BODIES, the form in which a fill's body reaches the owner: whole or fragments, and whole
where the variable is unset. Another word, an empty one included, is refused at the input check. RECORD states
the word under bodies. Under whole a fill hands the storage its body when it starts, as the lines above state.
Under fragments the body stands ready in the fragments the storage lends: the first holds the payload bytes of
the record's first chunk of 8192 bytes, behind the record's header, each later one 8192 bytes, and the last the
rest. The command lays the fragments once, at the first phase's begin, in buffers of 16384 bytes of the
volume's arena, its packet-receive pool, which holds the run of the pool and the buffers named below and no
other buffer. A fragment lies at byte 4096 of its buffer, with the crc32c of its bytes in the four bytes ahead
of that byte. A first fragment lies behind its record's header bytes from byte 4096, in a buffer of its own
class, one of 1024 that the key draws; a last fragment shorter than 8192 bytes lies in such a buffer as well.
For a run of 2048 MiB and four classes these are 270,366 buffers, 2,113 pages of 2 MiB, beside the pools the
shape states. RECORD states the buffer's length, the arena's bytes, where the arena lies (lies) and the
fragment's byte (fragment_at).
A fill begins at the instant at which the load offers the whole object with every fragment of it ready in
memory: its row starts at the loop's reading ahead of that offer, and the fill begins in the storage at that
offer, as a PUT stands in the storage ahead of its DATA frames. A turn of this run has the order of the
owner's turn: the poll, which takes the drive's ends; the publish of each fill whose writes the drive has
acknowledged and whose every fragment is counted, with one look for arrived fragments behind each publish, up
to three a turn; the arrival of the fragments that are ready, at most as many as the host's plan receives
datagrams (turn_fragments), each handed to the checker as a job; the verdicts the checker has ready, each
counted on its fill, and the publish of the fills they complete; the hits' answers; and the offer of each
fill's arrived fragments to the storage, with their commands. The poll of this command takes the ends of
writes and of reads in one call, where the owner takes them in two.
The checker is the product's own (net::body_check). It verifies a fragment's frame, a PUT DATA header that
the command sealed at the laying under a key of its own, and the fragment's bytes: the keyed hash of the body,
the tag's compare, and the body's crc32c against the header's. RECORD states that as check, the words tag and
crc32c. Where the host's plan asks a thread for the body checks, as the plan of nvme does, the checker runs on
a thread of its own, bound to the highest processor of the owner's recovery set beside its lowest, which
RECORD states as checker_cpu; where the plan asks none, or the set holds one processor, each check runs on
the owner's thread when its verdict is taken. The owner checks at once a job that the checker's queue, of the
plan's length, refuses.
The owner offers a fill's arrived fragments in their order by the storage's lend_offer, the first alone and
the later ones in runs of up to 32, each with the checksum its frame states and with no wait for a verdict.
The storage sends a fill's commands ahead of its checks where the volume says so (Volume::sends_ahead): a
cold tenure of this command names no checkpoint and no suffix of another tenure and sends ahead, and the
fills of a warm tenure wait for their checks, which RECORD counts as waited. The header's command goes once
every fragment is counted, and the fill is published behind its end. A verdict that fails ends its fill
mismatched: the storage sends no header of that fill, its key stays a miss, and the run is cut.
The owner holds each piece as the product's owner does, which RECORD states as edged, for the first and the
last fragment: both by an edged hold. From an edged hold the storage reads a first and a last fragment in
place, with the record's header written ahead of the first and zeros behind the last; from a plain hold it
copies a first fragment and a last one that ends inside a unit. The owner offers a first fragment within the
bytes a turn of the host's plan copies (turn_copy_bytes), as the product's owner charges it. The storage reads
the whole chunks between in place from either hold, and copies the one fragment of a record of one chunk and
a first or a last fragment whose buffer another fill in flight holds. A fill that lends nothing, as an object of several extents does, takes its counted fragments by the
storage's copy, within the turn's copy bytes. A fill is acknowledged as a whole body's fill is. No fill of
such a run hands the storage a body in one piece.
RECORD states under bodies, beside the word: begins, the words at the offer, every fragment ready, stated only
where no fill's first fragment arrived at a reading below its start, and null otherwise; arrival, the words in
the turn; pace_us and gap_ns, both 0; the turn's two bounds; check, edged and checker_cpu. RECORD states under
fragments, for each phase whose loop ran: bodies, the fills whose every fragment passed; checked, the verdicts
taken; mismatched, the verdicts that failed; ahead, the fills whose first fragment arrived below their start,
which reads 0; checks_us and checks_us_max, the sum and the longest of the times from a fill's start to the
turn of its last verdict, which the fill's latency holds; lists, the write commands that went to the drive as
a list; copied, the bodies of which the drive refused a list, which the storage then copies, or whose fill
lends nothing; unlisted, the other bodies that went in no list; by_checker and by_owner, the checks the
checker's thread and the owner's took; waited; first_lent, first_copied, last_lent and last_copied, the
lending fills whose first and whose last fragment the storage read in place or copied; and turns and
checker_turns, the owner's turns of the phase and those of them that found a job with the checker's thread
when they asked for its verdicts. The checker's thread spins while it waits, so its processor time states no
share of work; the two counts give the share of the owner's turns at which it held work.
KESTRIKE_CELL_ARRIVAL_US, a whole number from 0 to 1000000 and 0 where unset, paces the fragments for a
diagnostic run. Above 0, a fill's first fragment lands one gap behind its offer and each later one a gap behind
the one before it, the gap being the stated microseconds over the fragment count of the workload's longest
record; a turn checks the fragments that landed by its reading; the row starts at the microsecond the last
fragment landed in; and RECORD states begins as when the last fragment landed and arrival as paced, a
diagnostic. The variable is refused beside whole bodies.
The run leaves out the network card, the ring of a PUT's packets, the answers, and the owner's own pass over
a frame's header: its parse, its header tag and its session.
fragments is refused at the input check beside the whole compare, whose bodies no pool holds, beside a class
other than characterization, and beside a workload of a kind the host plans no turn for.
The composed measure reads KESTRIKE_CELL_BODIES and KESTRIKE_CELL_ARRIVAL_US as this text states them, in
each of its phases; the measure of io2 takes whole
bodies. The composed measure reads KESTRIKE_CELL_FILLS_IN_FLIGHT and KESTRIKE_CELL_GETS_IN_FLIGHT as its own
usage text states them; the measure of io2 reads neither and holds rates.concurrency requests in flight. The
composed measure reads KESTRIKE_CELL_SHAPE,
KESTRIKE_CELL_CLOCK, KESTRIKE_CELL_JOURNAL, KESTRIKE_CELL_COMPARE and KESTRIKE_CELL_ENDS as this text states
them. The measure of io2 reads none of the last four: it keeps the journal closed, compares whole, draws each
body ahead of its fill, runs five phases, attaches the cases' clock and keeps the harness's bounds where
KESTRIKE_CELL_SHAPE is unset.
Ahead of each phase the run gives the store of its samples room for the phase's rows: one fill of each of
the tape's load rows for load and refill, a get and a fill for each row of the span of steady and of restart,
and 524288 rows for each second of the saturation, which runs to a cutoff and has no count of the tape's. A
phase whose rows pass its room grows the store inside its span, which copies every staged row on the owner's
thread while the owner stands still. RECORD then states the phase with the count of its growths under
samples_grown, and states no such member for a run whose phases stayed inside their rooms. The composed
measure gives the same rooms.
RECORD states under serving what the owner's serving authority did on a volume of shared reach, the kind ebs.
The measure command's owner serves there under the soak's bounded tenancy: 2 registrants, 2 reservation commands,
a deadline of 1000000 us for a Report and for a Register or an Acquire, a window of 10000000 us, a Report period
of 100000 us, one retry and a clock error of 0. Its serving clock is CLOCK_BOOTTIME in microseconds, apart from
the volume's clock above, and the member states it as clock boottime beside period_us and deadline_us.
Behind its attach gate the owner sends a Report each period, counted from the last Report's submit, and each
Report waits in the volume's queue with the run's reads and writes. reports holds the volume's own counts,
summed over the run's opens, of the Reports sent, ended and given up; a Report ends where its answer comes
inside its deadline, an error status included, and is given up where its deadline passes with no answer.
answer_us holds the 99th percentile
and the longest of the times from a certified Report's submit to the turn that first read the window it opened,
each long by one turn at most, so a stall of the volume that a Report met shows in max; both are null where no
Report was certified. start_gap_us_max is the longest time between two such submits of one open, in which a
Report that waited ahead of its submit shows.
Each turn of the rig looks once at the serving window. A window that is closed or whose end the turn's reading
has reached cuts the run with read-step window-closed in a timed phase and refuses an open with window-closed; a
withdrawn owner reads read-step serving-withdrawn and serving-withdrawn in the same two places. Such a run
prints no MEASURE line, since refusals behind a closed window are no limit of the device. A Report past its
deadline ends nothing while the window stands: the owner asks again each period and serves to the end of the
window its last certified Report opened, counted from that Report's submit. A Report with an error status or
with bytes that do not parse closes the window at once, a reading of the clock below an earlier one closes it,
and a suspension the clock finds, another holder, no holder or a conflict status withdraws the owner. A fill
of the load that the ended window refuses ahead of that turn's look cuts the run by the fill's own line.
Two things stay unlike the shipped owner: the pair that holds the registration is the fixture's, and no Report
is compared with the volume's record in a store. A record of the kind ebs that holds no serving is one of an
owner whose serving clock stands at 0 under a window with no end, which sends the three commands of its attach
gate and no Report behind them: a run of the start form, the composed measure and the measure of io2. The kinds
nvme and hdd send no Report, renew their window by reads of their shard record, and hold no serving.
The record that the merge writes for a run's units is the exception: it holds no serving whichever owner its
units ran, and each unit's own record shows which.
Behind its last phase, while its environment stands, the owner's thread compares 67108864 pattern bytes that it
made first, in pieces of the shape's buffer_bytes, between two readings of the clock; the compare's pattern is
set up ahead of the first of them. It makes those bytes only
where a reading ahead of them leaves 2 s or more of the command's limit. RECORD states under
generator pattern_bytes, pattern_us, hit_bytes (the bytes of the saturation's gets that hit, each hit's body),
compared_bytes (the bytes the read path compares for those hits, each hit's metadata and body), span_us (the
saturation's end_us less its begin_us) and share_ppm, the floor of
compared_bytes * pattern_us * 1000000 / (pattern_bytes * span_us); generator is null where the saturation did
not close, its span is 0, the saturation states no compared bytes (a hit whose size is not known, or a flush
inside the saturation that could not keep its hits' keys), the reading ahead of the pattern's bytes failed or left less than 2 s of the limit,
the pattern's bytes were not made, a reading of the compare failed or stands at or past the limit, the second
reading is not above
the first, the compare found other bytes, the hit bytes reach the largest 64-bit
count, or the compared bytes or the share pass it. The probe's form of generator is an object of exactly those
six members, each an integer from 0 to 18446744073709551615. A run whose phases ran with no cut and whose
generator is null or of any other form ends with exit 1 and the cut generator, with no judge and no MEASURE
line, so a record of exit 0 holds a generator of the probe's form.
The timed loop of each phase counts its turns. A turn runs from the loop's clock reading ahead of one poll of
the rig to its reading ahead of the next, or to the loop's last reading. A turn is busy where its poll hands
the loop a read event, a verified chunk or a read's end, and idle otherwise. A turn of the load is also busy
where, between its poll and the end of its settle, a payload write or a metadata command was submitted or
ended, by the volume's own counters, a fill took bytes, or an operation ended; a turn that only retries a
submit the volume refused is idle. A busy turn holds that poll, the
settle behind it with the compare of each chunk, and the starts that follow; the last busy turn of a phase
ends at the loop's last reading, which can stand ahead of that turn's settle. The count takes the loop's own
readings, the one ahead of each poll and the loop's last, and makes no reading of its own. Beside exit 0 the
command prints one line BUSY, behind
the MEASURE lines and ahead of RECORD, with a JSON object of the saturation's loop: phase, busy_ns (the summed
length of the busy turns, whole microseconds stated in nanoseconds), busy_turns, idle_turns, hits (the gets
that read hit), span_us (the saturation's end_us less its begin_us), and cpu_ns and owner_cpu_ns, the
processor time of the process (CLOCK_PROCESS_CPUTIME_ID) and of the owner's thread (CLOCK_THREAD_CPUTIME_ID)
from the loop's entry to its return. Behind BUSY it prints one line FILL-BUSY with the same members of the
load's loop, with fills (the fills that ended acknowledged) in the place of hits, and with made_ns: the part of
busy_ns between the loop's two readings around the preparation of each fill, in which the harness makes the
fill's pattern bytes under the whole compare and none under edges. The load's first fills are prepared ahead of
its first turn, and their preparation is in neither figure. busy_ns less made_ns, over fills, is the owner
thread's busy time an acknowledged fill.
busy_ns or made_ns is null where the count in nanoseconds passes the largest 64-bit
count, and cpu_ns or owner_cpu_ns is null where a reading of its clock failed or fell. cell-record holds no
member of either line.
Optional: KESTRIKE_ALLOW_NO_IOMMU=1 on a host with no guest IOMMU. There a run starts its environment only
where every hugepage of the host stands in a reserved pool: it refuses, with a reason that starts with
hugepages, an overcommit setting (/proc/sys/vm/nr_overcommit_hugepages), or a size's nr_overcommit_hugepages
or surplus_hugepages (under /sys/kernel/mm/hugepages), that reads above 0 or as no count. There it also
refuses, ahead of its environment and with a reason that starts with registration: Frames:, a host whose
kernel can move a huge page by itself: a host with no IOMMU needs cma=0 with no numa_cma= on its kernel's
command line and vm.enable_soft_offline=0, and the reason names what stood and the act. A run the
controller ends at its limit there is a killed owner, and it leaves the stop mark of this boot: reboot the
host before the next bind. A run whose RECORD holds `unstopped` ended with a driver's stop unproven, an arena
registration that failed with its error retained or a registration's undo that failed, or found the stop mark
of such a run of this boot, and the device is still bound: reboot the host before the next bind. Under that
mark every release of the boot is refused, and every run of the boot is refused at its admission, ahead of
any tenure, by the mark's standing line. Behind its admission a tenure reads the mark once more, ahead of its
environment, and that read removes a mark of this boot only behind a proof that the volume's controller is
quiet while it cannot write memory; a run meets it only where the mark appears behind its admission. Under
the owner lock and the lock of the controller's address the tenure holds the PCI pair of the function at the
recorded address to the record's pair, reads the hugepage
counts above, opens the function by its config file, refuses a function that has a function-level reset,
opens the function's device file through its group, at which the kernel clears bus mastering, reads the
command register and the controller's capabilities, configuration and status, and where the enable bit reads
set waits for ready, writes the bit clear and reads the status until ready reads clear; it reads the
configuration and the status again as a proven disable with bus mastering still clear and no request of the function pending, and closes every
descriptor. Each of its two
waits is at most 1000 reads 10 ms apart, and fewer where the controller's own timeout is shorter. That proof
alone removes the mark, by its bytes, and the environment starts behind it: no variable, option or word
removes a mark of this boot. Where a step is refused the tenure ends with the mark kept, nothing mapped and no
environment, and its reason names the step: reboot the host, by a platform reset and no kexec, before the
next bind. On a host with an IOMMU the device file's container is refused, so there that read refuses as
well. The proof covers what the controller writes from then on and undoes no write made before it: from a
kill to the close of the dead owner's device file the controller can still write the memory the owner held,
which an IOMMU alone closes, and the hugepage counts keep that memory in the pool that one later owner maps.
Where the stop mark cannot be written behind an unproven stop, the command does not end: it keeps the owner
lock and writes the mark again each second, and ending it there is a killed owner.
Where a driver's attach refuses with its controller still attached, the command does not end either: its
thread parks behind the attach's refusal, and ending it there is a killed owner.
The command installs the stop mark by a link of a file it wrote with no name and holds that file open. A file
that another writer puts at cell-unstopped stays: a tenure that finds one at its install is refused, a clean end
removes the mark only where the name still holds the file the command installed, and the write behind an
unproven stop takes a file that holds this boot's id as the mark and fails on any other. One file is excepted:
a stale mark, the well-formed id of another boot, is removed ahead of a tenure's install and ahead of the
write behind an unproven stop, whoever wrote it.
RECORD's cut names the step that ended a run early. The timed loop's cuts: limit, refill-cap, clock,
starts-refused, `<phase>: fill of key <key> <outcome>`, and replay-behind, where a replay reaches its cutoff
with a row unstarted that was due the slack or more before it; the slack is the smaller of one second and a
tenth of the phase's span. That cut's text names the phase, the cutoff, the count of such rows and the slack
in microseconds, and rows due inside the slack before the cutoff stay unissued with no cut. The plan's cuts,
ahead of the first zeroing: tape, shape, `staged: <fills> fills of <bytes> bytes pass <bound>`,
`class <index>: a body of 0 bytes` and `<span>: a span past the clock`, where <span> is saturation_s,
restart_span_s or refill_cap_s. The generator's cut, behind the last phase and ahead of the judge: generator,
where the phases ran with no cut and generator is null or of another form.
A get whose read ends while a command of it is still on the device is reported at the poll that finds the read
drained. RECORD counts such gets under gets_reported_from_draining for each of the five phases, as hit and
other; a phase with none reads 0 for both. A phase that ran to its end with such a hit is cut behind its closing
line as `<phase>: <count> of its hits reported from the draining state`: exit 1 and no MEASURE line. A get
that ended in error or mismatched that way counts under other and cuts nothing.
RECORD counts under payload_writes, for each of the five phases, the payload write commands the volume submitted
in the phase's timed loop and the segments they carried, as commands and members; a phase that did not run reads
0 for both.
RECORD states under drive_seconds, for each of the five phases, one list for each second of the phase's timed
loop, counted from the loop's reading ahead of its first poll of the driver. A second's list holds nine members:
the least count of write commands outstanding at the driver when a poll of the second began; the median time,
in microseconds, of the write commands whose end a poll of the second saw; the sum, in microseconds, of the
gaps between two polls that end in the second and are longer than half the phase's median of those times;
the bytes of the write commands that the driver ended whole; the payload write commands that the driver took
under 131072 bytes, those from there to under 258048 bytes, and those of 258048 bytes and more; the write
commands that begin below the payload, which are the journal's, a checkpoint's and the roots'; and the reads and
writes that begin elsewhere than where the command that the driver took before them ended. One write of the
journal between two adjoining payload commands counts once in the eighth member and twice in the ninth. The
ninth member is null on a drive whose reads carry no time. null stands for a member the second lacks. A phase
that did not run, or whose loop sent no write command, reads an empty list. measure-composed spells reads the
member.
Exit 0: every phase ran, generator is of the probe's form, the samples file was published, and the judge
exited 0 inside the limit with standard output the command takes, where none of the ends of exit 1 below stands.
Where no end of exit 1 stands, a judge that exits 0 and prints no MEASURE line ends the command with exit 0, no
MEASURE line and a RECORD whose measures is 0 and whose verdict is none.
The command runs the judge without its flag --gets. In that run a tools build that meets the condition under
KESTRIKE_CELL_TOOLS prints MEASURE lines alone, and the command takes no other line: a GETS line there ends the
command with exit 1. A tools build that takes --gets prints, in a run of `measure-judge samples --gets` over the
published samples file that exits 0, one GETS line for each phase behind its MEASURE lines: the phase's gets and
those of them that ended refused and error. A run of it that exits 1 gives no count, and it exits 1 for a file
with a phase left open or absent, for one in which a get ended mismatched and for one in which one measure
counts more than 2^25 rows, the judge's limit of rows of one measure. A GETS line counts every get row of its
phase, and its counts are held to no limit of rows.
A get ends mismatched in each of these states: its read handed off a chunk of other bytes than the pattern's,
a chunk of another key than the one asked, a chunk of another version, allocation, session or split than its
first chunk's, a chunk whose range does not start at the count of bytes handed off before it and end the
chunk's length further on, a chunk whose range ends past the metadata and body lengths that the chunk states,
or more bytes than its class holds, whether the read then completed or failed; its read handed off a chunk
and ended under another key, version, allocation, session or split than its first chunk's, or under none;
its read completed under another key than the one asked; it completed under another version than its get's;
it completed with another split of metadata and body than its class's; it completed with another count of
bytes than its class's. A read that did not complete, that handed off the pattern's bytes alone, each chunk
under the asked key, under its first chunk's version, allocation, session and split and at the range that
follows the bytes before it, no more than its class holds, or none, and that ended under its first chunk's
key, version, allocation, session and split where it handed off a chunk, ends
error. A samples file in which a get ended mismatched is one the judge refuses: it exits 1 and the command ends
with exit 1 and no MEASURE line.
Exit 1: the identity record stood linked and unsynced, or
linked with the entry at its name unread, or the claim's mark cell-identity.tmp, which stands beside the
identity from the claim's link until the claim's verdict removes it, held this command's line under a second
link (an earlier claim that ended unresolved or stopped before the mark's removal), stood as no regular file or
unread, or had an unproven removal behind a claimed verdict or by the admission (the cut identity-unsynced in
each; a refusal of the identity record comes first and exits 2), the tools binary is above 1 GiB or the kernel
refused its sealed copy, the bind
or the tape was refused, a phase was cut, generator is null or of another form behind uncut phases (the cut
generator), an open or the release was refused, a step of the teardown failed or left a driver or the environment
standing, the command's clock read at or past the limit, or its reading failed, at the reading behind the samples
file's publication step, which each run that reaches its record takes, or at the reading behind the judging step,
which a run takes where its samples file was published and none of the ends named ahead of it stands, the samples
file was not published, the tools binary's recheck behind the judge failed, in a build of the binding file's
head form the state directory's path did not name the locked directory at the judge (the start commit's build
makes no such check), the judge did not start, its wait failed, the capture or the read of its output failed,
it exited otherwise, or it printed output the command refuses (past 65536 bytes, not UTF-8, or a line it
refuses), or the record's publication failed (RECORD's unsynced names the first error's kind, WouldBlock where
the command held no lock to seal under); no MEASURE line. The record's publication and the output follow the last
reading of the clock: a limit that passes while the record syncs or the lines are printed is not read, and that
run ends with exit 0 where no other end of exit 1 stands. Exit 1 also where a line of
standard output was refused: the lines ahead of it stand and cell-record holds the run's outcome.
Exit 2: this text. A refusal ahead of the state directory's creation (a variable, an input, the directory's
place, root and the PID namespace, an ENI, the kind) has no effect. The creation makes each missing level of
KESTRIKE_CELL_STATE with mode 0700 and syncs the directories that hold them; where a level's creation or that
sync is refused, the levels made ahead of it stay. Behind the creation the command takes the state directory's
lifecycle lock, cell-lifecycle.lock, without waiting, and keeps it until its tenure holds the owner lock, or
until it has handed the device back where no tenure does. While a start, a fill, a check, a stop or another
measure command of the state directory holds that lock, the command exits 2 ahead of the owner lock and binds
nothing. A holder keeps the lock as a lock on the state directory's own descriptor, and each command reads that
directory for another holder's lock as it takes its own, so the lock has one holder whatever stands at the name
cell-lifecycle.lock: a file that is removed, moved aside or replaced under a holder gives no second holder. The
file at that name is locked only while a command takes the lock. The commands make it where it is absent, the
operator keeps it between the cell's passes that empty the state directory, and a file put in its place is
taken for it where it is a regular file.
A refusal behind the creation (the directory's rule, the lifecycle lock, the owner lock, the soak store's
rule for the state directory, the device, the device's size, the identity record) leaves that directory; a
refusal of the owner lock, of the store's rule, of the device, of its size or of the identity record leaves its
cell-lifecycle.lock, and a refusal of the store's rule, of the device, of its size or of the identity record
leaves its bind.lock too; the owner lock itself refuses a ramfs state directory, and the store's rule a tmpfs one.
Exit 2 also where, behind the admission, the command cannot open the admitted directory or an entry at
cell-identity, cell-identity.tmp, cell-record or cell-samples in it. By then it has bound nothing, its
cell-identity stands, and an earlier run's cell-record and cell-samples are removed where that removal did not
fail. A verdict identity-unsynced of that admission is dropped: the refusal names the unread directory alone.
A command killed between its release's restore and the removal of its mappings record leaves a record of this
boot over a controller on its kernel driver. Each later command of the boot refuses that device with exit 2
(`<name> is a live node beside the bound volume`, or `the recorded controller <address> is off vfio-pci beside
the bound volume` where the node has another name), until the cell's pass that empties the state directory,
or a reboot, ends it.
While cell-identity.tmp holds a command's line under a second link, at cell-identity or at the
cell-identity.<pid>.aside of an identity's removal that stopped, each later measure or start of that run, cycle,
size and device that reaches the mark is cut as identity-unsynced, until the cell's pass that empties the state
directory, or the operator on the rig at rest, removes the entry of the mark's device and inode number at one of
those two names and then the mark. A sync of the state directory goes between the two removals: without it a
loss of power can bring the entry back with no mark beside it. A cell-identity of another device or inode number
stays. Where a mappings record of this boot stands in the state directory, the operator removes the mark alone
and leaves cell-identity: a command that finds a bound volume and no identity record refuses the state directory
with exit 2. The next command that goes on to claim or admit removes a mark with one link.
Ahead of that removal, and where no mark stands, the command lists the state directory, at most 16384 entries,
and refuses it with exit 2 while an entry cell-identity.<pid>.aside stands that is another file than the mark:
an identity that a removal took from cell-identity and did not return. A listing that fails or holds more
entries refuses the same way. The mark and the entry stay until the cell's pass that empties the state
directory, or the operator on the rig at rest, removes that entry.";

pub(crate) const CLASSES: [&str; 4] = ["baseline", "noise", "characterization", "candidate"];
const MAX_LIMIT_S: u64 = 604_800;
pub(crate) const MAX_RECORD: u64 = 1024 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Inputs {
    pub(crate) run: String,
    pub(crate) cycle: u64,
    pub(crate) device: PathBuf,
    pub(crate) bytes: u64,
    pub(crate) state: PathBuf,
    pub(crate) limit_s: u64,
    pub(crate) wc_manifest: PathBuf,
    pub(crate) workload: PathBuf,
    pub(crate) seed: u64,
    pub(crate) commit: String,
    pub(crate) tools: PathBuf,
    pub(crate) top: PathBuf,
    pub(crate) class: String,
    pub(crate) targets: Option<PathBuf>,
    pub(crate) shape: Option<PathBuf>,
    pub(crate) step: Option<(i32, i32)>,
    pub(crate) hugepages: Option<u64>,
    pub(crate) admitted_serial: Option<String>,
    /// The operations and the bytes the volume is stated to complete in a second, which `KESTRIKE_CELL_VOLUME_IOPS` and `KESTRIKE_CELL_VOLUME_BYTES_PER_SEC` set together.
    pub(crate) volume_rates: Option<(u64, u64)>,
    /// The workload file ends with the member `composition`, whose tape `measure-composed tape` prints.
    pub(crate) composed: bool,
}

pub(crate) struct Reader<'v>(pub(crate) &'v dyn Fn(&str) -> Option<OsString>);

/// The words that stand beside `KESTRIKE_CELL_OWNER=product` alone, each behind `KESTRIKE_CELL_`: the rows of the usage's table of a run under `product`, with `LAID` and `PREPARES`, which no row of that table states. Where no owner is named, [`Reader::unowned`] refuses the first set one by its name, in this order, in both forms of the cell. The words of the product's own readers stand here as the words themselves, since the start tree compiles none of `cell/counted.rs`; that file holds its constants to them.
pub(crate) const BESIDE_PRODUCT: [&str; 24] = [
    "STORE_MS",
    "LISTING_MS",
    "SENDS",
    super::loads::Ask::VARIABLE,
    "PLAYS",
    "YOUNG_KEYS",
    "KEYS_ABOVE",
    "ENGINE_BYTES",
    "ANSWERS",
    "ZEROED",
    "SINCE_TRIM_BYTES",
    "BESIDE_RELEASE",
    "PEER",
    "WATCH",
    "LAID",
    "CHANGED_BYTE",
    "PREPARES",
    "TTL_S",
    "CAPACITY_BYTES",
    "ATTACHED_HOSTS",
    "OWNERS",
    "OWNERS_STATE",
    "OWNERS_SEATS",
    "OWNERS_RECORD",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Base {
    pub(crate) run: String,
    pub(crate) cycle: u64,
    pub(crate) device: PathBuf,
    pub(crate) bytes: u64,
    pub(crate) state: PathBuf,
    pub(crate) limit_s: u64,
    pub(crate) wc_manifest: PathBuf,
    /// The launch this command belongs to: `start` makes one for the owner it launches, and the owner reads it
    /// from its environment with [`Reader::launch`]. `None` for a command of no launch, which reads the records
    /// of any launch.
    pub(crate) launch: Option<Launch>,
}

/// A launch as `start` hands it to its owner. The owner writes `id` into its open and ready records, and `start`
/// admits those records under this `id` alone. `state` is the device and inode of the state directory `start`
/// holds, which the owner compares with the directory it opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Launch {
    pub(crate) id: String,
    pub(crate) state: (u64, u64),
}

impl Launch {
    /// An identifier is 32 lowercase hexadecimal digits.
    pub(crate) fn formed(id: &str) -> bool {
        let hex = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
        id.len() == 32 && id.bytes().all(hex)
    }

    /// The two variables `start` sets for its owner: `LAUNCH` with the identifier and `STATE_ID` with the state
    /// directory's device and inode as `<device>:<inode>`.
    pub(crate) fn passed(&self) -> [(String, String); 2] {
        let (device, inode) = self.state;
        [
            (Reader::name("LAUNCH"), self.id.clone()),
            (Reader::name("STATE_ID"), format!("{device}:{inode}")),
        ]
    }
}

/// `Placed` classifies a state path's overlap with the cell's device directory.
pub(crate) type Placed<'p> = &'p dyn Fn(&std::path::Path) -> Overlap;

pub(crate) fn placed(state: &std::path::Path) -> Overlap {
    super::owner::overlap(state, std::path::Path::new(super::device::DEVICE_DIR))
}

impl Reader<'_> {
    pub(crate) fn base(&self) -> Result<Base, String> {
        match self.base_by(&placed)? {
            (base, None) => Ok(base),
            (_, Some(kind)) => Err(format!("device-directory view {kind:?}")),
        }
    }

    /// When `base_by` succeeds with `Some(kind)` from `Overlap::DeviceUnread`, `stop_base` returns the `Base` and `base` returns `Err(format!("device-directory view {kind:?}"))`. Otherwise both methods return the same result.
    pub(crate) fn stop_base(&self) -> Result<Base, String> {
        self.stop_base_by(&placed)
    }

    /// `stop_base_by` accepts `Overlap::DeviceUnread(kind)` when the remaining validation succeeds.
    pub(crate) fn stop_base_by(&self, placed: Placed<'_>) -> Result<Base, String> {
        self.base_by(placed).map(|(base, _)| base)
    }

    /// On success, `base_by` pairs the `Base` with `Some(kind)` for `Overlap::DeviceUnread(kind)` and `None` otherwise. For `Overlap::StateUnread(InvalidInput)`, it continues validation if the state path contains `Component::ParentDir`.
    pub(crate) fn base_by(
        &self,
        placed: Placed<'_>,
    ) -> Result<(Base, Option<std::io::ErrorKind>), String> {
        let (run, cycle) = (self.run()?, self.number("CYCLE")?);
        let (device, bytes) = (self.device()?, self.bytes()?);
        let (state, unread) = self.state(placed)?;
        let (limit_s, wc_manifest) = (self.limit_s()?, self.path("WC_MANIFEST")?);
        let base = Base {
            run,
            cycle,
            device,
            bytes,
            state,
            limit_s,
            wc_manifest,
            launch: None,
        };
        Ok((base, unread))
    }

    /// `state` reads `KESTRIKE_CELL_STATE` as an absolute path. It pairs the path with `Some(kind)` for `Overlap::DeviceUnread(kind)` and with `None` for `Overlap::Apart`. For `Overlap::StateUnread(InvalidInput)` it returns the path with `None` when the path contains `Component::ParentDir`. It returns [`Self::misplaced`] for `Overlap::Overlapping` and for every other `Overlap::StateUnread`.
    pub(crate) fn state(
        &self,
        placed: Placed<'_>,
    ) -> Result<(PathBuf, Option<std::io::ErrorKind>), String> {
        let state = self.path("STATE")?;
        let stepped = (state.components()).any(|part| part == std::path::Component::ParentDir);
        match placed(&state) {
            Overlap::Apart => Ok((state, None)),
            Overlap::DeviceUnread(kind) => Ok((state, Some(kind))),
            Overlap::StateUnread(std::io::ErrorKind::InvalidInput) if stepped => Ok((state, None)),
            Overlap::Overlapping => Err(Self::misplaced(&state, None)),
            Overlap::StateUnread(kind) => Err(Self::misplaced(&state, Some(kind))),
        }
    }

    pub(crate) fn misplaced(state: &Path, unread: Option<std::io::ErrorKind>) -> String {
        let device = super::device::DEVICE_DIR;
        let rule = match unread {
            None => format!(
                "a directory apart from the device directory {device}: none at, inside or holding it"
            ),
            Some(kind) => format!("a path that resolves: the read gave {kind:?}"),
        };
        Self::refused("STATE", &state.display().to_string(), &rule)
    }

    pub(crate) fn socketed(state: &Path) -> Result<(), String> {
        let socket = state.join(super::channel::SOCKET);
        let fits = std::os::unix::net::SocketAddr::from_pathname(&socket).is_ok();
        let rule = format!(
            "a directory whose {} path fits a Unix socket address: that path is {} bytes, and an address takes at most {SOCKET_ROOM} bytes with no NUL byte",
            super::channel::SOCKET,
            socket.as_os_str().len()
        );
        Self::held("STATE", state.display(), &rule, fits)
    }

    /// `launch` reads the pair [`Launch::passed`] writes, and `None` where neither variable is set.
    ///
    /// # Errors
    ///
    /// `launch` requires exactly 32 lowercase hexadecimal digits in the identifier and returns [`Self::refused`] on a format error. A malformed `STATE_ID` refusal names `STATE_ID`; when only one variable in the pair is set, the refusal names the missing variable.
    pub(crate) fn launch(&self) -> Result<Option<Launch>, String> {
        let number = |text: &str| {
            let plain = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
            (plain.then(|| text.parse::<u64>().ok()).flatten())
                .filter(|number| number.to_string() == text)
        };
        let lone = |unset: &str, set: &str| {
            let (unset, set) = (Self::name(unset), Self::name(set));
            format!("{unset} is not set: a launch sets it beside {set}, which is set")
        };
        match (self.set("LAUNCH")?, self.set("STATE_ID")?) {
            (None, None) => Ok(None),
            (Some(id), Some(state)) => {
                let rule = "32 lowercase hexadecimal digits";
                Self::held("LAUNCH", &id, rule, Launch::formed(&id))?;
                let rule = "<device>:<inode>, two whole numbers of digits alone, each at most 18446744073709551615 with no leading zero";
                let numbers = (state.split_once(':'))
                    .and_then(|(device, inode)| Some((number(device)?, number(inode)?)));
                let state = numbers.ok_or_else(|| Self::refused("STATE_ID", &state, rule))?;
                Ok(Some(Launch { id, state }))
            }
            (None, Some(_)) => Err(lone("LAUNCH", "STATE_ID")),
            (Some(_), None) => Err(lone("STATE_ID", "LAUNCH")),
        }
    }

    pub(crate) fn name(short: &str) -> String {
        format!("KESTRIKE_CELL_{short}")
    }

    /// Judges the words of a run that names no owner, which turns the cell's own and reads no word of [`BESIDE_PRODUCT`]: a set one is refused whatever it holds.
    ///
    /// # Errors
    ///
    /// `unowned` names the first set word of the list: `<name>: a word beside KESTRIKE_CELL_OWNER=product alone`.
    pub(crate) fn unowned(&self) -> Result<(), String> {
        let set = |short: &&str| (self.0)(&Self::name(short)).is_some();
        let Some(short) = BESIDE_PRODUCT.iter().copied().find(set) else {
            return Ok(());
        };
        let (name, owner) = (Self::name(short), Self::name("OWNER"));
        Err(format!("{name}: a word beside {owner}=product alone"))
    }

    /// `refused` formats a refusal as `KESTRIKE_CELL_{short}: {shown(value)}: {rule}`.
    pub(crate) fn refused(short: &str, value: &str, rule: &str) -> String {
        format!("{}: {}: {rule}", Self::name(short), shown(value))
    }

    /// # Errors
    ///
    /// `set` returns [`Self::refused`] with the lossy decoding of a value that is not UTF-8. An absent variable is `Ok(None)`.
    pub(crate) fn set(&self, short: &str) -> Result<Option<String>, String> {
        let value = (self.0)(&Self::name(short)).map(OsString::into_string);
        (value.transpose())
            .map_err(|value| Self::refused(short, &value.to_string_lossy(), "a value in UTF-8"))
    }

    /// # Errors
    ///
    /// `text` propagates errors from [`Self::set`] and returns `Err("KESTRIKE_CELL_{short} is not set")` for an absent variable.
    pub(crate) fn text(&self, short: &str) -> Result<String, String> {
        (self.set(short)?).ok_or_else(|| format!("{} is not set", Self::name(short)))
    }

    pub(crate) fn number(&self, short: &str) -> Result<u64, String> {
        let text = self.text(short)?;
        let plain = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
        let number = plain.then(|| text.parse::<u64>().ok()).flatten();
        let rule = format!("a whole number of digits alone, at most {}", u64::MAX);
        number.ok_or_else(|| Self::refused(short, &text, &rule))
    }

    pub(crate) fn path(&self, short: &str) -> Result<PathBuf, String> {
        Self::absolute(short, self.text(short)?)
    }

    pub(crate) fn absolute(short: &str, text: String) -> Result<PathBuf, String> {
        Self::held(
            short,
            &text,
            "an absolute path",
            Path::new(&text).is_absolute(),
        )?;
        Ok(PathBuf::from(text))
    }

    pub(crate) fn held(
        short: &str,
        value: impl std::fmt::Display,
        rule: &str,
        holds: bool,
    ) -> Result<(), String> {
        holds
            .then_some(())
            .ok_or_else(|| Self::refused(short, &value.to_string(), rule))
    }

    pub(crate) fn run(&self) -> Result<String, String> {
        let run = self.text("RUN")?;
        let rule = "1 to 64 of A-Z a-z 0-9 . _ -";
        Self::held("RUN", &run, rule, super::ledger::named(&run))?;
        Ok(run)
    }

    pub(crate) fn device(&self) -> Result<PathBuf, String> {
        let node = self.text("DEVICE")?;
        let named = node.strip_prefix("/dev/").is_some_and(node_name);
        let rule = "/dev/<name> with a name of letters and digits";
        Self::held("DEVICE", &node, rule, named)?;
        Ok(PathBuf::from(node))
    }

    pub(crate) fn bytes(&self) -> Result<u64, String> {
        let bytes = self.number("BYTES")?;
        let whole = bytes > 0 && bytes.is_multiple_of(4096);
        Self::held("BYTES", bytes, "a multiple of 4096 above 0", whole)?;
        Ok(bytes)
    }

    pub(crate) fn limit_s(&self) -> Result<u64, String> {
        let limit_s = self.number("LIMIT_S")?;
        let rule = format!("1 to {MAX_LIMIT_S} seconds");
        let inside = (1..=MAX_LIMIT_S).contains(&limit_s);
        Self::held("LIMIT_S", limit_s, &rule, inside)?;
        Ok(limit_s)
    }
}

impl Inputs {
    pub(crate) fn base(&self) -> Base {
        Base {
            run: self.run.clone(),
            cycle: self.cycle,
            device: self.device.clone(),
            bytes: self.bytes,
            state: self.state.clone(),
            limit_s: self.limit_s,
            wc_manifest: self.wc_manifest.clone(),
            launch: None,
        }
    }

    pub(crate) fn read(var: &dyn Fn(&str) -> Option<OsString>) -> Result<Self, String> {
        let reader = Reader(var);
        let Base {
            run,
            cycle,
            device,
            bytes,
            state,
            limit_s,
            wc_manifest,
            launch: _,
        } = reader.base()?;
        let (workload, seed) = (reader.path("WORKLOAD")?, reader.number("SEED")?);
        let commit = reader.text("COMMIT")?;
        let hex = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
        let formed = commit.len() == 40 && commit.bytes().all(hex);
        Reader::held("COMMIT", &commit, "40 lowercase hexadecimal digits", formed)?;
        let (tools, top) = (reader.path("TOOLS")?, reader.path("TOP")?);
        let class = reader.text("CLASS")?;
        let rule = "baseline, noise, characterization or candidate";
        Reader::held("CLASS", &class, rule, CLASSES.contains(&class.as_str()))?;
        let targets = match (class == "candidate", reader.set("TARGETS")?) {
            (true, Some(targets)) => Some(Reader::absolute("TARGETS", targets)?),
            (false, None) => None,
            (true, None) => {
                let name = Reader::name("TARGETS");
                return Err(format!(
                    "{name} is not set: the class candidate takes a targets file"
                ));
            }
            (false, Some(targets)) => {
                let rule = format!(
                    "a targets file beside the class candidate alone, and {} reads {class}",
                    Reader::name("CLASS")
                );
                return Err(Reader::refused("TARGETS", &targets, &rule));
            }
        };
        let shape = reader.set("SHAPE")?;
        let shape = shape.map(|shape| Reader::absolute("SHAPE", shape));
        let shape = shape.transpose()?;
        let rule = "<go>,<ready>: two different descriptor numbers, each 3 to 2147483647 in digits alone with no leading zero";
        let step = reader.set("STEP")?;
        let step =
            step.map(|pair| descriptors(&pair).ok_or_else(|| Reader::refused("STEP", &pair, rule)));
        let step = step.transpose()?;
        let hugepages = reader.set("HUGEPAGES")?;
        let hugepages = hugepages.map(|count| {
            above_zero(&count).ok_or_else(|| Reader::refused("HUGEPAGES", &count, COUNT))
        });
        let hugepages = hugepages.transpose()?;
        let admitted_serial = reader.set("ADMITTED_SERIAL")?;
        if let Some(serial) = &admitted_serial {
            let rule = "1 to 20 printable ASCII characters with no space and no =";
            Reader::held("ADMITTED_SERIAL", serial, rule, serial_formed(serial))?;
        }
        let volume_rates = volume_rates(reader.0)?;
        Ok(Self {
            run,
            cycle,
            device,
            bytes,
            state,
            limit_s,
            wc_manifest,
            workload,
            seed,
            commit,
            tools,
            top,
            class,
            targets,
            shape,
            step,
            hugepages,
            admitted_serial,
            volume_rates,
            composed: false,
        })
    }
}

const COUNT: &str = "a whole number of digits alone, 1 to 18446744073709551615";

/// The operations and the bytes of a second that the words of a call state of its volume, `None` where neither is
/// set.
///
/// # Errors
///
/// A value that breaks its rule, one that is no UTF-8 as well, and one rate set without the other. Each names both
/// variables.
pub(crate) fn volume_rates(
    var: &dyn Fn(&str) -> Option<std::ffi::OsString>,
) -> Result<Option<(u64, u64)>, String> {
    let rate = |short: &str| {
        let refused =
            |rate: &str, rule: &str| Reader::refused(short, rate, &format!("{rule}: {RATES}"));
        let Some(rate) = var(&Reader::name(short)) else {
            return Ok(None);
        };
        let rate = rate.into_string();
        let rate = rate.map_err(|torn| refused(&torn.to_string_lossy(), "a value in UTF-8"))?;
        above_zero(&rate)
            .map(Some)
            .ok_or_else(|| refused(&rate, COUNT))
    };
    // The bound on the command table takes the lesser of the two rates, so one without the other would
    // bind a run by half of what the volume guarantees.
    match (rate("VOLUME_IOPS")?, rate("VOLUME_BYTES_PER_SEC")?) {
        (None, None) => Ok(None),
        (Some(operations), Some(bytes)) => Ok(Some((operations, bytes))),
        (Some(_), None) => Err(lone_rate("VOLUME_IOPS")),
        (None, Some(_)) => Err(lone_rate("VOLUME_BYTES_PER_SEC")),
    }
}

/// A refusal of either rate names both variables, behind the rule its value breaks.
const RATES: &str = "KESTRIKE_CELL_VOLUME_IOPS and KESTRIKE_CELL_VOLUME_BYTES_PER_SEC are the two rates a volume is provisioned for";

/// The refusal of one rate of the volume that is set without the other: it names both variables.
fn lone_rate(set: &str) -> String {
    let (operations, bytes) = (
        Reader::name("VOLUME_IOPS"),
        Reader::name("VOLUME_BYTES_PER_SEC"),
    );
    let set = Reader::name(set);
    format!(
        "{operations} and {bytes} are set together or not at all, and {set} alone is set: they are the two rates a volume is provisioned for"
    )
}

fn serial_formed(serial: &str) -> bool {
    let printable = |byte: u8| (b'!'..=b'~').contains(&byte) && byte != b'=';
    (1..=20).contains(&serial.len()) && serial.bytes().all(printable)
}

pub(crate) fn node_name(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

const SHOWN_BYTES: usize = 200;

/// A Linux Unix socket address holds a path of at most 107 bytes: `sun_path` is 108 bytes with its terminating NUL.
const SOCKET_ROOM: usize = 107;

/// `shown` escapes control characters in the longest UTF-8 prefix of `value` that fits in `SHOWN_BYTES` bytes. When truncation occurs, `shown` appends ` (the first {kept} of {total} bytes)` using the byte counts before escaping.
fn shown(value: &str) -> String {
    let kept = &value[..value.floor_char_boundary(SHOWN_BYTES)];
    let escaped = |character: char| match character.is_control() {
        true => character.escape_default().collect(),
        false => character.to_string(),
    };
    let mut shown: String = kept.chars().map(escaped).collect();
    if kept.len() < value.len() {
        shown += &format!(" (the first {} of {} bytes)", kept.len(), value.len());
    }
    shown
}

fn above_zero(count: &str) -> Option<u64> {
    let plain = !count.is_empty() && count.bytes().all(|byte| byte.is_ascii_digit());
    let count = plain.then(|| count.parse::<u64>().ok()).flatten();
    count.filter(|&count| count > 0)
}

fn descriptors(pair: &str) -> Option<(i32, i32)> {
    let number = |text: &str| {
        let plain = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
        let canonical = text == "0" || !text.starts_with('0');
        (plain && canonical)
            .then(|| text.parse::<i32>().ok())
            .flatten()
    };
    let (go, ready) = pair.split_once(',')?;
    let (go, ready) = (number(go)?, number(ready)?);
    (go >= 3 && ready >= 3 && go != ready).then_some((go, ready))
}

const CLASSES_MAX: usize = 64;
const POPULATION_MAX: u64 = 1 << 32;
pub(crate) const CONCURRENCY_MAX: u32 = 1024;
const RATE_MAX: u64 = 1_000_000;
const DURATION_MAX_S: u64 = 86_400;
pub(crate) const SEED_LIMIT: u64 = 1 << 24;
const SHARE_DIGITS_MAX: usize = 9;
const KIND_MAX_BYTES: usize = 32;
const WEIGHT_SUM_MAX: u64 = 1 << 32;
const VOLUME_GIB_LIMIT: u64 = 1 << 20;
const MEASURE_ROWS_MAX: u64 = 1 << 25;
const TAPE_ROW_BYTES: u64 = 64;
const TAPE_HEAD_BYTES: u64 = 4096;

#[derive(Debug)]
pub(crate) struct Workload {
    pub(crate) kind: String,
    pub(crate) seeds: Vec<u64>,
    object_bytes: Vec<u64>,
    metadata_bytes: Vec<u64>,
    weights: Vec<u64>,
    volume_gib: u64,
    population_objects: u64,
    concurrency: u32,
    requests_per_second: u64,
    /// Whether `rates.miss_share` holds a digit other than zero, so the tape's open section may read a new key.
    misses: bool,
    steady_s: u64,
    saturation_s: u64,
    restart_span_s: u64,
    refill_cap_s: u64,
}

fn integers(
    field: &Field<'_>,
    length: std::ops::RangeInclusive<usize>,
    low: u64,
    refusal: &str,
) -> Result<Vec<u64>, String> {
    let items = field.items()?;
    let values =
        (items.iter().map(|item| item.integer(low, u64::MAX))).collect::<Result<Vec<_>, _>>()?;
    match length.contains(&values.len()) {
        true => Ok(values),
        false => Err(field.refuse(refusal)),
    }
}

fn share(field: &Field<'_>) -> Result<bool, String> {
    let digits = match field.value() {
        Value::Integer(0) => Some(""),
        Value::Decimal(token) => token.strip_prefix("0."),
        _ => None,
    };
    let plain = |digits: &&str| {
        digits.len() <= SHARE_DIGITS_MAX && digits.bytes().all(|byte| byte.is_ascii_digit())
    };
    match digits.filter(plain) {
        Some(digits) => Ok(digits.bytes().any(|digit| digit != b'0')),
        None => Err(field.refuse("is not a decimal from 0 to below 1 in 0 to 9 digits")),
    }
}

fn room(shape: &Shape) -> Result<(u64, Vec<u64>), String> {
    let named = |error: String| format!("KESTRIKE_CELL_WORKLOAD: {error}");
    let (_, config, _) = shape.plan(false).map_err(named)?;
    let payload = config.geometry().payload_units();
    let offered = payload.saturating_sub(config.volume().reserve_units);
    let record = config.record();
    let charge = |class: &Class| {
        let geometry = ObjectGeometry::new(class.staged() as u64, &record);
        geometry.map(|geometry| geometry.total_units())
    };
    let charges = (shape.classes.iter().map(charge)).collect::<Option<Vec<_>>>();
    let charges = charges.ok_or("classes: a record past the object limit");
    Ok((offered, charges.map_err(|error| named(error.to_owned()))?))
}

impl Workload {
    pub(crate) fn parse(bytes: &[u8]) -> Result<Self, String> {
        let root = json::parse(bytes)?;
        let [kind, inputs, sizes, rates, durations, seeds] = Field::root(&root).members([
            "kind",
            "inputs",
            "sizes",
            "rates",
            "durations",
            "seeds",
        ])?;
        let named = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-';
        let kind_text = kind.text()?;
        if !(1..=KIND_MAX_BYTES).contains(&kind_text.len()) || !kind_text.bytes().all(named) {
            return Err(
                kind.refuse("is not 1 to 32 bytes of lower-case ASCII letters, digits and hyphens")
            );
        }
        let mut paths = HashSet::new();
        for item in inputs.items()? {
            let [path, digest] = item.members(["path", "sha256"])?;
            match path.text()? {
                "" => return Err(path.refuse("is empty")),
                text if !paths.insert(text) => return Err(path.refuse("repeats an earlier item")),
                _ => {}
            }
            let hex = |byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
            let sha256 = digest.text()?;
            if sha256.len() != 64 || !sha256.bytes().all(hex) {
                return Err(digest.refuse("is not 64 lowercase hexadecimal digits"));
            }
        }

        let [objects, metadata, weights, large, volume, population, keys] = sizes.members([
            "object_bytes",
            "metadata_bytes",
            "weights",
            "large_object_bytes",
            "volume_gib",
            "population_objects",
            "keys",
        ])?;
        let object_bytes = integers(
            &objects,
            1..=CLASSES_MAX,
            1,
            "is not 1 to 64 items, one per class",
        )?;
        let classes = object_bytes.len()..=object_bytes.len();
        let per_class = "differs in length from sizes.object_bytes";
        let metadata_bytes = integers(&metadata, classes.clone(), 0, per_class)?;
        let weights_read = integers(&weights, classes, 0, per_class)?;
        let sum: u128 = weights_read.iter().map(|&weight| u128::from(weight)).sum();
        if sum == 0 || sum > u128::from(WEIGHT_SUM_MAX) {
            return Err(weights.refuse("do not sum to a value from 1 to 4294967296"));
        }
        if !object_bytes.contains(&large.integer(1, u64::MAX)?) {
            return Err(large.refuse("is none of sizes.object_bytes"));
        }
        let volume_gib = volume.integer(1, VOLUME_GIB_LIMIT - 1)?;
        let population_objects = population.integer(1, POPULATION_MAX)?;
        if keys.text()? != "uniform" {
            return Err(keys.refuse("names a distribution other than uniform"));
        }

        let [concurrency, rate, miss_share, raw_flush] = rates.members([
            "concurrency",
            "requests_per_second",
            "miss_share",
            "raw_flush",
        ])?;
        let concurrency_read = concurrency.integer(1, u64::from(CONCURRENCY_MAX))?;
        let slots = u32::try_from(concurrency_read)
            .expect("`integer` returns a value of at most `CONCURRENCY_MAX`");
        let requests_per_second = rate.integer(1, RATE_MAX)?;
        let misses = share(&miss_share)?;
        raw_flush.boolean()?;

        let [steady, saturation, restart_span, refill_cap] =
            durations.members(["steady_s", "saturation_s", "restart_span_s", "refill_cap_s"])?;
        let steady_s = steady.integer(1, DURATION_MAX_S)?;
        let saturation_s = saturation.integer(1, DURATION_MAX_S)?;
        let restart_span_s = restart_span.integer(1, DURATION_MAX_S)?;
        let refill_cap_s = refill_cap.integer(1, DURATION_MAX_S)?;

        let mut read_seeds: Vec<u64> = Vec::new();
        let mut seen = HashSet::new();
        for item in seeds.items()? {
            let seed = item.integer(0, SEED_LIMIT - 1)?;
            if !seen.insert(seed) {
                return Err(item.refuse("repeats an earlier item"));
            }
            read_seeds.push(seed);
        }
        if read_seeds.is_empty() {
            return Err(seeds.refuse("is empty"));
        }

        let read = Self {
            kind: kind_text.to_owned(),
            seeds: read_seeds,
            object_bytes,
            metadata_bytes,
            weights: weights_read,
            volume_gib,
            population_objects,
            concurrency: slots,
            requests_per_second,
            misses,
            steady_s,
            saturation_s,
            restart_span_s,
            refill_cap_s,
        };
        read.bounded(&metadata)?;
        Ok(read)
    }

    fn bounded(&self, metadata: &Field<'_>) -> Result<(), String> {
        let records = || self.object_bytes.iter().zip(&self.metadata_bytes);
        let within = |(&body, &metadata): (&u64, &u64)| {
            (body.checked_add(metadata)).is_some_and(|record| record <= MAX_RECORD)
        };
        if !records().all(within) {
            return Err(metadata.refuse("with its class's object_bytes is above 1073741824"));
        }
        let rate = self.requests_per_second;
        let rows = [
            ("sizes.population_objects", self.population_objects),
            (
                "rates.requests_per_second * durations.steady_s",
                rate.saturating_mul(self.steady_s),
            ),
            (
                "rates.requests_per_second * durations.restart_span_s",
                rate.saturating_mul(self.restart_span_s),
            ),
        ];
        if let Some((name, rows)) = rows.iter().find(|(_, rows)| *rows > MEASURE_ROWS_MAX) {
            return Err(format!(
                "{name}: {rows} rows of one measure, above the judge's limit of {MEASURE_ROWS_MAX}"
            ));
        }
        let sized = |(&body, &metadata): (&u64, &u64)| {
            usize::try_from(body + metadata).expect("each record is at most `MAX_RECORD`")
        };
        let slots = self.concurrency as usize;
        match overstaged(slots, records().map(sized)) {
            Some(largest) => {
                let staged = slots as u128 * largest as u128;
                Err(format!(
                    "rates.concurrency: {slots} fills in flight of {largest} bytes stage {staged} bytes, above the owner's bound of {STAGED_LIMIT}"
                ))
            }
            None => Ok(()),
        }
    }

    fn open_rows(&self) -> u64 {
        (self.requests_per_second).saturating_mul(self.steady_s.max(self.restart_span_s))
    }

    pub(crate) fn tape_rows(&self) -> [u64; 3] {
        [
            self.population_objects,
            self.open_rows(),
            self.population_objects,
        ]
    }

    pub(crate) fn classes(&self) -> Vec<Class> {
        let sized = |bytes: u64| {
            usize::try_from(bytes).expect("`parse` bounds a class's record by `MAX_RECORD`")
        };
        (self.metadata_bytes.iter().zip(&self.object_bytes))
            .map(|(&metadata, &body)| Class {
                metadata: sized(metadata),
                body: sized(body),
            })
            .collect()
    }

    pub(crate) fn weights(&self) -> &[u64] {
        &self.weights
    }

    pub(crate) fn tape_bytes(&self) -> u64 {
        let rows = self
            .population_objects
            .saturating_mul(2)
            .saturating_add(self.open_rows());
        rows.saturating_mul(TAPE_ROW_BYTES)
            .saturating_add(TAPE_HEAD_BYTES)
    }

    pub(crate) fn held(&self, shape: &Shape) -> Result<(), String> {
        let (offered, charges) = room(shape)?;
        let weighed = charges.iter().zip(&self.weights);
        let least = (weighed.filter(|&(_, &weight)| weight > 0))
            .map(|(&charge, _)| charge)
            .min()
            .expect("`parse` admits weights whose sum is above zero");
        let need = u128::from(self.population_objects) * u128::from(least);
        match need > u128::from(offered) {
            true => Err(format!(
                "KESTRIKE_CELL_WORKLOAD: sizes.population_objects: its {} objects charge at least {need} units, {least} each in the smallest class with a weight, and a tenure's payload offers {offered}",
                self.population_objects
            )),
            false => Ok(()),
        }
    }

    pub(crate) fn volume_bytes(&self) -> u64 {
        self.volume_gib << 30
    }

    pub(crate) fn plan(&self, run: &str, bytes: u64, limit_us: u64) -> Plan {
        Plan {
            shape: Shape {
                bytes,
                keys: self.population_objects,
                classes: self.classes(),
                concurrency: self.concurrency,
                record: None,
                cpus: None,
            },
            run: run.to_owned(),
            population: self.population_objects,
            rate: self.requests_per_second,
            steady_s: self.steady_s,
            saturation_s: self.saturation_s,
            restart_span_s: self.restart_span_s,
            refill_cap_s: self.refill_cap_s,
            limit_us,
            samples_limit: super::samples::FILE_LIMIT,
            fills: None,
            full: false,
        }
    }

    /// `sized` budgets one key per population object. When `plan.full` is false, `sized` also budgets one key per new key in the tape's open section and returns an error if the combined charge exceeds the payload capacity.
    pub(crate) fn sized(&self, plan: &Plan, tape: &Tape) -> Result<Plan, String> {
        let population = self.population_objects;
        let classes = plan.shape.classes.len();
        let rows = self.open_rows();
        let counts = [tape.load(), tape.open()].map(|rows| rows.len() as u64);
        if counts != [population, rows] || tape.rate() != self.requests_per_second {
            return Err(format!(
                "the tape: sections of {counts:?} load and open rows at rate {}, and the workload gives {:?} at rate {}",
                tape.rate(),
                [population, rows],
                self.requests_per_second
            ));
        }
        let weighted = |class: usize| {
            class < classes && self.weights.get(class).is_some_and(|&weight| weight > 0)
        };
        let unweighted = |row: &Row| !weighted(row.request.class);
        if let Some(at) = tape.load().iter().position(unweighted) {
            return Err(format!(
                "the tape: load row {at} is not the fill of key {at} in a class with a weight"
            ));
        }
        let filled = |request: &Request| {
            let row = usize::try_from(request.key)
                .ok()
                .and_then(|at| tape.load().get(at));
            row.is_some_and(|row| row.request.class == request.class)
        };
        let mut keys = population;
        let mut fresh = vec![0u64; classes];
        for (at, row) in tape.open().iter().enumerate() {
            let new = row.request.key == keys;
            if new && self.misses && weighted(row.request.class) {
                keys = keys.saturating_add(1);
                fresh[row.request.class] += 1;
            } else if !filled(&row.request) {
                return Err(format!(
                    "the tape: open row {at} reads key {} in class {}, which is neither a filled key in its class nor the next new key under a miss share in a class with a weight",
                    row.request.key, row.request.class
                ));
            }
        }
        if let Some(at) = tape
            .saturation()
            .iter()
            .position(|row| !filled(&row.request))
        {
            return Err(format!(
                "the tape: saturation row {at} reads no filled key in its class"
            ));
        }
        let shape = Shape {
            keys: if plan.full { population } else { keys },
            ..plan.shape.clone()
        };
        let (offered, charges) = room(&shape)?;
        let charged = |row: &Row| u128::from(charges[row.request.class]);
        let load: u128 = tape.load().iter().map(charged).sum();
        let missed = fresh.iter().zip(&charges);
        let missed: u128 = missed
            .map(|(&keys, &charge)| u128::from(keys) * u128::from(charge))
            .sum();
        let need = load + missed;
        if need > u128::from(offered) && !plan.full {
            return Err(format!(
                "the tape: its load rows charge {load} units and the new keys of its open rows {missed}, and a tenure's payload offers {offered}"
            ));
        }
        Ok(Plan {
            shape,
            ..plan.clone()
        })
    }
}
