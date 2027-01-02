//! The words of `measure-pair` and the one command `lines`.
//!
//! [`observed`] gives a run's ending, the exit status of a run whose lines are written whole
//! with the text of its two streams, and
//! beside it the lines of the run's observation, and writes none of them, so a refused input
//! holds no line by construction; [`run`] writes them, the observation on standard error
//! behind the ending's own lines and behind the lines of standard output. The one file
//! [`observed`] writes is the record of
//! `--record`, which it creates new once the input is taken, ahead of its return, so a second
//! call with the same words meets the entry and is refused.

use std::ffi::{CStr, CString, OsString};
use std::fs::{File, Metadata, OpenOptions};
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use super::cap;
use super::run::{GET_RETRIES, MARKS, Run, Stage, numbered};
use super::{NAME, arrivals, driven, gate, record, rows, schedule};
use crate::fixtures::close;
use crate::measure::input;
use crate::measure::judge::Line;
use crate::measure::reader::{self, Value};
use crate::measure::sha256;
use crate::measure::targets::Targets;
use crate::measure::workload::Workload;
use crate::stream::{block_file_size_signal, catch_file_size_signal};
use crate::tools::measure_drive::{Plan, printed};
use crate::tools::measure_raw_pair::behind::{Behind, duplicate};
use crate::tools::measure_raw_pair::plan::within_ceilings;
use crate::verify_receipts::{DESCRIPTORS, open_followed};

const FILE_MAX_BYTES: u64 = 1 << 20;
const SAMPLES_MAX_BYTES: u64 = 1 << 33;
/// The most bytes of a line of a plan file, without its line feed, that a refusal shows. A
/// plan's longest line, 64 sizes of at most ten digits behind its name, holds fewer.
const PLAN_LINE_MAX_BYTES: usize = 1 << 10;

/// The flag of the client class's sustained rate.
const SUSTAINED: &str = "--sustained-bits-per-second";

const USAGE: &str =
    "usage: measure-pair lines --workload FILE --samples FILE [--samples-sha256 DIGEST]
                           [--plan FILE] [--sustained-bits-per-second N] [--targets FILE]
                           [--record FILE] [--member NAME=NUMBER]...
On the measurement road this tool stands behind measure-drive and ahead of measure-compare:
docs/agents/tools.md, section The measurement road.
Prints the MEASURE lines of one samples file of the host pair on standard output and its notes on
standard error. The first line of the samples file names its form: an object whose form is 2 is a
measuring driver's file, which gives a line for each of seven rows, and an object with workload,
records and rate is the file of the open-loop hit gate's client cell, which gives a line for each
of the four hit-latency rows. A row with no counting sample, with no rank on one side of its
interval or, for a driver's load phase, over a span of no time gives a note and no line. So does
a latency row where more than one in a thousand of the requests it expects ended with another
outcome: a hit row expects the steady GETs of a key of the population, every GET in the hit
gate's file, the large row those of the large object, and the fills' row the steady GETs of a
key outside the population with their fills; the note names both counts. A throughput row
stands on the requests its phase started, counted by record size, the body size of a class of
the workload file: it gives a note with those counts and no line where a record size of positive
weight has no request that the phase started, or where more than one in a thousand of the
requests of one record size ended otherwise than as an acknowledged fill in the load phase or a
hit in the saturation phase. It gives a note with the phase's mean count of requests in flight
and no line where that mean, the sum of each row's end less its start over the phase's span, is
under 0.95 of the workload file's concurrency; a mean at the bound gives the line. A phase that
breaks the bound by record size gives that bound's note alone, and the record states its mean.
It gives a note and no line as well where the requests of the phase that ended otherwise held,
each from its start to its end, more than a twentieth of the phase's slot time, its span times
the workload file's concurrency: the count of such requests bounds no time, and the mean counts
them as in flight. A phase at that bound gives the line.
A driver's file whose header states debug_assertions as true gives no latency line and no
throughput line, and one note: the driver ran with debug assertions, and its lines are no lines
of the kind; beside --targets it gives that note alone as well. The exit status is 0 and
--record still states the file's counts. A driver's file
whose header holds no member debug_assertions is refused, and the refusal names the member.
A driver's header states the patch set of the program that ran the driver as its member patches:
null where that program linked no native install, and otherwise the client's pair and the owner's,
each the patch set's digest as the install gave it and as the commit gives it, with null in the
owner's place where the run's order stated none. A driver's file is refused, with the digests it
states, where its header holds no member patches, where a pair holds null for the install's
digest, where a pair's two digests differ and where the owner's pair differs from the client's.
Each line carries its file's mark as a member of the line's members, under the mark's name at
the number 1, behind the members the run names: no_install from a driver's file whose patches is
null, owner_unstated from one whose owner's pair is null, and no_digests from the hit gate's
file, whose form states no digests. A line from a driver's file that states both pairs carries no
mark. A driver's header whose members name a mark is refused, and a --member word that names one
is a usage fault.
A driver's row holds, behind its owner, order, the count of the run's calls that the client
admitted ahead of it, in_flight, the count of requests the client held admitted directly behind
its admission, itself among them, and engine_us, the instant of the engine's admission as the
client reported it or null, which the command holds to its form and reads for nothing. A
driver's file is refused where two of its rows hold one order, where a row holds another order
than the count of the file's rows ahead of it by their order, which counts from 0 through the
load and the steady phase and passes over one order for each read-back of the closing line ahead
of the saturation, where within a phase a row that
started behind another holds a smaller order, and where a row's in_flight stands under one more
than the count of the rows of its phase admitted ahead of it that end behind its start, or above
one more than the count of those that end at or behind its start, the miss that a steady fill
answers not among them.
Each opening and closing line of a driver's phase states what the client counted at that bound,
read outside the phase's span: counters, six counts of the client's port in one order, the
port's five allowance counts, of inbound bandwidth, outbound bandwidth, packets a second,
tracked connections and link-local traffic, and then the receiving port's count of missed
frames, each a whole
number or null where the client gave none, and handle_counters, the client's own counters, each
a whole number under the name the client gives it, with a counter the client does not have
absent. Behind those two a phase line states poll_turns, a whole number, the cumulative
count of turns of the thread that turns the client's poll, read at that bound, and a header
whose members name poll_turns is refused, since the count belongs to a phase's bound. A
file whose phase lines state counters is one offered for a candidate, and the command
refuses, with exit 1, no line and no record, such a
file whose opening or closing line of load, steady or saturation states no poll_turns and one
whose count stands lower on a phase's closing line than on its opening line, by one
sentence that names the line, the phase and the fault. Equal counts are taken, and no order is
held between two phases. The counts are held once every line of the file stands in its form,
so a fault of a line's form is named ahead of a fault of a count.
Beside the count a phase line may state two times of the thread that turns the
client's poll, each a whole number read at that bound: poll_cpu_us, its cumulative CPU time
in microseconds; and, on a closing line
alone, poll_longest_us, its longest turn of the phase in microseconds. A line with no such
reading states no such member, and a header whose members name poll_turns, poll_cpu_us or
poll_longest_us is refused,
since each belongs to a phase's bound. In a file of which any phase line states poll_cpu_us or
poll_longest_us, each opening and closing line of load, steady and saturation states
poll_cpu_us and each of their closing lines poll_longest_us, but for a phase whose two lines
state equal counts of turns, which states no longest turn. The file is
refused at the first phase line, in the file's order, that lacks a reading it has to state,
that states a longest turn of a phase whose lines count no turn, or that closes a phase or
the read-back with a poll_cpu_us under its opening line's. The two times are held behind the
counts, so a fault of a count is named ahead of a fault of a time. The three readings enter
the record
alone.
Between the closing line of steady and the opening line of saturation stand the opening
and the closing line of read_back, with the same members and no row between them; the two lines
bound the read-back's checks and open no measured phase, and the command reads them for no
span, count, width or rate and requires no poll_turns of them. A driver's file whose phase
lines state no counters and that holds
no lines of read_back is the earlier form: every phase line of a file is of the form of its
first one, so a file that states counters on some lines alone is refused, and so is a row
between the two lines of read_back. A file of the earlier form states no poll_turns, and none
is asked of it: it reads as that form and stands for no candidate. A file that states counters may hold one group of page
lines directly ahead of the opening line of saturation and one directly behind its closing
line, each a reading of the volume's statistics page at that bound of the span in the raw
volume case's forms: the three lines of a page, or the one line of a reading that gave none
with its state. No line reads a group, and none of the command's notes on its lines does:
the record's volume_page alone states the two groups, with a note of its own. A second group
at a place, a group at another place and one in a file of the earlier form are refused. The
owner's port is not read in a driven run: an owner reports no counters to a client, and the
record says so.
--sustained-bits-per-second gives the client class's sustained rate in bits a second on the
wire, a whole number above 0, as the run's order states it. It is required beside a driver's
file, which is refused without it, and taken beside the hit gate's file, where it changes no
line. From it and the workload file the command derives the cap of each throughput row, the
most body bytes a second of the workload's mix that the rate carries: a datagram costs its bytes
and 42 of Ethernet, IPv4 and UDP headers; an object crosses as its metadata and body in DATA
datagrams of at most 8,192 bytes of payload behind a header of 192; a hit of the mix costs one
object of each class by its weight toward the client, and a fill one datagram of a header more
for each object; the cap is the mix's body bytes over those wire bytes, times the rate over 8,
rounded down. The cap is the raw wire's limit, one figure for the raw path and for a candidate
alike. The START and the COMPLETE of a served GET, and the BEGIN and the PREPARE of a served
fill where they are more than the one request the rule counts for a fill, are the cache's own
framing and are left out of the cap on purpose: that framing costs bytes on the wire that the
rule does not count; the cost belongs to the served path and is no cap. The rows
hit-throughput and fill-throughput, under
the workload file's kind, print the lesser of the phase's figure
and the row's cap for value, low and high. At 3,750,000,000 bits a second and the kind's four
classes the caps are 454,865,233 bytes a second for hits and 453,357,029 for fills.
Beside a driver's file a workload file is refused at exit 1, beside --plan and without it,
where one of its object_bytes or of its metadata_bytes stands above 4,294,967,296, the most
bytes a driver's plan holds for a size: no driver ran such a workload, and the command derives
no cap for it. Beside a samples file of either form a workload file whose sizes.volume_gib is
above 95 or whose rates.requests_per_second is above 13,900 is refused at exit 1.
Beside each latency line it prints from a driver's file the command writes one note on standard
error that names the row and the phase steady and states how far the client's counter
fetch.get_retries rose over the phase, its closing reading less its opening one, or the word
unknown where either reading is missing, as in every file of the earlier form, or the later
is the lower. The count is of GET retries that fell due in the phase; it names no request and
changes no member or figure of a line.
A driver's header may state, as caller, how the driver takes the client's decisions, which a
measuring driver states as polling: the command holds the member to a text and decides nothing
on it, and a header without it is read.
Behind the notes of a driver's file that the command takes, where the header states no debug
build, standard error also holds an observation of the steady phase, each line opened with the
words measure-pair: observed: and none of them a note. For each body size among the steady hits one
line gives the count of hits that arrived beside a request in flight, behind a gap shorter than
250 microseconds with none in flight, idle behind 250 microseconds or more with none in flight,
and first or with an unknown predecessor; the idle share of the successful reads whose form is
known, a successful read being a GET that hit and no miss, as a decimal of three places rounded
down, ahead of the count of those reads, or the words that no form is known; the median of end
less start for each form; and the median, the
99th percentile and the greatest of a start less its intended send. The rows are read in the
order of their starts, and a request in flight is a GET that hit or a fill that was acknowledged
or failed, from its start to its end, so a row that starts at the microsecond of that end
starts behind a gap of 0: beside is read from requests and not from commands, so a
large hit counts as holding between two of its commands, and one line says so. For each body
size among the steady fills one line gives their count and the median, the 99th percentile and
the greatest of a fill's first attempt less its miss's end, an interval that includes the work
ahead of the offer and does not isolate the copy. The observation enters no target, no noise
reading and no row's computation, and no line, note, exit status or record member reads it.
The command writes it behind the lines of standard output, so that its bytes take no room of
theirs where the two streams are one file. Where the two are one regular file under an offset
each, as a shell's > log 2> log opens them, each write on standard error is first moved up to
standard output's offset, so the observation overwrites no line; the notes may be overwritten.
Where an offset of such a file is not read or not moved, that write on standard error is not
made. Where the command cannot tell whether the two streams are one file, since the status of
one is not read, it writes its notes and no observation. Each note is then written where
standard error's own offset stands. That is a limit of the command: where the two streams are
one regular file under an offset each all the same and the lines are not written whole, the
note that says so can stand over lines that the file holds. The sign of lines that are not
written whole is the exit status 3, and no text of such a file.
A driver's file is refused where its header or its rows differ from the tape of the workload
file and the header's seed, where it holds another count of load rows or of steady GETs than
that tape gives or other counts in its closing line than its rows give, where a row of the
load or of the saturation phase, a closed loop, holds an intended send earlier than its start,
which the refusal names by its line and its phase, where a row of a
closed loop starts ahead of the row before
it or holds a smaller order than it, or the loop holds more requests in flight than the
workload file's concurrency, by its stamps or by the greatest in_flight of its rows, where the
saturation phase spans less than its saturation_s or a
row of it starts at or behind its begin plus saturation_s in microseconds, where
it holds no closing line, and where it ends in a failed line, which the refusal names. How many
requests the saturation phase made is the file's word: its rows follow the tape's saturation
section in order, from its start again where it ends. A steady
fill is refused unless it stands directly behind a miss of its key and intended send, is
first tried at or behind that miss's end and holds a greater order than that miss, and a steady
miss unless a fill row stands directly
behind it. A steady GET first tried ahead of the steady GET before it is refused, since the
driver's open loop offers its calls in the tape's order; a fill's first attempt and a steady
row's start are held to no such order. A steady GET behind a fill is refused where it is first
tried behind the end of the fill's miss and ahead of the fill's first attempt, since that loop
queues a fill, once its miss is read, ahead of every later GET. A steady GET is refused where
it was due at the first attempt of an earlier steady row that started behind that attempt and
is first tried behind that row's end or behind another steady row's end that stands behind that
row's start, since the turn that admits a call answered busy offers every GET whose time has
come, and an end read behind that admission is the end of that turn or of a later one. A
steady GET first tried behind
two ends of earlier steady rows that differ and stand at or behind its intended send is
refused, since a turn of that loop gives one end to every request it decides and stands behind
the offer of every call whose time has come. Beside a
driver's file a workload file whose restart_span_s is above its steady_s is refused. The hit
gate's file is refused where its header names another workload than request-weighted or
large-object, the two the cell runs, where its header differs
from the workload file, whose weights it states under either name: the command ties no name to
weights, so the file of a run of the large-object workload, whose header states the weights 0, 0,
1 and 0, is taken beside a workload file of those weights alone, where
its header plans more than 4,194,304 requests, the most one run of
the cell plans, where it holds another count of lines than its header plans, where a
line's intended send or record is off the schedule its rate and seed give or its source is not
the header's, where the first line is admitted behind its first attempt, since the cell's client
starts a run with no request in flight, where a line is first tried or admitted ahead of the
line before it, where a line is admitted behind its first attempt and ahead of every earlier
line's end, since the cell's client refuses a GET for pressure alone, which clears where a GET
retires, behind its end, where a line is first tried behind an earlier line's first attempt or admission
that stands at or behind its own intended send, a pass of the cell's loop at which its GET was
due, where a line is first tried behind two ends of earlier
lines that differ and stand at or behind its own intended send, since a pass of that loop runs
one turn, which gives one end to every GET it decides, each two such ends held behind an earlier
line that ended in an error ahead of the later of the two only where the earlier of them
stands at or behind the second pass behind the greatest such end, since the pass that retires
such a GET can run further turns, each at or behind that GET's end, and where
more of its GETs stand
between admission and end at one instant than its
header's slots. Its header names no kind and no workload digest: its lines take their kind, and
the large row its size, from the workload file given, and the record's workload_sha256 is that
file's digest, which the samples file does not attest.
A file of either form in which a latency row counts more than 33,554,432 samples is refused,
whichever rows a targets file selects. The workload file, a targets file and a plan file hold
at most 1 MiB
and the samples file at most 8 GiB. Of a driver's file each line that holds an object, its
first line and the opening and closing lines of its phases among them, which hold a client's
names, holds at most 65,536 bytes and each row at most 4,096; of the hit gate's file the first
line holds at most 65,536 bytes and every other line at most 4,096. A line's bytes are counted
without its line feed.
--samples-sha256 gives the SHA-256 that the run stated of its samples file, 64 lowercase
hexadecimal digits; a value of another form is a usage fault. A samples file whose bytes have
another SHA-256 is refused by its path, with both digests in the refusal, directly behind the
read of the file and ahead of every refusal of its content; a file that the read itself
refuses, one above 8 GiB among them, is refused for that, with no digest. A file refused for
its digest prints no line and creates no record, as every refused input does. The flag is
optional, and a samples file reads without it as well.
--plan gives, beside a driver's file, a plan file of the run. The
command builds the plan again from the workload file's bytes and the samples header's run, the
seven lines that measure-drive plan prints for them, and holds FILE to it line by line. A file
whose line differs is refused by its path, with the first such line named and both texts of it,
or, where FILE's line is longer than 1,024 bytes, more than a line of a plan holds, with that in
its text's place;
so is a file that lacks a line, whose last line ends with no line feed or that holds bytes
behind the seventh line, and a header's run for which the workload file yields no plan, a run
that begins with two hyphens among them, which measure-drive plan takes as no value of --run.
A plan
file that the read refuses, one above 1 MiB among them, is refused for that ahead of every line.
A file
refused for its plan prints no line and creates no record. The flag is optional, and beside the
hit gate's file, whose cell runs no plan, it is refused. What the command holds is that FILE is
the plan the workload file yields for the header's run, and plan_sha256 names the file the
command was given. No samples file states which plan file its driver read: a plan that differs
from FILE in a value that neither the header nor the rows show, the body size of a class the
tape never names among them, gives the same samples file.
--targets prints a line only for a row the targets file holds, with a note for each row left
out. --member adds one member to every line printed for the hit gate's file and is refused beside a
driver's file, whose header names the run's members. --record creates FILE new, with the mode
0644 at most so that no group and no other account can write it, ahead of the
lines, with one JSON object of the run's counts, its table by object size, the two counts of
each latency row, its closed-loop rates and, for a driver's file, each closed-loop phase's mean
count of requests in flight, the steady phase's greatest in_flight as that phase's count in
flight, under held_share the share of each closed-loop phase's slot time that its
requests of another outcome held, a number of at most three decimals rounded up, and null for
a phase that spans no time, written also
where the phase's throughput row gives no line, the header's debug_assertions, each phase's two
readings of the port's six counts with
each count's difference, which is null where a reading is missing or the later is the lower,
under poll, for each of the three phases, the CPU time that the thread that turns the client's
poll took in it, the count of that thread's turns in it and its longest turn of it, each null
where the phase's lines state no reading for it and never 0 in its place, and behind them
longest_span, the fixed word turn-call for what a longest turn spans: the call of one turn of
the polling thread, from the turn's own time, read as it takes the table's work, to one reading
of the same clock as the call returns, behind the turn's publication and its wakes. It leaves
out the wait for the table's lock ahead of the turn's time, the recovery of the port, the look
at the port and the wait between two turns; it is wall time in whole microseconds on the
runtime's clock, which holds time the thread spent off its processor; and it is taken over
each turn that the phase's two lines count between them. It is no bound on the wait of a
datagram,
under volume_page the two groups of page lines around the saturation as the file states them,
a side the file does not hold as missing, and a note that the saturation span has no
attribution where the two are no pair,
the sustained rate as given, for each of the three phases the cap that applies to it with the
phase's figure ahead of the cap,
the sentence that the owner's port is not read and, where the
header states one, its caller as the header states it, so a record without that member states
nothing of the caller's form; an entry that stands at FILE's last name in the directory the
command opened is refused. The
record names the SHA-256 of the samples file's bytes as
samples_sha256, alike with --samples-sha256 and without it, and, for a driver's file, its
header's run and members and, where --plan was given and the plan held, the SHA-256 of the plan
file's bytes as plan_sha256: a record of a driver's file without that member is of a call that
was given no plan, and states that none was held. The command opens FILE's directory once and
holds it, writes the record whole into a file that has no name in that directory, syncs it and
then links it there at FILE's last name by a call that replaces nothing, so the record stands
in the directory that was opened, also where its name is given to another directory meanwhile.
Behind the link it syncs the record once more, under its name; where that sync fails the entry
stands, and the command says that the record is linked and its sync behind the link failed: exit 1.
Where the
write or its sync fails no entry is made, and where an entry stands at that name in the held
directory when the link is
made, that entry stays as it is and the command exits 1: the command removes no entry by its
path at any point. Behind the link, whatever it returned, the command reads FILE's last name
once in the held directory, with no link followed. The record's own file there, with a name
of its own, is a record written. Behind a link that returned no error, another file or no
entry there, or a name that does not read, is a record whose writing is unknown: exit 1. A
link can also make its entry and still return an error: behind a link that returned one,
another file or no entry is a record not written;
and where the name does not read, the command says that whether the record is written is
unknown and exits 1; so it says where the name is not the record's own and the file it wrote
holds a link all the same, where the name was the record's own and the file it wrote
holds no link behind the look, and where the link count of the file it wrote is not read. A FILE that names a directory, one that ends in a slash or whose
last name is . or .., is
refused, and so is a FILE of 4,096 bytes or more, which with its ending NUL passes the system's
bound for a path, with the system's words for a name too long, also where its directory and its
last name each fit.
FILE's directory must stand on a file system that takes a file with no name
(an open with O_TMPFILE), and the host must mount /proc, under whose thread-self/fd the command
names the held directory and the open file by the calling thread's descriptors; where either
is missing the record is not written, with the system's text, and the
command takes no other road to FILE. The command does not hold /proc to the system's process
file system: a stand-in for it, another tree at that path, is not detected as one, and the
command then opens and links what the names under that tree give. The look behind the link
holds FILE's name to the file the command wrote, so a link that such a tree turns to another
file is exit 1 with the record's writing unknown; what else the tree's names give is not held.
The sync covers the record's bytes and not the directory
entry that the link makes, so a host crash behind the command's end can leave no entry at FILE.
Exit 0 once the lines are written whole. Exit 1 for an input refused or unread, for a record not
written, for one whose writing is unknown and for one that is linked and whose sync behind the
link failed, with standard output empty. Exit 2 for a usage
fault, a target other than 64-bit
Linux on x86-64 or aarch64, or a SIGXFSZ that cannot be caught. Exit 3 where the lines are not
written whole: standard output's descriptor is not duplicated, so that no write of the lines is
tried, a write of the lines
returns an error, or, where standard output is a regular file, the sync of that file's data
behind the write or the close behind that fails; standard output may then hold none, part or
all of the
lines, and a record that --record created
stands.
The command catches SIGXFSZ, so a write that a soft file size limit stops returns its error: a
record at the limit is exit 1 and lines at it are exit 3. Where the signal cannot be caught the
command blocks it in the calling thread ahead of that exit 2's one line, and it stays blocked
where the block succeeds; with the block refused as well, that line is written under the action
the signal had at the tool's start.
An allocation the allocator refuses ends the process by a signal, with no exit status of the
tool's. The reservations of an input file's buffer, of the rows of the hit gate's file, one
for each line its header plans, and of the hit gate judge's JSON reader for that file's header
and lines are the allocations whose refusal the tool detects, as exit 1.";

#[derive(Debug)]
struct Asked {
    workload: PathBuf,
    samples: PathBuf,
    /// The SHA-256 that the run stated of its samples file, where the words give one.
    samples_sha256: Option<String>,
    /// The plan file the words give for the run, where they give one.
    plan: Option<PathBuf>,
    /// The client class's sustained rate in bits a second, where the words give one.
    sustained: Option<u64>,
    targets: Option<PathBuf>,
    record: Option<PathBuf>,
    members: Vec<(String, u64)>,
}

/// A run's ending: the exit status of the run where its text for standard output is written
/// whole, that text, and the lines for standard error.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Ended {
    pub(super) code: u8,
    pub(super) out: String,
    pub(super) err: Vec<String>,
}

/// `run` first catches SIGXFSZ for the process, so a write that a soft file size limit stops,
/// of the record or of standard output where that is a file, returns an error in place of
/// ending the run by the signal: a record not written is exit 1 and lines not written whole
/// are exit 3. Exit 1 is also a record whose writing is unknown, as where its name goes
/// between the look at the name and the read of the file's link count, and a record that is
/// linked and whose second sync, behind the link, failed. The handler stays installed for the
/// process behind the return, a usage fault
/// among the returns, and where it cannot be installed SIGXFSZ stays blocked in the calling
/// thread where the block succeeds; with the block refused as well, the one line on standard
/// error is written under the action the signal had at the tool's start: a caller that keeps a
/// signal policy of its own starts the tool in a child.
/// Descriptors 1 and 2 keep naming the same open files from the call to its return, since the
/// command compares its two standard streams once: a caller that gives a stream another file
/// meanwhile starts the tool in a child.
pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    entered(args, catch_file_size_signal)
}

/// `entered` is [`run`] with `catch` as the step that installs the SIGXFSZ handler. Where
/// `catch` fails, `entered` blocks SIGXFSZ in the calling thread, writes one line on standard
/// error and returns 2 ahead of every read. With the signal blocked, that line's write returns
/// its error where standard error is a file at its soft file size limit, and the run still
/// returns 2; if the block fails as well, the write runs under the action SIGXFSZ had at the
/// tool's start.
pub(crate) fn entered(args: &[OsString], catch: fn() -> io::Result<()>) -> u8 {
    let mut err = io::stderr();
    if let Err(error) = catch() {
        let _ = block_file_size_signal();
        let _ = writeln!(err, "{NAME}: SIGXFSZ cannot be caught: {error}");
        return 2;
    }
    let (ended, observed) = observed(args);
    // The lines go to a duplicate of the descriptor, as the driver's command prints its text. The
    // duplicate is asked of the stream's number, so a standard output that is closed is the
    // duplication's error and no borrow of a closed descriptor.
    let out = || duplicate(libc::STDOUT_FILENO).map(File::from);
    let mut err = Behind::new(err);
    // Streams that were not compared may be one file, where an observation could stand over a line.
    let observed = if err.compared() { observed } else { Vec::new() };
    written(&ended, &observed, &mut err, out, File::sync_data, close)
}

/// Writes an ending and the observation beside it, and returns the run's exit status: the
/// ending's lines for standard error on `err`, then its text for standard output on the
/// file that `out` gives, then the observation's lines on `err`. The observation so stands
/// behind the ending's own lines on standard error and behind the lines on standard output:
/// where the two streams are one file under a size limit, no byte of the observation takes
/// the room of a line. A write on `err` that fails is passed over. The text for standard
/// output goes through the driver's command's `printed`, with `sync` and `close` as that
/// print's two steps behind its write, and an ending that holds no such text asks for no
/// file. A text for standard output that is not written whole, where `out` gives no file or
/// the write, the sync or the close fails, gives one more line on `err` and the status 3, in
/// place of the ending's. That line is written in each such end, whatever the comparison of
/// the two streams gave: lines that standard output refuses are told on standard error, at a
/// status that is not 0. Where the two streams were not compared, the command's `err` writes
/// the line at standard error's own offset, and where both are one regular file under an
/// offset each all the same it can stand over lines of that file: the status 3 is the sign
/// of such an end, and the file's text is not.
fn written(
    ended: &Ended,
    observed: &[String],
    err: &mut impl Write,
    out: impl FnOnce() -> io::Result<File>,
    sync: impl FnOnce(&File) -> io::Result<()>,
    close: impl FnOnce(File) -> io::Result<()>,
) -> u8 {
    for line in &ended.err {
        let _ = writeln!(err, "{line}");
    }
    let mut code = ended.code;
    if !ended.out.is_empty()
        && let Err(error) = out().and_then(|out| printed(out, &ended.out, sync, close))
    {
        let _ = writeln!(err, "{NAME}: the lines are not written whole: {error}");
        code = 3;
    }
    for line in observed {
        let _ = writeln!(err, "{line}");
    }
    code
}

/// The ending of a run and, apart from it, the lines of the observation of a driver's file,
/// which stand on standard error behind the ending's own. A refused run holds none.
pub(super) fn observed(args: &[OsString]) -> (Ended, Vec<String>) {
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    let refused = |code: u8, reason: String| {
        let (out, err) = (String::new(), vec![reason]);
        (Ended { code, out, err }, Vec::new())
    };
    match input::admit(os, arch, args, arguments) {
        Err(reason) => refused(2, format!("{NAME}: {reason}\n{USAGE}")),
        Ok(asked) => {
            judged(&asked).unwrap_or_else(|reason| refused(1, format!("{NAME}: {reason}")))
        }
    }
}

/// The member of a `--member` word, `NAME=NUMBER` with a name and a whole number.
fn member(word: &OsString) -> Option<(String, u64)> {
    let (name, number) = word.to_str()?.rsplit_once('=')?;
    if name.is_empty() || !number.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    Some((name.to_owned(), number.parse().ok()?))
}

/// The digest of a `--samples-sha256` word: 64 lowercase hexadecimal digits.
fn stated(word: &OsString) -> Option<String> {
    let digest = word.to_str().filter(|digest| sha256::is_hex(digest));
    digest.map(str::to_owned)
}

fn arguments(args: &[OsString]) -> Result<Asked, String> {
    let rest = match args.split_first() {
        Some((word, rest)) if word == "lines" => rest,
        Some((word, _)) => return Err(format!("unknown word {word:?}")),
        None => return Err("the word is missing".to_owned()),
    };
    let (mut members, mut others) = (Vec::<(String, u64)>::new(), Vec::new());
    let mut words = rest.iter();
    while let Some(flag) = words.next() {
        if flag != "--member" {
            others.push(flag.clone());
            others.extend(words.next().cloned());
            continue;
        }
        let named = words.next().and_then(member);
        let named = named.ok_or("--member takes NAME=NUMBER, a name and a whole number")?;
        if members.iter().any(|(name, _)| *name == named.0) {
            return Err(format!("--member names {:?} twice", named.0));
        }
        if MARKS.contains(&named.0.as_str()) {
            let name = &named.0;
            return Err(format!("--member names {name:?}, a mark of this command"));
        }
        members.push(named);
    }
    let names = [
        "--workload",
        "--samples",
        "--samples-sha256",
        "--plan",
        SUSTAINED,
        "--targets",
        "--record",
    ];
    let [workload, samples, digest, plan, sustained, targets, record] =
        input::flags(&others, names)?;
    let digest = digest
        .map(|word| stated(word).ok_or("--samples-sha256 takes 64 lowercase hexadecimal digits"));
    let sustained = sustained.map(|word| {
        let bits = word.to_str().filter(|bits| !bits.starts_with('+'));
        let bits = bits.and_then(|bits| bits.parse::<u64>().ok());
        bits.filter(|bits| *bits > 0)
            .ok_or(format!("{SUSTAINED} takes a whole number above 0"))
    });
    Ok(Asked {
        workload: PathBuf::from(workload.ok_or("--workload is missing")?),
        samples: PathBuf::from(samples.ok_or("--samples is missing")?),
        samples_sha256: digest.transpose()?,
        plan: plan.map(PathBuf::from),
        sustained: sustained.transpose()?,
        targets: targets.map(PathBuf::from),
        record: record.map(PathBuf::from),
        members,
    })
}

/// The ending of `asked` at exit 0, its lines and its notes, and beside it the observation of
/// a driver's file, with the record created where `asked` names one.
///
/// # Errors
///
/// The reason of an input refused or unread, a workload file above the span's or the rate's
/// ceiling among them, or of a record's publication as [`created`] gives it: a record not
/// written, one whose writing is unknown, as where its name goes between the look at the name
/// and the read of the file's link count, and one that is linked and whose second sync,
/// behind the link, failed.
fn judged(asked: &Asked) -> Result<(Ended, Vec<String>), String> {
    let named = |path: &Path, reason: String| format!("{path:?}: {reason}");
    let read = |path: &Path, limit| input::file(path, limit).map_err(|reason| named(path, reason));
    let workload = Workload::read(&read(&asked.workload, FILE_MAX_BYTES)?)
        .map_err(|refusal| named(&asked.workload, refusal.to_string()))?;
    within_ceilings(&workload).map_err(|reason| named(&asked.workload, reason))?;
    let targets = match &asked.targets {
        Some(path) => {
            let targets = Targets::read(&read(path, FILE_MAX_BYTES)?, workload.kind());
            Some((
                path,
                targets.map_err(|refusal| named(path, refusal.to_string()))?,
            ))
        }
        None => None,
    };
    let refused = |reason: String| named(&asked.samples, reason);
    let bytes = read(&asked.samples, SAMPLES_MAX_BYTES)?;
    // The digest is of the bytes as read, and the comparison stands directly behind the read,
    // ahead of every refusal of their content, so a file that is read and holds other bytes
    // than the run stated is refused whatever it holds.
    let taken = sha256::hex(&bytes);
    if let Some(stated) = &asked.samples_sha256
        && *stated != taken
    {
        return Err(refused(format!(
            "the SHA-256 of its bytes is {taken}, and --samples-sha256 gives {stated}"
        )));
    }
    let first = bytes.split(|&byte| byte == b'\n').next();
    let first = first.unwrap_or_default();
    if first.len() > driven::HEADER_MAX_BYTES {
        let limit = driven::HEADER_MAX_BYTES;
        return Err(refused(format!("line 1 is longer than {limit} bytes")));
    }
    let Ok(Value::Object(header)) = reader::parse(first) else {
        return Err(refused("line 1 is no JSON object".to_owned()));
    };
    let holds = |key: &str| header.iter().find(|(name, _)| name == key);
    let gated = ["workload", "records", "rate"];
    let (run, plan, wire) = if matches!(holds("form"), Some((_, Value::Integer(driven::FORM)))) {
        if !asked.members.is_empty() {
            let beside = "--member stands beside a driver's file, whose header names its members";
            return Err(refused(beside.to_owned()));
        }
        // A driver's throughput lines stand under the cap, so its file is read beside the rate
        // the cap is derived from.
        let bits = asked.sustained.ok_or_else(|| {
            refused(format!(
                "a driver's file is read beside {SUSTAINED}, the client class's sustained rate, \
                 and the words give none"
            ))
        })?;
        // A driver's plan holds each size of a class to its bound, so a workload file with a
        // size past that bound is the workload of no driven run, beside a plan and without
        // one, and no cap is computed for it.
        Plan::classes(
            usize::BITS,
            workload.object_bytes(),
            workload.metadata_bytes(),
        )
        .map_err(|reason| {
            refused(format!(
                "the workload file holds a class that no plan of a driver holds: {reason}"
            ))
        })?;
        // The plan's bound holds each body size to 2^32 bytes and the workload reader holds
        // the weights' sum to 2^32, so the mix holds at most 2^64 body bytes, and its product
        // with a rate under 2^64 stands in 128 bits. The reader also holds each body to 1 byte
        // or more and the weights' sum to 1 or more, so the wire bytes the rule divides by are
        // above 0: the rule gives a cap.
        let caps = cap::caps(&workload, bits).expect("a mix inside the plan's sizes has a cap");
        let driven = driven::read(&bytes).map_err(refused)?;
        drop(bytes);
        schedule::held(&workload, &driven).map_err(refused)?;
        // The plan is held behind the schedule, which holds the header to the workload file.
        let plan = asked.plan.as_deref();
        let plan = plan.map(|path| planned(path, &workload, &driven.name));
        let plan = plan.transpose()?;
        let run = driven.run(workload.population_objects());
        (run, plan, Some((bits, caps)))
    } else if gated.iter().all(|key| holds(key).is_some()) {
        if asked.plan.is_some() {
            let beside = "--plan stands beside the hit gate's file, whose cell runs no plan";
            return Err(refused(beside.to_owned()));
        }
        let mut run = gate::read(bytes, &workload).map_err(refused)?;
        run.members.clone_from(&asked.members);
        (run, None, None)
    } else {
        return Err(refused("line 1 is no header of a samples form".to_owned()));
    };
    let caps = wire.map(|(_, caps)| caps);
    let verdict = rows::lines(&workload, &run, caps).map_err(refused)?;
    let verdict = match targets {
        Some((path, targets)) => verdict
            .select(&targets)
            .map_err(|refusal| named(path, refusal.to_string()))?,
        None => verdict,
    };
    let prefixed = |lines: &[String], what: &str| -> Vec<String> {
        let lines = lines.iter();
        lines.map(|line| format!("{NAME}: {what}{line}")).collect()
    };
    // The notes on the client's retries stand behind the verdict's own.
    let notes = verdict.notes().iter().cloned();
    let notes = notes.chain(retried(&run, verdict.lines()));
    let notes: Vec<String> = notes.collect();
    let ended = Ended {
        code: 0,
        out: membered(&verdict.text(), &run.members, run.mark),
        err: prefixed(&notes, ""),
    };
    let observed = prefixed(&arrivals::observed(&run), "observed: ");
    // The record is published last: the ending and the observation stand computed ahead of
    // it, so no computation of the run stands between a record that is linked and the return.
    if let Some(path) = &asked.record {
        let text = record::text(&workload, &run, &taken, plan.as_deref(), wire);
        published(path, &text)?;
    }
    Ok((ended, observed))
}

/// The notes of a run on the client's retries: one for each latency line among `lines`, the
/// lines the command prints, from a driver's file, and none from the hit gate's.
/// Each names its row and the steady phase, which every latency row stands on, and states how
/// far the client's counter [`GET_RETRIES`] rose over that phase, or the word `unknown` where
/// the phase's two lines do not give the rise: a reading is missing, as in a file of the
/// earlier form, or the later one is the lower.
fn retried(run: &Run, lines: &[Line]) -> Vec<String> {
    let steady = run.phases.iter().find(|phase| phase.stage == Stage::Steady);
    let Some(steady) = steady else {
        return Vec::new();
    };
    let rise = steady.get_retries();
    let rise = rise.map_or("is unknown".to_owned(), |rise| format!("is {rise}"));
    let printed = |row: &&&str| lines.iter().any(|line| line.name() == **row);
    // The first five rows are the latency rows, each over requests of the steady phase.
    let latency = rows::ROWS[..5].iter().filter(printed);
    latency
        .map(|row| format!("{row}: phase steady: the rise of the client's {GET_RETRIES} {rise}"))
        .collect()
}

/// Holds the plan file at `path` to the plan that the bytes of `workload` yield for `run`, the
/// name a driver's header states, and returns the SHA-256 of the file's bytes. The plan is
/// built again from the workload reader's values and its digest of the file it read, the
/// values `measure-drive plan` hands the plan's constructor, and its one text is compared
/// with the file line by line. A run that `measure-drive plan` does not take as the value of
/// its `--run`, one that begins with two hyphens, yields no plan: the run is put to the
/// reader of that word, [`input::flags`], so the command holds no plan that the producer
/// does not print. What this holds is the file it is given: a samples file states
/// no plan, so nothing here shows which plan file the driver read.
///
/// # Errors
///
/// The path with the cause: a file unread; a run for which the workload file yields no plan;
/// the first line that differs, by its name, with both texts of it or, for a line of the
/// file longer than [`PLAN_LINE_MAX_BYTES`], with that in its text's place, or as absent or
/// as ended with no line feed; or bytes behind the seventh line.
fn planned(path: &Path, workload: &Workload, run: &str) -> Result<String, String> {
    let named = |reason: String| format!("{path:?}: {reason}");
    let handed = input::file(path, FILE_MAX_BYTES).map_err(named)?;
    let unplanned =
        |reason| format!("the workload file yields no plan for the run {run:?}: {reason}");
    let word = ["--run", run].map(OsString::from);
    let unworded = |reason| format!("measure-drive plan takes no such run: {reason}");
    let admitted = input::flags(&word, ["--run"]).map_err(unworded);
    admitted.map_err(|reason| named(unplanned(reason)))?;
    let yielded = Plan::new(
        run,
        workload.object_bytes(),
        workload.metadata_bytes(),
        workload.concurrency(),
        workload.steady_s(),
        workload.saturation_s(),
        workload.sha256(),
    );
    let yielded = yielded.map_err(|reason| named(unplanned(reason)))?.text();
    /// `line` without its line feed, where it ends with one.
    fn bare(line: &[u8]) -> &[u8] {
        line.strip_suffix(b"\n").unwrap_or(line)
    }
    let shown = |line: &[u8]| String::from_utf8_lossy(bare(line)).into_owned();
    let mut lines = handed.split_inclusive(|&byte| byte == b'\n');
    for line in yielded.split_inclusive('\n') {
        let (name, line) = (line.split(' ').next().unwrap_or_default(), line.as_bytes());
        let differs = match lines.next() {
            Some(found) if found == line => continue,
            Some(found) if bare(found).len() > PLAN_LINE_MAX_BYTES => {
                format!("is longer than {PLAN_LINE_MAX_BYTES} bytes")
            }
            Some(found) if shown(found) == shown(line) => "ends with no line feed".to_owned(),
            Some(found) => format!("is {:?}", shown(found)),
            None => "is absent".to_owned(),
        };
        return Err(named(format!(
            "the plan's line {name} {differs}, and the workload file yields {:?} for the run \
             {run:?}",
            shown(line)
        )));
    }
    match lines.next() {
        None => Ok(sha256::hex(&handed)),
        Some(_) => Err(named(
            "the plan holds bytes behind its seventh line".to_owned(),
        )),
    }
}

/// Publishes `text` as the record at `path` by [`created`], with the file's own sync, the
/// command's [`linked`] and the file's own read of its status.
///
/// # Errors
///
/// Those of [`created`], each exit 1 of the command: a record not written, one whose writing
/// is unknown, and one that is linked and whose second sync, behind the link, failed.
pub(crate) fn published(path: &Path, text: &str) -> Result<(), String> {
    let write = |record: &mut dyn Write| record.write_all(text.as_bytes());
    created(path, write, File::sync_all, linked, File::metadata)
}

/// Publishes the record at `path`, which holds no entry: the record's directory is opened once
/// and held, `write` is handed a file that has no name in it, as a writer alone, so the file
/// that is synced and linked is the one that was opened, `synced` then syncs that file,
/// and once both have returned `link`, which is [`linked`] in the command, links the file in
/// the held directory at the last name of `path` by a call that replaces nothing. The
/// directory is so read from `path` once, and the
/// record stands in the directory that was opened, also where its name was given to another
/// directory meanwhile. The open asks for the mode 0644, and the record's mode holds no bit
/// outside it: the umask, or the default access list of the directory where it holds one,
/// takes bits away and adds none, so the group and others hold no write
/// bit. A record that is not written and synced whole so leaves no
/// entry, no entry is ever removed by its path, and an entry that stands at `path` when the
/// link is made stays as it is.
/// Behind a link that is made `synced` runs once more, on the file under its name, since a file
/// system may log no sync of a file with no name; where that sync fails the entry stands.
///
/// Behind the link, whatever it returned, the last name of `path` is read once in the held
/// directory, with no link followed, and its device and inode numbers are held to those of
/// the file, which `status` reads behind the look, `File::metadata` in the command; the file
/// stays open through both. The file itself there, with a name of its
/// own, is the record written. Behind a link that returned no error, another file, no entry
/// or a name that does not read leaves the outcome unknown: a link through a stand-in for
/// the descriptors' directory can set another file at the name. A link can also make its
/// entry and still report an error: behind a link that returned one, another file or no entry
/// is a record not written, with the link's error. A name that the system takes as no name,
/// one too long,
/// reads as no entry. Where the file holds a link all the same, the outcome is unknown; so it
/// is where the name was the file's at the look and the file holds no link behind it, and
/// where the file's link count is not read.
///
/// The directory is opened with `O_PATH` by [`open_followed`], the tools crate's direct call
/// of `openat` that is repeated where a signal interrupts it and hands the flag to the kernel
/// under every C library, so the open asks no permission of the directory itself.
/// The file is opened with `O_TMPFILE` through the held directory's name under
/// [`DESCRIPTORS`], the descriptors of the calling thread, and linked through its own
/// name there with `AT_SYMLINK_FOLLOW`, which answers `EEXIST` where an entry stands. The
/// standard library holds neither the open's flags nor the call: its `fs::hard_link` passes no
/// flag, so its call names the link under `/proc` itself and not the open file, a link across
/// two file systems, which the system refuses, and a link by the
/// descriptor alone, `AT_EMPTY_PATH`, asks a capability of the caller on older kernels. So the
/// directory of `path` stands on a file system that takes a file with no name, and the host
/// mounts `/proc`, which nothing here holds to a process file system: a stand-in at that
/// path is not detected as one. The look behind the link holds the name to the file that was
/// written, so a link that such a tree turns to another file is not taken for the record;
/// what else the tree's names give, the open of the file with no name among it, is not held.
/// The constants and the two calls are `libc`'s, named by their paths here
/// and in [`linked`] and nowhere else in the tool: they place the record's bytes and compute
/// none of them.
///
/// # Errors
///
/// The path with the cause: an empty path, a path that names a directory, a path of
/// `PATH_MAX` bytes or more, with the system's words for a name too long, a directory that
/// does not open or takes no file with no name, a failed `write` or `synced`, or a link that
/// is refused, an entry that stands at `path` among its causes. The error says that whether
/// the record is written is unknown, with the link's return and what the look found: behind
/// a link that returned no error, where the name holds another file or no entry or does not
/// read; behind a link that returned an error, where the look at the name fails for another
/// cause than a missing entry or a name too long, and where the name is not the file's and
/// the file holds a link all the same; and behind either, where the name was the file's and
/// the file holds no link behind the look, and where the file's link count is not read. A
/// record that is linked and whose sync behind the link failed is an error that says so,
/// with the sync's cause.
fn created(
    path: &Path,
    write: impl FnOnce(&mut dyn Write) -> io::Result<()>,
    mut synced: impl FnMut(&File) -> io::Result<()>,
    link: impl FnOnce(&File, &File, &CStr) -> io::Result<()>,
    status: impl FnOnce(&File) -> io::Result<Metadata>,
) -> Result<(), String> {
    let unwritten = |error: io::Error| format!("{path:?}: the record is not written: {error}");
    // A path of one name lies in the working directory.
    let directory = path.parent().filter(|above| !above.as_os_str().is_empty());
    let directory = directory.unwrap_or(Path::new("."));
    // The record's name is the path's last name only where the path's bytes end with it: a
    // path that ends in a slash or whose last name is `.` or `..` names a directory and no
    // file of one, and
    // an empty path names nothing, which the system's words for it say.
    let whole = path.as_os_str().as_bytes();
    let name = path.file_name().map(OsStrExt::as_bytes);
    let name = name.filter(|name| whole.ends_with(name));
    let named = match whole.is_empty() {
        true => io::Error::from_raw_os_error(libc::ENOENT),
        false => io::ErrorKind::IsADirectory.into(),
    };
    let Some(name) = name else {
        return Err(unwritten(named));
    };
    // The directory and the name go to the system apart, so nothing there holds the path as
    // it is given to the system's bound for a path, `PATH_MAX` bytes with the ending NUL
    // counted: a record at a longer path could be opened by no reader of that path.
    if !libc::c_int::try_from(whole.len()).is_ok_and(|bytes| bytes < libc::PATH_MAX) {
        return Err(unwritten(io::Error::from_raw_os_error(libc::ENAMETOOLONG)));
    }
    let above = CString::new(directory.as_os_str().as_bytes());
    let above = above.map_err(|nul| unwritten(nul.into()))?;
    let flags = libc::O_PATH | libc::O_DIRECTORY;
    let held = open_followed(None, &above, flags).map_err(unwritten)?;
    let mut unnamed = OpenOptions::new();
    unnamed
        .write(true)
        .custom_flags(libc::O_TMPFILE)
        .mode(0o644);
    let mut file = unnamed.open(through(&held)).map_err(unwritten)?;
    write(&mut file).map_err(unwritten)?;
    synced(&file).map_err(unwritten)?;
    let to = CString::new(name).map_err(|nul| unwritten(nul.into()))?;
    let unsynced = |error: io::Error| {
        format!("{path:?}: the record is linked, and its sync behind the link failed: {error}")
    };
    let mut resynced = || synced(&file).map_err(unsynced);
    let linked = link(&file, &held, &to);
    // The look at the record's name stands behind every link, whatever it returned.
    // SAFETY: zeroed bytes are a `stat`.
    let mut found: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: `fstatat` reads `to`, a NUL-terminated string that lives through the call, and
    // writes one `stat` into `found`; `held`, whose descriptor it takes, stays open through it.
    let looked = unsafe {
        libc::fstatat(
            held.as_raw_fd(),
            to.as_ptr(),
            &mut found,
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    let look = (looked != 0).then(io::Error::last_os_error);
    // A missing entry and a name that the system takes as no name both read as no entry:
    // a directory holds nothing under a name longer than the system takes.
    let none =
        |look: &io::Error| matches!(look.raw_os_error(), Some(libc::ENOENT | libc::ENAMETOOLONG));
    let returned = match &linked {
        Ok(()) => "no error".to_owned(),
        Err(error) => format!("an error ({error})"),
    };
    let unknown = |look: io::Error| {
        format!(
            "{path:?}: whether the record is written is unknown: its link returned {returned}, \
             and its name is not held to the file that was written ({look})"
        )
    };
    let wrote = status(&file).map_err(unknown)?;
    let links = io::Error::other(format!("its link count is {}", wrote.nlink()));
    // The two files' numbers are compared at one width: the system's type of an inode number
    // is narrower than the standard library's on a target of 32 bits.
    let named = (u128::from(found.st_dev), u128::from(found.st_ino));
    let own = (u128::from(wrote.dev()), u128::from(wrote.ino()));
    match (linked, look) {
        (_, None) if named == own && wrote.nlink() > 0 => resynced(),
        // The name was the file's at the look, and the file holds no name behind it.
        (_, None) if named == own => Err(unknown(links)),
        (Ok(()), None) => Err(unknown(io::Error::other("another file stands at its name"))),
        (Ok(()), Some(look)) => Err(unknown(look)),
        (Err(_), Some(look)) if !none(&look) => Err(unknown(look)),
        (Err(error), _) if wrote.nlink() == 0 => Err(unwritten(error)),
        (Err(_), _) => Err(unknown(links)),
    }
}

/// The name of the open `file` among the descriptors of the calling thread.
fn through(file: &File) -> String {
    format!("{DESCRIPTORS}/{}", file.as_raw_fd())
}

/// Links the open `file` at `name` in the open directory `held`, through the file's name
/// under [`DESCRIPTORS`], by a call that replaces nothing: it answers `EEXIST` where
/// an entry stands at `name`.
///
/// # Errors
///
/// The system's error of a link that is refused.
fn linked(file: &File, held: &File, name: &CStr) -> io::Result<()> {
    let from = CString::new(through(file))?;
    let (cwd, at, follow) = (libc::AT_FDCWD, held.as_raw_fd(), libc::AT_SYMLINK_FOLLOW);
    // SAFETY: `linkat` reads its two paths, each a NUL-terminated string that lives through
    // the call, and no other memory of this process; `file`, whose descriptor `from` names,
    // and `held` stay open through the call.
    let linked = unsafe { libc::linkat(cwd, from.as_ptr(), at, name.as_ptr(), follow) };
    match linked {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// `text` with `members` as the last member of each line's object, where the run names any or
/// its file gives a mark: the run's members in the order the run names them and, behind them,
/// `mark` at the whole number 1. A line of a run with neither is `text`'s own.
fn membered(text: &str, members: &[(String, u64)], mark: Option<&str>) -> String {
    let marked = mark.map(|mark| (mark.to_owned(), 1));
    let members: Vec<(String, u64)> = members.iter().cloned().chain(marked).collect();
    if members.is_empty() {
        return text.to_owned();
    }
    let members = numbered(&members);
    let lines = text.lines().map(|line| {
        let body = line.strip_suffix('}').unwrap_or(line);
        format!("{body}, \"members\": {members}}}\n")
    });
    lines.collect()
}

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;
