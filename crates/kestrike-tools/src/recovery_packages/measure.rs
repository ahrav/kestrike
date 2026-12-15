//! The measurements of one repeat, read from the details of its four printed lines, and the repeat's five
//! verdicts.
//!
//! [`measure`] takes a detail only where it matches its line's shape whole and each number stands inside
//! its source type in the spelling the case prints, so each number [`Measurements`] holds is the one value
//! its text spells. The checkpoint on the injection's line passes the same checks and is held as its text.
//! [`verdicts`] adds counts in 128 bits, where the sum of two 64-bit counts fits.

use regex::Captures;

use super::shapes::{CAPTURED_FIELDS, PERSISTED, RESIDUAL, RESIDUALS, RETAINED, RETIREMENT};
use super::{Injection, Refusal};
use crate::json::{Integer, Object, Value};
use crate::python;
use crate::text::Text;

const U32: u64 = u32::MAX as u64;

/// One printed line: the text behind `observe: <name> ` and the line's index among the complete lines of
/// the raw standard error artifact.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub detail: Text,
    pub position: usize,
}

/// The four lines of one repeat. `injection` is the line named by the injection's label.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lines {
    pub retained: Line,
    pub residual: Line,
    pub persisted: Line,
    pub injection: Line,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Checkpoint {
    slot: u64,
    session: u64,
    capture: u64,
    units: u64,
    entries: u64,
}

/// What the injection's line observed beside the checkpoint it followed.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Observed {
    Registers { cc: u64, csts: u64 },
    Killed { signal: u64, pid: u64 },
}

/// The numbers and words of one repeat's four lines. `split` holds the unaffected and the affected bytes,
/// which a retained line measures together or leaves both unmeasured.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Measurements {
    served: u64,
    eligible: u64,
    bytes: u64,
    wrong: u64,
    eligible_bytes: u64,
    damaged_units: u64,
    omitted: u64,
    installed: u64,
    reserved: u64,
    overlapping: u64,
    split: Option<(u64, u64)>,
    covered_miss: bool,
    first_hit_us: Option<u64>,
    session: u64,
    checkpoint_session: u64,
    authority: Text,
    coverage: Text,
    episode: Text,
    residuals: [i64; RESIDUALS.len()],
    retirement: [u64; RETIREMENT.len()],
    checkpoint: Text,
    captured: Checkpoint,
    persisted_installed: u64,
    persisted_omitted: u64,
    observed: Observed,
    after: Text,
}

fn misprinted(what: &str, shown: &str) -> Refusal {
    Refusal::refused(Text::from(format!(
        "the {what} {shown} is outside its type or not as the case prints it"
    )))
}

/// `text` as a count up to `high`, taken where `text` is the decimal text of its value.
fn number(text: &str, high: u64, what: &str) -> Result<u64, Refusal> {
    text.parse::<u64>()
        .ok()
        .filter(|value| *value <= high && value.to_string() == text)
        .ok_or_else(|| misprinted(what, &Text::from(text).repr()))
}

/// `signed` accepts canonical decimal `i64` text with an explicit sign. Zero must be `+0`; `signed`
/// refuses `-0`.
fn signed(text: &str, what: &str) -> Result<i64, Refusal> {
    text.parse::<i64>()
        .ok()
        .filter(|value| format!("{value:+}") == text)
        .ok_or_else(|| misprinted(what, &Text::from(text).repr()))
}

fn hexadecimal(text: &str, high: u64, what: &str) -> Result<u64, Refusal> {
    u64::from_str_radix(text, 16)
        .ok()
        .filter(|value| *value <= high && format!("{value:x}") == text)
        .ok_or_else(|| misprinted(what, &format!("0x{text}")))
}

fn checkpoint_fields(text: &str) -> Result<Checkpoint, Refusal> {
    let fields = CAPTURED_FIELDS.captures(text).ok_or_else(|| {
        Refusal::refused(Text::from(format!(
            "the checkpoint {} is off its shape",
            Text::from(text).repr()
        )))
    })?;
    Ok(Checkpoint {
        slot: number(&fields[1], U32, "checkpoint slot")?,
        session: number(&fields[2], u64::MAX, "checkpoint session")?,
        capture: number(&fields[3], U32, "checkpoint capture")?,
        units: number(&fields[4], U32, "checkpoint units")?,
        entries: number(&fields[5], u64::MAX, "checkpoint entries")?,
    })
}

/// `matched` returns a [`Refusal`] when `line.detail` holds a lone surrogate.
fn matched<'a>(name: &str, line: &'a Line, shape: &regex::Regex) -> Result<Captures<'a>, Refusal> {
    line.detail
        .to_str()
        .and_then(|detail| shape.captures(detail))
        .ok_or_else(|| {
            Refusal::refused(Text::from(format!(
                "the {name} line {} is off its shape",
                line.detail.repr()
            )))
        })
}

/// `measure` returns the first refusal. It checks line shapes in order: retained, residual, persisted,
/// then injection. It next refuses a retained line when exactly one of `unaffected_bytes` and
/// `affected_bytes` equals `unmeasured`. It then checks each number's range and spelling in the member
/// order of [`Measurements::value`], nested members in their own order, so the checkpoint of the
/// injection's line comes last.
///
/// A line shape failure quotes the offending detail with [`Text::repr`], which writes an unassigned
/// code point verbatim, where the script escapes each code point unassigned in its interpreter's
/// Unicode, which is 13.0 under Python 3.9. Before `measure` reads a checkpoint, the containing line
/// has matched its shape.
pub fn measure(injection: Injection, lines: &Lines) -> Result<Measurements, Refusal> {
    let retained = matched("retained", &lines.retained, &RETAINED)?;
    let residual = matched("residual", &lines.residual, &RESIDUAL)?;
    let persisted = matched("persisted", &lines.persisted, &PERSISTED)?;
    let injected = matched(injection.label(), &lines.injection, injection.shape())?;
    let (unaffected, affected) = (&retained["unaffected_bytes"], &retained["affected_bytes"]);
    if (unaffected == "unmeasured") != (affected == "unmeasured") {
        return Err(Refusal::refused(Text::from(format!(
            "the retained line measures one of its unaffected and affected bytes: ('{unaffected}', '{affected}')"
        ))));
    }
    let count = |name: &str, high: u64| number(&retained[name], high, name);
    let (served, eligible) = (count("served", u64::MAX)?, count("eligible", u64::MAX)?);
    let (bytes, wrong) = (count("bytes", u64::MAX)?, count("wrong", u64::MAX)?);
    let eligible_bytes = count("eligible_bytes", u64::MAX)?;
    let damaged_units = count("damaged_units", U32)?;
    let (omitted, installed) = (count("omitted", u64::MAX)?, count("installed", u64::MAX)?);
    let reserved = count("reserved", u64::MAX)?;
    let overlapping = count("overlapping", u64::MAX)?;
    let split = if unaffected == "unmeasured" {
        None
    } else {
        Some((
            number(unaffected, u64::MAX, "unaffected bytes")?,
            number(affected, u64::MAX, "affected bytes")?,
        ))
    };
    let first_hit_us = match &retained["first_hit_us"] {
        "none" => None,
        text => Some(number(text, u64::MAX, "first hit")?),
    };
    let session = hexadecimal(&retained["session"], u64::MAX, "recovered session")?;
    let checkpoint_session = hexadecimal(
        &retained["checkpoint_session"],
        u64::MAX,
        "checkpoint session",
    )?;
    let mut residuals = [0; RESIDUALS.len()];
    for (at, name) in RESIDUALS.iter().enumerate() {
        residuals[at] = signed(&residual[at + 1], name)?;
    }
    let mut retirement = [0; RETIREMENT.len()];
    for (at, name) in RETIREMENT.iter().enumerate() {
        retirement[at] = number(&residual[RESIDUALS.len() + at + 1], u64::MAX, name)?;
    }
    let captured = checkpoint_fields(&persisted[1])?;
    let persisted_installed = number(&persisted[2], u64::MAX, "installed")?;
    let persisted_omitted = number(&persisted[3], u64::MAX, "omitted")?;
    let observed = match injection {
        Injection::ControllerDisable => Observed::Registers {
            cc: hexadecimal(&injected[1], U32, "cc")?,
            csts: hexadecimal(&injected[2], U32, "csts")?,
        },
        Injection::Sigkill => Observed::Killed {
            signal: number(&injected[1], 255, "signal")?,
            pid: number(&injected[2], U32, "pid")?,
        },
    };
    checkpoint_fields(&injected[3])?;
    Ok(Measurements {
        served,
        eligible,
        bytes,
        wrong,
        eligible_bytes,
        damaged_units,
        omitted,
        installed,
        reserved,
        overlapping,
        split,
        covered_miss: &retained["covered_miss"] == "true",
        first_hit_us,
        session,
        checkpoint_session,
        authority: Text::from(&retained["authority"]),
        coverage: Text::from(&retained["coverage"]),
        episode: Text::from(&retained["episode"]),
        residuals,
        retirement,
        checkpoint: Text::from(&persisted[1]),
        captured,
        persisted_installed,
        persisted_omitted,
        observed,
        after: Text::from(&injected[3]),
    })
}

fn whole(value: u64) -> Value {
    Value::Integer(Integer::from(value))
}

fn optional(value: Option<u64>) -> Value {
    value.map_or(Value::Null, whole)
}

fn residue(value: i64) -> Value {
    let digits = value.unsigned_abs().to_string();
    Value::Integer(
        Integer::from_digits(value < 0, &digits).expect("a 64-bit value has 20 digits at most"),
    )
}

fn object<'a>(members: impl IntoIterator<Item = (&'a str, Value)>) -> Object {
    let mut object = Object::new();
    for (key, value) in members {
        object.insert(key, value);
    }
    object
}

impl Measurements {
    /// `value` returns the measurements as a decoded object of 23 members in this order: `served`,
    /// `eligible`, `bytes`, `wrong`, `eligible_bytes`, `damaged_units`, `omitted`, `installed`,
    /// `reserved`, `overlapping`, `unaffected_bytes`, `affected_bytes`, `covered_miss`,
    /// `first_hit_us`, `session`, `checkpoint_session`, `authority`, `coverage`, `episode`, and the
    /// four objects `residuals`, `retirement`, `persisted` and `injection`. `residuals` and
    /// `retirement` hold their members in the residual line's order; `persisted` holds `checkpoint`,
    /// `slot`, `session`, `capture`, `units`, `entries`, `installed` and `omitted`; `injection` holds
    /// `cc` and `csts` for a controller disable or `signal` and `pid` for a kill, then `after`. A
    /// member the lines leave unmeasured is `null`.
    #[must_use]
    pub fn value(&self) -> Value {
        let residuals = RESIDUALS.iter().copied().zip(self.residuals.map(residue));
        let retirement = RETIREMENT.iter().copied().zip(self.retirement.map(whole));
        let after = ("after", Value::String(self.after.clone()));
        let injection = match self.observed {
            Observed::Registers { cc, csts } => [("cc", whole(cc)), ("csts", whole(csts)), after],
            Observed::Killed { signal, pid } => {
                [("signal", whole(signal)), ("pid", whole(pid)), after]
            }
        };
        Value::Object(object([
            ("served", whole(self.served)),
            ("eligible", whole(self.eligible)),
            ("bytes", whole(self.bytes)),
            ("wrong", whole(self.wrong)),
            ("eligible_bytes", whole(self.eligible_bytes)),
            ("damaged_units", whole(self.damaged_units)),
            ("omitted", whole(self.omitted)),
            ("installed", whole(self.installed)),
            ("reserved", whole(self.reserved)),
            ("overlapping", whole(self.overlapping)),
            (
                "unaffected_bytes",
                optional(self.split.map(|split| split.0)),
            ),
            ("affected_bytes", optional(self.split.map(|split| split.1))),
            ("covered_miss", Value::Bool(self.covered_miss)),
            ("first_hit_us", optional(self.first_hit_us)),
            ("session", whole(self.session)),
            ("checkpoint_session", whole(self.checkpoint_session)),
            ("authority", Value::String(self.authority.clone())),
            ("coverage", Value::String(self.coverage.clone())),
            ("episode", Value::String(self.episode.clone())),
            ("residuals", Value::Object(object(residuals))),
            ("retirement", Value::Object(object(retirement))),
            (
                "persisted",
                Value::Object(object([
                    ("checkpoint", Value::String(self.checkpoint.clone())),
                    ("slot", whole(self.captured.slot)),
                    ("session", whole(self.captured.session)),
                    ("capture", whole(self.captured.capture)),
                    ("units", whole(self.captured.units)),
                    ("entries", whole(self.captured.entries)),
                    ("installed", whole(self.persisted_installed)),
                    ("omitted", whole(self.persisted_omitted)),
                ])),
            ),
            ("injection", Value::Object(object(injection))),
        ]))
    }

    pub fn episode(&self) -> &Text {
        &self.episode
    }

    pub fn authority(&self) -> &Text {
        &self.authority
    }

    pub fn coverage(&self) -> &Text {
        &self.coverage
    }
}

/// A kind's verdict from its rules in order, each holding (`Some(true)`), failing (`Some(false)`) or
/// unmeasured (`None`): the first failing rule is named even where an earlier rule is unmeasured.
fn judged<const N: usize>(rules: [(&str, Option<bool>); N]) -> Value {
    let verdict = match rules.iter().find(|(_, holds)| *holds == Some(false)) {
        Some((rule, _)) => format!("fail {rule}"),
        None if rules.iter().any(|(_, holds)| holds.is_none()) => "inconclusive".to_owned(),
        None => "pass".to_owned(),
    };
    Value::String(Text::from(verdict))
}

/// The five verdicts of one admitted repeat, each `pass`, `fail <rule>` or `inconclusive`.
///
/// `injection` and `lines` are the values `measure` read `measurements` from: `verdicts` reads the four
/// positions of `lines`, and `InjectionObserved` fails where `measurements` came from the other
/// injection than `injection`. `recorded` is the restoration the receipt's case entry carries, `null`
/// where it carries none, and `declared` the manifest case's. `RestorationObserved` is unmeasured for
/// every repeat, so containment is `fail <rule>` or `inconclusive`.
#[must_use]
pub fn verdicts(
    injection: Injection,
    lines: &Lines,
    measurements: &Measurements,
    recorded: &Value,
    declared: &Value,
) -> Object {
    let m = measurements;
    let sum = |left: u64, right: u64| u128::from(left) + u128::from(right);
    let follows = |line: &Line| lines.injection.position < line.position;
    let exact = match injection {
        Injection::ControllerDisable => matches!(
            m.observed,
            Observed::Registers { cc, csts } if cc & 1 == 0 && csts & 1 == 0
        ),
        Injection::Sigkill => matches!(m.observed, Observed::Killed { signal: 9, .. }),
    };
    let split = if m.damaged_units > 0 { None } else { m.split };
    let served_entry = u64::from(!m.covered_miss);
    object([
        (
            "safety",
            judged([
                ("ExactBytes", Some(m.wrong == 0)),
                ("CoveredObjectMisses", Some(m.covered_miss)),
                ("DisjointAllocation", Some(m.overlapping == 0)),
            ]),
        ),
        (
            "containment",
            judged([
                ("InjectionObserved", Some(exact)),
                (
                    "PersistenceWitnessed",
                    Some(m.checkpoint == m.after && follows(&lines.persisted)),
                ),
                (
                    "RestorationDeclared",
                    Some(python::equal(recorded, declared)),
                ),
                ("RestorationObserved", None),
            ]),
        ),
        (
            "retention",
            judged([
                (
                    "RetainedSetServed",
                    Some(m.served == m.eligible && m.eligible > 0),
                ),
                (
                    "RecoveredFromTheCheckpoint",
                    Some(
                        m.checkpoint_session == m.captured.session
                            && m.captured.session < m.session
                            && follows(&lines.retained),
                    ),
                ),
                (
                    "UnaffectedBytesServed",
                    split.map(|(unaffected, affected)| {
                        m.bytes == unaffected
                            && sum(unaffected, affected) == u128::from(m.eligible_bytes)
                    }),
                ),
                (
                    "LoadCounts",
                    Some(
                        m.installed == m.persisted_installed
                            && m.omitted == m.persisted_omitted
                            && sum(m.installed, m.omitted) == u128::from(m.captured.entries)
                            && u128::from(m.captured.entries) == sum(m.eligible, 1)
                            && u128::from(m.installed) == sum(m.eligible, served_entry),
                    ),
                ),
            ]),
        ),
        (
            "progress",
            judged([
                ("FirstWarmHit", Some(m.first_hit_us.is_some())),
                ("FillAtLive", Some(m.reserved > 0)),
            ]),
        ),
        (
            "residuals",
            judged([
                (
                    "ResidualsZero",
                    Some(m.residuals.iter().all(|residual| *residual == 0)),
                ),
                ("ResidualsAfterTheInjection", Some(follows(&lines.residual))),
            ]),
        ),
    ])
}

#[cfg(test)]
#[path = "measure_tests.rs"]
mod tests;
