//! The lane's run record `kani-run.json` and the batch files beside it. The lane writes the record
//! through [`record_run`] as its batches run, and the judge reads it through [`check_run`],
//! [`check_provenance`], [`check_batch_files`], [`read_batch`] and [`check_stop`].
//!
//! [`record_run`] checks the record it reads and the record it builds with [`check_record`] and
//! [`check_stop`] before it writes, so a refused action leaves the record as it was and every written
//! record passes the judge's checks. Each time in the record is a float of seconds on the monotonic
//! clock that `begin` sampled, and each count is an integer.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Read, Write};
use std::path::Path;
use std::process::{Output, Stdio};
use std::time::Duration;

use super::declaration::{BatchFiles, Declaration, batch_files, batches, declaration};
use super::evidence::{Entry, Evidence};
use super::top::{CEILING, ceiling, unredirected};
use super::{KINDS, RUN_RECORD, WORKERS, is_batch_file, located_batch};
use crate::decimal::nearest_double;
use crate::environ::Environ;
use crate::genmc::refusal::{Code, Error, INTERRUPTED, Refusal, listed, lookup, member};
use crate::git::is_object_id;
use crate::hardware_host::Clocks as _;
use crate::host_stop::Seam as _;
use crate::json::{Integer, Object, Value, indented};
use crate::ownership::PathError;
use crate::process::{INTERRUPT, Interrupted, captured_within, refuse_ignored_sigchld};
use crate::python::{
    ascii_digits, equal, hexdigest, int_space, int_text, less, repr, repr_float, round, str_of,
};
use crate::text::{Text, strip_str};

/// `expected_command` returns the worker count of `argv`, a batch's one terse, parallel `cargo kani`
/// run over `names`.
pub fn expected_command(
    expected: &Declaration,
    names: &[String],
    argv: &[String],
) -> Result<u64, Refusal> {
    let Some(package) = &expected.package else {
        return Err(Refusal::new(
            Code::ToolFailure,
            "malformed evidence: KeyError('package')".to_owned(),
        ));
    };
    let mut head: Vec<Text> = ["cargo", "kani", "-p"].map(Text::from).into();
    let word = match package {
        Value::String(text) => Some(text.clone()),
        _ => None,
    };
    head.push(word.clone().unwrap_or_default());
    head.extend(["--lib", "--exact"].map(Text::from));
    for name in names {
        head.push(Text::from("--harness"));
        head.push(Text::from(name.as_str()));
    }
    let jobs = argv.get(head.len() + 1).map_or("", String::as_str);
    let mut shape = head;
    shape.extend(["-j", jobs, "--output-format", "terse", "--target-dir"].map(Text::from));
    let mut tail: Vec<Text> = ["-Z", "unstable-options", "--cbmc-args"]
        .map(Text::from)
        .into();
    tail.extend(
        expected
            .cbmc
            .iter()
            .map(|argument| Text::from(argument.as_str())),
    );
    let alike = |given: &[String], wanted: &[Text]| {
        given.len() == wanted.len()
            && given
                .iter()
                .zip(wanted)
                .all(|(given, wanted)| *wanted == given.as_str())
    };
    let digits = (1..=6).contains(&jobs.len()) && jobs.bytes().all(|byte| byte.is_ascii_digit());
    let workers = digits.then(|| jobs.parse::<u64>().ok()).flatten();
    if word.is_some()
        && argv
            .get(..shape.len())
            .is_some_and(|given| alike(given, &shape))
        && argv
            .get(shape.len() + 1..)
            .is_some_and(|rest| alike(rest, &tail))
        && let Some(workers) = workers.filter(|workers| *workers >= 2)
    {
        return Ok(workers);
    }
    Err(Refusal::new(
        Code::ToolFailure,
        format!(
            "the lane ran {}..., not cargo kani -p {} --lib --exact with the batch's {} harnesses, -j N for N \
             of 2 or more, --output-format terse, --target-dir DIR, -Z unstable-options and --cbmc-args {}",
            texts(
                argv.iter()
                    .take(9)
                    .map(|argument| Text::from(argument.as_str()))
            ),
            str_of(package),
            names.len(),
            expected.cbmc.join(" ")
        ),
    ))
}

/// `check_stop` returns the timeout refusal of a run the lane stopped at a code of [`INTERRUPTED`]
/// or at its recorded timeout, or `None`. `codes` holds the exit code of each recorded batch in
/// order. `None` preserves the batch's position in `codes`. Only `Some` entries can match a code in
/// [`INTERRUPTED`].
pub fn check_stop(
    run: &Value,
    codes: &[Option<u64>],
    profile: &str,
    count: usize,
) -> Result<Option<Refusal>, Error> {
    let timeout = member(run, "timeout")?;
    let interrupted = codes.iter().enumerate().find_map(|(at, code)| {
        code.filter(|code| INTERRUPTED.contains(code))
            .map(|code| (at + 1, code))
    });
    if let Some((number, code)) = interrupted {
        if number != codes.len() {
            return Err(failure(format!(
                "batch {number} exited {code}, after which the lane stops, and {RUN_RECORD} records {} \
                 batches after it",
                codes.len() - number
            )));
        }
        let wanted = if code == 124 {
            Value::Integer(Integer::from(number))
        } else {
            Value::Null
        };
        if !equal(timeout, &wanted) {
            return Err(failure(format!(
                "{RUN_RECORD} records the timeout {} beside batch {number}'s exit {code}; the lane records \
                 the timeout at a batch that exits 124 and none at one that exits 130 or 143",
                repr(timeout)
            )));
        }
        return Ok(Some(Refusal::with_completion(
            Code::Incomplete,
            format!(
                "the {profile} run was interrupted (exit {code}){}",
                located_batch(number, count)
            ),
            "timeout",
        )));
    }
    if matches!(timeout, Value::Null) {
        return Ok(None);
    }
    if equal(timeout, &Value::Integer(Integer::from(codes.len()))) {
        let last = codes
            .last()
            .ok_or_else(|| Error::Index("list index out of range".to_owned()))?;
        return Err(failure(format!(
            "{RUN_RECORD} records the timeout at batch {}, which exited {}; the lane records the timeout \
             at a recorded batch only when that batch exits 124",
            str_of(timeout),
            code_text(*last)
        )));
    }
    Ok(Some(Refusal::with_completion(
        Code::Incomplete,
        format!(
            "the {profile} run's total of {} s ran out at batch {} of {count}",
            str_of(member(run, "total")?),
            str_of(timeout)
        ),
        "timeout",
    )))
}

/// `check_run` reads [`RUN_RECORD`] from `evidence`, refuses a record of another `profile`, and checks
/// it with [`check_record`].
pub fn check_run(evidence: &Evidence, profile: &str, count: usize) -> Result<Value, Error> {
    if evidence.file(RUN_RECORD)?.is_none() {
        return Err(failure(format!(
            "the evidence holds no run record {RUN_RECORD}"
        )));
    }
    let run = evidence.json(RUN_RECORD)?;
    if let Value::Object(record) = &run {
        let recorded = record.get("profile");
        if !matches!(recorded, Some(Value::String(text)) if *text == profile) {
            return Err(failure(format!(
                "{RUN_RECORD} records a run of the {} profile, not {}",
                shown(recorded),
                Text::from(profile).repr()
            )));
        }
    }
    check_record(&run, count)?;
    Ok(run)
}

/// `check_record` checks `run` against the lane's record format, with `count` as the declared batch
/// count. The judge and every `record` action that rewrites a record call it.
pub fn check_record(run: &Value, count: usize) -> Result<(), Error> {
    let Value::Object(record) = run else {
        return Err(failure(format!("{RUN_RECORD} names no invocation")));
    };
    check_object(record, count).map(drop)
}

/// `check_object` is [`check_record`] on a record that is an object, returning its count of recorded
/// batches.
fn check_object(record: &Object, count: usize) -> Result<usize, Error> {
    if !matches!(record.get("invocation"), Some(Value::String(text)) if !text.is_empty()) {
        return Err(failure(format!("{RUN_RECORD} names no invocation")));
    }
    let declared = Integer::from(count);
    if !matches!(record.get("count"), Some(Value::Integer(recorded)) if counted(recorded, 1) && *recorded == declared)
    {
        return Err(failure(format!(
            "{RUN_RECORD} records {} batches; the {} profile declares {count}",
            shown(record.get("count")),
            said(record.get("profile"))
        )));
    }
    let workers = match record.get("workers") {
        Some(Value::Integer(workers))
            if counted(workers, 2) && *workers <= Integer::from(WORKERS) =>
        {
            workers
        }
        other => {
            return Err(failure(format!(
                "{RUN_RECORD} records workers {}, where the lane records a count of 2 to {WORKERS}",
                shown(other)
            )));
        }
    };
    let total = match record.get("total") {
        Some(Value::Integer(total)) if counted(total, 1) => total,
        other => {
            return Err(failure(format!(
                "{RUN_RECORD} records total {}, where the lane records a positive count of seconds",
                shown(other)
            )));
        }
    };
    match record.get("cap") {
        None | Some(Value::Null) => {}
        Some(Value::Integer(cap)) if counted(cap, 1) && cap >= workers => {}
        Some(cap) => {
            return Err(failure(format!(
                "{RUN_RECORD} records the worker bound {} beside {workers} workers",
                repr(cap)
            )));
        }
    }
    if instant(record.get("clock")).is_none() {
        return Err(failure(format!(
            "{RUN_RECORD} records the clock sample {}, where the lane records a finite, non-negative float",
            shown(record.get("clock"))
        )));
    }
    let entries: Option<Vec<&Object>> = match record.get("runs") {
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| match item {
                Value::Object(entry) => Some(entry),
                _ => None,
            })
            .collect(),
        _ => None,
    };
    let Some(entries) = entries else {
        return Err(failure(format!("{RUN_RECORD} records no list of batches")));
    };
    let indices: Vec<Value> = entries
        .iter()
        .map(|entry| entry.get("index").cloned().unwrap_or(Value::Null))
        .collect();
    let ordered = indices.iter().enumerate().all(
        |(at, index)| matches!(index, Value::Integer(index) if *index == Integer::from(at + 1)),
    );
    if entries.len() > count || !ordered {
        return Err(failure(format!(
            "{RUN_RECORD} records the batches {}, where the lane records 1 to at most {count} in order",
            repr(&Value::Array(indices))
        )));
    }
    let last_second = total
        .minus_one()
        .ok_or_else(|| Error::Value("the total has too many digits".to_owned()))?;
    let mut ended = 0.0;
    for (at, entry) in entries.iter().enumerate() {
        check_entry(entry, at + 1, total, &last_second, ended)?;
        ended = instant(entry.get("end")).unwrap_or(ended);
    }
    let timeout = record.get("timeout");
    let recorded = Integer::from(entries.len());
    let next = Integer::from(entries.len() + 1);
    match timeout {
        None | Some(Value::Null) => {}
        Some(Value::Integer(at))
            if (*at == recorded || *at == next) && counted(at, 1) && *at <= declared => {}
        Some(other) => {
            return Err(failure(format!(
                "{RUN_RECORD} records the timeout {}, where the lane records the last or the next batch of {}",
                repr(other),
                entries.len()
            )));
        }
    }
    let Some(Value::Bool(complete)) = record.get("complete") else {
        return Err(failure(format!(
            "{RUN_RECORD} records the completion flag {}, where the lane records true or false",
            shown(record.get("complete"))
        )));
    };
    if *complete && (entries.len() != count || !matches!(timeout, None | Some(Value::Null))) {
        return Err(failure(format!(
            "{RUN_RECORD} is marked complete without its {count} batches or beside a timeout"
        )));
    }
    Ok(entries.len())
}

fn check_entry(
    entry: &Object,
    number: usize,
    total: &Integer,
    last_second: &Integer,
    ended: f64,
) -> Result<(), Error> {
    if !matches!(entry.get("harnesses"), Some(Value::Array(_)))
        || !matches!(entry.get("digests"), Some(Value::Object(_)))
    {
        return Err(failure(format!(
            "{RUN_RECORD} records batch {number} without its harness list and file digests"
        )));
    }
    let (Some(start), Some(end)) = (instant(entry.get("start")), instant(entry.get("end"))) else {
        return Err(spanned(entry, number));
    };
    if start > end {
        return Err(spanned(entry, number));
    }
    // The lane starts a batch only while `remaining` prints a whole second or more of the total.
    if less(&Value::Integer(last_second.clone()), &Value::Float(start)) == Some(true) {
        return Err(failure(format!(
            "{RUN_RECORD} records batch {number} from {} s, where the total of {total} s leaves no whole \
             second: the lane records the timeout at that batch",
            repr_float(start)
        )));
    }
    if start < ended {
        return Err(failure(format!(
            "{RUN_RECORD} records batch {number} from {} s, before batch {} ended at {} s",
            repr_float(start),
            number - 1,
            repr_float(ended)
        )));
    }
    Ok(())
}

fn spanned(entry: &Object, number: usize) -> Error {
    failure(format!(
        "{RUN_RECORD} records batch {number} from {} to {} s",
        shown(entry.get("start")),
        shown(entry.get("end"))
    ))
}

/// `check_provenance` refuses a run record whose run, or any batch of it, ran at another revision than
/// `revision`, on a changed tree, or against another `Cargo.lock` than the evidence's.
pub fn check_provenance(
    evidence: &Evidence,
    run: &Value,
    revision: Option<&str>,
) -> Result<(), Error> {
    let lock = Value::String(Text::from(file_digest(evidence, "Cargo.lock")?));
    let Some(revision) = revision.filter(|revision| is_object_id(revision)) else {
        return Err(failure(format!(
            "the judged revision {} is no commit object id; a judgment binds a resolved revision",
            revision.map_or_else(|| "None".to_owned(), |revision| Text::from(revision).repr())
        )));
    };
    let judged = Value::String(Text::from(revision));
    let recorded = lookup(run, "revision")?;
    if recorded != Some(&judged) {
        return Err(failure(format!(
            "{RUN_RECORD} records revision {}, not the judged {}",
            shown(recorded),
            repr(&judged)
        )));
    }
    if lookup(run, "clean")? != Some(&Value::Bool(true)) {
        return Err(failure(format!(
            "{RUN_RECORD} records a tree whose tracked files differed from revision {revision}"
        )));
    }
    if lookup(run, "lock")? != Some(&lock) {
        return Err(failure(format!(
            "{RUN_RECORD} records another Cargo.lock than the evidence's"
        )));
    }
    for entry in listed(member(run, "runs")?, "the recorded batches")?.iter() {
        let clean = lookup(entry, "clean")? == Some(&Value::Bool(true));
        if lookup(entry, "revision")? != Some(&judged) || !clean {
            return Err(failure(format!(
                "{RUN_RECORD} records batch {} at revision {} on a {} tree; the run began at {revision} on a \
                 clean tree",
                str_of(member(entry, "index")?),
                shown(lookup(entry, "revision")?),
                if clean { "clean" } else { "changed" }
            )));
        }
        if lookup(entry, "lock")? != Some(&lock) {
            return Err(failure(format!(
                "{RUN_RECORD} records batch {} against another Cargo.lock than the evidence's",
                str_of(member(entry, "index")?)
            )));
        }
    }
    Ok(())
}

/// `check_batch_files` refuses an evidence directory whose batch files differ from those of the
/// recorded batches `files`.
pub fn check_batch_files(
    evidence: &Evidence,
    profile: &str,
    files: &[BatchFiles],
) -> Result<(), Error> {
    let declared: BTreeSet<Text> = files
        .iter()
        .flat_map(BatchFiles::names)
        .map(Text::from)
        .collect();
    let mut present = BTreeSet::new();
    for name in evidence.names()? {
        let name = Text::from_os(&name);
        if names_batch_file(&name) {
            present.insert(name);
        }
    }
    if present == declared {
        return Ok(());
    }
    let missing = texts(declared.difference(&present).cloned());
    let stray = texts(present.difference(&declared).cloned());
    if !declared.is_empty() && present.is_disjoint(&declared) {
        return Err(failure(format!(
            "the {profile} profile has no recorded run; stray {stray}"
        )));
    }
    Err(failure(format!(
        "the {profile} run's batch files differ from its {} recorded batches: missing {missing}, stray {stray}",
        files.len()
    )))
}

/// `names_batch_file` passes a UTF-8 name to [`is_batch_file`] and takes any other name that starts
/// with `kani-`, ends with `.` and a kind of [`KINDS`], and contains no line feed.
pub(crate) fn names_batch_file(name: &Text) -> bool {
    match name.to_str() {
        Some(name) => is_batch_file(name),
        None => {
            name.starts_with(&Text::from("kani-"))
                && !name.contains(&Text::from("\n"))
                && KINDS
                    .iter()
                    .any(|kind| name.ends_with(&Text::from(format!(".{kind}"))))
        }
    }
}

/// `read_batch` returns one recorded batch's exit code and output text, reading each of its files once,
/// so the bytes whose digest matches `entry` are the bytes judged. `workers` is the record's worker
/// count.
pub fn read_batch(
    evidence: &Evidence,
    expected: &Declaration,
    names: &[String],
    files: &BatchFiles,
    entry: &Value,
    workers: &Value,
) -> Result<(u64, String), Error> {
    let mut read = Vec::with_capacity(KINDS.len());
    for name in files.names() {
        read.push(taken(evidence, name)?);
    }
    for (kind, (_, sha256)) in KINDS.iter().zip(&read) {
        let digest = Value::String(Text::from(sha256.as_str()));
        if lookup(member(entry, "digests")?, kind)? != Some(&digest) {
            return Err(failure(format!(
                "the files of {} differ from the digests {RUN_RECORD} records for its batch",
                files.stem()
            )));
        }
    }
    let [(argv, _), (txt, _), (exit, _)] = <[(Vec<u8>, String); 3]>::try_from(read)
        .map_err(|_| Error::Index("a batch holds three files".to_owned()))?;
    let argv = String::from_utf8(argv).map_err(|error| {
        failure(format!(
            "{} is not UTF-8: {}",
            files.argv,
            super::judge::decode_error(error.as_bytes(), &error.utf8_error())
        ))
    })?;
    let argv: Vec<String> = Text::from(argv.replace("\r\n", "\n"))
        .splitlines()
        .iter()
        .map(|line| line.to_str().unwrap_or_default().to_owned())
        .collect();
    let jobs = expected_command(expected, names, &argv)?;
    if !equal(&Value::Integer(Integer::from(jobs)), workers) {
        return Err(failure(format!(
            "the batch ran -j {jobs}; {RUN_RECORD} records {} workers",
            str_of(workers)
        )));
    }
    let listed = Value::Array(
        names
            .iter()
            .map(|name| Value::String(Text::from(name.as_str())))
            .collect(),
    );
    if !equal(member(entry, "harnesses")?, &listed) {
        return Err(failure(format!(
            "{RUN_RECORD} records another harness list for the batch than the declaration's"
        )));
    }
    let Some(code) = super::output::exit_status(&exit) else {
        return Err(failure(format!(
            "the run records no exit code in {}: {}",
            files.exit,
            bytes_repr(&exit[..exit.len().min(20)])
        )));
    };
    Ok((code, String::from_utf8_lossy(&txt).into_owned()))
}

/// `GIT_SECONDS` bounds each Git child of a refresh, a tree sample or a revision lookup.
pub(crate) const GIT_SECONDS: Duration = Duration::from_secs(60);

/// `Git` starts each Git child in `environ` and captures it within `limit`.
struct Git<'a> {
    environ: &'a Environ,
    limit: Duration,
}

impl Git<'_> {
    fn at(&self, top: &Path, lead: &[&str], words: &[&str]) -> Result<Output, Error> {
        refuse_ignored_sigchld().map_err(failure)?;
        let ceiling = ceiling(top, self.environ).map_err(failure)?;
        let child = crate::git::spawned(self.environ, "git", |command| {
            unredirected(command);
            command
                .args(lead)
                .arg("-C")
                .arg(top)
                .arg("--work-tree=.")
                .args(words)
                .stdin(Stdio::inherit())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            if let Some(ceiling) = &ceiling {
                command.env(CEILING, ceiling);
            }
            Ok(())
        })
        .map_err(|error| os(Path::new("git"), error))?;
        match captured_within(child, self.limit, &INTERRUPT) {
            Ok(Ok(Some(output))) => Ok(output),
            Ok(Ok(None)) => Err(failure(format!(
                "git {} did not end within {} seconds",
                words.join(" "),
                limit_text(self.limit)
            ))),
            Ok(Err(error)) => Err(os(Path::new("git"), error)),
            Err(Interrupted(signal)) => Err(Error::Os(io::Error::new(
                io::ErrorKind::Interrupted,
                format!("git {}: signal {signal} arrived", words.join(" ")),
            ))),
        }
    }
}

fn limit_text(limit: Duration) -> String {
    if limit.subsec_nanos() == 0 {
        limit.as_secs().to_string()
    } else {
        limit.as_secs_f64().to_string()
    }
}

fn decoded(output: &Output) -> Result<String, Error> {
    std::str::from_utf8(&output.stderr)
        .map_err(|error| Error::Value(format!("git stderr: {error}")))?;
    let text = std::str::from_utf8(&output.stdout)
        .map_err(|error| Error::Value(format!("git stdout: {error}")))?;
    Ok(strip_str(text).to_owned())
}

fn caller() -> Environ {
    std::env::vars_os().collect()
}

fn refresh_in(top: &Path, git: &Git) -> Result<(), Error> {
    let config = |words: &[&str]| -> Result<String, Error> { decoded(&git.at(top, &[], words)?) };
    if config(&["config", "--type=bool", "--get", "core.trustctime"])? == "false"
        || config(&["config", "--get", "core.checkStat"])?.to_lowercase() == "minimal"
    {
        return Ok(());
    }
    git.at(top, &[], &["update-index", "-q", "--refresh"])
        .map(drop)
}

/// `tree_state_in` returns the revision at `top` and whether every tracked file shows its commit's bytes:
/// the working tree and the index match HEAD, and every entry of `ls-files -v` carries the tag `H`. A
/// HEAD that resolves to no commit object samples as `(None, false)`.
fn tree_state_in(top: &Path, git: &Git) -> Result<(Option<String>, bool), Error> {
    let sampled = |words: &[&str]| git.at(top, &["--no-optional-locks"], words);
    let status = sampled(&[
        "status",
        "--porcelain=v2",
        "--branch",
        "--no-ahead-behind",
        "--untracked-files=no",
    ])?;
    let flags = sampled(&["ls-files", "-v", "-z"])?;
    let lines = byte_lines(&status.stdout);
    let head: Vec<String> = lines
        .iter()
        .filter(|line| line.starts_with(b"# branch.oid "))
        .map(|line| {
            line.split(|byte| *byte == b' ')
                .nth(2)
                .unwrap_or_default()
                .iter()
                .map(|byte| {
                    if byte.is_ascii() {
                        char::from(*byte)
                    } else {
                        '\u{fffd}'
                    }
                })
                .collect()
        })
        .collect();
    let succeeded = status.status.success();
    let revision = match head.first() {
        Some(oid) if succeeded && oid != "(initial)" => Some(oid.clone()),
        _ => git_revision_in(top, git)?,
    };
    let Some(revision) = revision.filter(|revision| is_object_id(revision)) else {
        return Ok((None, false));
    };
    // `ls-files -v` tags an entry H when Git compares it and with another letter when a flag hides it.
    let hidden = flags
        .stdout
        .split(|byte| *byte == 0)
        .any(|entry| entry.first().is_some_and(|tag| *tag != b'H'));
    let unchanged =
        succeeded && head.len() == 1 && lines.iter().all(|line| line.starts_with(b"# "));
    Ok((
        Some(revision),
        unchanged && flags.status.success() && !hidden,
    ))
}

/// `git_revision` returns the commit object id HEAD resolves to at `top`, or `None`.
pub fn git_revision(top: &Path) -> Result<Option<String>, Error> {
    let environ = caller();
    let git = Git {
        environ: &environ,
        limit: GIT_SECONDS,
    };
    git_revision_in(top, &git)
}

fn git_revision_in(top: &Path, git: &Git) -> Result<Option<String>, Error> {
    let output = git.at(
        top,
        &[],
        &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"],
    )?;
    let revision = decoded(&output)?;
    Ok((output.status.success() && is_object_id(&revision)).then_some(revision))
}

/// `byte_lines` splits `data` at each `\n`, `\r` and `\r\n`, each line without its end.
fn byte_lines(data: &[u8]) -> Vec<&[u8]> {
    let mut lines = Vec::new();
    let mut start = 0;
    let mut at = 0;
    while at < data.len() {
        match data[at] {
            b'\n' | b'\r' => {
                lines.push(&data[start..at]);
                at += if data[at] == b'\r' && data.get(at + 1) == Some(&b'\n') {
                    2
                } else {
                    1
                };
                start = at;
            }
            _ => at += 1,
        }
    }
    if start < data.len() {
        lines.push(&data[start..]);
    }
    lines
}

/// `begin` and the later actions of `record` read time and invocation ids through `Clock`.
pub trait Clock {
    /// `monotonic` returns the host's monotonic clock reading in seconds.
    fn monotonic(&self) -> io::Result<f64>;
    /// `time` returns the host's real-time clock reading in seconds since the Unix epoch.
    fn time(&self) -> io::Result<f64>;
    /// `invocation` returns a new run's id as 32 lowercase hexadecimal digits.
    fn invocation(&self) -> io::Result<String>;
}

/// `HostClock` reads the host's `CLOCK_MONOTONIC`, whose readings separate processes compare, and the
/// wall clock, and draws version 4 UUIDs from `/dev/urandom`.
pub struct HostClock;

impl Clock for HostClock {
    fn monotonic(&self) -> io::Result<f64> {
        monotonic_seconds(crate::hardware_host::System.monotonic_ns()?)
    }

    fn time(&self) -> io::Result<f64> {
        Ok(crate::host_stop::System.wall())
    }

    fn invocation(&self) -> io::Result<String> {
        let path = Path::new("/dev/urandom");
        let mut source = fs::File::open(path).map_err(|error| path_error(path, error))?;
        uuid_from(&mut source).map_err(|error| path_error(path, error))
    }
}

/// `monotonic_seconds` converts a count of nanoseconds to seconds as [`fis_controller::seconds`]
/// does, and refuses a count past `i64::MAX`, the range of a signed 64-bit nanosecond clock.
///
/// [`fis_controller::seconds`]: crate::fis_controller::seconds
fn monotonic_seconds(nanoseconds: u64) -> io::Result<f64> {
    if i64::try_from(nanoseconds).is_err() {
        return Err(io::Error::other(
            "the clock reads more nanoseconds than an i64 holds",
        ));
    }
    Ok(crate::fis_controller::seconds(nanoseconds))
}

/// `uuid_from` reads 16 bytes from `source`, retrying partial reads, and returns a version 4 UUID in
/// 32 lowercase hexadecimal digits.
fn uuid_from(source: &mut dyn Read) -> io::Result<String> {
    let mut bytes = [0u8; 16];
    source.read_exact(&mut bytes)?;
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Ok(crate::python::hex(&bytes))
}

fn path_error(path: &Path, error: io::Error) -> io::Error {
    io::Error::new(error.kind(), PathError::new(path, error))
}

/// `Action` is the action of one `record` command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Begin,
    Remaining,
    Batch,
    Timeout,
    Complete,
}

impl Action {
    pub const ALL: [Self; 5] = [
        Self::Begin,
        Self::Remaining,
        Self::Batch,
        Self::Timeout,
        Self::Complete,
    ];

    /// `word` is the action's word on the command line, one of [`ACTIONS`](super::ACTIONS).
    pub fn word(self) -> &'static str {
        match self {
            Self::Begin => "begin",
            Self::Remaining => "remaining",
            Self::Batch => "batch",
            Self::Timeout => "timeout",
            Self::Complete => "complete",
        }
    }

    pub fn parse(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|action| action.word() == word)
    }
}

/// `Record` holds one `record` command's action and the text of each option it gave, `None` for an
/// option it left out.
pub struct Record<'a> {
    pub action: Action,
    pub profile: Option<&'a str>,
    pub evidence: &'a Path,
    pub workers: Option<&'a str>,
    pub cap: Option<&'a str>,
    pub total: Option<&'a str>,
    pub index: Option<&'a str>,
    pub start: Option<&'a str>,
}

/// `record_run` applies `record.action` to [`RUN_RECORD`] in `record.evidence`, with the declaration
/// and the checkout at `top`, reading every time from `clock` and writing what `remaining` prints to
/// `out`.
#[cfg(target_os = "linux")]
pub fn record_run(
    top: &Path,
    record: &Record,
    clock: &dyn Clock,
    out: &mut dyn Write,
) -> Result<(), Error> {
    record_in(top, record, clock, out, &caller())
}

#[cfg(target_os = "linux")]
fn record_in(
    top: &Path,
    record: &Record,
    clock: &dyn Clock,
    out: &mut dyn Write,
    environ: &Environ,
) -> Result<(), Error> {
    let evidence = Evidence::new(record.evidence);
    let git = Git {
        environ,
        limit: GIT_SECONDS,
    };
    if record.action == Action::Begin {
        return begin(top, record, clock, &git);
    }
    let mut object = match evidence.json(RUN_RECORD)? {
        Value::Object(object) => object,
        _ => Object::new(),
    };
    let expected = declaration(top)?;
    let profile = match object.get("profile") {
        Some(Value::String(profile)) => profile
            .to_str()
            .filter(|profile| expected.profiles.contains_key(*profile))
            .map(str::to_owned),
        _ => None,
    };
    let Some(profile) = profile else {
        return Err(failure(format!(
            "{RUN_RECORD} is not a run record the lane began"
        )));
    };
    let count = batches(&expected, Some(&profile))?.len();
    let recorded = check_object(&object, count)?;
    let sampled = instant(object.get("clock")).unwrap_or_default();
    let elapsed = clock.monotonic().map_err(Error::Os)? - sampled;
    if elapsed < 0.0 {
        return Err(failure(format!(
            "{RUN_RECORD} records the clock sample {}, which is later than this host's monotonic clock",
            repr_float(sampled)
        )));
    }
    if record.action == Action::Remaining {
        return remaining(&Value::Object(object), elapsed, out);
    }
    let present = |key: &str| {
        object
            .get(key)
            .ok_or_else(|| Error::Key(Text::from(key).repr()))
    };
    let timed_out = !matches!(present("timeout")?, Value::Null);
    let complete = present("complete")? == &Value::Bool(true);
    let follows = |index: &Integer| match record.action {
        Action::Batch => *index == Integer::from(recorded + 1),
        _ => *index == Integer::from(recorded) || *index == Integer::from(recorded + 1),
    };
    let index = match record.action {
        Action::Batch | Action::Timeout => {
            let given = whole(record.index, "--index", &Integer::from(1u64), None)?;
            if given > Integer::from(count) || !follows(&given) || complete || timed_out {
                return Err(failure(format!(
                    "record {} --index {given} does not follow the {recorded} recorded of {count} batches{}{}",
                    record.action.word(),
                    if timed_out {
                        " beside a recorded timeout"
                    } else {
                        ""
                    },
                    if complete { " of a complete run" } else { "" }
                )));
            }
            given
                .to_string()
                .parse::<usize>()
                .map_err(|error| Error::Value(error.to_string()))?
        }
        Action::Begin | Action::Remaining | Action::Complete => 0,
    };
    match record.action {
        Action::Batch => {
            let entry = batch_entry(top, &evidence, record, &git, count, index, elapsed)?;
            if let Some(Value::Array(entries)) = object.get_mut("runs") {
                entries.push(Value::Object(entry));
            }
        }
        Action::Timeout => object.insert("timeout", Value::Integer(Integer::from(index))),
        Action::Complete => {
            object.insert("complete", Value::Bool(recorded == count && !timed_out));
        }
        Action::Begin | Action::Remaining => {}
    }
    let run = Value::Object(object);
    check_record(&run, count)?;
    let mut codes = recorded_codes(&evidence, &run, count)?;
    if record.action == Action::Batch {
        codes.truncate(recorded);
        codes.push(None);
    }
    check_stop(&run, &codes, &profile, count)?;
    write_run(record.evidence, &run)
}

#[cfg(target_os = "linux")]
fn begin(top: &Path, record: &Record, clock: &dyn Clock, git: &Git) -> Result<(), Error> {
    let workers = whole(
        record.workers,
        "--workers",
        &Integer::from(2u64),
        Some(WORKERS),
    )?;
    let total = whole(record.total, "--total", &Integer::from(1u64), None)?;
    let cap = match record.cap {
        Some(cap) if !cap.is_empty() => Value::Integer(whole(Some(cap), "--cap", &workers, None)?),
        _ => Value::Null,
    };
    let count = batches(&declaration(top)?, record.profile)?.len();
    refresh_in(top, git)?;
    let (revision, clean) = tree_state_in(top, git)?;
    let invocation = clock.invocation().map_err(Error::Os)?;
    let lock = lock_digest(top)?;
    let started = clock.time().map_err(Error::Os)?;
    let sampled = clock.monotonic().map_err(Error::Os)?;
    let mut run = Object::new();
    run.insert("invocation", Value::String(Text::from(invocation)));
    run.insert("profile", optional(record.profile));
    run.insert("revision", optional(revision.as_deref()));
    run.insert("clean", Value::Bool(clean));
    run.insert("lock", optional(lock.as_deref()));
    run.insert("workers", Value::Integer(workers));
    run.insert("cap", cap);
    run.insert("total", Value::Integer(total));
    run.insert("started", Value::Float(started));
    run.insert("clock", Value::Float(sampled));
    run.insert("count", Value::Integer(Integer::from(count)));
    run.insert("runs", Value::Array(Vec::new()));
    run.insert("timeout", Value::Null);
    run.insert("complete", Value::Bool(false));
    let run = Value::Object(run);
    check_record(&run, count)?;
    write_run(record.evidence, &run)
}

/// `batch_entry` builds the entry of batch `index` in a run of `count` batches from the batch's files,
/// the tree state and `record.start`.
#[cfg(target_os = "linux")]
fn batch_entry(
    top: &Path,
    evidence: &Evidence,
    record: &Record,
    git: &Git,
    count: usize,
    index: usize,
    elapsed: f64,
) -> Result<Object, Error> {
    let files = &batch_files(count)[index - 1];
    let argv = match evidence.file(&files.argv)?.as_deref() {
        Some(Entry::File { bytes, .. }) => {
            let path = evidence.path().join(&files.argv);
            let text = crate::rust_text::utf8_decoded(&path, bytes.clone())
                .map_err(|refusal| failure(refusal.to_string()))?;
            Text::from(text).splitlines()
        }
        _ => Vec::new(),
    };
    let start = seconds(record.start, "--start")?;
    let end = rounded(elapsed);
    if rounded(start) > end {
        return Err(failure(format!(
            "record batch --start {} is later than the {} s since begin",
            record.start.unwrap_or_default(),
            repr_float(end)
        )));
    }
    let (revision, clean) = tree_state_in(top, git)?;
    let harnesses = argv
        .windows(2)
        .filter(|pair| pair[0] == "--harness")
        .map(|pair| Value::String(pair[1].clone()))
        .collect();
    let mut digests = Object::new();
    for (kind, name) in KINDS.iter().zip(files.names()) {
        let digest = match evidence.file(name)?.as_deref() {
            Some(Entry::File { sha256, .. }) => Value::String(Text::from(sha256.as_str())),
            _ => Value::Null,
        };
        digests.insert(*kind, digest);
    }
    let mut entry = Object::new();
    entry.insert("index", Value::Integer(Integer::from(index)));
    entry.insert("harnesses", Value::Array(harnesses));
    entry.insert("digests", Value::Object(digests));
    entry.insert("revision", optional(revision.as_deref()));
    entry.insert("clean", Value::Bool(clean));
    entry.insert("lock", optional(lock_digest(top)?.as_deref()));
    entry.insert("start", Value::Float(rounded(start)));
    entry.insert("end", Value::Float(end));
    Ok(entry)
}

/// `remaining` writes `max(0, total - ceil(elapsed))`, then the seconds since `begin` with three
/// decimals, the line the lane reads before it starts a batch.
fn remaining(run: &Value, elapsed: f64, out: &mut dyn Write) -> Result<(), Error> {
    let Value::Integer(total) = member(run, "total")? else {
        return Err(Error::Type("the total is no integer".to_owned()));
    };
    let spent = Integer::from_digits(true, &format!("{:.0}", elapsed.ceil()))
        .ok_or_else(|| Error::Value("the elapsed seconds have too many digits".to_owned()))?;
    let left = Integer::sum([total, &spent])
        .ok_or_else(|| Error::Value("the seconds left have too many digits".to_owned()))?;
    let left = left.max(Integer::from(0u64));
    out.write_all(format!("{left} {elapsed:.3}\n").as_bytes())
        .map_err(Error::Os)
}

fn whole(
    value: Option<&str>,
    name: &str,
    least: &Integer,
    most: Option<u64>,
) -> Result<Integer, Error> {
    let shown = option_repr(value);
    let converted = value
        .and_then(|value| int_text(value).ok())
        .ok_or_else(|| failure(format!("record needs {name} as a number: {shown}")))?;
    if converted < *least || most.is_some_and(|most| converted > Integer::from(most)) {
        let bound = most.map_or_else(
            || format!("at least {least}"),
            |most| format!("{least} to {most}"),
        );
        return Err(failure(format!("record needs {name} of {bound}: {shown}")));
    }
    Ok(converted)
}

fn seconds(value: Option<&str>, name: &str) -> Result<f64, Error> {
    let shown = option_repr(value);
    let converted = value.and_then(|value| {
        let trimmed = value.trim_matches(|code: char| int_space(u32::from(code)));
        let number = float_text(trimmed)?;
        let parsed = number.parse::<f64>().ok()?;
        Some(if number.bytes().any(|byte| byte.is_ascii_digit()) {
            nearest_double(number.strip_prefix('+').unwrap_or(&number))
        } else {
            parsed
        })
    });
    let Some(converted) = converted else {
        return Err(failure(format!("record needs {name} as a number: {shown}")));
    };
    if !converted.is_finite() {
        return Err(failure(format!(
            "record needs {name} as a finite number: {shown}"
        )));
    }
    if converted < 0.0 {
        return Err(failure(format!(
            "record needs {name} of at least 0: {shown}"
        )));
    }
    Ok(converted)
}

fn option_repr(value: Option<&str>) -> String {
    value.map_or_else(|| "None".to_owned(), |value| Text::from(value).repr())
}

/// `float_text` prepares `text` for parsing: it converts each Unicode 13.0 decimal digit to its ASCII
/// digit and drops each underscore that stands between two digits. Any other underscore gives `None`.
fn float_text(text: &str) -> Option<String> {
    let chars: Vec<char> = ascii_digits(text).chars().collect();
    let digit = |at: Option<usize>| {
        at.and_then(|at| chars.get(at))
            .is_some_and(char::is_ascii_digit)
    };
    let mut number = String::with_capacity(chars.len());
    for (at, &c) in chars.iter().enumerate() {
        if c != '_' {
            number.push(c);
        } else if !digit(at.checked_sub(1)) || !digit(Some(at + 1)) {
            return None;
        }
    }
    Some(number)
}

fn rounded(seconds: f64) -> f64 {
    match round(&Value::Float(seconds), 3) {
        Some(Value::Float(rounded)) => rounded,
        _ => seconds,
    }
}

fn lock_digest(top: &Path) -> Result<Option<String>, Error> {
    let path = top.join("Cargo.lock");
    if is_file(&path)? {
        sha256(&path).map(Some)
    } else {
        Ok(None)
    }
}

/// `write_run` replaces the run record whole, so a reader sees the record before or after one action.
#[cfg(target_os = "linux")]
fn write_run(evidence: &Path, run: &Value) -> Result<(), Error> {
    let mut text = indented(run)
        .map_err(|_| Error::Value("Out of range float values are not JSON compliant".to_owned()))?;
    text.push('\n');
    crate::hit_gate::write_receipt(&evidence.join(RUN_RECORD), &text)
        .map_err(|refusal| failure(refusal.to_string()))
}

fn recorded_codes(
    evidence: &Evidence,
    run: &Value,
    count: usize,
) -> Result<Vec<Option<u64>>, Error> {
    let recorded = listed(member(run, "runs")?, "the recorded batches")?.len();
    let mut codes = Vec::with_capacity(recorded);
    for files in batch_files(count).iter().take(recorded) {
        codes.push(match evidence.file(&files.exit)?.as_deref() {
            Some(Entry::File { bytes, .. }) => super::output::exit_status(bytes),
            _ => None,
        });
    }
    Ok(codes)
}

fn failure(reason: String) -> Error {
    Error::Refusal(Refusal::new(Code::ToolFailure, reason))
}

fn os(path: &Path, error: io::Error) -> Error {
    Error::Os(io::Error::new(error.kind(), PathError::new(path, error)))
}

fn is_file(path: &Path) -> Result<bool, Error> {
    crate::ownership::is_file(path)
        .map_err(|error| Error::Os(io::Error::new(error.error().kind(), error)))
}

fn read_bytes(path: &Path) -> Result<Vec<u8>, Error> {
    fs::read(path).map_err(|error| os(path, error))
}

fn taken(evidence: &Evidence, name: &str) -> Result<(Vec<u8>, String), Error> {
    match evidence.take(OsStr::new(name))? {
        Entry::File { bytes, sha256 } => Ok((bytes, sha256)),
        entry => Err(unread(evidence, name, &entry)),
    }
}

fn unread(evidence: &Evidence, name: &str, entry: &Entry) -> Error {
    match entry {
        Entry::Absent => os(
            &evidence.path().join(name),
            io::Error::from_raw_os_error(libc::ENOENT),
        ),
        Entry::Digest { .. } => Error::Runtime(format!("the bytes of {name} were taken")),
        Entry::File { .. } | Entry::Irregular => failure(format!("{name} is no regular file")),
    }
}

fn file_digest(evidence: &Evidence, name: &str) -> Result<String, Error> {
    match &*evidence.entry(OsStr::new(name))? {
        Entry::File { sha256, .. } | Entry::Digest { sha256 } => Ok(sha256.clone()),
        entry => Err(unread(evidence, name, entry)),
    }
}

fn sha256(path: &Path) -> Result<String, Error> {
    read_bytes(path).map(|bytes| hexdigest(&bytes))
}

fn counted(value: &Integer, least: u64) -> bool {
    *value >= Integer::from(least)
}

fn instant(value: Option<&Value>) -> Option<f64> {
    match value {
        Some(Value::Float(seconds)) if seconds.is_finite() && *seconds >= 0.0 => Some(*seconds),
        _ => None,
    }
}

fn optional(text: Option<&str>) -> Value {
    text.map_or(Value::Null, |text| Value::String(Text::from(text)))
}

fn shown(value: Option<&Value>) -> String {
    value.map_or_else(|| "None".to_owned(), repr)
}

fn said(value: Option<&Value>) -> Text {
    value.map_or_else(|| Text::from("None"), str_of)
}

fn code_text(code: Option<u64>) -> String {
    code.map_or_else(|| "None".to_owned(), |code| code.to_string())
}

/// `texts` writes `items` as Python writes a list of texts: `['a', 'b']`.
fn texts(items: impl IntoIterator<Item = Text>) -> String {
    let items: Vec<String> = items.into_iter().map(|item| item.repr()).collect();
    format!("[{}]", items.join(", "))
}

/// `bytes_repr` writes `data` as Python's `repr` writes bytes: `b'...'`, quoted with `"` where the
/// bytes hold `'` and no `"`.
fn bytes_repr(data: &[u8]) -> String {
    let quote = if data.contains(&b'\'') && !data.contains(&b'"') {
        '"'
    } else {
        '\''
    };
    let mut out = format!("b{quote}");
    for &byte in data {
        match byte {
            b'\\' => out.push_str("\\\\"),
            b'\t' => out.push_str("\\t"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            _ if char::from(byte) == quote => {
                out.push('\\');
                out.push(quote);
            }
            0x20..0x7f => out.push(char::from(byte)),
            _ => out.push_str(&format!("\\x{byte:02x}")),
        }
    }
    out.push(quote);
    out
}

#[cfg(test)]
#[path = "run_tests.rs"]
mod tests;
