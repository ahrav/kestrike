//! `measure-raw-pair plan --workload FILE` prints the plan the raw cases run by, and
//! `measure-raw-pair lines --workload FILE --volume FILE --wire FILE --sustained-bits-per-s N
//! --peak-bits-per-s N --share N/D --rule NAME [--record FILE]` checks the two raw
//! samples files against the tape and prints a `MEASURE` line for each of the kind's seven rows that has a
//! value.
//!
//! `run` returns the exit status: 0 once the plan or the lines are written whole, 1 for an input refused or
//! unread and for a record that is not created, 2 for a usage fault or a target other than 64-bit Linux on
//! x86-64 or aarch64, 3 where the plan, the lines or the record are not written whole: standard output is not
//! duplicated, or a write to it or to the record, or the record's sync, returns an error. A run that exits 1
//! or 2 leaves standard output empty and creates no record.
//! A workload whose open part holds more rows than a part of a raw samples file may is a refused input, for
//! every word: no raw case's file of it would be read.

use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::{self, BufReader, Write};
use std::os::fd::AsFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use super::allowance::Given;
use super::raw::{Opened, Which};
use super::schedule::{self, Schedule};
use super::{NAME, derive, plan, record};
use crate::measure::input;
use crate::measure::workload::Workload;

const FILE_MAX_BYTES: u64 = 1 << 20;
/// What a raw case adds to the samples path it is given for the file's second name, which the file holds until
/// the case's verdict has passed. [`samples`] refuses a path under it.
pub(super) const PENDING: &str = ".pending";

pub const USAGE: &str = "usage: measure-raw-pair plan --workload FILE
       measure-raw-pair lines --workload FILE --volume FILE --wire FILE --sustained-bits-per-s N
                              --peak-bits-per-s N --share N/D --rule NAME [--record FILE]
plan prints the figures of the workload file that the raw cases of the cache crate's test build run by, one
line each: object_bytes, metadata_bytes, population_objects, volume_gib, concurrency, steady_s, saturation_s
and raw_flush, each name and its values separated by single spaces.
lines reads the raw samples file of the volume and of the wire, builds the tape of their seed again from the
workload file, in memory and whole, about 30 bytes for each row of the tape, since the tape's digest is
taken of all of it, and refuses a file unless: each of its lines is one value of the form, with its
members in the form's order and no white space around it; its header names the workload's kind, its digest,
one of its seeds and a commit of 40 lowercase hexadecimal digits; both headers name one seed and one commit;
its facts follow the derivation and end with the SHA-256 of the plan that plan prints for the workload and
the SHA-256 of the tape of the workload and the header's seed, so a file that a raw case ran by another
plan or by another tape is refused; the workload asks for no flush and for no span of the volume above 95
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
that starts a row leaves the depth in flight ahead of its one pick of completions, and the wire's parts are
held from above alone; the rows of a part stand
in the order they started; a row of either file ends at most 4294967295 microseconds behind its start; and a
row of the wire is ok where it ends less than a second behind its start and lost from a second on. That the
span fits the device, and that the queue the driver granted, which can be shorter than the one the case
asks for, holds the objects, stays the raw volume case's rule: the header names neither the device's bytes
nor the granted queue. A line
of a file holds at most 4096 bytes and a part at most 33554432 rows. A rate part holds fewer rows than the
storage its raw case reserves for a part, since a case ends a rate part that filled it: 300000 rows for
each second of saturation_s and 33554432 at the most, or the open part's rows where those are more, or, on
the volume, the commands of the queue where those are more. The rows of both files are kept in
memory, 24 bytes a row, in lists that can hold up to twice their rows while they grow.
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
rate and its ten parts are taken over a rate part's first saturation_s, the span in which the raw cases
hold the part at its depth: a row that ends at or behind that span's end counts for no rate. The bound on a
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
A volume's file names the arm of its run in its facts, between large_commands and the two digests, and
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
Each line of a rate part of the wire's file, its opening line and its closing line, holds one member more
behind its stamp: counters, an object of client and owner, the allowance counters of the pinger's port and of
the responder's as the raw wire case read them ahead of the part's begin and behind its end, outside the
part's clocks. Each port's member is its five counts in the port's order, bw_in_allowance_exceeded,
bw_out_allowance_exceeded, pps_allowance_exceeded, conntrack_allowance_exceeded and
linklocal_allowance_exceeded, or null where the port's read gave none or the responder's answer did not
arrive within a second. lines refuses a wire's file whose rate part lacks the member on either line, with
exit 1. The open part's lines
and the volume's hold no such member, and a file that holds one there is refused as well.
--sustained-bits-per-s N, --peak-bits-per-s N, --share N/D and --rule NAME are the four values an order
passes for the kind's value rules, each required: the client class's sustained rate and its peak rate in
bits a second, each a whole number of 1 or more; the share by which a part's tenths may differ, as two
whole numbers with D of 1 or more; and the rule's name, a text of one byte or more, which the record
states and the tool does not read. A number is written in digits alone, with no sign and no leading zero,
so the record states it as it was given. An order takes the four from the revision of the kind's value
rules that it names by its SHA-256; that file is no input of lines, and the tool holds no literal of a
value or of a term derived from one. A call that lacks one of the four, or gives one in another form, is a
usage fault. From the two rates and the workload's sizes and weights lines computes, for hits and for
fills, the cap, the peak's term and the threshold, in body bytes a second. One exchange of each class, each
class at its weight, carries the mix's body bytes; on the wire a hit costs, toward the client, its body and
metadata bytes and 234 bytes for each of its DATA datagrams, 192 of the datagram's header and 42 of the
Ethernet, IPv4 and UDP headers, with no frame check, preamble or gap, and a fill costs, toward the owner,
the same and 234 bytes more for its request. A rate of N bits a second carries N times the mix's body bytes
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
three decimals rounded up; and for each rate part of the wire the readings the regime's rule reads, the
parts hit-1 and fill-1 as hit and fill: under counters the two snapshots as the file holds them, begin and
end, and under differences each count's rise between them, null for a count where either snapshot holds
none of the port or the count stands lower at the end than at the begin, so a count that is missing or was
reset is written as missing and never as zero; under tenths_bytes_per_s the ten tenth rates of the part's
first saturation_s in the window's order, or null where no counting row ends there; under cap_bytes_per_s
the cap of the part's direction; under regime the part's word, baseline or peak, or null; and under reasons,
in words, each reason for which the part names none. The rate of a part stands in the record as its rows
give it, with no cap. Under allowance the record states the four values as given, the name under rule and
the share as its two numbers, and for hit and for fill the cap, the peak's term and the threshold, each
rounded down to a whole byte a second: figures to read, which no test of the regime takes.
The regime's word of hit and of fill is named from the part's own readings and never from its rate against
the cap. D is the rise of the client port's bandwidth counter of the part's direction between its two
snapshots, bw_in_allowance_exceeded for hit and bw_out_allowance_exceeded for fill, and R is the part's
rate. The part names no regime where it has no rate, where either reading of that counter is missing or
the later stands lower than the earlier, where D is 0, where the greatest and the least tenth differ by
more than the share of R, or where the least tenth stands under the threshold and the greatest at or above
it. Otherwise it names baseline where the greatest tenth stands under the threshold and peak where the
least stands at or above it. No term is rounded ahead of a test: a tenth t stands at or above the threshold
where 16 times the mix's bytes on the wire times t is at least the peak rate times the mix's body bytes,
and the tenths differ by more than the share N/D where D times their difference is more than N times R, so
tenths that differ by the share itself take a word. hit-1 and fill-1 are controls and take no word: with
one exchange in flight a control's depth, and not the allowance, can hold its rate, and its record says so
and says in words where its rate stands above the cap, which refutes nothing. The cap judges a throughput
line whatever the word or its absence. The record holds no line's low and high as such: the least and the
greatest of a wire part's ten tenths are the low and the high of a line that the wire's part gives, ahead
of the cap. It holds none of the counts by record size that the bound on a throughput line reads: a
line that a bound withholds is named with its counts or its slot times on standard error alone. FILE is
synced ahead of the
lines.
A workload file is read up to 1 MiB, and one whose open part, requests_per_second times steady_s, holds more
than 33554432 rows is refused: a part of a raw samples file holds no more. A workload whose tape holds more
than 33554432 rows in a section is refused as well: requests_per_second times the longer of steady_s and
restart_span_s in its open section, or population_objects in each of its two others. The tool holds the
tape's text whole where it builds the tape again, and at that count the text of the rows is under 3 GB:
33554432 rows of at most 28, 34 and 27 bytes in the load, the open and the saturation section, in a buffer
that grows by doubling. Exit 0 once the output is written
whole. Exit 1 for an input refused or unread and for a record that is not created, a path that holds an
entry among the causes, with standard output empty and no record created. Exit 2 for a usage fault or a
target other than 64-bit Linux on x86-64 or aarch64, ahead of the arguments. Exit 3 where the duplication of
standard output, a write of the plan, of the lines or of the record, or the record's sync returns an error:
the record is written ahead of the lines, so FILE can then stand, whole or in part, and a second run takes
another path.";

#[derive(Debug, PartialEq, Eq)]
pub enum Word {
    Plan,
    Lines {
        volume: PathBuf,
        wire: PathBuf,
        given: Given,
        record: Option<PathBuf>,
    },
}

/// The workload `bytes` hold, where a raw case's file of it would be read: the workload reader takes the bytes,
/// the open part holds no more rows than a part of a raw samples file may, and no section of the workload's
/// tape holds more rows than that.
///
/// # Errors
///
/// The workload reader's refusal, the count of an open part above a part's rows and the count of a section of
/// the tape above them, each as its sentence.
fn admitted(bytes: &[u8]) -> Result<Workload, String> {
    let workload = Workload::read(bytes).map_err(|refusal| refusal.to_string())?;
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
/// A flag that is missing, a rate that is no whole number of 1 or more, a share that is not two whole numbers
/// around one `/` with the second of 1 or more, a number in another form than its digits, and a name of no
/// byte or of bytes that are no UTF-8 text, each as its sentence.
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
                "--record",
                "--sustained-bits-per-s",
                "--peak-bits-per-s",
                "--share",
                "--rule",
            ];
            let [workload, volume, wire, record, sustained, peak, share, rule] =
                input::flags(rest, names)?;
            let (volume, wire) = (path(volume, "--volume")?, path(wire, "--wire")?);
            let workload = path(workload, "--workload")?;
            let word = Word::Lines {
                volume,
                wire,
                given: given([sustained, peak, share, rule])?,
                record: record.map(PathBuf::from),
            };
            Ok((word, workload))
        }
        Some((word, _)) => Err(format!("unknown word {word:?}")),
        None => Err("the word is missing".to_owned()),
    }
}

/// What `lines` writes: the lines' text, the sentences for standard error and, where the run asks for it, the
/// record's text.
#[derive(Debug, PartialEq, Eq)]
pub struct Output {
    pub lines: String,
    pub notes: Vec<String>,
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

/// Reads the volume's and the wire's samples files against `workload` and derives the output under the four
/// values `given`, with the record where `record` asks for it.
///
/// # Errors
///
/// A file that is unread or refused, with its path, and two headers of two seeds or of two commits.
pub fn judged(
    workload: &Workload,
    volume: &Path,
    wire: &Path,
    given: &Given,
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
    let schedule = Schedule::of(workload, seed);
    let schedule = schedule.map_err(|unbuilt| format!("the tape of the seed {seed}: {unbuilt}"))?;
    let device = device.read(&schedule);
    let device = device.map_err(|refused| format!("{volume:?}: {refused}"))?;
    let transport = transport.read(&schedule);
    let transport = transport.map_err(|refused| format!("{wire:?}: {refused}"))?;
    // Both files are read: the schedule's rows are dropped ahead of the lists the derivation and the record
    // build.
    drop(schedule);
    let verdict = derive::derive(workload, &device, &transport, given);
    Ok(Output {
        lines: verdict.text(),
        notes: verdict.notes().to_vec(),
        record: record.then(|| record::text(workload, &device, &transport, given)),
    })
}

/// What a run writes: the text for standard output, the sentences for standard error and, for `lines` with
/// `--record`, the record's path and text.
pub type Written = (String, Vec<String>, Option<(PathBuf, String)>);

/// Reads the arguments and the inputs for the target `os` and `arch` and derives what the run writes.
///
/// # Errors
///
/// The exit status with its sentence: 2 for a usage fault or another target, 1 for an input unread or refused,
/// a workload whose open part holds more rows than a part may among them.
pub fn decided(os: &str, arch: &str, args: &[OsString]) -> Result<Written, (u8, String)> {
    let (word, path) = input::admit(os, arch, args, arguments).map_err(|reason| (2, reason))?;
    let workload = input::file(&path, FILE_MAX_BYTES).and_then(|bytes| admitted(&bytes));
    let workload = workload.map_err(|reason| (1, format!("{path:?}: {reason}")))?;
    match word {
        Word::Plan => Ok((plan::text(&workload), Vec::new(), None)),
        Word::Lines {
            volume,
            wire,
            given,
            record,
        } => {
            let asked = record.is_some();
            let output = judged(&workload, &volume, &wire, &given, asked);
            let output = output.map_err(|reason| (1, reason))?;
            Ok((output.lines, output.notes, record.zip(output.record)))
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

pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    let out = |text: &str| {
        let out = io::stdout().as_fd().try_clone_to_owned()?;
        File::from(out).write_all(text.as_bytes())
    };
    ran(decided(os, arch, args), out, &mut io::stderr())
}

/// Writes what a run decided and returns its exit status: the sentences go to `err`, then the record is
/// created where the run names one, and the text goes through `out` last. A record that is not created ends
/// the run at status 1, and one that is not written whole or not synced at status 3, each ahead of `out`, so
/// standard output stays empty.
fn ran(
    decided: Result<Written, (u8, String)>,
    out: impl FnOnce(&str) -> io::Result<()>,
    err: &mut impl Write,
) -> u8 {
    let written = decided.and_then(|(text, notes, record)| {
        for note in &notes {
            let _ = writeln!(err, "{NAME}: {note}");
        }
        match &record {
            Some((path, record)) => recorded(path, record).map(|()| text),
            None => Ok(text),
        }
    });
    let text = match written {
        Ok(text) => text,
        Err((status, reason)) => {
            let _ = writeln!(err, "{NAME}: {reason}");
            if status == 2 {
                let _ = writeln!(err, "{USAGE}");
            }
            return status;
        }
    };
    match out(&text) {
        Ok(()) => 0,
        Err(error) => {
            let _ = writeln!(err, "{NAME}: the output is not written whole: {error}");
            3
        }
    }
}

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;
