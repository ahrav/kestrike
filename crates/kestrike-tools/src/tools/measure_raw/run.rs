//! `RESERVE_S` allocates part of `KESTRIKE_CELL_LIMIT_S` to supervision and finalization:
//! `OVERHEAD_S` for each step's supervisor in addition to the step's time limit, `JUDGE_S` for
//! the judge, `STOP_S` for the tool to stop a child once, and `CLOSE_S` for the record and the
//! lines.

use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use super::NAME;
use super::bounded::{Unfinished, Watch, unfinished, until, within};
use super::children::{self, Output, Patience, Starts, Step};
use super::disk;
use super::image::{Image, Taken};
use super::inputs::Inputs;
use super::record::{self, Collected, Facts, Held, Opened, Outcome};
use super::state::{self, JOB, Locked, RECEIPT, RECORD, SAMPLES, State, TARGETS, WORKLOAD};
use crate::measure::fio;
use crate::measure::input;
use crate::measure::sha256;
use crate::measure::targets::Targets;
use crate::measure::workload::Workload;
use crate::process::{self, INTERRUPT, Interrupt};
use crate::tools::lane_supervise::{GRACE, LAUNCH, PROBE, REAP, TIMED_OUT};

const FILE_MAX_BYTES: u64 = 1 << 20;
const OUTPUT_MAX_BYTES: u64 = 1 << 24;

/// `lane-supervise` has `PROBE_S` seconds to probe state reads before launch.
const PROBE_S: u64 = 2 * PROBE.as_secs();
const OVERHEAD_S: u64 = PROBE_S + LAUNCH.as_secs() + GRACE.as_secs() + REAP.as_secs();
const JUDGE_S: u64 = 60;
const PATIENCE: Patience = Patience {
    term: Duration::from_secs(GRACE.as_secs() + REAP.as_secs() + 5),
    kill: REAP,
    drain: Duration::from_secs(2),
};
const STOP_S: u64 = PATIENCE.term.as_secs() + PATIENCE.kill.as_secs();
const STOP: Duration = Duration::from_secs(STOP_S);
const CLOSE_S: u64 = 10;
const PUBLISH_S: u64 = 4;
pub(super) const RESERVE_S: u64 = OVERHEAD_S + JUDGE_S + OVERHEAD_S + STOP_S + CLOSE_S;
const SAID: Duration = Duration::from_secs(1);
const SETTLE: Duration = REAP;
const POLL_MS: libc::c_int = 100;

pub(super) const RELEASE: &str = "fio-3.32";
const RELEASE_S: u64 = 10;
const ASKED: Patience = Patience {
    term: Duration::from_secs(2),
    kill: REAP,
    drain: Duration::from_secs(2),
};
const SHOWN_MAX_BYTES: usize = 64;
/// The admission counts one second of prefill for each `PREFILL_GIB_PER_S` GiB of the span.
pub(super) const PREFILL_GIB_PER_S: u64 = 4;
const SYS: &str = "/sys";
pub(super) const THROUGH: &str = "write through";
const REPORT_MAX_BYTES: u64 = 64;

pub(super) const USAGE: &str = "usage: measure-raw
       measure-raw --help
One raw-mode measure of a cell: the steps of measure-judge fio-run, then the judgement of
measure-judge fio over the receipt that run published. --help prints this text on standard
output and exits 0, or 1 where that write returns an error. With no argument the command reads
these variables, each UTF-8:
  KESTRIKE_CELL_RUN       the run's name: 1 to 64 of A-Z a-z 0-9 . _ -
  KESTRIKE_CELL_CLASS     baseline, noise, characterization or candidate
  KESTRIKE_CELL_COMMIT    the commit the tools binary was built from, 40 lowercase hexadecimal
                          digits
  KESTRIKE_CELL_DEVICE    the device fio writes, an absolute path that gives fio one device
                          word: a block device or a regular file that the command's user
                          opens for reading and writing. Its data is lost: fio's
                          prefill writes the whole span. fio-run opens it by name later and
                          fio writes the device of that open: the caller keeps that name
                          bound to one disposable device that nothing else uses until no
                          process of the run uses it
  KESTRIKE_CELL_BYTES     the workload's span, sizes.volume_gib * 2^30, in decimal digits
  KESTRIKE_CELL_STATE     the state directory, an absolute path that ends in the name of a
                          directory of the command's user with mode 0700 and no entry, with
                          no slash, . or .. behind that name. It stays at that path until
                          the command exits
  KESTRIKE_CELL_LIMIT_S   seconds of CLOCK_MONOTONIC the command may take, in decimal digits,
                          1 to 604800 and above 365 plus the prefill's seconds plus the
                          workload's timed sections
  KESTRIKE_CELL_WORKLOAD  the workload file, an absolute path whose last name is no symbolic
                          link, of at most 1 MiB
  KESTRIKE_CELL_FIO       the fio program, an absolute path: an executable regular file. The
                          judge takes the output of fio 3.32 alone, and the command reads
                          the release from the program's answer to --version, ahead of
                          fio's writes. fio-run starts the program by name later: the
                          caller keeps that name bound to one program until the command
                          exits
  KESTRIKE_CELL_TOOLS     the kestrike-tools binary whose measure-judge runs, an absolute path:
                          an executable regular file of at most 1 GiB that the command's
                          user may execute and that starts as an ELF program. Use a tools
                          binary built from the same commit as this command: an older
                          fio-run can write before this command rejects a receipt whose
                          device.word is a path rather than /proc/self/fd/0/N. The receipt
                          check does not verify the build commit
  KESTRIKE_CELL_TARGETS   the targets file, an absolute path whose last name is no symbolic
                          link, of at most 1 MiB, with the class candidate and no other. It
                          names one raw target of the workload's kind or more
The two numbers take leading zeros.
On the measurement road this tool stands behind measure-judge and ahead of measure-raw-pair:
docs/agents/tools.md, section The measurement road.
At its start the command clears the owner's three bits of its file mode creation mask and keeps
the six others. Its steps inherit that mask, so the files fio-run makes at mode 0644 keep the
owner's read and write bits, which fio's opens of them need, whatever mask the caller set. A
default ACL on the state directory takes the mask's place, and the command changes none.
Ahead of its first diagnostic, the one of exit 2 included, the command catches SIGXFSZ, so that
a write past a file size limit is an error of that write. Where the catch fails, it blocks the
signal, says so and exits 1.
Admission, in order; each refusal of it exits 1 and leaves the state directory with the entries
it held: the one file the admission makes is the probe below, which it removes, and which it
names where that removal fails. The command refuses a
KESTRIKE_CELL_LIMIT_S of 365 or less; records SIGINT, SIGTERM and SIGHUP from here on, SIGINT
and SIGHUP
each unless it is ignored at the command's start: such a signal stays ignored for the command
and its children, is not recorded and stops no child; refuses a SIGCHLD that is ignored or set
with SA_NOCLDWAIT, a SIGTERM that is ignored, which a supervisor would inherit and so take no
stop from the command, and a kernel that opens no process descriptor; makes itself a child
subreaper (PR_SET_CHILD_SUBREAPER), so that a process of the run whose parent exits becomes a
child of the command, reaps each child it holds at its start that has ended and refuses a start
at which one still runs, whatever exit signal the child was made with (each wait for any child
passes __WALL); reads and fits the workload file; refuses a KESTRIKE_CELL_BYTES other
than the span; refuses a limit that is not above 365 plus the prefill's seconds, one for each
4 GiB of the span, rounded up, plus the workload's timed sections, three of durations.steady_s
and two of durations.saturation_s, and names both figures; requires the fio
program and the device to stand; reads the targets file where one is given and refuses one that
names no raw target, ahead of every file and of fio; opens the state
directory with no link followed at its last name, takes an exclusive lock on it, which a second
run meets as a refusal ahead of the device's open and of every start of fio, and requires it
empty; opens the device for reading and writing,
the access fio's prefill takes, with no byte written, requires the opened file to be a block
device or a regular file, closes it, and refuses a device that does not open so, with the
device's name, that access and the error of the open; where the workload's rates.raw_flush is
false and the opened file is a block device, reads the device's write-cache report,
queue/write_cache below /sys/dev/block/<major>:<minor>, the whole disk's for a partition, and
refuses a report that is anything but the one line write through, with the report's path and
what it holds or the error of its read: such a run flushes no write, so it times durable
writes only on a device with no volatile write cache. The report is the kernel's reading of
the queue: a write to that file changes the reading and leaves the device's cache as it is,
so the caller leaves the report as the driver set it, and a report that reads write through
is a condition of durable writes that this command checks and no proof of them. A regular
file is asked for no report;
starts the
fio program with the one word --version, the null device as standard input and the state
directory it holds as the working directory, waits up to 10
seconds for its exit 0, and refuses a program whose standard output is anything but the one
line fio-3.32, with that release and what the program wrote, its first 64 bytes where it wrote
more; requires the state directory empty once more, creates the file cell-probe there, moves
it to
cell-probe.moved with the rename that each removal below starts with (renameat2 with
RENAME_NOREPLACE) and unlinks it, and refuses a directory that refuses that rename, with the
probe unlinked under the name it then holds, where that name still reads as the probe (that
reading and the unlink are two steps, as in each removal below); looks up and then opens
KESTRIKE_CELL_TOOLS once
as a regular file, asks the kernel whether the command's user may execute the opened file
(faccessat2 with X_OK on that descriptor), copies it into a sealed memory file, takes the
SHA-256 of that copy behind its seals and requires the SHA-256 of the bytes it read from the
file, so that a memory file a writer changed ahead of the seals refuses the run; and refuses a
limit whose seconds then left, less 365, are below the prefill's seconds and the timed sections
together, with the three figures. A signal recorded during the admission refuses the run there.
The prefill's seconds are a least count, the span at 4 GiB a second. A device that takes the
prefill's writes more slowly needs the seconds
its prefill takes above that count inside the limit as well: fio-run is stopped at its limit
behind the bytes the prefill wrote. The second above the three figures is the admission's: a
limit at the least value the bound admits runs fio where the command takes a second or less
ahead of fio-run's start.
The fio that states its release is a child of the command, which the admission's thread starts
in the state directory it holds, under the name of that descriptor (/proc/self/fd/<n>), as it
starts each step's supervisor, and waits
for. That thread starts it behind no recorded signal it reads.
At its 10 seconds, at the admission's bound or at a recorded signal that thread sends it
SIGTERM through a process descriptor, SIGKILL 2 seconds later to a child that still runs, waits
up to 10 seconds more and refuses the run. A process that holds its standard output open 2
seconds behind its exit refuses the run as well. A command that leaves the admission's thread
at that stop waits up to 12 seconds for the thread to end it, so the command exits behind that
fio's reap or says that it may still run. The admission reads the release of the program that
stands at the name then: a program put at that name behind the answer is the one fio-run
starts, and the judge's reading of the release in fio's output, behind the run, refuses a
program of another release. A process that this fio leaves behind gets no signal: a run that
goes on waits for it behind its steps as for each process of the run, and a refused admission
does not wait for it.
A state directory on a file system that refuses the flag of that rename is refused at the
probe, ahead of fio's writes: in Linux 6.12 NFS and 9p refuse it, as do a FUSE file system
whose server
takes no flagged rename and OpenZFS before 2.2. The probe is one rename: it makes no hard link,
which the record's publication also needs.
From its wait for the children it holds at its start on, the admission runs on a thread of its
own. The command waits for that thread until the limit's seconds less 365 have passed since
the command's start, or until it records a signal. An admission that has not returned by then
refuses the run and stays on its thread. That thread reads whether the command has left it
ahead of the probe's create and ahead of its rename and starts neither from then on; the unlink
of a probe it made is the one step it still starts. Where the command exits while that thread
stands between the probe's create and its unlink, as in a rename that does not return, the
probe stays in the state directory under one of its two names, and no diagnostic names it.
The command opens the workload file and the targets file each as a path (O_PATH) with no link
followed, requires a regular file through that descriptor and opens that file through it for
the read. So a FIFO, a device or a link at the last name is refused with no open of it for a
read.
The 365 seconds are 120 for each step's supervisor beside its limit (its probe, launch, stop
grace and reap), 60 for the judge, 55 for one stop of a child by the command and 10 for the
record, the lines and the command's last diagnostic.
Behind its admission the command creates in the state directory, each exclusively at mode 0400,
cell-workload and, for a candidate, cell-targets: the bytes it admitted, read back and hashed
there. A copy that fails behind its creation is removed again where it is the file the command
made. Each removal of a file the command made, a copy, cell-record.tmp or a cell-record it
withdraws, moves the name to <name>.withdrawn, reads the entry there and unlinks it where it is
the command's file: that reading and the unlink are two steps, and the unlink removes an entry
that another writer puts at <name>.withdrawn between them. Where that unlink fails, the file
stays at <name>.withdrawn, and the command's diagnostic names that name as not unlinked.
Both steps read cell-workload, and the judge alone reads cell-targets. The
command's own working directory stays as it was: it
gives each step's supervisor the state directory as that child's working directory, under the
name of the descriptor it holds (/proc/self/fd/<n>), which the kernel resolves at the child's
start and no word of a step holds. It starts measure-judge fio-run under lane-supervise --drain
from the sealed copy of the tools binary, with the seconds left at that start less 365 as its
limit, the names ./cell-workload, ./cell-job, ./cell-samples and ./cell-receipt, and the null
device as standard input. It refuses that start where those seconds are below the prefill's
seconds and the workload's timed sections together. fio-run writes cell-job, the job file, and
cell-samples, fio's JSON
output, and publishes cell-receipt; a stopped fio-run can leave cell-receipt.part. fio's own
output goes to standard error. Behind an exit 0 of fio-run the command reads cell-samples (at
most 16 MiB) and cell-receipt (at most 1 MiB) once: it opens each through the held directory as
a path (O_PATH) with no link followed, requires a regular file through that descriptor, opens
that file through it for the read and syncs it. It copies the bytes of each into a memory file
of its own, seals that file, reads it back whole and requires the bytes it copied: a memory
file that a writer changed ahead of the seals refuses the run. It then starts measure-judge fio
the same way over the copies of the
workload and the targets and over those two memory files, which the judge's processes inherit
and which the judge's words name as /proc/self/fd/<n>, for at most 60 seconds, and fewer where
fewer are left to its bound, and keeps its standard output, at most 65,536 bytes. So the judge
reads the bytes the command holds. A process that holds that
output open 2 seconds behind the judge's exit refuses the run. The command reads the recorded
signals ahead of each step's start and begins no start behind a signal it reads there. A signal
recorded once a start has begun meets the start's thread, below.
The command waits for the start of each step's supervisor on a thread of its own, up to the
step's bound or a recorded signal. A start that has not returned by then refuses the run and
stays on its thread. Where that start still hands back a supervisor, the thread opens the
supervisor's process descriptor, requires it to answer as a child of the command, and stops the
supervisor through it with SIGTERM, SIGKILL and the waits below. Where that descriptor does not
open or gives no answer, the thread stops the supervisor by the process id the start returned,
which names the supervisor while the thread holds it unreaped. A stop of the thread's that
fails, or that ends the supervisor otherwise than behind SIGTERM, is a diagnostic of the
command behind its wait for every child. The thread stops that
supervisor only while the command lives, so the command's wait for every child, below, first
waits for that thread to end.
A step's exit 124 is its limit; 125 to 127 and 128 plus a signal's number can be the
supervisor's own.
The command holds each of its two supervisors to a bound of its own on the limit. At that
bound, and
when it records a signal, it sends the child SIGTERM through the process descriptor it opened
at the child's start, waits up to 45 seconds, sends SIGKILL through the same descriptor to a
child that still runs, and waits up to 10 seconds. Where the SIGTERM is not sent, the command
sends no SIGKILL and says that the child may run: a supervisor that got no SIGTERM has not
stopped its step, and while it lives it ends the step at the step's limit. Where the wait
behind the SIGTERM fails, the command has no reading of the child, sends no SIGKILL and says
the same. lane-supervise stops its step at SIGTERM:
SIGTERM to the step's process group, up to 30 seconds, SIGKILL. The command signals those two
children and, in its admission, the fio that states its release, with the waits its paragraph
above states, and no other process. Where
the process descriptor of a supervisor does not open at its start, the command
stops that child by the process id its start returned, with SIGTERM, SIGKILL and the same
waits, reaps it and refuses the run. SIGKILL to the command leaves its child to the child's own
limit. A supervisor that ends behind the command's SIGKILL can leave its own stop of the step
unfinished: the step's process group then got SIGTERM alone or no signal and may run on.
Behind its steps, whatever their outcome, the command waits for every child it has: a
supervisor it could not stop, and each process of the run that the kernel handed to it, such as
one fio left outside the step's process group. It reaps each as it ends and sends none a
signal, for it holds no descriptor of theirs. While the thread of a start it left still runs,
the command calls waitpid for no child and reaps none, so that thread is the one waiter of a
supervisor its start hands back. The command first waits for such a thread up to the 55 seconds
of one stop, whatever signal it has recorded, so that the thread's stop of a supervisor has the
waits a step's stop has. The wait ends once no such thread runs and waitpid for any
child reads
ECHILD, and at the latest at the limit's last 10 seconds or 10 seconds behind the command's
first reading there of a recorded signal. The command reads that bound and the recorded signals
behind each child it reaps and behind each wait that finds none ended. A process that still
runs at that end refuses the
run: the diagnostic names the count the command reaped and says that a process of the run
outlived the bound, the record states exit 1 and the command exits 1. The thread of a left
start that still runs at that end refuses the run as well: the diagnostic says that the step's
supervisor may run, since the start can still hand one back and the command's exit ends the
thread that would stop it. So an exit 0 means that
no process of the run lives. The kernel hands the command a process whose parent has exited; a
process the run started through another service, such as a service manager, is outside that
wait.
Behind that wait the command requires the judge's lines to be MEASURE lines in the judge's form
for the workload's kind, one for each raw target the run takes and no other: the seven raw
targets, or for a candidate those the targets file names. It reads cell-samples and
cell-receipt once more, the same way, and requires each to hold the bytes of its memory file:
the record takes its samples_sha256 and its receipt members from the bytes the judge read. A
file that holds other bytes at that read refuses the run.
It requires a receipt of form 1 with exactly that form's members,
status 0, the SHA-256 of the samples, of the workload read and of the fio-job text it derives,
KESTRIKE_CELL_DEVICE as its device, a device word of the form /proc/self/fd/0/N, the name of
the descriptor through which fio-run held the device, and as its arguments the six words that
form 1 states for this run: the fio program, that word, the span, the JSON format,
./cell-samples and ./cell-job. It parses the samples once, from their first brace, for their
fio version and their global file name. Samples that state a global file name state that word, and
samples whose file name does not read, because they do not parse or the name is no string,
bind no receipt. It syncs each file
it reads there. It requires both copies to hold their admitted bytes, cell-job to hold the
fio-job text the workload derives, as read at that moment, no signal recorded and the limit's
last 10 seconds unreached.
It then publishes cell-record: one line of JSON and a line feed of at most 65,536 bytes,
created as cell-record.tmp at mode 0600, synced, and linked to cell-record through the
descriptor that wrote it, where no entry stands there. The command then removes the name
cell-record.tmp and syncs the directory. So the entry at cell-record is the file the command
wrote, whatever entry took the name cell-record.tmp meanwhile. The record holds form (1), run, kind
(the workload's), class, commit, tools_sha256 (of the sealed copy that ran), workload_sha256,
targets_sha256 (null without a targets file), samples_sha256 (the SHA-256 of cell-samples), the
receipt's job_sha256, arguments, device, output_sha256 and status, fio_version (the samples'
fio version), measures (the count of the judge's lines) and exit.
A run refused behind its admission publishes the record with exit 1 and measures 0. Its
samples_sha256 and fio_version are those of a cell-samples that reads, its five receipt members
those of a cell-receipt that binds those samples, and each other one is null. Where the command
read the two files for the judge, a file reads only if it holds the bytes of its memory file.
Where a process of the
run or the thread of a left start still runs at the end of the command's wait, the command
reads neither file and states
each of those members as null: such a process can still write them. Where those
members put the record above 65,536 bytes, fio_version is null, and then the five receipt
members as well.
Where the link reports an error, the command reads the entry at cell-record, whatever signal
it has recorded: its own file
there is withdrawn as the next sentences state, and an entry that does not read is reported as
one that may stand.
Where the removal of cell-record.tmp, the directory sync or the check behind the link fails,
the command requires cell-record
to hold the file it wrote, moves it to cell-record.withdrawn and removes it there where it is
still that file. Whatever that removal returns, it removes its own file at cell-record.tmp the
same way. Behind both removals it syncs the directory, says that the installed entry is removed
again, and exits 1. Where the removal of cell-record.tmp alone fails, it says that the installed
entry is removed again and names cell-record.tmp as not removed. Where the removal of
cell-record or that sync fails in turn, or the withdrawal stops ahead of
that sync, it says that cell-record may stand, and it names cell-record.tmp where that file's
removal failed. Where the unlink of cell-record.withdrawn fails, it syncs the directory behind
the move, and the name it says may stand is cell-record.withdrawn. Where that sync fails in
turn, or the withdrawal stops ahead of it, it says that the move is not synced and names
cell-record as well, for a move that did not reach the disk. It reads the identity of the
entry at cell-record ahead of the
directory sync and once more behind it. An entry at cell-record or at cell-record.tmp that the
command reads as another writer's stays as it is: the command says that the name holds another
file and exits 1. An entry that takes a name between that reading and the command's move of
the name to its .withdrawn name is read as another file there and moved back.
The publication of a record of exit 0 reads the recorded signals ahead of each of its steps,
the link included. A signal it reads there removes the file it staged or installed, and the
command publishes the record of exit 1 in its place. Where that publication is refused with no
signal recorded, its thread reads four names once more, cell-record, cell-record.tmp,
cell-record.withdrawn and cell-record.tmp.withdrawn: where none holds an entry, as behind a
withdrawal, the command publishes the record of exit 1 in its place, once and inside the
publication's bound. Where one of them holds an entry, as a file whose unlink failed holds its
.withdrawn name, or does not read, or the publication has not returned, it publishes no second
record.
Behind a record of exit 0 the command writes the judge's MEASURE lines to standard output, as
the judge printed them, and waits for a standard output that takes no byte until the limit's
last second. A signal recorded behind the record refuses the lines where the command reads it
ahead of that write, during that wait or once the write has returned: the command exits 1 and
cell-record states exit 0.
The command makes each write to standard error, the two copies, the reads of the run's files,
the record's publication and the write of the lines on a thread of its own and waits for that
thread to a bound: 1 second for a diagnostic, which the command goes on without; the bound of
fio-run for the copies; the judge's bound for the one read ahead of the judge; the limit's last
10 seconds for the reads behind the wait; the limit's last 5 seconds for a refused run's reads,
which leaves that run's record 4 seconds; and the limit's last second for the publication and
for the lines. The publication's thread also forms the text of a refused run's record, so the
command waits for that text no longer than the publication's bound. A write of the lines that
would start in that last second, or behind a recorded
signal, is refused with no byte written. A call that has not returned at its bound stays
behind on its thread. Ahead of each step it starts (an open, a read, a write, a sync, a link, a
rename, a change of a mode, a reading of a file's or a name's status and the making of a memory
file) such a call reads
whether the command has left it or its bound has passed, and starts
no step from then on; the removal of a file the call itself made is the one step it still
starts. A call that waits where a signal ends the wait, such as a write to a pipe that takes
no byte, ends with the command. A call held in a wait of the kernel that takes no signal, such
as a sync or an open on a file system or a device that does not answer, holds back the
command's exit until it returns, which can be past the limit: the kernel ends a process once
each of its threads has left such a wait, and no code of the command ends that wait. The
run is then refused, a refused run whose reads stay behind states each member they would give
as null and says why behind its record's publication, a run whose reads behind the wait stay
behind reads no file again, and a publication left behind can still install cell-record, as
its diagnostic says.
Exit 0 once the lines are written whole ahead of the limit's last second with no signal
recorded and no process of the run alive. Exit 1 for a refusal, with standard output empty,
and where the lines are not written whole inside the limit or a signal is recorded by the
write's return: standard output may then hold none of the lines, part of them or all of them,
and cell-record states exit 0. Exit 2 for a command line of another form or a variable that is
unset or of another form, with its cause and the usage lines, and on a target other than 64-bit
Linux on x86-64 or aarch64, where the command is not built, with one line.
The command makes no cell-unstopped and no bind.lock.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Budget {
    pub(super) fio_s: u64,
    pub(super) fio: Duration,
    pub(super) judge: Duration,
    pub(super) close: Duration,
    pub(super) reads: Duration,
    pub(super) last: Duration,
    pub(super) end: Duration,
}

struct Bounds {
    fio: Instant,
    judge: Instant,
    close: Instant,
    reads: Instant,
    last: Instant,
    end: Instant,
}

struct Admitted {
    opened: Opened,
    kind: String,
    read: Workload,
    workload: Vec<u8>,
    workload_sha256: String,
    job_sha256: String,
    targets: Option<(Vec<u8>, String)>,
    expected: Vec<&'static str>,
    image: Image,
    top: PathBuf,
    state: State,
    need: Need,
    bounds: Bounds,
    starts: Starts,
}

type Closed = (String, Collected);
type Unstepped = (String, Option<Arc<Pair>>);
type Made<'m> = &'m dyn Fn(Vec<u8>) -> io::Result<Taken>;

struct Pair {
    samples: Result<Taken, String>,
    receipt: Result<Taken, String>,
}

enum Left {
    Collected(Box<Collected>),
    Unread,
    Unknown,
}

enum Unpublished {
    Refused(String),
    /// The publication is refused, and its thread then read no entry at the record's name, at
    /// the staging name and at the `.withdrawn` name of each.
    Vacant(String),
    Unsure(String),
}

pub(super) fn timed_s(workload: &Workload) -> u64 {
    let steady = workload.steady_s().saturating_mul(3);
    steady.saturating_add(workload.saturation_s().saturating_mul(2))
}

pub(super) fn prefill_s(workload: &Workload) -> u64 {
    workload.volume_gib().div_ceil(PREFILL_GIB_PER_S)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Need {
    pub(super) prefill_s: u64,
    pub(super) timed_s: u64,
}

impl Need {
    pub(super) fn of(workload: &Workload) -> Need {
        Need {
            prefill_s: prefill_s(workload),
            timed_s: timed_s(workload),
        }
    }

    pub(super) fn total_s(self) -> u64 {
        self.prefill_s.saturating_add(self.timed_s)
    }

    fn stated(self) -> String {
        format!(
            "the {} s of the prefill and the {} s of the workload's timed sections",
            self.prefill_s, self.timed_s
        )
    }
}

pub(super) fn admissible(limit_s: u64, need: Need) -> Result<(), String> {
    let least = RESERVE_S.saturating_add(need.total_s());
    match limit_s > least {
        true => Ok(()),
        false => Err(format!(
            "KESTRIKE_CELL_LIMIT_S of {limit_s} is not above {least}, the sum of {RESERVE_S}, \
             {}: fio-run gets the seconds left of the limit less {RESERVE_S}",
            need.stated()
        )),
    }
}

pub(super) fn budget(limit_s: u64, spent: Duration, need: Need) -> Result<Budget, String> {
    let end = Duration::from_secs(limit_s);
    let fio_s = end
        .saturating_sub(spent)
        .as_secs()
        .saturating_sub(RESERVE_S);
    if fio_s < need.total_s() {
        return Err(format!(
            "KESTRIKE_CELL_LIMIT_S of {limit_s} leaves fio-run {fio_s} s at the admission's end, \
             below {} together: fio-run gets the seconds left of the limit less {RESERVE_S}",
            need.stated()
        ));
    }
    let close = end.saturating_sub(Duration::from_secs(CLOSE_S));
    let judge = close.saturating_sub(Duration::from_secs(STOP_S));
    let fio = judge.saturating_sub(Duration::from_secs(JUDGE_S + OVERHEAD_S));
    let last = end.saturating_sub(SAID);
    Ok(Budget {
        fio_s,
        fio,
        judge,
        close,
        reads: last.saturating_sub(Duration::from_secs(PUBLISH_S)),
        last,
        end,
    })
}

fn bounds(begun: Instant, budget: &Budget) -> Option<Bounds> {
    Some(Bounds {
        fio: begun.checked_add(budget.fio)?,
        judge: begun.checked_add(budget.judge)?,
        close: begun.checked_add(budget.close)?,
        reads: begun.checked_add(budget.reads)?,
        last: begun.checked_add(budget.last)?,
        end: begun.checked_add(budget.end)?,
    })
}

/// `left` is the time remaining until the supervisor's deadline.
pub(super) fn allowed(left: Duration, cap: u64) -> u64 {
    left.as_secs().saturating_sub(OVERHEAD_S).min(cap)
}

/// `left` is the time remaining until the bound of the step `name`.
pub(super) fn granted(
    name: &str,
    left: Duration,
    cap: u64,
    need: Option<Need>,
) -> Result<u64, String> {
    let seconds = allowed(left, cap);
    if seconds == 0 {
        return Err(format!(
            "{name} is not started: no second of the limit is left for it at its start"
        ));
    }
    match need.filter(|need| seconds < need.total_s()) {
        None => Ok(seconds),
        Some(need) => Err(format!(
            "{name} is not started: {seconds} s of the limit are left for it at its start, \
             below {} together",
            need.stated()
        )),
    }
}

fn written(out: &mut File, bytes: &[u8], watch: &Watch) -> io::Result<()> {
    let mut rest = bytes;
    while !rest.is_empty() {
        watch.open()?;
        match out.write(rest) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(count) => rest = rest.get(count..).unwrap_or_default(),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                let mut asked = libc::pollfd {
                    fd: out.as_raw_fd(),
                    events: libc::POLLOUT,
                    revents: 0,
                };
                // SAFETY: `asked` is one `pollfd` that outlives the call, and the count passed
                // is 1.
                if unsafe { libc::poll(&mut asked, 1, POLL_MS) } < 0 {
                    let failed = io::Error::last_os_error();
                    if failed.kind() != io::ErrorKind::Interrupted {
                        return Err(failed);
                    }
                }
            }
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

fn said_to(err: io::Result<OwnedFd>, line: String, end: Option<Instant>) {
    let now = Instant::now();
    let cutoff = now.checked_add(SAID).unwrap_or(now);
    let cutoff = end.map_or(cutoff, |end| end.min(cutoff));
    if let Ok(owned) = err {
        let mut err = File::from(owned);
        let _ = within(cutoff, &|| false, None, move |watch| {
            written(&mut err, line.as_bytes(), watch)
        });
    }
}

fn standard_error() -> io::Result<OwnedFd> {
    io::stderr().as_fd().try_clone_to_owned()
}

pub(super) fn said(line: String, end: Option<Instant>) {
    said_to(standard_error(), line, end);
}

fn printed(
    out: io::Result<OwnedFd>,
    lines: Vec<u8>,
    last: Instant,
    interrupt: &'static Interrupt,
) -> Result<(), String> {
    let mut out = File::from(out.map_err(|error| error.to_string())?);
    unsignalled(last, interrupt, move |watch| {
        written(&mut out, &lines, watch)
    })
}

fn unsignalled(
    last: Instant,
    interrupt: &'static Interrupt,
    write: impl FnOnce(&Watch) -> io::Result<()> + Send + 'static,
) -> Result<(), String> {
    let arrived = || Some(format!("signal {} arrived", interrupt.recorded()?));
    if let Some(reason) = arrived() {
        return Err(reason);
    }
    if Instant::now() >= last {
        return Err(format!(
            "the write of the lines did not start ahead of the last {} s of \
             KESTRIKE_CELL_LIMIT_S",
            SAID.as_secs()
        ));
    }
    let stop = || interrupt.recorded().is_some();
    let written = within(last, &stop, Some(interrupt), write);
    if let Some(reason) = arrived() {
        return Err(reason);
    }
    match written {
        Ok(Ok(())) if Instant::now() > last => Err(format!(
            "the last line was written in the last {} s of KESTRIKE_CELL_LIMIT_S",
            SAID.as_secs()
        )),
        Ok(written) => written.map_err(|error| error.to_string()),
        Err(Unfinished::Late) => Err(format!(
            "standard output takes no byte ahead of the last {} s of KESTRIKE_CELL_LIMIT_S",
            SAID.as_secs()
        )),
        Err(cause) => Err(unfinished("the write of the lines", cause)),
    }
}

fn at(name: &str) -> String {
    format!("./{name}")
}

fn read(args: &[OsString]) -> Result<Inputs, String> {
    match args.is_empty() {
        true => Inputs::read(&|name| std::env::var_os(name)),
        false => Err("the command takes no argument".to_owned()),
    }
}

fn unfit(device: &str) -> String {
    format!("KESTRIKE_CELL_DEVICE {device:?} names neither a block device nor a regular file")
}

fn standing(inputs: &Inputs) -> Result<(), String> {
    let program = fs::metadata(inputs.fio())
        .map_err(|error| format!("KESTRIKE_CELL_FIO {:?}: {error}", inputs.fio()))?;
    if !program.is_file() || program.mode() & 0o111 == 0 {
        return Err(format!(
            "KESTRIKE_CELL_FIO {:?} is no executable regular file",
            inputs.fio()
        ));
    }
    let device = fs::metadata(inputs.device())
        .map_err(|error| format!("KESTRIKE_CELL_DEVICE {:?}: {error}", inputs.device()))?;
    match device.is_file() || device.file_type().is_block_device() {
        true => Ok(()),
        false => Err(unfit(inputs.device())),
    }
}

fn writable(device: &str, flushed: bool, sys: &Path) -> Result<Opened, String> {
    let opened = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(device);
    let held = opened.map_err(|error| {
        format!(
            "KESTRIKE_CELL_DEVICE {device:?} does not open for reading and writing, the access \
             fio's prefill takes: {error}"
        )
    })?;
    let status = held
        .metadata()
        .map_err(|error| format!("KESTRIKE_CELL_DEVICE {device:?}: {error}"))?;
    let kind = status.file_type();
    let opened = if kind.is_file() {
        Some(Opened::Regular {
            dev: status.dev(),
            ino: status.ino(),
        })
    } else {
        kind.is_block_device().then(|| Opened::Block {
            rdev: status.rdev(),
        })
    };
    identified(opened, flushed, sys, device)
}

pub(super) fn identified(
    opened: Option<Opened>,
    flushed: bool,
    sys: &Path,
    device: &str,
) -> Result<Opened, String> {
    match opened {
        Some(Opened::Block { rdev }) if !flushed => {
            unflushed(sys, device, rdev).map(|()| Opened::Block { rdev })
        }
        Some(opened) => Ok(opened),
        None => Err(unfit(device)),
    }
}

/// When `rates.raw_flush` is false, admission accepts a block device for durable-write timing
/// only if its write-cache report contains exactly `write through\n`. The report is
/// `queue/write_cache` of the device's directory below `sys`, or of the whole disk's directory
/// for a partition.
///
/// # Errors
///
/// Errors name `device` and the path checked. A failed partition check or report read includes
/// the I/O error; a cache-mode mismatch includes the text read from the report.
pub(super) fn unflushed(sys: &Path, device: &str, rdev: u64) -> Result<(), String> {
    let node = sys.join(format!(
        "dev/block/{}:{}",
        libc::major(rdev),
        libc::minor(rdev)
    ));
    let needs = format!(
        "rates.raw_flush of the workload is false, and a run that flushes no write times \
         durable writes only where that report, the kernel's reading of the cache as the \
         device's driver set it, reads {THROUGH:?}"
    );
    let unread = |path: &Path, error: io::Error| {
        format!(
            "KESTRIKE_CELL_DEVICE {device:?}: its write-cache report {path:?} does not read: \
             {error}; {needs}"
        )
    };
    let part = node.join("partition");
    let disk = match part.try_exists() {
        Ok(true) => node.join(".."),
        Ok(false) => node,
        Err(error) => return Err(unread(&part, error)),
    };
    let report = disk.join("queue/write_cache");
    let mut held = String::new();
    File::open(&report)
        .and_then(|file| file.take(REPORT_MAX_BYTES).read_to_string(&mut held))
        .map_err(|error| unread(&report, error))?;
    match held.strip_suffix('\n') == Some(THROUGH) {
        true => Ok(()),
        false => Err(format!(
            "KESTRIKE_CELL_DEVICE {device:?}: its write-cache report {report:?} holds {held:?}; \
             {needs}"
        )),
    }
}

fn shown(output: &[u8]) -> String {
    let (head, rest) = output.split_at(output.len().min(SHOWN_MAX_BYTES));
    let head = String::from_utf8_lossy(head);
    match rest.len() {
        0 => format!("{head:?}"),
        more => format!("{head:?} and {more} bytes more"),
    }
}

pub(super) fn taken(fio: &str, output: &[u8]) -> Result<(), String> {
    match output.strip_suffix(b"\n") == Some(RELEASE.as_bytes()) {
        true => Ok(()),
        false => Err(format!(
            "KESTRIKE_CELL_FIO {fio:?} answers --version with {}, and the judge takes the fio \
             that answers with the one line {RELEASE:?}",
            shown(output)
        )),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Probe {
    #[default]
    Idle,
    Live,
    Shut,
}

#[derive(Default)]
struct Asked {
    probe: Probe,
    refusal: Option<String>,
}

#[derive(Default)]
pub(super) struct Asking(Mutex<Asked>);

impl Asking {
    fn begun(&self) -> bool {
        let mut asked = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        match asked.probe {
            Probe::Shut => false,
            Probe::Idle | Probe::Live => {
                asked.probe = Probe::Live;
                true
            }
        }
    }

    fn ended(&self, refusal: Option<&String>) {
        let mut asked = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if asked.probe == Probe::Live {
            asked.probe = Probe::Idle;
            asked.refusal = refusal.cloned();
        }
    }

    pub(super) fn shut_unless_live(&self) -> bool {
        let mut asked = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        match asked.probe {
            Probe::Live => false,
            Probe::Idle | Probe::Shut => {
                asked.probe = Probe::Shut;
                true
            }
        }
    }

    fn refusal(&self) -> Option<String> {
        let asked = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        asked.refusal.clone()
    }
}

pub(super) fn released(
    fio: &str,
    home: &str,
    watch: &Watch,
    asking: &Asking,
) -> Result<(), String> {
    let name = "the fio that states its release";
    let named = |reason: String| format!("KESTRIKE_CELL_FIO {fio:?}: {reason}");
    if !asking.begun() {
        return Err(named(format!(
            "{name} is not started: the command left the admission"
        )));
    }
    let asked = || {
        watch
            .open()
            .map_err(|error| format!("{name} is not started: {error}"))?;
        if let Some(signal) = INTERRUPT.recorded() {
            return Err(format!(
                "{name} is not started: signal {signal} arrived ahead of its start"
            ));
        }
        let cutoff = watch.cutoff();
        let own = Instant::now().checked_add(Duration::from_secs(RELEASE_S));
        let bound = own.map_or(cutoff, |own| own.min(cutoff));
        children::asked(fio, "--version", home, name, (bound, &INTERRUPT), &ASKED)
    };
    let answered = asked();
    asking.ended(answered.as_ref().err());
    taken(fio, &answered.map_err(named)?)
}

fn held<T: Send + 'static>(
    what: &str,
    cutoff: Instant,
    stop: &dyn Fn() -> bool,
    work: impl FnOnce(&Watch) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    within(cutoff, stop, None, work).map_err(|cause| unfinished(what, cause))?
}

fn admitted(top: &Path, inputs: &Arc<Inputs>, begun: Instant) -> Result<Admitted, String> {
    if inputs.limit_s() <= RESERVE_S {
        return Err(format!(
            "KESTRIKE_CELL_LIMIT_S of {} leaves fio no second: fio-run gets the seconds left of \
             it less {RESERVE_S}",
            inputs.limit_s()
        ));
    }
    process::install_handlers()
        .map_err(|error| format!("the signal handlers are not installed: {error}"))?;
    process::refuse_ignored_sigchld()?;
    let ignored = children::ignored(libc::SIGTERM)
        .map_err(|error| format!("SIGTERM's disposition cannot be read: {error}"))?;
    if ignored {
        return Err(
            "SIGTERM is ignored at the command's start, so a supervisor would take no stop \
             from the command"
                .to_owned(),
        );
    }
    process::pidfd(std::process::id())
        .map_err(|error| format!("the kernel opens no process descriptor: {error}"))?;
    children::adopting()
        .map_err(|error| format!("the command is made no child subreaper: {error}"))?;
    let cutoff = begun
        .checked_add(Duration::from_secs(inputs.limit_s() - RESERVE_S))
        .ok_or("the monotonic clock cannot hold KESTRIKE_CELL_LIMIT_S from the command's start")?;
    let (top, inputs) = (top.to_owned(), Arc::clone(inputs));
    let stop = || INTERRUPT.recorded().is_some();
    let asking = Arc::new(Asking::default());
    let probe = Arc::clone(&asking);
    let admitted = within(cutoff, &stop, None, move |watch| {
        surveyed(&top, &inputs, begun, watch, &probe)
    });
    admitted.unwrap_or_else(|cause| Err(settled(&asking, unfinished("the admission", cause))))
}

fn settled(asking: &Asking, reason: String) -> String {
    let wait = ASKED.term.saturating_add(ASKED.kill);
    let now = Instant::now();
    let bound = now.checked_add(wait).unwrap_or(now);
    let idle = until(bound, &|| false, || {
        Ok(asking.shut_unless_live().then_some(()))
    });
    match idle {
        Ok(Some(())) => match asking.refusal() {
            Some(refusal) => format!("{reason}; {refusal}"),
            None => reason,
        },
        _ => format!(
            "{reason}; the fio that states its release may still run: the admission's thread \
             did not end its stop within {} s",
            wait.as_secs()
        ),
    }
}

fn surveyed(
    top: &Path,
    inputs: &Inputs,
    begun: Instant,
    watch: &Watch,
    asking: &Asking,
) -> Result<Admitted, String> {
    let childless = children::childless()
        .map_err(|error| format!("the command's children cannot be read: {error}"))?;
    if !childless {
        return Err(
            "the command holds a child that runs at its start: it waits for every child of \
             its own, so it starts with none"
                .to_owned(),
        );
    }
    let named = |path: &str, reason: String| format!("{path:?}: {reason}");
    let path = inputs.workload();
    let workload =
        state::file(Path::new(path), FILE_MAX_BYTES).map_err(|reason| named(path, reason))?;
    let read = Workload::read(&workload).map_err(|refusal| named(path, refusal.to_string()))?;
    let job = fio::job_file(&read).map_err(|refusal| named(path, refusal.to_string()))?;
    let span = u128::from(read.volume_gib()) << 30;
    if u128::from(inputs.bytes()) != span {
        return Err(format!(
            "KESTRIKE_CELL_BYTES is {} and the span of {path:?}, sizes.volume_gib * 2^30, is \
             {span}: fio's prefill writes the whole span",
            inputs.bytes()
        ));
    }
    let need = Need::of(&read);
    admissible(inputs.limit_s(), need)?;
    standing(inputs)?;
    let (targets, expected) = match inputs.targets() {
        Some(path) => {
            let bytes = state::file(Path::new(path), FILE_MAX_BYTES)
                .map_err(|reason| named(path, reason))?;
            let targets = Targets::read(&bytes, read.kind())
                .map_err(|refusal| named(path, refusal.to_string()))?;
            let named = |name: &&str| targets.holds(&format!("{}.{name}", read.kind()));
            let expected: Vec<&'static str> = fio::MEASURES.into_iter().filter(named).collect();
            if expected.is_empty() {
                return Err(format!(
                    "{path:?}: the targets file names no raw target of the kind {:?}, and a \
                     raw measure prints one line for each raw target the file names",
                    read.kind()
                ));
            }
            let digest = sha256::hex(&bytes);
            (Some((bytes, digest)), expected)
        }
        None => (None, fio::MEASURES.to_vec()),
    };
    let locked = Locked::of(Path::new(inputs.state()))?;
    let opened = writable(inputs.device(), read.raw_flush(), Path::new(SYS))?;
    released(inputs.fio(), &locked.home(), watch, asking)?;
    let top = std::path::absolute(top)
        .map_err(|error| format!("the top {top:?} gives no absolute path: {error}"))?;
    let state = locked.probed(&|| watch.open())?;
    let image = Image::of(Path::new(inputs.tools()))?;
    let budget = budget(inputs.limit_s(), begun.elapsed(), need)?;
    let bounds = bounds(begun, &budget)
        .ok_or("the monotonic clock cannot hold KESTRIKE_CELL_LIMIT_S from the command's start")?;
    if let Some(signal) = INTERRUPT.recorded() {
        return Err(format!("signal {signal} arrived ahead of the run"));
    }
    Ok(Admitted {
        opened,
        kind: read.kind().to_owned(),
        workload_sha256: read.sha256().to_owned(),
        job_sha256: sha256::hex(job.as_bytes()),
        need,
        read,
        workload,
        targets,
        expected,
        image,
        top,
        state,
        bounds,
        starts: Starts::default(),
    })
}

impl Admitted {
    fn facts<'f>(&'f self, inputs: &'f Inputs) -> Facts<'f> {
        Facts {
            inputs,
            kind: &self.kind,
            tools_sha256: self.image.sha256(),
            workload_sha256: &self.workload_sha256,
            targets_sha256: self.targets.as_ref().map(|(_, digest)| digest.as_str()),
        }
    }

    fn sealed(
        &self,
        name: &str,
        limit: u64,
        go: state::Go<'_>,
        made: Made<'_>,
    ) -> Result<Taken, String> {
        let bytes = self.state.read(name, limit, go)?;
        let unmade = |error: io::Error| format!("{name}: its sealed copy is not made: {error}");
        go().and_then(|()| made(bytes)).map_err(unmade)
    }

    fn given(&self, watch: &Watch) -> Pair {
        let go = || watch.open();
        Pair {
            samples: self.sealed(SAMPLES, OUTPUT_MAX_BYTES, &go, &Taken::of),
            receipt: self.sealed(RECEIPT, FILE_MAX_BYTES, &go, &Taken::of),
        }
    }

    /// When `given` is `Some(Ok(taken))`, `last` accepts the final bytes of `name` only if they
    /// match the bytes sealed for the judge.
    fn last(
        &self,
        name: &str,
        limit: u64,
        given: Option<&Result<Taken, String>>,
        watch: &Watch,
    ) -> Result<Vec<u8>, String> {
        let given = match given {
            Some(Err(reason)) => return Err(reason.clone()),
            Some(Ok(taken)) => Some(taken),
            None => None,
        };
        let read = self.state.read(name, limit, &|| watch.open())?;
        match given {
            Some(taken) if taken.bytes() != read => Err(format!(
                "{name} holds other bytes at the run's end than the judge was given"
            )),
            _ => Ok(read),
        }
    }

    fn collected(
        &self,
        inputs: &Inputs,
        pair: Option<&Pair>,
        watch: &Watch,
    ) -> (Collected, Result<(), String>) {
        let (output, job) = (at(SAMPLES), at(JOB));
        let held = Held {
            opened: self.opened,
            workload: &self.read,
            job_sha256: &self.job_sha256,
            device: inputs.device(),
            fio: inputs.fio(),
            output: &output,
            job: &job,
        };
        let given = pair.map(|pair| (&pair.samples, &pair.receipt)).unzip();
        let samples = self.last(SAMPLES, OUTPUT_MAX_BYTES, given.0, watch);
        let receipt = self.last(RECEIPT, FILE_MAX_BYTES, given.1, watch);
        Collected::of(
            samples.as_deref().map_err(String::clone),
            receipt.as_deref().map_err(String::clone),
            &held,
        )
    }

    fn copied(&self, name: &str, bytes: &[u8], digest: &str, watch: &Watch) -> Result<(), String> {
        match self.state.copy(name, bytes, &|| watch.open())? == digest {
            true => Ok(()),
            false => Err(format!(
                "{name} holds another digest than the file admitted"
            )),
        }
    }

    fn copies(&self, watch: &Watch) -> Result<(), String> {
        self.copied(WORKLOAD, &self.workload, &self.workload_sha256, watch)?;
        match &self.targets {
            Some((bytes, digest)) => self.copied(TARGETS, bytes, digest, watch),
            None => Ok(()),
        }
    }

    fn unchanged(&self, name: &str, digest: &str, watch: &Watch) -> Result<(), String> {
        match sha256::hex(&self.state.read(name, FILE_MAX_BYTES, &|| watch.open())?) == digest {
            true => Ok(()),
            false => Err(format!(
                "{name} holds other bytes behind the run than the run admitted"
            )),
        }
    }

    fn kept(&self, lines: &[u8], watch: &Watch) -> Result<usize, String> {
        let measures = record::lines(lines, &self.kind, &self.expected)?;
        self.unchanged(WORKLOAD, &self.workload_sha256, watch)?;
        if let Some((_, digest)) = &self.targets {
            self.unchanged(TARGETS, digest, watch)?;
        }
        self.unchanged(JOB, &self.job_sha256, watch)?;
        Ok(measures)
    }

    fn closing(
        &self,
        inputs: &Inputs,
        lines: &[u8],
        pair: &Pair,
        watch: &Watch,
    ) -> Result<Closed, (String, Left)> {
        let measures = self
            .kept(lines, watch)
            .map_err(|reason| (reason, Left::Unread))?;
        let (collected, bound) = self.collected(inputs, Some(pair), watch);
        let text = bound.and_then(|()| {
            record::text(&self.facts(inputs), &collected, Outcome::Judged(measures))
        });
        match text {
            Ok(text) => Ok((text, collected)),
            Err(reason) => Err((reason, Left::Collected(Box::new(collected)))),
        }
    }

    fn stepped(
        &self,
        name: &str,
        (cap, need): (u64, Option<Need>),
        bound: Instant,
        words: &[&OsStr],
        output: Output,
    ) -> Result<Vec<u8>, String> {
        if let Some(signal) = INTERRUPT.recorded() {
            return Err(format!(
                "signal {signal} arrived ahead of the start of {name}"
            ));
        }
        let left = bound.saturating_duration_since(Instant::now());
        let seconds = granted(name, left, cap, need)?;
        let step = Step {
            name,
            seconds,
            words,
            output,
        };
        let home = self.state.home();
        let held = (bound, &INTERRUPT);
        let (image, starts) = (&self.image, &self.starts);
        let started = children::started(image, &self.top, &home, &step, held, &PATIENCE, starts)?;
        match children::ended(started, bound, &INTERRUPT, &PATIENCE)? {
            (0, kept) => Ok(kept),
            (TIMED_OUT, _) => Err(format!("{name} passed its {seconds} s and was stopped")),
            (code, _) => Err(format!("{name} ended with exit {code}")),
        }
    }
}

struct Run {
    inputs: Arc<Inputs>,
    admitted: Arc<Admitted>,
    err: fn() -> io::Result<OwnedFd>,
    /// The sync of the state directory behind the record's link and behind its withdrawal.
    synced: fn(&File) -> io::Result<()>,
}

impl Run {
    fn say(&self, reason: &str) {
        let end = Some(self.admitted.bounds.end);
        said_to((self.err)(), format!("{NAME}: {reason}\n"), end);
    }

    fn held<T: Send + 'static>(
        &self,
        what: &str,
        cutoff: Instant,
        work: impl FnOnce(&Admitted, &Inputs, &Watch) -> Result<T, String> + Send + 'static,
    ) -> Result<T, String> {
        let (admitted, inputs) = (Arc::clone(&self.admitted), Arc::clone(&self.inputs));
        let work = move |watch: &Watch| work(&admitted, &inputs, watch);
        held(what, cutoff, &|| false, work)
    }

    fn collected(&self) -> Result<(), String> {
        let (admitted, inputs) = (&self.admitted, &self.inputs);
        let bounds = &admitted.bounds;
        let copies = "the write of the admitted copies";
        self.held(copies, bounds.fio, |admitted, _, watch| {
            admitted.copies(watch)
        })?;
        let (workload, job) = (at(WORKLOAD), at(JOB));
        let (samples, receipt) = (at(SAMPLES), at(RECEIPT));
        let run = [
            "fio-run",
            "--workload",
            &workload,
            "--device",
            inputs.device(),
            "--fio",
            inputs.fio(),
            "--job",
            &job,
            "--output",
            &samples,
            "--receipt",
            &receipt,
        ]
        .map(OsStr::new);
        let fio = (u64::MAX, Some(admitted.need));
        admitted.stepped("fio-run", fio, bounds.fio, &run, Output::Passed)?;
        Ok(())
    }

    fn judged(&self, pair: &Pair) -> Result<Vec<u8>, String> {
        let admitted = &self.admitted;
        let (samples, receipt) = match (&pair.samples, &pair.receipt) {
            (Ok(samples), Ok(receipt)) => (samples.path(), receipt.path()),
            (Err(reason), _) | (_, Err(reason)) => return Err(reason.clone()),
        };
        let (workload, targets) = (at(WORKLOAD), at(TARGETS));
        let mut judge = vec![
            "fio",
            "--workload",
            &workload,
            "--output",
            &samples,
            "--receipt",
            &receipt,
        ];
        if admitted.targets.is_some() {
            judge.extend(["--targets", &targets]);
        }
        let judge: Vec<&OsStr> = judge.into_iter().map(OsStr::new).collect();
        let bound = admitted.bounds.judge;
        admitted.stepped("the judge", (JUDGE_S, None), bound, &judge, Output::Kept)
    }

    fn stepped(&self) -> Result<(Vec<u8>, Arc<Pair>), Unstepped> {
        self.collected().map_err(|reason| (reason, None))?;
        let read = "the read of the samples and the receipt for the judge";
        let given = self.held(read, self.admitted.bounds.judge, |admitted, _, watch| {
            Ok(admitted.given(watch))
        });
        let pair = Arc::new(given.map_err(|reason| (reason, None))?);
        match self.judged(&pair) {
            Ok(lines) => Ok((lines, pair)),
            Err(reason) => Err((reason, Some(pair))),
        }
    }

    fn closed(&self, lines: &[u8], pair: &Arc<Pair>) -> Result<Closed, Left> {
        let bounds = &self.admitted.bounds;
        let failed = |reason: String, left: Left| {
            self.say(&reason);
            left
        };
        let late = || {
            format!(
                "the command reached the last {CLOSE_S} s of KESTRIKE_CELL_LIMIT_S ahead of its \
                 record"
            )
        };
        if Instant::now() >= bounds.close {
            return Err(failed(late(), Left::Unread));
        }
        let (kept, given) = (lines.to_vec(), Arc::clone(pair));
        let read = "the read of the run's files";
        let closing = self.held(read, bounds.close, move |admitted, inputs, watch| {
            Ok(admitted.closing(inputs, &kept, &given, watch))
        });
        let (text, collected) = match closing {
            Ok(Ok(closed)) => closed,
            Ok(Err((reason, left))) => return Err(failed(reason, left)),
            Err(reason) => return Err(failed(reason, Left::Unknown)),
        };
        if let Some(signal) = INTERRUPT.recorded() {
            let reason = format!("signal {signal} arrived ahead of the record");
            return Err(failed(reason, Left::Collected(Box::new(collected))));
        }
        match Instant::now() >= bounds.close {
            true => Err(failed(late(), Left::Collected(Box::new(collected)))),
            false => Ok((text, collected)),
        }
    }

    fn refusal(
        &self,
        left: Left,
        read: impl FnOnce(&Admitted, &Inputs, &Watch) -> Collected + Send + 'static,
    ) -> (Collected, Option<String>) {
        let what = "the read of the refused run's files";
        match left {
            Left::Collected(collected) => (*collected, None),
            Left::Unknown => (Collected::default(), None),
            Left::Unread => {
                let reads = self.admitted.bounds.reads;
                let collected = self.held(what, reads, move |admitted, inputs, watch| {
                    Ok(read(admitted, inputs, watch))
                });
                match collected {
                    Ok(collected) => (collected, None),
                    Err(reason) => (Collected::default(), Some(reason)),
                }
            }
        }
    }

    fn published(
        &self,
        text: impl FnOnce(&Admitted, &Inputs) -> Result<String, String> + Send + 'static,
        heard: Option<&'static Interrupt>,
    ) -> Result<(), Unpublished> {
        let (admitted, inputs) = (Arc::clone(&self.admitted), Arc::clone(&self.inputs));
        let synced = self.synced;
        let publish = move |watch: &Watch| {
            let text = text(&admitted, &inputs).map_err(|reason| (reason, false))?;
            let (state, go) = (&admitted.state, || watch.open());
            let published = state.published(RECORD, text.as_bytes(), &synced, &go);
            published.map_err(|reason| {
                let vacant = go().and_then(|()| state.vacant(RECORD));
                (reason, vacant.unwrap_or(false))
            })
        };
        match within(self.admitted.bounds.last, &|| false, heard, publish) {
            Ok(Ok(())) => Ok(()),
            Ok(Err((reason, true))) => Err(Unpublished::Vacant(reason)),
            Ok(Err((reason, false))) => Err(Unpublished::Refused(reason)),
            Err(Unfinished::Unstarted(error)) => Err(Unpublished::Refused(format!(
                "no thread writes it: {error}"
            ))),
            Err(cause) => Err(Unpublished::Unsure(format!(
                "{}, so {RECORD} may stand",
                unfinished("its publication", cause)
            ))),
        }
    }

    fn refused(&self, left: Left, pair: Option<Arc<Pair>>) -> u8 {
        self.refused_by(left, move |admitted, inputs, watch| {
            admitted.collected(inputs, pair.as_deref(), watch).0
        })
    }

    fn refused_by(
        &self,
        left: Left,
        read: impl FnOnce(&Admitted, &Inputs, &Watch) -> Collected + Send + 'static,
    ) -> u8 {
        let (collected, unread) = self.refusal(left, read);
        let text = move |admitted: &Admitted, inputs: &Inputs| {
            record::refusal(&admitted.facts(inputs), &collected)
        };
        let published = self.published(text, None);
        if let Some(reason) = unread {
            self.say(&reason);
        }
        if let Err(
            Unpublished::Refused(reason)
            | Unpublished::Vacant(reason)
            | Unpublished::Unsure(reason),
        ) = published
        {
            self.say(&format!("{RECORD} is not published: {reason}"));
        }
        1
    }

    fn superseded(&self, reason: &str, collected: Collected, pair: Arc<Pair>) -> u8 {
        let code = self.refused(Left::Collected(Box::new(collected)), Some(pair));
        self.say(&format!("{RECORD} of exit 0 is not published: {reason}"));
        code
    }

    /// `recorded` publishes `text`, the record of exit 0, and returns `None` once it stands.
    /// Where that publication is refused behind a signal recorded on `heard`, or with no entry
    /// left at the record's name, at the staging name and at the `.withdrawn` name of each,
    /// `recorded` publishes the record of exit 1 in its place. Every refusal returns the
    /// command's exit.
    fn recorded(
        &self,
        text: String,
        collected: Collected,
        pair: Arc<Pair>,
        heard: &'static Interrupt,
    ) -> Option<u8> {
        let formed = move |_: &Admitted, _: &Inputs| Ok(text);
        match self.published(formed, Some(heard)) {
            Ok(()) => None,
            Err(Unpublished::Vacant(reason)) => Some(self.superseded(&reason, collected, pair)),
            Err(Unpublished::Refused(reason)) if heard.recorded().is_some() => {
                Some(self.superseded(&reason, collected, pair))
            }
            Err(Unpublished::Refused(reason) | Unpublished::Unsure(reason)) => {
                self.say(&format!("{RECORD} is not published: {reason}"));
                Some(1)
            }
        }
    }

    fn printed(&self, lines: Vec<u8>) -> Result<(), String> {
        let out = io::stdout().as_fd().try_clone_to_owned();
        printed(out, lines, self.admitted.bounds.last, &INTERRUPT)
    }

    fn finished(&self) -> u8 {
        let bounds = &self.admitted.bounds;
        let stepped = self.stepped().map_err(|(reason, pair)| {
            self.say(&reason);
            pair
        });
        let alone = match children::alone(
            bounds.close,
            &INTERRUPT,
            (SETTLE, STOP),
            &self.admitted.starts,
        ) {
            Ok(0) => true,
            Ok(count) => {
                self.say(&format!(
                    "the command waited for the processes the run left behind its steps, \
                     {count} in number, and none of them runs"
                ));
                true
            }
            Err(reason) => {
                self.say(&reason);
                false
            }
        };
        for reason in self.admitted.starts.unstopped() {
            self.say(&reason);
        }
        let (lines, pair) = match (stepped, alone) {
            (Ok(stepped), true) => stepped,
            (Err(pair), true) => return self.refused(Left::Unread, pair),
            (Ok((_, pair)), false) => return self.refused(Left::Unknown, Some(pair)),
            (Err(pair), false) => return self.refused(Left::Unknown, pair),
        };
        let (text, collected) = match self.closed(&lines, &pair) {
            Ok(closed) => closed,
            Err(left) => return self.refused(left, Some(pair)),
        };
        if let Some(code) = self.recorded(text, collected, pair, &INTERRUPT) {
            return code;
        }
        match self.printed(lines) {
            Ok(()) => 0,
            Err(reason) => {
                self.say(&format!(
                    "the lines are not written whole inside the limit with no signal recorded: \
                     {reason}; {RECORD} states exit 0"
                ));
                1
            }
        }
    }
}

pub(super) fn helped(usage: &str) -> u8 {
    match writeln!(io::stdout(), "{usage}") {
        Ok(()) => 0,
        Err(error) => {
            let reason = format!("the usage text is not written whole: {error}");
            said(format!("{NAME}: {reason}\n"), None);
            1
        }
    }
}

pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let begun = Instant::now();
    children::owner_unmasked();
    if let Err(error) = crate::stream::catch_file_size_signal() {
        let _ = crate::stream::block_file_size_signal();
        said(format!("{NAME}: SIGXFSZ is not caught: {error}\n"), None);
        return 1;
    }
    if let Some((first, rest)) = args.split_first()
        && let Some(word) = disk::Word::ALL
            .into_iter()
            .find(|word| first == word.name())
    {
        return disk::run(word, rest, begun);
    }
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    let inputs = match input::admit(os, arch, args, read) {
        Ok(inputs) => Arc::new(inputs),
        Err(_) if input::helps(os, arch, args) => {
            return helped(USAGE);
        }
        Err(reason) => {
            said(input::fault(NAME, USAGE, args, &reason), None);
            return 2;
        }
    };
    match admitted(top, &inputs, begun) {
        Ok(admitted) => {
            let run = Run {
                inputs,
                admitted: Arc::new(admitted),
                err: standard_error,
                synced: File::sync_all,
            };
            run.finished()
        }
        Err(reason) => {
            said(format!("{NAME}: {reason}\n"), None);
            1
        }
    }
}

#[cfg(test)]
#[path = "run_tests.rs"]
mod tests;
