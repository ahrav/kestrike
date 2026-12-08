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
use std::fs;
use std::path::{Path, PathBuf};

use super::compared;
use super::declaration::{Declaration, declaration};
use crate::genmc::refusal::{Error, read_json, tool_failure};
use crate::json::{self, Integer, Object, Value};
use crate::python::{int, repr, str_of};
use crate::rust_text::utf8_text;
use crate::text::Text;

/// One check of an export: function, category, description, file, line, column and status, each
/// as the export holds it.
type Check = [Value; 7];

/// A harness's status and the count of each of its checks, keyed by the `repr` of the check's tuple.
type Run = (Value, BTreeMap<String, (Check, u64)>);

type Exported = (Value, Value, BTreeMap<String, Run>);

fn tuple(check: &Check) -> String {
    let members: Vec<String> = check.iter().map(repr).collect();
    format!("({})", members.join(", "))
}

fn get<'v>(value: &'v Value, key: &str) -> Result<&'v Value, String> {
    match value {
        Value::Object(object) => object
            .get(key)
            .ok_or_else(|| format!("KeyError({})", Text::from(key).repr())),
        _ => Err(format!(
            "TypeError({})",
            Text::from(
                format!(
                    "{} indices must be integers or slices, not str",
                    type_word(value)
                )
                .as_str()
            )
            .repr()
        )),
    }
}

fn type_word(value: &Value) -> &'static str {
    match value {
        Value::Array(_) => "list",
        Value::String(_) => "string",
        _ => "object",
    }
}

fn items(value: &Value) -> Result<&[Value], String> {
    match value {
        Value::Array(items) => Ok(items),
        _ => Err(format!(
            "TypeError({})",
            Text::from(
                format!(
                    "'{}' object is not iterable",
                    crate::python::type_name(value)
                )
                .as_str()
            )
            .repr()
        )),
    }
}

/// `exported` reads each harness's status and checks from a `cargo kani --export-json` file.
///
/// # Errors
///
/// `exported` returns a tool failure for a file of another shape, of another Kani release than the
/// declared one or of another CBMC than [`super::COMPARED`] records for it, and for a file that
/// reports a harness twice, holds an undeclared harness or holds none.
pub fn exported(path: &Path, expected: &Declaration) -> Result<BTreeMap<String, Run>, Error> {
    let data = read_json(path)?;
    let shape = |error: String| {
        tool_failure(format!(
            "{} is no `cargo kani --export-json` file: {error}",
            path.display()
        ))
    };
    let read = || -> Result<Result<Exported, Error>, String> {
        let kani = get(get(&data, "metadata")?, "kani_version")?.clone();
        let cbmc = get(get(&data, "tools")?, "cbmc")?.clone();
        let mut harnesses: BTreeMap<String, Run> = BTreeMap::new();
        for result in items(get(get(&data, "verification_results")?, "results")?)? {
            let mut checks: BTreeMap<String, (Check, u64)> = BTreeMap::new();
            for check in items(get(result, "checks")?)? {
                let place = match check {
                    Value::Object(object) => object.get("location").cloned(),
                    _ => {
                        return Err(format!(
                            "AttributeError({})",
                            Text::from(
                                format!(
                                    "'{}' object has no attribute 'get'",
                                    crate::python::type_name(check)
                                )
                                .as_str()
                            )
                            .repr()
                        ));
                    }
                };
                let place = place
                    .filter(crate::python::truthy)
                    .unwrap_or(Value::Object(Object::new()));
                let at = |key: &str| -> Result<Value, String> {
                    match &place {
                        Value::Object(object) => {
                            Ok(object.get(key).cloned().unwrap_or(Value::Null))
                        }
                        other => Err(format!(
                            "AttributeError({})",
                            Text::from(
                                format!(
                                    "'{}' object has no attribute 'get'",
                                    crate::python::type_name(other)
                                )
                                .as_str()
                            )
                            .repr()
                        )),
                    }
                };
                let key: Check = [
                    get(check, "function")?.clone(),
                    get(check, "category")?.clone(),
                    get(check, "description")?.clone(),
                    at("file")?,
                    at("line")?,
                    at("column")?,
                    get(check, "status")?.clone(),
                ];
                checks.entry(tuple(&key)).or_insert((key, 0)).1 += 1;
            }
            let id = get(result, "harness_id")?;
            let Value::String(id) = id else {
                return Err(format!(
                    "TypeError({})",
                    Text::from("a harness_id is no string").repr()
                ));
            };
            let id = id.to_string();
            if harnesses.contains_key(&id) {
                return Ok(Err(tool_failure(format!(
                    "{} reports {id} twice",
                    path.display()
                ))));
            }
            harnesses.insert(id, (get(result, "status")?.clone(), checks));
        }
        Ok(Ok((kani, cbmc, harnesses)))
    };
    let (kani, cbmc, harnesses) = read().map_err(shape)??;
    let (bundled, _) = compared(&expected.kani).expect("the declaration names a compared release");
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
    let undeclared = harnesses
        .keys()
        .find(|name| !expected.harnesses.contains_key(*name));
    if undeclared.is_some() || harnesses.is_empty() {
        return Err(tool_failure(format!(
            "{} holds {}, where a comparison holds declared harnesses",
            path.display(),
            undeclared.map_or("no harness", String::as_str)
        )));
    }
    Ok(harnesses)
}

/// `subtract` gives the checks of `left` whose count passes their count in `right`, with the
/// excess, as Python's `Counter` subtraction keeps them.
fn subtract(
    left: &BTreeMap<String, (Check, u64)>,
    right: &BTreeMap<String, (Check, u64)>,
) -> Vec<(String, Check, u64)> {
    left.iter()
        .filter_map(|(key, (check, count))| {
            let other = right.get(key).map_or(0, |(_, count)| *count);
            (*count > other).then(|| (key.clone(), check.clone(), count - other))
        })
        .collect()
}

fn is(value: &Value, word: &str) -> bool {
    matches!(value, Value::String(text) if *text == word)
}

/// `compare_harness` gives one line for each failed part of the comparison, in this order: a run
/// whose status is other than `Success`, checks added under the arguments, checks dropped other
/// than successful unwinding assertions, differing covers and differing unreachable counts.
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
    if let Some((first, _, _)) = added.iter().min_by(|left, right| left.0.cmp(&right.0)) {
        let count: u64 = added.iter().map(|(_, _, count)| count).sum();
        found.push(format!(
            "{count} checks under the arguments are absent or of another status without them, first \
             {first}"
        ));
    }
    let dropped: Vec<String> = subtract(checks_without, checks_under)
        .into_iter()
        .filter(|(_, check, _)| !(is(&check[1], "unwind") && is(&check[6], "Success")))
        .map(|(key, _, _)| key)
        .collect();
    if let Some(first) = dropped.iter().min() {
        found.push(format!(
            "{} checks other than successful unwinding assertions are missing under the arguments, \
             first {first}",
            dropped.len()
        ));
    }
    let covers = |checks: &BTreeMap<String, (Check, u64)>| -> Vec<(String, u64)> {
        checks
            .iter()
            .filter(|(_, (check, _))| is(&check[1], "cover"))
            .map(|(key, (_, count))| (key.clone(), *count))
            .collect()
    };
    if covers(checks_without) != covers(checks_under) {
        found.push("the covers or their statuses differ".to_owned());
    }
    let unreachable = |checks: &BTreeMap<String, (Check, u64)>| -> u64 {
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

/// `compared_runs` gives the harness names of a recorded comparison and the paths of its two
/// exports, `compare-without.json` and `compare-with.json` in `evidence`.
///
/// # Errors
///
/// `compared_runs` returns a tool failure where an argv is other than the lane's comparison of its
/// harnesses without the `cbmc` arguments or under them, where a run records no exit code or exits
/// other than 0, and where the two argv name different harnesses.
pub fn compared_runs(
    evidence: &Path,
    expected: &Declaration,
) -> Result<(Vec<String>, PathBuf, PathBuf), Error> {
    let mut arms: Vec<(Vec<String>, PathBuf)> = Vec::new();
    for arm in ["without", "with"] {
        let named = evidence.join(format!("compare-{arm}.argv"));
        let text = utf8_text(&named).map_err(|error| tool_failure(error.to_string()))?;
        let argv: Vec<String> = Text::from(text.as_str())
            .splitlines()
            .iter()
            .map(ToString::to_string)
            .collect();
        let mut head: Vec<String> = ["cargo", "kani", "-p"]
            .iter()
            .map(|word| (*word).to_owned())
            .chain([expected.package.to_string(), "--exact".to_owned()])
            .collect();
        let mut names = Vec::new();
        while argv.get(head.len()).is_some_and(|word| word == "--harness")
            && argv.len() > head.len() + 1
        {
            names.push(argv[head.len() + 1].clone());
            let next = argv[head.len()..head.len() + 2].to_vec();
            head.extend(next);
        }
        let export = evidence.join(format!("compare-{arm}.json"));
        let jobs = argv.get(head.len() + 1).cloned().unwrap_or_default();
        let mut shape = head.clone();
        shape.extend(["-j", &jobs, "--output-format", "terse", "--target-dir"].map(str::to_owned));
        let slice =
            |from: usize, to: usize| argv[from.min(argv.len())..to.min(argv.len())].to_vec();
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
        let fits = !names.is_empty()
            && slice(0, shape.len()) == shape
            && ahead == ["-Z", "unstable-options", "--export-json"]
            && path.iter().map(PathBuf::from).collect::<Vec<_>>() == [export.clone()]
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
                "compare-{arm}.argv is {}...{}, not cargo kani -p {} --exact with its harnesses, -j N, \
                 --output-format terse, --target-dir DIR, -Z unstable-options, --export-json {}{closing}",
                shown(slice(0, 6)),
                shown(slice(last, argv.len())),
                expected.package,
                export.display()
            )));
        }
        let recorded = evidence.join(format!("compare-{arm}.exit"));
        let code = fs::read(&recorded)
            .map_err(|error| error.to_string())
            .and_then(|bytes| {
                let text = String::from_utf8(bytes).map_err(|error| error.to_string())?;
                int(&Value::String(Text::from(text.as_str()).strip()))
            });
        let code = code.map_err(|error| {
            tool_failure(format!(
                "the run {arm} the cbmc arguments records no exit code: {error}"
            ))
        })?;
        if code != Integer::from(0u64) {
            return Err(tool_failure(format!(
                "the run {arm} the cbmc arguments exited {code}; a harness that runs out of memory or \
                 time without them is listed in argument_only with that run's figures, and no other \
                 failed run is compared"
            )));
        }
        arms.push((names, export));
    }
    let (with_names, with_export) = arms.pop().expect("two arms");
    let (without_names, without_export) = arms.pop().expect("two arms");
    if without_names != with_names {
        return Err(tool_failure(
            "the two recorded runs name different harnesses".to_owned(),
        ));
    }
    Ok((without_names, without_export, with_export))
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
    let expected = declaration(top, false)?;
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
        } else if run.1 != under[name].1 {
            let dropped: u64 = subtract(&run.1, &under[name].1)
                .iter()
                .map(|(_, _, count)| count)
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
