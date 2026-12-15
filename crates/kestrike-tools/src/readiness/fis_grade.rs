//! The grade of one item from a judged fault-injection episode. The evidence `ev` holds the
//! receipt's section under `episode`, the lane flag under `lane` and the episode's `identity`;
//! with a lane receipt it also holds `revision`, `reasons`, `drift`, `lane_manifest`,
//! `profile_sha256`, `fis_profiles_sha256` and the lane's `observed` events.

use super::{FIS_DOUBTS, VERDICT_GRADES, bound, graded, unusable};
use crate::fis_controller::ROLE;
use crate::hit_gate::binding::got;
use crate::hit_gate::{Refusal, integer};
use crate::json::{Integer, Object, Value};
use crate::python;
use crate::text::{Text, text};

const ABSENT: &str = "no fault-injection episode";

const SECTION: &str = "the episode's section";

const EVENT: &str = "an observed event";

const LANE: &str = "the lane receipt's section";

const EVIDENCE: &str = "the fault-injection evidence";

const IDENTITY: &str = "the episode's identity";

fn no_object(what: &str) -> Refusal {
    Refusal::fault(text!(what, " is no object"))
}

fn object<'a>(value: &'a Value, what: &str) -> Result<&'a Object, Refusal> {
    match value {
        Value::Object(object) => Ok(object),
        _ => Err(no_object(what)),
    }
}

fn member<'a>(object: &'a Object, key: &str, what: &str) -> Result<&'a Value, Refusal> {
    object
        .get(key)
        .ok_or_else(|| Refusal::fault(text!(what, " holds no ", key)))
}

fn subscript<'a>(value: &'a Value, key: &str, what: &str) -> Result<&'a Value, Refusal> {
    member(object(value, what)?, key, what)
}

fn reads(value: &Value, text: &str) -> bool {
    python::equal(value, &Value::String(Text::from(text)))
}

fn ordinal(value: &Value) -> Option<&Integer> {
    match value {
        Value::Integer(found) if integer(value, None, None) => Some(found),
        _ => None,
    }
}

/// `failed_injection` is whether the section's `status` is `FAILED_TO_INJECT` or, where it is
/// not, its `verdict` is `INVALID`.
///
/// # Errors
///
/// A fault for a section that is no object, holds no `status`, or holds no `verdict` where its
/// status is another.
pub fn failed_injection(section: &Value) -> Result<bool, Refusal> {
    Ok(
        reads(subscript(section, "status", SECTION)?, "FAILED_TO_INJECT")
            || reads(subscript(section, "verdict", SECTION)?, "INVALID"),
    )
}

/// `lane_events` returns, in order, each member of each case's `observed` that is an object whose
/// `kind` is `observed`. `section` is the lane receipt's section that holds `cases`. Where `cases`
/// is no array it gives none, and a case that is no object, or whose `observed` is no array, gives
/// none. `lane_events` clones each matching event, so callers keep `section` within
/// [`crate::json::MAX_DEPTH`] levels.
///
/// # Errors
///
/// A fault for a section that is no object.
pub fn lane_events(section: &Value) -> Result<Vec<Value>, Refusal> {
    let Value::Array(cases) = got(object(section, LANE)?, "cases") else {
        return Ok(Vec::new());
    };
    let kind = Value::String(Text::from("observed"));
    Ok(cases
        .iter()
        .filter_map(|case| match case {
            Value::Object(case) => Some(got(case, "observed")),
            _ => None,
        })
        .filter_map(|observed| match observed {
            Value::Array(events) => Some(events),
            _ => None,
        })
        .flatten()
        .filter(
            |event| matches!(event, Value::Object(event) if python::equal(got(event, "kind"), &kind)),
        )
        .cloned()
        .collect())
}

/// `witnessed` reads `start_ordinal` and `end_ordinal` from an `effect_window` object and uses
/// null for both marks otherwise. An event stands past a mark where its `after` holds that mark
/// under [`ROLE`], the controller's latest mark when the lane appended the event; the event's
/// `ordinal`, the mark and the held mark are each a JSON integer that
/// [`crate::hit_gate::integer`] accepts with no bounds given, and the event's ordinal may be less
/// than, equal to or greater than the mark. `witnessed` returns `false` when no `timeout` is past
/// the start mark. Otherwise it returns `true` when the end mark is such an integer above the
/// least such timeout ordinal and a `restored` is past the end mark, or when `stop_under_fault` is
/// such an integer above that ordinal and equals the ordinal of a `stop` past the start mark.
/// `witnessed` reads the members of `events` regardless of their `kind`.
///
/// # Errors
///
/// `witnessed` returns a fault when `section` or a member of `events` is not an object.
pub fn witnessed(section: &Value, events: &[Value]) -> Result<bool, Refusal> {
    let section = object(section, SECTION)?;
    let (start, end) = match got(section, "effect_window") {
        Value::Object(window) => (got(window, "start_ordinal"), got(window, "end_ordinal")),
        _ => (&Value::Null, &Value::Null),
    };
    let events = events
        .iter()
        .map(|event| object(event, EVENT))
        .collect::<Result<Vec<_>, _>>()?;
    let Some(least) = past(&events, "timeout", start).into_iter().min() else {
        return Ok(false);
    };
    let restored =
        ordinal(end).is_some_and(|end| end > least) && !past(&events, "restored", end).is_empty();
    let stop = ordinal(got(section, "stop_under_fault"));
    Ok(restored
        || stop.is_some_and(|stop| stop > least && past(&events, "stop", start).contains(&stop)))
}

/// `past` returns the `ordinal` of each of `events` named `name` whose `after` holds `mark` under
/// [`ROLE`]; `ordinal` must accept the event's ordinal, `mark` and the held mark.
fn past<'a>(events: &[&'a Object], name: &str, mark: &Value) -> Vec<&'a Integer> {
    let Some(mark) = ordinal(mark) else {
        return Vec::new();
    };
    let name = Value::String(Text::from(name));
    events
        .iter()
        .filter(|event| python::equal(got(event, "name"), &name))
        .filter_map(|event| {
            let found = ordinal(got(event, "ordinal"))?;
            let Value::Object(after) = got(event, "after") else {
                return None;
            };
            (ordinal(got(after, ROLE)) == Some(mark)).then_some(found)
        })
        .collect()
}

/// `held_doubts` returns, in this order, each doubt that withholds `VERIFIED` from a held episode:
/// no `release_proof` that is `true`; a window the `observed` events of `ev` do not witness;
/// `records <key>` for each key in [`FIS_DOUBTS`] whose value in `section` satisfies
/// [`python::truthy`]; a `hardware_manifest` that is no object or whose `sha256` differs from
/// `ev.lane_manifest`; a `lane_receipt_sha256` that differs from `ev.identity.lane_sha256`; and a
/// `profile_sha256` or `fis_profiles_sha256` that differs from the same field of `ev`. Each
/// digest comparison uses [`python::equal`]. `held_doubts` reads missing section members as null,
/// and an `observed` that is an empty text or object as no events. `section` and `ev` nest within
/// [`crate::json::MAX_DEPTH`] levels.
///
/// # Errors
///
/// `held_doubts` returns a fault when `section` is not an object; when `ev` is not an object or
/// lacks `observed`, `identity`, `profile_sha256` or `fis_profiles_sha256`; when `ev` lacks
/// `lane_manifest` and `section.hardware_manifest` is an object; when `observed` is a number, a
/// boolean, null, a nonempty text or object, or an array with a member that is not an object; and
/// when `ev.identity` is not an object or lacks `lane_sha256`.
pub fn held_doubts(section: &Value, ev: &Value) -> Result<Vec<Text>, Refusal> {
    let fields = object(section, SECTION)?;
    let mut doubts = Vec::new();
    if !matches!(got(fields, "release_proof"), Value::Bool(true)) {
        doubts.push(Text::from("records no release proof"));
    }
    let observed = match subscript(ev, "observed", EVIDENCE)? {
        Value::Array(events) => events.as_slice(),
        Value::String(text) if text.is_empty() => &[],
        Value::Object(members) if members.is_empty() => &[],
        Value::String(_) | Value::Object(_) => return Err(no_object(EVENT)),
        _ => {
            return Err(Refusal::fault(Text::from(
                "the evidence's observed events are no list",
            )));
        }
    };
    if !witnessed(section, observed)? {
        doubts.push(Text::from(
            "names a fault window its lane receipt's observed events do not witness",
        ));
    }
    for key in FIS_DOUBTS {
        if python::truthy(got(fields, key)) {
            doubts.push(text!("records ", key));
        }
    }
    let manifest = match got(fields, "hardware_manifest") {
        Value::Object(manifest) => python::equal(
            got(manifest, "sha256"),
            subscript(ev, "lane_manifest", EVIDENCE)?,
        ),
        _ => false,
    };
    if !manifest {
        doubts.push(Text::from(
            "names another manifest than its lane receipt ran under",
        ));
    }
    let identity = subscript(ev, "identity", EVIDENCE)?;
    if !python::equal(
        got(fields, "lane_receipt_sha256"),
        subscript(identity, "lane_sha256", IDENTITY)?,
    ) {
        doubts.push(Text::from(
            "names no SHA-256 of the lane receipt judged here",
        ));
    }
    if !python::equal(
        got(fields, "profile_sha256"),
        subscript(ev, "profile_sha256", EVIDENCE)?,
    ) {
        doubts.push(Text::from(
            "names no digest of the pinned fault-injection profile",
        ));
    }
    if !python::equal(
        got(fields, "fis_profiles_sha256"),
        subscript(ev, "fis_profiles_sha256", EVIDENCE)?,
    ) {
        doubts.push(Text::from(
            "names no SHA-256 of the pinned fault-injection manifest file",
        ));
    }
    Ok(doubts)
}

/// `fis_grade` returns the grade of the first matching rule, in this order:
///
/// 1. a grade from [`unusable`];
/// 2. where [`python::truthy`] accepts `ev.lane`, a grade from [`bound`], and where [`bound`]
///    returns `None` and `ev.drift` is truthy, `STALE` with the drift entries joined by `; `;
/// 3. `MISSING` for a [`failed_injection`];
/// 4. `FAILED` for a verdict `DISPROVEN`;
/// 5. `UNVERIFIED` for truthy `ev.reasons`, naming the first;
/// 6. `UNVERIFIED` for a status other than `COMPLETED`, unless it is `HALTED` with `abort`
///    `stopped`;
/// 7. `UNVERIFIED` for a verdict `HELD` with [`held_doubts`] joined by `; `;
/// 8. otherwise the grade [`VERDICT_GRADES`] lists for `true` and the verdict, or `UNVERIFIED`.
///
/// Rules 2 to 8 grade with `ev.identity`. `ev` nests within [`crate::json::MAX_DEPTH`] levels.
///
/// # Errors
///
/// `fis_grade` passes on the faults of [`unusable`], [`bound`] and [`held_doubts`]. Once
/// [`unusable`] returns `None`, `fis_grade` returns a fault when `ev` is not an object or lacks
/// `episode`, `identity` or `lane`; when `ev.episode` is not an object or lacks `status` or
/// `verdict`; when rule 2 reads `ev.drift` and `ev` lacks it, or a truthy drift is a number, a
/// boolean or an array with a member that is not a text; when rule 5 reads `ev.reasons` and `ev`
/// lacks it, or truthy reasons are a number, a boolean or an object; and when rule 8 reads a
/// verdict that is an array or an object.
pub fn fis_grade(ev: Option<&Value>, revision: &Text) -> Result<Object, Refusal> {
    if let Some(stopped) = unusable(ev, Text::from(ABSENT))? {
        return Ok(stopped);
    }
    let ev = ev.unwrap_or(&Value::Null);
    let section = subscript(ev, "episode", EVIDENCE)?;
    let identity = subscript(ev, "identity", EVIDENCE)?;
    let fields = object(section, SECTION)?;
    let status = member(fields, "status", SECTION)?;
    let verdict = member(fields, "verdict", SECTION)?;
    let grade = |grade: &str, reason: Text| Ok(graded(grade, reason, identity.clone()));
    if python::truthy(subscript(ev, "lane", EVIDENCE)?) {
        if let Some(stale) = bound(ev, revision, Some(identity))? {
            return Ok(stale);
        }
        let drift = subscript(ev, "drift", EVIDENCE)?;
        if python::truthy(drift) {
            return grade("STALE", joined(drift)?);
        }
    }
    if failed_injection(section)? {
        return grade(
            "MISSING",
            text!(
                "the episode reads ",
                python::str_of(status),
                " ",
                python::str_of(verdict),
                ", so it reads MISSING"
            ),
        );
    }
    if reads(verdict, "DISPROVEN") {
        return grade(
            "FAILED",
            text!(
                "the episode reads DISPROVEN: ",
                python::str_of(got(fields, "first_failure"))
            ),
        );
    }
    let reasons = subscript(ev, "reasons", EVIDENCE)?;
    if python::truthy(reasons) {
        return grade(
            "UNVERIFIED",
            text!(
                "the hardware lane judge refuses its receipt: ",
                first(reasons)?
            ),
        );
    }
    if !reads(status, "COMPLETED")
        && !(reads(status, "HALTED") && reads(got(fields, "abort"), "stopped"))
    {
        return grade(
            "UNVERIFIED",
            text!(
                "the episode reads ",
                python::str_of(status),
                ", neither COMPLETED nor stopped by its own abort"
            ),
        );
    }
    if reads(verdict, "HELD") {
        let doubts = held_doubts(section, ev)?;
        if !doubts.is_empty() {
            return grade(
                "UNVERIFIED",
                text!("the HELD episode ", Text::join("; ", &doubts)),
            );
        }
    }
    let found = match verdict {
        Value::Array(_) | Value::Object(_) => {
            return Err(Refusal::fault(Text::from(
                "a verdict of an array or an object names no grade",
            )));
        }
        Value::String(verdict) => VERDICT_GRADES
            .iter()
            .find(|(causal, named, _)| *causal && *verdict == *named)
            .map(|(_, _, found)| *found),
        _ => None,
    };
    grade(
        found.unwrap_or("UNVERIFIED"),
        text!("the episode reads ", python::str_of(verdict)),
    )
}

/// `joined` writes the members [`python::iterated`] gives for `value`, each a text, with `; `
/// between each two.
fn joined(value: &Value) -> Result<Text, Refusal> {
    let members = python::iterated(value)
        .ok_or_else(|| Refusal::fault(Text::from("the evidence's drift is no list")))?;
    let texts = members
        .iter()
        .map(|member| match member {
            Value::String(text) => Ok(text),
            _ => Err(Refusal::fault(Text::from(
                "a drift of the evidence is no text",
            ))),
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Text::join("; ", texts))
}

fn first(reasons: &Value) -> Result<Text, Refusal> {
    let found = match reasons {
        Value::Array(items) => items.first().map(python::str_of),
        Value::String(text) => text
            .code_points()
            .next()
            .and_then(|code| Text::from_code_points([code])),
        _ => None,
    };
    found.ok_or_else(|| Refusal::fault(Text::from("the evidence's reasons hold no first member")))
}

#[cfg(test)]
#[path = "fis_grade_tests.rs"]
mod tests;
