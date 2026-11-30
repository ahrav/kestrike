//! Sample-summary tests share these samples files and the committed qualification.

use std::sync::LazyLock;

use crate::hit_gate::test_support::document;
use crate::json::{self, Integer, Object, Value};
use crate::text::Text;

static QUALIFICATION: LazyLock<Value> = LazyLock::new(|| match document() {
    Value::Object(mut manifest) => manifest
        .remove("qualification")
        .expect("the manifest holds a qualification"),
    other => panic!("the manifest is an object, not {other:?}"),
});

/// `qualification` returns the qualification that `QUALIFICATION` takes once from the committed
/// manifest.
pub(crate) fn qualification() -> &'static Value {
    &QUALIFICATION
}

/// `samples_file` builds a hit-gate samples file for `workload` with the header field `source` set
/// to 0: one `stratum` sample from `source` per latency of `latencies`, then one sample for each
/// `(latency, stratum, source)` of `extra`. Sample `i` is intended, attempted and admitted at `10 * i`
/// microseconds, ends its latency later and names record `i % 4`.
pub(crate) fn samples_file(
    latencies: &[u64],
    stratum: &str,
    workload: &str,
    source: u64,
    extra: &[(u64, &str, u64)],
) -> Vec<u8> {
    let spec = match qualification() {
        Value::Object(q) => match q.get("workloads") {
            Some(Value::Object(workloads)) => workloads.get(workload),
            _ => None,
        },
        _ => None,
    }
    .unwrap_or_else(|| panic!("the qualification holds workload {workload}"));
    let Value::Object(spec) = spec else {
        panic!("workload {workload} is an object, not {spec:?}");
    };
    let rows: Vec<(u64, &str, u64)> = latencies
        .iter()
        .map(|&latency| (latency, stratum, source))
        .chain(extra.iter().copied())
        .collect();
    let number = |n: u64| Value::Integer(Integer::from(n));
    let mut header = Object::new();
    header.insert("workload", Value::String(Text::from(workload)));
    for key in ["records", "weights"] {
        let member = spec
            .get(key)
            .unwrap_or_else(|| panic!("workload {workload} holds {key}"));
        header.insert(key, member.clone());
    }
    header.insert("rate", number(1000));
    header.insert("requests", number(rows.len() as u64));
    header.insert("seed", number(7));
    header.insert("previous", Value::String(Text::from("none")));
    header.insert("slots", number(4));
    header.insert("source", number(0));
    header.insert("started_unix_ms", number(1));
    let mut out = json::line(&Value::Object(header));
    out.push('\n');
    for (i, (latency, stratum, source)) in (0_u64..).zip(rows) {
        let at = 10 * i;
        let sample = Value::Array(vec![
            number(at),
            number(at),
            number(at),
            number(at + latency),
            number(i % 4),
            Value::String(Text::from(stratum)),
            number(source),
        ]);
        out.push_str(&json::line(&sample));
        out.push('\n');
    }
    out.into_bytes()
}
