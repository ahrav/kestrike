//! The report and the receipt of one rc11 judgment. The receipt's `inputs` hold the digest of each
//! evidence file and committed file the judgment and the credit bind, taken from the bytes the
//! judgment read where it read them.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use super::judgment::{Failure, Judged, judge, read_json};
use super::reads::{Reads, os_words};
use super::{EXPECTED, LITMUS};
use crate::environ::Environ;
use crate::genmc::refusal::Code;
use crate::json::{Integer, Object, Value};
use crate::text::Text;

/// The committed files a receipt binds beside the declaration and the litmus files.
const COMMITTED: [&str; 3] = [
    "scripts/test-inventory.json",
    "scripts/test-registry.json",
    "verification/obligations.json",
];

const ASSUMPTIONS: [&str; 2] = [
    "finite C11/RC11 litmus evidence for the inventoried encodings only",
    "the Rust translation, compiler and hardware obligations stay separate",
];

const CI: [&str; 3] = ["GITHUB_RUN_ID", "GITHUB_RUN_ATTEMPT", "GITHUB_JOB"];

pub struct Derived {
    pub code: u8,
    pub reason: Option<String>,
    pub report: Value,
    pub receipt: Value,
}

fn verdict(code: u8) -> &'static str {
    match code {
        0 => "credited",
        1 => "outcome mismatch",
        2 => "tool failure",
        _ => "incomplete",
    }
}

fn string(text: &str) -> Value {
    Value::String(text.into())
}

/// `derive` judges `evidence` against the declaration and litmus files under `top`, on the lane's host
/// where `host` is true, and returns in memory the report and the receipt the judgment supports for
/// `revision`. The receipt's `ci` holds the three `GITHUB_` variables of `environ`, `null` where one
/// is unset.
///
/// # Errors
///
/// `derive` returns [`Failure::Os`] for a file the judgment or the receipt cannot read, and
/// [`Failure::Crash`] for a recorded path whose resolution meets a link loop. A
/// [`Failure::Refused`] sets the report's reason to the refusal's reason, and a
/// [`Failure::Malformed`] to `malformed evidence: <fault>`.
pub fn derive(
    top: &Path,
    evidence: &Path,
    revision: Option<&Text>,
    host: bool,
    environ: &Environ,
) -> Result<Derived, Failure> {
    let mut reads = Reads::new();
    let mut expected = None;
    let judged = read_json(&mut reads, &top.join(EXPECTED))
        .map_err(Failure::from)
        .and_then(|declared| {
            let declared = expected.insert(declared);
            judge(top, evidence, declared, host, &mut reads)
        });
    let (code, reason, completion, results) = match judged {
        Ok(results) => (0, None, "completed", results),
        Err(Failure::Refused(refusal)) => (
            refusal.code().exit(),
            Some(refusal.reason().to_owned()),
            refusal.completion(),
            BTreeMap::new(),
        ),
        Err(Failure::Malformed(fault)) => (
            Code::ToolFailure.exit(),
            Some(format!("malformed evidence: {fault}")),
            "tool failure",
            BTreeMap::new(),
        ),
        Err(failure) => return Err(failure),
    };
    let tests: Object = results
        .iter()
        .fold(Object::new(), |mut tests, (name, judged)| {
            tests.insert(name.as_str(), Judged::value(judged));
            tests
        });
    let reason_value = reason.as_deref().map_or(Value::Null, string);
    let mut report = Object::new();
    report.insert("code", Value::Integer(Integer::from(u64::from(code))));
    report.insert("verdict", string(verdict(code)));
    report.insert("credited", Value::Bool(code == 0));
    report.insert("reason", reason_value.clone());
    report.insert("tests", Value::Object(tests.clone()));
    let receipt = receipt(
        top,
        evidence,
        &mut reads,
        Record {
            revision,
            completion,
            code,
            reason: reason_value,
            tests,
            expected: expected.as_ref(),
            environ,
        },
    )?;
    Ok(Derived {
        code,
        reason,
        report: Value::Object(report),
        receipt,
    })
}

struct Record<'r> {
    revision: Option<&'r Text>,
    completion: &'static str,
    code: u8,
    reason: Value,
    tests: Object,
    expected: Option<&'r Value>,
    environ: &'r Environ,
}

/// `inputs` gives the digests a receipt binds: `identity.json`, `pins.txt`, `report.json` and each
/// `herd-*` entry of `evidence` in name order, each where it is a regular file with links followed,
/// under its name; then the committed files, the declaration and each litmus file under their
/// repository paths.
fn inputs(top: &Path, evidence: &Path, reads: &mut Reads) -> Result<Object, Failure> {
    let mut names: Vec<Vec<u8>> = ["identity.json", "pins.txt", "report.json"]
        .into_iter()
        .map(|name| name.as_bytes().to_vec())
        .collect();
    let mut runs: Vec<Vec<u8>> = std::fs::read_dir(evidence)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.file_name().as_bytes().to_vec())
        .filter(|name| name.starts_with(b"herd-"))
        .collect();
    runs.sort();
    names.extend(runs);
    let mut digests = Object::new();
    for name in names {
        let path = evidence.join(OsStr::from_bytes(&name));
        if crate::genmc::is_file(&path).map_err(Failure::Os)? {
            let digest = digest(reads, &path)?;
            digests.insert(Text::from_os(OsStr::from_bytes(&name)), string(&digest));
        }
    }
    let mut litmus: Vec<Vec<u8>> = std::fs::read_dir(top.join(LITMUS))
        .map_err(|error| Failure::Os(os_words(&error, &top.join(LITMUS))))?
        .map(|entry| entry.map(|entry| entry.file_name().as_bytes().to_vec()))
        .collect::<Result<_, _>>()
        .map_err(Failure::Os)?;
    litmus.retain(|name| name.ends_with(b".litmus"));
    litmus.sort();
    let mut committed: Vec<Vec<u8>> = COMMITTED
        .into_iter()
        .chain([EXPECTED])
        .map(|path| path.as_bytes().to_vec())
        .collect();
    committed.extend(litmus.into_iter().map(|name| {
        let mut path = format!("{LITMUS}/").into_bytes();
        path.extend(name);
        path
    }));
    for path in committed {
        let digest = digest(reads, &top.join(OsStr::from_bytes(&path)))?;
        digests.insert(Text::from_os(OsStr::from_bytes(&path)), string(&digest));
    }
    Ok(digests)
}

fn digest(reads: &mut Reads, path: &Path) -> Result<String, Failure> {
    reads
        .digest(path)
        .map_err(|error| Failure::Os(os_words(&error, path)))
}

/// `receipt` encodes `record` in the receipt verifier's import form. Its provenance is `pins.txt`
/// decoded with each ill-formed sequence as U+FFFD, stripped and split into lines, and empty where no
/// entry exists at `evidence/pins.txt`.
fn receipt(
    top: &Path,
    evidence: &Path,
    reads: &mut Reads,
    record: Record<'_>,
) -> Result<Value, Failure> {
    let credited = record.code == 0;
    let pins = evidence.join("pins.txt");
    let provenance: Vec<Value> = if pins.exists() {
        let bytes = reads
            .bytes(&pins)
            .map_err(|error| Failure::Os(os_words(&error, &pins)))?;
        Text::from(String::from_utf8_lossy(bytes).as_ref())
            .strip()
            .splitlines()
            .into_iter()
            .map(Value::String)
            .collect()
    } else {
        Vec::new()
    };
    let mut tool = Object::new();
    tool.insert("name", string("herd7"));
    tool.insert("provenance", Value::Array(provenance));
    let options = match record.expected {
        Some(Value::Object(expected)) => expected.get("options").cloned().unwrap_or(Value::Null),
        _ => Value::Null,
    };
    let mut bounds = Object::new();
    bounds.insert("options", options);
    let executed: Vec<Value> = record
        .tests
        .iter()
        .map(|(name, _)| Value::String(name.clone()))
        .collect();
    let count = if credited { executed.len() } else { 0 };
    bounds.insert("tests", Value::Object(record.tests));
    let mut selection = Object::new();
    selection.insert("credited", Value::Bool(credited));
    selection.insert("reason", record.reason.clone());
    let mut ci = Object::new();
    for key in CI {
        let value = crate::environ::get(record.environ, key);
        ci.insert(
            key,
            value.map_or(Value::Null, |value| Value::String(Text::from_os(value))),
        );
    }
    let mut receipt = Object::new();
    receipt.insert("job", string("rc11"));
    receipt.insert("module", Value::Null);
    receipt.insert("lane", string("rc11"));
    receipt.insert(
        "revision",
        record
            .revision
            .map_or(Value::Null, |revision| Value::String(revision.clone())),
    );
    receipt.insert("inputs", Value::Object(inputs(top, evidence, reads)?));
    receipt.insert("tool", Value::Object(tool));
    receipt.insert(
        "assumptions",
        Value::Array(ASSUMPTIONS.into_iter().map(string).collect()),
    );
    receipt.insert("bounds", Value::Object(bounds));
    receipt.insert("completion", string(record.completion));
    receipt.insert("violation", Value::Null);
    receipt.insert("detail", record.reason);
    receipt.insert("selection", Value::Object(selection));
    receipt.insert("executions", Value::Integer(Integer::from(count)));
    receipt.insert(
        "executed",
        Value::Array(if credited { executed } else { Vec::new() }),
    );
    receipt.insert("failed", Value::Array(Vec::new()));
    receipt.insert("replay", string("bash scripts/rust-lane.sh rc11"));
    receipt.insert("ci", Value::Object(ci));
    Ok(Value::Object(receipt))
}

#[cfg(test)]
#[path = "report_tests.rs"]
mod tests;
