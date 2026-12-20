//! The words of `measure-pair` and the one command `lines`.
//!
//! [`ended`] gives a run's exit status with the text of its two streams and writes neither, so
//! a refused input holds no line by construction; [`run`] writes them. The one file [`ended`]
//! writes is the record of `--record`, which it creates new once the input is taken, ahead of
//! its return, so a second call with the same words meets the entry and is refused.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use super::cap;
use super::run::{GET_RETRIES, MARKS, Run, Stage, numbered};
use super::{NAME, driven, gate, record, rows, schedule};
use crate::measure::input;
use crate::measure::judge::Line;
use crate::measure::reader::{self, Value};
use crate::measure::sha256;
use crate::measure::targets::Targets;
use crate::measure::workload::Workload;
use crate::stream::{block_file_size_signal, catch_file_size_signal};

const FILE_MAX_BYTES: u64 = 1 << 20;
const SAMPLES_MAX_BYTES: u64 = 1 << 33;

/// The flag of the client class's sustained rate.
const SUSTAINED: &str = "--sustained-bits-per-second";

const USAGE: &str =
    "usage: measure-pair lines --workload FILE --samples FILE [--samples-sha256 DIGEST]
                           [--sustained-bits-per-second N] [--targets FILE] [--record FILE]
                           [--member NAME=NUMBER]...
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
driver's file is refused where two of its rows hold one order, where within a phase a row that
started behind another holds a smaller order, and where a phase's greatest in_flight stands
under the least count of requests in flight that the phase's stamps force or above the most
that they admit.
Each opening and closing line of a driver's phase states what the client counted at that bound,
read outside the phase's span: counters, six counts of the client's port in one order, the
port's five allowance counts and then the receiving port's count of missed frames, each a whole
number or null where the client gave none, and handle_counters, the client's own counters, each
a whole number under the name the client gives it, with a counter the client does not have
absent. Behind those two a phase line may state poll_turns, a whole number, the cumulative
count of turns of the thread that turns the client's poll, read at that bound; a line with no
count states no such member, the command requires it of no line and reads it for nothing, and
a header whose members name poll_turns is refused, since the count belongs to a phase's bound.
Between the closing line of steady and the opening line of saturation stand the opening
and the closing line of read_back, with the same members and no row between them; the two lines
bound the read-back's checks and open no measured phase, and the command reads them for no
span, count, width or rate. A driver's file whose phase lines state no counters and that holds
no lines of read_back is the earlier form: every phase line of a file is of the form of its
first one, so a file that states counters on some lines alone is refused, and so is a row
between the two lines of read_back. The owner's port is not read in a driven run: an owner
reports no counters to a client, and the record says so.
--sustained-bits-per-second gives the client class's sustained rate in bits a second on the
wire, a whole number above 0, as the run's order states it. It is required beside a driver's
file, which is refused without it, and taken beside the hit gate's file, where it changes no
line. From it and the workload file the command derives the cap of each throughput row, the
most body bytes a second of the workload's mix that the rate carries: a datagram costs its bytes
and 42 of Ethernet, IPv4 and UDP headers; an object crosses as its metadata and body in DATA
datagrams of at most 8,192 bytes of payload behind a header of 192; a hit of the mix costs one
object of each class by its weight toward the client, and a fill one datagram of a header more
for each object; the cap is the mix's body bytes over those wire bytes, times the rate over 8,
rounded down. io2.hit-throughput and io2.fill-throughput print the lesser of the phase's figure
and the row's cap for value, low and high. At 3,750,000,000 bits a second and the kind's four
classes the caps are 454,865,233 bytes a second for hits and 453,357,029 for fills.
Beside each latency line it prints from a driver's file the command writes one note on standard
error that names the row and the phase steady and states how far the client's counter
fetch.get_retries rose over the phase, its closing reading less its opening one, or the word
unknown where either reading is missing, as in every file of the earlier form, or the later
is the lower. The count is of GET retries that fell due in the phase; it names no request and
changes no member or figure of a line.
A driver's file is refused where its header or its rows differ from the tape of the workload
file and the header's seed, where it holds another count of load rows or of steady GETs than
that tape gives or other counts in its closing line than its rows give, where a row of a
closed loop starts ahead of the row before
it or holds a smaller order than it, or the loop holds more requests in flight than the
workload file's concurrency, by its stamps or by the greatest in_flight of its rows, where the
saturation phase spans less than its saturation_s or a
row of it starts at or behind its begin plus saturation_s in microseconds, where
it holds no closing line, and where it ends in a failed line, which the refusal names. How many
requests the saturation phase made is the file's word: its rows follow the tape's saturation
section in order, from its start again where it ends. A steady
fill is refused unless it stands directly behind a miss of its key and intended send and is
first tried at or behind that miss's end, and a steady miss unless a fill row stands directly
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
gate's file is refused where its header differs
from the workload file, where its header plans more than 4,194,304 requests, the most one run of
the cell plans, where it holds another count of lines than its header plans, where a
line's intended send or record is off the schedule its rate and seed give or its source is not
the header's, where the first line is admitted behind its first attempt, since the cell's client
starts a run with no request in flight, where a line is first tried or admitted ahead of the
line before it, where a line is first tried behind an earlier line's first attempt or admission
that stands at or behind its own intended send, a pass of the cell's loop at which its GET was
due, where a line is first tried behind two ends of earlier
lines that differ and stand at or behind its own intended send, since a pass of that loop runs
one turn, which gives one end to every GET it decides, the two ends held behind an earlier
line that ended in an error ahead of the line's first attempt only where the earlier of them
stands at or behind the second pass behind the greatest such end, since the pass that retires
such a GET can run further turns, each at or behind that GET's end, and where
more of its GETs stand
between admission and end at one instant than its
header's slots. Its header names no kind and no workload digest: its lines take their kind, and
the large row its size, from the workload file given, and the record's workload_sha256 is that
file's digest, which the samples file does not attest.
A file of either form in which a latency row counts more than 33,554,432 samples is refused,
whichever rows a targets file selects. The workload file and a targets file hold at most 1 MiB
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
--targets prints a line only for a row the targets file holds, with a note for each row left
out. --member adds one member to every line printed for the hit gate's file and is refused beside a
driver's file, whose header names the run's members. --record creates FILE new, with the mode
0644 at most so that no group and no other account can write it, ahead of the
lines, with one JSON object of the run's counts, its table by object size, the two counts of
each latency row, its closed-loop rates and, for a driver's file, each closed-loop phase's mean
count of requests in flight, the steady phase's greatest in_flight as that phase's count in
flight, the header's debug_assertions, each phase's two readings of the port's six counts with
each count's difference, which is null where a reading is missing or the later is the lower,
the sustained rate as given, each throughput row's cap with the figure ahead of the cap, and
the sentence that the owner's port is not read; an entry at FILE is refused. The
record names the SHA-256 of the samples file's bytes as
samples_sha256, alike with --samples-sha256 and without it, and, for a driver's file, its
header's run and members. Where the write or its
sync fails, the command removes the
entry at FILE only where it is still the file it created; another file found there stays, and a
removal that fails or an entry that cannot be read is named in the refusal. The comparison and
the removal are two steps, so a file put at FILE between the two is removed in the created
file's place: the command takes FILE's directory as the run's own, which no other program
writes while it runs. The sync covers the record's bytes and neither the creation nor a removal
of its directory entry, so a host crash behind the command's end can leave no entry at FILE, or
the entry of a record the command removed.
Exit 0 once the lines are written whole. Exit 1 for an input refused or unread and for a record
not written, with standard output empty. Exit 2 for a usage fault, a target other than 64-bit
Linux on x86-64 or aarch64, or a SIGXFSZ that cannot be caught. Exit 3 where a write of the lines
returns an error; standard output may then hold part of them, and a record that --record created
stands.
The command catches SIGXFSZ, so a write that a soft file size limit stops returns its error: a
record at the limit is exit 1 and lines at it are exit 3.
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
    /// The client class's sustained rate in bits a second, where the words give one.
    sustained: Option<u64>,
    targets: Option<PathBuf>,
    record: Option<PathBuf>,
    members: Vec<(String, u64)>,
}

/// A run's exit status, the text for standard output and the lines for standard error.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Ended {
    pub(super) code: u8,
    pub(super) out: String,
    pub(super) err: Vec<String>,
}

/// `run` first catches SIGXFSZ for the process, so a write that a soft file size limit stops,
/// of the record or of standard output where that is a file, returns an error in place of
/// ending the run by the signal: a record not written is exit 1 and lines not written whole
/// are exit 3. The handler stays installed for the process behind the return, a usage fault
/// among the returns, and where it cannot be installed SIGXFSZ stays blocked in the calling
/// thread: a caller that keeps a signal policy of its own starts the tool in a child.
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
    let ended = ended(args);
    for line in &ended.err {
        let _ = writeln!(err, "{line}");
    }
    if ended.out.is_empty() {
        return ended.code;
    }
    let out = io::stdout().as_fd().try_clone_to_owned();
    match out.and_then(|out| File::from(out).write_all(ended.out.as_bytes())) {
        Ok(()) => ended.code,
        Err(error) => {
            let _ = writeln!(err, "{NAME}: the lines are not written whole: {error}");
            3
        }
    }
}

pub(super) fn ended(args: &[OsString]) -> Ended {
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    let (code, out, err) = match input::admit(os, arch, args, arguments) {
        Err(reason) => (2, String::new(), vec![format!("{NAME}: {reason}\n{USAGE}")]),
        Ok(asked) => match judged(&asked) {
            Err(reason) => (1, String::new(), vec![format!("{NAME}: {reason}")]),
            Ok((out, notes)) => (0, out, notes),
        },
    };
    Ended { code, out, err }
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
        SUSTAINED,
        "--targets",
        "--record",
    ];
    let [workload, samples, digest, sustained, targets, record] = input::flags(&others, names)?;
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
        sustained: sustained.transpose()?,
        targets: targets.map(PathBuf::from),
        record: record.map(PathBuf::from),
        members,
    })
}

/// The lines and the notes of `asked`, with its record created where it names one.
///
/// # Errors
///
/// The reason of an input refused or unread, or of a record not written.
fn judged(asked: &Asked) -> Result<(String, Vec<String>), String> {
    let named = |path: &Path, reason: String| format!("{path:?}: {reason}");
    let read = |path: &Path, limit| input::file(path, limit).map_err(|reason| named(path, reason));
    let workload = Workload::read(&read(&asked.workload, FILE_MAX_BYTES)?)
        .map_err(|refusal| named(&asked.workload, refusal.to_string()))?;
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
    let (run, wire) = if matches!(holds("form"), Some((_, Value::Integer(driven::FORM)))) {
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
        let caps = cap::caps(&workload, bits).ok_or_else(|| {
            refused(format!(
                "the cap of {bits} bits a second over the workload's mix does not stand in 128 bits"
            ))
        })?;
        let driven = driven::read(&bytes).map_err(refused)?;
        drop(bytes);
        schedule::held(&workload, &driven).map_err(refused)?;
        let run = driven.run(workload.population_objects());
        (run, Some((bits, caps)))
    } else if gated.iter().all(|key| holds(key).is_some()) {
        let mut run = gate::read(bytes, &workload).map_err(refused)?;
        run.members.clone_from(&asked.members);
        (run, None)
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
    if let Some(path) = &asked.record {
        let text = record::text(&workload, &run, &taken, wire);
        created(path, |file| {
            file.write_all(text.as_bytes())?;
            file.sync_all()
        })?;
    }
    let out = verdict.text();
    let notes = verdict.notes().iter().cloned();
    let notes = notes.chain(retried(&run, verdict.lines()));
    let notes = notes.map(|note| format!("{NAME}: {note}")).collect();
    Ok((membered(&out, &run.members, run.mark), notes))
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

/// Creates the record at `path`, which holds no entry, and hands the new file to `write`. The
/// open asks for the mode 0644, less what the umask takes: no write bit of the group or of
/// others.
/// Where `write` fails, the entry at `path` is removed only where it is still the file this
/// call created, as [`cleared`] reads it. A record that is not written whole then leaves no
/// entry and the same words can run again.
///
/// # Errors
///
/// The path with the cause: an entry that stands or another failed creation, or a failed
/// `write`, with what [`cleared`] learned of the entry behind it where one stays or may stay.
fn created(path: &Path, write: impl FnOnce(&mut File) -> io::Result<()>) -> Result<(), String> {
    let unwritten = |error: io::Error| format!("{path:?}: the record is not written: {error}");
    let mut options = OpenOptions::new();
    options.write(true).create_new(true).mode(0o644);
    let created = options.open(path);
    let mut file = created.map_err(unwritten)?;
    write(&mut file).map_err(
        |error| match cleared(path, &file, |path| fs::remove_file(path)) {
            None => unwritten(error),
            Some(left) => format!("{}, {left}", unwritten(error)),
        },
    )
}

/// What became of the entry at `path` behind a failed write of `file`, the file [`created`]
/// made there: `None` where no entry is left, and otherwise the words of the refusal.
///
/// The entry is removed, through `remove`, only where it is still `file`: the open file's
/// device and inode are those of the entry, read with no link followed. An entry that is
/// another file by then, put there since the creation, stays as it is. An entry that is gone,
/// at the comparison or at the removal, is no entry left. Where the entry or the open file
/// cannot be read for another cause, the comparison is not made and nothing is removed: the
/// entry may stay, and the words say so with the cause. The comparison and the removal are
/// two calls on the path: an entry put there between the two is removed in the created file's
/// place, and that window stays. The record's directory is taken as the run's own, which no
/// other program writes while the command runs.
fn cleared(
    path: &Path,
    file: &File,
    remove: impl FnOnce(&Path) -> io::Result<()>,
) -> Option<String> {
    let identity = |entry: fs::Metadata| (entry.dev(), entry.ino());
    let gone = |error: &io::Error| error.kind() == io::ErrorKind::NotFound;
    let made = file.metadata().map(identity);
    match (made, fs::symlink_metadata(path).map(identity)) {
        (Ok(made), Ok(stands)) if made == stands => match remove(path) {
            Err(kept) if !gone(&kept) => Some(format!("and its entry stays: {kept}")),
            _ => None,
        },
        (Ok(_), Ok(_)) => Some("and the entry at its path is another file, which stays".to_owned()),
        (_, Err(unread)) if gone(&unread) => None,
        (Err(unread), _) | (_, Err(unread)) => Some(format!("and its entry may stay: {unread}")),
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
