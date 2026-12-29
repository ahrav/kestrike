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
const FLAGS: [&str; 17] = [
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
    "--seconds",
    "--bytes",
    "--burst-s",
    "--burst-bytes",
    "--start-at-us",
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
    pub(super) length: Option<Length>,
    pub(super) start_at_us: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Length {
    Seconds { all: u64, burst: u64 },
    Bytes { all: u64, burst: u64 },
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
    pub(super) again: bool,
}

/// `processors` parses a CPU list such as `0-3,8`. It returns `None` for a malformed list and for a
/// list that names a processor twice.
pub(in crate::tools) fn processors(list: &str) -> Option<Vec<u32>> {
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
    let (mut drives, mut rest, mut again) = (Vec::new(), Vec::new(), false);
    let mut words = args.iter();
    while let Some(flag) = words.next() {
        match flag.to_str() {
            Some("--again") if word == Word::Condition && !again => again = true,
            Some("--drive") => drives.push(drive(words.next())?),
            _ => rest.extend([Some(flag), words.next()].into_iter().flatten().cloned()),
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
    if again && condition == Condition::Sustained {
        return Err("--again takes fresh or preconditioned".to_owned());
    }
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
            let burst = |flag: &str, all: u64| match of(flag).map(|_| counted(flag, all - 1)) {
                Some(burst) => burst,
                None => Ok(0),
            };
            let length = match (of("--seconds"), of("--bytes")) {
                (None, None) => None,
                (Some(_), None) => {
                    let all = counted("--seconds", LIMIT_MAX_S)?;
                    let burst = burst("--burst-s", all)?;
                    Some(Length::Seconds { all, burst })
                }
                (None, Some(_)) if load == Load::Write && size.is_none() => {
                    let all = counted("--bytes", u64::MAX)?;
                    let burst = burst("--burst-bytes", all.saturating_mul(drives.len() as u64))?;
                    Some(Length::Bytes { all, burst })
                }
                _ => {
                    let why =
                        "--bytes takes no --seconds and is of sequential writes of --workload";
                    return Err(why.to_owned());
                }
            };
            let lone = match length {
                Some(Length::Seconds { .. }) => ["--burst-bytes"].as_slice(),
                Some(Length::Bytes { .. }) => &["--burst-s", "--rate"],
                None => &["--burst-s", "--burst-bytes"],
            };
            if let Some(flag) = lone.iter().find(|flag| of(flag).is_some()) {
                return Err(format!("{flag} does not stand beside this length"));
            }
            Some(Point {
                length,
                start_at_us: of("--start-at-us")
                    .map(|_| counted("--start-at-us", u64::MAX))
                    .transpose()?,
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
        again,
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
block device, a drive that is read-only or takes no blocks of 4 KiB, and one whose queue/iostats is
not 1. The count of controllers and namespaces holds at that moment and behind each run of fio: a
namespace that has several paths is outside what the command serves.
The command opens the drive once, holds it with O_EXCL and a flock until it ends, and hands fio that
open drive, so a path that moves meanwhile leads fio to no other. O_EXCL refuses a drive that is
mounted or that another program opened with O_EXCL. It does not refuse a program that opens the
drive without it, such as an fio started by hand. The command therefore compares the kernel's
counters of the drive with what its own fio moved, for each run and between two runs, and refuses a
drive that moved more or less, that was flushed or that has requests in flight behind fio. fio's own
count covers its reads and writes of every disk, so foreign reads up to that many can pass, and
foreign writes during a load that writes. No counter holds an NVMe command that a program hands to
the drive past the kernel's queue. The flock keeps udev from reading the drive behind each run.
Behind each run the command reads the drive's identity and length again.
  --span BYTES   the part of the drive that the loads use, from its start, a multiple of 1 MiB for
                 each queue that shares it. Without it the whole drive, less the last bytes that do
                 not divide so. Each queue takes an equal part of it in whole requests,
                 region_bytes, and what is left over is not used
  --cpus LIST    processors, as 0-3,8; each queue is one fio job on a processor of its own. Several
                 drives take equal parts of LIST in the order of --drive. N queues run on the first
                 N of a part, the overwrites of sustained too, and each other step of a condition on
                 its first; the rest stays unused. fio takes a processor that is online and whose
                 number is below the count of those online and below 1024
  --limit-s N    seconds of CLOCK_MONOTONIC from the command's start, 1 to 604800, for its waits and
                 its runs of fio. The write of the record stands outside them, and so does the
                 wait for a killed fio to end: a drive that stops answering holds that wait for as
                 long as the kernel's own timeouts take
  --fio PATH     fio 3.32 with its libaio engine, an absolute path to fio itself and to no script or
                 launcher: a stop ends the one process that the command started. The command asks it
                 for its release ahead of the first write It holds that program open, so a name that
                 another program takes meanwhile starts no other.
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
and the command writes its record with exit 1 and the cause as refusal. The steps of the condition
hold no refused or cut step, which can have changed the drive all the same; a step of overwrites
that was cut holds its finished runs. A line of another form, a refusal of the drive or the shape
and a record that cannot be made leave no record. A SIGKILL of the command leaves fio to its own
end. The outcome is decided once behind the last run of fio: a stop up to there leaves the finished
point or climbs in a record of exit 1, and a later one changes neither the record nor the exit. An
empty record is that of a command that was killed or could not write it.
The command refuses a shape for which fio's data buffers would take more than half of the memory
that is available. That is an estimate of the buffers and no promise against an end by the kernel.
It refuses one too for which the kernel has too few events of asynchronous I/O left, and a point of
more jobs than fio runs. The record names each processor with the device queue that the kernel gives
it, the entries of a queue and the most bytes that one device command carries. A drive that gives a
processor several queues, as for reads and writes apart or for polling, is refused. The command
reads the map again behind each run of fio and refuses a run behind which a processor has another
queue; a map that changes and returns inside one run is not seen. N queues run on
the first N processors of the list. device_in_flight is a bound worked out from these and no
reading: at most so many of asked_in_flight are at the device, since a queue holds one command fewer
than its entries and each request takes as many commands as the smallest size asked needs. The rest
waits in the kernel, but for neighbouring writes that it merges into one command. load_ahead_s is 12
s for each rung of the same climb right ahead of this one that asked for as much in flight or more,
back to the first that asked for less, and this one's warm-up; a point has its warm-up alone.
A rung or a point is taken where each queue ran its 10 s and all ran at least half of them together.
requests and ran_ms hold the requests that completed behind the warm-up and the milliseconds of the
longest queue, and the rates are their quotient. processor_percent is one queue's mean share of its
processor in user and system time, which fio's rounding can carry to 105. The latency figures are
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
                  one behind the other are this command's. Their starts span five minutes, which the
                  record names as window_s, so a rate that still falls by 2 percent a run passes.
                  The record holds the rate of each run. A drive that has not settled 5,400 s behind
                  the first start ends the command with exit 1.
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
percent or more above that rung too.
Some drives serve even and odd device queues from two halves, and the processor picks the queue.
Where the doubled count's processors stand on queues of one parity, or on no queue more than ahead
of it, the count is doubled again ahead of the climb's end: until they stand on both parities and on
a queue more, or, where the list has no such count, behind two flat doublings one after the other,
once a further queue of the list was tried. A list whose queues all have one parity can still read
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
                         --fio PATH --record FILE [--span BYTES] [--start-at-us N]
                         [--seconds N [--burst-s N]|--bytes N [--burst-bytes N]]",
            "Measures one raw point for 10 s behind 2 s of warm-up, on each named drive at the same time.
--seconds gives the whole length in place of those two, with no warm-up, and --burst-s the first of them
that no figure counts. --bytes gives sequential writes of --workload the objects' own bytes that each drive
takes, and --burst-bytes the first of all drives' bytes that no figure counts. Those run ahead as a job
of their own, and the rest starts at its end. Each queue takes whole MiB of the burst and of the rest and
runs the whole requests that they hold. Ahead of its condition the command refuses a burst or a rest that
gives a queue under the least region of the workload's requests, and one whose whole requests differ from
the bytes asked by over 1 percent. settled in the record sums the counted rates over the drives and is null where a drive
counted for under five seconds; length repeats what was asked, and the burst stands inside settled, so a record
whose settled is null holds no burst. A point whose drives counted for
unlike times, the shortest under nine tenths of the longest, is refused. A point whose --seconds cannot end
inside --limit-s is refused ahead of its condition, counted from --start-at-us where it is given, and so is one
whose --seconds less --burst-s leave under five seconds of count.
--start-at-us is an instant of CLOCK_MONOTONIC in microseconds ahead of which fio's load does not start; a
condition that the point makes begins at once. fio_start_us in the record is the clock's reading at fio's
start as a process, ahead of its first request, and null where fio did not start.
--depth is a queue's, 1 to 256, and --queues each drive's; the drives share LIST in equal parts. The
loads are random reads, sequential writes and a mix of 95 percent random reads and 5 percent
sequential writes. --size is a multiple of 4 KiB up to 1 MiB, and --workload takes the object sizes
of that workload file in its place.
--rate is each drive's requests a second, divided over its queues and rounded down for each job; the
offered_per_s of the record is what the jobs were told together and no reading: requests_per_s is
what completed, and the latency leaves out the time that a late request waited for its submit.
Rounding shifts the mix and the split at a low rate.
Pacing is linear. fio waits for the requests in flight ahead of each pause, so how many are in
flight follows from the rate and the drive, and the record holds fio's own depth levels. At a rate
each size of a workload runs as a job of its own with the whole --depth, so a queue's processor
serves one job of each size, and processor_percent is their sum. parts holds the rates and the
percentiles of each size, and the payload follows from what each size moved. Without a rate one job
draws the sizes, and size reads \"workload\".",
            "  sustained       as measure-raw sweep --help states it.
Without --condition the record reads as-found. measure-host share reads such a point under the condition
of the condition record that its series names beside it, and no ceiling and no share is read from the
point alone. A block that was never written can answer a read without the medium. A drive that was idle
can serve a burst above the rate it holds, and the 2 s of warm-up need not spend it.
"
        ),
        Word::Condition => usage!(
            "condition",
            " --drive PATH=SERIAL [--drive PATH=SERIAL ...]
                             --condition fresh|preconditioned|sustained --cpus LIST --limit-s N
                             --fio PATH --record FILE [--span BYTES] [--again]",
            "Makes a condition on each named drive at the same time and measures no load. --again
refreshes a fresh or preconditioned drive whose condition stands by one sequential write of the span, for
fresh behind a new discard, and takes no sustained. conditioned_us in the record is the end of the last step
in microseconds of CLOCK_MONOTONIC.",
            "  sustained       as measure-raw sweep --help states it.
"
        ),
    }
}

#[cfg(test)]
#[path = "asked_tests.rs"]
mod tests;
