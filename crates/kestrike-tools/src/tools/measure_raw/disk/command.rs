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
use super::asked::{self, Asked, Condition, Length, MIB, Point, SIZE_LEAST, Word, processors};
use super::climb::{Bound, OVERWRITE_S, Overwrite, climbed, least_in_flight, overwritten};
use super::drive::{Drive, Facts, Host};
use super::rung::{Behind, Group, Job, Load, Options, ROUNDING_MS, Side, groups};
use super::split::Split;
use crate::hardware_host::{self, Clocks, System};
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
const COUNTED_LEAST_MS: u64 = 5_000;
const ROUNDED_WITHIN: f64 = 0.01;
const TOGETHER: u64 = 9;
const LOOK: Duration = Duration::from_millis(50);
const _: () = assert!(3 * (RUNG_S.0 + RUNG_S.1) >= 30);
const PASS: (u64, u64) = (131_072, 32);
const OVERWRITE_QUEUES: u64 = 4;
const OVERWRITE_DEPTH: u64 = 32;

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
    end: Instant,
    behind: Cell<Option<Vec<[u64; 3]>>>,
    spawned_us: Cell<Option<u64>>,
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
    in_flight: u64,
    requests_per_s: u64,
    bytes_per_s: u64,
    payload_bytes_per_s: Option<u64>,
    ran_ms: u64,
    rates: String,
    text: String,
}

struct Climb {
    load: Load,
    size: Option<u64>,
    bound: Bound,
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

fn now_us() -> Result<u64, String> {
    let now = System.monotonic_ns();
    let now = now.map_err(|error| format!("the monotonic clock is not read: {error}"))?;
    Ok(now / 1_000)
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
        let queues = if word == Word::Sweep { most } else { queues };
        if queues == 0 || queues > most {
            return Err(format!(
                "--cpus gives a drive {most} processors for its {queues} queues"
            ));
        }
        let shares = self.split.iter().flat_map(|split| &split.shares);
        let block = shares.map(|share| share.0).fold(MIB, u64::max);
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
        let left = self.end.saturating_duration_since(Instant::now());
        let end_us = now_us()?.saturating_add(left.as_micros() as u64);
        if point.start_at_us.is_some_and(|start| start >= end_us) {
            return Err("--start-at-us stands at or behind the end of --limit-s".to_owned());
        }
        self.jobs(point, RUNG_S).map(drop)
    }

    fn sectors(&self) -> Result<Vec<[u64; 3]>, String> {
        self.drives.iter().map(Drive::sectors).collect()
    }

    fn going(&self) -> Result<Duration, String> {
        if let Some(signal) = INTERRUPT.recorded() {
            return Err(format!("signal {signal} arrived"));
        }
        let left = self.end.saturating_duration_since(Instant::now());
        match left.is_zero() {
            true => Err(self.reached()),
            false => Ok(left),
        }
    }

    fn reached(&self) -> String {
        format!("the command reached its {} s", self.asked.limit.as_secs())
    }

    fn ended(&self, arguments: &[String], own: Option<Duration>) -> Result<Output, String> {
        let left = self.going()?;
        let limit = own.map_or(left, |own| own.min(left));
        let mut child = measure_judge::launch(&self.asked.fio, arguments)?;
        child.stdout(Stdio::piped()).stderr(Stdio::piped());
        self.spawned_us.set(now_us().ok());
        let mut child = child
            .spawn()
            .map_err(|error| format!("fio does not start: {error}"))?;
        match process::captured_from(&mut child, limit, &INTERRUPT) {
            Ok(Ok(Some(output))) => Ok(output),
            Ok(Ok(None)) if limit == left => Err(format!("{} and killed fio", self.reached())),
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
        let own = || (self.host.moved)(&self.host.root).map_err(uncounted);
        let mut arguments = vec!["--output-format=json+".to_owned()];
        arguments.extend(jobs.iter().flat_map(Job::arguments));
        let own_s = jobs.iter().find_map(|job| job.timed);
        let own_s = own_s.map(|(warm, seconds)| Duration::from_secs(warm + seconds) + SLACK);
        let before = self.sectors()?;
        if self.behind.take().is_some_and(|behind| behind != before) {
            return foreign("between two runs of fio".to_owned());
        }
        let (reaped, begun) = (own()?, Instant::now());
        let output = self.ended(&arguments, own_s)?;
        let (elapsed, spent, after) = (begun.elapsed(), own()?, self.sectors()?);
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

    fn jobs(&self, point: Point, timed: (u64, u64)) -> Result<Vec<Job>, String> {
        let (parts, mut jobs) = (self.parts(point), Vec::new());
        for (at, drive) in self.drives.iter().enumerate() {
            for (size, blocks, share) in &parts {
                let unit = size.unwrap_or(MIB);
                jobs.push(Job {
                    name: format!(
                        "drive-{at}-{}",
                        size.map_or("split".to_owned(), |size| size.to_string())
                    ),
                    word: drive.word().to_owned(),
                    load: point.load,
                    blocks: blocks.clone(),
                    depth: point.depth,
                    queues: point.queues,
                    region: self.span(drive) / point.queues / unit * unit,
                    behind: None,
                    timed: Some(timed),
                    rates: paced(point, *share)?,
                    cpus: self.cpus(at)[..point.queues as usize].to_vec(),
                });
            }
        }
        let Some(Length::Bytes { all, burst }) = point.length else {
            return Ok(jobs);
        };
        let split = self.split.as_ref();
        let split = split.ok_or("--bytes is of the sizes of --workload")?;
        let queue = |payload: u64| {
            let (moved, queues) = (split.moved(payload) as f64, point.queues as f64);
            let part = ((moved / queues / MIB as f64).ceil() as u64).saturating_mul(MIB);
            let within = part as f64 * queues <= moved * (1.0 + ROUNDED_WITHIN);
            let why =
                format!("whole MiB on {queues} queues pass {payload} bytes by over 1 percent");
            within.then_some(part).ok_or(why)
        };
        let ahead = queue(burst.div_ceil(self.drives.len() as u64))?;
        let stride = queue(all)?;
        let drives = self.drives.iter();
        let least = drives.map(|drive| self.span(drive)).min().unwrap_or(0);
        if ahead >= stride || stride.saturating_mul(point.queues) > least {
            return Err(format!(
                "--bytes {all} and --burst-bytes {burst} give a queue {ahead} of {stride} bytes \
                 ahead of the count, in a span of {least}"
            ));
        }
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

    fn rungs(&self, point: Point, timed: (u64, u64), load_s: u64) -> Result<Vec<Rung>, String> {
        let (parts, jobs) = (self.parts(point), self.jobs(point, timed)?);
        let rates = jobs[..parts.len()].iter().filter_map(|job| job.rates);
        let offered = rates.flatten().sum::<u64>() * point.queues;
        let read = self.ran(&jobs)?;
        let counted = &read[read.len() - self.drives.len() * parts.len()..];
        let each = self.drives.iter().zip(counted.chunks(parts.len()));
        let split = self.split.as_ref().filter(|_| point.size.is_none());
        let jobs = &jobs[jobs.len() - counted.len()..];
        let each = each.enumerate().map(|(at, (drive, groups))| {
            let held = self.device_in_flight(at, point, parts.len());
            let own = &jobs[at * parts.len()..(at + 1) * parts.len()];
            let region = own.iter().map(|job| job.region).min().unwrap_or(0);
            rung(
                &drive.facts,
                (point, [load_s + timed.0, offered, held, region]),
                split,
                &parts,
                groups,
            )
        });
        let rungs: Vec<Rung> = each.collect();
        let ran = || rungs.iter().map(|rung| rung.ran_ms);
        let (least, most) = (ran().min().unwrap_or(0), ran().max().unwrap_or(0));
        if u128::from(least) * 10 < u128::from(most) * u128::from(TOGETHER) {
            return Err(format!(
                "one drive counted {least} ms and another {most}, so no rate is of them together"
            ));
        }
        Ok(rungs)
    }

    fn waited(&self, start_us: u64) -> Result<(), String> {
        loop {
            let now = now_us()?;
            if now >= start_us {
                return Ok(());
            }
            if let Some(signal) = INTERRUPT.recorded() {
                return Err(format!("signal {signal} arrived ahead of a run of fio"));
            }
            if Instant::now() >= self.end {
                return Err("the command reached its limit ahead of a run of fio".to_owned());
            }
            std::thread::sleep(LOOK.min(Duration::from_micros(start_us - now)));
        }
    }

    fn device_in_flight(&self, at: usize, point: Point, parts: usize) -> u64 {
        let mut asked = HashMap::<u64, u64>::new();
        for queue in self.queues[at].iter().take(point.queues as usize) {
            *asked.entry(*queue).or_default() += point.depth * parts as u64;
        }
        let held = self.drives[at].facts.queue_entries.saturating_sub(1);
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
                behind: None,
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
        let (least, most) = self.host.overwrites;
        let least = ahead.map_or(least, |_| Duration::ZERO);
        let point = Point {
            load: Load::Overwrite,
            size: Some(SIZE_LEAST),
            depth: OVERWRITE_DEPTH,
            queues: OVERWRITE_QUEUES.min(self.cpus(0).len() as u64),
            rate: None,
            length: None,
            start_at_us: None,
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
            self.whole(log, Step::Discard, ahead)?;
            return self.whole(log, Step::Fill, ahead);
        }
        if self.asked.again {
            return self.whole(log, Step::Fill, ahead);
        }
        if condition != Condition::AsFound && ahead.is_none() {
            self.whole(log, Step::Pass, ahead)?;
            self.whole(log, Step::Pass, ahead)?;
        }
        match condition {
            Condition::Sustained => self.overwrites(log, ahead),
            _ => Ok(()),
        }
    }

    fn swept(&self, log: &mut Log) -> Result<(), String> {
        let sizes = (0..=8).map(|double| Some(SIZE_LEAST << double));
        let sizes: Vec<_> = sizes.chain(self.split.as_ref().map(|_| None)).collect();
        let both_halves = |queues: u64| {
            let used = self.queues[0].iter().take(queues as usize);
            let odd = used.clone().filter(|queue| **queue % 2 == 1).count();
            odd > 0 && odd < used.len()
        };
        for load in Load::CLIMBED {
            if load != Load::Read {
                self.conditioned(log, Some(load))?;
            }
            for &size in &sizes {
                let mut rungs = Vec::new();
                let ended = climbed(self.cpus(0).len() as u64, both_halves, |depth, queues| {
                    let point = Point {
                        load,
                        size,
                        depth,
                        queues,
                        rate: None,
                        length: None,
                        start_at_us: None,
                    };
                    let ahead = rungs.iter().rev();
                    let ahead = ahead.take_while(|rung: &&Rung| rung.in_flight >= depth * queues);
                    let load_s = ahead.count() as u64 * (RUNG_S.0 + RUNG_S.1);
                    rungs.extend(self.rungs(point, RUNG_S, load_s)?);
                    Ok::<_, String>(rungs.last().map_or(0, |rung| rung.bytes_per_s))
                });
                log.climbs.push(Climb {
                    load,
                    size,
                    bound: *ended.as_ref().unwrap_or(&Bound::Cut),
                    rungs,
                });
                ended?;
            }
        }
        let open = log
            .climbs
            .iter()
            .filter(|climb| climb.bound != Bound::Drive);
        match open.count() {
            0 => Ok(()),
            open => Err(format!("{open} climbs read unsettled and hold no ceiling")),
        }
    }

    fn worked(&self, word: Word, log: &mut Log) -> Result<(), String> {
        self.released()?;
        self.conditioned(log, None)?;
        if !log.steps.is_empty() {
            log.conditioned_us = Some(now_us()?);
        }
        if let Some(point) = self.asked.point {
            let timed = match point.length {
                Some(Length::Seconds { all, burst }) => (burst, all - burst),
                Some(Length::Bytes { .. }) => (0, 0),
                None => RUNG_S,
            };
            self.waited(point.start_at_us.unwrap_or(0))?;
            self.spawned_us.set(None);
            let rungs = self.rungs(point, timed, 0);
            log.fio_start_us = self.spawned_us.get();
            log.rungs = rungs?;
        }
        if word == Word::Sweep {
            self.swept(log)?;
        }
        self.going().map(drop)
    }

    fn settled(&self, rungs: &[Rung]) -> Option<String> {
        let length = self.asked.point?.length?;
        let counted = |rung: &Rung| rung.ran_ms + ROUNDING_MS >= COUNTED_LEAST_MS;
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
            let queues = self.cpus(at).iter().zip(&self.queues[at]);
            let queues = queues.map(|(cpu, queue)| format!("[{cpu}, {queue}]"));
            format!(
                "{{\"path\": {}, \"serial\": {}, \"nsid\": {}, \"bytes\": {}, \"write_cache\": {}, \
                 \"queue_entries\": {}, \"processor_queues\": {}, \"span_bytes\": {span}}}",
                quoted(&drive.path),
                quoted(&facts.serial),
                facts.nsid,
                drive.bytes,
                quoted(&facts.write_cache),
                facts.queue_entries,
                list(queues)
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
        format!(
            "{{\"form\": 1, {head}, \"drives\": {}, \"split\": {}, \
             \"condition\": {{\"name\": {}, \"steps\": {}}}, \"conditioned_us\": {}, \
             \"fio_start_us\": {}, \"length\": {}, \"settled\": {}, \"climbs\": {}, \"rungs\": {}, \
             \"refusal\": {}, \"exit\": {}}}\n",
            list(drives),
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
            list(log.climbs.iter().map(Climb::text)),
            list(log.rungs.iter().map(|rung| rung.text.clone())),
            stated(refusal.map(|refusal| quoted(refusal))),
            u8::from(refusal.is_some())
        )
    }
}

impl Climb {
    fn text(&self) -> String {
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
        let (bound, ran_out) = match self.bound {
            Bound::Drive => ("drive", None),
            Bound::Unsettled(what) => ("unsettled", Some(quoted(what))),
            Bound::Cut => ("cut", None),
        };
        format!(
            "{{\"load\": {}, \"size\": {}, \"bound\": {}, \"ran_out\": {}, \"ceiling\": {}, \
             \"held_rung\": {}, \"best_rung\": {}, \"least_in_flight\": {}, \"rungs\": {}}}",
            quoted(self.load.name()),
            sized(self.size),
            quoted(bound),
            stated(ran_out),
            stated(held.map(|at| format!("{{{}}}", self.rungs[at].rates))),
            stated(held),
            stated(best),
            stated(least),
            list(self.rungs.iter().map(|rung| rung.text.clone()))
        )
    }
}

fn rung(
    facts: &Facts,
    (point, [load_s, offered, held, region]): (Point, [u64; 4]),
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
    let requests_per_s = read.requests_per_s.saturating_add(write.requests_per_s);
    let payload_bytes_per_s = split.map(|split| split.payload(bytes_per_s));
    let rates = format!(
        "\"requests_per_s\": {requests_per_s}, \"bytes_per_s\": {bytes_per_s}, \
         \"payload_bytes_per_s\": {}",
        stated(payload_bytes_per_s)
    );
    let pacing = point.rate.map(|rate| {
        format!("{{\"form\": \"linear\", \"asked_per_s\": {rate}, \"offered_per_s\": {offered}}}")
    });
    let share: f64 = groups.iter().map(|group| group.processor_percent).sum();
    let ran = groups.iter().flat_map(|group| &group.sides);
    let ran = ran.map(|side| side.ran_ms).filter(|ran| *ran > 0);
    let text = format!(
        "{{\"road\": \"kernel\", \"serial\": {}, \"nsid\": {}, \"load\": {}, \"size\": {}, \"depth\": {}, \
         \"queues\": {}, \"region_bytes\": {region}, \"asked_in_flight\": {}, \"device_in_flight\": {held}, \"load_ahead_s\": {load_s}, \"pacing\": {}, \
         {rates}, \"read\": {}, \"write\": {}, \"processor_percent\": {share:.2}, \"parts\": {}}}",
        quoted(&facts.serial),
        facts.nsid,
        quoted(point.load.name()),
        sized(point.size),
        point.depth,
        point.queues,
        point.depth * point.queues * parts.len() as u64,
        stated(pacing),
        side(0, &read),
        side(1, &write),
        list(parts.iter().zip(groups).map(part))
    );
    Rung {
        in_flight: point.depth * point.queues,
        requests_per_s,
        bytes_per_s,
        payload_bytes_per_s,
        ran_ms: ran.min().unwrap_or(0),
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
        end,
        behind: Cell::new(None),
        spawned_us: Cell::new(None),
    };
    command.fits(word)?;
    let drives = command.drives.iter().enumerate();
    let queues = drives.map(|(at, drive)| drive.queues(command.cpus(at)));
    command.queues = queues.collect::<Result<_, _>>()?;
    measure_judge::launch(&asked.fio, &[])?;
    (host.program)(Path::new(&asked.fio))?;
    host.line("proc/self/io")?;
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
    let command = admitted(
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
    match (worked, written) {
        (Err(refusal), Err(unwritten)) => Err(format!("{refusal}; {unwritten}")),
        (worked, written) => worked.and(written),
    }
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
