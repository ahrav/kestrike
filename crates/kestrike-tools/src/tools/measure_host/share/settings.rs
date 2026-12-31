use std::collections::BTreeSet;

use super::super::unit::{Refusal, drive_name, namespace, refusal};
use super::series::{Doc, Load, Metric, Series, Side};
use crate::measure::reader::Value;
use crate::measure::samples::PHASES;
use crate::measure::tape::{Tape, quoted};
use crate::measure::workload::Workload;
use crate::tools::measure_raw::together;

const MACHINE: [&str; 5] = ["instance", "boot", "count of drives", "drives", "span"];
pub(super) const BURST: &str = "burst left out";
const WRITE_THROUGH: &str = "write through";
const FILL_SHARE: f64 = 0.999;
const OFFERED_WITHIN: f64 = 0.01;
const AS_FOUND: &str = "as-found";
const UNSTATED: &str = "unstated";
pub(super) const UNPACED: &str = "unpaced";
pub(super) const OFFERED: &str = "offered rate";
pub(super) const SPREAD: &str = "queue spread";

#[derive(Clone)]
pub(super) struct Settings {
    of: String,
    held: Vec<(&'static str, String)>,
}

impl Settings {
    pub(super) fn get(&self, name: &str) -> &str {
        let found = self.held.iter().find(|(held, _)| *held == name);
        found.map_or("unstated", |(_, value)| value)
    }

    pub(super) fn without(&self, names: &[&str]) -> Settings {
        let mut kept = self.clone();
        kept.held.retain(|(name, _)| !names.contains(name));
        kept
    }

    pub(super) fn with(mut self, name: &'static str, value: String) -> Settings {
        self.held.retain(|(held, _)| *held != name);
        self.held.push((name, value));
        self
    }

    fn shown(&self) -> String {
        let held = self.held.iter();
        let held: Vec<_> = held
            .map(|(name, value)| format!("{name}: {value}"))
            .collect();
        format!("{} has {}", self.of, held.join("; "))
    }

    pub(super) fn alike(&self, other: &Settings) -> Result<(), Refusal> {
        let differs = |(name, value): &&(&str, String)| {
            let mut others = other.held.iter();
            others.any(|(held, stated)| held == name && stated != value)
        };
        match self.held.iter().find(differs) {
            None => Ok(()),
            Some((name, _)) => {
                let (one, two) = (self.shown(), other.shown());
                let why = format!("the settings differ in {name}: {one}; and {two}");
                Err(refusal("unlike", why))
            }
        }
    }
}

pub(super) fn shown(value: &Value) -> String {
    match value {
        Value::Null => "unstated".to_owned(),
        Value::Bool(value) => value.to_string(),
        Value::Integer(number) => number.to_string(),
        Value::Decimal(text) | Value::Text(text) => text.clone(),
        Value::Array(items) => {
            let items: Vec<_> = items.iter().map(shown).collect();
            format!("[{}]", items.join(", "))
        }
        Value::Object(held) => {
            let held = held.iter();
            let held: Vec<_> = held
                .map(|(name, value)| format!("{name} {}", typed(value)))
                .collect();
            format!("({})", held.join(", "))
        }
    }
}

/// `typed` quotes the texts inside an object, so no two members of different JSON types are shown alike.
fn typed(value: &Value) -> String {
    match value {
        Value::Text(text) => quoted(text),
        Value::Array(items) => {
            let items: Vec<_> = items.iter().map(typed).collect();
            format!("[{}]", items.join(", "))
        }
        value => shown(value),
    }
}

fn stated(doc: &Doc, path: &str, form: fn(&Value) -> bool) -> Result<String, String> {
    match doc.at(path).unwrap_or(&Value::Null) {
        value if *value == Value::Null || form(value) => Ok(shown(value)),
        _ => Err(format!("{} holds another form of {path}", doc.name)),
    }
}

fn unstated(value: &Value) -> bool {
    *value == Value::Text(UNSTATED.to_owned())
}

/// `counts` takes the word `unstated` or exactly the members `names`, each a count above 0.
fn counts(value: &Value, names: &[&str]) -> bool {
    match value {
        Value::Object(held) => {
            held.len() == names.len()
                && held.iter().all(|(name, value)| {
                    names.contains(&name.as_str()) && matches!(value, Value::Integer(1..))
                })
        }
        value => unstated(value),
    }
}

fn is_text(value: &Value) -> bool {
    matches!(value, Value::Text(_))
}

fn each(
    doc: &Doc,
    list: &str,
    read: impl Fn(&str) -> Result<String, String>,
) -> Result<String, String> {
    let items = (0..doc.count(list)?).map(|at| read(&format!("{list}.{at}")));
    let items = items.collect::<Result<BTreeSet<_>, _>>()?;
    match items.is_empty() {
        true => Err(format!("{} holds an empty list {list}", doc.name)),
        false => Ok(items.into_iter().collect::<Vec<_>>().join(", ")),
    }
}

fn drives(
    (doc, kind): (&Doc, &str),
    list: &str,
    read: impl Fn(&str) -> Result<String, String>,
) -> Result<Vec<String>, String> {
    let items = (0..doc.count(list)?).map(|at| {
        let path = format!("{list}.{at}");
        let serial = drive_name(kind, doc.text(&format!("{path}.serial"))?);
        Ok(format!("{serial}{}", read(&path)?))
    });
    let mut items = items.collect::<Result<Vec<_>, String>>()?;
    items.sort_unstable();
    match items.windows(2).find(|pair| pair[0] == pair[1]) {
        Some(pair) => Err(format!("{} names {} twice in {list}", doc.name, pair[0])),
        None => Ok(items),
    }
}

pub(super) fn numbered(record: &Doc, kind: &str, list: &str) -> Result<Vec<String>, String> {
    let number = |path: &str| record.number(&format!("{path}.nsid"));
    drives((record, kind), list, |path| {
        Ok(format!(" namespace {}", number(path)?))
    })
}

fn machine(record: &Doc, kind: &str) -> Result<Vec<(&'static str, String)>, String> {
    let drives = numbered(record, kind, "drives")?;
    let span = each(record, "drives", |path| {
        let span = record.number(&format!("{path}.span_bytes"))?;
        Ok(span.to_string())
    })?;
    let values = [
        record.text("instance_type")?.to_owned(),
        record.text("boot_id")?.to_owned(),
        drives.len().to_string(),
        drives.join(", "),
        span,
    ];
    Ok(MACHINE.into_iter().zip(values).collect())
}

fn sizes(workload: &Workload) -> String {
    let (bytes, weights) = (workload.object_bytes(), workload.weights());
    let large = workload.large_object_bytes();
    format!("objects of {bytes:?} bytes at weights {weights:?}, the large of {large}")
}

fn split(record: &Doc, series: &Series) -> Result<String, String> {
    let digest = record.text("split.workload_sha256")?;
    Ok(match digest == series.sizes.sha256() {
        true => sizes(&series.sizes),
        false => format!("the sizes of the workload {digest}"),
    })
}

pub(in super::super) fn pattern(metric: Metric) -> &'static str {
    match metric {
        Metric::Hit => "random-read",
        Metric::Fill => "sequential-write",
        Metric::Mixed => "mixed-95-5",
    }
}

fn written(record: &Doc, metric: Metric) -> Result<Option<(&'static str, String)>, String> {
    let stated = |path: &str| Ok(record.text(&format!("{path}.write_cache"))?.to_owned());
    Ok(match metric {
        Metric::Hit => None,
        Metric::Fill | Metric::Mixed => Some(("write guarantee", each(record, "drives", stated)?)),
    })
}

pub(super) fn condition(of: String, record: &Doc, kind: &str) -> Result<Settings, String> {
    let mut held = machine(record, kind)?;
    held.push(("condition", record.text("condition.name")?.to_owned()));
    Ok(Settings { of, held })
}

pub(super) fn declared(series: &Series) -> Settings {
    let of = "the series".to_owned();
    let held = vec![
        ("condition", series.condition.clone()),
        ("sizes", sizes(&series.workload)),
    ];
    Settings { of, held }
}

pub(super) fn climbed(
    (of, record, rung): (String, &Doc, &str),
    series: &Series,
) -> Result<Settings, String> {
    let mut settings = condition(of, record, series.workload.kind())?;
    settings.held.extend([
        ("mix and pattern", pattern(series.metric).to_owned()),
        ("sizes", split(record, series)?),
    ]);
    settings.held.extend(written(record, series.metric)?);
    settings.held.extend(place(record, |read| read(rung))?);
    Ok(settings)
}

type Read<'r> = &'r dyn Fn(&str) -> Result<String, String>;

pub(in super::super) fn spread(queues: &BTreeSet<u64>) -> String {
    let odd = queues.iter().filter(|queue| **queue % 2 == 1).count();
    format!("{} device queues, {odd} of them odd", queues.len())
}

fn place(
    record: &Doc,
    over: impl Fn(Read<'_>) -> Result<String, String>,
) -> Result<[(&'static str, String); 3], String> {
    let road = |path: &str| Ok(record.text(&format!("{path}.road"))?.to_owned());
    let shape = |path: &str| {
        let depth = record.number(&format!("{path}.depth"))?;
        let queues = record.number(&format!("{path}.queues"))?;
        Ok(format!("depth {depth} on {queues} queues"))
    };
    let spread = |path: &str| {
        let serial = record.text(&format!("{path}.serial"))?;
        let own = |at: &usize| record.text(&format!("drives.{at}.serial")) == Ok(serial);
        let at = (0..record.count("drives")?).find(own);
        let at = at.ok_or(format!("{} has a rung of no drive it names", record.name))?;
        let queue = |own: u64| record.number(&format!("drives.{at}.processor_queues.{own}.1"));
        let queues = 0..record.number(&format!("{path}.queues"))?;
        let queues = queues.map(queue).collect::<Result<BTreeSet<_>, _>>()?;
        Ok(spread(&queues))
    };
    Ok([
        ("road", over(&road)?),
        ("rung", over(&shape)?),
        (SPREAD, over(&spread)?),
    ])
}

pub(super) fn left_out(
    record: &Doc,
    settled: &str,
) -> Result<Option<(&'static str, String)>, String> {
    let count = |value: &Value| matches!(value, Value::Integer(_));
    let part = |name: &str| stated(record, &format!("{settled}.{name}"), count);
    match record.at(settled)? {
        Value::Null => Ok(None),
        Value::Object(_) => {
            let burst = burst(&part("burst_s")?, &part("burst_bytes")?);
            Ok(Some((BURST, burst)))
        }
        _ => Err(format!("{} holds another form of {settled}", record.name)),
    }
}

/// The milliseconds of a raw rung's shortest queue and of its longest, over which the rung's rates count.
pub(super) struct Ran {
    pub(super) shortest: u64,
    pub(super) longest: u64,
}

/// The directions that a rung of the metric's load drives.
pub(super) fn driven(metric: Metric) -> &'static [&'static str] {
    match metric {
        Metric::Hit => &["read"],
        Metric::Fill => &["write"],
        Metric::Mixed => &["read", "write"],
    }
}

/// `ran` refuses a rung of no job, one that states no time of a direction that it drove, and one whose shortest
/// queue ran for under nine tenths of its longest or for longer. It refuses one that states no shortest queue's time
/// too, but not one job over a part of a stated size, whose longest is its shortest. A rung that passes can still rate up to
/// a tenth low.
pub(super) fn ran(record: &Doc, rung: &str, metric: Metric) -> Result<Ran, String> {
    let queues = record.number(&format!("{rung}.queues"))?;
    let parts = record.count(&format!("{rung}.parts"))? as u64;
    let jobs = queues.saturating_mul(parts);
    if jobs == 0 {
        return Err(format!("{} states no job in {rung}", record.name));
    }
    let ms = |path: String| record.figure(&path).map(|ms| ms as u64);
    let times = driven(metric).iter();
    let times = times.map(|side| ms(format!("{rung}.{side}.ran_ms")));
    let longest = times.collect::<Result<Vec<_>, _>>()?;
    let longest = longest.into_iter().max().unwrap_or(0);
    let stated = format!("{rung}.shortest_queue_ms");
    let shortest = match record.at(&stated) {
        Err(_) if jobs == 1 && record.at(&format!("{rung}.parts.0.size")).is_ok() => longest,
        Err(why) => {
            let again = "its queues' times are unknown, so its run is to be made again";
            return Err(format!("{why}: {again}"));
        }
        Ok(_) => ms(stated)?,
    };
    let named = |why: String| format!("{}: {rung}: {why}", record.name);
    together("queue", shortest, longest).map_err(named)?;
    match shortest > longest {
        true => Err(format!(
            "{} states in {rung} a shortest queue of {shortest} ms and a longest of {longest}",
            record.name
        )),
        false => Ok(Ran { shortest, longest }),
    }
}

pub(super) fn as_asked(offered: f64, asked: f64) -> bool {
    (offered - asked).abs() <= OFFERED_WITHIN * asked
}

pub(super) fn burst(seconds: &str, bytes: &str) -> String {
    format!("{seconds} seconds, {bytes} bytes")
}

pub(super) fn asked_burst(series: &Series, ceiling_per_s: f64) -> String {
    let seconds = series.burst_s;
    let bytes = (seconds as f64 * ceiling_per_s) as u64;
    match (series.metric, series.load) {
        (Metric::Fill, Load::Saturation) => burst("unstated", &bytes.to_string()),
        _ => burst(&seconds.to_string(), "unstated"),
    }
}

pub(super) fn raw(of: String, side: &Side, series: &Series) -> Result<Settings, String> {
    let record = &side.record;
    let kind = series.workload.kind();
    if numbered(record, kind, "rungs")? != numbered(record, kind, "drives")? {
        return Err(format!("{} holds no one rung for each drive", record.name));
    }
    let rungs = |read: Read<'_>| each(record, "rungs", read);
    let longest = (0..record.count("rungs")?)
        .map(|at| Ok(ran(record, &format!("rungs.{at}"), series.metric)?.longest));
    let longest = longest.collect::<Result<Vec<_>, String>>()?;
    let (least, most) = (longest.iter().min(), longest.iter().max());
    if let Some((least, most)) = least.zip(most) {
        together("drive", *least, *most).map_err(|why| format!("{}: {why}", record.name))?;
    }
    let pacing = |path: &str| match record.at(&format!("{path}.pacing"))? {
        Value::Null => Ok(UNPACED.to_owned()),
        _ => {
            let rate = |name: &str| record.number(&format!("{path}.pacing.{name}"));
            let (asked, offered) = (rate("asked_per_s")?, rate("offered_per_s")?);
            let within = as_asked(offered as f64, asked as f64);
            Ok(format!(
                "{} requests a second",
                if within { asked } else { offered }
            ))
        }
    };
    let whole = |value: &Value| matches!(value, Value::Integer(_));
    let part = |name: &str| stated(record, &format!("length.{name}"), whole);
    let (seconds, bytes) = (part("seconds")?, part("bytes")?);
    let length = match (seconds.as_str(), bytes.as_str()) {
        (UNSTATED, UNSTATED) => return Err(format!("{} states no length", record.name)),
        (seconds, UNSTATED) => format!("{seconds} seconds"),
        (UNSTATED, bytes) => format!("{bytes} bytes"),
        _ => return Err(format!("{} states two lengths", record.name)),
    };
    let mut held = machine(record, kind)?;
    let own = record.text("condition.name")?;
    let named = match own {
        AS_FOUND => side.condition.text("condition.name")?.to_owned(),
        own => format!("{own}, which the point made itself"),
    };
    held.extend([
        ("condition", named),
        (
            "mix and pattern",
            rungs(&|path| Ok(record.text(&format!("{path}.load"))?.to_owned()))?,
        ),
        ("sizes", split(record, series)?),
        (OFFERED, rungs(&pacing)?),
        ("planned length", length),
    ]);
    held.extend(written(record, series.metric)?);
    held.extend(place(record, rungs)?);
    if series.load == Load::Saturation {
        held.extend(left_out(record, "settled")?);
    }
    Ok(Settings { of, held })
}

fn asked(workload: &Workload, series: &Series) -> String {
    let share = workload.miss_share();
    let share = share.numerator() as f64 / share.denominator() as f64;
    let named = match (series.metric, series.load) {
        (Metric::Hit, _) => share == 0.0,
        (Metric::Fill, Load::Saturation) => true,
        (Metric::Fill, _) => share >= FILL_SHARE,
        (Metric::Mixed, _) => share == 0.05,
    };
    match named {
        true => pattern(series.metric).to_owned(),
        false => format!("a miss share of {share}"),
    }
}

fn planned(workload: &Workload, series: &Series, seed: u64) -> Result<String, String> {
    let seconds = match (series.metric, series.load) {
        (Metric::Fill, Load::Saturation) => {
            let tape = Tape::of(workload, seed);
            let tape = tape.ok_or(format!("the workload lists no seed {seed}"))?;
            let bytes: u128 = tape.load().map(tape.bytes()).map(u128::from).sum();
            return Ok(format!("{bytes} bytes"));
        }
        (Metric::Hit, Load::Saturation) => workload.saturation_s(),
        _ => workload.steady_s(),
    };
    Ok(format!("{seconds} seconds"))
}

pub(super) fn cache(of: String, side: &Side, series: &Series) -> Result<Settings, String> {
    let (record, workload) = (&side.record, &series.workload);
    let kind = workload.kind();
    let named = drives((record, kind), "owners", |path| {
        let node = record.text(&format!("{path}.namespace"))?;
        let number = namespace(node);
        let number = number.ok_or(format!("{} names the node {node}", record.name))?;
        Ok(format!(" namespace {number}"))
    })?;
    let (phase, word) = series.phase();
    let own = record.text(&format!("{phase}.phase"))?;
    let serials = |list: &str| drives((record, kind), list, |_| Ok(String::new()));
    if own != word || serials(&format!("{phase}.owners"))? != serials("owners")? {
        let why = format!("{phase} is {own} and not {word} of each owner");
        return Err(format!("{}: {why}", record.name));
    }
    let settled = format!("{phase}.settled");
    if series.load == Load::Saturation
        && *record.at(&settled)? != Value::Null
        && serials(&format!("{settled}.owners"))? != serials("owners")?
    {
        return Err(format!("{}: {settled} is not of each owner", record.name));
    }

    let values = [
        stated(record, "instance_type", is_text)?,
        record.text("boot_id")?.to_owned(),
        named.len().to_string(),
        named.join(", "),
        record.number("bytes")?.to_string(),
    ];
    let mut held: Vec<_> = MACHINE.into_iter().zip(values).collect();
    let named = side.condition.text("condition.name")?;
    let offered = match (series.metric, series.load) {
        (Metric::Hit | Metric::Fill, Load::Saturation) => UNPACED.to_owned(),
        _ => format!("{} requests a second", workload.requests_per_second()),
    };
    held.extend([
        ("condition", named.to_owned()),
        ("mix and pattern", asked(workload, series)),
        ("sizes", sizes(workload)),
        (OFFERED, offered),
        (
            "planned length",
            planned(workload, series, record.number("seed")?)?,
        ),
    ]);
    if series.metric != Metric::Hit {
        held.push(("write guarantee", WRITE_THROUGH.to_owned()));
    }
    if series.load == Load::Saturation {
        held.extend(left_out(record, &format!("{phase}.settled"))?);
    }
    Ok(Settings { of, held })
}

pub(super) fn build(of: String, record: &Doc, kind: &str) -> Result<Settings, String> {
    let owners = |member: &str, form: fn(&Value) -> bool| {
        each(record, "owners", |path| {
            stated(record, &format!("{path}.{member}"), form)
        })
    };
    fn count(value: &Value) -> bool {
        matches!(value, Value::Integer(_))
    }
    let phases = |value: &Value| match value {
        Value::Array(phases) => phases.iter().all(|phase| match phase {
            Value::Text(phase) => PHASES.iter().any(|known| known.word() == phase),
            _ => false,
        }),
        value => unstated(value),
    };
    let fills = |value: &Value| count(value) || unstated(value);
    let bounds = |value: &Value| counts(value, &["gets", "fills"]);
    let share = |value: &Value| counts(value, &["bytes", "interval", "owners"]);
    let bodies = |value: &Value| match value {
        Value::Object(held) => match held.iter().find(|(name, _)| name == "word") {
            Some((_, Value::Text(word))) => match word.as_str() {
                "whole" => held.len() == 1,
                word => word == "fragments",
            },
            _ => false,
        },
        value => unstated(value),
    };
    let shape = |value: &Value| match value {
        Value::Object(held) => held.iter().all(|(name, value)| match name.as_str() {
            "best_fit" | "hold_full" => matches!(value, Value::Bool(_)),
            _ => count(value),
        }),
        _ => false,
    };
    let own = |path: &str| {
        let part = |name: &str, form| stated(record, &format!("{path}.{name}"), form);
        let (asked, held) = (
            part("queue.pairs_requested", count)?,
            part("queue.pairs", count)?,
        );
        let selected = part("shape_selected", |value| matches!(value, Value::Bool(_)))?;
        Ok(format!(" asked {asked}, held {held}, selected {selected}"))
    };
    let selected = |value: &Value| matches!(value, Value::Bool(_));
    let held = [
        ("commit", record.text("commit")?.to_owned()),
        ("executable", record.text("executable_sha256")?.to_owned()),
        ("shape", stated(record, "shape", shape)?),
        ("compare", stated(record, "compare", is_text)?),
        ("clock", stated(record, "clock", is_text)?),
        ("journal", stated(record, "journal", is_text)?),
        ("fills in flight", stated(record, "fills_in_flight", fills)?),
        ("bodies", stated(record, "bodies", bodies)?),
        ("bounds", stated(record, "bounds", bounds)?),
        ("recovery share", stated(record, "recovery_share", share)?),
        ("phases", stated(record, "run_phases", phases)?),
        ("shape selected", owners("shape_selected", selected)?),
        ("queue pairs asked", owners("queue.pairs_requested", count)?),
        ("queue pairs", owners("queue.pairs", count)?),
        (
            "each owner",
            drives((record, kind), "owners", own)?.join("; "),
        ),
    ];
    Ok(Settings {
        of,
        held: held.into(),
    })
}
