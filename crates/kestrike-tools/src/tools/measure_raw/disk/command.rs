//! Attributing the child-sector increase to fio requires fio to be the only child the process reaps
//! during the `Command::ran` measurement.

use std::cell::Cell;
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Write};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::{Output, Stdio};
use std::time::{Duration, Instant};

use super::super::NAME;
use super::super::run::{RELEASE, helped, said};
use super::asked::{self, Asked, Condition, MIB, Point, SIZE_LEAST, Word, processors};
use super::climb::{
    Bound, Limits, OVERWRITE_S, Overwrite, Reached, better, climbed, holds, overwritten,
};
use super::drive::{Drive, Host};
use super::rung::{Group, Job, Load, Options, Side, groups};
use super::spdk::{Seats, Stop};
use super::split::Split;
use crate::hardware_host;
use crate::measure::input;
use crate::measure::sha256;
use crate::measure::tape::quoted;
use crate::process::{self, INTERRUPT, Interrupted};
use crate::tools::measure_judge;

const SECTOR_BYTES: u64 = 512;
const WORKLOAD_MAX_BYTES: u64 = 1 << 20;
const SLACK: Duration = Duration::from_secs(30);
const RELEASE_WITHIN: Duration = Duration::from_secs(10);
const RUNG_S: (u64, u64) = (2, 10);
const LOAD_AHEAD_OF_REPEAT_S: u64 = 30;
const _: () = assert!(3 * (RUNG_S.0 + RUNG_S.1) >= LOAD_AHEAD_OF_REPEAT_S);
const PASS: (u64, u64) = (131_072, 32);
const OVERWRITE_QUEUES: u64 = 4;
const OVERWRITE_DEPTH: u64 = 32;
const SPLIT_REGION_PARTS: u64 = 1_024;

type Part = (Option<u64>, Options, u64);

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
    queues: Vec<Vec<u64>>,
    split: Option<Split>,
    seats: Option<Seats<'c>>,
    end: Instant,
    behind: Cell<Option<Vec<[u64; 3]>>>,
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
}

struct Rung {
    shape: (u64, u64),
    bytes_per_s: u64,
    p99_ns: u64,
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
    rungs: Vec<Rung>,
}

struct Setting {
    road: Road,
    load_ahead_s: u64,
    offered_per_s: u64,
    device_in_flight: Option<u64>,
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

fn plain(size: u64) -> Options {
    vec![("bs", size.to_string())]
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

fn of_both_halves<'q>(queues: impl Iterator<Item = &'q u64>) -> bool {
    let (odd, even): (Vec<u64>, Vec<u64>) = queues.partition(|queue| **queue % 2 == 1);
    !odd.is_empty() && !even.is_empty()
}

fn joined<T>(first: Result<T, String>, second: Result<(), String>) -> Result<T, String> {
    match (first, second) {
        (Err(first), Err(second)) => Err(format!("{first}; {second}")),
        (first, second) => second.and(first),
    }
}

fn reached(asked: &Asked) -> String {
    format!("the command reached its {} s", asked.limit.as_secs())
}

fn left(asked: &Asked, end: Instant) -> Result<Duration, String> {
    if let Some(signal) = INTERRUPT.recorded() {
        return Err(format!("signal {signal} arrived"));
    }
    let left = end.saturating_duration_since(Instant::now());
    match left.is_zero() {
        true => Err(reached(asked)),
        false => Ok(left),
    }
}

fn own(jobs: &[Job]) -> Option<Duration> {
    let timed = jobs.iter().find_map(|job| job.timed);
    timed.map(|(warm, seconds)| Duration::from_secs(warm + seconds) + SLACK)
}

fn allowed(asked: &Asked, end: Instant, jobs: &[Job]) -> Result<(Duration, String), String> {
    let left = left(asked, end)?;
    Ok(match own(jobs).filter(|own| *own < left) {
        Some(own) => (own, format!("a run of fio reached its {} s", own.as_secs())),
        None => (left, reached(asked)),
    })
}

impl Command<'_> {
    fn span(&self, drive: &Drive) -> u64 {
        self.asked.span.unwrap_or(drive.bytes)
    }

    fn cpus(&self, at: usize) -> &[u32] {
        let each = self.asked.cpus.len() / self.drives.len();
        &self.asked.cpus[at * each..(at + 1) * each]
    }

    fn parts(&self, point: Point) -> Vec<Part> {
        match (point.size, &self.split) {
            (None, Some(split)) if point.rate.is_some() => {
                let shares = split.shares.iter();
                shares
                    .map(|&(size, share)| (Some(size), plain(size), share))
                    .collect()
            }
            (None, Some(split)) => vec![(None, split.blocks.clone(), 100)],
            (size, _) => vec![(size, plain(size.unwrap_or(SIZE_LEAST)), 100)],
        }
    }

    fn fits(&self, word: Word) -> Result<(), String> {
        let most = self.cpus(0).len() as u64;
        let queues = match (self.asked.point, self.asked.condition) {
            (Some(point), _) => point.queues,
            (None, Condition::Sustained) => OVERWRITE_QUEUES.min(most),
            (None, _) => 1,
        };
        let doubled = most.checked_ilog2().map_or(0, |power| 1 << power);
        let queues = if word == Word::Sweep { doubled } else { queues };
        let apart = self.asked.point.filter(|_| self.asked.spdk.is_some());
        let apart = apart.map_or(1, |point| self.parts(point).len() as u64);
        if queues == 0 || queues * apart > most {
            return Err(format!(
                "--cpus gives a drive {most} processors for its {} queues",
                queues * apart
            ));
        }
        let shares = self.split.iter().flat_map(|split| &split.shares);
        let block = shares.map(|share| share.0.saturating_mul(SPLIT_REGION_PARTS));
        let block = block.fold(MIB, u64::max);
        for drive in &self.drives {
            let (path, span) = (&drive.path, self.span(drive));
            if span > drive.bytes {
                return Err(format!(
                    "the span of {span} bytes passes the {} of {path:?}",
                    drive.bytes
                ));
            }
            if span / queues / MIB * MIB < block {
                return Err(format!(
                    "the span gives one of {queues} queues under {block} bytes of {path:?}"
                ));
            }
            if self.asked.condition == Condition::Fresh && !drive.discards() {
                return Err(format!(
                    "{path:?} takes no discard, and fresh starts with one"
                ));
            }
        }
        self.sectors()?;
        let Some(point) = self.asked.point else {
            return Ok(());
        };
        let parts = self.parts(point);
        parts
            .iter()
            .try_for_each(|(_, _, share)| paced(point, *share).map(drop))
    }

    fn sectors(&self) -> Result<Vec<[u64; 3]>, String> {
        self.drives.iter().map(Drive::sectors).collect()
    }

    fn going(&self) -> Result<Duration, String> {
        left(self.asked, self.end)
    }

    fn ended(&self, arguments: &[String], own: Option<Duration>) -> Result<Output, String> {
        let left = self.going()?;
        let limit = own.map_or(left, |own| own.min(left));
        let mut child = measure_judge::launch(&self.asked.fio, arguments)?
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("fio does not start: {error}"))?;
        match process::captured_from(&mut child, limit, &INTERRUPT) {
            Ok(Ok(Some(output))) => Ok(output),
            Ok(Ok(None)) if limit == left => Err(format!("{} and killed fio", reached(self.asked))),
            Ok(Ok(None)) => Err(format!("fio ran past {} s and was killed", limit.as_secs())),
            Ok(Err(error)) => {
                let end = match child.kill().and_then(|()| child.wait()) {
                    Ok(_) => "it was killed".to_owned(),
                    Err(unended) => format!("it may still run: {unended}"),
                };
                Err(format!("fio's exit is not read ({error}), and {end}"))
            }
            Err(Interrupted(signal)) => Err(format!("signal {signal} arrived: fio was killed")),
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
        let spent_by_fio = || (self.host.moved)(&self.host.root).map_err(uncounted);
        let mut arguments = vec!["--output-format=json+".to_owned()];
        arguments.extend(jobs.iter().flat_map(Job::arguments));
        let before = self.sectors()?;
        if self.behind.take().is_some_and(|behind| behind != before) {
            return foreign("between two runs of fio".to_owned());
        }
        let (reaped, begun) = (spent_by_fio()?, Instant::now());
        let output = self.ended(&arguments, own(jobs))?;
        let (elapsed, spent, after) = (begun.elapsed(), spent_by_fio()?, self.sectors()?);
        if !output.status.success() {
            let said = String::from_utf8_lossy(&output.stderr);
            let first = said.lines().next().unwrap_or_default();
            return Err(format!("fio ended with {}: {first}", output.status));
        }
        self.drives
            .iter()
            .try_for_each(|drive| drive.unchanged(self.host))?;
        let mut moved = [0_u64; 2];
        let each = jobs.chunks(jobs.len() / self.drives.len());
        for ((before, after), jobs) in before.iter().zip(&after).zip(each) {
            let [read, written, trimmed] =
                [0, 1, 2].map(|at: usize| after[at].wrapping_sub(before[at]));
            moved = [
                moved[0].saturating_add(read),
                moved[1].saturating_add(written),
            ];
            let trims = jobs.iter().filter(|job| job.load == Load::Discard);
            let asked = trims.map(|job| job.region).sum::<u64>() / SECTOR_BYTES;
            if trimmed < asked {
                return Err(format!(
                    "the kernel counts {trimmed} discarded sectors of the {asked} asked"
                ));
            }
            if trimmed > asked {
                return foreign(format!(
                    "while fio ran: {trimmed} sectors discarded of {asked}"
                ));
            }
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
        self.behind.set(Some(after));
        Ok(read)
    }

    fn seats(&self) -> Result<&Seats<'_>, String> {
        let seats = self.seats.as_ref();
        seats.ok_or_else(|| "no drive takes SPDK's road".to_owned())
    }

    fn jobs(&self, road: Road, point: Point, timed: (u64, u64)) -> Result<Vec<Job>, String> {
        let (parts, mut jobs) = (self.parts(point), Vec::new());
        let width = point.queues as usize;
        for (at, drive) in self.drives.iter().enumerate() {
            let (word, apart) = match road {
                Road::Kernel => (drive.word().to_owned(), 0),
                Road::Spdk => (self.seats()?.word(at, drive), width),
            };
            for (part, (size, blocks, share)) in parts.iter().enumerate() {
                let unit = size.unwrap_or(MIB);
                jobs.push(Job {
                    name: format!(
                        "drive-{at}-{}",
                        size.map_or("split".to_owned(), |size| size.to_string())
                    ),
                    word: word.clone(),
                    load: point.load,
                    blocks: blocks.clone(),
                    depth: point.depth,
                    queues: point.queues,
                    region: self.span(drive) / point.queues / unit * unit,
                    timed: Some(timed),
                    rates: paced(point, *share)?,
                    cpus: self.cpus(at)[part * apart..][..width].to_vec(),
                });
            }
        }
        Ok(jobs)
    }

    fn read(
        &self,
        road: Road,
        (point, load_s): (Point, u64),
        jobs: &[Job],
        groups: &[Group],
    ) -> Vec<Rung> {
        let parts = self.parts(point);
        let rates = jobs[..parts.len()].iter().filter_map(|job| job.rates);
        let offered = rates.flatten().sum::<u64>() * point.queues;
        let each = self
            .drives
            .iter()
            .zip(groups.chunks(parts.len()))
            .enumerate();
        let split = self.split.as_ref().filter(|_| point.size.is_none());
        let each = each.map(|(at, (drive, groups))| {
            let own = &jobs[at * parts.len()..(at + 1) * parts.len()];
            let setting = Setting {
                road,
                load_ahead_s: load_s,
                offered_per_s: offered,
                device_in_flight: (road == Road::Kernel)
                    .then(|| self.device_in_flight(at, point, &parts)),
                region_bytes: own.iter().map(|job| job.region).min().unwrap_or(0),
            };
            rung(drive, point, &setting, split, &parts, groups)
        });
        each.collect()
    }

    fn rungs(&self, point: Point, timed: (u64, u64), load_s: u64) -> Result<Vec<Rung>, String> {
        let jobs = self.jobs(Road::Kernel, point, timed)?;
        let groups = self.ran(&jobs)?;
        Ok(self.read(Road::Kernel, (point, load_s + timed.0), &jobs, &groups))
    }

    fn buffers(&self, point: Point) -> u64 {
        let split = self.split.iter().flat_map(|split| &split.shares);
        let split = split.map(|share| share.0).max().unwrap_or(MIB);
        let parts = self.parts(point);
        let requests: u64 = parts.iter().map(|part| part.0.unwrap_or(split)).sum();
        let queues = point.queues * self.drives.len() as u64;
        requests.saturating_mul(queues * point.depth)
    }

    fn rungs_on(&mut self, road: Road, point: Point, load_s: u64) -> Result<Vec<Rung>, Stop> {
        if road == Road::Kernel {
            return Ok(self.rungs(point, RUNG_S, load_s)?);
        }
        let (jobs, buffers) = (self.jobs(road, point, RUNG_S)?, self.buffers(point));
        let (asked, end) = (self.asked, self.end);
        let allowed = || allowed(asked, end, &jobs);
        allowed()?;
        let seats = self.seats.as_mut();
        let seats = seats.ok_or_else(|| "no drive takes SPDK's road".to_owned())?;
        let groups = seats.run(&mut self.drives, &asked.fio, &jobs, buffers, allowed)?;
        Ok(self.read(road, (point, load_s + RUNG_S.0), &jobs, &groups))
    }

    fn handed_back(&mut self) -> Result<(), String> {
        if let Some(seats) = &mut self.seats
            && seats.release(&mut self.drives)?
        {
            self.behind.set(None);
            self.queues = self.mapped()?;
        }
        Ok(())
    }

    fn mapped(&self) -> Result<Vec<Vec<u64>>, String> {
        let drives = self.drives.iter().enumerate();
        drives
            .map(|(at, drive)| drive.queues(self.cpus(at)))
            .collect()
    }

    fn device_in_flight(&self, at: usize, point: Point, parts: &[Part]) -> u64 {
        let facts = &self.drives[at].facts;
        let commands = |size: u64| size.div_ceil(facts.command_bytes.max(1));
        let drawn = self.split.iter().flat_map(|split| &split.shares);
        let drawn: u64 = drawn.map(|(size, share)| commands(*size) * share).sum();
        // `each` is a request's mean count of device commands, in hundredths.
        let each = parts
            .iter()
            .map(|part| part.0.map_or(drawn, |size| 100 * commands(size)));
        let each = each.sum::<u64>() / parts.len() as u64;
        let mut asked = HashMap::<u64, u64>::new();
        for queue in self.queues[at].iter().take(point.queues as usize) {
            *asked.entry(*queue).or_default() += point.depth * parts.len() as u64;
        }
        let held = facts.queue_entries.saturating_sub(1).saturating_mul(100) / each.max(1);
        asked.values().map(|requests| *requests.min(&held)).sum()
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
            Job {
                name: format!("drive-{at}-{name}"),
                word: drive.word().to_owned(),
                load,
                blocks: plain(block),
                depth,
                queues: 1,
                region,
                timed: None,
                rates: None,
                cpus: self.cpus(at)[..1].to_vec(),
            }
        };
        self.ran(&self.drives.iter().enumerate().map(job).collect::<Vec<_>>())?;
        log.steps.push(format!(
            "{{\"step\": {}, \"ahead_of\": {}, \"seconds\": {:.3}}}",
            quoted(name),
            stated(ahead.map(|load| quoted(load.name()))),
            begun.elapsed().as_secs_f64()
        ));
        Ok(())
    }

    fn overwrites(&self, log: &mut Log, ahead: Option<Load>) -> Result<(), String> {
        let (runs_least, most) = self.host.overwrites;
        let runs_least = ahead.map_or(runs_least, |_| 0);
        let point = Point {
            load: Load::Overwrite,
            size: Some(SIZE_LEAST),
            depth: OVERWRITE_DEPTH,
            queues: OVERWRITE_QUEUES.min(self.cpus(0).len() as u64),
            rate: None,
        };
        let begun = Instant::now();
        let settling = overwritten((runs_least, most), || {
            let start = begun.elapsed();
            let rungs = self.rungs(point, (0, OVERWRITE_S), 0)?;
            Ok::<_, String>(Overwrite {
                start,
                end: begun.elapsed(),
                rates: rungs.iter().map(|rung| rung.bytes_per_s).collect(),
            })
        })?;
        let last = settling
            .rates
            .iter()
            .map(|rates| list(rates.map(|rate| rate.to_string())));
        log.steps.push(format!(
            "{{\"step\": \"overwrite\", \"ahead_of\": {}, \"seconds\": {:.3}, \"runs\": {}, \
             \"window_s\": {:.3}, \"settled\": {}, \"last_bytes_per_s\": {}}}",
            stated(ahead.map(|load| quoted(load.name()))),
            settling.took.as_secs_f64(),
            settling.runs,
            settling.window.as_secs_f64(),
            settling.settled,
            list(last)
        ));
        let seconds = settling.took.as_secs();
        let unsettled = format!("a drive has not settled in {seconds} s of overwrites");
        settling.settled.then_some(()).ok_or(unsettled)
    }

    fn conditioned(&self, log: &mut Log, ahead: Option<Load>) -> Result<(), String> {
        let condition = self.asked.condition;
        if condition == Condition::Fresh {
            self.whole(log, Step::Discard, ahead)?;
            return self.whole(log, Step::Fill, ahead);
        }
        if condition != Condition::AsFound && ahead.is_none()
            || condition == Condition::Preconditioned && self.roads().len() > 1
        {
            self.whole(log, Step::Pass, ahead)?;
            self.whole(log, Step::Pass, ahead)?;
        }
        match condition {
            Condition::Sustained => self.overwrites(log, ahead),
            _ => Ok(()),
        }
    }

    fn again(&mut self, climb: &mut Climb, (depth, queues): (u64, u64)) -> Result<u64, Stop> {
        let point = Point {
            load: climb.load,
            size: climb.size,
            depth,
            queues,
            rate: None,
        };
        let ahead = climb.rungs.iter().rev();
        let ahead = ahead.take_while(|rung| rung.in_flight() >= depth * queues);
        let load_s = ahead.count() as u64 * (RUNG_S.0 + RUNG_S.1);
        climb
            .rungs
            .extend(self.rungs_on(climb.road, point, load_s)?);
        Ok(climb.rungs.last().map_or(0, |rung| rung.bytes_per_s))
    }

    fn climb(&mut self, climb: &mut Climb) -> Result<(), Stop> {
        let (processors, mapped) = (self.cpus(0).len() as u64, self.queues[0].clone());
        let (road, given) = (climb.road, Cell::new(false));
        let limits = match road {
            Road::Kernel => Limits::from(processors),
            Road::Spdk => self.seats()?.limits(processors),
        };
        let both_halves = |queues: u64| match road {
            Road::Kernel => of_both_halves(mapped.iter().take(queues as usize)),
            Road::Spdk => given.get(),
        };
        let bound = climbed(limits, both_halves, |depth, queues| {
            let rate = self.again(climb, (depth, queues))?;
            let last = climb.rungs.last();
            given.set(last.is_some_and(|rung| of_both_halves(rung.queue_ids.iter())));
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
            .filter(|rung| holds(held, rung.bytes_per_s));
        let mut leaner: Vec<_> = near.map(|rung| (rung.in_flight(), rung.shape)).collect();
        leaner.retain(|rung| rung.0 < flight);
        leaner.sort_unstable();
        leaner.dedup();
        for (_, shape) in leaner {
            if holds(held, self.again(climb, shape)?) {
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

    fn swept(&mut self, log: &mut Log) -> Result<(), String> {
        let sizes = (0..=8).map(|double| Some(SIZE_LEAST << double));
        let sizes: Vec<_> = sizes.chain(self.split.as_ref().map(|_| None)).collect();
        for load in Load::CLIMBED {
            for &road in self.roads() {
                if road == Road::Spdk && self.refused() {
                    continue;
                }
                if load != Load::Read {
                    self.conditioned(log, Some(load))?;
                }
                let mut ended = Ok(());
                for &size in &sizes {
                    let mut climb = Climb {
                        road,
                        load,
                        size,
                        bound: Bound::Cut,
                        held: None,
                        pages: None,
                        rungs: Vec::new(),
                    };
                    ended = match self.climb(&mut climb) {
                        Err(Stop::Pages { needed, free }) => {
                            climb.bound = Bound::Unsettled("memory");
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
        match (open.count(), self.roads()) {
            (0, _) => Ok(()),
            (open, [_]) => Err(format!("{open} climbs read unsettled and hold no ceiling")),
            (open, _) => Err(format!(
                "{open} loads and sizes hold no ceiling on both roads"
            )),
        }
    }

    fn worked(&mut self, word: Word, log: &mut Log) -> Result<(), String> {
        self.released()?;
        self.conditioned(log, None)?;
        if let Some(point) = self.asked.point {
            let read = self
                .rungs_on(self.roads()[0], point, 0)
                .map(|rungs| log.rungs = rungs)
                .map_err(String::from);
            joined(read, self.handed_back())?;
        }
        if word == Word::Sweep {
            self.swept(log)?;
        }
        self.going().map(drop)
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
        let own = climbs.iter().filter(|climb| climb.pairs(first));
        let mut roads: Vec<String> = own.map(Climb::summary).collect();
        if self.kept_from_spdk(climbs, first) {
            roads.push("{\"road\": \"spdk\", \"bound\": \"none\"}".to_owned());
        }
        format!(
            "{{\"load\": {}, \"size\": {}, \"road\": {}, \"ceiling\": {}, \"roads\": {}}}",
            quoted(first.load.name()),
            sized(first.size),
            stated(better.map(|climb| quoted(climb.road.name()))),
            stated(better.and_then(Climb::ceiling)),
            list(roads)
        )
    }

    fn text(&self, head: &str, log: &Log, refusal: Option<&String>) -> String {
        let drives = self.drives.iter().enumerate().map(|(at, drive)| {
            let (facts, span) = (&drive.facts, self.span(drive));
            let seat = self.seats.as_ref().map(|seats| seats.drive_text(at));
            let queues = self.cpus(at).iter().zip(&self.queues[at]);
            let queues = queues.map(|(cpu, queue)| format!("[{cpu}, {queue}]"));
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
                list(queues),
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
             \"condition\": {{\"name\": {}, \"steps\": {}}}, \"ceilings\": {}, \"climbs\": {}, \
             \"rungs\": {}, \"refusal\": {}, \"exit\": {}}}\n",
            list(drives),
            stated(self.seats.as_ref().map(Seats::text)),
            stated(split),
            quoted(self.asked.condition.name()),
            list(log.steps.iter().cloned()),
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

    fn bound(&self) -> &'static str {
        match self.bound {
            Bound::Drive => "drive",
            Bound::Unsettled(_) => "unsettled",
            Bound::Cut => "cut",
        }
    }

    fn summary(&self) -> String {
        let reached = self.reached();
        format!(
            "{{\"road\": {}, \"bound\": {}, \"bytes_per_s\": {}, \"p99_ns\": {}}}",
            quoted(self.road.name()),
            quoted(self.bound()),
            stated(reached.map(|reached| reached.bytes_per_s)),
            stated(reached.map(|reached| reached.p99_ns))
        )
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
                    .filter(|rung| holds(best, rung.bytes_per_s));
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
             \"pages\": {}, \"ceiling\": {}, \"held_rung\": {}, \"best_rung\": {}, \
             \"least_in_flight\": {}, \"rungs\": {}}}",
            quoted(self.road.name()),
            quoted(self.load.name()),
            sized(self.size),
            quoted(self.bound()),
            stated(ran_out),
            stated(pages),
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
) -> Rung {
    let asked = point.load.percents();
    let side = |at: usize, side: &Side| {
        let [half, most, last] = [50, 90, 99].map(|percent| stated(side.percentile_ns(percent)));
        let text = format!(
            "{{\"requests\": {}, \"ran_ms\": {}, \"requests_per_s\": {}, \"bytes_per_s\": {}, \"p50_ns\": {half}, \"p90_ns\": {most}, \
             \"p99_ns\": {last}}}",
            side.requests, side.ran_ms, side.requests_per_s, side.bytes_per_s
        );
        stated((asked[at] > 0).then_some(text))
    };
    let part = |((size, ..), group): (&Part, &Group)| {
        let levels = group.depth_levels.iter();
        let levels = levels.map(|(level, share)| format!("{}: {share}", quoted(level)));
        format!(
            "{{\"size\": {}, \"read\": {}, \"write\": {}, \"depth_levels\": {{{}}}}}",
            sized(*size),
            side(0, &group.sides[0]),
            side(1, &group.sides[1]),
            levels.collect::<Vec<_>>().join(", ")
        )
    };
    let pooled = |at: usize| Side::joined(groups.iter().map(|group| &group.sides[at]));
    let (read, write) = (pooled(0), pooled(1));
    let bytes_per_s = read.bytes_per_s.saturating_add(write.bytes_per_s);
    let moved = groups.iter().map(|group| {
        let [read, write, _] = &group.sides;
        read.bytes_per_s.saturating_add(write.bytes_per_s)
    });
    let moved: Vec<u64> = moved.collect();
    let rates = format!(
        "\"requests_per_s\": {}, \"bytes_per_s\": {bytes_per_s}, \"payload_bytes_per_s\": {}",
        read.requests_per_s.saturating_add(write.requests_per_s),
        stated(split.map(|split| split.payload(&moved)))
    );
    let pacing = point.rate.map(|rate| {
        format!(
            "{{\"form\": \"linear\", \"asked_per_s\": {rate}, \"offered_per_s\": {}}}",
            setting.offered_per_s
        )
    });
    let queue_ids: Vec<u64> = groups
        .iter()
        .flat_map(|group| &group.queue_ids)
        .copied()
        .collect();
    let given = (setting.road == Road::Spdk).then(|| list(queue_ids.iter().map(u64::to_string)));
    let every = Side::joined([&read, &write].into_iter());
    let share: f64 = groups.iter().map(|group| group.processor_percent).sum();
    let text = format!(
        "{{\"road\": {}, \"serial\": {}, \"nsid\": {}, \"load\": {}, \"size\": {}, \"depth\": {}, \
         \"queues\": {}, \"queue_ids\": {}, \"region_bytes\": {}, \"asked_in_flight\": {}, \
         \"device_in_flight\": {}, \"load_ahead_s\": {}, \"pacing\": {}, {rates}, \"read\": {}, \
         \"write\": {}, \"processor_percent\": {share:.2}, \"parts\": {}}}",
        quoted(setting.road.name()),
        quoted(&drive.facts.serial),
        drive.facts.nsid,
        quoted(point.load.name()),
        sized(point.size),
        point.depth,
        point.queues,
        stated(given),
        setting.region_bytes,
        point.depth * point.queues * parts.len() as u64,
        stated(setting.device_in_flight),
        setting.load_ahead_s,
        stated(pacing),
        side(0, &read),
        side(1, &write),
        list(parts.iter().zip(groups).map(part))
    );
    Rung {
        shape: (point.depth, point.queues),
        bytes_per_s,
        p99_ns: every.percentile_ns(99).unwrap_or(u64::MAX),
        queue_ids,
        rates,
        text,
    }
}

fn admitted<'c>(
    host: &'c Host,
    word: Word,
    asked: &'c Asked,
    end: Instant,
) -> Result<Command<'c>, String> {
    let status = host.line("proc/self/status")?;
    let allowed = status
        .lines()
        .find_map(|line| line.strip_prefix("Cpus_allowed_list:"));
    let allowed = allowed.and_then(|list| processors(list.trim()));
    let allowed = allowed.ok_or("the command's own processors do not read")?;
    if let Some(cpu) = asked.cpus.iter().find(|cpu| !allowed.contains(cpu)) {
        return Err(format!(
            "--cpus names {cpu}, on which the command may not run"
        ));
    }
    let split = asked.workload.as_ref().map(|path| {
        let read = input::file(path, WORKLOAD_MAX_BYTES).and_then(|bytes| Split::of(&bytes));
        read.map_err(|reason| format!("--workload {path:?}: {reason}"))
    });
    let split = split.transpose()?;
    let drives = asked
        .drives
        .iter()
        .map(|(path, serial)| Drive::marked(host, path, serial, end));
    let mut command = Command {
        host,
        asked,
        drives: drives.collect::<Result<_, _>>()?,
        queues: Vec::new(),
        split,
        seats: None,
        end,
        behind: Cell::new(None),
    };
    command.fits(word)?;
    command.queues = command.mapped()?;
    measure_judge::launch(&asked.fio, &[])?;
    (host.program)(Path::new(&asked.fio))?;
    host.line("proc/self/io")?;
    if let Some(spdk) = &asked.spdk {
        let seats = Seats::admitted(host, spdk, &command.drives, &INTERRUPT)?;
        if let Some(point) = asked.point {
            seats.grants(point.queues * command.parts(point).len() as u64)?;
            seats.memory_mib(command.buffers(point))?;
        }
        command.seats = Some(seats);
    }
    Ok(command)
}

fn kept(mut record: &File, directory: &File, path: &Path, text: &str) -> io::Result<()> {
    record.write_all(text.as_bytes())?;
    record.sync_all()?;
    directory.sync_all()?;
    let (made, named) = (record.metadata()?, fs::symlink_metadata(path)?);
    match (made.dev(), made.ino()) == (named.dev(), named.ino()) {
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
    let image = fs::read(host.root.join("proc/self/exe")).map(|image| sha256::hex(&image));
    let image = image.map_err(|error| format!("the tools' program does not read: {error}"))?;
    let boot = hardware_host::boot_id(&host.root.join("proc/sys/kernel/random/boot_id"));
    let boot = boot.as_ref().and_then(|boot| boot.to_str());
    let head = format!(
        "\"word\": {}, \"tools_sha256\": {}, \"instance_type\": {}, \"boot_id\": {}",
        quoted(word.name()),
        quoted(&image),
        quoted(&host.line("sys/devices/virtual/dmi/id/product_name")?),
        quoted(boot.ok_or("the kernel's boot_id does not read")?)
    );
    let named = |error: io::Error| format!("--record {:?}: {error}", asked.record);
    let parent = asked.record.parent();
    let parent = parent.filter(|parent| !parent.as_os_str().is_empty());
    let directory = File::open(parent.unwrap_or(Path::new("."))).map_err(named)?;
    directory.sync_all().map_err(named)?;
    let record = measure_judge::fresh(&asked.record, false).map_err(named)?;
    let mut log = Log::default();
    let worked = command.worked(word, &mut log);
    let text = command.text(&head, &log, worked.as_ref().err());
    let written = kept(&record, &directory, &asked.record, &text).map_err(|error| {
        let emptied = worked.is_err() || record.set_len(0).is_ok();
        let left = if emptied {
            ""
        } else {
            ", and it may still read exit 0"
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
mod tests;
