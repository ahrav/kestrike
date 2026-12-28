use std::collections::BTreeSet;

use super::super::unit::{Refusal, refusal, volume};
use super::series::{Cache, Doc, Load, Metric, Series, Side};
use crate::measure::reader::Value;
use crate::measure::tape::Tape;
use crate::measure::workload::Workload;

const MACHINE: [&str; 5] = ["instance", "boot", "count of drives", "drives", "span"];
pub(super) const BURST: &str = "burst left out";
const WRITE_THROUGH: &str = "write through";
const FILL_SHARE: f64 = 0.999;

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

pub(super) fn each(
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
    doc: &Doc,
    list: &str,
    read: impl Fn(&str) -> Result<String, String>,
) -> Result<Vec<String>, String> {
    let items = (0..doc.count(list)?).map(|at| {
        let path = format!("{list}.{at}");
        let serial = doc.text(&format!("{path}.serial"))?;
        let serial = volume(serial).map_or(serial.to_owned(), |digits| format!("vol{digits}"));
        Ok(format!("{serial} namespace {}", read(&path)?))
    });
    let mut items = items.collect::<Result<Vec<_>, String>>()?;
    items.sort_unstable();
    Ok(items)
}

pub(super) fn own_drives(record: &Doc) -> Result<Vec<String>, String> {
    let number = |path: &str| record.number(&format!("{path}.nsid"));
    drives(record, "drives", |path| Ok(number(path)?.to_string()))
}

fn machine(record: &Doc) -> Result<Vec<(&'static str, String)>, String> {
    let drives = own_drives(record)?;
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

pub(super) fn condition(of: String, record: &Doc) -> Result<Settings, String> {
    let mut held = machine(record)?;
    held.push(("condition", record.text("condition.name")?.to_owned()));
    Ok(Settings { of, held })
}

pub(super) fn climbed(
    (of, record, rung): (String, &Doc, &str),
    series: &Series,
) -> Result<Settings, String> {
    let mut settings = condition(of, record)?;
    settings.held.extend([
        ("mix and pattern", pattern(series.metric).to_owned()),
        ("sizes", split(record, series)?),
    ]);
    settings.held.extend(written(record, series.metric)?);
    settings.held.extend(place(record, |read| read(rung))?);
    Ok(settings)
}

type Read<'r> = &'r dyn Fn(&str) -> Result<String, String>;

fn place(
    record: &Doc,
    over: impl Fn(Read<'_>) -> Result<String, String>,
) -> Result<[(&'static str, String); 2], String> {
    let road = |path: &str| Ok(record.text(&format!("{path}.road"))?.to_owned());
    let shape = |path: &str| {
        let depth = record.number(&format!("{path}.depth"))?;
        let queues = record.number(&format!("{path}.queues"))?;
        Ok(format!("depth {depth} on {queues} queues"))
    };
    Ok([("road", over(&road)?), ("rung", over(&shape)?)])
}

fn left_out(record: &Doc, settled: &str) -> Result<Option<(&'static str, String)>, String> {
    let stated = |name: &str| record.at(&format!("{settled}.{name}")).map(shown);
    Ok(match record.at(settled)? {
        Value::Null => None,
        _ => Some((BURST, burst(&stated("burst_s")?, &stated("burst_bytes")?))),
    })
}

fn burst(seconds: &str, bytes: &str) -> String {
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
    if record.count("rungs")? != record.count("drives")? {
        return Err(format!("{} holds no rung for each drive", record.name));
    }
    let rungs = |read: Read<'_>| each(record, "rungs", read);
    let pacing = |path: &str| match record.at(&format!("{path}.pacing"))? {
        Value::Null => Ok("unpaced".to_owned()),
        _ => {
            let rate = record.number(&format!("{path}.pacing.asked_per_s"))?;
            Ok(format!("{rate} requests a second"))
        }
    };
    let length = match record.number("length.seconds") {
        Ok(seconds) => format!("{seconds} seconds"),
        Err(_) => format!("{} bytes", record.number("length.bytes")?),
    };
    let mut held = machine(record)?;
    let named = side.condition.text("condition.name")?;
    held.extend([
        ("condition", named.to_owned()),
        (
            "mix and pattern",
            rungs(&|path| Ok(record.text(&format!("{path}.load"))?.to_owned()))?,
        ),
        ("sizes", split(record, series)?),
        ("offered rate", rungs(&pacing)?),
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

pub(super) fn cache(
    of: String,
    cache: &Cache,
    series: &Series,
    phase: &str,
) -> Result<Settings, String> {
    let (record, workload) = (&cache.side.record, &series.workload);
    let digest = record.text("workload_sha256")?;
    if digest != workload.sha256() {
        return Err(format!("{} ran the workload {digest}", record.name));
    }
    let drives = drives(record, "owners", |path| {
        let node = record.text(&format!("{path}.namespace"))?;
        let number = node.rsplit_once('n').map(|(_, number)| number);
        Ok(number.unwrap_or(node).to_owned())
    })?;
    let values = [
        shown(record.at("instance_type")?),
        record.text("boot_id")?.to_owned(),
        drives.len().to_string(),
        drives.join(", "),
        record.number("bytes")?.to_string(),
    ];
    let mut held: Vec<_> = MACHINE.into_iter().zip(values).collect();
    let named = cache.side.condition.text("condition.name")?;
    let offered = match series.load {
        Load::Saturation => "unpaced".to_owned(),
        Load::Half | Load::Ninety => {
            format!("{} requests a second", workload.requests_per_second())
        }
    };
    held.extend([
        ("condition", named.to_owned()),
        ("mix and pattern", asked(workload, series)),
        ("sizes", sizes(workload)),
        ("offered rate", offered),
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

pub(super) fn build(of: String, record: &Doc) -> Result<Settings, String> {
    let stated = |name: &str| {
        let member = record.at(name).ok();
        member.map_or("unstated".to_owned(), shown)
    };
    let owners = |member: &str| {
        each(record, "owners", |path| {
            let own = record.at(&format!("{path}.{member}")).ok();
            Ok(own.map_or("unstated".to_owned(), shown))
        })
    };
    let held = [
        ("commit", record.text("commit")?.to_owned()),
        ("executable", record.text("executable_sha256")?.to_owned()),
        ("shape", shown(record.at("shape")?)),
        ("compare", stated("compare")),
        ("clock", stated("clock")),
        ("journal", stated("journal")),
        ("phases", stated("run_phases")),
        ("shape selected", owners("shape_selected")?),
        ("queue pairs asked", owners("queue.pairs_requested")?),
        ("queue pairs", owners("queue.pairs")?),
    ];
    Ok(Settings {
        of,
        held: held.into(),
    })
}
