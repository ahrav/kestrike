//! In a `full` series each cache side names, for each owner, the record that `measure-composed record` prints.
//! `owned` holds that record and the host's record to one drive, boot, build, shape, span, seed, load, clock
//! and journal. `unfilled` voids a side whose owner evicted nothing, and a side whose phase failed or refused
//! for another cause than pressure more than one request in `SHARE`. Refusals by pressure are a count of
//! their own, held to the same share.

use super::super::unit::{Refusal, drive_name, namespace, refusal};
use super::ceiling::{Ceiling, idle, split_as_settled};
use super::pairs::{Fault, ended, extent, fault, unread};
use super::series::{Cache, Doc, FULL, Left, Load, Metric, Series, Side};
use super::settings::{self, Settings};
use crate::measure::reader::Value;
use crate::tools::measure_composed::third::PRESSURES;

const SHARE: u128 = 1_000;
const DRIVE_CONDITION: &str = "preconditioned";
const LEFT: &str = "as left";
const AS_FOUND: &str = "as-found";
const JOURNAL_OPEN: &str = "open";
const CLOCKS_RUNNING: [&str; 2] = ["segment", "segment-untrusted"];
const ORDER_PERCENT: f64 = 103.0;

/// `sound` holds the indices of the pairs whose cache side ran whole. `left` is the payload rate of the raw
/// point over the span as the cache left it, or why that point gives no figure; it is `None` where the
/// series names no such point. `in_order` is the least and the most payload rate of the whole pairs' raw
/// sides. `pressed` names a whole cache side whose refusals by pressure pass one request in `SHARE`.
pub(super) struct Full {
    pub(super) sound: Vec<usize>,
    pub(super) left: Option<Result<f64, String>>,
    pub(super) in_order: Option<[f64; 2]>,
    pub(super) pressed: Option<String>,
}

/// The requests of one phase, summed over the owners of a side.
struct Counts {
    requests: u128,
    pressure: u128,
    other: u128,
    failed: u128,
    unevicted: Option<String>,
}

fn drive(record: &Doc, kind: &str) -> Result<String, String> {
    let serial = drive_name(kind, record.text("drive.serial")?);
    let node = record.text("drive.namespace")?;
    let number = namespace(node).ok_or(format!("{} names the node {node}", record.name))?;
    Ok(format!("{serial} namespace {number}"))
}

/// Shape identity depends on the sorted top-level members other than `sha256`.
fn shape(record: &Doc) -> Result<String, String> {
    let Value::Object(held) = record.at("shape")? else {
        return Err(format!("{} states no shape", record.name));
    };
    let mut held: Vec<_> = held.iter().filter(|(name, _)| name != "sha256").collect();
    held.sort_by(|(one, _), (next, _)| one.cmp(next));
    let held = held.into_iter().cloned().collect();
    Ok(settings::shown(&Value::Object(held)))
}

fn named(of: String, record: &Doc, [boot, span]: [&str; 2]) -> Result<Settings, String> {
    let text = |member: &str| record.text(member).map(str::to_owned);
    let number = |member: &str| record.number(member).map(|number| number.to_string());
    let held = vec![
        ("boot", text(boot)?),
        ("commit", text("commit")?),
        ("executable", text("executable_sha256")?),
        ("shape", shape(record)?),
        ("span", number(span)?),
        ("seed", number("seed")?),
        ("load", text("workload_sha256")?),
        ("clock", text("clock")?),
        ("journal", text("journal")?),
    ];
    Ok(Settings::named(of, held))
}

impl Series {
    pub(super) fn full(&self) -> bool {
        self.condition == FULL
    }

    /// The drive of a `full` series is written in order ahead of each side, so its sweeps and its condition
    /// records state `DRIVE_CONDITION`.
    pub(super) fn drive_condition(&self) -> &str {
        match self.full() {
            true => DRIVE_CONDITION,
            false => &self.condition,
        }
    }

    pub(super) fn mixed_when_full(&self) -> Result<(), Refusal> {
        if !self.full() || self.metric == Metric::Mixed {
            return Ok(());
        }
        let (metric, _) = self.words();
        let why = format!(
            "the condition {FULL} is read for the metric mixed alone, and the series is of {metric}"
        );
        Err(refusal("condition", why))
    }

    /// `owned` refuses a cache side whose records of a full side name another count of owners, another
    /// drive, one drive twice, or another setting of `named` than the host's record, and a seed outside the
    /// series' workload.
    pub(super) fn owned(&self, of: &str, cache: &Cache) -> Result<(), Refusal> {
        let (host, kind) = (&cache.side.record, self.workload.kind());
        let owners = settings::owned(host, kind).map_err(unread)?;
        if cache.full.len() != owners.len() {
            let (records, owners) = (cache.full.len(), owners.len());
            let why = format!("{of} names {records} records of a full side for {owners} owners");
            return Err(unread(why));
        }
        let whole = format!("{of}, by the host's record {}", host.name);
        let whole = named(whole, host, ["boot_id", "bytes"]).map_err(unread)?;
        let seed = host.number("seed").map_err(unread)?;
        if !self.workload.seeds().contains(&seed) {
            let why = format!("{of} ran the seed {seed}, which the series' workload does not list");
            return Err(refusal("unlike", why));
        }
        let mut seen = Vec::new();
        for record in cache.full.iter().flatten() {
            let own = drive(record, kind).map_err(unread)?;
            if !owners.contains(&own) {
                let (name, host, owners) = (&record.name, &host.name, owners.join(", "));
                let why = format!("{name} is of the drive {own}, and {host} names {owners}");
                return Err(refusal("unlike", why));
            }
            if seen.contains(&own) {
                let why = format!("two records of a full side of {of} are of the drive {own}");
                return Err(refusal("doubled", why));
            }
            seen.push(own);
            let of = format!("the record of a full side {}", record.name);
            whole.alike(&named(of, record, ["boot", "span_bytes"]).map_err(unread)?)?;
        }
        Ok(())
    }

    fn counts(&self, cache: &Cache) -> Result<Counts, String> {
        let (kind, (_, phase)) = (self.workload.kind(), self.phase());
        let mut counts = Counts {
            requests: 0,
            pressure: 0,
            other: 0,
            failed: 0,
            unevicted: None,
        };
        for record in cache.full.iter().flatten() {
            let (mut evicted, mut found) = (0, 0);
            for at in 0..record.count("phases")? {
                let number = |member: &str| {
                    let read = record.number(&format!("phases.{at}.{member}"));
                    read.map(u128::from)
                };
                evicted += number("evicted")?;
                if record.text(&format!("phases.{at}.phase"))? != phase {
                    continue;
                }
                found += 1;
                counts.requests += number("requests")?;
                counts.failed += number("failed")?;
                let causes = format!("phases.{at}.refused");
                let Value::Object(causes) = record.at(&causes)? else {
                    return Err(format!("{} holds no object at {causes}", record.name));
                };
                for (cause, count) in causes {
                    let Value::Integer(count) = count else {
                        let why = format!("{} counts no refusals under {cause:?}", record.name);
                        return Err(why);
                    };
                    match PRESSURES.contains(&cause.as_str()) {
                        true => counts.pressure += u128::from(*count),
                        false => counts.other += u128::from(*count),
                    }
                }
            }
            if found != 1 {
                let why = format!("{} holds {found} phases {phase}", record.name);
                return Err(why);
            }
            if evicted == 0 && counts.unevicted.is_none() {
                let (name, own) = (&record.name, drive(record, kind)?);
                let why = format!("the owner of {own} evicted nothing in any phase of {name}");
                counts.unevicted = Some(why);
            }
        }
        match counts.requests {
            0 => Err(format!(
                "the records of a full side beside {} count no request in {phase}",
                cache.side.record.name
            )),
            _ => Ok(counts),
        }
    }

    /// `unfilled` returns the fault of a cache side that its host's record leaves whole: an owner with no
    /// record of a full side, an owner that evicted nothing, or a phase that failed or refused for another
    /// cause than pressure more than one request in `SHARE`. Each is the cache's own fault.
    pub(super) fn unfilled(&self, cache: &Cache) -> Result<Option<Fault>, String> {
        let (host, kind) = (&cache.side.record, self.workload.kind());
        if cache.full.iter().any(Option::is_none) {
            let records = cache.full.iter().flatten();
            let held = records.map(|record| drive(record, kind));
            let held = held.collect::<Result<Vec<_>, _>>()?;
            let mut lacking = settings::owned(host, kind)?;
            lacking.retain(|own| !held.contains(own));
            let lacking = lacking.join(" and of ");
            let why = format!("the owner of {lacking} has no record of a full side");
            return Ok(Some(fault("absent", why, true)));
        }
        let counts = self.counts(cache)?;
        if let Some(why) = counts.unevicted {
            return Ok(Some(fault("evicted-nothing", why, true)));
        }
        let (requests, other, failed) = (counts.requests, counts.other, counts.failed);
        Ok(((other + failed) * SHARE > requests).then(|| {
            let (_, phase) = self.phase();
            let why = format!(
                "of {requests} requests of {phase}, {other} were refused for another cause than \
                 pressure and {failed} failed"
            );
            fault("failed", why, true)
        }))
    }

    /// A request that pressure refused has no latency, so past one in `SHARE` the phase's latency is that of
    /// the other requests alone.
    fn pressed(&self, cache: &Cache) -> Result<Option<String>, String> {
        let counts = self.counts(cache)?;
        let (requests, pressure) = (counts.requests, counts.pressure);
        Ok((pressure * SHARE > requests).then(|| {
            let ((_, phase), host) = (self.phase(), &cache.side.record.name);
            format!(
                "{pressure} of {requests} requests of {phase} were refused by pressure, by the \
                 records of a full side beside {host}"
            )
        }))
    }

    /// A row of a `full` series counts where its cache sides ran with the journal open and the running
    /// clock. `build` holds what the whole cache sides state.
    pub(super) fn characterized(&self, build: Option<&Settings>) -> Option<String> {
        let build = build.filter(|_| self.full())?;
        let (journal, clock) = (build.get("journal"), build.get("clock"));
        let counts = journal == JOURNAL_OPEN && CLOCKS_RUNNING.contains(&clock);
        (!counts).then(|| {
            format!(
                "characterization: the cache's side ran with the journal {journal} and the clock \
                 {clock}, and a row counts with the journal open and the running clock"
            )
        })
    }

    /// The raw sides in order show one state of the drive where the most of them gives at most 1.03 of the
    /// least.
    pub(super) fn unrepeated(&self, full: Option<&Full>) -> Option<String> {
        let [least, most] = full?.in_order?;
        (most * 100.0 > least * ORDER_PERCENT).then(|| {
            format!(
                "the raw sides in order differ by more than 3 percent, so the state is not \
                 repeatable: the least gave {least:.0} payload bytes a second and the most {most:.0}"
            )
        })
    }

    /// The side that the series puts next behind the cache side of the pair at `pair`.
    fn behind(&self, pair: usize) -> Option<&Side> {
        let sides = self.pairs.iter().enumerate().flat_map(|(at, pair)| {
            let raw = pair.raw.as_ref().map(|raw| (at, false, raw));
            let cache = pair.cache.as_ref().map(|cache| (at, true, &cache.side));
            match pair.raw_first {
                true => [raw, cache],
                false => [cache, raw],
            }
        });
        let mut sides = sides.flatten();
        sides.find(|(at, cache, _)| *cache && *at == pair)?;
        sides.next().map(|(_, _, side)| side)
    }

    /// `left_read` returns the payload rate of the raw point over the span as the cache left it, or why the
    /// point gives no figure: it was cut, it holds no five seconds behind the burst, or a drive stood idle.
    /// It refuses a point that stands elsewhere than behind the first whole cache side and ahead of the next
    /// side's condition, one that made a condition itself, and one of other settings than the ceiling and
    /// the whole pairs' raw sides.
    fn left_read(
        &self,
        left: &Left,
        (sound, whole): (&[usize], &[usize]),
        ceiling: &Ceiling,
    ) -> Result<Result<f64, String>, Refusal> {
        let (record, first) = (&left.record, sound.first());
        if first.map(|at| *at as u64 + 1) != Some(left.pair) {
            let first = first.map_or("no pair's".to_owned(), |at| format!("pair {}'s", at + 1));
            let (name, pair) = (&record.name, left.pair);
            let why = format!(
                "{name} stands behind pair {pair}, and the cache's first whole run is {first}"
            );
            return Err(refusal("order", why));
        }
        if let Some(why) = ended(record).map_err(unread)? {
            return Ok(Err(why));
        }
        let own = record.text("condition.name").map_err(unread)?;
        if own != AS_FOUND {
            let name = &record.name;
            let why = format!(
                "{name} made the condition {own} itself, and the left state is the span as the \
                 cache left it"
            );
            return Err(refusal("unlike", why));
        }
        let at = left.pair as usize - 1;
        let cache = self.pairs[at].cache.as_ref().map(|cache| &cache.side);
        let cache = cache.expect("a pair whose cache side ran whole holds that side");
        let ended_us = extent(&cache.record).map_err(unread)?[1];
        let began = record.number("fio_start_us").map_err(unread)?;
        let next = self.behind(at).map(|side| side.conditioned_us);
        if began <= ended_us || next.is_some_and(|next| began >= next) {
            let next = next.map_or("none".to_owned(), |next| next.to_string());
            let name = &record.name;
            let why = format!(
                "{name} began at {began}, where the cache side ahead of it ended at {ended_us} \
                 and the next writing of the span in order ended at {next}"
            );
            return Err(refusal("order", why));
        }
        let of = format!("the left state {}", record.name);
        let own = settings::point(of, record, LEFT, self).map_err(unread)?;
        ceiling.settings.without(&["condition"]).alike(&own)?;
        for at in whole {
            let raw = self.pairs[*at].raw.as_ref();
            let raw = raw.expect("a whole pair holds both sides");
            let of = format!("the raw side of pair {}", at + 1);
            let raw = settings::raw(of, raw, self).map_err(unread)?;
            raw.without(&["condition"]).alike(&own)?;
        }
        if let Some(why) = self.short(record, "").map_err(unread)? {
            return Ok(Err(why));
        }
        if self.load == Load::Saturation {
            split_as_settled(record).map_err(unread)?;
        }
        if let Some(why) = idle(record, "rungs").map_err(unread)? {
            return Ok(Err(why));
        }
        self.raw_rate(record).map(Ok).map_err(unread)
    }

    /// `filled` returns `None` for a series of another condition than `full`. `whole` holds the indices of
    /// the whole pairs.
    pub(super) fn filled(
        &self,
        whole: &[usize],
        ceiling: &Ceiling,
    ) -> Result<Option<Full>, Refusal> {
        if !self.full() {
            return Ok(None);
        }
        let mut sound = Vec::new();
        for (at, pair) in self.pairs.iter().enumerate() {
            let fault = pair
                .cache
                .as_ref()
                .map(|cache| self.cache_fault(cache, true));
            if let Some(None) = fault.transpose().map_err(unread)? {
                sound.push(at);
            }
        }
        let mut pressed = None;
        for at in whole {
            let cache = self.pairs[*at].cache.as_ref();
            let cache = cache.expect("a whole pair holds both sides");
            pressed = pressed.or(self.pressed(cache).map_err(unread)?);
        }
        let raws = whole.iter().filter_map(|at| self.pairs[*at].raw.as_ref());
        let rates = raws.map(|raw| self.raw_rate(&raw.record));
        let rates = rates.collect::<Result<Vec<_>, _>>().map_err(unread)?;
        let least = rates.iter().copied().reduce(f64::min);
        let in_order = least.zip(rates.iter().copied().reduce(f64::max));
        let left = self.left.as_ref();
        let left = left.map(|left| self.left_read(left, (&sound, whole), ceiling));
        Ok(Some(Full {
            sound,
            left: left.transpose()?,
            in_order: in_order.map(|(least, most)| [least, most]),
            pressed,
        }))
    }
}
