//! Each target and field together identify a count. `fuzz_completion` checks `fuzz.json` against
//! the lane's raw logs before reporting completion. Each rule over a raw log judges the text of
//! one read through [`Logs`].

use std::borrow::Cow;
use std::fs;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use super::completion::{Completion, interrupted};
use super::evidence::{named, read_once};
use super::fault::Fault;
use super::shared::read_json;
use super::values::{items, key, listed, member, said};
use crate::classes::compiled;
use crate::json::{Integer, Object, Text, Value};
use crate::text::{is_line_break, text};
use crate::{ownership, python};

const RETAINED: [&str; 4] = [
    "artifacts",
    "campaign-artifacts",
    "record-artifacts",
    "wire-artifacts",
];

/// The exclusive bound of a count in `fuzz.json`.
const FUZZ_COUNT: i64 = 1 << 62;

const FUZZ_LOG_BYTES: u64 = 256 << 20;

const FRAME: [&str; 3] = ["seeds", "runs", "seconds"];

/// The fields of a worker's counts line, in the line's order.
const FUZZ_FIELDS: [&str; 8] = [
    "executed",
    "pass",
    "unsuccessful",
    "invalid",
    "incomplete",
    "unsupported",
    "failure",
    "nonseed_pass",
];

static FUZZ_COUNTS: LazyLock<Regex> = LazyLock::new(|| {
    let fields: String = FUZZ_FIELDS
        .iter()
        .map(|field| format!(" {field}=([0-9]{{1,18}})"))
        .collect();
    compiled(&format!("^fuzz: ([a-z]+){fields}$"))
});

/// `count` is `value` as a count: an integer from 0 below [`FUZZ_COUNT`].
pub(super) fn count(value: &Value) -> Option<i64> {
    let Value::Integer(whole) = value else {
        return None;
    };
    let count = whole.to_string().parse::<i64>().ok()?;
    (0..FUZZ_COUNT).contains(&count).then_some(count)
}

/// `held` is the count `run` holds under `name`, or 0 for a member that is absent or fails
/// [`count`].
fn held(run: &Object, name: &str) -> i64 {
    run.get(name).and_then(count).unwrap_or(0)
}

fn shown_count(count: i64) -> Integer {
    Integer::from(count.unsigned_abs())
}

/// `retained` lists crash inputs in directory order, skipping names that start with
/// `slow-unit-`. `retained` sorts names within each directory by code point.
fn retained(evidence: &Path) -> Result<Vec<Text>, Fault> {
    let mut crashes = Vec::new();
    for directory in RETAINED {
        let path = named(evidence, directory);
        if !ownership::is_dir(&path)? {
            continue;
        }
        let mut names = Vec::new();
        for entry in fs::read_dir(&path).map_err(|error| Fault::system(&path, &error))? {
            let entry = entry.map_err(|error| Fault::system(&path, &error))?;
            names.push(Text::from_os(&entry.file_name()));
        }
        names.sort();
        let slow = Text::from("slow-unit-");
        crashes.extend(names.into_iter().filter(|name| !name.starts_with(&slow)));
    }
    Ok(crashes)
}

fn counts_gap<'a>(target: &Text, members: impl Iterator<Item = (Text, &'a Value)>) -> Option<Text> {
    let bad: Vec<Text> = members
        .filter(|(_, value)| count(value).is_none())
        .map(|(name, _)| name)
        .collect();
    (!bad.is_empty()).then(|| {
        text!(
            "fuzz.json's ",
            target,
            " counts ",
            listed(&bad),
            " are no integers from 0 below ",
            shown_count(FUZZ_COUNT)
        )
    })
}

/// `shape_gap` reports a `record` that is a non-object, then a present `parsers` member that is
/// a non-object. It then visits the frame, which is the record's own `seeds`, `runs` and
/// `seconds`, the campaign, and the parsers by name. For each campaign or parser entry,
/// `shape_gap` checks the entry's type before its counts.
fn shape_gap(record: &Value) -> Option<Text> {
    let Value::Object(record) = record else {
        return Some("fuzz.json holds no JSON object".into());
    };
    let parsers = match record.get("parsers") {
        Some(Value::Object(parsers)) => Some(parsers),
        Some(_) => return Some("fuzz.json's parsers is no object".into()),
        None => None,
    };
    let frame = FRAME
        .iter()
        .filter_map(|name| Some((Text::from(*name), record.get(name)?)));
    if let Some(gap) = counts_gap(&Text::from("frame"), frame) {
        return Some(gap);
    }
    let campaign = Text::from("campaign");
    let mut later: Vec<(&Text, &Value)> = Vec::new();
    later.extend(record.get("campaign").map(|run| (&campaign, run)));
    let mut sorted: Vec<(&Text, &Value)> = parsers
        .into_iter()
        .flat_map(Object::iter)
        .map(|(name, run)| (name, run))
        .collect();
    sorted.sort_by_key(|(name, _)| *name);
    later.extend(sorted);
    for (target, run) in later {
        let Value::Object(run) = run else {
            return Some(text!("fuzz.json's ", target, " entry is no object"));
        };
        let members = run.iter().map(|(name, value)| (name.clone(), value));
        if let Some(gap) = counts_gap(target, members) {
            return Some(gap);
        }
    }
    None
}

/// `blocked_rows` returns diagnostics in two groups: first, one message per row whose target ran
/// fewer than the row's `executions` inputs past its seeds and the empty input; then, one message
/// per row whose target ran fewer than the row's `seconds`. A target outside `targets` ran 0 of
/// either.
fn blocked_rows(targets: &[(&str, &Object)], rows: &Value) -> Result<Vec<Text>, Fault> {
    let rows = items(rows, "the fuzz rows")?;
    let run_of = |row: &Value| -> Result<Option<&Object>, Fault> {
        let target = key(member(row, "target")?)?;
        Ok(targets
            .iter()
            .find(|(name, _)| matches!(target, Value::String(target) if *target == *name))
            .map(|(_, run)| *run))
    };
    let below = |ran: i64, row: &Value, bound: &str| -> Result<bool, Fault> {
        let declared = member(row, bound)?;
        let ran = Integer::from_digits(ran < 0, &ran.unsigned_abs().to_string());
        ran.and_then(|ran| python::less(&Value::Integer(ran), declared))
            .ok_or_else(|| {
                Fault::new(
                    "TypeError",
                    format!(
                        "a fuzz row's {bound} is a {}, no number",
                        python::type_name(declared)
                    ),
                )
            })
    };
    let mut blocked = Vec::new();
    for row in rows {
        let past = run_of(row)?.map_or(0, |run| held(run, "runs") - held(run, "seeds") - 1);
        if below(past, row, "executions")? {
            blocked.push(text!(
                said(member(row, "id")?),
                " ran ",
                shown_count(past.max(0)),
                " inputs past its seeds, declared at least ",
                said(member(row, "executions")?)
            ));
        }
    }
    for row in rows {
        let seconds = run_of(row)?.map_or(0, |run| held(run, "seconds"));
        if below(seconds, row, "seconds")? {
            blocked.push(text!(
                said(member(row, "id")?),
                " ran ",
                shown_count(seconds),
                " seconds, declared at least ",
                said(member(row, "seconds")?)
            ));
        }
    }
    Ok(blocked)
}

/// `unmet_checkpoints` reports unmet conditions in worker input order. For a worker missing any
/// `FUZZ_FIELDS`, one message lists the missing fields. For a worker with all required fields,
/// the function reports an executed count at or below its seeds plus the empty input, a failure
/// count other than 0, and generated passes that are 0 or that, with its passes and its executed
/// count, violate `nonseed_pass <= pass <= executed`.
fn unmet_checkpoints(workers: &[(&str, &Object)]) -> Vec<Text> {
    let mut unmet = Vec::new();
    for (target, run) in workers {
        let missing: Vec<Text> = FUZZ_FIELDS
            .iter()
            .filter(|field| run.get(field).is_none())
            .map(|field| Text::from(*field))
            .collect();
        if !missing.is_empty() {
            let missing = listed(&missing);
            unmet.push(text!(target, " reports no ", missing, " counts"));
            continue;
        }
        let [executed, seeds, failure, generated, pass] =
            ["executed", "seeds", "failure", "nonseed_pass", "pass"].map(|field| held(run, field));
        if executed <= seeds + 1 {
            unmet.push(text!(
                target,
                " executed ",
                shown_count(executed),
                " inputs, not past its ",
                shown_count(seeds),
                " seeds and the empty input"
            ));
        }
        if failure != 0 {
            unmet.push(text!(
                target,
                " reports ",
                shown_count(failure),
                " failures"
            ));
        }
        if generated == 0 {
            unmet.push(text!("no generated input passed the oracle for ", target));
        } else if generated > pass || pass > executed {
            unmet.push(text!(
                target,
                " reports ",
                shown_count(generated),
                " generated passes, ",
                shown_count(pass),
                " passes and ",
                shown_count(executed),
                " executed"
            ));
        }
    }
    unmet
}

/// `Logs` reads the raw logs of one fuzz lane for the completion rules.
pub(super) trait Logs {
    /// `read` returns the bytes of the log `name` from one read of at most `limit` bytes. The
    /// caller has found a regular file behind the name.
    ///
    /// # Errors
    ///
    /// `read` returns a fault for a link, an open error, an opened file of a type other than
    /// regular, or a file larger than `limit` bytes.
    fn read(&mut self, name: &str, limit: u64) -> Result<Cow<'_, [u8]>, Fault>;
}

/// `Files` reads each log by its name in the lane's evidence directory.
struct Files<'a>(&'a Path);

impl Logs for Files<'_> {
    fn read(&mut self, name: &str, limit: u64) -> Result<Cow<'_, [u8]>, Fault> {
        read_once(&named(self.0, name), limit).map(Cow::Owned)
    }
}

/// `log` returns the log `name` as text, with U+FFFD for each byte sequence outside UTF-8.
/// `log` returns the empty text when `ownership::is_file`, which follows links, returns
/// `Ok(false)`. On `Ok(true)`, `log` decodes one read through `logs` of at most
/// [`FUZZ_LOG_BYTES`] bytes. Opening a symbolic link causes a fault.
fn log<'a>(evidence: &Path, logs: &'a mut dyn Logs, name: &str) -> Result<Cow<'a, str>, Fault> {
    if !ownership::is_file(&named(evidence, name))? {
        return Ok(Cow::Borrowed(""));
    }
    Ok(match logs.read(name, FUZZ_LOG_BYTES)? {
        Cow::Borrowed(bytes) => String::from_utf8_lossy(bytes),
        Cow::Owned(bytes) => Cow::Owned(
            String::from_utf8(bytes)
                .unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned()),
        ),
    })
}

fn digits(text: &str) -> Option<(&str, &str)> {
    let run = text.bytes().take(19).take_while(u8::is_ascii_digit).count();
    (1..=18).contains(&run).then(|| text.split_at(run))
}

/// `timed` derives `seeds`, `runs` and `seconds` from the last `seed corpus: files: <count> `
/// of `log` and its last line that opens `Done <runs> runs in <seconds> second`. A line opens at
/// the start of `log` or behind a line feed. `timed` searches for the two fixed texts from the
/// end of `log`. Each search stops at its first valid match; the `Done ` search runs only if the
/// seed search succeeds.
fn timed(log: &str) -> Option<Object> {
    let seeds = log
        .rmatch_indices("seed corpus: files: ")
        .find_map(|(at, head)| {
            let (seeds, rest) = digits(&log[at + head.len()..])?;
            rest.starts_with(' ').then_some(seeds)
        })?;
    let (runs, seconds) = log.rmatch_indices("Done ").find_map(|(at, head)| {
        if at > 0 && log.as_bytes()[at - 1] != b'\n' {
            return None;
        }
        let (runs, rest) = digits(&log[at + head.len()..])?;
        let (seconds, rest) = digits(rest.strip_prefix(" runs in ")?)?;
        rest.starts_with(" second").then_some((runs, seconds))
    })?;
    let mut derived = Object::new();
    for (name, digits) in FRAME.into_iter().zip([seeds, runs, seconds]) {
        derived.insert(name, Value::Integer(Integer::from_digits(false, digits)?));
    }
    Some(derived)
}

/// `counts` reads the last line of `log` that opens `fuzz: <target> ` and returns its eight
/// counts where the whole line is the worker's counts line.
fn counts(log: &str, target: &str) -> Option<Object> {
    let head = format!("fuzz: {target} ");
    let line = log
        .split(|c: char| is_line_break(u32::from(c)))
        .rfind(|line| line.starts_with(&head))?;
    let found = FUZZ_COUNTS.captures(line)?;
    if &found[1] != target {
        return None;
    }
    let mut counts = Object::new();
    for (at, field) in FUZZ_FIELDS.into_iter().enumerate() {
        let digits = &found[at + 2];
        counts.insert(field, Value::Integer(Integer::from_digits(false, digits)?));
    }
    Some(counts)
}

fn shown(record: Option<Object>) -> String {
    python::repr_3_9(&record.map_or(Value::Null, Value::Object))
}

/// `log_gaps` checks raw logs in `targets` order and returns discrepancies. A target's log must
/// derive the record's `seeds`, `runs` and `seconds`, and a worker's log its eight counts too. A
/// worker's seed-pass log must show no failure, every executed input passing and at least the
/// record's seeds executed. `campaign-control.txt` must hold the planted control's audit ahead
/// of `deadly signal`.
fn log_gaps(
    evidence: &Path,
    logs: &mut dyn Logs,
    targets: &[(&str, &Object)],
) -> Result<Vec<Text>, Fault> {
    let mut gaps = Vec::new();
    for (target, run) in targets {
        let frame = *target == "frame";
        let name = if frame {
            "run.txt".to_owned()
        } else {
            format!("{target}.txt")
        };
        let text = log(evidence, &mut *logs, &name)?;
        let mut derived = timed(&text);
        let mut stated = Object::new();
        if frame {
            for field in FRAME {
                stated.insert(field, run.get(field).cloned().unwrap_or(Value::Null));
            }
        } else {
            stated = (*run).clone();
            derived = derived
                .zip(counts(&text, target))
                .map(|(mut timed, counts)| {
                    counts
                        .into_members()
                        .for_each(|(field, count)| timed.insert(field, count));
                    timed
                });
            drop(text);
            let seeded_name = format!("{target}-seeded.txt");
            let seeded = counts(&log(evidence, &mut *logs, &seeded_name)?, target);
            let read = |field: &str| seeded.as_ref().map(|seeded| held(seeded, field));
            let passing = read("failure") == Some(0)
                && read("executed") == read("pass")
                && read("pass") >= Some(held(run, "seeds"));
            if !passing {
                gaps.push(text!(
                    seeded_name,
                    " shows ",
                    shown(seeded),
                    ", not every one of the ",
                    said(run.get("seeds").unwrap_or(&Value::Null)),
                    " seeds passing"
                ));
            }
        }
        let agrees = derived.as_ref().is_some_and(|derived| {
            python::equal(
                &Value::Object(derived.clone()),
                &Value::Object(stated.clone()),
            )
        });
        if !agrees {
            gaps.push(text!(
                name,
                " shows ",
                shown(derived),
                ", fuzz.json records ",
                shown(Some(stated)),
                " for ",
                target
            ));
        }
    }
    let control = log(evidence, logs, "campaign-control.txt")?;
    let audit = control.find("fuzz: audited and tore down planted: planted: complete violation");
    if !audit.is_some_and(|audit| Some(audit) < control.find("deadly signal")) {
        gaps.push("campaign-control.txt holds no audit before the planted control's abort".into());
    }
    Ok(gaps)
}

/// `fuzz_completion` returns the first matching outcome: `Violation` with the crash inputs
/// `retained` lists; `Timeout` for an interrupted `exit_code`, with a nonempty `failure` or
/// `the fuzz run exited {exit_code}`; `ToolFailure` with `failure` when supplied, then with
/// `the fuzz run exited {exit_code}` for a nonzero code; `Skipped` where no `fuzz.json` stands;
/// `ToolFailure` with the first of the record's `shape_gap`, `the run reported no executions`
/// for a missing `runs` member, `the campaign run did not finish` for a missing `campaign`,
/// `the parser runs did not finish` for parsers other than `record` and `wire`, the
/// `blocked_rows`, the `unmet_checkpoints` and the `log_gaps`; and `Completed` with no
/// detail. Each entry in `rows` has `id`, `target`, `executions` and `seconds`.
///
/// # Errors
///
/// `fuzz_completion` returns a fault when a status check fails or `retained` fails to list
/// crash inputs, where `fuzz.json` stands and [`read_json`] cannot read it, where `rows` is no
/// list of objects with the members a rule reads and numbers for its bounds, and where a log is
/// a link to a file, is no regular file once opened, holds more than `FUZZ_LOG_BYTES` bytes or
/// cannot be opened.
pub fn fuzz_completion(
    evidence: &Path,
    failure: Option<&Text>,
    exit_code: Option<&Integer>,
    rows: &Value,
) -> Result<(Completion, Option<Text>), Fault> {
    fuzz_completion_through(evidence, &mut Files(evidence), failure, exit_code, rows)
}

/// `fuzz_completion_through` is [`fuzz_completion`] with each raw log read through `logs`. The
/// rules consult `logs` only in [`log_gaps`]; a name that resolves to a regular file triggers
/// one read.
///
/// # Errors
///
/// `fuzz_completion_through` returns the faults of [`fuzz_completion`] and of `logs`.
pub(super) fn fuzz_completion_through(
    evidence: &Path,
    logs: &mut dyn Logs,
    failure: Option<&Text>,
    exit_code: Option<&Integer>,
    rows: &Value,
) -> Result<(Completion, Option<Text>), Fault> {
    let failed = |detail: Text| Ok((Completion::ToolFailure, Some(detail)));
    let crashes = retained(evidence)?;
    if !crashes.is_empty() {
        let detail = text!("crash inputs ", listed(&crashes));
        return Ok((Completion::Violation, Some(detail)));
    }
    let exited = exit_code.map(|code| text!("the fuzz run exited ", code));
    if let Some(code) = exit_code
        && interrupted(&Value::Integer(code.clone()))
    {
        let detail = failure.filter(|failure| !failure.is_empty()).cloned();
        return Ok((Completion::Timeout, detail.or(exited)));
    }
    if let Some(failure) = failure {
        return failed(failure.clone());
    }
    if let Some(exited) = exited.filter(|_| exit_code != Some(&Integer::from(0u64))) {
        return failed(exited);
    }
    let path = named(evidence, "fuzz.json");
    if ownership::status(&path)?.is_none() {
        let detail = Text::from("the fuzz lane wrote no fuzz.json");
        return Ok((Completion::Skipped, Some(detail)));
    }
    let record = read_json(&path)?;
    if let Some(gap) = shape_gap(&record) {
        return failed(gap);
    }
    let Value::Object(record) = &record else {
        return failed("fuzz.json holds no JSON object".into());
    };
    if record.get("runs").is_none() {
        return failed("the run reported no executions".into());
    }
    let Some(Value::Object(campaign)) = record.get("campaign") else {
        return failed("the campaign run did not finish".into());
    };
    let parser = |name: &str| match record.get("parsers") {
        Some(Value::Object(parsers)) if parsers.len() == 2 => match parsers.get(name) {
            Some(Value::Object(run)) => Some(run),
            _ => None,
        },
        _ => None,
    };
    let (Some(parsed), Some(wire)) = (parser("record"), parser("wire")) else {
        return failed("the parser runs did not finish".into());
    };
    let targets = [
        ("frame", record),
        ("campaign", campaign),
        ("record", parsed),
        ("wire", wire),
    ];
    let joined = |head: &str, reasons: &[Text]| text!(head, Text::join(" | ", reasons));
    let blocked = blocked_rows(&targets, rows)?;
    if !blocked.is_empty() {
        return failed(joined("blocked fuzz rows: ", &blocked));
    }
    let unmet = unmet_checkpoints(&targets[1..]);
    if !unmet.is_empty() {
        return failed(joined("unmet fuzz checkpoints: ", &unmet));
    }
    let gaps = log_gaps(evidence, logs, &targets)?;
    if !gaps.is_empty() {
        return failed(joined("the raw fuzz logs disagree: ", &gaps));
    }
    Ok((Completion::Completed, None))
}
