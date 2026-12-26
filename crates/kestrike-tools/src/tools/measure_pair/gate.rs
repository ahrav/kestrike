//! [`read`] reads a samples file of the open-loop hit gate's client cell through the hit gate
//! judge's own items and holds it to the workload file.
//!
//! The file is one header object, with the ten members of [`HEADER_KEYS`], and one line
//! `[intended_us, attempted_us, admitted_us, end_us, record, stratum, source]` a GET, each ended
//! by a line feed and, behind the header, of at most [`LINE_MAX_BYTES`] bytes. [`read`] refuses
//! the file unless the header's `workload` is
//! `request-weighted` or `large-object`, the two workloads the cell runs; its `records` are the
//! workload file's body and metadata sizes, class by
//! class, and its `weights` the workload file's, under either name: the reader ties no name to
//! weights, so the file of a run of the large-object workload, whose header states the weights
//! 0, 0, 1 and 0, is taken beside a workload file of those weights alone; its
//! `rate` is `requests_per_second`; its
//! `requests` is `rate * steady_s` and at most [`MAX_REQUESTS`], the most one run of the cell
//! plans; its `seed` is one of the workload's; its `slots`, `source`
//! and `started_unix_ms` are whole numbers, as the judge holds them; its `previous` is the
//! text `none` or a SHA-256 in lowercase hexadecimal, where the judge takes the text form of
//! any value; the file holds one line
//! a request; line `i` is intended `floor(i * 1,000,000 / rate)` microseconds behind line 0;
//! line `i`'s record is the judge's seeded draw for `i`; each line's `source` is the
//! header's, the label of the run's one routed owner, which the cell writes on every line,
//! where the judge takes a line of another source and pools the header's alone; line 0 is
//! admitted at its first attempt, since the cell's client starts the run with no request in
//! flight, so the pass that first tries the run's first GET admits it, and a client that
//! refused that GET would refuse it at every pass and its cell would write no file; line `i` is
//! first tried and admitted at or behind line `i - 1`, since the cell tries its requests and
//! admits them in request order; a line admitted behind its first attempt is admitted at or
//! behind an earlier line's end, since the cell's client refuses a GET for pressure alone, and
//! pressure clears where a GET retires, behind its end, a rule that does not ask that the slots
//! were full at the first attempt, which receive pressure leaves undecidable from the stamps;
//! no earlier line is first tried or admitted at or behind line
//! `i`'s intended send and ahead of its first attempt, since the cell reads its clock once a
//! pass, gives that reading as the first attempt to every GET whose intended send has come
//! and as the admission to every GET the pass admits, so each `attempted_us` and each
//! `admitted_us` is the time of a pass, a GET is first tried at the first pass at or behind
//! its intended send, and an `end_us`, the end of a turn, is taken as the time of none; no
//! two earlier lines end at different instants at or
//! behind line `i`'s intended send and ahead of its first attempt, since a pass runs one turn
//! behind its first attempts and admissions and the turn gives its one end to every GET it
//! decides, so the later of two ends that differ is the end of a later pass's turn, and that
//! pass, at or behind the earlier end, first tries every GET whose intended send has come;
//! where an earlier line ended in an error ahead of the later of two such ends, the two
//! are held only where the earlier of them stands at or behind the second of two passes,
//! first attempts or admissions of earlier lines at two instants, that stand behind the
//! greatest such end, since a GET that
//! ended in an error can hold a CANCEL due, and the cell runs further turns inside one pass
//! until that GET retires, in the pass whose turn decided it or in the next, so up to the
//! second pass behind such an end two ends that differ prove no pass between them, while
//! each of those turns ends at or behind that GET's end, so the first turn that ended at the
//! later of two ends is such a further turn only of an error that ended below that end; each
//! two ends that differ are held so, and the two earliest stand for every pair, since no pass
//! stands among the instants at which line `i` was due and not tried; and
//! no more GETs stand between `admitted_us` and `end_us` at one instant than the header's
//! `slots`, the request slots of the cell's client, which admits a GET only into a free slot
//! and frees the slot behind the GET's end.
//!
//! The rules on a samples file's stamps are witnesses: each names a turn or a pass that the
//! file's own stamps show and holds one line to it. They do not decide whether a run could
//! have written the file, and a file that passes them is read as its stamps state. The checks
//! of a line's offsets against the workload, of the first GET's admission and of the slots
//! stand beside these rules and are not among them.
//!
//! Line 1 reaches [`read`] behind the command's reading of it, which picks the file's form
//! with `measure::reader` and refuses, as no JSON object, a first line that opens with a byte
//! order mark, repeats a key or holds a whole number above 2^64 - 1. The judge's `parse`,
//! which reads the header and every line here, drops one such mark and keeps a repeated key's
//! last value, so the judge's binder takes a header in those two spellings and this command
//! does not.
//!
//! A line holds no count of compared bytes: the cell gives a GET the stratum `hit` only behind
//! its own comparison of every returned byte with the record it generates. The form states no
//! digests of a patch set either, so each `MEASURE` line printed from the file carries the mark
//! `no_digests` in its `members`.

use std::collections::BTreeSet;

use super::run::{Form, NO_DIGESTS, Request, Run, Stage, in_flight, turned};
use crate::hit_gate::{self, DIGEST, HEADER_KEYS, MAX_REQUESTS, NOMINAL, Refusal, Sample, Stratum};
use crate::json::Value;
use crate::measure::samples::{LINE_MAX_BYTES, Outcome};
use crate::measure::workload::Workload;
use crate::text::Text;

/// The name of the cell's second workload, the large object alone. The hit gate's library holds
/// this name in the support of its cases alone, so the reader states it here, and a case holds
/// it and [`NOMINAL`] to the cell's own table of workloads.
const LARGE: &str = "large-object";

fn whole(value: &Value) -> Option<u64> {
    match value {
        Value::Integer(integer) => match integer.parts() {
            (false, digits) => digits.parse().ok(),
            (true, _) => None,
        },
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

/// The words of a refusal of the judge's `parse`: its sentence, and for a reservation that
/// the judge's JSON reader was refused, whose refusal holds no sentence, that no memory holds
/// `what`, the value it read.
fn told(refusal: &Refusal, what: &str) -> String {
    if refusal.is_unfit() {
        return format!("no memory holds {what}");
    }
    refusal.to_string()
}

/// What the lines and the record read of a header that agrees with the workload file.
struct Header {
    rate: u64,
    requests: u64,
    seed: u64,
    slots: u64,
    source: u64,
    started_unix_ms: u64,
}

/// # Errors
///
/// The first member in which `head` differs from the module's text, or the header's reading
/// refused a reservation.
fn headed(head: &[u8], workload: &Workload) -> Result<Header, String> {
    let header = hit_gate::parse(head, &Text::from("the samples header"));
    let unread = |refusal: Refusal| told(&refusal, "the JSON value of the samples header");
    let header = match header.map_err(unread)? {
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
    let source = count("source")?;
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
    if !matches!(header.get("previous"), Some(Value::String(digest)) if *digest == "none" || DIGEST.fullmatch(digest))
    {
        return differs("previous is neither none nor a SHA-256");
    }
    let named = header.get("workload");
    if !matches!(named, Some(Value::String(name)) if *name == NOMINAL || *name == LARGE) {
        return differs("workload is neither request-weighted nor large-object");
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
    if requests > MAX_REQUESTS {
        return Err(format!(
            "the header's requests are above {MAX_REQUESTS}, the most one run of the cell plans"
        ));
    }
    if !workload.seeds().contains(&seed) {
        return differs("seed is none of the workload file's seeds");
    }
    Ok(Header {
        rate,
        requests,
        seed,
        slots,
        source,
        started_unix_ms,
    })
}

/// The first attempt of the GET of `row`, a row of the hit gate's form: its end less its
/// latency is its intended send, and its lag the time from that send to its first attempt.
fn tried_us(row: &Request) -> u64 {
    row.end_us - row.latency_us + row.lag_us
}

/// The second of the two earliest instants behind `stamp` at which `rows` show a pass of the
/// cell's loop, or `None` where they show fewer than two. Each first attempt and each
/// admission of a row is the time of a pass, and the first attempts and the admissions of
/// `rows`, the rows of the lines read so far, each stand in order, so the first pass behind a
/// stamp is found by halving both.
///
/// `stamp` is the end of a GET that ended in an error. The pass whose turn decided that GET
/// stands at or ahead of that end, and the GET retires in that pass or in the next, so the
/// first pass behind the end is the next at the earliest and the second stands behind every
/// further turn that the retirement ran.
fn second_pass(rows: &[Request], stamp: u64) -> Option<u64> {
    let next = |stamp: u64| {
        let tried = rows.partition_point(|row| tried_us(row) <= stamp);
        let admitted = rows.partition_point(|row| row.start_us <= stamp);
        let passes = [
            rows.get(tried).map(tried_us),
            rows.get(admitted).map(|row| row.start_us),
        ];
        passes.into_iter().flatten().min()
    };
    next(stamp).and_then(next)
}

/// # Errors
///
/// The first point in which the file differs from the module's text, a line's point with the
/// line's index, counted from 0 behind the header; or a refused reservation, of the judge's JSON
/// reader for the header or a line, or of the rows, one
/// for each line the header plans, which is made once behind the count of lines. The file's
/// bytes are dropped behind the last line's reading, ahead of the count in flight, so the
/// sweep's edges do not stand beside them.
pub(super) fn read(bytes: Vec<u8>, workload: &Workload) -> Result<Run, String> {
    let mut lines = bytes.split_inclusive(|&byte| byte == b'\n');
    let header = headed(lines.next().unwrap_or_default(), workload)?;
    let (rate, seed) = (header.rate, header.seed);
    let sizes = workload.object_bytes();
    let found = lines.clone().count();
    if found as u64 != header.requests {
        let planned = header.requests;
        return Err(format!(
            "the file holds {found} samples where its header plans {planned}"
        ));
    }
    let mut requests: Vec<Request> = Vec::new();
    if requests.try_reserve_exact(found).is_err() {
        return Err(format!("no memory holds the rows of {found} samples"));
    }

    let what = Text::from("a sample");
    let mut run = Run {
        form: Form::Gate {
            slots: header.slots,
        },
        seed,
        zero_unix_us: u128::from(header.started_unix_ms) * 1000,
        members: Vec::new(),
        mark: Some(NO_DIGESTS),
        phases: Vec::new(),
        requests,
    };
    let mut first = None;
    // The first attempt and the admission of the line before, none ahead of line 0, and the
    // row of the first admission at or behind the line's intended send: the rows' admissions
    // stand in order, as the intended sends do, so that place only moves forward.
    let (mut before, mut passed) = (None::<(u64, u64)>, 0);
    // The earliest end of the lines read so far, none ahead of line 0.
    let mut freed = None::<u64>;
    // The ends of the rows admitted ahead of the line's intended send that stand at or behind
    // it, the GETs in flight just ahead of that send; and the ends of the lines that ended in
    // an error, whose retirement can run further turns inside one pass.
    let (mut ends, mut errors) = (BTreeSet::new(), BTreeSet::new());
    for (i, line) in lines.enumerate() {
        let refuse = |what: &str| format!("sample {i}: {what}");
        let line = line.strip_suffix(b"\n");
        let line = line.ok_or_else(|| refuse("ends with no line feed"))?;
        if line.len() > LINE_MAX_BYTES {
            return Err(refuse(&format!("is longer than {LINE_MAX_BYTES} bytes")));
        }
        let unread = |refusal: Refusal| refuse(&told(&refusal, "its JSON value"));
        let value = hit_gate::parse(line, &what).map_err(unread)?;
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
        if sample.source() != header.source {
            return Err(refuse("names another source than the header's"));
        }
        let order = (sample.attempted(), sample.admitted());
        match before {
            None if order.0 != order.1 => {
                return Err(refuse(
                    "is the first GET and is admitted behind its first attempt",
                ));
            }
            Some(before) if order.0 < before.0 || order.1 < before.1 => {
                return Err(refuse(
                    "is first tried or admitted ahead of the sample before it",
                ));
            }
            _ => {}
        }
        // The cell's client refuses a GET for pressure alone, and pressure clears where a GET
        // retires, behind its end: a GET that waited is admitted at or behind an earlier end.
        if order.0 < order.1 && freed.is_none_or(|freed| order.1 < freed) {
            return Err(refuse(
                "is admitted behind its first attempt and ahead of every earlier sample's end",
            ));
        }
        // The instants at which the GET was due and not yet tried. The earlier first attempts
        // stand in order, so the line before's is the last of them. Where another of them lies
        // among these instants and the line before's does not, a line behind that other one
        // was refused already, the line before itself where the two are neighbours.
        let due = sample.intended()..sample.attempted();
        let rows = &run.requests;
        while let Some(row) = rows.get(passed).filter(|row| row.start_us < due.start) {
            ends.insert(row.end_us);
            passed += 1;
        }
        let tried = before.map(|(tried, _)| tried);
        let passes = [tried, rows.get(passed).map(|row| row.start_us)];
        if passes.into_iter().flatten().any(|pass| due.contains(&pass)) {
            return Err(refuse(
                "is first tried behind an earlier sample's first attempt or admission at which \
                 it was due",
            ));
        }
        // An earlier line that ends among those instants was admitted ahead of them, or its
        // admission stands among them and refused this line above, so `ends` holds its end.
        // Every further turn of an error's retirement ends at or behind that error's end, so
        // the first turn that ended at the later of two ends is such a turn only of an error
        // that ended below it: behind the greatest such end the two ends count from the
        // second pass on. The two earliest ends stand for every pair: no pass stands among
        // those instants, so a later pair is held against the same error and the same passes,
        // or against an error that ended among those instants, whose second pass stands
        // behind every end among them.
        if turned(&mut ends, &due) {
            let mut among = ends.iter().copied();
            if let (Some(earlier), Some(later)) = (among.next(), among.next()) {
                let held = |pass: u64| pass <= earlier;
                let failed = errors.range(..later).next_back();
                if failed.is_none_or(|failed| second_pass(rows, *failed).is_some_and(held)) {
                    return Err(refuse(
                        "is first tried behind two ends of earlier samples that differ, at \
                         which it was due",
                    ));
                }
            }
        }
        if sample.stratum() == Stratum::Error {
            errors.insert(sample.end());
        }
        freed = Some(freed.map_or(sample.end(), |freed| freed.min(sample.end())));
        before = Some(order);
        run.requests.push(Request {
            stage: Stage::Steady,
            fill: false,
            absent: false,
            outcome: match sample.stratum() {
                Stratum::Hit => Outcome::Hit,
                Stratum::Miss => Outcome::Miss,
                Stratum::Refused => Outcome::Refused,
                Stratum::Error => Outcome::Error,
            },
            owner: Some(sample.source()),
            bytes: sizes[sample.record() as usize],
            latency_us: hit_gate::latency_us(&sample),
            lag_us: hit_gate::lag_us(&sample),
            start_us: sample.admitted(),
            end_us: sample.end(),
        });
    }
    drop(bytes);
    let flights = run.requests.iter();
    let flights = flights.map(|request| (request.start_us, request.end_us));
    let most = in_flight(flights);
    if most > header.slots {
        let slots = header.slots;
        return Err(format!(
            "the file holds {most} requests in flight, above the {slots} slots its header states"
        ));
    }
    Ok(run)
}

#[cfg(test)]
#[path = "gate_tests.rs"]
mod tests;
