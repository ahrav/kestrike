use std::path::Path;

use super::super::unit::{Refusal, refusal};
use super::pairs::{cut, off_time, unread};
use super::series::{Doc, Load, Metric, Series, Side};
use super::settings::{self, Settings};
use crate::measure::reader::Value;
use crate::measure::workload::Workload;

const REST_US: u64 = 60_000_000;
const LATE_US: u64 = 1_000_000;
pub(super) const OPENED_US: u64 = 10_000_000;

pub(super) struct Ceiling {
    pub(super) settings: Settings,
    pub(super) payload_per_s: f64,
    pub(super) one_queue_per_s: Option<u64>,
    pub(super) in_flight: u64,
    pub(super) shapes: String,
}

pub(in super::super) fn object_mean(workload: &Workload) -> f64 {
    let classes = workload.object_bytes().iter().zip(workload.weights());
    let (bytes, weight) = classes.fold((0.0, 0.0), |(bytes, weight), (each, share)| {
        let share = *share as f64;
        (bytes + *each as f64 * share, weight + share)
    });
    bytes / weight
}

pub(super) fn late(side: &Side) -> Option<String> {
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

pub(super) fn idle(doc: &Doc, list: &str) -> Result<Option<String>, String> {
    let rate = |at: usize| {
        doc.number(&format!("{list}.{at}.bytes_per_s"))
            .map(u128::from)
    };
    let count = doc.count(list)?;
    let rates = (0..count).map(rate).collect::<Result<Vec<_>, _>>()?;
    let total: u128 = rates.iter().sum();
    let even = |own: &u128| *own > 0 && own * count as u128 * 2 >= total;
    let Some(at) = rates.iter().position(|own| !even(own)) else {
        return Ok(None);
    };
    let serial = doc.text(&format!("{list}.{at}.serial"))?;
    Ok(Some(format!(
        "the drive {serial} gave {} of {total} bytes a second in {}, none or under half of an even \
         share",
        rates[at], doc.name
    )))
}

pub(super) fn split_as_settled(doc: &Doc) -> Result<(), String> {
    let rates = [
        ("bytes_per_s", "bytes", "they count other seconds"),
        (
            "payload_bytes_per_s",
            "payload bytes",
            "they state other payloads of the same bytes",
        ),
    ];
    for (member, counted, why) in rates {
        let rate = |at: usize| doc.number(&format!("rungs.{at}.{member}")).map(u128::from);
        let rungs = (0..doc.count("rungs")?)
            .map(rate)
            .sum::<Result<u128, _>>()?;
        let settled = doc.number(&format!("settled.{member}"))?;
        if rungs != u128::from(settled) {
            return Err(format!(
                "{} gives {rungs} {counted} a second over its rungs and {settled} settled: {why}",
                doc.name
            ));
        }
    }
    Ok(())
}

pub(super) fn made_when_stated(side: &Side) -> Result<(), Refusal> {
    let own = side.condition.number("conditioned_us").map_err(unread)?;
    if own == side.conditioned_us {
        return Ok(());
    }
    let (name, stated) = (&side.condition.name, side.conditioned_us);
    let why = format!("{name} ended its condition at {own} and the series states {stated}");
    Err(refusal("order", why))
}

/// `path` names a sweep's climb of a metric's load over the workload's sizes and `rung` the rung
/// that holds its ceiling of `payload_per_s` payload bytes a second.
pub(in super::super) struct Climbed {
    pub(in super::super) path: String,
    pub(in super::super) rung: String,
    pub(in super::super) payload_per_s: f64,
}

pub(in super::super) fn climb(metric: Metric, sweep: &Doc) -> Result<Climbed, Refusal> {
    let load = settings::pattern(metric);
    let told = |why: String| unread(format!("{}: {why}", sweep.name));
    let of_load = |list: &str| -> Result<Vec<String>, String> {
        let entries = (0..sweep.count(list)?).map(|at| format!("{list}.{at}"));
        let reads =
            |entry: &str, member: &str, text| sweep.text(&format!("{entry}.{member}")) == Ok(text);
        let own = |entry: &String| reads(entry, "load", load) && reads(entry, "size", "workload");
        Ok(entries.filter(own).collect())
    };
    let named = match sweep.at("ceilings") {
        Err(_) => None,
        Ok(_) => {
            let entries = of_load("ceilings").map_err(|why| {
                unread(format!(
                    "{why}, where the road of its {load} ceiling stands"
                ))
            })?;
            match entries.as_slice() {
                [entry] => Some(entry.clone()),
                entries => {
                    let count = match entries.len() {
                        0 => "no entry".to_owned(),
                        count => format!("{count} entries"),
                    };
                    return Err(told(format!(
                        "its ceilings hold {count} of {load} over the workload's sizes"
                    )));
                }
            }
        }
    };
    let road = match &named {
        Some(entry) if *sweep.at(&format!("{entry}.road")).map_err(unread)? != Value::Null => {
            Some(sweep.text(&format!("{entry}.road")).map_err(unread)?)
        }
        _ => None,
    };
    let climbs = of_load("climbs").map_err(unread)?;
    let roads = climbs
        .iter()
        .map(|climb| sweep.at(&format!("{climb}.road")));
    let roads: Vec<_> = roads.map(Result::ok).collect();
    if (1..roads.len()).any(|at| roads[..at].contains(&roads[at])) {
        return Err(told(format!(
            "two of its climbs are of one road, of {load} and of the workload's sizes"
        )));
    }
    let refused = |why: String| {
        let own = sweep.text("refusal");
        let own = own.map(|own| format!("; the sweep was refused: {own}"));
        let why = format!("{}: {why}{}", sweep.name, own.unwrap_or_default());
        refusal("ceiling", why)
    };
    if roads.contains(&Some(&Value::Text("spdk".to_owned()))) {
        // `measure-raw` reads the identity of a drive on SPDK's road at its return alone.
        let stands = sweep.text("drives.0.spdk.stands").map_err(unread)?;
        if stands != "kernel" {
            return Err(refused(format!(
                "its {load} climb through SPDK gives no ceiling, since its drive reads {stands} and \
                 was not taken back as the one that was bound"
            )));
        }
    }
    let on_road =
        |climb: &&String| road.is_none_or(|road| sweep.text(&format!("{climb}.road")) == Ok(road));
    let path = climbs.iter().find(on_road).cloned();
    let path = path.ok_or_else(|| refused(format!("no {load} climb of the workload")))?;
    let bound = sweep.text(&format!("{path}.bound")).map_err(unread)?;
    if bound != "drive" {
        return Err(refused(format!("its {load} climb reads {bound}")));
    }
    if named.is_some() && road.is_none() {
        return Err(refused(format!(
            "its roads together give no {load} ceiling"
        )));
    }
    let held = sweep.number(&format!("{path}.held_rung"));
    let rung = format!("{path}.rungs.{}", held.map_err(unread)?);
    let rate = |of: &str| sweep.number(&format!("{of}.payload_bytes_per_s"));
    let gave = rate(&rung).map_err(unread)?;
    let stated = rate(&format!("{path}.ceiling")).map_err(unread)?;
    if stated != gave {
        return Err(unread(format!(
            "{}: its {load} climb states a ceiling of {stated} payload bytes a second and its \
             held rung gave {gave}",
            sweep.name
        )));
    }
    if let Some(entry) = named {
        let listed = rate(&format!("{entry}.ceiling")).map_err(unread)?;
        if listed != stated {
            return Err(told(format!(
                "its ceilings state {listed} payload bytes a second for {load} and the climb \
                 that they name {stated}"
            )));
        }
    }
    if let Ok(own) = sweep.at(&format!("{path}.road"))
        && sweep.at(&format!("{rung}.road")) != Ok(own)
    {
        return Err(told(format!(
            "the held rung of its {load} climb is of another road than the climb"
        )));
    }
    let held = sweep.figure(&format!("{path}.ceiling.payload_bytes_per_s"));
    Ok(Climbed {
        path,
        rung,
        payload_per_s: held.map_err(unread)?,
    })
}

pub(in super::super) fn ceiling_per_s(series: &Path) -> Result<f64, String> {
    let ceiling = Series::read(series)?.ceiling();
    ceiling
        .map(|held| held.payload_per_s)
        .map_err(|refusal| refusal.why)
}

impl Series {
    pub(super) fn ceiling(&self) -> Result<Ceiling, Refusal> {
        let refused = |why: &str| refusal("ceiling", why.to_owned());
        let mut climbs = Vec::new();
        for sweep in &self.sweeps {
            let climbed = climb(self.metric, sweep)?;
            let of = format!("the ceiling {}", sweep.name);
            let settings = settings::climbed((of, sweep, &climbed), self).map_err(unread)?;
            if settings.get("count of drives") != "1" {
                return Err(refused(&format!("{} is of several drives", sweep.name)));
            }
            climbs.push((climbed, sweep, settings));
        }
        let least = climbs.iter().min_by(|one, other| {
            let rates = [one, other].map(|climb| climb.0.payload_per_s);
            rates[0].total_cmp(&rates[1])
        });
        let (climbed, sweep, least) = least.ok_or(refused("no sweep is named"))?;
        let mut one_queue_per_s = None;
        let rungs = format!("{}.rungs", climbed.path);
        for at in 0..sweep.count(&rungs).map_err(unread)? {
            let number = |member: &str| sweep.number(&format!("{rungs}.{at}.{member}"));
            if number("queues").map_err(unread)? == 1 {
                let rate = number("payload_bytes_per_s").map_err(unread)?;
                one_queue_per_s = one_queue_per_s.max(Some(rate));
            }
        }
        let mut in_flight = 0;
        for (climbed, sweep, _) in &climbs {
            let own = sweep.number(&format!("{}.least_in_flight", climbed.path));
            in_flight = in_flight.max(own.map_err(unread)?);
        }
        let shapes = climbs.iter().map(|(_, _, own)| own.get("rung"));
        let mut ceiling = Ceiling {
            settings: least.clone(),
            payload_per_s: climbed.payload_per_s,
            one_queue_per_s,
            in_flight,
            shapes: shapes.collect::<Vec<_>>().join(", "),
        };
        let Some(point) = &self.point else {
            if climbs.len() > 1 {
                return Err(refused("several drives have no raw point over them all"));
            }
            let held = format!("{}.load_ahead_s", climbed.rung);
            let ahead_s = sweep.number(&held).map_err(unread)?;
            if ahead_s < self.burst_s {
                return Err(refused(&format!(
                    "its held rung stands {ahead_s} seconds into the load, under the {} that the \
                     series leaves out, and no raw point takes its place",
                    self.burst_s
                )));
            }
            return Ok(ceiling);
        };
        let mut why = cut(point).map_err(unread)?;
        if why.is_none() {
            let began = point.record.number("fio_start_us").map_err(unread)?;
            why = off_time(point, began);
        }
        if let Some(why) = why {
            return Err(refused(&format!("its raw point: {why}")));
        }
        made_when_stated(point)?;
        let of = format!("the ceiling's point {}", point.record.name);
        let settings = settings::raw(of, point, self).map_err(unread)?;
        let of = format!("the condition {}", point.condition.name);
        let made = settings::condition(of, &point.condition, self.workload.kind());
        made.map_err(unread)?.alike(&settings)?;
        let rate = settings.get(settings::OFFERED);
        if rate != settings::UNPACED {
            return Err(refused(&format!("its raw point was held to {rate}")));
        }
        let burst = settings::left_out(&point.record, "settled").map_err(unread)?;
        let (_, burst) = burst.ok_or(refused("its raw point holds no five seconds of count"))?;
        let own = settings::burst(&self.burst_s.to_string(), "unstated");
        if burst != own {
            let why = format!("its raw point leaves out {burst} and the series {own}");
            return Err(refusal("unlike", why));
        }
        split_as_settled(&point.record).map_err(unread)?;
        if let Some(why) = idle(&point.record, "rungs").map_err(unread)? {
            return Err(refused(&why));
        }
        least
            .without(&["boot", "count of drives", "drives"])
            .alike(&settings)?;
        let mut swept = Vec::new();
        for (_, sweep, own) in &climbs {
            own.without(&[
                "boot",
                "count of drives",
                "drives",
                "rung",
                settings::SPREAD,
            ])
            .alike(&settings)?;
            swept
                .extend(settings::numbered(sweep, self.workload.kind(), "drives").map_err(unread)?);
        }
        swept.sort_unstable();
        if swept.join(", ") != settings.get("drives") {
            let drives = settings.get("drives");
            let why = format!("its sweeps are of the drives {swept:?} and its point of {drives}");
            return Err(refused(&why));
        }
        let held = point.record.figure("settled.payload_bytes_per_s");
        ceiling.payload_per_s = held.map_err(unread)?;
        ceiling.settings = settings.without(&[settings::OFFERED, "planned length"]);
        Ok(ceiling)
    }

    pub(super) fn requests_per_s(&self) -> f64 {
        self.workload.requests_per_second() as f64 * self.sweeps.len() as f64
    }

    pub(super) fn offered_per_s(&self) -> f64 {
        self.requests_per_s() * object_mean(&self.workload)
    }

    fn held_load(&self, ceiling: &Ceiling) -> Result<(), Refusal> {
        let percent = match (self.metric, self.load) {
            (Metric::Mixed, Load::Saturation) => 110.0,
            (_, Load::Saturation) => return Ok(()),
            (_, Load::Half) => 50.0,
            (_, Load::Ninety) => 90.0,
        };
        let offered = self.offered_per_s();
        let asked = percent * ceiling.payload_per_s / 100.0;
        if settings::as_asked(offered, asked) {
            return Ok(());
        }
        let why = format!(
            "the workload offers {offered:.0} payload bytes a second, where its load is {} of \
             the ceiling's {:.0}, which is {asked:.0}",
            percent / 100.0,
            ceiling.payload_per_s
        );
        Err(refusal("unlike", why))
    }

    pub(super) fn held_ceiling(&self) -> Result<Ceiling, Refusal> {
        let mut ceiling = self.ceiling()?;
        let burst = settings::asked_burst(self, ceiling.payload_per_s);
        ceiling.settings = ceiling.settings.with(settings::BURST, burst);
        settings::declared(self).alike(&ceiling.settings)?;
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
        Ok(ceiling)
    }
}
