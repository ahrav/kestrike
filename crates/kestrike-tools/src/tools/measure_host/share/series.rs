use std::path::{Component, Path};

use crate::measure::input;
use crate::measure::reader::{self, Value};
use crate::measure::sha256;
use crate::measure::workload::Workload;
use crate::tools::measure_composed::member::split;

const FILE_MAX_BYTES: u64 = 1 << 26;
const FORM: u64 = 1;
const BURST_LEAST_S: u64 = 5;
/// The series' word for a volume that its owner filled and evicts from.
pub(super) const FULL: &str = "full";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in super::super) enum Metric {
    Hit,
    Fill,
    Mixed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in super::super) enum Load {
    Saturation,
    Half,
    Ninety,
}

pub(in super::super) const METRICS: [(&str, Metric); 3] = [
    ("hit", Metric::Hit),
    ("fill", Metric::Fill),
    ("mixed", Metric::Mixed),
];
pub(in super::super) const LOADS: [(&str, Load); 3] = [
    ("saturation", Load::Saturation),
    ("half", Load::Half),
    ("ninety", Load::Ninety),
];

pub(in super::super) fn words(metric: Metric, load: Load) -> (&'static str, &'static str) {
    let metric = METRICS.iter().find(|(_, own)| *own == metric);
    let load = LOADS.iter().find(|(_, own)| *own == load);
    let named = metric.zip(load);
    named.map_or(("", ""), |(metric, load)| (metric.0, load.0))
}

pub(in super::super) struct Doc {
    pub(super) name: String,
    pub(super) sha256: String,
    pub(super) value: Value,
}

impl Doc {
    pub(in super::super) fn read(name: String, bytes: &[u8]) -> Result<Doc, String> {
        let value = reader::parse(bytes).map_err(|fault| format!("{name}: {fault}"))?;
        let sha256 = sha256::hex(bytes);
        Ok(Doc {
            name,
            sha256,
            value,
        })
    }

    pub(in super::super) fn digest(&self) -> &str {
        &self.sha256
    }

    pub(in super::super) fn at(&self, path: &str) -> Result<&Value, String> {
        fn step<'v>(value: &'v Value, key: &str) -> Option<&'v Value> {
            match value {
                Value::Object(held) => {
                    let own = held.iter().find(|(name, _)| name == key);
                    own.map(|(_, value)| value)
                }
                Value::Array(items) => items.get(key.parse::<usize>().ok()?),
                _ => None,
            }
        }
        let found = path.split('.').try_fold(&self.value, step);
        found.ok_or_else(|| format!("{} lacks the member {path}", self.name))
    }

    fn other(&self, path: &str, form: &str) -> String {
        format!("{} holds no {form} at {path}", self.name)
    }

    pub(in super::super) fn text(&self, path: &str) -> Result<&str, String> {
        match self.at(path)? {
            Value::Text(text) => Ok(text),
            _ => Err(self.other(path, "text")),
        }
    }

    pub(in super::super) fn number(&self, path: &str) -> Result<u64, String> {
        match self.at(path)? {
            Value::Integer(number) => Ok(*number),
            _ => Err(self.other(path, "whole number")),
        }
    }

    pub(in super::super) fn figure(&self, path: &str) -> Result<f64, String> {
        match self.number(path)? {
            0 => Err(format!("{} reads 0 at {path}", self.name)),
            number => Ok(number as f64),
        }
    }

    pub(in super::super) fn count(&self, path: &str) -> Result<usize, String> {
        match self.at(path)? {
            Value::Array(items) => Ok(items.len()),
            _ => Err(self.other(path, "list")),
        }
    }

    fn exactly(&self, path: &str, keys: &[&str]) -> Result<(), String> {
        let value = match path {
            "" => &self.value,
            path => self.at(path)?,
        };
        let Value::Object(held) = value else {
            return Err(self.other(path, "object"));
        };
        let unknown = held.iter().find(|(name, _)| !keys.contains(&name.as_str()));
        match unknown {
            Some((name, _)) => Err(format!("{} holds the unknown member {name:?}", self.name)),
            None => Ok(()),
        }
    }
}

pub(super) struct Side {
    pub(super) record: Doc,
    pub(super) condition: Doc,
    pub(super) conditioned_us: u64,
    pub(super) released_us: u64,
    pub(super) first_us: u64,
}

/// `full` holds, in a series of the condition `FULL`, one entry for each owner: its record of a full side, or
/// `None` where the series names none.
pub(super) struct Cache {
    pub(super) side: Side,
    pub(super) busy: Vec<Doc>,
    pub(super) full: Vec<Option<Doc>>,
}

/// The raw point over the span as the cache left it, read behind the cache side of the pair `pair`, counted
/// from 1.
pub(super) struct Left {
    pub(super) record: Doc,
    pub(super) pair: u64,
}

pub(super) struct Pair {
    pub(super) raw_first: bool,
    pub(super) raw: Option<Side>,
    pub(super) cache: Option<Cache>,
}

pub(super) struct Series {
    pub(super) name: String,
    pub(super) sha256: String,
    pub(super) metric: Metric,
    pub(super) load: Load,
    pub(super) burst_s: u64,
    pub(super) condition: String,
    pub(super) commit: String,
    pub(super) executable: String,
    pub(super) workload: Workload,
    /// The SHA-256 of the workload file's bytes, its composition member included.
    pub(super) workload_sha256: String,
    pub(super) sizes: Workload,
    pub(super) sweeps: Vec<Doc>,
    pub(super) point: Option<Side>,
    pub(super) left: Option<Left>,
    pub(super) set: u64,
    pub(super) pairs: Vec<Pair>,
}

impl Series {
    pub(super) fn build(&self) -> (&str, &str) {
        (&self.commit, &self.executable)
    }

    pub(super) fn words(&self) -> (&'static str, &'static str) {
        words(self.metric, self.load)
    }
}

struct Reader<'r> {
    dir: &'r Path,
    doc: Doc,
    full: bool,
}

impl Reader<'_> {
    fn bytes(&self, path: &str) -> Result<(String, Vec<u8>), String> {
        self.doc.exactly(path, &["file", "sha256"])?;
        let file = self.doc.text(&format!("{path}.file"))?;
        let digest = self.doc.text(&format!("{path}.sha256"))?;
        let mut steps = Path::new(file).components();
        let inside = steps.all(|step| matches!(step, Component::Normal(_)));
        if file.is_empty() || !inside {
            let why = format!("{path} names {file:?}, outside the series' directory");
            return Err(why);
        }
        let bytes = input::file(&self.dir.join(file), FILE_MAX_BYTES);
        let bytes = bytes.map_err(|why| format!("{file}: {why}"))?;
        match sha256::hex(&bytes) == digest {
            true => Ok((file.to_owned(), bytes)),
            false => Err(format!("{file} has another SHA-256 than the series states")),
        }
    }

    fn record(&self, path: &str, word: Option<&str>) -> Result<Doc, String> {
        let (name, bytes) = self.bytes(path)?;
        let record = Doc::read(name, &bytes)?;
        let form = record.number("form")?;
        if form != FORM {
            return Err(format!("{} is of the unknown form {form}", record.name));
        }
        let Some(word) = word else {
            return Ok(record);
        };
        match record.text("word")? {
            own if own == word => Ok(record),
            own => Err(format!(
                "{} is of the word {own} and not {word}",
                record.name
            )),
        }
    }

    /// A `composed` file is read with its composition member cut, as `measure-composed` reads it.
    fn workload(&self, path: &str, composed: bool) -> Result<(Workload, String), String> {
        let (name, bytes) = self.bytes(path)?;
        let digest = sha256::hex(&bytes);
        let plain = match composed {
            true => split(&bytes).map(|split| split.plain.into_bytes()),
            false => Ok(bytes),
        };
        let plain = plain.map_err(|why| format!("{name}: {why}"))?;
        let read = Workload::read(&plain).map_err(|refusal| format!("{name}: {refusal}"))?;
        Ok((read, digest))
    }

    fn side(&self, path: &str, word: Option<&str>) -> Result<Option<Side>, String> {
        if *self.doc.at(path)? == Value::Null {
            return Ok(None);
        }
        let instants = ["conditioned_us", "released_us", "first_us"];
        let more = match (word, self.full) {
            (Some(_), _) => &[][..],
            (None, false) => &["busy"][..],
            (None, true) => &["busy", FULL][..],
        };
        let own = [&["record", "condition"], &instants[..], more].concat();
        self.doc.exactly(path, &own)?;
        let instant = |name: &str| self.doc.number(&format!("{path}.{name}"));
        Ok(Some(Side {
            record: self.record(&format!("{path}.record"), word)?,
            condition: self.record(&format!("{path}.condition"), Some("condition"))?,
            conditioned_us: instant(instants[0])?,
            released_us: instant(instants[1])?,
            first_us: instant(instants[2])?,
        }))
    }

    fn cache(&self, path: &str, metric: Metric) -> Result<Option<Cache>, String> {
        let Some(side) = self.side(path, None)? else {
            return Ok(None);
        };
        let lines = format!("{path}.busy");
        let (word, phase) = match metric {
            Metric::Fill => ("FILL-BUSY ", "load"),
            Metric::Hit | Metric::Mixed => ("BUSY ", "saturation"),
        };
        let line = |at: usize| {
            let place = format!("{lines}.{at}");
            let object = self.doc.text(&place)?.strip_prefix(word);
            let object = object.ok_or(format!("{place} is no line {}", word.trim_end()))?;
            let line = Doc::read(place, object.as_bytes())?;
            match line.text("phase")? == phase {
                true => Ok(line),
                false => Err(format!("{} is not of the phase {phase}", line.name)),
            }
        };
        let busy = (0..self.doc.count(&lines)?).map(line);
        let busy = busy.collect::<Result<_, String>>()?;
        let owners = format!("{path}.{FULL}");
        let owner = |at: usize| {
            let place = format!("{owners}.{at}");
            match self.doc.at(&place)? {
                Value::Null => Ok(None),
                _ => self.record(&place, None).map(Some),
            }
        };
        let full = match self.full {
            true => (0..self.doc.count(&owners)?).map(owner).collect(),
            false => Ok(Vec::new()),
        };
        Ok(Some(Cache {
            side,
            busy,
            full: full?,
        }))
    }

    fn left(&self) -> Result<Option<Left>, String> {
        if !self.full || *self.doc.at("left")? == Value::Null {
            return Ok(None);
        }
        self.doc.exactly("left", &["record", "pair"])?;
        Ok(Some(Left {
            record: self.record("left.record", Some("point"))?,
            pair: self.doc.number("left.pair")?,
        }))
    }

    fn pair(&self, at: usize, metric: Metric) -> Result<Pair, String> {
        let path = format!("pairs.{at}");
        self.doc.exactly(&path, &["first", "raw", "cache"])?;
        let raw_first = match self.doc.text(&format!("{path}.first"))? {
            "raw" => true,
            "cache" => false,
            other => return Err(format!("{path}.first reads {other:?}, not raw or cache")),
        };
        Ok(Pair {
            raw_first,
            raw: self.side(&format!("{path}.raw"), Some("point"))?,
            cache: self.cache(&format!("{path}.cache"), metric)?,
        })
    }
}

impl Series {
    pub(super) fn read(path: &Path) -> Result<Series, String> {
        let name = path.display().to_string();
        let bytes = input::file(path, FILE_MAX_BYTES);
        let read = bytes.and_then(|bytes| Series::of(path, &name, &bytes));
        read.map_err(|why| format!("{name}: {why}"))
    }

    fn of(path: &Path, name: &str, bytes: &[u8]) -> Result<Series, String> {
        let doc = Doc::read("the series".to_owned(), bytes)?;
        let keys = [
            "form",
            "metric",
            "load",
            "burst_s",
            "condition",
            "build",
            "workload",
            "sizes",
            "ceiling",
            "pairs_set",
            "pairs",
            "left",
        ];
        let full = doc.text("condition")? == FULL;
        doc.exactly("", &keys[..keys.len() - usize::from(!full)])?;
        doc.exactly("build", &["commit", "executable_sha256"])?;
        doc.exactly("ceiling", &["sweeps", "point"])?;
        if doc.number("form")? != FORM {
            return Err("its form is not 1".to_owned());
        }
        let burst_s = doc.number("burst_s")?;
        if burst_s < BURST_LEAST_S {
            return Err(format!(
                "its burst_s reads {burst_s}, under {BURST_LEAST_S}"
            ));
        }
        let (metric, load) = (doc.text("metric")?, doc.text("load")?);
        let metric = METRICS.iter().find(|(name, _)| *name == metric);
        let load = LOADS.iter().find(|(name, _)| *name == load);
        let metric = metric.ok_or("its metric is none of hit, fill and mixed")?.1;
        let load = load
            .ok_or("its load is none of saturation, half and ninety")?
            .1;
        let parent = path.parent().filter(|dir| !dir.as_os_str().is_empty());
        let dir = parent.unwrap_or(Path::new("."));
        let reader = Reader { dir, doc, full };
        let doc = &reader.doc;
        let sweeps = 0..doc.count("ceiling.sweeps")?;
        let sweeps = sweeps.map(|at| reader.record(&format!("ceiling.sweeps.{at}"), Some("sweep")));
        let pairs = (0..doc.count("pairs")?).map(|at| reader.pair(at, metric));
        let (workload, workload_sha256) = reader.workload("workload", full)?;
        Ok(Series {
            name: name.to_owned(),
            sha256: doc.sha256.clone(),
            metric,
            load,
            burst_s,
            condition: doc.text("condition")?.to_owned(),
            commit: doc.text("build.commit")?.to_owned(),
            executable: doc.text("build.executable_sha256")?.to_owned(),
            workload,
            workload_sha256,
            sizes: reader.workload("sizes", false)?.0,
            sweeps: sweeps.collect::<Result<_, _>>()?,
            point: reader.side("ceiling.point", Some("point"))?,
            left: reader.left()?,
            set: doc.number("pairs_set")?,
            pairs: pairs.collect::<Result<_, _>>()?,
        })
    }
}
