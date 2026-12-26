//! The module grades each readiness item from the evidence its source names and ages a dated grade
//! against the judging day. `ev` is the judged evidence object: `acceptance`, `hit_gate`, `fis`,
//! `gamedays`, `packages`, `runbooks`, `runbook_status`, `runbook_open`, `reviews`, and `lanes`, an
//! array that holds one object of `job`, `module` and the judged `lane` for each lane of the inputs
//! file, in file order. [`graded`] builds every grade, and [`str_of`] formats every value a reason
//! names. [`source_grade`] refuses an item whose source no grader reads; every other error here is a
//! [`Refusal::fault`]. The functions take values nested at most [`crate::json::MAX_DEPTH`] levels,
//! the depth the JSON reader admits.

use std::borrow::Cow;
use std::ops::ControlFlow;

use super::verdict::day_number;
use super::{
    CELL_GRADES, Committed, Confirm, DELEGATE, GAMEDAY, GAMEDAYS, HIT_GRADES, ORDER, PRESERVATION,
    REAL_PATH, RUNBOOKS_ITEM, RUNBOOKS_SOURCE, acceptance_cell, acceptance_stop, bound,
    check_alarms, dated_source, fis_grade, gameday_grade, graded, unjudged, unlived, unusable,
};
use crate::acceptance::{LaneEntry, lane_verdict};
use crate::hit_gate::Refusal;
use crate::json::{Integer, Object, Value};
use crate::python::{self, str_of};
use crate::text::{Text, text};

const NO_CAMPAIGN: &str = "no hit-gate campaign";

fn fault(sentence: &str) -> Refusal {
    Refusal::fault(Text::from(sentence))
}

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

fn subscript<'v>(value: &'v Value, key: &str, what: &str) -> Result<&'v Value, Refusal> {
    member(object(value, what)?, key, what)
}

fn is(value: &Value, word: &str) -> bool {
    matches!(value, Value::String(text) if *text == word)
}

fn unhashable(value: &Value) -> bool {
    matches!(value, Value::Array(_) | Value::Object(_))
}

fn iterated<'v>(value: &'v Value, what: &str) -> Result<Cow<'v, [Value]>, Refusal> {
    python::iterated(value).ok_or_else(|| Refusal::fault(text!(what, " cannot be iterated")))
}

/// `joined` returns the texts of `members` in order, separated by `; `.
fn joined<'v>(members: impl IntoIterator<Item = &'v Value>, what: &str) -> Result<Text, Refusal> {
    let texts = members
        .into_iter()
        .map(|member| match member {
            Value::String(member) => Ok(member),
            _ => Err(Refusal::fault(text!(
                what,
                " holds a member that is no text"
            ))),
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Text::join("; ", texts))
}

/// `graded_as` returns the grade [`graded`] builds under `identity`, with its `grade` and `reason`
/// fields set to the JSON values `grade` and `reason`, since [`graded`] takes them as texts.
fn graded_as(grade: &Value, reason: &Value, identity: Value) -> Object {
    let mut built = graded("", Text::new(), identity);
    built.insert("grade", grade.clone());
    built.insert("reason", reason.clone());
    built
}

fn marked(mut result: Object, mark: &str) -> Object {
    result.insert(mark, Value::Bool(true));
    result
}

fn regraded(mut result: Object, grade: &str, reason: Text) -> Object {
    result.insert("grade", Value::String(Text::from(grade)));
    result.insert("reason", Value::String(reason));
    result
}

/// `hit_checked` returns `Break` with the grade [`unusable`] gives the hit-gate evidence `ev` or the
/// grade [`bound`] gives the receipt's `candidate` against `revision`, and otherwise `Continue`
/// with the receipt and the evidence's `identity`. A grade of [`bound`] carries that identity where
/// it is truthy, and null otherwise.
fn hit_checked<'v>(
    ev: Option<&'v Value>,
    revision: &Text,
) -> Result<ControlFlow<Object, (&'v Object, &'v Value)>, Refusal> {
    if let Some(stopped) = unusable(ev, Text::from(NO_CAMPAIGN))? {
        return Ok(ControlFlow::Break(stopped));
    }
    let ev = object(ev.unwrap_or(&Value::Null), "the hit-gate evidence")?;
    let receipt = object(
        member(ev, "receipt", "the hit-gate evidence")?,
        "the hit-gate receipt",
    )?;
    let mut candidate = Object::new();
    candidate.insert(
        "revision",
        receipt.get("candidate").cloned().unwrap_or(Value::Null),
    );
    let identity = member(ev, "identity", "the hit-gate evidence")?;
    Ok(
        match bound(&Value::Object(candidate), revision, Some(identity))? {
            Some(stale) => ControlFlow::Break(stale),
            None => ControlFlow::Continue((receipt, identity)),
        },
    )
}

/// `hit_stop` returns the grade [`unusable`] gives the hit-gate evidence `ev`, or else the grade
/// [`bound`] gives the receipt's `candidate` against `revision`, under the evidence's `identity`
/// where it is truthy and null otherwise. It returns `None` where the candidate is a text of 40
/// lowercase hexadecimal digits equal to `revision`. [`bound`] returns `UNVERIFIED` for a candidate that
/// fails that format check and `STALE` for a well-formed candidate that differs from `revision`.
///
/// # Errors
///
/// `hit_stop` propagates faults from [`unusable`]. If [`unusable`] returns `None`, `hit_stop`
/// returns a fault for evidence that is no object or lacks `receipt` or `identity`, and for a
/// receipt that is no object.
pub fn hit_stop(ev: Option<&Value>, revision: &Text) -> Result<Option<Object>, Refusal> {
    Ok(hit_checked(ev, revision)?.break_value())
}

/// `handoff_of` returns `None` where [`hit_stop`] gives a grade or the receipt holds no `handoff`,
/// and otherwise the receipt's `handoff` as it stands, `null` included. A caller that acts on a
/// handoff tests it with [`python::truthy`], as the preservation gate of [`source_grade`] tests
/// the bound receipt's `handoff`.
///
/// # Errors
///
/// `handoff_of` returns the faults of [`hit_stop`].
pub fn handoff_of(ev: Option<&Value>, revision: &Text) -> Result<Option<Value>, Refusal> {
    Ok(match hit_checked(ev, revision)? {
        ControlFlow::Break(_) => None,
        ControlFlow::Continue((receipt, _)) => receipt.get("handoff").cloned(),
    })
}

/// `phase` returns the part of a cell's name between its first and its second `/`, or the rest of
/// the name behind the first `/` where the name holds one alone.
fn phase(name: &Text) -> Result<Text, Refusal> {
    if !name.contains(&Text::from("/")) {
        return Err(Refusal::fault(text!(
            "the hit-gate cell ",
            name.repr(),
            " names no phase"
        )));
    }
    Ok(name.partition(b'/').1.partition(b'/').0)
}

/// `failed_outside` returns `true` if a cell outside the `publish` phase has a `verdict` of `fail`;
/// it stops at the first such cell.
fn failed_outside(cells: &Value, publish: &Value) -> Result<bool, Refusal> {
    for (name, cell) in object(cells, "the hit-gate cells")?.iter() {
        if python::equal(&Value::String(phase(name)?), publish) {
            continue;
        }
        if is(subscript(cell, "verdict", "a hit-gate cell")?, "fail") {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `hit_grade` returns the grade [`hit_stop`] gives, and otherwise the [`HIT_GRADES`] grade of the
/// receipt's `verdict`, or `UNVERIFIED` for a verdict missing from [`HIT_GRADES`], under the
/// evidence's `identity`. `publish` is the pacing phase the caller supplies; the phase of a cell is
/// the text between the first and the second `/` of its name, or all of the name behind a sole
/// `/`. A `handoff` verdict with a truthy receipt `handoff` becomes `fail` if `pacing.verdict` is
/// `handoff` or a cell whose phase differs from `publish` has a `verdict` of `fail`, and otherwise
/// `inconclusive`, since the preservation gate's item grades the handoff itself; in either case
/// `hit_grade` appends the handoff sentence to the reasons. The output reason names the verdict
/// and joins the truthy entries from the receipt's `reasons`, the pacing's `reason`, and the
/// appended handoff sentence with `; `.
///
/// # Errors
///
/// `hit_grade` propagates faults from [`hit_stop`]. It returns a fault for a receipt without
/// `verdict`, a truthy `pacing` that is no object, `reasons` that cannot be iterated, a truthy
/// reason that is no text, and a verdict of an array or an object. Where it reads the cells, it
/// returns a fault for a receipt without object `cells`, a cell name without `/`, and a cell outside
/// `publish` that is no object or lacks `verdict`; where it writes the handoff's sentence, for a
/// handoff that is no object or lacks `obligation` or `reason`.
pub fn hit_grade(ev: Option<&Value>, revision: &Text, publish: &Value) -> Result<Object, Refusal> {
    let (receipt, identity) = match hit_checked(ev, revision)? {
        ControlFlow::Break(stopped) => return Ok(stopped),
        ControlFlow::Continue(checked) => checked,
    };
    let mut verdict = Cow::Borrowed(member(receipt, "verdict", "the hit-gate receipt")?);
    let pacing = match receipt.get("pacing") {
        Some(pacing) if python::truthy(pacing) => Some(object(pacing, "the hit-gate pacing")?),
        _ => None,
    };
    let paced = |key: &str| pacing.and_then(|pacing| pacing.get(key));
    let listed = match receipt.get("reasons") {
        Some(reasons) => iterated(reasons, "the hit-gate reasons")?,
        None => Cow::Borrowed(&[][..]),
    };
    let mut handed = None;
    if is(&verdict, "handoff")
        && let Some(handoff) = receipt
            .get("handoff")
            .filter(|handoff| python::truthy(handoff))
    {
        let failed = paced("verdict").is_some_and(|paced| is(paced, "handoff"))
            || failed_outside(member(receipt, "cells", "the hit-gate receipt")?, publish)?;
        verdict = Cow::Owned(Value::String(Text::from(if failed {
            "fail"
        } else {
            "inconclusive"
        })));
        handed = Some(Value::String(text!(
            "preservation ",
            str_of(subscript(handoff, "obligation", "the handoff")?),
            " hands off: ",
            str_of(subscript(handoff, "reason", "the handoff")?)
        )));
    }
    let reasons = listed
        .iter()
        .chain([paced("reason").unwrap_or(&Value::Null)])
        .chain(handed.as_ref())
        .filter(|reason| python::truthy(reason));
    let why = joined(reasons, "the hit-gate reasons")?;
    if unhashable(&verdict) {
        return Err(fault("the hit-gate verdict is an array or an object"));
    }
    let grade = HIT_GRADES
        .iter()
        .find(|(name, _)| is(&verdict, name))
        .map_or("UNVERIFIED", |(_, grade)| grade);
    let mut reason = text!("the hit gate reads ", str_of(&verdict));
    if !why.is_empty() {
        reason.push_str(": ");
        reason.push_text(&why);
    }
    Ok(graded(grade, reason, identity.clone()))
}

/// `runbook_grade` uses the first entry in `entries` whose `id` equals `name`; `entries` is the
/// first list that [`read_index`](super::read_index) returns for the runbook index. For a truthy
/// `rehearsal`, the identity contains its `record_sha256` and `date`; otherwise the identity equals
/// `rehearsal`. The first matching rule determines the result:
///
/// 1. `runbook_status[name]` yields grade `STALE` for `STALE` and `UNVERIFIED` for `DRAFT`;
/// 2. if [`unusable`] returns a grade for the `name` lookup in `ev["runbooks"]`, `runbook_grade`
///    returns it;
/// 3. a mismatch between the supplied and recorded `record_sha256` yields `STALE`;
/// 4. any remaining status other than `VERIFIED` yields `UNVERIFIED` with the entry's
///    `limitations` in the reason;
/// 5. the first `runbook_open` reason whose prefix is `unlived(name, status)` followed by a comma
///    yields `UNVERIFIED` with the matching reason;
/// 6. otherwise `VERIFIED`.
///
/// # Errors
///
/// `runbook_grade` returns a fault for `ev` without `runbook_status` or `runbooks`, a status object
/// without a key equal to `name`, a `runbook_status` or `runbooks` value that is no object, a
/// missing matching entry, or an
/// entry before the match that is a non-object or lacks `id`. The matching entry must contain
/// `rehearsal`; a truthy `rehearsal` must be an object containing `record_sha256` and `date`. If
/// rule 2 continues, digest comparison requires the supplied record and the rehearsal each to be an
/// object containing `record_sha256`. Rule 4 requires `limitations` to be an iterable of text
/// values. Rule 5 requires `ev` to contain `runbook_open` as an iterable of text values. Faults of
/// [`unusable`] propagate.
pub fn runbook_grade(name: &Text, entries: &[Value], ev: &Object) -> Result<Object, Refusal> {
    let statuses = object(
        member(ev, "runbook_status", "the evidence")?,
        "the runbook statuses",
    )?;
    let status = statuses
        .get_text(name)
        .ok_or_else(|| Refusal::fault(text!("no runbook status names ", name.repr())))?;
    let supplied = object(member(ev, "runbooks", "the evidence")?, "the runbooks")?.get_text(name);
    let entry = index_entry(entries, name)?;
    let recorded = member(entry, "rehearsal", "the runbook index entry")?;
    let identity = if python::truthy(recorded) {
        let mut identity = Object::new();
        for key in ["record_sha256", "date"] {
            identity.insert(key, subscript(recorded, key, "the rehearsal")?.clone());
        }
        Value::Object(identity)
    } else {
        recorded.clone()
    };
    let grade = |grade: &str, reason: Text| Ok(graded(grade, reason, identity.clone()));
    let stale = is(status, "STALE");
    if stale || is(status, "DRAFT") {
        let reason = text!("runbook ", name, " is ", str_of(status));
        return grade(if stale { "STALE" } else { "UNVERIFIED" }, reason);
    }
    let absent = text!("no rehearsal record for runbook ", name);
    if let Some(stopped) = unusable(supplied, absent)? {
        return Ok(stopped);
    }
    let digest = subscript(
        supplied.unwrap_or(&Value::Null),
        "record_sha256",
        "the supplied record",
    )?;
    if !python::equal(
        digest,
        subscript(recorded, "record_sha256", "the rehearsal")?,
    ) {
        let reason = text!(
            "the supplied rehearsal record ",
            str_of(digest),
            " is not the one runbook ",
            name,
            " records"
        );
        return grade("STALE", reason);
    }
    if !is(status, "VERIFIED") {
        let limitations = member(entry, "limitations", "the runbook index entry")?;
        let limitations = joined(
            iterated(limitations, "the limitations")?.iter(),
            "the limitations",
        )?;
        return grade(
            "UNVERIFIED",
            text!("runbook ", name, " is ", str_of(status), ": ", limitations),
        );
    }
    let mut prefix = unlived(name, &str_of(status));
    prefix.push_str(",");
    let open = member(ev, "runbook_open", "the evidence")?;
    match first_opening(open, &prefix)? {
        Some(why) => grade("UNVERIFIED", why),
        None => grade("VERIFIED", text!("runbook ", name, " is ", str_of(status))),
    }
}

/// The member of a `VERIFIED` grade of [`runbooks_grade`] that holds the earliest rehearsal date
/// among the entries it graded, which [`valid_until`](super::valid_until) ages.
pub const OLDEST: &str = "oldest_rehearsal";

/// `runbooks_grade` grades `item`, the item [`RUNBOOKS_ITEM`], over the alarm catalog `ctx` holds
/// under its pin, by the first rule that applies:
///
/// 1. an absent catalog gives `MISSING`;
/// 2. catalog rows whose runbook no entry of `entries` names give `MISSING`, with each such row in
///    the reason, in the catalog's order, and behind them every entry the other rows name that
///    reads another grade than `VERIFIED`, graded as rule 4 grades it, in the order of `entries`;
/// 3. a catalog of no row gives `MISSING`;
/// 4. otherwise the worst grade, by [`ORDER`], over the entries the rows name, the first of them
///    in the order of `entries`: each entry's [`runbook_grade`], aged where `ageing` holds the
///    item's `max_age_days` and the judging day, as [`grade_item`] ages a dated grade, with the
///    aged reason behind `runbook <id>: `. A `VERIFIED` result holds, under [`OLDEST`], the
///    earliest rehearsal date among the graded entries beside the first entry's reason and
///    identity. A result of another grade names, behind its reason, every other entry that
///    reads another grade than `VERIFIED`, in the order of `entries`.
///
/// # Errors
///
/// `runbooks_grade` passes on the errors of [`check_alarms`] and [`runbook_grade`], and returns a
/// fault for an entry that is no object or holds no text `id`, a row that is no object or holds
/// no text `runbook`, a grade outside [`ORDER`] and, where it ages a grade, the faults of
/// [`grade_item`]'s ageing.
fn runbooks_grade(
    ctx: &Committed,
    entries: &[Value],
    ev: &Object,
    ageing: Option<(&Value, &Value)>,
) -> Result<Object, Refusal> {
    let missing = |reason: Text| Ok(graded("MISSING", reason, Value::Null));
    let Some(rows) = check_alarms(&ctx.context)? else {
        return missing(text!(
            "the alarm catalog is absent, so no row names a runbook for item ",
            RUNBOOKS_ITEM
        ));
    };
    let mut ids = Vec::new();
    for entry in entries {
        let what = "a runbook index entry";
        match member(object(entry, what)?, "id", what)? {
            Value::String(id) => ids.push(id),
            _ => return Err(fault("a runbook index entry's id is no text")),
        }
    }
    let (mut named, mut uncovered) = (Vec::new(), Vec::new());
    for (alarm, row) in rows.iter() {
        let what = "an alarm catalog row";
        let Value::String(runbook) = member(object(row, what)?, "runbook", what)? else {
            return Err(fault("an alarm catalog row's runbook is no text"));
        };
        if ids.contains(&runbook) {
            named.push(runbook);
        } else {
            uncovered.push(text!(
                "alarm ",
                alarm,
                " names runbook ",
                runbook,
                ", which has no index entry"
            ));
        }
    }
    let mut worst: Option<(usize, Object, &Text)> = None;
    let mut oldest: Option<Text> = None;
    let mut open = Vec::new();
    for id in ids.into_iter().filter(|id| named.contains(id)) {
        let mut grade = runbook_grade(id, entries, ev)?;
        if let Some((age, today)) = ageing
            && let Some((aged, reason)) = overage(&grade, age, today)?
        {
            grade = regraded(grade, aged, text!("runbook ", id, ": ", reason));
        }
        let read = member(&grade, "grade", "the grade")?;
        let place = ORDER.iter().position(|name| is(read, name));
        let place = place.ok_or_else(|| fault("a runbook's grade stands outside ORDER"))?;
        if let Some(Value::Object(identity)) = grade.get("identity")
            && let Some(Value::String(date)) = identity.get("date")
            && oldest.as_ref().is_none_or(|held| date < held)
        {
            oldest = Some(date.clone());
        }
        if place != 0 {
            open.push(id);
        }
        if worst.as_ref().is_none_or(|(held, ..)| place > *held) {
            worst = Some((place, grade, id));
        }
    }
    if !uncovered.is_empty() {
        let mut reason = Text::join("; ", &uncovered);
        if !open.is_empty() {
            reason = text!(reason, "; also unresolved: ", Text::join(", ", open));
        }
        return missing(reason);
    }
    match (worst, oldest) {
        (None, _) => missing(text!(
            "the alarm catalog holds no row, so item ",
            RUNBOOKS_ITEM,
            " names no runbook"
        )),
        (Some((0, mut grade, _)), Some(oldest)) => {
            grade.insert(OLDEST, Value::String(oldest));
            Ok(grade)
        }
        (Some((_, mut grade, shown)), _) => {
            open.retain(|id| *id != shown);
            if !open.is_empty() {
                let reason = str_of(member(&grade, "reason", "the grade")?);
                let also = text!(reason, "; also unresolved: ", Text::join(", ", open));
                grade.insert("reason", Value::String(also));
            }
            Ok(grade)
        }
    }
}

fn index_entry<'v>(entries: &'v [Value], name: &Text) -> Result<&'v Object, Refusal> {
    for found in entries {
        let entry = object(found, "a runbook index entry")?;
        if matches!(member(entry, "id", "a runbook index entry")?, Value::String(id) if id == name)
        {
            return Ok(entry);
        }
    }
    Err(Refusal::fault(text!("no index entry names ", name.repr())))
}

/// `first_opening` reads every member of `open` before it returns the first that starts with
/// `prefix`, so a member that is no text faults wherever it stands.
fn first_opening(open: &Value, prefix: &Text) -> Result<Option<Text>, Refusal> {
    let open = iterated(open, "the open runbook items")?;
    let mut first = None;
    for why in open.iter() {
        let Value::String(why) = why else {
            return Err(fault("an open runbook item is no text"));
        };
        if first.is_none() && why.starts_with(prefix) {
            first = Some(why.clone());
        }
    }
    Ok(first)
}

fn publish_phase(ctx: &Committed) -> Result<&Value, Refusal> {
    let qualification = subscript(&ctx.document, "qualification", "the hardware manifest")?;
    let pacing = subscript(qualification, "pacing", "the qualification")?;
    subscript(pacing, "phase", "the qualification's pacing")
}

fn review_grade(item: &Object, ev: &Object, revision: &Text) -> Result<Object, Refusal> {
    let reviews = object(member(ev, "reviews", "the evidence")?, "the reviews")?;
    let review = match member(item, "id", "the item")? {
        Value::String(id) => reviews.get_text(id),
        id if unhashable(id) => return Err(fault("an item id of an array or an object is no key")),
        _ => None,
    };
    let Some(review) = review.filter(|review| python::truthy(review)) else {
        return Ok(graded(
            "MISSING",
            Text::from("no reviewer entry"),
            Value::Null,
        ));
    };
    let mut identity = Object::new();
    for key in ["reviewer", "date", "artifact_sha256", "revision"] {
        identity.insert(key, subscript(review, key, "the review")?.clone());
    }
    let identity = Value::Object(identity);
    let result = match bound(review, revision, Some(&identity))? {
        Some(stale) => stale,
        None => graded_as(
            subscript(review, "grade", "the review")?,
            subscript(review, "reason", "the review")?,
            identity,
        ),
    };
    Ok(marked(result, "reviewer_graded"))
}

fn gate_grade(
    name: &Text,
    record: &Object,
    ctx: &Committed,
    ev: &Object,
    revision: &Text,
) -> Result<Object, Refusal> {
    if *name == PRESERVATION {
        let hit = member(ev, "hit_gate", "the evidence")?;
        if let ControlFlow::Continue((receipt, identity)) = hit_checked(Some(hit), revision)?
            && let Some(handoff) = receipt
                .get("handoff")
                .filter(|handoff| python::truthy(handoff))
        {
            let reason = text!(
                "the hit gate at the revision hands off preservation ",
                str_of(subscript(handoff, "obligation", "the handoff")?),
                ": ",
                str_of(subscript(handoff, "reason", "the handoff")?)
            );
            return Ok(graded("FAILED", reason, identity.clone()));
        }
    }
    let gates = object(member(record, "gates", "the record")?, "the record's gates")?;
    let gate = gates
        .get_text(name)
        .ok_or_else(|| Refusal::fault(text!("the record holds no gate ", name.repr())))?;
    if !python::truthy(subscript(gate, "lifted", "the gate")?) {
        return Ok(graded(
            "MISSING",
            text!("gate ", name, " is open"),
            Value::Null,
        ));
    }
    let publish = publish_phase(ctx)?;
    if *name == REAL_PATH {
        let hit = hit_grade(
            Some(member(ev, "hit_gate", "the evidence")?),
            revision,
            publish,
        )?;
        let grade = member(&hit, "grade", "the hit-gate grade")?;
        if !is(grade, "VERIFIED") {
            let reason = text!(
                "gate ",
                name,
                " is lifted, and the hit gate it qualifies reads ",
                str_of(grade),
                ": ",
                str_of(member(&hit, "reason", "the hit-gate grade")?)
            );
            let mut hit = hit;
            hit.insert("reason", Value::String(reason));
            return Ok(hit);
        }
    }
    Ok(graded(
        "VERIFIED",
        text!("gate ", name, " is lifted"),
        Value::Null,
    ))
}

/// `lane_entries` reads each member of `lanes` as an object of a text `job`, a `module` of null or
/// a text, and a `lane`.
fn lane_entries(lanes: &Value) -> Result<Vec<LaneEntry>, Refusal> {
    let Value::Array(lanes) = lanes else {
        return Err(fault("the evidence's lanes are no array"));
    };
    lanes
        .iter()
        .map(|lane| {
            let lane = object(lane, "a lane of the evidence")?;
            let Value::String(job) = member(lane, "job", "a lane of the evidence")? else {
                return Err(fault("a lane of the evidence names a job that is no text"));
            };
            let module = match member(lane, "module", "a lane of the evidence")? {
                Value::Null => None,
                Value::String(module) => Some(module.clone()),
                _ => {
                    return Err(fault(
                        "a lane of the evidence names a module that is no text",
                    ));
                }
            };
            let entry = member(lane, "lane", "a lane of the evidence")?.clone();
            Ok(LaneEntry {
                job: job.clone(),
                module,
                entry,
            })
        })
        .collect()
}

fn record_grade(
    id: &Text,
    ctx: &Committed,
    ev: &Object,
    revision: &Text,
) -> Result<Object, Refusal> {
    let catalog = &ctx.context.catalog;
    let entry = catalog
        .get_text(id)
        .ok_or_else(|| Refusal::fault(text!("the catalog holds no record ", id.repr())))?;
    let entry = object(entry, "the catalog record")?;
    let job = member(entry, "job", "the catalog record")?;
    let module = entry.get("module").unwrap_or(&Value::Null);
    let lanes = lane_entries(member(ev, "lanes", "the evidence")?)?;
    let named = |lane: &&LaneEntry| {
        matches!(job, Value::String(job) if *job == lane.job)
            && match (module, &lane.module) {
                (Value::Null, None) => true,
                (Value::String(module), Some(named)) => module == named,
                _ => false,
            }
    };
    let lane = lanes
        .iter()
        .rev()
        .find(named)
        .map(|lane| &lane.entry)
        .filter(|lane| **lane != Value::Null);
    if let Some(lane) = lane
        && let Some(stopped) = unusable(Some(lane), Text::new())?
    {
        return Ok(stopped);
    }
    let (verdict, reasons, identity) = lane_verdict(id, &lanes, catalog)?;
    if let Some(lane) = lane
        && let Some(stale) = bound(lane, revision, Some(&identity))?
    {
        return Ok(stale);
    }
    let (_, grade) = CELL_GRADES
        .iter()
        .find(|(name, _)| is(&verdict, name))
        .ok_or_else(|| {
            Refusal::fault(text!(
                "no cell grade reads the lane verdict ",
                str_of(&verdict)
            ))
        })?;
    let mut reason = joined(&reasons, "the lane reasons")?;
    if reason.is_empty() {
        reason = Text::from("credited");
    }
    Ok(graded(grade, reason, identity))
}

fn gameday_item_grade(
    item: &Object,
    package: &Text,
    ctx: &Committed,
    ev: &Object,
    revision: &Text,
    confirms: &[(&str, Confirm)],
) -> Result<Object, Refusal> {
    let runs = object(member(ev, "gamedays", "the evidence")?, "the game-day runs")?;
    let run = runs.get_text(package);
    let id = member(item, "id", "the item")?;
    let catalog = ctx
        .context
        .gamedays
        .as_ref()
        .ok_or_else(|| fault("the context holds no game-day catalog"))?;
    let place = GAMEDAYS
        .iter()
        .position(|name| *package == *name)
        .ok_or_else(|| Refusal::fault(text!(package.repr(), " is no game-day package")))?;
    let Value::Array(entries) = subscript(catalog, "entries", "the game-day catalog")? else {
        return Err(fault("the game-day catalog's entries are no array"));
    };
    let entry = entries
        .get(place)
        .ok_or_else(|| fault("the game-day catalog holds no entry at the package's place"))?;
    let entry = object(entry, "the game-day catalog entry")?;
    let packages = object(
        member(ev, "packages", "the evidence")?,
        "the package reports",
    )?;
    let reported = packages
        .get_text(package)
        .ok_or_else(|| Refusal::fault(text!("no package report names ", package.repr())))?;
    // `gameday_grade` checks the run's stop condition before reading the report's `digest`. For a
    // non-object report, `blank` defers the missing-`digest` fault until that read.
    let blank = Object::new();
    let reported = match reported {
        Value::Object(reported) => reported,
        _ => &blank,
    };
    let stopped = match run {
        None | Some(Value::Null) => true,
        Some(Value::Object(run)) => run.get("missing").is_some(),
        Some(_) => false,
    };
    let unnamed = Text::new();
    let id = match id {
        Value::String(id) => id,
        _ if stopped => &unnamed,
        _ => return Err(fault("a game-day item's id is no text")),
    };
    let result = gameday_grade(id, entry, run, revision, reported, confirms)?;
    Ok(if stopped {
        result
    } else {
        marked(result, "run_record_graded")
    })
}

/// `source_grade` grades one applicable item from the evidence its `source` names. `entries` holds
/// the runbook index's entries, which [`runbook_grade`] reads; `confirms` holds the package ids and
/// confirming functions that [`gameday_grade`] reads, and [`CONFIRMS`](super::CONFIRMS) is the
/// committed table. The first branch whose condition matches determines the grade:
///
/// 1. a null `source` returns `MISSING` with a reason that names the item's `gap_owner`;
/// 2. `review`: `MISSING` without a truthy entry of `reviews` for the item's id, else the grade
///    [`bound`] gives the entry under its `reviewer`, `date`, `artifact_sha256` and `revision`, or
///    the entry's own `grade` and `reason`; either marked `reviewer_graded`;
/// 3. `gate:<name>`: for [`PRESERVATION`], `FAILED` where [`handoff_of`] gives a truthy handoff;
///    `MISSING` for a gate the record does not lift; each lifted gate then reads
///    `ctx.document.qualification.pacing.phase`; for [`REAL_PATH`], a [`hit_grade`] under that
///    phase other than `VERIFIED` keeps its grade and identity and takes a reason naming the gate,
///    the hit grade's grade and its reason; otherwise `VERIFIED`;
/// 4. `<DELEGATE>:<class>/<column>`: [`acceptance_cell`] for an item whose `kind` is a text, and
///    the grade [`acceptance_stop`] gives for a `kind` of another type;
/// 5. `record:<id>`: the catalog record's lane, the last member of `lanes` with its `job` and
///    `module`; for a lane that is not null, the grade [`unusable`] gives it; then
///    [`lane_verdict`]; for a lane that is not null, the grade [`bound`] gives it under the
///    verdict's identity; else the [`CELL_GRADES`] grade with the reasons joined by `; ` or
///    `credited`;
/// 6. `runbook:<id>`: [`runbook_grade`] over `entries`; [`RUNBOOKS_SOURCE`]: the unaged grade of
///    `runbooks_grade` over the runbooks the alarm catalog's rows name;
/// 7. `<GAMEDAY>:<package>`: [`gameday_grade`] uses the catalog entry at the package's position in
///    [`GAMEDAYS`], marked `run_record_graded` when [`unusable`] returns `None` for the run;
/// 8. `hit-gate`: [`hit_grade`] under `ctx.document.qualification.pacing.phase` for any hit-gate
///    evidence;
/// 9. `fis:<profile>`: [`fis_grade`].
///
/// Every value `source_grade` reads nests within [`crate::json::MAX_DEPTH`] levels; [`gameday_grade`]
/// and [`unjudged`] take that bound from their caller.
///
/// # Errors
///
/// `source_grade` refuses unrecognized sources. It returns a fault for an item without `source`, a
/// `source` other than text or null, or a required member of the selected branch that is missing
/// or has the wrong type; for a document without `qualification.pacing.phase` behind a lifted gate
/// or a `hit-gate` source; for a delegate item whose `kind` is no text over a receipt bound to
/// `revision`, and for a game-day item whose `id` is no text over a run that [`unusable`] passes.
/// Each member of `lanes` must be an
/// object with a text `job`, a null or text `module` and a `lane`. It passes on the errors of the
/// functions it calls.
pub fn source_grade(
    item: &Object,
    record: &Object,
    ctx: &Committed,
    ev: &Object,
    revision: &Text,
    entries: &[Value],
    confirms: &[(&str, Confirm)],
) -> Result<Object, Refusal> {
    let source = match member(item, "source", "the item")? {
        Value::Null => {
            let owner = member(item, "gap_owner", "the item")?;
            let reason = text!("no source grades it yet; ", str_of(owner), " owns the gap");
            return Ok(graded("MISSING", reason, Value::Null));
        }
        Value::String(source) => source,
        _ => return Err(fault("an item's source is no text")),
    };
    let (head, rest) = source.partition(b':');
    if *source == "review" {
        return review_grade(item, ev, revision);
    }
    if head == "gate" {
        return gate_grade(&rest, record, ctx, ev, revision);
    }
    if head == DELEGATE {
        let (class, column) = rest.partition(b'/');
        let accepted = member(ev, "acceptance", "the evidence")?;
        return match member(item, "kind", "the item")? {
            Value::String(kind) => acceptance_cell(Some(accepted), &class, &column, kind, revision),
            _ => acceptance_stop(Some(accepted), revision)?
                .ok_or_else(|| fault("an item's kind is no text")),
        };
    }
    if head == "record" {
        return record_grade(&rest, ctx, ev, revision);
    }
    if *source == RUNBOOKS_SOURCE {
        return runbooks_grade(ctx, entries, ev, None);
    }
    if head == "runbook" {
        return runbook_grade(&rest, entries, ev);
    }
    if head == GAMEDAY {
        return gameday_item_grade(item, &rest, ctx, ev, revision, confirms);
    }
    if *source == "hit-gate" {
        let hit = member(ev, "hit_gate", "the evidence")?;
        return hit_grade(Some(hit), revision, publish_phase(ctx)?);
    }
    if head == "fis" {
        let fis = object(
            member(ev, "fis", "the evidence")?,
            "the fault-injection evidence",
        )?;
        return fis_grade(fis.get_text(&rest), revision);
    }
    let id = member(item, "id", "the item")?;
    Err(Refusal::refused(text!(
        "item ",
        str_of(id),
        " cites ",
        source,
        ", which no grader reads"
    )))
}

fn day_of(value: &Value, what: &str) -> Result<i64, Refusal> {
    let Value::String(date) = value else {
        return Err(Refusal::fault(text!(what, " is no text")));
    };
    day_number(date).ok_or_else(|| Refusal::fault(text!(what, " is no calendar date")))
}

/// When `applicability` differs from `applicable`, `grade_item` returns `NOT APPLICABLE` with its
/// `not_applicable` reason where its `approver` is truthy, and `MISSING` otherwise. An item of
/// the source [`RUNBOOKS_SOURCE`] takes the grade of `runbooks_grade` with each entry aged by the
/// item's `max_age_days` against the inputs' `date`, and returns through [`unjudged`]. Every other
/// item takes its [`source_grade`] under `inputs.revision`. A grade other than `VERIFIED`, a null
/// `max_age_days`, or a source for which [`dated_source`] returns false suffices to return through
/// [`unjudged`]. Otherwise the age is the count of calendar days from the identity's `date` to the
/// inputs' `date`: either date null or absent reads `UNVERIFIED`, a negative age reads
/// `UNVERIFIED`, an age above `max_age_days` reads `STALE`, and any other age returns through
/// [`unjudged`]. An aged grade keeps its identity and marks. `entries` and `confirms` reach
/// [`source_grade`], and `confirms` also reaches [`unjudged`], where a `VERIFIED` game-day grade
/// of a package that `confirms` names no function for reads `UNVERIFIED`. Every value `grade_item`
/// reads nests within [`crate::json::MAX_DEPTH`] levels, the bound it hands to [`source_grade`] and
/// [`unjudged`].
///
/// # Errors
///
/// `grade_item` returns a fault for an item without `applicability`, an applicability other than
/// `applicable` that is no object or lacks `approver`, or a truthy `approver` without
/// `not_applicable`. For an applicable item, `grade_item` requires a text `inputs.revision` and
/// faults after [`source_grade`] succeeds if the item lacks `max_age_days`. During age checking,
/// `grade_item` faults for a truthy identity that is not an object, a non-null date that fails
/// calendar-date parsing, or a `max_age_days` that cannot be compared with an integer. It passes
/// on the errors of [`source_grade`], [`dated_source`] and [`unjudged`].
pub fn grade_item(
    item: &Object,
    record: &Object,
    ctx: &Committed,
    ev: &Object,
    inputs: &Object,
    entries: &[Value],
    confirms: &[(&str, Confirm)],
) -> Result<Object, Refusal> {
    let applicability = member(item, "applicability", "the item")?;
    if !is(applicability, "applicable") {
        let approver = subscript(applicability, "approver", "the applicability")?;
        if python::truthy(approver) {
            let reason = subscript(applicability, "not_applicable", "the applicability")?;
            return Ok(graded_as(
                &Value::String(Text::from("NOT APPLICABLE")),
                reason,
                Value::Null,
            ));
        }
        let reason = Text::from("its not-applicable reason awaits an approver");
        return Ok(graded("MISSING", reason, Value::Null));
    }
    let Value::String(revision) = member(inputs, "revision", "the inputs")? else {
        return Err(fault("the inputs' revision is no text"));
    };
    let today = inputs.get("date").unwrap_or(&Value::Null);
    let result = if is(member(item, "source", "the item")?, RUNBOOKS_SOURCE) {
        let age = member(item, "max_age_days", "the item")?;
        runbooks_grade(ctx, entries, ev, Some((age, today)))?
    } else {
        source_grade(item, record, ctx, ev, revision, entries, confirms)?
    };
    let age = member(item, "max_age_days", "the item")?;
    let verified = is(member(&result, "grade", "the grade")?, "VERIFIED");
    if !verified || *age == Value::Null || !dated_source(member(item, "source", "the item")?)? {
        return unjudged(result, item, confirms);
    }
    match overage(&result, age, today)? {
        Some((grade, reason)) => Ok(regraded(result, grade, reason)),
        None => unjudged(result, item, confirms),
    }
}

/// `overage` returns the grade and the reason that the age `age` gives the `VERIFIED` grade
/// `result` on the judging day `today`, by the rules [`grade_item`] states: `UNVERIFIED` where
/// `today` or the identity's `date` is null or absent and where the date stands after `today`,
/// and `STALE` where the count of days between them is above `age`. It returns `None` for a grade
/// other than `VERIFIED`, a null `age` and an age the evidence is within.
fn overage(
    result: &Object,
    age: &Value,
    today: &Value,
) -> Result<Option<(&'static str, Text)>, Refusal> {
    if !is(member(result, "grade", "the grade")?, "VERIFIED") || *age == Value::Null {
        return Ok(None);
    }
    let when = match result.get("identity") {
        Some(identity) if python::truthy(identity) => object(identity, "the identity")?
            .get("date")
            .unwrap_or(&Value::Null),
        _ => &Value::Null,
    };
    if *today == Value::Null || *when == Value::Null {
        let reason = Text::from("the inputs or the evidence name no date to age it by");
        return Ok(Some(("UNVERIFIED", reason)));
    }
    let days = day_of(today, "the judging day")? - day_of(when, "the evidence's date")?;
    if days < 0 {
        let reason = text!(
            "the evidence is dated ",
            str_of(when),
            ", after the judging day ",
            str_of(today)
        );
        return Ok(Some(("UNVERIFIED", reason)));
    }
    let older = python::less(age, &Value::Integer(Integer::from(days.unsigned_abs())))
        .ok_or_else(|| fault("an age of evidence orders with no integer"))?;
    let reason = || {
        text!(
            "the evidence of ",
            str_of(when),
            " is older than ",
            str_of(age),
            " days"
        )
    };
    Ok(older.then(|| ("STALE", reason())))
}

#[cfg(test)]
#[path = "grades_tests.rs"]
mod tests;
