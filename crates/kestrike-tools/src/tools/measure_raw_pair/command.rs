//! `measure-raw-pair plan --workload FILE` prints the plan the raw cases run by, and
//! `measure-raw-pair lines --workload FILE --volume FILE --wire FILE --reference FILE [--record FILE]
//! [--page-lines first-unit-form] [--purpose pilot]
//! --sustained-bits-per-s N --peak-bits-per-s N --share N/D --rule NAME` checks
//! the two raw samples files against the tape and against the run's reference, and prints a `MEASURE` line
//! for each of the kind's seven rows that has a value.
//!
//! `run` first catches SIGXFSZ for the process, so a write that a soft file size limit stops returns an error
//! in the place of ending the run by the signal. It returns the exit status: 0 once the plan or the lines are
//! written whole, 1 for an input refused or unread and for a record that is not created, 2 for a usage fault,
//! a target other than 64-bit Linux on x86-64 or aarch64 or a SIGXFSZ that cannot be caught, 3 where the
//! plan, the lines or the record are not written whole: standard output is not
//! duplicated, or a write to it or to the record, or the record's sync, returns an error. Standard error is
//! best effort: a sentence that it does not take is passed over and changes no status. A run that exits 1
//! or 2 leaves standard output empty and creates no record.
//! A workload whose open part holds more rows than a part of a raw samples file may is a refused input, for
//! every word: no raw case's file of it would be read.
//! For `lines`, a samples file whose header lacks `install_patches` or `commit_patches`, states `null` for
//! the first or states two digests that differ is a refused input as well, named with both members as it
//! states them: no line is printed from a writer that linked another patch set than the one its build read.
//! So is a pair whose two files state two patch sets: both name one commit, and one commit holds one patch
//! set.
//! A volume's file of the first unit's form, the form the raw volume case wrote ahead of the member `state`
//! of a failed page line, gives pilot lines alone: `lines` refuses it, behind both files' reads and with no
//! line and no record, unless the call states `--purpose pilot`. The file shows the form where a failed
//! page line holds no `state`, and the call names it with `--page-lines first-unit-form` where every page
//! read returned. A volume's file that holds no page line, the form of one written ahead of the case's
//! readings of the statistics page, is no file of that form: `lines` gives it its lines and its record, with
//! `--purpose pilot` and without it. Each line of such a file carries the mark `no_page_lines` in its
//! `members`, which the tool `measure-compare` refuses, so no line of it stands in a comparison; the record
//! states each reading as failed; and one sentence on standard error names the file, the missing page
//! lines and the mark.
//! A header's `commit_patches` is what the writer's build read: the digest of the patch directory of the
//! checkout the writer was built in, which is the commit's only where that checkout held the commit's
//! patches. So `lines` takes a reference, a file of one line that names a commit and the digest of that
//! commit's patch set, taken from the commit's objects ahead of the samples, and refuses a pair that names
//! another commit or states another patch set, also where the two files agree with each other: agreement of
//! the two headers is no reference. A run that derives lines states the reference's commit and digest in one
//! sentence on standard error and, with `--record`, in the record's last member.
//!
//! `lines` writes in this order: on standard error the derivation's sentences, the sentence on a volume's
//! file with no page line and the reference; the record;
//! the lines on standard output; and last, on standard error, its observations, the arrival's form of the
//! volume's open part and the slot time of the wire's rate parts. An observation so takes no room ahead of a
//! line where both streams share one bounded file. Where the two are one regular file under an offset each,
//! [`Behind::output`] writes the lines behind what standard error holds and [`Behind`] an observation behind
//! what standard output holds, so that file holds the sentences ahead, the lines and the observations in
//! turn. Both go by one comparison of the two streams, made once behind the run's reads and through the
//! streams' own descriptors: where it could not be made, the lines are not written, at exit 3, since they
//! could stand over a sentence. Where an offset of such a file is not read or not moved, the write is not
//! made: a sentence or an observation is passed over, and lines that are not written are exit 3.

use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::{self, BufReader, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use super::allowance::Given;
use super::behind::Behind;
use super::raw::{Opened, Which};
use super::schedule::{self, Schedule};
use super::{NAME, arrival, derive, plan, record};
use crate::measure::workload::Workload;
use crate::measure::{input, sha256};
use crate::stream::{block_file_size_signal, catch_file_size_signal};

const FILE_MAX_BYTES: u64 = 1 << 20;
/// The bytes of a reference file, which is read up to that many: a commit of 40 digits, one space, a patch
/// set's digest of 64 digits and one line feed.
const REFERENCE_BYTES: u64 = 106;
/// What a raw case adds to the samples path it is given for the file's second name, which the file holds until
/// the case's verdict has passed. [`samples`] refuses a path under it.
pub(super) const PENDING: &str = ".pending";

pub const USAGE: &str = "usage: measure-raw-pair plan --workload FILE
       measure-raw-pair lines --workload FILE --volume FILE --wire FILE --reference FILE [--record FILE]
                              [--page-lines first-unit-form] [--purpose pilot]
                              --sustained-bits-per-s N --peak-bits-per-s N --share N/D --rule NAME
On the measurement road this tool stands behind measure-raw and ahead of measure-drive:
docs/agents/tools.md, section The measurement road.
plan prints the figures of the workload file that the raw cases of the cache crate's test build run by, one
line each: object_bytes, metadata_bytes, population_objects, volume_gib, concurrency, steady_s, saturation_s
and raw_flush, each name and its values separated by single spaces.
plan and lines refuse a workload file whose sizes.volume_gib is above 95 or whose rates.requests_per_second
is above 13900, with exit 1.
lines reads the raw samples file of the volume and of the wire, builds the tape of their seed again from the
workload file, in memory and whole, about 30 bytes for each row of the tape, since the tape's digest is
taken of all of it, and refuses a file unless: each of its lines is one value of the form, with its
members in the form's order and no white space around it; its header names the workload's kind, its digest,
one of its seeds and a commit of 40 lowercase hexadecimal digits; both headers name one seed and one commit
and state one patch set; its facts follow the derivation and end with the SHA-256 of the plan that plan
prints for the workload and the SHA-256 of the tape of the workload and the header's seed, so a file that
a raw case ran by another plan or by another tape is refused; ahead of those two its facts state
install_patches, the SHA-256 on the Patches line of the build record of the native install that the
file's writer linked, or null where that install gave none, and commit_patches, the SHA-256 of the patch
directory of the checkout that writer was built in, each 64 lowercase hexadecimal digits, and the two are one
digest; the workload asks for no flush and for no span of the volume above 95
GiB, which the raw volume case refuses, and holds no object of more than 64 DATA datagrams or of more than
255 commands at the volume's stated block and transfer, which the raw cases refuse as well, also where the
header's facts are those the sizes give; the workload's concurrency objects of the longest class take, at
that block and transfer, no more commands than the queue the raw volume case asks its driver for, 4 for
each object of the concurrency and 64 at least, since the case refuses a plan whose objects in flight take
more commands than its driver holds; its open part holds the open section's first rate * steady_s rows with
their offsets, operations and classes, and no more rows in flight than 1024 on the wire, a pinger's slots,
and than the commands of that queue on the volume, where a row takes a command or more: a row of the
volume's open part starts only where the commands of its class at that block and transfer, and one command
for each row in flight, are no more than the commands of that queue; its rate parts
hold the depths 1 and concurrency, span saturation_s or longer, hold
their section's classes in order, hold no more rows in flight than their depth and no more rows that end at
or behind saturation_s than their depth, and start no row behind the first such end, since a raw case
starts a row only on a turn that begins inside saturation_s; a rate part of the volume whose last row starts
at or behind saturation_s holds exactly its depth of rows that end there, since the raw volume case's turn
that starts a row leaves the depth in flight ahead of its one pick of completions; a rate part of the
volume that holds a row holds its depth of rows or more, none of them ended ahead of the start of the
depth-th, since the raw volume case starts the depth's rows ahead of the part's first pick of completions;
the wire's parts are held from above alone; the rows of a part stand
in the order they started; a row of either file ends at most 4294967295 microseconds behind its start; and a
row of the wire is ok where it ends less than a second behind its start and lost from a second on. That the
span fits the device, and that the queue the driver granted, which can be shorter than the one the case
asks for, holds the objects, stays the raw volume case's rule: the header names neither the device's bytes
nor the granted queue. That a rate part kept its depth of rows in flight over its first saturation_s stays
its raw case's rule as well: of the volume's the reader holds the first rows and the last alone. A line
of a file holds at most 4096 bytes and a part at most 33554432 rows. A rate part holds fewer rows than the
storage its raw case reserves for a part, since a case ends a rate part that filled it: 300000 rows for
each second of saturation_s and 33554432 at the most, or the open part's rows where those are more, or, on
the volume, the commands of the queue where those are more. The rows of both files are kept in
memory, 24 bytes a row: a rate part's rows in a list that can hold up to twice its rows while it grows, and
the open part's in a list that takes, at the part's first row, the room of every row the tape gives that
part.
It then prints one MEASURE line for each of the kind's seven rows that has a value. A latency line is a
nearest-rank quantile of sums: each counting row of the volume's open part that the line counts gives its
latency plus the wire's median over the counting rows of the wire's open part with the same operation, a
hit for a read and a fill for a write, and the same class, and low and high are the sums at the ranks of
the 95 percent interval. A sum is taken whole, in 128 bits, 16 bytes for each counting row of a line while
the line is ranked, in a list that can hold up to twice its rows while it grows. The three hit quantiles
count the reads, hit-latency-large-p99 the reads of the
large object and fill-latency-p99 the writes. The large object is one record size: where more than one
class holds its body size, its line counts the reads of each such class and adds one median, over the hits
of all of them. The two files come from two runs of one tape, and each file's
rows count by its own outcomes: a row that failed in one file still counts in the other. A latency row
whose figure takes a class's median transport prints no line where a class with a counting raw read or
write has no counting raw transport of that operation, and a sentence on standard error names the line,
the class, the operations and both counts. The bound on a latency line holds in every characterization run:
a raw read, a raw write or a raw transport exchange that did not end well counts for no figure, and a
latency row prints no line where more than one in a thousand of the operations it expects, of the device or
of the transport, ended otherwise; a sentence on standard error names, for each side, the count that ended
otherwise and the count read. A throughput line is the smaller of the volume's and the wire's
body bytes a second at depth concurrency, with low and high the least and greatest of ten equal parts: the
file whose part counts fewer bytes gives all three figures, and the volume's where both count the same.
Each of the three prints as the smaller of that figure and the row's cap, whichever file's part is the
slower: the cap is the wire's limit at the client class's sustained rate, which the paragraph on the four
values below derives, and a sentence on standard error names a row with a figure above it, with the three
figures and the cap. A
rate and its ten parts are taken over a rate part's first saturation_s, the span in which the turns begin
on which the raw cases
start the part's rows: the volume's case holds the part at its depth there. On the wire the depth is a
target and an upper bound that the pinger refills toward: a send that the transport refuses leaves that
turn below it, for a fill and for a hit, and a part of hits starts toward the depth again on the first
turn on which no receipt waits. A row that ends at or behind that span's end counts for no rate. The
bound on a
throughput line holds by record size for each raw rate part a throughput row reads, the volume's and the
wire's at depth concurrency: where a record size of positive weight has no row that started inside that
span, or more than one in a thousand of the rows of one record size that started inside it ended otherwise,
the row prints no line, and a sentence on standard error names the part and, for each record size, the
count that ended otherwise and the count that started there. A record size is a body size: the classes
that hold one body size are one record size, whose rows and weights are taken together. A throughput row
also prints no line where the lost exchanges of the wire's part hit or fill, its rate parts at depth
concurrency, held more than 0.05 of the part's slot time: the slot time is the part's depth times its
saturation_s, and each lost row holds the wire case's loss time of 1000000 microseconds from its start, cut
at the span's end. A part at the bound gives its line, and the sentence on standard error names the slot
time the lost exchanges held and the slot time allowed. The wire's parts hit-1 and fill-1 state their share
in the record and withhold no line, at a concurrency of 1 as well. Above a
saturation_s of 111 the 33554432 rows of a part, and not the raw cases' reserve of 300000 rows a second,
bound the rate a part can hold: 33554432 rows divided by saturation_s. A row that is not ok counts for no
line, and a sentence on standard error counts such rows for each file. A line has no value where a class
the line counts on the volume has no counting row on the wire, where more than one in a thousand of its
operations on a side ended otherwise, where the volume's counting rows of the line
are too few for a value with both ranks of the interval, where a rate part at depth concurrency does not
hold the bound by record size, where the lost exchanges of the wire's part hit or fill held more of its
slot time than the bound allows, or where a part at depth concurrency holds no
counting row that ends inside its saturation_s: no line is printed for it, and one sentence on standard
error names the cause. Exit 0 says that each line with a value is written whole, and not that seven lines
are.
Behind those sentences, the record and the lines on standard output, lines states on standard error the
arrival's form of the volume's open part, one
sentence that says what the figures are and one for each body size of the workload, the classes of one
body size taken together. The part's rows are walked in the order they started, each against the greatest
end of the rows before it: a read arrived beside a request in flight where it starts below that end, behind
a gap shorter than 250 microseconds with none in flight where it starts fewer than 250 microseconds at or
behind it, idle behind 250 microseconds or more with none in flight from there on, and first or with an
unknown predecessor where no row stands before it. Every row is a request in the walk, a write and a row
that did not end ok among them, and beside is read from requests and not from commands, so a large read
counts as holding between two of its commands. None in flight says that no sampled request, a row of the
part, was in flight, and the first sentence says so. The held read of a run that held one is no row and
stands in
no form: for such a file the first sentence says that each form is of the rows alone and that none says the
volume was idle. The first sentence says the same of a page command of the case where the open part began
behind a page reading that is unanswered or out-of-sequence: that command may have stood unanswered beside
the part's rows. A volume's file whose failed page lines hold no state is read for its rows and no reading
is read from it, also where its run's opening reading did not return: for such a file whose open part's
open reading is a failed line the first sentence says that those lines were not read and that a page
command may have stood unanswered beside the part's rows. For each form the sentence gives the count of the
reads that
ended ok and the nearest-rank median of their end less their start in microseconds, then the idle share of
the successful reads whose form is known, a successful read being a read that ended ok, as a decimal of
three places rounded down, ahead of the count of those reads, or the words that no form is known, the
count of the reads that
ended otherwise, and the lag of a start behind its intended time at its median, its 99th percentile and its
greatest value over the reads of either outcome; the record's lag_us also takes the writes and can stand
above that greatest value. A figure that no row gives reads none. The figures are an observation: they
enter no line and no record, and nothing compares them with another file's. They are ranked in lists of 16
bytes for each read of the part, which can hold up to twice their rows while they grow.
Behind the arrival's form lines states, for each of the wire's four rate parts in the file's order, the slot
time its rows occupied: one sentence that gives the sum, over the part's rows of either outcome, of the
microseconds each row was in flight inside the part's first saturation_s, a row cut at that span's two ends,
and the part's slot time there as its depth times the span's microseconds. On the wire the depth is a target
and an upper bound, and the figure shows how far a part held it. It is an observation: it enters no line and
no record, and no bound and no refusal reads it.
The arrival's form and the slot time are the run's observations, and they stand last on standard error,
behind the record and the lines: where both streams share one bounded file they take no room that a line
needs. Where the two streams are one regular file under an offset each, the lines are written behind what
standard error holds there and the observations behind what standard output holds there, so that file holds
the sentences ahead of the lines, the lines and the observations in turn. The sentences ahead of the lines
are those on a line with no value, on each file's rows and arm, on a volume's file with no page line, and
the reference. Where an offset of such
a file is not read or not moved, the write is not made: a sentence or an observation is passed over, and
lines that are not written are exit 3. Where the two streams are not compared, since the status of one is
not read, a run that reaches the write of its lines does not write them, at exit 3, and the sentences and the
observations are written where standard error's own offset stands.
lines reads no verdict of a raw case: it judges the two files it is given, and a samples file holds no mark
of whether its case passed. A raw case writes its samples file under the path it is given with the suffix
.pending and gives the file that path as its last act, behind every check of its verdict, by a link that
replaces no entry. So a file appears at the path a case was given only behind a verdict that passed, and a
file under the suffix .pending is the file of a run that failed or has not ended: lines refuses a --volume
or --wire path whose file name ends in .pending, with exit 1 and ahead of any read of the file. The refusal
goes by the path's file name alone: a copy or a link of such a file under another name is read as it stands.
A file at the path a case was given is no proof that its case passed: the case's exit status is the
verdict. Behind the link the case removes the name under the suffix and syncs the directory, and a case
that fails or is stopped while it settles the name can leave the file at the path. lines is given the
files of cases that exited 0, and no other.
On the wire that case is the pinger; that the responder passed as well is read from the responder's own
status, which no samples file shows.
lines prints no line of record from a file whose writer linked a native install of another patch set than
the one its build read: it refuses a file whose facts lack install_patches or commit_patches, state null for
install_patches, the mark of an install that gave no patch set, or state two digests that differ, with
exit 1, standard output empty and no record created, whichever of the two files it is, so no line is
printed from the other file either. A member of another form than 64 lowercase hexadecimal digits is
refused the same way, also where both members hold one text. The sentence on standard error names the file
and both members as the file states them. It refuses a pair whose two files state two patch sets, with
both paths and both digests: both files name one commit, and one commit holds one patch set. A raw case
takes the two from constants of its executable's build, which read the install's build record and the
patch directory of the checkout it ran in, and reads no file for them at its run. The tool links no install:
it holds a file to what its header states.
--reference FILE is required. FILE holds one line of 106 bytes and no other byte: a commit of 40 lowercase
hexadecimal digits, one space, the SHA-256 of that commit's patch set, 64 lowercase hexadecimal digits, and a
line feed. lines refuses, with exit 1, standard output empty and no record created, a reference that is
absent, unread, longer or of another form, and a pair of samples files that names another commit than the
reference's or states another patch set than its digest, also where the two files agree with each other:
the sentence on standard error names both paths, the commit and the patch set they state, and the
reference's commit and digest. A writer's commit_patches is the digest of the patches its checkout held, so
two files of one checkout with an uncommitted patch agree with each other and not with the commit they
name. The digest of a reference is taken from the commit's objects, ahead of the samples and never from the
files of a build tree, by the rule the build and native-install patches share. On a host with a clone:
git --no-replace-objects ls-tree COMMIT crates/spdk-sys/native/patches/ lists the commit's patches, each
line as 100644 blob, an object's id and the path; git --no-replace-objects cat-file blob ID writes each
object's bytes into a file of its name under NEW/crates/spdk-sys/native/patches, for a new directory NEW;
bash scripts/tool.sh native-install patches NEW/crates/spdk-sys/native then prints the digest. An entry
that is listed otherwise, a link or a directory among them, has no reference by this recipe, which reads
no attribute, no replacement object and no file of a work tree. The tool
checks no signature: a reference is as good as the party that wrote it, and the order that issues a run
names the commit, the digest and the SHA-256 of the reference file ahead of the run. A run that derives
lines states the reference in one sentence on standard error, behind the sentences of its files, and with
--record in the record's last member, reference, an object of commit and patches.
A volume's file names the arm of its run in its facts, between large_commands and the two patch sets, and
lines reads the file by the arm it names. held_read_offset_bytes, the byte at the end of the workload's
span, is a run of the raw volume case under KESTRIKE_RAW_HELD_READ=1, which held one read of one block
there in flight through its open part: behind the open part its file holds one line of the held reads by
outcome, one or more, which are no rows and count for no line. reads_only, as true and behind the held
read's member where both stand, is a run under KESTRIKE_RAW_READS_ONLY=1, which wrote nothing: its file
holds the parts open, read-1 and read alone and in its open part the open section's rows of a key of the
population alone, so fill-latency-p99 and fill-throughput print no line for it. The record names the arm:
it holds the header as written and, in the open part of a run that held a read, the held reads by outcome
under held_read. No line carries a mark of the arm, so for such a file the first sentence on standard error
names it. A file that states neither is the default run's.
A volume's file holds the raw volume case's two readings of the volume's statistics page at every part, the
open reading's lines ahead of the part's opening line and the close reading's behind its closing line, or a
page line at none, as a file written ahead of those readings does: lines refuses a file that holds a page
line at some parts alone. A file that holds no page line gives its lines and its record, with --purpose
pilot and without it: each MEASURE line of it carries the mark no_page_lines, the one member of the
line's members, at the number 1, behind the line's high, and but for that mark each line is the line of
the file's rows; measure-compare refuses a line that carries the mark, so no line of such a file stands
in a comparison; the record states each reading as failed; and one sentence on standard error, behind
the sentences of the two files and ahead of the reference, names the file and the missing page lines and
says that its lines are marked. A reading that returned a page is three lines: its counters, reads and
writes
apart, with the case's clock at the request and at the return and the driver's sequence number of the
reading, and the bins of each of the page's two histograms, 64 at the most. A reading that gave no page is
one line with its state, one word of unanswered, out-of-sequence, unasked, lost and failed, and its reason
in words. Behind a reading that did not return or came out of sequence the case
asks no further page, and
one line ahead of each later part's open reading states its look at whether the unanswered page command had
ended. lines holds these lines to their form, their stamps to the case's order, by which a reading that
returned a page stands outside every part's span and returned less than a second behind its request, the
case's bound of a reading, and the first stamp behind an unanswered reading, its part's begin behind an open
reading or the next part's look behind a close reading, stands at least a second behind the stamp ahead of
that reading, since the case writes that state only that long behind the reading's request, so that an
unanswered close reading's part ends a second or more below the last microsecond a stamp holds; each stamp
is held as its line is read, so a stamp out of its order is refused at the line that holds it; and the
readings and the looks to the case's latch,
which it tells by the state and by no word of a reason: behind a reading that is unanswered or
out-of-sequence each reading is unasked and each later part holds its look, no look reads not ended behind
one that read ended, and no reading is lost: the case ends its run at a reading that finds the device lost
and writes no line of that part, so lines refuses a file that holds that state and prints no line from
it. It
compares two readings in the sequence number alone: the driver numbers each reading it publishes upward, a
failed one among them, so lines refuses a returned page whose number does not rise above that of the
returned page before it in the file by more than the count of the failed readings between the two. A
reading that gave no page holds no number of its own, and the file's first returned page is held to no
count. A file whose failed lines hold
no state, as the case wrote them ahead of that
member, is taken for its rows: lines holds its page lines to their form and reads no reading and no look
from it, and a file that holds failed lines of both forms is refused. No line of such a file names the
reading behind which the case asked no further page, so lines holds its looks to what needs no state: it
refuses a look behind a close reading that returned a page and, from the file's first look on, a later part
with no look, a look that reads not ended behind one that read ended and a reading that returned a page.
That form is the first unit's form of a volume's file, and a file of it gives pilot lines alone. lines
knows the form from the file where a failed page line holds no state, and from the call where every page
read returned: --page-lines first-unit-form, which an order takes from the build record of the volume
case, names the volume's file as that form. Beside that word lines refuses, with exit 1, a failed page
line that holds a state and a file that holds no page line, and another value of the flag is a usage
fault. For a file of that form lines prints no line and creates no record, with exit 1 and one sentence
on standard error that names the file, unless the call states --purpose pilot; another value of that flag
is a usage fault. The refusal stands behind the reads of both files, so a pair that is refused for another
cause keeps that cause's sentence. That holds for each cause that stands ahead of the refusal, those that
a read of either file finds among them; a fault that only the derivation or the record's creation would
find stands behind it and is not reached. With --purpose pilot the lines are those of the file's rows. A
volume's file that holds no page line is no file of that form and is not refused: with --purpose pilot and
without it lines prints its lines, each with the mark no_page_lines, and creates its record, which states
each reading as failed, since the file holds no page line, and names no form. A call that names the first
unit's form beside a file with no page line ends at the reader's own sentence, which names that form,
with --purpose pilot and without it. The word changes nothing of a file that is not of the first unit's
form. A call without --page-lines first-unit-form
beside a first unit's file whose every page read returned reads it as a second unit's, also where it
states --purpose pilot: the form of such a file is the order's to state, and its pilot states both words.
The wire's file holds no page line.
Each line of a rate part of the wire's file, its opening line and its closing line, holds one member more
behind its stamp: counters, an object of client and owner, the allowance counters of the pinger's port and of
the responder's as the raw wire case read them ahead of the part's begin and behind its end, outside the
part's clocks. Each port's member is its five counts in the port's order, bw_in_allowance_exceeded,
bw_out_allowance_exceeded, pps_allowance_exceeded, conntrack_allowance_exceeded and
linklocal_allowance_exceeded, or null. The client's member is null where its port's read gave none. The
owner's member on an opening line is null where the responder answered that its read gave none: an opening
ask with no answer within the pinger's wait of a second ends the run ahead of the part, so no line of the
part stands. The owner's member on a closing line is null where the read gave none or no answer of the
responder was taken within that wait. lines refuses a wire's file whose rate part lacks the member on
either line, or
holds it there in another form, with exit 1. A wire's file that a raw wire case wrote ahead of the member
is refused so, as a file whose rate part lacks it. The open part's lines
and the volume's hold no such member, and a file that holds one there is refused as well.
--sustained-bits-per-s N, --peak-bits-per-s N, --share N/D and --rule NAME are the four values an order
passes for the kind's value rules, each required: the client class's sustained rate and its peak rate in
bits a second, each a whole number of 1 or more, the peak rate no lower than the sustained rate; the share
by which a part's tenths may differ, as two
whole numbers with D of 1 or more; and the rule's name, a text of one byte or more that does not begin with
two hyphens, which the record
states and the tool does not read. A number is at most 18446744073709551615 and is written in digits alone,
with no sign and no leading zero,
so the record states it as it was given. An order takes the four from the revision of the kind's value
rules that it names by its SHA-256; that file is no input of lines, and the tool holds no literal of a
value or of a term derived from one. A call that lacks one of the four, gives one in another form or gives
a peak rate under the sustained rate is a
usage fault. From the two rates and the workload's sizes and weights lines computes, for hits and for
fills, the cap, the peak's term and the threshold, in body bytes a second. One exchange of each class, each
class at its weight, carries the mix's body bytes; on the wire a hit costs, toward the client, its body and
metadata bytes and 234 bytes for each of its DATA datagrams, 192 of the datagram's header and 42 of the
Ethernet, IPv4 and UDP headers, with no frame check, preamble or gap, and a fill costs, toward the owner,
the same and 234 bytes more for its request. A DATA datagram carries at most 8192 bytes of an object, so an
object takes its body and metadata bytes over 8192, rounded up, DATA datagrams, counted for each class
ahead of its weight. A rate of N bits a second carries N times the mix's body bytes
over 8 times its bytes on the wire: at the sustained rate that quotient is the cap, at the peak rate the
peak's term, and half the peak's term is the threshold.
--record FILE creates FILE, which holds no entry, with the mode 0644 at most, so that no group and no other
account is given write on it whatever the umask, and with one JSON object: both headers and, for each part and
each operation of the part, the counts by outcome, the median, p90 and p99 in microseconds and the rate of
a rate part, with null for a quantile or a rate that no counting row gives; for the open part's reads and
hits the large object's counts, median and p99; and for each operation of either file's open part the
counts, the median, p90 and p99 of each class, of the device and of the transport: the wire's medians there
are the ones the latency lines add; and for either file's open part, under lag_us, the largest start of a
row behind its intended send in microseconds, the device's and the transport's apart; and for each rate
part of the wire, under lost_share, the share of its slot time that its lost exchanges held, a number of
three decimals rounded up; and for each part of the volume, under page_open and page_close, its two
readings of the statistics page as the file's page lines state them, the stamps, the sequence number, the
counters and the bins of one that returned a page and failed with the reason in words of one that gave
none, which a file that holds no page line states of every reading, and under page_look the case's look
where the part holds one. For a volume's file of the first unit's form, one whose failed page lines hold
no state or one that the call names with --page-lines first-unit-form, the record states each reading as
failed under one reason of the tool's and no look, and names the file under page_lines, as
first-unit-form, between the volume's header and its parts.
The record holds the page's readings as the case took them: no difference of two, no
queue length and no age of a page. For each rate part of the wire the record holds the readings the
regime's rule reads, the
parts hit-1 and fill-1 as hit and fill: under counters the two snapshots as the file holds them, begin and
end, and under differences each count's rise between them, null for a count where either snapshot holds
none of the port or the count stands lower at the end than at the begin, so the rise of a count that is
missing or was
reset is written as missing and never as zero; under tenths_bytes_per_s the ten tenth rates of the part's
first saturation_s in the window's order, or null where no counting row ends there; under cap_bytes_per_s
the cap of the part's direction; under regime the part's word, baseline or peak, or null; and under reasons,
in words, each reason for which the part names none. The rate of a part stands in the record as its rows
give it, with no cap. Under allowance the record states the four values as given, the name under rule, the
two rates under sustained_bits_per_s and peak_bits_per_s and the share under share as its two numbers, and
under hit and under fill the cap as cap_bytes_per_s, the peak's term as peak_bytes_per_s, which is the body
bytes a second that the peak rate carries and not that rate over 8, and the threshold as
threshold_bytes_per_s, each
rounded down to a whole byte a second: figures to read, which no test of the regime takes.
The regime's word of hit and of fill is named from the part's own readings and never from its rate against
the cap. D is the rise of the client port's bandwidth counter of the part's direction between its two
snapshots, bw_in_allowance_exceeded for hit and bw_out_allowance_exceeded for fill, and R is the part's
rate. The part names no regime where the peak rate is at or under twice the sustained rate, since the
threshold then does not stand above the cap and the rule tells no regime apart, where it has no rate, where
either reading of that counter is missing or
the later stands lower than the earlier, where D is 0, where the greatest and the least tenth differ by
more than the share of R, or where the least tenth stands under the threshold and the greatest at or above
it. Otherwise it names baseline where the greatest tenth stands under the threshold and peak where the
least stands at or above it. The tenths t and the rate R are the derivation's whole bytes a second, each
rounded down. Of the threshold and of the share no term is rounded ahead of a test: a tenth t stands at or
above the threshold
where 16 times the mix's bytes on the wire times t is at least the peak rate times the mix's body bytes,
and the tenths differ by more than the share N/D where D times their difference is more than N times R, so
tenths that differ by the share itself take a word. hit-1 and fill-1 are controls and take no word: with
one exchange in flight a control's depth, and not the allowance, can hold its rate, and its record says so
and says in words where its rate stands above the cap, which refutes nothing. The cap judges a throughput
line whatever the word or its absence. The record holds no line's low and high as such: the least and the
greatest of a wire part's ten tenths are the low and the high of a line that the wire's part gives, ahead
of the cap. It holds none of the counts by record size that the bound on a throughput line reads: a
line that a bound withholds is named with its counts or its slot times on standard error alone.
Ahead of reference the record states, under paired, one figure over both files for each of the five
latency rows, which no MEASURE line and no bound reads. The pairing is by the tape's position, and by
states that rule's word, tape-position: a position is one row of the open section's steady span, the
open part of either file holds its rows in the tape's order, and row i of the open part of a volume's
file of a run that wrote nothing, which holds the reads alone, stands at the tape's read i. Under rows
and its name each row states us, the nearest-rank figure at the row's quantile, in microseconds, over
the sums of the volume's and the wire's latency at each position that the row counts and that ended ok
in both files, or null where there is none; paired, the count of those positions; and left_out, the
count of the row's positions left out, which are each position whose row did not end ok in one file or
in both and each position that the volume's file does not hold, so fill-latency-p99 states null for a
run that wrote nothing. A row counts the positions of its operation, and hit-latency-large-p99 those of
the large object's body size. A held read is no row, stands at no position and enters neither count.
unpaired is null or, where the volume's open part holds another count of rows than the positions its
run holds, an object of reason, the word row-count, and the two counts, volume_rows and positions: no
row is then paired, each row leaves out every position it counts and each figure is null. lines
refuses a volume's file of another count ahead of the record, so a record that it writes states
unpaired as null. The reads of a run that wrote nothing ran with no write beside them, so a pair of such
a run states figures of another run than a pair whose volume's file holds every row, in the hits' rows
as well: the volume's header names the arm under reads_only, and the figures of the two are never pooled.
A sum is taken whole, in 128 bits, 16 bytes for each paired position of a row while the row is
ranked, in a list that can hold up to twice its sums while it grows. FILE is
synced ahead of the
lines.
A workload file is read up to 1 MiB, and one whose open part, requests_per_second times steady_s, holds more
than 33554432 rows is refused: a part of a raw samples file holds no more. A workload whose tape holds more
than 33554432 rows in a section is refused as well: requests_per_second times the longer of steady_s and
restart_span_s in its open section, or population_objects in each of its two others. The tool holds the
tape's text whole where it builds the tape again, and at that count the text of the rows is under 3 GB:
33554432 rows of at most 28, 34 and 27 bytes in the load, the open and the saturation section, in a buffer
that takes that bound of the workload's tape once and does not grow. That buffer, the schedule's lists and
the lists of the rows' figures take their memory by reservations that can fail, and a run whose
reservation finds none ends at exit 1 with the sentence of what found no memory; a host that overcommits
its memory seldom refuses a reservation and ends a process by a kill, which the tool cannot catch. The
tool first catches SIGXFSZ, so a write that a soft file size limit stops returns
its error and no signal ends the run: standard error is best effort, and a sentence that it does not take is
passed over and changes no exit. Exit 0 once the output is written
whole. Exit 1 for an input refused or unread, for a reservation that finds no memory and for a record that
is not created, a path that holds an
entry among the causes, with standard output empty and no record created. Exit 2 for a usage fault or a
target other than 64-bit Linux on x86-64 or aarch64, ahead of the arguments, and where SIGXFSZ cannot be
caught, with one sentence on standard error and ahead of every read. Exit 3 where the duplication of
standard output, a write of the plan, of the lines or of the record, or the record's sync returns an error:
the record is written ahead of the lines, so FILE can then stand, whole or in part, and a second run takes
another path.";

#[derive(Debug, PartialEq, Eq)]
pub enum Word {
    Plan,
    Lines {
        volume: PathBuf,
        wire: PathBuf,
        reference: PathBuf,
        given: Given,
        record: Option<PathBuf>,
        stated: Stated,
    },
}

/// What a call of `lines` states beside its files and its four values: with `--page-lines first-unit-form`
/// that the volume's file is of the first unit's form, which an order takes from the build record of the
/// volume case, and with `--purpose pilot` that the run is a pilot. Each is unset where the call leaves its
/// flag out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stated {
    pub first_unit: bool,
    pub pilot: bool,
}

/// The one word `--page-lines` takes: the rule's word for the form of a volume's file that the raw volume
/// case wrote ahead of the member `state` of a failed page line.
const FIRST_UNIT: &str = "first-unit-form";

/// The one word `--purpose` takes.
const PILOT: &str = "pilot";

/// The mark of a line from a volume's file that holds no page line: a member of the line's `members`, under
/// this name at the whole number 1. The tool `measure-compare` refuses a line that carries it.
const NO_PAGE_LINES: &str = "no_page_lines";

/// What the order of a run states of the build its two writers were to come from: a commit and the digest
/// of that commit's patch set, taken from the commit's objects by the rule the binding crate's build and
/// the word `native-install patches` share. The tool checks no signature of it.
#[derive(Debug, PartialEq, Eq)]
pub struct Reference {
    commit: String,
    patches: String,
}

impl Reference {
    /// Reads the bytes of a reference file: one line of a commit of 40 lowercase hexadecimal digits, one
    /// space, a patch set's digest of 64 lowercase hexadecimal digits and a line feed, and no other byte.
    ///
    /// # Errors
    ///
    /// The sentence of the form for any other content.
    pub fn read(bytes: &[u8]) -> Result<Self, String> {
        let form = "holds no reference: one line of a commit of 40 lowercase hexadecimal digits, one space \
                    and a patch set's digest of 64 lowercase hexadecimal digits";
        let line = std::str::from_utf8(bytes).ok();
        let line = line.and_then(|text| text.strip_suffix('\n')).ok_or(form)?;
        let (commit, patches) = line.split_once(' ').ok_or(form)?;
        let digit = |byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
        if commit.len() != 40 || !commit.bytes().all(digit) || !sha256::is_hex(patches) {
            return Err(form.to_owned());
        }
        Ok(Self {
            commit: commit.to_owned(),
            patches: patches.to_owned(),
        })
    }
}

/// The workload `bytes` hold, where a raw case's file of it would be read: the workload reader takes the bytes,
/// the workload stands within the span's and the rate's ceiling, the open part holds no more rows than a part
/// of a raw samples file may, and no section of the workload's tape holds more rows than that.
///
/// # Errors
///
/// The workload reader's refusal, the member above its ceiling, the count of an open part above a part's rows
/// and the count of a section of the tape above them, each as its sentence.
fn admitted(bytes: &[u8]) -> Result<Workload, String> {
    let workload = Workload::read(bytes).map_err(|refusal| refusal.to_string())?;
    plan::within_ceilings(&workload)?;
    schedule::open_rows(&workload).map_err(|unbuilt| unbuilt.to_string())?;
    Ok(workload)
}

/// The whole number `text` writes in digits alone, with no sign and no leading zero: the one text its number
/// writes again.
fn written(text: &str) -> Option<u64> {
    let number: u64 = text.parse().ok()?;
    (number.to_string() == text).then_some(number)
}

/// The four values an order passes `lines` for the kind's value rules, from the values of their flags.
///
/// # Errors
///
/// A flag that is missing, a rate that is no whole number of 1 or more, a peak rate under the sustained rate,
/// a share that is not two whole numbers around one `/` with the second of 1 or more, a number in another
/// form than its digits or above `u64::MAX`, and a name of no byte or of bytes that are no UTF-8 text, each
/// as its sentence. A value that begins with two hyphens reaches no sentence of these: the flags' reader
/// refuses it ahead of this function, as a flag that takes a value, and so a rule's name begins with none.
fn given([sustained, peak, share, rule]: [Option<&OsString>; 4]) -> Result<Given, String> {
    fn text<'a>(value: Option<&'a OsString>, flag: &str) -> Result<&'a str, String> {
        let value = value.ok_or(format!("{flag} is missing"))?;
        value
            .to_str()
            .ok_or(format!("{flag} takes a text of UTF-8 bytes"))
    }
    let rate = |value: Option<&OsString>, flag: &str| {
        let bits = written(text(value, flag)?).filter(|bits| *bits > 0);
        bits.ok_or(format!(
            "{flag} takes a whole number of 1 or more, in digits alone"
        ))
    };
    let (sustained_bits, peak_bits) = (
        rate(sustained, "--sustained-bits-per-s")?,
        rate(peak, "--peak-bits-per-s")?,
    );
    // A swapped pair is refused here, ahead of a cap computed from the wrong rate; an equal pair is taken.
    if peak_bits < sustained_bits {
        return Err(format!(
            "--peak-bits-per-s takes a rate no lower than the sustained rate, and {peak_bits} stands under \
             {sustained_bits}"
        ));
    }
    let parts = text(share, "--share")?.split_once('/');
    let parts = parts.and_then(|(share, of)| written(share).zip(written(of)));
    let share = parts.filter(|(_, of)| *of > 0).ok_or(
        "--share takes two whole numbers around one /, in digits alone, the second of 1 or more",
    )?;
    let rule = text(rule, "--rule")?;
    if rule.is_empty() {
        return Err("--rule takes a name of one byte or more".to_owned());
    }
    Ok(Given {
        sustained_bits,
        peak_bits,
        share,
        rule: rule.to_owned(),
    })
}

pub fn arguments(args: &[OsString]) -> Result<(Word, PathBuf), String> {
    let path = |value: Option<&OsString>, flag: &str| {
        value.map(PathBuf::from).ok_or(format!("{flag} is missing"))
    };
    match args.split_first() {
        Some((word, rest)) if word == "plan" => {
            let [workload] = input::flags(rest, ["--workload"])?;
            Ok((Word::Plan, path(workload, "--workload")?))
        }
        Some((word, rest)) if word == "lines" => {
            let names = [
                "--workload",
                "--volume",
                "--wire",
                "--reference",
                "--record",
                "--sustained-bits-per-s",
                "--peak-bits-per-s",
                "--share",
                "--rule",
                "--page-lines",
                "--purpose",
            ];
            let [
                workload,
                volume,
                wire,
                reference,
                record,
                sustained,
                peak,
                share,
                rule,
                page_lines,
                purpose,
            ] = input::flags(rest, names)?;
            let (volume, wire) = (path(volume, "--volume")?, path(wire, "--wire")?);
            let reference = path(reference, "--reference")?;
            let workload = path(workload, "--workload")?;
            let given = given([sustained, peak, share, rule])?;
            // Each of the two flags takes its one word and is unset where the call leaves it out.
            let worded = |value: Option<&OsString>, flag: &str, word: &str| match value {
                None => Ok(false),
                Some(value) if value.to_str() == Some(word) => Ok(true),
                Some(_) => Err(format!("{flag} takes the word {word}")),
            };
            let stated = Stated {
                first_unit: worded(page_lines, "--page-lines", FIRST_UNIT)?,
                pilot: worded(purpose, "--purpose", PILOT)?,
            };
            let word = Word::Lines {
                volume,
                wire,
                reference,
                given,
                record: record.map(PathBuf::from),
                stated,
            };
            Ok((word, workload))
        }
        Some((word, _)) => Err(format!("unknown word {word:?}")),
        None => Err("the word is missing".to_owned()),
    }
}

/// What `lines` writes: the lines' text, the sentences for standard error ahead of the record and the lines,
/// `notes`, which end with the reference, the observations for standard error behind the lines, `observed`,
/// and, where the run asks for it, the record's text.
#[derive(Debug, PartialEq, Eq)]
pub struct Output {
    pub lines: String,
    pub notes: Vec<String>,
    pub observed: Vec<String>,
    pub record: Option<String>,
}

/// Opens the samples file at `path`. A path whose file name ends in [`PENDING`] is refused first, ahead of any
/// read of an entry: a file under that name is one of a run that failed or has not ended, and the tool prints
/// no line of record from it. The refusal reads the name the path gives and no entry, so a file of such a run
/// that stands under another name is not told from any other file. The open is attempted only where `path`
/// resolves to a regular file at the check, so a path that names a device then is refused unopened. The check
/// and the open resolve the path apart: the type of the opened file is checked again, so an entry that is no
/// regular file, put in the path's place between the two, is opened and then refused. A regular file put there
/// is read as the samples file.
fn samples(path: &Path) -> io::Result<File> {
    let name = path.file_name();
    if name.is_some_and(|name| name.as_encoded_bytes().ends_with(PENDING.as_bytes())) {
        return Err(io::Error::other(format!(
            "the path's file name ends in {PENDING}, the name of the file of a run that failed or has not \
             ended"
        )));
    }
    match std::fs::metadata(path)?.is_file() {
        true => input::open_regular(path),
        false => Err(io::Error::other("the path names no regular file")),
    }
}

/// Reads the volume's and the wire's samples files against `workload` and against `reference`, and derives
/// the output under the four values `given`, with the record where `record` asks for it. The output's notes
/// are the derivation's sentences and, last, the reference, which the record's last member states as well.
/// Its observations are the arrival's form of the volume's open part and, behind it, the slot time that the
/// rows of each of the wire's rate parts occupied, which stand in no line and no record. Where `stated`
/// names the volume's file as the first unit's form, the reader holds the file to that form. A volume's
/// file of that form, by its own failed page lines or by the call, gives its output only where `stated`
/// holds a pilot: the refusal stands behind both files' reads and ahead of the derivation, so a pair that
/// a read of either file refuses keeps that read's sentence. A volume's file that holds no page line
/// gives its output whatever `stated` holds: each of its lines carries [`NO_PAGE_LINES`], as [`marked`]
/// writes it, and one note, ahead of the reference, names the file, the missing page lines and the mark.
///
/// # Errors
///
/// A file that is unread or refused, with its path, two headers of two seeds, of two commits or of two
/// patch sets, a pair that names another commit than the reference's or states another patch set, a
/// schedule that is not built, a refused reservation of its room among the causes, a volume's file of the
/// first unit's form beside a call that states no pilot, with its path, and a list of the rows'
/// figures that finds no memory, in the derivation, the arrival's form or the record.
pub fn judged(
    workload: &Workload,
    volume: &Path,
    wire: &Path,
    reference: &Reference,
    given: &Given,
    stated: Stated,
    record: bool,
) -> Result<Output, String> {
    let opened = |which: Which, path: &Path| {
        let file = samples(path).map_err(|error| format!("{path:?}: {error}"))?;
        let opened = Opened::open(which, BufReader::new(file), workload);
        opened.map_err(|refused| format!("{path:?}: {refused}"))
    };
    let (device, transport) = (opened(Which::Volume, volume)?, opened(Which::Wire, wire)?);
    let seed = device.seed();
    if transport.seed() != seed {
        let other = transport.seed();
        return Err(format!(
            "{volume:?} names the seed {seed} and {wire:?} the seed {other}"
        ));
    }
    if device.commit() != transport.commit() {
        let (built, other) = (device.commit(), transport.commit());
        return Err(format!(
            "{volume:?} names the commit {built} and {wire:?} the commit {other}"
        ));
    }
    // Both files name one commit, and a checkout of one commit holds one patch directory: two patch sets
    // under one commit show two checkouts, of which one at the least held other patches than the commit's.
    if device.patches() != transport.patches() {
        let (built, other) = (device.patches(), transport.patches());
        return Err(format!(
            "{volume:?} states the patch set {built} and {wire:?} the patch set {other}"
        ));
    }
    // The two files agree with each other, which shows one checkout and no commit: a file states the
    // patches its writer's checkout held. The reference states the commit's own.
    let Reference { commit, patches } = reference;
    if device.commit() != commit || device.patches() != patches {
        let (built, patched) = (device.commit(), device.patches());
        return Err(format!(
            "{volume:?} and {wire:?} name the commit {built} and state the patch set {patched}, and the \
             reference names the commit {commit} with the patch set {patches}"
        ));
    }
    let schedule = Schedule::of(workload, seed);
    let schedule = schedule.map_err(|unbuilt| format!("the tape of the seed {seed}: {unbuilt}"))?;
    let device = match stated.first_unit {
        true => device.named_first_unit(),
        false => device,
    };
    let device = device.read(&schedule);
    let device = device.map_err(|refused| format!("{volume:?}: {refused}"))?;
    let transport = transport.read(&schedule);
    let transport = transport.map_err(|refused| format!("{wire:?}: {refused}"))?;
    // Both files are read: the schedule's rows are dropped ahead of the lists the derivation and the record
    // build.
    drop(schedule);
    // A record of the first unit's form is refused for a ceiling, a target, a noise reading and a seal, and
    // the command is told one purpose, a pilot: without it a file of that form gives nothing.
    if device.first_unit() && !stated.pilot {
        let shown = match stated.first_unit {
            true => "the call names the file as the first unit's form",
            false => "the file's failed page lines hold no state, the first unit's form",
        };
        return Err(format!(
            "{volume:?}: {shown}, and a file of that form gives pilot lines alone: the call states no \
             --purpose pilot, so no line and no record is made of it"
        ));
    }
    // A volume's file holds both readings of the statistics page at every part or a page line at none,
    // so the open part tells the second: it holds no reading, where each part of a file of the first
    // unit's form holds the reader's own. A run of record is written with both readings at every part,
    // so each line of a file with none carries the mark, whatever the call states, and no comparison
    // takes it.
    let unpaged = device.open().pages().is_none();
    let verdict = derive::derive(workload, &device, &transport, given);
    let verdict = verdict.map_err(|roomless| roomless.to_string())?;
    let mut notes = verdict.notes().to_vec();
    if unpaged {
        notes.push(format!(
            "{volume:?}: the file holds no page line, so each line of it carries the mark {NO_PAGE_LINES}, \
             which measure-compare refuses"
        ));
    }
    notes.push(format!(
        "reference: the commit {commit} with the patch set {patches}"
    ));
    let observed = arrival::notes(
        workload.object_bytes(),
        device.open(),
        device.held_read().is_some(),
        device.open_unread(),
    );
    let mut observed = observed.map_err(|roomless| roomless.to_string())?;
    observed.extend(derive::occupancy(workload, &transport));
    let record =
        record.then(|| record::text(workload, &device, &transport, given, (commit, patches)));
    let record = record
        .transpose()
        .map_err(|roomless| roomless.to_string())?;
    let lines = verdict.text();
    Ok(Output {
        lines: match unpaged {
            true => marked(&lines),
            false => lines,
        },
        notes,
        observed,
        record,
    })
}

/// `text` with the mark [`NO_PAGE_LINES`] as the one member of each line's `members`, the last member of
/// the line's object: the form in which the tool `measure-pair` writes a mark of its own. A line of
/// `text` holds no `members`, as the derivation writes it.
fn marked(text: &str) -> String {
    let lines = text.lines().map(|line| {
        let body = line.strip_suffix('}').unwrap_or(line);
        format!("{body}, \"members\": {{\"{NO_PAGE_LINES}\": 1}}}}\n")
    });
    lines.collect()
}

/// What a run writes: the text for standard output, the sentences for standard error, those ahead of the
/// record and the text and those behind them, and, for `lines` with `--record`, the record's path and text.
pub type Written = (String, [Vec<String>; 2], Option<(PathBuf, String)>);

/// Reads the arguments and the inputs for the target `os` and `arch` and derives what the run writes.
///
/// # Errors
///
/// The exit status with its sentence: 2 for a usage fault or another target, 1 for an input unread or refused,
/// a workload above the span's or the rate's ceiling, one whose open part holds more rows than a part may, a
/// reference of another form and a reservation that finds no memory among them.
pub fn decided(os: &str, arch: &str, args: &[OsString]) -> Result<Written, (u8, String)> {
    let (word, path) = input::admit(os, arch, args, arguments).map_err(|reason| (2, reason))?;
    let workload = input::file(&path, FILE_MAX_BYTES).and_then(|bytes| admitted(&bytes));
    let workload = workload.map_err(|reason| (1, format!("{path:?}: {reason}")))?;
    match word {
        Word::Plan => Ok((plan::text(&workload), [Vec::new(), Vec::new()], None)),
        Word::Lines {
            volume,
            wire,
            reference,
            given,
            record,
            stated,
        } => {
            let ordered = input::file(&reference, REFERENCE_BYTES);
            let ordered = ordered.and_then(|bytes| Reference::read(&bytes));
            let ordered = ordered.map_err(|reason| (1, format!("{reference:?}: {reason}")))?;
            let asked = record.is_some();
            let output = judged(&workload, &volume, &wire, &ordered, &given, stated, asked);
            let output = output.map_err(|reason| (1, reason))?;
            let sentences = [output.notes, output.observed];
            Ok((output.lines, sentences, record.zip(output.record)))
        }
    }
}

/// Creates the record at `path`, which holds no entry, writes `text` to it and syncs it. The record is created
/// with the mode 0644, less what the umask takes: the open asks for no write bit of the group or of others, so
/// a permissive umask leaves the record written by its owner alone.
///
/// # Errors
///
/// 1 where the record is not created, a path that holds an entry among the causes, and 3 where it is not
/// written whole or not synced, each with its sentence.
pub fn recorded(path: &Path, text: &str) -> Result<(), (u8, String)> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true).mode(0o644);
    let created = options.open(path);
    let file =
        created.map_err(|error| (1, format!("{path:?}: the record is not created: {error}")))?;
    stored(path, file, text)
}

/// Writes `text` to `file`, the record created at `path`, and syncs the file, so that an error the file system
/// reports behind the write ends the run ahead of the lines. The sync covers the file's bytes and not its
/// directory entry.
///
/// # Errors
///
/// 3 with the sentence, which names `path`, where the text is not written whole or the file is not synced.
fn stored(path: &Path, mut file: File, text: &str) -> Result<(), (u8, String)> {
    let written = file
        .write_all(text.as_bytes())
        .and_then(|()| file.sync_all());
    written.map_err(|error| {
        (
            3,
            format!("{path:?}: the record is not written whole: {error}"),
        )
    })
}

/// `run` first catches SIGXFSZ for the process, so a write that a soft file size limit stops returns an
/// error in the place of ending the run by the signal: a sentence that standard error does not take is
/// passed over, and a record or lines not written whole are exit 3. The handler stays installed for the
/// process behind the return, a usage fault among the returns. Descriptors 1 and 2 keep naming the same
/// open files from the call to its return, since the command compares its two standard streams once: a
/// caller that gives a stream another file meanwhile starts the tool in a child.
pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    entered(args, catch_file_size_signal)
}

/// `entered` is [`run`] with `catch` as the step that installs the SIGXFSZ handler. Where `catch` fails,
/// `entered` blocks SIGXFSZ in the calling thread, writes one sentence on standard error and returns 2,
/// ahead of every read and of every other write. With the signal blocked, that sentence's write returns
/// its error where standard error is a file at its soft file size limit, and the run still returns 2.
/// Where the block fails as well, `entered` writes nothing and returns 2: a write under the action SIGXFSZ
/// had at the tool's start could end the run by the signal, and standard error is best effort.
/// A run that goes on writes its text through [`Behind::output`] and its sentences through [`Behind`], so
/// one regular file that a caller opened once for each stream holds the sentences ahead of the text, the
/// text and the observations in turn. The two streams are compared once, behind the run's reads and ahead
/// of its first write, through their own descriptors, so the comparison and the text's write take no
/// descriptor of such a file.
pub(crate) fn entered(args: &[OsString], catch: fn() -> io::Result<()>) -> u8 {
    let mut err = io::stderr();
    if let Err(error) = catch() {
        if block_file_size_signal().is_ok() {
            let _ = writeln!(err, "{NAME}: SIGXFSZ cannot be caught: {error}");
        }
        return 2;
    }
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    let decided = decided(os, arch, args);
    let mut err = Behind::new(err);
    let out = err.output();
    ran(decided, out, &mut err)
}

/// Writes what a run decided and returns its exit status: the sentences ahead go to `err`, then the record
/// is created where the run names one, then the text goes through `out`, and the sentences behind, a run's
/// observations, go to `err` last, so none of them takes room ahead of the text where both streams share one
/// bounded file. A record that is not created ends the run at status 1, and one that is not written whole
/// or not synced at status 3, each ahead of `out`, so standard output stays empty; the observations then
/// stand behind that failure's sentence, as they stand behind the sentence of a text not written whole.
fn ran(
    decided: Result<Written, (u8, String)>,
    out: impl FnOnce(&str) -> io::Result<()>,
    err: &mut impl Write,
) -> u8 {
    let (text, [notes, observed], record) = match decided {
        Ok(written) => written,
        Err((status, reason)) => {
            let _ = writeln!(err, "{NAME}: {reason}");
            if status == 2 {
                let _ = writeln!(err, "{USAGE}");
            }
            return status;
        }
    };
    for note in &notes {
        let _ = writeln!(err, "{NAME}: {note}");
    }
    let recorded = match &record {
        Some((path, record)) => recorded(path, record),
        None => Ok(()),
    };
    let unwritten = |error| (3, format!("the output is not written whole: {error}"));
    let status = match recorded.and_then(|()| out(&text).map_err(unwritten)) {
        Ok(()) => 0,
        Err((status, reason)) => {
            let _ = writeln!(err, "{NAME}: {reason}");
            status
        }
    };
    for note in &observed {
        let _ = writeln!(err, "{NAME}: {note}");
    }
    status
}

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;
