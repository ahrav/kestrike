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
//! - The header names the workload's kind and digest, one of its seeds and a commit of 40 hexadecimal digits, and
//!   its `facts` follow the ceiling run's derivation: the volume's block is a power of two from 512 to 4,096
//!   bytes, its largest transfer a multiple of 4,096 bytes up to 256 KiB, and its `large_commands` the commands of
//!   the longest object at that block and transfer; the wire's `data_datagrams` are each class's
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

/// An accepted file: its header as written, its seed and its five parts in the file's order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Raw {
    pub which: Which,
    pub header: String,
    pub seed: u64,
    pub parts: Vec<Part>,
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

/// Each class's object bytes, body and metadata.
fn totals(workload: &Workload) -> impl Iterator<Item = u64> + '_ {
    let sizes = workload
        .object_bytes()
        .iter()
        .zip(workload.metadata_bytes());
    sizes.map(|(body, metadata)| body.saturating_add(*metadata))
}

/// Checks a header's `facts` against the ceiling run's derivation for `workload`.
fn facts(which: Which, facts: &Value, workload: &Workload) -> Result<(), String> {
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
            let longest = totals(workload)
                .map(|total| total.next_multiple_of(sector))
                .max();
            let derived = longest.unwrap_or(0).div_ceil(transfer);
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
            let derived: Vec<u64> = totals(workload)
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

/// Checks a header line against `workload` and returns its seed.
fn head(which: Which, header: &Value, workload: &Workload) -> Result<u64, String> {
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
    if commit.is_none() {
        return Err("names no commit of 40 lowercase hexadecimal digits".to_owned());
    }
    facts(which, stated, workload).map(|()| seed)
}

/// A file whose header is read and accepted.
pub struct Opened<R> {
    which: Which,
    lines: Lines<R>,
    header: String,
    seed: u64,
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
        let seed = head(which, &value, workload).map_err(|reason| lines.refused(reason))?;
        Ok(Self {
            which,
            lines,
            header,
            seed,
        })
    }

    pub fn seed(&self) -> u64 {
        self.seed
    }

    /// Reads the five parts against `schedule`, the tape of the header's seed.
    ///
    /// # Errors
    ///
    /// The first line that breaks the file's form or differs from the schedule, as the module's text states.
    pub fn read(mut self, workload: &Workload, schedule: &Schedule) -> Result<Raw, Refused> {
        let depths = [0, 1, workload.concurrency(), 1, workload.concurrency()];
        let mut parts: Vec<Part> = Vec::with_capacity(depths.len());
        for (index, (name, depth)) in self.which.parts().into_iter().zip(depths).enumerate() {
            let after = parts.last().map_or(0, |part| part.end_us);
            let begin_us = self.opening(name, depth, after)?;
            let mut part = Part {
                depth,
                begin_us,
                end_us: begin_us,
                samples: Vec::new(),
            };
            let mut last_us = begin_us;
            let end_us = loop {
                let value = self.lines.value()?;
                let value = value
                    .ok_or_else(|| self.lines.refused(format!("the part {name} is not closed")))?;
                if let Value::Array(row) = &value {
                    let expected = expected(schedule, index, part.samples.len());
                    let sample = sample(self.which, row, begin_us, expected);
                    let sample = sample.map_err(|reason| self.lines.refused(reason))?;
                    if part.samples.len() as u64 == COUNT_MAX {
                        return Err(self
                            .lines
                            .refused(format!("the part {name} holds more than {COUNT_MAX} rows")));
                    }
                    last_us = last_us.max(sample.end_us);
                    part.samples.push(sample);
                    continue;
                }
                let closed = members(&value, ["part", "end_us"]);
                match closed.map(|[part, end]| (word(part), integer(end))) {
                    Some((Some(part), Some(end_us))) if part == name => break end_us,
                    _ => {
                        return Err(self
                            .lines
                            .refused(format!("is no row and no closing line of the part {name}")));
                    }
                }
            };
            part.end_us = end_us;
            let floor_us = match index {
                0 => 0,
                _ => workload.saturation_s() * 1_000_000,
            };
            let fault = if end_us < last_us {
                Some("closes ahead of a row's end")
            } else if index == 0 && part.samples.len() != schedule.open.len() {
                Some("holds another count of rows than the open section's steady span")
            } else if end_us - begin_us < floor_us {
                Some("spans less than saturation_s")
            } else {
                None
            };
            if let Some(fault) = fault {
                return Err(self.lines.refused(format!("the part {name} {fault}")));
            }
            parts.push(part);
        }
        match self.lines.next()? {
            Some(_) => Err(self.lines.refused("stands behind the last part")),
            None => Ok(Raw {
                which: self.which,
                header: self.header,
                seed: self.seed,
                parts,
            }),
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

/// What the schedule gives row `at` of the part at `index`: its offset from the part's begin in the open part,
/// whether its key stands above the population, and its class. `None` behind the open section's steady span.
fn expected(schedule: &Schedule, index: usize, at: usize) -> Option<(Option<u64>, bool, usize)> {
    let cycled = |section: &[usize]| section[at % section.len()];
    match index {
        0 => {
            let entry = schedule.open.get(at)?;
            Some((Some(entry.offset_us), entry.above, entry.class))
        }
        1 | 2 => Some((None, false, cycled(&schedule.saturation))),
        _ => Some((None, true, cycled(&schedule.load))),
    }
}

/// Reads one row of a part that begins at `begin_us` and holds it to what the schedule expects of it.
fn sample(
    which: Which,
    row: &[Value],
    begin_us: u64,
    expected: Option<(Option<u64>, bool, usize)>,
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
    let Some((offset, above, taped)) = expected else {
        return Err("stands behind the last row of the open section's steady span".to_owned());
    };
    if !(begin_us <= intended && intended <= start && start <= end) {
        return Err("holds stamps out of their order".to_owned());
    }
    let due = offset.map_or(start, |offset| begin_us.saturating_add(offset));
    if intended != due {
        let source = if offset.is_some() {
            "the tape"
        } else {
            "its start"
        };
        return Err(format!(
            "is intended at {intended}, and {source} gives {due}"
        ));
    }
    let operation = which.ops()[usize::from(above)];
    if op != operation {
        return Err(format!(
            "holds the operation {op}, and the tape gives {operation}"
        ));
    }
    if class != taped as u64 {
        return Err(format!(
            "holds the class {class}, and the tape gives {taped}"
        ));
    }
    let ok = match outcome {
        "ok" => true,
        failed if failed == which.failed() => false,
        _ => return Err(format!("holds the outcome {outcome}")),
    };
    let latency = u32::try_from(end - intended);
    Ok(Sample {
        end_us: end,
        latency_us: latency.map_err(|_| "lasts longer than u32 microseconds")?,
        class: class as u8,
        above,
        ok,
    })
}

#[cfg(test)]
#[path = "raw_tests.rs"]
pub(crate) mod tests;
