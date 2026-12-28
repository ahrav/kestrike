//! [`saturation`] reads a measure run's samples file and counts the get rows of its saturation phase
//! and the `mismatched` get rows of every phase.
//!
//! The file opens with a header line, an object of `form` 1, `kind`, `seed`, `workload_sha256` and `run`,
//! which has to state the run the check launched. The five phases follow in the writer's order `load`, `steady`, `saturation`, `restart`, `refill`, each as an opening line
//! `{"phase":NAME,"begin_us":N}` (with `,"command_us":N` before its brace for a commanded phase), its
//! rows `[intended_us,start_us,end_us,"op",key,bytes,"outcome"]` and a closing line
//! `{"phase":NAME,"end_us":N}`. A number matches `0|[1-9][0-9]*`. A row's op is `get`, with an outcome
//! of `hit`, `miss`, `refused`, `error` or `mismatched`, or `fill`, with an outcome of `acked`,
//! `refused` or `error`.
//!
//! The reader returns a fault for a header of another run, a line of another form, invalid UTF-8, a line longer than
//! [`LINE_LIMIT`] bytes before its line feed, an unterminated last line, a row outside a phase, a get
//! row under `load` or `refill`, a phase that opens inside another or out of the writer's order, a
//! closing line of a phase other than the open one, a phase still open at the end, and a file that ends
//! before its fifth phase closes.

use std::io::{BufRead, Read};

use crate::inputs::Kind;
use crate::json::{self, whole as number};

/// The reader applies `LINE_LIMIT` to the bytes before each line feed.
pub(crate) const LINE_LIMIT: usize = 4096;

const SATURATION: &str = "saturation";
const GETS: [&str; 5] = ["hit", "miss", "refused", "error", "mismatched"];
const FILLS: [&str; 3] = ["acked", "refused", "error"];

/// What the check launched, which a samples file's header has to state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Launched {
    pub(crate) run: String,
    pub(crate) kind: Kind,
    pub(crate) seed: u64,
    /// The SHA-256 of the workload bytes the check read for the kind.
    pub(crate) workload_sha256: String,
}

impl Launched {
    fn heads(&self, line: &str) -> Result<(), &'static str> {
        let value = json::parse(line).ok();
        let members = value.as_ref().and_then(|value| {
            let names = ["form", "kind", "seed", "workload_sha256", "run"];
            value.members(names).ok()
        });
        let Some([form, kind, seed, workload, run]) = members else {
            return Err("a header of another form");
        };
        if form.whole() != Some(1) {
            return Err("a header of another form");
        }
        let same = kind.text() == Some(self.kind.word())
            && seed.whole() == Some(self.seed)
            && workload.text() == Some(&self.workload_sha256)
            && run.text() == Some(&self.run);
        match same {
            true => Ok(()),
            false => Err("a header of another run, kind, seed or workload"),
        }
    }
}

/// The get rows of the saturation phase, counted by outcome.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Saturation {
    pub(crate) gets: u64,
    pub(crate) hits: u64,
    pub(crate) errors: u64,
    /// The 1-based line of the first get row that reads `error`.
    pub(crate) first_error: Option<u64>,
    /// The get rows of all phases that read `mismatched`.
    pub(crate) mismatched: u64,
    /// The 1-based line of the first get row that reads `mismatched`.
    pub(crate) first_mismatched: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Fault {
    /// `Read` carries the I/O error's display text.
    Read(String),
    /// `Line` carries the 1-based line and what the reader found there.
    Line(u64, &'static str),
    /// `Ends(n)` means the file ended between phases after `n < 5` phases closed.
    Ends(usize),
}

impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Read(error) => write!(f, "the samples file cannot be read: {error}"),
            Self::Line(line, what) => write!(f, "line {line} of the samples file: {what}"),
            Self::Ends(closed) => write!(
                f,
                "the samples file ends after {closed} of its {} phases",
                PHASES.len()
            ),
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

pub(crate) fn saturation(
    mut reader: impl BufRead,
    launched: &Launched,
) -> Result<Saturation, Fault> {
    let mut counted = Saturation::default();
    let (mut open, mut opened) = (None::<&'static str>, 0usize);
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
            (launched.heads(line)).map_err(|what| Fault::Line(number, what))?;
            continue;
        }
        let fault = |what| Fault::Line(number, what);
        match item(line).ok_or(fault("a line of no known form"))? {
            Item::Open(_) if open.is_some() => {
                return Err(fault("a phase that opens inside a phase"));
            }
            Item::Open(name) if PHASES.get(opened) == Some(&name) => {
                opened += 1;
                open = Some(name);
            }
            Item::Open(_) => {
                return Err(fault("a phase that opens out of the writer's order"));
            }
            Item::Close(name) if open == Some(name) => open = None,
            Item::Close(_) => return Err(fault("a closing line of a phase that is not open")),
            Item::Row { op, outcome } => match open {
                None => return Err(fault("a row outside a phase")),
                Some("load" | "refill") if op == "get" => {
                    return Err(fault("a get row in a phase that holds fills alone"));
                }
                Some(phase) if op == "get" => {
                    if outcome == "mismatched" {
                        counted.mismatched = counted.mismatched.saturating_add(1);
                        counted.first_mismatched.get_or_insert(number);
                    }
                    if phase == SATURATION {
                        counted.count(outcome, number);
                    }
                }
                Some(_) => {}
            },
        }
    }
    match open {
        Some(_) => Err(Fault::Line(
            number,
            "a phase still open at the end of the file",
        )),
        None if opened < PHASES.len() => Err(Fault::Ends(opened)),
        None => Ok(counted),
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

/// The writer emits phases in `PHASES` order.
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
    let mut fields = line.strip_prefix('[')?.strip_suffix(']')?.split(',');
    let mut next = || fields.next();
    let row = [
        next()?,
        next()?,
        next()?,
        next()?,
        next()?,
        next()?,
        next()?,
    ];
    if next().is_some() {
        return None;
    }
    let [intended, start, end, op, key, bytes, outcome] = row;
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
