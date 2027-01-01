use std::collections::BTreeMap;

use super::floors::floor_kind;
use super::level::wilson;
use super::values::digest;
use super::vocabulary::{EDGE_FLOOR, H, QUANTILE_FLOOR, TAIL};
use crate::decimal::Decimal;
use crate::hit_gate::{
    ADMITTED, ATTEMPTED, END, HEADER_KEYS, INTENDED, MAX_REQUESTS, QUANTILES, RECORD, Refusal,
    SOURCE, STRATA, STRATUM, Sample, Stratum, integer, latency_us, microseconds, ms, parse,
    quantile,
};
use crate::json::{Integer, Object, Value};
use crate::python;
use crate::text::{Text, text, try_text};

const NO_THRESHOLD: &str = "the policy declares no edge threshold for this quantile";

/// `summarize` returns the floor-rule summary of `values`, latencies in whole microseconds: `requests`,
/// the count, then one entry for each name of [`QUANTILES`] in order. A `quantile` entry requires
/// `values` in ascending order.
///
/// An entry holds `kind`, the word of [`floor_kind`]. A `quantile` entry adds `value_us`, the nearest
/// rank of [`quantile`]. An `edge` entry with a threshold in `limits`, exact microseconds by quantile
/// name, adds `threshold_ms`, `exceedances`, the count of values at or above the threshold, `rate`, that
/// count over the count of values, and `low` and `high`, the edges of [`wilson`] at `z`. An `edge`
/// entry without a threshold adds `reason`.
///
/// # Panics
///
/// In a build with debug assertions, [`quantile`] panics on `values` out of ascending order, so
/// `summarize` does where an entry is of the `quantile` kind.
///
/// # Errors
///
/// `summarize` propagates a fault of [`wilson`], and returns a fault where [`ms`] gives no `f64` for an
/// edge threshold.
pub fn summarize(
    values: &[u64],
    z: f64,
    limits: Option<&BTreeMap<Text, Decimal>>,
) -> Result<Object, Refusal> {
    let n = values.len();
    let mut out = Object::new();
    out.insert("requests", count(n));
    for (name, q) in QUANTILES {
        let kind = floor_kind(n as u64, q);
        let mut entry = Object::new();
        entry.insert("kind", word(kind));
        let limit = limits.and_then(|limits| limits.get(&Text::from(name)));
        if kind == QUANTILE_FLOOR.0 {
            let value = quantile(values, q).expect("a quantile floor holds at least one value");
            entry.insert("value_us", Value::Integer(Integer::from(value)));
        } else if kind == EDGE_FLOOR.0 {
            match limit {
                Some(limit) => edge(&mut entry, values, limit, z, name)?,
                None => entry.insert("reason", word(NO_THRESHOLD)),
            }
        }
        out.insert(name, Value::Object(entry));
    }
    Ok(out)
}

fn edge(
    entry: &mut Object,
    values: &[u64],
    limit: &Decimal,
    z: f64,
    name: &str,
) -> Result<(), Refusal> {
    let n = values.len();
    let k = values
        .iter()
        .filter(|&&value| exact_us(value) >= *limit)
        .count();
    let (low, high) = wilson(k as u64, n as u64, z)?;
    let threshold = ms(limit).ok_or_else(|| {
        Refusal::fault(text!(
            "the edge threshold of ",
            name,
            " has no double in milliseconds"
        ))
    })?;
    entry.insert("threshold_ms", Value::Float(threshold));
    entry.insert("exceedances", count(k));
    entry.insert("rate", Value::Float(k as f64 / n as f64));
    entry.insert("low", Value::Float(low));
    entry.insert("high", Value::Float(high));
    Ok(())
}

/// `parse_samples` decodes `data`, the bytes of a hit-gate samples file of `workload`, into its header
/// and its samples. `qualification` is the manifest's qualification.
///
/// `parse_samples` counts the line feeds of `data` before it decodes a line.
///
/// # Errors
///
/// `parse_samples` returns [`Refusal::refused`] if `data` lacks a final line feed, holds more than
/// [`MAX_REQUESTS`] lines beside the header or another count than a non-null `protocol.requests`, or
/// if the header or a sample violates the hit gate's samples format. It returns a fault if
/// `qualification` lacks `protocol.requests` or the workload `workload`, if that workload lacks
/// `records` or `weights`, if a sample check requires the length of `records` and `records` has
/// none, or if the samples do not fit in memory.
pub fn parse_samples(
    data: &[u8],
    workload: &Text,
    qualification: &Value,
) -> Result<(Object, Vec<Sample>), Refusal> {
    let requests = protocol_requests(qualification)?;
    let feeds = data.iter().filter(|&&byte| byte == b'\n').count();
    let beside = feeds.saturating_sub(1);
    if !data.ends_with(b"\n")
        || beside as u64 > MAX_REQUESTS
        || !(*requests == Value::Null || python::same(requests, &count(beside)))
    {
        return Err(Refusal::refused(text!(
            "the samples file holds another line count than a header and the protocol's ",
            python::str_of(requests),
            " requests, at most ",
            MAX_REQUESTS.to_string()
        )));
    }
    let end = data
        .iter()
        .position(|&byte| byte == b'\n')
        .expect("the bytes end in a line feed");
    let header = parse(&data[..end], &Text::from("the samples header"))?;
    let spec = workload_spec(qualification, workload)?;
    let (header, records) = checked_header(header, workload, spec)?;
    let samples = checked_samples(&data[end + 1..], beside, records, workload)?;
    Ok((header, samples))
}

fn protocol_requests(qualification: &Value) -> Result<&Value, Refusal> {
    object_of(qualification)
        .and_then(|q| object_of(q.get("protocol")?))
        .and_then(|protocol| protocol.get("requests"))
        .ok_or_else(|| Refusal::fault(Text::from("the qualification holds no protocol.requests")))
}

fn workload_spec<'a>(qualification: &'a Value, workload: &Text) -> Result<&'a Value, Refusal> {
    object_of(qualification)
        .and_then(|q| object_of(q.get("workloads")?))
        .and_then(|workloads| workloads.get_text(workload))
        .ok_or_else(|| Refusal::fault(text!("the qualification holds no workload ", workload)))
}

fn member<'a>(spec: &'a Value, key: &str, workload: &Text) -> Result<&'a Value, Refusal> {
    object_of(spec)
        .and_then(|spec| spec.get(key))
        .ok_or_else(|| {
            Refusal::fault(text!(
                "the qualification's workload ",
                workload,
                " holds no ",
                key
            ))
        })
}

fn object_of(value: &Value) -> Option<&Object> {
    match value {
        Value::Object(object) => Some(object),
        _ => None,
    }
}

fn checked_header<'a>(
    header: Value,
    workload: &Text,
    spec: &'a Value,
) -> Result<(Object, &'a Value), Refusal> {
    let refused = || {
        Refusal::refused(text!(
            "the samples header is not the hit gate's header of workload ",
            workload
        ))
    };
    let header = match header {
        Value::Object(header)
            if header.len() == HEADER_KEYS.len()
                && header
                    .iter()
                    .all(|(key, _)| HEADER_KEYS.iter().any(|name| *key == *name)) =>
        {
            header
        }
        _ => return Err(refused()),
    };
    let field = |key: &str| {
        header
            .get(key)
            .expect("the header holds every key of HEADER_KEYS")
    };
    let counts = [
        "rate",
        "requests",
        "seed",
        "slots",
        "source",
        "started_unix_ms",
    ];
    if !counts
        .into_iter()
        .all(|key| integer(field(key), None, None))
    {
        return Err(refused());
    }
    let previous = field("previous");
    if !(python::equal(previous, &word("none")) || digest(previous)) {
        return Err(refused());
    }
    let records = member(spec, "records", workload)?;
    let weights = member(spec, "weights", workload)?;
    if !(python::same(field("workload"), &Value::String(workload.clone()))
        && python::same(field("records"), records)
        && python::same(field("weights"), weights))
    {
        return Err(refused());
    }
    Ok((header, records))
}

fn checked_samples(
    body: &[u8],
    count: usize,
    records: &Value,
    workload: &Text,
) -> Result<Vec<Sample>, Refusal> {
    let what = Text::from("a sample");
    let mut samples = Vec::new();
    let unreserved = reserve(&mut samples, count, "the samples of the file").err();
    let length = python::len(records);
    // The first sample-validation failure, then a refused reservation, takes effect only if every line
    // parses, so a later line that is no JSON refuses the file with the parse's sentence.
    let mut failed = None;
    for line in body.split_inclusive(|&byte| byte == b'\n') {
        let value = parse(line.strip_suffix(b"\n").unwrap_or(line), &what)?;
        if failed.is_some() {
            continue;
        }
        match typed(&value, records, length, workload) {
            Ok(Some(sample)) if unreserved.is_none() => samples.push(sample),
            Ok(Some(_)) => {}
            Ok(None) => {
                failed = Some(Refusal::refused(Text::from(
                    "a sample is not [intended_us, attempted_us, admitted_us, end_us, record, stratum, source]",
                )));
            }
            Err(fault) => failed = Some(fault),
        }
    }
    failed.or(unreserved).map_or(Ok(samples), Err)
}

fn typed(
    value: &Value,
    records: &Value,
    length: Option<usize>,
    workload: &Text,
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
    let length = length.ok_or_else(|| {
        Refusal::fault(text!(
            "the qualification's workload ",
            workload,
            " holds records that have no length: ",
            shown(records)
        ))
    })?;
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

/// Under [`H`] and [`TAIL`], `per_request` returns a summary of one samples file and its reasons, from
/// one [`parse_samples`] of `data`. A sample's latency is [`latency_us`], and a sample is routed where
/// its source is the header's `source`.
///
/// H's summary holds `strata` and `residual`, the counts of routed and of other samples by stratum;
/// `hits`, [`summarize`] of the routed hits; and `sizes`, [`summarize`] of the routed hits of each
/// record size, keyed by [`python::str_of`] of the first member of the header's record, in ascending
/// order of those keys. Its edge limit for each name of the policy's `h.edge` is the [`microseconds`]
/// of the workload member that the name maps to, or none for null. The tail's summary holds `strata`,
/// the count of all samples by stratum, `routed` and `residual`, and `tails`, [`summarize`] of each
/// stratum's latencies against the [`microseconds`] of each value of the policy's
/// `request_tail_edge_ms` that is not null. Each reader field's reasons hold one sentence where its
/// count of errors, routed for H and of all samples for the tail, is not 0.
///
/// # Errors
///
/// `per_request` propagates the refusals and faults of [`parse_samples`] and [`summarize`]. It returns
/// a fault if a routed hit's record holds no size, if the policy holds no `h.edge` object or no
/// `request_tail_edge_ms` object, if an edge limit names no member of the workload, if the member an
/// edge names or a `request_tail_edge_ms` value other than null is not a finite number, or if latency
/// allocation fails. A record holds a size where it is a nonempty list, whose first member is the
/// size.
pub fn per_request(
    data: &[u8],
    workload: &Text,
    policy: &Value,
    qualification: &Value,
    z: f64,
) -> Result<BTreeMap<&'static str, (Object, Vec<Text>)>, Refusal> {
    let (header, samples) = parse_samples(data, workload, qualification)?;
    let spec = workload_spec(qualification, workload)?;
    let field = |key: &str| {
        header
            .get(key)
            .expect("the header holds every key of HEADER_KEYS")
    };
    let source = whole(field("source")).expect("the header's source is an integer below 2^64");
    let records = field("records");
    let mut strata = [0_usize; STRATA.len()];
    for sample in &samples {
        strata[sample.stratum() as usize] += 1;
    }
    let mut buckets: [Vec<u64>; STRATA.len()] = Default::default();
    for (bucket, count) in buckets.iter_mut().zip(strata) {
        reserve(bucket, count, "the latencies of a stratum")?;
    }
    let mut routed = [0_usize; STRATA.len()];
    let mut residual = [0_usize; STRATA.len()];
    // `sizes` maps each size text to an index of `lists`, and `known` maps each record to the index of
    // its size, so `size` reads a record's size at the record's first routed hit.
    let mut sizes: BTreeMap<Text, usize> = BTreeMap::new();
    let mut lists: Vec<Vec<u64>> = Vec::new();
    let mut known: BTreeMap<u64, usize> = BTreeMap::new();
    for sample in samples {
        let (stratum, latency) = (sample.stratum(), latency_us(&sample));
        buckets[stratum as usize].push(latency);
        if sample.source() != source {
            residual[stratum as usize] += 1;
            continue;
        }
        routed[stratum as usize] += 1;
        if stratum == Stratum::Hit {
            let at = match known.get(&sample.record()) {
                Some(&at) => at,
                None => {
                    let next = sizes.len();
                    let at = *sizes
                        .entry(size(records, sample.record(), workload)?)
                        .or_insert(next);
                    if at == lists.len() {
                        lists.push(Vec::new());
                    }
                    known.insert(sample.record(), at);
                    at
                }
            };
            reserve(&mut lists[at], 1, "the hit latencies of a record size")?;
            lists[at].push(latency);
        }
    }
    for values in buckets.iter_mut().chain(lists.iter_mut()) {
        values.sort_unstable();
    }
    let edge = edge_limits(policy, spec, workload)?;
    let mut hits = Vec::new();
    reserve(
        &mut hits,
        routed[Stratum::Hit as usize],
        "the routed hit latencies",
    )?;
    hits.extend(lists.iter().flatten());
    hits.sort_unstable();
    let mut h = Object::new();
    h.insert("strata", by_stratum(routed));
    h.insert("residual", by_stratum(residual));
    h.insert("hits", Value::Object(summarize(&hits, z, Some(&edge))?));
    let mut by_size = Object::new();
    for (size, &at) in &sizes {
        by_size.insert(
            size.clone(),
            Value::Object(summarize(&lists[at], z, Some(&edge))?),
        );
    }
    h.insert("sizes", Value::Object(by_size));
    let limits = tail_limits(policy)?;
    let mut tail = Object::new();
    tail.insert("strata", by_stratum(strata));
    tail.insert("routed", by_stratum(routed));
    tail.insert("residual", by_stratum(residual));
    let mut tails = Object::new();
    for (name, values) in STRATA.into_iter().zip(&buckets) {
        tails.insert(name, Value::Object(summarize(values, z, Some(&limits))?));
    }
    tail.insert("tails", Value::Object(tails));
    let errors = Stratum::Error as usize;
    Ok(BTreeMap::from([
        (H, (h, reason(routed[errors]))),
        (TAIL, (tail, reason(strata[errors]))),
    ]))
}

fn size(records: &Value, record: u64, workload: &Text) -> Result<Text, Refusal> {
    let found = match records {
        Value::Array(records) => usize::try_from(record).ok().and_then(|at| records.get(at)),
        _ => None,
    };
    match found {
        Some(Value::Array(fields)) if !fields.is_empty() => Ok(python::str_of(&fields[0])),
        _ => Err(Refusal::fault(text!(
            "the samples header's record ",
            record.to_string(),
            " of workload ",
            workload,
            " holds no size"
        ))),
    }
}

fn edge_limits(
    policy: &Value,
    spec: &Value,
    workload: &Text,
) -> Result<BTreeMap<Text, Decimal>, Refusal> {
    let edge = object_of(policy)
        .and_then(|policy| object_of(policy.get("h")?))
        .and_then(|h| object_of(h.get("edge")?))
        .ok_or_else(|| Refusal::fault(Text::from("the policy holds no h.edge object")))?;
    let mut limits = BTreeMap::new();
    for (name, key) in edge.iter() {
        if *key == Value::Null {
            continue;
        }
        let value = match key {
            Value::String(key) => object_of(spec).and_then(|spec| spec.get_text(key)),
            _ => None,
        }
        .ok_or_else(|| {
            Refusal::fault(text!(
                "the qualification's workload ",
                workload,
                " holds no member ",
                python::repr(key)
            ))
        })?;
        let limit = microseconds(value).ok_or_else(|| {
            Refusal::fault(text!(
                "the qualification's workload ",
                workload,
                "'s ",
                python::str_of(key),
                " is no number of milliseconds: ",
                shown(value)
            ))
        })?;
        limits.insert(name.clone(), limit);
    }
    Ok(limits)
}

fn tail_limits(policy: &Value) -> Result<BTreeMap<Text, Decimal>, Refusal> {
    let declared = object_of(policy)
        .and_then(|policy| object_of(policy.get("request_tail_edge_ms")?))
        .ok_or_else(|| {
            Refusal::fault(Text::from(
                "the policy holds no request_tail_edge_ms object",
            ))
        })?;
    let mut limits = BTreeMap::new();
    for (name, value) in declared.iter() {
        if *value == Value::Null {
            continue;
        }
        let limit = microseconds(value).ok_or_else(|| {
            Refusal::fault(text!(
                "the policy's request_tail_edge_ms ",
                name,
                " is no number of milliseconds: ",
                shown(value)
            ))
        })?;
        limits.insert(name.clone(), limit);
    }
    Ok(limits)
}

fn by_stratum(counts: [usize; STRATA.len()]) -> Value {
    let mut out = Object::new();
    for (name, n) in STRATA.into_iter().zip(counts) {
        out.insert(name, count(n));
    }
    Value::Object(out)
}

fn reason(errors: usize) -> Vec<Text> {
    if errors == 0 {
        return Vec::new();
    }
    vec![text!(
        "the samples format records no timeout or deadline, so ",
        errors,
        " error outcomes cannot be censored at a deadline"
    )]
}

#[cfg(test)]
thread_local! {
    static GRANTS: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// `granted` holds outside tests, and in them while [`GRANTS`] holds `None` or a count above 0, which
/// it lowers by one.
fn granted() -> bool {
    #[cfg(test)]
    return GRANTS.with(|grants| match grants.get() {
        Some(0) => false,
        Some(left) => {
            grants.set(Some(left - 1));
            true
        }
        None => true,
    });
    #[cfg(not(test))]
    true
}

/// `reserve` reserves space in `values` for at least `count` more members. Where the allocator
/// refuses, it returns the fault `<what> do not fit in memory`, or [`Refusal::unfit`] where the
/// allocator refuses that sentence as well.
fn reserve<T>(values: &mut Vec<T>, count: usize, what: &str) -> Result<(), Refusal> {
    if granted() && values.try_reserve(count).is_ok() {
        Ok(())
    } else {
        Err(Refusal::unreserved(try_text!(
            what,
            " do not fit in memory"
        )))
    }
}

fn whole(value: &Value) -> Option<u64> {
    match value {
        Value::Integer(number) => number.to_string().parse().ok(),
        _ => None,
    }
}

fn exact_us(value: u64) -> Decimal {
    Decimal::from_integer(&Integer::from(value))
}

fn count(n: usize) -> Value {
    Value::Integer(Integer::from(n))
}

fn word(text: &str) -> Value {
    Value::String(Text::from(text))
}

fn shown(value: &Value) -> String {
    match value {
        Value::String(_) | Value::Array(_) | Value::Object(_) => {
            python::type_name(value).to_owned()
        }
        scalar => python::repr(scalar),
    }
}

#[cfg(test)]
#[path = "samples_tests.rs"]
mod tests;
