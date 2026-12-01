//! The receipt verifier runs as a child under a time limit, and its report counts only if the
//! receipt, both pinned files and the verifier contain the same bytes after the child as before it.
//!
//! [`LaneAdapter::lane`] trusts the evidence directory, the verifier and the two pinned files its
//! caller names, and acts on them with the caller's authority.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Output;
use std::time::Duration;

use crate::environ::{self, Environ};
use crate::hit_gate::{Form, Refusal, parse, plain_tree, read_file};
use crate::json::{self, Value};
use crate::measurement_frame::child::{Ended, output_within};
use crate::paths;
use crate::python::{hexdigest, returncode, str_of};
use crate::text::{Text, text};

/// The Quint manifest's path under the checkout's top level.
pub const QUINT: &str = "verification/quint/expected.json";

/// The time a lane's verifier child may take.
pub const LANE_TIMEOUT: Duration = Duration::from_secs(900);

/// `lane_pins` returns the SHA-256 of the bytes of `catalog` and of `quint`, in that order, each read
/// with [`read_file`] using [`Form::Path`].
///
/// # Errors
///
/// `lane_pins` propagates the first [`read_file`] refusal, labeled `committed catalog` for `catalog`
/// or `Quint manifest` for `quint`.
pub fn lane_pins(catalog: &Path, quint: &Path) -> Result<[Text; 2], Refusal> {
    let pin = |path: &Path, what: &str| {
        read_file(path, Form::Path, &Text::from(what), None)
            .map(|data| Text::from(hexdigest(&data)))
    };
    Ok([
        pin(catalog, "committed catalog")?,
        pin(quint, "Quint manifest")?,
    ])
}

/// Use absolute paths for `verifier`, `catalog` and `quint`: the adapter reads these paths from the
/// caller's working directory, while the child runs in `top`.
#[derive(Clone)]
pub struct LaneAdapter {
    /// The program that runs the verifier, given the verifier's path as its first argument, found as
    /// [`std::process::Command`] finds a program in `top` and under the variables in `environ`.
    pub interpreter: PathBuf,
    /// The verifier the child runs; `judge_sha256` is the digest of its bytes.
    pub verifier: PathBuf,
    /// The obligation catalog, whose digest is the first of `pinned`.
    pub catalog: PathBuf,
    /// The Quint manifest, whose digest is the second of `pinned`.
    pub quint: PathBuf,
    /// The child's working directory.
    pub top: PathBuf,
    /// The time the child may take, written in whole seconds in the refusal at the limit.
    pub limit: Duration,
    /// The digests [`lane_pins`] must return for `catalog` and `quint`.
    pub pinned: [Text; 2],
    /// The caller's variables; the child gets them without `GITHUB_STEP_SUMMARY`.
    pub environ: Environ,
}

impl LaneAdapter {
    /// `lane` credits the evidence directory `evidence` for `job`, `module` and `revision` through one
    /// run of the verifier, and returns the child's report with `receipt_sha256` and `judge_sha256` set
    /// to the SHA-256 of the receipt's and the verifier's first reads.
    ///
    /// The steps run in this order: the check that `verifier`, `catalog` and `quint` are absolute; the
    /// pins of `catalog` and `quint` against `pinned`; [`plain_tree`] on the evidence; the read and
    /// parse of `receipt.json` in the resolved directory and the check of its `inputs`; the read of the
    /// verifier; the child, given `--module` only for a nonempty `module`; the second reads, receipt
    /// first, then the pins, then the verifier, each against its first read; and the report on the
    /// first line of the child's standard output. The caller keeps every other writer out of the
    /// evidence tree from the call to its return, and bounds the tree's bytes and the time a listing
    /// takes.
    ///
    /// # Errors
    ///
    /// `lane` returns the first refusal or fault of these steps. [`plain_tree`], [`read_file`] and
    /// [`parse`] give theirs as they word them. [`Refusal::refused`] holds for pins that differ from
    /// `pinned`, an `inputs` object that names an absolute path or a `..` component, a child that
    /// outlasts `limit`, a second read that differs from the first, and a report that is not an object
    /// or lacks `obligations`. [`Refusal::fault`] holds, ahead of the pins, for a relative `verifier`,
    /// `catalog` or `quint`; and for an evidence text, a job, a module or a revision that holds a
    /// surrogate outside U+DC80 to U+DCFF, an evidence path that fails to resolve, a child startup
    /// failure (including the refusal to start under an ignored `SIGCHLD`), a child execution fault,
    /// and a report nested deeper than [`json::MAX_DEPTH`] levels.
    pub fn lane(
        &self,
        job: &Text,
        module: Option<&Text>,
        evidence: &Text,
        revision: &Text,
    ) -> Result<Value, Refusal> {
        self.credited(job, module, evidence, revision, &paths::resolve)
    }

    /// `credited` is [`LaneAdapter::lane`] with `resolve` in place of [`paths::resolve`].
    fn credited(
        &self,
        job: &Text,
        module: Option<&Text>,
        evidence: &Text,
        revision: &Text,
        resolve: &dyn Fn(&Path) -> io::Result<PathBuf>,
    ) -> Result<Value, Refusal> {
        for (member, path) in [
            ("verifier", &self.verifier),
            ("catalog", &self.catalog),
            ("quint", &self.quint),
        ] {
            if path.is_relative() {
                return Err(Refusal::fault(text!(
                    "the lane adapter's ",
                    member,
                    " ",
                    Text::from_os(path.as_os_str()).repr(),
                    " is a relative path"
                )));
            }
        }
        if lane_pins(&self.catalog, &self.quint)? != self.pinned {
            return Err(Refusal::refused(text!(
                "the lane judge credits against the committed catalog and Quint manifest, not the ",
                "ones this run names"
            )));
        }
        let named = evidence.repr();
        let path = PathBuf::from(evidence.to_os().ok_or_else(|| {
            Refusal::fault(text!(
                "lane evidence ",
                named,
                " holds a surrogate that no file name encodes"
            ))
        })?);
        plain_tree(&path, &text!("lane evidence ", named))?;
        let root = resolve(&path).map_err(|error| {
            Refusal::fault(text!(
                "lane evidence ",
                named,
                " cannot be resolved: ",
                error.to_string()
            ))
        })?;
        let receipt = root.join("receipt.json");
        let of = text!("lane receipt of ", named);
        let data = read_file(&receipt, Form::Path, &of, None)?;
        if let Value::Object(document) = parse(&data, &of)?
            && let Some(Value::Object(inputs)) = document.get("inputs")
            && inputs.iter().any(|(name, _)| outside(name))
        {
            return Err(Refusal::refused(text!(
                "the lane receipt of ",
                named,
                " names an input outside the repository and its evidence"
            )));
        }
        let judge = Text::from("lane judge");
        let judge_data = read_file(&self.verifier, Form::Path, &judge, None)?;
        let mut args: Vec<OsString> = vec![
            self.verifier.clone().into_os_string(),
            "credit".into(),
            "--job".into(),
            argument("job", job)?,
            "--evidence".into(),
            root.clone().into_os_string(),
            "--revision".into(),
            argument("revision", revision)?,
            "--receipt".into(),
            receipt.clone().into_os_string(),
            "--read-only".into(),
        ];
        if let Some(module) = module.filter(|module| !module.is_empty()) {
            args.push("--module".into());
            args.push(argument("module", module)?);
        }
        let mut environ = self.environ.clone();
        environ::remove(&mut environ, "GITHUB_STEP_SUMMARY");
        let ended = output_within(
            self.interpreter.as_os_str(),
            &args,
            &self.top,
            &environ,
            None,
            self.limit,
        )?;
        let output = match ended {
            Ended::Exited(output) => output,
            Ended::Passed(_) => {
                return Err(Refusal::refused(text!(
                    "verify-receipts credit ran past ",
                    self.limit.as_secs().to_string(),
                    " s"
                )));
            }
            Ended::Unstarted(error) => {
                return Err(Refusal::fault(text!(
                    "`",
                    self.interpreter,
                    "` is not started: ",
                    error.to_string()
                )));
            }
        };
        if read_file(&receipt, Form::Path, &Text::from("lane receipt"), None)? != data
            || lane_pins(&self.catalog, &self.quint)? != self.pinned
            || read_file(&self.verifier, Form::Path, &judge, None)? != judge_data
        {
            return Err(Refusal::refused(text!(
                "the lane receipt of ",
                named,
                ", the committed catalog or the lane judge changed while it was judged"
            )));
        }
        report(&output, &data, &judge_data)
    }
}

fn report(output: &Output, data: &[u8], judge_data: &[u8]) -> Result<Value, Refusal> {
    let first = output.stdout.split(|&byte| byte == b'\n').next();
    let line = String::from_utf8_lossy(first.unwrap_or_default()).into_owned();
    let report = match json::parse(&line) {
        Ok(report) => Some(report),
        Err(error) if error.reason() == json::DEPTH_REASON => {
            return Err(Refusal::fault(text!(
                "the report of verify-receipts credit nests deeper than ",
                json::MAX_DEPTH,
                " levels"
            )));
        }
        Err(_) => None,
    };
    let crash = match report {
        Some(Value::Object(mut report)) if report.get("obligations").is_some() => {
            report.insert("receipt_sha256", Value::String(hexdigest(data).into()));
            report.insert("judge_sha256", Value::String(hexdigest(judge_data).into()));
            return Ok(Value::Object(report));
        }
        Some(Value::Object(report)) => report
            .get("crash")
            .map_or_else(|| Text::from("None"), str_of),
        _ if line.is_empty() => Text::from("no report"),
        _ => Text::from(line),
    };
    let stderr = Text::from(String::from_utf8_lossy(&output.stderr).into_owned());
    Err(Refusal::refused(text!(
        "verify-receipts credited nothing (exit ",
        returncode(output.status),
        "): ",
        crash,
        "; ",
        stderr.strip().rpartition(b'\n').1
    )))
}

fn outside(name: &Text) -> bool {
    let bytes = name.as_bytes();
    bytes.starts_with(b"/") || bytes.split(|&byte| byte == b'/').any(|part| part == b"..")
}

/// `argument` returns a [`Refusal::fault`] naming `what` where `value` holds a surrogate outside
/// U+DC80 to U+DCFF.
fn argument(what: &str, value: &Text) -> Result<OsString, Refusal> {
    value.to_os().ok_or_else(|| {
        Refusal::fault(text!(
            "the lane's ",
            what,
            " ",
            value.repr(),
            " holds a surrogate that no argument encodes"
        ))
    })
}

#[cfg(test)]
#[path = "lane_tests.rs"]
mod tests;
