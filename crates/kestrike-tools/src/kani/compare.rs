//! The comparison of two recorded runs of the same declared harnesses, one without the declared CBMC
//! arguments and one under them, each exported with `--export-json`.
//!
//! A harness meets the equality where both runs verify, every check the run under the arguments
//! reports appears in the run without them with the same function, category, description, file,
//! line, column and status, each check only the run without them reports is an unwinding assertion
//! that succeeded, and the covers with their statuses and the count of unreachable checks are the
//! same. [`compare`] prints the report and gives 0 where every harness meets it and 1 where one does
//! not; a record it cannot compare is a tool failure.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fmt::Display;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::compared;
use super::declaration::{Declaration, declaration_with_unlisted};
use super::evidence::{Found, READ_BOUND, read_file};
use crate::genmc::input::parse_json;
use crate::genmc::refusal::{Error, tool_failure};
use crate::json::{self, Integer, Object, Value};
use crate::ownership::PathError;
use crate::paths::pure_bytes;
use crate::python::{int, int_text, repr, str_of, truthy, type_name};
use crate::rust_text::utf8_decoded;
use crate::text::{Text, newlines};

/// One check of an export: function, category, description, file, line, column and status, each
/// as the export holds it.
type Check = [Value; 7];

/// A member of a check's [`Key`] under Python's equality: `true`, `1` and `1.0` are one `Whole`,
/// `false`, `0`, `0.0` and `-0.0` another, a float with a fraction or an infinite one is its bits,
/// every `NaN` that `json.loads` gives is the one float object, and a text equals an equal text alone.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Member {
    Null,
    Whole(Integer),
    Real(u64),
    NotANumber,
    Text(Text),
}

/// The key of a check: two checks have one key where Python's tuple equality holds their seven
/// members equal.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Key([Member; 7]);

/// A harness's checks by [`Key`], each with the form the export gave first and its count.
type Checks = BTreeMap<Key, (Check, u64)>;

/// A harness's status and its checks.
type Run = (Value, Checks);

type Exported = (Value, Value, BTreeMap<Text, Run>);

/// A fault of an export's read. `Shape` is the text of the exception Python raises on that shape,
/// which the export-shape refusal quotes; `Refused` is a refusal of its own and passes unchanged.
enum Unread {
    Shape(String),
    Refused(Error),
}

impl From<String> for Unread {
    fn from(text: String) -> Self {
        Self::Shape(text)
    }
}

/// `raised` is the `repr` of a Python exception of class `class` raised with the one text `message`.
fn raised(class: &str, message: &str) -> String {
    format!("{class}({})", Text::from(message).repr())
}

fn tuple(check: &Check) -> String {
    let members: Vec<String> = check.iter().map(repr).collect();
    format!("({})", members.join(", "))
}

fn get<'v>(value: &'v Value, key: &str) -> Result<&'v Value, String> {
    match value {
        Value::Object(object) => object.get(key).ok_or_else(|| raised("KeyError", key)),
        _ => Err(no_index(value)),
    }
}

fn no_index(value: &Value) -> String {
    raised(
        "TypeError",
        &format!(
            "{} indices must be integers or slices, not str",
            type_word(value)
        ),
    )
}

fn type_word(value: &Value) -> &'static str {
    match value {
        Value::Array(_) => "list",
        Value::String(_) => "string",
        _ => "object",
    }
}

/// `items` borrows an array's elements and gives none for an empty string or object. Python
/// iterates a nonempty string or object as strings, so the read ends at the first of them:
/// `items` returns `Err(of_string(&Value::String(Text::new())))`. The empty string represents
/// that first element in the caller's read of an element.
fn items(value: &Value, of_string: fn(&Value) -> String) -> Result<&[Value], String> {
    match value {
        Value::Array(items) => Ok(items),
        Value::String(text) if text.is_empty() => Ok(&[]),
        Value::Object(object) if object.is_empty() => Ok(&[]),
        Value::String(_) | Value::Object(_) => Err(of_string(&Value::String(Text::new()))),
        _ => Err(raised(
            "TypeError",
            &format!("'{}' object is not iterable", type_name(value)),
        )),
    }
}

fn no_get(value: &Value) -> String {
    raised(
        "AttributeError",
        &format!("'{}' object has no attribute 'get'", type_name(value)),
    )
}

fn member(value: &Value) -> Result<Member, String> {
    Ok(match value {
        Value::Null => Member::Null,
        Value::Bool(flag) => Member::Whole(Integer::from(u64::from(*flag))),
        Value::Integer(whole) => Member::Whole(whole.clone()),
        Value::Float(real) if real.is_nan() => Member::NotANumber,
        Value::Float(real) if real.is_finite() && real.fract() == 0.0 => Member::Whole(int(value)?),
        Value::Float(real) => Member::Real(real.to_bits()),
        Value::String(text) => Member::Text(text.clone()),
        Value::Array(_) | Value::Object(_) => {
            return Err(raised(
                "TypeError",
                &format!("unhashable type: '{}'", type_name(value)),
            ));
        }
    })
}

/// `key` refuses at the first array or object member, in the check's order.
fn key(check: &Check) -> Result<Key, String> {
    let [function, category, description, file, line, column, status] = check;
    Ok(Key([
        member(function)?,
        member(category)?,
        member(description)?,
        member(file)?,
        member(line)?,
        member(column)?,
        member(status)?,
    ]))
}

/// `read_check` reads the seven members in the tuple's order, so the first member whose read fails
/// decides the fault. A missing or falsy location gives `null` file, line and column.
fn read_check(check: &Value) -> Result<Check, String> {
    let Value::Object(object) = check else {
        return Err(no_get(check));
    };
    let place = object.get("location").filter(|place| truthy(place));
    let at = |name: &str| match place {
        None => Ok(Value::Null),
        Some(Value::Object(place)) => Ok(place.get(name).cloned().unwrap_or(Value::Null)),
        Some(other) => Err(no_get(other)),
    };
    Ok([
        get(check, "function")?.clone(),
        get(check, "category")?.clone(),
        get(check, "description")?.clone(),
        at("file")?,
        at("line")?,
        at("column")?,
        get(check, "status")?.clone(),
    ])
}

/// `read_export` refuses a harness reported twice before it reads that result's status.
fn read_export(path: &Path, data: &Value) -> Result<Exported, Unread> {
    let kani = get(get(data, "metadata")?, "kani_version")?.clone();
    let cbmc = get(get(data, "tools")?, "cbmc")?.clone();
    let mut harnesses: BTreeMap<Text, Run> = BTreeMap::new();
    let results = get(get(data, "verification_results")?, "results")?;
    for result in items(results, no_index)? {
        let mut checks = Checks::new();
        for check in items(get(result, "checks")?, no_get)? {
            let check = read_check(check)?;
            checks.entry(key(&check)?).or_insert((check, 0)).1 += 1;
        }
        let Value::String(id) = get(result, "harness_id")? else {
            return Err(raised("TypeError", "a harness_id is no string").into());
        };
        if harnesses.contains_key(id) {
            return Err(Unread::Refused(tool_failure(format!(
                "{} reports {id} twice",
                path.display()
            ))));
        }
        harnesses.insert(id.clone(), (get(result, "status")?.clone(), checks));
    }
    Ok((kani, cbmc, harnesses))
}

/// `exported` reads each harness's status and checks from a `cargo kani --export-json` file.
///
/// # Errors
///
/// `exported` returns a tool failure for a file of another shape, of another Kani release than the
/// declared one or of another CBMC than [`super::COMPARED`] records for it, and for a file that
/// reports a harness twice, holds an undeclared harness or holds none. A declared release that
/// [`super::COMPARED`] does not record is [`Error::Key`].
///
/// `exported` also returns the tool failures `arm_file` gives for `path` under [`READ_BOUND`]:
/// `<name> is a symbolic link in the evidence directory`, `<name> is no regular file`,
/// `<name> is larger than <bound> bytes`, `<name> changed while it was read` and
/// `<path> names no file of an evidence directory`.
///
/// A missing file or an open, read, or close error gives the tool failure
/// `unreadable <path>: <error>`.
pub fn exported(path: &Path, expected: &Declaration) -> Result<BTreeMap<String, Run>, Error> {
    let unreadable =
        |error: &dyn Display| tool_failure(format!("unreadable {}: {error}", path.display()));
    let bytes = arm_file(path, READ_BOUND, |error| unreadable(&error))?;
    let text = String::from_utf8(bytes).map_err(|error| unreadable(&error.utf8_error()))?;
    let data = match parse_json(&newlines(text)) {
        Err(Error::Value(error)) => return Err(unreadable(&error)),
        parsed => parsed?,
    };
    let (kani, cbmc, harnesses) = read_export(path, &data).map_err(|unread| match unread {
        Unread::Shape(error) => tool_failure(format!(
            "{} is no `cargo kani --export-json` file: {error}",
            path.display()
        )),
        Unread::Refused(error) => error,
    })?;
    let Some((bundled, _)) = compared(&expected.kani) else {
        return Err(Error::Key(Text::from(expected.kani.as_str()).repr()));
    };
    let release = matches!(&kani, Value::String(text) if *text == expected.kani.as_str());
    let leads = match &cbmc {
        Value::String(text) => text.split().first().is_some_and(|word| *word == bundled),
        _ => false,
    };
    if !release || !leads {
        return Err(tool_failure(format!(
            "{} is a run of Kani {} with CBMC {}; the declaration compares under Kani {} with CBMC \
             {bundled}",
            path.display(),
            repr(&kani),
            repr(&cbmc),
            expected.kani
        )));
    }
    let mut declared = BTreeMap::new();
    let mut undeclared = None;
    for (id, run) in harnesses {
        let name = id.to_str().map(str::to_owned);
        match name.filter(|name| expected.harnesses.contains_key(name)) {
            Some(name) => drop(declared.insert(name, run)),
            None => drop(undeclared.get_or_insert(id)),
        }
    }
    if undeclared.is_some() || declared.is_empty() {
        return Err(tool_failure(format!(
            "{} holds {}, where a comparison holds declared harnesses",
            path.display(),
            undeclared.map_or_else(|| "no harness".to_owned(), |id| id.to_string())
        )));
    }
    Ok(declared)
}

/// `subtract` gives the checks of `left` whose count passes their count in `right`, each with the
/// excess and in the form `left` holds first.
fn subtract<'c>(left: &'c Checks, right: &Checks) -> Vec<(&'c Check, u64)> {
    left.iter()
        .filter_map(|(key, (check, count))| {
            let other = right.get(key).map_or(0, |(_, count)| *count);
            (*count > other).then(|| (check, count - other))
        })
        .collect()
}

fn same_counts(left: &Checks, right: &Checks) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .all(|(key, (_, count))| right.get(key).is_some_and(|(_, other)| other == count))
}

fn is(value: &Value, word: &str) -> bool {
    matches!(value, Value::String(text) if *text == word)
}

/// `compare_harness` gives one line for each failed part of the comparison, in this order: a run
/// whose status is other than `Success`, checks added under the arguments, checks dropped other
/// than successful unwinding assertions, differing covers and differing unreachable counts. The
/// line of added checks and the line of dropped checks each name the check of that group whose
/// tuple text is least, in the form its export gave first.
pub fn compare_harness(without: &Run, under: &Run) -> Vec<String> {
    let ((status_without, checks_without), (status_under, checks_under)) = (without, under);
    let mut found = Vec::new();
    if !is(status_without, "Success") || !is(status_under, "Success") {
        found.push(format!(
            "the runs end {} without the arguments and {} under them",
            str_of(status_without),
            str_of(status_under)
        ));
    }
    let added = subtract(checks_under, checks_without);
    if let Some(first) = added.iter().map(|(check, _)| tuple(check)).min() {
        let count: u64 = added.iter().map(|(_, count)| count).sum();
        found.push(format!(
            "{count} checks under the arguments are absent or of another status without them, first \
             {first}"
        ));
    }
    let dropped: Vec<String> = subtract(checks_without, checks_under)
        .into_iter()
        .filter(|(check, _)| !(is(&check[1], "unwind") && is(&check[6], "Success")))
        .map(|(check, _)| tuple(check))
        .collect();
    if let Some(first) = dropped.iter().min() {
        found.push(format!(
            "{} checks other than successful unwinding assertions are missing under the arguments, \
             first {first}",
            dropped.len()
        ));
    }
    let covers = |checks: &Checks| -> Vec<(Key, u64)> {
        checks
            .iter()
            .filter(|(_, (check, _))| is(&check[1], "cover"))
            .map(|(key, (_, count))| (key.clone(), *count))
            .collect()
    };
    if covers(checks_without) != covers(checks_under) {
        found.push("the covers or their statuses differ".to_owned());
    }
    let unreachable = |checks: &Checks| -> u64 {
        checks
            .values()
            .filter(|(check, _)| is(&check[6], "Unreachable"))
            .map(|(_, count)| count)
            .sum()
    };
    let (left, right) = (unreachable(checks_without), unreachable(checks_under));
    if left != right {
        found.push(format!(
            "{left} checks are unreachable without the arguments and {right} under them"
        ));
    }
    found
}

fn in_evidence(evidence: &Path, name: &str) -> PathBuf {
    PathBuf::from(OsStr::from_bytes(&pure_bytes(
        evidence.join(name).as_os_str().as_bytes(),
    )))
}

/// The 6 MiB cap reflects Linux's upper bound on the combined arguments and environment of one
/// command.
const ARGV_BOUND: u64 = 6 << 20;

const EXIT_BOUND: u64 = 64;

fn arm_file(
    path: &Path,
    bound: u64,
    unread: impl FnOnce(io::Error) -> Error,
) -> Result<Vec<u8>, Error> {
    let (Some(name), Some(directory)) = (path.file_name(), path.parent()) else {
        return Err(tool_failure(format!(
            "{} names no file of an evidence directory",
            path.display()
        )));
    };
    match read_file(directory, name, bound) {
        Ok(Found::Bytes(bytes)) => Ok(bytes),
        Ok(Found::Absent) => Err(unread(io::Error::from_raw_os_error(libc::ENOENT))),
        Ok(Found::Irregular) => Err(tool_failure(format!(
            "{} is no regular file",
            Text::from_os(name)
        ))),
        Err(Error::Os(error)) => Err(unread(error)),
        Err(refused) => Err(refused),
    }
}

/// `compared_runs` gives the harness names of a recorded comparison and the paths of its two
/// exports, `compare-without.json` and `compare-with.json` in `evidence`.
///
/// # Errors
///
/// `compared_runs` returns a tool failure where an argv is other than the lane's comparison of its
/// harnesses without the `cbmc` arguments or under them, where a run's `compare-<arm>.exit` holds
/// no status or a status other than 0, and where the two argv name different harnesses. That status
/// is the one the lane's supervisor returned for the run, which can end the run ahead of its
/// command. The run without the arguments is read first, so its refusal stands where both runs
/// fail.
///
/// `compared_runs` also returns the tool failures `arm_file` gives for an argv under `ARGV_BOUND`
/// and for an exit code under `EXIT_BOUND`: `<name> is a symbolic link in the evidence directory`,
/// `<name> is no regular file`, `<name> is larger than <bound> bytes` and
/// `<name> changed while it was read`.
///
/// A missing argv or an open, read, or close error of one gives the tool failure
/// `<path>: <error>`. A missing exit code or such an error of one gives
/// `the run <arm> the cbmc arguments records no exit code: <error>`.
pub fn compared_runs(
    evidence: &Path,
    expected: &Declaration,
) -> Result<(Vec<String>, PathBuf, PathBuf), Error> {
    let (without_names, without_export) = compared_run(evidence, expected, "without")?;
    let (with_names, with_export) = compared_run(evidence, expected, "with")?;
    if without_names != with_names {
        return Err(tool_failure(
            "the two recorded runs name different harnesses".to_owned(),
        ));
    }
    Ok((without_names, without_export, with_export))
}

/// `compared_run` gives the harness names and the export path of the run `arm`. Its argv may spell
/// the export in any form whose pure POSIX form equals the export's.
fn compared_run(
    evidence: &Path,
    expected: &Declaration,
    arm: &str,
) -> Result<(Vec<String>, PathBuf), Error> {
    let named = in_evidence(evidence, &format!("compare-{arm}.argv"));
    let bytes = arm_file(&named, ARGV_BOUND, |error| {
        tool_failure(PathError::new(&named, error).to_string())
    })?;
    let text = utf8_decoded(&named, bytes).map_err(|error| tool_failure(error.to_string()))?;
    let argv: Vec<String> = Text::from(text.as_str())
        .splitlines()
        .iter()
        .map(ToString::to_string)
        .collect();
    let package = expected
        .package
        .as_ref()
        .ok_or_else(|| Error::Key("'package'".to_owned()))?;
    let word = match package {
        Value::String(text) => text.to_str().map(str::to_owned),
        _ => None,
    };
    let mut head: Vec<String> = ["cargo", "kani", "-p"]
        .iter()
        .map(|word| (*word).to_owned())
        .chain([
            word.clone().unwrap_or_default(),
            "--lib".to_owned(),
            "--exact".to_owned(),
        ])
        .collect();
    let mut names = Vec::new();
    while argv.get(head.len()).is_some_and(|word| word == "--harness")
        && argv.len() > head.len() + 1
    {
        names.push(argv[head.len() + 1].clone());
        let next = argv[head.len()..head.len() + 2].to_vec();
        head.extend(next);
    }
    let export = in_evidence(evidence, &format!("compare-{arm}.json"));
    let jobs = argv.get(head.len() + 1).cloned().unwrap_or_default();
    let mut shape = head.clone();
    shape.extend(["-j", &jobs, "--output-format", "terse", "--target-dir"].map(str::to_owned));
    let slice = |from: usize, to: usize| argv[from.min(argv.len())..to.min(argv.len())].to_vec();
    let ahead = slice(shape.len() + 1, shape.len() + 4);
    let path = slice(shape.len() + 4, shape.len() + 5);
    let tail = slice(shape.len() + 5, argv.len());
    let mut wanted_tail = Vec::new();
    if arm == "with" {
        wanted_tail.push("--cbmc-args".to_owned());
        wanted_tail.extend(expected.cbmc.iter().cloned());
    }
    let digits =
        !jobs.is_empty() && jobs.len() <= 6 && jobs.bytes().all(|byte| byte.is_ascii_digit());
    let fits = word.is_some()
        && !names.is_empty()
        && slice(0, shape.len()) == shape
        && ahead == ["-Z", "unstable-options", "--export-json"]
        && matches!(path.as_slice(), [given] if pure_bytes(given.as_bytes()) == export.as_os_str().as_bytes())
        && tail == wanted_tail
        && digits;
    if !fits {
        let shown = |words: Vec<String>| {
            repr(&Value::Array(
                words
                    .into_iter()
                    .map(|word| Value::String(Text::from(word)))
                    .collect(),
            ))
        };
        let last = argv.len().saturating_sub(4);
        let closing = if arm == "with" {
            format!(" and --cbmc-args {}", expected.cbmc.join(" "))
        } else {
            " and nothing after it".to_owned()
        };
        return Err(tool_failure(format!(
            "compare-{arm}.argv is {}...{}, not cargo kani -p {} --lib --exact with its harnesses, -j N, \
             --output-format terse, --target-dir DIR, -Z unstable-options, --export-json {}{closing}",
            shown(slice(0, 7)),
            shown(slice(last, argv.len())),
            str_of(package),
            export.display()
        )));
    }
    let recorded = in_evidence(evidence, &format!("compare-{arm}.exit"));
    let no_code = |error: &dyn Display| {
        tool_failure(format!(
            "the run {arm} the cbmc arguments records no exit code: {error}"
        ))
    };
    let bytes = arm_file(&recorded, EXIT_BOUND, |error| no_code(&error))?;
    let code = String::from_utf8(bytes)
        .map_err(|error| error.to_string())
        .and_then(|text| int_text(&Text::from(text.as_str()).strip().to_string()))
        .map_err(|error| no_code(&error))?;
    if code != Integer::from(0u64) {
        return Err(tool_failure(format!(
            "the run {arm} the cbmc arguments exited {code}; a harness that runs out of memory or \
             time without them is listed in argument_only with that run's figures, and no other \
             failed run is compared"
        )));
    }
    Ok((names, export))
}

/// `compare` compares the two runs recorded in `evidence` and returns the report, with sorted keys
/// and two-space indentation and ending in a line feed, and the exit: 0 where [`compare_harness`]
/// gives no line for any harness and 1 otherwise.
///
/// # Errors
///
/// `compare` propagates the errors of `declaration`, [`compared_runs`] and [`exported`], and gives
/// a tool failure where the exports hold other harnesses than the argv name.
pub fn compare(top: &Path, evidence: &Path) -> Result<(String, u8), Error> {
    let expected = declaration_with_unlisted(top)?;
    let (names, without_path, under_path) = compared_runs(evidence, &expected)?;
    let without = exported(&without_path, &expected)?;
    let under = exported(&under_path, &expected)?;
    let named: std::collections::BTreeSet<&String> = names.iter().collect();
    let held_without: std::collections::BTreeSet<&String> = without.keys().collect();
    let held_under: std::collections::BTreeSet<&String> = under.keys().collect();
    if held_without != named || held_under != named {
        let either: std::collections::BTreeSet<&String> =
            held_without.union(&held_under).copied().collect();
        let odd: Vec<String> = either
            .symmetric_difference(&named)
            .take(3)
            .map(|name| (*name).clone())
            .collect();
        return Err(tool_failure(format!(
            "the exports hold other harnesses than the {} the recorded runs name, {}",
            names.len(),
            super::output::listed(odd.iter().map(String::as_str))
        )));
    }
    let mut differing = Object::new();
    let mut fewer = Object::new();
    let mut checks = 0u64;
    for (name, run) in &without {
        checks += run.1.values().map(|(_, count)| count).sum::<u64>();
        let found = compare_harness(run, &under[name]);
        if !found.is_empty() {
            let lines = found
                .into_iter()
                .map(|line| Value::String(Text::from(line)))
                .collect();
            differing.insert(name.as_str(), Value::Array(lines));
        } else if !same_counts(&run.1, &under[name].1) {
            let dropped: u64 = subtract(&run.1, &under[name].1)
                .iter()
                .map(|(_, count)| count)
                .sum();
            fewer.insert(name.as_str(), Value::Integer(dropped.into()));
        }
    }
    let count = without.len() as u64;
    let unequal = differing.len() as u64;
    let mut report = Object::new();
    report.insert("harnesses", Value::Integer(count.into()));
    report.insert("checks", Value::Integer(checks.into()));
    report.insert("equal", Value::Integer((count - unequal).into()));
    report.insert("unwinding_assertions_dropped", Value::Object(fewer));
    report.insert("differing", Value::Object(differing));
    let text = json::indented_by_nonfinite(&Value::Object(report), 2);
    Ok((format!("{text}\n"), u8::from(unequal > 0)))
}

#[cfg(test)]
#[path = "compare_tests.rs"]
mod tests;
