//! For every Quint command, [`common_checks`] validates a case's result against the runner's view of
//! the case and the raw files below the evidence directory. It returns the log's facts, the recorded
//! seconds and the log's digest. [`check_result`] runs those checks and then the checks of the case's
//! kind: a replay of committed traces, the Connect replay, a simulation, a TLC check or a typecheck.
//! It returns the bounds a credited case reports with the log's digest. A refusal of
//! [`Code::Mismatch`] exits 1 and one of [`Code::ToolFailure`] exits 2.
//!
//! [`check_result`] returns [`Error::Type`] for a member read from a value that is no object, for
//! an action count that is no number, for witnessed names that cannot be iterated or sorted, and for
//! a `states` fact that is a number, a boolean or null. It reads the view's sample count with
//! [`int`] behind [`ascii_digits`], so a count in other decimal digits, such as fullwidth `４００`,
//! reads as its value.

use std::io;
use std::path::Path;

use super::readers::{finite, read_below};
use crate::genmc::refusal::{self, Code, Error, Refusal, listed, lookup, tool_failure, unordered};
use crate::json::{Integer, Object, Value};
use crate::judge_tlc::{BANNER, DeclaredJar};
use crate::python::{ascii_digits, equal, hexdigest, int, less, repr, sorted, str_of, truthy};
use crate::quint_check::{Case, Command, Expected, on_path, ran_staged};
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

    /// Returns the member of the case's bounds that states what the case ran under, with its name: `constants` and
    /// [`RunnerView::constants`], unless the runner states the case otherwise.
    fn stated(&self, case: &Case) -> Result<(&'static str, Object), Error> {
        Ok(("constants", self.constants(case)?))
    }

    /// Returns what the TLC registry declares for the TLA+ tools jar, from one read a judgment.
    fn tools_jar(&self) -> Result<DeclaredJar, Error> {
        Err(tool_failure("the view declares no TLA+ tools jar".into()))
    }

    /// Returns the SHA-256 of the bytes that the same read gave, which can hold no valid declaration.
    fn tools_registry(&self) -> Result<String, Error> {
        Err(tool_failure("the view reads no TLC registry".into()))
    }

    /// Returns whether the case replays committed traces.
    fn replays(&self, case: &Case) -> Result<bool, Error>;

    /// Returns the number of traces the Connect replay runs.
    fn replay_traces(&self) -> u64;

    /// Returns the actions every Connect replay reaches.
    fn replay_actions(&self) -> Result<Vec<String>, Error>;

    /// Returns the number of traces a simulation samples, in the runner's decimal text.
    fn samples(&self) -> String;

    /// Returns the witnesses a simulation reports.
    fn witnesses(&self) -> Result<Vec<String>, Error>;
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

/// The bounds a credited case reports, with the lowercase hexadecimal SHA-256 of the text
/// [`RunnerView::judge`] receives.
#[derive(Clone, Debug, PartialEq)]
pub struct Credited {
    bounds: Object,
    digest: String,
}

impl Credited {
    pub fn bounds(&self) -> &Object {
        &self.bounds
    }

    pub fn digest(&self) -> &str {
        &self.digest
    }
}

const ABSENT: &Value = &Value::Null;

/// The most characters of another version's line that a refusal states.
const PIECE: usize = 100;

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
/// `command` differs from the view's `argv[1..]`; for a replay and for a TLC case with a temporal property, whose runner
/// puts `bin` of `producer` ahead on the `PATH`, the mismatch of [`on_path`]; a mismatch for an exit status that is no integer,
/// or zero for a violation or nonzero for a pass; an error of [`RunnerView::tools_jar`] for a case with a
/// temporal property, and the tool failure `<name> ran under the TLA+ tools jar <digest>, declared
/// <digest>` where the result's `tools_jar` differs from it, or from null for another case; the tool
/// failure `<name>: <text>` for the view's
/// [`Error::Value`] at `inputs`, and a tool failure for `inputs` other than the SHA-256 of each text
/// by its name; for a shard, a tool failure for a link at the case's directory, an input or
/// `quint.log`; the tool failure `<name> retains no <file>: <words>` for a failed read of an input,
/// and a tool failure for bytes other than its text; the mismatch `<name>: raw evidence refused:
/// <words>` for a failed read of `quint.log`, and for the view's [`Error::Runtime`] or [`Error::Os`]
/// at `judge`; for a case with a temporal property, the tool failure `<name>: quint.log holds <line>,
/// declared <banner>` for the first line that holds [`BANNER`] and is another than the declared one,
/// stated from [`BANNER`] on in at most [`PIECE`] characters, or for a log with no such line; the mismatch
/// of [`ran_staged`] for the control of a regeneration whose log gives another model than the staged one; a
/// mismatch for a fact unequal, by [`equal`], to the result's member of its name;
/// and the tool failure `malformed evidence: <name> records <seconds> seconds, ...` for seconds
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
    if fields.command == Command::Replay || fields.checks_temporal() {
        on_path(producer).map_err(|reason| mismatch(format!("{name}: {reason}")))?;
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
    // The member names the jar that the runner chose. The banner in the case's log is what the TLC that ran
    // printed, and it is held below.
    let declared_jar = fields.temporal().map(|_| view.tools_jar()).transpose()?;
    let jar = declared_jar
        .as_ref()
        .map_or(Value::Null, |jar| Value::String(jar.sha256.as_str().into()));
    if !equal(member("tools_jar"), &jar) {
        return Err(tool_failure(format!(
            "{name} ran under the TLA+ tools jar {}, declared {}",
            repr(member("tools_jar")),
            repr(&jar)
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
    if !equal(member("inputs"), &Value::Object(digests.clone())) {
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
    if let Some(jar) = &declared_jar {
        let mut lines = log.lines().filter(|line| line.contains(BANNER)).peekable();
        let named = lines.peek().is_some();
        let other = lines.find(|line| *line != jar.banner);
        if !named || other.is_some() {
            let found = other.map_or("no line of a TLC version".to_owned(), |line| {
                let from = line.find(BANNER).unwrap_or_default();
                let piece: String = line[from..].chars().take(PIECE).collect();
                Text::from(piece).repr().to_string()
            });
            return Err(tool_failure(format!(
                "{name}: quint.log holds {found}, declared {}",
                Text::from(jar.banner.as_str()).repr()
            )));
        }
    }
    let digest = hexdigest(log.as_bytes());
    ran_staged(case, &facts, &digests).map_err(mismatch)?;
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

/// `check_result` runs [`common_checks`] on `result` and then the checks of the case's kind. `pin`
/// is the case's entry of the registry's `cases` map, or `None` for a judgment that leaves the map
/// out; the other arguments are those of [`common_checks`]. The bounds open with `command`, the
/// case's command word, `seconds` and the member of [`RunnerView::stated`], which is `constants` unless the
/// runner states the case otherwise, and the kind adds its members in this order:
///
/// - a case that replays committed traces, by [`RunnerView::replays`]: `traces` and `actions`, or for one that declares a
///   violation, the control of a regeneration, `model_sha256`, the digest of the model that its log says Quint read;
/// - the Connect replay: `traces`, `actions`, `longest` and `per_action`;
/// - a simulation: `traces`, `lengths` and `witnessed`;
/// - a TLC case: `distinct`, the second item of the fact `states`, `depth`, null where the result
///   has none, `trace` for a violation and `lasso` for a case that requires a loop;
/// - a typecheck returns the opening members `command`, `seconds` and `constants`.
///
/// After the opening members, the bounds take `distinct` from the fact `states`, default a missing `depth`
/// to null, and copy the remaining values from `result` as they stand; a `per_action` or
/// `witnessed` that [`truthy`] holds false is an empty object in the checks and in the bounds.
///
/// # Errors
///
/// It returns the first of these, in order: an error of [`common_checks`]; an error of
/// [`RunnerView::stated`]; the mismatch `<name>: result trace bounds differ from the declaration` where that member is
/// `trace_bounds` and the result's own is absent or unequal or stands beside `constants`; an error of
/// [`RunnerView::replays`]; then by kind.
///
/// A replay of committed traces: [`Error::Key`] for a result without `traces`, then without `actions`, or without
/// `model_sha256` for the control.
///
/// The Connect replay: the mismatch `<name> replayed <traces> traces of <actions> actions reaching
/// <per_action>, declared <count> traces reaching every action`, each value as [`str_of`] writes
/// it, unless `traces` equals [`RunnerView::replay_traces`], [`truthy`] holds `longest`, `actions`
/// is above that count, where an `actions` that [`truthy`] holds false counts as 0, and `per_action`
/// holds for each of [`RunnerView::replay_actions`] a value other than 0 by [`equal`]. The four
/// conditions short-circuit in the listed order. [`Error::Type`] for an `actions` that [`less`]
/// cannot order with the count, and for a `per_action` that is no object.
///
/// A simulation: [`Error::Value`] for a [`RunnerView::samples`] that [`int`] refuses; the mismatch
/// `<name> records <traces> traces or other witnesses` unless `traces` equals the sample count and
/// the sorted names from `witnessed` match the sorted names from [`RunnerView::witnesses`];
/// [`Error::Type`] for a `witnessed` that is a number or a boolean, or whose items [`sorted`] cannot
/// order; [`Error::Key`] for a result without `lengths` or `lengths` without `average`, and
/// [`Error::Type`] for `lengths` that are no object; and the tool failure `malformed evidence:
/// <name> records an average trace length of <average>, not a finite number at or above zero` for
/// an average [`finite`] refuses, written by [`repr`].
///
/// A TLC case: [`Error::Key`] for facts without `states` or `states` that are an object,
/// [`Error::Index`] for an array or a text of fewer than two items, and [`Error::Type`] for a
/// number, a boolean or null; a text gives its second code point. Then, for a passing case with a
/// `pin`, [`Error::Key`] for a pin without `distinct`, and the mismatch `<name>'s quint.log records
/// <distinct> distinct states, the registry pins <count>` unless the two are equal. Then, for a
/// violation, the mismatch `<name> records no counterexample` for a `trace` that [`truthy`] holds
/// false. Then the mismatch `<name> lacks the broken variant's loop` where the case requires a loop
/// and [`truthy`] holds the result's `lasso` false, and `<name> adds the broken variant's loop`
/// where the case requires none and [`truthy`] holds it.
#[allow(clippy::too_many_arguments)]
pub fn check_result(
    view: &impl RunnerView,
    case: &Case,
    result: &Object,
    evidence: &Path,
    below: &Path,
    quint: &Path,
    pin: Option<&Object>,
    producer: &Path,
    shard: bool,
) -> Result<Credited, Error> {
    let Checked {
        facts,
        seconds,
        digest,
    } = common_checks(view, case, result, evidence, below, quint, producer, shard)?;
    let fields = case.fields();
    let name = fields.name.as_str();
    let mut bounds = Object::new();
    let command = fields.command.name();
    bounds.insert("command", Value::String(command.into()));
    bounds.insert("seconds", seconds);
    let (member, stated) = view.stated(case)?;
    let stated = Value::Object(stated);
    if member == "trace_bounds" {
        let agrees = equal(result.get(member).unwrap_or(ABSENT), &stated);
        if !agrees || result.get("constants").is_some() {
            return Err(mismatch(format!(
                "{name}: result trace bounds differ from the declaration"
            )));
        }
    }
    bounds.insert(member, stated);
    if view.replays(case)? {
        let keys = match fields.expected {
            Expected::Ok => &["traces", "actions"][..],
            Expected::Violation => &["model_sha256"],
        };
        join(&mut bounds, result, keys)?;
    } else {
        match fields.command {
            Command::Replay => connect_replay(view, name, result, &mut bounds)?,
            Command::Simulate => simulation(view, name, result, &mut bounds)?,
            Command::Tlc => model_check(case, result, &facts, pin, &mut bounds)?,
            Command::Typecheck => {}
        }
    }
    Ok(Credited { bounds, digest })
}

fn subscript<'v>(object: &'v Object, key: &str) -> Result<&'v Value, Error> {
    object
        .get(key)
        .ok_or_else(|| Error::Key(Text::from(key).repr()))
}

fn join(bounds: &mut Object, result: &Object, keys: &[&str]) -> Result<(), Error> {
    for key in keys {
        bounds.insert(*key, subscript(result, key)?.clone());
    }
    Ok(())
}

fn or<'v>(value: &'v Value, other: &'v Value) -> &'v Value {
    if truthy(value) { value } else { other }
}

fn connect_replay(
    view: &impl RunnerView,
    name: &str,
    result: &Object,
    bounds: &mut Object,
) -> Result<(), Error> {
    let stated = |key: &str| result.get(key).unwrap_or(ABSENT);
    let empty = Value::Object(Object::new());
    let zero = Value::Integer(Integer::from(0u64));
    let per_action = or(stated("per_action"), &empty);
    let declared = view.replay_traces();
    let count = Value::Integer(Integer::from(declared));
    let short = || -> Result<bool, Error> {
        if !equal(stated("traces"), &count) || !truthy(stated("longest")) {
            return Ok(true);
        }
        let actions = or(stated("actions"), &zero);
        let below = less(actions, &count).ok_or_else(|| {
            Error::Type(format!("{} and {declared} have no order", repr(actions)))
        })?;
        if below || equal(actions, &count) {
            return Ok(true);
        }
        for action in view.replay_actions()? {
            if equal(lookup(per_action, &action)?.unwrap_or(&zero), &zero) {
                return Ok(true);
            }
        }
        Ok(false)
    };
    if short()? {
        return Err(mismatch(format!(
            "{name} replayed {} traces of {} actions reaching {}, declared {declared} traces reaching \
             every action",
            str_of(stated("traces")),
            str_of(stated("actions")),
            str_of(per_action)
        )));
    }
    join(bounds, result, &["traces", "actions", "longest"])?;
    bounds.insert("per_action", per_action.clone());
    Ok(())
}

pub(super) fn named(
    witnessed: &Value,
    declared: impl FnOnce() -> Result<Vec<String>, Error>,
) -> Result<bool, Error> {
    let found = listed(witnessed, "witnessed")?;
    let mut declared = declared()?;
    declared.sort_unstable();
    let texts: Option<Vec<&Text>> = found
        .iter()
        .map(|item| match item {
            Value::String(text) => Some(text),
            _ => None,
        })
        .collect();
    if let Some(mut texts) = texts {
        if texts.len() != declared.len() {
            return Ok(false);
        }
        texts.sort_unstable();
        let agree = |(text, name): (&Text, &String)| *text == name.as_str();
        return Ok(texts.into_iter().zip(&declared).all(agree));
    }
    let found = sorted(found.iter().collect()).map_err(|pair| unordered("witnessed", &pair))?;
    Ok(found.len() == declared.len()
        && found
            .iter()
            .zip(&declared)
            .all(|(found, name)| matches!(found, Value::String(text) if *text == name.as_str())))
}

fn simulation(
    view: &impl RunnerView,
    name: &str,
    result: &Object,
    bounds: &mut Object,
) -> Result<(), Error> {
    let stated = |key: &str| result.get(key).unwrap_or(ABSENT);
    let empty = Value::Object(Object::new());
    let witnessed = or(stated("witnessed"), &empty);
    let counted = view.samples();
    let read = |digits: &str| int(&Value::String(digits.into()));
    let samples = read(&ascii_digits(&counted))
        .or_else(|_| read(&counted))
        .map_err(Error::Value)?;
    let names = || named(witnessed, || view.witnesses());
    if !equal(stated("traces"), &Value::Integer(samples)) || !names()? {
        return Err(mismatch(format!(
            "{name} records {} traces or other witnesses",
            str_of(stated("traces"))
        )));
    }
    let average = refusal::member(subscript(result, "lengths")?, "average")?;
    if !finite(average) {
        return Err(tool_failure(format!(
            "malformed evidence: {name} records an average trace length of {}, not a finite number at \
             or above zero",
            repr(average)
        )));
    }
    join(bounds, result, &["traces"])?;
    bounds.insert("lengths", stated("lengths").clone());
    bounds.insert("witnessed", witnessed.clone());
    Ok(())
}

fn model_check(
    case: &Case,
    result: &Object,
    facts: &Object,
    pin: Option<&Object>,
    bounds: &mut Object,
) -> Result<(), Error> {
    let fields = case.fields();
    let name = fields.name.as_str();
    let stated = |key: &str| result.get(key).unwrap_or(ABSENT);
    let distinct = match subscript(facts, "states")? {
        Value::Array(items) => items
            .get(1)
            .cloned()
            .ok_or_else(|| Error::Index("list index out of range".to_owned()))?,
        Value::String(text) => {
            let code = text
                .code_points()
                .nth(1)
                .ok_or_else(|| Error::Index("string index out of range".to_owned()))?;
            Value::String(Text::from_code_points([code]).expect("a code point of a text"))
        }
        Value::Object(_) => return Err(Error::Key("1".to_owned())),
        _ => {
            return Err(Error::Type(
                "the item 1 of a value that is no array, object or text".to_owned(),
            ));
        }
    };
    let passing = fields.expected == Expected::Ok;
    if let Some(pin) = pin.filter(|_| passing) {
        let pinned = subscript(pin, "distinct")?;
        if !equal(&distinct, pinned) {
            return Err(mismatch(format!(
                "{name}'s quint.log records {} distinct states, the registry pins {}",
                str_of(&distinct),
                str_of(pinned)
            )));
        }
    }
    bounds.insert("distinct", distinct);
    bounds.insert("depth", stated("depth").clone());
    if !passing {
        if !truthy(stated("trace")) {
            return Err(mismatch(format!("{name} records no counterexample")));
        }
        join(bounds, result, &["trace"])?;
    }
    if fields.lasso != truthy(stated("lasso")) {
        let verb = if fields.lasso { "lacks" } else { "adds" };
        return Err(mismatch(format!("{name} {verb} the broken variant's loop")));
    }
    if fields.lasso {
        join(bounds, result, &["lasso"])?;
    }
    Ok(())
}
