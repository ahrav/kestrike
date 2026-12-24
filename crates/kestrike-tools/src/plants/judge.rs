//! The lane decides whether to credit a plant run's score by checking it against the checkout's
//! `HEAD`, the store's records, the run's exit and the record each proof rerun's helper wrote under
//! the run's work directory.
//!
//! [`judgment`] takes a parsed score and reads each rerun's record once through
//! [`proof_log::read`]: the digest, the JSON and every member it compares come from the bytes of
//! that one read. The score names each record and its digest, and the run that wrote the score
//! started the helpers that wrote the records, so a credit shows that the score agrees with the
//! records and leaves a run that writes false records undetected.

use std::ffi::OsString;
use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use super::files::strerror;
use super::prepare::checkout;
use super::proof::PACKAGE;
use super::proof_log::{self, HEAD_LABEL, PLANT_LABEL, RECORD};
use super::stop::Stop;
use super::store::load_plants;
use crate::args::{Kind, Opt, Parsed, Prefixes, Reader, any, integer, integer_check};
use crate::environ::Environ;
use crate::json::{self, Integer, Object, Value};
use crate::python;
use crate::text::{Text, text};

const TOOL: &str = "plant-runner judge";
const USAGE: &str = "usage: plant-runner judge [-h] --score PATH --work DIR --runner-exit CODE \
                     --workers N [--summary PATH] [--plant ID]";

const fn value(names: &'static [&'static str], required: bool, check: crate::args::Check) -> Opt {
    Opt {
        names,
        kind: Kind::Value { required, check },
    }
}

const TABLE: [Opt; 7] = [
    Opt {
        names: &["-h", "--help"],
        kind: Kind::Help,
    },
    value(&["--score"], true, any),
    value(&["--work"], true, any),
    value(&["--runner-exit"], true, integer_check),
    value(&["--workers"], true, any),
    value(&["--summary"], false, any),
    Opt {
        names: &["--plant"],
        kind: Kind::Repeated { check: any },
    },
];

struct Options {
    score: OsString,
    work: OsString,
    code: Integer,
    workers: Text,
    summary: Option<OsString>,
    /// The `--plant` values, each once, in the order the command line first names them.
    plants: Vec<Text>,
}

fn parse(args: &[OsString]) -> Parsed<Options> {
    let help = format!("{USAGE}\n\n{}", include_str!("judge.md"));
    let reader = Reader::new(TOOL, USAGE, &help, Prefixes::Refuse, &TABLE);
    reader.parse(args).map(|values| {
        let given = |name| values.get(name).expect("a required option").to_os_string();
        let mut plants: Vec<Text> = Vec::new();
        for plant in values.all("--plant") {
            let plant = Text::from_os(plant);
            if !plants.contains(&plant) {
                plants.push(plant);
            }
        }
        Options {
            score: given("--score"),
            work: given("--work"),
            code: integer(&Text::from_os(&given("--runner-exit")))
                .expect("a checked exit reads as an integer"),
            workers: Text::from_os(&given("--workers")),
            summary: values.get("--summary").map(std::ffi::OsStr::to_os_string),
            plants,
        }
    })
}

/// The store's record of a plant the run selected: its id, the test target and the proof of its
/// rerun, and its declared miss cause, `null` for none.
#[derive(Clone, Debug)]
pub(super) struct Expected {
    pub id: Text,
    pub rerun: (Text, Text),
    pub cause: Value,
}

/// The judge checks the score against these facts and the proof rerun records.
pub(super) struct Facts<'a> {
    pub head: &'a str,
    /// The plants the run selected, each once in the order named; empty for the whole store.
    pub named: &'a [Text],
    /// The store's record of each plant the score must hold, in the order of the ids' bytes.
    pub expected: &'a [Expected],
    /// The run's exit code.
    pub code: &'a Integer,
    pub workers: &'a Text,
    /// The run's work directory, `None` where the run named none.
    pub work: Option<&'a Path>,
}

/// `reasons` holds each ground for denying credit and is empty for a credited score. `summary` holds
/// the summary's lines.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Judgment {
    pub reasons: Vec<Text>,
    pub summary: Vec<Text>,
}

/// A plant's record in the score, with the members the judgment reads.
struct Record<'a> {
    id: &'a Text,
    result: &'a Text,
    reason: &'a Text,
    exits: &'a Value,
    logs: &'a Value,
    cause: &'a Value,
}

pub(super) fn member<'a>(object: &'a Object, name: &str, of: &str) -> Result<&'a Value, Text> {
    object
        .get(name)
        .ok_or_else(|| text!(of, " holds no `", name, "`"))
}

pub(super) fn string<'a>(object: &'a Object, name: &str, of: &str) -> Result<&'a Text, Text> {
    match member(object, name, of)? {
        Value::String(found) => Ok(found),
        _ => Err(text!(of, " holds a `", name, "` that is no string")),
    }
}

impl<'a> Record<'a> {
    fn of(listed: &'a Value) -> Result<Self, Text> {
        let of = "a plant's record in the score";
        let Value::Object(record) = listed else {
            return Err(Text::from(
                "the score's `plants` hold an entry that is no object",
            ));
        };
        Ok(Self {
            id: string(record, "id", of)?,
            result: string(record, "result", of)?,
            reason: string(record, "reason", of)?,
            exits: member(record, "proof_exits", of)?,
            logs: record.get("proof_logs").unwrap_or(&Value::Null),
            cause: record.get("miss_cause").unwrap_or(&Value::Null),
        })
    }
}

/// Each side identifies one of a proof's two reruns.
#[derive(Clone, Copy)]
enum Side {
    Head,
    Plant,
}

impl Side {
    /// The side's name in `proof_exits` and `proof_logs`.
    fn name(self) -> &'static str {
        match self {
            Self::Head => "head",
            Self::Plant => "plant",
        }
    }

    /// `names` holds when `path` is `proof/artifacts/<label>/<run>/artifact.json`, where the label is
    /// `head-` and decimal digits on the head's side and `plant-` and the plant's `id` on the
    /// plant's, and `<run>` is one name other than `.` and `..`.
    fn names(self, id: &Text, path: &Text) -> bool {
        let mut parts = path.as_bytes().splitn(6, |byte| *byte == b'/');
        let mut part = || parts.next();
        let (Some(b"proof"), Some(b"artifacts"), Some(label), Some(run), Some(record), None) =
            (part(), part(), part(), part(), part(), part())
        else {
            return false;
        };
        let labelled = match self {
            Self::Head => label
                .strip_prefix(HEAD_LABEL.as_bytes())
                .is_some_and(|n| !n.is_empty() && n.iter().all(u8::is_ascii_digit)),
            Self::Plant => label.strip_prefix(PLANT_LABEL.as_bytes()) == Some(id.as_bytes()),
        };
        labelled && !matches!(run, b"" | b"." | b"..") && record == RECORD.as_bytes()
    }
}

fn decoded(bytes: &[u8]) -> Result<Value, String> {
    std::str::from_utf8(bytes)
        .map_err(|error| error.to_string())
        .and_then(|read| json::parse_unique(read).map_err(|error| error.to_string()))
}

/// `shown` is `line` as the judge writes it to its output and to the summary: a lone surrogate as
/// `\u` and four hex digits, and each code point that the Unicode 13.0 data assigns and marks
/// nonprintable as [`Text::repr`] escapes it. Escaping line breaks keeps score and record values
/// on one output line. A code point that Unicode 13.0 leaves unassigned, such as U+0378, passes
/// through unchanged, as do a backslash and a quote.
fn shown(line: &Text) -> String {
    crate::text::escaped(&line.to_string())
}

/// `surrogate` names the first member of the score, in the summary's order, whose text the summary
/// takes as it stands and that holds a lone surrogate: `sentence`, `settings.campaign_sha256`, then
/// for each plant its `id`, its `result`, its `reason`, a `proof_exits` that is a string and, for a
/// miss whose `miss_cause` is an object, that object's `cause`. The summary is UTF-8, which encodes
/// scalar values alone, so [`judgment`] returns an error naming that member.
fn surrogate(sentence: &Text, campaign: &Value, records: &[Record<'_>]) -> Option<Text> {
    let lone = |text: &Text| text.to_str().is_none();
    let lone_string = |value: &Value| matches!(value, Value::String(text) if lone(text));
    if lone(sentence) {
        return Some(Text::from("sentence"));
    }
    if lone_string(campaign) {
        return Some(Text::from("settings.campaign_sha256"));
    }
    records.iter().enumerate().find_map(|(at, record)| {
        let cause = match record.cause {
            Value::Object(cause) if *record.result == "missed" => cause.get("cause"),
            _ => None,
        };
        let name = if lone(record.id) {
            "id"
        } else if lone(record.result) {
            "result"
        } else if lone(record.reason) {
            "reason"
        } else if lone_string(record.exits) {
            "proof_exits"
        } else if cause.is_some_and(lone_string) {
            "miss_cause.cause"
        } else {
            return None;
        };
        Some(text!("plants[", at, "].", name))
    })
}

/// `bound` checks the record the score names for `side` of `record`'s proof: the name's form, the
/// digest of the bytes of one read, and the members those bytes hold against `stated`, the side's
/// exit in the score, the rerun of the plant's record in the store, when the store holds the plant,
/// and `commit`, the score's.
///
/// # Errors
///
/// `bound` returns the reason for the first failed check.
fn bound(
    record: &Record<'_>,
    side: Side,
    stated: &Value,
    expected: Option<&Expected>,
    commit: &Text,
    work: &Path,
) -> Result<(), Text> {
    let on = side.name();
    let named = match record.logs {
        Value::Object(logs) => match logs.get(on) {
            Some(Value::Object(log)) => Some((log.get("path"), log.get("sha256"))),
            _ => None,
        },
        _ => None,
    };
    let Some((Some(Value::String(path)), Some(Value::String(sha256)))) = named else {
        return Err(text!(
            "the score names no record of the proof's rerun on the ",
            on
        ));
    };
    let relative = side.names(record.id, path).then(|| path.to_os()).flatten();
    let Some(relative) = relative else {
        return Err(text!(
            "the score names ",
            path,
            " for the rerun on the ",
            on,
            ", which is no record of that rerun under proof/artifacts"
        ));
    };
    let of = text!("the record ", path, " of the rerun on the ", on);
    let bytes = proof_log::read(&work.join(relative))
        .map_err(|error| text!(of, " cannot be read: ", strerror(&error)))?;
    let found = python::hexdigest(&bytes);
    if *sha256 != found.as_str() {
        return Err(text!(
            of,
            " has the SHA-256 ",
            found,
            ", and the score names ",
            sha256
        ));
    }
    let fields = match decoded(&bytes) {
        Ok(Value::Object(fields)) => fields,
        Ok(_) => return Err(text!(of, " is no JSON object")),
        Err(why) => return Err(text!(of, " is no JSON with unique members: ", why)),
    };
    let held = |name: &str| fields.get(name).unwrap_or(&Value::Null);
    let is =
        |value: &Value, wanted: &Text| matches!(value, Value::String(found) if found == wanted);
    match (held("exit"), stated) {
        (Value::Integer(exit), Value::Integer(stated)) if exit == stated => {}
        (exit, stated) => {
            return Err(text!(
                of,
                " states the exit ",
                python::repr(exit),
                ", and the score states ",
                python::repr(stated)
            ));
        }
    }
    if let Some(Expected {
        rerun: (target, proof),
        ..
    }) = expected
        && !(is(held("test_id"), proof) && is(held("target"), target))
    {
        return Err(text!(
            of,
            " is of the test ",
            python::str_of(held("test_id")),
            " in the target ",
            python::str_of(held("target")),
            ", and the plant's record names the proof ",
            proof,
            " in the target ",
            target
        ));
    }
    if !matches!(held("package"), Value::String(found) if *found == PACKAGE[1]) {
        return Err(text!(
            of,
            " is of the package ",
            python::str_of(held("package")),
            ", and the runner reruns in ",
            PACKAGE[1]
        ));
    }
    if !is(held("revision"), commit) {
        return Err(text!(
            of,
            " is of the revision ",
            python::str_of(held("revision")),
            ", and the score names the commit ",
            commit
        ));
    }
    Ok(())
}

/// `judgment` reports reasons in this order: the score's commit, its set of plants, a run that
/// named no work directory, then for each plant of the score its proof's exits, the record of the
/// rerun on the head, the record of the rerun on the plant, and its result or its miss's cause, and
/// last the run's exit. It reads the reruns' records only where the run named a work directory.
///
/// # Errors
///
/// `judgment` returns an error if `score` is no object; if it lacks `commit`, `sentence`,
/// `settings` with `campaign_sha256`, or `plants`; if a plant lacks `id`, `result`, `reason` or
/// `proof_exits`; if `settings` is not an object or `plants` is not an array of objects; if
/// `commit`, `sentence`, or a plant's `id`, `result` or `reason` is not a string; or if
/// [`surrogate`] names a member, whose text the summary's UTF-8 cannot encode. When a plant omits
/// `proof_logs` or `miss_cause`, `judgment` uses `null` in the member's place.
pub(super) fn judgment(score: &Value, facts: &Facts<'_>) -> Result<Judgment, Text> {
    let Value::Object(score) = score else {
        return Err(Text::from("the score is no JSON object"));
    };
    let commit = string(score, "commit", "the score")?;
    let sentence = string(score, "sentence", "the score")?;
    let Value::Object(settings) = member(score, "settings", "the score")? else {
        return Err(Text::from("the score's `settings` are no object"));
    };
    let campaign = member(settings, "campaign_sha256", "the score's `settings`")?;
    let Value::Array(listed) = member(score, "plants", "the score")? else {
        return Err(Text::from("the score's `plants` are no list"));
    };
    let records = listed
        .iter()
        .map(Record::of)
        .collect::<Result<Vec<_>, _>>()?;
    if let Some(member) = surrogate(sentence, campaign, &records) {
        return Err(text!(
            "the score holds a lone surrogate in `",
            member,
            "`, which the summary cannot hold"
        ));
    }
    let (mut reasons, mut lines) = (Vec::new(), Vec::new());
    if *commit != facts.head {
        reasons.push(text!(
            "the score names the commit ",
            commit,
            ", and the checkout's HEAD is ",
            facts.head
        ));
    }
    let mut held: Vec<&Text> = records.iter().map(|record| record.id).collect();
    held.sort();
    if !held
        .iter()
        .copied()
        .eq(facts.expected.iter().map(|plant| &plant.id))
    {
        let scored = match records.as_slice() {
            [] => Text::from("none"),
            records => Text::join(", ", records.iter().map(|record| record.id)),
        };
        reasons.push(text!(
            "the score holds the plants ",
            scored,
            ", and the run selected ",
            Text::join(", ", facts.expected.iter().map(|plant| &plant.id))
        ));
    }
    if facts.work.is_none() {
        reasons.push(Text::from(
            "the run named no work directory, so no record of a proof rerun is read",
        ));
    }
    let live = {
        let mut exits = Object::new();
        exits.insert("head", Value::Integer(Integer::from(0u64)));
        exits.insert("plant", Value::Integer(Integer::from(1u64)));
        Value::Object(exits)
    };
    for record in &records {
        let (id, result) = (record.id, record.result);
        let expected = facts.expected.iter().find(|plant| plant.id == *id);
        let exits = python::str_of(record.exits);
        if !python::equal(record.exits, &live) {
            reasons.push(text!(
                id,
                ": the proof's exits are ",
                exits,
                ", not 0 on the head and 1 on the plant"
            ));
        }
        if let (Value::Object(stated), Some(work)) = (record.exits, facts.work) {
            for side in [Side::Head, Side::Plant] {
                let stated = stated.get(side.name()).unwrap_or(&Value::Null);
                if let Err(reason) = bound(record, side, stated, expected, commit, work) {
                    reasons.push(text!(id, ": ", reason));
                }
            }
        }
        let mut line = text!(
            "- `",
            id,
            "`: ",
            result,
            " (",
            record.reason,
            "); proof exits ",
            exits
        );
        if *result == "missed" {
            let declared = expected.map_or(&Value::Null, |plant| &plant.cause);
            if matches!(declared, Value::Null) || !python::equal(record.cause, declared) {
                reasons.push(text!(
                    id,
                    ": the miss carries the cause ",
                    python::str_of(record.cause),
                    ", and the plant's record declares ",
                    python::str_of(declared)
                ));
            }
            if let Value::Object(cause) = record.cause {
                let named = python::str_of(cause.get("cause").unwrap_or(&Value::Null));
                line.push_text(&text!("; declared cause `", named, "`"));
            }
        } else if *result != "caught" {
            reasons.push(text!(id, ": ", result, " (", record.reason, ")"));
        }
        lines.push(line);
    }
    if *facts.code != Integer::from(0u64) {
        reasons.push(text!("the plant runner exited ", facts.code));
    }
    let caught = records
        .iter()
        .filter(|record| *record.result == "caught")
        .count();
    let heading = if reasons.is_empty() {
        text!(
            "### Plants: credited, ",
            caught,
            " of ",
            records.len(),
            " caught, ",
            records.len() - caught,
            " missed with their declared cause (runner exit ",
            facts.code,
            ")"
        )
    } else {
        text!("### Plants: red (runner exit ", facts.code, ")")
    };
    let selected = match facts.named {
        [] => Text::from("the whole store"),
        named => Text::join(", ", named),
    };
    let mut summary = vec![
        heading,
        text!(
            "- ",
            sentence,
            "; selected: ",
            selected,
            "; ",
            facts.workers,
            " workers; campaign sha256 ",
            python::str_of(campaign)
        ),
    ];
    summary.extend(lines);
    Ok(Judgment { reasons, summary })
}

/// `judged` reads the checkout, the store and the score the command line names, and judges the
/// score. It returns the judgment with the invoking directory.
///
/// # Errors
///
/// `judged` returns the reason no judgment was made: a refusal or a failure of the run's checks of
/// the checkout and the store, a score that cannot be read as UTF-8 JSON with no repeated member, or
/// an error of [`judgment`].
fn judged(
    launcher: &Path,
    options: &Options,
    env: Environ,
    here: io::Result<PathBuf>,
) -> Result<(Judgment, PathBuf), Text> {
    let stopped = |stop: Stop| match stop {
        Stop::Rejected(reason) | Stop::Failed(reason) => reason,
    };
    let (env, _, here, top, head) = checkout(launcher, env, here).map_err(stopped)?;
    let plants = load_plants(&env, &top, &head, &options.plants).map_err(stopped)?;
    let expected: Vec<Expected> = plants
        .iter()
        .map(|plant| Expected {
            id: plant.id().clone(),
            rerun: plant.rerun(),
            cause: plant
                .miss_cause()
                .map_or(Value::Null, |cause| Value::Object(cause.clone())),
        })
        .collect();
    let path = here.join(&options.score);
    let bytes = proof_log::bounded(&path, 0, u64::MAX)
        .map_err(|error| text!("the score ", path, " cannot be read: ", strerror(&error)))?;
    let score = decoded(&bytes)
        .map_err(|why| text!("the score ", path, " is no JSON with unique members: ", why))?;
    let work = (!options.work.is_empty()).then(|| here.join(&options.work));
    let facts = Facts {
        head: &head,
        named: &options.plants,
        expected: &expected,
        code: &options.code,
        workers: &options.workers,
        work: work.as_deref(),
    };
    Ok((judgment(&score, &facts)?, here))
}

/// `judge_lane` reads the command line `args` after the word `judge` and judges the score it names
/// from the invoking directory `here`. It appends the judgment's summary to `--summary` before it
/// answers, and returns 0 for a credited score; 1 for a score that is not credited, with the
/// reasons, joined by `; `, as one line on `out`; and 2 where it made no judgment or could not write
/// the summary, with the reason on `err`. It writes each summary line and the line of reasons as
/// [`shown`] gives them. The help goes to `out` with exit 0, or 120 if the write
/// fails, and a refused command line to `err` with the reader's code.
pub fn judge_lane(
    launcher: &Path,
    args: &[OsString],
    env: Environ,
    here: io::Result<PathBuf>,
    out: &mut impl Write,
    err: &mut impl Write,
) -> u8 {
    let options = match parse(args) {
        Parsed::Run(options) => options,
        Parsed::Help(text) => {
            return match out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
                Ok(()) => 0,
                Err(_) => super::UNANNOUNCED,
            };
        }
        Parsed::Refused { code, text } => {
            let _ = err.write_all(text.as_bytes());
            return code;
        }
    };
    let unjudged = |err: &mut dyn Write, reason: Text| {
        let _ = writeln!(err, "plant-runner judge: {reason}").and_then(|()| err.flush());
        2
    };
    let (judgment, here) = match judged(launcher, &options, env, here) {
        Ok(done) => done,
        Err(reason) => return unjudged(err, reason),
    };
    if let Some(summary) = &options.summary {
        let path = here.join(summary);
        let lines: String = judgment
            .summary
            .iter()
            .map(|line| shown(line) + "\n")
            .collect();
        let written = OpenOptions::new()
            .append(true)
            .create(true)
            .open(&path)
            .and_then(|mut file| file.write_all(lines.as_bytes()));
        if let Err(error) = written {
            let why = text!(
                "the summary ",
                path,
                " cannot be written: ",
                strerror(&error)
            );
            return unjudged(err, why);
        }
    }
    if judgment.reasons.is_empty() {
        return 0;
    }
    let reasons = shown(&Text::join("; ", &judgment.reasons));
    let _ = writeln!(out, "{reasons}").and_then(|()| out.flush());
    1
}

#[cfg(test)]
#[path = "judge_tests.rs"]
mod tests;
