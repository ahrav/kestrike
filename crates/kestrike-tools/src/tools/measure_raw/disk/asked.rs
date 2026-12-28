//! `read` parses arguments after `point` or `condition` into an `Asked`. It rejects flags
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
const FLAGS: [&str; 10] = [
    "--condition",
    "--cpus",
    "--limit-s",
    "--fio",
    "--record",
    "--span",
    "--load",
    "--size",
    "--depth",
    "--queues",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in super::super) enum Word {
    Point,
    Condition,
}

impl Word {
    pub(in super::super) const ALL: [Word; 2] = [Word::Point, Word::Condition];

    pub(in super::super) fn name(self) -> &'static str {
        match self {
            Word::Point => "point",
            Word::Condition => "condition",
        }
    }

    fn flags(self) -> &'static [&'static str] {
        match self {
            Word::Point => &FLAGS,
            Word::Condition => &FLAGS[..6],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Condition {
    AsFound,
    Fresh,
    Preconditioned,
}

impl Condition {
    const MADE: [Condition; 2] = [Condition::Fresh, Condition::Preconditioned];

    pub(super) fn name(self) -> &'static str {
        match self {
            Condition::AsFound => "as-found",
            Condition::Fresh => "fresh",
            Condition::Preconditioned => "preconditioned",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Point {
    pub(super) load: Load,
    pub(super) size: u64,
    pub(super) depth: u64,
    pub(super) queues: u64,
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
    if drives.is_empty() {
        return Err(format!("{name} takes one --drive or more"));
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
            .ok_or("--condition is fresh or preconditioned")?,
    };
    let list = needed("--cpus")?;
    let point = match word {
        Word::Condition => None,
        Word::Point => {
            let load = needed("--load")?;
            let known = Load::CLIMBED.into_iter().find(|known| known.name() == load);
            let load = known.ok_or_else(|| format!("--load {load:?} is no load"))?;
            Some(Point {
                load,
                size: sized("--size", SIZE_LEAST, MIB)?.ok_or("point needs --size")?,
                depth: counted("--depth", DEPTH_MAX)?,
                queues: counted("--queues", u64::from(CPUS_MAX))?,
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
  --span BYTES   the part of the drive that the loads use, from its start, a multiple of 1 MiB and 1
                 MiB or more for each queue; without it the whole drive but a last part under 1 MiB.
                 Each queue takes an equal part of it in whole requests, region_bytes, and what is
                 left over is not used
  --cpus LIST    processors, as 0-3,8; each queue is one fio job on a processor of its own. Several
                 drives take equal parts of LIST in the order of --drive. N queues run on the first
                 N of a part and a step of a condition on its first; the rest stays unused. fio
                 takes a processor whose number is below the count of those online and below 1024
  --limit-s N    seconds of CLOCK_MONOTONIC from the command's start, 1 to 604800, for its waits and
                 its runs of fio. The write of the record stands outside them, and so does the
                 wait for a killed fio to end: a drive that stops answering holds that wait for as
                 long as the kernel's own timeouts take
  --fio PATH     fio 3.32 with its libaio engine, an absolute path to fio itself and to no script or
                 launcher: a stop ends the one process that the command started. The command asks it
                 for its release ahead of the first write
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
hold no refused or cut step, which can have changed the drive all the same. A line of another form,
a refusal of the drive or the shape and a record that cannot be made leave no record. A SIGKILL of
the command leaves fio to its own end. The outcome is decided once behind the last run of fio: a
stop up to there leaves the finished point in a record of exit 1, and a later one changes neither
the record nor the exit. An empty record is that of a command that was killed or could not write
it.
A point is taken where each queue ran its 10 s and all ran at least half of them together. requests
and ran_ms hold the requests that completed behind the warm-up and the milliseconds of the longest
queue, and the rates are their quotient. processor_percent is one queue's mean share of its
processor in user and system time, which fio's rounding can carry to 105. The record states the
entries of a device queue; the device holds at most one request fewer, and the rest wait in the
kernel. The latency figures are fio's lat_ns, from ahead of a request's submit to its completion; a
percentile of about 17 s or more, fio's last bin, reads null. A write is direct; the record holds
the drive's write-cache report, and the command flushes nothing.
Exit 0 behind a whole record, 1 for a refusal, 2 for a command line of another form."
        )
    };
}

pub(super) fn usage(word: Word) -> &'static str {
    match word {
        Word::Point => usage!(
            "point",
            " --drive PATH=SERIAL [--drive PATH=SERIAL ...]
                         --load random-read|sequential-write|mixed-95-5
                         --size BYTES --depth N --queues N [--condition fresh|preconditioned]
                         --cpus LIST --limit-s N --fio PATH --record FILE [--span BYTES]",
            "Measures one raw point for 10 s behind 2 s of warm-up, on each named drive at the same time.
--depth is a queue's, 1 to 256, and --queues each drive's; the drives share LIST in equal parts.
The loads are random reads, sequential writes and a mix of 95 percent random reads and 5 percent
sequential writes. --size is a multiple of 4 KiB up to 1 MiB.",
            "Without --condition the record reads as-found, which is no condition for a ceiling or a share. A
block that was never written can answer a read without the medium. A drive that was idle can serve a
burst above the rate it holds, and the 2 s of warm-up need not spend it.
"
        ),
        Word::Condition => usage!(
            "condition",
            " --drive PATH=SERIAL [--drive PATH=SERIAL ...]
                             --condition fresh|preconditioned --cpus LIST --limit-s N --fio PATH
                             --record FILE [--span BYTES]",
            "Makes a condition on each named drive at the same time and measures no load.",
            ""
        ),
    }
}

#[cfg(test)]
#[path = "asked_tests.rs"]
mod tests;
