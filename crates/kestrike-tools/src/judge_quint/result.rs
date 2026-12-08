//! For every Quint command, [`common_checks`] validates a case's result against the runner's view of
//! the case and the raw files below the evidence directory. It returns the log's facts, the recorded
//! seconds and the log's digest. A refusal of [`Code::Mismatch`] exits 1 and one of
//! [`Code::ToolFailure`] exits 2.

use std::io;
use std::path::Path;

use super::readers::{finite, read_below};
use crate::genmc::refusal::{Code, Error, Refusal, tool_failure};
use crate::json::{Integer, Object, Value};
use crate::python::{equal, hexdigest, repr, str_of};
use crate::quint_check::{Case, Command, Expected};
use crate::text::{Text, newlines};

/// `RunnerView` is the caller's interface to the Quint runner for one case. [`common_checks`] calls
/// `command`, `inputs` and `judge`; the remaining methods supply the model constants, whether the case
/// replays committed traces, the replay's trace count and actions, the simulation's sample count and
/// its witnesses. Fallible methods return the runner's value or the error class the runner raises:
/// [`Error::Value`], [`Error::Runtime`], [`Error::Os`] or [`Error::Key`].
pub trait RunnerView {
    /// Returns the case's argv for the Quint executable `quint`, the case directory `directory` and
    /// the Apalache server's `port`, which [`common_checks`] passes as `Some` for a TLC case and as
    /// `None` for every other case.
    fn command(
        &self,
        case: &Case,
        quint: &Path,
        directory: &Path,
        port: Option<u16>,
    ) -> Result<Vec<Text>, Error>;

    /// Returns each checked text as a `(file name, text)` pair, in the runner's order, each name once.
    fn inputs(&self, case: &Case) -> Result<Vec<(String, String)>, Error>;

    /// Returns the facts of the raw log `log` of a run that exited with `returncode`; `log` is the
    /// UTF-8 text of `quint.log` with each CR LF and CR read as LF. It returns [`Error::Runtime`] for a
    /// log and status that show no completed run reaching the case's declared outcome, since
    /// [`common_checks`] checks of the status only that it is an integer, zero exactly for `ok`.
    fn judge(&self, case: &Case, log: &str, returncode: &Integer) -> Result<Object, Error>;

    /// Returns the model constants the case runs under.
    fn constants(&self, case: &Case) -> Result<Object, Error>;

    /// Returns whether the case replays committed traces.
    fn replays(&self, case: &Case) -> Result<bool, Error>;

    /// Returns the number of traces the Connect replay runs.
    fn replay_traces(&self) -> u64;

    /// Returns the actions every Connect replay reaches.
    fn replay_actions(&self) -> Vec<String>;

    /// Returns the number of traces a simulation samples, in the runner's decimal text.
    fn samples(&self) -> String;

    /// Returns the witnesses a simulation reports.
    fn witnesses(&self) -> Vec<String>;
}

/// On success, [`common_checks`] returns the log's facts, the recorded `seconds` and the lowercase
/// hexadecimal SHA-256 of the text [`RunnerView::judge`] receives.
#[derive(Clone, Debug, PartialEq)]
pub struct Checked {
    facts: Object,
    seconds: Value,
    digest: String,
}

impl Checked {
    pub fn facts(&self) -> &Object {
        &self.facts
    }

    pub fn seconds(&self) -> &Value {
        &self.seconds
    }

    pub fn digest(&self) -> &str {
        &self.digest
    }
}

const ABSENT: &Value = &Value::Null;

fn words(expected: Expected) -> &'static str {
    match expected {
        Expected::Ok => "ok",
        Expected::Violation => "violation",
    }
}

fn mismatch(reason: String) -> Error {
    Error::Refusal(Refusal::new(Code::Mismatch, reason))
}

/// `common_checks` checks `result`, the results record's object for `case`, whose files stand in
/// `evidence/below`, where `evidence` is the evidence's resolved `quint` directory and `below` the
/// case's name; `quint` and `producer` are the Quint path and the case directory its command
/// names, and `shard` marks a shard's evidence. The caller selects `result` by `case`'s name and names
/// the case's directories by that name. `common_checks` reads each retained input and `quint.log` once
/// through [`read_below`], which rejects a link at any component of `below/<file>`, a non-regular
/// file and a file above its size limit.
///
/// # Errors
///
/// It returns the first of these, in order: a mismatch for a TLC case's port other than an integer
/// from 1 through 65,535, or for a non-null port of another case, where a missing port counts as
/// null; a mismatch where `expected` differs from the case's `ok` or `violation`, then where
/// `command` differs from the view's `argv[1..]`; a mismatch for an exit status that is no integer,
/// or zero for a violation or nonzero for a pass; the tool failure `<name>: <text>` for the view's
/// [`Error::Value`] at `inputs`, and a tool failure for `inputs` other than the SHA-256 of each text
/// by its name; for a shard, a tool failure for a link at the case's directory, an input or
/// `quint.log`; the tool failure `<name> retains no <file>: <words>` for a failed read of an input,
/// and a tool failure for bytes other than its text; the mismatch `<name>: raw evidence refused:
/// <words>` for a failed read of `quint.log`, and for the view's [`Error::Runtime`] or [`Error::Os`]
/// at `judge`; a mismatch for a fact unequal, by [`equal`], to the result's member of its name; and
/// the tool failure `malformed evidence: <name> records <seconds> seconds, ...` for seconds
/// [`finite`] refuses. Invalid UTF-8 in `quint.log` yields [`Error::Value`], and so do a path
/// containing a NUL and a name of `inputs` that is no relative path of plain names. A failed
/// reservation of a read's buffer is [`Error::Os`] of kind [`io::ErrorKind::OutOfMemory`] with no
/// system error code; every other error of a read that is no [`Error::Value`], a leased file's
/// `EWOULDBLOCK` among them, takes
/// the prefix `<name> retains no <file>: ` for an input or `<name>: raw evidence refused: ` for
/// `quint.log`. A lookup of a shard's entry that fails with an error other than `ENOENT`,
/// `ENOTDIR`, `EBADF`, `ELOOP` or a NUL's refusal yields [`Error::Os`]. `common_checks` propagates
/// all other view errors unchanged.
#[allow(clippy::too_many_arguments)]
pub fn common_checks(
    view: &impl RunnerView,
    case: &Case,
    result: &Object,
    evidence: &Path,
    below: &Path,
    quint: &Path,
    producer: &Path,
    shard: bool,
) -> Result<Checked, Error> {
    let fields = case.fields();
    let name = fields.name.as_str();
    let member = |key: &str| result.get(key).unwrap_or(ABSENT);
    let port = match (fields.command, member("port")) {
        (Command::Tlc, Value::Integer(number)) => number
            .to_string()
            .parse::<u16>()
            .ok()
            .filter(|port| *port > 0)
            .map(Some),
        (Command::Tlc, _) => None,
        (_, Value::Null) => Some(None),
        _ => None,
    };
    let Some(port) = port else {
        return Err(mismatch(format!(
            "{name} names port {}; a TLC case requires its own integer port; other cases require none",
            repr(member("port"))
        )));
    };
    let declared = Text::from(words(fields.expected));
    let ran = || {
        mismatch(format!(
            "{name} ran {} for {}, declared {}",
            str_of(member("command")),
            repr(member("expected")),
            declared.repr()
        ))
    };
    if !equal(member("expected"), &Value::String(declared.clone())) {
        return Err(ran());
    }
    let argv = view.command(case, quint, producer, port)?;
    let ran_argv = Value::Array(argv.into_iter().skip(1).map(Value::String).collect());
    if !equal(member("command"), &ran_argv) {
        return Err(ran());
    }
    let Value::Integer(returncode) = member("returncode") else {
        return Err(mismatch(format!(
            "{name} records exit status {}, not an integer",
            repr(member("returncode"))
        )));
    };
    if (*returncode == Integer::from(0u64)) != (fields.expected == Expected::Ok) {
        return Err(mismatch(format!(
            "{name} exited {returncode} for a declared {}",
            declared.repr()
        )));
    }
    let texts = view.inputs(case).map_err(|error| match error {
        Error::Value(text) => tool_failure(format!("{name}: {text}")),
        other => other,
    })?;
    let mut digests = Object::new();
    for (file, text) in &texts {
        digests.insert(
            file.as_str(),
            Value::String(hexdigest(text.as_bytes()).into()),
        );
    }
    if !equal(member("inputs"), &Value::Object(digests)) {
        return Err(tool_failure(format!(
            "{name} checked a model or an instance other than the runner's"
        )));
    }
    let directory = evidence.join(below);
    if shard {
        let files = texts.iter().map(|(file, _)| file.as_str());
        for path in std::iter::once(directory.clone())
            .chain(files.chain(["quint.log"]).map(|file| directory.join(file)))
        {
            if crate::ownership::is_link(&path).map_err(|error| Error::Os(error.into_error()))? {
                return Err(tool_failure(format!(
                    "{name}: a case artifact contains a symbolic link"
                )));
            }
        }
    }
    for (file, text) in &texts {
        let read = read_below(evidence, &below.join(file)).map_err(|error| {
            if returned(&error) {
                error
            } else {
                tool_failure(format!("{name} retains no {file}: {error}"))
            }
        })?;
        if read.bytes() != text.as_bytes() {
            return Err(tool_failure(format!(
                "{name}: executed input differs from the declared instance"
            )));
        }
    }
    let refused = |error: &Error| mismatch(format!("{name}: raw evidence refused: {error}"));
    let read = match read_below(evidence, &below.join("quint.log")) {
        Ok(read) => read,
        Err(error) if returned(&error) => return Err(error),
        Err(error) => return Err(refused(&error)),
    };
    let log =
        String::from_utf8(read.into_bytes()).map_err(|error| Error::Value(error.to_string()))?;
    let log = newlines(log);
    let facts = match view.judge(case, &log, returncode) {
        Ok(facts) => facts,
        Err(error @ (Error::Runtime(_) | Error::Os(_))) => return Err(refused(&error)),
        Err(error) => return Err(error),
    };
    let digest = hexdigest(log.as_bytes());
    if facts
        .iter()
        .any(|(key, fact)| !equal(result.get_text(key).unwrap_or(ABSENT), fact))
    {
        return Err(mismatch(format!(
            "{name}: summary differs from raw evidence"
        )));
    }
    let seconds = member("seconds");
    if !finite(seconds) {
        return Err(tool_failure(format!(
            "malformed evidence: {name} records {} seconds, not a finite count at or above zero",
            repr(seconds)
        )));
    }
    Ok(Checked {
        facts,
        seconds: seconds.clone(),
        digest,
    })
}

/// `returned` holds for the errors of [`read_below`] that [`common_checks`] returns unwrapped:
/// [`Error::Value`], and a failed reservation, which carries no system error code.
fn returned(error: &Error) -> bool {
    match error {
        Error::Value(_) => true,
        Error::Os(error) => {
            error.kind() == io::ErrorKind::OutOfMemory && error.raw_os_error().is_none()
        }
        _ => false,
    }
}
