use std::collections::HashMap;

use super::super::figure::COUNTED_LEAST_US;
use super::super::unit::{Refusal, refusal};
use super::ceiling::{Ceiling, OPENED_US, idle, late, made_when_stated, split_as_settled};
use super::series::{Cache, Doc, Load, Metric, Pair, Series, Side};
use super::settings::{self, Settings};
use crate::measure::reader::Value;

const PAIRS_LEAST: usize = 10;
const UNTRUSTED: &str = "segment-untrusted";
const SOUND: [&str; 2] = ["segment", "scripted"];
const RAW_BAND: [f64; 2] = [0.85, 1.15];
const MEAN_BAND: [f64; 2] = [0.97, 1.05];
const OWN_VOIDS_MOST: usize = 1;
const OWN_WORDS: [&str; 6] = ["missing", "serving", "judge", "queue", "idle", "apart"];
const CALL_WORDS: [&str; 5] = ["doubled", "another-drive", "stale", "unlike", "generator"];

pub(super) struct Void {
    pub(super) pair: usize,
    pub(super) fault: Fault,
}

pub(super) struct Fault {
    pub(super) word: String,
    pub(super) why: String,
    pub(super) own: bool,
}

fn fault(word: &str, why: impl Into<String>, own: bool) -> Fault {
    Fault {
        word: word.to_owned(),
        why: why.into(),
        own,
    }
}

pub(super) struct Judged {
    pub(super) series: Series,
    pub(super) ceiling: Ceiling,
    pub(super) build: Option<Settings>,
    pub(super) whole: Vec<usize>,
    pub(super) voids: Vec<Void>,
    pub(super) unjudged: Option<String>,
}

pub(super) fn unread(why: String) -> Refusal {
    refusal("unread", why)
}

pub(super) fn summed(doc: &Doc, list: &str, member: &str) -> Result<f64, String> {
    let items = (0..doc.count(list)?).map(|at| doc.figure(&format!("{list}.{at}.{member}")));
    items.sum()
}

/// `most_payload` returns no less than the sum of a rung's queues' own payload bytes a second. The record rounds the
/// rate of each part down, and then their sum.
pub(super) fn most_payload(doc: &Doc, rung: &str, metric: Metric) -> Result<f64, String> {
    let ran = settings::ran(doc, rung, metric)?;
    let rounded = doc.count(&format!("{rung}.parts"))? + 1;
    let rate = doc.figure(&format!("{rung}.payload_bytes_per_s"))? + rounded as f64;
    Ok(rate * ran.longest as f64 / ran.shortest as f64)
}

/// `most_requests` returns no less than the sum of a rung's queues' own requests a second.
pub(super) fn most_requests(doc: &Doc, rung: &str, metric: Metric) -> Result<f64, String> {
    let ran = settings::ran(doc, rung, metric)?;
    let sides = settings::driven(metric).iter();
    let counts = sides.map(|side| doc.number(&format!("{rung}.{side}.requests")));
    let counts = counts.map(|count| count.map(|count| count as f64));
    let requests = counts.sum::<Result<f64, _>>()?;
    Ok(requests * 1_000.0 / ran.shortest as f64)
}

type Most = fn(&Doc, &str, Metric) -> Result<f64, String>;

pub(super) fn summed_most(doc: &Doc, metric: Metric, most: Most) -> Result<f64, String> {
    let rungs = 0..doc.count("rungs")?;
    let rates = rungs.map(|at| most(doc, &format!("rungs.{at}"), metric));
    rates.sum()
}

pub(super) fn cut(side: &Side) -> Result<Option<String>, String> {
    for record in [&side.condition, &side.record] {
        let (exit, stated) = (record.number("exit")?, record.at("refusal")?);
        let (name, refusal) = (&record.name, settings::shown(stated));
        if exit != 0 {
            return Ok(Some(format!("{name} ended with exit {exit}: {refusal}")));
        }
        if *stated != Value::Null {
            return Err(format!("{name} reads exit 0 beside the refusal {refusal}"));
        }
    }
    Ok(None)
}

fn extent(record: &Doc) -> Result<[u64; 2], String> {
    let [begin, end] = match record.at("extent") {
        Ok(_) => ["extent.begin_us", "extent.end_us"],
        Err(_) => ["phases.0.begin_us", "phases.2.end_us"],
    };
    Ok([record.number(begin)?, record.number(end)?])
}

pub(super) fn off_time(side: &Side, began: u64) -> Option<String> {
    let behind = began.checked_sub(side.released_us);
    let own = !behind.is_some_and(|us| us <= OPENED_US);
    let own = own.then(|| {
        format!(
            "it began at {began} by its record, where its release stands at {} and a begin at most \
             {OPENED_US} us behind it",
            side.released_us
        )
    });
    late(side).or(own)
}

/// A record of exit 0 stands for one side in all of `held`. The ceiling's point is one side of each
/// series that names both its record and its condition.
pub(super) fn distinct(held: &[Series]) -> Result<(), Refusal> {
    let mut records = HashMap::new();
    for (at, series) in held.iter().enumerate() {
        let sides = series.pairs.iter().flat_map(|pair| {
            let cache = pair.cache.as_ref().map(|cache| &cache.side);
            [pair.raw.as_ref(), cache]
        });
        let sides = sides.flatten().map(|side| (side, None));
        let point = series.point.iter().map(|point| {
            let own = [&point.record.sha256, &point.condition.sha256];
            (point, Some(own))
        });
        let named = sides.chain(point).flat_map(|(side, point)| {
            [&side.record, &side.condition].map(|record| (record, point))
        });
        let named = named.filter(|(record, _)| !matches!(record.number("exit"), Ok(1..)));
        for (record, point) in named {
            let own = (at, &record.name, point);
            let Some((first, name, earlier)) = records.insert(&record.sha256, own) else {
                continue;
            };
            if first != at && point.is_some() && earlier == point {
                continue;
            }
            let of = match first == at {
                true => series.name.clone(),
                false => format!("{} and {}", held[first].name, series.name),
            };
            let why = format!("{name} and {} are one record of two sides", record.name);
            return Err(refusal("doubled", why).within(&of));
        }
    }
    Ok(())
}

impl Series {
    pub(super) fn phase(&self) -> (&'static str, &'static str) {
        match (self.metric, self.load) {
            (Metric::Hit, Load::Saturation) => ("phases.2", "saturation"),
            (Metric::Fill, Load::Saturation) => ("phases.0", "load"),
            _ => ("phases.1", "steady"),
        }
    }

    pub(super) fn raw_rate(&self, record: &Doc) -> Result<f64, String> {
        match self.load {
            Load::Saturation => Ok(record.number("settled.payload_bytes_per_s")? as f64),
            Load::Half | Load::Ninety => summed(record, "rungs", "payload_bytes_per_s"),
        }
    }

    fn short(&self, doc: &Doc, ahead: &str) -> Result<Option<String>, String> {
        let short =
            self.load == Load::Saturation && *doc.at(&format!("{ahead}settled"))? == Value::Null;
        let why = || {
            format!(
                "{} holds no five seconds behind the drive's burst",
                doc.name
            )
        };
        Ok(short.then(why))
    }

    fn raw_fault(&self, raw: &Side, ceiling: &Ceiling) -> Result<Option<Fault>, String> {
        let record = &raw.record;
        if let Some(why) = cut(raw)? {
            return Ok(Some(fault("cut", why, false)));
        }
        if let Some(why) = off_time(raw, record.number("fio_start_us")?) {
            return Ok(Some(fault("late", format!("the raw side: {why}"), false)));
        }
        if let Some(why) = self.short(record, "")? {
            return Ok(Some(fault("short", why, false)));
        }
        if self.load == Load::Saturation {
            split_as_settled(record)?;
        }
        if let Some(why) = idle(record, "rungs")? {
            return Ok(Some(fault("idle", why, false)));
        }
        let held = self.raw_rate(record)?;
        let (against, of) = match self.load {
            Load::Saturation => (ceiling.payload_per_s, "ceiling"),
            Load::Half | Load::Ninety => (self.offered_per_s(), "offered load"),
        };
        let outside = !(RAW_BAND[0]..=RAW_BAND[1]).contains(&(held / against));
        Ok(outside.then(|| {
            let why = format!(
                "the raw side gave {held:.0} payload bytes a second, outside 0.85 to 1.15 of the \
                 {of} of {against:.0}"
            );
            fault("band", why, false)
        }))
    }

    fn cache_fault(&self, side: &Side, raw_ran: bool) -> Result<Option<Fault>, String> {
        let record = &side.record;
        if let Some(why) = cut(side)? {
            if side.condition.number("exit")? != 0 {
                return Ok(Some(fault("cut", why, false)));
            }
            let word = match record.at("refusal")? {
                Value::Null => return Ok(Some(fault("cut", why, true))),
                _ => record.text("refusal.word")?,
            };
            let own = OWN_WORDS.contains(&word);
            if !own && !CALL_WORDS.contains(&word) {
                return Err(format!(
                    "{} is refused by the unknown word {word}",
                    record.name
                ));
            }
            return Ok(Some(fault(word, why, own)));
        }
        let late = off_time(side, extent(record)?[0]);
        if self.untrusted(side) {
            let own = self.served_fault(record, raw_ran)?;
            let own = own.filter(|found| found.own);
            let why = "its clock lost a segment, and not each pair's did";
            let why = match &own {
                Some(found) => format!("{why}; its own fault is {}: {}", found.word, found.why),
                None => why.to_owned(),
            };
            return Ok(Some(fault(UNTRUSTED, why, own.is_some())));
        }
        match late {
            Some(why) => Ok(Some(fault("late", format!("the cache side: {why}"), true))),
            None => self.served_fault(record, raw_ran),
        }
    }

    fn settled_as_counted(&self, record: &Doc, phase: &str, span_us: u64) -> Result<(), String> {
        let (name, settled) = (&record.name, format!("{phase}.settled"));
        let number = |of: &str, member: &str| record.number(&format!("{of}.{member}"));
        let (bytes, stated) = (number(&settled, "bytes")?, number(&settled, "bytes_per_s")?);
        let owners = 0..record.count(&format!("{settled}.owners"))?;
        let owners =
            owners.map(|at| number(&settled, &format!("owners.{at}.bytes")).map(u128::from));
        let owners = owners.sum::<Result<u128, _>>()?;
        if u128::from(bytes) != owners {
            return Err(format!(
                "{name} states {bytes} settled bytes, and those of its owners sum to {owners}"
            ));
        }
        let rate = u128::from(bytes) * 1_000_000 / u128::from(span_us);
        if u128::from(stated) != rate {
            return Err(format!(
                "{name} states a settled rate of {stated} bytes a second, and its {bytes} bytes over \
                 {span_us} us give {rate}"
            ));
        }
        let Value::Integer(burst) = record.at(&format!("{settled}.burst_bytes"))? else {
            let (from, seconds) = (number(phase, "begin_us")?, number(&settled, "burst_s")?);
            let begin = number(&settled, "begin_us")?;
            let behind = begin.checked_sub(from).map(u128::from);
            return match behind == Some(u128::from(seconds) * 1_000_000) {
                true => Ok(()),
                false => Err(format!(
                    "{name} states a settled begin of {begin}, and its {phase} began at {from} and \
                     leaves out {seconds} seconds"
                )),
            };
        };
        let drives = self.sweeps.len();
        let part = burst.div_ceil(drives as u64);
        for at in 0..drives {
            let bytes = |of: &str| number(of, &format!("owners.{at}.bytes"));
            let left_out = bytes(phase)?.saturating_sub(bytes(&settled)?);
            if left_out < part {
                let serial = record.text(&format!("{settled}.owners.{at}.serial"))?;
                return Err(format!(
                    "{name} leaves {left_out} bytes of {serial} out of its settled count, and that \
                     drive's own part of the burst is {part}"
                ));
            }
        }
        Ok(())
    }

    fn served_fault(&self, record: &Doc, raw_ran: bool) -> Result<Option<Fault>, String> {
        let (phase, _) = self.phase();
        let number = |name: &str| record.number(&format!("{phase}.{name}"));
        let (all, refused) = (number("requests.all")?, number("requests.refused")?);
        let failed = number("requests.failed")?;
        if all == 0 {
            return Err(format!("{} counts no request in {phase}", record.name));
        }
        if (u128::from(refused) + u128::from(failed)) * 1_000 > u128::from(all) {
            let why = format!("of {all} requests {refused} were refused and {failed} failed");
            return Ok(Some(fault("failed", why, true)));
        }
        if let Some(why) = self.short(record, &format!("{phase}."))? {
            return Ok(Some(fault("short", why, raw_ran)));
        }
        let (owners, counted) = match (self.load, self.metric) {
            (Load::Saturation, _) => {
                let span = number("end_us")?.checked_sub(number("settled.begin_us")?);
                let span = span.ok_or(format!("{} settles behind its {phase}", record.name))?;
                if span < COUNTED_LEAST_US {
                    let why = format!("{} counts {span} us behind the burst", record.name);
                    return Ok(Some(fault("short", why, raw_ran)));
                }
                self.settled_as_counted(record, phase, span)?;
                ("settled.owners", number("settled.bytes_per_s")?)
            }
            (_, Metric::Hit) => ("owners", number("latency.hits.count")?),
            _ => ("owners", record.number("latency.count")?),
        };
        let nothing = (counted == 0).then(|| format!("{} counts nothing in {phase}", record.name));
        let undue = matches!(record.at("delivered.ppm"), Ok(Value::Null)).then(|| {
            format!(
                "{} had no get of steady due while each owner was offered load",
                record.name
            )
        });
        let idle = idle(record, &format!("{phase}.{owners}"))?.or(nothing);
        let idle = idle.or(undue);
        Ok(idle.map(|why| fault("idle", why, true)))
    }

    fn void(&self, pair: &Pair, ceiling: &Ceiling) -> Result<Option<Fault>, String> {
        let absent =
            |side: &str, own| fault("absent", format!("the {side} side has no record"), own);
        let raw = match &pair.raw {
            Some(raw) => self.raw_fault(raw, ceiling)?,
            None => Some(absent("raw", false)),
        };
        let cache = match &pair.cache {
            Some(cache) => self.cache_fault(&cache.side, raw.is_none())?,
            None => {
                let stopped = raw.as_ref().is_some_and(|fault| fault.word == "cut");
                let own = pair.raw.is_some() && !(pair.raw_first && stopped);
                Some(absent("cache", own))
            }
        };
        let (own, other) = match cache {
            Some(fault) if fault.own => (Some(fault), None),
            cache => (None, cache),
        };
        Ok(own.or(raw).or(other))
    }

    fn untrusted(&self, side: &Side) -> bool {
        fn clock(side: &Side) -> &str {
            side.record.text("clock").unwrap_or_default()
        }
        let sides = self.pairs.iter().filter_map(|pair| pair.cache.as_ref());
        let mut sides = sides.map(|cache| &cache.side);
        let sound = |side: &Side| matches!(cut(side), Ok(None)) && SOUND.contains(&clock(side));
        clock(side) == UNTRUSTED && sides.any(sound)
    }

    /// The figures of a paced load compare the raw side's whole run with the cache's whole phase.
    fn whole_run(&self, of: &str, raw: &Side) -> Result<(), Refusal> {
        if self.load == Load::Saturation {
            return Ok(());
        }
        let record = &raw.record;
        let own = settings::left_out(record, "settled").map_err(unread)?;
        let none = ["0", "unstated"].map(|seconds| settings::burst(seconds, "unstated"));
        let burst = own.map(|(_, burst)| burst);
        let burst = burst.filter(|burst| !none.contains(burst));
        let mut ahead_s = 0;
        for at in 0..record.count("rungs").map_err(unread)? {
            let path = format!("rungs.{at}.load_ahead_s");
            ahead_s = match record.at(&path) {
                Err(_) | Ok(Value::Null) => ahead_s,
                Ok(Value::Integer(own)) => ahead_s.max(*own),
                Ok(_) => {
                    let why = format!("{} holds another form of {path}", record.name);
                    return Err(unread(why));
                }
            };
        }
        let left_out = match (burst, ahead_s) {
            (Some(burst), _) => format!("a burst of {burst}"),
            (None, 0) => return Ok(()),
            (None, ahead_s) => format!("{ahead_s} seconds of load ahead of its count"),
        };
        let (name, phase) = (&record.name, self.phase().1);
        let why = format!(
            "{of} left out {left_out} by {name}, and the cache side counts its whole {phase}"
        );
        Err(refusal("unlike", why))
    }

    fn compared(
        &self,
        (at, pair): (usize, &Pair),
        ceiling: &Ceiling,
        build: &mut Option<Settings>,
    ) -> Result<(), Refusal> {
        let name = |side: &str| format!("the {side} side of pair {}", at + 1);
        let whole = |side: &Side| cut(side).map(|cut| cut.is_none());
        let mut sides = Vec::new();
        if let Some(raw) = &pair.raw
            && whole(raw).map_err(unread)?
        {
            sides.push((raw, settings::raw(name("raw"), raw, self).map_err(unread)?));
            self.whole_run(&name("raw"), raw)?;
        }
        if let Some(Cache { side: cache, .. }) = &pair.cache
            && whole(cache).map_err(unread)?
        {
            let (ran, own) = (cache.record.text("workload_sha256"), self.workload.sha256());
            let ran = ran.map_err(unread)?;
            if ran != own {
                let of = name("cache");
                let why = format!("{of} ran the workload {ran} and the series is of {own}");
                return Err(refusal("unlike", why));
            }
            let side = settings::cache(name("cache"), cache, self);
            sides.push((cache, side.map_err(unread)?));
        }
        for (side, settings) in &sides {
            made_when_stated(side)?;
            let of = format!("the condition {}", side.condition.name);
            let made =
                settings::condition(of, &side.condition, self.workload.kind()).map_err(unread)?;
            made.alike(settings)?;
            settings::declared(self).alike(settings)?;
            ceiling.settings.alike(settings)?;
        }
        if let [(_, raw), (_, cache)] = &sides[..] {
            let mixed = (self.metric, self.load) == (Metric::Mixed, Load::Saturation);
            match (mixed, raw.get(settings::OFFERED)) {
                (false, _) => raw.alike(cache)?,
                (true, settings::UNPACED) => raw.without(&[settings::OFFERED]).alike(cache)?,
                (true, rate) => {
                    let rate = format!("{rate}, where a mix at saturation asks unpaced");
                    raw.clone().with(settings::OFFERED, rate).alike(cache)?;
                }
            }
        }
        match &pair.cache {
            Some(Cache { side, .. }) if whole(side).map_err(unread)? => {
                self.built(name("cache"), side, build)
            }
            _ => Ok(()),
        }
    }

    fn built(&self, of: String, cache: &Side, build: &mut Option<Settings>) -> Result<(), Refusal> {
        let own = settings::build(of, &cache.record, self.workload.kind()).map_err(unread)?;
        if [own.get("commit"), own.get("executable")] != [&self.commit, &self.executable] {
            let (commit, executable) = (own.get("commit"), own.get("executable"));
            let why = format!(
                "the series is of the build {} with the executable {}, and a cache side of the \
                 build {commit} with the executable {executable}",
                self.commit, self.executable
            );
            return Err(refusal("unlike", why));
        }
        let untrusted = self.untrusted(cache);
        let own = match untrusted {
            true => own.without(&["clock"]),
            false => own,
        };
        if let Some(held) = build {
            held.alike(&own)?;
            if untrusted {
                return Ok(());
            }
        }
        *build = Some(own);
        Ok(())
    }

    fn ordered(&self) -> Result<(), Refusal> {
        let mut last = 0;
        for (at, pair) in self.pairs.iter().enumerate() {
            let raw = pair.raw.as_ref().map(|raw| (raw, false));
            let cache = pair.cache.as_ref().map(|cache| (&cache.side, true));
            let sides = if pair.raw_first {
                [raw, cache]
            } else {
                [cache, raw]
            };
            for (side, cache) in sides.into_iter().flatten() {
                let own = [side.conditioned_us, side.released_us, side.first_us];
                if !own.is_sorted() {
                    let why = format!(
                        "a side of pair {} was conditioned, released and first asked at {own:?}",
                        at + 1
                    );
                    return Err(refusal("order", why));
                }
                if side.conditioned_us <= last {
                    let why = format!(
                        "a side of pair {} was conditioned at {}, ahead of the work at {last} \
                         of a side that the series puts before it",
                        at + 1,
                        side.conditioned_us
                    );
                    return Err(refusal("order", why));
                }
                last = match (cut(side).map_err(unread)?, cache) {
                    (Some(_), _) => side.conditioned_us,
                    (None, true) => side.first_us.max(extent(&side.record).map_err(unread)?[1]),
                    (None, false) => side.first_us,
                };
            }
        }
        Ok(())
    }

    pub(super) fn judged(self) -> Result<Judged, Refusal> {
        if !["fresh", "preconditioned"].contains(&self.condition.as_str()) {
            let why = format!("no share is read under the condition {}", self.condition);
            return Err(refusal("condition", why));
        }
        let (named, set) = (self.pairs.len(), self.set);
        if named < PAIRS_LEAST || named as u64 != set {
            let why = format!(
                "it holds {named} pairs where {set} were set ahead of the first run, and \
                 {PAIRS_LEAST} are the least"
            );
            return Err(refusal("count", why));
        }
        self.ordered()?;
        let ceiling = self.held_ceiling()?;
        let (mut build, mut whole, mut voids) = (None, Vec::new(), Vec::new());
        for (at, pair) in self.pairs.iter().enumerate() {
            self.compared((at, pair), &ceiling, &mut build)?;
            match self.void(pair, &ceiling).map_err(unread)? {
                None => whole.push(at),
                Some(fault) => voids.push(Void {
                    pair: at + 1,
                    fault,
                }),
            }
        }
        let raw_first = whole.iter().filter(|at| self.pairs[**at].raw_first).count();
        if whole.len() >= PAIRS_LEAST && (raw_first == 0 || raw_first == whole.len()) {
            let why = "every whole pair ran the same side first".to_owned();
            return Err(refusal("order", why));
        }
        let unjudged = self.unjudged(&whole, &voids, &ceiling).map_err(unread)?;
        Ok(Judged {
            series: self,
            ceiling,
            build,
            whole,
            voids,
            unjudged,
        })
    }

    fn unjudged(
        &self,
        whole: &[usize],
        voids: &[Void],
        ceiling: &Ceiling,
    ) -> Result<Option<String>, String> {
        if whole.len() < PAIRS_LEAST {
            let (count, least) = (whole.len(), PAIRS_LEAST);
            let first = voids.first().map_or(String::new(), |void| {
                let Fault { word, why, .. } = &void.fault;
                format!("; pair {} is void first, as {word}: {why}", void.pair)
            });
            return Ok(Some(format!("{count} whole pairs, under {least}{first}")));
        }
        let own = voids.iter().filter(|void| void.fault.own).count();
        if own > OWN_VOIDS_MOST {
            let why = format!("{own} pairs are void by the cache's own refusals or failures");
            return Ok(Some(why));
        }
        if self.load != Load::Saturation {
            return Ok(None);
        }
        let raws = whole.iter().filter_map(|at| self.pairs[*at].raw.as_ref());
        let rates = raws.map(|raw| self.raw_rate(&raw.record));
        let rates = rates.collect::<Result<Vec<_>, _>>()?;
        let mean = rates.iter().sum::<f64>() / rates.len() as f64 / ceiling.payload_per_s;
        let outside = !(MEAN_BAND[0]..=MEAN_BAND[1]).contains(&mean);
        Ok(outside.then(|| {
            format!("the raw sides' mean is {mean:.4} of the ceiling, outside 0.97 to 1.05")
        }))
    }
}

#[cfg(test)]
#[path = "pairs_tests.rs"]
mod tests;
