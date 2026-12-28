//! Attributing the child-sector increase to fio requires fio to be the only child the process reaps
//! during the `Command::ran` measurement.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;
use std::process::{Output, Stdio};
use std::time::{Duration, Instant};

use super::super::NAME;
use super::super::run::{helped, said};
use super::asked::{self, Asked, Condition, MIB, Point, SIZE_LEAST, Word, processors};
use super::climb::{
    Bound, Limits, OVERWRITE_S, Overwrite, Reached, better, climbed, least_in_flight, overwritten,
};
use super::drive::{Drive, Facts, Host};
use super::rung::{Group, Job, Load, Options, Side, groups};
use super::spdk::{Seats, Stop};
use super::split::Split;
use crate::measure::input;
use crate::measure::sha256;
use crate::measure::tape::quoted;
use crate::process::{self, INTERRUPT, Interrupted};
use crate::tools::measure_judge;

const SECTOR_BYTES: u64 = 512;
const WORKLOAD_MAX_BYTES: u64 = 1 << 20;
const SLACK: Duration = Duration::from_secs(30);
const RUNG_S: (u64, u64) = (2, 10);
const _: () = assert!(3 * (RUNG_S.0 + RUNG_S.1) >= 30);
const PASS: (u64, u64) = (131_072, 32);
const OVERWRITE_QUEUES: u64 = 4;
const OVERWRITE_DEPTH: u64 = 32;

type Part = (Option<u64>, Options, u64);

struct Command<'c> {
    host: &'c Host,
    asked: &'c Asked,
    drives: Vec<Drive>,
    queues: Vec<Vec<u64>>,
    split: Option<Split>,
    seats: Option<Seats<'c>>,
    end: Instant,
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
    in_flight: u64,
    bytes_per_s: u64,
    p99_ns: u64,
    queue_ids: Vec<u64>,
    rates: String,
    text: String,
}

struct Climb {
    road: Road,
    load: Load,
    size: Option<u64>,
    bound: Bound,
    pages: Option<[u64; 2]>,
    rungs: Vec<Rung>,
}

fn list(items: impl IntoIterator<Item = String>) -> String {
    format!("[{}]", items.into_iter().collect::<Vec<_>>().join(", "))
}

fn stated<T: ToString>(value: Option<T>) -> String {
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

fn allowed(asked: &Asked, end: Instant, jobs: &[Job]) -> Result<(Duration, String), String> {
    if let Some(signal) = INTERRUPT.recorded() {
        return Err(format!("signal {signal} arrived ahead of a run of fio"));
    }
    let left = end.saturating_duration_since(Instant::now());
    let reached = format!("the command reached its {} s", asked.limit.as_secs());
    if left.is_zero() {
        return Err(reached);
    }
    let own = jobs.iter().find_map(|job| job.timed);
    let own = own.map(|(warm, seconds)| Duration::from_secs(warm + seconds) + SLACK);
    Ok(match own.filter(|own| *own < left) {
        Some(own) => (own, format!("a run of fio reached its {} s", own.as_secs())),
        None => (left, reached),
    })
}

impl Command<'_> {
    fn span(&self, drive: &Drive) -> u64 {
        self.asked.span.unwrap_or(drive.bytes / MIB * MIB)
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

    fn fits(&self) -> Result<(), String> {
        let most = self.cpus(0).len() as u64;
        let queues = self.asked.point.map_or(most, |point| point.queues);
        if most == 0 || queues > most {
            return Err(format!(
                "--cpus gives a drive {most} processors for its {queues} queues"
            ));
        }
        let shares = self.split.iter().flat_map(|split| &split.shares);
        let block = shares.map(|share| share.0).fold(MIB, u64::max);
        for drive in &self.drives {
            let (path, span) = (&drive.path, self.span(drive));
            if span > drive.bytes || span / most / MIB * MIB < block {
                return Err(format!(
                    "the span of {span} bytes passes the {} of {path:?} or gives one of {most} \
                     queues under {block}",
                    drive.bytes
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

    fn sectors(&self) -> Result<[u64; 2], String> {
        self.drives
            .iter()
            .try_fold([0_u64; 2], |[moved, trimmed], drive| {
                let [more, further] = drive.sectors()?;
                Ok([moved.wrapping_add(more), trimmed.wrapping_add(further)])
            })
    }

    fn ended(&self, jobs: &[Job]) -> Result<Output, String> {
        let (limit, reached) = allowed(self.asked, self.end, jobs)?;
        let mut arguments = vec!["--output-format=json+".to_owned()];
        arguments.extend(jobs.iter().flat_map(Job::arguments));
        let child = measure_judge::launch(&self.asked.fio, &arguments)?
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("fio does not start: {error}"))?;
        match process::captured_within(child, limit, &INTERRUPT) {
            Ok(Ok(Some(output))) => Ok(output),
            Ok(Ok(None)) => Err(format!("{reached} and killed fio")),
            Ok(Err(error)) => Err(format!("fio's exit is not read, and it may run: {error}")),
            Err(Interrupted(signal)) => Err(format!("signal {signal} arrived: fio was killed")),
        }
    }

    fn ran(&self, jobs: &[Job]) -> Result<Vec<Group>, String> {
        let uncounted = |error: io::Error| format!("fio's own sectors are not read: {error}");
        let own = || (self.host.moved)(&self.host.root).map_err(uncounted);
        let (before, reaped) = (self.sectors()?, own()?);
        let output = self.ended(jobs)?;
        let own = own()?.saturating_sub(reaped);
        let after = self.sectors()?;
        if !output.status.success() {
            let said = String::from_utf8_lossy(&output.stderr);
            let first = said.lines().next().unwrap_or_default();
            return Err(format!("fio ended with {}: {first}", output.status));
        }
        self.drives
            .iter()
            .try_for_each(|drive| drive.unchanged(self.host))?;
        let trims = jobs.iter().filter(|job| job.load == Load::Discard);
        let trimmed = trims.map(|job| job.region).sum::<u64>() / SECTOR_BYTES;
        let [moved, discarded] = [0, 1].map(|at: usize| after[at].wrapping_sub(before[at]));
        if moved > own || discarded > trimmed {
            return Err(format!(
                "another program used the drive while fio ran: the kernel counts {moved} sectors \
                 moved and {discarded} discarded, and fio's own are {own} and {trimmed}"
            ));
        }
        groups(&output.stdout, jobs)
    }

    fn jobs(&self, road: Road, point: Point, timed: (u64, u64)) -> Result<Vec<Job>, String> {
        let (parts, mut jobs) = (self.parts(point), Vec::new());
        for (at, drive) in self.drives.iter().enumerate() {
            let word = match (road, &self.seats) {
                (Road::Spdk, Some(seats)) => seats.word(at, drive),
                _ => drive.word.clone(),
            };
            for (size, blocks, share) in &parts {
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
                    region: self.span(drive) / point.queues / MIB * MIB,
                    timed: Some(timed),
                    rates: paced(point, *share)?,
                    cpus: self.cpus(at)[..point.queues as usize].to_vec(),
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
            let held = match (road, &self.seats) {
                (Road::Spdk, Some(seats)) => {
                    seats.in_flight(at, point.depth) * point.queues * parts.len() as u64
                }
                _ => self.device_in_flight(at, point, parts.len()),
            };
            let measured = (point, load_s, offered, held);
            rung(road, &drive.facts, measured, split, &parts, groups)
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

    fn released(&mut self) -> Result<(), String> {
        let Some(seats) = &mut self.seats else {
            return Ok(());
        };
        seats.release(&mut self.drives)?;
        self.queues = self.mapped()?;
        Ok(())
    }

    fn mapped(&self) -> Result<Vec<Vec<u64>>, String> {
        let drives = self.drives.iter().enumerate();
        drives
            .map(|(at, drive)| drive.queues(self.cpus(at)))
            .collect()
    }

    fn device_in_flight(&self, at: usize, point: Point, parts: usize) -> u64 {
        let mut asked = HashMap::<u64, u64>::new();
        for queue in self.queues[at].iter().take(point.queues as usize) {
            *asked.entry(*queue).or_default() += point.depth * parts as u64;
        }
        let entries = self.drives[at].facts.queue_entries;
        asked.values().map(|requests| *requests.min(&entries)).sum()
    }

    fn whole(&self, log: &mut Log, step: &str, ahead: Option<Load>) -> Result<(), String> {
        let begun = Instant::now();
        let job = |(at, drive): (usize, &Drive)| {
            let (load, block, depth, region) = match step {
                "discard" => (Load::Discard, drive.bytes, 1, drive.bytes),
                "fill" => (Load::Write, PASS.0, PASS.1, self.span(drive)),
                _ => (Load::Write, PASS.0, PASS.1, drive.bytes),
            };
            Job {
                name: format!("drive-{at}-{step}"),
                word: drive.word.clone(),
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
            quoted(step),
            stated(ahead.map(|load| quoted(load.name()))),
            begun.elapsed().as_secs_f64()
        ));
        Ok(())
    }

    fn overwrites(&self, log: &mut Log, ahead: Option<Load>) -> Result<(), String> {
        let (least, most) = self.host.overwrites;
        let least = ahead.map_or(least, |_| Duration::ZERO);
        let point = Point {
            load: Load::Overwrite,
            size: Some(SIZE_LEAST),
            depth: OVERWRITE_DEPTH,
            queues: OVERWRITE_QUEUES.min(self.cpus(0).len() as u64),
            rate: None,
        };
        let begun = Instant::now();
        let settling = overwritten((least, most), || {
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
            self.whole(log, "discard", ahead)?;
            return self.whole(log, "fill", ahead);
        }
        if condition != Condition::AsFound && ahead.is_none() {
            self.whole(log, "pass", ahead)?;
            self.whole(log, "pass", ahead)?;
        }
        match condition {
            Condition::Sustained => self.overwrites(log, ahead),
            _ => Ok(()),
        }
    }

    fn climb(
        &mut self,
        log: &mut Log,
        road: Road,
        (load, size): (Load, Option<u64>),
    ) -> Result<(), String> {
        let processors = self.cpus(0).len() as u64;
        let limits = match (road, &self.seats) {
            (Road::Spdk, Some(seats)) => seats.limits(processors),
            _ => Limits::from(processors),
        };
        let (rungs, mapped) = (RefCell::new(Vec::<Rung>::new()), self.queues[0].clone());
        let both_halves = |queues: u64| match road {
            Road::Kernel => of_both_halves(mapped.iter().take(queues as usize)),
            Road::Spdk => {
                let rungs = rungs.borrow();
                rungs
                    .last()
                    .is_some_and(|rung| of_both_halves(rung.queue_ids.iter()))
            }
        };
        let ended = climbed(limits, both_halves, |depth, queues| {
            let point = Point {
                load,
                size,
                depth,
                queues,
                rate: None,
            };
            let ahead = |rungs: &[Rung]| {
                let ahead = rungs.iter().rev();
                ahead
                    .take_while(|rung| rung.in_flight >= depth * queues)
                    .count()
            };
            let load_s = ahead(&rungs.borrow()) as u64 * (RUNG_S.0 + RUNG_S.1);
            let read = self.rungs_on(road, point, load_s)?;
            let rate = read.last().map_or(0, |rung| rung.bytes_per_s);
            rungs.borrow_mut().extend(read);
            Ok::<_, Stop>(rate)
        });
        let (bound, pages, ended) = match ended {
            Ok(bound) => (bound, None, Ok(())),
            Err(Stop::Pages { needed, free }) => {
                (Bound::Unsettled("memory"), Some([needed, free]), Ok(()))
            }
            Err(Stop::Refused(_)) if self.seats.as_ref().is_some_and(|seats| !seats.alone()) => {
                return Ok(());
            }
            Err(stop) => (Bound::Cut, None, Err(String::from(stop))),
        };
        log.climbs.push(Climb {
            road,
            load,
            size,
            bound,
            pages,
            rungs: rungs.into_inner(),
        });
        ended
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
                    ended = self.climb(log, road, (load, size));
                    if ended.is_err() || (road == Road::Spdk && self.refused()) {
                        break;
                    }
                }
                joined(ended, self.released())?;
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
        self.conditioned(log, None)?;
        if let Some(point) = self.asked.point {
            let read = self
                .rungs_on(self.roads()[0], point, 0)
                .map_err(String::from);
            log.rungs = joined(read, self.released())?;
        }
        match word {
            Word::Sweep => self.swept(log),
            Word::Point | Word::Condition => Ok(()),
        }
    }

    fn firsts<'l>(&self, climbs: &'l [Climb]) -> impl Iterator<Item = &'l Climb> {
        let road = self.roads()[0];
        climbs.iter().filter(move |climb| climb.road == road)
    }

    fn better<'l>(&self, climbs: &'l [Climb], first: &Climb) -> Option<&'l Climb> {
        let climbs: Vec<_> = climbs.iter().filter(|climb| climb.pairs(first)).collect();
        let reached: Option<Vec<_>> = climbs.iter().map(|climb| climb.reached()).collect();
        let roads = self.roads().len();
        let open = if self.refused() { 1 } else { roads };
        let reached = reached.filter(|reached| reached.len() == open)?;
        better(&reached).map(|at| climbs[at])
    }

    fn ceiling(&self, climbs: &[Climb], first: &Climb) -> String {
        let better = self.better(climbs, first);
        let own = climbs.iter().filter(|climb| climb.pairs(first));
        let mut roads: Vec<String> = own.map(Climb::summary).collect();
        if self.refused() {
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
                 \"queue_entries\": {}, \"processor_queues\": {}, \"span_bytes\": {span}, \
                 \"spdk\": {}}}",
                quoted(&drive.path),
                quoted(&facts.serial),
                facts.nsid,
                drive.bytes,
                quoted(&facts.write_cache),
                facts.queue_entries,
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

struct Marks {
    best: Option<usize>,
    held: Option<usize>,
    least: Option<u64>,
}

impl Climb {
    fn pairs(&self, other: &Climb) -> bool {
        (self.load, self.size) == (other.load, other.size)
    }

    fn marks(&self) -> Marks {
        let rungs = self.rungs.iter();
        let read: Vec<_> = rungs
            .map(|rung| (rung.in_flight, rung.bytes_per_s))
            .collect();
        let best = (0..read.len()).max_by_key(|at| read[*at].1);
        let held = read
            .len()
            .checked_sub(1)
            .filter(|_| self.bound == Bound::Drive);
        let least = held
            .or(best)
            .and_then(|at| least_in_flight(&read, read[at].1));
        Marks { best, held, least }
    }

    fn reached(&self) -> Option<Reached> {
        let marks = self.marks();
        let rung = &self.rungs[marks.held.or(marks.best)?];
        Some(Reached {
            bound: self.bound,
            bytes_per_s: rung.bytes_per_s,
            p99_ns: rung.p99_ns,
        })
    }

    fn ceiling(&self) -> Option<String> {
        let held = self.marks().held;
        held.map(|at| format!("{{{}}}", self.rungs[at].rates))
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
        let marks = self.marks();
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
            stated(marks.held),
            stated(marks.best),
            stated(marks.least),
            list(self.rungs.iter().map(|rung| rung.text.clone()))
        )
    }
}

fn rung(
    road: Road,
    facts: &Facts,
    (point, load_s, offered, held): (Point, u64, u64, u64),
    split: Option<&Split>,
    parts: &[Part],
    groups: &[Group],
) -> Rung {
    let asked = point.load.percents();
    let side = |at: usize, side: &Side| {
        let [half, most, last] = [50, 90, 99].map(|percent| stated(side.percentile_ns(percent)));
        let text = format!(
            "{{\"requests_per_s\": {}, \"bytes_per_s\": {}, \"p50_ns\": {half}, \"p90_ns\": {most}, \
             \"p99_ns\": {last}}}",
            side.requests_per_s, side.bytes_per_s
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
    let rates = format!(
        "\"requests_per_s\": {}, \"bytes_per_s\": {bytes_per_s}, \"payload_bytes_per_s\": {}",
        read.requests_per_s.saturating_add(write.requests_per_s),
        stated(split.map(|split| split.payload(bytes_per_s)))
    );
    let pacing = point.rate.map(|rate| {
        format!("{{\"form\": \"linear\", \"asked_per_s\": {rate}, \"offered_per_s\": {offered}}}")
    });
    let queue_ids: Vec<u64> = groups
        .iter()
        .flat_map(|group| &group.queue_ids)
        .copied()
        .collect();
    let given = (road == Road::Spdk).then(|| list(queue_ids.iter().map(u64::to_string)));
    let every = Side::joined([&read, &write].into_iter());
    let share: f64 = groups.iter().map(|group| group.processor_percent).sum();
    let text = format!(
        "{{\"road\": {}, \"serial\": {}, \"nsid\": {}, \"load\": {}, \"size\": {}, \"depth\": {}, \
         \"queues\": {}, \"queue_ids\": {}, \"asked_in_flight\": {}, \"device_in_flight\": {held}, \
         \"load_ahead_s\": {load_s}, \"pacing\": {}, {rates}, \"read\": {}, \"write\": {}, \
         \"processor_percent\": {share:.2}, \"parts\": {}}}",
        quoted(road.name()),
        quoted(&facts.serial),
        facts.nsid,
        quoted(point.load.name()),
        sized(point.size),
        point.depth,
        point.queues,
        stated(given),
        point.depth * point.queues * parts.len() as u64,
        stated(pacing),
        side(0, &read),
        side(1, &write),
        list(parts.iter().zip(groups).map(part))
    );
    Rung {
        in_flight: point.depth * point.queues,
        bytes_per_s,
        p99_ns: every.percentile_ns(99).unwrap_or(u64::MAX),
        queue_ids,
        rates,
        text,
    }
}

fn admitted<'c>(host: &'c Host, asked: &'c Asked, end: Instant) -> Result<Command<'c>, String> {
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
    measure_judge::launch(&asked.fio, &[])?;
    measure_judge::kernel_form(Path::new(&asked.fio))?;
    let split = asked.workload.as_ref().map(|path| {
        let read = input::file(path, WORKLOAD_MAX_BYTES).and_then(|bytes| Split::of(&bytes));
        read.map_err(|reason| format!("--workload {path:?}: {reason}"))
    });
    let split = split.transpose()?;
    let drives = asked
        .drives
        .iter()
        .map(|(path, serial)| Drive::marked(host, path, serial));
    let mut command = Command {
        host,
        asked,
        drives: drives.collect::<Result<_, _>>()?,
        queues: Vec::new(),
        split,
        seats: None,
        end,
    };
    command.fits()?;
    command.queues = command.mapped()?;
    if let Some(spdk) = &asked.spdk {
        let seats = Seats::admitted(host, spdk, &command.drives, &INTERRUPT)?;
        if let Some(point) = asked.point {
            seats.grants(point.queues * command.parts(point).len() as u64)?;
        }
        command.seats = Some(seats);
    }
    Ok(command)
}

fn kept(mut record: File, path: &Path, text: &str) -> io::Result<()> {
    record.write_all(text.as_bytes())?;
    record.sync_all()?;
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty());
    File::open(parent.unwrap_or(Path::new(".")))?.sync_all()
}

fn done(host: &Host, word: Word, asked: &Asked, begun: Instant) -> Result<(), String> {
    let end = begun.checked_add(asked.limit);
    let mut command = admitted(host, asked, end.ok_or("the clock cannot hold --limit-s")?)?;
    let image = fs::read(host.root.join("proc/self/exe"));
    let image = image.map_err(|error| format!("the tools' program does not read: {error}"))?;
    let head = format!(
        "\"word\": {}, \"tools_sha256\": {}, \"instance_type\": {}, \"boot_id\": {}",
        quoted(word.name()),
        quoted(&sha256::hex(&image)),
        quoted(&host.line("sys/devices/virtual/dmi/id/product_name")?),
        quoted(&host.line("proc/sys/kernel/random/boot_id")?)
    );
    let named = |error: io::Error| format!("--record {:?}: {error}", asked.record);
    let record = measure_judge::fresh(&asked.record, false).map_err(named)?;
    let mut log = Log::default();
    let worked = command.worked(word, &mut log);
    let text = command.text(&head, &log, worked.as_ref().err());
    let written = kept(record, &asked.record, &text).map_err(named);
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
