//! The reader of a tape: each line is accepted only if writing its parsed value again gives the line's bytes.

use std::collections::BTreeMap;
use std::io::{BufRead, Read};

use serde_json::Value;

use super::ops::{Op, Request};
use super::timed::Row;

pub(crate) const TAPE_FORM: u64 = 1;
pub(crate) const LINE: usize = 4096;
const KIND_LIMIT: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Header {
    pub(crate) kind: String,
    pub(crate) seed: u64,
    pub(crate) workload_sha256: String,
}

impl Header {
    pub(crate) fn formed(&self) -> bool {
        let named = |byte: u8| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'-');
        let hex = |byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
        (1..=KIND_LIMIT).contains(&self.kind.len())
            && self.kind.bytes().all(named)
            && self.workload_sha256.len() == 64
            && self.workload_sha256.bytes().all(hex)
    }

    fn line(&self) -> String {
        format!(
            "{{\"form\":{TAPE_FORM},\"kind\":{},\"seed\":{},\"workload_sha256\":{}}}",
            quoted(&self.kind),
            self.seed,
            quoted(&self.workload_sha256)
        )
    }
}

fn quoted(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if u32::from(c) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Tape {
    header: Header,
    load: Vec<Row>,
    open: Vec<Row>,
    rate: u64,
    saturation: Vec<Row>,
}

fn text(value: &Value, key: &str) -> Option<String> {
    value.get(key)?.as_str().map(str::to_owned)
}

fn row(line: &str, section: Section, due_us: Option<u64>) -> Option<Row> {
    let value: Value = serde_json::from_str(line).ok()?;
    let [offset, op, key, class, version] = value.as_array()?.as_slice() else {
        return None;
    };
    let offset_us = match (due_us, offset) {
        (None, Value::Null) => None,
        (Some(due_us), offset) if offset.as_u64() == Some(due_us) => Some(due_us),
        _ => return None,
    };
    let op = match op.as_str()? {
        "fill" => Op::Fill,
        "get" => Op::Get,
        "invalidate" => Op::Invalidate,
        "replace" => Op::Replace,
        _ => return None,
    };
    if (op == Op::Fill) != (section == Section::Load) {
        return None;
    }
    let mutation = matches!(op, Op::Invalidate | Op::Replace);
    if mutation && section != Section::Open {
        return None;
    }
    let versioned = |version: &u64| match op {
        Op::Replace => *version >= 2,
        Op::Get | Op::Fill | Op::Invalidate => *version == 1,
    };
    let request = Request {
        op,
        key: key.as_u64()?,
        version: version.as_u64().filter(versioned)?,
        class: usize::try_from(class.as_u64()?).ok()?,
    };
    let offset = offset_us.map_or("null".to_owned(), |offset| offset.to_string());
    let written = format!(
        "[{offset},\"{}\",{},{},{}]",
        op.word(),
        request.key,
        request.class,
        request.version
    );
    (written == line).then_some(Row { offset_us, request })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Load,
    Open,
    Saturation { load_rows: u64 },
}

/// `Lines` reuses one buffer for every line and refuses a line above `LINE` bytes before its line feed.
struct Lines<R> {
    from: R,
    line: String,
    at: usize,
}

impl<R: BufRead> Lines<R> {
    /// `next` returns the next line's number and its text without the line feed, or `None` at the reader's end.
    fn next(&mut self) -> Result<Option<(usize, &str)>, String> {
        self.line.clear();
        let mut within = (&mut self.from).take(LINE as u64 + 2);
        let read = within
            .read_line(&mut self.line)
            .map_err(|error| format!("the tape: {:?}", error.kind()))?;
        if read == 0 {
            return Ok(None);
        }
        self.at += 1;
        let at = self.at;
        let ended = self.line.ends_with('\n');
        if self.line.len() - usize::from(ended) > LINE {
            return Err(format!("the tape: line {at} holds more than {LINE} bytes"));
        }
        match self.line.strip_suffix('\n') {
            Some(line) => Ok(Some((at, line))),
            None => Err("the tape ends with no line feed".to_owned()),
        }
    }
}

/// When `given` is `Some(n)`, `section` rejects a declared count other than `n` before reserving space. It reserves space for all declared rows in one call and returns `Err` if the reservation fails, before reading the first row. Each replace of the open section states a version above every earlier replace of its key in that section.
fn section<R: BufRead>(
    lines: &mut Lines<R>,
    section: Section,
    given: Option<u64>,
) -> Result<(Vec<Row>, u64), String> {
    let name = match section {
        Section::Load => "load",
        Section::Open => "open",
        Section::Saturation { .. } => "saturation",
    };
    let (at, line) = lines
        .next()?
        .ok_or_else(|| format!("section {name} is absent"))?;
    let refused = || format!("line {at}: the opening of section {name}");
    let value: Value = serde_json::from_str(line).map_err(|_| refused())?;
    let rows = (value.get("rows").and_then(Value::as_u64)).ok_or_else(refused)?;
    let (rate, written) = if section == Section::Open {
        let rate = (value.get("rate").and_then(Value::as_u64))
            .filter(|&rate| rate > 0)
            .ok_or_else(refused)?;
        let written = format!("{{\"section\":\"{name}\",\"rows\":{rows},\"rate\":{rate}}}");
        (rate, written)
    } else {
        (0, format!("{{\"section\":\"{name}\",\"rows\":{rows}}}"))
    };
    let sized = match section {
        Section::Saturation { load_rows } => rows == load_rows,
        Section::Load | Section::Open => true,
    };
    if written != line || !sized {
        return Err(refused());
    }
    if let Some(given) = given.filter(|&given| given != rows) {
        return Err(format!(
            "line {at}: section {name} declares {rows} rows, and the workload gives {given}"
        ));
    }
    let mut read = Vec::new();
    let room = usize::try_from(rows).unwrap_or(usize::MAX);
    read.try_reserve_exact(room)
        .map_err(|_| format!("line {at}: no memory for the {rows} rows of section {name}"))?;
    let mut replaced: BTreeMap<u64, u64> = BTreeMap::new();
    for index in 0..rows {
        let (at, line) = lines
            .next()?
            .ok_or_else(|| format!("section {name} is short"))?;
        let unread = || format!("line {at}: a row");
        let due_us = match section {
            Section::Open => {
                let due = u128::from(index) * 1_000_000 / u128::from(rate);
                Some(u64::try_from(due).map_err(|_| unread())?)
            }
            Section::Load | Section::Saturation { .. } => None,
        };
        let keyed = |key: u64| match section {
            Section::Load => key == index,
            Section::Open => true,
            Section::Saturation { load_rows } => key < load_rows,
        };
        let row = row(line, section, due_us)
            .filter(|row| keyed(row.request.key))
            .ok_or_else(unread)?;
        let Request {
            op, key, version, ..
        } = row.request;
        let earlier = match op {
            Op::Replace => replaced.insert(key, version),
            Op::Get | Op::Fill | Op::Invalidate => None,
        };
        if let Some(earlier) = earlier.filter(|&earlier| earlier >= version) {
            return Err(format!(
                "line {at}: a replace of key {key} at version {version} behind its replace at version {earlier}"
            ));
        }
        read.push(row);
    }
    Ok((read, rate))
}

impl Tape {
    #[cfg(test)]
    pub(crate) fn parse(text: &str) -> Result<Self, String> {
        Self::sections(text.as_bytes(), None)
    }

    /// `read` refuses a tape whose load, open and saturation sections declare other counts than `rows[0]`, `rows[1]` and `rows[2]`.
    pub(crate) fn read(lines: impl BufRead, rows: [u64; 3]) -> Result<Self, String> {
        Self::sections(lines, Some(rows))
    }

    fn sections(from: impl BufRead, rows: Option<[u64; 3]>) -> Result<Self, String> {
        let mut lines = Lines {
            from,
            line: String::new(),
            at: 0,
        };
        let (_, first) = lines.next()?.ok_or("the tape is empty")?;
        let header = serde_json::from_str::<Value>(first)
            .ok()
            .and_then(|value| {
                Some(Header {
                    kind: text(&value, "kind")?,
                    seed: value.get("seed")?.as_u64()?,
                    workload_sha256: text(&value, "workload_sha256")?,
                })
            })
            .filter(|header| header.line() == first && header.formed())
            .ok_or("line 1: the tape's header")?;
        let given = |at: usize| rows.map(|rows| rows[at]);
        let (load, _) = section(&mut lines, Section::Load, given(0))?;
        let (open, rate) = section(&mut lines, Section::Open, given(1))?;
        let load_rows = load.len() as u64;
        let (saturation, _) = section(&mut lines, Section::Saturation { load_rows }, given(2))?;
        match lines.next()? {
            Some((at, _)) => Err(format!("line {at}: a line behind the last section")),
            None => Ok(Self {
                header,
                load,
                open,
                rate,
                saturation,
            }),
        }
    }

    pub(crate) fn header(&self) -> &Header {
        &self.header
    }

    pub(crate) fn load(&self) -> &[Row] {
        &self.load
    }

    pub(crate) fn open(&self) -> &[Row] {
        &self.open
    }

    pub(crate) fn rate(&self) -> u64 {
        self.rate
    }

    pub(crate) fn saturation(&self) -> &[Row] {
        &self.saturation
    }
}
