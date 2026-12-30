use std::collections::BTreeSet;

use super::super::unit::{Refusal, drive_name, namespace, refusal};
use super::ceiling::Climbed;
use super::series::{Doc, Load, Metric, Series, Side};
use crate::measure::reader::Value;
use crate::measure::samples::PHASES;
use crate::measure::tape::Tape;
use crate::measure::workload::Workload;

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
                .map(|(name, value)| format!("{name} {}", shown(value)))
                .collect();
            format!("({})", held.join(", "))
        }
    }
}

fn stated(doc: &Doc, path: &str, form: fn(&Value) -> bool) -> Result<String, String> {
    match doc.at(path).unwrap_or(&Value::Null) {
        value if *value == Value::Null || form(value) => Ok(shown(value)),
        _ => Err(format!("{} holds another form of {path}", doc.name)),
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
    (of, record, climbed): (String, &Doc, &Climbed),
    series: &Series,
) -> Result<Settings, String> {
    let mut settings = condition(of, record, series.workload.kind())?;
    settings.held.extend([
        ("mix and pattern", pattern(series.metric).to_owned()),
        ("sizes", split(record, series)?),
    ]);
    settings.held.extend(written(record, series.metric)?);
    let rung = |read: Read<'_>| read(&climbed.rung);
    settings
        .held
        .extend(place(record, rung, Some(&climbed.path))?);
    Ok(settings)
}

type Read<'r> = &'r dyn Fn(&str) -> Result<String, String>;

pub(in super::super) fn spread(queues: &BTreeSet<u64>) -> String {
    let odd = queues.iter().filter(|queue| **queue % 2 == 1).count();
    format!("{} device queues, {odd} of them odd", queues.len())
}

/// With `climb` set to the rung's climb, `rung_queues` reads the first N entries of the climb's
/// `processor_queues` for a rung of N queues, or each of the rung's `queue_ids` less one when the
/// climb's `processor_queues` is null or absent and `queue_ids` is present and non-null. If
/// `climb` is `None` or both fields are null or absent, it reads the first N entries of the
/// `processor_queues` of the drive whose serial the rung names.
pub(in super::super) fn rung_queues(
    record: &Doc,
    climb: Option<&str>,
    rung: &str,
) -> Result<BTreeSet<u64>, String> {
    let serial = record.text(&format!("{rung}.serial"))?;
    let own = |at: &usize| record.text(&format!("drives.{at}.serial")) == Ok(serial);
    let at = (0..record.count("drives")?).find(own);
    let at = at.ok_or(format!("{} has a rung of no drive it names", record.name))?;
    let stated = |path: String| match record.at(&path) {
        Ok(Value::Null) | Err(_) => None,
        Ok(_) => Some(path),
    };
    let map = climb.and_then(|climb| stated(format!("{climb}.processor_queues")));
    let ids = climb.and_then(|_| stated(format!("{rung}.queue_ids")));
    let first = |map: &str| -> Result<BTreeSet<u64>, String> {
        let queues = 0..record.number(&format!("{rung}.queues"))?;
        let queue = |own: u64| record.number(&format!("{map}.{own}.1"));
        queues.map(queue).collect()
    };
    match (map, ids) {
        (Some(map), _) => first(&map),
        (None, Some(ids)) => {
            let queue = |own: usize| {
                let id = record.number(&format!("{ids}.{own}"))?;
                let none = || format!("{} names the queue ID 0 at {ids}", record.name);
                id.checked_sub(1).ok_or_else(none)
            };
            (0..record.count(&ids)?).map(queue).collect()
        }
        (None, None) => first(&format!("drives.{at}.processor_queues")),
    }
}

fn place(
    record: &Doc,
    over: impl Fn(Read<'_>) -> Result<String, String>,
    climb: Option<&str>,
) -> Result<[(&'static str, String); 3], String> {
    let road = |path: &str| Ok(record.text(&format!("{path}.road"))?.to_owned());
    let shape = |path: &str| {
        let depth = record.number(&format!("{path}.depth"))?;
        let queues = record.number(&format!("{path}.queues"))?;
        Ok(format!("depth {depth} on {queues} queues"))
    };
    let queues = |rung: &str| Ok(spread(&rung_queues(record, climb, rung)?));
    Ok([
        ("road", over(&road)?),
        ("rung", over(&shape)?),
        (SPREAD, over(&queues)?),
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
    held.extend(place(record, rungs, None)?);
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
        value => *value == Value::Text("unstated".to_owned()),
    };
    let fills = |value: &Value| count(value) || *value == Value::Text(UNSTATED.to_owned());
    let object = |value: &Value| {
        matches!(value, Value::Object(_)) || *value == Value::Text(UNSTATED.to_owned())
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
        ("bodies", stated(record, "bodies", object)?),
        ("bounds", stated(record, "bounds", object)?),
        ("recovery share", stated(record, "recovery_share", object)?),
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
