//! [`read`] reads one samples file, the record of a measured run, and refuses the whole file on
//! its first fault with the number of the line that holds it.
//!
//! Line 1 is the header `{"form":1,"kind":K,"seed":S,"workload_sha256":H,"run":RUN}`. The phases
//! follow in the order of [`PHASES`], each opened by `{"phase":NAME,"begin_us":N}` (with
//! `"command_us":N` for `restart` and `refill`) and closed by `{"phase":NAME,"end_us":N}`. Between
//! the two stand rows `[intended_us,start_us,end_us,op,key,bytes,outcome]`. A read file holds each
//! phase at most once and closed. Every row it holds satisfies
//! `intended_us <= start_us <= end_us <= phase.end_us`. A valid file may end after any phase
//! closes.

use std::fmt;

use super::reader::{self, Fault, Value};
use super::sha256;

pub const FORM: u64 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhaseName {
    Load,
    Steady,
    Saturation,
    Restart,
    Refill,
}

/// The phases in the order a samples file holds them.
pub const PHASES: [PhaseName; 5] = [
    PhaseName::Load,
    PhaseName::Steady,
    PhaseName::Saturation,
    PhaseName::Restart,
    PhaseName::Refill,
];

impl PhaseName {
    pub fn word(self) -> &'static str {
        match self {
            PhaseName::Load => "load",
            PhaseName::Steady => "steady",
            PhaseName::Saturation => "saturation",
            PhaseName::Restart => "restart",
            PhaseName::Refill => "refill",
        }
    }

    /// Whether the phase's opening line holds `command_us`.
    fn commanded(self) -> bool {
        matches!(self, PhaseName::Restart | PhaseName::Refill)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Get,
    Fill,
}

/// A `get` reads `Hit`, `Miss`, `Refused` or `Error`; a `fill` reads `Acked`, `Refused` or
/// `Error`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Hit,
    Miss,
    Acked,
    Refused,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    Unreadable(Fault),
    Header,
    OutOfOrder,
    OpenedTwice,
    LeftOpen,
    NotOpen,
    RowOutside,
    Shape,
    Row,
    Order,
    PastEnd,
    EndBeforeBegin,
    NoLineFeed,
}

/// A refused file: the problem and the 1-based number of the line that holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    line: usize,
    problem: Problem,
}

impl Refusal {
    accessors!(copied { line: usize } borrowed { problem: Problem });
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: ", self.line)?;
        match &self.problem {
            Problem::Unreadable(fault) => write!(f, "{fault}"),
            Problem::Header => write!(f, "is not a samples header of form {FORM}"),
            Problem::OutOfOrder => write!(f, "opens a phase out of order"),
            Problem::OpenedTwice => write!(f, "opens a phase a second time"),
            Problem::LeftOpen => write!(f, "opens a phase the file leaves open"),
            Problem::NotOpen => write!(f, "closes a phase that is not open"),
            Problem::RowOutside => write!(f, "holds a row outside a phase"),
            Problem::Shape => write!(f, "is neither a phase line nor a row"),
            Problem::Row => write!(f, "is not a row of seven known values"),
            Problem::Order => write!(f, "has intended_us > start_us or start_us > end_us"),
            Problem::PastEnd => write!(f, "ends after its phase's end_us"),
            Problem::EndBeforeBegin => write!(f, "closes its phase before its begin_us"),
            Problem::NoLineFeed => write!(f, "ends with no line feed"),
        }
    }
}

impl std::error::Error for Refusal {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Header {
    kind: String,
    seed: u64,
    workload_sha256: String,
    run: String,
}

impl Header {
    accessors!(copied { seed: u64 } borrowed { kind: str, workload_sha256: str, run: str });
}

/// Timestamps use `CLOCK_MONOTONIC` microseconds; `bytes` counts object-body bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    intended_us: u64,
    start_us: u64,
    end_us: u64,
    op: Op,
    key: u64,
    bytes: u64,
    outcome: Outcome,
}

impl Row {
    accessors! {
        copied {
            intended_us: u64, start_us: u64, end_us: u64, op: Op, key: u64, bytes: u64,
            outcome: Outcome,
        }
        borrowed {}
    }
}

/// `command_us` contains a timestamp exactly when `name` is `restart` or `refill`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Phase {
    name: PhaseName,
    begin_us: u64,
    command_us: Option<u64>,
    end_us: u64,
    rows: Vec<Row>,
}

impl Phase {
    accessors! {
        copied { name: PhaseName, begin_us: u64, command_us: Option<u64>, end_us: u64 }
        borrowed { rows: [Row] }
    }
}

/// `phases` holds a prefix of [`PHASES`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Samples {
    header: Header,
    phases: Vec<Phase>,
}

impl Samples {
    accessors!(copied {} borrowed { header: Header, phases: [Phase] });
}

/// `records` stores `(end_us, line)` for each new maximum `end_us`, so the first row past the
/// phase's `end_us` is the first record past it.
struct Open {
    phase: Phase,
    line: usize,
    records: Vec<(u64, usize)>,
}

enum PhaseLine {
    Begin(PhaseName, u64, Option<u64>),
    End(PhaseName, u64),
}

pub fn read(bytes: &[u8]) -> Result<Samples, Refusal> {
    let mut header = None;
    let mut phases: Vec<Phase> = Vec::new();
    let mut open: Option<Open> = None;
    for (at, line) in bytes.split_inclusive(|&byte| byte == b'\n').enumerate() {
        let number = at + 1;
        let refuse = |problem| Refusal {
            line: number,
            problem,
        };
        let Some(body) = line.strip_suffix(b"\n") else {
            return Err(refuse(Problem::NoLineFeed));
        };
        let value = reader::parse(body).map_err(|fault| refuse(Problem::Unreadable(fault)))?;
        if header.is_none() {
            header = Some(header_line(&value).ok_or(refuse(Problem::Header))?);
            continue;
        }
        match &value {
            Value::Array(items) => {
                let Some(current) = open.as_mut() else {
                    return Err(refuse(Problem::RowOutside));
                };
                let row = row(items).ok_or(refuse(Problem::Row))?;
                if row.intended_us > row.start_us || row.start_us > row.end_us {
                    return Err(refuse(Problem::Order));
                }
                if current
                    .records
                    .last()
                    .is_none_or(|&(end, _)| row.end_us > end)
                {
                    current.records.push((row.end_us, number));
                }
                current.phase.rows.push(row);
            }
            Value::Object(members) => match phase_line(members).ok_or(refuse(Problem::Shape))? {
                PhaseLine::Begin(name, begin_us, command_us) => {
                    let current = open.as_ref().map(|current| current.phase.name);
                    if current == Some(name) || phases.iter().any(|phase| phase.name == name) {
                        return Err(refuse(Problem::OpenedTwice));
                    }
                    if current.is_some() || PHASES.get(phases.len()) != Some(&name) {
                        return Err(refuse(Problem::OutOfOrder));
                    }
                    let phase = Phase {
                        name,
                        begin_us,
                        command_us,
                        end_us: begin_us,
                        rows: Vec::new(),
                    };
                    open = Some(Open {
                        phase,
                        line: number,
                        records: Vec::new(),
                    });
                }
                PhaseLine::End(name, end_us) => {
                    let Some(mut current) = open.take_if(|current| current.phase.name == name)
                    else {
                        return Err(refuse(Problem::NotOpen));
                    };
                    if end_us < current.phase.begin_us {
                        return Err(refuse(Problem::EndBeforeBegin));
                    }
                    if let Some(&(_, line)) = current.records.iter().find(|&&(end, _)| end > end_us)
                    {
                        return Err(Refusal {
                            line,
                            problem: Problem::PastEnd,
                        });
                    }
                    current.phase.end_us = end_us;
                    phases.push(current.phase);
                }
            },
            _ => return Err(refuse(Problem::Shape)),
        }
    }
    let Some(header) = header else {
        return Err(Refusal {
            line: 1,
            problem: Problem::Header,
        });
    };
    if let Some(current) = open {
        return Err(Refusal {
            line: current.line,
            problem: Problem::LeftOpen,
        });
    }
    Ok(Samples { header, phases })
}

fn member<'v>(members: &'v [(String, Value)], key: &str) -> Option<&'v Value> {
    members
        .iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value)
}

fn integer(value: Option<&Value>) -> Option<u64> {
    match value? {
        Value::Integer(value) => Some(*value),
        _ => None,
    }
}

fn text(value: Option<&Value>) -> Option<&str> {
    match value? {
        Value::Text(text) => Some(text),
        _ => None,
    }
}

fn header_line(value: &Value) -> Option<Header> {
    let Value::Object(members) = value else {
        return None;
    };
    let digest = text(member(members, "workload_sha256"))?;
    let well_formed = members.len() == 5
        && integer(member(members, "form")) == Some(FORM)
        && sha256::is_hex(digest);
    if !well_formed {
        return None;
    }
    Some(Header {
        kind: text(member(members, "kind"))?.to_owned(),
        seed: integer(member(members, "seed"))?,
        workload_sha256: digest.to_owned(),
        run: text(member(members, "run"))?.to_owned(),
    })
}

fn phase_line(members: &[(String, Value)]) -> Option<PhaseLine> {
    let word = text(member(members, "phase"))?;
    let name = PHASES.into_iter().find(|name| name.word() == word)?;
    if let Some(end_us) = integer(member(members, "end_us")) {
        return (members.len() == 2).then_some(PhaseLine::End(name, end_us));
    }
    let begin_us = integer(member(members, "begin_us"))?;
    let command_us = match name.commanded() {
        true => Some(integer(member(members, "command_us"))?),
        false => None,
    };
    let keys = 2 + usize::from(command_us.is_some());
    (members.len() == keys).then_some(PhaseLine::Begin(name, begin_us, command_us))
}

fn row(items: &[Value]) -> Option<Row> {
    let [intended, start, end, op, key, bytes, outcome] = items else {
        return None;
    };
    let op = match text(Some(op))? {
        "get" => Op::Get,
        "fill" => Op::Fill,
        _ => return None,
    };
    let outcome = match (op, text(Some(outcome))?) {
        (Op::Get, "hit") => Outcome::Hit,
        (Op::Get, "miss") => Outcome::Miss,
        (Op::Fill, "acked") => Outcome::Acked,
        (_, "refused") => Outcome::Refused,
        (_, "error") => Outcome::Error,
        _ => return None,
    };
    Some(Row {
        intended_us: integer(Some(intended))?,
        start_us: integer(Some(start))?,
        end_us: integer(Some(end))?,
        op,
        key: integer(Some(key))?,
        bytes: integer(Some(bytes))?,
        outcome,
    })
}

#[cfg(test)]
#[path = "samples_tests.rs"]
mod tests;
