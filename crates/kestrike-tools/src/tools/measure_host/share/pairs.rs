use super::super::unit::{Refusal, refusal};
use super::series::{Cache, Doc, Load, Metric, Pair, Series, Side};
use super::settings::{self, Settings};
use crate::measure::reader::Value;
use crate::measure::workload::Workload;

const PAIRS_LEAST: usize = 10;
const UNTRUSTED: &str = "segment-untrusted";
const REST_US: u64 = 60_000_000;
const LATE_US: u64 = 1_000_000;
const OPENED_US: u64 = 10_000_000;
const OFFERED_WITHIN: f64 = 0.01;
const RAW_BAND: [f64; 2] = [0.85, 1.15];
const MEAN_BAND: [f64; 2] = [0.97, 1.05];
const OWN_VOIDS_MOST: usize = 1;
const OWN_VOIDS: [&str; 3] = ["failed", "judge", "missing"];

pub(super) struct Ceiling {
    pub(super) settings: Settings,
    pub(super) payload_per_s: f64,
    pub(super) one_queue_per_s: Option<u64>,
    pub(super) in_flight: u64,
}

pub(super) struct Void {
    pub(super) pair: usize,
    pub(super) word: String,
    pub(super) why: String,
}

pub(super) struct Judged {
    pub(super) series: Series,
    pub(super) ceiling: Ceiling,
    pub(super) build: Option<Settings>,
    pub(super) whole: Vec<usize>,
    pub(super) voids: Vec<Void>,
    pub(super) unjudged: Option<String>,
}

fn unread(why: String) -> Refusal {
    refusal("unread", why)
}

fn object_mean(workload: &Workload) -> f64 {
    let classes = workload.object_bytes().iter().zip(workload.weights());
    let (bytes, weight) = classes.fold((0.0, 0.0), |(bytes, weight), (each, share)| {
        let share = *share as f64;
        (bytes + *each as f64 * share, weight + share)
    });
    bytes / weight
}

pub(super) fn summed(doc: &Doc, list: &str, member: &str) -> Result<f64, String> {
    let items = (0..doc.count(list)?).map(|at| doc.figure(&format!("{list}.{at}.{member}")));
    items.sum()
}

fn late(side: &Side) -> Option<String> {
    let rest = side.released_us.checked_sub(side.conditioned_us);
    let start = side.first_us.checked_sub(side.released_us);
    let rested = rest.is_some_and(|us| (REST_US..=REST_US + LATE_US).contains(&us));
    let started = start.is_some_and(|us| us <= OPENED_US);
    (!rested || !started).then(|| {
        format!(
            "its condition ended at {}, it was released at {} and its first request stands at {}, \
             where a release stands {REST_US} to {} us behind the condition and a first request \
             at most {OPENED_US} us behind the release",
            side.conditioned_us,
            side.released_us,
            side.first_us,
            REST_US + LATE_US
        )
    })
}

fn cut(side: &Side) -> Result<Option<String>, String> {
    for record in [&side.condition, &side.record] {
        if record.number("exit")? != 0 {
            let refusal = settings::shown(record.at("refusal")?);
            return Ok(Some(format!(
                "{} ended with exit 1: {refusal}",
                record.name
            )));
        }
    }
    Ok(None)
}

fn idle(doc: &Doc, list: &str, member: &str) -> Result<Option<String>, String> {
    let count = doc.count(list)?;
    let total = summed(doc, list, member)?;
    for at in 0..count {
        let own = doc.figure(&format!("{list}.{at}.{member}"))?;
        if own * count as f64 * 2.0 < total {
            let serial = doc.text(&format!("{list}.{at}.serial"))?;
            return Ok(Some(format!(
                "the drive {serial} gave {own} of {total} bytes a second in {}, under half of an \
                 even share",
                doc.name
            )));
        }
    }
    Ok(None)
}

impl Series {
    fn untrusted(&self, side: &Side) -> bool {
        let clock = |side: &Side| side.record.text("clock").unwrap_or_default() == UNTRUSTED;
        let mut sides = self.pairs.iter().filter_map(|pair| pair.cache.as_ref());
        clock(side) && sides.any(|cache| !clock(&cache.side))
    }

    pub(super) fn phase(&self) -> &'static str {
        match (self.metric, self.load) {
            (Metric::Hit, Load::Saturation) => "phases.2",
            (Metric::Fill, Load::Saturation) => "phases.0",
            _ => "phases.1",
        }
    }

    fn climb(&self, sweep: &Doc) -> Result<(String, f64), Refusal> {
        let load = settings::pattern(self.metric);
        let count = sweep.count("climbs").map_err(unread)?;
        let own = (0..count).map(|at| format!("climbs.{at}")).find(|climb| {
            sweep.text(&format!("{climb}.load")) == Ok(load)
                && sweep.text(&format!("{climb}.size")) == Ok("workload")
        });
        let refused = |why: String| refusal("ceiling", format!("{}: {why}", sweep.name));
        let climb = own.ok_or_else(|| refused(format!("no {load} climb of the workload")))?;
        let bound = sweep.text(&format!("{climb}.bound")).map_err(unread)?;
        if bound != "drive" {
            return Err(refused(format!("its {load} climb reads {bound}")));
        }
        let held = sweep.figure(&format!("{climb}.ceiling.payload_bytes_per_s"));
        Ok((climb, held.map_err(unread)?))
    }

    fn ceiling(&self) -> Result<Ceiling, Refusal> {
        let refused = |why: &str| refusal("ceiling", why.to_owned());
        let mut climbs = Vec::new();
        for sweep in &self.sweeps {
            let (climb, payload) = self.climb(sweep)?;
            let held = sweep
                .number(&format!("{climb}.held_rung"))
                .map_err(unread)?;
            let rung = format!("{climb}.rungs.{held}");
            let of = format!("the ceiling {}", sweep.name);
            let settings = settings::climbed((of, sweep, &rung), self).map_err(unread)?;
            climbs.push((payload, climb, sweep, settings));
        }
        let least = climbs.iter().min_by(|one, other| one.0.total_cmp(&other.0));
        let (payload, climb, sweep, least) = least.ok_or(refused("no sweep is named"))?;
        let mut one_queue_per_s = None;
        let rungs = format!("{climb}.rungs");
        for at in 0..sweep.count(&rungs).map_err(unread)? {
            let number = |member: &str| sweep.number(&format!("{rungs}.{at}.{member}"));
            if number("queues").map_err(unread)? == 1 {
                let rate = number("payload_bytes_per_s").map_err(unread)?;
                one_queue_per_s = one_queue_per_s.max(Some(rate));
            }
        }
        let in_flight = sweep.number(&format!("{climb}.least_in_flight"));
        let mut ceiling = Ceiling {
            settings: least.clone(),
            payload_per_s: *payload,
            one_queue_per_s,
            in_flight: in_flight.map_err(unread)?,
        };
        let Some(point) = &self.point else {
            return match climbs.len() {
                1 => Ok(ceiling),
                _ => Err(refused("several drives have no raw point over them all")),
            };
        };
        if let Some(why) = cut(point).map_err(unread)?.or_else(|| late(point)) {
            return Err(refused(&format!("its raw point: {why}")));
        }
        let of = format!("the ceiling's point {}", point.record.name);
        let settings = settings::raw(of, point, self).map_err(unread)?;
        least
            .without(&["boot", "count of drives", "drives"])
            .alike(&settings)?;
        let mut swept = Vec::new();
        for (_, _, sweep, own) in &climbs {
            own.without(&["boot", "count of drives", "drives", "rung"])
                .alike(&settings)?;
            swept.extend(settings::own_drives(sweep).map_err(unread)?);
        }
        swept.sort_unstable();
        if swept.join(", ") != settings.get("drives") {
            let drives = settings.get("drives");
            let why = format!("its sweeps are of the drives {swept:?} and its point of {drives}");
            return Err(refused(&why));
        }
        let held = point.record.figure("settled.payload_bytes_per_s");
        ceiling.payload_per_s = held.map_err(unread)?;
        ceiling.settings = settings.without(&["offered rate", "planned length"]);
        Ok(ceiling)
    }

    pub(super) fn raw_rate(&self, record: &Doc) -> Result<f64, String> {
        match self.load {
            Load::Saturation => record.figure("settled.payload_bytes_per_s"),
            Load::Half | Load::Ninety => summed(record, "rungs", "payload_bytes_per_s"),
        }
    }

    fn offered_per_s(&self, drives: usize) -> f64 {
        let rate = self.workload.requests_per_second() as f64;
        rate * object_mean(&self.workload) * drives as f64
    }

    fn drives(&self) -> usize {
        self.sweeps.len()
    }

    fn held_load(&self, ceiling: &Ceiling) -> Result<(), Refusal> {
        let share = match (self.metric, self.load) {
            (Metric::Mixed, Load::Saturation) => 1.10,
            (_, Load::Saturation) => return Ok(()),
            (_, Load::Half) => 0.50,
            (_, Load::Ninety) => 0.90,
        };
        let offered = self.offered_per_s(self.drives());
        let asked = share * ceiling.payload_per_s;
        if (offered / asked - 1.0).abs() <= OFFERED_WITHIN {
            return Ok(());
        }
        let why = format!(
            "the workload offers {offered:.0} payload bytes a second, where its load is {share} of \
             the ceiling's {:.0}, which is {asked:.0}",
            ceiling.payload_per_s
        );
        Err(refusal("unlike", why))
    }

    fn void(&self, pair: &Pair, ceiling: &Ceiling) -> Result<Option<(String, String)>, String> {
        let void = |word: &str, why: String| Ok(Some((word.to_owned(), why)));
        let (Some(raw), Some(cache)) = (&pair.raw, &pair.cache) else {
            let side = if pair.raw.is_none() { "raw" } else { "cache" };
            return void("absent", format!("the {side} side has no record"));
        };
        if let Some(why) = cut(raw)? {
            return void("cut", why);
        }
        let record = &cache.side.record;
        if let Some(why) = cut(&cache.side)? {
            let word = record.text("refusal.word").unwrap_or("cut");
            return void(word, why);
        }
        if self.untrusted(&cache.side) {
            let why = "its clock lost a segment, and not each pair's did";
            return void(UNTRUSTED, why.to_owned());
        }
        for (side, name) in [(raw, "raw"), (&cache.side, "cache")] {
            if let Some(why) = late(side) {
                return void("late", format!("the {name} side: {why}"));
            }
        }
        let phase = self.phase();
        let requests = |name: &str| record.number(&format!("{phase}.requests.{name}"));
        let (all, refused) = (requests("all")?, requests("refused")?);
        let failed = requests("failed")?;
        if refused.saturating_add(failed).saturating_mul(1_000) > all {
            let why = format!("of {all} requests {refused} were refused and {failed} failed");
            return void("failed", why);
        }
        for (doc, settled) in [
            (&raw.record, "settled".to_owned()),
            (record, format!("{phase}.settled")),
        ] {
            if self.load == Load::Saturation && *doc.at(&settled)? == Value::Null {
                let why = "holds no five seconds behind the drive's burst";
                return void("short", format!("{} {why}", doc.name));
            }
        }
        let shares = [
            (&raw.record, "rungs".to_owned(), "bytes_per_s"),
            (record, format!("{phase}.owners"), "bytes_per_s"),
        ];
        for (doc, list, member) in shares {
            if let Some(why) = idle(doc, &list, member)? {
                return void("idle", why);
            }
        }
        let held = self.raw_rate(&raw.record)?;
        let (against, of) = match self.load {
            Load::Saturation => (ceiling.payload_per_s, "ceiling"),
            Load::Half | Load::Ninety => (self.offered_per_s(self.drives()), "offered load"),
        };
        if !(RAW_BAND[0]..=RAW_BAND[1]).contains(&(held / against)) {
            let why = format!(
                "the raw side gave {held:.0} payload bytes a second, outside 0.85 to 1.15 of the \
                 {of} of {against:.0}"
            );
            return void("band", why);
        }
        Ok(None)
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
            && whole(&cache.side).map_err(unread)?
        {
            let side = settings::cache(name("cache"), cache, self, self.phase());
            sides.push((&cache.side, side.map_err(unread)?));
            self.built(name("cache"), cache, build)?;
        }
        for (side, settings) in &sides {
            let of = format!("the condition {}", side.condition.name);
            let made = settings::condition(of, &side.condition).map_err(unread)?;
            made.alike(settings)?;
            ceiling.settings.alike(settings)?;
        }
        match &sides[..] {
            [(_, raw), (_, cache)] => raw.alike(cache),
            _ => Ok(()),
        }
    }

    fn built(
        &self,
        of: String,
        cache: &Cache,
        build: &mut Option<Settings>,
    ) -> Result<(), Refusal> {
        let own = settings::build(of, &cache.side.record).map_err(unread)?;
        if [own.get("commit"), own.get("executable")] != [&self.commit, &self.executable] {
            let (commit, executable) = (own.get("commit"), own.get("executable"));
            let why = format!(
                "the series is of the build {} with the executable {}, and a cache side of the \
                 build {commit} with the executable {executable}",
                self.commit, self.executable
            );
            return Err(refusal("unlike", why));
        }
        if self.untrusted(&cache.side) {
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
                        "a side of pair {} was conditioned at {}, ahead of a first request at {last} \
                         of a side that the series puts before it",
                        at + 1,
                        side.conditioned_us
                    );
                    return Err(refusal("order", why));
                }
                last = side.first_us;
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
        let mut ceiling = self.ceiling()?;
        let burst = settings::asked_burst(&self, ceiling.payload_per_s);
        ceiling.settings = ceiling.settings.with(settings::BURST, burst);
        if ceiling.settings.get("condition") != self.condition {
            let made = ceiling.settings.get("condition");
            let why = format!(
                "the ceiling is of {made} and the series of {}",
                self.condition
            );
            return Err(refusal("unlike", why));
        }
        if self.metric != Metric::Hit && ceiling.settings.get("write guarantee") != "write through"
        {
            let cache = ceiling.settings.get("write guarantee");
            let why = format!(
                "the raw side's write counts at its end on a drive that reports write through, and \
                 its drives report {cache}"
            );
            return Err(refusal("volatile", why));
        }
        self.held_load(&ceiling)?;
        let (mut build, mut whole, mut voids) = (None, Vec::new(), Vec::new());
        for (at, pair) in self.pairs.iter().enumerate() {
            self.compared((at, pair), &ceiling, &mut build)?;
            match self.void(pair, &ceiling).map_err(unread)? {
                None => whole.push(at),
                Some((word, why)) => voids.push(Void {
                    pair: at + 1,
                    word,
                    why,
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
            return Ok(Some(format!("{count} whole pairs, under {least}")));
        }
        let own = voids.iter();
        let own = own.filter(|void| OWN_VOIDS.contains(&void.word.as_str()));
        let own = own.count();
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
