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

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use super::installation::{REGISTRY, check_identity};
use super::readers::{joined, read_below, read_json, resolved};
use super::registry::Pinned;
use super::result::{RunnerView, check_result};
use super::run::{Run, RunKind, check_start, named_run, producer_path, run_record};
use crate::genmc::refusal::{
    Code, Error, INTERRUPTED, Refusal, contains, listed, member, text, tool_failure,
};
use crate::json::{Integer, Object, Value};
use crate::ownership::{PathError, is_dir, is_file, is_link};
use crate::paths::{name, parts_os};
use crate::python::{ascii_digits, equal, hexdigest, int, repr, str_of, truthy, type_name};
use crate::quint_check::command::STREAM_FAILED;
use crate::quint_check::{Case, Command, Expected};
use crate::text::{Text, newlines, strip_str};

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

    pub fn absorb(&mut self, prefix: &Path, other: &Reads) {
        for (below, digest) in &other.0 {
            self.0.insert(prefix.join(below), digest.clone());
        }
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

/// `standing` returns the object of `results.json` below `evidence`, or `None` where a lookup
/// that follows links finds no regular file there. It records the read's digest in `reads` once
/// [`read_json`] returns the object.
pub(super) fn standing(evidence: &Path, reads: &mut Reads) -> Result<Option<Object>, Error> {
    let below = Path::new("results.json");
    if !is_file(&evidence.join(below)).map_err(status)? {
        return Ok(None);
    }
    let (results, digest) = read_json(evidence, below)?;
    reads.record(below, &digest);
    Ok(Some(results))
}

/// `interrupted` holds for the exit of a runner that a signal or a deadline stopped.
fn interrupted(exit: &Integer) -> bool {
    INTERRUPTED.iter().any(|code| *exit == Integer::from(*code))
}

/// `ended` is how a runner that exited with `exit`, another exit than 0, ends its case set:
/// the incomplete refusal of an interrupted run, the tool failure of a runner whose write to
/// one of its streams failed, and otherwise, by `failure`, the `failure`
/// member of the run's `results.json`, the mismatch of the case the runner refused or the tool
/// failure of a runner that recorded none. A runner whose write of a case's progress line
/// failed names that case as its failure and exits with [`STREAM_FAILED`]: the case was not
/// refused by its outcome, so that exit is no mismatch whatever the results name.
fn ended(exit: &Integer, failure: Option<&Value>) -> Error {
    if interrupted(exit) {
        return Error::Refusal(Refusal::with_completion(
            Code::Incomplete,
            format!("the run was interrupted (exit {exit})"),
            "timeout",
        ));
    }
    if *exit == Integer::from(u64::from(STREAM_FAILED)) {
        return tool_failure(format!(
            "the runner exited {exit}: a write to one of its streams failed, which is no outcome of a case"
        ));
    }
    let named = match failure {
        Some(Value::Object(failure)) => failure
            .get("case")
            .filter(|case| truthy(case))
            .map(|case| (case, failure.get("reason").unwrap_or(NULL))),
        _ => None,
    };
    match named {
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
    }
}

/// `unjudged` is the tool failure of a run whose `results.json` states another revision than
/// `judged`, the judged one, or `None` where the two are equal. An absent `revision` counts as
/// null.
fn unjudged(results: &Object, judged: &Value) -> Option<Error> {
    let recorded = results.get("revision").unwrap_or(NULL);
    (!equal(recorded, judged)).then(|| {
        tool_failure(format!(
            "runner revision {} differs from receipt revision {}",
            repr(recorded),
            repr(judged)
        ))
    })
}

/// `held` holds `results`, the object of a run's `results.json`, to the judged run: to the
/// revision `judged` by [`unjudged`], and for a shard, by `shard`, its index with the join's
/// run, to that run and attempt and, under a host run, to the window of the run's start. A
/// run of every ending is held so wherever its runner wrote its results, ahead of any use of
/// what they state, so no ending of a shard rests on the results of another attempt.
///
/// # Errors
///
/// `held` returns the first of these, in order: the tool failure of [`unjudged`]; for a shard,
/// the tool failure `Quint shard <index>'s results record another run or attempt` unless
/// [`named_run`] of the results equals [`run_record`] of the join's run; and for a shard of a
/// host run, a refusal of [`check_start`] for the results' `date`, null where absent.
pub(super) fn held(
    results: &Object,
    judged: &Value,
    shard: Option<(usize, &Run)>,
) -> Result<(), Error> {
    if let Some(mixed) = unjudged(results, judged) {
        return Err(mixed);
    }
    if let Some((index, run)) = shard {
        if !equal(&named_run(results), &run_record(run)) {
            return Err(tool_failure(format!(
                "Quint shard {index}'s results record another run or attempt"
            )));
        }
        if let RunKind::Host(host) = run.kind() {
            check_start(index, results.get("date").unwrap_or(NULL), host)?;
        }
    }
    Ok(())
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
/// takes. It passes where its first line's last path component is `bash` and the rest is
/// `scripts/tool.sh`, `quint-check`, `--quint`, the record's `quint.path` as recorded, `--workers`,
/// the registry's `workers` as [`str_of`] writes it, `--output`, the output directory and, for a
/// shard, `--case` and a name for each distinct case in ascending byte order. For a single run the
/// output directory is the evidence's `quint` directory with its links resolved, and a command of
/// exactly 9 lines is compared after `resolved_in` resolves its last line against `directory`. For
/// a shard the output directory is the record's `shard.output`.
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
///    path, then for the last line of a command of 9 lines.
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
///    a regular file at `results.json`; then, for an exit of [`STREAM_FAILED`], the tool failure
///    `the runner exited <exit>: a write to one of its streams failed, which is no outcome of a
///    case`, whatever `failure` names; then the mismatch `the runner exited <exit>: it refused
///    <case> by its outcome: <reason>` when `failure` is an object and [`truthy`] accepts its
///    `case` value. [`str_of`] formats `case` and `reason`; a missing `reason` prints as `None`.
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
    let (paths, exit) = lane_checks(
        registry, evidence, record, cases, shard, models, directory, reads,
    )?;
    if interrupted(&exit) {
        return Err(ended(&exit, None));
    }
    if exit != Integer::from(0u64) {
        let results = standing(evidence, reads)?;
        let failure = results.as_ref().and_then(|results| results.get("failure"));
        return Err(ended(&exit, failure));
    }
    Ok(paths)
}

/// `lane_checks` is the part of [`run_checks`] ahead of the exit's judgment, its steps 1 to 6,
/// with the same errors in the same order. It returns the run's paths with the runner's exit,
/// which it does not judge: [`run_checks`] and [`judge_cases`] end a run of another exit than
/// 0 by [`ended`].
#[allow(clippy::too_many_arguments)]
fn lane_checks(
    registry: (&Object, &str),
    evidence: &Path,
    record: &Object,
    cases: &[&str],
    shard: Option<(usize, &Run)>,
    models: Result<&Object, Error>,
    directory: &Path,
    reads: &mut Reads,
) -> Result<(RunPaths, Integer), Error> {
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
            if argv.len() == 9 {
                argv[8] = Text::from_os(resolved_in(directory, &argv[8])?.as_os_str());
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
    let mut want = vec![
        Text::from("scripts/tool.sh"),
        Text::from("quint-check"),
        Text::from("--quint"),
        path,
        Text::from("--workers"),
        workers,
        Text::from("--output"),
        output.clone(),
    ];
    want.extend(options);
    let launcher = argv
        .first()
        .and_then(Text::to_str)
        .is_some_and(|first| name(first) == "bash");
    if !launcher || argv[1..] != want[..] {
        return Err(tool_failure(
            "the lane's runner command differs from its declared Quint argv".to_owned(),
        ));
    }
    let paths = RunPaths {
        directory: raw,
        output,
        quint,
    };
    Ok((paths, exit))
}

/// What [`judge_cases`] returns for a case set that credits.
#[derive(Clone, Debug, PartialEq)]
pub struct Outcomes {
    bounds: Object,
    logs: Option<String>,
}

impl Outcomes {
    /// Each case's bounds under its name, in name order.
    pub fn bounds(&self) -> &Object {
        &self.bounds
    }

    /// For a shard, the SHA-256 over the hexadecimal digests of its cases' logs in name order;
    /// `None` for a single run.
    pub fn logs(&self) -> Option<&str> {
        self.logs.as_deref()
    }
}

fn mismatch(reason: String) -> Error {
    Error::Refusal(Refusal::new(Code::Mismatch, reason))
}

fn version<'r>(registry: &'r Object, tool: &str) -> Result<&'r Value, Error> {
    member(subscript(registry, tool)?, "version")
}

fn listed_names<'a>(names: impl IntoIterator<Item = &'a Text>) -> String {
    repr(&Value::Array(
        names.into_iter().cloned().map(Value::String).collect(),
    ))
}

fn path_of(text: &Text) -> Result<PathBuf, Error> {
    text.to_os().map(PathBuf::from).ok_or_else(|| {
        Error::Value(format!(
            "{} holds a surrogate that no file name encodes",
            text.repr()
        ))
    })
}

/// `pin_of` gives [`check_result`] the case's entry of the registry's `cases` map: `Some` for an
/// object and `None` for a null. For a pin of another type it returns [`Error::Type`] where the
/// case is a passing TLC case, whose check reads the pin's `distinct`, and `None` otherwise.
pub(super) fn pin_of<'r>(case: &Case, pin: &'r Value) -> Result<Option<&'r Object>, Error> {
    let fields = case.fields();
    match pin {
        Value::Object(pin) => Ok(Some(pin)),
        Value::Null => Ok(None),
        other if fields.command == Command::Tlc && fields.expected == Expected::Ok => {
            Err(Error::Type(format!(
                "'{}' object is not subscriptable",
                type_name(other)
            )))
        }
        _ => Ok(None),
    }
}

/// `judge_cases` checks, in order, the lane's files as [`run_checks`] checks them, the runner's
/// results record and [`check_result`] for each case in name order. The results' `revision` must
/// equal `revision`, where `None` asks for a null or an absent member, and it is compared ahead
/// of the exit's judgment, as a shard's results are compared with the join's run and attempt
/// and a host run's start, by [`held`]: a run that was interrupted or that failed is held to
/// the judged revision, and a shard to the join's run, wherever its runner wrote
/// `results.json`, so the refusal of such a run names the commit and the run it was made at.
/// A run that was stopped ahead of its results states no revision,
/// and its refusal binds it to none. A runner that exited with
/// [`STREAM_FAILED`] is a tool failure whatever its results name. Under [`Pinned::Checked`], each case's
/// result check takes its entry of the registry's `cases` map.
///
/// Except for `runtime` and `results`, a member of `results.json` read by lookup counts as null
/// where absent; a subscript of an absent member is [`Error::Key`], and a read of either kind on a
/// value that is no object is [`Error::Type`]. `reads` holds the entries of [`run_checks`] and, once
/// [`read_json`] returns its object, the digest of `results.json`, at every return.
///
/// # Errors
///
/// It returns the first of these, in order:
///
/// 1. An error of the steps of [`run_checks`] ahead of the exit's judgment, its steps 1 to 6.
///    For a runner that exited with another exit than 0: where a lookup that follows links finds
///    a regular file at `results.json`, a refusal of [`read_json`] for it and then the tool
///    failures of steps 2 to 4; then the refusal by which [`run_checks`] ends such a run, its steps 7
///    and 8.
///    For an exit of 0, a refusal of [`read_json`] for `results.json`.
/// 2. The tool failure `runner revision <recorded> differs from receipt revision <revision>`, each
///    as [`repr`] writes it, unless the results' `revision` equals `revision`.
/// 3. For a shard, the tool failure `Quint shard <index>'s results record another run or attempt`
///    unless [`named_run`] of the results equals [`run_record`] of the join's run.
/// 4. For a shard of a host run, a refusal of [`check_start`] for the results' `date`.
/// 5. The mismatch `the runner's record names a failure: <failure>` for a `failure` other than null.
/// 6. The mismatch `the runner's record is incomplete` for a `complete` other than the JSON `true`.
/// 7. The mismatch `the runner ran on a worktree with modified tracked files: <dirty>` for a
///    `dirty` that [`equal`] holds unequal to an empty list, with `None` for an absent `dirty`.
/// 8. The tool failure `the runner ran under <runtime>, declared java <version>` unless the
///    registry's Java version, between double quotes, stands in `runtime` by Python's `in`, where
///    an absent `runtime` is an empty text. A `runtime` that is a null, a number or a boolean is
///    [`Error::Type`].
/// 9. The tool failure `the runner ran quint <quint>, declared <version>` unless `quint` equals the
///    registry's Quint version.
/// 10. [`Error::Type`] for `results` that Python cannot iterate and for an element that is no
///     object, where an absent `results` is an empty list. The tool failure `the results miss
///     <missing>, add <extra> or repeat a case` where the [`str_of`] of the elements' `case`
///     values, sorted, differ from the case set's names or two elements share a name.
/// 11. For each case in name order, under [`Pinned::Checked`], an error of the subscript `cases[<name>]`
///     of the registry and then of `pin_of`; then an error of [`check_result`].
#[allow(clippy::too_many_arguments)]
pub fn judge_cases(
    view: &impl RunnerView,
    registry: (&Object, &str),
    evidence: &Path,
    record: &Object,
    revision: Option<&Text>,
    cases: &[&Case],
    pinned: Pinned,
    shard: Option<(usize, &Run)>,
    models: Result<&Object, Error>,
    directory: &Path,
    reads: &mut Reads,
) -> Result<Outcomes, Error> {
    let names: Vec<&str> = cases
        .iter()
        .map(|case| case.fields().name.as_str())
        .collect();
    let (paths, exit) = lane_checks(
        registry, evidence, record, &names, shard, models, directory, reads,
    )?;
    let registry = registry.0;
    let judged = revision.map_or(Value::Null, |revision| Value::String(revision.clone()));
    if exit != Integer::from(0u64) {
        let results = standing(evidence, reads)?;
        if let Some(results) = &results {
            held(results, &judged, shard)?;
        }
        let failure = results.as_ref().and_then(|results| results.get("failure"));
        return Err(ended(&exit, failure));
    }
    let below = Path::new("results.json");
    let (results, digest) = read_json(evidence, below)?;
    reads.record(below, &digest);
    let got = |key: &str| results.get(key).unwrap_or(NULL);
    held(&results, &judged, shard)?;
    if *got("failure") != Value::Null {
        return Err(mismatch(format!(
            "the runner's record names a failure: {}",
            str_of(got("failure"))
        )));
    }
    if *got("complete") != Value::Bool(true) {
        return Err(mismatch("the runner's record is incomplete".to_owned()));
    }
    if !equal(got("dirty"), &Value::Array(Vec::new())) {
        return Err(mismatch(format!(
            "the runner ran on a worktree with modified tracked files: {}",
            str_of(got("dirty"))
        )));
    }
    let java = str_of(version(registry, "java")?);
    let mut quoted = Text::from("\"");
    quoted.push_text(&java);
    quoted.push_str("\"");
    let empty = Value::String(Text::new());
    let runtime = results.get("runtime").unwrap_or(&empty);
    if !contains(
        runtime,
        "the runtime",
        &Value::String(quoted),
        "the Java version",
    )? {
        return Err(tool_failure(format!(
            "the runner ran under {}, declared java {java}",
            repr(got("runtime"))
        )));
    }
    let quint = version(registry, "quint")?;
    if !equal(got("quint"), quint) {
        return Err(tool_failure(format!(
            "the runner ran quint {}, declared {}",
            repr(got("quint")),
            str_of(quint)
        )));
    }
    let none = Value::Array(Vec::new());
    let listed = listed(results.get("results").unwrap_or(&none), "the results")?;
    let mut by_name: BTreeMap<Text, &Object> = BTreeMap::new();
    for result in listed.iter() {
        let Value::Object(result) = result else {
            return Err(Error::Type(format!(
                "'{}' object has no attribute 'get'",
                type_name(result)
            )));
        };
        by_name.insert(str_of(result.get("case").unwrap_or(NULL)), result);
    }
    let declared: BTreeSet<Text> = names.iter().map(|name| Text::from(*name)).collect();
    let found: BTreeSet<Text> = by_name.keys().cloned().collect();
    if found != declared || by_name.len() != listed.len() || declared.len() != names.len() {
        return Err(tool_failure(format!(
            "the results miss {}, add {} or repeat a case",
            listed_names(declared.difference(&found)),
            listed_names(found.difference(&declared))
        )));
    }
    let quint = path_of(paths.quint())?;
    let output = path_of(paths.output())?;
    let mut ordered = cases.to_vec();
    ordered.sort_by(|left, right| left.fields().name.cmp(&right.fields().name));
    let mut bounds = Object::new();
    let mut logs = String::new();
    for case in ordered {
        let name = case.fields().name.as_str();
        let pin = if pinned == Pinned::Checked {
            pin_of(case, member(subscript(registry, "cases")?, name)?)?
        } else {
            None
        };
        let credited = check_result(
            view,
            case,
            by_name[&Text::from(name)],
            paths.directory(),
            Path::new(name),
            &quint,
            pin,
            &output.join(name),
            shard.is_some(),
        )?;
        logs.push_str(credited.digest());
        bounds.insert(name, Value::Object(credited.bounds().clone()));
    }
    Ok(Outcomes {
        bounds,
        logs: shard.map(|_| hexdigest(logs.as_bytes())),
    })
}
