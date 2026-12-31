use std::collections::BTreeSet;
use std::io::{BufRead, Read as _};

use crate::json;

pub(crate) const PHASES: [&str; 5] = ["load", "steady", "saturation", "restart", "refill"];

pub(crate) const LOAD: usize = 0;
pub(crate) const SATURATION: usize = 2;

const GETS: [&str; 5] = ["hit", "miss", "refused", "error", "mismatched"];
const FILLS: [&str; 3] = ["acked", "refused", "error"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Header {
    pub(crate) kind: String,
    pub(crate) seed: u64,
    pub(crate) workload_sha256: String,
    pub(crate) run: String,
}

/// A row's op, key, bytes and outcome.
pub(crate) type Kind = (&'static str, u64, u64, &'static str);

struct Row {
    start_us: u64,
    end_us: u64,
    kind: Kind,
}

fn header(line: &str) -> Option<Header> {
    let value = json::parse(line).ok()?;
    let [form, kind, seed, workload, run] = value
        .members(["form", "kind", "seed", "workload_sha256", "run"])
        .ok()?;
    (form.whole() == Some(1)).then_some(())?;
    Some(Header {
        kind: kind.text()?.to_owned(),
        seed: seed.whole()?,
        workload_sha256: workload.text()?.to_owned(),
        run: run.text()?.to_owned(),
    })
}

/// `boundary` returns the index in [`PHASES`] of the phase that `line` opens (`true`) or closes (`false`), and the time it states.
fn boundary(line: &str) -> Option<(usize, bool, u64)> {
    let value = json::parse(line).ok()?;
    let name = value.member("phase")?.text()?;
    let at = PHASES.iter().position(|phase| *phase == name)?;
    if let Ok([_, end]) = value.members(["phase", "end_us"]) {
        return end.whole().map(|end_us| (at, false, end_us));
    }
    if let Ok([_, begin]) = value.members(["phase", "begin_us"]) {
        return begin.whole().map(|begin_us| (at, true, begin_us));
    }
    let [_, begin, command] = value.members(["phase", "begin_us", "command_us"]).ok()?;
    command.whole()?;
    begin.whole().map(|begin_us| (at, true, begin_us))
}

fn word(field: &str, known: &[&'static str]) -> Option<&'static str> {
    let quoted = field.strip_prefix('"')?.strip_suffix('"')?;
    known.iter().copied().find(|word| *word == quoted)
}

fn row(line: &str) -> Option<Row> {
    let fields: Vec<&str> = line
        .strip_prefix('[')?
        .strip_suffix(']')?
        .split(',')
        .collect();
    let [intended, start, end, op, key, bytes, outcome] = fields.as_slice() else {
        return None;
    };
    json::whole(intended)?;
    let op = word(op, &["get", "fill"])?;
    let outcomes = if op == "get" { &GETS[..] } else { &FILLS[..] };
    Some(Row {
        start_us: json::whole(start)?,
        end_us: json::whole(end)?,
        kind: (
            op,
            json::whole(key)?,
            json::whole(bytes)?,
            word(outcome, outcomes)?,
        ),
    })
}

pub(crate) const LINE_LIMIT: usize = 4096;

pub(crate) const ROW_LIMIT: u64 = 1 << 25;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Samples {
    pub(crate) header: Header,
    pub(crate) distinct: [BTreeSet<Kind>; 5],
    pub(crate) gets: u64,
    pub(crate) hit_us: Vec<u64>,
    /// `hit_bytes` counts bytes across all hit rows in the saturation.
    pub(crate) hit_bytes: u64,
    /// `fills` counts the load's fill rows that read `acked`.
    pub(crate) fills: u64,
    /// `span_us` holds each phase's end less its begin, in the order of [`PHASES`].
    pub(crate) span_us: [u64; 5],
}

pub(crate) fn read(mut reader: impl BufRead) -> Result<Samples, String> {
    let mut samples: Option<Samples> = None;
    let (mut open, mut opened, mut rows) = (None::<(usize, u64)>, 0usize, 0u64);
    let mut bytes = Vec::with_capacity(LINE_LIMIT + 1);
    let mut number = 0u64;
    let limit = u64::try_from(LINE_LIMIT + 1).unwrap_or(u64::MAX);
    loop {
        bytes.clear();
        let taken = (&mut reader).take(limit).read_until(b'\n', &mut bytes);
        let taken = taken.map_err(|error| format!("the samples file cannot be read: {error}"))?;
        if taken == 0 {
            break;
        }
        number = number.saturating_add(1);
        let fault = |what: &str| format!("line {number} of the samples file: {what}");
        let Some(line) = bytes.strip_suffix(b"\n") else {
            return Err(fault(match taken > LINE_LIMIT {
                true => "a line above the limit",
                false => "a last line with no line feed",
            }));
        };
        let line = std::str::from_utf8(line).map_err(|_| fault("bytes that are not UTF-8"))?;
        let Some(held) = samples.as_mut() else {
            let header = header(line).ok_or_else(|| fault("a header of another form"))?;
            samples = Some(Samples {
                header,
                distinct: Default::default(),
                gets: 0,
                hit_us: Vec::new(),
                hit_bytes: 0,
                fills: 0,
                span_us: [0; 5],
            });
            continue;
        };
        if line.starts_with('{') {
            let found = boundary(line).ok_or_else(|| fault("a phase line of no known form"))?;
            match (found, open) {
                ((at, true, begin_us), None) if at == opened => {
                    (open, opened, rows) = (Some((at, begin_us)), opened + 1, 0);
                }
                ((_, true, _), None) => {
                    return Err(fault("a phase that opens out of the writer's order"));
                }
                ((_, true, _), Some(_)) => {
                    return Err(fault("a phase that opens inside a phase"));
                }
                ((at, false, end_us), Some((phase, begin_us))) if at == phase => {
                    let span_us = end_us.checked_sub(begin_us);
                    held.span_us[at] =
                        span_us.ok_or_else(|| fault("a phase that ends before it begins"))?;
                    open = None;
                }
                ((_, false, _), _) => {
                    return Err(fault("a closing line of a phase that is not open"));
                }
            }
            continue;
        }
        let row = row(line).ok_or_else(|| fault("a line of no known form"))?;
        let (at, _) = open.ok_or_else(|| fault("a row outside a phase"))?;
        rows += 1;
        if rows > ROW_LIMIT {
            return Err(fault("a phase with more rows than the limit"));
        }
        let (op, _, bytes, outcome) = row.kind;
        if op == "get" && matches!(PHASES.get(at), Some(&("load" | "refill"))) {
            return Err(fault("a get row in a phase that holds fills alone"));
        }
        held.fills += u64::from(at == LOAD && (op, outcome) == ("fill", "acked"));
        if at == SATURATION && op == "get" {
            held.gets += 1;
            if outcome == "hit" {
                let took = row.end_us.checked_sub(row.start_us);
                held.hit_us
                    .push(took.ok_or_else(|| fault("a row that ends before it starts"))?);
                let sum = held.hit_bytes.checked_add(bytes);
                let sum = sum.filter(|&sum| sum < u64::MAX);
                held.hit_bytes = sum.ok_or_else(|| {
                    fault("saturation hits of 18446744073709551615 bytes or more")
                })?;
            }
        }
        held.distinct[at].insert(row.kind);
    }
    match (samples, open) {
        (None, _) => Err("the samples file is empty".to_owned()),
        (Some(_), Some(_)) => Err(format!(
            "line {number} of the samples file: a phase still open at the end of the file"
        )),
        (Some(_), None) if opened < PHASES.len() => Err(format!(
            "the samples file ends after {opened} of its {} phases",
            PHASES.len()
        )),
        (Some(samples), None) => Ok(samples),
    }
}

pub(crate) fn nearest_rank(values: &mut [u64], percent: u8) -> Option<u64> {
    let rank = (values.len() as u128 * u128::from(percent)).div_ceil(100);
    let at = usize::try_from(rank).ok()?.checked_sub(1)?;
    (at < values.len()).then(|| *values.select_nth_unstable(at).1)
}
