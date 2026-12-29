use std::collections::HashMap;

use super::super::unit::{Refusal, refusal};
use super::ceiling::{Ceiling, made_when_stated};
use super::series::{Load, Metric, Pair, Series, Side};
use super::settings::{self, Settings};
use crate::measure::reader::Value;

const PAIRS_LEAST: usize = 10;
const UNTRUSTED: &str = "segment-untrusted";

pub(super) struct Judged {
    pub(super) series: Series,
    pub(super) ceiling: Ceiling,
    pub(super) build: Option<Settings>,
}

pub(super) fn unread(why: String) -> Refusal {
    refusal("unread", why)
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
        let sides = self.pairs.iter().flat_map(|pair| [&pair.raw, &pair.cache]);
        let mut records = HashMap::new();
        for record in sides.flatten().map(|side| &side.record) {
            if let Some(other) = records.insert(&record.sha256, &record.name) {
                let why = format!("{} and {other} are one record of two sides", record.name);
                return Err(refusal("doubled", why));
            }
        }
        Ok(())
    }

    fn untrusted(&self, side: &Side) -> bool {
        let clock = |side: &Side| side.record.text("clock").unwrap_or_default() == UNTRUSTED;
        let mut sides = self.pairs.iter().filter_map(|pair| pair.cache.as_ref());
        clock(side) && sides.any(|side| matches!(cut(side), Ok(None)) && !clock(side))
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
        if let Some(cache) = &pair.cache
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
            Some(cache) if whole(cache).map_err(unread)? => self.built(name("cache"), cache, build),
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
            let cache = pair.cache.as_ref();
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
        let (ceiling, mut build) = (self.held_ceiling()?, None);
        for (at, pair) in self.pairs.iter().enumerate() {
            self.compared((at, pair), &ceiling, &mut build)?;
        }
        Ok(Judged {
            series: self,
            ceiling,
            build,
        })
    }
}
