//! This module checks the shape of a readiness inputs file and defines the readiness grades and the
//! rules that assign them. [`check_inputs`] refuses through [`need`] under the subject `inputs file`
//! at the first of its ten rules that fails; every other error here is a [`Refusal::fault`]. The
//! `*_KEYS` arrays stand for sets and hold their members in code point order; every other array
//! keeps the order in which a rule reads or reports it.

use std::collections::BTreeSet;
use std::ops::ControlFlow;

use super::record::keyed;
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
/// empty; a null one fails its rule. Every key of `runbooks` must be in `ids` and, behind the
/// rule's other parts, in `rehearsed`: the caller reads the runbook index that `ctx` pins, checks
/// it with the record and the context, and passes its entries' ids and the ids of its entries that
/// record a rehearsal, or two empty sets where the index's bytes are absent. A key outside
/// `rehearsed` is refused with its own sentence, which names it. The `reviews` rule holds the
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
    rehearsed: &BTreeSet<Text>,
) -> Result<(), Refusal> {
    match misplaced(inputs, record, ctx, ids, rehearsed)? {
        None => Ok(()),
        Some(found) => ok(false, || found.sentence),
    }
}

/// What the first failed rule of [`check_inputs`] refuses: the rule's sentence, and the place of
/// the member that fails it.
#[derive(Debug)]
pub struct Misplaced {
    sentence: Text,
    place: Text,
}

impl Misplaced {
    /// The member at fault as a path from the file's top, such as `reviews[0].grade`, with what
    /// it holds and what it takes. A list's entries count from 0, and a quoted text is cut at
    /// [`SHOWN`] code points.
    pub fn place(&self) -> &Text {
        &self.place
    }
}

/// The longest quoted text of a place, in code points of its [`Text::repr`].
pub const SHOWN: usize = 64;

const COMMIT_FORM: &str = "40 digits of 0-9 and a-f";

const DIGEST_FORM: &str = "64 digits of 0-9 and a-f";

const DAY_FORM: &str = "a day as YYYY-MM-DD";

/// `misplaced` applies the ten rules of [`check_inputs`] in its order and returns the first
/// failed rule's sentence with the place of the first member that fails that rule, or `None`
/// where every rule holds.
///
/// # Errors
///
/// Returns the faults of [`check_inputs`], each at the rule that gives it there.
pub fn misplaced(
    inputs: &Value,
    record: &Object,
    ctx: &Context,
    ids: &BTreeSet<Text>,
    rehearsed: &BTreeSet<Text>,
) -> Result<Option<Misplaced>, Refusal> {
    let found = |sentence: Text, place: Text| Ok(Some(Misplaced { sentence, place }));
    let inputs = match keys_misplaced(inputs) {
        Ok(inputs) => inputs,
        Err(place) => {
            let sentence = text!("keys within ", bracketed("{", texts_of(&INPUT_KEYS), "}"));
            return found(sentence, place);
        }
    };
    if !revision(at(inputs, "revision")) {
        let place = holds("revision", at(inputs, "revision"), COMMIT_FORM);
        return found(Text::from("no 40-hex revision"), place);
    }
    if let Some(date) = given(inputs.get("date")).filter(|date| !dated(date)) {
        return found(
            Text::from("date is no YYYY-MM-DD"),
            holds("date", date, DAY_FORM),
        );
    }
    for key in ["acceptance", "hit_gate"] {
        if let Some(file) = given(inputs.get(key)).filter(|file| !text(file)) {
            return found(
                Text::from("acceptance and hit_gate name files"),
                holds(key, file, "a file's path"),
            );
        }
    }
    if let Some(place) = lanes_misplaced(inputs.get("lanes")) {
        return found(
            Text::from("lanes are no distinct {job, module, evidence}"),
            place,
        );
    }
    if let Some(place) = fis_misplaced(inputs.get("fis"), ctx)? {
        return found(
            Text::from(
                "fis maps fault-injection profile names to {episode, lane} receipt files, the lane \
                 null only before a launch",
            ),
            place,
        );
    }
    if let Some(place) = gamedays_misplaced(inputs.get("gamedays")) {
        return found(
            text!(
                "gamedays are no distinct {id, package_sha256, catalog_sha256, record} of GD-1 to \
                 GD-14, a ",
                PACKAGE,
                " entry with its seal_sha256 and its evidence directory or null"
            ),
            place,
        );
    }
    let runbooks = inputs.get("runbooks");
    let unknown = unknown_runbooks(runbooks, ids);
    if let Some(place) = runbooks_misplaced(runbooks, &unknown) {
        return found(
            text!(
                "runbooks map runbook index ids to rehearsal record files; ",
                bracketed("[", unknown.iter().copied().cloned(), "]"),
                " are no index ids"
            ),
            place,
        );
    }
    let unrehearsed = unknown_runbooks(runbooks, rehearsed);
    if let Some(id) = unrehearsed.first() {
        return found(
            text!(
                "runbooks name rehearsal records for ",
                bracketed("[", unrehearsed.iter().copied().cloned(), "]"),
                ", whose index entries record no rehearsal"
            ),
            text!(
                "runbooks[",
                quoted(id),
                "] names an entry whose rehearsal is null"
            ),
        );
    }
    let reviewed = reviewed(record)?;
    if let Some(place) = reviews_misplaced(inputs.get("reviews"), &reviewed)? {
        return found(
            text!(
                "reviews are no distinct ",
                bracketed("[", texts_of(&REVIEW_KEYS), "]"),
                " of items whose source is review, each with a named reviewer and reason, a \
                 40-hex revision and a grade of ",
                bracketed("[", texts_of(&REVIEW_GRADES), "]")
            ),
            place,
        );
    }
    if let Some(place) = exceptions_misplaced(inputs.get("exceptions")) {
        return found(
            Text::from("exceptions are no list of objects naming an item"),
            place,
        );
    }
    Ok(None)
}

/// A text as [`Text::repr`] writes it, cut at [`SHOWN`] code points with `...` behind the cut.
fn quoted(text: &Text) -> String {
    let mut quoted = text.repr_prefix(SHOWN + 1);
    if quoted.chars().count() > SHOWN {
        quoted.pop();
        quoted.push_str("...");
    }
    quoted
}

/// What a place says `value` is: a text [`quoted`], and the kind of every other value.
fn shown(value: &Value) -> String {
    match value {
        Value::String(text) => quoted(text),
        Value::Null => "null".to_owned(),
        Value::Bool(_) => "a boolean".to_owned(),
        Value::Integer(_) | Value::Float(_) => "a number".to_owned(),
        Value::Array(_) => "a list".to_owned(),
        Value::Object(_) => "an object".to_owned(),
    }
}

/// The place `<path> holds <shown>, where it takes <taken>`.
pub(super) fn holds(path: &str, value: &Value, taken: &str) -> Text {
    text!(path, " holds ", shown(value), ", where it takes ", taken)
}

/// `None` where the keys of `object` are exactly `keys`; else the place of the first of `keys`
/// that `object` lacks, or of its first key outside `keys`.
pub(super) fn miskeyed(path: &str, object: &Object, keys: &[&str]) -> Option<Text> {
    if keyed(object, keys) {
        return None;
    }
    if let Some(key) = keys.iter().find(|key| object.get(key).is_none()) {
        return Some(text!(path, " lacks the key ", Text::from(*key).repr()));
    }
    let outside = object
        .iter()
        .map(|(key, _)| key)
        .find(|key| !keys.iter().any(|name| **key == *name));
    Some(match outside {
        Some(key) => text!(
            path,
            " holds the key ",
            quoted(key),
            ", which it does not take"
        ),
        None => text!(
            path,
            " holds ",
            object.len(),
            " keys, where it takes ",
            keys.len()
        ),
    })
}

/// The top level's members where it is an object of keys within [`INPUT_KEYS`] that holds
/// `revision`, else the place of what fails that.
fn keys_misplaced(inputs: &Value) -> Result<&Object, Text> {
    let Value::Object(members) = inputs else {
        return Err(holds("the top level", inputs, "an object"));
    };
    let outside = members
        .iter()
        .map(|(key, _)| key)
        .find(|key| !INPUT_KEYS.iter().any(|name| **key == *name));
    if let Some(key) = outside {
        return Err(text!("the key ", quoted(key), " is none of them"));
    }
    if members.get("revision").is_none() {
        return Err(Text::from("the key 'revision' is absent"));
    }
    Ok(members)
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

fn at<'a>(object: &'a Object, key: &str) -> &'a Value {
    object.get(key).unwrap_or(&Value::Null)
}

fn is_text(value: &Value, names: &[&str]) -> bool {
    matches!(value, Value::String(found) if names.iter().any(|name| *found == *name))
}

/// The place of the first entry of `lanes` that is no object of exactly `job`, `module` and
/// `evidence`, with a job's name, a module that is null or a name, and a path, or that repeats
/// the job and module of an entry above it; the place of `lanes` itself where it is no list.
fn lanes_misplaced(lanes: Option<&Value>) -> Option<Text> {
    let lanes = match lanes {
        None => return None,
        Some(Value::Array(lanes)) => lanes,
        Some(other) => return Some(holds("lanes", other, "a list")),
    };
    let mut pairs = BTreeSet::new();
    for (index, lane) in lanes.iter().enumerate() {
        let path = format!("lanes[{index}]");
        let Value::Object(members) = lane else {
            return Some(holds(&path, lane, "an object"));
        };
        if let Some(place) = miskeyed(&path, members, &["evidence", "job", "module"]) {
            return Some(place);
        }
        let job = match at(members, "job") {
            Value::String(job) if !job.is_empty() => job,
            other => return Some(holds(&format!("{path}.job"), other, "a job's name")),
        };
        let module = match given(members.get("module")) {
            None => None,
            Some(Value::String(module)) if !module.is_empty() => Some(module),
            Some(other) => {
                let taken = "null or a module's name";
                return Some(holds(&format!("{path}.module"), other, taken));
            }
        };
        let evidence = at(members, "evidence");
        if !text(evidence) {
            return Some(holds(&format!("{path}.evidence"), evidence, "a path"));
        }
        if !pairs.insert((job, module)) {
            return Some(text!(
                path,
                " repeats the job and module of an entry above it"
            ));
        }
    }
    None
}

/// The place of the first member of `fis` that names no profile of the context or holds no
/// `{episode, lane}` of a receipt file and a lane that is null or a receipt file; the place of
/// `fis` itself where it is no object.
fn fis_misplaced(fis: Option<&Value>, ctx: &Context) -> Result<Option<Text>, Refusal> {
    let fis = match fis {
        None => None,
        Some(Value::Object(fis)) => Some(fis),
        Some(other) => return Ok(Some(holds("fis", other, "an object"))),
    };
    let profiles = profiles(ctx)?;
    for (name, files) in fis.into_iter().flat_map(Object::iter) {
        let path = format!("fis[{}]", quoted(name));
        if !profiles.contains(name) {
            return Ok(Some(text!(
                path,
                " names no profile of the fault-injection manifest"
            )));
        }
        if let Some(place) = files_misplaced(&path, files) {
            return Ok(Some(place));
        }
    }
    Ok(None)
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

fn files_misplaced(path: &str, files: &Value) -> Option<Text> {
    let Value::Object(members) = files else {
        return Some(holds(path, files, "an object"));
    };
    if let Some(place) = miskeyed(path, members, &["episode", "lane"]) {
        return Some(place);
    }
    let episode = at(members, "episode");
    if !text(episode) {
        let taken = "an episode receipt's path";
        return Some(holds(&format!("{path}.episode"), episode, taken));
    }
    given(members.get("lane"))
        .filter(|lane| !text(lane))
        .map(|lane| {
            let taken = "null or a lane receipt's path";
            holds(&format!("{path}.lane"), lane, taken)
        })
}

/// The place of the first entry of `gamedays` that [`gameday_held`] refuses or that repeats the
/// id of an entry above it; the place of `gamedays` itself where it is no list or holds more
/// entries than [`GAMEDAYS`] names.
fn gamedays_misplaced(gamedays: Option<&Value>) -> Option<Text> {
    let gamedays = match gamedays {
        None => return None,
        Some(Value::Array(gamedays)) => gamedays,
        Some(other) => return Some(holds("gamedays", other, "a list")),
    };
    if gamedays.len() > GAMEDAYS.len() {
        return Some(text!(
            "gamedays holds ",
            gamedays.len(),
            " entries, where the catalog holds ",
            GAMEDAYS.len(),
            " packages"
        ));
    }
    let mut ids = BTreeSet::new();
    for (index, gameday) in gamedays.iter().enumerate() {
        let path = format!("gamedays[{index}]");
        match gameday_held(&path, gameday) {
            Ok(id) if ids.insert(id) => {}
            Ok(id) => {
                return Some(text!(
                    path,
                    ".id repeats ",
                    quoted(id),
                    " of an entry above it"
                ));
            }
            Err(place) => return Some(place),
        }
    }
    None
}

/// The id of an entry that is an object of exactly [`GAMEDAY_INPUT_KEYS`], and [`RERUN_KEYS`]
/// where its id is [`PACKAGE`], with an id of [`GAMEDAYS`], two digests, a record path and, for
/// [`PACKAGE`], a seal digest and an evidence directory or null; else the place of what fails that.
fn gameday_held<'a>(path: &str, gameday: &'a Value) -> Result<&'a Text, Text> {
    let Value::Object(members) = gameday else {
        return Err(holds(path, gameday, "an object"));
    };
    let id = match members.get("id") {
        Some(Value::String(id)) if GAMEDAYS.iter().any(|name| *id == *name) => id,
        Some(other) => return Err(holds(&format!("{path}.id"), other, "one of GD-1 to GD-14")),
        None => return Err(text!(path, " lacks the key 'id'")),
    };
    let rerun = *id == PACKAGE;
    let added: &[&str] = if rerun { &RERUN_KEYS } else { &[] };
    let keys: Vec<&str> = GAMEDAY_INPUT_KEYS.iter().chain(added).copied().collect();
    if let Some(place) = miskeyed(path, members, &keys) {
        return Err(place);
    }
    let digests: &[&str] = if rerun {
        &["package_sha256", "catalog_sha256", "seal_sha256"]
    } else {
        &["package_sha256", "catalog_sha256"]
    };
    for key in digests {
        if !digest(at(members, key)) {
            return Err(holds(
                &format!("{path}.{key}"),
                at(members, key),
                DIGEST_FORM,
            ));
        }
    }
    let record = at(members, "record");
    if !text(record) {
        return Err(holds(
            &format!("{path}.record"),
            record,
            "a run record's path",
        ));
    }
    match given(members.get("evidence")).filter(|evidence| rerun && !text(evidence)) {
        Some(evidence) => {
            let taken = "null or the evidence directory's path";
            Err(holds(&format!("{path}.evidence"), evidence, taken))
        }
        None => Ok(id),
    }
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

/// The place of the first id of `unknown`; else of the first member of `runbooks` that names no
/// file, or of `runbooks` itself where it is no object.
fn runbooks_misplaced(runbooks: Option<&Value>, unknown: &BTreeSet<&Text>) -> Option<Text> {
    if let Some(id) = unknown.first() {
        return Some(text!(
            "runbooks[",
            quoted(id),
            "] names no entry of the runbook index"
        ));
    }
    match runbooks {
        None => None,
        Some(Value::Object(runbooks)) => {
            runbooks
                .iter()
                .find(|(_, file)| !text(file))
                .map(|(id, file)| {
                    let taken = "a rehearsal record's path";
                    holds(&format!("runbooks[{}]", quoted(id)), file, taken)
                })
        }
        Some(other) => Some(holds("runbooks", other, "an object")),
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

/// The place of the first entry of `reviews` that [`review_held`] refuses; else, where every
/// entry holds, of the first that repeats the item of a review above it; the place of `reviews`
/// itself where it is no list.
fn reviews_misplaced(
    reviews: Option<&Value>,
    reviewed: &BTreeSet<Member>,
) -> Result<Option<Text>, Refusal> {
    let reviews = match reviews {
        None => return Ok(None),
        Some(Value::Array(reviews)) => reviews,
        Some(other) => return Ok(Some(holds("reviews", other, "a list"))),
    };
    let mut items = BTreeSet::new();
    let mut repeated = None;
    for (index, review) in reviews.iter().enumerate() {
        let path = format!("reviews[{index}]");
        match review_held(&path, review, reviewed)? {
            ControlFlow::Break(place) => return Ok(Some(place)),
            ControlFlow::Continue(item) => {
                if !items.insert(item) && repeated.is_none() {
                    repeated = Some(text!(path, ".item repeats the item of a review above it"));
                }
            }
        }
    }
    Ok(repeated)
}

/// The item of a review that is an object of exactly [`REVIEW_KEYS`] whose item is one of
/// `reviewed`, with a reviewer and a reason that are [`filled`], a 40-hex revision, a day, a
/// digest and a grade of [`REVIEW_GRADES`]; else the place of what fails that.
fn review_held<'a>(
    path: &str,
    review: &'a Value,
    reviewed: &BTreeSet<Member>,
) -> Result<ControlFlow<Text, Member<'a>>, Refusal> {
    let Value::Object(members) = review else {
        return Ok(ControlFlow::Break(holds(path, review, "an object")));
    };
    if let Some(place) = miskeyed(path, members, &REVIEW_KEYS) {
        return Ok(ControlFlow::Break(place));
    }
    let item = member(at(members, "item"))
        .ok_or_else(|| fault("a review names an array or object item"))?;
    let rules: [(&str, bool, &str); 7] = [
        (
            "item",
            reviewed.contains(&item),
            "the id of an item whose source is review",
        ),
        (
            "reviewer",
            filled(at(members, "reviewer")),
            "a reviewer's name",
        ),
        ("revision", revision(at(members, "revision")), COMMIT_FORM),
        ("date", dated(at(members, "date")), DAY_FORM),
        (
            "artifact_sha256",
            digest(at(members, "artifact_sha256")),
            DIGEST_FORM,
        ),
        (
            "grade",
            is_text(at(members, "grade"), &REVIEW_GRADES),
            "one of VERIFIED, FAILED, STALE, MISSING and UNVERIFIED",
        ),
        ("reason", filled(at(members, "reason")), "a reason"),
    ];
    Ok(match rules.iter().find(|(_, held, _)| !held) {
        Some((key, _, taken)) => {
            ControlFlow::Break(holds(&format!("{path}.{key}"), at(members, key), taken))
        }
        None => ControlFlow::Continue(item),
    })
}

/// The place of the first entry of `exceptions` that is no object or holds no `item`; the place
/// of `exceptions` itself where it is no list.
fn exceptions_misplaced(exceptions: Option<&Value>) -> Option<Text> {
    let exceptions = match exceptions {
        None => return None,
        Some(Value::Array(exceptions)) => exceptions,
        Some(other) => return Some(holds("exceptions", other, "a list")),
    };
    exceptions
        .iter()
        .enumerate()
        .find_map(|(index, exception)| {
            let path = format!("exceptions[{index}]");
            match exception {
                Value::Object(members) if members.get("item").is_some() => None,
                Value::Object(_) => Some(text!(path, " lacks the key 'item'")),
                other => Some(holds(&path, other, "an object")),
            }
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
