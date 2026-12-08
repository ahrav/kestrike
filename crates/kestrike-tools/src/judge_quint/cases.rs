//! The Quint judge's first checks of one case set, a single run's or one shard's. [`run_checks`]
//! checks the identity record against the registry, the lane's recorded command against the
//! record's Quint path, the registry's workers, the output directory and, for a shard, its cases,
//! and the lane's recorded exit for completion. It returns [`RunPaths`] for the per-case result
//! checks that determine case credit.
//!
//! A refusal carries [`Code::ToolFailure`] (exit status 2) for the identity, the lane files, a
//! shard's record and the command, [`Code::Incomplete`] (3) for an interrupted run and
//! [`Code::Mismatch`] (1) for a case the runner refused. The checks run in a fixed order and end at
//! the first refusal or error, so an interrupted run with another command is a tool failure.
//!
//! `run_checks` reads each lane file it reaches once through [`read_below`] or [`read_json`], and
//! [`Reads`] holds the SHA-256 of the bytes it checked. It records the digest of `quint.argv` and of
//! `quint.exit` once the file's bytes decode as UTF-8, and the digest of `results.json` once
//! [`read_json`] returns its object, so a `quint.exit` whose text is no integer has an entry and a
//! file that fails its read, UTF-8 decoding, or JSON parsing has none. `run_checks` acts with its
//! caller's authority and trusts the evidence directory its caller names and each directory above
//! it.

use std::collections::BTreeMap;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use super::installation::check_identity;
use super::readers::{joined, read_below, read_json, resolved};
use super::run::{Run, RunKind, named_run, producer_path, run_record};
use crate::genmc::refusal::{Code, Error, INTERRUPTED, Refusal, member, text, tool_failure};
use crate::json::{Integer, Object, Value};
use crate::ownership::{PathError, is_dir, is_file, is_link};
use crate::paths::{name, parts_os};
use crate::python::{ascii_digits, equal, int, repr, str_of, truthy};
use crate::text::{Text, newlines, strip_str};

/// The registry's path below the checkout's top, as a shard's refusal names it.
const REGISTRY: &str = "verification/quint/expected.json";

const NULL: &Value = &Value::Null;

/// The lane files one judgment read below its evidence directory, each with the SHA-256 of the
/// bytes of that one read as 64 lowercase hexadecimal digits. A `Reads` belongs to one evidence
/// directory: its paths are relative to that directory. A file whose read failed has no entry, and
/// a path recorded again holds the later read's digest.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reads(BTreeMap<PathBuf, String>);

impl Reads {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record(&mut self, below: &Path, digest: &str) {
        self.0.insert(below.to_path_buf(), digest.to_owned());
    }

    pub fn digest(&self, below: &Path) -> Option<&str> {
        self.0.get(below).map(String::as_str)
    }
}

/// What [`run_checks`] returns for a case set that passes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunPaths {
    directory: PathBuf,
    output: Text,
    quint: Text,
}

impl RunPaths {
    /// The evidence's `quint` directory with its links resolved, which holds each case's files.
    pub fn directory(&self) -> &Path {
        &self.directory
    }

    /// The output directory the runner's command names: [`RunPaths::directory`] for a single run,
    /// and for a shard the path its producer recorded, which may be absent on the judging host.
    pub fn output(&self) -> &Text {
        &self.output
    }

    /// The Quint path each case's command holds: the record's path with its links resolved for a
    /// single run, and for a shard the executable its producer recorded.
    pub fn quint(&self) -> &Text {
        &self.quint
    }
}

fn unrecorded(words: &dyn fmt::Display) -> Error {
    tool_failure(format!(
        "the lane recorded no runner command or exit: {words}"
    ))
}

/// `unreserved` holds for a failed reservation of a read's buffer, which carries no system error
/// code and which [`run_checks`] returns as it stands.
fn unreserved(error: &Error) -> bool {
    matches!(error, Error::Os(error)
        if error.kind() == io::ErrorKind::OutOfMemory && error.raw_os_error().is_none())
}

fn status(error: PathError) -> Error {
    Error::Os(error.into_error())
}

fn subscript<'v>(object: &'v Object, key: &str) -> Result<&'v Value, Error> {
    object
        .get(key)
        .ok_or_else(|| Error::Key(Text::from(key).repr()))
}

/// `lane_text` returns the lane file `name` below `evidence` as strict UTF-8 text with each CR LF
/// and CR read as LF, and records the read's digest in `reads` once the bytes decode.
fn lane_text(evidence: &Path, name: &str, reads: &mut Reads) -> Result<String, Error> {
    let below = Path::new(name);
    let read = read_below(evidence, below).map_err(|error| {
        if unreserved(&error) {
            error
        } else {
            unrecorded(&error)
        }
    })?;
    let text = std::str::from_utf8(read.bytes()).map_err(|error| unrecorded(&error))?;
    reads.record(below, read.digest());
    Ok(newlines(text.to_owned()))
}

/// `exit_code` reads `text`, with the whitespace at both ends stripped, as [`int`] reads a string
/// whose Unicode 13.0 decimal digits use ASCII equivalents. If [`int`] rejects that form,
/// `exit_code` retries with `stripped` so the error quotes the original characters between the
/// trimmed ends.
fn exit_code(text: &str) -> Result<Integer, String> {
    let stripped = strip_str(text);
    let read = |digits: &str| int(&Value::String(Text::from(digits)));
    read(&ascii_digits(stripped)).or_else(|_| read(stripped))
}

/// `resolved_in` is [`resolved`] for the path `spelled` under the working directory `directory`: it
/// joins a relative path to `directory`. If a refusal starts with the joined path followed by
/// ` cannot be resolved: `, `resolved_in` replaces that path with `spelled`.
///
/// # Errors
///
/// `resolved_in` returns [`Error::Value`] for a text that holds a surrogate outside U+DC80 to
/// U+DCFF, which no file name encodes, and the errors of [`resolved`].
fn resolved_in(directory: &Path, spelled: &Text) -> Result<PathBuf, Error> {
    let path = spelled.to_os().map(PathBuf::from).ok_or_else(|| {
        Error::Value(format!(
            "{} holds a surrogate that no file name encodes",
            spelled.repr()
        ))
    })?;
    if path.is_absolute() {
        return resolved(&path);
    }
    let joined = directory.join(&path);
    let lead = format!("{} cannot be resolved: ", Text::from_os(joined.as_os_str()));
    resolved(&joined).map_err(|error| match error {
        Error::Refusal(refusal) => match refusal.reason().strip_prefix(&lead) {
            Some(words) => tool_failure(format!("{spelled} cannot be resolved: {words}")),
            None => Error::Refusal(refusal),
        },
        other => other,
    })
}

fn names(path: &Text) -> Vec<&[u8]> {
    parts_os(path.as_bytes()).1
}

/// `produced` returns the output directory, the executable and the launcher that the identity
/// record of shard `index` names, once the record's `shard` names this index, the join's `run` and,
/// under a host run, the registry digest `registry_digest`.
fn produced(
    index: usize,
    run: &Run,
    record: &Object,
    registry_digest: &str,
) -> Result<(Text, Text, Text), Error> {
    let marker = match record.get("shard") {
        Some(Value::Object(marker))
            if marker.get("index") == Some(&Value::Integer(Integer::from(index)))
                && equal(&named_run(marker), &run_record(run)) =>
        {
            marker
        }
        _ => {
            return Err(tool_failure(format!(
                "Quint shard {index} records another shard, run or attempt"
            )));
        }
    };
    let named = |key: &str| marker.get(key).unwrap_or(NULL);
    if matches!(run.kind(), RunKind::Host(_))
        && !equal(
            named("registry"),
            &Value::String(Text::from(registry_digest)),
        )
    {
        return Err(tool_failure(format!(
            "Quint shard {index} records another registry than this checkout's {REGISTRY}: {}",
            repr(named("registry"))
        )));
    }
    let output = producer_path(named("output"))?;
    let executable = producer_path(named("executable"))?;
    let launcher = producer_path(member(subscript(record, "quint")?, "path")?)?;
    let (tree, held) = (names(&launcher), names(&executable));
    let within = tree
        .len()
        .checked_sub(2)
        .is_some_and(|kept| held.starts_with(&tree[..kept]));
    if names(&output).last() != Some(&&b"quint"[..]) || !within {
        return Err(tool_failure(format!(
            "Quint shard {index} has a foreign output or Quint executable"
        )));
    }
    Ok((output, executable, launcher))
}

/// `failure` returns the `failure` member of `results.json` below `evidence`, or `None` where a
/// lookup that follows links finds no regular file there or the file's object lacks the member. It
/// records the read's digest in `reads` once [`read_json`] returns the object.
fn failure(evidence: &Path, reads: &mut Reads) -> Result<Option<Value>, Error> {
    let below = Path::new("results.json");
    if !is_file(&evidence.join(below)).map_err(status)? {
        return Ok(None);
    }
    let (mut results, digest) = read_json(evidence, below)?;
    reads.record(below, &digest);
    Ok(results.remove("failure"))
}

/// `run_checks` judges the lane files of the evidence directory `evidence` for the case set
/// `cases`, a list of case names in any order. `registry` is the registry's object with the SHA-256
/// of the one read that gave it, `record` the identity record's object and `models` the caller's
/// listing of the bound files, or that listing's failure. `shard` is `None` for a single run, or a
/// shard's index with the run of the join that judges it. `directory` is the process's working
/// directory: a relative path of the record or of the command resolves against it, while the
/// lookups and reads below `evidence` name it as the caller gives it. `reads` gains the digest of
/// `quint.argv` and of `quint.exit` once each decodes as UTF-8, and of `results.json` once
/// [`read_json`] returns its object; the entries stand at every return, a refusal's included.
///
/// The command is the lines of `quint.argv`, split at each line boundary [`Text::splitlines`]
/// takes. It passes where its first line's last path component starts with `python3` and the rest
/// is `quint/check.py`, `--quint`, the record's `quint.path` as recorded, `--workers`, the
/// registry's `workers` as [`str_of`] writes it, `--output`, the output directory and, for a shard,
/// `--case` and a name for each case in ascending byte order. For a single run the output directory
/// is the evidence's `quint` directory with its links resolved, and a command of exactly 8 lines is
/// compared after `resolved_in` resolves its last line against `directory`. For a shard the output
/// directory is the record's `shard.output`.
///
/// # Errors
///
/// `run_checks` returns the first of these, in order:
///
/// 1. An error of [`check_identity`] for `registry`, `record` and `models`.
/// 2. The tool failure `the lane recorded no runner command or exit: <words>` for a failed read of
///    `quint.argv`, then of `quint.exit`, for bytes that are no UTF-8, and for an exit that
///    `exit_code` rejects. `<words>` is the error's text; a refusal of [`read_below`] for a link,
///    for an entry that is no regular file or for a file above its bound is such an error. A
///    failed reservation of a read's buffer yields the original [`Error::Os`] of kind
///    [`io::ErrorKind::OutOfMemory`] with no system error code.
/// 3. For a shard, the tool failure `Quint shard <index> has no raw case directory` where the
///    evidence's `quint` entry is a link or no directory. Then, for either kind of run, an error
///    from `resolved_in` for that entry.
/// 4. For a single run, [`Error::Key`] for a record without `quint` or `quint.path`,
///    [`Error::Type`] for a `quint.path` that is no text, and an error from `resolved_in` for that
///    path, then for the last line of a command of 8 lines.
/// 5. For a shard, the tool failure `Quint shard <index> records another shard, run or attempt`
///    unless the record's `shard` is an object whose `index` is the JSON integer `index` and whose
///    [`named_run`] equals the [`run_record`] of the join's run. Under a host run, the tool failure
///    `Quint shard <index> records another registry than this checkout's
///    verification/quint/expected.json: <value>` unless `shard.registry` equals the registry's
///    digest. A refusal of [`producer_path`] for `shard.output`, then for `shard.executable`, then
///    for the record's `quint.path`, whose absence is [`Error::Key`]. The tool failure `Quint shard
///    <index> has a foreign output or Quint executable` unless the output's last component is
///    `quint`, the record's Quint path has two parents or more and the executable lies at or below
///    its second parent, compared by whole components.
/// 6. [`Error::Key`] for a registry without `workers`, then the tool failure `the lane's runner
///    command differs from its declared Quint argv`.
/// 7. The incomplete refusal `the run was interrupted (exit <exit>)`, with the completion
///    `timeout`, for an exit of 124, 130 or 143.
/// 8. For another exit than 0: a refusal of [`read_json`] where a lookup that follows links finds
///    a regular file at `results.json`; the mismatch `the runner exited <exit>: it refused <case>
///    by its outcome: <reason>` when `failure` is an object and [`truthy`] accepts its `case`
///    value. [`str_of`] formats `case` and `reason`; a missing `reason` prints as `None`.
///    Otherwise, the tool failure is `the runner exited <exit> before recording a case outcome`.
///
/// A lookup of the `quint` entry or of `results.json` that fails with another error than `ENOENT`,
/// `ENOTDIR`, `EBADF` or `ELOOP` is [`Error::Os`].
#[allow(clippy::too_many_arguments)]
pub fn run_checks(
    registry: (&Object, &str),
    evidence: &Path,
    record: &Object,
    cases: &[&str],
    shard: Option<(usize, &Run)>,
    models: Result<&Object, Error>,
    directory: &Path,
    reads: &mut Reads,
) -> Result<RunPaths, Error> {
    let (registry, registry_digest) = registry;
    check_identity(registry, record, models)?;
    let mut argv = Text::from(lane_text(evidence, "quint.argv", reads)?).splitlines();
    let exit = exit_code(&lane_text(evidence, "quint.exit", reads)?)
        .map_err(|words| unrecorded(&words))?;
    if let Some((index, _)) = shard {
        let entry = evidence.join("quint");
        if is_link(&entry).map_err(status)? || !is_dir(&entry).map_err(status)? {
            return Err(tool_failure(format!(
                "Quint shard {index} has no raw case directory"
            )));
        }
    }
    let raw = resolved_in(directory, &joined(evidence, Path::new("quint")))?;
    let (path, output, quint, options) = match shard {
        None => {
            let path = text(
                member(subscript(record, "quint")?, "path")?,
                "the record's Quint path",
            )?;
            let quint = Text::from_os(resolved_in(directory, path)?.as_os_str());
            if argv.len() == 8 {
                argv[7] = Text::from_os(resolved_in(directory, &argv[7])?.as_os_str());
            }
            let output = Text::from_os(raw.as_os_str());
            (path.clone(), output, quint, Vec::new())
        }
        Some((index, run)) => {
            let (output, executable, launcher) = produced(index, run, record, registry_digest)?;
            let mut names = cases.to_vec();
            names.sort_unstable();
            names.dedup();
            let options = names
                .into_iter()
                .flat_map(|name| [Text::from("--case"), Text::from(name)])
                .collect();
            (launcher, output, executable, options)
        }
    };
    let workers = str_of(subscript(registry, "workers")?);
    let fixed = ["quint/check.py", "--quint", "--workers", "--output"].map(Text::from);
    let [script, flag, count, target] = fixed;
    let mut want = vec![script, flag, path, count, workers, target, output.clone()];
    want.extend(options);
    let python = argv
        .first()
        .and_then(Text::to_str)
        .is_some_and(|first| name(first).starts_with("python3"));
    if !python || argv[1..] != want[..] {
        return Err(tool_failure(
            "the lane's runner command differs from its declared Quint argv".to_owned(),
        ));
    }
    if INTERRUPTED.iter().any(|code| exit == Integer::from(*code)) {
        return Err(Error::Refusal(Refusal::with_completion(
            Code::Incomplete,
            format!("the run was interrupted (exit {exit})"),
            "timeout",
        )));
    }
    if exit != Integer::from(0u64) {
        let failure = failure(evidence, reads)?;
        let named = match &failure {
            Some(Value::Object(failure)) => failure
                .get("case")
                .filter(|case| truthy(case))
                .map(|case| (case, failure.get("reason").unwrap_or(NULL))),
            _ => None,
        };
        return Err(match named {
            Some((case, reason)) => Error::Refusal(Refusal::new(
                Code::Mismatch,
                format!(
                    "the runner exited {exit}: it refused {} by its outcome: {}",
                    str_of(case),
                    str_of(reason)
                ),
            )),
            None => tool_failure(format!(
                "the runner exited {exit} before recording a case outcome"
            )),
        });
    }
    Ok(RunPaths {
        directory: raw,
        output,
        quint,
    })
}
