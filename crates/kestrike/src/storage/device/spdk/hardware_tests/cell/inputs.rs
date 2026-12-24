//! What `measure` is given: the `KESTRIKE_CELL_*` variables and the keys of the workload file this crate reads.

use std::collections::HashSet;
use std::ffi::OsString;
use std::path::PathBuf;

use super::json::{self, Field, Value};
use super::ops::{Class, Op, Request, STAGED_LIMIT, overstaged};
use super::owner::{Composition, Overlap, Shape};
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
Each tenure attaches with the bounds of the shape record KESTRIKE_CELL_SHAPE names. The default, where the
variable is unset, holds the harness's bounds: a command table of 8
over a requested SPDK queue depth of 10, 4 read commands, 1 metadata command, 2 reservation commands, a read-ahead
of 0 and buffers of 16384 bytes, whatever rates.concurrency reads, and read operations of the larger of
rates.concurrency and 2. RECORD states under io the bounds the run's last volume attach was tried with, also
where that attach was refused, and null where the run tried no volume attach; under shape it states the record
that was read: null for the default, else an object of the file's sha256 and its members, write_join among them
where it is nonzero. Two runs compare by those members; the digest names the file.
A recovery helper pool of the test build waits up to 60 seconds at each receive of a running job's terminal,
and one poll of the owner makes up to 34 such receives back to back, the tenure's adoption bound, where a
shipped build's receive returns at once: the warm load of restart reaps the device's completions once in each
poll of the owner, ahead of those receives, and the restart's figures hold for this composition.
The recovery helpers and the warm load's scoped workers are placed on the CPUs the invoking thread may use, less
the CPU it runs on at the input check, which the driver's environment pins the owner to; a scoped worker's
placement is best effort. A thread that may use that CPU alone is refused with recovery-cpus at the input check,
ahead of the state directory's creation, and RECORD states that CPU and the count of the others under cpus.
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
                             refused by the variable's name): mode 0700 under root-only ancestors,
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
Optional: KESTRIKE_CELL_SHAPE, the shape record, an absolute path in UTF-8 (a value that is not UTF-8 is refused
by its variable's name, for this and each other KESTRIKE_CELL variable): a regular file of at most 1 MiB,
its last name no symbolic link, that holds one JSON object
with exactly the members read_ops, read_commands, read_ahead, buffer_bytes, table_depth and metadata_commands,
and optionally write_join, each a whole number of digits inside its type (u32, u32, u8, u32, u16, u32, u32); an
absent write_join reads 0. A tenure's plan takes read_ops, read_commands, read_ahead, metadata_commands and
write_join, and each of its recovery limits holds at least one read window:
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
charge above a tenure's attach budget (Envelope): 2^28 bytes, or composition.attach_budget_bytes where the
workload file holds a composition. A shape has a warm guard where the bitmaps a
warm load keeps take at most 2^26 bytes: 8 bytes for each 64 key slots, one more than the keys, and 8 for each 64
of the payload's 4096-byte units, the payload being KESTRIKE_CELL_BYTES less its metadata prefix, each count rounded up
to a multiple of 64; a tenure of such a shape can open warm. The dry charge is what the build's attach
charge computes for the plan at the workload's population over the heap arena and no device: the cold plan's
where the shape has no warm guard.
The input check refuses pool backing over 32 GiB before creating storage or the heap arena; at or below that cap,
if the other early checks pass, it builds the heap arena before calling the product's attach checks.
Where the shape has a warm guard the input check charges the warm attach at a checkpoint of one unit; the
checkpoint's further units are charged at the clean stop ahead of the restart, against that attach budget,
before the stop writes or publishes anything: a shape that fails there cuts the run at that stop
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
the shape's layout opens cold as the fallback with the reason Unauthorized, and an unreadable line, or a device
directory that is no directory of mode 0700 of the cell's user, refuses the open (owner-file). A state directory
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
way (device-directory). The operator's precondition: the same device directory and /var/lib stay in place and
visible during each tenure and between successive tenures of the device, across reboots too, with no change of an
ancestor and no host mount that redirects or hides either. The cell does not detect a breach of that precondition,
and the claim holds only while it is kept. Every build that runs a tenure on the device must hold the
authorization: a tenure that a build without it runs in another state directory revokes nothing, and the first
directory's next open then attempts a warm load behind it; the load's own checks of the session and of the
checkpoint it reads from the medium decide whether that open is warm. The first clean stop creates the device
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
plan's sizing, and the hugepages that back the pools, each ending the run ahead of its first open with exit 1 and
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
creation. The command marks both close-on-exec and works through close-on-exec copies of them, which it sets
non-blocking; the two numbers stay open until the process ends. A thread of the command's own makes every
write to ready and every read of go, so a peer that stalls inside the kernel's copy of a pipe write or read
holds that thread and not the owner's. At each of five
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
and a failed reading or one at the limit ends the wait with clock or limit. The command reads go one page of
the kernel at a time, 4096 bytes or more, and is refused at the input check where it cannot read the page's
size,
and keeps the bytes behind a word for the next wait, which compares them ahead of its look,
so a packet of a packet-mode pipe is taken whole. A wait ends with the cut
step at other bytes, at the end of go, or at a refused write or read, a ready with no room for the word among
them; with clock at a failed reading; and with limit at the command's limit. A cut with the tenure open stops
the tenure. The starter keeps one pipe pair a unit: it holds the write end of each unit's go and the read end
of its ready, and no other process holds a copy of a unit's go reader or ready writer, so that a closed go and
a unit's end each end their pipe. It releases a phase by writing its word to every unit's go once every
unit's word stands on its ready, and closes every go where one ready ends early; the rig signals no unit.
Unset, the run makes no wait and writes to no descriptor.
Optional: KESTRIKE_CELL_HUGEPAGES, the unit's share of the host's 2 MiB hugepages, a whole number of 1 or more.
At the input check, behind the CPU read, the command takes the arena's pages from the pools' validated
configuration and reads the kernel's count of free 2 MiB pages once
(/sys/kernel/mm/hugepages/hugepages-2048kB/free_hugepages), and then the count of each node that the
configuration binds the arena to, which is node 0
(/sys/devices/system/node/node0/hugepages/hugepages-2048kB/free_hugepages). It refuses, with a reason that
starts with hugepages, an arena above the share, fewer free pages than the share, fewer free pages on the
arena's nodes than the arena takes, or a count it cannot read. RECORD states share, arena and free, the
host-wide count, under hugepages, and null where the variable is unset. The share bounds the arena alone:
the driver's own allocations draw on the same pool. The check holds node 0's count to this unit's arena
alone: on a host of several nodes the starter gives the units it starts together shares that sum to no more
than node 0's free pages.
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
six members, each an integer from 0 to 18446744073709551615. A run whose five phases ran with no cut and whose
generator is null or of any other form ends with exit 1 and the cut generator, with no judge and no MEASURE
line, so a record of exit 0 holds a generator of the probe's form.
The timed loop of each phase counts its turns. A turn runs from the loop's clock reading ahead of one poll of
the rig to its reading ahead of the next, or to the loop's last reading. A turn is busy where its poll hands
the loop a read event, a verified chunk or a read's end, and idle otherwise. A busy turn holds that poll, the
settle behind it with the compare of each chunk, and the starts that follow; the last busy turn of a phase
ends at the loop's last reading, which can stand ahead of that turn's settle. The count takes the loop's own
readings, the one ahead of each poll and the loop's last, and makes no reading of its own. Beside exit 0 the
command prints one line BUSY, behind
the MEASURE lines and ahead of RECORD, with a JSON object of the saturation's loop: phase, busy_ns (the summed
length of the busy turns, whole microseconds stated in nanoseconds), busy_turns, idle_turns, hits (the gets
that read hit), span_us (the saturation's end_us less its begin_us), and cpu_ns and owner_cpu_ns, the
processor time of the process (CLOCK_PROCESS_CPUTIME_ID) and of the owner's thread (CLOCK_THREAD_CPUTIME_ID)
from the loop's entry to its return. busy_ns is null where the count in nanoseconds passes the largest 64-bit
count, and cpu_ns or owner_cpu_ns is null where a reading of its clock failed or fell. cell-record holds no
member of the line.
Optional: KESTRIKE_ALLOW_NO_IOMMU=1 on a host with no guest IOMMU. A run the controller ends at its limit
there is a killed owner: reboot the host before the next bind. A run whose RECORD holds `unstopped` ended with a
driver's stop unproven, an arena registration that failed with its error retained or a registration's undo that
failed, or found the stop mark of such a run of this boot, and the device is still bound: reboot
the host before the next bind. Under that mark every tenure and every release of the boot is refused.
Where the stop mark cannot be written behind an unproven stop, the command does not end: it keeps the owner
lock and writes the mark again each second, and ending it there is a killed owner.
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
where the five phases ran with no cut and generator is null or of another form.
A get whose read ends while a command of it is still on the device is reported at the poll that finds the read
drained. RECORD counts such gets under gets_reported_from_draining for each of the five phases, as hit and
other; a phase with none reads 0 for both. A phase that ran to its end with such a hit is cut behind its closing
line as `<phase>: <count> of its hits reported from the draining state`: exit 1 and no MEASURE line. A get
that ended in error or mismatched that way counts under other and cuts nothing.
RECORD counts under payload_writes, for each of the five phases, the payload write commands the volume submitted
in the phase's timed loop and the segments they carried, as commands and members; a phase that did not run reads
0 for both.
Optional member of the workload file: composition, an object of exactly retired_units (a whole number of
4096-byte units from 1 to 4294967295), invalidate_share and replace_share (each a decimal from 0 to below 1 in
0 to 9 digits, the two summing to at most 1) and attach_budget_bytes (a power of two from 268435456 to
4294967296). With the member a run plans the volume's watermarks and makes a maintenance call a turn, so its
load can fill the volume. The tape writer draws the two shares for each open row that is no miss: such a row
is an invalidate with the first share's chance and a replace with the second's, so a tape holds about those
shares of such rows and no exact count; the cell checks the member's form and reads the rows of its tape.
Each tenure's plan sets the volume's watermarks: one free slot, retired_units as the retired allowance, and a
low mark of the reserve plus rates.concurrency times the largest object's units plus retired_units, where the
largest object holds the largest body and the largest metadata of the classes, of any weight, and its units
count its record's header; the plan is refused where retired_units is below those units or the low mark is
above the units an empty payload can place. Each attach takes attach_budget_bytes as its budget. The input
check holds sizes.population_objects to the largest count whose weighted mean charge fits a tenure's payload
less its reserve, the payload of a tenure planned for the population's keys alone: the new keys of a tape's
open section take metadata units from the payload of the tenure that runs, and a tape's rows may charge more
than the payload offers. The tape's open section may hold
invalidate and replace rows of loaded keys in their class, each where the member states its share above 0, a
replace at version 2 or more and above each earlier replace of its key, and each other row at
version 1; the owner starts a replace as a fill at its version, and the samples file states each of the two
words acked, refused or error in steady and restart. Each turn of a timed loop ends with one call of the
storage's maintenance between two readings of the run's clock, behind the readings of the operations that
ended in the turn; a reading there at or past the limit or the refill's cap cuts the run, and a busy turn's
length leaves the span between the two readings out. A phase's timed loop ends at its last reading of the
clock, which is the phase's end_us and stands at or behind the reading behind its last call. A fill of load that ends refused is written as a row and may start again,
as a row of its own, once the rig's next poll and that turn's maintenance call stand behind its refusal; it
starts again until it ends otherwise or a cut ends the loop. A fill that an invalidation of its key revoked
reads refused. RECORD states under composition
retired_units, reserve_units, low_units and attach_budget_bytes as planned and, under phases, for each phase
whose timed loop ran: open, the index of its open in opens; issued, the rows started by word; outcomes, the
rows ended by word and outcome; refused, the refusals by the refusing call and its error, but for three words: revoked, for a fill whose receive
ended Revoked or whose publication ended Superseded, which the count does not tell apart, and staged and
admission, which name no error of the storage; history, the fills,
replaces and invalidations refused because the tenure's history must record them, which a warm tenure of this
cell cannot; absent, the invalidations whose call of the storage removed no mapping, counted as that call returns, so
one that ends in error behind it or stands unended at a cut is counted as well; evicted, the
evictions of the phase's storage; maintained, the maintenance calls by result; maintain_us, the summed spans
of those calls, null where the phase's timed loop was cut; and elapsed_us, the phase's end_us less its
begin_us, null where the phase did not close. A run that is refused ahead of the phases' runner, as at the bind or at
the tape, writes no composition; one cut inside the runner ahead of its first timed loop writes the four
planned figures and an empty phases. A file without the member makes no maintenance call and none of those
readings, starts no fill again, and its RECORD holds no composition.
This command alone takes the member: the io2 stand's entries and the batch refuse a workload file that holds
it, also where its two shares are 0 and its budget is 268435456.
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
or more bytes than its class holds, whether the read then completed or failed; its read completed under another
key than the one asked; it completed under another version than its first chunk's; it completed with another
split of metadata and body than its class's; it completed with another count of bytes than its class's. A read
that did not complete and handed off the pattern's bytes alone, no more than its class holds, or none, ends
error. A samples file in which a get ended mismatched is one the judge refuses: it exits 1 and the command ends
with exit 1 and no MEASURE line.
Exit 1: the identity record stood linked and unsynced, or
linked with the entry at its name unread, or the claim's mark cell-identity.tmp, which stands beside the
identity from the claim's link until the claim's verdict removes it, held this command's line under a second
link (an earlier claim that ended unresolved or stopped before the mark's removal), stood as no regular file or
unread, or had an unproven removal behind a claimed verdict or by the admission (the cut identity-unsynced in
each; a refusal of the identity record comes first and exits 2), the tools binary is above 1 GiB or the kernel
refused its sealed copy, the bind
or the tape was refused, a phase was cut, generator is null or of another form behind five uncut phases (the cut
generator), an open or the release was refused, a step of the teardown failed or left a driver or the environment
standing, the command's clock read at or past the limit, or its reading failed, at the reading behind the samples
file's publication step, which each run that reaches its record takes, or at the reading behind the judging step,
which a run takes where its samples file was published and none of the ends named ahead of it stands, the samples
file was not published, the tools binary's recheck behind the judge failed, in a build of the binding file's
head form the state directory's path did not name the locked directory at the judge (the start commit's build
makes no such check), the judge did not start, its wait failed, the capture or the read of its output failed,
it exited otherwise, or it printed output the command refuses (past 65536 bytes, not UTF-8, or a line it
refuses), or the record did not sync; no MEASURE line. The record's publication and the output follow the last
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
nothing. A refusal behind the creation (the directory's rule, the lifecycle lock, the owner lock, the soak store's
rule for the state directory, the device, the device's size, the identity record) leaves that directory; a
refusal of the owner lock, of the store's rule, of the device, of its size or of the identity record leaves its
cell-lifecycle.lock, and a refusal of the store's rule, of the device, of its size or of the identity record
leaves its bind.lock too; the owner lock itself refuses a ramfs state directory, and the store's rule a tmpfs one.
A command killed between its release's restore and the removal of its mappings record leaves a record of this
boot over a controller on its kernel driver. Each later command of the boot refuses that device with exit 2
(`<name> is a live node beside the bound volume`, or `the recorded controller <address> is off vfio-pci beside
the bound volume` where the node has another name), until the cell's pass that empties the state directory,
or a reboot, ends it.
While cell-identity.tmp holds a command's line under a second link, at cell-identity or at the
cell-identity.<pid>.aside of an identity's removal that stopped, each later measure or start of that run, cycle,
size and device that reaches the mark is cut as identity-unsynced, until the cell's pass that empties the state
directory, or the operator on the rig at rest, removes the entry of the mark's device and inode number at one of
those two names and then the mark. A cell-identity of another device or inode number stays. Where a mappings
record of this boot stands in the state directory, the operator removes the mark alone and leaves cell-identity:
a command that finds a bound volume and no identity record refuses the state directory with exit 2. The next
command that goes on to claim or admit removes a mark with one link.";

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
}

pub(crate) struct Reader<'v>(pub(crate) &'v dyn Fn(&str) -> Option<OsString>);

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

    /// On success, `base_by` pairs the `Base` with `Some(kind)` for `Overlap::DeviceUnread(kind)` and `None` otherwise. It returns `Err(Self::name("STATE"))` for `Overlap::Overlapping`. For `Overlap::StateUnread(InvalidInput)`, it continues validation if the state path contains `Component::ParentDir`. It returns the same error for every other `Overlap::StateUnread`.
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

    /// `state` reads `KESTRIKE_CELL_STATE` as an absolute path and returns `Err(Self::name("STATE"))` for `Overlap::Overlapping`. It pairs the path with `Some(kind)` for `Overlap::DeviceUnread(kind)` and with `None` for `Overlap::Apart`. For `Overlap::StateUnread(InvalidInput)` it returns the path with `None` when the path contains `Component::ParentDir`, and it returns the variable's name for every other `Overlap::StateUnread`.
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
            Overlap::Overlapping | Overlap::StateUnread(_) => Err(Self::name("STATE")),
        }
    }

    /// `launch` reads the pair [`Launch::passed`] writes, and `None` where neither variable is set.
    ///
    /// # Errors
    ///
    /// The name of the variable that is malformed, or of the one that is missing beside the other.
    pub(crate) fn launch(&self) -> Result<Option<Launch>, String> {
        let number = |text: &str| {
            let plain = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
            (plain.then(|| text.parse::<u64>().ok()).flatten())
                .filter(|number| number.to_string() == text)
        };
        match (self.set("LAUNCH")?, self.set("STATE_ID")?) {
            (None, None) => Ok(None),
            (Some(id), Some(state)) => {
                Self::held("LAUNCH", Launch::formed(&id))?;
                let state = (state.split_once(':'))
                    .and_then(|(device, inode)| Some((number(device)?, number(inode)?)));
                let state = state.ok_or_else(|| Self::name("STATE_ID"))?;
                Ok(Some(Launch { id, state }))
            }
            (None, Some(_)) => Err(Self::name("LAUNCH")),
            (Some(_), None) => Err(Self::name("STATE_ID")),
        }
    }

    pub(crate) fn name(short: &str) -> String {
        format!("KESTRIKE_CELL_{short}")
    }

    /// # Errors
    ///
    /// `set` returns the variable's name when the provider holds a value that is not UTF-8. An absent variable is `Ok(None)`.
    pub(crate) fn set(&self, short: &str) -> Result<Option<String>, String> {
        let value = (self.0)(&Self::name(short)).map(OsString::into_string);
        value.transpose().map_err(|_| Self::name(short))
    }

    pub(crate) fn text(&self, short: &str) -> Result<String, String> {
        self.set(short)?.ok_or_else(|| Self::name(short))
    }

    pub(crate) fn number(&self, short: &str) -> Result<u64, String> {
        let text = self.text(short)?;
        let plain = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
        (plain.then(|| text.parse::<u64>().ok()).flatten()).ok_or_else(|| Self::name(short))
    }

    pub(crate) fn path(&self, short: &str) -> Result<PathBuf, String> {
        let path = PathBuf::from(self.text(short)?);
        (path.is_absolute())
            .then_some(path)
            .ok_or_else(|| Self::name(short))
    }

    pub(crate) fn held(short: &str, holds: bool) -> Result<(), String> {
        holds.then_some(()).ok_or_else(|| Self::name(short))
    }

    pub(crate) fn run(&self) -> Result<String, String> {
        let run = self.text("RUN")?;
        Self::held("RUN", super::ledger::named(&run))?;
        Ok(run)
    }

    pub(crate) fn device(&self) -> Result<PathBuf, String> {
        let node = self.text("DEVICE")?;
        let named = node.strip_prefix("/dev/").is_some_and(node_name);
        Self::held("DEVICE", named)?;
        Ok(PathBuf::from(node))
    }

    pub(crate) fn bytes(&self) -> Result<u64, String> {
        let bytes = self.number("BYTES")?;
        Self::held("BYTES", bytes > 0 && bytes.is_multiple_of(4096))?;
        Ok(bytes)
    }

    pub(crate) fn limit_s(&self) -> Result<u64, String> {
        let limit_s = self.number("LIMIT_S")?;
        Self::held("LIMIT_S", (1..=MAX_LIMIT_S).contains(&limit_s))?;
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

    /// # Errors
    ///
    /// The name of the first variable that is missing or malformed, in the usage text's order.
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
        Reader::held("COMMIT", commit.len() == 40 && commit.bytes().all(hex))?;
        let (tools, top) = (reader.path("TOOLS")?, reader.path("TOP")?);
        let class = reader.text("CLASS")?;
        Reader::held("CLASS", CLASSES.contains(&class.as_str()))?;
        let targets = match (class == "candidate", reader.set("TARGETS")?) {
            (true, Some(targets)) => Some(PathBuf::from(targets)),
            (false, None) => None,
            _ => return Err(Reader::name("TARGETS")),
        };
        let absolute = |targets: &PathBuf| targets.is_absolute();
        Reader::held("TARGETS", targets.as_ref().is_none_or(absolute))?;
        let shape = reader.set("SHAPE")?.map(PathBuf::from);
        Reader::held("SHAPE", shape.as_ref().is_none_or(absolute))?;
        let step = reader.set("STEP")?.map(|pair| descriptors(&pair));
        let step = step.map(|pair| pair.ok_or_else(|| Reader::name("STEP")));
        let step = step.transpose()?;
        let hugepages = reader.set("HUGEPAGES")?.map(|count| pages(&count));
        let hugepages = hugepages.map(|count| count.ok_or_else(|| Reader::name("HUGEPAGES")));
        let hugepages = hugepages.transpose()?;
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
        })
    }
}

pub(crate) fn node_name(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

fn pages(count: &str) -> Option<u64> {
    let plain = !count.is_empty() && count.bytes().all(|byte| byte.is_ascii_digit());
    let pages = plain.then(|| count.parse::<u64>().ok()).flatten();
    pages.filter(|&pages| pages > 0)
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
const CONCURRENCY_MAX: u32 = 1024;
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
const RETIRED_UNITS_MAX: u64 = u32::MAX as u64;
const ATTACH_BUDGET_MIN: u64 = 1 << 28;
const ATTACH_BUDGET_MAX: u64 = 1 << 32;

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
    composition: Option<Composition>,
    /// The flags record which operations the composition permits in the tape's open section: invalidate at index 0 and replace at index 1. Each flag is `true` exactly when the corresponding share exceeds zero. `None` yields `[false, false]`.
    mutations: [bool; 2],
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
    portion(field).map(|(numerator, _)| numerator > 0)
}

fn portion(field: &Field<'_>) -> Result<(u64, u64), String> {
    let digits = match field.value() {
        Value::Integer(0) => Some(""),
        Value::Decimal(token) => token.strip_prefix("0."),
        _ => None,
    };
    let plain = |digits: &&str| {
        digits.len() <= SHARE_DIGITS_MAX && digits.bytes().all(|byte| byte.is_ascii_digit())
    };
    match digits.filter(plain) {
        Some(digits) => {
            let numerator = digits
                .bytes()
                .fold(0, |sum, digit| sum * 10 + u64::from(digit - b'0'));
            Ok((numerator, 10u64.pow(digits.len() as u32)))
        }
        None => Err(field.refuse("is not a decimal from 0 to below 1 in 0 to 9 digits")),
    }
}

fn composed(field: &Field<'_>) -> Result<(Composition, [bool; 2]), String> {
    let [retired, invalidate, replace, budget] = field.members([
        "retired_units",
        "invalidate_share",
        "replace_share",
        "attach_budget_bytes",
    ])?;
    let retired_units = retired.integer(1, RETIRED_UNITS_MAX)?;
    let (invalidated, replaced) = (portion(&invalidate)?, portion(&replace)?);
    let scaled = |share: (u64, u64), other: (u64, u64)| u128::from(share.0) * u128::from(other.1);
    let whole = u128::from(invalidated.1) * u128::from(replaced.1);
    if scaled(invalidated, replaced) + scaled(replaced, invalidated) > whole {
        return Err(replace.refuse("sums with invalidate_share to more than 1"));
    }
    let admitted = |bytes: &u64| {
        (ATTACH_BUDGET_MIN..=ATTACH_BUDGET_MAX).contains(bytes) && bytes.is_power_of_two()
    };
    let attach_budget = match budget.value() {
        Value::Integer(bytes) if admitted(bytes) => usize::try_from(*bytes).ok(),
        _ => None,
    };
    let attach_budget = attach_budget.ok_or_else(|| {
        budget.refuse(&format!(
            "is not a power of two from {ATTACH_BUDGET_MIN} to {ATTACH_BUDGET_MAX}"
        ))
    })?;
    let composition = Composition {
        retired_units,
        attach_budget,
    };
    Ok((composition, [invalidated.0 > 0, replaced.0 > 0]))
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
        let ([kind, inputs, sizes, rates, durations, seeds], [composition]) = Field::root(&root)
            .members_with(
                ["kind", "inputs", "sizes", "rates", "durations", "seeds"],
                ["composition"],
            )?;
        let (composition, mutations) = composition.as_ref().map(composed).transpose()?.unzip();
        let mutations = mutations.unwrap_or_default();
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
            composition,
            mutations,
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
        if self.composition.is_some() {
            let weights: u128 = self.weights.iter().map(|&weight| u128::from(weight)).sum();
            let charged: u128 = weighed
                .map(|(&charge, &weight)| u128::from(charge) * u128::from(weight))
                .sum();
            let need = u128::from(self.population_objects) * charged;
            return match need > u128::from(offered) * weights {
                true => Err(format!(
                    "KESTRIKE_CELL_WORKLOAD: sizes.population_objects: its {} objects charge {} units at the weighted mean of their classes, and a tenure's payload offers {offered}",
                    self.population_objects,
                    need.div_ceil(weights)
                )),
                false => Ok(()),
            };
        }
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
                composition: self.composition,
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
        }
    }

    /// `sized` budgets one key per population object plus one per new key of the tape's open section.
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
            let get = row.request.op == Op::Get;
            if !get && self.composition.is_none() {
                return Err(format!(
                    "the tape: open row {at} is no get, and the workload holds no composition"
                ));
            }
            let unshared = match row.request.op {
                Op::Invalidate if !self.mutations[0] => Some("an invalidate"),
                Op::Replace if !self.mutations[1] => Some("a replace"),
                Op::Get | Op::Fill | Op::Invalidate | Op::Replace => None,
            };
            if let Some(word) = unshared {
                return Err(format!(
                    "the tape: open row {at} is {word}, and composition.{}_share is 0",
                    row.request.op.word()
                ));
            }
            let new = get && row.request.key == keys;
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
            keys,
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
        if self.composition.is_none() && need > u128::from(offered) {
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
