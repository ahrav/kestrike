//! `Composed::read` parses the text of a `cell-composed` file: one run line, then for each phase its rows and its phase line.

use crate::measure::reader::{self, Value};
use crate::measure::samples::{PHASES, PhaseName};
use crate::measure::sha256;

pub const FORM: u64 = 1;
pub const WORDS: [&str; 4] = ["get", "fill", "invalidate", "replace"];
pub const OUTCOMES: [&str; 6] = ["hit", "miss", "acked", "refused", "error", "mismatched"];
pub const ACKED: usize = 2;
pub const REFUSED: usize = 3;
/// A phase line of a run under the planned owner's turn holds this member beside the fourteen: the count of its claims that found no free run.
const WAITS: &str = "waits";
const RESULTS: [&str; 8] = [
    "open",
    "closed",
    "NotLive",
    "NotConfigured",
    "BudgetExhausted",
    "Contended",
    "Poisoned",
    "Close",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub run: String,
    pub kind: String,
    pub seed: u64,
    pub workload_sha256: String,
    pub retired_units: u64,
    pub reserve_units: u64,
    pub low_units: u64,
    pub attach_budget_bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub line: usize,
    pub intended_us: u64,
    pub start_us: u64,
    pub end_us: u64,
    pub replace: bool,
    pub key: u64,
    pub bytes: u64,
    pub outcome: usize,
}

pub const LINE_MAX: usize = 1 << 16;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Phase {
    pub name: PhaseName,
    pub open: u64,
    pub rows: Vec<Row>,
    pub issued: [u64; 4],
    pub ended: [[u64; 6]; 4],
    pub history: u64,
    pub held: u64,
    pub absent: u64,
    pub evicted: u64,
    pub writes_failed: u64,
    pub restarted: u64,
    pub refused: u64,
    pub revoked: u64,
    pub maintain_us: u64,
    pub elapsed_us: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sealed {
    pub bytes: usize,
    pub composed_sha256: String,
    pub samples_sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Composed {
    pub run: Run,
    pub phases: Vec<Phase>,
    pub sealed: Sealed,
}

fn exactly<'v, const N: usize>(value: &'v Value, keys: [&str; N]) -> Option<[&'v Value; N]> {
    let Value::Object(members) = value else {
        return None;
    };
    if members.len() != N {
        return None;
    }
    let mut found = [&Value::Null; N];
    for (at, key) in keys.iter().enumerate() {
        found[at] = &members.iter().find(|(name, _)| name == key)?.1;
    }
    Some(found)
}

fn number(value: &Value) -> Option<u64> {
    match value {
        Value::Integer(number) => Some(*number),
        _ => None,
    }
}

fn text(value: &Value) -> Option<&str> {
    match value {
        Value::Text(text) => Some(text),
        _ => None,
    }
}

fn counts<const N: usize>(value: &Value, keys: [&str; N]) -> Option<[u64; N]> {
    let found = exactly(value, keys)?;
    let mut read = [0; N];
    for (at, value) in found.iter().enumerate() {
        read[at] = number(value)?;
    }
    Some(read)
}

fn run(value: &Value) -> Option<Run> {
    let [form, run, kind, seed, digest, retired, reserve, low, budget] = exactly(
        value,
        [
            "form",
            "run",
            "kind",
            "seed",
            "workload_sha256",
            "retired_units",
            "reserve_units",
            "low_units",
            "attach_budget_bytes",
        ],
    )?;
    let digest = text(digest).filter(|digest| sha256::is_hex(digest))?;
    (number(form)? == FORM).then_some(())?;
    Some(Run {
        run: text(run)?.to_owned(),
        kind: text(kind)?.to_owned(),
        seed: number(seed)?,
        workload_sha256: digest.to_owned(),
        retired_units: number(retired)?,
        reserve_units: number(reserve)?,
        low_units: number(low)?,
        attach_budget_bytes: number(budget)?,
    })
}

fn row(items: &[Value]) -> Option<Row> {
    let [intended, start, end, word, key, bytes, outcome] = items else {
        return None;
    };
    let (intended_us, start_us, end_us) = (number(intended)?, number(start)?, number(end)?);
    let replace = match text(word)? {
        "replace" => true,
        "invalidate" => false,
        _ => return None,
    };
    let outcome = text(outcome).filter(|word| ["acked", "refused", "error"].contains(word))?;
    let outcome = OUTCOMES.iter().position(|word| *word == outcome)?;
    (intended_us <= start_us && start_us <= end_us).then_some(Row {
        line: 0,
        intended_us,
        start_us,
        end_us,
        replace,
        key: number(key)?,
        bytes: number(bytes)?,
        outcome,
    })
}

fn phase(value: &Value, rows: Vec<Row>) -> Option<Phase> {
    let keys = [
        "phase",
        "open",
        "rows",
        "issued",
        "ended",
        "refused",
        "history",
        "held",
        "absent",
        "restarted",
        "evicted",
        "writes_failed",
        "maintained",
        "elapsed_us",
    ];
    let mut waited = [WAITS; 15];
    waited[..14].copy_from_slice(&keys);
    let read = match exactly(value, keys) {
        Some(read) => read,
        None => {
            let read = exactly(value, waited)?;
            number(read[14])?;
            std::array::from_fn(|at| read[at])
        }
    };
    let [
        name,
        open,
        count,
        issued,
        ended,
        refused,
        history,
        held,
        absent,
        restarted,
        evicted,
        writes_failed,
        maintained,
        elapsed,
    ] = read;
    let name = text(name)?;
    let name = *PHASES.iter().find(|phase| phase.word() == name)?;
    (number(count)? == rows.len() as u64).then_some(())?;
    let by_word = exactly(ended, WORDS)?;
    let mut by_outcome = [[0u64; 6]; 4];
    for (at, outcomes) in by_word.iter().enumerate() {
        by_outcome[at] = counts(outcomes, OUTCOMES)?;
    }
    let Value::Object(causes) = refused else {
        return None;
    };
    let (mut revoked, mut caused) = (0, 0u64);
    for (cause, times) in causes {
        let times = number(times)?;
        caused = caused.checked_add(times)?;
        if cause == "revoked" {
            revoked = times;
        }
    }
    let Value::Object(results) = maintained else {
        return None;
    };
    let mut maintain_us = 0u64;
    for (label, result) in results {
        let [calls, us] = counts(result, ["calls", "us"])?;
        (RESULTS.contains(&label.as_str()) && calls > 0).then_some(())?;
        maintain_us = maintain_us.checked_add(us)?;
    }
    let elapsed_us = match elapsed {
        Value::Null => None,
        value => Some(number(value)?),
    };
    Some(Phase {
        name,
        open: number(open)?,
        rows,
        issued: counts(issued, WORDS)?,
        ended: by_outcome,
        history: number(history)?,
        held: number(held)?,
        absent: number(absent)?,
        evicted: number(evicted)?,
        writes_failed: number(writes_failed)?,
        restarted: number(restarted)?,
        refused: caused,
        revoked,
        maintain_us,
        elapsed_us,
    })
}

impl Composed {
    /// `read` reports a malformed line `n` as `line n`. Phases follow [`PHASES`] order, and the file ends with a line feed after the final phase line.
    pub fn read(bytes: &[u8]) -> Result<Composed, String> {
        let refuse = |number: usize| format!("line {number}");
        let value = |line: &[u8], number: usize| {
            let body = line.strip_suffix(b"\n").ok_or_else(|| refuse(number))?;
            if body.len() > LINE_MAX {
                return Err(format!("line {number} holds more than {LINE_MAX} bytes"));
            }
            reader::parse(body).map_err(|_| refuse(number))
        };
        let last = bytes.strip_suffix(b"\n").unwrap_or(bytes);
        let ahead = last
            .iter()
            .rposition(|&byte| byte == b'\n')
            .map_or(0, |at| at + 1);
        let unsealed = || "the last line states no digests".to_owned();
        let hex = |value: &Value| {
            text(value)
                .filter(|hex| sha256::is_hex(hex))
                .map(str::to_owned)
        };
        let stated = value(&bytes[ahead..], 0).map_err(|_| unsealed())?;
        let [composed, samples] =
            exactly(&stated, ["composed_sha256", "samples_sha256"]).ok_or_else(unsealed)?;
        let sealed = Sealed {
            bytes: ahead,
            composed_sha256: hex(composed).ok_or_else(unsealed)?,
            samples_sha256: hex(samples).ok_or_else(unsealed)?,
        };
        let mut lines = bytes[..ahead].split_inclusive(|&byte| byte == b'\n');
        let first = lines.next().ok_or_else(|| refuse(1))?;
        let run = run(&value(first, 1)?).ok_or_else(|| refuse(1))?;
        let (mut phases, mut rows) = (Vec::new(), Vec::new());
        for (at, line) in lines.enumerate() {
            let number = at + 2;
            match value(line, number)? {
                Value::Array(items) => rows.push(Row {
                    line: number,
                    ..row(&items).ok_or_else(|| refuse(number))?
                }),
                read => {
                    let read = phase(&read, std::mem::take(&mut rows));
                    let read = read.ok_or_else(|| refuse(number))?;
                    if PHASES.get(phases.len()) != Some(&read.name) {
                        return Err(format!("line {number}: the phase stands out of its order"));
                    }
                    phases.push(read);
                }
            }
        }
        match rows.is_empty() {
            true => Ok(Composed {
                run,
                phases,
                sealed,
            }),
            false => Err("a row stands behind the last phase line".to_owned()),
        }
    }
}

#[cfg(test)]
#[path = "third_tests.rs"]
mod tests;
