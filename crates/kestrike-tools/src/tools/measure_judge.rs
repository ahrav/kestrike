//! `measure-judge fio --workload FILE --output OUTPUT` judges a raw fio output against FILE and
//! prints `MEASURE` lines. `fio-run` starts fio with the derived fio-job text and publishes a
//! receipt of form 1 that binds the output to that run, and `measure-judge fio --targets` admits a
//! raw output only with such a receipt. `RunReceipt::text` prints the members of `RECEIPT_KEYS`
//! and `DEVICE_KEYS` in that order, and `RunReceipt::read` takes them in any order.

use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::measure::fio::{self, Devices};
use crate::measure::input::{self, O_NOCTTY, O_NONBLOCK, Unfilled};
use crate::measure::judge::{self, Verdict};
use crate::measure::reader::{self, Value};
use crate::measure::samples::{Roles, Samples};
use crate::measure::sha256;
use crate::measure::tape::quoted;
use crate::measure::targets::Targets;
use crate::measure::workload::{Shape, Workload};

pub const NAME: &str = "measure-judge";

const FILE_MAX_BYTES: u64 = 1 << 20;
const SAMPLES_MAX_BYTES: u64 = 1 << 33;
const OUTPUT_MAX_BYTES: u64 = 1 << 24;
const FORM: u64 = 1;

/// Opening an existing block device with `O_EXCL` alone requests exclusive access: the open fails
/// with `EBUSY` if a file system is mounted on the device or another descriptor holds exclusive
/// access to the device.
const O_EXCL: i32 = 0o200;

/// `O_PATH` obtains a path-only descriptor regardless of the target directory's read permissions.
const O_PATH: i32 = 0o10000000;
const O_DIRECTORY_AARCH64: i32 = 0o40000;
const O_DIRECTORY_X86_64: i32 = 0o200000;

/// The kernel follows at most 40 symbolic links in the resolution of one path.
const LINKS_MAX: usize = 40;

/// `MOUNTS` lists the mounts of the process's mount namespace, one line a mount, in the form of
/// proc(5).
const MOUNTS: &str = "/proc/self/mountinfo";
pub const MOUNTS_MAX_BYTES: u64 = 1 << 20;

/// `released` reads at most `RELEASE_MAX_BYTES` bytes of the file `RELEASE` and returns `Err` for
/// a release whose `(major, minor)` pair compares below `FLOOR`.
const RELEASE: &str = "/proc/sys/kernel/osrelease";
pub const RELEASE_MAX_BYTES: u64 = 65;
const FLOOR: (u32, u32) = (5, 8);

/// The `SigIgn:` line of `STATUS` holds the mask of the signals the process ignores, in
/// hexadecimal, with bit N - 1 for signal N; SIGCHLD is signal 17.
const STATUS: &str = "/proc/self/status";
const SIGCHLD_MASK: u64 = 1 << 16;

pub type Link = fn(&Path, &Path) -> io::Result<()>;
pub type DirectorySync = fn(&Path) -> io::Result<()>;
pub type Unlink = fn(&Path) -> io::Result<()>;
/// `StagedSync` makes the staged receipt's bytes durable ahead of the link.
pub type StagedSync = fn(&File) -> io::Result<()>;
/// `OutputSync` makes the output's bytes durable ahead of their read.
pub type OutputSync = fn(&File) -> io::Result<()>;

/// `Publication` supplies the file system calls that [`published`] and `withdrawn` use to publish
/// and withdraw receipts.
#[derive(Clone, Copy)]
pub struct Publication {
    pub link: Link,
    pub directory_sync: DirectorySync,
    pub unlink: Unlink,
    pub staged_sync: StagedSync,
}

impl Publication {
    pub const SYSTEM: Publication = Publication {
        link: |from, to| fs::hard_link(from, to),
        directory_sync: synced,
        unlink: |name| fs::remove_file(name),
        staged_sync: File::sync_all,
    };
}

const USAGE: &str = "usage: measure-judge samples --workload FILE --samples FILE [--targets FILE] [--gets]
       measure-judge samples --workload FILE --samples FILE --roles ROLES --shift N [--gets]
       measure-judge fio --workload FILE --output FILE [--receipt FILE] [--targets FILE]
       measure-judge fio-run --workload FILE --device PATH --fio PATH --job FILE --output FILE
                             --receipt FILE
       measure-judge fio-run --workload FILE --shape FILE --devices FILE --fio PATH --job FILE
                             --output FILE --receipt FILE
       measure-judge fio-shape --workload FILE --shape FILE --devices FILE --output FILE
                               [--receipt FILE]
       measure-judge --help
--help prints this text on standard output and exits 0, or 3 where that write returns an error.
A usage fault prints its cause and the usage lines of its subcommand on standard error.
On the measurement road this tool stands behind measure-trace and ahead of measure-raw:
docs/agents/tools.md, section The measurement road.
The raw- figures are fio's, each on fio's own clock: fio 3.32 times a read or a write from before
it submits the request until it reaps the completion. Under a
rate it does not count from the intended issue of an operation that starts late, and its lat_ns
holds no wait for a free slot of the queue depth. A raw latency line is fio's own percentile value,
which can stand outside the same object's lat_ns.min and lat_ns.max by a histogram bucket.
raw-read-rate and raw-write-rate take low and high from fio's bw_min and bw_max, which hold only
windows in which a byte completed. Under raw_flush every write job runs at depth 1. Each job of
write, the rated section, holds sync=dsync: fio opens DEVICE with O_DSYNC, and raw-write-p99 holds
the write from before its submission until fio reaps its O_DSYNC completion. That completion means
the data is durable only where three parties honor O_DSYNC: the file system, where DEVICE is a
regular file, the kernel's view of the device's write cache, and the storage behind the device;
measure-judge checks none of them. What O_DSYNC asks of a block device follows what the
kernel reads of the device's queue, its write cache and whether it takes forced unit access: a
write marked forced unit access on a device with a volatile cache that takes the mark, a cache
flush behind the write on one that takes no such mark, or the write alone on a device with no
volatile cache. For write, measure-judge fio requires sync=dsync in the reported job options,
sync.total_ios=0 and sync.lat_ns.N=0. These count explicit fio sync requests and their latency
samples; the judge reads no other member of that side, and fio's output holds no count of device
flushes. write-rate, which
holds no rate, holds fsync=1 and end_fsync=1: fio issues a sync behind each write and reports each
periodic one on the job's sync side. With fio 3.32 and libaio at depth 1 such a sync's lat_ns
counts from the issue stamp taken after the most recent write's io_submit returns until fio
records the completion after fsync returns. An end_fsync behind a last write that the deadline
left unsynced is neither counted nor timed there; its time stands in the write side's runtime, and
raw-write-rate holds the write and its sync.
read is capped at requests_per_second, read-large at the share of that rate its class's weight
gives, and write at requests_per_second times rates.miss_share, each cap rounded up to at least one
request a second; a section runs below its cap where the device is slower. A rated section, read
or write, of a split of several sizes is one job for each size: the job holds bs, the size, and
rate, the section's request cap times the size's percent of the split in bytes a second, rounded
up. fio paces a job of one size at rate / bs requests a second, so the section issues each size at
its share of the cap. The section's first job holds its name, and each of its jobs holds
group_reporting=1 and the section's depth, so a section of K sizes can hold K times that depth in
flight, and under raw_flush K writes at once. fio reports such a section as one entry: the
totals and the merged latency percentiles of its jobs, a job_runtime that is the sum of their run
times, a side's runtime that is the longest of theirs, the description of the first job as desc,
and the options of the last job. measure-judge fio holds that desc and those options; the options
of the section's other jobs are not in the output. The write
section is then one sequential stream for each size, each from the span's start. A rated section
of a split of one size is one job, paced in bytes at its request cap times that size.
measure-judge fio holds a rated section's requests to its request cap by a rule below. read-rate
and write-rate run with no cap, one job each, which draws its sizes by the split. write-rate of a
split of several sizes holds randseed=137, so a pass that begins again continues the draw of sizes
where the pass before it ended.
In a job that draws its sizes a block of L bytes starts only at an offset up to span - L; offsets
past that take a smaller size of the split. A timed write job of one size starts each block inside
the span and begins its pass again at the span's end, but fio holds a block's end to the length of
DEVICE alone. A size that divides the span ends each pass at the span's end; a size that leaves a
remainder can end the block behind a pass's whole blocks past the span on a longer DEVICE. So
fio-job and measure-judge fio refuse a split of several sizes in which the write job of a
size that leaves a remainder of the span could move the block behind a pass's whole blocks in
seconds * 1000 + 1 ms, the time in which fio issues the job's requests, at its rate plus 1 percent
and two blocks. The job moves whole blocks, so a bound in bytes that ends inside that block is
taken. The bound is an estimate from the job's pacing: no write of a taken job ends past the span
while fio paces the job. fio 3.32
handles SIGUSR1, its status signal, and runs on: the signal ends the sleep that paces a job, and
fio issues the job's next request ahead of its due time, so SIGUSR1 sent again and again lets such
a job write the block that ends past the span of a longer DEVICE. measure-judge fio-run starts fio
with SIGUSR1 blocked; fio changes no signal mask and its jobs inherit it, so the signal stays
pending. A run by hand starts fio with SIGUSR1 blocked as well, as in
  env --block-signal=USR1 fio ...
with the env of GNU coreutils 8.31 or later, or receives no SIGUSR1. SIGINT, SIGTERM and SIGQUIT
stay open: each ends the run, and a job that ends issues no request. The C library's own signals
are outside the mask: glibc unblocks its signals 32 and 33 where fio starts its first thread and
handles 33, and a signal 33 from another process ends a pacing sleep as SIGUSR1 does. No status
request sends it; during a run no process sends fio or its jobs a signal other than one that ends
the run. fio-job and measure-judge fio refuse a split block above
1/1024 of the span, a split whose sequential writes could hold more than 1 in 100 of a size the
span's end forced, a span above 2^63 - 1 bytes, the largest size fio reads, and a block above
2,147,418,112 bytes. They refuse a split of three or more sizes whose table for the check of a byte
total would hold more than 4,194,304 entries. The table holds (D - 1) * E + 1 entries, where D and
E are the largest and the second largest distance of a size from the least size, counted in steps
of the greatest common divisor of those distances. That rule takes every split of two sizes.
The rules of measure-judge fio were measured on fio 3.32, and an output of another release is
refused: its fio version reads exactly fio-3.32. For the rules below a section's run time is its
job_runtime where the section is one job. For a section of one job a size, of K jobs, it is
job_runtime - (K - 1) * (seconds * 1000 - 1) ms, the most one of the jobs ran where each other job
ran its seconds less 1 ms. A section's window is its run time, counted up to its seconds plus 1 ms.
One job's limit is seconds * 1000 + 1 ms with its driven side's longest request (lat_ns.max), for
write-rate under raw_flush the sync's longest latency as well, and 1 percent of its seconds. fio
runs a final sync of end_fsync=1 where its last request was no sync: behind a last write that no
sync followed, and behind a pass begun again whose first request the deadline cut off. That sync
stands inside the job's job_runtime and its write side's runtime and in no total_ios and no
lat_ns, so the output holds no time of its own for it. A count of syncs below the most the writes
and passes give leaves room for such a sync and does not show one. For write-rate under raw_flush
at such a count, one job's limit takes a further 1 percent of its seconds (seconds * 10 ms) as
that sync's allowance; at that most every sync of the job is counted and the limit stands as
stated. The allowance is a cutoff of the judge and no measure of a flush: a run whose run time
passes the limit is refused, though fio completed it, and a refused run prints no line.
measure-judge fio refuses, each by one rule:
- a rated section that moved more than its rate plus 1 percent and its slack over its window, and
  one that moved less than its rate less 1 percent and its
  slack over its seconds. The rate of a section of one job a size is the sum of its jobs' byte
  rates. The slack is two blocks of each size for a section of one job a size, one block for a byte
  rate over one size, and one request for a rate in requests: a job issues its first request at its
  start, and a job of such a section was seen to issue one more as its seconds ended. The
  under-rate bound refuses nothing where rate times seconds is below its slack;
- a section paced in bytes whose requests (total_ios) are above its request cap plus 1 percent and
  its slack over its window, or below its request cap
  less 1 percent and its slack over its seconds. That slack is two requests for each size of a
  section of one job a size and one request for one size. The rule holds a section's total: no
  single second's requests and no single size's;
- a timed section of K jobs, K being 1 for a section of one job, whose job_runtime is below
  K * (seconds * 1000 - 1) ms, or above K * (one job's limit - 1 ms); one whose side's runtime is
  0, above its run time plus 1 ms, or above one job's limit; and one whose job_runtime is above K
  times the sum of that runtime and 1 percent of its seconds;
- a timed job whose driven side, or the sync side of write-rate under raw_flush, reports a lat_ns
  whose min is above its max, whose mean is more than 1 ns below its min or more than 1 ns above
  its max, or whose max is above N times the mean less N - 1 times the min, plus 1 ns a sample for
  the rounding of the mean, or whose min, mean or max is above 0 where N is 0. lat_ns.mean is read
  in the six decimals that fio prints, and a mean in another form than digits, a point and six
  digits is refused. A latency maximum the judge uses as a grace is held to N times the mean less
  the minimum above the minimum, so on a side of many samples a runtime can be stretched inside
  that bound with three members of the summary changed; the check does not authenticate an output;
- a job with a side that reports a short or dropped transfer, or whose undriven side reports a
  request or a latency sample, a sync or a sync latency sample where it holds no fsync among them;
- a prefill whose requests do not give the span in 1 MiB blocks;
- a timed job whose driven side moved no request, and a job whose side reports a count of latency
  samples other than its requests;
- a rate job whose side holds no bandwidth sample;
- a job whose driven side lacks one of the three percentiles or holds them out of order; a driven
  side of one latency sample holds one value in its three percentiles; a sync side's percentiles
  are not judged;
- a timed side whose bytes do not fit its requests: requests times the block for a section of one
  block size, and for a split a total other than a sum of exactly as many of the split's sizes as
  the side has requests. In a section whose split holds several block sizes, a completion of 0
  bytes is not told from fio's totals;
- under raw_flush, a write-rate job that reports a count of syncs outside its count of writes less
  one up to that count, or a count of sync latency samples other than its syncs. Where a pass of the
  writes can end short of the span's end (a size of the split is no multiple of its least size, or
  the span is no multiple of that size), fio counts one more sync at each pass that ends so, and
  the judge admits up to writes + floor(bytes / P) syncs. P is the bytes of a pass: the span's
  whole least blocks where every size is a multiple of the least size, and otherwise
  span - least + 1, the fewest a pass can hold.
The job file writes the whole span of DEVICE, the prefill first; its data is lost.
The fio output is the file that fio writes under --output in
  fio --filename='DEVICE' --size=BYTES --output-format=json --output='FILE' 'JOBFILE'
where BYTES is sizes.volume_gib * 2^30 in decimal digits and JOBFILE is the path of the file that
holds the fio-job text. That path stands with ./ ahead of it, or as an absolute path, so that fio
reads no option and no standard input in it. FILE stands with ./ ahead of it, or
as an absolute path, as JOBFILE does: measure-judge fio refuses a value of its own --output that
begins with two dashes. The quotes
are the single quotes of a POSIX shell (sh, bash, dash, zsh), in which fio receives each quoted
word byte for byte, a backslash of DEVICE included. In such a shell a single quote inside a word is
written as '\\'' (the quote closed, an escaped quote, the quote opened again). JSON from
fio's standard output can hold notice lines ahead of it, which measure-judge fio refuses. Where a
size of the split is no multiple of its least size, read-rate and write-rate hold
bs_unaligned=1, and fio writes the line 'fio: bs_unaligned may not work with raw io' into that file
once for each of them, ahead of the JSON. measure-judge fio reads past exactly those two lines, or
past none, and refuses any other text ahead of the JSON. fio
truncates the file it is given under --output. Each job
of JOBFILE holds description=workload_sha256=DIGEST, the SHA-256 of the workload file, and fio
reports it among a job's options and as its desc. measure-judge fio refuses an output that reports
another digest or none in either place: an output is
judged with the workload file its job file was printed from. DEVICE
is the word fio takes as its file name, and it names one path: each colon of the path takes one
added backslash right before it, also where the path already holds a backslash there, and fio takes
out the added one alone. The word holds no colon without that backslash, no ';', '#' or control
byte, no white space at either end, and is not '-'. A '$' of DEVICE reaches fio as written: fio
replaces ${NAME} and the keywords $pagesize, $mb_memory and $ncpus in the values of a job file, and
DEVICE is a word of its command line. DEVICE is UTF-8: fio writes each byte of the
word into its JSON as it is, with one backslash added ahead of a backslash and a double quote, and
measure-judge fio refuses an output that is not UTF-8. measure-judge fio refuses an output whose
file name breaks these rules of form.
It checks that one name alone and no identity of the device behind it. DEVICE is a block device or
an existing regular file: the job file makes no file at an absent path, and the prefill extends a
regular file that is shorter than the span. DEVICE and every directory of its path exist before fio
starts: fio makes the missing directories of the path, with mode 0700 less the bits that the
process's umask clears, before it fails on an absent file, and no option of the job file prevents
that.
measure-judge fio-run collects an output that a targets file can take. In order, it reads and fits
the workload file as measure-judge fio does; takes the fio-job text and its SHA-256; reads the
process's mount list, /proc/self/mountinfo, twice, each read whole and up to 1 MiB, and refuses
the run where a read fails, the two reads differ, or the list is
read from a file off the procfs at /proc, longer than that, malformed, holds a mount id or a
parent id that is no canonical decimal number from 0 to 2147483647, holds one mount id in two
rows, or holds no mount
of type proc on the device of /proc; reads the running kernel's release,
/proc/sys/kernel/osrelease, up to 65 bytes, and refuses the run where the release is before 5.8,
or where that name is unread, is read from a file off the procfs at /proc, is longer than that
or holds no one line
that opens with a decimal major and minor number; reads the status text of the process,
/proc/self/status, and refuses the run by the rules stated for it below; refuses a
--device, --fio, --job, --output or --receipt whose resolution passes through a mount of type proc
in that list, where a --fio such as
/proc/self/exe names one executable in fio-run and another when /usr/bin/env resolves it for exec
and a name through /proc/PID/cwd or
/proc/self/fd can name one file at one step of fio-run and another at a later step, and one whose
resolution meets an
existing directory or file on a device that no row of that list names; opens --device once with no create, a
block device with O_EXCL so that one mounted or held open exclusively is refused from that open
to the last read of its identity below,
requires a block device or a regular file, and reads its device number, inode, device type and
file type through that descriptor; refuses a block device that holds fewer bytes than the span,
read by a seek to its end through that descriptor; refuses a path that gives no DEVICE by the colon rule and the
rules of form above; opens its own descriptor directory, /proc/self/fd; opens the directory of
--job, of --output and of --receipt once each, as a path-only descriptor that it holds to its exit,
and refuses one of the three that ends in no file name, as a name with a slash at its end does; refuses where two of --job, --output, --receipt and the name of
--receipt with .part behind it name one file of one directory, compared by the held directories'
device and inode and the last name, or where one of them exists, syncs the directory of --output
and the directory of --receipt and refuses the run where one of them is not synced, and makes
--job with the fio-job
text, --output empty and the .part name, each by an exclusive create at mode 0644, which the
kernel reduces by the process's umask or, in a directory with a default ACL, sets from 0644 and
that ACL in the umask's place; reads the identity of --device by its name again directly ahead of
fio's start and refuses the run there, ahead of any write of fio's, where the name names another file than the
one it holds; starts /usr/bin/env --block-signal=USR1 with --fio, an absolute
path that holds no '=', and behind it exactly the arguments of the command above, in which DEVICE,
FILE and JOBFILE each read /proc/self/fd/0/N, N the number of the descriptor that fio-run holds of
--device, of the output and of the job file, so that fio
starts with SIGUSR1 blocked, standard input fio-run's descriptor directory and its standard
output on the tool's standard error, and waits for its exit with no timeout and no retry, so a
caller bounds the run; /usr/bin/env is the env of GNU coreutils 8.31 or later: it exits 125 where
it fails itself, as an env that does not take the option does, and fio-run reports that as fio's
status; reads the identity of --device by its name once more and requires the first, holding the
first descriptor open from the first read to the last; requires that --output still names the file
it made, which fio truncates and writes, refuses it empty, syncs it and its directory and reads it
under its 16 MiB bound through the descriptor of its create; reads the identity of each of the
three directories by its path, its device and inode, and requires the held one's; and writes the receipt whole, syncs
it and its directory and exits 0. Behind its opens of the three directories fio-run makes, checks,
links and removes --job, --output, --receipt and the .part name as the last name in the
directory it holds, /proc/self/fd/D/NAME with D the number of that directory's descriptor, and
syncs that directory by /proc/self/fd/D. So a
directory put at the path behind that open gains no entry, loses none and has no file written. Two
looks read the name that the caller gave and decide no write: the one that refuses a name that
exists, and one more at --receipt ahead of fio's start. The absence a run rests on is that of the
exclusive creates and of the link, in the held directories. A device's name or a directory's path that
names another file or directory at one of the reads above ends the run with both identities, no
receipt and the .part name removed. One that is unread there, and a device's name that names neither a
block device nor a regular file, ends it with that error in the identities' place. The removal is
the one stated below. The three directories are read last ahead of the receipt's
write and link: a directory replaced behind that read leaves the receipt in the directory that
fio-run holds, and fio-run puts none in the one at the path. A message names each name as the caller gave it.
--job and --output stand with ./ ahead of them or as absolute
paths, and --device, --fio, --job and --output are UTF-8. env starts --fio through execvp, which
hands a file that the kernel refuses with ENOEXEC to /bin/sh, so ahead of its creates fio-run
refuses a --fio that is absent or no regular file, reads up to the first 256 bytes of the file and
refuses one whose first line is neither the ELF magic nor a #! line with an interpreter's name. The
name starts at the first byte behind #! that is no space or tab and stands ahead of a line feed or
a NUL, and a file of 256 bytes or more with neither in its first 256, the kernel's bound, holds a
space or a tab behind the name's start. A --fio whose open for reading fails with EACCES is started
unread: /bin/sh runs with fio-run's rights and cannot read that file either. The check reads those
bytes alone and takes a file that the kernel refuses with ENOEXEC for a cause outside them, such as
a script whose #! line names an interpreter that is itself a text file with no #! line, or a text
file that opens with the ELF magic, which some shells run. The
mount list is read twice, ahead of
the creates: a procfs mounted behind those reads is not seen, nor a --fio that resolves to another
executable at exec through a file system of another type. On kernels before 5.8 a mount removed during one read
can hide the next row, and two equal reads narrow that and do not close it, so fio-run refuses
those kernels. fio-run refuses a name where a component of its resolution, the working directory
of a relative name among them, reports a device number that no row of the list names: the list
then does not show the type of that component's mount. Some file systems give their directories
or files such a device number, and fio-run refuses a name through them. fio-run trusts the mount list of the mount namespace it
runs in, and a process with the right to mount there can put another list over the name; the
release name above, the status name read below, fio-run's descriptor directory and the descriptor
texts stand under the same trust. A
relative name is walked from the working directory: fio-run refuses it where that directory
stands on a mount of type proc in the list, and where the path the directory reports names
another directory than the one fio-run holds, by device and inode, or another mount, by the
mnt_id lines of the two held directories under /proc/self/fdinfo, as it does behind a mount put
over that path, and refuses it as well where either descriptor text opens as no regular file on
the device of /proc, is unread, or holds no one mnt_id line of a decimal number. Beside
the mount list, fio-run reads the SigIgn line of /proc/self/status, the mask of the signals the
process ignores, which a parent passes on through exec, and refuses the run ahead of the creates
where SIGCHLD is in that mask, since the kernel
then reaps fio and fio's exit could not be read; it refuses the run as well where that name opens
as no regular file on the device of /proc, where its text ends in no line feed, and where the
text does not hold exactly one SigIgn line of one tab and exactly sixteen hexadecimal digits. It
refuses the run too where the text does not hold exactly one Tgid line of one tab and a decimal
number, or where that number is not fio-run's own process id, as where another process's status
stands at that
name or the procfs at /proc gives fio-run another id than its own. A failed
start, a status other than 0, an end by a signal or a step refused ahead of the link publishes no
receipt and exits 1, and fio-run writes nothing to
standard output. A refusal behind the creates leaves the job file and the output and removes the
.part name where it still names the file fio-run staged; where the check before the link or the
check ahead of the removal finds that the name names another file, is absent or is unread, the
name stays as it is and standard error says which; where the unlink reports an error, fio-run
reads the name once more, unlinks nothing further, and standard error says whether the name then
holds the staged file, is absent, names another file or is unread; so a run after it
names new paths. The same check stands ahead of each other removal of the .part name:
behind a failed collection, a failed write, sync or link of the receipt, a refusal behind the
link, and a link that published the receipt; a .part name that names another file than the one
fio-run staged stays, and standard error names it. Each check and its removal are two steps:
fio-run unlinks the .part name where the check finds the staged file there, and that unlink can
remove an entry put at the .part name between the two steps. A run ended by a signal to fio-run can leave
the job file, the output, the .part name and, where the signal arrives behind the link, the
receipt. The syncs ahead of the creates show that both directories take a sync; a file system
that refuses a hard link is still met only behind fio's run. Where the publication is refused
ahead of its link, by a failed write or sync of the staged receipt or by a .part name that names
another file, is absent or is unread, fio-run looks --receipt up at most once: standard error
says that the name is absent, names another file, is unread, or holds the staged file, complete,
not written whole or written and not synced, or, where the staged file's handle gives no
attributes, that what the name holds is unknown, with no lookup of the name. fio starts in
fio-run's process group, and fio-run sends it no signal; fio's job processes can run in sessions
of their own. A caller that ends a run starts fio-run in a process group of its own, ends that
group and waits until no process of the run, fio's jobs included, uses DEVICE before DEVICE is
used again. The operator verifies that DEVICE is disposable and that
nothing else uses it until fio exits. fio writes the device and the output that fio-run holds,
whatever their names name behind fio-run's opens, and the operator's rule covers what fio-run takes
by name. For the whole run it covers --fio, which fio-run reads once and starts later by name
through /usr/bin/env: every directory that its resolution passes through, and the file it resolves
to. Up to fio-run's opens it covers --workload, --shape, --devices, --device, --job, --output and
--receipt: every directory traversed in resolving those paths or any device path read from
--devices, the workload, shape and devices
files, which fio-run reads once by name ahead of those opens, and --device itself or each name of
the devices file, which names a disposable device at its open.
In those spans each directory, one reached through a symbolic link included, those three files and the
file that --fio resolves to are writable by no account other than the operator's and root's: another
account that can
rename or replace a directory ahead of an open can make fio-run hold and write another device or
another directory, one that can write the devices file decides which devices those are, and one that
can write the file
that --fio resolves to decides which program fio-run starts. The directory in which each of --job,
--output and --receipt stands stays so until fio-run exits: fio-run holds that directory and not the
entries in it, and its look at an entry and its unlink of that entry are two steps. A process running
as the operator can write,
replace or remove the job file, the output, the .part name and the receipt at any time, and
neither their mode nor a comparison of fio-run stops it: until fio-run exits, the operator's other
processes leave these files, their contents and their names alone. The receipt is one JSON
object of form 1 with the
members form (1), workload_sha256 (the workload file's SHA-256), job_sha256 (the fio-job text's),
arguments (the argument vector, --fio first, in which DEVICE is word and FILE and JOBFILE are
--output and --job as the caller gave them, where fio is handed the descriptors that hold those two
files), device, output_sha256 (the output's SHA-256) and
status (fio's exit status, 0). device holds path (the path given), word (/proc/self/fd/0/N, the name
of the descriptor of the device that fio was handed), dev and ino (the
st_dev and st_ino of the file the path names), rdev (its st_rdev: a block device's number, and 0
for a regular file), type (block or regular) and length (the byte length read behind fio's exit).
fio-run writes the members in this order, and measure-judge fio takes them in any order. The
receipt is written to the .part name, synced, linked to --receipt, which the link makes only where
no file stands there, and the .part name is removed; standard error names a .part name that stays
behind the link. Behind the link, fio-run reads --receipt with no link followed and compares its
device and inode with those of the staged file, which it holds open from its create; where
--receipt names another file, is absent or is unread, fio-run exits 1, says which and leaves the
name as it is. This check
detects a foreign file at the receipt's name and cannot prevent one from becoming visible there.
Where the directory of --receipt is not synced behind the link, fio-run removes
the receipt again and exits 1; where the unlink of that removal reports an error, fio-run reads
--receipt once more, and standard error says that the receipt stands and binds the output where
the name still holds the staged file, and otherwise that the name is absent, names another file
or is unread; where the name is absent behind that unlink, fio-run syncs the directory as it
does behind an unlink that reports no error; where --receipt names another file, is absent or is unread ahead of the unlink,
standard error says that instead and fio-run unlinks nothing; and where the sync of the directory
behind the unlink fails, standard error says that the removal is not synced. That removal first
compares --receipt with the staged file, held open until then, and
leaves an entry that names another file; the comparison and its unlink are the two steps stated
above for the .part name, with --receipt in its place. Where the link reports an error and --receipt holds the
staged file, as where another process of the operator linked the staged file at the receipt's name
ahead of fio-run's link, fio-run removes the receipt again in the same way and exits 1. A .part
name found absent is reported as absent. A read of the identity shows what the name names at that
read: a name that names another device for a time between two reads is not seen, and fio's writes
stay on the device that fio-run holds. The look at a device's type and the open behind it are two
steps there: a special file put at the name between them can be opened, with the effects of that
open, before fio-run refuses the run. The length, which the prefill extends for a short regular file, is
no part of the identity compared. A receipt is the runner's record of one fio process and no proof
against a forged receipt or output.
measure-judge fio takes --receipt FILE, read up to 1 MiB. With --targets and no receipt it refuses
the output as unbound, ahead of a read of the targets file. With a receipt it refuses, each by its
own reason and in this order, a receipt that is malformed, as one whose device word is no
/proc/self/fd/0/N is, or of another form than 1, one of another
workload file, one of another fio-job text than the workload file derives, one whose argument
vector is not the command above for its device word and the span, all four ahead of a read of the
output, one of another output than the bytes read under --output, and an output whose global file
name is not the receipt's device word; then it judges the output as above.
With no --targets and no receipt it prints the seven lines, and standard error calls them
diagnostic: the judge then checks the one name above and nothing of the run that wrote it.
measure-judge fio-shape judges the output of the job file of measure-tape fio-shape-job for the same
workload, shape and devices files and prints raw-shape-read-rate and raw-shape-write-rate, each the
sum over the devices of a job's io_bytes * 1000 / runtime on its driven side, with low and high the
sums of each job's bw_min * 1024 and bw_max * 1024, widened to hold the value: sums of each job's
least and greatest window, no measured bound of the sum. Standard error holds one note for each
device of each rate section with its word and rate. One program starts that job: measure-judge
fio-run with --shape and --devices in the place of --device. That run overwrites every device the
devices file names: the prefill writes each device's whole span and the write rate writes over it.
Each name is a disposable device with nothing else using it, and a word of fio that names one path:
fio-run takes out the backslash ahead of each colon. In the order of its steps for --device,
fio-run reads and fits the workload, shape and devices files; holds each device's path to its
mount check; opens each device once, in the devices file's order and by the rules stated for
--device, a block device with O_EXCL; refuses a block device below the span, and two names of one
device, by device number and inode or by the device number of two block devices; holds each
descriptor open until its last read below; opens its own descriptor directory, /proc/self/fd, and
writes --job with the fio-shape-job text in which /proc/self/fd/0/N stands as each job's filename
in the place of the device's name, N the number of the descriptor fio-run holds of that device;
reads each name's identity again directly ahead of fio's start and refuses the run there, ahead of
any write of fio's, where a read fails or an identity differs: a failed read reports its error, and
a difference reports both identities; and
starts
  fio --size=BYTES --output-format=json --output='FILE' 'JOBFILE'
with that directory as fio's standard input, and FILE and JOBFILE the names of fio-run's
descriptors of --output and --job. With --device as with --shape, /proc/self/fd/0/N names, in fio and in each of
its jobs, the file that fio-run's descriptor N holds. That the kernel resolves the name of a
descriptor to the file it holds is an assumption that fio-run does not check. The kernel binds an open descriptor directory
to its process and not to that process's number, so the name opens the held file while fio-run
keeps descriptor N open, which it does through fio's exit, and opens no file once fio-run has exited. Two facts of fio carry that, and both were read
with fio 3.32: it keeps standard input as inherited, by processes and by threads, and it opens a
filename with open(2), and the job file and its output by calls that follow a name's last link as
open(2) does. A name that is pointed at another file behind
fio-run's open so leaves fio's writes on the device fio-run admitted. Behind fio's exit fio-run reads each name's identity once more and publishes no
receipt where a read fails or an identity differs, with the same reports. --job and --output are
made and read as stated for --device. The receipt is one JSON object of form 2
with the members form (2), job_sha256 (the SHA-256 of the job text fio read), devices and
output_sha256 (the output's SHA-256). devices holds one object for each name, in the devices
file's order: name (the devices file's line), word (the job's filename), and dev, ino, rdev,
type and length as form 1 states them for its device. An identity is the device number and inode
of the file, a block device's own number and the file's type; fio-run reads no serial of a device.
fio-shape takes --receipt FILE, read up to 1 MiB, the receipt of the run that wrote the output.
With a receipt it refuses, each by its own reason and in this order, a receipt that is malformed
or of another form than 2, one whose devices are not the devices file's names in their order, one
whose words do not each read /proc/self/fd/0/N or name one descriptor twice, and one of another
job text than the workload file, the shape file and the receipt's words derive, all four ahead of
a read of the output, and one of another output than the bytes read under --output; then it judges
the output against that job text, and its notes name each device by the devices file's name. With
no receipt it judges the output against the job text that measure-tape fio-shape-job prints, and
standard error calls its lines diagnostic: the judge then checks the names alone and nothing of
the run that wrote the output. The receipt states no cell, and fio-shape compares no
identity of a
device. Of an output, fio-shape alone refuses a filename among the global options and a job whose
groupid is not its section's. It reads past no notice line ahead of the JSON, where measure-judge
fio reads past those of an unaligned split, since no shape job holds bs_unaligned, and it shares
its other refusals of an output with measure-judge fio, these among them: another release than
fio-3.32, a global option other than size and filename, a size other than the span, jobs other than
the job file's in count, order or name, a job whose error is not 0 or whose options differ from the
job file's in count, order, key or value, a short or dropped transfer, an undriven side that moved,
a driven side whose lat_ns.N is not its total_ios, a prefill whose bytes are not the span and a
timed job outside the run-time bounds of measure-judge fio. It takes no --targets, exits as
measure-judge fio does, reads the shape and devices files up to 1 MiB, and exits 1 for what
measure-tape fio-shape-job refuses, a table_depth - read_commands below 1, and a workload whose
raw_flush is true among them.
With --gets, measure-judge samples prints, behind its MEASURE lines, one line for each of the five
phases, in the phases' order:
  GETS {\"phase\": \"PHASE\", \"gets\": N, \"refused\": N, \"error\": N}
gets counts the GET rows of the phase, of every outcome, and refused and error count those of them
that ended refused and error. No MEASURE value counts a refused or an error GET, so their share of a
phase's GETs is read from these lines. A row that ends inside the restart span, such a GET included,
makes origin-load a line: it reads 0 where the span holds no fill, and a refused or an error fill
inside the span counts in it. load and refill hold fills alone and read 0 three times. The five
lines are printed with or without --targets, which selects MEASURE lines alone. Without --gets the
standard output holds MEASURE lines alone, so a caller that takes every line as a MEASURE line
reads it as it did; --gets stands in a flag's place, once, with samples alone.
measure-judge samples holds a samples file to the tape of its workload and seed and refuses one that
departs from it: a load and a refill of one fill of each key in the tape's order, a steady of each
open row of the tape once with a fill for each miss, a restart of the open rows inside its span,
and a saturation whose gets follow its section. So it takes the file of a run that made all five
phases. With --roles and --shift it takes one file of a run that writes a file a span: ROLES names
the rows of the tape that the file holds, load, steady or load,steady, and N the count that the key
of each steady miss stands above the tape's, digits alone, 0 for a span that plays the tape's own
keys and above 0 beside the role steady alone. Each phase that ROLES names is held to the tape by
the rule of the form without --roles, with N added to the key of each steady miss, and each other
phase to no row; the file still holds the header and all five phases. This form holds two things
more: the body size of each row of a named phase is the size of the class of its tape's key, which
for a steady miss and its fill is the row's key less N, and an N that raises a steady miss key of
the tape past 18446744073709551615 is refused. The form without --roles holds a row's key and not
its size, as it did. The MEASURE lines are those of the
named phases alone, by the same reduction: fill-throughput of load, and the four hit-latency lines
and fill-latency-p99 of steady. --roles stands with --shift and with no --targets; the form
without it refuses every file that it refused before.
A samples file in which a GET ended mismatched is refused with exit 1 and no line, with or without
--gets: the refusal names the first phase that holds such a GET and the count of them in it. A
mismatched GET is a read that handed its caller a key, a version, a split or bytes other than its
key's, whether the read then completed or failed. An error GET is a read that did not complete and
handed off no such byte. A samples file of a writer older than the word mismatched holds error for
both ends: there an error GET may be a completed read of other bytes, the header does not tell the
two writers apart, and the judge reads such a file as it did, with those GETs under error.
A samples file is read up to 8 GiB, each of its lines up to 4,096 bytes, an fio output up to 16 MiB
and a workload or targets file up to 1 MiB; a larger file or line is refused with exit 1. So is a
file that yields more bytes than the length it reported, whether it grew or its file system reports
no length, and a file that yields fewer, as one cut between its status and its read.
Exit 0 once the lines are written whole. Exit 1 for an input refused or unread, with standard output
empty. Exit 2 for a usage fault or a target other than 64-bit Linux on x86-64 or aarch64, ahead of
the arguments, with standard output empty. Exit 3 where a write of the lines or the duplication of
standard output returns an error; standard output may then hold part of the lines.
These statuses hold for the faults the tool detects. A signal's default action ends the run with no
exit status of the tool's, which a caller reads as a failure: a write past a file size limit raises
SIGXFSZ, and an allocation the allocator refuses ends the process by a signal. The reservations of
an input file's buffer and of the table for a split's byte total are the allocations whose refusal
the tool detects, as exit 1.
Where the restart span holds no recovered hit, first-recovered-hit reads restart_span_s on its line,
and standard error says so.";

enum Word {
    Samples {
        roles: Option<Roles>,
    },
    Fio {
        receipt: Option<PathBuf>,
    },
    FioShape {
        shape: PathBuf,
        devices: PathBuf,
        receipt: Option<PathBuf>,
    },
}

struct Paths {
    word: Word,
    workload: PathBuf,
    input: PathBuf,
    targets: Option<PathBuf>,
    gets: bool,
}

pub enum Target {
    Device(PathBuf),
    Shape { shape: PathBuf, devices: PathBuf },
}

pub struct FioRun {
    pub workload: PathBuf,
    pub target: Target,
    pub fio: PathBuf,
    pub job: PathBuf,
    pub output: PathBuf,
    pub receipt: PathBuf,
}

enum Invoked {
    Judge(Paths),
    Collect(FioRun),
}

pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    let mut err = io::stderr();
    let paths = match input::admit(
        std::env::consts::OS,
        std::env::consts::ARCH,
        args,
        arguments,
    ) {
        Ok(Invoked::Judge(paths)) => paths,
        Ok(Invoked::Collect(run)) => {
            let collected = collected(
                &run,
                || opened(MOUNTS),
                || opened(RELEASE),
                working_directory,
                descriptor_text,
            );
            return match collected {
                Ok(note) => {
                    if let Some(note) = note {
                        let _ = writeln!(err, "{NAME}: fio-run: {note}");
                    }
                    0
                }
                Err(reason) => {
                    let _ = writeln!(err, "{NAME}: fio-run: {reason}");
                    1
                }
            };
        }
        Err(_) if input::helps(std::env::consts::OS, std::env::consts::ARCH, args) => {
            return match writeln!(io::stdout(), "{USAGE}") {
                Ok(()) => 0,
                Err(error) => {
                    let _ = writeln!(err, "{NAME}: the usage text is not written whole: {error}");
                    3
                }
            };
        }
        Err(reason) => {
            let _ = write!(err, "{}", input::fault(NAME, USAGE, args, &reason));
            return 2;
        }
    };
    let verdict = match judged(&paths) {
        Ok(judged) => judged,
        Err(reason) => {
            let _ = writeln!(err, "{NAME}: {reason}");
            return 1;
        }
    };
    if let Word::Fio { receipt: None } | Word::FioShape { receipt: None, .. } = paths.word {
        let diagnostic = "the output has no receipt, so its lines are diagnostic";
        let _ = writeln!(err, "{NAME}: {:?}: {diagnostic}", paths.input);
    }
    for note in verdict.notes() {
        let _ = writeln!(err, "{NAME}: {note}");
    }
    let mut text = verdict.text();
    if paths.gets {
        text.push_str(&verdict.gets_text());
    }
    let written = io::stdout()
        .as_fd()
        .try_clone_to_owned()
        .and_then(|out| File::from(out).write_all(text.as_bytes()));
    match written {
        Ok(()) => 0,
        Err(error) => {
            let _ = writeln!(err, "{NAME}: the lines are not written whole: {error}");
            3
        }
    }
}

fn judged(paths: &Paths) -> Result<Verdict, String> {
    let read =
        |path: &Path, limit| input::file(path, limit).map_err(|reason| at_path(path, reason));
    let bytes = read(&paths.workload, FILE_MAX_BYTES)?;
    let workload =
        Workload::read(&bytes).map_err(|refusal| at_path(&paths.workload, refusal.to_string()))?;
    if let Word::Fio { receipt } = &paths.word {
        fio::fit(&workload).map_err(|refusal| at_path(&paths.workload, refusal.to_string()))?;
        if receipt.is_none() && paths.targets.is_some() {
            let unbound = "the output has no receipt, so it meets no targets file: unbound";
            return Err(at_path(&paths.input, unbound.to_owned()));
        }
    }
    let targets = match &paths.targets {
        Some(path) => Some(
            Targets::read(&read(path, FILE_MAX_BYTES)?, workload.kind())
                .map_err(|refusal| at_path(path, refusal.to_string()))?,
        ),
        None => None,
    };
    let named_input = |reason: String| at_path(&paths.input, reason);
    let verdict = match &paths.word {
        Word::Samples { roles } => {
            let bytes = read(&paths.input, SAMPLES_MAX_BYTES)?;
            let samples =
                Samples::read(&bytes).map_err(|refusal| named_input(refusal.to_string()))?;
            drop(bytes);
            let verdict = judge::judge(&workload, &samples)
                .map_err(|refusal| named_input(refusal.to_string()))?;
            let taped = match roles {
                None => samples.taped(&workload),
                Some(roles) => samples.taped_as(&workload, *roles),
            };
            taped.map_err(|departure| named_input(departure.to_string()))?;
            match roles {
                None => verdict,
                Some(roles) => verdict.held(*roles),
            }
        }
        Word::Fio { receipt } => {
            let record = match receipt {
                Some(path) => Some(
                    RunReceipt::read(&read(path, FILE_MAX_BYTES)?)
                        .and_then(|record| run_bound(&workload, &record).map(|()| record))
                        .map_err(|reason| at_path(path, reason))?,
                ),
                None => None,
            };
            let bytes = read(&paths.input, OUTPUT_MAX_BYTES)?;
            if let (Some(path), Some(record)) = (receipt, &record) {
                output_bound(&workload, record, &bytes).map_err(|reason| at_path(path, reason))?;
            }
            fio::judge(&workload, &bytes).map_err(|refusal| named_input(refusal.to_string()))?
        }
        Word::FioShape {
            shape,
            devices,
            receipt,
        } => {
            let record = Shape::read(&read(shape, FILE_MAX_BYTES)?)
                .map_err(|refusal| at_path(shape, refusal.to_string()))?;
            let names = Devices::read(&read(devices, FILE_MAX_BYTES)?)
                .map_err(|refusal| at_path(devices, refusal.to_string()))?;
            fio::shape_fit(&workload, &record)
                .map_err(|refusal| format!("{:?} with {shape:?}: {refusal}", paths.workload))?;
            let bound = match receipt {
                Some(path) => {
                    let receipt = ShapeReceipt::read(&read(path, FILE_MAX_BYTES)?);
                    let opened = receipt.and_then(|receipt| {
                        let opened = shape_bound(&workload, &record, &names, &receipt)?;
                        Ok((path, receipt.output, opened))
                    });
                    Some(opened.map_err(|reason| at_path(path, reason))?)
                }
                None => None,
            };
            let bytes = read(&paths.input, OUTPUT_MAX_BYTES)?;
            if let Some((path, output, _)) = &bound
                && *output != sha256::hex(&bytes)
            {
                return Err(at_path(path, "the receipt is of another output".to_owned()));
            }
            let opened = bound.as_ref().map(|(_, _, opened)| opened);
            fio::shape_judge(&workload, &record, &names, opened, &bytes)
                .map_err(|refusal| named_input(refusal.to_string()))?
        }
    };
    let verdict = match &targets {
        Some(targets) => {
            let path = paths.targets.as_deref().unwrap_or(&paths.input);
            verdict
                .select(targets)
                .map_err(|refusal| at_path(path, refusal.to_string()))?
        }
        None => verdict,
    };
    Ok(verdict)
}

fn arguments(args: &[OsString]) -> Result<Invoked, String> {
    let required = |value: Option<&OsString>, flag: &str| {
        value.map(PathBuf::from).ok_or(format!("{flag} is missing"))
    };
    let Some((word, rest)) = args.split_first() else {
        return Err("the word is missing".to_owned());
    };
    let judged = match word.to_str() {
        Some("fio-run") => {
            let names = [
                "--workload",
                "--device",
                "--shape",
                "--devices",
                "--fio",
                "--job",
                "--output",
                "--receipt",
            ];
            let [workload, device, shape, devices, fio, job, output, receipt] =
                input::flags(rest, names)?;
            let workload = required(workload, "--workload")?;
            let target = match (device, shape, devices) {
                (Some(device), None, None) => Target::Device(PathBuf::from(device)),
                (None, Some(shape), Some(devices)) => Target::Shape {
                    shape: PathBuf::from(shape),
                    devices: PathBuf::from(devices),
                },
                (Some(_), _, _) => {
                    return Err("--device stands with neither --shape nor --devices".to_owned());
                }
                (None, Some(_), None) => return Err("--devices is missing".to_owned()),
                (None, None, Some(_)) => return Err("--shape is missing".to_owned()),
                (None, None, None) => return Err("--device is missing".to_owned()),
            };
            return Ok(Invoked::Collect(FioRun {
                workload,
                target,
                fio: required(fio, "--fio")?,
                job: required(job, "--job")?,
                output: required(output, "--output")?,
                receipt: required(receipt, "--receipt")?,
            }));
        }
        Some("fio") => {
            let names = ["--workload", "--output", "--receipt", "--targets"];
            let [workload, output, receipt, targets] = input::flags(rest, names)?;
            Paths {
                word: Word::Fio {
                    receipt: receipt.map(PathBuf::from),
                },
                workload: required(workload, "--workload")?,
                input: required(output, "--output")?,
                targets: targets.map(PathBuf::from),
                gets: false,
            }
        }
        Some("fio-shape") => {
            let names = [
                "--workload",
                "--shape",
                "--devices",
                "--output",
                "--receipt",
            ];
            let [workload, shape, devices, output, receipt] = input::flags(rest, names)?;
            Paths {
                word: Word::FioShape {
                    shape: required(shape, "--shape")?,
                    devices: required(devices, "--devices")?,
                    receipt: receipt.map(PathBuf::from),
                },
                workload: required(workload, "--workload")?,
                input: required(output, "--output")?,
                targets: None,
                gets: false,
            }
        }
        Some("samples") => {
            let (gets, rest) = switched(rest, "--gets")?;
            let names = ["--workload", "--samples", "--targets", "--roles", "--shift"];
            let [workload, samples, targets, roles, shift] = input::flags(&rest, names)?;
            Paths {
                word: Word::Samples {
                    roles: roled(roles, shift, targets.is_some())?,
                },
                workload: required(workload, "--workload")?,
                input: required(samples, "--samples")?,
                targets: targets.map(PathBuf::from),
                gets,
            }
        }
        _ => return Err(format!("unknown word {word:?}")),
    };
    Ok(Invoked::Judge(judged))
}

/// `roled` reads the values of `--roles` and `--shift` of the word `samples`: `None` where neither
/// is given, and the roles of one file of a run that writes a file a span where both are. `Err`
/// names a flag given without the other, `--roles` beside `--targets`, a value of `--roles` other
/// than `load`, `steady` or `load,steady`, a value of `--shift` that is no whole number in digits
/// alone, and a shift above 0 with no role `steady`, whose misses alone it moves.
fn roled(
    roles: Option<&OsString>,
    shift: Option<&OsString>,
    targets: bool,
) -> Result<Option<Roles>, String> {
    let (roles, shift) = match (roles, shift) {
        (None, None) => return Ok(None),
        (None, Some(_)) => return Err("--shift stands beside --roles alone".to_owned()),
        (Some(_), None) => return Err("--shift is missing".to_owned()),
        (Some(roles), Some(shift)) => (roles, shift),
    };
    if targets {
        return Err("--roles stands with no --targets".to_owned());
    }
    let (load, steady) = match roles.to_str() {
        Some("load") => (true, false),
        Some("steady") => (false, true),
        Some("load,steady") => (true, true),
        _ => {
            return Err(format!(
                "--roles takes load, steady or load,steady, and reads {roles:?}"
            ));
        }
    };
    let digits = |text: &&str| {
        let plain = *text == "0" || !text.starts_with('0');
        !text.is_empty() && plain && text.bytes().all(|byte| byte.is_ascii_digit())
    };
    let read = shift.to_str().filter(digits);
    let Some(shift) = read.and_then(|text| text.parse::<u64>().ok()) else {
        return Err(format!(
            "--shift takes a whole number up to 18446744073709551615 in digits alone, and reads {shift:?}"
        ));
    };
    if shift > 0 && !steady {
        return Err("--shift above 0 stands beside the role steady alone".to_owned());
    }
    Ok(Some(Roles {
        load,
        steady,
        shift,
    }))
}

/// `switched` removes `switch` from the flag positions of `args` and returns whether it stood there with the remaining words in order. A repeated `switch` yields `Err`. A `switch` in a value position stays among the words.
fn switched(args: &[OsString], switch: &str) -> Result<(bool, Vec<OsString>), String> {
    let (mut found, mut others) = (false, Vec::with_capacity(args.len()));
    let mut words = args.iter();
    while let Some(flag) = words.next() {
        if flag != switch {
            others.push(flag.clone());
            others.extend(words.next().cloned());
        } else if std::mem::replace(&mut found, true) {
            return Err(format!("{flag:?} repeats"));
        }
    }
    Ok((found, others))
}

const RECEIPT_KEYS: [&str; 7] = [
    "form",
    "workload_sha256",
    "job_sha256",
    "arguments",
    "device",
    "output_sha256",
    "status",
];
const DEVICE_KEYS: [&str; 7] = ["path", "word", "dev", "ino", "rdev", "type", "length"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DeviceFileType {
    Block,
    Regular,
}

impl DeviceFileType {
    fn word(self) -> &'static str {
        match self {
            DeviceFileType::Block => "block",
            DeviceFileType::Regular => "regular",
        }
    }
}

/// `DeviceIdentity` identifies the file at a path by `st_dev`, `st_ino`, `st_rdev` and file type. The
/// length stands apart from it, since the prefill extends a short regular file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DeviceIdentity {
    dev: u64,
    ino: u64,
    rdev: u64,
    kind: DeviceFileType,
}

/// `workload`, `job` and `output` are SHA-256 digests in hexadecimal, and `length` is the
/// device's length in bytes. Form 1 records a fio exit status of 0.
#[derive(Debug)]
struct RunReceipt {
    workload: String,
    job: String,
    arguments: Vec<String>,
    path: String,
    word: String,
    identity: DeviceIdentity,
    length: u64,
    output: String,
}

impl RunReceipt {
    fn text(&self) -> String {
        let arguments: Vec<String> = self.arguments.iter().map(|word| quoted(word)).collect();
        let DeviceIdentity {
            dev,
            ino,
            rdev,
            kind,
        } = self.identity;
        format!(
            "{{\"form\": {FORM}, \"workload_sha256\": {}, \"job_sha256\": {}, \"arguments\": [{}], \
             \"device\": {{\"path\": {}, \"word\": {}, \"dev\": {dev}, \"ino\": {ino}, \"rdev\": \
             {rdev}, \"type\": {}, \"length\": {}}}, \"output_sha256\": {}, \"status\": 0}}\n",
            quoted(&self.workload),
            quoted(&self.job),
            arguments.join(", "),
            quoted(&self.path),
            quoted(&self.word),
            quoted(kind.word()),
            self.length,
            quoted(&self.output),
        )
    }

    /// `read` reports an unsupported form before it validates the receipt's and the device's
    /// member lists.
    fn read(bytes: &[u8]) -> Result<RunReceipt, String> {
        let value =
            reader::parse(bytes).map_err(|fault| format!("the receipt is unreadable: {fault}"))?;
        formed(&value, FORM)?;
        let [_, workload, job, arguments, device, output, status] =
            exactly(&value, RECEIPT_KEYS, "the receipt")?;
        let [path, word, dev, ino, rdev, kind, length] =
            exactly(device, DEVICE_KEYS, "the receipt's device")?;
        if *status != Value::Integer(0) {
            return Err("the receipt's status is not fio's exit status 0".to_owned());
        }
        let Value::Array(words) = arguments else {
            return Err("the receipt's arguments are no array".to_owned());
        };
        let arguments = words
            .iter()
            .map(|word| text(word, "an argument"))
            .collect::<Result<Vec<String>, String>>()?;
        let kind = file_type(kind, "device.type")?;
        let (path, word) = (text(path, "device.path")?, text(word, "device.word")?);
        if held_number(&word).is_none() {
            return Err(format!(
                "the receipt's device.word {word:?} is no {TABLE}/0/N of a descriptor number N"
            ));
        }
        Ok(RunReceipt {
            workload: digest(workload, "workload_sha256")?,
            job: digest(job, "job_sha256")?,
            arguments,
            path,
            word,
            identity: DeviceIdentity {
                dev: number(dev, "device.dev")?,
                ino: number(ino, "device.ino")?,
                rdev: number(rdev, "device.rdev")?,
                kind,
            },
            length: number(length, "device.length")?,
            output: digest(output, "output_sha256")?,
        })
    }
}

const SHAPE_FORM: u64 = 2;

#[derive(Debug)]
struct HeldDevice {
    name: String,
    word: String,
    identity: DeviceIdentity,
    length: u64,
}

#[derive(Debug)]
struct ShapeReceipt {
    job: String,
    devices: Vec<HeldDevice>,
    output: String,
}

impl ShapeReceipt {
    fn text(&self) -> String {
        let device = |held: &HeldDevice| {
            let DeviceIdentity {
                dev,
                ino,
                rdev,
                kind,
            } = held.identity;
            format!(
                "{{\"name\": {}, \"word\": {}, \"dev\": {dev}, \"ino\": {ino}, \"rdev\": {rdev}, \
                 \"type\": {}, \"length\": {}}}",
                quoted(&held.name),
                quoted(&held.word),
                quoted(kind.word()),
                held.length,
            )
        };
        let devices: Vec<String> = self.devices.iter().map(device).collect();
        format!(
            "{{\"form\": {SHAPE_FORM}, \"job_sha256\": {}, \"devices\": [{}], \
             \"output_sha256\": {}}}\n",
            quoted(&self.job),
            devices.join(", "),
            quoted(&self.output),
        )
    }
}

fn formed(value: &Value, form: u64) -> Result<(), String> {
    let Value::Object(members) = value else {
        return Err("the receipt is no JSON object".to_owned());
    };
    match members.iter().find(|(key, _)| key == "form") {
        Some((_, Value::Integer(found))) if *found == form => Ok(()),
        Some((_, Value::Integer(found))) => {
            Err(format!("the receipt is of form {found}, not {form}"))
        }
        _ => Err("the receipt holds no integer form".to_owned()),
    }
}

fn file_type(value: &Value, at: &str) -> Result<DeviceFileType, String> {
    match text(value, at)?.as_str() {
        "block" => Ok(DeviceFileType::Block),
        "regular" => Ok(DeviceFileType::Regular),
        _ => Err(format!("the receipt's {at} is neither block nor regular")),
    }
}

const SHAPE_RECEIPT_KEYS: [&str; 4] = ["form", "job_sha256", "devices", "output_sha256"];
const HELD_KEYS: [&str; 7] = ["name", "word", "dev", "ino", "rdev", "type", "length"];

impl ShapeReceipt {
    fn read(bytes: &[u8]) -> Result<ShapeReceipt, String> {
        let value =
            reader::parse(bytes).map_err(|fault| format!("the receipt is unreadable: {fault}"))?;
        formed(&value, SHAPE_FORM)?;
        let [_, job, devices, output] = exactly(&value, SHAPE_RECEIPT_KEYS, "the receipt")?;
        let Value::Array(devices) = devices else {
            return Err("the receipt's devices are no array".to_owned());
        };
        let held = |(at, device): (usize, &Value)| -> Result<HeldDevice, String> {
            let place = format!("the receipt's devices[{at}]");
            let [name, word, dev, ino, rdev, kind, length] = exactly(device, HELD_KEYS, &place)?;
            let member = |key: &str| format!("devices[{at}].{key}");
            let word = text(word, &member("word"))?;
            if held_number(&word).is_none() {
                return Err(format!(
                    "the receipt's devices[{at}].word {word:?} is no {TABLE}/0/N of a descriptor \
                     number N"
                ));
            }
            Ok(HeldDevice {
                name: text(name, &member("name"))?,
                word,
                identity: DeviceIdentity {
                    dev: number(dev, &member("dev"))?,
                    ino: number(ino, &member("ino"))?,
                    rdev: number(rdev, &member("rdev"))?,
                    kind: file_type(kind, &member("type"))?,
                },
                length: number(length, &member("length"))?,
            })
        };
        Ok(ShapeReceipt {
            job: digest(job, "job_sha256")?,
            devices: (devices.iter().enumerate())
                .map(held)
                .collect::<Result<Vec<HeldDevice>, String>>()?,
            output: digest(output, "output_sha256")?,
        })
    }
}

/// `held_number` returns N of a `word` that reads `/proc/self/fd/0/N`, the name `held_word` gives a
/// descriptor, and `None` for every other `word`, an N with a leading zero among them.
pub fn held_number(word: &str) -> Option<u32> {
    let digits = word.strip_prefix(TABLE)?.strip_prefix("/0/")?;
    let canonical = digits == "0" || digits.bytes().next().is_some_and(|byte| byte != b'0');
    match canonical && digits.bytes().all(|byte| byte.is_ascii_digit()) {
        true => digits.parse().ok(),
        false => None,
    }
}

fn shape_bound(
    workload: &Workload,
    shape: &Shape,
    names: &Devices,
    receipt: &ShapeReceipt,
) -> Result<Devices, String> {
    let (held, named) = (receipt.devices.len(), names.names().len());
    if held != named {
        return Err(format!(
            "the receipt is of other devices: it holds {held}, and the devices file names {named}"
        ));
    }
    let pairs = receipt.devices.iter().zip(names.names());
    if let Some((at, (device, name))) =
        (pairs.enumerate()).find(|(_, (held, name))| held.name != **name)
    {
        return Err(format!(
            "the receipt is of other devices: its devices[{at}] is {:?}, and line {} of the \
             devices file names {name:?}",
            device.name,
            at + 1
        ));
    }
    let words: Vec<String> = (receipt.devices.iter())
        .map(|device| device.word.clone())
        .collect();
    let opened = worded(&words)?;
    let job = fio::shape_job_file(workload, shape, &opened).map_err(|why| why.to_string())?;
    match receipt.job == sha256::hex(job.as_bytes()) {
        true => Ok(opened),
        false => Err("the receipt is of another fio-shape-job text".to_owned()),
    }
}

fn exactly<'v, const N: usize>(
    value: &'v Value,
    keys: [&str; N],
    at: &str,
) -> Result<[&'v Value; N], String> {
    let Value::Object(members) = value else {
        return Err(format!("{at} is no object"));
    };
    let names: Vec<&str> = members.iter().map(|(key, _)| key.as_str()).collect();
    let found: Vec<&Value> = keys
        .iter()
        .filter_map(|key| members.iter().find(|(name, _)| name == key))
        .map(|(_, value)| value)
        .collect();
    // When `keys` contains N distinct names, N matches among N members establish an exact key-set
    // match.
    if members.len() != N || found.len() != N {
        return Err(format!("{at} holds the members {names:?}, not {keys:?}"));
    }
    Ok(std::array::from_fn(|at| found[at]))
}

fn text(value: &Value, at: &str) -> Result<String, String> {
    match value {
        Value::Text(text) => Ok(text.clone()),
        _ => Err(format!("the receipt's {at} is no string")),
    }
}

fn number(value: &Value, at: &str) -> Result<u64, String> {
    match value {
        Value::Integer(number) => Ok(*number),
        _ => Err(format!("the receipt's {at} is no integer")),
    }
}

fn digest(value: &Value, at: &str) -> Result<String, String> {
    match value {
        Value::Text(text) if sha256::is_hex(text) => Ok(text.clone()),
        _ => Err(format!("the receipt's {at} is no SHA-256 in hexadecimal")),
    }
}

fn span(workload: &Workload) -> u128 {
    u128::from(workload.volume_gib()) << 30
}

fn invocation(fio: &str, word: Option<&str>, span: u128, output: &str, job: &str) -> Vec<String> {
    let named = word.map(|word| format!("--filename={word}"));
    let rest = [
        format!("--size={span}"),
        "--output-format=json".to_owned(),
        format!("--output={output}"),
        job.to_owned(),
    ];
    std::iter::once(fio.to_owned())
        .chain(named)
        .chain(rest)
        .collect()
}

fn anchored(path: &str) -> bool {
    path.starts_with('/') || path.starts_with("./")
}

fn anchored_invocation(fio: &str, output: &str, job: &str) -> bool {
    fio.starts_with('/') && anchored(output) && anchored(job)
}

/// `ENV` must support `BLOCKED`.
const ENV: &str = "/usr/bin/env";
const BLOCKED: &str = "--block-signal=USR1";

pub fn launch(program: &str, arguments: &[String]) -> Result<Command, String> {
    if !program.starts_with('/') || program.contains('=') {
        return Err(format!(
            "--fio {program:?} is no absolute path with no '=', which {ENV} takes as the program"
        ));
    }
    let mut command = Command::new(ENV);
    command
        .arg(BLOCKED)
        .arg(program)
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::from(io::stderr()));
    Ok(command)
}

const ELF: &[u8] = b"\x7fELF";
const SCRIPT: &[u8] = b"#!";
const LINE_MAX: usize = 256;

/// `open` fails with `EACCES` where the file's mode or a directory of its path denies the access.
const EACCES: i32 = 13;

fn interpreted(head: &[u8]) -> bool {
    let Some(rest) = head.strip_prefix(SCRIPT) else {
        return false;
    };
    let ended = rest.iter().position(|byte| matches!(byte, b'\n' | 0));
    let line = &rest[..ended.unwrap_or(rest.len())];
    let blank = |byte: &u8| matches!(byte, b' ' | b'\t');
    let Some(name) = line.iter().position(|byte| !blank(byte)) else {
        return false;
    };
    let cut = ended.is_none() && head.len() == LINE_MAX;
    !cut || line[name..].iter().any(blank)
}

/// glibc's `execvp`, through which `ENV` starts `program`, hands a file that the kernel refuses
/// with `ENOEXEC` to `/bin/sh`. `kernel_form` returns `Ok` for a regular file whose first
/// `LINE_MAX` bytes open with `ELF`, or with `SCRIPT` and hold an interpreter's name whole.
/// `kernel_form` also returns `Ok` for a regular file whose open for reading fails with `EACCES`:
/// `/bin/sh` starts with the caller's rights, so the shell's open of that file fails as well.
/// `kernel_form` returns `Err` for every other `program`.
pub fn kernel_form(program: &Path) -> Result<(), String> {
    let named = |reason: String| format!("--fio {program:?}: {reason}");
    let unread = |error: io::Error| named(error.to_string());
    let regular = |meta: fs::Metadata| match meta.is_file() {
        true => Ok(()),
        false => Err(named("the name is of no regular file".to_owned())),
    };
    regular(fs::metadata(program).map_err(unread)?)?;
    let opened = OpenOptions::new()
        .read(true)
        .custom_flags(O_NONBLOCK | O_NOCTTY)
        .open(program);
    let file = match opened {
        Err(error) if error.raw_os_error() == Some(EACCES) => return Ok(()),
        opened => opened.map_err(unread)?,
    };
    regular(file.metadata().map_err(unread)?)?;
    let mut head = Vec::with_capacity(LINE_MAX);
    file.take(LINE_MAX as u64)
        .read_to_end(&mut head)
        .map_err(unread)?;
    if head.starts_with(ELF) || interpreted(&head) {
        return Ok(());
    }
    Err(named(match head.starts_with(SCRIPT) {
        true => format!(
            "the file's \"#!\" line names no interpreter whole in its first {LINE_MAX} bytes"
        ),
        false => "the file opens with neither the ELF magic nor \"#!\"".to_owned(),
    }))
}

fn prescribed(arguments: &[String], word: &str, span: u128) -> bool {
    let [fio, _, _, _, output, job] = arguments else {
        return false;
    };
    let Some(output) = output.strip_prefix("--output=") else {
        return false;
    };
    anchored_invocation(fio, output, job)
        && invocation(fio, Some(word), span, output, job) == arguments
}

fn run_bound(workload: &Workload, receipt: &RunReceipt) -> Result<(), String> {
    if receipt.workload != workload.sha256() {
        return Err("the receipt is of another workload file".to_owned());
    }
    let job = fio::job_file(workload).map_err(|refusal| refusal.to_string())?;
    if receipt.job != sha256::hex(job.as_bytes()) {
        return Err("the receipt is of another fio-job text".to_owned());
    }
    match prescribed(&receipt.arguments, &receipt.word, span(workload)) {
        true => Ok(()),
        false => Err(
            "the receipt's arguments are not fio's command for its device word and the span"
                .to_owned(),
        ),
    }
}

fn output_bound(workload: &Workload, receipt: &RunReceipt, output: &[u8]) -> Result<(), String> {
    if receipt.output != sha256::hex(output) {
        return Err("the receipt is of another output".to_owned());
    }
    match fio::global_name(workload, output) {
        Some(name) if name != receipt.word => Err(format!(
            "the output's global file name {name:?} is not the receipt's device word {:?}",
            receipt.word
        )),
        Some(_) => Ok(()),
        None => Ok(()),
    }
}

/// `collected` names the descriptors it opens under `/proc/self/fd`, the table of the thread group's
/// leader, so its caller runs on a thread that shares that table for the whole call. On a thread
/// with a table of its own a step of `collected`, or fio, can write another file than the one it
/// holds.
pub fn collected<L: Read, K: Read, T: Read>(
    run: &FioRun,
    mounts: impl FnMut() -> io::Result<(L, u64)>,
    release: impl FnOnce() -> io::Result<(K, u64)>,
    mut lookup: impl FnMut() -> io::Result<(File, PathBuf, File)>,
    mut descriptor: impl FnMut(&Path, &File, u64) -> Result<T, String>,
) -> Result<Option<String>, String> {
    let fitted = fitted(run)?;
    let devices = &fitted.devices;
    guarded(run, devices, mounts, release, &mut lookup, &mut descriptor)?;
    let (claim, stage) = created(run, &fitted)?;
    let ran = measured(run, &fitted, claim, &stage);
    receipted(run, stage, ran)
}

struct Fitted<'r> {
    program: &'r str,
    job: &'r str,
    output: &'r str,
    workload: Workload,
    devices: Vec<PathBuf>,
    plan: FioPlan<'r>,
}

enum FioPlan<'r> {
    Device { device: &'r str, text: String },
    Shape { shape: Shape, names: Devices },
}

fn fitted(run: &FioRun) -> Result<Fitted<'_>, String> {
    let program = utf8(&run.fio, "--fio")?;
    let (job, output) = (utf8(&run.job, "--job")?, utf8(&run.output, "--output")?);
    if let Target::Device(device) = &run.target {
        utf8(device, "--device")?;
    }
    if !program.starts_with('/') {
        return Err(format!("--fio {program:?} stands as no absolute path"));
    }
    for (flag, path) in [("--job", job), ("--output", output)] {
        if !anchored(path) {
            return Err(format!(
                "{flag} {path:?} stands with no ./ ahead of it and as no absolute path"
            ));
        }
    }
    let read =
        |path: &Path| input::file(path, FILE_MAX_BYTES).map_err(|reason| at_path(path, reason));
    let refused = |path: &Path, refusal: &dyn fmt::Display| at_path(path, refusal.to_string());
    let workload = Workload::read(&read(&run.workload)?)
        .map_err(|refusal| refused(&run.workload, &refusal))?;
    let (devices, plan) = match &run.target {
        Target::Device(path) => {
            let text = fio::job_file(&workload).map_err(|why| refused(&run.workload, &why))?;
            let device = utf8(path, "--device")?;
            (vec![path.clone()], FioPlan::Device { device, text })
        }
        Target::Shape { shape, devices } => {
            let record = Shape::read(&read(shape)?).map_err(|why| refused(shape, &why))?;
            let names = Devices::read(&read(devices)?).map_err(|why| refused(devices, &why))?;
            fio::shape_fit(&workload, &record)
                .map_err(|refusal| format!("{:?} with {shape:?}: {refusal}", run.workload))?;
            let paths = names.names().iter().map(|name| fio::device_path(name));
            let paths: Vec<PathBuf> = paths.map(PathBuf::from).collect();
            let plan = FioPlan::Shape {
                shape: record,
                names,
            };
            (paths, plan)
        }
    };
    Ok(Fitted {
        program,
        job,
        output,
        workload,
        devices,
        plan,
    })
}

fn guarded<L: Read, K: Read, T: Read>(
    run: &FioRun,
    devices: &[PathBuf],
    mounts: impl FnMut() -> io::Result<(L, u64)>,
    release: impl FnOnce() -> io::Result<(K, u64)>,
    mut lookup: impl FnMut() -> io::Result<(File, PathBuf, File)>,
    mut descriptor: impl FnMut(&Path, &File, u64) -> Result<T, String>,
) -> Result<(), String> {
    let (mounts, proc) = mounted_procfs(mounts).map_err(|reason| {
        format!("the procfs mounts are unknown, so no path is checked against them: {reason}")
    })?;
    released(release, proc)?;
    exit_readable(Path::new(STATUS), proc)?;
    let in_fio = "where a name can name another file in fio";
    let at_a_later_step = "where a name can name another file at a later step of fio-run";
    let files = [
        (&run.fio, in_fio),
        (&run.job, at_a_later_step),
        (&run.output, at_a_later_step),
        (&run.receipt, at_a_later_step),
    ];
    let devices = devices.iter().map(|device| (device, at_a_later_step));
    for (name, reason) in devices.chain(files) {
        let through = through_texts(name, &mounts, &mut lookup, |held| {
            descriptor(name, held, proc)
        })?;
        if through {
            return Err(format!(
                "{name:?} resolves through /proc or another procfs mount, {reason}"
            ));
        }
    }
    Ok(())
}

/// fio opens each device, the job file and the output by the names `held_word` gives the descriptors
/// of `held`, `job` and `reserved`, so the three stay open until fio's exit. A device's descriptor
/// stays open until the last read of its identity by name: it keeps a regular file's inode from
/// reuse, and a block device's O_EXCL claim refuses a mount or another exclusive opener while fio
/// runs.
struct Claim {
    held: Vec<DeviceHold>,
    words: Vec<String>,
    text: String,
    started: Command,
    job: File,
    reserved: File,
}

pub struct DeviceHold {
    path: PathBuf,
    before: DeviceIdentity,
    first: File,
}

pub fn admitted(path: &Path) -> Result<(DeviceHold, u64), String> {
    let (before, length, first) = identity(path, true)?;
    let path = path.to_owned();
    let held = DeviceHold {
        path,
        before,
        first,
    };
    Ok((held, length))
}

impl DeviceHold {
    pub fn read_again(&self, when: &str, [first, second]: [&str; 2]) -> Result<u64, String> {
        let (path, before) = (&self.path, self.before);
        let (now, length, _) = identity(path, false)?;
        match now == before {
            true => Ok(length),
            false => Err(format!(
                "{path:?} names another file {when}: {before:?} {first}, {now:?} {second}"
            )),
        }
    }
}

fn one_device(one: &DeviceIdentity, other: &DeviceIdentity) -> bool {
    let blocks = one.kind == DeviceFileType::Block && other.kind == DeviceFileType::Block;
    (one.dev, one.ino) == (other.dev, other.ino) || (blocks && one.rdev == other.rdev)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DirectoryIdentity {
    dev: u64,
    ino: u64,
}

impl DirectoryIdentity {
    fn of(meta: &fs::Metadata) -> DirectoryIdentity {
        DirectoryIdentity {
            dev: meta.dev(),
            ino: meta.ino(),
        }
    }
}

/// `DirectoryHold` is the directory of a name that fio-run makes, opened once as a path-only
/// descriptor. Each step that makes, links, removes, syncs or reads back an entry takes it by `entry`,
/// so the step acts in this directory whatever its path names by then.
struct DirectoryHold {
    path: PathBuf,
    before: DirectoryIdentity,
    held: File,
}

impl DirectoryHold {
    /// `of` opens the directory of `name`. It returns `Err` for a `name` that does not end in its last
    /// component: `dir/x/` and `dir/x/.` name no file that a create makes, and `entry` would name one.
    fn of(name: &Path) -> Result<DirectoryHold, String> {
        let whole = name.as_os_str().as_encoded_bytes();
        let last = name.file_name().map(OsStr::as_encoded_bytes);
        if !last.is_some_and(|last| whole.ends_with(last)) {
            return Err(format!("{name:?} ends in no file name"));
        }
        let unheld = |error: io::Error| at_path(name, error.to_string());
        let path = directory(name);
        let held = path_only(path).map_err(unheld)?;
        let before = DirectoryIdentity::of(&held.metadata().map_err(unheld)?);
        let path = path.to_owned();
        Ok(DirectoryHold { path, before, held })
    }

    /// `entry` returns the name of `name`'s last component in the held directory.
    fn entry(&self, name: &Path) -> PathBuf {
        let held = Path::new(TABLE).join(self.held.as_raw_fd().to_string());
        held.join(name.file_name().unwrap_or_default())
    }

    fn read_again(&self) -> Result<(), String> {
        let (path, before) = (&self.path, self.before);
        let meta = fs::metadata(path).map_err(|error| at_path(path, error.to_string()))?;
        let now = DirectoryIdentity::of(&meta);
        match now == before {
            true => Ok(()),
            false => Err(format!(
                "{path:?} names another directory behind fio's exit: {before:?} ahead of it, \
                 {now:?} behind it"
            )),
        }
    }
}

/// `at` is the name a step acts on, and `shown` the name a message gives for it.
#[derive(Clone, Copy)]
pub struct Named<'n> {
    pub at: &'n Path,
    pub shown: &'n Path,
}

impl fmt::Debug for Named<'_> {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.shown, out)
    }
}

/// `output`, `receipt` and `part` are the names that `DirectoryHold::entry` gives in `directories`,
/// the held directories of --job, --output and --receipt. `shown_part` is the .part name beside
/// --receipt as the caller gave it.
struct Stage {
    directories: [DirectoryHold; 3],
    output: PathBuf,
    receipt: PathBuf,
    part: PathBuf,
    shown_part: PathBuf,
    staged: File,
}

fn created(run: &FioRun, fitted: &Fitted<'_>) -> Result<(Claim, Stage), String> {
    let span = span(&fitted.workload);
    let mut held: Vec<DeviceHold> = Vec::with_capacity(fitted.devices.len());
    for path in &fitted.devices {
        let (device, length) = admitted(path)?;
        let block = device.before.kind == DeviceFileType::Block;
        spanned(block, length, span).map_err(|reason| at_path(path, reason))?;
        let same = |other: &&DeviceHold| one_device(&other.before, &device.before);
        if let Some(other) = held.iter().find(same) {
            let other = &other.path;
            return Err(format!("{other:?} and {path:?} name one device"));
        }
        held.push(device);
    }
    let words: Vec<String> = held.iter().map(|held| held_word(&held.first)).collect();
    let (word, text) = match &fitted.plan {
        FioPlan::Device { device, text } => {
            if fio::device_word(device).is_none() {
                return Err(format!(
                    "--device {device:?} gives fio no word that names one device"
                ));
            }
            (words.first().map(String::as_str), text.clone())
        }
        FioPlan::Shape { shape, .. } => {
            let opened = worded(&words)?;
            let text = fio::shape_job_file(&fitted.workload, shape, &opened)
                .map_err(|refusal| at_path(&run.workload, refusal.to_string()))?;
            (None, text)
        }
    };
    let mut started = launch(fitted.program, &[])?;
    started.stdin(Stdio::from(descriptor_table()?));
    kernel_form(&run.fio)?;
    let mut part = run.receipt.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    let names = [&run.job, &run.output, &run.receipt, &part];
    let directories = [
        DirectoryHold::of(&run.job)?,
        DirectoryHold::of(&run.output)?,
        DirectoryHold::of(&run.receipt)?,
    ];
    let [of_job, of_output, of_receipt] = &directories;
    let holds = [of_job, of_output, of_receipt, of_receipt];
    let entries: Vec<_> = (holds.iter().zip(names))
        .map(|(hold, name)| (hold.before, name.file_name()))
        .collect();
    if (1..entries.len()).any(|at| entries[..at].contains(&entries[at])) {
        return Err(
            "two of --job, --output, --receipt and the receipt's .part name are one file"
                .to_owned(),
        );
    }
    for name in names {
        absent(name)?;
    }
    let (output, receipt) = (of_output.entry(&run.output), of_receipt.entry(&run.receipt));
    for (name, at) in [(&run.output, &output), (&run.receipt, &receipt)] {
        let parent = directory(name);
        synced(directory(at))
            .map_err(|error| format!("{parent:?} is not synced ahead of the creates: {error}"))?;
    }
    let create = |name: &Path, at: &Path, read: bool| {
        fresh(at, read).map_err(|error| at_path(name, error.to_string()))
    };
    let mut job = create(&run.job, &of_job.entry(&run.job), false)?;
    job.write_all(text.as_bytes())
        .map_err(|error| at_path(&run.job, error.to_string()))?;
    let reserved = create(&run.output, &output, true)?;
    let staged_at = of_receipt.entry(&part);
    let staged = create(&part, &staged_at, false)?;
    let (opened_output, opened_job) = (held_word(&reserved), held_word(&job));
    let arguments = invocation(fitted.program, word, span, &opened_output, &opened_job);
    started.args(&arguments[1..]);
    let claim = Claim {
        held,
        words,
        text,
        started,
        job,
        reserved,
    };
    let stage = Stage {
        directories,
        output,
        receipt,
        part: staged_at,
        shown_part: part,
        staged,
    };
    Ok((claim, stage))
}

const TABLE: &str = "/proc/self/fd";

fn descriptor_table() -> Result<File, String> {
    let unread = |error: io::Error| format!("{TABLE}: {error}");
    let table = OpenOptions::new()
        .read(true)
        .custom_flags(O_NONBLOCK | O_NOCTTY)
        .open(TABLE)
        .map_err(unread)?;
    match table.metadata().map_err(unread)?.is_dir() {
        true => Ok(table),
        false => Err(format!("{TABLE} is no directory")),
    }
}

fn held_word(held: &File) -> String {
    format!("{TABLE}/0/{}", held.as_raw_fd())
}

fn worded(words: &[String]) -> Result<Devices, String> {
    let lines: String = words.iter().map(|word| format!("{word}\n")).collect();
    Devices::read(lines.as_bytes()).map_err(|refusal| format!("the job's file names: {refusal}"))
}

fn measured(
    run: &FioRun,
    fitted: &Fitted<'_>,
    claim: Claim,
    stage: &Stage,
) -> Result<String, String> {
    let Claim {
        held,
        words,
        text,
        mut started,
        job: opened_job,
        reserved,
    } = claim;
    let program = fitted.program;
    // Exclusive creates detect collisions between names that reach the same directory entry
    // through different paths. Publication creates the receipt entry, so this check covers it
    // before fio starts.
    absent(&run.receipt)?;
    for held in &held {
        held.read_again("ahead of fio's start", ["at its first read", "at this one"])?;
    }
    let mut child = started.spawn().map_err(|error| {
        format!("{ENV} does not start, so fio {program:?} is not started: {error}")
    })?;
    let status = child.wait().map_err(|error| {
        format!("fio's exit is not read, and fio may have written the device: {error}")
    })?;
    drop(opened_job);
    if status.code() != Some(0) {
        return Err(format!("fio ended with {status}"));
    }
    let lengths = held
        .iter()
        .map(|held| held.read_again("behind fio's exit", ["ahead of it", "behind it"]))
        .collect::<Result<Vec<u64>, String>>()?;
    let identities: Vec<DeviceIdentity> = held.iter().map(|held| held.before).collect();
    drop(held);
    let bytes = settled(&stage.output, reserved, File::sync_all)
        .map_err(|reason| at_path(&run.output, reason))?;
    for directory in &stage.directories {
        directory.read_again()?;
    }
    let (job, output) = (sha256::hex(text.as_bytes()), sha256::hex(&bytes));
    let read = words.into_iter().zip(identities).zip(lengths);
    Ok(match &fitted.plan {
        FioPlan::Device { device, .. } => {
            let mut read = read;
            let ((word, identity), length) = read.next().expect("a device run holds its device");
            let span = span(&fitted.workload);
            let (output_name, job_name) = (fitted.output, fitted.job);
            let receipt = RunReceipt {
                workload: fitted.workload.sha256().to_owned(),
                job,
                arguments: invocation(fitted.program, Some(&word), span, output_name, job_name),
                path: (*device).to_owned(),
                word,
                identity,
                length,
                output,
            };
            receipt.text()
        }
        FioPlan::Shape { names, .. } => {
            let devices = names.names().iter().zip(read);
            let devices = devices.map(|(name, ((word, identity), length))| HeldDevice {
                name: name.clone(),
                word,
                identity,
                length,
            });
            let receipt = ShapeReceipt {
                job,
                devices: devices.collect(),
                output,
            };
            receipt.text()
        }
    })
}

fn receipted(
    run: &FioRun,
    stage: Stage,
    ran: Result<String, String>,
) -> Result<Option<String>, String> {
    let path = Named {
        at: &stage.receipt,
        shown: &run.receipt,
    };
    let part = Named {
        at: &stage.part,
        shown: &stage.shown_part,
    };
    let calls = Publication::SYSTEM;
    match ran {
        Ok(receipt) => installed(path, part, stage.staged, receipt.as_bytes(), calls),
        Err(reason) => Err(unstaged(part, &stage.staged, reason, calls.unlink)),
    }
}

fn at_path(path: &Path, reason: String) -> String {
    format!("{path:?}: {reason}")
}

/// `fresh` returns `ErrorKind::AlreadyExists` when an entry occupies `path`.
pub fn fresh(path: &Path, read: bool) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(read).write(true).create_new(true).mode(0o644);
    options.open(path)
}

fn utf8<'p>(path: &'p Path, flag: &str) -> Result<&'p str, String> {
    path.to_str().ok_or(format!("{flag} {path:?} is not UTF-8"))
}

fn directory(path: &Path) -> &Path {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty());
    parent.unwrap_or(Path::new("."))
}

/// The kernel reaps a child of a process that ignores SIGCHLD before `wait` reads the child's exit.
/// `exit_readable` checks that precondition of fio's wait before fio starts. `proc` is the device
/// number of /proc.
pub fn exit_readable(status: &Path, proc: u64) -> Result<(), String> {
    let name = status.display();
    let unread =
        |error: io::Error| format!("{name} is unread: {error}, so fio's exit could not be read");
    let opened = OpenOptions::new()
        .read(true)
        .custom_flags(O_NONBLOCK | O_NOCTTY)
        .open(status)
        .map_err(unread)?;
    let from = opened.metadata().map_err(unread)?;
    if !from.is_file() {
        return Err(format!(
            "{name} is no regular file, so fio's exit could not be read"
        ));
    }
    sigchld_delivered(status, opened, from.dev(), proc, std::process::id())
}

/// The caller supplies a reader for `/proc/self/status` as `status`, its file's device number as
/// `from`, and the device number of `/proc` as `proc`.
pub fn sigchld_delivered(
    name: &Path,
    status: impl Read,
    from: u64,
    proc: u64,
    id: u32,
) -> Result<(), String> {
    let shown = name.display();
    let unread = |reason: String| format!("{reason}, so fio's exit could not be read");
    if from != proc {
        return Err(unread(format!(
            "{shown} is read from a file off the procfs at /proc"
        )));
    }
    let bytes = input::bounded(status, FILE_MAX_BYTES).map_err(|outcome| match outcome {
        Unfilled::Unread(error) => unread(format!("{shown} is unread: {error}")),
        Unfilled::Longer => unread(format!("{shown} is longer than {FILE_MAX_BYTES} bytes")),
    })?;
    let Some(text) = bytes.strip_suffix(b"\n") else {
        return Err(unread(format!("{shown} ends with no newline")));
    };
    let field = |name: &'static [u8]| {
        let mut lines = text
            .split(|byte| *byte == b'\n')
            .filter_map(move |line| line.strip_prefix(name));
        match (lines.next(), lines.next()) {
            (Some(line), None) => std::str::from_utf8(line)
                .ok()
                .and_then(|line| line.strip_prefix('\t')),
            _ => None,
        }
    };
    let owner = field(b"Tgid:")
        .filter(|digits| !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|digits| digits.parse::<u32>().ok());
    match owner {
        Some(owner) if owner == id => {}
        Some(_) => {
            return Err(unread(format!("{shown} is the status of another process")));
        }
        None => {
            return Err(unread(format!(
                "{shown} holds no one Tgid line of a decimal number"
            )));
        }
    }
    let mask = field(b"SigIgn:")
        .filter(|hex| hex.len() == 16 && hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .and_then(|hex| u64::from_str_radix(hex, 16).ok());
    match mask {
        Some(mask) if mask & SIGCHLD_MASK == 0 => Ok(()),
        Some(_) => Err(unread(
            "SIGCHLD is ignored, and the kernel reaps fio at its exit".to_owned(),
        )),
        None => Err(unread(format!(
            "{shown} holds no one SigIgn line of a hexadecimal mask"
        ))),
    }
}

fn opened(name: &str) -> io::Result<(File, u64)> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(O_NONBLOCK | O_NOCTTY)
        .open(name)?;
    let from = file.metadata()?.dev();
    Ok((file, from))
}

pub fn released<R: Read>(
    opened: impl FnOnce() -> io::Result<(R, u64)>,
    proc: u64,
) -> Result<(), String> {
    let unknown = |reason: String| {
        format!("{reason}, so whether one read of {MOUNTS} holds every mount is unknown")
    };
    let (release, from) =
        opened().map_err(|error| unknown(format!("{RELEASE} is unread: {error}")))?;
    if from != proc {
        return Err(unknown(format!(
            "{RELEASE} is read from a file off the procfs at /proc"
        )));
    }
    let bytes = input::bounded(release, RELEASE_MAX_BYTES).map_err(|outcome| match outcome {
        Unfilled::Unread(error) => unknown(format!("{RELEASE} is unread: {error}")),
        Unfilled::Longer => unknown(format!(
            "{RELEASE} is longer than {RELEASE_MAX_BYTES} bytes"
        )),
    })?;
    let number = |text: &[u8]| -> Option<(u32, usize)> {
        let length = text.iter().take_while(|byte| byte.is_ascii_digit()).count();
        let digits = &text[..length];
        let canonical = digits == b"0" || digits.first().is_some_and(|byte| *byte != b'0');
        let number = std::str::from_utf8(digits).ok()?.parse().ok()?;
        canonical.then_some((number, length))
    };
    let line = bytes
        .strip_suffix(b"\n")
        .filter(|line| !line.contains(&b'\n'));
    let parsed = line.and_then(|line| {
        let (major, length) = number(line)?;
        let (minor, _) = number(line[length..].strip_prefix(b".")?)?;
        Some((major, minor))
    });
    match parsed {
        Some(release) if release >= FLOOR => Ok(()),
        Some((major, minor)) => Err(format!(
            "the running kernel's release {major}.{minor} is before {}.{}, where a mount removed \
             during one read of {MOUNTS} can hide the next row",
            FLOOR.0, FLOOR.1
        )),
        None => Err(unknown(format!(
            "{RELEASE} holds no one line that opens with a decimal major and minor number"
        ))),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MountDevices {
    procfs: Vec<u64>,
    named: BTreeSet<u64>,
}

impl MountDevices {
    pub fn procfs(&self) -> &[u64] {
        &self.procfs
    }

    pub fn names(&self, device: u64) -> bool {
        self.named.contains(&device)
    }
}

/// `opened` returns a reader of the process's mount list and the device number of the list's
/// file. Each `opened` call must open the mount list independently.
pub fn mounted_procfs<R: Read>(
    mut opened: impl FnMut() -> io::Result<(R, u64)>,
) -> Result<(MountDevices, u64), String> {
    let proc = fs::metadata("/proc").map_err(|error| format!("\"/proc\": {error}"))?;
    let unopened = |error: io::Error| format!("{MOUNTS}: {error}");
    let ((first, from), (second, again)) =
        (opened().map_err(unopened)?, opened().map_err(unopened)?);
    if from != proc.dev() || again != proc.dev() {
        return Err(format!(
            "{MOUNTS} is read from a file off the procfs at /proc"
        ));
    }
    let bytes = read_twice(first, second)?;
    mount_devices(&bytes[..], from, proc.dev()).map(|devices| (devices, proc.dev()))
}

fn listed(list: impl Read) -> Result<Vec<u8>, String> {
    input::bounded(list, MOUNTS_MAX_BYTES).map_err(|outcome| match outcome {
        Unfilled::Unread(error) => format!("{MOUNTS} is unread: {error}"),
        Unfilled::Longer => format!("{MOUNTS} is longer than {MOUNTS_MAX_BYTES} bytes"),
    })
}

/// `read_twice` returns the bytes of the mount list if `first` and `second` yield the same bytes
/// within `MOUNTS_MAX_BYTES`. A mount added or removed during one read can change the rows that
/// read holds, so `read_twice` returns `Err` if the two reads differ.
pub fn read_twice(first: impl Read, second: impl Read) -> Result<Vec<u8>, String> {
    let (bytes, again) = (listed(first)?, listed(second)?);
    match bytes == again {
        true => Ok(bytes),
        false => Err(format!(
            "{MOUNTS}: the mount list changed between two reads"
        )),
    }
}

/// The prefill extends a regular file that is shorter than `span`, the bytes the job writes, and
/// a block device keeps its capacity during the prefill. `spanned` returns `Err` for a block
/// device of fewer than `span` bytes.
pub fn spanned(block: bool, length: u64, span: u128) -> Result<(), String> {
    match block && u128::from(length) < span {
        true => Err(format!(
            "the block device holds {length} bytes, fewer than the {span} bytes the job writes"
        )),
        false => Ok(()),
    }
}

/// `list` supplies `/proc/self/mountinfo` records, and `from` is the caller-supplied device number
/// of their source. `MountDevices::names` holds every mount's device number and
/// `MountDevices::procfs` those of the `proc` mounts, in the encoding of `MetadataExt::dev`.
/// `mount_devices` returns `Err` if `from != proc` (`proc` is the device number of /proc), on a
/// read error, past `MOUNTS_MAX_BYTES`, on a last line with no newline, and on a row that
/// `mount_row` refuses. `mount_devices` also requires unique mount ids and at least one `proc`
/// mount with device number `proc`.
pub fn mount_devices(list: impl Read, from: u64, proc: u64) -> Result<MountDevices, String> {
    if from != proc {
        return Err(format!(
            "{MOUNTS} is read from a file off the procfs at /proc"
        ));
    }
    let bytes = listed(list)?;
    let Some(lines) = bytes.strip_suffix(b"\n") else {
        return Err(format!("{MOUNTS} ends with no newline"));
    };
    let mut devices = MountDevices {
        procfs: Vec::new(),
        named: BTreeSet::new(),
    };
    // `mount_row` admits one decimal spelling of each mount id, so equal numeric keys in `ids` imply
    // identical spellings of the id.
    let mut ids = BTreeSet::new();
    for (at, line) in lines.split(|byte| *byte == b'\n').enumerate() {
        let repeated = || {
            format!(
                "{MOUNTS}: line {} repeats the mount id of an earlier line",
                at + 1
            )
        };
        let row = mount_row(line, at).map_err(|malformed| match mount_ids(line) {
            Some((mount, _)) if ids.contains(&mount) => repeated(),
            _ => malformed,
        });
        let (mount, device, proc_mount) = row?;
        if !ids.insert(mount) {
            return Err(repeated());
        }
        devices.named.insert(device);
        if proc_mount {
            devices.procfs.push(device);
        }
    }
    match devices.procfs.contains(&proc) {
        true => Ok(devices),
        false => Err(format!("/proc is no procfs mount of {MOUNTS}")),
    }
}

/// `mount_ids` parses the first two fields of a `MOUNTS` row as the mount id and the parent id,
/// and admits only canonical decimal numbers from 0 to 2147483647.
fn mount_ids(line: &[u8]) -> Option<(i32, i32)> {
    let id = |field: &[u8]| -> Option<i32> {
        let canonical = field == b"0" || field.first().is_some_and(|byte| *byte != b'0');
        match canonical && field.iter().all(u8::is_ascii_digit) {
            true => std::str::from_utf8(field).ok()?.parse().ok(),
            false => None,
        }
    };
    let mut fields = line.split(|byte| *byte == b' ');
    Some((id(fields.next()?)?, id(fields.next()?)?))
}

/// `mount_row` returns the mount id, the device number in `MetadataExt::dev` encoding, and whether
/// the file system type is `proc`. `mount_row` accepts a row if `mount_ids` accepts its ids, its
/// root, mount point and options fields are nonempty, a `-` field from the seventh on precedes a
/// nonempty type, a source and nonempty options, and its device is two decimal `u32` numbers
/// joined by a colon. `mount_row` reports malformed input as line `at + 1` of `MOUNTS`.
fn mount_row(line: &[u8], at: usize) -> Result<(i32, u64, bool), String> {
    let malformed = || format!("{MOUNTS}: line {} is no mount", at + 1);
    let fields: Vec<&[u8]> = line.split(|byte| *byte == b' ').collect();
    let Some((mount, _)) = mount_ids(line) else {
        return Err(malformed());
    };
    let separator = fields.iter().skip(6).position(|field| *field == b"-");
    let tail = separator.map(|separator| &fields[separator + 7..]);
    let (Some([kind, _, options, ..]), Some(number)) = (tail, fields.get(2)) else {
        return Err(malformed());
    };
    if kind.is_empty() || options.is_empty() || fields[3..6].iter().any(|field| field.is_empty()) {
        return Err(malformed());
    }
    let number = std::str::from_utf8(number).map_err(|_| malformed())?;
    let part = |text: &str| match text.bytes().all(|byte| byte.is_ascii_digit()) {
        true => text.parse::<u32>().ok().map(u64::from),
        false => None,
    };
    let pair = number.split_once(':');
    let Some((major, minor)) = pair.and_then(|(major, minor)| part(major).zip(part(minor))) else {
        return Err(malformed());
    };
    let device = ((major & 0xffff_f000) << 32)
        | ((major & 0xfff) << 8)
        | ((minor & 0xffff_ff00) << 12)
        | (minor & 0xff);
    Ok((mount, device, *kind == b"proc"))
}

pub fn directory_flag(architecture: &str) -> io::Result<i32> {
    match architecture {
        "aarch64" => Ok(O_DIRECTORY_AARCH64),
        "x86_64" => Ok(O_DIRECTORY_X86_64),
        _ => Err(io::Error::other(format!(
            "the value of O_DIRECTORY is not known for the architecture {architecture:?}"
        ))),
    }
}

/// `path_only` returns a path-only descriptor of the directory at `path`.
fn path_only(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(O_PATH | directory_flag(std::env::consts::ARCH)?)
        .open(path)
}

/// `working_directory` returns a path-only descriptor of `.`, the canonical path of `.`, and a
/// path-only descriptor of that path.
pub fn working_directory() -> io::Result<(File, PathBuf, File)> {
    let here = path_only(Path::new("."))?;
    let from = fs::canonicalize(".")?;
    let there = path_only(&from)?;
    Ok((here, from, there))
}

pub fn descriptor_text(path: &Path, directory: &File, proc: u64) -> Result<File, String> {
    let name = format!("/proc/self/fdinfo/{}", directory.as_raw_fd());
    let unread = |error: io::Error| format!("{path:?}: {name} is unread: {error}");
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(O_NONBLOCK | O_NOCTTY)
        .open(&name)
        .map_err(unread)?;
    let meta = file.metadata().map_err(unread)?;
    match meta.is_file() && meta.dev() == proc {
        true => Ok(file),
        false => Err(format!(
            "{path:?}: {name} is no regular file on the device of /proc"
        )),
    }
}

/// For a relative `path`, `through_texts` returns `Err` if the working directory handle from
/// `lookup` and the handle opened at `from` have different fdinfo mount ids.
pub fn through_texts<R: Read>(
    path: &Path,
    mounts: &MountDevices,
    lookup: impl FnOnce() -> io::Result<(File, PathBuf, File)>,
    mut text: impl FnMut(&File) -> Result<R, String>,
) -> Result<bool, String> {
    if path.is_absolute() {
        return walked(path, mounts, Path::new("/"), (0, 0));
    }
    let named = |error: io::Error| format!("{path:?}: {error}");
    let (here, from, there) = lookup().map_err(named)?;
    let held = here.metadata().map_err(named)?;
    let one =
        same_mount(text(&here)?, text(&there)?).map_err(|reason| format!("{path:?}: {reason}"))?;
    if !one {
        return Err(format!(
            "{path:?}: the working directory stands on another mount than the one its path \
             {from:?} names"
        ));
    }
    walked(path, mounts, &from, (held.dev(), held.ino()))
}

fn mount_id(info: impl Read) -> Result<u64, String> {
    let unread = "the mount of a directory is unread";
    let bytes = input::bounded(info, FILE_MAX_BYTES).map_err(|outcome| match outcome {
        Unfilled::Unread(error) => format!("{unread}: {error}"),
        Unfilled::Longer => {
            format!("{unread}: its text is longer than {FILE_MAX_BYTES} bytes")
        }
    })?;
    let mut lines = bytes
        .split(|byte| *byte == b'\n')
        .filter_map(|line| line.strip_prefix(b"mnt_id:\t"));
    let id = match (lines.next(), lines.next()) {
        (Some(digits), None) if !digits.is_empty() && digits.iter().all(u8::is_ascii_digit) => {
            std::str::from_utf8(digits)
                .ok()
                .and_then(|digits| digits.parse().ok())
        }
        _ => None,
    };
    id.ok_or(
        "the mount of a directory is unread: its text holds no one mnt_id line of a decimal number"
            .to_owned(),
    )
}

pub fn same_mount(held: impl Read, named: impl Read) -> Result<bool, String> {
    Ok(mount_id(held)? == mount_id(named)?)
}

/// For a relative `path`, `walked` returns `Ok(true)` before looking up `from` if `mounts.procfs`
/// contains `held.0`. The walk starts at `from` for a relative `path` and at `/` for an absolute
/// `path`. It returns `Ok(true)` at the first component whose device is in `mounts.procfs`. It
/// returns `Ok(false)` at the walk's end, and where a component or the directory a `..` step
/// leaves is absent. `Ok(false)` covers both existing and missing paths. Other lookup errors, a
/// component on a device that `mounts` does not name, a `..` step out of a file and more than
/// `LINKS_MAX` links return `Err`.
pub fn walked(
    path: &Path,
    mounts: &MountDevices,
    from: &Path,
    held: (u64, u64),
) -> Result<bool, String> {
    let named = |error: io::Error| format!("{path:?}: {error}");
    let unlisted =
        |at: &Path| format!("{path:?}: {at:?} stands on a device that no row of {MOUNTS} names");
    if path.is_relative() {
        if mounts.procfs.contains(&held.0) {
            return Ok(true);
        }
        let named_from = fs::metadata(from).map_err(named)?;
        if (named_from.dev(), named_from.ino()) != held {
            return Err(format!(
                "{path:?}: the working directory is another directory than the one its path \
                 {from:?} names"
            ));
        }
        if !mounts.names(held.0) {
            return Err(unlisted(from));
        }
    }
    let mut pending: Vec<OsString> = Vec::new();
    let looked = |at: &Path| match fs::symlink_metadata(at) {
        Ok(meta) => Ok(Some(meta)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(named(error)),
    };
    let push = |pending: &mut Vec<OsString>, path: &Path| {
        let parts = path.components().rev();
        pending.extend(parts.map(|part| part.as_os_str().to_owned()));
    };
    push(&mut pending, path);
    let mut at = from.to_owned();
    let mut directory = true;
    let mut links = 0;
    while let Some(part) = pending.pop() {
        match part.to_str() {
            Some("/") => at = PathBuf::from("/"),
            Some(".") => {}
            Some("..") if !directory => {
                return Err(format!(
                    "{path:?}: a .. step leaves {at:?}, which is no directory"
                ));
            }
            Some("..") => {
                // Resolving `..` requires search permission on `at`, even at the file system root.
                if looked(&at.join("."))?.is_none() {
                    return Ok(false);
                }
                at.pop();
            }
            _ => at.push(&part),
        }
        let Some(meta) = looked(&at)? else {
            return Ok(false);
        };
        if mounts.procfs.contains(&meta.dev()) {
            return Ok(true);
        }
        if !mounts.names(meta.dev()) {
            return Err(unlisted(&at));
        }
        directory = meta.is_dir();
        if meta.file_type().is_symlink() {
            links += 1;
            if links > LINKS_MAX {
                return Err(format!(
                    "{path:?} passes more than {LINKS_MAX} symbolic links"
                ));
            }
            // If `at` disappears between its lookup and `fs::read_link`, the walk returns an error.
            let target = fs::read_link(&at).map_err(named)?;
            at.pop();
            directory = true;
            push(&mut pending, &target);
        }
    }
    Ok(false)
}

/// `settled` reads from `made`, the descriptor returned by the exclusive creation of `path`, after
/// checking that `path` still names that file.
pub fn settled(path: &Path, made: File, output_sync: OutputSync) -> Result<Vec<u8>, String> {
    let meta = made.metadata().map_err(|error| error.to_string())?;
    let at = fs::symlink_metadata(path).map_err(|error| error.to_string())?;
    if (at.dev(), at.ino()) != (meta.dev(), meta.ino()) {
        return Err("the path names another file than the one fio-run made".to_owned());
    }
    let length = meta.len();
    if length > OUTPUT_MAX_BYTES {
        return Err(format!("the file is longer than {OUTPUT_MAX_BYTES} bytes"));
    }
    if length == 0 {
        return Err("the output is empty".to_owned());
    }
    output_sync(&made).map_err(|error| error.to_string())?;
    synced(directory(path)).map_err(|error| format!("its directory is not synced: {error}"))?;
    let bytes = input::reserved(usize::try_from(length).unwrap_or(usize::MAX))
        .map_err(|error| error.to_string())?;
    input::filled(made, bytes, length).map_err(|error| error.to_string())
}

/// `synced` uses a nonblocking open because `directory` may name a FIFO, and it syncs only a
/// directory.
fn synced(directory: &Path) -> io::Result<()> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(O_NONBLOCK | O_NOCTTY)
        .open(directory)?;
    match file.metadata()?.is_dir() {
        true => file.sync_all(),
        false => Err(io::Error::other("the path names no directory")),
    }
}

/// With `claim`, `identity` opens a block device with `O_EXCL` and refuses a block device that it
/// opened without that flag.
fn identity(path: &Path, claim: bool) -> Result<(DeviceIdentity, u64, File), String> {
    let named = |error: io::Error| format!("{path:?}: {error}");
    let neither = || format!("{path:?} names neither a block device nor a regular file");
    let kind = |meta: &fs::Metadata| match meta.file_type() {
        kind if kind.is_block_device() => Some(DeviceFileType::Block),
        kind if kind.is_file() => Some(DeviceFileType::Regular),
        _ => None,
    };
    // `identity` checks the file type before opening `path` because opening a character device can
    // have side effects.
    let by_name = kind(&fs::metadata(path).map_err(named)?).ok_or_else(neither)?;
    let exclusive = claim && by_name == DeviceFileType::Block;
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(O_NONBLOCK | O_NOCTTY | if exclusive { O_EXCL } else { 0 })
        .open(path)
        .map_err(|error| match error.kind() {
            io::ErrorKind::ResourceBusy => {
                format!("{path:?} is mounted or held open exclusively: {error}")
            }
            _ => named(error),
        })?;
    let meta = file.metadata().map_err(named)?;
    let kind = kind(&meta).ok_or_else(neither)?;
    if claim && kind == DeviceFileType::Block && !exclusive {
        return Err(format!(
            "{path:?} names a block device at its open and a regular file at its lookup"
        ));
    }
    // A block device's st_size reads 0, and the seek to its end gives its length.
    let length = file.seek(SeekFrom::End(0)).map_err(named)?;
    let identity = DeviceIdentity {
        dev: meta.dev(),
        ino: meta.ino(),
        rdev: meta.rdev(),
        kind,
    };
    Ok((identity, length, file))
}

fn absent(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Err(format!("{path:?} exists, and fio-run takes a new name")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("{path:?}: {error}")),
    }
}

/// `staged` is the handle of `part`'s exclusive create. Where `staged` is a regular file, `published`
/// checks its length and offset once at entry and returns `Err`, leaving the file and both names
/// unchanged, if it holds a byte or stands past offset 0; another writer can change the file or its
/// offset behind that check. `published` calls
/// `calls.link` only after `calls.staged_sync` confirms that the complete receipt is synced. A
/// check of `part` ahead of the link, or of `path` behind it, that does not find the staged file
/// returns `Err` naming that path and leaves an entry it finds there in place. Behind the link a
/// `part` that the removal does not find or cannot remove is no error: `Ok(None)` means that the
/// receipt stands at `path` and `part` is removed, and `Ok(Some(note))` that the receipt stands,
/// where `note` says what the removal met at `part`, an absent entry among it.
/// `calls.directory_sync` makes the directory entry of `path` durable, and its error returns `Err`.
pub fn published(
    path: &Path,
    part: &Path,
    staged: File,
    bytes: &[u8],
    calls: Publication,
) -> Result<Option<String>, String> {
    let named = |name| Named {
        at: name,
        shown: name,
    };
    installed(named(path), named(part), staged, bytes, calls)
}

/// `installed` is `published` over names whose messages show another name than the calls act on.
pub fn installed(
    path: Named<'_>,
    part: Named<'_>,
    mut staged: File,
    bytes: &[u8],
    calls: Publication,
) -> Result<Option<String>, String> {
    let Publication {
        link,
        directory_sync,
        unlink,
        staged_sync,
    } = calls;
    let unwritten = |reason: String| format!("{path:?}: the receipt is not written: {reason}");
    let left = |reason: String| unwritten(format!("{reason}; {part:?} is left as it is"));
    match staged.metadata() {
        Ok(made) if made.is_file() => {
            let offset = match staged.stream_position() {
                Ok(offset) => Some(offset),
                Err(error) if error.kind() == io::ErrorKind::NotSeekable => None,
                Err(error) => {
                    let unread = format!("the staged file's offset is unread: {error}");
                    return Err(left(unread));
                }
            };
            if made.len() != 0 || offset.is_some_and(|offset| offset != 0) {
                let at = offset.map_or(String::new(), |offset| format!(" at offset {offset}"));
                return Err(left(format!(
                    "the staged file holds {} bytes{at}, and the receipt is written only to an \
                     empty staged file at offset 0",
                    made.len()
                )));
            }
        }
        Ok(_) => {}
        Err(error) => {
            let unheld = format!("the staged file's handle gives no attributes: {error}");
            return Err(left(unheld));
        }
    }
    let written = staged
        .write_all(bytes)
        .map_err(|error| (error, "which is not written whole"))
        .and_then(|()| {
            let synced = staged_sync(&staged);
            synced.map_err(|error| (error, "which is written and not synced"))
        });
    let unlinked = |cause: String, short: Option<&str>| match (seen(&staged, path.at), short) {
        (Seen::Absent, _) => unwritten(format!("{cause}; {path:?} is absent")),
        (Seen::Other, _) => unwritten(format!("{cause}; {path:?} names another file, which stays")),
        (Seen::Staged, None) => {
            format!("{path:?} holds the staged file, complete, ahead of fio-run's link: {cause}")
        }
        (Seen::Staged, Some(short)) => {
            format!("{path:?} holds the staged file, {short}: {cause}")
        }
        (Seen::Unread(lookup), _) => {
            format!("{path:?}: what the receipt's name holds is unknown: {cause}; {lookup}")
        }
    };
    if let Err((error, short)) = written {
        let reason = unlinked(error.to_string(), Some(short));
        return Err(unstaged(part, &staged, reason, unlink));
    }
    match seen(&staged, part.at) {
        Seen::Staged => {}
        Seen::Other => {
            let cause = format!("{part:?} names another file, which stays");
            return Err(unlinked(cause, None));
        }
        Seen::Absent => {
            return Err(unlinked(format!("{part:?} is absent"), None));
        }
        Seen::Unread(error) => {
            let cause = format!("{part:?} is unread, and what it names stays: {error}");
            return Err(unlinked(cause, None));
        }
    }
    if let Err(error) = link(part.at, path.at) {
        let reason = match seen(&staged, path.at) {
            Seen::Staged => {
                let linked = format!(
                    "{path:?}: the link reports an error, and the receipt's name holds the \
                     staged file: {error}"
                );
                withdrawn(path, &staged, linked, calls)
            }
            Seen::Unread(lookup) => format!(
                "{path:?}: the link reports an error, and whether the receipt stands is unknown: \
                 {error}; {lookup}"
            ),
            Seen::Other => unwritten(format!("{error}; {path:?} names another file, which stays")),
            Seen::Absent => unwritten(format!("{error}; {path:?} is absent")),
        };
        return Err(unstaged(part, &staged, reason, unlink));
    }
    // `link` resolves `part` by name again, so `installed` verifies that `path` names `staged`.
    let reason = match seen(&staged, path.at) {
        Seen::Staged => None,
        Seen::Other => Some(format!(
            "{path:?} names another file than the receipt fio-run wrote, which stays"
        )),
        Seen::Absent => Some(format!(
            "{path:?} is absent behind the link, and no receipt stands there"
        )),
        Seen::Unread(error) => Some(format!(
            "{path:?} is unread behind the link, and what it names stays: {error}"
        )),
    };
    if let Some(reason) = reason {
        return Err(unstaged(part, &staged, reason, unlink));
    }
    let note = removed(part, &staged, unlink)
        .err()
        .map(|kept| kept.note(part));
    let parent = directory(path.shown);
    match (directory_sync(directory(path.at)), note) {
        (Ok(()), note) => Ok(note),
        (Err(error), note) => {
            let reason = format!("{parent:?} is not synced: {error}");
            let withdrawn = withdrawn(path, &staged, reason, calls);
            Err(note.map_or(withdrawn.clone(), |note| format!("{withdrawn}; {note}")))
        }
    }
}

enum Seen {
    Staged,
    Other,
    Absent,
    Unread(io::Error),
}

fn seen(staged: &File, name: &Path) -> Seen {
    let made = match staged.metadata() {
        Ok(made) => made,
        Err(error) => {
            let unheld = format!("the staged file's handle gives no attributes: {error}");
            return Seen::Unread(io::Error::other(unheld));
        }
    };
    match fs::symlink_metadata(name) {
        Ok(at) if (at.dev(), at.ino()) == (made.dev(), made.ino()) => Seen::Staged,
        Ok(_) => Seen::Other,
        Err(error) if error.kind() == io::ErrorKind::NotFound => Seen::Absent,
        Err(error) => Seen::Unread(error),
    }
}

enum Kept {
    Other,
    Absent,
    Unread(io::Error),
    Unremoved(io::Error, Seen),
}

impl Kept {
    fn note(&self, name: Named<'_>) -> String {
        match self {
            Kept::Other => {
                format!("{name:?} names another file than the one fio-run staged, which stays")
            }
            Kept::Absent => format!("{name:?} is absent, and fio-run removes nothing there"),
            Kept::Unread(error) => format!("{name:?} is unread, and what it names stays: {error}"),
            Kept::Unremoved(error, Seen::Staged) => format!("{name:?} is not removed: {error}"),
            Kept::Unremoved(error, Seen::Absent) => format!(
                "{name:?}: the unlink reports an error, and the name is absent behind it: {error}"
            ),
            Kept::Unremoved(error, Seen::Other) => format!(
                "{name:?}: the unlink reports an error, and the name names another file behind \
                 it, which stays: {error}"
            ),
            Kept::Unremoved(error, Seen::Unread(lookup)) => format!(
                "{name:?}: the unlink reports an error, and what the name names behind it is \
                 unknown: {error}; {lookup}"
            ),
        }
    }
}

/// If another entry replaces `name` after `seen` returns `Seen::Staged`, `unlink` can remove the
/// replacement.
fn removed(name: Named<'_>, staged: &File, unlink: Unlink) -> Result<(), Kept> {
    let at = name.at;
    match seen(staged, at) {
        Seen::Staged => unlink(at).map_err(|error| Kept::Unremoved(error, seen(staged, at))),
        Seen::Other => Err(Kept::Other),
        Seen::Absent => Err(Kept::Absent),
        Seen::Unread(error) => Err(Kept::Unread(error)),
    }
}

fn unstaged(part: Named<'_>, staged: &File, reason: String, unlink: Unlink) -> String {
    match removed(part, staged, unlink) {
        Ok(()) => reason,
        Err(kept) => format!("{reason}; {}", kept.note(part)),
    }
}

fn withdrawn(path: Named<'_>, staged: &File, reason: String, calls: Publication) -> String {
    let Publication {
        directory_sync,
        unlink,
        ..
    } = calls;
    match removed(path, staged, unlink) {
        Ok(()) => match directory_sync(directory(path.at)) {
            Ok(()) => format!("{reason}; the receipt is removed"),
            Err(error) => {
                format!("{reason}; the receipt is removed, and the removal is not synced: {error}")
            }
        },
        Err(Kept::Unremoved(left, Seen::Staged)) => {
            format!("{reason}; the receipt stands and binds the output: {left}")
        }
        Err(kept @ Kept::Unremoved(_, Seen::Absent)) => match directory_sync(directory(path.at)) {
            Ok(()) => format!("{reason}; {}", kept.note(path)),
            Err(error) => format!(
                "{reason}; {}, and the removal is not synced: {error}",
                kept.note(path)
            ),
        },
        Err(kept) => format!("{reason}; {}", kept.note(path)),
    }
}
