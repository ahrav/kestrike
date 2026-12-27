//! The report and the receipt of one rc11 judgment. The receipt's `inputs` hold the digest of each
//! evidence file and committed file the judgment and the credit bind, taken from the bytes the
//! judgment read where it read them.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use super::Set;
use super::identity::litmus_names;
use super::judgment::{
    Failure, Judged, judge, linked, member_path, member_path_os, over_pins, read_json,
};
use super::reads::{Reads, Refusal, exists, is_linked, listing};
use crate::environ::Environ;
use crate::genmc::refusal::Code;
use crate::json::{Integer, Object, Value};
use crate::text::Text;
use crate::verify_receipts::pin_lines;

/// The committed files a receipt binds beside the declaration and the litmus files.
const COMMITTED: [&str; 3] = [
    "scripts/test-inventory.json",
    "scripts/test-registry.json",
    "verification/obligations.json",
];

const CI: [&str; 3] = ["GITHUB_RUN_ID", "GITHUB_RUN_ATTEMPT", "GITHUB_JOB"];

/// One judgment's report and receipt. The receipt's `inputs` bind the `report.json` that stood in the
/// evidence directory at the judgment; the `judge` command updates `inputs` with the written report's
/// digest.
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
/// [`Failure::Malformed`] to `malformed evidence: <fault>`. Where [`judge`] credits and `pins.txt` is a
/// symbolic link, `derive` gives the tool failure `<path> is a symbolic link`. Where [`judge`] credits
/// and [`pin_lines`] counts more than 4096 lines or more than 1048576 bytes in `pins.txt`, `derive`
/// gives the tool failure `pins.txt holds more than 4096 lines` or `pins.txt holds more than 1048576
/// bytes`.
pub fn derive(
    top: &Path,
    set: &Set,
    evidence: &Path,
    revision: Option<&Text>,
    host: bool,
    environ: &Environ,
) -> Result<Derived, Failure> {
    derive_reading(
        top,
        set,
        evidence,
        revision,
        host,
        environ,
        &mut Reads::new(),
    )
}

fn derive_reading(
    top: &Path,
    set: &Set,
    evidence: &Path,
    revision: Option<&Text>,
    host: bool,
    environ: &Environ,
    reads: &mut Reads,
) -> Result<Derived, Failure> {
    let mut expected = None;
    let judged = read_json(reads, &top.join(set.expected))
        .map_err(Failure::from)
        .and_then(|declared| {
            let declared = expected.insert(declared);
            judge(top, set, evidence, declared, host, reads)
        })
        .and_then(|results| {
            let pins = member_path(evidence, "pins.txt");
            match reads.unlinked(&pins) {
                Err(error) if is_linked(&error) => Err(linked(&pins)),
                Ok(bytes) => pinned_lines(bytes).map(|_| results),
                Err(_) => Ok(results),
            }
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
        reads,
        Record {
            set,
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
    set: &'r Set,
    revision: Option<&'r Text>,
    completion: &'static str,
    code: u8,
    reason: Value,
    tests: Object,
    expected: Option<&'r Value>,
    environ: &'r Environ,
}

/// `inputs` gives the digests a receipt binds: `identity.json`, `pins.txt`, `report.json` and each
/// `herd-*` entry of `evidence` in name order, under its name, from the bytes `reads` holds for it or
/// else where it is a regular file with links followed. A name whose [`Reads::unlinked`] call failed,
/// and a `pins.txt` for which [`pinned`] gives `None`, get no digest.
/// The committed files, the declaration and each litmus file follow under their repository paths.
///
/// # Errors
///
/// `inputs` returns [`Failure::Os`] with the error of a [`Refusal::Failed`] name that is a regular
/// file with links followed.
fn inputs(top: &Path, set: &Set, evidence: &Path, reads: &mut Reads) -> Result<Object, Failure> {
    let mut names: Vec<Vec<u8>> = ["identity.json", "pins.txt", "report.json"]
        .into_iter()
        .map(|name| name.as_bytes().to_vec())
        .collect();
    let mut runs: Vec<Vec<u8>> = listing(evidence)
        .map_err(Failure::Os)?
        .into_iter()
        .map(|name| name.as_bytes().to_vec())
        .filter(|name| name.starts_with(b"herd-"))
        .collect();
    let probe = member_path(evidence, "herd-");
    runs.extend(
        reads
            .held()
            .filter(|path| path.parent() == probe.parent())
            .filter_map(|path| path.file_name())
            .map(|name| name.as_bytes().to_vec())
            .filter(|name| name.starts_with(b"herd-")),
    );
    runs.sort();
    runs.dedup();
    names.extend(runs);
    let mut digests = Object::new();
    for name in names {
        let path = member_path_os(evidence, OsStr::from_bytes(&name));
        let is_file = |path: &Path| crate::genmc::is_file(path).map_err(Failure::Os);
        let held = if name == b"pins.txt" {
            pinned(reads, &path)?.is_some()
        } else {
            match reads.refusal(&path) {
                None => reads.holds(&path) || is_file(&path)?,
                Some(Refusal::Failed(error)) if is_file(&path)? => return Err(Failure::Os(error)),
                Some(_) => false,
            }
        };
        if held {
            let digest = digest(reads, &path)?;
            digests.insert(Text::from_os(OsStr::from_bytes(&name)), string(&digest));
        }
    }
    let directory = top.join(set.litmus);
    let mut litmus: Vec<Vec<u8>> = litmus_names(&directory)?
        .into_iter()
        .map(|name| name.as_bytes().to_vec())
        .collect();
    litmus.extend(
        reads
            .held()
            .filter(|path| path.parent() == Some(directory.as_path()))
            .filter_map(|path| path.file_name())
            .map(|name| name.as_bytes().to_vec())
            .filter(|name| name.ends_with(b".litmus")),
    );
    litmus.sort();
    litmus.dedup();
    let mut committed: Vec<Vec<u8>> = COMMITTED
        .into_iter()
        .chain([set.expected])
        .map(|path| path.as_bytes().to_vec())
        .collect();
    committed.extend(litmus.into_iter().map(|name| {
        let mut path = format!("{}/", set.litmus).into_bytes();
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
    reads.digest(path).map_err(Failure::Os)
}

/// `pinned` reads `pins.txt` at `path` through [`Reads::unlinked`], and gives `None` where the entry is
/// a symbolic link or is absent.
///
/// # Errors
///
/// `pinned` returns [`Failure::Os`] for any other failed open or read.
fn pinned<'r>(reads: &'r mut Reads, path: &Path) -> Result<Option<&'r [u8]>, Failure> {
    match reads.unlinked(path) {
        Err(error) if is_linked(&error) || !exists(path).map_err(Failure::Os)? => Ok(None),
        read => read.map(Some).map_err(Failure::Os),
    }
}

fn pinned_lines(bytes: &[u8]) -> Result<Vec<Text>, Failure> {
    pin_lines(&String::from_utf8_lossy(bytes), true, over_pins)
}

/// `receipt` encodes `record` in the receipt verifier's import form. Its provenance is `pins.txt`
/// decoded with each ill-formed sequence as U+FFFD, stripped and split into lines, and empty where
/// [`pinned`] gives `None`.
fn receipt(
    top: &Path,
    evidence: &Path,
    reads: &mut Reads,
    record: Record<'_>,
) -> Result<Value, Failure> {
    let credited = record.code == 0;
    let inputs = inputs(top, record.set, evidence, reads)?;
    let pins = member_path(evidence, "pins.txt");
    let provenance: Vec<Value> = match pinned(reads, &pins)?.map(pinned_lines) {
        Some(Ok(lines)) => lines.into_iter().map(Value::String).collect(),
        Some(Err(over)) if credited => return Err(over),
        Some(Err(_)) | None => Vec::new(),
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
    receipt.insert("module", record.set.module().map_or(Value::Null, string));
    receipt.insert("lane", string("rc11"));
    receipt.insert(
        "revision",
        record
            .revision
            .map_or(Value::Null, |revision| Value::String(revision.clone())),
    );
    receipt.insert("inputs", Value::Object(inputs));
    receipt.insert("tool", Value::Object(tool));
    receipt.insert(
        "assumptions",
        Value::Array(record.set.assumptions.into_iter().map(string).collect()),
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
