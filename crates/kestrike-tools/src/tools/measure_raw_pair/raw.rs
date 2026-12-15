//! [`Opened::open`] reads a raw samples file's header and [`Opened::read`] its five parts, and each refuses the
//! file at the first line that differs from the workload, from the tape of its seed or from the file's form.
//!
//! Line 1 is `{"raw":WHICH,"kind":K,"seed":S,"workload_sha256":H,"built_from":C,"facts":{...}}`. Five parts follow
//! in the order of [`Which::parts`], each opened by `{"part":NAME,"depth":D,"begin_us":N}` and closed by
//! `{"part":NAME,"end_us":N}` around its rows `[intended_us,start_us,end_us,op,class,outcome]`. Every line holds
//! at most [`LINE_MAX_BYTES`] bytes ahead of its line feed, and a part at most `bounds::COUNT_MAX` rows.
//!
//! What an accepted file holds:
//!
//! - The header names the workload's kind and digest, one of its seeds and a commit of 40 lowercase hexadecimal
//!   digits, and its `facts` follow the ceiling run's derivation: the volume's block is a power of two from 512
//!   to 4,096 bytes, its largest transfer a multiple of 4,096 bytes up to 256 KiB, and its `large_commands` the
//!   commands of the longest object at that block and transfer; the wire's `data_datagrams` are each class's
//!   `ceil((body + metadata) / 8192)`.
//! - `open` has depth 0 and holds the open section's first `rate * steady_s` rows: row `i` is intended at the
//!   part's begin plus the tape's offset, and carries the tape row's operation and class.
//! - The rate parts have the depths 1 and `concurrency`, run for `saturation_s` or longer, and hold their one
//!   operation over the classes of their tape section in order, from its first row again behind its last; each
//!   row is intended at its start.
//! - Parts follow each other in time, and each row satisfies
//!   `begin_us <= intended_us <= start_us <= end_us <= part.end_us`.

use std::fmt;
use std::io::{BufRead, Read};

use super::schedule::Schedule;
use crate::measure::bounds::COUNT_MAX;
use crate::measure::reader::{self, Value};
use crate::measure::workload::Workload;

pub const LINE_MAX_BYTES: usize = 4096;

/// The payload of a DATA datagram and the unit a command starts at, in bytes.
const DATA_BYTES: u64 = 8192;
const UNIT_BYTES: u64 = 4096;
/// The driver's largest command, in bytes.
const COMMAND_MAX_BYTES: u64 = 256 << 10;

/// Which half of the ceiling run a file holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    Volume,
    Wire,
}

impl Which {
    pub fn word(self) -> &'static str {
        match self {
            Which::Volume => "volume",
            Which::Wire => "wire",
        }
    }

    /// The parts in the file's order: the open part, then the rate parts of the operation on a key of the
    /// population at depth 1 and at the concurrency, then those of the operation on a key above it.
    pub fn parts(self) -> [&'static str; 5] {
        match self {
            Which::Volume => ["open", "read-1", "read", "write-1", "write"],
            Which::Wire => ["open", "hit-1", "hit", "fill-1", "fill"],
        }
    }

    /// The operation on a key of the population and the operation on a key above it.
    pub fn ops(self) -> [&'static str; 2] {
        match self {
            Which::Volume => ["read", "write"],
            Which::Wire => ["hit", "fill"],
        }
    }

    /// The outcome of a row that counts for no measure.
    pub fn failed(self) -> &'static str {
        match self {
            Which::Volume => "error",
            Which::Wire => "lost",
        }
    }
}

/// A refused file: the line and what it holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused {
    pub line: usize,
    pub reason: String,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.reason)
    }
}

/// One row: its end, its latency from its intended send, its class, whether its key stands above the population
/// and whether its outcome is `ok`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sample {
    pub end_us: u64,
    pub latency_us: u32,
    pub class: u8,
    pub above: bool,
    pub ok: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    pub depth: u64,
    pub begin_us: u64,
    pub end_us: u64,
    pub samples: Vec<Sample>,
}

/// An accepted file: its header as written and its five parts in the file's order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Raw {
    pub which: Which,
    pub header: String,
    pub parts: Vec<Part>,
}

impl Raw {
    /// The part that follows the tape's open section.
    pub fn open(&self) -> &Part {
        &self.parts[0]
    }

    /// The rate part at depth `concurrency` of the operation for a key above the population, as `above` says,
    /// or below it.
    pub fn rate(&self, above: bool) -> &Part {
        &self.parts[if above { 4 } else { 2 }]
    }
}

/// The span in which a rate part holds its depth, in microseconds: the workload's `saturation_s`.
pub fn saturation_us(workload: &Workload) -> u64 {
    workload.saturation_s() * 1_000_000
}

/// The file's lines, each read into one buffer and refused above [`LINE_MAX_BYTES`] before it is parsed.
struct Lines<R> {
    source: R,
    at: usize,
    line: Vec<u8>,
}

impl<R: BufRead> Lines<R> {
    fn refused(&self, reason: impl Into<String>) -> Refused {
        Refused {
            line: self.at,
            reason: reason.into(),
        }
    }

    /// The next line without its line feed, or `None` at the file's end.
    fn next(&mut self) -> Result<Option<&str>, Refused> {
        self.line.clear();
        let mut bounded = Read::take(&mut self.source, LINE_MAX_BYTES as u64 + 1);
        let read = bounded.read_until(b'\n', &mut self.line);
        self.at += 1;
        match read {
            Err(error) => return Err(self.refused(format!("is not read: {error}"))),
            Ok(0) => return Ok(None),
            Ok(_) => {}
        }
        if self.line.pop() != Some(b'\n') {
            let reason = match self.line.len() < LINE_MAX_BYTES {
                true => "ends with no line feed".to_owned(),
                false => format!("holds more than {LINE_MAX_BYTES} bytes"),
            };
            return Err(self.refused(reason));
        }
        match std::str::from_utf8(&self.line) {
            Ok(line) => Ok(Some(line)),
            Err(_) => Err(Refused {
                line: self.at,
                reason: "is not UTF-8".to_owned(),
            }),
        }
    }

    /// The next line as one JSON value, or `None` at the file's end.
    fn value(&mut self) -> Result<Option<Value>, Refused> {
        let Some(line) = self.next()? else {
            return Ok(None);
        };
        let parsed = reader::parse(line.as_bytes());
        parsed.map(Some).map_err(|fault| Refused {
            line: self.at,
            reason: format!("is no JSON value: {fault}"),
        })
    }
}

/// The members of `value` under `keys`, where `value` is an object of exactly those members.
fn members<'v, const N: usize>(value: &'v Value, keys: [&str; N]) -> Option<[&'v Value; N]> {
    let Value::Object(held) = value else {
        return None;
    };
    let found = |key: &str| {
        held.iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value)
    };
    let values: Vec<&Value> = keys.iter().filter_map(|key| found(key)).collect();
    (held.len() == N)
        .then_some(values)
        .and_then(|values| values.try_into().ok())
}

fn integer(value: &Value) -> Option<u64> {
    match value {
        Value::Integer(number) => Some(*number),
        _ => None,
    }
}

fn word(value: &Value) -> Option<&str> {
    match value {
        Value::Text(text) => Some(text),
        _ => None,
    }
}

/// Each class's object bytes, body and metadata, or `None` where a class's sum passes `u64`.
fn totals(workload: &Workload) -> Option<Vec<u64>> {
    let sizes = workload
        .object_bytes()
        .iter()
        .zip(workload.metadata_bytes());
    sizes
        .map(|(body, metadata)| body.checked_add(*metadata))
        .collect()
}

/// Checks a header's `facts` against the ceiling run's derivation for `workload`.
fn facts(which: Which, facts: &Value, workload: &Workload) -> Result<(), String> {
    let unrounded = "belongs to a workload with an object too long to round";
    let totals = totals(workload).ok_or(unrounded)?;
    match which {
        Which::Volume => {
            let keys = ["sector_bytes", "transfer_bytes", "large_commands"];
            let held = members(facts, keys).map(|values| values.map(integer));
            let Some([Some(sector), Some(transfer), Some(commands)]) = held else {
                return Err("holds other facts than the volume's three".to_owned());
            };
            if !sector.is_power_of_two() || !(512..=UNIT_BYTES).contains(&sector) {
                return Err(format!("states a block of {sector} bytes"));
            }
            let whole = transfer.is_multiple_of(UNIT_BYTES);
            if !whole || !(UNIT_BYTES..=COMMAND_MAX_BYTES).contains(&transfer) {
                return Err(format!("states a largest transfer of {transfer} bytes"));
            }
            let rounded = totals
                .iter()
                .map(|total| total.checked_next_multiple_of(sector));
            let rounded = rounded.collect::<Option<Vec<u64>>>().ok_or(unrounded)?;
            let derived = rounded.into_iter().max().unwrap_or(0).div_ceil(transfer);
            match commands == derived {
                true => Ok(()),
                false => Err(format!(
                    "states {commands} commands for the longest object, and the derivation gives {derived}"
                )),
            }
        }
        Which::Wire => {
            let stated = match members(facts, ["data_datagrams"]) {
                Some([Value::Array(counts)]) => counts.iter().map(integer).collect(),
                _ => None,
            };
            let Some(stated): Option<Vec<u64>> = stated else {
                return Err("holds other facts than the wire's datagram counts".to_owned());
            };
            let derived: Vec<u64> = totals
                .iter()
                .map(|total| total.div_ceil(DATA_BYTES))
                .collect();
            match stated == derived {
                true => Ok(()),
                false => Err(format!(
                    "states the DATA datagrams {stated:?}, and the derivation gives {derived:?}"
                )),
            }
        }
    }
}

/// Checks a header line against `workload` and returns its seed and its commit.
fn head(which: Which, header: &Value, workload: &Workload) -> Result<(u64, String), String> {
    let keys = [
        "raw",
        "kind",
        "seed",
        "workload_sha256",
        "built_from",
        "facts",
    ];
    let Some([raw, kind, seed, digest, built, stated]) = members(header, keys) else {
        return Err("is no header of a raw samples file".to_owned());
    };
    if word(raw) != Some(which.word()) {
        return Err(format!("is no header of the {}'s samples", which.word()));
    }
    if word(kind) != Some(workload.kind()) {
        return Err("names another kind than the workload's".to_owned());
    }
    if word(digest) != Some(workload.sha256()) {
        return Err("names another workload file's digest".to_owned());
    }
    let seed = integer(seed).filter(|seed| workload.seeds().contains(seed));
    let seed = seed.ok_or("names a seed that is none of the workload's seeds")?;
    let digit = |byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
    let commit = word(built).filter(|text| text.len() == 40 && text.bytes().all(digit));
    let commit = commit.ok_or("names no commit of 40 lowercase hexadecimal digits")?;
    facts(which, stated, workload).map(|()| (seed, commit.to_owned()))
}

/// A file whose header is read and accepted.
pub struct Opened<R> {
    which: Which,
    lines: Lines<R>,
    header: String,
    seed: u64,
    commit: String,
}

impl<R: BufRead> Opened<R> {
    /// # Errors
    ///
    /// A first line that is absent, above the line limit or no header of `which` for `workload`.
    pub fn open(which: Which, source: R, workload: &Workload) -> Result<Self, Refused> {
        let mut lines = Lines {
            source,
            at: 0,
            line: Vec::new(),
        };
        let header = match lines.next()? {
            Some(line) => line.to_owned(),
            None => return Err(lines.refused("the file is empty")),
        };
        let parsed = reader::parse(header.as_bytes());
        let value = parsed.map_err(|fault| lines.refused(format!("is no JSON value: {fault}")))?;
        let (seed, commit) =
            head(which, &value, workload).map_err(|reason| lines.refused(reason))?;
        Ok(Self {
            which,
            lines,
            header,
            seed,
            commit,
        })
    }

    pub fn seed(&self) -> u64 {
        self.seed
    }

    /// The commit the header names under `built_from`.
    pub fn commit(&self) -> &str {
        &self.commit
    }

    /// Reads the five parts against `schedule`, the tape of the header's seed.
    ///
    /// # Errors
    ///
    /// The first line that breaks the file's form or differs from the schedule, as the module's text states.
    pub fn read(self, workload: &Workload, schedule: &Schedule) -> Result<Raw, Refused> {
        self.read_within(workload, schedule, COUNT_MAX)
    }

    /// [`read`](Self::read) with `cap` as the most rows a part holds.
    fn read_within(
        mut self,
        workload: &Workload,
        schedule: &Schedule,
        cap: u64,
    ) -> Result<Raw, Refused> {
        let depth = workload.concurrency();
        let followed = [
            (Follows::Open, 0),
            (Follows::Saturation, 1),
            (Follows::Saturation, depth),
            (Follows::Load, 1),
            (Follows::Load, depth),
        ];
        let mut parts: Vec<Part> = Vec::with_capacity(followed.len());
        for (name, (follows, depth)) in self.which.parts().into_iter().zip(followed) {
            let after = parts.last().map_or(0, |part| part.end_us);
            let begin_us = self.opening(name, depth, after)?;
            let (samples, end_us) = self.rows(name, begin_us, (follows, schedule), cap)?;
            let fault = match follows {
                Follows::Open if samples.len() != schedule.open.len() => {
                    Some("holds another count of rows than the open section's steady span")
                }
                Follows::Open => None,
                _ if end_us - begin_us < saturation_us(workload) => {
                    Some("spans less than saturation_s")
                }
                _ => None,
            };
            if let Some(fault) = fault {
                return Err(self.lines.refused(format!("the part {name} {fault}")));
            }
            parts.push(Part {
                depth,
                begin_us,
                end_us,
                samples,
            });
        }
        match self.lines.next()? {
            Some(_) => Err(self.lines.refused("stands behind the last part")),
            None => Ok(Raw {
                which: self.which,
                header: self.header,
                parts,
            }),
        }
    }

    /// Reads the rows of the part `name`, which begins at `begin_us`, up to its closing line, and returns them
    /// with the part's end. Each row is held to what `schedule` gives it, and a part holds at most `cap` rows.
    fn rows(
        &mut self,
        name: &str,
        begin_us: u64,
        (follows, schedule): (Follows, &Schedule),
        cap: u64,
    ) -> Result<(Vec<Sample>, u64), Refused> {
        let (mut samples, mut last_us) = (Vec::new(), begin_us);
        loop {
            let value = self.lines.value()?;
            let value = value
                .ok_or_else(|| self.lines.refused(format!("the part {name} is not closed")))?;
            let Value::Array(row) = &value else {
                let closed = members(&value, ["part", "end_us"]);
                let fault = match closed.map(|[part, end]| (word(part), integer(end))) {
                    Some((Some(part), Some(end_us))) if part == name && end_us >= last_us => {
                        return Ok((samples, end_us));
                    }
                    Some((Some(part), Some(_))) if part == name => {
                        format!("the part {name} closes ahead of a row's end")
                    }
                    _ => format!("is no row and no closing line of the part {name}"),
                };
                return Err(self.lines.refused(fault));
            };
            let expected = expected(schedule, follows, samples.len());
            let sample = sample(self.which, row, begin_us, expected);
            let sample = sample.map_err(|reason| self.lines.refused(reason))?;
            if samples.len() as u64 == cap {
                let fault = format!("the part {name} holds more than {cap} rows");
                return Err(self.lines.refused(fault));
            }
            last_us = last_us.max(sample.end_us);
            samples.push(sample);
        }
    }

    /// Reads the opening line of the part `name`, which has the depth `depth` and begins at or behind
    /// `after_us`, and returns its begin.
    fn opening(&mut self, name: &str, depth: u64, after_us: u64) -> Result<u64, Refused> {
        let value = self.lines.value()?;
        let value = value.ok_or_else(|| {
            self.lines
                .refused(format!("the file lacks the part {name}"))
        })?;
        let opened = members(&value, ["part", "depth", "begin_us"]);
        let opened =
            opened.map(|[part, depth, begin]| (word(part), integer(depth), integer(begin)));
        let fault = match opened {
            Some((Some(part), Some(found), Some(begin_us))) if part == name => {
                if found != depth {
                    format!(
                        "gives the part {name} the depth {found}, and the workload gives {depth}"
                    )
                } else if begin_us < after_us {
                    format!("begins the part {name} ahead of the end of the part before it")
                } else {
                    return Ok(begin_us);
                }
            }
            _ => format!("does not open the part {name}"),
        };
        Err(self.lines.refused(fault))
    }
}

/// Which rows of the tape a part follows: the open section's steady span row for row, or the classes of the
/// saturation or of the load section in a cycle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Follows {
    Open,
    Saturation,
    Load,
}

/// What the schedule gives one row: its offset from the part's begin in the open part and `None` in a rate part,
/// whose rows are intended at their start; whether its key stands above the population; and its class.
struct Expected {
    offset_us: Option<u64>,
    above: bool,
    class: u8,
}

/// What the schedule gives row `at` of a part, or `None` behind the open section's steady span.
fn expected(schedule: &Schedule, follows: Follows, at: usize) -> Option<Expected> {
    let cycled = |section: &[u8], above: bool| Expected {
        offset_us: None,
        above,
        class: section[at % section.len()],
    };
    match follows {
        Follows::Open => schedule.open.get(at).map(|entry| Expected {
            offset_us: Some(entry.offset_us),
            above: entry.above,
            class: entry.class,
        }),
        Follows::Saturation => Some(cycled(&schedule.saturation, false)),
        Follows::Load => Some(cycled(&schedule.load, true)),
    }
}

/// Reads one row of a part that begins at `begin_us` and holds it to what the schedule expects of it.
fn sample(
    which: Which,
    row: &[Value],
    begin_us: u64,
    expected: Option<Expected>,
) -> Result<Sample, String> {
    let [intended, start, end, op, class, outcome] = row else {
        return Err("is no row of six members".to_owned());
    };
    let stamps = (integer(intended), integer(start), integer(end));
    let words = (word(op), integer(class), word(outcome));
    let ((Some(intended), Some(start), Some(end)), (Some(op), Some(class), Some(outcome))) =
        (stamps, words)
    else {
        return Err("is no row of three stamps, an operation, a class and an outcome".to_owned());
    };
    let Some(expected) = expected else {
        return Err("stands behind the last row of the open section's steady span".to_owned());
    };
    if !(begin_us <= intended && intended <= start && start <= end) {
        return Err("holds stamps out of their order".to_owned());
    }
    let (due, source) = match expected.offset_us {
        Some(offset) => (begin_us.saturating_add(offset), "the tape"),
        None => (start, "its start"),
    };
    if intended != due {
        return Err(format!(
            "is intended at {intended}, and {source} gives {due}"
        ));
    }
    let operation = which.ops()[usize::from(expected.above)];
    if op != operation {
        return Err(format!(
            "holds the operation {op:?}, and the tape gives {operation:?}"
        ));
    }
    if class != u64::from(expected.class) {
        let taped = expected.class;
        return Err(format!(
            "holds the class {class}, and the tape gives {taped}"
        ));
    }
    let ok = match outcome {
        "ok" => true,
        failed if failed == which.failed() => false,
        _ => return Err(format!("holds the outcome {outcome:?}")),
    };
    let latency = u32::try_from(end - intended);
    Ok(Sample {
        end_us: end,
        latency_us: latency.map_err(|_| "lasts longer than u32 microseconds")?,
        class: expected.class,
        above: expected.above,
        ok,
    })
}

#[cfg(test)]
#[path = "raw_tests.rs"]
pub(crate) mod tests;
