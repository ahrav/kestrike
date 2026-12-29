//! `read` parses arguments after `sweep`, `point` or `condition` into an `Asked`. It rejects flags
//! invalid for the selected subcommand and values outside their bounds.

use std::collections::HashSet;
use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

use super::super::inputs::{LIMIT_MAX_S, number};
use super::rung::Load;
use crate::measure::input;

pub(super) const MIB: u64 = 1 << 20;
pub(super) const SIZE_LEAST: u64 = 4096;
pub(super) const DEPTH_MAX: u64 = 256;
const CPUS_MAX: u32 = 4096;
const RATE_MAX: u64 = 1_000_000_000;
const CONDITION_FLAGS: usize = 6;
const SWEEP_FLAGS: usize = 7;
const FLAGS: [&str; 12] = [
    "--condition",
    "--cpus",
    "--limit-s",
    "--fio",
    "--record",
    "--span",
    "--workload",
    "--load",
    "--size",
    "--depth",
    "--queues",
    "--rate",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in super::super) enum Word {
    Sweep,
    Point,
    Condition,
}

impl Word {
    pub(in super::super) const ALL: [Word; 3] = [Word::Sweep, Word::Point, Word::Condition];

    pub(in super::super) fn name(self) -> &'static str {
        match self {
            Word::Sweep => "sweep",
            Word::Point => "point",
            Word::Condition => "condition",
        }
    }

    fn flags(self) -> &'static [&'static str] {
        match self {
            Word::Sweep => &FLAGS[..SWEEP_FLAGS],
            Word::Point => &FLAGS,
            Word::Condition => &FLAGS[..CONDITION_FLAGS],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Condition {
    AsFound,
    Fresh,
    Preconditioned,
    Sustained,
}

impl Condition {
    const MADE: [Condition; 3] = [
        Condition::Fresh,
        Condition::Preconditioned,
        Condition::Sustained,
    ];

    pub(super) fn name(self) -> &'static str {
        match self {
            Condition::AsFound => "as-found",
            Condition::Fresh => "fresh",
            Condition::Preconditioned => "preconditioned",
            Condition::Sustained => "sustained",
        }
    }
}

/// `size` is `None` for the sizes of the workload file. `rate` is one drive's requests a second.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Point {
    pub(super) load: Load,
    pub(super) size: Option<u64>,
    pub(super) depth: u64,
    pub(super) queues: u64,
    pub(super) rate: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Asked {
    pub(super) drives: Vec<(String, String)>,
    pub(super) condition: Condition,
    pub(super) cpus: Vec<u32>,
    pub(super) limit: Duration,
    pub(super) fio: String,
    pub(super) record: PathBuf,
    pub(super) span: Option<u64>,
    pub(super) workload: Option<PathBuf>,
    pub(super) point: Option<Point>,
}

/// `processors` parses a CPU list such as `0-3,8`. It returns `None` for a malformed list and for a
/// list that names a processor twice.
pub(super) fn processors(list: &str) -> Option<Vec<u32>> {
    let read = |text: &str| {
        number("", text)
            .ok()
            .filter(|cpu| *cpu < u64::from(CPUS_MAX))
    };
    let mut held = Vec::new();
    for part in list.split(',') {
        let (first, last) = part.split_once('-').unwrap_or((part, part));
        let (first, last) = (read(first)? as u32, read(last)? as u32);
        held.extend((first <= last).then_some(first..=last)?);
        if held.len() > CPUS_MAX as usize {
            return None;
        }
    }
    let each: HashSet<u32> = held.iter().copied().collect();
    (each.len() == held.len()).then_some(held)
}

fn drive(word: Option<&OsString>) -> Result<(String, String), String> {
    let parted = word.and_then(|word| word.to_str()?.rsplit_once('='));
    let parted = parted.filter(|(path, serial)| path.starts_with('/') && !serial.is_empty());
    parted
        .map(|(path, serial)| (path.to_owned(), serial.to_owned()))
        .ok_or_else(|| format!("--drive takes an absolute path, '=' and a serial, not {word:?}"))
}

pub(super) fn read(word: Word, args: &[OsString]) -> Result<Asked, String> {
    let (mut drives, mut rest) = (Vec::new(), Vec::new());
    for pair in args.chunks(2) {
        match pair[0] == "--drive" {
            true => drives.push(drive(pair.get(1))?),
            false => rest.extend_from_slice(pair),
        }
    }
    let name = word.name();
    let one = word == Word::Sweep;
    if drives.is_empty() || (one && drives.len() > 1) {
        let more = if one { "" } else { " or more" };
        return Err(format!("{name} takes one --drive{more}"));
    }
    let values = input::flags(&rest, FLAGS)?;
    let mut stated = [None; FLAGS.len()];
    for ((flag, value), text) in FLAGS.into_iter().zip(values).zip(&mut stated) {
        let Some(value) = value else { continue };
        if !word.flags().contains(&flag) {
            return Err(format!("{name} takes no {flag}"));
        }
        *text = Some(
            value
                .to_str()
                .ok_or(format!("{flag} {value:?} is not UTF-8"))?,
        );
    }
    let of = |name: &str| {
        FLAGS
            .iter()
            .position(|flag| *flag == name)
            .and_then(|at| stated[at])
    };
    let needed = |flag: &str| of(flag).ok_or(format!("{name} needs {flag}"));
    let counted = |flag: &str, most: u64| match number(flag, needed(flag)?)? {
        count if (1..=most).contains(&count) => Ok(count),
        count => Err(format!("{flag} {count} is outside 1 to {most}")),
    };
    let sized = |flag: &str, unit: u64, most: u64| match of(flag).map(|_| counted(flag, most)) {
        Some(Ok(bytes)) if bytes % unit != 0 => Err(format!("{flag} is no multiple of {unit}")),
        read => read.transpose(),
    };
    let condition = match of("--condition") {
        None if word == Word::Point => Condition::AsFound,
        stated => Condition::MADE
            .into_iter()
            .find(|made| Some(made.name()) == stated)
            .ok_or("--condition is fresh, preconditioned or sustained")?,
    };
    let list = needed("--cpus")?;
    let workload = of("--workload").map(PathBuf::from);
    let point = match word {
        Word::Sweep | Word::Condition => None,
        Word::Point => {
            let load = needed("--load")?;
            let known = Load::CLIMBED.into_iter().find(|known| known.name() == load);
            let load = known.ok_or_else(|| format!("--load {load:?} is no load"))?;
            let size = sized("--size", SIZE_LEAST, MIB)?;
            if size.is_some() == workload.is_some() {
                return Err("point takes one of --size and --workload".to_owned());
            }
            Some(Point {
                load,
                size,
                depth: counted("--depth", DEPTH_MAX)?,
                queues: counted("--queues", u64::from(CPUS_MAX))?,
                rate: sized("--rate", 1, RATE_MAX)?,
            })
        }
    };
    Ok(Asked {
        drives,
        condition,
        cpus: processors(list)
            .ok_or_else(|| format!("--cpus {list:?} is no list of processors, each once"))?,
        limit: Duration::from_secs(counted("--limit-s", LIMIT_MAX_S)?),
        fio: needed("--fio")?.to_owned(),
        record: PathBuf::from(needed("--record")?),
        span: sized("--span", MIB, u64::MAX)?,
        workload,
        point,
    })
}

macro_rules! usage {
    ($word:literal, $lines:literal, $about:literal, $after:literal) => {
        concat!(
            "usage: measure-raw ",
            $word,
            $lines,
            "\n       measure-raw ",
            $word,
            " --help\n",
            $about,
            "
--drive names a whole NVMe block device and the serial that the kernel reports for it. ITS DATA IS
LOST. Ahead of its first write the command refuses another serial or none, a serial that two
controllers report or whose controller holds several namespaces, a partition, a path that is no
block device, a drive that is read-only or takes no blocks of 4 KiB, a zoned drive, whose
queue/zoned reads another word than none, and one whose queue/iostats is not 1. The count of
controllers and namespaces holds at that moment and behind each run of fio: a
namespace that has several paths is outside what the command serves.
The command opens the drive once, holds it with O_EXCL and a flock until it ends, and hands fio that
open drive, so a path that moves meanwhile leads fio to no other. O_EXCL refuses a drive that is
mounted or that another program opened with O_EXCL. It does not refuse a program that opens the
drive without it, such as an fio started by hand. The command therefore compares the kernel's
counters of the drive with what its own fio moved, for each run and between two runs, and refuses a
drive that moved more or less, that was flushed or that has requests in flight behind fio. fio's own
count covers its reads and writes of every disk, so foreign reads up to that many can pass, and
foreign writes during a load that writes. No counter holds an NVMe command that a program hands to
the drive past the kernel's queue. The flock keeps udev from reading the drive behind each run. It
lies on the node that --drive named, so a program that takes its lock on another node of the same
drive does not see it.
Behind each run the command reads the drive's identity and length again.
  --span BYTES   the part of the drive that the loads use, from its start, a multiple of 1 MiB for
                 each queue that shares it. Without it the whole drive, less the last bytes that do
                 not divide so. Each queue takes an equal part of it in whole requests,
                 region_bytes, and what is left over is not used
  --cpus LIST    processors, as 0-3,8; each queue is one fio job on a processor of its own. Several
                 drives take equal parts of LIST in the order of --drive. N queues run on the first
                 N of a part, the overwrites of sustained too, and each other step of a condition on
                 its first; the rest stays unused. fio takes a processor that is online and whose
                 number is below the count of those online and below 1024. The command reads that
                 count from the kernel's list, and fio counts by its own C library
  --limit-s N    seconds of CLOCK_MONOTONIC from the command's start, 1 to 604800, for its waits and
                 its runs of fio. The making of the record, its first sync and its write stand
                 outside them, and so does the wait for a killed fio to end: a drive that stops
                 answering holds that wait for as long as the kernel's own timeouts take
  --fio PATH     fio 3.32 with its libaio engine, an absolute path to fio itself and to no script or
                 launcher: a stop ends the one process that the command started. The command asks it
                 for its release ahead of the first write. It holds that program open, so a name
                 that another program takes meanwhile starts no other. A rewrite of that file in
                 place is not covered.
  --record FILE  a new file, made ahead of the first write and written whole at the end, in a
                 directory that the command may read
Conditions, made by the command:
  fresh           a discard of the whole drive, then one sequential write of the span. A drive whose
                  queue reports no discard is refused, and so is a discard that the kernel did not
                  count whole. Linux counts a discard as done that the device rejects as
                  unsupported, so fresh means a discard that the kernel accepted.
  preconditioned  two sequential passes of 128 KiB writes over the whole drive, whatever the span:
                  an unwritten rest is a pool of free blocks. The drive's last bytes that fill no
                  128 KiB stay as they are.
",
            $after,
            "Each run of fio has its own seconds and 30 more, then a kill and no second try. A run that writes
the drive or the span once is bounded by --limit-s alone. Behind a kill the command waits until fio
has ended, however long that takes. SIGINT, SIGTERM, SIGHUP, the limit and a refused run end fio,
and the command writes its record with exit 1 and the cause as refusal. A signal that was ignored
when the command started stays ignored, as SIGHUP is under nohup. The steps of the condition
hold no refused or cut step, which can have changed the drive all the same; a step of overwrites
that was cut holds its finished runs. A line of another form leaves no record, and no more does a
refusal ahead of the record's making: of the drive, the shape, fio's file or the record's place. A
later refusal, as of fio's release, leaves a record with exit 1. A SIGKILL of the command leaves
fio to its own end. The outcome is decided once behind the last run of fio: a stop up to there
leaves the finished point or climbs in a record of exit 1, and a later one changes neither the
record nor the exit. An empty record is that of a command that was killed or could not write it.
The command refuses a shape for which fio's data buffers would take more than half of the memory
that is available. That is an estimate of the buffers and no promise against an end by the kernel.
It refuses one too for which the kernel has too few events of asynchronous I/O left, a point of
more jobs than fio runs, and one whose jobs pass the limit of open files that fio inherits: each job
opens its drive once, and the command counts 32 descriptors more. A higher ulimit -n helps there.
The record names each processor with the device queue that the kernel gives it, queue_entries, which
are the entries of one device queue, and the most bytes that one device command carries. A drive
that gives a processor several queues, as for reads and writes apart or for polling, is refused.
Behind each run of fio the command reads again the map, the processors online and its own list of
processors, and refuses a run behind which a processor has another queue or one of the two lists
differs; a map that changes and returns between two of these reads is not seen. N queues run on the
first N processors of the list. device_commands is the commands that the device queues of the rung
hold together, one fewer than its entries for each. device_in_flight is a bound worked out from
these and no reading: at most so many of asked_in_flight are whole at the device, since each request
takes as many commands as the smallest size asked needs. It counts whole requests: commands of one
request more can be at the device, and it can be 0 while one request works, where that request takes
more commands than a queue holds. The rest waits in the kernel, but for neighbouring writes that it
merges into one command. load_ahead_s is 12
s for each rung of the same climb right ahead of this one that asked for as much in flight or more,
back to the first that asked for less, and this one's warm-up; a point has its warm-up alone.
A rung or a point is taken where each queue ran its 10 s and all ran at least half of them together.
fio states a run in whole milliseconds, so a reading of 9,999 ms is taken as the 10 s. What all
queues ran together is counted as twice the shortest queue's run less the time that the command saw
behind the warm-up, and a run where that is under 5 s is refused.
requests and ran_ms hold the requests that completed behind the warm-up and the milliseconds of the
longest queue, and the rates are their quotient. The rates of the rung itself count its reads and
writes together over the longest queue of either. processor_percent is one queue's mean share of its
processor in user and system time as fio states it. 105 is a bound that the command asks of fio's
figure, and the record states the figure. The latency figures are
fio's lat_ns, from ahead of a request's submit to its completion; a percentile of about 17 s or
more, fio's last bin, reads null. A write is direct; the record holds the drive's write-cache
report, and the command flushes nothing.
Exit 0 behind a whole record, 1 for a refusal or a sweep that left a climb unsettled, 2 for a command
line of another form."
        )
    };
}

pub(super) fn usage(word: Word) -> &'static str {
    match word {
        Word::Sweep => usage!(
            "sweep",
            " --drive PATH=SERIAL --condition fresh|preconditioned|sustained
                         --cpus LIST --limit-s N --fio PATH --record FILE [--span BYTES]
                         [--workload FILE]",
            "Drives one raw disk to the plateau of each load and size, and records each plateau with the drive's
condition and what bound it. The loads are random reads, sequential writes and a mix of 95 percent
random reads and 5 percent sequential writes. The sizes are the powers of two from 4 KiB to 1 MiB.
With --workload each load has one climb more, of size \"workload\": requests of that workload file's
object sizes, rounded and split as measure-raw's standing job file has them. Its rungs give payload
bytes a second beside the drive's, an estimate by the mix asked. fio draws a size again where it
does not fit ahead of the end of a queue's part, so a part too short to keep such draws near 1 in
100 is refused.",
            "  sustained       those passes, then random 4 KiB overwrites of the span in runs of 75 s, back to
                  back, on four queues of depth 32, or on two or one where the drive has fewer than
                  four processors. They go on for 1,800 s of runs or more and until the last five
                  runs settle: their range is at most 20 percent of their mean, and the best line
                  through them moves by at most 10 percent of it. Those are the bounds of the SNIA
                  Solid State Storage Performance Test Specification 2.0.1, 2.1.24; the five runs
                  one behind the other are this command's. The starts of the last five runs span
                  five minutes or more, and window_s of the record states how many seconds, so a
                  rate that still falls by 2 percent a run passes.
                  The record holds the rate of each run. A drive that has not settled 5,400 s behind
                  the first start ends the command with exit 1. A --limit-s under the 1,800 s is
                  refused ahead of the first write.
Reads come first. Ahead of each load that writes, fresh is made again, and under sustained the
overwrites run again until five runs settle. The condition is the drive's state ahead of the first
climb of a load; each later climb finds what the climbs before it wrote. Each rung writes in order
from the start of its queues' parts, so a later rung of a climb, and the repeat that is its ceiling,
write again the blocks that an earlier one wrote in order, under sustained too.
Each climb starts at one queue of depth 1. It doubles the depth while that raises the bytes a second
by 2 percent or more, else the queues, and goes back to the depth behind each gain, so a rate that
is flat in depth on one queue goes on. Each rung runs 10 s behind 2 s of warm-up.
A climb ends where a doubled depth and a doubled count of queues each raised the rate of its rung by
under 2 percent. A drive can serve a burst above the rate it holds, so that same rung then runs once
more behind those two, 36 s into the load or later. ceiling is the rate of this repeat, which
held_rung names; best_rung is the rung of the greatest rate, a burst included. A burst that outlasts
the repeat still reads as the ceiling: load_ahead_s of the held rung says how long the load had run.
Where a doubling stands 2 percent or more above the repeat, or the repeat above its rung, the
doublings run again, at most twice in a climb. Each side of these tests is one rate over 10 s, so a
drive whose rungs repeat less closely than 2 percent moves a climb's end.
At depth 256, which cannot double, the climb tries depth 128 on as many queues and goes on from it
where it holds the rate, else on twice the queues. It ends as unsettled where the repeat stands 2
percent or more above that rung too. Behind a repeat at depth 256 the step to depth 128 on as many
queues runs once for each count of queues: a climb that comes back to depth 256 on the same count
goes on at twice the queues.
Some drives serve even and odd device queues from two halves, and the processor picks the queue.
Where the doubled count's processors stand on queues of one parity, or on no queue more than ahead
of it, the count is doubled again ahead of the climb's end: until they stand on both parities and on
a queue more, or, where the list has no such count, behind two flat doublings one after the other,
once a further queue of the list was tried or where the list has none. A list whose queues all have
one parity can leave a further queue untried, and it can still read
drive at the rate of one half, so name processors on queues of both.
bound is drive for a climb that ended so: more depth and more queues raised nothing. A limit that
the host sets on the drive, as a cgroup's io.max does, reads the same. bound is unsettled, with no
ceiling, where ran_out names what stood in the way: processors, depth, processors and depth, or
repeats, where the third repeat still moved. A sweep with an unsettled climb runs to its end and
exits 1. bound is cut where the command ended. A count of processors that is no power of two leaves
the rest unused. least_in_flight is the least depth times queues within 2 percent of the ceiling, or
of the best rung where there is none. A rung that read as much ahead of the ceiling's repeat can
have read a burst, so it runs once more behind that repeat, the fewest in flight first, until one
reads within 2 percent of the ceiling. A leaner rung that then reads 2 percent or more above the
ceiling stays in the record as it was read, and the ceiling does not move: it is a reason to sweep
again.
"
        ),
        Word::Point => usage!(
            "point",
            " --drive PATH=SERIAL [--drive PATH=SERIAL ...]
                         --load random-read|sequential-write|mixed-95-5
                         --size BYTES|--workload FILE --depth N --queues N [--rate N]
                         [--condition fresh|preconditioned|sustained] --cpus LIST --limit-s N
                         --fio PATH --record FILE [--span BYTES]",
            "Measures one raw point for 10 s behind 2 s of warm-up, on each named drive at the same time.
--depth is a queue's, 1 to 256, and --queues each drive's; the drives share LIST in equal parts. The
loads are random reads, sequential writes and a mix of 95 percent random reads and 5 percent
sequential writes. --size is a multiple of 4 KiB up to 1 MiB, and --workload takes the object sizes
of that workload file in its place.
--rate is each drive's requests a second, divided over its queues and rounded down for each job; the
offered_per_s of the record is what the jobs were told together and no reading: requests_per_s is
what completed, and the latency leaves out the time that a late request waited for its submit.
Rounding shifts the mix and the split at a low rate.
Pacing is linear. fio waits for the requests in flight ahead of each pause, so how many are in
flight follows from the rate and the drive, and the record holds the depth levels: fio states them
for each queue, and their mean over the queues, weighted by the requests that each issued, is this
command's. At a rate
each size of a workload runs as a job of its own with the whole --depth, so a queue's processor
serves one job of each size, and processor_percent is their sum. parts holds the rates and the
percentiles of each size, and the payload follows from what each size moved. Each such job takes
its queue's part in whole requests of its size, and region_bytes is the least of these regions.
Without a rate one job draws the sizes, size reads \"workload\", and no figure stands by size.",
            "  sustained       as measure-raw sweep --help states it.
Without --condition the record reads as-found, which is no condition for a ceiling or a share. A
block that was never written can answer a read without the medium. A drive that was idle can serve a
burst above the rate it holds, and the 2 s of warm-up need not spend it.
"
        ),
        Word::Condition => usage!(
            "condition",
            " --drive PATH=SERIAL [--drive PATH=SERIAL ...]
                             --condition fresh|preconditioned|sustained --cpus LIST --limit-s N
                             --fio PATH --record FILE [--span BYTES]",
            "Makes a condition on each named drive at the same time and measures no load.",
            "  sustained       as measure-raw sweep --help states it.
"
        ),
    }
}

#[cfg(test)]
#[path = "asked_tests.rs"]
mod tests;
