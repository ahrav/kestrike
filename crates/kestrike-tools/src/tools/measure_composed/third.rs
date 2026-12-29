//! `Composed::read` parses a `cell-composed` file, which starts with a run line and ends with a line containing both digests. Each sampled phase's rows precede its phase line. Each fills phase occupies one line: `fills-load` immediately follows the load phase line, and `fills-reads` immediately follows the saturation phase line.

use crate::measure::reader::{self, Value};
use crate::measure::samples::{PHASES, PhaseName};
use crate::measure::sha256;

pub const FORM: u64 = 1;
pub const WORDS: [&str; 4] = ["get", "fill", "invalidate", "replace"];
pub const OUTCOMES: [&str; 6] = ["hit", "miss", "acked", "refused", "error", "mismatched"];
pub const ACKED: usize = 2;
pub const REFUSED: usize = 3;
/// A phase line of a run under the planned owner's turn holds this member beside its others: the count of its claims that found no free run.
const WAITS: &str = "waits";
/// A phase line that holds `waits` may hold this member as well: the count of its starts that found every fill record held.
const RECORD_WAITS: &str = "record_waits";
/// A phase line that holds `waits` may hold this member as well: the count of its gets that missed a key the tape means held.
const UNMEANT_MISSES: &str = "unmeant_misses";
/// `CAUSES` lists the refusal causes a phase line may name: the words a run counts a refusal under, and the three calls of a start with each error of that call.
pub const CAUSES: [&str; 44] = [
    "read",
    "invalidate",
    "publication",
    "revoked",
    "unrepeated",
    "staged",
    "admission",
    "class",
    "run wait",
    "puts",
    "journal queue",
    "journal certificate",
    "journal capacity",
    "journal unread",
    "lookup Missing",
    "lookup Expired",
    "lookup Contended",
    "lookup LeaseLimit",
    "lookup RetainLimit",
    "lookup ClockUnavailable",
    "lookup Closed",
    "begin NoIndex",
    "begin Closed",
    "begin BudgetExhausted",
    "begin Contended",
    "begin InProgress",
    "begin FillSlotsFull",
    "begin AttemptExhausted",
    "begin Corrupt",
    "reserve Withdrawn",
    "reserve TornDown",
    "reserve Layout",
    "reserve Closed",
    "reserve Bootstrapping",
    "reserve BudgetExhausted",
    "reserve Contended",
    "reserve ObjectSlotsFull",
    "reserve PayloadFull",
    "reserve CleanReserve",
    "reserve RetiredPressure",
    "reserve Superseded",
    "reserve Corrupt",
    "reserve IndexFull",
    "reserve LeaseLimit",
];
/// `PRESSURES` lists refusal causes as named on fills phase lines. The last two are a run's under the planned owner's turn: a fill that waited the plan's run wait for a free run, and a begin that found each fill record of its shard taken until the turn's maintenance call returns one.
pub const PRESSURES: [&str; 11] = [
    "reserve CleanReserve",
    "reserve PayloadFull",
    "reserve ObjectSlotsFull",
    "reserve RetiredPressure",
    "unrepeated",
    "journal queue",
    "journal certificate",
    "journal capacity",
    "journal unread",
    "run wait",
    "begin FillSlotsFull",
];
const KEYS: [&str; 14] = [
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
const FILLS_KEYS: [&str; 15] = [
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
    "fill_bytes",
];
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
    pub causes: Vec<(String, u64)>,
    pub maintain_us: u64,
    pub elapsed_us: Option<u64>,
    /// The line's `waits`, `record_waits` and `unmeant_misses`, each `None` where the line holds no such member.
    pub waits: [Option<u64>; 3],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FillsName {
    Load,
    /// The phase that fills each key of the population once more behind `fills-load`.
    Back,
    Reads,
}

impl FillsName {
    pub fn word(self) -> &'static str {
        match self {
            FillsName::Load => "fills-load",
            FillsName::Back => "fills-back",
            FillsName::Reads => "fills-reads",
        }
    }

    pub fn behind(self) -> PhaseName {
        match self {
            FillsName::Load | FillsName::Back => PhaseName::Load,
            FillsName::Reads => PhaseName::Saturation,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fills {
    pub name: FillsName,
    pub issued: u64,
    pub acked: u64,
    pub refused: u64,
    pub restarted: u64,
    pub caused: u64,
    pub causes: Vec<(String, u64)>,
    pub evicted: u64,
    pub writes_failed: u64,
    pub maintain_us: u64,
    pub fill_bytes: u64,
    pub elapsed_us: Option<u64>,
    /// The line's `waits`, `record_waits` and `unmeant_misses`, as [`Phase::waits`] holds them.
    pub waits: [Option<u64>; 3],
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
    pub fills: Vec<Fills>,
    pub sealed: Sealed,
}

impl Composed {
    /// Whether the file's phase lines state `waits`, which every line of a file does or none.
    pub fn waited(&self) -> bool {
        let sampled = self.phases.iter().map(|phase| phase.waits);
        let mut lines = sampled.chain(self.fills.iter().map(|fills| fills.waits));
        lines.any(|waits| waits[0].is_some())
    }
}

pub(super) fn exactly<'v, const N: usize>(
    value: &'v Value,
    keys: [&str; N],
) -> Option<[&'v Value; N]> {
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

pub(super) fn number(value: &Value) -> Option<u64> {
    match value {
        Value::Integer(number) => Some(*number),
        _ => None,
    }
}

pub(super) fn text(value: &Value) -> Option<&str> {
    match value {
        Value::Text(text) => Some(text),
        _ => None,
    }
}

pub(super) fn counts<const N: usize>(value: &Value, keys: [&str; N]) -> Option<[u64; N]> {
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

fn fills_line(name: FillsName, read: Phase, fill_bytes: u64) -> Option<Fills> {
    let [gets, filled, invalidates, replaces] = read.ended;
    let [hit, miss, acked, refused, error, mismatched] = filled;
    let others = [gets, invalidates, replaces].concat();
    let zeros = [read.open, read.history, read.held, read.absent];
    let unissued = [read.issued[0], read.issued[2], read.issued[3]];
    let ended = [hit, miss, error, mismatched];
    let mut zero = others.iter().chain(&zeros).chain(&unissued).chain(&ended);
    (read.rows.is_empty() && zero.all(|&count| count == 0)).then_some(Fills {
        name,
        issued: read.issued[1],
        acked,
        refused,
        restarted: read.restarted,
        caused: read.refused,
        causes: read.causes,
        evicted: read.evicted,
        writes_failed: read.writes_failed,
        maintain_us: read.maintain_us,
        fill_bytes,
        elapsed_us: read.elapsed_us,
        waits: read.waits,
    })
}

fn phase(value: &Value, rows: Vec<Row>) -> Option<(Phase, Option<(FillsName, u64)>)> {
    let Value::Object(members) = value else {
        return None;
    };
    let (mut waits, mut others) = ([None; 3], members.clone());
    for (held, key) in waits.iter_mut().zip([WAITS, RECORD_WAITS, UNMEANT_MISSES]) {
        if let Some(at) = others.iter().position(|(name, _)| name == key) {
            *held = Some(number(&others.remove(at).1)?);
        }
    }
    (waits[0].is_some() || waits[1..].iter().all(Option::is_none)).then_some(())?;
    let unwaited = Value::Object(others);
    let value = &unwaited;
    let Value::Object(members) = value else {
        return None;
    };
    let named = members.iter().find(|(key, _)| key == "phase");
    let named = text(&named?.1)?;
    let of_fills = [FillsName::Load, FillsName::Back, FillsName::Reads]
        .into_iter()
        .find(|fills| fills.word() == named);
    let (common, fill_bytes) = match of_fills {
        Some(_) => {
            let [common @ .., bytes] = exactly(value, FILLS_KEYS)?;
            (common, Some(number(bytes)?))
        }
        None => (exactly(value, KEYS)?, None),
    };
    let [
        _,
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
    ] = common;
    let sampled = of_fills.map_or(named, |fills| fills.behind().word());
    let name = *PHASES.iter().find(|phase| phase.word() == sampled)?;
    (number(count)? == rows.len() as u64).then_some(())?;
    let by_word = exactly(ended, WORDS)?;
    let mut by_outcome = [[0u64; 6]; 4];
    for (at, outcomes) in by_word.iter().enumerate() {
        by_outcome[at] = counts(outcomes, OUTCOMES)?;
    }
    // An unmeant miss is a get that ended miss, so the count stays within the line's missed gets.
    waits[2]
        .is_none_or(|unmeant| unmeant <= by_outcome[0][1])
        .then_some(())?;
    let Value::Object(causes) = refused else {
        return None;
    };
    let (mut revoked, mut caused) = (0, 0u64);
    let mut by_cause = Vec::with_capacity(causes.len());
    for (cause, times) in causes {
        let times = number(times)?;
        caused = caused.checked_add(times)?;
        if cause == "revoked" {
            revoked = times;
        }
        by_cause.push((cause.clone(), times));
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
    let read = Phase {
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
        causes: by_cause,
        maintain_us,
        elapsed_us,
        waits,
    };
    Some((read, of_fills.zip(fill_bytes)))
}

impl Composed {
    /// `read` requires sampled phases to follow [`PHASES`] order. It accepts each fills name at most once and only when [`FillsName::behind`] matches the most recent sampled phase, and `fills-back` only directly behind `fills-load`. For an ordering violation on line `n`, the error starts with `line n:`.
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
        let (mut phases, mut fills, mut rows) = (Vec::new(), Vec::<Fills>::new(), Vec::new());
        let mut form: Option<[bool; 3]> = None;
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
                    let stated = read.0.waits.map(|waits| waits.is_some());
                    if *form.get_or_insert(stated) != stated {
                        return Err(format!(
                            "line {number}: the phase line states waits, record_waits or unmeant_misses where a phase line ahead of it states none, or none where one does: a file holds the phase lines of one turn"
                        ));
                    }
                    let placed = match read {
                        (read, None) => {
                            let placed = PHASES.get(phases.len()) == Some(&read.name);
                            phases.push(read);
                            placed
                        }
                        (read, Some((name, bytes))) => {
                            let read =
                                fills_line(name, read, bytes).ok_or_else(|| refuse(number))?;
                            let last = phases.last().map(|phase| phase.name);
                            let first = fills.iter().all(|fills| fills.name != name);
                            let ahead = fills.last().map(|fills| fills.name);
                            let led = name != FillsName::Back || ahead == Some(FillsName::Load);
                            let placed = first && led && last == Some(name.behind());
                            fills.push(read);
                            placed
                        }
                    };
                    if !placed {
                        return Err(format!("line {number}: the phase stands out of its order"));
                    }
                }
            }
        }
        match rows.is_empty() {
            true => Ok(Composed {
                run,
                phases,
                fills,
                sealed,
            }),
            false => Err("a row stands behind the last phase line".to_owned()),
        }
    }
}

#[cfg(test)]
#[path = "third_tests.rs"]
mod tests;
