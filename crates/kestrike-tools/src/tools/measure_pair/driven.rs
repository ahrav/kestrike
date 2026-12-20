//! [`read`] reads a measuring driver's samples file, form 2, and refuses the whole file at the
//! first fault it detects. A fault in a line is reported with that line's number, and a file
//! that ends ahead of its closing line without one. A row that ends past its phase's
//! `end_us` is detected at the phase's closing line and reported at the row's line.
//!
//! Line 1 is `{"form":2,"kind":K,"seed":S,"workload_sha256":H,"run":RUN,"members":{NAME:NUMBER,
//! ...},"zero_unix_us":Z,"caller":C,"debug_assertions":B}`. Every stamp of the file is on the driver's sample
//! clock, which reads
//! 0 as the driver starts, and `zero_unix_us` is the client's wall clock at that instant, in
//! microseconds since the Unix epoch: it places an event of another host among the requests. No
//! figure reads it, and the reader holds it to a whole number alone. `RUN` is the name of the run,
//! a text, which no figure reads either: the record of `--record` names it and the members as
//! the header states them. `debug_assertions` is
//! `true` where the crate that compiles the driver was built with debug assertions on and
//! `false` where it was not, as the caller of the driver stated it. A header that holds no such
//! member is refused with the member's name: a file that does not state its driver's build
//! gives no line. From a file whose member is `true` the command prints no line, as `rows`
//! states. `caller`, a text, states how the driver takes the client's decisions: a driver
//! writes `polling`, for a loop of its own thread that turns the client's poll and neither
//! sleeps nor waits blocked between two turns. It is the one member a header may leave out. The
//! reader holds it to a text and decides nothing on it: the record of `--record` states the
//! caller's form as the header states it, and nothing of it where the header holds no such
//! member, so a header's silence states no `polling`.
//!
//! The phases `load`, `steady` and `saturation` follow in that order, each opened by
//! `{"phase":NAME,"begin_us":N}` and closed by `{"phase":NAME,"end_us":N}`, with
//! rows `[intended_us,start_us,end_us,op,key,bytes,outcome,compared,attempted_us,owner]` between
//! the two. The last line is `{"closed":{"hits":H,"compared_bytes":B,"fills":F,"read_back":R}}`.
//! Each line holds one JSON value and ends in a line feed, and an object's members stand in any
//! order, each once. The value starts at the line's first byte and ends directly ahead of the
//! line feed: white space between its tokens is taken, and white space around it is refused.
//! Line 1 holds at most [`HEADER_MAX_BYTES`] bytes ahead of its line feed and every other line at
//! most [`LINE_MAX_BYTES`], and a longer line is refused before it is parsed.
//!
//! Held here: every stamp and count is a whole number; a GET ends as `hit`, `miss`, `refused` or
//! `error` and a fill as `acked`, `refused` or `error`; `intended_us <= attempted_us <= start_us
//! <= end_us` in every row, with `attempted_us` equal to `start_us` in `load` and `saturation`; a
//! row of `load` or of `saturation`, the two closed loops, is intended at its start, since a
//! closed loop sends a request as a slot frees and holds no schedule of its own: a row of
//! either whose `intended_us` is earlier than its `start_us` is refused by its line with the
//! phase's name, and the steady phase, an open loop, is held to no such rule; a
//! row is intended at or behind its phase's `begin_us` and ends at or ahead of its `end_us`, and
//! a phase begins at or behind the end of the one before it and ends at or behind its own begin;
//! `load` holds fills alone and `saturation` GETs alone, since a driver answers no saturation
//! miss with a fill; `compared` is a whole number in a hit and `null` in every other row; `owner`
//! is `null` or a whole number.
//!
//! A driver that stopped at a failed comparison writes `{"failed":{"phase":P,"key":K,"why":W,
//! "offset":N}}` as its last line, in the closing line's place. [`read`] refuses such a file at
//! that line and names the line's four members.
//!
//! Three members stand in the form that no `MEASURE` line reads. The record of `--record` reads
//! two of them, `attempted_us` through its `lag_us` and `owner` through its `owners`, and the
//! form carries all three for the campaign's hardware run of an owner's loss under a client's
//! load. `attempted_us` is the sample clock when the driver first tried to start the request,
//! ahead of any wait for a slot; for a steady fill it is the first try of the fill behind its
//! miss, and in `load` and `saturation` it equals `start_us`. `owner` is the index of the owner
//! endpoint that answered, and `null` where none did. In the `failed` line `P` is `load`,
//! `steady`, `saturation` or `read_back`, `W` is `differs`, `miss`, `refused` or `error`, and `N`
//! is the first offset at which the returned metadata and body differ from the key's content, a
//! missing or a surplus byte counting as a difference, and `null` where no bytes came back.
//! [`read`] holds `attempted_us` to its place among the stamps, `owner` to `null` or a whole
//! number, and the `failed` line to those words of `P` and `W` with a whole number or `null` as
//! `N`; it holds no `N` to its cause.

use super::run::{Form, Request, Run, Stage};
use crate::measure::reader::{self, Value};
use crate::measure::samples::{LINE_MAX_BYTES, Outcome};
use crate::measure::sha256;

pub(super) const FORM: u64 = 2;

/// The header's member that states the driver's build.
const BUILD: &str = "debug_assertions";

/// The header's member that states how the driver takes the client's decisions, the one member
/// a header may leave out.
const CALLER: &str = "caller";

/// The most bytes of line 1, which holds the run's members, ahead of its line feed.
pub(super) const HEADER_MAX_BYTES: usize = 1 << 16;

/// One row of a phase.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Entry {
    pub(super) intended_us: u64,
    pub(super) start_us: u64,
    pub(super) end_us: u64,
    pub(super) fill: bool,
    pub(super) key: u64,
    pub(super) bytes: u64,
    pub(super) outcome: Outcome,
    pub(super) compared: Option<u64>,
    pub(super) attempted_us: u64,
    pub(super) owner: Option<u64>,
}

/// One closed phase. Its row `i` stands on line `line + 1 + i` of the file.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Span {
    pub(super) line: usize,
    pub(super) begin_us: u64,
    pub(super) end_us: u64,
    pub(super) entries: Vec<Entry>,
}

/// The counts of the closing line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Closing {
    pub(super) hits: u64,
    pub(super) compared_bytes: u64,
    pub(super) fills: u64,
    pub(super) read_back: u64,
}

/// A file [`read`] took: `spans` holds the three phases in the order of [`Stage::ALL`].
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Driven {
    pub(super) kind: String,
    pub(super) seed: u64,
    pub(super) workload_sha256: String,
    /// The header's `run`, the name of the run.
    pub(super) name: String,
    pub(super) members: Vec<(String, u64)>,
    pub(super) zero_unix_us: u64,
    /// How the driver takes the client's decisions, as the header's `caller` states it, and
    /// `None` for a header that holds no such member.
    pub(super) caller: Option<String>,
    /// Whether the driver ran with debug assertions on, as the header states.
    pub(super) debug_assertions: bool,
    pub(super) spans: Vec<Span>,
    pub(super) closing: Closing,
}

impl Driven {
    /// What the figures and the record read of the file, whose run name and members move into
    /// the run.
    pub(super) fn run(self, population: u64) -> Run {
        let staged = || Stage::ALL.into_iter().zip(&self.spans);
        let rows = self.spans.iter().map(|span| span.entries.len()).sum();
        let mut requests = Vec::with_capacity(rows);
        requests.extend(staged().flat_map(|(stage, span)| {
            span.entries.iter().map(move |entry| Request {
                stage,
                fill: entry.fill,
                absent: entry.key >= population,
                outcome: entry.outcome,
                owner: entry.owner,
                bytes: entry.bytes,
                latency_us: entry.end_us - entry.intended_us,
                lag_us: entry.attempted_us - entry.intended_us,
                start_us: entry.start_us,
                end_us: entry.end_us,
            })
        }));
        let spans = staged();
        let spans = spans.map(|(stage, span)| (stage, span.begin_us, span.end_us));
        let spans = spans.collect();
        Run {
            form: Form::Driven {
                name: self.name,
                debug_assertions: self.debug_assertions,
                caller: self.caller,
            },
            seed: self.seed,
            zero_unix_us: u128::from(self.zero_unix_us),
            members: self.members,
            spans,
            requests,
        }
    }
}

/// # Errors
///
/// The first fault detected, as `line N: <what>`: each line's own form as the line is read, and a
/// row's end against its phase's `end_us` at the phase's closing line. A row of `load` or of
/// `saturation` whose intended send is earlier than its start is named as that, with its
/// phase. A header that holds no
/// member `debug_assertions` is named as that. `the file holds no closing
/// line` for a file that ends ahead of it.
pub(super) fn read(bytes: &[u8]) -> Result<Driven, String> {
    let mut lines = bytes.split_inclusive(|&byte| byte == b'\n').enumerate();
    let header = lines.next().map(|(_, line)| value(line, 1)).transpose()?;
    let header = header.as_ref().map_or(Err(NO_HEADER), headed);
    let mut driven = header.map_err(|what| format!("line 1: {what}"))?;
    let mut open: Option<Span> = None;
    let mut closing = None;
    for (at, line) in lines {
        let number = at + 1;
        let refuse = |what: &str| format!("line {number}: {what}");
        if closing.is_some() {
            return Err(refuse("stands behind the closing line"));
        }
        let stage = Stage::ALL.get(driven.spans.len()).copied();
        match value(line, number)? {
            Value::Array(items) => {
                let (Some(span), Some(stage)) = (open.as_mut(), stage) else {
                    return Err(refuse("holds a row outside a phase"));
                };
                let row = entry(&items, stage).filter(|row| row.intended_us >= span.begin_us);
                let word = stage.word();
                let row =
                    row.ok_or_else(|| refuse(&format!("is no row of the phase {word} in form 2")))?;
                if stage != Stage::Steady && row.intended_us < row.start_us {
                    return Err(refuse(&format!(
                        "is a row of the closed phase {word} whose intended send is earlier \
                         than its start"
                    )));
                }
                span.entries.push(row);
            }
            Value::Object(members) => match &members[..] {
                [(name, Value::Object(counts))] if name == "closed" => {
                    if open.is_some() || stage.is_some() {
                        return Err(refuse("closes a file ahead of its third phase's end"));
                    }
                    let counts = closed(counts);
                    closing = Some(counts.ok_or_else(|| refuse("is no closing line of form 2"))?);
                }
                [(name, Value::Object(stop))] if name == "failed" => {
                    let stopped = failed(stop);
                    return Err(refuse(
                        stopped.as_deref().unwrap_or("is no failed line of form 2"),
                    ));
                }
                _ => {
                    let stamp = |key| stage.and_then(|stage| stamp(&members, stage, key));
                    match (stamp("begin_us"), stamp("end_us"), open.take()) {
                        (Some(begin_us), None, None) => {
                            if (driven.spans.last()).is_some_and(|last| begin_us < last.end_us) {
                                return Err(refuse("begins before the end of the phase before it"));
                            }
                            open = Some(Span {
                                line: number,
                                begin_us,
                                end_us: begin_us,
                                entries: Vec::new(),
                            });
                        }
                        (None, Some(end_us), Some(mut span)) => {
                            let late = |row: &Entry| row.end_us > end_us;
                            if let Some(at) = span.entries.iter().position(late) {
                                let line = span.line + 1 + at;
                                return Err(format!("line {line}: ends after its phase's end_us"));
                            }
                            if end_us < span.begin_us {
                                return Err(refuse("closes its phase before its begin_us"));
                            }
                            span.end_us = end_us;
                            driven.spans.push(span);
                        }
                        _ => return Err(refuse("is no phase line the file's order admits")),
                    }
                }
            },
            _ => return Err(refuse("is no row and no line of form 2")),
        }
    }
    driven.closing = closing.ok_or("the file holds no closing line")?;
    Ok(driven)
}

fn value(line: &[u8], number: usize) -> Result<Value, String> {
    let refuse = |what: String| format!("line {number}: {what}");
    let body = line.strip_suffix(b"\n");
    let body = body.ok_or_else(|| refuse("ends with no line feed".to_owned()))?;
    let limit = match number {
        1 => HEADER_MAX_BYTES,
        _ => LINE_MAX_BYTES,
    };
    if body.len() > limit {
        return Err(refuse(format!("is longer than {limit} bytes")));
    }
    if body.trim_ascii() != body {
        return Err(refuse("holds white space around its value".to_owned()));
    }
    reader::parse(body).map_err(|fault| refuse(fault.to_string()))
}

/// The values of `keys` where `members` holds exactly those keys.
fn fields<'v, const N: usize>(
    members: &'v [(String, Value)],
    keys: [&str; N],
) -> Option<[&'v Value; N]> {
    found(members, keys).filter(|_| members.len() == N)
}

/// The values of `keys` where `members` holds each of them, beside whatever else it holds.
fn found<'v, const N: usize>(
    members: &'v [(String, Value)],
    keys: [&str; N],
) -> Option<[&'v Value; N]> {
    let mut found: [&'v Value; N] = [&Value::Null; N];
    for (slot, key) in found.iter_mut().zip(keys) {
        *slot = &members.iter().find(|(name, _)| name == key)?.1;
    }
    Some(found)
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

/// The refusal of a first line that is no header of the form.
const NO_HEADER: &str = "is no header of form 2";

/// The refusal of a header that holds no member [`BUILD`], whatever else it holds. The member
/// tells a rehearsal on a development build from a run of the kind, so a file without it
/// gives no line, and the refusal names the member.
const NO_BUILD: &str = "is a header that holds no member debug_assertions";

/// The file a header opens, with no phase read yet.
///
/// # Errors
///
/// [`NO_BUILD`] for an object that holds no member [`BUILD`], and [`NO_HEADER`] for every
/// other value outside the form.
fn headed(value: &Value) -> Result<Driven, &'static str> {
    let Value::Object(members) = value else {
        return Err(NO_HEADER);
    };
    if !members.iter().any(|(name, _)| name == BUILD) {
        return Err(NO_BUILD);
    }
    formed(members).ok_or(NO_HEADER)
}

/// The file of a header's `members`, or `None` where they are not the form's: the eight members
/// every header holds, each in its form, and beside them [`CALLER`] alone, as a text.
fn formed(members: &[(String, Value)]) -> Option<Driven> {
    let keys = [
        "form",
        "kind",
        "seed",
        "workload_sha256",
        "run",
        "members",
        "zero_unix_us",
        BUILD,
    ];
    let [form, kind, seed, digest, run, named, zero, built] = found(members, keys)?;
    let caller = members.iter().find(|(name, _)| name == CALLER);
    let caller = match caller {
        Some((_, caller)) => Some(text(caller)?.to_owned()),
        None => None,
    };
    if members.len() != keys.len() + usize::from(caller.is_some()) {
        return None;
    }
    let Value::Object(named) = named else {
        return None;
    };
    let Value::Bool(debug_assertions) = built else {
        return None;
    };
    let named = named.iter();
    let named = named.map(|(name, number)| Some((name.clone(), integer(number)?)));
    let digest = text(digest).filter(|digest| sha256::is_hex(digest))?;
    (integer(form) == Some(FORM)).then_some(())?;
    Some(Driven {
        kind: text(kind)?.to_owned(),
        seed: integer(seed)?,
        workload_sha256: digest.to_owned(),
        name: text(run)?.to_owned(),
        members: named.collect::<Option<_>>()?,
        zero_unix_us: integer(zero)?,
        caller,
        debug_assertions: *debug_assertions,
        spans: Vec::new(),
        closing: Closing::default(),
    })
}

/// The stamp of the line `{"phase":NAME,KEY:N}` where `NAME` is the word of `stage`.
fn stamp(members: &[(String, Value)], stage: Stage, key: &str) -> Option<u64> {
    let [phase, stamp] = fields(members, ["phase", key])?;
    (text(phase) == Some(stage.word())).then(|| integer(stamp))?
}

/// A row of `stage`, or `None` for items the module's rules of a row refuse.
fn entry(items: &[Value], stage: Stage) -> Option<Entry> {
    let [
        intended,
        start,
        end,
        op,
        key,
        bytes,
        outcome,
        compared,
        attempted,
        owner,
    ] = items
    else {
        return None;
    };
    let fill = match text(op)? {
        "get" => false,
        "fill" => true,
        _ => return None,
    };
    let outcome = match (fill, text(outcome)?) {
        (false, "hit") => Outcome::Hit,
        (false, "miss") => Outcome::Miss,
        (true, "acked") => Outcome::Acked,
        (_, "refused") => Outcome::Refused,
        (_, "error") => Outcome::Error,
        _ => return None,
    };
    let optional = |value: &Value| match value {
        Value::Null => Some(None),
        value => integer(value).map(Some),
    };
    let row = Entry {
        intended_us: integer(intended)?,
        start_us: integer(start)?,
        end_us: integer(end)?,
        fill,
        key: integer(key)?,
        bytes: integer(bytes)?,
        outcome,
        compared: optional(compared)?,
        attempted_us: integer(attempted)?,
        owner: optional(owner)?,
    };
    let ordered = row.intended_us <= row.attempted_us
        && row.attempted_us <= row.start_us
        && row.start_us <= row.end_us;
    let at_once = stage == Stage::Steady || row.attempted_us == row.start_us;
    let op_fits = match stage {
        Stage::Load => fill,
        Stage::Steady => true,
        Stage::Saturation => !fill,
    };
    let compared_fits = row.compared.is_some() == (outcome == Outcome::Hit);
    (ordered && at_once && op_fits && compared_fits).then_some(row)
}

fn closed(members: &[(String, Value)]) -> Option<Closing> {
    let keys = ["hits", "compared_bytes", "fills", "read_back"];
    let [hits, compared, fills, read_back] = fields(members, keys)?;
    Some(Closing {
        hits: integer(hits)?,
        compared_bytes: integer(compared)?,
        fills: integer(fills)?,
        read_back: integer(read_back)?,
    })
}

/// The refusal of a `failed` line: its phase, key, cause and offset.
fn failed(members: &[(String, Value)]) -> Option<String> {
    let [phase, key, why, offset] = fields(members, ["phase", "key", "why", "offset"])?;
    let phases = ["load", "steady", "saturation", "read_back"];
    let phase = text(phase).filter(|phase| phases.contains(phase))?;
    let causes = ["differs", "miss", "refused", "error"];
    let why = text(why).filter(|why| causes.contains(why))?;
    let offset = match offset {
        Value::Null => "null".to_owned(),
        offset => integer(offset)?.to_string(),
    };
    let key = integer(key)?;
    Some(format!(
        "the driver stopped in the phase {phase} at key {key}: {why}, offset {offset}"
    ))
}

#[cfg(test)]
#[path = "driven_tests.rs"]
mod tests;
