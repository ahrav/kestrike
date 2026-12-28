//! `Record::read` validates the `cell-record` against the composed file and retains the journal, build, and attach-shape values for comparison.

use super::third::Composed;
use crate::measure::reader::{self, Value};
use crate::measure::sha256;

pub(super) const OPEN: &str = "open";
pub(super) const APART: &str = "apart";
const FORM: u64 = 1;
const RUN: [&str; 4] = ["run", "seed", "kind", "workload_sha256"];
const PAIRED: [&str; 5] = [
    "commit",
    "executable_sha256",
    "shape",
    "shape_selected",
    "shape_run",
];

/// `paired` holds the values of [`PAIRED`] in that order.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Record {
    pub(super) journal: String,
    paired: Vec<Value>,
}

impl Record {
    pub(super) fn read(bytes: &[u8], third: &Composed) -> Result<Record, String> {
        let record = reader::parse(bytes).map_err(|fault| format!("the record: {fault}"))?;
        let Value::Object(members) = &record else {
            return Err("the record is no JSON object".to_owned());
        };
        let field = |key: &str| {
            let found = members.iter().find(|(name, _)| name == key);
            found.map(|(_, value)| value)
        };
        let other =
            |key: &str| format!("the record: the member {key} is missing or of another form");
        let texted = |key: &str| match field(key) {
            Some(Value::Text(text)) => Ok(text.as_str()),
            _ => Err(other(key)),
        };
        if !matches!(field("form"), Some(Value::Integer(FORM))) {
            return Err(format!("the record states another form than {FORM}"));
        }
        let run = &third.run;
        let seed = matches!(field("seed"), Some(Value::Integer(seed)) if *seed == run.seed);
        let stated = [
            texted("run")? == run.run,
            seed,
            texted("kind")? == run.kind,
            texted("workload_sha256")? == run.workload_sha256,
        ];
        if let Some(at) = stated.iter().position(|same| !same) {
            return Err(format!(
                "the record states another {} than the composed file's run line",
                RUN[at]
            ));
        }
        if texted("samples_sha256")? != third.sealed.samples_sha256 {
            let digest = "the record states another samples_sha256 than the samples file's digest";
            return Err(digest.to_owned());
        }
        match field("cut") {
            Some(Value::Null) => {}
            Some(Value::Text(cut)) => return Err(format!("the record states the cut {cut:?}")),
            _ => return Err(other("cut")),
        }
        match field("exit") {
            Some(Value::Integer(0)) => {}
            Some(Value::Integer(exit)) => return Err(format!("the record reads exit {exit}")),
            _ => return Err(other("exit")),
        }
        let closed = match field("phases") {
            Some(Value::Array(phases)) => phases.iter().map(|phase| match phase {
                Value::Text(word) => Some(word.as_str()),
                _ => None,
            }),
            _ => return Err(other("phases")),
        };
        let closed = closed.collect::<Option<Vec<&str>>>();
        let closed = closed.ok_or_else(|| other("phases"))?;
        let sampled = third.phases.iter().map(|phase| phase.name.word());
        if !closed.into_iter().eq(sampled) {
            let phases = "the record's phases are other phases than the composed file's";
            return Err(phases.to_owned());
        }
        let journal = match field("journal") {
            Some(Value::Text(word)) => word.clone(),
            Some(_) => return Err(other("journal")),
            None => {
                let older = "the record states no journal: it is of a writer older than the member, and the samples of a writer older than the outcome mismatched can hold error for a completed read of other bytes";
                return Err(older.to_owned());
            }
        };
        if !matches!(field("publications"), Some(Value::Text(word)) if word == APART) {
            let repeated = "the record states no publications apart: it is of a run whose fill behind a miss could repeat the version of the object that an invalidation ended, so a hit behind them is held to neither object";
            return Err(repeated.to_owned());
        }
        if !sha256::is_hex(texted("executable_sha256")?) {
            return Err(other("executable_sha256"));
        }
        texted("commit")?;
        let shaped = [
            matches!(field("shape"), Some(Value::Null | Value::Object(_))),
            matches!(field("shape_selected"), Some(Value::Null | Value::Bool(_))),
            matches!(field("shape_run"), Some(Value::Null | Value::Object(_))),
        ];
        if let Some(at) = shaped.iter().position(|typed| !typed) {
            return Err(other(PAIRED[2 + at]));
        }
        let paired = PAIRED.iter().map(|key| field(key).cloned());
        let paired = paired.collect::<Option<Vec<Value>>>();
        let unstated = || {
            let at = PAIRED.iter().position(|key| field(key).is_none());
            other(at.map_or("", |at| PAIRED[at]))
        };
        Ok(Record {
            journal,
            paired: paired.ok_or_else(unstated)?,
        })
    }

    pub(super) fn apart(&self, other: &Record) -> Option<&'static str> {
        let pairs = self.paired.iter().zip(&other.paired);
        let at = pairs.zip(PAIRED).find(|((own, beside), _)| own != beside);
        let member = at.map(|(_, member)| member);
        member.or((self.journal != other.journal).then_some("journal"))
    }

    pub(super) fn unshaped(&self) -> Option<&'static str> {
        let shapes = self.paired.iter().zip(PAIRED).skip(2);
        let unstated = shapes.into_iter().find(|(value, _)| **value == Value::Null);
        unstated.map(|(_, member)| member)
    }
}

#[cfg(test)]
#[path = "record_tests.rs"]
pub(super) mod tests;
