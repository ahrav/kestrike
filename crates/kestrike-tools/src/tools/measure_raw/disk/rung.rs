//! `Job` derives the options of one fio job group. `groups` validates fio's `json+` output against
//! the jobs asked: the release, the options, and that each asked side ran its whole span.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use super::super::run::RELEASE;
use super::asked::SIZE_LEAST;
use crate::measure::reader::{self, Value};

pub(super) const ROUNDING_MS: u64 = 1;
const PERCENT_MAX: f64 = 105.0;
const SIDES: [&str; 3] = ["read", "write", "trim"];
const LAST_BIN_NS: u64 = 17_112_760_320;
const LEVELS: [&str; 7] = ["1", "2", "4", "8", "16", "32", ">=64"];
/// `randrepeat=0` makes fio choose a fresh random seed for each run.
const COMMON: [(&str, &str); 14] = [
    ("direct", "1"),
    ("invalidate", "0"),
    ("allow_file_create", "0"),
    ("create_on_open", "1"),
    ("ioengine", "libaio"),
    ("thread", "1"),
    ("new_group", "1"),
    ("norandommap", "1"),
    ("random_generator", "tausworthe64"),
    ("randrepeat", "0"),
    ("lat_percentiles", "1"),
    ("clat_percentiles", "0"),
    ("percentile_list", "50:90:99"),
    ("cpus_allowed_policy", "split"),
];

pub(super) type Options = Vec<(&'static str, String)>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Block {
    One(u64),
    Drawn { options: Options, sizes: (u64, u64) },
}

impl Block {
    pub(super) fn one(&self) -> Option<u64> {
        match self {
            Block::One(size) => Some(*size),
            Block::Drawn { .. } => None,
        }
    }

    /// For a fixed block size, `length` rounds `region` down to a whole number of blocks. For drawn
    /// sizes, `length` returns `region`.
    pub(super) fn length(&self, region: u64) -> u64 {
        self.one().map_or(region, |block| region / block * block)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Engine {
    Libaio,
    Spdk { memory_mib: u64 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Load {
    Read,
    Write,
    Mixed,
    Overwrite,
    Discard,
}

impl Load {
    pub(super) const CLIMBED: [Load; 3] = [Load::Read, Load::Write, Load::Mixed];

    fn words(self) -> (&'static str, &'static str) {
        match self {
            Load::Read => ("random-read", "randread"),
            Load::Write => ("sequential-write", "write"),
            Load::Mixed => ("mixed-95-5", "randrw"),
            Load::Overwrite => ("random-write", "randwrite"),
            Load::Discard => ("discard", "trim"),
        }
    }

    pub(super) fn name(self) -> &'static str {
        self.words().0
    }

    /// `percents` returns the read, write and trim shares of the load's requests as percentages, in
    /// that order.
    pub(super) fn percents(self) -> [u64; 3] {
        match self {
            Load::Read => [100, 0, 0],
            Load::Write | Load::Overwrite => [0, 100, 0],
            Load::Mixed => [95, 5, 0],
            Load::Discard => [0, 0, 100],
        }
    }
}

/// Each of `queues` threads runs at `depth` in its own `region`-byte range. `timed` holds the
/// seconds of warm-up and of the measured span; a job without it passes over its range once.
/// `rates` holds one queue's requests a second for each side.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Job {
    pub(super) name: String,
    pub(super) word: String,
    pub(super) load: Load,
    pub(super) block: Block,
    pub(super) depth: u64,
    pub(super) queues: u64,
    pub(super) region: u64,
    pub(super) behind: Option<Behind>,
    pub(super) timed: Option<(u64, u64)>,
    pub(super) rates: Option<[u64; 3]>,
    pub(super) cpus: Vec<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Behind {
    pub(super) offset: u64,
    pub(super) stride: u64,
    pub(super) waits: bool,
}

impl Job {
    fn options(&self) -> Options {
        let mut options = vec![("name", self.name.clone()), ("filename", self.word.clone())];
        options.extend(COMMON.map(|(key, value)| (key, value.to_owned())));
        options.push(("rw", self.load.words().1.to_owned()));
        if self.load == Load::Mixed {
            options.push(("rwmixread", self.load.percents()[0].to_string()));
            options.push(("percentage_random", "100,0".to_owned()));
        }
        match &self.block {
            Block::One(size) => options.push(("bs", size.to_string())),
            Block::Drawn { options: drawn, .. } => options.extend(drawn.iter().cloned()),
        }
        let cpus: Vec<String> = self.cpus.iter().map(u32::to_string).collect();
        options.extend([
            ("iodepth", self.depth.to_string()),
            ("numjobs", self.queues.to_string()),
            ("cpus_allowed", cpus.join(",")),
            (
                "offset_increment",
                self.behind
                    .map_or(self.region, |behind| behind.stride)
                    .to_string(),
            ),
            ("size", self.length().to_string()),
        ]);
        if let Some(behind) = self.behind {
            options.push(("offset", behind.offset.to_string()));
            if behind.waits {
                options.push(("stonewall", "1".to_owned()));
            }
        }
        if let Some((warm, seconds)) = self.timed {
            options.push(("time_based", "1".to_owned()));
            options.push(("ramp_time", warm.to_string()));
            options.push(("runtime", seconds.to_string()));
        }
        if let Some(rates) = self.rates {
            let asked = rates.iter().filter(|rate| **rate > 0);
            let asked: Vec<String> = asked.map(u64::to_string).collect();
            options.push(("rate_iops", asked.join(",")));
        }
        options
    }

    fn options_on(&self, engine: Engine) -> Options {
        let mut options = self.options();
        if let Engine::Spdk { memory_mib } = engine
            && let Some(at) = options.iter().position(|(key, _)| *key == "ioengine")
        {
            let own = [
                ("ioengine", "spdk".to_owned()),
                ("mem_size_mb", memory_mib.to_string()),
                ("print_qid_mappings", "1".to_owned()),
            ];
            options.splice(at..=at, own);
        }
        options
    }

    pub(super) fn arguments(&self) -> impl Iterator<Item = String> {
        self.arguments_on(Engine::Libaio)
    }

    pub(super) fn arguments_on(&self, engine: Engine) -> impl Iterator<Item = String> {
        let options = self.options_on(engine).into_iter();
        options.map(|(key, value)| format!("--{key}={value}"))
    }

    fn most(&self, side: usize, ran_ms: u64) -> Option<u64> {
        let (warm, _) = self.timed?;
        let ms = u128::from(warm) * 1000 + u128::from(ran_ms);
        let paced = u128::from(self.rates?[side]) * ms / 1000;
        u64::try_from(paced).ok()?.checked_add(self.depth)
    }

    pub(super) fn whole(&self) -> Option<u64> {
        self.block.one().map(|_| self.length())
    }

    pub(super) fn length(&self) -> u64 {
        self.block.length(self.region)
    }

    fn passed(&self, bytes: u64) -> bool {
        match &self.block {
            Block::One(_) => Some(bytes) == self.whole(),
            Block::Drawn { sizes, .. } => bytes <= self.region && self.region - bytes < sizes.1,
        }
    }
}

/// `bins` maps fio's latency bins, in nanoseconds, to their counts of requests.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Side {
    pub(super) requests: u64,
    pub(super) bytes: u64,
    pub(super) ran_ms: u64,
    latest_ns: u64,
    bins: BTreeMap<u64, u64>,
}

pub(super) fn summed(one: u64, other: u64) -> Result<u64, String> {
    let sum = one.checked_add(other);
    sum.ok_or_else(|| format!("fio states the counts {one} and {other}, whose sum passes 64 bits"))
}

impl Side {
    pub(super) fn joined<'s>(mut sides: impl Iterator<Item = &'s Side>) -> Result<Side, String> {
        sides.try_fold(Side::default(), |mut whole, side| {
            whole.requests = summed(whole.requests, side.requests)?;
            whole.bytes = summed(whole.bytes, side.bytes)?;
            whole.ran_ms = whole.ran_ms.max(side.ran_ms);
            whole.latest_ns = whole.latest_ns.max(side.latest_ns);
            for (bin, count) in &side.bins {
                let held = whole.bins.entry(*bin).or_default();
                *held = summed(*held, *count)?;
            }
            Ok(whole)
        })
    }

    fn per_s(&self, amount: u64) -> u64 {
        let rate = u128::from(amount) * 1000 / u128::from(self.ran_ms.max(1));
        u64::try_from(rate).unwrap_or(u64::MAX)
    }

    pub(super) fn requests_per_s(&self) -> u64 {
        self.per_s(self.requests)
    }

    pub(super) fn bytes_per_s(&self) -> u64 {
        self.per_s(self.bytes)
    }

    fn held(&self) -> u128 {
        self.bins.values().map(|count| u128::from(*count)).sum()
    }

    /// `percentile_ns` returns the smallest latency bin whose cumulative count reaches `percent` of
    /// the side's requests.
    pub(super) fn percentile_ns(&self, percent: u64) -> Option<u64> {
        let (all, mut below) = (self.held(), 0);
        let reached = self.bins.iter().find(|(_, count)| {
            below += u128::from(**count);
            below * 100 >= u128::from(percent) * all
        });
        reached
            .map(|(bin, _)| *bin)
            .filter(|bin| *bin < LAST_BIN_NS)
    }
}

/// `processor_percent` is one thread's mean share of a processor. `depth_levels` preserves fio's
/// reported request percentages by queue depth. `queue_ids` holds the NVMe queue of each thread as
/// SPDK's engine printed it, and is empty for libaio.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Group {
    pub(super) queue_ids: Vec<u64>,
    pub(super) sides: [Side; 3],
    pub(super) processor_percent: f64,
    pub(super) depth_levels: [f64; LEVELS.len()],
    pub(super) shortest_ms: u64,
}

impl Group {
    pub(super) fn levels(&self) -> impl Iterator<Item = (&'static str, f64)> {
        LEVELS.into_iter().zip(self.depth_levels)
    }
}

struct Thread {
    sides: [Side; 3],
    issued: u64,
    processor_percent: f64,
    depth_levels: [f64; LEVELS.len()],
}

fn child<'v>(value: &'v Value, key: &str) -> Result<&'v Value, String> {
    let found = match value {
        Value::Object(members) => members.iter().find(|(name, _)| name == key),
        _ => None,
    };
    found
        .map(|(_, value)| value)
        .ok_or_else(|| format!("the output lacks {key:?}"))
}

fn members<'v>(value: &'v Value, key: &str) -> Result<&'v [(String, Value)], String> {
    match child(value, key)? {
        Value::Object(members) => Ok(members),
        other => Err(format!("{key:?} reads {other:?} and is no object")),
    }
}

fn whole(value: &Value, key: &str) -> Result<u64, String> {
    match child(value, key)? {
        Value::Integer(count) => Ok(*count),
        other => Err(format!("{key:?} reads {other:?} and is no count")),
    }
}

fn percent(value: &Value, key: &str) -> Result<f64, String> {
    let text = match child(value, key)? {
        Value::Decimal(text) => text,
        other => return Err(format!("{key:?} reads {other:?} and is no share")),
    };
    let read = text.parse().ok();
    read.filter(|share| (0.0..=PERCENT_MAX).contains(share))
        .ok_or_else(|| format!("{key:?} reads {text}, which is no share"))
}

pub(super) fn groups(output: &[u8], jobs: &[Job], elapsed: Duration) -> Result<Vec<Group>, String> {
    groups_on(Engine::Libaio, output, jobs, elapsed)
}

pub(super) fn groups_on(
    engine: Engine,
    output: &[u8],
    jobs: &[Job],
    elapsed: Duration,
) -> Result<Vec<Group>, String> {
    let text = std::str::from_utf8(output).map_err(|_| "the output is no UTF-8".to_owned())?;
    let mut json = text;
    let mut queue_ids = vec![Vec::new(); jobs.len()];
    let given = |line: &str| {
        jobs.iter().enumerate().find_map(|(at, job)| {
            let queue = line.strip_prefix(&format!("job {}: {} qid ", job.name, job.word))?;
            Some((at, queue.parse::<u16>().ok()?.into()))
        })
    };
    while let Some((notice, rest)) = json.split_once('\n') {
        let Some((at, queue)) = given(notice).filter(|_| engine != Engine::Libaio) else {
            break;
        };
        queue_ids[at].push(queue);
        json = rest;
    }
    let root = reader::parse(json.as_bytes()).map_err(|fault| format!("the output: {fault}"))?;
    match child(&root, "fio version")? {
        Value::Text(release) if release == RELEASE => {}
        other => return Err(format!("the release is {other:?} and not {RELEASE:?}")),
    }
    if child(&root, "global options").is_ok() {
        return Err("fio states global options, and none was asked".to_owned());
    }
    let threads: u64 = jobs.iter().map(|job| job.queues).sum();
    let mut entries = match child(&root, "jobs")? {
        Value::Array(entries) if entries.len() as u64 == threads => entries.iter(),
        _ => return Err(format!("the output holds no list of {threads} threads")),
    };
    let mut held = BTreeSet::new();
    let read = jobs.iter().zip(queue_ids).enumerate();
    let read = read.map(|(at, (job, queue_ids))| {
        let named = |rule: String| {
            let (name, queues) = (&job.name, job.queues);
            format!("{name}: the engine names the queues {queue_ids:?} for its {queues}, {rule}")
        };
        if engine != Engine::Libaio && queue_ids.len() as u64 != job.queues {
            return Err(named("and each thread takes one".to_owned()));
        }
        if queue_ids.contains(&0) {
            return Err(named("and queue 0 takes no reads or writes".to_owned()));
        }
        let mut again = queue_ids.iter();
        if let Some(id) = again.find(|id| !held.insert((&job.word, **id))) {
            return Err(named(format!("and queue {id} of the drive has a thread")));
        }
        let own = entries.by_ref().take(job.queues as usize).enumerate();
        let own = own.map(|(queue, entry)| {
            let read = kept(engine, job, entry).and_then(|()| thread(at as u64, job, entry));
            read.map_err(|why| format!("{}, queue {queue}: {why}", job.name))
        });
        let threads = own.collect::<Result<Vec<Thread>, String>>()?;
        let group = joined(threads).map_err(|why| format!("{}: {why}", job.name))?;
        Ok(Group { queue_ids, ..group })
    });
    let read = read.collect::<Result<Vec<Group>, String>>()?;
    shared(jobs, &read, elapsed).map(|()| read)
}

fn joined(threads: Vec<Thread>) -> Result<Group, String> {
    let side = |at: usize| Side::joined(threads.iter().map(|thread| &thread.sides[at]));
    let [read, write, trim] = [0, 1, 2].map(side);
    let ran = |thread: &Thread| thread.sides.iter().map(|side| side.ran_ms).max();
    let mut each = threads.iter().map(|thread| thread.issued);
    let issued = each.try_fold(0, summed)?;
    let level = |at: usize| {
        let each = threads.iter();
        let each = each.map(|thread| thread.depth_levels[at] * thread.issued as f64);
        each.sum::<f64>() / issued.max(1) as f64
    };
    let spent: f64 = threads.iter().map(|thread| thread.processor_percent).sum();
    Ok(Group {
        queue_ids: Vec::new(),
        sides: [read?, write?, trim?],
        processor_percent: spent / threads.len() as f64,
        depth_levels: std::array::from_fn(level),
        shortest_ms: threads.iter().filter_map(ran).min().unwrap_or(0),
    })
}

pub(super) fn moved(groups: &[Group]) -> Result<([u64; 2], Vec<u64>), String> {
    let whole = Side::joined(groups.iter().flat_map(|group| &group.sides[..2]))?;
    let each = groups.iter().map(|group| {
        let both = Side::joined(group.sides[..2].iter())?;
        let own = Side {
            ran_ms: whole.ran_ms,
            ..both
        };
        Ok(own.bytes_per_s())
    });
    let each = each.collect::<Result<_, String>>()?;
    Ok(([whole.requests_per_s(), whole.bytes_per_s()], each))
}

/// fio resets its counts at the end of the warm-up while requests are in flight, so its count at
/// completion can exceed its count at issue by up to that many. `thread` refuses a larger
/// difference.
fn thread(at: u64, job: &Job, entry: &Value) -> Result<Thread, String> {
    match (whole(entry, "error")?, whole(entry, "groupid")?) {
        (0, group) if group == at => {}
        (error, group) => return Err(format!("it ended with error {error} in group {group}")),
    }
    served(job, entry)
}

fn kept(engine: Engine, job: &Job, entry: &Value) -> Result<(), String> {
    let (asked, stated) = (job.options_on(engine), members(entry, "job options")?);
    let same = |((key, value), (name, stated)): (&(&str, String), &(String, Value))| {
        key == name && matches!(stated, Value::Text(text) if text == value)
    };
    let kept = asked
        .iter()
        .zip(stated)
        .take_while(|pair| same(*pair))
        .count();
    if kept < asked.len().max(stated.len()) {
        let (asked, stated) = (asked.get(kept), stated.get(kept));
        return Err(format!(
            "fio states the option {stated:?} where {asked:?} was asked"
        ));
    }
    Ok(())
}

fn served(job: &Job, entry: &Value) -> Result<Thread, String> {
    if whole(child(entry, "sync")?, "total_ios")? != 0 {
        return Err("it synced, and no sync was asked".to_owned());
    }
    let (mut sides, mut all, mut beyond) = (<[Side; 3]>::default(), 0_u64, 0);
    let asked_sides = SIDES.into_iter().zip(job.load.percents());
    for (at, ((name, share), kept)) in asked_sides.zip(&mut sides).enumerate() {
        let read = child(entry, name)?;
        let (issued, bytes) = (whole(read, "total_ios")?, whole(read, "io_bytes")?);
        if share == 0 {
            let served = whole(child(read, "lat_ns")?, "N")?;
            match (
                issued,
                bytes,
                served,
                whole(read, "short_ios")?,
                whole(read, "drop_ios")?,
            ) {
                (0, 0, 0, 0, 0) => continue,
                _ => return Err(format!("its {name} side served requests and was not asked")),
            }
        }
        all = summed(all, issued)?;
        (*kept, beyond) = side(job, read, (issued, bytes))
            .map(|(side, over)| (side, over.saturating_add(beyond)))
            .map_err(|why| format!("its {name} side {why}"))?;
        if let Some(most) = job.most(at, kept.ran_ms)
            && kept.requests > most
        {
            return Err(format!(
                "its {name} side completed {} requests, above the {most} of its rate",
                kept.requests
            ));
        }
    }
    let slack = job.timed.map_or(0, |_| job.depth);
    if beyond > slack {
        return Err(format!(
            "its counts at issue and at completion differ by {beyond}, above its {slack} in flight"
        ));
    }
    let shares = members(entry, "iodepth_level")?;
    if !shares.iter().map(|(level, _)| level.as_str()).eq(LEVELS) {
        return Err(format!("its depth levels are not {LEVELS:?}"));
    }
    let mut depth_levels = [0.0; LEVELS.len()];
    for (level, share) in LEVELS.into_iter().zip(&mut depth_levels) {
        *share = percent(child(entry, "iodepth_level")?, level)?;
    }
    let processor_percent = percent(entry, "usr_cpu")? + percent(entry, "sys_cpu")?;
    if processor_percent > PERCENT_MAX {
        return Err(format!(
            "it took {processor_percent} percent of its processor"
        ));
    }
    Ok(Thread {
        sides,
        issued: all,
        processor_percent,
        depth_levels,
    })
}

fn shared(jobs: &[Job], groups: &[Group], elapsed: Duration) -> Result<(), String> {
    let timed = jobs.iter().find_map(|job| job.timed);
    let sides = groups.iter().flat_map(|group| &group.sides);
    let longest = sides.clone().map(|side| side.ran_ms).max().unwrap_or(0);
    let saw = elapsed.as_millis();
    let (within, drift) = match timed {
        Some(_) => (saw, ""),
        None => (
            saw + saw / 64,
            ", which the two clocks' drift of a 64th does not span",
        ),
    };
    if u128::from(longest) > within {
        return Err(format!(
            "fio states a run of {longest} ms, and the command saw {saw}{drift}"
        ));
    }
    let latest = sides.map(|side| side.latest_ns).max().unwrap_or(0);
    if u128::from(latest) > elapsed.as_nanos() + elapsed.as_nanos() / 64 {
        return Err(format!(
            "fio states a latency of {latest} ns in a run of {} ms",
            elapsed.as_millis()
        ));
    }
    let threads: u64 = jobs.iter().map(|job| job.queues).sum();
    let Some((warm, seconds)) = timed.filter(|_| threads > 1) else {
        return Ok(());
    };
    let shortest = groups.iter().map(|group| group.shortest_ms).min();
    let around = elapsed
        .saturating_sub(Duration::from_secs(warm))
        .as_millis();
    let both = u128::from(shortest.unwrap_or(0)) * 2;
    match both.saturating_sub(around) >= u128::from(seconds) * 500 {
        true => Ok(()),
        false => Err(format!(
            "fio took {} ms, so its threads need not have run half of the {seconds} s together",
            elapsed.as_millis()
        )),
    }
}

fn side(job: &Job, read: &Value, (issued, bytes): (u64, u64)) -> Result<(Side, u64), String> {
    let latency = child(read, "lat_ns")?;
    let completed = whole(latency, "N")?;
    if completed == 0 || bytes == 0 || (issued == 0 && job.timed.is_none()) {
        return Err("completed no request".to_owned());
    }
    if whole(read, "short_ios")? != 0 || whole(read, "drop_ios")? != 0 {
        return Err("holds a short or a dropped request".to_owned());
    }
    let ran_ms = whole(read, "runtime")?;
    match job.timed {
        Some((_, seconds)) if ran_ms < seconds * 1000 - ROUNDING_MS => {
            return Err(format!("ran {ran_ms} ms of the {seconds} s asked"));
        }
        None if !job.passed(bytes) => {
            return Err(format!("moved {bytes} bytes and not its whole region"));
        }
        _ => {}
    }
    let block = job.block.one();
    let moved = block.map_or(0, |block| (bytes / block).abs_diff(completed));
    if let Some(block) = block
        && (bytes % block != 0 || (job.timed.is_none() && moved != 0))
    {
        return Err(format!(
            "moved {bytes} bytes in {completed} requests of {block}"
        ));
    }
    if let Block::Drawn {
        sizes: (least, most),
        ..
    } = job.block
    {
        let (moved, served) = (u128::from(bytes), u128::from(completed));
        let depth = u128::from(job.depth);
        let fewest = served.saturating_sub(depth) * u128::from(least);
        let greatest = (served + depth).saturating_mul(u128::from(most));
        if bytes % SIZE_LEAST != 0 || moved < fewest || moved > greatest {
            return Err(format!(
                "moved {bytes} bytes in {completed} requests of {least} to {most}"
            ));
        }
    }
    let bins = members(latency, "bins")?
        .iter()
        .map(|(bin, count)| match count {
            Value::Integer(count) => {
                let latency = bin.parse::<u64>().ok();
                Some((latency.filter(|read| read.to_string() == *bin)?, *count))
            }
            _ => None,
        });
    let side = Side {
        requests: completed,
        bytes,
        ran_ms,
        latest_ns: whole(latency, "max")?,
        bins: bins
            .collect::<Option<_>>()
            .ok_or("holds a bin that is no count")?,
    };
    match side.held() == u128::from(completed) {
        true => Ok((side, completed.abs_diff(issued).max(moved))),
        false => Err(format!(
            "holds {} of {completed} requests in its bins",
            side.held()
        )),
    }
}

#[cfg(test)]
#[path = "rung_tests.rs"]
mod tests;
