//! [`read`] reads a samples file of the open-loop hit gate's client cell through the hit gate
//! judge's own items and holds it to the workload file.
//!
//! The file is one header object, with the ten members of [`HEADER_KEYS`], and one line
//! `[intended_us, attempted_us, admitted_us, end_us, record, stratum, source]` a GET, each ended
//! by a line feed and, behind the header, of at most [`LINE_MAX_BYTES`] bytes. [`read`] refuses
//! the file unless the header's `workload` is
//! `request-weighted`; its `records` are the workload file's body and metadata sizes, class by
//! class, and its `weights` the workload file's; its `rate` is `requests_per_second`; its
//! `requests` is `rate * steady_s`; its `seed` is one of the workload's; the file holds one line
//! a request; line `i` is intended `floor(i * 1,000,000 / rate)` microseconds behind line 0; and
//! line `i`'s record is the judge's seeded draw for `i`.
//!
//! A line holds no count of compared bytes: the cell gives a GET the stratum `hit` only behind
//! its own comparison of every returned byte with the record it generates.

use super::run::{Request, Run, Stage};
use crate::hit_gate::{self, HEADER_KEYS, NOMINAL, Sample, Stratum};
use crate::json::Value;
use crate::measure::samples::{LINE_MAX_BYTES, Outcome};
use crate::measure::workload::Workload;
use crate::text::Text;

fn whole(value: &Value) -> Option<u64> {
    match value {
        Value::Integer(integer) => integer.to_string().parse().ok(),
        _ => None,
    }
}

fn wholes(value: &Value) -> Option<Vec<u64>> {
    match value {
        Value::Array(items) => items.iter().map(whole).collect(),
        _ => None,
    }
}

/// A sample line whose record is one of `records` records, or `None` for a value outside the
/// line's form or with its four times out of order.
fn sample(value: &Value, records: usize) -> Option<Sample> {
    let Value::Array(fields) = value else {
        return None;
    };
    let [intended, attempted, admitted, end, record, stratum, source] = &fields[..] else {
        return None;
    };
    let stratum = match stratum {
        Value::String(name) => Stratum::named(name.to_str()?)?,
        _ => return None,
    };
    Sample::new(
        whole(intended)?,
        whole(attempted)?,
        whole(admitted)?,
        whole(end)?,
        whole(record).filter(|record| *record < records as u64)?,
        stratum,
        whole(source)?,
    )
}

/// # Errors
///
/// The first point in which the file differs from the module's text, a line's point with the
/// line's index, counted from 0 behind the header.
pub(super) fn read(
    bytes: &[u8],
    workload: &Workload,
    members: &[(String, u64)],
) -> Result<Run, String> {
    let refused = |refusal: hit_gate::Refusal| refusal.to_string();
    let mut lines = bytes.split_inclusive(|&byte| byte == b'\n');
    let head = lines.next().unwrap_or_default();
    let header = hit_gate::parse(head, &Text::from("the samples header")).map_err(refused)?;
    let header = match header {
        Value::Object(header)
            if header.len() == HEADER_KEYS.len()
                && HEADER_KEYS.iter().all(|key| header.get(key).is_some()) =>
        {
            header
        }
        _ => return Err(format!("the header's members are not {HEADER_KEYS:?}")),
    };
    let count = |key: &str| {
        let count = header.get(key).and_then(whole);
        count.ok_or_else(|| format!("the header's {key} is no whole number"))
    };
    let (rate, requests, seed) = (count("rate")?, count("requests")?, count("seed")?);
    let (slots, started_unix_ms) = (count("slots")?, count("started_unix_ms")?);
    let sizes = workload.object_bytes().iter();
    let sizes: Vec<Vec<u64>> = sizes
        .zip(workload.metadata_bytes())
        .map(|(body, metadata)| vec![*body, *metadata])
        .collect();
    let records = match header.get("records") {
        Some(Value::Array(records)) => records.iter().map(wholes).collect::<Option<Vec<_>>>(),
        _ => None,
    };
    let differs = |what: &str| Err(format!("the header's {what}"));
    if !matches!(header.get("workload"), Some(Value::String(name)) if *name == NOMINAL) {
        return differs("workload is not request-weighted");
    }
    if records.as_ref() != Some(&sizes) {
        return differs("records are not the workload file's body and metadata sizes");
    }
    if header.get("weights").and_then(wholes).as_deref() != Some(workload.weights()) {
        return differs("weights are not the workload file's");
    }
    if rate != workload.requests_per_second() {
        return differs("rate is not the workload file's requests_per_second");
    }
    if requests != rate * workload.steady_s() {
        return differs("requests are not its rate times the workload file's steady_s");
    }
    if !workload.seeds().contains(&seed) {
        return differs("seed is none of the workload file's seeds");
    }

    let what = Text::from("a sample");
    let mut run = Run {
        driven: false,
        seed,
        zero_unix_us: started_unix_ms.saturating_mul(1000),
        members: members.to_vec(),
        spans: Vec::new(),
        requests: Vec::new(),
        slots: Some(slots),
    };
    let mut first = None;
    for (i, line) in lines.enumerate() {
        let refuse = |what: &str| format!("sample {i}: {what}");
        let line = line.strip_suffix(b"\n");
        let line = line.ok_or_else(|| refuse("ends with no line feed"))?;
        if line.len() > LINE_MAX_BYTES {
            return Err(refuse(&format!("is longer than {LINE_MAX_BYTES} bytes")));
        }
        let value = hit_gate::parse(line, &what).map_err(|refusal| refuse(&refused(refusal)))?;
        let sample = sample(&value, sizes.len()).ok_or_else(|| {
            refuse(
                "is not [intended_us, attempted_us, admitted_us, end_us, record, stratum, source]",
            )
        })?;
        let first = *first.get_or_insert(sample.intended());
        let offset = i as u128 * 1_000_000 / u128::from(rate);
        if sample.intended().checked_sub(first).map(u128::from) != Some(offset) {
            return Err(refuse("is intended off the fixed-interval schedule"));
        }
        let drawn = hit_gate::draw(seed, i as u64, workload.weights());
        if drawn.map(|drawn| drawn as u64) != Some(sample.record()) {
            return Err(refuse("names another record than the seeded draw"));
        }
        run.requests.push(Request {
            stage: Stage::Steady,
            fill: false,
            outcome: match sample.stratum() {
                Stratum::Hit => Outcome::Hit,
                Stratum::Miss => Outcome::Miss,
                Stratum::Refused => Outcome::Refused,
                Stratum::Error => Outcome::Error,
            },
            owner: Some(sample.source()),
            bytes: sizes[sample.record() as usize][0],
            latency_us: hit_gate::latency_us(&sample),
            lag_us: hit_gate::lag_us(&sample),
            start_us: sample.admitted(),
            end_us: sample.end(),
        });
    }
    if run.requests.len() as u64 != requests {
        let found = run.requests.len();
        return Err(format!(
            "the file holds {found} samples where its header plans {requests}"
        ));
    }
    Ok(run)
}

#[cfg(test)]
#[path = "gate_tests.rs"]
mod tests;
