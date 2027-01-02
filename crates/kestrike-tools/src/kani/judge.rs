//! The judgment of one evidence directory for one profile, and the report and the receipt it derives.
//!
//! [`judge`] runs its checks in a fixed order and returns the first refusal: the identity, the bound
//! files, the pins, the manifests, the source surface, the tracked names, the cargo configuration,
//! the listing, the run
//! record and its provenance, the batch files, each recorded batch, the stop, the completion, then
//! each batch's judgment. A refusal raised inside a batch names that batch where the profile has
//! several. [`derive`] turns the outcome into the report and the receipt; a credited receipt binds
//! the digest of every input the judgment read, and a refused one each committed input it can read.

use std::collections::BTreeSet;
use std::env;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use super::built::{Built, LISTED, batch_record, is_batch_record};
use super::declaration::{
    BatchFiles, Declaration, batch_files, batches, declaration, gap_assumptions,
};
use super::evidence::{Entry, Evidence};
use super::identity::{Host, check_identity, pin_lines, sha256};
use super::output::{HarnessResult, judge_batch};
use super::run::{check_batch_files, check_provenance, check_run, check_stop, read_batch};
use super::surface::{
    build_sources, check_config, check_inventory, check_kani_config, check_listed, check_manifests,
    check_names, check_surface, manifests,
};
use super::{EXPECTED, INVENTORY, RUN_RECORD, VERUS, located_batch};
use crate::genmc::refusal::{Code, Error, Refusal, member, tool_failure};
use crate::json::{Integer, Object, Value};
use crate::judges;
use crate::text::{Text, newlines};

/// The package directory of the tools crate, relative to the checkout's top, under which
/// [`judges::files`] names the judge's hashed sources.
pub const TOOLS: &str = "crates/kestrike-tools";

/// A credited receipt binds these committed catalogs; a refused receipt binds each it can read.
const CATALOGS: [&str; 3] = [
    "scripts/test-inventory.json",
    "scripts/test-registry.json",
    "verification/obligations.json",
];

/// The evidence files a receipt binds where they stand, ahead of the batch files.
const BOUND: [&str; 8] = [
    "identity.json",
    "pins.txt",
    "report.json",
    "cargo-config.json",
    "kani-list.json",
    LISTED,
    RUN_RECORD,
    "Cargo.lock",
];

/// `check_bound` refuses evidence that lacks `pins.txt` or `Cargo.lock` as a regular file, or whose
/// pins are not UTF-8: a credited receipt binds the digest of each and states the pins as its tool
/// provenance.
///
/// # Errors
///
/// A tool failure naming the missing file or the decoding error; [`Error::Os`] for a failed read.
pub fn check_bound(evidence: &Evidence) -> Result<String, Error> {
    let mut read = Vec::new();
    for name in ["pins.txt", "Cargo.lock"] {
        match evidence.file(name)? {
            Some(entry) => read.push(entry),
            None => {
                return Err(tool_failure(format!(
                    "the evidence holds no regular file {name}, which a credited receipt binds"
                )));
            }
        }
    }
    let Entry::File { bytes: pins, .. } = &*read[0] else {
        return Err(Error::Index(
            "check_bound read pins.txt as a file".to_owned(),
        ));
    };
    match std::str::from_utf8(pins) {
        Ok(text) => Ok(text.to_owned()),
        Err(error) => Err(tool_failure(format!(
            "pins.txt is not UTF-8: {}",
            decode_error(pins, &error)
        ))),
    }
}

/// `binds` identifies candidate evidence-digest keys for [`inputs`].
pub(super) fn binds(name: &str) -> bool {
    BOUND.contains(&name) || super::is_batch_file(name) || is_batch_record(name)
}

fn over_pins(bound: String) -> Error {
    tool_failure(format!("pins.txt holds {bound}"))
}

pub(crate) fn decode_error(bytes: &[u8], error: &std::str::Utf8Error) -> String {
    let at = error.valid_up_to();
    let byte = bytes[at];
    let reason = match error.error_len() {
        None => "unexpected end of data",
        Some(_) if (0x80..0xc2).contains(&byte) || byte > 0xf4 => "invalid start byte",
        Some(_) => "invalid continuation byte",
    };
    format!("'utf-8' codec can't decode byte 0x{byte:02x} in position {at}: {reason}")
}

/// `judge` returns the result of every harness of `profile`, judged batch by batch, or the first
/// refusal. `host` says whether the record's files are checked on this host.
///
/// # Errors
///
/// The first refusal of the checks in the module's order; the error of a failed read.
pub fn judge(
    top: &Path,
    evidence: &Evidence,
    expected: &Declaration,
    record: &Value,
    profile: Option<&str>,
    revision: Option<&str>,
    host: &Host,
) -> Result<Vec<(String, HarnessResult)>, Error> {
    check_identity(expected, record, host)?;
    let pins = newlines(check_bound(evidence)?);
    let lines: Vec<String> = crate::verify_receipts::pin_lines(&pins, false, over_pins)?
        .iter()
        .map(ToString::to_string)
        .collect();
    if lines != pin_lines(record)? {
        return Err(tool_failure(
            "pins.txt is not the provenance identity.json records".to_owned(),
        ));
    }
    check_manifests(top)?;
    let Some(listed) = Built::read(evidence, LISTED)? else {
        return Err(tool_failure(format!(
            "the evidence holds no {LISTED}, Cargo's record of the inputs to the listing's build"
        )));
    };
    let proved = check_surface(top, expected, &listed.below(top)?)?;
    check_names(top, &env::vars_os().collect())?;
    check_config(evidence)?;
    check_kani_config(evidence)?;
    let listing = evidence.json("kani-list.json")?;
    check_inventory(expected, &listing)?;
    check_listed(&proved, &listing)?;
    let planned = batches(expected, profile)?;
    let profile = profile.expect("batches accepted a named profile");
    let files = batch_files(planned.len());
    let run = check_run(evidence, profile, planned.len())?;
    check_provenance(evidence, &run, revision)?;
    let names = evidence.names()?;
    let recorded = recorded_batches(evidence, &names, expected, &planned, &files, profile, &run)?;
    let version = match member(record, "version")? {
        Value::String(version) => version.clone(),
        _ => {
            return Err(Error::Type(
                "the identity's version is no string".to_owned(),
            ));
        }
    };
    let mut results = Vec::new();
    for (at, names) in planned.iter().enumerate() {
        let (code, text) = &recorded[at];
        let judged = judge_batch(expected, &version, names, *code, text);
        results.extend(located(judged, at + 1, files.len())?);
    }
    for (at, batch) in files.iter().enumerate() {
        located(check_build(evidence, &listed, batch), at + 1, files.len())?;
    }
    results.sort_by(|(left, _), (right, _)| left.cmp(right));
    Ok(results)
}

/// `recorded_batches` returns the exit code and the output text of each batch of the run that `run` records:
/// every one of `planned`, in the files of `files`, with no other batch's file among `names`, the names of the
/// evidence directory.
///
/// # Errors
///
/// The first refusal of [`check_batch_files`], [`read_batch`] and [`check_stop`], and a tool failure for a
/// record that is not marked complete.
pub(super) fn recorded_batches(
    evidence: &Evidence,
    names: &[OsString],
    expected: &Declaration,
    planned: &[Vec<String>],
    files: &[BatchFiles],
    profile: &str,
    run: &Value,
) -> Result<Vec<(u64, String)>, Error> {
    let entries = match member(run, "runs")? {
        Value::Array(entries) => entries.clone(),
        _ => return Err(Error::Type("the run record's runs is no list".to_owned())),
    };
    check_batch_files(names, profile, &files[..entries.len()])?;
    let workers = member(run, "workers")?;
    let mut recorded = Vec::new();
    for (at, entry) in entries.iter().enumerate() {
        let read = read_batch(evidence, expected, &planned[at], &files[at], entry, workers);
        recorded.push(located(read, at + 1, files.len())?);
    }
    let codes: Vec<Option<u64>> = recorded.iter().map(|(code, _)| Some(*code)).collect();
    if let Some(stopped) = check_stop(run, &codes, profile, files.len())? {
        return Err(Error::Refusal(stopped));
    }
    if member(run, "complete")? != &Value::Bool(true) {
        return Err(tool_failure(format!(
            "the {profile} run record is not marked complete: the lane stopped before its last \
             batch exited"
        )));
    }
    Ok(recorded)
}

fn check_build(evidence: &Evidence, listed: &Built, files: &BatchFiles) -> Result<(), Error> {
    let name = batch_record(files.stem());
    let Some(built) = Built::read(evidence, &name)? else {
        return Err(tool_failure(format!(
            "the evidence holds no {name}, Cargo's record of the inputs to the batch's build"
        )));
    };
    let of = |record: &Built| -> BTreeSet<String> { record.paths().iter().cloned().collect() };
    let (batch, listing) = (of(&built), of(listed));
    match batch.symmetric_difference(&listing).next() {
        None => Ok(()),
        Some(lone) => Err(tool_failure(format!(
            "{name} and {LISTED} name different inputs: {} stands in one of them alone, so \
             the batch's build read other files than the listing's build",
            Text::from(lone.as_str()).repr()
        ))),
    }
}

/// `located` strips every trailing `.` from a refusal's reason and appends the batch's place,
/// `number` of `count`; the refusal keeps its code and completion.
pub(super) fn located<T>(
    outcome: Result<T, Error>,
    number: usize,
    count: usize,
) -> Result<T, Error> {
    outcome.map_err(|error| match error {
        Error::Refusal(refusal) => {
            let reason = refusal.reason().trim_end_matches('.');
            Error::Refusal(Refusal::with_completion(
                refusal.code(),
                format!("{reason}{}", located_batch(number, count)),
                refusal.completion(),
            ))
        }
        other => other,
    })
}

/// `committed` gives the committed files a judgment depends on, under `top`: the declaration, the
/// Verus declaration and inventory for checking gap closures, the files from
/// [`build_sources`] in the order it returns them, then each hashed judge source in the
/// order of [`judges::files`]. A receipt binds each, so a changed judge source refuses it at credit.
///
/// # Errors
///
/// `committed` returns the refusal of [`build_sources`].
pub fn committed(top: &Path, evidence: &Evidence) -> Result<Vec<PathBuf>, Error> {
    let read = match Built::read(evidence, LISTED)? {
        Some(listed) => listed.below(top)?,
        None => Vec::new(),
    };
    let mut files = vec![top.join(EXPECTED), top.join(VERUS), top.join(INVENTORY)];
    let environ = std::env::vars_os().collect();
    files.extend(
        build_sources(top, &environ, &read)?
            .into_iter()
            .map(|path| top.join(path)),
    );
    files.extend(judge_sources().into_iter().map(|path| top.join(path)));
    Ok(files)
}

/// `judge_sources` names the judge's hashed sources relative to the checkout's top.
pub fn judge_sources() -> Vec<String> {
    judges::files("kani")
        .expect("kani is a judge of the build")
        .iter()
        .map(|path| format!("{TOOLS}/{path}"))
        .collect()
}

/// `inputs` gives the digests a receipt binds, keyed by evidence name or checkout path. With
/// `credited` true, `inputs` hashes every committed input. With `credited` false, it skips an
/// evidence name [`Evidence::entry`] refuses and a checkout file it cannot hash, and where
/// [`committed`] returns an error it hashes the catalogs, the declarations, the inventory and the
/// manifests.
///
/// # Errors
///
/// `inputs` propagates non-refusal errors from evidence reads. With `credited` true it also
/// propagates those refusals, every error of [`committed`] and a failed checkout read.
pub fn inputs(top: &Path, evidence: &Evidence, credited: bool) -> Result<Object, Error> {
    let mut names: Vec<OsString> = BOUND.iter().map(OsString::from).collect();
    let mut present: Vec<OsString> = evidence
        .names()?
        .into_iter()
        .filter(|name| {
            let name = Text::from_os(name);
            super::run::names_batch_file(&name) || name.to_str().is_some_and(is_batch_record)
        })
        .collect();
    present.sort();
    names.extend(present);
    let mut digests = Object::new();
    for name in names {
        match evidence.entry(&name) {
            Ok(entry) => {
                if let Entry::File { sha256, .. } | Entry::Digest { sha256 } = &*entry {
                    digests.insert(Text::from_os(&name), string(sha256.clone()));
                }
            }
            Err(Error::Refusal(_)) if !credited => {}
            Err(error) => return Err(error),
        }
    }
    let files = match committed(top, evidence) {
        Ok(files) => files,
        Err(error) if credited => return Err(error),
        Err(_) => [EXPECTED, VERUS, INVENTORY]
            .map(String::from)
            .into_iter()
            .chain(manifests())
            .map(|path| top.join(path))
            .collect(),
    };
    for path in CATALOGS.iter().map(|path| top.join(path)).chain(files) {
        let key = relative(top, &path)?;
        match sha256(&path) {
            Ok(digest) => digests.insert(key, string(digest)),
            Err(error) if credited => return Err(error),
            Err(_) => {}
        }
    }
    Ok(digests)
}

pub(crate) fn relative(top: &Path, path: &Path) -> Result<Text, Error> {
    match path.strip_prefix(top) {
        Ok(relative) => Ok(Text::from_os(relative.as_os_str())),
        Err(_) => Err(Error::Value(format!(
            "'{}' is not in the subpath of '{}' OR one path is relative and the other is absolute.",
            path.display(),
            top.display()
        ))),
    }
}

fn string(text: String) -> Value {
    Value::String(Text::from(text))
}

pub fn verdict(code: u8) -> &'static str {
    match code {
        0 => "credited",
        1 => "outcome mismatch",
        2 => "tool failure",
        _ => "incomplete",
    }
}

/// `malformed` gives the judgment's reason for an error other than a refusal: `Error::Os` names an
/// unread input, and the other variants give Python-style exception text behind
/// `malformed evidence: `.
pub(crate) fn malformed(error: &Error) -> String {
    let shown = |class: &str, text: &str| {
        format!("malformed evidence: {class}({})", Text::from(text).repr())
    };
    match error {
        Error::Os(error) => format!("the judgment cannot read an input: {error}"),
        Error::Loop(text) => format!("the judgment cannot read an input: {text}"),
        Error::Key(key) => format!("malformed evidence: KeyError({key})"),
        Error::Type(text) => shown("TypeError", text),
        Error::Value(text) => shown("ValueError", text),
        Error::Runtime(text) => shown("RecursionError", text),
        Error::Index(text) => shown("IndexError", text),
        Error::Refusal(refusal) => refusal.reason().to_owned(),
    }
}

pub struct Outcome {
    pub code: u8,
    pub reason: Option<String>,
    pub completion: String,
    pub results: Vec<(String, HarnessResult)>,
}

/// `derive` judges `evidence` for `profile` at `revision` and returns the report and the receipt the
/// judgment supports as values.
///
/// # Errors
///
/// `derive` returns the error of [`receipt`].
pub fn derive(
    top: &Path,
    evidence: &Path,
    revision: Option<&str>,
    profile: Option<&str>,
    host: &Host,
) -> Result<(Value, Value), Error> {
    let evidence = &Evidence::new(evidence);
    let expected = declaration(top)?;
    let judged = evidence
        .json("identity.json")
        .and_then(|record| judge(top, evidence, &expected, &record, profile, revision, host));
    let outcome = match judged {
        Ok(results) => Outcome {
            code: 0,
            reason: None,
            completion: "completed".to_owned(),
            results,
        },
        Err(Error::Refusal(refusal)) => Outcome {
            code: refusal.code().exit(),
            reason: Some(refusal.reason().to_owned()),
            completion: refusal.completion().to_owned(),
            results: Vec::new(),
        },
        Err(error) => Outcome {
            code: Code::ToolFailure.exit(),
            reason: Some(malformed(&error)),
            completion: "tool failure".to_owned(),
            results: Vec::new(),
        },
    };
    let report = report(&outcome, profile);
    let receipt = receipt(top, evidence, &expected, revision, profile, &outcome)?;
    Ok((report, receipt))
}

fn optional(text: Option<&str>) -> Value {
    text.map_or(Value::Null, |text| string(text.to_owned()))
}

fn harnesses(results: &[(String, HarnessResult)]) -> Value {
    let mut object = Object::new();
    for (name, result) in results {
        object.insert(name.as_str(), result.to_value());
    }
    Value::Object(object)
}

fn report(outcome: &Outcome, profile: Option<&str>) -> Value {
    let mut report = Object::new();
    report.insert("code", Value::Integer(u64::from(outcome.code).into()));
    report.insert("verdict", string(verdict(outcome.code).to_owned()));
    report.insert("credited", Value::Bool(outcome.code == 0));
    report.insert("reason", optional(outcome.reason.as_deref()));
    report.insert("profile", optional(profile));
    report.insert("harnesses", harnesses(&outcome.results));
    Value::Object(report)
}

/// `receipt` builds the receipt the tool `verify-receipts credit --receipt` reads for the
/// outcome, with the profile as its module.
///
/// # Errors
///
/// `receipt` returns the refusal of [`declaration`] and the error of [`inputs`].
pub fn receipt(
    top: &Path,
    evidence: &Evidence,
    expected: &Declaration,
    revision: Option<&str>,
    profile: Option<&str>,
    outcome: &Outcome,
) -> Result<Value, Error> {
    let credited = outcome.code == 0;
    let pins = match evidence.file("pins.txt") {
        Err(Error::Refusal(_)) if !credited => None,
        pins => pins?,
    };
    let provenance: Vec<Value> = if let Some(Entry::File { bytes, .. }) = pins.as_deref() {
        let text = String::from_utf8_lossy(bytes);
        match crate::verify_receipts::pin_lines(&text, true, over_pins) {
            Ok(lines) => lines.into_iter().map(Value::String).collect(),
            Err(_) if !credited => Vec::new(),
            Err(error) => return Err(error),
        }
    } else {
        Vec::new()
    };
    let mut assumptions = vec![
        string("bit-precise bounded proofs of the harnesses' stated domains only".to_owned()),
        string(
            "default Kani checks: assertions, arithmetic overflow, pointers, unwinding and covers"
                .to_owned(),
        ),
    ];
    if let Some(limits) = crate::genmc::refusal::lookup(&expected.declared, "limits")? {
        let Value::Object(limits) = limits else {
            return Err(Error::Type(
                "the declaration's limits is no object".to_owned(),
            ));
        };
        for (_, limit) in limits.iter() {
            assumptions.push(string(format!(
                "unproved: {}",
                crate::python::str_of(limit)
            )));
        }
    }
    assumptions.extend(gap_assumptions(expected).into_iter().map(string));
    let executions = if credited {
        let counts: Vec<Integer> = outcome
            .results
            .iter()
            .map(|(_, result)| result.checks.into())
            .collect();
        Value::Integer(Integer::sum(&counts).expect("a sum of check counts holds few digits"))
    } else {
        Value::Integer(0u64.into())
    };
    let executed: Vec<Value> = if credited {
        outcome
            .results
            .iter()
            .map(|(name, _)| string(name.clone()))
            .collect()
    } else {
        Vec::new()
    };
    let profile_text = profile.map_or_else(|| "None".to_owned(), str::to_owned);
    let mut tool = Object::new();
    tool.insert("name", string("kani".to_owned()));
    tool.insert("provenance", Value::Array(provenance));
    let mut bounds = Object::new();
    bounds.insert("harnesses", harnesses(&outcome.results));
    let mut selection = Object::new();
    selection.insert("credited", Value::Bool(credited));
    selection.insert("reason", optional(outcome.reason.as_deref()));
    let mut ci = Object::new();
    for key in ["GITHUB_RUN_ID", "GITHUB_RUN_ATTEMPT", "GITHUB_JOB"] {
        let value =
            env::var_os(key).map_or(Value::Null, |value| Value::String(Text::from_os(&value)));
        ci.insert(key, value);
    }
    let mut receipt = Object::new();
    receipt.insert("job", string("kani".to_owned()));
    receipt.insert("module", optional(profile));
    receipt.insert("lane", string(format!("kani {profile_text}")));
    receipt.insert("revision", optional(revision));
    receipt.insert("inputs", Value::Object(inputs(top, evidence, credited)?));
    receipt.insert("tool", Value::Object(tool));
    receipt.insert("assumptions", Value::Array(assumptions));
    receipt.insert("bounds", Value::Object(bounds));
    receipt.insert("completion", string(outcome.completion.clone()));
    receipt.insert("violation", Value::Null);
    receipt.insert("detail", optional(outcome.reason.as_deref()));
    receipt.insert("selection", Value::Object(selection));
    receipt.insert("executions", executions);
    receipt.insert("executed", Value::Array(executed));
    receipt.insert("failed", Value::Array(Vec::new()));
    receipt.insert(
        "replay",
        string(format!("bash scripts/rust-lane.sh kani {profile_text}")),
    );
    receipt.insert("ci", Value::Object(ci));
    Ok(Value::Object(receipt))
}

#[cfg(test)]
#[path = "judge_tests.rs"]
pub(crate) mod tests;
