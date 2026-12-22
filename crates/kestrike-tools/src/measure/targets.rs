//! [`Targets::read`] reads a kind's targets file, `{"kind": K, "targets": [ROW, ...]}`. Each row
//! is an object whose string `id` names a measure of the file's kind. Rows may include additional
//! members, and [`Targets::read`] uses `id` alone. It refuses the whole file where a row holds the
//! retired member `target`, with or without `id`.

use std::collections::HashSet;
use std::fmt;

use super::reader::{self, Fault, Value};

pub const SAMPLES: [&str; 10] = [
    "hit-latency-p50",
    "hit-latency-p90",
    "hit-latency-p99",
    "hit-latency-large-p99",
    "fill-latency-p99",
    "hit-throughput",
    "fill-throughput",
    "first-recovered-hit",
    "origin-load",
    "refill-time",
];

pub const RAW: [&str; 7] = [
    "raw-read-p50",
    "raw-read-p90",
    "raw-read-p99",
    "raw-read-large-p99",
    "raw-write-p99",
    "raw-read-rate",
    "raw-write-rate",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    Unreadable(Fault),
    Type(&'static str),
    Missing,
    Unknown,
    Empty,
    Kind,
    Target,
    Repeated,
    Retired,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    path: String,
    problem: Problem,
}

impl Refusal {
    accessors!(copied {} borrowed { path: str, problem: Problem });
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if !self.path.is_empty() {
            write!(f, "{}: ", self.path)?;
        }
        match &self.problem {
            Problem::Unreadable(fault) => write!(f, "{fault}"),
            Problem::Type(kind) => write!(f, "is not {kind}"),
            Problem::Missing => write!(f, "the key is missing"),
            Problem::Unknown => write!(f, "the key is unknown"),
            Problem::Empty => write!(f, "is empty"),
            Problem::Kind => write!(f, "names another kind than the workload file"),
            Problem::Target => write!(f, "names no measure of the file's kind"),
            Problem::Repeated => write!(f, "repeats an earlier target"),
            Problem::Retired => write!(f, "the key is retired; a row names itself under id"),
        }
    }
}

impl std::error::Error for Refusal {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Targets {
    kind: String,
    ids: Vec<String>,
}

impl Targets {
    accessors!(copied {} borrowed { kind: str, ids: [String] });

    pub fn holds(&self, id: &str) -> bool {
        self.ids.iter().any(|held| held == id)
    }

    pub fn read(bytes: &[u8], workload_kind: &str) -> Result<Targets, Refusal> {
        let refuse = |path: &str, problem| Refusal {
            path: path.to_owned(),
            problem,
        };
        let root = reader::parse(bytes).map_err(|fault| refuse("", Problem::Unreadable(fault)))?;
        let Value::Object(members) = &root else {
            return Err(refuse("", Problem::Type("an object")));
        };
        if let Some((key, _)) = members
            .iter()
            .find(|(key, _)| key != "kind" && key != "targets")
        {
            return Err(refuse(&format!("{key:?}"), Problem::Unknown));
        }
        let member = |key| members.iter().find(|(name, _)| name == key).map(|(_, v)| v);
        let kind = match member("kind") {
            None => return Err(refuse("kind", Problem::Missing)),
            Some(Value::Text(kind)) if kind.is_empty() => {
                return Err(refuse("kind", Problem::Empty));
            }
            Some(Value::Text(kind)) if kind != workload_kind => {
                return Err(refuse("kind", Problem::Kind));
            }
            Some(Value::Text(kind)) => kind.clone(),
            Some(_) => return Err(refuse("kind", Problem::Type("a string"))),
        };
        let rows = match member("targets") {
            None => return Err(refuse("targets", Problem::Missing)),
            Some(Value::Array(rows)) => rows,
            Some(_) => return Err(refuse("targets", Problem::Type("an array"))),
        };
        let mut ids = Vec::new();
        let mut seen = HashSet::new();
        for (at, row) in rows.iter().enumerate() {
            let path = format!("targets[{at}].id");
            let Value::Object(fields) = row else {
                return Err(refuse(
                    &format!("targets[{at}]"),
                    Problem::Type("an object"),
                ));
            };
            if fields.iter().any(|(name, _)| name == "target") {
                return Err(refuse(&format!("targets[{at}].target"), Problem::Retired));
            }
            let id = match fields.iter().find(|(name, _)| name == "id") {
                None => return Err(refuse(&path, Problem::Missing)),
                Some((_, Value::Text(id))) => id,
                Some(_) => return Err(refuse(&path, Problem::Type("a string"))),
            };
            let name = id
                .strip_prefix(kind.as_str())
                .and_then(|rest| rest.strip_prefix('.'));
            if !name.is_some_and(|name| SAMPLES.contains(&name) || RAW.contains(&name)) {
                return Err(refuse(&path, Problem::Target));
            }
            if !seen.insert(id.as_str()) {
                return Err(refuse(&path, Problem::Repeated));
            }
            ids.push(id.clone());
        }
        Ok(Targets { kind, ids })
    }
}

#[cfg(test)]
#[path = "targets_tests.rs"]
mod tests;
