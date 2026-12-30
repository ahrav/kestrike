//! Attributing the child-sector increase to fio requires fio to be the only child the process reaps
//! during the `Command::ran` measurement.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;
use std::process::{Output, Stdio};
use std::time::{Duration, Instant};

use super::super::NAME;
use super::super::bounded::{unfinished, within};
use super::super::image::IMAGE_MAX_BYTES;
use super::super::run::{RELEASE, helped, said};
use super::asked::{self, Asked, Condition, Length, MIB, Point, SIZE_LEAST, Word, processors};
use super::boot_mark;
use super::climb::{Bound, ClimbLimits, Reached, better, climbed, doubled, reaches, rises};
use super::drive::{Counts, Drive, Host, inherited};
use super::rung::{Behind, Block, Group, Job, Load, ROUNDING_MS, Side, groups, moved, summed};
use super::settle::{Limits, OVERWRITE_S, Overwrite, WINDOW_RUNS, overwritten};
use super::spdk::{Seats, Stop};
use super::split::Split;
use crate::measure::input;
use crate::measure::sha256;
use crate::measure::tape::quoted;
use crate::process::{self, INTERRUPT, Interrupted};
use crate::tools::measure_host::host_timed;
use crate::tools::measure_judge;

const SECTOR_BYTES: u64 = 512;
const WORKLOAD_MAX_BYTES: u64 = 1 << 20;
/// The limit is 511 segments of 8 jobs each.
const FIO_JOBS_MAX: u64 = 4_088;
const FILES_BESIDE: u64 = 32;
const STREAMS_AND_PROGRAM: u64 = 3 + 1;
const SLACK: Duration = Duration::from_secs(30);
const RELEASE_WITHIN: Duration = Duration::from_secs(10);
const RUNG_S: (u64, u64) = (2, 10);
const COUNTED_LEAST_MS: u64 = 5_000;
const ROUNDED_WITHIN: f64 = 0.01;
const TOGETHER: u64 = 9;
const LOOK: Duration = Duration::from_millis(50);
const LOAD_AHEAD_OF_REPEAT_S: u64 = 30;
const _: () = assert!(3 * (RUNG_S.0 + RUNG_S.1) >= LOAD_AHEAD_OF_REPEAT_S);
const PASS: (u64, u64) = (131_072, 32);
const FIO_MAX_CPUS: usize = 1024;
const OVERWRITE_QUEUES: u64 = 4;
const OVERWRITE_DEPTH: u64 = 32;
const FIRST_RUNG: Point = Point {
    load: Load::CLIMBED[0],
    size: Some(SIZE_LEAST),
    depth: 1,
    queues: 1,
    rate: None,
    length: None,
    start_at_us: None,
};
/// `measure_judge::launch` starts fio through `env`, which exits with 126 or 127 where it cannot
/// run the program.
const UNSTARTED: [i32; 2] = [126, 127];
const GONE: &str = "fio was killed or had ended";

struct Part {
    block: Block,
    rates: Option<[u64; 3]>,
}

#[derive(Clone, Copy)]
enum Step {
    Discard,
    Fill,
    Pass,
}

struct Command<'c> {
    host: &'c Host,
    asked: &'c Asked,
    drives: Vec<Drive>,
    queues: Vec<Option<Vec<u64>>>,
    placed: [Vec<u32>; 2],
    split: Option<Split>,
    seats: Option<Seats<'c>>,
    unit: u64,
    end: Instant,
    behind: Cell<Option<Vec<Counts>>>,
    cutoff: Cell<Option<Instant>>,
    spawned_us: Cell<Option<u64>>,
    fio: String,
    _fio: File,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Road {
    Kernel,
    Spdk,
}

impl Road {
    fn name(self) -> &'static str {
        match self {
            Road::Kernel => "kernel",
            Road::Spdk => "spdk",
        }
    }
}

#[derive(Default)]
struct Log {
    steps: Vec<String>,
    climbs: Vec<Climb>,
    rungs: Vec<Rung>,
    fio_start_us: Option<u64>,
    conditioned_us: Option<u64>,
}

struct Rung {
    shape: (u64, u64),
    requests_per_s: u64,
    bytes_per_s: u64,
    payload_bytes_per_s: Option<u64>,
    ran_ms: u64,
    rates_over_ms: u64,
    p99_ns: Option<u64>,
    queue_ids: Vec<u64>,
    rates: String,
    text: String,
}

/// `ceiling` and `least` are indexes into the climb's `rungs`.
#[derive(Clone, Copy)]
struct Held {
    ceiling: usize,
    least: usize,
}

struct Climb {
    road: Road,
    load: Load,
    size: Option<u64>,
    bound: Bound,
    held: Option<Held>,
    pages: Option<[u64; 2]>,
    processor_queues: Option<String>,
    rungs: Vec<Rung>,
}

struct Setting {
    road: Road,
    load_ahead_s: u64,
    offered_per_s: u64,
    device_in_flight: Option<u64>,
    device_commands: Option<u64>,
    region_bytes: u64,
}

fn list(items: impl IntoIterator<Item = String>) -> String {
    format!("[{}]", items.into_iter().collect::<Vec<_>>().join(", "))
}

pub(super) fn stated<T: ToString>(value: Option<T>) -> String {
    value.map_or_else(|| "null".to_owned(), |value| value.to_string())
}

fn sized(size: Option<u64>) -> String {
    size.map_or_else(|| quoted("workload"), |size| size.to_string())
}

fn runs(jobs: u64) -> Result<(), String> {
    match jobs > FIO_JOBS_MAX {
        true => Err(format!(
            "the point takes {jobs} jobs, and fio runs {FIO_JOBS_MAX} at most"
        )),
        false => Ok(()),
    }
}

/// `timed` returns the seconds of a point's warm-up and of its count, which a point of bytes has not.
fn timed(point: Point) -> (u64, u64) {
    match point.length {
        Some(Length::Seconds { all, burst }) => (burst, all - burst),
        Some(Length::Bytes { .. }) => (0, 0),
        None => RUNG_S,
    }
}

/// `least_s` returns the least seconds of a command under `sustained` and the acts that take them.
fn least_s(host: &Host, word: Word, asked: &Asked) -> Option<(u64, &'static str)> {
    let again = Load::CLIMBED.iter().filter(|load| **load != Load::Read);
    let roads = match &asked.spdk {
        Some(spdk) if !spdk.alone => 2,
        _ => 1,
    };
    let runs = match word {
        Word::Sweep => host.overwrites.runs_least + roads * again.count() * WINDOW_RUNS,
        Word::Point | Word::Condition => host.overwrites.runs_least,
    };
    let least = (runs as u64).saturating_mul(OVERWRITE_S);
    let least = match asked.point.map(timed) {
        None => (least, "the overwrites of sustained"),
        Some((warm, counted)) => (
            least.saturating_add(warm + counted),
            "the overwrites of sustained and the point",
        ),
    };
    (asked.condition == Condition::Sustained).then_some(least)
}

fn paced(point: Point, share: u64) -> Result<Option<[u64; 3]>, String> {
    let Some(rate) = point.rate else {
        return Ok(None);
    };
    let each = point.load.percents().map(|percent| {
        let parts = rate * share * percent;
        (parts > 0).then(|| parts / (10_000 * point.queues))
    });
    match each.contains(&Some(0)) {
        true => Err(format!(
            "--rate {rate} gives a queue under one request a second"
        )),
        false => Ok(Some(each.map(Option::unwrap_or_default))),
    }
}

pub(in crate::tools) fn offered(
    workload: &[u8],
    load: &str,
    (rate, queues): (u64, u64),
) -> Result<u64, String> {
    let known = Load::CLIMBED.into_iter().find(|known| known.name() == load);
    let point = Point {
        load: known.ok_or_else(|| format!("--load {load:?} is no load"))?,
        size: None,
        depth: 1,
        queues,
        rate: Some(rate),
        length: None,
        start_at_us: None,
    };
    let split = Split::of(workload)?;
    let each = split.shares.iter().map(|(_, share)| paced(point, *share));
    let each = each.collect::<Result<Vec<_>, _>>()?;
    Ok(each.into_iter().flatten().flatten().sum::<u64>() * queues)
}

fn placed(host: &Host) -> Result<[Vec<u32>; 2], String> {
    let status = host.line("proc/self/status")?;
    let allowed = status
        .lines()
        .find_map(|line| line.strip_prefix("Cpus_allowed_list:"));
    let allowed = allowed.and_then(|list| processors(list.trim()));
    let allowed = allowed.ok_or("the command's own processors do not read")?;
    let online = processors(&host.line("sys/devices/system/cpu/online")?);
    Ok([allowed, online.ok_or("the processors online do not read")?])
}

fn joined<T>(first: Result<T, String>, second: Result<(), String>) -> Result<T, String> {
    match (first, second) {
        (Err(first), Err(second)) => Err(format!("{first}; {second}")),
        (first, second) => second.and(first),
    }
}

fn road_text(road: Road, bound: &str, reached: Option<Reached>) -> String {
    format!(
        "{{\"road\": {}, \"bound\": {}, \"bytes_per_s\": {}, \"p99_ns\": {}}}",
        quoted(road.name()),
        quoted(bound),
        stated(reached.map(|reached| reached.bytes_per_s)),
        stated(reached.and_then(|reached| reached.p99_ns))
    )
}

fn reached(asked: &Asked) -> String {
    format!("the command reached its {} s", asked.limit.as_secs())
}

fn going(asked: &Asked, end: Instant) -> Result<(), String> {
    if let Some(signal) = INTERRUPT.recorded() {
        return Err(format!("signal {signal} arrived"));
    }
    match end.saturating_duration_since(Instant::now()).is_zero() {
        true => Err(reached(asked)),
        false => Ok(()),
    }
}

pub(super) fn own_s(jobs: &[Job]) -> Option<Duration> {
    let timed = jobs.iter().find_map(|job| job.timed);
    timed.map(|(warm, seconds)| Duration::from_secs(warm + seconds))
}

fn allowed(asked: &Asked, end: Instant, jobs: &[Job]) -> Result<(Duration, String), String> {
    going(asked, end)?;
    let left = end.saturating_duration_since(Instant::now());
    if let Some(own) = own_s(jobs).filter(|own| left < *own) {
        return Err(format!(
            "the command's {} s leave no run of fio its {} s",
            asked.limit.as_secs(),
            own.as_secs()
        ));
    }
    let own = own_s(jobs).map(|own| own + SLACK);
    Ok(match own.filter(|own| *own < left) {
        Some(own) => (own, format!("a run of fio reached its {} s", own.as_secs())),
        None => (left, reached(asked)),
    })
}

pub(in crate::tools) fn divided(
    workload: &[u8],
    queues: u64,
    (all, burst): (u64, u64),
    (drives, span): (u64, u64),
) -> Result<(), String> {
    let point = Point {
        load: Load::Write,
        size: None,
        depth: 1,
        queues,
        rate: None,
        length: Some(Length::Bytes { all, burst }),
        start_at_us: None,
    };
    let split = Split::of(workload)?;
    let parts = parts(point, Some(&split))?;
    strides(&split, &parts, (queues, all, burst), (drives, span)).map(drop)
}

fn parts(point: Point, split: Option<&Split>) -> Result<Vec<Part>, String> {
    let blocks = match (point.size, split) {
        (Some(size), _) => vec![(Block::One(size), 100)],
        (None, Some(split)) if point.rate.is_some() || split.shares.len() == 1 => {
            let shares = split.shares.iter();
            shares
                .map(|&(size, share)| (Block::One(size), share))
                .collect()
        }
        (None, Some(split)) => {
            let (options, sizes) = (split.blocks.clone(), (split.smallest(), split.largest()));
            vec![(Block::Drawn { options, sizes }, 100)]
        }
        (None, None) => return Err("a point has no size and no workload".to_owned()),
    };
    let parts = blocks.into_iter().map(|(block, share)| {
        let rates = paced(point, share)?;
        Ok(Part { block, rates })
    });
    parts.collect()
}

/// `strides` returns the bytes of one queue's burst and of its burst and count together.
fn strides(
    split: &Split,
    parts: &[Part],
    (queues, all, burst): (u64, u64, u64),
    (drives, least): (u64, u64),
) -> Result<(u64, u64), String> {
    let each = burst.div_ceil(drives);
    let asked = [split.moved(each), split.moved(all)];
    let [ahead, stride] = asked.map(|moved| moved.div_ceil(queues * MIB).saturating_mul(MIB));
    if ahead >= stride || stride.saturating_mul(queues) > least {
        return Err(format!(
            "--bytes {all} and --burst-bytes {burst} give a queue {ahead} of {stride} bytes \
             ahead of the count, in a span of {least}"
        ));
    }
    let room = split.region(parts.iter().any(|part| part.block.one().is_none()));
    let runs = |region: u64| {
        let queue = parts.first().map(|part| part.block.length(region));
        queue.map_or(0, |queue| queue.saturating_mul(queues))
    };
    let counted = asked[1].saturating_sub(asked[0]);
    let held = [
        ("burst", ahead, asked[0]),
        ("count", stride - ahead, counted),
    ];
    for (name, region, asked) in held.into_iter().filter(|part| part.1 > 0) {
        let of = format!("--bytes {all} and --burst-bytes {burst} give");
        if region < room {
            return Err(format!(
                "{of} a queue {region} bytes of the {name}, and its requests take {room} or \
                 more"
            ));
        }
        let runs = runs(region);
        if runs.abs_diff(asked) as f64 > asked as f64 * ROUNDED_WITHIN {
            return Err(format!(
                "{of} a drive {runs} bytes of the {name} in whole requests on its queues, \
                 where its objects move {asked}: they differ by over 1 percent"
            ));
        }
    }
    Ok((ahead, stride))
}

impl Command<'_> {
    fn span(&self, drive: &Drive) -> u64 {
        self.asked
            .span
            .unwrap_or(drive.bytes / self.unit * self.unit)
    }

    fn cpus(&self, at: usize) -> &[u32] {
        let each = self.asked.cpus.len() / self.drives.len();
        &self.asked.cpus[at * each..(at + 1) * each]
    }

    fn overwriting(&self) -> u64 {
        OVERWRITE_QUEUES.min(doubled(self.cpus(0).len() as u64))
    }

    fn fits(&mut self, word: Word) -> Result<(), String> {
        let most = self.cpus(0).len() as u64;
        if let (Word::Sweep, Some(seats)) = (word, &self.seats) {
            seats.climbs(&self.drives)?;
        }
        let limits = match &self.seats {
            Some(seats) if seats.alone() => seats.limits(most),
            _ => ClimbLimits::from(most),
        };
        let queues = match (word, self.asked.point) {
            (Word::Sweep, _) => doubled(limits.queues),
            (_, Some(point)) => point.queues,
            (_, None) => 1,
        };
        let apart = match (&self.asked.spdk, self.asked.point) {
            (Some(_), Some(point)) => parts(point, self.split.as_ref())?.len() as u64,
            _ => 1,
        };
        if most == 0 || queues * apart > most {
            return Err(format!(
                "--cpus gives a drive {most} processors for its {} queues",
                queues * apart
            ));
        }
        let over = match self.asked.condition {
            Condition::Sustained => self.overwriting(),
            _ => 1,
        };
        let least = least_s(self.host, word, self.asked);
        let left = self.left().as_secs();
        if let Some((least, acts)) = least.filter(|(least, _)| left < *least) {
            return Err(format!(
                "{left} s are left of --limit-s {} behind the drives' locks, and {acts} run {least} \
                 s at the least",
                self.asked.limit.as_secs()
            ));
        }
        let shared = (1..=over).map(|times| times * queues);
        let shared = shared.filter(|shared| shared % over == 0).min();
        self.unit = MIB * shared.unwrap_or(queues);
        if let Some(span) = self.asked.span.filter(|span| span % self.unit != 0) {
            return Err(format!(
                "--span {span} is no multiple of {}, so its queues get no equal parts in whole MiB",
                self.unit
            ));
        }
        let parts = self
            .asked
            .point
            .map(|point| parts(point, self.split.as_ref()))
            .transpose()?;
        let drawn = match &parts {
            Some(parts) => parts.iter().any(|part| part.block.one().is_none()),
            None => self
                .split
                .as_ref()
                .is_some_and(|split| split.shares.len() > 1),
        };
        let least = self.split.as_ref().map_or(MIB, |split| split.region(drawn));
        for drive in &self.drives {
            let (path, span) = (&drive.path, self.span(drive));
            if span > drive.bytes {
                return Err(format!(
                    "the span of {span} bytes passes the {} of {path:?}",
                    drive.bytes
                ));
            }
            if span / queues < least.max(MIB) {
                return Err(format!(
                    "the span gives one of {queues} queues {} bytes of {path:?}, and its requests \
                     take {} or more",
                    span / queues,
                    least.max(MIB)
                ));
            }
            if self.asked.condition == Condition::Fresh && !drive.discards() {
                return Err(format!(
                    "{path:?} takes no discard, and fresh starts with one"
                ));
            }
        }
        let largest = self.split.as_ref().map_or(0, Split::largest);
        let size = |part: &Part| part.block.one().unwrap_or(largest);
        let each = parts.as_ref().map_or(1, Vec::len) as u64;
        let drives = self.drives.len() as u64;
        let jobs = each * queues * drives;
        let lengthened = self.asked.point.filter(|point| point.length.is_some());
        let lengthened = lengthened
            .map(|point| self.jobs(Road::Kernel, point, RUNG_S))
            .transpose()?;
        let all = lengthened.map(|jobs| jobs.iter().map(|job| job.queues).sum());
        let given = all.unwrap_or(jobs);
        runs(given)?;
        let kernel = self.roads().contains(&Road::Kernel);
        let unread = |error: io::Error| format!("the limit of open files does not read: {error}");
        let files = (self.host.files)(&self.host.root).map_err(unread)?;
        let opened = given.max(over * drives);
        let inherited = STREAMS_AND_PROGRAM + Drive::HELD * drives;
        if opened.saturating_add(inherited + FILES_BESIDE) > files {
            return Err(format!(
                "fio opens a drive once for each of its {opened} jobs and inherits {inherited} \
                 descriptors, and with {FILES_BESIDE} more for what it opens by itself they pass \
                 the limit of {files} open files: a higher `ulimit -n` helps"
            ));
        }
        let requests = match (&parts, self.asked.point) {
            (Some(parts), Some(point)) => (parts.iter().map(size).sum(), point.depth),
            _ if word == Word::Sweep => (largest.max(MIB), limits.depth),
            _ => (0, 0),
        };
        if kernel {
            self.buffers(requests, queues)?;
            self.events(jobs * requests.1)?;
        }
        let steps = match self.asked.condition {
            Condition::AsFound => 0,
            Condition::Fresh | Condition::Preconditioned => PASS.1,
            Condition::Sustained => PASS.1.max(OVERWRITE_DEPTH * over),
        };
        self.events(steps * drives)?;
        if self.asked.condition != Condition::AsFound {
            self.buffers(PASS, 1)?;
        }
        let now_us = (self.host.now_us)()?;
        let end_us = now_us.saturating_add(self.left().as_micros() as u64);
        let start_us = self.asked.point.and_then(|point| point.start_at_us);
        if start_us.is_some_and(|start| start >= end_us) {
            return Err("--start-at-us stands at or behind the end of --limit-s".to_owned());
        }
        if let Some(Length::Seconds { all, burst }) =
            self.asked.point.and_then(|point| point.length)
        {
            let counted = all.saturating_sub(burst);
            if counted.saturating_mul(1_000) < COUNTED_LEAST_MS {
                return Err(format!(
                    "--seconds {all} less --burst-s {burst} leaves {counted} s of count, under the \
                     {} that a settled rate takes",
                    COUNTED_LEAST_MS / 1_000
                ));
            }
            let left_us = end_us.saturating_sub(start_us.unwrap_or(0).max(now_us));
            if all.saturating_mul(1_000_000) > left_us {
                return Err(format!(
                    "--seconds {all} cannot end inside --limit-s, which leaves the point {} s",
                    left_us / 1_000_000
                ));
            }
        }
        self.counts().map(drop)
    }

    fn buffers(&self, (bytes, depth): (u64, u64), queues: u64) -> Result<(), String> {
        let text = self.host.line("proc/meminfo")?;
        let free = text
            .lines()
            .find_map(|line| line.strip_prefix("MemAvailable:"));
        let free = free.and_then(|free| free.trim().strip_suffix(" kB")?.parse::<u64>().ok());
        let free = free.ok_or("the kernel's count of available memory does not read")?;
        let half = free.saturating_mul(1_024) / 2;
        let each = [depth, queues, self.drives.len() as u64].into_iter();
        let asked = each.fold(bytes, u64::saturating_mul);
        match asked > half {
            true => Err(format!(
                "fio's buffers take {asked} bytes at depth {depth} on {queues} queues of each \
                 drive, above {half}, half of the memory that is available"
            )),
            false => Ok(()),
        }
    }

    fn events(&self, asked: u64) -> Result<(), String> {
        let count = |name: &str| {
            let text = self.host.line(&format!("proc/sys/fs/{name}"))?;
            let read = text.parse::<u64>();
            read.map_err(|_| format!("the kernel's {name} reads {text:?}, which is no count"))
        };
        let left = count("aio-max-nr")?.saturating_sub(count("aio-nr")?);
        match asked > left {
            true => Err(format!(
                "fio takes {asked} events of the kernel's asynchronous I/O, and {left} are left"
            )),
            false => Ok(()),
        }
    }

    fn counts(&self) -> Result<Vec<Counts>, String> {
        self.drives.iter().map(Drive::counts).collect()
    }

    fn left(&self) -> Duration {
        self.end.saturating_duration_since(Instant::now())
    }

    fn going(&self) -> Result<(), String> {
        going(self.asked, self.end)
    }

    fn ended(&self, arguments: &[String], own: Option<Duration>) -> Result<Output, String> {
        self.going()?;
        let mut fio = measure_judge::launch(&self.fio, arguments)?;
        Drive::handed(&self.drives, &mut fio);
        fio.stdout(Stdio::piped()).stderr(Stdio::piped());
        let ahead_us = (self.host.now_us)().ok();
        let mut child = fio
            .spawn()
            .map_err(|error| format!("fio does not start: {error}"))?;
        self.spawned_us.set(ahead_us);
        let left = self.left();
        let phase = self.cutoff.get();
        let phase = phase.map(|cutoff| cutoff.saturating_duration_since(Instant::now()));
        let limit = own.into_iter().chain(phase).min();
        let limit = limit.map_or(left, |limit| limit.min(left));
        match process::captured_from(&mut child, limit, &INTERRUPT) {
            Ok(Ok(Some(output))) => {
                if output
                    .status
                    .code()
                    .is_some_and(|code| UNSTARTED.contains(&code))
                {
                    self.spawned_us.set(None);
                }
                Ok(output)
            }
            Ok(Ok(None)) if limit == left => Err(format!("{}, and {GONE}", reached(self.asked))),
            Ok(Ok(None)) if Some(limit) == phase => Err(format!(
                "a drive has not settled in the {} s that its overwrites may take, and {GONE}",
                self.host.overwrites.most.as_secs()
            )),
            Ok(Ok(None)) => Err(format!(
                "fio's end and its output were not read within {} s, and {GONE}",
                limit.as_secs()
            )),
            Ok(Err(error)) => {
                let end = match child.kill().and_then(|()| child.wait()) {
                    Ok(_) => GONE.to_owned(),
                    Err(unended) => format!("it may still run: {unended}"),
                };
                Err(format!("fio's exit is not read ({error}), and {end}"))
            }
            Err(Interrupted(signal)) => Err(format!("signal {signal} arrived, and {GONE}")),
        }
    }

    fn released(&self) -> Result<(), String> {
        let output = self.ended(&["--version".to_owned()], Some(RELEASE_WITHIN))?;
        let stated = String::from_utf8_lossy(&output.stdout);
        match output.status.success() && stated == format!("{RELEASE}\n") {
            true => Ok(()),
            false => Err(format!(
                "fio answers --version with {:?} and not {RELEASE:?}",
                stated.trim_end()
            )),
        }
    }

    fn ran(&self, jobs: &[Job]) -> Result<Vec<Group>, String> {
        let foreign = |what: String| Err(format!("another program used a drive {what}"));
        let uncounted = |error: io::Error| format!("fio's own sectors are not read: {error}");
        let own = || (self.host.moved)(&self.host.root).map_err(uncounted);
        let mut arguments = vec!["--output-format=json+".to_owned()];
        arguments.extend(jobs.iter().flat_map(Job::arguments));
        let own_s = jobs.iter().find_map(|job| job.timed);
        let own_s = own_s.map(|(warm, seconds)| Duration::from_secs(warm + seconds));
        let before = self.counts()?;
        if self.behind.take().is_some_and(|behind| behind != before) {
            return foreign("between two runs of fio".to_owned());
        }
        let (reaped, begun) = (own()?, Instant::now());
        let output = self.ended(&arguments, own_s.map(|own| own + SLACK))?;
        let elapsed = (self.host.clock)(begun, own_s.unwrap_or_default());
        let (spent, after) = (own()?, self.counts()?);
        if !output.status.success() {
            let said = String::from_utf8_lossy(&output.stderr);
            let mut lines = said.lines().filter(|line| !line.contains("bs_unaligned"));
            let first = lines.next().unwrap_or_default();
            return Err(format!("fio ended with {}: {first}", output.status));
        }
        self.drives
            .iter()
            .try_for_each(|drive| drive.unchanged(self.host))?;
        for (at, drive) in self.drives.iter().enumerate() {
            if Some(drive.queues(self.cpus(at))?) != self.queues[at] {
                return Err(format!(
                    "the kernel gave the processors other queues of {:?} during the command",
                    drive.path
                ));
            }
        }
        if placed(self.host)? != self.placed {
            return Err(
                "the processors online or those that the command may run on changed during the \
                 command"
                    .to_owned(),
            );
        }
        let mut moved = [0_u64; 2];
        let mut each = Vec::new();
        for ((drive, before), after) in self.drives.iter().zip(&before).zip(&after) {
            let word = drive.word()?;
            let jobs = || jobs.iter().filter(|job| job.word == word);
            let [read, written, trimmed, flushes] = [
                after.read.wrapping_sub(before.read),
                after.written.wrapping_sub(before.written),
                after.trimmed.wrapping_sub(before.trimmed),
                after.flushes.wrapping_sub(before.flushes),
            ];
            let trims = jobs().filter(|job| job.load == Load::Discard);
            let asked =
                trims.filter_map(|job| Some(u128::from(job.whole()?) * u128::from(job.queues)));
            let asked = asked.sum::<u128>() / u128::from(SECTOR_BYTES);
            if u128::from(trimmed) < asked {
                return Err(format!(
                    "the kernel counts {trimmed} discarded sectors of the {asked} asked"
                ));
            }
            if u128::from(trimmed) > asked {
                return foreign(format!(
                    "while fio ran: {trimmed} sectors discarded of {asked}"
                ));
            }
            if flushes > 0 {
                return foreign(format!(
                    "while fio ran: it flushed the drive {flushes} times"
                ));
            }
            if written > 0 && jobs().all(|job| job.load.percents()[1] == 0) {
                return foreign(format!(
                    "while fio ran: {written} sectors written, and no write was asked"
                ));
            }
            moved = [
                moved[0].saturating_add(read),
                moved[1].saturating_add(written),
            ];
            each.push([read, written]);
        }
        for (what, at) in [("read", 0), ("written", 1)] {
            let (moved, own) = (moved[at], spent[at].saturating_sub(reaped[at]));
            if moved > own {
                return foreign(format!(
                    "while fio ran: the kernel counts {moved} sectors {what}, and fio's own are {own}"
                ));
            }
        }
        let read = groups(&output.stdout, jobs, elapsed)?;
        for (drive, moved) in self.drives.iter().zip(each) {
            let (own, word) = (jobs.iter().zip(&read), drive.word()?);
            let own = own.filter(|(job, _)| job.word == word);
            for (what, at) in [("read", 0), ("written", 1)] {
                let mut bytes = own.clone().map(|(_, group)| group.sides[at].bytes);
                let stated = bytes.try_fold(0, summed)? / SECTOR_BYTES;
                if moved[at] < stated {
                    return Err(format!(
                        "the kernel counts {} sectors {what} on {:?}, and fio states {stated}",
                        moved[at], drive.path
                    ));
                }
            }
        }
        self.behind.set(Some(after));
        Ok(read)
    }

    fn seats(&self) -> Result<&Seats<'_>, String> {
        let seats = self.seats.as_ref();
        seats.ok_or_else(|| "no drive takes SPDK's road".to_owned())
    }

    fn jobs(&self, road: Road, point: Point, timed: (u64, u64)) -> Result<Vec<Job>, String> {
        let (parts, mut jobs) = (parts(point, self.split.as_ref())?, Vec::new());
        let width = point.queues as usize;
        for (at, drive) in self.drives.iter().enumerate() {
            let (word, apart) = match road {
                Road::Kernel => (drive.word()?.to_owned(), 0),
                Road::Spdk => (self.seats()?.word(at, drive), width),
            };
            for (nth, part) in parts.iter().enumerate() {
                let size = part.block.one();
                jobs.push(Job {
                    name: format!(
                        "drive-{at}-{}",
                        size.map_or("split".to_owned(), |size| size.to_string())
                    ),
                    word: word.clone(),
                    load: point.load,
                    block: part.block.clone(),
                    depth: point.depth,
                    queues: point.queues,
                    region: self.span(drive) / point.queues,
                    behind: None,
                    timed: Some(timed),
                    rates: part.rates,
                    cpus: self.cpus(at)[nth * apart..][..width].to_vec(),
                });
            }
        }
        let Some(Length::Bytes { all, burst }) = point.length else {
            return Ok(jobs);
        };
        let split = self.split.as_ref();
        let split = split.ok_or("--bytes is of the sizes of --workload")?;
        let drives = self.drives.iter();
        let least = drives.map(|drive| self.span(drive)).min().unwrap_or(0);
        let over = (self.drives.len() as u64, least);
        let (ahead, stride) = strides(split, &parts, (point.queues, all, burst), over)?;
        let part = |job: &Job, name: &str, offset: u64, region: u64, waits: bool| Job {
            name: format!("{}-{name}", job.name),
            region,
            behind: Some(Behind {
                offset,
                stride,
                waits,
            }),
            timed: None,
            ..job.clone()
        };
        let first = jobs.iter().filter(|_| ahead > 0);
        let first = first.map(|job| part(job, "burst", 0, ahead, false));
        let rest = jobs.iter().enumerate();
        let rest =
            rest.map(|(at, job)| part(job, "count", ahead, stride - ahead, at == 0 && ahead > 0));
        Ok(first.chain(rest).collect())
    }

    fn read(
        &self,
        road: Road,
        (point, load_s): (Point, u64),
        jobs: &[Job],
        read: &[Group],
    ) -> Result<Vec<Rung>, String> {
        let parts = parts(point, self.split.as_ref())?;
        let counted = read.len() - self.drives.len() * parts.len();
        let (jobs, read) = (&jobs[counted..], &read[counted..]);
        let rates = parts.iter().filter_map(|part| part.rates);
        let offered = rates.flatten().sum::<u64>() * point.queues;
        let together = |what: &str, least: u64, most: u64| match u128::from(least) * 10
            < u128::from(most) * u128::from(TOGETHER)
        {
            true => Err(format!(
                "one {what} counted {least} ms and another {most}, so no rate is of them together"
            )),
            false => Ok(()),
        };
        let each = self.drives.iter().zip(read.chunks(parts.len())).enumerate();
        let split = self.split.as_ref().filter(|_| point.size.is_none());
        let each = each.map(|(at, (drive, groups))| {
            let own = &jobs[at * parts.len()..(at + 1) * parts.len()];
            let device = (road == Road::Kernel).then(|| self.device(at, point, &parts));
            let setting = Setting {
                road,
                load_ahead_s: load_s,
                offered_per_s: offered,
                device_in_flight: device.map(|[whole, _]| whole),
                device_commands: device.map(|[_, commands]| commands),
                region_bytes: own.iter().map(Job::length).min().unwrap_or(0),
            };
            let rung = rung(drive, point, &setting, split, &parts, groups)?;
            let shortest = groups.iter().map(|group| group.shortest_ms).min();
            together("queue", shortest.unwrap_or(0), rung.rates_over_ms)?;
            Ok(rung)
        });
        let rungs = each.collect::<Result<Vec<Rung>, String>>()?;
        let over = || rungs.iter().map(|rung| rung.rates_over_ms);
        together(
            "drive",
            over().min().unwrap_or(0),
            over().max().unwrap_or(0),
        )?;
        Ok(rungs)
    }

    fn rungs(&self, point: Point, timed: (u64, u64), load_s: u64) -> Result<Vec<Rung>, String> {
        let jobs = self.jobs(Road::Kernel, point, timed)?;
        let groups = self.ran(&jobs)?;
        let load_s = load_s + timed.0;
        self.read(Road::Kernel, (point, load_s), &jobs, &groups)
    }

    fn waited(&self, start_us: u64) -> Result<(), String> {
        loop {
            self.going()?;
            let left = start_us.saturating_sub((self.host.now_us)()?);
            if left == 0 {
                return Ok(());
            }
            (self.host.pause)(LOOK.min(Duration::from_micros(left)));
        }
    }

    fn pinned(&self, point: Point) -> Result<u64, String> {
        let largest = self.split.as_ref().map_or(MIB, Split::largest);
        let parts = parts(point, self.split.as_ref())?;
        let requests = parts.iter().map(|part| part.block.one().unwrap_or(largest));
        let queues = point.queues * self.drives.len() as u64;
        Ok(requests.sum::<u64>().saturating_mul(queues * point.depth))
    }

    fn rungs_on(
        &mut self,
        road: Road,
        point: Point,
        timed: (u64, u64),
        load_s: u64,
    ) -> Result<Vec<Rung>, Stop> {
        if road == Road::Kernel {
            return Ok(self.rungs(point, timed, load_s)?);
        }
        let (jobs, buffers) = (self.jobs(road, point, timed)?, self.pinned(point)?);
        let (asked, end) = (self.asked, self.end);
        let allowed = || allowed(asked, end, &jobs);
        allowed()?;
        let seats = self.seats.as_mut();
        let seats = seats.ok_or_else(|| "no drive takes SPDK's road".to_owned())?;
        let groups = seats.run(&mut self.drives, &self.fio, &jobs, buffers, allowed)?;
        Ok(self.read(road, (point, load_s + timed.0), &jobs, &groups)?)
    }

    fn handed_back(&mut self) -> Result<(), String> {
        let Some(seats) = &mut self.seats else {
            return Ok(());
        };
        let away = (0..self.drives.len()).filter(|at| !self.drives[*at].held());
        let away: Vec<usize> = away.collect();
        let mut ended = seats.release(&mut self.drives);
        for at in away {
            self.behind.set(None);
            let drive = &self.drives[at];
            let read = drive.held().then(|| drive.queues(self.cpus(at)));
            let (map, unread) = match read.transpose() {
                Ok(map) => (map, Ok(())),
                Err(reason) => (None, Err(reason)),
            };
            self.queues[at] = map;
            ended = joined(ended, unread);
        }
        ended
    }

    fn mapped(&self) -> Result<Vec<Option<Vec<u64>>>, String> {
        let drives = self.drives.iter().enumerate();
        let queues = drives.map(|(at, drive)| drive.queues(self.cpus(at)).map(Some));
        queues.collect()
    }

    fn queue_map(&self, at: usize) -> Option<String> {
        let queues = self.cpus(at).iter().zip(self.queues[at].as_ref()?);
        Some(list(queues.map(|(cpu, queue)| format!("[{cpu}, {queue}]"))))
    }

    fn device(&self, at: usize, point: Point, parts: &[Part]) -> [u64; 2] {
        let facts = &self.drives[at].facts;
        let smallest = self.split.as_ref().map_or(1, Split::smallest);
        let sizes = parts
            .iter()
            .map(|part| part.block.one().unwrap_or(smallest));
        let commands = sizes.map(|size| size.div_ceil(facts.command_bytes.max(1)));
        let commands = commands.min().unwrap_or(1).max(1);
        let mut asked = HashMap::<u64, u64>::new();
        let queues = self.queues[at].iter().flatten();
        for queue in queues.take(point.queues as usize) {
            *asked.entry(*queue).or_default() += point.depth * parts.len() as u64;
        }
        let usable = facts.queue_entries.saturating_sub(1);
        let held = usable / commands;
        let whole = asked.values().map(|requests| *requests.min(&held)).sum();
        [whole, usable.saturating_mul(asked.len() as u64)]
    }

    fn whole(&self, log: &mut Log, step: Step, ahead: Option<Load>) -> Result<(), String> {
        let begun = Instant::now();
        let name = match step {
            Step::Discard => "discard",
            Step::Fill => "fill",
            Step::Pass => "pass",
        };
        let job = |(at, drive): (usize, &Drive)| {
            let (load, block, depth, region) = match step {
                Step::Discard => (Load::Discard, drive.bytes, 1, drive.bytes),
                Step::Fill => (Load::Write, PASS.0, PASS.1, self.span(drive)),
                Step::Pass => (Load::Write, PASS.0, PASS.1, drive.bytes),
            };
            let word = drive.word()?.to_owned();
            Ok::<_, String>(Job {
                name: format!("drive-{at}-{name}"),
                word,
                load,
                block: Block::One(block),
                depth,
                queues: 1,
                region,
                behind: None,
                timed: None,
                rates: None,
                cpus: self.cpus(at)[..1].to_vec(),
            })
        };
        let jobs = self.drives.iter().enumerate().map(job);
        self.ran(&jobs.collect::<Result<Vec<_>, _>>()?)?;
        log.steps.push(format!(
            "{{\"step\": {}, \"ahead_of\": {}, \"seconds\": {:.3}}}",
            quoted(name),
            stated(ahead.map(|load| quoted(load.name()))),
            begun.elapsed().as_secs_f64()
        ));
        Ok(())
    }

    fn overwrites(&self, log: &mut Log, ahead: Option<Load>) -> Result<(), String> {
        let mut limits: Limits = self.host.overwrites;
        if ahead.is_some() {
            limits.runs_least = WINDOW_RUNS;
        }
        let point = Point {
            load: Load::Overwrite,
            size: Some(SIZE_LEAST),
            depth: OVERWRITE_DEPTH,
            queues: self.overwriting(),
            rate: None,
            length: None,
            start_at_us: None,
        };
        let (begun, mut runs) = (Instant::now(), Vec::new());
        self.cutoff.set(begun.checked_add(limits.most));
        let ended = overwritten(limits, &mut runs, || {
            let start = begun.elapsed();
            let rungs = self.rungs(point, (0, OVERWRITE_S), 0)?;
            Ok::<_, String>(Overwrite {
                start,
                end: begun.elapsed(),
                rates: rungs.iter().map(|rung| rung.bytes_per_s).collect(),
            })
        });
        self.cutoff.set(None);
        let took = begun.elapsed().as_secs_f64();
        let window = runs.last_chunk::<WINDOW_RUNS>();
        let window = window.map(|last| last[WINDOW_RUNS - 1].start.saturating_sub(last[0].start));
        let rates = |at: usize| list(runs.iter().map(|run| run.rates[at].to_string()));
        log.steps.push(format!(
            "{{\"step\": \"overwrite\", \"ahead_of\": {}, \"seconds\": {took:.3}, \"depth\": {}, \
             \"queues\": {}, \"runs\": {}, \"window_s\": {}, \"settled\": {}, \"bytes_per_s\": {}}}",
            stated(ahead.map(|load| quoted(load.name()))),
            point.depth,
            point.queues,
            runs.len(),
            stated(window.map(|window| format!("{:.3}", window.as_secs_f64()))),
            ended == Ok(true),
            list((0..self.drives.len()).map(rates))
        ));
        match ended? {
            true => Ok(()),
            false => Err(format!(
                "a drive has not settled behind {took:.0} s of the {} that its overwrites may take",
                limits.most.as_secs()
            )),
        }
    }

    fn conditioned(&self, log: &mut Log, ahead: Option<Load>) -> Result<(), String> {
        let steps: &[Step] = match (self.asked.condition, ahead) {
            (Condition::Fresh, _) => &[Step::Discard, Step::Fill],
            (Condition::Preconditioned, None) if self.asked.again => &[Step::Fill],
            (Condition::Preconditioned | Condition::Sustained, None) => &[Step::Pass, Step::Pass],
            (Condition::Preconditioned, Some(_)) if self.roads().len() > 1 && !self.refused() => {
                &[Step::Pass, Step::Pass]
            }
            (Condition::AsFound | Condition::Preconditioned | Condition::Sustained, _) => &[],
        };
        for step in steps {
            self.whole(log, *step, ahead)?;
        }
        match self.asked.condition {
            Condition::Sustained => self.overwrites(log, ahead),
            Condition::AsFound | Condition::Fresh | Condition::Preconditioned => Ok(()),
        }
    }

    fn again(&mut self, climb: &mut Climb, (depth, queues): (u64, u64)) -> Result<u64, Stop> {
        let point = Point {
            load: climb.load,
            size: climb.size,
            depth,
            queues,
            rate: None,
            length: None,
            start_at_us: None,
        };
        let ahead = climb.rungs.iter().rev();
        let ahead = ahead.take_while(|rung| rung.in_flight() >= depth * queues);
        let load_s = ahead.count() as u64 * (RUNG_S.0 + RUNG_S.1);
        climb
            .rungs
            .extend(self.rungs_on(climb.road, point, RUNG_S, load_s)?);
        Ok(climb.rungs.last().map_or(0, |rung| rung.bytes_per_s))
    }

    fn climb(&mut self, climb: &mut Climb) -> Result<(), Stop> {
        let processors = self.cpus(0).len() as u64;
        let mapped = self.queues[0].clone().unwrap_or_default();
        let (road, given) = (climb.road, RefCell::new(BTreeMap::new()));
        let limits = match road {
            Road::Kernel => ClimbLimits::from(processors),
            Road::Spdk => self.seats()?.limits(processors),
        };
        let used = |queues: u64| -> Option<BTreeSet<u64>> {
            match road {
                Road::Kernel => Some(mapped.iter().take(queues as usize).copied().collect()),
                Road::Spdk => given.borrow().get(&queues).cloned(),
            }
        };
        let adds = |from: u64, to: u64| match (used(from), used(to)) {
            (Some(held), Some(tried)) => tried.len() > held.len(),
            _ => true,
        };
        let whole = |from: u64, to: u64| {
            let Some(tried) = used(to) else {
                return true;
            };
            let both = [0, 1].map(|half| tried.iter().any(|queue| queue % 2 == half));
            both == [true; 2] && adds(from, to)
        };
        let bound = climbed(limits, whole, adds, |depth, queues| {
            let rate = self.again(climb, (depth, queues))?;
            let ids = climb
                .rungs
                .last()
                .map(|rung| rung.queue_ids.iter().copied());
            let ids = ids.into_iter().flatten().collect();
            given.borrow_mut().insert(queues, ids);
            Ok::<_, Stop>(rate)
        })?;
        if bound == Bound::Drive {
            let ceiling = climb.rungs.len() - 1;
            let least = self.least(climb, ceiling)?;
            climb.held = Some(Held { ceiling, least });
        }
        climb.bound = bound;
        Ok(())
    }

    /// After the rung at `ceiling`, `least` checks whether a leaner rung still holds the ceiling's rate.
    fn least(&mut self, climb: &mut Climb, ceiling: usize) -> Result<usize, Stop> {
        let (flight, held) = (
            climb.rungs[ceiling].in_flight(),
            climb.rungs[ceiling].bytes_per_s,
        );
        let near = climb
            .rungs
            .iter()
            .filter(|rung| reaches(held, rung.bytes_per_s));
        let mut leaner: Vec<_> = near.map(|rung| (rung.in_flight(), rung.shape)).collect();
        leaner.retain(|rung| rung.0 < flight);
        leaner.sort_unstable();
        leaner.dedup();
        for (_, shape) in leaner {
            let rate = self.again(climb, shape)?;
            if reaches(held, rate) && !rises(held, rate) {
                return Ok(climb.rungs.len() - 1);
            }
        }
        Ok(ceiling)
    }

    fn refused(&self) -> bool {
        self.seats.as_ref().is_some_and(Seats::refused)
    }

    fn roads(&self) -> &'static [Road] {
        match &self.seats {
            None => &[Road::Kernel],
            Some(seats) if seats.alone() => &[Road::Spdk],
            Some(_) => &[Road::Kernel, Road::Spdk],
        }
    }

    fn short(&self) -> Result<Option<[u64; 2]>, String> {
        match self.seats()?.memory_mib(self.pinned(FIRST_RUNG)?) {
            Ok(_) => Ok(None),
            Err(Stop::Pages { needed, free }) => Ok(Some([needed, free])),
            Err(stop) => Err(stop.into()),
        }
    }

    fn swept(&mut self, log: &mut Log) -> Result<(), String> {
        let sizes = (0..=8).map(|double| Some(SIZE_LEAST << double));
        let sizes: Vec<_> = sizes.chain(self.split.as_ref().map(|_| None)).collect();
        for load in Load::CLIMBED {
            for &road in self.roads() {
                if road == Road::Spdk && self.refused() {
                    continue;
                }
                let short = match road {
                    Road::Kernel => None,
                    Road::Spdk => self.short()?,
                };
                if load != Load::Read && short.is_none() {
                    self.conditioned(log, Some(load))?;
                }
                let mut ended = Ok(());
                for &size in &sizes {
                    let mut climb = Climb {
                        road,
                        load,
                        size,
                        bound: short.map_or(Bound::Cut, |_| Bound::PAGES),
                        held: None,
                        pages: short,
                        processor_queues: self.queue_map(0).filter(|_| road == Road::Kernel),
                        rungs: Vec::new(),
                    };
                    if short.is_some() {
                        log.climbs.push(climb);
                        continue;
                    }
                    ended = match self.climb(&mut climb) {
                        Err(Stop::Pages { needed, free }) => {
                            climb.bound = Bound::PAGES;
                            climb.pages = Some([needed, free]);
                            Ok(())
                        }
                        Err(Stop::Refused(_)) if self.roads().len() > 1 => break,
                        ended => ended.map_err(String::from),
                    };
                    log.climbs.push(climb);
                    if ended.is_err() {
                        break;
                    }
                }
                joined(ended, self.handed_back())?;
            }
        }
        let firsts = self.firsts(&log.climbs);
        let open = firsts.filter(|first| self.better(&log.climbs, first).is_none());
        let open = match (open.count(), self.roads()) {
            (0, _) => return Ok(()),
            (open, [_]) => format!("{open} climbs read unsettled and hold no ceiling"),
            (open, _) => format!("{open} loads and sizes hold no ceiling on both roads"),
        };
        let pages = log.climbs.iter().filter_map(|climb| climb.pages).max();
        let pages = pages.map(|[needed, free]| String::from(Stop::Pages { needed, free }));
        Err(pages.map_or(open.clone(), |pages| format!("{open}: {pages}")))
    }

    fn worked(&mut self, word: Word, log: &mut Log) -> Result<(), String> {
        self.released()?;
        self.conditioned(log, None)?;
        if !log.steps.is_empty() {
            log.conditioned_us = Some((self.host.now_us)()?);
        }
        if let Some(point) = self.asked.point {
            self.waited(point.start_at_us.unwrap_or(0))?;
            self.spawned_us.set(None);
            let read = self.rungs_on(self.roads()[0], point, timed(point), 0);
            log.fio_start_us = self.spawned_us.get();
            let read = read.map(|rungs| log.rungs = rungs).map_err(String::from);
            joined(read, self.handed_back())?;
        }
        if word == Word::Sweep {
            self.swept(log)?;
        }
        self.going()
    }

    fn firsts<'l>(&self, climbs: &'l [Climb]) -> impl Iterator<Item = &'l Climb> {
        let road = self.roads()[0];
        climbs.iter().filter(move |climb| climb.road == road)
    }

    fn kept_from_spdk(&self, climbs: &[Climb], first: &Climb) -> bool {
        let mut ran = climbs.iter().filter(|climb| climb.pairs(first));
        self.refused() && ran.all(|climb| climb.road == Road::Kernel)
    }

    fn better<'l>(&self, climbs: &'l [Climb], first: &Climb) -> Option<&'l Climb> {
        let kept = self.kept_from_spdk(climbs, first);
        let climbs: Vec<_> = climbs.iter().filter(|climb| climb.pairs(first)).collect();
        let reached: Option<Vec<_>> = climbs.iter().map(|climb| climb.reached()).collect();
        let open = if kept { 1 } else { self.roads().len() };
        let reached = reached.filter(|reached| reached.len() == open)?;
        better(&reached).map(|at| climbs[at])
    }

    fn ceiling(&self, climbs: &[Climb], first: &Climb) -> String {
        let better = self.better(climbs, first);
        let kept = self.kept_from_spdk(climbs, first);
        let roads = self.roads().iter().map(|&road| {
            let mut own = climbs.iter().filter(|climb| climb.pairs(first));
            match own.find(|climb| climb.road == road) {
                Some(climb) => climb.summary(),
                None if kept => {
                    format!("{{\"road\": {}, \"bound\": \"none\"}}", quoted(road.name()))
                }
                None => road_text(road, Bound::Cut.name(), None),
            }
        });
        format!(
            "{{\"load\": {}, \"size\": {}, \"road\": {}, \"ceiling\": {}, \"roads\": {}}}",
            quoted(first.load.name()),
            sized(first.size),
            stated(better.map(|climb| quoted(climb.road.name()))),
            stated(better.and_then(Climb::ceiling)),
            list(roads)
        )
    }

    fn settled(&self, rungs: &[Rung]) -> Option<String> {
        let length = self.asked.point?.length?;
        let counted = |rung: &Rung| rung.ran_ms.saturating_add(ROUNDING_MS) >= COUNTED_LEAST_MS;
        let counted = rungs.iter().all(counted);
        let summed = |rate: fn(&Rung) -> u64| rungs.iter().map(rate).fold(0, u64::saturating_add);
        let payload = rungs.iter().map(|rung| rung.payload_bytes_per_s);
        let payload = payload.reduce(|sum, own| Some(sum?.saturating_add(own?)));
        let (seconds, bytes) = match length {
            Length::Seconds { burst, .. } => (Some(burst), None),
            Length::Bytes { burst, .. } => (None, Some(burst)),
        };
        (counted && !rungs.is_empty()).then(|| {
            format!(
                "{{\"burst_s\": {}, \"burst_bytes\": {}, \"requests_per_s\": {}, \
                 \"bytes_per_s\": {}, \"payload_bytes_per_s\": {}}}",
                stated(seconds),
                stated(bytes),
                summed(|rung| rung.requests_per_s),
                summed(|rung| rung.bytes_per_s),
                stated(payload.flatten())
            )
        })
    }

    fn text(&self, head: &str, log: &Log, refusal: Option<&String>) -> String {
        let drives = self.drives.iter().enumerate().map(|(at, drive)| {
            let (facts, span) = (&drive.facts, self.span(drive));
            let seat = self.seats.as_ref().map(|seats| seats.drive_text(at));
            format!(
                "{{\"path\": {}, \"serial\": {}, \"nsid\": {}, \"bytes\": {}, \"write_cache\": {}, \
                 \"queue_entries\": {}, \"command_bytes\": {}, \"processor_queues\": {}, \
                 \"span_bytes\": {span}, \"spdk\": {}}}",
                quoted(&drive.path),
                quoted(&facts.serial),
                facts.nsid,
                drive.bytes,
                quoted(&facts.write_cache),
                facts.queue_entries,
                facts.command_bytes,
                stated(self.queue_map(at)),
                stated(seat)
            )
        });
        let split = self.split.as_ref().map(|split| {
            let shares = split
                .shares
                .iter()
                .map(|(size, share)| format!("[{size}, {share}]"));
            let digest = quoted(&split.sha256);
            format!(
                "{{\"workload_sha256\": {digest}, \"shares\": {}}}",
                list(shares)
            )
        });
        let firsts = self.firsts(&log.climbs);
        let ceilings = firsts.map(|first| self.ceiling(&log.climbs, first));
        format!(
            "{{\"form\": 1, {head}, \"drives\": {}, \"spdk\": {}, \"split\": {}, \
             \"condition\": {{\"name\": {}, \"steps\": {}}}, \"conditioned_us\": {}, \
             \"fio_start_us\": {}, \"length\": {}, \"settled\": {}, \"ceilings\": {}, \
             \"climbs\": {}, \"rungs\": {}, \"refusal\": {}, \"exit\": {}}}\n",
            list(drives),
            stated(self.seats.as_ref().map(Seats::text)),
            stated(split),
            quoted(self.asked.condition.name()),
            list(log.steps.iter().cloned()),
            stated(log.conditioned_us),
            stated(log.fio_start_us),
            stated(
                self.asked
                    .point
                    .and_then(|point| point.length)
                    .map(|length| match length {
                        Length::Seconds { all, .. } =>
                            format!("{{\"seconds\": {all}, \"bytes\": null}}"),
                        Length::Bytes { all, .. } =>
                            format!("{{\"seconds\": null, \"bytes\": {all}}}"),
                    })
            ),
            stated(self.settled(&log.rungs)),
            list(ceilings),
            list(log.climbs.iter().map(Climb::text)),
            list(log.rungs.iter().map(|rung| rung.text.clone())),
            stated(refusal.map(|refusal| quoted(refusal))),
            u8::from(refusal.is_some())
        )
    }
}

impl Rung {
    fn in_flight(&self) -> u64 {
        self.shape.0 * self.shape.1
    }
}

impl Climb {
    fn pairs(&self, other: &Climb) -> bool {
        (self.load, self.size) == (other.load, other.size)
    }

    fn best(&self) -> Option<usize> {
        (0..self.rungs.len()).max_by_key(|at| self.rungs[*at].bytes_per_s)
    }

    fn reached(&self) -> Option<Reached> {
        let ceiling = self.held.map(|held| held.ceiling);
        let rung = &self.rungs[ceiling.or(self.best())?];
        Some(Reached {
            bound: self.bound,
            bytes_per_s: rung.bytes_per_s,
            p99_ns: rung.p99_ns,
        })
    }

    fn ceiling(&self) -> Option<String> {
        let rung = self.held.map(|held| &self.rungs[held.ceiling]);
        rung.map(|rung| format!("{{{}}}", rung.rates))
    }

    fn summary(&self) -> String {
        road_text(self.road, self.bound.name(), self.reached())
    }

    fn text(&self) -> String {
        let best = self.best();
        let least = match (self.held, best) {
            (Some(held), _) => Some(self.rungs[held.least].in_flight()),
            (None, best) => best.and_then(|best| {
                let best = self.rungs[best].bytes_per_s;
                let near = self
                    .rungs
                    .iter()
                    .filter(|rung| reaches(best, rung.bytes_per_s));
                near.map(Rung::in_flight).min()
            }),
        };
        let ran_out = match self.bound {
            Bound::Unsettled(what) => Some(quoted(what)),
            Bound::Drive | Bound::Cut => None,
        };
        let pages = self.pages.map(|[needed, free]| {
            format!("{{\"size_bytes\": 2097152, \"needed\": {needed}, \"free\": {free}}}")
        });
        format!(
            "{{\"road\": {}, \"load\": {}, \"size\": {}, \"bound\": {}, \"ran_out\": {}, \
             \"pages\": {}, \"processor_queues\": {}, \"ceiling\": {}, \"held_rung\": {}, \
             \"best_rung\": {}, \"least_in_flight\": {}, \"rungs\": {}}}",
            quoted(self.road.name()),
            quoted(self.load.name()),
            sized(self.size),
            quoted(self.bound.name()),
            stated(ran_out),
            stated(pages),
            stated(self.processor_queues.as_ref()),
            stated(self.ceiling()),
            stated(self.held.map(|held| held.ceiling)),
            stated(best),
            stated(least),
            list(self.rungs.iter().map(|rung| rung.text.clone()))
        )
    }
}

fn rung(
    drive: &Drive,
    point: Point,
    setting: &Setting,
    split: Option<&Split>,
    parts: &[Part],
    groups: &[Group],
) -> Result<Rung, String> {
    let asked = point.load.percents();
    let side = |at: usize, side: &Side| {
        let [half, most, last] = [50, 90, 99].map(|percent| stated(side.percentile_ns(percent)));
        let text = format!(
            "{{\"requests\": {}, \"ran_ms\": {}, \"requests_per_s\": {}, \"bytes_per_s\": {}, \"p50_ns\": {half}, \"p90_ns\": {most}, \
             \"p99_ns\": {last}}}",
            side.requests,
            side.ran_ms,
            side.requests_per_s(),
            side.bytes_per_s()
        );
        stated((asked[at] > 0).then_some(text))
    };
    let part = |(part, group): (&Part, &Group)| {
        let levels = group.levels();
        let levels = levels.map(|(level, share)| format!("{}: {share:.6}", quoted(level)));
        format!(
            "{{\"size\": {}, \"read\": {}, \"write\": {}, \"depth_levels\": {{{}}}}}",
            sized(part.block.one()),
            side(0, &group.sides[0]),
            side(1, &group.sides[1]),
            levels.collect::<Vec<_>>().join(", ")
        )
    };
    let pooled = |at: usize| Side::joined(groups.iter().map(|group| &group.sides[at]));
    let (read, write) = (pooled(0)?, pooled(1)?);
    let ([requests_per_s, bytes_per_s], each) = moved(groups)?;
    let payload_bytes_per_s = split.map(|split| split.payload(&each));
    let rates = format!(
        "\"requests_per_s\": {requests_per_s}, \"bytes_per_s\": {bytes_per_s}, \
         \"payload_bytes_per_s\": {}",
        stated(payload_bytes_per_s)
    );
    let pacing = point.rate.map(|rate| {
        format!(
            "{{\"form\": \"linear\", \"asked_per_s\": {rate}, \"offered_per_s\": {}}}",
            setting.offered_per_s
        )
    });
    let ids = groups.iter().flat_map(|group| &group.queue_ids);
    let queue_ids: Vec<u64> = ids.copied().collect();
    let given = (setting.road == Road::Spdk).then(|| list(queue_ids.iter().map(u64::to_string)));
    let every = Side::joined([&read, &write].into_iter())?;
    let share: f64 = groups.iter().map(|group| group.processor_percent).sum();
    let ran = groups.iter().flat_map(|group| &group.sides);
    let ran = ran.map(|side| side.ran_ms).filter(|ran| *ran > 0);
    let share = share / given.as_ref().map_or(1, |_| groups.len()) as f64;
    let text = format!(
        "{{\"road\": {}, \"queue_ids\": {}, \"serial\": {}, \"nsid\": {}, \"load\": {}, \"size\": {}, \"depth\": {}, \
         \"queues\": {}, \"region_bytes\": {}, \"asked_in_flight\": {}, \"device_in_flight\": {}, \
         \"device_commands\": {}, \
         \"load_ahead_s\": {}, \"pacing\": {}, \
         {rates}, \"read\": {}, \"write\": {}, \"processor_percent\": {share:.2}, \"parts\": {}}}",
        quoted(setting.road.name()),
        stated(given),
        quoted(&drive.facts.serial),
        drive.facts.nsid,
        quoted(point.load.name()),
        sized(point.size),
        point.depth,
        point.queues,
        setting.region_bytes,
        point.depth * point.queues * parts.len() as u64,
        stated(setting.device_in_flight),
        stated(setting.device_commands),
        setting.load_ahead_s,
        stated(pacing),
        side(0, &read),
        side(1, &write),
        list(parts.iter().zip(groups).map(part))
    );
    Ok(Rung {
        shape: (point.depth, point.queues),
        requests_per_s,
        bytes_per_s,
        payload_bytes_per_s,
        ran_ms: ran.min().unwrap_or(0),
        rates_over_ms: every.ran_ms,
        p99_ns: every.percentile_ns(99),
        queue_ids,
        rates,
        text,
    })
}

fn admitted<'c>(
    host: &'c Host,
    word: Word,
    asked: &'c Asked,
    end: Instant,
) -> Result<Command<'c>, String> {
    host_timed(&host.root.join("proc/self/ns"))?;
    let [allowed, online] = placed(host)?;
    if let Some(cpu) = asked.cpus.iter().find(|cpu| !allowed.contains(cpu)) {
        return Err(format!(
            "--cpus names {cpu}, on which the command may not run"
        ));
    }
    let most = online.len().min(FIO_MAX_CPUS);
    if let Some(cpu) = asked.cpus.iter().find(|cpu| **cpu as usize >= most) {
        return Err(format!(
            "--cpus names {cpu}, and fio takes numbers below {}, the count online, and below {FIO_MAX_CPUS}",
            online.len()
        ));
    }
    if let Some(cpu) = asked.cpus.iter().find(|cpu| !online.contains(cpu)) {
        return Err(format!("--cpus names {cpu}, which is not online"));
    }
    if asked.spdk.is_some() && !(allowed.contains(&0) && online.contains(&0)) {
        let first = "SPDK's engine starts on processor 0, on which the command may not run";
        return Err(first.to_owned());
    }
    let split = asked.workload.as_ref().map(|path| {
        let (named, read) = (path.clone(), host.read);
        let read = move |_: &_| read(&named, WORKLOAD_MAX_BYTES).and_then(|text| Split::of(&text));
        let read = within(end, &|| INTERRUPT.recorded().is_some(), None, read);
        let read = read.unwrap_or_else(|cause| Err(unfinished("its read", cause)));
        read.map_err(|reason| format!("--workload {path:?}: {reason}"))
    });
    let split = split.transpose()?;
    let least = least_s(host, word, asked);
    if let Some((least, acts)) = least.filter(|(least, _)| asked.limit.as_secs() < *least) {
        return Err(format!(
            "--limit-s {} ends the command ahead of the {least} s that {acts} run at the least",
            asked.limit.as_secs()
        ));
    }
    if asked.spdk.is_some() {
        boot_mark::unmarked(host, &host.boot()?)?;
    }
    let drives = asked
        .drives
        .iter()
        .map(|(path, serial)| Drive::marked(host, path, serial, (end, "the command's limit")));
    let drives = drives.collect::<Result<_, _>>()?;
    measure_judge::launch(&asked.fio, &[])?;
    (host.program)(Path::new(&asked.fio))?;
    let unheld = |error: io::Error| format!("--fio {:?}: {error}", asked.fio);
    let held = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&asked.fio)
        .map_err(unheld)?;
    let fio = inherited(&held).map_err(unheld)?;
    (host.program)(&fio)?;
    let mut command = Command {
        host,
        asked,
        drives,
        queues: Vec::new(),
        placed: [allowed, online],
        split,
        seats: None,
        unit: MIB,
        end,
        behind: Cell::new(None),
        cutoff: Cell::new(None),
        spawned_us: Cell::new(None),
        fio: fio.display().to_string(),
        _fio: held,
    };
    if let Some(spdk) = &asked.spdk {
        let seats = Seats::admitted(host, spdk, &command.drives, end, &INTERRUPT)?;
        command.seats = Some(seats);
    }
    command.fits(word)?;
    command.queues = command.mapped()?;
    host.line("proc/self/io")?;
    if let Some(seats) = &command.seats {
        if let Some(point) = asked.point {
            seats.grants(point.queues * parts(point, command.split.as_ref())?.len() as u64)?;
        }
        seats.memory_mib(command.pinned(asked.point.unwrap_or(FIRST_RUNG))?)?;
    }
    Ok(command)
}

fn holds(path: &Path, record: &File) -> io::Result<bool> {
    let (made, named) = (record.metadata()?, fs::symlink_metadata(path)?);
    Ok((made.dev(), made.ino()) == (named.dev(), named.ino()))
}

fn published(record: &File, directory: &File, path: &Path) -> io::Result<()> {
    record.sync_all()?;
    directory.sync_all()?;
    match holds(path, record)? {
        true => Ok(()),
        false => Err(io::Error::other(
            "the name holds another file than the one made",
        )),
    }
}

fn done(host: &Host, word: Word, asked: &Asked, begun: Instant) -> Result<(), String> {
    let end = begun.checked_add(asked.limit);
    let mut command = admitted(
        host,
        word,
        asked,
        end.ok_or("the clock cannot hold --limit-s")?,
    )?;
    let image = input::file(&host.root.join("proc/self/exe"), IMAGE_MAX_BYTES);
    let image = image.map(|image| sha256::hex(&image));
    let image = image.map_err(|error| format!("the tools' program does not read: {error}"))?;
    let head = format!(
        "\"word\": {}, \"tools_sha256\": {}, \"instance_type\": {}, \"boot_id\": {}",
        quoted(word.name()),
        quoted(&image),
        quoted(&host.line("sys/devices/virtual/dmi/id/product_name")?),
        quoted(&host.boot()?)
    );
    let named = |error: io::Error| format!("--record {:?}: {error}", asked.record);
    let parent = asked.record.parent();
    let parent = parent.filter(|parent| !parent.as_os_str().is_empty());
    let directory = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NONBLOCK)
        .open(parent.unwrap_or(Path::new(".")))
        .map_err(named)?;
    let name = asked.record.file_name();
    let name = name.ok_or_else(|| named(io::ErrorKind::InvalidFilename.into()))?;
    let within = format!("/proc/self/fd/{}", directory.as_raw_fd());
    let made = Path::new(&within).join(name);
    let mut record = measure_judge::fresh(&made, false).map_err(named)?;
    published(&record, &directory, &asked.record).map_err(|error| {
        let removed = || fs::remove_file(&made).and_then(|()| directory.sync_all());
        let left = match holds(&made, &record).is_ok_and(|own| own && removed().is_ok()) {
            true => "",
            false => ", and the empty file that the command made may stay",
        };
        format!("{}{left}", named(error))
    })?;
    let mut log = Log::default();
    let worked = command.worked(word, &mut log);
    let text = command.text(&head, &log, worked.as_ref().err());
    let whole = record.write_all(text.as_bytes());
    let stands = whole.is_ok() && worked.is_err();
    let written = whole.and_then(|()| published(&record, &directory, &asked.record));
    let written = written.map_err(|error| {
        let emptied = || record.set_len(0).and_then(|()| record.sync_all());
        let left = match stands || emptied().is_ok() {
            true => "",
            false => ", and what it holds is no record",
        };
        format!("{}{left}", named(error))
    });
    joined(worked, written)
}

pub(in super::super) fn run(word: Word, args: &[OsString], begun: Instant) -> u8 {
    let (name, text) = (word.name(), asked::usage(word));
    if matches!(args, [help] if help == "--help") {
        return helped(text);
    }
    let asked = match asked::read(word, args) {
        Ok(asked) => asked,
        Err(reason) => {
            said(input::fault(NAME, text, &[name.into()], &reason), None);
            return 2;
        }
    };
    let ready = process::install_handlers()
        .map_err(|error| format!("the signal handlers are not installed: {error}"))
        .and_then(|()| process::refuse_ignored_sigchld());
    match ready.and_then(|()| done(&Host::own(), word, &asked, begun)) {
        Ok(()) => 0,
        Err(reason) => {
            said(format!("{NAME} {name}: {reason}\n"), None);
            1
        }
    }
}

#[cfg(test)]
#[path = "command_tests.rs"]
pub(in crate::tools) mod tests;
