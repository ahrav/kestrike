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
const SWEEP_FLAGS: usize = 12;
const SPDK_SETTLE: Duration = Duration::from_secs(180);
const SPDK_GRACE: Duration = Duration::from_secs(60);
const SPDK_ANSWER: Duration = Duration::from_secs(600);
const NO_IOMMU: &str = "--allow-no-iommu";
const FLAGS: [&str; 22] = [
    "--condition",
    "--cpus",
    "--limit-s",
    "--fio",
    "--record",
    "--span",
    "--workload",
    "--road",
    "--kind",
    "--plugin",
    "--bind",
    "--wc-manifest",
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
pub(super) struct Spdk {
    pub(super) alone: bool,
    pub(super) kind: String,
    pub(super) plugin: String,
    pub(super) bind: PathBuf,
    pub(super) manifest: PathBuf,
    pub(super) allow_no_iommu: bool,
    pub(super) settle: Duration,
    pub(super) grace: Duration,
    pub(super) answer: Duration,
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
    pub(super) spdk: Option<Spdk>,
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
    let (mut drives, mut rest) = (Vec::new(), Vec::new());
    let (mut again, mut allow_no_iommu) = (false, false);
    let mut words = args.iter();
    while let Some(flag) = words.next() {
        match flag.to_str() {
            Some("--again") if word == Word::Condition && !again => again = true,
            Some(NO_IOMMU) if !allow_no_iommu => allow_no_iommu = true,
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
    let absolute = |flag: &str| {
        let path = needed(flag)?;
        let stands = path.starts_with('/').then_some(path);
        stands.ok_or(format!("{flag} {path:?} is no absolute path"))
    };
    let spdk = match (of("--road").unwrap_or("kernel"), word) {
        ("kernel", _) => {
            let own = ["--kind", "--plugin", "--bind", "--wc-manifest"];
            let stated = own.into_iter().find(|flag| of(flag).is_some());
            if let Some(flag) = stated.or(allow_no_iommu.then_some(NO_IOMMU)) {
                return Err(format!("{name} takes no {flag} on the kernel's road"));
            }
            None
        }
        (road @ "spdk", _) | (road @ "both", Word::Sweep) => {
            let own = [
                "--start-at-us",
                "--seconds",
                "--burst-s",
                "--bytes",
                "--burst-bytes",
            ];
            if let Some(flag) = own.into_iter().find(|flag| of(flag).is_some()) {
                return Err(format!("{name} takes no {flag} on the road through SPDK"));
            }
            let kind = needed("--kind")?;
            if !["ebs", "nvme", "hdd"].contains(&kind) {
                return Err(format!("--kind {kind:?} is none of ebs, nvme and hdd"));
            }
            Some(Spdk {
                alone: road == "spdk",
                kind: kind.to_owned(),
                plugin: absolute("--plugin")?.to_owned(),
                bind: PathBuf::from(absolute("--bind")?),
                manifest: PathBuf::from(absolute("--wc-manifest")?),
                allow_no_iommu,
                settle: SPDK_SETTLE,
                grace: SPDK_GRACE,
                answer: SPDK_ANSWER,
            })
        }
        (other, _) => return Err(format!("{name} takes no --road {other:?}")),
    };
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
        spdk,
        point,
        again,
    })
}

/// A kexec resets no device, and it clears the mark of `boot_mark`: it empties `/run` and starts a kernel
/// under a new boot ID.
macro_rules! reboot {
    () => {
        "reboot the host ahead of the next bind, by a platform reset and no kexec"
    };
}
pub(super) const REBOOT: &str = reboot!();

macro_rules! roads {
    ($both:literal) => {
        concat!(
            "Roads:
  kernel  fio's libaio engine on the drive's block device; the road without --road
  spdk    SPDK's fio engine, the shared object that --plugin names, on SPDK's NVMe driver, the one
          that the cache uses. docs/agents/tools.md gives its build.
",
            $both,
            "On the road through SPDK the command makes each condition on the kernel's road first. It then lets go
of the drive and binds it with PROGRAM, which is kestrike-bind itself and no script and runs as root
alone, under --kind and the module manifest --wc-manifest. --plugin, --bind and --wc-manifest take
absolute paths. As kestrike-bind does, the command refuses a manifest that is not root's own, that its
group or others can write, that is a link or that is on a file system of another kind than the
kernel's own, and it does so ahead of the first write. --allow-no-iommu is handed on, and with it the
host may hold no hugepage outside its reserved pools. The bind has a new state directory below /run
for each drive.
A local disk is bound by its serial and a volume name made of it, an EBS volume by its ID. A local
disk whose serial holds a character outside ! to ~, an = or more than 20 characters is refused ahead
of the first write, since kestrike-bind takes no such serial.
The bind takes the place of the command's hold. Ahead of fio the command compares the bind's record
with the marked drive; it reads no counters and no identity around a rung. Behind the last rung it
releases the drive, waits up to 60 s for its block device, which can carry another name, and holds
and checks it again. A look that finds it changed ends that wait. Where it cannot, it exits 1: stands
reads bound where the state directory may still hold the bind, whatever driver the drive is on, or
unheld where no bind is on record any more.
fio is not killed on this road, since a killed process on a host with no IOMMU leaves the drive able
to write to memory that it no longer owns. No fio starts where --limit-s leaves it less than its 12 s.
At the run's own bound, at --limit-s and at a signal fio gets one SIGINT and 60 s. If it still runs,
the command leaves the drives bound, records the process as overstayed_fio and exits 1:
", reboot!(), ".
It does the same where a signal ended fio, and fio_killed_by holds that signal. An fio that exits by
itself can leave the drive's queues open too. Where its standard error says that a job failed to
start, that the drive confirmed no shutdown, that a drive is still attached or that a controller reads
enabled or ready behind a failed initialization, or where it does not read or its last line was cut,
the drives stay bound in the same way and fio_unstopped holds the first such line, or its first 512
characters. No such line is no proof that a drive stopped.
Behind each of these three ends the command writes a mark, the file cell-unstopped with the boot's ID,
into the state directory of each drive. While a mark of the running boot stands there, or one that does
not read, each later command refuses this road ahead of its first write and names the mark, and
kestrike-bind refuses that directory. The reboot clears it. A kexec clears it too, and it resets no
device. Where a mark is not written, mark_unwritten and refusal hold the cause, and a later command
does not know of that end.
FILE of --plugin is refused where it does not hold the version text of the SPDK that the repository
pins, since those lines are that version's. It is refused too where it does not hold the line that
the repository's patches of SPDK print for a controller kept behind a failed initialization: such a
plugin was built without the patches.
A bind or a release has 600 s. One that runs on is left alone: stands reads unknown, running_bind
holds its process ID, and the command exits 1. These waits can end behind --limit-s. A stop that
arrives during the last release ends the command with exit 1 and keeps the finished rungs. A SIGKILL
of the command writes no mark and can leave the drive bound with fio or kestrike-bind at work, and
docs/agents/tools.md says when a release is safe.
udev keeps an event for each writer that closed the drive while the command held its lock, and opens
the drive for about 90 ms for each once the lock is gone. So where kestrike-bind reads the drive as
in use, the command asks again every 200 ms, for 180 s and no longer than --limit-s, and bind_asks
counts the asks. Behind many write climbs that takes a minute or more.
kestrike-bind refuses a drive by its kind or by more than one namespace on its controller, and
refused holds its reason. A bind that stays in use or fails in another way ends the command with
exit 1 and is no answer on the drive. So does one that fails on the host's IOMMU posture or the
drive's IOMMU group, which kestrike-bind also names where it cannot read them, and one on a host
that keeps starting processes.
SPDK's driver gives a queue 256 entries, or the drive's count where that is fewer, and keeps a quarter
free. A request above the drive's largest transfer takes several entries, and what finds none waits in
that driver, so device_in_flight and device_commands are null. That wait is in the latency. A split request also takes one
of a queue's 512 request objects for each part and one more. One that finds too few goes back to fio,
whose clock starts again, so the latency leaves that wait out and the queue holds fewer in flight than
its depth says: with parts of 128 KiB from depth 57 on for 1 MiB. A drive takes as many queues as the
kernel holds for it. The record holds both counts, and queue_ids names the queues of each rung.
processor_percent is the time of a loop that polls, whatever its requests need. fio 3.32 states no
start of a job, so the start and the stop of SPDK count as time in which the queues need not have run
together: a rung of several queues is refused where fio took more than 17 s, 5 s above its 12 s.
Each run asks for free 2 MiB pages: its queues times depth times largest request over every drive, and
512 MiB more. Its buffers come from those pages, so the bound of half the available memory holds the
kernel's runs alone, those of the condition among them.
SPDK's engine starts on processor 0, and the command refuses, ahead of its first write, a start in
which it may not run on that processor. The command reserves 1,048,577 bytes for the standard error
of fio and of each kestrike-bind ahead of their start. It refuses a soft limit on a file's size
below that figure ahead of its first write.
"
        )
    };
}

macro_rules! usage {
    ($word:literal, $lines:literal, $about:literal, $after:expr) => {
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
queue/zoned reads another word than none, one whose queue/iostats is not 1, and one that the command
holds by a further descriptor, as where its caller left the drive open to it. The count of
controllers and namespaces holds at that moment and behind each run of fio: a namespace that has
several paths is outside what the command serves.
The command opens the drive once, holds it with O_EXCL and a flock, and on the kernel's road, which
makes each condition too, hands fio that open drive, so a path that moves meanwhile leads fio to no
other. O_EXCL refuses a drive that is mounted or that another program opened with O_EXCL. It does not
refuse a program that opens the drive without it, such as an fio started by hand. On that road the
command therefore compares the kernel's counters of the drive with what its own fio moved, for each
run and between two runs, and refuses a drive that moved more or less, that was flushed or that has requests in flight behind fio. fio's own
count covers its reads and writes of every disk, so foreign reads up to that many can pass, and
foreign writes during a load that writes. No counter holds an NVMe command that a program hands to
the drive past the kernel's queue. The flock keeps udev from reading the drive behind each run. It
lies on the node that --drive named, so a program that takes its lock on another node of the same
drive does not see it.
Behind each run on that road the command reads the drive's identity and length again.
A drive bound to a user-space driver has no path and is refused as absent.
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
                 its runs of fio. The command refuses another time namespace than the host's, whose
                 clock would give the record other instants than those of the commands beside it.
                 The making of the record, its first sync and its write stand outside the N
                 seconds, and so do the reads of the drive's facts and the wait for a killed fio
                 to end: a drive that stops answering holds that wait for as long as the kernel's own
                 timeouts take
  --fio PATH     fio 3.32 with its libaio engine, an absolute path to fio itself and to no script or
                 launcher: a stop ends the one process that the command started. The command asks it
                 for its release ahead of the first write. It holds that program open, so a name
                 that another program takes meanwhile starts no other. A rewrite of that file in
                 place is not covered.
  --record FILE  a new file, made ahead of the first write and written whole at the end, in a
                 directory that the command may read, write and search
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
            "On the kernel's road each run of fio has its own seconds and 30 more, then a kill and no second
try. A run that writes the drive or the span once is bounded by --limit-s alone. Behind a kill the
command waits until fio has ended, however long that takes. SIGINT, SIGTERM, SIGHUP, the limit and a
refused run end fio, and the command writes its record with exit 1 and the cause as refusal. A
signal that was ignored when the command started stays ignored, as SIGHUP is under nohup. The steps
of the condition hold no refused or cut step, which can have changed the drive all the same; a step
of overwrites that was cut holds its finished runs. A line of another form leaves no record, and no
more does a refusal ahead of the record's making: of the drive, the shape, fio's file or the
record's place. A later refusal, as of fio's release, leaves a record with exit 1. A SIGKILL of the
command leaves fio to its own end. fio inherits the command's exclusive open of each drive and its
lock, so a fio that is left so keeps the drive held to its own end: a mount and a second command
are refused until then. On the kernel's road the outcome is decided once behind the last run of fio:
a stop up to there leaves the finished point or climbs in a record of exit 1, and a later one
changes neither the record nor the exit. An empty record is that of a command that was killed or
could not write it.
The command refuses a shape for which fio's data buffers would take more than half of the memory
that is available. That is an estimate of the buffers and no promise against an end by the kernel.
It refuses one too for which the kernel has too few events of asynchronous I/O left, which each run
on the kernel's road takes, a point of more jobs than fio runs, and one whose descriptors pass the
limit of open files that fio inherits: each job opens its drive once, fio inherits its three
standard streams, its program and three descriptors of each drive, and the command counts 32 more
for what fio opens by itself. The jobs and the three descriptors are those of the kernel's road; a
point through SPDK is held to the same sum, though its fio takes none of them. A higher ulimit -n
helps there.
The record names each processor with the device queue that the kernel gives it, queue_entries, which
are the entries of one device queue, and the most bytes that one device command carries. A drive
that gives a processor several queues, as for reads and writes apart or for polling, is refused.
On the kernel's road N queues run on the first N processors of the list. Behind each run of fio on
that road the command reads again the map, the processors online and its own list of processors,
and refuses a run behind which a processor has another queue or one of the two lists differs; a map
that changes and returns between two of these reads is not seen. device_commands is the commands
that the device queues of the rung hold together, one fewer than its entries for each.
device_in_flight is a bound worked out from these and no reading: at most so many of
asked_in_flight are whole at the device, since each request takes as many commands as the smallest
size asked needs. It counts whole requests: commands of further requests can be at the device too, up
to device_commands in all, and it can be 0 while requests work, where each takes more commands than a
queue holds. A command that finds no entry waits in the kernel, which merges neighbouring writes into one. load_ahead_s
is 12 s for each rung of the same climb right ahead of this one that asked for as much in flight or
more, back to the first that asked for less, and this one's warm-up; a point has its warm-up alone.
A rung or a point is taken where each queue ran its 10 s and all ran at least half of them together.
fio states a run in whole milliseconds, so a reading of 9,999 ms is taken as the 10 s. What all
queues ran together is counted as twice the shortest queue's run less the time that the command saw
behind the warm-up, and a run where that is under 5 s is refused. A rung or a point is refused too where
a drive's shortest queue ran under nine tenths of its longest, since its rates count over the longest.
requests and ran_ms hold the requests that completed behind the warm-up and the milliseconds of the
longest queue, and the rates are their quotient. The rates of the rung itself count its reads and
writes together over the longest queue of either. processor_percent is one queue's mean share of its
processor in user and system time as fio states it. 105 is a bound that the command asks of fio's
figure, and the record states the figure. The latency figures are
fio's lat_ns, from ahead of a request's submit to its completion; a percentile of about 17 s or
more, fio's last bin, reads null. A write is direct; the record holds the drive's write-cache
report, and the command flushes nothing.
Exit 0 behind a whole record, 1 for a refusal or a sweep that holds no ceiling for a load and size, 2
for a command line of another form."
        )
    };
}

pub(super) fn usage(word: Word) -> &'static str {
    match word {
        Word::Sweep => usage!(
            "sweep",
            " --drive PATH=SERIAL --condition fresh|preconditioned|sustained
                         --cpus LIST --limit-s N --fio PATH --record FILE [--span BYTES]
                         [--workload FILE] [--road kernel]
                         [--road spdk|both --kind ebs|nvme|hdd --plugin FILE --bind PROGRAM
                         --wc-manifest FILE [--allow-no-iommu]]",
            "Drives one raw disk to the plateau of each load and size, and records each plateau with the drive's
condition and what bound it. The loads are random reads, sequential writes and a mix of 95 percent
random reads and 5 percent sequential writes. The sizes are the powers of two from 4 KiB to 1 MiB.
With --workload each load has one climb more, of size \"workload\": requests of that workload file's
object sizes, rounded and split as measure-raw's standing job file has them. Its rungs give payload
bytes a second beside the drive's, an estimate by the mix asked. fio draws a size again where it
does not fit ahead of the end of a queue's part, so a part too short to keep such draws near 1 in
100 is refused.",
            concat!(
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
                  the first start ends the command with exit 1. The overwrites run 1,800 s at the
                  least for a condition, and for a point with its own 12 s or its --seconds behind
                  them, 2,550 s for a sweep on one road and 3,300 s on both: a sweep overwrites
                  again for five runs ahead of each road's climbs of each of its two loads that
                  write. A --limit-s under that is refused
                  ahead of the first write, and so is a command that has fewer seconds left once it
                  holds its drives' locks.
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
At the greatest depth, which is 256 and can be less through SPDK, the climb tries half of it on as
many queues and goes on from it where it holds the rate, else on twice the queues. It ends as
unsettled where the repeat stands 2 percent or more above that rung too. Behind a repeat at the
greatest depth the step to half of it on as many queues runs once for each count of queues: a climb
that comes back to the greatest depth on the same count goes on at twice the queues.
Some drives serve even and odd device queues from two halves. On the kernel's road the processor
picks the queue, and through SPDK queue_ids names those of each rung.
Where the doubled count's processors stand on queues of one parity, or on no queue more than ahead
of it, the count is doubled again ahead of the climb's end: until they stand on both parities and on
a queue more than the doubling ahead and read flat. Two flat doublings one after the other end the
climb too, once a further queue of the list was tried or where no doubled count stands on one, but
not where the whole list stands on both parities and on a queue more than the second of them. A
doubling of the queues is flat where it reads under 2 percent above the doubling ahead of it, and
the first under 2 percent above its rung. A list whose queues all have one parity can leave a
further queue untried, and it can still read drive at the rate of one half, so name processors on
queues of both.
bound is drive for a climb that ended so: more depth and more queues raised nothing. A limit that
the host sets on the drive, as a cgroup's io.max does, reads the same. bound is unsettled, with no
ceiling, where ran_out names what stood in the way: processors, depth, processors and depth, or
repeats, where the third repeat still moved. Through SPDK it can also read queues, or queues and
depth, for the drive's own count of queues, and memory, for which pages holds the needed and the free
2 MiB pages. A sweep on one road with an unsettled climb runs to its end and exits 1. bound is cut
where the command ended. A count of processors that is no power of two leaves the rest unused.
least_in_flight is the least depth times queues within 2 percent of the ceiling, or of the best rung
where there is none. A rung that read as much ahead of the ceiling's repeat can have read a burst, so
it runs once more behind that repeat, the fewest in flight first, until one reads within 2 percent of
the ceiling. A leaner rung that then reads 2 percent or more above the ceiling stays in the record as
it was read, and the ceiling does not move: it is a reason to sweep again.
",
                roads!(
                    "  both    the kernel's climbs of a load, then those through SPDK. A condition, preconditioned
          too, is made again ahead of each road's climbs of a load that writes. ceilings names the
          better road of each load and size: the higher plateau, and within 2 percent of each other the
          one of the lower p99 at the rung that gives its plateau, or the settled one; of one p99 the
          higher rate. That p99 counts the rung's reads and writes together. A p99 that reads null
          stands above each that reads a figure. An unsettled climb that is higher by more, two
          unsettled climbs, a road that ran no rung and a climb for which the 2 MiB pages ran short
          leave the load without a ceiling, and the sweep exits 1. Else it exits 0, beside an unsettled climb too. A road whose climb of a
          load and size the command's end kept from its start reads cut, with no rate and no p99.
          Where PROGRAM refuses the drive, bound reads none for this road, with no rate and no p99,
          refused holds the reason, and the kernel's plateau stands; preconditioned is then made no
          further time. Each climb on the kernel's road holds the processor_queues of its own rungs.
"
                ),
                "A climb through SPDK ends its depth at the greatest doubling within three quarters of a queue's
entries, and its queues at the drive's count, which ran_out names queues. It goes on from half of
that depth, so a sweep refuses a drive whose queues hold fewer than 3 entries ahead of any act.
Where the pages run short a climb is unsettled, ran_out reads memory, and pages holds both counts. Its
rate is a lower bound of this road, so its load and size has no ceiling, on both roads too, and refusal
holds the most pages that a rung asked for and those that were free.
A sweep whose first rung, 4 KiB on one queue of depth 1, finds too few pages is refused ahead of its
condition. The pages are read again ahead of the condition of each load on this road: where they do
not hold that rung, the load's climbs on this road read unsettled on memory and its condition is not
made for them. Each rung attaches the drive anew, so load_ahead_s counts a load with pauses.
"
            )
        ),
        Word::Point => usage!(
            "point",
            " --drive PATH=SERIAL [--drive PATH=SERIAL ...]
                         --load random-read|sequential-write|mixed-95-5
                         --size BYTES|--workload FILE --depth N --queues N [--rate N]
                         [--condition fresh|preconditioned|sustained] --cpus LIST --limit-s N
                         --fio PATH --record FILE [--span BYTES] [--start-at-us N]
                         [--seconds N [--burst-s N]|--bytes N [--burst-bytes N]] [--road kernel]
                         [--road spdk --kind ebs|nvme|hdd --plugin FILE --bind PROGRAM
                         --wc-manifest FILE [--allow-no-iommu]]",
            "Measures one raw point for 10 s behind 2 s of warm-up, on each named drive at the same time.
--seconds gives the whole length in place of those two, with no warm-up, and --burst-s the first of them
that no figure counts. --bytes gives sequential writes of --workload the objects' own bytes that each drive
takes, and --burst-bytes the first of all drives' bytes that no figure counts. Those run ahead as a job
of their own, and the rest starts at its end. Each queue takes whole MiB of the burst and of the rest and
runs the whole requests that they hold. Ahead of its condition the command refuses a burst or a rest that
gives a queue under the least region of the workload's requests, and one whose whole requests differ by
over 1 percent from the bytes that its objects move on the drive, each rounded up to a request size.
settled in the record sums the counted rates over the drives and is null where a drive
counted for under five seconds; length repeats what was asked, and the burst stands inside settled, so a record
whose settled is null holds no burst. A point whose drives counted for
unlike times, the shortest under nine tenths of the longest, is refused on each road; a drive's time
is the longest of its sizes and sides, over which its rates are counted. A point whose --seconds cannot end
inside --limit-s is refused ahead of its condition, counted from --start-at-us where it is given, and so is one
whose --seconds less --burst-s leave under five seconds of count.
--start-at-us is an instant of CLOCK_MONOTONIC in microseconds ahead of which fio's load does not start; a
condition that the point makes begins at once. fio_start_us in the record is the clock's reading at fio's
start as a process, ahead of its first request, and null where fio did not start and on the road through
SPDK, which takes none of --start-at-us, --seconds and --bytes.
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
command's. At a rate each size of a workload runs as a job of its own with the whole --depth, so on
the kernel's road a queue's processor serves one job of each size, and processor_percent is their
sum. Through SPDK each job of a size polls, so it takes --queues processors of its own, and
processor_percent is their mean. parts holds the rates and the percentiles of each size, and the
payload follows from what each size moved. Each such job takes its queue's part in whole requests
of its size, and region_bytes is the least of these regions. Without a rate one job draws the
sizes, size reads \"workload\", and no figure stands by size.",
            concat!(
                "  sustained       as measure-raw sweep --help states it.
Without --condition the record reads as-found. measure-host share reads such a point under the condition
of the condition record that its series names beside it, and no ceiling and no share is read from the
point alone. A block that was never written can answer a read without the medium. A drive that was idle
can serve a burst above the rate it holds, and the 2 s of warm-up need not spend it.
",
                roads!("")
            )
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
