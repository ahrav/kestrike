use std::collections::BTreeSet;
use std::io::{BufRead, Read as _};

use crate::json;

pub(crate) const PHASES: [&str; 5] = ["load", "steady", "saturation", "restart", "refill"];

const LOAD: usize = 0;
const SATURATION: usize = 2;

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

/// `boundary` returns the index in [`PHASES`] of the phase that `line` opens (`true`) or closes (`false`).
fn boundary(line: &str) -> Option<(usize, bool)> {
    let value = json::parse(line).ok()?;
    let name = value.member("phase")?.text()?;
    let at = PHASES.iter().position(|phase| *phase == name)?;
    if let Ok([_, end]) = value.members(["phase", "end_us"]) {
        return end.whole().map(|_| (at, false));
    }
    if let Ok([_, begin]) = value.members(["phase", "begin_us"]) {
        return begin.whole().map(|_| (at, true));
    }
    let [_, begin, command] = value.members(["phase", "begin_us", "command_us"]).ok()?;
    begin.whole().and(command.whole()).map(|_| (at, true))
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
    /// `fills` counts the load's fill rows that read `acked`.
    pub(crate) fills: u64,
}

pub(crate) fn read(mut reader: impl BufRead) -> Result<Samples, String> {
    let mut samples: Option<Samples> = None;
    let (mut open, mut opened, mut rows) = (None::<usize>, 0usize, 0u64);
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
                fills: 0,
            });
            continue;
        };
        if line.starts_with('{') {
            let found = boundary(line).ok_or_else(|| fault("a phase line of no known form"))?;
            match (found, open) {
                ((at, true), None) if at == opened => {
                    (open, opened, rows) = (Some(at), opened + 1, 0);
                }
                ((_, true), None) => {
                    return Err(fault("a phase that opens out of the writer's order"));
                }
                ((_, true), Some(_)) => return Err(fault("a phase that opens inside a phase")),
                ((at, false), Some(held)) if at == held => open = None,
                ((_, false), _) => return Err(fault("a closing line of a phase that is not open")),
            }
            continue;
        }
        let row = row(line).ok_or_else(|| fault("a line of no known form"))?;
        let at = open.ok_or_else(|| fault("a row outside a phase"))?;
        rows += 1;
        if rows > ROW_LIMIT {
            return Err(fault("a phase with more rows than the limit"));
        }
        let (op, _, _, outcome) = row.kind;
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
