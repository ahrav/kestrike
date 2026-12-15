//! [`saturation`] reads a measure run's samples file and counts the get rows of its saturation phase.
//!
//! The file opens with a header line `{"form":1,...}`. Each phase follows as an opening line
//! `{"phase":NAME,"begin_us":N}` (with `,"command_us":N` before its brace for a commanded phase), its rows
//! `[intended_us,start_us,end_us,"op",key,bytes,"outcome"]` and a closing line `{"phase":NAME,"end_us":N}`.
//! The reader refuses a line of another form, a line longer than [`LINE_LIMIT`] bytes before its line feed,
//! a last line with no line feed, a row outside a phase, a phase that opens twice or closes under another
//! name, a phase still open at the end, and a file whose saturation phase never closes.

use std::io::{BufRead, Read};

/// The reader applies `LINE_LIMIT` to the bytes before each line feed.
pub(crate) const LINE_LIMIT: usize = 4096;

const SATURATION: &str = "saturation";
const GETS: [&str; 4] = ["hit", "miss", "refused", "error"];
const FILLS: [&str; 3] = ["acked", "refused", "error"];

/// The get rows of the saturation phase, counted by outcome.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Saturation {
    pub(crate) gets: u64,
    pub(crate) hits: u64,
    pub(crate) errors: u64,
    /// The 1-based line of the first get row that reads `error`.
    pub(crate) first_error: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Fault {
    /// `Read` carries the I/O error's display text.
    Read(String),
    /// `Line` carries the 1-based line and what the reader found there.
    Line(u64, &'static str),
    NoSaturation,
}

impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Read(error) => write!(f, "the samples file cannot be read: {error}"),
            Self::Line(line, what) => write!(f, "line {line} of the samples file: {what}"),
            Self::NoSaturation => write!(f, "the samples file holds no closed saturation phase"),
        }
    }
}

enum Item {
    Open(&'static str),
    Close(&'static str),
    Row {
        op: &'static str,
        outcome: &'static str,
    },
}

pub(crate) fn saturation(mut reader: impl BufRead) -> Result<Saturation, Fault> {
    let mut counted = Saturation::default();
    let (mut open, mut seen, mut closed) =
        (None::<&'static str>, Vec::<&'static str>::new(), false);
    let mut bytes = Vec::with_capacity(LINE_LIMIT + 1);
    let mut number = 0u64;
    let limit = u64::try_from(LINE_LIMIT + 1).unwrap_or(u64::MAX);
    loop {
        bytes.clear();
        let read = (&mut reader).take(limit).read_until(b'\n', &mut bytes);
        let read = read.map_err(|error| Fault::Read(error.to_string()))?;
        if read == 0 {
            break;
        }
        number += 1;
        let Some(line) = bytes.strip_suffix(b"\n") else {
            let what = if read > LINE_LIMIT {
                "a line above the limit"
            } else {
                "a last line with no line feed"
            };
            return Err(Fault::Line(number, what));
        };
        let line = std::str::from_utf8(line)
            .map_err(|_| Fault::Line(number, "bytes that are not UTF-8"))?;
        if number == 1 {
            if !(line.starts_with("{\"form\":1,") && line.ends_with('}')) {
                return Err(Fault::Line(number, "a header of another form"));
            }
            continue;
        }
        let fault = |what| Fault::Line(number, what);
        match item(line).ok_or(fault("a line of no known form"))? {
            Item::Open(name) if open.is_none() && !seen.contains(&name) => {
                seen.push(name);
                open = Some(name);
            }
            Item::Open(_) => {
                return Err(fault("a phase that opens inside a phase or a second time"));
            }
            Item::Close(name) if open == Some(name) => {
                closed |= name == SATURATION;
                open = None;
            }
            Item::Close(_) => return Err(fault("a closing line of a phase that is not open")),
            Item::Row { op, outcome } => match open {
                None => return Err(fault("a row outside a phase")),
                Some("load" | "refill") if op == "get" => {
                    return Err(fault("a get row in a phase that holds fills alone"));
                }
                Some(SATURATION) if op == "get" => counted.count(outcome, number),
                Some(_) => {}
            },
        }
    }
    match (open, closed) {
        (Some(_), _) => Err(Fault::Line(
            number,
            "a phase still open at the end of the file",
        )),
        (None, false) => Err(Fault::NoSaturation),
        (None, true) => Ok(counted),
    }
}

impl Saturation {
    fn count(&mut self, outcome: &str, line: u64) {
        self.gets = self.gets.saturating_add(1);
        match outcome {
            "hit" => self.hits = self.hits.saturating_add(1),
            "error" => {
                self.errors = self.errors.saturating_add(1);
                self.first_error.get_or_insert(line);
            }
            _ => {}
        }
    }
}

const PHASES: [&str; 5] = ["load", "steady", "saturation", "restart", "refill"];

fn item(line: &str) -> Option<Item> {
    if let Some(rest) = line.strip_prefix("{\"phase\":\"") {
        let (name, rest) = rest.split_once('"')?;
        let name = PHASES.into_iter().find(|phase| *phase == name)?;
        let rest = rest.strip_suffix('}')?;
        if let Some(end) = rest.strip_prefix(",\"end_us\":") {
            return number(end).map(|_| Item::Close(name));
        }
        let begin = rest.strip_prefix(",\"begin_us\":")?;
        let begin = match begin.split_once(",\"command_us\":") {
            Some((begin, command)) => number(command).and(Some(begin)),
            None => Some(begin),
        };
        return number(begin?).map(|_| Item::Open(name));
    }
    let fields: Vec<&str> = line
        .strip_prefix('[')?
        .strip_suffix(']')?
        .split(',')
        .collect();
    let [intended, start, end, op, key, bytes, outcome] = fields.as_slice() else {
        return None;
    };
    for field in [intended, start, end, key, bytes] {
        number(field)?;
    }
    let (op, outcomes) = match quoted(op)? {
        "get" => ("get", &GETS[..]),
        "fill" => ("fill", &FILLS[..]),
        _ => return None,
    };
    let outcome = outcomes
        .iter()
        .copied()
        .find(|word| quoted(outcome) == Some(word))?;
    Some(Item::Row { op, outcome })
}

fn quoted(field: &str) -> Option<&str> {
    field.strip_prefix('"')?.strip_suffix('"')
}

/// Reads a whole number as the measure writes it: decimal digits with no sign and no leading zero.
fn number(text: &str) -> Option<u64> {
    let canonical = text == "0" || (!text.starts_with('0') && !text.is_empty());
    (canonical && text.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| text.parse().ok())
        .flatten()
}
