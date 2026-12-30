use crate::measure::reader::{self, Value};
use crate::measure::sha256;
use crate::measure::tape::quoted;
use crate::measure::workload::Workload;
use crate::tools::measure_judge::held_number;

use super::inputs::Inputs;

pub(super) const FORM: u64 = 1;
pub(super) const RECORD_MAX_BYTES: usize = 65_536;
const RECEIPT_FORM: u64 = 1;
const RECEIPT_KEYS: [&str; 7] = [
    "form",
    "workload_sha256",
    "job_sha256",
    "arguments",
    "device",
    "output_sha256",
    "status",
];
const DEVICE_KEYS: [&str; 7] = ["path", "word", "dev", "ino", "rdev", "type", "length"];
const RECEIPT_MEMBERS: [&str; 5] = [
    "job_sha256",
    "arguments",
    "device",
    "output_sha256",
    "status",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Opened {
    Block { rdev: u64 },
    Regular { dev: u64, ino: u64 },
}

#[derive(Clone, Copy)]
pub(super) struct Held<'h> {
    pub(super) opened: Opened,
    pub(super) workload: &'h Workload,
    pub(super) job_sha256: &'h str,
    pub(super) device: &'h str,
    pub(super) fio: &'h str,
    pub(super) output: &'h str,
    pub(super) job: &'h str,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Collected {
    samples_sha256: Option<String>,
    receipt: Option<[String; 5]>,
    fio_version: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Outcome {
    Judged(usize),
    Refused,
}

pub(super) struct Facts<'f> {
    pub(super) inputs: &'f Inputs,
    pub(super) kind: &'f str,
    pub(super) tools_sha256: &'f str,
    pub(super) workload_sha256: &'f str,
    pub(super) targets_sha256: Option<&'f str>,
}

fn member<'v>(members: &'v [(String, Value)], key: &str) -> Option<&'v Value> {
    let found = members.iter().find(|(name, _)| name == key);
    found.map(|(_, value)| value)
}

fn written(value: &Value) -> String {
    match value {
        Value::Null => "null".to_owned(),
        Value::Bool(flag) => flag.to_string(),
        Value::Integer(number) => number.to_string(),
        Value::Decimal(number) => number.clone(),
        Value::Text(text) => quoted(text),
        Value::Array(items) => {
            let items: Vec<String> = items.iter().map(written).collect();
            format!("[{}]", items.join(", "))
        }
        Value::Object(members) => {
            let members: Vec<String> = members
                .iter()
                .map(|(name, value)| format!("{}: {}", quoted(name), written(value)))
                .collect();
            format!("{{{}}}", members.join(", "))
        }
    }
}

fn exactly<'v, const N: usize>(
    value: &'v Value,
    keys: [&str; N],
    at: &str,
) -> Result<[&'v Value; N], String> {
    let Value::Object(members) = value else {
        return Err(format!("{at} is no JSON object"));
    };
    let mut values = Vec::with_capacity(N);
    for key in keys {
        values.push(member(members, key).ok_or_else(|| format!("{at} holds no {key}"))?);
    }
    match (members.len() == N, <[&Value; N]>::try_from(values)) {
        (true, Ok(values)) => Ok(values),
        _ => Err(format!(
            "{at} holds a member that form {RECEIPT_FORM} does not name"
        )),
    }
}

/// `bound` returns the receipt's members that the record states and the receipt's `device.word`.
pub(super) fn bound(
    receipt: &[u8],
    samples_sha256: &str,
    held: &Held<'_>,
) -> Result<([String; 5], String), String> {
    let line = std::str::from_utf8(receipt)
        .ok()
        .and_then(|text| text.strip_suffix('\n'))
        .filter(|line| !line.contains('\n'))
        .ok_or("the receipt is not one line of UTF-8 ended by a line feed")?;
    let parsed = reader::parse(line.as_bytes())
        .map_err(|fault| format!("the receipt is unreadable: {fault}"))?;
    let Value::Object(members) = &parsed else {
        return Err("the receipt is no JSON object".to_owned());
    };
    match member(members, "form") {
        Some(Value::Integer(RECEIPT_FORM)) => {}
        Some(Value::Integer(form)) => {
            return Err(format!("the receipt is of form {form}, not {RECEIPT_FORM}"));
        }
        _ => return Err("the receipt holds no integer form".to_owned()),
    }
    let [_, workload, job, arguments, device, output, status] =
        exactly(&parsed, RECEIPT_KEYS, "the receipt")?;
    let [path, word, dev, ino, rdev, kind, length] =
        exactly(device, DEVICE_KEYS, "the receipt's device")?;
    let digest = |value: &'_ Value, key: &str| match value {
        Value::Text(text) if sha256::is_hex(text) => Ok(text.clone()),
        _ => Err(format!(
            "the receipt's {key} is no SHA-256 in lowercase hexadecimal digits"
        )),
    };
    if digest(output, "output_sha256")? != samples_sha256 {
        return Err("the receipt is of another output than the samples read".to_owned());
    }
    if digest(workload, "workload_sha256")? != held.workload.sha256() {
        return Err("the receipt is of another workload file than the one read".to_owned());
    }
    if digest(job, "job_sha256")? != held.job_sha256 {
        return Err("the receipt is of another fio-job text than the workload derives".to_owned());
    }
    if *status != Value::Integer(0) {
        return Err("the receipt's status is not fio's exit status 0".to_owned());
    }
    let (Value::Text(path), Value::Text(word)) = (path, word) else {
        return Err("the receipt's device.path and device.word are not both strings".to_owned());
    };
    if path != held.device {
        return Err(format!(
            "the receipt is of the device {path:?}, not of KESTRIKE_CELL_DEVICE"
        ));
    }
    if held_number(word).is_none() {
        return Err(format!(
            "the receipt's device.word {word:?} is no /proc/self/fd/0/N of a descriptor number N"
        ));
    }
    let span = u128::from(held.workload.volume_gib()) << 30;
    let command = [
        Value::Text(held.fio.to_owned()),
        Value::Text(format!("--filename={word}")),
        Value::Text(format!("--size={span}")),
        Value::Text("--output-format=json".to_owned()),
        Value::Text(format!("--output={}", held.output)),
        Value::Text(held.job.to_owned()),
    ];
    if !matches!(arguments, Value::Array(words) if words.as_slice() == command.as_slice()) {
        return Err(
            "the receipt's arguments are not the fio command of this run for its device word \
             and the span"
                .to_owned(),
        );
    }
    for (key, value) in [
        ("dev", dev),
        ("ino", ino),
        ("rdev", rdev),
        ("length", length),
    ] {
        if !matches!(value, Value::Integer(_)) {
            return Err(format!("the receipt's device.{key} is no whole number"));
        }
    }
    let admitted = match (kind, held.opened) {
        (Value::Text(kind), Opened::Block { rdev: opened }) if kind == "block" => {
            *rdev == Value::Integer(opened)
        }
        (Value::Text(kind), Opened::Regular { dev: on, ino: at }) if kind == "regular" => {
            *dev == Value::Integer(on) && *ino == Value::Integer(at)
        }
        (Value::Text(kind), _) if kind == "block" || kind == "regular" => false,
        _ => return Err("the receipt's device.type is neither block nor regular".to_owned()),
    };
    if !admitted {
        return Err(
            "the receipt is of another file than the one the admission opened at \
             KESTRIKE_CELL_DEVICE"
                .to_owned(),
        );
    }
    let members = [job, arguments, device, output, status].map(written);
    Ok((members, word.clone()))
}

/// `stated` parses one JSON object starting at the first `{` and returns separate results for
/// `fio version` and `global options.filename`.
fn stated(samples: &[u8]) -> (Result<String, String>, Result<Option<String>, String>) {
    let parsed = samples
        .iter()
        .position(|byte| *byte == b'{')
        .ok_or("the samples hold no JSON object".to_owned())
        .and_then(|from| {
            reader::parse(&samples[from..])
                .map_err(|fault| format!("the samples are unreadable: {fault}"))
        });
    let root = match &parsed {
        Ok(Value::Object(root)) => root,
        Ok(_) => {
            let fault = "the samples are no JSON object".to_owned();
            return (Err(fault.clone()), Err(fault));
        }
        Err(fault) => return (Err(fault.clone()), Err(fault.clone())),
    };
    let version = match member(root, "fio version") {
        Some(Value::Text(version)) => Ok(version.clone()),
        _ => Err("the samples hold no string fio version".to_owned()),
    };
    let name = match member(root, "global options") {
        None => Ok(None),
        Some(Value::Object(global)) => match member(global, "filename") {
            None => Ok(None),
            Some(Value::Text(name)) => Ok(Some(name.clone())),
            Some(_) => Err("the samples' global file name is no string".to_owned()),
        },
        Some(_) => Err("the samples' global options are no JSON object".to_owned()),
    };
    (version, name)
}

impl Collected {
    fn whole(&self) -> bool {
        self.samples_sha256.is_some() && self.receipt.is_some() && self.fio_version.is_some()
    }

    pub(super) fn of(
        samples: Result<&[u8], String>,
        receipt: Result<&[u8], String>,
        held: &Held<'_>,
    ) -> (Collected, Result<(), String>) {
        let mut kept = Collected::default();
        let mut faults = Vec::new();
        let named = match samples {
            Ok(bytes) => {
                kept.samples_sha256 = Some(sha256::hex(bytes));
                let (version, name) = stated(bytes);
                match version {
                    Ok(version) => kept.fio_version = Some(version),
                    Err(fault) => faults.push(fault),
                }
                Some(name)
            }
            Err(fault) => {
                faults.push(fault);
                None
            }
        };
        match (receipt, named.zip(kept.samples_sha256.as_deref())) {
            (Ok(bytes), Some((name, digest))) => {
                let bound = bound(bytes, digest, held).and_then(|(members, word)| match name {
                    Ok(Some(name)) if name != word => Err(format!(
                        "the samples' global file name {name:?} is not the receipt's device \
                         word"
                    )),
                    Ok(_) => Ok(members),
                    Err(fault) => Err(fault),
                });
                match bound {
                    Ok(members) => kept.receipt = Some(members),
                    Err(fault) => faults.push(fault),
                }
            }
            (Ok(_), None) => {}
            (Err(fault), _) => faults.push(fault),
        }
        let first = faults.into_iter().next();
        (kept, first.map_or(Ok(()), Err))
    }
}

fn number(token: &str) -> Option<(u128, usize)> {
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    let (whole, fraction) = match token.split_once('.') {
        Some((whole, fraction)) => (whole, fraction),
        None => (token, ""),
    };
    let canonical = whole == "0" || !whole.starts_with('0');
    let parted = token.contains('.');
    if !digits(whole) || !canonical || (parted && !digits(fraction)) {
        return None;
    }
    if parted && ![3, 6].contains(&fraction.len()) {
        return None;
    }
    let scaled = format!("{whole}{fraction}").parse::<u128>().ok()?;
    Some((scaled, fraction.len()))
}

fn measured(line: &str, kind: &str) -> Result<String, String> {
    let refused = |what: &str| format!("the judge's line {line:?} {what}");
    let whole = line
        .strip_suffix('\n')
        .ok_or_else(|| refused("ends in no line feed"))?;
    let body = whole
        .strip_prefix("MEASURE ")
        .ok_or_else(|| refused("is no MEASURE line"))?;
    let framed = || {
        let rest = body.strip_prefix("{\"target\": \"")?.strip_suffix('}')?;
        let (target, rest) = rest.split_once("\", \"value\": ")?;
        let (value, rest) = rest.split_once(", \"low\": ")?;
        let (low, high) = rest.split_once(", \"high\": ")?;
        Some((target, [value, low, high]))
    };
    let (target, tokens) = framed().ok_or_else(|| refused("is not in the judge's form"))?;
    let name = target
        .strip_prefix(kind)
        .and_then(|rest| rest.strip_prefix('.'))
        .ok_or_else(|| refused("names a target of another kind than the workload's"))?;
    let [Some(value), Some(low), Some(high)] = tokens.map(number) else {
        return Err(refused("holds a number in another form than the judge's"));
    };
    if value.1 != low.1 || value.1 != high.1 {
        return Err(refused("holds numbers of several precisions"));
    }
    if low.0 > value.0 || value.0 > high.0 {
        return Err(refused("holds a value outside low to high"));
    }
    let formed = match name.ends_with("-rate") {
        true => value.1 == 0,
        false => value.1 == 3 && low.0 == value.0 && value.0 == high.0,
    };
    if !formed {
        return Err(refused(
            "holds numbers in another form than the judge prints for its target",
        ));
    }
    let [value, low, high] = tokens;
    let printed = format!(
        "MEASURE {{\"target\": {}, \"value\": {value}, \"low\": {low}, \"high\": {high}}}",
        quoted(target),
    );
    match printed == whole {
        true => Ok(name.to_owned()),
        false => Err(refused("is not in the judge's form")),
    }
}

pub(super) fn lines(output: &[u8], kind: &str, expected: &[&str]) -> Result<usize, String> {
    let text = std::str::from_utf8(output)
        .map_err(|_| "the judge's standard output is not UTF-8".to_owned())?;
    let names = text
        .split_inclusive('\n')
        .map(|line| measured(line, kind))
        .collect::<Result<Vec<String>, String>>()?;
    match names == expected {
        true => Ok(names.len()),
        false => Err(format!(
            "the judge printed the targets {names:?} where the run takes {expected:?}"
        )),
    }
}

pub(super) fn text(
    facts: &Facts<'_>,
    collected: &Collected,
    outcome: Outcome,
) -> Result<String, String> {
    let (measures, exit) = match outcome {
        Outcome::Judged(measures) if collected.whole() => (measures, 0),
        Outcome::Judged(_) => {
            return Err(
                "the record of a judged run states every member, and the run's files gave \
                 not all of them"
                    .to_owned(),
            );
        }
        Outcome::Refused => (0, 1),
    };
    let null = || "null".to_owned();
    let stated = |text: Option<&str>| text.map_or_else(null, quoted);
    let receipt = match &collected.receipt {
        Some(members) => members.clone(),
        None => RECEIPT_MEMBERS.map(|_| null()),
    };
    let receipt: Vec<String> = RECEIPT_MEMBERS
        .iter()
        .zip(&receipt)
        .map(|(name, value)| format!("{}: {value}", quoted(name)))
        .collect();
    let inputs = facts.inputs;
    let text = format!(
        "{{\"form\": {FORM}, \"run\": {}, \"kind\": {}, \"class\": {}, \"commit\": {}, \
         \"tools_sha256\": {}, \"workload_sha256\": {}, \"targets_sha256\": {}, \
         \"samples_sha256\": {}, {}, \"fio_version\": {}, \"measures\": {measures}, \
         \"exit\": {exit}}}\n",
        quoted(inputs.run()),
        quoted(facts.kind),
        quoted(inputs.class()),
        quoted(inputs.commit()),
        quoted(facts.tools_sha256),
        quoted(facts.workload_sha256),
        stated(facts.targets_sha256),
        stated(collected.samples_sha256.as_deref()),
        receipt.join(", "),
        stated(collected.fio_version.as_deref()),
    );
    match text.len() > RECORD_MAX_BYTES {
        true => Err(format!(
            "the record of the run holds {} bytes, above {RECORD_MAX_BYTES}",
            text.len()
        )),
        false => Ok(text),
    }
}

pub(super) fn refusal(facts: &Facts<'_>, collected: &Collected) -> Result<String, String> {
    let mut kept = collected.clone();
    if let Ok(text) = text(facts, &kept, Outcome::Refused) {
        return Ok(text);
    }
    kept.fio_version = None;
    if let Ok(text) = text(facts, &kept, Outcome::Refused) {
        return Ok(text);
    }
    kept.receipt = None;
    text(facts, &kept, Outcome::Refused)
}

#[cfg(test)]
#[path = "record_tests.rs"]
mod tests;
