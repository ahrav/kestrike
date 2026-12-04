//! This module checks the shape of a readiness inputs file and defines the readiness grades and the
//! rules that assign them. [`check_inputs`] refuses through [`need`] under the subject `inputs file`
//! at the first of its ten rules that fails; every other error here is a [`Refusal::fault`]. The
//! `*_KEYS` arrays stand for sets and hold their members in code point order; every other array
//! keeps the order in which a rule reads or reports it.

use std::collections::BTreeSet;
use std::ops::ControlFlow;

use super::{Context, GAMEDAYS, dated, filled, need};
use crate::acceptance::demoted;
use crate::gameday::PACKAGE;
use crate::hit_gate::Refusal;
use crate::json::{Integer, Object, Value};
use crate::measurement_frame::{COMMIT, digest, text};
use crate::python;
use crate::text::{Text, text};

pub const INPUT_KEYS: [&str; 10] = [
    "acceptance",
    "date",
    "exceptions",
    "fis",
    "gamedays",
    "hit_gate",
    "lanes",
    "reviews",
    "revision",
    "runbooks",
];

/// Each `gamedays` entry of an inputs file holds these keys; the entry of the package `GD-2` adds
/// [`RERUN_KEYS`].
pub const GAMEDAY_INPUT_KEYS: [&str; 4] = ["catalog_sha256", "id", "package_sha256", "record"];

/// The keys the inputs entry of the package `GD-2` adds to [`GAMEDAY_INPUT_KEYS`].
pub const RERUN_KEYS: [&str; 2] = ["evidence", "seal_sha256"];

pub const GRADES: [&str; 6] = [
    "VERIFIED",
    "FAILED",
    "STALE",
    "MISSING",
    "UNVERIFIED",
    "NOT APPLICABLE",
];

pub const REVIEW_GRADES: [&str; 5] = ["VERIFIED", "FAILED", "STALE", "MISSING", "UNVERIFIED"];

/// The grades from best to worst.
pub const ORDER: [&str; 6] = [
    "VERIFIED",
    "NOT APPLICABLE",
    "UNVERIFIED",
    "MISSING",
    "STALE",
    "FAILED",
];

/// The grades that resolve an item.
pub const RESOLVED: [&str; 2] = ["VERIFIED", "NOT APPLICABLE"];

/// Maps an acceptance cell's verdict to a grade.
pub const CELL_GRADES: [(&str, &str); 4] = [
    ("pass", "VERIFIED"),
    ("fail", "FAILED"),
    ("inconclusive", "UNVERIFIED"),
    ("unrun", "MISSING"),
];

/// Maps a hit-gate verdict to a grade.
pub const HIT_GRADES: [(&str, &str); 4] = [
    ("pass", "VERIFIED"),
    ("fail", "FAILED"),
    ("handoff", "FAILED"),
    ("inconclusive", "UNVERIFIED"),
];

/// Maps a run's causal flag and its verdict to a grade. A fault-injection episode and a rerun's
/// confirmation read the rows under `true`, and a game-day run those under whether its package's
/// mode is causal.
pub const VERDICT_GRADES: [(bool, &str, &str); 7] = [
    (true, "HELD", "VERIFIED"),
    (true, "DISPROVEN", "FAILED"),
    (true, "INCONCLUSIVE", "UNVERIFIED"),
    (false, "MET", "VERIFIED"),
    (false, "NOT_MET", "FAILED"),
    (false, "INCONCLUSIVE", "UNVERIFIED"),
    (false, "INVALID", "MISSING"),
];

pub const REVIEW_KEYS: [&str; 7] = [
    "artifact_sha256",
    "date",
    "grade",
    "item",
    "reason",
    "reviewer",
    "revision",
];

/// The members an accepted exception holds; [`check_inputs`] requires `item` alone.
pub const EXCEPTION_KEYS: [&str; 6] = [
    "approver",
    "compensating_control",
    "expiry",
    "item",
    "reason",
    "risk_owner",
];

/// The id of the gate whose citing item fails when the hit gate at the revision hands off
/// preservation, whether or not the gate is lifted.
pub const PRESERVATION: &str = "suffix-damage";

/// The id of the gate whose citing item, once the gate is lifted, takes the hit gate's grade while
/// that grade is no `VERIFIED`.
pub const REAL_PATH: &str = "real-path";

/// The prefixes of the item sources whose evidence carries a date.
pub const DATED: [&str; 2] = ["gameday:", "runbook:"];

/// The members of a `HELD` fault-injection episode that keep it unverified where
/// [`python::truthy`] accepts them.
pub const FIS_DOUBTS: [&str; 3] = ["quarantine", "custody_unknown", "fault_end_unconfirmed"];

const WHAT: &str = "inputs file";

const REVIEW: &str = "review";

fn ok(condition: bool, message: impl FnOnce() -> Text) -> Result<(), Refusal> {
    need(condition, message, WHAT)
}

fn fault(sentence: &str) -> Refusal {
    Refusal::fault(Text::from(sentence))
}

/// Applies ten rules in order: keys, revision, date, `acceptance` and `hit_gate`, `lanes`, `fis`,
/// `gamedays`, `runbooks`, `reviews`, `exceptions`. An absent member of the last six reads as
/// empty; a null one fails its rule. Every key of `runbooks` must be in `ids`: the caller reads the
/// runbook index that `ctx` pins, checks it with the record and the context, and passes its
/// entries' ids, or an empty set where the index's bytes are absent. The `reviews` rule holds the
/// ids of the record's reviewed items in one set of scalars and the reviews' items in another:
/// `1`, `1.0` and `true` are one member and every `NaN` is one member, so a `NaN` item names a
/// `NaN` id and two reviews of `NaN` items repeat one item.
///
/// # Errors
///
/// Returns the first failed rule's refusal; a refusal of an earlier rule comes ahead of a fault of
/// a later one. At the `fis` rule, while `inputs.fis` is absent or an object, returns a fault where
/// `ctx.fis` is no object, where its `profiles` is absent, a number, a boolean or null, and where
/// `profiles` is an array that holds an array or an object. An object `profiles` gives its keys as
/// the profiles' names, an array its texts and a text its code points, so a caller that needs the
/// manifest's own shape checks it first. At the `reviews` rule, whatever `inputs.reviews` holds,
/// returns a fault where `record.items` is missing or cannot be iterated, where one of its items is
/// no object or lacks `source`, and where an item whose source is `review` lacks `id` or holds an
/// array or object `id`. It returns a fault where a review of exactly [`REVIEW_KEYS`], behind
/// reviews that pass, names an array or object `item`.
pub fn check_inputs(
    inputs: &Value,
    record: &Object,
    ctx: &Context,
    ids: &BTreeSet<Text>,
) -> Result<(), Refusal> {
    let inputs = match inputs {
        Value::Object(inputs) if known_keys_with_revision(inputs) => inputs,
        _ => {
            return ok(false, || {
                text!("keys within ", bracketed("{", texts_of(&INPUT_KEYS), "}"))
            });
        }
    };
    ok(revision(at(inputs, "revision")), || {
        Text::from("no 40-hex revision")
    })?;
    ok(given(inputs.get("date")).is_none_or(dated), || {
        Text::from("date is no YYYY-MM-DD")
    })?;
    ok(
        ["acceptance", "hit_gate"]
            .iter()
            .all(|key| given(inputs.get(key)).is_none_or(text)),
        || Text::from("acceptance and hit_gate name files"),
    )?;
    ok(lanes_held(inputs.get("lanes")), || {
        Text::from("lanes are no distinct {job, module, evidence}")
    })?;
    ok(fis_held(inputs.get("fis"), ctx)?, || {
        Text::from(
            "fis maps fault-injection profile names to {episode, lane} receipt files, the lane null \
             only before a launch",
        )
    })?;
    ok(gamedays_held(inputs.get("gamedays")), || {
        text!(
            "gamedays are no distinct {id, package_sha256, catalog_sha256, record} of GD-1 to \
             GD-14, a ",
            PACKAGE,
            " entry with its seal_sha256 and its evidence directory or null"
        )
    })?;
    let runbooks = inputs.get("runbooks");
    let unknown = unknown_runbooks(runbooks, ids);
    ok(unknown.is_empty() && runbooks_held(runbooks), || {
        text!(
            "runbooks map runbook index ids to rehearsal record files; ",
            bracketed("[", unknown.iter().copied().cloned(), "]"),
            " are no index ids"
        )
    })?;
    let reviewed = reviewed(record)?;
    ok(reviews_held(inputs.get("reviews"), &reviewed)?, || {
        text!(
            "reviews are no distinct ",
            bracketed("[", texts_of(&REVIEW_KEYS), "]"),
            " of items whose source is review, each with a named reviewer and reason, a 40-hex \
             revision and a grade of ",
            bracketed("[", texts_of(&REVIEW_GRADES), "]")
        )
    })?;
    ok(exceptions_held(inputs.get("exceptions")), || {
        Text::from("exceptions are no list of objects naming an item")
    })
}

fn known_keys_with_revision(inputs: &Object) -> bool {
    inputs
        .iter()
        .all(|(key, _)| INPUT_KEYS.iter().any(|name| *key == *name))
        && inputs.get("revision").is_some()
}

fn given(member: Option<&Value>) -> Option<&Value> {
    member.filter(|value| !matches!(value, Value::Null))
}

fn bracketed(open: &str, texts: impl IntoIterator<Item = Text>, close: &str) -> Text {
    let reprs: Vec<_> = texts.into_iter().map(|text| text.repr()).collect();
    text!(open, reprs.join(", "), close)
}

fn texts_of<'a>(names: &'a [&str]) -> impl Iterator<Item = Text> + 'a {
    names.iter().map(|name| Text::from(*name))
}

fn revision(value: &Value) -> bool {
    matches!(value, Value::String(revision) if COMMIT.fullmatch(revision))
}

fn exactly(object: &Object, keys: &[&str]) -> bool {
    object.len() == keys.len() && keys.iter().all(|key| object.get(key).is_some())
}

fn at<'a>(object: &'a Object, key: &str) -> &'a Value {
    object.get(key).unwrap_or(&Value::Null)
}

fn is_text(value: &Value, names: &[&str]) -> bool {
    matches!(value, Value::String(found) if names.iter().any(|name| *found == *name))
}

fn list_of(member: Option<&Value>) -> Option<&[Value]> {
    match member {
        None => Some(&[]),
        Some(Value::Array(items)) => Some(items),
        Some(_) => None,
    }
}

fn lanes_held(lanes: Option<&Value>) -> bool {
    let Some(lanes) = list_of(lanes) else {
        return false;
    };
    let mut pairs = BTreeSet::new();
    for lane in lanes {
        let Value::Object(lane) = lane else {
            return false;
        };
        let (Value::String(job), module) = (at(lane, "job"), given(lane.get("module"))) else {
            return false;
        };
        let module = match module {
            None => None,
            Some(Value::String(module)) if !module.is_empty() => Some(module),
            Some(_) => return false,
        };
        if !(exactly(lane, &["evidence", "job", "module"])
            && !job.is_empty()
            && text(at(lane, "evidence"))
            && pairs.insert((job, module)))
        {
            return false;
        }
    }
    true
}

fn fis_held(fis: Option<&Value>, ctx: &Context) -> Result<bool, Refusal> {
    let fis = match fis {
        None => None,
        Some(Value::Object(fis)) => Some(fis),
        Some(_) => return Ok(false),
    };
    let profiles = profiles(ctx)?;
    Ok(fis
        .into_iter()
        .flat_map(Object::iter)
        .all(|(name, files)| profiles.contains(name) && files_held(files)))
}

/// The names a Python set of the context's `profiles` holds: an object's keys, an array's texts, or
/// a text's code points, each a name of one code point.
enum Profiles<'a> {
    Names(BTreeSet<&'a Text>),
    CodePoints(BTreeSet<u32>),
}

impl Profiles<'_> {
    fn contains(&self, name: &Text) -> bool {
        match self {
            Self::Names(names) => names.contains(name),
            Self::CodePoints(points) => {
                let mut codes = name.code_points();
                matches!((codes.next(), codes.next()), (Some(code), None) if points.contains(&code))
            }
        }
    }
}

fn profiles(ctx: &Context) -> Result<Profiles<'_>, Refusal> {
    let Value::Object(fis) = &ctx.fis else {
        return Err(fault("the fault-injection profiles are no object"));
    };
    match fis.get("profiles") {
        None => Err(fault("the fault-injection profiles hold no profiles")),
        Some(Value::Object(profiles)) => Ok(Profiles::Names(
            profiles.iter().map(|(name, _)| name).collect(),
        )),
        Some(Value::Array(members)) => {
            if members
                .iter()
                .any(|member| matches!(member, Value::Array(_) | Value::Object(_)))
            {
                return Err(fault(
                    "the fault-injection profiles' profiles hold an array or an object",
                ));
            }
            Ok(Profiles::Names(
                members
                    .iter()
                    .filter_map(|member| match member {
                        Value::String(name) => Some(name),
                        _ => None,
                    })
                    .collect(),
            ))
        }
        Some(Value::String(names)) => Ok(Profiles::CodePoints(names.code_points().collect())),
        Some(_) => Err(fault(
            "the fault-injection profiles' profiles cannot be iterated",
        )),
    }
}

fn files_held(files: &Value) -> bool {
    matches!(files, Value::Object(files) if exactly(files, &["episode", "lane"])
        && text(at(files, "episode"))
        && given(files.get("lane")).is_none_or(text))
}

fn gamedays_held(gamedays: Option<&Value>) -> bool {
    let Some(gamedays) = list_of(gamedays) else {
        return false;
    };
    if gamedays.len() > GAMEDAYS.len() {
        return false;
    }
    let mut ids = BTreeSet::new();
    gamedays
        .iter()
        .all(|gameday| gameday_held(gameday).is_some_and(|id| ids.insert(id)))
}

fn gameday_held(gameday: &Value) -> Option<&Text> {
    let Value::Object(gameday) = gameday else {
        return None;
    };
    let Some(Value::String(id)) = gameday.get("id") else {
        return None;
    };
    let rerun = *id == PACKAGE;
    let added: &[&str] = if rerun { &RERUN_KEYS } else { &[] };
    (GAMEDAYS.iter().any(|name| *id == *name)
        && gameday.len() == GAMEDAY_INPUT_KEYS.len() + added.len()
        && GAMEDAY_INPUT_KEYS
            .iter()
            .chain(added)
            .all(|key| gameday.get(key).is_some())
        && digest(at(gameday, "package_sha256"))
        && digest(at(gameday, "catalog_sha256"))
        && text(at(gameday, "record"))
        && (!rerun
            || digest(at(gameday, "seal_sha256"))
                && given(gameday.get("evidence")).is_none_or(text)))
    .then_some(id)
}

fn unknown_runbooks<'a>(runbooks: Option<&'a Value>, ids: &BTreeSet<Text>) -> BTreeSet<&'a Text> {
    match runbooks {
        Some(Value::Object(runbooks)) => runbooks
            .iter()
            .map(|(id, _)| id)
            .filter(|id| !ids.contains(*id))
            .collect(),
        _ => BTreeSet::new(),
    }
}

fn runbooks_held(runbooks: Option<&Value>) -> bool {
    match runbooks {
        None => true,
        Some(Value::Object(runbooks)) => runbooks.iter().all(|(_, file)| text(file)),
        Some(_) => false,
    }
}

/// A scalar as a Python set holds it: `1`, `1.0` and `true` are one member, every `NaN` that
/// `json.loads` gives is one member, and a text matches only an equal text. [`member`] gives `None`
/// for an array or an object, which a Python set refuses as unhashable.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Member<'a> {
    Null,
    Whole(Integer),
    Real(u64),
    NotANumber,
    Text(&'a Text),
}

fn member(value: &Value) -> Option<Member<'_>> {
    Some(match value {
        Value::Null => Member::Null,
        Value::Bool(flag) => Member::Whole(Integer::from(u64::from(*flag))),
        Value::Integer(whole) => Member::Whole(whole.clone()),
        Value::Float(real) if real.is_nan() => Member::NotANumber,
        Value::Float(real) if real.is_finite() && real.fract() == 0.0 => {
            Member::Whole(python::int(value).expect("a finite float truncates to an integer"))
        }
        Value::Float(real) => Member::Real(real.to_bits()),
        Value::String(text) => Member::Text(text),
        Value::Array(_) | Value::Object(_) => return None,
    })
}

fn reviewed(record: &Object) -> Result<BTreeSet<Member<'_>>, Refusal> {
    let items = match record.get("items") {
        None => return Err(fault("the readiness record holds no items")),
        Some(Value::Array(items)) => items.as_slice(),
        Some(Value::String(items)) if items.is_empty() => &[],
        Some(Value::Object(items)) if items.is_empty() => &[],
        Some(Value::String(_) | Value::Object(_)) => {
            return Err(fault("an item of the readiness record is no object"));
        }
        Some(_) => return Err(fault("the readiness record's items cannot be iterated")),
    };
    let mut ids = BTreeSet::new();
    for item in items {
        let Value::Object(item) = item else {
            return Err(fault("an item of the readiness record is no object"));
        };
        let source = item
            .get("source")
            .ok_or_else(|| fault("an item of the readiness record holds no source"))?;
        if is_text(source, &[REVIEW]) {
            let id = item
                .get("id")
                .ok_or_else(|| fault("a reviewed item of the readiness record holds no id"))?;
            ids.insert(member(id).ok_or_else(|| {
                fault("a reviewed item of the readiness record holds an array or object id")
            })?);
        }
    }
    Ok(ids)
}

fn reviews_held(reviews: Option<&Value>, reviewed: &BTreeSet<Member>) -> Result<bool, Refusal> {
    let Some(reviews) = list_of(reviews) else {
        return Ok(false);
    };
    let mut items = BTreeSet::new();
    let mut distinct = true;
    for review in reviews {
        let Some(item) = review_held(review, reviewed)? else {
            return Ok(false);
        };
        distinct &= items.insert(item);
    }
    Ok(distinct)
}

fn review_held<'a>(
    review: &'a Value,
    reviewed: &BTreeSet<Member>,
) -> Result<Option<Member<'a>>, Refusal> {
    let Value::Object(review) = review else {
        return Ok(None);
    };
    if !exactly(review, &REVIEW_KEYS) {
        return Ok(None);
    }
    let item = member(at(review, "item"))
        .ok_or_else(|| fault("a review names an array or object item"))?;
    Ok((reviewed.contains(&item)
        && filled(at(review, "reviewer"))
        && revision(at(review, "revision"))
        && dated(at(review, "date"))
        && digest(at(review, "artifact_sha256"))
        && is_text(at(review, "grade"), &REVIEW_GRADES)
        && filled(at(review, "reason")))
    .then_some(item))
}

fn exceptions_held(exceptions: Option<&Value>) -> bool {
    list_of(exceptions).is_some_and(|exceptions| {
        exceptions
            .iter()
            .all(|exception| matches!(exception, Value::Object(exception) if exception.get("item").is_some()))
    })
}

/// `graded` inserts `grade`, `reason` and `identity` in that order; callers append further members.
pub fn graded(grade: &str, reason: Text, identity: Value) -> Object {
    grade_of(grade, Value::String(reason), identity)
}

fn grade_of(grade: &str, reason: Value, identity: Value) -> Object {
    let mut graded = Object::new();
    graded.insert("grade", Value::String(Text::from(grade)));
    graded.insert("reason", reason);
    graded.insert("identity", identity);
    graded
}

/// `unusable` returns a `MISSING` grade with reason `absent` and a null identity when `ev` is
/// `None` or null. For an object that holds `missing`, it returns an `UNVERIFIED` grade whose
/// reason is that member and whose identity is `{"read": <read>}` when [`python::truthy`] accepts
/// `read`, else null. It returns `None` for any other object and for an array or string that
/// does not contain `"missing"`. The caller passes an `ev` that nests within
/// [`crate::json::MAX_DEPTH`] levels: `unusable` copies the `missing` and `read` members by
/// recursion, once per level.
///
/// # Errors
///
/// `unusable` returns a fault for a number, a boolean, an array with a `"missing"` element, or a
/// string that contains the substring `"missing"`.
pub fn unusable(ev: Option<&Value>, absent: Text) -> Result<Option<Object>, Refusal> {
    let missing = Text::from("missing");
    match ev {
        None | Some(Value::Null) => Ok(Some(graded("MISSING", absent, Value::Null))),
        Some(Value::Object(ev)) => Ok(ev.get("missing").map(|reason| {
            let identity = match ev.get("read") {
                Some(read) if python::truthy(read) => {
                    let mut identity = Object::new();
                    identity.insert("read", read.clone());
                    Value::Object(identity)
                }
                _ => Value::Null,
            };
            grade_of("UNVERIFIED", reason.clone(), identity)
        })),
        Some(Value::Array(items)) => {
            if items.iter().any(|item| is_text(item, &["missing"])) {
                Err(fault("a list of evidence is read by the key missing"))
            } else {
                Ok(None)
            }
        }
        Some(Value::String(ev)) => {
            if ev.contains(&missing) {
                Err(fault("a text of evidence is read by the key missing"))
            } else {
                Ok(None)
            }
        }
        Some(_) => Err(fault("evidence of a number or a boolean holds no members")),
    }
}

/// `bound` returns an `UNVERIFIED` grade unless `evidence["revision"]` is a string that fully
/// matches `COMMIT`. For a matching string, it returns `None` if the string equals `revision` and
/// a `STALE` grade otherwise. The grade uses the `identity` argument if [`python::truthy`] accepts
/// it; otherwise it uses `evidence["identity"]`, defaulting to null if the key is absent. The
/// caller passes an `evidence` and an `identity` that nest within [`crate::json::MAX_DEPTH`]
/// levels: `bound` copies the identity and writes a cited revision of another form by recursion,
/// once per level.
///
/// # Errors
///
/// `bound` returns a fault if `evidence` has a non-object type.
pub fn bound(
    evidence: &Value,
    revision: &Text,
    identity: Option<&Value>,
) -> Result<Option<Object>, Refusal> {
    let Value::Object(evidence) = evidence else {
        return Err(fault(NO_OBJECT));
    };
    Ok(bound_object(evidence, revision, identity))
}

const NO_OBJECT: &str = "the evidence is no object";

fn bound_object(evidence: &Object, revision: &Text, identity: Option<&Value>) -> Option<Object> {
    let cited = at(evidence, "revision");
    let identity = || match identity {
        Some(identity) if python::truthy(identity) => identity.clone(),
        _ => at(evidence, "identity").clone(),
    };
    match cited {
        Value::String(cited) if COMMIT.fullmatch(cited) => (cited != revision).then(|| {
            graded(
                "STALE",
                text!("the evidence names revision ", cited, ", not ", revision),
                identity(),
            )
        }),
        _ => Some(graded(
            "UNVERIFIED",
            text!(
                "the evidence names no 40-hex revision: ",
                python::repr(cited)
            ),
            identity(),
        )),
    }
}

const NO_ACCEPTANCE: &str = "no acceptance inputs";

/// `acceptance_stop` returns the grade [`unusable`] gives the acceptance evidence `accepted` with
/// the reason `no acceptance inputs`. If [`unusable`] returns `None`, `acceptance_stop` returns
/// [`bound`]'s result, including `None` for a matching revision. The caller passes an `accepted`
/// that nests within [`crate::json::MAX_DEPTH`] levels, as [`unusable`] and [`bound`] require.
///
/// # Errors
///
/// `acceptance_stop` returns a fault for an `accepted` that is a number, a boolean, or an array or
/// a string, whether or not it holds `"missing"`. `None`, null and every object return a grade or
/// `None`.
pub fn acceptance_stop(
    accepted: Option<&Value>,
    revision: &Text,
) -> Result<Option<Object>, Refusal> {
    Ok(stop_or_receipt(accepted, revision)?.break_value())
}

fn stop_or_receipt<'a>(
    accepted: Option<&'a Value>,
    revision: &Text,
) -> Result<ControlFlow<Object, &'a Object>, Refusal> {
    if let Some(stopped) = unusable(accepted, Text::from(NO_ACCEPTANCE))? {
        return Ok(ControlFlow::Break(stopped));
    }
    let Some(Value::Object(evidence)) = accepted else {
        return Err(fault(NO_OBJECT));
    };
    Ok(bound_object(evidence, revision, None)
        .map_or(ControlFlow::Continue(evidence), ControlFlow::Break))
}

/// `acceptance_cell` returns any grade from [`acceptance_stop`]. Otherwise it reads
/// `kinds[kind].verdict` from the cell `accepted.receipt.classes[class].columns[column].structural`,
/// using `unrun` if `kinds` lacks `kind` or the kind lacks `verdict`. A cell's `reasons` that
/// [`python::truthy`] accepts demotes a passing verdict to `inconclusive`, and the grade's reason
/// then cites the first reason: an array's first item by [`python::str_of`], or a text's first
/// code point. It returns the [`CELL_GRADES`] match or `UNVERIFIED` for an unknown verdict, with
/// `accepted.identity`. `acceptance_cell` reads the first reason when [`demoted`]'s result compares
/// unequal to the raw verdict, including when the raw verdict is `NaN`. The caller passes an
/// `accepted` that nests within [`crate::json::MAX_DEPTH`] levels: `acceptance_cell` copies the
/// identity and writes the first reason by recursion, once per level.
///
/// # Errors
///
/// `acceptance_cell` propagates faults from [`acceptance_stop`]. It returns a fault if any member
/// along `accepted.receipt.classes[class].columns[column].structural` is missing or has a
/// non-object type, if that cell lacks an object-valued `kinds`, if `accepted` lacks `identity`, or
/// if the selected `kind` has a non-object type. It also returns a fault if `verdict` is an array
/// or object. When `acceptance_cell` reads the first reason, it requires `reasons` to be a nonempty
/// array or nonempty text.
pub fn acceptance_cell(
    accepted: Option<&Value>,
    class: &Text,
    column: &Text,
    kind: &Text,
    revision: &Text,
) -> Result<Object, Refusal> {
    let accepted = match stop_or_receipt(accepted, revision)? {
        ControlFlow::Continue(evidence) => evidence,
        ControlFlow::Break(stopped) => return Ok(stopped),
    };
    let cell = structural_cell(accepted, class, column)?;
    let Some(Value::Object(kinds)) = cell.get("kinds") else {
        return Err(fault("the acceptance cell holds no object kinds"));
    };
    let raw = match kinds.get_text(kind) {
        None => None,
        Some(Value::Object(kind)) => kind.get("verdict"),
        Some(_) => return Err(fault("a kind of the acceptance cell is no object")),
    };
    let unrun;
    let raw = match raw {
        Some(raw) => raw,
        None => {
            unrun = Value::String(Text::from("unrun"));
            &unrun
        }
    };
    if matches!(raw, Value::Array(_) | Value::Object(_)) {
        return Err(fault("an acceptance verdict is an array or an object"));
    }
    let reasons = at(cell, "reasons");
    let demoting: &[Value] = if python::truthy(reasons) {
        std::slice::from_ref(reasons)
    } else {
        &[]
    };
    let verdict = demoted(raw, demoting);
    let mut reason = text!("the acceptance cell reads ", python::str_of(raw));
    if !python::equal(&verdict, raw) {
        reason.push_str(", demoted by ");
        reason.push_text(&first_reason(reasons)?);
    }
    let grade = match &verdict {
        Value::String(verdict) => CELL_GRADES
            .iter()
            .find(|(name, _)| *verdict == *name)
            .map_or("UNVERIFIED", |(_, grade)| grade),
        _ => "UNVERIFIED",
    };
    let identity = accepted
        .get("identity")
        .ok_or_else(|| fault("the acceptance evidence holds no identity"))?;
    Ok(graded(grade, reason, identity.clone()))
}

enum Step<'a> {
    Fixed(&'static str),
    Given(&'a Text),
}

fn structural_cell<'a>(
    accepted: &'a Object,
    class: &Text,
    column: &Text,
) -> Result<&'a Object, Refusal> {
    let mut cell = accepted;
    for step in [
        Step::Fixed("receipt"),
        Step::Fixed("classes"),
        Step::Given(class),
        Step::Fixed("columns"),
        Step::Given(column),
        Step::Fixed("structural"),
    ] {
        let member = match step {
            Step::Fixed(key) => cell.get(key),
            Step::Given(key) => cell.get_text(key),
        };
        cell = match member {
            Some(Value::Object(member)) => member,
            _ => {
                let key = match step {
                    Step::Fixed(key) => Text::from(key).repr(),
                    Step::Given(key) => key.repr(),
                };
                return Err(Refusal::fault(text!(
                    "the acceptance cell's path holds no object ",
                    key
                )));
            }
        };
    }
    Ok(cell)
}

fn first_reason(reasons: &Value) -> Result<Text, Refusal> {
    let first = match reasons {
        Value::Array(items) => items.first().map(python::str_of),
        Value::String(reasons) => reasons
            .code_points()
            .next()
            .and_then(|code| Text::from_code_points([code])),
        _ => return Err(fault("the demoting reasons hold no first reason")),
    };
    first.ok_or_else(|| fault("the demoting reasons are empty"))
}

/// `dated_source` returns `Ok(true)` for the source `review` and for a string that starts with a
/// prefix of [`DATED`]. It returns `Ok(false)` for every other string and every falsy non-string
/// value.
///
/// # Errors
///
/// `dated_source` returns a fault when [`python::truthy`] accepts a non-string `source`.
pub fn dated_source(source: &Value) -> Result<bool, Refusal> {
    match source {
        Value::String(source) => Ok(*source == REVIEW
            || DATED
                .iter()
                .any(|prefix| source.starts_with(&Text::from(*prefix)))),
        source if python::truthy(source) => Err(fault("an item source is no text")),
        _ => Ok(false),
    }
}

/// `worst` returns the first of `grades` with the latest place in [`ORDER`], or `MISSING` for no
/// grade.
///
/// # Errors
///
/// `worst` returns a fault if any grade falls outside [`ORDER`].
pub fn worst(grades: &[Text]) -> Result<Text, Refusal> {
    let mut worst: Option<usize> = None;
    for grade in grades {
        let place = ORDER
            .iter()
            .position(|name| *grade == *name)
            .ok_or_else(|| {
                Refusal::fault(text!("the grade ", grade.repr(), " stands outside ORDER"))
            })?;
        worst = worst.max(Some(place));
    }
    Ok(Text::from(worst.map_or("MISSING", |place| ORDER[place])))
}

#[cfg(test)]
#[path = "inputs_tests.rs"]
mod tests;
