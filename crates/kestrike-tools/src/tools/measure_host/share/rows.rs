use super::super::record::or_null;
use super::super::unit::{Refusal, listed};
use super::bound::{Interval, mean};
use super::pairs::{Judged, PAIRS_LEAST, summed, unread};
use super::series::{Cache, Doc, Load, Metric, Series, Side};
use crate::measure::tape::quoted;
use crate::measure::workload::CONCURRENCY_MAX;
use crate::tools::measure_pair::object;

const RATE_BARS: [(&str, f64); 2] = [("0.90", 0.90), ("0.95", 0.95)];
const LATENCY_BARS: [(&str, f64); 1] = [("1.10", 1.10)];
const DRIVE_BOUND: f64 = 0.95;
const SERVED: f64 = 0.95;
const BUSY_SHARE: f64 = 0.9;
const ROUNDING: f64 = 1e-9;
const PRINTED: f64 = 1e6;
const NANOS: f64 = 1_000.0;
const MICROS: f64 = 1_000_000.0;
const PRESSED: &str = "missed, by pressure";

#[derive(Clone, Copy, PartialEq)]
enum Figure {
    Rate,
    Delivered,
    Latency {
        split: &'static str,
        side: &'static str,
        rank: &'static str,
        large: bool,
    },
}

const fn latency(split: &'static str, side: &'static str, rank: &'static str) -> Figure {
    Figure::Latency {
        split,
        side,
        rank,
        large: false,
    }
}

const LARGE: Figure = Figure::Latency {
    split: "large_hits",
    side: "read",
    rank: "p99",
    large: true,
};

pub(in super::super) fn members<'m>(
    members: impl IntoIterator<Item = (&'m str, String)>,
) -> String {
    let members = members.into_iter();
    object(members.map(|(name, value)| (name.to_owned(), value)))
}

fn figures(metric: Metric, load: Load) -> Vec<(&'static str, Figure)> {
    let own: &[(&str, Figure)] = match (load, metric) {
        (Load::Saturation, _) => return vec![("rate", Figure::Rate)],
        (_, Metric::Hit) => &[
            ("p90", latency("hits", "read", "p90")),
            ("p99", latency("hits", "read", "p99")),
            ("large-p99", LARGE),
        ],
        (_, Metric::Fill) => &[("p99", latency("fills", "write", "p99"))],
        (_, Metric::Mixed) => &[
            ("hit-p99", latency("hits", "read", "p99")),
            ("fill-p99", latency("fills", "write", "p99")),
        ],
    };
    [&[("delivered", Figure::Delivered)], own].concat()
}

fn ranks(raw: &Doc, path: impl Fn(&str) -> Result<String, String>) -> Result<[f64; 2], String> {
    let rungs = (0..raw.count("rungs")?).map(|at| raw.figure(&path(&format!("rungs.{at}"))?));
    let rungs = rungs.collect::<Result<Vec<_>, _>>()?;
    let quickest = rungs.iter().copied().fold(f64::INFINITY, f64::min);
    Ok([quickest, rungs.into_iter().fold(0.0, f64::max)])
}

fn part(raw: &Doc, rung: &str, large: u64) -> Result<String, String> {
    let parts = format!("{rung}.parts");
    let mut held = Vec::new();
    for at in 0..raw.count(&parts)? {
        let part = format!("{parts}.{at}");
        held.push((raw.number(&format!("{part}.size"))?, part));
    }
    let least = held.into_iter().filter(|(size, _)| *size >= large).min();
    let least = least.ok_or(format!("{} holds no part of {large} bytes", raw.name))?;
    Ok(least.1)
}

struct Read {
    ratio: f64,
    least: f64,
    cache: f64,
    intended: Option<f64>,
}

impl Judged {
    fn sides(&self, at: usize) -> (&Side, &Cache) {
        let pair = &self.series.pairs[at];
        let sides = pair.raw.as_ref().zip(pair.cache.as_ref());
        sides.expect("a whole pair holds both sides")
    }

    fn read(&self, figure: Figure, at: usize) -> Result<Option<Read>, String> {
        let (raw, cache) = self.sides(at);
        self.read_of(figure, &raw.record, &cache.side.record)
    }

    /// `read_of` holds the host's record `cache` against the raw point `raw`.
    fn read_of(&self, figure: Figure, raw: &Doc, cache: &Doc) -> Result<Option<Read>, String> {
        let (phase, _) = self.series.phase();
        let (cache, [raw, slowest], intended) = match figure {
            Figure::Rate => {
                let rate = self.series.raw_rate(raw)?;
                let own = cache.figure(&format!("{phase}.settled.bytes_per_s"))?;
                (own, [rate; 2], None)
            }
            Figure::Delivered => {
                let begin = cache.number(&format!("{phase}.begin_us"))?;
                let end = cache.number(&format!("{phase}.end_us"))?;
                let span = end.checked_sub(begin).filter(|span| *span > 0);
                let span = span.ok_or(format!("{} holds an empty {phase}", cache.name))?;
                let done = match self.series.metric {
                    Metric::Hit => cache.figure(&format!("{phase}.latency.hits.count"))?,
                    Metric::Fill | Metric::Mixed => cache.figure("latency.count")?,
                };
                let rate = summed(raw, "rungs", "requests_per_s")?;
                let raw = rate / summed(raw, "rungs", "pacing.offered_per_s")?;
                let own = done * MICROS / span as f64;
                (own / self.series.requests_per_s(), [raw; 2], None)
            }
            Figure::Latency {
                split,
                side,
                rank,
                large,
            } => {
                let split = format!("{phase}.latency.{split}");
                if cache.number(&format!("{split}.count"))? == 0 {
                    return Ok(None);
                }
                let raw = ranks(raw, |rung| {
                    let place = match large {
                        true => part(raw, rung, self.series.workload.large_object_bytes())?,
                        false => rung.to_owned(),
                    };
                    Ok(format!("{place}.{side}.{rank}_ns"))
                })?;
                let own = |from: &str| {
                    let path = format!("{split}.{from}_us.{rank}.value");
                    Ok::<_, String>(cache.figure(&path)? * NANOS)
                };
                (own("submit")?, raw, Some(own("intended")? / raw[0]))
            }
        };
        Ok(Some(Read {
            ratio: cache / raw,
            least: cache / slowest,
            cache,
            intended,
        }))
    }

    fn reads(&self, figure: Figure) -> Result<(Vec<Read>, Option<[Interval; 2]>), Refusal> {
        let reads = self.whole.iter().map(|at| self.read(figure, *at));
        let reads = reads.collect::<Result<Vec<_>, _>>().map_err(unread)?;
        let reads = reads.into_iter().collect::<Option<Vec<_>>>();
        let reads = reads.filter(|_| self.unjudged.is_none());
        let reads = reads.unwrap_or_default();
        let ratios = |ratio: fn(&Read) -> f64| reads.iter().map(ratio).collect::<Vec<_>>();
        let sides = [ratios(|read| read.ratio), ratios(|read| read.least)];
        let interval = (!reads.is_empty()).then(|| sides.map(|ratios| Interval::of(&ratios)));
        Ok((reads, interval))
    }

    fn owner_bound(&self) -> Result<Option<bool>, String> {
        let fill = self.series.metric == Metric::Fill;
        let (mut busy, mut span, mut stated) = (0.0, 0.0, true);
        for at in &self.whole {
            let cache = self.sides(*at).1;
            stated &= cache.busy.len() == cache.side.record.count("owners")?;
            for line in &cache.busy {
                let Ok(own) = line.number("busy_ns") else {
                    stated = false;
                    continue;
                };
                let own_span = line.figure("span_us")? * NANOS;
                if own as f64 > own_span {
                    return Err(format!("{} is busy for longer than its span", line.name));
                }
                let made = match (fill, line.number("made_ns")) {
                    (false, _) => 0,
                    (true, Ok(made)) => made,
                    (true, Err(_)) => {
                        stated = false;
                        continue;
                    }
                };
                let own = own.checked_sub(made);
                let own = own.ok_or(format!(
                    "{} made fills for longer than it is busy",
                    line.name
                ))?;
                busy += own as f64;
                span += own_span;
            }
        }
        Ok(stated.then_some(busy >= BUSY_SHARE * span))
    }

    fn counted_s(&self) -> Result<Option<f64>, Refusal> {
        let (saturated, (phase, _)) = (self.series.load == Load::Saturation, self.series.phase());
        let from = if saturated {
            "settled.begin_us"
        } else {
            "begin_us"
        };
        let counted = self.whole.iter().map(|at| {
            let record = &self.sides(*at).1.side.record;
            let end = record.number(&format!("{phase}.end_us"))?;
            Ok(end.saturating_sub(record.number(&format!("{phase}.{from}"))?) as f64 / MICROS)
        });
        let counted = counted.collect::<Result<Vec<_>, String>>();
        let counted = counted.map_err(unread)?;
        Ok(counted.into_iter().reduce(f64::min))
    }

    fn trial(&self) -> bool {
        let stated = |name: &str| self.build.as_ref().map(|build| build.get(name).to_owned());
        stated("clock").as_deref() == Some("scripted")
            || stated("shape selected").is_some_and(|selected| selected.contains("false"))
    }

    fn limit(&self, interval: Option<Interval>) -> Result<&'static str, String> {
        let Some(interval) = interval else {
            return Ok("unknown");
        };
        let held = match self.series.metric {
            Metric::Fill => {
                let stated = self
                    .build
                    .as_ref()
                    .map(|build| build.get("fills in flight"));
                match stated.filter(|stated| *stated != "unstated") {
                    None => None,
                    Some(stated) => {
                        let count = stated.parse().ok();
                        let count = count.filter(|count| (1..=CONCURRENCY_MAX).contains(count));
                        Some(count.ok_or(format!(
                            "the owners' records state {stated} fills in flight, outside 1 to \
                             {CONCURRENCY_MAX}"
                        ))?)
                    }
                }
            }
            Metric::Hit | Metric::Mixed => Some(self.series.workload.concurrency()),
        };
        Ok(match held {
            _ if interval.low >= DRIVE_BOUND - ROUNDING => "drive",
            None => "unstated",
            Some(held) if held < self.ceiling.in_flight => "in-flight",
            Some(_) if self.series.metric == Metric::Mixed => "unknown",
            Some(_) => match self.owner_bound()? {
                Some(true) => "owner-thread",
                Some(false) => "unknown",
                None => "unstated",
            },
        })
    }

    fn stated(&self, name: &str) -> String {
        let build = self.build.as_ref();
        quoted(build.map_or("unstated", |build| build.get(name)))
    }
}

fn state(figure: Figure, [interval, slowest]: [Interval; 2], bar: f64) -> &'static str {
    let latency = matches!(figure, Figure::Latency { .. });
    let (met, missed) = match latency {
        true => (
            interval.high <= bar + ROUNDING,
            slowest.low > bar + ROUNDING,
        ),
        false => (
            interval.low >= bar - ROUNDING,
            interval.high < bar - ROUNDING,
        ),
    };
    match (met, missed) {
        (true, _) => "met",
        (_, true) => "missed",
        _ => "undecided",
    }
}

fn decimal(value: Option<f64>) -> String {
    or_null(value.map(|value| format!("{value:.6}")))
}

/// The printed bound holds at 95 percent: an upper one is rounded up and a lower one down.
fn printed(figure: Figure, held: Interval) -> f64 {
    match figure {
        Figure::Latency { .. } => ((held.high - ROUNDING) * PRINTED).ceil() / PRINTED,
        Figure::Rate | Figure::Delivered => ((held.low + ROUNDING) * PRINTED).floor() / PRINTED,
    }
}

impl Judged {
    /// `left` returns the row's member of the left state for a series of the condition `full`: the cache
    /// sides that ran whole over the one raw point of the span as the cache left it. Its bound takes
    /// `PAIRS_LEAST` sides or more, and the member closes no state.
    fn left(&self, figure: Figure) -> Result<Option<String>, Refusal> {
        let Some(full) = &self.full else {
            return Ok(None);
        };
        let raw = self.series.left.as_ref().map(|left| &left.record);
        let raw = raw.filter(|_| matches!(full.left, Some(Ok(_))));
        let Some(raw) = raw else {
            return Ok(Some("null".to_owned()));
        };
        let caches = full.sound.iter();
        let caches = caches.filter_map(|at| self.series.pairs[*at].cache.as_ref());
        let reads = caches.map(|cache| self.read_of(figure, raw, &cache.side.record));
        let reads = reads.collect::<Result<Vec<_>, _>>().map_err(unread)?;
        let reads = reads.into_iter().collect::<Option<Vec<_>>>();
        let Some(reads) = reads.filter(|reads| !reads.is_empty()) else {
            return Ok(Some("null".to_owned()));
        };
        let ratios: Vec<f64> = reads.iter().map(|read| read.ratio).collect();
        let bound = (ratios.len() >= PAIRS_LEAST).then(|| Interval::of(&ratios));
        Ok(Some(members([
            ("sides", ratios.len().to_string()),
            ("ratio", decimal(Some(mean(&ratios)))),
            ("bound", decimal(bound.map(|held| printed(figure, held)))),
        ])))
    }
}

impl Judged {
    fn barred(&self, figure: Figure) -> Result<Vec<String>, Refusal> {
        let characterized = self.series.characterized(self.build.as_ref());
        if !matches!(figure, Figure::Latency { .. }) {
            return Ok(characterized.into_iter().collect());
        }
        let road = self.ceiling.settings.get("road") == "kernel";
        let road = road.then(|| {
            "kernel road: the raw side's latency holds the time of the kernel's road, and not the \
             drive's alone"
                .to_owned()
        });
        let delivered = self.reads(Figure::Delivered)?.1.map(|[held, _]| held.low);
        let short = delivered.filter(|low| *low < SERVED - ROUNDING);
        let short = short.map(|low| {
            format!("load not served: the bound of delivered is {low:.4}, under {SERVED}")
        });
        Ok(characterized.into_iter().chain(road).chain(short).collect())
    }
}

fn row(judged: &Judged, figure: Figure, limit: &str) -> Result<String, Refusal> {
    let (reads, interval) = judged.reads(figure)?;
    let bars: &[(&str, f64)] = match figure {
        Figure::Latency { .. } => &LATENCY_BARS,
        Figure::Rate | Figure::Delivered => &RATE_BARS,
    };
    let mut barred = judged.barred(figure)?;
    let stands = interval.filter(|_| barred.is_empty());
    let pressed = judged.full.as_ref().and_then(|full| full.pressed.as_ref());
    let pressed = pressed.filter(|_| matches!(figure, Figure::Latency { .. }));
    let word = |bar: f64| match (stands, pressed) {
        (None, _) => "no verdict",
        (Some(_), Some(_)) => PRESSED,
        (Some(held), None) => state(figure, held, bar),
    };
    let states = bars.iter().map(|(name, bar)| {
        let of = if word(*bar) == "met" && judged.trial() {
            ", of a trial"
        } else {
            ""
        };
        (*name, quoted(&format!("{}{of}", word(*bar))))
    });
    let bound = interval.map(|[held, _]| printed(figure, held));
    let left = judged.left(figure)?;
    let rates: Vec<f64> = reads.iter().map(|read| read.cache).collect();
    let rated = figure == Figure::Rate && !rates.is_empty();
    let share = rated.then(|| mean(&rates) / judged.ceiling.payload_per_s);
    let intended: Option<Vec<f64>> = reads.iter().map(|read| read.intended).collect();
    let intended = intended.filter(|held| !held.is_empty());
    let series = &judged.series;
    let voids = judged.voids.len().to_string();
    let first = judged
        .whole
        .iter()
        .filter(|at| series.pairs[**at].raw_first);
    let empty = interval
        .is_none()
        .then_some("a pair holds no request of this figure");
    barred.splice(..0, judged.unjudged.as_deref().or(empty).map(str::to_owned));
    let unjudged = (!barred.is_empty()).then(|| barred.join("; "));
    let own = [
        ("commit", quoted(&series.commit)),
        ("executable_sha256", quoted(&series.executable)),
        ("pairs", judged.whole.len().to_string()),
        ("raw_first", first.count().to_string()),
        ("voids", voids),
        ("ratio", decimal(interval.map(|[held, _]| held.ratio))),
        ("bound", decimal(bound)),
        ("states", members(states)),
        ("share", decimal(share)),
        ("limit", quoted(limit)),
        (
            "one_queue_bytes_per_s",
            or_null(judged.ceiling.one_queue_per_s),
        ),
        ("queue_pairs", judged.stated("queue pairs")),
        ("queue_pairs_requested", judged.stated("queue pairs asked")),
        ("shape_selected", judged.stated("shape selected")),
        ("clock", judged.stated("clock")),
        (
            "population",
            series.workload.population_objects().to_string(),
        ),
        ("counted_s", decimal(judged.counted_s()?)),
        ("intended_ratio", decimal(intended.map(|held| mean(&held)))),
        ("journal", judged.stated("journal")),
        ("unjudged", or_null(unjudged.as_deref().map(quoted))),
    ];
    Ok(members(
        own.into_iter().chain(left.map(|left| ("left", left))),
    ))
}

pub(super) fn of(judged: &[Judged]) -> Result<Vec<String>, Refusal> {
    let mut rows: Vec<(String, Vec<(usize, String)>)> = Vec::new();
    let place = |series: &Series| {
        let builds = judged.iter().map(|one| one.series.build());
        builds.into_iter().position(|build| build == series.build())
    };
    for one in judged {
        let mut own = judged.iter().filter(|other| {
            other.series.load == Load::Saturation && other.series.build() == one.series.build()
        });
        let limit = own.next().map_or(Ok("unknown"), |own| {
            let interval = own.reads(Figure::Rate);
            let interval = interval.map(|(_, interval)| interval.map(|[held, _]| held));
            let limit = interval.and_then(|interval| own.limit(interval).map_err(unread));
            limit.map_err(|refusal| refusal.within(&own.series.name))
        })?;
        for (name, figure) in figures(one.series.metric, one.series.load) {
            let (metric, load) = one.series.words();
            let name = format!("{metric}.{load}.{name}");
            let read = row(one, figure, limit);
            let read = read.map_err(|refusal| refusal.within(&one.series.name))?;
            let read = (place(&one.series).unwrap_or(0), read);
            match rows.iter_mut().find(|(held, _)| *held == name) {
                Some((_, builds)) => builds.push(read),
                None => rows.push((name, vec![read])),
            }
        }
    }
    let rows = rows.into_iter().map(|(name, mut builds)| {
        builds.sort_by_key(|(place, _)| *place);
        let builds = listed(builds.into_iter().map(|(_, build)| build));
        members([("row", quoted(&name)), ("builds", builds)])
    });
    Ok(rows.collect())
}

pub(super) fn series(judged: &Judged) -> String {
    let (series, ceiling) = (&judged.series, &judged.ceiling);
    let (metric, load) = series.words();
    let voids = judged.voids.iter().map(|void| {
        members([
            ("pair", void.pair.to_string()),
            ("word", quoted(&void.fault.word)),
            ("cache", void.fault.own.to_string()),
            ("reason", quoted(&void.fault.why)),
        ])
    });
    let set = |name: &str| quoted(ceiling.settings.get(name));
    let filled = judged.full.as_ref().map(|full| {
        let left = series.left.as_ref().zip(full.left.as_ref());
        let left = left.map(|(left, read)| {
            let rate = read.as_ref().ok().map(|rate| format!("{rate:.0}"));
            let unread = read.as_ref().err().map(|why| quoted(why));
            members([
                ("pair", left.pair.to_string()),
                ("record", quoted(&left.record.name)),
                ("payload_bytes_per_s", or_null(rate)),
                ("unread", or_null(unread)),
            ])
        });
        let in_order = full.in_order.map(|[least, most]| {
            members([
                ("least_bytes_per_s", format!("{least:.0}")),
                ("most_bytes_per_s", format!("{most:.0}")),
            ])
        });
        [
            ("left", or_null(left)),
            ("in_order", or_null(in_order)),
            ("pressure", or_null(full.pressed.as_deref().map(quoted))),
        ]
    });
    let own = [
        ("sha256", quoted(&series.sha256)),
        ("metric", quoted(metric)),
        ("load", quoted(load)),
        ("condition", quoted(&series.condition)),
        ("burst_s", series.burst_s.to_string()),
        (
            "population",
            series.workload.population_objects().to_string(),
        ),
        ("commit", quoted(&series.commit)),
        ("executable_sha256", quoted(&series.executable)),
        ("instance_type", set("instance")),
        ("boot_id", set("boot")),
        ("drives", set("drives")),
        ("span_bytes", set("span")),
        ("road", set("road")),
        ("rung", set("rung")),
        ("climbed", quoted(&ceiling.shapes)),
        (
            "ceiling_bytes_per_s",
            format!("{:.0}", ceiling.payload_per_s),
        ),
        ("shape", judged.stated("shape")),
        ("compare", judged.stated("compare")),
        ("clock", judged.stated("clock")),
        ("journal", judged.stated("journal")),
        ("fills_in_flight", judged.stated("fills in flight")),
        ("shape_selected", judged.stated("shape selected")),
        ("queue_pairs", judged.stated("queue pairs")),
        ("run_phases", judged.stated("phases")),
        ("pairs_set", series.set.to_string()),
        ("pairs", judged.whole.len().to_string()),
        ("voids", listed(voids)),
    ];
    members(own.into_iter().chain(filled.into_iter().flatten()))
}
