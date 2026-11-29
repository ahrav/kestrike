use std::ffi::OsString;
use std::fs;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::Duration;

use crate::environ;
use crate::json::{self, Value};
use crate::ownership::PathError;
use crate::process::{self, Interrupt, Interrupted};
use crate::python;
use crate::text::{Text, text};

/// `Ledger` maps row ids to their `judge` and `control.expect` values. Ids compare as [`python::same`]
/// compares them, and a later row of an equal id replaces the value.
pub(super) struct Ledger {
    judges: Vec<(Value, Value)>,
    rules: Vec<(Value, Value)>,
}

impl Ledger {
    /// `new` reads the rows of `invariants` and then of `scenarios`: each row's `id` and `judge`, and the
    /// `expect` of a truthy `control`, `null` where `control` is falsy or lacks `expect`.
    ///
    /// # Errors
    ///
    /// `new` returns the reason where `ledger` or a row is no object, `python::iterated` gives `None` for
    /// a part, a row lacks `id` or `judge`, an id is an array or an object, or a truthy `control` is no
    /// object.
    pub(super) fn new(ledger: &Value) -> Result<Self, Text> {
        let mut rows = Vec::new();
        for part in ["invariants", "scenarios"] {
            if let Some(part) = get(ledger, part)? {
                let members = python::iterated(part)
                    .ok_or_else(|| text!("a ", python::type_name(part), " holds no rows"))?;
                rows.extend(members.iter().cloned());
            }
        }
        let mut judges = Vec::new();
        for row in &rows {
            let id = hashable(member(row, "id")?)?;
            insert(&mut judges, id, member(row, "judge")?);
        }
        let mut rules = Vec::new();
        for row in &rows {
            let expect = match get(row, "control")? {
                Some(control) if python::truthy(control) => {
                    get(control, "expect")?.cloned().unwrap_or(Value::Null)
                }
                _ => Value::Null,
            };
            insert(&mut rules, member(row, "id")?, &expect);
        }
        Ok(Self { judges, rules })
    }
}

fn insert(pairs: &mut Vec<(Value, Value)>, key: &Value, value: &Value) {
    match pairs.iter_mut().find(|(held, _)| python::same(held, key)) {
        Some((_, slot)) => *slot = value.clone(),
        None => pairs.push((key.clone(), value.clone())),
    }
}

/// # Errors
///
/// `lookup` returns the reason where `key` is an array or an object.
fn lookup<'a>(pairs: &'a [(Value, Value)], key: &Value) -> Result<Option<&'a Value>, Text> {
    let key = hashable(key)?;
    Ok(pairs
        .iter()
        .find(|(held, _)| python::same(held, key))
        .map(|(_, value)| value))
}

fn hashable(value: &Value) -> Result<&Value, Text> {
    match value {
        Value::Array(_) | Value::Object(_) => {
            Err(text!("a ", python::type_name(value), " serves as a row id"))
        }
        _ => Ok(value),
    }
}

/// # Errors
///
/// `member` returns the reason where `value` is no object or lacks `name`.
fn member<'a>(value: &'a Value, name: &str) -> Result<&'a Value, Text> {
    get(value, name)?.ok_or_else(|| text!("no member ", Text::from(name).repr()))
}

/// # Errors
///
/// `get` returns the reason where `value` is no object.
fn get<'a>(value: &'a Value, name: &str) -> Result<Option<&'a Value>, Text> {
    match value {
        Value::Object(object) => Ok(object.get(name)),
        _ => Err(text!(
            "a ",
            python::type_name(value),
            " holds no member ",
            Text::from(name).repr()
        )),
    }
}

pub(super) struct Judging<'a> {
    pub(super) scratch: &'a Path,
    pub(super) environ: &'a [(OsString, OsString)],
    pub(super) interrupt: &'a Interrupt,
    pub(super) limit: Duration,
    pub(super) ledger: &'a Ledger,
}

#[cfg(test)]
thread_local! {
    pub(super) static LIMITS: std::cell::RefCell<Vec<Duration>> = const {
        std::cell::RefCell::new(Vec::new())
    };
}

enum Failed {
    Reason(Text),
    Interrupted(Interrupted),
}

impl From<Text> for Failed {
    fn from(reason: Text) -> Self {
        Self::Reason(reason)
    }
}

pub(super) fn replayed(
    judging: &Judging<'_>,
    receipt: &Path,
    data: &Value,
) -> Result<Result<Vec<Text>, Text>, Interrupted> {
    match replay(judging, receipt, data) {
        Ok(lines) => Ok(Ok(lines)),
        Err(Failed::Reason(reason)) => Ok(Err(reason)),
        Err(Failed::Interrupted(stop)) => Err(stop),
    }
}

fn replay(judging: &Judging<'_>, receipt: &Path, data: &Value) -> Result<Vec<Text>, Failed> {
    let where_ = Text::from_os(receipt.as_os_str());
    let key = member(data, "key")?;
    let run_id = member(member(data, "run")?, "run_id")?;
    let Value::String(run_id) = run_id else {
        return Err(text!("a ", python::type_name(run_id), " serves as a run id").into());
    };
    let evidence = evidence(run_id);
    let row = member(key, "row")?;
    let judge = lookup(&judging.ledger.judges, row)?
        .ok_or_else(|| text!("the ledger names no row ", python::repr(row)))?;
    let Value::String(judge) = judge else {
        return Err(text!("a ", python::type_name(judge), " serves as a judge").into());
    };
    let words = judge.split();
    let [file, word] = words.as_slice() else {
        return Err(text!("the judge ", judge.repr(), " is not two words").into());
    };
    let directory = judging
        .scratch
        .join(receipt.parent().unwrap_or(Path::new("")));
    fs::create_dir_all(&directory)
        .map_err(|error| Text::from(PathError::new(&directory, error).to_string()))?;
    let words = [
        file,
        word,
        &Text::from("--evidence"),
        &evidence,
        &Text::from("--receipt"),
        &where_,
    ];
    let arguments = words
        .iter()
        .map(|word| {
            word.to_os()
                .ok_or_else(|| text!(word.repr(), " holds a surrogate that no byte encodes"))
        })
        .collect::<Result<Vec<_>, Text>>()?;
    judging.interrupt.check().map_err(Failed::Interrupted)?;
    let output = started(judging, &arguments)?;
    let code = python::returncode(output.status);
    let stdout = decoded(output.stdout, "standard output")?;
    let stderr = decoded(output.stderr, "standard error")?;
    let mut lines = Vec::new();
    let written = match read_json(&judging.scratch.join(receipt)) {
        Ok(written) => written,
        Err(reason) => {
            lines.extend(build(&where_, key)?);
            lines.push(text!(
                where_,
                " has no receipt of its judge to compare with on ",
                evidence,
                ": ",
                reason,
                "; the judge exits ",
                code,
                " with ",
                tail(&stderr.strip(), 300).repr()
            ));
            return Ok(lines);
        }
    };
    let names = differences(data, &written)?;
    let outcome = member(member(&written, "key")?, "outcome")?;
    let rule = lookup(&judging.ledger.rules, row)?
        .cloned()
        .unwrap_or(Value::Null);
    lines.extend(build(&where_, key)?);
    if !names.is_empty() {
        lines.push(text!(
            where_,
            " differs in ",
            Text::join(", ", &names),
            " from the receipt its judge writes on ",
            evidence,
            "; the judge exits ",
            code,
            " with ",
            stdout.strip().repr()
        ));
    }
    if !python::equal(&expected(code), outcome) {
        lines.push(text!(
            where_,
            ": its judge exits ",
            code,
            " and writes the outcome ",
            python::repr(outcome),
            " on ",
            evidence,
            ", which is not the outcome of that exit"
        ));
    }
    if python::equal(outcome, &Value::String(Text::from("broken"))) {
        let held = match &rule {
            Value::String(rule) => holds(member(member(&written, "key")?, "detail")?, rule)?,
            _ => false,
        };
        if !held {
            lines.push(text!(
                where_,
                " is broken and its detail holds no rule text the row expects of a control: ",
                python::repr(&rule)
            ));
        }
    }
    Ok(lines)
}

fn started(judging: &Judging<'_>, arguments: &[OsString]) -> Result<Output, Failed> {
    #[cfg(test)]
    LIMITS.with_borrow_mut(|limits| limits.push(judging.limit));
    let mut command = Command::new("python3");
    command
        .args(["-I", "-B"])
        .args(arguments)
        .current_dir(judging.scratch)
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    environ::give(&mut command, judging.environ);
    let child = command
        .spawn()
        .map_err(|error| text!("python3 cannot be started: ", error.to_string()))?;
    match process::captured_within(child, judging.limit, judging.interrupt) {
        Err(stop) => Err(Failed::Interrupted(stop)),
        Ok(Err(error)) => {
            Err(text!("the judge's run cannot be followed: ", error.to_string()).into())
        }
        Ok(Ok(None)) => {
            Err(text!("the judge ran past ", seconds(judging.limit), " seconds").into())
        }
        Ok(Ok(Some(output))) => Ok(output),
    }
}

fn seconds(limit: Duration) -> String {
    if limit.subsec_nanos() == 0 {
        limit.as_secs().to_string()
    } else {
        limit.as_secs_f64().to_string()
    }
}

/// `decoded` reads a judge's output as UTF-8 and reads `\r\n` and `\r` as `\n`.
fn decoded(bytes: Vec<u8>, stream: &str) -> Result<Text, Text> {
    String::from_utf8(bytes)
        .map(|output| Text::from(crate::text::newlines(output)))
        .map_err(|_| text!("the judge's ", stream, " is not UTF-8"))
}

fn tail(text: &Text, count: usize) -> Text {
    let codes: Vec<u32> = text.code_points().collect();
    let kept = &codes[codes.len().saturating_sub(count)..];
    Text::from_code_points(kept.iter().copied()).expect("the code points of a text")
}

/// # Errors
///
/// `read_json` returns the reason the read, the UTF-8 decoding or the parse fails.
pub(super) fn read_json(path: &Path) -> Result<Value, String> {
    let bytes = fs::read(path).map_err(|error| error.to_string())?;
    let text = String::from_utf8(bytes).map_err(|error| error.to_string())?;
    json::parse(&text).map_err(|error| error.to_string())
}

const VOLATILE: [(&str, &str); 2] = [("run", "judged"), ("run", "interpreter")];

fn differences(stored: &Value, written: &Value) -> Result<Vec<Text>, Text> {
    let (Value::Object(stored), Value::Object(written)) = (stored, written) else {
        return Err(text!(
            "the judge's receipt is a ",
            python::type_name(written),
            ", which holds no fields"
        ));
    };
    let mut names = Vec::new();
    for part in keys(stored, written) {
        match (stored.get_text(&part), written.get_text(&part)) {
            (Some(Value::Object(one)), Some(Value::Object(other))) => {
                for name in keys(one, other) {
                    let volatile = VOLATILE
                        .iter()
                        .any(|(top, field)| part == *top && name == *field);
                    if !volatile && differ(one.get_text(&name), other.get_text(&name)) {
                        names.push(text!(part, ".", name));
                    }
                }
            }
            (one, other) => {
                if differ(one, other) {
                    names.push(part);
                }
            }
        }
    }
    Ok(names)
}

fn keys(one: &json::Object, other: &json::Object) -> Vec<Text> {
    let mut keys: Vec<Text> = one
        .iter()
        .chain(other.iter())
        .map(|(key, _)| key.clone())
        .collect();
    keys.sort();
    keys.dedup();
    keys
}

fn differ(one: Option<&Value>, other: Option<&Value>) -> bool {
    match (one, other) {
        (Some(one), Some(other)) => !python::equal(one, other),
        _ => true,
    }
}

fn expected(code: i32) -> Value {
    let outcome = match code {
        0 => "held",
        1 => "broken",
        2 => "invalid",
        3 => "incomplete",
        _ => return Value::Null,
    };
    Value::String(Text::from(outcome))
}

fn holds(detail: &Value, rule: &Text) -> Result<bool, Text> {
    let rule_value = Value::String(rule.clone());
    match detail {
        Value::String(detail) => Ok(detail.contains(rule)),
        Value::Array(items) => Ok(items.iter().any(|item| python::same(item, &rule_value))),
        Value::Object(object) => Ok(object.get_text(rule).is_some()),
        _ => Err(text!(
            "a ",
            python::type_name(detail),
            " detail holds no text"
        )),
    }
}

pub(super) fn build(where_: &Text, record: &Value) -> Result<Vec<Text>, Text> {
    let build = get(record, "system_build")?.cloned().unwrap_or(Value::Null);
    let digits = |text: &str| {
        text.len() == 64
            && text
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    };
    if matches!(&build, Value::String(text) if text.to_str().is_some_and(digits)) {
        return Ok(Vec::new());
    }
    Ok(vec![text!(
        where_,
        " has system_build ",
        python::repr(&build),
        ", not 64 lowercase hexadecimal digits"
    )])
}

fn evidence(run_id: &Text) -> Text {
    let joined = if run_id.starts_with(&Text::from("/")) {
        run_id.clone()
    } else {
        text!("chaos/runs/", run_id)
    };
    let slash = u32::from('/');
    let codes: Vec<u32> = joined.code_points().collect();
    let mut path = Text::from(
        match codes.iter().take_while(|&&code| code == slash).count() {
            0 => "",
            2 => "//",
            _ => "/",
        },
    );
    let mut first = true;
    for part in codes.split(|&code| code == slash) {
        if part.is_empty() || part == [u32::from('.')] {
            continue;
        }
        if !first {
            path.push_str("/");
        }
        first = false;
        path.push_text(
            &Text::from_code_points(part.iter().copied()).expect("the code points of a text"),
        );
    }
    path
}
