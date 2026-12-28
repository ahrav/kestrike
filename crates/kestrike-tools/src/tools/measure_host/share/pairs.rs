use std::collections::HashMap;

use super::super::unit::{Refusal, refusal};
use super::ceiling::{Ceiling, idle, late};
use super::series::{Cache, Doc, Load, Metric, Pair, Series, Side};
use super::settings::{self, Settings};
use crate::measure::reader::Value;

const PAIRS_LEAST: usize = 10;
const UNTRUSTED: &str = "segment-untrusted";
const RAW_BAND: [f64; 2] = [0.85, 1.15];
const MEAN_BAND: [f64; 2] = [0.97, 1.05];
const OWN_VOIDS_MOST: usize = 1;
const OWN_WORDS: [&str; 4] = ["missing", "judge", "idle", "apart"];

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

impl Series {
    pub(super) fn phase(&self) -> (&'static str, &'static str) {
        match (self.metric, self.load) {
            (Metric::Hit, Load::Saturation) => ("phases.2", "saturation"),
            (Metric::Fill, Load::Saturation) => ("phases.0", "load"),
            _ => ("phases.1", "steady"),
        }
    }

    fn distinct(&self) -> Result<(), Refusal> {
        let sides = self.pairs.iter().flat_map(|pair| {
            let cache = pair.cache.as_ref().map(|cache| &cache.side);
            [pair.raw.as_ref(), cache]
        });
        let mut records = HashMap::new();
        for record in sides.flatten().map(|side| &side.record) {
            if let Some(other) = records.insert(&record.sha256, &record.name) {
                let why = format!("{} and {other} are one record of two sides", record.name);
                return Err(refusal("doubled", why));
            }
        }
        Ok(())
    }

    pub(super) fn raw_rate(&self, record: &Doc) -> Result<f64, String> {
        match self.load {
            Load::Saturation => record.figure("settled.payload_bytes_per_s"),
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
        if let Some(why) = late(raw) {
            return Ok(Some(fault("late", format!("the raw side: {why}"), false)));
        }
        if let Some(why) = self.short(record, "")? {
            return Ok(Some(fault("short", why, false)));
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

    fn cache_fault(&self, side: &Side) -> Result<Option<Fault>, String> {
        let (record, (phase, _)) = (&side.record, self.phase());
        if let Some(why) = cut(side)? {
            let word = record.text("refusal.word").unwrap_or("cut");
            let conditioned = side.condition.number("exit")? == 0;
            return Ok(Some(match conditioned {
                true => fault(word, why, word == "cut" || OWN_WORDS.contains(&word)),
                false => fault("cut", why, false),
            }));
        }
        if self.untrusted(side) {
            let why = "its clock lost a segment, and not each pair's did";
            return Ok(Some(fault(UNTRUSTED, why, false)));
        }
        let began = record.number("phases.0.begin_us")?;
        let ahead = (began < side.released_us)
            .then(|| format!("it began at {began} by its record, ahead of its release"));
        if let Some(why) = late(side).or(ahead) {
            return Ok(Some(fault("late", format!("the cache side: {why}"), true)));
        }
        let requests = |name: &str| record.number(&format!("{phase}.requests.{name}"));
        let (all, refused) = (requests("all")?, requests("refused")?);
        let failed = requests("failed")?;
        if (u128::from(refused) + u128::from(failed)) * 1_000 > u128::from(all) {
            let why = format!("of {all} requests {refused} were refused and {failed} failed");
            return Ok(Some(fault("failed", why, true)));
        }
        let ahead = format!("{phase}.");
        if let Some(why) = self.short(record, &ahead)? {
            return Ok(Some(fault("short", why, false)));
        }
        let owners = match self.load {
            Load::Saturation => format!("{ahead}settled.owners"),
            Load::Half | Load::Ninety => format!("{ahead}owners"),
        };
        let idle = idle(record, &owners)?;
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
            Some(cache) => self.cache_fault(&cache.side)?,
            None => Some(absent("cache", pair.raw.is_some())),
        };
        let own = cache.as_ref().is_some_and(|fault| fault.own);
        Ok(raw.or(cache).map(|fault| Fault { own, ..fault }))
    }

    fn untrusted(&self, side: &Side) -> bool {
        let clock = |side: &Side| side.record.text("clock").unwrap_or_default() == UNTRUSTED;
        let mut sides = self.pairs.iter().filter_map(|pair| pair.cache.as_ref());
        clock(side) && sides.any(|cache| !clock(&cache.side))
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
            self.built(name("cache"), cache, build)?;
        }
        for (side, settings) in &sides {
            let of = format!("the condition {}", side.condition.name);
            let made =
                settings::condition(of, &side.condition, self.workload.kind()).map_err(unread)?;
            made.alike(settings)?;
            ceiling.settings.alike(settings)?;
        }
        match &sides[..] {
            [(_, raw), (_, cache)] => {
                let unpaced = raw.get(settings::OFFERED) == settings::UNPACED;
                let mixed = (self.metric, self.load) == (Metric::Mixed, Load::Saturation);
                match mixed && unpaced {
                    true => raw.without(&[settings::OFFERED]).alike(cache),
                    false => raw.alike(cache),
                }
            }
            _ => Ok(()),
        }
    }

    fn built(&self, of: String, cache: &Side, build: &mut Option<Settings>) -> Result<(), Refusal> {
        let own = settings::build(of, &cache.record).map_err(unread)?;
        if [own.get("commit"), own.get("executable")] != [&self.commit, &self.executable] {
            let (commit, executable) = (own.get("commit"), own.get("executable"));
            let why = format!(
                "the series is of the build {} with the executable {}, and a cache side of the \
                 build {commit} with the executable {executable}",
                self.commit, self.executable
            );
            return Err(refusal("unlike", why));
        }
        if self.untrusted(cache) {
            return Ok(());
        }
        match build {
            Some(first) => first.alike(&own),
            None => {
                *build = Some(own);
                Ok(())
            }
        }
    }

    fn ordered(&self) -> Result<(), Refusal> {
        let mut last = 0;
        for (at, pair) in self.pairs.iter().enumerate() {
            let raw = pair.raw.as_ref();
            let cache = pair.cache.as_ref().map(|cache| &cache.side);
            let sides = if pair.raw_first {
                [raw, cache]
            } else {
                [cache, raw]
            };
            for side in sides.into_iter().flatten() {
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
                let failed = cut(side).map_err(unread)?.is_some();
                let ended = side.record.number("phases.2.end_us").unwrap_or(0);
                let work = side.first_us.max(ended);
                last = if failed { side.conditioned_us } else { work };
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
        self.distinct()?;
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
        if !whole.is_empty() && (raw_first == 0 || raw_first == whole.len()) {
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
