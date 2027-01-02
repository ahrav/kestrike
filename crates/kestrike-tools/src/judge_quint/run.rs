//! The one run a Quint shard or join belongs to, read from the values of `GITHUB_RUN_ID`,
//! `GITHUB_RUN_ATTEMPT` and `QUINT_HOST_RUN`, the name of a shard's artifact under that run, the
//! window a host shard's recorded start lies in, and the normal form of a producer path.
//!
//! The functions compute their results from their arguments alone: a caller passes the three
//! variables' values, a UTC second and four random bytes. Every refusal is a [`Refusal`] with
//! [`Code::ToolFailure`], whose exit is 2.
//!
//! A [`Run`] is a GitHub run with its attempt, or a host run with its name and the UTC second that
//! name states; [`shard_run`] alone makes one, so every `Run` holds values the rules admit.
//! Seconds count from 1970-01-01T00:00:00 UTC on the proleptic Gregorian calendar.

use std::sync::LazyLock;

use regex::Regex;

use crate::classes::compiled;
use crate::genmc::refusal::{Code, Refusal};
use crate::host_stop::{civil_from_days, days_from_civil, days_in};
use crate::json::{Integer, Object, Value};
use crate::paths;
use crate::python;
use crate::text::Text;

/// The indices of a GitHub run's shards: the two that the matrix of its workflow starts.
const GITHUB_SHARDS: [usize; 2] = [0, 1];
/// The indices of a host run's shards.
const HOST_SHARDS: [usize; 8] = [0, 1, 2, 3, 4, 5, 6, 7];
pub const SHARD_INPUTS: [&str; 5] = [
    "identity.json",
    "quint.argv",
    "quint.exit",
    "quint.txt",
    "results.json",
];
pub const CI_RUN: [&str; 2] = ["GITHUB_RUN_ID", "GITHUB_RUN_ATTEMPT"];
pub const HOST_RUN: &str = "QUINT_HOST_RUN";
/// The minutes `scripts/rust-lane.sh` gives a shard's runner. [`check_start`] admits a start
/// through this many minutes behind a host run's second, plus [`HOST_CLOCK_SLACK_MINUTES`].
pub const SHARD_DEADLINE_MINUTES: i64 = 600;
/// The minutes by which the clock of a host that runs a shard may differ from the clock of the
/// host that minted the run's name.
pub const HOST_CLOCK_SLACK_MINUTES: i64 = 5;

static HOST_NAME: LazyLock<Regex> =
    LazyLock::new(|| compiled(r"\Ahost-([0-9]{8}T[0-9]{6})Z-[0-9a-f]{8}\z"));

const MICROS: i64 = 1_000_000;
const DAY: i64 = 86_400;
const FIRST_SECOND: i64 = days_from_civil(1, 1, 1).expect("the year 1 fits i64") * DAY;
const LAST_SECOND: i64 =
    days_from_civil(9999, 12, 31).expect("the year 9999 fits i64") * DAY + DAY - 1;

/// The run of a shard or a join. Its fields are private, so a `Run` comes from [`shard_run`] alone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run(Kind);

#[derive(Clone, Debug, PartialEq, Eq)]
enum Kind {
    /// Two values of a `1` to `9` and then ASCII digits.
    Github {
        id: String,
        attempt: String,
    },
    Host(HostRun),
}

/// A host run: a name that [`minted`] reads and the second it states.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostRun {
    name: String,
    second: i64,
}

impl Run {
    pub fn kind(&self) -> RunKind<'_> {
        match &self.0 {
            Kind::Github { id, attempt } => RunKind::Github { id, attempt },
            Kind::Host(host) => RunKind::Host(host),
        }
    }

    /// The index of each shard this run's cases are split into, in ascending order: the two that
    /// the workflow starts for a GitHub run, and eight for a host run. The listing of a shard's
    /// cases, the shard's name and the join each read the count from the run they hold, so no
    /// two of them count a run's shards apart.
    pub fn shards(&self) -> &'static [usize] {
        match &self.0 {
            Kind::Github { .. } => &GITHUB_SHARDS,
            Kind::Host(_) => &HOST_SHARDS,
        }
    }

    /// The shard of this run that `index` names.
    ///
    /// # Errors
    ///
    /// The tool failure `Quint shard <index> is none of the <count> shards of a <kind> run`, with
    /// `GitHub` or `host` for the kind, for an index that [`Run::shards`] does not hold.
    pub fn shard(&self, index: &Integer) -> Result<usize, Refusal> {
        let spelled = index.to_string();
        let shards = self.shards();
        let named = |shard: &usize| shard.to_string() == spelled;
        shards.iter().copied().find(named).ok_or_else(|| {
            let kind = match &self.0 {
                Kind::Github { .. } => "GitHub",
                Kind::Host(_) => "host",
            };
            refused(format!(
                "Quint shard {spelled} is none of the {} shards of a {kind} run",
                shards.len()
            ))
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunKind<'a> {
    Github { id: &'a str, attempt: &'a str },
    Host(&'a HostRun),
}

impl HostRun {
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The UTC second the name states.
    pub fn second(&self) -> i64 {
        self.second
    }
}

fn refused(reason: String) -> Refusal {
    Refusal::new(Code::ToolFailure, reason)
}

pub fn shard_run(
    run_id: Option<&Text>,
    attempt: Option<&Text>,
    host: Option<&Text>,
) -> Result<Run, Refusal> {
    if let Some(host) = host {
        let beside: Vec<&str> = CI_RUN
            .iter()
            .zip([run_id, attempt])
            .filter_map(|(key, value)| value.map(|_| *key))
            .collect();
        if !beside.is_empty() {
            return Err(refused(format!(
                "Quint shards name one run: {HOST_RUN} is set beside {}",
                beside.join(" and ")
            )));
        }
        return match parsed(host) {
            Some((name, second)) => Ok(Run(Kind::Host(HostRun {
                name: name.to_owned(),
                second,
            }))),
            None => Err(refused(format!(
                "{HOST_RUN} holds {}, which is no host run's name",
                host.repr()
            ))),
        };
    }
    match (numbered(run_id), numbered(attempt)) {
        (Some(id), Some(attempt)) => Ok(Run(Kind::Github { id, attempt })),
        _ => Err(refused(format!(
            "Quint shards require a GitHub run and attempt in {}, or a host run's name in \
             {HOST_RUN}, which `bash scripts/tool.sh judge-quint host-run` mints",
            CI_RUN.join(" and ")
        ))),
    }
}

fn numbered(value: Option<&Text>) -> Option<String> {
    let value = value?.to_str()?;
    let (first, rest) = value.as_bytes().split_first()?;
    (matches!(first, b'1'..=b'9') && rest.iter().all(u8::is_ascii_digit)).then(|| value.to_owned())
}

/// `minted` returns the UTC second a valid host run's name states, or `None` for invalid input.
///
/// The whole name matches `host-[0-9]{8}T[0-9]{6}Z-[0-9a-f]{8}`. Its digits are a second of the
/// calendar: year 0001 to 9999, a day of its month, hour to 23, minute and second to 59. Its
/// second lies from `0001-01-01T00:05:00` through `9999-12-31T13:54:59`, so both ends of its
/// window are seconds of the calendar.
pub fn minted(name: &Text) -> Option<i64> {
    parsed(name).map(|(_, second)| second)
}

fn parsed(name: &Text) -> Option<(&str, i64)> {
    let name = name.to_str()?;
    let digits = HOST_NAME.captures(name)?.get(1)?.as_str();
    let field = |range: std::ops::Range<usize>| -> i64 {
        digits[range]
            .parse()
            .expect("the pattern admits ASCII digits alone")
    };
    let (year, month, day) = (field(0..4), field(4..6), field(6..8));
    let (hour, minute, second) = (field(9..11), field(11..13), field(13..15));
    let stated = calendar_second(year, month, day, hour, minute, second)?;
    let (earliest, latest) = window(stated);
    (earliest >= FIRST_SECOND && latest <= LAST_SECOND).then_some((name, stated))
}

/// `calendar_second` returns the Unix second of a valid date of years 1 to 9999 when
/// `hour <= 23`, `minute <= 59` and `second <= 59`, or `None`. Callers supply nonnegative fields.
fn calendar_second(
    year: i64,
    month: i64,
    day: i64,
    hour: i64,
    minute: i64,
    second: i64,
) -> Option<i64> {
    if !(civil(year, month, day) && hour <= 23 && minute <= 59 && second <= 59) {
        return None;
    }
    Some(days_from_civil(year, month, day)? * DAY + hour * 3600 + minute * 60 + second)
}

/// The earliest and the latest start, in seconds, that a host run whose name states `stated`
/// admits: the clock slack ahead of that second, and the runner's deadline and the slack behind it.
fn window(stated: i64) -> (i64, i64) {
    let slack = HOST_CLOCK_SLACK_MINUTES * 60;
    (stated - slack, stated + SHARD_DEADLINE_MINUTES * 60 + slack)
}

/// Whether the year, month and day name a day of the calendar's years 1 to 9999.
fn civil(year: i64, month: i64, day: i64) -> bool {
    (1..=9999).contains(&year) && days_in(year, month).is_some_and(|days| (1..=days).contains(&day))
}

/// The members `ci` and `host` a record of `run` holds, with a null for each variable the run
/// leaves unnamed.
pub fn run_record(run: &Run) -> Value {
    Value::Object(match run.kind() {
        RunKind::Github { id, attempt } => members(Some(id), Some(attempt), None),
        RunKind::Host(host) => members(None, None, Some(host.name())),
    })
}

fn members(id: Option<&str>, attempt: Option<&str>, host: Option<&str>) -> Object {
    let text = |value: Option<&str>| value.map_or(Value::Null, |value| Value::String(value.into()));
    let mut ci = Object::new();
    ci.insert(CI_RUN[0], text(id));
    ci.insert(CI_RUN[1], text(attempt));
    let mut named = Object::new();
    named.insert(HOST_RUN, text(host));
    let mut record = Object::new();
    record.insert("ci", Value::Object(ci));
    record.insert("host", Value::Object(named));
    record
}

/// The members `ci` and `host` of `record`. A member `record` lacks takes the value it holds in
/// the record of no run, whose every variable is null. A caller compares the result with a run's
/// record through [`python::equal`].
pub fn named_run(record: &Object) -> Value {
    let absent = members(None, None, None);
    let mut named = Object::new();
    for (member, nothing) in absent.iter() {
        named.insert(
            member.clone(),
            record.get_text(member).unwrap_or(nothing).clone(),
        );
    }
    Value::Object(named)
}

/// The name of the directory a join of `run` reads shard `index` from, under `shards/`.
/// `index` may be one that [`Run::shards`] lacks; the name holds it as given.
pub fn shard_name(index: usize, run: &Run) -> String {
    match &run.0 {
        Kind::Github { id, attempt } => format!("quint-shard-{index}-{id}-{attempt}"),
        Kind::Host(host) => format!("quint-shard-{index}-{}", host.name),
    }
}

/// A host run's name for the UTC second `second` and four random bytes: `host-`, the second as
/// `YYYYMMDDTHHMMSS`, `Z-` and the bytes as eight lower-case hexadecimal digits.
///
/// `host_run_name` returns `None` outside the years 1000 through 9999, so each name it returns
/// spells its year in exactly four decimal digits. A name for a second past
/// `9999-12-31T13:54:59` is one [`minted`] refuses, since its window passes the calendar's end.
pub fn host_run_name(second: i64, random: [u8; 4]) -> Option<String> {
    let (year, month, day) = civil_from_days(second.div_euclid(DAY));
    let of_day = second.rem_euclid(DAY);
    (1000..=9999).contains(&year).then(|| {
        format!(
            "host-{year}{month:02}{day:02}T{:02}{:02}{:02}Z-{}",
            of_day / 3600,
            of_day / 60 % 60,
            of_day % 60,
            python::hex(&random)
        )
    })
}

/// `producer_path` validates the path in `value` for a comparison of argument lists, from its text
/// alone.
///
/// A value that is no text, or a text with a carriage return, a line feed or a NUL, is invalid. A
/// text whose root is other than one `/`, whose pathlib spelling differs from it, or that holds a
/// `..` component is not normalized. The result equals `value`'s text, so a caller compares that
/// [`Text`] with an argument's [`Text`].
pub fn producer_path(value: &Value) -> Result<Text, Refusal> {
    let path = match value {
        Value::String(path) if !path.as_bytes().iter().any(|b| b"\r\n\0".contains(b)) => path,
        _ => {
            return Err(refused(format!(
                "Quint producer path is invalid: {}",
                python::repr(value)
            )));
        }
    };
    let bytes = path.as_bytes();
    let (root, names) = paths::parts_os(bytes);
    if root != b"/" || paths::pure_os(bytes) != bytes || names.contains(&&b".."[..]) {
        return Err(refused(format!(
            "Quint producer path is not normalized: {}",
            path.repr()
        )));
    }
    Ok(path.clone())
}

/// Refuses host shard `shard` unless `date`, the start its runner recorded, is a time with a UTC
/// offset that lies in the window `run`'s name opens: from the second the name states, less the
/// clock slack, through the runner's deadline behind that second, plus the slack, both ends
/// included. `check_start` compares instants at microsecond precision.
///
/// `date` is the results record's member, or a null where the record lacks it. A start is
/// `YYYY-MM-DD`, one separator character, a time such as `HH:MM:SS` or `HH:MM:SS.ffffff`, and an
/// offset such as `+00:00` or `-05:30:15`; a start ending in `Z` or `+0000` is refused. A `date`
/// that is no text, or no time of that form, yields a refusal that holds the value's `repr`.
pub fn check_start(shard: usize, date: &Value, run: &HostRun) -> Result<(), Refusal> {
    let start = match date {
        Value::String(text) => started(text).map(|instant| (text, instant)),
        _ => None,
    };
    let Some((text, instant)) = start else {
        return Err(refused(format!(
            "Quint shard {shard}'s results record the start {}, no time with a UTC offset",
            python::repr(date)
        )));
    };
    let (earliest, latest) = window(run.second());
    if !(earliest * MICROS..=latest * MICROS).contains(&instant) {
        return Err(refused(format!(
            "Quint shard {shard}'s runner started at {text}, outside the {SHARD_DEADLINE_MINUTES} \
             minutes behind the second its run's name {} states and the \
             {HOST_CLOCK_SLACK_MINUTES}-minute clock slack",
            run.name()
        )));
    }
    Ok(())
}

/// `started` returns the UTC microsecond for a start that Python 3.9's `datetime.fromisoformat`
/// reads as a time with an offset, or `None` for any other text.
///
/// The form is `YYYY-MM-DD` in ASCII digits, one character of any kind, and a time: `HH`,
/// `HH:MM` or `HH:MM:SS`, with a fraction of exactly three or six digits behind `HH.`, `HH:MM.`,
/// `HH:MM:SS.` or `HH:MM:SS:`. The first `+` or `-` starts the offset. The parser skips a single
/// byte between a two-digit field and that sign. The sign introduces `HH:MM`, `HH:MM:SS`, or
/// `HH:MM:SS` with `.` or `:` and six digits. The parser sums the offset fields unchecked, the sum
/// lies strictly within a day of zero, and zero whole seconds are UTC whatever the fraction.
/// `started` accepts a lone surrogate only at index 10 and treats it as `T`.
fn started(text: &Text) -> Option<i64> {
    let bytes = text.as_bytes();
    let mut at = 0;
    let year = digits(bytes, &mut at, 4)?;
    hyphen(bytes, &mut at)?;
    let month = digits(bytes, &mut at, 2)?;
    hyphen(bytes, &mut at)?;
    let day = digits(bytes, &mut at, 2)?;
    let width = match *bytes.get(at)? {
        0..=0x7f => 1,
        0xe0..=0xef => 3,
        0xf0..=0xff => 4,
        _ => 2,
    };
    let ([hour, minute, second], micro, offset) = time(bytes, at + width)?;
    Some(calendar_second(year, month, day, hour, minute, second)? * MICROS + micro - offset)
}

fn hyphen(bytes: &[u8], at: &mut usize) -> Option<()> {
    (byte_at(bytes, *at) == b'-').then(|| *at += 1)
}

/// `time` returns `[hour, minute, second]`, the fraction in microseconds and the signed offset in
/// microseconds for a time that starts at byte `start` of `bytes` and carries an offset.
fn time(bytes: &[u8], start: usize) -> Option<([i64; 3], i64, i64)> {
    let end = bytes.len();
    let sign = (start..end)
        .find(|&at| matches!(bytes[at], b'+' | b'-'))
        .unwrap_or(end);
    let (fields, micro) = clock(bytes, start, sign)?;
    if !matches!(end - sign, 6 | 9 | 16) {
        return None;
    }
    let ([hours, minutes, seconds], fraction) = clock(bytes, sign + 1, end)?;
    let whole = hours * 3600 + minutes * 60 + seconds;
    let offset = if whole == 0 {
        0
    } else {
        whole * MICROS + fraction
    };
    let offset = if bytes[sign] == b'-' { -offset } else { offset };
    (offset.abs() < DAY * MICROS).then_some((fields, micro, offset))
}

/// `clock` returns `[hour, minute, second]` and the fraction in microseconds of the bytes from
/// `start` to `end`. `clock` skips the one byte behind a two-digit field when that byte lies at
/// `end - 1` or at `end`, and a byte past the end of `bytes` reads as a NUL.
fn clock(bytes: &[u8], start: usize, end: usize) -> Option<([i64; 3], i64)> {
    let mut fields = [0; 3];
    let mut at = start;
    for index in 0..3 {
        fields[index] = digits(bytes, &mut at, 2)?;
        let byte = byte_at(bytes, at);
        at += 1;
        if at >= end {
            return Some((fields, 0));
        }
        match byte {
            b':' => {}
            b'.' => break,
            _ => return None,
        }
    }
    let remains = end - at;
    if remains != 3 && remains != 6 {
        return None;
    }
    let fraction = digits(bytes, &mut at, remains)?;
    Some((
        fields,
        if remains == 3 {
            fraction * 1000
        } else {
            fraction
        },
    ))
}

fn digits(bytes: &[u8], at: &mut usize, count: usize) -> Option<i64> {
    let mut value = 0;
    for _ in 0..count {
        let digit = byte_at(bytes, *at).wrapping_sub(b'0');
        if digit > 9 {
            return None;
        }
        value = value * 10 + i64::from(digit);
        *at += 1;
    }
    Some(value)
}

fn byte_at(bytes: &[u8], at: usize) -> u8 {
    bytes.get(at).copied().unwrap_or(0)
}
