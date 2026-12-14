//! The receipt verifier runs as a child under a time limit, and its report counts only if the
//! receipt and both pinned files contain the same bytes after the child as before it.
//!
//! The child is the tool `verify-receipts` of a tools image. [`LaneAdapter::lane`] trusts the
//! evidence directory, the image, the two pinned files, the child's directory `top` and the
//! variables `environ` its caller names, and acts on them with the caller's authority.
//! `judge_sha256` is [`lane_judge`], which covers the build's digests of [`LANE_JUDGES`] alone.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Output;
use std::time::Duration;

use crate::environ::{self, Environ};
use crate::hit_gate::{Form, Refusal, parse, plain_tree, read_file};
use crate::json::{self, Value};
use crate::judges;
use crate::measurement_frame::child::{Ended, output_within};
use crate::paths;
use crate::python::{hexdigest, returncode, str_of};
use crate::text::{Text, strip_str, text};
use crate::tools::verify_receipts;

/// The link that names the image this process runs, also where a build replaced the file at the
/// image's path. The digests of [`lane_judge`] are the build's of this image.
pub const IMAGE: &str = "/proc/self/exe";

/// The judges a lane's `judge_sha256` covers, in ascending order of their names' bytes: the
/// module of the walk that reads a crate's sources, and the verifier's module.
pub const LANE_JUDGES: [&str; 2] = ["control_text", "verify_receipts"];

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

/// `lane_judge` returns the SHA-256 of one line for each judge of [`LANE_JUDGES`], in that order:
/// the digest [`judges::digest`] gives the judge, two spaces, the judge's name and a line feed.
///
/// # Errors
///
/// `lane_judge` returns a [`Refusal::fault`] for a name of [`LANE_JUDGES`] outside
/// [`judges::NAMES`].
pub fn lane_judge() -> Result<Text, Refusal> {
    let mut lines = String::new();
    for judge in LANE_JUDGES {
        let digest = judges::digest(judge)
            .ok_or_else(|| Refusal::fault(text!("no judge is named ", judge)))?;
        lines.push_str(&format!("{digest}  {judge}\n"));
    }
    Ok(Text::from(hexdigest(lines.as_bytes())))
}

/// [`LaneAdapter::lane`] refuses a relative `image`, `catalog` or `quint`: the child runs in `top`,
/// where a relative `image` names another file than in the caller's working directory, from which
/// the lane reads `catalog` and `quint`. The pins bind the child's judgment only where `catalog`
/// and `quint` are the obligation catalog and the [`QUINT`] manifest of the checkout at `top`,
/// which are the files the verifier reads.
#[derive(Clone)]
pub struct LaneAdapter {
    /// The tools image the child runs, given `top`, the tool's name and the words of `credit`.
    /// `judge_sha256` names the child's judge only where the image is built from the sources whose
    /// digests this process holds, as [`IMAGE`] is.
    pub image: PathBuf,
    /// The obligation catalog, whose digest is the first of `pinned`.
    pub catalog: PathBuf,
    /// The Quint manifest, whose digest is the second of `pinned`.
    pub quint: PathBuf,
    /// The checkout's top level: the child's first argument and its working directory.
    pub top: PathBuf,
    /// The time the child may take, written in whole seconds in the refusal at the limit.
    pub limit: Duration,
    /// The digests [`lane_pins`] must return for `catalog` and `quint`.
    pub pinned: [Text; 2],
    /// The caller's variables; the child gets them without `GITHUB_STEP_SUMMARY`.
    pub environ: Environ,
}

/// `Debug` writes the count of `environ`'s variables in place of their values, which can hold
/// credentials.
impl fmt::Debug for LaneAdapter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LaneAdapter")
            .field("image", &self.image)
            .field("catalog", &self.catalog)
            .field("quint", &self.quint)
            .field("top", &self.top)
            .field("limit", &self.limit)
            .field("pinned", &self.pinned)
            .field("environ", &format_args!("{} variables", self.environ.len()))
            .finish()
    }
}

impl LaneAdapter {
    /// `lane` credits the evidence directory `evidence` for `job`, `module` and `revision` through one
    /// run of the verifier, and returns the child's report with `receipt_sha256` set to the SHA-256
    /// of the receipt's first read and `judge_sha256` to [`lane_judge`]. `Ok` holds the report with
    /// those digest fields set, regardless of the child's exit status or the type of `obligations`;
    /// [`crate::acceptance::lane_verdict`] judges its records.
    ///
    /// The steps run in this order: the check that `image`, `catalog` and `quint` are absolute; the
    /// pins of `catalog` and `quint` against `pinned`; [`plain_tree`] on the evidence; the read and
    /// parse of `receipt.json` in the resolved directory and the check of its `inputs`; the judge's
    /// digest; the child, the image's tool `verify-receipts` with the words of `credit`, given
    /// `--module` only for a nonempty `module`; the second reads, receipt first, then the pins, each
    /// against its first read; and the report on the first line of the child's standard output. The
    /// caller keeps every other writer out of the evidence tree from the call to its return, and
    /// bounds the tree's bytes and the time a listing takes. The caller also keeps the catalog and
    /// the manifest unchanged from the call to its return, as the second reads compare their bytes
    /// at two instants alone, and names in `image` an image built from the sources whose digests
    /// this process holds: the lane reads no byte of the image.
    ///
    /// `limit` counts on [`std::time::Instant`] from the return of the spawn over the end of both
    /// output streams and the child's exit, so a descendant that holds a stream holds the call to the
    /// limit; the call has no deadline where adding `limit` to the first reading overflows `Instant`.
    /// At the deadline, or after a pipe fault, `lane` attempts SIGKILL to the child's PID alone if it
    /// has yet to observe the child's exit, including when the status check returns an error other
    /// than `ECHILD`, and waits for
    /// the child without a timeout. The caller therefore keeps SIGCHLD at its default disposition, or
    /// at a handler without `SA_NOCLDWAIT`, and is the child's one waiter from its spawn until `lane`
    /// returns.
    ///
    /// # Errors
    ///
    /// `lane` returns the first refusal or fault of these steps. [`plain_tree`], [`read_file`] and
    /// [`parse`] give theirs as they word them. [`Refusal::refused`] holds for pins that differ from
    /// `pinned`, an `inputs` object that names an absolute path or a `..` component, a child that
    /// outlasts `limit`, a second read that differs from the first, and a report that is not an object
    /// or lacks `obligations`. [`Refusal::fault`] holds, ahead of the pins, for a relative `image`,
    /// `catalog` or `quint`; and for an evidence text, a job, a module or a revision that holds a
    /// surrogate outside U+DC80 to U+DCFF, an evidence path that fails to resolve, a child startup
    /// failure (SIGCHLD ignored, carrying `SA_NOCLDWAIT` or of a disposition that cannot be read, a
    /// variable name with `=` behind its first byte, an image that does not start), a child execution
    /// fault, and a report nested deeper than [`json::MAX_DEPTH`] levels.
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
            ("image", &self.image),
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
        let judge = lane_judge()?;
        let output = self.run_verifier(job, module, revision, root, &receipt)?;
        if read_file(&receipt, Form::Path, &Text::from("lane receipt"), None)? != data
            || lane_pins(&self.catalog, &self.quint)? != self.pinned
        {
            return Err(Refusal::refused(text!(
                "the lane receipt of ",
                named,
                " or the committed catalog changed while it was judged"
            )));
        }
        report(&output, &data, judge)
    }

    fn run_verifier(
        &self,
        job: &Text,
        module: Option<&Text>,
        revision: &Text,
        root: PathBuf,
        receipt: &Path,
    ) -> Result<Output, Refusal> {
        let mut args: Vec<OsString> = vec![
            self.top.clone().into_os_string(),
            verify_receipts::NAME.into(),
            "credit".into(),
            "--job".into(),
            argument("job", job)?,
            "--evidence".into(),
            root.into_os_string(),
            "--revision".into(),
            argument("revision", revision)?,
            "--receipt".into(),
            receipt.as_os_str().to_owned(),
            "--read-only".into(),
        ];
        if let Some(module) = module.filter(|module| !module.is_empty()) {
            args.push("--module".into());
            args.push(argument("module", module)?);
        }
        let mut environ = self.environ.clone();
        environ::remove(&mut environ, "GITHUB_STEP_SUMMARY");
        let ended = output_within(
            self.image.as_os_str(),
            &args,
            &self.top,
            &environ,
            None,
            self.limit,
        )?;
        match ended {
            Ended::Exited(output) => Ok(output),
            Ended::Passed(_) => Err(Refusal::refused(text!(
                "verify-receipts credit ran past ",
                self.limit.as_secs().to_string(),
                " s"
            ))),
            Ended::Unstarted(error) => Err(Refusal::fault(text!(
                "`",
                self.image,
                "` is not started: ",
                error.to_string()
            ))),
        }
    }
}

fn report(output: &Output, data: &[u8], judge: Text) -> Result<Value, Refusal> {
    let first = output.stdout.split(|&byte| byte == b'\n').next();
    let line = String::from_utf8_lossy(first.unwrap_or_default());
    let crash = match json::parse(&line) {
        Err(error) if error.reason() == json::DEPTH_REASON => {
            return Err(Refusal::fault(text!(
                "the report of verify-receipts credit nests deeper than ",
                json::MAX_DEPTH,
                " levels"
            )));
        }
        Ok(Value::Object(mut report)) if report.get("obligations").is_some() => {
            report.insert("receipt_sha256", Value::String(hexdigest(data).into()));
            report.insert("judge_sha256", Value::String(judge));
            return Ok(Value::Object(report));
        }
        Ok(Value::Object(report)) => report
            .get("crash")
            .map_or_else(|| Text::from("None"), str_of),
        _ if line.is_empty() => Text::from("no report"),
        _ => Text::from(line.into_owned()),
    };
    let stderr = String::from_utf8_lossy(&output.stderr);
    let last = strip_str(&stderr).rsplit('\n').next().unwrap_or_default();
    Err(Refusal::refused(text!(
        "verify-receipts credited nothing (exit ",
        returncode(output.status),
        "): ",
        crash,
        "; ",
        last
    )))
}

fn outside(name: &Text) -> bool {
    paths::plain(Path::new(OsStr::from_bytes(name.as_bytes()))).is_err()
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
