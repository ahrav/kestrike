//! What the case relays of its two judge runs, and what it adds to `RECORD`. The judge names no target with the suffix `-capture`, so each judge run of a run with a targets file reads a copy of that file: the arm "none"'s holds the rows with no suffix, and the capture arm's holds the suffixed rows with the suffix taken off. Of the capture samples' lines the case relays three, each under its target's name with the suffix added, and drops the rest: a figure that the capture tenure did not measure is no line of the run.

use serde_json::{Value, json};

use super::super::cell::record::{Ended, membered};
use super::pass::GAP_S;
use super::tenure::{Captured, SHARE_PERCENT};

pub(crate) const SUFFIX: &str = "-capture";

/// The measures of the capture arm, by the judge's names.
pub(crate) const CAPTURED: [&str; 3] = ["hit-latency-p50", "hit-latency-p99", "hit-throughput"];

const TEXT_LIMIT: usize = 256;

/// The targets files of the two judge runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Copies {
    pub(crate) none: Vec<u8>,
    pub(crate) capture: Vec<u8>,
}

/// `copies` splits the rows of a targets file by their `id`: a row whose id ends with `-capture` goes to the capture arm's copy under the id without the suffix, and every other row to the arm "none"'s copy as it stands. Both copies hold the file's kind and no other key, so a file whose root holds another key is refused here, as the judge refuses it.
pub(crate) fn copies(targets: &[u8]) -> Result<Copies, String> {
    let unread =
        || "the targets file: no object of a kind and of rows that each hold an id".to_owned();
    let root: Value = serde_json::from_slice(targets).map_err(|_| unread())?;
    let kind = root.get("kind").and_then(Value::as_str);
    let rows = root.get("targets").and_then(Value::as_array);
    let (kind, rows) = kind.zip(rows).ok_or_else(unread)?;
    if root.as_object().is_some_and(|root| root.len() != 2) {
        return Err(unread());
    }
    let (mut none, mut capture) = (Vec::new(), Vec::new());
    for row in rows {
        let id = row.get("id").and_then(Value::as_str).ok_or_else(unread)?;
        match id.strip_suffix(SUFFIX) {
            Some(twin) => {
                let mut row = row.clone();
                row["id"] = twin.into();
                capture.push(row);
            }
            None => none.push(row.clone()),
        }
    }
    let copy = |rows: Vec<Value>| {
        json!({"kind": kind, "targets": rows})
            .to_string()
            .into_bytes()
    };
    Ok(Copies {
        none: copy(none),
        capture: copy(capture),
    })
}

/// `renamed` keeps the judge's lines of the measures in `names`, in the judge's order, each with `suffix` behind its target's name. The capture arm's names are [`CAPTURED`] and its suffix is [`SUFFIX`].
pub(crate) fn renamed(
    lines: &[String],
    kind: &str,
    (names, suffix): (&[&str], &str),
) -> Vec<String> {
    let renamed = |line: &String| {
        names.iter().find_map(|name| {
            let head = format!("MEASURE {{\"target\": \"{kind}.{name}\", ");
            let rest = line.strip_prefix(&head)?;
            Some(format!(
                "MEASURE {{\"target\": \"{kind}.{name}{suffix}\", {rest}"
            ))
        })
    };
    lines.iter().filter_map(renamed).collect()
}

/// The longest prefix of `text` whose JSON string body holds at most [`TEXT_LIMIT`] bytes, the bound the cell clips its own record's texts to.
fn clipped(text: &str) -> &str {
    let mut left = TEXT_LIMIT;
    for (at, one) in text.char_indices() {
        let width = json!(one.to_string()).to_string().len() - 2;
        match left.checked_sub(width) {
            Some(rest) => left = rest,
            None => return &text[..at],
        }
    }
    text
}

/// The capture arm's member of `RECORD`: the digest of its samples file, its open, each span's length with the microseconds the pass stood in flight and released, the pass's units and pace, the working values, and what kept its lines back: the tenure's or the pass's cut, or the judge's refusal. `rate` is the workload's open-loop rate.
pub(crate) fn record(
    captured: &Captured,
    samples_sha256: Option<&str>,
    judged: Option<&Result<Vec<String>, String>>,
    rate: u64,
) -> Value {
    let spans: Vec<Value> = (captured.spans.iter())
        .map(|span| {
            json!({
                "phase": span.phase,
                "length_us": span.length_us,
                "in_flight_us": span.flight.in_flight_us,
                "released_us": span.flight.released_us,
            })
        })
        .collect();
    json!({
        "samples_sha256": samples_sha256,
        "open": captured.open.as_ref().map(|open| open.json()),
        "spans": spans,
        "pass": {
            "units": captured.units,
            "pace_us": captured.pace_us,
            "intact": captured.intact,
        },
        "working": {
            "in_flight_share_percent": SHARE_PERCENT,
            "pace_gap_s": GAP_S,
            "requests_per_second": rate,
        },
        "cut": captured.cut.as_ref().map(|cut| clipped(&cut.what)),
        "judge": judged.and_then(|judged| judged.as_ref().err()).map(|why| clipped(why)),
    })
}

/// `amended` adds the capture arm to a run's end. `record` goes under `capture`. Where the run ended with exit 0, `lines` follow the arm "none"'s lines with the same member, and the record's count states the lines of both arms; a run that ended otherwise prints no line of either arm.
pub(crate) fn amended(
    mut ended: Ended,
    lines: &[String],
    record: Value,
    install_run: usize,
) -> Ended {
    if ended.exit == 0 && !lines.is_empty() {
        let lines = lines.iter().map(|line| membered(line, install_run));
        ended.measures.extend(lines);
        ended.record["measures"] = ended.measures.len().into();
        ended.record["verdict"] = Value::Null;
    }
    ended.record["capture"] = record;
    ended
}
