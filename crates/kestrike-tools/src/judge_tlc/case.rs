//! The TLC judge checks each case's recorded result against the runner's case, the inputs the runner
//! retained, the states it explored and the logs it left, in name order.
//!
//! The judge reads each retained file and log once under the evidence directory through
//! [`read_evidence`]. The committed digests and each mutated target come from the models' one read,
//! and [`tla_check::configuration`] reads the case's base `.cfg` by its path under `<top>/tla`.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::path::Path;

use super::contract::Basis;
use super::registry::{Model, read_evidence, runner};
use super::run::{Run, command_rules, get, index};
use crate::classes;
use crate::genmc::refusal::{Code, Error, Refusal, tool_failure};
use crate::json::{Integer, Object, Value};
use crate::python;
use crate::text::{self, Text};
use crate::tla_check::{self, Case};

/// `Judged` holds each credited case's bounds in name order, the digests of the four run files, and
/// the `tlc.log` text of each case that completes and has no mutation.
#[derive(Clone, Debug, PartialEq)]
pub struct Judged {
    pub bounds: Object,
    pub digests: BTreeMap<&'static str, String>,
    pub logs: BTreeMap<String, String>,
}

fn mismatch(words: String) -> Error {
    Refusal::new(Code::Mismatch, words).into()
}

fn word(text: &str) -> Value {
    Value::String(Text::from(text))
}

fn words(items: &[String]) -> Value {
    Value::Array(items.iter().map(|item| word(item)).collect())
}

fn is_decimal(c: char) -> bool {
    classes::is_digit(c) && !python::is_later_digit(u32::from(c))
}

/// `evidence_rules` runs [`command_rules`], then checks each case in name order. `basis` holds the
/// kill basis of the profile's kill cases, and `pinned` compares each completing case's count with the
/// registry's.
#[allow(clippy::too_many_arguments)]
pub fn evidence_rules(
    evidence: &Path,
    registry: &Value,
    record: &Value,
    profile: &str,
    cases: &BTreeMap<String, Case>,
    basis: &BTreeMap<String, Basis>,
    models: &[Model],
    source: &Path,
    pinned: bool,
    host: bool,
) -> Result<Judged, Error> {
    let names: BTreeSet<String> = cases.keys().cloned().collect();
    let Run { results, digests } =
        command_rules(evidence, registry, record, profile, &names, host)?;
    let jar = index(record, "jar", "the identity record")?;
    let jar = python::str_of(index(jar, "path", "the record's jar")?);
    let committed: Vec<(String, String)> = models
        .iter()
        .filter(|model| model.name.to_string().ends_with(".tla"))
        .map(|model| (model.name.to_string(), model.digest.clone()))
        .collect();
    let mut judged = Judged {
        bounds: Object::new(),
        digests,
        logs: BTreeMap::new(),
    };
    for (name, case) in cases {
        let result = &results[&Text::from(name.as_str())];
        let inputs = expected_inputs(case, &committed, models, source)?;
        let (bounds, log) = case_rules(
            evidence,
            registry,
            case,
            result,
            &inputs,
            basis.get(name),
            pinned,
        )?;
        command_rule(registry, case, result, &jar)?;
        judged.bounds.insert(name.as_str(), Value::Object(bounds));
        if tla_check::completes(case).map_err(runner)? && case.mutation.is_none() {
            judged.logs.insert(name.clone(), log);
        }
    }
    Ok(judged)
}

fn expected_inputs(
    case: &Case,
    committed: &[(String, String)],
    models: &[Model],
    source: &Path,
) -> Result<Vec<(String, String)>, Error> {
    let mut inputs = committed.to_vec();
    if let Some((anchor, replacement)) = &case.mutation {
        let target = models
            .iter()
            .find(|model| model.name.to_string() == case.target)
            .ok_or_else(|| {
                Error::Os(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    format!("the committed models hold no {}", case.target),
                ))
            })?;
        let text = String::from_utf8(target.bytes.clone()).map_err(|error| {
            Error::Value(format!(
                "{} is not UTF-8 from byte {}",
                case.target,
                error.utf8_error().valid_up_to()
            ))
        })?;
        let mutated = text::newlines(text).replace(anchor.as_str(), replacement);
        let digest = python::hexdigest(mutated.as_bytes());
        match inputs.iter_mut().find(|(name, _)| *name == case.target) {
            Some((_, held)) => *held = digest,
            None => inputs.push((case.target.clone(), digest)),
        }
    }
    let config = tla_check::configuration(case, source).map_err(runner)?;
    inputs.push(("model.cfg".to_owned(), python::hexdigest(config.as_bytes())));
    Ok(inputs)
}

fn inputs_object(inputs: &[(String, String)]) -> Value {
    let mut object = Object::new();
    for (name, digest) in inputs {
        object.insert(name.as_str(), word(digest));
    }
    Value::Object(object)
}

/// `final_check` is Python's `command[-5:-3] == ["-lncheck", "final"]` of a recorded list or text,
/// with an absent command read as the empty list.
fn final_check(command: Option<&Value>, name: &str) -> Result<bool, Error> {
    match command {
        None | Some(Value::String(_)) => Ok(false),
        Some(Value::Array(items)) => {
            let (from, to) = (items.len().saturating_sub(5), items.len().saturating_sub(3));
            Ok(
                matches!(&items[from..to], [Value::String(flag), Value::String(mode)]
                if *flag == "-lncheck" && *mode == "final"),
            )
        }
        Some(other) => Err(Error::Type(format!(
            "{name} records a command that is a {}, which no slice cuts",
            python::type_name(other)
        ))),
    }
}

fn command_rule(registry: &Value, case: &Case, result: &Value, jar: &Text) -> Result<(), Error> {
    let workers = python::str_of(index(registry, "workers", "the registry")?).to_string();
    let module = format!("{}.tla", case.module);
    let jar = jar.to_os().unwrap_or_default();
    let started = tla_check::tlc_words(case.liveness, &jar, &workers, &module);
    let started = [OsStr::new("java")].into_iter().chain(started);
    let started = Value::Array(
        started
            .map(|word| Value::String(Text::from_os(word)))
            .collect(),
    );
    let null = Value::Null;
    let recorded = get(result, "command", "a result")?.unwrap_or(&null);
    if !python::equal(recorded, &started) {
        return Err(tool_failure(format!(
            "{} ran {}, where the runner starts {}",
            case.name,
            python::repr(recorded),
            python::repr(&started)
        )));
    }
    Ok(())
}

fn case_rules(
    evidence: &Path,
    registry: &Value,
    case: &Case,
    result: &Value,
    inputs: &[(String, String)],
    basis: Option<&Basis>,
    pinned: bool,
) -> Result<(Object, String), Error> {
    let name = case.name.as_str();
    let null = Value::Null;
    let member = |key: &str| get(result, key, "a result").map(|found| found.unwrap_or(&null));
    let expected = word(&case.expected);
    let returncode = member("returncode")?;
    if !python::equal(member("expected")?, &expected)
        || !python::equal(
            returncode,
            &Value::Integer(Integer::from(u64::from(
                tla_check::exit_status(&case.expected).map_err(runner)?,
            ))),
        )
    {
        return Err(mismatch(format!(
            "{name} exited {} for {}, declared {}",
            python::str_of(returncode),
            python::repr(member("expected")?),
            Text::from(case.expected.as_str()).repr()
        )));
    }
    let final_check = final_check(get(result, "command", "a result")?, name)?;
    if case.liveness != final_check {
        let verb = if case.liveness { "lacks" } else { "adds" };
        return Err(tool_failure(format!("{name} {verb} -lncheck final")));
    }
    if !python::equal(member("coverage")?, &words(&case.coverage))
        || !python::equal(member("tier")?, &word(&case.tier))
    {
        return Err(tool_failure(format!(
            "{name} records coverage or a tier other than the runner's case"
        )));
    }
    if !python::equal(member("inputs")?, &inputs_object(inputs)) {
        return Err(tool_failure(format!(
            "{name} checked models or a configuration other than the committed ones"
        )));
    }
    retained(evidence, case, inputs)?;
    let (states, distinct) = states(name, get(result, "states", "a result")?)?;
    let [sany, tlc] = case_logs(evidence, name, result)?;
    log_rules(
        registry, case, &states, distinct, &sany, &tlc, basis, pinned,
    )
    .map(|distinct| {
        let mut bounds = Object::new();
        bounds.insert("distinct", Value::Integer(distinct));
        bounds.insert("seconds", seconds(name, result)?);
        bounds.insert("liveness", Value::Bool(case.liveness));
        if let Some(basis) = basis {
            bounds.insert("baseline", word(&basis.baseline));
            bounds.insert("mutated", words(&basis.mutated));
        }
        Ok::<_, Error>((bounds, tlc))
    })?
}

fn retained(evidence: &Path, case: &Case, inputs: &[(String, String)]) -> Result<(), Error> {
    let name = case.name.as_str();
    for (file, declared) in inputs {
        let below = Path::new("tlc").join(name).join(file);
        let bytes = read_evidence(evidence, &below)
            .map_err(|words| tool_failure(format!("{name} retains no {file}: {words}")))?;
        if python::hexdigest(&bytes) != *declared {
            let source = if file == "model.cfg" {
                "configuration the runner generates"
            } else if case.mutation.is_some() && *file == case.target {
                "committed model with the case's mutation applied"
            } else {
                "committed model"
            };
            return Err(tool_failure(format!(
                "{name}'s retained {file} differs from the {source}"
            )));
        }
    }
    Ok(())
}

/// `states` returns the result's two recorded counts with the second one's integer.
fn states(name: &str, states: Option<&Value>) -> Result<([Text; 2], Integer), Error> {
    let decimal = |count: &Value| match count {
        Value::String(text) => text
            .to_str()
            .is_some_and(|text| !text.is_empty() && text.chars().all(is_decimal)),
        _ => false,
    };
    let held = match states {
        None | Some(Value::Null) => None,
        Some(Value::Array(counts)) if counts.len() == 2 && counts.iter().all(decimal) => {
            let text = |count: &Value| match count {
                Value::String(text) => text.clone(),
                _ => Text::new(),
            };
            Some([text(&counts[0]), text(&counts[1])])
        }
        Some(other) => {
            return Err(tool_failure(format!(
                "malformed evidence: {name} records the states {}, not two decimal counts",
                python::repr(other)
            )));
        }
    };
    let zero = Integer::from(0u64);
    if let Some(counts) = held {
        let distinct = python::decimal(&counts[1].to_string()).map_err(Error::Value)?;
        if distinct != zero {
            return Ok((counts, distinct));
        }
    }
    Err(mismatch(format!("{name} records no explored state")))
}

/// `case_logs` returns the texts of the case's `sany.log`, decoded with replacement, and `tlc.log`,
/// decoded as strict UTF-8, each read once and held to the digest the result records for it.
fn case_logs(evidence: &Path, name: &str, result: &Value) -> Result<[String; 2], Error> {
    let logs = match get(result, "logs", "a result")? {
        Some(Value::Object(logs))
            if logs.len() == 2
                && logs.get("sany.log").is_some()
                && logs.get("tlc.log").is_some() =>
        {
            logs
        }
        _ => {
            return Err(tool_failure(format!(
                "{name} records no per-case sany.log and tlc.log digests"
            )));
        }
    };
    let mut texts = [String::new(), String::new()];
    for (at, log) in ["sany.log", "tlc.log"].into_iter().enumerate() {
        let below = Path::new("tlc").join(name).join(log);
        let data = read_evidence(evidence, &below)
            .map_err(|words| tool_failure(format!("{name} has no {log}: {words}")))?;
        let digest = Value::String(Text::from(python::hexdigest(&data)));
        if !logs
            .get(log)
            .is_some_and(|held| python::equal(&digest, held))
        {
            return Err(tool_failure(format!(
                "{name}'s {log} differs from the digest results.json records"
            )));
        }
        texts[at] = if at == 0 {
            String::from_utf8_lossy(&data).into_owned()
        } else {
            String::from_utf8(data).map_err(|error| {
                tool_failure(format!(
                    "{name}'s tlc.log is not UTF-8: the bytes are not UTF-8 from byte {}",
                    error.utf8_error().valid_up_to()
                ))
            })?
        };
    }
    Ok(texts)
}

fn listed(items: &[String]) -> String {
    python::repr(&words(items))
}

#[allow(clippy::too_many_arguments)]
fn log_rules(
    registry: &Value,
    case: &Case,
    states: &[Text; 2],
    distinct: Integer,
    sany: &str,
    tlc: &str,
    basis: Option<&Basis>,
    pinned: bool,
) -> Result<Integer, Error> {
    let name = case.name.as_str();
    let completes = tla_check::completes(case).map_err(runner)?;
    if !tla_check::parsed(case, sany) {
        return Err(mismatch(format!(
            "{name}'s sany.log records no clean parse of module {}",
            case.module
        )));
    }
    let found = tla_check::outcomes(tlc);
    if found != [case.expected.clone()] {
        return Err(mismatch(format!(
            "{name}'s tlc.log records outcomes {}, declared {}",
            listed(&found),
            Text::from(case.expected.as_str()).repr()
        )));
    }
    if completes {
        let missing = tla_check::uncovered(case, tlc).map_err(runner)?;
        if !missing.is_empty() {
            return Err(mismatch(format!(
                "{name}'s tlc.log records no coverage for {}",
                listed(&missing)
            )));
        }
    }
    let recorded = Value::Array(states.iter().cloned().map(Value::String).collect());
    let counts = tla_check::state_counts(tlc);
    let logged = counts.as_ref().map_or(Value::Null, |counts| words(counts));
    if !python::equal(&logged, &recorded) {
        return Err(mismatch(format!(
            "{name}'s tlc.log records states {}, results.json {}",
            python::repr(&logged),
            python::repr(&recorded)
        )));
    }
    if pinned && completes {
        let pins = index(
            index(registry, "cases", "the registry")?,
            name,
            "the registry's cases",
        )?;
        let pin = index(pins, "distinct", "the registry's entry")?;
        if !python::equal(&Value::Integer(distinct.clone()), pin) {
            return Err(mismatch(format!(
                "{name}'s tlc.log records {distinct} distinct states, the registry pins {}",
                python::str_of(pin)
            )));
        }
    }
    if let Some(basis) = basis
        && !tla_check::takes_step(tlc, &basis.mutated)
    {
        return Err(mismatch(format!(
            "{name}'s tlc.log records a counterexample that takes no step of {}",
            listed(&basis.mutated)
        )));
    }
    if !case.ends.is_empty() && !tla_check::ends_with(tlc, &case.ends) {
        return Err(mismatch(format!(
            "{name}'s tlc.log records a counterexample that does not end with a step of {}",
            listed(&case.ends)
        )));
    }
    if tla_check::needs_lasso(case) && !tla_check::ends_in_lasso(tlc) {
        return Err(mismatch(format!(
            "{name}'s tlc.log records a temporal counterexample with no back-to-state line"
        )));
    }
    Ok(distinct)
}

/// `seconds` returns the result's `seconds` where it is a JSON integer or float from zero through the
/// largest finite float.
fn seconds(name: &str, result: &Value) -> Result<Value, Error> {
    let value = get(result, "seconds", "a result")?
        .cloned()
        .unwrap_or(Value::Null);
    let zero = Value::Integer(Integer::from(0u64));
    let largest = Value::Float(f64::MAX);
    let finite = matches!(value, Value::Integer(_) | Value::Float(_))
        && python::less(&value, &zero) == Some(false)
        && python::less(&largest, &value) == Some(false)
        && !matches!(value, Value::Float(float) if float.is_nan());
    if finite {
        return Ok(value);
    }
    Err(tool_failure(format!(
        "malformed evidence: {name} records {} seconds, not a finite count at or above zero",
        python::repr(&value)
    )))
}

#[cfg(test)]
#[path = "case_tests.rs"]
mod tests;
