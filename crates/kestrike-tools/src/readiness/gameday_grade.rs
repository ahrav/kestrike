//! The grade of one readiness item from its game-day package's run record. [`gameday_grade`] binds the
//! record to its catalog entry, its catalog definition, the judged revision and its filled package,
//! hands the record to the package's confirming function in the table its caller passes, and reads
//! the verdict, the item's objective and the doubts into a grade that [`graded`] builds.
//! [`confirmation`] is the function [`CONFIRMS`] holds for [`PACKAGE`]. [`unjudged`] demotes a
//! `VERIFIED` grade of a game-day item whose package the table names no function for. Every error
//! these functions return is a [`Refusal::fault`]; [`gameday_grade`] returns a confirming function's
//! error as a fault with that function's sentence. The functions take values nested at most
//! [`crate::json::MAX_DEPTH`] levels, the depth the JSON reader admits.

use std::collections::BTreeMap;

use super::{GAMEDAY, VERDICT_GRADES, bound, filled, graded, same_person, unusable};
use crate::gameday::PACKAGE;
use crate::hit_gate::Refusal;
use crate::json::{Object, Value};
use crate::measurement_frame::canonical;
use crate::python::{self, str_of};
use crate::text::{Text, text};

/// A package's confirming function: from the evidence and its identity, an optional grade that
/// refuses the run record and an optional doubt that keeps a `VERIFIED` grade from standing.
/// [`gameday_grade`] returns a refusal ahead of reading the doubt, and reads an empty refusal or an
/// empty doubt as none.
pub type Confirm =
    fn(ev: &Value, identity: &Value) -> Result<(Option<Object>, Option<Text>), Refusal>;

/// The committed table of confirming functions: one pair for each package that a game-day judge
/// reruns, naming the packages that [`super::GAMEDAY_JUDGES`] names. Given this table, [`unjudged`]
/// demotes a `VERIFIED` grade of a game-day item whose package is any other than [`PACKAGE`].
pub const CONFIRMS: &[(&str, Confirm)] = &[(PACKAGE, confirmation)];

fn member<'v>(object: &'v Object, key: &str, owner: &str) -> Result<&'v Value, Refusal> {
    object
        .get(key)
        .ok_or_else(|| Refusal::fault(text!(owner, " holds no ", key)))
}

fn object<'v>(value: &'v Value, what: &str) -> Result<&'v Object, Refusal> {
    match value {
        Value::Object(object) => Ok(object),
        _ => Err(Refusal::fault(text!(what, " is no object"))),
    }
}

fn at<'v>(object: &'v Object, key: &str) -> &'v Value {
    object.get(key).unwrap_or(&Value::Null)
}

fn is(value: &Value, word: &str) -> bool {
    matches!(value, Value::String(found) if *found == word)
}

fn hashable(value: &Value, what: &str) -> Result<(), Refusal> {
    match value {
        Value::Array(_) | Value::Object(_) => Err(Refusal::fault(text!(
            what,
            " is an array or an object, which no set or key holds"
        ))),
        _ => Ok(()),
    }
}

/// A verdict that is no text has no row of [`VERDICT_GRADES`]; an array or an object faults.
fn verdict_grade(
    causal: bool,
    verdict: &Value,
    what: &str,
) -> Result<Option<&'static str>, Refusal> {
    hashable(verdict, what)?;
    Ok(VERDICT_GRADES
        .iter()
        .find(|(flag, word, _)| *flag == causal && is(verdict, word))
        .map(|(_, _, grade)| *grade))
}

/// The first pair of `confirms` whose package is `id` names the function. An id that is no text
/// names no package of `confirms`; an array or an object faults.
fn confirming(confirms: &[(&str, Confirm)], id: &Value) -> Result<Option<Confirm>, Refusal> {
    hashable(id, "the catalog entry's id")?;
    Ok(match id {
        Value::String(id) => confirms
            .iter()
            .find(|(package, _)| *id == *package)
            .map(|(_, confirm)| *confirm),
        _ => None,
    })
}

/// The reason a `blocked` gives as text: an array's first member written by [`str_of`] or a text's
/// first code point, none for a falsy `blocked`.
fn blocked_reason(blocked: &Value) -> Result<Option<Text>, Refusal> {
    match blocked {
        Value::Array(reasons) => Ok(reasons.first().map(str_of)),
        Value::String(reasons) => Ok(reasons
            .code_points()
            .next()
            .map(|code| Text::from_code_points([code]).expect("a code point of a text"))),
        blocked if !python::truthy(blocked) => Ok(None),
        _ => Err(Refusal::fault(Text::from(
            "the package report entry's blocked holds no first member",
        ))),
    }
}

/// The verdict that grades `item` outside the causal mode, with the clause that names its objective
/// when `verdict` is `MET` or `PARTIAL` and `objectives` is non-null. Causal mode returns
/// `(verdict.clone(), None)`.
fn summarized(
    item: &Text,
    causal: bool,
    verdict: &Value,
    objectives: &Value,
) -> (Value, Option<Text>) {
    let inconclusive = || Value::String(Text::from("INCONCLUSIVE"));
    if causal {
        return (verdict.clone(), None);
    }
    if (is(verdict, "MET") || is(verdict, "PARTIAL")) && *objectives != Value::Null {
        let objective = match objectives {
            Value::Object(objectives) => objectives.get_text(item).unwrap_or(verdict),
            _ => &Value::Null,
        };
        let clause = text!(
            " and its objective for ",
            item,
            " reads ",
            str_of(objective)
        );
        let decided = ["MET", "NOT_MET", "INVALID"]
            .iter()
            .any(|word| is(objective, word));
        return (
            if decided {
                objective.clone()
            } else {
                inconclusive()
            },
            Some(clause),
        );
    }
    if is(verdict, "PARTIAL") {
        return (inconclusive(), None);
    }
    (verdict.clone(), None)
}

/// `revision` is the revision under judgment, and `package` the check report's entry with `digest`
/// and `blocked`. Rules 1 to 8 apply in order, and rule 9 can demote the grade of rule 8:
///
/// 1. If [`unusable`] returns a grade for `ev`, return that grade.
/// 2. `MISSING` for a record whose `mode` or `id` differs from the entry's.
/// 3. `STALE` unless the inputs entry's `catalog_sha256` and the record's both equal `digest`.
/// 4. Return the grade [`bound`] gives the record, `revision` and `ev.identity`, where it gives one.
/// 5. `UNVERIFIED` for a record whose `package_sha256` differs from the inputs entry's.
/// 6. Return the refusal grade of the [`Confirm`] in the first pair of `confirms` whose package is
///    the entry's `id`, where that grade is nonempty.
/// 7. `MISSING` for a `run_status` of `FAILED_TO_INJECT` or a verdict of `INVALID`.
/// 8. The grade [`VERDICT_GRADES`] gives the entry's causal mode and the verdict, `UNVERIFIED` where
///    it gives none. Outside the causal mode, an item's objective decides a `MET` or `PARTIAL`
///    verdict when `objectives` is present and non-null, and a non-object `objectives` value
///    supplies a null objective. If `objectives` is absent or null, `PARTIAL` yields `INCONCLUSIVE`.
/// 9. A `VERIFIED` grade with a doubt reads `UNVERIFIED`. The doubts are a `run_status` other than
///    `COMPLETED`, the confirming function's doubt, a tabletop record that is not [`independent`],
///    and a truthy `blocked`, whose first array member or first code point of text is the reason.
///
/// Rules 2, 3, 5, 7, 8 and 9 carry `ev.identity`. The function takes `ev`, `entry` and `package`
/// each nested at most [`crate::json::MAX_DEPTH`] levels from its own top, a bound its caller holds.
///
/// # Errors
///
/// The function reads `entry.id` first and returns a fault where it is absent. It reads `entry.mode`,
/// `package.digest`, `ev.record` and `ev.identity` once `ev` is an object [`unusable`] passes,
/// `ev.input` once the record's mode and id match the entry's, and `package.blocked` only where the
/// grade of rule 8 is neither `FAILED` nor `MISSING`, and returns a fault where the member read is
/// absent. The function propagates faults from [`unusable`], and returns an error of the confirming
/// function as a fault with that error's sentence.
/// It also returns a fault for array or text evidence, a non-object record or inputs entry, an inputs
/// entry without `catalog_sha256` or `package_sha256`, an array or an object as either
/// `catalog_sha256`, `digest`, the entry's `id` or the verdict of rule 8, and a truthy `blocked` value
/// that is no array or text.
pub fn gameday_grade(
    item: &Text,
    entry: &Object,
    ev: Option<&Value>,
    revision: &Text,
    package: &Object,
    confirms: &[(&str, Confirm)],
) -> Result<Object, Refusal> {
    let id = member(entry, "id", "the catalog entry")?;
    if let Some(stopped) = unusable(ev, text!("no run record of ", str_of(id)))? {
        return Ok(stopped);
    }
    let Some(ev_value @ Value::Object(ev)) = ev else {
        return Err(Refusal::fault(Text::from("the evidence is no object")));
    };
    let run_value = member(ev, "record", "the evidence")?;
    let identity = member(ev, "identity", "the evidence")?;
    let digest = member(package, "digest", "the package report entry")?;
    let run = object(run_value, "the run record")?;
    let mode = member(entry, "mode", "the catalog entry")?;
    if !python::equal(at(run, "mode"), mode) || !python::equal(at(run, "id"), id) {
        let reason = text!(
            "a ",
            str_of(at(run, "mode")),
            " record of ",
            str_of(at(run, "id")),
            " offered for the ",
            str_of(mode),
            " package ",
            str_of(id),
            " is refused"
        );
        return Ok(graded("MISSING", reason, identity.clone()));
    }
    let input = object(member(ev, "input", "the evidence")?, "the inputs entry")?;
    let listed = member(input, "catalog_sha256", "the inputs entry")?;
    let named = at(run, "catalog_sha256");
    hashable(listed, "the inputs entry's catalog_sha256")?;
    hashable(named, "the run record's catalog_sha256")?;
    hashable(digest, "the package's digest")?;
    if !(python::same(listed, digest) && python::same(named, digest)) {
        let reason = text!(
            "the record names another catalog definition than the committed ",
            str_of(id),
            " package and its budgets, ",
            str_of(digest)
        );
        return Ok(graded("STALE", reason, identity.clone()));
    }
    if let Some(stale) = bound(run_value, revision, Some(identity))? {
        return Ok(stale);
    }
    let filled_package = member(input, "package_sha256", "the inputs entry")?;
    if !python::equal(at(run, "package_sha256"), filled_package) {
        let reason = Text::from("the record names another filled package than the inputs entry");
        return Ok(graded("UNVERIFIED", reason, identity.clone()));
    }
    let (refused, unconfirmed) = match confirming(confirms, id)? {
        Some(confirm) => confirm(ev_value, identity)
            .map_err(|refusal| Refusal::fault(refusal.sentence().clone()))?,
        None => (None, None),
    };
    if let Some(refused) = refused
        && !refused.is_empty()
    {
        return Ok(refused);
    }
    let (status, verdict) = (at(run, "run_status"), at(run, "verdict"));
    if is(status, "FAILED_TO_INJECT") || is(verdict, "INVALID") {
        let reason = text!(
            "the run reads ",
            str_of(status),
            " ",
            str_of(verdict),
            ": the fault was not injected or the run is invalid"
        );
        return Ok(graded("MISSING", reason, identity.clone()));
    }
    let causal = is(mode, "causal");
    let mut reason = text!(str_of(id), " reads ", str_of(verdict));
    let (verdict, clause) = summarized(item, causal, verdict, at(run, "objectives"));
    if let Some(clause) = clause {
        reason.push_text(&clause);
    }
    let grade =
        verdict_grade(causal, &verdict, "the run record's verdict")?.unwrap_or("UNVERIFIED");
    if grade == "FAILED" || grade == "MISSING" {
        return Ok(graded(grade, reason, identity.clone()));
    }
    let mut doubts = Vec::new();
    if !is(status, "COMPLETED") {
        doubts.push(text!("the run reads ", str_of(status), ", not COMPLETED"));
    }
    if let Some(doubt) = unconfirmed
        && !doubt.is_empty()
    {
        doubts.push(doubt);
    }
    if is(mode, "tabletop") && !independent(run_value)? {
        doubts.push(Text::from(
            "the tabletop names no executor apart from its author",
        ));
    }
    let blocked = member(package, "blocked", "the package report entry")?;
    if let Some(first) = blocked_reason(blocked)? {
        doubts.push(text!("the committed package is blocked: ", first));
    }
    if !doubts.is_empty() && grade == "VERIFIED" {
        let reason = text!(reason, ", but ", Text::join("; ", &doubts));
        return Ok(graded("UNVERIFIED", reason, identity.clone()));
    }
    Ok(graded(grade, reason, identity.clone()))
}

/// `confirmation` holds the run record `ev.record` to the seal `ev.input.seal_sha256` pins and to
/// the rerun's result `ev.rerun`. It returns a `MISSING` refusal where the record's `seal.sha256`,
/// null where `seal` is no object, differs from the pinned seal. Where the result holds `missing`,
/// a text there is the doubt and a falsy value that is no text gives neither a refusal nor a doubt.
/// It returns a `MISSING` refusal where the rerun's record's seal differs from the pinned seal; and,
/// where a key of either record is absent from the other or holds another [`canonical`] value
/// there, a refusal that names those keys in code point order, `FAILED` where the rerun's verdict
/// grades `FAILED` under the causal mode and `MISSING` otherwise. A record the rerun reproduces
/// under the pinned seal yields `(None, None)`. Each refusal carries `identity`. The function takes
/// `ev` and `identity` each nested at most [`crate::json::MAX_DEPTH`] levels from its own top, a
/// bound its caller holds.
///
/// # Errors
///
/// The function returns a fault for evidence that is no object or lacks `record`, `input` or
/// `rerun`, an inputs entry that is no object or lacks `seal_sha256`, a record or a rerun's result
/// that is no object, a truthy `missing` that is no text, a rerun's result that lacks both
/// `missing` and `record`, a rerun's record that is no object, lacks `seal` or holds a `seal` that
/// is no object or lacks `sha256`, and, where the records differ, a rerun's record without
/// `verdict` or `run_status` or with a verdict that is an array or an object.
pub fn confirmation(
    ev: &Value,
    identity: &Value,
) -> Result<(Option<Object>, Option<Text>), Refusal> {
    let ev = object(ev, "the evidence")?;
    let run = member(ev, "record", "the evidence")?;
    let input = object(member(ev, "input", "the evidence")?, "the inputs entry")?;
    let pinned = member(input, "seal_sha256", "the inputs entry")?;
    let again = member(ev, "rerun", "the evidence")?;
    let run = object(run, "the run record")?;
    let stated = match at(run, "seal") {
        Value::Object(seal) => at(seal, "sha256"),
        _ => &Value::Null,
    };
    if !python::equal(stated, pinned) {
        let reason = text!(
            "the record's seal ",
            str_of(stated),
            " differs from the seal_sha256 ",
            str_of(pinned),
            " its inputs entry pins: the record is refused"
        );
        return Ok((Some(graded("MISSING", reason, identity.clone())), None));
    }
    let again = object(again, "the rerun's result")?;
    if let Some(missing) = again.get("missing") {
        return match missing {
            Value::String(missing) => Ok((None, Some(missing.clone()))),
            missing if !python::truthy(missing) => Ok((None, None)),
            _ => Err(Refusal::fault(Text::from(
                "the rerun's missing is true and no text",
            ))),
        };
    }
    let judged = object(
        member(again, "record", "the rerun's result")?,
        "the rerun's record",
    )?;
    let seal = object(
        member(judged, "seal", "the rerun's record")?,
        "the rerun's seal",
    )?;
    let sealed = member(seal, "sha256", "the rerun's seal")?;
    if !python::equal(sealed, pinned) {
        let reason = text!(
            "the evidence's seal ",
            str_of(sealed),
            " differs from the seal_sha256 ",
            str_of(pinned),
            " its inputs entry pins: the collection was sealed again after the pinned seal, and the \
             record is refused"
        );
        return Ok((Some(graded("MISSING", reason, identity.clone())), None));
    }
    let mut keys: BTreeMap<&Text, [Option<&Value>; 2]> = BTreeMap::new();
    for (side, record) in [run, judged].into_iter().enumerate() {
        for (key, value) in record.iter() {
            keys.entry(key).or_default()[side] = Some(value);
        }
    }
    let differ: Vec<Value> = keys
        .into_iter()
        .filter(|(_, values)| match values {
            [Some(stated), Some(read)] => canonical(stated) != canonical(read),
            _ => true,
        })
        .map(|(key, _)| Value::String(key.clone()))
        .collect();
    if differ.is_empty() {
        return Ok((None, None));
    }
    let verdict = member(judged, "verdict", "the rerun's record")?;
    let grade = match verdict_grade(true, verdict, "the rerun's verdict")? {
        Some("FAILED") => "FAILED",
        _ => "MISSING",
    };
    let status = member(judged, "run_status", "the rerun's record")?;
    let reason = text!(
        "the record states ",
        str_of(at(run, "run_status")),
        " ",
        str_of(at(run, "verdict")),
        " and the game-day judge's rerun over the evidence reads ",
        str_of(status),
        " ",
        str_of(verdict),
        ": the record differs from the rerun's in ",
        python::repr(&Value::Array(differ)),
        " and is refused"
    );
    Ok((Some(graded(grade, reason, identity.clone())), None))
}

/// `independent` is true where the run record's `executor` and `author` are each [`filled`] and
/// [`same_person`] reads them as two people.
///
/// # Errors
///
/// The function returns a fault for a run record that is no object.
pub fn independent(run: &Value) -> Result<bool, Refusal> {
    let run = object(run, "the run record")?;
    Ok(match (at(run, "executor"), at(run, "author")) {
        (executor @ Value::String(named), author @ Value::String(writer))
            if filled(executor) && filled(author) =>
        {
            !same_person(named, writer)
        }
        _ => false,
    })
}

/// `unjudged` returns `result` unless its grade is `VERIFIED`, the item's `source` is a text whose
/// head before its first `:` is [`GAMEDAY`], and `confirms` holds no function for the name behind
/// that `:`. Then `unjudged` sets `result["grade"]` to `UNVERIFIED`, appends to `reason` that no
/// script re-derives that package's result, and sets `result["unjudged"]` to `true`. A falsy
/// `source` reads as an empty text. The function takes `result` nested at most
/// [`crate::json::MAX_DEPTH`] levels from its top, a bound its caller holds.
///
/// # Errors
///
/// The function returns a fault for an item without `source` or with a truthy `source` that is no
/// text, a result without `grade`, and a result without `reason` where it demotes the grade.
pub fn unjudged(
    mut result: Object,
    item: &Object,
    confirms: &[(&str, Confirm)],
) -> Result<Object, Refusal> {
    let source = match member(item, "source", "the item")? {
        Value::String(source) => source.clone(),
        source if !python::truthy(source) => Text::new(),
        _ => {
            return Err(Refusal::fault(Text::from(
                "the item's source is true and no text",
            )));
        }
    };
    let (head, name) = source.partition(b':');
    let grade = member(&result, "grade", "the result")?;
    if !is(grade, "VERIFIED") || head != GAMEDAY || confirms.iter().any(|(id, _)| name == *id) {
        return Ok(result);
    }
    let reason = text!(
        str_of(member(&result, "reason", "the result")?),
        ", unjudged: no script under scripts/ re-derives ",
        name,
        "'s result from its run records, so the producer's verdict is not verified"
    );
    result.insert("grade", Value::String(Text::from("UNVERIFIED")));
    result.insert("unjudged", Value::Bool(true));
    result.insert("reason", Value::String(reason));
    Ok(result)
}

#[cfg(test)]
#[path = "gameday_grade_tests.rs"]
mod tests;
