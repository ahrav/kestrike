//! [`derive`] judges an evidence directory and builds, in memory, the report and the receipt that
//! judgment supports; [`committed`] lists the committed files a verdict depends on; and [`judged`] is
//! the word `judge`, which writes both documents into the evidence directory.

use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::declaration::NESTING;
use super::inventory::{
    DECLARATION, Document, INVENTORY, encodable_sources, leased, os, read_document,
    scanned_sources, spelled_sources,
};
use super::judgment::{Judged, judge_held};
use crate::environ::{self, Environ};
use crate::genmc::refusal::{Code, Error, tool_failure};
#[cfg(target_os = "linux")]
use crate::git;
#[cfg(target_os = "linux")]
use crate::hit_gate::write_receipt;
use crate::json;
use crate::json::{Integer, Object, Value};
use crate::ownership::{Opened, PathError, open_regular};
use crate::paths::{pure_os, resolve_spelled_text};
use crate::python::hexdigest;
use crate::text::{Text, newlines};
use crate::verify_receipts::pin_lines;

const EVIDENCE: [&str; 9] = [
    "identity.json",
    "pins.txt",
    "report.json",
    "verus.argv",
    "verus.txt",
    "verus.exit",
    "verus.d",
    "cargo.d",
    "tree.txt",
];
pub(super) const BOUND: [&str; 3] = [
    "scripts/test-inventory.json",
    "scripts/test-registry.json",
    "verification/obligations.json",
];
pub(super) const OUTSIDE: &str = " is not in the subpath of ";
const CI: [&str; 3] = ["GITHUB_RUN_ID", "GITHUB_RUN_ATTEMPT", "GITHUB_JOB"];
const ASSUMPTIONS: [&str; 2] = [
    "the written contracts of the included production cores; callers outside the package are not verified",
    "trusted rows of the inventory: the verifier, the solver and vstd's specifications of the standard operations",
];

#[derive(Clone, Debug, PartialEq)]
pub struct Derived {
    pub report: Value,
    pub receipt: Value,
}

fn text(words: &str) -> Value {
    Value::String(Text::from(words))
}

fn object<const N: usize>(members: [(&str, Value); N]) -> Value {
    let mut object = Object::new();
    for (key, value) in members {
        object.insert(key, value);
    }
    Value::Object(object)
}

/// `pure` is `path` as Python's `Path` spells it: empty and `.` components dropped.
fn pure(path: &Path) -> PathBuf {
    PathBuf::from(OsStr::from_bytes(&pure_os(path.as_os_str().as_bytes())))
}

/// `committed` returns the declaration's path, the inventory's and [`spelled_sources`] of the
/// declaration read from `top`, each as the text that spells it under `top`.
///
/// # Errors
///
/// `committed` returns the refusal of a declaration that cannot be read and the errors of the reader
/// and of [`spelled_sources`].
pub fn committed(top: &Path) -> Result<Vec<Text>, Error> {
    let expected = read_document(&top.join(DECLARATION))?;
    let mut files: Vec<Text> = documents(top)
        .into_iter()
        .map(|(_, spelled)| spelled)
        .collect();
    files.extend(spelled_sources(top, expected.value())?);
    Ok(files)
}

fn listed(top: &Path, sources: Vec<(PathBuf, Text)>) -> Vec<(PathBuf, Text)> {
    let mut files = documents(top);
    files.extend(sources);
    files
}

fn under(evidence: &Path, name: &str) -> PathBuf {
    if evidence == Path::new(".") {
        PathBuf::from(name)
    } else {
        evidence.join(name)
    }
}

fn named(error: PathError) -> Error {
    Error::Os(io::Error::new(error.error().kind(), error))
}

fn documents(top: &Path) -> Vec<(PathBuf, Text)> {
    [DECLARATION, INVENTORY]
        .iter()
        .map(|name| {
            let path = top.join(name);
            let spelled = Text::from_os(path.as_os_str());
            (path, spelled)
        })
        .collect()
}

/// `parts` splits a path's text as `PurePosixPath` does: a root of `//` for exactly two leading
/// slashes and `/` for one or three or more, and the components with empty and `.` ones dropped.
fn parts(path: &Text) -> (&'static str, Vec<Text>) {
    let slashes = path
        .as_bytes()
        .iter()
        .take_while(|&&byte| byte == b'/')
        .count();
    let root = match slashes {
        0 => "",
        2 => "//",
        _ => "/",
    };
    let mut names = Vec::new();
    let mut rest = path.clone();
    while !rest.is_empty() {
        let (name, after) = rest.partition(b'/');
        if !name.is_empty() && name != "." {
            names.push(name);
        }
        rest = after;
    }
    (root, names)
}

/// `relative` returns the `/`-joined components of `path` behind those of `base` where both have one
/// root and the components of `base` lead those of `path`, and `None` otherwise.
fn relative(path: &Text, base: &Text) -> Option<Text> {
    let ((root, names), (base_root, base_names)) = (parts(path), parts(base));
    let rest = names.strip_prefix(base_names.as_slice())?;
    (root == base_root).then(|| Text::join("/", rest))
}

/// `inputs` maps a name to the SHA-256 of a file: each name of [`EVIDENCE`] that opens as a regular
/// file under `evidence`, and each file of [`BOUND`] and of the committed files by its path relative
/// to `top`. The committed files are those of [`committed`] for a credited run. When `credited` is
/// false they are the declaration, the inventory and [`encodable_sources`], or the declaration and the
/// inventory alone where reading the declaration returns `Error::Refusal`. For the files of [`BOUND`]
/// and the committed files, `inputs` requires a successful read and a spelled path under `top`; when
/// `credited` is false it also requires the path to resolve under the resolved `top`.
///
/// # Errors
///
/// `inputs` propagates evidence-file open and read errors and a failed resolution of `top`. When
/// `credited` is true it also propagates read errors of the files of [`BOUND`] and the committed
/// files, the errors of [`read_document`] and [`scanned_sources`], and returns [`Error::Value`] for a
/// spelled path outside `top`. When `credited` is false it returns the [`Error::Runtime`] of [`os`] for
/// a committed path's resolution.
fn inputs(top: &Path, evidence: &Path, credited: bool) -> Result<Object, Error> {
    let mut digests = Object::new();
    for name in EVIDENCE {
        let path = under(evidence, name);
        let opened = match open_regular(&path) {
            Err(error) if error.error().raw_os_error() == Some(libc::EWOULDBLOCK) => leased(&path),
            other => other,
        };
        if let Opened::File(mut file) = opened.map_err(named)? {
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes)
                .map_err(|error| named(PathError::new(&path, error)))?;
            digests.insert(name, text(&hexdigest(&bytes)));
        }
    }
    let files = match read_document(&top.join(DECLARATION)) {
        Ok(expected) if credited => listed(top, scanned_sources(top, expected.value())?),
        Ok(expected) => listed(top, encodable_sources(top, expected.value())?),
        Err(Error::Refusal(_)) if !credited => documents(top),
        Err(error) => return Err(error),
    };
    let top_text = Text::from_os(top.as_os_str());
    let root = resolve_spelled_text(&top_text).map_err(os)?;
    let bound = BOUND.iter().map(|name| {
        let path = top.join(name);
        let spelled = Text::from_os(path.as_os_str());
        (path, spelled)
    });
    for (path, spelled) in bound.chain(files) {
        let Some(name) = relative(&spelled, &top_text) else {
            if credited {
                return Err(Error::Value(format!(
                    "{}{OUTSIDE}{} OR one path is relative and the other is absolute.",
                    spelled.repr(),
                    top_text.repr()
                )));
            }
            continue;
        };
        if !credited {
            match resolve_spelled_text(&spelled).map_err(os) {
                Ok(resolved) if relative(&resolved, &root).is_some() => {}
                Err(error @ Error::Runtime(_)) => return Err(error),
                _ => continue,
            }
        }
        match fs::read(&path) {
            Ok(bytes) => digests.insert(name, text(&hexdigest(&bytes))),
            Err(error) if credited => return Err(named(PathError::new(&path, error))),
            Err(_) => {}
        }
    }
    Ok(digests)
}

/// `provenance` decodes `pins.txt` with each ill-formed sequence as U+FFFD, trims the whole text and
/// returns its lines. It returns an empty vector when `File::open` reports `ENOENT`, `ENOTDIR`,
/// `EBADF` or `ELOOP`.
fn provenance(path: &Path) -> Result<Vec<Value>, Error> {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(error)
            if matches!(
                error.raw_os_error(),
                Some(libc::ENOENT | libc::ENOTDIR | libc::EBADF | libc::ELOOP)
            ) =>
        {
            return Ok(Vec::new());
        }
        Err(error) => return Err(named(PathError::new(path, error))),
    };
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .map_err(|error| named(PathError::new(path, error)))?;
    let decoded = newlines(String::from_utf8_lossy(&bytes).into_owned());
    let over = |bound| tool_failure(format!("pins.txt holds {bound}"));
    let lines = pin_lines(&decoded, true, over)?;
    Ok(lines.into_iter().map(Value::String).collect())
}

struct Outcome {
    code: u8,
    reason: Option<String>,
    completion: &'static str,
    judged: Option<Judged>,
}

fn refused(code: u8, reason: String, completion: &'static str) -> Outcome {
    Outcome {
        code,
        reason: Some(reason),
        completion,
        judged: None,
    }
}

/// `outcome` turns the judgment's result into the report's outcome: a refusal by its code, reason
/// and completion; an operating-system error or a missing key as a tool failure `unreadable evidence:
/// <words>`; and, as a tool failure `malformed evidence: <words>`, an `Error::Runtime` whose words are
/// the nesting refusal of the declaration, the inventory or `identity.json` past [`NESTING`] levels, or
/// [`json::DEPTH_REASON`] followed by ` at byte ` and zero or more ASCII digits.
///
/// # Errors
///
/// `outcome` returns every other error of the judgment.
fn outcome(top: &Path, evidence: &Path, judged: Result<Judged, Error>) -> Result<Outcome, Error> {
    let documents = [
        top.join(DECLARATION),
        top.join(INVENTORY),
        under(evidence, "identity.json"),
    ];
    let nested = |words: &str| {
        documents.iter().any(|path| {
            let path = Text::from_os(path.as_os_str());
            words == format!("{path} nests deeper than {NESTING} levels")
        })
    };
    let deep = |words: &str| {
        words
            .strip_prefix(json::DEPTH_REASON)
            .and_then(|rest| rest.strip_prefix(" at byte "))
            .is_some_and(|digits| digits.bytes().all(|byte| byte.is_ascii_digit()))
    };
    Ok(match judged {
        Ok(judged) => Outcome {
            code: 0,
            reason: None,
            completion: "completed",
            judged: Some(judged),
        },
        Err(Error::Refusal(refusal)) => refused(
            refusal.code().exit(),
            refusal.reason().to_owned(),
            refusal.completion(),
        ),
        Err(error @ (Error::Os(_) | Error::Key(_))) => refused(
            Code::ToolFailure.exit(),
            format!("unreadable evidence: {error}"),
            "tool failure",
        ),
        Err(Error::Runtime(words)) if nested(&words) || deep(&words) => refused(
            Code::ToolFailure.exit(),
            format!("malformed evidence: {words}"),
            "tool failure",
        ),
        Err(error) => return Err(error),
    })
}

fn verdict(code: u8) -> &'static str {
    match code {
        0 => "credited",
        1 => "verification failure",
        2 => "tool failure",
        _ => "incomplete",
    }
}

/// `derive` reads the declaration under `top` and `identity.json` under `evidence`, judges the evidence
/// by [`judge`] and returns the report and the receipt of that judgment, with `revision` the receipt's
/// revision and `environ` the source of its `ci` member. `derive` uses `pure(evidence)` as the evidence
/// directory.
///
/// # Errors
///
/// `derive` returns the errors [`outcome`] passes on and those of the receipt's [`inputs`] and
/// [`provenance`].
pub fn derive(
    top: &Path,
    evidence: &Path,
    revision: Value,
    environ: &Environ,
) -> Result<Derived, Error> {
    derived(top, evidence, revision, environ).map(|(derived, _)| derived)
}

fn derived(
    top: &Path,
    evidence: &Path,
    revision: Value,
    environ: &Environ,
) -> Result<(Derived, Outcome), Error> {
    let evidence = pure(evidence);
    let (declaration, judged) = match read_document(&top.join(DECLARATION)) {
        Ok(declaration) => {
            let judged = read_document(&under(&evidence, "identity.json")).and_then(|record| {
                let held = declaration.held().into_iter().collect();
                judge_held(top, &evidence, declaration.value(), record.value(), held)
            });
            (Some(declaration), judged)
        }
        Err(error) => (None, Err(error)),
    };
    let mut outcome = outcome(top, &evidence, judged)?;
    let provenance = match provenance(&under(&evidence, "pins.txt")) {
        Err(Error::Refusal(over)) => {
            if outcome.code == 0 {
                let reason = over.reason().to_owned();
                outcome = refused(over.code().exit(), reason, over.completion());
            }
            Vec::new()
        }
        read => read?,
    };
    let credited = outcome.code == 0;
    let reason = outcome.reason.as_deref().map_or(Value::Null, text);
    let items = outcome.judged.as_ref().map_or(&[][..], Judged::items);
    let executed = Value::Array(items.iter().cloned().map(Value::String).collect());
    let verified = outcome
        .judged
        .as_ref()
        .map(|judged| Value::Integer(judged.verified().clone()));
    let results = match &verified {
        Some(verified) => object([("verified", verified.clone()), ("items", executed.clone())]),
        None => Value::Object(Object::new()),
    };
    let report = object([
        (
            "code",
            Value::Integer(Integer::from(u64::from(outcome.code))),
        ),
        ("verdict", text(verdict(outcome.code))),
        ("credited", Value::Bool(credited)),
        ("reason", reason.clone()),
        ("results", results),
    ]);
    let inputs = inputs(top, &evidence, credited)?;
    let command = match declaration.as_ref().map(Document::value) {
        Some(Value::Object(members)) => members.get("command").cloned().unwrap_or(Value::Null),
        _ => Value::Null,
    };
    let ci = CI.map(|key| {
        let value = environ::get(environ, key)
            .map_or(Value::Null, |value| Value::String(Text::from_os(value)));
        (key, value)
    });
    let receipt = object([
        ("job", text("verus")),
        ("module", Value::Null),
        ("lane", text("verus")),
        ("revision", revision),
        ("inputs", Value::Object(inputs)),
        (
            "tool",
            object([
                ("name", text("verus")),
                ("provenance", Value::Array(provenance)),
            ]),
        ),
        (
            "assumptions",
            Value::Array(ASSUMPTIONS.iter().map(|words| text(words)).collect()),
        ),
        (
            "bounds",
            object([
                ("command", command),
                ("verified", verified.unwrap_or(Value::Null)),
            ]),
        ),
        ("completion", text(outcome.completion)),
        ("violation", Value::Null),
        ("detail", reason.clone()),
        (
            "selection",
            object([("credited", Value::Bool(credited)), ("reason", reason)]),
        ),
        ("executions", Value::Integer(Integer::from(items.len()))),
        ("executed", executed),
        ("failed", Value::Array(Vec::new())),
        ("replay", text("bash scripts/rust-lane.sh verus")),
        ("ci", object(ci)),
    ]);
    Ok((Derived { report, receipt }, outcome))
}

/// `revision_of` returns the object id from `git -C <top> rev-parse --verify --quiet HEAD^{commit}`, or
/// null if Git exits unsuccessfully or its standard output, trimmed with Python's `str.strip` semantics,
/// fails `git::is_object_id`.
///
/// # Errors
///
/// `revision_of` returns a tool failure where SIGCHLD is ignored or Git does not start, and
/// [`Error::Value`] naming the stream where Git's standard output or standard error is not UTF-8,
/// whatever Git's exit.
#[cfg(target_os = "linux")]
fn revision_of(top: &Path, environ: &Environ) -> Result<Value, Error> {
    crate::process::refuse_ignored_sigchld().map_err(tool_failure)?;
    let args = [
        OsStr::new("-C"),
        top.as_os_str(),
        OsStr::new("rev-parse"),
        OsStr::new("--verify"),
        OsStr::new("--quiet"),
        OsStr::new("HEAD^{commit}"),
    ];
    let environ = crate::kani::top::bounded(top, environ).map_err(tool_failure)?;
    let ran = git::output(&environ, &args).map_err(|error| tool_failure(error.to_string()))?;
    let decoded = |stream: &str, bytes: &[u8]| {
        std::str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|error| {
                Error::Value(format!("Git's {stream} does not decode as UTF-8: {error}"))
            })
    };
    let printed = decoded("standard output", &ran.stdout)?;
    decoded("standard error", &ran.stderr)?;
    let revision = crate::text::strip_str(&printed);
    Ok(if ran.status.success() && git::is_object_id(revision) {
        text(revision)
    } else {
        Value::Null
    })
}

#[cfg(target_os = "linux")]
fn write(path: &Path, text: &str) -> Result<(), Error> {
    write_receipt(path, text).map_err(|refusal| tool_failure(refusal.to_string()))
}

/// `judged` derives the report and the receipt, using `revision` when it is given and not empty and
/// [`revision_of`] otherwise, writes `report.json`, reads it back and puts the digest of the bytes read
/// into `inputs["report.json"]` where the receipt and its `inputs` are objects, writes `receipt.json`,
/// and returns the report's code, the report as one line and its reason.
///
/// # Errors
///
/// `judged` returns the errors of [`revision_of`] and [`derive`], a tool failure for a document the
/// writer refuses, and [`Error::Os`] where the written `report.json` does not open or read.
#[cfg(target_os = "linux")]
pub fn judged(
    top: &Path,
    evidence: &Path,
    revision: Option<&OsStr>,
    environ: &Environ,
) -> Result<(u8, String, Option<String>), Error> {
    let revision = match revision.filter(|revision| !revision.is_empty()) {
        Some(revision) => Value::String(Text::from_os(revision)),
        None => revision_of(top, environ)?,
    };
    let (
        Derived {
            report,
            mut receipt,
        },
        outcome,
    ) = derived(top, evidence, revision, environ)?;
    let evidence = pure(evidence);
    let mut written = json::indented_by_nonfinite(&report, 2);
    written.push('\n');
    let report_path = under(&evidence, "report.json");
    write(&report_path, &written)?;
    let mut saved = Vec::new();
    File::open(&report_path)
        .and_then(|mut file| file.read_to_end(&mut saved))
        .map_err(|error| named(PathError::new(&report_path, error)))?;
    if let Value::Object(receipt) = &mut receipt
        && let Some(Value::Object(inputs)) = receipt.get_mut("inputs")
    {
        inputs.insert("report.json", text(&hexdigest(&saved)));
    }
    let mut kept = json::indented_by_nonfinite(&receipt, 2);
    kept.push('\n');
    write(&under(&evidence, "receipt.json"), &kept)?;
    let mut line = json::line_sorted(&report);
    line.push('\n');
    Ok((outcome.code, line, outcome.reason))
}

#[cfg(test)]
#[path = "receipt_tests.rs"]
mod tests;
