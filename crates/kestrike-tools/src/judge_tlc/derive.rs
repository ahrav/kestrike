//! The TLC judge's composition reads the registry and the identity record, checks the record, the
//! static contract and the evidence in that order, and builds the report and the receipt of a run.

use std::fs;
use std::path::Path;

use super::case::{Judged, evidence_rules};
use super::contract::contract;
use super::registry::{
    Model, REGISTRY, missing, model_digests, read_evidence, read_json, registry,
};
use super::report::span_report;
use super::run::identity_rules;
use crate::environ::{self, Environ};
use crate::fis_controller::SystemError;
use crate::genmc::refusal::{Code, Error};
use crate::json::{Integer, Object, Value};
use crate::python;
use crate::text::Text;
use crate::tla_check;
use crate::verify_receipts::pin_lines;

/// The evidence files whose digests a receipt binds where they exist, in the receipt's order.
const EVIDENCE: [&str; 6] = [
    "identity.json",
    "report.json",
    "tlc.argv",
    "tlc.exit",
    "tlc.txt",
    "results.json",
];

/// `commit.txt` stores the lane's commit ID followed by one line feed.
const COMMIT_RECORD: &str = "commit.txt";

/// The committed files a receipt binds ahead of the registry and the models.
const COMMITTED: [&str; 3] = [
    "scripts/test-inventory.json",
    "scripts/test-registry.json",
    "verification/obligations.json",
];

/// A judgment that credits its run, with the digests of the reads that judged it.
#[derive(Clone, Debug, PartialEq)]
pub struct Credited {
    pub judged: Judged,
    pub identity: String,
    pub registry: String,
    pub models: Vec<Model>,
}

/// The registry a judgment read, where the read succeeded, and the judgment's verdict.
#[derive(Debug)]
pub struct Judgment {
    pub registry: Option<Object>,
    pub verdict: Result<Credited, Error>,
}

/// `judgment` reads the registry and `identity.json`, then checks the record by [`identity_rules`], the
/// static contract of `profile` by [`contract`] once, and the evidence by [`evidence_rules`].
pub fn judgment(top: &Path, evidence: &Path, profile: &str, pinned: bool, host: bool) -> Judgment {
    let (declared, digest) = match registry(top) {
        Ok(read) => read,
        Err(error) => {
            return Judgment {
                registry: None,
                verdict: Err(error),
            };
        }
    };
    let verdict = judged(top, evidence, &declared, digest, profile, pinned, host);
    Judgment {
        registry: Some(declared),
        verdict,
    }
}

fn judged(
    top: &Path,
    evidence: &Path,
    declared: &Object,
    digest: String,
    profile: &str,
    pinned: bool,
    host: bool,
) -> Result<Credited, Error> {
    let (record, identity) = read_json(evidence, Path::new("identity.json"))?;
    let registry = Value::Object(declared.clone());
    let models = identity_rules(&record, &registry, top)?;
    let source = top.join("tla");
    let all = tla_check::cases();
    let (cases, basis) = contract(declared, profile, &all, &models, &source, pinned)?;
    let judged = evidence_rules(
        evidence, &registry, &record, profile, &cases, &basis, &models, &source, pinned, host,
    )?;
    Ok(Credited {
        judged,
        identity,
        registry: digest,
        models,
    })
}

struct Outcome {
    code: u8,
    reason: Option<String>,
    completion: &'static str,
    credited: Option<Credited>,
}

fn outcome(verdict: Result<Credited, Error>) -> Result<Outcome, Error> {
    let refused = |code: u8, reason: String, completion: &'static str| Outcome {
        code,
        reason: Some(reason),
        completion,
        credited: None,
    };
    match verdict {
        Ok(credited) => Ok(Outcome {
            code: 0,
            reason: None,
            completion: "completed",
            credited: Some(credited),
        }),
        Err(Error::Refusal(refusal)) => Ok(refused(
            refusal.code().exit(),
            refusal.reason().to_owned(),
            refusal.completion(),
        )),
        Err(error @ (Error::Os(_) | Error::Runtime(_))) => Err(error),
        Err(error) => Ok(refused(
            Code::ToolFailure.exit(),
            format!("malformed evidence: {error}"),
            "tool failure",
        )),
    }
}

fn verdict_word(code: u8) -> &'static str {
    match code {
        0 => "credited",
        1 => "outcome mismatch",
        3 => "incomplete",
        _ => "tool failure",
    }
}

fn text(words: &str) -> Value {
    Value::String(Text::from(words))
}

fn present(directory: &Path, below: &str) -> Result<Option<Vec<u8>>, String> {
    match fs::symlink_metadata(directory.join(below)) {
        Err(error) if missing(&error) => Ok(None),
        Err(error) => Err(SystemError::of(&error, &[&directory.join(below)]).to_string()),
        Ok(_) => read_evidence(directory, Path::new(below)).map(Some),
    }
}

fn inputs(
    top: &Path,
    evidence: &Path,
    credited: Option<&Credited>,
    found: &mut Object,
    provenance: &mut Vec<Text>,
) -> Result<(), String> {
    let digest = |bytes: &[u8]| text(&python::hexdigest(bytes));
    for name in EVIDENCE {
        let judged = credited.and_then(|credited| match name {
            "identity.json" => Some(credited.identity.clone()),
            other => credited.judged.digests.get(other).cloned(),
        });
        match judged {
            Some(held) => found.insert(name, text(&held)),
            None => {
                if let Some(bytes) = present(evidence, name)? {
                    found.insert(name, digest(&bytes));
                }
            }
        }
    }
    if let Some(bytes) = present(evidence, "pins.txt")? {
        found.insert("pins.txt", digest(&bytes));
        let decoded = String::from_utf8(bytes).map_err(|error| {
            format!(
                "pins.txt is not UTF-8 from byte {}",
                error.utf8_error().valid_up_to()
            )
        })?;
        *provenance = pin_lines(&decoded, true, |bound| format!("pins.txt holds {bound}"))?;
    }
    for below in COMMITTED {
        let bytes = read_evidence(top, Path::new(below))?;
        found.insert(below, digest(&bytes));
    }
    match credited {
        Some(credited) => found.insert(REGISTRY, text(&credited.registry)),
        None => found.insert(REGISTRY, digest(&read_evidence(top, Path::new(REGISTRY))?)),
    }
    let models = match credited {
        Some(credited) => credited.models.clone(),
        None => model_digests(top).map_err(|error| unwrapped(&error))?,
    };
    for model in &models {
        found.insert(format!("tla/{}", model.name), text(&model.digest));
    }
    for path in super::registry::runner_sources() {
        let bytes = read_evidence(top, &path)?;
        found.insert(Text::from_os(path.as_os_str()), digest(&bytes));
    }
    Ok(())
}

fn unwrapped(error: &Error) -> String {
    let words = error.to_string();
    match words.strip_prefix("a committed model is unreadable: ") {
        Some(rest) => rest.to_owned(),
        None => words,
    }
}

/// `ran_on` binds the digest of the evidence's [`COMMIT_RECORD`] in `found` and compares the
/// bytes of that one read with `revision` and one line feed. An absent record leaves `found`
/// unchanged and returns `Ok(())`.
///
/// # Errors
///
/// `ran_on` returns `Err` on a read error. A present record requires `Some(revision)` and must
/// match the revision bytes followed by one line feed.
fn ran_on(evidence: &Path, revision: Option<&Text>, found: &mut Object) -> Result<(), String> {
    let read = present(evidence, COMMIT_RECORD);
    let Some(record) = read.map_err(|words| format!("a receipt input is unreadable: {words}"))?
    else {
        return Ok(());
    };
    found.insert(COMMIT_RECORD, text(&python::hexdigest(&record)));
    let named = revision.map(|revision| [revision.as_bytes(), b"\n"].concat());
    if named.as_deref() == Some(&record[..]) {
        return Ok(());
    }
    let head = record[..record.len().min(80)].escape_ascii();
    let revision =
        revision.map_or_else(|| "null".to_owned(), |revision| revision.repr().to_string());
    Err(format!(
        "{COMMIT_RECORD} holds \"{head}\", and the receipt's revision is {revision}: the lane ran on another commit than the receipt would name"
    ))
}

/// `derive` judges the evidence under `profile` and returns the report and the receipt as values.
/// `host` tells whether the judgment runs on the lane's host, and `environ` supplies the receipt's
/// `ci` members.
///
/// # Errors
///
/// An [`Error::Os`] or [`Error::Runtime`] of the judgment ends `derive`; every other failure is the
/// report's code and reason.
pub fn derive(
    top: &Path,
    evidence: &Path,
    revision: Option<&Text>,
    profile: &str,
    host: bool,
    environ: &Environ,
) -> Result<(Value, Value), Error> {
    let Judgment { registry, verdict } = judgment(top, evidence, profile, true, host);
    let mut outcome = outcome(verdict)?;
    let (mut inputs, mut provenance) = (Object::new(), Vec::new());
    let read = self::inputs(
        top,
        evidence,
        outcome.credited.as_ref(),
        &mut inputs,
        &mut provenance,
    );
    let read = read.map_err(|words| format!("a receipt input is unreadable: {words}"));
    if let Err(unread) = read.and_then(|()| ran_on(evidence, revision, &mut inputs)) {
        outcome.reason = Some(match outcome.reason.take() {
            Some(reason) if !reason.is_empty() => format!("{reason}; {unread}"),
            _ => unread,
        });
        outcome.code = Code::ToolFailure.exit();
        outcome.completion = "tool failure";
        outcome.credited = None;
    }
    let cases = outcome
        .credited
        .as_ref()
        .map_or_else(Object::new, |credited| credited.judged.bounds.clone());
    let credited = outcome.code == 0;
    let reason = outcome.reason.as_deref().map_or(Value::Null, text);
    let mut report = Object::new();
    report.insert(
        "code",
        Value::Integer(Integer::from(u64::from(outcome.code))),
    );
    report.insert("verdict", text(verdict_word(outcome.code)));
    report.insert("credited", Value::Bool(credited));
    report.insert("reason", reason.clone());
    report.insert("profile", text(profile));
    report.insert("cases", Value::Object(cases.clone()));
    if let Some(held) = outcome.credited.as_ref().filter(|_| credited) {
        let names: Vec<String> = cases.iter().map(|(name, _)| name.to_string()).collect();
        let (unreached, read) =
            span_report(&tla_check::cases(), &names, &held.judged.logs, &held.models);
        report.insert("unreached", Value::Object(unreached));
        report.insert("unreached_read", Value::Object(read));
    }
    let workers = registry
        .as_ref()
        .and_then(|declared| declared.get("workers").cloned())
        .unwrap_or(Value::Null);
    let receipt = receipt(
        profile, revision, inputs, provenance, workers, &cases, &outcome, reason, environ,
    );
    Ok((Value::Object(report), receipt))
}

#[allow(clippy::too_many_arguments)]
fn receipt(
    profile: &str,
    revision: Option<&Text>,
    inputs: Object,
    provenance: Vec<Text>,
    workers: Value,
    cases: &Object,
    outcome: &Outcome,
    reason: Value,
    environ: &Environ,
) -> Value {
    let credited = outcome.code == 0;
    let texts = |items: Vec<Text>| Value::Array(items.into_iter().map(Value::String).collect());
    let mut tool = Object::new();
    tool.insert("name", text("tlc"));
    tool.insert("provenance", texts(provenance));
    let mut bounds = Object::new();
    bounds.insert("workers", workers);
    bounds.insert("cases", Value::Object(cases.clone()));
    let mut selection = Object::new();
    selection.insert("credited", Value::Bool(credited));
    selection.insert("reason", reason.clone());
    let executed: Vec<Text> = if credited {
        cases.iter().map(|(name, _)| name.clone()).collect()
    } else {
        Vec::new()
    };
    let mut ci = Object::new();
    for key in ["GITHUB_RUN_ID", "GITHUB_RUN_ATTEMPT", "GITHUB_JOB"] {
        let value = environ::get(environ, key)
            .map_or(Value::Null, |value| Value::String(Text::from_os(value)));
        ci.insert(key, value);
    }
    let mut receipt = Object::new();
    receipt.insert("job", text("tlc"));
    receipt.insert("module", text(profile));
    receipt.insert("lane", text("tlc"));
    receipt.insert(
        "revision",
        revision.map_or(Value::Null, |revision| Value::String(revision.clone())),
    );
    receipt.insert("inputs", Value::Object(inputs));
    receipt.insert("tool", Value::Object(tool));
    receipt.insert(
        "assumptions",
        Value::Array(vec![
            text("finite instances at the bounds each configuration states; no refinement mapping to the implementation"),
            text("liveness cases hold under the fairness their specifications name"),
        ]),
    );
    receipt.insert("bounds", Value::Object(bounds));
    receipt.insert("completion", text(outcome.completion));
    receipt.insert("violation", Value::Null);
    receipt.insert("detail", reason);
    receipt.insert("selection", Value::Object(selection));
    receipt.insert("executions", Value::Integer(Integer::from(executed.len())));
    receipt.insert("executed", texts(executed));
    receipt.insert("failed", Value::Array(Vec::new()));
    receipt.insert(
        "replay",
        text(&format!("bash scripts/rust-lane.sh tlc {profile}")),
    );
    receipt.insert("ci", Value::Object(ci));
    Value::Object(receipt)
}
