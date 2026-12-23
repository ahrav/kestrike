//! [`Samples::read`] rejects the entire samples file of a measured run at the first fault it
//! detects and reports the fault's line number. A row past its phase's `end_us` is detected at the
//! phase's closing line and reported at that row's line.
//!
//! Line 1 is the header `{"form":1,"kind":K,"seed":S,"workload_sha256":H,"run":RUN}`. The phases
//! follow in the order of [`PHASES`], each opened by `{"phase":NAME,"begin_us":N}` (with
//! `"command_us":N` for `restart` and `refill`) and closed by `{"phase":NAME,"end_us":N}`. Between
//! the two stand rows `[intended_us,start_us,end_us,op,key,bytes,outcome]`. Each JSON value starts
//! at the first byte of its line and ends immediately before the line feed. The reader accepts
//! JSON white space between tokens. Every line, the header and the phase lines included, holds at
//! most [`LINE_MAX_BYTES`] bytes ahead of its line feed, white space counted; the reader refuses a
//! longer line at its number before parsing it.
//!
//! A `get` has outcome `hit`, `miss`, `refused`, `error` or `mismatched`. A `fill`, an `invalidate` and a `replace`
//! each have outcome `acked`, `refused` or `error`, and an `invalidate` or a `replace` stands in `steady` or
//! `restart` alone. A `get` has outcome `mismatched` when its read returns a key,
//! version, split or bytes that differ from those for the row's key. A `get` has outcome `error`
//! when its read fails to complete. A file from a writer that predates `mismatched` can hold
//! `error` for a completed read of other bytes.
//!
//! All timestamps use the same monotonic clock. Each phase present in an accepted file appears
//! once and closes with `previous.end_us <= begin_us <= end_us`. A commanded phase satisfies
//! `previous.end_us <= begin_us <= command_us <= end_us`. Each row in a phase satisfies
//! `origin <= intended_us <= start_us <= end_us` and
//! `begin_us <= end_us <= phase.end_us`, where `origin` is `command_us` in a commanded phase and
//! `begin_us` in the others. A row of `load` or `refill` and a get of `saturation` have
//! `intended_us == start_us`. Each fill of `steady`, `saturation` or `restart` answers a get miss
//! of its key and `intended_us` in its phase that ended by the fill's `start_us`. A valid file may
//! end after any phase closes, and a header alone is a valid file.
//!
//! For one `key` and `intended_us` with `n` get misses in `steady`, `saturation` or `restart`, at
//! most `n` fills of that `key` and `intended_us` are valid in that phase. `load` and `refill` hold
//! fills alone, and [`Samples::read`] refuses a row whose `bytes` is 0.
//!
//! In `steady`, `saturation` and `restart`, at most one fill can consume a given get miss. In row
//! order, a fill consumes the get miss of its phase, `key` and `intended_us` that has the latest
//! `miss.end_us <= fill.start_us` among the misses that no fill in an earlier row has consumed, and
//! [`Samples::read`] refuses a fill for which no such miss remains.

use std::collections::{BTreeMap, HashMap};
use std::fmt;

use super::reader::{self, Fault, Value};
use super::sha256;

pub const FORM: u64 = 1;

pub const LINE_MAX_BYTES: usize = 4096;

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

    fn answers_misses(self) -> bool {
        matches!(
            self,
            PhaseName::Steady | PhaseName::Saturation | PhaseName::Restart
        )
    }

    fn closed_loop(self) -> bool {
        matches!(
            self,
            PhaseName::Load | PhaseName::Saturation | PhaseName::Refill
        )
    }

    /// A replay phase permits `invalidate` and `replace` rows.
    fn replays(self) -> bool {
        matches!(self, PhaseName::Steady | PhaseName::Restart)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Get,
    Fill,
    Invalidate,
    Replace,
}

/// A `get` reads `Hit`, `Miss`, `Refused`, `Error` or `Mismatched`; a `fill` reads `Acked`,
/// `Refused` or `Error`. A `get` reads `Mismatched` when its read returns a key, version, split
/// or bytes that differ from those for the row's key. A `get` reads `Error` when its read fails
/// to complete. A file from a writer that predates `Mismatched` can hold `Error` for a completed
/// read of other bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Hit,
    Miss,
    Acked,
    Refused,
    Error,
    Mismatched,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    Unreadable(Fault),
    Header,
    PhaseOrder,
    OpenedTwice,
    LeftOpen,
    NotOpen,
    RowOutside,
    Shape,
    Row,
    TimeOrder,
    PastEnd,
    BeforeBegin,
    EarlyIntent,
    LateStart,
    CloseBeforeBegin,
    UnansweredFill,
    BeforePrevious,
    CommandAfterEnd,
    CommandBeforeBegin,
    NoLineFeed,
    Space,
    LongLine,
    FillPhaseGet,
    MutationPhase,
}

impl Problem {
    fn at(self, line: usize) -> Refusal {
        Refusal {
            line,
            problem: self,
        }
    }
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
            Problem::PhaseOrder => write!(f, "opens a phase out of order"),
            Problem::OpenedTwice => write!(f, "opens a phase a second time"),
            Problem::LeftOpen => write!(f, "opens a phase the file leaves open"),
            Problem::NotOpen => write!(f, "closes a phase that is not open"),
            Problem::RowOutside => write!(f, "holds a row outside a phase"),
            Problem::Shape => write!(f, "is not a row or a phase line of the samples form"),
            Problem::Row => write!(f, "is not a row of seven known values with bytes above 0"),
            Problem::TimeOrder => write!(f, "has intended_us > start_us or start_us > end_us"),
            Problem::PastEnd => write!(f, "ends after its phase's end_us"),
            Problem::BeforeBegin => write!(f, "ends before its phase's begin_us"),
            Problem::EarlyIntent => {
                write!(
                    f,
                    "is intended before its phase's command_us, or begin_us without one"
                )
            }
            Problem::LateStart => write!(f, "starts a closed-loop request after its intended_us"),
            Problem::CloseBeforeBegin => write!(f, "closes its phase before its begin_us"),
            Problem::UnansweredFill => {
                write!(
                    f,
                    "is a fill with no unanswered get miss of its key and intended_us in its phase whose end_us is at most the fill's start_us"
                )
            }
            Problem::BeforePrevious => {
                write!(f, "holds a begin_us before the previous end_us")
            }
            Problem::CommandAfterEnd => write!(f, "holds a command_us after its phase's end_us"),
            Problem::CommandBeforeBegin => write!(f, "holds a command_us before its begin_us"),
            Problem::NoLineFeed => write!(f, "ends with no line feed"),
            Problem::Space => write!(f, "holds white space around its value"),
            Problem::LongLine => write!(f, "is longer than {LINE_MAX_BYTES} bytes"),
            Problem::FillPhaseGet => {
                write!(f, "holds a get in load or refill, which hold fills alone")
            }
            Problem::MutationPhase => {
                write!(
                    f,
                    "holds an invalidate or a replace outside steady and restart"
                )
            }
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

/// Timestamps use `CLOCK_MONOTONIC` microseconds. `bytes` is the size of the object's body and is
/// at least 1 in every row, including `get` misses.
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

/// In an open phase, row `i` appears on line `line + 1 + i`.
struct Open {
    phase: Phase,
    line: usize,
}

impl Samples {
    accessors!(copied {} borrowed { header: Header, phases: [Phase] });

    pub fn phase(&self, name: PhaseName) -> Option<&Phase> {
        self.phases.iter().find(|phase| phase.name == name)
    }

    /// A read file holds a prefix of [`PHASES`] and a well-formed header; the caller compares the
    /// header with its workload and decides what a missing phase means.
    pub fn read(bytes: &[u8]) -> Result<Samples, Refusal> {
        let mut lines = bytes.split_inclusive(|&byte| byte == b'\n');
        let first = lines.next().ok_or(Problem::Header.at(1))?;
        let header = header_line(&value(first, 1)?).ok_or(Problem::Header.at(1))?;
        let mut phases: Vec<Phase> = Vec::new();
        let mut open: Option<Open> = None;
        for (at, line) in lines.enumerate() {
            let number = at + 2;
            let refuse = |problem: Problem| problem.at(number);
            match value(line, number)? {
                Value::Array(items) => {
                    let Some(current) = open.as_mut() else {
                        return Err(refuse(Problem::RowOutside));
                    };
                    let row = row(&items).ok_or(refuse(Problem::Row))?;
                    if row.intended_us > row.start_us || row.start_us > row.end_us {
                        return Err(refuse(Problem::TimeOrder));
                    }
                    if row.end_us < current.phase.begin_us {
                        return Err(refuse(Problem::BeforeBegin));
                    }
                    let phase = &current.phase;
                    if row.intended_us < phase.command_us.unwrap_or(phase.begin_us) {
                        return Err(refuse(Problem::EarlyIntent));
                    }
                    let answers = row.op == Op::Fill && phase.name.answers_misses();
                    if phase.name.closed_loop() && !answers && row.intended_us != row.start_us {
                        return Err(refuse(Problem::LateStart));
                    }
                    if row.op == Op::Get && !phase.name.answers_misses() {
                        return Err(refuse(Problem::FillPhaseGet));
                    }
                    if matches!(row.op, Op::Invalidate | Op::Replace) && !phase.name.replays() {
                        return Err(refuse(Problem::MutationPhase));
                    }
                    current.phase.rows.push(row);
                }
                Value::Object(members) => {
                    match phase_line(&members).ok_or(refuse(Problem::Shape))? {
                        PhaseLine::Begin(name, begin_us, command_us) => {
                            let current = open.as_ref().map(|current| current.phase.name);
                            if current == Some(name) || phases.iter().any(|p| p.name == name) {
                                return Err(refuse(Problem::OpenedTwice));
                            }
                            if PHASES.get(phases.len()) != Some(&name) {
                                return Err(refuse(Problem::PhaseOrder));
                            }
                            if phases.last().is_some_and(|last| begin_us < last.end_us) {
                                return Err(refuse(Problem::BeforePrevious));
                            }
                            if command_us.is_some_and(|command| command < begin_us) {
                                return Err(refuse(Problem::CommandBeforeBegin));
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
                            });
                        }
                        PhaseLine::End(name, end_us) => {
                            let Some(mut current) =
                                open.take_if(|current| current.phase.name == name)
                            else {
                                return Err(refuse(Problem::NotOpen));
                            };
                            let rows = &current.phase.rows;
                            if let Some(at) = rows.iter().position(|row| row.end_us > end_us) {
                                return Err(Problem::PastEnd.at(current.line + 1 + at));
                            }
                            if end_us < current.phase.begin_us {
                                return Err(refuse(Problem::CloseBeforeBegin));
                            }
                            if current
                                .phase
                                .command_us
                                .is_some_and(|command| command > end_us)
                            {
                                return Err(Problem::CommandAfterEnd.at(current.line));
                            }
                            if let Some(at) = unanswered_fill(&current.phase) {
                                return Err(Problem::UnansweredFill.at(current.line + 1 + at));
                            }
                            current.phase.end_us = end_us;
                            phases.push(current.phase);
                        }
                    }
                }
                _ => return Err(refuse(Problem::Shape)),
            }
        }
        if let Some(current) = open {
            return Err(Problem::LeftOpen.at(current.line));
        }
        Ok(Samples { header, phases })
    }
}

enum PhaseLine {
    Begin(PhaseName, u64, Option<u64>),
    End(PhaseName, u64),
}

#[derive(Default)]
struct Misses {
    one: HashMap<(u64, u64), u64>,
    more: HashMap<(u64, u64), BTreeMap<u64, usize>>,
}

impl Misses {
    fn add(&mut self, pair: (u64, u64), end_us: u64) {
        if !self.more.contains_key(&pair) {
            let Some(first) = self.one.insert(pair, end_us) else {
                return;
            };
            self.more.insert(pair, BTreeMap::from([(first, 1)]));
        }
        *self
            .more
            .entry(pair)
            .or_default()
            .entry(end_us)
            .or_insert(0) += 1;
    }

    /// `Misses::take` removes one miss of `pair` with the greatest `end_us <= start_us` and returns
    /// `true` on success; it returns `false` when `pair` has no such miss.
    fn take(&mut self, pair: (u64, u64), start_us: u64) -> bool {
        let Some(ends) = self.more.get_mut(&pair) else {
            let ended = self.one.get(&pair).is_some_and(|end| *end <= start_us);
            if ended {
                self.one.remove(&pair);
            }
            return ended;
        };
        let Some((&end, left)) = ends.range_mut(..=start_us).next_back() else {
            return false;
        };
        *left -= 1;
        if *left == 0 {
            ends.remove(&end);
        }
        true
    }
}

/// In row order, each fill of `steady`, `saturation` or `restart` consumes one get miss with
/// matching `key` and `intended_us` and `miss.end_us <= fill.start_us`: the miss with the latest
/// `end_us` among those that no fill in an earlier row has consumed. `unanswered_fill` returns the
/// row index of the first fill for which no such miss remains.
fn unanswered_fill(phase: &Phase) -> Option<usize> {
    if !phase.name.answers_misses() || phase.rows.iter().all(|row| row.op != Op::Fill) {
        return None;
    }
    let answered = |row: &&Row| row.op == Op::Get && row.outcome == Outcome::Miss;
    let mut misses = Misses::default();
    for row in phase.rows.iter().filter(answered) {
        misses.add((row.key, row.intended_us), row.end_us);
    }
    phase.rows.iter().position(|row| {
        row.op == Op::Fill && !misses.take((row.key, row.intended_us), row.start_us)
    })
}

fn value(line: &[u8], number: usize) -> Result<Value, Refusal> {
    let refuse = |problem: Problem| problem.at(number);
    let ended = line.strip_suffix(b"\n");
    if ended.unwrap_or(line).len() > LINE_MAX_BYTES {
        return Err(refuse(Problem::LongLine));
    }
    let body = ended.ok_or(refuse(Problem::NoLineFeed))?;
    if body.trim_ascii() != body {
        return Err(refuse(Problem::Space));
    }
    reader::parse(body).map_err(|fault| refuse(Problem::Unreadable(fault)))
}

fn member<'v>(members: &'v [(String, Value)], key: &str) -> Option<&'v Value> {
    members
        .iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value)
}

fn integer(value: &Value) -> Option<u64> {
    match value {
        Value::Integer(value) => Some(*value),
        _ => None,
    }
}

fn text(value: &Value) -> Option<&str> {
    match value {
        Value::Text(text) => Some(text),
        _ => None,
    }
}

fn header_line(value: &Value) -> Option<Header> {
    let Value::Object(members) = value else {
        return None;
    };
    let field = |key| member(members, key);
    let digest = field("workload_sha256").and_then(text)?;
    let well_formed = members.len() == 5
        && field("form").and_then(integer) == Some(FORM)
        && sha256::is_hex(digest);
    if !well_formed {
        return None;
    }
    Some(Header {
        kind: field("kind").and_then(text)?.to_owned(),
        seed: field("seed").and_then(integer)?,
        workload_sha256: digest.to_owned(),
        run: field("run").and_then(text)?.to_owned(),
    })
}

fn phase_line(members: &[(String, Value)]) -> Option<PhaseLine> {
    let field = |key| member(members, key);
    let word = field("phase").and_then(text)?;
    let name = PHASES.into_iter().find(|name| name.word() == word)?;
    if let Some(end_us) = field("end_us").and_then(integer) {
        return (members.len() == 2).then_some(PhaseLine::End(name, end_us));
    }
    let begin_us = field("begin_us").and_then(integer)?;
    let command_us = match name.commanded() {
        true => Some(field("command_us").and_then(integer)?),
        false => None,
    };
    let keys = 2 + usize::from(command_us.is_some());
    (members.len() == keys).then_some(PhaseLine::Begin(name, begin_us, command_us))
}

fn row(items: &[Value]) -> Option<Row> {
    let [intended, start, end, op, key, bytes, outcome] = items else {
        return None;
    };
    let op = match text(op)? {
        "get" => Op::Get,
        "fill" => Op::Fill,
        "invalidate" => Op::Invalidate,
        "replace" => Op::Replace,
        _ => return None,
    };
    let outcome = match (op, text(outcome)?) {
        (Op::Get, "hit") => Outcome::Hit,
        (Op::Get, "miss") => Outcome::Miss,
        (Op::Fill | Op::Invalidate | Op::Replace, "acked") => Outcome::Acked,
        (_, "refused") => Outcome::Refused,
        (_, "error") => Outcome::Error,
        (Op::Get, "mismatched") => Outcome::Mismatched,
        _ => return None,
    };
    Some(Row {
        intended_us: integer(intended)?,
        start_us: integer(start)?,
        end_us: integer(end)?,
        op,
        key: integer(key)?,
        bytes: integer(bytes).filter(|&bytes| bytes > 0)?,
        outcome,
    })
}

#[cfg(test)]
#[path = "samples_tests.rs"]
mod tests;
