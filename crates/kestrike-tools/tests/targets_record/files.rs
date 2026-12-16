//! `targets`, `runs`, and `verdicts` report format errors as [`Fault::Form`] with the input file
//! name. `targets` passes the bytes through [`Targets::read`], the measure judge's reader of a
//! targets file, before it reads a row's other members. `runs` returns [`Fault::Repeated`] for
//! duplicate run IDs. `members` requires exactly the keys in `keys`.

use kestrike_tools::measure::reader::{Value, parse};
use kestrike_tools::measure::sha256::is_hex;
use kestrike_tools::measure::targets::Targets;

use super::exact::Exact;

pub(super) const KIND: &str = "ebs";
pub(super) const TARGETS: &str = "targets-ebs.json";
pub(super) const RUNS: &str = "runs-ebs.jsonl";
pub(super) const CELL: &str = "cell-ebs.md";
pub(super) const VERDICTS: &str = "verdict-ebs.md";

pub(super) fn targets(bytes: &[u8]) -> Result<Vec<Target>, Fault> {
    let held = Targets::read(bytes, KIND).map_err(|refusal| form(TARGETS, refusal.to_string()))?;
    let root = parse(bytes).map_err(|fault| form(TARGETS, fault.to_string()))?;
    let [_, rows] = members(&root, ["kind", "targets"]).map_err(|reason| form(TARGETS, reason))?;
    let rows = match rows {
        Value::Array(rows) if rows.len() == held.ids().len() => rows,
        _ => {
            return Err(form(
                TARGETS,
                "targets is no array of the rows the judge reads",
            ));
        }
    };
    let read = |(row, id): (&Value, &String)| {
        target(row, id).map_err(|reason| form(TARGETS, format!("{id}: {reason}")))
    };
    rows.iter().zip(held.ids()).map(read).collect()
}

pub(super) fn runs(text: &str) -> Result<Vec<Run>, Fault> {
    let Some(lines) = text.strip_suffix('\n') else {
        return Err(form(RUNS, "the last line ends with no line feed"));
    };
    let mut runs: Vec<Run> = Vec::new();
    for (at, line) in lines.split('\n').enumerate() {
        let run = run(line).map_err(|reason| form(RUNS, format!("line {}: {reason}", at + 1)))?;
        if runs.iter().any(|held| held.id == run.id) {
            return Err(Fault::Repeated(run.id));
        }
        runs.push(run);
    }
    Ok(runs)
}

pub(super) fn verdicts(text: &str) -> Result<Vec<Verdict>, Fault> {
    let header = "| Target | Head | Runs | Values | Median | Met line | State |";
    let rows = table(text, "## Verdicts", header).map_err(|reason| form(VERDICTS, reason))?;
    let read = |(at, cells): (usize, Vec<&str>)| {
        let refused = || form(VERDICTS, format!("line {at} holds a cell of another form"));
        verdict(&cells).ok_or_else(refused)
    };
    rows.into_iter().map(read).collect()
}

fn members<'v, const N: usize>(
    value: &'v Value,
    keys: [&str; N],
) -> Result<[&'v Value; N], String> {
    let Value::Object(held) = value else {
        return Err("is no object".to_owned());
    };
    if let Some((key, _)) = held.iter().find(|(key, _)| !keys.contains(&key.as_str())) {
        return Err(format!("holds the unknown member {key:?}"));
    }
    let found = keys
        .iter()
        .map(|key| {
            let member = held.iter().find(|(name, _)| name == key);
            member
                .map(|(_, value)| value)
                .ok_or_else(|| format!("lacks the member {key:?}"))
        })
        .collect::<Result<Vec<&Value>, String>>()?;
    found
        .try_into()
        .map_err(|_| "holds another count of members".to_owned())
}

const TARGET_MEMBERS: [&str; 10] = [
    "id",
    "measure",
    "unit",
    "direction",
    "value",
    "noise_floor",
    "runs",
    "rule",
    "controlled_by",
    "evidence",
];

#[rustfmt::skip]
const RUN_MEMBERS: [&str; 15] = [
    "binary_sha256", "class", "commit", "ended", "host", "kind", "lock_sha256", "record_sha256",
    "results", "run", "seal", "seal_sha256", "started", "state", "toolchain",
];

const RESULT_MEMBERS: [&str; 4] = ["target", "value", "low", "high"];

const EXPLAINED: [&str; 8] = [
    "record", "path", "anchor", "blob", "series", "cache", "device", "both",
];

const SOURCE: &str = "each run's record, ";
const STATED: &str = "`runs-ebs.jsonl` holds ";

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Fault {
    Form {
        file: &'static str,
        reason: String,
    },
    Repeated(String),
    Unresolved {
        by: String,
        pointer: String,
    },
    NoValue {
        run: String,
        target: String,
    },
    Differs {
        row: String,
        figure: &'static str,
        written: String,
        computed: String,
    },
    Cell {
        run: String,
        member: String,
        written: String,
        recorded: String,
    },
}

pub(super) fn form(file: &'static str, reason: impl Into<String>) -> Fault {
    Fault::Form {
        file,
        reason: reason.into(),
    }
}

#[derive(Debug)]
pub(super) struct Target {
    pub(super) id: String,
    pub(super) unit: String,
    pub(super) below: bool,
    pub(super) value: Exact,
    pub(super) floor: Exact,
    pub(super) runs: usize,
    pub(super) cited: Vec<String>,
    pub(super) files: Vec<[String; 3]>,
}

#[derive(Debug)]
pub(super) struct Run {
    pub(super) id: String,
    pub(super) class: String,
    pub(super) commit: String,
    pub(super) binary: String,
    pub(super) host: Vec<(String, String)>,
    pub(super) results: Vec<(String, Exact)>,
}

#[derive(Debug)]
pub(super) struct Verdict {
    pub(super) target: String,
    pub(super) head: String,
    pub(super) runs: Vec<String>,
    pub(super) values: Vec<Exact>,
    pub(super) median: Exact,
    pub(super) line: String,
    pub(super) state: String,
}

impl Run {
    pub(super) fn value(&self, target: &str) -> Result<Exact, Fault> {
        let mut held = self.results.iter().filter(|(name, _)| name == target);
        match (held.next(), held.next()) {
            (Some((_, value)), None) => Ok(*value),
            _ => Err(Fault::NoValue {
                run: self.id.clone(),
                target: target.to_owned(),
            }),
        }
    }
}

fn text<'v>(value: &'v Value, key: &str) -> Result<&'v str, String> {
    match value {
        Value::Text(text) => Ok(text),
        _ => Err(format!("{key} is no string")),
    }
}

fn number(value: &Value, key: &str) -> Result<Exact, String> {
    let read = match value {
        Value::Integer(integer) => Exact::read(&integer.to_string()),
        Value::Decimal(token) => Exact::read(token),
        _ => None,
    };
    read.ok_or_else(|| format!("{key} is no decimal of at most 18 whole and 9 fraction digits"))
}

fn target(row: &Value, id: &str) -> Result<Target, String> {
    let [
        _,
        measure,
        unit,
        direction,
        value,
        floor,
        runs,
        rule,
        controlled,
        evidence,
    ] = members(row, TARGET_MEMBERS)?;
    if format!("{KIND}.{}", text(measure, "measure")?) != id {
        return Err("measure is another measure than the id's".to_owned());
    }
    let below = match text(direction, "direction")? {
        "below" => true,
        "above" => false,
        other => return Err(format!("direction reads {other:?}")),
    };
    if text(rule, "rule")? != "median" {
        return Err("rule reads another word than median".to_owned());
    }
    if !["cache", "device", "both"].contains(&text(controlled, "controlled_by")?) {
        return Err("controlled_by is none of cache, device and both".to_owned());
    }
    let runs = match runs {
        Value::Integer(runs) => usize::try_from(*runs).map_err(|error| error.to_string())?,
        _ => return Err("runs is no integer".to_owned()),
    };
    let Value::Array(pointers) = evidence else {
        return Err("evidence is no array".to_owned());
    };
    let (mut cited, mut files) = (Vec::new(), Vec::new());
    for pointer in pointers {
        if let Ok([record, run]) = members(pointer, ["record", "id"]) {
            if text(record, "record")? != "runs.jsonl" {
                return Err("a pointer names another record than runs.jsonl".to_owned());
            }
            let run = text(run, "id")?.to_owned();
            if cited.contains(&run) {
                return Err(format!("the row cites {run} twice"));
            }
            cited.push(run);
        } else {
            let file = members(pointer, ["path", "anchor", "blob"])?;
            let [path, anchor, blob] = file.map(|member| text(member, "a file pointer's member"));
            files.push([path?.to_owned(), anchor?.to_owned(), blob?.to_owned()]);
        }
    }
    Ok(Target {
        id: id.to_owned(),
        unit: text(unit, "unit")?.to_owned(),
        below,
        value: number(value, "value")?,
        floor: number(floor, "noise_floor")?,
        runs,
        cited,
        files,
    })
}

fn run(line: &str) -> Result<Run, String> {
    let row = parse(line.as_bytes()).map_err(|fault| fault.to_string())?;
    let [
        binary,
        class,
        commit,
        ended,
        host,
        kind,
        lock,
        record,
        results,
        run,
        seal,
        sealed,
        started,
        state,
        toolchain,
    ] = members(&row, RUN_MEMBERS)?;
    let digests = [
        (binary, "binary_sha256"),
        (lock, "lock_sha256"),
        (record, "record_sha256"),
        (sealed, "seal_sha256"),
    ];
    for (digest, key) in digests {
        if !is_hex(text(digest, key)?) {
            return Err(format!("{key} is no SHA-256 in lowercase hexadecimal"));
        }
    }
    let (id, class) = (text(run, "run")?, text(class, "class")?);
    let word = match class {
        "baseline" => "series",
        "noise" | "candidate" => class,
        other => return Err(format!("class reads {other:?}")),
    };
    let parts: Vec<&str> = id.split('-').collect();
    if parts.len() != 4 || parts[0] != word || parts[1] != KIND {
        return Err(format!(
            "the id {id:?} is no id of four parts for the class {class}"
        ));
    }
    if text(kind, "kind")? != KIND || text(state, "state")? != "complete" {
        return Err(format!("{id} is no complete run of the kind {KIND}"));
    }
    text(seal, "seal")?;
    text(toolchain, "toolchain")?;
    match (started, ended) {
        (Value::Integer(started), Value::Integer(ended)) if started <= ended => {}
        _ => return Err(format!("{id} holds no start at or ahead of its end")),
    }
    let Value::Object(host) = host else {
        return Err("host is no object".to_owned());
    };
    let host = host
        .iter()
        .map(|(name, value)| match value {
            Value::Text(text) => Ok((name.clone(), text.clone())),
            Value::Integer(integer) => Ok((name.clone(), integer.to_string())),
            _ => Err(format!("host.{name} is neither a string nor an integer")),
        })
        .collect::<Result<Vec<_>, String>>()?;
    let Value::Array(entries) = results else {
        return Err("results is no array".to_owned());
    };
    let mut held = Vec::new();
    for entry in entries {
        let [target, value, low, high] = members(entry, RESULT_MEMBERS)?;
        let target = text(target, "target")?;
        let value = number(value, "value")?;
        if value < number(low, "low")? || value > number(high, "high")? {
            return Err(format!(
                "the value of {target} stands outside its low and high"
            ));
        }
        held.push((target.to_owned(), value));
    }
    Ok(Run {
        id: id.to_owned(),
        class: class.to_owned(),
        commit: text(commit, "commit")?.to_owned(),
        binary: text(binary, "binary_sha256")?.to_owned(),
        host,
        results: held,
    })
}

fn table<'t>(
    text: &'t str,
    heading: &str,
    header: &str,
) -> Result<Vec<(usize, Vec<&'t str>)>, String> {
    let mut lines = text
        .lines()
        .enumerate()
        .skip_while(|(_, line)| *line != heading);
    if lines.next().is_none() {
        return Err(format!("no line reads {heading:?}"));
    }
    let rows: Vec<(usize, &str)> = lines
        .take_while(|(_, line)| !line.starts_with("## "))
        .filter(|(_, line)| line.starts_with('|'))
        .map(|(at, line)| (at + 1, line))
        .collect();
    let columns = header.matches('|').count().saturating_sub(1);
    let rule = format!("|{}", "---|".repeat(columns));
    match rows.as_slice() {
        [(_, first), (_, second), ..] if *first == header && *second == rule => {}
        _ => {
            return Err(format!(
                "the table under {heading:?} opens with another header"
            ));
        }
    }
    let cells = |(at, line): &(usize, &'t str)| {
        let inner = line
            .strip_prefix('|')
            .and_then(|rest| rest.strip_suffix('|'));
        let cells: Vec<&str> = inner
            .map(|inner| inner.split('|').map(str::trim).collect())
            .unwrap_or_default();
        match cells.len() == columns {
            true => Ok((*at, cells)),
            false => Err(format!("line {at} holds {} cells", cells.len())),
        }
    };
    rows.iter().skip(2).map(cells).collect()
}

fn ticked(cell: &str) -> Option<Vec<&str>> {
    let parts: Vec<&str> = cell.split('`').collect();
    (parts.len() % 2 == 1).then(|| parts.iter().skip(1).step_by(2).copied().collect())
}

pub(super) fn cell(text: &str) -> Result<Vec<(String, String)>, Fault> {
    let fault = |reason: String| form(CELL, reason);
    let words = EXPLAINED
        .iter()
        .chain(&TARGET_MEMBERS)
        .chain(&RUN_MEMBERS)
        .chain(&RESULT_MEMBERS);
    for word in words {
        if !text.contains(&format!("`{word}`")) {
            return Err(fault(format!("the file explains no `{word}`")));
        }
    }
    let mut facts: Vec<(String, String)> = Vec::new();
    let rows = table(text, "## The cell", "| Fact | Value | Source |").map_err(fault)?;
    for (at, cells) in rows {
        let Some(source) = cells[2].strip_prefix(SOURCE) else {
            continue;
        };
        let (members, values) = (ticked(source), ticked(cells[1]));
        let (Some([member]), Some([value])) = (members.as_deref(), values.as_deref()) else {
            return Err(fault(format!(
                "line {at} holds no one member and one value"
            )));
        };
        let Some(name) = member.strip_prefix("host.") else {
            return Err(fault(format!("line {at} names no member of host")));
        };
        if facts.iter().any(|(held, _)| held == name) {
            return Err(fault(format!("line {at} states host.{name} again")));
        }
        facts.push((name.to_owned(), (*value).to_owned()));
    }
    Ok(facts)
}

pub(super) fn stated(text: &str) -> Result<(usize, String), Fault> {
    let refused = || {
        form(
            CELL,
            "no one line states the rows and the SHA-256 of the runs file",
        )
    };
    let mut lines = text.lines().filter_map(|line| line.strip_prefix(STATED));
    let (Some(rest), None) = (lines.next(), lines.next()) else {
        return Err(refused());
    };
    let (rows, rest) = rest.split_once(' ').ok_or_else(refused)?;
    let digest = ticked(rest).and_then(|spans| spans.first().copied());
    let counted = rows.bytes().all(|byte| byte.is_ascii_digit());
    match (rows.parse::<usize>(), digest) {
        (Ok(rows), Some(digest)) if counted && is_hex(digest) => Ok((rows, digest.to_owned())),
        _ => Err(refused()),
    }
}

fn verdict(cells: &[&str]) -> Option<Verdict> {
    let [target, head, runs, values, median, line, state] = cells else {
        return None;
    };
    fn spans(cell: &str) -> Option<Vec<&str>> {
        let spans = ticked(cell)?;
        let whole: Vec<String> = spans.iter().map(|span| format!("`{span}`")).collect();
        (whole.join(" ") == cell).then_some(spans)
    }
    let (target, head, runs) = (spans(target)?, spans(head)?, spans(runs)?);
    let ([target], [head]) = (target.as_slice(), head.as_slice()) else {
        return None;
    };
    let hex = |byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
    if !(12..=40).contains(&head.len()) || !head.bytes().all(hex) {
        return None;
    }
    Some(Verdict {
        target: (*target).to_owned(),
        head: (*head).to_owned(),
        runs: runs.iter().map(|run| (*run).to_owned()).collect(),
        values: values.split(' ').map(Exact::read).collect::<Option<_>>()?,
        median: Exact::read(median)?,
        line: (*line).to_owned(),
        state: (*state).to_owned(),
    })
}
