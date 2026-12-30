//! This module binds a run's samples file to its client receipt and the qualification's plan.
//!
//! [`bound_samples`] reads the samples file once and takes the digest, the count of lines, the header
//! and the samples from those bytes. It returns a [`Refusal`] at the first failed check, in this order:
//! the matching cell case and its single printed `hit-gate` line, the read of the file, the file's
//! SHA-256 against the printed digest, the printed count and the count of lines against the protocol's
//! request count, the header's parse, the lookup of the run's workload in `qualification.workloads`,
//! the header's keys, its fields, the comparison of its workload, records and weights with the run's
//! workload, the declared rate, request count and seed, then for each sample its shape, its intended
//! send on the fixed-interval schedule and its record as the seeded draw. [`bound_samples`] rejects a
//! sample line of malformed JSON ahead of every other check of a sample, whichever line holds it.
//!
//! Admission code shares the decoded-value readers in this module.

use std::borrow::Cow;
use std::path::Path;

pub(crate) use super::cell::member;
use super::cell::{self, whole};
use super::parse::Decode;
use super::statistics::{fault, room, shown};
use super::{
    ADMITTED, ATTEMPTED, DIGEST, END, Form, HEADER_KEYS, INTENDED, RECORD, Refusal, SAMPLES,
    SOURCE, STRATUM, Sample, Stratum, draw, parse, read_file,
};
use crate::json::{Integer, Object, Value};
use crate::python;
use crate::text::{Text, text};

/// `Bound` is the samples file that [`bound_samples`] bound: the decoded header, whose keys are those
/// of [`HEADER_KEYS`], the samples in the file's order, the digest the cell printed, which the file's
/// SHA-256 equals, the SHA-256 of the bytes after the header line as `lines`, and the header's `slots`
/// and `source`.
#[derive(Debug)]
pub struct Bound {
    header: Object,
    samples: Vec<Sample>,
    digest: Text,
    lines: String,
    slots: u64,
    source: u64,
}

impl Bound {
    pub fn header(&self) -> &Object {
        &self.header
    }

    pub fn samples(&self) -> &[Sample] {
        &self.samples
    }

    pub fn digest(&self) -> &Text {
        &self.digest
    }

    pub fn lines(&self) -> &str {
        &self.lines
    }

    pub fn slots(&self) -> u64 {
        self.slots
    }

    pub fn source(&self) -> u64 {
        self.source
    }

    pub(super) fn into_parts(self) -> (Object, Vec<Sample>, Text, String) {
        (self.header, self.samples, self.digest, self.lines)
    }
}

pub(crate) fn got<'a>(object: &'a Object, key: &str) -> &'a Value {
    object.get(key).unwrap_or(&Value::Null)
}

pub(crate) fn object<'a>(value: &'a Value, path: &str) -> Result<&'a Object, Refusal> {
    match value {
        Value::Object(object) => Ok(object),
        other => Err(fault(format!("{path} is no object: {}", shown(other)))),
    }
}

pub(crate) fn under<'a>(value: &'a Value, path: &str) -> Result<Option<&'a Object>, Refusal> {
    if python::truthy(value) {
        object(value, path).map(Some)
    } else {
        Ok(None)
    }
}

pub(crate) fn within<'a>(object: Option<&'a Object>, key: &str) -> &'a Value {
    object.map_or(&Value::Null, |object| got(object, key))
}

pub(crate) fn read_named(path: &Value, what: &str) -> Result<Vec<u8>, Refusal> {
    let unreadable = |reason: &str| {
        Refusal::refused(text!(
            what,
            " ",
            python::repr(path),
            " is unreadable: ",
            reason
        ))
    };
    let Value::String(name) = path else {
        return Err(unreadable("the path is no text"));
    };
    let Some(name) = name.to_os() else {
        return Err(unreadable("the path holds a surrogate that names no file"));
    };
    read_file(Path::new(&name), Form::Text, &Text::from(what), None)
}

/// `bound_samples` binds the samples file of `run` to `section`, the client's receipt section, under
/// the qualification `q` and the workload seed `seed`. The file is the one `run.samples` names or,
/// where that value is absent or falsy, the `KESTRIKE_HIT_SAMPLES` input of the cell's case.
///
/// # Errors
///
/// `bound_samples` returns the first error in the module's check order. A failed check of the file
/// against the receipt, the protocol or the plan returns [`super::Kind::Refused`], and so does a
/// header `rate` that is missing or no whole number. The read of the file returns the errors of
/// [`read_file`] and each parse the errors of [`parse`], faults among them.
/// `bound_samples` returns [`Refusal::fault`] for input errors such as
/// `qualification.workloads` that is no object, a run's workload that lacks `records` or `weights`,
/// the protocol's `requests` or the qualification's `offered_rate` that is no integer, and a printed
/// count of more digits than [`crate::json::MAX_INTEGER_DIGITS`]. The checks of a sample take the
/// records' length, divide by the header's rate and convert the weights, each when a sample first
/// reaches it. Records with no length, a header rate of 0, and weights that are no list of integers
/// from 0 to 2⁶⁴ − 1 or that sum to 0 are faults then, and weights whose reservation fails are a
/// [`Refusal::unfit`] then, so a file of no
/// sample returns none of them. Where every sample line parses, a failed reservation for the samples
/// is a [`Refusal::unfit`] ahead of each check of a sample. `bound_samples` decodes the printed
/// count before checking that `qualification.protocol.requests` is an integer, so a count that
/// fails to decode is the fault where both fail.
pub fn bound_samples(
    section: &Object,
    run: &Object,
    q: &Object,
    seed: u64,
) -> Result<Bound, Refusal> {
    bound_samples_using(section, run, q, seed, parse)
}

pub(super) fn bound_samples_using(
    section: &Object,
    run: &Object,
    q: &Object,
    seed: u64,
    decode: Decode,
) -> Result<Bound, Refusal> {
    let entry = cell_case(section, q)?
        .ok_or_else(|| Refusal::refused(Text::from("the client receipt ran no hit-gate cell")))?;
    let line = printed_line(entry)?;
    let [count, _, digest] = match &*line {
        Value::String(line) => SAMPLES.fullmatch(line),
        _ => None,
    }
    .ok_or_else(|| {
        Refusal::refused(text!(
            "the cell's hit-gate line ",
            python::repr(&line),
            " is not `samples N hits N sha256 DIGEST`"
        ))
    })?;
    let path = samples_path(run, entry)?;
    let data = read_named(path, "samples file")?;
    if Text::from(python::hexdigest(&data)) != digest {
        return Err(Refusal::refused(text!(
            "samples file ",
            python::repr(path),
            " is not the one the cell printed"
        )));
    }
    let protocol = cell::section(q, "protocol", "qualification")?;
    let requests = member(protocol, "requests", "qualification.protocol")?;
    let printed = count
        .to_str()
        .map(python::decimal)
        .and_then(Result::ok)
        .ok_or_else(|| {
            fault(format!(
                "the printed count of {} digits is no integer",
                count.len()
            ))
        })?;
    let Value::Integer(requests) = requests else {
        return Err(fault(format!(
            "qualification.protocol.requests is no integer: {}",
            shown(requests)
        )));
    };
    let requests = requests.clone();
    let another_count = || {
        Refusal::refused(text!(
            "the samples file holds another count than the protocol's ",
            requests,
            " requests"
        ))
    };
    if printed != requests {
        return Err(another_count());
    }
    let feeds = data.iter().filter(|&&byte| byte == b'\n').count();
    let lines = feeds.checked_sub(1).map(Integer::from);
    if lines.as_ref() != Some(&requests) || !data.ends_with(b"\n") {
        return Err(another_count());
    }
    let end = data
        .iter()
        .position(|&byte| byte == b'\n')
        .expect("the count check holds the bytes to end in a line feed");
    let (head, body) = (&data[..end], &data[end + 1..]);
    let header = decode(head, &Text::from("the samples header"))?;
    let (name, spec) = workload(q, run)?;
    let (header, plan) = checked_header(header, name, spec, q, &requests, seed)?;
    let samples = checked_samples(body, feeds - 1, &plan, seed, decode)?;
    Ok(Bound {
        slots: plan.slots,
        source: plan.source,
        header,
        samples,
        digest,
        lines: python::hexdigest(body),
    })
}

pub(crate) fn listed<'a>(value: Option<&'a Value>, path: &str) -> Result<&'a [Value], Refusal> {
    match value {
        None => Ok(&[]),
        Some(Value::Array(items)) => Ok(items),
        Some(Value::String(text)) if text.is_empty() => Ok(&[]),
        Some(Value::Object(object)) if object.is_empty() => Ok(&[]),
        Some(Value::String(_) | Value::Object(_)) => {
            Err(fault(format!("{path}[0] is no object: str")))
        }
        Some(other) => Err(fault(format!(
            "{path} cannot be iterated: {}",
            shown(other)
        ))),
    }
}

pub(crate) fn item<'a>(value: &'a Value, path: &str, at: usize) -> Result<&'a Object, Refusal> {
    object(value, &format!("{path}[{at}]"))
}

fn cell_case<'a>(section: &'a Object, q: &Object) -> Result<Option<&'a Object>, Refusal> {
    const CASES: &str = "the client section's cases";
    for (at, case) in listed(section.get("cases"), CASES)?.iter().enumerate() {
        let case = item(case, CASES, at)?;
        if python::equal(got(case, "id"), member(q, "cell", "qualification")?) {
            return Ok(Some(case));
        }
    }
    Ok(None)
}

fn printed_line(entry: &Object) -> Result<Cow<'_, Value>, Refusal> {
    const OBSERVED: &str = "the cell case's observed";
    let name = Value::String(Text::from("hit-gate"));
    let mut first = None;
    let mut count = 0_usize;
    for (at, observed) in listed(entry.get("observed"), OBSERVED)?.iter().enumerate() {
        let observed = item(observed, OBSERVED, at)?;
        if python::equal(got(observed, "name"), &name) {
            first = first.or(Some(observed));
            count += 1;
        }
    }
    match first {
        Some(observed) if count == 1 => Ok(observed
            .get("detail")
            .map_or_else(|| Cow::Owned(Value::String(Text::new())), Cow::Borrowed)),
        _ => Err(Refusal::refused(text!(
            "the cell printed ",
            count,
            " hit-gate sample lines"
        ))),
    }
}

fn samples_path<'a>(run: &'a Object, entry: &'a Object) -> Result<&'a Value, Refusal> {
    let given = got(run, "samples");
    if python::truthy(given) {
        return Ok(given);
    }
    let inputs = under(got(entry, "inputs"), "the cell case's inputs")?;
    Ok(within(inputs, "KESTRIKE_HIT_SAMPLES"))
}

fn counted(object: &Object, key: &str, path: &str) -> Result<Integer, Refusal> {
    match member(object, key, path)? {
        Value::Integer(number) => Ok(number.clone()),
        other => Err(fault(format!(
            "{path}.{key} is no integer: {}",
            shown(other)
        ))),
    }
}

fn workload<'a, 'r>(q: &'a Object, run: &'r Object) -> Result<(&'r Value, &'a Value), Refusal> {
    let workloads = member(q, "workloads", "qualification")?;
    let name = member(run, "workload", "run")?;
    let workloads = object(workloads, "qualification.workloads")?;
    match name {
        Value::String(text) => workloads
            .get_text(text)
            .map(|spec| (name, spec))
            .ok_or_else(|| {
                fault("qualification.workloads holds no workload of the run's name".to_owned())
            }),
        other => Err(fault(format!("run.workload is no text: {}", shown(other)))),
    }
}

struct Plan<'a> {
    rate: u64,
    slots: u64,
    source: u64,
    records: &'a Value,
    weights: &'a Value,
}

fn sorted_keys() -> String {
    let mut keys = HEADER_KEYS;
    keys.sort_unstable();
    python::repr(&Value::Array(
        keys.iter()
            .map(|key| Value::String(Text::from(*key)))
            .collect(),
    ))
}

fn malformed() -> Refusal {
    Refusal::refused(Text::from("a samples header field is malformed"))
}

fn checked_header<'a>(
    header: Value,
    name: &Value,
    spec: &'a Value,
    q: &Object,
    requests: &Integer,
    seed: u64,
) -> Result<(Object, Plan<'a>), Refusal> {
    let header = match header {
        Value::Object(header)
            if header.len() == HEADER_KEYS.len()
                && header
                    .iter()
                    .all(|(key, _)| HEADER_KEYS.iter().any(|name| *key == *name)) =>
        {
            header
        }
        _ => {
            return Err(Refusal::refused(text!(
                "the samples header keys are not ",
                sorted_keys()
            )));
        }
    };
    let previous = got(&header, "previous");
    let count = |key: &str| whole(got(&header, key));
    let (Some(rate), Some(_), Some(_), Some(slots), Some(source), Some(_)) = (
        count("rate"),
        count("requests"),
        count("seed"),
        count("slots"),
        count("source"),
        count("started_unix_ms"),
    ) else {
        return Err(malformed());
    };
    if !(python::equal(previous, &Value::String(Text::from("none")))
        || DIGEST.fullmatch(&python::str_of(previous)))
    {
        return Err(malformed());
    }
    let spec = object(spec, "the run's workload")?;
    let records = member(spec, "records", "the run's workload")?;
    let weights = member(spec, "weights", "the run's workload")?;
    if !(python::same(got(&header, "workload"), name)
        && python::same(got(&header, "records"), records)
        && python::same(got(&header, "weights"), weights))
    {
        return Err(Refusal::refused(text!(
            "the samples ran another workload than ",
            python::str_of(name)
        )));
    }
    let offered = counted(q, "offered_rate", "qualification")?;
    let declared = [
        ("rate", offered),
        ("requests", requests.clone()),
        ("seed", Integer::from(seed)),
    ];
    if !declared
        .into_iter()
        .all(|(key, value)| python::equal(got(&header, key), &Value::Integer(value)))
    {
        return Err(Refusal::refused(Text::from(
            "the samples ran another rate, request count or seed than the protocol declares",
        )));
    }
    Ok((
        header,
        Plan {
            rate,
            slots,
            source,
            records,
            weights,
        },
    ))
}

fn typed(
    value: &Value,
    records: &Value,
    length: &mut Option<usize>,
) -> Result<Option<Sample>, Refusal> {
    let Value::Array(fields) = value else {
        return Ok(None);
    };
    if fields.len() != 7 {
        return Ok(None);
    }
    let [
        Some(intended),
        Some(attempted),
        Some(admitted),
        Some(end),
        Some(source),
    ] = [INTENDED, ATTEMPTED, ADMITTED, END, SOURCE].map(|at| whole(&fields[at]))
    else {
        return Ok(None);
    };
    let length = match *length {
        Some(length) => length,
        None => *length.insert(python::len(records).ok_or_else(|| {
            fault(format!(
                "the run's workload's records have no length: {}",
                shown(records)
            ))
        })?),
    };
    let record = match whole(&fields[RECORD]) {
        Some(record) if u128::from(record) < length as u128 => record,
        _ => return Ok(None),
    };
    let stratum = match &fields[STRATUM] {
        Value::String(name) => name.to_str().and_then(Stratum::named),
        _ => None,
    };
    Ok(stratum.and_then(|stratum| {
        Sample::new(intended, attempted, admitted, end, record, stratum, source)
    }))
}

fn weight_list(weights: &Value) -> Result<Vec<u64>, Refusal> {
    let Value::Array(items) = weights else {
        return Err(fault(format!(
            "the run's workload's weights are no list: {}",
            shown(weights)
        )));
    };
    let mut list = Vec::new();
    room(&mut list, items.len())?;
    for (at, weight) in items.iter().enumerate() {
        list.push(whole(weight).ok_or_else(|| {
            fault(format!(
                "the run's workload's weight {at} is no integer from 0 to {}: {}",
                u64::MAX,
                shown(weight)
            ))
        })?);
    }
    Ok(list)
}

/// `checked_samples` parses each line of `body` once and returns immediately on malformed JSON.
/// `checked_samples` retains the first error from sample reservation or validation while it parses
/// the remaining lines, and returns that error if every line parses. It releases the samples and the
/// converted weights in the statement that retains a validation error.
fn checked_samples(
    body: &[u8],
    count: usize,
    plan: &Plan<'_>,
    seed: u64,
    decode: Decode,
) -> Result<Vec<Sample>, Refusal> {
    let what = Text::from("a sample");
    let mut samples = Vec::new();
    let mut held = room(&mut samples, count).err();
    let mut weights = None;
    let mut length = None;
    let mut checked = |i: usize,
                       value: &Value,
                       first: Option<u64>,
                       weights: &mut Option<Vec<u64>>| {
        let shape = || {
            Refusal::refused(text!(
                "sample ",
                i,
                " is not [intended_us, attempted_us, admitted_us, end_us, record, stratum, source]"
            ))
        };
        let sample = typed(value, plan.records, &mut length)?.ok_or_else(shape)?;
        let first = first.unwrap_or(sample.intended());
        if plan.rate == 0 {
            return Err(fault(
                "the samples header's rate is 0, by which the schedule divides".to_owned(),
            ));
        }
        let interval = (i as u128) * 1_000_000 / u128::from(plan.rate);
        if sample.intended().checked_sub(first).map(u128::from) != Some(interval) {
            return Err(Refusal::refused(text!(
                "sample ",
                i,
                "'s intended send is off the fixed-interval schedule"
            )));
        }
        let list = match weights {
            Some(list) => &*list,
            None => weights.insert(weight_list(plan.weights)?),
        };
        let drawn = draw(seed, i as u64, list)
            .ok_or_else(|| fault("the run's workload's weights sum to 0".to_owned()))?;
        if u64::try_from(drawn).ok() != Some(sample.record()) {
            return Err(Refusal::refused(text!(
                "sample ",
                i,
                "'s record is not the seeded draw"
            )));
        }
        Ok(sample)
    };
    let lines = body
        .split_inclusive(|&byte| byte == b'\n')
        .map(|line| line.strip_suffix(b"\n").unwrap_or(line));
    for (i, line) in lines.enumerate() {
        let value = decode(line, &what)?;
        if held.is_none() {
            let first = samples.first().map(Sample::intended);
            match checked(i, &value, first, &mut weights) {
                Ok(sample) => samples.push(sample),
                Err(refusal) => (held, samples, weights) = (Some(refusal), Vec::new(), None),
            }
        }
    }
    held.map_or(Ok(samples), Err)
}

#[cfg(test)]
#[path = "binding_tests.rs"]
mod tests;
