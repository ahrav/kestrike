//! What the case relays of its two judge runs, and what it adds to `RECORD`. The judge names no target with the suffix `-capture`, so each judge run of a run with a targets file reads a copy of that file: the arm "none"'s holds that arm's rows as they stand, and the capture arm's holds its rows with the suffix taken off. A row of the file that neither arm measures stands in no copy. Of the capture samples' lines the case relays three, each under its target's name with the suffix added, and drops the rest: a figure that the capture tenure did not measure is no line of the run.

use serde_json::{Value, json};

use super::super::cell::json;
use super::super::cell::record::{Ended, membered};
use super::pass::GAP_S;
use super::tenure::{Captured, SHARE_PERCENT};

pub(crate) const SUFFIX: &str = "-capture";

/// The measures of the capture arm, by the judge's names.
pub(crate) const CAPTURED: [&str; 3] = ["hit-latency-p50", "hit-latency-p99", "hit-throughput"];

/// The measures of the arm "none", by the judge's names: a hit and a fill with no pass in flight.
pub(crate) const NONE: [&str; 5] = [
    "hit-latency-p50",
    "hit-latency-p99",
    "hit-throughput",
    "fill-latency-p99",
    "fill-throughput",
];

pub(crate) const TEXT_LIMIT: usize = 256;

/// The targets files of the two judge runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Copies {
    pub(crate) none: Vec<u8>,
    pub(crate) capture: Vec<u8>,
}

/// `copies` gives each judge run the rows of a targets file that its arm measures, by their `id`: a row of a measure in [`NONE`] goes to the arm "none"'s copy as it stands, and a row of a measure in [`CAPTURED`] with `-capture` behind it goes to the capture arm's copy under the id without the suffix. Every other row is another case's and stands in neither copy, whatever its id ends in. Both copies hold the two root keys `kind` and `targets` alone, so a file whose root holds another key is refused here, as the judge refuses it. The file is read by the cell's reader first, whose grammar is the judge's: a file with a key twice in one object, at the root or in any row, or with an integer past 64 bits, is refused here as the judge refuses it, where the copies would hold one value of the key.
pub(crate) fn copies(targets: &[u8]) -> Result<Copies, String> {
    let unread =
        || "the targets file: no object of a kind and of rows that each hold an id".to_owned();
    json::parse(targets).map_err(|_| unread())?;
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
        let Some(name) = id
            .strip_prefix(kind)
            .and_then(|name| name.strip_prefix('.'))
        else {
            continue;
        };
        match name.strip_suffix(SUFFIX) {
            Some(twin) if CAPTURED.contains(&twin) => {
                let mut row = row.clone();
                row["id"] = format!("{kind}.{twin}").into();
                capture.push(row);
            }
            None if NONE.contains(&name) => none.push(row.clone()),
            _ => {}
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
pub(crate) fn clipped(text: &str) -> &str {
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

/// The arm "none"'s saturation span for `RECORD`: the requests it completed, its microseconds, and the serving thread's processor microseconds inside it, where two readings of that thread's processor clock lie inside the span.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Saturated {
    pub(crate) completed: u64,
    pub(crate) length_us: u64,
    pub(crate) cpu_us: Option<u64>,
    /// The grain of the run's clock at which the processor clock was read.
    pub(crate) cpu_grain_us: u64,
}

impl Saturated {
    fn json(&self) -> Value {
        json!({
            "completed": self.completed,
            "length_us": self.length_us,
            "cpu_us": self.cpu_us,
            "cpu_grain_us": self.cpu_grain_us,
        })
    }
}

/// The capture arm's member of `RECORD`: the digest of its samples file, its open, each span's length with the microseconds the pass stood in flight and released, the requests the span completed and the serving thread's processor microseconds between its two readings, the pass's units and pace and the microseconds of the poll that encoded its cut, the working values, and what kept its lines back: the tenure's or the pass's cut, or the judge's refusal. `rate` is the workload's open-loop rate.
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
                "completed": span.completed,
                "cpu_us": span.cpu_us,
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
            "encode_us": captured.encode_us,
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

/// Why the arm "none" printed no line, as one word from the cell's own members of the run's record, in the order the cell's end takes them; `None` where its lines were printed. `lines` is a judge that printed none, and `exit` an end that states no member.
pub(crate) fn none_withheld(ended: &Ended) -> Option<&'static str> {
    if ended.exit == 0 && !ended.measures.is_empty() {
        return None;
    }
    let words = ["cut", "release", "teardown", "unstopped", "limit", "judge"];
    let stated = words
        .into_iter()
        .find(|word| !ended.record[*word].is_null());
    Some(stated.unwrap_or(if ended.exit == 0 { "lines" } else { "exit" }))
}

/// Why the capture arm printed no line, as one word; `None` where its lines were printed. `unrun` is a run with no capture tenure, `cut` a tenure or a pass that ended early, `pass` a pass that did not end intact, `samples` a samples file with a phase open or not published, `share` the 95 percent rule, `judge` a refusal of the capture samples' judge, `lines` a judge that printed none of the arm's measures, and `run` a run whose arm "none" has no verdict.
pub(crate) fn capture_withheld(
    capture: Option<(&Captured, Option<&str>)>,
    judged: Option<&Result<Vec<String>, String>>,
    exit: i32,
) -> Option<&'static str> {
    let Some((captured, digest)) = capture else {
        return Some("unrun");
    };
    Some(match judged {
        _ if captured.cut.is_some() => "cut",
        _ if !captured.intact => "pass",
        _ if !captured.samples.whole() || digest.is_none() => "samples",
        _ if !captured.stands() => "share",
        Some(Err(_)) => "judge",
        Some(Ok(lines)) if lines.is_empty() => "lines",
        Some(Ok(_)) if exit == 0 => return None,
        _ => "run",
    })
}

/// The `value` of the judge's line for `measure` among `lines`, or null where it printed none.
fn line_value(lines: &[String], kind: &str, measure: &str) -> Value {
    let target = format!("{kind}.{measure}");
    let value = |line: &String| {
        let line: Value = serde_json::from_str(line.strip_prefix("MEASURE ")?).ok()?;
        (line["target"] == target.as_str()).then(|| line["value"].clone())
    };
    lines.iter().find_map(value).unwrap_or(Value::Null)
}

/// `amended` adds to a run's end what the case states beside the cell's record. `capture` is the capture tenure with its samples' digest, where one ran, and `judged` what its judge run gave; its record goes under `capture`. Where the run ended with exit 0, the capture lines follow the arm "none"'s lines with the same member, and the record's count states the lines of both arms; a run that ended otherwise prints no line of either arm. The cell's record reads the verdict `none` only for a run that ended with exit 0 and no line, so a record that gains capture lines reads no verdict, as the cell's own reads with a line. `arms` states for each arm whether its lines were printed and, where they were withheld, one word of why, `first_recovered_hit` and `refill_time` hold the values of the arm "none"'s judge lines of those names, or null, and `saturation` holds the arm "none"'s saturation span, or null.
pub(crate) fn amended(
    mut ended: Ended,
    capture: Option<(&Captured, Option<&str>)>,
    judged: Option<&Result<Vec<String>, String>>,
    (saturation, rate, install_run): (Option<Saturated>, u64, usize),
) -> Ended {
    let none = none_withheld(&ended);
    let withheld = capture_withheld(capture, judged, ended.exit);
    let kind = ended.record["kind"].as_str().unwrap_or_default().to_owned();
    let first = line_value(&ended.measures, &kind, "first-recovered-hit");
    let refill = line_value(&ended.measures, &kind, "refill-time");
    if let (None, Some(Ok(lines))) = (withheld, judged) {
        let lines = lines.iter().map(|line| membered(line, install_run));
        ended.measures.extend(lines);
        ended.record["measures"] = ended.measures.len().into();
        ended.record["verdict"] = Value::Null;
    }
    if let Some((captured, digest)) = capture {
        ended.record["capture"] = record(captured, digest, judged, rate);
    }
    ended.record["arms"] = json!({
        "none": {"printed": none.is_none(), "withheld": none},
        "capture": {"printed": withheld.is_none(), "withheld": withheld},
    });
    ended.record["first_recovered_hit"] = first;
    ended.record["refill_time"] = refill;
    ended.record["saturation"] = saturation.map_or(Value::Null, |span| span.json());
    ended
}
